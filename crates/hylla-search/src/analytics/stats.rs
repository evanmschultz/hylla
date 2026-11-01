//! [`graph_stats`] — whole-scope node/edge/kind counts plus an edge
//! confidence-tier breakdown (graphify parity: an aggregate view of the
//! whole scope).
//!
//! Counts are exhaustive SQL aggregates, never sampled or payload-hydrated.

#[cfg(test)]
use hylla_model::ConfidenceTier;
use hylla_model::{Scope, SnapshotPredicate};
pub use hylla_storage::GraphStats;
use hylla_storage::{ReadContext, Storage};

use crate::SearchError;

/// Computes [`GraphStats`] for `scope` (or the whole store when `scope` is
/// `None`), through storage's payload-free aggregate.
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
    graph_stats_with_context(storage, scope, at, ReadContext::default()).await
}

/// Aggregates both tables under the same cancellable logical read.
pub async fn graph_stats_with_context(
    storage: &dyn Storage,
    scope: Option<Scope>,
    at: SnapshotPredicate,
    context: ReadContext,
) -> Result<GraphStats, SearchError> {
    Ok(storage.graph_stats_with_context(scope, at, context).await?)
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ChangeSet, Edge, EdgeFamily, Node, NodeCore, NodeIdBuilder, Snapshot,
        SnapshotPredicate, SnapshotWindow,
    };
    use hylla_storage_sqlite::SqliteStorage;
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

    async fn store() -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
