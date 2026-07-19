//! Lockfile surface: `Cargo.lock` / `package-lock.json` / `pnpm-lock.yaml`.
//!
//! The main structural ingest walk ([`crate::walker`]/[`crate::skiplist`])
//! deliberately SKIPS lockfiles — they are derived, not source, and would
//! flood decl-level ingest with generated noise. This surface walker is the
//! one place Hylla DOES read them: a lockfile is a build-surface artifact
//! the dependency-drift/vuln-JOIN subsystem (Wave 5 `hylla-deps`) needs a
//! graph node for, even though it carries no declarations of its own. See
//! [`super::gh_actions::SurfaceWalker`] for why this is a separate flat
//! walker rather than routing through [`crate::builder::code::CodeBuilder`].

use camino::{Utf8Path, Utf8PathBuf};
use hylla_deps::{
    CargoManifestParser, DepGraphReport, ManifestError, ManifestParser, NpmManifestParser,
    build_dependency_graph,
};
use hylla_model::{
    ArtifactRef, LocatorError, Node, NodeCore, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use ignore::WalkBuilder;
use thiserror::Error;

use crate::builder::BuildOutput;
use crate::surfaces::gh_actions::SurfaceWalker;
use crate::surfaces::locator::whole_file_locator;

/// Recognized lockfile names and the ecosystem each belongs to — literal
/// exact-match only, matching [`crate::skiplist`]'s own literal-only
/// convention. Any lockfile ecosystem NOT listed here (e.g. `go.sum`,
/// `poetry.lock`) is deliberately out of scope for this unit; adding one is
/// a one-line addition, not a new code path.
const LOCKFILES: &[(&str, &str)] = &[
    ("Cargo.lock", "Cargo"),
    ("package-lock.json", "Npm"),
    ("pnpm-lock.yaml", "Pnpm"),
];

/// The ecosystem tag for `name`, or `None` if it is not a recognized
/// lockfile.
fn ecosystem_for(name: &str) -> Option<&'static str> {
    LOCKFILES
        .iter()
        .find(|(lockfile_name, _)| *lockfile_name == name)
        .map(|(_, ecosystem)| *ecosystem)
}

/// The `hylla-deps` [`ManifestParser`] that reads a lockfile ecosystem's
/// WITHIN-CORPUS dependency graph, or `None` when this crate has no edge
/// parser for it yet.
///
/// `Pnpm` (`pnpm-lock.yaml`) is YAML with no parser here — its `build.Lockfile`
/// node is still minted, but no `deps.Package`/`depends_on` graph is
/// materialized (an honest "no within-corpus graph extracted", never a
/// fabricated one). `Npm`'s parser has no intra-lock edge walker
/// (`parse_lock_edges` defaults empty), so it yields package nodes with zero
/// edges — truthful, not silently capped.
fn dependency_parser(ecosystem: &str) -> Option<Box<dyn ManifestParser>> {
    match ecosystem {
        "Cargo" => Some(Box::new(CargoManifestParser)),
        "Npm" => Some(Box::new(NpmManifestParser)),
        _ => None,
    }
}

/// Errors building lockfile surface nodes.
#[derive(Debug, Error)]
pub enum LockfileError {
    /// The `ignore` crate failed reading a directory entry.
    #[error("walk error: {0}")]
    Walk(#[from] ignore::Error),
    /// A yielded path was not valid UTF-8.
    #[error("non-UTF-8 path: {0}")]
    NonUtf8(std::path::PathBuf),
    /// A lockfile could not be read off disk.
    #[error("read {path}: {source}")]
    Read {
        path: Utf8PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// A lockfile's whole-file locator was internally inconsistent.
    #[error("locator for {path}: {source}")]
    Locator {
        path: Utf8PathBuf,
        #[source]
        source: LocatorError,
    },
    /// A recognized lockfile's dependency surface was malformed (not
    /// well-formed TOML/JSON) — surfaced typed rather than silently yielding a
    /// zero-edge graph for a corrupt file (SPEC §1.1.22 NO SILENT CAPS).
    #[error("parse dependency graph for {path}: {source}")]
    Manifest {
        path: Utf8PathBuf,
        #[source]
        source: ManifestError,
    },
}

/// One lockfile's within-corpus dependency-graph materialization result — the
/// per-file counts the ingest run report surfaces (unresolved children
/// REPORTED, never silently dropped; SPEC §1.1.22).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LockfileDependencyReport {
    /// The lockfile this graph was read from.
    pub path: Utf8PathBuf,
    /// The `hylla-deps` ecosystem tag (`"cargo"`, `"npm"`) the graph was
    /// materialized under.
    pub ecosystem: String,
    /// Nodes/edges produced + unresolved-child count.
    pub graph: DepGraphReport,
}

/// [`LockfileWalker::walk_surface`] output: the flat `build.Lockfile` nodes
/// PLUS the within-corpus `deps.Package`/`depends_on` graph each lockfile
/// encodes, folded into ONE [`BuildOutput`] so a single atomic `Storage::apply`
/// lands them together (forward-only, no partial visibility), and a
/// per-lockfile report so the ingest surfaces exactly how complete each graph
/// is.
#[derive(Debug, Default)]
pub struct LockfileSurface {
    /// The `build.Lockfile.<Eco>` nodes AND materialized `deps.Package.<Eco>`
    /// nodes + `depends_on` edges, ready for one atomic apply.
    pub output: BuildOutput,
    /// One entry per lockfile whose dependency graph was materialized.
    pub dependency_reports: Vec<LockfileDependencyReport>,
}

/// A discovered lockfile on disk: its path, ecosystem tag, and raw bytes (read
/// once, shared by the whole-file node's locator and the dependency-graph
/// parse).
struct DiscoveredLockfile {
    path: Utf8PathBuf,
    ecosystem: &'static str,
    src: Vec<u8>,
}

/// Discovers `Cargo.lock`/`package-lock.json`/`pnpm-lock.yaml` files
/// anywhere under a repo root and mints one `build.Lockfile.<Ecosystem>`
/// node per file.
#[derive(Debug, Default)]
pub struct LockfileWalker;

impl LockfileWalker {
    /// Walks `root` for every recognized lockfile and reads its bytes once.
    ///
    /// Disables every `ignore` layer: this walker's entire reason to exist is
    /// reading files the main structural walk deliberately skips as noise (see
    /// module doc) — a lockfile is exactly the kind of artifact Cargo's own
    /// guidance tells library authors to `.gitignore` (and CI-generated
    /// npm/pnpm lockfiles are commonly gitignored too). Honoring `.gitignore`/
    /// `.ignore`/global-excludes here would silently produce zero nodes for
    /// such a repo with no error and no reported truncation, violating the
    /// no-silent-caps rule and defeating the cross-surface vuln-JOIN this
    /// walker feeds.
    fn discover(&self, root: &Utf8Path) -> Result<Vec<DiscoveredLockfile>, LockfileError> {
        let mut builder = WalkBuilder::new(root.as_std_path());
        builder.sort_by_file_name(|a, b| a.cmp(b));
        builder.require_git(false);
        builder.git_ignore(false);
        builder.git_global(false);
        builder.git_exclude(false);
        builder.ignore(false);
        builder.parents(false);

        let mut found = Vec::new();
        for entry in builder.build() {
            let entry = entry?;
            if !entry.file_type().is_some_and(|t| t.is_file()) {
                continue;
            }
            let path =
                Utf8PathBuf::from_path_buf(entry.into_path()).map_err(LockfileError::NonUtf8)?;
            let Some(name) = path.file_name() else {
                continue;
            };
            let Some(ecosystem) = ecosystem_for(name) else {
                continue;
            };
            let src = std::fs::read(path.as_std_path()).map_err(|source| LockfileError::Read {
                path: path.clone(),
                source,
            })?;
            found.push(DiscoveredLockfile {
                path,
                ecosystem,
                src,
            });
        }
        Ok(found)
    }

    /// Mints the flat `build.Lockfile.<Ecosystem>` whole-file node for one
    /// discovered lockfile.
    fn lockfile_node(
        &self,
        artifact: &ArtifactRef,
        version: Snapshot,
        lockfile: &DiscoveredLockfile,
    ) -> Result<Node, LockfileError> {
        let locator = whole_file_locator(&lockfile.path, &lockfile.src).map_err(|source| {
            LockfileError::Locator {
                path: lockfile.path.clone(),
                source,
            }
        })?;
        let name = lockfile.path.file_name().unwrap_or_default();
        let id = NodeIdBuilder::new(artifact)
            .segment(lockfile.path.as_str())
            .build();
        Ok(Node {
            core: NodeCore {
                id,
                scope: Scope::Artifact(artifact.clone()),
                kind: format!("build.Lockfile.{}", lockfile.ecosystem).into(),
                name: name.into(),
                locator: Some(locator),
                content: None,
                veracity: None,
            },
            version: SnapshotWindow::open(version),
            enrichment: None,
        })
    }

    /// The dependency-graph ingest entrypoint: mints the flat `build.Lockfile`
    /// nodes AND materializes the within-corpus `deps.Package`/`depends_on`
    /// graph each lockfile encodes, folding both into ONE [`BuildOutput`] so a
    /// single atomic `Storage::apply` lands them together, plus a per-lockfile
    /// report (unresolved children REPORTED, never silently dropped).
    ///
    /// This is where `hylla-deps`' [`build_dependency_graph`] reaches real
    /// ingest: the materialized `depends_on` edges are what the
    /// `trace-dependencies` skill and the `deps/ci-workflow-exposure` check
    /// then read back.
    ///
    /// # Errors
    /// - [`LockfileError::Read`]/[`LockfileError::Locator`]/[`LockfileError::Walk`]
    ///   as [`SurfaceWalker::walk`].
    /// - [`LockfileError::Manifest`] if a recognized lockfile's dependency
    ///   surface is malformed.
    pub fn walk_surface(
        &self,
        root: &Utf8Path,
        artifact: &ArtifactRef,
        version: Snapshot,
    ) -> Result<LockfileSurface, LockfileError> {
        let mut surface = LockfileSurface::default();
        for lockfile in self.discover(root)? {
            surface
                .output
                .nodes
                .push(self.lockfile_node(artifact, version, &lockfile)?);

            let Some(parser) = dependency_parser(lockfile.ecosystem) else {
                continue;
            };
            // Lockfiles are text; a non-UTF-8 body is corruption — parse fails
            // loud below rather than silently materializing a partial graph.
            let content = String::from_utf8_lossy(&lockfile.src);
            let packages =
                parser
                    .parse_lock(&content)
                    .map_err(|source| LockfileError::Manifest {
                        path: lockfile.path.clone(),
                        source,
                    })?;
            let edges =
                parser
                    .parse_lock_edges(&content)
                    .map_err(|source| LockfileError::Manifest {
                        path: lockfile.path.clone(),
                        source,
                    })?;
            let graph =
                build_dependency_graph(artifact, version, parser.ecosystem(), &packages, &edges);
            surface.output.nodes.extend(graph.nodes);
            surface.output.edges.extend(graph.edges);
            surface.dependency_reports.push(LockfileDependencyReport {
                path: lockfile.path,
                ecosystem: parser.ecosystem().to_string(),
                graph: graph.report,
            });
        }
        Ok(surface)
    }
}

impl SurfaceWalker for LockfileWalker {
    type Error = LockfileError;

    /// Mints one flat `build.Lockfile.<Ecosystem>` node per discovered
    /// lockfile — the shared surface contract. The within-corpus dependency
    /// graph is materialized by [`LockfileWalker::walk_surface`] instead (the
    /// dep-ingest entrypoint), keeping this method the pure flat-surface-node
    /// producer.
    fn walk(
        &self,
        root: &Utf8Path,
        artifact: &ArtifactRef,
        version: Snapshot,
    ) -> Result<BuildOutput, LockfileError> {
        let mut out = BuildOutput::default();
        for lockfile in self.discover(root)? {
            out.nodes
                .push(self.lockfile_node(artifact, version, &lockfile)?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use futures::StreamExt;
    use hylla_model::{ChangeSet, EdgeQuery, NodeQuery};
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;
    use tempfile::TempDir;

    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/foo", "main").unwrap()
    }

    #[test]
    fn ecosystem_for_recognizes_the_three_lockfiles_and_rejects_manifests() {
        assert_eq!(ecosystem_for("Cargo.lock"), Some("Cargo"));
        assert_eq!(ecosystem_for("package-lock.json"), Some("Npm"));
        assert_eq!(ecosystem_for("pnpm-lock.yaml"), Some("Pnpm"));
        assert_eq!(ecosystem_for("Cargo.toml"), None);
        assert_eq!(ecosystem_for("go.sum"), None);
    }

    #[test]
    fn discovers_lockfiles_and_tags_ecosystem_in_kind() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("Cargo.lock"), "# lockfile\n").unwrap();
        std::fs::write(dir.path().join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        std::fs::create_dir_all(dir.path().join("frontend")).unwrap();
        std::fs::write(
            dir.path().join("frontend/package-lock.json"),
            "{\"lockfileVersion\": 3}",
        )
        .unwrap();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();

        let out = LockfileWalker
            .walk(&root, &artifact(), Snapshot::new(1))
            .expect("walk repo tree");

        assert_eq!(out.nodes.len(), 2);
        let kinds: Vec<&str> = out.nodes.iter().map(|n| n.core.kind.as_str()).collect();
        assert!(kinds.contains(&"build.Lockfile.Cargo"));
        assert!(kinds.contains(&"build.Lockfile.Npm"));
        for node in &out.nodes {
            let locator = node.core.locator.as_ref().expect("lockfile has a locator");
            locator.validate().expect("whole-file locator is valid");
        }
    }

    /// Regression for a real-world shape: Cargo's own guidance tells library
    /// authors to `.gitignore` `Cargo.lock`. If this walker honored
    /// `.gitignore` (as `ignore::WalkBuilder` does by default), the lockfile
    /// would silently vanish with zero nodes and no error — this walker
    /// exists specifically to read the files the main structural walk
    /// skips, so it must not defer to `.gitignore` either.
    #[test]
    fn discovers_gitignored_lockfiles() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join(".gitignore"), "Cargo.lock\n").unwrap();
        std::fs::write(dir.path().join("Cargo.lock"), "# lockfile\n").unwrap();
        std::fs::create_dir_all(dir.path().join("frontend")).unwrap();
        std::fs::write(
            dir.path().join("frontend/.gitignore"),
            "package-lock.json\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("frontend/package-lock.json"),
            "{\"lockfileVersion\": 3}",
        )
        .unwrap();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();

        let out = LockfileWalker
            .walk(&root, &artifact(), Snapshot::new(1))
            .expect("walk repo tree");

        let kinds: Vec<&str> = out.nodes.iter().map(|n| n.core.kind.as_str()).collect();
        assert!(
            kinds.contains(&"build.Lockfile.Cargo"),
            "gitignored Cargo.lock must still be discovered, got {kinds:?}"
        );
        assert!(
            kinds.contains(&"build.Lockfile.Npm"),
            "gitignored package-lock.json must still be discovered, got {kinds:?}"
        );
    }

    /// E2E (S4 integration): ingesting a `Cargo.lock` fixture through
    /// `walk_surface` folds the `build.Lockfile` node AND the within-corpus
    /// `deps.Package`/`depends_on` graph into ONE `BuildOutput`; a single atomic
    /// `apply` lands them, both queryable back off real libsql, with the
    /// materialization counts surfaced in the per-lockfile report.
    #[tokio::test]
    async fn walk_surface_materializes_dependency_graph_into_the_same_ingest() {
        let dir = TempDir::new().unwrap();
        // root -> a -> b, plus a version-less edge to an AMBIGUOUS `shared`
        // (two locked) that must be REPORTED unresolved, never fabricated.
        std::fs::write(
            dir.path().join("Cargo.lock"),
            r#"
[[package]]
name = "root"
version = "1.0.0"
dependencies = ["a", "shared"]

[[package]]
name = "a"
version = "1.0.0"
dependencies = ["b"]

[[package]]
name = "b"
version = "1.0.0"

[[package]]
name = "shared"
version = "1.0.0"

[[package]]
name = "shared"
version = "2.0.0"
"#,
        )
        .unwrap();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        let art = artifact();

        let surface = LockfileWalker
            .walk_surface(&root, &art, Snapshot::new(1))
            .expect("walk_surface");

        // One report for the single Cargo.lock: root->a, a->b resolve (2 edges);
        // the version-less root->shared is ambiguous → 1 unresolved, reported.
        assert_eq!(surface.dependency_reports.len(), 1);
        let report = &surface.dependency_reports[0].graph;
        assert_eq!(report.packages_written, 5);
        assert_eq!(report.edges_written, 2, "root->a, a->b resolve");
        assert_eq!(
            report.edges_unresolved, 1,
            "ambiguous root->shared reported, not fabricated"
        );

        // Fold ships in ONE atomic apply.
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(art.clone()),
                evict_file_paths: Vec::new(),
                nodes: surface.output.nodes,
                edges: surface.output.edges,
            })
            .await
            .expect("apply lockfile surface");

        // deps.Package.cargo nodes + the build.Lockfile node all landed.
        let nodes: Vec<Node> = storage
            .nodes(NodeQuery {
                scope: Some(Scope::Artifact(art.clone())),
                ..Default::default()
            })
            .map(|r| r.expect("node"))
            .collect()
            .await;
        let pkg_count = nodes
            .iter()
            .filter(|n| n.core.kind.as_str() == "deps.Package.cargo")
            .count();
        assert_eq!(pkg_count, 5, "one deps.Package node per locked package");
        assert!(
            nodes
                .iter()
                .any(|n| n.core.kind.as_str() == "build.Lockfile.Cargo"),
            "the flat lockfile node landed in the same ingest"
        );

        // depends_on edges queryable.
        let edges: Vec<_> = storage
            .edges(EdgeQuery {
                scope: Some(Scope::Artifact(art.clone())),
                kinds: vec!["depends_on".into()],
                ..Default::default()
            })
            .map(|r| r.expect("edge"))
            .collect()
            .await;
        assert_eq!(edges.len(), 2, "root->a and a->b depends_on edges landed");
    }
}
