//! [`graph_stats`] — whole-scope node/edge/kind counts plus an edge
//! confidence-tier breakdown (graphify parity:
//! `docs/archive/RUST_REWRITE_LESSONS.md`'s "graph_stats | none" row — v1 had no
//! aggregate view at all).
//!
//! Counts are exhaustive, never sampled: this drains
//! [`hylla_storage::Storage::nodes`]/[`hylla_storage::Storage::edges`] (both
//! cursor-drained by default per SPEC §1.1.22 NO SILENT CAPS) to completion
//! rather than reading one bounded page and extrapolating — a "count" that
//! silently stopped at an internal page size would just be a differently
//! shaped silent cap.

use std::collections::BTreeMap;

use futures::StreamExt;
use hylla_model::{ConfidenceTier, EdgeQuery, NodeQuery, Scope, SnapshotPredicate};
use hylla_storage::Storage;
use serde::{Deserialize, Serialize};

use crate::SearchError;

/// Whole-scope graph counts: totals, per-kind breakdowns for both nodes and
/// edges, and edges bucketed by [`ConfidenceTier`].
///
/// Kind/tier keys are plain `String` (not `SmolStr`) because this is an
/// aggregation result assembled fresh per call, not a hot-path graph value
/// carried through the storage layer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphStats {
    /// Total node count across every kind.
    pub node_count: u64,
    /// Total edge count across every kind.
    pub edge_count: u64,
    /// Node count per structural kind (e.g. `code.Function` -> 42).
    pub nodes_by_kind: BTreeMap<String, u64>,
    /// Edge count per relationship kind (e.g. `imports` -> 17).
    pub edges_by_kind: BTreeMap<String, u64>,
    /// Edge count per [`ConfidenceTier`], keyed by its wire label
    /// (`EXTRACTED`/`INFERRED`/`AMBIGUOUS`).
    pub edges_by_confidence_tier: BTreeMap<String, u64>,
}

/// Computes [`GraphStats`] for `scope` (or the whole store when `scope` is
/// `None`), by draining `storage`'s node and edge streams to completion.
///
/// `at` bounds BOTH aggregations to ONE snapshot (temporal correctness,
/// RISKY): counts are AS OF the resolved pin, so a later-band row is excluded
/// at an earlier pin and a GDD working-band row is never double-counted on top
/// of the committed row it supersedes. `At(i64::MAX)` recovers the old
/// HEAD/all-open-rows aggregate for an unbounded whole-store dashboard.
///
/// # Errors
/// Propagates any [`hylla_storage::StorageError`] from either stream.
pub async fn graph_stats(
    storage: &dyn Storage,
    scope: Option<Scope>,
    at: SnapshotPredicate,
) -> Result<GraphStats, SearchError> {
    let mut stats = GraphStats::default();

    let mut nodes = storage.nodes(NodeQuery {
        scope: scope.clone(),
        snapshot: Some(at),
        ..Default::default()
    });
    while let Some(node) = nodes.next().await {
        let node = node?;
        stats.node_count += 1;
        *stats
            .nodes_by_kind
            .entry(node.core.kind.to_string())
            .or_insert(0) += 1;
    }

    let mut edges = storage.edges(EdgeQuery {
        scope,
        snapshot: Some(at),
        ..Default::default()
    });
    while let Some(edge) = edges.next().await {
        let edge = edge?;
        stats.edge_count += 1;
        *stats
            .edges_by_kind
            .entry(edge.label().to_string())
            .or_insert(0) += 1;
        *stats
            .edges_by_confidence_tier
            .entry(confidence_tier_label(edge.confidence_tier).to_string())
            .or_insert(0) += 1;
    }

    Ok(stats)
}

/// The wire label for a [`ConfidenceTier`], matching its own
/// `SCREAMING_SNAKE_CASE` serde rename so `GraphStats` keys agree with the
/// tier's JSON representation elsewhere in the graph.
fn confidence_tier_label(tier: ConfidenceTier) -> &'static str {
    match tier {
        ConfidenceTier::Extracted => "EXTRACTED",
        ConfidenceTier::Inferred => "INFERRED",
        ConfidenceTier::Ambiguous => "AMBIGUOUS",
    }
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ChangeSet, Edge, EdgeFamily, Node, NodeCore, NodeIdBuilder, Snapshot,
        SnapshotPredicate, SnapshotWindow,
    };
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;

    use super::*;

    /// The committed band-1 pin every non-temporal test aggregates at.
    fn at1() -> SnapshotPredicate {
        SnapshotPredicate::at(Snapshot::committed(1).unwrap())
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/stats-fixture", "main").unwrap()
    }

    fn node(artifact: &ArtifactRef, segment: &str, kind: &str, name: &str) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: kind.into(),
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

    fn edge(scope: Scope, from: &Node, to: &Node, kind: &str, tier: ConfidenceTier) -> Edge {
        Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some(kind.into()),
            scope,
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: tier,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
        }
    }

    async fn store() -> LibsqlStorage {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    #[tokio::test]
    async fn graph_stats_counts_nodes_and_edges_by_kind_and_confidence_tier() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let a = node(&artifact, "a.rs", "code.Function", "a");
        let b = node(&artifact, "b.rs", "code.Function", "b");
        let c = node(&artifact, "c.rs", "file.Source", "c");
        let calls = edge(scope.clone(), &a, &b, "calls", ConfidenceTier::Extracted);
        let imports = edge(scope.clone(), &c, &a, "imports", ConfidenceTier::Inferred);

        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![a, b, c],
                edges: vec![calls, imports],
            })
            .await
            .expect("apply");

        let stats = graph_stats(&storage, Some(scope), at1())
            .await
            .expect("stats");
        assert_eq!(stats.node_count, 3);
        assert_eq!(stats.edge_count, 2);
        assert_eq!(stats.nodes_by_kind.get("code.Function").copied(), Some(2));
        assert_eq!(stats.nodes_by_kind.get("file.Source").copied(), Some(1));
        assert_eq!(stats.edges_by_kind.get("calls").copied(), Some(1));
        assert_eq!(stats.edges_by_kind.get("imports").copied(), Some(1));
        assert_eq!(
            stats.edges_by_confidence_tier.get("EXTRACTED").copied(),
            Some(1)
        );
        assert_eq!(
            stats.edges_by_confidence_tier.get("INFERRED").copied(),
            Some(1)
        );
    }

    #[tokio::test]
    async fn graph_stats_on_an_empty_scope_is_all_zeros() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());
        let stats = graph_stats(&storage, Some(scope), at1())
            .await
            .expect("stats");
        assert_eq!(stats, GraphStats::default());
    }

    /// Temporal correctness: a band-2 node is not counted at a band-1 pin —
    /// `at` bounds both aggregations, so `node_count` grows only once the pin
    /// advances past the row's window start.
    #[tokio::test]
    async fn graph_stats_at_pin_n_excludes_a_node_minted_at_n_plus_1() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let a = node(&artifact, "a.rs", "code.Function", "a");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![a],
                edges: Vec::new(),
            })
            .await
            .expect("apply band 1");
        let mut b = node(&artifact, "b.rs", "code.Function", "b");
        b.version = SnapshotWindow::open(Snapshot::committed(2).unwrap());
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![b],
                edges: Vec::new(),
            })
            .await
            .expect("apply band 2");

        let at1 = graph_stats(&storage, Some(scope.clone()), at1())
            .await
            .expect("stats at band 1");
        assert_eq!(at1.node_count, 1, "band-1 pin sees only the band-1 node");

        let at2 = graph_stats(
            &storage,
            Some(scope),
            SnapshotPredicate::at(Snapshot::committed(2).unwrap()),
        )
        .await
        .expect("stats at band 2");
        assert_eq!(at2.node_count, 2, "band-2 pin sees both bands");
    }
}
