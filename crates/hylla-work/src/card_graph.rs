//! [`WorkGraph::card_graph_at`]: one card and the cards around it, as a graph.
//!
//! The nodes are cards. The edges are a sub-card's place under its parent, a
//! link one card, or an entry on it, makes to another, and a wait: what a
//! card's duties are blocked by. A wait says "this cannot happen until that is
//! done". It is not a dependency, so a view draws it in its own style and never
//! lets it decide a card's level or column.
//!
//! The read is bounded. It reads the focus's own ties up to `max_ties` rows,
//! and its duties. It reads the rows of the cards those reach in one batch,
//! and shows the ones the reader may see, up to `max_cards`. Then it reads the
//! ties among the shown cards, up to `max_ties` rows again, and their duties in
//! one batch. Each cut is counted in [`CardGraphLeftOut`].
//!
//! A card the reader may not see and an id that holds no card at the pin are
//! one count, never named, so a reader cannot tell a private card from a gone
//! one. They are left out before `max_cards` cuts, so the bound tells a reader
//! nothing of them either.
//!
//! The cards that wait on the focus are not read: no stored edge leads from a
//! card to the duties that wait on it. [`CardGraph::waits_on_focus`] says so.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::num::NonZeroU32;

use futures::StreamExt;
use futures::TryStreamExt;
use futures::stream::BoxStream;
use hylla_model::{Edge, Node, NodeId, Snapshot};
use hylla_settings::BoardNames;
use hylla_storage::StorageError;

use crate::assignment::card_and_duty_of;
use crate::sight::Place;
use crate::{CardAt, CardDuties, Sight, WorkEdgeKind, WorkError, WorkGraph, WorkNodeKind, decode};

/// The caller's bounds on one card graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardGraphBounds {
    /// Cards shown, the focus included.
    pub max_cards: NonZeroU32,
    /// Parent and link rows read by each of the two tie reads: the one around
    /// the focus, which gives half to the rows out of it and half to the rows
    /// into it, what one leaves unused going to the other; and the one among
    /// the shown cards.
    pub max_ties: NonZeroU32,
}

/// What an edge between two cards means.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CardEdgeKind {
    /// `from` is a sub-card of `to`.
    Parent,
    /// `from`'s text, or an entry on it, links `to`.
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

/// Whether the cards that wait on the focus were read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitsOnFocus {
    /// Not read: finding them would read every duty on the board. A card that
    /// waits on the focus shows only when it is in the graph for another
    /// reason, so no such card is no proof that none waits.
    NotRead,
}

/// What the read left out. All zero and `false` means the graph is complete.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CardGraphLeftOut {
    /// Cards the reader may see past `max_cards`.
    pub cards: usize,
    /// Ids around the focus the reader is not shown: a card the reader may not
    /// see, or an id that holds no card at the pin. One count, so a reader
    /// cannot tell the two apart.
    pub not_shown: usize,
    /// A tie read stopped at `max_ties`, so more parents, sub-cards and links
    /// may exist.
    pub ties_unread: bool,
    /// Links to or from something that is neither a card nor an entry on one.
    pub links_elsewhere: usize,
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
    /// The focus first, then the cards around it the reader may see: its
    /// parent, its sub-cards, the cards it links, the cards that link it and
    /// the cards it waits on.
    pub cards: Vec<GraphCard>,
    /// The edges between those cards, by kind, then `from`, then `to`.
    pub edges: Vec<CardEdge>,
    /// Whether the cards that wait on the focus were read.
    pub waits_on_focus: WaitsOnFocus,
    /// What the read left out.
    pub left_out: CardGraphLeftOut,
}

/// The tie kinds a card graph draws.
const TIES: [WorkEdgeKind; 2] = [WorkEdgeKind::ChildOf, WorkEdgeKind::RefersTo];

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
        let max_ties = bounds.max_ties.get() as usize;

        let (out, into, cut) = self.ties_around(focus, max_ties, at).await?;
        left_out.ties_unread = cut;
        let focus_duties = self
            .card_duties_of_at(std::slice::from_ref(focus), at, sight, names)
            .await?
            .pop()
            .unwrap_or_default();
        let focus_waits = self.waits_of(&focus_duties, at, &mut left_out).await?;

        // Each tie around the focus, its far end taken to the card it is or
        // sits on, in the order a view lists them.
        let mut around: Vec<(CardEdgeKind, NodeId, NodeId)> = Vec::new();
        for kind in TIES {
            let edge_kind = edge_kind(kind);
            for edge in out.iter().filter(|e| is(e, kind)) {
                if let Some(to) = self.card_of(&edge.to, at, &mut left_out).await? {
                    around.push((edge_kind, focus.clone(), to));
                }
            }
            for edge in into.iter().filter(|e| is(e, kind)) {
                if let Some(from) = self.card_of(&edge.from, at, &mut left_out).await? {
                    around.push((edge_kind, from, focus.clone()));
                }
            }
        }
        around.extend(
            focus_waits
                .iter()
                .map(|on| (CardEdgeKind::Wait, focus.clone(), on.clone())),
        );
        // A tie of the focus to itself, through one of its own entries or
        // duties, draws nothing.
        around.retain(|(_, from, to)| from != to);
        let mut candidates: Vec<NodeId> = Vec::new();
        for (_, from, to) in &around {
            let other = if from == focus { to } else { from };
            if !candidates.contains(other) {
                candidates.push(other.clone());
            }
        }

        let mut rows = self.cards_at(&candidates, at).await?;
        let mut seen = Vec::new();
        for id in candidates {
            match rows.get(&id) {
                Some(row) if sees(sight, row.column.as_deref()) => seen.push(id),
                _ => left_out.not_shown += 1,
            }
        }
        let room = (bounds.max_cards.get() as usize).saturating_sub(1);
        left_out.cards = seen.len().saturating_sub(room);
        seen.truncate(room);

        let mut cards = vec![graph_card(focus.clone(), card)];
        for id in &seen {
            if let Some(row) = rows.remove(id) {
                cards.push(graph_card(id.clone(), row));
            }
        }
        let shown: HashSet<&NodeId> = cards.iter().map(|c| &c.id).collect();

        let mut edges: BTreeSet<(CardEdgeKind, NodeId, NodeId)> = around
            .into_iter()
            .filter(|(_, from, to)| shown.contains(from) && shown.contains(to))
            .collect();
        let mut tie_edges = Vec::new();
        let mut among = self.ties_from(&seen, at);
        left_out.ties_unread |= !take(&mut among, max_ties, &mut tie_edges).await?;
        drop(among);
        for edge in tie_edges {
            let to = match WorkNodeKind::of_id(&edge.to) {
                Some(WorkNodeKind::Card) => Some(edge.to.clone()),
                Some(kind) if kind.is_entry() => self.entry_card_at(&edge.to, at).await?,
                _ => None,
            };
            let Some(to) = to.filter(|to| *to != edge.from && shown.contains(to)) else {
                continue;
            };
            let kind = if is(&edge, WorkEdgeKind::ChildOf) {
                CardEdgeKind::Parent
            } else {
                CardEdgeKind::Link
            };
            edges.insert((kind, edge.from, to));
        }
        let duties = self.card_duties_of_at(&seen, at, sight, names).await?;
        for (id, duties) in seen.iter().zip(duties) {
            for on in self.waits_of(&duties, at, &mut left_out).await? {
                if on == *id {
                    continue;
                }
                if shown.contains(&on) {
                    edges.insert((CardEdgeKind::Wait, id.clone(), on));
                } else {
                    left_out.waits_elsewhere += 1;
                }
            }
        }
        left_out.waits_elsewhere += focus_waits
            .iter()
            .filter(|on| *on != focus && !shown.contains(on))
            .count();
        let edges = edges
            .into_iter()
            .map(|(kind, from, to)| CardEdge { from, to, kind })
            .collect();
        Ok(Some(CardGraph {
            cards,
            edges,
            waits_on_focus: WaitsOnFocus::NotRead,
            left_out,
        }))
    }

    /// The parent and link rows out of and into `focus`, `max` rows in all:
    /// half each way, and what one way leaves unused to the other. The last
    /// value is `true` when either read stopped at its share.
    async fn ties_around(
        &self,
        focus: &NodeId,
        max: usize,
        at: Snapshot,
    ) -> Result<(Vec<Edge>, Vec<Edge>, bool), WorkError> {
        let kinds = tie_kinds();
        let one = std::slice::from_ref(focus);
        let mut out = self
            .storage
            .edges_by_ids_at(&self.scope, one, false, &kinds, at);
        let mut into = self
            .storage
            .edges_by_ids_at(&self.scope, one, true, &kinds, at);
        let share = max / 2;
        let (mut outs, mut ins) = (Vec::new(), Vec::new());
        let out_whole = take(&mut out, share, &mut outs).await?;
        let in_budget = max - share + if out_whole { share - outs.len() } else { 0 };
        let in_whole = take(&mut into, in_budget, &mut ins).await?;
        drop(into);
        let out_whole = if !out_whole && in_whole && ins.len() < in_budget {
            take(&mut out, in_budget - ins.len(), &mut outs).await?
        } else {
            out_whole
        };
        Ok((outs, ins, !(out_whole && in_whole)))
    }

    /// The parent and link rows out of `ids` at `at`.
    fn ties_from(&self, ids: &[NodeId], at: Snapshot) -> BoxStream<'_, Result<Edge, StorageError>> {
        if ids.is_empty() {
            return Box::pin(futures::stream::empty());
        }
        self.storage
            .edges_by_ids_at(&self.scope, ids, false, &tie_kinds(), at)
    }

    /// The card `id` is, or the card an entry `id` sits on. Anything else is
    /// counted as a link elsewhere.
    async fn card_of(
        &self,
        id: &NodeId,
        at: Snapshot,
        left_out: &mut CardGraphLeftOut,
    ) -> Result<Option<NodeId>, WorkError> {
        let card = match WorkNodeKind::of_id(id) {
            Some(WorkNodeKind::Card) => Some(id.clone()),
            Some(kind) if kind.is_entry() => self.entry_card_at(id, at).await?,
            _ => None,
        };
        if card.is_none() {
            left_out.links_elsewhere += 1;
        }
        Ok(card)
    }

    /// The card rows of `ids` at `at`, read in one batch, each as
    /// [`card_at`](Self::card_at) reads it. An id that holds no card is
    /// absent.
    async fn cards_at(
        &self,
        ids: &[NodeId],
        at: Snapshot,
    ) -> Result<HashMap<NodeId, CardAt>, WorkError> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let rows: Vec<Node> = self
            .storage
            .nodes_by_ids_at(&self.scope, ids, at)
            .try_collect()
            .await?;
        let mut cards = HashMap::new();
        let mut runs = Vec::new();
        for row in rows {
            let node = decode(&row)?;
            if node.kind != WorkNodeKind::Card {
                continue;
            }
            if node.column.is_none() {
                runs.push(row.core.id.clone());
            }
            let column = node.column.clone();
            cards.insert(
                row.core.id.clone(),
                CardAt {
                    key: row.core.name.to_string(),
                    node,
                    column,
                },
            );
        }
        // A run's card sits in the column its body holds.
        if !runs.is_empty() {
            let steps: Vec<Edge> = self
                .storage
                .edges_by_ids_at(
                    &self.scope,
                    &runs,
                    false,
                    &[WorkEdgeKind::StepOf.as_str().to_owned()],
                    at,
                )
                .try_collect()
                .await?;
            for step in steps {
                if let Some(card) = cards.get_mut(&step.from) {
                    card.column = Some(card.node.body.clone());
                }
            }
        }
        Ok(cards)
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

/// Reads at most `budget` rows of `stream` into `into`. `true` when the
/// stream ended within the budget; `false` when the budget ran out first.
async fn take(
    stream: &mut BoxStream<'_, Result<Edge, StorageError>>,
    budget: usize,
    into: &mut Vec<Edge>,
) -> Result<bool, WorkError> {
    for _ in 0..budget {
        match stream.next().await {
            Some(edge) => into.push(edge?),
            None => return Ok(true),
        }
    }
    Ok(false)
}

fn tie_kinds() -> Vec<String> {
    TIES.iter().map(|k| k.as_str().to_owned()).collect()
}

fn edge_kind(kind: WorkEdgeKind) -> CardEdgeKind {
    if kind == WorkEdgeKind::ChildOf {
        CardEdgeKind::Parent
    } else {
        CardEdgeKind::Link
    }
}

fn graph_card(id: NodeId, row: CardAt) -> GraphCard {
    GraphCard {
        id,
        key: row.key,
        title: row.node.title,
        column: row.column,
        archived: row.node.archived,
    }
}

fn is(edge: &Edge, kind: WorkEdgeKind) -> bool {
    edge.relation_kind.as_deref() == Some(kind.as_str())
}

fn sees(sight: &Sight, column: Option<&str>) -> bool {
    sight.sees_place(Place::Card { column })
}
