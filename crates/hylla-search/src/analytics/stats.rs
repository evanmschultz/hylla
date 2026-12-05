//! [`graph_stats`] — whole-scope node/edge/kind counts plus an edge
//! confidence-tier breakdown (graphify parity: an aggregate view of the
//! whole scope) — and [`enrichment_coverage`], how much of one scope carries
//! a summary.
//!
//! Counts are exhaustive, never sampled: each comes from
//! [`hylla_storage::Storage::node_counts`]/[`hylla_storage::Storage::edge_counts`],
//! which count every row the matching `nodes`/`edges` read selects, with no
//! page size of their own. The storage adapter aggregates in its query, so a
//! count costs no row body.

use std::collections::BTreeMap;

use hylla_model::{ConfidenceTier, EdgeQuery, NodeQuery, Scope, SnapshotPredicate};
use hylla_storage::{Storage, StorageError};
use serde::{Deserialize, Serialize};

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
/// `None`) from `storage`'s node and edge counts.
///
/// `at` bounds BOTH aggregations to ONE snapshot (temporal correctness,
/// RISKY): counts are AS OF the resolved pin, so a later-band row is excluded
/// at an earlier pin and a GDD working-band row is never double-counted on top
/// of the committed row it supersedes. [`graph_stats_at_head`] counts the
/// open rows instead.
///
/// # Errors
/// Either count's own [`StorageError`], unwrapped: the counts are the only
/// source of failure, so a caller branches on the storage variant (an unknown
/// artifact stays `ArtifactNotFound`) with no search error around it.
pub async fn graph_stats(
    storage: &dyn Storage,
    scope: Option<Scope>,
    at: SnapshotPredicate,
) -> Result<GraphStats, StorageError> {
    counts(storage, scope, Some(at)).await
}

/// [`GraphStats`] at HEAD: the open rows of `scope` (or of the whole store
/// when `scope` is `None`), any open working-band row included.
///
/// It reads with no snapshot predicate, as every HEAD read does, so it never
/// depends on how an open window's end is stored.
///
/// # Errors
/// As [`graph_stats`].
pub async fn graph_stats_at_head(
    storage: &dyn Storage,
    scope: Option<Scope>,
) -> Result<GraphStats, StorageError> {
    counts(storage, scope, None).await
}

/// The node and edge counts behind [`graph_stats`] and
/// [`graph_stats_at_head`]; `snapshot` `None` reads HEAD.
async fn counts(
    storage: &dyn Storage,
    scope: Option<Scope>,
    snapshot: Option<SnapshotPredicate>,
) -> Result<GraphStats, StorageError> {
    let mut stats = GraphStats::default();

    let node_counts = storage
        .node_counts(NodeQuery {
            scope: scope.clone(),
            snapshot,
            ..Default::default()
        })
        .await?;
    for count in node_counts {
        stats.node_count += count.nodes;
        *stats.nodes_by_kind.entry(count.kind).or_insert(0) += count.nodes;
    }

    let edge_counts = storage
        .edge_counts(EdgeQuery {
            scope,
            snapshot,
            ..Default::default()
        })
        .await?;
    for count in edge_counts {
        stats.edge_count += count.edges;
        *stats.edges_by_kind.entry(count.label).or_insert(0) += count.edges;
        *stats
            .edges_by_confidence_tier
            .entry(confidence_tier_label(count.confidence_tier).to_string())
            .or_insert(0) += count.edges;
    }

    Ok(stats)
}

/// How many nodes of one scope there are, and how many carry a summary.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnrichmentCounts {
    /// Every open node in the scope.
    pub total_nodes: u64,
    /// Open nodes whose enrichment is present.
    pub summarized_nodes: u64,
}

impl EnrichmentCounts {
    /// `summarized_nodes / total_nodes`, or `0.0` for an empty scope.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn coverage_ratio(&self) -> f32 {
        if self.total_nodes == 0 {
            0.0
        } else {
            self.summarized_nodes as f32 / self.total_nodes as f32
        }
    }
}

/// Counts `scope`'s open (HEAD) nodes and those that carry a summary, from
/// [`hylla_storage::Storage::node_counts`].
///
/// # Errors
/// The count's own [`StorageError`], unwrapped: the count is the only
/// source of failure, so a caller branches on the storage variant (an unknown
/// artifact stays `ArtifactNotFound`) with no search error around it.
pub async fn enrichment_coverage(
    storage: &dyn Storage,
    scope: Scope,
) -> Result<EnrichmentCounts, StorageError> {
    let node_counts = storage
        .node_counts(NodeQuery {
            scope: Some(scope),
            ..Default::default()
        })
        .await?;
    Ok(node_counts
        .into_iter()
        .fold(EnrichmentCounts::default(), |sum, count| EnrichmentCounts {
            total_nodes: sum.total_nodes + count.nodes,
            summarized_nodes: sum.summarized_nodes + count.enriched,
        }))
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
        ArtifactRef, ChangeSet, Edge, EdgeFamily, Enrichment, EnrichmentStatus, Node, NodeCore,
        NodeIdBuilder, Snapshot, SnapshotPredicate, SnapshotWindow,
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
            position: None,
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

    /// The parity oracle: the counts as a whole-row drain of every stream
    /// gives them, which is what `graph_stats` computed before storage
    /// aggregated.
    async fn drained_stats(
        storage: &dyn Storage,
        scope: Option<Scope>,
        at: Option<SnapshotPredicate>,
    ) -> GraphStats {
        use futures::TryStreamExt;
        let mut stats = GraphStats::default();
        let nodes: Vec<Node> = storage
            .nodes(NodeQuery {
                scope: scope.clone(),
                snapshot: at,
                ..Default::default()
            })
            .try_collect()
            .await
            .expect("drain nodes");
        for node in nodes {
            stats.node_count += 1;
            *stats
                .nodes_by_kind
                .entry(node.core.kind.to_string())
                .or_insert(0) += 1;
        }
        let edges: Vec<Edge> = storage
            .edges(EdgeQuery {
                scope,
                snapshot: at,
                ..Default::default()
            })
            .try_collect()
            .await
            .expect("drain edges");
        for edge in edges {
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
        stats
    }

    /// The parity oracle for [`enrichment_coverage`]: a HEAD drain of every
    /// node row, read whole.
    async fn drained_coverage(storage: &dyn Storage, scope: Scope) -> EnrichmentCounts {
        use futures::TryStreamExt;
        let nodes: Vec<Node> = storage
            .nodes(NodeQuery {
                scope: Some(scope),
                ..Default::default()
            })
            .try_collect()
            .await
            .expect("drain nodes");
        EnrichmentCounts {
            total_nodes: nodes.len() as u64,
            summarized_nodes: nodes.iter().filter(|n| n.enrichment.is_some()).count() as u64,
        }
    }

    fn summary() -> Enrichment {
        Enrichment {
            algo_provenance: "summarize@0.1.0".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: EnrichmentStatus::Enriched,
            summary: "a summary".to_string(),
        }
    }

    fn at_band(band: i64) -> SnapshotPredicate {
        SnapshotPredicate::at(Snapshot::committed(band).unwrap())
    }

    /// Storage's aggregate counts equal a whole-row drain on a fixture with
    /// several node kinds and edge labels, rows closed by a later band, two
    /// artifacts and two branches, at every pin and scope the callers use.
    #[tokio::test]
    async fn counts_match_a_whole_row_drain_across_closed_rows_artifacts_and_branches() {
        let storage = store().await;
        let a_main = artifact();
        let a_dev = ArtifactRef::new("github.com/hylla-io/stats-fixture", "dev").unwrap();
        let b_main = ArtifactRef::new("github.com/hylla-io/stats-other", "main").unwrap();
        let scope_a = Scope::Artifact(a_main.clone());
        let scope_dev = Scope::Artifact(a_dev.clone());
        let scope_b = Scope::Artifact(b_main.clone());

        let f1 = node(&a_main, "f1.rs", "code.Function", "f1");
        let mut f2 = node(&a_main, "f2.rs", "code.Function", "f2");
        f2.enrichment = Some(summary());
        let s1 = node(&a_main, "s1.rs", "file.Source", "s1");
        let calls = edge(
            scope_a.clone(),
            &f1,
            &f2,
            "calls",
            ConfidenceTier::Extracted,
        );
        let imports = edge(
            scope_a.clone(),
            &s1,
            &f1,
            "imports",
            ConfidenceTier::Inferred,
        );
        let contains = Edge {
            edge_family: EdgeFamily::Contains,
            relation_kind: None,
            ..edge(
                scope_a.clone(),
                &s1,
                &f2,
                "unused",
                ConfidenceTier::Extracted,
            )
        };
        storage
            .apply(ChangeSet {
                scope: scope_a.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![f1.clone(), f2, s1],
                edges: vec![calls.clone(), imports, contains],
            })
            .await
            .expect("apply a/main band 1");

        // Band 2 revises f1 and `calls`, closing their band-1 rows, and adds
        // a fourth kind.
        let band2 = SnapshotWindow::open(Snapshot::committed(2).unwrap());
        let mut f1_v2 = f1;
        f1_v2.version = band2;
        f1_v2.enrichment = Some(summary());
        let mut t1 = node(&a_main, "t1.rs", "code.Type", "t1");
        t1.version = band2;
        let mut calls_v2 = calls;
        calls_v2.confidence_tier = ConfidenceTier::Ambiguous;
        calls_v2.version = band2;
        storage
            .apply(ChangeSet {
                scope: scope_a.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![f1_v2, t1],
                edges: vec![calls_v2],
            })
            .await
            .expect("apply a/main band 2");

        let d1 = node(&a_dev, "d1.rs", "code.Function", "d1");
        let d2 = node(&a_dev, "d2.rs", "file.Source", "d2");
        let dev_calls = edge(
            scope_dev.clone(),
            &d2,
            &d1,
            "calls",
            ConfidenceTier::Inferred,
        );
        storage
            .apply(ChangeSet {
                scope: scope_dev.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![d1, d2],
                edges: vec![dev_calls],
            })
            .await
            .expect("apply a/dev");

        let mut b1 = node(&b_main, "b1.md", "doc.Section", "b1");
        b1.enrichment = Some(summary());
        let b2 = node(&b_main, "b2.md", "doc.Section", "b2");
        let cites = edge(
            scope_b.clone(),
            &b1,
            &b2,
            "cites",
            ConfidenceTier::Ambiguous,
        );
        storage
            .apply(ChangeSet {
                scope: scope_b.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![b1, b2],
                edges: vec![cites],
            })
            .await
            .expect("apply b/main");

        // The fixture holds closed rows: the band-1 pin still sees f1's first
        // window and the Extracted `calls`, the band-2 pin sees their successors.
        let band1 = graph_stats(&storage, Some(scope_a.clone()), at_band(1))
            .await
            .expect("stats at band 1");
        assert_eq!(band1.node_count, 3);
        assert_eq!(
            band1.edges_by_confidence_tier.get("EXTRACTED").copied(),
            Some(2)
        );
        let band2 = graph_stats(&storage, Some(scope_a.clone()), at_band(2))
            .await
            .expect("stats at band 2");
        assert_eq!(band2.node_count, 4);
        assert_eq!(
            band2.edges_by_confidence_tier.get("AMBIGUOUS").copied(),
            Some(1)
        );
        assert_eq!(band2.edges_by_kind.get("contains").copied(), Some(1));

        for scope in [
            Some(scope_a.clone()),
            Some(scope_dev.clone()),
            Some(scope_b.clone()),
            None,
        ] {
            for at in [at_band(1), at_band(2)] {
                assert_eq!(
                    graph_stats(&storage, scope.clone(), at)
                        .await
                        .expect("stats"),
                    drained_stats(&storage, scope.clone(), Some(at)).await,
                    "graph_stats at {at:?} over {scope:?}"
                );
            }
            assert_eq!(
                graph_stats_at_head(&storage, scope.clone())
                    .await
                    .expect("stats at HEAD"),
                drained_stats(&storage, scope.clone(), None).await,
                "graph_stats_at_head over {scope:?}"
            );
        }

        // HEAD counts the open rows only: f1 and `calls` count once, as their
        // band-2 rows, beside the band-2 type node.
        let head = graph_stats_at_head(&storage, Some(scope_a.clone()))
            .await
            .expect("stats at HEAD");
        assert_eq!(head.node_count, 4);
        assert_eq!(head.edge_count, 3);
        assert_eq!(
            head.edges_by_confidence_tier.get("EXTRACTED").copied(),
            Some(1)
        );
        assert_eq!(
            head.edges_by_confidence_tier.get("INFERRED").copied(),
            Some(1)
        );
        assert_eq!(
            head.edges_by_confidence_tier.get("AMBIGUOUS").copied(),
            Some(1)
        );
        let whole = graph_stats_at_head(&storage, None)
            .await
            .expect("stats at HEAD");
        assert_eq!((whole.node_count, whole.edge_count), (8, 5));
        for scope in [scope_a, scope_dev, scope_b] {
            assert_eq!(
                enrichment_coverage(&storage, scope.clone())
                    .await
                    .expect("coverage"),
                drained_coverage(&storage, scope.clone()).await,
                "enrichment_coverage over {scope:?}"
            );
        }
    }

    /// The ratio is the summarized share, and an empty scope is `0.0`.
    #[test]
    fn coverage_ratio_is_the_summarized_share_and_zero_when_empty() {
        let half = EnrichmentCounts {
            total_nodes: 4,
            summarized_nodes: 2,
        };
        assert_eq!(half.coverage_ratio(), 0.5);
        assert_eq!(EnrichmentCounts::default().coverage_ratio(), 0.0);
    }
}
