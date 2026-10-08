//! The throwaway tree an ingest's language servers are rooted at.
//!
//! A server WRITES into the tree it is rooted at: rust-analyzer runs
//! `cargo metadata` and `cargo check` at the manifest it finds and lands a
//! `Cargo.lock` plus a whole `target/` tree beside it. Rooted at the user's
//! checkout that dirties the repository ingest is reading, and the dirty-tree
//! guard — which is ratified and stays — then refuses the NEXT ingest of that
//! same repository. Redirecting the build directory is not enough: the
//! lockfile is written at the manifest and cargo has no flag that suppresses
//! it, so containment has to be the tree itself.
//!
//! So servers read a copy, and every byte they write lands under the declared
//! workspace root and is removed when the ingest ends.

use std::sync::atomic::{AtomicU64, Ordering};

use camino::{Utf8Path, Utf8PathBuf};
use thiserror::Error;

use crate::source::{SourceError, SourceTree};

/// A workspace could not be created, filled, or claimed.
#[derive(Debug, Error)]
pub enum WorkspaceError {
    /// The workspace directory could not be created under the declared root.
    #[error("create language-server workspace {path}: {source}")]
    Create {
        /// The path that could not be created.
        path: Utf8PathBuf,
        /// The OS refusal, verbatim.
        #[source]
        source: std::io::Error,
    },
    /// The source tree could not be copied into the workspace.
    #[error(transparent)]
    Fill(#[from] SourceError),
    /// A declared directory could not be linked from the checkout.
    #[error("link {from} into language-server workspace at {to}: {source}")]
    Link {
        /// The checkout's directory.
        from: Utf8PathBuf,
        /// Where the link was to go.
        to: Utf8PathBuf,
        /// The OS refusal, verbatim.
        #[source]
        source: std::io::Error,
    },
}

/// Links each of `names` from `checkout/rel` into `copy/rel` where the
/// checkout holds that directory and the copy does not, then descends into
/// every directory of the copy at `rel`, never into a linked one.
fn link_dirs(
    checkout: &Utf8Path,
    copy: &Utf8Path,
    rel: &Utf8Path,
    names: &[String],
) -> Result<(), WorkspaceError> {
    for name in names {
        let from = checkout.join(rel).join(name);
        let to = copy.join(rel).join(name);
        if from.is_dir() && std::fs::symlink_metadata(to.as_std_path()).is_err() {
            std::os::unix::fs::symlink(from.as_std_path(), to.as_std_path()).map_err(|source| {
                WorkspaceError::Link {
                    from: from.clone(),
                    to: to.clone(),
                    source,
                }
            })?;
        }
    }
    let Ok(entries) = std::fs::read_dir(copy.join(rel).as_std_path()) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if kind.is_dir() && !names.contains(&name) {
            link_dirs(checkout, copy, &rel.join(&name), names)?;
        }
    }
    Ok(())
}

/// Distinguishes the workspaces of concurrent ingests inside one process; the
/// process id distinguishes them across processes.
static NEXT: AtomicU64 = AtomicU64::new(0);

/// One ingest's server workspace, removed when it drops.
///
/// Drop rather than an explicit teardown call, because the sessions it backs
/// are closed on EVERY exit path including a failed handshake, and a cleanup
/// that has to be remembered on each of them is one that eventually is not.
#[derive(Debug)]
pub struct LspWorkspace {
    root: Utf8PathBuf,
    home: Utf8PathBuf,
}

impl LspWorkspace {
    /// Claims a fresh directory under `base` and fills it with `source`, and
    /// an empty sibling for the servers that declare a home of their own.
    ///
    /// The home sits beside the copy, never inside it: inside, a server would
    /// read whatever it caches there as part of the project.
    ///
    /// A leftover from a dead process of the same id is removed rather than
    /// refused: this is Hylla-owned scratch keyed to one ingest, so an
    /// existing one means a previous run died before its drop ran, and
    /// refusing forever after a crash would be a worse failure than reusing
    /// the name.
    ///
    /// # Errors
    /// [`WorkspaceError::Create`] when either directory cannot be claimed;
    /// [`WorkspaceError::Fill`] when the source cannot be copied into it.
    pub fn open(base: &Utf8Path, source: &SourceTree) -> Result<Self, WorkspaceError> {
        Self::open_linking(base, source, &[])
    }

    /// [`Self::open`], then, for a committed tree, links each directory named
    /// in `linked_dirs` from the checkout into the copy wherever the checkout
    /// holds one beside a directory the copy has.
    ///
    /// A committed tree carries no installed dependencies, so a server rooted
    /// at its copy could follow no package import; the checkout's own
    /// directories are linked, never copied, so what the server reads is what
    /// the project installed. A directory source is copied whole and needs no
    /// link.
    ///
    /// # Errors
    /// As [`Self::open`], and [`WorkspaceError::Link`] when a link cannot be
    /// made.
    pub fn open_linking(
        base: &Utf8Path,
        source: &SourceTree,
        linked_dirs: &[String],
    ) -> Result<Self, WorkspaceError> {
        let workspace = Self::open_copy(base, source)?;
        if source.is_committed_tree() && !linked_dirs.is_empty() {
            // Absolute, so each link resolves from wherever it sits.
            let checkout = std::fs::canonicalize(source.root().as_std_path())
                .and_then(|path| {
                    Utf8PathBuf::from_path_buf(path).map_err(|path| {
                        std::io::Error::other(format!("non-UTF-8 checkout {path:?}"))
                    })
                })
                .map_err(|source_error| WorkspaceError::Link {
                    from: source.root().to_owned(),
                    to: workspace.root.clone(),
                    source: source_error,
                })?;
            link_dirs(&checkout, &workspace.root, Utf8Path::new(""), linked_dirs)?;
        }
        Ok(workspace)
    }

    fn open_copy(base: &Utf8Path, source: &SourceTree) -> Result<Self, WorkspaceError> {
        let name = format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let root = base.join(&name);
        let home = base.join(format!("{name}.home"));
        for dir in [&root, &home] {
            let create_failed = |source: std::io::Error| WorkspaceError::Create {
                path: dir.clone(),
                source,
            };
            if dir.exists() {
                std::fs::remove_dir_all(dir.as_std_path()).map_err(create_failed)?;
            }
            std::fs::create_dir_all(dir.as_std_path()).map_err(create_failed)?;
        }
        let workspace = Self { root, home };
        source.materialize(&workspace.root)?;
        Ok(workspace)
    }

    /// The absolute root every server of this ingest is rooted at.
    pub fn root(&self) -> &Utf8Path {
        &self.root
    }

    /// The empty home directory of this ingest's servers that declare one.
    pub fn home(&self) -> &Utf8Path {
        &self.home
    }
}

impl Drop for LspWorkspace {
    fn drop(&mut self) {
        // Scratch whose only reader is the server that just exited: a removal
        // failure leaves recoverable bytes under the declared root and must
        // not mask the ingest's own outcome.
        for dir in [&self.root, &self.home] {
            if let Err(e) = std::fs::remove_dir_all(dir.as_std_path()) {
                tracing::warn!(
                    workspace = %dir,
                    error = %e,
                    "language-server workspace not removed"
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir_source(root: &Utf8Path) -> SourceTree {
        SourceTree::dir(root.to_owned())
    }

    fn utf8(dir: &tempfile::TempDir) -> Utf8PathBuf {
        Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 temp path")
    }

    #[test]
    fn workspace_holds_the_sources_and_leaves_the_original_alone() {
        let origin = tempfile::tempdir().expect("tempdir");
        let base = tempfile::tempdir().expect("tempdir");
        let origin_root = utf8(&origin);
        std::fs::create_dir_all(origin_root.join("src").as_std_path()).expect("src dir");
        std::fs::write(
            origin_root.join("src/lib.rs").as_std_path(),
            b"pub fn f() {}",
        )
        .expect("write source");

        let workspace =
            LspWorkspace::open(&utf8(&base), &dir_source(&origin_root)).expect("open workspace");

        assert_eq!(
            std::fs::read(workspace.root().join("src/lib.rs").as_std_path()).expect("copied file"),
            b"pub fn f() {}"
        );
        assert!(workspace.root().starts_with(utf8(&base)));
    }

    #[test]
    fn a_server_write_lands_in_the_workspace_and_never_in_the_source() {
        let origin = tempfile::tempdir().expect("tempdir");
        let base = tempfile::tempdir().expect("tempdir");
        let origin_root = utf8(&origin);
        std::fs::write(origin_root.join("Cargo.toml").as_std_path(), b"[package]")
            .expect("write manifest");

        let workspace =
            LspWorkspace::open(&utf8(&base), &dir_source(&origin_root)).expect("open workspace");
        std::fs::write(workspace.root().join("Cargo.lock").as_std_path(), b"lock")
            .expect("server write");

        assert!(
            !origin_root.join("Cargo.lock").exists(),
            "a write into the workspace reached the source tree"
        );
    }

    #[test]
    fn dropping_the_workspace_removes_everything_the_server_wrote() {
        let origin = tempfile::tempdir().expect("tempdir");
        let base = tempfile::tempdir().expect("tempdir");
        let origin_root = utf8(&origin);
        std::fs::write(origin_root.join("lib.rs").as_std_path(), b"fn f() {}").expect("write");

        let workspace =
            LspWorkspace::open(&utf8(&base), &dir_source(&origin_root)).expect("open workspace");
        let root = workspace.root().to_owned();
        let home = workspace.home().to_owned();
        std::fs::create_dir_all(root.join("target/debug").as_std_path()).expect("server build dir");
        std::fs::create_dir_all(home.join("Library/Caches").as_std_path()).expect("server cache");
        assert!(
            !home.starts_with(&root),
            "a home inside the copy would be read as project files"
        );
        drop(workspace);

        assert!(!root.exists(), "workspace {root} survived its ingest");
        assert!(!home.exists(), "server home {home} survived its ingest");
    }

    #[test]
    fn two_workspaces_under_one_base_never_share_a_directory() {
        let origin = tempfile::tempdir().expect("tempdir");
        let base = tempfile::tempdir().expect("tempdir");
        let origin_root = utf8(&origin);
        std::fs::write(origin_root.join("lib.rs").as_std_path(), b"fn f() {}").expect("write");
        let base_root = utf8(&base);

        let first = LspWorkspace::open(&base_root, &dir_source(&origin_root)).expect("first");
        let second = LspWorkspace::open(&base_root, &dir_source(&origin_root)).expect("second");

        assert_ne!(first.root(), second.root());
    }

    /// A committed tree's copy holds the checkout's own `node_modules`, at
    /// every depth the checkout has one, linked rather than copied, so a
    /// server reading the copy follows package imports exactly as installed;
    /// a directory the declaration does not name stays out.
    #[test]
    fn declared_dirs_are_linked_from_the_checkout_into_a_committed_copy() {
        let origin = tempfile::tempdir().expect("tempdir");
        let base = tempfile::tempdir().expect("tempdir");
        let root = utf8(&origin);
        for (path, body) in [
            ("web/app.ts", "export const a = 1;\n"),
            (".gitignore", "node_modules/\ntarget/\n"),
            ("web/node_modules/react/index.d.ts", "export {};\n"),
            ("node_modules/left-pad/index.js", "module.exports = 1;\n"),
            ("target/debug/junk", "x"),
        ] {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().expect("parent").as_std_path()).expect("dirs");
            std::fs::write(path.as_std_path(), body).expect("write");
        }
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(root.as_std_path())
                .output()
                .expect("git");
            assert!(out.status.success(), "{args:?}: {out:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["add", "."]);
        git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "init",
        ]);
        let source = SourceTree::open(&root, "main").expect("git source");
        assert!(source.is_committed_tree());

        let control = LspWorkspace::open(&utf8(&base), &source).expect("open");
        assert!(
            !control.root().join("web/node_modules").exists(),
            "the control: an untracked directory is in no committed copy"
        );
        let workspace =
            LspWorkspace::open_linking(&utf8(&base), &source, &["node_modules".to_owned()])
                .expect("open linking");
        for linked in ["web/node_modules", "node_modules"] {
            let at = workspace.root().join(linked);
            assert!(
                std::fs::symlink_metadata(at.as_std_path())
                    .expect("linked")
                    .file_type()
                    .is_symlink(),
                "{linked} is a link, never a copy"
            );
        }
        assert!(
            workspace
                .root()
                .join("web/node_modules/react/index.d.ts")
                .is_file()
        );
        assert!(
            !workspace.root().join("target").exists(),
            "an undeclared directory stays out"
        );
    }

    #[test]
    fn git_state_is_not_copied_into_the_workspace() {
        let origin = tempfile::tempdir().expect("tempdir");
        let base = tempfile::tempdir().expect("tempdir");
        let origin_root = utf8(&origin);
        std::fs::create_dir_all(origin_root.join(".git").as_std_path()).expect("git dir");
        std::fs::write(origin_root.join(".git/HEAD").as_std_path(), b"ref: x").expect("write head");
        std::fs::write(origin_root.join("lib.rs").as_std_path(), b"fn f() {}").expect("write");

        let workspace =
            LspWorkspace::open(&utf8(&base), &dir_source(&origin_root)).expect("open workspace");

        assert!(workspace.root().join("lib.rs").exists());
        assert!(!workspace.root().join(".git").exists());
    }
}
