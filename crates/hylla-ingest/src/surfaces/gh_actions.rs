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

use bage::hashing::{XxHasher, norm_hash, raw_hash};
use bage::region::hash_region;
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{
    ArtifactRef, HashHex, Locator, LocatorError, Node, NodeCore, NodeIdBuilder, Scope, Version,
    VersionWindow,
};
use thiserror::Error;

use crate::builder::BuildOutput;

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
        version: Version,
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
        version: Version,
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
            let is_yaml = path.extension().is_some_and(|ext| {
                ext.eq_ignore_ascii_case("yml") || ext.eq_ignore_ascii_case("yaml")
            });
            if is_yaml {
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
            let locator =
                whole_file_locator(&path, &src).map_err(|source| GhActionsError::Locator {
                    path: path.clone(),
                    source,
                })?;
            let name = path.file_name().unwrap_or(path.as_str());
            let id = NodeIdBuilder::new(artifact).segment(path.as_str()).build();
            out.nodes.push(Node {
                core: NodeCore {
                    id,
                    scope: Scope::Artifact(artifact.clone()),
                    kind: "ci.Workflow".into(),
                    name: name.into(),
                    locator: Some(locator),
                    content: None,
                },
                version: VersionWindow::open(version),
                enrichment: None,
            });
        }

        Ok(out)
    }
}

/// Builds a [`Locator`] spanning the entire file — `start_byte`/`start_line`
/// fixed at the origin, `end_*` derived from `src` itself — for surface
/// nodes that have no sub-file structure to anchor a narrower span to.
/// Duplicated (not shared) across the three surface walker modules: each is
/// self-contained and the helper is a handful of lines, so a shared home
/// would be speculative abstraction for two call sites' worth of reuse.
fn whole_file_locator(path: &Utf8Path, src: &[u8]) -> Result<Locator, LocatorError> {
    let hasher = XxHasher;
    // bage's XxHasher always emits a 16-char lowercase-hex xxh64 digest
    // (format!("{:016x}", ...)) — HashHex::parse cannot reject it, matching
    // the same internal invariant `crate::parser::FileParser` relies on.
    let raw = HashHex::parse(raw_hash(&hasher, src))
        .expect("bage XxHasher always emits a well-formed 16-char hex digest");
    let norm = HashHex::parse(norm_hash(&hasher, src))
        .expect("bage XxHasher always emits a well-formed 16-char hex digest");
    let region = HashHex::parse(hash_region(src, 0, src.len()))
        .expect("bage region_hash is always a well-formed 16-char hex digest");
    let end_line = src.iter().filter(|&&b| b == b'\n').count() as u32 + 1;
    let end_col = match src.iter().rposition(|&b| b == b'\n') {
        Some(i) => (src.len() - (i + 1)) as u32,
        None => src.len() as u32,
    };
    let locator = Locator {
        file_path: path.to_owned(),
        start_byte: 0,
        end_byte: src.len() as u64,
        start_line: 1,
        start_col: 0,
        end_line,
        end_col,
        region_hash: region,
        file_raw_hash: raw,
        file_norm_hash: norm,
    };
    locator.validate()?;
    Ok(locator)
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
            .walk(&root, &artifact(), Version::new(1))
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
            .walk(&root, &artifact(), Version::new(1))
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
}
