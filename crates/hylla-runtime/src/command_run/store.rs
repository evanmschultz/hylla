//! Where command run records are kept: a trait, a store in memory and a store on files.
//!
//! A store keeps records and nothing else: the owner decides every state change. One owner is
//! the only writer of a store.
//!
//! A record the store cannot read is never dropped from a list: it is named with the folder its
//! bytes name, when they name one, so the owner can hold that folder. Only a person's word sets
//! such a record aside, and setting it aside keeps every byte.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::Value;
use uuid::Uuid;

use super::record::{CommandRunRecord, RecordEncodeError, RecordReadError};

/// The record file inside a run's folder.
const RECORD_FILE: &str = "record.json";
/// The whole new record is written here, then renamed over [`RECORD_FILE`].
const RECORD_NEXT: &str = "record.json.next";
/// The output file's place inside a run's folder.
const OUTPUT_FILE: &str = "output.log";
/// The name start of a new run's folder while it is filled. No run id starts with it.
const STAGING_PREFIX: &str = ".staging-";
/// The name start of a run folder a person set aside. No run id starts with it, and a list
/// skips it.
const SET_ASIDE_PREFIX: &str = ".set-aside-";
/// The end of the name of the note beside a set-aside folder: the folder's name, then this.
const SET_ASIDE_NOTE_SUFFIX: &str = ".json";

/// A run whose record could not be read, named with where it lies, why, and the folder its
/// bytes name.
#[derive(Debug)]
pub struct UnreadableRun {
    /// The run's folder in the store.
    pub place: PathBuf,
    /// Why its record could not be read.
    pub reason: RecordReadError,
    /// The folder the run works in, read leniently from the record's bytes: the file is a JSON
    /// object whose `folder` is an absolute path. Nothing else in it is trusted. `None` when
    /// even that cannot be read.
    pub folder: Option<PathBuf>,
}

/// What a list found: the readable records, and each run whose record could not be read.
#[derive(Debug, Default)]
pub struct CommandRunListing {
    /// The readable records, oldest asked first, then by run id.
    pub records: Vec<CommandRunRecord>,
    /// Each run whose record could not be read, by place. A broken record never stops a list
    /// and is never ignored: the owner holds the folder it names, and refuses every ask while
    /// one names no folder that can be read.
    pub unreadable: Vec<UnreadableRun>,
}

/// A run folder whose record could not be read, set aside on a person's word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetAside {
    /// Where the run's folder lay.
    pub place: PathBuf,
    /// Where the run's folder lies now, every byte kept.
    pub moved_to: PathBuf,
    /// Who set it aside.
    pub by: String,
    /// When, in milliseconds since the Unix epoch.
    pub at_ms: u64,
}

/// Why a store call failed.
#[derive(Debug, thiserror::Error)]
pub enum CommandRunStoreError {
    /// A new record was put with the id of a stored run.
    #[error("run {run_id} is already stored")]
    AlreadyStored {
        /// The run's id.
        run_id: Uuid,
    },
    /// A record was replaced, but no run with its id is stored.
    #[error("run {run_id} is not stored")]
    NotStored {
        /// The run's id.
        run_id: Uuid,
    },
    /// The run is stored, but its record could not be read.
    #[error("the record of run {run_id} at {} cannot be read: {reason}", .place.display())]
    Unreadable {
        /// The run's id.
        run_id: Uuid,
        /// The run's folder.
        place: PathBuf,
        /// Why the record could not be read.
        #[source]
        reason: RecordReadError,
    },
    /// The record could not be turned into JSON.
    #[error("the record of run {run_id} cannot be written: {reason}")]
    Encode {
        /// The run's id.
        run_id: Uuid,
        /// Why it could not be written.
        #[source]
        reason: RecordEncodeError,
    },
    /// A file or folder of the store could not be read or written.
    #[error("{}: {source}", .place.display())]
    Io {
        /// The file or folder.
        place: PathBuf,
        /// What the system said.
        #[source]
        source: io::Error,
    },
    /// The file store's root is not an absolute path.
    #[error("the store's root {} is not absolute", .root.display())]
    RootNotAbsolute {
        /// The root given.
        root: PathBuf,
    },
    /// The file store's root is not valid UTF-8, so a record could not name its output file.
    #[error("the store's root {} is not valid UTF-8", .root.display())]
    RootNotText {
        /// The root given.
        root: PathBuf,
    },
    /// A record asked to be set aside reads, so its run's folder is released by its run.
    #[error(
        "the record of run {run_id} at {} reads, so it is not set aside: release its run's \
         folder instead",
        .place.display()
    )]
    SetAsideReadable {
        /// The run's id.
        run_id: Uuid,
        /// The run's folder in the store.
        place: PathBuf,
    },
    /// The place is no run folder of this store, and none was set aside from there.
    #[error(
        "{} is no run folder of this store, and none was set aside from there",
        .place.display()
    )]
    NothingToSetAside {
        /// The place given.
        place: PathBuf,
    },
}

/// Keeps command run records. Every call is one whole step: a reader never sees half a record.
pub trait CommandRunStore: Send + Sync {
    /// Stores a new record.
    ///
    /// # Errors
    /// [`CommandRunStoreError::AlreadyStored`] when a run with its id is stored; a write failure.
    fn put_new(&self, record: &CommandRunRecord) -> Result<(), CommandRunStoreError>;

    /// Replaces the stored record with the same run id.
    ///
    /// # Errors
    /// [`CommandRunStoreError::NotStored`] when no run with its id is stored; a write failure.
    fn replace(&self, record: &CommandRunRecord) -> Result<(), CommandRunStoreError>;

    /// The record of `run_id`, or `None` when no such run is stored.
    ///
    /// # Errors
    /// [`CommandRunStoreError::Unreadable`] when the run is stored but its record cannot be
    /// read; a read failure.
    fn get(&self, run_id: Uuid) -> Result<Option<CommandRunRecord>, CommandRunStoreError>;

    /// Every stored record. A record that cannot be read is named in the listing, not an error.
    ///
    /// # Errors
    /// Only when the store itself cannot be read.
    fn list(&self) -> Result<CommandRunListing, CommandRunStoreError>;

    /// Where the output of `run_id` is to be written, or `None` when this store keeps no output.
    fn output_path(&self, run_id: Uuid) -> Option<PathBuf>;

    /// Sets aside the run folder at `place`, whose record cannot be read: it leaves the listed
    /// set with every byte kept, and the store notes who set it aside and when. A second call
    /// writes nothing and returns the first call's note. A store that never lists an unreadable
    /// record has nothing to set aside.
    ///
    /// # Errors
    /// [`CommandRunStoreError::SetAsideReadable`] when the record at `place` reads;
    /// [`CommandRunStoreError::NothingToSetAside`] when `place` is no run folder of this store
    /// and none was set aside from there; a read or write failure.
    fn set_aside(
        &self,
        place: &Path,
        _by: &str,
        _at_ms: u64,
    ) -> Result<SetAside, CommandRunStoreError> {
        Err(CommandRunStoreError::NothingToSetAside {
            place: place.to_path_buf(),
        })
    }
}

impl<S: CommandRunStore + ?Sized> CommandRunStore for Arc<S> {
    fn put_new(&self, record: &CommandRunRecord) -> Result<(), CommandRunStoreError> {
        (**self).put_new(record)
    }

    fn replace(&self, record: &CommandRunRecord) -> Result<(), CommandRunStoreError> {
        (**self).replace(record)
    }

    fn get(&self, run_id: Uuid) -> Result<Option<CommandRunRecord>, CommandRunStoreError> {
        (**self).get(run_id)
    }

    fn list(&self) -> Result<CommandRunListing, CommandRunStoreError> {
        (**self).list()
    }

    fn output_path(&self, run_id: Uuid) -> Option<PathBuf> {
        (**self).output_path(run_id)
    }

    fn set_aside(
        &self,
        place: &Path,
        by: &str,
        at_ms: u64,
    ) -> Result<SetAside, CommandRunStoreError> {
        (**self).set_aside(place, by, at_ms)
    }
}

fn sort_records(records: &mut [CommandRunRecord]) {
    records.sort_by_key(|record| (record.asked_at_ms, record.run_id));
}

/// A store in memory, for tests and for a host that keeps nothing across a restart. It keeps no
/// output.
#[derive(Debug, Default)]
pub struct MemoryCommandRunStore {
    records: Mutex<BTreeMap<Uuid, CommandRunRecord>>,
}

impl MemoryCommandRunStore {
    /// An empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Each call changes the map in one step, so a panic part way leaves no half record: the
    /// map is still whole after a poisoned lock.
    fn records(&self) -> MutexGuard<'_, BTreeMap<Uuid, CommandRunRecord>> {
        self.records.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl CommandRunStore for MemoryCommandRunStore {
    fn put_new(&self, record: &CommandRunRecord) -> Result<(), CommandRunStoreError> {
        let mut records = self.records();
        if records.contains_key(&record.run_id) {
            return Err(CommandRunStoreError::AlreadyStored {
                run_id: record.run_id,
            });
        }
        records.insert(record.run_id, record.clone());
        Ok(())
    }

    fn replace(&self, record: &CommandRunRecord) -> Result<(), CommandRunStoreError> {
        let mut records = self.records();
        let Some(stored) = records.get_mut(&record.run_id) else {
            return Err(CommandRunStoreError::NotStored {
                run_id: record.run_id,
            });
        };
        *stored = record.clone();
        Ok(())
    }

    fn get(&self, run_id: Uuid) -> Result<Option<CommandRunRecord>, CommandRunStoreError> {
        Ok(self.records().get(&run_id).cloned())
    }

    fn list(&self) -> Result<CommandRunListing, CommandRunStoreError> {
        let mut records: Vec<_> = self.records().values().cloned().collect();
        sort_records(&mut records);
        Ok(CommandRunListing {
            records,
            unreadable: Vec::new(),
        })
    }

    fn output_path(&self, _run_id: Uuid) -> Option<PathBuf> {
        None
    }
}

/// A store on files: one folder per run under a root the caller gives.
///
/// A run's folder is named for its run id. It holds `record.json`, written whole to a new file
/// and renamed over the old one, so a reader never sees half a record, and the place of
/// `output.log`. A new run's folder is filled under a staging name and renamed into place, so a
/// run folder always holds a record. The store chooses no root itself, and it never removes a
/// stored file.
///
/// A run folder whose record cannot be read is set aside by renaming it `.set-aside-<name>`
/// under the root, every byte kept. Who set it aside and when is the JSON note
/// `.set-aside-<name>.json` beside it, written before the rename. A list skips both.
#[derive(Debug, Clone)]
pub struct FileCommandRunStore {
    root: PathBuf,
}

impl FileCommandRunStore {
    /// A store on `root`, made if it does not exist.
    ///
    /// # Errors
    /// [`CommandRunStoreError::RootNotAbsolute`], [`CommandRunStoreError::RootNotText`], or a
    /// failure to make the root.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, CommandRunStoreError> {
        let root = root.into();
        if !root.is_absolute() {
            return Err(CommandRunStoreError::RootNotAbsolute { root });
        }
        if root.to_str().is_none() {
            return Err(CommandRunStoreError::RootNotText { root });
        }
        fs::create_dir_all(&root).map_err(io_at(&root))?;
        Ok(Self { root })
    }

    /// The root the store keeps its runs under.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The folder of `run_id`, named by its hyphenated lowercase id.
    #[must_use]
    pub fn run_folder(&self, run_id: Uuid) -> PathBuf {
        self.root.join(run_id.hyphenated().to_string())
    }

    /// Where a new run's folder is filled before it is renamed into place. A list skips it.
    fn staging_folder(&self, run_id: Uuid) -> PathBuf {
        self.root
            .join(format!("{STAGING_PREFIX}{}", run_id.hyphenated()))
    }

    /// Writes the whole record to a new file, then renames it over the record file. Both the
    /// file and its folder are synced, so a crash leaves the old record or the new one.
    fn write_record(
        &self,
        folder: &Path,
        record: &CommandRunRecord,
    ) -> Result<(), CommandRunStoreError> {
        let value = record
            .to_json()
            .map_err(|reason| CommandRunStoreError::Encode {
                run_id: record.run_id,
                reason,
            })?;
        let next = folder.join(RECORD_NEXT);
        let bytes = serde_json::to_vec_pretty(&value)
            .map_err(|error| io_at(&next)(io::Error::from(error)))?;
        let mut file = File::create(&next).map_err(io_at(&next))?;
        file.write_all(&bytes).map_err(io_at(&next))?;
        file.sync_all().map_err(io_at(&next))?;
        drop(file);
        let current = folder.join(RECORD_FILE);
        fs::rename(next, &current).map_err(io_at(&current))?;
        sync_folder(folder)
    }

    /// Whether the run's folder exists. A link is not followed, as in a list.
    fn is_stored(&self, folder: &Path) -> Result<bool, CommandRunStoreError> {
        match fs::symlink_metadata(folder) {
            Ok(meta) => Ok(meta.is_dir()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(io_at(folder)(error)),
        }
    }
}

impl CommandRunStore for FileCommandRunStore {
    /// The run's folder is filled under a staging name and renamed into place whole, so a
    /// reader never sees a run folder without its record.
    fn put_new(&self, record: &CommandRunRecord) -> Result<(), CommandRunStoreError> {
        let folder = self.run_folder(record.run_id);
        if self.is_stored(&folder)? {
            return Err(CommandRunStoreError::AlreadyStored {
                run_id: record.run_id,
            });
        }
        let staging = self.staging_folder(record.run_id);
        fs::create_dir(&staging).map_err(io_at(&staging))?;
        let filled = self
            .write_record(&staging, record)
            .and_then(|()| fs::rename(&staging, &folder).map_err(io_at(&folder)));
        if let Err(error) = filled {
            // The staging folder is this call's own scratch, never a stored run.
            let _ = fs::remove_dir_all(&staging);
            return Err(error);
        }
        sync_folder(&self.root)
    }

    fn replace(&self, record: &CommandRunRecord) -> Result<(), CommandRunStoreError> {
        let folder = self.run_folder(record.run_id);
        if !self.is_stored(&folder)? {
            return Err(CommandRunStoreError::NotStored {
                run_id: record.run_id,
            });
        }
        self.write_record(&folder, record)
    }

    fn get(&self, run_id: Uuid) -> Result<Option<CommandRunRecord>, CommandRunStoreError> {
        let folder = self.run_folder(run_id);
        if !self.is_stored(&folder)? {
            return Ok(None);
        }
        match read_record(&folder, run_id) {
            Ok(record) => Ok(Some(record)),
            Err(reason) => Err(CommandRunStoreError::Unreadable {
                run_id,
                place: folder,
                reason,
            }),
        }
    }

    fn list(&self) -> Result<CommandRunListing, CommandRunStoreError> {
        let mut listing = CommandRunListing::default();
        for entry in fs::read_dir(&self.root).map_err(io_at(&self.root))? {
            // An entry the system cannot read is named and passed over, like a broken record:
            // one bad entry must not stop the list for every other run.
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    listing.unreadable.push(UnreadableRun {
                        place: self.root.clone(),
                        reason: RecordReadError::Io(error),
                        folder: None,
                    });
                    continue;
                }
            };
            let place = entry.path();
            let is_folder = match entry.file_type() {
                Ok(kind) => kind.is_dir(),
                Err(error) => {
                    listing.unreadable.push(UnreadableRun {
                        place,
                        reason: RecordReadError::Io(error),
                        folder: None,
                    });
                    continue;
                }
            };
            // Only folders are runs: a stray file under the root holds no record, a staging
            // folder holds a run not yet stored, and a set-aside folder is out of the set.
            if !is_folder || is_not_listed(&entry.file_name()) {
                continue;
            }
            let read = run_id_of_folder(&entry.file_name())
                .ok_or(RecordReadError::FolderNameNotRunId)
                .and_then(|run_id| read_record(&place, run_id));
            match read {
                Ok(record) => listing.records.push(record),
                Err(reason) => {
                    let folder = folder_of_unreadable(&place);
                    listing.unreadable.push(UnreadableRun {
                        place,
                        reason,
                        folder,
                    });
                }
            }
        }
        sort_records(&mut listing.records);
        listing.unreadable.sort_by(|a, b| a.place.cmp(&b.place));
        Ok(listing)
    }

    fn output_path(&self, run_id: Uuid) -> Option<PathBuf> {
        Some(self.run_folder(run_id).join(OUTPUT_FILE))
    }

    /// The note is written beside the folder's new place before the rename, so a crash leaves
    /// the folder listed (a second call writes the note again) or set aside with its note.
    fn set_aside(
        &self,
        place: &Path,
        by: &str,
        at_ms: u64,
    ) -> Result<SetAside, CommandRunStoreError> {
        let nothing = || CommandRunStoreError::NothingToSetAside {
            place: place.to_path_buf(),
        };
        let name = match (place.parent(), place.file_name()) {
            (Some(parent), Some(name)) if parent == self.root && !is_not_listed(name) => name,
            _ => return Err(nothing()),
        };
        let mut aside_name = OsString::from(SET_ASIDE_PREFIX);
        aside_name.push(name);
        let moved_to = self.root.join(&aside_name);
        aside_name.push(SET_ASIDE_NOTE_SUFFIX);
        let note = self.root.join(aside_name);
        if !self.is_stored(place)? {
            if self.is_stored(&moved_to)? {
                return read_set_aside_note(place, moved_to, &note);
            }
            return Err(nothing());
        }
        if let Some(run_id) = run_id_of_folder(name)
            && read_record(place, run_id).is_ok()
        {
            return Err(CommandRunStoreError::SetAsideReadable {
                run_id,
                place: place.to_path_buf(),
            });
        }
        if self.is_stored(&moved_to)? {
            return Err(CommandRunStoreError::Io {
                place: moved_to,
                source: io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "a folder set aside earlier has this name",
                ),
            });
        }
        let text = serde_json::json!({
            "place": place.to_string_lossy(),
            "by": by,
            "at_ms": at_ms,
        });
        let bytes = serde_json::to_vec_pretty(&text)
            .map_err(|error| io_at(&note)(io::Error::from(error)))?;
        let mut file = File::create(&note).map_err(io_at(&note))?;
        file.write_all(&bytes).map_err(io_at(&note))?;
        file.sync_all().map_err(io_at(&note))?;
        drop(file);
        fs::rename(place, &moved_to).map_err(io_at(place))?;
        sync_folder(&self.root)?;
        Ok(SetAside {
            place: place.to_path_buf(),
            moved_to,
            by: by.to_owned(),
            at_ms,
        })
    }
}

/// Whether a folder under the root is left out of a list: a staging folder or a set-aside one.
fn is_not_listed(name: &OsStr) -> bool {
    name.to_str()
        .is_some_and(|name| name.starts_with(STAGING_PREFIX) || name.starts_with(SET_ASIDE_PREFIX))
}

/// The folder an unreadable record names, read leniently from its bytes: the file is a JSON
/// object whose `folder` is an absolute path, kept as an ask keeps its folder. Nothing else in
/// it is trusted.
fn folder_of_unreadable(place: &Path) -> Option<PathBuf> {
    let bytes = fs::read(place.join(RECORD_FILE)).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let folder = Path::new(value.get("folder")?.as_str()?);
    folder.is_absolute().then(|| folder.components().collect())
}

/// The note of a folder set aside earlier: who set it aside and when.
fn read_set_aside_note(
    place: &Path,
    moved_to: PathBuf,
    note: &Path,
) -> Result<SetAside, CommandRunStoreError> {
    let broken = || CommandRunStoreError::Io {
        place: note.to_path_buf(),
        source: io::Error::new(
            io::ErrorKind::InvalidData,
            "the set-aside note cannot be read",
        ),
    };
    let bytes = fs::read(note).map_err(io_at(note))?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| broken())?;
    let by = value.get("by").and_then(Value::as_str).ok_or_else(broken)?;
    let at_ms = value
        .get("at_ms")
        .and_then(Value::as_u64)
        .ok_or_else(broken)?;
    Ok(SetAside {
        place: place.to_path_buf(),
        moved_to,
        by: by.to_owned(),
        at_ms,
    })
}

/// The run id a folder is named for. Only the hyphenated lowercase form the store writes counts.
fn run_id_of_folder(name: &OsStr) -> Option<Uuid> {
    let name = name.to_str()?;
    let run_id = Uuid::parse_str(name).ok()?;
    (run_id.hyphenated().to_string() == name).then_some(run_id)
}

fn read_record(folder: &Path, run_id: Uuid) -> Result<CommandRunRecord, RecordReadError> {
    let bytes = match fs::read(folder.join(RECORD_FILE)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(RecordReadError::Missing);
        }
        Err(error) => return Err(RecordReadError::Io(error)),
    };
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|error| RecordReadError::NotJson {
            line: error.line(),
            column: error.column(),
        })?;
    let record = CommandRunRecord::from_json(&value)?;
    if record.run_id != run_id {
        return Err(RecordReadError::RunIdMismatch {
            found: record.run_id,
        });
    }
    Ok(record)
}

/// Syncs a folder so a new or renamed entry in it survives a crash.
fn sync_folder(folder: &Path) -> Result<(), CommandRunStoreError> {
    File::open(folder)
        .and_then(|handle| handle.sync_all())
        .map_err(io_at(folder))
}

fn io_at(place: &Path) -> impl Fn(io::Error) -> CommandRunStoreError + '_ {
    move |source| CommandRunStoreError::Io {
        place: place.to_path_buf(),
        source,
    }
}
