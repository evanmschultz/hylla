//! The record of the copies the upgrade guard makes, and how the next open
//! recovers from a stop at any point of making, using or removing one.
//!
//! Each database has one record, `backups/<name>.record`, a small text file.
//! The record names a copy before the copy's file exists, so a stop never
//! leaves a file of the guard's that the record does not list. Every change of
//! the record is one whole write, called R here: the new text goes to the
//! scratch file `backups/<name>.record.new`, is flushed, replaces the record by
//! one rename, and the folder is flushed. **A failed R ends the run.** Either
//! the old or the new record may be the one that survives, and every R is
//! placed so that the next open is safe from both.
//!
//! The steps of one copy, each R named, for the guard that runs them:
//!
//! 1. [`Records::begin`]: R, an entry `writing` with the copy's name.
//! 2. The guard creates `<name>.partial`; [`Records::identity`]: R, the
//!    partial's device and file number.
//! 3. The guard copies, checks and hashes it; [`Records::checked`]: R,
//!    `checked` with size and hash. When a copy the record keeps has the same
//!    hash, the database has not changed since that copy: the new one is
//!    removed and only the kept one stays.
//! 4. The guard renames it and flushes the folder; [`Records::made`]: R,
//!    `made`. **No apply may start before this returned `Ok`.**
//! 5. After the last apply, when the upgraded database passed its checks:
//!    [`Records::reconcile`] with [`Source::Current`] and the check passed. One
//!    R turns every `made` copy into `removing`; the files go; one R drops
//!    them. Nothing stays at rest.
//!
//! Before a new copy, [`Records::make_room`] keeps at most two: the first
//! copy is never removed, a second gives way to the next one.
//!
//! **Removal.** The guard removes only a file its record lists, and only
//! while that file is a regular file with one link whose size and hash still
//! equal the entry's (and whose device and file number equal the recorded
//! ones, when the record holds them). One case has no hash: an unfinished
//! partial, removed only when it is still the very file the guard created.
//! Any other file is left in place and named in a [`Warning`].
//!
//! The recovery transitions and the developer's rulings they follow are on
//! card `87e46dfd-e8a9-437a-82da-1cc67a1e5d6a`; the copies kept after a failed
//! upgrade, on card `40c5d57d-b9d6-4bf8-8445-75cbfbbd95a3`; nothing at rest,
//! on card `02537ae6-9db8-4bc2-9d4b-f107df791aa9`. Nothing calls this module
//! yet: wiring it into the guard is a later piece.

use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};

use crate::backup_copy::{self, BackupEdge, FOLDER, FileFacts, FileKind, PARTIAL, Why};

/// The ending of a database's record name in `backups`.
pub const RECORD: &str = ".record";

/// The ending of the scratch file a record is written through.
pub const SCRATCH: &str = ".record.new";

/// The first line of every record and of every scratch file the guard writes.
const HEADER: &str = "hylla upgrade record 1";

/// The most copies of one database that stand at once.
pub const MAX_COPIES: usize = 2;

/// Where one copy stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Named; its partial may or may not exist, and is not finished.
    Writing,
    /// Its partial passed every check and is hashed; it may already carry its
    /// final name.
    Checked,
    /// Published under its final name: the way back while an upgrade is owed.
    Made,
    /// Owed a removal.
    Removing,
    /// An unfinished partial the guard cannot show is its own. Left in place.
    Abandoned,
    /// A listed file whose bytes are no longer what the record holds. Left
    /// in place.
    Foreign,
}

impl State {
    fn word(self) -> &'static str {
        match self {
            Self::Writing => "writing",
            Self::Checked => "checked",
            Self::Made => "made",
            Self::Removing => "removing",
            Self::Abandoned => "abandoned",
            Self::Foreign => "foreign",
        }
    }

    fn from_word(word: &str) -> Option<Self> {
        [
            Self::Writing,
            Self::Checked,
            Self::Made,
            Self::Removing,
            Self::Abandoned,
            Self::Foreign,
        ]
        .into_iter()
        .find(|state| state.word() == word)
    }

    /// A state no later open has work for: the file is only named in a
    /// warning.
    #[must_use]
    pub fn at_rest(self) -> bool {
        matches!(self, Self::Abandoned | Self::Foreign)
    }

    fn needs_hash(self) -> bool {
        matches!(self, Self::Checked | Self::Made | Self::Removing)
    }
}

/// One copy the guard named.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The copy's final file name in `backups`; its partial adds [`PARTIAL`].
    pub name: String,
    pub state: State,
    /// The database's version the copy was taken at.
    pub from_version: i64,
    /// The device and file number of the partial the guard created.
    pub identity: Option<(u64, u64)>,
    pub size: Option<u64>,
    /// The SHA-256 of the copy, lowercase hex.
    pub sha256: Option<String>,
}

/// Every copy of one database the guard named, oldest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    pub entries: Vec<Entry>,
}

impl Record {
    /// No entry owes work: each is [`State::at_rest`], or there is none.
    #[must_use]
    pub fn at_rest(&self) -> bool {
        self.entries.iter().all(|entry| entry.state.at_rest())
    }

    fn entry_mut(&mut self, name: &str, state: State) -> Result<&mut Entry, RecordError> {
        self.entries
            .iter_mut()
            .find(|entry| entry.name == name && entry.state == state)
            .ok_or_else(|| RecordError::NoEntry {
                name: name.to_owned(),
                expected: state.word(),
            })
    }

    fn text(&self) -> String {
        let mut text = format!("{HEADER}\n");
        for entry in &self.entries {
            let (dev, ino) = entry
                .identity
                .map_or(("-".to_owned(), "-".to_owned()), |(dev, ino)| {
                    (dev.to_string(), ino.to_string())
                });
            let _ = writeln!(
                text,
                "{}\t{}\t{}\t{dev}\t{ino}\t{}\t{}",
                entry.state.word(),
                entry.name,
                entry.from_version,
                entry
                    .size
                    .map_or_else(|| "-".to_owned(), |size| size.to_string()),
                entry.sha256.as_deref().unwrap_or("-"),
            );
        }
        let _ = writeln!(text, "end\t{}", self.entries.len());
        text
    }

    fn parse(bytes: &[u8]) -> Result<Self, String> {
        let text = std::str::from_utf8(bytes).map_err(|_| "it is not text".to_owned())?;
        let body = text
            .strip_suffix('\n')
            .ok_or_else(|| "it does not end with a whole line".to_owned())?;
        let mut lines = body.split('\n');
        if lines.next() != Some(HEADER) {
            return Err("its first line is not the record's".to_owned());
        }
        let lines: Vec<&str> = lines.collect();
        let (end, rows) = lines
            .split_last()
            .ok_or_else(|| "it has no end line".to_owned())?;
        let count = end
            .strip_prefix("end\t")
            .and_then(|count| count.parse::<usize>().ok())
            .ok_or_else(|| "its last line is not the end line".to_owned())?;
        if count != rows.len() {
            return Err(format!(
                "its end line counts {count} entries, and it holds {}",
                rows.len()
            ));
        }
        let mut record = Self::default();
        for (number, row) in rows.iter().enumerate() {
            let entry = parse_entry(row).map_err(|why| format!("entry {}: {why}", number + 1))?;
            if record.entries.iter().any(|known| known.name == entry.name) {
                return Err(format!("entry {} names a copy twice", number + 1));
            }
            record.entries.push(entry);
        }
        Ok(record)
    }
}

fn parse_entry(row: &str) -> Result<Entry, &'static str> {
    let fields: Vec<&str> = row.split('\t').collect();
    let [state, name, from, dev, ino, size, sha] = fields[..] else {
        return Err("it does not have seven fields");
    };
    let state = State::from_word(state).ok_or("its state is unknown")?;
    if !valid_name(name) {
        return Err("its name is not a plain file name");
    }
    let from_version = from.parse().map_err(|_| "its version is not a number")?;
    let identity = match (optional::<u64>(dev)?, optional::<u64>(ino)?) {
        (Some(dev), Some(ino)) => Some((dev, ino)),
        (None, None) => None,
        _ => return Err("it holds half an identity"),
    };
    let size = optional::<u64>(size)?;
    let sha256 = match sha {
        "-" => None,
        hex if hex.len() == 64
            && hex
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')) =>
        {
            Some(hex.to_owned())
        }
        _ => return Err("its hash is not a SHA-256"),
    };
    if state.needs_hash() && (size.is_none() || sha256.is_none()) {
        return Err("a checked copy has no size or hash");
    }
    Ok(Entry {
        name: name.to_owned(),
        state,
        from_version,
        identity,
        size,
        sha256,
    })
}

fn optional<T: std::str::FromStr>(field: &str) -> Result<Option<T>, &'static str> {
    match field {
        "-" => Ok(None),
        number => number
            .parse()
            .map(Some)
            .map_err(|_| "a number is not a number"),
    }
}

/// A name that is one plain file name and can stand in a line of the record.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name != "-"
        && !name.contains(['/', '\t', '\n', '\r', '\0'])
}

/// What the record of a database holds, as read.
#[derive(Debug, PartialEq, Eq)]
pub enum Loaded {
    /// No record: the guard never named a copy of this database, or every
    /// copy it named is gone.
    Absent,
    Read(Record),
    /// The record is there and cannot be read: nothing it may list is removed
    /// or replaced.
    Unreadable(String),
}

/// What an open does after its probes.
#[derive(Debug)]
pub enum Opening {
    /// Nothing is owed: the open goes on, takes no lock and writes nothing.
    Return(Vec<Warning>),
    /// The open takes the lock, runs its probes again and hands this record
    /// to [`Records::reconcile`] before anything else.
    Reconcile(Record),
}

/// What the database was found to be, under the lock, when the record is
/// reconciled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// A probe says an upgrade is owed: every `made` copy is kept.
    Due,
    /// Every probe says current. When the upgraded database passed its
    /// checks, every `made` copy goes; when it failed them, they stay.
    Current { checked: bool },
}

/// A file the guard leaves where it is, or a removal it still owes.
#[derive(Debug)]
pub enum Warning {
    /// A file in `backups` the guard named and will not remove: it may have
    /// changed since the guard made it.
    Left(PathBuf),
    /// A removal that failed; the record still owes it.
    NotRemoved { path: PathBuf, cause: io::Error },
    /// The record cannot be read; nothing it may list was touched.
    Unreadable { path: PathBuf, why: String },
    /// A file the guard did not write sits at the scratch name: no record can
    /// be written until a person moves it.
    ScratchNotOurs(PathBuf),
    /// A copy kept because the upgraded database did not pass its checks.
    Kept(PathBuf),
}

/// After a copy passed its checks.
#[derive(Debug)]
pub enum AfterCheck {
    /// The copy is new: the guard renames it and calls [`Records::made`].
    New,
    /// A copy the record keeps has the same bytes, so the database has not
    /// changed since: the new partial is removed and that copy stays the way
    /// back. The guard goes on to the applies; the warnings name a removal
    /// that failed.
    SameAs {
        kept: String,
        warnings: Vec<Warning>,
    },
}

/// Why the record could not be read or written. Every one ends the run.
#[derive(Debug, thiserror::Error)]
pub enum RecordError {
    #[error("the record {} cannot be read ({why}), so no upgrade may run", path.display())]
    Unreadable { path: PathBuf, why: String },
    #[error(
        "a file the guard did not write sits at {}; no record can be written until it is moved",
        path.display()
    )]
    ScratchNotOurs { path: PathBuf },
    #[error("the file system refused {what} at {}", path.display())]
    Io {
        what: &'static str,
        path: PathBuf,
        #[source]
        cause: io::Error,
    },
    #[error("the backups folder beside the database: {0}")]
    Folder(#[source] Why),
    #[error("the name {0:?} cannot stand in a record")]
    Name(String),
    #[error("the record holds no copy {name} in the state {expected}")]
    NoEntry {
        name: String,
        expected: &'static str,
    },
    #[error("the record owes work first: reconcile it, and make room, before a new copy")]
    NotSettled,
    /// A copy the guard made changed after it was made and still stands, so
    /// a new copy would make more than [`MAX_COPIES`] stand at once.
    #[error(
        "the copy {} changed after the guard made it; no new copy is made until a person looks at it",
        path.display()
    )]
    CopyLeft { path: PathBuf },
}

fn io_at(what: &'static str, path: &Path) -> impl FnOnce(io::Error) -> RecordError {
    let path = path.to_path_buf();
    move |cause| RecordError::Io { what, path, cause }
}

/// The calls the record makes beyond those of the copy.
pub trait RecordEdge: BackupEdge {
    /// The bytes of the file at `path`, never through a link; `None` when
    /// nothing is there.
    ///
    /// # Errors
    /// The file system's refusal, also for a link.
    fn read(&self, path: &Path) -> io::Result<Option<Vec<u8>>>;

    /// Creates `path` as a new file open to its owner only (0600), never
    /// through a link and never over a file, writes `bytes` and flushes it.
    ///
    /// # Errors
    /// The file system's refusal, also when anything is already there.
    fn write_new(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;

    /// Gives the file at `from` the name `to` in one step, replacing the file
    /// that had it.
    ///
    /// # Errors
    /// The file system's refusal.
    fn replace(&self, from: &Path, to: &Path) -> io::Result<()>;

    /// The size and lowercase-hex SHA-256 of the file at `path`, read never
    /// through a link.
    ///
    /// # Errors
    /// The file system's refusal, also for a link.
    fn hash(&self, path: &Path) -> io::Result<(u64, String)>;
}

/// What sits at the scratch name.
enum Scratch {
    Absent,
    /// Empty, or it begins with the guard's own first line, whole or cut
    /// short: the guard's own, overwritten.
    Ours,
    NotOurs,
}

/// What a listed file is now, beside its entry.
enum Found {
    Absent,
    /// The very file the entry names.
    Same,
    /// Something else: never removed.
    Changed,
    /// It could not be read; it stays and its entry is unchanged.
    Unknown(io::Error),
}

/// The record of one database, and the steps that change it.
pub struct Records<'e, E: ?Sized> {
    edge: &'e E,
    dir: PathBuf,
    backups: PathBuf,
    name: String,
}

impl<'e, E: RecordEdge + ?Sized> Records<'e, E> {
    /// The record of the database at `database`, kept in the folder
    /// `backups` beside it. Nothing is read or written here.
    ///
    /// # Errors
    /// [`RecordError::Name`] when the database's file name is not plain text
    /// that a record line can hold.
    pub fn new(edge: &'e E, database: &Path) -> Result<Self, RecordError> {
        let name = database
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| valid_name(name))
            .ok_or_else(|| RecordError::Name(database.display().to_string()))?;
        let dir = match database.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
            _ => PathBuf::from("."),
        };
        Ok(Self {
            edge,
            backups: dir.join(FOLDER),
            dir,
            name: name.to_owned(),
        })
    }

    #[must_use]
    pub fn record_path(&self) -> PathBuf {
        self.backups.join(format!("{}{RECORD}", self.name))
    }

    #[must_use]
    pub fn scratch_path(&self) -> PathBuf {
        self.backups.join(format!("{}{SCRATCH}", self.name))
    }

    /// The final path of the copy `name`.
    #[must_use]
    pub fn copy_path(&self, name: &str) -> PathBuf {
        self.backups.join(name)
    }

    /// The path of the copy `name` while it is unfinished.
    #[must_use]
    pub fn partial_path(&self, name: &str) -> PathBuf {
        self.backups.join(format!("{name}{PARTIAL}"))
    }

    /// Reads the record. Only reads.
    ///
    /// # Errors
    /// Never for the record's own state, which [`Loaded::Unreadable`]
    /// carries; [`RecordError::Io`] when the folder cannot be looked at.
    pub fn load(&self) -> Result<Loaded, RecordError> {
        let path = self.record_path();
        let facts = match self.edge.facts(&path) {
            Ok(facts) => facts,
            Err(cause) => return Ok(Loaded::Unreadable(cause.to_string())),
        };
        match facts {
            None => return Ok(Loaded::Absent),
            Some(facts) if facts.kind != FileKind::File || facts.nlink != 1 => {
                return Ok(Loaded::Unreadable(
                    "it is not a regular file with one link".to_owned(),
                ));
            }
            Some(_) => {}
        }
        Ok(match self.edge.read(&path) {
            Ok(Some(bytes)) => match Record::parse(&bytes) {
                Ok(record) => Loaded::Read(record),
                Err(why) => Loaded::Unreadable(why),
            },
            Ok(None) => Loaded::Absent,
            Err(cause) => Loaded::Unreadable(cause.to_string()),
        })
    }

    /// What an open does once its probes ran: `due` is whether any said an
    /// upgrade is owed. Only reads: one small file, and the scratch name.
    ///
    /// A current database whose record is absent, or at rest with every file
    /// it names still there, returns at once.
    /// A current one whose record cannot be read starts with a warning. Any
    /// other state is reconciled under the lock first.
    ///
    /// # Errors
    /// [`RecordError::Unreadable`] when an upgrade is due and the record
    /// cannot be read: a new record would disown every file the old one
    /// listed.
    pub fn opening(&self, due: bool) -> Result<Opening, RecordError> {
        let mut warnings = Vec::new();
        if !due && matches!(self.scratch(), Ok(Scratch::NotOurs) | Err(_)) {
            warnings.push(Warning::ScratchNotOurs(self.scratch_path()));
        }
        match self.load()? {
            Loaded::Absent if due => Ok(Opening::Reconcile(Record::default())),
            Loaded::Absent => Ok(Opening::Return(warnings)),
            Loaded::Unreadable(why) if due => Err(RecordError::Unreadable {
                path: self.record_path(),
                why,
            }),
            Loaded::Unreadable(why) => {
                warnings.push(Warning::Unreadable {
                    path: self.record_path(),
                    why,
                });
                Ok(Opening::Return(warnings))
            }
            Loaded::Read(record)
                if !due
                    && record.at_rest()
                    && record.entries.iter().all(|entry| self.stands(entry)) =>
            {
                for entry in &record.entries {
                    warnings.push(Warning::Left(self.left_path(entry)));
                }
                Ok(Opening::Return(warnings))
            }
            Loaded::Read(record) => Ok(Opening::Reconcile(record)),
        }
    }

    /// Writes `record` whole: through the scratch file, one rename, and a
    /// flush of the folder. The folder `backups` is made, open to its owner
    /// only, when absent. A leftover at the scratch name is overwritten only
    /// when it is the guard's own.
    ///
    /// # Errors
    /// Any failure. The run must end: either the old or the new record may
    /// be the one on the disk.
    pub fn write(&self, record: &Record) -> Result<(), RecordError> {
        backup_copy::prepare_folder(self.edge, &self.dir, &self.backups)
            .map_err(|(_, why)| RecordError::Folder(why))?;
        let scratch = self.scratch_path();
        match self.scratch()? {
            Scratch::Absent => {}
            Scratch::Ours => self
                .edge
                .remove_file(&scratch)
                .map_err(io_at("removing the scratch record", &scratch))?,
            Scratch::NotOurs => return Err(RecordError::ScratchNotOurs { path: scratch }),
        }
        self.edge
            .write_new(&scratch, record.text().as_bytes())
            .map_err(io_at("writing the scratch record", &scratch))?;
        let path = self.record_path();
        self.edge
            .replace(&scratch, &path)
            .map_err(io_at("replacing the record", &path))?;
        self.edge
            .sync_dir(&self.backups)
            .map_err(io_at("flushing the backups folder", &self.backups))
    }

    fn scratch(&self) -> Result<Scratch, RecordError> {
        let path = self.scratch_path();
        match self.edge.facts(&path).map_err(io_at("reading", &path))? {
            None => return Ok(Scratch::Absent),
            Some(facts) if facts.kind != FileKind::File || facts.nlink != 1 => {
                return Ok(Scratch::NotOurs);
            }
            Some(_) => {}
        }
        let Some(bytes) = self.edge.read(&path).map_err(io_at("reading", &path))? else {
            return Ok(Scratch::Absent);
        };
        let first = format!("{HEADER}\n");
        Ok(
            if bytes.starts_with(first.as_bytes()) || first.as_bytes().starts_with(&bytes) {
                Scratch::Ours
            } else {
                Scratch::NotOurs
            },
        )
    }

    /// Step 1: names a new copy, `writing`, before its file exists. The
    /// record must owe no work, and fewer than [`MAX_COPIES`] copies of the
    /// guard's may stand: `made` ones, and `foreign` ones whose file is still
    /// there.
    ///
    /// # Errors
    /// [`RecordError::NotSettled`], [`RecordError::CopyLeft`] naming a changed
    /// copy a person must look at, [`RecordError::Name`], or a failed R.
    pub fn begin(
        &self,
        record: &mut Record,
        name: &str,
        from_version: i64,
    ) -> Result<(), RecordError> {
        let owed = record
            .entries
            .iter()
            .any(|entry| !entry.state.at_rest() && entry.state != State::Made);
        if owed {
            return Err(RecordError::NotSettled);
        }
        let changed: Vec<&Entry> = record
            .entries
            .iter()
            .filter(|entry| entry.state == State::Foreign && self.stands(entry))
            .collect();
        let made = record
            .entries
            .iter()
            .filter(|entry| entry.state == State::Made)
            .count();
        if made + changed.len() >= MAX_COPIES {
            return Err(match changed.first() {
                Some(entry) => RecordError::CopyLeft {
                    path: self.left_path(entry),
                },
                None => RecordError::NotSettled,
            });
        }
        if !valid_name(name) || record.entries.iter().any(|entry| entry.name == name) {
            return Err(RecordError::Name(name.to_owned()));
        }
        let mut next = record.clone();
        next.entries.push(Entry {
            name: name.to_owned(),
            state: State::Writing,
            from_version,
            identity: None,
            size: None,
            sha256: None,
        });
        self.commit(record, next)
    }

    /// Step 2: records the device and file number of the partial the guard
    /// just created, so the next open can tell it from another file.
    ///
    /// # Errors
    /// [`RecordError::NoEntry`] or a failed R.
    pub fn identity(
        &self,
        record: &mut Record,
        name: &str,
        created: &FileFacts,
    ) -> Result<(), RecordError> {
        let mut next = record.clone();
        next.entry_mut(name, State::Writing)?.identity = Some((created.dev, created.ino));
        self.commit(record, next)
    }

    /// Step 3: the partial passed its checks and has this size and hash.
    ///
    /// When a `made` copy holds the same hash and its file is still there
    /// and unchanged, the database has not changed since that copy: the
    /// partial is removed and the entry dropped, and the kept copy stays the
    /// way back. Otherwise the new copy is kept.
    ///
    /// The check-then-remove race on these files is fixed on the folder-handle card `cc3ded66`.
    ///
    /// # Errors
    /// [`RecordError::NoEntry`] or a failed R.
    pub fn checked(
        &self,
        record: &mut Record,
        name: &str,
        size: u64,
        sha256: &str,
    ) -> Result<AfterCheck, RecordError> {
        let mut next = record.clone();
        let entry = next.entry_mut(name, State::Writing)?;
        entry.state = State::Checked;
        entry.size = Some(size);
        entry.sha256 = Some(sha256.to_owned());
        self.commit(record, next)?;
        let Some(kept) = record
            .entries
            .iter()
            .find(|entry| {
                entry.state == State::Made
                    && entry.sha256.as_deref() == Some(sha256)
                    && matches!(self.found(&self.copy_path(&entry.name), entry), Found::Same)
            })
            .map(|entry| entry.name.clone())
        else {
            return Ok(AfterCheck::New);
        };
        let reconciled = self.settle(record.clone(), None)?;
        *record = reconciled.0;
        Ok(AfterCheck::SameAs {
            kept,
            warnings: reconciled.1,
        })
    }

    /// Step 4: the copy has its final name and the folder is flushed. Only
    /// after this returned `Ok` may an apply run.
    ///
    /// # Errors
    /// [`RecordError::NoEntry`] or a failed R.
    pub fn made(&self, record: &mut Record, name: &str) -> Result<(), RecordError> {
        let mut next = record.clone();
        next.entry_mut(name, State::Checked)?.state = State::Made;
        self.commit(record, next)
    }

    /// Before a new copy: with [`MAX_COPIES`] copies kept, every one but the
    /// first gives way. One R marks them `removing`; they are removed; one R
    /// drops them. One whose bytes changed stays, `foreign`, and still counts.
    ///
    /// The check-then-remove race on these files is fixed on the folder-handle card `cc3ded66`.
    ///
    /// # Errors
    /// A failed R, or a folder flush that failed.
    pub fn make_room(&self, record: &mut Record) -> Result<Vec<Warning>, RecordError> {
        let made: Vec<String> = record
            .entries
            .iter()
            .filter(|entry| entry.state == State::Made)
            .map(|entry| entry.name.clone())
            .collect();
        if made.len() < MAX_COPIES {
            return Ok(Vec::new());
        }
        let mut next = record.clone();
        for entry in &mut next.entries {
            if entry.state == State::Made && entry.name != made[0] {
                entry.state = State::Removing;
            }
        }
        self.commit(record, next)?;
        let (settled, warnings) = self.settle(record.clone(), Some(Source::Due))?;
        *record = settled;
        Ok(warnings)
    }

    /// Brings the record to rest, as far as it safely can, after a stop at
    /// any step. The caller holds the lock and ran its probes again, and
    /// says what they found.
    ///
    /// - `writing`: an absent partial is dropped; one that is still the file
    ///   the guard created is removed; any other becomes `abandoned`.
    /// - `checked`: its file, partial or final, is removed when it matches;
    ///   otherwise it becomes `foreign`. No apply ran after it.
    /// - `made`: kept while an upgrade is due or the upgraded database failed
    ///   its checks; once it passed them, one R marks every one `removing`.
    /// - `removing`: removed when it matches, dropped when gone, `foreign`
    ///   when changed; a removal that fails stays owed.
    ///
    /// # Errors
    /// A failed R, or a folder flush that failed. The run must end.
    pub fn reconcile(
        &self,
        record: Record,
        source: Source,
    ) -> Result<(Record, Vec<Warning>), RecordError> {
        self.settle(record, Some(source))
    }

    /// [`Self::reconcile`]; with no `source`, only the work a stop left is done
    /// and `made` copies are kept. An `abandoned` or `foreign` entry whose
    /// files are both gone is dropped.
    ///
    /// The check-then-remove race on these files is fixed on the folder-handle card `cc3ded66`.
    fn settle(
        &self,
        mut record: Record,
        source: Option<Source>,
    ) -> Result<(Record, Vec<Warning>), RecordError> {
        if source == Some(Source::Current { checked: true })
            && record
                .entries
                .iter()
                .any(|entry| entry.state == State::Made)
        {
            let mut next = record.clone();
            for entry in &mut next.entries {
                if entry.state == State::Made {
                    entry.state = State::Removing;
                }
            }
            self.commit(&mut record, next)?;
        }
        let mut warnings = Vec::new();
        let mut removed = false;
        let mut next = Record::default();
        for mut entry in record.entries.clone() {
            let keep = match entry.state {
                State::Writing => self.settle_writing(&mut entry, &mut warnings, &mut removed),
                State::Checked => {
                    let paths = [self.partial_path(&entry.name), self.copy_path(&entry.name)];
                    self.settle_files(&mut entry, &paths, &mut warnings, &mut removed)
                }
                State::Removing => {
                    let paths = [self.copy_path(&entry.name)];
                    self.settle_files(&mut entry, &paths, &mut warnings, &mut removed)
                }
                State::Made => {
                    if source == Some(Source::Current { checked: false }) {
                        warnings.push(Warning::Kept(self.copy_path(&entry.name)));
                    }
                    true
                }
                State::Abandoned | State::Foreign => {
                    let stands = self.stands(&entry);
                    if stands {
                        warnings.push(Warning::Left(self.left_path(&entry)));
                    }
                    stands
                }
            };
            if keep {
                next.entries.push(entry);
            }
        }
        if removed {
            self.edge
                .sync_dir(&self.backups)
                .map_err(io_at("flushing the backups folder", &self.backups))?;
        }
        if next != record {
            self.commit(&mut record, next)?;
        }
        Ok((record, warnings))
    }

    /// Row 1: an unfinished partial. Says whether the entry stays.
    fn settle_writing(
        &self,
        entry: &mut Entry,
        warnings: &mut Vec<Warning>,
        removed: &mut bool,
    ) -> bool {
        let partial = self.partial_path(&entry.name);
        let facts = match self.edge.facts(&partial) {
            Ok(None) => return false,
            Ok(Some(facts)) => facts,
            Err(cause) => {
                warnings.push(Warning::NotRemoved {
                    path: partial,
                    cause,
                });
                return true;
            }
        };
        if facts.kind == FileKind::File
            && facts.nlink == 1
            && entry.identity == Some((facts.dev, facts.ino))
        {
            return match self.edge.remove_file(&partial) {
                Ok(()) => {
                    *removed = true;
                    false
                }
                Err(cause) => {
                    warnings.push(Warning::NotRemoved {
                        path: partial,
                        cause,
                    });
                    true
                }
            };
        }
        entry.state = State::Abandoned;
        warnings.push(Warning::Left(partial));
        true
    }

    /// Rows 2, 3 and 6: a hashed copy at any of `paths`. Says whether the
    /// entry stays.
    fn settle_files(
        &self,
        entry: &mut Entry,
        paths: &[PathBuf],
        warnings: &mut Vec<Warning>,
        removed: &mut bool,
    ) -> bool {
        let mut keep = false;
        for path in paths {
            match self.found(path, entry) {
                Found::Absent => {}
                Found::Same => match self.edge.remove_file(path) {
                    Ok(()) => *removed = true,
                    Err(cause) => {
                        warnings.push(Warning::NotRemoved {
                            path: path.clone(),
                            cause,
                        });
                        keep = true;
                    }
                },
                Found::Changed => {
                    entry.state = State::Foreign;
                    warnings.push(Warning::Left(path.clone()));
                    return true;
                }
                Found::Unknown(cause) => {
                    warnings.push(Warning::NotRemoved {
                        path: path.clone(),
                        cause,
                    });
                    keep = true;
                }
            }
        }
        keep
    }

    fn found(&self, path: &Path, entry: &Entry) -> Found {
        let facts = match self.edge.facts(path) {
            Ok(None) => return Found::Absent,
            Ok(Some(facts)) => facts,
            Err(cause) => return Found::Unknown(cause),
        };
        if facts.kind != FileKind::File
            || facts.nlink != 1
            || Some(facts.len) != entry.size
            || entry
                .identity
                .is_some_and(|identity| identity != (facts.dev, facts.ino))
        {
            return Found::Changed;
        }
        match self.edge.hash(path) {
            Ok((size, sha256))
                if Some(size) == entry.size && entry.sha256.as_deref() == Some(&sha256) =>
            {
                Found::Same
            }
            Ok(_) => Found::Changed,
            Err(cause) => Found::Unknown(cause),
        }
    }

    /// Whether the partial or the final file of `entry` is there, or cannot
    /// be looked at.
    fn stands(&self, entry: &Entry) -> bool {
        [self.partial_path(&entry.name), self.copy_path(&entry.name)]
            .iter()
            .any(|path| !matches!(self.edge.facts(path), Ok(None)))
    }

    /// The file a warning about `entry` names: its partial while one is
    /// there, else its final name.
    fn left_path(&self, entry: &Entry) -> PathBuf {
        let partial = self.partial_path(&entry.name);
        match self.edge.facts(&partial) {
            Ok(Some(_)) => partial,
            _ => self.copy_path(&entry.name),
        }
    }

    /// One R; `record` becomes `next` only once it is written.
    fn commit(&self, record: &mut Record, next: Record) -> Result<(), RecordError> {
        self.write(&next)?;
        *record = next;
        Ok(())
    }
}

#[cfg(unix)]
impl RecordEdge for backup_copy::RealEdge {
    fn read(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        use std::io::Read as _;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = match std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(Some(bytes))
    }

    fn write_new(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt;
        // `create_new` is O_CREAT with O_EXCL, which never follows a link.
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        file.write_all(bytes)?;
        file.sync_all()
    }

    fn replace(&self, from: &Path, to: &Path) -> io::Result<()> {
        std::fs::rename(from, to)
    }

    fn hash(&self, path: &Path) -> io::Result<(u64, String)> {
        use std::os::unix::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)?;
        backup_copy::hash_of(file)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::os::unix::fs::symlink;

    use rusqlite::Connection;

    use super::*;
    use crate::backup_copy::RealEdge;

    const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Op {
        Remove,
        SyncDir,
        WriteNew,
        Replace,
    }

    /// The real file system under a temporary folder, with the n-th call of
    /// a kind failing when a test says so.
    #[derive(Default)]
    struct FakeEdge {
        fail: Vec<(Op, usize)>,
        calls: RefCell<Vec<Op>>,
    }

    impl FakeEdge {
        fn failing(fail: &[(Op, usize)]) -> Self {
            Self {
                fail: fail.to_vec(),
                calls: RefCell::default(),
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
            RealEdge.facts(path)
        }
        fn create_private_dir(&self, path: &Path) -> io::Result<()> {
            RealEdge.create_private_dir(path)
        }
        fn create_private_file(&self, path: &Path) -> io::Result<FileFacts> {
            RealEdge.create_private_file(path)
        }
        fn rename_no_replace(&self, from: &Path, to: &Path) -> io::Result<()> {
            RealEdge.rename_no_replace(from, to)
        }
        fn remove_file(&self, path: &Path) -> io::Result<()> {
            self.enter(Op::Remove)?;
            RealEdge.remove_file(path)
        }
        fn sync_file(&self, path: &Path) -> io::Result<()> {
            RealEdge.sync_file(path)
        }
        fn sync_dir(&self, path: &Path) -> io::Result<()> {
            self.enter(Op::SyncDir)?;
            RealEdge.sync_dir(path)
        }
        fn free_bytes(&self, dir: &Path) -> io::Result<u64> {
            RealEdge.free_bytes(dir)
        }
        fn user(&self) -> u32 {
            RealEdge.user()
        }
        fn utc_stamp(&self) -> String {
            RealEdge.utc_stamp()
        }
        fn random_part(&self) -> io::Result<String> {
            RealEdge.random_part()
        }
    }

    impl RecordEdge for FakeEdge {
        fn read(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
            RealEdge.read(path)
        }
        fn write_new(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
            self.enter(Op::WriteNew)?;
            RealEdge.write_new(path, bytes)
        }
        fn replace(&self, from: &Path, to: &Path) -> io::Result<()> {
            self.enter(Op::Replace)?;
            RealEdge.replace(from, to)
        }
        fn hash(&self, path: &Path) -> io::Result<(u64, String)> {
            RealEdge.hash(path)
        }
    }

    /// A folder with a made-up database file in it; no test uses a real one.
    fn database() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("board.db");
        std::fs::write(&database, b"made-up database bytes").unwrap();
        (dir, database)
    }

    /// Every name in `dir` with its bytes; links by their target.
    fn listing(dir: &Path) -> BTreeMap<String, Vec<u8>> {
        let mut out = BTreeMap::new();
        let Ok(entries) = std::fs::read_dir(dir) else {
            return out;
        };
        for entry in entries {
            let entry = entry.unwrap();
            let kind = entry.file_type().unwrap();
            let bytes = if kind.is_dir() {
                b"folder".to_vec()
            } else if kind.is_symlink() {
                format!(
                    "link to {}",
                    std::fs::read_link(entry.path()).unwrap().display()
                )
                .into_bytes()
            } else {
                std::fs::read(entry.path()).unwrap()
            };
            out.insert(entry.file_name().to_string_lossy().into_owned(), bytes);
        }
        out
    }

    fn names(dir: &Path) -> Vec<String> {
        listing(dir).into_keys().collect()
    }

    fn states(record: &Record) -> Vec<(String, State)> {
        record
            .entries
            .iter()
            .map(|entry| (entry.name.clone(), entry.state))
            .collect()
    }

    fn read_record<E: RecordEdge>(records: &Records<'_, E>) -> Record {
        match records.load().unwrap() {
            Loaded::Read(record) => record,
            Loaded::Absent => Record::default(),
            Loaded::Unreadable(why) => panic!("the record cannot be read: {why}"),
        }
    }

    /// Runs the steps of one copy up to the R of `made`, with `bytes` as the
    /// copy, the way the guard will.
    fn make_copy<E: RecordEdge>(
        records: &Records<'_, E>,
        record: &mut Record,
        name: &str,
        bytes: &[u8],
    ) -> AfterCheck {
        records.begin(record, name, 7).unwrap();
        let partial = records.partial_path(name);
        let created = RealEdge.create_private_file(&partial).unwrap();
        records.identity(record, name, &created).unwrap();
        std::fs::write(&partial, bytes).unwrap();
        let (size, sha256) = RealEdge.hash(&partial).unwrap();
        let after = records.checked(record, name, size, &sha256).unwrap();
        if matches!(after, AfterCheck::New) {
            RealEdge
                .rename_no_replace(&partial, &records.copy_path(name))
                .unwrap();
            records.made(record, name).unwrap();
        }
        after
    }

    fn entry(name: &str, state: State) -> Entry {
        Entry {
            name: name.to_owned(),
            state,
            from_version: 7,
            identity: None,
            size: None,
            sha256: None,
        }
    }

    /// An entry that lists the file now at `path`, as the guard recorded it.
    fn listed(name: &str, state: State, path: &Path) -> Entry {
        let facts = RealEdge.facts(path).unwrap().unwrap();
        let (size, sha256) = RealEdge.hash(path).unwrap();
        Entry {
            identity: Some((facts.dev, facts.ino)),
            size: Some(size),
            sha256: Some(sha256),
            ..entry(name, state)
        }
    }

    fn put(path: &Path, bytes: &[u8]) {
        RealEdge.create_private_file(path).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn the_record_reads_back_whole_what_was_written() {
        let (_dir, db) = database();
        let records = Records::new(&RealEdge, &db).unwrap();
        let record = Record {
            entries: vec![
                Entry {
                    identity: Some((1, 2)),
                    size: Some(3),
                    sha256: Some(SHA_A.to_owned()),
                    ..entry("one copy.backup.db", State::Made)
                },
                entry("two.backup.db", State::Writing),
                Entry {
                    identity: Some((4, 5)),
                    ..entry("three.backup.db", State::Abandoned)
                },
            ],
        };

        records.write(&record).unwrap();

        assert_eq!(records.load().unwrap(), Loaded::Read(record));
        let backups = db.parent().unwrap().join(FOLDER);
        assert_eq!(names(&backups), ["board.db.record"]);
        let mode = RealEdge
            .facts(&records.record_path())
            .unwrap()
            .unwrap()
            .mode;
        assert_eq!(mode, 0o600);
        assert_eq!(RealEdge.facts(&backups).unwrap().unwrap().mode, 0o700);
    }

    #[test]
    fn a_record_that_is_not_whole_or_not_its_own_cannot_be_read() {
        let good = format!("{HEADER}\nmade\tc.db\t7\t1\t2\t3\t{SHA_A}\nend\t1\n");
        let cases: [(&str, String); 11] = [
            ("empty", String::new()),
            ("cut in the first line", "hylla upg".to_owned()),
            (
                "cut before its end line",
                format!("{HEADER}\nmade\tc.db\t7\t1\t2\t3\t{SHA_A}\n"),
            ),
            ("cut inside its end line", good[..good.len() - 2].to_owned()),
            (
                "another first line",
                good.replace(HEADER, "hylla upgrade record 2"),
            ),
            ("a wrong count", good.replace("end\t1", "end\t2")),
            ("an unknown state", good.replace("made", "kept")),
            ("a hash that is not one", good.replace(SHA_A, "abc")),
            ("a name with a slash", good.replace("c.db", "../c.db")),
            (
                "a made copy with no hash",
                good.replace(&format!("\t3\t{SHA_A}"), "\t-\t-"),
            ),
            (
                "one copy named twice",
                format!(
                    "{HEADER}\nwriting\tc.db\t7\t-\t-\t-\t-\nwriting\tc.db\t7\t-\t-\t-\t-\nend\t2\n"
                ),
            ),
        ];
        let (_dir, db) = database();
        let records = Records::new(&RealEdge, &db).unwrap();
        records.write(&Record::default()).unwrap();
        std::fs::write(records.record_path(), &good).unwrap();
        assert!(
            matches!(records.load().unwrap(), Loaded::Read(_)),
            "the control reads"
        );
        for (name, text) in cases {
            std::fs::write(records.record_path(), &text).unwrap();

            let loaded = records.load().unwrap();

            assert!(
                matches!(loaded, Loaded::Unreadable(_)),
                "{name}: {loaded:?}"
            );
        }
    }

    #[test]
    fn a_current_database_with_nothing_owed_opens_with_no_lock_and_no_write() {
        struct Case {
            name: &'static str,
            arrange: fn(&Records<'_, RealEdge>),
            warnings: fn(&[Warning]) -> bool,
        }
        let cases = [
            Case {
                name: "no record and no folder",
                arrange: |_| {},
                warnings: <[Warning]>::is_empty,
            },
            Case {
                name: "an empty record",
                arrange: |records| records.write(&Record::default()).unwrap(),
                warnings: <[Warning]>::is_empty,
            },
            Case {
                name: "a record whose entries are at rest",
                arrange: |records| {
                    records.write(&Record::default()).unwrap();
                    put(&records.copy_path("changed.db"), b"changed");
                    put(&records.copy_path("left.db"), b"left");
                    records
                        .write(&Record {
                            entries: vec![
                                entry("left.db", State::Abandoned),
                                entry("changed.db", State::Foreign),
                            ],
                        })
                        .unwrap();
                },
                warnings: |warnings| {
                    matches!(warnings, [Warning::Left(a), Warning::Left(b)]
                        if a.ends_with("left.db") && b.ends_with("changed.db"))
                },
            },
            Case {
                name: "an unreadable record",
                arrange: |records| {
                    records.write(&Record::default()).unwrap();
                    std::fs::write(records.record_path(), b"not a record").unwrap();
                },
                warnings: |warnings| matches!(warnings, [Warning::Unreadable { path, .. }] if path.ends_with("board.db.record")),
            },
            Case {
                name: "a file the guard did not write at the scratch name",
                arrange: |records| {
                    records.write(&Record::default()).unwrap();
                    std::fs::write(records.scratch_path(), b"a person's notes").unwrap();
                },
                warnings: |warnings| matches!(warnings, [Warning::ScratchNotOurs(path)] if path.ends_with("board.db.record.new")),
            },
        ];
        for case in cases {
            let (dir, db) = database();
            let records = Records::new(&RealEdge, &db).unwrap();
            (case.arrange)(&records);
            let before = listing(&dir.path().join(FOLDER));
            let had_folder = dir.path().join(FOLDER).exists();
            let edge = FakeEdge::default();
            let watched = Records::new(&edge, &db).unwrap();

            let opening = watched.opening(false).expect(case.name);

            let Opening::Return(warnings) = opening else {
                panic!("{}: {opening:?}", case.name);
            };
            assert!((case.warnings)(&warnings), "{}: {warnings:?}", case.name);
            assert!(
                edge.calls.borrow().is_empty(),
                "{}: {:?}",
                case.name,
                edge.calls
            );
            assert_eq!(listing(&dir.path().join(FOLDER)), before, "{}", case.name);
            assert_eq!(
                dir.path().join(FOLDER).exists(),
                had_folder,
                "{}",
                case.name
            );
        }
    }

    #[test]
    fn an_upgrade_due_with_an_unreadable_record_is_refused_and_touches_nothing() {
        let (dir, db) = database();
        let records = Records::new(&RealEdge, &db).unwrap();
        records.write(&Record::default()).unwrap();
        std::fs::write(records.record_path(), b"not a record").unwrap();
        let before = listing(&dir.path().join(FOLDER));

        let refused = records.opening(true).unwrap_err();

        assert!(
            matches!(refused, RecordError::Unreadable { .. }),
            "{refused:?}"
        );
        assert_eq!(listing(&dir.path().join(FOLDER)), before);
    }

    #[test]
    fn a_record_that_owes_work_is_reconciled_even_when_the_database_is_current() {
        let (_dir, db) = database();
        let records = Records::new(&RealEdge, &db).unwrap();
        let mut record = Record::default();
        make_copy(&records, &mut record, "c.db", b"copy");

        for due in [false, true] {
            let opening = records.opening(due).unwrap();

            assert!(
                matches!(&opening, Opening::Reconcile(found) if *found == record),
                "{due}: {opening:?}"
            );
        }
        assert!(matches!(
            records.opening(true).unwrap(),
            Opening::Reconcile(_)
        ));
    }

    /// One state a stop can leave, and what the next open must make of it.
    struct Row {
        name: &'static str,
        /// Makes the files and returns the record as the stop left it.
        arrange: fn(&Records<'_, RealEdge>) -> Record,
        source: Source,
        entries: &'static [(&'static str, State)],
        /// The names in `backups` afterwards, beside the record and the
        /// stranger.
        files: &'static [&'static str],
    }

    #[test]
    fn every_stop_is_recovered_by_the_next_open_and_an_unlisted_file_is_never_touched() {
        let rows = [
            Row {
                name: "row 1: named, no partial yet",
                arrange: |_| Record {
                    entries: vec![entry("c.db", State::Writing)],
                },
                source: Source::Due,
                entries: &[],
                files: &[],
            },
            Row {
                name: "row 1: the unfinished partial is the file the guard made",
                arrange: |records| {
                    let created = RealEdge
                        .create_private_file(&records.partial_path("c.db"))
                        .unwrap();
                    Record {
                        entries: vec![Entry {
                            identity: Some((created.dev, created.ino)),
                            ..entry("c.db", State::Writing)
                        }],
                    }
                },
                source: Source::Due,
                entries: &[],
                files: &[],
            },
            Row {
                name: "row 1: a partial, and its identity never reached the record",
                arrange: |records| {
                    put(&records.partial_path("c.db"), b"half");
                    Record {
                        entries: vec![entry("c.db", State::Writing)],
                    }
                },
                source: Source::Due,
                entries: &[("c.db", State::Abandoned)],
                files: &["c.db.partial"],
            },
            Row {
                name: "row 1: another file sits at the partial's name",
                arrange: |records| {
                    put(&records.partial_path("c.db"), b"another");
                    Record {
                        entries: vec![Entry {
                            identity: Some((0, 0)),
                            ..entry("c.db", State::Writing)
                        }],
                    }
                },
                source: Source::Due,
                entries: &[("c.db", State::Abandoned)],
                files: &["c.db.partial"],
            },
            Row {
                name: "row 2: a checked partial, unchanged",
                arrange: |records| {
                    let partial = records.partial_path("c.db");
                    put(&partial, b"checked copy");
                    Record {
                        entries: vec![listed("c.db", State::Checked, &partial)],
                    }
                },
                source: Source::Due,
                entries: &[],
                files: &[],
            },
            Row {
                name: "row 2: a checked partial with one byte changed",
                arrange: |records| {
                    let partial = records.partial_path("c.db");
                    put(&partial, b"checked copy");
                    let record = Record {
                        entries: vec![listed("c.db", State::Checked, &partial)],
                    };
                    std::fs::write(&partial, b"checked cop!").unwrap();
                    record
                },
                source: Source::Due,
                entries: &[("c.db", State::Foreign)],
                files: &["c.db.partial"],
            },
            Row {
                name: "row 3: renamed, its made never recorded",
                arrange: |records| {
                    let path = records.copy_path("c.db");
                    put(&path, b"checked copy");
                    Record {
                        entries: vec![listed("c.db", State::Checked, &path)],
                    }
                },
                source: Source::Due,
                entries: &[],
                files: &[],
            },
            Row {
                name: "row 4: made, the upgrade failed or never ran",
                arrange: |records| {
                    let path = records.copy_path("c.db");
                    put(&path, b"the way back");
                    Record {
                        entries: vec![listed("c.db", State::Made, &path)],
                    }
                },
                source: Source::Due,
                entries: &[("c.db", State::Made)],
                files: &["c.db"],
            },
            Row {
                name: "row 5: the applies committed and the database passed its checks",
                arrange: |records| {
                    let first = records.copy_path("first.db");
                    let second = records.copy_path("second.db");
                    put(&first, b"first");
                    put(&second, b"second");
                    Record {
                        entries: vec![
                            listed("first.db", State::Made, &first),
                            listed("second.db", State::Made, &second),
                        ],
                    }
                },
                source: Source::Current { checked: true },
                entries: &[],
                files: &[],
            },
            Row {
                name: "row 5: the upgraded database failed its checks",
                arrange: |records| {
                    let path = records.copy_path("c.db");
                    put(&path, b"the way back");
                    Record {
                        entries: vec![listed("c.db", State::Made, &path)],
                    }
                },
                source: Source::Current { checked: false },
                entries: &[("c.db", State::Made)],
                files: &["c.db"],
            },
            Row {
                name: "row 6: owed a removal, already gone",
                arrange: |_| Record {
                    entries: vec![Entry {
                        size: Some(1),
                        sha256: Some(SHA_A.to_owned()),
                        ..entry("c.db", State::Removing)
                    }],
                },
                source: Source::Current { checked: true },
                entries: &[],
                files: &[],
            },
            Row {
                name: "row 6: owed a removal, unchanged",
                arrange: |records| {
                    let path = records.copy_path("c.db");
                    put(&path, b"done with");
                    Record {
                        entries: vec![listed("c.db", State::Removing, &path)],
                    }
                },
                source: Source::Current { checked: true },
                entries: &[],
                files: &[],
            },
            Row {
                name: "row 6: owed a removal, changed since",
                arrange: |records| {
                    let path = records.copy_path("c.db");
                    put(&path, b"done with");
                    let record = Record {
                        entries: vec![listed("c.db", State::Removing, &path)],
                    };
                    std::fs::write(&path, b"done wit!").unwrap();
                    record
                },
                source: Source::Current { checked: true },
                entries: &[("c.db", State::Foreign)],
                files: &["c.db"],
            },
        ];
        for row in rows {
            let (dir, db) = database();
            let backups = dir.path().join(FOLDER);
            let records = Records::new(&RealEdge, &db).unwrap();
            records.write(&Record::default()).unwrap();
            let stranger = backups.join("c.db.stranger");
            std::fs::write(&stranger, b"not the guard's").unwrap();
            let record = (row.arrange)(&records);
            records.write(&record).unwrap();

            let (after, _warnings) = records.reconcile(record, row.source).expect(row.name);

            let expected: Vec<(String, State)> = row
                .entries
                .iter()
                .map(|(name, state)| ((*name).to_owned(), *state))
                .collect();
            assert_eq!(states(&after), expected, "{}", row.name);
            assert_eq!(read_record(&records), after, "{}", row.name);
            let mut files: Vec<String> = row.files.iter().map(|name| (*name).to_owned()).collect();
            files.extend(["board.db.record".to_owned(), "c.db.stranger".to_owned()]);
            files.sort();
            assert_eq!(names(&backups), files, "{}", row.name);
            assert_eq!(
                std::fs::read(&stranger).unwrap(),
                b"not the guard's",
                "{}",
                row.name
            );
        }
    }

    #[test]
    fn a_removal_that_fails_stays_owed_and_the_next_open_does_it() {
        let (dir, db) = database();
        let backups = dir.path().join(FOLDER);
        let mut record = Record::default();
        make_copy(
            &Records::new(&RealEdge, &db).unwrap(),
            &mut record,
            "c.db",
            b"copy",
        );
        let edge = FakeEdge::failing(&[(Op::Remove, 1)]);
        let records = Records::new(&edge, &db).unwrap();

        let (after, warnings) = records
            .reconcile(record, Source::Current { checked: true })
            .unwrap();

        assert_eq!(states(&after), [("c.db".to_owned(), State::Removing)]);
        assert!(
            matches!(&warnings[..], [Warning::NotRemoved { path, .. }] if path.ends_with("c.db")),
            "{warnings:?}"
        );
        assert!(backups.join("c.db").exists());
        let Opening::Reconcile(owed) = records.opening(false).unwrap() else {
            panic!("an owed removal is not at rest");
        };
        let (after, warnings) = records
            .reconcile(owed, Source::Current { checked: true })
            .unwrap();
        assert!(
            after.entries.is_empty() && warnings.is_empty(),
            "{after:?} {warnings:?}"
        );
        assert_eq!(names(&backups), ["board.db.record"]);
    }

    #[test]
    fn a_failed_record_write_ends_the_step_and_the_old_or_the_new_record_is_safe() {
        // The R of `made`: the replace fails (the old record, `checked`,
        // survives) or the flush after it fails (the new one, `made`, may).
        struct Case {
            name: &'static str,
            fail: (Op, usize),
            survives: State,
            files: &'static [&'static str],
        }
        let cases = [
            Case {
                name: "the replace fails",
                fail: (Op::Replace, 4),
                survives: State::Checked,
                files: &["board.db.record"],
            },
            Case {
                name: "the flush after the replace fails",
                fail: (Op::SyncDir, 5),
                survives: State::Made,
                files: &["board.db.record", "c.db"],
            },
        ];
        for case in cases {
            let (dir, db) = database();
            let backups = dir.path().join(FOLDER);
            let edge = FakeEdge::failing(&[case.fail]);
            let records = Records::new(&edge, &db).unwrap();
            let mut record = Record::default();
            records.begin(&mut record, "c.db", 7).unwrap();
            let partial = records.partial_path("c.db");
            let created = RealEdge.create_private_file(&partial).unwrap();
            records.identity(&mut record, "c.db", &created).unwrap();
            std::fs::write(&partial, b"copy").unwrap();
            let (size, sha256) = RealEdge.hash(&partial).unwrap();
            assert!(matches!(
                records.checked(&mut record, "c.db", size, &sha256).unwrap(),
                AfterCheck::New
            ));
            RealEdge
                .rename_no_replace(&partial, &records.copy_path("c.db"))
                .unwrap();

            let failed = records.made(&mut record, "c.db");

            assert!(
                matches!(failed, Err(RecordError::Io { .. })),
                "{}: {failed:?}",
                case.name
            );
            assert_eq!(
                states(&record),
                [("c.db".to_owned(), State::Checked)],
                "{}",
                case.name
            );
            let survived = read_record(&records);
            assert_eq!(
                states(&survived),
                [("c.db".to_owned(), case.survives)],
                "{}",
                case.name
            );
            let next = Records::new(&RealEdge, &db).unwrap();
            let (after, _) = next.reconcile(survived, Source::Due).unwrap();
            assert_eq!(
                after.entries.is_empty(),
                case.survives == State::Checked,
                "{}: {after:?}",
                case.name
            );
            assert_eq!(names(&backups), case.files, "{}", case.name);
        }
    }

    #[test]
    fn a_leftover_scratch_record_is_overwritten_only_when_it_is_the_guards_own() {
        let ours = [
            ("empty", Vec::new()),
            ("its first line cut short", b"hylla upgrade rec".to_vec()),
            (
                "whole first line, body cut",
                format!("{HEADER}\nmade\tc.d").into_bytes(),
            ),
            (
                "whole first line, body edited",
                format!("{HEADER}\nanything at all\n").into_bytes(),
            ),
        ];
        for (name, bytes) in ours {
            let (_dir, db) = database();
            let records = Records::new(&RealEdge, &db).unwrap();
            records.write(&Record::default()).unwrap();
            std::fs::write(records.scratch_path(), &bytes).unwrap();
            let record = Record {
                entries: vec![entry("c.db", State::Writing)],
            };

            records.write(&record).expect(name);

            assert_eq!(read_record(&records), record, "{name}");
            assert!(!records.scratch_path().exists(), "{name}");
        }

        type Arrange = fn(&Path);
        let theirs: [(&str, Arrange); 3] = [
            ("a person's text", |path| {
                std::fs::write(path, b"my notes\n").unwrap()
            }),
            ("a link", |path| {
                symlink("/nonexistent/target", path).unwrap()
            }),
            ("a folder", |path| std::fs::create_dir(path).unwrap()),
        ];
        for (name, arrange) in theirs {
            let (dir, db) = database();
            let records = Records::new(&RealEdge, &db).unwrap();
            records.write(&Record::default()).unwrap();
            arrange(&records.scratch_path());
            let before = listing(&dir.path().join(FOLDER));

            let refused = records.write(&Record {
                entries: vec![entry("c.db", State::Writing)],
            });

            assert!(
                matches!(refused, Err(RecordError::ScratchNotOurs { .. })),
                "{name}: {refused:?}"
            );
            assert_eq!(listing(&dir.path().join(FOLDER)), before, "{name}");
        }
    }

    #[test]
    fn a_new_copy_waits_until_the_record_owes_nothing() {
        let (_dir, db) = database();
        let records = Records::new(&RealEdge, &db).unwrap();
        let mut record = Record::default();
        records.begin(&mut record, "a.db", 7).unwrap();

        assert!(matches!(
            records.begin(&mut record, "b.db", 7),
            Err(RecordError::NotSettled)
        ));
        assert!(matches!(
            records.begin(&mut Record::default(), "a/b.db", 7),
            Err(RecordError::Name(_))
        ));
    }

    #[test]
    fn after_a_failed_upgrade_the_first_copy_is_kept_and_never_more_than_two_stand() {
        let (dir, db) = database();
        let backups = dir.path().join(FOLDER);
        let records = Records::new(&RealEdge, &db).unwrap();
        let mut record = Record::default();
        assert!(matches!(
            make_copy(&records, &mut record, "first.db", b"version 7"),
            AfterCheck::New
        ));

        // The upgrade failed with the database unchanged: no second copy.
        let after = make_copy(&records, &mut record, "again.db", b"version 7");
        assert!(
            matches!(&after, AfterCheck::SameAs { kept, warnings } if kept == "first.db" && warnings.is_empty()),
            "{after:?}"
        );
        assert_eq!(states(&record), [("first.db".to_owned(), State::Made)]);
        assert_eq!(names(&backups), ["board.db.record", "first.db"]);

        // It failed part-way and changed the database: a second copy.
        assert!(matches!(
            make_copy(&records, &mut record, "second.db", b"half upgraded"),
            AfterCheck::New
        ));
        assert_eq!(
            names(&backups),
            ["board.db.record", "first.db", "second.db"]
        );
        assert!(matches!(
            records.begin(&mut record, "third.db", 7),
            Err(RecordError::NotSettled)
        ));

        // A third try replaces the second, never the first.
        let warnings = records.make_room(&mut record).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(names(&backups), ["board.db.record", "first.db"]);
        assert!(matches!(
            make_copy(&records, &mut record, "third.db", b"further along"),
            AfterCheck::New
        ));
        assert_eq!(
            states(&record),
            [
                ("first.db".to_owned(), State::Made),
                ("third.db".to_owned(), State::Made)
            ]
        );
        assert_eq!(
            std::fs::read(backups.join("first.db")).unwrap(),
            b"version 7"
        );

        // Success, and checks passed: nothing stays.
        let (record, warnings) = records
            .reconcile(record, Source::Current { checked: true })
            .unwrap();
        assert!(record.entries.is_empty() && warnings.is_empty());
        assert_eq!(names(&backups), ["board.db.record"]);
        assert!(
            matches!(records.opening(false).unwrap(), Opening::Return(warnings) if warnings.is_empty())
        );
    }

    #[test]
    fn a_same_hash_counts_only_while_the_kept_copy_is_there_and_unchanged() {
        type Arrange = fn(&Path);
        let cases: [(&str, Arrange, bool); 3] = [
            (
                "the kept copy is deleted",
                |path| std::fs::remove_file(path).unwrap(),
                false,
            ),
            (
                "the kept copy is edited",
                |path| std::fs::write(path, b"version 8").unwrap(),
                false,
            ),
            ("the kept copy is untouched", |_| {}, true),
        ];
        for (name, arrange, same) in cases {
            let (dir, db) = database();
            let backups = dir.path().join(FOLDER);
            let records = Records::new(&RealEdge, &db).unwrap();
            let mut record = Record::default();
            make_copy(&records, &mut record, "first.db", b"version 7");
            arrange(&backups.join("first.db"));

            let after = make_copy(&records, &mut record, "again.db", b"version 7");

            if same {
                assert!(
                    matches!(&after, AfterCheck::SameAs { kept, .. } if kept == "first.db"),
                    "{name}: {after:?}"
                );
                assert!(!backups.join("again.db").exists(), "{name}");
            } else {
                assert!(matches!(after, AfterCheck::New), "{name}: {after:?}");
                assert_eq!(
                    std::fs::read(backups.join("again.db")).unwrap(),
                    b"version 7",
                    "{name}"
                );
            }
        }
    }

    #[test]
    fn a_file_left_in_place_leaves_the_record_once_it_is_gone() {
        let (dir, db) = database();
        let backups = dir.path().join(FOLDER);
        let records = Records::new(&RealEdge, &db).unwrap();
        records.write(&Record::default()).unwrap();
        put(&backups.join("stays.db"), b"edited by a person");
        let record = Record {
            entries: vec![
                entry("gone.db", State::Foreign),
                entry("gone-partial.db", State::Abandoned),
                entry("stays.db", State::Foreign),
            ],
        };
        records.write(&record).unwrap();

        let Opening::Reconcile(owed) = records.opening(false).unwrap() else {
            panic!("a record naming a file that is gone is not at rest");
        };
        let (after, warnings) = records
            .reconcile(owed, Source::Current { checked: true })
            .unwrap();

        assert_eq!(states(&after), [("stays.db".to_owned(), State::Foreign)]);
        assert!(
            matches!(&warnings[..], [Warning::Left(path)] if path.ends_with("stays.db")),
            "{warnings:?}"
        );
        assert_eq!(read_record(&records), after);
        let Opening::Return(warnings) = records.opening(false).unwrap() else {
            panic!("a record whose every file stands is at rest");
        };
        assert!(
            matches!(&warnings[..], [Warning::Left(path)] if path.ends_with("stays.db")),
            "{warnings:?}"
        );
    }

    #[test]
    fn a_changed_copy_that_stands_counts_toward_the_two_and_is_never_removed() {
        let (dir, db) = database();
        let backups = dir.path().join(FOLDER);
        let records = Records::new(&RealEdge, &db).unwrap();
        let mut record = Record::default();
        make_copy(&records, &mut record, "first.db", b"version 7");
        make_copy(&records, &mut record, "second.db", b"half upgraded");
        std::fs::write(backups.join("second.db"), b"edited by a person").unwrap();

        let warnings = records.make_room(&mut record).unwrap();

        assert!(
            matches!(&warnings[..], [Warning::Left(path)] if path.ends_with("second.db")),
            "{warnings:?}"
        );
        assert_eq!(
            states(&record),
            [
                ("first.db".to_owned(), State::Made),
                ("second.db".to_owned(), State::Foreign)
            ]
        );
        let refused = records.begin(&mut record, "third.db", 7);
        assert!(
            matches!(&refused, Err(RecordError::CopyLeft { path }) if path.ends_with("second.db")),
            "{refused:?}"
        );
        assert_eq!(
            names(&backups),
            ["board.db.record", "first.db", "second.db"]
        );
        assert_eq!(
            std::fs::read(backups.join("second.db")).unwrap(),
            b"edited by a person"
        );
    }

    fn make_db(path: &Path, journal: &str) {
        let conn = Connection::open(path).unwrap();
        conn.query_row(&format!("PRAGMA journal_mode = {journal}"), [], |_| Ok(()))
            .unwrap();
        conn.execute_batch(
            "PRAGMA user_version = 7;
             CREATE TABLE items (id INTEGER PRIMARY KEY, body TEXT NOT NULL);
             INSERT INTO items (body) VALUES ('one'), ('two');",
        )
        .unwrap();
    }

    /// The rule above reads "unchanged" as "a new copy has the same hash".
    /// That holds only when two copies of one unchanged database are the
    /// same bytes, and a committed change gives other bytes.
    #[test]
    fn two_copies_of_an_unchanged_database_are_the_same_bytes() {
        for journal in ["DELETE", "WAL"] {
            let dir = tempfile::tempdir().unwrap();
            let source = dir.path().join("board.db");
            make_db(&source, journal);

            let first = backup_copy::checked_copy(&source, 7).expect(journal);
            let second = backup_copy::checked_copy(&source, 7).expect(journal);
            Connection::open(&source)
                .unwrap()
                .execute("INSERT INTO items (body) VALUES ('three')", [])
                .unwrap();
            let third = backup_copy::checked_copy(&source, 7).expect(journal);

            assert_ne!(first.path, second.path, "{journal}");
            assert_eq!(first.sha256, second.sha256, "{journal}");
            assert_ne!(first.sha256, third.sha256, "{journal}");
        }
    }
}
