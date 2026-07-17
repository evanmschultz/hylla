//! `storage_contract_suite` — the ONE executable proof the `Storage`
//! adapter (`hylla-storage-libsql`) must pass.
//!
//! Written once here rather than inline in the adapter crate so the port
//! abstraction (SPEC: `Storage` trait) is provable by construction: any
//! backend that passes this exact function is interchangeable from a caller's
//! point of view (the suite is the port's behavioral spec, ready for a second
//! adapter if one is ever added). Each check below asks for a FRESH store
//! (via `mk_fresh_store`) so a failure in one check can never contaminate
//! another's fixture data.

use std::collections::HashSet;
use std::future::Future;
use std::num::NonZeroU32;

use futures::StreamExt;
use hylla_model::{
    ArtifactRef, ConfidenceTier, Cursor, Edge, EdgeFamily, EdgeQuery, HashHex, NodeQuery,
    ReleaseStamp, Scope, SearchQuery, Snapshot, SnapshotPredicate, SnapshotWindow,
};
use hylla_storage::{
    CasExpectation, CasIntent, SnapshotVersion, Storage, StorageError, VeracityAnchor,
    WorkingAdvance, WorkingAdvanceConflict, WorkingClose, WorkingSetOp,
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
/// supplies something like `|| async { LibsqlStorage::in_memory().await }`.
pub async fn storage_contract_suite<S, F, Fut>(mk_fresh_store: F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    apply_atomicity(&mk_fresh_store).await;
    apply_rejects_working_band_through_the_port(&mk_fresh_store).await;
    apply_rejects_working_band_version_end_through_the_port(&mk_fresh_store).await;
    apply_rejects_working_band_edge_version_end_through_the_port(&mk_fresh_store).await;
    apply_scope_precedes_working_band_through_the_port(&mk_fresh_store).await;
    scope_mismatch_rejected_through_the_port(&mk_fresh_store).await;
    get_node_stream_page_parity(&mk_fresh_store).await;
    no_silent_cap_cursor_drain(&mk_fresh_store).await;
    forward_only_version_reject(&mk_fresh_store).await;
    at_predicate_returns_closed_history_row(&mk_fresh_store).await;
    working_band_hidden_from_ranges_visible_to_exact_at(&mk_fresh_store).await;
    snapshot_version_mapping_roundtrip_and_conflict(&mk_fresh_store).await;
    node_veracity_round_trips_through_the_port(&mk_fresh_store).await;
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
    edge_forward_only_reject_through_the_port(&mk_fresh_store).await;
    mixed_batch_reject_leaves_state_intact_through_the_port(&mk_fresh_store).await;
    closed_row_reopen_keeps_single_row_through_the_port(&mk_fresh_store).await;
    working_advance_single_and_set_through_trait_object(&mk_fresh_store).await;
    search_and_vector_recall_smoke(&mk_fresh_store).await;
}

/// Weighted-graph port invariant (DL-33 OQ1): a node's `veracity` — a durable
/// external-fact weight distinct from `confidence`/`activation` — must survive
/// `apply` → `get_node` unchanged for BOTH the present-fact cases (`Some(0.0)`,
/// `Some(0.5)`) AND the no-fact-asserted case (`None`, the truthful legacy
/// value). Locked in the PORT suite so any adapter (the libsql adapter AND a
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

/// Weighted-graph port invariant (§14.4 external-fact path, Wt2c2c): the
/// retraction pipeline CAS-writes a paper root's `veracity` through
/// [`Storage::apply_cas`] under [`CasIntent::VeracityWrite`] — a locator-less
/// node no `Structural` CAS could anchor. Locked in the PORT suite so ANY adapter
/// honors the per-node version_start + content_hash anchor + caller-veracity-kept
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

    // The gate is per-node `version_start` + `content_hash` (DL-46.1/DL-44); a
    // locator-less paper root has no region anchor. The fingerprint is
    // version-independent for this fixture (constant kind/name, no
    // content/locator), so a single value matches the open row at both v1 and v2.
    let content_hash = make_node(&artifact, "veracity-root", 1)
        .core
        .content_fingerprint();
    let expectation = |version_start: i64| {
        let mut anchors = std::collections::BTreeMap::new();
        anchors.insert(
            id.clone(),
            VeracityAnchor {
                expected_version_start: Snapshot::new(version_start),
                expected_content_hash: content_hash.clone(),
            },
        );
        CasExpectation {
            node_id: id.clone(),
            expected_version_start: Snapshot::new(version_start),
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

/// Weighted-graph port invariant (§14.4 external-fact path, DL-43 MAJOR-3/4):
/// a multi-paper `VeracityWrite` batch must preserve the caller's `veracity` for
/// EVERY id in its per-node `anchors` map (the gated root AND every authoritative
/// sibling) — none silently grafted away — while an UNNAMED node grafts the open
/// row's value forward.
/// Locked in the PORT suite so ANY adapter (and the self-test double, whose
/// veracity graft M4 makes faithful) is held to it.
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
    // fingerprints; C is unnamed. Batch rows advance v1→v2 (DL-46.3).
    let mut anchors = std::collections::BTreeMap::new();
    anchors.insert(
        a_id.clone(),
        VeracityAnchor {
            expected_version_start: Snapshot::new(1),
            expected_content_hash: a_hash,
        },
    );
    anchors.insert(
        b_id.clone(),
        VeracityAnchor {
            expected_version_start: Snapshot::new(1),
            expected_content_hash: b_hash,
        },
    );

    store
        .apply_cas(
            make_changeset(scope.clone(), vec![a2, b2, c2]),
            CasExpectation {
                node_id: a_id.clone(),
                expected_version_start: Snapshot::new(1),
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

/// Weighted-graph port invariant (DL-46.5, axis 1 — working-band reject): a
/// `VeracityWrite` targets a COMMITTED paper root, so a batch minted at a GDD
/// working-band snapshot is a caller bug `reconcile` would destroy — every
/// adapter (and the self-test double this axis makes faithful) must REJECT it
/// with ZERO writes. FAILS against a pre-fix double that skipped the guard.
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
            expected_version_start: Snapshot::new(1),
            expected_content_hash: content_hash,
        },
    );
    let err = store
        .apply_cas(
            make_changeset(scope.clone(), vec![write]),
            CasExpectation {
                node_id: id.clone(),
                expected_version_start: Snapshot::new(1),
                intent: CasIntent::VeracityWrite { anchors },
            },
        )
        .await
        .expect_err("a working-band VeracityWrite batch must be rejected through the port");
    // G2: BOTH backends raise the typed WorkingBandApply variant — no Backend(_)
    // escape hatch, no CasDrift ambiguity. A caller branches on this exact variant.
    assert!(
        matches!(err, StorageError::WorkingBandApply { version_start } if version_start == working),
        "working-band reject must be the typed WorkingBandApply carrying the offender, got {err:?}"
    );
    let head = store
        .get_node(&scope, &id)
        .await
        .expect("HEAD after reject");
    assert_eq!(
        head.version.version_start,
        Snapshot::new(1),
        "root untouched"
    );
    assert_eq!(head.core.veracity, None, "the rejected CAS set no veracity");
}

/// Port invariant (K2 — scope-vs-CAS reject ORDER parity): a `VeracityWrite`
/// batch that is BOTH mixed-scope (a node declaring a foreign `scope`) AND
/// stale-CAS (a drifted anchor the gate would reject) must reject with the SAME
/// typed class on BOTH backends — the SCOPE class ([`StorageError::Backend`],
/// the adapter's `ScopeMismatch` wrapper), NOT the gate's `CasDrift`. The adapter
/// runs `validate_batch` (scope) BEFORE the CAS gate (apply.rs:153); the double
/// must hoist the same guard pre-gate (K2) or it would surface `CasDrift` and
/// diverge. FAILS against a pre-fix double whose scope check ran only at write.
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

    // Foreign scope on the write node (mixed-scope), advancing to v2.
    let foreign = ArtifactRef::new("github.com/other/repo", "main").expect("foreign artifact");
    let mut write = make_node(&artifact, "scope-cas-root", 2);
    write.core.scope = Scope::Artifact(foreign);
    write.core.veracity = Some(1.0);

    // STALE anchor (wrong version_start + wrong content) — the gate WOULD reject
    // with CasDrift if it ran first, so this proves the scope guard precedes it.
    let mut anchors = std::collections::BTreeMap::new();
    anchors.insert(
        id.clone(),
        VeracityAnchor {
            expected_version_start: Snapshot::new(99),
            expected_content_hash: HashHex::parse("dead0000dead0000").expect("hex"),
        },
    );
    let err = store
        .apply_cas(
            make_changeset(scope.clone(), vec![write]),
            CasExpectation {
                node_id: id.clone(),
                expected_version_start: Snapshot::new(99),
                intent: CasIntent::VeracityWrite { anchors },
            },
        )
        .await
        .expect_err("mixed-scope + stale-CAS must be rejected through the port");
    // Scope class wins the race, identically on both backends.
    assert!(
        matches!(err, StorageError::Backend(_)),
        "scope-vs-CAS reject must be the SCOPE class (Backend), not the gate's CasDrift, got {err:?}"
    );
    let head = store
        .get_node(&scope, &id)
        .await
        .expect("HEAD after reject");
    assert_eq!(
        head.version.version_start,
        Snapshot::new(1),
        "root untouched"
    );
    assert_eq!(head.core.veracity, None, "the rejected CAS set no veracity");
}

/// Weighted-graph port invariant (DL-46.5, axis 2 — batch-must-contain-gated-node):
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
    let mut anchors = std::collections::BTreeMap::new();
    anchors.insert(
        gated_id.clone(),
        VeracityAnchor {
            expected_version_start: Snapshot::new(1),
            expected_content_hash: content_hash,
        },
    );
    let err = store
        .apply_cas(
            make_changeset(scope.clone(), vec![unrelated]),
            CasExpectation {
                node_id: gated_id.clone(),
                expected_version_start: Snapshot::new(1),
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
        version: SnapshotWindow::open(Snapshot::new(working)),
    });
    let mut anchors = std::collections::BTreeMap::new();
    anchors.insert(
        root_id.clone(),
        VeracityAnchor {
            expected_version_start: Snapshot::new(1),
            expected_content_hash: content_hash,
        },
    );
    let err = store
        .apply_cas(
            cs,
            CasExpectation {
                node_id: root_id.clone(),
                expected_version_start: Snapshot::new(1),
                intent: CasIntent::VeracityWrite { anchors },
            },
        )
        .await
        .expect_err("a working-band EDGE in a VeracityWrite batch must be rejected");
    assert!(
        matches!(err, StorageError::WorkingBandApply { version_start } if version_start == working),
        "working-band EDGE must reject with typed WorkingBandApply, got {err:?}"
    );
    let head = store.get_node(&scope, &root_id).await.expect("HEAD");
    assert_eq!(
        head.version.version_start,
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
                expected_version_start: Snapshot::new(1),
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
        head.version.version_start,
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
            expected_version_start: Snapshot::new(1),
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
                expected_version_start: Snapshot::new(1),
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
        head.version.version_start,
        Snapshot::new(1),
        "root untouched"
    );
    assert_eq!(
        head.core.veracity,
        Some(0.5),
        "the gated root's veracity survives the rejected mis-keyed CAS"
    );
}

/// Weighted-graph port invariant (G3d/DL-44 — content drift): a same-`version_start`
/// in-place content re-apply (now permitted on BOTH backends) mutates the paper
/// root's content WITHOUT advancing its snapshot; a stale-content veracity CAS
/// must then fail LOUD on the `content_hash` anchor. Locks the DL-44 content axis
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

    // Veracity CAS from the stale read: version_start still matches (open row is
    // v1) but content drifted → LOUD CasDrift on the content anchor. Batch row
    // advances to v2 (DL-46.3), so the reject is the content anchor.
    let mut write = make_node(&artifact, "drift-root", 2);
    write.core.veracity = Some(1.0);
    let mut anchors = std::collections::BTreeMap::new();
    anchors.insert(
        id.clone(),
        VeracityAnchor {
            expected_version_start: Snapshot::new(1),
            expected_content_hash: stale_hash,
        },
    );
    let err = store
        .apply_cas(
            make_changeset(scope.clone(), vec![write]),
            CasExpectation {
                node_id: id.clone(),
                expected_version_start: Snapshot::new(1),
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
    assert_eq!(head.version.version_start, Snapshot::new(1));
    assert_eq!(head.core.veracity, None, "the rejected CAS set no veracity");
    assert_eq!(head.core.content.as_deref(), Some("mutated body"));
}

/// GDD working-band advance (single + set), exercised through a `&dyn Storage`
/// trait object (F1) — trait dispatch, not the adapter's inherent method.
///
/// CAPABILITY-STYLE, mirroring the `Storage::vector()` probe: an adapter that
/// does not back the working band (the self-test `InMemoryStorage` double,
/// which inherits the trait default) returns
/// [`StorageError::WorkingAdvanceUnsupported`] and the check asserts exactly
/// that, then returns — never a silent pass. An adapter that DOES back it (the
/// embedded libsql adapter) must exhibit the real first-edit + set semantics.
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

    // CLOSE op (DL-11) through the port: seed a fresh committed located row,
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
        "a closed node (DL-11 delete) must be invisible at HEAD"
    );
}

/// Port invariant (H1 — duplicate CAS identity): a `VeracityWrite` batch carrying
/// TWO rows for one node identity (`[root@v2 open veracity=0.9, root@v2
/// closed-at-v3]`) is a LOUD [`StorageError::CasDrift`] with ZERO writes on BOTH
/// backends. Without the up-front dup guard the ordered in-place ON CONFLICT
/// upsert lands the identity with NO open row and its veracity DESTROYED (the
/// runtime-proven counterexample) while `reject_non_advancing_veracity` — which
/// inspects only the `.find()`-first row — passes it. Locked in the PORT suite so
/// the libsql adapter AND the self-test double (whose dup guard this makes
/// faithful) both reject it; the seeded open row + its veracity stay intact.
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
            expected_version_start: Snapshot::new(1),
            expected_content_hash: content_hash,
        },
    );
    let err = store
        .apply_cas(
            make_changeset(scope.clone(), vec![open_row, closed_row]),
            CasExpectation {
                node_id: id.clone(),
                expected_version_start: Snapshot::new(1),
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
        head.version.version_start,
        Snapshot::new(1),
        "open row intact at v1"
    );
    assert_eq!(head.version.version_end, None, "still open at HEAD");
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
/// `Ok` (the runtime-proven `dupattack2` shape). Locked in the PORT suite so the
/// libsql adapter AND the self-test double (whose edge dup guard this makes
/// faithful) both reject it.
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
            expected_version_start: Snapshot::new(1),
            expected_content_hash: content_hash,
        },
    );
    let err = store
        .apply_cas(
            cs,
            CasExpectation {
                node_id: id.clone(),
                expected_version_start: Snapshot::new(1),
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
    assert_eq!(head.version.version_start, Snapshot::new(1), "root at v1");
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
            expected_version_start: Snapshot::new(1),
            expected_content_hash: content_hash,
        },
    );
    let err = store
        .apply_cas(
            cs,
            CasExpectation {
                node_id: id.clone(),
                expected_version_start: Snapshot::new(1),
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
    assert_eq!(head.version.version_start, Snapshot::new(1), "root at v1");
    assert_eq!(
        head.core.veracity,
        Some(0.5),
        "root veracity intact — the rejected evict CAS destroyed nothing"
    );
}

/// Port invariant (J4 — edge forward-only): the double now writes edges through
/// the SAME close/upsert path as nodes, so a backward edge write (an open edge at
/// v2, then a same-identity write at v1) is a LOUD typed reject with ZERO edge
/// writes on BOTH backends — the adapter's `close_open_edge_window` guard, now
/// mirrored. Both surface the opaque [`StorageError::Backend`] wrapper (adapter's
/// `LibsqlError::Snapshot` and the double's `NotForwardError` both map there).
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
        version: SnapshotWindow::open(Snapshot::new(version)),
    };

    // Seed the edge open at v2.
    let mut seed = make_changeset(scope.clone(), Vec::new());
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
        edges[0].version.version_start,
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
        version: SnapshotWindow::open(Snapshot::new(version)),
    };

    // Seed the edge open at v2 so a same-identity v1 write is backward.
    let mut seed = make_changeset(scope.clone(), Vec::new());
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
    assert_eq!(edges[0].version.version_start, Snapshot::new(2));
}

/// Port invariant (J5c — closed-row re-open keeps ONE row): an identity whose only
/// row at a `version_start` is CLOSED, re-upserted OPEN at that same
/// `version_start`, must REPLACE the closed row IN PLACE (the adapter's
/// `ON CONFLICT (… version_start) DO UPDATE` keeps ONE row) — never leave a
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

    // A single dup-in-batch apply lands ONE row at v2 that is then closed in place
    // at v3 (plain apply is last-wins, not CAS): open@v2 then closed@v3 for the
    // same identity collapses to a single closed row.
    let open_v2 = make_node(&artifact, "reopen", 2);
    let id = open_v2.core.id.clone();
    let mut closed_v2 = make_node(&artifact, "reopen", 2);
    closed_v2.version = SnapshotWindow::open(Snapshot::new(2))
        .close(Snapshot::new(3))
        .expect("close v2 at v3");
    store
        .apply(make_changeset(scope.clone(), vec![open_v2, closed_v2]))
        .await
        .expect("dup-in-batch apply collapses to one closed row");
    // No open row now.
    assert!(
        matches!(
            store.get_node(&scope, &id).await,
            Err(StorageError::NodeNotFound { .. })
        ),
        "the identity has no open row after the in-place close"
    );

    // Re-upsert OPEN at the SAME version_start=2: must RE-OPEN the closed row in
    // place, not push a second row at the same PK.
    store
        .apply(make_changeset(
            scope.clone(),
            vec![make_node(&artifact, "reopen", 2)],
        ))
        .await
        .expect("re-open at v2");

    // HEAD is the re-opened v2 row.
    let head = store.get_node(&scope, &id).await.expect("HEAD reopened");
    assert_eq!(head.version.version_start, Snapshot::new(2));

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

/// Port invariant (H4 — working-band on plain apply): the GENERAL write unit must
/// reject a GDD working-band `version_start` (`>= SCALE`, off a committed `SCALE`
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
        matches!(err, StorageError::WorkingBandApply { version_start } if version_start == working),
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
/// `version_start`, working-band `version_end` — `>= SCALE`, off a committed
/// boundary) on BOTH backends, typed [`StorageError::WorkingBandApply`] carrying
/// the offending END snapshot, ZERO writes. This is the probe5 shape: such a row
/// is NOT the residue `reconcile_working_band` deletes — it is the committed row
/// reconcile RESURRECTS (`version_end → NULL`), phantom-reopening a closed window
/// the next ingest. FAILS against a pre-fix backend whose guard scans only
/// `version_start`.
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
        matches!(err, StorageError::WorkingBandApply { version_start } if version_start == working),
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
/// (committed `version_start`, working-band `version_end`) on BOTH backends — typed
/// [`StorageError::WorkingBandApply`] carrying the offending END, ZERO writes. The
/// adapter's `reject_working_band` and the double's `working_band_offender` BOTH
/// `.chain(e.version.version_end)` (apply.rs:393 / self_test.rs); dropping that
/// chain (the surviving mutant) lets a closed-into-working-band EDGE — the row the
/// next ingest's `reconcile_working_band` RESURRECTS (`version_end → NULL`),
/// phantom-reopening a closed edge window — slip past `version_start`-only scan.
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
        version: SnapshotWindow::open(Snapshot::new(committed))
            .close(Snapshot::new(working))
            .expect("close forward into the working band"),
    });

    let err = store
        .apply(cs)
        .await
        .expect_err("an edge closed into the working band must be rejected through the port");
    assert!(
        matches!(err, StorageError::WorkingBandApply { version_start } if version_start == working),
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
/// [`StorageError::WorkingBandApply`], on BOTH backends. The libsql adapter runs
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
    // snapshot — both faults present, scope must win (adapter's pre-guard order).
    let working = Snapshot::committed(1).expect("committed(1)").value() + 1;
    let other = ArtifactRef::new("github.com/hylla-io/other-scope", "main").expect("valid ref");
    let mut node = make_node(&artifact, "scope-over-wb", working);
    node.core.scope = Scope::Artifact(other);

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
/// single-scope invariant the libsql adapter's `validate_batch` enforces
/// (`ScopeMismatch`), mirrored by the self-test double. Neither backend surfaces a
/// dedicated port variant (the adapter maps `LibsqlError::ScopeMismatch` through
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
    let other = ArtifactRef::new("github.com/hylla-io/other-scope", "main").expect("valid ref");
    let mut node = make_node(&artifact, "scope-mismatch", 1);
    node.core.scope = Scope::Artifact(other);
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

/// SPEC §1.1.22 NO SILENT CAPS: an unlimited stream over a >100-row fixture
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
/// id) must be rejected — forward-only ingest (SPEC §3.1.13/§3.7).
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
    // H7: tighten from a bare `is_err()` to the typed variant BOTH backends map a
    // forward-only reject to — the opaque `Backend` wrapper (adapter:
    // `LibsqlError::Snapshot`; double: `NotForwardError`). Neither surfaces a
    // dedicated port variant, so `Backend(_)` is the common typed assertion; it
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

/// F2 port invariant (F-NEW-2): a WORKING-band row (`version_start % SCALE !=
/// 0`, an in-flight GDD edit) is INVISIBLE to every committed-range/history
/// comparator (`Before`/`AtOrBefore`/`After`/`AtOrAfter`) yet still VISIBLE to
/// the EXACT `At(working)` read. Locked HERE, in the port suite, so ANY adapter
/// (the libsql adapter AND a future Nebula seam) is held to it — uncommitted
/// keystrokes must never leak into a release range or a lagom-pinned
/// snapshot-bound authority read, on any backend.
///
/// One identity, two windows: committed band 1 `[1·SCALE, working)` then the
/// working `(1,1)` row a GDD first-edit `advance_working` mints
/// `[1·SCALE+1, ∞)`, closing the committed window at the working snapshot. The
/// working row arises ONLY via `advance_working` (the ratified model — a
/// `ChangeSet` `apply` can no longer land a working band; the libsql adapter's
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
    // first-edit `advance_working` (never a `ChangeSet` apply, which the libsql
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

    // The working row's version_start (1·SCALE+5) falls inside each committed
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
}

/// Snapshot↔version mapping (SPEC §3.1.2.2, F4 ruling): a recorded
/// `(snapshot, version, label, git_hash)` row reads back exactly (incl. a
/// legal `version: None` row for an artifact with no release notion,
/// §3.1.2.1); re-recording the SAME `(artifact, branch, snapshot)` key is a
/// typed [`StorageError::SnapshotVersionConflict`] with zero overwrite, never
/// a silent replace (a wrong version/hash would poison the time-travel
/// deps-context query §3.1.2 depends on).
async fn snapshot_version_mapping_roundtrip_and_conflict<S, F, Fut>(mk: &F)
where
    S: Storage,
    F: Fn() -> Fut,
    Fut: Future<Output = S>,
{
    let store = mk().await;
    store.ensure_schema().await.expect("ensure_schema");
    let artifact = test_artifact();

    // A SemverBitpack row at committed band 2.
    let full = SnapshotVersion {
        snapshot: Snapshot::committed(2).expect("committed(2)"),
        version: Some(ReleaseStamp::semver_bitpack(42)),
        label: Some("v1.2.3".into()),
        git_hash: Some("deadbeef".into()),
    };
    store
        .record_snapshot_version(&artifact, &full)
        .await
        .expect("record SemverBitpack mapping row");

    // A GitOrdinal row at band 3 — proves the scheme discriminator round-trips
    // distinctly (DL-25): a small ordinal value carries its own scheme, never
    // silently read back as SemverBitpack.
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

    // A version-NULL row is legal (§3.1.2.1) — proves NULL round-trips as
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
        "all three recorded rows must read back exactly (SemverBitpack, GitOrdinal, None)"
    );
    assert_eq!(
        rows.len(),
        3,
        "exactly the three recorded rows, no phantoms"
    );

    // Re-recording the SAME key fails LOUD and overwrites nothing.
    let clobber = SnapshotVersion {
        version: Some(ReleaseStamp::semver_bitpack(99)),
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
    let target = make_node(&artifact, "distinctive-search-target-xyz123", 1);
    let target_id = target.core.id.clone();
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

    if let Some(vector) = store.vector() {
        let embedding = vec![0.1_f32; 8];
        let k = NonZeroU32::new(1).expect("1 is non-zero");
        vector
            .top_k(&embedding, k, Some(&scope))
            .await
            .expect("vector top_k must not error when the adapter advertises the capability");
    }
}
