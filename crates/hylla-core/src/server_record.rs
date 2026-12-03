//! The record of each language server the core daemon starts, and the end of the servers a gone
//! daemon left running.
//!
//! The servers are the daemon's children on pipes. A daemon that exits by a signal drops
//! nothing, so its servers can outlive it. Each server's record names its pid, its exact command
//! and its process instance as the kernel names it, with the daemon that started it. A later
//! daemon on the same data root ends a recorded server only once that daemon is gone, and only
//! while the pid, the command and the instance all still match the record. A record that does
//! not match is stale: it is removed, and nothing is signalled.
//!
//! A record is data: it never names a process the pass may not end. The pass ends no process
//! that is this daemon, pid 0 or 1, or the record's own owner, and matches a record only within
//! the boot it was written in. It reads the records folder only while that folder is a plain
//! folder of this user that no one else may open, and each record only while it is a plain file
//! of this user.
//!
//! The process table and the clock are behind [`Processes`] and [`Clock`], so the logic runs
//! against small fakes in its tests and against the system in the daemon.

use std::fs;
use std::io;
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// One process instance as the kernel names it: the eight words of its audit token. A new
/// process on the same pid, or an exec, is another instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Instance(pub [u32; 8]);

/// The daemon that started a server: its pid and its instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Owner {
    /// Its pid.
    pub pid: u32,
    /// Its instance on that pid.
    pub instance: Instance,
}

/// One started server, as its record file holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerRecord {
    /// Its pid.
    pub pid: u32,
    /// Its whole argument list, as the kernel kept it when the server was recorded.
    pub command: Vec<String>,
    /// Its instance on that pid.
    pub instance: Instance,
    /// The daemon that started it.
    pub owner: Owner,
    /// The boot it was started in, as [`Processes::boot`] names it: a pid and an instance are
    /// matched only within one boot.
    pub boot: u64,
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
    /// The whole argument list of the process `pid` names now; `None` when the system will not
    /// say.
    fn command(&self, pid: u32) -> Option<Vec<String>>;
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

    fn command(&self, pid: u32) -> Option<Vec<String>> {
        hylla_sessions::instance::arguments(pid)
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

    fn command(&self, _pid: u32) -> Option<Vec<String>> {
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

/// What one pass over the records did.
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
            line.push_str("; stopped by the host's drop, the rest kept");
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
        self.dir.join(format!(
            "{}-{}{RECORD_END}",
            record.pid, record.instance.0[7]
        ))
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
    /// When the folder or the file cannot be made, written or renamed, or the folder is not one
    /// [`Self::trusted`] would read.
    pub fn write(&self, record: &ServerRecord) -> io::Result<()> {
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

    /// The pid and the instance version a file being written names, by its name.
    fn writing_of(path: &Path) -> Option<(u32, u32)> {
        let name = path.file_name()?.to_str()?.strip_suffix(WRITING_END)?;
        let (pid, version) = name.split_once('-')?;
        Some((pid.parse().ok()?, version.parse().ok()?))
    }

    /// Every file being written, with the pid and version its name gives, if it gives them.
    fn writing_files(&self) -> Vec<(PathBuf, Option<(u32, u32)>)> {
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

/// The record at `path`, when it is a plain file of this user that reads whole.
fn read_one(path: &Path) -> Result<ServerRecord, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !meta.file_type().is_file() || meta.uid() != own_uid() {
        return Err("not a plain file of this user".to_owned());
    }
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    serde_json::from_slice::<ServerRecord>(&bytes).map_err(|e| e.to_string())
}

/// Records each of `pids`, started by `owner`, with its command, its instance and this boot.
/// The command is read between two reads of the instance, so both name one process. A server the
/// system will not say all of is not recorded; `say` gets one line for it.
pub fn record_started(
    records: &Records,
    processes: &dyn Processes,
    owner: Owner,
    pids: &[u32],
    say: &dyn Fn(&str),
) {
    let Some(boot) = processes.boot() else {
        say(&format!(
            "language servers {pids:?} are not recorded: the system did not say when it booted"
        ));
        return;
    };
    for &pid in pids {
        let read = processes.instance(pid).and_then(|instance| {
            let command = processes.command(pid)?;
            (processes.instance(pid) == Some(instance)).then_some((instance, command))
        });
        let Some((instance, command)) = read else {
            say(&format!(
                "language server pid {pid} is not recorded: the system did not say its command \
                 and instance"
            ));
            continue;
        };
        let record = ServerRecord {
            pid,
            command,
            instance,
            owner,
            boot,
        };
        if let Err(e) = records.write(&record) {
            say(&format!("language server pid {pid} is not recorded: {e}"));
        }
    }
}

/// Removes every record whose server is no longer the instance it names in this boot, and every
/// file a writer left half written whose server is gone. Nothing is signalled. Returns the pids
/// whose records went.
pub fn prune(records: &Records, processes: &dyn Processes) -> Vec<u32> {
    let Ok(read) = records.read_all() else {
        return Vec::new();
    };
    let boot = processes.boot();
    let mut gone = Vec::new();
    for (path, read) in read {
        match read {
            Ok(record)
                if Some(record.boot) == boot
                    && processes.instance(record.pid) == Some(record.instance) => {}
            Ok(record) => {
                Records::remove(&path);
                gone.push(record.pid);
            }
            Err(_) => Records::remove(&path),
        }
    }
    // A file still being written names a server that runs; one whose server is gone was left by a
    // writer that died before its rename.
    for (path, named) in records.writing_files() {
        let live = named.is_some_and(|(pid, version)| {
            processes
                .instance(pid)
                .is_some_and(|instance| instance.0[7] == version)
        });
        if !live {
            Records::remove(&path);
        }
    }
    gone
}

/// Whether the process `record` names runs now as that instance with that command. The command
/// is read between two reads of the instance, so both name one process.
fn still_runs(record: &ServerRecord, processes: &dyn Processes) -> bool {
    processes.instance(record.pid) == Some(record.instance)
        && processes.command(record.pid).as_ref() == Some(&record.command)
        && processes.instance(record.pid) == Some(record.instance)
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
    /// The record no longer matched: nothing was signalled.
    Stale,
    /// The system refused a signal.
    Refused(String),
    /// The host's drop stopped the wait after the TERM: no KILL was sent.
    Stopped,
}

/// Ends the server `record` names: TERM, a wait of at most `bounds.term_grace`, then KILL. Each
/// signal goes only after the pid, the command and the instance are checked again, and only to
/// that instance. Once `stop` is set, no KILL goes.
fn end_one(
    record: &ServerRecord,
    processes: &dyn Processes,
    clock: &dyn Clock,
    bounds: ReapBounds,
    stop: &AtomicBool,
) -> End {
    if !still_runs(record, processes) {
        return End::Stale;
    }
    match processes.signal(&record.instance, Signal::Term) {
        Ok(true) => {}
        Ok(false) => return End::Ended,
        Err(e) => return End::Refused(e.to_string()),
    }
    let mut waited = Duration::ZERO;
    while waited < bounds.term_grace {
        clock.sleep(bounds.poll);
        waited = waited.saturating_add(bounds.poll);
        if processes.instance(record.pid) != Some(record.instance) {
            return End::Ended;
        }
        if stop.load(Ordering::Acquire) {
            return End::Stopped;
        }
    }
    if !still_runs(record, processes) {
        return End::Ended;
    }
    match processes.signal(&record.instance, Signal::Kill) {
        Ok(true) => End::Killed,
        Ok(false) => End::Ended,
        Err(e) => End::Refused(e.to_string()),
    }
}

/// Ends the servers recorded in `records` whose daemon is gone, and removes their records. A
/// record whose daemon still runs, and is not `me`, waits for it at most `bounds.owner_wait`;
/// then it is kept and nothing is signalled. A record of `me` is this daemon's own and is never
/// ended here. A record of another boot is stale, and one naming a process no record may end is
/// removed; neither is signalled. Only `records` is read, and only while it is a folder of this
/// user's alone: another data root's records are never seen. Once `stop` is set, no signal
/// starts and the records not yet ended are kept.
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
            Ok(record) if Some(record.boot) != boot => {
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
        let mut waiting = Vec::new();
        for (path, record) in pending {
            let owner = record.owner;
            if stop.load(Ordering::Acquire)
                || owner == me
                || processes.instance(owner.pid) == Some(owner.instance)
            {
                waiting.push((path, record));
                continue;
            }
            match end_one(&record, processes, clock, bounds, stop) {
                End::Ended => {
                    Records::remove(&path);
                    reaped.ended.push(record.pid);
                }
                End::Killed => {
                    Records::remove(&path);
                    reaped.killed.push(record.pid);
                }
                End::Stale => {
                    Records::remove(&path);
                    reaped.stale.push(record.pid);
                }
                End::Refused(why) => reaped.refused.push((record.pid, why)),
                End::Stopped => waiting.push((path, record)),
            }
        }
        pending = waiting;
        reaped.stopped = stop.load(Ordering::Acquire);
        let others = pending.iter().any(|(_, record)| record.owner != me);
        if reaped.stopped || !others || waited >= bounds.owner_wait {
            break;
        }
        clock.sleep(bounds.poll);
        waited = waited.saturating_add(bounds.poll);
    }
    reaped.owner_alive = pending
        .iter()
        .filter(|(_, record)| {
            record.owner != me
                && processes.instance(record.owner.pid) == Some(record.owner.instance)
        })
        .map(|(_, record)| record.pid)
        .collect();
    reaped
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::os::unix::fs::PermissionsExt as _;
    use std::sync::{Mutex, MutexGuard, PoisonError};

    use super::*;

    /// One process of the fake table.
    #[derive(Clone)]
    struct Proc {
        instance: Instance,
        command: Vec<String>,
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
    }

    /// The boot every fake process and record is of, unless a test says otherwise.
    const BOOT: u64 = 1_700_000_000_000_000;

    fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
        m.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn inst(pid: u32, version: u32) -> Instance {
        Instance([501, 501, 20, 501, 20, pid, 100_000, version])
    }

    fn cmd(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| (*w).to_owned()).collect()
    }

    impl World {
        fn run(&self, pid: u32, version: u32, command: &[&str], term_exits_after: Option<u32>) {
            lock(&self.procs).insert(
                pid,
                Proc {
                    instance: inst(pid, version),
                    command: cmd(command),
                    term_exits_after,
                    dying: None,
                },
            );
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

        fn command(&self, pid: u32) -> Option<Vec<String>> {
            lock(&self.procs).get(&pid).map(|p| p.command.clone())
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

    fn record(pid: u32, version: u32, command: &[&str], owner: Owner) -> ServerRecord {
        ServerRecord {
            pid,
            command: cmd(command),
            instance: inst(pid, version),
            owner,
            boot: BOOT,
        }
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

    const SERVER: &[&str] = &["/opt/ra/rust-analyzer", "--stdio"];

    /// A server a gone daemon left, whose pid, command and instance all still match, gets one
    /// TERM to that instance and its record goes. A record whose pid now names another instance
    /// (a reused pid, the same command) is stale: nothing is signalled and its record goes.
    /// Catches: a reap by pid alone, or one that leaves a stale record to be read again.
    #[test]
    fn a_recorded_orphan_with_a_matching_command_is_reaped_and_a_reused_pid_is_not() {
        let world = World::default();
        let (_dir, records) = records();
        world.run(100, 7, SERVER, Some(0));
        world.run(200, 9, SERVER, Some(0));
        records.write(&record(100, 7, SERVER, owner(GONE))).unwrap();
        records.write(&record(200, 8, SERVER, owner(GONE))).unwrap();

        let reaped = reap(&world, &records);

        assert_eq!(world.signals(), vec![(100, Signal::Term)]);
        assert_eq!((reaped.ended, reaped.stale), (vec![100], vec![200]));
        assert!(!world.alive(100) && world.alive(200));
        assert_eq!(files(&records), Vec::<String>::new());
    }

    /// A record whose pid runs as the recorded instance but now shows another command is not
    /// signalled, and its record goes. Catches: a reap that trusts the instance and skips the
    /// command.
    #[test]
    fn a_record_whose_pid_runs_another_command_is_not_signalled() {
        let world = World::default();
        let (_dir, records) = records();
        world.run(100, 7, &["/usr/bin/vim", "notes"], Some(0));
        records.write(&record(100, 7, SERVER, owner(GONE))).unwrap();

        let reaped = reap(&world, &records);

        assert_eq!(world.signals(), vec![]);
        assert_eq!(reaped.stale, vec![100]);
        assert!(world.alive(100));
        assert_eq!(files(&records), Vec::<String>::new());
    }

    /// A server that ignores TERM gets KILL, to the same instance, only once the whole grace has
    /// passed by the clock. Catches: no KILL, a KILL before the grace, or a wait that is not
    /// bounded by it.
    #[test]
    fn an_orphan_that_ignores_term_is_killed_after_the_grace() {
        let world = World::default();
        let (_dir, records) = records();
        world.run(100, 7, SERVER, None);
        records.write(&record(100, 7, SERVER, owner(GONE))).unwrap();

        let reaped = reap(&world, &records);

        assert_eq!(
            world.signals(),
            vec![(100, Signal::Term), (100, Signal::Kill)]
        );
        assert_eq!(world.slept(), BOUNDS.term_grace);
        assert_eq!(reaped.killed, vec![100]);
        assert!(!world.alive(100));
    }

    /// A server that ends some ticks after its TERM is not killed, and the wait ends when it
    /// does. Catches: a KILL sent to a server already gone, or a wait that runs the whole grace.
    #[test]
    fn an_orphan_that_ends_after_its_term_gets_no_kill() {
        let world = World::default();
        let (_dir, records) = records();
        world.run(100, 7, SERVER, Some(2));
        records.write(&record(100, 7, SERVER, owner(GONE))).unwrap();

        let reaped = reap(&world, &records);

        assert_eq!(world.signals(), vec![(100, Signal::Term)]);
        assert_eq!(world.slept(), BOUNDS.poll * 2);
        assert_eq!(reaped.ended, vec![100]);
    }

    /// When the pid is taken by another instance during the grace, even with the same command,
    /// no KILL goes. Catches: a KILL sent after the grace without a fresh check.
    #[test]
    fn a_pid_taken_by_another_process_during_the_grace_gets_no_kill() {
        let world = World::default();
        let (_dir, records) = records();
        world.run(100, 7, SERVER, None);
        records.write(&record(100, 7, SERVER, owner(GONE))).unwrap();
        world.at(2, |procs| {
            let reused = procs.get_mut(&100).expect("still runs");
            reused.instance = inst(100, 8);
        });

        let reaped = reap(&world, &records);

        assert_eq!(world.signals(), vec![(100, Signal::Term)]);
        assert_eq!(reaped.ended, vec![100]);
        assert!(world.alive(100), "the new process on the pid was ended");
    }

    /// The servers of a daemon that still runs are left alone while it runs, and ended once it
    /// is gone: a handover's old daemon closes its own. Those of this daemon are never ended.
    /// Those of a daemon that outlives the wait are kept with nothing signalled. Each row names
    /// its case.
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
            world.run(ME, 1, &["hylla-sessions"], None);
            world.run(OTHER, 1, &["hylla-sessions"], None);
            world.run(100, 7, SERVER, Some(0));
            records.write(&record(100, 7, SERVER, row.owner)).unwrap();
            if let Some(tick) = row.owner_exits_at {
                world.at(tick, |procs| {
                    procs.remove(&OTHER);
                });
            }

            let reaped = reap(&world, &records);

            assert_eq!(world.signals(), row.signals, "{}", row.name);
            assert_eq!(files(&records).len(), usize::from(row.kept), "{}", row.name);
            assert!(world.slept() <= BOUNDS.owner_wait, "{}", row.name);
            let alive_owner = row.kept && row.owner != me();
            assert_eq!(
                reaped.owner_alive,
                if alive_owner { vec![100] } else { vec![] },
                "{}",
                row.name
            );
        }
    }

    /// A pass reads only its own data root's folder: a matching orphan recorded under another
    /// root is neither signalled nor removed. Catches: a pass that looks beyond its folder.
    #[test]
    fn a_record_of_another_data_root_is_not_read() {
        let world = World::default();
        let (_theirs, other_root) = records();
        let (_ours, records) = records();
        world.run(100, 7, SERVER, Some(0));
        other_root
            .write(&record(100, 7, SERVER, owner(GONE)))
            .unwrap();

        let reaped = reap(&world, &records);

        assert_eq!(reaped, Reaped::default());
        assert_eq!(world.signals(), vec![]);
        assert_eq!(files(&other_root).len(), 1);
    }

    /// A record that does not read, and a file half written, signal nothing: the record goes,
    /// the half-written file is not taken for one. Catches: a reap that guesses a pid from a
    /// broken record.
    #[test]
    fn an_unreadable_record_is_removed_and_signals_nothing() {
        let world = World::default();
        let (_dir, records) = records();
        world.run(100, 7, SERVER, Some(0));
        make_folder(&records);
        fs::write(records.dir().join("100-7.json"), b"{\"pid\": 100").unwrap();
        fs::write(records.dir().join("100-7.json.writing"), b"{}").unwrap();

        let reaped = reap(&world, &records);

        assert_eq!(world.signals(), vec![]);
        assert_eq!(reaped.unreadable.len(), 1);
        assert_eq!(files(&records), vec!["100-7.json.writing".to_owned()]);
    }

    /// A refused signal keeps the record, so the next start tries again, and says why.
    #[test]
    fn a_refused_signal_keeps_the_record() {
        struct Refusing(World);
        impl Processes for Refusing {
            fn instance(&self, pid: u32) -> Option<Instance> {
                self.0.instance(pid)
            }
            fn command(&self, pid: u32) -> Option<Vec<String>> {
                self.0.command(pid)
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
        world.0.run(100, 7, SERVER, Some(0));
        records.write(&record(100, 7, SERVER, owner(GONE))).unwrap();

        let reaped = reap_orphans(
            &records,
            &world,
            &world.0,
            me(),
            BOUNDS,
            &AtomicBool::new(false),
        );

        assert_eq!(reaped.refused.len(), 1);
        assert_eq!(files(&records).len(), 1);
    }

    /// Each started server is recorded with the command and instance the table gives, and owned
    /// by this daemon; one the table will not name is not recorded and is said. A prune then
    /// removes only the records whose server is gone.
    #[test]
    fn each_started_server_is_recorded_and_a_prune_keeps_only_running_ones() {
        let world = World::default();
        let (_dir, records) = records();
        world.run(100, 7, SERVER, Some(0));
        world.run(101, 3, &["gopls"], Some(0));
        let said = Mutex::new(Vec::new());

        record_started(&records, &world, me(), &[100, 101, 102], &|line| {
            lock(&said).push(line.to_owned());
        });

        assert_eq!(
            files(&records),
            vec!["100-7.json".to_owned(), "101-3.json".to_owned()]
        );
        let read: Vec<ServerRecord> = records
            .read_all()
            .expect("a folder of this user's alone")
            .into_iter()
            .map(|(_, r)| r.expect("a whole record"))
            .collect();
        assert_eq!(
            read,
            vec![
                record(100, 7, SERVER, me()),
                record(101, 3, &["gopls"], me())
            ]
        );
        assert_eq!(lock(&said).len(), 1, "{:?}", lock(&said));
        assert!(lock(&said)[0].contains("102"));

        lock(&world.procs).remove(&101);
        assert_eq!(prune(&records, &world), vec![101]);
        assert_eq!(files(&records), vec!["100-7.json".to_owned()]);
        assert_eq!(world.signals(), vec![]);
    }
    /// A record that names a process no record may end is removed and signals nothing, even
    /// when the process runs with the pid, command and instance the record gives and the record's
    /// owner is gone. Each row names its case. Catches: a pass that lets a record's own words
    /// direct a signal at this daemon, at launchd, or at the daemon the record names.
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
            world.run(ME, 1, &["hylla-sessions"], None);
            // The target runs as the record says, at an instance its owner record does not name.
            world.run(pid, 7, SERVER, Some(0));
            records.write(&record(pid, 7, SERVER, owner)).unwrap();

            let reaped = reap(&world, &records);

            assert_eq!(world.signals(), vec![], "{name}");
            assert_eq!(reaped.forbidden, vec![pid], "{name}");
            assert!(world.alive(pid), "{name}");
            assert_eq!(files(&records), Vec::<String>::new(), "{name}");
        }
    }

    /// A record matches only within the boot it was written in: one of another boot, or one
    /// read when the system will not say its boot, is stale, removed, and signals nothing, even
    /// though its pid, command and instance match a running process. Catches: a record left from
    /// before a reboot ending a new process that drew the same pid and version.
    #[test]
    fn a_record_of_another_boot_signals_nothing() {
        let rows: [(&str, Option<u64>); 2] =
            [("another boot", Some(BOOT + 1)), ("the boot unknown", None)];
        for (name, now) in rows {
            let world = World::default();
            let (_dir, records) = records();
            world.run(100, 7, SERVER, Some(0));
            records.write(&record(100, 7, SERVER, owner(GONE))).unwrap();
            *lock(&world.boot) = Some(now);

            let reaped = reap(&world, &records);

            assert_eq!(world.signals(), vec![], "{name}");
            assert_eq!(reaped.stale, vec![100], "{name}");
            assert!(world.alive(100), "{name}");
            assert_eq!(files(&records), Vec::<String>::new(), "{name}");
        }
    }

    /// The records folder is read only while it is a plain folder of this user's alone: one
    /// others may open, or a link to a folder, is not read, and nothing in it is removed or
    /// signalled. A writer refuses such a folder too. A record file that is a link is not taken
    /// for a record. Catches: a pass that takes its targets from a folder another may have
    /// written, or follows a link out of its folder.
    #[test]
    fn a_folder_others_may_open_or_a_link_is_not_read() {
        let orphan = record(100, 7, SERVER, owner(GONE));
        let bytes = serde_json::to_vec(&orphan).unwrap();

        // Open to others.
        {
            let world = World::default();
            world.run(100, 7, SERVER, Some(0));
            let (_dir, records) = records();
            fs::create_dir_all(records.dir()).unwrap();
            fs::set_permissions(records.dir(), fs::Permissions::from_mode(0o755)).unwrap();
            fs::write(records.dir().join("100-7.json"), &bytes).unwrap();
            let reaped = reap(&world, &records);
            assert!(reaped.untrusted_folder.is_some(), "{reaped:?}");
            assert_eq!(world.signals(), vec![]);
            assert_eq!(files(&records), vec!["100-7.json".to_owned()]);
            assert!(
                records.write(&orphan).is_err(),
                "a writer took the open folder"
            );
        }

        // A link to a folder that is this user's alone.
        {
            let world = World::default();
            world.run(100, 7, SERVER, Some(0));
            let (dir, records) = records();
            let real = Records::new(dir.path().join("real"));
            real.write(&orphan).unwrap();
            std::os::unix::fs::symlink(real.dir(), records.dir()).unwrap();
            let reaped = reap(&world, &records);
            assert!(reaped.untrusted_folder.is_some(), "{reaped:?}");
            assert_eq!(world.signals(), vec![]);
            assert_eq!(files(&real), vec!["100-7.json".to_owned()]);
        }

        // A record file that is a link.
        {
            let world = World::default();
            world.run(100, 7, SERVER, Some(0));
            let (dir, records) = records();
            let elsewhere = dir.path().join("elsewhere.json");
            fs::write(&elsewhere, &bytes).unwrap();
            make_folder(&records);
            std::os::unix::fs::symlink(&elsewhere, records.dir().join("100-7.json")).unwrap();
            let reaped = reap(&world, &records);
            assert_eq!(reaped.unreadable.len(), 1, "{reaped:?}");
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
        }
        let rows = [
            Row {
                name: "before the pass",
                owner: owner(GONE),
                stop_at: None,
                signals: vec![],
                slept_at_most: Duration::ZERO,
            },
            Row {
                name: "while it waits for a running owner",
                owner: owner(OTHER),
                stop_at: Some(2),
                signals: vec![],
                slept_at_most: BOUNDS.poll * 2,
            },
            Row {
                name: "in the grace after a TERM",
                owner: owner(GONE),
                stop_at: Some(1),
                signals: vec![(100, Signal::Term)],
                slept_at_most: BOUNDS.poll,
            },
        ];
        for row in rows {
            let world = World::default();
            let (_dir, records) = records();
            world.run(OTHER, 1, &["hylla-sessions"], None);
            world.run(100, 7, SERVER, None);
            records.write(&record(100, 7, SERVER, row.owner)).unwrap();
            let stop = std::sync::Arc::new(AtomicBool::new(row.stop_at.is_none()));
            if let Some(tick) = row.stop_at {
                let at = std::sync::Arc::clone(&stop);
                world.at(tick, move |_| at.store(true, Ordering::Release));
            }

            let reaped = reap_orphans(&records, &world, &world, me(), BOUNDS, &stop);

            assert!(reaped.stopped, "{}", row.name);
            assert_eq!(world.signals(), row.signals, "{}", row.name);
            assert!(world.slept() <= row.slept_at_most, "{}", row.name);
            assert_eq!(
                files(&records),
                vec!["100-7.json".to_owned()],
                "{}",
                row.name
            );
        }
    }

    /// A prune removes a file a writer left half written once its server is gone, keeps one
    /// whose server runs (a writer may be at it), and removes a record of another boot. Nothing
    /// is signalled. Catches: half-written files that pile up, or a prune that races a writer.
    #[test]
    fn a_prune_removes_what_a_dead_writer_left() {
        let world = World::default();
        let (_dir, records) = records();
        world.run(100, 7, SERVER, Some(0));
        world.run(101, 3, SERVER, Some(0));
        make_folder(&records);
        fs::write(records.dir().join("100-7.json.writing"), b"{").unwrap();
        fs::write(records.dir().join("200-4.json.writing"), b"{").unwrap();
        fs::write(records.dir().join("odd.json.writing"), b"{").unwrap();
        let mut old = record(101, 3, SERVER, me());
        old.boot = BOOT - 1;
        records.write(&old).unwrap();

        assert_eq!(prune(&records, &world), vec![101]);

        assert_eq!(files(&records), vec!["100-7.json.writing".to_owned()]);
        assert_eq!(world.signals(), vec![]);
    }
}
