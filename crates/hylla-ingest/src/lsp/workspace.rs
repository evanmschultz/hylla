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
//! workspace root.
//!
//! A copy keyed to one repository and branch stays between ingests, at the
//! same path, with its build directories beside it: a server that builds the
//! project to answer (rust-analyzer runs every build script and proc macro)
//! keys that build to the copy's path and its files' times, so a copy made
//! fresh each time rebuilds from nothing. Each ingest rewrites only the files
//! its branch changed. A copy with no key is removed when its session ends.

use std::collections::BTreeSet;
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
    /// Another session, in this process or another, holds the keyed copy.
    #[error(
        "language-server workspace {path} is held by another ingest of the same repository and \
         branch; wait for it to finish"
    )]
    Held {
        /// The keyed directory.
        path: Utf8PathBuf,
    },
    /// The record of what an earlier sync wrote could not be read or written.
    #[error("language-server workspace record {path}: {cause}")]
    Record {
        /// The record file.
        path: Utf8PathBuf,
        /// The cause, verbatim.
        cause: String,
    },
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

/// The paths an earlier sync of a keyed copy wrote; empty when there was none.
fn read_record(path: &Utf8Path) -> Result<BTreeSet<Utf8PathBuf>, WorkspaceError> {
    let failed = |cause: String| WorkspaceError::Record {
        path: path.to_owned(),
        cause,
    };
    match std::fs::read(path.as_std_path()) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| failed(e.to_string())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeSet::new()),
        Err(e) => Err(failed(e.to_string())),
    }
}

/// Records the paths a sync wrote, through a sibling file renamed into place
/// so a killed write never leaves a record that names half the tree.
fn write_record(path: &Utf8Path, paths: &BTreeSet<Utf8PathBuf>) -> Result<(), WorkspaceError> {
    let failed = |cause: String| WorkspaceError::Record {
        path: path.to_owned(),
        cause,
    };
    let bytes = serde_json::to_vec(paths).map_err(|e| failed(e.to_string()))?;
    let partial = path.with_extension("json.partial");
    std::fs::write(partial.as_std_path(), bytes).map_err(|e| failed(e.to_string()))?;
    std::fs::rename(partial.as_std_path(), path.as_std_path()).map_err(|e| failed(e.to_string()))
}

/// Distinguishes the workspaces of concurrent ingests inside one process; the
/// process id distinguishes them across processes.
static NEXT: AtomicU64 = AtomicU64::new(0);

/// One ingest's server workspace. A fresh copy is removed when it drops; a
/// keyed copy stays, so the next ingest of the same key finds it, and only its
/// home goes.
///
/// Drop rather than an explicit teardown call, because the sessions it backs
/// are closed on EVERY exit path including a failed handshake, and a cleanup
/// that has to be remembered on each of them is one that eventually is not.
#[derive(Debug)]
pub struct LspWorkspace {
    root: Utf8PathBuf,
    home: Utf8PathBuf,
    /// The keyed directory and the lock held on it; `None` for a fresh copy.
    keyed: Option<Keyed>,
}

#[derive(Debug)]
struct Keyed {
    dir: Utf8PathBuf,
    /// Held for the copy's whole life: the OS releases it when the file
    /// closes, so a killed process never strands it.
    _lock: std::fs::File,
    /// What the last sync changed, for a server kept warm to be told.
    sync: crate::source::SyncReport,
}

impl LspWorkspace {
    /// The keyed copy of `source` under `base/key`: the same place every
    /// time, brought to the checked-out head by writing only what changed (see
    /// [`SourceTree::sync_into`]), then the directories in `linked_dirs`
    /// linked as [`Self::open_linking`] does. Its home is made fresh.
    ///
    /// Held by one copy at a time, across processes: a server keeps reading
    /// the tree for as long as it runs, so a second ingest rewriting it would
    /// change the bytes under the first one's answers.
    ///
    /// A directory source has no head to sync to and gets a fresh copy, as
    /// [`Self::open_linking`] makes; only its build directories are keyed.
    ///
    /// # Errors
    /// [`WorkspaceError::Held`] while another copy holds the key;
    /// [`WorkspaceError::Create`], [`WorkspaceError::Record`],
    /// [`WorkspaceError::Fill`] and [`WorkspaceError::Link`] as named.
    pub fn open_keyed(
        base: &Utf8Path,
        key: &str,
        source: &SourceTree,
        linked_dirs: &[String],
    ) -> Result<Self, WorkspaceError> {
        let dir = base.join(key);
        let create_failed = |path: &Utf8Path| {
            let path = path.to_owned();
            move |source: std::io::Error| WorkspaceError::Create { path, source }
        };
        std::fs::create_dir_all(dir.as_std_path()).map_err(create_failed(&dir))?;
        let lock_path = dir.join("lock");
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(lock_path.as_std_path())
            .map_err(create_failed(&lock_path))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => {
                return Err(WorkspaceError::Held { path: dir });
            }
            Err(std::fs::TryLockError::Error(e)) => return Err(create_failed(&lock_path)(e)),
        }
        let home = dir.join("home");
        if home.exists() {
            std::fs::remove_dir_all(home.as_std_path()).map_err(create_failed(&home))?;
        }
        std::fs::create_dir_all(home.as_std_path()).map_err(create_failed(&home))?;
        let record = dir.join("synced.json");
        let previous = read_record(&record)?;
        let tree = dir.join("tree");
        std::fs::create_dir_all(tree.as_std_path()).map_err(create_failed(&tree))?;
        let Some(synced) = source.sync_into(&tree, &previous) else {
            // A directory source: a fresh copy, keyed build dirs beside it.
            let mut fresh = Self::open_linking(&dir, source, linked_dirs)?;
            fresh.keyed = Some(Keyed {
                dir,
                _lock: lock,
                sync: crate::source::SyncReport::default(),
            });
            return Ok(fresh);
        };
        let synced = synced?;
        write_record(&record, &synced.paths)?;
        let workspace = Self {
            root: tree,
            home,
            keyed: Some(Keyed {
                dir,
                _lock: lock,
                sync: synced,
            }),
        };
        workspace.link(source, linked_dirs)?;
        Ok(workspace)
    }

    /// The lasting build directory `name` of this copy's key, beside its tree
    /// and never inside it; for a fresh copy, beside it in its base. Not
    /// created here: the server that builds into it does that.
    #[must_use]
    pub fn build_dir(&self, name: &str) -> Utf8PathBuf {
        match &self.keyed {
            Some(keyed) => keyed.dir.join("build").join(name),
            None => self
                .root
                .parent()
                .unwrap_or(&self.root)
                .join(format!("{}.build", self.root.file_name().unwrap_or("copy")))
                .join(name),
        }
    }

    /// Brings a keyed copy, still held, to `source`'s head, as
    /// [`Self::open_keyed`] does on opening; `None` for a copy that is not a
    /// keyed committed tree, which cannot follow a head.
    ///
    /// # Errors
    /// [`WorkspaceError::Record`] and [`WorkspaceError::Fill`] as named.
    pub fn resync(
        &mut self,
        source: &SourceTree,
    ) -> Option<Result<&crate::source::SyncReport, WorkspaceError>> {
        let keyed = self.keyed.as_mut()?;
        if self.root != keyed.dir.join("tree") {
            return None;
        }
        let record = keyed.dir.join("synced.json");
        let synced = (|| -> Result<crate::source::SyncReport, WorkspaceError> {
            let previous = read_record(&record)?;
            let Some(synced) = source.sync_into(&self.root, &previous) else {
                return Err(WorkspaceError::Record {
                    path: record.clone(),
                    cause: "a directory source has no head for the copy to follow".to_owned(),
                });
            };
            let synced = synced?;
            write_record(&record, &synced.paths)?;
            Ok(synced)
        })();
        Some(synced.map(|synced| {
            keyed.sync = synced;
            &keyed.sync
        }))
    }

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
        workspace.link(source, linked_dirs)?;
        Ok(workspace)
    }

    /// For a committed tree, links each of `linked_dirs` from the checkout
    /// into the copy; see [`Self::open_linking`].
    fn link(&self, source: &SourceTree, linked_dirs: &[String]) -> Result<(), WorkspaceError> {
        if !source.is_committed_tree() || linked_dirs.is_empty() {
            return Ok(());
        }
        // Absolute, so each link resolves from wherever it sits.
        let checkout = std::fs::canonicalize(source.root().as_std_path())
            .and_then(|path| {
                Utf8PathBuf::from_path_buf(path)
                    .map_err(|path| std::io::Error::other(format!("non-UTF-8 checkout {path:?}")))
            })
            .map_err(|source_error| WorkspaceError::Link {
                from: source.root().to_owned(),
                to: self.root.clone(),
                source: source_error,
            })?;
        link_dirs(&checkout, &self.root, Utf8Path::new(""), linked_dirs)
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
        let workspace = Self {
            root,
            home,
            keyed: None,
        };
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
        // not mask the ingest's own outcome. A keyed tree is the next
        // ingest's starting point and stays; its lock goes with `keyed`.
        let kept = self
            .keyed
            .as_ref()
            .is_some_and(|keyed| self.root == keyed.dir.join("tree"));
        let removed = if kept {
            vec![&self.home]
        } else {
            vec![&self.root, &self.home]
        };
        for dir in removed {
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

    /// A repo on `main` holding `files`, committed and checked out.
    fn committed(files: &[(&str, &str)]) -> (tempfile::TempDir, Utf8PathBuf) {
        let origin = tempfile::tempdir().expect("tempdir");
        let root = utf8(&origin);
        for (path, body) in files {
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
        git(&["add", "-A"]);
        git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "c",
        ]);
        (origin, root)
    }

    fn commit_all(root: &Utf8Path) {
        for args in [
            &["add", "-A"][..],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-qm",
                "next",
            ],
        ] {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(root.as_std_path())
                .output()
                .expect("git");
            assert!(out.status.success(), "{args:?}: {out:?}");
        }
    }

    fn mtime(path: &Utf8Path) -> std::time::SystemTime {
        std::fs::metadata(path.as_std_path())
            .expect("meta")
            .modified()
            .expect("mtime")
    }

    /// A keyed copy lives at the same path every time and survives its
    /// session, so a build keyed to that path stays fresh: a file the branch
    /// did not change keeps its bytes AND its mtime, a changed one is
    /// rewritten, a file the branch deleted goes, and what a server wrote
    /// beside the tracked files is left alone.
    #[test]
    fn a_keyed_copy_is_reused_and_only_what_the_branch_changed_is_rewritten() {
        let (_origin, root) = committed(&[("a.rs", "a\n"), ("b.rs", "b\n"), ("gone.rs", "g\n")]);
        let base = tempfile::tempdir().expect("tempdir");
        let first = LspWorkspace::open_keyed(
            &utf8(&base),
            "art-main",
            &SourceTree::open(&root, "main").expect("source"),
            &[],
        )
        .expect("open keyed");
        let tree = first.root().to_owned();
        std::fs::write(tree.join("server-wrote.txt").as_std_path(), "x").expect("server write");
        let a_mtime = mtime(&tree.join("a.rs"));
        drop(first);
        assert!(
            tree.join("a.rs").is_file(),
            "a keyed copy outlives its session"
        );

        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(root.join("b.rs").as_std_path(), "b changed\n").expect("edit");
        std::fs::remove_file(root.join("gone.rs").as_std_path()).expect("delete");
        std::fs::write(root.join("new.rs").as_std_path(), "n\n").expect("add");
        commit_all(&root);
        let second = LspWorkspace::open_keyed(
            &utf8(&base),
            "art-main",
            &SourceTree::open(&root, "main").expect("source"),
            &[],
        )
        .expect("reopen keyed");
        assert_eq!(second.root(), tree, "the same key is the same place");
        assert_eq!(
            mtime(&tree.join("a.rs")),
            a_mtime,
            "an unchanged file was rewritten"
        );
        let read = |p: &str| std::fs::read_to_string(tree.join(p).as_std_path()).ok();
        assert_eq!(read("b.rs").as_deref(), Some("b changed\n"));
        assert_eq!(read("new.rs").as_deref(), Some("n\n"));
        assert_eq!(read("gone.rs"), None, "a file the branch deleted stayed");
        assert_eq!(read("server-wrote.txt").as_deref(), Some("x"));
    }

    /// One keyed copy serves one session at a time, across processes too: a
    /// second open while the first is held refuses rather than rewriting the
    /// tree a running server reads.
    #[test]
    fn a_held_keyed_copy_refuses_a_second_open() {
        let (_origin, root) = committed(&[("a.rs", "a\n")]);
        let base = tempfile::tempdir().expect("tempdir");
        let source = SourceTree::open(&root, "main").expect("source");
        let held = LspWorkspace::open_keyed(&utf8(&base), "k", &source, &[]).expect("first");
        let err = LspWorkspace::open_keyed(&utf8(&base), "k", &source, &[])
            .expect_err("held by the first");
        assert!(matches!(err, WorkspaceError::Held { .. }), "{err:?}");
        drop(held);
        LspWorkspace::open_keyed(&utf8(&base), "k", &source, &[]).expect("free again");
    }

    /// A keyed copy's build directories sit beside the tree, never inside
    /// it, and outlive the session with it.
    #[test]
    fn a_keyed_copy_names_a_lasting_build_dir_outside_its_tree() {
        let (_origin, root) = committed(&[("a.rs", "a\n")]);
        let base = tempfile::tempdir().expect("tempdir");
        let source = SourceTree::open(&root, "main").expect("source");
        let workspace = LspWorkspace::open_keyed(&utf8(&base), "k", &source, &[]).expect("open");
        let build = workspace.build_dir("rust-0");
        assert!(!build.starts_with(workspace.root()), "{build}");
        assert!(build.starts_with(utf8(&base)), "{build}");
        assert_eq!(
            build,
            LspWorkspace::open_keyed(&utf8(&base), "k2", &source, &[])
                .expect("other key")
                .build_dir("rust-0")
                .as_str()
                .replace("/k2/", "/k/"),
            "one build dir per key and name"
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
