//! Probe harness: does a node whose window is CLOSED still surface from
//! `top_k` at HEAD, because its `node_embeddings` row was never retired?
//!
//! Runs against a REAL on-disk `LibsqlStorage` (never in-memory, never the
//! external `sqlite3` binary). Raw verification reads go through a SECOND real
//! libsql connection to the same file and use `count(node_id)`, never
//! `count(*)` (DL-192 misplan hazard).

use std::num::NonZeroU32;

use hylla_model::{
    ArtifactRef, ChangeSet, HashHex, Locator, Node, NodeCore, NodeId, NodeIdBuilder, Scope,
    Snapshot, SnapshotWindow,
};
use hylla_storage::{
    EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite, PromoteWorking, VectorIndex, WorkingClose,
    WorkingSetOp,
};
use hylla_storage_libsql::LibsqlStorage;

const DIM: usize = 8;
const REGION_A: &str = "ef46db3751d8e999";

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
                file_path: String::from("src/lib.rs").into(),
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
        version: SnapshotWindow::open(Snapshot::new(snapshot)),
        enrichment: None,
    }
}

fn changeset(a: &ArtifactRef, nodes: Vec<Node>) -> ChangeSet {
    ChangeSet {
        scope: Scope::Artifact(a.clone()),
        evict_file_paths: Vec::new(),
        nodes,
        edges: Vec::new(),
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

/// `(total embedding rows, OPEN embedding rows)` read through a SECOND real
/// libsql connection on the same file. `count(node_id)` deliberately — a bare
/// `count(*)` misplans onto the empty expression index (DL-192).
async fn raw_embedding_counts(path: &std::path::Path) -> (i64, i64) {
    let db = libsql::Builder::new_local(path)
        .build()
        .await
        .expect("second libsql handle");
    let conn = db.connect().expect("second connection");
    let mut rows = conn
        .query(
            "SELECT count(node_id), \
             (SELECT count(node_id) FROM node_embeddings WHERE version_end IS NULL) \
             FROM node_embeddings",
            (),
        )
        .await
        .expect("raw embedding count query");
    let row = rows
        .next()
        .await
        .expect("count row read")
        .expect("count row present");
    (
        row.get::<i64>(0).expect("total"),
        row.get::<i64>(1).expect("open"),
    )
}

async fn open_node_rows(path: &std::path::Path, id: &NodeId) -> i64 {
    let db = libsql::Builder::new_local(path)
        .build()
        .await
        .expect("second libsql handle");
    let conn = db.connect().expect("second connection");
    let mut rows = conn
        .query(
            "SELECT count(node_id) FROM nodes WHERE node_id = ?1 AND version_end IS NULL",
            libsql::params![id.as_str()],
        )
        .await
        .expect("open node count query");
    let row = rows.next().await.expect("row read").expect("row present");
    row.get::<i64>(0).expect("open node count")
}

async fn on_disk_store(path: &std::path::Path) -> LibsqlStorage {
    let storage = LibsqlStorage::open_local(path).await.expect("open_local");
    storage
        .configure_embedding_dim(NonZeroU32::new(DIM as u32).expect("dim"))
        .expect("configure dim");
    storage.ensure_schema().await.expect("ensure_schema");
    storage
}

/// ROUTE 1 — the live GDD-commit path: `advance_working_set(Close)` then
/// `promote_working`.
///
/// FALSIFIER: `top_k` returns ZERO hits for the deleted id AND the open
/// embedding count is 0.
#[tokio::test]
async fn probe_gdd_commit_route_deleted_node_still_returned_by_top_k() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("probe-gdd.sqlite3");
    let storage = on_disk_store(&path).await;

    let a = ArtifactRef::new("github.com/hylla-io/probe-gdd", "main").expect("artifact");
    let scope = Scope::Artifact(a.clone());
    let node = located_node(&a, "doomed", Snapshot::committed(2).unwrap().value());

    storage
        .apply(changeset(&a, vec![node.clone()]))
        .await
        .expect("apply committed node");
    let report = storage
        .apply_embedding_outcomes(&scope, vec![embedded_write(&node)])
        .await
        .expect("apply embedding");
    eprintln!(
        "PROBE1 embedded={} rejected={}",
        report.embedded, report.rejected_over_cap
    );

    let (total_before, open_before) = raw_embedding_counts(&path).await;
    eprintln!("PROBE1 BEFORE embedding rows total={total_before} open={open_before}");

    // GDD mid-session delete: close the committed row into working band 2.
    storage
        .advance_working_set(vec![WorkingSetOp::Close(WorkingClose {
            scope: scope.clone(),
            id: node.core.id.clone(),
            expected_snapshot: Snapshot::committed(2).unwrap(),
            expected_region_hash: HashHex::parse(REGION_A).unwrap(),
        })])
        .await
        .expect("working close");

    // GDD commit.
    let promote = storage
        .promote_working(PromoteWorking {
            artifact: a.clone(),
            band: 2,
            version: None,
            label: None,
            git_hash: Some("deadbeef".into()),
        })
        .await
        .expect("promote_working");
    eprintln!(
        "PROBE1 promote committed_snapshot={:?} rows_promoted={} residue_deleted={}",
        promote.committed_snapshot, promote.rows_promoted, promote.residue_deleted
    );

    let open_nodes = open_node_rows(&path, &node.core.id).await;
    eprintln!("PROBE1 open node rows for deleted id = {open_nodes}");

    let (total_after, open_after) = raw_embedding_counts(&path).await;
    eprintln!("PROBE1 AFTER embedding rows total={total_after} open={open_after}");

    // k STRICTLY GREATER than the total embedding row count.
    let k = NonZeroU32::new(u32::try_from(total_after).unwrap() + 8).expect("k");
    let hits = VectorIndex::top_k(&storage, &probe_vec(), k, Some(&scope))
        .await
        .expect("top_k");
    eprintln!(
        "PROBE1 top_k k={} hits={:?}",
        k,
        hits.iter()
            .map(|h| h.id.as_str().to_string())
            .collect::<Vec<_>>()
    );

    assert_eq!(
        open_nodes, 0,
        "the node must be absent at HEAD after commit"
    );
    assert!(
        !hits.iter().any(|h| h.id == node.core.id),
        "LEAK: top_k returned the deleted node {}",
        node.core.id.as_str()
    );
    assert_eq!(
        open_after, 0,
        "LEAK: deleted node still has an OPEN node_embeddings row"
    );
}

/// ROUTE 2 — plain `apply` closing a node window with EMPTY `evict_file_paths`.
///
/// FALSIFIER: same as route 1.
#[tokio::test]
async fn probe_plain_apply_empty_evict_deleted_node_still_returned_by_top_k() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("probe-apply.sqlite3");
    let storage = on_disk_store(&path).await;

    let a = ArtifactRef::new("github.com/hylla-io/probe-apply", "main").expect("artifact");
    let scope = Scope::Artifact(a.clone());
    let node = located_node(&a, "doomed", Snapshot::committed(2).unwrap().value());

    storage
        .apply(changeset(&a, vec![node.clone()]))
        .await
        .expect("apply committed node");
    storage
        .apply_embedding_outcomes(&scope, vec![embedded_write(&node)])
        .await
        .expect("apply embedding");

    let (total_before, open_before) = raw_embedding_counts(&path).await;
    eprintln!("PROBE2 BEFORE embedding rows total={total_before} open={open_before}");

    // Pre-closed window, EMPTY evict_file_paths.
    let mut closed = node.clone();
    closed.version = SnapshotWindow::open(Snapshot::committed(2).unwrap())
        .close(Snapshot::committed(3).unwrap())
        .expect("closable window");
    storage
        .apply(changeset(&a, vec![closed]))
        .await
        .expect("apply pre-closed window");

    let open_nodes = open_node_rows(&path, &node.core.id).await;
    eprintln!("PROBE2 open node rows for closed id = {open_nodes}");

    let (total_after, open_after) = raw_embedding_counts(&path).await;
    eprintln!("PROBE2 AFTER embedding rows total={total_after} open={open_after}");

    let k = NonZeroU32::new(u32::try_from(total_after).unwrap() + 8).expect("k");
    let hits = VectorIndex::top_k(&storage, &probe_vec(), k, Some(&scope))
        .await
        .expect("top_k");
    eprintln!(
        "PROBE2 top_k k={} hits={:?}",
        k,
        hits.iter()
            .map(|h| h.id.as_str().to_string())
            .collect::<Vec<_>>()
    );

    assert_eq!(open_nodes, 0, "the node must be absent at HEAD after close");
    assert!(
        !hits.iter().any(|h| h.id == node.core.id),
        "LEAK: top_k returned the closed node {}",
        node.core.id.as_str()
    );
    assert_eq!(
        open_after, 0,
        "LEAK: closed node still has an OPEN node_embeddings row"
    );
}
