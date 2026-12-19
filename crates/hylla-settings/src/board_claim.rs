//! One living holder per board name. A `hylla serve --board-channel <name>`
//! holds an OS lock on a file named for its name while it runs, so a second
//! serve on the same name is refused at start and the person cannot take a
//! connected session off the board. An agent record is metadata: no serve
//! consults one to claim its name (a serve still runs the lost pass over
//! records at its start, which is upkeep and decides no claim). A removal of a
//! session from the board reads those records once its lock is held
//! ([`remove_free_living_board_identity`]), and a start saves its record
//! before it reads the locks: each side makes its own hold visible before it
//! reads the other's, so the two never both win.
//!
//! The OS lets go of the lock when the holder ends however it ends, so a
//! crashed session never keeps its name. The file is never removed: a lock on
//! a file that stays put cannot be lost to one that replaced it.
//!
//! Every path that takes more than one of these takes them in one order: the
//! admission lock ([`ADMISSION_FILE`]), then name locks, then a store write
//! transaction. No holder of a store write transaction waits for a lock here,
//! so no two paths can wait on each other.
//!
//! The admission lock holds the board sessions folder open. A read made under it looks in
//! that folder, never in whatever its path names later, and a writer checks that the path
//! still names it before it commits.

use std::fs::{File, OpenOptions, TryLockError};
use std::future::Future;
use std::io::{Read as _, Seek as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::{SettingsDb, SettingsError};

/// How many times a claim looks again at a lock it found held, and how long
/// it waits between looks. WHY: the desktop holds a free name's lock, with
/// the admission lock, while it takes a session off the board (a read of the
/// names and the agent records, and one write), so a serve starting then
/// must wait it out rather than be refused. A live serve holds its
/// lock for its whole life, so waiting longer than this never frees it.
const RETRIES: u32 = 20;
const RETRY_GAP: Duration = Duration::from_millis(25);

/// The admission lock's file in the board sessions folder: held while a serve
/// binds its name and while the aliases change, so neither sees the other
/// half done. A name's lock file always ends in `.lock`, so no legal name's
/// file can be this one, on a volume that ignores case too.
const ADMISSION_FILE: &str = "names-changing.gate";

/// One live serve's hold on its board name, kept for as long as the serve
/// lives.
#[derive(Debug)]
pub struct BoardNameClaim {
    name: String,
    // Held, never read: while it is open the name is this serve's.
    _lock: File,
}

impl BoardNameClaim {
    /// The literal name this hold is on.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// Who holds a board name, as its lock file says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardNameHolder {
    /// The serve's process id.
    pub pid: u32,
    /// When it took the name, RFC 3339.
    pub started_at: String,
    /// The folder it was started in, which names the project its session
    /// works in.
    pub cwd: String,
}

impl std::fmt::Display for BoardNameHolder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "hylla serve pid {} holds it, started {} in {}",
            self.pid, self.started_at, self.cwd
        )
    }
}

/// Why a board name could not be claimed or held.
#[derive(Debug, thiserror::Error)]
pub enum BoardNameClaimError {
    /// Another live process holds the name.
    #[error(
        "--board-channel {name} is already connected: {}. Close that session first, or start \
         this one under another name",
        match holder {
            Some(h) => h.to_string(),
            None => "another Hylla process holds it right now".to_owned(),
        }
    )]
    Taken {
        /// The name asked for.
        name: String,
        /// Who holds it; `None` while it has not said who it is.
        holder: Option<BoardNameHolder>,
    },
    /// The name is not a board name, so no file may be named for it.
    #[error(
        "{name:?} holds something other than lowercase ASCII letters, digits, '-', '_' and '.'"
    )]
    InvalidName {
        /// The name as given.
        name: String,
    },
    /// An agent Hylla started holds the name, or another spelling of it, in
    /// its record.
    #[error(
        "the board name {name} is held by an agent Hylla started, recorded as {record_name} \
         (short id {short_id}). End that agent first"
    )]
    HeldByRecord {
        /// The name asked for.
        name: String,
        /// The spelling the record holds.
        record_name: String,
        /// The record's short id.
        short_id: String,
    },
    /// The name means another session now than when the caller read it.
    #[error(
        "--board-channel {given} meant {was} when this serve read it, and means {now} now: \
         the board's names changed meanwhile. Start it again"
    )]
    IdentityChanged {
        /// The name as given.
        given: String,
        /// The current name the caller read.
        was: String,
        /// The current name it means now.
        now: String,
    },
    /// The name means the person: the person's own board name, or the current name the
    /// person goes by. No agent holds it.
    #[error(
        "the board name {name} is the person's: no agent may hold it. Give the agent another name"
    )]
    Person {
        /// The name as given.
        name: String,
    },
    /// The board's names were being changed for the whole bounded wait.
    #[error(
        "the board's names are being changed right now: the lock {path} stayed held. Try \
         again in a moment"
    )]
    NamesChanging {
        /// The admission lock's file.
        path: PathBuf,
    },
    /// Who holds the name could not be read from settings.db, or a removal
    /// could not be written there, so it is not proven free.
    #[error("settings.db could not be read or written for --board-channel {name}: {source}")]
    Store {
        /// The name asked for.
        name: String,
        /// Why. Boxed so this error stays small inside the errors that carry it.
        #[source]
        source: Box<SettingsError>,
    },
    /// The lock file could not be made, locked, read or written.
    #[error("could not {op} the board name lock {path}: {source}")]
    Io {
        /// What failed.
        op: &'static str,
        /// The lock file or its folder.
        path: PathBuf,
        /// Why.
        #[source]
        source: std::io::Error,
    },
}

/// Why a name could not be taken off the board. On every one of these nothing was removed.
#[derive(Debug, thiserror::Error)]
pub enum BoardNameRemoveError {
    /// The name is not a board name.
    #[error("{name:?} is not a board name: only lowercase ASCII letters, digits, '-', '_' and '.'")]
    InvalidName {
        /// The name as given.
        name: String,
    },
    /// No session is bound as the name.
    #[error("no session on this board is called {name}; nothing was removed")]
    NotOnBoard {
        /// The name as given.
        name: String,
    },
    /// The name is another name of a session, not a session of its own.
    #[error("{name} is another name of {of}, not a session of its own; nothing was removed")]
    Alias {
        /// The name as given.
        name: String,
        /// The session it stands for.
        of: String,
    },
    /// Other names still stand for the session, and would be left pointing at nothing.
    #[error("the names {} still stand for {name}; nothing was removed", aliases.join(", "))]
    AliasTarget {
        /// The name as given.
        name: String,
        /// The names that stand for it.
        aliases: Vec<String>,
    },
    /// The name means the person: the person's own board name, or the name the person goes by.
    #[error("{name} is the person's name: it is never taken off the board")]
    Person {
        /// The name as given.
        name: String,
    },
    /// A living session holds the name.
    #[error(
        "{name} is held by a living session: {}. Close it first; nothing was removed",
        match holder {
            Some(h) => h.to_string(),
            None => "another Hylla process holds it right now".to_owned(),
        }
    )]
    Held {
        /// The name as given.
        name: String,
        /// Who holds it; `None` while it has not said who it is.
        holder: Option<BoardNameHolder>,
    },
    /// An agent Hylla started holds the name, or another spelling of it, in its record.
    #[error(
        "{name} is held by an agent Hylla started, recorded as {record_name} (short id \
         {short_id}). End that agent first; nothing was removed"
    )]
    HeldByAgent {
        /// The name as given.
        name: String,
        /// The spelling the record holds.
        record_name: String,
        /// The record's short id.
        short_id: String,
    },
    /// The board's names were being changed for the whole bounded wait.
    #[error(
        "the board's names are being changed right now: the lock {path} stayed held. Try \
         again in a moment"
    )]
    NamesChanging {
        /// The admission lock's file.
        path: PathBuf,
    },
    /// settings.db could not be read or written.
    #[error("settings.db could not be read or written for {name}: {source}")]
    Store {
        /// The name as given.
        name: String,
        /// Why. Boxed so this error stays small.
        #[source]
        source: Box<SettingsError>,
    },
    /// The lock file or its folder could not be used, or could not be proven to be the one
    /// every reader sees.
    #[error("could not {op} the board name lock {path}: {source}")]
    Io {
        /// What failed.
        op: &'static str,
        /// The lock file or its folder.
        path: PathBuf,
        /// Why.
        #[source]
        source: std::io::Error,
    },
}

impl BoardNameRemoveError {
    /// The same refusal in a removal's words. A name that came to mean another session is
    /// that session's other name now.
    fn from_claim(claim: BoardNameClaimError) -> Self {
        match claim {
            BoardNameClaimError::Taken { name, holder } => Self::Held { name, holder },
            BoardNameClaimError::InvalidName { name } => Self::InvalidName { name },
            BoardNameClaimError::HeldByRecord {
                name,
                record_name,
                short_id,
            } => Self::HeldByAgent {
                name,
                record_name,
                short_id,
            },
            BoardNameClaimError::IdentityChanged { given, now, .. } => Self::Alias {
                name: given,
                of: now,
            },
            BoardNameClaimError::Person { name } => Self::Person { name },
            BoardNameClaimError::NamesChanging { path } => Self::NamesChanging { path },
            BoardNameClaimError::Store { name, source } => Self::Store { name, source },
            BoardNameClaimError::Io { op, path, source } => Self::Io { op, path, source },
        }
    }
}

fn io(op: &'static str, path: &Path) -> impl FnOnce(std::io::Error) -> BoardNameClaimError {
    let path = path.to_path_buf();
    move |source| BoardNameClaimError::Io { op, path, source }
}

fn lock_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.lock"))
}

/// Opens the lock file at `path` in `dir`, making both when absent.
fn open_lock_file(dir: &Path, path: &Path) -> Result<File, BoardNameClaimError> {
    std::fs::create_dir_all(dir).map_err(io("create", dir))?;
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(io("open", path))
}

/// Takes `file`'s lock, looking again up to `retries` times while it is
/// held. Answers whether it was taken.
fn lock_bounded(file: &File, path: &Path, retries: u32) -> Result<bool, BoardNameClaimError> {
    let mut tries = 0;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(true),
            Err(TryLockError::WouldBlock) if tries < retries => {
                tries += 1;
                std::thread::sleep(RETRY_GAP);
            }
            Err(TryLockError::WouldBlock) => return Ok(false),
            Err(TryLockError::Error(e)) => return Err(io("lock", path)(e)),
        }
    }
}

/// Opens `name`'s lock file in `dir` and takes its lock, looking again for a
/// moment when it is held. Answers the open file, locked, or who holds it.
fn lock(dir: &Path, name: &str) -> Result<File, BoardNameClaimError> {
    lock_tries(dir, name, RETRIES)
}

/// [`lock`], looking again up to `retries` times.
fn lock_tries(dir: &Path, name: &str, retries: u32) -> Result<File, BoardNameClaimError> {
    if !hylla_config::is_board_name(name) {
        return Err(BoardNameClaimError::InvalidName {
            name: name.to_owned(),
        });
    }
    let path = lock_path(dir, name);
    let file = open_lock_file(dir, &path)?;
    locked_or_taken(file, &path, name, retries)
}

/// Takes the lock of `name`'s open lock `file` at `path`, looking again up
/// to `retries` times; when it stays held, answers who holds it.
fn locked_or_taken(
    mut file: File,
    path: &Path,
    name: &str,
    retries: u32,
) -> Result<File, BoardNameClaimError> {
    if lock_bounded(&file, path, retries)? {
        return Ok(file);
    }
    let mut said = String::new();
    file.read_to_string(&mut said).map_err(io("read", path))?;
    Err(BoardNameClaimError::Taken {
        name: name.to_owned(),
        holder: serde_json::from_str(&said).ok(),
    })
}

/// The admission lock, held: while it is, no participating serve binds a
/// name and no alias changes. It holds open the folder it was taken in, and
/// every read through it is made in that folder.
#[derive(Debug)]
pub(crate) struct NamesChanging {
    folder: anchored::Folder,
    // Held; it never says who holds it.
    lock: File,
}

/// Takes the admission lock in `dir`, making the folder when absent and
/// refusing a symlink in its place, and waits for a moment as a name's lock
/// does. Blocks: call it off the async workers.
pub(crate) fn hold_names_changing(dir: &Path) -> Result<NamesChanging, BoardNameClaimError> {
    std::fs::create_dir_all(dir).map_err(io("create", dir))?;
    let folder = anchored::Folder::at(dir).map_err(io("open", dir))?;
    let path = dir.join(ADMISSION_FILE);
    let file = open_admission(&folder, anchored::Folder::create)?;
    if lock_bounded(&file, &path, RETRIES)? {
        Ok(NamesChanging { folder, lock: file })
    } else {
        Err(BoardNameClaimError::NamesChanging { path })
    }
}

fn open_admission(
    folder: &anchored::Folder,
    create: impl FnOnce(&anchored::Folder, &str) -> std::io::Result<File>,
) -> Result<File, BoardNameClaimError> {
    create(folder, ADMISSION_FILE).map_err(io("open", &folder.path().join(ADMISSION_FILE)))
}

impl NamesChanging {
    /// The path the folder was opened by.
    pub(crate) fn dir(&self) -> &Path {
        self.folder.path()
    }

    /// Whether the path still names the folder that was opened: a folder, the
    /// same one. A lock file missing from a folder that was swapped out says
    /// nothing of the folder now in its place.
    ///
    /// # Errors
    /// Why the path names no folder, or another one.
    pub(crate) fn check(&self) -> std::io::Result<()> {
        self.folder.check()
    }

    /// Whether a serve holding `file` as `name`'s lock, under this admission lock, holds what
    /// the path names now: the folder is the one opened, and the name's lock file and the
    /// admission file there are still the files that were locked. A lock on a file its name no
    /// longer leads to is one no other reader sees.
    ///
    /// # Errors
    /// Which of the three no longer holds, or could not be read.
    fn proves(&self, name: &str, file: &File) -> std::io::Result<()> {
        self.folder.check()?;
        self.folder.still(&format!("{name}.lock"), file)?;
        self.folder.still(ADMISSION_FILE, &self.lock)
    }

    /// Opens `name`'s lock file in the held folder, making it when absent,
    /// and tries its lock once; when it is held, answers who holds it. The
    /// name must be a board name.
    fn lock(&self, name: &str) -> Result<File, BoardNameClaimError> {
        let path = lock_path(self.dir(), name);
        let file = self
            .folder
            .create(&format!("{name}.lock"))
            .map_err(io("open", &path))?;
        locked_or_taken(file, &path, name, 0)
    }

    /// Reads `name`'s lock in the held folder by trying it once and letting
    /// it go at once. Makes no file and writes nothing.
    pub(crate) fn seen(&self, name: &str) -> LockSeen {
        if !hylla_config::is_board_name(name) {
            return LockSeen::Unknown(format!("{name:?} is not a board name"));
        }
        let path = lock_path(self.dir(), name);
        let unknown = |what: &str, e: &dyn std::fmt::Display| {
            LockSeen::Unknown(format!("could not {what} {}: {e}", path.display()))
        };
        let leaf = format!("{name}.lock");
        let file = match self.folder.open(&leaf) {
            Ok(Some(file)) => file,
            Ok(None) => return LockSeen::Free,
            Err(e) => return unknown("open", &e),
        };
        match file.metadata() {
            Ok(meta) if meta.is_file() => {}
            Ok(_) => return unknown("lock", &"it is not a regular file"),
            Err(e) => return unknown("read", &e),
        }
        let seen = match file.try_lock() {
            Ok(()) => LockSeen::Free,
            Err(TryLockError::WouldBlock) => LockSeen::Held,
            Err(TryLockError::Error(e)) => return unknown("lock", &e),
        };
        match self.folder.still(&leaf, &file) {
            Ok(()) => seen,
            Err(e) => unknown("read", &e),
        }
    }

    /// The board names whose lock files are in the held folder.
    ///
    /// # Errors
    /// Why the folder could not be listed.
    pub(crate) fn lock_names(&self) -> std::io::Result<Vec<String>> {
        Ok(self
            .folder
            .names()?
            .iter()
            .filter_map(|file| file.to_str()?.strip_suffix(".lock"))
            .filter(|name| hylla_config::is_board_name(name))
            .map(str::to_owned)
            .collect())
    }
}

/// The board sessions folder, held open, and the files read relative to it.
#[cfg(unix)]
mod anchored {
    use std::ffi::{CStr, CString, OsStr, OsString};
    use std::fs::{File, Metadata, OpenOptions};
    use std::io;
    use std::os::fd::{AsRawFd as _, FromRawFd as _};
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
    use std::path::{Path, PathBuf};

    fn same(left: &Metadata, right: &Metadata) -> bool {
        left.dev() == right.dev() && left.ino() == right.ino()
    }

    /// The folder, open, with the identity it had when opened.
    #[derive(Debug)]
    pub(super) struct Folder {
        file: File,
        identity: Metadata,
        path: PathBuf,
    }

    impl Folder {
        /// Opens `dir` without following a symlink in its place.
        pub(super) fn at(dir: &Path) -> io::Result<Self> {
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(dir)?;
            let identity = file.metadata()?;
            Ok(Self {
                file,
                identity,
                path: dir.to_path_buf(),
            })
        }

        pub(super) fn path(&self) -> &Path {
            &self.path
        }

        /// Whether the path still names this folder.
        pub(super) fn check(&self) -> io::Result<()> {
            let now = std::fs::symlink_metadata(&self.path)?;
            if !now.is_dir() || !same(&self.identity, &now) {
                return Err(io::Error::other(
                    "it no longer names the folder that was opened",
                ));
            }
            Ok(())
        }

        /// Opens `leaf` in this folder with `flags`, never through a symlink.
        fn open_at(&self, leaf: &str, flags: libc::c_int) -> io::Result<File> {
            let leaf = CString::new(leaf)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "a NUL in a name"))?;
            let mode: libc::c_uint = 0o666;
            let flags = flags | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK;
            // SAFETY: the folder's descriptor is live and leaf is NUL-terminated; mode is read
            // only when flags create the file.
            let fd = unsafe { libc::openat(self.file.as_raw_fd(), leaf.as_ptr(), flags, mode) };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: a successful openat returned a new descriptor, owned here once.
            Ok(unsafe { File::from_raw_fd(fd) })
        }

        /// Opens `leaf` here for reading and writing, making it when absent;
        /// refuses anything but a regular file.
        pub(super) fn create(&self, leaf: &str) -> io::Result<File> {
            Self::create_with(leaf, |name, flags| self.open_at(name, flags))
        }

        fn create_with(
            leaf: &str,
            mut open: impl FnMut(&str, libc::c_int) -> io::Result<File>,
        ) -> io::Result<File> {
            // On macOS two first admissions using O_CREAT with O_NOFOLLOW can
            // give one opener ENOENT. Neither creator renames or removes the
            // file or folder. Try opening the winner's file once, without a
            // wait or another create, under the same folder and link checks.
            let file = match open(leaf, libc::O_RDWR | libc::O_CREAT) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => open(leaf, libc::O_RDWR)?,
                opened => opened?,
            };
            if !file.metadata()?.is_file() {
                return Err(io::Error::other("it is not a regular file"));
            }
            Ok(file)
        }

        /// Opens `leaf` here for reading and writing; `None` when this folder
        /// holds no entry of that name.
        pub(super) fn open(&self, leaf: &str) -> io::Result<Option<File>> {
            match self.open_at(leaf, libc::O_RDWR) {
                Ok(file) => Ok(Some(file)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e),
            }
        }

        /// Whether `leaf` here is still the regular file `file` was opened
        /// as, and not unlinked.
        pub(super) fn still(&self, leaf: &str, file: &File) -> io::Result<()> {
            let opened = file.metadata()?;
            let now = self.open_at(leaf, libc::O_RDONLY)?.metadata()?;
            if !now.is_file() || !same(&opened, &now) || opened.nlink() == 0 {
                return Err(io::Error::other("it was replaced while it was read"));
            }
            Ok(())
        }

        /// The names of this folder's entries.
        pub(super) fn names(&self) -> io::Result<Vec<OsString>> {
            /// A directory stream, closed when dropped.
            struct Stream(*mut libc::DIR);
            impl Drop for Stream {
                fn drop(&mut self) {
                    // SAFETY: the stream came from fdopendir and is closed once, here.
                    unsafe { libc::closedir(self.0) };
                }
            }
            // SAFETY: duplicating a live descriptor only makes a new one, owned below.
            let fd = unsafe { libc::fcntl(self.file.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: fd is a directory descriptor owned here; the stream owns it on success.
            let dir = unsafe { libc::fdopendir(fd) };
            if dir.is_null() {
                let e = io::Error::last_os_error();
                // SAFETY: fdopendir failed, so fd is still owned here, and closed once.
                unsafe { libc::close(fd) };
                return Err(e);
            }
            let stream = Stream(dir);
            // The duplicate shares the folder's offset, so the listing starts at the top.
            // SAFETY: the stream is live.
            unsafe { libc::rewinddir(stream.0) };
            let mut names = Vec::new();
            loop {
                errno::clear()?;
                // SAFETY: the stream is live; the entry is read before the next call.
                let entry = unsafe { libc::readdir(stream.0) };
                if entry.is_null() {
                    let e = io::Error::last_os_error();
                    return match e.raw_os_error() {
                        Some(0) => Ok(names),
                        _ => Err(e),
                    };
                }
                // SAFETY: readdir returned a live entry whose name is NUL-terminated.
                let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
                names.push(OsStr::from_bytes(name.to_bytes()).to_owned());
            }
        }
    }

    /// readdir answers both the end and a failure as null, told apart only by
    /// errno, so errno is cleared before each call.
    mod errno {
        use std::io;

        #[cfg(any(target_vendor = "apple", target_os = "freebsd"))]
        pub(super) fn clear() -> io::Result<()> {
            // SAFETY: __error answers this thread's errno slot.
            unsafe { *libc::__error() = 0 };
            Ok(())
        }

        #[cfg(target_os = "linux")]
        pub(super) fn clear() -> io::Result<()> {
            // SAFETY: __errno_location answers this thread's errno slot.
            unsafe { *libc::__errno_location() = 0 };
            Ok(())
        }

        #[cfg(target_os = "android")]
        pub(super) fn clear() -> io::Result<()> {
            // SAFETY: __errno answers this thread's errno slot.
            unsafe { *libc::__errno() = 0 };
            Ok(())
        }

        /// Elsewhere the end of a listing cannot be told from a failure, so
        /// the listing is not trusted.
        #[cfg(not(any(
            target_vendor = "apple",
            target_os = "freebsd",
            target_os = "linux",
            target_os = "android"
        )))]
        pub(super) fn clear() -> io::Result<()> {
            Err(io::Error::other(
                "this platform cannot tell the end of a folder listing from a failure",
            ))
        }
    }

    #[cfg(test)]
    mod tests {
        use super::super::{ADMISSION_FILE, BoardNameClaimError};
        use super::*;

        #[test]
        fn denied_creation_does_not_open_an_existing_file() {
            let error = Folder::create_with(ADMISSION_FILE, |_, flags| {
                assert_eq!(flags, libc::O_RDWR | libc::O_CREAT);
                Err(io::ErrorKind::PermissionDenied.into())
            })
            .expect_err("no fallback after a denial");
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        }

        #[test]
        fn a_missing_first_create_opens_only_the_winners_file_once() {
            let root = tempfile::tempdir().expect("root");
            let folder = Folder::at(root.path()).expect("folder");
            let path = root.path().join(ADMISSION_FILE);
            let winner = File::create(&path).expect("winner");
            for present in [true, false] {
                let mut attempts = [libc::O_RDWR | libc::O_CREAT, libc::O_RDWR].into_iter();
                let opened = super::super::open_admission(&folder, |dir, leaf| {
                    Folder::create_with(leaf, |name, flags| {
                        assert_eq!(name, ADMISSION_FILE);
                        assert_eq!(attempts.next(), Some(flags), "only one existing-file open");
                        if flags == libc::O_RDWR && present {
                            dir.open_at(name, flags)
                        } else {
                            Err(io::ErrorKind::NotFound.into())
                        }
                    })
                });
                assert!(attempts.next().is_none(), "must open the existing leaf");
                if present {
                    let file = opened.expect("winner's file");
                    assert!(same(
                        &file.metadata().expect("opened"),
                        &winner.metadata().expect("winner")
                    ));
                } else {
                    assert!(
                        matches!(opened, Err(BoardNameClaimError::Io { path: failed, source, .. })
                        if failed == path && source.kind() == io::ErrorKind::NotFound)
                    );
                }
            }
        }
    }
}

/// The board sessions folder by its path. Without openat this platform has no folder to hold
/// open, so it cannot prove which folder a path names or which file a name leads to: every
/// check refuses, and with it every bind and every alias change.
#[cfg(not(unix))]
mod anchored {
    use std::ffi::OsString;
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::path::{Path, PathBuf};

    #[derive(Debug)]
    pub(super) struct Folder {
        path: PathBuf,
    }

    impl Folder {
        pub(super) fn at(dir: &Path) -> io::Result<Self> {
            Ok(Self {
                path: dir.to_path_buf(),
            })
        }

        pub(super) fn path(&self) -> &Path {
            &self.path
        }

        pub(super) fn check(&self) -> io::Result<()> {
            Err(io::Error::other(
                "this platform cannot prove which folder the path names",
            ))
        }

        pub(super) fn create(&self, leaf: &str) -> io::Result<File> {
            OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(self.path.join(leaf))
        }

        pub(super) fn open(&self, leaf: &str) -> io::Result<Option<File>> {
            match OpenOptions::new()
                .read(true)
                .write(true)
                .open(self.path.join(leaf))
            {
                Ok(file) => Ok(Some(file)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e),
            }
        }

        pub(super) fn still(&self, _leaf: &str, _file: &File) -> io::Result<()> {
            Err(io::Error::other(
                "this platform cannot prove which file the name leads to",
            ))
        }

        pub(super) fn names(&self) -> io::Result<Vec<OsString>> {
            std::fs::read_dir(&self.path)?
                .map(|entry| entry.map(|e| e.file_name()))
                .collect()
        }
    }
}

/// What a name's lock says at one moment, read without waiting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LockSeen {
    /// No process holds it; a missing file was never held.
    Free,
    /// A live process holds it.
    Held,
    /// It could not be read, so it is not proven free.
    Unknown(String),
}

/// Rewrites the locked `file` to say `said`.
fn say(file: &mut File, path: &Path, said: &str) -> Result<(), BoardNameClaimError> {
    file.set_len(0).map_err(io("write", path))?;
    file.rewind().map_err(io("write", path))?;
    file.write_all(said.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(io("write", path))
}

/// Writes this process as the holder into the locked `file`.
fn say_holder(file: &mut File, path: &Path) -> Result<(), BoardNameClaimError> {
    let holder = BoardNameHolder {
        pid: std::process::id(),
        started_at: OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .map_err(|e| io("write", path)(std::io::Error::other(e)))?,
        cwd: std::env::current_dir()
            .map(|d| d.display().to_string())
            .unwrap_or_else(|_| "an unreadable folder".to_owned()),
    };
    let said = serde_json::to_string(&holder).map_err(|e| io("write", path)(e.into()))?;
    say(file, path, &said)
}

/// Takes `name` for this serve, in `dir` (the data root's board sessions
/// folder), and writes who holds it, refusing when another live process
/// already holds it. Reads no store: a serve binds through
/// [`claim_living_board_name`], which also reads what the name means.
///
/// # Errors
/// [`BoardNameClaimError::Taken`] naming the live holder;
/// [`BoardNameClaimError::InvalidName`] for a name no file may carry;
/// [`BoardNameClaimError::Io`] when the folder or file cannot be used.
pub fn claim_board_name(dir: &Path, name: &str) -> Result<BoardNameClaim, BoardNameClaimError> {
    if hylla_config::board_name_refusal(name).is_some() {
        return Err(BoardNameClaimError::InvalidName {
            name: name.to_owned(),
        });
    }
    let mut file = lock(dir, name)?;
    say_holder(&mut file, &lock_path(dir, name))?;
    Ok(BoardNameClaim {
        name: name.to_owned(),
        _lock: file,
    })
}

/// Runs `work` off the async workers; a thread that did not finish is an
/// I/O failure on `dir`.
async fn blocking<T, F>(dir: &Path, work: F) -> Result<T, BoardNameClaimError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, BoardNameClaimError> + Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| io("wait for", dir)(std::io::Error::other(e)))?
}

/// What a hold does with the last holder's words once it has taken a name's lock.
#[derive(Debug, Clone, Copy)]
enum Locked {
    /// Leaves them: a serve writes its own once its bind is proven.
    Kept,
    /// Clears them at once, so a serve refused while the name is held names
    /// no session that ended.
    Cleared,
}

/// Takes the admission lock in `dir` and then `name`'s lock in the folder it
/// opened, so both locks stand in one folder even when the path is swapped
/// meanwhile. The name's lock is tried once under the admission lock, and
/// looked at again only after letting the admission lock go, so a hold
/// waiting on a held name never keeps holds on other names, or an alias
/// change, out; `between` runs each time it let go. The name must be a board
/// name.
async fn admit_and_lock<B, BFut>(
    dir: &Path,
    name: &str,
    locked: Locked,
    between: &mut B,
) -> Result<(NamesChanging, File), BoardNameClaimError>
where
    B: FnMut() -> BFut,
    BFut: Future<Output = ()>,
{
    let mut tries = 0;
    loop {
        let (owned, leaf) = (dir.to_path_buf(), name.to_owned());
        let (admitted, file) = blocking(dir, move || {
            let admitted = hold_names_changing(&owned)?;
            let file = admitted.lock(&leaf).and_then(|mut file| {
                if matches!(locked, Locked::Cleared) {
                    say(&mut file, &lock_path(admitted.dir(), &leaf), "")?;
                }
                Ok(file)
            });
            Ok((admitted, file))
        })
        .await?;
        match file {
            Ok(file) => return Ok((admitted, file)),
            Err(BoardNameClaimError::Taken { .. }) if tries < RETRIES => {
                drop(admitted);
                between().await;
                tries += 1;
                blocking(dir, || {
                    std::thread::sleep(RETRY_GAP);
                    Ok(())
                })
                .await?;
            }
            Err(e) => return Err(e),
        }
    }
}

/// Binds `given` for a serve that read it as meaning `resolved`, its current
/// name, in `dir` (the data root's board sessions folder). Under the
/// admission lock it takes `resolved`'s lock and reads again what `given`
/// means; only then does it write who holds the lock and let the admission
/// lock go. It reads no agent record: a record is metadata. A refusal lets go
/// of every lock it took.
///
/// # Errors
/// [`BoardNameClaimError::InvalidName`] for a name no file may carry;
/// [`BoardNameClaimError::NamesChanging`] when the admission lock stays
/// held; [`BoardNameClaimError::Taken`] naming a live serve;
/// [`BoardNameClaimError::IdentityChanged`] when `given` no longer means
/// `resolved`; [`BoardNameClaimError::Store`] when the names cannot be
/// read; [`BoardNameClaimError::Io`] when the folder or a file cannot be
/// used, or when `dir` no longer names the folder the bind was admitted in.
pub async fn claim_living_board_name(
    settings: &SettingsDb,
    dir: &Path,
    given: &str,
    resolved: &str,
) -> Result<BoardNameClaim, BoardNameClaimError> {
    claim_living_with(settings, dir, given, resolved, || async {}, || async {}).await
}

/// [`claim_living_board_name`] for a name an agent Hylla starts will hold: it
/// also refuses the person's name, read under the same locks. A serve keeps
/// [`claim_living_board_name`], which holds any name it is given.
///
/// # Errors
/// As [`claim_living_board_name`], and [`BoardNameClaimError::Person`] when
/// `resolved` is the person's own name or the name the person goes by.
pub async fn claim_living_agent_name(
    settings: &SettingsDb,
    dir: &Path,
    given: &str,
    resolved: &str,
) -> Result<BoardNameClaim, BoardNameClaimError> {
    let person = PersonName::Refused;
    claim_living_ruled(
        settings,
        dir,
        given,
        resolved,
        person,
        || async {},
        || async {},
    )
    .await
}

/// Whether a living claim may hold the person's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PersonName {
    /// The claim holds any name: a serve's claim.
    Held,
    /// The claim refuses the person's name: an agent's claim.
    Refused,
}

/// [`claim_living_board_name`], running `between` each time it found the
/// name held and let the admission lock go, and `inside` once both locks
/// are held and before anything is read, so a test can hold a bind there.
pub(crate) async fn claim_living_with<B, BFut, F, Fut>(
    settings: &SettingsDb,
    dir: &Path,
    given: &str,
    resolved: &str,
    between: B,
    inside: F,
) -> Result<BoardNameClaim, BoardNameClaimError>
where
    B: FnMut() -> BFut,
    BFut: Future<Output = ()>,
    F: FnOnce() -> Fut,
    Fut: Future<Output = ()>,
{
    claim_living_ruled(
        settings,
        dir,
        given,
        resolved,
        PersonName::Held,
        between,
        inside,
    )
    .await
}

/// [`claim_living_with`] under `person`, the rule for the person's name.
pub(crate) async fn claim_living_ruled<B, BFut, F, Fut>(
    settings: &SettingsDb,
    dir: &Path,
    given: &str,
    resolved: &str,
    person: PersonName,
    mut between: B,
    inside: F,
) -> Result<BoardNameClaim, BoardNameClaimError>
where
    B: FnMut() -> BFut,
    BFut: Future<Output = ()>,
    F: FnOnce() -> Fut,
    Fut: Future<Output = ()>,
{
    for name in [given, resolved] {
        if hylla_config::board_name_refusal(name).is_some() {
            return Err(BoardNameClaimError::InvalidName {
                name: name.to_owned(),
            });
        }
    }
    let (admitted, mut file) = admit_and_lock(dir, resolved, Locked::Kept, &mut between).await?;
    inside().await;
    let store = |source| BoardNameClaimError::Store {
        name: given.to_owned(),
        source: Box::new(source),
    };
    let names = settings.board_names().await.map_err(store)?;
    let now = names.current(given);
    if now != resolved {
        return Err(BoardNameClaimError::IdentityChanged {
            given: given.to_owned(),
            was: resolved.to_owned(),
            now: now.to_owned(),
        });
    }
    // Read under the locks: a caller's own check reads the names before them, and a rename
    // between the two can make `resolved` the name the person goes by.
    let the_person = hylla_config::BOARD_PERSON;
    if person == PersonName::Refused
        && (resolved == the_person || resolved == names.current(the_person))
    {
        return Err(BoardNameClaimError::Person {
            name: given.to_owned(),
        });
    }
    let path = lock_path(dir, resolved);
    let (owned, name) = (dir.to_path_buf(), resolved.to_owned());
    let (admitted, file) = blocking(dir, move || {
        // A lock in a folder the path no longer names, or on a file its name no longer leads
        // to, is one no writer reads.
        admitted.proves(&name, &file).map_err(io("check", &owned))?;
        say_holder(&mut file, &path)?;
        Ok((admitted, file))
    })
    .await?;
    drop(admitted);
    Ok(BoardNameClaim {
        name: resolved.to_owned(),
        _lock: file,
    })
}

/// Takes the session `given` names off the board, in `dir` (the data root's
/// board sessions folder), only while no live process and no agent Hylla
/// started holds any name of it: its identity and the id kept for it as a
/// writer go together, so the next session or writer under the name gets a
/// new id. What it wrote keeps the id it was written under.
///
/// Under the admission lock it takes the lock of the current name `given`
/// means and clears the last holder's words at once; reads again what
/// `given` means; reads the agent records for every name of that session;
/// and deletes both rows in one write transaction, once the folder and both
/// lock files are proven to be the ones every reader sees. It lets the locks
/// go only after that commit, so no serve binds and no alias changes while
/// the session is taken off halfway. A refusal or a failure deletes nothing.
///
/// Answers what was removed; `Ok(None)` when no session is bound as the
/// name `given` means, as when a removal racing this one took it first.
///
/// # Errors
/// [`BoardNameClaimError::NamesChanging`] when the admission lock stays
/// held; [`BoardNameClaimError::Taken`] naming a live serve;
/// [`BoardNameClaimError::IdentityChanged`] when `given` came to mean
/// another session; [`BoardNameClaimError::HeldByRecord`] naming the record
/// that holds a name of the session; [`BoardNameClaimError::Store`] when the
/// names or records cannot be read or the rows cannot be deleted;
/// [`BoardNameClaimError::Io`] when the folder or a file cannot be used, or
/// when `dir` no longer names the folder the removal was admitted in.
pub async fn remove_free_living_board_identity(
    settings: &SettingsDb,
    dir: &Path,
    given: &str,
) -> Result<Option<crate::BoardIdentity>, BoardNameClaimError> {
    remove_free_living_with(settings, dir, given, || async {}).await
}

/// [`remove_free_living_board_identity`], running `inside` once both locks
/// are held and the words are cleared, before anything is read again, so a
/// test can hold a removal there.
pub(crate) async fn remove_free_living_with<F, Fut>(
    settings: &SettingsDb,
    dir: &Path,
    given: &str,
    inside: F,
) -> Result<Option<crate::BoardIdentity>, BoardNameClaimError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = ()>,
{
    // A name no file may carry was never bound.
    if !hylla_config::is_board_name(given) {
        return Ok(None);
    }
    let store = |source| BoardNameClaimError::Store {
        name: given.to_owned(),
        source: Box::new(source),
    };
    let names = settings.board_names().await.map_err(store)?;
    let current = names.current(given).to_owned();
    if names.identity(&current).is_none() {
        return Ok(None);
    }
    let held = admit_and_lock(dir, &current, Locked::Cleared, &mut || async {}).await?;
    inside().await;
    let names = settings.board_names().await.map_err(store)?;
    let now = names.current(given);
    if now != current {
        return Err(BoardNameClaimError::IdentityChanged {
            given: given.to_owned(),
            was: current,
            now: now.to_owned(),
        });
    }
    remove_held(settings, dir, given, &names, &current, held).await
}

/// The end of a removal of `current`, the name `given` means in `names`, read under
/// `held`, the admission lock and `current`'s lock: it reads the agent records for every
/// name of the session and deletes both rows in one write transaction once the folder and
/// both lock files are proven. It lets the locks go only after that commit. Answers what was
/// removed; `Ok(None)` when no session is bound as `current` by then.
async fn remove_held(
    settings: &SettingsDb,
    dir: &Path,
    given: &str,
    names: &crate::BoardNames,
    current: &str,
    held: (NamesChanging, File),
) -> Result<Option<crate::BoardIdentity>, BoardNameClaimError> {
    let store = |source| BoardNameClaimError::Store {
        name: given.to_owned(),
        source: Box::new(source),
    };
    for spelling in names.all_names_of(current) {
        if let Some(record) = settings
            .agent_record_holding_name(&spelling)
            .await
            .map_err(store)?
        {
            return Err(BoardNameClaimError::HeldByRecord {
                name: given.to_owned(),
                record_name: spelling,
                short_id: record.agent.short_id.as_str().to_owned(),
            });
        }
    }
    let (admitted, file) = (Arc::new(held.0), Arc::new(held.1));
    // The store keeps the proof, and these clones of the locks with it, until its transaction
    // has ended, so a caller dropped while it waits cannot free the name before the commit.
    let proof = {
        let (admitted, file, name) = (Arc::clone(&admitted), Arc::clone(&file), current.to_owned());
        move || admitted.proves(&name, &file)
    };
    let removed = settings
        .board_identity_remove_proven(current, proof)
        .await
        .map_err(store)?
        // A lock in a folder the path no longer names, or on a file its name no longer leads
        // to, is one no serve reads: deleting under it would let a serve bind halfway.
        .map_err(io("check", dir))?;
    drop((admitted, file));
    Ok(removed)
}

/// Takes the session bound as `given` off the board, in `dir` (the data root's board
/// sessions folder): its identity and the id kept for it as a writer go together, so the next
/// session or writer under the name gets a new id. What it wrote keeps its text and the id it
/// was written under. It takes the locks and the one write transaction
/// [`remove_free_living_board_identity`] takes, and refuses more: a name not on the board, an
/// alias, a name aliases still stand for, and the person's name, each read before the locks
/// and again under them. A refusal or a failure deletes nothing.
///
/// # Errors
/// [`BoardNameRemoveError::InvalidName`], [`BoardNameRemoveError::NotOnBoard`],
/// [`BoardNameRemoveError::Alias`], [`BoardNameRemoveError::AliasTarget`] and
/// [`BoardNameRemoveError::Person`] for a name it does not take off;
/// [`BoardNameRemoveError::Held`] naming a living session;
/// [`BoardNameRemoveError::HeldByAgent`] naming the record of an agent Hylla started;
/// [`BoardNameRemoveError::NamesChanging`] when the admission lock stays held;
/// [`BoardNameRemoveError::Store`] and [`BoardNameRemoveError::Io`] when settings.db, the
/// folder or a lock file cannot be used, or the locks cannot be proven.
pub async fn remove_board_name(
    settings: &SettingsDb,
    dir: &Path,
    given: &str,
) -> Result<crate::BoardIdentity, BoardNameRemoveError> {
    remove_board_name_with(settings, dir, given, || async {}).await
}

/// [`remove_board_name`], running `inside` once both locks are held, before the names are
/// read again, so a test can change them there.
pub(crate) async fn remove_board_name_with<F, Fut>(
    settings: &SettingsDb,
    dir: &Path,
    given: &str,
    inside: F,
) -> Result<crate::BoardIdentity, BoardNameRemoveError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = ()>,
{
    if !hylla_config::is_board_name(given) {
        return Err(BoardNameRemoveError::InvalidName {
            name: given.to_owned(),
        });
    }
    let store = |source| BoardNameRemoveError::Store {
        name: given.to_owned(),
        source: Box::new(source),
    };
    // Read before the locks too, so a name that is not removable makes no lock file.
    refuse_unremovable(&settings.board_names().await.map_err(store)?, given)?;
    let held = admit_and_lock(dir, given, Locked::Cleared, &mut || async {})
        .await
        .map_err(BoardNameRemoveError::from_claim)?;
    inside().await;
    let names = settings.board_names().await.map_err(store)?;
    refuse_unremovable(&names, given)?;
    remove_held(settings, dir, given, &names, given, held)
        .await
        .map_err(BoardNameRemoveError::from_claim)?
        .ok_or_else(|| BoardNameRemoveError::NotOnBoard {
            name: given.to_owned(),
        })
}

/// Refuses `given` when `names` say it is not a session this removal takes off.
fn refuse_unremovable(names: &crate::BoardNames, given: &str) -> Result<(), BoardNameRemoveError> {
    let name = given.to_owned();
    let the_person = hylla_config::BOARD_PERSON;
    if given == the_person || given == names.current(the_person) {
        return Err(BoardNameRemoveError::Person { name });
    }
    if let Some(of) = names.aliases().get(given) {
        return Err(BoardNameRemoveError::Alias {
            name,
            of: of.clone(),
        });
    }
    let aliases: Vec<String> = names
        .aliases()
        .iter()
        .filter(|(_, to)| to.as_str() == given)
        .map(|(alias, _)| alias.clone())
        .collect();
    if !aliases.is_empty() {
        return Err(BoardNameRemoveError::AliasTarget { name, aliases });
    }
    if names.identity(given).is_none() {
        return Err(BoardNameRemoveError::NotOnBoard { name });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::testing::{end, held_by_record, store_with_type};
    use super::*;
    use std::sync::Arc;
    use tokio::sync::Barrier;

    #[test]
    fn two_first_admissions_can_create_the_same_lock_file() {
        let root = tempfile::tempdir().expect("root");
        let dir = root.path().join("sessions");
        let start = std::sync::Barrier::new(2);
        let admit = || {
            start.wait();
            drop(hold_names_changing(&dir).expect("admission"));
        };
        std::thread::scope(|scope| {
            scope.spawn(admit);
            admit();
        });
    }

    #[tokio::test]
    async fn reserved_system_name_cannot_be_claimed() {
        let db = SettingsDb::open_in_memory().await.expect("settings");
        let dir = tempfile::tempdir().expect("sessions");
        for kind in ["lock", "serve", "agent"] {
            for name in ["system", "system-helper"] {
                let result = match kind {
                    "lock" => claim_board_name(dir.path(), name),
                    "serve" => claim_living_board_name(&db, dir.path(), name, name).await,
                    _ => claim_living_agent_name(&db, dir.path(), name, name).await,
                };
                assert_eq!(
                    result.is_ok(),
                    name != "system",
                    "{kind} {name}: {result:?}"
                );
            }
        }
        for (given, resolved) in [("system", "helper"), ("helper", "system")] {
            assert!(
                matches!(claim_living_agent_name(&db, dir.path(), given, resolved).await,
                Err(BoardNameClaimError::InvalidName { name }) if name == "system")
            );
        }
    }

    /// Neither the name's lock nor the admission lock is held.
    fn both_let_go(dir: &Path, name: &str) {
        drop(claim_board_name(dir, name).expect("the name's lock is let go"));
        drop(hold_names_changing(dir).expect("the admission lock is let go"));
    }

    /// Reads under the admission lock stay in the folder it opened: once the
    /// path names another folder, a lock held in the opened one still reads
    /// held and is still listed, and the check says the path changed. A name
    /// with no lock file in the opened folder reads free.
    #[cfg(unix)]
    #[test]
    fn reads_under_the_admission_lock_stay_in_the_folder_it_opened() {
        let root = tempfile::tempdir().expect("tempdir");
        let dir = root.path().join("sessions");
        let held = claim_board_name(&dir, "a").expect("a serve holds a");
        let changing = hold_names_changing(&dir).expect("admission");
        assert_eq!(changing.seen("b"), LockSeen::Free, "no lock file for b");
        changing.check().expect("the path names the opened folder");
        let moved = root.path().join("moved");
        std::fs::rename(&dir, &moved).expect("move the folder away");
        std::fs::create_dir(&dir).expect("another folder in its place");
        assert_eq!(
            changing.seen("a"),
            LockSeen::Held,
            "read in the opened folder"
        );
        assert_eq!(changing.lock_names().expect("listed"), ["a"]);
        assert!(changing.check().is_err(), "the path names another folder");
        drop((changing, held));
    }

    /// A folder swapped while a serve is inside its bind refuses the bind:
    /// its locks stand in the moved folder, where no writer reads. It keeps
    /// no lock, and makes nothing in the folder now at the path.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_folder_swapped_inside_a_serves_bind_refuses_the_bind() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let root = tempfile::tempdir().expect("tempdir");
        let (dir, moved) = (root.path().join("sessions"), root.path().join("moved"));
        let inside = {
            let (dir, moved) = (dir.clone(), moved.clone());
            move || async move {
                std::fs::rename(&dir, &moved).expect("move the folder away");
                std::fs::create_dir(&dir).expect("another folder in its place");
            }
        };
        assert!(matches!(
            claim_living_with(&db, &dir, "orch", "orch", || async {}, inside).await,
            Err(BoardNameClaimError::Io { op: "check", .. })
        ));
        assert_eq!(std::fs::read_dir(&dir).expect("entries").count(), 0);
        both_let_go(&moved, "orch");
    }

    /// A name's lock file, or the admission file, replaced while a serve is inside its bind
    /// refuses the bind: the lock it holds is on a file its name no longer leads to. Fails when
    /// the bind checks only the folder: the bind succeeds and holds no lock a reader sees.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_lock_file_replaced_inside_a_serves_bind_refuses_the_bind() {
        for leaf in ["orch.lock", ADMISSION_FILE] {
            let db = SettingsDb::open_in_memory().await.expect("open");
            let root = tempfile::tempdir().expect("tempdir");
            let dir = root.path().join("sessions");
            let inside = {
                let dir = dir.clone();
                move || async move {
                    std::fs::write(dir.join("other"), "").expect("other");
                    std::fs::rename(dir.join("other"), dir.join(leaf)).expect("replace");
                }
            };
            let bound = claim_living_with(&db, &dir, "orch", "orch", || async {}, inside).await;
            assert!(
                matches!(bound, Err(BoardNameClaimError::Io { op: "check", .. })),
                "{leaf}: {bound:?}"
            );
            both_let_go(&dir, "orch");
        }
    }

    /// A lock file replaced or removed after it was opened is not the one
    /// that was read; one left as it was is.
    #[cfg(unix)]
    #[test]
    fn a_lock_file_changed_after_its_open_is_caught() {
        let root = tempfile::tempdir().expect("tempdir");
        let folder = anchored::Folder::at(root.path()).expect("open");
        drop(folder.create("a.lock").expect("a.lock"));
        let file = folder.open("a.lock").expect("open").expect("present");
        folder.still("a.lock", &file).expect("unchanged");
        std::fs::write(root.path().join("other"), "").expect("other");
        std::fs::rename(root.path().join("other"), root.path().join("a.lock")).expect("replace");
        assert!(folder.still("a.lock", &file).is_err(), "replaced");
        let file = folder.open("a.lock").expect("open").expect("present");
        std::fs::remove_file(root.path().join("a.lock")).expect("remove");
        assert!(folder.still("a.lock", &file).is_err(), "removed");
    }

    /// A symlink in the folder's place is never followed: the admission lock
    /// is refused there, and a serve binding there is refused.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_symlink_in_the_folders_place_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let root = tempfile::tempdir().expect("tempdir");
        let real = root.path().join("real");
        std::fs::create_dir(&real).expect("real folder");
        let link = root.path().join("sessions");
        std::os::unix::fs::symlink(&real, &link).expect("symlink");
        assert!(matches!(
            hold_names_changing(&link),
            Err(BoardNameClaimError::Io { op: "open", .. })
        ));
        assert!(matches!(
            claim_living_board_name(&db, &link, "orch", "orch").await,
            Err(BoardNameClaimError::Io { op: "open", .. })
        ));
        assert_eq!(
            std::fs::read_dir(&real).expect("entries").count(),
            0,
            "nothing was made through the symlink"
        );
    }

    /// No legal board name's lock file can be the admission file: not any
    /// short name over the whole legal set, not the file's own stem, not in
    /// any case.
    #[test]
    fn the_admission_file_is_no_legal_names_lock_file() {
        let legal: Vec<char> = (0..=127u8)
            .map(char::from)
            .filter(|c| hylla_config::is_board_name_char(*c))
            .collect();
        let mut names: Vec<String> = Vec::new();
        let mut last: Vec<String> = vec![String::new()];
        for _ in 0..3 {
            last = last
                .iter()
                .flat_map(|n| legal.iter().map(move |c| format!("{n}{c}")))
                .collect();
            names.extend(last.iter().cloned());
        }
        let stem_len = ADMISSION_FILE.len().saturating_sub(".lock".len());
        let stem = ADMISSION_FILE[..stem_len].to_ascii_lowercase();
        let whole = ADMISSION_FILE.to_ascii_lowercase();
        names.extend([stem, whole, "names-changing".to_owned()]);
        for name in names.iter().filter(|n| hylla_config::is_board_name(n)) {
            let file = format!("{name}.lock");
            assert!(
                !file.eq_ignore_ascii_case(ADMISSION_FILE),
                "{name:?}'s lock file is the admission file"
            );
            assert_ne!(
                lock_path(Path::new("/x"), name).file_name(),
                Some(std::ffi::OsStr::new(ADMISSION_FILE))
            );
        }
    }

    /// A name a record holds, under its own spelling or another of the same
    /// session, is bound by a serve: a record is metadata, which no serve
    /// reads. The bound serve holds the name's lock, so a second serve is
    /// refused naming it, and each record still holds its name. Fails when a
    /// serve reads the agent records.
    #[tokio::test]
    async fn a_serve_binds_a_name_a_record_holds_by_every_spelling() {
        let (db, type_id) = store_with_type().await;
        let dir = tempfile::tempdir().expect("tempdir");
        db.setting_set(
            crate::BOARD_ALIASES_KEY,
            &serde_json::json!({"aliases": {"orchestrator": "orch", "b-old": "b-new"}}),
        )
        .await
        .expect("aliases");
        held_by_record(&db, &type_id, "aaaaaa", "orch").await;
        held_by_record(&db, &type_id, "bbbbbb", "b-old").await;
        for (given, resolved) in [
            ("orch", "orch"),
            ("orchestrator", "orch"),
            ("b-new", "b-new"),
        ] {
            let bound = claim_living_board_name(&db, dir.path(), given, resolved)
                .await
                .unwrap_or_else(|e| panic!("{given}: a serve binds, got {e:?}"));
            assert_eq!(bound.name(), resolved);
            match claim_board_name(dir.path(), resolved) {
                Err(BoardNameClaimError::Taken {
                    holder: Some(holder),
                    ..
                }) => assert_eq!(holder.pid, std::process::id()),
                other => panic!("{given}: the bound serve holds its name, got {other:?}"),
            }
            drop(hold_names_changing(dir.path()).expect("admission let go after a bind"));
            drop(bound);
            both_let_go(dir.path(), resolved);
        }
        for record in ["orch", "b-old"] {
            assert!(
                db.agent_record_holding_name(record)
                    .await
                    .expect("records")
                    .is_some(),
                "{record}: the record still holds its name"
            );
        }
    }

    /// A serve whose name another serve holds is refused naming that serve,
    /// and lets the admission lock go between its looks, so a serve on
    /// another name binds while it waits. Once refused, it holds no lock.
    #[tokio::test]
    async fn a_serve_waiting_on_a_held_name_keeps_no_other_name_out() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let dir = tempfile::tempdir().expect("tempdir");
        let held = claim_board_name(dir.path(), "a").expect("a serve holds a");
        type Bound = Result<BoardNameClaim, BoardNameClaimError>;
        let other: Arc<tokio::sync::Mutex<Vec<Bound>>> = Arc::default();
        let between = {
            let (db, path, other) = (db.clone(), dir.path().to_path_buf(), Arc::clone(&other));
            move || {
                let (db, path, other) = (db.clone(), path.clone(), Arc::clone(&other));
                async move {
                    let mut other = other.lock().await;
                    if other.is_empty() {
                        other.push(claim_living_board_name(&db, &path, "b", "b").await);
                    }
                }
            }
        };
        match claim_living_with(&db, dir.path(), "a", "a", between, || async {}).await {
            Err(BoardNameClaimError::Taken {
                name,
                holder: Some(holder),
            }) => {
                assert_eq!(name, "a");
                assert_eq!(holder.pid, std::process::id());
            }
            other => panic!("expected Taken, got {other:?}"),
        }
        let bound = other
            .lock()
            .await
            .pop()
            .expect("b was tried while a waited");
        let bound = bound.expect("b binds while a waits");
        assert_eq!(bound.name(), "b");
        drop((held, bound));
        both_let_go(dir.path(), "a");
    }

    /// Names that cannot be read refuse the bind and leave no lock held.
    #[tokio::test]
    async fn an_unreadable_store_refuses_and_lets_go() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let dir = tempfile::tempdir().expect("tempdir");
        db.setting_set(
            crate::BOARD_ALIASES_KEY,
            &serde_json::json!({"aliases": 42}),
        )
        .await
        .expect("a row no reader takes");
        assert!(matches!(
            claim_living_board_name(&db, dir.path(), "orch", "orch").await,
            Err(BoardNameClaimError::Store { .. })
        ));
        both_let_go(dir.path(), "orch");
    }

    /// A name that means another session than the caller read is refused,
    /// and no lock stays held.
    #[tokio::test]
    async fn a_name_whose_meaning_changed_after_the_callers_read_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let dir = tempfile::tempdir().expect("tempdir");
        let resolved = db
            .board_names()
            .await
            .expect("names")
            .current("a")
            .to_owned();
        db.setting_set(
            crate::BOARD_ALIASES_KEY,
            &serde_json::json!({"aliases": {"a": "b"}}),
        )
        .await
        .expect("alias");
        match claim_living_board_name(&db, dir.path(), "a", &resolved).await {
            Err(BoardNameClaimError::IdentityChanged { given, was, now }) => {
                assert_eq!(
                    (given.as_str(), was.as_str(), now.as_str()),
                    ("a", "a", "b")
                );
            }
            other => panic!("expected IdentityChanged, got {other:?}"),
        }
        both_let_go(dir.path(), "a");
    }

    /// The person's name is refused to an agent's claim, by the name itself and by the name a
    /// renamed person goes by, and the claim holds no lock afterwards. The rename lands inside
    /// the claim's hold, after the caller read the names and found no person. A serve's claim
    /// still holds the person's name. Fails when the agent's claim reads the person rule only
    /// before it holds the locks, as its caller does, or when a serve's claim refuses the person.
    #[tokio::test]
    async fn a_name_that_became_the_persons_inside_the_claim_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let dir = tempfile::tempdir().expect("tempdir");
        match claim_living_agent_name(&db, dir.path(), "developer", "developer").await {
            Err(BoardNameClaimError::Person { name }) => assert_eq!(name, "developer"),
            other => panic!("expected Person, got {other:?}"),
        }
        both_let_go(dir.path(), "developer");
        let serve = claim_living_board_name(&db, dir.path(), "developer", "developer")
            .await
            .expect("a serve holds the person's name");
        drop(serve);

        let names = db.board_names().await.expect("names");
        let resolved = names.current("evan").to_owned();
        assert_ne!(
            names.current(hylla_config::BOARD_PERSON),
            resolved,
            "the caller's read finds no person"
        );
        let rename = {
            let db = db.clone();
            move || async move {
                db.setting_set(
                    crate::BOARD_ALIASES_KEY,
                    &serde_json::json!({"aliases": {"developer": "evan"}}),
                )
                .await
                .expect("the person renamed");
            }
        };
        let refused = PersonName::Refused;
        match claim_living_ruled(
            &db,
            dir.path(),
            "evan",
            &resolved,
            refused,
            || async {},
            rename,
        )
        .await
        {
            Err(BoardNameClaimError::Person { name }) => assert_eq!(name, "evan"),
            other => panic!("expected Person, got {other:?}"),
        }
        both_let_go(dir.path(), "evan");
    }

    /// A name one serve holds is refused to the next, which is told who
    /// holds it, and its session cannot be taken off the board, which keeps
    /// it; once the holder lets go, the name is free again. A name no file
    /// may carry is refused.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_held_name_is_refused_naming_its_holder_until_it_is_let_go() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.board_identity_bind("orch", "u-orch")
            .await
            .expect("bind");
        let dir = tempfile::tempdir().expect("tempdir");
        let first = claim_board_name(dir.path(), "orch").expect("first");
        assert_eq!(first.name(), "orch");
        for refused in [
            claim_board_name(dir.path(), "orch").map(drop),
            remove_free_living_board_identity(&db, dir.path(), "orch")
                .await
                .map(drop),
        ] {
            match refused {
                Err(BoardNameClaimError::Taken {
                    name,
                    holder: Some(holder),
                }) => {
                    assert_eq!(name, "orch");
                    assert_eq!(holder.pid, std::process::id());
                }
                other => panic!("expected Taken with its holder, got {other:?}"),
            }
        }
        assert!(
            db.board_identity("orch").await.expect("read").is_some(),
            "a connected session stays"
        );
        claim_board_name(dir.path(), "planner").expect("another name is free");
        drop(first);
        claim_board_name(dir.path(), "orch").expect("free once let go");
        assert!(matches!(
            claim_board_name(dir.path(), "../orch"),
            Err(BoardNameClaimError::InvalidName { .. })
        ));
    }

    mod real_wait {
        use super::*;

        /// While the board's names are being changed for the whole wait, a bind
        /// is refused by name, never made; once they are not, it binds.
        #[tokio::test]
        async fn a_bind_that_waits_out_its_bound_is_refused_by_name() {
            let db = SettingsDb::open_in_memory().await.expect("open");
            let dir = tempfile::tempdir().expect("tempdir");
            let changing = hold_names_changing(dir.path()).expect("admission");
            match claim_living_board_name(&db, dir.path(), "orch", "orch").await {
                Err(BoardNameClaimError::NamesChanging { path }) => {
                    assert_eq!(path, dir.path().join(ADMISSION_FILE));
                }
                other => panic!("expected NamesChanging, got {other:?}"),
            }
            drop(claim_board_name(dir.path(), "orch").expect("no name lock kept"));
            drop(changing);
            drop(
                claim_living_board_name(&db, dir.path(), "orch", "orch")
                    .await
                    .expect("binds once the names are not changing"),
            );
        }

        /// A claim made while the person holds the name to take its session off
        /// the board waits the removal out instead of being refused. Fails when
        /// a claim looks at a held name only once.
        #[cfg(unix)]
        #[tokio::test]
        async fn a_claim_waits_out_a_removal() {
            let db = SettingsDb::open_in_memory().await.expect("open");
            db.board_identity_bind("orch", "u-orch")
                .await
                .expect("bind");
            let dir = tempfile::tempdir().expect("tempdir");
            type Waiting = std::thread::JoinHandle<Result<BoardNameClaim, BoardNameClaimError>>;
            let waiting: Arc<std::sync::Mutex<Option<Waiting>>> = Arc::default();
            let inside = {
                let (path, waiting) = (dir.path().to_path_buf(), Arc::clone(&waiting));
                move || async move {
                    let claim = std::thread::spawn(move || claim_board_name(&path, "orch"));
                    *waiting.lock().expect("waiting") = Some(claim);
                    tokio::task::spawn_blocking(|| std::thread::sleep(RETRY_GAP * 3))
                        .await
                        .expect("join");
                }
            };
            remove_free_living_with(&db, dir.path(), "orch", inside)
                .await
                .expect("removed")
                .expect("a bound session");
            let claim = waiting
                .lock()
                .expect("waiting")
                .take()
                .expect("a claim waited");
            drop(
                claim
                    .join()
                    .expect("join")
                    .expect("claimed once the removal ended"),
            );
        }
    }

    /// Whether `name`'s identity row and its writer's id row are stored.
    async fn rows_of(db: &SettingsDb, name: &str) -> (bool, bool) {
        let mut stored = [false; 2];
        for (at, prefix) in [
            crate::BOARD_IDENTITY_KEY_PREFIX,
            crate::BOARD_AUTHOR_KEY_PREFIX,
        ]
        .into_iter()
        .enumerate()
        {
            stored[at] = db
                .setting_get(&format!("{prefix}{name}"))
                .await
                .expect("read")
                .is_some();
        }
        (stored[0], stored[1])
    }

    /// Binds `name` after it wrote under `id`, so both of its rows are stored.
    async fn bound_writer(db: &SettingsDb, name: &str, id: &str) {
        assert_eq!(db.board_author_id(name, id).await.expect("writer"), id);
        let bound = db
            .board_identity_bind(name, "u-unused")
            .await
            .expect("bind");
        assert_eq!(bound.uuid, id, "the bind keeps the id it wrote under");
        assert_eq!(rows_of(db, name).await, (true, true));
    }

    /// A name an agent record holds, under its own spelling or another of the
    /// same session, cannot be taken off the board by any spelling: the
    /// refusal names the record, both of the session's rows stay, and no lock
    /// is kept. Once the record ends the removal takes both rows, and a later
    /// writer under the name gets a new id. Fails when the removal reads no
    /// record, or only the record of the spelling it was given.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_name_a_record_holds_cannot_be_removed_by_any_spelling() {
        let (db, type_id) = store_with_type().await;
        let dir = tempfile::tempdir().expect("tempdir");
        db.setting_set(
            crate::BOARD_ALIASES_KEY,
            &serde_json::json!({"aliases": {"orchestrator": "orch", "b-old": "b-new"}}),
        )
        .await
        .expect("aliases");
        bound_writer(&db, "orch", "u-orch").await;
        bound_writer(&db, "b-new", "u-b").await;
        let orch = held_by_record(&db, &type_id, "aaaaaa", "orch").await;
        let old = held_by_record(&db, &type_id, "bbbbbb", "b-old").await;
        for (given, current, record) in [
            ("orch", "orch", ("orch", "aaaaaa")),
            ("orchestrator", "orch", ("orch", "aaaaaa")),
            ("b-new", "b-new", ("b-old", "bbbbbb")),
        ] {
            match remove_free_living_board_identity(&db, dir.path(), given).await {
                Err(BoardNameClaimError::HeldByRecord {
                    name,
                    record_name,
                    short_id,
                }) => {
                    assert_eq!(name, given);
                    assert_eq!((record_name.as_str(), short_id.as_str()), record);
                }
                other => panic!("{given}: expected HeldByRecord, got {other:?}"),
            }
            assert_eq!(
                rows_of(&db, current).await,
                (true, true),
                "{given}: both rows stay"
            );
            both_let_go(dir.path(), current);
        }
        end(&db, &orch).await;
        end(&db, &old).await;
        let removed = remove_free_living_board_identity(&db, dir.path(), "orchestrator")
            .await
            .expect("free once the record ended")
            .expect("a bound session");
        assert_eq!(
            (removed.name.as_str(), removed.uuid.as_str()),
            ("orch", "u-orch")
        );
        assert_eq!(rows_of(&db, "orch").await, (false, false));
        both_let_go(dir.path(), "orch");
        assert_eq!(
            db.board_author_id("orch", "u-next").await.expect("writer"),
            "u-next",
            "no later writer inherits the removed id"
        );
        assert!(
            remove_free_living_board_identity(&db, dir.path(), "b-new")
                .await
                .expect("free once the record ended")
                .is_some()
        );
        assert!(
            remove_free_living_board_identity(&db, dir.path(), "b-new")
                .await
                .expect("read")
                .is_none(),
            "a session taken off is gone"
        );
    }

    /// While a removal holds a name, a rival claim made from inside the hold
    /// waits and is refused naming no holder: the last holder's words are
    /// cleared as soon as the lock is taken, before anything is read. Fails
    /// when they are cleared later or never: the rival is told of a serve that
    /// ended.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_removal_names_no_holder_while_it_holds_the_name() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.board_identity_bind("orch", "u-orch")
            .await
            .expect("bind");
        let dir = tempfile::tempdir().expect("tempdir");
        // A serve that ended said who it was.
        drop(claim_board_name(dir.path(), "orch").expect("a serve"));
        let seen: Arc<std::sync::Mutex<Option<Result<(), BoardNameClaimError>>>> = Arc::default();
        let inside = {
            let (path, seen) = (dir.path().to_path_buf(), Arc::clone(&seen));
            move || async move {
                let rival =
                    tokio::task::spawn_blocking(move || claim_board_name(&path, "orch").map(drop))
                        .await
                        .expect("join");
                *seen.lock().expect("seen") = Some(rival);
            }
        };
        let removed = remove_free_living_with(&db, dir.path(), "orch", inside)
            .await
            .expect("removed");
        assert!(removed.is_some());
        let rival = seen.lock().expect("seen").take();
        match rival {
            Some(Err(BoardNameClaimError::Taken { name, holder: None })) => {
                assert_eq!(name, "orch");
            }
            other => panic!("expected Taken naming no holder, got {other:?}"),
        }
        both_let_go(dir.path(), "orch");
    }

    /// A record saved while a removal is inside its hold, after it took the
    /// lock and before it read the records, stops the removal, and both rows
    /// stay. Fails when the removal reads the records before it holds the
    /// lock.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_record_saved_inside_a_removal_stops_it() {
        let (db, type_id) = store_with_type().await;
        bound_writer(&db, "orch", "u-orch").await;
        let dir = tempfile::tempdir().expect("tempdir");
        let locked = Arc::new(Barrier::new(2));
        let go = Arc::new(Barrier::new(2));
        let removal = {
            let (db, dir) = (db.clone(), dir.path().to_path_buf());
            let (locked, go) = (Arc::clone(&locked), Arc::clone(&go));
            tokio::spawn(async move {
                remove_free_living_with(&db, &dir, "orch", move || async move {
                    locked.wait().await;
                    go.wait().await;
                })
                .await
            })
        };
        locked.wait().await;
        held_by_record(&db, &type_id, "aaaaaa", "orch").await;
        go.wait().await;
        assert!(
            matches!(
                removal.await.expect("join"),
                Err(BoardNameClaimError::HeldByRecord { .. })
            ),
            "the removal saw the record"
        );
        assert_eq!(rows_of(&db, "orch").await, (true, true));
        both_let_go(dir.path(), "orch");
    }

    /// An alias change cannot land while a removal holds the name: it waits
    /// for the admission lock and is refused, so the name the removal checked
    /// still means the session it deletes, and the session the alias would
    /// have meant keeps its identity. Once the removal ends, the same change
    /// lands. Fails when the removal does not hold the admission lock while
    /// it holds the name's lock.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_alias_change_cannot_land_inside_a_removal() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.setting_set(
            crate::BOARD_ALIASES_KEY,
            &serde_json::json!({"aliases": {"hylla-main": "orch"}}),
        )
        .await
        .expect("aliases");
        for name in ["orch", "planner"] {
            db.board_identity_bind(name, &format!("u-{name}"))
                .await
                .expect("bind");
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let retarget = crate::BoardAliases {
            aliases: [("hylla-main".to_owned(), "planner".to_owned())].into(),
        };
        let changed: Arc<tokio::sync::Mutex<Option<Result<(), SettingsError>>>> = Arc::default();
        let inside = {
            let (db, path) = (db.clone(), dir.path().to_path_buf());
            let (retarget, changed) = (retarget.clone(), Arc::clone(&changed));
            move || async move {
                *changed.lock().await = Some(db.board_aliases_set(&path, &retarget).await);
            }
        };
        let removed = remove_free_living_with(&db, dir.path(), "hylla-main", inside)
            .await
            .expect("removed")
            .expect("a bound session");
        assert_eq!(removed.name, "orch");
        let changed = changed.lock().await.take();
        assert!(
            matches!(changed, Some(Err(SettingsError::BoardNamesBusy { .. }))),
            "{changed:?}"
        );
        let names = db.board_names().await.expect("names");
        assert_eq!(
            names.current("hylla-main"),
            "orch",
            "the change did not land"
        );
        assert!(
            names.identity("planner").is_some(),
            "the other session keeps its identity"
        );
        db.board_aliases_set(dir.path(), &retarget)
            .await
            .expect("the change lands once the removal ended");
    }

    /// A removal whose hold cannot be proven, or whose names cannot be read,
    /// deletes nothing: a lock file replaced inside the hold refuses it as a
    /// failed check, a names row no reader takes refuses it as a store
    /// failure, both rows stay, and no lock is kept. Fails when the removal
    /// deletes before it proves the lock file or reads the names again.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_removal_that_cannot_be_proven_deletes_nothing() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        bound_writer(&db, "orch", "u-orch").await;
        let dir = tempfile::tempdir().expect("tempdir");
        let replace = {
            let dir = dir.path().to_path_buf();
            move || async move {
                std::fs::write(dir.join("other"), "").expect("other");
                std::fs::rename(dir.join("other"), dir.join("orch.lock")).expect("replace");
            }
        };
        let refused = remove_free_living_with(&db, dir.path(), "orch", replace).await;
        assert!(
            matches!(refused, Err(BoardNameClaimError::Io { op: "check", .. })),
            "{refused:?}"
        );
        assert_eq!(rows_of(&db, "orch").await, (true, true));
        both_let_go(dir.path(), "orch");

        let unreadable = {
            let db = db.clone();
            move || async move {
                db.setting_set(
                    crate::BOARD_ALIASES_KEY,
                    &serde_json::json!({"aliases": 42}),
                )
                .await
                .expect("a row no reader takes");
            }
        };
        let refused = remove_free_living_with(&db, dir.path(), "orch", unreadable).await;
        assert!(
            matches!(refused, Err(BoardNameClaimError::Store { .. })),
            "{refused:?}"
        );
        assert_eq!(rows_of(&db, "orch").await, (true, true));
        both_let_go(dir.path(), "orch");
    }
    /// Every settings row as `(key, value)`.
    async fn all_rows(db: &SettingsDb) -> Vec<(String, serde_json::Value)> {
        db.setting_list(None)
            .await
            .expect("rows")
            .items
            .into_iter()
            .map(|row| (row.key, row.value))
            .collect()
    }

    /// A name a session bound and nobody holds is taken off: both of its rows go, it is no
    /// longer on the board, and no other row of the store changes. A second removal is
    /// refused as not on the board. It fails when the removal deletes neither row, only one,
    /// or more than the two.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_free_name_is_taken_off_and_nothing_else_changes() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.setting_set(
            crate::BOARD_ALIASES_KEY,
            &serde_json::json!({"aliases": {"orchestrator": "orch"}}),
        )
        .await
        .expect("aliases");
        bound_writer(&db, "orch", "u-orch").await;
        bound_writer(&db, "test1", "u-test1").await;
        let dir = tempfile::tempdir().expect("tempdir");
        let before = all_rows(&db).await;
        let removed = remove_board_name(&db, dir.path(), "test1")
            .await
            .expect("removed");
        assert_eq!(
            (removed.name.as_str(), removed.uuid.as_str()),
            ("test1", "u-test1")
        );
        assert_eq!(rows_of(&db, "test1").await, (false, false));
        let gone = [
            format!("{}test1", crate::BOARD_IDENTITY_KEY_PREFIX),
            format!("{}test1", crate::BOARD_AUTHOR_KEY_PREFIX),
        ];
        let kept: Vec<_> = before
            .into_iter()
            .filter(|(key, _)| !gone.contains(key))
            .collect();
        assert_eq!(all_rows(&db).await, kept, "only the two rows went");
        let names = db.board_names().await.expect("names");
        assert!(names.identity("test1").is_none());
        match remove_board_name(&db, dir.path(), "test1").await {
            Err(BoardNameRemoveError::NotOnBoard { name }) => assert_eq!(name, "test1"),
            other => panic!("expected NotOnBoard, got {other:?}"),
        }
        both_let_go(dir.path(), "test1");
    }

    /// A name a living session holds is refused naming its holder, and both of its rows stay;
    /// once the session lets it go the removal takes it. It fails when the removal does not
    /// take the name's lock, or ignores that it is held.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_name_a_living_session_holds_is_not_taken_off() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        bound_writer(&db, "test1", "u-test1").await;
        let dir = tempfile::tempdir().expect("tempdir");
        let living = claim_board_name(dir.path(), "test1").expect("a living session");
        match remove_board_name(&db, dir.path(), "test1").await {
            Err(BoardNameRemoveError::Held {
                name,
                holder: Some(holder),
            }) => {
                assert_eq!(name, "test1");
                assert_eq!(holder.pid, std::process::id());
            }
            other => panic!("expected Held with its holder, got {other:?}"),
        }
        assert_eq!(rows_of(&db, "test1").await, (true, true));
        drop(living);
        remove_board_name(&db, dir.path(), "test1")
            .await
            .expect("taken off once let go");
        assert_eq!(rows_of(&db, "test1").await, (false, false));
        both_let_go(dir.path(), "test1");
    }

    /// A name the record of an agent Hylla started holds is refused naming the record, and
    /// both rows stay. It fails when the removal reads no agent record.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_name_an_agents_record_holds_is_not_taken_off() {
        let (db, type_id) = store_with_type().await;
        bound_writer(&db, "test1", "u-test1").await;
        let dir = tempfile::tempdir().expect("tempdir");
        let agent = held_by_record(&db, &type_id, "aaaaaa", "test1").await;
        match remove_board_name(&db, dir.path(), "test1").await {
            Err(BoardNameRemoveError::HeldByAgent {
                name,
                record_name,
                short_id,
            }) => {
                assert_eq!(
                    (name.as_str(), record_name.as_str(), short_id.as_str()),
                    ("test1", "test1", "aaaaaa")
                );
            }
            other => panic!("expected HeldByAgent, got {other:?}"),
        }
        assert_eq!(rows_of(&db, "test1").await, (true, true));
        both_let_go(dir.path(), "test1");
        end(&db, &agent).await;
        remove_board_name(&db, dir.path(), "test1")
            .await
            .expect("taken off once the agent ended");
        both_let_go(dir.path(), "test1");
    }

    /// A name that is not a board name, or that no session is bound as, is refused, and no
    /// lock file is made for it. It fails when the removal answers success for a name it
    /// did not take off.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_name_not_on_the_board_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(matches!(
            remove_board_name(&db, dir.path(), "ghost").await,
            Err(BoardNameRemoveError::NotOnBoard { .. })
        ));
        assert!(matches!(
            remove_board_name(&db, dir.path(), "Bad Name").await,
            Err(BoardNameRemoveError::InvalidName { .. })
        ));
        assert_eq!(std::fs::read_dir(dir.path()).expect("entries").count(), 0);
    }

    /// The person's own name, and the name the person goes by, are refused even when a row
    /// is bound as it, and the row stays. It fails when the removal does not check the
    /// person's name.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_persons_name_is_never_taken_off() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.setting_set(
            crate::BOARD_ALIASES_KEY,
            &serde_json::json!({"aliases": {"developer": "evan"}}),
        )
        .await
        .expect("aliases");
        bound_writer(&db, "evan", "u-evan").await;
        let dir = tempfile::tempdir().expect("tempdir");
        for given in [hylla_config::BOARD_PERSON, "evan"] {
            match remove_board_name(&db, dir.path(), given).await {
                Err(BoardNameRemoveError::Person { name }) => assert_eq!(name, given),
                other => panic!("{given}: expected Person, got {other:?}"),
            }
        }
        assert_eq!(rows_of(&db, "evan").await, (true, true));
    }

    /// An alias is refused naming what it stands for, and a name aliases stand for is
    /// refused naming them; the session keeps both rows and the aliases stay. It fails when
    /// the removal follows the alias, or takes off a name aliases still stand for.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_alias_and_a_name_aliases_stand_for_are_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.setting_set(
            crate::BOARD_ALIASES_KEY,
            &serde_json::json!({"aliases": {"old": "test1"}}),
        )
        .await
        .expect("aliases");
        bound_writer(&db, "test1", "u-test1").await;
        let dir = tempfile::tempdir().expect("tempdir");
        match remove_board_name(&db, dir.path(), "old").await {
            Err(BoardNameRemoveError::Alias { name, of }) => {
                assert_eq!((name.as_str(), of.as_str()), ("old", "test1"));
            }
            other => panic!("expected Alias, got {other:?}"),
        }
        match remove_board_name(&db, dir.path(), "test1").await {
            Err(BoardNameRemoveError::AliasTarget { name, aliases }) => {
                assert_eq!(name, "test1");
                assert_eq!(aliases, ["old"]);
            }
            other => panic!("expected AliasTarget, got {other:?}"),
        }
        assert_eq!(rows_of(&db, "test1").await, (true, true));
        let names = db.board_names().await.expect("names");
        assert_eq!(names.current("old"), "test1", "the alias stays");
    }

    /// A session whose row went after the removal's first read, while it took its locks, is
    /// refused as not on the board, and the removal deletes nothing more. It fails when the
    /// removal answers success for a row that is gone.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_name_gone_inside_the_hold_is_refused_as_not_on_the_board() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        bound_writer(&db, "test1", "u-test1").await;
        let dir = tempfile::tempdir().expect("tempdir");
        let gone = {
            let db = db.clone();
            move || async move {
                db.setting_delete(&format!("{}test1", crate::BOARD_IDENTITY_KEY_PREFIX))
                    .await
                    .expect("deleted inside the hold");
            }
        };
        assert!(matches!(
            remove_board_name_with(&db, dir.path(), "test1", gone).await,
            Err(BoardNameRemoveError::NotOnBoard { .. })
        ));
        assert_eq!(
            rows_of(&db, "test1").await,
            (false, true),
            "the writer's id stays"
        );
        both_let_go(dir.path(), "test1");
    }

    /// A name an alias came to stand for after the removal's first read, while it took its
    /// locks, is refused naming the alias, and both rows and the alias stay. It fails when the
    /// removal does not read the names again under its locks.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_name_an_alias_came_to_stand_for_inside_the_hold_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        bound_writer(&db, "test1", "u-test1").await;
        let dir = tempfile::tempdir().expect("tempdir");
        let aliased = {
            let db = db.clone();
            move || async move {
                db.setting_set(
                    crate::BOARD_ALIASES_KEY,
                    &serde_json::json!({"aliases": {"old": "test1"}}),
                )
                .await
                .expect("an alias set inside the hold");
            }
        };
        match remove_board_name_with(&db, dir.path(), "test1", aliased).await {
            Err(BoardNameRemoveError::AliasTarget { name, aliases }) => {
                assert_eq!(name, "test1");
                assert_eq!(aliases, ["old"]);
            }
            other => panic!("expected AliasTarget, got {other:?}"),
        }
        assert_eq!(rows_of(&db, "test1").await, (true, true));
        let names = db.board_names().await.expect("names");
        assert_eq!(names.current("old"), "test1", "the alias stays");
        both_let_go(dir.path(), "test1");
    }
}

/// Stores and records the tests of this crate's name holds share.
#[cfg(test)]
pub(crate) mod testing {
    use camino::Utf8PathBuf;

    use crate::{
        AgentTypeDeclaration, AgentTypeFreshOrKept, NewAgentRecord, SettingsDb, ShortId, WhenCutOff,
    };

    /// A database with one stored agent type, and that type's id.
    pub(crate) async fn store_with_type() -> (SettingsDb, String) {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let declared = AgentTypeDeclaration {
            name: "builder".to_owned(),
            constitutions: Vec::new(),
            lagom_limit: "builder".to_owned(),
            profile: String::new(),
            prompt_parts: Vec::new(),
            skills: Vec::new(),
            naming_rule: "{type}-{n}".to_owned(),
            start_folder_rule: "a fresh folder".to_owned(),
            working_folder_rule: "a lent checkout".to_owned(),
            when_cut_off: WhenCutOff::Offer,
            fresh_or_kept: AgentTypeFreshOrKept::FollowBoard,
            model: String::new(),
        };
        let created = db
            .agent_type_upsert(None, &declared.stated())
            .await
            .expect("a stored type");
        (db, created.id)
    }

    /// Saves a starting agent that holds `name`, and answers its short id.
    pub(crate) async fn held_by_record(
        db: &SettingsDb,
        type_id: &str,
        short_id: &str,
        name: &str,
    ) -> ShortId {
        let short_id = ShortId::parse(short_id).expect("a short id");
        db.agent_record_save(&NewAgentRecord {
            short_id: short_id.clone(),
            name: name.to_owned(),
            type_id: type_id.to_owned(),
            terminal: None,
            start_folder: Utf8PathBuf::from(format!("/agents/{short_id}")),
            hylla_made_start_folder: true,
            working_folder: None,
            started_at: time::OffsetDateTime::from_unix_timestamp(1_800_000_000).expect("a time"),
            host: None,
        })
        .await
        .expect("saved");
        short_id
    }

    /// Marks the agent living, then ended, so it holds its name no more.
    pub(crate) async fn end(db: &SettingsDb, short_id: &ShortId) {
        db.agent_record_mark_living(short_id).await.expect("living");
        db.agent_record_mark_ended(short_id, time::OffsetDateTime::now_utc())
            .await
            .expect("ended");
    }
}
