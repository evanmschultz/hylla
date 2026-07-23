//! Fast integration tier (in-process libsql, no Docker): the §6.12 tier-2
//! pairing checks over a REAL applied graph whose tier-2 nodes are built to the
//! byte-for-byte `code.<Family>` contract `hylla-ingest`'s S2b builder emits
//! (`code.ResourceAcquisition`/`code.ResourceRelease`/`code.Defer`/... contained
//! by a `code.function_item` decl via `Contains` edges).
//!
//! Why not drive `hylla_ingest` end-to-end here: `hylla-checks` does not (and
//! per its crate boundary must not) depend on `hylla-ingest`. The true
//! parse->ingest->classify E2E lives in `hylla-enrich`'s `real_ingest_regression`
//! (unit EA1), which already dev-deps `hylla-ingest`. This suite locks the CHECK
//! logic over the same graph SHAPE, applied into real libsql.

mod support;

use hylla_checks::{GraphCheck, LockBalanceCheck, ResourceLeakCheck, SpawnHygieneCheck};
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, HashHex, Locator, Node, NodeCore,
    NodeId, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use hylla_storage::Storage;
use pretty_assertions::assert_eq;
use support::TestStore;

fn artifact() -> ArtifactRef {
    ArtifactRef::new("github.com/hylla-io/tier2-fixture", "main").unwrap()
}

/// A byte-addressable locator at `line` — tier-2 sites always carry one, so the
/// check can anchor a finding's `source_location`.
fn locator(line: u32) -> Locator {
    Locator {
        file_path: "src/lib.rs".into(),
        start_byte: 0,
        end_byte: 10,
        start_line: line,
        start_col: 4,
        end_line: line,
        end_col: 14,
        region_hash: HashHex::parse("ef46db3751d8e999").unwrap(),
        file_raw_hash: HashHex::parse("ea797be75ac87c05").unwrap(),
        file_norm_hash: HashHex::parse("eff696b098387009").unwrap(),
    }
}

/// A tier-1 decl or tier-2 site node. `loc` present = tier-2 site shape.
fn node(artifact: &ArtifactRef, seg: &str, kind: &str, loc: Option<Locator>) -> Node {
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(artifact).segment(seg).build(),
            scope: Scope::Artifact(artifact.clone()),
            kind: kind.into(),
            name: seg.into(),
            locator: loc,
            content: None,
            veracity: None,
            embedding_rejected: false,
        },
        version: SnapshotWindow::open(Snapshot::new(1)),
        enrichment: None,
    }
}

/// A `Contains` edge parent -> child, mirroring the S2b `contains_edge` shape.
fn contains(from: &NodeId, to: &NodeId, scope: &Scope) -> Edge {
    Edge {
        from: from.clone(),
        to: to.clone(),
        edge_family: EdgeFamily::Contains,
        relation_kind: None,
        scope: scope.clone(),
        algo_provenance: "hylla-ingest.code_builder@0.1.0".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        version: SnapshotWindow::open(Snapshot::new(1)),
    }
}

/// Applies a single tier-1 `code.function_item` parent that contains the given
/// `(segment, kind)` tier-2 sites, each anchored at a distinct line. Returns the
/// parent id.
async fn seed_scope(store: &TestStore, artifact: &ArtifactRef, sites: &[(&str, &str)]) -> NodeId {
    let scope = Scope::Artifact(artifact.clone());
    let parent = node(artifact, "do_work", "code.function_item", None);
    let parent_id = parent.core.id.clone();

    let mut nodes = vec![parent];
    let mut edges = Vec::new();
    for (i, (seg, kind)) in sites.iter().enumerate() {
        let site = node(artifact, seg, kind, Some(locator(10 + i as u32)));
        edges.push(contains(&parent_id, &site.core.id, &scope));
        nodes.push(site);
    }

    store
        .apply(ChangeSet {
            scope,
            evict_file_paths: Vec::new(),
            nodes,
            edges,
        })
        .await
        .expect("seed tier-2 scope");
    parent_id
}

/// Acceptance: unpaired `File::open` (acquisition, no release/defer sibling)
/// yields exactly one finding, located at the acquisition site.
#[tokio::test]
async fn unpaired_resource_acquisition_is_flagged_at_the_acquire_site() {
    let store = TestStore::open().await;
    let artifact = artifact();
    seed_scope(&store, &artifact, &[("open_f", "code.ResourceAcquisition")]).await;

    let findings = ResourceLeakCheck
        .run(&store, &artifact)
        .await
        .expect("resource-leak check run");

    assert_eq!(findings.len(), 1, "one unpaired acquisition");
    let f = &findings[0];
    assert_eq!(f.rule_id, "tier2/resource-acquire-without-release");
    assert!(!f.reasons.is_empty(), "reasons non-empty");
    assert!(f.reasons[0].contains("code.ResourceAcquisition"));
    assert!(
        f.reasons.iter().any(|r| r.contains("RAII")),
        "RAII FP nuance carried in reasons[] (S3a parity): {:?}",
        f.reasons
    );
    let loc = f.source_location.as_ref().expect("source_location Some");
    assert_eq!(loc.start_line, Some(10), "located at the acquire site");
    f.validate().expect("findings are falsifiable");
}

/// Acceptance: acquire + release in the same scope yields NO finding.
#[tokio::test]
async fn resource_acquire_with_release_sibling_yields_no_finding() {
    let store = TestStore::open().await;
    let artifact = artifact();
    seed_scope(
        &store,
        &artifact,
        &[
            ("open_f", "code.ResourceAcquisition"),
            ("drop_f", "code.ResourceRelease"),
        ],
    )
    .await;

    let findings = ResourceLeakCheck.run(&store, &artifact).await.expect("run");
    assert!(findings.is_empty(), "release sibling clears the scope");
}

/// Acceptance: acquire + `code.Defer` (deferred cleanup) also clears the scope.
#[tokio::test]
async fn resource_acquire_with_defer_sibling_yields_no_finding() {
    let store = TestStore::open().await;
    let artifact = artifact();
    seed_scope(
        &store,
        &artifact,
        &[
            ("open_f", "code.ResourceAcquisition"),
            ("cleanup", "code.Defer"),
        ],
    )
    .await;

    let findings = ResourceLeakCheck.run(&store, &artifact).await.expect("run");
    assert!(findings.is_empty(), "defer sibling clears the scope");
}

/// Lock imbalance: `code.LockAcquire` with no `code.LockRelease` is flagged, and
/// the RAII false-positive nuance is carried in the finding's reasons[].
#[tokio::test]
async fn unpaired_lock_acquire_is_flagged_with_raii_nuance() {
    let store = TestStore::open().await;
    let artifact = artifact();
    seed_scope(&store, &artifact, &[("lock_m", "code.LockAcquire")]).await;

    let findings = LockBalanceCheck.run(&store, &artifact).await.expect("run");
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].rule_id, "tier2/lock-acquire-without-release");
    assert!(
        findings[0].reasons.iter().any(|r| r.contains("RAII")),
        "RAII FP nuance carried in reasons[]: {:?}",
        findings[0].reasons
    );
}

/// FALSE-POSITIVE-BY-DESIGN: the spawn hygiene check flags EVERY `code.Spawn`
/// because no join/await tier-2 family exists to pair against yet (deferred).
/// This test name documents the concurrency-check FP case per S3a acceptance.
#[tokio::test]
// Uppercase `KNOWN_FP` is deliberate: the test name is the documented record of
// this concurrency check's false-positive-by-design case (S3a acceptance).
#[allow(non_snake_case)]
async fn spawn_hygiene_flags_every_spawn_KNOWN_FP_no_join_family_yet() {
    let store = TestStore::open().await;
    let artifact = artifact();
    seed_scope(&store, &artifact, &[("spawn_t", "code.Spawn")]).await;

    let findings = SpawnHygieneCheck.run(&store, &artifact).await.expect("run");
    assert_eq!(findings.len(), 1, "every spawn is flagged (heuristic)");
    assert_eq!(findings[0].rule_id, "tier2/spawn-without-join");
    assert!(
        findings[0].reasons.iter().any(|r| r.contains("HEURISTIC")),
        "FP risk stated in reasons[]"
    );
}

/// File-scope (process-lifetime) acquisitions are NOT flagged: the check honors
/// SPEC's "under a tier-1 function parent" by excluding `code.File` parents.
#[tokio::test]
async fn file_scope_acquisition_is_not_flagged() {
    let store = TestStore::open().await;
    let artifact = artifact();
    let scope = Scope::Artifact(artifact.clone());
    let file = node(&artifact, "lib.rs", "code.File", None);
    let file_id = file.core.id.clone();
    let site = node(
        &artifact,
        "static_open",
        "code.ResourceAcquisition",
        Some(locator(1)),
    );
    let edge = contains(&file_id, &site.core.id, &scope);
    store
        .apply(ChangeSet {
            scope,
            evict_file_paths: Vec::new(),
            nodes: vec![file, site],
            edges: vec![edge],
        })
        .await
        .expect("seed file-scope acquisition");

    let findings = ResourceLeakCheck.run(&store, &artifact).await.expect("run");
    assert!(
        findings.is_empty(),
        "file/module-scope acquisition is process-lifetime, not flagged"
    );
}
