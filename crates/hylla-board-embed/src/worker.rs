//! The worker: one turn at a time, and the loop that runs turns.

mod call;
mod drain;
mod lease;
mod policy;

use crate::backoff::Backoff;
use crate::error::{Fenced, PortError, Refused};
use crate::model::Model;
use crate::pieces::{Declared, Pieces};
use crate::settings::Settings;
use crate::store::{Fence, Phase, Store, StoreState, Waiting};
use crate::timer::Timer;
use crate::turn::Turn;

/// A step of a turn: its value, or the turn's early end.
type Step<T> = Result<T, Turn>;

fn port(error: PortError) -> Turn {
    Turn::PortError {
        message: error.message,
    }
}

/// Drains the board's embedding queue through four ports.
pub struct Worker<S, P, M, T> {
    store: S,
    pieces: P,
    model: M,
    timer: T,
    settings: Settings,
    backoff: Backoff,
    /// Minted by the caller, fresh for each process start.
    owner: String,
    fence: Option<Fence>,
    /// The generation the model is prepared for.
    prepared: Option<String>,
    /// After the model could not be readied, no claim for it before a time.
    no_claim: Option<NoClaim>,
    /// A claim was sent and no fence has come back for it. A host that drops
    /// the turn then may leave a lease the store wrote and no fence for it.
    claim_unanswered: bool,
}

/// The model of `generation` could not be readied: no claim for it before
/// `until_ms`. A newly declared model is claimed at once.
struct NoClaim {
    generation: String,
    until_ms: i64,
    /// The message a model that failed to prepare gave; `None` for a
    /// missing key.
    failed: Option<String>,
}

impl<S: Store, P: Pieces, M: Model, T: Timer> Worker<S, P, M, T> {
    pub fn new(
        store: S,
        pieces: P,
        model: M,
        timer: T,
        settings: Settings,
        owner: impl Into<String>,
    ) -> Self {
        let backoff = Backoff::new(settings.first_delay_ms, settings.max_delay_ms);
        Self {
            store,
            pieces,
            model,
            timer,
            settings,
            backoff,
            owner: owner.into(),
            fence: None,
            prepared: None,
            no_claim: None,
            claim_unanswered: false,
        }
    }

    /// The lease this worker holds, if any.
    pub fn fence(&self) -> Option<&Fence> {
        self.fence.as_ref()
    }

    /// Runs one turn and says what it did.
    pub async fn turn(&mut self) -> Turn {
        match self.run_turn().await {
            Ok(turn) | Err(turn) => turn,
        }
    }

    /// Runs turns, sleeping on the timer for what each one asks, until
    /// `keep_going` says no. Then gives the lease up.
    ///
    /// # Errors
    /// The release of the lease failed.
    pub async fn run<F>(&mut self, mut keep_going: F) -> Result<(), PortError>
    where
        F: FnMut(&Turn) -> bool + Send,
    {
        loop {
            let turn = self.turn().await;
            if !keep_going(&turn) {
                break;
            }
            let wait = turn.wait_ms(&self.settings);
            if wait > 0 {
                self.timer.sleep(wait).await;
            }
        }
        self.stop().await
    }

    /// Gives up a held lease, and the lease a claim whose turn was dropped
    /// before its answer came may have written.
    ///
    /// The fence is cleared even when the release fails: the lease then ends
    /// on its own when its time runs out, and the next turn takes its wait
    /// before a new claim.
    ///
    /// # Errors
    /// The store could not release it; the lease then ends on its own.
    pub async fn stop(&mut self) -> Result<(), PortError> {
        // The fence goes only once the store has answered: a stop dropped
        // before then leaves it for the next stop to give up.
        if let Some(fence) = self.fence.clone() {
            let released = self.store.release(&fence).await;
            self.fence = None;
            return released;
        }
        if self.claim_unanswered {
            // The flag stays when the release fails, so a later stop asks again;
            // a new claim sets it itself and does not read it.
            self.store.release_owner(&self.owner).await?;
            self.claim_unanswered = false;
        }
        Ok(())
    }

    /// The declared generation is read once, here; that one value goes to
    /// the model and to every store call of the turn.
    async fn run_turn(&mut self) -> Step<Turn> {
        let generation = match self.pieces.declared().await.map_err(port)? {
            Declared::Off => {
                self.stop().await.map_err(port)?;
                return Ok(Turn::Off);
            }
            Declared::WidthDiffers { reason } => {
                self.stop().await.map_err(port)?;
                return Ok(Turn::Stopped { reason });
            }
            Declared::Usable { generation } => generation,
        };
        if self.fence.is_none() {
            self.ready_to_claim(&generation).await?;
        }
        let fence = self.hold_lease().await?;
        self.bind_model(&generation).await?;
        let state = self.store.state().await.map_err(port)?;
        if let Some(paused) = self.paused(&state) {
            return Ok(paused);
        }
        let mut phase = state.phase;
        if state.generation.as_deref() != Some(generation.as_str()) {
            let begun = self.store.begin_generation(&fence, &generation).await;
            self.settle(begun)?;
            phase = Phase::Closing;
        }
        let filled = match phase {
            Phase::Closing => {
                let closed = self
                    .store
                    .close_page(&fence, &generation, self.settings.close_page)
                    .await;
                let page = self.settle(closed)?;
                return Ok(Turn::Closed { more: page.more });
            }
            Phase::Filling => {
                let filled = self
                    .store
                    .fill_page(&fence, &generation, self.settings.fill_page)
                    .await;
                Some(self.settle(filled)?)
            }
            Phase::Idle => None,
        };
        self.wake_parked(&generation).await?;
        let mut page = self.queue_page().await?;
        if page.is_empty() && filled.is_none() && self.wake_stale_failed(&generation).await? {
            page = self.queue_page().await?;
        }
        if page.is_empty() {
            return Ok(match filled {
                Some(page) => Turn::Filled { more: page.more },
                None => Turn::Idle {
                    wait_ms: self.settings.idle_wait_ms,
                },
            });
        }
        self.drain(&generation, page, &state).await
    }

    /// Makes parked pieces due again while their setting lets them be read.
    /// Asked on every leased turn and kept nowhere, so a lease that moved
    /// between workers, or a restart, loses no wake-up. With nothing parked
    /// the store writes nothing.
    async fn wake_parked(&mut self, generation: &str) -> Step<()> {
        if !self.pieces.parked_lifted().await.map_err(port)? {
            return Ok(());
        }
        let fence = self.fence_now()?;
        let woken = self.store.unpark(&fence, generation).await;
        self.settle(woken).map(drop)
    }

    /// The due pieces, at most one batch.
    async fn queue_page(&self) -> Step<Vec<Waiting>> {
        self.store
            .queue_page(self.settings.batch_pieces)
            .await
            .map_err(port)
    }

    /// Gives the piece that failed longest ago, once that is
    /// `failed_retry_wait_ms` or more, one more try, so a provider's bad
    /// hour heals with no one asking. Says whether a piece was woken.
    ///
    /// It is asked only on a turn whose page found nothing due, outside a
    /// fill, so new text always goes first, and a turn that ends early,
    /// before or after the page, wakes nothing: a woken piece still waiting
    /// fills the next page, so no second one is woken beside it. The turn
    /// reads the page again at once, which then holds the woken piece
    /// alone unless a piece came due in between, and drains it, so the
    /// woken piece is sent in the same turn and not after an idle wait. A
    /// text at fault fails alone and is charged after the probe, with no
    /// pause of the provider: two requests per wait, its own and the probe.
    /// Kept nowhere, as [`Self::wake_parked`] is. With none due the store
    /// writes nothing and takes no write lock.
    async fn wake_stale_failed(&mut self, generation: &str) -> Step<bool> {
        let fence = self.fence_now()?;
        let woken = self
            .store
            .retry_stale(&fence, generation, self.settings.failed_retry_wait_ms)
            .await;
        self.settle(woken).map(|woken| woken > 0)
    }

    /// A stored provider pause whose probe time has not come. It holds for
    /// any worker that reads the store, a fresh one included.
    fn paused(&self, state: &StoreState) -> Option<Turn> {
        let reason = state.provider_failure.as_ref()?;
        let next = state.provider_next_probe_ms?;
        let left = next.saturating_sub(self.timer.now_ms());
        (left > 0).then(|| Turn::Paused {
            reason: reason.clone(),
            wait_ms: left,
        })
    }

    /// The fence as it stands now, renewed or not.
    fn fence_now(&self) -> Step<Fence> {
        self.fence.clone().ok_or(Turn::FenceLost)
    }

    /// A fenced call's value, or the turn's end. A lost fence is dropped,
    /// so the next turn claims anew.
    fn settle<V>(&mut self, answer: Result<Fenced<V>, PortError>) -> Step<V> {
        match answer {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(Refused::FenceLost)) => {
                self.fence = None;
                Err(Turn::FenceLost)
            }
            Ok(Err(refused)) => Err(Turn::Refused(refused)),
            Err(error) => Err(port(error)),
        }
    }
}
