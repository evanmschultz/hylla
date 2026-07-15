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
    Cursor, HashHex, NodeQuery, ReleaseStamp, Scope, SearchQuery, Snapshot, SnapshotPredicate,
};
use hylla_storage::{
    CasExpectation, CasIntent, SnapshotVersion, Storage, StorageError, WorkingAdvance,
    WorkingAdvanceConflict, WorkingClose, WorkingSetOp,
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
    get_node_stream_page_parity(&mk_fresh_store).await;
    no_silent_cap_cursor_drain(&mk_fresh_store).await;
    forward_only_version_reject(&mk_fresh_store).await;
    at_predicate_returns_closed_history_row(&mk_fresh_store).await;
    working_band_hidden_from_ranges_visible_to_exact_at(&mk_fresh_store).await;
    snapshot_version_mapping_roundtrip_and_conflict(&mk_fresh_store).await;
    node_veracity_round_trips_through_the_port(&mk_fresh_store).await;
    veracity_write_cas_through_the_port(&mk_fresh_store).await;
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
/// honors the version_start-only gate + caller-veracity-kept semantics: a STALE
/// expectation is a LOUD [`StorageError::CasDrift`] (never a stale overwrite),
/// and a fresh-read retry lands, setting `veracity` through the trait object.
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

    // `expected_region_hash` is a placeholder — never consulted under
    // `VeracityWrite` (a paper root has none); the gate is version_start alone.
    let expectation = |version_start: i64| CasExpectation {
        node_id: id.clone(),
        expected_version_start: Snapshot::new(version_start),
        expected_region_hash: HashHex::parse(REGION_HEX).expect("valid hex"),
        intent: CasIntent::VeracityWrite,
    };

    // STALE veracity CAS (expectation still v1) → typed CasDrift, zero writes.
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
    let result = store.apply(make_changeset(scope, vec![at_v1])).await;
    assert!(
        result.is_err(),
        "re-applying an earlier version for an already-open identity must be rejected, never silently accepted"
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
