//! A point-in-time lock observation, never a claim or a process-liveness guess.

use std::path::Path;

/// Lock state at the query instant. It grants no right to claim a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HolderObservation {
    Free,
    Held,
    Unknown(HolderUnknown),
}

/// Why the observer cannot attribute a lock state to the requested name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HolderUnknown {
    InvalidName,
    UnsupportedPlatform,
    Missing,
    NotRegular,
    IdentityChanged,
    Io {
        operation: &'static str,
        code: Option<i32>,
    },
}

impl HolderObservation {
    /// Queue evidence keeps uncertainty rather than treating a failed read as absence.
    pub fn evidence(self) -> crate::Observed<crate::HolderStatus> {
        match self {
            Self::Free => crate::Observed::Known(crate::HolderStatus::Absent),
            Self::Held => crate::Observed::Known(crate::HolderStatus::Present),
            Self::Unknown(_) => crate::Observed::Unknown,
        }
    }
}

/// Observe an existing board-name lock without acquiring, releasing or writing it.
/// Missing files remain unknown. Holder JSON is not evidence of a lock.
///
/// A successful answer is only a point-in-time observation, not a lease.
pub fn observe_board_holder(dir: &Path, name: &str) -> HolderObservation {
    if !hylla_config::is_board_name(name) {
        return HolderObservation::Unknown(HolderUnknown::InvalidName);
    }
    #[cfg(target_os = "macos")]
    {
        observe_macos(dir, name).unwrap_or_else(HolderObservation::Unknown)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = dir;
        HolderObservation::Unknown(HolderUnknown::UnsupportedPlatform)
    }
}

/// Observe a session that goes by several names. A serve claims the name it
/// resolved when it started, so one started before an alias still holds the old
/// name's lock while the new name's lock sits free: Held on any name is Held, and
/// Free needs every name that can hold a lock to be free.
///
/// A name with no lock file, or one no serve could take, says nothing either way.
/// Any other unreadable name leaves the answer Unknown, since that name may be
/// the held one.
pub fn observe_session_holder(dir: &Path, names: &[String]) -> HolderObservation {
    let mut free = false;
    let mut unreadable = None;
    for name in names {
        match observe_board_holder(dir, name) {
            HolderObservation::Held => return HolderObservation::Held,
            HolderObservation::Free => free = true,
            HolderObservation::Unknown(HolderUnknown::Missing | HolderUnknown::InvalidName) => {}
            HolderObservation::Unknown(why) => unreadable = Some(why),
        }
    }
    match unreadable {
        Some(why) => HolderObservation::Unknown(why),
        None if free => HolderObservation::Free,
        None => HolderObservation::Unknown(HolderUnknown::Missing),
    }
}

/// Whether a new holder may take a name now, read for every spelling of it at one moment.
///
/// It is stricter than [`observe_session_holder`], which serves the board's delivery: only a
/// lock proven free, or a lock file absent from a folder proven to be the one opened, admits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admission {
    /// No spelling's lock is held: each is free, has no lock file, or is no board name, which
    /// no serve can claim.
    Admitted,
    /// A live process holds the lock of one spelling.
    Held {
        /// The spelling whose lock is held.
        name: String,
    },
    /// Not proven free, so not admitted.
    NotAdmitted {
        /// The spelling whose lock could not be read; `None` when the folder could not be
        /// opened and verified, or the platform gives no answer.
        name: Option<String>,
        /// Why.
        why: HolderUnknown,
    },
}

/// Reads whether `names`, every spelling of one name, may be taken now in `dir`, the board
/// sessions folder. Creates, takes and writes nothing.
///
/// The folder is opened and verified once, and each lock file is looked up relative to that
/// open folder, so a folder swapped in meanwhile is never read. A spelling that is no board name
/// is skipped: the claim refuses such a name, so no serve holds its lock. A held lock on any
/// spelling is [`Admission::Held`]. Otherwise an unreadable lock, an absent or unverifiable
/// folder, or a platform with no answer is [`Admission::NotAdmitted`].
pub fn admission_read(dir: &Path, names: &[String]) -> Admission {
    #[cfg(target_os = "macos")]
    {
        admission_macos(dir, names)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (dir, names);
        Admission::NotAdmitted {
            name: None,
            why: HolderUnknown::UnsupportedPlatform,
        }
    }
}

/// What a send reads of one name's locks, each spelling in turn through one opened folder: a
/// new message is refused only when a lock file was there and none was held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameLock {
    /// A live process holds the lock of one spelling.
    Held,
    /// A lock file was observed and none of the checked spellings was observed held. It
    /// says nothing of who made the file.
    Free,
    /// No spelling has a lock file, in a folder verified to be the one opened, or the folder
    /// does not exist because no serve has ever claimed a name here: nothing proves a serve
    /// ever took the name.
    NoLockFile,
    /// Not answered: the folder cannot be opened or verified, a lock cannot be read, or the
    /// platform gives no answer.
    Unread(HolderUnknown),
}

/// Reads [`NameLock`] for `names`, every spelling of one name, in `dir`, the board sessions
/// folder. Creates, takes and writes nothing.
///
/// It reads as [`admission_read`] does, through one opened folder checked again after the
/// reads, so a folder swapped in meanwhile is never read; it also tells a free lock file from
/// none. A spelling that is no board name is skipped. A folder that is not there reads as
/// [`NameLock::NoLockFile`]: the first claim makes it, so its absence means nobody holds any
/// name. Every other failure to open it, a symlink or a file in its place included, reads as
/// [`NameLock::Unread`].
pub fn name_lock_read(dir: &Path, names: &[String]) -> NameLock {
    #[cfg(target_os = "macos")]
    {
        name_lock_checked(dir, names, || {})
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (dir, names);
        NameLock::Unread(HolderUnknown::UnsupportedPlatform)
    }
}

#[cfg(target_os = "macos")]
fn observe_macos(dir: &Path, name: &str) -> Result<HolderObservation, HolderUnknown> {
    use lock_read::{Folder, Leaf};
    match Folder::open(dir)?.leaf(dir, name)? {
        Leaf::Absent => Err(HolderUnknown::Missing),
        Leaf::Free => Ok(HolderObservation::Free),
        Leaf::Held => Ok(HolderObservation::Held),
    }
}

#[cfg(target_os = "macos")]
fn admission_macos(dir: &Path, names: &[String]) -> Admission {
    admission_checked(dir, names, || {})
}

/// [`admission_macos`], running `before_check` once every lock file is read and before the
/// folder is checked again, so a test can change the folder there.
#[cfg(target_os = "macos")]
fn admission_checked(dir: &Path, names: &[String], before_check: impl FnOnce()) -> Admission {
    match spellings_checked(dir, names, before_check) {
        Checked::Held(name) => Admission::Held { name: name.clone() },
        Checked::Clear { .. } => Admission::Admitted,
        // A new holder is admitted only through a folder proven to be the one opened.
        Checked::NoFolder => Admission::NotAdmitted {
            name: None,
            why: HolderUnknown::Missing,
        },
        Checked::Unread(name, why) => Admission::NotAdmitted {
            name: name.cloned(),
            why,
        },
    }
}

/// [`name_lock_read`] on macOS, running `before_check` as [`admission_checked`] does.
#[cfg(target_os = "macos")]
fn name_lock_checked(dir: &Path, names: &[String], before_check: impl FnOnce()) -> NameLock {
    match spellings_checked(dir, names, before_check) {
        Checked::Held(_) => NameLock::Held,
        Checked::Clear { lock_file: true } => NameLock::Free,
        Checked::Clear { lock_file: false } | Checked::NoFolder => NameLock::NoLockFile,
        Checked::Unread(_, why) => NameLock::Unread(why),
    }
}

/// What one read of every spelling's lock, through one verified folder, found.
#[cfg(target_os = "macos")]
enum Checked<'a> {
    /// The spelling whose lock is held.
    Held(&'a String),
    /// No lock held, in a folder checked again after the reads; `lock_file` says whether any
    /// spelling had a lock file.
    Clear { lock_file: bool },
    /// The folder, or a folder above it, does not exist: no lock was ever taken there.
    NoFolder,
    /// The spelling whose lock could not be read, `None` for the folder, and why.
    Unread(Option<&'a String>, HolderUnknown),
}

#[cfg(target_os = "macos")]
fn spellings_checked<'a>(
    dir: &Path,
    names: &'a [String],
    before_check: impl FnOnce(),
) -> Checked<'a> {
    use lock_read::{Folder, Leaf};
    let folder = match Folder::open(dir) {
        Ok(folder) => folder,
        Err(HolderUnknown::Missing) => return Checked::NoFolder,
        Err(why) => return Checked::Unread(None, why),
    };
    let mut unreadable = None;
    let mut lock_file = false;
    for name in names.iter().filter(|n| hylla_config::is_board_name(n)) {
        match folder.leaf(dir, name) {
            Ok(Leaf::Held) => return Checked::Held(name),
            Ok(Leaf::Free) => lock_file = true,
            Ok(Leaf::Absent) => {}
            Err(why) => {
                if unreadable.is_none() {
                    unreadable = Some((name, why));
                }
            }
        }
    }
    if let Some((name, why)) = unreadable {
        return Checked::Unread(Some(name), why);
    }
    before_check();
    // An absent or free lock file says nothing of a folder that was swapped after it was opened.
    match folder.check(dir) {
        Ok(()) => Checked::Clear { lock_file },
        Err(why) => Checked::Unread(None, why),
    }
}

/// The lock reads both observers share: one anchored folder, and each lock file read relative
/// to it.
#[cfg(target_os = "macos")]
mod lock_read {
    use std::ffi::CString;
    use std::fs::{File, Metadata, OpenOptions};
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::path::Path;

    use super::HolderUnknown;

    fn io(operation: &'static str, error: std::io::Error) -> HolderUnknown {
        if error.kind() == std::io::ErrorKind::NotFound {
            HolderUnknown::Missing
        } else {
            HolderUnknown::Io {
                operation,
                code: error.raw_os_error(),
            }
        }
    }

    fn same(left: &Metadata, right: &Metadata) -> bool {
        left.dev() == right.dev() && left.ino() == right.ino()
    }

    /// What one lock file says.
    pub(super) enum Leaf {
        /// The folder holds no lock file of this name.
        Absent,
        /// No process holds the lock.
        Free,
        /// A live process holds the lock.
        Held,
    }

    /// The board sessions folder, open, with the identity it had when opened.
    pub(super) struct Folder {
        file: File,
        identity: Metadata,
    }

    impl Folder {
        /// Opens `dir` without following a symlink in its place.
        pub(super) fn open(dir: &Path) -> Result<Self, HolderUnknown> {
            // An anchored directory descriptor prevents a replacement parent redirecting openat.
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(dir)
                .map_err(|e| io("open directory", e))?;
            let identity = file.metadata().map_err(|e| io("stat directory", e))?;
            Ok(Self { file, identity })
        }

        /// Whether `dir` still names the folder that was opened.
        pub(super) fn check(&self, dir: &Path) -> Result<(), HolderUnknown> {
            let current = std::fs::symlink_metadata(dir).map_err(|e| io("check directory", e))?;
            if !current.is_dir() || !same(&self.identity, &current) {
                return Err(HolderUnknown::IdentityChanged);
            }
            Ok(())
        }

        /// Reads `name`'s lock file in this folder without taking, releasing or writing it.
        pub(super) fn leaf(&self, dir: &Path, name: &str) -> Result<Leaf, HolderUnknown> {
            let leaf =
                CString::new(format!("{name}.lock")).map_err(|_| HolderUnknown::InvalidName)?;
            // SAFETY: the folder is live, leaf is NUL-terminated, and no creation flag is given.
            let fd = unsafe {
                libc::openat(
                    self.file.as_raw_fd(),
                    leaf.as_ptr(),
                    libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK,
                )
            };
            if fd < 0 {
                let error = std::io::Error::last_os_error();
                if error.kind() == std::io::ErrorKind::NotFound {
                    return Ok(Leaf::Absent);
                }
                return Err(io("open lock", error));
            }
            // SAFETY: successful openat returned a new descriptor, owned here exactly once.
            let file = unsafe { File::from_raw_fd(fd) };
            let identity = file.metadata().map_err(|e| io("stat lock", e))?;
            if !identity.is_file() {
                return Err(HolderUnknown::NotRegular);
            }
            let check_identity = || -> Result<(), HolderUnknown> {
                self.check(dir)?;
                // SAFETY: zero is a valid initial stat buffer; both pointers remain live.
                let mut current: libc::stat = unsafe { std::mem::zeroed() };
                // SAFETY: fstatat only fills current and does not follow a substituted symlink.
                if unsafe {
                    libc::fstatat(
                        self.file.as_raw_fd(),
                        leaf.as_ptr(),
                        &mut current,
                        libc::AT_SYMLINK_NOFOLLOW,
                    )
                } != 0
                {
                    return Err(io("check lock", std::io::Error::last_os_error()));
                }
                if current.st_dev as u64 != identity.dev()
                    || current.st_ino != identity.ino()
                    || current.st_mode & libc::S_IFMT != libc::S_IFREG
                    || current.st_nlink == 0
                {
                    return Err(HolderUnknown::IdentityChanged);
                }
                Ok(())
            };
            check_identity()?;
            // SAFETY: flock is a plain C record; all query fields are explicitly set below.
            let mut query: libc::flock = unsafe { std::mem::zeroed() };
            query.l_type = libc::F_WRLCK as _;
            query.l_whence = libc::SEEK_SET as _;
            query.l_start = 0;
            query.l_len = 0;
            // SAFETY: F_GETLK reads lock state into a live record; it cannot take or unlock a lock.
            if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETLK, &mut query) } == -1 {
                return Err(io("query lock", std::io::Error::last_os_error()));
            }
            check_identity()?;
            Ok(if query.l_type == libc::F_UNLCK as libc::c_short {
                Leaf::Free
            } else {
                Leaf::Held
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_names_never_touch_the_directory() {
        let root = tempfile::tempdir().expect("owned root");
        let missing = root.path().join("not-created");
        for name in ["", "../orch", "a/b", "UPPER", "a\0b"] {
            assert_eq!(
                observe_board_holder(&missing, name),
                HolderObservation::Unknown(HolderUnknown::InvalidName)
            );
        }
        assert!(!missing.exists());
        assert_eq!(std::fs::read_dir(root.path()).expect("entries").count(), 0);
    }

    #[test]
    fn unknown_evidence_is_not_absence() {
        assert!(matches!(
            HolderObservation::Unknown(HolderUnknown::Missing).evidence(),
            crate::Observed::Unknown
        ));
        assert!(matches!(
            HolderObservation::Free.evidence(),
            crate::Observed::Known(crate::HolderStatus::Absent)
        ));
        assert!(matches!(
            HolderObservation::Held.evidence(),
            crate::Observed::Known(crate::HolderStatus::Present)
        ));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn other_platforms_are_explicitly_unknown() {
        let root = tempfile::tempdir().expect("owned root");
        assert_eq!(
            observe_board_holder(root.path(), "orch"),
            HolderObservation::Unknown(HolderUnknown::UnsupportedPlatform)
        );
        assert_eq!(
            observe_session_holder(root.path(), &["orch".to_owned()]),
            HolderObservation::Unknown(HolderUnknown::UnsupportedPlatform)
        );
        assert_eq!(
            admission_read(root.path(), &["orch".to_owned()]),
            Admission::NotAdmitted {
                name: None,
                why: HolderUnknown::UnsupportedPlatform
            }
        );
        assert_eq!(
            name_lock_read(root.path(), &["orch".to_owned()]),
            NameLock::Unread(HolderUnknown::UnsupportedPlatform)
        );
        assert_eq!(std::fs::read_dir(root.path()).expect("entries").count(), 0);
    }

    #[test]
    fn a_session_with_no_name_to_read_is_unknown() {
        let root = tempfile::tempdir().expect("owned root");
        assert!(matches!(
            observe_session_holder(root.path(), &[]),
            HolderObservation::Unknown(_)
        ));
        assert!(matches!(
            observe_session_holder(root.path(), &["UPPER".to_owned()]),
            HolderObservation::Unknown(_)
        ));
    }

    #[cfg(target_os = "macos")]
    mod macos {
        use super::*;
        use std::fs::{File, OpenOptions, TryLockError};
        use std::io::{BufRead, BufReader, Write};
        use std::process::{Child, ChildStdin, Command, Stdio};
        use std::time::Duration;

        fn contender(dir: &Path) -> File {
            OpenOptions::new()
                .read(true)
                .write(true)
                .open(dir.join("orch.lock"))
                .expect("independent open")
        }

        fn unchanged(dir: &Path, expected: HolderObservation) {
            let path = dir.join("orch.lock");
            let bytes = std::fs::read(&path).expect("before bytes");
            let entries = std::fs::read_dir(dir)
                .expect("before entries")
                .map(|e| e.expect("entry").file_name())
                .collect::<Vec<_>>();
            use std::os::unix::fs::MetadataExt;
            let before = std::fs::metadata(&path).expect("before metadata");
            for _ in 0..3 {
                assert_eq!(observe_board_holder(dir, "orch"), expected);
            }
            let after = std::fs::metadata(&path).expect("after metadata");
            assert_eq!(
                (
                    before.dev(),
                    before.ino(),
                    before.len(),
                    before.mtime(),
                    before.mtime_nsec()
                ),
                (
                    after.dev(),
                    after.ino(),
                    after.len(),
                    after.mtime(),
                    after.mtime_nsec()
                )
            );
            assert_eq!(std::fs::read(&path).expect("after bytes"), bytes);
            assert_eq!(
                std::fs::read_dir(dir)
                    .expect("after entries")
                    .map(|e| e.expect("entry").file_name())
                    .collect::<Vec<_>>(),
                entries
            );
        }

        /// Held on any name is held, whichever name it is; free needs them all.
        /// A name with no lock file gives way to one that has a lock.
        #[test]
        fn a_session_is_held_on_any_of_its_names() {
            let dir = tempfile::tempdir().expect("owned root");
            let names = ["b-new".to_owned(), "b-old".to_owned()];
            assert_eq!(
                observe_session_holder(dir.path(), &names),
                HolderObservation::Unknown(HolderUnknown::Missing),
                "neither was ever claimed"
            );
            std::fs::write(dir.path().join("b-new.lock"), b"").expect("fixture");
            assert_eq!(
                observe_session_holder(dir.path(), &names),
                HolderObservation::Free,
                "the old name never held a lock"
            );
            let old = hylla_settings::claim_board_name(dir.path(), "b-old").expect("old name");
            assert_eq!(
                observe_session_holder(dir.path(), &names),
                HolderObservation::Held,
                "the new name's free lock says nothing of the old name's session"
            );
            drop(old);
            assert_eq!(
                observe_session_holder(dir.path(), &names),
                HolderObservation::Free
            );
            let new = hylla_settings::claim_board_name(dir.path(), "b-new").expect("new name");
            assert_eq!(
                observe_session_holder(dir.path(), &names),
                HolderObservation::Held
            );
            drop(new);
        }

        /// A claim, however brief, refuses a serve starting at that moment and
        /// leaves no trace in the file, so only a contender racing the reads can
        /// see one. The contender here is refused only by a lock some reader took.
        #[test]
        fn a_contender_is_never_refused_while_a_name_is_observed() {
            use std::sync::Arc;
            use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
            const READS: u64 = 5_000;
            let dir = tempfile::tempdir().expect("owned root");
            std::fs::write(dir.path().join("orch.lock"), b"").expect("fixture");
            let path = dir.path().to_owned();
            let done = Arc::new(AtomicBool::new(false));
            let reads = Arc::new(AtomicU64::new(0));
            let observer = std::thread::spawn({
                let done = Arc::clone(&done);
                let reads = Arc::clone(&reads);
                move || {
                    while !done.load(Ordering::Relaxed) {
                        assert!(!matches!(
                            observe_board_holder(&path, "orch"),
                            HolderObservation::Unknown(_)
                        ));
                        reads.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
            let mut refused = 0_u32;
            while reads.load(Ordering::Relaxed) < READS && !observer.is_finished() {
                match contender(dir.path()).try_lock() {
                    Ok(()) => {}
                    Err(TryLockError::WouldBlock) => refused += 1,
                    Err(other) => panic!("{other:?}"),
                }
            }
            done.store(true, Ordering::Relaxed);
            observer.join().expect("observer");
            assert!(reads.load(Ordering::Relaxed) >= READS, "the race ran");
            assert_eq!(refused, 0, "an observation took the lock");
        }

        #[test]
        fn free_and_stale_json_are_free_without_taking_a_lock() {
            let dir = tempfile::tempdir().expect("owned root");
            for bytes in [
                b"".as_slice(),
                b"malformed",
                br#"{"pid":1,"started_at":"old","cwd":"fixture"}"#,
            ] {
                std::fs::write(dir.path().join("orch.lock"), bytes).expect("fixture");
                unchanged(dir.path(), HolderObservation::Free);
                contender(dir.path())
                    .try_lock()
                    .expect("observer did not claim");
            }
        }

        #[test]
        fn same_process_production_holder_survives_independent_observation() {
            let dir = tempfile::tempdir().expect("owned root");
            let holder =
                hylla_settings::claim_board_name(dir.path(), "orch").expect("production holder");
            for bytes in [b"".as_slice(), b"malformed"] {
                std::fs::write(dir.path().join("orch.lock"), bytes)
                    .expect("untrusted fixture bytes");
                unchanged(dir.path(), HolderObservation::Held);
                assert!(matches!(
                    contender(dir.path()).try_lock(),
                    Err(TryLockError::WouldBlock)
                ));
            }
            drop(holder);
            unchanged(dir.path(), HolderObservation::Free);
            contender(dir.path())
                .try_lock()
                .expect("released by owner only");
        }

        #[test]
        fn missing_paths_are_unknown_and_not_created() {
            let dir = tempfile::tempdir().expect("owned root");
            assert_eq!(
                observe_board_holder(dir.path(), "orch"),
                HolderObservation::Unknown(HolderUnknown::Missing)
            );
            let missing = dir.path().join("missing");
            assert_eq!(
                observe_board_holder(&missing, "orch"),
                HolderObservation::Unknown(HolderUnknown::Missing)
            );
            assert_eq!(std::fs::read_dir(dir.path()).expect("entries").count(), 0);
        }

        #[test]
        fn symlinks_and_nonregular_files_are_unknown() {
            let dir = tempfile::tempdir().expect("owned root");
            let target = dir.path().join("target");
            std::fs::write(&target, b"fixture").expect("target");
            std::os::unix::fs::symlink(&target, dir.path().join("orch.lock")).expect("symlink");
            assert!(matches!(
                observe_board_holder(dir.path(), "orch"),
                HolderObservation::Unknown(_)
            ));
            assert_eq!(std::fs::read(target).expect("target bytes"), b"fixture");
            let other = tempfile::tempdir().expect("owned root");
            std::fs::create_dir(other.path().join("orch.lock")).expect("directory fixture");
            assert_eq!(
                observe_board_holder(other.path(), "orch"),
                HolderObservation::Unknown(HolderUnknown::NotRegular)
            );
        }

        fn spellings(names: &[&str]) -> Vec<String> {
            names.iter().map(|n| (*n).to_owned()).collect()
        }

        fn entries(dir: &Path) -> Vec<std::ffi::OsString> {
            let mut names: Vec<_> = std::fs::read_dir(dir)
                .expect("entries")
                .map(|e| e.expect("entry").file_name())
                .collect();
            names.sort();
            names
        }

        /// A spelling with no lock file admits, as does a free lock; a held lock on any
        /// spelling does not, and names that spelling. The read makes no file and takes no
        /// lock. Fails when an absent lock file is read as unknown, as the delivery reader
        /// reads it, or when a held spelling admits.
        #[test]
        fn admission_admits_an_absent_or_free_lock_and_not_a_held_one() {
            let dir = tempfile::tempdir().expect("owned root");
            let names = spellings(&["b-new", "b-old"]);
            assert_eq!(admission_read(dir.path(), &names), Admission::Admitted);
            assert!(entries(dir.path()).is_empty(), "the read made a file");
            std::fs::write(dir.path().join("b-new.lock"), b"").expect("fixture");
            assert_eq!(admission_read(dir.path(), &names), Admission::Admitted);
            let old = hylla_settings::claim_board_name(dir.path(), "b-old").expect("old name");
            assert_eq!(
                admission_read(dir.path(), &names),
                Admission::Held {
                    name: "b-old".to_owned()
                }
            );
            drop(old);
            assert_eq!(admission_read(dir.path(), &names), Admission::Admitted);
            let new = hylla_settings::claim_board_name(dir.path(), "b-new").expect("new name");
            assert_eq!(
                admission_read(dir.path(), &names),
                Admission::Held {
                    name: "b-new".to_owned()
                }
            );
            drop(new);
            let before = entries(dir.path());
            assert_eq!(admission_read(dir.path(), &names), Admission::Admitted);
            assert_eq!(entries(dir.path()), before);
            for name in ["b-new", "b-old"] {
                let lock =
                    hylla_settings::claim_board_name(dir.path(), name).expect("no lock kept");
                drop(lock);
            }
        }

        /// An absent folder, a symlink in the folder's place and a file in its place do not
        /// admit, and the read makes nothing. Fails when an absent folder is read as an absent
        /// lock file, or a folder is followed through a symlink.
        #[test]
        fn admission_refuses_an_absent_or_unverifiable_folder() {
            let root = tempfile::tempdir().expect("owned root");
            let names = spellings(&["orch"]);
            let missing = root.path().join("missing");
            assert_eq!(
                admission_read(&missing, &names),
                Admission::NotAdmitted {
                    name: None,
                    why: HolderUnknown::Missing
                }
            );
            assert!(!missing.exists(), "the read made the folder");
            let real = root.path().join("real");
            std::fs::create_dir(&real).expect("real folder");
            assert_eq!(
                admission_read(&real, &names),
                Admission::Admitted,
                "control"
            );
            let link = root.path().join("link");
            std::os::unix::fs::symlink(&real, &link).expect("symlink");
            assert!(matches!(
                admission_read(&link, &names),
                Admission::NotAdmitted { name: None, .. }
            ));
            let plain = root.path().join("plain");
            std::fs::write(&plain, b"").expect("a file");
            assert!(matches!(
                admission_read(&plain, &names),
                Admission::NotAdmitted { name: None, .. }
            ));
            assert!(entries(&real).is_empty(), "the read made a file");
        }

        /// A lock that cannot be read does not admit and names its spelling: a folder or a
        /// symlink in its place. A held spelling beside it reads as held. Fails when an
        /// unreadable lock admits.
        #[test]
        fn admission_refuses_an_unreadable_lock() {
            let dir = tempfile::tempdir().expect("owned root");
            std::fs::create_dir(dir.path().join("b-old.lock")).expect("folder fixture");
            assert_eq!(
                admission_read(dir.path(), &spellings(&["b-new", "b-old"])),
                Admission::NotAdmitted {
                    name: Some("b-old".to_owned()),
                    why: HolderUnknown::NotRegular
                }
            );
            let target = dir.path().join("target");
            std::fs::write(&target, b"fixture").expect("target");
            std::os::unix::fs::symlink(&target, dir.path().join("orch.lock")).expect("symlink");
            assert!(matches!(
                admission_read(dir.path(), &spellings(&["orch"])),
                Admission::NotAdmitted { name: Some(name), .. } if name == "orch"
            ));
            let held = hylla_settings::claim_board_name(dir.path(), "b-new").expect("held");
            assert_eq!(
                admission_read(dir.path(), &spellings(&["b-old", "b-new"])),
                Admission::Held {
                    name: "b-new".to_owned()
                }
            );
            drop(held);
            assert_eq!(std::fs::read(target).expect("target bytes"), b"fixture");
        }

        /// A spelling that is no board name has no lock any serve could hold, so the read
        /// skips it and never touches a path built from it. Fails when such a spelling
        /// refuses the name.
        #[test]
        fn admission_skips_a_spelling_no_serve_can_claim() {
            let dir = tempfile::tempdir().expect("owned root");
            let names = spellings(&["UPPER", "../orch", "a/b", "orch"]);
            assert_eq!(admission_read(dir.path(), &names), Admission::Admitted);
            assert_eq!(admission_read(dir.path(), &[]), Admission::Admitted);
            let held = hylla_settings::claim_board_name(dir.path(), "orch").expect("held");
            assert_eq!(
                admission_read(dir.path(), &names),
                Admission::Held {
                    name: "orch".to_owned()
                }
            );
            drop(held);
            assert_eq!(entries(dir.path()), [std::ffi::OsString::from("orch.lock")]);
        }

        /// A held lock file that only a spelling no board name allows could reach is never
        /// read. Fails when the read stops keeping to board names.
        #[test]
        fn admission_reads_no_lock_through_a_spelling_that_is_no_board_name() {
            let dir = tempfile::tempdir().expect("owned root");
            std::fs::create_dir(dir.path().join("a")).expect("fixture folder");
            let inner = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(dir.path().join("a").join("b.lock"))
                .expect("fixture lock");
            inner.try_lock().expect("held fixture");
            assert_eq!(
                admission_read(dir.path(), &spellings(&["a/b"])),
                Admission::Admitted
            );
            drop(inner);
        }

        /// A folder replaced, or removed, after its lock files were read does not admit: an
        /// absent lock file there says nothing of the folder the serves use now. Fails when
        /// the folder is not checked again after the reads.
        #[test]
        fn admission_refuses_a_folder_changed_after_the_reads() {
            let root = tempfile::tempdir().expect("owned root");
            let names = spellings(&["orch"]);
            let dir = root.path().join("sessions");
            std::fs::create_dir(&dir).expect("folder");
            let swapped = admission_checked(&dir, &names, || {
                std::fs::rename(&dir, root.path().join("moved")).expect("move away");
                std::fs::create_dir(&dir).expect("another in its place");
            });
            assert_eq!(
                swapped,
                Admission::NotAdmitted {
                    name: None,
                    why: HolderUnknown::IdentityChanged
                }
            );
            let removed = admission_checked(&dir, &names, || {
                std::fs::remove_dir(&dir).expect("remove");
            });
            assert_eq!(
                removed,
                Admission::NotAdmitted {
                    name: None,
                    why: HolderUnknown::Missing
                }
            );
            assert_eq!(admission_read(root.path(), &names), Admission::Admitted);
        }

        /// A send's read tells no lock file from a free one, and a held spelling from both;
        /// it makes no file and takes no lock. Fails when a name that never had a lock file
        /// reads free, so a pinned serve's name would be refused, or a free lock file reads as
        /// none, so an ended agent's name would be accepted.
        #[test]
        fn a_send_tells_no_lock_file_from_a_free_lock_and_a_held_one() {
            let dir = tempfile::tempdir().expect("owned root");
            let names = spellings(&["b-new", "b-old"]);
            assert_eq!(name_lock_read(dir.path(), &names), NameLock::NoLockFile);
            assert!(entries(dir.path()).is_empty(), "the read made a file");
            let old = hylla_settings::claim_board_name(dir.path(), "b-old").expect("old name");
            assert_eq!(name_lock_read(dir.path(), &names), NameLock::Held);
            drop(old);
            assert_eq!(
                name_lock_read(dir.path(), &names),
                NameLock::Free,
                "the old name ran and runs no more"
            );
            let new = hylla_settings::claim_board_name(dir.path(), "b-new").expect("new name");
            assert_eq!(name_lock_read(dir.path(), &names), NameLock::Held);
            drop(new);
            assert_eq!(name_lock_read(dir.path(), &names), NameLock::Free);
            assert_eq!(
                name_lock_read(dir.path(), &spellings(&["UPPER", "c"])),
                NameLock::NoLockFile,
                "a spelling no serve can claim is skipped"
            );
        }

        /// What a send reads of a sessions folder in each state, as a case table. A folder that
        /// is not there, or empty, means nobody holds any name: no lock file, for one name, for
        /// several, and for none. A folder that exists and cannot be opened, a file or a symlink
        /// in its place, stays unread. Fails when a missing folder brings back the note, or when
        /// a folder that cannot be read is taken for an empty one.
        #[test]
        fn a_send_reads_a_missing_or_empty_folder_as_no_lock_file_and_any_other_fault_as_unread() {
            enum Want {
                Exactly(NameLock),
                Unread,
                OpenDirectoryFault,
            }
            type Make = fn(&Path) -> std::path::PathBuf;
            let open_failed = |code| {
                Want::Exactly(NameLock::Unread(HolderUnknown::Io {
                    operation: "open directory",
                    code: Some(code),
                }))
            };
            let none = || Want::Exactly(NameLock::NoLockFile);
            let missing: Make = |root| root.join("board-sessions");
            let missing_parent: Make = |root| root.join("no-data-root").join("board-sessions");
            let empty: Make = |root| {
                let dir = root.join("board-sessions");
                std::fs::create_dir(&dir).expect("folder");
                dir
            };
            let a_file: Make = |root| {
                let dir = root.join("board-sessions");
                std::fs::write(&dir, b"").expect("a file in the folder's place");
                dir
            };
            let dangling: Make = |root| {
                let dir = root.join("board-sessions");
                std::os::unix::fs::symlink(root.join("nowhere"), &dir).expect("dangling symlink");
                dir
            };
            let linked: Make = |root| {
                let real = root.join("real");
                std::fs::create_dir(&real).expect("real folder");
                let dir = root.join("board-sessions");
                std::os::unix::fs::symlink(&real, &dir).expect("symlink");
                dir
            };
            let cases: [(&str, Make, &[&str], Want); 11] = [
                ("missing, one name", missing, &["orch"], none()),
                (
                    "missing, several names",
                    missing,
                    &["b-new", "b-old"],
                    none(),
                ),
                ("missing, no recipient", missing, &[], none()),
                (
                    "missing with its data root",
                    missing_parent,
                    &["orch"],
                    none(),
                ),
                ("empty, one name", empty, &["orch"], none()),
                ("empty, several names", empty, &["b-new", "b-old"], none()),
                ("empty, no recipient", empty, &[], none()),
                (
                    "a file in its place",
                    a_file,
                    &["orch"],
                    open_failed(libc::ENOTDIR),
                ),
                (
                    "a file in its place, no recipient",
                    a_file,
                    &[],
                    open_failed(libc::ENOTDIR),
                ),
                (
                    "a dangling symlink in its place",
                    dangling,
                    &["orch"],
                    Want::OpenDirectoryFault,
                ),
                (
                    "a symlink to a folder in its place",
                    linked,
                    &["orch"],
                    Want::Unread,
                ),
            ];
            for (case, make, names, want) in cases {
                let root = tempfile::tempdir().expect("owned root");
                let dir = make(root.path());
                let before = entries(root.path());
                let seen = name_lock_read(&dir, &spellings(names));
                match want {
                    Want::Exactly(want) => assert_eq!(seen, want, "{case}"),
                    Want::Unread => {
                        assert!(matches!(seen, NameLock::Unread(_)), "{case}: {seen:?}");
                    }
                    Want::OpenDirectoryFault => assert!(
                        matches!(
                            seen,
                            NameLock::Unread(HolderUnknown::Io {
                                operation: "open directory",
                                ..
                            })
                        ),
                        "{case}: {seen:?}"
                    ),
                }
                assert_eq!(entries(root.path()), before, "{case}: the read made a file");
            }
        }

        /// A sessions folder that exists and may not be read stays unread: only a folder that
        /// is not there means nobody holds a name. Fails when a denied folder reads as empty.
        #[test]
        fn a_send_reads_a_folder_it_may_not_open_as_unread() {
            use std::os::unix::fs::PermissionsExt;
            // SAFETY: geteuid takes no argument and cannot fail.
            if unsafe { libc::geteuid() } == 0 {
                eprintln!(
                    "SKIPPED a_send_reads_a_folder_it_may_not_open_as_unread: root opens a \
                     folder with mode 000, so the denial cannot be made"
                );
                return;
            }
            let root = tempfile::tempdir().expect("owned root");
            let dir = root.path().join("board-sessions");
            std::fs::create_dir(&dir).expect("folder");
            // Restores the mode when dropped, so a panic cannot leave a folder the
            // test cannot remove.
            struct Restore(std::path::PathBuf);
            impl Drop for Restore {
                fn drop(&mut self) {
                    let _ =
                        std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o700));
                }
            }
            let _restore = Restore(dir.clone());
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o000))
                .expect("deny the folder");
            let seen = name_lock_read(&dir, &spellings(&["orch"]));
            assert_eq!(
                seen,
                NameLock::Unread(HolderUnknown::Io {
                    operation: "open directory",
                    code: Some(libc::EACCES),
                })
            );
        }

        /// A damaged lock and a folder swapped after the reads stay unread; a missing folder
        /// still refuses a new holder, which admits only through a folder proven to be the one
        /// opened. Fails when a damaged lock or a swapped folder reads as a name that never ran.
        #[test]
        fn a_send_reads_a_damaged_lock_or_a_swapped_folder_as_unread() {
            let root = tempfile::tempdir().expect("owned root");
            let names = spellings(&["orch"]);
            let dir = root.path().join("sessions");
            assert_eq!(
                admission_read(&dir, &names),
                Admission::NotAdmitted {
                    name: None,
                    why: HolderUnknown::Missing
                }
            );
            std::fs::create_dir(&dir).expect("folder");
            let swapped = name_lock_checked(&dir, &names, || {
                std::fs::rename(&dir, root.path().join("moved")).expect("move away");
                std::fs::create_dir(&dir).expect("another in its place");
            });
            assert_eq!(swapped, NameLock::Unread(HolderUnknown::IdentityChanged));
            std::fs::create_dir(dir.join("orch.lock")).expect("folder fixture");
            assert_eq!(
                name_lock_read(&dir, &names),
                NameLock::Unread(HolderUnknown::NotRegular)
            );
        }

        struct OwnedChild(Child);
        impl Drop for OwnedChild {
            fn drop(&mut self) {
                if self.0.try_wait().expect("child status").is_none() {
                    self.0.kill().expect("stop owned child");
                }
                self.0.wait().expect("reap owned child");
            }
        }

        mod real_program {
            use super::*;

            #[test]
            fn child_production_holder_is_held_until_release_or_exit() {
                for mode in ["release", "exit"] {
                    let dir = tempfile::tempdir().expect("owned root");
                    let mut child = OwnedChild(
                        Command::new(std::env::current_exe().expect("test executable"))
                            .args([
                                "--ignored",
                                "--exact",
                                "queue_holder::tests::macos::child_holder",
                                "--nocapture",
                            ])
                            .stdin(Stdio::piped())
                            .stdout(Stdio::piped())
                            .stderr(Stdio::inherit())
                            .spawn()
                            .expect("owned child"),
                    );
                    let mut input: ChildStdin = child.0.stdin.take().expect("stdin");
                    writeln!(input, "{}", dir.path().display()).expect("fixture path");
                    input.flush().expect("flush path");
                    let output = child.0.stdout.take().expect("stdout");
                    let (send, receive) = std::sync::mpsc::channel();
                    let reader = std::thread::spawn(move || {
                        for line in BufReader::new(output).lines() {
                            let line = line.expect("child output");
                            for marker in ["HOLDER_READY", "HOLDER_RELEASED"] {
                                if line.ends_with(marker) && send.send(marker.to_owned()).is_err() {
                                    return;
                                }
                            }
                        }
                    });
                    assert_eq!(
                        receive
                            .recv_timeout(Duration::from_secs(10))
                            .expect("holder readiness"),
                        "HOLDER_READY"
                    );
                    unchanged(dir.path(), HolderObservation::Held);
                    assert!(matches!(
                        contender(dir.path()).try_lock(),
                        Err(TryLockError::WouldBlock)
                    ));
                    writeln!(input, "{mode}").expect("release instruction");
                    input.flush().expect("flush release instruction");
                    if mode == "release" {
                        assert_eq!(
                            receive
                                .recv_timeout(Duration::from_secs(10))
                                .expect("release acknowledgement"),
                            "HOLDER_RELEASED"
                        );
                        assert!(child.0.try_wait().expect("released child status").is_none());
                        unchanged(dir.path(), HolderObservation::Free);
                        let contender = contender(dir.path());
                        contender
                            .try_lock()
                            .expect("released while producer remains alive");
                        drop(contender);
                        writeln!(input, "finish").expect("finish released child");
                    }
                    drop(input);
                    let deadline = std::time::Instant::now() + Duration::from_secs(10);
                    loop {
                        if let Some(status) = child.0.try_wait().expect("child status") {
                            assert!(status.success());
                            break;
                        }
                        assert!(std::time::Instant::now() < deadline, "child exit deadline");
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    reader.join().expect("output reader");
                    unchanged(dir.path(), HolderObservation::Free);
                    contender(dir.path())
                        .try_lock()
                        .expect("child no longer holds lock");
                }
            }
        }

        #[test]
        #[ignore = "subprocess fixture; parent supplies an owned directory over stdin"]
        fn child_holder() {
            let stdin = std::io::stdin();
            let mut lines = stdin.lock().lines();
            let dir = lines.next().expect("directory line").expect("directory");
            let holder = hylla_settings::claim_board_name(Path::new(&dir), "orch")
                .expect("production claim");
            println!("HOLDER_READY");
            std::io::stdout().flush().expect("ready flush");
            let mode = lines.next().expect("mode line").expect("mode");
            if mode == "exit" {
                std::process::exit(0);
            }
            assert_eq!(mode, "release");
            drop(holder);
            println!("HOLDER_RELEASED");
            std::io::stdout().flush().expect("released flush");
            assert_eq!(
                lines.next().expect("finish line").expect("finish"),
                "finish"
            );
        }
    }
}
