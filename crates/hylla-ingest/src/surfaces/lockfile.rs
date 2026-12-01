//! Lockfile surface: `Cargo.lock`, `package-lock.json`, `npm-shrinkwrap.json`,
//! `pnpm-lock.yaml`, `yarn.lock` (v1 and berry), `bun.lock`, `bun.lockb`,
//! `go.sum`, `poetry.lock`, `uv.lock`, `pdm.lock` and `Pipfile.lock`.
//!
//! A lockfile is dependency data, not source: the main structural walk leaves
//! it to this walker ([`super::classify`]), which mints its `build.Lockfile`
//! node and the `deps.Package`/`depends_on` graph it pins. A lockfile its
//! reader refuses (an unread format version, the binary `bun.lockb`, a
//! malformed or non-UTF-8 file) keeps its node and stops nothing: the refusal
//! is logged at WARN and named on that file's [`LockfileDependencyReport`],
//! and the ingest goes on. A `package-lock.json` beside an
//! `npm-shrinkwrap.json` is not read either, as npm does not read it: that is
//! logged at INFO and marked [`LockfileNotRead::shadowed`]. See
//! [`super::gh_actions::SurfaceWalker`] for why this is a separate flat
//! walker rather than routing through [`crate::builder::code::CodeBuilder`].

use std::collections::{HashMap, HashSet};

use camino::{Utf8Path, Utf8PathBuf};
use hylla_deps::{
    BunManifestParser, CargoManifestParser, DepGraphReport, GoManifestParser, ManifestParser,
    NpmManifestParser, PdmManifestParser, PipenvManifestParser, PnpmManifestParser,
    PoetryManifestParser, UvManifestParser, YarnManifestParser, build_dependency_graph,
};
use hylla_model::{
    ArtifactRef, Edge, LocatorError, Node, NodeCore, NodeId, NodeIdBuilder, Scope, Snapshot,
    SnapshotWindow,
};
use ignore::WalkBuilder;
use smol_str::SmolStr;
use thiserror::Error;

use crate::builder::BuildOutput;
use crate::skiplist::SkipList;
use crate::source::SourceTree;
use crate::surfaces::gh_actions::SurfaceWalker;
use crate::surfaces::locator::whole_file_locator;

/// The lockfile formats Hylla parses and the tag each `build.Lockfile` kind
/// carries. Which formats parse is fixed by the parsers that exist, never by
/// declaration; exact file-name match only.
const LOCKFILES: &[(&str, &str)] = &[
    ("Cargo.lock", "Cargo"),
    ("package-lock.json", "Npm"),
    ("npm-shrinkwrap.json", "Npm"),
    ("pnpm-lock.yaml", "Pnpm"),
    ("yarn.lock", "Yarn"),
    ("bun.lock", "Bun"),
    ("bun.lockb", "Bun"),
    ("go.sum", "Go"),
    ("poetry.lock", "Poetry"),
    ("uv.lock", "Uv"),
    ("pdm.lock", "Pdm"),
    ("Pipfile.lock", "Pipenv"),
];

/// npm's lockfile, and the one it reads instead when both sit in one folder.
const NPM_LOCK: &str = "package-lock.json";
const NPM_SHRINKWRAP: &str = "npm-shrinkwrap.json";

/// The ecosystem tag for `name`, or `None` if it is not a recognized
/// lockfile.
fn ecosystem_for(name: &str) -> Option<&'static str> {
    LOCKFILES
        .iter()
        .find(|(lockfile_name, _)| *lockfile_name == name)
        .map(|(_, ecosystem)| *ecosystem)
}

/// Every node kind this surface mints: one `build.Lockfile.<tag>` per
/// [`LOCKFILES`] tag and one `deps.Package.<ecosystem>` per reader. Sorted, no
/// repeats; what enrichment must declare a class for.
#[must_use]
pub fn minted_kinds() -> Vec<String> {
    let mut kinds: Vec<String> = LOCKFILES
        .iter()
        .flat_map(|(_, tag)| {
            let package =
                dependency_parser(tag).map(|parser| format!("deps.Package.{}", parser.ecosystem()));
            std::iter::once(format!("build.Lockfile.{tag}")).chain(package)
        })
        .collect();
    kinds.sort();
    kinds.dedup();
    kinds
}

/// True when `name` is a lockfile this surface owns.
pub(crate) fn is_lockfile_name(name: &str) -> bool {
    ecosystem_for(name).is_some()
}

/// The `hylla-deps` [`ManifestParser`] that reads a lockfile ecosystem's
/// WITHIN-CORPUS dependency graph, or `None` when this crate has no edge
/// parser for it yet.
///
/// Every lockfile in [`LOCKFILES`] has one. `Pnpm` (`pnpm-lock.yaml`), `Yarn`
/// and `Bun` are read under the `npm` ecosystem, since all three install from
/// the npm registry; `npm-shrinkwrap.json` has `package-lock.json`'s shape, so
/// both are `Npm`. `Uv`, `Pdm` and `Pipenv` are read under `pypi`, as
/// `Poetry` is. `go.sum` and `Pipfile.lock` record no intra-lock edges, so
/// they yield package nodes with zero edges. The bun reader refuses a binary
/// `bun.lockb`, naming the command that writes a text `bun.lock`.
fn dependency_parser(ecosystem: &str) -> Option<Box<dyn ManifestParser>> {
    match ecosystem {
        "Cargo" => Some(Box::new(CargoManifestParser)),
        "Npm" => Some(Box::new(NpmManifestParser)),
        "Pnpm" => Some(Box::new(PnpmManifestParser)),
        "Yarn" => Some(Box::new(YarnManifestParser)),
        "Bun" => Some(Box::new(BunManifestParser)),
        "Go" => Some(Box::new(GoManifestParser)),
        "Poetry" => Some(Box::new(PoetryManifestParser)),
        "Uv" => Some(Box::new(UvManifestParser)),
        "Pdm" => Some(Box::new(PdmManifestParser)),
        "Pipenv" => Some(Box::new(PipenvManifestParser)),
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
    /// The walk root is a file, or a yielded path was not under it, so no
    /// root-relative id exists for it.
    #[error(transparent)]
    Root(crate::walker::WalkError),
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
    /// Two lockfiles in ONE ingest pinned the SAME `(ecosystem, package,
    /// version)` — hence the SAME `deps.Package` node identity (ids carry no
    /// lockfile-path discriminator: one package-version = one corpus node) —
    /// but the produced node CONTENT differs. A same-identity/same-content
    /// occurrence folds away silently (first writer wins); a same-identity/
    /// DIFFERENT-content one is a genuine producer conflict, surfaced typed
    /// naming BOTH lockfiles rather than silently keeping one (NO SILENT CAPS).
    #[error("node identity {id} conflicts across lockfiles {first} and {second}")]
    NodeIdentityConflict {
        id: NodeId,
        first: Utf8PathBuf,
        second: Utf8PathBuf,
    },
    /// Same class as [`LockfileError::NodeIdentityConflict`] for a `depends_on`
    /// edge: two lockfiles produced the SAME edge identity
    /// (`from`,`to`,`family`,`relation_kind`) with DIFFERENT content. Identical
    /// duplicates fold away; a real content conflict fails loud naming both.
    #[error("edge identity {from}->{to} conflicts across lockfiles {first} and {second}")]
    EdgeIdentityConflict {
        from: NodeId,
        to: NodeId,
        first: Utf8PathBuf,
        second: Utf8PathBuf,
    },
}

/// One lockfile's within-corpus dependency-graph materialization result — the
/// per-file counts the ingest run report surfaces (unresolved children
/// REPORTED, never silently dropped).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(from = "LockfileDependencyReportWire")]
pub struct LockfileDependencyReport {
    /// The lockfile this graph was read from.
    pub path: Utf8PathBuf,
    /// The `hylla-deps` ecosystem tag (`"cargo"`, `"npm"`) the graph was
    /// materialized under.
    pub ecosystem: String,
    /// Nodes/edges produced + unresolved-child count. All zero when
    /// [`Self::not_read`] says the graph was not read.
    pub graph: DepGraphReport,
    /// Why this file's graph was not read. The file's own `build.Lockfile`
    /// node is still written. Older wire reports deserialize as none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_read: Option<LockfileNotRead>,
}

/// Why one lockfile's dependency graph was not read.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LockfileNotRead {
    /// The reader that did not read it, by the lockfile kind's tag (`Pnpm`,
    /// `Bun`, ...).
    pub reader: String,
    /// The reader's refusal, or the file npm reads in this one's place.
    pub reason: String,
    /// True when the file is rightly not read because its package manager
    /// reads another file in its place (`npm-shrinkwrap.json` beside
    /// `package-lock.json`): nothing is wrong, so it is logged at INFO and
    /// the plain report leaves it out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shadowed: bool,
}

/// The stored shape of [`LockfileDependencyReport`]. A checkpoint written
/// before `not_read` existed holds the reason as one `warning` text; it is
/// read into `not_read` so a resume keeps the refusal.
#[derive(serde::Deserialize)]
struct LockfileDependencyReportWire {
    path: Utf8PathBuf,
    ecosystem: String,
    graph: DepGraphReport,
    #[serde(default)]
    not_read: Option<LockfileNotRead>,
    #[serde(default)]
    warning: Option<String>,
}

impl From<LockfileDependencyReportWire> for LockfileDependencyReport {
    fn from(wire: LockfileDependencyReportWire) -> Self {
        let not_read = wire.not_read.or_else(|| {
            wire.warning
                .map(|warning| not_read_from_warning(&warning, &wire.ecosystem))
        });
        LockfileDependencyReport {
            path: wire.path,
            ecosystem: wire.ecosystem,
            graph: wire.graph,
            not_read,
        }
    }
}

/// A `warning` text an older binary wrote, as a [`LockfileNotRead`]: `not
/// read: the <reader> reader refused it: <reason>`, or the shrinkwrap text.
/// A text in neither shape is kept whole as the reason, under the report's
/// ecosystem.
fn not_read_from_warning(warning: &str, ecosystem: &str) -> LockfileNotRead {
    let text = warning.strip_prefix("not read: ").unwrap_or(warning);
    if let Some((reader, reason)) = text
        .strip_prefix("the ")
        .and_then(|rest| rest.split_once(" reader refused it: "))
    {
        return LockfileNotRead {
            reader: reader.to_owned(),
            reason: reason.to_owned(),
            shadowed: false,
        };
    }
    let shadowed = text.starts_with(&format!("npm reads {NPM_SHRINKWRAP}"));
    LockfileNotRead {
        reader: if shadowed { "Npm" } else { ecosystem }.to_owned(),
        reason: text.to_owned(),
        shadowed,
    }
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
    /// One entry per lockfile a reader exists for: its graph's counts, or why
    /// it was not read (refused, or shadowed by `npm-shrinkwrap.json`).
    pub dependency_reports: Vec<LockfileDependencyReport>,
}

/// A discovered lockfile on disk: its path, ecosystem tag, and raw bytes (read
/// once, shared by the whole-file node's locator and the dependency-graph
/// parse).
struct DiscoveredLockfile {
    /// Relative to the walk root: the id and locator key on it.
    path: Utf8PathBuf,
    ecosystem: &'static str,
    src: Vec<u8>,
}

/// Discovers every recognized lockfile under a repo root and mints one
/// `build.Lockfile.<Ecosystem>` node per file.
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
    ///
    /// The declared skip list still applies: a lockfile inside a skipped
    /// directory belongs to vendored code, and the main walk reports it.
    fn discover(
        &self,
        root: &Utf8Path,
        skip: &SkipList,
    ) -> Result<Vec<DiscoveredLockfile>, LockfileError> {
        crate::walker::refuse_file_root(root).map_err(LockfileError::Root)?;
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
            let relative =
                crate::walker::root_relative(root, &path).map_err(LockfileError::Root)?;
            if skip.matching_rule(&relative).is_some() {
                continue;
            }
            let src = std::fs::read(path.as_std_path()).map_err(|source| LockfileError::Read {
                path: path.clone(),
                source,
            })?;
            found.push(DiscoveredLockfile {
                path: relative,
                ecosystem,
                src,
            });
        }
        Ok(found)
    }

    /// [`Self::discover`] over an ingest's [`SourceTree`]: a git source matches
    /// the declared head's tracked lockfiles and reads their blobs, so an
    /// untracked lockfile is not part of the branch and is not read.
    fn discover_source(
        &self,
        source: &SourceTree,
        skip: &SkipList,
    ) -> Result<Vec<DiscoveredLockfile>, LockfileError> {
        let Some(tracked) = source.tracked_files() else {
            return self.discover(source.root(), skip);
        };
        let matched: Vec<(Utf8PathBuf, &'static str)> = tracked
            .filter(|path| !crate::walker::is_hidden(path) && skip.matching_rule(path).is_none())
            .filter_map(|path| {
                let ecosystem = ecosystem_for(path.file_name()?)?;
                Some((path.to_owned(), ecosystem))
            })
            .collect();
        matched
            .into_iter()
            .map(|(path, ecosystem)| {
                let src = source.read(&path).map_err(|source| LockfileError::Read {
                    path: path.clone(),
                    source,
                })?;
                Ok(DiscoveredLockfile {
                    path,
                    ecosystem,
                    src,
                })
            })
            .collect()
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
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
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
    /// A lockfile whose reader refuses it gives a report whose
    /// [`LockfileDependencyReport::not_read`] names the reader and its reason,
    /// and no graph; it fails nothing.
    ///
    /// # Errors
    /// - [`LockfileError::Read`]/[`LockfileError::Locator`]/[`LockfileError::Walk`]
    ///   as [`SurfaceWalker::walk`].
    /// - [`LockfileError::NodeIdentityConflict`]/[`LockfileError::EdgeIdentityConflict`]
    ///   when two lockfiles give one identity different content.
    pub fn walk_surface(
        &self,
        root: &Utf8Path,
        artifact: &ArtifactRef,
        version: Snapshot,
    ) -> Result<LockfileSurface, LockfileError> {
        self.fold_surface(
            self.discover(root, &SkipList::shipped())?,
            artifact,
            version,
        )
    }

    /// [`Self::walk_surface`] over an ingest's [`SourceTree`] under the
    /// ingest's declared `skip` list; a git source reads the declared head's
    /// tracked lockfiles only.
    ///
    /// # Errors
    /// As [`Self::walk_surface`].
    pub fn walk_surface_source(
        &self,
        source: &SourceTree,
        artifact: &ArtifactRef,
        version: Snapshot,
        skip: &SkipList,
    ) -> Result<LockfileSurface, LockfileError> {
        self.fold_surface(self.discover_source(source, skip)?, artifact, version)
    }

    /// [`Self::walk_surface_source`] less every lockfile the call's `ignore`
    /// list names, dropped before its packages are read.
    ///
    /// # Errors
    /// As [`Self::walk_surface`].
    pub fn walk_surface_source_ignoring(
        &self,
        source: &SourceTree,
        artifact: &ArtifactRef,
        version: Snapshot,
        skip: &SkipList,
        ignore: &crate::ignore_list::CallIgnore,
    ) -> Result<LockfileSurface, LockfileError> {
        let mut discovered = self.discover_source(source, skip)?;
        discovered.retain(|lockfile| !ignore.ignores(&lockfile.path));
        self.fold_surface(discovered, artifact, version)
    }

    fn fold_surface(
        &self,
        discovered: Vec<DiscoveredLockfile>,
        artifact: &ArtifactRef,
        version: Snapshot,
    ) -> Result<LockfileSurface, LockfileError> {
        let mut surface = LockfileSurface::default();
        // Cross-lockfile dedup accumulators, single-sourced HERE at the fold
        // point (never scattered): repos with more than one lockfile — this
        // very repo carries `./Cargo.lock` + `./app/src-tauri/Cargo.lock` —
        // routinely pin the SAME package version, so each emits the SAME
        // `deps.Package.<Eco>` node identity (and, for shared sub-deps, the
        // SAME `depends_on` edge identity). Left unfolded that carries
        // duplicate identities in ONE ingest batch → storage's
        // `DuplicateBatchIdentity` reject (correct: it forbids ambiguous
        // last-wins), breaking `hylla ingest repo` on any multi-lockfile repo.
        // First occurrence wins + is recorded with its origin lockfile; a later
        // IDENTICAL occurrence folds away; a same-identity/DIFFERENT-content one
        // is a real producer conflict → fail loud naming both lockfiles.
        let mut node_origin: HashMap<NodeId, NodeOrigin> = HashMap::new();
        let mut edge_origin: HashMap<EdgeIdentity, EdgeOrigin> = HashMap::new();
        let shrinkwrapped: HashSet<Utf8PathBuf> = discovered
            .iter()
            .filter(|l| l.path.file_name() == Some(NPM_SHRINKWRAP))
            .map(|l| l.path.with_file_name(NPM_LOCK))
            .collect();
        for lockfile in discovered {
            let lockfile_node = self.lockfile_node(artifact, version, &lockfile)?;
            fold_node(
                &mut surface.output.nodes,
                &mut node_origin,
                &lockfile.path,
                lockfile_node,
            )?;

            let Some(parser) = dependency_parser(lockfile.ecosystem) else {
                continue;
            };
            let unread = |reason: String| not_read(&lockfile, parser.ecosystem(), reason, false);
            // npm reads `npm-shrinkwrap.json` and ignores `package-lock.json`
            // beside it, so the ignored file's pins are not the project's.
            if shrinkwrapped.contains(&lockfile.path) {
                surface.dependency_reports.push(not_read(
                    &lockfile,
                    parser.ecosystem(),
                    format!("npm reads {NPM_SHRINKWRAP} in this folder and ignores this file"),
                    true,
                ));
                continue;
            }
            // A non-UTF-8 body is never read: a lossy read would turn its bad
            // bytes into package names. The reader still sees it once, so a
            // binary format it knows (`bun.lockb`) is refused with its remedy.
            let content = match std::str::from_utf8(&lockfile.src) {
                Ok(content) => content,
                Err(e) => {
                    let reason =
                        match parser.parse_lock_graph(&String::from_utf8_lossy(&lockfile.src)) {
                            Err(binary @ hylla_deps::ManifestError::BinaryLock { .. }) => {
                                binary.to_string()
                            }
                            _ => format!("not UTF-8 text: {e}"),
                        };
                    surface.dependency_reports.push(unread(reason));
                    continue;
                }
            };
            let lock = match parser.parse_lock_graph(content) {
                Ok(lock) => lock,
                Err(refusal) => {
                    surface.dependency_reports.push(unread(refusal.to_string()));
                    continue;
                }
            };
            let graph = build_dependency_graph(
                artifact,
                version,
                parser.ecosystem(),
                &lock.packages,
                &lock.edges,
            );
            // `report` is Copy — take it before draining nodes/edges into the
            // dedup fold so the per-lockfile counts still surface truthfully. A
            // required dependency the lock itself left unresolved is counted
            // with the edges the graph could not resolve.
            let mut report = graph.report;
            report.edges_unresolved += lock.unresolved.len() as u64;
            report.optional_not_locked += lock.optional_not_locked;
            for node in graph.nodes {
                fold_node(
                    &mut surface.output.nodes,
                    &mut node_origin,
                    &lockfile.path,
                    node,
                )?;
            }
            for edge in graph.edges {
                fold_edge(
                    &mut surface.output.edges,
                    &mut edge_origin,
                    &lockfile.path,
                    edge,
                )?;
            }
            surface.dependency_reports.push(LockfileDependencyReport {
                path: lockfile.path,
                ecosystem: parser.ecosystem().to_string(),
                graph: report,
                not_read: None,
            });
        }
        Ok(surface)
    }
}

/// The report of a lockfile whose graph is not read, logged with the file,
/// the reader and the reason, so a refusal is never seen only in JSON: at WARN
/// for a refusal, at INFO for a `shadowed` file its package manager does not
/// read either.
fn not_read(
    lockfile: &DiscoveredLockfile,
    ecosystem: &str,
    reason: String,
    shadowed: bool,
) -> LockfileDependencyReport {
    if shadowed {
        tracing::info!(
            path = %lockfile.path,
            reader = lockfile.ecosystem,
            %reason,
            "lock file not read, as its package manager reads another; its node is kept"
        );
    } else {
        tracing::warn!(
            path = %lockfile.path,
            reader = lockfile.ecosystem,
            %reason,
            "lock file not read; its node is kept and its dependencies are not"
        );
    }
    LockfileDependencyReport {
        path: lockfile.path.clone(),
        ecosystem: ecosystem.to_owned(),
        graph: DepGraphReport::default(),
        not_read: Some(LockfileNotRead {
            reader: lockfile.ecosystem.to_owned(),
            reason,
            shadowed,
        }),
    }
}

/// The owned edge-identity key the cross-lockfile dedup fold keys on — the
/// same `(from, to, family, relation_kind)` tuple `Storage::apply` rejects
/// duplicates of. `EdgeFamily` is keyed by its `&'static str` token because it
/// is not `Hash`. `relation_kind` stays `Option<SmolStr>`, so this fold is
/// STRICTER than storage on the `None`-vs-`Some("")` edge (storage collapses
/// both to `""` via `unwrap_or("")`, apply.rs); harmless — the lockfile
/// producer always mints `Some("depends_on")`, never `None`/empty, so the two
/// keyings never diverge on real bytes.
type EdgeIdentity = (NodeId, NodeId, &'static str, Option<SmolStr>);

/// Where a folded node was FIRST emitted: the lockfile path (for conflict
/// messaging) + its index in the accumulating `nodes` vec (for the O(1)
/// content-equality check on a later collision, no rescan).
struct NodeOrigin {
    path: Utf8PathBuf,
    index: usize,
}

/// Same as [`NodeOrigin`] for a folded `depends_on` edge.
struct EdgeOrigin {
    path: Utf8PathBuf,
    index: usize,
}

/// Folds one node into `nodes`, deduping by [`NodeId`]: first identity wins and
/// is recorded in `origin`; a later occurrence of the same identity with
/// byte-identical content folds away (returns `Ok`, nothing pushed); a later
/// occurrence whose content DIFFERS is a real cross-lockfile conflict →
/// [`LockfileError::NodeIdentityConflict`] naming both lockfiles. This is the
/// single place duplicate `deps.Package` identities are collapsed before the
/// batch reaches `Storage::apply`.
fn fold_node(
    nodes: &mut Vec<Node>,
    origin: &mut HashMap<NodeId, NodeOrigin>,
    path: &Utf8Path,
    node: Node,
) -> Result<(), LockfileError> {
    match origin.get(&node.core.id) {
        Some(prev) => {
            if nodes[prev.index] != node {
                return Err(LockfileError::NodeIdentityConflict {
                    id: node.core.id.clone(),
                    first: prev.path.clone(),
                    second: path.to_owned(),
                });
            }
            Ok(())
        }
        None => {
            origin.insert(
                node.core.id.clone(),
                NodeOrigin {
                    path: path.to_owned(),
                    index: nodes.len(),
                },
            );
            nodes.push(node);
            Ok(())
        }
    }
}

/// Folds one `depends_on` edge into `edges`, deduping by edge identity
/// ([`EdgeIdentity`], the storage ON-CONFLICT key). Distinct edges from either
/// lockfile are all KEPT; an identical duplicate folds away; a same-identity/
/// DIFFERENT-content one is [`LockfileError::EdgeIdentityConflict`] naming both
/// lockfiles — the same fail-loud class as [`fold_node`].
fn fold_edge(
    edges: &mut Vec<Edge>,
    origin: &mut HashMap<EdgeIdentity, EdgeOrigin>,
    path: &Utf8Path,
    edge: Edge,
) -> Result<(), LockfileError> {
    let key: EdgeIdentity = (
        edge.from.clone(),
        edge.to.clone(),
        edge.edge_family.as_str(),
        edge.relation_kind.clone(),
    );
    match origin.get(&key) {
        Some(prev) => {
            if edges[prev.index] != edge {
                return Err(LockfileError::EdgeIdentityConflict {
                    from: edge.from,
                    to: edge.to,
                    first: prev.path.clone(),
                    second: path.to_owned(),
                });
            }
            Ok(())
        }
        None => {
            origin.insert(
                key,
                EdgeOrigin {
                    path: path.to_owned(),
                    index: edges.len(),
                },
            );
            edges.push(edge);
            Ok(())
        }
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
        for lockfile in self.discover(root, &SkipList::shipped())? {
            out.nodes
                .push(self.lockfile_node(artifact, version, &lockfile)?);
        }
        Ok(out)
    }

    fn walk_source(
        &self,
        source: &SourceTree,
        artifact: &ArtifactRef,
        version: Snapshot,
    ) -> Result<BuildOutput, LockfileError> {
        let mut out = BuildOutput::default();
        for lockfile in self.discover_source(source, &SkipList::shipped())? {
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
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;
    use tempfile::TempDir;

    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/foo", "main").unwrap()
    }

    #[test]
    fn ecosystem_for_recognizes_every_lockfile_and_rejects_manifests() {
        assert_eq!(ecosystem_for("Cargo.lock"), Some("Cargo"));
        assert_eq!(ecosystem_for("package-lock.json"), Some("Npm"));
        assert_eq!(ecosystem_for("npm-shrinkwrap.json"), Some("Npm"));
        assert_eq!(ecosystem_for("pnpm-lock.yaml"), Some("Pnpm"));
        assert_eq!(ecosystem_for("yarn.lock"), Some("Yarn"));
        assert_eq!(ecosystem_for("bun.lock"), Some("Bun"));
        assert_eq!(ecosystem_for("bun.lockb"), Some("Bun"));
        assert_eq!(ecosystem_for("go.sum"), Some("Go"));
        assert_eq!(ecosystem_for("poetry.lock"), Some("Poetry"));
        assert_eq!(ecosystem_for("uv.lock"), Some("Uv"));
        assert_eq!(ecosystem_for("pdm.lock"), Some("Pdm"));
        assert_eq!(ecosystem_for("Pipfile.lock"), Some("Pipenv"));
        assert_eq!(ecosystem_for("Cargo.toml"), None);
        assert_eq!(ecosystem_for("go.mod"), None);
        assert_eq!(ecosystem_for("pyproject.toml"), None);
    }

    #[test]
    fn pnpm_lockfile_has_a_dependency_parser_under_npm() {
        let ecosystem = ecosystem_for("pnpm-lock.yaml").expect("pnpm-lock.yaml is a lockfile");
        let parser = dependency_parser(ecosystem).expect("pnpm-lock.yaml has a parser");
        assert_eq!(parser.ecosystem(), "npm");
    }

    /// This surface reads only the exact names in [`LOCKFILES`], so it can
    /// never read an env file while none of them is one. A name added
    /// that is one fails here, not in the graph.
    #[test]
    fn no_lockfile_name_is_an_env_file() {
        for (name, _) in LOCKFILES {
            assert!(
                !hylla_model::is_never_ingested(Utf8Path::new(name)),
                "{name}"
            );
        }
    }

    /// Every env spelling is left unread by every walk, and a file root is
    /// refused before anything is read, even one named like a lockfile and
    /// linked onto an env file. Env files on disk are made
    /// unreadable, so any attempt to read one fails the walk: the positive
    /// control shows an unreadable lockfile does exactly that.
    #[cfg(unix)]
    #[test]
    fn every_env_file_is_refused_on_every_walk_and_as_the_root() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        // No two names differ only by case: on a case-insensitive disk they
        // would be one file.
        let env_files = [
            ".env",
            ".env.local",
            ".Env.Production",
            ".ENV.TEST",
            ".env.example.local",
            "prod.env",
            "STAGING.ENV",
            "Cargo.lock.env",
            ".env.Cargo.lock",
            ".env.example",
        ];
        let unreadable = |path: &Utf8Path| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o000)).unwrap();
        };
        let lock = "# lockfile\n";
        let names = |out: &BuildOutput| -> Vec<String> {
            out.nodes
                .iter()
                .filter(|n| n.core.kind.as_str().starts_with("build.Lockfile"))
                .map(|n| n.core.locator.as_ref().unwrap().file_path.to_string())
                .collect()
        };

        let dir = TempDir::new().unwrap();
        let top = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        let root = top.join("repo");
        std::fs::create_dir_all(root.join("svc")).unwrap();
        std::fs::write(root.join("Cargo.lock"), lock).unwrap();
        for name in env_files {
            for at in [root.join(name), root.join("svc").join(name)] {
                std::fs::write(&at, "API_KEY=secret\n").unwrap();
                unreadable(&at);
            }
        }
        symlink("../.env.local", root.join("svc/Cargo.lock")).unwrap();

        let walked = LockfileWalker
            .walk(&root, &artifact(), Snapshot::new(1))
            .expect("no env file is read");
        assert_eq!(names(&walked), ["Cargo.lock"]);
        let surface = LockfileWalker
            .walk_surface(&root, &artifact(), Snapshot::new(1))
            .expect("no env file is read");
        assert_eq!(names(&surface.output), ["Cargo.lock"]);

        let control = root.join("svc/go.sum");
        std::fs::write(&control, "").unwrap();
        unreadable(&control);
        let err = LockfileWalker
            .walk(&root, &artifact(), Snapshot::new(1))
            .expect_err("an unreadable lockfile fails the walk");
        assert!(
            matches!(&err, LockfileError::Read { path, .. } if *path == control),
            "{err:?}"
        );

        let env_target = top.join(".env.production");
        std::fs::write(&env_target, "API_KEY=secret\n").unwrap();
        let linked = top.join("linked");
        std::fs::create_dir_all(&linked).unwrap();
        symlink(&env_target, linked.join("Cargo.lock")).unwrap();
        let is_refused = |err: &LockfileError, file_root: &Utf8Path| {
            matches!(
                err,
                LockfileError::Root(crate::walker::WalkError::RootNotADirectory { root })
                    if root == file_root
            )
        };
        for file_root in [
            linked.join("Cargo.lock"),
            root.join(".env"),
            root.join("Cargo.lock"),
        ] {
            let err = LockfileWalker
                .walk(&file_root, &artifact(), Snapshot::new(1))
                .expect_err("a file root is refused");
            assert!(is_refused(&err, &file_root), "walk {file_root}: {err:?}");
            let err = LockfileWalker
                .walk_surface(&file_root, &artifact(), Snapshot::new(1))
                .expect_err("a file root is refused");
            assert!(
                is_refused(&err, &file_root),
                "walk_surface {file_root}: {err:?}"
            );
        }

        let mut committed: Vec<(&str, &str)> = vec![("Cargo.lock", lock)];
        for name in env_files {
            committed.push((name, "API_KEY=secret\n"));
        }
        let (_repo, git_root) = crate::source::tests::repo_with(&committed, &committed);
        let source = SourceTree::open(&git_root, "main").expect("open");
        assert!(source.tracked_files().is_some(), "a git source");
        let tracked = LockfileWalker
            .walk_source(&source, &artifact(), Snapshot::new(1))
            .expect("walk git source");
        assert_eq!(names(&tracked), ["Cargo.lock", "src/Cargo.lock"]);
    }

    fn fixture(rel: &str) -> Vec<u8> {
        let path = Utf8Path::new(hylla_config::source_root::test_package_dir_str())
            .join("../hylla-deps/tests/fixtures/lockfiles")
            .join(rel);
        std::fs::read(&path).unwrap_or_else(|e| panic!("read fixture {path}: {e}"))
    }

    /// A git source reads only tracked lockfiles, and the declared list keeps a
    /// tracked lockfile under a skipped directory out, as the main walk does.
    #[test]
    fn a_git_source_discovers_tracked_lockfiles_outside_the_declared_list() {
        let v1 = String::from_utf8(fixture("yarn-v1/yarn.lock")).unwrap();
        let (_dir, root) =
            crate::source::tests::repo_with(&[("yarn.lock", &v1)], &[("yarn.lock", &v1)]);
        let source = SourceTree::open(&root, "main").expect("open");
        assert!(source.tracked_files().is_some(), "a git source");

        let paths = |skip: &SkipList| -> Vec<String> {
            LockfileWalker
                .discover_source(&source, skip)
                .expect("discover")
                .into_iter()
                .map(|l| l.path.into_string())
                .collect()
        };
        assert_eq!(
            paths(&SkipList::from_literals(&[], &[], &[])),
            vec!["src/yarn.lock", "yarn.lock"]
        );
        assert_eq!(
            paths(&SkipList::from_literals(&[], &["src"], &[])),
            vec!["yarn.lock"]
        );
    }

    /// One real lockfile at `name` under a fresh root, walked into a surface.
    fn surface_of(name: &str, fixture_rel: &str) -> LockfileSurface {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join(name), fixture(fixture_rel)).unwrap();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        LockfileWalker
            .walk_surface(&root, &artifact(), Snapshot::new(1))
            .expect("walk_surface")
    }

    fn kinds(surface: &LockfileSurface) -> Vec<String> {
        let mut out: Vec<String> = surface
            .output
            .nodes
            .iter()
            .map(|n| n.core.kind.to_string())
            .collect();
        out.sort();
        out.dedup();
        out
    }

    fn only_report(surface: &LockfileSurface) -> (&str, DepGraphReport) {
        assert_eq!(
            surface.dependency_reports.len(),
            1,
            "one lockfile, one report"
        );
        let r = &surface.dependency_reports[0];
        (r.ecosystem.as_str(), r.graph)
    }

    #[test]
    fn yarn_v1_lockfile_becomes_npm_packages_and_resolved_edges() {
        let surface = surface_of("yarn.lock", "yarn-v1/yarn.lock");
        assert_eq!(
            kinds(&surface),
            vec!["build.Lockfile.Yarn", "deps.Package.npm"]
        );
        let (eco, graph) = only_report(&surface);
        assert_eq!(eco, "npm");
        assert_eq!(graph.packages_written, 9);
        assert_eq!(graph.edges_written, 7);
        assert_eq!(graph.edges_unresolved, 0);
    }

    #[test]
    fn yarn_berry_lockfile_becomes_npm_packages_and_resolved_edges() {
        let surface = surface_of("yarn.lock", "yarn-berry/yarn.lock");
        assert_eq!(
            kinds(&surface),
            vec!["build.Lockfile.Yarn", "deps.Package.npm"]
        );
        let (eco, graph) = only_report(&surface);
        assert_eq!(eco, "npm");
        assert_eq!(
            graph.packages_written, 10,
            "nine packages plus the workspace"
        );
        assert_eq!(graph.edges_written, 9);
        assert_eq!(graph.edges_unresolved, 0);
    }

    /// bun's own `bun.lock` becomes `npm` packages and edges.
    #[test]
    fn bun_lock_becomes_npm_packages_and_resolved_edges() {
        let surface = surface_of("bun.lock", "bun/bun.lock");
        assert_eq!(
            kinds(&surface),
            vec!["build.Lockfile.Bun", "deps.Package.npm"]
        );
        let (eco, graph) = only_report(&surface);
        assert_eq!(eco, "npm");
        assert_eq!(graph.packages_written, 43);
        assert_eq!(graph.edges_written, 38);
        assert_eq!(
            graph.edges_unresolved, 11,
            "the root declares no version, so its eleven requests are unresolved"
        );
    }

    /// `Pipfile.lock` records no dependency graph: `pypi` packages, no edge.
    #[test]
    fn pipfile_lock_becomes_pypi_packages_with_no_edges() {
        let surface = surface_of("Pipfile.lock", "pipenv/Pipfile.lock");
        assert_eq!(
            kinds(&surface),
            vec!["build.Lockfile.Pipenv", "deps.Package.pypi"]
        );
        let (eco, graph) = only_report(&surface);
        assert_eq!(eco, "pypi");
        assert_eq!(graph.packages_written, 14);
        assert_eq!(graph.edges_written, 0);
        assert_eq!(graph.edges_unresolved, 0);
    }

    /// `go.sum` records no dependency graph, so it pins packages and says so
    /// with zero edges rather than inventing any.
    #[test]
    fn go_sum_becomes_go_packages_with_no_edges() {
        let surface = surface_of("go.sum", "go/go.sum");
        assert_eq!(
            kinds(&surface),
            vec!["build.Lockfile.Go", "deps.Package.go"]
        );
        let (eco, graph) = only_report(&surface);
        assert_eq!(eco, "go");
        assert_eq!(graph.packages_written, 4);
        assert_eq!(graph.edges_written, 0);
        assert_eq!(graph.edges_unresolved, 0);
    }

    #[test]
    fn poetry_lock_becomes_pypi_packages_and_edges() {
        let surface = surface_of("poetry.lock", "poetry/poetry.lock");
        assert_eq!(
            kinds(&surface),
            vec!["build.Lockfile.Poetry", "deps.Package.pypi"]
        );
        let (eco, graph) = only_report(&surface);
        assert_eq!(eco, "pypi");
        assert_eq!(graph.packages_written, 4);
        assert_eq!(
            graph.edges_written, 2,
            "click->colorama, python-dateutil->six"
        );
        assert_eq!(graph.edges_unresolved, 0);
    }

    /// An `npm-shrinkwrap.json` is read as a `package-lock.json`: its packages
    /// and resolved edges land, and a required dependency the lock does not
    /// hold is reported unresolved.
    #[test]
    fn npm_shrinkwrap_becomes_npm_packages_and_resolved_edges() {
        let lock = r#"{
          "lockfileVersion": 3,
          "packages": {
            "": { "name": "app", "version": "1.0.0", "dependencies": { "a": "^1.0.0" } },
            "node_modules/a": { "version": "1.0.0", "dependencies": { "b": "^1.0.0", "gone": "^1.0.0" } },
            "node_modules/a/node_modules/b": { "version": "1.5.0" },
            "node_modules/b": { "version": "2.0.0" }
          }
        }"#;
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("npm-shrinkwrap.json"), lock).unwrap();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        let surface = LockfileWalker
            .walk_surface(&root, &artifact(), Snapshot::new(1))
            .expect("walk_surface");
        assert_eq!(
            kinds(&surface),
            vec!["build.Lockfile.Npm", "deps.Package.npm"]
        );
        let (eco, graph) = only_report(&surface);
        assert_eq!(eco, "npm");
        assert_eq!(graph.packages_written, 4);
        assert_eq!(graph.edges_written, 2, "app->a, a->b 1.5.0");
        assert_eq!(graph.edges_unresolved, 1, "a->gone is reported");
    }

    /// `uv.lock` and `pdm.lock` become `pypi` packages and edges, each child
    /// resolved to the one version locked under its name.
    #[test]
    fn uv_and_pdm_locks_become_pypi_packages_and_edges() {
        let uv = "version = 1\n\n[[package]]\nname = \"app\"\nversion = \"0.1.0\"\nsource = { editable = \".\" }\ndependencies = [{ name = \"six\" }]\n\n[[package]]\nname = \"six\"\nversion = \"1.17.0\"\nsource = { registry = \"https://pypi.org/simple\" }\n";
        let pdm = "[metadata]\nlock_version = \"4.5.0\"\n\n[[package]]\nname = \"click\"\nversion = \"8.1.7\"\ndependencies = [\"colorama; platform_system == 'Windows'\"]\n\n[[package]]\nname = \"colorama\"\nversion = \"0.4.6\"\n";
        for (name, lock, kind) in [
            ("uv.lock", uv, "build.Lockfile.Uv"),
            ("pdm.lock", pdm, "build.Lockfile.Pdm"),
        ] {
            let dir = TempDir::new().unwrap();
            std::fs::write(dir.path().join(name), lock).unwrap();
            let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
            let surface = LockfileWalker
                .walk_surface(&root, &artifact(), Snapshot::new(1))
                .expect("walk_surface");
            assert_eq!(kinds(&surface), vec![kind, "deps.Package.pypi"], "{name}");
            let (eco, graph) = only_report(&surface);
            assert_eq!(eco, "pypi", "{name}");
            assert_eq!(graph.packages_written, 2, "{name}");
            assert_eq!(graph.edges_written, 1, "{name}");
            assert_eq!(graph.edges_unresolved, 0, "{name}");
        }
    }

    /// Each lockfile its reader refuses keeps its node and gives a report
    /// whose warning names the reader and the reason; it stops nothing, so a
    /// readable lockfile beside them is still read whole.
    #[test]
    fn a_refused_lockfile_keeps_its_node_and_warns_without_stopping_the_walk() {
        let refused = [
            (
                "bad/yarn.lock",
                "left-pad@^1.0.0:\n  resolved \"x\"\n".as_bytes(),
                "Yarn",
                "yarn.lock is malformed",
            ),
            (
                "old/pnpm-lock.yaml",
                b"lockfileVersion: 5.4\n\npackages: {}\n".as_slice(),
                "Pnpm",
                "lockfileVersion 5.4",
            ),
            (
                "bin/bun.lockb",
                b"#!/usr/bin/env bun\nbun-lockfile-format-v0\n\x00\x01\xff".as_slice(),
                "Bun",
                "bun install --save-text-lockfile",
            ),
            (
                "new/Cargo.lock",
                b"version = 9\n".as_slice(),
                "Cargo",
                "lockfileVersion 9",
            ),
            (
                "py/poetry.lock",
                b"[metadata]\nlock-version = \"3.0\"\n".as_slice(),
                "Poetry",
                "lockfileVersion 3.0",
            ),
            (
                "npm/package-lock.json",
                br#"{ "packages": {} }"#.as_slice(),
                "Npm",
                "lockfileVersion absent",
            ),
        ];
        let dir = TempDir::new().unwrap();
        for (at, body, _, _) in &refused {
            let path = dir.path().join(at);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        }
        std::fs::write(dir.path().join("go.sum"), fixture("go/go.sum")).unwrap();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        let surface = LockfileWalker
            .walk_surface(&root, &artifact(), Snapshot::new(1))
            .expect("a refused lockfile stops nothing");

        for (at, _, reader, reason) in &refused {
            let report = surface
                .dependency_reports
                .iter()
                .find(|r| r.path == *at)
                .unwrap_or_else(|| panic!("{at} has a report"));
            let why = report.not_read.as_ref();
            assert!(
                why.is_some_and(|w| w.reader == *reader && w.reason.contains(reason)),
                "{at}: {why:?}"
            );
            assert_eq!(report.graph, DepGraphReport::default(), "{at}");
            assert!(
                surface.output.nodes.iter().any(|n| n
                    .core
                    .locator
                    .as_ref()
                    .is_some_and(|l| l.file_path == *at)
                    && n.core.kind.as_str() == format!("build.Lockfile.{reader}")),
                "{at} keeps its node"
            );
        }
        let go = surface
            .dependency_reports
            .iter()
            .find(|r| r.path == "go.sum")
            .expect("go.sum report");
        assert_eq!((&go.not_read, go.graph.packages_written), (&None, 4));
    }

    /// Every event a walk logs, as `level=<LEVEL>;<field>=<value>;...`.
    #[derive(Default)]
    struct Events(std::sync::Mutex<Vec<String>>);
    impl tracing::Subscriber for Events {
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            let mut line = format!("level={};", event.metadata().level());
            event.record(
                &mut |field: &tracing::field::Field, value: &dyn std::fmt::Debug| {
                    use std::fmt::Write;
                    write!(&mut line, "{}={value:?};", field.name()).unwrap();
                },
            );
            self.0.lock().unwrap().push(line);
        }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    /// A checkpoint an older binary wrote holds a refusal as one `warning`
    /// text; it reads back as `not_read` with its reader and reason, so a
    /// resume keeps the refusal. A report with neither reads as read.
    #[test]
    fn a_checkpointed_warning_reads_back_as_not_read() {
        let graph = serde_json::json!({
            "packages_written": 0, "edges_written": 0,
            "edges_unresolved": 0, "edges_self_referential": 0
        });
        let read = |warning: Option<&str>| -> LockfileDependencyReport {
            let mut wire = serde_json::json!({
                "path": "a/pnpm-lock.yaml", "ecosystem": "npm", "graph": graph
            });
            if let Some(warning) = warning {
                wire["warning"] = warning.into();
            }
            serde_json::from_value(wire).expect("an older report reads")
        };
        let refused = read(Some(
            "not read: the Pnpm reader refused it: lockfileVersion 5.4 is not read",
        ));
        assert_eq!(
            refused.not_read,
            Some(LockfileNotRead {
                reader: "Pnpm".into(),
                reason: "lockfileVersion 5.4 is not read".into(),
                shadowed: false,
            })
        );
        let shadowed = read(Some(
            "not read: npm reads npm-shrinkwrap.json in this folder and ignores this file",
        ));
        assert_eq!(
            shadowed.not_read,
            Some(LockfileNotRead {
                reader: "Npm".into(),
                reason: "npm reads npm-shrinkwrap.json in this folder and ignores this file".into(),
                shadowed: true,
            })
        );
        assert_eq!(read(None).not_read, None);
        assert_eq!(refused.graph.optional_not_locked, 0, "an older graph reads");
        let round = serde_json::to_value(&refused).expect("serializes");
        assert!(round.get("warning").is_none(), "{round}");
        assert_eq!(
            serde_json::from_value::<LockfileDependencyReport>(round).expect("reads back"),
            refused
        );
    }

    /// A lockfile that is not UTF-8 is refused, never read lossily into
    /// package names, and the refusal is a WARN event naming the file, the
    /// reader and the reason.
    #[test]
    fn a_non_utf8_lockfile_is_refused_and_logged_at_warn() {
        let dir = TempDir::new().unwrap();
        std::fs::write(
            dir.path().join("Cargo.lock"),
            b"[[package]]\nname = \"a\xff\"\nversion = \"1.0.0\"\n",
        )
        .unwrap();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        let events = std::sync::Arc::new(Events::default());
        let surface = tracing::subscriber::with_default(events.clone(), || {
            LockfileWalker
                .walk_surface(&root, &artifact(), Snapshot::new(1))
                .expect("a refused lockfile stops nothing")
        });
        let [report] = surface.dependency_reports.as_slice() else {
            panic!("one report: {:?}", surface.dependency_reports);
        };
        let why = report.not_read.as_ref().expect("refused");
        assert_eq!(why.reader, "Cargo");
        assert!(why.reason.starts_with("not UTF-8 text"), "{why:?}");
        assert_eq!(report.graph, DepGraphReport::default());
        assert!(
            !surface
                .output
                .nodes
                .iter()
                .any(|n| n.core.kind.as_str() == "deps.Package.cargo"),
            "no package is read from the bad bytes"
        );
        let events = events.0.lock().unwrap();
        assert!(
            events.iter().any(|e| e.starts_with("level=WARN;")
                && e.contains("path=Cargo.lock;")
                && e.contains("reader=\"Cargo\";")
                && e.contains("reason=not UTF-8 text")),
            "{events:?}"
        );
    }

    /// Every lockfile kind's tag has its `build.Lockfile` kind, and every
    /// reader its `deps.Package` kind.
    #[test]
    fn minted_kinds_name_every_lockfile_tag_and_reader() {
        let kinds = minted_kinds();
        for (_, tag) in LOCKFILES {
            assert!(kinds.contains(&format!("build.Lockfile.{tag}")), "{tag}");
        }
        for eco in ["cargo", "go", "npm", "pypi"] {
            assert!(kinds.contains(&format!("deps.Package.{eco}")), "{eco}");
        }
        assert_eq!(kinds.len(), 14, "{kinds:?}");
    }

    /// npm reads `npm-shrinkwrap.json` and ignores `package-lock.json` beside
    /// it: the ignored file keeps its node and says why it gave no graph.
    #[test]
    fn a_package_lock_beside_a_shrinkwrap_is_not_read_and_says_so() {
        let lock = |dep: &str| {
            format!(
                r#"{{ "lockfileVersion": 3, "packages": {{ "": {{ "name": "app", "version": "1.0.0" }}, "node_modules/{dep}": {{ "version": "1.0.0" }} }} }}"#
            )
        };
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("npm-shrinkwrap.json"), lock("a")).unwrap();
        std::fs::write(dir.path().join("package-lock.json"), lock("stale")).unwrap();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        let events = std::sync::Arc::new(Events::default());
        let surface = tracing::subscriber::with_default(events.clone(), || {
            LockfileWalker
                .walk_surface(&root, &artifact(), Snapshot::new(1))
                .expect("walk_surface")
        });
        let report = |name: &str| {
            surface
                .dependency_reports
                .iter()
                .find(|r| r.path == name)
                .unwrap_or_else(|| panic!("{name} has a report"))
        };
        assert_eq!(report("npm-shrinkwrap.json").graph.packages_written, 2);
        let ignored = report("package-lock.json");
        assert_eq!(ignored.graph, DepGraphReport::default());
        assert!(
            ignored.not_read.as_ref().is_some_and(|w| w.reader == "Npm"
                && w.shadowed
                && w.reason.contains("npm reads npm-shrinkwrap.json")),
            "{ignored:?}"
        );
        let events = events.0.lock().unwrap();
        assert!(
            events
                .iter()
                .any(|e| e.starts_with("level=INFO;") && e.contains("path=package-lock.json;")),
            "{events:?}"
        );
        assert!(
            !events.iter().any(|e| e.starts_with("level=WARN;")),
            "a shadowed lock is no warning: {events:?}"
        );
        assert!(
            !surface
                .output
                .nodes
                .iter()
                .any(|n| n.core.name.as_str() == "stale 1.0.0"),
            "the ignored file's pins are not written"
        );
    }

    /// A lockfile inside a skipped directory is vendored code's, not the
    /// artifact's: the declared list keeps it out of the dependency graph.
    #[test]
    fn a_lockfile_under_a_skipped_directory_is_not_read() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir_all(dir.path().join("node_modules/uri-js")).unwrap();
        std::fs::write(
            dir.path().join("node_modules/uri-js/yarn.lock"),
            fixture("yarn-v1/yarn.lock"),
        )
        .unwrap();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        let surface = LockfileWalker
            .walk_surface(&root, &artifact(), Snapshot::new(1))
            .expect("walk_surface");
        assert!(surface.output.nodes.is_empty(), "{:?}", kinds(&surface));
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
    /// `apply` lands them, both queryable back off real SQLite, with the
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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

    /// Regression for the live e2e break (D1 dup-identity reject on real
    /// self-ingest): a repo with TWO lockfiles that both pin the SAME package
    /// version — mirroring this repo's `./Cargo.lock` + `./app/src-tauri/
    /// Cargo.lock` both locking `adler2 2.0.1` — must fold that shared
    /// `deps.Package` identity to ONE node, KEEP the distinct `depends_on`
    /// edges from BOTH roots, and apply CLEAN through real SQLite (no
    /// `DuplicateBatchIdentity`).
    #[tokio::test]
    async fn two_lockfiles_sharing_a_package_fold_to_one_node_keeping_both_roots() {
        let dir = TempDir::new().unwrap();
        // Root lockfile: root_a -> adler2 2.0.1.
        std::fs::write(
            dir.path().join("Cargo.lock"),
            r#"
[[package]]
name = "root_a"
version = "1.0.0"
dependencies = ["adler2"]

[[package]]
name = "adler2"
version = "2.0.1"
"#,
        )
        .unwrap();
        // Nested lockfile (the `app/src-tauri/Cargo.lock` shape): root_b ->
        // adler2 2.0.1 — SAME adler2 identity as the root lockfile pins.
        std::fs::create_dir_all(dir.path().join("app/src-tauri")).unwrap();
        std::fs::write(
            dir.path().join("app/src-tauri/Cargo.lock"),
            r#"
[[package]]
name = "root_b"
version = "1.0.0"
dependencies = ["adler2"]

[[package]]
name = "adler2"
version = "2.0.1"
"#,
        )
        .unwrap();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        let art = artifact();

        let surface = LockfileWalker
            .walk_surface(&root, &art, Snapshot::new(1))
            .expect("walk_surface folds the shared identity, no error");

        // Two per-lockfile reports, each with its own 1 package-edge; the fold
        // is invisible to the truthful per-file counts.
        assert_eq!(surface.dependency_reports.len(), 2);
        for r in &surface.dependency_reports {
            assert_eq!(r.graph.packages_written, 2);
            assert_eq!(r.graph.edges_written, 1);
            assert_eq!(r.graph.edges_unresolved, 0);
        }

        // Shared adler2 folded to ONE deps.Package node; root_a + root_b stay.
        let pkg_names: Vec<&str> = surface
            .output
            .nodes
            .iter()
            .filter(|n| n.core.kind.as_str() == "deps.Package.cargo")
            .map(|n| n.core.name.as_str())
            .collect();
        assert_eq!(
            pkg_names.iter().filter(|n| **n == "adler2 2.0.1").count(),
            1,
            "shared adler2 2.0.1 folded to ONE node, got {pkg_names:?}"
        );
        assert_eq!(
            pkg_names.len(),
            3,
            "root_a, root_b, and one adler2 = 3 package nodes, got {pkg_names:?}"
        );

        // Both roots' distinct edges are KEPT (nothing over-deduped).
        assert_eq!(
            surface.output.edges.len(),
            2,
            "root_a->adler2 + root_b->adler2"
        );

        // The whole batch applies CLEAN through real SQLite — the reject that
        // broke self-ingest never fires.
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(art.clone()),
                evict_file_paths: Vec::new(),
                nodes: surface.output.nodes,
                edges: surface.output.edges,
            })
            .await
            .expect("multi-lockfile batch applies clean, no DuplicateBatchIdentity");

        let nodes: Vec<Node> = storage
            .nodes(NodeQuery {
                scope: Some(Scope::Artifact(art.clone())),
                ..Default::default()
            })
            .map(|r| r.expect("node"))
            .collect()
            .await;
        assert_eq!(
            nodes
                .iter()
                .filter(|n| n.core.name.as_str() == "adler2 2.0.1")
                .count(),
            1,
            "exactly one adler2 2.0.1 node at HEAD"
        );

        let edges: Vec<_> = storage
            .edges(EdgeQuery {
                scope: Some(Scope::Artifact(art.clone())),
                kinds: vec!["depends_on".into()],
                ..Default::default()
            })
            .map(|r| r.expect("edge"))
            .collect()
            .await;
        assert_eq!(edges.len(), 2, "both roots' depends_on edges landed");
    }

    /// A deps.Package node with `id`, `kind`, `name` — the shape the fold
    /// helpers key + compare on (real `Node` value, no mock).
    fn dep_node(art: &ArtifactRef, pkg: &str, ver: &str, name: &str) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(art)
                    .segment("deps-package")
                    .segment("cargo")
                    .segment(pkg)
                    .segment(ver)
                    .build(),
                scope: Scope::Artifact(art.clone()),
                kind: "deps.Package.cargo".into(),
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
        }
    }

    /// The conflict arm: two lockfiles produce the SAME node identity but
    /// DIFFERENT content — never silently pick one; fail loud naming BOTH
    /// lockfile paths (NO SILENT CAPS). Same-identity/same-content instead
    /// folds away, and a fresh identity is pushed.
    #[test]
    fn fold_node_conflicts_loud_naming_both_lockfiles_on_content_mismatch() {
        let art = artifact();
        let mut nodes = Vec::new();
        let mut origin = HashMap::new();

        // First occurrence from ./Cargo.lock is recorded + pushed.
        fold_node(
            &mut nodes,
            &mut origin,
            Utf8Path::new("Cargo.lock"),
            dep_node(&art, "adler2", "2.0.1", "adler2 2.0.1"),
        )
        .expect("first identity pushes");
        assert_eq!(nodes.len(), 1);

        // Identical re-occurrence from the nested lockfile folds away silently.
        fold_node(
            &mut nodes,
            &mut origin,
            Utf8Path::new("app/src-tauri/Cargo.lock"),
            dep_node(&art, "adler2", "2.0.1", "adler2 2.0.1"),
        )
        .expect("identical duplicate folds away");
        assert_eq!(nodes.len(), 1, "no second row for the same identity");

        // Same identity, DIFFERENT content (name) = real producer conflict.
        let err = fold_node(
            &mut nodes,
            &mut origin,
            Utf8Path::new("app/src-tauri/Cargo.lock"),
            dep_node(&art, "adler2", "2.0.1", "adler2 9.9.9-tampered"),
        )
        .expect_err("content mismatch on one identity must fail loud");
        match err {
            LockfileError::NodeIdentityConflict { first, second, .. } => {
                assert_eq!(first, "Cargo.lock");
                assert_eq!(second, "app/src-tauri/Cargo.lock");
            }
            other => panic!("expected NodeIdentityConflict, got {other:?}"),
        }
    }

    /// Edge fold is the SAME class: identical `depends_on` edges from two
    /// lockfiles fold to one; a same-identity/different-content edge fails loud
    /// naming both lockfiles.
    #[test]
    fn fold_edge_dedups_identical_and_conflicts_loud_on_content_mismatch() {
        use hylla_model::{ConfidenceTier, EdgeFamily};

        let art = artifact();
        let scope = Scope::Artifact(art.clone());
        let mk = |confidence: f32| Edge {
            from: dep_node(&art, "root_a", "1.0.0", "root_a 1.0.0").core.id,
            to: dep_node(&art, "adler2", "2.0.1", "adler2 2.0.1").core.id,
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("depends_on".into()),
            scope: scope.clone(),
            algo_provenance: "test@0".into(),
            confidence,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
        };
        let mut edges = Vec::new();
        let mut origin = HashMap::new();

        fold_edge(
            &mut edges,
            &mut origin,
            Utf8Path::new("Cargo.lock"),
            mk(1.0),
        )
        .expect("first edge pushes");
        fold_edge(
            &mut edges,
            &mut origin,
            Utf8Path::new("app/src-tauri/Cargo.lock"),
            mk(1.0),
        )
        .expect("identical edge folds away");
        assert_eq!(edges.len(), 1, "identical depends_on edge deduped");

        let err = fold_edge(
            &mut edges,
            &mut origin,
            Utf8Path::new("app/src-tauri/Cargo.lock"),
            mk(0.5),
        )
        .expect_err("same edge identity, different confidence must fail loud");
        match err {
            LockfileError::EdgeIdentityConflict { first, second, .. } => {
                assert_eq!(first, "Cargo.lock");
                assert_eq!(second, "app/src-tauri/Cargo.lock");
            }
            other => panic!("expected EdgeIdentityConflict, got {other:?}"),
        }
    }
}
