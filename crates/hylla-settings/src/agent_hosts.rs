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
//! [`SettingsDb::agent_records_lost_pass`] marks a starting or living record lost only when it
//! took the lock of the record's host without waiting, the file it locked has the device and
//! inode the record stored, and the published path still names that file. Anything less
//! proves nothing, and the record is left alone. A record with a terminal is never marked: a
//! terminal outlives the app on purpose, so the end of the host that saved it says nothing of
//! the agent. Lost changes the state alone; the record keeps its name.
//!
//! The pass only marks records. It never removes a file or a folder: a gone host's folder
//! stays until a cleanup can prove that what it removes is that host's and nothing else.
//!
//! Lock order, as [`crate::board_claim`] states it for this crate: a host lock is only ever
//! tried, never waited on, and every host lock is taken before the store write transaction
//! opens. The write runs inside the closure the store turn owns, and that closure owns the
//! host locks until the transaction has ended, so a caller that stops waiting cannot free a
//! lock before the commit.
//!
//! Two machines on one shared data folder are out of scope, as they are for the records. Off
//! Unix a host stores no lock identity and the pass proves nothing.

use std::collections::BTreeMap;
use std::fmt;
#[cfg(unix)]
use std::fs::TryLockError;
use std::fs::{File, OpenOptions};
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::agent_records::{AgentState, parse_short_id};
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
        std::fs::create_dir_all(hosts).map_err(io_err("create", hosts))?;
        let id = claim_id();
        let staging = hosts.join(format!("{STAGING_PREFIX}{id}"));
        std::fs::create_dir(&staging).map_err(io_err("create", &staging))?;
        let claimed = publish(hosts, &staging, &id);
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
        })
    }
}

/// Makes and locks the lock file in `staging`, reads its identity from the handle, then
/// publishes the folder under its `host-` name.
fn publish(hosts: &Path, staging: &Path, id: &str) -> Result<AgentHost, AgentHostError> {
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
    /// The records marked lost, by short id.
    pub marked_lost: Vec<ShortId>,
    /// Starting or living records the pass could not prove either way, by short id: one with
    /// a terminal, with no stored host or lock identity, whose host's folder or lock file is
    /// missing, whose lock file is not the one the record stored, or whose probe failed. Each
    /// keeps its state.
    pub unproven: Vec<ShortId>,
    /// Hosts of starting or living records whose lock is held, this process's own included.
    pub hosts_live: usize,
    /// Hosts proven gone that named a starting or living record.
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
        write!(
            f,
            "agent records whose host is gone: {} marked lost [{}], {} not proven either way \
             [{}]; hosts: {} live, {} gone",
            self.marked_lost.len(),
            ids(&self.marked_lost),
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
    has_terminal: bool,
}

/// A record whose host may be proven gone: its stored lock identity as text, which the write
/// guards on, and as read.
struct Candidate {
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
    /// Read first: with no record a gone host saved, it opens no write transaction. A record
    /// is marked only on the proof the module states, and only its state changes. Every host
    /// lock it takes is held until the write has ended. The pass never removes a file or a
    /// folder: a gone host's folder stays until a cleanup can prove what it removes.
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
        self.agent_records_lost_pass_with(hosts, own, || async {})
            .await
    }

    /// [`Self::agent_records_lost_pass`], running `after_probe` once every host was tried
    /// and before anything is written, so a test can hold a pass there.
    pub(crate) async fn agent_records_lost_pass_with<F, Fut>(
        &self,
        hosts: &Path,
        own: Option<&AgentHost>,
        after_probe: F,
    ) -> Result<AgentLostPass, SettingsError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = ()>,
    {
        let own = own.map(|host| host.id().to_owned());
        let mut pass = AgentLostPass::default();
        let mut waiting: BTreeMap<String, Vec<Candidate>> = BTreeMap::new();
        let mut own_named = false;
        for row in self.open_agent_rows().await? {
            let OpenRow {
                short_id,
                host,
                host_lock,
                has_terminal,
            } = row;
            let identity = host_lock.as_deref().and_then(HostLockIdentity::parse);
            let (Some(host), Some(stored), Some(identity)) = (host, host_lock, identity) else {
                pass.unproven.push(short_id);
                continue;
            };
            if has_terminal || !is_host_id(&host) {
                pass.unproven.push(short_id);
                continue;
            }
            if own.as_deref() == Some(host.as_str()) {
                own_named = true;
                continue;
            }
            waiting.entry(host).or_default().push(Candidate {
                short_id,
                stored,
                identity,
            });
        }
        pass.hosts_live += usize::from(own_named);

        let root = hosts.to_path_buf();
        let tried: Vec<String> = waiting.keys().cloned().collect();
        let probed = blocking(move || {
            tried
                .into_iter()
                .map(|id| {
                    let path = host_folder(&root, &id).join(LOCK_FILE);
                    let found = match probe(&path) {
                        // The path must still name the locked file: a lock file moved aside
                        // and taken there is not the published claim.
                        Probe::Taken { lock, identity } => match named_identity(&path) {
                            Ok(Some(named)) if named == identity => Probe::Taken { lock, identity },
                            Ok(_) => Probe::Absent,
                            Err(e) if e.kind() == io::ErrorKind::NotFound => Probe::Absent,
                            Err(e) => Probe::Failed(e.kind()),
                        },
                        other => other,
                    };
                    (id, found)
                })
                .collect::<Vec<_>>()
        })
        .await;
        after_probe().await;
        let Some(probed) = probed else {
            pass.host_errors.push(io::ErrorKind::Other);
            pass.unproven
                .extend(waiting.into_values().flatten().map(|row| row.short_id));
            return Ok(pass);
        };

        let mut gone = Vec::new();
        for (id, found) in probed {
            let rows = waiting.remove(&id).unwrap_or_default();
            match found {
                Probe::Held => pass.hosts_live += 1,
                Probe::Absent => pass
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
                    let (proven, other): (Vec<_>, Vec<_>) =
                        rows.into_iter().partition(|row| row.identity == identity);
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

        if !gone.is_empty() {
            let (marked, proven, moved) = self
                .conn()
                .with_conn(move |conn| mark_lost(conn, gone))
                .await?;
            pass.marked_lost = marked;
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
                "SELECT short_id, host, host_lock, terminal IS NOT NULL FROM agent_records \
                 WHERE state IN (?1, ?2) ORDER BY short_id",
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
                has_terminal: row.get::<i64>(3).seal()? != 0,
            })
        })
        .collect()
    }
}

/// Marks lost, in one immediate transaction, each record of each gone host that still stands
/// as the pass read it, and hands the hosts back with their locks still held: first those
/// written, then those whose published path no longer names the held lock file, which are not
/// written and prove nothing. On any failure the transaction rolls back before the hosts, and
/// their locks, are dropped.
#[expect(
    clippy::type_complexity,
    reason = "three plain lists, read once by the one caller"
)]
fn mark_lost(
    conn: &rusqlite::Connection,
    gone: Vec<GoneHost>,
) -> Result<(Vec<ShortId>, Vec<GoneHost>, Vec<GoneHost>), SettingsError> {
    let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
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
                       AND state IN (?5, ?6) AND terminal IS NULL",
                    vec![
                        Value::Text(row.short_id.as_str().to_owned()),
                        Value::Text(host.id.clone()),
                        Value::Text(row.stored.clone()),
                        Value::Text(AgentState::Lost.as_str().to_owned()),
                        Value::Text(AgentState::Starting.as_str().to_owned()),
                        Value::Text(AgentState::Living.as_str().to_owned()),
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
    Ok((marked, proven, moved))
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::io::{BufRead as _, BufReader, Read as _};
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

    /// Each case alone leaves its record starting and counts it unproven: no stored host, a
    /// missing host folder, a missing lock file, a lock file put back in its place with no
    /// live owner, a record with a terminal, and a stored identity that does not parse. Fails
    /// when a missing folder or lock file reads as a gone host, when the pass compares the
    /// locked file with the path instead of the stored identity, or when it marks a record
    /// with a terminal.
    #[tokio::test]
    async fn without_a_proof_nothing_is_marked() {
        #[derive(Clone, Copy, Debug)]
        enum Case {
            NoHost,
            MissingFolder,
            MissingLockFile,
            ReplacedLockFile,
            Terminal,
            UnreadableIdentity,
        }
        for case in [
            Case::NoHost,
            Case::MissingFolder,
            Case::MissingLockFile,
            Case::ReplacedLockFile,
            Case::Terminal,
            Case::UnreadableIdentity,
        ] {
            let (db, type_id) = store_with_type().await;
            let hosts = tempfile::tempdir().expect("tempdir");
            let host = AgentHost::claim(hosts.path()).expect("claim");
            let folder = host_folder(hosts.path(), host.id());
            let (saved, terminal) = match case {
                Case::NoHost => (None, None),
                Case::Terminal => (mark(&host), Some("term-1")),
                _ => (mark(&host), None),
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
                Case::NoHost | Case::Terminal => {}
            }

            let pass = db
                .agent_records_lost_pass(hosts.path(), None)
                .await
                .expect("pass");
            assert!(pass.marked_lost.is_empty(), "{case:?}: {pass}");
            assert_eq!(pass.unproven, vec![id.clone()], "{case:?}: {pass}");
            assert_eq!(stored(&db, &id).await, starting(), "{case:?}");
            if matches!(case, Case::ReplacedLockFile | Case::Terminal) {
                assert!(
                    folder.join(LOCK_FILE).exists(),
                    "{case:?}: the pass removed a lock file"
                );
            }
        }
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
            .agent_records_lost_pass_with(hosts.path(), None, move || async move {
                std::fs::remove_file(&replaced).expect("remove the probed leaf");
                File::create(&replaced).expect("put another in its place");
            })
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
        let first = db.agent_records_lost_pass_with(hosts.path(), None, move || async move {
            probed_tx.send(()).expect("the second pass waits");
            go_rx.await.expect("the second pass lets this one go");
        });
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
            .agent_records_lost_pass_with(hosts.path(), None, || async move {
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

    const CHILD_ENV: &str = "HYLLA_AGENT_HOST_CHILD";
    const READY: &str = "agent-host-ready";

    /// Run only as a child of [`a_host_in_another_live_process_keeps_its_records`]: claims a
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
                    break AgentHostMark { id, lock };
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
