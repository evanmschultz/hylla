//! Fast integration tier (in-process SQLite, no Docker): the three drift
//! kinds over real fixture manifests, and the cross-surface vulnerability
//! JOIN spanning dep/CI/Dockerfile findings landed on one real graph.

use std::collections::{BTreeSet, HashMap};

use hylla_deps::{CargoManifestParser, DriftKind, ManifestParser};
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeId,
    NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use hylla_storage_sqlite::SqliteStorage;
use pretty_assertions::assert_eq;

fn position() -> hylla_model::IngestPosition {
    hylla_model::IngestPosition {
        release: hylla_model::ReleasePosition::code(
            None,
            Some(hylla_model::Version::from_raw(1 << 42)),
        )
        .unwrap(),
        git: Some(17),
        snapshot: hylla_model::IngestCount::try_from(37).unwrap(),
    }
}

fn artifact() -> ArtifactRef {
    ArtifactRef::new("github.com/hylla-io/deps-fixture", "main").unwrap()
}

fn seed_node(name: &str, kind: &str) -> Node {
    let artifact = artifact();
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(&artifact).segment(name).build(),
            scope: Scope::Artifact(artifact),
            kind: kind.into(),
            name: name.into(),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(Snapshot::new(1)),
        axes: hylla_model::AxisWindows::open(position()).unwrap(),
        enrichment: None,
    }
}

fn flags_edge(from: &NodeId, to: &NodeId, artifact: &ArtifactRef) -> Edge {
    Edge {
        from: from.clone(),
        to: to.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("flags".into()),
        scope: Scope::Artifact(artifact.clone()),
        algo_provenance: "test-fixture@0.0.0".into(),
        confidence: 0.7,
        confidence_tier: ConfidenceTier::Inferred,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::new(2)),
        axes: hylla_model::AxisWindows::open(position()).unwrap(),
    }
}

/// Real `Cargo.toml`/`Cargo.lock`-shaped fixtures constructed to exercise
/// all three drift kinds at once: `tokio` is declared but unlocked
/// (`ManifestOnly`), `cfg-if` is locked but undeclared (`LockOnly`), and
/// `serde`'s locked patch version disagrees with the manifest requirement
/// (`VersionMismatch`).
#[test]
fn cargo_manifest_and_lock_fixtures_produce_all_three_drift_kinds() {
    let manifest = r#"
[dependencies]
tokio = "1.40.0"
serde = "1.0.0"
"#;
    let lock = r#"
[[package]]
name = "serde"
version = "1.0.5"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "cfg-if"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;

    let declared = CargoManifestParser.parse_manifest(manifest).unwrap();
    let locked = CargoManifestParser.parse_lock(lock).unwrap();
    let drifts = hylla_deps::DriftChecker::check("cargo", &declared, &locked);

    assert_eq!(drifts.len(), 3);
    let kinds: BTreeSet<DriftKind> = drifts.iter().map(|d| d.kind).collect();
    assert_eq!(
        kinds,
        BTreeSet::from([
            DriftKind::ManifestOnly,
            DriftKind::LockOnly,
            DriftKind::VersionMismatch,
        ])
    );
}

/// Lands a real dep-drift finding plus two synthetic (but realistically
/// shaped) CI/Dockerfile findings — simulating what `hylla-checks`' SARIF
/// ingest would independently write — and proves [`cross_surface_findings`]
/// reads all three back JOINed on one graph, grouped by surface.
#[tokio::test]
async fn cross_surface_join_spans_deps_ci_and_docker_findings_on_one_graph() {
    let storage = SqliteStorage::open_in_memory()
        .await
        .expect("open in-memory SQLite database");
    storage
        .ensure_schema()
        .await
        .expect("ensure_schema against a fresh database");
    let artifact = artifact();

    // Seed one target node per surface this JOIN must span.
    let deps_module = seed_node("tokio", "deps.Module");
    let ci_workflow = seed_node("ci.yml", "build.Workflow");
    let docker_stage = seed_node("Dockerfile", "docker.Stage");
    storage
        .apply(ChangeSet {
            scope: Scope::Artifact(artifact.clone()),
            position: position(),
            evict_file_paths: Vec::new(),
            nodes: vec![
                deps_module.clone(),
                ci_workflow.clone(),
                docker_stage.clone(),
            ],
            edges: Vec::new(),
        })
        .await
        .expect("seed target nodes");

    // Real dep-drift finding via the actual manifest/lock parse + check.
    let manifest = "[dependencies]\ntokio = \"1.99.0\"\n";
    let lock = "[[package]]\nname = \"tokio\"\nversion = \"1.40.0\"\n";
    let declared = CargoManifestParser.parse_manifest(manifest).unwrap();
    let locked = CargoManifestParser.parse_lock(lock).unwrap();
    let drifts = hylla_deps::DriftChecker::check("cargo", &declared, &locked);
    assert_eq!(
        drifts,
        vec![hylla_deps::DepDrift {
            package: "tokio".into(),
            ecosystem: "cargo".into(),
            kind: DriftKind::VersionMismatch,
            manifest_version: Some("1.99.0".into()),
            locked_version: Some("1.40.0".into()),
        }]
    );

    let mut targets = HashMap::new();
    targets.insert("tokio".to_string(), deps_module.core.id.clone());

    let report = hylla_deps::land_drift_findings(
        &storage,
        &artifact,
        Snapshot::new(2),
        position(),
        &"Cargo.toml".into(),
        &drifts,
        &targets,
    )
    .await
    .expect("land the dep-drift finding");
    assert_eq!(report.findings_landed, 1);
    assert_eq!(report.findings_edged, 1);

    // Synthetic CI + Dockerfile findings, landed with the same `flags`
    // convention `hylla-checks`' SARIF ingest uses — this crate never
    // depends on `hylla-checks`, so the fixture writes them directly.
    let ci_finding = seed_node("zizmor: unpinned-uses", "checks.Finding");
    let docker_finding = seed_node("hadolint: DL3007", "checks.Finding");
    storage
        .apply(ChangeSet {
            scope: Scope::Artifact(artifact.clone()),
            position: position(),
            evict_file_paths: Vec::new(),
            nodes: vec![ci_finding.clone(), docker_finding.clone()],
            edges: vec![
                flags_edge(&ci_finding.core.id, &ci_workflow.core.id, &artifact),
                flags_edge(&docker_finding.core.id, &docker_stage.core.id, &artifact),
            ],
        })
        .await
        .expect("seed CI + Dockerfile findings");

    let joined = hylla_deps::cross_surface_findings(&storage, &artifact)
        .await
        .expect("run the cross-surface JOIN");

    assert_eq!(joined.len(), 3, "one joined finding per surface");
    let surfaces: BTreeSet<String> = joined.iter().map(|f| f.surface.clone()).collect();
    assert_eq!(
        surfaces,
        BTreeSet::from([
            "deps".to_string(),
            "build".to_string(),
            "docker".to_string()
        ])
    );
}
