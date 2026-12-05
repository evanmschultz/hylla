//! The record of each language server the core daemon starts, and the end of the servers a gone
//! daemon left running.
//!
//! The servers are the daemon's children on pipes. A daemon that exits by a signal drops
//! nothing, so its servers can outlive it. The daemon starts each server with one environment
//! variable, [`LANGUAGE_SERVER_MARK_VAR`], whose value names the daemon and a random nonce made
//! for that server alone ([`mark_value`]). Each server's record names its pid, that nonce, the
//! daemon that started it and the boot it was started in.
//!
//! A record is data, and any process of this user can write one. So its words never decide on
//! their own whom a signal reaches. Before each signal the pass reads the process's instance, then
//! the environment the kernel keeps for that process, then the instance again. It signals only
//! when the environment holds the exact mark the record names, and only to the instance it just
//! read. No process can add a variable to another process that already runs, so a record can only
//! name a process that a Hylla daemon started with that mark. One that names any other process is
//! stale: it is removed, and nothing is signalled.
//!
//! On top of that, the pass ends no process that is this daemon, pid 0 or 1, or the record's own
//! owner, matches a record only within the boot it was written in (a boot time within a minute of
//! this boot's counts as this boot), and ends a server only once the daemon that started it is
//! gone. It reads the records folder only while that folder is a plain folder of this user that no
//! one else may open, and each record only while the opened file is a plain file of this user.
//!
//! A server's children inherit the mark. This pass ends only the recorded pid; a later end of a
//! server's whole tree can find its children by the mark.
//!
//! The process table and the clock are behind [`Processes`] and [`Clock`], so the logic runs
//! against small fakes in its tests and against the system in the daemon.

use std::fs;
use std::io;
use std::io::{Read as _, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub use hylla_config::LANGUAGE_SERVER_MARK_VAR;
use serde::{Deserialize, Serialize};

/// One process instance as the kernel names it: the eight words of its audit token. Word 5 is
/// the pid and word 7 the instance's version; a new process on the same pid, or an exec, is
/// another instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Instance(pub [u32; 8]);

impl Instance {
    /// The pid it names.
    #[must_use]
    pub fn pid(&self) -> u32 {
        self.0[5]
    }

    /// Its version on that pid.
    #[must_use]
    pub fn version(&self) -> u32 {
        self.0[7]
    }
}

/// The daemon that started a server: its pid and its instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Owner {
    /// Its pid.
    pub pid: u32,
    /// Its instance on that pid.
    pub instance: Instance,
}

impl Owner {
    /// Whether `other` is the same daemon: the same pid at the same instance version, the two
    /// words a mark names it by.
    fn same(&self, other: &Owner) -> bool {
        self.pid == other.pid && self.instance.version() == other.instance.version()
    }

    /// Whether this daemon runs now.
    fn runs(&self, processes: &dyn Processes) -> bool {
        processes
            .instance(self.pid)
            .is_some_and(|now| now.pid() == self.pid && now.version() == self.instance.version())
    }
}

/// One started server, as its record file holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerRecord {
    /// Its pid.
    pub pid: u32,
    /// The nonce of its mark: the server was started with [`LANGUAGE_SERVER_MARK_VAR`] set to
    /// [`mark_value`] of its owner and this nonce.
    pub nonce: String,
    /// The daemon that started it.
    pub owner: Owner,
    /// The boot it was started in, as [`Processes::boot`] names it: a pid is matched only within
    /// one boot. A boot time within a minute of this boot's counts as this boot.
    pub boot: u64,
}

impl ServerRecord {
    /// The environment entry the recorded server was started with.
    fn mark_entry(&self) -> Vec<u8> {
        format!(
            "{LANGUAGE_SERVER_MARK_VAR}={}",
            mark_value(&self.owner, &self.nonce)
        )
        .into_bytes()
    }
}

/// The value of [`LANGUAGE_SERVER_MARK_VAR`] a server started by `owner` with `nonce` gets:
/// the owner's pid, its instance version and the nonce, joined by `:`. The owner is in the value,
/// so a record that names another owner than the one that started the server does not match it.
#[must_use]
pub fn mark_value(owner: &Owner, nonce: &str) -> String {
    format!("{}:{}:{nonce}", owner.pid, owner.instance.version())
}

/// The nonce in `value`, when `value` is a mark of `owner` holding a nonce this daemon makes.
fn nonce_in<'a>(owner: &Owner, value: &'a str) -> Option<&'a str> {
    let nonce = value.strip_prefix(&mark_value(owner, ""))?;
    is_nonce(nonce).then_some(nonce)
}

/// The length of a nonce: 16 random bytes, in lowercase hex.
const NONCE_CHARS: usize = 32;

/// Whether `nonce` has the shape [`fresh_nonce`] gives: it names a record file, so it holds
/// nothing a path could read as a folder.
fn is_nonce(nonce: &str) -> bool {
    nonce.len() == NONCE_CHARS
        && nonce
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A new nonce from the kernel's random source; `None` when it will not give one.
#[cfg(target_os = "macos")]
#[must_use]
pub fn fresh_nonce() -> Option<String> {
    let mut bytes = [0u8; NONCE_CHARS / 2];
    // SAFETY: the buffer is live, writable and as long as the length given, which is under the
    // call's limit of 256 bytes.
    let rc = unsafe { libc::getentropy(bytes.as_mut_ptr().cast(), bytes.len()) };
    (rc == 0).then(|| bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Off macOS no server is recorded, so none is marked.
#[cfg(not(target_os = "macos"))]
#[must_use]
pub fn fresh_nonce() -> Option<String> {
    None
}

/// A signal that ends a recorded server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    /// Asks it to end.
    Term,
    /// Ends it.
    Kill,
}

/// What the system says about processes, and the one way a recorded server is signalled.
pub trait Processes: Send + Sync {
    /// The instance `pid` names now; `None` when it names none this process can see.
    fn instance(&self, pid: u32) -> Option<Instance>;
    /// The environment the process `pid` names now was started with, each `NAME=value` entry as
    /// bytes; `None` when the system will not say.
    fn environment(&self, pid: u32) -> Option<Vec<Vec<u8>>>;
    /// When this boot began, in microseconds since the Unix epoch; `None` when the system will
    /// not say.
    fn boot(&self) -> Option<u64>;
    /// Sends `signal` to `instance` alone: `Ok(true)` once delivered, `Ok(false)` when no process
    /// is that instance now.
    ///
    /// # Errors
    /// Any other refusal of the system.
    fn signal(&self, instance: &Instance, signal: Signal) -> io::Result<bool>;
}

/// How time passes for the end of a recorded server.
pub trait Clock: Send + Sync {
    /// Waits `wait`.
    fn sleep(&self, wait: Duration);
}

/// The system's process table. On macOS a process is named by its audit token and signalled
/// through it, so the kernel refuses a signal to a pid that now names another instance. Where no
/// token can be read, no server is recorded and none is ever signalled.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemProcesses;

#[cfg(target_os = "macos")]
impl Processes for SystemProcesses {
    fn instance(&self, pid: u32) -> Option<Instance> {
        hylla_sessions::instance::token_of(pid).map(|token| Instance(token.words()))
    }

    fn environment(&self, pid: u32) -> Option<Vec<Vec<u8>>> {
        hylla_sessions::instance::environment(pid)
    }

    fn boot(&self) -> Option<u64> {
        hylla_sessions::instance::boot_time()
    }

    fn signal(&self, instance: &Instance, signal: Signal) -> io::Result<bool> {
        let sig = match signal {
            Signal::Term => libc::SIGTERM,
            Signal::Kill => libc::SIGKILL,
        };
        hylla_sessions::instance::signal(
            &hylla_sessions::instance::Token::from_words(instance.0),
            sig,
        )
    }
}

#[cfg(not(target_os = "macos"))]
impl Processes for SystemProcesses {
    fn instance(&self, _pid: u32) -> Option<Instance> {
        None
    }

    fn environment(&self, _pid: u32) -> Option<Vec<Vec<u8>>> {
        None
    }

    fn boot(&self) -> Option<u64> {
        None
    }

    fn signal(&self, _instance: &Instance, _signal: Signal) -> io::Result<bool> {
        Ok(false)
    }
}

/// The system's clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn sleep(&self, wait: Duration) {
        std::thread::sleep(wait);
    }
}

/// How long the end of a recorded server waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReapBounds {
    /// How long a server has to end after its TERM, before its KILL.
    pub term_grace: Duration,
    /// How often a wait looks again.
    pub poll: Duration,
    /// How long the records of a daemon that still runs wait for it to go. A handover's new
    /// daemon starts while the old one still closes its servers.
    pub owner_wait: Duration,
}

/// What one pass over the records did. Each record read is in exactly one list.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Reaped {
    /// Servers that ended after their TERM.
    pub ended: Vec<u32>,
    /// Servers that ended by KILL after the grace.
    pub killed: Vec<u32>,
    /// Records that no longer matched a running server: removed, nothing signalled.
    pub stale: Vec<u32>,
    /// Records whose daemon still ran when the wait for it ended: kept, nothing signalled.
    pub owner_alive: Vec<u32>,
    /// Records of this daemon's own servers: kept, nothing signalled.
    pub own: Vec<u32>,
    /// Records the host's drop stopped the pass before it ended their servers: kept.
    pub held_by_stop: Vec<u32>,
    /// Records that could not be read: removed, nothing signalled.
    pub unreadable: Vec<PathBuf>,
    /// Servers whose signal the system refused, with why: their records are kept.
    pub refused: Vec<(u32, String)>,
    /// Records that named a process no record may end (this daemon, pid 0 or 1, or their own
    /// owner): removed, nothing signalled.
    pub forbidden: Vec<u32>,
    /// Why the records folder was not read, when it was not: nothing was read, removed or
    /// signalled.
    pub untrusted_folder: Option<String>,
    /// Whether the host's drop stopped the pass: the records it had not ended yet are kept.
    pub stopped: bool,
}

impl Reaped {
    /// One line for the daemon's log.
    #[must_use]
    pub fn line(&self) -> String {
        let mut line = format!(
            "ended {} left by a gone daemon ({} after TERM, {} by KILL); {} stale records removed",
            self.ended.len() + self.killed.len(),
            self.ended.len(),
            self.killed.len(),
            self.stale.len()
        );
        if !self.unreadable.is_empty() {
            line.push_str(&format!(
                "; {} unreadable records removed, {:?} first",
                self.unreadable.len(),
                self.unreadable[0]
            ));
        }
        if !self.owner_alive.is_empty() {
            line.push_str(&format!(
                "; {} kept, their daemon still runs: pids {:?}",
                self.owner_alive.len(),
                self.owner_alive
            ));
        }
        if !self.forbidden.is_empty() {
            line.push_str(&format!(
                "; {} records naming a process no record may end removed: pids {:?}",
                self.forbidden.len(),
                self.forbidden
            ));
        }
        if let Some(why) = &self.untrusted_folder {
            line.push_str(&format!("; the records folder was not read: {why}"));
        }
        if self.stopped {
            line.push_str(&format!(
                "; stopped by the host's drop, {} kept",
                self.held_by_stop.len()
            ));
        }
        if let Some((pid, why)) = self.refused.first() {
            line.push_str(&format!(
                "; the system refused to signal {} servers, pid {pid} first: {why}",
                self.refused.len()
            ));
        }
        line
    }
}

/// The folder of one data root's server records. Nothing outside it is read or written.
#[derive(Debug, Clone)]
pub struct Records {
    dir: PathBuf,
}

/// A record file's name ends so. A file being written ends in `.writing` until it is renamed
/// into place, so a reader never takes half a record.
const RECORD_END: &str = ".json";
/// A record file's name ends so while it is written.
const WRITING_END: &str = ".json.writing";

/// Each record file with what it holds, or why it could not be read.
type RecordFiles = Vec<(PathBuf, Result<ServerRecord, String>)>;

/// The effective user of this process: the only owner of a records folder or file that is read.
fn own_uid() -> u32 {
    // SAFETY: geteuid takes no arguments and cannot fail.
    unsafe { libc::geteuid() }
}

impl Records {
    /// The records in `dir`. The folder is made only when the first record is written.
    #[must_use]
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// The folder.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn path_of(&self, record: &ServerRecord) -> PathBuf {
        self.dir
            .join(format!("{}-{}{RECORD_END}", record.pid, record.nonce))
    }

    /// Whether the folder exists and may be read: a plain folder (no link) of this user, which
    /// no one else may open. `Ok(false)` when there is none.
    ///
    /// # Errors
    /// Why the folder may not be read.
    fn trusted(&self) -> Result<bool, String> {
        let meta = match fs::symlink_metadata(&self.dir) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(format!("{}: {e}", self.dir.display())),
        };
        if !meta.file_type().is_dir() {
            return Err(format!("{} is not a plain folder", self.dir.display()));
        }
        if meta.uid() != own_uid() {
            return Err(format!(
                "{} belongs to user {}, not this one",
                self.dir.display(),
                meta.uid()
            ));
        }
        if meta.mode() & 0o077 != 0 {
            return Err(format!(
                "{} may be opened by others (mode {:o})",
                self.dir.display(),
                meta.mode() & 0o777
            ));
        }
        Ok(true)
    }

    /// Writes `record` whole: to a file of its own first, then renamed into place. The folder is
    /// made for this user alone, and each file is this user's alone.
    ///
    /// # Errors
    /// When the record's nonce is not one [`fresh_nonce`] gives, the folder or the file cannot be
    /// made, written or renamed, or the folder is not one [`Self::trusted`] would read.
    pub fn write(&self, record: &ServerRecord) -> io::Result<()> {
        if !is_nonce(&record.nonce) {
            return Err(io::Error::other(
                "the record's nonce is not one this daemon makes",
            ));
        }
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.dir)?;
        self.trusted().map_err(io::Error::other)?;
        let path = self.path_of(record);
        let mut writing = path.clone().into_os_string();
        writing.push(".writing");
        let writing = PathBuf::from(writing);
        let bytes = serde_json::to_vec(record).map_err(io::Error::other)?;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&writing)?;
        file.write_all(&bytes)?;
        drop(file);
        fs::rename(&writing, &path)
    }

    /// Every record file with what it holds, or why it could not be read. A missing folder holds
    /// none.
    ///
    /// # Errors
    /// Why the folder may not be read; then nothing in it is.
    fn read_all(&self) -> Result<RecordFiles, String> {
        if !self.trusted()? {
            return Ok(Vec::new());
        }
        let entries = fs::read_dir(&self.dir).map_err(|e| e.to_string())?;
        let mut read: RecordFiles = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.ends_with(RECORD_END))
            })
            .map(|path| {
                let record = read_one(&path);
                (path, record)
            })
            .collect();
        read.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(read)
    }

    /// The pid a file being written names, by its name.
    fn writing_of(path: &Path) -> Option<u32> {
        let name = path.file_name()?.to_str()?.strip_suffix(WRITING_END)?;
        let (pid, _nonce) = name.split_once('-')?;
        pid.parse().ok()
    }

    /// Every file being written, with the pid its name gives, if it gives one.
    fn writing_files(&self) -> Vec<(PathBuf, Option<u32>)> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.ends_with(WRITING_END))
            })
            .map(|path| {
                let named = Self::writing_of(&path);
                (path, named)
            })
            .collect()
    }

    /// Removes the record at `path`; one already gone is fine.
    fn remove(path: &Path) {
        // A record left behind is read again at the next start and found stale then.
        let _ = fs::remove_file(path);
    }
}

/// The most bytes a record file is read for; a whole record is far shorter.
const RECORD_MAX_BYTES: u64 = 4096;

/// The record at `path`, when the file opened there is a plain file of this user that reads whole
/// and names a nonce this daemon makes. A link is not followed, and the file is checked as opened,
/// so a swap of the path after the check is never read.
fn read_one(path: &Path) -> Result<ServerRecord, String> {
    // Not blocking, so a pipe put in a record's place does not hold the open.
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.file_type().is_file() || meta.uid() != own_uid() {
        return Err("not a plain file of this user".to_owned());
    }
    let mut bytes = Vec::new();
    file.take(RECORD_MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > RECORD_MAX_BYTES {
        return Err(format!("longer than {RECORD_MAX_BYTES} bytes"));
    }
    let record = serde_json::from_slice::<ServerRecord>(&bytes).map_err(|e| e.to_string())?;
    if !is_nonce(&record.nonce) {
        return Err("its nonce is not one this daemon makes".to_owned());
    }
    Ok(record)
}

/// Records each server of `servers`, started by `owner`: its pid with the nonce its mark holds,
/// and this boot. A server whose mark is not one of `owner` holding a nonce this daemon makes is
/// not recorded; `say` gets one line for it.
pub fn record_started(
    records: &Records,
    processes: &dyn Processes,
    owner: Owner,
    servers: &[(u32, String)],
    say: &dyn Fn(&str),
) {
    let Some(boot) = processes.boot() else {
        let pids: Vec<u32> = servers.iter().map(|(pid, _)| *pid).collect();
        say(&format!(
            "language servers {pids:?} are not recorded: the system did not say when it booted"
        ));
        return;
    };
    for (pid, value) in servers {
        let Some(nonce) = nonce_in(&owner, value) else {
            say(&format!(
                "language server pid {pid} is not recorded: its mark is not one this daemon made"
            ));
            continue;
        };
        let record = ServerRecord {
            pid: *pid,
            nonce: nonce.to_owned(),
            owner,
            boot,
        };
        if let Err(e) = records.write(&record) {
            say(&format!("language server pid {pid} is not recorded: {e}"));
        }
    }
}

/// Removes every record whose pid no longer runs a process with its mark in this boot (a boot time
/// within a minute of this boot's counts as this boot), and every file a writer left half written
/// whose pid is gone. Nothing is signalled. Returns the pids whose records went.
pub fn prune(records: &Records, processes: &dyn Processes) -> Vec<u32> {
    let Ok(read) = records.read_all() else {
        return Vec::new();
    };
    let boot = processes.boot();
    let mut gone = Vec::new();
    for (path, read) in read {
        match read {
            Ok(record) if same_boot(record.boot, boot) && marked(&record, processes).is_some() => {}
            Ok(record) => {
                Records::remove(&path);
                gone.push(record.pid);
            }
            Err(_) => Records::remove(&path),
        }
    }
    // A file still being written names a server that runs; one whose pid is gone was left by a
    // writer that died before its rename.
    for (path, named) in records.writing_files() {
        let live = named.is_some_and(|pid| processes.instance(pid).is_some());
        if !live {
            Records::remove(&path);
        }
    }
    gone
}

/// How far a record's boot time may be from this boot's and still be this boot, in microseconds:
/// macOS may move its boot time a little after a clock step or a wake. A reboot is far more than
/// a minute apart.
const BOOT_TOLERANCE_MICROS: u64 = 60_000_000;

/// Whether a record written in the boot that began at `written` is of this boot, which began at
/// `now`: the two differ by at most [`BOOT_TOLERANCE_MICROS`]. Never when the system will not say
/// when this boot began.
fn same_boot(written: u64, now: Option<u64>) -> bool {
    now.is_some_and(|now| written.abs_diff(now) <= BOOT_TOLERANCE_MICROS)
}

/// The instance the process `record` names runs as now, when that process carries the exact mark
/// the record names. The environment is read between two reads of the instance, so both name one
/// process; `None` when they do not, or the mark is not there.
fn marked(record: &ServerRecord, processes: &dyn Processes) -> Option<Instance> {
    let before = processes.instance(record.pid)?;
    let entry = record.mark_entry();
    let carries = processes.environment(record.pid)?.contains(&entry);
    let after = processes.instance(record.pid)?;
    (carries && before == after && before.pid() == record.pid).then_some(before)
}

/// Whether `record` names a process no record may end, whatever else it says: this daemon, pid
/// 0 or 1, or the daemon the record itself names as its owner.
fn forbidden(record: &ServerRecord, me: Owner) -> bool {
    record.pid <= 1 || record.pid == me.pid || record.pid == record.owner.pid
}

/// How the end of one recorded server went.
enum End {
    /// It ended after its TERM, or was gone by the signal.
    Ended,
    /// It ended by KILL.
    Killed,
    /// No process at the pid carried the record's mark: nothing was signalled.
    Stale,
    /// The system refused a signal.
    Refused(String),
    /// The host's drop stopped the end: nothing more was sent.
    Stopped,
}

/// Ends the server `record` names: TERM, a wait of at most `bounds.term_grace`, then KILL. Each
/// signal goes only to the instance read just before it, and only when that process carries the
/// record's mark ([`marked`]). The wait ends early once the pid no longer runs the instance the
/// TERM went to. The KILL then goes to whatever instance carries the mark now: the server after an
/// exec of its own still does. Once `stop` is set, no signal goes.
fn end_one(
    record: &ServerRecord,
    processes: &dyn Processes,
    clock: &dyn Clock,
    bounds: ReapBounds,
    stop: &AtomicBool,
) -> End {
    let Some(first) = marked(record, processes) else {
        return End::Stale;
    };
    if stop.load(Ordering::Acquire) {
        return End::Stopped;
    }
    match processes.signal(&first, Signal::Term) {
        Ok(true) => {}
        Ok(false) => return End::Ended,
        Err(e) => return End::Refused(e.to_string()),
    }
    let mut waited = Duration::ZERO;
    while waited < bounds.term_grace {
        clock.sleep(bounds.poll);
        waited = waited.saturating_add(bounds.poll);
        if processes.instance(record.pid) != Some(first) {
            break;
        }
        if stop.load(Ordering::Acquire) {
            return End::Stopped;
        }
    }
    let Some(now) = marked(record, processes) else {
        return End::Ended;
    };
    if stop.load(Ordering::Acquire) {
        return End::Stopped;
    }
    match processes.signal(&now, Signal::Kill) {
        Ok(true) => End::Killed,
        Ok(false) => End::Ended,
        Err(e) => End::Refused(e.to_string()),
    }
}

/// Why a record is kept for now.
enum Hold {
    /// It is this daemon's own.
    Own,
    /// Its daemon still runs.
    OwnerRuns,
    /// The host's drop stopped the pass.
    Stop,
}

/// Ends the servers recorded in `records` whose daemon is gone, and removes their records. A
/// record whose daemon still runs, and is not `me`, waits for it at most `bounds.owner_wait`;
/// then it is kept and nothing is signalled. A record of `me` is this daemon's own and is never
/// ended here. A record of another boot (one whose boot time is more than a minute from this
/// boot's) is stale, and one naming a process no record may end is removed; neither is signalled.
/// A record whose pid runs no process with its mark is stale.
/// Only `records` is read, and only while it is a folder of this user's alone: another data
/// root's records are never seen. Once `stop` is set, no signal starts and the records not yet
/// ended are kept.
pub fn reap_orphans(
    records: &Records,
    processes: &dyn Processes,
    clock: &dyn Clock,
    me: Owner,
    bounds: ReapBounds,
    stop: &AtomicBool,
) -> Reaped {
    let mut reaped = Reaped::default();
    let read = match records.read_all() {
        Ok(read) => read,
        Err(why) => {
            reaped.untrusted_folder = Some(why);
            return reaped;
        }
    };
    let boot = processes.boot();
    let mut pending = Vec::new();
    for (path, read) in read {
        match read {
            Ok(record) if forbidden(&record, me) => {
                Records::remove(&path);
                reaped.forbidden.push(record.pid);
            }
            Ok(record) if !same_boot(record.boot, boot) => {
                Records::remove(&path);
                reaped.stale.push(record.pid);
            }
            Ok(record) => pending.push((path, record)),
            Err(_) => {
                Records::remove(&path);
                reaped.unreadable.push(path);
            }
        }
    }
    let mut waited = Duration::ZERO;
    loop {
        let mut held = Vec::new();
        for (path, record) in pending {
            let hold = if record.owner.same(&me) {
                Some(Hold::Own)
            } else if stop.load(Ordering::Acquire) {
                Some(Hold::Stop)
            } else if record.owner.runs(processes) {
                Some(Hold::OwnerRuns)
            } else {
                match end_one(&record, processes, clock, bounds, stop) {
                    End::Ended => {
                        Records::remove(&path);
                        reaped.ended.push(record.pid);
                        None
                    }
                    End::Killed => {
                        Records::remove(&path);
                        reaped.killed.push(record.pid);
                        None
                    }
                    End::Stale => {
                        Records::remove(&path);
                        reaped.stale.push(record.pid);
                        None
                    }
                    End::Refused(why) => {
                        reaped.refused.push((record.pid, why));
                        None
                    }
                    End::Stopped => Some(Hold::Stop),
                }
            };
            if let Some(hold) = hold {
                held.push((path, record, hold));
            }
        }
        reaped.stopped = stop.load(Ordering::Acquire);
        let owners_run = held
            .iter()
            .any(|(_, _, hold)| matches!(hold, Hold::OwnerRuns));
        if reaped.stopped || !owners_run || waited >= bounds.owner_wait {
            for (_, record, hold) in held {
                match hold {
                    Hold::Own => reaped.own.push(record.pid),
                    Hold::OwnerRuns => reaped.owner_alive.push(record.pid),
                    Hold::Stop => reaped.held_by_stop.push(record.pid),
                }
            }
            return reaped;
        }
        pending = held
            .into_iter()
            .map(|(path, record, _)| (path, record))
            .collect();
        clock.sleep(bounds.poll);
        waited = waited.saturating_add(bounds.poll);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::os::unix::fs::PermissionsExt as _;
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

    use super::*;

    /// One process of the fake table.
    #[derive(Clone)]
    struct Proc {
        instance: Instance,
        environment: Vec<Vec<u8>>,
        /// Sleeps after a TERM until it exits; `None` ignores TERM.
        term_exits_after: Option<u32>,
        /// Sleeps left once a TERM came.
        dying: Option<u32>,
    }

    /// A change the table makes once this many sleeps have passed.
    type Change = Box<dyn FnOnce(&mut BTreeMap<u32, Proc>) + Send>;

    /// A process table and a clock in one: each sleep moves time on by one tick, and processes
    /// change only then, so every wait is counted and none takes time.
    #[derive(Default)]
    struct World {
        procs: Mutex<BTreeMap<u32, Proc>>,
        at: Mutex<Vec<(u32, Change)>>,
        signals: Mutex<Vec<(u32, Signal)>>,
        slept: Mutex<Vec<Duration>>,
        /// What the table says of the boot, when not [`BOOT`]: `Some(None)` says nothing.
        boot: Mutex<Option<Option<u64>>>,
        /// Runs once, at the first read of an environment.
        on_environment: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    }

    /// The boot every fake process and record is of, unless a test says otherwise.
    const BOOT: u64 = 1_700_000_000_000_000;

    fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
        m.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn inst(pid: u32, version: u32) -> Instance {
        Instance([501, 501, 20, 501, 20, pid, 100_000, version])
    }

    /// A nonce as [`fresh_nonce`] makes them, numbered.
    fn nonce(n: u8) -> String {
        format!("{n:02x}").repeat(NONCE_CHARS / 2)
    }

    /// An environment as a server inherits it, with the mark `owner` gave it with `nonce` when
    /// one is given.
    fn env(mark: Option<(Owner, &str)>) -> Vec<Vec<u8>> {
        let mut entries = vec![b"PATH=/usr/bin:/bin".to_vec(), b"HOME=/Users/me".to_vec()];
        if let Some((owner, nonce)) = mark {
            entries.push(
                format!("{LANGUAGE_SERVER_MARK_VAR}={}", mark_value(&owner, nonce)).into_bytes(),
            );
        }
        entries.push(b"TERM=xterm".to_vec());
        entries
    }

    impl World {
        fn run(
            &self,
            pid: u32,
            version: u32,
            environment: Vec<Vec<u8>>,
            term_exits_after: Option<u32>,
        ) {
            lock(&self.procs).insert(
                pid,
                Proc {
                    instance: inst(pid, version),
                    environment,
                    term_exits_after,
                    dying: None,
                },
            );
        }

        /// A server `owner` started with the mark of nonce `n`.
        fn server(&self, pid: u32, owner: Owner, n: u8, term_exits_after: Option<u32>) {
            self.run(pid, 7, env(Some((owner, &nonce(n)))), term_exits_after);
        }

        /// After `ticks` sleeps, `change` runs on the table.
        fn at(&self, ticks: u32, change: impl FnOnce(&mut BTreeMap<u32, Proc>) + Send + 'static) {
            lock(&self.at).push((ticks, Box::new(change)));
        }

        fn signals(&self) -> Vec<(u32, Signal)> {
            lock(&self.signals).clone()
        }

        fn slept(&self) -> Duration {
            lock(&self.slept).iter().sum()
        }

        fn alive(&self, pid: u32) -> bool {
            lock(&self.procs).contains_key(&pid)
        }
    }

    impl Processes for World {
        fn instance(&self, pid: u32) -> Option<Instance> {
            lock(&self.procs).get(&pid).map(|p| p.instance)
        }

        fn environment(&self, pid: u32) -> Option<Vec<Vec<u8>>> {
            if let Some(hook) = lock(&self.on_environment).take() {
                hook();
            }
            lock(&self.procs).get(&pid).map(|p| p.environment.clone())
        }

        fn boot(&self) -> Option<u64> {
            lock(&self.boot).unwrap_or(Some(BOOT))
        }

        fn signal(&self, instance: &Instance, signal: Signal) -> io::Result<bool> {
            let mut procs = lock(&self.procs);
            let Some((pid, term_exits_after)) = procs
                .iter()
                .find(|(_, p)| p.instance == *instance)
                .map(|(&pid, p)| (pid, p.term_exits_after))
            else {
                return Ok(false);
            };
            lock(&self.signals).push((pid, signal));
            match (signal, term_exits_after) {
                (Signal::Kill, _) | (Signal::Term, Some(0)) => {
                    procs.remove(&pid);
                }
                (Signal::Term, Some(after)) => {
                    if let Some(p) = procs.get_mut(&pid) {
                        p.dying = Some(after);
                    }
                }
                (Signal::Term, None) => {}
            }
            Ok(true)
        }
    }

    impl Clock for World {
        fn sleep(&self, wait: Duration) {
            let tick = {
                let mut slept = lock(&self.slept);
                slept.push(wait);
                u32::try_from(slept.len()).expect("few ticks")
            };
            let mut procs = lock(&self.procs);
            let mut ended = Vec::new();
            for (&pid, p) in procs.iter_mut() {
                if let Some(left) = p.dying.as_mut() {
                    *left -= 1;
                    if *left == 0 {
                        ended.push(pid);
                    }
                }
            }
            for pid in ended {
                procs.remove(&pid);
            }
            let mut at = lock(&self.at);
            let (due, later): (Vec<_>, Vec<_>) = at.drain(..).partition(|(when, _)| *when <= tick);
            *at = later;
            drop(at);
            for (_, change) in due {
                change(&mut procs);
            }
        }
    }

    const BOUNDS: ReapBounds = ReapBounds {
        term_grace: Duration::from_millis(200),
        poll: Duration::from_millis(50),
        owner_wait: Duration::from_millis(500),
    };

    /// This daemon.
    const ME: u32 = 10;
    /// A daemon that is gone.
    const GONE: u32 = 20;
    /// A daemon that still runs.
    const OTHER: u32 = 30;

    fn me() -> Owner {
        Owner {
            pid: ME,
            instance: inst(ME, 1),
        }
    }

    fn owner(pid: u32) -> Owner {
        Owner {
            pid,
            instance: inst(pid, 1),
        }
    }

    fn record(pid: u32, n: u8, owner: Owner) -> ServerRecord {
        ServerRecord {
            pid,
            nonce: nonce(n),
            owner,
            boot: BOOT,
        }
    }

    fn file_name(pid: u32, n: u8) -> String {
        format!("{pid}-{}.json", nonce(n))
    }

    fn records() -> (tempfile::TempDir, Records) {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let records = Records::new(dir.path().join("lsp-servers"));
        (dir, records)
    }

    fn files(records: &Records) -> Vec<String> {
        let Ok(entries) = fs::read_dir(records.dir()) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// How many lists of `reaped` name a record: each record read is in exactly one.
    fn listed(reaped: &Reaped) -> usize {
        reaped.ended.len()
            + reaped.killed.len()
            + reaped.stale.len()
            + reaped.owner_alive.len()
            + reaped.own.len()
            + reaped.held_by_stop.len()
            + reaped.unreadable.len()
            + reaped.refused.len()
            + reaped.forbidden.len()
    }

    fn reap(world: &World, records: &Records) -> Reaped {
        reap_orphans(records, world, world, me(), BOUNDS, &AtomicBool::new(false))
    }

    /// Makes the records folder as a writer does: this user's alone.
    fn make_folder(records: &Records) {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(records.dir())
            .unwrap();
    }

    /// A server a gone daemon left, whose pid runs a process with the record's exact mark, gets
    /// one TERM to that instance and its record goes. A record whose pid runs a process without
    /// that exact mark is stale: nothing is signalled and its record goes, whatever else the
    /// record says. Each row names its case. Catches: a pass that lets a written record direct a
    /// signal at a process no Hylla daemon marked, such as a shell, an editor or the stable
    /// daemon, or one that takes another daemon's mark for the record's.
    #[test]
    fn only_a_process_with_the_records_exact_mark_is_signalled() {
        let rows: [(&str, Vec<Vec<u8>>, bool); 5] = [
            (
                "the record's mark",
                env(Some((owner(GONE), &nonce(1)))),
                true,
            ),
            ("no mark at all", env(None), false),
            ("another nonce", env(Some((owner(GONE), &nonce(2)))), false),
            (
                "the mark of a daemon that still runs, the record naming a gone one",
                env(Some((owner(OTHER), &nonce(1)))),
                false,
            ),
            (
                "the mark's words in a longer value",
                vec![
                    format!(
                        "{LANGUAGE_SERVER_MARK_VAR}={}x",
                        mark_value(&owner(GONE), &nonce(1))
                    )
                    .into_bytes(),
                ],
                false,
            ),
        ];
        for (name, environment, ended) in rows {
            let world = World::default();
            let (_dir, records) = records();
            world.run(OTHER, 1, env(None), None);
            world.run(100, 7, environment, Some(0));
            records.write(&record(100, 1, owner(GONE))).unwrap();

            let reaped = reap(&world, &records);

            if ended {
                assert_eq!(world.signals(), vec![(100, Signal::Term)], "{name}");
                assert_eq!(reaped.ended, vec![100], "{name}");
            } else {
                assert_eq!(world.signals(), vec![], "{name}");
                assert_eq!(reaped.stale, vec![100], "{name}");
                assert!(world.alive(100), "{name}");
            }
            assert_eq!(listed(&reaped), 1, "{name}: {reaped:?}");
            assert_eq!(files(&records), Vec::<String>::new(), "{name}");
        }
    }

    /// A server that ignores TERM gets KILL, to the same instance, only once the whole grace has
    /// passed by the clock. Catches: no KILL, a KILL before the grace, or a wait that is not
    /// bounded by it.
    #[test]
    fn an_orphan_that_ignores_term_is_killed_after_the_grace() {
        let world = World::default();
        let (_dir, records) = records();
        world.server(100, owner(GONE), 1, None);
        records.write(&record(100, 1, owner(GONE))).unwrap();

        let reaped = reap(&world, &records);

        assert_eq!(
            world.signals(),
            vec![(100, Signal::Term), (100, Signal::Kill)]
        );
        assert_eq!(world.slept(), BOUNDS.term_grace);
        assert_eq!(reaped.killed, vec![100]);
        assert_eq!(listed(&reaped), 1);
        assert!(!world.alive(100));
    }

    /// A server that ends some ticks after its TERM is not killed, and the wait ends when it
    /// does. Catches: a KILL sent to a server already gone, or a wait that runs the whole grace.
    #[test]
    fn an_orphan_that_ends_after_its_term_gets_no_kill() {
        let world = World::default();
        let (_dir, records) = records();
        world.server(100, owner(GONE), 1, Some(2));
        records.write(&record(100, 1, owner(GONE))).unwrap();

        let reaped = reap(&world, &records);

        assert_eq!(world.signals(), vec![(100, Signal::Term)]);
        assert_eq!(world.slept(), BOUNDS.poll * 2);
        assert_eq!(reaped.ended, vec![100]);
    }

    /// When the pid is taken during the grace by a process without the mark, no KILL goes.
    /// Catches: a KILL sent after the grace without a fresh check.
    #[test]
    fn a_pid_taken_by_another_process_during_the_grace_gets_no_kill() {
        let world = World::default();
        let (_dir, records) = records();
        world.server(100, owner(GONE), 1, None);
        records.write(&record(100, 1, owner(GONE))).unwrap();
        world.at(2, |procs| {
            let reused = procs.get_mut(&100).expect("still runs");
            reused.instance = inst(100, 8);
            reused.environment = env(None);
        });

        let reaped = reap(&world, &records);

        assert_eq!(world.signals(), vec![(100, Signal::Term)]);
        assert_eq!(reaped.ended, vec![100]);
        assert!(world.alive(100), "the new process on the pid was ended");
    }

    /// A server that execs again during the grace (a launcher that hands over to the real
    /// server) is a new instance with the same mark: the KILL goes to that new instance. Catches:
    /// a pass that loses a server across its own exec and leaves it running.
    #[test]
    fn a_server_that_execs_during_the_grace_is_killed_as_its_new_instance() {
        let world = World::default();
        let (_dir, records) = records();
        world.server(100, owner(GONE), 1, None);
        records.write(&record(100, 1, owner(GONE))).unwrap();
        world.at(1, |procs| {
            procs.get_mut(&100).expect("still runs").instance = inst(100, 8);
        });

        let reaped = reap(&world, &records);

        assert_eq!(
            world.signals(),
            vec![(100, Signal::Term), (100, Signal::Kill)]
        );
        assert_eq!(reaped.killed, vec![100]);
        assert!(!world.alive(100));
    }

    /// The servers of a daemon that still runs are left alone while it runs, and ended once it
    /// is gone: a handover's old daemon closes its own. Those of this daemon are never ended.
    /// Those of a daemon that outlives the wait are kept with nothing signalled. Each row names
    /// its case, and each record ends in exactly one list.
    #[test]
    fn a_running_daemons_servers_wait_for_it_and_this_daemons_are_never_ended() {
        struct Row {
            name: &'static str,
            owner: Owner,
            owner_exits_at: Option<u32>,
            signals: Vec<(u32, Signal)>,
            kept: bool,
        }
        let rows = [
            Row {
                name: "owner exits during the wait",
                owner: owner(OTHER),
                owner_exits_at: Some(3),
                signals: vec![(100, Signal::Term)],
                kept: false,
            },
            Row {
                name: "owner outlives the wait",
                owner: owner(OTHER),
                owner_exits_at: None,
                signals: vec![],
                kept: true,
            },
            Row {
                name: "this daemon's own",
                owner: me(),
                owner_exits_at: None,
                signals: vec![],
                kept: true,
            },
        ];
        for row in rows {
            let world = World::default();
            let (_dir, records) = records();
            world.run(ME, 1, env(None), None);
            world.run(OTHER, 1, env(None), None);
            world.server(100, row.owner, 1, Some(0));
            records.write(&record(100, 1, row.owner)).unwrap();
            if let Some(tick) = row.owner_exits_at {
                world.at(tick, |procs| {
                    procs.remove(&OTHER);
                });
            }

            let reaped = reap(&world, &records);

            assert_eq!(world.signals(), row.signals, "{}", row.name);
            assert_eq!(files(&records).len(), usize::from(row.kept), "{}", row.name);
            assert!(world.slept() <= BOUNDS.owner_wait, "{}", row.name);
            let own = row.owner == me();
            let alive_owner = row.kept && !own;
            assert_eq!(
                reaped.owner_alive,
                if alive_owner { vec![100] } else { vec![] },
                "{}",
                row.name
            );
            assert_eq!(
                reaped.own,
                if own { vec![100] } else { vec![] },
                "{}",
                row.name
            );
            assert_eq!(listed(&reaped), 1, "{}: {reaped:?}", row.name);
        }
    }

    /// A pass reads only its own data root's folder: a matching orphan recorded under another
    /// root is neither signalled nor removed. Catches: a pass that looks beyond its folder.
    #[test]
    fn a_record_of_another_data_root_is_not_read() {
        let world = World::default();
        let (_theirs, other_root) = records();
        let (_ours, records) = records();
        world.server(100, owner(GONE), 1, Some(0));
        other_root.write(&record(100, 1, owner(GONE))).unwrap();

        let reaped = reap(&world, &records);

        assert_eq!(reaped, Reaped::default());
        assert_eq!(world.signals(), vec![]);
        assert_eq!(files(&other_root).len(), 1);
    }

    /// A record that does not read, one whose nonce is not one this daemon makes, and a file half
    /// written signal nothing: the records go, the half-written file is not taken for one, and a
    /// writer refuses such a nonce. Catches: a reap that guesses a pid from a broken record, or a
    /// nonce that reaches a file name.
    #[test]
    fn an_unreadable_record_is_removed_and_signals_nothing() {
        let world = World::default();
        let (_dir, records) = records();
        world.server(100, owner(GONE), 1, Some(0));
        make_folder(&records);
        fs::write(records.dir().join(file_name(100, 1)), b"{\"pid\": 100").unwrap();
        let mut odd = record(100, 1, owner(GONE));
        odd.nonce = "../../x".to_owned();
        fs::write(
            records.dir().join("100-odd.json"),
            serde_json::to_vec(&odd).unwrap(),
        )
        .unwrap();
        let writing = format!("{}.writing", file_name(100, 1));
        fs::write(records.dir().join(&writing), b"{}").unwrap();

        let reaped = reap(&world, &records);

        assert_eq!(world.signals(), vec![]);
        assert_eq!(reaped.unreadable.len(), 2, "{reaped:?}");
        assert_eq!(listed(&reaped), 2);
        assert_eq!(files(&records), vec![writing]);
        assert!(records.write(&odd).is_err(), "a writer took the odd nonce");
    }

    /// A refused signal keeps the record, so the next start tries again, and says why.
    #[test]
    fn a_refused_signal_keeps_the_record() {
        struct Refusing(World);
        impl Processes for Refusing {
            fn instance(&self, pid: u32) -> Option<Instance> {
                self.0.instance(pid)
            }
            fn environment(&self, pid: u32) -> Option<Vec<Vec<u8>>> {
                self.0.environment(pid)
            }
            fn boot(&self) -> Option<u64> {
                self.0.boot()
            }
            fn signal(&self, _: &Instance, _: Signal) -> io::Result<bool> {
                Err(io::Error::from_raw_os_error(libc::EPERM))
            }
        }
        let world = Refusing(World::default());
        let (_dir, records) = records();
        world.0.server(100, owner(GONE), 1, Some(0));
        records.write(&record(100, 1, owner(GONE))).unwrap();

        let reaped = reap_orphans(
            &records,
            &world,
            &world.0,
            me(),
            BOUNDS,
            &AtomicBool::new(false),
        );

        assert_eq!(reaped.refused.len(), 1);
        assert_eq!(listed(&reaped), 1);
        assert_eq!(files(&records).len(), 1);
    }

    /// Each started server is recorded with the nonce of its mark, owned by this daemon; one whose
    /// mark is not one this daemon made is not recorded and is said. A prune then removes only the
    /// records whose pid no longer runs a process with the mark.
    #[test]
    fn each_started_server_is_recorded_and_a_prune_keeps_only_marked_ones() {
        let world = World::default();
        let (_dir, records) = records();
        world.server(100, me(), 1, Some(0));
        world.server(101, me(), 2, Some(0));
        let said = Mutex::new(Vec::new());

        record_started(
            &records,
            &world,
            me(),
            &[
                (100, mark_value(&me(), &nonce(1))),
                (101, mark_value(&me(), &nonce(2))),
                (102, mark_value(&owner(OTHER), &nonce(3))),
                (103, mark_value(&me(), "short")),
            ],
            &|line| lock(&said).push(line.to_owned()),
        );

        assert_eq!(files(&records), vec![file_name(100, 1), file_name(101, 2)]);
        let read: Vec<ServerRecord> = records
            .read_all()
            .expect("a folder of this user's alone")
            .into_iter()
            .map(|(_, r)| r.expect("a whole record"))
            .collect();
        assert_eq!(read, vec![record(100, 1, me()), record(101, 2, me())]);
        assert_eq!(lock(&said).len(), 2, "{:?}", lock(&said));
        assert!(lock(&said)[0].contains("102") && lock(&said)[1].contains("103"));

        lock(&world.procs).get_mut(&101).expect("runs").environment = env(None);
        assert_eq!(prune(&records, &world), vec![101]);
        assert_eq!(files(&records), vec![file_name(100, 1)]);
        assert_eq!(world.signals(), vec![]);
    }

    /// A record that names a process no record may end is removed and signals nothing, even
    /// when the process runs with the record's mark and the record's owner is gone. Each row
    /// names its case. Catches: a pass that lets a record's own words direct a signal at this
    /// daemon, at launchd, or at the daemon the record names.
    #[test]
    fn a_record_naming_a_process_no_record_may_end_signals_nothing() {
        let rows: [(&str, u32, Owner); 4] = [
            ("this daemon", ME, owner(GONE)),
            ("pid 1", 1, owner(GONE)),
            ("pid 0", 0, owner(GONE)),
            ("its own owner's pid", GONE, owner(GONE)),
        ];
        for (name, pid, owner) in rows {
            let world = World::default();
            let (_dir, records) = records();
            world.run(ME, 1, env(Some((owner, &nonce(1)))), None);
            // The target runs with the mark the record names, at an instance its owner record
            // does not name.
            world.run(pid, 7, env(Some((owner, &nonce(1)))), Some(0));
            records.write(&record(pid, 1, owner)).unwrap();

            let reaped = reap(&world, &records);

            assert_eq!(world.signals(), vec![], "{name}");
            assert_eq!(reaped.forbidden, vec![pid], "{name}");
            assert_eq!(listed(&reaped), 1, "{name}");
            assert!(world.alive(pid), "{name}");
            assert_eq!(files(&records), Vec::<String>::new(), "{name}");
        }
    }

    /// A record matches only within the boot it was written in, read as this boot's when the two
    /// boot times differ by at most a minute: macOS may move its boot time a little after a clock
    /// step or a wake. Within it, the pass ends the gone daemon's server and a prune keeps this
    /// daemon's record. Outside it, or when the system will not say its boot, the record is stale,
    /// removed, and signals nothing, even though its pid runs a process with its mark. Each row
    /// names its case. Catches: a record left from before a reboot ending a new process, a record
    /// of a live server dropped because the boot time moved, or an overflow at the ends of the
    /// range.
    #[test]
    fn a_record_matches_within_a_minute_of_this_boot() {
        const MINUTE: u64 = 60_000_000;
        let rows: [(&str, u64, Option<u64>, bool); 11] = [
            ("equal", BOOT, Some(BOOT), true),
            ("a microsecond later", BOOT, Some(BOOT + 1), true),
            ("a microsecond earlier", BOOT, Some(BOOT - 1), true),
            ("a minute later", BOOT, Some(BOOT + MINUTE), true),
            ("a minute earlier", BOOT, Some(BOOT - MINUTE), true),
            ("over a minute later", BOOT, Some(BOOT + MINUTE + 1), false),
            (
                "over a minute earlier",
                BOOT,
                Some(BOOT - MINUTE - 1),
                false,
            ),
            ("the boot unknown", BOOT, None, false),
            ("a record at zero, now at the top", 0, Some(u64::MAX), false),
            ("a record at the top, now at zero", u64::MAX, Some(0), false),
            ("both at the top", u64::MAX, Some(u64::MAX - MINUTE), true),
        ];
        for (name, written, now, same) in rows {
            {
                let world = World::default();
                let (_dir, records) = records();
                world.server(100, owner(GONE), 1, Some(0));
                let mut orphan = record(100, 1, owner(GONE));
                orphan.boot = written;
                records.write(&orphan).unwrap();
                *lock(&world.boot) = Some(now);

                let reaped = reap(&world, &records);

                if same {
                    assert_eq!(world.signals(), vec![(100, Signal::Term)], "{name}");
                    assert_eq!(reaped.ended, vec![100], "{name}: {reaped:?}");
                    assert!(!world.alive(100), "{name}");
                } else {
                    assert_eq!(world.signals(), vec![], "{name}");
                    assert_eq!(reaped.stale, vec![100], "{name}: {reaped:?}");
                    assert!(world.alive(100), "{name}");
                }
                assert_eq!(files(&records), Vec::<String>::new(), "{name}");
            }
            {
                let world = World::default();
                let (_dir, records) = records();
                world.server(100, me(), 1, Some(0));
                let mut own = record(100, 1, me());
                own.boot = written;
                records.write(&own).unwrap();
                *lock(&world.boot) = Some(now);

                let pruned = prune(&records, &world);

                assert_eq!(pruned.is_empty(), same, "{name}: {pruned:?}");
                assert_eq!(world.signals(), vec![], "{name}");
            }
        }
    }

    /// The records folder is read only while it is a plain folder of this user's alone: one
    /// others may open, or a link to a folder, is not read, and nothing in it is removed or
    /// signalled. A writer refuses such a folder too. A record file that is a link, or a pipe, is
    /// not taken for a record, and the pipe does not hold the pass. Catches: a pass that takes its
    /// targets from a folder another may have written, follows a link out of its folder, or waits
    /// on a pipe put in a record's place.
    #[test]
    fn a_folder_others_may_open_a_link_or_a_pipe_is_not_read() {
        let orphan = record(100, 1, owner(GONE));
        let bytes = serde_json::to_vec(&orphan).unwrap();

        // Open to others.
        {
            let world = World::default();
            world.server(100, owner(GONE), 1, Some(0));
            let (_dir, records) = records();
            fs::create_dir_all(records.dir()).unwrap();
            fs::set_permissions(records.dir(), fs::Permissions::from_mode(0o755)).unwrap();
            fs::write(records.dir().join(file_name(100, 1)), &bytes).unwrap();
            let reaped = reap(&world, &records);
            assert!(reaped.untrusted_folder.is_some(), "{reaped:?}");
            assert_eq!(world.signals(), vec![]);
            assert_eq!(files(&records), vec![file_name(100, 1)]);
            assert!(
                records.write(&orphan).is_err(),
                "a writer took the open folder"
            );
        }

        // A link to a folder that is this user's alone.
        {
            let world = World::default();
            world.server(100, owner(GONE), 1, Some(0));
            let (dir, records) = records();
            let real = Records::new(dir.path().join("real"));
            real.write(&orphan).unwrap();
            std::os::unix::fs::symlink(real.dir(), records.dir()).unwrap();
            let reaped = reap(&world, &records);
            assert!(reaped.untrusted_folder.is_some(), "{reaped:?}");
            assert_eq!(world.signals(), vec![]);
            assert_eq!(files(&real), vec![file_name(100, 1)]);
        }

        // A record file that is a link, and one that is a pipe.
        {
            let world = World::default();
            world.server(100, owner(GONE), 1, Some(0));
            let (dir, records) = records();
            let elsewhere = dir.path().join("elsewhere.json");
            fs::write(&elsewhere, &bytes).unwrap();
            make_folder(&records);
            std::os::unix::fs::symlink(&elsewhere, records.dir().join(file_name(100, 1))).unwrap();
            let pipe = std::ffi::CString::new(
                records
                    .dir()
                    .join(file_name(100, 2))
                    .into_os_string()
                    .into_encoded_bytes(),
            )
            .unwrap();
            // SAFETY: `pipe` is a live NUL-terminated path.
            assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
            let reaped = reap(&world, &records);
            assert_eq!(reaped.unreadable.len(), 2, "{reaped:?}");
            assert_eq!(world.signals(), vec![]);
            assert!(elsewhere.exists(), "the link's target was removed");
        }
    }

    /// Once the host's drop sets `stop`, the pass starts no signal, sends no KILL after a TERM,
    /// keeps every record it did not end, and returns without the rest of its waits. Each row
    /// names when the stop comes. Catches: a pass that outlives its host and goes on signalling
    /// beside the next daemon's pass.
    #[test]
    fn a_stopped_pass_signals_no_more_and_keeps_the_rest() {
        struct Row {
            name: &'static str,
            owner: Owner,
            stop_at: Option<u32>,
            signals: Vec<(u32, Signal)>,
            slept_at_most: Duration,
            held_by_stop: Vec<u32>,
            owner_alive: Vec<u32>,
        }
        let rows = [
            Row {
                name: "before the pass",
                owner: owner(GONE),
                stop_at: None,
                signals: vec![],
                slept_at_most: Duration::ZERO,
                held_by_stop: vec![100],
                owner_alive: vec![],
            },
            Row {
                name: "while it waits for a running owner",
                owner: owner(OTHER),
                stop_at: Some(2),
                signals: vec![],
                slept_at_most: BOUNDS.poll * 2,
                held_by_stop: vec![100],
                owner_alive: vec![],
            },
            Row {
                name: "in the grace after a TERM",
                owner: owner(GONE),
                stop_at: Some(1),
                signals: vec![(100, Signal::Term)],
                slept_at_most: BOUNDS.poll,
                held_by_stop: vec![100],
                owner_alive: vec![],
            },
        ];
        for row in rows {
            let world = World::default();
            let (_dir, records) = records();
            world.run(OTHER, 1, env(None), None);
            world.server(100, row.owner, 1, None);
            records.write(&record(100, 1, row.owner)).unwrap();
            let stop = Arc::new(AtomicBool::new(row.stop_at.is_none()));
            if let Some(tick) = row.stop_at {
                let at = Arc::clone(&stop);
                world.at(tick, move |_| at.store(true, Ordering::Release));
            }

            let reaped = reap_orphans(&records, &world, &world, me(), BOUNDS, &stop);

            assert!(reaped.stopped, "{}", row.name);
            assert_eq!(world.signals(), row.signals, "{}", row.name);
            assert!(world.slept() <= row.slept_at_most, "{}", row.name);
            assert_eq!(reaped.held_by_stop, row.held_by_stop, "{}", row.name);
            assert_eq!(reaped.owner_alive, row.owner_alive, "{}", row.name);
            assert_eq!(listed(&reaped), 1, "{}: {reaped:?}", row.name);
            assert_eq!(files(&records), vec![file_name(100, 1)], "{}", row.name);
        }
    }

    /// A stop that comes while the pass checks a server's mark, after it chose to end the server
    /// and before its TERM, sends no TERM and keeps the record. Catches: a TERM sent after the
    /// host's drop because the stop was read only before the checks.
    #[test]
    fn a_stop_during_the_checks_before_the_term_sends_nothing() {
        let world = World::default();
        let (_dir, records) = records();
        world.server(100, owner(GONE), 1, Some(0));
        records.write(&record(100, 1, owner(GONE))).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let at = Arc::clone(&stop);
        *lock(&world.on_environment) = Some(Box::new(move || at.store(true, Ordering::Release)));

        let reaped = reap_orphans(&records, &world, &world, me(), BOUNDS, &stop);

        assert_eq!(world.signals(), vec![]);
        assert!(reaped.stopped);
        assert_eq!(reaped.held_by_stop, vec![100]);
        assert_eq!(listed(&reaped), 1);
        assert!(world.alive(100));
        assert_eq!(files(&records), vec![file_name(100, 1)]);
    }

    /// A stop that comes while the pass checks the mark again at the end of the grace, after it
    /// chose to send the KILL and before it, sends no KILL and keeps the record. Catches: a KILL
    /// sent after the host's drop because the stop was read only before that check.
    #[test]
    fn a_stop_during_the_checks_before_the_kill_sends_no_kill() {
        let world = Arc::new(World::default());
        let (_dir, records) = records();
        // It ignores its TERM, so the pass goes on to the KILL.
        world.server(100, owner(GONE), 1, None);
        records.write(&record(100, 1, owner(GONE))).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let at = Arc::clone(&stop);
        let seen = Arc::downgrade(&world);
        let polls = u32::try_from(BOUNDS.term_grace.as_millis() / BOUNDS.poll.as_millis())
            .expect("few polls");
        // At the last sleep of the grace, the next read of the environment is the check
        // before the KILL; the first read, before the TERM, has passed.
        world.at(polls, move |_| {
            if let Some(world) = seen.upgrade() {
                *lock(&world.on_environment) =
                    Some(Box::new(move || at.store(true, Ordering::Release)));
            }
        });

        let reaped = reap_orphans(&records, &*world, &*world, me(), BOUNDS, &stop);

        assert_eq!(world.signals(), vec![(100, Signal::Term)]);
        assert!(reaped.stopped);
        assert_eq!(reaped.held_by_stop, vec![100]);
        assert_eq!(listed(&reaped), 1);
        assert!(world.alive(100));
        assert_eq!(files(&records), vec![file_name(100, 1)]);
    }

    /// A prune removes a file a writer left half written once its pid is gone, keeps one whose
    /// pid runs (a writer may be at it), and removes a record of another boot. Nothing is
    /// signalled. Catches: half-written files that pile up, or a prune that races a writer.
    #[test]
    fn a_prune_removes_what_a_dead_writer_left() {
        let world = World::default();
        let (_dir, records) = records();
        world.server(100, me(), 1, Some(0));
        world.server(101, me(), 2, Some(0));
        make_folder(&records);
        let live = format!("{}.writing", file_name(100, 1));
        fs::write(records.dir().join(&live), b"{").unwrap();
        fs::write(
            records.dir().join(format!("{}.writing", file_name(200, 4))),
            b"{",
        )
        .unwrap();
        fs::write(records.dir().join("odd.json.writing"), b"{").unwrap();
        let mut old = record(101, 2, me());
        old.boot = BOOT - 60_000_001;
        records.write(&old).unwrap();

        assert_eq!(prune(&records, &world), vec![101]);

        assert_eq!(files(&records), vec![live]);
        assert_eq!(world.signals(), vec![]);
    }

    /// A mark names its owner by pid and instance version, and only a nonce of the shape this
    /// daemon makes is read out of one. A fresh nonce has that shape and differs each time.
    #[test]
    fn a_mark_names_its_owner_and_holds_a_nonce_of_one_shape() {
        let value = mark_value(&owner(GONE), &nonce(1));
        assert_eq!(value, format!("{GONE}:1:{}", nonce(1)));
        assert_eq!(nonce_in(&owner(GONE), &value), Some(nonce(1).as_str()));
        assert_eq!(nonce_in(&owner(OTHER), &value), None);
        assert_eq!(nonce_in(&owner(GONE), &format!("{GONE}:1:ABC")), None);
        if cfg!(target_os = "macos") {
            let (a, b) = (fresh_nonce().unwrap(), fresh_nonce().unwrap());
            assert!(is_nonce(&a) && is_nonce(&b) && a != b, "{a} {b}");
        }
    }
}
