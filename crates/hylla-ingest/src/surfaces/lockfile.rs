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
}

/// Discovers `Cargo.lock`/`package-lock.json`/`pnpm-lock.yaml` files
/// anywhere under a repo root and mints one `build.Lockfile.<Ecosystem>`
/// node per file.
#[derive(Debug, Default)]
pub struct LockfileWalker;

impl SurfaceWalker for LockfileWalker {
    type Error = LockfileError;

    fn walk(
        &self,
        root: &Utf8Path,
        artifact: &ArtifactRef,
        version: Version,
    ) -> Result<BuildOutput, LockfileError> {
        let mut builder = WalkBuilder::new(root.as_std_path());
        builder.sort_by_file_name(|a, b| a.cmp(b));
        builder.require_git(false);
        // This walker's entire reason to exist is reading files the main
        // structural walk deliberately skips as noise (see module doc) — a
        // lockfile is exactly the kind of artifact Cargo's own guidance
        // tells library authors to `.gitignore` (and CI-generated npm/pnpm
        // lockfiles are commonly gitignored too). Honoring `.gitignore`/
        // `.ignore`/global-excludes here would silently produce zero nodes
        // for such a repo with no error and no reported truncation,
        // violating the no-silent-caps rule and defeating the Wave 5
        // cross-surface vuln-JOIN this walker feeds. Disable every ignore
        // layer so "anywhere under a repo root" is actually honored.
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
            let locator =
                whole_file_locator(&path, &src).map_err(|source| LockfileError::Locator {
                    path: path.clone(),
                    source,
                })?;
            let id = NodeIdBuilder::new(artifact).segment(path.as_str()).build();
            out.nodes.push(Node {
                core: NodeCore {
                    id,
                    scope: Scope::Artifact(artifact.clone()),
                    kind: format!("build.Lockfile.{ecosystem}").into(),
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
            .walk(&root, &artifact(), Version::new(1))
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
            .walk(&root, &artifact(), Version::new(1))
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
}
