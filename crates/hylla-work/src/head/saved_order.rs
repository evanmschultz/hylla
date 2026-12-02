//! A column's saved order: the one order row any move with a `position` writes, listing
//! every card of the column as it then stood. A listed card keeps its place in that list
//! until its next activity. "Your order" and a board read's `saved_order_index` both ask
//! [`SavedOrder::kept`], so the two cannot disagree on which cards the list keeps.

use std::collections::{BTreeSet, HashMap};

use hylla_model::{NodeId, Snapshot};
use hylla_storage::WorkCardFacts;

use super::{BoardOrder, OrderEntry, WorkHead};
use crate::settings_request::DecisionsAhead;
use crate::{WorkError, WorkGraph, WorkNodeKind};

/// One column's saved order: the cards its order row lists, top first, and the write
/// that saved the list.
#[derive(Debug, Clone)]
pub(crate) struct SavedOrder {
    /// The listed cards, top first.
    pub(crate) list: Vec<NodeId>,
    /// Each listed card's first index in `list`.
    index: HashMap<NodeId, usize>,
    /// The write that saved the list.
    saved_at: Snapshot,
}

impl SavedOrder {
    fn new(list: Vec<NodeId>, saved_at: Snapshot) -> Self {
        let mut index = HashMap::with_capacity(list.len());
        for (at, id) in list.iter().enumerate() {
            index.entry(id.clone()).or_insert(at);
        }
        Self {
            list,
            index,
            saved_at,
        }
    }

    /// Card `id`'s index in the list while the list keeps it: it is listed, not pinned,
    /// and its latest activity (`active`) is not after the write that saved the list.
    /// A pinned card sits above the list wherever it is listed, and any activity brings a
    /// card back above the list.
    pub(crate) fn kept(&self, id: &NodeId, pinned: bool, active: Snapshot) -> Option<usize> {
        if pinned || active > self.saved_at {
            return None;
        }
        self.index.get(id).copied()
    }
}

/// The saved orders a head holds, by column.
#[derive(Debug, Clone, Default)]
pub struct SavedOrders(HashMap<String, SavedOrder>);

impl SavedOrders {
    pub(crate) fn column(&self, column: &str) -> Option<&SavedOrder> {
        self.0.get(column)
    }

    /// The index at which its own column's saved order keeps the card `fact` describes
    /// ([`SavedOrder::kept`]). `None` when the list does not keep it, and for an archived
    /// card or a run's card, which have no column of their own.
    #[must_use]
    pub fn index_of_fact(&self, fact: &WorkCardFacts) -> Option<usize> {
        let entry = OrderEntry::from(fact);
        if entry.archived_since.is_some() {
            return None;
        }
        self.index_of(entry.column?, entry.id, entry.pinned, entry.active)
    }

    /// The index at which `column`'s saved order keeps card `id`, pinned or not, whose
    /// latest activity is `active` ([`SavedOrder::kept`]).
    #[must_use]
    pub fn index_of(
        &self,
        column: &str,
        id: &NodeId,
        pinned: bool,
        active: Snapshot,
    ) -> Option<usize> {
        self.column(column)?.kept(id, pinned, active)
    }
}

impl WorkHead {
    /// The saved order of every column this head holds an order row for, or of `columns`
    /// alone. Only the rows read are decoded, so a bad row of another column fails nothing.
    ///
    /// # Errors
    /// A malformed order row among those read.
    pub fn saved_orders(
        &self,
        columns: Option<&BTreeSet<String>>,
    ) -> Result<SavedOrders, WorkError> {
        let keys: Option<BTreeSet<String>> =
            columns.map(|columns| columns.iter().map(|c| crate::order_key(c)).collect());
        let mut saved = HashMap::new();
        for id in self.ids_of(WorkNodeKind::Order) {
            // An order row's id ends in its column's order key.
            let key = id.as_str().rsplit('/').next().unwrap_or_default();
            if keys.as_ref().is_some_and(|keys| !keys.contains(key)) {
                continue;
            }
            let read = self.version(&id)?;
            let list = read.node.order.unwrap_or_default();
            saved.insert(
                read.node.body,
                SavedOrder::new(list, read.window.snapshot_start),
            );
        }
        Ok(SavedOrders(saved))
    }
}

impl WorkGraph {
    /// "Your order" as far as `cards` need it, with `ahead` laid over it: the order
    /// [`board_places_around_at`](Self::board_places_around_at) gives.
    ///
    /// # Errors
    /// As [`board_places_around_at`](Self::board_places_around_at).
    pub async fn board_order_around_at(
        &self,
        cards: &[WorkCardFacts],
        ahead: &DecisionsAhead,
        at: Snapshot,
    ) -> Result<BoardOrder, WorkError> {
        Ok(self.board_places_around_at(cards, ahead, at).await?.0)
    }
}
