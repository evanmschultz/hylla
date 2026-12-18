//! `storage_contract_suite` — the ONE executable proof the `Storage`
//! adapter (`hylla-storage-sqlite`) must pass.
//!
//! Written once here rather than inline in the adapter crate so the port
//! abstraction (the `Storage` trait) is provable by construction: any
//! backend that passes this exact function is interchangeable from a caller's
//! point of view (the suite is the port's behavioral spec, ready for a second
//! adapter if one is ever added). Each check below asks for a FRESH store
//! (via `mk_fresh_store`) so a failure in one check can never contaminate
//! another's fixture data.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::future::Future;
use std::num::NonZeroU32;

use futures::StreamExt;
use hylla_model::{
    ArtifactRef, ChangeSet, ChangeSetError, ConfidenceTier, Cursor, Edge, EdgeError, EdgeFamily,
    EdgeQuery, Enrichment, EnrichmentStatus, HashHex, ModelError, Node, NodeCore, NodeError,
    NodeId, NodeIdBuilder, NodeQuery, ReleaseStamp, Scope, SearchQuery, Snapshot,
    SnapshotPredicate, SnapshotWindow, corpus_concept_namespace,
};
use hylla_storage::error::{WindowBound, WorkingEdgeConflict};
use hylla_storage::traits::{
    ConceptMutationAnchor, EnrichmentChildAnchor, WorkingEdgeClose, WorkingEdgeOpen,
    edge_content_fingerprint,
};
use hylla_storage::{
    CasDriftCause, CasExpectation, CasIntent, ClobberRemedy, EmbeddingFacet, EmbeddingOutcome,
    EmbeddingWrite, PromoteWorking, REMEDY_MARKER, SnapshotVersion, Storage, StorageError,
    VeracityAnchor, WorkingAdvance, WorkingAdvanceConflict, WorkingClose, WorkingSetOp,
};

use crate::fixtures::{
    make_changeset, make_invalid_node, make_located_node, make_many_nodes, make_node, test_artifact,
};

/// A stable xxHash64-shaped `region_hash` the working-advance check anchors on.
const REGION_HEX: &str = "ef46db3751d8e999";

/// Runs the full storage contract suite against a backend built fresh (and
/// empty) by `mk_fresh_store` for each assertion group.
///
/// `mk_fresh_store` is a factory (not a single instance) because the suite
/// needs several independent, empty stores — an adapter under test typically
/// supplies something like `|| async { SqliteStorage::in_memory().await }`.
pub async fn storage_contract_suite<S, F, Fut>(mk_fresh_store: F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    apply_atomicity(&mk_fresh_store).await;
    apply_rejects_invalid_window_node_through_the_port(&mk_fresh_store).await;
    apply_rejects_invalid_window_edge_through_the_port(&mk_fresh_store).await;
    apply_rejects_af8_id_scope_mismatch_through_the_port(&mk_fresh_store).await;
    apply_rejects_empty_scope_ref_through_the_port(&mk_fresh_store).await;
    apply_rejects_working_band_through_the_port(&mk_fresh_store).await;
    apply_rejects_working_band_version_end_through_the_port(&mk_fresh_store).await;
    apply_rejects_working_band_edge_version_end_through_the_port(&mk_fresh_store).await;
    apply_rejects_empty_scope_ref_edge_through_the_port(&mk_fresh_store).await;
    apply_scope_precedes_working_band_through_the_port(&mk_fresh_store).await;
    scope_mismatch_rejected_through_the_port(&mk_fresh_store).await;
    record_snapshot_version_rejects_empty_scope_ref_through_the_port(&mk_fresh_store).await;
    upsert_artifact_rejects_empty_scope_ref_through_the_port(&mk_fresh_store).await;
    delete_artifact_rejects_empty_scope_ref_through_the_port(&mk_fresh_store).await;
    advance_artifact_latest_version_rejects_empty_scope_ref_through_the_port(&mk_fresh_store).await;
    reconcile_working_band_rejects_empty_scope_ref_through_the_port(&mk_fresh_store).await;
    get_node_stream_page_parity(&mk_fresh_store).await;
    no_silent_cap_cursor_drain(&mk_fresh_store).await;
    forward_only_version_reject(&mk_fresh_store).await;
    at_predicate_returns_closed_history_row(&mk_fresh_store).await;
    working_band_hidden_from_ranges_visible_to_exact_at(&mk_fresh_store).await;
    node_ids_match_the_row_read_at_head_committed_and_working(&mk_fresh_store).await;
    an_id_prefix_read_returns_only_the_open_rows_under_it(&mk_fresh_store).await;
    snapshot_version_mapping_roundtrip_and_conflict(&mk_fresh_store).await;
    node_veracity_round_trips_through_the_port(&mk_fresh_store).await;
    concept_mutation_global_membership_blocks_retirement_through_the_port(&mk_fresh_store).await;
    concept_mutation_alias_inventory_drift_rejects_through_the_port(&mk_fresh_store).await;
    concept_mutation_unpaired_retarget_rejects_through_the_port(&mk_fresh_store).await;
    concept_mutation_same_start_canonical_replacement_rejects_through_the_port(&mk_fresh_store)
        .await;
    concept_mutation_paired_retarget_succeeds_through_the_port(&mk_fresh_store).await;
    concept_mutation_same_batch_alias_cycle_rejects_through_the_port(&mk_fresh_store).await;
    concept_mutation_retarget_to_retiring_concept_rejects_through_the_port(&mk_fresh_store).await;
    concept_mutation_smuggling_rejects_through_the_port(&mk_fresh_store).await;
    veracity_write_cas_through_the_port(&mk_fresh_store).await;
    multi_paper_veracity_batch_through_the_port(&mk_fresh_store).await;
    veracity_write_rejects_working_band_through_the_port(&mk_fresh_store).await;
    veracity_write_rejects_working_band_edge_through_the_port(&mk_fresh_store).await;
    veracity_write_rejects_batch_missing_gated_node_through_the_port(&mk_fresh_store).await;
    veracity_write_rejects_empty_anchors_through_the_port(&mk_fresh_store).await;
    veracity_write_rejects_anchors_missing_gated_node_through_the_port(&mk_fresh_store).await;
    veracity_write_content_drift_rejects_through_the_port(&mk_fresh_store).await;
    veracity_write_rejects_duplicate_identity_batch_through_the_port(&mk_fresh_store).await;
    veracity_write_rejects_duplicate_edge_identity_batch_through_the_port(&mk_fresh_store).await;
    veracity_write_rejects_evict_file_paths_through_the_port(&mk_fresh_store).await;
    veracity_write_scope_precedes_cas_reject_through_the_port(&mk_fresh_store).await;
    veracity_write_backend_scope_precedes_cas_reject_through_the_port(&mk_fresh_store).await;
    edge_forward_only_reject_through_the_port(&mk_fresh_store).await;
    mixed_batch_reject_leaves_state_intact_through_the_port(&mk_fresh_store).await;
    closed_row_reopen_keeps_single_row_through_the_port(&mk_fresh_store).await;
    working_advance_single_and_set_through_trait_object(&mk_fresh_store).await;
    working_edge_open_close_through_the_port(&mk_fresh_store).await;
    eviction_closes_nodes_and_incident_edges_through_the_port(&mk_fresh_store).await;
    eviction_is_scope_filtered_through_the_port(&mk_fresh_store).await;
    eviction_preclosed_readd_still_closes_incident_edge_through_the_port(&mk_fresh_store).await;
    eviction_reingest_no_overlapping_window_through_the_port(&mk_fresh_store).await;
    eviction_reingest_readded_edge_no_overlapping_window_through_the_port(&mk_fresh_store).await;
    eviction_reingest_readded_node_drops_outbound_edge_closes_it_through_the_port(&mk_fresh_store)
        .await;
    eviction_reingest_locatorless_file_node_drops_imports_edge_closes_it_through_the_port(
        &mk_fresh_store,
    )
    .await;
    eviction_reingest_readded_node_keeps_cross_surface_outbound_edge_through_the_port(
        &mk_fresh_store,
    )
    .await;
    eviction_reingest_readded_node_drops_language_server_edges_closes_them_through_the_port(
        &mk_fresh_store,
    )
    .await;
    eviction_reingest_deps_package_drops_depends_on_edge_closes_it_through_the_port(
        &mk_fresh_store,
    )
    .await;
    a_closed_edge_of_a_node_left_out_closes_only_that_edge_through_the_port(&mk_fresh_store).await;
    samestart_preclosed_restatement_counts_windows_closed_through_the_port(&mk_fresh_store).await;
    eviction_preclosed_restatement_no_overlap_through_the_port(&mk_fresh_store).await;
    eviction_preclosed_restatement_edge_no_overlap_through_the_port(&mk_fresh_store).await;
    eviction_samestart_restatement_with_evict_succeeds_through_the_port(&mk_fresh_store).await;
    apply_rejects_duplicate_node_identity_through_the_port(&mk_fresh_store).await;
    apply_rejects_duplicate_edge_identity_through_the_port(&mk_fresh_store).await;
    structural_cas_empty_eviction_variant_parity_through_the_port(&mk_fresh_store).await;
    eviction_backward_version_rejected_through_the_port(&mk_fresh_store).await;
    structural_cas_rejects_working_band_edge_through_the_port(&mk_fresh_store).await;
    structural_cas_rejects_working_band_edge_version_end_through_the_port(&mk_fresh_store).await;
    advance_latest_version_monotonic_through_the_port(&mk_fresh_store).await;
    advance_latest_version_retry_is_idempotent_through_the_port(&mk_fresh_store).await;
    advance_latest_version_working_band_and_band_parity_through_the_port(&mk_fresh_store).await;
    promote_advances_latest_version_column_through_the_port(&mk_fresh_store).await;
    leapfrog_reject_precedes_latest_version_column_write_through_the_port(&mk_fresh_store).await;
    veracity_write_rejects_working_open_row_through_the_port(&mk_fresh_store).await;
    plain_apply_rejects_committed_over_working_node_through_the_port(&mk_fresh_store).await;
    plain_apply_rejects_committed_over_working_edge_through_the_port(&mk_fresh_store).await;
    evict_rejects_committed_over_working_node_through_the_port(&mk_fresh_store).await;
    structural_cas_rejects_working_open_node_through_the_port(&mk_fresh_store).await;
    structural_cas_rejects_working_band_node_end_through_the_port(&mk_fresh_store).await;
    structural_cas_compound_working_end_node_and_edge_is_casdrift_through_the_port(&mk_fresh_store)
        .await;
    enrichment_submit_lands_in_place_through_the_port(&mk_fresh_store).await;
    enrichment_submit_rejects_target_drift_through_the_port(&mk_fresh_store).await;
    enrichment_submit_rejects_payload_anchor_mismatch_through_the_port(&mk_fresh_store).await;
    enrichment_submit_rejects_child_anchor_drift_through_the_port(&mk_fresh_store).await;
    enrichment_submit_rejects_child_set_drift_through_the_port(&mk_fresh_store).await;
    enrichment_submit_rejects_absent_target_or_child_through_the_port(&mk_fresh_store).await;
    enrichment_submit_rejects_payload_shape_through_the_port(&mk_fresh_store).await;
    enrichment_submit_lands_one_summary_per_version_through_the_port(&mk_fresh_store).await;
    enrichment_submit_replaces_a_carried_summary_once_through_the_port(&mk_fresh_store).await;
    enrichment_submit_working_stamped_payload_is_a_clobber_casdrift_through_the_port(
        &mk_fresh_store,
    )
    .await;
    initialize_content_missing_lands_node_with_own_edges_through_the_port(&mk_fresh_store).await;
    initialize_content_rejects_edges_it_does_not_own_through_the_port(&mk_fresh_store).await;
    initialize_content_never_rewrites_a_rival_edge_from_the_new_id_through_the_port(
        &mk_fresh_store,
    )
    .await;
    initialize_content_refuses_a_link_to_a_node_with_no_open_row_through_the_port(&mk_fresh_store)
        .await;
    create_group_lands_every_member_and_link_through_the_port(&mk_fresh_store).await;
    create_group_refuses_whole_group_on_any_gate_failure_through_the_port(&mk_fresh_store).await;
    create_group_refuses_malformed_batches_through_the_port(&mk_fresh_store).await;
    retire_closes_anchored_nodes_and_their_edges_through_the_port(&mk_fresh_store).await;
    retire_refuses_to_leave_an_open_edge_naming_a_closed_node_through_the_port(&mk_fresh_store)
        .await;
    retire_refuses_drift_and_malformed_batches_through_the_port(&mk_fresh_store).await;
    retire_absent_and_creates_land_with_the_closes_through_the_port(&mk_fresh_store).await;
    retire_absent_refuses_any_existing_row_through_the_port(&mk_fresh_store).await;
    initialize_content_requires_open_nodes_through_the_port(&mk_fresh_store).await;
    high_water_counts_closed_history_through_the_port(&mk_fresh_store).await;
    closed_after_selects_windows_closed_since_through_the_port(&mk_fresh_store).await;
    search_and_vector_recall_smoke(&mk_fresh_store).await;
    vector_facets_are_independent_and_retire_with_the_node(&mk_fresh_store).await;
}

/// Port invariant: one node holds a content AND a summary vector, `top_k`
/// returns the node once at whichever facet is nearer and names it, and
/// deleting the node retires every facet. Skipped when the adapter backs no
/// vector index, exactly as the recall smoke is.
async fn vector_facets_are_independent_and_retire_with_the_node<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    let Some(vector) = store.vector() else {
        eprintln!(
            "storage_contract_suite: SKIP vector facets — adapter backs no vector index \
             (vector-less/unconfigured; capability probe returned None)"
        );
        return;
    };
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let c1 = Snapshot::committed(1).expect("c1");
    let c2 = Snapshot::committed(2).expect("c2");
    let mut node = make_located_node(&artifact, "faceted-unit", c1.value(), REGION_HEX);
    node.enrichment = Some(hylla_model::Enrichment {
        algo_provenance: "contract-summarizer@1.0.0".into(),
        algo_version: "1".into(),
        review_due: false,
        last_reviewed_at: None,
        review_pass: 1,
        status: hylla_model::EnrichmentStatus::Enriched,
        summary: "a grounded summary".to_string(),
    });
    let id = node.core.id.clone();
    store
        .apply(make_changeset(scope.clone(), vec![node.clone()]))
        .await
        .expect("apply the faceted node");

    let dim = vector.dim().get() as usize;
    let axis = |index: usize| {
        let mut embedding = vec![0.0_f32; dim];
        embedding[index % dim] = 1.0;
        embedding
    };
    let write = |facet: EmbeddingFacet, embedding: Vec<f32>| EmbeddingWrite {
        node_id: id.clone(),
        facet,
        expected_snapshot_start: node.version.snapshot_start,
        expected_content_fingerprint: node.core.content_fingerprint(),
        outcome: EmbeddingOutcome::Embedded(embedding),
    };
    let report = vector
        .apply_embedding_outcomes(
            &scope,
            vec![
                write(EmbeddingFacet::Content, axis(0)),
                write(EmbeddingFacet::Summary, axis(1)),
            ],
        )
        .await
        .expect("both facets of one node through the port");
    assert_eq!(report.embedded, 2, "each facet is its own terminal outcome");

    let k = NonZeroU32::new(4).expect("4 is non-zero");
    for (query, facet) in [
        (axis(0), EmbeddingFacet::Content),
        (axis(1), EmbeddingFacet::Summary),
    ] {
        let hits = vector
            .top_k(&query, k, Some(&scope))
            .await
            .expect("top_k over a faceted node");
        assert_eq!(
            hits.len(),
            1,
            "a node with two open facets is returned once"
        );
        assert_eq!(hits[0].id, id);
        assert_eq!(
            hits[0].matched_facet,
            Some(facet),
            "the hit names the facet that matched"
        );
    }

    let evict = ChangeSet {
        scope: scope.clone(),
        evict_file_paths: vec!["src/lib.rs".into()],
        nodes: vec![make_node(&artifact, "faceted-eviction-marker", c2.value())],
        edges: Vec::new(),
    };
    store.apply(evict).await.expect("delete the faceted node");
    for query in [axis(0), axis(1)] {
        let hits = vector
            .top_k(&query, k, Some(&scope))
            .await
            .expect("top_k after delete");
        assert!(
            hits.iter().all(|hit| hit.id != id),
            "a deleted node's facets never surface at HEAD: {hits:?}"
        );
    }
}

/// An `InitializeContent` target at c1 with non-blank content.
fn initialize_target(content: &str) -> Node {
    let mut node = make_node(&test_artifact(), "initialize-target", 0);
    node.version = SnapshotWindow::open(Snapshot::committed(1).expect("c1"));
    node.core.content = Some(content.to_string());
    node
}

fn initialize_expectation(
    id: &NodeId,
    expected: hylla_storage::traits::InitializeContentExpected,
) -> CasExpectation {
    CasExpectation {
        node_id: id.clone(),
        expected_snapshot_start: Snapshot::committed(1).expect("c1"),
        intent: CasIntent::InitializeContent {
            expected,
            requires_open: BTreeSet::new(),
        },
    }
}

fn initialize_changeset(node: Node, edges: Vec<Edge>) -> ChangeSet {
    ChangeSet {
        scope: Scope::Artifact(test_artifact()),
        evict_file_paths: Vec::new(),
        nodes: vec![node],
        edges,
    }
}

async fn open_edges_from(store: &dyn Storage, from: &NodeId) -> usize {
    store
        .edges(EdgeQuery {
            scope: Some(Scope::Artifact(test_artifact())),
            ..Default::default()
        })
        .map(|row| row.expect("edge"))
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .filter(|edge| &edge.from == from)
        .count()
}

/// `Missing` creation carries the new node's own outgoing edges in the SAME
/// guarded write, so node and links become visible together.
async fn initialize_content_missing_lands_node_with_own_edges_through_the_port<S, F, Fut>(
    mk_fresh_store: &F,
) where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    use hylla_storage::traits::InitializeContentExpected;

    let store = mk_fresh_store().await;
    store.ensure_schema().await.expect("ensure_schema");
    let scope = Scope::Artifact(test_artifact());
    let c1 = Snapshot::committed(1).expect("c1");
    let target = initialize_target("grounded content");
    let id = target.core.id.clone();
    let child_a = NodeIdBuilder::new(&test_artifact())
        .segment("child-a")
        .build();
    let child_b = NodeIdBuilder::new(&test_artifact())
        .segment("child-b")
        .build();
    let edges = vec![
        contract_contains(scope.clone(), id.clone(), child_a, c1),
        contract_contains(scope.clone(), id.clone(), child_b, c1),
    ];
    store
        .apply(make_changeset(
            scope.clone(),
            vec![
                make_node(&test_artifact(), "child-a", c1.value()),
                make_node(&test_artifact(), "child-b", c1.value()),
            ],
        ))
        .await
        .expect("seed the link targets");

    store
        .apply_cas(
            initialize_changeset(target, edges),
            initialize_expectation(&id, InitializeContentExpected::Missing),
        )
        .await
        .expect("create with own edges");

    assert_eq!(
        store
            .get_node(&scope, &id)
            .await
            .expect("created node")
            .core
            .content
            .as_deref(),
        Some("grounded content")
    );
    assert_eq!(open_edges_from(&store, &id).await, 2, "both edges landed");
}

/// Edges `InitializeContent` does not own drift with zero writes: a foreign
/// source, a closed edge, a version other than the node's, and any edge on a
/// `Blank` heal.
async fn initialize_content_rejects_edges_it_does_not_own_through_the_port<S, F, Fut>(
    mk_fresh_store: &F,
) where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    use hylla_storage::traits::InitializeContentExpected;

    let scope = Scope::Artifact(test_artifact());
    let c1 = Snapshot::committed(1).expect("c1");
    let c2 = Snapshot::committed(2).expect("c2");
    let id = initialize_target("x").core.id.clone();
    let other = NodeIdBuilder::new(&test_artifact())
        .segment("other")
        .build();

    let foreign = contract_contains(scope.clone(), other.clone(), id.clone(), c1);
    let mut closed = contract_contains(scope.clone(), id.clone(), other.clone(), c1);
    closed.version = SnapshotWindow::open(c1).close(c2).expect("closable");
    let later = contract_contains(scope.clone(), id.clone(), other.clone(), c2);
    let own = contract_contains(scope.clone(), id.clone(), other.clone(), c1);

    let cases = [
        (
            "foreign source",
            foreign,
            InitializeContentExpected::Missing,
        ),
        ("closed edge", closed, InitializeContentExpected::Missing),
        ("other version", later, InitializeContentExpected::Missing),
        ("blank heal", own, InitializeContentExpected::Blank),
    ];
    for (label, edge, expected) in cases {
        let store = mk_fresh_store().await;
        store.ensure_schema().await.expect("ensure_schema");
        // A real blank row, so the Blank case can ONLY fail on its edge.
        if expected == InitializeContentExpected::Blank {
            store
                .apply(initialize_changeset(initialize_target(" "), Vec::new()))
                .await
                .expect("seed blank target");
        }
        let err = store
            .apply_cas(
                initialize_changeset(initialize_target("grounded content"), vec![edge]),
                initialize_expectation(&id, expected),
            )
            .await
            .expect_err(label);
        assert!(
            matches!(err, StorageError::CasDrift { .. }),
            "{label}: typed drift, got {err:?}"
        );
        let content = store
            .get_node(&scope, &id)
            .await
            .ok()
            .and_then(|node| node.core.content);
        assert!(
            content.is_none_or(|c| c.trim().is_empty()),
            "{label}: target content not written"
        );
        assert_eq!(open_edges_from(&store, &id).await, 0, "{label}");
        assert_eq!(open_edges_from(&store, &other).await, 0, "{label}");
    }
}

/// A rival's edge already sourced at a not-yet-existing id is someone else's
/// state: a `Missing` create carrying an edge of the same identity drifts and
/// the rival row survives unchanged.
async fn initialize_content_never_rewrites_a_rival_edge_from_the_new_id_through_the_port<
    S,
    F,
    Fut,
>(
    mk_fresh_store: &F,
) where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    use hylla_storage::traits::InitializeContentExpected;

    let store = mk_fresh_store().await;
    store.ensure_schema().await.expect("ensure_schema");
    let scope = Scope::Artifact(test_artifact());
    let c1 = Snapshot::committed(1).expect("c1");
    let id = initialize_target("x").core.id.clone();
    let child = NodeIdBuilder::new(&test_artifact())
        .segment("rival-child")
        .build();

    let mut rival = contract_contains(scope.clone(), id.clone(), child.clone(), c1);
    rival.algo_provenance = "rival@1".into();
    store
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: Vec::new(),
            edges: vec![rival],
        })
        .await
        .expect("rival edge from a missing node lands through plain apply");

    let mut mine = contract_contains(scope.clone(), id.clone(), child, c1);
    mine.algo_provenance = "mine@1".into();
    let err = store
        .apply_cas(
            initialize_changeset(initialize_target("grounded content"), vec![mine]),
            initialize_expectation(&id, InitializeContentExpected::Missing),
        )
        .await
        .expect_err("a same-identity rival edge must not be rewritten");
    assert!(
        matches!(
            err,
            StorageError::CasDrift {
                cause: CasDriftCause::AnchorDrift,
                ..
            }
        ),
        "a rival's live state is anchor drift, got {err:?}"
    );
    assert!(
        store.get_node(&scope, &id).await.is_err(),
        "target not created"
    );
    // The guard protects stored history, including an edge with no source row.
    let provenances: Vec<String> = store
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::AtOrBefore(c1)),
            ..Default::default()
        })
        .map(|row| row.expect("edge"))
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .filter(|edge| edge.from == id)
        .map(|edge| edge.algo_provenance.to_string())
        .collect();
    assert_eq!(
        provenances,
        vec!["rival@1".to_string()],
        "rival row unchanged"
    );
}

/// A `Missing` create whose link target has no open row — closed after the
/// caller read it, or never written — drifts naming that target, and writes
/// neither the node nor its links.
async fn initialize_content_refuses_a_link_to_a_node_with_no_open_row_through_the_port<S, F, Fut>(
    mk_fresh_store: &F,
) where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    use hylla_storage::traits::InitializeContentExpected;

    let scope = Scope::Artifact(test_artifact());
    let c1 = Snapshot::committed(1).expect("c1");
    let c2 = Snapshot::committed(2).expect("c2");
    let id = initialize_target("x").core.id.clone();
    for closed_first in [true, false] {
        let store = mk_fresh_store().await;
        store.ensure_schema().await.expect("ensure_schema");
        let mut gone = make_node(&test_artifact(), "gone", c1.value());
        if closed_first {
            gone.version = SnapshotWindow::open(c1).close(c2).expect("closable");
            store
                .apply(make_changeset(scope.clone(), vec![gone.clone()]))
                .await
                .expect("seed a closed target");
        }
        let mut node = initialize_target("grounded content");
        node.version = SnapshotWindow::open(Snapshot::committed(3).expect("c3"));
        let link = contract_contains(
            scope.clone(),
            id.clone(),
            gone.core.id.clone(),
            node.version.snapshot_start,
        );
        let mut expect = initialize_expectation(&id, InitializeContentExpected::Missing);
        expect.expected_snapshot_start = node.version.snapshot_start;
        let err = store
            .apply_cas(initialize_changeset(node, vec![link]), expect)
            .await
            .expect_err("a link to a node with no open row must not land");
        assert!(
            matches!(
                &err,
                StorageError::CasDrift { id: named, cause: CasDriftCause::TargetAbsent, .. }
                    if *named == gone.core.id
            ),
            "closed_first={closed_first}: drift names the absent target, got {err:?}"
        );
        assert!(
            store.get_node(&scope, &id).await.is_err(),
            "closed_first={closed_first}: node not created"
        );
        assert_eq!(
            open_edges_from(&store, &id).await,
            0,
            "closed_first={closed_first}"
        );
    }
}

fn group_member(segment: &str, content: &str, band: i64) -> Node {
    let mut node = make_node(&test_artifact(), segment, 0);
    node.version = SnapshotWindow::open(Snapshot::committed(band).expect("committed"));
    node.core.content = Some(content.to_string());
    node
}

fn group_id(segment: &str) -> NodeId {
    NodeIdBuilder::new(&test_artifact())
        .segment(segment)
        .build()
}

fn group_link(from: &str, to: &str, band: i64) -> Edge {
    let mut edge = contract_contains(
        Scope::Artifact(test_artifact()),
        group_id(from),
        group_id(to),
        Snapshot::committed(band).expect("committed"),
    );
    edge.edge_family = EdgeFamily::DependsOn;
    edge.relation_kind = Some("attached_to".into());
    edge
}

fn group_expectation(gated: &str, band: i64) -> CasExpectation {
    CasExpectation {
        node_id: group_id(gated),
        expected_snapshot_start: Snapshot::committed(band).expect("committed"),
        intent: CasIntent::CreateGroup {
            anchors: BTreeMap::new(),
            moves: BTreeMap::new(),
        },
    }
}

/// A comment with a file and a marked copy of it, sent to `card`: the shape a
/// group exists for. The copy links to both the comment and its original, so
/// the batch carries links whose targets the same write creates.
fn group_batch(band: i64, tag: &str) -> ChangeSet {
    let comment = format!("comment-{tag}");
    let original = format!("original-{tag}");
    let copy = format!("copy-{tag}");
    ChangeSet {
        scope: Scope::Artifact(test_artifact()),
        evict_file_paths: Vec::new(),
        nodes: vec![
            group_member(&comment, "what should change", band),
            group_member(&original, "shot.png", band),
            group_member(&copy, "shot-markup.png", band),
        ],
        edges: vec![
            group_link(&comment, "card", band),
            group_link(&original, &comment, band),
            group_link(&copy, &comment, band),
            group_link(&copy, &original, band),
        ],
    }
}

async fn seed_group_card<S: Storage>(store: &S) {
    store
        .apply(make_changeset(
            Scope::Artifact(test_artifact()),
            vec![group_member("card", "the card", 1)],
        ))
        .await
        .expect("seed the card");
}

/// Physical presence of a group member, open or closed: a refused group must
/// leave no row of any member, not merely no open one.
async fn group_member_rows(store: &dyn Storage, segment: &str) -> (bool, usize) {
    let scope = Scope::Artifact(test_artifact());
    let id = group_id(segment);
    let present = store
        .nodes(NodeQuery {
            scope: Some(scope),
            snapshot: Some(SnapshotPredicate::AtOrAfter(Snapshot::new(0))),
            ..Default::default()
        })
        .map(|row| row.expect("node"))
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .any(|node| node.core.id == id);
    (present, open_edges_from(store, &id).await)
}

/// Every member and every link of a group lands in the one write, including
/// links whose targets the same write creates.
async fn create_group_lands_every_member_and_link_through_the_port<S, F, Fut>(mk_fresh_store: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk_fresh_store().await;
    store.ensure_schema().await.expect("ensure_schema");
    seed_group_card(&store).await;

    store
        .apply_cas(group_batch(2, "a"), group_expectation("comment-a", 2))
        .await
        .expect("the group lands");

    for (segment, links) in [("comment-a", 1), ("original-a", 1), ("copy-a", 2)] {
        assert_eq!(
            group_member_rows(&store, segment).await,
            (true, links),
            "{segment}"
        );
    }
}

/// One gate failing refuses the whole group: a member already present (closed
/// history included), a rival edge already sourced at a member's id, or a link
/// out of the group to a node with no open row. The free members are not
/// written either, and the drift names the member or target that failed.
async fn create_group_refuses_whole_group_on_any_gate_failure_through_the_port<S, F, Fut>(
    mk_fresh_store: &F,
) where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    enum Seed {
        OpenMember,
        ClosedMember,
        RivalEdge,
        NoCard,
    }
    let cases = [
        (
            "open member",
            Seed::OpenMember,
            CasDriftCause::AnchorDrift,
            "copy-b",
        ),
        (
            "closed member",
            Seed::ClosedMember,
            CasDriftCause::AnchorDrift,
            "copy-b",
        ),
        (
            "rival edge",
            Seed::RivalEdge,
            CasDriftCause::AnchorDrift,
            "original-b",
        ),
        (
            "absent target",
            Seed::NoCard,
            CasDriftCause::TargetAbsent,
            "card",
        ),
    ];
    let scope = Scope::Artifact(test_artifact());
    for (label, seed, want, named) in cases {
        let store = mk_fresh_store().await;
        store.ensure_schema().await.expect("ensure_schema");
        if !matches!(seed, Seed::NoCard) {
            seed_group_card(&store).await;
        }
        let mut seeded_member = None;
        match seed {
            Seed::OpenMember | Seed::ClosedMember => {
                let mut copy = group_member("copy-b", "already here", 1);
                if matches!(seed, Seed::ClosedMember) {
                    copy.version = copy
                        .version
                        .close(Snapshot::committed(2).expect("c2"))
                        .expect("closable");
                }
                store
                    .apply(make_changeset(scope.clone(), vec![copy]))
                    .await
                    .expect("seed a member");
                seeded_member = Some("copy-b");
            }
            Seed::RivalEdge => {
                store
                    .apply(ChangeSet {
                        scope: scope.clone(),
                        evict_file_paths: Vec::new(),
                        nodes: Vec::new(),
                        edges: vec![group_link("original-b", "card", 1)],
                    })
                    .await
                    .expect("a rival edge from a future member");
            }
            Seed::NoCard => {}
        }

        let err = store
            .apply_cas(group_batch(3, "b"), group_expectation("comment-b", 3))
            .await
            .expect_err(label);
        assert!(
            matches!(
                &err,
                StorageError::CasDrift { id, cause, .. }
                    if *cause == want && *id == group_id(named)
            ),
            "{label}: drift {want:?} naming {named}, got {err:?}"
        );
        for segment in ["comment-b", "original-b", "copy-b"] {
            let (present, links) = group_member_rows(&store, segment).await;
            assert_eq!(
                present,
                seeded_member == Some(segment),
                "{label}: {segment} row written by a refused group"
            );
            let rival = usize::from(matches!(seed, Seed::RivalEdge) && segment == "original-b");
            assert_eq!(links, rival, "{label}: {segment} links");
        }
    }
}

/// A batch no create of new nodes makes is refused as malformed, with nothing
/// written.
async fn create_group_refuses_malformed_batches_through_the_port<S, F, Fut>(mk_fresh_store: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk_fresh_store().await;
    store.ensure_schema().await.expect("ensure_schema");
    seed_group_card(&store).await;
    let c3 = Snapshot::committed(3).expect("c3");

    let mut from_outside = group_batch(2, "e");
    from_outside.edges.push(group_link("card", "comment-e", 2));
    let mut mixed_bands = group_batch(2, "e");
    mixed_bands.nodes[2].version = SnapshotWindow::open(c3);
    let mut blank = group_batch(2, "e");
    blank.nodes[1].core.content = Some("  ".into());
    let mut closed_node = group_batch(2, "e");
    closed_node.nodes[1].version = closed_node.nodes[1].version.close(c3).expect("closable");
    let mut closed_edge = group_batch(2, "e");
    closed_edge.edges[0].version = closed_edge.edges[0].version.close(c3).expect("closable");
    let mut late_edge = group_batch(2, "e");
    late_edge.edges[0].version = SnapshotWindow::open(c3);
    let mut evicting = group_batch(2, "e");
    evicting.evict_file_paths.push("src/lib.rs".into());
    let cases = [
        (
            "an edge sourced outside the group",
            from_outside,
            "comment-e",
        ),
        ("a node at another version", mixed_bands, "comment-e"),
        ("a blank node", blank, "comment-e"),
        ("a closed node", closed_node, "comment-e"),
        ("a closed edge", closed_edge, "comment-e"),
        ("an edge at another version", late_edge, "comment-e"),
        ("an eviction", evicting, "comment-e"),
        (
            "a gated node not in the batch",
            group_batch(2, "e"),
            "elsewhere",
        ),
    ];
    for (label, cs, gated) in cases {
        let err = store
            .apply_cas(cs, group_expectation(gated, 2))
            .await
            .expect_err(label);
        assert!(
            matches!(
                &err,
                StorageError::CasDrift {
                    cause: CasDriftCause::MalformedIntent,
                    ..
                }
            ),
            "{label}: malformed, got {err:?}"
        );
    }
    for segment in ["comment-e", "original-e", "copy-e"] {
        assert_eq!(
            group_member_rows(&store, segment).await,
            (false, 0),
            "{segment}"
        );
    }
}

fn retire_anchor(node: &Node) -> hylla_storage::RetireAnchor {
    hylla_storage::RetireAnchor {
        expected_snapshot_start: node.version.snapshot_start,
        expected_content_hash: node.core.content_fingerprint(),
    }
}

fn retire_expectation(gated: &Node, nodes: &[&Node]) -> CasExpectation {
    retire_with(gated, nodes, &[], &[])
}

fn retire_with(
    gated: &Node,
    nodes: &[&Node],
    absent: &[&NodeId],
    creates: &[&NodeId],
) -> CasExpectation {
    CasExpectation {
        node_id: gated.core.id.clone(),
        expected_snapshot_start: gated.version.snapshot_start,
        intent: CasIntent::Retire {
            anchors: nodes
                .iter()
                .map(|n| (n.core.id.clone(), retire_anchor(n)))
                .collect(),
            absent: absent.iter().map(|id| (*id).clone()).collect(),
            creates: creates.iter().map(|id| (*id).clone()).collect(),
        },
    }
}

/// A closed row of `segment`: `[start, end)`.
fn tombstone(artifact: &ArtifactRef, segment: &str, start: Snapshot, end: Snapshot) -> Node {
    let mut row = make_node(artifact, segment, start.value());
    row.version = row.version.close(end).expect("closable");
    row
}

/// Every row of `id` in `scope`, closed history included.
async fn rows_ever<S: Storage>(store: &S, scope: &Scope, id: &NodeId) -> usize {
    store
        .nodes(NodeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::AtOrAfter(
                Snapshot::committed(0).expect("c0"),
            )),
            ..Default::default()
        })
        .filter(|row| std::future::ready(row.as_ref().is_ok_and(|n| n.core.id == *id)))
        .collect::<Vec<_>>()
        .await
        .len()
}

/// A Retire with an absent identity writes no row for it, and a create
/// lands as an open row in the same write as the closes: every read at the
/// snapshot before the write reads the same after it.
async fn retire_absent_and_creates_land_with_the_closes_through_the_port<S, F, Fut>(
    mk_fresh_store: &F,
) where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let c1 = Snapshot::committed(1).expect("c1");
    let c2 = Snapshot::committed(2).expect("c2");
    let store = mk_fresh_store().await;
    let (scope, a, b, edge) = seed_retire_pair(&store).await;
    let artifact = test_artifact();
    let absent = make_node(&artifact, "retire-absent", c1.value()).core.id;
    let mut made = make_node(&artifact, "retire-made", c2.value());
    made.core.content = Some("record".into());
    // What a read at c1 knew: a window end recorded later is a later fact,
    // so it reads as still open there.
    let known_at_c1 = |window: SnapshotWindow| SnapshotWindow {
        snapshot_end: window.snapshot_end.filter(|end| *end <= c1),
        ..window
    };
    let at_c1 = || async {
        let nodes: Vec<Node> = store
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::at(c1)),
                ..Default::default()
            })
            .map(|row| {
                let row = row.expect("node");
                Node {
                    version: known_at_c1(row.version),
                    ..row
                }
            })
            .collect()
            .await;
        let edges: Vec<Edge> = store
            .edges(EdgeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::at(c1)),
                ..Default::default()
            })
            .map(|row| {
                let row = row.expect("edge");
                Edge {
                    version: known_at_c1(row.version),
                    ..row
                }
            })
            .collect()
            .await;
        (nodes, edges)
    };
    let before = at_c1().await;
    store
        .apply_cas(
            ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![closed_at(&a, c2), closed_at(&b, c2), made.clone()],
                edges: vec![edge_closed_at(&edge, c2)],
            },
            retire_with(&a, &[&a, &b], &[&absent], &[&made.core.id]),
        )
        .await
        .expect("retire with an absent identity and a create");
    assert_eq!(
        open_node_ids(&store, &scope).await,
        vec![made.core.id.clone()]
    );
    assert_eq!(
        rows_ever(&store, &scope, &absent).await,
        0,
        "nothing written"
    );
    assert!(at_c1().await == before, "a read at c1 changed");
}

/// A create carrying `requires_open` lands only while every named node has
/// an open row when the write runs; one closed or never written refuses it
/// with zero writes, and naming the created node itself is malformed.
async fn initialize_content_requires_open_nodes_through_the_port<S, F, Fut>(mk_fresh_store: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let c2 = Snapshot::committed(2).expect("c2");
    let c3 = Snapshot::committed(3).expect("c3");
    let c4 = Snapshot::committed(4).expect("c4");
    let store = mk_fresh_store().await;
    let (scope, a, b, edge) = seed_retire_pair(&store).await;
    let artifact = test_artifact();
    let create = |segment: &str, at: Snapshot, under: &[&NodeId]| {
        let mut node = make_node(&artifact, segment, at.value());
        node.core.content = Some("hangs on a by what it records".into());
        let expect = CasExpectation {
            node_id: node.core.id.clone(),
            expected_snapshot_start: at,
            intent: CasIntent::InitializeContent {
                expected: hylla_storage::traits::InitializeContentExpected::Missing,
                requires_open: under.iter().map(|id| (*id).clone()).collect(),
            },
        };
        (
            initialize_changeset(node.clone(), Vec::new()),
            expect,
            node.core.id,
        )
    };

    let (cs, expect, early) = create("under-open", c2, &[&a.core.id]);
    store.apply_cas(cs, expect).await.expect("a is open");
    assert_eq!(rows_ever(&store, &scope, &early).await, 1);

    let (cs, expect, own) = create("under-itself", c2, &[]);
    let mut expect = expect;
    expect.intent = CasIntent::InitializeContent {
        expected: hylla_storage::traits::InitializeContentExpected::Missing,
        requires_open: BTreeSet::from([own.clone()]),
    };
    let err = store.apply_cas(cs, expect).await.expect_err("names itself");
    assert!(
        matches!(
            &err,
            StorageError::CasDrift {
                cause: CasDriftCause::MalformedIntent,
                ..
            }
        ),
        "got {err:?}"
    );
    assert_eq!(rows_ever(&store, &scope, &own).await, 0);

    store
        .apply_cas(
            ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![closed_at(&a, c3), closed_at(&b, c3)],
                edges: vec![edge_closed_at(&edge, c3)],
            },
            retire_expectation(&a, &[&a, &b]),
        )
        .await
        .expect("a and b retire");
    let never = make_node(&artifact, "never-written", c2.value()).core.id;
    for (label, under) in [("closed since", &a.core.id), ("never written", &never)] {
        let (cs, expect, late) = create("under-closed", c4, &[under]);
        let err = store.apply_cas(cs, expect).await.expect_err(label);
        assert!(
            matches!(
                &err,
                StorageError::CasDrift { id, cause: CasDriftCause::TargetAbsent, .. }
                    if id == under
            ),
            "{label}: got {err:?}"
        );
        assert_eq!(rows_ever(&store, &scope, &late).await, 0, "{label}");
    }
}

/// An absent or created identity that has any row, open or closed, when the
/// write runs refuses the whole Retire with zero writes, as does a stale
/// anchor beside them; a Retire of the wrong shape is malformed.
async fn retire_absent_refuses_any_existing_row_through_the_port<S, F, Fut>(mk_fresh_store: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let c1 = Snapshot::committed(1).expect("c1");
    let c2 = Snapshot::committed(2).expect("c2");
    let c3 = Snapshot::committed(3).expect("c3");
    let artifact = test_artifact();

    // An open row of the absent identity landed after the caller read it,
    // or an identity holds closed history: each refuses.
    for (label, rival) in [
        (
            "open row of the absent identity",
            make_node(&artifact, "retire-absent", c1.value()),
        ),
        (
            "closed history of the absent identity",
            tombstone(&artifact, "retire-absent", c1, c2),
        ),
        (
            "closed history of the create",
            tombstone(&artifact, "retire-made", c1, c2),
        ),
    ] {
        let store = mk_fresh_store().await;
        let (scope, a, b, edge) = seed_retire_pair(&store).await;
        store
            .apply(make_changeset(scope.clone(), vec![rival.clone()]))
            .await
            .expect(label);
        let absent = make_node(&artifact, "retire-absent", c3.value()).core.id;
        let made = make_node(&artifact, "retire-made", c3.value());
        let open_before = open_node_ids(&store, &scope).await;
        let err = store
            .apply_cas(
                ChangeSet {
                    scope: scope.clone(),
                    evict_file_paths: Vec::new(),
                    nodes: vec![closed_at(&a, c3), closed_at(&b, c3), made.clone()],
                    edges: vec![edge_closed_at(&edge, c3)],
                },
                retire_with(&a, &[&a, &b], &[&absent], &[&made.core.id]),
            )
            .await
            .expect_err(label);
        assert!(
            matches!(
                &err,
                StorageError::CasDrift { id, cause: CasDriftCause::AnchorDrift, .. }
                    if *id == rival.core.id
            ),
            "{label}: got {err:?}"
        );
        assert_eq!(open_node_ids(&store, &scope).await, open_before, "{label}");
        assert_eq!(open_edge_total(&store, &scope).await, 1, "{label}");
        assert_eq!(
            rows_ever(&store, &scope, &rival.core.id).await,
            1,
            "{label}"
        );
        for other in [&absent, &made.core.id] {
            if *other != rival.core.id {
                assert_eq!(rows_ever(&store, &scope, other).await, 0, "{label}");
            }
        }
    }

    // A stale anchor rolls back the create with the closes.
    let store = mk_fresh_store().await;
    let (scope, a, b, edge) = seed_retire_pair(&store).await;
    let mut revised = a.clone();
    revised.version = SnapshotWindow::open(c2);
    revised.core.content = Some("revised".to_string());
    store
        .apply(make_changeset(scope.clone(), vec![revised]))
        .await
        .expect("a moves on");
    let absent = make_node(&artifact, "retire-absent", c3.value()).core.id;
    let made = make_node(&artifact, "retire-made", c3.value());
    let err = store
        .apply_cas(
            ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![closed_at(&a, c3), closed_at(&b, c3), made.clone()],
                edges: vec![edge_closed_at(&edge, c3)],
            },
            retire_with(&a, &[&a, &b], &[&absent], &[&made.core.id]),
        )
        .await
        .expect_err("a changed since it was read");
    assert!(
        matches!(&err, StorageError::CasDrift { id, cause: CasDriftCause::AnchorDrift, .. } if *id == a.core.id),
        "got {err:?}"
    );
    assert_eq!(rows_ever(&store, &scope, &made.core.id).await, 0);

    // An open edge already naming a created identity, from a node the batch
    // does not touch, refuses the whole Retire with zero writes.
    {
        let label = "edge onto a create";
        let store = mk_fresh_store().await;
        let (scope, a, b, edge) = seed_retire_pair(&store).await;
        let outsider = make_node(&artifact, "retire-outsider", c1.value());
        let named = make_node(&artifact, "retire-named", c1.value()).core.id;
        let rival = contract_contains(scope.clone(), outsider.core.id.clone(), named.clone(), c1);
        store
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![outsider],
                edges: vec![rival],
            })
            .await
            .expect(label);
        let row = make_node(&artifact, "retire-named", c2.value());
        let err = store
            .apply_cas(
                ChangeSet {
                    scope: scope.clone(),
                    evict_file_paths: Vec::new(),
                    nodes: vec![closed_at(&a, c2), closed_at(&b, c2), row],
                    edges: vec![edge_closed_at(&edge, c2)],
                },
                retire_with(&a, &[&a, &b], &[], &[&named]),
            )
            .await
            .expect_err(label);
        assert!(
            matches!(
                &err,
                StorageError::CasDrift { id, cause: CasDriftCause::AnchorDrift, .. }
                    if *id == named
            ),
            "{label}: got {err:?}"
        );
        assert_eq!(open_node_ids(&store, &scope).await.len(), 3, "{label}");
        assert_eq!(open_edge_total(&store, &scope).await, 2, "{label}");
        assert_eq!(rows_ever(&store, &scope, &named).await, 0, "{label}");
    }

    // Shapes the intent forbids.
    let store = mk_fresh_store().await;
    let (scope, a, b, edge) = seed_retire_pair(&store).await;
    let closes = || vec![closed_at(&a, c2), closed_at(&b, c2)];
    let other_id = tombstone(&artifact, "retire-other", c1, c2).core.id;
    let with = |extra: Node| {
        let mut nodes = closes();
        nodes.push(extra);
        ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes,
            edges: vec![edge_closed_at(&edge, c2)],
        }
    };
    let cases: Vec<(&str, ChangeSet, CasExpectation)> = vec![
        (
            "a closed row for an absent identity",
            with(tombstone(&artifact, "retire-other", c1, c2)),
            retire_with(&a, &[&a, &b], &[&other_id], &[]),
        ),
        (
            "an open row for an absent identity",
            with(make_node(&artifact, "retire-other", c2.value())),
            retire_with(&a, &[&a, &b], &[&other_id], &[]),
        ),
        (
            "closed create row",
            with(tombstone(&artifact, "retire-other", c1, c2)),
            retire_with(&a, &[&a, &b], &[], &[&other_id]),
        ),
        (
            "create opening at the close but closed later",
            with(tombstone(&artifact, "retire-other", c2, c3)),
            retire_with(&a, &[&a, &b], &[], &[&other_id]),
        ),
        (
            "create opening elsewhere",
            with(make_node(&artifact, "retire-other", c3.value())),
            retire_with(&a, &[&a, &b], &[], &[&other_id]),
        ),
        (
            "create without its row",
            ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: closes(),
                edges: vec![edge_closed_at(&edge, c2)],
            },
            retire_with(&a, &[&a, &b], &[], &[&other_id]),
        ),
        (
            // No edge, so the edge rule cannot be what refuses it.
            "anchor also absent",
            ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: closes(),
                edges: Vec::new(),
            },
            retire_with(&a, &[&a, &b], &[&b.core.id], &[]),
        ),
        (
            "edge onto an absent identity",
            {
                let mut cs = ChangeSet {
                    scope: scope.clone(),
                    evict_file_paths: Vec::new(),
                    nodes: closes(),
                    edges: vec![edge_closed_at(&edge, c2)],
                };
                cs.edges.push(edge_closed_at(
                    &contract_contains(scope.clone(), a.core.id.clone(), other_id.clone(), c1),
                    c2,
                ));
                cs
            },
            retire_with(&a, &[&a, &b], &[&other_id], &[]),
        ),
    ];
    for (label, cs, expect) in cases {
        let err = store.apply_cas(cs, expect).await.expect_err(label);
        assert!(
            matches!(
                &err,
                StorageError::CasDrift {
                    cause: CasDriftCause::MalformedIntent,
                    ..
                }
            ),
            "{label}: malformed, got {err:?}"
        );
        assert_eq!(open_node_ids(&store, &scope).await.len(), 2, "{label}");
        assert_eq!(rows_ever(&store, &scope, &other_id).await, 0, "{label}");
    }
}

fn closed_at(node: &Node, at: Snapshot) -> Node {
    Node {
        version: node.version.close(at).expect("closable"),
        ..node.clone()
    }
}

fn edge_closed_at(edge: &Edge, at: Snapshot) -> Edge {
    Edge {
        version: edge.version.close(at).expect("closable"),
        ..edge.clone()
    }
}

async fn open_node_ids<S: Storage>(store: &S, scope: &Scope) -> Vec<NodeId> {
    let mut ids: Vec<NodeId> = store
        .nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .map(|row| row.expect("node").core.id)
        .collect()
        .await;
    ids.sort();
    ids
}

async fn open_edge_total<S: Storage>(store: &S, scope: &Scope) -> usize {
    store
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .collect::<Vec<_>>()
        .await
        .len()
}

/// Seeds `a`, `b` and an open `b -> a` edge at c1.
async fn seed_retire_pair<S: Storage>(store: &S) -> (Scope, Node, Node, Edge) {
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let c1 = Snapshot::committed(1).expect("c1");
    let a = make_node(&artifact, "retire-a", c1.value());
    let b = make_node(&artifact, "retire-b", c1.value());
    let edge = contract_contains(scope.clone(), b.core.id.clone(), a.core.id.clone(), c1);
    store
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![a.clone(), b.clone()],
            edges: vec![edge.clone()],
        })
        .await
        .expect("seed");
    (scope, a, b, edge)
}

/// `Retire` closes its anchored nodes and the edges between them in one
/// write; the closed rows stay readable at the snapshot before the close.
async fn retire_closes_anchored_nodes_and_their_edges_through_the_port<S, F, Fut>(
    mk_fresh_store: &F,
) where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk_fresh_store().await;
    let (scope, a, b, edge) = seed_retire_pair(&store).await;
    let c2 = Snapshot::committed(2).expect("c2");
    store
        .apply_cas(
            ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![closed_at(&a, c2), closed_at(&b, c2)],
                edges: vec![edge_closed_at(&edge, c2)],
            },
            retire_expectation(&a, &[&a, &b]),
        )
        .await
        .expect("retire both");
    assert!(
        open_node_ids(&store, &scope).await.is_empty(),
        "both closed"
    );
    assert_eq!(open_edge_total(&store, &scope).await, 0, "edge closed");
    let before: Vec<NodeId> = store
        .nodes(NodeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::at(Snapshot::committed(1).expect("c1"))),
            ..Default::default()
        })
        .map(|row| row.expect("node").core.id)
        .collect()
        .await;
    assert_eq!(before.len(), 2, "history before the close stays readable");
}

/// An open edge the batch does not close — one another writer added after
/// the caller read — refuses the whole `Retire` with zero writes.
async fn retire_refuses_to_leave_an_open_edge_naming_a_closed_node_through_the_port<S, F, Fut>(
    mk_fresh_store: &F,
) where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk_fresh_store().await;
    let (scope, a, b, _edge) = seed_retire_pair(&store).await;
    let c2 = Snapshot::committed(2).expect("c2");
    let err = store
        .apply_cas(
            ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![closed_at(&a, c2)],
                edges: Vec::new(),
            },
            retire_expectation(&a, &[&a]),
        )
        .await
        .expect_err("b -> a is still open");
    assert!(
        matches!(
            &err,
            StorageError::CasDrift { id, cause: CasDriftCause::AnchorDrift, .. } if *id == a.core.id
        ),
        "drift names the retired node, got {err:?}"
    );
    let mut both = vec![a.core.id.clone(), b.core.id.clone()];
    both.sort();
    assert_eq!(open_node_ids(&store, &scope).await, both, "zero writes");
    assert_eq!(open_edge_total(&store, &scope).await, 1, "zero writes");
}

/// A node rewritten after the caller read it drifts; a batch that closes
/// anything but its anchors' own windows is malformed.
async fn retire_refuses_drift_and_malformed_batches_through_the_port<S, F, Fut>(mk_fresh_store: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let c2 = Snapshot::committed(2).expect("c2");
    let c3 = Snapshot::committed(3).expect("c3");

    let store = mk_fresh_store().await;
    let (scope, a, b, edge) = seed_retire_pair(&store).await;
    let mut revised = a.clone();
    revised.version = SnapshotWindow::open(c2);
    revised.core.content = Some("revised".to_string());
    store
        .apply(make_changeset(scope.clone(), vec![revised]))
        .await
        .expect("a moves on");
    let err = store
        .apply_cas(
            ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![closed_at(&a, c3), closed_at(&b, c3)],
                edges: vec![edge_closed_at(&edge, c3)],
            },
            retire_expectation(&a, &[&a, &b]),
        )
        .await
        .expect_err("a changed since it was read");
    assert!(
        matches!(
            &err,
            StorageError::CasDrift { id, cause: CasDriftCause::AnchorDrift, .. } if *id == a.core.id
        ),
        "got {err:?}"
    );
    assert_eq!(open_node_ids(&store, &scope).await.len(), 2, "zero writes");

    let store = mk_fresh_store().await;
    let (scope, a, b, edge) = seed_retire_pair(&store).await;
    let open_edge = edge.clone();
    let cases: Vec<(&str, ChangeSet, CasExpectation)> = vec![
        (
            "unanchored node",
            ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![closed_at(&a, c2), closed_at(&b, c2)],
                edges: vec![edge_closed_at(&edge, c2)],
            },
            retire_expectation(&a, &[&a]),
        ),
        (
            "open node row",
            ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone()],
                edges: Vec::new(),
            },
            retire_expectation(&a, &[&a]),
        ),
        (
            "open edge",
            ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![closed_at(&a, c2), closed_at(&b, c2)],
                edges: vec![open_edge],
            },
            retire_expectation(&a, &[&a, &b]),
        ),
        (
            "anchor without its close",
            ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![closed_at(&a, c2)],
                edges: vec![edge_closed_at(&edge, c2)],
            },
            retire_expectation(&a, &[&a, &b]),
        ),
    ];
    for (label, cs, expect) in cases {
        let err = store.apply_cas(cs, expect).await.expect_err(label);
        assert!(
            matches!(
                &err,
                StorageError::CasDrift {
                    cause: CasDriftCause::MalformedIntent,
                    ..
                }
            ),
            "{label}: malformed, got {err:?}"
        );
        assert_eq!(open_node_ids(&store, &scope).await.len(), 2, "{label}");
        assert_eq!(open_edge_total(&store, &scope).await, 1, "{label}");
    }
}

/// `high_water` counts a close that left no open row; the open-window head
/// does not, which is why a write placed after a delete must use the former.
async fn high_water_counts_closed_history_through_the_port<S, F, Fut>(mk_fresh_store: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk_fresh_store().await;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    assert_eq!(
        store.high_water(&scope).await.expect("empty"),
        Snapshot::new(0),
        "an empty scope"
    );
    let c1 = Snapshot::committed(1).expect("c1");
    let c3 = Snapshot::committed(3).expect("c3");
    let kept = make_node(&artifact, "hw-kept", c1.value());
    let mut gone = make_node(&artifact, "hw-gone", c1.value());
    gone.version = SnapshotWindow::open(c1).close(c3).expect("closable");
    store
        .apply(make_changeset(scope.clone(), vec![kept, gone]))
        .await
        .expect("seed");
    assert_eq!(store.high_water(&scope).await.expect("hw"), c3);
    assert_eq!(
        store
            .graph_head(Some(scope.clone()))
            .await
            .expect("head")
            .max_snapshot,
        c1.value(),
        "the open-window head cannot see the close"
    );
    let other = Scope::Artifact(ArtifactRef::new("github.com/other/repo", "main").expect("ref"));
    assert_eq!(
        store.high_water(&other).await.expect("other"),
        Snapshot::new(0),
        "another scope's rows do not count"
    );
}

/// `ClosedAfter(s)` selects exactly the rows, nodes and edges alike, whose
/// window a committed write closed strictly after `s`, whenever they opened:
/// what a reader holding `s` needs to learn what went away since, and nothing
/// still open, nothing closed at or before `s`, nothing of another scope.
async fn closed_after_selects_windows_closed_since_through_the_port<S, F, Fut>(mk_fresh_store: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk_fresh_store().await;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let c = |n| Snapshot::committed(n).expect("committed");
    let open = make_node(&artifact, "ca-open", c(1).value());
    let closed_at_since = closed_at(&make_node(&artifact, "ca-at", c(1).value()), c(2));
    let closed_later = closed_at(&make_node(&artifact, "ca-later", c(1).value()), c(4));
    let born_and_closed_later = closed_at(&make_node(&artifact, "ca-young", c(3).value()), c(5));
    let mut set = make_changeset(
        scope.clone(),
        vec![
            open.clone(),
            closed_at_since.clone(),
            closed_later.clone(),
            born_and_closed_later.clone(),
        ],
    );
    let kept_edge = contract_contains(
        scope.clone(),
        open.core.id.clone(),
        closed_later.core.id.clone(),
        c(1),
    );
    let gone_edge = edge_closed_at(
        &contract_contains(
            scope.clone(),
            closed_later.core.id.clone(),
            open.core.id.clone(),
            c(1),
        ),
        c(4),
    );
    set.edges = vec![kept_edge, gone_edge.clone()];
    store.apply(set).await.expect("seed");
    let elsewhere = ArtifactRef::new("github.com/other/repo", "main").expect("ref");
    let other = Scope::Artifact(elsewhere.clone());
    let stranger = closed_at(&make_node(&elsewhere, "ca-other", c(1).value()), c(6));
    store
        .apply(make_changeset(other.clone(), vec![stranger]))
        .await
        .expect("other scope");

    let nodes = |since: Snapshot| {
        let store = &store;
        let scope = scope.clone();
        async move {
            let mut ids: Vec<NodeId> = store
                .nodes(NodeQuery {
                    scope: Some(scope),
                    snapshot: Some(SnapshotPredicate::ClosedAfter(since)),
                    ..Default::default()
                })
                .map(|row| row.expect("node").core.id)
                .collect()
                .await;
            ids.sort();
            ids
        }
    };
    let mut want = vec![
        closed_later.core.id.clone(),
        born_and_closed_later.core.id.clone(),
    ];
    want.sort();
    assert_eq!(nodes(c(2)).await, want, "closed strictly after c2 only");
    assert_eq!(
        nodes(c(4)).await,
        vec![born_and_closed_later.core.id.clone()],
        "a close AT the point is not after it"
    );
    assert!(nodes(c(5)).await.is_empty(), "nothing closed after c5 here");
    let mut all = vec![
        closed_at_since.core.id.clone(),
        closed_later.core.id.clone(),
        born_and_closed_later.core.id.clone(),
    ];
    all.sort();
    assert_eq!(nodes(Snapshot::new(0)).await, all, "never an open row");

    let edges: Vec<(NodeId, NodeId)> = store
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::ClosedAfter(c(2))),
            ..Default::default()
        })
        .map(|row| {
            let e = row.expect("edge");
            (e.from, e.to)
        })
        .collect()
        .await;
    assert_eq!(edges, vec![(gone_edge.from, gone_edge.to)], "edges alike");
}

/// A well-formed submitted enrichment at `pass`.
fn contract_enrichment(pass: u32, summary: &str) -> Enrichment {
    Enrichment {
        algo_provenance: "summarize@0.1.0".into(),
        algo_version: "v1".into(),
        review_due: false,
        last_reviewed_at: None,
        review_pass: pass,
        status: EnrichmentStatus::Enriched,
        summary: summary.to_string(),
    }
}

/// A structural `contains` edge (relation-kind-less by family contract).
fn contract_contains(scope: Scope, from: NodeId, to: NodeId, version: Snapshot) -> Edge {
    Edge {
        from,
        to,
        edge_family: EdgeFamily::Contains,
        relation_kind: None,
        scope,
        algo_provenance: "structural@v1".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(version),
    }
}

/// The seeded parent + two contained children an `EnrichmentSubmit` grounds in.
struct EnrichmentFixture {
    scope: Scope,
    parent: Node,
    kids: Vec<Node>,
}

impl EnrichmentFixture {
    /// Seeds a parent with `kid_segments` contained children, all committed at
    /// v1 with distinct content (so per-node fingerprints differ).
    async fn seed(store: &dyn Storage, kid_segments: &[&str]) -> Self {
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let version = Snapshot::new(1);
        let mut parent = make_node(&artifact, "parent", 1);
        parent.core.content = Some("parent body".to_string());
        let kids = kid_segments
            .iter()
            .map(|segment| {
                let mut kid = make_node(&artifact, segment, 1);
                kid.core.content = Some(format!("{segment} body"));
                kid
            })
            .collect::<Vec<_>>();
        let edges = kids
            .iter()
            .map(|kid| {
                contract_contains(
                    scope.clone(),
                    parent.core.id.clone(),
                    kid.core.id.clone(),
                    version,
                )
            })
            .collect();
        let mut nodes = vec![parent.clone()];
        nodes.extend(kids.iter().cloned());
        store
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes,
                edges,
            })
            .await
            .expect("seed enrichment fixture");
        Self {
            scope,
            parent,
            kids,
        }
    }

    /// The expectation anchoring the current seeded state, with `prior` as the
    /// target's expected prior enrichment.
    fn expectation(&self, prior: Option<Enrichment>) -> CasExpectation {
        let children = self
            .kids
            .iter()
            .map(|kid| {
                (
                    kid.core.id.clone(),
                    EnrichmentChildAnchor {
                        expected_snapshot_start: kid.version.snapshot_start,
                        expected_content_hash: kid.core.content_fingerprint(),
                        expected_prior_enrichment: kid.enrichment.clone(),
                    },
                )
            })
            .collect();
        CasExpectation {
            node_id: self.parent.core.id.clone(),
            expected_snapshot_start: self.parent.version.snapshot_start,
            intent: CasIntent::EnrichmentSubmit {
                expected_content_fingerprint: self.parent.core.content_fingerprint(),
                expected_prior_enrichment: prior,
                children,
                dependencies: BTreeMap::new(),
            },
        }
    }

    /// The in-place submit batch carrying `enrichment` on the target.
    fn submit(&self, enrichment: Enrichment) -> ChangeSet {
        let mut node = self.parent.clone();
        node.enrichment = Some(enrichment);
        make_changeset(self.scope.clone(), vec![node])
    }
}

/// The refusal must carry the typed cause a caller routes on — a bare
/// variant match would pass an adapter that swapped a stale-anchor drift for a
/// malformed-request refusal, which a retrying caller handles oppositely.
fn assert_cas_drift(err: StorageError, want: CasDriftCause, what: &str) {
    assert!(
        matches!(err, StorageError::CasDrift { cause, .. } if cause == want),
        "{what} must be CasDrift with cause {want:?}, got {err:?}"
    );
}

/// PORT invariant (E4C-1B1E unit A): a well-anchored enrichment submit lands IN
/// PLACE — the target's `snapshot_start` is unchanged, NO window is closed or
/// advanced, and only the enrichment changes. It fills a row with no summary
/// yet; a second summary on that version is refused.
async fn enrichment_submit_lands_in_place_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let fixture = EnrichmentFixture::seed(store, &["kid-a", "kid-b"]).await;

    let submitted = contract_enrichment(1, "grounded parent summary");
    let report = store
        .apply_cas(fixture.submit(submitted.clone()), fixture.expectation(None))
        .await
        .expect("well-anchored enrichment submit lands");
    assert_eq!(
        report.windows_closed, 0,
        "an in-place enrichment submit advances no window"
    );

    let head = store
        .get_node(&fixture.scope, &fixture.parent.core.id)
        .await
        .expect("HEAD after submit");
    assert_eq!(head.enrichment, Some(submitted.clone()));
    assert_eq!(
        head.version.snapshot_start, fixture.parent.version.snapshot_start,
        "lineage is untouched by an in-place submit"
    );
    assert_eq!(
        head.version.snapshot_end, None,
        "the target row stays open at HEAD"
    );
    assert_eq!(
        head.core.content, fixture.parent.core.content,
        "only enrichment changed"
    );

    // A SECOND submit from the SAME stale (None) prior anchor is drift — the
    // in-place write left `snapshot_start` untouched, so exact prior enrichment
    // is the only thing that can serialize competing submitters.
    let err = store
        .apply_cas(
            fixture.submit(contract_enrichment(1, "second writer")),
            fixture.expectation(None),
        )
        .await
        .expect_err("a replayed stale-prior submit must fail loud");
    assert_cas_drift(
        err,
        CasDriftCause::AnchorDrift,
        "stale prior-enrichment submit",
    );
    let head = store
        .get_node(&fixture.scope, &fixture.parent.core.id)
        .await
        .expect("HEAD after reject");
    assert_eq!(
        head.enrichment,
        Some(submitted),
        "the rejected submit wrote nothing"
    );

    // A fresh-read second summary is refused too: a version holds one summary.
    let err = store
        .apply_cas(
            fixture.submit(contract_enrichment(2, "re-reviewed parent summary")),
            fixture.expectation(Some(contract_enrichment(1, "grounded parent summary"))),
        )
        .await
        .expect_err("a second summary on one version must fail loud");
    assert_cas_drift(
        err,
        CasDriftCause::MalformedIntent,
        "fresh-read second summary",
    );
    let head = store
        .get_node(&fixture.scope, &fixture.parent.core.id)
        .await
        .expect("HEAD after the refused second summary");
    assert_eq!(
        head.enrichment,
        Some(contract_enrichment(1, "grounded parent summary")),
        "the first summary survives"
    );
}

/// PORT invariant: the target's `content_fingerprint` and EXACT prior enrichment
/// are both anchors — a same-version in-place content re-apply or a competing
/// summary is drift with zero writes.
async fn enrichment_submit_rejects_target_drift_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    // Target lineage drift: the caller anchored v1, but the stored target
    // advanced to v2 before its submit. The stale v1 payload passes the closed
    // batch vocabulary then fails only at the transactional target gate.
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let fixture = EnrichmentFixture::seed(store, &["kid-a"]).await;
    let mut advanced_target = fixture.parent.clone();
    advanced_target.version = SnapshotWindow::open(Snapshot::new(2));
    store
        .apply(make_changeset(fixture.scope.clone(), vec![advanced_target]))
        .await
        .expect("target re-ingest to v2");
    let err = store
        .apply_cas(
            fixture.submit(contract_enrichment(1, "stale v1 summary")),
            fixture.expectation(None),
        )
        .await
        .expect_err("stale target version anchor must fail loud");
    assert_cas_drift(
        err,
        CasDriftCause::AnchorDrift,
        "target version_start drift",
    );
    let head = store
        .get_node(&fixture.scope, &fixture.parent.core.id)
        .await
        .expect("HEAD after stale target reject");
    assert_eq!(head.version.snapshot_start, Snapshot::new(2));
    assert_eq!(
        head.enrichment, None,
        "the rejected stale submit wrote nothing"
    );

    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let fixture = EnrichmentFixture::seed(store, &["kid-a"]).await;

    // Prior-enrichment drift: the anchor claims a prior ineligible record that
    // never landed. (A claimed prior summary is refused before the anchor is
    // read: a version holds one summary.)
    let never_landed = Enrichment {
        status: EnrichmentStatus::EnrichmentIneligible,
        review_pass: 0,
        ..contract_enrichment(0, "")
    };
    let err = store
        .apply_cas(
            fixture.submit(contract_enrichment(1, "s")),
            fixture.expectation(Some(never_landed)),
        )
        .await
        .expect_err("prior-enrichment drift must fail loud");
    assert_cas_drift(err, CasDriftCause::AnchorDrift, "prior-enrichment drift");

    // Fingerprint drift: a same-`snapshot_start` in-place content re-apply the
    // lineage anchor cannot see.
    let mut rewritten = fixture.parent.clone();
    rewritten.core.content = Some("parent body, rewritten in place".to_string());
    store
        .apply(make_changeset(fixture.scope.clone(), vec![rewritten]))
        .await
        .expect("same-version in-place content re-apply");
    let err = store
        .apply_cas(
            fixture.submit(contract_enrichment(1, "s")),
            fixture.expectation(None),
        )
        .await
        .expect_err("target content_fingerprint drift must fail loud");
    assert_cas_drift(
        err,
        CasDriftCause::AnchorDrift,
        "target content_fingerprint drift",
    );

    let head = store
        .get_node(&fixture.scope, &fixture.parent.core.id)
        .await
        .expect("HEAD after rejects");
    assert_eq!(
        head.enrichment, None,
        "no rejected submit wrote an enrichment"
    );
}

/// PORT invariant: a caller payload whose fingerprint differs from its own
/// `EnrichmentSubmit` anchor rejects before a transaction opens; this is distinct
/// from the stored-row fingerprint drift above and writes no enrichment.
async fn enrichment_submit_rejects_payload_anchor_mismatch_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let fixture = EnrichmentFixture::seed(store, &["kid-a"]).await;
    let mut payload = fixture.submit(contract_enrichment(1, "mismatched payload"));
    payload.nodes[0].core.content = Some("caller-mutated content".to_string());

    let err = store
        .apply_cas(payload, fixture.expectation(None))
        .await
        .expect_err("payload fingerprint mismatch must reject before the CAS gate");
    assert_cas_drift(
        err,
        CasDriftCause::MalformedIntent,
        "payload-vs-anchor fingerprint mismatch",
    );
    let head = store
        .get_node(&fixture.scope, &fixture.parent.core.id)
        .await
        .expect("HEAD after payload reject");
    assert_eq!(head.enrichment, None, "the rejected payload wrote nothing");
    assert_eq!(
        head.core.content, fixture.parent.core.content,
        "the rejected payload did not mutate stored content"
    );
}

/// PORT invariant: each anchored child is re-checked on version, content hash,
/// and prior enrichment — the grounding evidence must still be exactly what the
/// summary quoted.
async fn enrichment_submit_rejects_child_anchor_drift_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    // (a) child re-ingested forward → version drift.
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let fixture = EnrichmentFixture::seed(store, &["kid-a", "kid-b"]).await;
    let mut advanced = fixture.kids[0].clone();
    advanced.version = SnapshotWindow::open(Snapshot::new(2));
    store
        .apply(make_changeset(fixture.scope.clone(), vec![advanced]))
        .await
        .expect("child re-ingest to v2");
    let err = store
        .apply_cas(
            fixture.submit(contract_enrichment(1, "s")),
            fixture.expectation(None),
        )
        .await
        .expect_err("child version drift must fail loud");
    assert_cas_drift(err, CasDriftCause::AnchorDrift, "child version_start drift");

    // (b) child content rewritten in place → child content_hash drift.
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let fixture = EnrichmentFixture::seed(store, &["kid-a", "kid-b"]).await;
    let mut rewritten = fixture.kids[1].clone();
    rewritten.core.content = Some("kid-b body, rewritten".to_string());
    store
        .apply(make_changeset(fixture.scope.clone(), vec![rewritten]))
        .await
        .expect("child in-place content rewrite");
    let err = store
        .apply_cas(
            fixture.submit(contract_enrichment(1, "s")),
            fixture.expectation(None),
        )
        .await
        .expect_err("child content_hash drift must fail loud");
    assert_cas_drift(err, CasDriftCause::AnchorDrift, "child content_hash drift");

    // (c) child re-summarized concurrently → child prior-enrichment drift.
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let fixture = EnrichmentFixture::seed(store, &["kid-a", "kid-b"]).await;
    let mut child_expectation = fixture.expectation(None);
    if let CasIntent::EnrichmentSubmit { children, .. } = &mut child_expectation.intent {
        children
            .get_mut(&fixture.kids[0].core.id)
            .expect("anchored child")
            .expected_prior_enrichment = Some(contract_enrichment(1, "a child summary"));
    }
    let err = store
        .apply_cas(
            fixture.submit(contract_enrichment(1, "s")),
            child_expectation,
        )
        .await
        .expect_err("child prior-enrichment drift must fail loud");
    assert_cas_drift(
        err,
        CasDriftCause::AnchorDrift,
        "child prior-enrichment drift",
    );
    let head = store
        .get_node(&fixture.scope, &fixture.parent.core.id)
        .await
        .expect("HEAD after reject");
    assert_eq!(head.enrichment, None, "the rejected submit wrote nothing");
}

/// PORT invariant: the live `contains` frontier must be SET-EQUAL to the anchor
/// keys — an added, removed, or replaced child is drift, and the reject never
/// enumerates the unexpected live ids.
async fn enrichment_submit_rejects_child_set_drift_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    // ADDED: a third child appeared after the caller's grounding read.
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let fixture = EnrichmentFixture::seed(store, &["kid-a", "kid-b"]).await;
    let artifact = test_artifact();
    let mut extra = make_node(&artifact, "kid-c", 1);
    extra.core.content = Some("kid-c body".to_string());
    store
        .apply(ChangeSet {
            scope: fixture.scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![extra.clone()],
            edges: vec![contract_contains(
                fixture.scope.clone(),
                fixture.parent.core.id.clone(),
                extra.core.id.clone(),
                Snapshot::new(1),
            )],
        })
        .await
        .expect("add a third contained child");
    let err = store
        .apply_cas(
            fixture.submit(contract_enrichment(1, "s")),
            fixture.expectation(None),
        )
        .await
        .expect_err("an added child must fail loud");
    let StorageError::CasDrift {
        detail,
        cause: CasDriftCause::AnchorDrift,
        ..
    } = &err
    else {
        panic!("added-child drift must be an AnchorDrift CasDrift, got {err:?}");
    };
    assert!(
        !detail.contains(extra.core.id.as_str()),
        "the drift detail must not enumerate unexpected live child ids: {detail}"
    );

    // REMOVED: an anchor names a child that is not contained at all.
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let fixture = EnrichmentFixture::seed(store, &["kid-a", "kid-b"]).await;
    let mut removed = fixture.expectation(None);
    if let CasIntent::EnrichmentSubmit { children, .. } = &mut removed.intent {
        children.remove(&fixture.kids[1].core.id);
    }
    let err = store
        .apply_cas(fixture.submit(contract_enrichment(1, "s")), removed)
        .await
        .expect_err("an unanchored live child must fail loud");
    assert_cas_drift(err, CasDriftCause::AnchorDrift, "unanchored live child");

    // REPLACED: same anchor COUNT, different membership.
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let fixture = EnrichmentFixture::seed(store, &["kid-a", "kid-b"]).await;
    let mut replaced = fixture.expectation(None);
    let ghost = NodeIdBuilder::new(&test_artifact())
        .segment("ghost")
        .build();
    if let CasIntent::EnrichmentSubmit { children, .. } = &mut replaced.intent {
        let anchor = children
            .remove(&fixture.kids[1].core.id)
            .expect("anchored child");
        children.insert(ghost, anchor);
    }
    let err = store
        .apply_cas(fixture.submit(contract_enrichment(1, "s")), replaced)
        .await
        .expect_err("a replaced child set must fail loud");
    assert_cas_drift(err, CasDriftCause::AnchorDrift, "replaced child set");
    let head = store
        .get_node(&fixture.scope, &fixture.parent.core.id)
        .await
        .expect("HEAD after reject");
    assert_eq!(head.enrichment, None, "the rejected submit wrote nothing");
}

/// PORT invariant: an absent (evicted/never-ingested) target or anchored child is
/// drift, never a resurrection.
async fn enrichment_submit_rejects_absent_target_or_child_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    // Target absent: nothing seeded at all.
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let mut orphan = make_node(&artifact, "parent", 1);
    orphan.core.content = Some("parent body".to_string());
    let fingerprint = orphan.core.content_fingerprint();
    let mut submitted = orphan.clone();
    submitted.enrichment = Some(contract_enrichment(1, "s"));
    let err = store
        .apply_cas(
            make_changeset(scope.clone(), vec![submitted]),
            CasExpectation {
                node_id: orphan.core.id.clone(),
                expected_snapshot_start: Snapshot::new(1),
                intent: CasIntent::EnrichmentSubmit {
                    expected_content_fingerprint: fingerprint,
                    expected_prior_enrichment: None,
                    children: BTreeMap::new(),
                    dependencies: BTreeMap::new(),
                },
            },
        )
        .await
        .expect_err("an absent target must fail loud");
    assert_cas_drift(err, CasDriftCause::TargetAbsent, "absent target");

    // Child anchored but its node row was never ingested (the containment edge
    // exists, the node does not) — the anchored-child read must still reject.
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let fixture = EnrichmentFixture::seed(store, &["kid-a"]).await;
    let phantom = NodeIdBuilder::new(&test_artifact())
        .segment("phantom")
        .build();
    store
        .apply(ChangeSet {
            scope: fixture.scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: Vec::new(),
            edges: vec![contract_contains(
                fixture.scope.clone(),
                fixture.parent.core.id.clone(),
                phantom.clone(),
                Snapshot::new(1),
            )],
        })
        .await
        .expect("contain a node that has no row");
    let mut expectation = fixture.expectation(None);
    if let CasIntent::EnrichmentSubmit { children, .. } = &mut expectation.intent {
        children.insert(
            phantom,
            EnrichmentChildAnchor {
                expected_snapshot_start: Snapshot::new(1),
                expected_content_hash: HashHex::parse(REGION_HEX).expect("hex"),
                expected_prior_enrichment: None,
            },
        );
    }
    let err = store
        .apply_cas(fixture.submit(contract_enrichment(1, "s")), expectation)
        .await
        .expect_err("an anchored child with no open row must fail loud");
    assert_cas_drift(
        err,
        CasDriftCause::TargetAbsent,
        "anchored child with no open row",
    );
}

/// PORT invariant: the batch vocabulary is closed — artifact-scoped, edge-free,
/// eviction-free, exactly one open target IN PLACE, and an `Enriched`,
/// non-`review_due` enrichment. Every violation rejects before any write.
async fn enrichment_submit_rejects_payload_shape_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let fixture = EnrichmentFixture::seed(store, &["kid-a"]).await;

    // Edge-bearing batch.
    let mut with_edge = fixture.submit(contract_enrichment(1, "s"));
    with_edge.edges = vec![contract_contains(
        fixture.scope.clone(),
        fixture.parent.core.id.clone(),
        fixture.kids[0].core.id.clone(),
        Snapshot::new(2),
    )];
    let err = store
        .apply_cas(with_edge, fixture.expectation(None))
        .await
        .expect_err("an edge-bearing submit must fail loud");
    assert_cas_drift(err, CasDriftCause::MalformedIntent, "edge-bearing submit");

    // Eviction-bearing batch.
    let mut with_evict = fixture.submit(contract_enrichment(1, "s"));
    with_evict.evict_file_paths = vec!["src/lib.rs".into()];
    let err = store
        .apply_cas(with_evict, fixture.expectation(None))
        .await
        .expect_err("an eviction-bearing submit must fail loud");
    assert_cas_drift(
        err,
        CasDriftCause::MalformedIntent,
        "eviction-bearing submit",
    );

    // Extra node in the batch.
    let mut extra = fixture.submit(contract_enrichment(1, "s"));
    extra.nodes.push(fixture.kids[0].clone());
    let err = store
        .apply_cas(extra, fixture.expectation(None))
        .await
        .expect_err("a multi-node submit must fail loud");
    assert_cas_drift(err, CasDriftCause::MalformedIntent, "multi-node submit");

    // Lineage-advancing payload (a submit writes IN PLACE only).
    let mut advanced = fixture.parent.clone();
    advanced.version = SnapshotWindow::open(Snapshot::new(2));
    advanced.enrichment = Some(contract_enrichment(1, "s"));
    let err = store
        .apply_cas(
            make_changeset(fixture.scope.clone(), vec![advanced]),
            fixture.expectation(None),
        )
        .await
        .expect_err("a lineage-advancing submit must fail loud");
    assert_cas_drift(
        err,
        CasDriftCause::MalformedIntent,
        "lineage-advancing submit",
    );

    // Missing enrichment.
    let err = store
        .apply_cas(
            make_changeset(fixture.scope.clone(), vec![fixture.parent.clone()]),
            fixture.expectation(None),
        )
        .await
        .expect_err("an enrichment-less submit must fail loud");
    assert_cas_drift(
        err,
        CasDriftCause::MalformedIntent,
        "enrichment-less submit",
    );

    // review_due = true (a completed pass cannot declare itself stale).
    let mut stale = contract_enrichment(1, "s");
    stale.review_due = true;
    let err = store
        .apply_cas(fixture.submit(stale), fixture.expectation(None))
        .await
        .expect_err("a review_due submit must fail loud");
    assert_cas_drift(err, CasDriftCause::MalformedIntent, "review_due submit");

    // Ineligible status is not a submit.
    let mut ineligible = contract_enrichment(1, "");
    ineligible.status = EnrichmentStatus::EnrichmentIneligible;
    let err = store
        .apply_cas(fixture.submit(ineligible), fixture.expectation(None))
        .await
        .expect_err("an ineligible-status submit must fail loud");
    assert_cas_drift(
        err,
        CasDriftCause::MalformedIntent,
        "ineligible-status submit",
    );

    let head = store
        .get_node(&fixture.scope, &fixture.parent.core.id)
        .await
        .expect("HEAD after rejects");
    assert_eq!(head.enrichment, None, "no rejected submit wrote anything");
}

/// PORT invariant: a version holds one summary. Against no prior, only
/// `review_pass` 1 lands; against a prior accepted summary every submit is
/// refused, whatever its pass, and the first summary stays.
async fn enrichment_submit_lands_one_summary_per_version_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let fixture = EnrichmentFixture::seed(store, &["kid-a"]).await;

    for pass in [0_u32, 2, 7] {
        let err = store
            .apply_cas(
                fixture.submit(contract_enrichment(pass, "s")),
                fixture.expectation(None),
            )
            .await
            .expect_err("only pass 1 may land on no prior");
        assert_cas_drift(
            err,
            CasDriftCause::MalformedIntent,
            &format!("review_pass {pass} against prior None"),
        );
    }
    store
        .apply_cas(
            fixture.submit(contract_enrichment(1, "first pass")),
            fixture.expectation(None),
        )
        .await
        .expect("prior None + 1 lands");

    let prior = contract_enrichment(1, "first pass");
    for pass in [1_u32, 2, 3, u32::MAX] {
        let err = store
            .apply_cas(
                fixture.submit(contract_enrichment(pass, "s")),
                fixture.expectation(Some(prior.clone())),
            )
            .await
            .expect_err("a second summary on one version must fail loud");
        assert_cas_drift(
            err,
            CasDriftCause::MalformedIntent,
            &format!("review_pass {pass} against a prior summary"),
        );
    }

    // A racer that read no summary before the first one landed is refused by
    // the prior-enrichment anchor inside the transaction.
    let err = store
        .apply_cas(
            fixture.submit(contract_enrichment(1, "racer")),
            fixture.expectation(None),
        )
        .await
        .expect_err("a racer from a stale read must fail loud");
    assert_cas_drift(
        err,
        CasDriftCause::AnchorDrift,
        "racer against a landed summary",
    );

    // Saturated ineligible prior: one past its pass does not exist, so nothing
    // may land and the pass never wraps.
    let saturated = Enrichment {
        status: EnrichmentStatus::EnrichmentIneligible,
        ..contract_enrichment(u32::MAX, "")
    };
    let err = store
        .apply_cas(
            fixture.submit(contract_enrichment(u32::MAX, "s")),
            fixture.expectation(Some(saturated)),
        )
        .await
        .expect_err("a saturated review_pass must fail loud, never wrap");
    assert_cas_drift(err, CasDriftCause::MalformedIntent, "saturated review_pass");

    let head = store
        .get_node(&fixture.scope, &fixture.parent.core.id)
        .await
        .expect("HEAD after rejects");
    assert_eq!(
        head.enrichment,
        Some(prior),
        "only the first summary landed"
    );
    assert_eq!(
        head.version.snapshot_start, fixture.parent.version.snapshot_start,
        "no refusal opened a new version"
    );
}

/// PORT invariant: a summary carried onto a version is marked `review_due`, and
/// it is a placeholder. Exactly one submit one past its pass replaces it; then
/// the version holds its own summary and every further submit is refused, a
/// racer from the carried read too.
async fn enrichment_submit_replaces_a_carried_summary_once_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let fixture = EnrichmentFixture::seed(store, &["kid-a"]).await;
    let carried = Enrichment {
        review_due: true,
        ..contract_enrichment(1, "carried summary")
    };
    let mut parent = fixture.parent.clone();
    parent.enrichment = Some(carried.clone());
    store
        .apply(make_changeset(fixture.scope.clone(), vec![parent]))
        .await
        .expect("seed the carried summary");

    for pass in [1_u32, 3] {
        let err = store
            .apply_cas(
                fixture.submit(contract_enrichment(pass, "s")),
                fixture.expectation(Some(carried.clone())),
            )
            .await
            .expect_err("only one past the carried pass may land");
        assert_cas_drift(
            err,
            CasDriftCause::MalformedIntent,
            &format!("review_pass {pass} against a carried pass 1"),
        );
    }
    let own = contract_enrichment(2, "the version's own summary");
    store
        .apply_cas(
            fixture.submit(own.clone()),
            fixture.expectation(Some(carried.clone())),
        )
        .await
        .expect("a carried summary takes one new summary");

    let err = store
        .apply_cas(
            fixture.submit(contract_enrichment(2, "racer")),
            fixture.expectation(Some(carried)),
        )
        .await
        .expect_err("a racer from the carried read must fail loud");
    assert_cas_drift(
        err,
        CasDriftCause::AnchorDrift,
        "racer against the replaced carried summary",
    );
    let err = store
        .apply_cas(
            fixture.submit(contract_enrichment(3, "s")),
            fixture.expectation(Some(own.clone())),
        )
        .await
        .expect_err("a second summary on one version must fail loud");
    assert_cas_drift(
        err,
        CasDriftCause::MalformedIntent,
        "a second summary after the carried one was replaced",
    );

    let head = store
        .get_node(&fixture.scope, &fixture.parent.core.id)
        .await
        .expect("HEAD after the replacement");
    assert_eq!(
        head.enrichment,
        Some(own),
        "only the one new summary landed"
    );
    assert_eq!(
        head.version.snapshot_start, fixture.parent.version.snapshot_start,
        "the replacement wrote in place"
    );
}

/// PORT invariant: a submit payload carrying a GDD working-band stamp on EITHER
/// window end is a CLOBBER, and every backend must refuse it through the port's
/// shared VOCABULARY — the typed variant, the marker, the remedy, and the
/// colliding bound at its exact snapshot.
///
/// What this case decides is the bound IDENTITY and the exact snapshot, on each
/// backend. It does NOT decide SPELLING: the needle is built from
/// [`WindowBound`], so a backend hand-writing the same bytes renders an
/// identical detail and passes here. Spelling is pinned in the port's own
/// vocabulary test, and the one-source property is a fact about the SOURCE TREE
/// rather than about this assertion — held by this crate's source scan
/// `clobber_details_take_their_bound_label_from_the_port`.
///
/// The surrounding sentence stays the adapter's, under ONE constraint asserted
/// below: the bound that did NOT collide is absent from the detail, since a
/// refusal naming both sends its reader to a column that is fine. Rewording for
/// a clearer diagnostic is free inside that limit.
///
/// The state is the real race: a GDD session advanced the target into the
/// working band between the agent's pinned read and its submit, so the pinned
/// row is the committed row now CLOSED at the working snapshot, and the submit
/// resubmits it verbatim. The submitter holds no session authority, so a
/// remedy-free [`StorageError::WorkingBandApply`] leaves it nothing to do and
/// reaches it as an untagged catch-all — the refusal must be
/// [`StorageError::CasDrift`] carrying the port's [`REMEDY_MARKER`] tail and
/// [`ClobberRemedy::EnrichmentSubmit`]. Asserted through the PORT constants, so
/// a reworded remedy moves both backends together and a divergent spelling
/// cannot pass.
///
/// The refusal is decided by the PAYLOAD, ahead of any row read, so an adapter
/// that does not back the working band still reaches the identical state by
/// constructing the row the race produces; the band snapshot comes from a real
/// `advance_working` wherever the capability exists.
async fn enrichment_submit_working_stamped_payload_is_a_clobber_casdrift_through_the_port<
    S,
    F,
    Fut,
>(
    mk: &F,
) where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let committed = Snapshot::committed(1).expect("committed(1)");

    let seed = make_located_node(&artifact, "wsp-target", committed.value(), REGION_HEX);
    let id = seed.core.id.clone();
    let expected_content_fingerprint = seed.core.content_fingerprint();
    store
        .apply(make_changeset(scope.clone(), vec![seed.clone()]))
        .await
        .expect("seed the committed submit target");

    let working = match store
        .advance_working(WorkingAdvance {
            node: make_located_node(&artifact, "wsp-target", 0, REGION_HEX),
            expected_snapshot: committed,
            expected_region_hash: HashHex::parse(REGION_HEX).expect("hex"),
        })
        .await
    {
        Ok(report) => report.new_snapshot,
        Err(StorageError::WorkingAdvanceUnsupported) => {
            Snapshot::working(1, 1).expect("working(1,1)")
        }
        Err(other) => panic!("unexpected advance_working error: {other}"),
    };
    assert!(
        working.is_working(),
        "the session band must be a working snapshot, got {working:?}"
    );

    // The agent's pinned read, through the production reader. Where the session
    // really landed, the committed row it returns is already closed at
    // `working`; where it could not, the same window is stated explicitly, so
    // the payload under test is byte-identical on both backends.
    let page = store
        .nodes_page(
            NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::at(committed)),
                ..Default::default()
            },
            NonZeroU32::new(16).expect("non-zero"),
            None,
        )
        .await
        .expect("pinned read");
    let mut pinned = page
        .items
        .into_iter()
        .find(|node| node.core.id == id && !node.version.snapshot_start.is_working())
        .expect("the pinned committed row still resolves");
    assert!(
        pinned.version.snapshot_end.is_none() || pinned.version.snapshot_end == Some(working),
        "a closed pinned row must close exactly at the session's working snapshot, got {:?}",
        pinned.version.snapshot_end
    );
    pinned.version = SnapshotWindow::open(committed)
        .close(working)
        .expect("the working close is forward of the committed start");
    pinned.enrichment = Some(contract_enrichment(1, "a grounded summary"));

    let err = store
        .apply_cas(
            make_changeset(scope.clone(), vec![pinned]),
            CasExpectation {
                node_id: id.clone(),
                expected_snapshot_start: committed,
                intent: CasIntent::EnrichmentSubmit {
                    expected_content_fingerprint,
                    expected_prior_enrichment: None,
                    children: BTreeMap::new(),
                    dependencies: BTreeMap::new(),
                },
            },
        )
        .await
        .expect_err("a working-stamped submit payload must fail loud");

    let StorageError::CasDrift {
        id: ref drifted,
        cause,
        ref detail,
    } = err
    else {
        panic!("the clobber producer's typed CasDrift, got {err:?}");
    };
    assert_eq!(drifted, &id, "the refusal names the submit target");
    assert_eq!(
        cause,
        CasDriftCause::WorkingBandClobber {
            remedy: ClobberRemedy::EnrichmentSubmit
        },
        "the clobber is typed by cause, remedy included, got {err:?}"
    );
    assert!(
        detail.contains(REMEDY_MARKER),
        "the refusal carries the port remedy marker, got {detail}"
    );
    assert!(
        detail.contains(&ClobberRemedy::EnrichmentSubmit.to_string()),
        "the refusal carries the EnrichmentSubmit remedy, got {detail}"
    );
    assert!(
        names_bound(detail, WindowBound::End, working),
        "the refusal names the END that collided at its exact snapshot, got {detail}"
    );
    assert!(
        !detail.contains(&WindowBound::Start.to_string()),
        "the bound that did not collide must not be named, got {detail}"
    );
}

/// True when `detail` names `bound` immediately followed by exactly `snapshot`.
///
/// A bare `contains` gets the NUMBER wrong: `1000001` sits inside `21000001`,
/// so a refusal naming a different row would satisfy it. The byte after the
/// value is therefore required to be a non-digit.
///
/// The LABEL is taken from [`WindowBound`] so the needle follows the port when
/// the port is reworded. That makes this a check of bound IDENTITY, not of
/// spelling: a backend rendering the same bytes by hand matches too.
fn names_bound(detail: &str, bound: WindowBound, snapshot: Snapshot) -> bool {
    let needle = format!("{bound} {}", snapshot.value());
    detail.match_indices(&needle).any(|(at, _)| {
        detail[at + needle.len()..]
            .chars()
            .next()
            .is_none_or(|next| !next.is_ascii_digit())
    })
}

fn contract_concept_node(segment: &str, version: Snapshot) -> Node {
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(&corpus_concept_namespace())
                .segment(segment)
                .build(),
            scope: Scope::Corpus,
            kind: "concept.Concept".into(),
            name: segment.into(),
            locator: None,
            content: Some(format!("grounded {segment}")),
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(version),
        enrichment: None,
        position: None,
    }
}

fn contract_expresses(scope: Scope, from: NodeId, to: NodeId, version: Snapshot) -> Edge {
    Edge {
        from,
        to,
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("expresses".into()),
        scope,
        algo_provenance: "human-curated".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(version),
    }
}

fn concept_mutation_expectation(
    id: &NodeId,
    version: Snapshot,
    aliases: BTreeSet<NodeId>,
    retire: bool,
) -> CasExpectation {
    let mut anchors = BTreeMap::new();
    anchors.insert(
        id.clone(),
        ConceptMutationAnchor {
            expected_snapshot_start: version,
            expected_aliases: aliases,
        },
    );
    CasExpectation {
        node_id: id.clone(),
        expected_snapshot_start: version,
        intent: CasIntent::ConceptMutation {
            anchors,
            retirements: retire.then(|| id.clone()).into_iter().collect(),
            mint: None,
        },
    }
}

fn concept_mutation_multi_expectation(
    gated_id: &NodeId,
    entries: Vec<(NodeId, Snapshot, BTreeSet<NodeId>)>,
    retirements: BTreeSet<NodeId>,
) -> CasExpectation {
    let expected_snapshot_start = entries
        .iter()
        .find_map(|(id, version, _)| (id == gated_id).then_some(*version))
        .expect("gated concept must be anchored");
    let anchors = entries
        .into_iter()
        .map(|(id, expected_snapshot_start, expected_aliases)| {
            (
                id,
                ConceptMutationAnchor {
                    expected_snapshot_start,
                    expected_aliases,
                },
            )
        })
        .collect();
    CasExpectation {
        node_id: gated_id.clone(),
        expected_snapshot_start,
        intent: CasIntent::ConceptMutation {
            anchors,
            retirements,
            mint: None,
        },
    }
}

fn contract_alias_node(
    segment: &str,
    target: &NodeId,
    version: Snapshot,
    end: Option<Snapshot>,
) -> Node {
    let mut node = contract_concept_node(segment, version);
    node.core.kind = "concept.ConceptAlias".into();
    node.core.content = Some(target.as_str().to_string());
    node.version = SnapshotWindow {
        snapshot_start: version,
        snapshot_end: end,
    };
    node
}

fn contract_alias_edge(from: NodeId, to: NodeId, version: Snapshot, end: Option<Snapshot>) -> Edge {
    Edge {
        from,
        to,
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("alias-of".into()),
        scope: Scope::Corpus,
        algo_provenance: "concept-refine@v1".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow {
            snapshot_start: version,
            snapshot_end: end,
        },
    }
}

/// Concept-CAS port invariant: an artifact-scoped, edge-only `expresses`
/// submission gates an exact live corpus concept, and a later corpus retirement
/// sees that membership even when it lives under a DIFFERENT artifact scope.
/// The retirement fails as typed `CasDrift` with zero writes.
async fn concept_mutation_global_membership_blocks_retirement_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let version = Snapshot::committed(1).expect("c1");
    let close_at = Snapshot::committed(2).expect("c2");
    let concept = contract_concept_node("global-membership-target", version);
    let concept_id = concept.core.id.clone();
    store
        .apply(make_changeset(Scope::Corpus, vec![concept.clone()]))
        .await
        .expect("seed exact corpus concept");

    let other_artifact = ArtifactRef::new("github.com/me/other", "release").expect("artifact");
    let other_scope = Scope::Artifact(other_artifact.clone());
    let source = make_node(&other_artifact, "cross-artifact-member", version.value());
    store
        .apply(make_changeset(other_scope.clone(), vec![source.clone()]))
        .await
        .expect("seed source in another artifact");
    let edge = contract_expresses(
        other_scope.clone(),
        source.core.id.clone(),
        concept_id.clone(),
        version,
    );
    store
        .apply_cas(
            ChangeSet {
                scope: other_scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: Vec::new(),
                edges: vec![edge],
            },
            concept_mutation_expectation(&concept_id, version, BTreeSet::new(), false),
        )
        .await
        .expect("exact-target membership CAS lands");

    let mut close = concept;
    close.version = SnapshotWindow::open(version)
        .close(close_at)
        .expect("close concept");
    let err = store
        .apply_cas(
            make_changeset(Scope::Corpus, vec![close]),
            concept_mutation_expectation(&concept_id, version, BTreeSet::new(), true),
        )
        .await
        .expect_err("global live membership must block corpus retirement");
    assert!(
        matches!(err, StorageError::CasDrift { ref id, .. } if id == &concept_id),
        "global membership drift must be typed CasDrift naming the concept, got {err:?}"
    );
    assert!(
        store.get_node(&Scope::Corpus, &concept_id).await.is_ok(),
        "rejected retirement leaves the concept live"
    );
    let live_edges = store
        .edges(EdgeQuery {
            scope: Some(other_scope),
            ..Default::default()
        })
        .collect::<Vec<_>>()
        .await;
    assert_eq!(
        live_edges.len(),
        1,
        "rejected retirement leaves the cross-artifact membership live"
    );
}

/// Concept-CAS port invariant: alias inventory is set-equal, not count-only.
/// A stale empty inventory rejects with zero writes; the exact inventory then
/// permits one corpus batch to close the alias node/edge and retire the target.
async fn concept_mutation_alias_inventory_drift_rejects_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let version = Snapshot::committed(1).expect("c1");
    let close_at = Snapshot::committed(2).expect("c2");
    let concept = contract_concept_node("alias-inventory-target", version);
    let concept_id = concept.core.id.clone();
    let mut alias = contract_concept_node("alias-inventory-source", version);
    alias.core.kind = "concept.ConceptAlias".into();
    alias.core.content = Some(concept_id.as_str().to_string());
    let alias_id = alias.core.id.clone();
    let alias_edge = Edge {
        from: alias_id.clone(),
        to: concept_id.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("alias-of".into()),
        scope: Scope::Corpus,
        algo_provenance: "concept-refine@v1".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(version),
    };
    let mut seed = make_changeset(Scope::Corpus, vec![concept.clone(), alias.clone()]);
    seed.edges.push(alias_edge.clone());
    store.apply(seed).await.expect("seed concept + live alias");

    let mut close_concept = concept.clone();
    close_concept.version = SnapshotWindow::open(version)
        .close(close_at)
        .expect("close target");
    let stale = store
        .apply_cas(
            make_changeset(Scope::Corpus, vec![close_concept.clone()]),
            concept_mutation_expectation(&concept_id, version, BTreeSet::new(), true),
        )
        .await
        .expect_err("stale alias inventory must reject");
    assert!(
        matches!(stale, StorageError::CasDrift { .. }),
        "alias drift is typed CasDrift, got {stale:?}"
    );
    assert!(store.get_node(&Scope::Corpus, &concept_id).await.is_ok());
    assert!(store.get_node(&Scope::Corpus, &alias_id).await.is_ok());

    alias.version = SnapshotWindow::open(version)
        .close(close_at)
        .expect("close alias node");
    let mut close_alias_edge = alias_edge;
    close_alias_edge.version = SnapshotWindow::open(version)
        .close(close_at)
        .expect("close alias edge");
    let mut close_batch = make_changeset(Scope::Corpus, vec![close_concept, alias]);
    close_batch.edges.push(close_alias_edge);
    store
        .apply_cas(
            close_batch,
            concept_mutation_expectation(
                &concept_id,
                version,
                [alias_id.clone()].into_iter().collect(),
                true,
            ),
        )
        .await
        .expect("exact alias inventory permits coordinated close");
    assert!(
        matches!(
            store.get_node(&Scope::Corpus, &concept_id).await,
            Err(StorageError::NodeNotFound { .. })
        ),
        "retired target is absent at HEAD"
    );
    assert!(
        matches!(
            store.get_node(&Scope::Corpus, &alias_id).await,
            Err(StorageError::NodeNotFound { .. })
        ),
        "closed alias is absent at HEAD"
    );
}

async fn seed_alias_transition_fixture(
    store: &dyn Storage,
    version: Snapshot,
    suffix: &str,
) -> (Node, Node, Node, Edge) {
    let a = contract_concept_node(&format!("{suffix}-a"), version);
    let b = contract_concept_node(&format!("{suffix}-b"), version);
    let alias = contract_alias_node(&format!("{suffix}-x"), &a.core.id, version, None);
    let edge = contract_alias_edge(alias.core.id.clone(), a.core.id.clone(), version, None);
    let mut seed = make_changeset(Scope::Corpus, vec![a.clone(), b.clone(), alias.clone()]);
    seed.edges.push(edge.clone());
    store.apply(seed).await.expect("seed A/B + X->A");
    (a, b, alias, edge)
}

/// A retarget that opens `X→B` without closing the live `X→A` projection must
/// fail atomically; neither alias-node content nor the old projection changes.
async fn concept_mutation_unpaired_retarget_rejects_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let c1 = Snapshot::committed(1).expect("c1");
    let c2 = Snapshot::committed(2).expect("c2");
    let (a, b, alias, _) = seed_alias_transition_fixture(store, c1, "unpaired").await;
    let alias_id = alias.core.id.clone();
    let retarget = contract_alias_node("unpaired-x", &b.core.id, c2, None);
    let err = store
        .apply_cas(
            ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![retarget],
                edges: vec![contract_alias_edge(
                    alias_id.clone(),
                    b.core.id.clone(),
                    c2,
                    None,
                )],
            },
            concept_mutation_multi_expectation(
                &a.core.id,
                vec![
                    (
                        a.core.id.clone(),
                        c1,
                        [alias_id.clone()].into_iter().collect(),
                    ),
                    (b.core.id.clone(), c1, BTreeSet::new()),
                ],
                BTreeSet::new(),
            ),
        )
        .await
        .expect_err("unpaired X->B must not leave live X->A");
    assert!(
        matches!(err, StorageError::CasDrift { ref id, .. } if id == &alias_id),
        "unpaired retarget is typed CasDrift naming X, got {err:?}"
    );
    let head = store
        .get_node(&Scope::Corpus, &alias_id)
        .await
        .expect("old alias survives");
    assert_eq!(head.core.content.as_deref(), Some(a.core.id.as_str()));
    let live = store
        .edges(EdgeQuery {
            scope: Some(Scope::Corpus),
            ..Default::default()
        })
        .map(|row| row.expect("edge"))
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .filter(|edge| edge.from == alias_id && edge.relation_kind.as_deref() == Some("alias-of"))
        .collect::<Vec<_>>();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].to, a.core.id);
}

/// Replacing canonical A with alias A→B at A's SAME `snapshot_start` would
/// rewrite history in place. It must fail with A's concept row/history intact.
async fn concept_mutation_same_start_canonical_replacement_rejects_through_the_port<S, F, Fut>(
    mk: &F,
) where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let c1 = Snapshot::committed(1).expect("c1");
    let a = contract_concept_node("same-start-a", c1);
    let b = contract_concept_node("same-start-b", c1);
    store
        .apply(make_changeset(Scope::Corpus, vec![a.clone(), b.clone()]))
        .await
        .expect("seed canonical A/B");
    let mut replacement = contract_alias_node("same-start-a", &b.core.id, c1, None);
    replacement.core.id = a.core.id.clone();
    let err = store
        .apply_cas(
            ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![replacement],
                edges: vec![contract_alias_edge(
                    a.core.id.clone(),
                    b.core.id.clone(),
                    c1,
                    None,
                )],
            },
            concept_mutation_multi_expectation(
                &a.core.id,
                vec![
                    (a.core.id.clone(), c1, BTreeSet::new()),
                    (b.core.id.clone(), c1, BTreeSet::new()),
                ],
                [a.core.id.clone()].into_iter().collect(),
            ),
        )
        .await
        .expect_err("same-start canonical replacement must reject");
    assert!(
        matches!(err, StorageError::CasDrift { ref id, .. } if id == &a.core.id),
        "same-start replacement is typed CasDrift naming A, got {err:?}"
    );
    let head = store
        .get_node(&Scope::Corpus, &a.core.id)
        .await
        .expect("canonical history survives");
    assert_eq!(head.core.kind.as_str(), "concept.Concept");
    assert_eq!(head.version.snapshot_start, c1);
    assert!(
        store
            .edges(EdgeQuery {
                scope: Some(Scope::Corpus),
                ..Default::default()
            })
            .next()
            .await
            .is_none(),
        "rejected replacement writes no alias projection"
    );
}

/// Proper X:A→B retarget closes exact live X→A and opens one X→B while the
/// alias node advances with content equal to B's exact anchored id.
async fn concept_mutation_paired_retarget_succeeds_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let c1 = Snapshot::committed(1).expect("c1");
    let c2 = Snapshot::committed(2).expect("c2");
    let (a, b, alias, old_edge) = seed_alias_transition_fixture(store, c1, "paired").await;
    let alias_id = alias.core.id.clone();
    let mut close_old = old_edge;
    close_old.version = SnapshotWindow::open(c1).close(c2).expect("close old");
    store
        .apply_cas(
            ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![contract_alias_node("paired-x", &b.core.id, c2, None)],
                edges: vec![
                    close_old,
                    contract_alias_edge(alias_id.clone(), b.core.id.clone(), c2, None),
                ],
            },
            concept_mutation_multi_expectation(
                &a.core.id,
                vec![
                    (
                        a.core.id.clone(),
                        c1,
                        [alias_id.clone()].into_iter().collect(),
                    ),
                    (b.core.id.clone(), c1, BTreeSet::new()),
                ],
                BTreeSet::new(),
            ),
        )
        .await
        .expect("paired retarget lands");
    let head = store
        .get_node(&Scope::Corpus, &alias_id)
        .await
        .expect("retargeted alias");
    assert_eq!(head.core.content.as_deref(), Some(b.core.id.as_str()));
    assert_eq!(head.version.snapshot_start, c2);
    let live = store
        .edges(EdgeQuery {
            scope: Some(Scope::Corpus),
            ..Default::default()
        })
        .map(|row| row.expect("edge"))
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .filter(|edge| edge.from == alias_id && edge.relation_kind.as_deref() == Some("alias-of"))
        .collect::<Vec<_>>();
    assert_eq!(live.len(), 1, "exactly one live alias-of projection");
    assert_eq!(live[0].to, b.core.id);
}

/// Replacing canonical A and B with A→B and B→A aliases in one mutation would
/// create a same-batch alias cycle whose every target is simultaneously
/// retiring. The closed batch vocabulary rejects it before either history
/// changes.
async fn concept_mutation_same_batch_alias_cycle_rejects_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let c1 = Snapshot::committed(1).expect("c1");
    let c2 = Snapshot::committed(2).expect("c2");
    let a = contract_concept_node("cycle-a", c1);
    let b = contract_concept_node("cycle-b", c1);
    store
        .apply(make_changeset(Scope::Corpus, vec![a.clone(), b.clone()]))
        .await
        .expect("seed canonical A/B");
    let before = store
        .graph_head(Some(Scope::Corpus))
        .await
        .expect("head before cycle");

    let err = store
        .apply_cas(
            ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![
                    contract_alias_node("cycle-a", &b.core.id, c2, None),
                    contract_alias_node("cycle-b", &a.core.id, c2, None),
                ],
                edges: vec![
                    contract_alias_edge(a.core.id.clone(), b.core.id.clone(), c2, None),
                    contract_alias_edge(b.core.id.clone(), a.core.id.clone(), c2, None),
                ],
            },
            concept_mutation_multi_expectation(
                &a.core.id,
                vec![
                    (a.core.id.clone(), c1, BTreeSet::new()),
                    (b.core.id.clone(), c1, BTreeSet::new()),
                ],
                [a.core.id.clone(), b.core.id.clone()].into_iter().collect(),
            ),
        )
        .await
        .expect_err("same-batch A→B/B→A cycle must reject");
    assert!(
        matches!(err, StorageError::CasDrift { .. }),
        "cycle rejection is typed CasDrift, got {err:?}"
    );
    assert_eq!(
        store
            .graph_head(Some(Scope::Corpus))
            .await
            .expect("head after cycle"),
        before,
        "cycle rejection changes no live graph state"
    );
    for concept in [&a, &b] {
        let head = store
            .get_node(&Scope::Corpus, &concept.core.id)
            .await
            .expect("canonical survives");
        assert_eq!(head.core.kind.as_str(), "concept.Concept");
        assert_eq!(head.version.snapshot_start, c1);
    }
    assert!(
        store
            .edges(EdgeQuery {
                scope: Some(Scope::Corpus),
                ..Default::default()
            })
            .next()
            .await
            .is_none(),
        "cycle rejection writes no alias projection"
    );
}

/// Retargeting live alias X from A to B while B retires in the SAME mutation
/// would leave a live alias projection ending at an absent canonical target.
/// It must drift atomically, preserving X→A and B's canonical history.
async fn concept_mutation_retarget_to_retiring_concept_rejects_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let c1 = Snapshot::committed(1).expect("c1");
    let c2 = Snapshot::committed(2).expect("c2");
    let (a, b, alias, mut old_edge) =
        seed_alias_transition_fixture(store, c1, "retiring-target").await;
    let alias_id = alias.core.id.clone();
    let before = store
        .graph_head(Some(Scope::Corpus))
        .await
        .expect("head before retiring-target attempt");
    old_edge.version = SnapshotWindow::open(c1).close(c2).expect("close old");
    let mut close_b = b.clone();
    close_b.version = SnapshotWindow::open(c1).close(c2).expect("close B");

    let err = store
        .apply_cas(
            ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![
                    contract_alias_node("retiring-target-x", &b.core.id, c2, None),
                    close_b,
                ],
                edges: vec![
                    old_edge,
                    contract_alias_edge(alias_id.clone(), b.core.id.clone(), c2, None),
                ],
            },
            concept_mutation_multi_expectation(
                &a.core.id,
                vec![
                    (
                        a.core.id.clone(),
                        c1,
                        [alias_id.clone()].into_iter().collect(),
                    ),
                    (b.core.id.clone(), c1, BTreeSet::new()),
                ],
                [b.core.id.clone()].into_iter().collect(),
            ),
        )
        .await
        .expect_err("X→B while B retires must reject");
    assert!(
        matches!(err, StorageError::CasDrift { ref id, .. } if id == &alias_id),
        "retiring-target rejection is typed CasDrift naming X, got {err:?}"
    );
    assert_eq!(
        store
            .graph_head(Some(Scope::Corpus))
            .await
            .expect("head after retiring-target attempt"),
        before,
        "retiring-target rejection changes no live graph state"
    );
    let alias_head = store
        .get_node(&Scope::Corpus, &alias_id)
        .await
        .expect("old alias survives");
    assert_eq!(alias_head.core.content.as_deref(), Some(a.core.id.as_str()));
    let b_head = store
        .get_node(&Scope::Corpus, &b.core.id)
        .await
        .expect("B survives");
    assert_eq!(b_head.core.kind.as_str(), "concept.Concept");
    assert_eq!(b_head.version.snapshot_start, c1);
    let live = store
        .edges(EdgeQuery {
            scope: Some(Scope::Corpus),
            ..Default::default()
        })
        .map(|row| row.expect("edge"))
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .filter(|edge| edge.from == alias_id && edge.relation_kind.as_deref() == Some("alias-of"))
        .collect::<Vec<_>>();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].to, a.core.id);
}

/// Concept-CAS port invariant: a valid exact-target `expresses` edge cannot
/// smuggle an unrelated node through the same artifact ChangeSet. The guard
/// rejects before the transaction writes either item.
async fn concept_mutation_smuggling_rejects_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let version = Snapshot::committed(1).expect("c1");
    let concept = contract_concept_node("smuggling-target", version);
    let concept_id = concept.core.id.clone();
    store
        .apply(make_changeset(Scope::Corpus, vec![concept]))
        .await
        .expect("seed concept");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let source = make_node(&artifact, "smuggling-source", version.value());
    store
        .apply(make_changeset(scope.clone(), vec![source.clone()]))
        .await
        .expect("seed source");
    let smuggled = make_node(&artifact, "smuggled-node", close_version(version).value());
    let smuggled_id = smuggled.core.id.clone();
    let valid_edge = contract_expresses(
        scope.clone(),
        source.core.id.clone(),
        concept_id.clone(),
        version,
    );
    let err = store
        .apply_cas(
            ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![smuggled],
                edges: vec![valid_edge.clone()],
            },
            concept_mutation_expectation(&concept_id, version, BTreeSet::new(), false),
        )
        .await
        .expect_err("artifact concept CAS must reject node smuggling");
    assert!(
        matches!(err, StorageError::CasDrift { .. }),
        "smuggling reject is typed CasDrift, got {err:?}"
    );
    assert!(
        matches!(
            store.get_node(&scope, &smuggled_id).await,
            Err(StorageError::NodeNotFound { .. })
        ),
        "smuggled node was not written"
    );

    let unanchored = contract_concept_node("unanchored-target", version).core.id;
    let mut wrong_target = valid_edge.clone();
    wrong_target.to = unanchored;
    let err = store
        .apply_cas(
            ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: Vec::new(),
                edges: vec![wrong_target],
            },
            concept_mutation_expectation(&concept_id, version, BTreeSet::new(), false),
        )
        .await
        .expect_err("expresses target must be an anchor subset");
    assert!(
        matches!(err, StorageError::CasDrift { .. }),
        "unanchored-target smuggling is typed CasDrift, got {err:?}"
    );

    let mut wrong_kind = valid_edge.clone();
    wrong_kind.relation_kind = Some("imports".into());
    let err = store
        .apply_cas(
            ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: Vec::new(),
                edges: vec![wrong_kind],
            },
            concept_mutation_expectation(&concept_id, version, BTreeSet::new(), false),
        )
        .await
        .expect_err("artifact concept CAS must reject non-expresses edges");
    assert!(
        matches!(err, StorageError::CasDrift { .. }),
        "edge-kind smuggling is typed CasDrift, got {err:?}"
    );

    let err = store
        .apply_cas(
            ChangeSet {
                scope: scope.clone(),
                evict_file_paths: vec!["src/lib.rs".into()],
                nodes: Vec::new(),
                edges: vec![valid_edge.clone()],
            },
            concept_mutation_expectation(&concept_id, version, BTreeSet::new(), false),
        )
        .await
        .expect_err("artifact concept CAS must reject eviction smuggling");
    assert!(
        matches!(err, StorageError::CasDrift { .. }),
        "eviction smuggling is typed CasDrift, got {err:?}"
    );

    let advanced = contract_concept_node("smuggling-target", close_version(version));
    store
        .apply(make_changeset(Scope::Corpus, vec![advanced]))
        .await
        .expect("advance exact concept lineage");
    let err = store
        .apply_cas(
            ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: Vec::new(),
                edges: vec![valid_edge],
            },
            concept_mutation_expectation(&concept_id, version, BTreeSet::new(), false),
        )
        .await
        .expect_err("stale exact concept lineage must reject");
    assert!(
        matches!(err, StorageError::CasDrift { ref id, .. } if id == &concept_id),
        "lineage drift is typed CasDrift naming the exact concept, got {err:?}"
    );

    assert!(
        store
            .edges(EdgeQuery {
                scope: Some(scope),
                ..Default::default()
            })
            .next()
            .await
            .is_none(),
        "companion expresses edge was not written"
    );
}

fn close_version(version: Snapshot) -> Snapshot {
    Snapshot::committed(version.band() + 1).expect("next committed snapshot")
}

/// Weighted-graph port invariant (OQ1): a node's `veracity` — a durable
/// external-fact weight distinct from `confidence`/`activation` — must survive
/// `apply` → `get_node` unchanged for BOTH the present-fact cases (`Some(0.0)`,
/// `Some(0.5)`) AND the no-fact-asserted case (`None`, the truthful legacy
/// value). Locked in the PORT suite so any adapter (the SQLite adapter AND a
/// future vector-less/Nebula seam) is held to round-tripping the weight, never
/// silently coercing an unset weight to a fabricated `Some` or dropping a set
/// one.
async fn node_veracity_round_trips_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    let cases = [
        ("verac-zero", Some(0.0_f32)),
        ("verac-half", Some(0.5_f32)),
        ("verac-none", None),
    ];
    for (segment, veracity) in cases {
        let mut node = make_node(&artifact, segment, 1);
        node.core.veracity = veracity;
        store
            .apply(make_changeset(scope.clone(), vec![node.clone()]))
            .await
            .expect("apply node with a veracity variant");

        let got = store
            .get_node(&scope, &node.core.id)
            .await
            .expect("get_node round-trip");
        assert_eq!(
            got.core.veracity, veracity,
            "{segment}: veracity must round-trip through the port exactly"
        );
    }
}

/// Weighted-graph port invariant (external-fact path, Wt2c2c): the
/// retraction pipeline CAS-writes a paper root's `veracity` through
/// [`Storage::apply_cas`] under [`CasIntent::VeracityWrite`] — a locator-less
/// node no `Structural` CAS could anchor. Locked in the PORT suite so ANY adapter
/// honors the per-node snapshot_start + content_hash anchor + caller-veracity-kept
/// semantics: a STALE expectation is a LOUD [`StorageError::CasDrift`] (never a
/// stale overwrite), and a fresh-read retry lands, setting `veracity` through the
/// trait object.
async fn veracity_write_cas_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    // Dispatch through the port — the surface every real consumer holds.
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    // A locator-less paper root at v1 (the docload.rs root shape) — what the
    // retraction pipeline reads before deriving a veracity score.
    let seed = make_node(&artifact, "veracity-root", 1);
    let id = seed.core.id.clone();
    store
        .apply(make_changeset(scope.clone(), vec![seed]))
        .await
        .expect("seed paper root v1");

    // A concurrent forward write advances the open row to v2 after that read.
    let bump = make_node(&artifact, "veracity-root", 2);
    store
        .apply(make_changeset(scope.clone(), vec![bump]))
        .await
        .expect("concurrent forward write to v2");

    // The gate is per-node `snapshot_start` + `content_hash`; a
    // locator-less paper root has no region anchor. The fingerprint is
    // version-independent for this fixture (constant kind/name, no
    // content/locator), so a single value matches the open row at both v1 and v2.
    let content_hash = make_node(&artifact, "veracity-root", 1)
        .core
        .content_fingerprint();
    let expectation = |snapshot_start: i64| {
        let mut anchors = std::collections::BTreeMap::new();
        anchors.insert(
            id.clone(),
            VeracityAnchor {
                expected_snapshot_start: Snapshot::new(snapshot_start),
                expected_content_hash: content_hash.clone(),
            },
        );
        CasExpectation {
            node_id: id.clone(),
            expected_snapshot_start: Snapshot::new(snapshot_start),
            intent: CasIntent::VeracityWrite { anchors },
        }
    };

    // STALE veracity CAS (expectation still v1) → typed CasDrift, zero writes.
    // The batch row advances (v3), so the reject is the version anchor (open v2).
    let mut stale = make_node(&artifact, "veracity-root", 3);
    stale.core.veracity = Some(1.0);
    let err = store
        .apply_cas(make_changeset(scope.clone(), vec![stale]), expectation(1))
        .await
        .expect_err("a stale veracity CAS must fail loud, never a stale overwrite");
    assert!(
        matches!(err, StorageError::CasDrift { .. }),
        "stale veracity-intent CAS must be CasDrift, got {err:?}"
    );
    let head = store
        .get_node(&scope, &id)
        .await
        .expect("HEAD after reject");
    assert_eq!(head.core.veracity, None, "the rejected CAS set no veracity");

    // Fresh-read retry (open row is v2) lands, setting veracity through the port.
    let mut fresh = make_node(&artifact, "veracity-root", 3);
    fresh.core.veracity = Some(1.0);
    store
        .apply_cas(make_changeset(scope.clone(), vec![fresh]), expectation(2))
        .await
        .expect("a fresh-read veracity CAS lands");
    let head = store
        .get_node(&scope, &id)
        .await
        .expect("HEAD after veracity write");
    assert_eq!(
        head.core.veracity,
        Some(1.0),
        "the caller's veracity is set through the port (kept, not grafted away)"
    );
}

/// Weighted-graph port invariant (external-fact path):
/// a multi-paper `VeracityWrite` batch must preserve the caller's `veracity` for
/// EVERY id in its per-node `anchors` map (the gated root AND every authoritative
/// sibling) — none silently grafted away — while an UNNAMED node grafts the open
/// row's value forward.
/// Locked in the PORT suite so ANY adapter is held to it.
///
/// The UNNAMED node C is what makes this test FAIL on the pre-fix double (M4): C
/// carries a caller `veracity` yet is NOT authoritative, so the CORRECT behavior
/// grafts its open-row value (`None`) forward, DROPPING the caller's. A double
/// that grafted enrichment ONLY (never veracity) would leave C's caller value
/// intact and violate the `None` assertion — exactly the falsified mirror.
async fn multi_paper_veracity_batch_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    // Three locator-less paper roots at v1 (docload.rs root shape). C is seeded
    // with NO veracity so the graft carrying its open value forward reads as
    // `None`.
    let a = make_node(&artifact, "paper-a", 1);
    let b = make_node(&artifact, "paper-b", 1);
    let c = make_node(&artifact, "paper-c", 1);
    let a_id = a.core.id.clone();
    let b_id = b.core.id.clone();
    let c_id = c.core.id.clone();
    // Per-node fingerprints (name differs per segment, so A and B do NOT share).
    let a_hash = a.core.content_fingerprint();
    let b_hash = b.core.content_fingerprint();
    store
        .apply(make_changeset(scope.clone(), vec![a, b, c]))
        .await
        .expect("seed A+B+C v1");

    // Batch: A gated, B a named authoritative sibling (both keep caller
    // veracity); C UNNAMED but carrying a caller veracity that MUST be grafted
    // away (open row was `None`).
    let mut a2 = make_node(&artifact, "paper-a", 2);
    a2.core.veracity = Some(0.3);
    let mut b2 = make_node(&artifact, "paper-b", 2);
    b2.core.veracity = Some(0.8);
    let mut c2 = make_node(&artifact, "paper-c", 2);
    c2.core.veracity = Some(0.5);
    // Anchor BOTH A (gated) and B (authoritative sibling) on their OWN
    // fingerprints; C is unnamed. Batch rows advance v1→v2.
    let mut anchors = std::collections::BTreeMap::new();
    anchors.insert(
        a_id.clone(),
        VeracityAnchor {
            expected_snapshot_start: Snapshot::new(1),
            expected_content_hash: a_hash,
        },
    );
    anchors.insert(
        b_id.clone(),
        VeracityAnchor {
            expected_snapshot_start: Snapshot::new(1),
            expected_content_hash: b_hash,
        },
    );

    store
        .apply_cas(
            make_changeset(scope.clone(), vec![a2, b2, c2]),
            CasExpectation {
                node_id: a_id.clone(),
                expected_snapshot_start: Snapshot::new(1),
                intent: CasIntent::VeracityWrite { anchors },
            },
        )
        .await
        .expect("multi-paper veracity CAS lands through the port");

    let ha = store.get_node(&scope, &a_id).await.expect("HEAD A");
    let hb = store.get_node(&scope, &b_id).await.expect("HEAD B");
    let hc = store.get_node(&scope, &c_id).await.expect("HEAD C");
    assert_eq!(
        ha.core.veracity,
        Some(0.3),
        "gated node keeps caller veracity through the port"
    );
    assert_eq!(
        hb.core.veracity,
        Some(0.8),
        "named authoritative sibling keeps caller veracity — never grafted away (MAJOR-3)"
    );
    assert_eq!(
        hc.core.veracity, None,
        "an UNNAMED node grafts the open row's veracity forward (M4: a pre-fix, \
         enrichment-only-graft double would wrongly keep the caller's Some(0.5))"
    );
}

/// Weighted-graph port invariant (axis 1 — working-band reject): a
/// `VeracityWrite` targets a COMMITTED paper root, so a batch minted at a GDD
/// working-band snapshot is a caller bug `reconcile` would destroy — every
/// adapter must REJECT it with ZERO writes.
async fn veracity_write_rejects_working_band_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    let seed = make_node(&artifact, "wb-root", 1);
    let id = seed.core.id.clone();
    store
        .apply(make_changeset(scope.clone(), vec![seed]))
        .await
        .expect("seed committed paper root v1");
    let content_hash = make_node(&artifact, "wb-root", 1)
        .core
        .content_fingerprint();

    // A batch minted at a working-band snapshot (N*SCALE + seq, seq>0).
    let working = Snapshot::committed(1).expect("committed(1)").value() + 1;
    let mut write = make_node(&artifact, "wb-root", working);
    write.core.veracity = Some(1.0);
    let mut anchors = std::collections::BTreeMap::new();
    anchors.insert(
        id.clone(),
        VeracityAnchor {
            expected_snapshot_start: Snapshot::new(1),
            expected_content_hash: content_hash,
        },
    );
    let err = store
        .apply_cas(
            make_changeset(scope.clone(), vec![write]),
            CasExpectation {
                node_id: id.clone(),
                expected_snapshot_start: Snapshot::new(1),
                intent: CasIntent::VeracityWrite { anchors },
            },
        )
        .await
        .expect_err("a working-band VeracityWrite batch must be rejected through the port");
    // G2: BOTH backends raise the typed WorkingBandApply variant — no Backend(_)
    // escape hatch, no CasDrift ambiguity. A caller branches on this exact variant.
    assert!(
        matches!(err, StorageError::WorkingBandApply { snapshot_start } if snapshot_start == working),
        "working-band reject must be the typed WorkingBandApply carrying the offender, got {err:?}"
    );
    let head = store
        .get_node(&scope, &id)
        .await
        .expect("HEAD after reject");
    assert_eq!(
        head.version.snapshot_start,
        Snapshot::new(1),
        "root untouched"
    );
    assert_eq!(head.core.veracity, None, "the rejected CAS set no veracity");
}

/// Port invariant (K2 — reject ORDER parity, item-validation precedes the CAS
/// gate): a `VeracityWrite` batch whose write node declares a FOREIGN `scope`
/// (id still under the original artifact, so id↔scope INCOHERENT) AND carries a
/// stale-CAS anchor must reject with the SAME typed class on BOTH backends. With
/// item-level `Node::validate` now running (via `ChangeSet::validate`) BEFORE
/// any backend gate, the AF8 id↔scope check fires FIRST — earlier than both the
/// scope-parity backend gate AND the CAS gate — so the reject is the typed
/// [`StorageError::Validation`] carrying [`NodeError::IdScopeMismatch`], never
/// the gate's `CasDrift`. This is a STRONGER precedence than the original
/// scope-vs-CAS ordering (the fault is caught one layer earlier, identically on
/// both backends); the pure backend scope-precedence remains locked by
/// [`apply_scope_precedes_working_band_through_the_port`]. Zero writes: HEAD is
/// untouched at v1 with no veracity.
async fn veracity_write_scope_precedes_cas_reject_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    let seed = make_node(&artifact, "scope-cas-root", 1);
    let id = seed.core.id.clone();
    store
        .apply(make_changeset(scope.clone(), vec![seed]))
        .await
        .expect("seed committed paper root v1");

    // Foreign scope on the write node (id stays under `artifact` — matching the
    // CAS target identity — so id↔scope is INCOHERENT: the AF8 item-level fault).
    let foreign = ArtifactRef::new("github.com/other/repo", "main").expect("foreign artifact");
    let mut write = make_node(&artifact, "scope-cas-root", 2);
    write.core.scope = Scope::Artifact(foreign);
    write.core.veracity = Some(1.0);

    // STALE anchor (wrong snapshot_start + wrong content) — the gate WOULD reject
    // with CasDrift if it ran first, so this proves the scope guard precedes it.
    let mut anchors = std::collections::BTreeMap::new();
    anchors.insert(
        id.clone(),
        VeracityAnchor {
            expected_snapshot_start: Snapshot::new(99),
            expected_content_hash: HashHex::parse("dead0000dead0000").expect("hex"),
        },
    );
    let err = store
        .apply_cas(
            make_changeset(scope.clone(), vec![write]),
            CasExpectation {
                node_id: id.clone(),
                expected_snapshot_start: Snapshot::new(99),
                intent: CasIntent::VeracityWrite { anchors },
            },
        )
        .await
        .expect_err("incoherent-scope + stale-CAS must be rejected through the port");
    // Item-level AF8 wins the race (earlier than the CAS gate), identically on
    // both backends — a stronger precedence than the original scope-vs-CAS order.
    assert!(
        matches!(
            err,
            StorageError::Validation(ChangeSetError::Node(NodeError::IdScopeMismatch { .. }))
        ),
        "reject must be item-level AF8 (Validation/IdScopeMismatch) preceding the CAS gate, got {err:?}"
    );
    let head = store
        .get_node(&scope, &id)
        .await
        .expect("HEAD after reject");
    assert_eq!(
        head.version.snapshot_start,
        Snapshot::new(1),
        "root untouched"
    );
    assert_eq!(head.core.veracity, None, "the rejected CAS set no veracity");
}

/// Port invariant (K2 — BACKEND scope-gate PRECEDES the CAS gate): the companion
/// to [`veracity_write_scope_precedes_cas_reject_through_the_port`]. That case
/// uses an AF8-INCOHERENT node (id under `artifact`, scope foreign), so the
/// item-level `Node::validate` fires first — SHARED code that cannot catch a port
/// double which dropped its own pre-CAS-gate scope hoist. This case seeds an
/// item-VALID foreign shape instead: the CAS write node's id AND scope both live
/// under `other` (AF8-coherent → item validation PASSES), but its scope differs
/// from the `apply_cas` `ChangeSet.scope` (`artifact`). The only rejecter left is
/// the BACKEND scope-parity gate (SQLite `validate_batch`, mirrored by the
/// double's `check_scope_parity`) — and it must fire BEFORE the CAS gate, so the
/// reject is the scope class ([`StorageError::Backend`] / `ScopeMismatch`) and
/// NEVER `CasDrift`, on BOTH backends. The anchor map is well-FORMED (contains the
/// gated id) but STALE (v99 + wrong content): a double whose scope hoist ran AFTER
/// the CAS gate would surface `CasDrift` here — the exact divergence this locks.
/// Zero writes: the foreign seed stays at v1 with no veracity.
async fn veracity_write_backend_scope_precedes_cas_reject_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let other = ArtifactRef::new("github.com/hylla-io/other-cas-scope", "main")
        .expect("foreign artifact ref");
    let other_scope = Scope::Artifact(other.clone());

    // Seed an item-VALID foreign paper root under `other` (id + scope both under
    // `other` → AF8-coherent), committed at v1 through its OWN scope.
    let seed = make_node(&other, "cas-scope-foreign", 1);
    let id = seed.core.id.clone();
    store
        .apply(make_changeset(other_scope.clone(), vec![seed]))
        .await
        .expect("seed foreign root v1 under its own scope");

    // CAS write node: ALSO item-valid foreign (id + scope under `other`), carrying
    // veracity — passes item-level `Node::validate`. Its scope != the `apply_cas`
    // ChangeSet scope (`artifact`) → the backend scope-parity gate is the sole
    // rejecter, and it must PRECEDE the CAS gate.
    let mut write = make_node(&other, "cas-scope-foreign", 2);
    write.core.veracity = Some(1.0);

    // Well-FORMED anchor map (contains the gated id) but STALE (v99 + wrong
    // content): the CAS gate WOULD reject `CasDrift` if it ran before the scope
    // gate, so `Backend` proves scope wins.
    let mut anchors = std::collections::BTreeMap::new();
    anchors.insert(
        id.clone(),
        VeracityAnchor {
            expected_snapshot_start: Snapshot::new(99),
            expected_content_hash: HashHex::parse("dead0000dead0000").expect("hex"),
        },
    );
    let err = store
        .apply_cas(
            make_changeset(scope.clone(), vec![write]),
            CasExpectation {
                node_id: id.clone(),
                expected_snapshot_start: Snapshot::new(99),
                intent: CasIntent::VeracityWrite { anchors },
            },
        )
        .await
        .expect_err("item-valid foreign-scope + stale-CAS must be rejected through the port");
    assert!(
        matches!(err, StorageError::Backend(_)),
        "backend scope-parity gate must PRECEDE the CAS gate: expected the Backend (ScopeMismatch) class, NOT CasDrift, got {err:?}"
    );

    // Zero writes: the foreign seed is untouched at v1 with no veracity.
    let head = store
        .get_node(&other_scope, &id)
        .await
        .expect("HEAD after reject");
    assert_eq!(
        head.version.snapshot_start,
        Snapshot::new(1),
        "foreign root untouched"
    );
    assert_eq!(head.core.veracity, None, "the rejected CAS set no veracity");
}

/// Weighted-graph port invariant (axis 2 — batch-must-contain-gated-node):
/// a `VeracityWrite` whose batch OMITS the gated (anchored) node is a caller bug
/// surfaced LOUD, never a CAS of one node while writing an unrelated batch. FAILS
/// against a pre-fix double that never checked batch membership.
async fn veracity_write_rejects_batch_missing_gated_node_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    let gated = make_node(&artifact, "gated-root", 1);
    let gated_id = gated.core.id.clone();
    store
        .apply(make_changeset(scope.clone(), vec![gated]))
        .await
        .expect("seed gated root v1");
    let content_hash = make_node(&artifact, "gated-root", 1)
        .core
        .content_fingerprint();

    // The batch carries an UNRELATED node, not the gated/anchored one.
    let unrelated = make_node(&artifact, "unrelated", 2);
    let unrelated_id = unrelated.core.id.clone();
    let mut anchors = std::collections::BTreeMap::new();
    anchors.insert(
        gated_id.clone(),
        VeracityAnchor {
            expected_snapshot_start: Snapshot::new(1),
            expected_content_hash: content_hash,
        },
    );
    let err = store
        .apply_cas(
            make_changeset(scope.clone(), vec![unrelated]),
            CasExpectation {
                node_id: gated_id.clone(),
                expected_snapshot_start: Snapshot::new(1),
                intent: CasIntent::VeracityWrite { anchors },
            },
        )
        .await
        .expect_err("a VeracityWrite whose batch omits the gated node must be rejected");
    assert!(
        matches!(err, StorageError::CasDrift { .. }),
        "batch-missing-gated-node must be CasDrift, got {err:?}"
    );
    let head = store.get_node(&scope, &gated_id).await.expect("HEAD");
    assert_eq!(head.core.veracity, None, "the rejected CAS set no veracity");
    // ZERO writes (F-D1 MIN-1): the unrelated batch node must NOT have landed —
    // an all-or-nothing reject writes nothing, not just "no veracity on the root".
    assert!(
        matches!(
            store.get_node(&scope, &unrelated_id).await,
            Err(StorageError::NodeNotFound { .. })
        ),
        "the rejected batch's unrelated node must not survive (zero writes)"
    );
}

/// Weighted-graph port invariant (G3c — working-band EDGE): the `VeracityWrite`
/// working-band guard chains `cs.edges` like the adapter's `reject_working_band`,
/// so a batch with COMMITTED nodes but a WORKING-band EDGE is a LOUD typed reject
/// on BOTH backends — never a silent write of the committed node while the
/// working-band edge is dropped or swept.
async fn veracity_write_rejects_working_band_edge_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    // Two committed paper roots at v1: the anchored root + an edge endpoint.
    let root = make_node(&artifact, "wbedge-root", 1);
    let dep = make_node(&artifact, "wbedge-dep", 1);
    let root_id = root.core.id.clone();
    let dep_id = dep.core.id.clone();
    store
        .apply(make_changeset(scope.clone(), vec![root, dep]))
        .await
        .expect("seed committed roots v1");
    let content_hash = make_node(&artifact, "wbedge-root", 1)
        .core
        .content_fingerprint();

    // Batch: a COMMITTED (advancing) root node + an EDGE minted at a working-band
    // snapshot (N*SCALE + seq, seq>0). The node alone would land; the edge is the
    // residue `reconcile` would sweep, so chaining edges (G3c) rejects the batch.
    let working = Snapshot::committed(1).expect("committed(1)").value() + 1;
    let mut root2 = make_node(&artifact, "wbedge-root", 2);
    root2.core.veracity = Some(1.0);
    let mut cs = make_changeset(scope.clone(), vec![root2]);
    cs.edges.push(Edge {
        from: root_id.clone(),
        to: dep_id.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("imports".into()),
        scope: scope.clone(),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::new(working)),
    });
    let mut anchors = std::collections::BTreeMap::new();
    anchors.insert(
        root_id.clone(),
        VeracityAnchor {
            expected_snapshot_start: Snapshot::new(1),
            expected_content_hash: content_hash,
        },
    );
    let err = store
        .apply_cas(
            cs,
            CasExpectation {
                node_id: root_id.clone(),
                expected_snapshot_start: Snapshot::new(1),
                intent: CasIntent::VeracityWrite { anchors },
            },
        )
        .await
        .expect_err("a working-band EDGE in a VeracityWrite batch must be rejected");
    assert!(
        matches!(err, StorageError::WorkingBandApply { snapshot_start } if snapshot_start == working),
        "working-band EDGE must reject with typed WorkingBandApply, got {err:?}"
    );
    let head = store.get_node(&scope, &root_id).await.expect("HEAD");
    assert_eq!(
        head.version.snapshot_start,
        Snapshot::new(1),
        "root untouched by the rejected batch"
    );
    assert_eq!(head.core.veracity, None, "the rejected CAS set no veracity");
}

/// Weighted-graph port invariant (G1 — empty anchors): a `VeracityWrite` whose
/// `anchors` map is EMPTY gates NO node — a silent no-CAS write of caller
/// veracity. LOUD reject with zero writes on BOTH backends.
async fn veracity_write_rejects_empty_anchors_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    let seed = make_node(&artifact, "ea-root", 1);
    let id = seed.core.id.clone();
    store
        .apply(make_changeset(scope.clone(), vec![seed]))
        .await
        .expect("seed root v1");

    let mut write = make_node(&artifact, "ea-root", 2);
    write.core.veracity = Some(1.0);
    let err = store
        .apply_cas(
            make_changeset(scope.clone(), vec![write]),
            CasExpectation {
                node_id: id.clone(),
                expected_snapshot_start: Snapshot::new(1),
                intent: CasIntent::VeracityWrite {
                    anchors: std::collections::BTreeMap::new(),
                },
            },
        )
        .await
        .expect_err("an empty anchors map gates nothing and must be rejected");
    assert!(
        matches!(err, StorageError::CasDrift { .. }),
        "empty-anchors reject must be CasDrift, got {err:?}"
    );
    let head = store.get_node(&scope, &id).await.expect("HEAD");
    assert_eq!(
        head.version.snapshot_start,
        Snapshot::new(1),
        "root untouched"
    );
    assert_eq!(head.core.veracity, None, "the rejected CAS set no veracity");
}

/// Weighted-graph port invariant (G1 — mis-keyed anchors): a `VeracityWrite`
/// whose `anchors` map OMITS the gated `node_id` is rejected LOUD on BOTH
/// backends — proving the gated root's veracity SURVIVES (pre-fix, the un-anchored
/// gated root would be silently grafted back to its open-row veracity).
async fn veracity_write_rejects_anchors_missing_gated_node_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    // Seed the gated root at v1 WITH a durable veracity that must survive.
    let mut seed = make_node(&artifact, "amg-root", 1);
    seed.core.veracity = Some(0.5);
    let id = seed.core.id.clone();
    store
        .apply(make_changeset(scope.clone(), vec![seed]))
        .await
        .expect("seed gated root v1 with veracity");

    // The batch would advance the gated root to v2, but the anchor map keys only
    // a DIFFERENT node ("amg-other"), never the gated root.
    let mut write = make_node(&artifact, "amg-root", 2);
    write.core.veracity = Some(0.9);
    let other_id = make_node(&artifact, "amg-other", 1).core.id;
    let mut anchors = std::collections::BTreeMap::new();
    anchors.insert(
        other_id,
        VeracityAnchor {
            expected_snapshot_start: Snapshot::new(1),
            expected_content_hash: make_node(&artifact, "amg-other", 1)
                .core
                .content_fingerprint(),
        },
    );
    let err = store
        .apply_cas(
            make_changeset(scope.clone(), vec![write]),
            CasExpectation {
                node_id: id.clone(),
                expected_snapshot_start: Snapshot::new(1),
                intent: CasIntent::VeracityWrite { anchors },
            },
        )
        .await
        .expect_err("anchors omitting the gated node must be rejected");
    assert!(
        matches!(err, StorageError::CasDrift { .. }),
        "mis-keyed-anchors reject must be CasDrift, got {err:?}"
    );
    let head = store.get_node(&scope, &id).await.expect("HEAD");
    assert_eq!(
        head.version.snapshot_start,
        Snapshot::new(1),
        "root untouched"
    );
    assert_eq!(
        head.core.veracity,
        Some(0.5),
        "the gated root's veracity survives the rejected mis-keyed CAS"
    );
}

/// Weighted-graph port invariant (G3d — content drift): a same-`snapshot_start`
/// in-place content re-apply (now permitted on BOTH backends) mutates the paper
/// root's content WITHOUT advancing its snapshot; a stale-content veracity CAS
/// must then fail LOUD on the `content_hash` anchor. Locks the content axis
/// at the PORT level (not just the adapter), the alignment G3d exists to enable.
async fn veracity_write_content_drift_rejects_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    // Seed the root at v1 with the content the pipeline READS.
    let mut seed = make_node(&artifact, "drift-root", 1);
    seed.core.content = Some("original body".into());
    let id = seed.core.id.clone();
    store
        .apply(make_changeset(scope.clone(), vec![seed.clone()]))
        .await
        .expect("seed v1 = 'original body'");
    let stale_hash = seed.core.content_fingerprint();

    // A concurrent idempotent re-apply lands at the SAME v1, mutating content in
    // place (no window close, no forward advance) — permitted on both backends.
    let mut reapply = make_node(&artifact, "drift-root", 1);
    reapply.core.content = Some("mutated body".into());
    store
        .apply(make_changeset(scope.clone(), vec![reapply]))
        .await
        .expect("in-place content re-apply at v1");

    // Veracity CAS from the stale read: snapshot_start still matches (open row is
    // v1) but content drifted → LOUD CasDrift on the content anchor. Batch row
    // advances to v2, so the reject is the content anchor.
    let mut write = make_node(&artifact, "drift-root", 2);
    write.core.veracity = Some(1.0);
    let mut anchors = std::collections::BTreeMap::new();
    anchors.insert(
        id.clone(),
        VeracityAnchor {
            expected_snapshot_start: Snapshot::new(1),
            expected_content_hash: stale_hash,
        },
    );
    let err = store
        .apply_cas(
            make_changeset(scope.clone(), vec![write]),
            CasExpectation {
                node_id: id.clone(),
                expected_snapshot_start: Snapshot::new(1),
                intent: CasIntent::VeracityWrite { anchors },
            },
        )
        .await
        .expect_err("stale content at the same version_start must be rejected on both backends");
    assert!(
        matches!(err, StorageError::CasDrift { .. }),
        "content drift must be CasDrift, got {err:?}"
    );
    let head = store.get_node(&scope, &id).await.expect("HEAD");
    assert_eq!(head.version.snapshot_start, Snapshot::new(1));
    assert_eq!(head.core.veracity, None, "the rejected CAS set no veracity");
    assert_eq!(head.core.content.as_deref(), Some("mutated body"));
}

/// GDD working-band advance (single + set), exercised through a `&dyn Storage`
/// trait object (F1) — trait dispatch, not the adapter's inherent method.
///
/// CAPABILITY-STYLE, mirroring the `Storage::vector()` probe: an adapter that
/// does not back the working band (one inheriting the trait default) returns
/// [`StorageError::WorkingAdvanceUnsupported`] and the check asserts exactly
/// that, then returns — never a silent pass. An adapter that DOES back it (the
/// embedded SQLite adapter) must exhibit the real first-edit + set semantics.
async fn working_advance_single_and_set_through_trait_object<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    // Dispatch through the port, not the inherent impl — this is the surface
    // every real consumer (MCP tool handlers, FE API) holds.
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let committed = Snapshot::committed(2).expect("committed(2)");

    // Seed a committed, located row so a first-edit advance has a real open row
    // (with a `region_hash`) to CAS against.
    let seed = make_located_node(&artifact, "advance-target", committed.value(), REGION_HEX);
    store
        .apply(make_changeset(scope.clone(), vec![seed]))
        .await
        .expect("seed committed located node");

    let single = store
        .advance_working(WorkingAdvance {
            node: make_located_node(&artifact, "advance-target", 0, REGION_HEX),
            expected_snapshot: committed,
            expected_region_hash: HashHex::parse(REGION_HEX).expect("valid hex"),
        })
        .await;

    let report = match single {
        // Capability absent: assert the typed reject and stop (never silent).
        Err(StorageError::WorkingAdvanceUnsupported) => {
            let set = store.advance_working_set(Vec::new()).await;
            assert!(
                matches!(set, Err(StorageError::WorkingAdvanceUnsupported)),
                "an adapter without the working band must reject the set path too, loudly"
            );
            return;
        }
        Ok(report) => report,
        Err(other) => panic!("unexpected working-advance error: {other}"),
    };
    assert!(report.first_edit, "committed open row ⇒ first edit");
    assert_eq!(
        report.new_snapshot,
        Snapshot::working(2, 1).expect("working(2,1)")
    );
    assert_eq!(
        report.windows_closed, 1,
        "first edit closes the committed row"
    );

    // Set path through the trait object: two fresh committed nodes advanced as
    // ONE atomic fold, each a first edit; reports align 1:1 with input order.
    for seg in ["set-a", "set-b"] {
        let node = make_located_node(&artifact, seg, committed.value(), REGION_HEX);
        store
            .apply(make_changeset(scope.clone(), vec![node]))
            .await
            .expect("seed committed set node");
    }
    let reports = store
        .advance_working_set(vec![
            WorkingSetOp::Advance(WorkingAdvance {
                node: make_located_node(&artifact, "set-a", 0, REGION_HEX),
                expected_snapshot: committed,
                expected_region_hash: HashHex::parse(REGION_HEX).expect("valid hex"),
            }),
            WorkingSetOp::Advance(WorkingAdvance {
                node: make_located_node(&artifact, "set-b", 0, REGION_HEX),
                expected_snapshot: committed,
                expected_region_hash: HashHex::parse(REGION_HEX).expect("valid hex"),
            }),
        ])
        .await
        .expect("set advance commits atomically");
    assert_eq!(reports.len(), 2, "one report per fold node, input-aligned");
    assert!(
        reports
            .iter()
            .all(|r| r.first_edit && r.windows_closed == 1),
        "both committed open rows ⇒ first edits"
    );

    // An empty fold is a LOUD reject on a capable adapter too.
    let empty = store.advance_working_set(Vec::new()).await;
    assert!(
        matches!(empty, Err(StorageError::WorkingAdvanceEmptySet)),
        "an empty fold must fail loud, never a silent zero-node success"
    );

    // A duplicate identity in one fold is a typed reject naming the node.
    let dup = store
        .advance_working_set(vec![
            WorkingSetOp::Advance(WorkingAdvance {
                node: make_located_node(&artifact, "set-a", 0, REGION_HEX),
                expected_snapshot: Snapshot::working(2, 1).expect("working(2,1)"),
                expected_region_hash: HashHex::parse(REGION_HEX).expect("valid hex"),
            }),
            WorkingSetOp::Advance(WorkingAdvance {
                node: make_located_node(&artifact, "set-a", 0, REGION_HEX),
                expected_snapshot: Snapshot::working(2, 1).expect("working(2,1)"),
                expected_region_hash: HashHex::parse(REGION_HEX).expect("valid hex"),
            }),
        ])
        .await;
    assert!(
        matches!(
            dup,
            Err(StorageError::WorkingAdvance {
                conflict: WorkingAdvanceConflict::DuplicateNode,
                ..
            })
        ),
        "a fold naming one identity twice must reject with DuplicateNode"
    );

    // CLOSE op through the port: seed a fresh committed located row,
    // close it in a fold, and prove the typed report + HEAD invisibility. Only
    // reached on a CAPABLE adapter (the incapable path returned early above).
    let close_seed = make_located_node(&artifact, "close-target", committed.value(), REGION_HEX);
    let close_id = close_seed.core.id.clone();
    store
        .apply(make_changeset(scope.clone(), vec![close_seed]))
        .await
        .expect("seed committed close-target");
    let closed = store
        .advance_working_set(vec![WorkingSetOp::Close(WorkingClose {
            scope: scope.clone(),
            id: close_id.clone(),
            expected_snapshot: committed,
            expected_region_hash: HashHex::parse(REGION_HEX).expect("valid hex"),
        })])
        .await
        .expect("close fold commits");
    assert_eq!(closed.len(), 1, "one report per close op");
    assert!(
        closed[0].closed && !closed[0].first_edit && closed[0].windows_closed == 1,
        "close: closed=true, first_edit=false, windows_closed=1"
    );
    assert_eq!(
        closed[0].new_snapshot,
        Snapshot::working(2, 1).expect("working(2,1)"),
        "close of committed(2) closes AT working(2,1)"
    );
    let head = store.get_node(&scope, &close_id).await;
    assert!(
        matches!(head, Err(StorageError::NodeNotFound { .. })),
        "a closed node must be invisible at HEAD"
    );
}

/// Port invariant (D3s-1a — EDGE working-band substrate): an `EdgeOpen` mints a
/// working edge row visible at HEAD yet invisible at a committed `as_of`; an
/// `EdgeClose` retires it; `AlreadyOpen`/`NoOpenRow`/`ContentHash` are typed
/// zero-write rejects. Locked in the PORT suite so any capable adapter honors
/// the edge legs; an adapter WITHOUT the working band rejects the set path LOUD with `WorkingAdvanceUnsupported` (never a silent
/// success), asserted then returned early.
async fn working_edge_open_close_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let committed = Snapshot::committed(2).expect("committed(2)");
    let working = Snapshot::working(2, 1).expect("working(2,1)");

    // Committed endpoint nodes so the reader does not dangling-filter the edge.
    for seg in ["edge-from", "edge-to"] {
        store
            .apply(make_changeset(
                scope.clone(),
                vec![make_located_node(
                    &artifact,
                    seg,
                    committed.value(),
                    REGION_HEX,
                )],
            ))
            .await
            .expect("seed endpoint node");
    }
    let from = make_located_node(&artifact, "edge-from", committed.value(), REGION_HEX)
        .core
        .id;
    let to = make_located_node(&artifact, "edge-to", committed.value(), REGION_HEX)
        .core
        .id;

    let mk_edge = |version: SnapshotWindow| Edge {
        from: from.clone(),
        to: to.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("calls".into()),
        scope: scope.clone(),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version,
    };
    let open_edge = mk_edge(SnapshotWindow::open(working));
    let content_hash = edge_content_fingerprint(
        open_edge.edge_family,
        open_edge.relation_kind.as_deref(),
        &open_edge.algo_provenance,
        open_edge.confidence,
        open_edge.confidence_tier,
    );

    let opened = store
        .advance_working_set(vec![WorkingSetOp::EdgeOpen(WorkingEdgeOpen {
            edge: open_edge.clone(),
        })])
        .await;

    let report = match opened {
        // Capability absent: the set path must reject LOUD too.
        Err(StorageError::WorkingAdvanceUnsupported) => {
            let set = store
                .advance_working_set(vec![WorkingSetOp::EdgeOpen(WorkingEdgeOpen {
                    edge: open_edge.clone(),
                })])
                .await;
            assert!(
                matches!(set, Err(StorageError::WorkingAdvanceUnsupported)),
                "an adapter without the working band must reject edge legs loudly"
            );
            return;
        }
        Ok(mut reports) => reports.pop().expect("one report per one-op fold"),
        Err(other) => panic!("unexpected edge-open error: {other}"),
    };
    assert!(
        !report.closed && !report.first_edit && report.windows_closed == 0,
        "edge open: closed=false, first_edit=false, windows_closed=0"
    );
    assert_eq!(
        report.new_snapshot, working,
        "opened at its working snapshot"
    );

    // Visible at HEAD, invisible at committed(2) as_of.
    let head: Vec<Edge> = store
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("edge"))
        .collect()
        .await;
    assert_eq!(head.len(), 1, "working edge visible at HEAD");
    let as_of: Vec<Edge> = store
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::at(committed)),
            ..Default::default()
        })
        .map(|r| r.expect("edge"))
        .collect()
        .await;
    assert!(
        as_of.is_empty(),
        "working edge invisible at committed(2) as_of"
    );

    // OPEN over the existing open row ⇒ AlreadyOpen, zero writes.
    let already = store
        .advance_working_set(vec![WorkingSetOp::EdgeOpen(WorkingEdgeOpen {
            edge: mk_edge(SnapshotWindow::open(
                Snapshot::working(2, 2).expect("working(2,2)"),
            )),
        })])
        .await;
    assert!(
        matches!(
            already,
            Err(StorageError::WorkingEdgeAdvance { conflict, .. })
                if matches!(*conflict, WorkingEdgeConflict::AlreadyOpen)
        ),
        "opening over an existing open edge row must reject AlreadyOpen"
    );

    // CLOSE with a drifted content hash ⇒ ContentHash, zero writes.
    let drift = store
        .advance_working_set(vec![WorkingSetOp::EdgeClose(WorkingEdgeClose {
            scope: scope.clone(),
            from: from.clone(),
            to: to.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("calls".to_string()),
            expected_snapshot: working,
            expected_content_hash: HashHex::parse("0000000000000000").expect("hex"),
        })])
        .await;
    assert!(
        matches!(
            drift,
            Err(StorageError::WorkingEdgeAdvance { conflict, .. })
                if matches!(*conflict, WorkingEdgeConflict::ContentHash { .. })
        ),
        "a content-hash drift must reject ContentHash"
    );

    // CLOSE the edge for real ⇒ retired at HEAD.
    let closed = store
        .advance_working_set(vec![WorkingSetOp::EdgeClose(WorkingEdgeClose {
            scope: scope.clone(),
            from: from.clone(),
            to: to.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("calls".to_string()),
            expected_snapshot: working,
            expected_content_hash: content_hash,
        })])
        .await
        .expect("edge close commits");
    assert_eq!(closed.len(), 1);
    assert!(
        closed[0].closed && closed[0].windows_closed == 1,
        "edge close: closed=true, windows_closed=1"
    );
    let head_after: Vec<Edge> = store
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("edge"))
        .collect()
        .await;
    assert!(head_after.is_empty(), "closed edge invisible at HEAD");

    // CLOSE again (now absent) ⇒ NoOpenRow.
    let absent = store
        .advance_working_set(vec![WorkingSetOp::EdgeClose(WorkingEdgeClose {
            scope: scope.clone(),
            from,
            to,
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("calls".to_string()),
            expected_snapshot: working,
            expected_content_hash: edge_content_fingerprint(
                EdgeFamily::DependsOn,
                Some("calls"),
                "tree-sitter@0.1.0",
                0.9,
                ConfidenceTier::Extracted,
            ),
        })])
        .await;
    assert!(
        matches!(
            absent,
            Err(StorageError::WorkingEdgeAdvance { conflict, .. })
                if matches!(*conflict, WorkingEdgeConflict::NoOpenRow)
        ),
        "closing an absent edge must reject NoOpenRow"
    );
}

/// Port invariant (H1 — duplicate CAS identity): a `VeracityWrite` batch carrying
/// TWO rows for one node identity (`[root@v2 open veracity=0.9, root@v2
/// closed-at-v3]`) is a LOUD [`StorageError::CasDrift`] with ZERO writes on BOTH
/// backends. Without the up-front dup guard the ordered in-place ON CONFLICT
/// upsert lands the identity with NO open row and its veracity DESTROYED (the
/// runtime-proven counterexample) while `reject_non_advancing_veracity` — which
/// inspects only the `.find()`-first row — passes it. Locked in the PORT suite so
/// every adapter rejects it; the seeded open row + its veracity stay intact.
async fn veracity_write_rejects_duplicate_identity_batch_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    // Seed the paper root at v1 WITH a durable veracity that must survive.
    let mut seed = make_node(&artifact, "dup-root", 1);
    seed.core.veracity = Some(0.5);
    let id = seed.core.id.clone();
    let content_hash = seed.core.content_fingerprint();
    store
        .apply(make_changeset(scope.clone(), vec![seed]))
        .await
        .expect("seed paper root v1 with veracity");

    // The exact counterexample: two rows, same identity at v2 — first open with a
    // caller veracity, second PRE-CLOSED at v3.
    let mut open_row = make_node(&artifact, "dup-root", 2);
    open_row.core.veracity = Some(0.9);
    let mut closed_row = make_node(&artifact, "dup-root", 2);
    closed_row.core.veracity = None;
    closed_row.version = SnapshotWindow::open(Snapshot::new(2))
        .close(Snapshot::new(3))
        .expect("close v2 at v3");

    let mut anchors = std::collections::BTreeMap::new();
    anchors.insert(
        id.clone(),
        VeracityAnchor {
            expected_snapshot_start: Snapshot::new(1),
            expected_content_hash: content_hash,
        },
    );
    let err = store
        .apply_cas(
            make_changeset(scope.clone(), vec![open_row, closed_row]),
            CasExpectation {
                node_id: id.clone(),
                expected_snapshot_start: Snapshot::new(1),
                intent: CasIntent::VeracityWrite { anchors },
            },
        )
        .await
        .expect_err("a duplicate-identity CAS batch must be rejected through the port");
    assert!(
        matches!(err, StorageError::CasDrift { .. }),
        "dup-identity CAS reject must be CasDrift, got {err:?}"
    );

    // Zero writes: the seeded open v1 row and its veracity are byte-intact.
    let head = store.get_node(&scope, &id).await.expect("HEAD");
    assert_eq!(
        head.version.snapshot_start,
        Snapshot::new(1),
        "open row intact at v1"
    );
    assert_eq!(head.version.snapshot_end, None, "still open at HEAD");
    assert_eq!(
        head.core.veracity,
        Some(0.5),
        "veracity intact — the rejected dup CAS destroyed nothing"
    );
}

/// Port invariant (J1 — duplicate CAS EDGE identity): a `VeracityWrite` batch
/// carrying TWO rows for one edge identity (`[E@v2 open, E@v2 closed-at-v3]`) is a
/// LOUD [`StorageError::CasDrift`] with ZERO edge writes on BOTH backends. Without
/// the edge arm of the up-front dup guard, `write_batch`'s ordered ON CONFLICT
/// edge upsert lands the edge with NO open row (HEAD edge count 0) yet returns
/// `Ok` (the runtime-proven `dupattack2` shape). Locked in the PORT suite so
/// every adapter rejects it.
async fn veracity_write_rejects_duplicate_edge_identity_batch_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    // Seed the paper root at v1 WITH a durable veracity that must survive.
    let mut seed = make_node(&artifact, "dupedge-root", 1);
    seed.core.veracity = Some(0.5);
    let id = seed.core.id.clone();
    let content_hash = seed.core.content_fingerprint();
    store
        .apply(make_changeset(scope.clone(), vec![seed]))
        .await
        .expect("seed paper root v1 with veracity");
    let dep_id = make_node(&artifact, "dupedge-dep", 1).core.id;

    // Batch: root advances v1→v2 + TWO rows for one edge identity — open at v2 and
    // pre-closed at v3.
    let mut root2 = make_node(&artifact, "dupedge-root", 2);
    root2.core.veracity = Some(1.0);
    let mut cs = make_changeset(scope.clone(), vec![root2]);
    let dup_edge = |close_at: Option<i64>| Edge {
        from: id.clone(),
        to: dep_id.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("imports".into()),
        scope: scope.clone(),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: {
            let open = SnapshotWindow::open(Snapshot::new(2));
            match close_at {
                Some(c) => open.close(Snapshot::new(c)).expect("close edge window"),
                None => open,
            }
        },
    };
    cs.edges.push(dup_edge(None));
    cs.edges.push(dup_edge(Some(3)));

    let mut anchors = std::collections::BTreeMap::new();
    anchors.insert(
        id.clone(),
        VeracityAnchor {
            expected_snapshot_start: Snapshot::new(1),
            expected_content_hash: content_hash,
        },
    );
    let err = store
        .apply_cas(
            cs,
            CasExpectation {
                node_id: id.clone(),
                expected_snapshot_start: Snapshot::new(1),
                intent: CasIntent::VeracityWrite { anchors },
            },
        )
        .await
        .expect_err("a duplicate-edge-identity CAS batch must be rejected through the port");
    assert!(
        matches!(err, StorageError::CasDrift { .. }),
        "dup-edge CAS reject must be CasDrift, got {err:?}"
    );

    // Zero writes: no edge landed, and the root stayed at v1.
    let edges: Vec<_> = store
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("edge stream item"))
        .collect()
        .await;
    assert!(
        edges.is_empty(),
        "a rejected dup-edge CAS must write zero edges, found {}",
        edges.len()
    );
    let head = store.get_node(&scope, &id).await.expect("HEAD");
    assert_eq!(head.version.snapshot_start, Snapshot::new(1), "root at v1");
    assert_eq!(
        head.core.veracity,
        Some(0.5),
        "root veracity intact — the rejected dup-edge CAS destroyed nothing"
    );
}

/// Port invariant (J2 — eviction in a veracity CAS): a `VeracityWrite` batch
/// carrying `evict_file_paths` is a LOUD [`StorageError::CasDrift`] with ZERO
/// writes on BOTH backends — eviction is unanchored destructive re-ingest
/// machinery (`write_batch` closes every open row under the path before this
/// batch lands), which a veracity CAS gating ONE root must never smuggle past its
/// anchor.
async fn veracity_write_rejects_evict_file_paths_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    let mut seed = make_node(&artifact, "evict-root", 1);
    seed.core.veracity = Some(0.5);
    let id = seed.core.id.clone();
    let content_hash = seed.core.content_fingerprint();
    store
        .apply(make_changeset(scope.clone(), vec![seed]))
        .await
        .expect("seed root v1");

    let mut write = make_node(&artifact, "evict-root", 2);
    write.core.veracity = Some(1.0);
    let mut cs = make_changeset(scope.clone(), vec![write]);
    cs.evict_file_paths.push("src/lib.rs".into());
    let mut anchors = std::collections::BTreeMap::new();
    anchors.insert(
        id.clone(),
        VeracityAnchor {
            expected_snapshot_start: Snapshot::new(1),
            expected_content_hash: content_hash,
        },
    );
    let err = store
        .apply_cas(
            cs,
            CasExpectation {
                node_id: id.clone(),
                expected_snapshot_start: Snapshot::new(1),
                intent: CasIntent::VeracityWrite { anchors },
            },
        )
        .await
        .expect_err(
            "a VeracityWrite batch with evict_file_paths must be rejected through the port",
        );
    assert!(
        matches!(err, StorageError::CasDrift { .. }),
        "evict-in-veracity reject must be CasDrift, got {err:?}"
    );
    let head = store.get_node(&scope, &id).await.expect("HEAD");
    assert_eq!(head.version.snapshot_start, Snapshot::new(1), "root at v1");
    assert_eq!(
        head.core.veracity,
        Some(0.5),
        "root veracity intact — the rejected evict CAS destroyed nothing"
    );
}

/// Port invariant (edge forward-only): edges are written through the SAME
/// close/upsert path as nodes, so a backward edge write (an open edge at v2,
/// then a same-identity write at v1) is a LOUD typed reject with ZERO edge
/// writes — the adapter's `close_open_edge_window` guard. It surfaces as the
/// opaque [`StorageError::Backend`] wrapper (the adapter's
/// `SqliteError::Snapshot` maps there).
async fn edge_forward_only_reject_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let from = make_node(&artifact, "efo-from", 1).core.id;
    let to = make_node(&artifact, "efo-to", 1).core.id;
    let edge = |version: i64| Edge {
        from: from.clone(),
        to: to.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("imports".into()),
        scope: scope.clone(),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::new(version)),
    };

    let mut seed = make_changeset(
        scope.clone(),
        vec![
            make_node(&artifact, "efo-from", 1),
            make_node(&artifact, "efo-to", 1),
        ],
    );
    seed.edges.push(edge(2));
    store.apply(seed).await.expect("seed edge v2");

    // A same-identity write at v1 is BACKWARD → typed reject, zero writes.
    let mut backward = make_changeset(scope.clone(), Vec::new());
    backward.edges.push(edge(1));
    let err = store
        .apply(backward)
        .await
        .expect_err("a backward edge write must be rejected through the port");
    assert!(
        matches!(err, StorageError::Backend(_)),
        "edge forward-only reject surfaces as Backend on both backends, got {err:?}"
    );

    // The seeded edge is untouched: still exactly one open edge at v2.
    let edges: Vec<_> = store
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("edge stream item"))
        .collect()
        .await;
    assert_eq!(edges.len(), 1, "exactly one open edge survives");
    assert_eq!(
        edges[0].version.snapshot_start,
        Snapshot::new(2),
        "the seeded v2 edge is untouched by the rejected backward write"
    );
}

/// Port invariant (J3 — staged all-or-nothing): a batch whose LATER item fails
/// (a valid new node followed by a backward edge) must leave ZERO partial writes
/// on BOTH backends — the node staged before the failing edge is NEVER visible
/// after the reject. Locks the double's scratch-then-swap rewrite against the
/// adapter's rolled-back transaction; the pre-fix double mutated in place and
/// would leak the node.
async fn mixed_batch_reject_leaves_state_intact_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let from = make_node(&artifact, "mbr-from", 1).core.id;
    let to = make_node(&artifact, "mbr-to", 1).core.id;
    let edge = |version: i64| Edge {
        from: from.clone(),
        to: to.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("imports".into()),
        scope: scope.clone(),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::new(version)),
    };

    let mut seed = make_changeset(
        scope.clone(),
        vec![
            make_node(&artifact, "mbr-from", 1),
            make_node(&artifact, "mbr-to", 1),
        ],
    );
    seed.edges.push(edge(2));
    store.apply(seed).await.expect("seed edge v2");

    // Batch: a VALID brand-new node (staged first) + a BACKWARD edge (fails). The
    // whole batch must roll back — the node must not survive.
    let new_node = make_node(&artifact, "mbr-node", 1);
    let new_node_id = new_node.core.id.clone();
    let mut mixed = make_changeset(scope.clone(), vec![new_node]);
    mixed.edges.push(edge(1));
    let err = store
        .apply(mixed)
        .await
        .expect_err("a batch with a backward edge must be rejected whole");
    assert!(
        matches!(err, StorageError::Backend(_)),
        "mixed-batch reject surfaces as Backend, got {err:?}"
    );

    // The node staged before the failing edge is NOT visible — zero partial writes.
    let node = store.get_node(&scope, &new_node_id).await;
    assert!(
        matches!(node, Err(StorageError::NodeNotFound { .. })),
        "the pre-failure node must not survive a rejected batch, got {node:?}"
    );
    // And the pre-existing edge is untouched.
    let edges: Vec<_> = store
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("edge stream item"))
        .collect()
        .await;
    assert_eq!(edges.len(), 1, "the seeded edge is untouched");
    assert_eq!(edges[0].version.snapshot_start, Snapshot::new(2));
}

/// Port invariant (J5c — closed-row re-open keeps ONE row): an identity whose only
/// row at a `snapshot_start` is CLOSED, re-upserted OPEN at that same
/// `snapshot_start`, must REPLACE the closed row IN PLACE (the adapter's
/// `ON CONFLICT (… snapshot_start) DO UPDATE` keeps ONE row) — never leave a
/// closed row AND a new open row at the same PK. Proven via an `At` read that
/// would return TWO rows against the pre-fix double (which matched in-place only
/// among OPEN rows and pushed a duplicate).
async fn closed_row_reopen_keeps_single_row_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    // Land a CLOSED row at v2 WITHOUT a dup-in-batch collapse (`[open@v2, closed@[2,3)]`
    // in ONE batch is now rejected): seed the located identity
    // open at v2, then EVICT its path with a fresh higher node so the eviction
    // closes it at v3 → a single closed `[2,3)` row, no open row at HEAD.
    let seed = make_located_node(&artifact, "reopen", 2, REGION_HEX);
    let id = seed.core.id.clone();
    store
        .apply(make_changeset(scope.clone(), vec![seed]))
        .await
        .expect("seed located open@v2");
    let mut evict = make_changeset(
        scope.clone(),
        vec![make_node(&artifact, "reopen-driver", 3)],
    );
    evict.evict_file_paths.push("src/lib.rs".into());
    store
        .apply(evict)
        .await
        .expect("eviction closes reopen at [2,3)");
    // No open row now.
    assert!(
        matches!(
            store.get_node(&scope, &id).await,
            Err(StorageError::NodeNotFound { .. })
        ),
        "the identity has no open row after the eviction close"
    );

    // Re-upsert OPEN at the SAME snapshot_start=2: must RE-OPEN the closed row in
    // place, not push a second row at the same PK.
    store
        .apply(make_changeset(
            scope.clone(),
            vec![make_located_node(&artifact, "reopen", 2, REGION_HEX)],
        ))
        .await
        .expect("re-open at v2");

    // HEAD is the re-opened v2 row.
    let head = store.get_node(&scope, &id).await.expect("HEAD reopened");
    assert_eq!(head.version.snapshot_start, Snapshot::new(2));

    // An `At(2)` read returns EXACTLY ONE row for this identity — two rows (a stale
    // closed@[2,3) plus the open@[2,∞)) would both contain snapshot 2, exposing the
    // pre-fix duplicate.
    let at_two: Vec<_> = store
        .nodes(NodeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::At(Snapshot::new(2))),
            ..Default::default()
        })
        .map(|r| r.expect("node stream item"))
        .filter(|n| {
            let keep = n.core.id == id;
            async move { keep }
        })
        .collect()
        .await;
    assert_eq!(
        at_two.len(),
        1,
        "At(2) must resolve exactly one row — a duplicate closed+open PK would give two"
    );
}

/// Port invariant (head-band unify, fork A): a clean `promote(N)` advances
/// the artifact's `latest_version` bookkeeping (via `get_artifact`) to
/// `committed(N+1)` — the caller-side band-PREDICTION source — in the SAME atomic
/// step it moves the derived committed head (the ENFORCEMENT source), so the two
/// never diverge. The divergence is proven DESIGNED OUT through the port: a NEW
/// first-edit of a still-`committed(1)` sibling after the promote mints
/// `working(2, 1)` — the ENFORCED session band (derived head) equals the column's
/// band 2. Pre-fix promote left the column UNWRITTEN (`get_artifact` →
/// `ArtifactNotFound`), so this FAILS against the pre-fix adapter.
///
/// CAPABILITY-STYLE: setup runs through `advance_working`; an adapter with no
/// working band returns [`StorageError::WorkingAdvanceUnsupported`], the check asserts
/// `promote_working` is loudly unsupported too, then returns — never silent.
async fn promote_advances_latest_version_column_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let committed1 = Snapshot::committed(1).expect("committed(1)");

    // Two committed(1) located rows: `a` gets edited+committed, `b` is the
    // second-session sibling that proves the enforced session band post-promote.
    for seg in ["col-a", "col-b"] {
        let seed = make_located_node(&artifact, seg, committed1.value(), REGION_HEX);
        store
            .apply(make_changeset(scope.clone(), vec![seed]))
            .await
            .expect("seed committed located node");
    }

    // First edit of `a` → working(1, 1). Capability probe.
    let first = store
        .advance_working(WorkingAdvance {
            node: make_located_node(&artifact, "col-a", 0, REGION_HEX),
            expected_snapshot: committed1,
            expected_region_hash: HashHex::parse(REGION_HEX).expect("valid hex"),
        })
        .await;
    match first {
        Err(StorageError::WorkingAdvanceUnsupported) => {
            let p = store
                .promote_working(PromoteWorking {
                    artifact: artifact.clone(),
                    band: 1,
                    version: None,
                    label: None,
                    git_hash: None,
                })
                .await;
            assert!(
                matches!(p, Err(StorageError::WorkingAdvanceUnsupported)),
                "an adapter without the working band must reject promote_working loudly"
            );
            return;
        }
        Ok(r) => assert_eq!(
            r.new_snapshot,
            Snapshot::working(1, 1).expect("working(1,1)"),
            "first edit mints the session band 1"
        ),
        Err(other) => panic!("unexpected advance_working error: {other}"),
    }

    // Promote band 1 → committed(2).
    let report = store
        .promote_working(PromoteWorking {
            artifact: artifact.clone(),
            band: 1,
            version: None,
            label: None,
            git_hash: None,
        })
        .await
        .expect("promote band 1");
    assert_eq!(
        report.committed_snapshot,
        Snapshot::committed(2).expect("committed(2)")
    );

    // The COLUMN advanced to committed(2) (pre-fix: ArtifactNotFound).
    let meta = store
        .get_artifact(&artifact)
        .await
        .expect("promote seeded the artifact bookkeeping row");
    assert_eq!(
        meta.latest_version,
        Snapshot::committed(2).expect("committed(2)"),
        "promote advances latest_version to committed(N+1)"
    );

    // Divergence designed out: a NEW first-edit of the still-committed(1) `b`
    // mints working(2, 1) — the ENFORCED session band (derived head) equals the
    // column band 2.
    let second = store
        .advance_working(WorkingAdvance {
            node: make_located_node(&artifact, "col-b", 0, REGION_HEX),
            expected_snapshot: committed1,
            expected_region_hash: HashHex::parse(REGION_HEX).expect("valid hex"),
        })
        .await
        .expect("second-session first edit");
    assert_eq!(
        second.new_snapshot,
        Snapshot::working(2, 1).expect("working(2,1)"),
        "post-promote first edit mints the CURRENT band 2, never the retired band 1"
    );
    assert_eq!(
        second.new_snapshot.band(),
        meta.latest_version.band(),
        "column band == enforced session band (no divergence)"
    );
}

/// Port invariant (head-band unify, fork A; S4 honesty fix): the leapfrog
/// guard fires UPSTREAM of the `latest_version` column write, so a rejected
/// promote never touches the column.
///
/// SCOPE — what this ACTUALLY proves (NOT a partial-write rollback test): in
/// `promote.rs` the single `tx.commit()` is preceded by the column advance as the
/// LAST write, and EVERY reject (validate/band/forward/leapfrog/mapping-conflict)
/// fires BEFORE the FIRST write (the mapping INSERT). So no reject exercises a
/// multi-write partial-txn rollback — that path is structurally unreachable at the
/// port seam (the opaque `promote_working` offers no fault-injection point between
/// the restamps and the commit). What this test DISCRIMINATES is a leaked /
/// unconditional / OUT-OF-TXN column advance: the failing promote is a leapfrog
/// `band=3` whose target is committed(4), while the column sits at committed(2)
/// (after a clean first promote). committed(4) != committed(2), so an advance
/// placed OUTSIDE/AHEAD of the guarded transaction would push the column to
/// committed(4); asserting it stays committed(2) proves the guard precedes the
/// column write. A genuine partial-write rollback witness is DEFERRED (needs an
/// adapter fault-injection seam — see docs/DEFERRED.md AF-PROMOTE-ROLLBACK).
///
/// CAPABILITY-STYLE (S3 loud-skip): an adapter WITHOUT the working band cannot
/// stage a promote; it must reject the setup edit
/// AND `promote_working` LOUD with [`StorageError::WorkingAdvanceUnsupported`],
/// asserted here before the capability-skip — never a bare silent `return`.
async fn leapfrog_reject_precedes_latest_version_column_write_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let committed1 = Snapshot::committed(1).expect("committed(1)");

    let seed = make_located_node(&artifact, "fail-a", committed1.value(), REGION_HEX);
    store
        .apply(make_changeset(scope.clone(), vec![seed]))
        .await
        .expect("seed committed located node");

    let first = store
        .advance_working(WorkingAdvance {
            node: make_located_node(&artifact, "fail-a", 0, REGION_HEX),
            expected_snapshot: committed1,
            expected_region_hash: HashHex::parse(REGION_HEX).expect("valid hex"),
        })
        .await;
    if matches!(first, Err(StorageError::WorkingAdvanceUnsupported)) {
        // No working band. Assert the capability-absence is LOUD on the
        // promote path too (not merely the edit path) before the skip — a loud
        // WorkingAdvanceUnsupported, never a silent false PASS (S3).
        let promote = store
            .promote_working(PromoteWorking {
                artifact: artifact.clone(),
                band: 1,
                version: None,
                label: None,
                git_hash: None,
            })
            .await;
        assert!(
            matches!(promote, Err(StorageError::WorkingAdvanceUnsupported)),
            "a band-less adapter must reject promote_working LOUD, got {promote:?}"
        );
        return;
    }
    first.expect("first edit");

    // First promote → committed(2), column advances.
    store
        .promote_working(PromoteWorking {
            artifact: artifact.clone(),
            band: 1,
            version: None,
            label: None,
            git_hash: None,
        })
        .await
        .expect("first promote");
    assert_eq!(
        store
            .get_artifact(&artifact)
            .await
            .expect("row")
            .latest_version,
        Snapshot::committed(2).expect("committed(2)")
    );

    // FAILING promote whose target band WOULD advance the column: the session
    // band is now max(head=2, 1) = 2, so a `band=3` promote is a leapfrog
    // (3 > 2) targeting committed(4) — committed(4) != the current column
    // committed(2), so the column-advance is a genuine forward move, not a no-op.
    // The leapfrog guard rejects it BEFORE the mapping insert / column write.
    let err = store
        .promote_working(PromoteWorking {
            artifact: artifact.clone(),
            band: 3,
            version: None,
            label: None,
            git_hash: None,
        })
        .await
        .expect_err("leapfrog promote must reject");
    assert!(
        matches!(err, StorageError::PromoteBandLeapfrog { .. }),
        "leapfrog reject must be the typed PromoteBandLeapfrog, got {err:?}"
    );

    // Column UNTOUCHED — still committed(2), NOT the committed(4) an out-of-txn /
    // unconditional advance would have pushed it to. This proves the leapfrog guard
    // fires UPSTREAM of the column write (NOT a partial-txn rollback — see the doc).
    assert_eq!(
        store
            .get_artifact(&artifact)
            .await
            .expect("row")
            .latest_version,
        Snapshot::committed(2).expect("committed(2)"),
        "the leapfrog reject fires before the latest_version column write"
    );
}

/// Port invariant (H4 — working-band on plain apply): the GENERAL write unit must
/// reject a GDD working-band `snapshot_start` (`>= SCALE`, off a committed `SCALE`
/// boundary) with the typed [`StorageError::WorkingBandApply`] on BOTH backends —
/// it is exactly the residue the next ingest's `reconcile_working_band` would
/// sweep, so accepting it is silent data loss. Working-band writes go through
/// `advance_working`/`promote_working`, never `apply`. FAILS against a pre-fix
/// double that skipped the guard on its plain apply path.
async fn apply_rejects_working_band_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    // A general `apply` batch minted at a working-band snapshot (N*SCALE + seq).
    let working = Snapshot::committed(1).expect("committed(1)").value() + 1;
    let node = make_node(&artifact, "wb-plain", working);
    let err = store
        .apply(make_changeset(scope.clone(), vec![node]))
        .await
        .expect_err("a working-band plain apply must be rejected through the port");
    assert!(
        matches!(err, StorageError::WorkingBandApply { snapshot_start } if snapshot_start == working),
        "plain-apply working-band reject must be the typed WorkingBandApply, got {err:?}"
    );

    // Zero writes: the guard runs before any row lands.
    let q = NodeQuery {
        scope: Some(scope),
        ..Default::default()
    };
    let nodes: Vec<_> = store
        .nodes(q)
        .map(|r| r.expect("stream item"))
        .collect()
        .await;
    assert!(
        nodes.is_empty(),
        "a rejected working-band apply must leave zero writes, found {}",
        nodes.len()
    );
}

/// Port invariant (K1 — working-band on a window END, probe5): the GENERAL write
/// unit must reject a node whose window CLOSES into a GDD working band (committed
/// `snapshot_start`, working-band `snapshot_end` — `>= SCALE`, off a committed
/// boundary) on BOTH backends, typed [`StorageError::WorkingBandApply`] carrying
/// the offending END snapshot, ZERO writes. This is the probe5 shape: such a row
/// is NOT the residue `reconcile_working_band` deletes — it is the committed row
/// reconcile RESURRECTS (`snapshot_end → NULL`), phantom-reopening a closed window
/// the next ingest. FAILS against a pre-fix backend whose guard scans only
/// `snapshot_start`.
async fn apply_rejects_working_band_version_end_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    // Committed start, working-band END: the reconcile-resurrection shape.
    let committed = Snapshot::committed(1).expect("committed(1)").value();
    let working = committed + 1; // N*SCALE + 1
    let mut node = make_node(&artifact, "wb-end", committed);
    node.version = SnapshotWindow::open(Snapshot::new(committed))
        .close(Snapshot::new(working))
        .expect("close forward into the working band");

    let err = store
        .apply(make_changeset(scope.clone(), vec![node]))
        .await
        .expect_err("a closed-into-working-band apply must be rejected through the port");
    assert!(
        matches!(err, StorageError::WorkingBandApply { snapshot_start } if snapshot_start == working),
        "closed-into-working-band reject must be the typed WorkingBandApply carrying the END, got {err:?}"
    );

    // Zero writes: the guard runs before any row lands. Assert through a SNAPSHOT
    // predicate that WOULD see the rejected row, not a HEAD read — the offending
    // node's window is CLOSED `[committed, working)`, so a faulty adapter that
    // persisted-then-errored would leave a CLOSED (non-HEAD) row a default
    // `snapshot: None` (HEAD-only) query cannot see, silently passing this assert.
    // `At(committed)` falls inside the half-open `[committed, working)` window, so
    // it resolves exactly that closed row if any persisted — a real zero-write proof.
    let nodes: Vec<_> = store
        .nodes(NodeQuery {
            scope: Some(scope),
            snapshot: Some(SnapshotPredicate::At(Snapshot::new(committed))),
            ..Default::default()
        })
        .map(|r| r.expect("stream item"))
        .collect()
        .await;
    assert!(
        nodes.is_empty(),
        "a rejected closed-into-working-band apply must leave zero writes, found {}",
        nodes.len()
    );
}

/// Port invariant (K1 — EDGE window CLOSES into a working band): the general write
/// unit must reject a batch whose EDGE window closes into a GDD working band
/// (committed `snapshot_start`, working-band `snapshot_end`) on BOTH backends — typed
/// [`StorageError::WorkingBandApply`] carrying the offending END, ZERO writes. The
/// adapter's `reject_working_band` chains `e.version.snapshot_end`; dropping that
/// chain (the surviving mutant) lets a closed-into-working-band EDGE — the row the
/// next ingest's `reconcile_working_band` RESURRECTS (`snapshot_end → NULL`),
/// phantom-reopening a closed edge window — slip past `snapshot_start`-only scan.
/// Node arm is covered by the sibling test; this locks the EDGE end explicitly.
async fn apply_rejects_working_band_edge_version_end_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    // Endpoint identities (nodes deliberately NOT written — the working-band guard
    // rejects BEFORE any endpoint/FK check, so an empty-node batch still exercises
    // the edge scan). Committed start, working-band END: the resurrection shape.
    let from_id = make_node(&artifact, "wbedge-end-from", 1).core.id;
    let to_id = make_node(&artifact, "wbedge-end-to", 1).core.id;
    let committed = Snapshot::committed(1).expect("committed(1)").value();
    let working = committed + 1; // N*SCALE + 1

    let mut cs = make_changeset(scope.clone(), vec![]);
    cs.edges.push(Edge {
        from: from_id,
        to: to_id,
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("imports".into()),
        scope: scope.clone(),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::new(committed))
            .close(Snapshot::new(working))
            .expect("close forward into the working band"),
    });

    let err = store
        .apply(cs)
        .await
        .expect_err("an edge closed into the working band must be rejected through the port");
    assert!(
        matches!(err, StorageError::WorkingBandApply { snapshot_start } if snapshot_start == working),
        "closed-into-working-band EDGE reject must be typed WorkingBandApply carrying the END, got {err:?}"
    );

    // Zero writes, asserted through a SNAPSHOT-visible query (not HEAD): the offending
    // edge window is CLOSED `[committed, working)`, so a persist-then-error adapter
    // would leave a non-HEAD row a default `snapshot: None` query cannot see.
    // `At(committed)` sits inside `[committed, working)` and resolves it if persisted.
    let edges: Vec<_> = store
        .edges(EdgeQuery {
            scope: Some(scope),
            snapshot: Some(SnapshotPredicate::At(Snapshot::new(committed))),
            ..Default::default()
        })
        .map(|r| r.expect("edge stream item"))
        .collect()
        .await;
    assert!(
        edges.is_empty(),
        "a rejected closed-into-working-band edge apply must leave zero edge writes, found {}",
        edges.len()
    );
}

/// Port invariant (K2 — scope check PRECEDES the working-band guard): a batch that
/// is BOTH mixed-scope AND working-band must reject with the SCOPE class
/// ([`StorageError::Backend`], the adapter's `ScopeMismatch` mapping), NEVER
/// [`StorageError::WorkingBandApply`], on BOTH backends. The SQLite adapter runs
/// `validate_batch` before `reject_working_band` (apply.rs:82-83); a double that
/// ran its working-band guard first would surface `WorkingBandApply` for the same
/// input — a divergence that hides the true (scope) fault. Zero writes either way.
async fn apply_scope_precedes_working_band_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    // A node that is simultaneously foreign-scoped AND minted at a working-band
    // snapshot — both BACKEND faults present, scope must win (adapter's pre-guard
    // order). The id is built UNDER `other` so the node is item-VALID (AF8
    // coherent with its own scope): item-level `Node::validate` now precedes the
    // backend gates, so an AF8-incoherent id would mask the scope-vs-working-band
    // precedence this case exists to lock.
    let working = Snapshot::committed(1).expect("committed(1)").value() + 1;
    let other = ArtifactRef::new("github.com/hylla-io/other-scope", "main").expect("valid ref");
    let node = make_node(&other, "scope-over-wb", working);

    let err = store
        .apply(make_changeset(scope.clone(), vec![node]))
        .await
        .expect_err("a mixed-scope + working-band batch must be rejected through the port");
    assert!(
        matches!(err, StorageError::Backend(_)),
        "scope check must PRECEDE the working-band guard: expected the Backend (scope) class, got {err:?}"
    );

    // Zero writes.
    let nodes: Vec<_> = store
        .nodes(NodeQuery {
            scope: Some(scope),
            snapshot: Some(SnapshotPredicate::At(Snapshot::new(working))),
            ..Default::default()
        })
        .map(|r| r.expect("stream item"))
        .collect()
        .await;
    assert!(
        nodes.is_empty(),
        "a rejected mixed-scope + working-band apply must leave zero writes, found {}",
        nodes.len()
    );
}

/// Port invariant (H3 — scope parity): a node declaring a `scope` DIFFERENT from
/// its `ChangeSet.scope` is a LOUD reject with zero writes on BOTH backends — the
/// single-scope invariant the SQLite adapter's `validate_batch` enforces
/// (`ScopeMismatch`). The adapter surfaces no dedicated port variant (it maps
/// `SqliteError::ScopeMismatch` through
/// its `other => Backend` arm), so the common typed assertion is the opaque
/// [`StorageError::Backend`] wrapper.
async fn scope_mismatch_rejected_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    // A node whose OWN scope points at a different artifact than the batch scope.
    // Id built UNDER `other` so the node is item-VALID (AF8 coherent with its own
    // foreign scope); the backend scope-parity gate (node scope != batch scope) is
    // the sole rejecter now that item-level validation precedes the backend gates.
    let other = ArtifactRef::new("github.com/hylla-io/other-scope", "main").expect("valid ref");
    let node = make_node(&other, "scope-mismatch", 1);
    let err = store
        .apply(make_changeset(scope.clone(), vec![node]))
        .await
        .expect_err("a node declaring a foreign scope must be rejected through the port");
    assert!(
        matches!(err, StorageError::Backend(_)),
        "scope-mismatch reject surfaces as the opaque Backend variant on both backends, got {err:?}"
    );

    // Zero writes.
    let q = NodeQuery {
        scope: Some(scope),
        ..Default::default()
    };
    let nodes: Vec<_> = store
        .nodes(q)
        .map(|r| r.expect("stream item"))
        .collect()
        .await;
    assert!(
        nodes.is_empty(),
        "a rejected scope-mismatch apply must leave zero writes, found {}",
        nodes.len()
    );
}

/// A `ChangeSet` with one invalid item must reject the WHOLE batch and write
/// nothing — the all-or-nothing contract `hylla_model::ChangeSet::validate`
/// exists to let `apply()` enforce.
async fn apply_atomicity<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    let good = make_node(&artifact, "good", 1);
    let bad = make_invalid_node(&artifact, "bad", 1);
    let cs = make_changeset(scope.clone(), vec![good, bad]);

    store
        .apply(cs)
        .await
        .expect_err("a changeset with one invalid item must be rejected, never partially applied");

    let q = NodeQuery {
        scope: Some(scope),
        ..Default::default()
    };
    let nodes: Vec<_> = store
        .nodes(q)
        .map(|r| r.expect("stream item"))
        .collect()
        .await;
    assert!(
        nodes.is_empty(),
        "all-or-nothing: a rejected apply must leave zero writes, but found {}",
        nodes.len()
    );
}

/// Port invariant (D2 — `SnapshotWindow` write-path validation, NODE): the
/// GENERAL write unit must reject a node whose version window is structurally
/// invalid — a backward-CLOSED window (`snapshot_end <= snapshot_start`) OR a
/// NEGATIVE `snapshot_start` (`i64::MIN` included) — with the typed
/// [`StorageError::Validation`] on BOTH backends, ZERO writes. Rides
/// `ChangeSet::validate` → `Node::validate` → `SnapshotWindow::validate`. Serde /
/// struct-literal construction bypasses `SnapshotWindow::open`/`close`, so this
/// is the boundary that catches a deserialized ChangeSet carrying
/// `{"snapshot_start":5,"snapshot_end":3}`. FAILS against a pre-D2 model that
/// validated only node CORE fields (window unchecked).
async fn apply_rejects_invalid_window_node_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    // (a) backward-closed window: end (3) <= start (5).
    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    let mut node = make_node(&artifact, "backward-window", 1);
    node.version = SnapshotWindow {
        snapshot_start: Snapshot::new(5),
        snapshot_end: Some(Snapshot::new(3)),
    };
    let err = store
        .apply(make_changeset(scope.clone(), vec![node]))
        .await
        .expect_err("a backward-closed node window must be rejected through the port");
    assert!(
        matches!(
            err,
            StorageError::Validation(ChangeSetError::Node(NodeError::InvalidWindow(
                ModelError::NonForwardVersion { start: 5, end: 3 }
            )))
        ),
        "backward-window reject must be the typed InvalidWindow(NonForwardVersion), got {err:?}"
    );
    let nodes: Vec<_> = store
        .nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("stream item"))
        .collect()
        .await;
    assert!(
        nodes.is_empty(),
        "a rejected backward-window apply must leave zero writes, found {}",
        nodes.len()
    );

    // (b) NEGATIVE snapshot_start at the i64::MIN extreme.
    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    let mut node = make_node(&artifact, "min-window", 1);
    node.version = SnapshotWindow {
        snapshot_start: Snapshot::new(i64::MIN),
        snapshot_end: None,
    };
    let err = store
        .apply(make_changeset(scope.clone(), vec![node]))
        .await
        .expect_err("an i64::MIN version_start must be rejected through the port");
    assert!(
        matches!(
            err,
            StorageError::Validation(ChangeSetError::Node(NodeError::InvalidWindow(
                ModelError::NegativeSnapshot { value }
            ))) if value == i64::MIN
        ),
        "min-start reject must be the typed InvalidWindow(NegativeSnapshot), got {err:?}"
    );
    let nodes: Vec<_> = store
        .nodes(NodeQuery {
            scope: Some(scope),
            ..Default::default()
        })
        .map(|r| r.expect("stream item"))
        .collect()
        .await;
    assert!(
        nodes.is_empty(),
        "a rejected min-start apply must leave zero writes, found {}",
        nodes.len()
    );
}

/// Port invariant (D2 — `SnapshotWindow` write-path validation, EDGE): the same
/// window gate rides `Edge::validate`. A batch whose EDGE carries a backward-
/// closed window is a typed [`StorageError::Validation`] reject on BOTH backends,
/// ZERO writes — the node arm is covered by the sibling test; this locks the
/// EDGE leg (`Edge::validate` → `SnapshotWindow::validate`) explicitly.
async fn apply_rejects_invalid_window_edge_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    let from = make_node(&artifact, "we-from", 1).core.id;
    let to = make_node(&artifact, "we-to", 1).core.id;
    let mut cs = make_changeset(scope.clone(), vec![]);
    cs.edges.push(Edge {
        from,
        to,
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("imports".into()),
        scope: scope.clone(),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        // Otherwise well-formed — the ONLY fault is the backward window.
        version: SnapshotWindow {
            snapshot_start: Snapshot::new(5),
            snapshot_end: Some(Snapshot::new(3)),
        },
    });
    let err = store
        .apply(cs)
        .await
        .expect_err("a backward-closed edge window must be rejected through the port");
    assert!(
        matches!(
            err,
            StorageError::Validation(ChangeSetError::Edge(EdgeError::InvalidWindow(
                ModelError::NonForwardVersion { start: 5, end: 3 }
            )))
        ),
        "backward-window edge reject must be the typed InvalidWindow(NonForwardVersion), got {err:?}"
    );
    let edges: Vec<_> = store
        .edges(EdgeQuery {
            scope: Some(scope),
            ..Default::default()
        })
        .map(|r| r.expect("stream item"))
        .collect()
        .await;
    assert!(
        edges.is_empty(),
        "a rejected backward-window edge apply must leave zero writes, found {}",
        edges.len()
    );
}

/// Port invariant (D2 — AF8 id↔scope coherence): the GENERAL write unit must
/// reject a NODE whose id is incoherent with its declared scope — here a
/// CORPUS-scoped node built under an ARTIFACT prefix — with the typed
/// [`StorageError::Validation`] carrying [`NodeError::IdScopeMismatch`] on BOTH
/// backends, ZERO writes. Rides `ChangeSet::validate` → `NodeCore::validate`.
/// The one production corpus-node shape (id under `corpus_concept_namespace()`)
/// still applies cleanly; only the incoherent mint is rejected. FAILS against a
/// pre-D2 model with no id↔scope check.
async fn apply_rejects_af8_id_scope_mismatch_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    use hylla_model::{NodeCore, NodeIdBuilder, corpus_concept_namespace};

    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();

    // Corpus scope, but id built under the ARTIFACT prefix — the AF8 violation.
    let incoherent = Node {
        core: NodeCore {
            id: NodeIdBuilder::new(&artifact).segment("concept").build(),
            scope: Scope::Corpus,
            kind: "concept.Concept".into(),
            name: "concept".into(),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(Snapshot::committed(1).expect("committed(1)")),
        enrichment: None,
        position: None,
    };
    // Batch scope = Corpus (single-scope batch parity); the node id is the fault.
    let err = store
        .apply(make_changeset(Scope::Corpus, vec![incoherent]))
        .await
        .expect_err("a corpus node under an artifact prefix must be rejected through the port");
    assert!(
        matches!(
            err,
            StorageError::Validation(ChangeSetError::Node(NodeError::IdScopeMismatch { .. }))
        ),
        "AF8 reject must be the typed IdScopeMismatch, got {err:?}"
    );
    let nodes: Vec<_> = store
        .nodes(NodeQuery {
            scope: Some(Scope::Corpus),
            ..Default::default()
        })
        .map(|r| r.expect("stream item"))
        .collect()
        .await;
    assert!(
        nodes.is_empty(),
        "a rejected AF8 apply must leave zero writes, found {}",
        nodes.len()
    );

    // The COHERENT corpus-node shape (id under corpus_concept_namespace()) applies.
    let coherent = Node {
        core: NodeCore {
            id: NodeIdBuilder::new(&corpus_concept_namespace())
                .segment("binary-search")
                .build(),
            scope: Scope::Corpus,
            kind: "concept.Concept".into(),
            name: "binary-search".into(),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(Snapshot::committed(1).expect("committed(1)")),
        enrichment: None,
        position: None,
    };
    store
        .apply(make_changeset(Scope::Corpus, vec![coherent]))
        .await
        .expect("the coherent corpus-namespace concept node must apply cleanly");
}

/// Port invariant (WF1-C1 — scope-ref non-emptiness): the GENERAL write unit
/// must reject a NODE whose declared `Scope::Artifact` ref carries an EMPTY
/// `artifact_id` — the struct-literal / serde bypass of `ArtifactRef::new`'s
/// guard, previously INVISIBLE to AF8 (an empty `artifact_id` renders a
/// degenerate `@branch` prefix an id can still sit coherently under). The reject
/// is the typed [`StorageError::Validation`] carrying
/// [`ChangeSetError::InvalidScope`] on BOTH backends, ZERO writes: a `ChangeSet`
/// is single-scope, so a node bearing the bad ref necessarily routes the whole
/// batch by it and the batch-scope guard is the reachable rejecter. Rides
/// `ChangeSet::validate` → `ArtifactRef::validate`. FAILS against a model whose
/// scope ref is never write-path-validated.
async fn apply_rejects_empty_scope_ref_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    use hylla_model::{NodeCore, NodeIdBuilder};

    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");

    // Empty `artifact_id` scope ref — `pub` fields bypass `ArtifactRef::new`.
    // Id built from the SAME ref (`@main/x`), coherent with the degenerate
    // `@main` prefix, so AF8 would PASS: the scope guard is the sole rejecter.
    let bad_ref = ArtifactRef {
        artifact_id: "".into(),
        branch: "main".into(),
    };
    let bad_scope = Scope::Artifact(bad_ref.clone());
    let node = Node {
        core: NodeCore {
            id: NodeIdBuilder::new(&bad_ref).segment("x").build(),
            scope: bad_scope.clone(),
            kind: "code.Function".into(),
            name: "x".into(),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(Snapshot::committed(1).expect("committed(1)")),
        enrichment: None,
        position: None,
    };
    let err = store
        .apply(make_changeset(bad_scope.clone(), vec![node]))
        .await
        .expect_err("an empty-artifact_id scope ref must be rejected through the port");
    assert!(
        matches!(
            err,
            StorageError::Validation(ChangeSetError::InvalidScope(ModelError::EmptyArtifactId))
        ),
        "empty-scope reject must be the typed InvalidScope(EmptyArtifactId), got {err:?}"
    );
    let nodes: Vec<_> = store
        .nodes(NodeQuery {
            scope: Some(bad_scope),
            ..Default::default()
        })
        .map(|r| r.expect("stream item"))
        .collect()
        .await;
    assert!(
        nodes.is_empty(),
        "a rejected empty-scope apply must leave zero writes, found {}",
        nodes.len()
    );
}

/// Port invariant (F2 — edge scope-ref non-emptiness, parity with the node
/// [`apply_rejects_empty_scope_ref_through_the_port`]): the GENERAL write unit
/// must reject an EDGE whose declared `Scope::Artifact` ref carries an EMPTY
/// `artifact_id` (the struct-literal / serde bypass of `ArtifactRef::new`). The
/// reject is the typed [`StorageError::Validation`] carrying
/// [`ChangeSetError::InvalidScope`] on BOTH backends, ZERO writes: the batch
/// routes by the same single scope the edge declares, and an empty-nodes batch
/// reaches no item guard at all. Rides `ChangeSet::validate` →
/// `ArtifactRef::validate`.
async fn apply_rejects_empty_scope_ref_edge_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();

    // Empty `artifact_id` scope ref — `pub` fields bypass `ArtifactRef::new`.
    let bad_ref = ArtifactRef {
        artifact_id: "".into(),
        branch: "main".into(),
    };
    let bad_scope = Scope::Artifact(bad_ref.clone());
    // Endpoints under a real artifact (edges are exempt from AF8 id↔scope
    // coherence — see `Edge::validate`); the ONLY fault is the empty scope ref.
    let from = make_node(&artifact, "we-from", 1).core.id;
    let to = make_node(&artifact, "we-to", 1).core.id;
    let mut cs = make_changeset(bad_scope.clone(), vec![]);
    cs.edges.push(Edge {
        from,
        to,
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("imports".into()),
        scope: bad_scope.clone(),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::committed(1).expect("committed(1)")),
    });
    let err = store
        .apply(cs)
        .await
        .expect_err("an empty-artifact_id edge scope ref must be rejected through the port");
    assert!(
        matches!(
            err,
            StorageError::Validation(ChangeSetError::InvalidScope(ModelError::EmptyArtifactId))
        ),
        "empty edge-scope reject must be the typed InvalidScope(EmptyArtifactId), got {err:?}"
    );
    let edges: Vec<_> = store
        .edges(EdgeQuery {
            scope: Some(bad_scope),
            ..Default::default()
        })
        .map(|r| r.expect("stream item"))
        .collect()
        .await;
    assert!(
        edges.is_empty(),
        "a rejected empty-edge-scope apply must leave zero writes, found {}",
        edges.len()
    );
}

/// Port invariant (F1 — close-the-class): `record_snapshot_version` is a durable
/// ArtifactRef-keyed write that does NOT cross `ChangeSet::validate`, so an
/// empty-field `ArtifactRef` (pub-field / serde bypass of `ArtifactRef::new`)
/// would mint a phantom mapping row on a `("", branch)` key. Both backends
/// reject FIRST with the typed [`StorageError::Validation`] carrying
/// [`NodeError::InvalidScope`], ZERO durable rows.
async fn record_snapshot_version_rejects_empty_scope_ref_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    let bad_ref = ArtifactRef {
        artifact_id: "".into(),
        branch: "main".into(),
    };
    let mapping = SnapshotVersion {
        snapshot: Snapshot::committed(1).expect("committed(1)"),
        version: Some(ReleaseStamp::semver_decimal(1)),
        label: None,
        git_hash: None,
    };
    let err = store
        .record_snapshot_version(&bad_ref, &mapping)
        .await
        .expect_err("an empty-artifact_id key must be rejected before any durable write");
    assert!(
        matches!(
            err,
            StorageError::Validation(ChangeSetError::Node(NodeError::InvalidScope(
                ModelError::EmptyArtifactId
            )))
        ),
        "empty-key mapping reject must be the typed InvalidScope(EmptyArtifactId), got {err:?}"
    );
    assert!(
        store
            .snapshot_versions(&bad_ref)
            .await
            .expect("read back")
            .is_empty(),
        "a rejected empty-key record_snapshot_version must leave zero mapping rows"
    );

    // G4: cover the OTHER empty-field arm at the port — a non-empty artifact_id
    // with an empty `branch` (`ArtifactRef::validate` checks artifact_id first,
    // then branch) must reject with the typed EmptyBranch, ZERO mapping rows.
    let empty_branch = ArtifactRef {
        artifact_id: "github.com/hylla-io/branchless".into(),
        branch: "".into(),
    };
    let err = store
        .record_snapshot_version(&empty_branch, &mapping)
        .await
        .expect_err("an empty-branch key must be rejected before any durable write");
    assert!(
        matches!(
            err,
            StorageError::Validation(ChangeSetError::Node(NodeError::InvalidScope(
                ModelError::EmptyBranch
            )))
        ),
        "empty-branch mapping reject must be the typed InvalidScope(EmptyBranch), got {err:?}"
    );
    assert!(
        store
            .snapshot_versions(&empty_branch)
            .await
            .expect("read back")
            .is_empty(),
        "a rejected empty-branch record_snapshot_version must leave zero mapping rows"
    );
}

/// Port invariant (F1 — close-the-class): `upsert_artifact` is a durable
/// ArtifactRef-keyed write outside any `ChangeSet::validate` path; an empty-field
/// key would mint a phantom bookkeeping row. Both backends reject with the typed
/// [`StorageError::Validation`] / [`NodeError::InvalidScope`], ZERO rows.
async fn upsert_artifact_rejects_empty_scope_ref_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    let bad_ref = ArtifactRef {
        artifact_id: "".into(),
        branch: "main".into(),
    };
    let meta = hylla_storage::ArtifactMeta {
        display_name: "x".into(),
        latest_version: Snapshot::committed(1).expect("committed(1)"),
        split_label: None,
        structural_only: false,
    };
    let err = store
        .upsert_artifact(&bad_ref, &meta)
        .await
        .expect_err("an empty-artifact_id key must be rejected before any durable write");
    assert!(
        matches!(
            err,
            StorageError::Validation(ChangeSetError::Node(NodeError::InvalidScope(
                ModelError::EmptyArtifactId
            )))
        ),
        "empty-key upsert reject must be the typed InvalidScope(EmptyArtifactId), got {err:?}"
    );
    assert!(
        store.list_artifacts().await.expect("list").is_empty(),
        "a rejected empty-key upsert_artifact must leave zero bookkeeping rows"
    );
}

/// Port invariant (F1 — close-the-class): `delete_artifact` is an ArtifactRef-keyed
/// durable mutation outside any `ChangeSet::validate` path; an empty-field key must
/// reject BEFORE the DELETE runs so it can neither be a phantom no-op nor (on an
/// adapter whose empty key aliased a real row) a mis-targeted delete. Both backends
/// reject with the typed [`StorageError::Validation`] / [`NodeError::InvalidScope`],
/// and a co-resident VALID artifact is untouched (zero effect).
async fn delete_artifact_rejects_empty_scope_ref_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    // Seed one VALID artifact so "zero effect" is observable, not vacuous.
    let good = test_artifact();
    let meta = hylla_storage::ArtifactMeta {
        display_name: "keep".into(),
        latest_version: Snapshot::committed(1).expect("committed(1)"),
        split_label: None,
        structural_only: false,
    };
    store
        .upsert_artifact(&good, &meta)
        .await
        .expect("seed a valid artifact");

    let bad_ref = ArtifactRef {
        artifact_id: "".into(),
        branch: "main".into(),
    };
    let err = store
        .delete_artifact(&bad_ref)
        .await
        .expect_err("an empty-artifact_id key must be rejected before any DELETE");
    assert!(
        matches!(
            err,
            StorageError::Validation(ChangeSetError::Node(NodeError::InvalidScope(
                ModelError::EmptyArtifactId
            )))
        ),
        "empty-key delete reject must be the typed InvalidScope(EmptyArtifactId), got {err:?}"
    );
    let rows = store.list_artifacts().await.expect("list");
    assert_eq!(
        rows.len(),
        1,
        "a rejected empty-key delete_artifact must leave the co-resident valid artifact intact"
    );
}

/// Port invariant (F1 — close-the-class): `advance_artifact_latest_version` is a
/// durable ArtifactRef-keyed write that SEEDS a bookkeeping row; an empty-field
/// key would seed a phantom row. Both backends reject with the typed
/// [`StorageError::Validation`] / [`NodeError::InvalidScope`] BEFORE the
/// working-band candidate guard, ZERO rows.
async fn advance_artifact_latest_version_rejects_empty_scope_ref_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    let bad_ref = ArtifactRef {
        artifact_id: "".into(),
        branch: "main".into(),
    };
    let err = store
        .advance_artifact_latest_version(&bad_ref, Snapshot::committed(1).expect("committed(1)"))
        .await
        .expect_err("an empty-artifact_id key must be rejected before any durable seed");
    assert!(
        matches!(
            err,
            StorageError::Validation(ChangeSetError::Node(NodeError::InvalidScope(
                ModelError::EmptyArtifactId
            )))
        ),
        "empty-key advance reject must be the typed InvalidScope(EmptyArtifactId), got {err:?}"
    );
    assert!(
        store.list_artifacts().await.expect("list").is_empty(),
        "a rejected empty-key advance_artifact_latest_version must leave zero bookkeeping rows"
    );
}

/// Port invariant (H4 — empty-key uniform at the port): `reconcile_working_band`
/// is an ArtifactRef-keyed sweep OUTSIDE any `ChangeSet::validate`
/// path. The empty-field guard is HOISTED into the trait DEFAULT (was
/// SQLite-local), so every adapter rejects a phantom
/// key with the typed [`StorageError::Validation`] / [`NodeError::InvalidScope`]
/// BEFORE any row surgery — a phantom ref never rides a sweep as a silent no-op.
async fn reconcile_working_band_rejects_empty_scope_ref_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    let bad_ref = ArtifactRef {
        artifact_id: "".into(),
        branch: "main".into(),
    };
    let err = store
        .reconcile_working_band(&bad_ref, 1)
        .await
        .expect_err("an empty-artifact_id key must be rejected before any sweep");
    assert!(
        matches!(
            err,
            StorageError::Validation(ChangeSetError::Node(NodeError::InvalidScope(
                ModelError::EmptyArtifactId
            )))
        ),
        "empty-key reconcile reject must be the typed InvalidScope(EmptyArtifactId), got {err:?}"
    );
}

/// `get_node`, the cursor-drained `nodes` stream, and one `nodes_page` call
/// against the same query must all agree on the same result set.
async fn get_node_stream_page_parity<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let nodes = make_many_nodes(&artifact, 5, 1);
    store
        .apply(make_changeset(scope.clone(), nodes.clone()))
        .await
        .expect("apply a well-formed 5-node batch");

    let first_id = nodes[0].core.id.clone();
    let got = store.get_node(&scope, &first_id).await.expect("get_node");
    assert_eq!(got.core.id, first_id);

    let q = NodeQuery {
        scope: Some(scope.clone()),
        ..Default::default()
    };
    let streamed: Vec<_> = store
        .nodes(q.clone())
        .map(|r| r.expect("stream item"))
        .collect()
        .await;
    assert_eq!(streamed.len(), nodes.len());

    let limit = NonZeroU32::new(100).expect("100 is non-zero");
    let page = store
        .nodes_page(q, limit, None)
        .await
        .expect("nodes_page with a limit larger than the fixture");
    assert_eq!(page.items.len(), nodes.len());
    assert!(
        !page.truncated,
        "limit exceeds row count, so this page must not be truncated"
    );

    let mut streamed_ids: Vec<_> = streamed.iter().map(|n| n.core.id.clone()).collect();
    let mut page_ids: Vec<_> = page.items.iter().map(|n| n.core.id.clone()).collect();
    streamed_ids.sort();
    page_ids.sort();
    assert_eq!(
        streamed_ids, page_ids,
        "the cursor-drained stream and a same-query page must return the identical result set"
    );
}

/// NO SILENT CAPS: an unlimited stream over a >100-row fixture
/// must return every row, and only an explicit `limit` may truncate a read —
/// with `truncated` reported, never silently.
async fn no_silent_cap_cursor_drain<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    const TOTAL: usize = 150;
    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let nodes = make_many_nodes(&artifact, TOTAL, 1);
    store
        .apply(make_changeset(scope.clone(), nodes))
        .await
        .expect("apply the >100-row fixture");

    let q = NodeQuery {
        scope: Some(scope.clone()),
        ..Default::default()
    };

    let streamed: Vec<_> = store
        .nodes(q.clone())
        .map(|r| r.expect("stream item"))
        .collect()
        .await;
    assert_eq!(
        streamed.len(),
        TOTAL,
        "an unlimited stream must return ALL {TOTAL} rows — no implicit page-size cap"
    );

    let small_limit = NonZeroU32::new(40).expect("40 is non-zero");
    let mut seen: HashSet<_> = HashSet::new();
    let mut after: Option<Cursor> = None;
    let mut pages = 0usize;
    loop {
        let page = store
            .nodes_page(q.clone(), small_limit, after.clone())
            .await
            .expect("nodes_page");
        pages += 1;
        for n in &page.items {
            seen.insert(n.core.id.clone());
        }
        if page.truncated {
            assert!(
                page.next_cursor.is_some(),
                "a truncated page must carry a resume cursor"
            );
            after = page.next_cursor;
        } else {
            assert_eq!(
                page.next_cursor, None,
                "a non-truncated page must not offer a cursor"
            );
            break;
        }
        assert!(
            pages <= TOTAL,
            "cursor-draining {TOTAL} rows at limit=40 must terminate"
        );
    }
    assert_eq!(
        seen.len(),
        TOTAL,
        "cursor-drained pages together must cover every row — explicit limit is the ONLY truncation"
    );
    assert!(
        pages > 1,
        "a {TOTAL}-row fixture with limit=40 must actually span multiple pages"
    );
}

/// Re-applying an earlier version for the same identity (same scope + node
/// id) must be rejected — forward-only ingest.
async fn forward_only_version_reject<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    let at_v2 = make_node(&artifact, "same-identity", 2);
    store
        .apply(make_changeset(scope.clone(), vec![at_v2]))
        .await
        .expect("apply at version 2");

    let at_v1 = make_node(&artifact, "same-identity", 1);
    let err = store
        .apply(make_changeset(scope, vec![at_v1]))
        .await
        .expect_err(
            "re-applying an earlier version for an already-open identity must be rejected, never silently accepted",
        );
    // The typed variant a forward-only reject maps to — the opaque `Backend`
    // wrapper (the adapter's `SqliteError::Snapshot`). There is no dedicated
    // port variant, so `Backend(_)` is the typed assertion; it
    // still excludes an unrelated `Validation`/`WorkingBandApply`/`CasDrift`.
    assert!(
        matches!(err, StorageError::Backend(_)),
        "forward-only reject must be the opaque Backend variant on both backends, got {err:?}"
    );
}

/// Real time-travel: upserting the same identity at a later version must
/// close the prior window (a physically-existing history row), and
/// `at` (as_of) reads must return that closed row, not HEAD.
async fn at_predicate_returns_closed_history_row<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let segment = "versioned-node";

    let mut v1_node = make_node(&artifact, segment, 1);
    v1_node.core.name = "name-at-v1".into();
    store
        .apply(make_changeset(scope.clone(), vec![v1_node.clone()]))
        .await
        .expect("apply v1");

    let mut v2_node = make_node(&artifact, segment, 2);
    v2_node.core.name = smol_str::SmolStr::from("name-at-v2");
    let report = store
        .apply(make_changeset(scope.clone(), vec![v2_node]))
        .await
        .expect("apply v2 over the same identity");
    assert!(
        report.windows_closed >= 1,
        "upserting the same identity at a later version must close the prior window (real time-travel), got windows_closed={}",
        report.windows_closed
    );

    let id = v1_node.core.id.clone();

    let head_q = NodeQuery {
        scope: Some(scope.clone()),
        ..Default::default()
    };
    let head_nodes: Vec<_> = store
        .nodes(head_q)
        .map(|r| r.expect("stream item"))
        .collect()
        .await;
    let head_node = head_nodes
        .iter()
        .find(|n| n.core.id == id)
        .expect("HEAD (snapshot=None) must still see the node");
    assert_eq!(head_node.core.name.as_str(), "name-at-v2");

    let as_of_v1 = NodeQuery {
        scope: Some(scope),
        snapshot: Some(SnapshotPredicate::at(Snapshot::new(1))),
        ..Default::default()
    };
    let v1_nodes: Vec<_> = store
        .nodes(as_of_v1)
        .map(|r| r.expect("stream item"))
        .collect()
        .await;
    let found = v1_nodes
        .iter()
        .find(|n| n.core.id == id)
        .expect("at(1) must return the closed history row, not nothing");
    assert_eq!(
        found.core.name.as_str(),
        "name-at-v1",
        "at(v) must resolve to the row whose window CONTAINED the requested snapshot, not HEAD"
    );
}

/// F2 port invariant (F-NEW-2): a WORKING-band row (`snapshot_start % SCALE !=
/// 0`, an in-flight GDD edit) is INVISIBLE to every committed-range/history
/// comparator (`Before`/`AtOrBefore`/`After`/`AtOrAfter`) yet still VISIBLE to
/// the EXACT `At(working)` read. Locked HERE, in the port suite, so ANY adapter
/// (the SQLite adapter AND a future Nebula seam) is held to it — uncommitted
/// keystrokes must never leak into a release range or a lagom-pinned
/// snapshot-bound authority read, on any backend.
///
/// One identity, two windows: committed band 1 `[1·SCALE, working)` then the
/// working `(1,1)` row a GDD first-edit `advance_working` mints
/// `[1·SCALE+1, ∞)`, closing the committed window at the working snapshot. The
/// working row arises ONLY via `advance_working` (the ratified model — a
/// `ChangeSet` `apply` can no longer land a working band; the SQLite adapter's
/// guard rejects it), so an adapter that does NOT back the working band cannot
/// host such a row at all: it returns [`StorageError::WorkingAdvanceUnsupported`]
/// and this read invariant is vacuous for it (asserted then skipped, never a
/// silent pass).
async fn working_band_hidden_from_ranges_visible_to_exact_at<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    let committed_snap = Snapshot::committed(1).expect("committed(1)");
    // A GDD first-edit advance from committed band 1 mints working(1,1).
    let working_snap = Snapshot::working(1, 1).expect("working(1,1)");

    let mut committed =
        make_located_node(&artifact, "band-thing", committed_snap.value(), REGION_HEX);
    committed.core.name = "committed-v1".into();
    store
        .apply(make_changeset(scope.clone(), vec![committed]))
        .await
        .expect("apply committed band-1 row");

    // The working row arises the ONLY way the ratified model permits: a GDD
    // first-edit `advance_working` (never a `ChangeSet` apply, which the SQLite
    // guard now rejects). It closes the committed window at working(1,1). An
    // adapter without the working band rejects loud — the invariant is vacuous
    // there, so assert the typed reject and stop (SKIP, never a false pass).
    let mut working = make_located_node(&artifact, "band-thing", 0, REGION_HEX);
    working.core.name = "wip".into();
    match store
        .advance_working(WorkingAdvance {
            node: working,
            expected_snapshot: committed_snap,
            expected_region_hash: HashHex::parse(REGION_HEX).expect("valid hex"),
        })
        .await
    {
        Ok(report) => assert!(report.first_edit, "committed open row ⇒ first edit"),
        Err(StorageError::WorkingAdvanceUnsupported) => return,
        Err(other) => panic!("unexpected working-advance error: {other}"),
    }

    let names = |pred: Option<SnapshotPredicate>| {
        let store = &store;
        let scope = scope.clone();
        async move {
            let mut got: Vec<String> = store
                .nodes(NodeQuery {
                    scope: Some(scope),
                    snapshot: pred,
                    ..Default::default()
                })
                .map(|r| r.expect("stream item").core.name.to_string())
                .collect()
                .await;
            got.sort();
            got
        }
    };

    // The working row's snapshot_start (1·SCALE+5) falls inside each committed
    // window, yet is excluded as working-band — only the committed row returns.
    for (pred, label) in [
        (
            SnapshotPredicate::AtOrAfter(committed_snap),
            ">= committed excludes working row",
        ),
        (
            SnapshotPredicate::After(Snapshot::committed(0).expect("committed(0)")),
            "> committed excludes working row",
        ),
        (
            SnapshotPredicate::Before(Snapshot::committed(2).expect("committed(2)")),
            "< committed excludes working row",
        ),
        (
            SnapshotPredicate::AtOrBefore(Snapshot::committed(2).expect("committed(2)")),
            "<= committed excludes working row",
        ),
    ] {
        assert_eq!(names(Some(pred)).await, vec!["committed-v1"], "{label}");
    }

    // But the EXACT working snapshot resolves the working row — a GDD session
    // reads its own in-flight state back.
    assert_eq!(
        names(Some(SnapshotPredicate::At(working_snap))).await,
        vec!["wip"],
        "At(working) sees the working-band row"
    );
    // And At(committed) still sees the now-closed committed row.
    assert_eq!(
        names(Some(SnapshotPredicate::At(committed_snap))).await,
        vec!["committed-v1"],
        "At(committed) sees the closed committed row"
    );
    // P1 no-vanish (D6), port-locked: a committed `At` BEYOND the
    // working end-stamp (committed(2) = 2·SCALE > working(1,1) = SCALE+1) still
    // resolves the committed original — the working end-stamp is a
    // not-yet-promoted first-edit close and must NOT hide committed truth from
    // committed time-travel. D6 narrows that honor with a committed-successor
    // `NOT EXISTS`, but here the ONLY successor is the OPEN working row
    // (non-committed) so the honor holds: a first-edited identity must not vanish
    // from committed as_of mid-session, on ANY working-band-capable adapter.
    assert_eq!(
        names(Some(SnapshotPredicate::At(
            Snapshot::committed(2).expect("committed(2)")
        )))
        .await,
        vec!["committed-v1"],
        "At(committed) beyond the working end-stamp still resolves the committed original (P1 no-vanish)"
    );
}

/// Port invariant: [`Storage::open_nodes_with_id_prefix`] answers with the open
/// rows under the prefix, in id order, and nothing else. A row just past the
/// range's end and one a shorter id than the prefix are the neighbours a wrong
/// bound would take, and a closed row is what a range missing the open-window
/// filter would.
async fn an_id_prefix_read_returns_only_the_open_rows_under_it<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let committed_1 = Snapshot::committed(1).expect("committed(1)");
    let committed_2 = Snapshot::committed(2).expect("committed(2)");
    let gone = make_located_node(&artifact, "pfx-gone", committed_1.value(), REGION_HEX);
    let first = make_node(&artifact, "pfx-a", committed_1.value());
    let second = make_node(&artifact, "pfx-b", committed_1.value());
    store
        .apply(make_changeset(
            scope.clone(),
            vec![
                gone,
                first.clone(),
                second.clone(),
                make_node(&artifact, "pfx.", committed_1.value()),
                make_node(&artifact, "pfx", committed_1.value()),
            ],
        ))
        .await
        .expect("seed");
    let later = make_node(&artifact, "pfx-c", committed_2.value());
    let mut evict = make_changeset(scope.clone(), vec![later.clone()]);
    evict.evict_file_paths.push("src/lib.rs".into());
    store.apply(evict).await.expect("evict one, mint one");

    let read: Vec<NodeId> = store
        .open_nodes_with_id_prefix(&scope, &format!("{artifact}/pfx-"))
        .map(|r| r.expect("node row").core.id)
        .collect()
        .await;
    assert_eq!(read, [first.core.id, second.core.id, later.core.id]);
}

/// Port invariant: [`Storage::node_ids`] answers with EXACTLY the ids
/// [`Storage::nodes`] answers with, for the SAME query, on every band that can
/// differ — HEAD, a committed pin, and a working pin. An id-only projection
/// exists to save the payload, never to change the row set, so an adapter that
/// overrides the default owes the row read's predicates; a divergence here is a
/// consumer answering a pinned question from the wrong set of nodes.
///
/// The fixture makes the three arms genuinely different: `gone` is evicted at
/// committed 2 (present at the earlier pin, absent at HEAD) and `post` is born
/// at committed 2 (present at HEAD, absent at the earlier pin), so an
/// implementation that ignored the pin would answer one set everywhere and fail
/// two arms. An adapter without the working band cannot host the third arm at
/// all — it returns [`StorageError::WorkingAdvanceUnsupported`] and the arm is
/// SKIPPED loudly, never silently passed.
async fn node_ids_match_the_row_read_at_head_committed_and_working<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let committed_1 = Snapshot::committed(1).expect("committed(1)");
    let committed_2 = Snapshot::committed(2).expect("committed(2)");

    // `gone` sits at make_located_node's own `src/lib.rs`; `kept` is moved off
    // that path so the eviction below retires exactly one of them.
    let gone = make_located_node(&artifact, "idp-gone", committed_1.value(), REGION_HEX);
    let mut kept = make_located_node(&artifact, "idp-kept", committed_1.value(), REGION_HEX);
    kept.core
        .locator
        .as_mut()
        .expect("make_located_node sets a locator")
        .file_path = "src/kept.rs".into();
    store
        .apply(make_changeset(
            scope.clone(),
            vec![gone.clone(), kept.clone()],
        ))
        .await
        .expect("seed gone+kept");

    let post = make_node(&artifact, "idp-post", committed_2.value());
    let mut evict = make_changeset(scope.clone(), vec![post.clone()]);
    evict.evict_file_paths.push("src/lib.rs".into());
    store.apply(evict).await.expect("evict gone, mint post");

    let ids = |pred: Option<SnapshotPredicate>| {
        let scope = scope.clone();
        async move {
            let q = NodeQuery {
                scope: Some(scope),
                snapshot: pred,
                ..Default::default()
            };
            let from_rows: HashSet<NodeId> = store
                .nodes(q.clone())
                .map(|r| r.expect("node row").core.id)
                .collect()
                .await;
            let from_ids: HashSet<NodeId> = store
                .node_ids(q)
                .map(|r| r.expect("node id"))
                .collect()
                .await;
            (from_rows, from_ids)
        }
    };

    let (head_rows, head_ids) = ids(None).await;
    assert_eq!(head_rows, head_ids, "HEAD: node_ids is the node read's ids");
    let (pinned_rows, pinned_ids) = ids(Some(SnapshotPredicate::At(committed_1))).await;
    assert_eq!(
        pinned_rows, pinned_ids,
        "committed pin: node_ids is the node read's ids"
    );

    // The two committed arms must actually disagree, or their agreement above
    // would hold for an implementation that ignored the pin entirely.
    assert!(
        pinned_rows.contains(&gone.core.id) && !head_rows.contains(&gone.core.id),
        "fixture must retire an id between the pin and HEAD"
    );
    assert!(
        head_rows.contains(&post.core.id) && !pinned_rows.contains(&post.core.id),
        "fixture must mint an id after the pin"
    );

    // The working row arises the only way the ratified model permits, on
    // `kept`'s own still-open committed window.
    let mut wip = make_located_node(&artifact, "idp-kept", 0, REGION_HEX);
    wip.core
        .locator
        .as_mut()
        .expect("make_located_node sets a locator")
        .file_path = "src/kept.rs".into();
    match store
        .advance_working(WorkingAdvance {
            node: wip,
            expected_snapshot: committed_1,
            expected_region_hash: HashHex::parse(REGION_HEX).expect("valid hex"),
        })
        .await
    {
        Ok(report) => assert!(report.first_edit, "committed open row ⇒ first edit"),
        Err(StorageError::WorkingAdvanceUnsupported) => {
            eprintln!(
                "storage_contract_suite: SKIP node_ids working-pin arm — adapter backs no \
                 working band"
            );
            return;
        }
        Err(other) => panic!("unexpected working-advance error: {other}"),
    }

    let working_snap = Snapshot::working(1, 1).expect("working(1,1)");
    let (working_rows, working_ids) = ids(Some(SnapshotPredicate::At(working_snap))).await;
    assert_eq!(
        working_rows, working_ids,
        "working pin: node_ids is the node read's ids"
    );
    assert!(
        !working_rows.contains(&post.core.id),
        "fixture's working pin must exclude the later committed id"
    );
}

/// Snapshot↔version mapping (F4 ruling): a recorded
/// `(snapshot, version, label, git_hash)` row reads back exactly (incl. a
/// legal `version: None` row for an artifact with no release notion);
/// re-recording the SAME `(artifact, branch, snapshot)` key is a
/// typed [`StorageError::SnapshotVersionConflict`] with zero overwrite, never
/// a silent replace (a wrong version/hash would poison the time-travel
/// deps-context query that depends on it).
async fn snapshot_version_mapping_roundtrip_and_conflict<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();

    // A SemverDecimal row at committed band 2.
    let full = SnapshotVersion {
        snapshot: Snapshot::committed(2).expect("committed(2)"),
        version: Some(ReleaseStamp::semver_decimal(42)),
        label: Some("v1.2.3".into()),
        git_hash: Some("deadbeef".into()),
    };
    store
        .record_snapshot_version(&artifact, &full)
        .await
        .expect("record SemverDecimal mapping row");

    // A GitOrdinal row at band 3 — proves the scheme discriminator round-trips
    // distinctly: a small ordinal value carries its own scheme, never
    // silently read back as SemverDecimal.
    let ordinal = SnapshotVersion {
        snapshot: Snapshot::committed(3).expect("committed(3)"),
        version: Some(ReleaseStamp::git_ordinal(3)),
        label: None,
        git_hash: Some("beefcafe".into()),
    };
    store
        .record_snapshot_version(&artifact, &ordinal)
        .await
        .expect("record GitOrdinal mapping row");

    // A version-NULL row is legal — proves NULL round-trips as
    // None, not Some(0), and its scheme column stays NULL (pairing).
    let null_version = SnapshotVersion {
        snapshot: Snapshot::committed(4).expect("committed(4)"),
        version: None,
        label: None,
        git_hash: Some("cafef00d".into()),
    };
    store
        .record_snapshot_version(&artifact, &null_version)
        .await
        .expect("record version-NULL mapping row");

    let rows = store
        .snapshot_versions(&artifact)
        .await
        .expect("read back mapping rows");
    assert!(
        rows.contains(&full) && rows.contains(&ordinal) && rows.contains(&null_version),
        "all three recorded rows must read back exactly (SemverDecimal, GitOrdinal, None)"
    );
    assert_eq!(
        rows.len(),
        3,
        "exactly the three recorded rows, no phantoms"
    );

    // Re-recording the SAME key fails LOUD and overwrites nothing.
    let clobber = SnapshotVersion {
        version: Some(ReleaseStamp::semver_decimal(99)),
        label: Some("WRONG".into()),
        git_hash: Some("f00dcafe".into()),
        ..full.clone()
    };
    let err = store
        .record_snapshot_version(&artifact, &clobber)
        .await
        .expect_err("re-recording the same (artifact,branch,snapshot) must be rejected");
    assert!(
        matches!(err, StorageError::SnapshotVersionConflict { .. }),
        "a duplicate mapping key must fail with the typed conflict variant, not a silent overwrite"
    );

    let after = store
        .snapshot_versions(&artifact)
        .await
        .expect("read back after conflict");
    assert!(
        after.contains(&full),
        "the conflicting record must have left the original row byte-intact"
    );
    assert_eq!(
        after.len(),
        3,
        "a rejected record must not add or replace a row"
    );
}

/// Keyword search over a real, previously-applied node must recall it, and
/// the vector capability — when the adapter advertises one via
/// `Storage::vector()` — must answer `top_k` without error. Exact vector
/// recall accuracy is adapter/embedder-specific and out of scope for this
/// generic port-level suite; this is a capability smoke check only.
async fn search_and_vector_recall_smoke<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let mut target = make_node(&artifact, "distinctive-search-target-xyz123", 1);
    target.core.content = Some("eligible initial embedding content".to_string());
    let target_id = target.core.id.clone();
    let initial_snapshot = target.version.snapshot_start;
    let initial_fingerprint = target.core.content_fingerprint();
    store
        .apply(make_changeset(scope.clone(), vec![target]))
        .await
        .expect("apply the search fixture");

    let q = SearchQuery {
        query: "distinctive-search-target-xyz123".to_string(),
        scope: Some(scope.clone()),
        ..Default::default()
    };
    let page = store.search(q).await.expect("search");
    assert!(
        page.items.iter().any(|h| h.id == target_id),
        "keyword search must recall a real, previously-applied node by name"
    );

    // Dim is a PARAMETER (dim-as-parameter ruling): the probe vector
    // is built at the adapter's CONFIGURED width (`vector.dim()`), never a
    // hardcoded `8`. An adapter that backs no vector index (or one left
    // unconfigured) probes `None` — a legitimate vector-less answer (Nebula
    // seam) that this generic port-level suite reports as SKIPPED, not a
    // failure.
    match store.vector() {
        Some(vector) => {
            let dim = vector.dim().get() as usize;
            // k >= 2 is LOAD-BEARING for the supersede leg below: with k=1 a
            // missing HEAD filter is UNDETECTABLE (the closed distance-0 row and
            // the open row share `node_id`, and LIMIT 1 caps both cases at one
            // hit that still passes `id == target_id`). k=2 makes a broken HEAD
            // filter return BOTH rows (len==2) → the `len == 1` assertion fails,
            // locking AC(e) HEAD-only through the port (top_k has no
            // GROUP BY/DISTINCT — two open rows would both surface).
            let k = NonZeroU32::new(2).expect("2 is non-zero");

            // WRITE THROUGH THE EXACT PORT: persist a distinctive first-axis
            // vector against the exact eligible node version/content observed
            // above. The raw band-zero snapshot is legitimate committed legacy
            // content under Snapshot's compatibility ruling.
            let mut embedding = vec![0.0_f32; dim];
            embedding[0] = 1.0;
            vector
                .apply_embedding_outcomes(
                    &scope,
                    vec![EmbeddingWrite {
                        node_id: target_id.clone(),
                        facet: EmbeddingFacet::Content,
                        expected_snapshot_start: initial_snapshot,
                        expected_content_fingerprint: initial_fingerprint,
                        outcome: EmbeddingOutcome::Embedded(embedding.clone()),
                    }],
                )
                .await
                .expect("exact initial embedding outcome through the port");

            // Recall the just-written HEAD vector through the port.
            let hits = vector
                .top_k(&embedding, k, Some(&scope))
                .await
                .expect("vector top_k must not error when the adapter advertises the capability");
            assert!(
                hits.iter().any(|h| h.id == target_id),
                "an embedding upserted through the port must be recalled by top_k at HEAD"
            );

            // Advance the REAL host node first; the exact outcome API cannot
            // invent vector lineage beyond the graph node it derives from.
            let mut advanced = make_node(&artifact, "distinctive-search-target-xyz123", 2);
            advanced.core.content = Some("eligible advanced embedding content".to_string());
            let advanced_snapshot = advanced.version.snapshot_start;
            let advanced_fingerprint = advanced.core.content_fingerprint();
            store
                .apply(make_changeset(scope.clone(), vec![advanced]))
                .await
                .expect("advance the host node through Storage::apply");

            // WG6 HEAD/history through the port: the later orthogonal vector
            // closes the prior vector window. Querying for the original still
            // yields exactly one HEAD row, never the closed historical row.
            let mut superseding = vec![0.0_f32; dim];
            superseding[dim - 1] = 1.0;
            vector
                .apply_embedding_outcomes(
                    &scope,
                    vec![EmbeddingWrite {
                        node_id: target_id.clone(),
                        facet: EmbeddingFacet::Content,
                        expected_snapshot_start: advanced_snapshot,
                        expected_content_fingerprint: advanced_fingerprint,
                        outcome: EmbeddingOutcome::Embedded(superseding.clone()),
                    }],
                )
                .await
                .expect("exact later embedding outcome through the port");
            let hits_after = vector
                .top_k(&embedding, k, Some(&scope))
                .await
                .expect("top_k after supersede");
            assert_eq!(
                hits_after.len(),
                1,
                "after supersede, top_k returns only the HEAD row through the port"
            );
            assert!(
                hits_after.iter().all(|h| h.id == target_id),
                "the recalled HEAD row is the superseding embedding's identity"
            );
            let superseding_hits = vector
                .top_k(&superseding, k, Some(&scope))
                .await
                .expect("top_k recalls the later exact HEAD vector");
            assert_eq!(superseding_hits.len(), 1, "one open vector after advance");
            assert_eq!(superseding_hits[0].id, target_id);
        }
        None => {
            eprintln!(
                "storage_contract_suite: SKIP vector recall — adapter backs no vector index \
                 (vector-less/unconfigured; capability probe returned None)"
            );
        }
    }
}

/// Port invariant (WG1 / AF7(e)/(d) ruling — eviction closes nodes + incident
/// edges): evicting a `file_path` closes the still-open NODE windows under it AND
/// the incident EDGE windows anchored to those retired nodes, on BOTH backends. A
/// node OUTSIDE the path survives, and an eviction carrying NO content is a LOUD
/// reject (the `EvictionRequiresVersion` analog the double previously lacked — it
/// silently DROPPED `evict_file_paths`).
async fn eviction_closes_nodes_and_incident_edges_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let v1 = Snapshot::committed(1).expect("committed 1").value();

    // `under` lives at `src/lib.rs` (make_located_node's path); `ext` has no
    // locator (not under any path) and must SURVIVE the eviction.
    let under = make_located_node(&artifact, "evc-under", v1, REGION_HEX);
    let ext = make_node(&artifact, "evc-ext", v1);
    let mut seed = make_changeset(scope.clone(), vec![under.clone(), ext.clone()]);
    seed.edges.push(Edge {
        from: ext.core.id.clone(),
        to: under.core.id.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("imports".into()),
        scope: scope.clone(),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::new(v1)),
    });
    store.apply(seed).await.expect("seed under+ext+edge");

    // Evict `src/lib.rs` in a batch that carries fresh content (so a write
    // version exists). `under` is retired; its incident edge closes too.
    let v2 = Snapshot::committed(2).expect("committed 2").value();
    let mut evict = make_changeset(scope.clone(), vec![make_node(&artifact, "evc-post", v2)]);
    evict.evict_file_paths.push("src/lib.rs".into());
    store.apply(evict).await.expect("eviction applies");

    // The under-path node is gone at HEAD; the external node survives.
    assert!(
        matches!(
            store.get_node(&scope, &under.core.id).await,
            Err(StorageError::NodeNotFound { .. })
        ),
        "the evicted under-path node must be closed at HEAD"
    );
    store
        .get_node(&scope, &ext.core.id)
        .await
        .expect("the external node must survive the eviction");

    // The incident edge (ext -> under) is closed — no open edge remains at HEAD.
    let open_edges: Vec<_> = store
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("edge stream item"))
        .collect()
        .await;
    assert!(
        open_edges.is_empty(),
        "the incident edge to the evicted node must be closed, found {open_edges:?}"
    );

    // Eviction with no content to establish a version is a LOUD reject.
    let store2 = mk().await;
    let store2: &dyn Storage = &store2;
    store2.ensure_schema().await.expect("ensure_schema");
    let mut empty = make_changeset(scope.clone(), Vec::new());
    empty.evict_file_paths.push("src/lib.rs".into());
    let err = store2
        .apply(empty)
        .await
        .expect_err("eviction with no content must be rejected");
    assert!(
        matches!(err, StorageError::Backend(_)),
        "eviction-requires-version surfaces as Backend on both backends, got {err:?}"
    );
}

/// Port invariant: eviction is SCOPE-FILTERED. Evicting a `file_path` under
/// scope A closes neither a same-`file_path` open row under scope B nor a
/// scope-B edge whose `from` is the evicted scope-A id (an edge's endpoint scope
/// is unvalidated by the model, so that edge is constructible). Matching on the
/// path alone, or retiring every edge incident to an evicted id, over-closes
/// both.
async fn eviction_is_scope_filtered_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let a = ArtifactRef::new("github.com/hylla-io/evict-scope-a", "main").expect("ref-a");
    let b = ArtifactRef::new("github.com/hylla-io/evict-scope-b", "main").expect("ref-b");
    let scope_a = Scope::Artifact(a.clone());
    let scope_b = Scope::Artifact(b.clone());
    let committed = Snapshot::committed(2).expect("committed 2");

    // Both artifacts carry a located node at the SAME file_path
    // (`make_located_node` places every node at `src/lib.rs`).
    let na = make_located_node(&a, "na", committed.value(), REGION_HEX);
    let na_id = na.core.id.clone();
    let nb = make_located_node(&b, "nb", committed.value(), REGION_HEX);
    let nb_id = nb.core.id.clone();
    let nb2 = make_node(&b, "nb2", committed.value());
    store
        .apply(make_changeset(scope_a.clone(), vec![na]))
        .await
        .expect("seed scope-A node");
    let mut seed_b = make_changeset(scope_b.clone(), vec![nb, nb2.clone()]);
    seed_b.edges.push(Edge {
        from: na_id,
        to: nb2.core.id.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("imports".into()),
        scope: scope_b.clone(),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(committed),
    });
    store.apply(seed_b).await.expect("seed scope-B node + edge");

    let mut evict = make_changeset(
        scope_a.clone(),
        vec![make_node(
            &a,
            "fresh",
            Snapshot::committed(3).expect("committed 3").value(),
        )],
    );
    evict.evict_file_paths.push("src/lib.rs".into());
    store.apply(evict).await.expect("scope-A eviction applies");

    let b_head = store
        .get_node(&scope_b, &nb_id)
        .await
        .expect("the scope-B row must survive a scope-A eviction");
    assert_eq!(
        b_head.version.snapshot_start, committed,
        "a scope-A eviction must not close a same-path row under scope B"
    );
    let b_edges: Vec<_> = store
        .edges(EdgeQuery {
            scope: Some(scope_b.clone()),
            snapshot: Some(SnapshotPredicate::AtOrBefore(committed)),
            ..Default::default()
        })
        .map(|r| r.expect("scope-B edge stream item"))
        .collect()
        .await;
    assert_eq!(
        b_edges.len(),
        1,
        "the scope-B edge row must survive a scope-A eviction, found {b_edges:?}"
    );
    assert!(
        b_edges[0].version.is_open(),
        "eviction must not close the foreign scope's stored row"
    );
}

/// Port invariant (F-D1-2 item 2, sol-5 construction B — the re-add skip is
/// OUTCOME-AWARE): a batch that BOTH evicts a `file_path` AND carries a
/// PRE-CLOSED (`snapshot_end` set) row for a node under that path must still let
/// eviction retire the node AND close its incident edges. The pre-fix id-only
/// re-add set counted the pre-closed row as "re-added", skipping the node in
/// `evict_paths` so it never entered the evicted set — leaving an incident edge
/// (NOT carried in the batch) OPEN at HEAD while its endpoint node was ABSENT: a
/// dangling open edge. Only a row RE-OPENING the identity (open window) is the
/// upsert's to close; a pre-closed restatement is not. Discriminating on BOTH
/// backends: the incident edge is OPEN pre-fix, CLOSED post-fix.
async fn eviction_preclosed_readd_still_closes_incident_edge_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let c1 = Snapshot::committed(1).expect("c1").value();
    let c2 = Snapshot::committed(2).expect("c2");
    let c3 = Snapshot::committed(3).expect("c3");

    // `victim` lives at src/lib.rs (make_located_node's path); `ext` has no
    // locator and must survive. Edge ext -> victim is OPEN and NOT re-added by
    // the eviction batch, so only the eviction's incident-close can retire it.
    let victim = make_located_node(&artifact, "pcr-victim", c1, REGION_HEX);
    let ext = make_node(&artifact, "pcr-ext", c1);
    let mut seed = make_changeset(scope.clone(), vec![victim.clone(), ext.clone()]);
    seed.edges.push(Edge {
        from: ext.core.id.clone(),
        to: victim.core.id.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("imports".into()),
        scope: scope.clone(),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::new(c1)),
    });
    store.apply(seed).await.expect("seed victim+ext+edge");

    // Evict src/lib.rs in a batch whose ONLY content is a PRE-CLOSED [c2,c3) row
    // for `victim` — a historical restatement, NOT a re-open. batch_version = c2
    // (the max snapshot_start), forward of the open c1 row.
    let mut restate = make_located_node(&artifact, "pcr-victim", c2.value(), REGION_HEX);
    restate.version = SnapshotWindow::open(c2).close(c3).expect("close [c2,c3)");
    let mut evict = make_changeset(scope.clone(), vec![restate]);
    evict.evict_file_paths.push("src/lib.rs".into());
    store
        .apply(evict)
        .await
        .expect("pre-closed re-add eviction applies");

    // `victim` is absent at HEAD (both the open c1 window and the restated
    // [c2,c3) window are closed); `ext` survives.
    assert!(
        matches!(
            store.get_node(&scope, &victim.core.id).await,
            Err(StorageError::NodeNotFound { .. })
        ),
        "the evicted victim must be absent at HEAD even when re-stated pre-closed"
    );
    store
        .get_node(&scope, &ext.core.id)
        .await
        .expect("the external node must survive");

    // THE DISCRIMINATOR: the incident edge must be CLOSED — no open edge at HEAD.
    // Pre-fix the pre-closed re-add kept `victim` out of the evicted set, so this
    // edge stayed OPEN (dangling), and this assertion failed.
    let open_edges: Vec<_> = store
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("edge stream item"))
        .collect()
        .await;
    assert!(
        open_edges.is_empty(),
        "incident edge to a pre-closed-re-added evicted node must be closed, found {open_edges:?}"
    );
}

/// Port invariant (AF7(a) — no overlapping windows on a heterogeneous batch):
/// re-ingesting an evicted path with a re-added identity at a LOWER version than
/// another batch node must NOT close the re-added identity's prior window at the
/// batch MAX (which would overlap the re-added row). The re-added identity is
/// closed at its OWN new version instead — at any `as_of` exactly ONE window
/// contains the point. Locked on BOTH backends; the pre-fix blanket close opened
/// two simultaneously-resolvable rows.
async fn eviction_reingest_no_overlapping_window_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    let v2 = Snapshot::committed(2).expect("c2").value();
    let v3 = Snapshot::committed(3).expect("c3").value();
    let v5 = Snapshot::committed(5).expect("c5").value();

    // Seed the located identity open at v2.
    let under = make_located_node(&artifact, "ovl-under", v2, REGION_HEX);
    store
        .apply(make_changeset(scope.clone(), vec![under.clone()]))
        .await
        .expect("seed under@v2");

    // Re-ingest: RE-ADD `under` at v3 (forward) alongside a HIGHER node@v5 (so the
    // batch MAX is v5), evicting the path. The re-added identity must be closed at
    // v3 by its own upsert, never at v5 by the eviction.
    let mut reingest = make_changeset(
        scope.clone(),
        vec![
            make_located_node(&artifact, "ovl-under", v3, REGION_HEX),
            make_node(&artifact, "ovl-higher", v5),
        ],
    );
    reingest.evict_file_paths.push("src/lib.rs".into());
    store.apply(reingest).await.expect("re-ingest applies");

    // At committed(4) exactly ONE window of `under` contains the point (the new
    // [v3, HEAD) row). The buggy blanket close left [v2, v5) open too → 2 rows.
    let v4 = Snapshot::committed(4).expect("c4");
    let at_four: Vec<_> = store
        .nodes(NodeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::At(v4)),
            ..Default::default()
        })
        .map(|r| r.expect("node stream item"))
        .filter(|n| {
            let is_under = n.core.id == under.core.id;
            async move { is_under }
        })
        .collect()
        .await;
    assert_eq!(
        at_four.len(),
        1,
        "exactly one window of the re-added identity may contain committed(4) — no overlap"
    );
}

/// Port invariant (F-D1 MIN-1 — re-added EDGE eviction skip, edge analog of the
/// node overlap guard): an eviction batch that RE-ADDS an incident edge at a LOWER
/// version than another batch node must NOT close the re-added edge at the batch
/// MAX via `close_incident_edges` — `apply_edge` owns closing it at its OWN new
/// version. Otherwise the incident close (`[old, MAX)`) and the re-added row
/// (`[new < MAX, HEAD)`) OVERLAP, resolving two edge windows at one `as_of`.
/// Locked on BOTH backends; also guards the F-D1 MIN-2 per-node indexed rewrite of
/// `close_incident_edges` kept the re-add skip.
async fn eviction_reingest_readded_edge_no_overlapping_window_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let v2 = Snapshot::committed(2).expect("c2").value();
    let v3 = Snapshot::committed(3).expect("c3").value();
    let v5 = Snapshot::committed(5).expect("c5").value();

    // `under` is located at src/lib.rs; `ext` (locator-less) survives. Edge
    // ext -> under is incident to the evicted node.
    let under = make_located_node(&artifact, "ree-under", v2, REGION_HEX);
    let ext = make_node(&artifact, "ree-ext", v2);
    let mk_edge = |version: i64| Edge {
        from: ext.core.id.clone(),
        to: under.core.id.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("imports".into()),
        scope: scope.clone(),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::new(version)),
    };
    let mut seed = make_changeset(scope.clone(), vec![under.clone(), ext.clone()]);
    seed.edges.push(mk_edge(v2));
    store.apply(seed).await.expect("seed under+ext+edge@v2");

    // Re-ingest: evict the path, RE-ADD `under` and the incident edge at v3, with a
    // HIGHER node@v5 driving the batch MAX. The re-added edge must be closed at v3
    // by its own upsert, NEVER at v5 by close_incident_edges.
    let mut reingest = make_changeset(
        scope.clone(),
        vec![
            make_located_node(&artifact, "ree-under", v3, REGION_HEX),
            make_node(&artifact, "ree-higher", v5),
        ],
    );
    reingest.edges.push(mk_edge(v3));
    reingest.evict_file_paths.push("src/lib.rs".into());
    store.apply(reingest).await.expect("re-ingest applies");

    // At committed(4) exactly ONE window of the edge contains the point (the new
    // [v3, HEAD) row). A non-skipping incident close leaves [v2, v5) open too → 2.
    let v4 = Snapshot::committed(4).expect("c4");
    let at_four: Vec<_> = store
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::At(v4)),
            ..Default::default()
        })
        .map(|r| r.expect("edge stream item"))
        .filter(|e| {
            let is_edge = e.from == ext.core.id && e.to == under.core.id;
            async move { is_edge }
        })
        .collect()
        .await;
    assert_eq!(
        at_four.len(),
        1,
        "exactly one window of the re-added edge may contain committed(4) — no overlap"
    );
}

/// Port invariant (fixB / sol-d1-1 — edge liveness by RESTATEMENT, not node
/// eviction): a re-ingest that EVICTS a path, RE-ADDS a node under it (KEPT at
/// HEAD), and DROPS one of that node's OUTBOUND edges must CLOSE the dropped edge
/// — both endpoints stay live, so the read-side dangling filter cannot hide it.
/// Pre-fix the re-added-open node was skipped in `evict_paths`, never seeding
/// `close_incident_edges`, so the dropped edge stayed OPEN at HEAD forever.
/// DISCRIMINATOR (also locks the OUTBOUND-only variant): a co-existing INBOUND
/// edge the re-ingest does NOT restate must SURVIVE — a sibling file still
/// declares it, so closing it would wrongly retire a live edge. Both backends.
async fn eviction_reingest_readded_node_drops_outbound_edge_closes_it_through_the_port<S, F, Fut>(
    mk: &F,
) where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let v2 = Snapshot::committed(2).expect("c2").value();
    let v3 = Snapshot::committed(3).expect("c3").value();
    let v5 = Snapshot::committed(5).expect("c5").value();

    // `kept` lives at src/lib.rs (the re-ingested path); `ext` is locator-less
    // (survives, and its file still declares the inbound edge).
    let kept = make_located_node(&artifact, "rrn-kept", v2, REGION_HEX);
    let ext = make_node(&artifact, "rrn-ext", v2);
    let outbound = |version: i64| Edge {
        from: kept.core.id.clone(),
        to: ext.core.id.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("imports".into()),
        scope: scope.clone(),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::new(version)),
    };
    let inbound = Edge {
        from: ext.core.id.clone(),
        to: kept.core.id.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("imports".into()),
        scope: scope.clone(),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::new(v2)),
    };
    let mut seed = make_changeset(scope.clone(), vec![kept.clone(), ext.clone()]);
    seed.edges.push(outbound(v2));
    seed.edges.push(inbound);
    store
        .apply(seed)
        .await
        .expect("seed kept+ext+outbound+inbound@v2");

    // Re-ingest src/lib.rs: RE-ADD `kept` open at v3 with a HIGHER node@v5 driving
    // the batch MAX. DROP the outbound edge (NOT restated); the inbound edge is a
    // sibling file's and is likewise absent here — it must NOT be closed.
    let mut reingest = make_changeset(
        scope.clone(),
        vec![
            make_located_node(&artifact, "rrn-kept", v3, REGION_HEX),
            make_node(&artifact, "rrn-higher", v5),
        ],
    );
    reingest.evict_file_paths.push("src/lib.rs".into());
    store.apply(reingest).await.expect("re-ingest applies");

    // Both endpoints are PRESENT at HEAD (the node was kept, not retired).
    store
        .get_node(&scope, &kept.core.id)
        .await
        .expect("kept survives the re-ingest");
    store
        .get_node(&scope, &ext.core.id)
        .await
        .expect("ext survives");

    // The DROPPED outbound edge is CLOSED; the INBOUND edge SURVIVES — exactly one
    // open edge remains at HEAD, and it is the inbound one.
    let open_edges: Vec<_> = store
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("edge stream item"))
        .collect()
        .await;
    assert_eq!(
        open_edges.len(),
        1,
        "dropped outbound edge must close; inbound edge must survive, found {open_edges:?}"
    );
    let survivor = &open_edges[0];
    assert!(
        survivor.from == ext.core.id && survivor.to == kept.core.id,
        "the one surviving open edge must be the INBOUND ext->kept, got {survivor:?}"
    );
}

/// Port invariant: a batch that carries one open edge of a node it does not
/// restate CLOSED, from that edge's own open start, closes that edge in place
/// and nothing else. The node keeps its row, its other edge stays open, and an
/// edge the batch adds opens. Evicting a path the node is not under changes
/// none of that: the node is not restated, so none of its edges is retired.
/// This is how a re-ingest writes an edge change of a node whose bytes did not
/// change. Both backends.
async fn a_closed_edge_of_a_node_left_out_closes_only_that_edge_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    for evicting in [false, true] {
        let store = mk().await;
        let store: &dyn Storage = &store;
        store.ensure_schema().await.expect("ensure_schema");
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let c2 = Snapshot::committed(2).expect("c2");
        let c3 = Snapshot::committed(3).expect("c3");
        let from = make_node(&artifact, "ec-from", c2.value());
        let gone = make_node(&artifact, "ec-gone", c2.value());
        let stays = make_node(&artifact, "ec-stays", c2.value());
        let added = make_node(&artifact, "ec-added", c2.value());
        // Located at src/lib.rs, which the evicting case evicts.
        let other = make_located_node(&artifact, "ec-other", c2.value(), REGION_HEX);
        let calls = |to: &Node, start: Snapshot| Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("calls".into()),
            scope: scope.clone(),
            algo_provenance: "lsp@0.1.0".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(start),
        };
        let mut seed = make_changeset(
            scope.clone(),
            vec![
                from.clone(),
                gone.clone(),
                stays.clone(),
                added.clone(),
                other,
            ],
        );
        seed.edges = vec![calls(&gone, c2), calls(&stays, c2)];
        store.apply(seed).await.expect("seed");

        let mut closed = calls(&gone, c2);
        closed.version = SnapshotWindow::open(c2).close(c3).expect("forward");
        let mut batch = make_changeset(scope.clone(), Vec::new());
        batch.edges = vec![closed.clone(), calls(&added, c3)];
        if evicting {
            batch.evict_file_paths.push("src/lib.rs".into());
        }
        let report = store.apply(batch).await.expect("the batch applies");
        assert_eq!(
            report.windows_closed,
            1 + u64::from(evicting),
            "evicting {evicting}: the edge, and the evicted node when evicting"
        );

        let kept = store
            .get_node(&scope, &from.core.id)
            .await
            .expect("the node keeps its row");
        assert_eq!(
            kept.version,
            SnapshotWindow::open(c2),
            "evicting {evicting}"
        );
        let mut open: Vec<(NodeId, Snapshot)> = store
            .edges(EdgeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            })
            .map(|row| row.expect("edge"))
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .filter(|edge| edge.from == from.core.id)
            .map(|edge| (edge.to, edge.version.snapshot_start))
            .collect();
        open.sort();
        let mut expected = vec![(stays.core.id.clone(), c2), (added.core.id.clone(), c3)];
        expected.sort();
        assert_eq!(open, expected, "evicting {evicting}");
        let history: Vec<Edge> = store
            .edges(EdgeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::AtOrAfter(c2)),
                ..Default::default()
            })
            .map(|row| row.expect("edge"))
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .filter(|edge| edge.to == gone.core.id)
            .collect();
        assert_eq!(
            history,
            [closed.clone()],
            "evicting {evicting}: one row, closed in place"
        );
    }
}

/// EXACT production per-file holder shape, replicated from hylla-ingest's
/// builder (`crates/hylla-ingest/src/builder/code.rs` `file_node`): kind
/// `file.Source`, **`locator: None`** (file nodes are never byte-addressable — the
/// adapter stores `file_path` NULL), whole-file `content`, `veracity: None`,
/// OPEN window. Replicated rather than imported because `hylla-test-support`
/// cannot depend on `hylla-ingest` (dependency cycle); byte-shape verified
/// against the builder — the `locator: None` field IS the fixB P1a lock
/// (path-keyed seeding can never see this node), re-verify vs the builder
/// before changing any field.
fn make_file_node(artifact: &ArtifactRef, segment: &str, content: &str, version: i64) -> Node {
    let mut node = make_node(artifact, segment, version);
    node.core.kind = hylla_model::node::SOURCE_FILE_KIND.into();
    node.core.content = Some(content.to_string());
    node
}

/// Port invariant (fixB P1a — the REAL ingest shape; IDENTITY-seeded readded
/// close): production `file.Source` nodes are LOCATOR-LESS ([`make_file_node`]),
/// so the readded-open outbound close MUST seed by NODE IDENTITY from the
/// batch, never from the evicted path's open rows — a NULL-`file_path` node can
/// never match a path query. Shape mirrors a per-file re-ingest exactly:
/// locator-less file node + LOCATED decl child + builder `contains` (file→decl,
/// `hylla-ingest.code_builder@0.1.0`) + xfile `imports` (file→file,
/// `hylla-ingest.xfile_imports@0.2.0`). The re-ingest KEEPS file + decl
/// (re-stated open), RESTATES `contains`, DROPS `imports` (the `use` line was
/// deleted) → the dropped `imports` edge must CLOSE; the restated `contains`
/// edge and the sibling file node survive. Pre-P1a-fix the locator-less file
/// node never entered the seed set and the dropped `imports` edge stayed OPEN
/// at HEAD forever — the flagship class the readded close was built for (the
/// prior test's located from-node was a strawman that hid it). Both backends.
async fn eviction_reingest_locatorless_file_node_drops_imports_edge_closes_it_through_the_port<
    S,
    F,
    Fut,
>(
    mk: &F,
) where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let v2 = Snapshot::committed(2).expect("c2").value();
    let v3 = Snapshot::committed(3).expect("c3").value();
    let v5 = Snapshot::committed(5).expect("c5").value();

    // `file_a` = the re-ingested file (locator-less, builder shape); `file_b` =
    // the import target file (a sibling path, not evicted); `decl` = file_a's
    // located child at src/lib.rs (make_located_node's path).
    let file_a = make_file_node(
        &artifact,
        "src-lib-rs",
        "use crate::other;\npub fn kept() {}\n",
        v2,
    );
    let file_b = make_file_node(&artifact, "src-other-rs", "pub fn thing() {}\n", v2);
    let decl = make_located_node(&artifact, "src-lib-rs--kept", v2, REGION_HEX);
    // Builder `contains` shape (code.rs `contains_edge`): Contains family, NO
    // relation_kind (the family's null verb), code_builder provenance.
    let contains = |version: i64| Edge {
        from: file_a.core.id.clone(),
        to: decl.core.id.clone(),
        edge_family: EdgeFamily::Contains,
        relation_kind: None,
        scope: scope.clone(),
        algo_provenance: "hylla-ingest.code_builder@0.1.0".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::new(version)),
    };
    // XH2 `imports` shape (code.rs `imports_edge`, Resolved tier).
    let imports = Edge {
        from: file_a.core.id.clone(),
        to: file_b.core.id.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("imports".into()),
        scope: scope.clone(),
        algo_provenance: "hylla-ingest.xfile_imports@0.2.0".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::new(v2)),
    };
    let mut seed = make_changeset(
        scope.clone(),
        vec![file_a.clone(), file_b.clone(), decl.clone()],
    );
    seed.edges.push(contains(v2));
    seed.edges.push(imports);
    store
        .apply(seed)
        .await
        .expect("seed file_a+file_b+decl+contains+imports@v2");

    // Re-ingest src/lib.rs: re-state file_a + decl OPEN at v3, RESTATE
    // `contains`, DROP `imports`; a higher node@v5 drives the batch MAX (so the
    // dropped-edge close runs at MAX, the production heterogeneous shape).
    let mut reingest = make_changeset(
        scope.clone(),
        vec![
            make_file_node(&artifact, "src-lib-rs", "pub fn kept() {}\n", v3),
            make_located_node(&artifact, "src-lib-rs--kept", v3, REGION_HEX),
            make_node(&artifact, "lfn-higher", v5),
        ],
    );
    reingest.edges.push(contains(v3));
    reingest.evict_file_paths.push("src/lib.rs".into());
    store.apply(reingest).await.expect("re-ingest applies");

    // Every kept node is PRESENT at HEAD (nothing was retired).
    for id in [&file_a.core.id, &file_b.core.id, &decl.core.id] {
        store
            .get_node(&scope, id)
            .await
            .expect("kept nodes survive the re-ingest");
    }

    // THE P1a DISCRIMINATOR: exactly ONE open edge remains — the restated
    // `contains`. The dropped `imports` edge is CLOSED; pre-fix it stayed OPEN
    // (the locator-less file node never seeded the readded close).
    let open_edges: Vec<_> = store
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("edge stream item"))
        .collect()
        .await;
    assert_eq!(
        open_edges.len(),
        1,
        "dropped imports must close; restated contains survives, found {open_edges:?}"
    );
    let survivor = &open_edges[0];
    assert!(
        survivor.from == file_a.core.id
            && survivor.to == decl.core.id
            && survivor.edge_family == EdgeFamily::Contains,
        "the one surviving open edge must be the restated contains file_a->decl, got {survivor:?}"
    );
}

/// Port invariant (fixB QA-MAJOR — ownership gate: edge liveness by restatement
/// SCOPED to ingest-owned families). The readded-open outbound close must be
/// PROVENANCE/KIND-AWARE: a structural re-ingest of a file OWNS + re-emits only
/// its own outbound edge kinds (`contains`/`imports`/`references`), so a
/// CROSS-SURFACE outbound edge it never authored — here a hylla-concept
/// artifact-scope `expresses` edge FROM the re-ingested node — must SURVIVE the
/// re-ingest. The naive fix closed EVERY outbound edge on a kept node, silently
/// retiring concept edges on routine re-ingest. This locks selectivity: the
/// co-existing ingest-owned `imports` edge (also dropped) DOES close, proving the
/// gate discriminates by kind, not a blanket skip. The from-node is a
/// LOCATOR-LESS `file.Source` (the P1a production shape, [`make_file_node`]) so
/// the gate is proven on the identity-seeded path, not the located strawman.
/// Both backends.
async fn eviction_reingest_readded_node_keeps_cross_surface_outbound_edge_through_the_port<
    S,
    F,
    Fut,
>(
    mk: &F,
) where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let v2 = Snapshot::committed(2).expect("c2").value();
    let v3 = Snapshot::committed(3).expect("c3").value();
    let v5 = Snapshot::committed(5).expect("c5").value();

    // `kept` = the re-ingested file's LOCATOR-LESS `file.Source` node (P1a real
    // shape — never findable by a path query); `ext` is the imports target;
    // `cpt` stands in for a concept node the expresses edge points at.
    let kept = make_file_node(&artifact, "xkeep", "pub fn kept() {}\n", v2);
    let ext = make_node(&artifact, "ximp-target", v2);
    let cpt = make_node(&artifact, "xconcept", v2);
    // Structural-ingest-OWNED outbound edge (imports) — a DROP on re-ingest.
    let imports = Edge {
        from: kept.core.id.clone(),
        to: ext.core.id.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("imports".into()),
        scope: scope.clone(),
        algo_provenance: "hylla-ingest.xfile_imports@0.2.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::new(v2)),
    };
    // CROSS-SURFACE outbound edge (hylla-concept `expresses`, artifact-scope,
    // human-curated provenance) — NOT owned by structural ingest, MUST survive.
    let expresses = Edge {
        from: kept.core.id.clone(),
        to: cpt.core.id.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("expresses".into()),
        scope: scope.clone(),
        algo_provenance: "human-curated".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::new(v2)),
    };
    let mut seed = make_changeset(scope.clone(), vec![kept.clone(), ext, cpt.clone()]);
    seed.edges.push(imports);
    seed.edges.push(expresses);
    store
        .apply(seed)
        .await
        .expect("seed kept+targets+imports+expresses@v2");

    // Re-ingest src/lib.rs: RE-STATE `kept` open at v3 with a higher node@v5
    // driving the batch MAX. RESTATE NEITHER edge — both are absent from the
    // batch. `kept` stays locator-less, so ONLY the identity-seeded readded
    // close can probe its outbound edges.
    let mut reingest = make_changeset(
        scope.clone(),
        vec![
            make_file_node(&artifact, "xkeep", "pub fn kept() {}\n", v3),
            make_node(&artifact, "xhigher", v5),
        ],
    );
    reingest.evict_file_paths.push("src/lib.rs".into());
    store.apply(reingest).await.expect("re-ingest applies");

    // Exactly one open edge remains: the CROSS-SURFACE `expresses` edge. The
    // ingest-owned `imports` edge closed; the concept edge survived.
    let open_edges: Vec<_> = store
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("edge stream item"))
        .collect()
        .await;
    assert_eq!(
        open_edges.len(),
        1,
        "ingest-owned imports must close; cross-surface expresses must survive, found {open_edges:?}"
    );
    let survivor = &open_edges[0];
    assert!(
        survivor.from == kept.core.id
            && survivor.to == cpt.core.id
            && survivor.relation_kind.as_deref() == Some("expresses"),
        "the one surviving open edge must be the concept expresses kept->cpt, got {survivor:?}"
    );
}

/// Port invariant: every language-server verb a re-ingest re-asks — `calls`,
/// `implements`, `re-exports` — is ingest-owned, so an answer that no longer
/// comes CLOSES the edge from the re-stated node. Left open, a type would keep
/// waiting on a trait it no longer implements, and a barrel on a name it no
/// longer forwards. The restated edge of each verb stays open. Both backends.
async fn eviction_reingest_readded_node_drops_language_server_edges_closes_them_through_the_port<
    S,
    F,
    Fut,
>(
    mk: &F,
) where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let v2 = Snapshot::committed(2).expect("c2").value();
    let v3 = Snapshot::committed(3).expect("c3").value();
    let v5 = Snapshot::committed(5).expect("c5").value();

    let kept = make_file_node(&artifact, "lspkeep", "pub use a::B;\n", v2);
    let dropped = make_node(&artifact, "lsp-dropped", v2);
    let restated = make_node(&artifact, "lsp-restated", v2);
    let edge = |to: &Node, verb: &str, at: i64| Edge {
        from: kept.core.id.clone(),
        to: to.core.id.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some(verb.into()),
        scope: scope.clone(),
        algo_provenance: "lsp.definition@0.1.0".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::new(at)),
    };
    const VERBS: [&str; 3] = ["calls", "implements", "re-exports"];
    let mut seed = make_changeset(
        scope.clone(),
        vec![kept.clone(), dropped.clone(), restated.clone()],
    );
    for verb in VERBS {
        seed.edges.push(edge(&dropped, verb, v2));
        seed.edges.push(edge(&restated, verb, v2));
    }
    store.apply(seed).await.expect("seed kept + both targets");

    let mut reingest = make_changeset(
        scope.clone(),
        vec![
            make_file_node(&artifact, "lspkeep", "pub use a::B;\n", v3),
            make_node(&artifact, "lsp-dropped", v3),
            make_node(&artifact, "lsp-restated", v3),
            make_node(&artifact, "lsp-higher", v5),
        ],
    );
    for verb in VERBS {
        reingest.edges.push(edge(&restated, verb, v3));
    }
    reingest.evict_file_paths.push("src/lib.rs".into());
    store.apply(reingest).await.expect("re-ingest applies");

    let open: std::collections::BTreeSet<(String, String)> = store
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            from: Some(kept.core.id.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("edge stream item"))
        .map(|e| {
            (
                e.relation_kind.as_deref().unwrap_or("").to_owned(),
                e.to.to_string(),
            )
        })
        .collect()
        .await;
    let expected: std::collections::BTreeSet<(String, String)> = VERBS
        .iter()
        .map(|verb| ((*verb).to_owned(), restated.core.id.to_string()))
        .collect();
    assert_eq!(
        open, expected,
        "each dropped language-server edge must close and each restated one stay open"
    );
}

/// Port invariant (fixB4 — the `("depends_on","depends_on")` ownership pair): a
/// within-corpus lockfile dep edge (hylla-deps `nav.rs`, `EdgeFamily::DependsOn` +
/// `relation_kind = "depends_on"`) is authored FROM a STABLE `deps.Package` node and
/// folded into the SAME evicting structural-ingest `apply`. A cargo-update re-ingest
/// RE-STATES package X (stable `dep_package_id` ⇒ `readded_present`) but the lockfile
/// now DROPS the X→Y-old edge while RE-STATING X→Z. Before fixB4 the pair was absent
/// from `INGEST_OWNED_OUTBOUND_KINDS`, so the readded-open outbound gate skipped it →
/// the dropped `depends_on` stayed OPEN at HEAD forever (both endpoints live, so the
/// read-side dangling filter cannot drop it either). This locks the fix: the DROPPED
/// dep edge CLOSES, the RE-STATED dep edge SURVIVES, every package node stays present.
/// The `deps.Package` nodes are LOCATOR-LESS (nav.rs `locator: None`), so only the
/// identity-seeded readded close can probe them (mirrors fixB P1a). Both backends.
async fn eviction_reingest_deps_package_drops_depends_on_edge_closes_it_through_the_port<
    S,
    F,
    Fut,
>(
    mk: &F,
) where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let v2 = Snapshot::committed(2).expect("c2").value();
    let v3 = Snapshot::committed(3).expect("c3").value();
    let v5 = Snapshot::committed(5).expect("c5").value();

    // `deps.Package.<Eco>` shape from hylla-deps `nav.rs` (`build_dependency_graph`):
    // locator-less package node (identity = stable `dep_package_id`), so only the
    // identity-seeded readded close can reach its outbound edges.
    let dep_package = |segment: &str, version: i64| -> Node {
        let mut n = make_node(&artifact, segment, version);
        n.core.kind = "deps.Package.Cargo".into();
        n
    };
    // `depends_on` dep edge shape from nav.rs: DependsOn family, verb "depends_on",
    // `hylla-deps@<ver>` provenance, Extracted (a lockfile pin is an exact fact).
    let depends_on = |from: &NodeId, to: &NodeId, version: i64| -> Edge {
        Edge {
            from: from.clone(),
            to: to.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("depends_on".into()),
            scope: scope.clone(),
            algo_provenance: "hylla-deps@0.1.0".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::new(version)),
        }
    };

    // pkg_x depends on pkg_y (to be DROPPED) and pkg_z (to be RE-STATED).
    let pkg_x = dep_package("deps-package--Cargo--x--1-0-0", v2);
    let pkg_y = dep_package("deps-package--Cargo--y--1-0-0", v2);
    let pkg_z = dep_package("deps-package--Cargo--z--1-0-0", v2);
    let mut seed = make_changeset(
        scope.clone(),
        vec![pkg_x.clone(), pkg_y.clone(), pkg_z.clone()],
    );
    seed.edges
        .push(depends_on(&pkg_x.core.id, &pkg_y.core.id, v2));
    seed.edges
        .push(depends_on(&pkg_x.core.id, &pkg_z.core.id, v2));
    store
        .apply(seed)
        .await
        .expect("seed packages + x->y + x->z @v2");

    // Cargo-update re-ingest: RE-STATE all three packages OPEN at v3, RE-STATE x->z,
    // DROP x->y (the dep is gone from the new lockfile). A higher node@v5 drives the
    // batch MAX (the dropped edge closes at MAX — production heterogeneous shape). The
    // evicting batch is what triggers the identity-seeded readded-open probe.
    let mut reingest = make_changeset(
        scope.clone(),
        vec![
            dep_package("deps-package--Cargo--x--1-0-0", v3),
            dep_package("deps-package--Cargo--y--1-0-0", v3),
            dep_package("deps-package--Cargo--z--1-0-0", v3),
            make_node(&artifact, "dep-higher", v5),
        ],
    );
    reingest
        .edges
        .push(depends_on(&pkg_x.core.id, &pkg_z.core.id, v3));
    reingest.evict_file_paths.push("Cargo.lock".into());
    store.apply(reingest).await.expect("re-ingest applies");

    // Every package node is PRESENT at HEAD (packages are kept, not retired).
    for id in [&pkg_x.core.id, &pkg_y.core.id, &pkg_z.core.id] {
        store
            .get_node(&scope, id)
            .await
            .expect("kept deps.Package survives the re-ingest");
    }

    // THE fixB4 DISCRIMINATOR: exactly ONE open dep edge remains — the RE-STATED
    // x->z. The dropped x->y `depends_on` edge is CLOSED; pre-fix it stayed OPEN.
    let open_edges: Vec<_> = store
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("edge stream item"))
        .collect()
        .await;
    assert_eq!(
        open_edges.len(),
        1,
        "dropped x->y depends_on must close; restated x->z survives, found {open_edges:?}"
    );
    let survivor = &open_edges[0];
    assert!(
        survivor.from == pkg_x.core.id
            && survivor.to == pkg_z.core.id
            && survivor.relation_kind.as_deref() == Some("depends_on"),
        "the one surviving open edge must be the restated depends_on x->z, got {survivor:?}"
    );
}

/// Port invariant (fixB / sol-d1-8 — `windows_closed` honest count): a plain
/// `apply` that RE-STATES a node's currently-OPEN window as PRE-CLOSED at the
/// SAME `snapshot_start` closes that window via the ON CONFLICT upsert (the open
/// row's `snapshot_end` NULL → set). `ApplyReport.windows_closed` must COUNT that
/// real open→closed transition — pre-fix `close_open_node_window` returned 0 on
/// its same-start branch, silently UNDER-reporting the close. Both backends.
async fn samestart_preclosed_restatement_counts_windows_closed_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let c2 = Snapshot::committed(2).expect("c2");
    let c3 = Snapshot::committed(3).expect("c3");

    // Seed the identity OPEN at c2.
    let x = make_node(&artifact, "wc-x", c2.value());
    store
        .apply(make_changeset(scope.clone(), vec![x.clone()]))
        .await
        .expect("seed x open@c2");

    // Re-state the SAME start c2 as pre-closed [c2,c3): the upsert closes the open
    // window in place — one real window close that must be counted.
    let mut restate = make_node(&artifact, "wc-x", c2.value());
    restate.version = SnapshotWindow::open(c2).close(c3).expect("close [c2,c3)");
    let report = store
        .apply(make_changeset(scope.clone(), vec![restate]))
        .await
        .expect("same-start pre-closed restatement applies");
    assert_eq!(
        report.windows_closed, 1,
        "same-start close-via-upsert must count exactly one window_closed, got {}",
        report.windows_closed
    );

    // The identity is ABSENT at HEAD (its window is now the closed [c2,c3)).
    assert!(
        matches!(
            store.get_node(&scope, &x.core.id).await,
            Err(StorageError::NodeNotFound { .. })
        ),
        "x must be absent at HEAD once its window is closed"
    );
}

/// Port invariant (plain `apply` rejects a duplicate NODE
/// identity): a batch carrying TWO rows for one node identity is a deterministic
/// caller bug (the ordered in-place upsert clobbers, and its `[open, closed]`
/// shape slips the eviction re-add filter → dangling open incident edge, PROBE-D).
/// BOTH backends reject it LOUD as [`StorageError::DuplicateBatchIdentity`] with
/// ZERO writes — never the old benign last-wins collapse.
async fn apply_rejects_duplicate_node_identity_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    // The PROBE-D shape: one open row + one pre-closed row for ONE identity at c2.
    let open_c2 = make_node(&artifact, "dup", 2);
    let id = open_c2.core.id.clone();
    let mut closed_c2 = make_node(&artifact, "dup", 2);
    closed_c2.version = SnapshotWindow::open(Snapshot::new(2))
        .close(Snapshot::new(3))
        .expect("close c2 at c3");
    let err = store
        .apply(make_changeset(scope.clone(), vec![open_c2, closed_c2]))
        .await
        .expect_err("a duplicate node identity in one plain-apply batch must reject");
    assert!(
        matches!(err, StorageError::DuplicateBatchIdentity { .. }),
        "dup node identity reject must be DuplicateBatchIdentity, got {err:?}"
    );
    // ZERO writes: the identity was never created.
    assert!(
        matches!(
            store.get_node(&scope, &id).await,
            Err(StorageError::NodeNotFound { .. })
        ),
        "a rejected dup-identity batch must write nothing"
    );
}

/// Port invariant (plain `apply` rejects a duplicate EDGE
/// identity): a batch carrying TWO rows for one edge identity (`[E@c2 open,
/// E[c2,c3) closed]`) is a deterministic caller bug the ordered in-place edge
/// upsert would clobber (landing the edge with NO open row). BOTH backends reject
/// it LOUD as [`StorageError::DuplicateBatchIdentity`] with ZERO edge writes.
async fn apply_rejects_duplicate_edge_identity_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    let from = make_node(&artifact, "e-from", 2);
    let to = make_node(&artifact, "e-to", 2);
    let mk_edge = |version: SnapshotWindow| Edge {
        from: from.core.id.clone(),
        to: to.core.id.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("imports".into()),
        scope: scope.clone(),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version,
    };
    let mut cs = make_changeset(scope.clone(), vec![from.clone(), to.clone()]);
    cs.edges
        .push(mk_edge(SnapshotWindow::open(Snapshot::new(2))));
    cs.edges.push(mk_edge(
        SnapshotWindow::open(Snapshot::new(2))
            .close(Snapshot::new(3))
            .expect("close c2 at c3"),
    ));
    let err = store
        .apply(cs)
        .await
        .expect_err("a duplicate edge identity in one plain-apply batch must reject");
    assert!(
        matches!(err, StorageError::DuplicateBatchIdentity { .. }),
        "dup edge identity reject must be DuplicateBatchIdentity, got {err:?}"
    );
    // ZERO writes: neither endpoint node landed (the whole batch is atomic).
    assert!(
        matches!(
            store.get_node(&scope, &from.core.id).await,
            Err(StorageError::NodeNotFound { .. })
        ),
        "a rejected dup-edge batch must write nothing"
    );
}

/// Port invariant (restated NODE closes ADJACENT, never
/// overlapping): a batch that EVICTS a path AND re-states the evicted identity
/// with a PRE-CLOSED window `[c2,c3)` alongside a HIGHER sibling@c5 must close the
/// victim's prior open `[c1, ...)` window at the RESTATEMENT's `snapshot_start` (c2),
/// NOT the batch MAX (c5). The pre-fix blanket close left `[c1, c5)` open while the
/// upsert landed `[c2, c3)` INSIDE it — TWO windows at as_of c2 (PROBE-A/B). Both
/// backends now resolve EXACTLY ONE window at every as_of.
async fn eviction_preclosed_restatement_no_overlap_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let c1 = Snapshot::committed(1).expect("c1").value();
    let c2 = Snapshot::committed(2).expect("c2");
    let c3 = Snapshot::committed(3).expect("c3");
    let c5 = Snapshot::committed(5).expect("c5").value();

    // Victim located open at c1 under src/lib.rs.
    let victim = make_located_node(&artifact, "victim", c1, REGION_HEX);
    let vid = victim.core.id.clone();
    store
        .apply(make_changeset(scope.clone(), vec![victim]))
        .await
        .expect("seed victim@c1");

    // Batch: evict the path + PRE-CLOSED restatement of victim at [c2,c3) + a
    // higher sibling@c5 driving the batch MAX.
    let mut restated = make_located_node(&artifact, "victim", c2.value(), REGION_HEX);
    restated.version = SnapshotWindow::open(c2).close(c3).expect("close c2 at c3");
    let mut reingest = make_changeset(
        scope.clone(),
        vec![restated, make_node(&artifact, "sibling", c5)],
    );
    reingest.evict_file_paths.push("src/lib.rs".into());
    store.apply(reingest).await.expect("re-ingest applies");

    // The overlap killer: at committed(2) EXACTLY ONE victim window contains the
    // point (the new [c2,c3) row). Pre-fix left [c1,c5) open too → 2.
    let count_at = |snap: Snapshot| {
        let scope = scope.clone();
        let vid = vid.clone();
        async move {
            store
                .nodes(NodeQuery {
                    scope: Some(scope),
                    snapshot: Some(SnapshotPredicate::At(snap)),
                    ..Default::default()
                })
                .filter(move |r| {
                    let keep = r.as_ref().map(|n| n.core.id == vid).unwrap_or(false);
                    async move { keep }
                })
                .count()
                .await
        }
    };
    assert_eq!(
        count_at(c2).await,
        1,
        "exactly one victim window may contain committed(2) — [c1,c2)+[c2,c3), no overlap"
    );
    // The [c1,c2) window still exists (victim present at c1).
    assert_eq!(
        count_at(Snapshot::committed(1).expect("c1")).await,
        1,
        "exactly one victim window contains committed(1) — the adjacent [c1,c2) row"
    );
}

/// Port invariant (restated incident EDGE closes ADJACENT): the
/// edge analog of the node overlap guard. A batch that evicts an endpoint node AND
/// re-states the incident edge with a PRE-CLOSED window `[c2,c3)` alongside a
/// higher sibling@c5 must close the edge's prior open `[c1, ...)` window at the
/// restatement's `snapshot_start` (c2), NOT the batch MAX (c5). Pre-fix left
/// `[c1,c5)` open while `apply_edge` upserted `[c2,c3)` inside it → 2 windows at
/// as_of c2. Both backends now resolve EXACTLY ONE window at every as_of.
async fn eviction_preclosed_restatement_edge_no_overlap_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let c1 = Snapshot::committed(1).expect("c1").value();
    let c2 = Snapshot::committed(2).expect("c2");
    let c3 = Snapshot::committed(3).expect("c3");
    let c5 = Snapshot::committed(5).expect("c5").value();

    // `endpoint` is located under src/lib.rs (evictable); `ext` (locator-less)
    // survives. Edge ext -> endpoint is incident to the evicted node.
    let endpoint = make_located_node(&artifact, "endpoint", c1, REGION_HEX);
    let ext = make_node(&artifact, "ext", c1);
    let mk_edge = |version: SnapshotWindow| Edge {
        from: ext.core.id.clone(),
        to: endpoint.core.id.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("imports".into()),
        scope: scope.clone(),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version,
    };
    let mut seed = make_changeset(scope.clone(), vec![endpoint.clone(), ext.clone()]);
    seed.edges
        .push(mk_edge(SnapshotWindow::open(Snapshot::new(c1))));
    store.apply(seed).await.expect("seed endpoint+ext+edge@c1");

    // Batch: evict the path (retiring `endpoint`) + PRE-CLOSED edge restatement at
    // [c2,c3) + a higher sibling@c5 driving the batch MAX.
    let mut reingest = make_changeset(scope.clone(), vec![make_node(&artifact, "sibling", c5)]);
    reingest
        .edges
        .push(mk_edge(SnapshotWindow::open(c2).close(c3).expect("close")));
    reingest.evict_file_paths.push("src/lib.rs".into());
    store.apply(reingest).await.expect("re-ingest applies");

    // At committed(2) EXACTLY ONE edge window contains the point (the new [c2,c3)
    // row). Pre-fix left [c1,c5) open too → 2.
    let at_two: Vec<_> = store
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::At(c2)),
            ..Default::default()
        })
        .map(|r| r.expect("edge stream item"))
        .filter(|e| {
            let is_edge = e.from == ext.core.id && e.to == endpoint.core.id;
            async move { is_edge }
        })
        .collect()
        .await;
    assert_eq!(
        at_two.len(),
        1,
        "exactly one edge window may contain committed(2) — [c1,c2)+[c2,c3), no overlap"
    );
}

/// Port invariant (M-D1 m1 — same-start restatement + evict SUCCEEDS): the
/// false-loud asymmetry killer. A batch `{evict path, restate victim[c2,c3),
/// restate incident edge[c2,c3)}` whose victim/edge open rows ALREADY START at c2
/// must SUCCEED — the eviction's per-identity `close_at` equals the open row's own
/// `snapshot_start` (c2), so there is NO forward window to close; the restatement's
/// in-place upsert owns the row. Pre-fix `evict_paths`/`close_incident_edges`
/// unconditionally called `close(c2)` on `open(c2)` → false `NonForwardVersion`
/// reject, while the IDENTICAL batch WITHOUT `evict_file_paths` succeeds via the
/// same-start in-place branch (`close_open_node_window`/`close_open_edge_window`'s
/// `if open_start == new_start`). Both backends now: apply
/// succeeds, victim + edge end EXACTLY at `[c2,c3)`, nothing open at HEAD.
async fn eviction_samestart_restatement_with_evict_succeeds_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let c2 = Snapshot::committed(2).expect("c2");
    let c3 = Snapshot::committed(3).expect("c3");
    let c4 = Snapshot::committed(4).expect("c4");

    // Victim's open row STARTS at c2 (the discriminating shape) under src/lib.rs;
    // `ext` (locator-less) survives eviction. Incident edge ext -> victim open@c2.
    let victim = make_located_node(&artifact, "victim", c2.value(), REGION_HEX);
    let vid = victim.core.id.clone();
    let ext = make_node(&artifact, "ext", c2.value());
    let mk_edge = |version: SnapshotWindow| Edge {
        from: ext.core.id.clone(),
        to: vid.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("imports".into()),
        scope: scope.clone(),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version,
    };
    let mut seed = make_changeset(scope.clone(), vec![victim, ext.clone()]);
    seed.edges.push(mk_edge(SnapshotWindow::open(c2)));
    store
        .apply(seed)
        .await
        .expect("seed victim+ext+edge open@c2");

    // Batch: evict src/lib.rs + PRE-CLOSED same-start restatement of victim AND the
    // incident edge at [c2,c3). No higher sibling — batch MAX is c2, so the evict
    // `close_at` for both is c2, EQUAL to the open rows' `snapshot_start`.
    let mut restated = make_located_node(&artifact, "victim", c2.value(), REGION_HEX);
    restated.version = SnapshotWindow::open(c2).close(c3).expect("close c2 at c3");
    let mut reingest = make_changeset(scope.clone(), vec![restated]);
    reingest
        .edges
        .push(mk_edge(SnapshotWindow::open(c2).close(c3).expect("close")));
    reingest.evict_file_paths.push("src/lib.rs".into());
    // Pre-fix: this rejects NonForwardVersion (close(c2) on open(c2)).
    store
        .apply(reingest)
        .await
        .expect("same-start restatement + evict must SUCCEED (M-D1 m1)");

    // Victim: EXACTLY the restated [c2,c3) window, nothing else.
    let victim_at = |snap: Snapshot| {
        let scope = scope.clone();
        let vid = vid.clone();
        async move {
            store
                .nodes(NodeQuery {
                    scope: Some(scope),
                    snapshot: Some(SnapshotPredicate::At(snap)),
                    ..Default::default()
                })
                .filter(move |r| {
                    let keep = r.as_ref().map(|n| n.core.id == vid).unwrap_or(false);
                    async move { keep }
                })
                .count()
                .await
        }
    };
    assert_eq!(
        victim_at(c2).await,
        1,
        "victim resolves EXACTLY one window at committed(2) — the restated [c2,c3)"
    );
    assert_eq!(
        victim_at(c3).await,
        0,
        "victim window is [c2,c3) — half-open, absent at committed(3)"
    );
    assert!(
        matches!(
            store.get_node(&scope, &vid).await,
            Err(StorageError::NodeNotFound { .. })
        ),
        "victim must be CLOSED at HEAD — nothing open after the same-start restatement"
    );

    // Incident edge: EXACTLY the restated [c2,c3) window, nothing open at HEAD.
    let edges_at = |snap: Snapshot| {
        let scope = scope.clone();
        let ext_id = ext.core.id.clone();
        let vid = vid.clone();
        async move {
            store
                .edges(EdgeQuery {
                    scope: Some(scope),
                    snapshot: Some(SnapshotPredicate::At(snap)),
                    ..Default::default()
                })
                .map(|r| r.expect("edge stream item"))
                .filter(move |e| {
                    let keep = e.from == ext_id && e.to == vid;
                    async move { keep }
                })
                .collect::<Vec<_>>()
                .await
        }
    };
    let at_two = edges_at(c2).await;
    assert_eq!(
        at_two.len(),
        1,
        "incident edge resolves EXACTLY one window at committed(2)"
    );
    assert_eq!(
        at_two[0].version.snapshot_start, c2,
        "edge window starts at c2"
    );
    assert_eq!(
        at_two[0].version.snapshot_end,
        Some(c3),
        "edge window is the restated [c2,c3) — nothing left open"
    );
    assert!(
        edges_at(c4).await.is_empty(),
        "incident edge is CLOSED at c3 — nothing open at HEAD (committed(4) empty)"
    );
}

/// Port invariant (error-precedence parity): a `Structural`
/// `apply_cas` whose batch has `evict_file_paths` non-empty but ZERO nodes/edges
/// (no content to establish the eviction version) must yield the SAME typed
/// variant on BOTH backends. The SQLite adapter runs `validate_batch` FIRST
/// (`EvictionRequiresVersion`, mapped to `Backend`); the double formerly gated
/// first and surfaced `CasDrift` (missing gated node). Both now surface `Backend`.
async fn structural_cas_empty_eviction_variant_parity_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    let mut cs = make_changeset(scope.clone(), vec![]);
    cs.evict_file_paths.push("src/lib.rs".into());
    let gated = make_node(&artifact, "gated", 1).core.id;
    let err = store
        .apply_cas(
            cs,
            CasExpectation {
                node_id: gated,
                expected_snapshot_start: Snapshot::new(1),
                intent: CasIntent::Structural {
                    expected_region_hash: HashHex::parse(REGION_HEX).expect("valid hex"),
                },
            },
        )
        .await
        .expect_err("empty-content eviction CAS must reject");
    assert!(
        matches!(err, StorageError::Backend(_)),
        "empty-content eviction CAS must be Backend (EvictionRequiresVersion), not the gate's CasDrift, got {err:?}"
    );
}

/// Port invariant (AF7(b) probe6 — eviction is forward-only guarded): an eviction
/// whose write version is NOT strictly forward of an open row under the path is a
/// LOUD reject with ZERO writes, never the corrupt backward `[start, version)`
/// window the blanket UPDATE silently wrote. Locked on BOTH backends.
async fn eviction_backward_version_rejected_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());

    let v5 = Snapshot::committed(5).expect("c5").value();
    let v2 = Snapshot::committed(2).expect("c2").value();

    // Seed a located row open at v5 under the path.
    let under = make_located_node(&artifact, "bwd-under", v5, REGION_HEX);
    store
        .apply(make_changeset(scope.clone(), vec![under.clone()]))
        .await
        .expect("seed under@v5");

    // Evict the path in a batch whose only content is a NEW node@v2 — batch MAX is
    // v2, BEHIND the open v5 row. Closing v5 at v2 is backward → LOUD reject.
    let mut backward = make_changeset(scope.clone(), vec![make_node(&artifact, "bwd-new", v2)]);
    backward.evict_file_paths.push("src/lib.rs".into());
    let err = store
        .apply(backward)
        .await
        .expect_err("a backward eviction close must be rejected");
    assert!(
        matches!(err, StorageError::Backend(_)),
        "backward eviction reject surfaces as Backend on both backends, got {err:?}"
    );

    // Zero writes: the v5 row is untouched (still open) and the new node is absent.
    let head = store
        .get_node(&scope, &under.core.id)
        .await
        .expect("the v5 row must survive the rejected eviction");
    assert_eq!(head.version.snapshot_start, Snapshot::new(v5));
    assert!(
        matches!(
            store
                .get_node(&scope, &make_node(&artifact, "bwd-new", v2).core.id)
                .await,
            Err(StorageError::NodeNotFound { .. })
        ),
        "the rejected batch's new node must not survive"
    );
}

/// Port invariant (AF7(c) — a Structural CAS rejects working-band EDGES): the
/// `Structural` GDD arm exempts working-band NODES (the legit edit) but edges have
/// no working residue (promote/reconcile touch only nodes), so a working-band edge
/// would strand forever. Both backends reject it LOUD as
/// [`StorageError::WorkingBandApply`] with ZERO writes.
async fn structural_cas_rejects_working_band_edge_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let committed = Snapshot::committed(2).expect("c2").value();

    // Seed a located, byte-addressable node the Structural CAS can gate on.
    let gated = make_located_node(&artifact, "swbe-gated", committed, REGION_HEX);
    store
        .apply(make_changeset(scope.clone(), vec![gated.clone()]))
        .await
        .expect("seed gated node");

    // A working-band edge snapshot: band 1, off the committed boundary.
    let working = Snapshot::committed(1).expect("c1").value() + 1;
    let other = make_node(&artifact, "swbe-other", committed).core.id;
    let mut cs = make_changeset(
        scope.clone(),
        vec![make_located_node(
            &artifact,
            "swbe-gated",
            committed,
            REGION_HEX,
        )],
    );
    cs.edges.push(Edge {
        from: gated.core.id.clone(),
        to: other,
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("imports".into()),
        scope: scope.clone(),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::new(working)),
    });
    let expect = CasExpectation {
        node_id: gated.core.id.clone(),
        expected_snapshot_start: Snapshot::new(committed),
        intent: CasIntent::Structural {
            expected_region_hash: HashHex::parse(REGION_HEX).expect("hex"),
        },
    };
    let err = store
        .apply_cas(cs, expect)
        .await
        .expect_err("a Structural CAS with a working-band edge must be rejected");
    assert!(
        matches!(err, StorageError::WorkingBandApply { snapshot_start } if snapshot_start == working),
        "working-band edge reject is typed WorkingBandApply carrying the offender, got {err:?}"
    );
}

/// Port invariant (AF7(c), F-D1-2 item 1 — a Structural CAS rejects an edge closed
/// INTO a working band): the Structural arm's edge guard scans BOTH window ends,
/// not just `snapshot_start`. A committed-`snapshot_start` edge whose `snapshot_end`
/// lands in a GDD working band is the reconcile-RESURRECTION shape (the next
/// ingest would re-open the closed window) — it must reject LOUD with ZERO writes
/// on BOTH backends. The pre-existing START-offender test could not catch a
/// regression that dropped the `snapshot_end` leg of the Structural-CAS edge scan;
/// this END-offender test locks it.
async fn structural_cas_rejects_working_band_edge_version_end_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let committed = Snapshot::committed(2).expect("c2").value();

    // Seed a located, byte-addressable node the Structural CAS can gate on.
    let gated = make_located_node(&artifact, "swbee-gated", committed, REGION_HEX);
    store
        .apply(make_changeset(scope.clone(), vec![gated.clone()]))
        .await
        .expect("seed gated node");

    // Committed START (c1, on the band boundary — NOT itself an offender), closed
    // into the working band END: base band 1, seq 1 (`N*SCALE + 1`).
    let start = Snapshot::committed(1).expect("c1").value();
    let working_end = start + 1;
    let other = make_node(&artifact, "swbee-other", committed).core.id;
    let mut cs = make_changeset(
        scope.clone(),
        vec![make_located_node(
            &artifact,
            "swbee-gated",
            committed,
            REGION_HEX,
        )],
    );
    cs.edges.push(Edge {
        from: gated.core.id.clone(),
        to: other,
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("imports".into()),
        scope: scope.clone(),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::new(start))
            .close(Snapshot::new(working_end))
            .expect("close forward into the working band"),
    });
    let expect = CasExpectation {
        node_id: gated.core.id.clone(),
        expected_snapshot_start: Snapshot::new(committed),
        intent: CasIntent::Structural {
            expected_region_hash: HashHex::parse(REGION_HEX).expect("hex"),
        },
    };
    let err = store
        .apply_cas(cs, expect)
        .await
        .expect_err("a Structural CAS with an edge closed into the working band must be rejected");
    assert!(
        matches!(err, StorageError::WorkingBandApply { snapshot_start } if snapshot_start == working_end),
        "closed-into-working-band edge reject is typed WorkingBandApply carrying the END, got {err:?}"
    );
}

/// Port invariant (AF7(i) — atomic, monotonic head advance): raising an
/// artifact's `latest_version` is lost-update-free and band-monotonic on BOTH
/// backends. A lower candidate never regresses the head (both directions
/// checked), a higher one advances it, a fresh artifact is seeded, and
/// `display_name` is preserved.
async fn advance_latest_version_monotonic_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();

    // Fresh artifact seeds at the candidate.
    let seeded = store
        .advance_artifact_latest_version(&artifact, Snapshot::committed(3).expect("c3"))
        .await
        .expect("seed advance");
    assert_eq!(seeded.latest_version, Snapshot::committed(3).expect("c3"));

    // Give it a real display_name via the ordinary upsert path.
    store
        .upsert_artifact(
            &artifact,
            &hylla_storage::ArtifactMeta {
                display_name: "Named".to_string(),
                latest_version: Snapshot::committed(3).expect("c3"),
                split_label: None,
                structural_only: false,
            },
        )
        .await
        .expect("name it");

    // A LOWER candidate must NOT regress the head, and preserves the name.
    let regressed = store
        .advance_artifact_latest_version(&artifact, Snapshot::committed(1).expect("c1"))
        .await
        .expect("lower advance");
    assert_eq!(
        regressed.latest_version,
        Snapshot::committed(3).expect("c3"),
        "a lower candidate must never regress the recorded head"
    );
    assert_eq!(regressed.display_name, "Named");

    // A HIGHER candidate advances, still preserving the name.
    let advanced = store
        .advance_artifact_latest_version(&artifact, Snapshot::committed(7).expect("c7"))
        .await
        .expect("higher advance");
    assert_eq!(advanced.latest_version, Snapshot::committed(7).expect("c7"));
    assert_eq!(advanced.display_name, "Named");
}

/// Port invariant (AF7(i) — retry after a lost acknowledgement): repeating the
/// same candidate is an idempotent success, and retrying a lower candidate after
/// a higher head already exists returns that higher current metadata. This lets a
/// caller recover from an indeterminate backend acknowledgement without a
/// request-receipt protocol or a read-before-write race.
async fn advance_latest_version_retry_is_idempotent_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact =
        ArtifactRef::new("github.com/hylla-io/head-retry", "main").expect("valid artifact");
    let candidate = Snapshot::committed(4).expect("c4");

    // Deliberately discard the first successful acknowledgement, then issue the
    // exact same intent as a caller recovering from an ambiguous transport result.
    let _discarded = store
        .advance_artifact_latest_version(&artifact, candidate)
        .await
        .expect("first advance succeeds");
    let retried = store
        .advance_artifact_latest_version(&artifact, candidate)
        .await
        .expect("same-candidate retry succeeds");
    assert_eq!(retried.latest_version, candidate);
    assert_eq!(retried.display_name, artifact.artifact_id.as_str());
    assert_eq!(
        store
            .get_artifact(&artifact)
            .await
            .expect("durable head after retry"),
        retried,
        "the successful retry result must equal the durable metadata"
    );

    let higher = Snapshot::committed(9).expect("c9");
    store
        .advance_artifact_latest_version(&artifact, higher)
        .await
        .expect("higher advance succeeds");
    let stale_retry = store
        .advance_artifact_latest_version(&artifact, candidate)
        .await
        .expect("stale retry is a monotonic no-op");
    assert_eq!(
        stale_retry.latest_version, higher,
        "a retry must return a concurrently established higher head"
    );
}

/// Port invariant (F-D1 M1 — band-aware advance + working-band reject, BACKEND
/// PARITY): the head advance compares committed BANDS, not raw packed values, and
/// rejects a working-band candidate LOUD. A raw `MAX(latest_version, excluded)`
/// upsert fails it twice: it (a) ADVANCES a committed head to a raw-larger
/// WORKING-band candidate and (b) advances a raw-larger band-0 candidate the
/// band-compare no-ops.
async fn advance_latest_version_working_band_and_band_parity_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();

    // Seed a committed head at band 1 (raw 1_000_000).
    let head = store
        .advance_artifact_latest_version(&artifact, Snapshot::committed(1).expect("c1"))
        .await
        .expect("seed committed band-1 head");
    assert_eq!(head.latest_version, Snapshot::committed(1).expect("c1"));

    // A WORKING-band candidate (band 1, off boundary, raw 1_000_007) raw-EXCEEDS
    // the committed head — the pre-fix SQLite upsert advanced to it. It must now
    // be a typed reject on BOTH backends, ZERO head change.
    let working = Snapshot::new(Snapshot::committed(1).expect("c1").value() + 7);
    let err = store
        .advance_artifact_latest_version(&artifact, working)
        .await
        .expect_err("a working-band candidate must be rejected on every backend");
    assert!(
        matches!(err, StorageError::ArtifactAdvanceWorkingBand { candidate } if candidate == working.value()),
        "working-band candidate reject must be the typed variant carrying the offender, got {err:?}"
    );
    let after = store
        .get_artifact(&artifact)
        .await
        .expect("head survives the rejected working-band advance");
    assert_eq!(
        after.latest_version,
        Snapshot::committed(1).expect("c1"),
        "a rejected working-band candidate must not move the head"
    );

    // BAND-0 parity: legacy RAW sub-`SCALE` band-0 heads (`Snapshot::new(1..)`,
    // NOT working-band residue — `< SCALE`) compare by band, not raw value. On a
    // FRESH artifact seed a raw band-0 head at 5, then advance with a raw-LARGER
    // band-0 candidate 7: both are band 0, so the band-compare no-ops on BOTH
    // backends. The pre-fix SQLite raw `MAX(5, 7)` ADVANCED the head to 7 — the
    // exact divergence from the band-aware double this locks out.
    let legacy = ArtifactRef::new("github.com/hylla-io/fd1-m1-band0", "main").expect("ref");
    let seeded = store
        .advance_artifact_latest_version(&legacy, Snapshot::new(5))
        .await
        .expect("seed raw band-0 head at 5");
    assert_eq!(seeded.latest_version, Snapshot::new(5));
    let noop = store
        .advance_artifact_latest_version(&legacy, Snapshot::new(7))
        .await
        .expect("raw band-0 candidate is a clean band-compared no-op");
    assert_eq!(
        noop.latest_version,
        Snapshot::new(5),
        "a same-band (band-0) raw-larger candidate must NOT advance the head on either backend"
    );
}

/// Port invariant (F-D1 M3+M5 — a `VeracityWrite` rejects a LIVE GDD working open
/// row, ANCHORED **or** UNNAMED-sibling): a concurrent `advance_working` may move
/// a node into a working band after the wire's phase-1 check; the CAS gate must
/// reject the working open row LOUD (`CasDrift`), never close a live working row
/// into the committed band. Covers BOTH the anchored root (M5) and an UNNAMED
/// batch sibling (M3 — the class the pre-fix anchors-only gate missed).
///
/// CAPABILITY-STYLE: the working open row is set up via `advance_working`; an
/// adapter without the working band rejects that with
/// `WorkingAdvanceUnsupported` — asserted, then returns. A capable adapter
/// (embedded SQLite) exercises the
/// real `CasDrift`. FAILS on the pre-fix SQLite gate for the UNNAMED-sibling case.
async fn veracity_write_rejects_working_open_row_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let committed = Snapshot::committed(2).expect("c2");

    // Located root + located sibling, both committed at v2 (advance_working needs a
    // region-anchored open row to CAS against).
    let root = make_located_node(&artifact, "vwor-root", committed.value(), REGION_HEX);
    let sib = make_located_node(&artifact, "vwor-sib", committed.value(), REGION_HEX);
    let root_id = root.core.id.clone();
    let sib_id = sib.core.id.clone();
    let root_hash = root.core.content_fingerprint();
    store
        .apply(make_changeset(scope.clone(), vec![root, sib]))
        .await
        .expect("seed committed located root + sibling");

    // Move the SIBLING into a working band via advance_working (the concurrent
    // GDD edit). Capability probe: an adapter with no working band cannot —
    // assert + return.
    let advanced = store
        .advance_working(WorkingAdvance {
            node: make_located_node(&artifact, "vwor-sib", 0, REGION_HEX),
            expected_snapshot: committed,
            expected_region_hash: HashHex::parse(REGION_HEX).expect("hex"),
        })
        .await;
    match advanced {
        Err(StorageError::WorkingAdvanceUnsupported) => return,
        Ok(r) => assert!(
            r.new_snapshot.is_working(),
            "sibling now at a working snapshot"
        ),
        Err(other) => panic!("unexpected advance_working error: {other}"),
    }

    // A VeracityWrite anchored ONLY on the committed root, but whose batch carries
    // the UNNAMED sibling at a forward COMMITTED snapshot (v3). The root's open row
    // is committed (gate passes it); the sibling's open row is a LIVE working band.
    // Pre-fix: the anchors-only gate never checks the sibling, so apply closes its
    // working row into the committed band and returns Ok. Post-fix: CasDrift.
    let mut root3 = make_located_node(
        &artifact,
        "vwor-root",
        Snapshot::committed(3).expect("c3").value(),
        REGION_HEX,
    );
    root3.core.veracity = Some(0.7);
    let sib3 = make_located_node(
        &artifact,
        "vwor-sib",
        Snapshot::committed(3).expect("c3").value(),
        REGION_HEX,
    );
    let mut anchors = std::collections::BTreeMap::new();
    anchors.insert(
        root_id.clone(),
        VeracityAnchor {
            expected_snapshot_start: committed,
            expected_content_hash: root_hash,
        },
    );
    let expect = CasExpectation {
        node_id: root_id.clone(),
        expected_snapshot_start: committed,
        intent: CasIntent::VeracityWrite { anchors },
    };
    let err = store
        .apply_cas(make_changeset(scope.clone(), vec![root3, sib3]), expect)
        .await
        .expect_err("an unnamed sibling on a live working open row must reject");
    assert!(
        matches!(err, StorageError::CasDrift { ref id, .. } if id == &sib_id),
        "the reject must be CasDrift naming the working-band sibling, got {err:?}"
    );

    // ZERO writes: the sibling's working row is untouched (still working at HEAD),
    // the root's veracity was never set.
    let sib_head = store
        .get_node(&scope, &sib_id)
        .await
        .expect("sibling working row survives the rejected veracity write");
    assert!(
        sib_head.version.snapshot_start.is_working(),
        "the live working sibling row must not be closed into the committed band"
    );
    let root_head = store
        .get_node(&scope, &root_id)
        .await
        .expect("root HEAD after reject");
    assert_eq!(
        root_head.core.veracity, None,
        "the rejected veracity write set no value"
    );
}

/// AF7(h) plain-apply NODE clobber: a plain committed `apply`
/// over an identity whose open row is a LIVE GDD working band must typed-REJECT
/// (`CasDrift`), never close the in-flight working row into the committed band.
/// The working row is planted through the port via `advance_working` (capability
/// probe: an adapter without the working band returns early). Discriminates the
/// re-landed `hylla_storage_sqlite::apply` `close_open_node_window` clobber guard.
async fn plain_apply_rejects_committed_over_working_node_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let committed = Snapshot::committed(2).expect("c2");

    let seed = make_located_node(&artifact, "pac-node", committed.value(), REGION_HEX);
    let id = seed.core.id.clone();
    store
        .apply(make_changeset(scope.clone(), vec![seed]))
        .await
        .expect("seed committed node");

    // Concurrent GDD edit → the identity's open row is now a live working band.
    match store
        .advance_working(WorkingAdvance {
            node: make_located_node(&artifact, "pac-node", 0, REGION_HEX),
            expected_snapshot: committed,
            expected_region_hash: HashHex::parse(REGION_HEX).expect("hex"),
        })
        .await
    {
        Err(StorageError::WorkingAdvanceUnsupported) => return,
        Ok(r) => assert!(r.new_snapshot.is_working(), "row now at a working snapshot"),
        Err(other) => panic!("unexpected advance_working error: {other}"),
    }

    // A plain committed apply over the SAME identity would close the live working
    // row into the committed band — the AF7(h) clobber. Post-fix: typed reject.
    let committed3 = make_located_node(
        &artifact,
        "pac-node",
        Snapshot::committed(3).expect("c3").value(),
        REGION_HEX,
    );
    let err = store
        .apply(make_changeset(scope.clone(), vec![committed3]))
        .await
        .expect_err("committed apply over a live working row must reject");
    assert!(
        matches!(err, StorageError::CasDrift { id: ref e, .. } if e == &id),
        "the reject must be CasDrift naming the working node, got {err:?}"
    );
    // Zero writes: the working row survives untouched at HEAD.
    let head = store
        .get_node(&scope, &id)
        .await
        .expect("working row survives the rejected apply");
    assert!(
        head.version.snapshot_start.is_working(),
        "the live working row must not be closed into the committed band"
    );
}

/// AF7(h) plain-apply EDGE clobber: a plain committed `apply` of
/// an edge whose open row is a LIVE GDD working band must typed-REJECT
/// (`CasDrift`), never close the in-flight working edge into the committed band.
/// The working edge is planted via `advance_working_set`'s `EdgeOpen` (capability
/// probe early-return). Discriminates the re-landed `close_open_edge_window`
/// clobber guard.
async fn plain_apply_rejects_committed_over_working_edge_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let committed = Snapshot::committed(2).expect("c2");
    let working = Snapshot::working(2, 1).expect("working(2,1)");

    for seg in ["pae-from", "pae-to"] {
        store
            .apply(make_changeset(
                scope.clone(),
                vec![make_located_node(
                    &artifact,
                    seg,
                    committed.value(),
                    REGION_HEX,
                )],
            ))
            .await
            .expect("seed endpoint node");
    }
    let from = make_located_node(&artifact, "pae-from", committed.value(), REGION_HEX)
        .core
        .id;
    let to = make_located_node(&artifact, "pae-to", committed.value(), REGION_HEX)
        .core
        .id;
    let mk_edge = |version: SnapshotWindow| Edge {
        from: from.clone(),
        to: to.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("calls".into()),
        scope: scope.clone(),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version,
    };

    // Plant a LIVE working edge (capability probe: an adapter with no working
    // band cannot).
    match store
        .advance_working_set(vec![WorkingSetOp::EdgeOpen(WorkingEdgeOpen {
            edge: mk_edge(SnapshotWindow::open(working)),
        })])
        .await
    {
        Err(StorageError::WorkingAdvanceUnsupported) => return,
        Ok(_) => {}
        Err(other) => panic!("unexpected edge-open error: {other}"),
    }

    // A plain committed apply of the SAME edge identity would close the live
    // working edge into the committed band — the AF7(h) clobber. Post-fix: reject.
    let committed_edge = mk_edge(SnapshotWindow::open(Snapshot::committed(3).expect("c3")));
    let mut cs = make_changeset(scope.clone(), vec![]);
    cs.edges = vec![committed_edge];
    let err = store
        .apply(cs)
        .await
        .expect_err("committed apply over a live working edge must reject");
    assert!(
        matches!(err, StorageError::CasDrift { ref id, .. } if id == &from),
        "the reject must be CasDrift naming the working edge's from, got {err:?}"
    );
}

/// AF7(h) EVICT clobber: an eviction (a committed write) whose
/// evicted path covers a LIVE GDD working open row must typed-REJECT
/// (`CasDrift`), never close the in-flight working row into the committed band.
/// Discriminates the re-landed `evict_paths` clobber guard.
async fn evict_rejects_committed_over_working_node_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let committed = Snapshot::committed(2).expect("c2");

    // `make_located_node` anchors file_path "src/lib.rs" — the evict target.
    let seed = make_located_node(&artifact, "evc-node", committed.value(), REGION_HEX);
    let id = seed.core.id.clone();
    store
        .apply(make_changeset(scope.clone(), vec![seed]))
        .await
        .expect("seed committed node");
    match store
        .advance_working(WorkingAdvance {
            node: make_located_node(&artifact, "evc-node", 0, REGION_HEX),
            expected_snapshot: committed,
            expected_region_hash: HashHex::parse(REGION_HEX).expect("hex"),
        })
        .await
    {
        Err(StorageError::WorkingAdvanceUnsupported) => return,
        Ok(r) => assert!(r.new_snapshot.is_working()),
        Err(other) => panic!("unexpected advance_working error: {other}"),
    }

    // A committed apply that EVICTS "src/lib.rs" (carrying a committed sibling to
    // establish the batch version) would close the live working row under that
    // path into the committed band — the AF7(h) evict clobber. Post-fix: reject.
    let sibling = {
        let mut n = make_located_node(
            &artifact,
            "evc-sibling",
            Snapshot::committed(3).expect("c3").value(),
            REGION_HEX,
        );
        // Distinct path so the sibling is not itself the evicted row.
        if let Some(loc) = n.core.locator.as_mut() {
            loc.file_path = String::from("src/other.rs").into();
        }
        n
    };
    let mut cs = make_changeset(scope.clone(), vec![sibling]);
    cs.evict_file_paths = vec!["src/lib.rs".into()];
    let err = store
        .apply(cs)
        .await
        .expect_err("eviction over a live working row must reject");
    assert!(
        matches!(err, StorageError::CasDrift { id: ref e, .. } if e == &id),
        "the evict reject must be CasDrift naming the working node, got {err:?}"
    );
    let head = store
        .get_node(&scope, &id)
        .await
        .expect("working row survives the rejected eviction");
    assert!(
        head.version.snapshot_start.is_working(),
        "the live working row must not be evicted into the committed band"
    );
}

/// AF7(h) STRUCTURAL-CAS clobber: a structural `apply_cas` whose
/// `expected_snapshot_start` EQUALS a LIVE working open row's snapshot (the TOCTOU
/// where the caller already read the working value) must typed-REJECT
/// (`CasDrift`) on the working-band guard BEFORE the version-equality check —
/// otherwise the equal snapshots pass and the structural write closes the live
/// working row into the committed band. Discriminates the re-landed `cas_gate`
/// `Structural` clobber guard (the pre-existing equality check alone misses the
/// equal-snapshot TOCTOU).
async fn structural_cas_rejects_working_open_node_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let committed = Snapshot::committed(2).expect("c2");

    let seed = make_located_node(&artifact, "scw-node", committed.value(), REGION_HEX);
    let id = seed.core.id.clone();
    store
        .apply(make_changeset(scope.clone(), vec![seed]))
        .await
        .expect("seed committed node");
    let working = match store
        .advance_working(WorkingAdvance {
            node: make_located_node(&artifact, "scw-node", 0, REGION_HEX),
            expected_snapshot: committed,
            expected_region_hash: HashHex::parse(REGION_HEX).expect("hex"),
        })
        .await
    {
        Err(StorageError::WorkingAdvanceUnsupported) => return,
        Ok(r) => r.new_snapshot,
        Err(other) => panic!("unexpected advance_working error: {other}"),
    };

    // A structural CAS whose expected_snapshot_start EQUALS the live working
    // snapshot: the version-equality check passes, so ONLY the working-band guard
    // stops the clobber. Post-fix: CasDrift.
    let node3 = make_located_node(
        &artifact,
        "scw-node",
        Snapshot::committed(3).expect("c3").value(),
        REGION_HEX,
    );
    let expect = CasExpectation {
        node_id: id.clone(),
        expected_snapshot_start: working,
        intent: CasIntent::Structural {
            expected_region_hash: HashHex::parse(REGION_HEX).expect("hex"),
        },
    };
    let err = store
        .apply_cas(make_changeset(scope.clone(), vec![node3]), expect)
        .await
        .expect_err("structural CAS over a live working row must reject");
    assert!(
        matches!(err, StorageError::CasDrift { id: ref e, .. } if e == &id),
        "the reject must be CasDrift naming the working node, got {err:?}"
    );
    let head = store
        .get_node(&scope, &id)
        .await
        .expect("working row survives the rejected structural CAS");
    assert!(
        head.version.snapshot_start.is_working(),
        "the live working row must not be closed into the committed band"
    );
}

/// Port invariant (W11-5e — the PRE-CLOSED WORKING-END door): a
/// `Structural` `apply_cas` carrying a caller-supplied NODE whose `snapshot_end`
/// lands in a GDD working band typed-REJECTS (`CasDrift`) with ZERO writes on
/// BOTH backends. The Structural arm EXEMPTS working-band node OPENs (the legit
/// first-edit mint), which left the caller-supplied working-band node CLOSE as
/// the door two executed MAJORs walked past the session-band authority (`sol_b`
/// eviction-loss committed-start/working-end carrier; `sol_d` same-PK upsert
/// resurrection). A working-band close is minted ONLY by the coordinator's
/// generated close legs / `advance_working_set`, never a caller payload — this
/// locks that class as illegal at the port (the SQLite adapter's
/// `reject_structural_pre_closed_working_end`). Minimal
/// `sol_b/sol_d` shape: committed `snapshot_start`, working `snapshot_end`.
async fn structural_cas_rejects_working_band_node_end_through_the_port<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let committed = Snapshot::committed(2).expect("c2").value();

    // Seed the located node the Structural CAS gates on.
    let gated = make_located_node(&artifact, "swbne-gated", committed, REGION_HEX);
    store
        .apply(make_changeset(scope.clone(), vec![gated.clone()]))
        .await
        .expect("seed gated node");

    // Offender NODE: committed START (c1, on the band boundary — NOT itself an
    // offender) closed INTO a working-band END (base band 1, seq 1). This is the
    // sol_b eviction-loss / sol_d resurrection carrier the door must reject.
    let start = Snapshot::committed(1).expect("c1").value();
    let working_end = start + 1;
    let mut offender = make_located_node(&artifact, "swbne-offender", start, REGION_HEX);
    offender.version = SnapshotWindow::open(Snapshot::new(start))
        .close(Snapshot::new(working_end))
        .expect("close forward into the working band");
    let offender_id = offender.core.id.clone();

    let cs = make_changeset(
        scope.clone(),
        vec![
            make_located_node(&artifact, "swbne-gated", committed, REGION_HEX),
            offender,
        ],
    );
    let expect = CasExpectation {
        node_id: gated.core.id.clone(),
        expected_snapshot_start: Snapshot::new(committed),
        intent: CasIntent::Structural {
            expected_region_hash: HashHex::parse(REGION_HEX).expect("hex"),
        },
    };
    let err = store
        .apply_cas(cs, expect)
        .await
        .expect_err("a Structural CAS with a caller node closed into the working band must reject");
    assert!(
        matches!(
            err,
            StorageError::CasDrift {
                id: ref e,
                cause: CasDriftCause::WorkingBandAuthority,
                ..
            } if e == &offender_id
        ),
        "pre-closed working-end node reject is a WorkingBandAuthority CasDrift naming the offender, got {err:?}"
    );
    // ZERO writes: the offender never landed, and the gated HEAD is unchanged
    // (still open at its committed seed, not clobbered by the rejected batch).
    assert!(
        matches!(
            store.get_node(&scope, &offender_id).await,
            Err(StorageError::NodeNotFound { .. })
        ),
        "the rejected offender node must not be written"
    );
    let head = store
        .get_node(&scope, &gated.core.id)
        .await
        .expect("gated HEAD survives the rejected CAS");
    assert!(
        head.version.is_open() && head.version.snapshot_start.value() == committed,
        "the gated node's committed HEAD is untouched by the rejected batch"
    );
}

/// Port invariant (W11-5e NIT — guard ORDER lock): a `Structural`
/// `apply_cas` carrying BOTH a working-END node AND a working-band EDGE yields
/// `CasDrift` (the node arm), NEVER `WorkingBandApply` (the edge arm) — the node
/// pre-closed-working-end guard runs FIRST (the adapter's guard order in
/// apply.rs). Cosmetic (both classes reject
/// ZERO-write either way), but locked so a future guard-reorder is caught. This
/// discriminates the ordering: an implementation that ran the edge guard first
/// would surface `WorkingBandApply` and fail this assertion.
async fn structural_cas_compound_working_end_node_and_edge_is_casdrift_through_the_port<S, F, Fut>(
    mk: &F,
) where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    let store: &dyn Storage = &store;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let committed = Snapshot::committed(2).expect("c2").value();

    let gated = make_located_node(&artifact, "scc-gated", committed, REGION_HEX);
    store
        .apply(make_changeset(scope.clone(), vec![gated.clone()]))
        .await
        .expect("seed gated node");

    let start = Snapshot::committed(1).expect("c1").value();
    let working_end = start + 1;
    // Offending NODE closed into the working band.
    let mut node_offender = make_located_node(&artifact, "scc-node-offender", start, REGION_HEX);
    node_offender.version = SnapshotWindow::open(Snapshot::new(start))
        .close(Snapshot::new(working_end))
        .expect("close node forward into the working band");
    let node_offender_id = node_offender.core.id.clone();

    let other = make_node(&artifact, "scc-edge-to", committed).core.id;
    let mut cs = make_changeset(
        scope.clone(),
        vec![
            make_located_node(&artifact, "scc-gated", committed, REGION_HEX),
            node_offender,
        ],
    );
    // ALSO an offending working-band EDGE (open in a working band) — either guard
    // alone rejects; the assertion is WHICH class wins (node arm, CasDrift).
    cs.edges.push(Edge {
        from: gated.core.id.clone(),
        to: other,
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("imports".into()),
        scope: scope.clone(),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::new(working_end)),
    });
    let expect = CasExpectation {
        node_id: gated.core.id.clone(),
        expected_snapshot_start: Snapshot::new(committed),
        intent: CasIntent::Structural {
            expected_region_hash: HashHex::parse(REGION_HEX).expect("hex"),
        },
    };
    let err = store
        .apply_cas(cs, expect)
        .await
        .expect_err("a compound working-end node + working-band edge batch must reject");
    assert!(
        matches!(err, StorageError::CasDrift { id: ref e, .. } if e == &node_offender_id),
        "compound offender resolves to the NODE arm (CasDrift), not the edge arm \
         (WorkingBandApply) — guard order, got {err:?}"
    );
    // ZERO writes either way — the node offender never landed.
    assert!(
        matches!(
            store.get_node(&scope, &node_offender_id).await,
            Err(StorageError::NodeNotFound { .. })
        ),
        "the rejected compound batch writes nothing"
    );
}
