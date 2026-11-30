//! [`WorkGraph::card_graph_at`]: one card and the cards around it, as a graph.
//!
//! The nodes are cards. The edges are a sub-card's place under its parent, a
//! link one card's text makes to another, and a wait: what a card's duties
//! are blocked by. A wait says "this cannot happen until that is done". It is
//! not a dependency, so a view draws it in its own style and never lets it
//! decide a card's level or column.
//!
//! The read is bounded: it names the focus's own edges and duties, reads the
//! cards they reach up to `max_cards`, and counts every card and wait it
//! leaves out. A reader who may not see a card is never told it; it is counted.

use std::collections::{BTreeSet, HashSet};
use std::num::NonZeroU32;

use futures::TryStreamExt;
use hylla_model::{Edge, NodeId, Snapshot};
use hylla_settings::BoardNames;

use crate::assignment::card_and_duty_of;
use crate::sight::Place;
use crate::{CardDuties, Sight, WorkEdgeKind, WorkError, WorkGraph, WorkNodeKind};

/// The caller's bound on one card graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardGraphBounds {
    /// Cards read, the focus included.
    pub max_cards: NonZeroU32,
}

/// What an edge between two cards means.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CardEdgeKind {
    /// `from` is a sub-card of `to`.
    Parent,
    /// `from`'s text links `to`.
    Link,
    /// A duty on `from` waits on `to`. A wait never decides a level or a
    /// column.
    Wait,
}

/// One edge between two cards of the graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardEdge {
    /// The sub-card, the linking card, or the waiting card.
    pub from: NodeId,
    /// The parent, the linked card, or the card waited on.
    pub to: NodeId,
    /// What the edge means.
    pub kind: CardEdgeKind,
}

/// One card of the graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphCard {
    /// The card's id.
    pub id: NodeId,
    /// The card's key.
    pub key: String,
    /// The card's title.
    pub title: Option<String>,
    /// The column it sits in.
    pub column: Option<String>,
    /// Whether it is archived.
    pub archived: bool,
}

/// What the read left out. All zero means the graph is complete.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CardGraphLeftOut {
    /// Cards past `max_cards`.
    pub cards: usize,
    /// Cards around the focus the reader may not see.
    pub out_of_sight: usize,
    /// Ids an edge or a duty names that hold no card at the pin.
    pub gone: usize,
    /// Waits on a card outside the graph, or on something that is no card.
    pub waits_elsewhere: usize,
    /// Waits the reader may not be told of, as each card's duties count them.
    pub waits_out_of_sight: usize,
    /// Duty rows that could not be read, as each card's duties count them.
    pub duties_unreadable: usize,
}

/// One card and the cards around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardGraph {
    /// The focus first, then its parent, its sub-cards, the cards it links,
    /// the cards that link it and the cards it waits on.
    pub cards: Vec<GraphCard>,
    /// The edges between those cards, by kind, then `from`, then `to`.
    pub edges: Vec<CardEdge>,
    /// What the read left out.
    pub left_out: CardGraphLeftOut,
}

impl WorkGraph {
    /// The graph around `focus` at `at`, as `sight` may see it. `None` when
    /// no card holds `focus` at the pin, or the reader may not see it.
    ///
    /// # Errors
    /// A malformed row, or storage failure.
    pub async fn card_graph_at(
        &self,
        focus: &NodeId,
        at: Snapshot,
        sight: &Sight,
        names: &BoardNames,
        bounds: &CardGraphBounds,
    ) -> Result<Option<CardGraph>, WorkError> {
        let Some(card) = self.card_at(focus, at).await? else {
            return Ok(None);
        };
        if !sees(sight, card.column.as_deref()) {
            return Ok(None);
        }
        let mut left_out = CardGraphLeftOut::default();

        let ties = [WorkEdgeKind::ChildOf, WorkEdgeKind::RefersTo];
        let out = self
            .card_ties_at(std::slice::from_ref(focus), false, &ties, at)
            .await?;
        let into = self
            .card_ties_at(std::slice::from_ref(focus), true, &ties, at)
            .await?;
        let focus_duties = self.card_duties_at(focus, at, sight, names).await?;
        let focus_waits = self.waits_of(&focus_duties, at, &mut left_out).await?;

        let mut around = vec![focus.clone()];
        for kind in ties {
            around.extend(out.iter().filter(|e| is(e, kind)).map(|e| e.to.clone()));
            around.extend(into.iter().filter(|e| is(e, kind)).map(|e| e.from.clone()));
        }
        around.extend(focus_waits.iter().cloned());
        let mut seen = HashSet::new();
        // A link may name a thread entry; only cards are nodes here.
        around.retain(|id| {
            WorkNodeKind::of_id(id) == Some(WorkNodeKind::Card) && seen.insert(id.clone())
        });
        let max = bounds.max_cards.get() as usize;
        left_out.cards = around.len().saturating_sub(max);
        around.truncate(max);

        let mut cards = Vec::with_capacity(around.len());
        for id in around {
            match self.card_at(&id, at).await? {
                None => left_out.gone += 1,
                Some(row) if !sees(sight, row.column.as_deref()) => left_out.out_of_sight += 1,
                Some(row) => cards.push(GraphCard {
                    id,
                    key: row.key,
                    title: row.node.title,
                    column: row.column,
                    archived: row.node.archived,
                }),
            }
        }
        let shown: HashSet<&NodeId> = cards.iter().map(|c| &c.id).collect();
        let ids: Vec<NodeId> = cards.iter().map(|c| c.id.clone()).collect();

        let mut edges = BTreeSet::new();
        for edge in self.card_ties_at(&ids, false, &ties, at).await? {
            if !shown.contains(&edge.to) {
                continue;
            }
            let kind = if is(&edge, WorkEdgeKind::ChildOf) {
                CardEdgeKind::Parent
            } else {
                CardEdgeKind::Link
            };
            edges.insert((kind, edge.from, edge.to));
        }
        for id in &ids {
            let waits = if id == focus {
                focus_waits.clone()
            } else {
                let duties = self.card_duties_at(id, at, sight, names).await?;
                self.waits_of(&duties, at, &mut left_out).await?
            };
            for on in waits {
                if shown.contains(&on) && on != *id {
                    edges.insert((CardEdgeKind::Wait, id.clone(), on));
                } else {
                    left_out.waits_elsewhere += 1;
                }
            }
        }
        let edges = edges
            .into_iter()
            .map(|(kind, from, to)| CardEdge { from, to, kind })
            .collect();
        Ok(Some(CardGraph {
            cards,
            edges,
            left_out,
        }))
    }

    /// The `kinds` edges out of `ids` (or into them, when `incoming`) at `at`.
    async fn card_ties_at(
        &self,
        ids: &[NodeId],
        incoming: bool,
        kinds: &[WorkEdgeKind],
        at: Snapshot,
    ) -> Result<Vec<Edge>, WorkError> {
        let kinds: Vec<String> = kinds.iter().map(|k| k.as_str().to_owned()).collect();
        Ok(self
            .storage
            .edges_by_ids_at(&self.scope, ids, incoming, &kinds, at)
            .try_collect()
            .await?)
    }

    /// The cards `duties` wait on, each once: a card itself, the card a duty
    /// sits on, the card an entry sits on. A blocker on no card is counted.
    async fn waits_of(
        &self,
        duties: &CardDuties,
        at: Snapshot,
        left_out: &mut CardGraphLeftOut,
    ) -> Result<Vec<NodeId>, WorkError> {
        left_out.duties_unreadable += duties.unreadable;
        let mut cards = Vec::new();
        for duty in &duties.duties {
            left_out.waits_out_of_sight += duty.blocked_out_of_sight;
            for blocker in &duty.blocked_by {
                let card = match WorkNodeKind::of_id(blocker) {
                    Some(WorkNodeKind::Card) => Some(blocker.clone()),
                    Some(WorkNodeKind::Assignment) => {
                        card_and_duty_of(blocker).map(|(card, _)| card)
                    }
                    Some(kind) if kind.is_entry() => self.entry_card_at(blocker, at).await?,
                    _ => None,
                };
                match card {
                    Some(card) if !cards.contains(&card) => cards.push(card),
                    Some(_) => {}
                    None => left_out.waits_elsewhere += 1,
                }
            }
        }
        Ok(cards)
    }
}

fn is(edge: &Edge, kind: WorkEdgeKind) -> bool {
    edge.relation_kind.as_deref() == Some(kind.as_str())
}

fn sees(sight: &Sight, column: Option<&str>) -> bool {
    sight.sees_place(Place::Card { column })
}
