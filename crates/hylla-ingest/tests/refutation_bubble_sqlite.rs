//! Refutation bubble against real embedded SQLite.
//!
//! The load-bearing test here is the NEGATIVE one: a node that merely sits
//! beside the refuted node — a sibling under its container, the far end of an
//! outgoing edge, or across an undeclared verb — must come back CLEAN. A
//! propagation that over-reaches destroys the flag's meaning, so its bound is
//! asserted rather than assumed.
//!
//! Discharges SPEC INV-217's GATE-OWED `refutation_marks_transitive_dependants`
//! and `non_dependant_neighbour_is_never_marked`.

use hylla_ingest::refutation::{
    RefutationPolicy, SEED_CREDIBILITY_FACTOR, mark_refuted, review_due_nodes,
};
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Enrichment, EnrichmentStatus, Node,
    NodeCore, NodeId, NodeIdBuilder, NodeQuery, Scope, Snapshot, SnapshotPredicate, SnapshotWindow,
};
use hylla_storage::Storage;
use hylla_storage_sqlite::SqliteStorage;
use pretty_assertions::assert_eq;
use smol_str::SmolStr;

fn artifact() -> ArtifactRef {
    ArtifactRef::new("github.com/me/lib", "main").expect("artifact ref")
}

fn scope() -> Scope {
    Scope::Artifact(artifact())
}

fn id(segment: &str) -> NodeId {
    NodeIdBuilder::new(&artifact()).segment(segment).build()
}

fn policy() -> RefutationPolicy {
    RefutationPolicy {
        credibility_factor: SEED_CREDIBILITY_FACTOR,
        dependency_verbs: vec![SmolStr::from("calls"), SmolStr::from("imports")],
        include_containment_ancestors: false,
        max_depth: None,
    }
}

/// An enriched node at `committed(1)` with no veracity asserted.
fn node(segment: &str) -> Node {
    Node {
        core: NodeCore {
            id: id(segment),
            scope: scope(),
            kind: SmolStr::from("code.Function"),
            name: SmolStr::from(segment),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        axes: hylla_model::AxisWindows::open(hylla_ingest::testing::first_gitless_position())
            .expect("fixture axes"),
        version: SnapshotWindow::open(Snapshot::committed(1).expect("committed(1)")),
        enrichment: Some(Enrichment {
            algo_provenance: SmolStr::from("summarize@0.1.0"),
            algo_version: SmolStr::from("v1"),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: EnrichmentStatus::Enriched,
            summary: format!("summary of {segment}"),
        }),
    }
}

fn dep_edge(from: &str, to: &str, verb: &str) -> Edge {
    Edge {
        from: id(from),
        to: id(to),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some(SmolStr::from(verb)),
        scope: scope(),
        algo_provenance: SmolStr::from("tree-sitter@0.1.0"),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        axes: hylla_model::AxisWindows::open(hylla_ingest::testing::first_gitless_position())
            .expect("fixture axes"),
        version: SnapshotWindow::open(Snapshot::committed(1).expect("committed(1)")),
        span: None,
    }
}

fn contains_edge(from: &str, to: &str) -> Edge {
    Edge {
        from: id(from),
        to: id(to),
        edge_family: EdgeFamily::Contains,
        relation_kind: None,
        scope: scope(),
        algo_provenance: SmolStr::from("tree-sitter@0.1.0"),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        axes: hylla_model::AxisWindows::open(hylla_ingest::testing::first_gitless_position())
            .expect("fixture axes"),
        version: SnapshotWindow::open(Snapshot::committed(1).expect("committed(1)")),
        span: None,
    }
}

/// The fixture graph. `refuted` is the subject.
///
/// - `dependant` ──calls──▶ `refuted`            → flagged
/// - `far_dependant` ──imports──▶ `dependant`    → flagged (TRANSITIVE)
/// - `container` ──contains──▶ `refuted`         → ancestor, only when declared
/// - `container` ──contains──▶ `sibling`         → CLEAN (proximity, not dependency)
/// - `refuted` ──calls──▶ `dependency`           → CLEAN (wrong direction)
/// - `citer` ──cites──▶ `refuted`                → CLEAN (undeclared verb)
/// - `stranger`                                  → CLEAN (unconnected)
async fn seed() -> SqliteStorage {
    let store = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
        .await
        .expect("open");
    store.ensure_schema().await.expect("ensure_schema");

    let nodes = [
        "refuted",
        "dependant",
        "far_dependant",
        "container",
        "sibling",
        "dependency",
        "citer",
        "stranger",
    ]
    .into_iter()
    .map(node)
    .collect::<Vec<_>>();

    let edges = vec![
        dep_edge("dependant", "refuted", "calls"),
        dep_edge("far_dependant", "dependant", "imports"),
        contains_edge("container", "refuted"),
        contains_edge("container", "sibling"),
        dep_edge("refuted", "dependency", "calls"),
        dep_edge("citer", "refuted", "cites"),
    ];

    let candidate = Snapshot::committed(1).expect("first publication");
    let request_digest = hylla_storage::IngestDigest::new("a".repeat(64)).expect("digest");
    store
        .apply_ingest_candidate(hylla_storage::IngestCandidateApply {
            position_request: hylla_ingest::testing::gitless_position_request(),
            artifact: artifact(),
            expected_base: None,
            expected_mutation_epoch: store
                .artifact_mutation_epoch(&artifact())
                .await
                .expect("epoch"),
            candidate,
            publication_mapping: None,
            request_digest: request_digest.clone(),
            write_digest: hylla_storage::IngestDigest::new("b".repeat(64)).expect("digest"),
            changes: ChangeSet {
                position: hylla_ingest::testing::first_gitless_position(),
                scope: scope(),
                evict_file_paths: Vec::new(),
                nodes,
                edges,
            },
            retained_summary_invalidations: Vec::new(),
            embeddings: Vec::new(),
            payload_version: hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION,
            receipt_seed: vec![1],
        })
        .await
        .expect("seed apply");
    store
        .finalize_ingest_candidate(hylla_storage::IngestFinalize {
            artifact: artifact(),
            candidate,
            publication_mapping: None,
            request_digest,
            payload_version: hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION,
            result_receipt: vec![1],
            split_label: None,
            structural_only: false,
        })
        .await
        .expect("seed publish");
    store
}

async fn flagged(store: &SqliteStorage, segment: &str) -> bool {
    Storage::get_node(store, &scope(), &id(segment))
        .await
        .expect("get_node")
        .enrichment
        .expect("seeded enrichment")
        .review_due
}

async fn veracity(store: &SqliteStorage, segment: &str) -> Option<f32> {
    Storage::get_node(store, &scope(), &id(segment))
        .await
        .expect("get_node")
        .core
        .veracity
}

#[tokio::test]
async fn refutation_marks_transitive_dependants() {
    let store = seed().await;
    let report = mark_refuted(&store, &scope(), &id("refuted"), &policy())
        .await
        .expect("mark");

    assert!(report.origin_flagged, "the refuted node owes a re-review");
    assert_eq!(report.dependants_reached, 2, "one hop plus one transitive");
    assert_eq!(report.review_flags_raised, 2);
    assert_eq!(report.credibility_lowered, 2);

    assert!(flagged(&store, "refuted").await);
    assert!(flagged(&store, "dependant").await);
    assert!(
        flagged(&store, "far_dependant").await,
        "propagation is TRANSITIVE — stopping at one hop under-reaches"
    );
}

#[tokio::test]
async fn non_dependant_neighbour_is_never_marked() {
    let store = seed().await;
    mark_refuted(&store, &scope(), &id("refuted"), &policy())
        .await
        .expect("mark");

    for clean in ["container", "sibling", "dependency", "citer", "stranger"] {
        assert!(
            !flagged(&store, clean).await,
            "{clean} does not DEPEND on the refuted node and must stay clean"
        );
        assert_eq!(
            veracity(&store, clean).await,
            None,
            "{clean} must keep its unasserted credibility"
        );
    }
}

#[tokio::test]
async fn a_flagged_dependant_takes_the_declared_credibility_ceiling() {
    let store = seed().await;
    mark_refuted(&store, &scope(), &id("refuted"), &policy())
        .await
        .expect("mark");

    assert_eq!(veracity(&store, "dependant").await, Some(0.5));
    assert_eq!(veracity(&store, "far_dependant").await, Some(0.5));
    assert_eq!(
        veracity(&store, "refuted").await,
        None,
        "the refuted node's own veracity belongs to the retraction sync, not the bubble"
    );
}

#[tokio::test]
async fn re_running_the_bubble_neither_compounds_nor_churns() {
    let store = seed().await;
    mark_refuted(&store, &scope(), &id("refuted"), &policy())
        .await
        .expect("first mark");
    let second = mark_refuted(&store, &scope(), &id("refuted"), &policy())
        .await
        .expect("second mark");

    assert_eq!(second.dependants_reached, 2, "reach is stable");
    assert_eq!(second.review_flags_raised, 0, "already flagged");
    assert_eq!(second.credibility_lowered, 0, "the clamp is idempotent");
    assert_eq!(
        veracity(&store, "dependant").await,
        Some(0.5),
        "a multiply would have compounded to 0.25"
    );
}

#[tokio::test]
async fn a_lower_credibility_is_never_raised_by_the_clamp() {
    let store = seed().await;
    let mut retracted = Storage::get_node(&store, &scope(), &id("dependant"))
        .await
        .expect("get_node");
    retracted.core.veracity = Some(0.0);
    retracted.version = SnapshotWindow::open(Snapshot::committed(2).expect("committed(2)"));
    Storage::apply(
        &store,
        ChangeSet {
            position: hylla_ingest::testing::first_gitless_position(),
            scope: scope(),
            evict_file_paths: Vec::new(),
            nodes: vec![retracted],
            edges: Vec::new(),
        },
    )
    .await
    .expect("pre-retract the dependant");

    mark_refuted(&store, &scope(), &id("refuted"), &policy())
        .await
        .expect("mark");

    assert_eq!(
        veracity(&store, "dependant").await,
        Some(0.0),
        "the clamp only lowers — a retracted node is not rehabilitated by a bubble"
    );
}

#[tokio::test]
async fn a_flagged_node_keeps_an_open_window_and_still_appears() {
    use futures::TryStreamExt;

    let store = seed().await;
    mark_refuted(&store, &scope(), &id("refuted"), &policy())
        .await
        .expect("mark");

    let head: Vec<NodeId> = Storage::nodes(
        &store,
        NodeQuery {
            scope: Some(scope()),
            ..Default::default()
        },
    )
    .map_ok(|n| n.core.id)
    .try_collect()
    .await
    .expect("head read");

    assert!(
        head.contains(&id("dependant")),
        "REFUTED is a rank axis, not a temporal one — a flagged node still APPEARS"
    );
    assert_eq!(head.len(), 8, "the bubble hides nothing");
}

#[tokio::test]
async fn a_declared_containment_frontier_marks_ancestors_and_still_spares_siblings() {
    let store = seed().await;
    let with_ancestors = RefutationPolicy {
        include_containment_ancestors: true,
        ..policy()
    };
    mark_refuted(&store, &scope(), &id("refuted"), &with_ancestors)
        .await
        .expect("mark");

    assert!(
        flagged(&store, "container").await,
        "a parent's summary accumulates from the refuted child (INV-217)"
    );
    assert!(
        !flagged(&store, "sibling").await,
        "a SIBLING is topological proximity, never dependency — the bound that matters"
    );
}

#[tokio::test]
async fn the_pre_mark_state_is_still_readable_as_of_the_old_band() {
    use futures::TryStreamExt;

    let store = seed().await;
    mark_refuted(&store, &scope(), &id("refuted"), &policy())
        .await
        .expect("mark");

    let before: Vec<Node> = Storage::nodes(
        &store,
        NodeQuery {
            scope: Some(scope()),
            snapshot: Some(SnapshotPredicate::at(
                Snapshot::committed(1).expect("committed(1)"),
            )),
            ..Default::default()
        },
    )
    .try_collect()
    .await
    .expect("as_of read");

    let dependant = before
        .iter()
        .find(|n| n.core.id == id("dependant"))
        .expect("dependant at the pre-mark band");
    assert!(
        !dependant
            .enrichment
            .as_ref()
            .expect("enrichment")
            .review_due,
        "a pre-mark as_of read must still see the unflagged node"
    );
    assert_eq!(dependant.core.veracity, None);
}

#[tokio::test]
async fn a_depth_ceiling_reports_what_it_could_not_reach() {
    let store = seed().await;
    let bounded = RefutationPolicy {
        max_depth: Some(1),
        ..policy()
    };
    let report = mark_refuted(&store, &scope(), &id("refuted"), &bounded)
        .await
        .expect("mark");

    assert_eq!(report.dependants_reached, 1);
    assert!(flagged(&store, "dependant").await);
    assert!(!flagged(&store, "far_dependant").await);
    assert_eq!(
        report.depth_truncated,
        vec![id("far_dependant").to_string()],
        "an under-reach is REPORTED, never silent"
    );
}

#[tokio::test]
async fn an_undeclared_verb_can_be_declared_and_then_it_travels() {
    let store = seed().await;
    let citing = RefutationPolicy {
        dependency_verbs: vec![SmolStr::from("cites")],
        ..policy()
    };
    mark_refuted(&store, &scope(), &id("refuted"), &citing)
        .await
        .expect("mark");

    assert!(
        flagged(&store, "citer").await,
        "the verb set is the caller's DECLARATION, not a compiled list"
    );
    assert!(
        !flagged(&store, "dependant").await,
        "a verb the caller did not declare does not travel"
    );
}

#[tokio::test]
async fn the_review_due_read_returns_exactly_the_flagged_nodes() {
    let store = seed().await;
    mark_refuted(&store, &scope(), &id("refuted"), &policy())
        .await
        .expect("mark");

    let mut due = review_due_nodes(&store, &scope())
        .await
        .expect("review_due read")
        .into_iter()
        .map(|n| n.to_string())
        .collect::<Vec<_>>();
    due.sort();

    let mut want = vec![
        id("refuted").to_string(),
        id("dependant").to_string(),
        id("far_dependant").to_string(),
    ];
    want.sort();
    assert_eq!(due, want);
}

#[tokio::test]
async fn a_dependant_with_no_summary_is_reported_not_silently_skipped() {
    let store = seed().await;
    let mut bare = Storage::get_node(&store, &scope(), &id("dependant"))
        .await
        .expect("get_node");
    bare.enrichment = None;
    bare.version = SnapshotWindow::open(Snapshot::committed(2).expect("committed(2)"));
    Storage::apply(
        &store,
        ChangeSet {
            position: hylla_ingest::testing::first_gitless_position(),
            scope: scope(),
            evict_file_paths: Vec::new(),
            nodes: vec![bare],
            edges: Vec::new(),
        },
    )
    .await
    .expect("strip the summary");

    let report = mark_refuted(&store, &scope(), &id("refuted"), &policy())
        .await
        .expect("mark");

    assert_eq!(
        report.dependants_without_enrichment,
        vec![id("dependant").to_string()]
    );
    assert_eq!(
        report.review_flags_raised, 1,
        "only far_dependant had a summary"
    );
    assert_eq!(
        veracity(&store, "dependant").await,
        Some(0.5),
        "the credibility clamp still applies to an unsummarized dependant"
    );
    assert!(
        flagged(&store, "far_dependant").await,
        "the bubble travels THROUGH an unsummarized dependant"
    );
}

#[tokio::test]
async fn a_cycle_terminates_and_flags_each_member_once() {
    let store = seed().await;
    Storage::apply(
        &store,
        ChangeSet {
            position: hylla_ingest::testing::first_gitless_position(),
            scope: scope(),
            evict_file_paths: Vec::new(),
            nodes: Vec::new(),
            edges: vec![dep_edge("dependant", "far_dependant", "calls")],
        },
    )
    .await
    .expect("close the cycle");

    let report = mark_refuted(&store, &scope(), &id("refuted"), &policy())
        .await
        .expect("mark");
    assert_eq!(report.dependants_reached, 2);
    assert_eq!(report.review_flags_raised, 2);
}
