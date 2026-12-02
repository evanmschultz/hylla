//! The last policy check before each request to the model.

use super::call::{Answers, Candidate};
use super::{Step, Worker, port};
use crate::model::Model;
use crate::pieces::{PieceNow, Pieces};
use crate::store::Store;
use crate::timer::Timer;
use crate::turn::Turn;

/// How often a moved revision is followed before a request is given up.
const REPEATS: u32 = 3;

impl<S: Store, P: Pieces, M: Model, T: Timer> Worker<S, P, M, T> {
    /// Keeps the pieces of one request that policy still allows. The
    /// revision that clears the batch is checked again at dispatch. A piece
    /// read under an older revision is read again: one now held, parked or
    /// gone is set aside, one with other text or that cannot be read
    /// is withdrawn, the rest take the new revision. If the revision still
    /// moves after three repeats, nothing is sent and the turn waits. A
    /// revision that cannot be read sends nothing and ends the turn.
    ///
    /// The limit: a policy change after this last read, while the request
    /// runs, cannot be recalled. The check after the call then stores
    /// nothing for a piece now forbidden.
    pub(super) async fn clear(
        &self,
        mut batch: Vec<Candidate>,
        answers: &mut Answers,
    ) -> Step<Vec<Candidate>> {
        let mut repeats = 0;
        loop {
            let now = self.pieces.revision().await.map_err(port)?;
            if batch.iter().all(|piece| piece.revision == now) {
                return Ok(batch);
            }
            if repeats == REPEATS {
                return Err(Turn::PolicyMoving);
            }
            repeats += 1;
            batch = self.reread(batch, now, answers).await;
            if batch.is_empty() {
                return Ok(batch);
            }
        }
    }

    async fn reread(
        &self,
        batch: Vec<Candidate>,
        revision: u64,
        answers: &mut Answers,
    ) -> Vec<Candidate> {
        let mut kept = Vec::with_capacity(batch.len());
        for mut piece in batch {
            if piece.revision == revision {
                kept.push(piece);
                continue;
            }
            let now = self
                .pieces
                .read(&piece.waiting.node_id, piece.waiting.snapshot_start)
                .await;
            match now {
                Ok(PieceNow::Allowed { fingerprint, .. }) if fingerprint == piece.fingerprint => {
                    piece.revision = revision;
                    kept.push(piece);
                }
                Ok(PieceNow::Held { .. }) => answers.held.push(piece.waiting),
                Ok(PieceNow::Parked { .. }) => answers.parked.push(piece.waiting),
                Ok(PieceNow::Gone) => answers.gone.push(piece.waiting),
                Ok(PieceNow::Allowed { .. }) | Err(_) => answers.withdrawn += 1,
            }
        }
        kept
    }
}
