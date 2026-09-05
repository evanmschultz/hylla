//! `GraphGroup` — the bounded-BFS result a skill run returns, with
//! truncation always reported explicitly (SPEC §1.1.22 NO SILENT CAPS).
//!
//! A skill is a graph-pull, not an unbounded traversal: [`build_graph_group`]
//! walks breadth-first from a caller-supplied seed set, stopping once it has
//! visited `bound` distinct nodes. Unlike `hylla-storage`'s `nodes_page`
//! (which truncates a single flat read), this stops a *traversal* early —
//! there is no cursor to resume from, only the `truncated` flag telling the
//! caller unambiguously that more of the graph was reachable than the bound
//! allowed in. [`crate::suggest::suggest_next`] turns exactly that boundary
//! (edges pointing at nodes the group didn't include) into actionable
//! next-step candidates.

use std::collections::{HashSet, VecDeque};
use std::future::Future;
use std::num::NonZeroU32;

#[cfg(test)]
use hylla_model::EdgeFamily;
use hylla_model::{Edge, NodeId, Scope, SnapshotPredicate};

/// The graph-read capability [`build_graph_group`] needs: given a scope, a
/// node, and a temporal pin, return every edge leading out of it AS OF that
/// pin.
///
/// A trait local to this crate (not `hylla_storage::Storage` directly) so
/// `build_graph_group` stays generic over anything that can answer "what's
/// next from here" — a real `Storage` adapter in production, or any other
/// real graph-backed source a test wires up. Implementations must drain
/// their own result set fully (no adapter-internal cap): the ONLY
/// truncation this module recognizes is the caller's `bound`, reported via
/// [`GraphGroup::truncated`].
pub trait GraphSource: Send + Sync {
    /// The typed error this source's reads can fail with.
    type Error: std::error::Error + Send + Sync + 'static;

    /// Returns every edge whose `from` is `id`, within `scope`, AS OF `at`.
    ///
    /// `at` is the caller's resolved temporal pin, threaded straight into the
    /// storage read's `EdgeQuery.snapshot` so an edge minted at a LATER
    /// snapshot (N+1) is invisible to a pin-N traversal — the whole reason a
    /// skill is bounded to one authority pin (SPEC §3.1.3, §14.1). `None`
    /// reads HEAD (the current open windows) — the unbounded/manual path a CLI
    /// skill takes.
    ///
    /// STORAGE OWNS THE BAND RULE, and an implementation MUST NOT re-apply it in
    /// Rust: a committed `At` pin already excludes the scaled in-flight overlay
    /// in SQL while KEEPING legacy band-0 raw rows, and a working pin resolves
    /// the overlay deliberately. A Rust-side band test cannot reproduce that
    /// asymmetry — `Snapshot::is_working` is true for a legacy raw value too — so
    /// it can only make this answer disagree with the read it is derived from.
    fn outgoing_edges(
        &self,
        scope: &Scope,
        id: &NodeId,
        at: Option<SnapshotPredicate>,
    ) -> impl Future<Output = Result<Vec<Edge>, Self::Error>> + Send;

    /// Returns whether a node identified by `id` EXISTS within `scope` AS OF
    /// `at`.
    ///
    /// Load-bearing endpoint gate for [`build_graph_group`]. WHY it's needed
    /// and [`outgoing_edges`] cannot answer it: eviction
    /// (`ChangeSet::evict_file_paths`) closes a NODE's window but leaves any
    /// INCIDENT edge's window OPEN — edges close only on a superseding upsert,
    /// never on endpoint eviction — so at a pin an edge can still point at a
    /// node whose window already closed there (a dangling endpoint that would
    /// otherwise leak into the group). This point-read detects that.
    ///
    /// `at` threads straight into the storage read's snapshot predicate exactly
    /// like [`outgoing_edges`]; `None` reads HEAD (current open windows).
    ///
    /// STORAGE OWNS THE BAND RULE, and an implementation MUST NOT re-apply it in
    /// Rust: a committed `At` pin already excludes the scaled in-flight overlay
    /// in SQL while KEEPING legacy band-0 raw rows, and a working pin resolves
    /// the overlay deliberately. A Rust-side band test cannot reproduce that
    /// asymmetry — `Snapshot::is_working` is true for a legacy raw value too — so
    /// it can only make this answer disagree with the read it is derived from.
    fn node_exists_at(
        &self,
        scope: &Scope,
        id: &NodeId,
        at: Option<SnapshotPredicate>,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send;
}

/// One bounded-BFS graph pull: the nodes actually visited, the edges
/// traversed to reach them (including edges pointing just past the
/// boundary — see [`crate::suggest::suggest_next`]), and whether `bound`
/// cut the walk short.
#[derive(Debug, Clone, PartialEq)]
pub struct GraphGroup {
    /// Nodes visited, in BFS discovery order (deterministic given a
    /// deterministic `GraphSource`).
    pub nodes: Vec<NodeId>,
    /// Edges traversed while building this group. May include edges whose
    /// `to` was never visited (the walk hit `bound` before reaching it) —
    /// those are exactly the boundary [`crate::suggest::suggest_next`]
    /// reports on.
    pub edges: Vec<Edge>,
    /// The bound this walk was run with, so a caller reading the result in
    /// isolation can see what it was measured against.
    pub bound: NonZeroU32,
    /// True when more nodes were reachable than `bound` allowed in — the
    /// explicit, non-silent truncation signal this type exists to carry.
    pub truncated: bool,
}

/// Walks breadth-first from `seeds`, visiting at most `bound.get()` distinct
/// nodes, traversing only edges whose kind is in `edge_kinds` (empty means
/// "any kind" — the same "empty allow-list is permissive" convention
/// `hylla_model::NodeQuery::kinds` uses), AS OF the temporal pin `at`.
///
/// `at` bounds EVERY edge read (threaded into each [`GraphSource::outgoing_edges`]
/// call): a node reached only via an edge minted at a later snapshot than the
/// pin never enters the group, so a pin-N traversal cannot see an N+1 edge.
/// `None` reads HEAD.
///
/// # Errors
/// Propagates the first error `source.outgoing_edges` returns.
pub async fn build_graph_group<S: GraphSource>(
    source: &S,
    scope: &Scope,
    seeds: &[NodeId],
    bound: NonZeroU32,
    edge_kinds: &[String],
    at: Option<SnapshotPredicate>,
) -> Result<GraphGroup, S::Error> {
    let bound_n = bound.get() as usize;
    let mut visited: HashSet<NodeId> = HashSet::new();
    // Seed the frontier only with seeds that actually EXIST at the pin: a seed
    // that never existed (or a foreign-branch/out-of-scope id a bound spawn
    // passed by mistake) is dropped here rather than echoed back into the group
    // — same NodeNotFound-skip gate the edge endpoints below use.
    let mut queue: VecDeque<NodeId> = VecDeque::new();
    for seed in seeds {
        if source.node_exists_at(scope, seed, at).await? {
            queue.push_back(seed.clone());
        }
    }
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let mut truncated = false;

    while let Some(id) = queue.pop_front() {
        if visited.contains(&id) {
            continue;
        }
        if visited.len() >= bound_n {
            // More frontier remains (this node, and anything already
            // queued behind it) but the bound is already spent — report
            // truncation rather than silently stopping.
            truncated = true;
            break;
        }
        visited.insert(id.clone());
        nodes.push(id.clone());

        let outgoing = source.outgoing_edges(scope, &id, at).await?;
        for edge in outgoing {
            if !edge_kinds.is_empty() && !edge_kinds.iter().any(|k| k == edge.label()) {
                continue;
            }
            let next = edge.to.clone();
            // Gate on the endpoint EXISTING at the pin before admitting the edge
            // OR queueing the target: an incident edge's window stays open when
            // its endpoint node is evicted (windows close per-node, not per
            // incident edge), so a still-open edge can dangle at a node closed
            // at this pin. Drop the whole edge (no leak into `edges`, no
            // phantom node into the group) — the NodeNotFound-skip nav path.
            if !source.node_exists_at(scope, &next, at).await? {
                continue;
            }
            edges.push(edge);
            if !visited.contains(&next) {
                queue.push_back(next);
            }
        }
    }

    Ok(GraphGroup {
        nodes,
        edges,
        bound,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::convert::Infallible;

    use hylla_model::{ArtifactRef, ConfidenceTier, NodeIdBuilder, Snapshot, SnapshotWindow};
    use pretty_assertions::assert_eq;

    use super::*;

    /// A fully-functional, real-data adjacency-list `GraphSource` — every
    /// node/edge it returns is a real `hylla_model` value, and it performs
    /// no assertions about how it's called; it is a real (if minimal) graph
    /// provider, not a behavioral mock of `hylla_storage::Storage`.
    struct FixtureGraph {
        adjacency: HashMap<NodeId, Vec<Edge>>,
    }

    impl GraphSource for FixtureGraph {
        type Error = Infallible;

        async fn outgoing_edges(
            &self,
            _scope: &Scope,
            id: &NodeId,
            _at: Option<SnapshotPredicate>,
        ) -> Result<Vec<Edge>, Infallible> {
            // A HEAD-only in-memory fixture: it carries no per-snapshot history,
            // so the pin is accepted (contract parity) but not applied.
            Ok(self.adjacency.get(id).cloned().unwrap_or_default())
        }

        async fn node_exists_at(
            &self,
            _scope: &Scope,
            id: &NodeId,
            _at: Option<SnapshotPredicate>,
        ) -> Result<bool, Infallible> {
            // A node exists in this fixture graph iff it is an adjacency key
            // (has outgoing edges) or is the target of some edge — the real
            // node set this HEAD-only adjacency list represents.
            Ok(self.adjacency.contains_key(id)
                || self.adjacency.values().flatten().any(|e| &e.to == id))
        }
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/foo", "main").unwrap()
    }

    fn node_id(artifact: &ArtifactRef, segment: &str) -> NodeId {
        NodeIdBuilder::new(artifact).segment(segment).build()
    }

    fn edge(from: NodeId, to: NodeId, kind: &str) -> Edge {
        Edge {
            from,
            to,
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some(kind.into()),
            scope: Scope::Artifact(artifact()),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
        }
    }

    /// a -> b -> c
    /// a -> d
    fn diamond_graph() -> (ArtifactRef, FixtureGraph, NodeId, NodeId, NodeId, NodeId) {
        let artifact = artifact();
        let a = node_id(&artifact, "a");
        let b = node_id(&artifact, "b");
        let c = node_id(&artifact, "c");
        let d = node_id(&artifact, "d");

        let mut adjacency = HashMap::new();
        adjacency.insert(
            a.clone(),
            vec![
                edge(a.clone(), b.clone(), "imports"),
                edge(a.clone(), d.clone(), "imports"),
            ],
        );
        adjacency.insert(b.clone(), vec![edge(b.clone(), c.clone(), "imports")]);

        (artifact, FixtureGraph { adjacency }, a, b, c, d)
    }

    #[tokio::test]
    async fn unbounded_enough_walk_visits_every_reachable_node_and_is_not_truncated() {
        let (artifact, graph, a, b, c, d) = diamond_graph();
        let group = build_graph_group(
            &graph,
            &Scope::Artifact(artifact),
            std::slice::from_ref(&a),
            NonZeroU32::new(10).unwrap(),
            &[],
            None,
        )
        .await
        .expect("build");

        // BFS discovery order: a, then its neighbors b and d (in the order
        // `a`'s edges were returned), then b's neighbor c.
        assert_eq!(group.nodes, vec![a, b, d, c]);
        assert!(!group.truncated);
        assert_eq!(group.edges.len(), 3);
    }

    #[tokio::test]
    async fn bound_cuts_the_walk_short_and_reports_truncation() {
        let (artifact, graph, a, b, _c, _d) = diamond_graph();
        let group = build_graph_group(
            &graph,
            &Scope::Artifact(artifact),
            std::slice::from_ref(&a),
            NonZeroU32::new(2).unwrap(),
            &[],
            None,
        )
        .await
        .expect("build");

        assert_eq!(group.nodes, vec![a, b]);
        assert!(group.truncated);
    }

    #[tokio::test]
    async fn edge_kind_filter_prunes_the_traversal() {
        let artifact = artifact();
        let a = node_id(&artifact, "a");
        let b = node_id(&artifact, "b");
        let mut adjacency = HashMap::new();
        adjacency.insert(a.clone(), vec![edge(a.clone(), b.clone(), "test-only")]);
        let graph = FixtureGraph { adjacency };

        let group = build_graph_group(
            &graph,
            &Scope::Artifact(artifact),
            std::slice::from_ref(&a),
            NonZeroU32::new(10).unwrap(),
            &["imports".to_string()],
            None,
        )
        .await
        .expect("build");

        assert_eq!(group.nodes, vec![a]);
        assert!(group.edges.is_empty());
        assert!(!group.truncated);
    }

    #[tokio::test]
    async fn nonexistent_seed_is_dropped_from_the_group() {
        let (artifact, graph, _a, _b, _c, _d) = diamond_graph();
        let ghost = node_id(&artifact, "ghost");
        let group = build_graph_group(
            &graph,
            &Scope::Artifact(artifact),
            std::slice::from_ref(&ghost),
            NonZeroU32::new(10).unwrap(),
            &[],
            None,
        )
        .await
        .expect("build");

        assert!(
            group.nodes.is_empty(),
            "a seed absent from the graph is dropped, never echoed"
        );
        assert!(group.edges.is_empty());
        assert!(!group.truncated);
    }

    #[tokio::test]
    async fn duplicate_seeds_and_diamond_reconvergence_visit_each_node_once() {
        let (artifact, graph, a, b, c, d) = diamond_graph();
        let group = build_graph_group(
            &graph,
            &Scope::Artifact(artifact),
            &[a.clone(), a.clone()],
            NonZeroU32::new(10).unwrap(),
            &[],
            None,
        )
        .await
        .expect("build");

        assert_eq!(group.nodes, vec![a, b, d, c]);
    }
}
