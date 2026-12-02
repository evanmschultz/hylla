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
    /// Edge rows a hop takes from one node, per side it follows. A hub's edge read
    /// stops one row past this, so one hub never costs more than `max_edges_per_node + 1`
    /// rows a side; each capped side is reported in [`Truncation::capped_hubs`].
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
    /// Edge rows the walk took and judged on that side.
    pub shown: usize,
    /// A LOWER BOUND on the edge rows left unread on that side. The read stops at the
    /// first row past the cap, so this is `Some(1)`: "more", never an exact count.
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
    /// Each node and side whose edges `max_edges_per_node` stopped reading, in the
    /// order the walk met them. The unread edges count in neither `nodes_cut` nor
    /// `edges_cut`.
    pub capped_hubs: Vec<CappedHub>,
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
    let max_nodes = bounds.max_nodes.get() as usize;
    let mut walk = Walk::default();
    let mut presence = Presence::default();
    presence.learn(storage, scope, at, starts).await?;

    let mut frontier = Vec::new();
    for start in starts {
        let Some(label) = presence.present.get(start) else {
            if !walk.missing.contains(start) {
                walk.missing.push(start.clone());
            }
            continue;
        };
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
        let mut hops = Vec::with_capacity(frontier.len());
        for node in &frontier {
            hops.push(
                followable(
                    storage,
                    scope,
                    at,
                    node,
                    bounds,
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
        presence.learn(storage, scope, at, &reached).await?;

        let mut next = Vec::new();
        for (node, hop) in frontier.iter().zip(hops) {
            for (edge, neighbour) in hop {
                let Some(label) = presence.present.get(&neighbour) else {
                    continue;
                };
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
    Ok(Subgraph {
        nodes: walk.nodes,
        edges: walk.edges,
        missing_starts: walk.missing,
        truncation: walk.truncation,
    })
}

/// What the walk knows of node presence at its pin: the label of each id found
/// present, and each id found absent, so no id is read twice.
#[derive(Default)]
struct Presence {
    present: HashMap<NodeId, NodeLabel>,
    absent: HashSet<NodeId>,
}

impl Presence {
    /// Reads the rows of every id in `ids` not judged yet, in one label read.
    async fn learn(
        &mut self,
        storage: &dyn Storage,
        scope: &Scope,
        at: SnapshotPredicate,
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
        let mut found = open_node_labels_by_ids(storage, scope, &unknown, Some(at)).await?;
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
/// at most `max_edges_per_node` a side. A side with more is pushed onto `capped`.
async fn followable(
    storage: &dyn Storage,
    scope: &Scope,
    at: SnapshotPredicate,
    node: &NodeId,
    bounds: &TraversalBounds,
    capped: &mut Vec<CappedHub>,
) -> Result<Vec<(Edge, NodeId)>, SearchError> {
    let cap = bounds.max_edges_per_node.get() as usize;
    let kinds: Vec<_> = bounds
        .edge_kinds
        .iter()
        .map(|k| k.as_str().into())
        .collect();
    let mut out = Vec::new();
    if bounds.direction.follows_out() {
        let mut edges = storage.edges(EdgeQuery {
            scope: Some(scope.clone()),
            kinds: kinds.clone(),
            from: Some(node.clone()),
            to: None,
            snapshot: Some(at),
            version: None,
            git: None,
        });
        let mut shown = 0;
        while let Some(edge) = edges.next().await {
            let edge = edge?;
            if shown == cap {
                capped.push(CappedHub {
                    id: node.clone(),
                    side: Direction::Out,
                    shown,
                    more: Some(1),
                });
                break;
            }
            shown += 1;
            let to = edge.to.clone();
            out.push((edge, to));
        }
    }
    if bounds.direction.follows_in() {
        let mut edges = storage.edges(EdgeQuery {
            scope: Some(scope.clone()),
            kinds,
            from: None,
            to: Some(node.clone()),
            snapshot: Some(at),
            version: None,
            git: None,
        });
        let mut shown = 0;
        while let Some(edge) = edges.next().await {
            let edge = edge?;
            if shown == cap {
                capped.push(CappedHub {
                    id: node.clone(),
                    side: Direction::In,
                    shown,
                    more: Some(1),
                });
                break;
            }
            shown += 1;
            let from = edge.from.clone();
            out.push((edge, from));
        }
    }
    Ok(out)
}

/// The identity one stored edge row has within a pinned read: a both-direction walk
/// meets the same row from each end, and it is returned once.
type EdgeKey = (NodeId, NodeId, &'static str, Option<String>, i64);

fn edge_key(edge: &Edge) -> EdgeKey {
    (
        edge.from.clone(),
        edge.to.clone(),
        edge.edge_family.as_str(),
        edge.relation_kind.as_ref().map(ToString::to_string),
        edge.version.snapshot_start.value(),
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
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use futures::stream::BoxStream;
    use hylla_model::{
        ApplyReport, ArtifactRef, ChangeSet, ConfidenceTier, Cursor, DriftFinding, EdgeFamily,
        Node, NodeCore, NodeIdBuilder, NodeQuery, Page, SearchHit, SearchQuery, Snapshot,
        SnapshotWindow,
    };
    use hylla_storage::{
        ArtifactMeta, CasExpectation, GraphHead, NodeLabelRow, SnapshotVersion, StorageError,
        VectorIndex,
    };
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;

    use super::*;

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

    /// A [`Storage`] that forwards every read to SQLite and counts the node
    /// rows and the edge rows it streams, so a test can tell a read of a few named
    /// nodes from a drain of the whole scope, and a capped edge read from a drained
    /// one. `node_ids` keeps its trait default, which maps [`Storage::nodes`], so an
    /// id-only drain is counted too.
    ///
    /// The async methods are written in the form `#[async_trait]` expands to,
    /// because this crate does not depend on that macro.
    struct CountingNodeRows {
        inner: SqliteStorage,
        node_rows: AtomicUsize,
        edge_rows: AtomicUsize,
    }

    type Fut<'f, T> = Pin<Box<dyn Future<Output = Result<T, StorageError>> + Send + 'f>>;

    impl CountingNodeRows {
        fn new(inner: SqliteStorage) -> Self {
            Self {
                inner,
                node_rows: AtomicUsize::new(0),
                edge_rows: AtomicUsize::new(0),
            }
        }

        fn count<'s, T: 's>(
            counter: &'s AtomicUsize,
            rows: BoxStream<'s, Result<T, StorageError>>,
        ) -> BoxStream<'s, Result<T, StorageError>> {
            Box::pin(rows.inspect(|_| {
                counter.fetch_add(1, Ordering::SeqCst);
            }))
        }
    }

    impl Storage for CountingNodeRows {
        fn ensure_schema<'s, 'f>(&'s self) -> Fut<'f, ()>
        where
            's: 'f,
            Self: 'f,
        {
            Storage::ensure_schema(&self.inner)
        }

        fn upsert_artifact<'s, 'r, 'm, 'f>(
            &'s self,
            r: &'r ArtifactRef,
            m: &'m ArtifactMeta,
        ) -> Fut<'f, ()>
        where
            's: 'f,
            'r: 'f,
            'm: 'f,
            Self: 'f,
        {
            Storage::upsert_artifact(&self.inner, r, m)
        }

        fn get_artifact<'s, 'r, 'f>(&'s self, r: &'r ArtifactRef) -> Fut<'f, ArtifactMeta>
        where
            's: 'f,
            'r: 'f,
            Self: 'f,
        {
            Storage::get_artifact(&self.inner, r)
        }

        fn delete_artifact<'s, 'r, 'f>(&'s self, r: &'r ArtifactRef) -> Fut<'f, ()>
        where
            's: 'f,
            'r: 'f,
            Self: 'f,
        {
            Storage::delete_artifact(&self.inner, r)
        }

        fn list_artifacts<'s, 'f>(&'s self) -> Fut<'f, Vec<(ArtifactRef, ArtifactMeta)>>
        where
            's: 'f,
            Self: 'f,
        {
            Storage::list_artifacts(&self.inner)
        }

        fn record_snapshot_version<'s, 'r, 'm, 'f>(
            &'s self,
            r: &'r ArtifactRef,
            mapping: &'m SnapshotVersion,
        ) -> Fut<'f, ()>
        where
            's: 'f,
            'r: 'f,
            'm: 'f,
            Self: 'f,
        {
            Storage::record_snapshot_version(&self.inner, r, mapping)
        }

        fn snapshot_versions<'s, 'r, 'f>(
            &'s self,
            r: &'r ArtifactRef,
        ) -> Fut<'f, Vec<SnapshotVersion>>
        where
            's: 'f,
            'r: 'f,
            Self: 'f,
        {
            Storage::snapshot_versions(&self.inner, r)
        }

        fn apply<'s, 'f>(&'s self, cs: ChangeSet) -> Fut<'f, ApplyReport>
        where
            's: 'f,
            Self: 'f,
        {
            Storage::apply(&self.inner, cs)
        }

        fn apply_cas<'s, 'f>(
            &'s self,
            cs: ChangeSet,
            expect: CasExpectation,
        ) -> Fut<'f, ApplyReport>
        where
            's: 'f,
            Self: 'f,
        {
            Storage::apply_cas(&self.inner, cs, expect)
        }

        fn get_node<'s, 'c, 'i, 'f>(&'s self, scope: &'c Scope, id: &'i NodeId) -> Fut<'f, Node>
        where
            's: 'f,
            'c: 'f,
            'i: 'f,
            Self: 'f,
        {
            Storage::get_node(&self.inner, scope, id)
        }

        fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
            Self::count(&self.node_rows, Storage::nodes(&self.inner, q))
        }

        fn nodes_page<'s, 'f>(
            &'s self,
            q: NodeQuery,
            limit: NonZeroU32,
            after: Option<Cursor>,
        ) -> Fut<'f, Page<Node>>
        where
            's: 'f,
            Self: 'f,
        {
            Storage::nodes_page(&self.inner, q, limit, after)
        }

        fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
            Self::count(&self.edge_rows, Storage::edges(&self.inner, q))
        }

        fn edges_page<'s, 'f>(
            &'s self,
            q: EdgeQuery,
            limit: NonZeroU32,
            after: Option<Cursor>,
        ) -> Fut<'f, Page<Edge>>
        where
            's: 'f,
            Self: 'f,
        {
            Storage::edges_page(&self.inner, q, limit, after)
        }

        fn dep_drift<'s, 'r, 'f>(&'s self, r: &'r ArtifactRef) -> Fut<'f, Vec<DriftFinding>>
        where
            's: 'f,
            'r: 'f,
            Self: 'f,
        {
            Storage::dep_drift(&self.inner, r)
        }

        fn graph_head<'s, 'f>(&'s self, scope: Option<Scope>) -> Fut<'f, GraphHead>
        where
            's: 'f,
            Self: 'f,
        {
            Storage::graph_head(&self.inner, scope)
        }

        fn search<'s, 'f>(&'s self, q: SearchQuery) -> Fut<'f, Page<SearchHit>>
        where
            's: 'f,
            Self: 'f,
        {
            Storage::search(&self.inner, q)
        }

        fn vector(&self) -> Option<&dyn VectorIndex> {
            Storage::vector(&self.inner)
        }

        fn node_labels_by_ids(
            &self,
            scope: &Scope,
            ids: &[NodeId],
            snapshot: Option<SnapshotPredicate>,
        ) -> BoxStream<'_, Result<NodeLabelRow, StorageError>> {
            Self::count(
                &self.node_rows,
                Storage::node_labels_by_ids(&self.inner, scope, ids, snapshot),
            )
        }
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
}
