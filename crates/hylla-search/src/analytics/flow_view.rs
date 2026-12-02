//! [`flow_view`]: what calls one focus node and what it calls, in columns.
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
pub const MAX_FLOW_NODES: u32 = 2_000;
/// Edges a hop takes from one node, per side, when the request names no cap.
pub const DEFAULT_FLOW_EDGES_PER_NODE: u32 = 40;
/// The largest per-node edge cap; a larger request is clamped to it.
pub const MAX_FLOW_EDGES_PER_NODE: u32 = 200;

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
    /// The edge labels this mode follows, as [`TraversalBounds::edge_kinds`]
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
    /// The node one column nearer the focus, on the same side, that this one was
    /// first reached from; `None` for the focus.
    pub via: Option<NodeId>,
    /// The walk stopped reading this node's incoming edges at the edge cap.
    pub more_up: bool,
    /// The walk stopped reading this node's outgoing edges at the edge cap.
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
    /// A node at the up side's hop limit still had an edge to a node not shown,
    /// or more incoming edges than the edge cap.
    pub depth_limited_up: bool,
    /// A node at the down side's hop limit still had an edge to a node not
    /// shown, or more outgoing edges than the edge cap.
    pub depth_limited_down: bool,
    /// Distinct nodes the node limit kept out of the flow; none of them is shown.
    /// A lower bound: a cut node is never expanded.
    pub nodes_cut: usize,
    /// Edges from a shown node to a node the node limit kept out. A lower bound,
    /// for the same reason.
    pub edges_cut: usize,
    /// Each node and side whose edges the edge cap stopped reading while the walk
    /// went on past the node, in the order met, the down side first within a hop.
    /// A node at its side's hop limit is never one: that side's `depth_limited_*`
    /// flag says more lies beyond it.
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

/// The flow around `request.focus` within `scope` AS OF `at`.
///
/// The two sides walk one hop at a time together, the down side first within
/// each hop, and a node is shown once, in the first column that reaches it. So a
/// node both sides reach sits in the column nearer the focus, and on a tie in the
/// down column, and a direct recursion shows the other node once, as a callee.
/// A side never walks on through a node the other side shows, so a node's `via`
/// is always one column nearer the focus on its own side; what lies past such a
/// node on the first side is not shown.
///
/// The node limit is shared. Each side first has half of the nodes after the
/// focus, the odd one going down; a side the half cut then takes what the other
/// side left unused, in a second pass, and the answer never holds more than
/// `max_nodes`. The second pass reads no edge or node row twice: every read is
/// kept for the whole call.
///
/// Every stored edge of the mode between two shown nodes is in the answer,
/// except one past a node's edge cap. The walk reads the edges of each node on
/// its side; one more read per node on the smaller side finds the edges from a
/// caller straight to a callee, which neither side's own reads meet.
///
/// # Errors
/// Propagates any [`hylla_storage::StorageError`] from a node or edge read.
pub async fn flow_view(
    storage: &dyn Storage,
    scope: &Scope,
    at: SnapshotPredicate,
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
    let caps = match (bounds.hops_down > 0, bounds.hops_up > 0) {
        (true, true) => [others - others / 2, others / 2],
        (true, false) => [others, 0],
        (false, _) => [0, others],
    };
    let mut pass = walk(&mut reads, focus, &sides, caps).await?;
    let second = if pass.starved(DOWN) && pass.used[UP] < caps[UP] {
        Some([others - pass.used[UP], pass.used[UP]])
    } else if pass.starved(UP) && pass.used[DOWN] < caps[DOWN] {
        Some([pass.used[DOWN], others - pass.used[DOWN]])
    } else {
        None
    };
    if let Some(caps) = second {
        pass = walk(&mut reads, focus, &sides, caps).await?;
    }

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
    if ups.len() <= downs.len() {
        reads.read(&ups, true).await?;
    } else {
        reads.read(&downs, false).await?;
    }

    let mut truncation = FlowTruncation {
        depth_limited_up: pass.depth_limited[UP],
        depth_limited_down: pass.depth_limited[DOWN],
        ..FlowTruncation::default()
    };
    let cut: HashSet<&NodeId> = pass
        .refused
        .iter()
        .flatten()
        .filter(|id| !pass.shown.contains_key(*id))
        .collect();
    truncation.nodes_cut = cut.len();
    truncation.edges_cut = pass
        .refused_edges
        .iter()
        .filter(|id| cut.contains(id))
        .count();
    let (more_up, more_down) = (
        capped_ids(&pass.capped, FlowSide::Up),
        capped_ids(&pass.capped, FlowSide::Down),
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
    truncation.capped_hubs = pass.capped;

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
/// whichever pass asks for it.
struct Reads<'a> {
    storage: &'a dyn Storage,
    scope: &'a Scope,
    at: SnapshotPredicate,
    kinds: &'a [String],
    cap: usize,
    done: HashMap<(NodeId, bool), SideRead>,
    presence: Presence,
}

impl Reads<'_> {
    /// Reads the edges of each of `nodes` in one direction, unless already read.
    async fn read(&mut self, nodes: &[NodeId], outgoing: bool) -> Result<(), SearchError> {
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
            self.done.insert(key, SideRead { edges, more });
        }
        Ok(())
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

/// One walk of both sides under one pair of node caps.
#[derive(Default)]
struct Pass {
    shown: HashMap<NodeId, Placed>,
    /// Nodes each side showed, the focus not counted.
    used: [usize; 2],
    /// Nodes each side's cap kept out.
    refused: [HashSet<NodeId>; 2],
    /// The far end of each edge a cap refused, once per edge.
    refused_edges: Vec<NodeId>,
    depth_limited: [bool; 2],
    capped: Vec<FlowCappedHub>,
}

impl Pass {
    /// The side's cap kept out a node no side shows.
    fn starved(&self, side: usize) -> bool {
        self.refused[side]
            .iter()
            .any(|id| !self.shown.contains_key(id))
    }
}

/// Walks both sides from `focus`, one hop at a time, the down side first.
///
/// A node at a side's last hop is read too, for its edges to shown nodes and to
/// learn whether more lies past the hop limit; that is the side's
/// `depth_limited_*` flag, never a capped hub.
async fn walk(
    reads: &mut Reads<'_>,
    focus: &NodeId,
    sides: &[Side; 2],
    caps: [usize; 2],
) -> Result<Pass, SearchError> {
    let mut pass = Pass::default();
    pass.shown.insert(
        focus.clone(),
        Placed {
            column: 0,
            via: None,
        },
    );
    let mut frontiers: [Vec<NodeId>; 2] = sides.map(|side| {
        if side.hops > 0 {
            vec![focus.clone()]
        } else {
            Vec::new()
        }
    });
    let mut depth = 0u32;
    while frontiers.iter().any(|frontier| !frontier.is_empty()) {
        for s in [DOWN, UP] {
            let frontier = std::mem::take(&mut frontiers[s]);
            if frontier.is_empty() {
                continue;
            }
            let side = sides[s];
            let expanding = depth < side.hops;
            reads.read(&frontier, side.outgoing).await?;
            let reached: Vec<NodeId> = frontier
                .iter()
                .filter_map(|node| reads.get(node, side.outgoing))
                .flat_map(|read| &read.edges)
                .map(|edge| far_end(edge, side.outgoing).clone())
                .collect();
            reads.learn(&reached).await?;
            let column = side.sign * i32::try_from(depth + 1).unwrap_or(i32::MAX);
            let mut next = Vec::new();
            for node in &frontier {
                let Some(read) = reads.get(node, side.outgoing) else {
                    continue;
                };
                if read.more {
                    if expanding {
                        pass.capped.push(FlowCappedHub {
                            id: node.clone(),
                            side: side.name,
                            shown: read.edges.len(),
                        });
                    } else {
                        pass.depth_limited[s] = true;
                    }
                }
                for edge in &read.edges {
                    let neighbour = far_end(edge, side.outgoing);
                    if !reads.presence.present.contains_key(neighbour)
                        || pass.shown.contains_key(neighbour)
                    {
                        continue;
                    }
                    if !expanding {
                        pass.depth_limited[s] = true;
                        continue;
                    }
                    if pass.used[s] >= caps[s] {
                        pass.refused[s].insert(neighbour.clone());
                        pass.refused_edges.push(neighbour.clone());
                        continue;
                    }
                    pass.used[s] += 1;
                    pass.shown.insert(
                        neighbour.clone(),
                        Placed {
                            column,
                            via: Some(node.clone()),
                        },
                    );
                    next.push(neighbour.clone());
                }
            }
            if expanding {
                frontiers[s] = next;
            }
        }
        depth += 1;
    }
    Ok(pass)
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
                [Some(3), Some(3), Some(2_000), Some(200)],
                (3, 3, nz(2_000), nz(200)),
            ),
            (
                "past the top",
                [Some(4), Some(99), Some(2_001), Some(201)],
                (3, 3, nz(2_000), nz(200)),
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

    /// A node the up side reaches nearer than the down side sits up, and the down
    /// side does not walk on through it: x sits at -1, and y, a callee of x only,
    /// is not shown, so no column is skipped and every `via` is one column nearer
    /// the focus on its own side.
    #[tokio::test]
    async fn a_node_shown_up_is_not_walked_through_on_the_down_side() {
        let [focus, a, x, y] = ["focus", "a", "x", "y"].map(node);
        let edges = vec![
            calls(&focus, &a),
            calls(&a, &x),
            calls(&x, &focus),
            calls(&x, &y),
        ];
        let storage = store(vec![focus.clone(), a, x, y], edges).await;
        let mut request = ask(&focus);
        request.hops_down = Some(3);
        request.hops_up = Some(1);

        let view = flow(&storage, &request).await;

        let placed: Vec<(String, i32, Option<String>)> = view
            .nodes
            .iter()
            .map(|n| (n.name.clone(), n.column, n.via.as_ref().map(short)))
            .collect();
        assert_eq!(
            placed,
            vec![
                ("x".into(), -1, Some("focus".into())),
                ("focus".into(), 0, None),
                ("a".into(), 1, Some("focus".into())),
            ]
        );
        assert_eq!(
            pairs(&view),
            owned(&[("a", "x"), ("focus", "a"), ("x", "focus")])
        );
    }

    /// A node at its side's last hop with more edges than the cap is no capped
    /// hub: the hop limit says more lies beyond it. Its read takes at most the cap
    /// and one more row.
    #[tokio::test]
    async fn a_node_at_the_last_hop_is_never_a_capped_hub() {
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
            assert!(
                view.nodes.iter().all(|n| !n.more_up && !n.more_down),
                "{case}"
            );
            assert_eq!(
                view.truncation,
                FlowTruncation {
                    depth_limited_up: !down,
                    depth_limited_down: down,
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
    /// up half shows.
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
                ("loop".into(), -1),
                ("focus".into(), 0),
                ("callee-1".into(), 1)
            ]
        );
        assert_eq!(view.truncation.nodes_cut, 1, "callee-2 only");
        assert_eq!(view.truncation.edges_cut, 1, "focus to callee-2 only");
    }

    /// A second pass that gives the down side the room the up side left reads no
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
}
