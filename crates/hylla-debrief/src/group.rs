//! `GraphGroup` — the bounded-BFS result a debrief run returns, with
//! truncation always reported explicitly (SPEC §1.1.22 NO SILENT CAPS).
//!
//! A debrief is a graph-pull, not an unbounded traversal: [`build_graph_group`]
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
use hylla_model::{Edge, NodeId, Scope};

/// The graph-read capability [`build_graph_group`] needs: given a scope and
/// a node, return every edge leading out of it.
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

    /// Returns every edge whose `from` is `id`, within `scope`.
    fn outgoing_edges(
        &self,
        scope: &Scope,
        id: &NodeId,
    ) -> impl Future<Output = Result<Vec<Edge>, Self::Error>> + Send;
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
/// `hylla_model::NodeQuery::kinds` uses).
///
/// # Errors
/// Propagates the first error `source.outgoing_edges` returns.
pub async fn build_graph_group<S: GraphSource>(
    source: &S,
    scope: &Scope,
    seeds: &[NodeId],
    bound: NonZeroU32,
    edge_kinds: &[String],
) -> Result<GraphGroup, S::Error> {
    let bound_n = bound.get() as usize;
    let mut visited: HashSet<NodeId> = HashSet::new();
    let mut queue: VecDeque<NodeId> = seeds.iter().cloned().collect();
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

        let outgoing = source.outgoing_edges(scope, &id).await?;
        for edge in outgoing {
            if !edge_kinds.is_empty() && !edge_kinds.iter().any(|k| k == edge.label()) {
                continue;
            }
            let next = edge.to.clone();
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
        ) -> Result<Vec<Edge>, Infallible> {
            Ok(self.adjacency.get(id).cloned().unwrap_or_default())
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
        )
        .await
        .expect("build");

        assert_eq!(group.nodes, vec![a]);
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
        )
        .await
        .expect("build");

        assert_eq!(group.nodes, vec![a, b, d, c]);
    }
}
