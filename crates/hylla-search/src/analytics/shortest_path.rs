//! [`shortest_path`] — unweighted shortest path between two nodes
//! (graphify parity: `docs/RUST_REWRITE_LESSONS.md`'s "shortest_path | none"
//! row — v1 had no path tool at all).
//!
//! Every edge in `scope` is streamed into an in-memory `petgraph` digraph
//! (cursor-drained per SPEC §1.1.22 — the search space is exhaustive over
//! `scope`, never a partial fetch), then `petgraph::algo::astar` with a unit
//! edge cost and a zero heuristic finds the minimum-hop path, which is
//! exactly breadth-first shortest path for an unweighted graph.

use std::collections::HashMap;

use futures::StreamExt;
use hylla_model::{EdgeQuery, NodeId, Scope};
use hylla_storage::Storage;
use petgraph::algo::astar;
use petgraph::graph::{DiGraph, NodeIndex};

use crate::SearchError;

/// Finds the shortest (fewest-hops) directed path from `from` to `to` over
/// every edge in `scope` (or the whole store when `scope` is `None`).
///
/// Returns `Some(path)` where `path[0] == from` and `path.last() == Some(to)`
/// inclusive of both endpoints, or `None` if no directed path exists. `from
/// == to` trivially returns a one-element path without needing either
/// endpoint to have an edge.
///
/// # Errors
/// Propagates any [`hylla_storage::StorageError`] from the edge stream.
pub async fn shortest_path(
    storage: &dyn Storage,
    scope: Option<Scope>,
    from: NodeId,
    to: NodeId,
) -> Result<Option<Vec<NodeId>>, SearchError> {
    if from == to {
        return Ok(Some(vec![from]));
    }

    let mut graph: DiGraph<NodeId, ()> = DiGraph::new();
    let mut index_of: HashMap<NodeId, NodeIndex> = HashMap::new();

    let mut edges = storage.edges(EdgeQuery {
        scope,
        ..Default::default()
    });
    while let Some(edge) = edges.next().await {
        let edge = edge?;
        let from_idx = *index_of
            .entry(edge.from.clone())
            .or_insert_with(|| graph.add_node(edge.from.clone()));
        let to_idx = *index_of
            .entry(edge.to.clone())
            .or_insert_with(|| graph.add_node(edge.to.clone()));
        graph.add_edge(from_idx, to_idx, ());
    }

    let (Some(&start), Some(&goal)) = (index_of.get(&from), index_of.get(&to)) else {
        // Neither endpoint has any edge in `scope` — no path can exist.
        return Ok(None);
    };

    let found = astar(&graph, start, |n| n == goal, |_edge| 1u32, |_n| 0u32);
    Ok(found.map(|(_cost, path)| path.into_iter().map(|idx| graph[idx].clone()).collect()))
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, Node, NodeCore, NodeIdBuilder, Version,
        VersionWindow,
    };
    use hylla_storage_turso::TursoStorage;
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
            },
            version: VersionWindow::open(Version::new(1)),
            enrichment: None,
        }
    }

    fn edge(scope: Scope, from: &Node, to: &Node) -> Edge {
        Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            kind: "calls".into(),
            scope,
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            version: VersionWindow::open(Version::new(1)),
        }
    }

    async fn store() -> TursoStorage {
        let storage = TursoStorage::open_in_memory().await.expect("open");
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
}
