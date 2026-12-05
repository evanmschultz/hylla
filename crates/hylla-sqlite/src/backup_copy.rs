//! One checked copy of one database, made before its format changes.
//!
//! [`checked_copy`] copies a database into the folder `backups` beside it with
//! SQLite's online backup interface, checks the copy through a bare read-only
//! connection, and only then gives it its final name. A failure removes the
//! file this attempt made and names the [`Phase`] that failed. The source is
//! only ever opened read-only.
//!
//! Nothing calls it yet. The guard that runs it before an upgrade, the record
//! of copies, the lock and keeping one copy are later pieces of the contract
//! on card `contract-a-checked-backup-before-any-format-upgrade-2026-11-17`.
//!
//! **One snapshot.** The version, the application id and the row count of
//! each table are read inside one read transaction on the source connection,
//! and the backup runs inside that same transaction: SQLite's backup reuses a
//! read transaction already open on its source connection. So the counts the
//! copy is checked against describe exactly the state it copied, while another
//! connection writes. A test commits a row between the reads and the copy and
//! finds the copy without it.
//!
//! Every file-system, clock and random call goes through [`BackupEdge`], so the
//! order of the phases and the clean-up after each failure are tested with a
//! hand-written fake. SQLite reads and writes the real files itself.
//!
//! Only unix is supported: elsewhere [`checked_copy`] refuses with
//! [`Phase::Platform`] before it touches a file.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::backup::{Backup, StepResult};
use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};

/// The folder beside a database that holds its copies.
pub const FOLDER: &str = "backups";

/// The ending a copy's name carries until every check passed.
pub const PARTIAL: &str = ".partial";

/// The least free space a copy needs beyond the source's own bytes. The
/// margin is a tenth of those bytes, and never less than this. A copy is never
/// larger than the main file plus its write-ahead log; the margin keeps room
/// for the folder's own entries and for whatever else writes to that volume
/// meanwhile.
pub const SPACE_MARGIN_MIN: u64 = 16 * 1024 * 1024;

/// The tables whose rows are counted: every ordinary table, the shadow tables
/// that hold a text index's rows included. Not SQLite's own `sqlite_` tables,
/// and not a virtual table, whose module a bare connection may not have.
const TABLES: &str = r"SELECT name FROM sqlite_schema
    WHERE type = 'table'
      AND name NOT LIKE 'sqlite\_%' ESCAPE '\'
      AND sql NOT LIKE 'CREATE VIRTUAL TABLE%'
    ORDER BY name";

/// What a path itself is: a link is never followed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    File,
    Dir,
    Symlink,
    Other,
}

/// What the file system says about one path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileFacts {
    pub kind: FileKind,
    pub dev: u64,
    pub ino: u64,
    pub nlink: u64,
    pub uid: u32,
    /// The permission bits only.
    pub mode: u32,
    pub len: u64,
}

impl FileFacts {
    fn same_file(&self, other: &Self) -> bool {
        self.dev == other.dev && self.ino == other.ino
    }
}

/// Every call that reaches the file system, the clock or a random source.
pub trait BackupEdge {
    /// The facts of `path` itself, never of what a link points to; `None`
    /// when nothing is there.
    ///
    /// # Errors
    /// The file system's refusal.
    fn facts(&self, path: &Path) -> io::Result<Option<FileFacts>>;

    /// Creates the folder `path`, open to its owner only (0700).
    ///
    /// # Errors
    /// The file system's refusal, also when anything is already there.
    fn create_private_dir(&self, path: &Path) -> io::Result<()>;

    /// Creates `path` as a new empty file, readable by its owner only (0600),
    /// and says what it made.
    ///
    /// # Errors
    /// The file system's refusal, also when anything is already there, a link
    /// included.
    fn create_private_file(&self, path: &Path) -> io::Result<FileFacts>;

    /// Gives the file at `from` the name `to` in one step, only while no
    /// file has that name: it never replaces one.
    ///
    /// # Errors
    /// [`io::ErrorKind::AlreadyExists`] when the name is taken, else the file
    /// system's refusal.
    fn rename_no_replace(&self, from: &Path, to: &Path) -> io::Result<()>;

    /// Removes the file at `path`.
    ///
    /// # Errors
    /// The file system's refusal.
    fn remove_file(&self, path: &Path) -> io::Result<()>;

    /// Flushes the file at `path` to the disk.
    ///
    /// # Errors
    /// The file system's refusal.
    fn sync_file(&self, path: &Path) -> io::Result<()>;

    /// Flushes the folder `path`, its names, to the disk.
    ///
    /// # Errors
    /// The file system's refusal.
    fn sync_dir(&self, path: &Path) -> io::Result<()>;

    /// The bytes this user may still write on the volume that holds `dir`.
    ///
    /// # Errors
    /// The file system's refusal.
    fn free_bytes(&self, dir: &Path) -> io::Result<u64>;

    /// The user this process acts as.
    fn user(&self) -> u32;

    /// The time now in UTC, as letters and digits only, such as
    /// `20261204T152901Z`.
    fn utc_stamp(&self) -> String;

    /// A random part for a name, as letters and digits only.
    ///
    /// # Errors
    /// The random source's refusal.
    fn random_part(&self) -> io::Result<String>;
}

/// The step of making the copy that failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// This system is not one the copy supports.
    Platform,
    /// The source database: its file, its open, its version or its reads.
    Source,
    /// The folder `backups`.
    Folder,
    /// The free space on the folder's volume.
    Space,
    /// The new file for the copy, or its name.
    Create,
    /// SQLite's backup into the new file.
    Copy,
    /// Flushing the copy and its folder to the disk.
    Flush,
    /// The checks on the copy.
    Check,
    /// Reading the copy for its size and hash.
    Hash,
    /// Giving the copy its final name and flushing the folder.
    Publish,
}

impl fmt::Display for Phase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Platform => "the platform",
            Self::Source => "the source database",
            Self::Folder => "the backups folder",
            Self::Space => "the free space",
            Self::Create => "creating the copy's file",
            Self::Copy => "the copy",
            Self::Flush => "flushing the copy",
            Self::Check => "the copy's check",
            Self::Hash => "hashing the copy",
            Self::Publish => "naming the copy",
        })
    }
}

/// Why a phase failed. No variant's words hold database content or SQLite's
/// own detail text; the refusal underneath is the error's source.
#[derive(Debug, thiserror::Error)]
pub enum Why {
    #[error("only unix systems are supported")]
    Unsupported,
    #[error("the file system refused")]
    Io(#[source] io::Error),
    #[error("SQLite refused")]
    Sqlite(#[source] rusqlite::Error),
    #[error("it is missing")]
    Missing,
    #[error("it is a symbolic link")]
    Link,
    #[error("it is not a regular file")]
    NotFile,
    #[error("it is not a folder")]
    NotDir,
    #[error("it has {0} hard links, and only one is allowed")]
    HardLinks(u64),
    #[error("it belongs to user {owner}, not to this user ({user})")]
    NotOwned { owner: u32, user: u32 },
    #[error("others may read it or enter it (mode {mode:o})")]
    NotPrivate { mode: u32 },
    #[error("its version is {found}, not the expected {expected}")]
    Version { expected: i64, found: i64 },
    #[error("{need} bytes are needed and {free} are free")]
    Space { need: u64, free: u64 },
    #[error("the clock or the random source gave a name part that is not letters and digits")]
    NamePart(String),
    #[error("the backup did not finish in its one step ({0})")]
    Unfinished(&'static str),
    #[error("another file took the name while the copy was made")]
    Replaced,
    #[error("the integrity check did not say ok")]
    Integrity(String),
    #[error(
        "the copy breaks a foreign key in {copy} rows, the source in {original}, and they are not the same rows"
    )]
    ForeignKeys { original: usize, copy: usize },
    #[error("the copy's version is {copy}, the source's {original}")]
    CopyVersion { original: i64, copy: i64 },
    #[error("the copy's application id is {copy}, the source's {original}")]
    ApplicationId { original: i64, copy: i64 },
    #[error("the copy holds other tables than the source")]
    Tables {
        original: Vec<String>,
        copy: Vec<String>,
    },
    #[error("a table holds {copy} rows in the copy and {original} in the source")]
    Rows {
        table: String,
        original: i64,
        copy: i64,
    },
    #[error("a file already has the copy's final name")]
    FinalExists,
}

/// What became of the file a failed attempt made.
#[derive(Debug)]
pub enum PartialLeft {
    /// The attempt failed before it made a file.
    NoneMade,
    /// The file it made is removed.
    Removed,
    /// The file it made was already gone.
    Gone,
    /// Another file now has that name. It is not this attempt's, so it stays.
    NotOurs(PathBuf),
    /// The file it made could not be removed and is still at `path`.
    NotRemoved { path: PathBuf, cause: io::Error },
}

/// A copy that failed, the phase it failed in, and what became of its file.
#[derive(Debug, thiserror::Error)]
#[error("the checked copy failed at {phase}: {why}")]
pub struct CopyError {
    pub phase: Phase,
    #[source]
    pub why: Why,
    pub partial: PartialLeft,
}

/// A copy that passed every check and has its final name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckedCopy {
    pub path: PathBuf,
    /// The bytes read in the pass that made `sha256`.
    pub size: u64,
    /// The SHA-256 of every byte of the copy's file, lowercase hex, read in one
    /// pass after every check passed and before the copy got its final name.
    pub sha256: String,
    /// The source's `user_version`, read in the snapshot the copy holds.
    pub source_version: i64,
    /// The rows that break a foreign key in the source, read in the snapshot
    /// the copy holds; the copy breaks exactly the same rows.
    pub source_foreign_key_violations: usize,
    pub source_dev: u64,
    pub source_ino: u64,
}

/// Makes one checked copy of the database at `source`, whose
/// `user_version` must be `expected_version`, in the folder `backups`
/// beside it.
///
/// The copy is named `<name>.v<version>.<UTC time>.<random>.backup.db` and
/// carries the ending `.partial` until every check passed. The caller is
/// meant to hold the database's write lock; the copy does not depend on it,
/// since it reads one snapshot.
///
/// A write-ahead-log source whose `-wal` and `-shm` files are absent gets both
/// back from SQLite when it is opened, and they stay beside it after the copy.
///
/// # Errors
/// [`CopyError`], naming the phase that failed and what became of the file
/// this attempt made. The source's bytes are never written.
pub fn checked_copy(source: &Path, expected_version: i64) -> Result<CheckedCopy, CopyError> {
    #[cfg(unix)]
    {
        checked_copy_with(&RealEdge, source, expected_version)
    }
    #[cfg(not(unix))]
    {
        let _ = (source, expected_version);
        Err(CopyError {
            phase: Phase::Platform,
            why: Why::Unsupported,
            partial: PartialLeft::NoneMade,
        })
    }
}

/// [`checked_copy`] through the given edge.
///
/// # Errors
/// As [`checked_copy`].
pub fn checked_copy_with<E: BackupEdge + ?Sized>(
    edge: &E,
    source: &Path,
    expected_version: i64,
) -> Result<CheckedCopy, CopyError> {
    copy_and_clean(edge, source, expected_version, &mut || {})
}

/// The file this attempt created, and what it was when created.
struct Made {
    path: PathBuf,
    facts: FileFacts,
}

/// The state the copy is checked against: read from the source in the
/// snapshot the copy holds, and from the copy itself.
#[derive(Clone, Debug, PartialEq, Eq)]
struct State {
    version: i64,
    application_id: i64,
    rows: BTreeMap<String, i64>,
    /// Each row `PRAGMA foreign_key_check` gives, sorted.
    foreign_keys: Vec<ForeignKeyRow>,
}

/// A row that breaks a foreign key: its table, its rowid (none in a table
/// without rowids), the parent table and the key's number.
type ForeignKeyRow = (String, Option<i64>, String, i64);

pub(crate) type Failed = (Phase, Why);

fn copy_and_clean<E: BackupEdge + ?Sized>(
    edge: &E,
    source: &Path,
    expected_version: i64,
    before_backup: &mut dyn FnMut(),
) -> Result<CheckedCopy, CopyError> {
    let mut made = None;
    match attempt(edge, source, expected_version, &mut made, before_backup) {
        Ok(copy) => Ok(copy),
        Err((phase, why)) => Err(CopyError {
            phase,
            why,
            partial: remove_made(edge, made),
        }),
    }
}

fn io_in(phase: Phase) -> impl FnOnce(io::Error) -> Failed {
    move |error| (phase, Why::Io(error))
}

fn sql_in(phase: Phase) -> impl FnOnce(rusqlite::Error) -> Failed {
    move |error| (phase, Why::Sqlite(error))
}

fn attempt<E: BackupEdge + ?Sized>(
    edge: &E,
    source: &Path,
    expected_version: i64,
    made: &mut Option<Made>,
    before_backup: &mut dyn FnMut(),
) -> Result<CheckedCopy, Failed> {
    let source_facts = edge
        .facts(source)
        .map_err(io_in(Phase::Source))?
        .ok_or((Phase::Source, Why::Missing))?;
    match source_facts.kind {
        FileKind::File => {}
        FileKind::Symlink => return Err((Phase::Source, Why::Link)),
        FileKind::Dir | FileKind::Other => return Err((Phase::Source, Why::NotFile)),
    }
    if source_facts.nlink > 1 {
        return Err((Phase::Source, Why::HardLinks(source_facts.nlink)));
    }
    let name = source
        .file_name()
        .ok_or((Phase::Source, Why::NotFile))?
        .to_os_string();
    let dir = match source.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    };

    // The read transaction opened here stays open until the backup is done:
    // the backup reuses it, so the state read now is the state it copies.
    let reader = open_source(source).map_err(sql_in(Phase::Source))?;
    reader
        .execute_batch("BEGIN DEFERRED")
        .map_err(sql_in(Phase::Source))?;
    let original = read_state(&reader).map_err(sql_in(Phase::Source))?;
    // SQLite follows a link when it opens a path, so the name is read again: it
    // must still be the file whose facts were checked above.
    match edge.facts(source).map_err(io_in(Phase::Source))? {
        Some(now) if now.kind == FileKind::File && now.same_file(&source_facts) => {}
        _ => return Err((Phase::Source, Why::Replaced)),
    }
    if original.version != expected_version {
        return Err((
            Phase::Source,
            Why::Version {
                expected: expected_version,
                found: original.version,
            },
        ));
    }

    let backups = dir.join(FOLDER);
    prepare_folder(edge, &dir, &backups)?;

    let wal_len = edge
        .facts(&with_suffix(source, "-wal"))
        .map_err(io_in(Phase::Space))?
        .filter(|facts| facts.kind == FileKind::File)
        .map_or(0, |facts| facts.len);
    let bytes = source_facts.len.saturating_add(wal_len);
    let need = bytes.saturating_add((bytes / 10).max(SPACE_MARGIN_MIN));
    let free = edge.free_bytes(&backups).map_err(io_in(Phase::Space))?;
    if free < need {
        return Err((Phase::Space, Why::Space { need, free }));
    }

    let stamp = name_part(edge.utc_stamp())?;
    let random = name_part(edge.random_part().map_err(io_in(Phase::Create))?)?;
    let mut final_name = name;
    final_name.push(format!(".v{expected_version}.{stamp}.{random}.backup.db"));
    let final_path = backups.join(&final_name);
    let partial = backups.join(with_suffix(Path::new(&final_name), PARTIAL));
    let created = edge
        .create_private_file(&partial)
        .map_err(io_in(Phase::Create))?;
    *made = Some(Made {
        path: partial.clone(),
        facts: created,
    });

    before_backup();
    copy_pages(&reader, &partial).map_err(|why| (Phase::Copy, why))?;
    reader
        .execute_batch("COMMIT")
        .map_err(sql_in(Phase::Copy))?;
    reader
        .close()
        .map_err(|(_, error)| (Phase::Copy, Why::Sqlite(error)))?;

    match edge.facts(&partial).map_err(io_in(Phase::Copy))? {
        Some(now) if now.kind == FileKind::File && now.same_file(&created) && now.nlink == 1 => {}
        _ => return Err((Phase::Copy, Why::Replaced)),
    }
    edge.sync_file(&partial).map_err(io_in(Phase::Flush))?;
    edge.sync_dir(&backups).map_err(io_in(Phase::Flush))?;

    check_copy(&partial, &original).map_err(|why| (Phase::Check, why))?;
    let (size, sha256) = hash(&partial).map_err(io_in(Phase::Hash))?;

    edge.rename_no_replace(&partial, &final_path)
        .map_err(|error| match error.kind() {
            io::ErrorKind::AlreadyExists => (Phase::Publish, Why::FinalExists),
            _ => (Phase::Publish, Why::Io(error)),
        })?;
    if let Some(made) = made.as_mut() {
        made.path.clone_from(&final_path);
    }
    edge.sync_dir(&backups).map_err(io_in(Phase::Publish))?;

    Ok(CheckedCopy {
        path: final_path,
        size,
        sha256,
        source_version: original.version,
        source_foreign_key_violations: original.foreign_keys.len(),
        source_dev: source_facts.dev,
        source_ino: source_facts.ino,
    })
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path.as_os_str());
    name.push(suffix);
    PathBuf::from(name)
}

fn name_part(part: String) -> Result<String, Failed> {
    if part.is_empty() || part.len() > 64 || !part.bytes().all(|byte| byte.is_ascii_alphanumeric())
    {
        return Err((Phase::Create, Why::NamePart(part)));
    }
    Ok(part)
}

/// Readies the folder `backups`: made open to its owner only when absent,
/// and refused when it is a link, not a folder, someone else's, or open to
/// others.
pub(crate) fn prepare_folder<E: BackupEdge + ?Sized>(
    edge: &E,
    dir: &Path,
    backups: &Path,
) -> Result<(), Failed> {
    let facts = match edge.facts(backups).map_err(io_in(Phase::Folder))? {
        Some(facts) => facts,
        None => {
            edge.create_private_dir(backups)
                .map_err(io_in(Phase::Folder))?;
            edge.sync_dir(dir).map_err(io_in(Phase::Folder))?;
            edge.facts(backups)
                .map_err(io_in(Phase::Folder))?
                .ok_or((Phase::Folder, Why::Missing))?
        }
    };
    match facts.kind {
        FileKind::Dir => {}
        FileKind::Symlink => return Err((Phase::Folder, Why::Link)),
        FileKind::File | FileKind::Other => return Err((Phase::Folder, Why::NotDir)),
    }
    let user = edge.user();
    if facts.uid != user {
        return Err((
            Phase::Folder,
            Why::NotOwned {
                owner: facts.uid,
                user,
            },
        ));
    }
    if facts.mode & 0o077 != 0 {
        return Err((Phase::Folder, Why::NotPrivate { mode: facts.mode }));
    }
    Ok(())
}

/// Opens the source read-only. A link anywhere in the path is followed: a data
/// folder may sit under one, such as `/var` on macOS. The source's own name
/// is checked to be no link by its facts, before the open and after.
fn open_source(source: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open_with_flags(
        source,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    // A lock held elsewhere fails the copy at once; it is never waited out.
    conn.busy_timeout(Duration::ZERO)?;
    Ok(conn)
}

/// Copies every page in one backup step into the new, empty file.
fn copy_pages(reader: &Connection, partial: &Path) -> Result<(), Why> {
    let mut copy = Connection::open_with_flags(
        partial,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(Why::Sqlite)?;
    copy.busy_timeout(Duration::ZERO).map_err(Why::Sqlite)?;
    // The copy's own journal stays in memory, so no file appears beside it: the
    // file is new, and a failure removes it whole.
    copy.query_row("PRAGMA journal_mode = MEMORY", [], |row| {
        row.get::<_, String>(0)
    })
    .map_err(Why::Sqlite)?;
    let step = {
        let backup = Backup::new(reader, &mut copy).map_err(Why::Sqlite)?;
        backup.step(-1).map_err(Why::Sqlite)?
    };
    match step {
        StepResult::Done => {}
        StepResult::More => return Err(Why::Unfinished("more pages")),
        StepResult::Busy => return Err(Why::Unfinished("busy")),
        StepResult::Locked => return Err(Why::Unfinished("locked")),
        _ => return Err(Why::Unfinished("an unknown step result")),
    }
    copy.close().map_err(|(_, error)| Why::Sqlite(error))
}

/// Removes the file this attempt made, only while that name still holds the
/// very file it created. The removal is not flushed: a crash right after may
/// bring the name back, and the record of copies is what handles a leftover.
fn remove_made<E: BackupEdge + ?Sized>(edge: &E, made: Option<Made>) -> PartialLeft {
    let Some(made) = made else {
        return PartialLeft::NoneMade;
    };
    match edge.facts(&made.path) {
        Ok(None) => PartialLeft::Gone,
        Ok(Some(now)) if now.kind == FileKind::File && now.same_file(&made.facts) => {
            match edge.remove_file(&made.path) {
                Ok(()) => PartialLeft::Removed,
                Err(cause) => PartialLeft::NotRemoved {
                    path: made.path,
                    cause,
                },
            }
        }
        Ok(Some(_)) => PartialLeft::NotOurs(made.path),
        Err(cause) => PartialLeft::NotRemoved {
            path: made.path,
            cause,
        },
    }
}

/// The source's state, inside the read transaction the backup then reuses.
fn read_state(conn: &Connection) -> rusqlite::Result<State> {
    let version = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let application_id = conn.query_row("PRAGMA application_id", [], |row| row.get(0))?;
    let names = conn
        .prepare(TABLES)?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut rows = BTreeMap::new();
    for name in names {
        let sql = format!("SELECT count(*) FROM {}", quoted(&name));
        let count = conn.query_row(&sql, [], |row| row.get(0))?;
        rows.insert(name, count);
    }
    let mut foreign_keys = conn
        .prepare(r#"SELECT "table", rowid, parent, fkid FROM pragma_foreign_key_check"#)?
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<rusqlite::Result<Vec<ForeignKeyRow>>>()?;
    foreign_keys.sort();
    Ok(State {
        version,
        application_id,
        rows,
        foreign_keys,
    })
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Checks the copy through a connection that opens the file read-only and
/// immutable, with the bare binding: no store's code and no upgrade can run
/// on it, and it writes no file beside the copy.
fn check_copy(path: &Path, original: &State) -> Result<(), Why> {
    let conn = open_immutable(path).map_err(Why::Sqlite)?;
    let integrity = conn
        .prepare("PRAGMA integrity_check")
        .and_then(|mut statement| {
            statement
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .map_err(|error| match error.sqlite_error_code() {
            // A damaged page can stop the check itself: that is its answer.
            Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase) => {
                Why::Integrity(error.to_string())
            }
            _ => Why::Sqlite(error),
        })?;
    if integrity != ["ok"] {
        return Err(Why::Integrity(integrity.join("\n")));
    }
    let copy = read_state(&conn).map_err(Why::Sqlite)?;
    if copy.version != original.version {
        return Err(Why::CopyVersion {
            original: original.version,
            copy: copy.version,
        });
    }
    if copy.application_id != original.application_id {
        return Err(Why::ApplicationId {
            original: original.application_id,
            copy: copy.application_id,
        });
    }
    if !copy.rows.keys().eq(original.rows.keys()) {
        return Err(Why::Tables {
            original: original.rows.keys().cloned().collect(),
            copy: copy.rows.keys().cloned().collect(),
        });
    }
    if copy.foreign_keys != original.foreign_keys {
        return Err(Why::ForeignKeys {
            original: original.foreign_keys.len(),
            copy: copy.foreign_keys.len(),
        });
    }
    for (table, count) in &original.rows {
        let copied = copy.rows.get(table).copied().unwrap_or_default();
        if copied != *count {
            return Err(Why::Rows {
                table: table.clone(),
                original: *count,
                copy: copied,
            });
        }
    }
    Ok(())
}

fn open_immutable(path: &Path) -> rusqlite::Result<Connection> {
    let mut uri = String::from("file:");
    for byte in path.as_os_str().as_encoded_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'.' | b'_' | b'~') {
            uri.push(char::from(*byte));
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri.push_str("?mode=ro&immutable=1");
    let conn = Connection::open_with_flags(
        uri,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(Duration::ZERO)?;
    Ok(conn)
}

fn hash(path: &Path) -> io::Result<(u64, String)> {
    hash_of(std::fs::File::open(path)?)
}

/// The size and lowercase-hex SHA-256 of every byte `reader` gives.
pub(crate) fn hash_of(mut reader: impl Read) -> io::Result<(u64, String)> {
    let mut digest = Sha256::new();
    let mut buffer = vec![0_u8; 1 << 16];
    let mut size = 0_u64;
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
        size += read as u64;
    }
    let hex = digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok((size, hex))
}

#[cfg(unix)]
fn c_path(path: &Path) -> io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "the path holds a NUL byte"))
}

#[cfg(any(target_vendor = "apple", all(target_os = "linux", target_env = "gnu")))]
fn last_os_result(result: libc::c_int) -> io::Result<()> {
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(target_vendor = "apple")]
fn exclusive_rename(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (c_path(from)?, c_path(to)?);
    // SAFETY: both are NUL-terminated paths that live through the call.
    last_os_result(unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) })
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn exclusive_rename(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (c_path(from)?, c_path(to)?);
    // SAFETY: both are NUL-terminated paths that live through the call, and
    // AT_FDCWD makes renameat2 read them as plain paths.
    last_os_result(unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    })
}

#[cfg(all(
    unix,
    not(target_vendor = "apple"),
    not(all(target_os = "linux", target_env = "gnu"))
))]
fn exclusive_rename(from: &Path, to: &Path) -> io::Result<()> {
    link_rename(from, to)
}

/// Gives `from` the name `to` by a second link, which never replaces a file,
/// then removes the name `from`. When that removal fails, the new name is
/// removed again while it still holds the same file.
#[cfg(unix)]
fn link_rename(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    std::fs::hard_link(from, to)?;
    let Err(error) = std::fs::remove_file(from) else {
        return Ok(());
    };
    if let (Ok(old), Ok(new)) = (
        std::fs::symlink_metadata(from),
        std::fs::symlink_metadata(to),
    ) && (old.dev(), old.ino()) == (new.dev(), new.ino())
    {
        let _ = std::fs::remove_file(to);
    }
    Err(error)
}

/// The real edge, on a unix file system.
#[cfg(unix)]
#[derive(Clone, Copy, Debug, Default)]
pub struct RealEdge;

#[cfg(unix)]
fn facts_of(meta: &std::fs::Metadata) -> FileFacts {
    use std::os::unix::fs::MetadataExt;
    let kind = meta.file_type();
    FileFacts {
        kind: if kind.is_symlink() {
            FileKind::Symlink
        } else if kind.is_dir() {
            FileKind::Dir
        } else if kind.is_file() {
            FileKind::File
        } else {
            FileKind::Other
        },
        dev: meta.dev(),
        ino: meta.ino(),
        nlink: meta.nlink(),
        uid: meta.uid(),
        mode: meta.mode() & 0o7777,
        len: meta.len(),
    }
}

#[cfg(unix)]
impl BackupEdge for RealEdge {
    fn facts(&self, path: &Path) -> io::Result<Option<FileFacts>> {
        match std::fs::symlink_metadata(path) {
            Ok(meta) => Ok(Some(facts_of(&meta))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn create_private_dir(&self, path: &Path) -> io::Result<()> {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(0o700).create(path)
    }

    fn create_private_file(&self, path: &Path) -> io::Result<FileFacts> {
        use std::os::unix::fs::OpenOptionsExt;
        // `create_new` is O_CREAT with O_EXCL, which never follows a link.
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        Ok(facts_of(&file.metadata()?))
    }

    fn rename_no_replace(&self, from: &Path, to: &Path) -> io::Result<()> {
        match exclusive_rename(from, to) {
            Err(error)
                if error.raw_os_error().is_some_and(|code| {
                    [libc::EINVAL, libc::ENOTSUP, libc::EOPNOTSUPP, libc::ENOSYS].contains(&code)
                }) =>
            {
                // This file system has no exclusive rename.
                link_rename(from, to)
            }
            other => other,
        }
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        std::fs::remove_file(path)
    }

    fn sync_file(&self, path: &Path) -> io::Result<()> {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)?
            .sync_all()
    }

    fn sync_dir(&self, path: &Path) -> io::Result<()> {
        std::fs::File::open(path)?.sync_all()
    }

    fn free_bytes(&self, dir: &Path) -> io::Result<u64> {
        let c_path = c_path(dir)?;
        let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
        // SAFETY: `c_path` is a NUL-terminated path and `stat` has room for one
        // statvfs, which statvfs(3) fills when it returns 0.
        if unsafe { libc::statvfs(c_path.as_ptr(), stat.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: statvfs returned 0, so it filled `stat`.
        let stat = unsafe { stat.assume_init() };
        let free = u128::from(stat.f_bavail) * u128::from(stat.f_frsize);
        Ok(u64::try_from(free).unwrap_or(u64::MAX))
    }

    fn user(&self) -> u32 {
        // SAFETY: geteuid takes nothing and cannot fail.
        unsafe { libc::geteuid() }
    }

    fn utc_stamp(&self) -> String {
        let now = time::OffsetDateTime::now_utc();
        format!(
            "{:04}{:02}{:02}T{:02}{:02}{:02}Z",
            now.year(),
            u8::from(now.month()),
            now.day(),
            now.hour(),
            now.minute(),
            now.second()
        )
    }

    fn random_part(&self) -> io::Result<String> {
        Connection::open_in_memory()
            .and_then(|conn| {
                conn.query_row("SELECT lower(hex(randomblob(8)))", [], |row| row.get(0))
            })
            .map_err(io::Error::other)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    use super::*;

    const STAMP: &str = "20261204T152901Z";
    const RANDOM: &str = "0123456789abcdef";
    const FINAL: &str = "board.db.v7.20261204T152901Z.0123456789abcdef.backup.db";
    const PARTIAL_NAME: &str = "board.db.v7.20261204T152901Z.0123456789abcdef.backup.db.partial";
    const ROWS: i64 = 40;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Op {
        CreateDir,
        CreateFile,
        Rename,
        Remove,
        SyncFile,
        SyncDir,
        FreeBytes,
        Random,
    }

    /// The real file system under a temporary folder, with a fixed clock and
    /// random part, and answers or failures a test chooses.
    struct FakeEdge {
        real: RealEdge,
        /// Each entry fails the n-th call (from 1) of its kind.
        fail: Vec<(Op, usize)>,
        calls: RefCell<Vec<Op>>,
        free: Option<u64>,
        user: Option<u32>,
        random: String,
        /// A path whose facts read as these, whatever is there.
        pretend: Option<(PathBuf, FileFacts)>,
        /// Bytes another writer puts at the final name just before the rename.
        squat: Option<&'static [u8]>,
    }

    impl FakeEdge {
        fn new() -> Self {
            Self {
                real: RealEdge,
                fail: Vec::new(),
                calls: RefCell::new(Vec::new()),
                free: None,
                user: None,
                random: RANDOM.to_owned(),
                pretend: None,
                squat: None,
            }
        }

        fn enter(&self, op: Op) -> io::Result<()> {
            let mut calls = self.calls.borrow_mut();
            calls.push(op);
            let nth = calls.iter().filter(|call| **call == op).count();
            if self.fail.contains(&(op, nth)) {
                return Err(io::Error::other(format!(
                    "{op:?} call {nth} fails by the test"
                )));
            }
            Ok(())
        }
    }

    impl BackupEdge for FakeEdge {
        fn facts(&self, path: &Path) -> io::Result<Option<FileFacts>> {
            if let Some((pretended, facts)) = &self.pretend
                && pretended == path
            {
                return Ok(Some(*facts));
            }
            self.real.facts(path)
        }
        fn create_private_dir(&self, path: &Path) -> io::Result<()> {
            self.enter(Op::CreateDir)?;
            self.real.create_private_dir(path)
        }
        fn create_private_file(&self, path: &Path) -> io::Result<FileFacts> {
            self.enter(Op::CreateFile)?;
            self.real.create_private_file(path)
        }
        fn rename_no_replace(&self, from: &Path, to: &Path) -> io::Result<()> {
            self.enter(Op::Rename)?;
            if let Some(bytes) = self.squat {
                std::fs::write(to, bytes)?;
            }
            self.real.rename_no_replace(from, to)
        }
        fn remove_file(&self, path: &Path) -> io::Result<()> {
            self.enter(Op::Remove)?;
            self.real.remove_file(path)
        }
        fn sync_file(&self, path: &Path) -> io::Result<()> {
            self.enter(Op::SyncFile)?;
            self.real.sync_file(path)
        }
        fn sync_dir(&self, path: &Path) -> io::Result<()> {
            self.enter(Op::SyncDir)?;
            self.real.sync_dir(path)
        }
        fn free_bytes(&self, dir: &Path) -> io::Result<u64> {
            self.enter(Op::FreeBytes)?;
            match self.free {
                Some(free) => Ok(free),
                None => self.real.free_bytes(dir),
            }
        }
        fn user(&self) -> u32 {
            self.user.unwrap_or_else(|| self.real.user())
        }
        fn utc_stamp(&self) -> String {
            STAMP.to_owned()
        }
        fn random_part(&self) -> io::Result<String> {
            self.enter(Op::Random)?;
            Ok(self.random.clone())
        }
    }

    /// A made-up database: rows in a plain table, in a table whose name needs
    /// quoting, and in a parent and child joined by a foreign key.
    fn make_db(path: &Path, journal: &str, version: i64) {
        let conn = Connection::open(path).unwrap();
        conn.query_row(&format!("PRAGMA journal_mode = {journal}"), [], |_| Ok(()))
            .unwrap();
        conn.execute_batch(&format!(
            "PRAGMA user_version = {version};
             PRAGMA application_id = 1215655020;
             CREATE TABLE items (id INTEGER PRIMARY KEY, body TEXT NOT NULL);
             CREATE INDEX items_body ON items (body);
             CREATE TABLE \"odd \"\"name\" (x);
             CREATE TABLE parent (id INTEGER PRIMARY KEY);
             CREATE TABLE child (id INTEGER PRIMARY KEY, parent_id INTEGER REFERENCES parent (id));
             INSERT INTO \"odd \"\"name\" VALUES (1), (2);
             INSERT INTO parent VALUES (1);
             INSERT INTO child VALUES (1, 1);"
        ))
        .unwrap();
        for id in 0..ROWS {
            conn.execute(
                "INSERT INTO items (body) VALUES (?1)",
                [format!("row {id} {}", "x".repeat(200))],
            )
            .unwrap();
        }
    }

    fn count(conn: &Connection, table: &str) -> i64 {
        conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
    }

    fn open_copy(path: &Path) -> Connection {
        open_immutable(path).unwrap()
    }

    fn sha(path: &Path) -> String {
        hash(path).unwrap().1
    }

    /// Every name in `dir` with the hash of each regular file, links and
    /// folders by their kind alone.
    fn listing(dir: &Path) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        let Ok(entries) = std::fs::read_dir(dir) else {
            return out;
        };
        for entry in entries {
            let entry = entry.unwrap();
            let kind = entry.file_type().unwrap();
            let what = if kind.is_symlink() {
                "link".to_owned()
            } else if kind.is_dir() {
                "folder".to_owned()
            } else {
                sha(&entry.path())
            };
            out.insert(entry.file_name().to_string_lossy().into_owned(), what);
        }
        out
    }

    fn mode(path: &Path) -> u32 {
        std::fs::symlink_metadata(path)
            .unwrap()
            .permissions()
            .mode()
            & 0o7777
    }

    fn private_backups(dir: &Path) -> PathBuf {
        let backups = dir.join(FOLDER);
        RealEdge.create_private_dir(&backups).unwrap();
        backups
    }

    #[test]
    fn the_copy_is_named_by_version_clock_and_random_part_and_holds_the_rows() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("board.db");
        make_db(&source, "DELETE", 7);
        let edge = FakeEdge::new();

        let copy = checked_copy_with(&edge, &source, 7).unwrap();

        let backups = dir.path().join(FOLDER);
        assert_eq!(copy.path, backups.join(FINAL));
        assert_eq!(listing(&backups).keys().collect::<Vec<_>>(), [FINAL]);
        assert_eq!(mode(&backups), 0o700);
        assert_eq!(mode(&copy.path), 0o600);
        assert_eq!(copy.size, std::fs::metadata(&copy.path).unwrap().len());
        assert_eq!(copy.sha256, sha(&copy.path));
        assert_eq!(copy.source_version, 7);
        let facts = RealEdge.facts(&source).unwrap().unwrap();
        assert_eq!((copy.source_dev, copy.source_ino), (facts.dev, facts.ino));
        let conn = open_copy(&copy.path);
        assert_eq!(count(&conn, "items"), ROWS);
        assert_eq!(count(&conn, "\"odd \"\"name\""), 2);
    }

    struct Refusal {
        name: &'static str,
        /// Changes the folder or the edge before the copy runs.
        arrange: fn(&Path, &mut FakeEdge),
        expected_version: i64,
        phase: Phase,
        why: fn(&Why) -> bool,
        /// Whether the attempt made a file and removed it again.
        removed: bool,
    }

    #[test]
    fn each_refusal_names_its_phase_removes_its_file_and_leaves_the_source_as_it_was() {
        let refusals = [
            Refusal {
                name: "the source is a symbolic link",
                arrange: |dir, _| {
                    std::fs::rename(dir.join("board.db"), dir.join("real.db")).unwrap();
                    symlink("real.db", dir.join("board.db")).unwrap();
                },
                expected_version: 7,
                phase: Phase::Source,
                why: |why| matches!(why, Why::Link),
                removed: false,
            },
            Refusal {
                name: "the source has a second hard link",
                arrange: |dir, _| {
                    std::fs::hard_link(dir.join("board.db"), dir.join("twin.db")).unwrap()
                },
                expected_version: 7,
                phase: Phase::Source,
                why: |why| matches!(why, Why::HardLinks(2)),
                removed: false,
            },
            Refusal {
                name: "the source is missing",
                arrange: |dir, _| std::fs::remove_file(dir.join("board.db")).unwrap(),
                expected_version: 7,
                phase: Phase::Source,
                why: |why| matches!(why, Why::Missing),
                removed: false,
            },
            Refusal {
                name: "the source has another version",
                arrange: |_, _| {},
                expected_version: 8,
                phase: Phase::Source,
                why: |why| {
                    matches!(
                        why,
                        Why::Version {
                            expected: 8,
                            found: 7
                        }
                    )
                },
                removed: false,
            },
            Refusal {
                name: "backups is a symbolic link to a folder",
                arrange: |dir, _| {
                    RealEdge.create_private_dir(&dir.join("elsewhere")).unwrap();
                    symlink("elsewhere", dir.join(FOLDER)).unwrap();
                },
                expected_version: 7,
                phase: Phase::Folder,
                why: |why| matches!(why, Why::Link),
                removed: false,
            },
            Refusal {
                name: "backups is a file",
                arrange: |dir, _| std::fs::write(dir.join(FOLDER), b"not a folder").unwrap(),
                expected_version: 7,
                phase: Phase::Folder,
                why: |why| matches!(why, Why::NotDir),
                removed: false,
            },
            Refusal {
                name: "backups belongs to another user",
                arrange: |dir, edge| {
                    private_backups(dir);
                    edge.user = Some(RealEdge.user() + 1);
                },
                expected_version: 7,
                phase: Phase::Folder,
                why: |why| matches!(why, Why::NotOwned { .. }),
                removed: false,
            },
            Refusal {
                name: "backups is open to others",
                arrange: |dir, _| {
                    let backups = private_backups(dir);
                    std::fs::set_permissions(&backups, std::fs::Permissions::from_mode(0o755))
                        .unwrap();
                },
                expected_version: 7,
                phase: Phase::Folder,
                why: |why| matches!(why, Why::NotPrivate { mode: 0o755 }),
                removed: false,
            },
            Refusal {
                name: "backups cannot be created",
                arrange: |_, edge| edge.fail.push((Op::CreateDir, 1)),
                expected_version: 7,
                phase: Phase::Folder,
                why: |why| matches!(why, Why::Io(_)),
                removed: false,
            },
            Refusal {
                name: "the free space is short",
                arrange: |_, edge| edge.free = Some(SPACE_MARGIN_MIN),
                expected_version: 7,
                phase: Phase::Space,
                why: |why| {
                    matches!(
                        why,
                        Why::Space {
                            free: SPACE_MARGIN_MIN,
                            ..
                        }
                    )
                },
                removed: false,
            },
            Refusal {
                name: "the free space cannot be read",
                arrange: |_, edge| edge.fail.push((Op::FreeBytes, 1)),
                expected_version: 7,
                phase: Phase::Space,
                why: |why| matches!(why, Why::Io(_)),
                removed: false,
            },
            Refusal {
                name: "the random source fails",
                arrange: |_, edge| edge.fail.push((Op::Random, 1)),
                expected_version: 7,
                phase: Phase::Create,
                why: |why| matches!(why, Why::Io(_)),
                removed: false,
            },
            Refusal {
                name: "the random part is not letters and digits",
                arrange: |_, edge| edge.random = "../x".to_owned(),
                expected_version: 7,
                phase: Phase::Create,
                why: |why| matches!(why, Why::NamePart(_)),
                removed: false,
            },
            Refusal {
                name: "a file already has the partial name",
                arrange: |dir, _| {
                    let backups = private_backups(dir);
                    std::fs::write(backups.join(PARTIAL_NAME), b"someone else's").unwrap();
                },
                expected_version: 7,
                phase: Phase::Create,
                why: |why| matches!(why, Why::Io(error) if error.kind() == io::ErrorKind::AlreadyExists),
                removed: false,
            },
            Refusal {
                name: "the file cannot be created",
                arrange: |_, edge| edge.fail.push((Op::CreateFile, 1)),
                expected_version: 7,
                phase: Phase::Create,
                why: |why| matches!(why, Why::Io(_)),
                removed: false,
            },
            Refusal {
                name: "the copy cannot be flushed",
                arrange: |_, edge| edge.fail.push((Op::SyncFile, 1)),
                expected_version: 7,
                phase: Phase::Flush,
                why: |why| matches!(why, Why::Io(_)),
                removed: true,
            },
            Refusal {
                name: "the folder cannot be flushed after the copy",
                arrange: |dir, edge| {
                    private_backups(dir);
                    edge.fail.push((Op::SyncDir, 1));
                },
                expected_version: 7,
                phase: Phase::Flush,
                why: |why| matches!(why, Why::Io(_)),
                removed: true,
            },
            Refusal {
                name: "a file already has the final name",
                arrange: |dir, _| {
                    let backups = private_backups(dir);
                    std::fs::write(backups.join(FINAL), b"someone else's").unwrap();
                },
                expected_version: 7,
                phase: Phase::Publish,
                why: |why| matches!(why, Why::FinalExists),
                removed: true,
            },
            Refusal {
                name: "the rename fails",
                arrange: |_, edge| edge.fail.push((Op::Rename, 1)),
                expected_version: 7,
                phase: Phase::Publish,
                why: |why| matches!(why, Why::Io(_)),
                removed: true,
            },
            Refusal {
                name: "the folder cannot be flushed after the rename",
                arrange: |dir, edge| {
                    private_backups(dir);
                    edge.fail.push((Op::SyncDir, 2));
                },
                expected_version: 7,
                phase: Phase::Publish,
                why: |why| matches!(why, Why::Io(_)),
                removed: true,
            },
        ];
        for refusal in refusals {
            let dir = tempfile::tempdir().unwrap();
            make_db(&dir.path().join("board.db"), "DELETE", 7);
            let mut edge = FakeEdge::new();
            (refusal.arrange)(dir.path(), &mut edge);
            let beside = listing(dir.path());
            let in_backups = listing(&dir.path().join(FOLDER));

            let failed = checked_copy_with(
                &edge,
                &dir.path().join("board.db"),
                refusal.expected_version,
            )
            .expect_err(refusal.name);

            assert_eq!(failed.phase, refusal.phase, "{}: {failed:?}", refusal.name);
            assert!((refusal.why)(&failed.why), "{}: {failed:?}", refusal.name);
            if refusal.removed {
                assert!(
                    matches!(failed.partial, PartialLeft::Removed),
                    "{}: {failed:?}",
                    refusal.name
                );
            } else {
                assert!(
                    matches!(failed.partial, PartialLeft::NoneMade),
                    "{}: {failed:?}",
                    refusal.name
                );
            }
            let mut beside_after = listing(dir.path());
            if !beside.contains_key(FOLDER) {
                // A folder this attempt made stays, empty, as the copies' home.
                beside_after.remove(FOLDER);
            }
            assert_eq!(beside_after, beside, "{}", refusal.name);
            assert_eq!(
                listing(&dir.path().join(FOLDER)),
                in_backups,
                "{}",
                refusal.name
            );
        }
    }

    #[test]
    fn a_file_that_takes_the_final_name_before_the_rename_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("board.db");
        make_db(&source, "DELETE", 7);
        let backups = private_backups(dir.path());
        let mut edge = FakeEdge::new();
        edge.squat = Some(b"someone else's");

        let failed = checked_copy_with(&edge, &source, 7).unwrap_err();

        assert_eq!(failed.phase, Phase::Publish, "{failed:?}");
        assert!(matches!(failed.why, Why::FinalExists), "{failed:?}");
        assert!(matches!(failed.partial, PartialLeft::Removed), "{failed:?}");
        assert_eq!(
            std::fs::read(backups.join(FINAL)).unwrap(),
            b"someone else's"
        );
        assert_eq!(listing(&backups).keys().collect::<Vec<_>>(), [FINAL]);
    }

    #[test]
    fn the_real_rename_refuses_a_name_that_is_taken_and_changes_neither_file() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("copy.partial");
        let to = dir.path().join("copy");
        std::fs::write(&from, b"the copy").unwrap();
        std::fs::write(&to, b"someone else's").unwrap();
        let before = listing(dir.path());

        type Rename = fn(&Path, &Path) -> io::Result<()>;
        let renames: [(&str, Rename); 2] = [
            ("the edge", |from, to| RealEdge.rename_no_replace(from, to)),
            ("the link fallback", link_rename),
        ];
        for (name, rename) in renames {
            let refused = rename(&from, &to).unwrap_err();

            assert_eq!(
                refused.kind(),
                io::ErrorKind::AlreadyExists,
                "{name}: {refused:?}"
            );
            assert_eq!(listing(dir.path()), before, "{name}");
        }
        let free = dir.path().join("free");
        link_rename(&from, &free).unwrap();
        assert!(!from.exists());
        assert_eq!(std::fs::read(&free).unwrap(), b"the copy");
        assert_eq!(std::fs::metadata(&free).unwrap().nlink(), 1);
    }

    #[test]
    fn a_source_that_already_breaks_a_foreign_key_is_copied_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("board.db");
        make_db(&source, "DELETE", 7);
        let conn = Connection::open(&source).unwrap();
        conn.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
        conn.execute("INSERT INTO child VALUES (2, 99)", [])
            .unwrap();
        drop(conn);

        let copy = checked_copy_with(&RealEdge, &source, 7).unwrap();

        assert_eq!(copy.source_foreign_key_violations, 1);
        assert_eq!(count(&open_copy(&copy.path), "child"), 2);
    }

    #[test]
    fn a_copy_that_breaks_other_foreign_key_rows_than_its_source_fails_its_check() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("board.db");
        make_db(&source, "DELETE", 7);
        Connection::open(&source)
            .unwrap()
            .execute_batch("PRAGMA foreign_keys = OFF; INSERT INTO child VALUES (2, 99);")
            .unwrap();
        let original = read_state(&open_source(&source).unwrap()).unwrap();
        check_copy(&source, &original).expect("the untouched file passes");
        let copy = dir.path().join("copy.db");
        std::fs::copy(&source, &copy).unwrap();
        Connection::open(&copy)
            .unwrap()
            .execute_batch(
                "PRAGMA foreign_keys = OFF; DELETE FROM child WHERE id = 2; INSERT INTO child VALUES (3, 99);",
            )
            .unwrap();

        let why = check_copy(&copy, &original).unwrap_err();

        assert!(
            matches!(
                why,
                Why::ForeignKeys {
                    original: 1,
                    copy: 1
                }
            ),
            "{why:?}"
        );
    }

    /// The names in `dir` that are not the folder `backups`.
    fn beside_names(dir: &Path) -> Vec<String> {
        listing(dir)
            .into_keys()
            .filter(|name| name != FOLDER)
            .collect()
    }

    #[test]
    fn a_cleanly_closed_write_ahead_source_gets_its_log_files_back_from_the_read() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("board.db");
        make_db(&source, "WAL", 7);
        let before = beside_names(dir.path());
        let main_before = sha(&source);

        checked_copy_with(&RealEdge, &source, 7).unwrap();

        assert_eq!(before, ["board.db"]);
        let after = beside_names(dir.path());
        assert_eq!(sha(&source), main_before);
        assert_eq!(
            after,
            ["board.db", "board.db-shm", "board.db-wal"],
            "the folder after the copy"
        );
        assert_eq!(
            std::fs::metadata(with_suffix(&source, "-wal"))
                .unwrap()
                .len(),
            0
        );
    }

    #[test]
    fn a_source_with_a_hot_rollback_journal_is_refused_and_left_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("live.db");
        make_db(&live, "DELETE", 7);
        let clean = sha(&live);
        let writer = Connection::open(&live).unwrap();
        // A one-page cache makes the open transaction write its pages into the
        // main file, after it wrote and synced their old bytes to the journal.
        writer
            .execute_batch(
                "PRAGMA cache_size = 1; BEGIN; UPDATE items SET body = body || 'changed';",
            )
            .unwrap();
        let journal = with_suffix(&live, "-journal");
        assert!(std::fs::metadata(&journal).unwrap().len() > 0);
        assert_ne!(
            sha(&live),
            clean,
            "the transaction wrote into the main file"
        );
        // These are the files a crash at this moment leaves behind.
        let crashed = tempfile::tempdir().unwrap();
        let source = crashed.path().join("board.db");
        std::fs::copy(&live, &source).unwrap();
        std::fs::copy(&journal, with_suffix(&source, "-journal")).unwrap();
        writer.execute_batch("ROLLBACK").unwrap();
        let before = listing(crashed.path());

        let failed = checked_copy_with(&RealEdge, &source, 7).unwrap_err();

        assert_eq!(failed.phase, Phase::Source, "{failed:?}");
        assert!(
            matches!(&failed.why, Why::Sqlite(error) if error.sqlite_error_code() == Some(rusqlite::ErrorCode::ReadOnly)),
            "{failed:?}"
        );
        assert!(
            matches!(failed.partial, PartialLeft::NoneMade),
            "{failed:?}"
        );
        assert_eq!(listing(crashed.path()), before);
    }

    #[test]
    fn a_file_that_is_no_longer_the_one_it_made_is_never_removed() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("board.db");
        make_db(&source, "DELETE", 7);
        let backups = private_backups(dir.path());
        let partial = backups.join(PARTIAL_NAME);
        let mut edge = FakeEdge::new();
        let stranger = FileFacts {
            kind: FileKind::File,
            dev: 0,
            ino: 0,
            nlink: 1,
            uid: RealEdge.user(),
            mode: 0o600,
            len: 0,
        };
        edge.pretend = Some((partial.clone(), stranger));

        let failed = checked_copy_with(&edge, &source, 7).unwrap_err();

        assert_eq!(failed.phase, Phase::Copy);
        assert!(matches!(failed.why, Why::Replaced), "{failed:?}");
        assert!(
            matches!(&failed.partial, PartialLeft::NotOurs(path) if *path == partial),
            "{failed:?}"
        );
        assert!(!edge.calls.borrow().contains(&Op::Remove));
        assert!(partial.exists());
    }

    #[test]
    fn a_removal_that_fails_says_where_the_file_still_is() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("board.db");
        make_db(&source, "DELETE", 7);
        let mut edge = FakeEdge::new();
        edge.fail = vec![(Op::SyncFile, 1), (Op::Remove, 1)];

        let failed = checked_copy_with(&edge, &source, 7).unwrap_err();

        assert_eq!(failed.phase, Phase::Flush);
        let partial = dir.path().join(FOLDER).join(PARTIAL_NAME);
        assert!(
            matches!(&failed.partial, PartialLeft::NotRemoved { path, .. } if *path == partial),
            "{failed:?}"
        );
        assert!(partial.exists());
    }

    /// A writer that keeps its connection open keeps committed pages in the
    /// write-ahead log, out of the main file.
    fn wal_writer(source: &Path) -> Connection {
        make_db(source, "WAL", 7);
        let writer = Connection::open(source).unwrap();
        writer
            .execute_batch("PRAGMA wal_autocheckpoint = 0")
            .unwrap();
        writer.busy_timeout(Duration::ZERO).unwrap();
        writer
            .execute("INSERT INTO items (body) VALUES ('only in the log')", [])
            .unwrap();
        writer
    }

    #[test]
    fn a_write_ahead_source_is_copied_with_the_rows_still_in_its_log() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("board.db");
        let _writer = wal_writer(&source);
        let wal = with_suffix(&source, "-wal");
        assert!(std::fs::metadata(&wal).unwrap().len() > 0);
        let main_before = sha(&source);
        let wal_before = sha(&wal);

        let copy = checked_copy_with(&RealEdge, &source, 7).unwrap();

        let conn = open_copy(&copy.path);
        assert_eq!(count(&conn, "items"), ROWS + 1);
        assert_eq!(sha(&source), main_before);
        assert_eq!(sha(&wal), wal_before);
        assert_eq!(listing(&dir.path().join(FOLDER)).len(), 1);
    }

    #[test]
    fn a_source_under_another_connections_write_lock_is_copied_as_committed() {
        for journal in ["DELETE", "WAL"] {
            let dir = tempfile::tempdir().unwrap();
            let source = dir.path().join("board.db");
            make_db(&source, journal, 7);
            let holder = Connection::open(&source).unwrap();
            holder
                .execute_batch("BEGIN IMMEDIATE; INSERT INTO items (body) VALUES ('not committed')")
                .unwrap();

            let copy = checked_copy_with(&RealEdge, &source, 7).expect(journal);

            assert_eq!(count(&open_copy(&copy.path), "items"), ROWS, "{journal}");
            holder.execute_batch("COMMIT").expect(journal);
            assert_eq!(count(&holder, "items"), ROWS + 1, "{journal}");
            assert_eq!(listing(&dir.path().join(FOLDER)).len(), 1, "{journal}");
        }
    }

    #[test]
    fn the_counts_and_the_copy_share_one_snapshot_while_a_write_ahead_writer_commits() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("board.db");
        let writer = wal_writer(&source);
        let committed = Cell::new(false);

        let copy = copy_and_clean(&RealEdge, &source, 7, &mut || {
            writer
                .execute("INSERT INTO items (body) VALUES ('after the reads')", [])
                .unwrap();
            committed.set(true);
        })
        .unwrap();

        assert!(committed.get());
        assert_eq!(count(&writer, "items"), ROWS + 2);
        assert_eq!(count(&open_copy(&copy.path), "items"), ROWS + 1);
    }

    #[test]
    fn a_rollback_journal_writer_cannot_commit_between_the_counts_and_the_copy() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("board.db");
        make_db(&source, "DELETE", 7);
        let writer = Connection::open(&source).unwrap();
        writer.busy_timeout(Duration::ZERO).unwrap();
        let refused = RefCell::new(None);

        let copy = copy_and_clean(&RealEdge, &source, 7, &mut || {
            *refused.borrow_mut() = writer
                .execute("INSERT INTO items (body) VALUES ('after the reads')", [])
                .err()
                .and_then(|error| error.sqlite_error_code());
        })
        .unwrap();

        assert_eq!(*refused.borrow(), Some(rusqlite::ErrorCode::DatabaseBusy));
        assert_eq!(count(&open_copy(&copy.path), "items"), ROWS);
    }

    /// A copy changed after the backup, checked against the source's state.
    struct Tamper {
        name: &'static str,
        change: fn(&Connection),
        why: fn(&Why) -> bool,
    }

    #[test]
    fn a_copy_that_differs_from_its_source_fails_its_check() {
        let tampers = [
            Tamper {
                name: "a row is gone",
                change: |conn| {
                    conn.execute("DELETE FROM items WHERE id = 1", []).unwrap();
                },
                why: |why| matches!(why, Why::Rows { table, original: ROWS, copy } if table == "items" && *copy == ROWS - 1),
            },
            Tamper {
                name: "the version differs",
                change: |conn| conn.execute_batch("PRAGMA user_version = 8").unwrap(),
                why: |why| {
                    matches!(
                        why,
                        Why::CopyVersion {
                            original: 7,
                            copy: 8
                        }
                    )
                },
            },
            Tamper {
                name: "the application id differs",
                change: |conn| conn.execute_batch("PRAGMA application_id = 5").unwrap(),
                why: |why| matches!(why, Why::ApplicationId { copy: 5, .. }),
            },
            Tamper {
                name: "a table was added",
                change: |conn| conn.execute_batch("CREATE TABLE extra (x)").unwrap(),
                why: |why| matches!(why, Why::Tables { .. }),
            },
            Tamper {
                name: "a foreign key is broken",
                change: |conn| {
                    conn.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
                    conn.execute("INSERT INTO child VALUES (2, 99)", [])
                        .unwrap();
                },
                why: |why| {
                    matches!(
                        why,
                        Why::ForeignKeys {
                            original: 0,
                            copy: 1
                        }
                    )
                },
            },
            Tamper {
                name: "an index page is damaged",
                change: |conn| {
                    let root: i64 = conn
                        .query_row(
                            "SELECT rootpage FROM sqlite_schema WHERE name = 'items_body'",
                            [],
                            |row| row.get(0),
                        )
                        .unwrap();
                    let size: i64 = conn
                        .query_row("PRAGMA page_size", [], |row| row.get(0))
                        .unwrap();
                    let path = PathBuf::from(conn.path().unwrap());
                    let mut bytes = std::fs::read(&path).unwrap();
                    let start = usize::try_from((root - 1) * size).unwrap();
                    let end = start + usize::try_from(size).unwrap();
                    bytes[start..end].fill(0xFF);
                    std::fs::write(&path, bytes).unwrap();
                },
                why: |why| matches!(why, Why::Integrity(_)),
            },
        ];
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("board.db");
        make_db(&source, "DELETE", 7);
        let original = read_state(&open_source(&source).unwrap()).unwrap();
        check_copy(&source, &original).expect("the untouched file passes");
        for tamper in tampers {
            let copy = dir
                .path()
                .join(format!("{}.db", tamper.name.replace(' ', "-")));
            std::fs::copy(&source, &copy).unwrap();
            (tamper.change)(&Connection::open(&copy).unwrap());

            let why = check_copy(&copy, &original).expect_err(tamper.name);

            assert!((tamper.why)(&why), "{}: {why:?}", tamper.name);
        }
    }
}
