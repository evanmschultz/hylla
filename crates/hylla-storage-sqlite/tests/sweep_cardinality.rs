//! CARDINALITY oracle for the committed-transaction embedding sweep: ONE apply
//! closes 4097 embedded nodes, crossing 1024, 2048 and 4096.
//!
//! A fixture closing ONE node cannot see a cap, page or rowid cursor — every
//! such shape keeps a single-node fixture green and leaks above its bound. The
//! assertions here are quantified over the WHOLE `node_embeddings` table, never
//! over a sampled id, so any bound is a failure rather than a silent leak.
//!
//! Runs against a REAL on-disk `SqliteStorage`. Raw verification reads go
//! through a SECOND real SQLite connection and use `count(node_id)`, never
//! `count(*)` (DL-192 misplan hazard).

use std::num::NonZeroU32;

use hylla_model::{
    ArtifactRef, ChangeSet, HashHex, Locator, Node, NodeCore, NodeIdBuilder, Scope, Snapshot,
    SnapshotWindow,
};
use hylla_storage::{EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite, VectorIndex};
use hylla_storage_sqlite::SqliteStorage;

const DIM: usize = 8;
const REGION_A: &str = "ef46db3751d8e999";
const FILE_PATH: &str = "src/lib.rs";

/// Crosses 1024, 2048 and 4096 — the plausible cap, page and batch bounds.
const DOOMED: usize = 4097;

fn probe_vec() -> Vec<f32> {
    let mut v = vec![0.0_f32; DIM];
    v[0] = 1.0;
    v
}

fn located_node(a: &ArtifactRef, segment: &str, snapshot: i64) -> Node {
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(a).segment(segment).build(),
            scope: Scope::Artifact(a.clone()),
            kind: "code.Function".into(),
            name: segment.into(),
            locator: Some(Locator {
                file_path: String::from(FILE_PATH).into(),
                start_byte: 0,
                end_byte: 10,
                start_line: 1,
                start_col: 0,
                end_line: 1,
                end_col: 10,
                region_hash: HashHex::parse(REGION_A).expect("region hash"),
                file_raw_hash: HashHex::parse("ea797be75ac87c05").expect("raw hash"),
                file_norm_hash: HashHex::parse("eff696b098387009").expect("norm hash"),
            }),
            content: Some(format!("eligible content for {segment}")),
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        axes: hylla_test_support::fixtures::fixture_axes(),
        version: SnapshotWindow::open(Snapshot::new(snapshot)),
        enrichment: None,
    }
}

fn embedded_write(node: &Node) -> EmbeddingWrite {
    EmbeddingWrite {
        node_id: node.core.id.clone(),
        facet: EmbeddingFacet::Content,
        expected_version_start: node.version.version_start,
        expected_content_fingerprint: node.core.content_fingerprint(),
        outcome: EmbeddingOutcome::Embedded(probe_vec()),
    }
}

/// `(total rows, open rows, retired rows, open rows with NO open node)` over
/// the WHOLE table, through a SECOND real connection on the same file.
async fn whole_table_embedding_counts(path: &std::path::Path) -> (i64, i64, i64, i64) {
    rusqlite::Connection::open(path)
        .expect("second connection")
        .query_row(
            "SELECT count(node_id), \
             (SELECT count(node_id) FROM node_embeddings WHERE version_end IS NULL), \
             (SELECT count(node_id) FROM node_embeddings WHERE version_end IS NOT NULL), \
             (SELECT count(e.node_id) FROM node_embeddings AS e \
              WHERE e.version_end IS NULL \
                AND NOT EXISTS ( \
                  SELECT 1 FROM nodes AS n \
                  WHERE n.scope_kind = e.scope_kind AND n.artifact_id = e.artifact_id \
                    AND n.branch = e.branch AND n.node_id = e.node_id \
                    AND n.version_end IS NULL)) \
             FROM node_embeddings",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .expect("whole-table embedding counts")
}

/// ONE committed apply closes 4097 embedded node windows with an EMPTY
/// `evict_file_paths`, and afterwards NO open embedding row lacks an open node.
#[tokio::test]
async fn one_apply_retires_every_embedding_window_across_4097_closed_nodes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("sweep-cardinality.sqlite3");
    let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
        .await
        .expect("open_local");
    storage
        .configure_embedding_dim(NonZeroU32::new(DIM as u32).expect("dim"))
        .expect("configure dim");
    storage.ensure_schema().await.expect("ensure_schema");

    let a = ArtifactRef::new("github.com/hylla-io/sweep-cardinality", "main").expect("artifact");
    let scope = Scope::Artifact(a.clone());
    let opened = Snapshot::committed(2).unwrap();
    let closed_at = Snapshot::committed(3).unwrap();

    let doomed: Vec<Node> = (0..DOOMED)
        .map(|i| located_node(&a, &format!("doomed-{i}"), opened.value()))
        .collect();

    storage
        .apply(ChangeSet {
            position: hylla_test_support::fixtures::fixture_position(),
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: doomed.clone(),
            edges: Vec::new(),
        })
        .await
        .expect("apply committed nodes");
    let report = storage
        .apply_embedding_outcomes(&scope, doomed.iter().map(embedded_write).collect())
        .await
        .expect("apply embeddings");
    assert_eq!(
        report.embedded as usize, DOOMED,
        "every doomed node must start with an embedding row"
    );

    let (t0, o0, r0, orphans0) = whole_table_embedding_counts(&path).await;
    eprintln!("SWEEP BEFORE total={t0} open={o0} retired={r0} orphan_open={orphans0}");
    assert_eq!((t0, o0), (DOOMED as i64, DOOMED as i64));

    // ONE transaction: every doomed window pre-closed, EMPTY evict_file_paths.
    // The survivor opens at the later snapshot, so the batch closes at 3 and
    // the sweep closes rather than deletes — retirement stays countable.
    let mut closing: Vec<Node> = doomed
        .iter()
        .map(|node| {
            let mut closed = node.clone();
            closed.axes = closed
                .axes
                .close(
                    hylla_test_support::fixtures::fixture_publication_position(),
                    true,
                )
                .expect("retired ingest axes");
            closed.version = SnapshotWindow::open(opened)
                .close(closed_at)
                .expect("closable window");
            closed
        })
        .collect();
    closing.push(located_node(&a, "survivor", closed_at.value()));

    storage
        .apply(ChangeSet {
            position: hylla_test_support::fixtures::fixture_position(),
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: closing,
            edges: Vec::new(),
        })
        .await
        .unwrap_or_else(|error| panic!("closing apply failed: {error:?}"));

    let (t1, o1, r1, orphans1) = whole_table_embedding_counts(&path).await;
    eprintln!("SWEEP AFTER total={t1} open={o1} retired={r1} orphan_open={orphans1}");

    assert_eq!(
        orphans1, 0,
        "LEAK: {orphans1} open embedding rows lack an open node after ONE committed apply"
    );
    assert_eq!(
        r1, DOOMED as i64,
        "every one of the {DOOMED} closed identities must have a retired embedding window"
    );
    assert_eq!(t1, DOOMED as i64, "retirement must not drop rows");
}
