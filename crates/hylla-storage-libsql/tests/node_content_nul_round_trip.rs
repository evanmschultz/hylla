//! A node's `content` is arbitrary source bytes and may legally contain
//! U+0000 — real files use it as an in-band delimiter. SQLite stores those
//! bytes whole, so a read that stops at the first NUL loses content silently
//! and desynchronises the embedding CAS preflight from what was written.
//!
//! Both read paths are asserted against real on-disk libsql, and the NUL-free
//! node is the positive control: without it a decoder that mangled ordinary
//! text could satisfy the NUL clause alone.

use std::num::NonZeroU32;

use hylla_model::{
    ArtifactRef, ChangeSet, HashHex, Locator, Node, NodeCore, NodeIdBuilder, Scope, Snapshot,
    SnapshotWindow,
};
use hylla_storage::{EmbeddingOutcome, EmbeddingWrite, VectorIndex};
use hylla_storage_libsql::LibsqlStorage;

const DIM: usize = 8;

fn probe_vec() -> Vec<f32> {
    let mut v = vec![0.0_f32; DIM];
    v[0] = 1.0;
    v
}

fn node_with_content(a: &ArtifactRef, segment: &str, content: &str, snapshot: i64) -> Node {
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
                region_hash: HashHex::parse("ef46db3751d8e999").expect("region hash"),
                file_raw_hash: HashHex::parse("ea797be75ac87c05").expect("raw hash"),
                file_norm_hash: HashHex::parse("eff696b098387009").expect("norm hash"),
            }),
            content: Some(content.to_owned()),
            veracity: None,
            embedding_rejected: false,
        },
        version: SnapshotWindow::open(Snapshot::new(snapshot)),
        enrichment: None,
    }
}

fn embedded_write(node: &Node) -> EmbeddingWrite {
    EmbeddingWrite {
        node_id: node.core.id.clone(),
        expected_version_start: node.version.version_start,
        expected_content_fingerprint: node.core.content_fingerprint(),
        outcome: EmbeddingOutcome::Embedded(probe_vec()),
    }
}

/// Drives one node's content through BOTH read paths: `row_to_node` via the
/// point read, and the embedding CAS preflight, which re-reads `content` and
/// refingerprints it — a short read drifts against the fingerprint the writer
/// computed in memory.
async fn assert_content_round_trips(db_name: &str, segment: &str, content: &str) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join(db_name);
    let storage = LibsqlStorage::open_local(&path).await.expect("open_local");
    storage
        .configure_embedding_dim(NonZeroU32::new(DIM as u32).expect("dim"))
        .expect("configure dim");
    storage.ensure_schema().await.expect("ensure_schema");

    let a = ArtifactRef::new("github.com/hylla-io/nul-round-trip", "main").expect("artifact");
    let scope = Scope::Artifact(a.clone());
    let snapshot = Snapshot::committed(2).expect("committed snapshot").value();
    let node = node_with_content(&a, segment, content, snapshot);

    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![node.clone()],
            edges: Vec::new(),
        })
        .await
        .expect("apply node");

    let read = storage
        .get_node(&scope, &node.core.id)
        .await
        .expect("get_node");
    let got = read.core.content.as_deref().expect("read content");
    assert_eq!(
        got.len(),
        content.len(),
        "row_to_node truncated {segment}: read {} bytes of {}",
        got.len(),
        content.len()
    );
    assert_eq!(
        got.as_bytes(),
        content.as_bytes(),
        "row_to_node must return the written bytes for {segment}"
    );

    storage
        .apply_embedding_outcomes(&scope, vec![embedded_write(&node)])
        .await
        .expect("the CAS preflight must refingerprint the bytes that were written");
}

/// Valid UTF-8, one NUL used as a delimiter, substantive text on both sides so
/// a truncation shortens the value.
#[tokio::test]
async fn node_content_survives_an_embedded_nul_on_both_read_paths() {
    let content = format!(
        "{}\u{0}{}",
        "cache-key-prefix ".repeat(16),
        "body ".repeat(64)
    );
    assert_content_round_trips("with-nul.sqlite3", "with_nul", &content).await;
}

/// POSITIVE CONTROL: without it, a decoder that mangled ordinary text could
/// satisfy the NUL clause alone.
#[tokio::test]
async fn node_content_without_a_nul_round_trips_unchanged() {
    let content = "ordinary source text with no nul at all\n".repeat(8);
    assert_content_round_trips("without-nul.sqlite3", "without_nul", &content).await;
}
