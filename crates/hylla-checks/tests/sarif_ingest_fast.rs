//! Fast integration tier (in-process SQLite, no Docker): ingest REAL
//! zizmor/OSV-Scanner SARIF output onto a real ingested fixture graph and
//! prove finding nodes land edged to the real code nodes they reference.
//!
//! The two fixtures under `hylla-findings/tests/fixtures/` are captured real
//! scanner output (see that crate's own `sarif_fixtures.rs` doc comment),
//! reused here rather than re-authoring a synthetic sample — this is the
//! "real zizmor/OSV SARIF fixture" the acceptance spec calls for.

mod support;

use hylla_model::{
    ArtifactRef, ChangeSet, HashHex, Locator, Node, NodeCore, NodeIdBuilder, Scope, Snapshot,
    SnapshotWindow,
};
use hylla_storage::Storage;
use pretty_assertions::assert_eq;
use support::TestStore;

fn position() -> hylla_model::IngestPosition {
    hylla_model::IngestPosition {
        release: hylla_model::ReleasePosition {
            scheme: hylla_model::ReleaseAxisScheme::SemverBitpack,
            value: 3 << 42,
            draft: false,
        },
        git: Some(83),
        snapshot: hylla_model::IngestCount::try_from(19).unwrap(),
    }
}

fn artifact() -> ArtifactRef {
    ArtifactRef::new("github.com/hylla-io/checks-fixture", "main").unwrap()
}

/// Loads and parses a fixture from `hylla-findings`' own `tests/fixtures/`
/// directory — the type this deserializes into is inferred purely from
/// `hylla_findings::from_sarif`'s parameter type, so this crate never needs
/// to name (or depend on) `serde_sarif` directly.
fn load_findings(fixture_name: &str) -> Vec<hylla_findings::Finding> {
    let path = format!(
        "{}/../hylla-findings/tests/fixtures/{fixture_name}",
        std::env::var("CARGO_MANIFEST_DIR").expect("runtime test package")
    );
    let bytes = std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("fixture {path} must be readable: {err}"));
    let sarif = serde_json::from_str(&bytes)
        .unwrap_or_else(|err| panic!("fixture {path} must be valid SARIF: {err}"));
    hylla_findings::from_sarif(&sarif).expect("real scanner output is falsifiable")
}

fn locator(file_path: &str, start_line: u32, end_line: u32) -> Locator {
    Locator {
        file_path: file_path.into(),
        start_byte: 0,
        end_byte: 1,
        start_line,
        start_col: 0,
        end_line,
        end_col: 1,
        region_hash: HashHex::parse("ef46db3751d8e999").unwrap(),
        file_raw_hash: HashHex::parse("ea797be75ac87c05").unwrap(),
        file_norm_hash: HashHex::parse("eff696b098387009").unwrap(),
    }
}

fn code_node(name: &str, locator: Locator) -> Node {
    let artifact = artifact();
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(&artifact).segment(name).build(),
            scope: Scope::Artifact(artifact),
            kind: "build.Workflow".into(),
            name: name.into(),
            locator: Some(locator),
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

/// A real zizmor 1.26.1 run over `ci.yml` reports 7 findings — 1
/// `artipacked`, 1 `excessive-permissions`, 5 `unpinned-uses` — all on that
/// one workflow file (severities: 2 `warning`, 5 `error`); ingesting the
/// workflow node must land a `flags` edge from every finding to it.
#[tokio::test]
async fn zizmor_sarif_lands_finding_nodes_edged_to_the_real_workflow_nodes() {
    let store = TestStore::open().await;
    let artifact = artifact();

    let ci_node = code_node("ci.yml", locator("ci.yml", 1, 200));
    store
        .apply(ChangeSet {
            position: position(),
            scope: Scope::Artifact(artifact.clone()),
            evict_file_paths: Vec::new(),
            nodes: vec![ci_node.clone()],
            edges: Vec::new(),
        })
        .await
        .expect("seed the fixture workflow node");

    let findings = load_findings("zizmor_real.sarif.json");
    assert_eq!(
        findings.len(),
        7,
        "the real zizmor 1.26.1 fixture carries 7 findings over ci.yml"
    );
    let unpinned_uses = findings
        .iter()
        .filter(|f| f.rule_id == "zizmor/unpinned-uses")
        .count();
    assert_eq!(unpinned_uses, 5, "5 unpinned action refs in ci.yml");
    let artipacked = findings
        .iter()
        .filter(|f| f.rule_id == "zizmor/artipacked")
        .count();
    assert_eq!(artipacked, 1);
    let excessive_permissions = findings
        .iter()
        .filter(|f| f.rule_id == "zizmor/excessive-permissions")
        .count();
    assert_eq!(excessive_permissions, 1);

    let report =
        hylla_checks::land_findings(&store, &artifact, Snapshot::new(2), position(), &findings)
            .await
            .expect("landing real zizmor findings");

    assert_eq!(report.findings_landed, 7);
    assert_eq!(
        report.findings_edged, 7,
        "every finding resolves to the ci.yml workflow node"
    );
    assert_eq!(report.findings_unmatched, 0);

    // Read the finding nodes + edges back for real — proving they actually
    // persisted, not just that `apply` reported success.
    let scope = Scope::Artifact(artifact.clone());
    let all_nodes: Vec<_> = {
        use futures::StreamExt;
        store
            .nodes(hylla_model::NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            })
            .map(|r| r.expect("node read"))
            .collect()
            .await
    };
    let finding_nodes: Vec<_> = all_nodes
        .iter()
        .filter(|n| n.core.kind.as_str() == "checks.Finding")
        .collect();
    assert_eq!(finding_nodes.len(), 7);
    for node in &finding_nodes {
        let axes = node.axes.endpoints();
        assert_eq!(axes.version_start, 3 << 42);
        assert_eq!(axes.git_start, 83);
        assert_eq!(axes.snapshot_start, 19);
        assert!(node.axes.is_open());
        assert_eq!(node.version.version_start, Snapshot::new(2));
    }

    let all_edges: Vec<_> = {
        use futures::StreamExt;
        store
            .edges(hylla_model::EdgeQuery {
                scope: Some(scope),
                ..Default::default()
            })
            .map(|r| r.expect("edge read"))
            .collect()
            .await
    };
    let flag_edges: Vec<_> = all_edges.iter().filter(|e| e.label() == "flags").collect();
    assert_eq!(flag_edges.len(), 7);
    for edge in &flag_edges {
        let axes = edge.axes.endpoints();
        assert_eq!(axes.version_start, 3 << 42);
        assert_eq!(axes.git_start, 83);
        assert_eq!(axes.snapshot_start, 19);
        assert!(edge.axes.is_open());
        assert_eq!(edge.version.version_start, Snapshot::new(2));
    }
    assert!(
        flag_edges.iter().all(|e| e.to == ci_node.core.id),
        "every flags edge must target the real ci.yml workflow node"
    );
}

/// A real osv-scanner run reports one advisory against an absolute
/// `file:///.../Cargo.lock` URI (no line/column) — resolution must still
/// match it to a repo-relative `Cargo.lock` node by basename alone.
#[tokio::test]
async fn osv_scanner_sarif_lands_and_edges_by_basename_only() {
    let store = TestStore::open().await;
    let artifact = artifact();

    let lockfile_node = code_node("Cargo.lock", locator("Cargo.lock", 1, 9999));
    store
        .apply(ChangeSet {
            position: position(),
            scope: Scope::Artifact(artifact.clone()),
            evict_file_paths: Vec::new(),
            nodes: vec![lockfile_node.clone()],
            edges: Vec::new(),
        })
        .await
        .expect("seed the fixture lockfile node");

    let findings = load_findings("osv_scanner_real.sarif.json");
    assert_eq!(findings.len(), 1);

    let report =
        hylla_checks::land_findings(&store, &artifact, Snapshot::new(2), position(), &findings)
            .await
            .expect("landing real osv-scanner findings");

    assert_eq!(report.findings_landed, 1);
    assert_eq!(report.findings_edged, 1);
    assert_eq!(report.findings_unmatched, 0);
}

/// A finding pointing at a file this artifact's graph has no node for still
/// lands as a finding node (never silently dropped) but carries no edge —
/// and the report says so via `findings_unmatched`, not a discrepancy the
/// caller has to notice by counting edges themselves.
#[tokio::test]
async fn a_finding_with_no_resolvable_target_lands_unmatched_not_dropped() {
    let store = TestStore::open().await;
    let artifact = artifact();

    let finding = hylla_findings::Finding {
        tool_name: "hadolint".to_string(),
        rule_id: "DL3007".to_string(),
        level: hylla_findings::Severity::Warning,
        reasons: vec!["Using latest is prone to errors".to_string()],
        source_location: Some(hylla_findings::SourceLocation {
            file_path: "Dockerfile".into(),
            start_line: Some(1),
            start_column: None,
        }),
    };

    let report = hylla_checks::land_findings(
        &store,
        &artifact,
        Snapshot::new(1),
        position(),
        std::slice::from_ref(&finding),
    )
    .await
    .expect("landing an unresolvable finding still succeeds");

    assert_eq!(report.findings_landed, 1);
    assert_eq!(report.findings_edged, 0);
    assert_eq!(report.findings_unmatched, 1);
}

/// Two distinct findings sharing one `rule_id` at two different locations in
/// two different files (exactly the shape a real zizmor run produces for its
/// `unpinned-uses` rule, once per unpinned `uses:` step, potentially across
/// workflow files) must keep stable, distinct identities regardless of the
/// order they arrive in a batch — a batch-position-derived id would let a
/// re-ingest with the results in the other order silently reassign an
/// existing finding node's identity/edge to a different location.
///
/// The two findings resolve to two DIFFERENT real code nodes
/// (`ci_node`/`release_node`), which is what makes this test able to
/// actually falsify a batch-index-keyed id: comparing the sorted SET of ids
/// before/after reordering (as an earlier version of this test did) cannot
/// distinguish "id derived from content" from "id derived from batch
/// position" — with exactly two items, both schemes always produce the same
/// two-element id set regardless of order. What a position-derived scheme
/// CANNOT preserve is *which id points at which target*: reversing the
/// batch would swap index 0/1, so the finding that resolves to `ci_node`
/// would get the OTHER run's id. Tracking "the id whose `flags` edge points
/// at `ci_node`" (and the same for `release_node`) across both runs is the
/// signal that actually catches the bug.
#[tokio::test]
async fn same_rule_at_two_locations_keeps_stable_identity_across_reordering() {
    let store = TestStore::open().await;
    let artifact = artifact();

    let ci_node = code_node("ci.yml", locator("ci.yml", 1, 200));
    let release_node = code_node("release.yml", locator("release.yml", 1, 200));
    store
        .apply(ChangeSet {
            position: position(),
            scope: Scope::Artifact(artifact.clone()),
            evict_file_paths: Vec::new(),
            nodes: vec![ci_node.clone(), release_node.clone()],
            edges: Vec::new(),
        })
        .await
        .expect("seed the fixture workflow nodes");

    let finding_at = |file_path: &str, line: u32| hylla_findings::Finding {
        tool_name: "zizmor".to_string(),
        rule_id: "unpinned-uses".to_string(),
        level: hylla_findings::Severity::Warning,
        reasons: vec![format!("unpinned action at {file_path}:{line}")],
        source_location: Some(hylla_findings::SourceLocation {
            file_path: file_path.into(),
            start_line: Some(line),
            start_column: None,
        }),
    };
    let finding_ci = finding_at("ci.yml", 10);
    let finding_release = finding_at("release.yml", 40);

    let scope = Scope::Artifact(artifact.clone());

    // Reads back every landed finding node and returns, for each of
    // `ci_node`/`release_node`, the id of the finding node whose `flags`
    // edge targets it — the identity is recovered structurally (via the
    // real edge, not by parsing the id string), so this stays agnostic to
    // however `land_findings` happens to build its ids.
    let finding_id_targeting = |target: hylla_model::NodeId| {
        let scope = scope.clone();
        let store = &store;
        async move {
            use futures::StreamExt;
            let edges: Vec<_> = store
                .edges(hylla_model::EdgeQuery {
                    scope: Some(scope),
                    ..Default::default()
                })
                .map(|r| r.expect("edge read"))
                .filter(|e| {
                    let matches = e.label() == "flags" && e.to == target;
                    async move { matches }
                })
                .collect()
                .await;
            assert_eq!(
                edges.len(),
                1,
                "exactly one finding must flag this target at this point in the test"
            );
            edges[0].from.clone()
        }
    };

    // Run 1: [ci finding, release finding].
    let report_1 = hylla_checks::land_findings(
        &store,
        &artifact,
        Snapshot::new(2),
        position(),
        &[finding_ci.clone(), finding_release.clone()],
    )
    .await
    .expect("landing run 1");
    assert_eq!(report_1.findings_landed, 2);
    assert_eq!(
        report_1.findings_edged, 2,
        "both findings resolve to a node"
    );

    let id_for_ci_run_1 = finding_id_targeting(ci_node.core.id.clone()).await;
    let id_for_release_run_1 = finding_id_targeting(release_node.core.id.clone()).await;
    assert_ne!(
        id_for_ci_run_1, id_for_release_run_1,
        "two distinct locations must get two distinct ids"
    );

    // Run 2: the SAME two real findings, re-scanned in the OTHER order —
    // simulating a scanner run whose result ordering differs from run 1.
    hylla_checks::land_findings(
        &store,
        &artifact,
        Snapshot::new(3),
        position(),
        &[finding_release, finding_ci],
    )
    .await
    .expect("landing run 2 with reversed ordering");

    let id_for_ci_run_2 = finding_id_targeting(ci_node.core.id.clone()).await;
    let id_for_release_run_2 = finding_id_targeting(release_node.core.id.clone()).await;

    assert_eq!(
        id_for_ci_run_1, id_for_ci_run_2,
        "the finding that flags ci_node must keep the SAME id across a \
         reordered re-ingest — a batch-position-derived id would swap this \
         with the release finding's id when the batch order reverses"
    );
    assert_eq!(
        id_for_release_run_1, id_for_release_run_2,
        "the finding that flags release_node must keep the SAME id across a \
         reordered re-ingest"
    );

    // And re-ingesting must upsert onto the same two ids, never create
    // extras — the total finding-node count stays at 2, not 4.
    use futures::StreamExt;
    let total_finding_nodes = store
        .nodes(hylla_model::NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("node read"))
        .filter(|n| {
            let is_finding = n.core.kind.as_str() == "checks.Finding";
            if is_finding {
                assert_eq!(n.axes.endpoints().version_start, 3 << 42);
                assert_eq!(n.axes.endpoints().git_start, 83);
                assert_eq!(n.axes.endpoints().snapshot_start, 19);
                assert_eq!(n.version.version_start, Snapshot::new(3));
            }
            async move { is_finding }
        })
        .count()
        .await;
    assert_eq!(
        total_finding_nodes, 2,
        "re-ingesting the same two findings must upsert onto the same two \
         ids, never create extras"
    );
}

#[tokio::test]
async fn published_landing_refuses_missing_context_without_writing() {
    let store = TestStore::open().await;
    let artifact = artifact();
    let findings = load_findings("osv_scanner_real.sarif.json");
    let error =
        hylla_checks::land_published_findings(&store, &artifact, Snapshot::new(7), &findings)
            .await
            .expect_err("a scanner must not invent an ingest position");
    assert!(
        matches!(error, hylla_checks::IngestError::MissingPublicationPosition(ref scope) if scope == &artifact)
    );
    use futures::StreamExt;
    let nodes: Vec<_> = store
        .nodes(hylla_model::NodeQuery {
            scope: Some(Scope::Artifact(artifact)),
            ..Default::default()
        })
        .collect()
        .await;
    assert!(nodes.is_empty(), "refusal must precede publication");
}

/// An empty finding batch is a documented no-op, not a wasted `apply` call.
#[tokio::test]
async fn empty_findings_batch_is_a_no_op() {
    let store = TestStore::open().await;
    let artifact = artifact();

    let report = hylla_checks::land_findings(&store, &artifact, Snapshot::new(1), position(), &[])
        .await
        .expect("empty batch");
    assert_eq!(report, hylla_checks::LandReport::default());
}
