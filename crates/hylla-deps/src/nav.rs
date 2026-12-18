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
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeId, NodeIdBuilder, Scope,
    Snapshot, SnapshotWindow,
};

use crate::manifest::{LockEdge, LockedDep};
use crate::source::registry_identity;

/// The `relation_kind` verb every materialized dep edge carries — a
/// `DependsOn` edge MUST name its verb (`Edge::validate` rejects a
/// verb-less `depends_on`), and it is the label the `trace-dependencies` skill
/// filters `edge_kinds = ["depends_on"]` on.
pub const DEPENDS_ON_KIND: &str = "depends_on";

/// `<algo-name>@<semver>` stamped on every node/edge this module writes, so a
/// later change to the dep-nav materializer is distinguishable in
/// provenance from an older run.
const NAV_PROVENANCE: &str = concat!("hylla-deps@", env!("CARGO_PKG_VERSION"));

pub use hylla_model::DEP_PACKAGE_SEGMENT;

/// The kind every locked package carries, as `deps.Package.<ecosystem>`.
pub const DEP_PACKAGE_KIND: &str = "deps.Package";

/// The stable [`NodeId`] of one locked package, inside the project's artifact.
///
/// A registry pin's id ends in its registry identity
/// ([`registry_identity`]): `<artifact>@<branch>/deps-package/crates.io/serde@1.0.228`,
/// the same tail in every project that locks that pin. A git, path or other
/// source keeps `deps-package/<ecosystem>/<package>/<version>`. Both hold the
/// version, so two locked versions of one package never collide, and a re-run
/// upserts the same node instead of minting a fresh id.
pub fn dep_package_id(artifact: &ArtifactRef, ecosystem: &str, dep: &LockedDep) -> NodeId {
    let id = NodeIdBuilder::new(artifact).segment(DEP_PACKAGE_SEGMENT);
    match registry_identity(ecosystem, dep) {
        Some(identity) => id.segment(identity),
        None => id
            .segment(ecosystem)
            .segment(dep.package.as_str())
            .segment(dep.version.as_str()),
    }
    .build()
}

/// What [`build_dependency_graph`] produced — every count real (no silent
/// caps). Serde-serializable so it folds into the ingest-layer
/// `IngestReport` (and its `--json` wire) verbatim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct DepGraphReport {
    /// `deps.Package.<Eco>` nodes produced (one per locked package).
    pub packages_written: u64,
    /// `depends_on` edges produced between resolved packages.
    pub edges_written: u64,
    /// Lock edges with an end that is no locked package — REPORTED, never
    /// silently dropped, so a caller sees exactly how complete the graph is.
    /// The ingest adds the required dependencies the reader itself left
    /// unresolved.
    pub edges_unresolved: u64,
    /// Lock edges whose endpoints collapse to ONE `deps.Package` node — a
    /// package depending on itself under different features or targets, which
    /// a package id cannot distinguish. REPORTED, never silently dropped; the
    /// raw declaration survives on the `build.Lockfile` node.
    pub edges_self_referential: u64,
    /// Optional dependencies the lock names but does not pin: no edge and
    /// no fault, counted apart from [`Self::edges_unresolved`]. The ingest
    /// adds the reader's count; a report written before it existed reads 0.
    #[serde(default)]
    pub optional_not_locked: u64,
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
/// An edge goes to the exact `(to_package, to_version)` its reader named. An
/// edge with an end that is not among `packages` is counted in
/// [`DepGraphReport::edges_unresolved`] and skipped — never a fabricated
/// endpoint, so the materialized graph has no dangling `depends_on` target.
/// An edge whose endpoints collapse to one node is likewise counted, in
/// [`DepGraphReport::edges_self_referential`], and skipped: every returned
/// [`Edge`] passes `Edge::validate`, so the caller's atomic `apply` cannot be
/// refused by a producer artefact.
pub fn build_dependency_graph(
    artifact: &ArtifactRef,
    version: Snapshot,
    ecosystem: &str,
    packages: &[LockedDep],
    edges: &[LockEdge],
) -> DependencyGraph {
    let scope = Scope::Artifact(artifact.clone());

    // A lock edge names its ends by `(package, version)` alone. A pair pinned
    // from two sources takes the id of the first pin, so its nodes fold to one
    // and every edge to the pair reaches that node.
    let mut ids: HashMap<(&str, &str), NodeId> = HashMap::with_capacity(packages.len());
    for p in packages {
        ids.entry((p.package.as_str(), p.version.as_str()))
            .or_insert_with(|| dep_package_id(artifact, ecosystem, p));
    }

    let mut nodes = Vec::with_capacity(packages.len());
    for p in packages {
        nodes.push(Node {
            core: NodeCore {
                id: ids[&(p.package.as_str(), p.version.as_str())].clone(),
                scope: scope.clone(),
                kind: format!("{DEP_PACKAGE_KIND}.{ecosystem}").into(),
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
            enrichment: None,
            position: None,
        });
    }

    let mut graph_edges = Vec::new();
    let mut unresolved = 0u64;
    let mut self_referential = 0u64;
    for e in edges {
        let id = |package: &str, version: &str| ids.get(&(package, version)).cloned();
        let (Some(from), Some(to)) = (
            id(&e.from_package, &e.from_version),
            id(&e.to_package, &e.to_version),
        ) else {
            unresolved += 1;
            continue;
        };
        // Feature/target variance is not representable in a package id, so a
        // self dev-dependency collapses to a vacuous X-requires-X edge
        // `Edge::validate` rejects and dependency tracing gains nothing from.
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
        });
    }

    let report = DepGraphReport {
        packages_written: nodes.len() as u64,
        edges_written: graph_edges.len() as u64,
        edges_unresolved: unresolved,
        edges_self_referential: self_referential,
        optional_not_locked: 0,
    };
    DependencyGraph {
        nodes,
        edges: graph_edges,
        report,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use hylla_model::Validate;

    use super::*;
    use crate::manifest::{CargoManifestParser, ManifestParser};

    /// A five-package chain `root -> a -> b -> c -> d` — real Cargo.lock
    /// shape, not a mock.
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
        let graph = build_dependency_graph(&art, Snapshot::new(1), "cargo", &packages, &edges);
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
        let graph = build_dependency_graph(&art, Snapshot::new(1), "cargo", &packages, &edges);
        assert_eq!(graph.nodes.len(), 5);
        assert_eq!(graph.edges.len(), 4);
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
        let graph = build_dependency_graph(&art, Snapshot::new(1), "cargo", &packages, &edges);
        let from = dep_package_id(&art, "cargo", &packages[0]);
        let to = dep_package_id(&art, "cargo", &packages[1]);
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
        let graph = build_dependency_graph(&art, Snapshot::new(1), "cargo", &packages, &edges);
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

    /// An edge to a version the lock does not pin, or from a package it does
    /// not pin, is counted, never written: no `depends_on` edge points at a
    /// node nothing made. The edge to the pinned version still lands.
    #[test]
    fn an_edge_with_an_end_that_is_not_locked_is_reported_unresolved() {
        let art = artifact();
        let lock = r#"
[[package]]
name = "p"
version = "1.0.0"

[[package]]
name = "shared"
version = "1.0.0"
"#;
        let packages = CargoManifestParser.parse_lock(lock).unwrap();
        let edge = |from: &str, from_version: &str, to: &str, to_version: &str| LockEdge {
            from_package: from.into(),
            from_version: from_version.into(),
            to_package: to.into(),
            to_version: to_version.into(),
        };
        let edges = [
            edge("p", "1.0.0", "shared", "1.0.0"),
            edge("p", "1.0.0", "shared", "github.com/u/shared/abc"),
            edge("p", "9.9.9", "shared", "1.0.0"),
        ];
        let graph = build_dependency_graph(&art, Snapshot::new(1), "cargo", &packages, &edges);
        assert_eq!(graph.report.edges_written, 1);
        assert_eq!(
            graph.edges[0].to,
            dep_package_id(&art, "cargo", &packages[1])
        );
        assert_eq!(
            graph.report.edges_unresolved, 2,
            "edges to or from no locked package are reported, not written"
        );
    }

    /// A locked package's id inside the project: a registry pin ends in its
    /// registry identity, any other source keeps the ecosystem form.
    #[test]
    fn a_package_id_ends_in_its_registry_identity_inside_the_project() {
        use crate::source::{LockSource, RegistryId};

        let art = artifact();
        let named = |name: &str| LockSource::Registry(RegistryId::Named(name.to_owned()));
        let pin = |package: &str, version: &str, source: LockSource| LockedDep {
            package: package.to_owned(),
            version: version.to_owned(),
            source,
            checksums: Vec::new(),
        };
        let cases = [
            (
                "cargo, crates.io",
                "cargo",
                pin("serde", "1.0.228", named("crates.io")),
                "deps-package/crates.io/serde@1.0.228",
            ),
            (
                "cargo, no registry named",
                "cargo",
                pin("serde", "1.0.228", LockSource::ASSUMED),
                "deps-package/crates.io/serde@1.0.228",
            ),
            (
                "cargo, a private registry",
                "cargo",
                pin("inhouse", "0.3.0", named("cargo.corp.example")),
                "deps-package/cargo.corp.example/inhouse@0.3.0",
            ),
            (
                "npm, scoped",
                "npm",
                pin("@types/node", "20.1.0", named("npmjs.org")),
                "deps-package/npmjs.org/@types/node@20.1.0",
            ),
            (
                "npm, no registry named",
                "npm",
                pin("left-pad", "1.3.0", LockSource::ASSUMED),
                "deps-package/npmjs.org/left-pad@1.3.0",
            ),
            (
                "pypi, in PEP 503 form",
                "pypi",
                pin("Foo_Bar", "2.0", named("pypi.org")),
                "deps-package/pypi.org/foo-bar@2.0",
            ),
            (
                "pypi, no registry named",
                "pypi",
                pin("Foo_Bar", "2.0", LockSource::ASSUMED),
                "deps-package/pypi.org/foo-bar@2.0",
            ),
            (
                "go module",
                "go",
                pin("github.com/google/go-cmp", "v0.6.0", LockSource::ASSUMED),
                "deps-package/go/github.com/google/go-cmp@v0.6.0",
            ),
            (
                "git keeps the ecosystem form",
                "cargo",
                pin(
                    "forked",
                    "0.1.0",
                    LockSource::Git {
                        url: "https://github.com/u/forked".to_owned(),
                        commit: "abc".to_owned(),
                    },
                ),
                "deps-package/cargo/forked/0.1.0",
            ),
            (
                "path keeps the ecosystem form",
                "cargo",
                pin("app", "0.1.0", LockSource::Path(None)),
                "deps-package/cargo/app/0.1.0",
            ),
            (
                "other keeps the ecosystem form",
                "npm",
                pin(
                    "t",
                    "1.0.0",
                    LockSource::Other("https://x/t.tgz".to_owned()),
                ),
                "deps-package/npm/t/1.0.0",
            ),
        ];
        let mut got = Vec::new();
        let mut want = Vec::new();
        for (label, ecosystem, dep, tail) in cases {
            got.push((label, dep_package_id(&art, ecosystem, &dep).to_string()));
            want.push((label, format!("github.com/me/foo@main/{tail}")));
        }
        assert_eq!(got, want);
    }

    /// Both ends of an edge carry the id of the pin they name: two versions
    /// of one registry package are two nodes, and a path package keeps the
    /// ecosystem form.
    #[test]
    fn edge_ends_carry_the_registry_identity_of_each_pin() {
        let lock = r#"
[[package]]
name = "app"
version = "0.1.0"
dependencies = ["itoa 0.4.8", "itoa 1.0.0", "local"]

[[package]]
name = "itoa"
version = "0.4.8"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "itoa"
version = "1.0.0"
source = "sparse+https://index.crates.io/"

[[package]]
name = "local"
version = "0.2.0"
"#;
        let art = artifact();
        let packages = CargoManifestParser.parse_lock(lock).unwrap();
        let edges = CargoManifestParser.parse_lock_edges(lock).unwrap();
        let graph = build_dependency_graph(&art, Snapshot::new(1), "cargo", &packages, &edges);
        let under = |tail: &str| format!("github.com/me/foo@main/deps-package/{tail}");
        let got: Vec<(String, String)> = graph
            .edges
            .iter()
            .map(|e| (e.from.to_string(), e.to.to_string()))
            .collect();
        let app = under("cargo/app/0.1.0");
        assert_eq!(
            got,
            vec![
                (app.clone(), under("crates.io/itoa@0.4.8")),
                (app.clone(), under("crates.io/itoa@1.0.0")),
                (app, under("cargo/local/0.2.0")),
            ]
        );
        assert_eq!(graph.report.edges_unresolved, 0);
    }
}
