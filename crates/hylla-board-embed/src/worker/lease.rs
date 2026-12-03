//! Holding the lease: claim, bind the model, renew, and room for a model
//! call.

use super::{NoClaim, Step, Worker, port};
use crate::model::{Model, Prepared};
use crate::pieces::Pieces;
use crate::store::{Fence, Store};
use crate::timer::Timer;
use crate::turn::Turn;

impl<S: Store, P: Pieces, M: Model, T: Timer> Worker<S, P, M, T> {
    /// The fence for this turn: the held one, renewed when little is left,
    /// or a fresh claim.
    pub(super) async fn hold_lease(&mut self) -> Step<Fence> {
        match self.fence.clone() {
            Some(fence) => {
                let left = fence.lease_until_ms.saturating_sub(self.timer.now_ms());
                if left < self.settings.renew_when_left_ms {
                    self.renew(&fence).await
                } else {
                    Ok(fence)
                }
            }
            None => self.claim().await,
        }
    }

    /// Readies the model before a claim. The first claim of a scope writes
    /// its state row, and that row arms the store's guard on board vectors
    /// for good, so a worker that cannot embed claims nothing and writes
    /// nothing. After the model of `generation` could not be readied, it is
    /// not tried again until the wait has passed; a newly declared model is
    /// tried at once.
    pub(super) async fn ready_to_claim(&mut self, generation: &str) -> Step<()> {
        let now = self.timer.now_ms();
        let lifted = self
            .no_claim
            .as_ref()
            .is_some_and(|no_claim| no_claim.generation != generation || now >= no_claim.until_ms);
        if lifted {
            self.no_claim = None;
        }
        if let Some(no_claim) = &self.no_claim {
            return Err(match &no_claim.failed {
                None => Turn::NoKey {
                    wait_ms: no_claim.until_ms - now,
                },
                Some(reason) => Turn::Unusable {
                    reason: reason.clone(),
                },
            });
        }
        self.bind_model(generation).await
    }

    /// Claims the lease. The caller has readied the model first. Only a
    /// claim answered with a fence clears the unanswered mark: a claim an
    /// earlier, dropped turn sent may have written this owner's lease, and
    /// a later stop must still give it up.
    async fn claim(&mut self) -> Step<Fence> {
        self.claim_unanswered = true;
        let claimed = self.store.claim(&self.owner, self.settings.lease_ms).await;
        let Some(fence) = claimed.map_err(port)? else {
            let state = self.store.state().await.map_err(port)?;
            return Err(Turn::NoLease {
                owner: state.owner,
                lease_until_ms: state.lease_until_ms,
            });
        };
        self.claim_unanswered = false;
        self.fence = Some(fence.clone());
        Ok(fence)
    }

    /// Binds the model to the turn's generation: once before a claim, and
    /// again when the declared generation changed or the model was bound
    /// elsewhere. Without a key, or when the model cannot be readied, a held
    /// lease goes back and the model of this generation is not tried again
    /// before `no_key_wait_ms`.
    pub(super) async fn bind_model(&mut self, generation: &str) -> Step<()> {
        if self.prepared.as_deref() == Some(generation) {
            return Ok(());
        }
        self.prepared = None;
        let (failed, turn) = match self.model.prepare(generation).await {
            Ok(Prepared::Ready) => {
                self.prepared = Some(generation.to_owned());
                return Ok(());
            }
            Ok(Prepared::NoKey) => (
                None,
                Turn::NoKey {
                    wait_ms: self.settings.no_key_wait_ms,
                },
            ),
            Err(error) => (
                Some(error.message.clone()),
                Turn::Unusable {
                    reason: error.message,
                },
            ),
        };
        self.no_claim = Some(NoClaim {
            generation: generation.to_owned(),
            until_ms: self
                .timer
                .now_ms()
                .saturating_add(self.settings.no_key_wait_ms),
            failed,
        });
        self.stop().await.map_err(port)?;
        Err(turn)
    }

    pub(super) async fn renew(&mut self, fence: &Fence) -> Step<Fence> {
        let answer = self.store.renew(fence, self.settings.lease_ms).await;
        let renewed = self.settle(answer)?;
        self.fence = Some(renewed.clone());
        Ok(renewed)
    }

    /// Renews a lease that leaves less room than the request timeout. It
    /// promises no room: time can pass after it, so the caller measures the
    /// room again with [`Self::timeout_now`] just before a call. The store
    /// refuses to renew a lease that has ended.
    ///
    /// The store renews to `lease_ms` past its own time, so when a renewed
    /// lease still leaves too little room and `lease_ms` less
    /// `lease_margin_ms` is below `request_timeout_ms`, no renewal can ever
    /// make room: the turn ends as a setting fault. With sound settings,
    /// too little room after a renewal means the clock moved or the
    /// renewal itself was slow; the caller measures again and, while its
    /// rounds last, renews again.
    pub(super) async fn make_room(&mut self) -> Step<()> {
        let fence = self.fence_now()?;
        let timeout_ms = self.settings.request_timeout_ms;
        if self.room(&fence) >= timeout_ms {
            return Ok(());
        }
        let fence = self.renew(&fence).await?;
        let most_ms = self
            .settings
            .lease_ms
            .saturating_sub(self.settings.lease_margin_ms);
        if self.room(&fence) < timeout_ms && most_ms < timeout_ms {
            return Err(Turn::PortError {
                message: "the lease leaves too little room for a model call: lease_ms less lease_margin_ms must be at least request_timeout_ms".to_owned(),
            });
        }
        Ok(())
    }

    /// The timeout for a model call made now: always the full request
    /// timeout, or `None` when the lease's time left now, less the margin,
    /// is below it. A request is never sent with less time, since a
    /// request cut short fails and can count against a piece. It awaits
    /// nothing, so the caller can call the model at once.
    pub(super) fn timeout_now(&self) -> Step<Option<i64>> {
        let room = self.room(&self.fence_now()?);
        let timeout_ms = self.settings.request_timeout_ms;
        Ok((room >= timeout_ms).then_some(timeout_ms))
    }

    fn room(&self, fence: &Fence) -> i64 {
        fence
            .lease_until_ms
            .saturating_sub(self.timer.now_ms())
            .saturating_sub(self.settings.lease_margin_ms)
    }
}
