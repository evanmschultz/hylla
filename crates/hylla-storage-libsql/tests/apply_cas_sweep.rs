//! ROUTE 3 — the committed, non-evict `Structural` `apply_cas` write.
//!
//! `apply_cas` closes node windows through the same batch body ordinary
//! `apply` uses, so an embedding left open behind one of those closes
//! resurfaces at HEAD: `top_k` filters the EMBEDDING window, never the node's.
//!
//! Runs against a REAL on-disk `LibsqlStorage`. Raw verification reads go
//! through a SECOND real libsql connection and use `count(node_id)` /
//! enumeration, never `count(*)` (DL-192 misplan hazard).

use std::num::NonZeroU32;

use hylla_model::{
    ArtifactRef, ChangeSet, HashHex, Locator, Node, NodeCore, NodeId, NodeIdBuilder, Scope,
    Snapshot, SnapshotWindow,
};
use hylla_storage::{
    CasExpectation, CasIntent, EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite, VectorIndex,
};
use hylla_storage_libsql::LibsqlStorage;

const DIM: usize = 8;
const REGION_A: &str = "ef46db3751d8e999";

fn probe_vec() -> Vec<f32> {
    let mut v = vec![0.0_f32; DIM];
    v[0] = 1.0;
    v
}

fn located_node(a: &ArtifactRef, segment: &str, file: &str, snapshot: Snapshot) -> Node {
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(a).segment(segment).build(),
            scope: Scope::Artifact(a.clone()),
            kind: "code.Function".into(),
            name: segment.into(),
            locator: Some(Locator {
                file_path: String::from(file).into(),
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
        version: SnapshotWindow::open(snapshot),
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

async fn second_conn(path: &std::path::Path) -> libsql::Connection {
    let db = libsql::Builder::new_local(path)
        .build()
        .await
        .expect("second libsql handle");
    db.connect().expect("second connection")
}

/// Every `(version_start, version_end)` embedding window stored for `id`,
/// oldest first — the shape the leak is visible in: an OPEN window carrying
/// `None` where the committing snapshot was required.
async fn embedding_windows(path: &std::path::Path, id: &NodeId) -> Vec<(i64, Option<i64>)> {
    let conn = second_conn(path).await;
    let mut rows = conn
        .query(
            "SELECT version_start, version_end FROM node_embeddings
             WHERE node_id = ?1 ORDER BY version_start",
            libsql::params![id.as_str()],
        )
        .await
        .expect("embedding window query");
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.expect("window row") {
        out.push((
            row.get::<i64>(0).expect("version_start"),
            row.get::<Option<i64>>(1).expect("version_end"),
        ));
    }
    out
}

async fn total_embedding_rows(path: &std::path::Path) -> i64 {
    let conn = second_conn(path).await;
    let mut rows = conn
        .query("SELECT count(node_id) FROM node_embeddings", ())
        .await
        .expect("embedding count query");
    let row = rows.next().await.expect("row read").expect("row present");
    row.get::<i64>(0).expect("total")
}

async fn open_node_rows(path: &std::path::Path, id: &NodeId) -> i64 {
    let conn = second_conn(path).await;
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

/// A committed `Structural` CAS re-ingest that drops one node: the batch
/// restates the dropped node with a CLOSED window and opens its replacement at
/// the committing snapshot. No `evict_file_paths`, so the route-specific
/// retirement plan is empty and only the set-wise sweep can retire the
/// embedding.
#[tokio::test]
async fn committed_structural_cas_close_retires_the_embedding_window() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("apply-cas-sweep.sqlite3");
    let storage = on_disk_store(&path).await;

    let a = ArtifactRef::new("github.com/hylla-io/apply-cas-sweep", "main").expect("artifact");
    let scope = Scope::Artifact(a.clone());
    let c1 = Snapshot::committed(1).expect("c1");
    let c2 = Snapshot::committed(2).expect("c2");
    let doomed = located_node(&a, "doomed", "src/lib.rs", c1);

    storage
        .apply(changeset(&a, vec![doomed.clone()]))
        .await
        .expect("apply committed node");
    storage
        .apply_embedding_outcomes(&scope, vec![embedded_write(&doomed)])
        .await
        .expect("apply embedding");
    assert_eq!(
        embedding_windows(&path, &doomed.core.id).await,
        vec![(c1.value(), None)],
        "embedding starts open at the node's snapshot"
    );

    let mut closed = doomed.clone();
    closed.version = SnapshotWindow::open(c1).close(c2).expect("closable window");
    let replacement = located_node(&a, "kept", "src/lib.rs", c2);
    storage
        .apply_cas(
            changeset(&a, vec![closed, replacement]),
            CasExpectation {
                node_id: doomed.core.id.clone(),
                expected_version_start: c1,
                intent: CasIntent::Structural {
                    expected_region_hash: HashHex::parse(REGION_A).expect("region hash"),
                },
            },
        )
        .await
        .expect("committed structural CAS");

    assert_eq!(
        open_node_rows(&path, &doomed.core.id).await,
        0,
        "the dropped node is absent at HEAD"
    );
    assert_eq!(
        embedding_windows(&path, &doomed.core.id).await,
        vec![(c1.value(), Some(c2.value()))],
        "LEAK: the embedding window must be CLOSED at the committing snapshot"
    );

    // k STRICTLY GREATER than the total embedding row count.
    let total = total_embedding_rows(&path).await;
    let k = NonZeroU32::new(u32::try_from(total).expect("total fits u32") + 8).expect("k");
    let hits = VectorIndex::top_k(&storage, &probe_vec(), k, Some(&scope))
        .await
        .expect("top_k");
    assert!(
        !hits.iter().any(|h| h.id == doomed.core.id),
        "LEAK: top_k at HEAD returned the dropped node {}",
        doomed.core.id.as_str()
    );
}
