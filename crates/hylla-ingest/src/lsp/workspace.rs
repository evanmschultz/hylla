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
