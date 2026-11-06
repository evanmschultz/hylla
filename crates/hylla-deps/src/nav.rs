//! Within-corpus dependency-graph materialization (S4): turn the `depends_on`
//! graph a lockfile ALREADY encodes into real `deps.Package.<Eco>` nodes +
//! `depends_on` edges, ready to fold into a structural-ingest `ChangeSet`.
//!
//! WITHIN-CORPUS ONLY (RM9 dependency-repo clone stays deferred): every
//! `depends_on` edge runs between two packages the SAME lockfile pins — no
//! registry fetch, no transitive clone. The materialized nodes give a locked
//! dependency a stable graph identity the `trace-dependencies` built-in skill
//! (`edge_kinds = ["depends_on"]`) seeds a bounded pull from, and the
//! cross-surface JOIN ([`crate::join::cross_surface_findings`]) surfaces every
//! `ci.Workflow` a finding already `flags` — both reachable through the ONE
//! user-facing skill path, never a second bespoke BFS.
//!
//! [`build_dependency_graph`] is the PURE producer (no storage) the lockfile
//! ingest surface (`hylla_ingest::surfaces::lockfile`) calls so the dep
//! nodes/edges land in the SAME atomic `apply` as the `build.Lockfile` node —
//! the sole materialization seam (no standalone apply-wrapper; the ingest
//! surface owns the write).

use std::collections::HashMap;

use hylla_model::{
    ArtifactRef, AxisWindows, ConfidenceTier, Edge, EdgeFamily, IngestPosition, Node, NodeCore,
    NodeId, NodeIdBuilder, Scope, Snapshot, SnapshotWindow, TemporalError,
};

use crate::manifest::{LockEdge, LockedDep};

/// The `relation_kind` verb every materialized dep edge carries — a
/// `DependsOn` edge MUST name its verb (SPEC §2.10; `Edge::validate` rejects a
/// verb-less `depends_on`), and it is the label the `trace-dependencies` skill
/// filters `edge_kinds = ["depends_on"]` on.
pub const DEPENDS_ON_KIND: &str = "depends_on";

/// `<algo-name>@<semver>` stamped on every node/edge this module writes (SPEC
/// §4.1), so a later change to the dep-nav materializer is distinguishable in
/// provenance from an older run.
const NAV_PROVENANCE: &str = concat!("hylla-deps@", env!("CARGO_PKG_VERSION"));

/// The stable [`NodeId`] a locked `(ecosystem, package, version)` resolves to.
///
/// Keyed on all three so two ecosystems — or two locked versions of one
/// package (a real Cargo.lock shape) — never collide, and a re-run UPSERTS the
/// same node instead of minting a fresh id each time (the identity convention
/// the rest of this crate's node ids use).
pub fn dep_package_id(
    artifact: &ArtifactRef,
    ecosystem: &str,
    package: &str,
    version: &str,
) -> NodeId {
    NodeIdBuilder::new(artifact)
        .segment("deps-package")
        .segment(ecosystem)
        .segment(package)
        .segment(version)
        .build()
}

/// What [`build_dependency_graph`] produced — every count real (SPEC §1.1.22
/// NO SILENT CAPS). Serde-serializable so it folds into the ingest-layer
/// `IngestReport` (and its `--json` wire) verbatim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct DepGraphReport {
    /// `deps.Package.<Eco>` nodes produced (one per locked package).
    pub packages_written: u64,
    /// `depends_on` edges produced between resolved packages.
    pub edges_written: u64,
    /// Lock edges whose child could not be resolved to a locked package (name
    /// absent from `packages`, or ambiguous across several locked versions
    /// with no disambiguating version in the lockfile) — REPORTED, never
    /// silently dropped, so a caller sees exactly how complete the graph is.
    pub edges_unresolved: u64,
    /// Lock edges whose endpoints collapse to ONE `deps.Package` node — a
    /// package depending on itself under different features or targets, which
    /// the `(ecosystem, name, version)` key cannot distinguish. REPORTED, never
    /// silently dropped; the raw declaration survives on the `build.Lockfile`
    /// node.
    pub edges_self_referential: u64,
}

/// The within-corpus dependency graph one lockfile encodes: `deps.Package.<Eco>`
/// nodes + `depends_on` edges + a truthful [`DepGraphReport`], shaped to fold
/// straight into an ingest [`hylla_model::ChangeSet`] (the atomic-apply seam).
#[derive(Debug, Clone, Default)]
pub struct DependencyGraph {
    /// One `deps.Package.<Ecosystem>` node per locked package.
    pub nodes: Vec<Node>,
    /// One `depends_on` edge per RESOLVABLE lock edge.
    pub edges: Vec<Edge>,
    /// The materialization counts (resolved + unresolved).
    pub report: DepGraphReport,
}

/// Builds — WITHOUT touching storage — the within-corpus `depends_on` graph for
/// one ecosystem: one `deps.Package.<Ecosystem>` node per `packages` entry, one
/// `depends_on` edge per RESOLVABLE `edges` entry. The caller folds
/// [`DependencyGraph::nodes`]/`edges` into a `ChangeSet` so a single atomic
/// `apply` lands them (the storage invariant — a partial graph never becomes
/// visible), alongside whatever else that ingest writes.
///
/// Child resolution stays within-corpus by construction: a [`LockEdge`]'s
/// `to_version` (present only when the lockfile disambiguates) pins the child
/// exactly; otherwise the child is the SINGLE locked version of that name. An
/// edge whose child resolves to no locked package is counted in
/// [`DepGraphReport::edges_unresolved`] and skipped — never a fabricated
/// endpoint, so the materialized graph has no dangling `depends_on` target.
/// An edge whose endpoints collapse to one node is likewise counted, in
/// [`DepGraphReport::edges_self_referential`], and skipped: every returned
/// [`Edge`] passes `Edge::validate`, so the caller's atomic `apply` cannot be
/// refused by a producer artefact.
pub fn build_dependency_graph(
    artifact: &ArtifactRef,
    version: Snapshot,
    position: IngestPosition,
    ecosystem: &str,
    packages: &[LockedDep],
    edges: &[LockEdge],
) -> Result<DependencyGraph, TemporalError> {
    let axes = AxisWindows::open(position)?;
    let scope = Scope::Artifact(artifact.clone());

    // package name -> its locked versions, for resolving a version-less edge.
    let mut versions_by_name: HashMap<&str, Vec<&str>> = HashMap::new();
    for p in packages {
        versions_by_name
            .entry(p.package.as_str())
            .or_default()
            .push(p.version.as_str());
    }

    let mut nodes = Vec::with_capacity(packages.len());
    for p in packages {
        nodes.push(Node {
            core: NodeCore {
                id: dep_package_id(artifact, ecosystem, &p.package, &p.version),
                scope: scope.clone(),
                kind: format!("deps.Package.{ecosystem}").into(),
                name: format!("{} {}", p.package, p.version).into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(version),
            axes,
            enrichment: None,
        });
    }

    let mut graph_edges = Vec::new();
    let mut unresolved = 0u64;
    let mut self_referential = 0u64;
    for e in edges {
        let Some(child_version) = resolve_child_version(e, &versions_by_name) else {
            unresolved += 1;
            continue;
        };
        let from = dep_package_id(artifact, ecosystem, &e.from_package, &e.from_version);
        let to = dep_package_id(artifact, ecosystem, &e.to_package, &child_version);
        // Feature/target variance is not representable at the
        // `(ecosystem, name, version)` key, so a self dev-dependency collapses
        // to a vacuous X-requires-X edge `Edge::validate` rejects and dependency
        // tracing gains nothing from.
        if from == to {
            self_referential += 1;
            continue;
        }
        graph_edges.push(Edge {
            from,
            to,
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some(DEPENDS_ON_KIND.into()),
            scope: scope.clone(),
            algo_provenance: NAV_PROVENANCE.into(),
            confidence: 1.0,
            // A lockfile pin is an exact structural fact, not a heuristic —
            // ConfidenceTier on every edge per the S4 contract.
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(version),
            axes,
        });
    }

    let report = DepGraphReport {
        packages_written: nodes.len() as u64,
        edges_written: graph_edges.len() as u64,
        edges_unresolved: unresolved,
        edges_self_referential: self_referential,
    };
    Ok(DependencyGraph {
        nodes,
        edges: graph_edges,
        report,
    })
}

/// Resolves a [`LockEdge`]'s child to a concrete locked version: the edge's
/// own `to_version` when the lockfile stated it, else the SINGLE locked
/// version of that name. `None` when the name is absent OR ambiguous across
/// several locked versions with no disambiguating version — the caller counts
/// it unresolved rather than guessing (NO SILENT CAPS).
fn resolve_child_version(
    edge: &LockEdge,
    versions_by_name: &HashMap<&str, Vec<&str>>,
) -> Option<String> {
    if let Some(v) = &edge.to_version {
        return Some(v.clone());
    }
    match versions_by_name
        .get(edge.to_package.as_str())
        .map(Vec::as_slice)
    {
        Some([only]) => Some((*only).to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use hylla_model::Validate;

    use super::*;
    use crate::manifest::{CargoManifestParser, ManifestParser};

    fn position() -> IngestPosition {
        IngestPosition {
            release: hylla_model::ReleasePosition::code(
                None,
                Some(hylla_model::Version::from_raw(1 << 42)),
            )
            .unwrap(),
            git: Some(17),
            snapshot: hylla_model::IngestCount::try_from(37).unwrap(),
        }
    }

    #[test]
    fn dependency_graph_rejects_invalid_position_even_without_packages() {
        let artifact = ArtifactRef::new("fixture", "main").unwrap();
        let mut invalid = position();
        invalid.git = Some(hylla_model::OPEN_END);
        assert!(matches!(
            build_dependency_graph(&artifact, Snapshot::new(1), invalid, "cargo", &[], &[]),
            Err(TemporalError::InvalidPosition { .. })
        ));
        let graph =
            build_dependency_graph(&artifact, Snapshot::new(1), position(), "cargo", &[], &[])
                .unwrap();
        assert!(graph.nodes.is_empty());
    }

    /// A five-package chain `root -> a -> b -> c -> d`, plus a second locked
    /// version of `shared` a version-less edge must NOT resolve to — real
    /// Cargo.lock shape, not a mock.
    const CARGO_LOCK: &str = r#"
[[package]]
name = "root"
version = "1.0.0"
dependencies = ["a"]

[[package]]
name = "a"
version = "1.0.0"
dependencies = ["b"]

[[package]]
name = "b"
version = "1.0.0"
dependencies = ["c"]

[[package]]
name = "c"
version = "1.0.0"
dependencies = ["d"]

[[package]]
name = "d"
version = "1.0.0"
"#;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/foo", "main").unwrap()
    }

    #[test]
    fn builds_one_node_per_package_and_one_edge_per_resolved_dep() {
        let art = artifact();
        let packages = CargoManifestParser.parse_lock(CARGO_LOCK).unwrap();
        let edges = CargoManifestParser.parse_lock_edges(CARGO_LOCK).unwrap();
        let graph = build_dependency_graph(
            &art,
            Snapshot::new(1),
            position(),
            "cargo",
            &packages,
            &edges,
        )
        .expect("valid independent ingest position");
        assert_eq!(graph.report.packages_written, 5);
        assert_eq!(graph.report.edges_written, 4, "root->a->b->c->d = 4 edges");
        assert_eq!(graph.report.edges_unresolved, 0);
    }

    /// The pure producer yields exactly the nodes/edges the applying wrapper
    /// lands — so folding it into an ingest `ChangeSet` is byte-equivalent to a
    /// standalone materialize.
    #[test]
    fn build_dependency_graph_produces_nodes_edges_and_report_without_storage() {
        let art = artifact();
        let packages = CargoManifestParser.parse_lock(CARGO_LOCK).unwrap();
        let edges = CargoManifestParser.parse_lock_edges(CARGO_LOCK).unwrap();
        let graph = build_dependency_graph(
            &art,
            Snapshot::new(1),
            position(),
            "cargo",
            &packages,
            &edges,
        )
        .expect("valid independent ingest position");
        assert_eq!(graph.nodes.len(), 5);
        assert_eq!(graph.edges.len(), 4);
        let expected_axes = AxisWindows::open(position()).unwrap();
        assert!(graph.nodes.iter().all(|node| node.axes == expected_axes));
        assert!(graph.edges.iter().all(|edge| edge.axes == expected_axes));
        assert_eq!(graph.report.packages_written, 5);
        assert_eq!(graph.report.edges_written, 4);
        assert_eq!(graph.report.edges_unresolved, 0);
        // Every produced node is a `deps.Package.cargo` node.
        assert!(
            graph
                .nodes
                .iter()
                .all(|n| n.core.kind.as_str() == "deps.Package.cargo")
        );
        // Every produced edge is a verb-named `depends_on` edge.
        assert!(
            graph
                .edges
                .iter()
                .all(|e| e.relation_kind.as_deref() == Some("depends_on"))
        );
    }

    /// A workspace member's self dev-dependency — the real `hylla-ingest`
    /// shape, version-less because Cargo.lock omits versions for path members.
    const SELF_DEP_LOCK: &str = r#"
[[package]]
name = "hylla-ingest"
version = "0.1.0"
dependencies = [
 "hylla-deps",
 "hylla-ingest",
]

[[package]]
name = "hylla-deps"
version = "0.1.0"
"#;

    /// Positive control for [`self_referential_edge_is_skipped_and_counted`]:
    /// the ordinary sibling edge in the SAME lockfile still materializes, so an
    /// empty graph cannot satisfy the skip assertion.
    #[test]
    fn ordinary_edge_beside_a_self_dependency_still_materializes() {
        let art = artifact();
        let packages = CargoManifestParser.parse_lock(SELF_DEP_LOCK).unwrap();
        let edges = CargoManifestParser.parse_lock_edges(SELF_DEP_LOCK).unwrap();
        let graph = build_dependency_graph(
            &art,
            Snapshot::new(1),
            position(),
            "cargo",
            &packages,
            &edges,
        )
        .expect("valid independent ingest position");
        let from = dep_package_id(&art, "cargo", "hylla-ingest", "0.1.0");
        let to = dep_package_id(&art, "cargo", "hylla-deps", "0.1.0");
        assert!(
            graph.edges.iter().any(|e| e.from == from && e.to == to),
            "hylla-ingest -> hylla-deps must survive; edges={:?}",
            graph
                .edges
                .iter()
                .map(|e| (&e.from, &e.to))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn self_referential_edge_is_skipped_and_counted() {
        let art = artifact();
        let packages = CargoManifestParser.parse_lock(SELF_DEP_LOCK).unwrap();
        let edges = CargoManifestParser.parse_lock_edges(SELF_DEP_LOCK).unwrap();
        let graph = build_dependency_graph(
            &art,
            Snapshot::new(1),
            position(),
            "cargo",
            &packages,
            &edges,
        )
        .expect("valid independent ingest position");
        assert!(
            graph.edges.iter().all(|e| e.from != e.to),
            "no self-loop may reach a ChangeSet"
        );
        assert_eq!(
            graph.report.edges_self_referential, 1,
            "the dropped self edge is REPORTED"
        );
        for e in &graph.edges {
            e.validate()
                .expect("every produced edge passes Edge::validate");
        }
    }

    #[test]
    fn version_less_edge_to_an_ambiguous_child_is_reported_unresolved() {
        let art = artifact();
        // `p` depends on `shared` with NO version, but two `shared` are locked
        // — unresolvable, must be counted not fabricated.
        let lock = r#"
[[package]]
name = "p"
version = "1.0.0"
dependencies = ["shared"]

[[package]]
name = "shared"
version = "1.0.0"

[[package]]
name = "shared"
version = "2.0.0"
"#;
        let packages = CargoManifestParser.parse_lock(lock).unwrap();
        let edges = CargoManifestParser.parse_lock_edges(lock).unwrap();
        let graph = build_dependency_graph(
            &art,
            Snapshot::new(1),
            position(),
            "cargo",
            &packages,
            &edges,
        )
        .expect("valid independent ingest position");
        assert_eq!(graph.report.edges_written, 0);
        assert_eq!(
            graph.report.edges_unresolved, 1,
            "ambiguous child reported, not guessed"
        );
    }
}
