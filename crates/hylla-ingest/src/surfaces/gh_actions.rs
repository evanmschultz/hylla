//! GitHub Actions workflow surface: `.github/workflows/*.yml`/`*.yaml`.
//!
//! One of three narrow "surface" walkers — see [`SurfaceWalker`], the
//! contract shared with [`super::dockerfile::DockerfileWalker`] and
//! [`super::lockfile::LockfileWalker`] — that mint a single whole-file node
//! per matched file, independent of the main structural ingest walk in
//! [`crate::walker`]. CI workflow YAML is a build-surface artifact the
//! cross-surface vulnerability JOIN (Wave 5, SPEC "cross-surface JOIN") needs
//! a graph node for, not source with declarations of its own — so this
//! walker mints one flat `ci.Workflow` node per file rather than routing
//! through [`crate::builder::code::CodeBuilder`]'s decl-level containment
//! tree.

use std::fs;

use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{
    ArtifactRef, LocatorError, Node, NodeCore, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use thiserror::Error;

use crate::builder::BuildOutput;
use crate::source::SourceTree;
use crate::surfaces::locator::whole_file_locator;

/// Shared contract for the three build-surface walkers
/// ([`GhActionsWalker`], [`super::dockerfile::DockerfileWalker`],
/// [`super::lockfile::LockfileWalker`]): each scans a repo root for its own
/// narrow, literal file pattern and mints one whole-file node per match —
/// no containment tree, no registry-backed rename tracking, since these are
/// flat build-surface artifacts rather than decl-level source.
pub trait SurfaceWalker {
    /// The typed error this walker's [`SurfaceWalker::walk`] can raise.
    type Error: std::error::Error + Send + Sync + 'static;

    /// Walks `root` for this surface's files, minting one node per match
    /// scoped to `artifact` at `version`.
    fn walk(
        &self,
        root: &Utf8Path,
        artifact: &ArtifactRef,
        version: Snapshot,
    ) -> Result<BuildOutput, Self::Error>;

    /// [`SurfaceWalker::walk`] over an ingest's [`SourceTree`]: a git source
    /// matches the declared head's tracked paths and reads their blobs; a
    /// directory source walks the disk as [`SurfaceWalker::walk`] does.
    fn walk_source(
        &self,
        source: &SourceTree,
        artifact: &ArtifactRef,
        version: Snapshot,
    ) -> Result<BuildOutput, Self::Error>;
}

/// Errors building GitHub Actions workflow surface nodes.
#[derive(Debug, Error)]
pub enum GhActionsError {
    /// `.github/workflows` exists but could not be listed (permissions,
    /// vanished mid-walk) — surfaced rather than silently skipped, since a
    /// swallowed read error would silently drop workflow nodes with no
    /// trace.
    #[error("read dir {path}: {source}")]
    ReadDir {
        path: Utf8PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// A workflow file could not be read off disk.
    #[error("read {path}: {source}")]
    Read {
        path: Utf8PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// A workflow file's whole-file locator was internally inconsistent —
    /// would indicate a hashing/range bug, not bad input.
    #[error("locator for {path}: {source}")]
    Locator {
        path: Utf8PathBuf,
        #[source]
        source: LocatorError,
    },
    /// A yielded directory entry was not valid UTF-8, which every other
    /// Hylla path type (camino `Utf8Path`) cannot represent.
    #[error("non-UTF-8 path: {0}")]
    NonUtf8(std::path::PathBuf),
    /// A listed path was not under the walk root, so no root-relative id
    /// exists for it.
    #[error(transparent)]
    Root(crate::walker::WalkError),
}

/// True when `path` carries a workflow YAML extension (`.yml`/`.yaml`,
/// case-insensitive) and is not an env file (`.env.yml`, DL-408). The narrow
/// discriminator this walker uses to INCLUDE a file, shared verbatim with
/// [`crate::surfaces::classify::is_surface_owned`] so the main walk's EXCLUDE
/// decision cannot drift from this INCLUDE one. Both walks read by it, so it
/// is where the env bar holds for this surface.
pub(crate) fn is_workflow_file(path: &Utf8Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("yml") || ext.eq_ignore_ascii_case("yaml"))
        && !hylla_model::is_never_ingested(path)
}

/// Discovers `.github/workflows/*.yml`/`*.yaml` files under a repo root and
/// mints one `ci.Workflow` node per file.
#[derive(Debug, Default)]
pub struct GhActionsWalker;

impl SurfaceWalker for GhActionsWalker {
    type Error = GhActionsError;

    fn walk(
        &self,
        root: &Utf8Path,
        artifact: &ArtifactRef,
        version: Snapshot,
    ) -> Result<BuildOutput, GhActionsError> {
        let dir = root.join(".github").join("workflows");
        let mut out = BuildOutput::default();
        if !dir.is_dir() {
            // No workflows directory is an ordinary, common repo shape —
            // never an error, just zero surface nodes from this walker.
            return Ok(out);
        }

        let mut paths: Vec<Utf8PathBuf> = Vec::new();
        for entry in fs::read_dir(dir.as_std_path()).map_err(|source| GhActionsError::ReadDir {
            path: dir.clone(),
            source,
        })? {
            let entry = entry.map_err(|source| GhActionsError::ReadDir {
                path: dir.clone(),
                source,
            })?;
            if !entry.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            let path = Utf8PathBuf::from_path_buf(entry.path()).map_err(GhActionsError::NonUtf8)?;
            if is_workflow_file(&path) {
                paths.push(path);
            }
        }
        // Deterministic ingest order, matching `crate::walker::walk`'s own
        // sort-by-name convention.
        paths.sort();

        for path in paths {
            let src = fs::read(path.as_std_path()).map_err(|source| GhActionsError::Read {
                path: path.clone(),
                source,
            })?;
            let rel = crate::walker::root_relative(root, &path).map_err(GhActionsError::Root)?;
            out.nodes
                .push(workflow_node(artifact, version, &rel, &src)?);
        }

        Ok(out)
    }

    fn walk_source(
        &self,
        source: &SourceTree,
        artifact: &ArtifactRef,
        version: Snapshot,
    ) -> Result<BuildOutput, GhActionsError> {
        let Some(tracked) = source.tracked_files() else {
            return self.walk(source.root(), artifact, version);
        };
        let workflows = Utf8Path::new(".github/workflows");
        let paths: Vec<Utf8PathBuf> = tracked
            .filter(|path| path.parent() == Some(workflows) && is_workflow_file(path))
            .map(Utf8Path::to_path_buf)
            .collect();
        let mut out = BuildOutput::default();
        for rel in paths {
            let src = source.read(&rel).map_err(|source| GhActionsError::Read {
                path: rel.clone(),
                source,
            })?;
            out.nodes
                .push(workflow_node(artifact, version, &rel, &src)?);
        }
        Ok(out)
    }
}

/// The `ci.Workflow` node for the workflow at root-relative `rel`.
fn workflow_node(
    artifact: &ArtifactRef,
    version: Snapshot,
    rel: &Utf8Path,
    src: &[u8],
) -> Result<Node, GhActionsError> {
    let locator = whole_file_locator(rel, src).map_err(|source| GhActionsError::Locator {
        path: rel.to_owned(),
        source,
    })?;
    let name = rel.file_name().unwrap_or(rel.as_str());
    let id = NodeIdBuilder::new(artifact).segment(rel.as_str()).build();
    Ok(Node {
        core: NodeCore {
            id,
            scope: Scope::Artifact(artifact.clone()),
            kind: "ci.Workflow".into(),
            name: name.into(),
            locator: Some(locator),
            content: None,
            veracity: None,
            own_content_fingerprint: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(version),
        enrichment: None,
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use tempfile::TempDir;

    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/foo", "main").unwrap()
    }

    #[test]
    fn no_workflows_dir_yields_empty_output_not_an_error() {
        let dir = TempDir::new().unwrap();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        let out = GhActionsWalker
            .walk(&root, &artifact(), Snapshot::new(1))
            .expect("missing workflows dir is not an error");
        assert!(out.nodes.is_empty());
    }

    #[test]
    fn yaml_workflows_yield_ci_workflow_nodes_with_whole_file_locators() {
        let dir = TempDir::new().unwrap();
        let workflows = dir.path().join(".github/workflows");
        std::fs::create_dir_all(&workflows).unwrap();
        std::fs::write(workflows.join("ci.yml"), "name: ci\non: push\n").unwrap();
        std::fs::write(workflows.join("release.yaml"), "name: release\n").unwrap();
        std::fs::write(workflows.join("README.md"), "not a workflow").unwrap();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();

        let out = GhActionsWalker
            .walk(&root, &artifact(), Snapshot::new(1))
            .expect("walk workflows dir");

        assert_eq!(out.nodes.len(), 2);
        for node in &out.nodes {
            assert_eq!(node.core.kind.as_str(), "ci.Workflow");
            let locator = node.core.locator.as_ref().expect("workflow has a locator");
            assert_eq!(locator.start_byte, 0);
            locator.validate().expect("whole-file locator is valid");
        }
        let names: Vec<&str> = out.nodes.iter().map(|n| n.core.name.as_str()).collect();
        assert!(names.contains(&"ci.yml"));
        assert!(names.contains(&"release.yaml"));
    }

    /// A workflow-named env file is never read (DL-408). The directory listing
    /// shows dot files, so without the bar `.env.yml` would be minted with its
    /// bytes. The git walk reads by the same predicate.
    #[test]
    fn an_env_file_in_the_workflows_dir_is_never_read() {
        for path in [
            ".github/workflows/.env.yml",
            ".github/workflows/.ENV.production.yaml",
        ] {
            assert!(!is_workflow_file(Utf8Path::new(path)), "{path}");
        }
        assert!(is_workflow_file(Utf8Path::new(".github/workflows/ci.yml")));

        let dir = TempDir::new().unwrap();
        let workflows = dir.path().join(".github/workflows");
        std::fs::create_dir_all(&workflows).unwrap();
        std::fs::write(workflows.join("ci.yml"), "name: ci\n").unwrap();
        std::fs::write(workflows.join(".env.yml"), "API_KEY: secret\n").unwrap();
        std::fs::write(workflows.join(".env.local.yaml"), "API_KEY: secret\n").unwrap();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();

        let out = GhActionsWalker
            .walk(&root, &artifact(), Snapshot::new(1))
            .expect("walk workflows dir");
        let names: Vec<&str> = out.nodes.iter().map(|n| n.core.name.as_str()).collect();
        assert_eq!(names, ["ci.yml"]);
    }
}
