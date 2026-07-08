//! Dockerfile surface: matches the literal `Dockerfile` name plus the
//! `Dockerfile.<suffix>` / `<suffix>.Dockerfile` naming variants, anywhere
//! under a repo root — multi-stage/multi-target repos commonly keep more
//! than one. See [`super::gh_actions::SurfaceWalker`] for why this is a
//! separate flat walker rather than routing through the main structural
//! ingest walk in [`crate::walker`].

use bage::hashing::{XxHasher, norm_hash, raw_hash};
use bage::region::hash_region;
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{
    ArtifactRef, HashHex, Locator, LocatorError, Node, NodeCore, NodeIdBuilder, Scope, Version,
    VersionWindow,
};
use ignore::WalkBuilder;
use thiserror::Error;

use crate::builder::BuildOutput;
use crate::surfaces::gh_actions::SurfaceWalker;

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
fn is_dockerfile_name(name: &str) -> bool {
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
        version: Version,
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
            let locator =
                whole_file_locator(&path, &src).map_err(|source| DockerfileError::Locator {
                    path: path.clone(),
                    source,
                })?;
            let id = NodeIdBuilder::new(artifact).segment(path.as_str()).build();
            out.nodes.push(Node {
                core: NodeCore {
                    id,
                    scope: Scope::Artifact(artifact.clone()),
                    kind: "build.Dockerfile".into(),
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

/// Builds a [`Locator`] spanning the entire file — see
/// [`super::gh_actions::whole_file_locator`]'s doc for why this small helper
/// is deliberately duplicated per surface-walker module rather than shared.
fn whole_file_locator(path: &Utf8Path, src: &[u8]) -> Result<Locator, LocatorError> {
    let hasher = XxHasher;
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
            .walk(&root, &artifact(), Version::new(1))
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
            .walk(&root, &artifact(), Version::new(1))
            .expect("walk repo tree");

        assert_eq!(
            out.nodes.len(),
            1,
            "gitignored Dockerfile must still be discovered"
        );
        assert_eq!(out.nodes[0].core.kind.as_str(), "build.Dockerfile");
    }
}
