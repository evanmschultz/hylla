//! [`god_nodes`] — global degree/centrality ranking (graphify parity:
//! `docs/RUST_REWRITE_LESSONS.md`'s "god_nodes (global hotspots) |
//! debrief-local fan-in only" row — v1 only ever computed fan-in inside a
//! single debrief; this promotes it to a standalone, whole-scope ranking).
//!
//! Degree here is simple in-degree + out-degree, tallied by draining
//! [`hylla_storage::Storage::edges`] to completion (cursor-drained by
//! default, SPEC §1.1.22 NO SILENT CAPS) — the RANKING itself always
//! considers every edge in scope; only the RETURNED page is bounded, via an
//! explicit `limit` whose truncation is reported on the result the same way
//! every other bounded storage read reports it.

use std::collections::HashMap;
use std::num::NonZeroU32;

use futures::StreamExt;
use hylla_model::{Cursor, EdgeQuery, NodeId, NodeQuery, Page, Scope};
use hylla_storage::Storage;
use serde::{Deserialize, Serialize};

use crate::SearchError;

/// One node's position in the global degree ranking.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeRank {
    /// The ranked node.
    pub id: NodeId,
    /// Human-readable display name, or the id's own string form when the
    /// node itself was not found in `scope` (e.g. a dangling edge endpoint).
    pub name: String,
    /// Structural kind, or empty when the node was not found (see `name`).
    pub kind: String,
    /// Count of edges terminating at this node.
    pub in_degree: u64,
    /// Count of edges originating at this node.
    pub out_degree: u64,
}

impl NodeRank {
    /// Total degree — the ranking key `god_nodes` sorts by.
    pub fn degree(&self) -> u64 {
        self.in_degree + self.out_degree
    }
}

/// Ranks every node touched by an edge in `scope` (or the whole store when
/// `scope` is `None`) by total degree, descending, returning at most `limit`
/// entries.
///
/// Ties break on `id` ascending so the ranking is deterministic across
/// calls, which matters for a bounded top-`limit` result: an unstable tie
/// order would make `truncated` results non-reproducible.
///
/// # Errors
/// Propagates any [`hylla_storage::StorageError`] from either the edge or
/// node stream.
pub async fn god_nodes(
    storage: &dyn Storage,
    scope: Option<Scope>,
    limit: NonZeroU32,
) -> Result<Page<NodeRank>, SearchError> {
    let mut in_degree: HashMap<NodeId, u64> = HashMap::new();
    let mut out_degree: HashMap<NodeId, u64> = HashMap::new();

    let mut edges = storage.edges(EdgeQuery {
        scope: scope.clone(),
        ..Default::default()
    });
    while let Some(edge) = edges.next().await {
        let edge = edge?;
        *out_degree.entry(edge.from).or_insert(0) += 1;
        *in_degree.entry(edge.to).or_insert(0) += 1;
    }

    let mut labels: HashMap<NodeId, (String, String)> = HashMap::new();
    let mut nodes = storage.nodes(NodeQuery {
        scope,
        ..Default::default()
    });
    while let Some(node) = nodes.next().await {
        let node = node?;
        labels.insert(
            node.core.id,
            (node.core.name.to_string(), node.core.kind.to_string()),
        );
    }

    let mut ids: Vec<NodeId> = in_degree.keys().chain(out_degree.keys()).cloned().collect();
    ids.sort();
    ids.dedup();

    let mut ranked: Vec<NodeRank> = ids
        .into_iter()
        .map(|id| {
            let (name, kind) = labels
                .get(&id)
                .cloned()
                .unwrap_or_else(|| (id.to_string(), String::new()));
            let node_in = in_degree.get(&id).copied().unwrap_or(0);
            let node_out = out_degree.get(&id).copied().unwrap_or(0);
            NodeRank {
                id,
                name,
                kind,
                in_degree: node_in,
                out_degree: node_out,
            }
        })
        .collect();

    ranked.sort_by(|a, b| {
        b.degree()
            .cmp(&a.degree())
            .then_with(|| a.id.as_str().cmp(b.id.as_str()))
    });

    let limit = limit.get() as usize;
    if ranked.len() > limit {
        let cursor = Cursor::new(format!("rank:{limit}"));
        ranked.truncate(limit);
        Ok(Page::truncated(ranked, cursor))
    } else {
        Ok(Page::complete(ranked))
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, Node, NodeCore, NodeIdBuilder, Version,
        VersionWindow,
    };
    use hylla_storage_turso::TursoStorage;
    use pretty_assertions::assert_eq;

    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/god-nodes-fixture", "main").unwrap()
    }

    fn node(artifact: &ArtifactRef, segment: &str, name: &str) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: "code.Function".into(),
                name: name.into(),
                locator: None,
                content: None,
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
    async fn god_nodes_ranks_a_hub_above_its_leaves_by_total_degree() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let hub = node(&artifact, "hub.rs", "hub");
        let leaf_a = node(&artifact, "leaf_a.rs", "leaf_a");
        let leaf_b = node(&artifact, "leaf_b.rs", "leaf_b");
        let leaf_c = node(&artifact, "leaf_c.rs", "leaf_c");

        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![hub.clone(), leaf_a.clone(), leaf_b.clone(), leaf_c.clone()],
                edges: vec![
                    edge(scope.clone(), &hub, &leaf_a),
                    edge(scope.clone(), &hub, &leaf_b),
                    edge(scope.clone(), &leaf_c, &hub),
                ],
            })
            .await
            .expect("apply");

        let limit = NonZeroU32::new(10).unwrap();
        let page = god_nodes(&storage, Some(scope), limit)
            .await
            .expect("god_nodes");
        assert!(!page.truncated);
        assert_eq!(page.items[0].id, hub.core.id, "the hub has degree 3");
        assert_eq!(page.items[0].degree(), 3);
        assert_eq!(page.items[0].name, "hub");
    }

    #[tokio::test]
    async fn god_nodes_honors_an_explicit_limit_and_reports_truncation() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        // Three independent hub/leaf pairs so there are 3 distinct degree-1
        // nodes contending for a limit of 2.
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        for i in 0..3 {
            let a = node(&artifact, &format!("a{i}.rs"), &format!("a{i}"));
            let b = node(&artifact, &format!("b{i}.rs"), &format!("b{i}"));
            edges.push(edge(scope.clone(), &a, &b));
            nodes.push(a);
            nodes.push(b);
        }

        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes,
                edges,
            })
            .await
            .expect("apply");

        let limit = NonZeroU32::new(2).unwrap();
        let page = god_nodes(&storage, Some(scope), limit)
            .await
            .expect("god_nodes");
        assert!(
            page.truncated,
            "6 ranked nodes over a limit of 2 must truncate"
        );
        assert_eq!(page.items.len(), 2);
        assert!(page.next_cursor.is_some());
    }
}
