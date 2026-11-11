//! A node's `name` is raw source text, not an identifier: a tier-2 node's name
//! is the WHOLE source expression it was extracted from, so a string literal
//! using U+0000 as an in-band delimiter puts that byte in `name`. SQLite stores
//! it whole; a read that stops at the first NUL hands callers a silently short
//! name and — because `content_fingerprint` covers kind, name, content AND
//! locator — desynchronises every CAS anchor derived from that row.
//!
//! `kind` rides the same treatment: it is raw declared text (DL-195), so
//! nothing structurally forbids the byte there either.
//!
//! Every read path is asserted against real on-disk libsql, and each NUL case
//! is paired with a NUL-free control: without it a decoder that mangled
//! ordinary text could satisfy the NUL clause alone.

use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::path::Path;

use hylla_model::{
    ArtifactRef, ChangeSet, Enrichment, EnrichmentStatus, HashHex, Locator, Node, NodeCore, NodeId,
    NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use hylla_storage::traits::{CasExpectation, CasIntent};
use hylla_storage::{
    EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite, VectorIndex, WorkingAdvance,
};
use hylla_storage_sqlite::SqliteStorage;

const DIM: usize = 8;

/// The smallest observed end-to-end reproducer's tier-2 name: the source
/// expression `doThing("a\0b")`, NUL and all.
const TIER2_NAME: &str = "doThing(\"a\u{0}b\")";

/// `TIER2_NAME`'s bytes, the shape the end-to-end oracle reads out of the
/// column. Spelled as a literal so a truncating read cannot also shorten the
/// expectation.
const TIER2_NAME_HEX: &str = "646f5468696e6728226100622229";

fn probe_vec() -> Vec<f32> {
    let mut v = vec![0.0_f32; DIM];
    v[0] = 1.0;
    v
}

fn locator() -> Locator {
    Locator {
        file_path: String::from("src/inlineExtension.ts").into(),
        start_byte: 0,
        end_byte: 10,
        start_line: 1,
        start_col: 0,
        end_line: 1,
        end_col: 10,
        region_hash: HashHex::parse("ef46db3751d8e999").expect("region hash"),
        file_raw_hash: HashHex::parse("ea797be75ac87c05").expect("raw hash"),
        file_norm_hash: HashHex::parse("eff696b098387009").expect("norm hash"),
    }
}

/// A tier-2-shaped node whose `name` is `name` verbatim. `segment` keys the
/// identity separately, so the name may carry bytes a node id may not.
fn node_named(
    a: &ArtifactRef,
    segment: &str,
    kind: &str,
    name: &str,
    snapshot: i64,
    located: bool,
) -> Node {
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(a).segment(segment).build(),
            scope: Scope::Artifact(a.clone()),
            kind: kind.into(),
            name: name.into(),
            locator: located.then(locator),
            content: Some(String::from("return doThing(\"a\u{0}b\");")),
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

async fn open_storage(dir: &Path, db_name: &str) -> SqliteStorage {
    let storage =
        SqliteStorage::open_local(&dir.join(db_name), hylla_model::GraphRole::Corpus, None)
            .await
            .expect("open_local");
    storage
        .configure_embedding_dim(NonZeroU32::new(DIM as u32).expect("dim"))
        .expect("configure dim");
    storage.ensure_schema().await.expect("ensure_schema");
    storage
}

/// The stored column's raw bytes, read through a SECOND real connection with
/// an explicit BLOB cast — the adapter under test cannot vouch for itself.
async fn raw_column(path: &Path, id: &NodeId, column: &str) -> Vec<u8> {
    rusqlite::Connection::open(path)
        .expect("second connection")
        .query_row(
            &format!(
                "SELECT CAST({column} AS BLOB) FROM nodes \
                 WHERE node_id = ?1 AND version_end IS NULL"
            ),
            [id.as_str()],
            |row| row.get(0),
        )
        .expect("raw bytes of the open row")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// ACCEPTANCE 1 + 2: `name`/`kind` round-trip byte-exact through node
/// hydration, and the embedding CAS preflight (`vector.rs`) plus the `apply_cas`
/// gate (`open_cas_row`) refingerprint the bytes that were written.
async fn assert_name_round_trips(db_name: &str, segment: &str, kind: &str, name: &str) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join(db_name);
    let storage = open_storage(dir.path(), db_name).await;

    let a = ArtifactRef::new("github.com/hylla-io/nul-name-round-trip", "main").expect("artifact");
    let scope = Scope::Artifact(a.clone());
    let snapshot = Snapshot::committed(2).expect("committed snapshot").value();
    let node = node_named(&a, segment, kind, name, snapshot, true);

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
    for (label, got, want) in [
        ("name", read.core.name.as_str(), name),
        ("kind", read.core.kind.as_str(), kind),
    ] {
        assert_eq!(
            got.len(),
            want.len(),
            "row_to_node truncated {label} of {segment}: read {} bytes of {}",
            got.len(),
            want.len()
        );
        assert_eq!(
            got.as_bytes(),
            want.as_bytes(),
            "row_to_node must return the written {label} bytes for {segment}"
        );
    }

    // The column itself, independent of the adapter's own decoding.
    assert_eq!(
        raw_column(&path, &node.core.id, "name").await,
        name.as_bytes(),
        "the stored name column must hold the written bytes"
    );

    storage
        .apply_embedding_outcomes(
            &scope,
            vec![EmbeddingWrite {
                node_id: node.core.id.clone(),
                facet: EmbeddingFacet::Content,
                expected_version_start: node.version.version_start,
                expected_content_fingerprint: node.core.content_fingerprint(),
                outcome: EmbeddingOutcome::Embedded(probe_vec()),
            }],
        )
        .await
        .expect("the embedding CAS preflight must refingerprint the written name");
}

/// The production shape: a tier-2 node whose name is a source expression
/// spanning U+0000.
#[tokio::test]
async fn node_name_survives_an_embedded_nul_on_the_read_paths() {
    assert_name_round_trips(
        "name-with-nul.sqlite3",
        "with_nul",
        "code.CallExpression",
        TIER2_NAME,
    )
    .await;
}

/// POSITIVE CONTROL: without it, a decoder that mangled ordinary text could
/// satisfy the NUL clause alone.
#[tokio::test]
async fn node_name_without_a_nul_round_trips_unchanged() {
    assert_name_round_trips(
        "name-plain.sqlite3",
        "without_nul",
        "code.CallExpression",
        "doThing(\"ab\")",
    )
    .await;
}

/// A declared node KIND carrying the byte — kinds are user-declared text, so
/// nothing structurally keeps U+0000 out of that column either.
#[tokio::test]
async fn node_kind_survives_an_embedded_nul_on_the_read_paths() {
    assert_name_round_trips(
        "kind-with-nul.sqlite3",
        "kind_nul",
        "code.Call\u{0}Expression",
        "doThing(\"ab\")",
    )
    .await;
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

/// ACCEPTANCE 2, apply-path half: the `apply_cas` gate reads the open row's
/// anchors AND the `EnrichmentSubmit` graft REWRITES `name`/`kind` from that
/// read — so a short read there truncates the stored value permanently.
async fn assert_cas_graft_preserves_name(db_name: &str, segment: &str, name: &str) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join(db_name);
    let storage = open_storage(dir.path(), db_name).await;

    let a = ArtifactRef::new("github.com/hylla-io/nul-name-round-trip", "main").expect("artifact");
    let scope = Scope::Artifact(a.clone());
    let snapshot = Snapshot::committed(3).expect("committed snapshot").value();
    let node = node_named(&a, segment, "code.CallExpression", name, snapshot, true);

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

    let mut submitted = node.clone();
    submitted.enrichment = Some(enrichment("a summary spanning \u{0} a nul"));

    storage
        .apply_cas(
            ChangeSet {
                position: hylla_test_support::fixtures::fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![submitted],
                edges: Vec::new(),
            },
            CasExpectation {
                node_id: node.core.id.clone(),
                expected_version_start: node.version.version_start,
                intent: CasIntent::EnrichmentSubmit {
                    expected_content_fingerprint: node.core.content_fingerprint(),
                    expected_prior_enrichment: None,
                    children: BTreeMap::new(),
                },
            },
        )
        .await
        .expect("the CAS gate must refingerprint the name that was written");

    assert_eq!(
        raw_column(&path, &node.core.id, "name").await,
        name.as_bytes(),
        "the graft must not rewrite a truncated name over the stored one"
    );

    // JSON columns stay on the text accessor, so prove the escaping that makes
    // that safe: serde emits ` `, never the raw byte.
    let stored_enrichment = raw_column(&path, &node.core.id, "enrichment_json").await;
    assert!(
        !stored_enrichment.contains(&0),
        "enrichment_json must hold no raw NUL byte — the text accessor reads it"
    );
    let read = storage
        .get_node(&scope, &node.core.id)
        .await
        .expect("get_node");
    assert_eq!(
        read.enrichment.expect("enrichment").summary,
        "a summary spanning \u{0} a nul",
        "a NUL inside a serde-escaped summary must still round-trip"
    );
}

#[tokio::test]
async fn a_cas_graft_preserves_a_name_carrying_a_nul() {
    assert_cas_graft_preserves_name("graft-with-nul.sqlite3", "graft_nul", TIER2_NAME).await;
}

/// POSITIVE CONTROL for the graft path.
#[tokio::test]
async fn a_cas_graft_preserves_a_plain_name() {
    assert_cas_graft_preserves_name("graft-plain.sqlite3", "graft_plain", "doThing(\"ab\")").await;
}

/// ACCEPTANCE 3: a LOCATOR-LESS node CAS-es on `content_fingerprint`, which
/// covers `name` — a short read there is a spurious `ContentHash` conflict on a
/// node nobody touched.
async fn assert_working_advance_plans(db_name: &str, segment: &str, name: &str) {
    let dir = tempfile::tempdir().expect("tempdir");
    let storage = open_storage(dir.path(), db_name).await;

    let a = ArtifactRef::new("github.com/hylla-io/nul-name-round-trip", "main").expect("artifact");
    let scope = Scope::Artifact(a.clone());
    let snapshot = Snapshot::committed(4).expect("committed snapshot").value();
    let node = node_named(&a, segment, "code.CallExpression", name, snapshot, false);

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

    let mut edited = node.clone();
    edited.core.content = Some(String::from("return doThing(\"a\u{0}c\");"));

    if let Err(e) = storage
        .advance_working(WorkingAdvance {
            node: edited,
            expected_snapshot: Snapshot::new(snapshot),
            expected_region_hash: node.core.content_fingerprint(),
        })
        .await
    {
        panic!(
            "advance_working must plan against the written name for {segment} — \
             a ContentHash conflict here is the truncating read, not a real edit: {e}"
        );
    }
}

#[tokio::test]
async fn working_advance_plans_against_a_name_carrying_a_nul() {
    assert_working_advance_plans("advance-with-nul.sqlite3", "advance_nul", TIER2_NAME).await;
}

/// POSITIVE CONTROL for the working-band path.
#[tokio::test]
async fn working_advance_plans_against_a_plain_name() {
    assert_working_advance_plans("advance-plain.sqlite3", "advance_plain", "doThing(\"ab\")").await;
}

/// ACCEPTANCE 4's oracle at the storage boundary: the exact byte sequence the
/// end-to-end reproducer's tier-2 name must carry.
#[tokio::test]
async fn the_reproducer_name_is_stored_and_read_back_byte_for_byte() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_name = "reproducer.sqlite3";
    let path = dir.path().join(db_name);
    let storage = open_storage(dir.path(), db_name).await;

    let a = ArtifactRef::new("github.com/hylla-io/nul-name-round-trip", "main").expect("artifact");
    let scope = Scope::Artifact(a.clone());
    let snapshot = Snapshot::committed(5).expect("committed snapshot").value();
    let node = node_named(
        &a,
        "suggestionKey_tier2",
        "code.CallExpression",
        TIER2_NAME,
        snapshot,
        true,
    );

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

    assert_eq!(
        hex(&raw_column(&path, &node.core.id, "name").await),
        TIER2_NAME_HEX,
        "the stored name column must hold the reproducer's bytes"
    );
    let hydrated = storage
        .get_node(&scope, &node.core.id)
        .await
        .expect("get_node");
    assert_eq!(
        hex(hydrated.core.name.as_bytes()),
        TIER2_NAME_HEX,
        "the hydrated name must hold the reproducer's bytes"
    );
}
