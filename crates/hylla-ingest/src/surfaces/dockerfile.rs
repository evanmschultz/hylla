//! Dockerfile surface: matches the literal `Dockerfile` name plus the
//! `Dockerfile.<suffix>` / `<suffix>.Dockerfile` naming variants, anywhere
//! under a repo root — multi-stage/multi-target repos commonly keep more
//! than one. See [`super::gh_actions::SurfaceWalker`] for why this is a
//! separate flat walker rather than routing through the main structural
//! ingest walk in [`crate::walker`].

use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{
    ArtifactRef, AxisWindows, IngestPosition, LocatorError, Node, NodeCore, NodeIdBuilder, Scope,
    Snapshot, SnapshotWindow, TemporalError,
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
    /// Independent row clocks must be valid before the surface is read.
    #[error(transparent)]
    Temporal(#[from] TemporalError),
    /// The `ignore` crate failed reading a directory entry — surfaced
    /// rather than silently skipped (same rationale as
    /// [`crate::walker::WalkError::Ignore`]).
    #[error("walk error: {0}")]
    Walk(#[from] ignore::Error),
    /// A yielded path was not valid UTF-8.
    #[error("non-UTF-8 path: {0}")]
    NonUtf8(std::path::PathBuf),
    /// The walk root is a file, or a yielded path was not under it, so no
    /// root-relative id exists for it.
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
///
/// An env file is never one (`Dockerfile.env`, `.env.Dockerfile`): this is
/// the one name check both walks read by, so it is where the env bar holds
/// for this surface (DL-408).
pub(crate) fn is_dockerfile_name(name: &str) -> bool {
    (name == "Dockerfile" || name.starts_with("Dockerfile.") || name.ends_with(".Dockerfile"))
        && !hylla_model::is_never_ingested(Utf8Path::new(name))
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
        position: IngestPosition,
    ) -> Result<BuildOutput, DockerfileError> {
        position.validate()?;
        crate::walker::refuse_file_root(root).map_err(DockerfileError::Root)?;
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
                .push(dockerfile_node(artifact, version, position, &rel, &src)?);
        }

        Ok(out)
    }

    fn walk_source(
        &self,
        source: &SourceTree,
        artifact: &ArtifactRef,
        version: Snapshot,
        position: IngestPosition,
    ) -> Result<BuildOutput, DockerfileError> {
        position.validate()?;
        let Some(tracked) = source.tracked_files() else {
            return self.walk(source.root(), artifact, version, position);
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
                .push(dockerfile_node(artifact, version, position, &rel, &src)?);
        }
        Ok(out)
    }
}

/// The `build.Dockerfile` node for the Dockerfile at root-relative `rel`.
fn dockerfile_node(
    artifact: &ArtifactRef,
    version: Snapshot,
    position: IngestPosition,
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
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(version),
        axes: AxisWindows::open(position)?,
        enrichment: None,
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use tempfile::TempDir;

    use super::*;

    fn position() -> IngestPosition {
        IngestPosition {
            release: hylla_model::ReleasePosition {
                scheme: hylla_model::ReleaseAxisScheme::SemverBitpack,
                value: 4 << 42,
                draft: false,
            },
            git: Some(103),
            snapshot: hylla_model::IngestCount::try_from(1).unwrap(),
        }
    }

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

    /// An env file named like a Dockerfile is read by neither walk: not off
    /// disk, and not from a git source's tracked blobs (DL-408).
    #[test]
    fn an_env_file_named_like_a_dockerfile_is_never_read() {
        for name in ["Dockerfile.env", "Dockerfile.ENV", ".env.Dockerfile"] {
            assert!(!is_dockerfile_name(name), "{name}");
        }
        let files = [
            ("Dockerfile.prod", "FROM scratch\n"),
            ("Dockerfile.env", "ENV API_KEY=secret\n"),
        ];
        let (_dir, root) = crate::source::tests::repo_with(&files, &files);
        let read = |out: BuildOutput| -> Vec<String> {
            out.nodes
                .iter()
                .map(|n| n.core.locator.as_ref().unwrap().file_path.to_string())
                .collect()
        };
        let disk = DockerfileWalker
            .walk(&root, &artifact(), Snapshot::new(1), position())
            .expect("walk disk");
        assert_eq!(read(disk), ["Dockerfile.prod", "src/Dockerfile.prod"]);
        let source = SourceTree::open(&root, "main").expect("open");
        assert!(source.tracked_files().is_some(), "a git source");
        let tracked = DockerfileWalker
            .walk_source(&source, &artifact(), Snapshot::new(1), position())
            .expect("walk git source");
        assert_eq!(read(tracked), ["Dockerfile.prod", "src/Dockerfile.prod"]);
    }

    /// Every env spelling is left unread by both walks, and a file root is
    /// refused before anything is read (DL-408). Env files on disk are made
    /// unreadable, so any attempt to read one fails the walk: the positive
    /// control shows an unreadable Dockerfile does exactly that.
    #[cfg(unix)]
    #[test]
    fn every_env_file_is_refused_on_both_walks_and_as_the_root() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        // No two names differ only by case: on a case-insensitive disk they
        // would be one file.
        let env_named_like_dockerfiles = [
            "Dockerfile.env",
            "Dockerfile.prod.ENV",
            "Dockerfile.stage.Env",
            ".env.Dockerfile",
            ".ENV.LOCAL.Dockerfile",
            ".env.example.Dockerfile",
        ];
        let other_env_files = [".env", ".Env.Local", "prod.env", "APP.ENV", ".env.example"];
        let unreadable = |path: &Utf8Path| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o000)).unwrap();
        };
        let paths = |out: BuildOutput| -> Vec<String> {
            out.nodes
                .iter()
                .map(|n| n.core.locator.as_ref().unwrap().file_path.to_string())
                .collect()
        };

        let dir = TempDir::new().unwrap();
        let top = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        let root = top.join("repo");
        std::fs::create_dir_all(root.join("svc")).unwrap();
        std::fs::write(root.join("Dockerfile"), "FROM scratch\n").unwrap();
        for name in env_named_like_dockerfiles.iter().chain(&other_env_files) {
            for at in [root.join(name), root.join("svc").join(name)] {
                std::fs::write(&at, "API_KEY=secret\n").unwrap();
                unreadable(&at);
            }
        }
        symlink("../.Env.Local", root.join("svc/Dockerfile")).unwrap();

        let disk = DockerfileWalker
            .walk(&root, &artifact(), Snapshot::new(1), position())
            .expect("no env file is read");
        assert_eq!(paths(disk), ["Dockerfile"]);

        let control = root.join("svc/Dockerfile.prod");
        std::fs::write(&control, "FROM scratch\n").unwrap();
        unreadable(&control);
        let err = DockerfileWalker
            .walk(&root, &artifact(), Snapshot::new(1), position())
            .expect_err("an unreadable Dockerfile fails the walk");
        assert!(
            matches!(&err, DockerfileError::Read { path, .. } if *path == control),
            "{err:?}"
        );

        let env_target = top.join(".env.production");
        std::fs::write(&env_target, "API_KEY=secret\n").unwrap();
        let linked = top.join("linked");
        std::fs::create_dir_all(&linked).unwrap();
        symlink(&env_target, linked.join("Dockerfile")).unwrap();
        for file_root in [
            linked.join("Dockerfile"),
            root.join(".env"),
            root.join("Dockerfile.env"),
            root.join("Dockerfile"),
        ] {
            let err = DockerfileWalker
                .walk(&file_root, &artifact(), Snapshot::new(1), position())
                .expect_err("a file root is refused");
            assert!(
                matches!(
                    &err,
                    DockerfileError::Root(crate::walker::WalkError::RootNotADirectory { root })
                        if *root == file_root
                ),
                "{file_root}: {err:?}"
            );
        }

        let mut committed: Vec<(&str, &str)> = vec![("Dockerfile", "FROM scratch\n")];
        for name in env_named_like_dockerfiles.iter().chain(&other_env_files) {
            committed.push((name, "API_KEY=secret\n"));
        }
        let (_repo, git_root) = crate::source::tests::repo_with(&committed, &committed);
        let source = SourceTree::open(&git_root, "main").expect("open");
        assert!(source.tracked_files().is_some(), "a git source");
        let tracked = DockerfileWalker
            .walk_source(&source, &artifact(), Snapshot::new(1), position())
            .expect("walk git source");
        assert_eq!(paths(tracked), ["Dockerfile", "src/Dockerfile"]);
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
            .walk(&root, &artifact(), Snapshot::new(1), position())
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
            .walk(&root, &artifact(), Snapshot::new(1), position())
            .expect("walk repo tree");

        assert_eq!(
            out.nodes.len(),
            1,
            "gitignored Dockerfile must still be discovered"
        );
        assert_eq!(out.nodes[0].core.kind.as_str(), "build.Dockerfile");
    }
}
