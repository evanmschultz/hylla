//! Hylla's own recovery store (DL-689 item 2): the words a person has typed
//! and not yet sent, kept on this device so a quit, a kill or an update never
//! takes them (DL-738 item 2).
//!
//! A web view's own storage puts a write on disk in its own time, and an app
//! ended at once was measured losing every key of a burst written just before.
//! So a write here is answered only once it is on disk: written to a temp file
//! in the same folder, synced, renamed over the record, and the folder synced.
//! That survives the process being killed after the answer. Surviving a power
//! cut is not claimed.
//!
//! One record holds one box whole (its text, recipients, links and place,
//! as the page's own JSON), so no part of a box is ever on disk at another
//! generation than the rest. The store reads none of it: what a box holds is
//! the page's to declare.
//!
//! Order: every page asks [`Store::load`] once, and is given an epoch higher
//! than any before it. A write carries its page's epoch and a sequence number,
//! and is refused when the record on disk is newer, so a write still on its
//! way from a page that reloaded can never put older words over newer ones.
//!
//! The store resolves no folder itself: each host passes the one it keeps
//! its data in, and a phone passes a `protect` step that sets its file
//! protection before any words are written.

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

/// The record layout this build writes and reads. A record of another layout
/// is reported, never read as this one and never overwritten.
pub const FORMAT: u32 = 1;

/// Where the highest epoch handed out is kept.
const EPOCH_FILE: &str = "epoch";
/// What a record's file name ends with.
const RECORD_SUFFIX: &str = ".json";
/// What a write's file is called until it is renamed over its record.
const TEMP_SUFFIX: &str = ".tmp";

/// A step run on every new file before any words are written to it: a phone
/// sets its file protection here and reads it back.
pub type Protect = fn(&Path) -> io::Result<()>;

/// No protection step: the host's folder already is where the words belong.
pub fn unprotected(_: &Path) -> io::Result<()> {
    Ok(())
}

/// Which write of which page a record holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Generation {
    pub epoch: u64,
    pub seq: u64,
}

/// One box, whole.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// The box's name, as the page knows it.
    pub key: String,
    pub generation: Generation,
    /// A hash of what this box held in the page's older storage when it was
    /// moved here, so a later launch can tell a copy it already moved from one
    /// written since.
    #[serde(default)]
    pub moved_from: Option<String>,
    /// What the box holds, as the page's own JSON.
    pub body: serde_json::Value,
}

/// A record as it sits on disk.
#[derive(Serialize, Deserialize)]
struct OnDisk {
    format: u32,
    #[serde(flatten)]
    record: Record,
}

/// A file in the folder that is not a record this build can read. Its words
/// may still be in it, so it is reported and left where it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Unreadable {
    /// The file's name in the folder.
    pub file: String,
    /// The box it names, when that much could be read.
    pub key: Option<String>,
    pub why: String,
}

/// What a page is given when it starts.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Loaded {
    /// The page's own epoch: every write it makes carries it.
    pub epoch: u64,
    pub records: Vec<Record>,
    pub unreadable: Vec<Unreadable>,
}

/// Why a write was not made.
#[derive(Debug, thiserror::Error)]
pub enum WriteError {
    /// The record on disk is newer than this write, which is left unmade so
    /// the newer words stay. Names the box by its hash, never by its words.
    #[error(
        "a newer write of box {key_hash} is already kept ({kept:?}); this one ({refused:?}) was not made"
    )]
    Stale {
        key_hash: String,
        kept: Generation,
        refused: Generation,
    },
    /// The record on disk cannot be read, so it is not overwritten.
    #[error("box {key_hash} has a record that cannot be read, so it is not overwritten: {why}")]
    Unreadable { key_hash: String, why: String },
    #[error(transparent)]
    Io(#[from] StoreError),
}

/// What a delete did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deleted {
    /// The record held the generation asked for, and is gone.
    Removed,
    /// There was no record.
    Absent,
    /// The record holds other words than the ones sent, and is kept.
    Newer(Generation),
}

/// What [`Store::remove_unreadable`] did, as every host sends it to the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Purged {
    /// Record files that could not be read, and unfinished writes, now gone
    /// from disk.
    pub removed: usize,
    /// Files still in the folder that are not a readable record, each with
    /// why it was left. Empty means no unsent words are left but the
    /// readable records the page deletes itself.
    pub left: Vec<Unreadable>,
}

/// A file operation that failed, naming the file.
#[derive(Debug, thiserror::Error)]
#[error("{op} {path}: {source}")]
pub struct StoreError {
    pub op: &'static str,
    pub path: PathBuf,
    #[source]
    pub source: io::Error,
}

fn failed<'a>(op: &'static str, path: &'a Path) -> impl FnOnce(io::Error) -> StoreError + 'a {
    move |source| StoreError {
        op,
        path: path.to_owned(),
        source,
    }
}

/// The file name a box's record has: the hex SHA-256 of its key, so no key can
/// name a path, and two keys differing only in case never share a file on a
/// file system that ignores case.
pub fn key_hash(key: &str) -> String {
    let digest = Sha256::digest(key.as_bytes());
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        hex.push(char::from_digit(u32::from(byte >> 4), 16).unwrap_or('0'));
        hex.push(char::from_digit(u32::from(byte & 0xf), 16).unwrap_or('0'));
    }
    hex
}

/// The recovery store in one folder.
pub struct Store {
    dir: PathBuf,
    protect: Protect,
    /// Held across each read-then-write, so two writes of one box can never
    /// both pass the generation check.
    lock: Mutex<()>,
}

impl Store {
    /// The store in `dir`, made if it is not there.
    ///
    /// # Errors
    /// The folder cannot be made.
    pub fn open(dir: impl Into<PathBuf>, protect: Protect) -> Result<Self, StoreError> {
        let dir = dir.into();
        fs::create_dir_all(&dir).map_err(failed("make the recovery folder", &dir))?;
        Ok(Self {
            dir,
            protect,
            lock: Mutex::new(()),
        })
    }

    fn locked(&self) -> MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn record_path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{}{RECORD_SUFFIX}", key_hash(key)))
    }

    /// Every record, and a new epoch for the page asking, saved before it is
    /// given. A file that cannot be read is listed, never dropped; the rest
    /// still load.
    ///
    /// # Errors
    /// The folder cannot be listed, or the new epoch cannot be saved.
    pub fn load(&self) -> Result<Loaded, StoreError> {
        let _held = self.locked();
        let mut records = Vec::new();
        let mut unreadable = Vec::new();
        let entries = fs::read_dir(&self.dir).map_err(failed("list", &self.dir))?;
        for entry in entries {
            let entry = entry.map_err(failed("list", &self.dir))?;
            let file = entry.file_name().to_string_lossy().into_owned();
            if file == EPOCH_FILE {
                continue;
            }
            let path = entry.path();
            if file.ends_with(TEMP_SUFFIX) {
                // A write that never reached its rename was never answered,
                // so no page counts on it.
                fs::remove_file(&path).map_err(failed("remove an unfinished write", &path))?;
                continue;
            }
            match read_record(&path, &file) {
                Ok(record) => records.push(record),
                Err(bad) => unreadable.push(bad),
            }
        }
        records.sort_by(|a, b| a.key.cmp(&b.key));
        unreadable.sort_by(|a, b| a.file.cmp(&b.file));
        let highest = records
            .iter()
            .map(|r| r.generation.epoch)
            .chain([self.saved_epoch()?])
            .max()
            .unwrap_or(0);
        let epoch = highest.saturating_add(1);
        self.put(&self.dir.join(EPOCH_FILE), epoch.to_string().as_bytes())?;
        Ok(Loaded {
            epoch,
            records,
            unreadable,
        })
    }

    fn saved_epoch(&self) -> Result<u64, StoreError> {
        let path = self.dir.join(EPOCH_FILE);
        match fs::read_to_string(&path) {
            Ok(text) => text.trim().parse().map_err(|e| StoreError {
                op: "read the epoch",
                path,
                source: io::Error::new(io::ErrorKind::InvalidData, e),
            }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(0),
            Err(e) => Err(failed("read the epoch", &path)(e)),
        }
    }

    /// Keeps `record` on disk, then answers. Refused when the record kept for
    /// its box is newer, or cannot be read.
    ///
    /// # Errors
    /// [`WriteError::Stale`], [`WriteError::Unreadable`], or the write failed.
    pub fn write(&self, record: &Record) -> Result<(), WriteError> {
        let _held = self.locked();
        let path = self.record_path(&record.key);
        if let Some(kept) = self.kept(&path, &record.key)?
            && kept.generation > record.generation
        {
            return Err(WriteError::Stale {
                key_hash: key_hash(&record.key),
                kept: kept.generation,
                refused: record.generation,
            });
        }
        let bytes = serde_json::to_vec(&OnDisk {
            format: FORMAT,
            record: record.clone(),
        })
        .map_err(|e| StoreError {
            op: "encode",
            path: path.clone(),
            source: io::Error::new(io::ErrorKind::InvalidData, e),
        })?;
        self.put(&path, &bytes)?;
        Ok(())
    }

    /// Removes the record of `key` if it still holds `sent`, the generation
    /// whose words were sent. Words typed since are kept.
    ///
    /// # Errors
    /// The record cannot be read, or the delete failed.
    pub fn delete_if(&self, key: &str, sent: Generation) -> Result<Deleted, WriteError> {
        let _held = self.locked();
        let path = self.record_path(key);
        let Some(kept) = self.kept(&path, key)? else {
            return Ok(Deleted::Absent);
        };
        if kept.generation != sent {
            return Ok(Deleted::Newer(kept.generation));
        }
        fs::remove_file(&path).map_err(failed("remove", &path))?;
        self.sync_dir()?;
        Ok(Deleted::Removed)
    }

    /// Removes every record file of this store that cannot be read, and every
    /// unfinished write, so a sign-out leaves none of their words on the
    /// device. A readable record has a generation, so the page deletes it with
    /// [`Store::delete_if`]; one that cannot be read gives none, and only this
    /// reaches it.
    ///
    /// Each file is judged again here, under the lock every write takes, so a
    /// record that became readable since [`Store::load`] stays. Only a plain
    /// file named as this store names its records is ever removed: anything
    /// else in the folder is left and listed, and nothing outside the folder
    /// is reached. A record whose bytes could not be read at all is left too,
    /// since nothing says it is damaged. Running it again removes nothing more.
    ///
    /// # Errors
    /// The folder cannot be listed, or synced after a removal.
    pub fn remove_unreadable(&self) -> Result<Purged, StoreError> {
        let _held = self.locked();
        let mut removed = 0;
        let mut left = Vec::new();
        let entries = fs::read_dir(&self.dir).map_err(failed("list", &self.dir))?;
        for entry in entries {
            let entry = entry.map_err(failed("list", &self.dir))?;
            let file = entry.file_name().to_string_lossy().into_owned();
            let temp = file.strip_suffix(TEMP_SUFFIX);
            // The store's own counter, whole or half written, holds a number
            // and no words: it is neither removed nor listed.
            if temp.unwrap_or(file.as_str()) == EPOCH_FILE {
                continue;
            }
            if !is_record_name(temp.unwrap_or(file.as_str())) {
                left.push(unreadable(
                    &file,
                    None,
                    "not a file this store writes, so it is left".to_owned(),
                ));
                continue;
            }
            // Not followed: a link or a folder under a record's name is not
            // one of this store's files.
            match entry.file_type() {
                Ok(kind) if kind.is_file() => {}
                Ok(_) => {
                    left.push(unreadable(
                        &file,
                        None,
                        "not a plain file, so it is left".to_owned(),
                    ));
                    continue;
                }
                Err(e) => {
                    left.push(unreadable(&file, None, format!("look at: {e}")));
                    continue;
                }
            }
            let path = entry.path();
            // A temp file is a write that never reached its rename: it was
            // never answered, so no page counts on its words.
            let mut key = None;
            if temp.is_none() {
                let bytes = match fs::read(&path) {
                    Ok(bytes) => bytes,
                    Err(e) => {
                        left.push(unreadable(&file, None, format!("read: {e}")));
                        continue;
                    }
                };
                match parse_record(&bytes, &file) {
                    Ok(_) => continue,
                    Err(bad) => key = bad.key,
                }
            }
            match fs::remove_file(&path) {
                Ok(()) => removed += 1,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => left.push(unreadable(&file, key, format!("remove: {e}"))),
            }
        }
        if removed > 0 {
            self.sync_dir()?;
        }
        left.sort_by(|a, b| a.file.cmp(&b.file));
        Ok(Purged { removed, left })
    }

    /// The record kept at `path` for `key`, if any.
    fn kept(&self, path: &Path, key: &str) -> Result<Option<Record>, WriteError> {
        if !path.try_exists().map_err(failed("look for", path))? {
            return Ok(None);
        }
        let file = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        read_record(path, &file)
            .map(Some)
            .map_err(|bad| WriteError::Unreadable {
                key_hash: key_hash(key),
                why: bad.why,
            })
    }

    /// Writes `bytes` to `path` so that either the old file or all of the new
    /// one is there, whatever happens, and both are on disk when it returns.
    fn put(&self, path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
        let mut temp = path.as_os_str().to_owned();
        temp.push(TEMP_SUFFIX);
        let temp = PathBuf::from(temp);
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&temp)
            .map_err(failed("make", &temp))?;
        (self.protect)(&temp).map_err(failed("protect", &temp))?;
        file.write_all(bytes).map_err(failed("write", &temp))?;
        file.sync_all().map_err(failed("sync", &temp))?;
        drop(file);
        fs::rename(&temp, path).map_err(failed("rename into place", path))?;
        self.sync_dir()
    }

    fn sync_dir(&self) -> Result<(), StoreError> {
        fs::File::open(&self.dir)
            .and_then(|dir| dir.sync_all())
            .map_err(failed("sync the folder", &self.dir))
    }
}

/// A write's answer as every host sends it to the page: a refusal is an
/// answer the page acts on, not a failure. Only a failed file operation is an
/// error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WriteAnswer {
    Written,
    Stale { kept: Generation },
    Unreadable { why: String },
}

/// A delete's answer as every host sends it to the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DeleteAnswer {
    Removed,
    Absent,
    Newer { kept: Generation },
    Unreadable { why: String },
}

/// [`Store::write`], answered as the page reads it.
///
/// # Errors
/// A file operation failed.
pub fn answer_write(store: &Store, record: &Record) -> Result<WriteAnswer, StoreError> {
    match store.write(record) {
        Ok(()) => Ok(WriteAnswer::Written),
        Err(WriteError::Stale { kept, .. }) => Ok(WriteAnswer::Stale { kept }),
        Err(WriteError::Unreadable { why, .. }) => Ok(WriteAnswer::Unreadable { why }),
        Err(WriteError::Io(e)) => Err(e),
    }
}

/// [`Store::delete_if`], answered as the page reads it.
///
/// # Errors
/// A file operation failed.
pub fn answer_delete(
    store: &Store,
    key: &str,
    sent: Generation,
) -> Result<DeleteAnswer, StoreError> {
    match store.delete_if(key, sent) {
        Ok(Deleted::Removed) => Ok(DeleteAnswer::Removed),
        Ok(Deleted::Absent) => Ok(DeleteAnswer::Absent),
        Ok(Deleted::Newer(kept)) => Ok(DeleteAnswer::Newer { kept }),
        Err(WriteError::Unreadable { why, .. }) => Ok(DeleteAnswer::Unreadable { why }),
        Err(WriteError::Stale { kept, .. }) => Ok(DeleteAnswer::Newer { kept }),
        Err(WriteError::Io(e)) => Err(e),
    }
}

fn read_record(path: &Path, file: &str) -> Result<Record, Unreadable> {
    if file.strip_suffix(RECORD_SUFFIX).is_none() {
        return Err(unreadable(
            file,
            None,
            "not a record of this store".to_owned(),
        ));
    }
    let bytes = fs::read(path).map_err(|e| unreadable(file, None, format!("read: {e}")))?;
    parse_record(&bytes, file)
}

fn unreadable(file: &str, key: Option<String>, why: String) -> Unreadable {
    Unreadable {
        file: file.to_owned(),
        key,
        why,
    }
}

/// Whether `file` is a name this store gives a record: the hex SHA-256 of a
/// key, then the record suffix. Only such a file is ever the store's to remove.
fn is_record_name(file: &str) -> bool {
    file.strip_suffix(RECORD_SUFFIX).is_some_and(|hash| {
        hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// The record in `bytes`, read from the file `file`.
fn parse_record(bytes: &[u8], file: &str) -> Result<Record, Unreadable> {
    let bad = |key: Option<String>, why: String| unreadable(file, key, why);
    let Some(hash) = file.strip_suffix(RECORD_SUFFIX) else {
        return Err(bad(None, "not a record of this store".to_owned()));
    };
    let value: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|e| bad(None, format!("not JSON: {e}")))?;
    let key = value.get("key").and_then(|k| k.as_str()).map(str::to_owned);
    match value.get("format").and_then(serde_json::Value::as_u64) {
        Some(f) if f == u64::from(FORMAT) => {}
        other => {
            return Err(bad(
                key,
                format!("format {other:?}, and this build reads format {FORMAT}"),
            ));
        }
    }
    let on_disk: OnDisk =
        serde_json::from_value(value).map_err(|e| bad(key.clone(), format!("damaged: {e}")))?;
    if key_hash(&on_disk.record.key) != hash {
        return Err(bad(
            key,
            "its name does not match the box it holds".to_owned(),
        ));
    }
    Ok(on_disk.record)
}

#[cfg(test)]
mod tests;
