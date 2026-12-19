//! The host processes that save agent records, and the pass that marks lost the records of a
//! host that is gone.
//!
//! A host is a process that starts agents. Before it saves its first record it claims its own
//! folder `host-<id>/` under the data root's agent hosts folder, and holds an exclusive lock on
//! the `lock` file inside it for its whole life. The OS lets go of that lock when the process
//! ends, however it ends, so a lock another process can take is the one proof that its owner
//! is gone. Each record stores the host's id and the device and inode of the lock file, read
//! from the host's own handle at its claim.
//!
//! The folder is locked before it becomes visible under its `host-` name: it is built as
//! `staging-<id>/`, locked, then renamed. The pass never reads a `staging-` folder.
//!
//! A host also stores the id of the machine's boot it runs in, read at its claim: on macOS
//! `kern.bootsessionuuid`, on Linux `/proc/sys/kernel/random/boot_id`, elsewhere none. No
//! process outlives the boot it started in, so a record saved in an earlier boot has lost its
//! host, its terminal and its agent alike. A clock or a boot time proves nothing here: the
//! clock can step.
//!
//! [`SettingsDb::agent_records_lost_pass`] marks lost every starting or living record whose
//! stored boot id is not the boot id read now, with a terminal or without, unless the lock of
//! the record's host is held: a held lock wins, since a second kernel that shares the data
//! root reads another boot id while its agents live. A stored boot id counts only in a boot
//! id's shape and beside the host and lock identity the save stores it with. A record with no
//! such boot id, or a pass whose boot read failed, falls back to the lock: the pass marks such
//! a record lost only when it took the lock of the record's host without waiting, the file it
//! locked has the device and inode the record stored, and the published path still names that
//! file. Anything less proves nothing, and the record is left alone. Within one boot a record
//! with a terminal also needs proof the terminal stopped: a terminal can outlive the app, so the end of the
//! host that saved it says nothing of the agent. Lost changes the state alone; the record
//! keeps its name.
//!
//! [`SettingsDb::agent_record_save_taking_over`] also accepts a proven-gone holder in this boot,
//! with its original host lock free, no live board claim or terminal and no surviving child
//! identity. Only across boots may a lock be missing or its device number change after
//! a remount. A held lock still wins, even with a different boot id.
//! [`SettingsDb::agent_record_name_held_from_an_earlier_boot`] reads the same proof and writes
//! nothing, so a saved start can tell such a record from one it may start as it is.
//!
//! The pass only marks records. It never removes a file or a folder: a gone host's folder
//! stays until a cleanup can prove that what it removes is that host's and nothing else.
//!
//! Lock order, as [`crate::board_claim`] states it for this crate: a host lock is only ever
//! tried, never waited on, and every host lock is taken before the store write transaction
//! opens. The pass's write runs inside the closure the store turn owns, and that closure owns
//! the host locks until the transaction has ended, so a caller that stops waiting cannot free a
//! lock before the commit. A take-over lets its probe's lock go before it writes: a host id is
//! never claimed again, and its write ends only the row it read, still holding the name.
//!
//! Two machines on one shared data folder are out of scope, as they are for the records. Off
//! Unix a host stores no lock identity and the pass proves nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
#[cfg(unix)]
use std::fs::TryLockError;
use std::fs::{File, OpenOptions};
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::agent_records::{
    AgentRecord, AgentState, NewAgentRecord, check_new, parse_short_id, save_in, utc_rfc3339,
};
use crate::board_claim::{LockSeen, hold_names_changing};
use crate::db::{Query as _, TransactionBehavior, Value};
use crate::retry::{begin_with_lock_retry, commit_with_lock_retry};
use crate::{SealDriverError, SettingsDb, SettingsError, ShortId};

const HOST_PREFIX: &str = "host-";
const STAGING_PREFIX: &str = "staging-";
const LOCK_FILE: &str = "lock";

/// The longest host id a claim gives: a pid, a time in nanoseconds and a counter.
const MAX_HOST_ID_LEN: usize = 64;

/// Whether `id` has the shape a claim gives: ASCII digits and `-` only, so it names one
/// folder and never a path.
pub(crate) fn is_host_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_HOST_ID_LEN
        && id.bytes().all(|b| b.is_ascii_digit() || b == b'-')
}

/// The device and inode of a host's lock file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HostLockIdentity {
    /// The device the file is on.
    pub dev: u64,
    /// The file's inode on that device.
    pub ino: u64,
}

impl HostLockIdentity {
    /// Reads the stored `<dev>:<ino>` form; `None` for any other text.
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        let (dev, ino) = raw.split_once(':')?;
        let number = |text: &str| {
            (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
                .then(|| text.parse().ok())
                .flatten()
        };
        Some(Self {
            dev: number(dev)?,
            ino: number(ino)?,
        })
    }
}

impl fmt::Display for HostLockIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.dev, self.ino)
    }
}

/// What a record stores of the host that saved it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentHostMark {
    /// The host's id, as its claim gave it.
    pub id: String,
    /// The device and inode of the lock file the host holds.
    pub lock: HostLockIdentity,
    /// The id of the machine's boot the host ran in; `None` when its claim could not read it.
    pub boot: Option<String>,
}

/// The longest boot id a read gives: both systems give a 36-character UUID.
const MAX_BOOT_ID_LEN: usize = 64;

/// Whether `id` has the shape of a boot id: printable ASCII, no space.
pub(crate) fn is_boot_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_BOOT_ID_LEN && id.bytes().all(|b| b.is_ascii_graphic())
}

/// Reads which boot of the machine runs now. Every process of one boot reads the same id; a
/// later boot reads another.
pub(crate) trait BootIdentity: Send + Sync {
    /// The current boot's id, as the system gives it; `None` when it cannot be read.
    fn current(&self) -> Option<String>;
}

/// The machine's own boot id.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct SystemBoot;

impl BootIdentity for SystemBoot {
    fn current(&self) -> Option<String> {
        read_boot_id()
    }
}

/// The boot id `boot` reads now, when it has the shape of one. Any other text proves nothing.
pub(crate) fn boot_now(boot: &dyn BootIdentity) -> Option<String> {
    boot.current().filter(|id| is_boot_id(id))
}

#[cfg(target_os = "macos")]
fn read_boot_id() -> Option<String> {
    let mut buf = [0u8; 2 * MAX_BOOT_ID_LEN];
    let mut len = buf.len();
    // SAFETY: the name is NUL-terminated, the buffer is live, writable and `len` bytes long,
    // and no new value is given.
    let rc = unsafe {
        libc::sysctlbyname(
            c"kern.bootsessionuuid".as_ptr(),
            buf.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return None;
    }
    let read = buf.get(..len)?;
    let end = read.iter().position(|&b| b == 0).unwrap_or(read.len());
    String::from_utf8(read[..end].to_vec()).ok()
}

#[cfg(target_os = "linux")]
fn read_boot_id() -> Option<String> {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .ok()
        .map(|text| text.trim().to_owned())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn read_boot_id() -> Option<String> {
    None
}

/// A host claim that could not be made.
#[derive(Debug, thiserror::Error)]
pub enum AgentHostError {
    /// A file system step failed.
    #[error("agent host claim: {op} {path:?}: {source}")]
    Io {
        /// The step that failed.
        op: &'static str,
        /// The path it acted on.
        path: PathBuf,
        /// The failure.
        #[source]
        source: io::Error,
    },
    /// Once published, the host's folder held another lock file than the one this host
    /// locked, so no record could prove this host's end.
    #[error("agent host claim: {path:?} is not the file this host locked")]
    NotOurs {
        /// The lock file's path.
        path: PathBuf,
    },
}

fn io_err(op: &'static str, path: &Path) -> impl FnOnce(io::Error) -> AgentHostError + use<> {
    let path = path.to_path_buf();
    move |source| AgentHostError::Io { op, path, source }
}

/// A name no other claim on this machine can hold: pids are unique among live processes, and
/// the counter separates claims one process makes.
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

/// The published folder of the host `id` under `hosts`.
fn host_folder(hosts: &Path, id: &str) -> PathBuf {
    hosts.join(format!("{HOST_PREFIX}{id}"))
}

/// This process's claim as a host of agents, locked for as long as the value lives.
#[derive(Debug)]
pub struct AgentHost {
    id: String,
    identity: Option<HostLockIdentity>,
    boot: Option<String>,
    // Held, never read: closing it is what tells another process this host is gone.
    _lock: File,
}

impl AgentHost {
    /// Claims a fresh, locked host folder under `hosts`, creating `hosts` if needed.
    ///
    /// # Errors
    /// [`AgentHostError::Io`] when a folder or the lock cannot be made;
    /// [`AgentHostError::NotOurs`] when the published folder holds another lock file.
    pub fn claim(hosts: &Path) -> Result<Self, AgentHostError> {
        Self::claim_in_boot(hosts, &SystemBoot)
    }

    /// [`Self::claim`], reading the boot id from `boot`.
    pub(crate) fn claim_in_boot(
        hosts: &Path,
        boot: &dyn BootIdentity,
    ) -> Result<Self, AgentHostError> {
        let boot = boot_now(boot);
        std::fs::create_dir_all(hosts).map_err(io_err("create", hosts))?;
        let id = claim_id();
        let staging = hosts.join(format!("{STAGING_PREFIX}{id}"));
        std::fs::create_dir(&staging).map_err(io_err("create", &staging))?;
        let claimed = publish(hosts, &staging, &id, boot);
        if claimed.is_err() {
            // WHY ignored: a claim that failed leaves nothing of its own behind where it can.
            // What stays is under its staging name, which no pass reads; a folder that was
            // already published is a gone host with no record: nothing proves it, so it stays.
            let _ = std::fs::remove_file(staging.join(LOCK_FILE));
            let _ = std::fs::remove_dir(&staging);
        }
        claimed
    }

    /// The host's id, as its records store it.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// What a record this host saves stores of it; `None` off Unix, where no lock identity
    /// is read.
    #[must_use]
    pub fn mark(&self) -> Option<AgentHostMark> {
        self.identity.map(|lock| AgentHostMark {
            id: self.id.clone(),
            lock,
            boot: self.boot.clone(),
        })
    }
}

/// Makes and locks the lock file in `staging`, reads its identity from the handle, then
/// publishes the folder under its `host-` name.
fn publish(
    hosts: &Path,
    staging: &Path,
    id: &str,
    boot: Option<String>,
) -> Result<AgentHost, AgentHostError> {
    let lock_path = staging.join(LOCK_FILE);
    let lock = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lock_path)
        .map_err(io_err("create", &lock_path))?;
    lock.try_lock().map_err(|e| AgentHostError::Io {
        op: "lock",
        path: lock_path.clone(),
        source: io::Error::from(e),
    })?;
    let identity = held_identity(&lock).map_err(io_err("stat", &lock_path))?;
    let dir = host_folder(hosts, id);
    std::fs::rename(staging, &dir).map_err(io_err("rename", staging))?;
    sync_folder(hosts).map_err(io_err("sync", hosts))?;
    let published = dir.join(LOCK_FILE);
    if named_identity(&published).map_err(io_err("stat", &published))? != identity {
        return Err(AgentHostError::NotOurs { path: published });
    }
    Ok(AgentHost {
        id: id.to_owned(),
        identity,
        boot,
        _lock: lock,
    })
}

/// The rename must survive power loss: a host folder that came back under its staging name
/// would leave its records with no proof at all.
#[cfg(unix)]
fn sync_folder(folder: &Path) -> io::Result<()> {
    File::open(folder).and_then(|d| d.sync_all())
}

/// Off Unix a folder cannot be opened to sync, and nothing is proven from it anyway.
#[cfg(not(unix))]
fn sync_folder(_folder: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn identity_of(meta: &std::fs::Metadata) -> HostLockIdentity {
    use std::os::unix::fs::MetadataExt;
    HostLockIdentity {
        dev: meta.dev(),
        ino: meta.ino(),
    }
}

/// The identity of the file `file` is open on.
#[cfg(unix)]
fn held_identity(file: &File) -> io::Result<Option<HostLockIdentity>> {
    Ok(Some(identity_of(&file.metadata()?)))
}

#[cfg(not(unix))]
fn held_identity(_file: &File) -> io::Result<Option<HostLockIdentity>> {
    Ok(None)
}

/// The identity of the file `path` names now.
#[cfg(unix)]
fn named_identity(path: &Path) -> io::Result<Option<HostLockIdentity>> {
    Ok(Some(identity_of(&std::fs::metadata(path)?)))
}

#[cfg(not(unix))]
fn named_identity(_path: &Path) -> io::Result<Option<HostLockIdentity>> {
    Ok(None)
}

/// A host's claim made at its first use and kept for the host's whole life. A host that never
/// starts an agent never claims, and leaves no folder.
#[derive(Debug)]
pub struct AgentHostSlot {
    hosts: PathBuf,
    claimed: Mutex<Option<Arc<AgentHost>>>,
}

impl AgentHostSlot {
    /// A slot that claims under `hosts`, the data root's agent hosts folder.
    #[must_use]
    pub fn new(hosts: impl Into<PathBuf>) -> Self {
        Self {
            hosts: hosts.into(),
            claimed: Mutex::new(None),
        }
    }

    /// The host's claim, made now when this is its first use. The claim's file system steps
    /// run on the calling thread.
    ///
    /// # Errors
    /// As [`AgentHost::claim`]; a failed claim is tried again at the next use.
    pub fn get_or_claim(&self) -> Result<Arc<AgentHost>, AgentHostError> {
        let mut claimed = self.claimed.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(host) = claimed.as_ref() {
            return Ok(Arc::clone(host));
        }
        let host = Arc::new(AgentHost::claim(&self.hosts)?);
        *claimed = Some(Arc::clone(&host));
        Ok(host)
    }

    /// The claim, when one was made.
    #[must_use]
    pub fn claimed(&self) -> Option<Arc<AgentHost>> {
        self.claimed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// What one lost pass found and did. It names records by short id only.
#[derive(Debug, Default)]
pub struct AgentLostPass {
    /// The records marked lost, by short id in order, however each was proven. A record the
    /// pass read as starting or living that ended before the write is in no list.
    pub marked_lost: Vec<ShortId>,
    /// The records of [`Self::marked_lost`] proven lost by an earlier boot; the others were
    /// proven by their host's free lock.
    pub lost_by_boot: Vec<ShortId>,
    /// Records the pass read as starting or living and could not prove either way, by short
    /// id: one of an earlier boot whose host's lock is held; and, of this boot or of no
    /// stored boot, one without proof its terminal stopped, with no stored host or lock identity, whose host's
    /// folder or lock file is missing, whose lock file is not the one the record stored, or
    /// whose probe failed. Each keeps its state.
    pub unproven: Vec<ShortId>,
    /// Hosts of starting or living records whose lock is held, this process's own included.
    pub hosts_live: usize,
    /// Hosts proven gone, by their free lock or by an earlier boot, that named a starting or
    /// living record.
    pub hosts_gone: usize,
    /// The kind of each file system step that failed; each such host was left alone.
    pub host_errors: Vec<io::ErrorKind>,
}

impl AgentLostPass {
    /// Whether the pass left something a person may need to look at: an unproven record or a
    /// failed step.
    #[must_use]
    pub fn needs_a_look(&self) -> bool {
        !self.unproven.is_empty() || !self.host_errors.is_empty()
    }
}

impl fmt::Display for AgentLostPass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ids = |ids: &[ShortId]| {
            ids.iter()
                .map(ShortId::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        };
        let by_lock: Vec<ShortId> = self
            .marked_lost
            .iter()
            .filter(|id| !self.lost_by_boot.contains(id))
            .cloned()
            .collect();
        write!(
            f,
            "agent records whose host is gone: {} marked lost, by an earlier boot [{}], by a \
             free lock [{}]; {} not proven either way [{}]; hosts: {} live, {} gone",
            self.marked_lost.len(),
            ids(&self.lost_by_boot),
            ids(&by_lock),
            self.unproven.len(),
            ids(&self.unproven),
            self.hosts_live,
            self.hosts_gone,
        )?;
        if !self.host_errors.is_empty() {
            write!(f, "; failed file steps: {:?}", self.host_errors)?;
        }
        Ok(())
    }
}

/// A starting or living record as the pass reads it.
struct OpenRow {
    short_id: ShortId,
    host: Option<String>,
    host_lock: Option<String>,
    host_boot: Option<String>,
    terminal: Option<String>,
}

/// A record saved in an earlier boot: its stored boot id, which the write guards on, and the
/// host whose lock is tried first.
struct EarlierBoot {
    short_id: ShortId,
    boot: String,
    host: String,
}

/// A record whose host may be proven gone: its stored lock identity as text, which the write
/// guards on, and as read.
struct Candidate {
    terminal: Option<String>,
    short_id: ShortId,
    stored: String,
    identity: HostLockIdentity,
}

/// A host proven gone, its lock held, and the records that stored its lock file.
struct GoneHost {
    id: String,
    // While it is open no other pass can prove this host gone.
    lock: File,
    // Where the lock file is published, read again at the write.
    lock_path: PathBuf,
    rows: Vec<Candidate>,
}

/// Whether `path` names, now, the very file `held` is open on. Any doubt is no.
fn still_names(path: &Path, held: &File) -> bool {
    match (held_identity(held), named_identity(path)) {
        (Ok(Some(held)), Ok(Some(named))) => held == named,
        _ => false,
    }
}

/// What a try at a host's lock found.
#[cfg_attr(not(unix), allow(dead_code))]
enum Probe {
    /// Taken without waiting; the identity is the locked file's.
    Taken {
        lock: File,
        identity: HostLockIdentity,
    },
    /// Another open file holds it.
    Held,
    /// Nothing to lock: the folder or its lock file is missing, or this platform proves
    /// nothing.
    Absent,
    /// The path now names a file other than the locked file.
    Replaced,
    /// A step failed.
    Failed(io::ErrorKind),
}

/// Tries the lock at `lock_path` once, never waiting.
#[cfg(unix)]
fn probe(lock_path: &Path) -> Probe {
    let lock = match File::open(lock_path) {
        Ok(lock) => lock,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Probe::Absent,
        Err(e) => return Probe::Failed(e.kind()),
    };
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Probe::Held,
        Err(TryLockError::Error(e)) => return Probe::Failed(e.kind()),
    }
    match lock.metadata() {
        Ok(meta) => Probe::Taken {
            identity: identity_of(&meta),
            lock,
        },
        Err(e) => Probe::Failed(e.kind()),
    }
}

#[cfg(not(unix))]
fn probe(_lock_path: &Path) -> Probe {
    Probe::Absent
}

/// Tries the published lock of the host `id` under `hosts` once, never waiting. The path
/// must still name the locked file: a lock file moved aside and taken there is not the
/// published claim.
fn probe_published(hosts: &Path, id: &str) -> Probe {
    probe_published_with(hosts, id, named_identity)
}

fn probe_published_with(
    hosts: &Path,
    id: &str,
    read_identity: impl FnOnce(&Path) -> io::Result<Option<HostLockIdentity>>,
) -> Probe {
    let path = host_folder(hosts, id).join(LOCK_FILE);
    match probe(&path) {
        Probe::Taken { lock, identity } => match read_identity(&path) {
            Ok(Some(named)) if named == identity => Probe::Taken { lock, identity },
            Ok(Some(_)) => Probe::Replaced,
            Ok(None) => Probe::Absent,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Probe::Absent,
            Err(e) => Probe::Failed(e.kind()),
        },
        other => other,
    }
}

/// The proof that a record is of an earlier boot, as the module states it: the record's stored
/// boot id, in a boot id's shape and beside a host id a claim gives and a lock identity that
/// parses, is not `now`, the boot id read today. Answers the stored boot id and the host whose
/// lock is tried next; `None` proves nothing. No process outlives its boot, so such a record is
/// lost, with a terminal or without, unless its host's lock is found held: a held lock wins,
/// since a second kernel that shares the data root reads another boot id while its agents
/// live. A failed read today, or a record with no stored boot id, proves nothing.
fn earlier_boot<'a>(
    stored: Option<&'a str>,
    now: Option<&str>,
    host: Option<&'a str>,
    lock: Option<&str>,
) -> Option<(&'a str, &'a str)> {
    let (stored, today, host) = (stored?, now?, host?);
    (is_boot_id(stored)
        && stored != today
        && is_host_id(host)
        && lock.and_then(HostLockIdentity::parse).is_some())
    .then_some((stored, host))
}

/// Runs `work` off the async workers. `None` when the runtime dropped it unfinished; a
/// panic inside it goes on as a panic.
async fn blocking<T, F>(work: F) -> Option<T>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    match tokio::task::spawn_blocking(work).await {
        Ok(done) => Some(done),
        Err(join) if join.is_panic() => std::panic::resume_unwind(join.into_panic()),
        Err(_) => None,
    }
}

impl SettingsDb {
    /// Marks lost every starting or living agent record whose host is proven gone. `hosts` is
    /// the data root's agent hosts folder; `own` is this process's own claim, when it has
    /// made one, whose lock is never opened.
    ///
    /// Read first: with no record of an earlier boot or of a gone host, it opens no write
    /// transaction. A record is marked only on a proof the module states, and only its state
    /// changes. Every host lock it takes is held until the write has ended. The pass never
    /// removes a file or a folder: a gone host's folder stays until a cleanup can prove what
    /// it removes.
    ///
    /// # Errors
    /// Contention past the budget, a stored short id that does not parse, or driver failures.
    /// A file system step that fails is counted in [`AgentLostPass::host_errors`] and leaves
    /// its host alone; it never fails the pass.
    pub async fn agent_records_lost_pass(
        &self,
        hosts: &Path,
        own: Option<&AgentHost>,
    ) -> Result<AgentLostPass, SettingsError> {
        self.agent_records_lost_pass_with(hosts, own, &SystemBoot, None, || async {})
            .await
    }

    /// As [`Self::agent_records_lost_pass`], also checking terminals after a restart.
    /// A missing or unreadable listing never counts as proof.
    ///
    /// # Errors
    /// As for [`Self::agent_records_lost_pass`].
    pub async fn agent_records_lost_pass_with_terminals(
        &self,
        hosts: &Path,
        probe: impl AgentLiveness,
    ) -> Result<AgentLostPass, SettingsError> {
        self.agent_records_lost_pass_with(
            hosts,
            None,
            &SystemBoot,
            Some(Box::new(probe)),
            || async {},
        )
        .await
    }

    /// [`Self::agent_records_lost_pass`], reading the current boot id from `boot` and
    /// running `after_probe` once every host was tried and before anything is written, so a
    /// test can hold a pass there.
    pub(crate) async fn agent_records_lost_pass_with<F, Fut>(
        &self,
        hosts: &Path,
        own: Option<&AgentHost>,
        boot: &dyn BootIdentity,
        terminals: Option<Box<dyn AgentLiveness>>,
        after_probe: F,
    ) -> Result<AgentLostPass, SettingsError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = ()>,
    {
        let now = boot_now(boot);
        let own = own.map(|host| host.id().to_owned());
        let mut pass = AgentLostPass::default();
        let mut earlier: Vec<EarlierBoot> = Vec::new();
        let mut by_boot_waiting: BTreeMap<String, Vec<EarlierBoot>> = BTreeMap::new();
        let mut waiting: BTreeMap<String, Vec<Candidate>> = BTreeMap::new();
        let mut own_named = false;
        for row in self.open_agent_rows().await? {
            let OpenRow {
                short_id,
                host,
                host_lock,
                host_boot,
                terminal,
            } = row;
            let identity = host_lock.as_deref().and_then(HostLockIdentity::parse);
            if let Some((stored, host)) = earlier_boot(
                host_boot.as_deref(),
                now.as_deref(),
                host.as_deref(),
                host_lock.as_deref(),
            ) {
                let row = EarlierBoot {
                    short_id,
                    boot: stored.to_owned(),
                    host: host.to_owned(),
                };
                if own.as_deref() == Some(host) {
                    // This process holds that lock.
                    own_named = true;
                    pass.unproven.push(row.short_id);
                } else {
                    by_boot_waiting
                        .entry(row.host.clone())
                        .or_default()
                        .push(row);
                }
                continue;
            }
            let (Some(host), Some(stored), Some(identity)) = (host, host_lock, identity) else {
                pass.unproven.push(short_id);
                continue;
            };
            if !is_host_id(&host)
                || (terminal.is_some()
                    && (terminals.is_none() || now.is_none() || host_boot != now))
            {
                pass.unproven.push(short_id);
                continue;
            }
            if own.as_deref() == Some(host.as_str()) {
                own_named = true;
                continue;
            }
            waiting.entry(host).or_default().push(Candidate {
                terminal,
                short_id,
                stored,
                identity,
            });
        }
        pass.hosts_live += usize::from(own_named);

        let root = hosts.to_path_buf();
        let tried: Vec<String> = waiting
            .keys()
            .chain(by_boot_waiting.keys())
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let sessions: BTreeSet<_> = waiting
            .values()
            .flatten()
            .filter_map(|row| row.terminal.clone())
            .collect();
        let probed = blocking(move || {
            let probes = tried
                .into_iter()
                .map(|id| {
                    let found = probe_published(&root, &id);
                    (id, found)
                })
                .collect::<Vec<_>>();
            let stopped: BTreeSet<_> = sessions
                .into_iter()
                .filter(|session| {
                    !session.trim().is_empty()
                        && terminals.as_ref().is_some_and(|probe| {
                            matches!(probe.terminal_running(session), Ok(false))
                        })
                })
                .collect();
            (probes, stopped)
        })
        .await;
        after_probe().await;

        let mut gone = Vec::new();
        let (probes, stopped) = probed.unwrap_or_else(|| {
            pass.host_errors.push(io::ErrorKind::Other);
            Default::default()
        });
        for (id, found) in probes {
            let rows = waiting.remove(&id).unwrap_or_default();
            let boot_rows = by_boot_waiting.remove(&id).unwrap_or_default();
            if matches!(found, Probe::Held) {
                pass.unproven
                    .extend(boot_rows.into_iter().map(|row| row.short_id));
            } else {
                earlier.extend(boot_rows);
            }
            match found {
                Probe::Held => pass.hosts_live += 1,
                Probe::Absent | Probe::Replaced => pass
                    .unproven
                    .extend(rows.into_iter().map(|row| row.short_id)),
                Probe::Failed(kind) => {
                    pass.host_errors.push(kind);
                    pass.unproven
                        .extend(rows.into_iter().map(|row| row.short_id));
                }
                Probe::Taken { lock, identity } => {
                    // Only the file the record stored proves its host gone: a lock file put
                    // back in its place is free whether its owner lives or not.
                    let (proven, other): (Vec<_>, Vec<_>) = rows.into_iter().partition(|row| {
                        row.identity == identity
                            && row
                                .terminal
                                .as_ref()
                                .is_none_or(|session| stopped.contains(session))
                    });
                    pass.unproven
                        .extend(other.into_iter().map(|row| row.short_id));
                    if !proven.is_empty() {
                        pass.hosts_gone += 1;
                        gone.push(GoneHost {
                            lock_path: host_folder(hosts, &id).join(LOCK_FILE),
                            id,
                            lock,
                            rows: proven,
                        });
                    }
                }
            }
        }

        // Hosts the runtime dropped unprobed prove nothing.
        pass.unproven
            .extend(waiting.into_values().flatten().map(|row| row.short_id));
        pass.unproven.extend(
            by_boot_waiting
                .into_values()
                .flatten()
                .map(|row| row.short_id),
        );

        // A host of an earlier boot is gone, once its lock was not found held.
        let gone_by_lock: BTreeSet<&str> = gone.iter().map(|host| host.id.as_str()).collect();
        pass.hosts_gone += earlier
            .iter()
            .map(|row| row.host.as_str())
            .filter(|host| !gone_by_lock.contains(host))
            .collect::<BTreeSet<_>>()
            .len();

        if !gone.is_empty() || !earlier.is_empty() {
            let (by_boot, by_lock, proven, moved) = self
                .conn()
                .with_conn(move |conn| mark_lost(conn, earlier, gone))
                .await?;
            pass.marked_lost = by_boot.iter().chain(&by_lock).cloned().collect();
            pass.marked_lost.sort();
            pass.lost_by_boot = by_boot;
            for host in moved {
                pass.hosts_gone -= 1;
                pass.unproven
                    .extend(host.rows.into_iter().map(|row| row.short_id));
            }
            // The transaction has ended: the host locks go now.
            drop(proven);
        }
        pass.unproven.sort();
        Ok(pass)
    }

    /// Every starting or living record, as the pass reads it. One plain read: no transaction.
    async fn open_agent_rows(&self) -> Result<Vec<OpenRow>, SettingsError> {
        let rows = self
            .conn()
            .query(
                "SELECT short_id, host, host_lock, host_boot, terminal \
                 FROM agent_records WHERE state IN (?1, ?2) ORDER BY short_id",
                [
                    Value::Text(AgentState::Starting.as_str().to_owned()),
                    Value::Text(AgentState::Living.as_str().to_owned()),
                ],
            )
            .await
            .seal()?;
        rows.map(|row| -> Result<OpenRow, SettingsError> {
            Ok(OpenRow {
                short_id: parse_short_id(&row.get::<String>(0).seal()?, "agent_records")?,
                host: row.get(1).seal()?,
                host_lock: row.get(2).seal()?,
                host_boot: row.get(3).seal()?,
                terminal: row.get(4).seal()?,
            })
        })
        .collect()
    }
}

/// What [`SettingsDb::agent_record_save_taking_over`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameSave {
    /// The record was saved as starting and holds its name.
    Saved {
        /// The record as written.
        record: Box<AgentRecord>,
        /// The short id of the record that held the name and was ended in
        /// the same transaction; `None` when no record was ended.
        took_over_from: Option<ShortId>,
    },
    /// A connected session or a board alias prevents replacement.
    BoardHeld(String),
    /// A board lock could not be checked.
    BoardUnreadable(String),
    /// The proof that the old owner is gone failed. Only safe display text, no paths.
    Held(String),
    /// A record of another agent type holds the name. A name is taken over
    /// only for the type its record had, so nothing was written.
    HeldByAnotherType {
        /// The short id of the record that holds the name.
        holder: ShortId,
        /// The id of that record's agent type.
        holder_type_id: String,
        /// Safe name, if known.
        holder_type: Option<String>,
        /// State and terminal evidence, without the session name.
        details: String,
    },
}

/// Read-only observations for a name holder. Called off the async workers.
pub trait AgentLiveness: Send + Sync + 'static {
    /// The kernel start stamp, or `None` only for a proven missing pid.
    /// # Errors
    /// The process table could not answer.
    fn process_start(&self, pid: i32) -> io::Result<Option<i64>>;
    /// Whether this exact session is listed and still running.
    /// # Errors
    /// The terminal list could not be read.
    fn terminal_running(&self, session: &str) -> io::Result<bool>;
}

/// Exclusive cross-process claim from before a tab save through publication.
/// A crash releases the descriptor; the next claim can clean up its file.
#[derive(Debug)]
pub struct TabHandoff {
    path: PathBuf,
    file: File,
}

impl TabHandoff {
    /// Takes this session's lock without waiting. Both sides use the same file,
    /// even for older records whose opener left no file behind.
    ///
    /// # Errors
    /// Invalid session, busy lock, or an unverifiable file.
    pub fn claim(hosts: &Path, session: &str) -> io::Result<Self> {
        Self::claim_with(hosts, session, |_| {})
    }

    fn claim_with(hosts: &Path, session: &str, after_open: impl FnOnce(&Path)) -> io::Result<Self> {
        if session.is_empty()
            || !session
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        std::fs::create_dir_all(hosts)?;
        let path = hosts.join(format!("handoff-{session}"));
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)?;
        after_open(&path);
        file.try_lock()?;
        if !still_names(&path, &file) {
            return Err(io::Error::other("handoff file changed"));
        }
        Ok(Self { path, file })
    }
}

impl Drop for TabHandoff {
    fn drop(&mut self) {
        // Never unlink a successor's lock. A leftover unlocked file is harmless.
        if still_names(&self.path, &self.file) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// The record that holds a name, as a take-over reads it.
#[derive(Clone)]
struct NameHolder {
    type_name: Option<String>,
    short_id: ShortId,
    type_id: String,
    host: Option<String>,
    host_lock: Option<String>,
    host_boot: Option<String>,
    state: AgentState,
    terminal: Option<String>,
    pid: Option<i64>,
    start: Option<i64>,
    legacy: i64,
}

impl NameHolder {
    fn shown_type(&self) -> Option<&str> {
        self.type_name.as_deref().filter(|name| {
            name.len() <= 100
                && !name.contains(['/', '\\'])
                && !name.chars().any(char::is_control)
                && crate::key_shape::key_like(name).is_none()
        })
    }

    fn details(&self, terminal: &str) -> String {
        let ty = self.shown_type().unwrap_or("unknown");
        format!(
            "record {} (type: {ty}, state: {}, terminal: {terminal})",
            self.short_id,
            self.state.as_str()
        )
    }

    fn terminal_status(
        &self,
        earlier: bool,
        probe: &dyn AgentLiveness,
    ) -> (&'static str, Option<&'static str>) {
        match self.terminal.as_deref() {
            None => ("none", None),
            Some(_) if earlier => ("not running (earlier boot)", None),
            Some(session) if !session.trim().is_empty() => match probe.terminal_running(session) {
                Ok(true) => ("running", Some("terminal still running")),
                Ok(false) => ("not running", None),
                Err(_) => ("unknown", Some("terminal status unreadable")),
            },
            Some(_) => ("unknown", Some("invalid terminal")),
        }
    }

    // A bind since the proof leaves the name held and defeats save_in. No
    // ended record is created: this start never acquired board duties.
    fn undo_unclaimed(
        self,
        tx: &crate::db::Transaction<'_>,
        name: &str,
    ) -> Result<(), SettingsError> {
        tx.run(
            "DELETE FROM agent_records WHERE short_id = ?1 AND holds_name = 1
             AND name = ?2 AND type_id = ?3 AND terminal = ?4 AND state = 'starting'
             AND host IS NULL AND host_lock IS NULL AND host_boot IS NULL
             AND agent_pid IS NULL AND agent_start_time IS NULL",
            vec![
                Value::Text(self.short_id.as_str().to_owned()),
                Value::Text(name.to_owned()),
                Value::Text(self.type_id),
                self.terminal.map_or(Value::Null, Value::Text),
            ],
        )
        .seal()?;
        Ok(())
    }

    fn unclaimed(&self) -> Option<&str> {
        (self.state == AgentState::Starting
            && self.host.is_none()
            && self.host_lock.is_none()
            && self.host_boot.is_none()
            && self.pid.is_none()
            && self.start.is_none())
        .then_some(self.terminal.as_deref())
        .flatten()
    }

    // The refusal uses the same observations as the decision. Never include a probe's
    // raw error: a failed read can name a private path.
    fn check(
        &self,
        hosts: &Path,
        own: bool,
        now: Option<&str>,
        probe: &dyn AgentLiveness,
    ) -> Result<(String, Option<TabHandoff>), String> {
        if let Some(session) = self.unclaimed() {
            // Lock *before* sampling the list: a still-opening tab is invisible.
            let guard = TabHandoff::claim(hosts, session);
            let (terminal, failure) = self.terminal_status(false, probe);
            let details = self.details(terminal);
            let why = match (guard, failure) {
                (Ok(guard), None) => return Ok((details, Some(guard))),
                (Err(_), _) => "handoff lock held or unreadable",
                (_, Some(why)) => why,
            };
            return Err(format!(
                "{details}: a start that never claimed its terminal; no stored identity; {why}"
            ));
        }
        let earlier = earlier_boot(
            self.host_boot.as_deref(),
            now,
            self.host.as_deref(),
            self.host_lock.as_deref(),
        )
        .is_some();
        let (terminal, failure) = self.terminal_status(earlier, probe);
        let details = self.details(terminal);
        let refuse = |why: &str| Err(format!("{details}: {why}"));
        if self.state == AgentState::Ended {
            return refuse("inconsistent ended holder");
        }
        if self.state == AgentState::Starting && self.host.is_none() && self.terminal.is_some() {
            return refuse("a start that never claimed its terminal; no stored identity");
        }
        if let Some(why) = failure {
            return refuse(why);
        }
        if !earlier {
            match (self.pid, self.start) {
                (None, None) if self.legacy == 1 => (),
                (None, None) => return refuse("no stored identity"),
                (Some(pid), Some(start)) if pid > 0 && start >= 0 => {
                    let Ok(pid) = i32::try_from(pid) else {
                        return refuse("invalid process identity");
                    };
                    match probe.process_start(pid) {
                        Ok(None) => (),
                        Ok(Some(stamp)) if stamp == start => return refuse("process alive"),
                        Ok(Some(stamp)) if stamp >= 0 => (),
                        _ => return refuse("process status unreadable"),
                    }
                }
                _ => return refuse("invalid process identity"),
            }
        }
        if !earlier && (now.is_none() || self.host_boot.as_deref() != now) {
            return refuse("boot identity unavailable");
        }
        if own {
            return refuse("host lock held");
        }
        match self.host_proof(hosts, earlier) {
            Ok(()) => Ok((details, None)),
            Err(why) => refuse(why),
        }
    }

    fn host_proof(&self, hosts: &Path, earlier: bool) -> Result<(), &'static str> {
        let Some(host) = self.host.as_deref().filter(|id| is_host_id(id)) else {
            return Err("no host identity");
        };
        let Some(recorded) = self.host_lock.as_deref().and_then(HostLockIdentity::parse) else {
            return Err("no host lock identity");
        };
        match probe_published(hosts, host) {
            Probe::Taken { identity, .. }
                if recorded == identity || (earlier && recorded.ino == identity.ino) =>
            {
                Ok(())
            }
            Probe::Absent if earlier => Ok(()),
            Probe::Held => Err("host lock held"),
            Probe::Failed(_) => Err("host lock unreadable"),
            Probe::Absent => Err("host lock missing"),
            Probe::Taken { .. } | Probe::Replaced => Err("host lock replaced"),
        }
    }
}

impl SettingsDb {
    /// Saves `agent`, ending a proven-gone holder of the same type in the same transaction.
    /// A never-claimed tab is undone instead, under its handoff lock and only
    /// with proof its terminal is not running. For a bound holder in this boot
    /// a free, matching host lock is necessary even for a lost holder.
    /// It must have no running terminal and either a proven-gone child or a legacy row
    /// without an identity. A reboot proves child and terminal gone. The board admission
    /// lock protects all spellings through commit.
    ///
    /// # Errors
    /// As [`Self::agent_record_save`]. A holder of another agent type is no error:
    /// [`NameSave::HeldByAnotherType`].
    pub async fn agent_record_save_taking_over(
        &self,
        agent: &NewAgentRecord,
        dirs: &hylla_config::DataDirs,
        probe: impl AgentLiveness,
    ) -> Result<NameSave, SettingsError> {
        self.agent_record_save_taking_over_with(
            agent,
            dirs.agent_hosts().path.as_std_path(),
            dirs.board_sessions().path.into_std_path_buf(),
            probe,
            &SystemBoot,
            || async {},
        )
        .await
    }

    /// [`Self::agent_record_save_taking_over`], reading the current boot id from `boot` and
    /// running `after_probe` once the holder's lock was tried and before anything is written,
    /// so a test can hold a save there.
    pub(crate) async fn agent_record_save_taking_over_with<F, Fut>(
        &self,
        agent: &NewAgentRecord,
        hosts: &Path,
        sessions: PathBuf,
        probe: impl AgentLiveness,
        boot: &dyn BootIdentity,
        after_probe: F,
    ) -> Result<NameSave, SettingsError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = ()>,
    {
        check_new(agent)?;
        let started_at = utc_rfc3339(agent.started_at)?;
        let now = boot_now(boot);
        let probe = Arc::new(probe);
        let ends = self.name_holder(&agent.name).await?;
        let mut details = String::new();
        let mut handoff = None;
        if let Some(holder) = ends.as_ref() {
            let own = agent
                .host
                .as_ref()
                .is_some_and(|host| Some(&host.id) == holder.host.as_ref());
            let hosts = hosts.to_owned();
            let checked = holder.clone();
            let probe = Arc::clone(&probe);
            let result =
                blocking(move || checked.check(&hosts, own, now.as_deref(), &*probe)).await;
            after_probe().await;
            let proof = result.unwrap_or_else(|| {
                Err(format!("{}: probe unavailable", holder.details("unknown")))
            });
            if holder.type_id != agent.type_id {
                let details = proof.map(|(details, _)| details).unwrap_or_else(|why| why);
                return Ok(NameSave::HeldByAnotherType {
                    holder: holder.short_id.clone(),
                    holder_type_id: holder.type_id.clone(),
                    holder_type: holder.shown_type().map(str::to_owned),
                    details,
                });
            }
            (details, handoff) = match proof {
                Ok(proof) => proof,
                Err(why) => return Ok(NameSave::Held(why)),
            };
        } else {
            after_probe().await;
        }
        // Hold admission through the write, not merely while sampling the locks. A serve
        // must not bind between a free observation and the irreversible end.
        let admission = if ends.is_some() {
            let guard = match blocking(move || hold_names_changing(&sessions)).await {
                Some(Ok(guard)) => guard,
                Some(Err(error)) => {
                    let why = match &error {
                        crate::board_claim::BoardNameClaimError::Io { source, .. } => {
                            format!("{error} ({:?})", source.kind())
                        }
                        _ => error.to_string(),
                    };
                    return Ok(NameSave::BoardUnreadable(format!("{why}; {details}")));
                }
                None => {
                    return Ok(NameSave::BoardUnreadable(format!(
                        "admission cancelled; {details}"
                    )));
                }
            };
            let names = crate::BoardNames::new(self.board_aliases().await?, Vec::new())
                .all_names_of(&agent.name);
            if names.first() != Some(&agent.name) {
                return Ok(NameSave::BoardHeld(details));
            }
            let held = details.clone();
            let checked = blocking(move || {
                for name in names {
                    match guard.seen(&name) {
                        LockSeen::Free => (),
                        LockSeen::Held => return Err(NameSave::BoardHeld(held)),
                        LockSeen::Unknown(why) => {
                            return Err(NameSave::BoardUnreadable(format!("{why}; {held}")));
                        }
                    }
                }
                Ok(guard)
            })
            .await;
            match checked {
                Some(Ok(guard)) => Some(guard),
                Some(Err(reason)) => return Ok(reason),
                None => {
                    return Ok(NameSave::BoardUnreadable(format!(
                        "lock check cancelled; {details}"
                    )));
                }
            }
        } else {
            None
        };
        let requested = agent.name.clone();
        let agent = agent.clone();
        let saved = self
            .conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                let handoff_guard = handoff;
                let took_over_from = match ends {
                    Some(holder) if handoff_guard.is_some() => {
                        holder.undo_unclaimed(&tx, &agent.name)?;
                        None
                    }
                    Some(holder) => {
                        let short_id = holder.short_id;
                        let changed = tx.run(
                            "UPDATE agent_records SET state = 'ended', ended_at = ?2, holds_name = 0
                             WHERE short_id = ?1 AND holds_name = 1 AND name = ?3 AND type_id = ?4
                             AND state = ?5 AND host = ?6 AND host_lock = ?7 AND host_boot = ?8
                             AND terminal IS ?9 AND agent_pid IS ?10 AND agent_start_time IS ?11
                             AND legacy_process_record = ?12",
                            vec![
                                Value::Text(short_id.as_str().to_owned()),
                                Value::Text(started_at.clone()),
                                Value::Text(agent.name.clone()),
                                Value::Text(holder.type_id),
                                Value::Text(holder.state.as_str().to_owned()),
                                holder.host.map_or(Value::Null, Value::Text),
                                holder.host_lock.map_or(Value::Null, Value::Text),
                                holder.host_boot.map_or(Value::Null, Value::Text),
                                holder.terminal.map_or(Value::Null, Value::Text),
                                holder.pid.map_or(Value::Null, Value::Integer),
                                holder.start.map_or(Value::Null, Value::Integer),
                                Value::Integer(holder.legacy),
                            ],
                        ).seal()?;
                        (changed == 1).then_some(short_id)
                    }
                    None => None,
                };
                let record = Box::new(save_in(&tx, &agent, started_at)?);
                if let Some(guard) = &admission
                    && let Err(error) = guard.check()
                {
                    return Ok(NameSave::BoardUnreadable(format!(
                        "could not check {}: {error} ({:?}); {details}",
                        guard.dir().display(),
                        error.kind()
                    )));
                }
                commit_with_lock_retry(tx)?;
                Ok(NameSave::Saved {
                    record,
                    took_over_from,
                })
            })
            .await;
        // A concurrent winner or an alias can block the insert even after the proof.
        // The transaction has rolled back. Explain the current holder, never retry the write.
        if matches!(
            saved,
            Err(SettingsError::AgentRecordTaken { field: "name", .. })
        ) {
            let names = crate::BoardNames::new(self.board_aliases().await?, Vec::new());
            for spelling in names.all_names_of(&requested) {
                if let Some(holder) = self.name_holder(&spelling).await? {
                    let reason = if spelling == requested {
                        "holder changed during launch"
                    } else {
                        "board alias held"
                    };
                    let info =
                        blocking(move || holder.details(holder.terminal_status(false, &*probe).0))
                            .await;
                    if let Some(info) = info {
                        return Ok(NameSave::Held(format!("{info}: {reason}")));
                    }
                    break;
                }
            }
        }
        saved
    }

    /// The short id of an earlier-boot holder with a free host lock. This is a candidate
    /// for a saved launch, not permission to replace it. `None` without that proof.
    /// It only reads: the lock it tries is let go before it answers, and nothing is written, so
    /// the save that takes the name over proves it again.
    ///
    /// # Errors
    /// The read of the holder fails.
    pub async fn agent_record_name_held_from_an_earlier_boot(
        &self,
        name: &str,
        hosts: &Path,
    ) -> Result<Option<ShortId>, SettingsError> {
        self.agent_record_name_held_from_an_earlier_boot_with(name, hosts, &SystemBoot)
            .await
    }

    /// [`Self::agent_record_name_held_from_an_earlier_boot`], reading the current boot id from
    /// `boot`.
    pub(crate) async fn agent_record_name_held_from_an_earlier_boot_with(
        &self,
        name: &str,
        hosts: &Path,
        boot: &dyn BootIdentity,
    ) -> Result<Option<ShortId>, SettingsError> {
        let now = boot_now(boot);
        let Some(holder) = self.name_holder(name).await? else {
            return Ok(None);
        };
        if earlier_boot(
            holder.host_boot.as_deref(),
            now.as_deref(),
            holder.host.as_deref(),
            holder.host_lock.as_deref(),
        )
        .is_none()
        {
            return Ok(None);
        }
        let hosts = hosts.to_owned();
        Ok(blocking(move || {
            holder
                .host_proof(&hosts, true)
                .ok()
                .map(|()| holder.short_id)
        })
        .await
        .flatten())
    }

    /// The record that holds exactly `name`, as a take-over reads it. One plain read: no
    /// transaction.
    async fn name_holder(&self, name: &str) -> Result<Option<NameHolder>, SettingsError> {
        let mut rows = self
            .conn()
            .query(
                "SELECT short_id, type_id, host, host_lock, host_boot, state, terminal, \
                 agent_pid, agent_start_time, legacy_process_record, (SELECT name FROM agent_types WHERE uuid = agent_records.type_id) FROM agent_records \
                 WHERE name = ?1 AND holds_name = 1",
                [Value::Text(name.to_owned())],
            )
            .await
            .seal()?;
        let Some(row) = rows.next() else {
            return Ok(None);
        };
        let id = row.get::<String>(0).seal()?;
        Ok(Some(NameHolder {
            short_id: parse_short_id(&id, "agent_records")?,
            type_id: row.get(1).seal()?,
            host: row.get(2).seal()?,
            host_lock: row.get(3).seal()?,
            host_boot: row.get(4).seal()?,
            state: AgentState::parse(&row.get::<String>(5).seal()?, &id)?,
            terminal: row.get(6).seal()?,
            pid: row.get(7).seal()?,
            start: row.get(8).seal()?,
            legacy: row.get(9).seal()?,
            type_name: row.get(10).seal()?,
        }))
    }
}

/// Marks lost, in one immediate transaction, each record of an earlier boot and each record of
/// each gone host that still stands as the pass read it. Answers the records marked by boot
/// and by lock, and hands the hosts back with their locks still held: first those written,
/// then those whose published path no longer names the held lock file, which are not written
/// and prove nothing. On any failure the transaction rolls back before the hosts, and their
/// locks, are dropped.
#[expect(
    clippy::type_complexity,
    reason = "four plain lists, read once by the one caller"
)]
fn mark_lost(
    conn: &rusqlite::Connection,
    earlier: Vec<EarlierBoot>,
    gone: Vec<GoneHost>,
) -> Result<(Vec<ShortId>, Vec<ShortId>, Vec<GoneHost>, Vec<GoneHost>), SettingsError> {
    let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
    let mut by_boot = Vec::new();
    for row in &earlier {
        // A short id is never given twice, so the id, the stored boot and an open state name
        // the very row the pass read.
        let changed = tx
            .run(
                "UPDATE agent_records SET state = ?3 \
                 WHERE short_id = ?1 AND host_boot = ?2 AND state IN (?4, ?5)",
                vec![
                    Value::Text(row.short_id.as_str().to_owned()),
                    Value::Text(row.boot.clone()),
                    Value::Text(AgentState::Lost.as_str().to_owned()),
                    Value::Text(AgentState::Starting.as_str().to_owned()),
                    Value::Text(AgentState::Living.as_str().to_owned()),
                ],
            )
            .seal()?;
        if changed == 1 {
            by_boot.push(row.short_id.clone());
        }
    }
    let mut marked = Vec::new();
    let (mut proven, mut moved) = (Vec::new(), Vec::new());
    for host in gone {
        // The probe's path check is old by now. The write is what counts, so the path is read
        // again here, inside the transaction that writes.
        if !still_names(&host.lock_path, &host.lock) {
            moved.push(host);
            continue;
        }
        for row in &host.rows {
            let changed = tx
                .run(
                    "UPDATE agent_records SET state = ?4 \
                     WHERE short_id = ?1 AND host = ?2 AND host_lock = ?3 \
                       AND state IN (?5, ?6) AND terminal IS ?7",
                    vec![
                        Value::Text(row.short_id.as_str().to_owned()),
                        Value::Text(host.id.clone()),
                        Value::Text(row.stored.clone()),
                        Value::Text(AgentState::Lost.as_str().to_owned()),
                        Value::Text(AgentState::Starting.as_str().to_owned()),
                        Value::Text(AgentState::Living.as_str().to_owned()),
                        row.terminal.clone().map_or(Value::Null, Value::Text),
                    ],
                )
                .seal()?;
            if changed == 1 {
                marked.push(row.short_id.clone());
            }
        }
        proven.push(host);
    }
    commit_with_lock_retry(tx)?;
    Ok((by_boot, marked, proven, moved))
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::io::{BufRead as _, BufReader, Read as _};
    use std::os::unix::fs::PermissionsExt as _;
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use camino::Utf8PathBuf;
    use time::OffsetDateTime;

    use super::*;
    use crate::NewAgentRecord;
    use crate::board_claim::testing::store_with_type;

    /// A starting record `short_id` named `name` that stores `host`, with a terminal when one
    /// is given.
    fn new_record(
        type_id: &str,
        short_id: &ShortId,
        name: &str,
        host: Option<AgentHostMark>,
        terminal: Option<&str>,
    ) -> NewAgentRecord {
        NewAgentRecord {
            short_id: short_id.clone(),
            name: name.to_owned(),
            type_id: type_id.to_owned(),
            terminal: terminal.map(str::to_owned),
            start_folder: Utf8PathBuf::from(format!("/agents/{short_id}")),
            hylla_made_start_folder: true,
            working_folder: None,
            started_at: OffsetDateTime::from_unix_timestamp(1_800_000_000).expect("a time"),
            host,
        }
    }

    /// Saves [`new_record`] and answers its short id.
    async fn save(
        db: &SettingsDb,
        type_id: &str,
        short_id: &str,
        name: &str,
        host: Option<AgentHostMark>,
        terminal: Option<&str>,
    ) -> ShortId {
        let short_id = ShortId::parse(short_id).expect("a short id");
        db.agent_record_save(&new_record(type_id, &short_id, name, host, terminal))
            .await
            .expect("saved");
        short_id
    }

    /// A second record of `name`, under the fresh short id `short_id`, is refused because
    /// `name` is still held.
    async fn assert_name_held(db: &SettingsDb, type_id: &str, short_id: &str, name: &str) {
        let short_id = ShortId::parse(short_id).expect("a short id");
        match db
            .agent_record_save(&new_record(type_id, &short_id, name, None, None))
            .await
        {
            Err(SettingsError::AgentRecordTaken {
                field: "name",
                value,
            }) => assert_eq!(value, name),
            Err(other) => panic!("{name}: expected the name taken, got {other:?}"),
            Ok(_) => panic!("{name}: a second record of a held name was saved"),
        }
    }

    /// The stored state, `holds_name` and `ended_at` of `short_id`, as stored.
    async fn stored(db: &SettingsDb, short_id: &ShortId) -> (String, i64, Option<String>) {
        let mut rows = db
            .conn()
            .query(
                "SELECT state, holds_name, ended_at FROM agent_records WHERE short_id = ?1",
                [Value::Text(short_id.as_str().to_owned())],
            )
            .await
            .expect("read");
        let row = rows.next().expect("the record");
        (
            row.get(0).expect("state"),
            row.get(1).expect("holds_name"),
            row.get(2).expect("ended_at"),
        )
    }

    fn starting() -> (String, i64, Option<String>) {
        ("starting".to_owned(), 1, None)
    }

    fn lost() -> (String, i64, Option<String>) {
        ("lost".to_owned(), 1, None)
    }

    fn mark(host: &AgentHost) -> Option<AgentHostMark> {
        Some(host.mark().expect("a unix claim reads its identity"))
    }

    /// A boot read that answers what it holds.
    struct Boot(Option<&'static str>);

    impl BootIdentity for Boot {
        fn current(&self) -> Option<String> {
            self.0.map(str::to_owned)
        }
    }

    /// The boot the tests run in.
    const NOW: Boot = Boot(Some("11111111-aaaa-4bbb-8ccc-000000000001"));

    /// A boot before it.
    const EARLIER: Boot = Boot(Some("11111111-aaaa-4bbb-8ccc-000000000000"));

    /// A pass reading the boot id from `boot`.
    async fn pass_in(db: &SettingsDb, hosts: &Path, boot: &Boot) -> AgentLostPass {
        db.agent_records_lost_pass_with(hosts, None, boot, None, || async {})
            .await
            .expect("pass")
    }

    /// A record whose host lives in this process is never marked, starting or living, and
    /// the host's folder stays. Fails when the pass marks without trying the lock.
    #[tokio::test]
    async fn a_live_hosts_records_are_never_marked() {
        let (db, type_id) = store_with_type().await;
        let hosts = tempfile::tempdir().expect("tempdir");
        let host = AgentHost::claim(hosts.path()).expect("claim");
        let first = save(&db, &type_id, "aaaaaa", "builder-1", mark(&host), None).await;
        let second = save(&db, &type_id, "bbbbbb", "builder-2", mark(&host), None).await;
        db.agent_record_mark_living(&second).await.expect("living");

        let pass = db
            .agent_records_lost_pass(hosts.path(), None)
            .await
            .expect("pass");
        assert!(pass.marked_lost.is_empty(), "{pass}");
        assert!(pass.unproven.is_empty(), "{pass}");
        assert_eq!((pass.hosts_live, pass.hosts_gone), (1, 0), "{pass}");
        assert_eq!(stored(&db, &first).await, starting());
        assert_eq!(stored(&db, &second).await.0, "living");
        assert!(host_folder(hosts.path(), host.id()).is_dir());

        let own = db
            .agent_records_lost_pass(hosts.path(), Some(&host))
            .await
            .expect("pass under its own claim");
        assert!(own.marked_lost.is_empty(), "{own}");
        assert_eq!(own.hosts_live, 1, "its own host counts as live: {own}");
    }

    /// Once its host is gone, a starting and a living record are marked lost: only the state
    /// moves, the name stays held, so a second record of that name is still refused, and no end
    /// time is written. An ended record of the same host is untouched, the host's folder and its
    /// lock file stay, and a second pass marks nothing. Fails when the pass frees the name,
    /// sets an end, or removes the gone host's folder.
    #[tokio::test]
    async fn a_gone_hosts_records_are_marked_lost_and_keep_their_names() {
        let (db, type_id) = store_with_type().await;
        let hosts = tempfile::tempdir().expect("tempdir");
        let host = AgentHost::claim(hosts.path()).expect("claim");
        let folder = host_folder(hosts.path(), host.id());
        let first = save(&db, &type_id, "aaaaaa", "builder-1", mark(&host), None).await;
        let second = save(&db, &type_id, "bbbbbb", "builder-2", mark(&host), None).await;
        db.agent_record_mark_living(&second).await.expect("living");
        let ended = save(&db, &type_id, "cccccc", "builder-3", mark(&host), None).await;
        db.agent_record_mark_living(&ended).await.expect("living");
        db.agent_record_mark_ended(&ended, OffsetDateTime::now_utc())
            .await
            .expect("ended");
        let ended_before = stored(&db, &ended).await;
        drop(host);

        let pass = db
            .agent_records_lost_pass(hosts.path(), None)
            .await
            .expect("pass");
        assert_eq!(
            pass.marked_lost,
            vec![first.clone(), second.clone()],
            "{pass}"
        );
        assert!(pass.unproven.is_empty(), "{pass}");
        assert_eq!(pass.hosts_gone, 1, "{pass}");
        assert_eq!(stored(&db, &first).await, lost());
        assert_eq!(stored(&db, &second).await, lost());
        assert_eq!(stored(&db, &ended).await, ended_before);
        assert!(
            folder.join(LOCK_FILE).is_file(),
            "the pass removed the gone host's folder"
        );
        assert_name_held(&db, &type_id, "dddddd", "builder-2").await;

        let again = db
            .agent_records_lost_pass(hosts.path(), None)
            .await
            .expect("second pass");
        assert!(again.marked_lost.is_empty(), "{again}");
        assert_eq!(again.hosts_gone, 0, "{again}");
    }

    /// The probe distinguishes a path on another device from a missing path, even if the inodes match.
    #[test]
    fn a_different_device_during_the_probe_is_not_a_missing_path() {
        let hosts = tempfile::tempdir().expect("tempdir");
        let host = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("claim");
        let id = host.id().to_owned();
        drop(host);
        let found = probe_published_with(hosts.path(), &id, |path| {
            named_identity(path).map(|identity| {
                identity.map(|mut lock| {
                    lock.dev ^= 1;
                    lock
                })
            })
        });
        assert!(matches!(found, Probe::Replaced));
    }

    /// Each case alone leaves its record starting and counts it unproven: no stored host, a
    /// missing host folder, a missing lock file, a lock file put back in its place with no
    /// live owner, a record with a terminal, and a stored identity that does not parse. Each
    /// runs for a record of this boot and for a record with no stored boot. Fails when a
    /// missing folder or lock file reads as a gone host, when the pass compares the locked file
    /// with the path instead of the stored identity, when it marks a record with a terminal,
    /// or when a missing boot id reads as an earlier boot.
    #[tokio::test]
    async fn without_a_proof_nothing_is_marked() {
        #[derive(Clone, Copy, Debug)]
        enum Case {
            NoHost,
            MissingFolder,
            MissingLockFile,
            ReplacedLockFile,
            SameInodeOtherDevice,
            Terminal,
            UnreadableIdentity,
        }
        for this_boot in [true, false] {
            for case in [
                Case::NoHost,
                Case::MissingFolder,
                Case::MissingLockFile,
                Case::ReplacedLockFile,
                Case::SameInodeOtherDevice,
                Case::Terminal,
                Case::UnreadableIdentity,
            ] {
                let (db, type_id) = store_with_type().await;
                let hosts = tempfile::tempdir().expect("tempdir");
                let host = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("claim");
                let folder = host_folder(hosts.path(), host.id());
                let stamp = mark(&host).map(|m| AgentHostMark {
                    boot: m.boot.filter(|_| this_boot),
                    ..m
                });
                let (saved, terminal) = match case {
                    Case::NoHost => (None, None),
                    Case::SameInodeOtherDevice => (
                        stamp.map(|mut m| {
                            m.lock.dev ^= 1;
                            m
                        }),
                        None,
                    ),
                    Case::Terminal => (stamp, Some("term-1")),
                    _ => (stamp, None),
                };
                let id = save(&db, &type_id, "aaaaaa", "builder-1", saved, terminal).await;
                // An open handle keeps the first leaf's inode from being given to its
                // replacement; it takes no lock.
                let _first_leaf = matches!(case, Case::ReplacedLockFile)
                    .then(|| File::open(folder.join(LOCK_FILE)).expect("open the first leaf"));
                drop(host);
                match case {
                    Case::MissingFolder => std::fs::remove_dir_all(&folder).expect("remove"),
                    Case::MissingLockFile => {
                        std::fs::remove_file(folder.join(LOCK_FILE)).expect("remove");
                    }
                    Case::ReplacedLockFile => {
                        std::fs::remove_file(folder.join(LOCK_FILE)).expect("remove");
                        File::create(folder.join(LOCK_FILE)).expect("put back");
                    }
                    Case::UnreadableIdentity => {
                        db.conn()
                            .execute(
                                "UPDATE agent_records SET host_lock = 'seven' \
                                 WHERE short_id = 'aaaaaa'",
                                (),
                            )
                            .await
                            .expect("written around the store");
                    }
                    Case::NoHost | Case::Terminal | Case::SameInodeOtherDevice => {}
                }

                let pass = pass_in(&db, hosts.path(), &NOW).await;
                let why = format!("{case:?}, this boot {this_boot}: {pass}");
                assert!(pass.marked_lost.is_empty(), "{why}");
                assert_eq!(pass.unproven, vec![id.clone()], "{why}");
                assert_eq!(stored(&db, &id).await, starting(), "{why}");
                if matches!(case, Case::ReplacedLockFile | Case::Terminal) {
                    assert!(
                        folder.join(LOCK_FILE).exists(),
                        "{why}: the pass removed a lock file"
                    );
                }
            }
        }
    }

    /// A record saved in an earlier boot is marked lost, with a terminal and without, unless
    /// its host's lock is held: free, its folder gone, its lock file gone, or its lock file
    /// another than the one it stored, the earlier boot proves it lost. Only the state moves,
    /// the name stays held, no end time is written, the report names it as proven by boot and
    /// counts its host gone, and nothing on disk is removed. A held lock leaves it living and
    /// unproven: a second kernel that shares the data root reads another boot id while its
    /// agent lives. Fails when the boot proof skips a record with a terminal, or marks a
    /// record whose host's lock is held.
    #[tokio::test]
    async fn an_earlier_boot_marks_lost_unless_the_lock_is_held() {
        #[derive(Clone, Copy, Debug)]
        enum Lock {
            Held,
            Free,
            FolderMissing,
            FileMissing,
            OtherIdentity,
        }
        for terminal in [None, Some("term-1")] {
            for lock in [
                Lock::Held,
                Lock::Free,
                Lock::FolderMissing,
                Lock::FileMissing,
                Lock::OtherIdentity,
            ] {
                let (db, type_id) = store_with_type().await;
                let hosts = tempfile::tempdir().expect("tempdir");
                let host = AgentHost::claim_in_boot(hosts.path(), &EARLIER).expect("claim");
                let folder = host_folder(hosts.path(), host.id());
                let mut saved = mark(&host).expect("a mark");
                assert_eq!(
                    saved.boot.as_deref(),
                    EARLIER.0,
                    "the claim stores its boot"
                );
                if matches!(lock, Lock::OtherIdentity) {
                    saved.lock.ino += 1;
                }
                let id = save(&db, &type_id, "aaaaaa", "builder-1", Some(saved), terminal).await;
                db.agent_record_mark_living(&id).await.expect("living");
                let kept = matches!(lock, Lock::Held).then_some(host);
                match lock {
                    Lock::FolderMissing => std::fs::remove_dir_all(&folder).expect("remove"),
                    Lock::FileMissing => {
                        std::fs::remove_file(folder.join(LOCK_FILE)).expect("remove");
                    }
                    Lock::Held | Lock::Free | Lock::OtherIdentity => {}
                }

                let pass = pass_in(&db, hosts.path(), &NOW).await;
                let why = format!("{lock:?}, terminal {terminal:?}: {pass}");
                if matches!(lock, Lock::Held) {
                    assert!(pass.marked_lost.is_empty(), "{why}");
                    assert!(pass.lost_by_boot.is_empty(), "{why}");
                    assert_eq!(pass.unproven, vec![id.clone()], "{why}");
                    assert_eq!((pass.hosts_live, pass.hosts_gone), (1, 0), "{why}");
                    assert_eq!(stored(&db, &id).await.0, "living", "{why}");
                } else {
                    assert_eq!(pass.marked_lost, vec![id.clone()], "{why}");
                    assert_eq!(pass.lost_by_boot, vec![id.clone()], "{why}");
                    assert!(pass.unproven.is_empty(), "{why}");
                    assert_eq!((pass.hosts_live, pass.hosts_gone), (0, 1), "{why}");
                    assert_eq!(stored(&db, &id).await, lost(), "{why}");
                }
                assert_name_held(&db, &type_id, "bbbbbb", "builder-1").await;
                if matches!(lock, Lock::Held | Lock::Free | Lock::OtherIdentity) {
                    assert!(
                        folder.join(LOCK_FILE).is_file(),
                        "{why}: a file was removed"
                    );
                }
                drop(kept);
            }
        }
    }

    /// A stored boot id proves an earlier boot only in a boot id's shape and beside a host the
    /// save would store: a boot id of another shape leaves the record to its host's lock, and
    /// a boot id beside no host, beside a lock identity that does not parse, or beside a host
    /// id no claim gives leaves it unproven. Each row is written around the store, which
    /// refuses all of them. Fails when any stored text other than a boot id is taken for an
    /// earlier boot.
    #[tokio::test]
    async fn a_boot_id_proves_only_in_its_shape_beside_a_host() {
        let too_long = format!("UPDATE agent_records SET host_boot = '{}'", "a".repeat(65));
        for (corrupt, by_lock) in [
            ("UPDATE agent_records SET host_boot = 'two words'", true),
            (too_long.as_str(), true),
            ("UPDATE agent_records SET host_boot = ''", true),
            (
                "UPDATE agent_records SET host = NULL, host_lock = NULL",
                false,
            ),
            ("UPDATE agent_records SET host_lock = 'seven'", false),
            ("UPDATE agent_records SET host = '../elsewhere'", false),
        ] {
            let (db, type_id) = store_with_type().await;
            let hosts = tempfile::tempdir().expect("tempdir");
            let host = AgentHost::claim_in_boot(hosts.path(), &EARLIER).expect("claim");
            let id = save(&db, &type_id, "aaaaaa", "builder-1", mark(&host), None).await;
            drop(host);
            db.conn()
                .execute(corrupt, ())
                .await
                .expect("written around the store");

            let pass = pass_in(&db, hosts.path(), &NOW).await;
            let why = format!("{corrupt}: {pass}");
            assert!(pass.lost_by_boot.is_empty(), "{why}");
            if by_lock {
                assert_eq!(pass.marked_lost, vec![id.clone()], "{why}");
                assert!(pass.unproven.is_empty(), "{why}");
                assert_eq!(stored(&db, &id).await, lost(), "{why}");
            } else {
                assert!(pass.marked_lost.is_empty(), "{why}");
                assert_eq!(pass.unproven, vec![id.clone()], "{why}");
                assert_eq!(stored(&db, &id).await, starting(), "{why}");
            }
        }
    }

    /// With the boot read today, a stored boot that matches, no stored boot, a failed read and
    /// a read of no boot id's shape all leave the lock as the only proof: two boot ids that
    /// differ are needed to prove an earlier boot. A live host's record stays, a gone host's
    /// record is marked by its lock, and a gone host's record with a terminal stays unproven.
    /// Fails when a failed read, or a record with no boot, is taken for an earlier boot.
    #[tokio::test]
    async fn without_two_boot_ids_that_differ_the_lock_decides() {
        for (stored_boot, now) in [
            (NOW.0, NOW),
            (None, NOW),
            (EARLIER.0, Boot(None)),
            (EARLIER.0, Boot(Some("two words"))),
            (None, Boot(None)),
        ] {
            let (db, type_id) = store_with_type().await;
            let hosts = tempfile::tempdir().expect("tempdir");
            let with_boot = |host: &AgentHost| {
                mark(host).map(|m| AgentHostMark {
                    boot: stored_boot.map(str::to_owned),
                    ..m
                })
            };
            let live = AgentHost::claim(hosts.path()).expect("claim");
            let gone = AgentHost::claim(hosts.path()).expect("claim");
            let kept = save(&db, &type_id, "aaaaaa", "builder-1", with_boot(&live), None).await;
            let marked = save(&db, &type_id, "bbbbbb", "builder-2", with_boot(&gone), None).await;
            let held = save(
                &db,
                &type_id,
                "cccccc",
                "builder-3",
                with_boot(&gone),
                Some("term-1"),
            )
            .await;
            drop(gone);

            let pass = pass_in(&db, hosts.path(), &now).await;
            let why = format!("stored {stored_boot:?}, read {:?}: {pass}", now.0);
            assert_eq!(pass.marked_lost, vec![marked.clone()], "{why}");
            assert!(pass.lost_by_boot.is_empty(), "{why}");
            assert_eq!(pass.unproven, vec![held.clone()], "{why}");
            assert_eq!((pass.hosts_live, pass.hosts_gone), (1, 1), "{why}");
            assert_eq!(stored(&db, &kept).await, starting(), "{why}");
            assert_eq!(stored(&db, &marked).await, lost(), "{why}");
            assert_eq!(stored(&db, &held).await, starting(), "{why}");
            drop(live);
        }
    }

    /// One pass marks a record of an earlier boot and a record of a gone host of this boot,
    /// its report names how each was proven, and it counts each host gone once. A record of an
    /// earlier boot that ends after the read and before the write is not marked, and is in no
    /// list. Fails when the report mixes the two proofs, when the boot write ignores the state
    /// the pass read, or when a host gone by boot is not counted.
    #[tokio::test]
    async fn the_report_names_how_each_was_proven() {
        let (db, type_id) = store_with_type().await;
        let hosts = tempfile::tempdir().expect("tempdir");
        let earlier = AgentHost::claim_in_boot(hosts.path(), &EARLIER).expect("claim");
        let by_boot = save(&db, &type_id, "aaaaaa", "builder-1", mark(&earlier), None).await;
        let ends = save(&db, &type_id, "cccccc", "builder-3", mark(&earlier), None).await;
        db.agent_record_mark_living(&ends).await.expect("living");
        drop(earlier);
        let gone = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("claim");
        let by_lock = save(&db, &type_id, "bbbbbb", "builder-2", mark(&gone), None).await;
        drop(gone);

        let (db_ref, ends_ref) = (&db, &ends);
        let pass = db
            .agent_records_lost_pass_with(hosts.path(), None, &NOW, None, || async move {
                db_ref
                    .agent_record_mark_ended(ends_ref, OffsetDateTime::now_utc())
                    .await
                    .expect("ended");
            })
            .await
            .expect("pass");
        assert_eq!(
            pass.marked_lost,
            vec![by_boot.clone(), by_lock.clone()],
            "{pass}"
        );
        assert_eq!(pass.lost_by_boot, vec![by_boot.clone()], "{pass}");
        assert!(
            pass.unproven.is_empty(),
            "an ended record is not open: {pass}"
        );
        assert_eq!((pass.hosts_live, pass.hosts_gone), (0, 2), "{pass}");
        let report = pass.to_string();
        assert!(
            report.contains("by an earlier boot [aaaaaa], by a free lock [bbbbbb]"),
            "{report}"
        );
        assert_eq!(stored(&db, &ends).await.0, "ended");
    }

    /// The real boot read gives a boot id, the same one twice, and a claim stores it. Fails
    /// when the read of this system's boot id is broken.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn the_system_boot_id_reads_the_same_twice() {
        let first = boot_now(&SystemBoot).expect("a boot id");
        assert_eq!(boot_now(&SystemBoot), Some(first.clone()));
        let hosts = tempfile::tempdir().expect("tempdir");
        let host = AgentHost::claim(hosts.path()).expect("claim");
        assert_eq!(host.mark().expect("a mark").boot, Some(first));
    }

    /// A lock file replaced after the pass probed it and before it writes proves nothing any
    /// more: the record stays starting, the host is not counted gone, and the replacement and
    /// its folder stay. Fails when the write trusts the path check the probe made, or when the
    /// pass removes the folder.
    #[tokio::test]
    async fn a_leaf_replaced_after_the_probe_stops_the_write() {
        let (db, type_id) = store_with_type().await;
        let hosts = tempfile::tempdir().expect("tempdir");
        let host = AgentHost::claim(hosts.path()).expect("claim");
        let leaf = host_folder(hosts.path(), host.id()).join(LOCK_FILE);
        let id = save(&db, &type_id, "aaaaaa", "builder-1", mark(&host), None).await;
        drop(host);
        let replaced = leaf.clone();
        let pass = db
            .agent_records_lost_pass_with(
                hosts.path(),
                None,
                &SystemBoot,
                None,
                move || async move {
                    std::fs::remove_file(&replaced).expect("remove the probed leaf");
                    File::create(&replaced).expect("put another in its place");
                },
            )
            .await
            .expect("pass");
        assert!(pass.marked_lost.is_empty(), "{pass}");
        assert_eq!(pass.unproven, vec![id.clone()], "{pass}");
        assert_eq!(pass.hosts_gone, 0, "{pass}");
        assert_eq!(stored(&db, &id).await, starting());
        assert!(leaf.is_file(), "the pass removed the lock file");
    }

    /// Two passes racing over one gone host mark each record once: the first holds the
    /// host's lock from its probe to its commit, so the second finds it held. Fails when a
    /// pass lets the lock go before its write.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn two_racing_passes_mark_each_record_once() {
        let (db, type_id) = store_with_type().await;
        let hosts = tempfile::tempdir().expect("tempdir");
        let host = AgentHost::claim(hosts.path()).expect("claim");
        let id = save(&db, &type_id, "aaaaaa", "builder-1", mark(&host), None).await;
        drop(host);

        let (probed_tx, probed_rx) = tokio::sync::oneshot::channel();
        let (go_tx, go_rx) = tokio::sync::oneshot::channel::<()>();
        let first = db.agent_records_lost_pass_with(
            hosts.path(),
            None,
            &SystemBoot,
            None,
            move || async move {
                probed_tx.send(()).expect("the second pass waits");
                go_rx.await.expect("the second pass lets this one go");
            },
        );
        let second = async {
            probed_rx.await.expect("the first pass probed");
            let pass = db
                .agent_records_lost_pass(hosts.path(), None)
                .await
                .expect("second pass");
            go_tx.send(()).expect("the first pass waits");
            pass
        };
        let (first, second) = tokio::join!(first, second);
        let first = first.expect("first pass");
        assert_eq!(first.marked_lost, vec![id.clone()], "{first}");
        assert!(second.marked_lost.is_empty(), "{second}");
        assert_eq!(
            second.hosts_live, 1,
            "the first pass held the lock: {second}"
        );
        assert_eq!(stored(&db, &id).await, lost());
    }

    /// Records saved after the pass read the records stay starting: one under a new host,
    /// and one more under the gone host itself, while the gone host's first record is
    /// marked. Both hosts' folders stay. Fails when the write is keyed on the host rather than
    /// on the rows the pass read.
    #[tokio::test]
    async fn a_start_after_the_read_keeps_its_record() {
        let (db, type_id) = store_with_type().await;
        let hosts = tempfile::tempdir().expect("tempdir");
        let gone = AgentHost::claim(hosts.path()).expect("claim");
        let gone_mark = mark(&gone);
        let gone_folder = host_folder(hosts.path(), gone.id());
        let old = save(
            &db,
            &type_id,
            "aaaaaa",
            "builder-1",
            gone_mark.clone(),
            None,
        )
        .await;
        drop(gone);

        let late: Arc<Mutex<Option<(AgentHost, ShortId, ShortId)>>> = Arc::default();
        let slot = Arc::clone(&late);
        let (db_ref, type_ref, hosts_ref) = (&db, type_id.as_str(), hosts.path());
        let gone_ref = &gone_mark;
        let pass = db
            .agent_records_lost_pass_with(hosts.path(), None, &SystemBoot, None, || async move {
                let host = AgentHost::claim(hosts_ref).expect("a late claim");
                let id = save(db_ref, type_ref, "bbbbbb", "builder-2", mark(&host), None).await;
                let again = save(
                    db_ref,
                    type_ref,
                    "cccccc",
                    "builder-3",
                    gone_ref.clone(),
                    None,
                )
                .await;
                *slot.lock().expect("slot") = Some((host, id, again));
            })
            .await
            .expect("pass");
        assert_eq!(pass.marked_lost, vec![old.clone()], "{pass}");
        let (host, id, again) = late
            .lock()
            .expect("slot")
            .take()
            .expect("the late start ran");
        assert_eq!(stored(&db, &id).await, starting());
        assert_eq!(stored(&db, &again).await, starting());
        assert!(host_folder(hosts.path(), host.id()).is_dir());
        assert!(gone_folder.is_dir(), "the pass removed a folder");
    }

    /// The pass removes nothing on disk: the folder and lock file of a gone host whose record
    /// it marks, of a gone host no record names, of a live host, and a staging folder with an
    /// unheld lock file all stay. Fails when the pass unlinks a lock file or removes a folder.
    #[tokio::test]
    async fn the_pass_removes_nothing_on_disk() {
        let (db, type_id) = store_with_type().await;
        let hosts = tempfile::tempdir().expect("tempdir");
        let marked = AgentHost::claim(hosts.path()).expect("claim");
        let marked_folder = host_folder(hosts.path(), marked.id());
        let id = save(&db, &type_id, "aaaaaa", "builder-1", mark(&marked), None).await;
        drop(marked);
        let unnamed = AgentHost::claim(hosts.path()).expect("claim");
        let unnamed_folder = host_folder(hosts.path(), unnamed.id());
        drop(unnamed);
        let live = AgentHost::claim(hosts.path()).expect("claim");
        let live_folder = host_folder(hosts.path(), live.id());
        let staging = hosts.path().join(format!("{STAGING_PREFIX}1-2-3"));
        std::fs::create_dir(&staging).expect("staging");
        File::create(staging.join(LOCK_FILE)).expect("an unheld staging lock");

        let pass = db
            .agent_records_lost_pass(hosts.path(), None)
            .await
            .expect("pass");
        assert_eq!(pass.marked_lost, vec![id], "{pass}");
        for folder in [&marked_folder, &unnamed_folder, &live_folder, &staging] {
            assert!(
                folder.join(LOCK_FILE).is_file(),
                "the pass removed {folder:?} or its lock file"
            );
        }
    }

    /// The pass on a missing hosts folder reads, finds nothing and writes nothing.
    #[tokio::test]
    async fn no_hosts_folder_is_no_work() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let hosts = tempfile::tempdir().expect("tempdir");
        let pass = db
            .agent_records_lost_pass(&hosts.path().join("absent"), None)
            .await
            .expect("pass");
        assert!(!pass.needs_a_look(), "{pass}");
    }

    /// Every table but the two of agent records, every row and column, to show a take-over
    /// writes nothing else: the board's queue, its names and every other row keyed by a name.
    async fn other_tables(db: &SettingsDb) -> Vec<(String, Vec<Vec<Value>>)> {
        let names: Vec<String> = db
            .conn()
            .query(
                "SELECT name FROM sqlite_master WHERE type = 'table' \
                 AND name NOT LIKE 'sqlite_%' \
                 AND name NOT IN ('agent_records', 'agent_short_ids_given') ORDER BY name",
                (),
            )
            .await
            .expect("the tables")
            .map(|row| row.get::<String>(0).expect("a name"))
            .collect();
        let mut out = Vec::new();
        for name in names {
            let rows = db
                .conn()
                .query(&format!("SELECT * FROM \"{name}\""), ())
                .await
                .expect("the rows")
                .map(|row| {
                    (0..row.column_count())
                        .map(|index| row.get::<Value>(index).expect("a cell"))
                        .collect()
                })
                .collect();
            out.push((name, rows));
        }
        out
    }

    /// Every agent record and every given short id, as stored.
    async fn record_tables(db: &SettingsDb) -> Vec<Vec<Value>> {
        let mut out = Vec::new();
        for sql in [
            "SELECT * FROM agent_records ORDER BY short_id",
            "SELECT * FROM agent_short_ids_given ORDER BY short_id",
        ] {
            out.extend(
                db.conn()
                    .query(sql, ())
                    .await
                    .expect("the rows")
                    .map(|row| {
                        (0..row.column_count())
                            .map(|index| row.get::<Value>(index).expect("a cell"))
                            .collect::<Vec<_>>()
                    }),
            );
        }
        out
    }

    /// A launch's save of `name` under the short id `short_id`, of `type_id`, by a host of
    /// this boot.
    fn launch_record(type_id: &str, short_id: &str, name: &str, own: &AgentHost) -> NewAgentRecord {
        NewAgentRecord {
            started_at: OffsetDateTime::from_unix_timestamp(1_800_000_500).expect("a time"),
            ..new_record(
                type_id,
                &ShortId::parse(short_id).expect("a short id"),
                name,
                mark(own),
                None,
            )
        }
    }

    #[derive(Clone, Copy, Default)]
    struct Observed {
        process: Option<i64>,
        unreadable: bool,
        terminal: Option<bool>,
    }

    impl AgentLiveness for Observed {
        fn process_start(&self, pid: i32) -> io::Result<Option<i64>> {
            assert_eq!(pid, 42);
            if self.unreadable {
                Err(io::Error::other("no process data"))
            } else {
                Ok(self.process)
            }
        }

        fn terminal_running(&self, session: &str) -> io::Result<bool> {
            assert_eq!(session, "session-448");
            self.terminal
                .ok_or_else(|| io::Error::other("no session list"))
        }
    }

    /// Red: skip every same-boot terminal, even with a free host and a proven end.
    #[tokio::test]
    async fn restart_repairs_only_gone_terminals_of_gone_hosts() {
        for (running, held, expected) in [
            (Some(false), false, AgentState::Lost),
            (Some(true), false, AgentState::Living),
            (None, false, AgentState::Living),
            (Some(false), true, AgentState::Living),
        ] {
            let (db, ty) = store_with_type().await;
            let hosts = tempfile::tempdir().expect("hosts");
            let host = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("claim");
            let id = save(
                &db,
                &ty,
                "aaaaaa",
                "orch1",
                mark(&host),
                Some("session-448"),
            )
            .await;
            db.agent_record_bind_child(&id, Some((42, 123)))
                .await
                .expect("living");
            let _kept = held.then_some(host);
            let evidence = Observed {
                terminal: running,
                ..Observed::default()
            };
            let pass = db
                .agent_records_lost_pass_with(
                    hosts.path(),
                    None,
                    &NOW,
                    Some(Box::new(evidence)),
                    || async {},
                )
                .await
                .expect("restart");
            assert_eq!(
                pass.marked_lost.contains(&id),
                expected == AgentState::Lost,
                "{pass}"
            );
            let row = db.agent_record_get(&id).await.expect("read").expect("kept");
            assert_eq!(row.state, expected);
            assert!(row.holds_name);
        }
    }

    async fn upgraded(db: &SettingsDb) {
        db.conn()
            .execute("UPDATE agent_records SET legacy_process_record = 1", ())
            .await
            .expect("upgraded row");
    }

    async fn lost_new_record(
        saved_boot: &Boot,
        child: Option<(i64, i64)>,
        terminal: Option<&str>,
        evidence: Observed,
        replace: bool,
    ) {
        let (db, ty) = store_with_type().await;
        let hosts = tempfile::tempdir().expect("hosts");
        let host = AgentHost::claim_in_boot(hosts.path(), saved_boot).expect("host");
        let old = save(&db, &ty, "aaaaaa", "orch1", mark(&host), terminal).await;
        db.agent_record_bind_child(&old, child)
            .await
            .expect("living");
        drop(host);
        assert_eq!(pass_in(&db, hosts.path(), &NOW).await.marked_lost.len(), 1);
        let own = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("own");
        let new = launch_record(&ty, "bbbbbb", "orch1", &own);
        let saved = db
            .agent_record_save_taking_over_with(
                &new,
                hosts.path(),
                hosts.path().join("sessions"),
                evidence,
                &NOW,
                || async {},
            )
            .await;
        if replace {
            assert!(
                matches!(&saved, Ok(NameSave::Saved { took_over_from: Some(id), .. }) if id == &old),
                "{saved:?}"
            );
        } else {
            assert!(matches!(saved, Ok(NameSave::Held(_))), "{saved:?}");
        }
        let prior = db
            .agent_record_get(&old)
            .await
            .expect("read")
            .expect("kept");
        assert_eq!(prior.holds_name, !replace);
    }

    /// Red: let the unique-index refusal lose the holder under another spelling.
    #[tokio::test]
    async fn a_held_alias_reports_the_record_without_replacing_it() {
        let (db, ty) = store_with_type().await;
        db.setting_set(
            crate::BOARD_ALIASES_KEY,
            &serde_json::json!({"aliases": {"old": "current"}}),
        )
        .await
        .expect("alias");
        let hosts = tempfile::tempdir().expect("hosts");
        let old = save(&db, &ty, "aaaaaa", "current", None, None).await;
        let host = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("claim");
        let saved = db
            .agent_record_save_taking_over_with(
                &launch_record(&ty, "bbbbbb", "old", &host),
                hosts.path(),
                hosts.path().join("sessions"),
                Observed::default(),
                &NOW,
                || async {},
            )
            .await;
        assert!(
            matches!(&saved, Ok(NameSave::Held(why)) if why.contains("aaaaaa") && why.contains("alias")),
            "{saved:?}"
        );
        assert!(
            db.agent_record_get(&old)
                .await
                .expect("read")
                .expect("kept")
                .holds_name
        );
    }

    #[test]
    fn a_handoff_replaced_before_lock_cannot_prove_ownership() {
        let hosts = tempfile::tempdir().expect("hosts");
        let result = TabHandoff::claim_with(hosts.path(), "desktop-7", |path| {
            std::fs::remove_file(path).expect("unlink original");
            File::create_new(path).expect("replacement");
        });
        assert_eq!(
            result.expect_err("stale lock").to_string(),
            "handoff file changed"
        );
    }

    #[test]
    fn dropping_a_handoff_leaves_its_successors_lock_in_place() {
        let hosts = tempfile::tempdir().expect("hosts");
        let old = TabHandoff::claim(hosts.path(), "desktop-7").expect("old");
        std::fs::remove_file(&old.path).expect("unlink original");
        let successor = TabHandoff::claim(hosts.path(), "desktop-7").expect("new");
        drop(old);
        let busy = TabHandoff::claim(hosts.path(), "desktop-7").expect_err("still held");
        assert_eq!(busy.kind(), io::ErrorKind::WouldBlock);
        drop(successor);
        TabHandoff::claim(hosts.path(), "desktop-7").expect("now free");
    }

    #[tokio::test]
    async fn a_missed_exit_releases_an_unclaimed_start_without_an_end_notice() {
        let (db, ty) = store_with_type().await;
        let hosts = tempfile::tempdir().expect("hosts");
        let old = save(&db, &ty, "aaaaaa", "orch1", None, Some("session-448")).await;
        let own = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("new host");
        let answer = db
            .agent_record_save_taking_over_with(
                &launch_record(&ty, "bbbbbb", "orch1", &own),
                hosts.path(),
                hosts.path().join("sessions"),
                Observed {
                    terminal: Some(false),
                    ..Observed::default()
                },
                &NOW,
                || async {},
            )
            .await
            .expect("save");
        assert!(
            matches!(
                &answer,
                NameSave::Saved {
                    took_over_from: None,
                    ..
                }
            ),
            "{answer:?}"
        );
        assert!(db.agent_record_get(&old).await.expect("read").is_none());
        assert!(db.agent_record_bind_host(&old, &own).await.is_err());
        assert_eq!(
            db.agent_record_holding_name("orch1")
                .await
                .expect("read")
                .expect("new holder")
                .agent
                .short_id
                .as_str(),
            "bbbbbb"
        );
    }

    #[tokio::test]
    async fn an_unreadable_list_keeps_an_unclaimed_start_even_with_the_handoff_free() {
        let (db, ty) = store_with_type().await;
        let hosts = tempfile::tempdir().expect("hosts");
        save(&db, &ty, "aaaaaa", "orch1", None, Some("session-448")).await;
        let own = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("new host");
        let answer = db
            .agent_record_save_taking_over_with(
                &launch_record(&ty, "bbbbbb", "orch1", &own),
                hosts.path(),
                hosts.path().join("sessions"),
                Observed::default(),
                &NOW,
                || async {},
            )
            .await
            .expect("proof");
        assert!(
            matches!(&answer, NameSave::Held(words) if words.contains("terminal: unknown") && words.contains("terminal status unreadable")),
            "{answer:?}"
        );
    }

    #[tokio::test]
    async fn a_host_bound_after_the_absence_proof_keeps_the_start() {
        let (db, ty) = store_with_type().await;
        let hosts = tempfile::tempdir().expect("hosts");
        let old = save(&db, &ty, "aaaaaa", "orch1", None, Some("session-448")).await;
        let own = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("new host");
        let winner = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("winner");
        let answer = db
            .agent_record_save_taking_over_with(
                &launch_record(&ty, "bbbbbb", "orch1", &own),
                hosts.path(),
                hosts.path().join("sessions"),
                Observed {
                    terminal: Some(false),
                    ..Observed::default()
                },
                &NOW,
                || async {
                    db.agent_record_bind_host(&old, &winner)
                        .await
                        .expect("bind");
                },
            )
            .await
            .expect("proof");
        assert!(
            matches!(&answer, NameSave::Held(words) if words.contains("holder changed")),
            "{answer:?}"
        );
        assert_eq!(
            db.agent_record_holding_name("orch1")
                .await
                .expect("read")
                .expect("held")
                .agent
                .short_id,
            old
        );
    }

    #[tokio::test]
    async fn a_hidden_opening_tab_is_not_proof_that_a_start_is_dead() {
        for bound in [false, true] {
            let (db, ty) = store_with_type().await;
            let hosts = tempfile::tempdir().expect("hosts");
            let host = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("host");
            let _opening = TabHandoff::claim(hosts.path(), "session-448").expect("opening");
            let old = save(
                &db,
                &ty,
                "aaaaaa",
                "orch1",
                if bound { mark(&host) } else { None },
                Some("session-448"),
            )
            .await;
            drop(host);
            let own = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("new host");
            let answer = db
                .agent_record_save_taking_over_with(
                    &launch_record(&ty, "bbbbbb", "orch1", &own),
                    hosts.path(),
                    hosts.path().join("sessions"),
                    Observed {
                        terminal: Some(false),
                        ..Observed::default()
                    },
                    &NOW,
                    || async {},
                )
                .await
                .expect("proof");
            let NameSave::Held(words) = answer else {
                panic!("{answer:?}")
            };
            for part in [
                "aaaaaa",
                "starting",
                "terminal: not running",
                "no stored identity",
            ] {
                assert!(words.contains(part), "{words}");
            }
            assert_eq!(
                words.contains("never claimed its terminal"),
                !bound,
                "{words}"
            );
            assert_eq!(
                db.agent_record_holding_name("orch1")
                    .await
                    .expect("read")
                    .expect("held")
                    .agent
                    .short_id,
                old
            );
        }
    }

    /// Red: require Lost even though neither the terminal nor its child survived.
    #[tokio::test]
    async fn a_dead_living_holder_frees_the_name_before_the_lost_pass() {
        for (starting, legacy, child, running, replace) in [
            (false, false, Some((42, 123)), Some(false), true),
            (false, true, None, Some(false), true),
            (false, false, None, Some(false), false),
            (true, false, None, Some(false), false),
            (false, false, Some((42, 123)), Some(true), false),
            (false, false, Some((42, 123)), None, false),
        ] {
            let (db, ty) = store_with_type().await;
            let hosts = tempfile::tempdir().expect("hosts");
            let host = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("host");
            let old = save(
                &db,
                &ty,
                "aaaaaa",
                "orch1",
                mark(&host),
                Some("session-448"),
            )
            .await;
            if !starting {
                db.agent_record_bind_child(&old, child)
                    .await
                    .expect("living");
            }
            if legacy {
                upgraded(&db).await;
            }
            drop(host);
            let own = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("own");
            let new = launch_record(&ty, "bbbbbb", "orch1", &own);
            let saved = db
                .agent_record_save_taking_over_with(
                    &new,
                    hosts.path(),
                    hosts.path().join("sessions"),
                    Observed {
                        terminal: running,
                        ..Observed::default()
                    },
                    &NOW,
                    || async {},
                )
                .await;
            assert_eq!(
                matches!(&saved, Ok(NameSave::Saved { took_over_from: Some(id), .. }) if id == &old),
                replace,
                "{saved:?}"
            );
            let prior = db
                .agent_record_get(&old)
                .await
                .expect("read")
                .expect("kept");
            assert_eq!(prior.holds_name, !replace);
            assert_eq!(
                prior.state,
                if replace {
                    AgentState::Ended
                } else if starting {
                    AgentState::Starting
                } else {
                    AgentState::Living
                }
            );
        }
    }

    /// Red: accept every missing identity instead of checking the legacy mark.
    #[tokio::test]
    async fn lost_orch_same_boot_failed_capture_keeps_the_name() {
        lost_new_record(&NOW, None, None, Observed::default(), false).await;
    }

    /// Red: compare the old child stamp with a pid from the new boot.
    #[tokio::test]
    async fn lost_orch_different_boot_proves_the_child_gone() {
        lost_new_record(
            &EARLIER,
            Some((42, 123)),
            None,
            Observed {
                process: Some(123),
                ..Observed::default()
            },
            true,
        )
        .await;
    }

    /// Red: require a free session string even across boots.
    #[tokio::test]
    async fn lost_orch_different_boot_ignores_a_reused_terminal() {
        lost_new_record(
            &EARLIER,
            None,
            Some("session-448"),
            Observed {
                terminal: Some(true),
                ..Observed::default()
            },
            true,
        )
        .await;
    }

    /// Red: read the terminal list before checking the boot.
    #[tokio::test]
    async fn lost_orch_different_boot_needs_no_running_daemon() {
        lost_new_record(
            &EARLIER,
            None,
            Some("session-448"),
            Observed::default(),
            true,
        )
        .await;
    }

    /// Red: refuse every holder whose boot matches today’s.
    #[tokio::test]
    async fn lost_orch_legacy_without_identity_frees_its_name() {
        let (db, builder) = store_with_type().await;
        let mut orch = db
            .agent_type_get(&builder)
            .await
            .expect("read type")
            .expect("builder")
            .declaration;
        orch.name = "orch".to_owned();
        let ty = db
            .agent_type_upsert(None, &orch.stated())
            .await
            .expect("orch")
            .id;
        let hosts = tempfile::tempdir().expect("hosts");
        let host = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("host");
        // A shell-typed launch in a terminal stores no session string.
        let old = save(&db, &ty, "aaaaaa", "orch1", mark(&host), None).await;
        db.agent_record_mark_living(&old).await.expect("living");
        upgraded(&db).await;
        drop(host);
        assert_eq!(pass_in(&db, hosts.path(), &NOW).await.marked_lost.len(), 1);
        let own = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("own");
        let new = launch_record(&ty, "bbbbbb", "orch1", &own);
        let saved = db
            .agent_record_save_taking_over_with(
                &new,
                hosts.path(),
                hosts.path().join("sessions"),
                Observed::default(),
                &NOW,
                || async {},
            )
            .await
            .expect("lost orch is replaced");
        assert!(matches!(saved, NameSave::Saved { took_over_from: Some(id), .. } if id == old));
        assert_eq!(
            db.agent_record_holding_name("orch1")
                .await
                .expect("read holder")
                .expect("holder")
                .agent
                .short_id,
            new.short_id
        );
    }

    /// Red: treat a held board lock as free before the save.
    #[tokio::test]
    async fn lost_orch_board_lock_preserves_the_old_record() {
        let (db, ty) = store_with_type().await;
        let hosts = tempfile::tempdir().expect("hosts");
        let sessions = hosts.path().join("sessions");
        let host = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("host");
        let old = save(&db, &ty, "aaaaaa", "orch1", mark(&host), None).await;
        db.agent_record_mark_living(&old).await.expect("living");
        upgraded(&db).await;
        drop(host);
        assert_eq!(pass_in(&db, hosts.path(), &NOW).await.marked_lost.len(), 1);
        let own = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("own");
        let new = launch_record(&ty, "bbbbbb", "orch1", &own);
        let _claim = crate::claim_board_name(&sessions, "orch1").expect("board lock");
        let saved = db
            .agent_record_save_taking_over_with(
                &new,
                hosts.path(),
                hosts.path().join("sessions"),
                Observed::default(),
                &NOW,
                || async {},
            )
            .await;
        assert!(matches!(
            saved.expect("board check"),
            NameSave::BoardHeld(_)
        ));
        assert_eq!(
            db.agent_record_holding_name("orch1")
                .await
                .expect("read")
                .expect("holder")
                .agent
                .short_id,
            old
        );
    }

    /// Red: accept an unreadable terminal list or ignore a matching child stamp.
    #[tokio::test]
    async fn lost_orch_evidence() {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum Case {
            Legacy,
            LegacyBoardHeld,
            AliasHeld,
            LegacyChildAlive,
            BoardUnreadable,
            OtherType,
            HostHeld,
            HostUnreadable,
            HostReplaced,
            HostMissing,
            BootUnreadable,
            TerminalRunning,
            TerminalGone,
            TerminalEnded,
            TerminalUnreadable,
            ChildAlive,
            ChildGone,
            PidReused,
            ProcessUnreadable,
        }
        use Case::*;
        for (case, allowed) in [
            (Legacy, true),
            (LegacyBoardHeld, false),
            (AliasHeld, false),
            (LegacyChildAlive, false),
            (BoardUnreadable, false),
            (OtherType, false),
            (HostHeld, false),
            (HostUnreadable, false),
            (HostReplaced, false),
            (HostMissing, false),
            (BootUnreadable, false),
            (TerminalRunning, false),
            (TerminalGone, true),
            (TerminalEnded, true),
            (TerminalUnreadable, false),
            (ChildAlive, false),
            (ChildGone, true),
            (PidReused, true),
            (ProcessUnreadable, false),
        ] {
            let (db, ty) = store_with_type().await;
            let hosts = tempfile::tempdir().expect("hosts");
            let sessions = hosts.path().join("sessions");
            if case == AliasHeld {
                db.setting_set(
                    crate::BOARD_ALIASES_KEY,
                    &serde_json::json!({"aliases": {"other": "orch1"}}),
                )
                .await
                .expect("alias");
            }
            let _alias = (case == AliasHeld)
                .then(|| crate::claim_board_name(&sessions, "other").expect("alias lock"));
            let host = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("host");
            let lock = host_folder(hosts.path(), host.id()).join(LOCK_FILE);
            let terminal = matches!(
                case,
                TerminalRunning | TerminalGone | TerminalEnded | TerminalUnreadable
            )
            .then_some("session-448");
            let old = save(&db, &ty, "aaaaaa", "orch1", mark(&host), terminal).await;
            let child = matches!(
                case,
                LegacyChildAlive | ChildAlive | ChildGone | PidReused | ProcessUnreadable
            )
            .then_some((42, 123));
            db.agent_record_bind_child(&old, child)
                .await
                .expect("living");
            drop(host);
            // The pass skips named terminals within a boot. Simulate a different boot at
            // the pass only, so the launch below must still check the session string.
            assert_eq!(
                pass_in(&db, hosts.path(), &EARLIER).await.marked_lost.len(),
                1
            );
            let lost = db
                .agent_record_get(&old)
                .await
                .expect("read")
                .expect("holder");
            assert_eq!(lost.state, AgentState::Lost);
            assert_eq!(lost.agent.host.expect("host").boot.as_deref(), NOW.0);
            assert_eq!(lost.agent.terminal.as_deref(), terminal);
            if child.is_none() || case == LegacyChildAlive {
                upgraded(&db).await;
            }
            let _held = (case == HostHeld).then(|| {
                let file = File::open(&lock).expect("lock");
                file.try_lock().expect("held");
                file
            });
            if case == HostReplaced {
                let other = lock.with_extension("other");
                std::fs::write(&other, b"").expect("different file");
                std::fs::rename(other, &lock).expect("replace");
            }
            if case == HostMissing {
                std::fs::remove_file(&lock).expect("missing fixture lock");
            }
            if case == HostUnreadable {
                std::fs::remove_file(&lock).expect("remove fixture lock");
                std::os::unix::fs::symlink(&lock, &lock).expect("loop");
            }
            let _claim = (case == LegacyBoardHeld)
                .then(|| crate::claim_board_name(&sessions, "orch1").expect("board lock"));
            if case == BoardUnreadable {
                std::fs::create_dir_all(sessions.join("orch1.lock")).expect("not a lock file");
            }
            let evidence = Observed {
                process: match case {
                    ChildAlive | LegacyChildAlive => Some(123),
                    PidReused => Some(456),
                    _ => None,
                },
                unreadable: case == ProcessUnreadable,
                terminal: match case {
                    TerminalRunning => Some(true),
                    TerminalGone | TerminalEnded => Some(false),
                    _ => None,
                },
            };
            let today = match case {
                BootUnreadable => &Boot(None),
                _ => &NOW,
            };
            let own = AgentHost::claim_in_boot(hosts.path(), today).expect("own");
            let mut new = launch_record(&ty, "bbbbbb", "orch1", &own);
            if case == OtherType {
                let mut other = db
                    .agent_type_get(&ty)
                    .await
                    .expect("read")
                    .expect("type")
                    .declaration;
                other.name = "planner".to_owned();
                new.type_id = db
                    .agent_type_upsert(None, &other.stated())
                    .await
                    .expect("other type")
                    .id;
            }
            let saved = db
                .agent_record_save_taking_over_with(
                    &new,
                    hosts.path(),
                    sessions,
                    evidence,
                    today,
                    || async {},
                )
                .await;
            assert_eq!(
                matches!(&saved, Ok(NameSave::Saved { took_over_from: Some(id), .. }) if id == &old),
                allowed,
                "{case:?}: {saved:?}"
            );
            if let Some(reason) = match case {
                TerminalRunning => Some("terminal still running"),
                TerminalUnreadable => Some("terminal status unreadable"),
                ChildAlive | LegacyChildAlive => Some("process alive"),
                ProcessUnreadable => Some("process status unreadable"),
                HostHeld => Some("host lock held"),
                _ => None,
            } {
                assert!(
                    matches!(&saved, Ok(NameSave::Held(why)) if why.contains(reason) && why.contains("aaaaaa") && why.contains("state: lost")),
                    "{case:?}: {saved:?}"
                );
            }
            if case == AliasHeld {
                assert!(matches!(&saved, Ok(NameSave::BoardHeld(_))));
            }
            if case == BoardUnreadable {
                assert!(matches!(&saved, Ok(NameSave::BoardUnreadable(_))));
            }
            if case == OtherType {
                assert!(
                    matches!(saved, Ok(NameSave::HeldByAnotherType {holder_type_id, ..}) if holder_type_id == ty)
                );
            }
            let prior = db
                .agent_record_get(&old)
                .await
                .expect("read")
                .expect("kept");
            assert_eq!(
                prior.state,
                if allowed {
                    AgentState::Ended
                } else {
                    AgentState::Lost
                },
                "{case:?}"
            );
            assert_eq!(prior.holds_name, !allowed, "{case:?}");
        }
    }

    /// Red: omit both child identity predicates from the guarded update.
    #[tokio::test]
    async fn lost_orch_changed_after_probe_is_not_ended() {
        let (db, ty) = store_with_type().await;
        let hosts = tempfile::tempdir().expect("hosts");
        let host = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("host");
        let old = save(&db, &ty, "aaaaaa", "orch1", mark(&host), None).await;
        db.agent_record_mark_living(&old).await.expect("living");
        upgraded(&db).await;
        drop(host);
        assert_eq!(pass_in(&db, hosts.path(), &NOW).await.marked_lost.len(), 1);
        let own = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("own");
        let new = launch_record(&ty, "bbbbbb", "orch1", &own);
        let saved = db
            .agent_record_save_taking_over_with(
                &new,
                hosts.path(),
                hosts.path().join("sessions"),
                Observed::default(),
                &NOW,
                || async {
                    db.conn()
                        .execute(
                            "UPDATE agent_records SET agent_pid = 42, agent_start_time = 123",
                            (),
                        )
                        .await
                        .expect("changed identity");
                },
            )
            .await;
        assert!(matches!(
            saved,
            Ok(NameSave::Held(ref why)) if why.contains("holder changed")
        ));
        assert_eq!(
            db.agent_record_get(&old)
                .await
                .expect("read")
                .expect("kept")
                .state,
            AgentState::Lost
        );
    }

    /// A launch can replace a lost holder in this boot or one from an earlier boot.
    /// The holder keeps its row and short id. The new record gets the name in the same write.
    /// Every other holder refuses the save as a plain save does, and writes nothing.
    /// No other table changes. The read-only proof a saved start reads first,
    /// [`SettingsDb::agent_record_name_held_from_an_earlier_boot`], still only names earlier boots.
    /// Red: ignore `free` and the held-lock case takes over. Accept `Probe::Failed` and an
    /// unreadable lock takes over. Ignore the inode and a replacement file takes over; compare
    /// the old device as well and a remount is refused. Skip the boot proof and a current or
    /// malformed boot can take over.
    #[tokio::test]
    async fn a_launch_takes_over_a_name_from_an_earlier_boot_or_a_lost_holder() {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum Holder {
            EarlierBootLockFree,
            EarlierBootMarkedLost,
            EarlierBootWithTerminal,
            EarlierBootLockHeld,
            EarlierBootLockUnreadable,
            EarlierBootLockFileReplaced,
            ThisBootLiving,
            ThisBootLostByLock,
            NoStoredBoot,
            MalformedBoot,
            TodayUnread,
            NameFree,
        }
        #[derive(Debug, PartialEq, Eq)]
        enum Want {
            TakenOver,
            Refused,
            Saved,
        }
        for (holder, want) in [
            (Holder::EarlierBootLockFree, Want::TakenOver),
            (Holder::EarlierBootMarkedLost, Want::TakenOver),
            (Holder::EarlierBootWithTerminal, Want::TakenOver),
            (Holder::EarlierBootLockHeld, Want::Refused),
            (Holder::EarlierBootLockUnreadable, Want::Refused),
            (Holder::EarlierBootLockFileReplaced, Want::Refused),
            (Holder::ThisBootLiving, Want::Refused),
            (Holder::ThisBootLostByLock, Want::TakenOver),
            (Holder::NoStoredBoot, Want::Refused),
            (Holder::MalformedBoot, Want::Refused),
            (Holder::TodayUnread, Want::Refused),
            (Holder::NameFree, Want::Saved),
        ] {
            let (db, type_id) = store_with_type().await;
            let hosts = tempfile::tempdir().expect("tempdir");
            let boot = match holder {
                Holder::ThisBootLiving | Holder::ThisBootLostByLock => &NOW,
                _ => &EARLIER,
            };
            let old_host = AgentHost::claim_in_boot(hosts.path(), boot).expect("claim");
            let old_lock = host_folder(hosts.path(), old_host.id()).join(LOCK_FILE);
            let old_mark = match holder {
                Holder::EarlierBootLockFree | Holder::EarlierBootMarkedLost => {
                    mark(&old_host).map(|mut m| {
                        m.lock.dev ^= 1; // The volume had a different device number before reboot.
                        m
                    })
                }
                Holder::NoStoredBoot => mark(&old_host).map(|m| AgentHostMark { boot: None, ..m }),
                _ => mark(&old_host),
            };
            let stored_lock = old_mark.as_ref().map(|mark| mark.lock);
            let terminal = (holder == Holder::EarlierBootWithTerminal).then_some("term-1");
            let old = if holder == Holder::NameFree {
                None
            } else {
                let id = save(&db, &type_id, "aaaaaa", "orch1", old_mark, terminal).await;
                db.agent_record_mark_living(&id).await.expect("living");
                Some(id)
            };
            if holder == Holder::ThisBootLostByLock {
                upgraded(&db).await;
            }
            if holder == Holder::MalformedBoot {
                db.conn()
                    .execute("UPDATE agent_records SET host_boot = 'two words'", ())
                    .await
                    .expect("written around the store");
            }
            let kept = matches!(holder, Holder::EarlierBootLockHeld | Holder::ThisBootLiving)
                .then_some(old_host);
            if holder == Holder::EarlierBootLockUnreadable {
                // A failed try of the lock proves nothing, so it must count as held.
                std::fs::set_permissions(&old_lock, std::fs::Permissions::from_mode(0o000))
                    .expect("make the lock file unreadable");
                assert!(
                    File::open(&old_lock).is_err(),
                    "control: the lock file cannot be opened"
                );
            }
            if holder == Holder::EarlierBootLockFileReplaced {
                // Another file, made while the first still exists so it has another inode,
                // is put in the lock file's place and is free.
                let other = old_lock.with_extension("other");
                std::fs::write(&other, b"").expect("another lock file");
                std::fs::rename(&other, &old_lock).expect("put in the lock file's place");
                assert_ne!(
                    named_identity(&old_lock).expect("read").expect("a file"),
                    stored_lock.expect("a mark"),
                    "control: the file in place is not the one the record stored"
                );
            }
            if matches!(
                holder,
                Holder::EarlierBootMarkedLost | Holder::ThisBootLostByLock
            ) {
                let pass = pass_in(&db, hosts.path(), &NOW).await;
                assert_eq!(pass.marked_lost.len(), 1, "{holder:?}: {pass}");
            }
            const UNREAD: Boot = Boot(None);
            let today = if holder == Holder::TodayUnread {
                &UNREAD
            } else {
                &NOW
            };
            let own = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("claim");
            let new = launch_record(&type_id, "bbbbbb", "orch1", &own);
            let (records_before, others_before) =
                (record_tables(&db).await, other_tables(&db).await);

            let proven = db
                .agent_record_name_held_from_an_earlier_boot_with("orch1", hosts.path(), today)
                .await
                .expect("the proof reads");
            assert_eq!(
                proven,
                (want == Want::TakenOver && holder != Holder::ThisBootLostByLock)
                    .then(|| old.clone())
                    .flatten(),
                "{holder:?}"
            );
            assert_eq!(
                (record_tables(&db).await, other_tables(&db).await),
                (records_before.clone(), others_before.clone()),
                "{holder:?}: the proof writes nothing"
            );

            let saved = db
                .agent_record_save_taking_over_with(
                    &new,
                    hosts.path(),
                    hosts.path().join("sessions"),
                    Observed::default(),
                    today,
                    || async {},
                )
                .await;
            let why = format!("{holder:?}: {saved:?}");
            assert_eq!(other_tables(&db).await, others_before, "{why}");
            match want {
                Want::Refused => {
                    assert!(
                        matches!(&saved, Ok(NameSave::Held(why)) if why.contains("aaaaaa")),
                        "{why}"
                    );
                    assert_eq!(record_tables(&db).await, records_before, "{why}");
                }
                Want::Saved | Want::TakenOver => {
                    let Ok(NameSave::Saved {
                        record,
                        took_over_from,
                    }) = saved
                    else {
                        panic!("{why}");
                    };
                    assert_eq!(took_over_from, old.clone(), "{holder:?}");
                    assert_eq!(record.agent, new, "{holder:?}");
                    assert_eq!(record.state, AgentState::Starting, "{holder:?}");
                    let holding = db
                        .agent_record_holding_name("orch1")
                        .await
                        .expect("read")
                        .expect("the name is held");
                    assert_eq!(holding.agent.short_id, new.short_id, "{holder:?}");
                }
            }
            if want == Want::TakenOver {
                let old = old.expect("a holder");
                let ended = db
                    .agent_record_get(&old)
                    .await
                    .expect("read")
                    .expect("the old row is kept");
                assert_eq!(ended.state, AgentState::Ended, "{holder:?}");
                assert!(!ended.holds_name, "{holder:?}");
                assert_eq!(ended.ended_at, Some(new.started_at), "{holder:?}");
                assert_eq!(ended.agent.name, "orch1", "{holder:?}");
                assert_ne!(old, new.short_id, "{holder:?}");
                let given = db.agent_short_ids_given().await.expect("given");
                assert!(
                    given.contains(&old) && given.contains(&new.short_id),
                    "{holder:?}"
                );
            }
            drop(kept);
        }
    }

    /// A record of an earlier boot of another agent type keeps the name, and nothing is
    /// written: a name is taken over only for the type its record had. Red: in
    /// `agent_record_save_taking_over_with`, change `if holder.type_id != agent.type_id {` to
    /// `if false {`.
    #[tokio::test]
    async fn a_launch_of_another_type_does_not_take_the_name_over() {
        let (db, type_id) = store_with_type().await;
        let mut other = db
            .agent_type_get(&type_id)
            .await
            .expect("read")
            .expect("the type")
            .declaration;
        other.name = "planner".to_owned();
        let other = db
            .agent_type_upsert(None, &other.stated())
            .await
            .expect("a second type")
            .id;
        let hosts = tempfile::tempdir().expect("tempdir");
        let live = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("live");
        let living = save(
            &db,
            &type_id,
            "cccccc",
            "busy",
            mark(&live),
            Some("session-448"),
        )
        .await;
        db.agent_record_mark_living(&living).await.expect("living");
        let refusal = db
            .agent_record_save_taking_over_with(
                &launch_record(&other, "dddddd", "busy", &live),
                hosts.path(),
                hosts.path().join("sessions"),
                Observed {
                    terminal: Some(true),
                    ..Observed::default()
                },
                &NOW,
                || async {},
            )
            .await
            .expect("check");
        assert!(
            matches!(&refusal, NameSave::HeldByAnotherType { holder_type: Some(name), details, .. } if name == "builder" && details.contains("terminal still running")),
            "{refusal:?}"
        );
        let old_host = AgentHost::claim_in_boot(hosts.path(), &EARLIER).expect("claim");
        let old = save(&db, &type_id, "aaaaaa", "orch1", mark(&old_host), None).await;
        drop(old_host);
        let own = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("claim");
        let before = (record_tables(&db).await, other_tables(&db).await);

        let saved = db
            .agent_record_save_taking_over_with(
                &launch_record(&other, "bbbbbb", "orch1", &own),
                hosts.path(),
                hosts.path().join("sessions"),
                Observed::default(),
                &NOW,
                || async {},
            )
            .await
            .expect("no error");
        assert!(
            matches!(saved, NameSave::HeldByAnotherType { holder, holder_type_id, .. } if holder == old && holder_type_id == type_id)
        );
        assert_eq!((record_tables(&db).await, other_tables(&db).await), before);
    }

    #[tokio::test]
    async fn a_refused_takeover_names_the_failed_admission_path_and_reason() {
        let (db, ty) = store_with_type().await;
        let hosts = tempfile::tempdir().expect("hosts");
        let old_host = AgentHost::claim_in_boot(hosts.path(), &EARLIER).expect("old");
        let old = save(&db, &ty, "aaaaaa", "orch1", mark(&old_host), None).await;
        drop(old_host);
        let own = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("own");
        let new = launch_record(&ty, "bbbbbb", "orch1", &own);
        let blocked = hosts.path().join("not-a-folder");
        std::fs::write(&blocked, b"").expect("block folder creation");
        let busy = hosts.path().join("sessions");
        let _held = hold_names_changing(&busy).expect("hold admission");
        for (sessions, reason) in [(blocked, "AlreadyExists"), (busy, "stayed held")] {
            let refusal = db
                .agent_record_save_taking_over_with(
                    &new,
                    hosts.path(),
                    sessions.clone(),
                    Observed::default(),
                    &NOW,
                    || async {},
                )
                .await
                .expect("board refusal");
            let NameSave::BoardUnreadable(detail) = refusal else {
                panic!("{refusal:?}")
            };
            assert!(detail.contains(&sessions.display().to_string()), "{detail}");
            assert!(detail.contains(reason), "{detail}");
            assert!(detail.contains("record aaaaaa"), "{detail}");
            assert_eq!(
                db.agent_record_holding_name("orch1")
                    .await
                    .expect("read")
                    .expect("held")
                    .agent
                    .short_id,
                old
            );
        }
    }

    /// Two launches of one name at once, on two connections to one store, both read the record
    /// of an earlier boot and try its lock before either writes: exactly one takes the name
    /// over, and the other is refused as held, by the first launch's record, which is of this
    /// boot. The store's unique index on a held name refuses the second insert on its own, so
    /// this test does not prove the end write's guards;
    /// [`a_holder_ended_after_the_probe_is_not_taken_over`] does.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn two_launches_at_once_take_a_name_over_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let one = SettingsDb::open(&path).await.expect("open");
        let declared = {
            let (scratch, scratch_type) = store_with_type().await;
            scratch
                .agent_type_get(&scratch_type)
                .await
                .expect("read")
                .expect("the type")
                .declaration
        };
        let type_id = one
            .agent_type_upsert(None, &declared.stated())
            .await
            .expect("a stored type")
            .id;
        let two = SettingsDb::open(&path).await.expect("open again");
        let hosts = tempfile::tempdir().expect("tempdir");
        let old_host = AgentHost::claim_in_boot(hosts.path(), &EARLIER).expect("claim");
        let old = save(&one, &type_id, "aaaaaa", "orch1", mark(&old_host), None).await;
        drop(old_host);
        let (host_a, host_b) = (
            AgentHost::claim_in_boot(hosts.path(), &NOW).expect("claim"),
            AgentHost::claim_in_boot(hosts.path(), &NOW).expect("claim"),
        );
        let (a, b) = (
            launch_record(&type_id, "bbbbbb", "orch1", &host_a),
            launch_record(&type_id, "cccccc", "orch1", &host_b),
        );
        let meet = Arc::new(tokio::sync::Barrier::new(2));
        let wait = || {
            let meet = Arc::clone(&meet);
            async move {
                meet.wait().await;
            }
        };
        let (first, second) = tokio::time::timeout(Duration::from_secs(20), async {
            tokio::join!(
                one.agent_record_save_taking_over_with(
                    &a,
                    hosts.path(),
                    hosts.path().join("sessions"),
                    Observed::default(),
                    &NOW,
                    wait
                ),
                two.agent_record_save_taking_over_with(
                    &b,
                    hosts.path(),
                    hosts.path().join("sessions"),
                    Observed::default(),
                    &NOW,
                    wait
                ),
            )
        })
        .await
        .expect("both launches met after their probe and answered");
        let answers = [first, second];
        let took: Vec<&ShortId> = answers
            .iter()
            .filter_map(|answer| match answer {
                Ok(NameSave::Saved {
                    record,
                    took_over_from: Some(from),
                }) if *from == old => Some(&record.agent.short_id),
                _ => None,
            })
            .collect();
        assert_eq!(took.len(), 1, "{answers:?}");
        let refused = answers
            .iter()
            .filter(|answer| matches!(answer, Ok(NameSave::Held(_))))
            .count();
        assert_eq!(refused, 1, "{answers:?}");
        let holding = one
            .agent_record_holding_name("orch1")
            .await
            .expect("read")
            .expect("held");
        assert_eq!(&holding.agent.short_id, took[0]);
        let ended = one
            .agent_record_get(&old)
            .await
            .expect("read")
            .expect("kept");
        assert_eq!(ended.state, AgentState::Ended);
        drop((host_a, host_b));
    }

    /// A holder of an earlier boot that its person ends after the probe and before the write is
    /// not taken over: the launch saves, names no record it took the name over from, and the
    /// holder keeps the end its person gave it. Red: in `agent_record_save_taking_over_with`,
    /// change `(changed == 1).then_some(short_id)` to `Some(short_id)`, or drop both
    /// `AND holds_name = 1` and the state guard from the end write.
    #[tokio::test]
    async fn a_holder_ended_after_the_probe_is_not_taken_over() {
        let (db, type_id) = store_with_type().await;
        let hosts = tempfile::tempdir().expect("tempdir");
        let old_host = AgentHost::claim_in_boot(hosts.path(), &EARLIER).expect("claim");
        let old = save(&db, &type_id, "aaaaaa", "orch1", mark(&old_host), None).await;
        db.agent_record_mark_living(&old).await.expect("living");
        drop(old_host);
        let own = AgentHost::claim_in_boot(hosts.path(), &NOW).expect("claim");
        let new = launch_record(&type_id, "bbbbbb", "orch1", &own);
        let person_ended_at = OffsetDateTime::from_unix_timestamp(1_800_000_400).expect("a time");

        let (db_ref, old_ref) = (&db, &old);
        let saved = db
            .agent_record_save_taking_over_with(
                &new,
                hosts.path(),
                hosts.path().join("sessions"),
                Observed::default(),
                &NOW,
                || async move {
                    db_ref
                        .agent_record_mark_ended(old_ref, person_ended_at)
                        .await
                        .expect("ended");
                },
            )
            .await
            .expect("saved");
        let why = format!("{saved:?}");
        let NameSave::Saved {
            record,
            took_over_from,
        } = saved
        else {
            panic!("{why}");
        };
        assert_eq!(took_over_from, None, "{why}");
        assert_eq!(record.agent, new);
        let ended = db
            .agent_record_get(&old)
            .await
            .expect("read")
            .expect("the old row is kept");
        assert_eq!(ended.state, AgentState::Ended);
        assert!(!ended.holds_name);
        assert_eq!(ended.ended_at, Some(person_ended_at));
        drop(own);
    }

    const CHILD_ENV: &str = "HYLLA_AGENT_HOST_CHILD";
    const READY: &str = "agent-host-ready";

    /// Run only as a child of [`real_program::a_host_in_another_live_process_keeps_its_records`]: claims a
    /// host under the folder its parent names, says which, and holds the claim until its
    /// parent closes stdin.
    #[test]
    fn agent_host_child_fixture() {
        let Some(hosts) = std::env::var_os(CHILD_ENV) else {
            return;
        };
        let host = AgentHost::claim(Path::new(&hosts)).expect("the child claims");
        let mark = host.mark().expect("a unix claim reads its identity");
        println!("{READY} {} {}", mark.id, mark.lock);
        let mut rest = Vec::new();
        std::io::stdin()
            .read_to_end(&mut rest)
            .expect("the parent closes stdin");
        drop(host);
    }

    /// The longest the parent waits on its child for one step.
    const CHILD_DEADLINE: Duration = Duration::from_secs(30);

    /// A child process holding a host claim, and what its records store of it.
    struct Child {
        process: std::process::Child,
        /// Kept so the reader goes on draining the child's stdout until the child exits.
        _lines: mpsc::Receiver<io::Result<String>>,
        mark: AgentHostMark,
    }

    impl Child {
        fn start(hosts: &Path) -> Self {
            let mut process = Command::new(std::env::current_exe().expect("test binary"))
                .args([
                    "--exact",
                    "agent_hosts::tests::agent_host_child_fixture",
                    "--nocapture",
                ])
                .env(CHILD_ENV, hosts)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .spawn()
                .expect("spawn the child");
            let out = process.stdout.take().expect("stdout");
            let (send, lines) = mpsc::channel();
            // Polled, never blocked on: a child that never says it claimed fails the test at
            // the deadline instead of hanging the run.
            std::thread::spawn(move || {
                for line in BufReader::new(out).lines() {
                    if send.send(line).is_err() {
                        break;
                    }
                }
            });
            let deadline = Instant::now() + CHILD_DEADLINE;
            let mark = loop {
                let left = deadline.saturating_duration_since(Instant::now());
                let line = match lines.recv_timeout(left) {
                    Ok(line) => line.expect("read the child"),
                    Err(why) => {
                        // WHY ignored: the child may have exited already; the panic says why.
                        let _ = process.kill();
                        let _ = process.wait();
                        panic!("the child never said it claimed: {why:?}");
                    }
                };
                // libtest may print its own words before the child's on the same line.
                if let Some(at) = line.find(READY) {
                    let mut words = line[at + READY.len()..].split_whitespace();
                    let id = words.next().expect("an id").to_owned();
                    let lock = HostLockIdentity::parse(words.next().expect("an identity"))
                        .expect("a parsed identity");
                    // The child runs in this boot.
                    break AgentHostMark {
                        id,
                        lock,
                        boot: boot_now(&SystemBoot),
                    };
                }
            };
            Self {
                process,
                _lines: lines,
                mark,
            }
        }

        /// Closes the child's stdin and waits, up to the deadline, for it to exit, so its lock
        /// is gone.
        fn end(mut self) {
            drop(self.process.stdin.take());
            let deadline = Instant::now() + CHILD_DEADLINE;
            let status = loop {
                if let Some(status) = self.process.try_wait().expect("poll the child") {
                    break status;
                }
                assert!(
                    Instant::now() < deadline,
                    "the child did not exit after its stdin closed"
                );
                std::thread::sleep(Duration::from_millis(20));
            };
            assert!(status.success(), "the child failed: {status}");
        }
    }

    impl Drop for Child {
        /// A test that fails before [`Child::end`] leaves no child running or unreaped.
        fn drop(&mut self) {
            // WHY ignored: after a clean end the child has exited and been reaped already.
            let _ = self.process.kill();
            let _ = self.process.wait();
        }
    }

    mod real_program {
        use super::*;

        /// THE DISCRIMINATING TEST. A host in a separate live process holds its claim. With the
        /// lock file replaced before the pass, the new file's lock is free, yet the record does
        /// not move, because the locked file is not the one it stored. With no replacement the
        /// lock is held and nothing moves. Once the child exits its record is marked lost, keeps
        /// `holds_name = 1` and no end time, and a second record of its name is still refused.
        /// Fails when the pass compares the locked file with the path rather than the stored
        /// identity, or trusts the lock of its own process only.
        #[tokio::test(flavor = "multi_thread")]
        async fn a_host_in_another_live_process_keeps_its_records() {
            let (db, type_id) = store_with_type().await;
            let hosts = tempfile::tempdir().expect("tempdir");

            let first = Child::start(hosts.path());
            let first_mark = Some(first.mark.clone());
            let replaced = save(&db, &type_id, "aaaaaa", "builder-1", first_mark, None).await;
            let leaf = host_folder(hosts.path(), &first.mark.id).join(LOCK_FILE);
            std::fs::remove_file(&leaf).expect("remove the leaf");
            File::create(&leaf).expect("put another leaf back");
            let pass = db
                .agent_records_lost_pass(hosts.path(), None)
                .await
                .expect("pass");
            assert!(pass.marked_lost.is_empty(), "{pass}");
            assert_eq!(pass.unproven, vec![replaced.clone()], "{pass}");
            assert_eq!(stored(&db, &replaced).await, starting());

            let second = Child::start(hosts.path());
            let second_mark = Some(second.mark.clone());
            let kept = save(&db, &type_id, "bbbbbb", "builder-2", second_mark, None).await;
            let pass = db
                .agent_records_lost_pass(hosts.path(), None)
                .await
                .expect("pass");
            assert!(pass.marked_lost.is_empty(), "{pass}");
            assert_eq!(pass.hosts_live, 1, "{pass}");
            assert_eq!(stored(&db, &kept).await, starting());

            second.end();
            let pass = db
                .agent_records_lost_pass(hosts.path(), None)
                .await
                .expect("pass");
            assert_eq!(pass.marked_lost, vec![kept.clone()], "{pass}");
            assert_eq!(stored(&db, &kept).await, lost());
            assert_name_held(&db, &type_id, "cccccc", "builder-2").await;

            first.end();
            let pass = db
                .agent_records_lost_pass(hosts.path(), None)
                .await
                .expect("pass");
            assert!(pass.marked_lost.is_empty(), "{pass}");
            assert_eq!(stored(&db, &replaced).await, starting());
        }
    }
}
