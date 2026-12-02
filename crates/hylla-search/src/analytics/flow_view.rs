//! [`flow_view`]: what calls one focus node and what it calls, in columns.
//!
//! Callers sit in the columns below zero, callees in the columns above zero, and
//! the focus at zero: a node's column is its hop count from the focus, negative
//! on the up side. A client draws the columns as they come and decides none.
//!
//! Two bounded walks answer it, never one walk both ways: a walk that follows
//! both directions from a callee would reach its other callers, which are
//! neither callers nor callees of the focus. The down walk follows edges out of
//! each node, the up walk edges into it, each through [`neighbourhood`], so the
//! hop limit, the node limit and the per-node edge cap bound both, and every cut
//! is reported.
//!
//! Each mode follows its own edge labels ([`FlowMode::edge_kinds`]). In every
//! mode an edge's `from` end is the upper end: a caller above its callee, an
//! importer above what it imports, a parent above the child it contains. No mode
//! follows `defines_value_of`.

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;

use hylla_model::{DEPENDENCY_VERBS, Edge, EdgeFamily, NodeId, Scope, SnapshotPredicate};
use hylla_storage::Storage;
use serde::{Deserialize, Serialize};

use crate::SearchError;
use crate::analytics::endpoint::open_node_labels_by_ids;
use crate::analytics::neighbourhood::{Direction, SubgraphNode, TraversalBounds, neighbourhood};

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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    /// The node one hop nearer the focus that this one was first reached from, on
    /// the side its column is on; `None` for the focus.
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
    /// A node at a side's hop limit still had an edge to follow.
    pub depth_limited: bool,
    /// Distinct nodes the node limit kept out of the flow. A lower bound: a cut
    /// node is never expanded.
    pub nodes_cut: usize,
    /// Edges from a walked node to a node the node limit cut, summed over the two
    /// walks. A lower bound, for the same reason.
    pub edges_cut: usize,
    /// Each node and side the edge cap stopped, the down walk's first.
    pub capped_hubs: Vec<FlowCappedHub>,
}

/// The flow around one focus node.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FlowView {
    /// The focus the request named.
    pub focus: NodeId,
    /// The nodes, by column, then by name, then by id.
    pub nodes: Vec<FlowNode>,
    /// The edges between them, one per ordered pair of nodes, by `from` then `to`.
    pub edges: Vec<FlowEdge>,
    /// What the bounds cut.
    pub truncation: FlowTruncation,
    /// The focus is absent at the pin; the flow is then empty.
    pub missing_focus: bool,
}

/// The flow around `request.focus` within `scope` AS OF `at`.
///
/// A node both walks reach sits in the column nearer the focus, and on a tie in
/// the down column, so a direct recursion shows the other node once, as a callee.
/// The down walk takes the node budget first; the up walk takes what it left, so
/// the answer never holds more than `max_nodes`.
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
    let focus = std::slice::from_ref(&request.focus);
    let walk_bounds = |direction, hops, max_nodes| TraversalBounds {
        direction,
        edge_kinds: kinds.clone(),
        max_hops: hops,
        max_nodes,
        max_edges_per_node: bounds.max_edges_per_node,
    };

    let down = match NonZeroU32::new(bounds.hops_down) {
        Some(hops) => Some(
            neighbourhood(
                storage,
                scope,
                at,
                focus,
                &walk_bounds(Direction::Out, hops, bounds.max_nodes),
            )
            .await?,
        ),
        None => None,
    };
    if down.as_ref().is_some_and(|w| !w.missing_starts.is_empty()) {
        return Ok(FlowView::missing(request.focus.clone()));
    }
    let up = match NonZeroU32::new(bounds.hops_up) {
        Some(hops) => {
            // The focus counts in both walks, so the up walk gets it back.
            let used = down.as_ref().map_or(1, |w| w.nodes.len());
            let left = (bounds.max_nodes.get() as usize).saturating_sub(used) + 1;
            let budget =
                NonZeroU32::new(u32::try_from(left).unwrap_or(u32::MAX)).unwrap_or(NonZeroU32::MIN);
            Some(
                neighbourhood(
                    storage,
                    scope,
                    at,
                    focus,
                    &walk_bounds(Direction::In, hops, budget),
                )
                .await?,
            )
        }
        None => None,
    };
    if up.as_ref().is_some_and(|w| !w.missing_starts.is_empty()) {
        return Ok(FlowView::missing(request.focus.clone()));
    }

    // With no hops either way no walk reads the focus, so its own row is read.
    let alone = if down.is_none() && up.is_none() {
        let labels = open_node_labels_by_ids(storage, scope, focus, Some(at)).await?;
        let Some(label) = labels.get(&request.focus) else {
            return Ok(FlowView::missing(request.focus.clone()));
        };
        Some(SubgraphNode {
            id: request.focus.clone(),
            kind: label.kind.clone(),
            name: label.name.clone(),
            veracity: label.veracity,
            depth: 0,
            via: None,
        })
    } else {
        None
    };
    let mut placed: HashMap<&NodeId, (i32, &SubgraphNode)> = HashMap::new();
    if let Some(focus) = &alone {
        placed.insert(&focus.id, (0, focus));
    }
    // The down walk is placed first, so a tie keeps the down column.
    for (walk, sign) in [(&down, 1), (&up, -1)] {
        for node in walk.iter().flat_map(|w| &w.nodes) {
            let column = sign * i32::try_from(node.depth).unwrap_or(i32::MAX);
            placed
                .entry(&node.id)
                .and_modify(|held| {
                    if column.abs() < held.0.abs() {
                        *held = (column, node);
                    }
                })
                .or_insert((column, node));
        }
    }

    let mut more_up = HashSet::new();
    let mut more_down = HashSet::new();
    let mut truncation = FlowTruncation::default();
    let mut cut = HashSet::new();
    for walk in [&down, &up].into_iter().flatten() {
        let t = &walk.truncation;
        truncation.depth_limited |= t.depth_limited;
        truncation.edges_cut += t.edges_cut;
        for hub in &t.capped_hubs {
            let side = match hub.side {
                Direction::In => {
                    more_up.insert(&hub.id);
                    FlowSide::Up
                }
                Direction::Out | Direction::Both => {
                    more_down.insert(&hub.id);
                    FlowSide::Down
                }
            };
            truncation.capped_hubs.push(FlowCappedHub {
                id: hub.id.clone(),
                side,
                shown: hub.shown,
            });
        }
        cut.extend(walk.cut.iter().filter(|id| !placed.contains_key(id)));
    }
    truncation.nodes_cut = cut.len();

    let mut nodes: Vec<FlowNode> = placed
        .values()
        .map(|&(column, node)| FlowNode {
            id: node.id.clone(),
            kind: node.kind.clone(),
            name: node.name.clone(),
            column,
            via: node.via.clone(),
            more_up: more_up.contains(&node.id),
            more_down: more_down.contains(&node.id),
        })
        .collect();
    nodes.sort_by(|a, b| (a.column, &a.name, &a.id).cmp(&(b.column, &b.name, &b.id)));

    Ok(FlowView {
        focus: request.focus.clone(),
        nodes,
        edges: pair_edges([&down, &up].into_iter().flatten().flat_map(|w| &w.edges)),
        truncation,
        missing_focus: false,
    })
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

    /// The node limit bounds the whole flow, not each walk: the down walk takes
    /// its share first and the up walk what is left, and each node kept out is
    /// counted once.
    #[tokio::test]
    async fn the_node_limit_bounds_the_whole_flow() {
        let focus = node("focus");
        let callees: Vec<Node> = (0..3).map(|i| node(&format!("callee-{i}"))).collect();
        let callers: Vec<Node> = (0..3).map(|i| node(&format!("caller-{i}"))).collect();
        let mut edges: Vec<Edge> = callees.iter().map(|c| calls(&focus, c)).collect();
        edges.extend(callers.iter().map(|c| calls(c, &focus)));
        let mut nodes = vec![focus.clone()];
        nodes.extend(callees);
        nodes.extend(callers);
        let storage = store(nodes, edges).await;
        let mut request = ask(&focus);
        request.max_nodes = Some(3);

        let view = flow(&storage, &request).await;

        assert_eq!(view.nodes.len(), 3, "the focus and two callees");
        assert_eq!(view.truncation.nodes_cut, 4, "one callee and three callers");
        assert_eq!(view.truncation.edges_cut, 4);
    }

    /// A one-hop flow on a scope of two hundred unrelated nodes reads the focus and
    /// the two nodes it reaches, once per walk: four node rows and two edge rows,
    /// never the scope.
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
            4,
            "the focus and the callee, then the focus and the caller"
        );
        assert_eq!(storage.edge_rows.load(Ordering::SeqCst), 2);
    }
}
