//! Dockerfile surface: matches the literal `Dockerfile` name plus the
//! `Dockerfile.<suffix>` / `<suffix>.Dockerfile` naming variants, anywhere
//! under a repo root — multi-stage/multi-target repos commonly keep more
//! than one. See [`super::gh_actions::SurfaceWalker`] for why this is a
//! separate flat walker rather than routing through the main structural
//! ingest walk in [`crate::walker`].

use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{
    ArtifactRef, LocatorError, Node, NodeCore, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use ignore::WalkBuilder;
use thiserror::Error;

use crate::builder::BuildOutput;
use crate::source::SourceTree;
use crate::surfaces::gh_actions::SurfaceWalker;
use crate::surfaces::locator::whole_file_locator;

/// Errors building Dockerfile surface nodes.
#[derive(Debug, Error)]
pub enum DockerfileError {
    /// The `ignore` crate failed reading a directory entry — surfaced
    /// rather than silently skipped (same rationale as
    /// [`crate::walker::WalkError::Ignore`]).
    #[error("walk error: {0}")]
    Walk(#[from] ignore::Error),
    /// A yielded path was not valid UTF-8.
    #[error("non-UTF-8 path: {0}")]
    NonUtf8(std::path::PathBuf),
    /// A yielded path was not under the walk root, so no root-relative id
    /// exists for it.
    #[error(transparent)]
    Root(crate::walker::WalkError),
    /// A Dockerfile could not be read off disk.
    #[error("read {path}: {source}")]
    Read {
        path: Utf8PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// A Dockerfile's whole-file locator was internally inconsistent.
    #[error("locator for {path}: {source}")]
    Locator {
        path: Utf8PathBuf,
        #[source]
        source: LocatorError,
    },
}

/// True when `name` matches a recognized Dockerfile naming convention:
/// exact `Dockerfile`, `Dockerfile.<suffix>` (e.g. `Dockerfile.prod`), or
/// `<suffix>.Dockerfile` (e.g. `frontend.Dockerfile`). Literal prefix/suffix
/// checks only — no glob/regex — matching the ingest skip-list's own
/// literal-only convention ([`crate::skiplist`]).
pub(crate) fn is_dockerfile_name(name: &str) -> bool {
    name == "Dockerfile" || name.starts_with("Dockerfile.") || name.ends_with(".Dockerfile")
}

/// Discovers Dockerfiles anywhere under a repo root and mints one
/// `build.Dockerfile` node per file.
#[derive(Debug, Default)]
pub struct DockerfileWalker;

impl SurfaceWalker for DockerfileWalker {
    type Error = DockerfileError;

    fn walk(
        &self,
        root: &Utf8Path,
        artifact: &ArtifactRef,
        version: Snapshot,
    ) -> Result<BuildOutput, DockerfileError> {
        let mut builder = WalkBuilder::new(root.as_std_path());
        builder.sort_by_file_name(|a, b| a.cmp(b));
        // Match `crate::walker::walk`'s own relaxation: fixture trees in
        // tests don't always sit inside a real `.git` repo.
        builder.require_git(false);
        // This walker's own doc claims "anywhere under a repo root" — a
        // Dockerfile behind a CI-generated-artifact or build-output
        // `.gitignore` rule is a plausible real-world shape, and honoring
        // ignore rules here would silently drop it with no error and no
        // reported truncation, violating the no-silent-caps rule. Disable
        // every ignore layer so the walk is exhaustive as documented.
        builder.git_ignore(false);
        builder.git_global(false);
        builder.git_exclude(false);
        builder.ignore(false);
        builder.parents(false);

        let mut out = BuildOutput::default();
        for entry in builder.build() {
            let entry = entry?;
            if !entry.file_type().is_some_and(|t| t.is_file()) {
                continue;
            }
            let path =
                Utf8PathBuf::from_path_buf(entry.into_path()).map_err(DockerfileError::NonUtf8)?;
            let Some(name) = path.file_name() else {
                continue;
            };
            if !is_dockerfile_name(name) {
                continue;
            }

            let src =
                std::fs::read(path.as_std_path()).map_err(|source| DockerfileError::Read {
                    path: path.clone(),
                    source,
                })?;
            let rel = crate::walker::root_relative(root, &path).map_err(DockerfileError::Root)?;
            out.nodes
                .push(dockerfile_node(artifact, version, &rel, &src)?);
        }

        Ok(out)
    }

    fn walk_source(
        &self,
        source: &SourceTree,
        artifact: &ArtifactRef,
        version: Snapshot,
    ) -> Result<BuildOutput, DockerfileError> {
        let Some(tracked) = source.tracked_files() else {
            return self.walk(source.root(), artifact, version);
        };
        let paths: Vec<Utf8PathBuf> = tracked
            .filter(|path| {
                !crate::walker::is_hidden(path) && path.file_name().is_some_and(is_dockerfile_name)
            })
            .map(Utf8Path::to_path_buf)
            .collect();
        let mut out = BuildOutput::default();
        for rel in paths {
            let src = source.read(&rel).map_err(|source| DockerfileError::Read {
                path: rel.clone(),
                source,
            })?;
            out.nodes
                .push(dockerfile_node(artifact, version, &rel, &src)?);
        }
        Ok(out)
    }
}

/// The `build.Dockerfile` node for the Dockerfile at root-relative `rel`.
fn dockerfile_node(
    artifact: &ArtifactRef,
    version: Snapshot,
    rel: &Utf8Path,
    src: &[u8],
) -> Result<Node, DockerfileError> {
    let locator = whole_file_locator(rel, src).map_err(|source| DockerfileError::Locator {
        path: rel.to_owned(),
        source,
    })?;
    let name = rel.file_name().unwrap_or(rel.as_str());
    let id = NodeIdBuilder::new(artifact).segment(rel.as_str()).build();
    Ok(Node {
        core: NodeCore {
            id,
            scope: Scope::Artifact(artifact.clone()),
            kind: "build.Dockerfile".into(),
            name: name.into(),
            locator: Some(locator),
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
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
    fn is_dockerfile_name_matches_exact_and_variant_forms() {
        assert!(is_dockerfile_name("Dockerfile"));
        assert!(is_dockerfile_name("Dockerfile.prod"));
        assert!(is_dockerfile_name("frontend.Dockerfile"));
        assert!(!is_dockerfile_name("docker-compose.yml"));
        assert!(!is_dockerfile_name("README.md"));
    }

    #[test]
    fn discovers_dockerfiles_nested_anywhere_in_the_tree() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("Dockerfile"), "FROM scratch\n").unwrap();
        std::fs::create_dir_all(dir.path().join("services/api")).unwrap();
        std::fs::write(
            dir.path().join("services/api/Dockerfile.prod"),
            "FROM rust:latest\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("notes.txt"), "not a dockerfile").unwrap();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();

        let out = DockerfileWalker
            .walk(&root, &artifact(), Snapshot::new(1))
            .expect("walk repo tree");

        assert_eq!(out.nodes.len(), 2);
        for node in &out.nodes {
            assert_eq!(node.core.kind.as_str(), "build.Dockerfile");
            let locator = node
                .core
                .locator
                .as_ref()
                .expect("dockerfile has a locator");
            locator.validate().expect("whole-file locator is valid");
        }
    }

    /// Regression: a build-output/CI-generated `.gitignore` rule covering a
    /// Dockerfile is a plausible real-world shape. If this walker honored
    /// `.gitignore` (as `ignore::WalkBuilder` does by default), the file
    /// would silently vanish with zero nodes and no error, contradicting
    /// this module's own "anywhere under a repo root" doc claim.
    #[test]
    fn discovers_gitignored_dockerfiles() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join(".gitignore"), "Dockerfile\n").unwrap();
        std::fs::write(dir.path().join("Dockerfile"), "FROM scratch\n").unwrap();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();

        let out = DockerfileWalker
            .walk(&root, &artifact(), Snapshot::new(1))
            .expect("walk repo tree");

        assert_eq!(
            out.nodes.len(),
            1,
            "gitignored Dockerfile must still be discovered"
        );
        assert_eq!(out.nodes[0].core.kind.as_str(), "build.Dockerfile");
    }
}
