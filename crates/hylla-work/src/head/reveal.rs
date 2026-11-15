//! What a line that sends a card whole decides about that card.
//!
//! A card leaving the person's own column reaches each reader as the line
//! that moved it, which carries the whole card. While the reader owes that
//! line, the card is not sent on its own. A reader who receives the line has
//! received the card in it, so the one write records both.

use std::collections::HashSet;
use std::time::Duration;

use futures::TryStreamExt;
use hylla_model::{NodeId, Snapshot};

use super::WorkHead;
use crate::{
    Author, BoardChange, ReceiptStage, ReceiptWrite, WorkEdgeKind, WorkError, WorkGraph, WorkNode,
};

#[cfg(test)]
#[path = "reveal_tests.rs"]
mod tests;

/// What [`WorkGraph::recipient_ids_timed_at`] returns: the ids, then how long
/// each stage of the read took and how many receipt edges and rows it read.
pub(super) type TimedIds = (
    Vec<NodeId>,
    Duration,
    Duration,
    Duration,
    [Duration; 3],
    [usize; 2],
);

/// Addressed items sorted for one reader: the candidates, in the order
/// given; the items that add the reader as a recipient; and the lines that
/// sent a card whole to the reader.
pub(super) type ForReader = (Vec<NodeId>, HashSet<NodeId>, HashSet<NodeId>);

/// Whether `item` is a line someone else wrote that sent its card whole to a
/// reader going by `names`.
pub(super) fn sends_whole_to(item: &WorkNode, names: &[String]) -> bool {
    matches!(item.change, Some(BoardChange::Moved { revealed: true, .. }))
        && !names.iter().any(|name| name == item.author.as_str())
        && item.to.iter().any(|to| names.contains(to))
}

impl WorkHead {
    /// Whether a delivery candidate here sent `card` whole to a reader going
    /// by `names` and is not yet received by them, so it holds the card back.
    ///
    /// # Errors
    /// A line or receipt here that does not decode.
    pub fn sent_whole_to(&self, card: &NodeId, names: &[String]) -> Result<bool, WorkError> {
        for id in self.sources_into(card, WorkEdgeKind::On) {
            if !self.is_delivery_candidate(&id) || !sends_whole_to(self.node_ref(&id)?, names) {
                continue;
            }
            let received = self.receipts_of(&id)?.iter().any(|receipt| {
                receipt.stage == ReceiptStage::Received && names.contains(&receipt.to)
            });
            if !received {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

impl WorkGraph {
    /// The reader's owed items, less each card an owed line among them sent
    /// whole. A page of owed items hydrates only its own ids, so a card on one
    /// page cannot see its line on another; left out here, it is offered once,
    /// as its line, on any paging.
    ///
    /// # Errors
    /// As the owed-items read.
    pub(super) async fn page_candidates_at(
        &self,
        recipients: &[String],
        at: Snapshot,
    ) -> Result<TimedIds, WorkError> {
        let (mut read, lines) = self
            .recipient_ids_with_receipts_at(recipients, at, None)
            .await?;
        if lines.is_empty() {
            return Ok(read);
        }
        let mut owed = read.0.clone();
        owed.retain(|id| lines.contains(id));
        if owed.is_empty() {
            return Ok(read);
        }
        owed.sort();
        let on = [WorkEdgeKind::On.as_str().to_owned()];
        let held: HashSet<NodeId> = self
            .storage
            .edges_by_ids_at(&self.scope, &owed, false, &on, at)
            .map_ok(|edge| edge.to)
            .try_collect()
            .await?;
        read.0.retain(|id| !held.contains(id));
        Ok(read)
    }

    /// Records that `recipient`, who goes by `names`, received `items`. Each
    /// line among them that sent its card whole to them receives that card in
    /// the same write, since the line carried it. Returns one write per
    /// distinct item of `items`, in order, as
    /// [`record_receipts`](Self::record_receipts) does: a card received this
    /// way and not named in `items` has no write in the answer.
    ///
    /// # Errors
    /// As [`record_receipts`](Self::record_receipts), or a line or edge that
    /// does not read.
    pub async fn record_received(
        &self,
        items: &[NodeId],
        recipient: &Author,
        names: &[String],
    ) -> Result<Vec<ReceiptWrite>, WorkError> {
        let mut all = items.to_vec();
        for item in items {
            if !sends_whole_to(&self.read_node(item).await?, names) {
                continue;
            }
            for edge in self.edges_from(item).await? {
                if edge.kind == WorkEdgeKind::On && !all.contains(&edge.to) {
                    all.push(edge.to);
                }
            }
        }
        let asked = items.iter().collect::<HashSet<_>>().len();
        let mut writes = self
            .record_receipts(&all, recipient, ReceiptStage::Received)
            .await?;
        writes.truncate(asked);
        Ok(writes)
    }
}
