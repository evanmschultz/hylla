//! Draining one page: permission last, the model, permission again, publish.

use super::call::{Answers, Candidate};
use super::{Step, Worker, port};
use crate::model::{Model, TextResult};
use crate::pieces::{PieceNow, Pieces};
use crate::store::{PieceResult, Published, Store, StoreState, Waiting};
use crate::timer::Timer;
use crate::turn::Turn;

/// A page as policy sorted it.
#[derive(Default)]
struct Sorted {
    allowed: Vec<Candidate>,
    held: Vec<Waiting>,
    /// Deferred like held pieces: a row left behind must not fill every page.
    gone: Vec<Waiting>,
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
        sorted.held.append(&mut answers.held);
        sorted.gone.append(&mut answers.gone);
        let held = count(sorted.held.len());
        let gone = count(sorted.gone.len());
        if !answers.called {
            self.defer_unsent(generation, &sorted).await?;
            return Ok(Turn::NothingSent { held, gone });
        }
        // Every call got an answer, so the provider works again.
        if state.provider_failure.is_some() {
            let fence = self.fence_now()?;
            let recovered = self.store.provider_recovered(&fence, generation).await;
            self.settle(recovered)?;
        }
        let results = std::mem::take(&mut answers.results);
        let (results, withdrawn) = self.recheck(results).await?;
        let published = if results.is_empty() {
            Published::default()
        } else {
            let fence = self.fence_now()?;
            let answer = self.store.publish(&fence, generation, results).await;
            self.settle(answer)?
        };
        self.defer_unsent(generation, &sorted).await?;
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
        let mut sorted = Sorted::default();
        for waiting in page {
            let now = self
                .pieces
                .read(&waiting.node_id, waiting.version_start)
                .await
                .map_err(port)?;
            match now {
                PieceNow::Gone => sorted.gone.push(waiting),
                PieceNow::Held { .. } => sorted.held.push(waiting),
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

    /// Holds back the pieces policy held or read as gone, without counting
    /// a try. Deferring a row no longer queued does nothing.
    async fn defer_unsent(&mut self, generation: &str, sorted: &Sorted) -> Step<()> {
        for piece in sorted.held.iter().chain(&sorted.gone) {
            let fence = self.fence_now()?;
            let answer = self
                .store
                .defer(&fence, generation, piece, self.settings.held_wait_ms)
                .await;
            self.settle(answer)?;
        }
        Ok(())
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
