//! The heavy queue service: a Unix socket in the config's `state_dir`, one thread per
//! connection, one FIFO queue and a scheduler that hands each admitted run to a [`Runner`] once a
//! slot is free.
//!
//! The service opens the run store first, which takes `serve.lock`, so only one service binds
//! the socket and a socket file left behind is stale. Only a peer of the service's own uid is
//! served. A submit is looked up by holder and key first, then checked, stored, its submitted
//! notice recorded, and queued. A client in a wait blocks on a condition variable the run's end
//! signals, so it is woken without polling. The service makes no board call: a holder's client
//! claims its own notices and reports what became of each. Holder names are cooperative: any
//! same-uid client may name any holder, so the holder checks on notices hold only against honest
//! clients, and a look at another holder's notices changes nothing. Every event goes to
//! `audit.jsonl` with env key names only, never their values.
//!
//! Slots, the facts a submit check reads and the runner are traits, so tests drive the whole
//! service with stand-ins and no real job starts.

use std::collections::{HashMap, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::{self, BufReader, ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::config::Config;
use super::outbox::{ClientReport, EventId, EventKind, Outbox};
use super::protocol::{self, Hello, ListView, Op, Reply, RunRow};
use super::request::{self, Admitted, Facts, Request, valid_holder, valid_key};
use super::store::{Change, Limits, Meta, RunId, RunSpec, State, Store, SubmitError, Submitted};

/// The socket, inside `state_dir`.
pub const SOCKET_FILE: &str = "sock";
/// One JSON line per event, inside `state_dir`.
pub const AUDIT_FILE: &str = "audit.jsonl";
const AUDIT_ROTATE_BYTES: u64 = 16 << 20;
/// How often the scheduler rechecks a held head with no other wake-up.
const TICK: Duration = Duration::from_secs(1);
/// A client that stops reading cannot hold a connection thread forever.
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
const FINISHED_SHOWN: usize = 20;
/// Settled notices stay this long, so a late report still finds them.
const NOTICE_KEEP_SECS: u64 = 72 * 3600;
const ITEM_MAX: usize = 200;
const REASON_MAX: usize = 1000;
/// The end a run gets when its runner lets its [`Completion`] go without a report.
const DROPPED: &str = "the runner dropped the run without reporting its end";

/// An admitted run, as the service hands it to a [`Runner`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartRun {
    pub id: RunId,
    pub holder: String,
    pub admitted: Admitted,
    /// Where the run's merged output goes.
    pub output: PathBuf,
    pub slot: PathBuf,
}

/// Starts admitted runs. `start` returns once the run is under way, and the run reports its end
/// through `done`, from any thread. An error means nothing started.
pub trait Runner: Send + Sync {
    fn start(&self, run: StartRun, done: Completion) -> std::result::Result<(), String>;
}

/// The builder slots a run takes before it starts.
pub trait Slots: Send + Sync {
    /// Why no run may be admitted now (a full set of slots, the gate's marker, low disk), if so.
    fn hold(&self) -> Option<String>;
    /// Takes a free slot for `holder` (the text [`RunId::lock_holder`] gives) and returns the
    /// slot and the exact line written into its lock, or `None` when none is free.
    fn take(&self, holder: &str) -> std::result::Result<Option<(PathBuf, String)>, String>;
    /// Frees `slot` only if its lock still carries `line`.
    fn release(&self, slot: &Path, line: &str) -> std::result::Result<(), String>;
}

/// Reads what a submit check needs about a request's checkout.
pub trait FactsReader: Send + Sync {
    fn read(&self, config: &Config, request: &Request) -> Facts;
}

/// What a service is built from.
pub struct Parts {
    pub config: Config,
    pub runner: Arc<dyn Runner>,
    pub slots: Arc<dyn Slots>,
    pub facts: Arc<dyn FactsReader>,
    /// The only peer uid served; `None` serves the service's own effective uid.
    pub peer_uid: Option<u32>,
    /// How often a waiting client hears why its run has not ended; normally
    /// [`protocol::STATUS_EVERY`].
    pub status_every: Duration,
}

/// How a run ended, as its runner reports it.
enum End {
    Exit(i32),
    Failed(String),
}

/// A started run's way to report its end. Reporting twice changes nothing. Dropped without a
/// report while the service runs, it ends the run as failed, so the slot is freed.
pub struct Completion {
    shared: Arc<Shared>,
    id: RunId,
    reported: bool,
}

impl Completion {
    pub fn id(&self) -> RunId {
        self.id
    }

    /// The run's program exited with `code`: ok for 0, failed for any other.
    pub fn exited(mut self, code: i32) {
        self.reported = true;
        self.shared.end(self.id, End::Exit(code));
    }

    /// The run ended without an exit code of its own.
    pub fn failed(mut self, reason: impl Into<String>) {
        self.reported = true;
        self.shared.end(self.id, End::Failed(reason.into()));
    }
}

impl Drop for Completion {
    fn drop(&mut self) {
        // After a stop the run is left to the next start's recovery, which finds it live.
        if self.reported || self.shared.stopping.load(Ordering::SeqCst) {
            return;
        }
        {
            let mut starting = self
                .shared
                .starting
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            // Inside the runner's start, the scheduler ends the run once start returns, with the
            // start's own error when it has one.
            if let Some(start) = starting.as_mut().filter(|start| start.0 == self.id) {
                start.1 = true;
                return;
            }
        }
        self.shared.end(self.id, End::Failed(DROPPED.into()));
    }
}

/// A running service. Dropping it stops it.
pub struct Service {
    shared: Arc<Shared>,
    socket: PathBuf,
    accept: Option<JoinHandle<()>>,
    scheduler: Option<JoinHandle<()>>,
}

impl Service {
    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// Stops accepting, ends every wait without an end line, joins the service's threads and
    /// removes the socket. Runs already handed to the runner are the runner's.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.shared.stopping.store(true, Ordering::SeqCst);
        {
            // Under the lock, so no waiter checks the flag and then misses this wake-up.
            let _inner = self.shared.lock();
            self.shared.changed.notify_all();
        }
        if let Some(accept) = self.accept.take() {
            // The accept loop sees the stop only once a connection arrives.
            if UnixStream::connect(&self.socket).is_ok() {
                let _ = accept.join();
            }
        }
        if let Some(scheduler) = self.scheduler.take() {
            let _ = scheduler.join();
        }
        match fs::remove_file(&self.socket) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => eprintln!(
                "heavy: cannot remove the socket {}: {e}",
                self.socket.display()
            ),
        }
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Opens the store (taking `serve.lock`) and the outbox, records the notices a crash may have
/// left unrecorded, binds the socket owner-only, and starts the accept loop and the scheduler.
pub fn start(parts: Parts) -> Result<Service> {
    let Parts {
        config,
        runner,
        slots,
        facts,
        peer_uid,
        status_every,
    } = parts;
    let state_dir = config.state_dir.clone();
    let now = unix_now();
    let (mut store, leftovers) = Store::open(&state_dir, now)?;
    let mut outbox = Outbox::open(&state_dir, now)?;
    let audit = Audit::new(&state_dir);
    for left in &leftovers {
        audit.write(
            "leftover",
            json!({
                "id": left.id.to_string(),
                "holder": left.holder,
                "interrupted": left.interrupted.as_str(),
                "lock_line": left.lock_line,
            }),
        );
    }
    let reconciled = outbox.reconcile(&config, &store.runs()?, now)?;
    for id in &reconciled.unassigned {
        audit.write("notice-unassigned", json!({ "id": id.to_string() }));
    }
    store.sweep(now, &Limits::default())?;

    let socket = state_dir.join(SOCKET_FILE);
    // This service holds serve.lock, so a socket file here is a dead service's.
    match fs::remove_file(&socket) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => {
            return Err(e).with_context(|| format!("cannot remove {}", socket.display()));
        }
    }
    let listener =
        UnixListener::bind(&socket).with_context(|| format!("cannot bind {}", socket.display()))?;
    // The state folder is owner-only, so nobody else reaches the socket before this.
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))
        .with_context(|| format!("cannot make {} owner-only", socket.display()))?;

    let shared = Arc::new(Shared {
        config,
        runner,
        slots,
        facts,
        peer_uid: peer_uid.unwrap_or_else(effective_uid),
        status_every,
        starting: Mutex::new(None),
        inner: Mutex::new(Inner {
            store,
            outbox,
            queue: VecDeque::new(),
            admitted: HashMap::new(),
            hold: None,
            waiters: 0,
        }),
        changed: Condvar::new(),
        stopping: AtomicBool::new(false),
        audit,
    });
    let scheduler = {
        let shared = Arc::clone(&shared);
        thread::Builder::new()
            .name("heavy-scheduler".into())
            .spawn(move || schedule(&shared))
            .context("cannot start the scheduler thread")?
    };
    let accept = {
        let shared = Arc::clone(&shared);
        thread::Builder::new()
            .name("heavy-accept".into())
            .spawn(move || accept_loop(&shared, &listener))
    };
    let accept = match accept {
        Ok(accept) => accept,
        Err(e) => {
            shared.stopping.store(true, Ordering::SeqCst);
            {
                let _inner = shared.lock();
                shared.changed.notify_all();
            }
            let _ = scheduler.join();
            let _ = fs::remove_file(&socket);
            return Err(e).context("cannot start the accept thread");
        }
    };
    shared
        .audit
        .write("serving", json!({ "pid": std::process::id() }));
    Ok(Service {
        shared,
        socket,
        accept: Some(accept),
        scheduler: Some(scheduler),
    })
}

/// Only the service's own user may connect: whoever connects chooses what runs.
pub fn peer_allowed(peer_uid: u32, served_uid: u32) -> bool {
    peer_uid == served_uid
}

struct Shared {
    config: Config,
    runner: Arc<dyn Runner>,
    slots: Arc<dyn Slots>,
    facts: Arc<dyn FactsReader>,
    peer_uid: u32,
    status_every: Duration,
    /// The run the scheduler is handing to the runner, and whether its completion was dropped
    /// meanwhile.
    starting: Mutex<Option<(RunId, bool)>>,
    inner: Mutex<Inner>,
    /// Signalled on every submit and every run state change.
    changed: Condvar,
    stopping: AtomicBool,
    audit: Audit,
}

struct Inner {
    store: Store,
    outbox: Outbox,
    queue: VecDeque<RunId>,
    /// What each queued run starts, as its check admitted it. A restart cancels queued runs, so
    /// this lives in memory only.
    admitted: HashMap<RunId, Admitted>,
    /// Why the queue's head last could not start.
    hold: Option<String>,
    waiters: usize,
}

/// One served connection.
struct Conn {
    out: UnixStream,
    peer_uid: u32,
    peer_pid: Option<i32>,
}

impl Conn {
    fn send(&mut self, reply: &Reply) -> io::Result<()> {
        protocol::write_line(&mut self.out, reply)
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn submit(&self, request: &Request, conn: &Conn) -> Result<Reply> {
        let env_keys: Vec<&String> = request.env.keys().collect();
        let fields = json!({
            "holder": request.holder,
            "key": request.key,
            "checkout": request.checkout.to_string_lossy(),
            "argv": request.argv,
            "env_keys": env_keys,
            "peer_uid": conn.peer_uid,
            "peer_pid": conn.peer_pid,
        });
        if !valid_holder(&request.holder) {
            return Ok(self.deny(
                &fields,
                format!(
                    "holder {:?} is not 1 to 64 of [A-Za-z0-9._-] starting with no '-'",
                    request.holder
                ),
            ));
        }
        if !valid_key(&request.key) {
            return Ok(self.deny(
                &fields,
                format!("key {:?} is not 1 to 128 of [A-Za-z0-9._-]", request.key),
            ));
        }
        let hash = request_hash(request);
        // The key lookup runs before any check, so a reconnecting client gets its own run back.
        if let Some(reply) = self.dedup(&self.lock(), request, &hash, &fields)? {
            return Ok(reply);
        }
        // Read outside the lock: it may list worktrees.
        let facts = self.facts.read(&self.config, request);
        let admitted = match request::check(&self.config, request, &facts) {
            Ok(admitted) => admitted,
            Err(denied) => return Ok(self.deny(&fields, denied.0)),
        };
        let mut inner = self.lock();
        if let Some(reply) = self.dedup(&inner, request, &hash, &fields)? {
            return Ok(reply);
        }
        if let Some(active) = inner.store.active_run(&request.holder)? {
            return Ok(self.deny(
                &fields,
                format!(
                    "holder {:?} already has run {active} queued or running; one at a time",
                    request.holder
                ),
            ));
        }
        let now = unix_now();
        let spec = RunSpec::from_request(request, hash);
        let id = match inner.store.submit(&spec, now) {
            Ok(Submitted::New(id)) => id,
            Ok(Submitted::Existing { id, state, .. }) => {
                self.audit.write(
                    "dedup-hit",
                    with(
                        &fields,
                        json!({ "id": id.to_string(), "state": state.as_str() }),
                    ),
                );
                return Ok(Reply::Submitted {
                    id,
                    state,
                    dedup: true,
                });
            }
            Err(SubmitError::KeyReused) => {
                return Ok(self.deny(&fields, "key reused with a different request".into()));
            }
            Err(SubmitError::Invalid(why)) => return Ok(self.deny(&fields, why)),
            Err(SubmitError::Store(e)) => return Err(e),
        };
        self.audit
            .write("submitted", with(&fields, json!({ "id": id.to_string() })));
        let meta = inner
            .store
            .meta(id)?
            .ok_or_else(|| anyhow!("run {id} has no meta after its submit"))?;
        // A notice that failed to record here is recorded by the next start's reconcile.
        if let Err(e) = inner
            .outbox
            .enqueue(&self.config, &meta, EventKind::Submitted, now)
        {
            self.audit.write(
                "notice-error",
                json!({ "id": id.to_string(), "kind": "submitted", "error": format!("{e:#}") }),
            );
        }
        inner.admitted.insert(id, admitted);
        inner.queue.push_back(id);
        self.audit.write(
            "queued",
            json!({ "id": id.to_string(), "holder": meta.holder, "position": inner.queue.len() }),
        );
        self.changed.notify_all();
        Ok(Reply::Submitted {
            id,
            state: State::Queued,
            dedup: false,
        })
    }

    /// The reply for a holder and key seen before: the same run, or a denial for a changed
    /// request.
    fn dedup(
        &self,
        inner: &Inner,
        request: &Request,
        hash: &str,
        fields: &Value,
    ) -> Result<Option<Reply>> {
        let Some(record) = inner.store.key_record(&request.holder, &request.key)? else {
            return Ok(None);
        };
        if record.request_hash != hash {
            return Ok(Some(
                self.deny(fields, "key reused with a different request".into()),
            ));
        }
        let state = inner
            .store
            .meta(record.id)?
            .map_or(record.state, |meta| meta.state);
        self.audit.write(
            "dedup-hit",
            with(
                fields,
                json!({ "id": record.id.to_string(), "state": state.as_str() }),
            ),
        );
        Ok(Some(Reply::Submitted {
            id: record.id,
            state,
            dedup: true,
        }))
    }

    fn deny(&self, fields: &Value, reason: String) -> Reply {
        self.audit
            .write("denied", with(fields, json!({ "reason": reason })));
        Reply::Denied { reason }
    }

    /// Admits the queue's head when nothing holds it and a slot is free: admitting is recorded
    /// before the slot is taken, the slot and its lock line after, then spawning. Returns the run
    /// to hand to the runner, which the caller does outside the lock.
    fn admit_head(self: &Arc<Self>, inner: &mut Inner) -> Result<Option<(StartRun, Completion)>> {
        let Some(&id) = inner.queue.front() else {
            inner.hold = None;
            return Ok(None);
        };
        if let Some(reason) = self.slots.hold() {
            self.set_hold(inner, id, reason);
            return Ok(None);
        }
        let Some(admitted) = inner.admitted.get(&id).cloned() else {
            inner.queue.pop_front();
            inner.store.set_state(
                id,
                State::Cancelled,
                Change {
                    reason: Some("the service lost what the run starts".into()),
                    ..Change::default()
                },
                unix_now(),
            )?;
            self.changed.notify_all();
            return Ok(None);
        };
        let now = unix_now();
        // A tick that failed part way may have left the head admitting with a slot lock: that
        // lock is freed before another is taken.
        if let Some(reason) = self.undo_admission(inner, id, now)? {
            self.set_hold(inner, id, reason);
            return Ok(None);
        }
        let meta = inner
            .store
            .set_state(id, State::Admitting, Change::default(), now)?;
        let (slot, line) = match self.slots.take(&id.lock_holder(&meta.holder)) {
            Ok(Some(taken)) => taken,
            other => {
                let reason = match other {
                    Err(e) => format!("taking a slot failed: {e}"),
                    _ => "no free slot".to_string(),
                };
                inner.store.mark_released(id, now)?;
                inner
                    .store
                    .set_state(id, State::Queued, Change::default(), now)?;
                self.set_hold(inner, id, reason);
                return Ok(None);
            }
        };
        let recorded = inner.store.set_state(
            id,
            State::Admitting,
            Change {
                slot: Some(slot.clone()),
                lock_line: Some(line.clone()),
                ..Change::default()
            },
            now,
        );
        if let Err(e) = recorded {
            self.release_slot(id, &slot, &line);
            return Err(e);
        }
        self.audit.write(
            "admitted",
            json!({
                "id": id.to_string(),
                "holder": meta.holder,
                "slot": slot.to_string_lossy(),
                "lock_line": line,
            }),
        );
        if let Err(e) = inner
            .store
            .set_state(id, State::Spawning, Change::default(), now)
        {
            if let Err(undo) = self.undo_admission(inner, id, now) {
                self.error(&format!("undoing the admission of {id}"), &undo);
            }
            return Err(e);
        }
        inner.queue.pop_front();
        inner.admitted.remove(&id);
        inner.hold = None;
        let run = StartRun {
            id,
            holder: meta.holder,
            admitted,
            output: inner.store.output_path(id),
            slot,
        };
        let done = Completion {
            shared: Arc::clone(self),
            id,
            reported: false,
        };
        Ok(Some((run, done)))
    }

    /// Sends a run left admitting back to queued, freeing the slot lock its meta records first.
    /// Returns why it cannot yet, when that lock will not free.
    fn undo_admission(&self, inner: &mut Inner, id: RunId, now: u64) -> Result<Option<String>> {
        let Some(meta) = inner.store.meta(id)? else {
            return Ok(None);
        };
        if meta.state != State::Admitting {
            return Ok(None);
        }
        if meta.lock_open() {
            if let (Some(slot), Some(line)) = (&meta.slot, &meta.lock_line)
                && !self.release_slot(id, slot, line)
            {
                return Ok(Some(format!(
                    "the slot lock an earlier admission of {id} took is not free yet"
                )));
            }
            inner.store.mark_released(id, now)?;
        }
        inner
            .store
            .set_state(id, State::Queued, Change::default(), now)?;
        Ok(None)
    }

    fn set_hold(&self, inner: &mut Inner, id: RunId, reason: String) {
        if inner.hold.as_deref() != Some(reason.as_str()) {
            self.audit
                .write("held", json!({ "id": id.to_string(), "reason": reason }));
            inner.hold = Some(reason);
        }
    }

    fn release_slot(&self, id: RunId, slot: &Path, line: &str) -> bool {
        match self.slots.release(slot, line) {
            Ok(()) => true,
            Err(e) => {
                self.audit.write(
                    "release-failed",
                    json!({
                        "id": id.to_string(),
                        "slot": slot.to_string_lossy(),
                        "lock_line": line,
                        "error": e,
                    }),
                );
                false
            }
        }
    }

    /// Records what the runner's start did.
    fn after_start(&self, inner: &mut Inner, id: RunId, started: std::result::Result<(), String>) {
        match started {
            Ok(()) => match inner.store.meta(id) {
                // A run that already ended through its completion stays ended.
                Ok(Some(meta)) if meta.state == State::Spawning => {
                    match inner
                        .store
                        .set_state(id, State::Running, Change::default(), unix_now())
                    {
                        Ok(meta) => {
                            self.audit.write(
                                "started",
                                json!({ "id": id.to_string(), "holder": meta.holder }),
                            );
                            self.changed.notify_all();
                        }
                        Err(e) => self.error("recording a start", &e),
                    }
                }
                Ok(_) => {}
                Err(e) => self.error("reading a started run", &e),
            },
            Err(reason) => {
                self.end_locked(inner, id, End::Failed(format!("start failed: {reason}")));
            }
        }
    }

    fn end(&self, id: RunId, end: End) {
        let mut inner = self.lock();
        self.end_locked(&mut inner, id, end);
    }

    fn end_locked(&self, inner: &mut Inner, id: RunId, end: End) {
        if let Err(e) = self.try_end(inner, id, end) {
            self.error(&format!("ending run {id}"), &e);
        }
        self.changed.notify_all();
    }

    /// Records the end, frees the slot by its exact line, records the ended notice and sweeps.
    fn try_end(&self, inner: &mut Inner, id: RunId, end: End) -> Result<()> {
        let now = unix_now();
        let meta = inner
            .store
            .meta(id)?
            .ok_or_else(|| anyhow!("run {id} has no meta"))?;
        if meta.state.is_finished() {
            return Ok(());
        }
        if meta.state == State::Spawning && matches!(end, End::Exit(_)) {
            inner
                .store
                .set_state(id, State::Running, Change::default(), now)?;
        }
        let (state, change) = match end {
            End::Exit(0) => (
                State::Ok,
                Change {
                    code: Some(0),
                    ..Change::default()
                },
            ),
            End::Exit(code) => (
                State::Failed,
                Change {
                    code: Some(code),
                    ..Change::default()
                },
            ),
            End::Failed(reason) => (
                State::Failed,
                Change {
                    reason: Some(reason),
                    ..Change::default()
                },
            ),
        };
        let meta = inner.store.set_state(id, state, change, now)?;
        if let (Some(slot), Some(line)) = (&meta.slot, &meta.lock_line)
            && self.release_slot(id, slot, line)
        {
            inner.store.mark_released(id, now)?;
        }
        self.audit.write(
            "ended",
            json!({
                "id": id.to_string(),
                "holder": meta.holder,
                "state": meta.state.as_str(),
                "code": meta.code,
                "reason": meta.reason,
                "duration_secs": meta.started_at.map(|s| now.saturating_sub(s)),
            }),
        );
        if let Err(e) = inner
            .outbox
            .enqueue(&self.config, &meta, EventKind::Ended, now)
        {
            self.audit.write(
                "notice-error",
                json!({ "id": id.to_string(), "kind": "ended", "error": format!("{e:#}") }),
            );
        }
        self.sweep(inner, now);
        Ok(())
    }

    fn sweep(&self, inner: &mut Inner, now: u64) {
        match inner.store.sweep(now, &Limits::default()) {
            Ok(swept) => {
                if !(swept.outputs.is_empty() && swept.runs.is_empty() && swept.keys.is_empty()) {
                    let outputs: Vec<String> = swept.outputs.iter().map(RunId::to_string).collect();
                    let runs: Vec<String> = swept.runs.iter().map(RunId::to_string).collect();
                    self.audit.write(
                        "swept",
                        json!({ "outputs": outputs, "runs": runs, "keys": swept.keys.len() }),
                    );
                }
            }
            Err(e) => self.error("sweeping the store", &e),
        }
        let held: Vec<RunId> = match inner.store.runs() {
            Ok(runs) => runs.iter().map(|m| m.id).collect(),
            Err(e) => {
                self.error("listing runs for the notice prune", &e);
                return;
            }
        };
        if let Err(e) = inner.outbox.prune(now, NOTICE_KEEP_SECS, &held) {
            self.error("pruning notices", &e);
        }
    }

    /// Blocks until run `id` ends, its timeout passes or the service stops, sending a progress
    /// line every `status_every`. A stop ends the wait with no line, so the client reads the
    /// service as gone. A timeout too far off to count is no deadline.
    fn wait(&self, conn: &mut Conn, id: RunId, timeout: Option<Duration>) -> io::Result<()> {
        let started = Instant::now();
        let deadline = timeout.and_then(|t| started.checked_add(t));
        let mut next_status = started + self.status_every;
        let mut inner = self.lock();
        inner.waiters += 1;
        let reply = loop {
            let meta = match inner.store.meta(id) {
                Ok(Some(meta)) => meta,
                Ok(None) => {
                    break Some(Reply::Error {
                        message: format!("there is no run {id}"),
                    });
                }
                Err(e) => break Some(error_reply(&e)),
            };
            if meta.state.is_finished() {
                break Some(end_reply(&meta));
            }
            if self.stopping.load(Ordering::SeqCst) {
                break None;
            }
            let now = Instant::now();
            if deadline.is_some_and(|d| now >= d) {
                break Some(Reply::Timeout {
                    id,
                    state: meta.state,
                });
            }
            if now >= next_status {
                next_status = now + self.status_every;
                let hold = match inner.queue.iter().position(|q| *q == id) {
                    Some(0) => inner.hold.clone(),
                    Some(ahead) => Some(format!("queued behind {ahead} runs")),
                    None => None,
                };
                let line = Reply::Waiting {
                    id,
                    state: meta.state,
                    hold,
                };
                drop(inner);
                let sent = conn.send(&line);
                inner = self.lock();
                if sent.is_err() {
                    break None;
                }
                continue;
            }
            let until = deadline.map_or(next_status, |d| d.min(next_status));
            inner = self
                .changed
                .wait_timeout(inner, until.saturating_duration_since(now))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        };
        inner.waiters -= 1;
        drop(inner);
        match reply {
            Some(reply) => conn.send(&reply),
            None => Err(io::Error::other("the wait ended without an end line")),
        }
    }

    fn result(&self, id: RunId) -> Result<Reply> {
        let inner = self.lock();
        let meta = inner
            .store
            .meta(id)?
            .ok_or_else(|| anyhow!("there is no run {id}"))?;
        Ok(if meta.state.is_finished() {
            Reply::RunResult {
                meta: Box::new(meta),
            }
        } else {
            Reply::NotFinished {
                id,
                state: meta.state,
            }
        })
    }

    fn list(&self) -> Result<Reply> {
        let inner = self.lock();
        let now = unix_now();
        let runs = inner.store.runs()?;
        let by_id: HashMap<RunId, &Meta> = runs.iter().map(|m| (m.id, m)).collect();
        let running = runs
            .iter()
            .filter(|m| matches!(m.state, State::Admitting | State::Spawning | State::Running))
            .map(|m| RunRow::of(m, now))
            .collect();
        let lost = runs
            .iter()
            .filter(|m| m.state == State::Lost && m.lock_released_at.is_none())
            .map(|m| RunRow::of(m, now))
            .collect();
        let queued = inner
            .queue
            .iter()
            .filter_map(|id| by_id.get(id))
            .map(|m| RunRow::of(m, now))
            .collect();
        let mut finished: Vec<&Meta> = runs.iter().filter(|m| m.state.is_finished()).collect();
        finished.sort_by_key(|m| std::cmp::Reverse((m.ended_at.unwrap_or(0), m.id)));
        let finished = finished
            .into_iter()
            .take(FINISHED_SHOWN)
            .map(|m| RunRow::of(m, now))
            .collect();
        let hold = if inner.queue.is_empty() {
            self.slots.hold()
        } else {
            inner.hold.clone()
        };
        Ok(Reply::List {
            view: ListView {
                serving_pid: std::process::id(),
                hold,
                waiters: inner.waiters,
                running,
                queued,
                lost,
                finished,
            },
        })
    }

    /// The holder's owed notices as they stand; a look marks nothing.
    fn notices(&self, holder: &str) -> Result<Reply> {
        if !valid_holder(holder) {
            return Ok(Reply::Denied {
                reason: format!("holder {holder:?} is not a holder name"),
            });
        }
        let records = self.lock().outbox.owed(holder)?;
        Ok(Reply::Notices { records })
    }

    /// Hands the holder's owed notices to its client to write; each pending one is marked maybe
    /// sent.
    fn claim_notices(&self, holder: &str) -> Result<Reply> {
        if !valid_holder(holder) {
            return Ok(Reply::Denied {
                reason: format!("holder {holder:?} is not a holder name"),
            });
        }
        let mut inner = self.lock();
        let records = inner.outbox.hand_out(holder, unix_now())?;
        if !records.is_empty() {
            self.audit.write(
                "notices-handed-out",
                json!({
                    "holder": holder,
                    "events": records.iter().map(|r| r.event.id.to_string()).collect::<Vec<_>>(),
                }),
            );
        }
        Ok(Reply::Notices { records })
    }

    fn report(&self, event: EventId, holder: &str, report: ClientReport) -> Reply {
        let (name, detail) = match &report {
            ClientReport::Delivered { item_id } => ("notice-acked", json!({ "item": item_id })),
            ClientReport::Uncertain { reason } => ("notice-uncertain", json!({ "reason": reason })),
        };
        // "event" names the audit line itself, so the notice goes under its own key.
        let fields = json!({ "notice": event.to_string(), "holder": holder });
        let reported = {
            let mut inner = self.lock();
            inner.outbox.report(&event, holder, report, unix_now())
        };
        match reported {
            Ok(delivery) => {
                self.audit.write(name, with(&fields, detail));
                Reply::NoticeSettled { event, delivery }
            }
            Err(e) => {
                let reason = format!("{e:#}");
                self.audit.write(
                    "notice-report-denied",
                    with(&fields, json!({ "reason": reason })),
                );
                Reply::Denied { reason }
            }
        }
    }

    fn error(&self, what: &str, e: &anyhow::Error) {
        self.audit
            .write("error", json!({ "what": what, "error": format!("{e:#}") }));
    }
}

fn schedule(shared: &Arc<Shared>) {
    let mut inner = shared.lock();
    loop {
        if shared.stopping.load(Ordering::SeqCst) {
            return;
        }
        match shared.admit_head(&mut inner) {
            Ok(Some((run, done))) => {
                drop(inner);
                let id = run.id;
                *shared.starting.lock().unwrap_or_else(|e| e.into_inner()) = Some((id, false));
                // Outside the lock: the runner may report the end before it returns. A runner that
                // panics fails its run and leaves the scheduler running.
                let started =
                    panic::catch_unwind(AssertUnwindSafe(|| shared.runner.start(run, done)))
                        .unwrap_or_else(|_| Err("the runner panicked".into()));
                let dropped = shared
                    .starting
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take()
                    .is_some_and(|(_, dropped)| dropped);
                inner = shared.lock();
                if dropped && started.is_ok() {
                    shared.end_locked(&mut inner, id, End::Failed(DROPPED.into()));
                } else {
                    shared.after_start(&mut inner, id, started);
                }
                continue;
            }
            Ok(None) => {}
            Err(e) => shared.error("admitting the queue's head", &e),
        }
        inner = shared
            .changed
            .wait_timeout(inner, TICK)
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
}

fn accept_loop(shared: &Arc<Shared>, listener: &UnixListener) {
    for conn in listener.incoming() {
        if shared.stopping.load(Ordering::SeqCst) {
            return;
        }
        match conn {
            Ok(stream) => {
                let conn_shared = Arc::clone(shared);
                let spawned = thread::Builder::new()
                    .name("heavy-conn".into())
                    .spawn(move || serve_conn(&conn_shared, stream));
                if let Err(e) = spawned {
                    shared.error("starting a connection thread", &anyhow::Error::from(e));
                }
            }
            Err(e) => shared.error("accepting a connection", &anyhow::Error::from(e)),
        }
    }
}

fn serve_conn(shared: &Arc<Shared>, stream: UnixStream) {
    let (peer_uid, peer_pid) = match peer_ids(&stream) {
        Ok(ids) => ids,
        Err(e) => {
            shared.audit.write(
                "connect-denied",
                json!({ "reason": format!("cannot read the peer's uid: {e}") }),
            );
            return;
        }
    };
    if !peer_allowed(peer_uid, shared.peer_uid) {
        shared.audit.write(
            "connect-denied",
            json!({
                "reason": format!("peer uid {peer_uid}"),
                "peer_uid": peer_uid,
                "peer_pid": peer_pid,
            }),
        );
        return;
    }
    if stream.set_write_timeout(Some(WRITE_TIMEOUT)).is_err() {
        return;
    }
    let Ok(read_half) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(LineDeadline::new(read_half, protocol::HANDSHAKE));
    let mut conn = Conn {
        out: stream,
        peer_uid,
        peer_pid,
    };
    let Ok(Some(line)) = next_line(&mut reader) else {
        return;
    };
    match protocol::parse::<Hello>(&line) {
        Ok(Hello { hello }) if hello == protocol::VERSION => {
            if conn
                .send(&Reply::Hello {
                    hello: protocol::VERSION,
                })
                .is_err()
            {
                return;
            }
        }
        Ok(Hello { hello }) => {
            let _ = conn.send(&Reply::Refused {
                reason: format!(
                    "rebuild heavy: the client speaks protocol {hello}, this service {}",
                    protocol::VERSION
                ),
            });
            return;
        }
        Err(e) => {
            let _ = conn.send(&Reply::Refused {
                reason: format!("rebuild heavy: the first line is not a hello ({e})"),
            });
            return;
        }
    }
    loop {
        let line = match next_line(&mut reader) {
            Ok(Some(line)) => line,
            Ok(None) => return,
            Err(e) if e.kind() == ErrorKind::InvalidData => {
                let _ = conn.send(&Reply::Error {
                    message: e.to_string(),
                });
                return;
            }
            Err(_) => return,
        };
        let op = match protocol::parse::<Op>(&line) {
            Ok(op) => op,
            Err(e) => {
                let reply = Reply::Error {
                    message: format!("not a request: {e}"),
                };
                if conn.send(&reply).is_err() {
                    return;
                }
                continue;
            }
        };
        if handle(shared, &mut conn, op).is_err() {
            return;
        }
    }
}

/// A connection's read half that gives each line `limit` in all, however slowly its bytes come.
struct LineDeadline {
    stream: UnixStream,
    limit: Duration,
    until: Instant,
}

impl LineDeadline {
    fn new(stream: UnixStream, limit: Duration) -> Self {
        Self {
            stream,
            limit,
            until: Instant::now() + limit,
        }
    }

    fn restart(&mut self) {
        self.until = Instant::now() + self.limit;
    }
}

impl Read for LineDeadline {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::Error::new(
                ErrorKind::TimedOut,
                "a line took longer than its read deadline",
            ));
        }
        self.stream.set_read_timeout(Some(left))?;
        self.stream.read(buf).map_err(|e| {
            // A read timeout shows as WouldBlock on macOS.
            if e.kind() == ErrorKind::WouldBlock {
                io::Error::new(
                    ErrorKind::TimedOut,
                    "a line took longer than its read deadline",
                )
            } else {
                e
            }
        })
    }
}

/// Reads one line within a fresh deadline.
fn next_line(reader: &mut BufReader<LineDeadline>) -> io::Result<Option<String>> {
    reader.get_mut().restart();
    protocol::read_line(reader)
}

fn handle(shared: &Arc<Shared>, conn: &mut Conn, op: Op) -> io::Result<()> {
    let reply = match op {
        Op::Submit {
            holder,
            key,
            checkout,
            argv,
            env,
        } => {
            let request = Request {
                holder,
                key,
                checkout,
                argv,
                env,
            };
            shared
                .submit(&request, conn)
                .unwrap_or_else(|e| error_reply(&e))
        }
        Op::Wait { id, timeout_secs } => {
            return shared.wait(conn, id, timeout_secs.map(Duration::from_secs));
        }
        Op::RunResult { id } => shared.result(id).unwrap_or_else(|e| error_reply(&e)),
        Op::List => shared.list().unwrap_or_else(|e| error_reply(&e)),
        Op::Notices { holder } => shared.notices(&holder).unwrap_or_else(|e| error_reply(&e)),
        Op::NoticesClaim { holder } => shared
            .claim_notices(&holder)
            .unwrap_or_else(|e| error_reply(&e)),
        Op::NoticeAck {
            event,
            holder,
            item,
        } => {
            if item.is_empty()
                || item.len() > ITEM_MAX
                || !item.bytes().all(|b| b.is_ascii_graphic())
            {
                Reply::Denied {
                    reason: format!(
                        "item {item:?} is not 1 to {ITEM_MAX} printable characters with no space"
                    ),
                }
            } else {
                shared.report(event, &holder, ClientReport::Delivered { item_id: item })
            }
        }
        Op::NoticeUncertain {
            event,
            holder,
            reason,
        } => {
            if reason.trim().is_empty() || reason.len() > REASON_MAX {
                Reply::Denied {
                    reason: format!("a reason needs 1 to {REASON_MAX} characters"),
                }
            } else {
                shared.report(event, &holder, ClientReport::Uncertain { reason })
            }
        }
    };
    conn.send(&reply)
}

fn end_reply(meta: &Meta) -> Reply {
    Reply::End {
        id: meta.id,
        state: meta.state,
        code: meta.code,
        reason: meta.reason.clone(),
    }
}

fn error_reply(e: &anyhow::Error) -> Reply {
    Reply::Error {
        message: format!("{e:#}"),
    }
}

/// The digest a same-key resubmit must match. It is stored, and an admitted request carries only
/// the allowed env keys, none of them a secret.
fn request_hash(request: &Request) -> String {
    let canonical = json!({
        "holder": request.holder,
        "key": request.key,
        "checkout": request.checkout.to_string_lossy(),
        "argv": request.argv,
        "env": request.env,
    });
    let bytes = serde_json::to_vec(&canonical).unwrap_or_default();
    Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `base` with `extra`'s fields added.
fn with(base: &Value, extra: Value) -> Value {
    let mut merged = base.clone();
    if let (Value::Object(target), Value::Object(fields)) = (&mut merged, extra) {
        target.extend(fields);
    }
    merged
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn effective_uid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

/// `getsockopt` level and option for a local socket's peer pid, from `<sys/un.h>`.
const SOL_LOCAL: libc::c_int = 0;
const LOCAL_PEERPID: libc::c_int = 0x002;

/// The peer's effective uid, and its pid when the kernel gives it.
fn peer_ids(stream: &UnixStream) -> io::Result<(u32, Option<i32>)> {
    let fd = stream.as_raw_fd();
    let (mut uid, mut gid) = (0, 0);
    // SAFETY: both pointers are to live locals, as getpeereid(3) needs.
    if unsafe { libc::getpeereid(fd, &mut uid, &mut gid) } == -1 {
        return Err(io::Error::last_os_error());
    }
    let mut pid: libc::pid_t = 0;
    let mut len = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
    // SAFETY: getsockopt writes at most `len` bytes into a live local.
    let rc = unsafe {
        libc::getsockopt(
            fd,
            SOL_LOCAL,
            LOCAL_PEERPID,
            (&raw mut pid).cast(),
            &mut len,
        )
    };
    Ok((uid, (rc == 0).then_some(pid)))
}

/// `audit.jsonl`, renamed to `audit.jsonl.1` once it passes 16 MiB.
struct Audit {
    path: PathBuf,
    write: Mutex<()>,
}

impl Audit {
    fn new(state_dir: &Path) -> Self {
        Self {
            path: state_dir.join(AUDIT_FILE),
            write: Mutex::new(()),
        }
    }

    fn write(&self, event: &str, fields: Value) {
        let mut line = Map::new();
        line.insert("time".into(), json!(unix_now()));
        line.insert("event".into(), json!(event));
        if let Value::Object(fields) = fields {
            line.extend(fields);
        }
        let mut bytes = serde_json::to_vec(&Value::Object(line)).unwrap_or_default();
        bytes.push(b'\n');
        let _guard = self.write.lock().unwrap_or_else(|e| e.into_inner());
        if let Err(e) = self.append(&bytes) {
            eprintln!(
                "heavy: cannot write the audit log {}: {e}",
                self.path.display()
            );
        }
    }

    fn append(&self, bytes: &[u8]) -> io::Result<()> {
        if fs::metadata(&self.path).is_ok_and(|m| m.len() >= AUDIT_ROTATE_BYTES) {
            fs::rename(&self.path, self.path.with_extension("jsonl.1"))?;
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&self.path)?;
        file.write_all(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_served_uid_is_allowed() {
        assert!(peer_allowed(501, 501));
        assert!(!peer_allowed(502, 501));
        assert!(!peer_allowed(0, 501));
    }

    #[test]
    fn the_request_hash_covers_env_values_and_argv() {
        let request = Request {
            holder: "ada".into(),
            key: "k".into(),
            checkout: "/repo/lanes/wt-ada".into(),
            argv: vec!["cargo".into(), "check".into(), "--locked".into()],
            env: [("RUST_LOG".to_string(), "info".to_string())].into(),
        };
        let mut other_env = request.clone();
        other_env.env.insert("RUST_LOG".into(), "debug".into());
        let mut other_argv = request.clone();
        other_argv.argv.push("--lib".into());
        assert_eq!(request_hash(&request), request_hash(&request.clone()));
        assert_ne!(request_hash(&request), request_hash(&other_env));
        assert_ne!(request_hash(&request), request_hash(&other_argv));
    }

    #[test]
    fn the_audit_log_rotates_once_it_reaches_its_cap() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(AUDIT_FILE);
        fs::File::create(&path)
            .unwrap()
            .set_len(AUDIT_ROTATE_BYTES)
            .unwrap();
        Audit::new(dir.path()).write("x", json!({}));
        let rotated = dir.path().join(format!("{AUDIT_FILE}.1"));
        assert_eq!(fs::metadata(&rotated).unwrap().len(), AUDIT_ROTATE_BYTES);
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), 1, "{text}");
        assert!(text.contains("\"event\":\"x\""), "{text}");
    }

    #[test]
    fn a_line_that_trickles_in_past_its_deadline_is_cut_off() {
        let (mut writer, reader) = UnixStream::pair().unwrap();
        let trickle = thread::spawn(move || {
            // One byte every 50 ms, never a newline: each read alone is quick.
            for _ in 0..40 {
                if writer.write_all(b"a").is_err() {
                    return;
                }
                thread::sleep(Duration::from_millis(50));
            }
        });
        let mut reader = BufReader::new(LineDeadline::new(reader, Duration::from_millis(300)));
        let started = Instant::now();
        let err = next_line(&mut reader).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::TimedOut, "{err}");
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "{:?}",
            started.elapsed()
        );
        drop(reader);
        trickle.join().unwrap();
    }
}
