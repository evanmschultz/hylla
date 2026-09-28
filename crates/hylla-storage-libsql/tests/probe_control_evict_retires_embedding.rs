//! POSITIVE CONTROL for `probe_deleted_node_vector_leak`: the SAME assertions,
//! run over the `evict_file_paths` route that DOES populate the embedding
//! retirement plan. If this passes while the sibling probe fails, the sibling's
//! RED is a real leak and not an always-red harness.

use std::num::NonZeroU32;

use hylla_model::{
    ArtifactRef, ChangeSet, HashHex, Locator, Node, NodeCore, NodeId, NodeIdBuilder, Scope,
    Snapshot, SnapshotWindow,
};
use hylla_storage::{EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite, VectorIndex};
use hylla_storage_libsql::LibsqlStorage;

const DIM: usize = 8;
const REGION_A: &str = "ef46db3751d8e999";
const FILE_PATH: &str = "src/lib.rs";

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

#[tokio::test]
async fn control_evict_route_retires_the_embedding_window() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("probe-evict.sqlite3");
    let storage = LibsqlStorage::open_local(&path).await.expect("open_local");
    storage
        .configure_embedding_dim(NonZeroU32::new(DIM as u32).expect("dim"))
        .expect("configure dim");
    storage.ensure_schema().await.expect("ensure_schema");

    let a = ArtifactRef::new("github.com/hylla-io/probe-evict", "main").expect("artifact");
    let scope = Scope::Artifact(a.clone());
    let node = located_node(&a, "doomed", Snapshot::committed(2).unwrap().value());

    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![node.clone()],
            edges: Vec::new(),
        })
        .await
        .expect("apply committed node");
    storage
        .apply_embedding_outcomes(&scope, vec![embedded_write(&node)])
        .await
        .expect("apply embedding");

    let (t0, o0) = raw_embedding_counts(&path).await;
    eprintln!("CONTROL BEFORE embedding rows total={t0} open={o0}");

    // Structural re-ingest that EVICTS the file the node lives under.
    let mut marker = located_node(
        &a,
        "eviction-marker",
        Snapshot::committed(3).unwrap().value(),
    );
    marker.core.locator = None;
    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: vec![String::from(FILE_PATH).into()],
            nodes: vec![marker],
            edges: Vec::new(),
        })
        .await
        .expect("apply eviction");

    let open_nodes = open_node_rows(&path, &node.core.id).await;
    let (t1, o1) = raw_embedding_counts(&path).await;
    eprintln!("CONTROL open node rows for evicted id = {open_nodes}");
    eprintln!("CONTROL AFTER embedding rows total={t1} open={o1}");

    let k = NonZeroU32::new(u32::try_from(t1).unwrap() + 8).expect("k");
    let hits = VectorIndex::top_k(&storage, &probe_vec(), k, Some(&scope))
        .await
        .expect("top_k");
    eprintln!(
        "CONTROL top_k k={} hits={:?}",
        k,
        hits.iter()
            .map(|h| h.id.as_str().to_string())
            .collect::<Vec<_>>()
    );

    assert_eq!(open_nodes, 0, "evicted node absent at HEAD");
    assert!(
        !hits.iter().any(|h| h.id == node.core.id),
        "evict route must not return the evicted node"
    );
    assert_eq!(o1, 0, "evict route retires the embedding window");
}
