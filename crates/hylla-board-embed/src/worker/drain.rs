//! Draining one page: permission last, the model, permission again, publish.

use super::call::{Answers, Candidate};
use super::{Step, Worker, port};
use crate::model::{Model, TextResult};
use crate::pieces::{PieceNow, Pieces};
use crate::store::{PieceResult, Published, SetAside, Store, StoreState, Waiting};
use crate::timer::Timer;
use crate::turn::Turn;

/// A page as policy sorted it.
struct Sorted {
    allowed: Vec<Candidate>,
    /// Gone pieces lose their queue rows, so a row left behind never fills
    /// a page.
    aside: SetAside,
}

fn count(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

impl<S: Store, P: Pieces, M: Model, T: Timer> Worker<S, P, M, T> {
    pub(super) async fn drain(
        &mut self,
        generation: &str,
        page: Vec<Waiting>,
        state: &StoreState,
    ) -> Step<Turn> {
        let revision = self.pieces.revision().await.map_err(port)?;
        let mut sorted = self.read_page(page, revision).await?;
        let mut answers = if sorted.allowed.is_empty() {
            Answers::default()
        } else {
            let allowed = std::mem::take(&mut sorted.allowed);
            self.ask_model(generation, allowed, state.provider_failures)
                .await?
        };
        let aside = &mut sorted.aside;
        aside.held.append(&mut answers.held);
        aside.parked.append(&mut answers.parked);
        aside.gone.append(&mut answers.gone);
        let held = count(aside.held.len() + aside.parked.len());
        let gone = count(aside.gone.len());
        // A pause or a lease with no room still leaves the fence and the
        // model bound, so what was answered is stored, checked as always.
        // A lost fence, a changed model or moving policy ends the turn in
        // `ask_model` and stores nothing: the store would refuse the write,
        // or the answers may belong to a model or a permission that no
        // longer holds.
        if let Some(stop) = answers.stop.take() {
            let results = std::mem::take(&mut answers.results);
            if !results.is_empty() {
                let (results, _) = self.recheck(results).await?;
                self.publish(generation, results).await?;
            }
            self.set_aside(generation, &sorted.aside).await?;
            return Ok(stop);
        }
        if !answers.called {
            self.set_aside(generation, &sorted.aside).await?;
            return Ok(Turn::NothingSent { held, gone });
        }
        // The turn ended without a pause, so the provider's pause and its
        // count of failed probes are cleared. A turn that ends in a pause
        // counts one failed probe instead, whether or not it published.
        if state.provider_failure.is_some() {
            let fence = self.fence_now()?;
            let recovered = self.store.provider_recovered(&fence, generation).await;
            self.settle(recovered)?;
        }
        let results = std::mem::take(&mut answers.results);
        let (results, withdrawn) = self.recheck(results).await?;
        let published = self.publish(generation, results).await?;
        self.set_aside(generation, &sorted.aside).await?;
        Ok(Turn::Published {
            embedded: published.embedded,
            too_long: published.too_long,
            changed: published.changed,
            not_queued: published.not_queued,
            held,
            gone,
            withdrawn: withdrawn + answers.withdrawn,
            failed: answers.failed,
        })
    }

    /// Reads every piece's permission under `revision`, read just before.
    /// One failed read and nothing is sent.
    async fn read_page(&self, page: Vec<Waiting>, revision: u64) -> Step<Sorted> {
        let mut sorted = Sorted {
            allowed: Vec::new(),
            aside: SetAside {
                retry_in_ms: self.settings.held_wait_ms,
                ..SetAside::default()
            },
        };
        for waiting in page {
            let now = self
                .pieces
                .read(&waiting.node_id, waiting.version_start)
                .await
                .map_err(port)?;
            match now {
                PieceNow::Gone => sorted.aside.gone.push(waiting),
                PieceNow::Held { .. } => sorted.aside.held.push(waiting),
                PieceNow::Parked { .. } => sorted.aside.parked.push(waiting),
                PieceNow::Allowed { text, fingerprint } => sorted.allowed.push(Candidate {
                    waiting,
                    text,
                    fingerprint,
                    revision,
                }),
            }
        }
        Ok(sorted)
    }

    /// Stores the results in one fenced write; none, no write.
    async fn publish(&mut self, generation: &str, results: Vec<PieceResult>) -> Step<Published> {
        if results.is_empty() {
            return Ok(Published::default());
        }
        let fence = self.fence_now()?;
        let answer = self.store.publish(&fence, generation, results).await;
        self.settle(answer)
    }

    /// Sets the unsent pieces of the page aside in one store write, without
    /// counting a try; none, no write.
    async fn set_aside(&mut self, generation: &str, aside: &SetAside) -> Step<()> {
        if aside.is_empty() {
            return Ok(());
        }
        let fence = self.fence_now()?;
        let answer = self.store.set_aside(&fence, generation, aside).await;
        self.settle(answer)
    }

    /// Keeps the results policy still allows. A piece whose revision, the
    /// last one read before its request, has moved is read again; one no
    /// longer allowed with the same text, or one that cannot be read, is
    /// withdrawn. A revision that cannot be read stores nothing and ends
    /// the turn as a port failure, so the loop waits before it pays for the
    /// model again.
    async fn recheck(
        &self,
        results: Vec<(Candidate, TextResult)>,
    ) -> Step<(Vec<PieceResult>, u64)> {
        let revision = self.pieces.revision().await.map_err(port)?;
        let mut kept = Vec::with_capacity(results.len());
        let mut withdrawn = 0;
        for (piece, result) in results {
            if piece.revision != revision && !self.still_allowed(&piece).await {
                withdrawn += 1;
                continue;
            }
            kept.push(PieceResult {
                node_id: piece.waiting.node_id,
                version_start: piece.waiting.version_start,
                fingerprint: piece.fingerprint,
                result,
            });
        }
        Ok((kept, withdrawn))
    }

    async fn still_allowed(&self, piece: &Candidate) -> bool {
        let now = self
            .pieces
            .read(&piece.waiting.node_id, piece.waiting.version_start)
            .await;
        matches!(now, Ok(PieceNow::Allowed { fingerprint, .. }) if fingerprint == piece.fingerprint)
    }
}
