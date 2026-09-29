//! One process's GDD write-ahead log, under a root every process on a data dir shares.
//!
//! Recovery reads every intent in a log as a crash. So a process may replay only a log whose
//! writer is gone, and one shared log cannot say which intents those are. Each process therefore
//! claims its own `session-<id>/` directory under the root and holds an exclusive lock on the
//! `lock` file inside it for its whole life. The OS drops that lock when the process ends, however
//! it ends, so a lock another process can take is the one proof that its owner is gone.
//!
//! A claimed directory is locked BEFORE it becomes visible under its `session-` name: it is built
//! as `staging-<id>/`, locked, then renamed. A process that is starting could otherwise take the
//! lock of a directory whose owner had made it but not yet locked it, and replay that owner's log.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use thiserror::Error;

const SESSION_PREFIX: &str = "session-";
const STAGING_PREFIX: &str = "staging-";
const LOCK_FILE: &str = "lock";

/// A WAL root that could not be claimed or scanned.
#[derive(Debug, Error)]
pub enum WalHomeError {
    /// A filesystem step failed.
    #[error("GDD write-ahead log: {op} {path:?}: {source}")]
    Io {
        /// The step that failed.
        op: &'static str,
        /// The path it acted on.
        path: PathBuf,
        /// The failure.
        #[source]
        source: io::Error,
    },
    /// A process's log directory has lost its lock file but still holds entries. Nothing can tell
    /// whether its owner is alive, so it is neither replayed nor removed.
    #[error(
        "GDD write-ahead log {path:?} has no lock file but is not empty; its owner cannot be \
         proven gone, so it was neither replayed nor removed"
    )]
    Unlocked {
        /// The directory.
        path: PathBuf,
    },
}

fn io_err(op: &'static str, path: &Path) -> impl FnOnce(io::Error) -> WalHomeError + use<> {
    let path = path.to_path_buf();
    move |source| WalHomeError::Io { op, path, source }
}

/// This process's own log directory, locked for as long as the value lives.
#[derive(Debug)]
pub struct WalHome {
    root: PathBuf,
    dir: PathBuf,
    // Held, never read: closing it is what tells other processes this log is theirs to replay.
    _lock: File,
}

/// A name no other claim on this host can hold: pids are unique among live processes, and the
/// counter separates claims one process makes.
fn claim_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(
        "{}-{nanos}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

impl WalHome {
    /// Claims a fresh, locked log directory under `root`, creating `root` if needed.
    ///
    /// # Errors
    /// [`WalHomeError::Io`] when a directory or the lock cannot be made.
    pub fn claim(root: impl Into<PathBuf>) -> Result<Self, WalHomeError> {
        let root = root.into();
        std::fs::create_dir_all(&root).map_err(io_err("create", &root))?;
        let id = claim_id();
        let staging = root.join(format!("{STAGING_PREFIX}{id}"));
        std::fs::create_dir(&staging).map_err(io_err("create", &staging))?;
        let lock_path = staging.join(LOCK_FILE);
        let lock = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock_path)
            .map_err(io_err("create", &lock_path))?;
        lock.try_lock().map_err(|e| WalHomeError::Io {
            op: "lock",
            path: lock_path.clone(),
            source: io::Error::from(e),
        })?;
        let dir = root.join(format!("{SESSION_PREFIX}{id}"));
        std::fs::rename(&staging, &dir).map_err(io_err("rename", &staging))?;
        // The rename must survive power loss: a log whose directory came back under its staging
        // name would never be replayed.
        File::open(&root)
            .and_then(|d| d.sync_all())
            .map_err(io_err("sync", &root))?;
        Ok(Self {
            root,
            dir,
            _lock: lock,
        })
    }

    /// The directory this process's intents go in.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The root every process on this data dir claims under.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Every other process's log whose owner is gone, each now locked by this process.
    ///
    /// A log whose lock is held by a live process is skipped. So is one another starting process
    /// took first, whether it vanished before its lock file was opened here or after.
    ///
    /// # Errors
    /// [`WalHomeError::Io`] on a scan or lock failure; [`WalHomeError::Unlocked`] for a log that
    /// lost its lock file but still holds entries.
    pub fn orphans(&self) -> Result<Vec<Orphan>, WalHomeError> {
        let entries = std::fs::read_dir(&self.root).map_err(io_err("read", &self.root))?;
        let mut out = Vec::new();
        for entry in entries {
            let entry = entry.map_err(io_err("read", &self.root))?;
            let dir = entry.path();
            let is_session = entry
                .file_name()
                .to_str()
                .is_some_and(|n| n.starts_with(SESSION_PREFIX));
            if !is_session || dir == self.dir {
                continue;
            }
            let lock_path = dir.join(LOCK_FILE);
            let lock = match File::open(&lock_path) {
                Ok(lock) => lock,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    // Another process is removing it, or one died between removing its lock and
                    // its directory. Either way it must be empty by now.
                    remove_empty(&dir)?;
                    continue;
                }
                Err(e) => return Err(io_err("open", &lock_path)(e)),
            };
            out.extend(take(dir, &lock_path, lock)?);
        }
        out.sort_by(|a, b| a.dir.cmp(&b.dir));
        Ok(out)
    }
}

/// `dir`'s log, locked through `lock` — a handle opened on its lock file — when its owner is gone.
///
/// The handle may have been opened just before another starting process, which had taken this
/// log, released it: release unlinks the lock file before letting go of its lock, so a lock taken
/// afterwards is on a file that no longer names the log, which is gone or someone else's. Only a
/// lock on the file the path still names proves the log is this process's to replay.
fn take(dir: PathBuf, lock_path: &Path, lock: File) -> Result<Option<Orphan>, WalHomeError> {
    use std::os::unix::fs::MetadataExt;

    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(None),
        Err(TryLockError::Error(e)) => return Err(io_err("lock", lock_path)(e)),
    }
    let held = lock.metadata().map_err(io_err("stat", lock_path))?;
    let named = match std::fs::metadata(lock_path) {
        Ok(named) => named,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_err("stat", lock_path)(e)),
    };
    if (held.dev(), held.ino()) != (named.dev(), named.ino()) {
        return Ok(None);
    }
    Ok(Some(Orphan { dir, _lock: lock }))
}

/// Removes a directory that must be empty. Gone already is fine; not empty is loud.
fn remove_empty(dir: &Path) -> Result<(), WalHomeError> {
    match std::fs::remove_dir(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => Err(WalHomeError::Unlocked {
            path: dir.to_path_buf(),
        }),
        Err(e) => Err(io_err("remove", dir)(e)),
    }
}

/// A dead process's log, locked by this process until [`Orphan::release`].
#[derive(Debug)]
pub struct Orphan {
    dir: PathBuf,
    // Held, never read: it keeps other starts off this log until release has finished with it.
    _lock: File,
}

impl Orphan {
    /// The directory to replay.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Removes the replayed log, or keeps it when it holds anything but its lock file.
    ///
    /// Recovery clears every intent it reads, so what is left was never Hylla's to read: a
    /// Finder `.DS_Store`, an AppleDouble `._*` file, or a file a newer build wrote. None of it
    /// is deleted. The lock file stays with it, because the lock is the only proof the owner is
    /// gone: a log without one reads as "owner may be alive" and every later start refuses it.
    ///
    /// # Errors
    /// [`WalHomeError::Io`] when the directory cannot be read or removed for any other reason.
    pub fn release(self) -> Result<Option<KeptLog>, WalHomeError> {
        if let Some(kept) = self.kept()? {
            return Ok(Some(kept));
        }
        let lock_path = self.dir.join(LOCK_FILE);
        match std::fs::remove_file(&lock_path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(io_err("remove", &lock_path)(e)),
        }
        match std::fs::remove_dir(&self.dir) {
            Ok(()) => Ok(None),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => {
                // The directory stays (a file may have landed after the check above), so the
                // lock file goes back first: a log must never be left without the proof its
                // owner is gone.
                OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(&lock_path)
                    .map_err(io_err("restore", &lock_path))?;
                if e.kind() != io::ErrorKind::DirectoryNotEmpty {
                    return Err(io_err("remove", &self.dir)(e));
                }
                // Empty again means the file came and went; the next start removes the log.
                self.kept()
            }
        }
    }

    /// The log as kept, when it holds anything besides its lock file.
    fn kept(&self) -> Result<Option<KeptLog>, WalHomeError> {
        let entries = std::fs::read_dir(&self.dir).map_err(io_err("read", &self.dir))?;
        let mut files = Vec::new();
        for entry in entries {
            let name = entry.map_err(io_err("read", &self.dir))?.file_name();
            if name != LOCK_FILE {
                files.push(name.to_string_lossy().into_owned());
            }
        }
        if files.is_empty() {
            return Ok(None);
        }
        files.sort();
        Ok(Some(KeptLog {
            dir: self.dir.clone(),
            files,
        }))
    }
}

/// A dead process's log that was replayed but kept, because it holds files this build does not
/// read. Every intent this build can read was replayed, and nothing was deleted. It is taken,
/// replayed and reported again at each start until someone deletes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptLog {
    /// The directory.
    pub dir: PathBuf,
    /// The names of the files that kept it, sorted.
    pub files: Vec<String>,
}

impl std::fmt::Display for KeptLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "an old GDD edit log was replayed but kept, because {} holds other files ({}). \
             Nothing was deleted. If those files are not yours, delete the folder to stop \
             this note.",
            self.dir.display(),
            self.files.join(", ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_claimed_dir_is_not_an_orphan_while_its_owner_lives() {
        let root = tempfile::tempdir().unwrap();
        let live = WalHome::claim(root.path()).unwrap();
        let starting = WalHome::claim(root.path()).unwrap();
        assert!(live.dir().starts_with(root.path()));
        assert_ne!(live.dir(), starting.dir());
        assert!(starting.orphans().unwrap().is_empty());
        assert!(live.orphans().unwrap().is_empty());
    }

    #[test]
    fn a_dropped_owners_dir_is_an_orphan_exactly_once() {
        let root = tempfile::tempdir().unwrap();
        let dead = WalHome::claim(root.path()).unwrap();
        let dead_dir = dead.dir().to_path_buf();
        drop(dead);
        let starting = WalHome::claim(root.path()).unwrap();
        let orphans = starting.orphans().unwrap();
        assert_eq!(
            orphans.iter().map(Orphan::dir).collect::<Vec<_>>(),
            vec![dead_dir.as_path()]
        );
        // Held by `starting`, so a third process sees nothing to take.
        let third = WalHome::claim(root.path()).unwrap();
        assert!(third.orphans().unwrap().is_empty());
        for orphan in orphans {
            assert_eq!(orphan.release().unwrap(), None);
        }
        assert!(!dead_dir.exists());
    }

    #[test]
    fn a_replayed_log_holding_a_stray_file_is_kept_with_its_lock_and_taken_again() {
        let root = tempfile::tempdir().unwrap();
        let dead = WalHome::claim(root.path()).unwrap();
        let dead_dir = dead.dir().to_path_buf();
        std::fs::write(dead_dir.join(".DS_Store"), b"").unwrap();
        drop(dead);

        let first = WalHome::claim(root.path()).unwrap();
        let [orphan] = <[Orphan; 1]>::try_from(first.orphans().unwrap()).unwrap();
        let kept = orphan
            .release()
            .unwrap()
            .expect("a stray file keeps the log");
        assert_eq!(kept.dir, dead_dir);
        assert_eq!(kept.files, vec![".DS_Store".to_owned()]);
        assert!(dead_dir.join(".DS_Store").is_file(), "nothing is deleted");
        assert!(dead_dir.join(LOCK_FILE).is_file(), "the lock stays");
        drop(first);

        let second = WalHome::claim(root.path()).unwrap();
        let orphans = second.orphans().unwrap();
        let dirs: Vec<_> = orphans.iter().map(Orphan::dir).collect();
        assert!(dirs.contains(&dead_dir.as_path()), "{dirs:?}");
        std::fs::remove_file(dead_dir.join(".DS_Store")).unwrap();
        for orphan in orphans {
            orphan.release().unwrap();
        }
        assert!(!dead_dir.exists(), "gone once the stray file is");
    }

    /// Two processes starting at once: one opens a gone owner's lock file just before the other,
    /// which took that log first, releases it. The lock that then comes free names no log.
    #[test]
    fn a_log_released_under_an_open_lock_handle_is_not_taken() {
        let root = tempfile::tempdir().unwrap();
        let dead = WalHome::claim(root.path()).unwrap();
        let dead_dir = dead.dir().to_path_buf();
        drop(dead);
        let lock_path = dead_dir.join(LOCK_FILE);
        let first = WalHome::claim(root.path()).unwrap();
        let [taken] = <[Orphan; 1]>::try_from(first.orphans().unwrap()).unwrap();

        let opened_first = File::open(&lock_path).unwrap();
        assert_eq!(taken.release().unwrap(), None);
        assert!(!dead_dir.exists(), "precondition: the log is gone");
        let late = take(dead_dir.clone(), &lock_path, opened_first).unwrap();
        assert!(late.is_none(), "a released log was taken again");
    }

    /// The same race when release had to keep the log and put a new lock file back: the lock
    /// that comes free is on the old file, and the log belongs to whoever locks the new one.
    #[test]
    fn a_log_whose_lock_file_was_replaced_is_not_taken_through_the_old_one() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join(format!("{SESSION_PREFIX}x"));
        std::fs::create_dir(&dir).unwrap();
        let lock_path = dir.join(LOCK_FILE);
        std::fs::write(&lock_path, b"").unwrap();
        let opened_first = File::open(&lock_path).unwrap();
        std::fs::remove_file(&lock_path).unwrap();
        std::fs::write(&lock_path, b"").unwrap();
        assert!(
            take(dir.clone(), &lock_path, opened_first)
                .unwrap()
                .is_none()
        );
        // Positive control: through the file the path names now, it is taken.
        let current = File::open(&lock_path).unwrap();
        assert!(take(dir, &lock_path, current).unwrap().is_some());
    }

    #[test]
    fn a_staging_dir_is_never_taken() {
        let root = tempfile::tempdir().unwrap();
        let staging = root.path().join(format!("{STAGING_PREFIX}x"));
        std::fs::create_dir(&staging).unwrap();
        std::fs::write(staging.join(LOCK_FILE), b"").unwrap();
        let starting = WalHome::claim(root.path()).unwrap();
        assert!(starting.orphans().unwrap().is_empty());
        assert!(staging.exists());
    }

    #[test]
    fn a_lockless_log_that_still_holds_entries_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join(format!("{SESSION_PREFIX}x"));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("bage-intent-00.wal"), b"").unwrap();
        let starting = WalHome::claim(root.path()).unwrap();
        let err = starting.orphans().unwrap_err();
        assert!(
            matches!(&err, WalHomeError::Unlocked { path } if *path == dir),
            "{err}"
        );
    }

    #[test]
    fn a_lockless_empty_log_is_swept() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join(format!("{SESSION_PREFIX}x"));
        std::fs::create_dir(&dir).unwrap();
        let starting = WalHome::claim(root.path()).unwrap();
        assert!(starting.orphans().unwrap().is_empty());
        assert!(!dir.exists());
    }
}
