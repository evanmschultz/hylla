//! [`flow_view()`]: what calls one focus node and what it calls, in columns.
//!
//! Callers sit in the columns below zero, callees in the columns above zero, and
//! the focus at zero: a node's column is its hop count from the focus, negative
//! on the up side. A client draws the columns as they come and decides none.
//!
//! Two sides answer it, never one walk both ways: a walk that follows both
//! directions from a callee would reach its other callers, which are neither
//! callers nor callees of the focus. The down side follows edges out of each
//! node, the up side edges into it, one hop at a time together, so a hop limit
//! per side, one shared node limit and the per-node edge cap bound both, and
//! every cut is reported.
//!
//! Each mode follows its own edge labels ([`FlowMode::edge_kinds`]). In every
//! mode an edge's `from` end is the upper end: a caller above its callee, an
//! importer above what it imports, a parent above the child it contains. No mode
//! follows `defines_value_of`.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;

use hylla_model::{DEPENDENCY_VERBS, Edge, EdgeFamily, NodeId, Scope, SnapshotPredicate};
use hylla_storage::Storage;
use serde::{Deserialize, Serialize};

use crate::SearchError;
use crate::analytics::neighbourhood::{Presence, read_side};

/// Hops a side walks when the request names none.
pub const DEFAULT_FLOW_HOPS: u32 = 1;
/// The most hops a side walks; a larger request is clamped to it.
pub const MAX_FLOW_HOPS: u32 = 3;
/// Nodes the answer holds, the focus included, when the request names no limit.
pub const DEFAULT_FLOW_NODES: u32 = 200;
/// The most nodes an answer holds; a larger request is clamped to it.
pub const MAX_FLOW_NODES: u32 = 500;
/// Edges a hop takes from one node, per side, when the request names no cap.
pub const DEFAULT_FLOW_EDGES_PER_NODE: u32 = 40;
/// The largest per-node edge cap; a larger request is clamped to it.
pub const MAX_FLOW_EDGES_PER_NODE: u32 = 100;
/// The most walks one flow runs. The first gives each side half of the node
/// limit. When one side's half cut a node and the other side's left room, a
/// second walk shares the limit; it ends with nothing cut or with no room left,
/// so a third could show no more.
pub const MAX_FLOW_WALKS: usize = 2;

const CALLS_KINDS: [&str; 1] = ["calls"];
const CONTAINS_KINDS: [&str; 1] = ["contains"];

/// Which edges the flow follows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlowMode {
    /// Calls only.
    #[default]
    Calls,
    /// Every dependency verb: imports, calls, references, implements and
    /// re-exports, so the flow answers "what does a change here reach".
    Deps,
    /// Containment: the parent up, the children down.
    Contains,
}

impl FlowMode {
    /// The edge labels this mode follows, as [`TraversalBounds::edge_kinds`](crate::analytics::TraversalBounds::edge_kinds)
    /// matches them: the verb of a `depends_on` edge, else the family.
    #[must_use]
    pub fn edge_kinds(self) -> &'static [&'static str] {
        match self {
            Self::Calls => &CALLS_KINDS,
            Self::Deps => &DEPENDENCY_VERBS,
            Self::Contains => &CONTAINS_KINDS,
        }
    }
}

/// What the caller asks for. Each limit left out takes its default, and each one
/// given is clamped to its range; [`FlowRequest::bounds`] says what was used.
/// An unknown key is refused naming it, so a misspelt limit never reads as its
/// default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlowRequest {
    /// The node the flow centres on.
    pub focus: NodeId,
    /// Which edges the flow follows.
    #[serde(default)]
    pub mode: FlowMode,
    /// Hops up to callers, 0 to [`MAX_FLOW_HOPS`]; 0 walks no callers.
    #[serde(default)]
    pub hops_up: Option<u32>,
    /// Hops down to callees, 0 to [`MAX_FLOW_HOPS`]; 0 walks no callees.
    #[serde(default)]
    pub hops_down: Option<u32>,
    /// Nodes the answer holds, the focus included, 1 to [`MAX_FLOW_NODES`].
    #[serde(default)]
    pub max_nodes: Option<u32>,
    /// Edges a hop takes from one node, per side, 1 to
    /// [`MAX_FLOW_EDGES_PER_NODE`].
    #[serde(default)]
    pub max_edges_per_node: Option<u32>,
}

/// The limits a [`FlowRequest`] resolves to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlowBounds {
    /// Hops up, 0 to [`MAX_FLOW_HOPS`].
    pub hops_up: u32,
    /// Hops down, 0 to [`MAX_FLOW_HOPS`].
    pub hops_down: u32,
    /// Nodes the answer holds, the focus included.
    pub max_nodes: NonZeroU32,
    /// Edges a hop takes from one node, per side.
    pub max_edges_per_node: NonZeroU32,
}

impl FlowRequest {
    /// The limits this request asks for, defaults filled and each clamped.
    #[must_use]
    pub fn bounds(&self) -> FlowBounds {
        let hops = |asked: Option<u32>| asked.unwrap_or(DEFAULT_FLOW_HOPS).min(MAX_FLOW_HOPS);
        let at_least_one = |asked: Option<u32>, default: u32, most: u32| {
            NonZeroU32::new(asked.unwrap_or(default).clamp(1, most)).unwrap_or(NonZeroU32::MIN)
        };
        FlowBounds {
            hops_up: hops(self.hops_up),
            hops_down: hops(self.hops_down),
            max_nodes: at_least_one(self.max_nodes, DEFAULT_FLOW_NODES, MAX_FLOW_NODES),
            max_edges_per_node: at_least_one(
                self.max_edges_per_node,
                DEFAULT_FLOW_EDGES_PER_NODE,
                MAX_FLOW_EDGES_PER_NODE,
            ),
        }
    }
}

/// One node of the flow.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FlowNode {
    /// The node.
    pub id: NodeId,
    /// Structural kind, from the node's own row at the pin.
    pub kind: String,
    /// Display name, from the node's own row at the pin.
    pub name: String,
    /// Hops from the focus: below zero up, above zero down, zero for the focus.
    pub column: i32,
    /// The node this one was reached through; it is one hop nearer the focus on
    /// this node's side, and it may be shown in a column of the other side.
    /// `None` for the focus.
    pub via: Option<NodeId>,
    /// This node is an up capped hub ([`FlowTruncation::capped_hubs`]): the edge
    /// cap stopped a read of its incoming edges, so an edge into it may be
    /// missing.
    pub more_up: bool,
    /// This node is a down capped hub ([`FlowTruncation::capped_hubs`]): the
    /// edge cap stopped a read of its outgoing edges, so an edge out of it may
    /// be missing.
    pub more_down: bool,
}

/// One edge of the flow, between two of its nodes, `from` the upper end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FlowEdge {
    /// The upper end.
    pub from: NodeId,
    /// The lower end.
    pub to: NodeId,
    /// The stored edge family.
    pub family: EdgeFamily,
    /// The dependency verb; `None` off `depends_on`.
    pub verb: Option<String>,
}

/// The side of the focus a capped read was on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FlowSide {
    /// Incoming edges: callers.
    Up,
    /// Outgoing edges: callees.
    Down,
}

/// A node whose edges on one side the walk stopped reading at the edge cap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FlowCappedHub {
    /// The node.
    pub id: NodeId,
    /// The side whose read was capped.
    pub side: FlowSide,
    /// Edge rows the walk took on that side; at least one more exists.
    pub shown: usize,
}

/// What the bounds cut. All zero, `false` and empty means the flow is whole.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct FlowTruncation {
    /// A node at the up side's hop limit has an incoming edge from a node that
    /// is neither shown nor cut, or has more incoming edges than the edge cap and
    /// is then an up capped hub too.
    pub depth_limited_up: bool,
    /// A node at the down side's hop limit has an outgoing edge to a node that
    /// is neither shown nor cut, or has more outgoing edges than the edge cap and
    /// is then a down capped hub too.
    pub depth_limited_down: bool,
    /// Distinct nodes within a side's hops of the focus, through shown nodes,
    /// that the node limit kept out of the flow; none of them is shown. A lower
    /// bound: a cut node is never expanded.
    pub nodes_cut: usize,
    /// Ordered pairs of a shown node and a cut node joined by an edge of the
    /// mode, each pair once, as the answer draws edges. A lower bound, for the
    /// same reason.
    pub edges_cut: usize,
    /// Each shown node and side whose edges the edge cap stopped reading, each
    /// node and side once, so an edge of the mode between two shown nodes is
    /// missing from the answer only where one of its ends is listed here. First
    /// each node a side read, by hop, its last hop included, the down side first
    /// within a hop, in the order met; then each node of the read for
    /// caller-to-callee edges, by id. A capped read at a side's last hop also
    /// sets that side's `depth_limited_*` flag.
    pub capped_hubs: Vec<FlowCappedHub>,
}

/// The flow around one focus node.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FlowView {
    /// The focus the request named.
    pub focus: NodeId,
    /// The nodes, by column, then by name, then by id.
    pub nodes: Vec<FlowNode>,
    /// Every stored edge of the mode between two of the nodes, except one past a
    /// node's edge cap, one per ordered pair of nodes, by `from` then `to`.
    pub edges: Vec<FlowEdge>,
    /// What the bounds cut.
    pub truncation: FlowTruncation,
    /// The focus is absent at the pin; the flow is then empty.
    pub missing_focus: bool,
}

/// The flow around `request.focus` within `scope` AS OF `at`: every node and
/// edge row is read at `at`. It places, limits and reports as
/// [`flow_view_at_head()`] does, which reads HEAD.
///
/// # Errors
/// As [`flow_view_at_head()`].
pub async fn flow_view(
    storage: &dyn Storage,
    scope: &Scope,
    at: SnapshotPredicate,
    request: &FlowRequest,
) -> Result<FlowView, SearchError> {
    flow(storage, scope, Some(at), request).await
}

/// The flow around `request.focus` within `scope` at HEAD: its open rows.
///
/// It reads with no snapshot predicate, as every HEAD read does, so it never
/// depends on how an open window's end is stored.
///
/// A node is shown once, in the column nearest the focus at which a side meets
/// it, and on a tie in the down column, even when the node limit kept it from
/// the side that met it there and the other side shows it. So a direct
/// recursion shows the other node once, as a callee.
///
/// A side walks on through a node the other side shows: it does not show that
/// node again, but reads its edges in its own direction and places the nodes
/// past it in its own columns, by its own hop count. So a node's `via` is the
/// node this one was reached through; it is one hop nearer the focus on this
/// node's side, and it may be shown in a column of the other side.
///
/// A node within a side's hops, through shown nodes, that is not shown is
/// counted cut, and a node past the side's last hop that is neither shown nor
/// cut sets that side's `depth_limited_*` flag. So a truncation of all zero,
/// `false` and empty means every node within the hops is shown.
///
/// The node limit is shared, and no answer holds more than `max_nodes`. Each
/// side first has half of the nodes after the focus, the odd one going down.
/// When one side's half cut a node and the other side's left room, the sides
/// share the limit instead, with room kept for each node the other side
/// reached. So while a node is cut, the answer holds `max_nodes` nodes, and at
/// most [`MAX_FLOW_WALKS`] walks run.
///
/// Every stored edge of the mode between two shown nodes is in the answer,
/// except one past a node's edge cap. The edges from a caller straight to a
/// callee, which neither side's own reads meet, take one more read per node of
/// the smaller side. Wherever a read stops at the edge cap, at any hop or in
/// that read, the node is a capped hub with its `more_*` flag set, so no edge
/// between two shown nodes is missing unmarked.
///
/// Every read is kept for the whole call, so no edge or node row is read twice,
/// whichever walk asks. Each node that any walk shows is read at most once in
/// each direction, at most `max_edges_per_node + 1` edge rows a read; one node
/// label row is read for the focus and for each distinct far end of an edge
/// kept, each id once. With R the nodes any walk shows (R is at most
/// [`MAX_FLOW_WALKS`] times `max_nodes`), that is at most
/// `2 * R * (max_edges_per_node + 1)` edge rows and `1 + 2 * R * max_edges_per_node`
/// label rows. No read is a read of the scope.
///
/// # Errors
/// Propagates any [`hylla_storage::StorageError`] from a node or edge read.
pub async fn flow_view_at_head(
    storage: &dyn Storage,
    scope: &Scope,
    request: &FlowRequest,
) -> Result<FlowView, SearchError> {
    flow(storage, scope, None, request).await
}

/// The flow at `at`, or at HEAD when `at` is `None`.
async fn flow(
    storage: &dyn Storage,
    scope: &Scope,
    at: Option<SnapshotPredicate>,
    request: &FlowRequest,
) -> Result<FlowView, SearchError> {
    let bounds = request.bounds();
    let kinds: Vec<String> = request
        .mode
        .edge_kinds()
        .iter()
        .map(|kind| (*kind).to_owned())
        .collect();
    let mut reads = Reads {
        storage,
        scope,
        at,
        kinds: &kinds,
        cap: bounds.max_edges_per_node.get() as usize,
        done: HashMap::new(),
        presence: Presence::default(),
    };
    let focus = &request.focus;
    reads.learn(std::slice::from_ref(focus)).await?;
    if !reads.presence.present.contains_key(focus) {
        return Ok(FlowView::missing(focus.clone()));
    }

    let sides = [
        Side {
            outgoing: true,
            sign: 1,
            hops: bounds.hops_down,
            name: FlowSide::Down,
        },
        Side {
            outgoing: false,
            sign: -1,
            hops: bounds.hops_up,
            name: FlowSide::Up,
        },
    ];
    let others = bounds.max_nodes.get() as usize - 1;
    let mut room = Room::Halves(match (bounds.hops_down > 0, bounds.hops_up > 0) {
        (true, true) => [others - others / 2, others / 2],
        (true, false) => [others, 0],
        (false, _) => [0, others],
    });
    let mut walks = 0;
    let (pass, mut audit) = loop {
        let pass = walk(&mut reads, focus, &sides, &room).await?;
        let audit = audit(&mut reads, focus, &sides, &pass.shown).await?;
        walks += 1;
        let cut = audit.cut.iter().any(|cut| !cut.is_empty());
        if !cut || pass.shown.len() > others || walks == MAX_FLOW_WALKS {
            break (pass, audit);
        }
        room = Room::Shared {
            others,
            kept: audit.whole_reach(),
        };
    };

    // An edge from a caller to a callee is an outgoing edge of an up node and an
    // incoming edge of a down node, so neither side's own reads meet it.
    let (mut ups, mut downs) = (Vec::new(), Vec::new());
    for (id, placed) in &pass.shown {
        match placed.column.cmp(&0) {
            Ordering::Less => ups.push(id.clone()),
            Ordering::Greater => downs.push(id.clone()),
            Ordering::Equal => {}
        }
    }
    let (mut across, outgoing, side) = if ups.len() <= downs.len() {
        (ups, true, FlowSide::Down)
    } else {
        (downs, false, FlowSide::Up)
    };
    across.sort();
    reads.read(&across, outgoing).await?;
    for id in &across {
        let Some(read) = reads.get(id, outgoing) else {
            continue;
        };
        if read.more
            && !audit
                .capped
                .iter()
                .any(|hub| hub.id == *id && hub.side == side)
        {
            audit.capped.push(FlowCappedHub {
                id: id.clone(),
                side,
                shown: read.edges.len(),
            });
        }
    }

    let (more_up, more_down) = (
        capped_ids(&audit.capped, FlowSide::Up),
        capped_ids(&audit.capped, FlowSide::Down),
    );

    let mut nodes: Vec<FlowNode> = pass
        .shown
        .iter()
        .filter_map(|(id, placed)| {
            let label = reads.presence.present.get(id)?;
            Some(FlowNode {
                id: id.clone(),
                kind: label.kind.clone(),
                name: label.name.clone(),
                column: placed.column,
                via: placed.via.clone(),
                more_up: more_up.contains(id),
                more_down: more_down.contains(id),
            })
        })
        .collect();
    nodes.sort_by(|a, b| (a.column, &a.name, &a.id).cmp(&(b.column, &b.name, &b.id)));
    let edges = pair_edges(
        reads
            .done
            .values()
            .flat_map(|read| &read.edges)
            .filter(|edge| {
                pass.shown.contains_key(&edge.from) && pass.shown.contains_key(&edge.to)
            }),
    );
    let cut: HashSet<&NodeId> = audit.cut.iter().flatten().collect();
    let truncation = FlowTruncation {
        depth_limited_up: audit.depth_limited[UP],
        depth_limited_down: audit.depth_limited[DOWN],
        nodes_cut: cut.len(),
        edges_cut: audit.cut_pairs.len(),
        capped_hubs: audit.capped,
    };

    Ok(FlowView {
        focus: focus.clone(),
        nodes,
        edges,
        truncation,
        missing_focus: false,
    })
}

const DOWN: usize = 0;
const UP: usize = 1;

/// One side of the flow: the edges it reads from each node and how far it goes.
#[derive(Clone, Copy)]
struct Side {
    /// It reads each node's outgoing edges; else the incoming ones.
    outgoing: bool,
    /// The sign of its columns.
    sign: i32,
    hops: u32,
    name: FlowSide,
}

/// One node's edges in one direction, at most the edge cap of them.
struct SideRead {
    edges: Vec<Edge>,
    /// The read stopped at the cap with at least one row left.
    more: bool,
}

/// Every edge and node read of one flow, each node and direction read once,
/// whichever walk asks for it.
struct Reads<'a> {
    storage: &'a dyn Storage,
    scope: &'a Scope,
    /// The pin; `None` reads HEAD.
    at: Option<SnapshotPredicate>,
    kinds: &'a [String],
    cap: usize,
    done: HashMap<(NodeId, bool), SideRead>,
    presence: Presence,
}

impl Reads<'_> {
    /// Reads the edges of each of `nodes` in one direction, unless already read,
    /// and learns which far ends are present at the pin.
    async fn read(&mut self, nodes: &[NodeId], outgoing: bool) -> Result<(), SearchError> {
        let mut reached = Vec::new();
        for node in nodes {
            let key = (node.clone(), outgoing);
            if self.done.contains_key(&key) {
                continue;
            }
            let (edges, more) = read_side(
                self.storage,
                self.scope,
                self.at,
                node,
                self.kinds,
                outgoing,
                self.cap,
            )
            .await?;
            reached.extend(edges.iter().map(|edge| far_end(edge, outgoing).clone()));
            self.done.insert(key, SideRead { edges, more });
        }
        self.learn(&reached).await
    }

    /// Learns which of `ids` are present at the pin, each id read once.
    async fn learn(&mut self, ids: &[NodeId]) -> Result<(), SearchError> {
        self.presence
            .learn(self.storage, self.scope, self.at, ids)
            .await
    }

    fn get(&self, node: &NodeId, outgoing: bool) -> Option<&SideRead> {
        self.done.get(&(node.clone(), outgoing))
    }

    fn present(&self, node: &NodeId) -> bool {
        self.presence.present.contains_key(node)
    }
}

/// The nodes whose edges on `side` the edge cap stopped reading.
fn capped_ids(capped: &[FlowCappedHub], side: FlowSide) -> HashSet<&NodeId> {
    capped
        .iter()
        .filter(|hub| hub.side == side)
        .map(|hub| &hub.id)
        .collect()
}

/// The end of `edge` a read in that direction reaches.
fn far_end(edge: &Edge, outgoing: bool) -> &NodeId {
    if outgoing { &edge.to } else { &edge.from }
}

/// Where a shown node sits.
struct Placed {
    column: i32,
    via: Option<NodeId>,
}

/// How one walk shares the node limit between the sides.
enum Room {
    /// Each side shows at most its own number of nodes, the focus not counted.
    Halves([usize; 2]),
    /// The sides show at most `others` nodes together, the focus not counted,
    /// and room stays kept for each node of `kept` until a side shows it.
    ///
    /// A side is refused a node only when the shown nodes and the kept ones
    /// not yet shown fill `others`. That sum never falls, so once a node is
    /// refused the answer ends full; and each kept node is shown, so while
    /// nothing is refused nothing is cut. Hence a second walk is never needed
    /// after a shared one.
    Shared {
        others: usize,
        kept: HashSet<NodeId>,
    },
}

/// One walk of both sides under one sharing of the node limit: what it shows.
#[derive(Default)]
struct Pass {
    shown: HashMap<NodeId, Placed>,
    /// Nodes each side showed, the focus not counted.
    used: [usize; 2],
}

/// What the bounds cut from one walk.
#[derive(Default)]
struct Audit {
    /// Nodes within each side's hops, through shown nodes, that are not shown.
    cut: [HashSet<NodeId>; 2],
    /// Shown nodes within each side's hops, through shown nodes, the focus not
    /// counted.
    reach: [HashSet<NodeId>; 2],
    /// Each (from, to) pair of an edge between a shown node and a cut one.
    cut_pairs: HashSet<(NodeId, NodeId)>,
    depth_limited: [bool; 2],
    capped: Vec<FlowCappedHub>,
}

impl Audit {
    /// The reach of every side that cut nothing: the nodes a shared walk keeps
    /// room for, so that side shows all it showed before.
    fn whole_reach(&self) -> HashSet<NodeId> {
        [DOWN, UP]
            .into_iter()
            .filter(|&s| self.cut[s].is_empty())
            .flat_map(|s| self.reach[s].iter().cloned())
            .collect()
    }
}

/// Walks both sides from `focus` under `room` and places the nodes it shows.
///
/// The sides go one hop at a time together, the down side first within a hop.
/// A side walks on through each node shown when it meets it, and through a node
/// it was refused that the other side shows in the same hop. A node shown after
/// a side was refused it sits where that side first met it, which is never
/// farther from the focus than where it was shown. Only the nodes a side walks
/// on from are read; the audit reads the last hop.
async fn walk(
    reads: &mut Reads<'_>,
    focus: &NodeId,
    sides: &[Side; 2],
    room: &Room,
) -> Result<Pass, SearchError> {
    let mut pass = Pass::default();
    pass.shown.insert(
        focus.clone(),
        Placed {
            column: 0,
            via: None,
        },
    );
    let mut kept_unshown = match room {
        Room::Halves(_) => 0,
        Room::Shared { kept, .. } => kept.len(),
    };
    let mut first_refused: HashMap<NodeId, Placed> = HashMap::new();
    let mut seen: [HashSet<NodeId>; 2] = [
        HashSet::from([focus.clone()]),
        HashSet::from([focus.clone()]),
    ];
    let mut frontiers: [Vec<NodeId>; 2] = sides.map(|side| {
        if side.hops > 0 {
            vec![focus.clone()]
        } else {
            Vec::new()
        }
    });
    let mut depth = 0u32;
    while frontiers.iter().any(|frontier| !frontier.is_empty()) {
        let mut refused: [Vec<NodeId>; 2] = [Vec::new(), Vec::new()];
        for s in [DOWN, UP] {
            let frontier = std::mem::take(&mut frontiers[s]);
            if frontier.is_empty() {
                continue;
            }
            let side = sides[s];
            let goes_on = depth + 1 < side.hops;
            reads.read(&frontier, side.outgoing).await?;
            let column = side.sign * i32::try_from(depth + 1).unwrap_or(i32::MAX);
            let mut next = Vec::new();
            for node in &frontier {
                let Some(read) = reads.get(node, side.outgoing) else {
                    continue;
                };
                for edge in &read.edges {
                    let neighbour = far_end(edge, side.outgoing);
                    if !reads.present(neighbour) || seen[s].contains(neighbour) {
                        continue;
                    }
                    if pass.shown.contains_key(neighbour) {
                        seen[s].insert(neighbour.clone());
                        next.push(neighbour.clone());
                        continue;
                    }
                    let admitted = match room {
                        Room::Halves(caps) => pass.used[s] < caps[s],
                        Room::Shared { others, kept } => {
                            kept.contains(neighbour)
                                || pass.shown.len() - 1 + kept_unshown < *others
                        }
                    };
                    let placed = || Placed {
                        column,
                        via: Some(node.clone()),
                    };
                    if !admitted {
                        first_refused
                            .entry(neighbour.clone())
                            .or_insert_with(placed);
                        refused[s].push(neighbour.clone());
                        continue;
                    }
                    if let Room::Shared { kept, .. } = room
                        && kept.contains(neighbour)
                    {
                        kept_unshown -= 1;
                    }
                    pass.used[s] += 1;
                    pass.shown.insert(neighbour.clone(), placed());
                    seen[s].insert(neighbour.clone());
                    next.push(neighbour.clone());
                }
            }
            if goes_on {
                frontiers[s] = next;
            }
        }
        for s in [DOWN, UP] {
            if depth + 1 >= sides[s].hops {
                continue;
            }
            for neighbour in std::mem::take(&mut refused[s]) {
                if pass.shown.contains_key(&neighbour) && seen[s].insert(neighbour.clone()) {
                    frontiers[s].push(neighbour);
                }
            }
        }
        depth += 1;
    }
    // A refusal never lifts within a walk, so a node shown after one was shown
    // by the other side, at the same hop or a later one.
    for (id, placed) in first_refused {
        if let Some(shown) = pass.shown.get_mut(&id) {
            *shown = placed;
        }
    }
    Ok(pass)
}

/// What the bounds cut from the walk that showed `shown`, judged by walking each
/// side from `focus` over the shown nodes alone.
///
/// A node within a side's hops that is not shown is cut. A node past a side's
/// last hop that is neither shown nor cut on either side sets that side's
/// `depth_limited_*` flag, as does a read at the last hop that stopped at the
/// edge cap. Every read the edge cap stopped is a capped hub.
async fn audit(
    reads: &mut Reads<'_>,
    focus: &NodeId,
    sides: &[Side; 2],
    shown: &HashMap<NodeId, Placed>,
) -> Result<Audit, SearchError> {
    let mut audit = Audit::default();
    let mut seen: [HashSet<NodeId>; 2] = [
        HashSet::from([focus.clone()]),
        HashSet::from([focus.clone()]),
    ];
    let mut frontiers: [Vec<NodeId>; 2] = sides.map(|side| {
        if side.hops > 0 {
            vec![focus.clone()]
        } else {
            Vec::new()
        }
    });
    // Each (side, from, to) of an edge from a node at its side's last hop to a
    // node not shown; judged once every cut is known.
    let mut past: Vec<(usize, (NodeId, NodeId), NodeId)> = Vec::new();
    let mut depth = 0u32;
    while frontiers.iter().any(|frontier| !frontier.is_empty()) {
        for s in [DOWN, UP] {
            let frontier = std::mem::take(&mut frontiers[s]);
            if frontier.is_empty() {
                continue;
            }
            let side = sides[s];
            let within = depth < side.hops;
            reads.read(&frontier, side.outgoing).await?;
            let mut next = Vec::new();
            for node in &frontier {
                let Some(read) = reads.get(node, side.outgoing) else {
                    continue;
                };
                if read.more {
                    audit.capped.push(FlowCappedHub {
                        id: node.clone(),
                        side: side.name,
                        shown: read.edges.len(),
                    });
                    if !within {
                        audit.depth_limited[s] = true;
                    }
                }
                for edge in &read.edges {
                    let neighbour = far_end(edge, side.outgoing);
                    if !reads.present(neighbour) {
                        continue;
                    }
                    let pair = (edge.from.clone(), edge.to.clone());
                    if shown.contains_key(neighbour) {
                        if within && seen[s].insert(neighbour.clone()) {
                            next.push(neighbour.clone());
                        }
                    } else if within {
                        audit.cut[s].insert(neighbour.clone());
                        audit.cut_pairs.insert(pair);
                    } else {
                        past.push((s, pair, neighbour.clone()));
                    }
                }
            }
            frontiers[s] = next;
        }
        depth += 1;
    }
    for (s, pair, neighbour) in past {
        if audit.cut.iter().any(|cut| cut.contains(&neighbour)) {
            audit.cut_pairs.insert(pair);
        } else {
            audit.depth_limited[s] = true;
        }
    }
    for s in [DOWN, UP] {
        seen[s].remove(focus);
    }
    audit.reach = seen;
    Ok(audit)
}

impl FlowView {
    fn missing(focus: NodeId) -> Self {
        Self {
            focus,
            nodes: Vec::new(),
            edges: Vec::new(),
            truncation: FlowTruncation::default(),
            missing_focus: true,
        }
    }
}

/// One edge per ordered pair of nodes. Where several stored edges join the same
/// pair, the one first by family and then by verb is kept, so the choice does not
/// depend on read order; `calls` sorts before every other dependency verb.
fn pair_edges<'e>(edges: impl Iterator<Item = &'e Edge>) -> Vec<FlowEdge> {
    let mut all: Vec<FlowEdge> = edges
        .map(|edge| FlowEdge {
            from: edge.from.clone(),
            to: edge.to.clone(),
            family: edge.edge_family,
            verb: edge.relation_kind.as_ref().map(ToString::to_string),
        })
        .collect();
    all.sort_by(|a, b| {
        (&a.from, &a.to, a.family.as_str(), &a.verb).cmp(&(
            &b.from,
            &b.to,
            b.family.as_str(),
            &b.verb,
        ))
    });
    all.dedup_by(|later, kept| later.from == kept.from && later.to == kept.to);
    all
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Node, NodeCore, NodeIdBuilder, Snapshot,
        SnapshotWindow,
    };
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::analytics::counting_storage::CountingNodeRows;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/flow-view-fixture", "main").unwrap()
    }

    fn scope() -> Scope {
        Scope::Artifact(artifact())
    }

    fn node(name: &str) -> Node {
        let artifact = artifact();
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact).segment(name).build(),
                scope: Scope::Artifact(artifact),
                kind: "code.Function".into(),
                name: name.into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
            enrichment: None,
            position: None,
        }
    }

    fn edge(from: &Node, to: &Node, family: EdgeFamily, verb: Option<&str>) -> Edge {
        Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: family,
            relation_kind: verb.map(Into::into),
            scope: from.core.scope.clone(),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
        }
    }

    fn uses(from: &Node, to: &Node, verb: &str) -> Edge {
        edge(from, to, EdgeFamily::DependsOn, Some(verb))
    }

    fn calls(from: &Node, to: &Node) -> Edge {
        uses(from, to, "calls")
    }

    async fn store(nodes: Vec<Node>, edges: Vec<Edge>) -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope: scope(),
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

    fn ask(focus: &Node) -> FlowRequest {
        FlowRequest {
            focus: focus.core.id.clone(),
            mode: FlowMode::Calls,
            hops_up: None,
            hops_down: None,
            max_nodes: None,
            max_edges_per_node: None,
        }
    }

    /// A key the request does not know is refused naming it, so a misspelt
    /// limit never reads as its default; a key left out still takes it.
    #[test]
    fn a_request_refuses_an_unknown_key_and_defaults_an_absent_one() {
        let focus = node("focus").core.id;
        let refused = serde_json::from_value::<FlowRequest>(serde_json::json!({
            "focus": focus,
            "hops_upp": 3,
        }))
        .expect_err("an unknown key is refused")
        .to_string();
        assert!(refused.contains("hops_upp"), "{refused}");

        let bare: FlowRequest = serde_json::from_value(serde_json::json!({ "focus": focus }))
            .expect("the focus alone parses");
        assert_eq!(bare, ask(&node("focus")));
    }

    async fn flow(storage: &dyn Storage, request: &FlowRequest) -> FlowView {
        flow_view(storage, &scope(), at1(), request)
            .await
            .expect("flow")
    }

    fn short(id: &NodeId) -> String {
        id.as_str().rsplit('/').next().unwrap().to_string()
    }

    fn columns(view: &FlowView) -> Vec<(String, i32)> {
        view.nodes
            .iter()
            .map(|n| (n.name.clone(), n.column))
            .collect()
    }

    fn pairs(view: &FlowView) -> Vec<(String, String)> {
        view.edges
            .iter()
            .map(|e| (short(&e.from), short(&e.to)))
            .collect()
    }

    fn owned(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
            .collect()
    }

    /// Two hops each way along a chain: callers take the negative columns,
    /// callees the positive ones, the focus zero, and each node names the node
    /// one hop nearer the focus it was reached from.
    #[tokio::test]
    async fn callers_sit_below_zero_callees_above_and_the_focus_at_zero() {
        let [up2, up1, focus, down1, down2] = ["up2", "up1", "focus", "down1", "down2"].map(node);
        let edges = vec![
            calls(&up2, &up1),
            calls(&up1, &focus),
            calls(&focus, &down1),
            calls(&down1, &down2),
        ];
        let storage = store(
            vec![
                up2.clone(),
                up1.clone(),
                focus.clone(),
                down1.clone(),
                down2.clone(),
            ],
            edges,
        )
        .await;
        let mut request = ask(&focus);
        request.hops_up = Some(2);
        request.hops_down = Some(2);

        let view = flow(&storage, &request).await;

        assert_eq!(view.focus, focus.core.id);
        assert!(!view.missing_focus);
        assert_eq!(
            columns(&view),
            vec![
                ("up2".into(), -2),
                ("up1".into(), -1),
                ("focus".into(), 0),
                ("down1".into(), 1),
                ("down2".into(), 2),
            ]
        );
        let via: Vec<Option<String>> = view
            .nodes
            .iter()
            .map(|n| n.via.as_ref().map(short))
            .collect();
        assert_eq!(
            via,
            vec![
                Some("up1".into()),
                Some("focus".into()),
                None,
                Some("focus".into()),
                Some("down1".into()),
            ]
        );
        assert_eq!(
            pairs(&view),
            owned(&[
                ("down1", "down2"),
                ("focus", "down1"),
                ("up1", "focus"),
                ("up2", "up1"),
            ])
        );
        assert_eq!(view.truncation, FlowTruncation::default());
    }

    /// The nodes of one column come by name, whatever order they were stored in.
    #[tokio::test]
    async fn the_nodes_of_a_column_are_sorted_by_name() {
        let [focus, zeta, alpha, mid, yak, bee] =
            ["focus", "zeta", "alpha", "mid", "yak", "bee"].map(node);
        let edges = vec![
            calls(&focus, &zeta),
            calls(&focus, &alpha),
            calls(&focus, &mid),
            calls(&yak, &focus),
            calls(&bee, &focus),
        ];
        let storage = store(vec![focus.clone(), zeta, alpha, mid, yak, bee], edges).await;

        let view = flow(&storage, &ask(&focus)).await;

        assert_eq!(
            columns(&view),
            vec![
                ("bee".into(), -1),
                ("yak".into(), -1),
                ("focus".into(), 0),
                ("alpha".into(), 1),
                ("mid".into(), 1),
                ("zeta".into(), 1),
            ]
        );
    }

    /// The rule for a node both walks reach: it sits in the column nearer the
    /// focus, and on a tie in the down (callee) column. Each node is shown once,
    /// and every edge between shown nodes is kept, the one back up the flow too.
    #[tokio::test]
    async fn a_node_reached_both_ways_sits_in_the_column_nearer_the_focus_and_on_a_tie_on_the_callee_side()
     {
        let [a, b, c] = ["a", "b", "c"].map(node);
        let cases = [
            (
                "direct recursion: a tie, so b is a callee",
                vec![calls(&a, &b), calls(&b, &a)],
                1,
                vec![("a".to_string(), 0), ("b".to_string(), 1)],
                owned(&[("a", "b"), ("b", "a")]),
            ),
            (
                "a loop of three: c is one hop up and two down, b the other way round",
                vec![calls(&a, &b), calls(&b, &c), calls(&c, &a)],
                2,
                vec![
                    ("c".to_string(), -1),
                    ("a".to_string(), 0),
                    ("b".to_string(), 1),
                ],
                owned(&[("a", "b"), ("b", "c"), ("c", "a")]),
            ),
        ];
        for (case, edges, hops, want_columns, want_edges) in cases {
            let storage = store(vec![a.clone(), b.clone(), c.clone()], edges).await;
            let mut request = ask(&a);
            request.hops_up = Some(hops);
            request.hops_down = Some(hops);

            let view = flow(&storage, &request).await;

            assert_eq!(columns(&view), want_columns, "{case}");
            assert_eq!(pairs(&view), want_edges, "{case}");
        }
    }

    /// A focus with fifty callers and fifty callees, read with a cap of forty edges
    /// a node, shows forty of each and says both sides have more.
    #[tokio::test]
    async fn a_hub_past_the_edge_cap_shows_the_cap_and_says_more_on_each_side() {
        let focus = node("focus");
        let callees: Vec<Node> = (0..50).map(|i| node(&format!("callee-{i:02}"))).collect();
        let callers: Vec<Node> = (0..50).map(|i| node(&format!("caller-{i:02}"))).collect();
        let mut edges: Vec<Edge> = callees.iter().map(|c| calls(&focus, c)).collect();
        edges.extend(callers.iter().map(|c| calls(c, &focus)));
        let mut nodes = vec![focus.clone()];
        nodes.extend(callees);
        nodes.extend(callers);
        let storage = store(nodes, edges).await;
        let mut request = ask(&focus);
        request.max_edges_per_node = Some(40);

        let view = flow(&storage, &request).await;

        assert_eq!(
            view.nodes.len(),
            81,
            "the focus, forty callers, forty callees"
        );
        assert_eq!(view.edges.len(), 80);
        assert_eq!(
            view.truncation.capped_hubs,
            vec![
                FlowCappedHub {
                    id: focus.core.id.clone(),
                    side: FlowSide::Down,
                    shown: 40,
                },
                FlowCappedHub {
                    id: focus.core.id.clone(),
                    side: FlowSide::Up,
                    shown: 40,
                },
            ]
        );
        for n in &view.nodes {
            let hub = n.id == focus.core.id;
            assert_eq!((n.more_up, n.more_down), (hub, hub), "{}", n.name);
        }
    }

    /// A focus absent at the pin answers an empty flow that says so, whether or
    /// not a walk runs; a present focus with no hops is the focus alone.
    #[tokio::test]
    async fn a_missing_focus_is_reported_and_a_flow_of_no_hops_is_the_focus_alone() {
        let [focus, callee] = ["focus", "callee"].map(node);
        let gone = node("gone");
        let storage = store(
            vec![focus.clone(), callee.clone()],
            vec![calls(&focus, &callee)],
        )
        .await;

        let cases = [
            ("missing, walked", &gone, None, true, vec![]),
            ("missing, no hops", &gone, Some(0), true, vec![]),
            (
                "present, no hops",
                &focus,
                Some(0),
                false,
                vec![("focus".to_string(), 0)],
            ),
            (
                "present, walked",
                &focus,
                None,
                false,
                vec![("focus".to_string(), 0), ("callee".to_string(), 1)],
            ),
        ];
        for (case, asked, hops, missing, want) in cases {
            let mut request = ask(asked);
            request.hops_up = hops;
            request.hops_down = hops;

            let view = flow(&storage, &request).await;

            assert_eq!(view.focus, asked.core.id, "{case}");
            assert_eq!(view.missing_focus, missing, "{case}");
            assert_eq!(columns(&view), want, "{case}");
            assert_eq!(view.truncation, FlowTruncation::default(), "{case}");
        }
    }

    /// Each mode names its edge labels, and following them reaches only its own
    /// neighbours. Containment runs from the parent, so the parent is up.
    #[tokio::test]
    async fn each_mode_follows_its_own_edge_labels() {
        assert_eq!(FlowMode::Calls.edge_kinds(), ["calls"]);
        assert_eq!(
            FlowMode::Deps.edge_kinds(),
            ["imports", "calls", "references", "implements", "re-exports"]
        );
        assert_eq!(
            FlowMode::Contains.edge_kinds(),
            [EdgeFamily::Contains.as_str()]
        );
        assert_eq!(FlowMode::default(), FlowMode::Calls);
        for (word, mode) in [
            ("calls", FlowMode::Calls),
            ("deps", FlowMode::Deps),
            ("contains", FlowMode::Contains),
        ] {
            assert_eq!(
                serde_json::from_value::<FlowMode>(serde_json::json!(word)).expect(word),
                mode
            );
        }

        let [parent, focus, child, callee, lib, reader, paper] = [
            "parent", "focus", "child", "callee", "lib", "reader", "paper",
        ]
        .map(node);
        let edges = vec![
            edge(&parent, &focus, EdgeFamily::Contains, None),
            edge(&focus, &child, EdgeFamily::Contains, None),
            calls(&focus, &callee),
            uses(&focus, &lib, "imports"),
            uses(&reader, &focus, "references"),
            uses(&focus, &paper, "cites"),
        ];
        let storage = store(
            vec![parent, focus.clone(), child, callee, lib, reader, paper],
            edges,
        )
        .await;

        let cases = [
            (
                FlowMode::Calls,
                vec![("focus", 0), ("callee", 1)],
                vec![("focus", "callee", EdgeFamily::DependsOn, Some("calls"))],
            ),
            (
                FlowMode::Deps,
                vec![("reader", -1), ("focus", 0), ("callee", 1), ("lib", 1)],
                vec![
                    ("focus", "callee", EdgeFamily::DependsOn, Some("calls")),
                    ("focus", "lib", EdgeFamily::DependsOn, Some("imports")),
                    ("reader", "focus", EdgeFamily::DependsOn, Some("references")),
                ],
            ),
            (
                FlowMode::Contains,
                vec![("parent", -1), ("focus", 0), ("child", 1)],
                vec![
                    ("focus", "child", EdgeFamily::Contains, None),
                    ("parent", "focus", EdgeFamily::Contains, None),
                ],
            ),
        ];
        for (mode, want_columns, want_edges) in cases {
            let mut request = ask(&focus);
            request.mode = mode;

            let view = flow(&storage, &request).await;

            let want_columns: Vec<(String, i32)> = want_columns
                .into_iter()
                .map(|(name, column)| (name.to_string(), column))
                .collect();
            assert_eq!(columns(&view), want_columns, "{mode:?}");
            let got: Vec<_> = view
                .edges
                .iter()
                .map(|e| (short(&e.from), short(&e.to), e.family, e.verb.clone()))
                .collect();
            let want: Vec<_> = want_edges
                .into_iter()
                .map(|(from, to, family, verb)| {
                    (
                        from.to_string(),
                        to.to_string(),
                        family,
                        verb.map(String::from),
                    )
                })
                .collect();
            assert_eq!(got, want, "{mode:?}");
        }
    }

    /// Two stored edges between one pair are drawn as one, the `calls` edge.
    #[tokio::test]
    async fn edges_between_one_pair_are_kept_once() {
        let [focus, callee] = ["focus", "callee"].map(node);
        let storage = store(
            vec![focus.clone(), callee.clone()],
            vec![uses(&focus, &callee, "imports"), calls(&focus, &callee)],
        )
        .await;
        let mut request = ask(&focus);
        request.mode = FlowMode::Deps;

        let view = flow(&storage, &request).await;

        assert_eq!(
            view.edges,
            vec![FlowEdge {
                from: focus.core.id.clone(),
                to: callee.core.id.clone(),
                family: EdgeFamily::DependsOn,
                verb: Some("calls".into()),
            }]
        );
    }

    /// Every limit takes its default when left out and is clamped to its range.
    #[test]
    fn each_limit_takes_its_default_and_is_clamped_to_its_range() {
        let nz = |n| NonZeroU32::new(n).unwrap();
        let cases = [
            (
                "defaults",
                [None, None, None, None],
                (1, 1, nz(200), nz(40)),
            ),
            (
                "zeros",
                [Some(0), Some(0), Some(0), Some(0)],
                (0, 0, nz(1), nz(1)),
            ),
            (
                "at the top",
                [Some(3), Some(3), Some(500), Some(100)],
                (3, 3, nz(500), nz(100)),
            ),
            (
                "past the top",
                [Some(4), Some(99), Some(501), Some(101)],
                (3, 3, nz(500), nz(100)),
            ),
            (
                "inside",
                [Some(2), Some(1), Some(50), Some(7)],
                (2, 1, nz(50), nz(7)),
            ),
        ];
        let focus = node("focus");
        for (case, [up, down, nodes, edges], (hops_up, hops_down, max_nodes, max_edges)) in cases {
            let request = FlowRequest {
                hops_up: up,
                hops_down: down,
                max_nodes: nodes,
                max_edges_per_node: edges,
                ..ask(&focus)
            };
            assert_eq!(
                request.bounds(),
                FlowBounds {
                    hops_up,
                    hops_down,
                    max_nodes,
                    max_edges_per_node: max_edges,
                },
                "{case}"
            );
        }
    }

    /// A focus with `near` callees, each calling `far` more, and `near` callers,
    /// each called by `far` more, as (down near, down far, up near, up far).
    fn fan(down: (usize, usize), up: (usize, usize)) -> (Node, Vec<Node>, Vec<Edge>) {
        let focus = node("focus");
        let mut nodes = vec![focus.clone()];
        let mut edges = Vec::new();
        for (prefix, (near, far), outgoing) in [("d", down, true), ("u", up, false)] {
            for i in 0..near {
                let first = node(&format!("{prefix}{i:02}"));
                edges.push(if outgoing {
                    calls(&focus, &first)
                } else {
                    calls(&first, &focus)
                });
                for j in 0..far {
                    let second = node(&format!("{prefix}{i:02}-{j:02}"));
                    edges.push(if outgoing {
                        calls(&first, &second)
                    } else {
                        calls(&second, &first)
                    });
                    nodes.push(second);
                }
                nodes.push(first);
            }
        }
        (focus, nodes, edges)
    }

    /// The node limit is shared: each side first has half of the nodes after the
    /// focus, the odd one going down, and a side its half cut takes what the other
    /// side left. Each node kept out is counted once.
    #[tokio::test]
    async fn the_node_limit_is_shared_and_a_side_takes_what_the_other_leaves() {
        let cases = [
            (
                "a tight limit shows a caller and a callee",
                (3, 0),
                (3, 0),
                (1, 1),
                Some(3),
                (1, 1, 4, 4),
            ),
            (
                "an odd node goes down",
                (3, 0),
                (3, 0),
                (1, 1),
                Some(4),
                (1, 2, 3, 3),
            ),
            (
                "ten callees calling twenty each still leave room for the callers",
                (10, 20),
                (3, 0),
                (1, 2),
                None,
                (3, 196, 14, 14),
            ),
            (
                "ten callers called by twenty each still leave room for the callees",
                (3, 0),
                (10, 20),
                (2, 1),
                None,
                (196, 3, 14, 14),
            ),
        ];
        for (case, down, up, (hops_up, hops_down), max_nodes, want) in cases {
            let (focus, nodes, edges) = fan(down, up);
            let storage = store(nodes, edges).await;
            let mut request = ask(&focus);
            request.hops_up = Some(hops_up);
            request.hops_down = Some(hops_down);
            request.max_nodes = max_nodes;

            let view = flow(&storage, &request).await;

            let ups = view.nodes.iter().filter(|n| n.column < 0).count();
            let downs = view.nodes.iter().filter(|n| n.column > 0).count();
            let got = (
                ups,
                downs,
                view.truncation.nodes_cut,
                view.truncation.edges_cut,
            );
            assert_eq!(got, want, "{case}");
            assert!(
                view.nodes.len() <= request.bounds().max_nodes.get() as usize,
                "{case}"
            );
        }
    }

    /// Every stored edge of the mode between two shown nodes is in the answer,
    /// the one a tight limit's other side read too, and the one from a caller
    /// straight to a callee that neither side's own reads meet; `edges_cut`
    /// counts only edges to nodes not shown.
    #[tokio::test]
    async fn every_edge_between_two_shown_nodes_is_in_the_answer() {
        let [a, b, caller, callee] = ["a", "b", "caller", "callee"].map(node);
        let cases = [
            (
                "a calls b, b calls a, two nodes",
                vec![calls(&a, &b), calls(&b, &a)],
                Some(2),
                owned(&[("a", "b"), ("b", "a")]),
            ),
            (
                "a caller of a also calls a's callee",
                vec![
                    calls(&caller, &a),
                    calls(&a, &callee),
                    calls(&caller, &callee),
                ],
                None,
                owned(&[("a", "callee"), ("caller", "a"), ("caller", "callee")]),
            ),
        ];
        for (case, edges, max_nodes, want) in cases {
            let storage = store(
                vec![a.clone(), b.clone(), caller.clone(), callee.clone()],
                edges,
            )
            .await;
            let mut request = ask(&a);
            request.max_nodes = max_nodes;

            let view = flow(&storage, &request).await;

            assert_eq!(pairs(&view), want, "{case}");
            assert_eq!(view.truncation, FlowTruncation::default(), "{case}");
        }
    }

    /// Each node as (name, column, the name of its via).
    fn placed(view: &FlowView) -> Vec<(String, i32, Option<String>)> {
        view.nodes
            .iter()
            .map(|n| (n.name.clone(), n.column, n.via.as_ref().map(short)))
            .collect()
    }

    fn at(name: &str, column: i32, via: Option<&str>) -> (String, i32, Option<String>) {
        (name.to_string(), column, via.map(String::from))
    }

    /// A side walks on through a node the other side shows: the node is shown
    /// once, and the nodes past it sit in the walking side's columns by its own
    /// hop count, their `via` in a column of the other side. What the hops
    /// still leave out sets that side's `depth_limited_*` flag; else the
    /// truncation is all zero, which means whole.
    #[tokio::test]
    async fn a_side_walks_on_through_a_node_the_other_side_shows() {
        let [f, x, z, a, y] = ["f", "x", "z", "a", "y"].map(node);
        let up_through = vec![calls(&f, &x), calls(&x, &f), calls(&z, &x)];
        let down_through = vec![calls(&f, &a), calls(&a, &x), calls(&x, &f), calls(&x, &y)];
        let cases = [
            (
                "recursion: x is a callee, and z, x's caller, sits two hops up",
                up_through.clone(),
                (2, 1),
                vec![
                    at("z", -2, Some("x")),
                    at("f", 0, None),
                    at("x", 1, Some("f")),
                ],
                owned(&[("f", "x"), ("x", "f"), ("z", "x")]),
                FlowTruncation::default(),
            ),
            (
                "recursion, one hop up: z lies past the up side's hops",
                up_through,
                (1, 1),
                vec![at("f", 0, None), at("x", 1, Some("f"))],
                owned(&[("f", "x"), ("x", "f")]),
                FlowTruncation {
                    depth_limited_up: true,
                    ..FlowTruncation::default()
                },
            ),
            (
                "x is a caller, and y, x's callee, sits three hops down",
                down_through.clone(),
                (1, 3),
                vec![
                    at("x", -1, Some("f")),
                    at("f", 0, None),
                    at("a", 1, Some("f")),
                    at("y", 3, Some("x")),
                ],
                owned(&[("a", "x"), ("f", "a"), ("x", "f"), ("x", "y")]),
                FlowTruncation::default(),
            ),
            (
                "two hops down: y lies past the down side's hops",
                down_through,
                (1, 2),
                vec![
                    at("x", -1, Some("f")),
                    at("f", 0, None),
                    at("a", 1, Some("f")),
                ],
                owned(&[("a", "x"), ("f", "a"), ("x", "f")]),
                FlowTruncation {
                    depth_limited_down: true,
                    ..FlowTruncation::default()
                },
            ),
        ];
        for (case, edges, (hops_up, hops_down), want_nodes, want_edges, want_cut) in cases {
            let storage = store(
                vec![f.clone(), x.clone(), z.clone(), a.clone(), y.clone()],
                edges,
            )
            .await;
            let mut request = ask(&f);
            request.hops_up = Some(hops_up);
            request.hops_down = Some(hops_down);

            let view = flow(&storage, &request).await;

            assert_eq!(placed(&view), want_nodes, "{case}");
            assert_eq!(pairs(&view), want_edges, "{case}");
            assert_eq!(view.truncation, want_cut, "{case}");
        }
    }

    /// A node a side's limit refused and the other side shows only at a later
    /// hop sits where the refusing side met it, the column nearer the focus;
    /// what lies past it within that side's hops is counted cut, never left
    /// out silently. l is f's callee and, through p, its caller two hops up; it
    /// sits one hop down, and q, l's callee two hops down, has no room.
    #[tokio::test]
    async fn a_node_past_one_the_limit_refused_and_the_other_side_shows_is_counted_cut() {
        let [f, a, b, l, q, p] = ["f", "a", "b", "l", "q", "p"].map(node);
        let edges = vec![
            calls(&f, &a),
            calls(&f, &b),
            calls(&f, &l),
            calls(&l, &q),
            calls(&p, &f),
            calls(&l, &p),
        ];
        let storage = store(vec![f.clone(), a, b, l, q, p], edges).await;
        let mut request = ask(&f);
        request.hops_up = Some(2);
        request.hops_down = Some(2);
        request.max_nodes = Some(5);

        let view = flow(&storage, &request).await;

        assert_eq!(
            placed(&view),
            vec![
                at("p", -1, Some("f")),
                at("f", 0, None),
                at("a", 1, Some("f")),
                at("b", 1, Some("f")),
                at("l", 1, Some("f")),
            ]
        );
        assert_eq!(
            view.truncation,
            FlowTruncation {
                nodes_cut: 1,
                edges_cut: 1,
                ..FlowTruncation::default()
            },
            "q only, and the edge l to q"
        );
    }

    /// Room the other side left goes to a side whose limit cut a node, until
    /// nothing is cut: four callees and a callee that also
    /// calls the focus fill a limit of five, and so does the mirror. The walks
    /// after the first read no row twice.
    #[tokio::test]
    async fn room_under_the_node_limit_is_handed_on_until_nothing_is_cut() {
        let [f, a, b, l, m] = ["f", "a", "b", "l", "m"].map(node);
        let cases = [
            (
                "f calls a, b, l, m; l calls f",
                vec![
                    calls(&f, &a),
                    calls(&f, &b),
                    calls(&f, &l),
                    calls(&f, &m),
                    calls(&l, &f),
                ],
                vec![("f", 0), ("a", 1), ("b", 1), ("l", 1), ("m", 1)],
            ),
            (
                "a, b, l, m call f; f calls l",
                vec![
                    calls(&a, &f),
                    calls(&b, &f),
                    calls(&l, &f),
                    calls(&m, &f),
                    calls(&f, &l),
                ],
                vec![("a", -1), ("b", -1), ("m", -1), ("f", 0), ("l", 1)],
            ),
        ];
        for (case, edges, want) in cases {
            let storage = CountingNodeRows::new(
                store(
                    vec![f.clone(), a.clone(), b.clone(), l.clone(), m.clone()],
                    edges,
                )
                .await,
            );
            let mut request = ask(&f);
            request.max_nodes = Some(5);

            let view = flow(&storage, &request).await;

            let want: Vec<(String, i32)> = want
                .into_iter()
                .map(|(name, column)| (name.to_string(), column))
                .collect();
            assert_eq!(columns(&view), want, "{case}");
            assert_eq!(view.truncation, FlowTruncation::default(), "{case}");
            assert_eq!(storage.node_rows.load(Ordering::SeqCst), 5, "{case}");
            assert_eq!(
                storage.edge_rows.load(Ordering::SeqCst),
                7,
                "{case}: four and one at the focus, one each way at l"
            );
        }
    }

    /// The read for caller-to-callee edges stops at the edge cap like any other,
    /// and says so: u, f's caller, calls sixty nodes, f's callee zed past the
    /// first forty by id, so the edge u to zed is not read, and u is a down
    /// capped hub with its `more_down` flag set.
    #[tokio::test]
    async fn a_capped_read_for_caller_to_callee_edges_is_reported() {
        let [u, f, zed] = ["u", "focus", "zed"].map(node);
        let others: Vec<Node> = (0..58).map(|i| node(&format!("aa-{i:02}"))).collect();
        let mut edges = vec![calls(&u, &f), calls(&f, &zed), calls(&u, &zed)];
        edges.extend(others.iter().map(|other| calls(&u, other)));
        let mut nodes = vec![u.clone(), f.clone(), zed];
        nodes.extend(others);
        let storage = store(nodes, edges).await;

        let view = flow(&storage, &ask(&f)).await;

        assert_eq!(pairs(&view), owned(&[("focus", "zed"), ("u", "focus")]));
        assert_eq!(
            view.truncation.capped_hubs,
            vec![FlowCappedHub {
                id: u.core.id.clone(),
                side: FlowSide::Down,
                shown: 40,
            }]
        );
        let flags: Vec<(String, bool, bool)> = view
            .nodes
            .iter()
            .map(|n| (n.name.clone(), n.more_up, n.more_down))
            .collect();
        assert_eq!(
            flags,
            vec![
                ("u".into(), false, true),
                ("focus".into(), false, false),
                ("zed".into(), false, false),
            ]
        );
    }

    /// `depth_limited_*` says only that a node not shown and not cut lies past
    /// the hops: a node past the down side's last hop that the up side shows
    /// sets nothing, and one past it that the node limit kept out within the
    /// hops is a cut edge.
    #[tokio::test]
    async fn depth_limited_is_set_only_for_a_node_neither_shown_nor_cut() {
        let [f, d, u, x, a, n] = ["f", "d", "u", "x", "a", "n"].map(node);
        let cases = [
            (
                "x is past d, the down side's last hop, and two hops up",
                vec![calls(&f, &d), calls(&u, &f), calls(&x, &u), calls(&d, &x)],
                (2, 1, None),
                vec![("x", -2), ("u", -1), ("f", 0), ("d", 1)],
                FlowTruncation::default(),
            ),
            (
                "n is past a, the last hop, and a callee the limit kept out",
                vec![calls(&f, &a), calls(&f, &n), calls(&a, &n)],
                (0, 1, Some(2)),
                vec![("f", 0), ("a", 1)],
                FlowTruncation {
                    nodes_cut: 1,
                    edges_cut: 2,
                    ..FlowTruncation::default()
                },
            ),
        ];
        for (case, edges, (hops_up, hops_down, max_nodes), want, want_cut) in cases {
            let storage = store(
                vec![
                    f.clone(),
                    d.clone(),
                    u.clone(),
                    x.clone(),
                    a.clone(),
                    n.clone(),
                ],
                edges,
            )
            .await;
            let mut request = ask(&f);
            request.hops_up = Some(hops_up);
            request.hops_down = Some(hops_down);
            request.max_nodes = max_nodes;

            let view = flow(&storage, &request).await;

            let want: Vec<(String, i32)> = want
                .into_iter()
                .map(|(name, column)| (name.to_string(), column))
                .collect();
            assert_eq!(columns(&view), want, "{case}");
            assert_eq!(view.truncation, want_cut, "{case}");
        }
    }

    /// A node at its side's last hop with more edges than the cap is a capped
    /// hub with its `more_*` flag set, and that side's `depth_limited_*` flag
    /// is set too. Its read takes at most the cap and one more row.
    #[tokio::test]
    async fn a_node_at_the_last_hop_past_the_cap_is_a_capped_hub_and_depth_limited() {
        let [focus, mid] = ["focus", "mid"].map(node);
        let leaves: Vec<Node> = (0..5).map(|i| node(&format!("leaf-{i}"))).collect();
        let cases = [("down", true), ("up", false)];
        for (case, down) in cases {
            let ordered = |upper: &Node, lower: &Node| {
                if down {
                    calls(upper, lower)
                } else {
                    calls(lower, upper)
                }
            };
            let mut edges = vec![ordered(&focus, &mid)];
            edges.extend(leaves.iter().map(|leaf| ordered(&mid, leaf)));
            let mut nodes = vec![focus.clone(), mid.clone()];
            nodes.extend(leaves.iter().cloned());
            let storage = CountingNodeRows::new(store(nodes, edges).await);
            let mut request = ask(&focus);
            request.max_edges_per_node = Some(2);

            let view = flow(&storage, &request).await;

            assert_eq!(view.nodes.len(), 2, "{case}");
            let flags: Vec<(String, bool, bool)> = view
                .nodes
                .iter()
                .map(|n| (n.name.clone(), n.more_up, n.more_down))
                .collect();
            let mut want_flags = vec![
                ("focus".to_string(), false, false),
                ("mid".to_string(), !down, down),
            ];
            if !down {
                want_flags.reverse();
            }
            assert_eq!(flags, want_flags, "{case}");
            assert_eq!(
                view.truncation,
                FlowTruncation {
                    depth_limited_up: !down,
                    depth_limited_down: down,
                    capped_hubs: vec![FlowCappedHub {
                        id: mid.core.id.clone(),
                        side: if down { FlowSide::Down } else { FlowSide::Up },
                        shown: 2,
                    }],
                    ..FlowTruncation::default()
                },
                "{case}"
            );
            assert_eq!(
                storage.edge_rows.load(Ordering::SeqCst),
                4,
                "{case}: one row from the focus, then three from mid"
            );
        }
    }

    /// A node one side's half kept out and the other side shows is not counted
    /// cut: `loop` is a callee the down half had no room for, and a caller the
    /// up half shows in the same hop; the tie puts it in the callee column.
    #[tokio::test]
    async fn a_node_one_side_kept_out_and_the_other_shows_is_not_counted_cut() {
        let [focus, callee_1, callee_2, looped] =
            ["focus", "callee-1", "callee-2", "loop"].map(node);
        let edges = vec![
            calls(&focus, &callee_1),
            calls(&focus, &callee_2),
            calls(&focus, &looped),
            calls(&looped, &focus),
        ];
        let storage = store(vec![focus.clone(), callee_1, callee_2, looped], edges).await;
        let mut request = ask(&focus);
        request.max_nodes = Some(3);

        let view = flow(&storage, &request).await;

        assert_eq!(
            columns(&view),
            vec![
                ("focus".into(), 0),
                ("callee-1".into(), 1),
                ("loop".into(), 1)
            ]
        );
        assert_eq!(view.truncation.nodes_cut, 1, "callee-2 only");
        assert_eq!(view.truncation.edges_cut, 1, "focus to callee-2 only");
    }

    /// A second walk that gives the down side the room the up side left reads no
    /// edge or node row a second time, and never the scope: six node rows (the
    /// focus, four callees, the caller) and six edge rows (four out of the focus,
    /// one into it, and the caller's one outgoing edge).
    #[tokio::test]
    async fn the_second_pass_reads_no_row_twice_and_never_the_scope() {
        let (focus, mut nodes, edges) = fan((4, 0), (1, 0));
        nodes.extend((0..200).map(|i| node(&format!("unrelated-{i}"))));
        let storage = CountingNodeRows::new(store(nodes, edges).await);
        let mut request = ask(&focus);
        request.max_nodes = Some(5);

        let view = flow(&storage, &request).await;

        assert_eq!(
            columns(&view),
            vec![
                ("u00".into(), -1),
                ("focus".into(), 0),
                ("d00".into(), 1),
                ("d01".into(), 1),
                ("d02".into(), 1),
            ]
        );
        assert_eq!(view.truncation.nodes_cut, 1);
        assert_eq!(storage.node_rows.load(Ordering::SeqCst), 6);
        assert_eq!(storage.edge_rows.load(Ordering::SeqCst), 6);
    }

    /// A one-hop flow on a scope of two hundred unrelated nodes reads the focus and
    /// the two nodes it reaches, each once: three node rows. It reads two edge rows
    /// from the focus and the caller's one outgoing edge, never the scope.
    #[tokio::test]
    async fn a_flow_on_a_large_scope_reads_only_the_nodes_it_walks() {
        let [caller, focus, callee] = ["caller", "focus", "callee"].map(node);
        let edges = vec![calls(&caller, &focus), calls(&focus, &callee)];
        let mut nodes = vec![caller, focus.clone(), callee];
        nodes.extend((0..200).map(|i| node(&format!("unrelated-{i}"))));
        let storage = CountingNodeRows::new(store(nodes, edges).await);

        let view = flow(&storage, &ask(&focus)).await;

        assert_eq!(
            columns(&view),
            vec![
                ("caller".into(), -1),
                ("focus".into(), 0),
                ("callee".into(), 1)
            ]
        );
        assert_eq!(
            storage.node_rows.load(Ordering::SeqCst),
            3,
            "the focus, the callee, the caller"
        );
        assert_eq!(storage.edge_rows.load(Ordering::SeqCst), 3);
    }

    /// While a node is cut, no room under the node limit is left unused, however
    /// many nodes both sides reach: f calls a, b, c, d, the loops and z, and each
    /// loop calls f back, so each loop is a callee, in at most
    /// [`MAX_FLOW_WALKS`] walks. Where every node fits the limit, every node is
    /// shown; where one does not, the answer is full and the cut is counted.
    #[tokio::test]
    async fn no_room_is_left_unused_while_a_node_is_cut() {
        let cases = [
            ("three loops, a limit of nine", 3, 9, true),
            ("five loops, a limit of eleven", 5, 11, true),
            ("three loops, a limit of eight: z is cut", 3, 8, false),
        ];
        for (case, loops, max_nodes, whole) in cases {
            let f = node("f");
            let mut nodes = vec![f.clone()];
            let mut edges = Vec::new();
            let callees = ["a", "b", "c", "d"]
                .map(String::from)
                .into_iter()
                .chain((1..=loops).map(|i| format!("l{i}")))
                .chain(["z".to_string()]);
            for name in callees {
                let callee = node(&name);
                edges.push(calls(&f, &callee));
                if name.starts_with('l') {
                    edges.push(calls(&callee, &f));
                }
                nodes.push(callee);
            }
            let storage = store(nodes, edges).await;
            let mut request = ask(&f);
            request.max_nodes = Some(max_nodes);

            let view = flow(&storage, &request).await;

            assert_eq!(view.nodes.len(), max_nodes as usize, "{case}");
            assert!(view.nodes.iter().all(|n| n.column >= 0), "{case}");
            if whole {
                assert_eq!(view.truncation, FlowTruncation::default(), "{case}");
            } else {
                assert!(view.truncation.nodes_cut > 0, "{case}");
            }
        }
    }

    /// A capped hub is always listed. x, f's caller, sits at the down side's
    /// last hop too (f calls d, d calls x), and its outgoing read stops at the
    /// cap: more lies past the down side's hops, so `depth_limited_down` is
    /// set, and since an edge from x to a shown callee may lie past the cap, x
    /// is also a down capped hub with `more_down` set.
    #[tokio::test]
    async fn a_capped_read_at_the_last_hop_that_could_hide_an_edge_is_a_capped_hub() {
        let [f, d, x] = ["f", "d", "x"].map(node);
        let far: Vec<Node> = (0..3).map(|i| node(&format!("x-{i}"))).collect();
        let mut edges = vec![calls(&f, &d), calls(&d, &x), calls(&x, &f)];
        edges.extend(far.iter().map(|n| calls(&x, n)));
        let mut nodes = vec![f.clone(), d, x.clone()];
        nodes.extend(far);
        let storage = store(nodes, edges).await;
        let mut request = ask(&f);
        request.hops_down = Some(2);
        request.max_edges_per_node = Some(2);

        let view = flow(&storage, &request).await;

        assert_eq!(
            columns(&view),
            vec![("x".into(), -1), ("f".into(), 0), ("d".into(), 1)]
        );
        assert_eq!(
            view.truncation,
            FlowTruncation {
                depth_limited_down: true,
                capped_hubs: vec![FlowCappedHub {
                    id: x.core.id.clone(),
                    side: FlowSide::Down,
                    shown: 2,
                }],
                ..FlowTruncation::default()
            }
        );
        let flags: Vec<(String, bool, bool)> = view
            .nodes
            .iter()
            .map(|n| (n.name.clone(), n.more_up, n.more_down))
            .collect();
        assert_eq!(
            flags,
            vec![
                ("x".into(), false, true),
                ("f".into(), false, false),
                ("d".into(), false, false),
            ]
        );
    }

    /// No edge between two shown nodes is missing unmarked: f calls d and b, d
    /// calls b and forty-one other nodes, and d to b lies past the cap. d sits
    /// at the down side's last hop and there is no caller, so only d's own read
    /// could meet d to b; it stopped at the cap, so d is a down capped hub with
    /// `more_down` set, and more lies past the hops too.
    #[tokio::test]
    async fn a_capped_read_at_the_last_hop_between_two_shown_nodes_is_a_capped_hub() {
        let [f, d, b] = ["f", "d", "b"].map(node);
        let others: Vec<Node> = (0..41).map(|i| node(&format!("aa-{i:02}"))).collect();
        let mut edges = vec![calls(&f, &d), calls(&f, &b), calls(&d, &b)];
        edges.extend(others.iter().map(|other| calls(&d, other)));
        let mut nodes = vec![f.clone(), d.clone(), b];
        nodes.extend(others);
        let storage = store(nodes, edges).await;

        let view = flow(&storage, &ask(&f)).await;

        assert_eq!(
            columns(&view),
            vec![("f".into(), 0), ("b".into(), 1), ("d".into(), 1)]
        );
        assert_eq!(pairs(&view), owned(&[("f", "b"), ("f", "d")]));
        assert_eq!(
            view.truncation,
            FlowTruncation {
                depth_limited_down: true,
                capped_hubs: vec![FlowCappedHub {
                    id: d.core.id.clone(),
                    side: FlowSide::Down,
                    shown: 40,
                }],
                ..FlowTruncation::default()
            }
        );
        let flags: Vec<(String, bool, bool)> = view
            .nodes
            .iter()
            .map(|n| (n.name.clone(), n.more_up, n.more_down))
            .collect();
        assert_eq!(
            flags,
            vec![
                ("f".into(), false, false),
                ("b".into(), false, false),
                ("d".into(), false, true),
            ]
        );
    }
}
