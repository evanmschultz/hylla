//! Fast (no-Docker, in-process SQLite) integration tier for the E6 concept
//! EXTRACT-phase gate + marker (`extract_ready` / `mark_extract_done`), over a
//! REAL `SqliteStorage` (SPEC §4.11.1 phase 1; no behavioral mocks).
//!
//! Locks: the summary-frontier gate (positive/negative), marker idempotence +
//! ready flip, the corpus marker never polluting the artifact enrichment
//! frontier, and crash-recovery re-emit (mark done → reopen a file-backed db →
//! only UNMARKED artifacts stay ready).

use hylla_concept::handlers::{
    EXTRACT_DONE_KIND, extract_done_marker_id, extract_ready, mark_extract_done,
};
use hylla_enrich::DeclaredEligibilityPolicy;
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Enrichment, EnrichmentStatus, Node,
    NodeCore, NodeIdBuilder, Scope, Snapshot, SnapshotPredicate, SnapshotWindow,
};
use hylla_model::{UnitClass, UnitRules};
use hylla_storage_sqlite::SqliteStorage;
use pretty_assertions::assert_eq;

mod engine_guard;
mod positions;

/// A declaration for these fixtures: every node routes to `fixture`, whose
/// one kind is a unit.
fn policy() -> DeclaredEligibilityPolicy {
    let rules =
        UnitRules::new("fixture", [("function".to_string(), UnitClass::Unit)]).expect("one kind");
    DeclaredEligibilityPolicy::new([rules], |_| Some("fixture")).expect("one language")
}

async fn store() -> SqliteStorage {
    let s = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
        .await
        .expect("open");
    s.ensure_schema().await.expect("ensure_schema");
    s
}

fn artifact(id: &str) -> ArtifactRef {
    ArtifactRef::new(id, "main").unwrap()
}

/// The committed band every fixture lands at — bounded reads skip working rows,
/// so a raw `Snapshot::new(1)` (working-looking) would be invisible.
fn pin() -> SnapshotPredicate {
    SnapshotPredicate::at(Snapshot::committed(1).unwrap())
}

fn node(artifact: &ArtifactRef, segment: &str, kind: &str, enriched: bool) -> Node {
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(artifact).segment(segment).build(),
            scope: Scope::Artifact(artifact.clone()),
            kind: kind.into(),
            name: segment.into(),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        axes: hylla_model::AxisWindows::open(positions::initial()).unwrap(),
        version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
        enrichment: enriched.then(|| Enrichment {
            algo_provenance: "summarize@0.1.0".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: EnrichmentStatus::Enriched,
            summary: "a grounded summary".to_string(),
        }),
    }
}

fn contains_edge(artifact: &ArtifactRef, from: &str, to: &str) -> Edge {
    Edge {
        from: NodeIdBuilder::new(artifact).segment(from).build(),
        to: NodeIdBuilder::new(artifact).segment(to).build(),
        edge_family: EdgeFamily::Contains,
        relation_kind: None,
        scope: Scope::Artifact(artifact.clone()),
        algo_provenance: "structural-ingest@v1".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        axes: hylla_model::AxisWindows::open(positions::initial()).unwrap(),
        version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
    }
}

async fn seed(store: &SqliteStorage, artifact: &ArtifactRef, nodes: Vec<Node>, edges: Vec<Edge>) {
    store
        .apply(ChangeSet {
            position: positions::initial(),
            scope: Scope::Artifact(artifact.clone()),
            evict_file_paths: Vec::new(),
            nodes,
            edges,
        })
        .await
        .expect("apply fixture");
}

/// Negative gate: an artifact with an unsummarized node is NOT ready — the
/// summary frontier is non-empty, so the extract phase must not fire.
#[tokio::test]
async fn not_ready_while_summary_frontier_is_nonempty() {
    let store = store().await;
    let a = artifact("github.com/me/pending");
    let parent = node(&a, "parent", "file.Source", false);
    let child = node(&a, "child", "code.Function", false);
    seed(
        &store,
        &a,
        vec![parent, child],
        vec![contains_edge(&a, "parent", "child")],
    )
    .await;

    let status = extract_ready(&store, &policy(), &a, pin())
        .await
        .expect("extract_ready");
    assert!(
        !status.ready,
        "an unsummarized artifact is not extract-ready"
    );
    assert!(status.summary_frontier_remaining > 0);
    assert!(!status.already_marked);
}

/// Positive gate: once every eligible node is summarized (and no marker yet),
/// the artifact reports ready — the empty-frontier predicate is the SAME one
/// `hylla-enrich` gates enrichment on.
#[tokio::test]
async fn ready_once_every_eligible_node_is_summarized() {
    let store = store().await;
    let a = artifact("github.com/me/done");
    seed(
        &store,
        &a,
        vec![
            node(&a, "parent", "file.Source", true),
            node(&a, "child", "code.Function", true),
        ],
        vec![contains_edge(&a, "parent", "child")],
    )
    .await;

    let status = extract_ready(&store, &policy(), &a, pin())
        .await
        .expect("extract_ready");
    assert_eq!(status.summary_frontier_remaining, 0);
    assert!(!status.already_marked);
    assert!(
        status.ready,
        "a fully-summarized, unmarked artifact is ready"
    );
}

/// Marker semantics: marking flips `ready` false, is idempotent, writes exactly
/// ONE corpus marker node, and — the corpus-scope choice — never re-populates
/// the artifact's enrichment frontier (`summary_frontier_remaining` stays 0).
#[tokio::test]
async fn mark_done_is_idempotent_flips_ready_and_never_pollutes_the_frontier() {
    let store = store().await;
    let a = artifact("github.com/me/marked");
    seed(
        &store,
        &a,
        vec![node(&a, "f", "code.Function", true)],
        Vec::new(),
    )
    .await;

    assert!(
        extract_ready(&store, &policy(), &a, pin())
            .await
            .unwrap()
            .ready
    );

    let first = mark_extract_done(&store, &a, positions::initial())
        .await
        .expect("mark");
    assert!(first.newly_marked, "first mark mints the marker");
    assert_eq!(first.marker_id, extract_done_marker_id(&a));

    let after = extract_ready(&store, &policy(), &a, pin())
        .await
        .expect("extract_ready");
    assert!(after.already_marked);
    assert!(!after.ready, "a marked artifact is no longer extract-ready");
    assert_eq!(
        after.summary_frontier_remaining, 0,
        "the corpus marker must not surface in the artifact enrichment frontier"
    );

    let second = mark_extract_done(&store, &a, positions::initial())
        .await
        .expect("re-mark");
    assert!(
        !second.newly_marked,
        "a re-mark is an idempotent in-place upsert"
    );

    // Exactly ONE physical marker node at corpus scope.
    let markers: Vec<_> =
        futures::StreamExt::collect::<Vec<_>>(store.nodes(hylla_model::NodeQuery {
            scope: Some(Scope::Corpus),
            kinds: vec![EXTRACT_DONE_KIND.into()],
            ..Default::default()
        }))
        .await;
    assert_eq!(markers.len(), 1, "exactly one extract-done marker node");
    // BC1: committed-band `version_start`, never working-looking residue.
    let vstart = markers[0].as_ref().unwrap().version.version_start;
    assert_eq!(vstart.seq(), 0);
    assert!(!vstart.is_working());
}

/// C4 (SOL MINOR): a wrong-kind node squatting the deterministic marker id must
/// NOT be read as "extraction done" — that would silently suppress the artifact's
/// extraction forever. Both the readiness gate and a re-mark fail LOUD with
/// `CorruptMarker`, never a silent skip.
#[tokio::test]
async fn wrong_kind_node_squatting_the_marker_id_fails_loud_never_silent_done() {
    use hylla_concept::handlers::ExtractReadyError;

    let store = store().await;
    let a = artifact("github.com/me/corrupt-marker");
    let marker_id = extract_done_marker_id(&a);

    // A concept.Concept node (NOT concept.ExtractDone) occupying the marker id.
    store
        .apply(ChangeSet {
            position: positions::initial(),
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: vec![Node {
                core: NodeCore {
                    id: marker_id.clone(),
                    scope: Scope::Corpus,
                    kind: "concept.Concept".into(),
                    name: "squatter".into(),
                    locator: None,
                    content: Some("a real concept, not a marker".to_string()),
                    veracity: None,
                    embedding_rejected: false,
                    external_calls: Vec::new(),
                    split_label: None,
                    structural_only: false,
                },
                axes: hylla_model::AxisWindows::open(positions::initial()).unwrap(),
                version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
                enrichment: None,
            }],
            edges: Vec::new(),
        })
        .await
        .expect("seed squatter node at the marker id");

    let ready_err = extract_ready(&store, &policy(), &a, pin())
        .await
        .expect_err("a corrupt marker must fail the readiness gate loud");
    assert!(
        matches!(
            &ready_err,
            ExtractReadyError::CorruptMarker { found, expected, .. }
                if found == "concept.Concept" && *expected == EXTRACT_DONE_KIND
        ),
        "got {ready_err:?}"
    );

    let mark_err = mark_extract_done(&store, &a, positions::initial())
        .await
        .expect_err("re-marking over a corrupt marker must fail loud, never overwrite");
    assert!(
        matches!(mark_err, ExtractReadyError::CorruptMarker { .. }),
        "got {mark_err:?}"
    );
}

/// Crash-recovery: mark ONE of two ready artifacts done, reopen a file-backed
/// db, and the feed re-emits ONLY the still-unmarked artifact — presence of the
/// durable marker node, not any in-memory flag, is the "extraction done" record.
#[tokio::test]
async fn reopen_reemits_only_unmarked_artifacts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("corpus.sqlite3");
    let marked = artifact("github.com/me/one");
    let unmarked = artifact("github.com/me/two");

    {
        let store = SqliteStorage::open_local(&db_path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("open");
        store.ensure_schema().await.expect("schema");
        seed(
            &store,
            &marked,
            vec![node(&marked, "f", "code.Function", true)],
            Vec::new(),
        )
        .await;
        seed(
            &store,
            &unmarked,
            vec![node(&unmarked, "g", "code.Function", true)],
            Vec::new(),
        )
        .await;
        mark_extract_done(&store, &marked, positions::initial())
            .await
            .expect("mark one");
    } // drop closes the handle

    let store = SqliteStorage::open_local(&db_path, hylla_model::GraphRole::Corpus, None)
        .await
        .expect("reopen");
    assert!(
        !extract_ready(&store, &policy(), &marked, pin())
            .await
            .unwrap()
            .ready,
        "the marked artifact stays done across a reopen"
    );
    assert!(
        extract_ready(&store, &policy(), &unmarked, pin())
            .await
            .unwrap()
            .ready,
        "the unmarked artifact is re-emitted after a reopen"
    );
}
