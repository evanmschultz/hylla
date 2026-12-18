//! [`neighbourhood`] — a multi-hop subgraph, nodes AND the edges between them, in one
//! call.
//!
//! An agent asking "what is around X" must not pay one round trip per hop: each trip
//! is context spent re-establishing where it was. The walk here is the same batched
//! frontier BFS [`crate::analytics::shortest_path()`] runs — one edge read per frontier
//! node, never the whole scope's edge set — and it hands back what it walked.
//!
//! Every bound that cuts the answer is REPORTED in [`Truncation`]: the hop limit
//! (probed, so "stopped at the limit" and "nothing further exists" are told apart)
//! the node limit (with a lower bound on the nodes and edges it cut), and the per-node
//! edge cap (each hub it capped, with how many edges it showed). Nothing is dropped
//! silently.
//!
//! The pin binds BOTH halves of a hop. Nodes and edges retire independently, so an
//! open edge can point at an endpoint closed at the pin; every endpoint is admitted
//! only if the pin's node read holds it. The shared endpoint helper reads the rows of
//! the ids one level reaches, once per level and only those, so a small walk on a
//! large scope never pays for the scope; the same read supplies each node's name,
//! kind and veracity.

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;

use futures::StreamExt;
use hylla_model::{Edge, EdgeQuery, NodeId, Scope, SnapshotPredicate, Veracity};
use hylla_storage::Storage;

use crate::SearchError;
use crate::analytics::endpoint::{NodeLabel, open_node_labels_by_ids};

/// Which edges a hop follows, relative to the node being expanded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Edges leaving the node (`from` = node).
    Out,
    /// Edges arriving at the node (`to` = node).
    In,
    /// Both.
    Both,
}

impl Direction {
    fn follows_out(self) -> bool {
        matches!(self, Self::Out | Self::Both)
    }

    fn follows_in(self) -> bool {
        matches!(self, Self::In | Self::Both)
    }
}

/// The caller's bounds on one walk. Every field is explicit: a traversal is never
/// implicitly unbounded, and a default is the caller's to resolve and report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraversalBounds {
    /// Which edges a hop follows.
    pub direction: Direction,
    /// Follow only edges whose label (`relation_kind`, else family) is one of these;
    /// empty follows every edge.
    pub edge_kinds: Vec<String>,
    /// Hops from a start node.
    pub max_hops: NonZeroU32,
    /// Distinct nodes returned, starts included.
    pub max_nodes: NonZeroU32,
    /// Followable edges a hop takes from one node, per side it follows: edges
    /// whose far end is present at the pin and kept by the walk's kind filter.
    /// A side of at most `max_edges_per_node + 1` rows is taken whole; past that
    /// the walk reads on in batches, judging each far end, until it meets the
    /// first followable edge past the cap, only to learn that more exist. Rows
    /// to refused or absent nodes count against no cap. The store behind the
    /// stream fetches its rows a chunk at a time, so it may fetch more than the
    /// walk takes. Each capped side is reported in [`Truncation::capped_hubs`].
    pub max_edges_per_node: NonZeroU32,
}

/// A node whose edges on one side the walk stopped reading at
/// [`TraversalBounds::max_edges_per_node`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CappedHub {
    /// The node.
    pub id: NodeId,
    /// The side whose read was capped: [`Direction::Out`] or [`Direction::In`], never
    /// [`Direction::Both`].
    pub side: Direction,
    /// Followable edges the walk kept on that side: edges to nodes present at
    /// the pin and accepted by the kind filter.
    pub shown: usize,
    /// `Some(1)` means another followable edge was found. `None` means the
    /// scan stopped with unread rows whose eligibility is unknown.
    pub more: Option<usize>,
}

/// A per-node edge cap for a caller that wants every edge of today's graphs: a node
/// with fewer edges than this reads in full, and one with more is still bounded and
/// reported.
pub const WIDE_EDGE_CAP: NonZeroU32 = NonZeroU32::new(10_000).unwrap();

/// One node the walk admitted.
#[derive(Debug, Clone, PartialEq)]
pub struct SubgraphNode {
    /// The node.
    pub id: NodeId,
    /// Structural kind, from the node's own row at the pin.
    pub kind: String,
    /// Display name, from the node's own row at the pin.
    pub name: String,
    /// The node's durable external-fact weight, so a ranker reading this walk needs
    /// no second fetch.
    pub veracity: Option<Veracity>,
    /// Hops from the nearest start; `0` for a start.
    pub depth: u32,
    /// The node this one was first reached from; `None` for a start. A scope filter
    /// needs it to tunnel through a hidden intermediate.
    pub via: Option<NodeId>,
}

/// What the walk's bounds cut. All zero / `false` means the answer is complete.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Truncation {
    /// The walk stopped at `max_hops` while an admitted node at that depth still had a
    /// followable edge to a node present at the pin. Hop limit only: a walk that
    /// `max_nodes` stopped reports it in `nodes_cut`.
    pub depth_limited: bool,
    /// Distinct nodes adjacent to an admitted node that `max_nodes` kept out. A
    /// LOWER BOUND: a cut node is never expanded, so what lies past it is unread.
    /// Non-zero whenever `max_nodes` cut anything.
    pub nodes_cut: usize,
    /// Followable edges from an admitted node to a cut node. A lower bound, for
    /// the same reason.
    pub edges_cut: usize,
    /// Each node and side whose followable edges `max_edges_per_node` stopped
    /// reading, in the order the walk met them. The unread edges count in neither
    /// `nodes_cut` nor `edges_cut`.
    pub capped_hubs: Vec<CappedHub>,
    /// Distinct nodes, starts included, that the caller's kind filter refused
    /// ([`neighbourhood_kept`]) where the walk met them within its hop limit.
    /// They are never admitted, expanded or cut. A LOWER BOUND: a capped side
    /// stops reading at the first followable edge past its cap. Always zero for
    /// [`neighbourhood`].
    pub left_out: usize,
}

/// The walked neighbourhood.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Subgraph {
    /// Admitted nodes in first-reached order (breadth-first, starts first).
    pub nodes: Vec<SubgraphNode>,
    /// Every followable edge whose two endpoints were both admitted, each once.
    pub edges: Vec<Edge>,
    /// Starts absent at the pin. Reported rather than refused so a multi-start walk
    /// still answers for the starts that exist.
    pub missing_starts: Vec<NodeId>,
    /// What the bounds cut.
    pub truncation: Truncation,
}

/// Walks the neighbourhood of `starts` within `scope` AS OF `at`.
///
/// Breadth-first, so a node's `depth` is its distance from the NEAREST start, and a
/// node cut by `max_nodes` is always one at least as far out as every admitted one.
///
/// # Errors
/// Propagates any [`hylla_storage::StorageError`] from a node label read or an edge
/// read.
pub async fn neighbourhood(
    storage: &dyn Storage,
    scope: &Scope,
    at: SnapshotPredicate,
    starts: &[NodeId],
    bounds: &TraversalBounds,
) -> Result<Subgraph, SearchError> {
    neighbourhood_kept(storage, scope, at, starts, bounds, &|_| true).await
}

/// [`neighbourhood`] over only the nodes whose kind `keep` accepts, starts
/// included. A node it refuses is never admitted, expanded or cut, so it spends
/// none of `max_nodes` or of an edge cap, no path runs through it, and no edge
/// to it is returned. Each one the walk meets within its hop limit is counted
/// in [`Truncation::left_out`].
///
/// # Errors
/// As [`neighbourhood`].
pub async fn neighbourhood_kept(
    storage: &dyn Storage,
    scope: &Scope,
    at: SnapshotPredicate,
    starts: &[NodeId],
    bounds: &TraversalBounds,
    keep: &(dyn Fn(&str) -> bool + Send + Sync),
) -> Result<Subgraph, SearchError> {
    let max_nodes = bounds.max_nodes.get() as usize;
    let mut walk = Walk::default();
    let mut presence = Presence::default();
    presence.learn(storage, scope, Some(at), starts).await?;

    let calls = bounds.edge_kinds.is_empty() || bounds.edge_kinds.iter().any(|k| k == "calls");
    let calls_only =
        !bounds.edge_kinds.is_empty() && bounds.edge_kinds.iter().all(|k| k == "calls");
    let mut frontier = Vec::new();
    for start in starts {
        // Only physical siblings have non-call links of their own. A plain
        // alias already represented by a piece needs no second seed slot.
        if calls
            && !presence.seed_function(storage, scope, at, start).await?
            && (calls_only || !presence.present.contains_key(start))
        {
            continue;
        }
        let Some(label) = presence.present.get(start) else {
            if !walk.missing.contains(start) {
                walk.missing.push(start.clone());
            }
            continue;
        };
        if !keep(&label.kind) {
            walk.left_out.insert(start.clone());
            continue;
        }
        if walk.admitted.contains_key(start) {
            continue;
        }
        if walk.nodes.len() >= max_nodes {
            walk.cut.insert(start.clone());
            continue;
        }
        walk.admit(start.clone(), label, 0, None);
        frontier.push(start.clone());
    }

    let mut depth = 0u32;
    while !frontier.is_empty() {
        let expanding = depth < bounds.max_hops.get();
        // Non-call links retain their physical endpoints. If they reached
        // only a later piece, admit the call representative at the same
        // depth, before reading either side of any piece in this frontier.
        if calls && depth != 0 {
            let mut representatives = Vec::new();
            for node in &frontier {
                let mut focus = node.clone();
                presence
                    .calls
                    .resolve(storage, scope, at, &mut focus)
                    .await?;
                if !walk.admitted.contains_key(&focus) {
                    representatives.push((focus, node.clone()));
                }
            }
            let ids: Vec<_> = representatives.iter().map(|(id, _)| id.clone()).collect();
            presence.learn(storage, scope, Some(at), &ids).await?;
            for (id, survivor) in representatives {
                if walk.admitted.contains_key(&id) {
                    continue;
                }
                if walk.nodes.len() == max_nodes {
                    if let Some(pieces) = presence.calls.members.remove(&id) {
                        presence.calls.register(&survivor, pieces);
                    }
                    walk.cut.insert(id);
                    continue;
                }
                if let Some(label) = presence.present.get(&id) {
                    let via = walk.nodes[walk.admitted[&survivor]].via.clone();
                    walk.admit(id.clone(), label, depth, via);
                    frontier.push(id);
                }
            }
        }
        let mut hops = Vec::with_capacity(frontier.len());
        for node in &frontier {
            hops.push(
                followable(
                    storage,
                    scope,
                    at,
                    node,
                    bounds,
                    keep,
                    &mut presence,
                    &mut walk.truncation.capped_hubs,
                )
                .await?,
            );
        }
        let reached: Vec<NodeId> = hops
            .iter()
            .flatten()
            .map(|(_, neighbour)| neighbour.clone())
            .collect();
        presence.learn(storage, scope, Some(at), &reached).await?;

        let mut next = Vec::new();
        for (node, hop) in frontier.iter().zip(hops) {
            for (edge, neighbour) in hop {
                let Some(label) = presence.present.get(&neighbour) else {
                    continue;
                };
                if !keep(&label.kind) {
                    if expanding {
                        walk.left_out.insert(neighbour);
                    }
                    continue;
                }
                if walk.admitted.contains_key(&neighbour) {
                    walk.keep_edge(edge);
                    continue;
                }
                if !expanding {
                    walk.truncation.depth_limited = true;
                    continue;
                }
                if walk.nodes.len() >= max_nodes {
                    walk.cut.insert(neighbour);
                    walk.truncation.edges_cut += 1;
                    continue;
                }
                walk.admit(neighbour.clone(), label, depth + 1, Some(node.clone()));
                walk.keep_edge(edge);
                next.push(neighbour);
            }
        }
        if !expanding {
            break;
        }
        depth += 1;
        frontier = next;
    }

    walk.truncation.nodes_cut = walk.cut.len();
    walk.truncation.left_out = walk.left_out.len();
    Ok(Subgraph {
        nodes: walk.nodes,
        edges: walk.edges,
        missing_starts: walk.missing,
        truncation: walk.truncation,
    })
}

/// Only call links use these aliases. Containment and other relations
/// continue to describe physical rows. A named piece wins over piece zero.
#[derive(Default)]
struct CallGroups {
    unsplit: HashSet<NodeId>,
    aliases: HashMap<NodeId, NodeId>,
    members: HashMap<NodeId, Vec<NodeId>>,
}

impl CallGroups {
    fn register(&mut self, focus: &NodeId, pieces: Vec<NodeId>) {
        for piece in &pieces {
            self.unsplit.remove(piece);
            self.aliases.insert(piece.clone(), focus.clone());
        }
        self.members.insert(focus.clone(), pieces);
    }

    async fn pieces(
        &mut self,
        storage: &dyn Storage,
        scope: &Scope,
        at: SnapshotPredicate,
        id: &NodeId,
    ) -> Result<Vec<NodeId>, SearchError> {
        if self.unsplit.contains(id) {
            return Ok(Vec::new());
        }
        let pieces = super::function_text::call_pieces(storage, scope, at, id).await?;
        if pieces.is_empty() {
            self.unsplit.insert(id.clone());
        }
        Ok(pieces)
    }

    async fn resolve(
        &mut self,
        storage: &dyn Storage,
        scope: &Scope,
        at: SnapshotPredicate,
        id: &mut NodeId,
    ) -> Result<(), SearchError> {
        if !self.aliases.contains_key(id) {
            let pieces = self.pieces(storage, scope, at, id).await?;
            if let Some(first) = pieces.first().cloned() {
                self.register(&first, pieces);
            }
        }
        if let Some(alias) = self.aliases.get(id) {
            id.clone_from(alias);
        }
        Ok(())
    }
}

/// What the walk knows of node presence at its pin: the label of each id found
/// present, and each id found absent, so no id is read twice.
#[derive(Default)]
pub(super) struct Presence {
    calls: CallGroups,
    pub(super) present: HashMap<NodeId, NodeLabel>,
    absent: HashSet<NodeId>,
}

impl Presence {
    /// The first named piece represents the run. An absent plain name is an
    /// alias only when its first piece belongs to a verified run.
    async fn seed_function(
        &mut self,
        storage: &dyn Storage,
        scope: &Scope,
        at: SnapshotPredicate,
        start: &NodeId,
    ) -> Result<bool, SearchError> {
        let missing = !self.present.contains_key(start);
        let physical = if missing {
            start.piece(0)
        } else {
            start.clone()
        };
        if self.calls.aliases.contains_key(&physical) {
            return Ok(false);
        }
        let pieces = self.calls.pieces(storage, scope, at, &physical).await?;
        if !pieces.is_empty() {
            if missing {
                let mut labels = open_node_labels_by_ids(
                    storage,
                    scope,
                    std::slice::from_ref(&physical),
                    Some(at),
                )
                .await?;
                if let Some(label) = labels.remove(&physical) {
                    self.present.insert(start.clone(), label);
                    self.absent.remove(start);
                }
            }
            self.calls.register(start, pieces);
        }
        Ok(true)
    }

    /// Learn each possible middle function once, in the same batches as the
    /// BFS. Absence at the pin is handled by `learn`, not by aliasing.
    pub(super) async fn learn_functions(
        &mut self,
        storage: &dyn Storage,
        scope: &Scope,
        at: SnapshotPredicate,
        ids: &[NodeId],
    ) -> Result<(), SearchError> {
        let candidates: Vec<_> = ids
            .iter()
            .filter(|id| {
                self.present
                    .get(*id)
                    .is_some_and(|label| super::function_text::possible_piece(id, &label.kind))
                    && !self.calls.aliases.contains_key(*id)
                    && self.calls.unsplit.insert((*id).clone())
            })
            .cloned()
            .collect();
        for run in super::function_text::frontier_pieces(storage, scope, at, &candidates).await? {
            if let [only] = run.as_slice() {
                self.calls.unsplit.insert(only.clone());
            } else {
                let first = run[0].clone();
                self.calls.register(&first, run);
            }
        }
        Ok(())
    }

    pub(super) fn representative(&self, id: NodeId) -> NodeId {
        self.calls.aliases.get(&id).cloned().unwrap_or(id)
    }

    pub(super) fn expand(&self, id: NodeId, next: &mut Vec<NodeId>) {
        if let Some(pieces) = self.calls.members.get(&id) {
            next.extend_from_slice(pieces);
        } else {
            next.push(id);
        }
    }

    /// Reads the rows of every id in `ids` not judged yet, in one label read,
    /// at `at`, or at HEAD when it is `None`.
    pub(super) async fn learn(
        &mut self,
        storage: &dyn Storage,
        scope: &Scope,
        at: Option<SnapshotPredicate>,
        ids: &[NodeId],
    ) -> Result<(), SearchError> {
        let mut unknown = Vec::new();
        let mut seen = HashSet::new();
        for id in ids {
            if !self.present.contains_key(id) && !self.absent.contains(id) && seen.insert(id) {
                unknown.push(id.clone());
            }
        }
        if unknown.is_empty() {
            return Ok(());
        }
        let mut found = open_node_labels_by_ids(storage, scope, &unknown, at).await?;
        for id in unknown {
            match found.remove(&id) {
                Some(label) => {
                    self.present.insert(id, label);
                }
                None => {
                    self.absent.insert(id);
                }
            }
        }
        Ok(())
    }
}

/// The edges a hop from `node` may follow, paired with the endpoint each reaches,
/// at most `max_edges_per_node` followable ones a side. A side with more is
/// pushed onto `capped`. Edges to refused or absent nodes may ride along; the
/// walk drops them as it meets them.
#[allow(clippy::too_many_arguments)]
async fn followable(
    storage: &dyn Storage,
    scope: &Scope,
    at: SnapshotPredicate,
    node: &NodeId,
    bounds: &TraversalBounds,
    keep: &(dyn Fn(&str) -> bool + Send + Sync),
    presence: &mut Presence,
    capped: &mut Vec<CappedHub>,
) -> Result<Vec<(Edge, NodeId)>, SearchError> {
    let cap = bounds.max_edges_per_node.get() as usize;
    let mut out = Vec::new();
    for (follows, side, outgoing) in [
        (bounds.direction.follows_out(), Direction::Out, true),
        (bounds.direction.follows_in(), Direction::In, false),
    ] {
        if !follows {
            continue;
        }
        let (edges, cut) = read_followable_side(
            storage,
            scope,
            at,
            node,
            &bounds.edge_kinds,
            outgoing,
            cap,
            keep,
            presence,
        )
        .await?;
        if let Some((shown, more)) = cut {
            capped.push(CappedHub {
                id: node.clone(),
                side,
                shown,
                more,
            });
        }
        out.extend(edges.into_iter().map(|edge| {
            let far = if outgoing {
                edge.to.clone()
            } else {
                edge.from.clone()
            };
            (edge, far)
        }));
    }
    Ok(out)
}

/// The fewest rows a judged side reads after its first batch, so a long run of
/// rows to refused or absent nodes costs one label read per batch, not per row.
const LABEL_BATCH: usize = 256;

/// The rows a judged side reads at most, per followable edge it may show:
/// a side judged this far is reported as capped.
const JUDGED_ROWS_PER_SLOT: usize = 4;

/// The edges of `node` in one direction whose label is one of `edge_kinds`
/// (every edge when empty), at `at`, holding at most `cap` followable ones:
/// edges whose far end is present and kept by `keep`. A cut reports the
/// count shown and whether another followable edge was confirmed.
///
/// A side of at most `cap` rows is taken whole, unjudged, with no label read:
/// the walk judges each far end as it meets it. A side of `cap + 1` rows or
/// more is judged here in batches, through `presence`, so rows to refused or
/// absent nodes fill no cap. After the first batch of `cap + 1` rows, each
/// batch holds at least [`LABEL_BATCH`] rows, so the label reads stay few. The
/// judging ends at the first followable edge past the cap, or once
/// `JUDGED_ROWS_PER_SLOT * (cap + 1)` rows are judged: a side the ceiling
/// ends is reported as capped too, with the followable edges found so far,
/// though the rows past the ceiling may hold no followable edge.
#[allow(clippy::too_many_arguments)]
async fn read_followable_side(
    storage: &dyn Storage,
    scope: &Scope,
    at: SnapshotPredicate,
    node: &NodeId,
    edge_kinds: &[String],
    outgoing: bool,
    cap: usize,
    keep: &(dyn Fn(&str) -> bool + Send + Sync),
    presence: &mut Presence,
) -> Result<(Vec<Edge>, Option<(usize, Option<usize>)>), SearchError> {
    let far = |edge: &Edge| {
        if outgoing {
            edge.to.clone()
        } else {
            edge.from.clone()
        }
    };
    // Keep the named row's own links first. A plain alias has no physical
    // row; its entire run belongs in the one batched sibling read.
    let query = EdgeQuery {
        scope: Some(scope.clone()),
        kinds: edge_kinds.iter().map(|k| k.as_str().into()).collect(),
        from: outgoing.then(|| node.clone()),
        to: (!outgoing).then(|| node.clone()),
        snapshot: Some(at),
        ..Default::default()
    };
    let members = presence.calls.members.get(node);
    let own = if presence
        .calls
        .aliases
        .get(node)
        .is_some_and(|id| id != node)
    {
        storage.edges_without_calls(query)
    } else if members.is_some_and(|pieces| !pieces.contains(node)) {
        futures::stream::empty().boxed()
    } else {
        storage.edges(query)
    };
    let siblings = members
        .into_iter()
        .flatten()
        .filter(|id| *id != node)
        .cloned()
        .collect::<Vec<_>>();
    let calls = match at {
        SnapshotPredicate::At(pin) if !siblings.is_empty() => {
            storage.edges_by_ids_at(scope, &siblings, !outgoing, &["calls".into()], pin)
        }
        _ => futures::stream::empty().boxed(),
    };
    let mut rows = own.chain(calls);
    let mut linked = HashSet::new();
    let ceiling = (cap + 1).saturating_mul(JUDGED_ROWS_PER_SLOT);
    let mut taken = Vec::new();
    let mut followed = 0usize;
    let mut judged = 0usize;
    let mut raw_left = ceiling.saturating_mul(4);
    loop {
        let want = if judged == 0 {
            cap + 1
        } else {
            (cap + 1 - followed).max(LABEL_BATCH).min(ceiling - judged)
        };
        let mut batch = Vec::with_capacity(want);
        // Budget physical rows separately. One lookahead distinguishes exact
        // exhaustion from an unread tail of unknown logical size.
        while batch.len() < want && raw_left > 0 {
            let Some(row) = rows.next().await else { break };
            raw_left -= 1;
            let mut edge = row?;
            if edge.label() == "calls" {
                let (near, other) = if outgoing {
                    (&mut edge.from, &mut edge.to)
                } else {
                    (&mut edge.to, &mut edge.from)
                };
                near.clone_from(node);
                presence.calls.resolve(storage, scope, at, other).await?;
                if !linked.insert(other.clone()) {
                    continue;
                }
            }
            batch.push(edge);
        }
        judged += batch.len();
        let ended = batch.len() < want && raw_left > 0;
        if ended && taken.is_empty() {
            return Ok((batch, None));
        }
        let ids: Vec<NodeId> = batch.iter().map(far).collect();
        presence.learn(storage, scope, Some(at), &ids).await?;
        for edge in batch {
            let follows = presence
                .present
                .get(&far(&edge))
                .is_some_and(|label| keep(&label.kind));
            if follows {
                if followed == cap {
                    return Ok((taken, Some((followed, Some(1)))));
                }
                followed += 1;
            }
            taken.push(edge);
        }
        if ended {
            return Ok((taken, None));
        }
        if raw_left == 0 || judged >= ceiling {
            let cut = rows.next().await.transpose()?.map(|_| (followed, None));
            return Ok((taken, cut));
        }
    }
}

/// The edges of `node` in one direction whose label is one of `edge_kinds`
/// (every edge when empty), at `at` or at HEAD when it is `None`, at most `cap`
/// of them, and whether at least one more exists. It takes at most `cap + 1`
/// rows from the edge stream.
pub(super) async fn read_side(
    storage: &dyn Storage,
    scope: &Scope,
    at: Option<SnapshotPredicate>,
    node: &NodeId,
    edge_kinds: &[String],
    outgoing: bool,
    cap: usize,
) -> Result<(Vec<Edge>, bool), SearchError> {
    let mut edges = storage.edges(EdgeQuery {
        scope: Some(scope.clone()),
        kinds: edge_kinds.iter().map(|k| k.as_str().into()).collect(),
        from: outgoing.then(|| node.clone()),
        to: (!outgoing).then(|| node.clone()),
        snapshot: at,
        version: None,
        git: None,
    });
    let mut taken = Vec::new();
    while let Some(edge) = edges.next().await {
        let edge = edge?;
        if taken.len() == cap {
            return Ok((taken, true));
        }
        taken.push(edge);
    }
    Ok((taken, false))
}

/// Calls identify a pair of functions even when the pieces opened at different
/// snapshots. Other links retain their window: a both-direction walk
/// meets the same row from each end, and it is returned once.
type EdgeKey = (NodeId, NodeId, &'static str, Option<String>, i64);

fn edge_key(edge: &Edge) -> EdgeKey {
    (
        edge.from.clone(),
        edge.to.clone(),
        edge.edge_family.as_str(),
        edge.relation_kind.as_ref().map(ToString::to_string),
        if edge.label() == "calls" {
            0
        } else {
            edge.version.snapshot_start.value()
        },
    )
}

#[derive(Default)]
struct Walk {
    nodes: Vec<SubgraphNode>,
    admitted: HashMap<NodeId, usize>,
    edges: Vec<Edge>,
    edge_keys: HashSet<EdgeKey>,
    cut: HashSet<NodeId>,
    missing: Vec<NodeId>,
    left_out: HashSet<NodeId>,
    truncation: Truncation,
}

impl Walk {
    fn admit(&mut self, id: NodeId, label: &NodeLabel, depth: u32, via: Option<NodeId>) {
        self.admitted.insert(id.clone(), self.nodes.len());
        self.nodes.push(SubgraphNode {
            id,
            kind: label.kind.clone(),
            name: label.name.clone(),
            veracity: label.veracity,
            depth,
            via,
        });
    }

    fn keep_edge(&mut self, edge: Edge) {
        if self.edge_keys.insert(edge_key(&edge)) {
            self.edges.push(edge);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, EdgeFamily, Node, NodeCore, NodeIdBuilder,
        Snapshot, SnapshotWindow,
    };
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::analytics::counting_storage::CountingNodeRows;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/neighbourhood-fixture", "main").unwrap()
    }

    fn node_at(artifact: &ArtifactRef, segment: &str, snap: i64) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: "code.Function".into(),
                name: segment.into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(snap).unwrap()),
            enrichment: None,
            position: None,
        }
    }

    fn node(artifact: &ArtifactRef, segment: &str) -> Node {
        node_at(artifact, segment, 1)
    }

    fn edge_at(from: &Node, to: &Node, verb: &str, snap: i64) -> Edge {
        Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some(verb.into()),
            scope: from.core.scope.clone(),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::committed(snap).unwrap()),
        }
    }

    fn edge(from: &Node, to: &Node, verb: &str) -> Edge {
        edge_at(from, to, verb, 1)
    }

    async fn store(nodes: Vec<Node>, edges: Vec<Edge>) -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(artifact()),
                evict_file_paths: Vec::new(),
                nodes,
                edges,
            })
            .await
            .expect("apply");
        storage
    }

    fn at1() -> SnapshotPredicate {
        SnapshotPredicate::At(Snapshot::committed(1).unwrap())
    }

    fn bounds(direction: Direction, hops: u32, nodes: u32) -> TraversalBounds {
        TraversalBounds {
            direction,
            edge_kinds: Vec::new(),
            max_hops: NonZeroU32::new(hops).unwrap(),
            max_nodes: NonZeroU32::new(nodes).unwrap(),
            max_edges_per_node: NonZeroU32::new(1_000).unwrap(),
        }
    }

    fn names(sub: &Subgraph) -> Vec<(String, u32)> {
        sub.nodes
            .iter()
            .map(|n| (n.name.clone(), n.depth))
            .collect()
    }

    fn edge_pairs(sub: &Subgraph) -> Vec<(String, String, String)> {
        let mut pairs: Vec<_> = sub
            .edges
            .iter()
            .map(|e| {
                (
                    e.from.as_str().rsplit('/').next().unwrap().to_string(),
                    e.to.as_str().rsplit('/').next().unwrap().to_string(),
                    e.label().to_string(),
                )
            })
            .collect();
        pairs.sort();
        pairs
    }

    /// caller → hub → callee, plus `other` calling the hub. The fixture every
    /// direction test reads.
    async fn hub_fixture() -> (SqliteStorage, Vec<Node>) {
        let a = artifact();
        let caller = node(&a, "caller");
        let hub = node(&a, "hub");
        let callee = node(&a, "callee");
        let other = node(&a, "other");
        let edges = vec![
            edge(&caller, &hub, "calls"),
            edge(&hub, &callee, "calls"),
            edge(&other, &hub, "imports"),
        ];
        let nodes = vec![caller, hub, callee, other];
        (store(nodes.clone(), edges).await, nodes)
    }

    fn piece(id: &str, start: u64) -> Node {
        let mut n = hylla_test_support::fixtures::make_located_node(
            &artifact(),
            id,
            Snapshot::committed(1).unwrap().value(),
            "1111111111111111",
        );
        n.core.name = "run".into();
        n.core.kind = "code.method".into();
        let span = n.core.locator.as_mut().unwrap();
        span.start_byte = start;
        span.end_byte = start + 10;
        n
    }

    #[tokio::test]
    async fn containment_before_a_recursive_call_keeps_every_callee() {
        let a = artifact();
        let root = node(&a, "root");
        let parts = [piece("run_0", 0), piece("run_1", 10), piece("run_2", 20)];
        let target = node(&a, "target");
        let mut edges: Vec<_> = parts
            .iter()
            .map(|part| {
                let mut link = edge(&root, part, "calls");
                link.edge_family = EdgeFamily::Contains;
                link.relation_kind = None;
                link
            })
            .collect();
        edges.push(edge(&parts[0], &parts[1], "calls"));
        edges.push(edge(&parts[2], &target, "calls"));
        let mut nodes = parts.to_vec();
        nodes.extend([root.clone(), target]);
        let storage = store(nodes, edges).await;
        let walk = neighbourhood(
            &storage,
            &Scope::Artifact(a),
            at1(),
            &[root.core.id],
            &bounds(Direction::Out, 2, 5),
        )
        .await
        .unwrap();
        let calls: Vec<_> = edge_pairs(&walk)
            .into_iter()
            .filter(|e| e.2 == "calls")
            .collect();
        assert_eq!(
            calls,
            vec![
                ("run_0".into(), "run_0".into(), "calls".into()),
                ("run_0".into(), "target".into(), "calls".into())
            ]
        );
    }

    #[tokio::test]
    async fn a_later_piece_reached_first_names_calls_by_piece_zero() {
        let a = artifact();
        let root = node(&a, "root");
        let first = piece("run_0", 0);
        let last = piece("run_1", 10);
        let target = node(&a, "target");
        let edges = vec![edge(&root, &last, "imports"), edge(&last, &target, "calls")];
        let start = root.core.id.clone();
        let db = store(vec![root, first.clone(), last, target], edges).await;
        let walk = neighbourhood(
            &db,
            &Scope::Artifact(a),
            at1(),
            &[start],
            &bounds(Direction::Out, 2, 4),
        )
        .await
        .unwrap();
        let call = walk.edges.iter().find(|e| e.label() == "calls").unwrap();
        assert_eq!(call.from, first.core.id);
        assert!(walk.nodes.iter().any(|n| n.id == call.from && n.depth == 1));
    }

    #[tokio::test]
    async fn cutting_piece_zero_preserves_a_call_back_to_an_admitted_node() {
        let root = node(&artifact(), "root");
        let first = piece("run_0", 0);
        let last = piece("run_1", 10);
        let edges = vec![edge(&root, &last, "imports"), edge(&first, &root, "calls")];
        let db = store(vec![root.clone(), first, last.clone()], edges).await;
        let walk = neighbourhood(
            &db,
            &Scope::Artifact(artifact()),
            at1(),
            std::slice::from_ref(&root.core.id),
            &bounds(Direction::Out, 2, 2),
        )
        .await
        .unwrap();
        assert_eq!(walk.truncation.nodes_cut, 1);
        assert!(
            walk.edges
                .iter()
                .any(|e| e.from == last.core.id && e.to == root.core.id && e.label() == "calls")
        );
    }

    #[tokio::test]
    async fn repeated_calls_and_secondary_rows_do_not_report_a_cut() {
        let a = artifact();
        let target = node(&a, "target");
        let parts: Vec<_> = (0..13)
            .map(|n| piece(&format!("run_{n}"), n * 10))
            .collect();
        let mut edges: Vec<_> = parts.iter().map(|p| edge(p, &target, "calls")).collect();
        edges.extend(parts.iter().skip(1).map(|p| edge(&parts[0], p, "calls")));
        let starts = [parts[1].core.id.clone(), parts[0].core.id.clone()];
        let mut nodes = parts;
        nodes.push(target);
        let db = CountingNodeRows::new(store(nodes, edges).await);
        let mut b = bounds(Direction::Out, 1, 3);
        b.max_edges_per_node = NonZeroU32::new(2).unwrap();
        let walk = neighbourhood(&db, &Scope::Artifact(a), at1(), &starts, &b)
            .await
            .unwrap();
        assert_eq!(walk.edges.len(), 2);
        assert_eq!(
            db.edge_rows.load(Ordering::SeqCst),
            25,
            "secondary calls read twice"
        );
        assert!(
            walk.truncation.capped_hubs.is_empty(),
            "{:?}",
            walk.truncation
        );
    }

    #[tokio::test]
    async fn sparse_group_keeps_the_named_pieces_own_links_before_sibling_calls() {
        let a = artifact();
        let target = node(&a, "target");
        let mut parts: Vec<_> = (0..80)
            .map(|n| piece(&format!("run_{n}"), n * 10))
            .collect();
        let start = parts[79].core.id.clone();
        let edges = vec![
            edge(&parts[0], &target, "calls"),
            edge(&parts[79], &target, "imports"),
        ];
        parts.push(target);
        let db = store(parts, edges).await;
        let mut b = bounds(Direction::Out, 1, 2);
        b.max_edges_per_node = NonZeroU32::new(1).unwrap();
        let walk = neighbourhood(&db, &Scope::Artifact(a), at1(), &[start], &b)
            .await
            .unwrap();
        assert_eq!(walk.edges[0].label(), "imports");
        assert_eq!(walk.truncation.capped_hubs[0].more, Some(1));
    }

    #[tokio::test]
    async fn later_links_between_present_nodes_are_absent_on_both_sides_of_a_split() {
        let head = piece("run_0", 0);
        let tail = piece("run_1", 10);
        let target = node(&artifact(), "target");
        let edges = vec![
            edge_at(&head, &target, "calls", 2),
            edge_at(&tail, &target, "calls", 2),
            edge_at(&tail, &target, "imports", 2),
        ];
        let starts = [head.core.id.clone(), tail.core.id.clone()];
        let db = store(vec![head, tail, target], edges).await;
        let walk = neighbourhood(
            &db,
            &Scope::Artifact(artifact()),
            at1(),
            &starts,
            &bounds(Direction::Both, 1, 3),
        )
        .await
        .unwrap();
        assert!(walk.edges.is_empty());
    }

    #[tokio::test]
    async fn duplicate_call_rows_stop_at_the_raw_scan_limit() {
        for (count, cut) in [(32, false), (64, true)] {
            let target = node(&artifact(), "target");
            let mut parts: Vec<_> = (0..count)
                .map(|n| piece(&format!("run_{n}"), n * 10))
                .collect();
            let start = parts[0].core.id.clone();
            let edges = parts.iter().map(|n| edge(n, &target, "calls")).collect();
            parts.push(target);
            let db = CountingNodeRows::new(store(parts, edges).await);
            let mut b = bounds(Direction::Out, 1, 3);
            b.max_edges_per_node = NonZeroU32::new(1).unwrap();
            let walk = neighbourhood(&db, &Scope::Artifact(artifact()), at1(), &[start], &b)
                .await
                .unwrap();
            assert_eq!(walk.edges.len(), 1);
            assert!(db.edge_rows.load(Ordering::SeqCst) <= 33);
            let caps: Vec<_> = walk
                .truncation
                .capped_hubs
                .iter()
                .map(|hub| (hub.shown, hub.more))
                .collect();
            assert_eq!(caps, if cut { vec![(1, None)] } else { vec![] });
        }
    }

    #[tokio::test]
    async fn a_numbered_name_costs_one_file_read_for_the_whole_walk() {
        let a = artifact();
        let target = piece("run_1", 10);
        let mut nodes: Vec<_> = (0..8).map(|i| node(&a, &format!("seed-{i}"))).collect();
        let edges = nodes.iter().map(|n| edge(n, &target, "calls")).collect();
        let starts: Vec<_> = nodes.iter().map(|n| n.core.id.clone()).collect();
        nodes.push(target);
        let db = CountingNodeRows::new(store(nodes, edges).await);
        let walk = neighbourhood(
            &db,
            &Scope::Artifact(a),
            at1(),
            &starts,
            &bounds(Direction::Out, 1, 10),
        )
        .await
        .unwrap();
        assert_eq!(walk.edges.len(), 8);
        // Nine labels and one located row to rule out a split.
        assert_eq!(db.node_rows.load(Ordering::SeqCst), 10);
    }

    #[tokio::test]
    async fn a_plain_seed_beside_a_piece_is_never_missing() {
        let a = artifact();
        let plain = node(&a, "run").core.id;
        let head = piece("run_0", 0);
        let tail = piece("run_1", 10);
        let target = node(&a, "target");
        let edges = vec![
            edge(&head, &target, "calls"),
            edge(&tail, &target, "imports"),
        ];
        let id = tail.core.id.clone();
        let db = store(vec![head, tail, target], edges).await;
        for seeds in [[id.clone(), plain.clone()], [plain, id]] {
            let walk = neighbourhood(
                &db,
                &Scope::Artifact(a.clone()),
                at1(),
                &seeds,
                &bounds(Direction::Out, 1, 3),
            )
            .await
            .unwrap();
            assert!(walk.missing_starts.is_empty(), "{:?}", walk.missing_starts);
            assert_eq!(walk.edges.len(), 2);
        }
    }

    #[tokio::test]
    async fn mixed_seeds_keep_physical_imports_but_share_calls_at_the_pin() {
        let a = artifact();
        let scope = Scope::Artifact(a.clone());
        let first = piece("run_0", 0);
        let mut second = piece("run_1", 10);
        second.version = second
            .version
            .close(Snapshot::committed(2).unwrap())
            .unwrap();
        let target = node(&a, "target");
        let edges = vec![
            edge(&first, &target, "calls"),
            edge(&second, &target, "calls"),
            edge(&second, &target, "imports"),
        ];
        let storage = store(vec![first.clone(), second.clone(), target], edges).await;
        for starts in [
            [first.core.id.clone(), second.core.id.clone()],
            [second.core.id.clone(), first.core.id.clone()],
        ] {
            let walk = neighbourhood(
                &storage,
                &scope,
                at1(),
                &starts,
                &bounds(Direction::Out, 1, 3),
            )
            .await
            .unwrap();
            let links: Vec<_> = walk.edges.iter().map(|e| (&e.from, e.label())).collect();
            assert!(links.contains(&(&second.core.id, "imports")), "{links:?}");
            assert!(links.contains(&(&starts[0], "calls")), "{links:?}");
            assert_eq!(links.len(), 2);
        }
    }

    #[tokio::test]
    async fn one_call_returns_the_nodes_and_the_edges_between_them() {
        let (storage, nodes) = hub_fixture().await;
        let sub = neighbourhood(
            &storage,
            &Scope::Artifact(artifact()),
            at1(),
            std::slice::from_ref(&nodes[1].core.id),
            &bounds(Direction::Both, 1, 50),
        )
        .await
        .expect("walk");
        assert_eq!(sub.nodes.len(), 4);
        assert_eq!(sub.nodes[0].name, "hub");
        assert_eq!(
            edge_pairs(&sub),
            vec![
                ("caller".into(), "hub".into(), "calls".into()),
                ("hub".into(), "callee".into(), "calls".into()),
                ("other".into(), "hub".into(), "imports".into()),
            ]
        );
        assert_eq!(sub.truncation, Truncation::default());
    }

    #[tokio::test]
    async fn direction_selects_incoming_or_outgoing_edges() {
        let (storage, nodes) = hub_fixture().await;
        let scope = Scope::Artifact(artifact());
        let hub = [nodes[1].core.id.clone()];

        let out = neighbourhood(
            &storage,
            &scope,
            at1(),
            &hub,
            &bounds(Direction::Out, 1, 50),
        )
        .await
        .expect("out");
        assert_eq!(names(&out), vec![("hub".into(), 0), ("callee".into(), 1)]);

        let incoming = neighbourhood(&storage, &scope, at1(), &hub, &bounds(Direction::In, 1, 50))
            .await
            .expect("in");
        assert_eq!(
            names(&incoming),
            vec![("hub".into(), 0), ("caller".into(), 1), ("other".into(), 1)]
        );
    }

    #[tokio::test]
    async fn an_edge_kind_filter_is_applied_in_the_same_call() {
        let (storage, nodes) = hub_fixture().await;
        let mut only_imports = bounds(Direction::Both, 2, 50);
        only_imports.edge_kinds = vec!["imports".into()];
        let sub = neighbourhood(
            &storage,
            &Scope::Artifact(artifact()),
            at1(),
            std::slice::from_ref(&nodes[1].core.id),
            &only_imports,
        )
        .await
        .expect("walk");
        assert_eq!(names(&sub), vec![("hub".into(), 0), ("other".into(), 1)]);
        assert_eq!(
            edge_pairs(&sub),
            vec![("other".into(), "hub".into(), "imports".into())]
        );
    }

    /// Hitting the hop limit with more graph beyond it is REPORTED; hitting it with
    /// nothing beyond is not — the probe is what tells the two apart.
    #[tokio::test]
    async fn the_hop_limit_is_reported_only_when_more_graph_lies_beyond_it() {
        let (storage, nodes) = hub_fixture().await;
        let scope = Scope::Artifact(artifact());
        let caller = [nodes[0].core.id.clone()];

        let short = neighbourhood(
            &storage,
            &scope,
            at1(),
            &caller,
            &bounds(Direction::Out, 1, 50),
        )
        .await
        .expect("short");
        assert_eq!(names(&short), vec![("caller".into(), 0), ("hub".into(), 1)]);
        assert!(short.truncation.depth_limited, "callee lies beyond hop 1");

        let long = neighbourhood(
            &storage,
            &scope,
            at1(),
            &caller,
            &bounds(Direction::Out, 5, 50),
        )
        .await
        .expect("long");
        assert_eq!(long.nodes.len(), 3);
        assert!(!long.truncation.depth_limited, "the walk ran dry first");
    }

    #[tokio::test]
    async fn the_node_limit_reports_what_it_cut() {
        let (storage, nodes) = hub_fixture().await;
        let sub = neighbourhood(
            &storage,
            &Scope::Artifact(artifact()),
            at1(),
            std::slice::from_ref(&nodes[1].core.id),
            &bounds(Direction::Both, 1, 2),
        )
        .await
        .expect("walk");
        assert_eq!(sub.nodes.len(), 2);
        assert_eq!(sub.truncation.nodes_cut, 2);
        assert_eq!(sub.truncation.edges_cut, 2);
        assert_eq!(sub.edges.len(), 1, "only the edge to the admitted node");
    }

    /// An edge onto a node that only exists AFTER the pin is not followed, and a
    /// start absent at the pin is reported rather than silently dropped.
    #[tokio::test]
    async fn the_pin_binds_both_endpoints_and_absent_starts_are_reported() {
        let a = artifact();
        let old = node(&a, "old");
        let later = node_at(&a, "later", 2);
        let storage = store(vec![old.clone()], vec![]).await;
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(a.clone()),
                evict_file_paths: Vec::new(),
                nodes: vec![later.clone()],
                edges: vec![edge_at(&old, &later, "calls", 2)],
            })
            .await
            .expect("apply band 2");
        let scope = Scope::Artifact(a);

        let at_one = neighbourhood(
            &storage,
            &scope,
            at1(),
            &[old.core.id.clone(), later.core.id.clone()],
            &bounds(Direction::Out, 3, 50),
        )
        .await
        .expect("pinned");
        assert_eq!(names(&at_one), vec![("old".into(), 0)]);
        assert!(at_one.edges.is_empty());
        assert_eq!(at_one.missing_starts, vec![later.core.id.clone()]);

        let at_two = neighbourhood(
            &storage,
            &scope,
            SnapshotPredicate::At(Snapshot::committed(2).unwrap()),
            std::slice::from_ref(&old.core.id),
            &bounds(Direction::Out, 3, 50),
        )
        .await
        .expect("band 2");
        assert_eq!(names(&at_two), vec![("old".into(), 0), ("later".into(), 1)]);
    }

    /// A walk of one hop on a scope of two hundred unrelated nodes reads the
    /// start, the two nodes it reaches, and the one node past the hop limit
    /// that tells it the limit cut something: four rows, never the scope.
    #[tokio::test]
    async fn a_small_walk_on_a_large_scope_reads_only_the_nodes_it_judges() {
        let a = artifact();
        let caller = node(&a, "caller");
        let hub = node(&a, "hub");
        let callee = node(&a, "callee");
        let far = node(&a, "far");
        let edges = vec![
            edge(&caller, &hub, "calls"),
            edge(&hub, &callee, "calls"),
            edge(&callee, &far, "calls"),
        ];
        let mut nodes = vec![caller, hub.clone(), callee, far];
        nodes.extend((0..200).map(|i| node(&a, &format!("unrelated-{i}"))));
        let storage = CountingNodeRows::new(store(nodes, edges).await);

        let sub = neighbourhood(
            &storage,
            &Scope::Artifact(a),
            at1(),
            std::slice::from_ref(&hub.core.id),
            &bounds(Direction::Both, 1, 50),
        )
        .await
        .expect("walk");

        assert_eq!(
            names(&sub),
            vec![
                ("hub".into(), 0),
                ("callee".into(), 1),
                ("caller".into(), 1)
            ]
        );
        assert!(sub.truncation.depth_limited, "far lies beyond hop 1");
        assert_eq!(
            storage.node_rows.load(Ordering::SeqCst),
            4,
            "hub, then callee and caller, then far: the walk reads the nodes it judges"
        );
    }
    /// A hub with five hundred callees, walked with a cap of forty edges a node,
    /// shows forty, says the hub has more, and takes at most forty-one edge rows.
    #[tokio::test]
    async fn a_hub_past_the_edge_cap_shows_the_cap_and_reports_more() {
        let a = artifact();
        let hub = node(&a, "hub");
        let callees: Vec<Node> = (0..500).map(|i| node(&a, &format!("callee-{i}"))).collect();
        let edges = callees.iter().map(|c| edge(&hub, c, "calls")).collect();
        let mut nodes = vec![hub.clone()];
        nodes.extend(callees);
        let storage = CountingNodeRows::new(store(nodes, edges).await);
        let mut capped = bounds(Direction::Out, 1, 1_000);
        capped.max_edges_per_node = NonZeroU32::new(40).unwrap();

        let sub = neighbourhood(
            &storage,
            &Scope::Artifact(a),
            at1(),
            std::slice::from_ref(&hub.core.id),
            &capped,
        )
        .await
        .expect("walk");

        assert_eq!(
            sub.nodes.len(),
            41,
            "the hub and the forty callees it shows"
        );
        assert_eq!(sub.edges.len(), 40);
        assert_eq!(
            sub.truncation,
            Truncation {
                capped_hubs: vec![CappedHub {
                    id: hub.core.id.clone(),
                    side: Direction::Out,
                    shown: 40,
                    more: Some(1),
                }],
                ..Truncation::default()
            }
        );
        assert!(
            storage.edge_rows.load(Ordering::SeqCst) <= 41,
            "the hub's read stops one row past the cap; took {}",
            storage.edge_rows.load(Ordering::SeqCst)
        );
    }

    /// A node with exactly as many edges as the cap is complete, not capped; each
    /// side of a both-ways walk is capped and reported on its own.
    #[tokio::test]
    async fn the_cap_reports_only_the_sides_it_cut() {
        let a = artifact();
        let hub = node(&a, "hub");
        let callees: Vec<Node> = (0..3).map(|i| node(&a, &format!("callee-{i}"))).collect();
        let callers: Vec<Node> = (0..5).map(|i| node(&a, &format!("caller-{i}"))).collect();
        let mut edges: Vec<Edge> = callees.iter().map(|c| edge(&hub, c, "calls")).collect();
        edges.extend(callers.iter().map(|c| edge(c, &hub, "calls")));
        let mut nodes = vec![hub.clone()];
        nodes.extend(callees);
        nodes.extend(callers);
        let storage = store(nodes, edges).await;
        let scope = Scope::Artifact(a);

        let cases = [
            ("out at the cap", Direction::Out, 3, 3, vec![]),
            (
                "out past the cap",
                Direction::Out,
                2,
                2,
                vec![(Direction::Out, 2)],
            ),
            (
                "in past the cap",
                Direction::In,
                3,
                3,
                vec![(Direction::In, 3)],
            ),
            (
                "both past the cap",
                Direction::Both,
                2,
                4,
                vec![(Direction::Out, 2), (Direction::In, 2)],
            ),
        ];
        for (case, direction, cap, shown_edges, expected) in cases {
            let mut b = bounds(direction, 1, 50);
            b.max_edges_per_node = NonZeroU32::new(cap).unwrap();
            let sub = neighbourhood(
                &storage,
                &scope,
                at1(),
                std::slice::from_ref(&hub.core.id),
                &b,
            )
            .await
            .expect(case);
            assert_eq!(sub.edges.len(), shown_edges, "{case}");
            let got: Vec<_> = sub
                .truncation
                .capped_hubs
                .iter()
                .map(|h| {
                    assert_eq!(h.id, hub.core.id, "{case}");
                    assert_eq!(h.more, Some(1), "{case}");
                    (h.side, h.shown)
                })
                .collect();
            assert_eq!(got, expected, "{case}");
        }
    }

    fn package(artifact: &ArtifactRef, segment: &str) -> Node {
        let mut package = node(artifact, segment);
        package.core.kind = "deps.Package.cargo".into();
        package
    }

    fn no_packages(kind: &str) -> bool {
        !hylla_model::is_lock_graph_kind(kind)
    }

    /// The edge cap counts only the edges the walk may follow: edges to nodes
    /// the kind filter refuses neither fill the cap nor count in `shown`, so a
    /// hub whose extra edges are all to packages is not reported as capped.
    #[tokio::test]
    async fn the_edge_cap_counts_only_edges_to_kept_nodes() {
        /// (case, packages, code callees, cap, capped shown, left out at least)
        type Case = (&'static str, usize, usize, u32, Option<usize>, usize);
        let cases: [Case; 4] = [
            ("packages past the cap, code within it", 5, 2, 3, None, 5),
            ("packages past the cap, code at it", 5, 3, 3, None, 5),
            ("code past the cap among packages", 5, 4, 3, Some(3), 0),
            ("no packages, code past the cap", 0, 4, 3, Some(3), 0),
        ];
        for (case, packages, code, cap, capped, left_out) in cases {
            let a = artifact();
            let hub = node(&a, "hub");
            let mut callees: Vec<Node> = (0..packages)
                .map(|i| package(&a, &format!("package-{i}")))
                .collect();
            callees.extend((0..code).map(|i| node(&a, &format!("callee-{i}"))));
            let edges = callees.iter().map(|c| edge(&hub, c, "calls")).collect();
            let mut nodes = vec![hub.clone()];
            nodes.extend(callees);
            let storage = store(nodes, edges).await;
            let mut b = bounds(Direction::Out, 1, 50);
            b.max_edges_per_node = NonZeroU32::new(cap).unwrap();

            let sub = neighbourhood_kept(
                &storage,
                &Scope::Artifact(a),
                at1(),
                std::slice::from_ref(&hub.core.id),
                &b,
                &no_packages,
            )
            .await
            .expect(case);

            let shown = capped.unwrap_or(code);
            assert_eq!(sub.nodes.len(), 1 + shown, "{case}");
            assert_eq!(sub.edges.len(), shown, "{case}");
            assert!(
                sub.nodes.iter().all(|n| no_packages(&n.kind)),
                "{case}: a package was admitted"
            );
            let got: Vec<_> = sub
                .truncation
                .capped_hubs
                .iter()
                .map(|h| (h.side, h.shown, h.more))
                .collect();
            let want: Vec<_> = capped
                .map(|shown| (Direction::Out, shown, Some(1)))
                .into_iter()
                .collect();
            assert_eq!(got, want, "{case}");
            assert!(
                sub.truncation.left_out >= left_out && sub.truncation.left_out <= packages,
                "{case}: left out {}",
                sub.truncation.left_out
            );
        }
    }

    /// A side whose cap fills early and whose other rows lead to refused nodes
    /// costs a few label reads, not one per row, and the ceiling on rows
    /// judged ends it as capped.
    #[tokio::test]
    async fn refused_rows_past_a_filled_cap_cost_few_label_reads() {
        let a = artifact();
        let hub = node(&a, "hub");
        let mut callees: Vec<Node> = (0..3).map(|i| node(&a, &format!("callee-{i}"))).collect();
        callees.extend((0..200).map(|i| package(&a, &format!("package-{i}"))));
        // Edge rows come in the order of the far ends' ids, so this one is last.
        callees.push(node(&a, "zz-callee"));
        let edges = callees.iter().map(|c| edge(&hub, c, "calls")).collect();
        let mut nodes = vec![hub.clone()];
        nodes.extend(callees);
        let storage = CountingNodeRows::new(store(nodes, edges).await);
        let mut b = bounds(Direction::Out, 1, 1_000);
        b.max_edges_per_node = NonZeroU32::new(3).unwrap();

        let sub = neighbourhood_kept(
            &storage,
            &Scope::Artifact(a),
            at1(),
            std::slice::from_ref(&hub.core.id),
            &b,
            &no_packages,
        )
        .await
        .expect("walk");

        let reads = storage.label_reads.load(Ordering::SeqCst);
        assert!(reads <= 4, "label reads: {reads}");
        let got: Vec<_> = sub
            .truncation
            .capped_hubs
            .iter()
            .map(|h| (h.side, h.more))
            .collect();
        assert_eq!(got, vec![(Direction::Out, None)]);
        assert!(sub.edges.len() <= 3, "edges: {}", sub.edges.len());
    }

    /// A start the kind filter refuses is counted, not dropped without a trace,
    /// and so is each refused node a hop meets.
    #[tokio::test]
    async fn refused_starts_and_neighbours_are_counted_as_left_out() {
        let a = artifact();
        let serde = package(&a, "serde");
        let tokio = package(&a, "tokio");
        let code = node(&a, "code");
        let storage = store(
            vec![serde.clone(), tokio.clone(), code.clone()],
            vec![edge(&code, &tokio, "calls")],
        )
        .await;

        let sub = neighbourhood_kept(
            &storage,
            &Scope::Artifact(a),
            at1(),
            &[serde.core.id.clone(), code.core.id.clone()],
            &bounds(Direction::Out, 1, 50),
            &no_packages,
        )
        .await
        .expect("walk");

        assert_eq!(names(&sub), vec![("code".into(), 0)]);
        assert!(sub.edges.is_empty());
        assert!(sub.missing_starts.is_empty(), "a refused start is present");
        assert_eq!(
            sub.truncation.left_out, 2,
            "serde as a start, tokio as a hop"
        );
    }
}
