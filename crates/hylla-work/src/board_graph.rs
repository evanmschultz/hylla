//! [`WorkGraph::board_graph_at`]: every card of the board the reader may
//! see, and the edges between them, as one graph.
//!
//! The nodes, edges and counts are a card graph's ([`crate::CardGraph`]):
//! an edge is a sub-card's place under its parent, a link one card, or an
//! entry on it, makes to another, or a wait of a card's duty. A wait never
//! decides a level or a column.
//!
//! The read is one pass, and the number of store reads it makes does not
//! grow with the board. It reads every card row at the pin once, and the
//! step rows of run cards in one more read when there are any; then the
//! parent and link rows out of every shown card in one read; the links their
//! thread entries make in up to three (the entries' `on` rows, the answers
//! to the questions among them, the entries' link rows); every duty row at
//! the pin in one; the five reads that judge which of the duties' blockers
//! the reader may be told of; and the cards of the entries those links and
//! blockers name in up to two. That is at most fourteen reads. Each streams
//! its rows in the store's own pages, so only the statements inside a read
//! grow with its rows, by the page size.
//!
//! A card the reader may not see and a card row that cannot be read are one
//! count, never named; a tie into either, or into an id that holds no card,
//! draws nothing and is not counted, so no count tells them apart.

use std::collections::{BTreeSet, HashSet};
use std::num::NonZeroU32;

use futures::TryStreamExt;
use hylla_model::{Node, NodeId, NodeQuery, Snapshot, SnapshotPredicate};
use hylla_settings::BoardNames;

use crate::card_graph::{Among, Around, graph_card, sees};
use crate::{
    CardEdge, CardEdgeKind, CardGraphLeftOut, GraphCard, Sight, WorkError, WorkGraph, WorkNodeKind,
};

/// Cards a board graph shows when the caller names no bound.
pub const BOARD_GRAPH_MAX_CARDS: NonZeroU32 = NonZeroU32::new(5_000).unwrap();
/// Parent and link edges a board graph shows when the caller names no bound.
pub const BOARD_GRAPH_MAX_TIES: NonZeroU32 = NonZeroU32::new(20_000).unwrap();

/// The caller's bounds on one board graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardGraphBounds {
    /// Cards shown. The cards kept are the first in id order, which is key
    /// order; the rest are counted in [`CardGraphLeftOut::cards`].
    pub max_cards: NonZeroU32,
    /// Parent and link edges shown. The edges kept are the first by kind,
    /// parents before links, then by `from`, then by `to`; the rest are
    /// counted in [`CardGraphLeftOut::ties`]. A wait is no tie: every wait
    /// between shown cards is kept.
    pub max_ties: NonZeroU32,
    /// Whether archived cards are taken in. The board's own card list leaves
    /// them out unless asked, and so does this read by default.
    pub include_archived: bool,
}

impl Default for BoardGraphBounds {
    fn default() -> Self {
        Self {
            max_cards: BOARD_GRAPH_MAX_CARDS,
            max_ties: BOARD_GRAPH_MAX_TIES,
            include_archived: false,
        }
    }
}

/// Every card of the board the reader may see, and the edges between them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardGraph {
    /// The cards shown, in id order.
    pub cards: Vec<GraphCard>,
    /// The edges between those cards, by kind, then `from`, then `to`.
    /// No edge names an entry: that is a card graph's focus alone.
    pub edges: Vec<CardEdge>,
    /// What the read left out. A card the reader may not see, or whose row
    /// cannot be read, is counted in `not_shown`; an archived card left out,
    /// in `archived`; a card past `max_cards`, in `cards`; a tie past
    /// `max_ties`, in `ties`, with `ties_unread` set. The other counts mean
    /// what they mean in a card graph.
    pub left_out: CardGraphLeftOut,
}

impl WorkGraph {
    /// Every card of the board at `at` that `sight` may see, and the
    /// parent, link and wait edges between them, within `bounds`.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn board_graph_at(
        &self,
        at: Snapshot,
        sight: &Sight,
        names: &BoardNames,
        bounds: &BoardGraphBounds,
    ) -> Result<BoardGraph, WorkError> {
        let mut left_out = CardGraphLeftOut::default();
        let rows: Vec<Node> = self
            .storage
            .nodes(NodeQuery {
                scope: Some(self.scope.clone()),
                kinds: vec![WorkNodeKind::Card.as_str().into()],
                snapshot: Some(SnapshotPredicate::At(at)),
                ..NodeQuery::default()
            })
            .try_collect()
            .await?;
        let read = rows.len();
        let mut rows = self.cards_of_rows(rows, at).await?;
        left_out.not_shown += read.saturating_sub(rows.len());

        let mut ids: Vec<NodeId> = rows.keys().cloned().collect();
        ids.sort();
        let mut seen = Vec::with_capacity(ids.len());
        for id in ids {
            let row = &rows[&id];
            if !sees(sight, row.column.as_deref()) {
                left_out.not_shown += 1;
            } else if row.node.archived && !bounds.include_archived {
                left_out.archived += 1;
            } else {
                seen.push(id);
            }
        }
        let room = bounds.max_cards.get() as usize;
        left_out.cards = seen.len().saturating_sub(room);
        seen.truncate(room);
        let cards: Vec<GraphCard> = seen
            .iter()
            .filter_map(|id| rows.remove(id).map(|row| graph_card(id.clone(), row)))
            .collect();

        let shown: HashSet<&NodeId> = seen.iter().collect();
        let duties = self.board_duties_at(&seen, at, sight, names).await?;
        let among = Among {
            from: &seen,
            shown: &shown,
            focus: None,
        };
        let mut edges: BTreeSet<Around> = BTreeSet::new();
        // Every tie is read, so the cut below can count what it leaves out.
        self.edges_among(&among, duties, usize::MAX, at, &mut edges, &mut left_out)
            .await?;
        let max_ties = bounds.max_ties.get() as usize;
        let mut ties = 0_usize;
        edges.retain(|(kind, ..)| {
            if *kind == CardEdgeKind::Wait {
                return true;
            }
            ties += 1;
            ties <= max_ties
        });
        left_out.ties = ties.saturating_sub(max_ties);
        left_out.ties_unread |= left_out.ties > 0;
        let edges = edges
            .into_iter()
            .map(|(kind, from, to, entry)| CardEdge {
                from,
                to,
                kind,
                entry,
            })
            .collect();
        Ok(BoardGraph {
            cards,
            edges,
            left_out,
        })
    }
}
