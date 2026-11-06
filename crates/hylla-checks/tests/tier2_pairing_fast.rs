//! Fast integration tier (in-process SQLite, no Docker): the §6.12 tier-2
//! pairing checks over a REAL applied graph whose tier-2 nodes are built to the
//! byte-for-byte `code.<Family>` contract `hylla-ingest`'s S2b builder emits
//! (`code.ResourceAcquisition`/`code.ResourceRelease`/`code.Defer`/... contained
//! by a `code.function_item` decl via `Contains` edges).
//!
//! Why not drive `hylla_ingest` end-to-end here: `hylla-checks` does not (and
//! per its crate boundary must not) depend on `hylla-ingest`. The true
//! parse->ingest->classify E2E lives in `hylla-enrich`'s `real_ingest_regression`
//! (unit EA1), which already dev-deps `hylla-ingest`. This suite locks the CHECK
//! logic over the same graph SHAPE, applied into real SQLite.

mod support;

use hylla_checks::{
    CheckError, DeclaredUnits, GraphCheck, LockBalanceCheck, ResourceLeakCheck, SpawnHygieneCheck,
    UnitScopeError,
};
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, HashHex, Locator, Node, NodeCore,
    NodeId, NodeIdBuilder, Scope, Snapshot, SnapshotWindow, UnitClass, UnitRuleError, UnitRules,
};
use hylla_storage::Storage;
use pretty_assertions::assert_eq;
use support::TestStore;

fn position() -> hylla_model::IngestPosition {
    hylla_model::IngestPosition {
        release: hylla_model::ReleasePosition {
            scheme: hylla_model::ReleaseAxisScheme::SemverBitpack,
            value: 2 << 42,
            draft: false,
        },
        git: Some(11),
        snapshot: hylla_model::IngestCount::try_from(5).unwrap(),
    }
}

fn artifact() -> ArtifactRef {
    ArtifactRef::new("github.com/hylla-io/tier2-fixture", "main").unwrap()
}

/// The fixture's declaration: every node routes to `rust`, whose kinds are
/// spelled as the fixture stores them.
fn units() -> DeclaredUnits {
    let rules = UnitRules::new(
        "rust",
        [
            ("function_item".to_string(), UnitClass::Unit),
            ("impl_item".to_string(), UnitClass::Container),
            ("let_declaration".to_string(), UnitClass::GraphOnly),
        ],
    )
    .expect("distinct kinds");
    DeclaredUnits::new([rules], |_| Some("rust")).expect("one language")
}

fn resource_leak() -> ResourceLeakCheck {
    ResourceLeakCheck::declared(units())
}

fn lock_balance() -> LockBalanceCheck {
    LockBalanceCheck::declared(units())
}

fn spawn_hygiene() -> SpawnHygieneCheck {
    SpawnHygieneCheck::declared(units())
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
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        axes: hylla_model::AxisWindows::open(position()).unwrap(),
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
        span: None,
        axes: hylla_model::AxisWindows::open(position()).unwrap(),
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
            position: position(),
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

    let findings = resource_leak()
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

    let findings = resource_leak().run(&store, &artifact).await.expect("run");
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

    let findings = resource_leak().run(&store, &artifact).await.expect("run");
    assert!(findings.is_empty(), "defer sibling clears the scope");
}

/// Lock imbalance: `code.LockAcquire` with no `code.LockRelease` is flagged, and
/// the RAII false-positive nuance is carried in the finding's reasons[].
#[tokio::test]
async fn unpaired_lock_acquire_is_flagged_with_raii_nuance() {
    let store = TestStore::open().await;
    let artifact = artifact();
    seed_scope(&store, &artifact, &[("lock_m", "code.LockAcquire")]).await;

    let findings = lock_balance().run(&store, &artifact).await.expect("run");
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

    let findings = spawn_hygiene().run(&store, &artifact).await.expect("run");
    assert_eq!(findings.len(), 1, "every spawn is flagged (heuristic)");
    assert_eq!(findings[0].rule_id, "tier2/spawn-without-join");
    assert!(
        findings[0].reasons.iter().any(|r| r.contains("HEURISTIC")),
        "FP risk stated in reasons[]"
    );
}

/// File-scope (process-lifetime) acquisitions are NOT flagged: the check honors
/// SPEC's "under a tier-1 function parent": no declared unit encloses them.
#[tokio::test]
async fn file_scope_acquisition_is_not_flagged() {
    let store = TestStore::open().await;
    let artifact = artifact();
    let scope = Scope::Artifact(artifact.clone());
    let file = node(&artifact, "lib.rs", "file.Source", None);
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
            position: position(),
            scope,
            evict_file_paths: Vec::new(),
            nodes: vec![file, site],
            edges: vec![edge],
        })
        .await
        .expect("seed file-scope acquisition");

    let findings = resource_leak().run(&store, &artifact).await.expect("run");
    assert!(
        findings.is_empty(),
        "file/module-scope acquisition is process-lifetime, not flagged"
    );
}

/// Applies `nodes` plus a `Contains` edge for every `(parent, child)` index pair.
async fn seed_tree(
    store: &TestStore,
    artifact: &ArtifactRef,
    nodes: &[Node],
    tree: &[(usize, usize)],
) {
    let scope = Scope::Artifact(artifact.clone());
    let edges = tree
        .iter()
        .map(|&(p, c)| contains(&nodes[p].core.id, &nodes[c].core.id, &scope))
        .collect();
    store
        .apply(ChangeSet {
            position: position(),
            scope,
            evict_file_paths: Vec::new(),
            nodes: nodes.to_vec(),
            edges,
        })
        .await
        .expect("seed containment tree");
}

/// A `let` statement is graph-only structure, so an acquisition bound by it
/// pairs with a release anywhere else in the enclosing declared unit.
#[tokio::test]
async fn acquisition_under_a_graph_only_statement_pairs_within_its_unit() {
    let store = TestStore::open().await;
    let artifact = artifact();
    let nodes = [
        node(&artifact, "config_len", "code.function_item", None),
        node(&artifact, "let_file", "code.let_declaration", None),
        node(
            &artifact,
            "open_f",
            "code.ResourceAcquisition",
            Some(locator(3)),
        ),
        node(
            &artifact,
            "drop_f",
            "code.ResourceRelease",
            Some(locator(5)),
        ),
    ];
    seed_tree(&store, &artifact, &nodes, &[(0, 1), (1, 2), (0, 3)]).await;

    let findings = resource_leak().run(&store, &artifact).await.expect("run");
    assert!(
        findings.is_empty(),
        "the release in the same function pairs the statement-bound acquisition: {findings:?}"
    );
}

/// Scope is the NEAREST declared unit: a release in an outer function does not
/// pair an acquisition inside a nested function.
#[tokio::test]
async fn nested_unit_is_its_own_pairing_scope() {
    let store = TestStore::open().await;
    let artifact = artifact();
    let nodes = [
        node(&artifact, "outer", "code.function_item", None),
        node(&artifact, "inner", "code.function_item", None),
        node(
            &artifact,
            "open_f",
            "code.ResourceAcquisition",
            Some(locator(3)),
        ),
        node(
            &artifact,
            "drop_f",
            "code.ResourceRelease",
            Some(locator(9)),
        ),
    ];
    seed_tree(&store, &artifact, &nodes, &[(0, 1), (1, 2), (0, 3)]).await;

    let findings = resource_leak().run(&store, &artifact).await.expect("run");
    let lines: Vec<_> = findings
        .iter()
        .map(|f| f.source_location.as_ref().and_then(|l| l.start_line))
        .collect();
    assert_eq!(
        lines,
        vec![Some(3)],
        "the inner function's acquisition is unpaired"
    );
}

/// An enclosing kind no rule declares is refused by name, never guessed into
/// or out of a scope — for every check that groups by unit.
#[tokio::test]
async fn undeclared_enclosing_kind_fails_loud() {
    let store = TestStore::open().await;
    let artifact = artifact();
    let nodes = [
        node(&artifact, "closure", "code.closure_expression", None),
        node(
            &artifact,
            "open_f",
            "code.ResourceAcquisition",
            Some(locator(3)),
        ),
        node(&artifact, "lock_m", "code.LockAcquire", Some(locator(4))),
        node(&artifact, "spawn_t", "code.Spawn", Some(locator(5))),
    ];
    seed_tree(&store, &artifact, &nodes, &[(0, 1), (0, 2), (0, 3)]).await;

    let checks: [Box<dyn GraphCheck>; 3] = [
        Box::new(resource_leak()),
        Box::new(lock_balance()),
        Box::new(spawn_hygiene()),
    ];
    for check in checks {
        let err = check
            .run(&store, &artifact)
            .await
            .expect_err("an undeclared enclosing kind must refuse");
        match err {
            CheckError::UnitScope(UnitScopeError::Undeclared { kind, source, .. }) => {
                assert_eq!(kind, "code.closure_expression", "{}", check.name());
                assert_eq!(
                    source,
                    UnitRuleError::UndeclaredKind {
                        language: "rust".into(),
                        kind: "closure_expression".into(),
                    }
                );
            }
            other => panic!(
                "{}: expected an undeclared-kind refusal, got {other:?}",
                check.name()
            ),
        }
    }
}

/// A node whose language nothing routes is refused, not treated as unscoped.
#[tokio::test]
async fn unroutable_enclosing_node_fails_loud() {
    let store = TestStore::open().await;
    let artifact = artifact();
    let nodes = [
        node(&artifact, "do_work", "code.function_item", None),
        node(
            &artifact,
            "open_f",
            "code.ResourceAcquisition",
            Some(locator(3)),
        ),
    ];
    seed_tree(&store, &artifact, &nodes, &[(0, 1)]).await;

    let unrouted = DeclaredUnits::new(Vec::<UnitRules>::new(), |_| None).expect("no languages");
    let err = ResourceLeakCheck::declared(unrouted)
        .run(&store, &artifact)
        .await
        .expect_err("an unroutable enclosing node must refuse");
    assert!(
        matches!(err, CheckError::UnitScope(UnitScopeError::Unroutable { ref kind, .. }) if kind == "code.function_item"),
        "{err:?}"
    );
}

/// Two declarations for one language are refused at construction.
#[test]
fn duplicate_language_declaration_is_refused() {
    let rules = || UnitRules::new("rust", Vec::new()).expect("empty");
    let err = DeclaredUnits::new([rules(), rules()], |_| Some("rust")).expect_err("duplicate");
    assert_eq!(
        err,
        UnitScopeError::DuplicateLanguage {
            language: "rust".into()
        }
    );
}
