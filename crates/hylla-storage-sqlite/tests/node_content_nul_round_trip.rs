//! A node's `content` is arbitrary source bytes and may legally contain
//! U+0000 — real files use it as an in-band delimiter. SQLite stores those
//! bytes whole, so a read that stops at the first NUL loses content silently
//! and desynchronises the embedding CAS preflight from what was written.
//!
//! Every read path is asserted against real on-disk SQLite, and each NUL case
//! is paired with a NUL-free control: without it a decoder that mangled
//! ordinary text could satisfy the NUL clause alone.

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Enrichment, EnrichmentStatus,
    HashHex, Locator, Node, NodeCore, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use hylla_storage::traits::{CasExpectation, CasIntent, EnrichmentChildAnchor};
use hylla_storage::{EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite, VectorIndex};
use hylla_storage_sqlite::SqliteStorage;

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

/// Drives one node's content through BOTH read paths: `row_to_node` via the
/// point read, and the embedding CAS preflight, which re-reads `content` and
/// refingerprints it — a short read drifts against the fingerprint the writer
/// computed in memory.
async fn assert_content_round_trips(db_name: &str, segment: &str, content: &str) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join(db_name);
    let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
        .await
        .expect("open_local");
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
            position: hylla_test_support::fixtures::fixture_position(),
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

fn enrichment(summary: &str) -> Enrichment {
    Enrichment {
        algo_provenance: "hylla-enrich.summary@0.1.0".into(),
        algo_version: "1".into(),
        review_due: false,
        last_reviewed_at: None,
        review_pass: 1,
        status: EnrichmentStatus::Enriched,
        summary: summary.to_string(),
    }
}

/// Drives a file node and the tier-2 node extracted from a span inside it
/// through the apply-path reads: `apply_cas`'s CAS gate refingerprints BOTH
/// rows' content, and its `EnrichmentSubmit` graft re-reads the target's
/// content and WRITES IT BACK — so a short read there truncates the stored
/// value permanently, not just the answer to one query.
async fn assert_contained_pair_round_trips(
    db_name: &str,
    prefix: &str,
    parent_content: &str,
    child_content: &str,
) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join(db_name);
    let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
        .await
        .expect("open_local");
    storage
        .configure_embedding_dim(NonZeroU32::new(DIM as u32).expect("dim"))
        .expect("configure dim");
    storage.ensure_schema().await.expect("ensure_schema");

    let a = ArtifactRef::new("github.com/hylla-io/nul-round-trip", "main").expect("artifact");
    let scope = Scope::Artifact(a.clone());
    let snapshot = Snapshot::committed(3).expect("committed snapshot").value();

    let parent = node_with_content(&a, &format!("{prefix}_file"), parent_content, snapshot);
    let child = node_with_content(&a, &format!("{prefix}_tier2"), child_content, snapshot);
    let contains = Edge {
        from: parent.core.id.clone(),
        to: child.core.id.clone(),
        edge_family: EdgeFamily::Contains,
        relation_kind: None,
        scope: scope.clone(),
        algo_provenance: "hylla-ingest.structural@0.2.0".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        axes: hylla_test_support::fixtures::fixture_axes(),
        version: SnapshotWindow::open(Snapshot::new(snapshot)),
    };

    storage
        .apply(ChangeSet {
            position: hylla_test_support::fixtures::fixture_position(),
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![parent.clone(), child.clone()],
            edges: vec![contains],
        })
        .await
        .expect("apply contained pair");

    let mut children = BTreeMap::new();
    children.insert(
        child.core.id.clone(),
        EnrichmentChildAnchor {
            expected_version_start: child.version.version_start,
            expected_content_hash: child.core.content_fingerprint(),
            expected_prior_enrichment: None,
        },
    );
    let expect = CasExpectation {
        node_id: parent.core.id.clone(),
        expected_version_start: parent.version.version_start,
        intent: CasIntent::EnrichmentSubmit {
            expected_content_fingerprint: parent.core.content_fingerprint(),
            expected_prior_enrichment: None,
            children,
        },
    };
    let mut submitted = parent.clone();
    submitted.enrichment = Some(enrichment("grounded in the tier-2 child"));

    storage
        .apply_cas(
            ChangeSet {
                position: hylla_test_support::fixtures::fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![submitted],
                edges: Vec::new(),
            },
            expect,
        )
        .await
        .expect("the CAS gate must refingerprint the bytes that were written");

    for (label, node, want) in [
        ("file", &parent, parent_content),
        ("tier2", &child, child_content),
    ] {
        let read = storage
            .get_node(&scope, &node.core.id)
            .await
            .expect("get_node");
        let got = read.core.content.as_deref().expect("read content");
        assert_eq!(
            got.len(),
            want.len(),
            "the {label} node's content was truncated across the CAS graft: read {} bytes of {}",
            got.len(),
            want.len()
        );
        assert_eq!(
            got.as_bytes(),
            want.as_bytes(),
            "the {label} node must still hold the written bytes after the CAS graft"
        );
    }
}

/// The production shape: a file node whose source uses U+0000 as an in-band
/// delimiter, plus the tier-2 node extracted from a span that carries it too.
#[tokio::test]
async fn a_contained_pair_carrying_nuls_survives_the_apply_path_reads() {
    let parent = format!(
        "export const suggestionKey = {}\u{0}{}",
        "'prefix' ".repeat(24),
        "body ".repeat(48)
    );
    let child = format!(
        "const key = {}\u{0}{}",
        "'k' ".repeat(16),
        "tail ".repeat(32)
    );
    assert_contained_pair_round_trips("pair-with-nul.sqlite3", "pair_nul", &parent, &child).await;
}

/// POSITIVE CONTROL for the apply path: the same shapes without a NUL.
#[tokio::test]
async fn a_contained_pair_without_nuls_survives_the_apply_path_reads() {
    let parent = "export const suggestionKey = 'plain'\n".repeat(12);
    let child = "const key = 'plain'\n".repeat(12);
    assert_contained_pair_round_trips("pair-plain.sqlite3", "pair_plain", &parent, &child).await;
}
