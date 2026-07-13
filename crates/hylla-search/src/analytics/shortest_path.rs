//! [`shortest_path`] — unweighted shortest path between two nodes
//! (graphify parity: `docs/RUST_REWRITE_LESSONS.md`'s "shortest_path | none"
//! row — v1 had no path tool at all).
//!
//! A naive implementation would stream EVERY edge in `scope` into an
//! in-memory adjacency structure before searching it — on a large corpus that
//! materializes the whole scope's edge set per call with no cap, trading an
//! OOM for a bounded report and violating SPEC §1.1.22 NO SILENT CAPS in
//! spirit (a cap that crashes instead of reporting is not "no cap", it is a
//! worse, undocumented one). This implementation instead runs a batched frontier
//! BFS: each round issues one [`hylla_storage::Storage::edges`] query PER
//! frontier node (via [`EdgeQuery::from`], never the whole scope at once),
//! so memory is bounded by the frontier width and the visited set, not the
//! total edge count. Two explicit, reported limits replace the implicit
//! memory ceiling: `node_budget` (total nodes ever visited) and `max_depth`
//! (BFS rounds) — exceeding either returns a typed
//! [`SearchError::NodeBudgetExceeded`]/[`SearchError::MaxDepthExceeded`]
//! rather than silently truncating the search.

use std::collections::HashMap;
use std::num::NonZeroU32;

use futures::StreamExt;
use hylla_model::{EdgeQuery, NodeId, Scope};
use hylla_storage::Storage;

use crate::SearchError;

/// Default total-nodes-visited ceiling for [`shortest_path`] (the
/// unbounded-signature convenience wrapper around
/// [`shortest_path_bounded`]). Generous enough that no real test-scale graph
/// or reasonable single-artifact corpus trips it, while still turning a
/// pathological/near-complete scope graph into a reported error instead of
/// an unbounded in-memory materialization.
pub const DEFAULT_NODE_BUDGET: u32 = 10_000;

/// Default BFS round ceiling for [`shortest_path`] — see
/// [`DEFAULT_NODE_BUDGET`]'s doc for the same rationale applied to search
/// depth instead of breadth.
pub const DEFAULT_MAX_DEPTH: usize = 64;

/// Finds the shortest (fewest-hops) directed path from `from` to `to` over
/// every edge in `scope` (or the whole store when `scope` is `None`), using
/// [`DEFAULT_NODE_BUDGET`]/[`DEFAULT_MAX_DEPTH`] as the search's explicit
/// bounds. See [`shortest_path_bounded`] for a caller-supplied-bound variant
/// and the full contract.
pub async fn shortest_path(
    storage: &dyn Storage,
    scope: Option<Scope>,
    from: NodeId,
    to: NodeId,
) -> Result<Option<Vec<NodeId>>, SearchError> {
    let node_budget =
        NonZeroU32::new(DEFAULT_NODE_BUDGET).expect("DEFAULT_NODE_BUDGET is a nonzero literal");
    shortest_path_bounded(storage, scope, from, to, node_budget, DEFAULT_MAX_DEPTH).await
}

/// Finds the shortest (fewest-hops) directed path from `from` to `to`,
/// exploring at most `node_budget` distinct nodes over at most `max_depth`
/// BFS rounds (hops).
///
/// Returns `Some(path)` where `path[0] == from` and `path.last() == Some(to)`
/// inclusive of both endpoints, or `None` if the search exhausted every node
/// reachable from `from` within `node_budget`/`max_depth` without finding
/// `to` (a genuine, fully-explored "no path exists" answer). `from == to`
/// trivially returns a one-element path without needing either endpoint to
/// have an edge.
///
/// # Errors
/// - Propagates any [`hylla_storage::StorageError`] from an edge stream.
/// - Returns [`SearchError::NodeBudgetExceeded`] if the search would need to
///   visit more than `node_budget` distinct nodes to keep searching — the
///   caller cannot conclude "no path exists" here, only "not found within
///   budget", so this is a loud error rather than a silent `None`.
/// - Returns [`SearchError::MaxDepthExceeded`] the same way when the BFS
///   frontier is still non-empty (more nodes to explore) after `max_depth`
///   rounds.
pub async fn shortest_path_bounded(
    storage: &dyn Storage,
    scope: Option<Scope>,
    from: NodeId,
    to: NodeId,
    node_budget: NonZeroU32,
    max_depth: usize,
) -> Result<Option<Vec<NodeId>>, SearchError> {
    if from == to {
        return Ok(Some(vec![from]));
    }
    let node_budget = node_budget.get();

    // Maps a visited node to the predecessor it was first reached from
    // (`None` only for `from` itself), so the winning path can be
    // reconstructed by walking parents back from `to`.
    let mut parent_of: HashMap<NodeId, Option<NodeId>> = HashMap::new();
    parent_of.insert(from.clone(), None);
    let mut frontier = vec![from];
    let mut depth = 0usize;

    while !frontier.is_empty() {
        if depth >= max_depth {
            return Err(SearchError::MaxDepthExceeded { max_depth });
        }
        depth += 1;

        let mut next_frontier = Vec::new();
        for node in frontier {
            let mut edges = storage.edges(EdgeQuery {
                scope: scope.clone(),
                from: Some(node.clone()),
                ..Default::default()
            });
            while let Some(edge) = edges.next().await {
                let edge = edge?;
                if parent_of.contains_key(&edge.to) {
                    // Already visited (possibly still queued in this same
                    // round) — BFS guarantees the first visit is shortest.
                    continue;
                }
                if parent_of.len() as u32 >= node_budget {
                    return Err(SearchError::NodeBudgetExceeded { node_budget });
                }
                parent_of.insert(edge.to.clone(), Some(node.clone()));
                if edge.to == to {
                    return Ok(Some(reconstruct_path(&parent_of, to)));
                }
                next_frontier.push(edge.to);
            }
        }
        frontier = next_frontier;
    }

    // The frontier ran dry (every reachable node was visited within
    // budget/depth) without ever reaching `to` — genuinely unreachable.
    Ok(None)
}

/// Walks `parent_of` backwards from `to` to `from` (whose entry is `None`),
/// then reverses the result so the returned path reads start-to-end.
fn reconstruct_path(parent_of: &HashMap<NodeId, Option<NodeId>>, to: NodeId) -> Vec<NodeId> {
    let mut path = vec![to];
    loop {
        let current = path.last().expect("just pushed at least one element");
        match parent_of.get(current).expect("every path node was visited") {
            Some(parent) => path.push(parent.clone()),
            None => break,
        }
    }
    path.reverse();
    path
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeIdBuilder,
        Snapshot, SnapshotWindow,
    };
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;

    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/shortest-path-fixture", "main").unwrap()
    }

    fn node(artifact: &ArtifactRef, segment: &str) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: "code.Function".into(),
                name: segment.into(),
                locator: None,
                content: None,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        }
    }

    fn edge(scope: Scope, from: &Node, to: &Node) -> Edge {
        Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("calls".into()),
            scope,
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            version: SnapshotWindow::open(Snapshot::new(1)),
        }
    }

    async fn store() -> LibsqlStorage {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    #[tokio::test]
    async fn shortest_path_finds_a_multi_hop_route() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let a = node(&artifact, "a.rs");
        let b = node(&artifact, "b.rs");
        let c = node(&artifact, "c.rs");
        let d = node(&artifact, "d.rs");
        // a -> b -> c -> d is the only route (a direct a -> d edge would
        // make this test pass even with a broken pathfinder).
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone(), b.clone(), c.clone(), d.clone()],
                edges: vec![
                    edge(scope.clone(), &a, &b),
                    edge(scope.clone(), &b, &c),
                    edge(scope.clone(), &c, &d),
                ],
            })
            .await
            .expect("apply");

        let path = shortest_path(&storage, Some(scope), a.core.id.clone(), d.core.id.clone())
            .await
            .expect("shortest_path")
            .expect("a path exists");
        assert_eq!(
            path,
            vec![a.core.id, b.core.id, c.core.id, d.core.id],
            "must return every hop of the only route, in order"
        );
    }

    #[tokio::test]
    async fn shortest_path_returns_none_when_unreachable() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let a = node(&artifact, "a.rs");
        let b = node(&artifact, "b.rs");
        let isolated = node(&artifact, "isolated.rs");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone(), b.clone(), isolated.clone()],
                edges: vec![edge(scope.clone(), &a, &b)],
            })
            .await
            .expect("apply");

        let path = shortest_path(
            &storage,
            Some(scope),
            a.core.id.clone(),
            isolated.core.id.clone(),
        )
        .await
        .expect("shortest_path");
        assert_eq!(path, None);
    }

    #[tokio::test]
    async fn shortest_path_from_a_node_to_itself_is_a_trivial_one_element_path() {
        let storage = store().await;
        let artifact = artifact();
        let a = node(&artifact, "a.rs");
        let path = shortest_path(&storage, None, a.core.id.clone(), a.core.id.clone())
            .await
            .expect("shortest_path")
            .expect("trivial path always exists");
        assert_eq!(path, vec![a.core.id]);
    }

    /// Builds the `a -> b -> c -> d -> e` chain fixture shared by the
    /// bounded-search tests below.
    async fn chain_of_five(storage: &LibsqlStorage, artifact: &ArtifactRef) -> Vec<Node> {
        let scope = Scope::Artifact(artifact.clone());
        let names = ["a.rs", "b.rs", "c.rs", "d.rs", "e.rs"];
        let nodes: Vec<Node> = names.iter().map(|n| node(artifact, n)).collect();
        let edges: Vec<Edge> = nodes
            .windows(2)
            .map(|pair| edge(scope.clone(), &pair[0], &pair[1]))
            .collect();
        storage
            .apply(ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes: nodes.clone(),
                edges,
            })
            .await
            .expect("apply");
        nodes
    }

    #[tokio::test]
    async fn shortest_path_bounded_still_finds_the_correct_route_within_a_tight_budget() {
        let storage = store().await;
        let artifact = artifact();
        let nodes = chain_of_five(&storage, &artifact).await;
        let scope = Scope::Artifact(artifact.clone());

        // Exactly 5 nodes in the chain — a budget of 5 is tight but
        // sufficient, proving the bound isn't just "big enough to not
        // matter".
        let path = shortest_path_bounded(
            &storage,
            Some(scope),
            nodes[0].core.id.clone(),
            nodes[4].core.id.clone(),
            NonZeroU32::new(5).unwrap(),
            10,
        )
        .await
        .expect("shortest_path_bounded")
        .expect("a path exists within budget");
        assert_eq!(
            path,
            nodes.iter().map(|n| n.core.id.clone()).collect::<Vec<_>>()
        );
    }

    #[tokio::test]
    async fn shortest_path_bounded_reports_node_budget_exceeded_instead_of_a_silent_none() {
        let storage = store().await;
        let artifact = artifact();
        let nodes = chain_of_five(&storage, &artifact).await;
        let scope = Scope::Artifact(artifact.clone());

        // The target is 4 hops away but the budget only allows 2 nodes to
        // ever be visited — the search cannot conclude "unreachable", so it
        // must fail loudly rather than return `Ok(None)`.
        let err = shortest_path_bounded(
            &storage,
            Some(scope),
            nodes[0].core.id.clone(),
            nodes[4].core.id.clone(),
            NonZeroU32::new(2).unwrap(),
            10,
        )
        .await
        .expect_err("must report the truncation, not silently return None");
        assert!(matches!(
            err,
            SearchError::NodeBudgetExceeded { node_budget: 2 }
        ));
    }

    #[tokio::test]
    async fn shortest_path_bounded_reports_max_depth_exceeded_instead_of_a_silent_none() {
        let storage = store().await;
        let artifact = artifact();
        let nodes = chain_of_five(&storage, &artifact).await;
        let scope = Scope::Artifact(artifact.clone());

        // The target is 2 hops away but max_depth only allows 1 BFS round —
        // same "cannot conclude unreachable" loud-failure requirement as
        // the node-budget case, just bounding depth instead of breadth.
        let err = shortest_path_bounded(
            &storage,
            Some(scope),
            nodes[0].core.id.clone(),
            nodes[2].core.id.clone(),
            NonZeroU32::new(1_000).unwrap(),
            1,
        )
        .await
        .expect_err("must report the truncation, not silently return None");
        assert!(matches!(
            err,
            SearchError::MaxDepthExceeded { max_depth: 1 }
        ));
    }
}
