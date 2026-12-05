//! [`WorkGraph::card_graph_at`]: one card and the cards around it, as a graph.
//!
//! The nodes are cards. The edges are a sub-card's place under its parent, a
//! link one card, or an entry on it, makes to another, and a wait: what a
//! card's duties are blocked by. A wait says "this cannot happen until that is
//! done". It is not a dependency, so a view draws it in its own style and never
//! lets it decide a card's level or column.
//!
//! The read is bounded. It reads the focus's own ties, then the links the
//! thread entries on the focus make, then the links into those entries, up to
//! `max_ties` rows in all, and its duties. A link from another card to an
//! entry on the focus is a link to the focus, and its edge names the entry.
//! It reads the rows of the cards those reach in one batch, and shows the
//! ones the reader may see, up to `max_cards`. Then it reads the ties out
//! of the shown cards and the links their entries make, up to `max_ties` rows
//! again, and their duties in one batch. The cards of the entries met on the
//! way are read in one batch per stage. Each cut is counted in
//! [`CardGraphLeftOut`].
//!
//! A card the reader may not see, an id that holds no card at the pin, an
//! entry on no card and a card row that cannot be read are one count, never
//! named, so a reader cannot tell a private card from a gone or broken one.
//! They are left out before `max_cards` cuts, so the bound tells a reader
//! nothing of them either.
//!
//! The cards that wait on the focus are not read: no stored edge leads from a
//! card to the duties that wait on it. [`CardGraph::waits_on_focus`] says so.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::num::NonZeroU32;
use std::pin::Pin;

use futures::StreamExt;
use futures::TryStreamExt;
use futures::stream::{BoxStream, Peekable};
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
    /// Rows read by each of the two tie reads: the one around the focus, and
    /// the one out of the shown cards. Each reads parent and link rows first;
    /// around the focus half goes to the rows out of it and half to the rows
    /// into it, what one leaves unused going to the other. What is left goes
    /// to the links the thread entries on those cards make: the entries' `on`
    /// rows, the answers to the questions among them, and their link rows;
    /// around the focus, then the link rows into its entries.
    pub max_ties: NonZeroU32,
}

impl Default for CardGraphBounds {
    /// The bounds a client reads one card's graph with: 100 cards, the focus
    /// included, and 1,000 rows for each tie read.
    fn default() -> Self {
        Self {
            max_cards: NonZeroU32::new(100).expect("not zero"),
            max_ties: NonZeroU32::new(1_000).expect("not zero"),
        }
    }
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
    /// The thread entry on the focus that a link from another card names,
    /// when it names one of the focus's entries rather than the card.
    /// `None` for every other edge.
    pub entry: Option<NodeId>,
    /// How many stored links the edge stands for: the link rows the read
    /// took from `from`'s text and from the entries on it, each once. 1 for
    /// a parent or a wait edge. With [`CardGraphLeftOut::ties_unread`] set,
    /// more may exist.
    pub count: usize,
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
    /// see, an id that holds no card at the pin, an entry on no card, or a
    /// card row that cannot be read. One count, so a reader cannot tell them
    /// apart. Always zero in a board graph: it reads every card, so the count
    /// would be the number of cards hidden from the reader.
    pub not_shown: usize,
    /// A tie read stopped at `max_ties`, so more parents, sub-cards and links
    /// exist.
    pub ties_unread: bool,
    /// Links to or from something that is neither a card nor an entry on one.
    pub links_elsewhere: usize,
    /// Waits on a card outside the graph, or on something that is no card.
    pub waits_elsewhere: usize,
    /// Waits the reader may not be told of, as each card's duties count them.
    pub waits_out_of_sight: usize,
    /// Duty rows that could not be read, as each card's duties count them.
    pub duties_unreadable: usize,
    /// Archived cards the reader may see, left out of a board graph that does
    /// not take them in. A card graph never leaves a card out for this.
    pub archived: usize,
    /// Parent and link edges, in a board graph, from a shown card into a card
    /// the reader may see that the graph left out: archived and not taken in,
    /// or past `max_cards`. One a kind and pair of cards. Only the rows the
    /// tie reads took are counted, so with `ties_unread` set more may exist.
    /// A card graph never counts them.
    pub ties: usize,
}

/// One card and the cards around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardGraph {
    /// The focus first, then the cards around it the reader may see: its
    /// parent, its sub-cards, the cards it links, the cards that link it and
    /// the cards it waits on.
    pub cards: Vec<GraphCard>,
    /// The edges between those cards, by kind, then `from`, then `to`, then
    /// `entry`.
    pub edges: Vec<CardEdge>,
    /// Whether the cards that wait on the focus were read.
    pub waits_on_focus: WaitsOnFocus,
    /// What the read left out.
    pub left_out: CardGraphLeftOut,
}

/// The tie kinds a card graph draws.
const TIES: [WorkEdgeKind; 2] = [WorkEdgeKind::ChildOf, WorkEdgeKind::RefersTo];

/// One edge as the read gathers it: kind, `from`, `to` and the entry on the
/// focus a link into it names.
pub(crate) type Around = (CardEdgeKind, NodeId, NodeId, Option<NodeId>);

/// A stored parent or link row, by its `from` and `to`: the read around
/// the focus and the read out of the shown cards can both take one row, and
/// it counts once.
type Row = (NodeId, NodeId);

/// Each edge as the reads gather it, with the stored rows behind it. A wait
/// stands for no row.
pub(crate) type Gathered = BTreeMap<Around, BTreeSet<Row>>;

/// The edges `gathered` holds, in its order, each counting its rows.
pub(crate) fn card_edges(gathered: Gathered) -> Vec<CardEdge> {
    gathered
        .into_iter()
        .map(|((kind, from, to, entry), rows)| CardEdge {
            from,
            to,
            kind,
            entry,
            count: rows.len().max(1),
        })
        .collect()
}

/// The cards a read of the ties among shown cards starts from, and what it
/// may draw.
pub(crate) struct Among<'a> {
    /// The cards whose ties, entry links and duties are read.
    pub(crate) from: &'a [NodeId],
    /// Every card shown: an edge is drawn only between two of them.
    pub(crate) shown: &'a HashSet<&'a NodeId>,
    /// The card whose entries a link into one of them names, when the graph
    /// has a focus.
    pub(crate) focus: Option<&'a NodeId>,
    /// Cards the reader may see that the graph left out: a parent or link
    /// edge into one is counted in [`CardGraphLeftOut::ties`].
    pub(crate) kept_out: &'a HashSet<&'a NodeId>,
    /// Whether the parent rows are read before the link rows, each read
    /// alone, so a cut at the bound keeps every parent it can before a link.
    pub(crate) parents_first: bool,
}

/// A tie read whose next row can be looked at before it is taken.
type Ties<'a> = Peekable<BoxStream<'a, Result<Edge, StorageError>>>;

/// What the far end of a tie is.
enum Far {
    /// A card, or the card an entry sits on.
    Card(NodeId),
    /// An entry on no card at the pin.
    Gone,
    /// Neither a card nor an entry.
    Elsewhere,
}

impl WorkGraph {
    /// The graph around `focus` at `at`, as `sight` may see it. `None` when
    /// no card holds `focus` at the pin, or the reader may not see it.
    ///
    /// # Errors
    /// A malformed focus row, or storage failure.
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

        let mut budget = max_ties;
        let (out, into, ties_whole) = self.ties_around(focus, &mut budget, at).await?;
        let (focus_links, focus_entries, links_whole) = self
            .entry_links(std::slice::from_ref(focus), &mut budget, at)
            .await?;
        // A link into an entry on the focus is read only once every entry
        // was found, or the rows taken would say nothing of what is missing.
        let mut into_entries = Vec::new();
        let entries_whole = if links_whole && !focus_entries.is_empty() {
            self.take_into(
                &focus_entries,
                true,
                WorkEdgeKind::RefersTo,
                &mut budget,
                &mut into_entries,
                at,
            )
            .await?
        } else {
            links_whole
        };
        into_entries.retain(|e| is(e, WorkEdgeKind::RefersTo));
        left_out.ties_unread = !(ties_whole && entries_whole);
        let focus_duties = self
            .card_duties_of_at(std::slice::from_ref(focus), at, sight, names)
            .await?
            .pop()
            .unwrap_or_default();
        let ends: Vec<NodeId> = out
            .iter()
            .map(|e| e.to.clone())
            .chain(into.iter().map(|e| e.from.clone()))
            .chain(focus_links.iter().map(|(_, e)| e.to.clone()))
            .chain(into_entries.iter().map(|e| e.from.clone()))
            .chain(entry_blockers(&focus_duties))
            .collect();
        let entry_cards = self.entry_cards_at(&ends, at).await?;
        let focus_waits = waits_of(&focus_duties, &entry_cards, &mut left_out);

        // Each tie around the focus, its far end taken to the card it is or
        // sits on, in the order a view lists them, with the entry on the
        // focus a link into it names.
        // Each comes with the row it was read from; a wait with none.
        let mut around: Vec<(Around, Option<Row>)> = Vec::new();
        let mut gone: BTreeSet<NodeId> = BTreeSet::new();
        let mut place = |kind: CardEdgeKind, row: &Edge, outward: bool, entry: Option<&NodeId>| {
            let end = if outward { &row.to } else { &row.from };
            let row = Some((row.from.clone(), row.to.clone()));
            match far(end, &entry_cards) {
                Far::Card(other) if outward => {
                    around.push(((kind, focus.clone(), other, None), row))
                }
                Far::Card(other) => {
                    around.push(((kind, other, focus.clone(), entry.cloned()), row));
                }
                Far::Gone => {
                    gone.insert(end.clone());
                }
                Far::Elsewhere => left_out.links_elsewhere += 1,
            }
        };
        for kind in TIES {
            let edge_kind = edge_kind(kind);
            for edge in out.iter().filter(|e| is(e, kind)) {
                place(edge_kind, edge, true, None);
            }
            for edge in into.iter().filter(|e| is(e, kind)) {
                place(edge_kind, edge, false, None);
            }
        }
        for (_, edge) in &focus_links {
            place(CardEdgeKind::Link, edge, true, None);
        }
        for edge in &into_entries {
            place(CardEdgeKind::Link, edge, false, Some(&edge.to));
        }
        left_out.not_shown += gone.len();
        around.extend(
            focus_waits
                .iter()
                .map(|on| ((CardEdgeKind::Wait, focus.clone(), on.clone(), None), None)),
        );
        // A tie of the focus to itself, through one of its own entries or
        // duties, draws nothing.
        around.retain(|((_, from, to, _), _)| from != to);
        let mut candidates: Vec<NodeId> = Vec::new();
        let mut met: HashSet<&NodeId> = HashSet::new();
        for ((_, from, to, _), _) in &around {
            let other = if from == focus { to } else { from };
            if met.insert(other) {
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

        let mut edges = Gathered::new();
        for (edge, row) in around {
            let (_, from, to, _) = &edge;
            if shown.contains(from) && shown.contains(to) {
                edges.entry(edge).or_default().extend(row);
            }
        }
        let duties = self.card_duties_of_at(&seen, at, sight, names).await?;
        let kept_out = HashSet::new();
        let among = Among {
            from: &seen,
            shown: &shown,
            focus: Some(focus),
            kept_out: &kept_out,
            parents_first: false,
        };
        self.edges_among(&among, duties, max_ties, at, &mut edges, &mut left_out)
            .await?;
        left_out.waits_elsewhere += focus_waits
            .iter()
            .filter(|on| *on != focus && !shown.contains(on))
            .count();
        Ok(Some(CardGraph {
            cards,
            edges: card_edges(edges),
            waits_on_focus: WaitsOnFocus::NotRead,
            left_out,
        }))
    }

    /// Draws into `edges` the parent, link and wait edges out of
    /// `among.from` whose far end is a card of `among.shown`, each with the
    /// rows it was read from, and counts in `left_out` what it cannot draw.
    /// `duties` holds the duties of each card of `among.from`, in that
    /// order.
    ///
    /// It reads the parent and link rows out of those cards, up to `max_ties`
    /// rows, in one read or, with `among.parents_first`, the parent rows and
    /// then the link rows; then the links their thread entries make with what
    /// is left; then
    /// the cards of the entries those links and the duties' blockers name, in
    /// one batch. A link into an entry on the focus names the entry.
    pub(crate) async fn edges_among(
        &self,
        among: &Among<'_>,
        duties: Vec<CardDuties>,
        max_ties: usize,
        at: Snapshot,
        edges: &mut Gathered,
        left_out: &mut CardGraphLeftOut,
    ) -> Result<(), WorkError> {
        let mut budget = max_ties;
        let mut tie_edges = Vec::new();
        let reads: &[&[WorkEdgeKind]] = if among.parents_first {
            &[&[WorkEdgeKind::ChildOf], &[WorkEdgeKind::RefersTo]]
        } else {
            &[&TIES]
        };
        let mut ties_whole = true;
        for kinds in reads {
            let before = tie_edges.len();
            let mut ties = self.ties_from(among.from, kinds, at).peekable();
            ties_whole &= take(&mut ties, budget, &mut tie_edges).await?;
            budget -= tie_edges.len() - before;
        }
        let (links, _, links_whole) = self.entry_links(among.from, &mut budget, at).await?;
        left_out.ties_unread |= !(ties_whole && links_whole);
        let ends: Vec<NodeId> = tie_edges
            .iter()
            .map(|e| e.to.clone())
            .chain(links.iter().map(|(_, e)| e.to.clone()))
            .chain(duties.iter().flat_map(entry_blockers))
            .collect();
        let entry_cards = self.entry_cards_at(&ends, at).await?;
        let mut into_kept_out: BTreeSet<(CardEdgeKind, NodeId, NodeId)> = BTreeSet::new();
        let between = tie_edges
            .into_iter()
            .map(|edge| {
                let kind = if is(&edge, WorkEdgeKind::ChildOf) {
                    CardEdgeKind::Parent
                } else {
                    CardEdgeKind::Link
                };
                let row = (edge.from.clone(), edge.to.clone());
                (kind, edge.from, edge.to, row)
            })
            .chain(links.into_iter().map(|(card, edge)| {
                let row = (edge.from, edge.to.clone());
                (CardEdgeKind::Link, card, edge.to, row)
            }));
        for (kind, from, end, row) in between {
            let to = match far(&end, &entry_cards) {
                Far::Card(to) => to,
                // A link into a card the reader may not see is not counted
                // here, so a link into an entry on no card is not either: the
                // count would tell the two apart.
                Far::Gone => continue,
                Far::Elsewhere => {
                    left_out.links_elsewhere += 1;
                    continue;
                }
            };
            if to == from {
                continue;
            }
            if !among.shown.contains(&to) {
                if among.kept_out.contains(&to) {
                    into_kept_out.insert((kind, from, to));
                }
                continue;
            }
            // A link into an entry on the focus names the entry, as the read
            // around the focus names it, so the row both reads take is one
            // edge.
            let entry = (kind == CardEdgeKind::Link
                && among.focus.is_some_and(|focus| to == *focus)
                && end != to)
                .then_some(end);
            edges
                .entry((kind, from, to, entry))
                .or_default()
                .insert(row);
        }
        left_out.ties += into_kept_out.len();
        for (id, duties) in among.from.iter().zip(duties) {
            for on in waits_of(&duties, &entry_cards, left_out) {
                if on == *id {
                    continue;
                }
                if among.shown.contains(&on) {
                    edges
                        .entry((CardEdgeKind::Wait, id.clone(), on, None))
                        .or_default();
                } else {
                    left_out.waits_elsewhere += 1;
                }
            }
        }
        Ok(())
    }

    /// The parent and link rows out of and into `focus`, `budget` rows in
    /// all: half each way, and what one way leaves unused to the other.
    /// `budget` is lowered by the rows taken. The flag is `true` when both
    /// reads ended within their shares.
    async fn ties_around(
        &self,
        focus: &NodeId,
        budget: &mut usize,
        at: Snapshot,
    ) -> Result<(Vec<Edge>, Vec<Edge>, bool), WorkError> {
        let max = *budget;
        let kinds = tie_kinds();
        let one = std::slice::from_ref(focus);
        let mut out = self
            .storage
            .edges_by_ids_at(&self.scope, one, false, &kinds, at)
            .peekable();
        let mut into = self
            .storage
            .edges_by_ids_at(&self.scope, one, true, &kinds, at)
            .peekable();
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
        *budget = max - outs.len() - ins.len();
        Ok((outs, ins, out_whole && in_whole))
    }

    /// The rows of `kinds` out of `ids` at `at`, by `from`, then `to`.
    fn ties_from(
        &self,
        ids: &[NodeId],
        kinds: &[WorkEdgeKind],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Edge, StorageError>> {
        if ids.is_empty() {
            return Box::pin(futures::stream::empty());
        }
        let kinds: Vec<String> = kinds.iter().map(|k| k.as_str().to_owned()).collect();
        self.storage
            .edges_by_ids_at(&self.scope, ids, false, &kinds, at)
    }

    /// The links the thread entries on `cards` make at `at`, and those
    /// entries.
    ///
    /// Each link is the card its entry sits on and the entry's link row, in
    /// entry id order, then linked id order. The entries are every thread
    /// entry whose `on` row was read and, when that read ended within the
    /// bound, the answers to the questions among them, in id order.
    ///
    /// Links are stored on the entry that makes them, so it reads the
    /// entries' `on` rows into the cards, then the answers to the questions
    /// among them, then the entries' link rows, each a seek on the ids it
    /// names. All three take at most `budget` rows together, and `budget` is
    /// lowered by the rows taken. When the `on` or answer read stops at the
    /// bound, the reads after it are skipped and the links are empty; when
    /// the link read stops, the links are the rows it took. The flag is
    /// `true` when every read ran and ended within the bound.
    async fn entry_links(
        &self,
        cards: &[NodeId],
        budget: &mut usize,
        at: Snapshot,
    ) -> Result<(Vec<(NodeId, Edge)>, Vec<NodeId>, bool), WorkError> {
        if cards.is_empty() {
            return Ok((Vec::new(), Vec::new(), true));
        }
        let mut rows = Vec::new();
        let mut whole = self
            .take_into(cards, true, WorkEdgeKind::On, budget, &mut rows, at)
            .await?;
        let mut card_of: HashMap<NodeId, NodeId> = rows
            .into_iter()
            .filter(|e| is(e, WorkEdgeKind::On) && is_entry(&e.from))
            .map(|e| (e.from, e.to))
            .collect();
        let mut questions: Vec<NodeId> = card_of
            .keys()
            .filter(|id| WorkNodeKind::of_id(id) == Some(WorkNodeKind::Question))
            .cloned()
            .collect();
        questions.sort();
        if whole && !questions.is_empty() {
            let mut answers = Vec::new();
            whole = self
                .take_into(
                    &questions,
                    true,
                    WorkEdgeKind::Answers,
                    budget,
                    &mut answers,
                    at,
                )
                .await?;
            for answer in answers {
                if is(&answer, WorkEdgeKind::Answers)
                    && WorkNodeKind::of_id(&answer.from) == Some(WorkNodeKind::Answer)
                    && let Some(card) = card_of.get(&answer.to).cloned()
                {
                    card_of.insert(answer.from, card);
                }
            }
        }
        let mut entries: Vec<NodeId> = card_of.keys().cloned().collect();
        entries.sort();
        let mut links = Vec::new();
        if whole && !entries.is_empty() {
            whole = self
                .take_into(
                    &entries,
                    false,
                    WorkEdgeKind::RefersTo,
                    budget,
                    &mut links,
                    at,
                )
                .await?;
        }
        let links = links
            .into_iter()
            .filter_map(|edge| card_of.get(&edge.from).cloned().map(|card| (card, edge)))
            .collect();
        Ok((links, entries, whole))
    }

    /// Takes at most `budget` rows of `kind` into (`incoming`) or out of
    /// `ids` into `rows`, and lowers `budget` by them. `true` when the read
    /// ended within it.
    async fn take_into(
        &self,
        ids: &[NodeId],
        incoming: bool,
        kind: WorkEdgeKind,
        budget: &mut usize,
        rows: &mut Vec<Edge>,
        at: Snapshot,
    ) -> Result<bool, WorkError> {
        let before = rows.len();
        let mut stream = self
            .storage
            .edges_by_ids_at(&self.scope, ids, incoming, &[kind.as_str().to_owned()], at)
            .peekable();
        let whole = take(&mut stream, *budget, rows).await?;
        *budget -= rows.len() - before;
        Ok(whole)
    }

    /// The card each thread entry among `ids` sits on at `at`, from edges
    /// alone, as [`entry_card_at`](Self::entry_card_at) reads it for one: by
    /// its `on` row, or for an answer through its question's. One read takes
    /// the `on` and `answers` rows of every entry, and one more the `on` rows
    /// of the questions answered. An entry on no card, and every id that is no
    /// entry, is absent.
    async fn entry_cards_at(
        &self,
        ids: &[NodeId],
        at: Snapshot,
    ) -> Result<HashMap<NodeId, NodeId>, WorkError> {
        let mut entries: Vec<NodeId> = ids.iter().filter(|id| is_entry(id)).cloned().collect();
        entries.sort();
        entries.dedup();
        let mut cards = HashMap::new();
        if entries.is_empty() {
            return Ok(cards);
        }
        let rows: Vec<Edge> = self
            .storage
            .edges_by_ids_at(
                &self.scope,
                &entries,
                false,
                &[
                    WorkEdgeKind::On.as_str().to_owned(),
                    WorkEdgeKind::Answers.as_str().to_owned(),
                ],
                at,
            )
            .try_collect()
            .await?;
        let mut asked: HashMap<NodeId, NodeId> = HashMap::new();
        for edge in rows {
            if WorkNodeKind::of_id(&edge.from) == Some(WorkNodeKind::Answer) {
                if is(&edge, WorkEdgeKind::Answers) {
                    asked.entry(edge.from).or_insert(edge.to);
                }
            } else if is(&edge, WorkEdgeKind::On) {
                cards.entry(edge.from).or_insert(edge.to);
            }
        }
        if asked.is_empty() {
            return Ok(cards);
        }
        let mut questions: Vec<NodeId> = asked.values().cloned().collect();
        questions.sort();
        questions.dedup();
        let rows: Vec<Edge> = self
            .storage
            .edges_by_ids_at(
                &self.scope,
                &questions,
                false,
                &[WorkEdgeKind::On.as_str().to_owned()],
                at,
            )
            .try_collect()
            .await?;
        let mut on: HashMap<NodeId, NodeId> = HashMap::new();
        for edge in rows.into_iter().filter(|e| is(e, WorkEdgeKind::On)) {
            on.entry(edge.from).or_insert(edge.to);
        }
        for (answer, question) in asked {
            if let Some(card) = on.get(&question) {
                cards.insert(answer, card.clone());
            }
        }
        Ok(cards)
    }

    /// The card rows of `ids` at `at`, read in one batch, each as
    /// [`card_at`](Self::card_at) reads it. An id that holds no card is
    /// absent, and so is a row that cannot be read: it cannot say its column,
    /// so no reader is shown it, and its error, which names it, goes nowhere.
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
        self.cards_of_rows(rows, at).await
    }

    /// The cards `rows`, read at `at`, hold, each as
    /// [`card_at`](Self::card_at) reads it: a run's card takes its column from
    /// its body, which one read of the runs' step rows finds. A row that is no
    /// card, or cannot be read, is absent.
    pub(crate) async fn cards_of_rows(
        &self,
        rows: Vec<Node>,
        at: Snapshot,
    ) -> Result<HashMap<NodeId, CardAt>, WorkError> {
        let mut cards = HashMap::new();
        let mut runs = Vec::new();
        for row in rows {
            let node = match decode(&row) {
                Ok(node) => node,
                Err(error) if error.is_row_failure() => continue,
                Err(error) => return Err(error),
            };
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
}

/// The blockers of `duties` that are thread entries.
fn entry_blockers(duties: &CardDuties) -> impl Iterator<Item = NodeId> + '_ {
    duties
        .duties
        .iter()
        .flat_map(|duty| duty.blocked_by.iter())
        .filter(|id| is_entry(id))
        .cloned()
}

/// The cards `duties` wait on, each once: a card itself, the card a duty
/// sits on, the card an entry sits on. A blocker on no card is counted.
fn waits_of(
    duties: &CardDuties,
    entry_cards: &HashMap<NodeId, NodeId>,
    left_out: &mut CardGraphLeftOut,
) -> Vec<NodeId> {
    left_out.duties_unreadable += duties.unreadable;
    let mut cards = Vec::new();
    for duty in &duties.duties {
        left_out.waits_out_of_sight += duty.blocked_out_of_sight;
        for blocker in &duty.blocked_by {
            let card = match WorkNodeKind::of_id(blocker) {
                Some(WorkNodeKind::Card) => Some(blocker.clone()),
                Some(WorkNodeKind::Assignment) => card_and_duty_of(blocker).map(|(card, _)| card),
                Some(kind) if kind.is_entry() => entry_cards.get(blocker).cloned(),
                _ => None,
            };
            match card {
                Some(card) if !cards.contains(&card) => cards.push(card),
                Some(_) => {}
                None => left_out.waits_elsewhere += 1,
            }
        }
    }
    cards
}

/// What `id`, the far end of a tie, is.
fn far(id: &NodeId, entry_cards: &HashMap<NodeId, NodeId>) -> Far {
    match WorkNodeKind::of_id(id) {
        Some(WorkNodeKind::Card) => Far::Card(id.clone()),
        Some(kind) if kind.is_entry() => entry_cards.get(id).cloned().map_or(Far::Gone, Far::Card),
        _ => Far::Elsewhere,
    }
}

fn is_entry(id: &NodeId) -> bool {
    WorkNodeKind::of_id(id).is_some_and(WorkNodeKind::is_entry)
}

/// Hands at most `budget` rows of `stream` to `into`, then looks at one row
/// more and keeps it in the stream. `true` when the stream ended within the
/// budget; `false` when a row past it exists.
async fn take(
    stream: &mut Ties<'_>,
    budget: usize,
    into: &mut Vec<Edge>,
) -> Result<bool, WorkError> {
    for _ in 0..budget {
        match stream.next().await {
            Some(edge) => into.push(edge?),
            None => return Ok(true),
        }
    }
    match Pin::new(&mut *stream).peek().await {
        None => Ok(true),
        Some(Ok(_)) => Ok(false),
        Some(Err(_)) => match stream.next().await {
            Some(Err(error)) => Err(error.into()),
            _ => Ok(false),
        },
    }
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

pub(crate) fn graph_card(id: NodeId, row: CardAt) -> GraphCard {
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

pub(crate) fn sees(sight: &Sight, column: Option<&str>) -> bool {
    sight.sees_place(Place::Card { column })
}

#[cfg(test)]
mod tests {
    use super::CardGraphBounds;

    #[test]
    fn default_bounds_show_a_hundred_cards_and_read_a_thousand_ties() {
        let bounds = CardGraphBounds::default();
        assert_eq!(
            (bounds.max_cards.get(), bounds.max_ties.get()),
            (100, 1_000)
        );
    }
}
