//! A card's counted place in its column: `position` on a board read. Counting it reads
//! the order facts of every card in the column and the column's saved order, so a read
//! counts places only when it asks with `include_position: true`. A read that does not
//! ask reads neither, and costs only its own cards.

use super::*;

/// Whether a read counts each card's place, as its `include_position` asks.
#[derive(Clone, Copy)]
pub(super) struct Places(bool);

impl Places {
    /// What `include_position` asks: only `true` counts places.
    pub(super) fn asked(include_position: Option<bool>) -> Self {
        Self(include_position == Some(true))
    }

    /// "Your order" of the columns `cards` sit in at `at`, with `ahead` laid over it,
    /// when places are asked. `None` otherwise, and nothing is read.
    ///
    /// # Errors
    /// As [`WorkGraph::board_order_around_at`].
    pub(super) async fn around(
        self,
        work: &WorkGraph,
        cards: &[hylla_storage::WorkCardFacts],
        ahead: &DecisionsAhead,
        at: Snapshot,
    ) -> Result<Option<hylla_work::BoardOrder>, WorkError> {
        if !self.0 {
            return Ok(None);
        }
        let order = work.board_order_around_at(cards, ahead, at).await?;
        Ok(Some(order))
    }

    /// The whole board's order in `head`, with `ahead` laid over it, when places are
    /// asked. `None` otherwise. `created` holds each card's first version.
    ///
    /// # Errors
    /// As [`WorkHead::board_order`] and [`DecisionsAhead::reorder`].
    pub(super) fn whole(
        self,
        head: &WorkHead,
        created: &std::collections::BTreeMap<NodeId, hylla_work::WorkNodeVersion>,
        ahead: &DecisionsAhead,
    ) -> Result<Option<hylla_work::BoardOrder>, WorkError> {
        if !self.0 {
            return Ok(None);
        }
        let mut order = head.board_order(created)?;
        ahead.reorder(head, &mut order)?;
        Ok(Some(order))
    }
}

/// Where card `id` sits in `column` by `order`, counted from the top. `None` when the
/// read counted no places, or the card has no column.
pub(super) fn place_of(
    order: Option<&hylla_work::BoardOrder>,
    column: Option<&str>,
    id: &NodeId,
) -> Option<usize> {
    order
        .zip(column)
        .and_then(|(order, column)| order.position(column, id))
}
