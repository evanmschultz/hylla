//! Fast integration tier (in-process SQLite, no Docker): the three drift
//! kinds over real fixture manifests, and the cross-surface vulnerability
//! JOIN spanning dep/CI/Dockerfile findings landed on one real graph.

use std::collections::{BTreeSet, HashMap};

use futures::StreamExt;
use hylla_deps::{CargoManifestParser, DriftKind, ManifestParser};
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, EdgeQuery, Node, NodeCore, NodeId,
    NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use hylla_storage_sqlite::SqliteStorage;
use pretty_assertions::assert_eq;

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
        enrichment: None,
        position: None,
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

/// The stamp an older `hylla-deps` release wrote on its edges.
const OLD_STAMP: &str = "hylla-deps@0.0.1";

/// The stamp this build of `hylla-deps` writes, taken from the crate itself
/// so a version bump never breaks the test.
const OWN_STAMP: &str = concat!("hylla-deps@", env!("CARGO_PKG_VERSION"));

/// Reads, through the normal HEAD edge read, the one edge of `kind` from
/// `from` to `to`, and returns its stored stamp.
async fn stamp_of_the_one_edge(
    store: &dyn hylla_storage::Storage,
    artifact: &ArtifactRef,
    kind: &str,
    from: &NodeId,
    to: &NodeId,
) -> String {
    let rows: Vec<Edge> = store
        .edges(EdgeQuery {
            scope: Some(Scope::Artifact(artifact.clone())),
            kinds: vec![kind.into()],
            from: Some(from.clone()),
            to: Some(to.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("edge read"))
        .collect()
        .await;
    assert_eq!(rows.len(), 1, "exactly one {kind} row from {from} to {to}");
    rows[0].algo_provenance.to_string()
}

/// A store holding edges an older `hylla-deps` stamped still reads under
/// this build, each with its original stamp; edges this build writes carry
/// the crate's own version. Old and new edges have distinct identities, so a
/// new write never overwrites an old row.
#[tokio::test]
async fn old_stamped_edges_still_read_and_new_edges_carry_the_crates_version() {
    let storage = SqliteStorage::open_in_memory()
        .await
        .expect("open in-memory SQLite database");
    storage
        .ensure_schema()
        .await
        .expect("ensure_schema against a fresh database");
    let artifact = artifact();
    let scope = Scope::Artifact(artifact.clone());

    // Old dependency edges: the real producer's output, stamped as an older
    // release wrote it.
    let old_lock = "[[package]]\nname = \"old-a\"\nversion = \"1.0.0\"\ndependencies = [\"old-b\"]\n\n[[package]]\nname = \"old-b\"\nversion = \"1.0.0\"\n";
    let mut old_graph = hylla_deps::build_dependency_graph(
        &artifact,
        Snapshot::new(1),
        "cargo",
        &CargoManifestParser.parse_lock(old_lock).unwrap(),
        &CargoManifestParser.parse_lock_edges(old_lock).unwrap(),
    );
    assert_eq!(old_graph.edges.len(), 1);
    for edge in &mut old_graph.edges {
        edge.algo_provenance = OLD_STAMP.into();
    }

    // Old `flags` edge: a finding an older release landed on `serde`.
    let serde_module = seed_node("serde", "deps.Module");
    let tokio_module = seed_node("tokio", "deps.Module");
    let old_finding = seed_node("old drift finding", "deps.Finding");
    let mut old_flags = flags_edge(&old_finding.core.id, &serde_module.core.id, &artifact);
    old_flags.algo_provenance = OLD_STAMP.into();

    let mut nodes = old_graph.nodes.clone();
    nodes.extend([
        serde_module.clone(),
        tokio_module.clone(),
        old_finding.clone(),
    ]);
    let mut edges = old_graph.edges.clone();
    edges.push(old_flags.clone());
    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes,
            edges,
        })
        .await
        .expect("seed the old-stamped fixture");

    // New edges, written by this build's real producers.
    let new_lock = "[[package]]\nname = \"new-a\"\nversion = \"1.0.0\"\ndependencies = [\"new-b\"]\n\n[[package]]\nname = \"new-b\"\nversion = \"1.0.0\"\n";
    let new_graph = hylla_deps::build_dependency_graph(
        &artifact,
        Snapshot::new(2),
        "cargo",
        &CargoManifestParser.parse_lock(new_lock).unwrap(),
        &CargoManifestParser.parse_lock_edges(new_lock).unwrap(),
    );
    assert_eq!(new_graph.edges.len(), 1);
    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: new_graph.nodes.clone(),
            edges: new_graph.edges.clone(),
        })
        .await
        .expect("land the new dependency graph");

    let drifts = hylla_deps::DriftChecker::check(
        "cargo",
        &CargoManifestParser
            .parse_manifest("[dependencies]\ntokio = \"1.99.0\"\n")
            .unwrap(),
        &CargoManifestParser
            .parse_lock("[[package]]\nname = \"tokio\"\nversion = \"1.40.0\"\n")
            .unwrap(),
    );
    let targets = HashMap::from([("tokio".to_string(), tokio_module.core.id.clone())]);
    let report = hylla_deps::land_drift_findings(
        &storage,
        &artifact,
        Snapshot::new(2),
        &"Cargo.toml".into(),
        &drifts,
        &targets,
    )
    .await
    .expect("land the new drift finding");
    assert_eq!(report.findings_edged, 1);

    let new_flags_from = storage
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            kinds: vec![hylla_deps::join::FLAGS_EDGE_KIND.into()],
            to: Some(tokio_module.core.id.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("edge read").from)
        .collect::<Vec<_>>()
        .await;
    assert_eq!(new_flags_from.len(), 1, "one new flags edge on tokio");

    let old_dep = &old_graph.edges[0];
    let new_dep = &new_graph.edges[0];
    let cases: [(&str, &str, &NodeId, &NodeId, &str); 4] = [
        (
            "old depends_on edge",
            hylla_deps::nav::DEPENDS_ON_KIND,
            &old_dep.from,
            &old_dep.to,
            OLD_STAMP,
        ),
        (
            "old flags edge",
            hylla_deps::join::FLAGS_EDGE_KIND,
            &old_finding.core.id,
            &serde_module.core.id,
            OLD_STAMP,
        ),
        (
            "new depends_on edge",
            hylla_deps::nav::DEPENDS_ON_KIND,
            &new_dep.from,
            &new_dep.to,
            OWN_STAMP,
        ),
        (
            "new flags edge",
            hylla_deps::join::FLAGS_EDGE_KIND,
            &new_flags_from[0],
            &tokio_module.core.id,
            OWN_STAMP,
        ),
    ];
    for (name, kind, from, to, want) in cases {
        let got = stamp_of_the_one_edge(&storage, &artifact, kind, from, to).await;
        assert_eq!(got, want, "{name}");
    }

    // The old finding is still part of the normal cross-surface read.
    let joined = hylla_deps::cross_surface_findings(&storage, &artifact)
        .await
        .expect("run the cross-surface JOIN");
    let flagged: BTreeSet<(NodeId, NodeId)> = joined
        .into_iter()
        .map(|f| (f.finding_id, f.target_id))
        .collect();
    assert_eq!(
        flagged,
        BTreeSet::from([
            (old_finding.core.id.clone(), serde_module.core.id.clone()),
            (new_flags_from[0].clone(), tokio_module.core.id.clone()),
        ])
    );
}
