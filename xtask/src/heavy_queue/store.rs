//! The heavy queue's run store: the id counter, each run's folder and meta, the key records that
//! make a submit idempotent, restart recovery and the sweep.
//!
//! Layout under the config's `state_dir`: `state/next_id`, `state/epoch` (the epoch and the run
//! number its counter had reached), `state/service_id` (the id every slot lock line of this
//! service carries, [`ServiceId`]),
//! `state/keys/<holder>/<key>.json`, and `runs/r<N>/` holding `meta.json` and the run's
//! `output.log`. Every write a later step relies
//! on is fsynced, and every rewrite goes through a temp file and a rename, so a crash leaves the old
//! bytes or the new, never half. Meta is the authority; a key record follows it.
//!
//! One service owns the store: [`Store::open`] needs an [`OpenKey`] that only
//! [`super::owned::open`] can make, so the store opens only with the outbox. It takes an exclusive
//! lock on `serve.lock` and holds it for the store's life; recovery runs only once the outbox's
//! lock is held too ([`Locked::recover`]). The `&mut self` methods keep that service's threads to
//! one writer. Nothing here starts a process or takes a slot lock: the caller
//! does that and records it here. Every time is unix seconds the caller passes in, so tests need no clock.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, DirBuilder, File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use super::durable;
use super::identity::{GrantRef, grants_match};
use super::outbox::NOTICES_DIR;
use super::owned::OpenKey;
use super::request::{Request, echo, valid_holder, valid_key};
use crate::heavy_run::QueueName;

/// A run's merged stdout and stderr, inside its run folder.
pub const OUTPUT_FILE: &str = "output.log";
/// Added to an output file's name to name the file beside it that holds the output file's device
/// and inode, and the hold file's. A side file, so the run record's format stays as an older
/// binary reads it.
const OUTPUT_ID_SUFFIX: &str = ".id";
/// The run's hold file beside its output: an empty file whose read-only open the run's child
/// inherits under a shared lock, so a later process can ask whether any copy of it still holds
/// that lock (`super::command_runner::hold_free_at`).
pub const HOLD_FILE: &str = "held.lock";
/// The folder of run folders, inside the state folder.
const RUNS_DIR: &str = "runs";
const META_FILE: &str = "meta.json";
const NEXT_ID_FILE: &str = "next_id";
/// The store's epoch: a random value, and the run counter's value when it was last written. A
/// counter found at open below that value, or missing, has started over, so the epoch is renewed
/// and a run number used again never repeats a notice's event id. Found so while the store is
/// open, it stops every new run until the counter is restored at or past that value, which
/// resumes numbering safely, or the next open renews the epoch.
const EPOCH_FILE: &str = "epoch";
const EPOCH_BYTES: usize = 16;
/// The service's id: made once, read at every open, and written into every slot lock line the
/// service takes, so a reader tells this service's locks from another's ([`ServiceId`]).
pub const SERVICE_ID_FILE: &str = "service_id";
const SERVICE_ID_BYTES: usize = 4;
const TEMP_SUFFIX: &str = ".tmp";
/// Held for a store's life, so a second service cannot recover runs the first still drives.
const SERVE_LOCK_FILE: &str = "serve.lock";

const HOUR: u64 = 3600;
/// An ended run's folder (its output, its meta) and its key record stay this many hours after the
/// run's end; the sweep removes them then. A queued or running run, or one whose slot lock is still
/// open, keeps everything.
pub const RUN_KEEP_HOURS: u64 = 48;
const RUN_KEEP_SECS: u64 = RUN_KEEP_HOURS * HOUR;

/// The rules a record's requester texts were written under. A run's meta and a notices file this
/// service writes carry it; one an older service wrote carries none (0). Only a record that
/// carries it may show a requester a reason built from a fixed head and a detail (a dispatch
/// denial, which names only checkout-relative files and key names; a start's fixed doubt; why the
/// scheduler stopped). A record without it shows only exactly known fixed texts, and a fixed
/// fallback for the rest, since an older service stored paths and argv in its texts.
pub const TEXTS: u32 = 1;
/// The end reason of a run a restart found running or spawning, or queued.
pub const RESTARTED: &str = "service restarted";
/// The end reason of a run a restart found admitting.
pub const RESTARTED_ADMITTING: &str = "service restarted while admitting";

/// A run's number; it shows as `r<N>` and names the run's folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RunId(pub u64);

impl fmt::Display for RunId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "r{}", self.0)
    }
}

/// The id of a run service: four random bytes, shown as 8 lowercase hex digits. Every slot lock
/// line the service takes carries it (`<holder> run=r<N> svc=<id>`), so the line says whose it is
/// when another run service shares the lock folders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ServiceId(pub u32);

impl fmt::Display for ServiceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:08x}", self.0)
    }
}

/// Whose a slot lock line is, as one store reads it: its service's id and its run counter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mine {
    pub service: ServiceId,
    /// [`Store::issued_below`] when this was read.
    pub issued_below: u64,
}

impl Mine {
    /// Whether a whole holder line that names run `id`, with the service id `service` when it
    /// carries one, is this store's own. A line with this service's id is, whatever its number:
    /// only this service writes that id, so no counter guard is needed. A line with another id is
    /// another service's. A line with no id, as this store wrote before its lines carried one,
    /// cannot say whose it is, so it is this store's only when it names a number the store gave
    /// out, below its counter.
    pub fn owns(self, id: RunId, service: Option<u32>) -> bool {
        match service {
            Some(service) => service == self.service.0,
            None => self.issued(id),
        }
    }

    /// Whether this store gave out run `id`'s number: it is below the counter.
    pub fn issued(self, id: RunId) -> bool {
        id.0 < self.issued_below
    }
}

impl RunId {
    /// The holder text of this run with no service id: the form of a line this store wrote
    /// before its lines carried one, which still reads as its own ([`Mine::owns`]).
    pub fn lock_holder(self, holder: &str) -> String {
        format!("{holder} run={self}")
    }

    /// The holder text this run takes its slot under, carrying `service`'s id, so a restart can
    /// find its lock by line and a reader can tell it from another service's.
    pub fn service_lock_holder(self, holder: &str, service: ServiceId) -> String {
        format!("{} svc={service}", self.lock_holder(holder))
    }

    /// Whether `name` names this run: its number in the one spelling the store writes, so a
    /// name with `r01` never names `r1`.
    pub fn is_named_by(self, name: &QueueName<'_>) -> bool {
        name.run.is_some_and(|run| run == self.0.to_string())
    }

    /// Whether `line` is a whole holder line of this run of `holder` that `mine` owns: one with
    /// this service's id, or one with no id, as this store wrote before ([`Mine::owns`]). A line
    /// with another service's id is that service's.
    pub fn owns_line(self, line: &str, holder: &str, mine: Mine) -> bool {
        lock_line_name(line).is_some_and(|name| {
            name.holder == holder && self.is_named_by(&name) && mine.owns(self, name.service)
        })
    }

    /// Whether `line` is a whole holder line of this run of `holder`, whatever service id it
    /// carries. Only for the line a record of this store names: this store's own take wrote those
    /// bytes, under its id of that time, which may since have been replaced. A line found by a
    /// search of the locks needs [`RunId::owns_line`].
    pub fn is_line_of(self, line: &str, holder: &str) -> bool {
        lock_line_name(line).is_some_and(|name| name.holder == holder && self.is_named_by(&name))
    }

    fn from_folder_name(name: &str) -> Option<Self> {
        let n: u64 = name.strip_prefix('r')?.parse().ok()?;
        // Only the one spelling the store writes, so `r01` is never read as `r1`.
        (format!("r{n}") == name).then_some(Self(n))
    }
}

/// Where a run is. The first four are live; the rest are finished and never change again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    Queued,
    /// Written before the slot is taken, so a restart knows a lock may carry this run's line.
    Admitting,
    /// Written before the spawn, so a restart knows a child may exist.
    Spawning,
    Running,
    Ok,
    Failed,
    Cancelled,
    Lost,
}

impl State {
    pub const ALL: [State; 8] = [
        State::Queued,
        State::Admitting,
        State::Spawning,
        State::Running,
        State::Ok,
        State::Failed,
        State::Cancelled,
        State::Lost,
    ];

    pub fn is_finished(self) -> bool {
        matches!(
            self,
            State::Ok | State::Failed | State::Cancelled | State::Lost
        )
    }

    pub fn as_str(self) -> &'static str {
        match self {
            State::Queued => "queued",
            State::Admitting => "admitting",
            State::Spawning => "spawning",
            State::Running => "running",
            State::Ok => "ok",
            State::Failed => "failed",
            State::Cancelled => "cancelled",
            State::Lost => "lost",
        }
    }

    /// Whether a run in this state may move to `next`. A live state may also stay put, so its
    /// fields can be filled in; a finished state never moves.
    pub fn may_become(self, next: State) -> bool {
        if self == next {
            return !self.is_finished();
        }
        match self {
            State::Queued => matches!(next, State::Admitting | State::Cancelled),
            // Back to queued when the slot was not free after all. Leaving admitting for queued or a
            // finished state needs the slot lock released first (`Store::set_state`).
            State::Admitting => matches!(
                next,
                State::Queued | State::Spawning | State::Cancelled | State::Lost
            ),
            State::Spawning | State::Running => {
                let ran = self == State::Running;
                matches!(next, State::Failed | State::Cancelled | State::Lost)
                    || (ran && next == State::Ok)
                    || (!ran && next == State::Running)
            }
            _ => false,
        }
    }
}

impl fmt::Display for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What a submit asks for, as the store keeps it. Env values are never kept, only key names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunSpec {
    pub holder: String,
    pub key: String,
    /// The session the issuer bound the submitting credential to.
    pub session: String,
    /// The grant the issuer bound the submitting credential to, if any.
    pub grant: Option<GrantRef>,
    /// The caller's digest of the whole request; a same-key submit must match it. It is stored,
    /// so it must never cover a secret value.
    pub request_hash: String,
    pub checkout: PathBuf,
    pub argv: Vec<String>,
    pub env_keys: Vec<String>,
}

impl RunSpec {
    pub fn from_request(
        request: &Request,
        session: impl Into<String>,
        grant: Option<GrantRef>,
        request_hash: impl Into<String>,
    ) -> Self {
        Self {
            holder: request.holder.clone(),
            key: request.key.clone(),
            session: session.into(),
            grant,
            request_hash: request_hash.into(),
            checkout: request.checkout.clone(),
            argv: request.argv.clone(),
            env_keys: request.env.keys().cloned().collect(),
        }
    }
}

/// A run's `meta.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Meta {
    pub id: RunId,
    pub holder: String,
    pub key: String,
    /// The session that submitted the run. Only it may wait on the run, read its result or settle
    /// its notices. A meta written before sessions were recorded has none, and then no session may.
    #[serde(default)]
    pub session: Option<String>,
    /// The grant the run was submitted under. Only a principal whose grant has the same authority
    /// may see the run, and its notices go to the grant's card. A meta written before grants were
    /// recorded has none, and then only a principal with no grant may see it. It is left out when
    /// there is none, so such a meta keeps the fields it had.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grant: Option<GrantRef>,
    /// The store epoch the run was submitted under; its notices' event ids carry it. A meta
    /// written before epochs were recorded has none, and then it gets no notice.
    #[serde(default)]
    pub epoch: Option<String>,
    pub request_hash: String,
    pub checkout: PathBuf,
    pub argv: Vec<String>,
    /// The names of the env keys the request added; never their values.
    pub env_keys: Vec<String>,
    pub state: State,
    /// Why the run ended without an exit of its own, such as a service restart.
    pub reason: Option<String>,
    /// The live state a restart found the run in.
    pub interrupted: Option<State>,
    pub submitted_at: u64,
    pub slot: Option<PathBuf>,
    /// The exact holder line written into the slot's lock, which alone may release it.
    pub lock_line: Option<String>,
    pub lock_released_at: Option<u64>,
    /// Why the slot lock is kept after the run's end: nothing affirmed that no work of the run
    /// remains. The lock stays open until [`Store::mark_released`] records it free.
    #[serde(default)]
    pub held: Option<String>,
    /// Proof, recorded when the service learned it, that no work of the run can still use its
    /// slot lock. Only with it may an operator's reconcile free a held lock.
    #[serde(default)]
    pub evidence: Option<SlotEvidence>,
    pub child_pid: Option<i32>,
    pub pgid: Option<i32>,
    /// The child's start time as read from the process table, to tell a reused pid apart.
    pub child_start_time: Option<u64>,
    pub started_at: Option<u64>,
    pub ended_at: Option<u64>,
    pub code: Option<i32>,
    /// The submitting holder has its output; an ok run's output may go.
    pub acked: bool,
    /// When the output was removed; meta stays so `result` still answers.
    pub output_removed_at: Option<u64>,
    /// [`TEXTS`] for a record this service wrote; 0 for one an older service wrote. It is never
    /// rewritten, so an older record keeps showing only its known fixed texts.
    #[serde(default)]
    pub texts: u32,
    /// The run is an operator job started beside ordinary runs. A restart holds a leftover job
    /// beside only with this record, so doubt holds strictly. It is left out when false, so a
    /// meta of any other run keeps the fields it had.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub beside: bool,
    /// The run is an operator job's. The job's first admitting write records it, so a restart
    /// that finds the run admitting knows it is a job's even once its operator left the config.
    /// It is left out when false, and a record written without it reads as false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub job: bool,
}

impl Meta {
    fn queued(id: RunId, spec: &RunSpec, epoch: &str, now: u64) -> Self {
        Self {
            id,
            holder: spec.holder.clone(),
            key: spec.key.clone(),
            session: Some(spec.session.clone()),
            grant: spec.grant.clone(),
            epoch: Some(epoch.to_string()),
            request_hash: spec.request_hash.clone(),
            checkout: spec.checkout.clone(),
            argv: spec.argv.clone(),
            env_keys: spec.env_keys.clone(),
            state: State::Queued,
            reason: None,
            interrupted: None,
            submitted_at: now,
            slot: None,
            lock_line: None,
            lock_released_at: None,
            held: None,
            evidence: None,
            child_pid: None,
            pgid: None,
            child_start_time: None,
            started_at: None,
            ended_at: None,
            code: None,
            acked: false,
            output_removed_at: None,
            texts: TEXTS,
            beside: false,
            job: false,
        }
    }

    /// A slot lock may still carry this run's line, so the run's record must stay until it is
    /// freed. An admission may have taken the lock before meta recorded its line.
    pub fn lock_open(&self) -> bool {
        self.lock_released_at.is_none()
            && (self.lock_line.is_some()
                || self.held.is_some()
                || self.state == State::Admitting
                || self.interrupted == Some(State::Admitting))
    }

    /// Whether `session_id` submitted this run under a grant with the same authority as `grant`
    /// (see [`grants_match`]).
    pub fn owned_by(&self, session_id: &str, grant: Option<&GrantRef>) -> bool {
        self.submitted_by(session_id) && grants_match(self.grant.as_ref(), grant)
    }

    /// Whether `session_id` submitted this run, under whatever grant.
    pub fn submitted_by(&self, session_id: &str) -> bool {
        self.session.as_deref() == Some(session_id)
    }

    /// A run sent back to the queue holds no slot, and a new admission starts without one.
    fn clear_slot(&mut self) {
        self.slot = None;
        self.lock_line = None;
        self.lock_released_at = None;
        self.held = None;
        self.evidence = None;
    }
}

/// Affirmative proof that no work of a run can still use its slot lock, with the exact lock line
/// it was recorded against, so it never vouches for a replacement lock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum SlotEvidence {
    /// The service never called the runner: the admission failed first.
    RunnerNotInvoked {
        lock_line: String,
        at: u64,
        /// The admission's failure.
        why: String,
    },
    /// The runner was called, and affirmed that a step before any spawn failed, such as its
    /// dispatch check: no process, no file outside its own scratch, and its completion let go of.
    SpawnNotAttempted {
        lock_line: String,
        at: u64,
        /// The runner's reason, such as the dispatch check that failed.
        why: String,
    },
    /// The runner affirmed that the run ended and that none of its work remains.
    RunnerCompleted {
        lock_line: String,
        at: u64,
        /// The end the runner reported.
        outcome: String,
    },
}

impl SlotEvidence {
    /// The lock line this proof was recorded against.
    pub fn lock_line(&self) -> &str {
        match self {
            SlotEvidence::RunnerNotInvoked { lock_line, .. }
            | SlotEvidence::SpawnNotAttempted { lock_line, .. }
            | SlotEvidence::RunnerCompleted { lock_line, .. } => lock_line,
        }
    }

    /// One line for an operator.
    pub fn describe(&self) -> String {
        match self {
            SlotEvidence::RunnerNotInvoked { why, .. } => {
                format!("the runner was never invoked ({why})")
            }
            SlotEvidence::SpawnNotAttempted { why, .. } => {
                format!("the runner was invoked but spawn not attempted ({why})")
            }
            SlotEvidence::RunnerCompleted { outcome, .. } => {
                format!("the runner affirmed the run's end and that no work remains ({outcome})")
            }
        }
    }
}

/// `state/keys/<holder>/<key>.json`: what a resubmit of the same key gets back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyRecord {
    pub id: RunId,
    pub request_hash: String,
    pub state: State,
    pub code: Option<i32>,
    pub updated_at: u64,
}

/// A run folder whose record cannot be read or does not parse, such as a half-written file or
/// one naming a state this binary does not know. It is set aside, never guessed and never
/// deleted: its state is unknown, so its slot may be held, and its id and key stay taken until a
/// person repairs or removes the record by hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unreadable {
    /// The run's id, from its folder's name.
    pub id: RunId,
    /// The record's path.
    pub path: PathBuf,
    /// Why the read failed, naming the path.
    pub error: String,
    /// The holder and key of the key record that names this run, when one does and parses. Only
    /// [`Store::read_runs_owned`] reads it.
    pub owner: Option<(String, String)>,
}

/// Every run folder's record, read at one moment, oldest id first. A caller that needs every
/// record for safety reads `unreadable` too: `metas` alone is not complete while it has any.
#[derive(Debug, Clone, Default)]
pub struct Runs {
    pub metas: Vec<Meta>,
    pub unreadable: Vec<Unreadable>,
}

impl Runs {
    /// Every run's id, readable or set aside.
    pub fn ids(&self) -> impl Iterator<Item = RunId> + '_ {
        self.metas
            .iter()
            .map(|meta| meta.id)
            .chain(self.unreadable.iter().map(|bad| bad.id))
    }
}

/// What a submit did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Submitted {
    New(RunId),
    /// The same holder, key and request came before; nothing new was made.
    Existing {
        id: RunId,
        state: State,
        code: Option<i32>,
    },
}

#[derive(Debug)]
pub enum SubmitError {
    /// The holder or key cannot name a store folder.
    Invalid(String),
    KeyReused,
    /// The run counter is missing, unreadable or below the mark the epoch holds while the store is
    /// open, so a new run number could repeat one already given out in this epoch; or it is at its
    /// limit, so no number is left to give.
    Numbering(String),
    Store(anyhow::Error),
}

impl fmt::Display for SubmitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SubmitError::Invalid(why) => f.write_str(why),
            SubmitError::KeyReused => f.write_str("key reused with a different request"),
            SubmitError::Numbering(why) => f.write_str(why),
            SubmitError::Store(e) => write!(f, "{e:#}"),
        }
    }
}

impl std::error::Error for SubmitError {}

impl From<anyhow::Error> for SubmitError {
    fn from(e: anyhow::Error) -> Self {
        SubmitError::Store(e)
    }
}

/// Fields a state change fills in; `None` leaves a field as it was.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Change {
    pub slot: Option<PathBuf>,
    pub lock_line: Option<String>,
    pub child_pid: Option<i32>,
    pub pgid: Option<i32>,
    pub child_start_time: Option<u64>,
    pub code: Option<i32>,
    pub reason: Option<String>,
    /// Keeps the slot lock past the run's end, with why: see [`Meta::held`].
    pub held: Option<String>,
    /// See [`Meta::evidence`].
    pub evidence: Option<SlotEvidence>,
    /// Records the run as started beside: see [`Meta::beside`]. False leaves the record as it is.
    pub beside: bool,
    /// Records the run as an operator job's: see [`Meta::job`]. False leaves the record as it is.
    pub job: bool,
}

impl Change {
    fn apply(self, meta: &mut Meta) {
        let Change {
            slot,
            lock_line,
            child_pid,
            pgid,
            child_start_time,
            code,
            reason,
            held,
            evidence,
            beside,
            job,
        } = self;
        if slot.is_some() {
            meta.slot = slot;
        }
        if lock_line.is_some() {
            meta.lock_line = lock_line;
        }
        if child_pid.is_some() {
            meta.child_pid = child_pid;
        }
        if pgid.is_some() {
            meta.pgid = pgid;
        }
        if child_start_time.is_some() {
            meta.child_start_time = child_start_time;
        }
        if code.is_some() {
            meta.code = code;
        }
        if reason.is_some() {
            meta.reason = reason;
        }
        if held.is_some() {
            meta.held = held;
        }
        if evidence.is_some() {
            meta.evidence = evidence;
        }
        if beside {
            meta.beside = true;
        }
        if job {
            meta.job = true;
        }
    }
}

/// A run a restart ended that may still hold a slot or a process; the caller frees its lock once
/// the group is gone, then calls [`Store::mark_released`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leftover {
    pub id: RunId,
    pub holder: String,
    /// The live state the restart found it in, or the finished state of a run that ended but
    /// never released its lock.
    pub interrupted: State,
    /// The holder text this service takes this run's slot under now, with its id; a run taken
    /// before lines carried one holds the same text with no ` svc=`. Match a lock line with
    /// [`Leftover::owns_lock_line`].
    pub lock_holder: String,
    pub lock_line: Option<String>,
    pub slot: Option<PathBuf>,
    pub child_pid: Option<i32>,
    pub pgid: Option<i32>,
    pub child_start_time: Option<u64>,
    /// Whose a lock line is, as the store that found this run reads it.
    mine: Mine,
}

impl Leftover {
    fn of(meta: &Meta, mine: Mine) -> Self {
        Self {
            id: meta.id,
            holder: meta.holder.clone(),
            interrupted: meta.interrupted.unwrap_or(meta.state),
            lock_holder: meta.id.service_lock_holder(&meta.holder, mine.service),
            lock_line: meta.lock_line.clone(),
            slot: meta.slot.clone(),
            child_pid: meta.child_pid,
            pgid: meta.pgid,
            child_start_time: meta.child_start_time,
            mine,
        }
    }

    /// Whether a lock's holder line was written for this run, for a lock whose line meta missed.
    /// Only a whole line in heavy-run's form for this run's holder, with this service's id or
    /// none, counts, so `r1` never matches a line of `r12`, a line cut short is never taken as
    /// this run's, and another service's line is never this run's.
    pub fn owns_lock_line(&self, line: &str) -> bool {
        self.id.owns_line(line, &self.holder, self.mine)
    }
}

/// The queue name a whole holder line in heavy-run's form holds, read in its parts by
/// [`QueueName::parse`]: the name before the line's ` pid=` and ` token=`. `None` for any
/// other line, a line cut short among them.
pub fn lock_line_name(line: &str) -> Option<QueueName<'_>> {
    let (rest, _) = line.strip_suffix('\n')?.rsplit_once(" token=")?;
    let (name, _) = rest.rsplit_once(" pid=")?;
    if !crate::heavy_run::is_holder_line_of(line, name) {
        return None;
    }
    QueueName::parse(name)
}

/// How long finished things stay, and the total the run folders may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub ok_keep_secs: u64,
    /// Failed, lost and cancelled runs.
    pub finished_keep_secs: u64,
    /// Key records, and the meta of a finished run once its lock is free.
    pub key_keep_secs: u64,
    pub total_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            ok_keep_secs: RUN_KEEP_SECS,
            finished_keep_secs: RUN_KEEP_SECS,
            key_keep_secs: RUN_KEEP_SECS,
            total_bytes: 1 << 30,
        }
    }
}

/// What a sweep removed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Swept {
    /// Finished runs whose output was removed; their meta stays.
    pub outputs: Vec<RunId>,
    /// Whole run folders removed, meta included.
    pub runs: Vec<RunId>,
    /// Run folders with no meta: a submit that stopped before writing it, so nothing ran.
    pub orphans: Vec<RunId>,
    /// `(holder, key)` of each key record removed.
    pub keys: Vec<(String, String)>,
}

impl Swept {
    /// The service's one line for the run folders this sweep removed by age, or `None` when it
    /// removed none.
    pub fn line(&self) -> Option<String> {
        let n = self.runs.len();
        (n > 0).then(|| {
            let s = if n == 1 { "" } else { "s" };
            format!("heavy: removed {n} run log{s} older than {RUN_KEEP_HOURS} hours")
        })
    }
}

/// How far above the counter a slot lock with this service's id may name a run and still move
/// the counter there ([`Store::pass`]). The counter is written before a number is used, so such a
/// lock names a number above it only when the counter, the epoch file, the run's folder and its
/// notices were all lost, and then by at most the submits since the last of those marks. A million
/// submits is years of every session's runs on one machine. A line further above was not written
/// by this store's take, and moving the counter to it could use up every number left.
pub const PASS_MAX: u64 = 1_000_000;

pub struct Store {
    root: PathBuf,
    epoch: String,
    /// The lowest counter value this store may give out: every number below it was given out in
    /// this epoch, or was passed over when the epoch began.
    floor: u64,
    /// This service's id, which every slot lock line it takes carries.
    service: ServiceId,
    /// Why the service id file was replaced with a new id at open, when it could not be read.
    replaced_service_id: Option<String>,
    /// Numbers at or above the counter a take passes over: a lock with this service's id names
    /// each, too far above the counter for [`Store::pass`] to move it there. A run given one could
    /// take that stale lock for its own. Held in memory only; each start reads the locks again.
    skip: BTreeSet<u64>,
    /// The exclusive lock on `serve.lock`, unlocked when the store drops (an orderly release). A
    /// crash leaves it to the kernel, which frees it when the last copy of the descriptor closes.
    _serve_lock: ServeLock,
    /// The set-aside records [`Store::newly_set_aside`] has reported while they stay set aside.
    /// Held in memory only, so a new service reports each one again at its start.
    reported_set_aside: BTreeSet<RunId>,
    /// Stops a submit after this step, as a crash would, so tests reach each point through the
    /// public path.
    #[cfg(test)]
    crash_after: Option<CrashPoint>,
    /// Chosen writes of state changes that each fail once, so tests reach a partial write through
    /// the public path.
    #[cfg(test)]
    fail_write: Vec<FailWrite>,
    /// Chosen writes of state changes that each panic once, so tests end the calling thread
    /// outside every guarded call.
    #[cfg(test)]
    panic_write: Vec<FailWrite>,
    /// How many coming [`Store::mark_released`] writes fail, as an interruption there would.
    #[cfg(test)]
    fail_mark_released: usize,
}

/// Which write of a state change fails: meta's or the key record's.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WriteStep {
    Meta,
    KeyRecord,
}

/// The write [`Store::set_state`] fails once, instead of writing it.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FailWrite {
    /// The state the change moves the run into.
    pub(crate) into: State,
    /// Whether the change records a slot lock line.
    pub(crate) lock_line: bool,
    pub(crate) step: WriteStep,
}

/// A step of submit's write order a test may stop after.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CrashPoint {
    Counter,
    RunDir,
    Meta,
    KeyRecord,
}

/// A store whose `serve.lock` is held and whose recovery has not run yet.
pub struct Locked {
    store: Store,
    replaced_epoch: Option<String>,
}

impl Locked {
    /// Proof of the held `serve.lock`, for the outbox of the same folder.
    pub(super) fn held(&self) -> Held<'_> {
        self.store.held()
    }

    /// Why the epoch file was replaced with a new epoch, when it could not be read.
    pub fn replaced_epoch(&self) -> Option<&str> {
        self.replaced_epoch.as_deref()
    }

    /// Recovers what a previous service left. No run comes back runnable; the leftovers may still
    /// hold a slot or a process.
    pub(super) fn recover(self, now: u64) -> Result<(Store, Vec<Leftover>)> {
        let mut store = self.store;
        let leftovers = store.recover(now)?;
        Ok((store, leftovers))
    }
}

/// Proof that a live store holds `serve.lock` on its folder: only this module makes one, from a
/// store it borrows.
pub struct Held<'a> {
    root: &'a Path,
    epoch: &'a str,
}

impl Held<'_> {
    pub fn root(&self) -> &Path {
        self.root
    }

    /// The store's current epoch.
    pub fn epoch(&self) -> &str {
        self.epoch
    }
}

impl Store {
    /// Opens the store on `state_dir`, making its folders owner-only, and takes `serve.lock`.
    /// Recovery waits for [`Locked::recover`]. Fails, and changes no run, while another store
    /// holds the lock.
    pub(super) fn open(_key: OpenKey, state_dir: &Path) -> Result<Locked> {
        private_dir(state_dir)?;
        let serve_lock = take_serve_lock(state_dir)?;
        let state = state_dir.join("state");
        for dir in [state.clone(), state.join("keys"), state_dir.join(RUNS_DIR)] {
            private_dir(&dir)?;
        }
        let settled = settle_epoch(
            &state,
            &state_dir.join(RUNS_DIR),
            &state_dir.join(NOTICES_DIR),
        )?;
        let (service, replaced_service_id) = settle_service_id(&state)?;
        Ok(Locked {
            store: Self {
                root: state_dir.to_path_buf(),
                epoch: settled.epoch,
                floor: settled.floor,
                service,
                replaced_service_id,
                skip: BTreeSet::new(),
                _serve_lock: serve_lock,
                reported_set_aside: BTreeSet::new(),
                #[cfg(test)]
                crash_after: None,
                #[cfg(test)]
                fail_write: Vec::new(),
                #[cfg(test)]
                panic_write: Vec::new(),
                #[cfg(test)]
                fail_mark_released: 0,
            },
            replaced_epoch: settled.replaced,
        })
    }

    /// Proof of the held `serve.lock`, for the outbox of the same folder.
    pub(super) fn held(&self) -> Held<'_> {
        Held {
            root: &self.root,
            epoch: &self.epoch,
        }
    }

    /// The lock's descriptor, so a test can hold an incidental duplicate of it.
    #[cfg(test)]
    fn serve_lock_file(&self) -> &File {
        &self._serve_lock.0
    }

    /// The epoch every new run of this store is submitted under.
    pub fn epoch(&self) -> &str {
        &self.epoch
    }

    /// The lowest run number this store has not given out: every number it gave out is below it. A
    /// number at or above it was never this store's, so a slot lock that names one is another
    /// holder's, such as another run service's on the same disk.
    pub fn issued_below(&self) -> u64 {
        self.floor
    }

    /// This service's id, which every slot lock line it takes carries.
    pub fn service_id(&self) -> ServiceId {
        self.service
    }

    /// Whose a slot lock line is, read now: this service's id and the counter.
    pub fn mine(&self) -> Mine {
        Mine {
            service: self.service,
            issued_below: self.floor,
        }
    }

    /// Why the service id file was replaced with a new id at open, when it could not be read or
    /// did not hold an id.
    pub fn replaced_service_id(&self) -> Option<&str> {
        self.replaced_service_id.as_deref()
    }

    /// Keeps every number of `ids` from being given out again. Each is a run a slot lock with
    /// this service's id names, which this store gave out even when a lost counter and lost run
    /// folders no longer show it; a run given that number again could take that stale lock for its
    /// own. A number within [`PASS_MAX`] of the counter moves the counter past it, the epoch file
    /// written first, as a take writes it. A number further above moves nothing: a take passes
    /// over it instead, so a line any process can write never uses up the counter; so does the
    /// counter's last number. Those numbers are given back, so the start can name each. No line
    /// fails this: only a failed write does.
    pub fn pass(&mut self, ids: &BTreeSet<RunId>) -> Result<Vec<RunId>> {
        let base = self.floor;
        let above: Vec<u64> = ids.iter().map(|id| id.0).filter(|&n| n >= base).collect();
        let (near, far): (Vec<u64>, Vec<u64>) = above
            .into_iter()
            .partition(|&n| n - base <= PASS_MAX && n < u64::MAX);
        self.skip.extend(far.iter().copied());
        if let Some(after) = near.into_iter().max().map(|n| n + 1) {
            write_epoch(&self.state_dir().join(EPOCH_FILE), &self.epoch, after)?;
            write_atomic(
                &self.state_dir().join(NEXT_ID_FILE),
                format!("{after}\n").as_bytes(),
            )?;
            self.floor = after;
        }
        Ok(far.into_iter().map(RunId).collect())
    }

    fn state_dir(&self) -> PathBuf {
        self.root.join("state")
    }

    fn keys_dir(&self) -> PathBuf {
        self.state_dir().join("keys")
    }

    fn runs_dir(&self) -> PathBuf {
        self.root.join(RUNS_DIR)
    }

    pub fn run_dir(&self, id: RunId) -> PathBuf {
        self.runs_dir().join(id.to_string())
    }

    pub fn output_path(&self, id: RunId) -> PathBuf {
        output_path_in(&self.root, id)
    }

    fn meta_path(&self, id: RunId) -> PathBuf {
        self.run_dir(id).join(META_FILE)
    }

    fn key_path(&self, holder: &str, key: &str) -> PathBuf {
        self.keys_dir().join(holder).join(format!("{key}.json"))
    }

    /// Answers a resubmit from its key record, or makes a new run in the fixed write order:
    /// counter, run folder, meta, key record. The caller queues the run and replies after.
    pub fn submit(&mut self, spec: &RunSpec, now: u64) -> Result<Submitted, SubmitError> {
        self.submit_past(spec, now, &BTreeSet::new())
    }

    /// [`Store::submit`], whose take also passes over every number of `named`: the runs a
    /// standing slot lock with this service's id names now. A run given such a number would share
    /// it with that lock, which a line written after the start can name, so the caller reads the
    /// locks just before. The set serves this take only, so it holds one number per lock.
    pub fn submit_past(
        &mut self,
        spec: &RunSpec,
        now: u64,
        named: &BTreeSet<RunId>,
    ) -> Result<Submitted, SubmitError> {
        if !valid_holder(&spec.holder) {
            return Err(SubmitError::Invalid(format!(
                "holder {} is not 1 to 64 of [A-Za-z0-9._-] starting with no '-'",
                echo(&spec.holder)
            )));
        }
        if !valid_key(&spec.key) {
            return Err(SubmitError::Invalid(format!(
                "key {} is not 1 to 128 of [A-Za-z0-9._-]",
                echo(&spec.key)
            )));
        }
        if let Some(record) = self.key_record(&spec.holder, &spec.key)? {
            if record.request_hash != spec.request_hash {
                return Err(SubmitError::KeyReused);
            }
            return Ok(Submitted::Existing {
                id: record.id,
                state: record.state,
                code: record.code,
            });
        }
        let id = self.take_id(named)?;
        #[cfg(test)]
        self.crash_here(CrashPoint::Counter)?;
        self.create_run_dir(id)?;
        #[cfg(test)]
        self.crash_here(CrashPoint::RunDir)?;
        let meta = Meta::queued(id, spec, &self.epoch, now);
        self.write_meta(&meta)?;
        #[cfg(test)]
        self.crash_here(CrashPoint::Meta)?;
        if let Err(e) = self.sync_key(&meta, now, true) {
            // The caller never queues this run, so it must not stay behind as the holder's
            // active run or answer a resubmit.
            return Err(match self.undo_submit(&meta) {
                Ok(()) => e,
                Err(undo) => e.context(format!("and undoing run {id} failed: {undo:#}")),
            }
            .into());
        }
        #[cfg(test)]
        self.crash_here(CrashPoint::KeyRecord)?;
        Ok(Submitted::New(id))
    }

    /// Ends a submit at `point` with no undo, leaving the store as a crash there would.
    #[cfg(test)]
    fn crash_here(&self, point: CrashPoint) -> Result<(), SubmitError> {
        if self.crash_after == Some(point) {
            return Err(SubmitError::Store(anyhow!("test crash after {point:?}")));
        }
        Ok(())
    }

    /// Removes a run whose submit failed after its meta: its key record if it names this run,
    /// then its folder.
    fn undo_submit(&self, meta: &Meta) -> Result<()> {
        let key = self.key_path(&meta.holder, &meta.key);
        if read_json::<KeyRecord>(&key)?.is_some_and(|r| r.id == meta.id) {
            fs::remove_file(&key).with_context(|| format!("cannot remove {}", key.display()))?;
        }
        self.remove_run(meta.id)
    }

    /// Step 1: the next id, made durable before anything uses it, so no id is ever given twice.
    /// The epoch file records the new value first: a crash between the two writes leaves the
    /// counter below it, which renews the epoch at the next open. While the store is open, a
    /// counter that is missing, unreadable or below the epoch's mark (or below what this store
    /// already gave out) gives out nothing: only an open may renew the epoch, so numbering never
    /// starts over inside one epoch. A number in `skip` or in `named` is passed over.
    fn take_id(&mut self, named: &BTreeSet<RunId>) -> Result<RunId, SubmitError> {
        let path = self.state_dir().join(NEXT_ID_FILE);
        let refuse = |why: String| {
            SubmitError::Numbering(format!(
                "{why}; the store gives out no run number until its counter and epoch files are \
                 restored at or past the numbers already given out, or the service restarts and \
                 renews its epoch"
            ))
        };
        let next = match fs::read_to_string(&path) {
            Ok(text) => text
                .trim()
                .parse::<u64>()
                .map_err(|_| refuse(format!("{} does not hold a number", path.display())))?,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return Err(refuse(format!("{} is missing", path.display())));
            }
            Err(e) => return Err(refuse(format!("cannot read {}: {e}", path.display()))),
        };
        let epoch_path = self.state_dir().join(EPOCH_FILE);
        let mark = match read_epoch_file(&epoch_path) {
            Ok(Some(record)) if record.epoch == self.epoch => record.counter,
            Ok(Some(_)) => {
                return Err(refuse(format!(
                    "{} names another epoch than this store's",
                    epoch_path.display()
                )));
            }
            Ok(None) => return Err(refuse(format!("{} is missing", epoch_path.display()))),
            Err(e) => return Err(refuse(format!("{e:#}"))),
        };
        let floor = mark.max(self.floor);
        if next < floor {
            return Err(refuse(format!(
                "{} went back to {next}, below {floor}",
                path.display()
            )));
        }
        // No restore or restart helps here, so this refusal names no remedy.
        let at_limit = || {
            SubmitError::Numbering(format!(
                "{} is at its limit; the store has no run number left to give",
                path.display()
            ))
        };
        let mut next = next;
        // At most one step per passed number: `pass` adds one per slot lock, and `named` holds
        // one per slot lock.
        while self.skip.contains(&next) || named.contains(&RunId(next)) {
            next = next.checked_add(1).ok_or_else(at_limit)?;
        }
        let after = next.checked_add(1).ok_or_else(at_limit)?;
        write_epoch(&epoch_path, &self.epoch, after)?;
        write_atomic(&path, format!("{after}\n").as_bytes())?;
        self.floor = after;
        self.skip.retain(|&skipped| skipped >= after);
        Ok(RunId(next))
    }

    /// Step 2: fails when the folder exists, so two runs never share one.
    fn create_run_dir(&self, id: RunId) -> Result<()> {
        let dir = self.run_dir(id);
        DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .with_context(|| format!("cannot make the run folder {}", dir.display()))?;
        sync_dir(&self.runs_dir())
    }

    fn write_meta(&self, meta: &Meta) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(meta).context("cannot encode meta")?;
        write_atomic(&self.meta_path(meta.id), &bytes)
    }

    /// Brings the key record in line with `meta`. A record naming a later run of the same key is
    /// left alone; a missing one is written only when `create` says so, since a swept record must
    /// stay swept.
    fn sync_key(&self, meta: &Meta, now: u64, create: bool) -> Result<()> {
        match self.key_record(&meta.holder, &meta.key)? {
            Some(record) if record.id != meta.id => return Ok(()),
            Some(record) if record.state == meta.state && record.code == meta.code => {
                return Ok(());
            }
            None if !create => return Ok(()),
            _ => {}
        }
        let dir = self.keys_dir().join(&meta.holder);
        if !dir.is_dir() {
            private_dir(&dir)?;
            sync_dir(&self.keys_dir())?;
        }
        let record = KeyRecord {
            id: meta.id,
            request_hash: meta.request_hash.clone(),
            state: meta.state,
            code: meta.code,
            updated_at: now,
        };
        let bytes = serde_json::to_vec_pretty(&record).context("cannot encode a key record")?;
        write_atomic(&self.key_path(&meta.holder, &meta.key), &bytes)
    }

    pub fn key_record(&self, holder: &str, key: &str) -> Result<Option<KeyRecord>> {
        if !valid_holder(holder) || !valid_key(key) {
            bail!("holder {holder:?} or key {key:?} cannot name a key record");
        }
        read_json(&self.key_path(holder, key))
    }

    pub fn meta(&self, id: RunId) -> Result<Option<Meta>> {
        read_json(&self.meta_path(id))
    }

    /// Every run with a meta, oldest id first. Fails when the runs folder cannot be listed, and
    /// when any record is set aside ([`Store::read_runs`]), with the first one's error, so it
    /// never gives a partial list. Tests call it, where a set-aside record is a fault of the
    /// test. A view or a safety check reads [`Store::read_runs`] instead: a view shows what
    /// parses and names the rest, and a check that admits a run or frees a slot counts each
    /// set-aside run as one that may hold a slot.
    pub fn runs(&self) -> Result<Vec<Meta>> {
        let runs = self.read_runs()?;
        match runs.unreadable.first() {
            Some(bad) => Err(anyhow!("{}", bad.error)),
            None => Ok(runs.metas),
        }
    }

    /// Every run folder's record, oldest id first, with each record that cannot be read or does
    /// not parse set aside rather than failing the read. Fails only when the runs folder itself
    /// cannot be listed. It reads no key record, so a set-aside run's owner stays unknown: a caller
    /// that needs it reads [`Store::read_runs_owned`].
    pub fn read_runs(&self) -> Result<Runs> {
        let mut runs = Runs::default();
        for id in self.run_ids()? {
            match self.meta(id) {
                Ok(Some(meta)) => runs.metas.push(meta),
                Ok(None) => {}
                Err(e) => runs.unreadable.push(Unreadable {
                    id,
                    path: self.meta_path(id),
                    error: format!("{e:#}"),
                    owner: None,
                }),
            }
        }
        Ok(runs)
    }

    /// [`Store::read_runs`], with each set-aside run's owner read from the key records. That
    /// scan reads every key record, so the claims count each tick does not take it.
    pub fn read_runs_owned(&self) -> Result<Runs> {
        let mut runs = self.read_runs()?;
        if !runs.unreadable.is_empty() {
            let owners = self.key_owners();
            for bad in &mut runs.unreadable {
                bad.owner = owners.get(&bad.id).cloned();
            }
        }
        Ok(runs)
    }

    /// The set-aside records of `runs` this store has not reported before, with their owners read
    /// from the key records, so a caller writes one audit line for each. A record that `runs`
    /// no longer sets aside leaves the reported set, so a later fault in it is reported again.
    /// `runs` must be a whole read ([`Store::read_runs`]): a record it leaves out counts as
    /// readable again.
    pub fn newly_set_aside(&mut self, runs: &Runs) -> Vec<Unreadable> {
        self.reported_set_aside
            .retain(|id| runs.unreadable.iter().any(|bad| bad.id == *id));
        let mut new: Vec<Unreadable> = runs
            .unreadable
            .iter()
            .filter(|bad| self.reported_set_aside.insert(bad.id))
            .cloned()
            .collect();
        if new.iter().any(|bad| bad.owner.is_none()) {
            let owners = self.key_owners();
            for bad in new.iter_mut().filter(|bad| bad.owner.is_none()) {
                bad.owner = owners.get(&bad.id).cloned();
            }
        }
        new
    }

    /// The holder and key of each run a key record names. Read on a best effort: a folder or a
    /// key record that cannot be read is passed over, and its run's owner stays unknown.
    fn key_owners(&self) -> BTreeMap<RunId, (String, String)> {
        let mut owners = BTreeMap::new();
        let Ok(holders) = fs::read_dir(self.keys_dir()) else {
            return owners;
        };
        for holder_entry in holders.flatten() {
            let Some(holder) = holder_entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let Ok(records) = fs::read_dir(holder_entry.path()) else {
                continue;
            };
            for entry in records.flatten() {
                let name = entry.file_name();
                let Some(key) = name.to_str().and_then(|n| n.strip_suffix(".json")) else {
                    continue;
                };
                if let Ok(Some(record)) = read_json::<KeyRecord>(&entry.path()) {
                    owners.insert(record.id, (holder.clone(), key.to_owned()));
                }
            }
        }
        owners
    }

    /// The holder's run that is not finished, if any, passing over each run `ended` names: a run
    /// that ended though its end could not be recorded. A set-aside run whose key record names
    /// this holder counts too, since its state is unknown; one no key record names blocks no
    /// holder, and its slot still counts as held.
    pub fn active_run(&self, holder: &str, ended: impl Fn(RunId) -> bool) -> Result<Option<RunId>> {
        let runs = self.read_runs_owned()?;
        let live = runs
            .metas
            .iter()
            .find(|m| m.holder == holder && !m.state.is_finished() && !ended(m.id))
            .map(|m| m.id);
        let unknown = || {
            runs.unreadable
                .iter()
                .find(|bad| {
                    bad.owner.as_ref().is_some_and(|(owner, _)| owner == holder) && !ended(bad.id)
                })
                .map(|bad| bad.id)
        };
        Ok(live.or_else(unknown))
    }

    fn run_ids(&self) -> Result<Vec<RunId>> {
        let dir = self.runs_dir();
        let mut ids = Vec::new();
        for entry in fs::read_dir(&dir).with_context(|| format!("cannot list {}", dir.display()))? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            if let Some(id) = entry.file_name().to_str().and_then(RunId::from_folder_name) {
                ids.push(id);
            }
        }
        ids.sort();
        Ok(ids)
    }

    /// Moves a run to `state` and fills in `change`, then rewrites meta and its key record.
    /// Entering running stamps the start time; entering a finished state stamps the end time.
    /// A move back to queued or into admitting from another state is refused while the run's slot
    /// lock is open: the caller frees the lock and calls [`Store::mark_released`] first. So is a
    /// move from admitting to a finished state, unless the change or meta says why the lock is
    /// kept ([`Change::held`]), which keeps it in recovery's leftovers.
    pub fn set_state(&mut self, id: RunId, state: State, change: Change, now: u64) -> Result<Meta> {
        #[cfg(test)]
        let point = (state, change.lock_line.is_some());
        let mut meta = self
            .meta(id)?
            .ok_or_else(|| anyhow!("run {id} has no meta"))?;
        if !meta.state.may_become(state) {
            bail!("run {id} cannot go from {} to {state}", meta.state);
        }
        let drops_slot =
            state == State::Queued || (state == State::Admitting && meta.state != State::Admitting);
        // An admission may hold a slot lock whose line meta has not recorded yet; ending the run
        // there with no held reason would leave that lock out of recovery's leftovers.
        let ends_admission = meta.state == State::Admitting
            && state.is_finished()
            && change.held.is_none()
            && meta.held.is_none();
        if (drops_slot || ends_admission) && meta.lock_open() {
            bail!(
                "run {id} cannot go from {} to {state} while its slot lock is open; \
                 release it first",
                meta.state
            );
        }
        if state == State::Admitting && meta.state != State::Admitting {
            meta.clear_slot();
        }
        change.apply(&mut meta);
        if state == State::Queued {
            meta.clear_slot();
        }
        if state == State::Ok && meta.code.is_none() {
            bail!("run {id} cannot be ok without an exit code");
        }
        // A spawn that fails has no exit code; its reason stands in.
        if state == State::Failed && meta.code.is_none() && meta.reason.is_none() {
            bail!("run {id} cannot be failed without an exit code or a reason");
        }
        meta.state = state;
        if state == State::Running && meta.started_at.is_none() {
            meta.started_at = Some(now);
        }
        if state.is_finished() {
            meta.ended_at = Some(now);
        }
        #[cfg(test)]
        self.fail_if_chosen(point, WriteStep::Meta)?;
        self.write_meta(&meta)?;
        #[cfg(test)]
        self.fail_if_chosen(point, WriteStep::KeyRecord)?;
        self.sync_key(&meta, now, true)?;
        Ok(meta)
    }

    /// Makes the next [`Store::set_state`] write that `at` names fail, once. Each call adds
    /// one such failure.
    #[cfg(test)]
    pub(crate) fn fail_next_write(&mut self, at: FailWrite) {
        self.fail_write.push(at);
    }

    /// Makes the next [`Store::set_state`] write that `at` names panic, once, on the calling
    /// thread. Each call adds one such panic. Only the macOS-only service tests use it.
    #[cfg(all(test, target_os = "macos"))]
    pub(crate) fn panic_next_write(&mut self, at: FailWrite) {
        self.panic_write.push(at);
    }

    #[cfg(test)]
    fn fail_if_chosen(&mut self, (into, lock_line): (State, bool), step: WriteStep) -> Result<()> {
        let at = FailWrite {
            into,
            lock_line,
            step,
        };
        if let Some(chosen) = self.panic_write.iter().position(|chosen| *chosen == at) {
            self.panic_write.remove(chosen);
            panic!("test write panic at {at:?}");
        }
        if let Some(chosen) = self.fail_write.iter().position(|chosen| *chosen == at) {
            self.fail_write.remove(chosen);
            bail!("test write failure at {at:?}");
        }
        Ok(())
    }

    /// Keeps a finished run's slot lock open with `reason` as why, when its lock is not yet free.
    pub fn hold_lock(&mut self, id: RunId, reason: String) -> Result<Meta> {
        let mut meta = self
            .meta(id)?
            .ok_or_else(|| anyhow!("run {id} has no meta"))?;
        if meta.lock_released_at.is_none() {
            meta.held = Some(reason);
            self.write_meta(&meta)?;
        }
        Ok(meta)
    }

    /// Records that the run's slot lock is free, so its record may be swept.
    pub fn mark_released(&mut self, id: RunId, now: u64) -> Result<()> {
        let mut meta = self
            .meta(id)?
            .ok_or_else(|| anyhow!("run {id} has no meta"))?;
        if meta.lock_released_at.is_none() {
            #[cfg(test)]
            if self.fail_mark_released > 0 {
                self.fail_mark_released -= 1;
                bail!("test write failure recording the release of run {id}");
            }
            meta.lock_released_at = Some(now);
            self.write_meta(&meta)?;
        }
        Ok(())
    }

    /// Makes the next [`Store::mark_released`] write fail, once. Each call adds one such failure.
    /// Only the macOS-only service tests use it.
    #[cfg(all(test, target_os = "macos"))]
    pub(crate) fn fail_next_mark_released(&mut self) {
        self.fail_mark_released += 1;
    }

    /// Writes `meta` as given, past every state rule, so a test can plant a record that
    /// contradicts its proof. Only the macOS-only service tests use it.
    #[cfg(all(test, target_os = "macos"))]
    pub(crate) fn plant_meta(&self, meta: &Meta) -> Result<()> {
        self.write_meta(meta)
    }

    /// The submitting holder has its output. An ok run's output goes now, or at a sweep once its
    /// lock is free; its meta stays. Any other run is kept for its full time. True when the output
    /// went now.
    pub fn ack(&mut self, id: RunId, holder: &str, now: u64) -> Result<bool> {
        let Some(mut meta) = self.meta(id)? else {
            return Ok(false);
        };
        if meta.holder != holder {
            bail!(
                "run {id} belongs to holder {:?}, not {holder:?}",
                meta.holder
            );
        }
        if meta.state != State::Ok || meta.output_removed_at.is_some() {
            return Ok(false);
        }
        let first = !meta.acked;
        meta.acked = true;
        // A child of a run whose lock is still held may still write its output.
        if meta.lock_open() {
            if first {
                self.write_meta(&meta)?;
            }
            return Ok(false);
        }
        self.remove_output(&mut meta, now)?;
        Ok(true)
    }

    /// A restart never replays: running and spawning become lost, admitting and queued become
    /// cancelled. Returns every run that may still hold a slot or a process. A set-aside record
    /// ([`Store::read_runs`]) is left as it is; the caller reads those apart.
    fn recover(&mut self, now: u64) -> Result<Vec<Leftover>> {
        let mine = self.mine();
        let mut leftovers = Vec::new();
        for mut meta in self.read_runs()?.metas {
            let was = meta.state;
            let next = match was {
                State::Running | State::Spawning => Some((State::Lost, RESTARTED)),
                State::Admitting => Some((State::Cancelled, RESTARTED_ADMITTING)),
                State::Queued => Some((State::Cancelled, RESTARTED)),
                _ => None,
            };
            let changed = next.is_some();
            if let Some((state, reason)) = next {
                meta.state = state;
                meta.interrupted = Some(was);
                meta.reason = Some(reason.into());
                meta.ended_at = Some(now);
                self.write_meta(&meta)?;
            }
            // Also repairs a key record a crash left behind its meta.
            self.sync_key(&meta, now, changed)?;
            // Includes a run that finished but whose lock the old service never released.
            let may_hold = meta.state == State::Lost || meta.lock_open();
            if may_hold && meta.lock_released_at.is_none() {
                leftovers.push(Leftover::of(&meta, mine));
            }
        }
        Ok(leftovers)
    }

    /// Removes the output of finished runs that outlived their time, then the oldest finished
    /// output while the run folders pass `limits.total_bytes`. A finished run's meta stays as
    /// long as a key record would, so `result` and `list` still answer. A live run, or one whose
    /// lock is not yet free, keeps everything. A key record goes only by age, after its run
    /// finished. A set-aside run ([`Store::read_runs`]) keeps its folder and its key record as
    /// they are, and its bytes still count toward the total.
    pub fn sweep(&mut self, now: u64, limits: &Limits) -> Result<Swept> {
        let mut swept = Swept::default();
        // Each kept run with its folder's bytes and its output's bytes.
        let mut kept: Vec<(Meta, u64, u64)> = Vec::new();
        let mut set_aside_bytes = 0;
        for id in self.run_ids()? {
            let Ok(meta) = self.meta(id) else {
                // Its folder may not list either; then its bytes are not known, and the sweep
                // still goes on, so one bad folder never stops the start.
                set_aside_bytes += self.run_bytes(id).unwrap_or(0);
                continue;
            };
            let Some(mut meta) = meta else {
                self.remove_run(id)?;
                swept.orphans.push(id);
                continue;
            };
            if removable(&meta) {
                if record_expired(&meta, now, limits) {
                    self.remove_run(id)?;
                    swept.runs.push(id);
                    continue;
                }
                if meta.output_removed_at.is_none() && output_expired(&meta, now, limits) {
                    self.remove_output(&mut meta, now)?;
                    swept.outputs.push(id);
                }
            }
            remove_temps(&self.run_dir(id))?;
            let bytes = self.run_bytes(id)?;
            let output = file_len(&self.output_path(id))?;
            kept.push((meta, bytes, output));
        }

        let mut total: u64 = set_aside_bytes + kept.iter().map(|(_, bytes, _)| bytes).sum::<u64>();
        if total > limits.total_bytes {
            let mut finished: Vec<(Meta, u64)> = kept
                .into_iter()
                .filter(|(m, _, output)| {
                    removable(m) && m.output_removed_at.is_none() && *output > 0
                })
                .map(|(m, _, output)| (m, output))
                .collect();
            finished.sort_by_key(|(m, _)| (m.ended_at.unwrap_or(m.submitted_at), m.id));
            for (mut meta, output) in finished {
                if total <= limits.total_bytes {
                    break;
                }
                self.remove_output(&mut meta, now)?;
                swept.outputs.push(meta.id);
                total = total.saturating_sub(output);
            }
        }

        swept.keys = self.sweep_keys(now, limits)?;
        remove_temps(&self.state_dir())?;
        Ok(swept)
    }

    fn sweep_keys(&self, now: u64, limits: &Limits) -> Result<Vec<(String, String)>> {
        let keys = self.keys_dir();
        let mut removed = Vec::new();
        for holder_entry in
            fs::read_dir(&keys).with_context(|| format!("cannot list {}", keys.display()))?
        {
            let holder_entry = holder_entry?;
            if !holder_entry.file_type()?.is_dir() {
                continue;
            }
            let Some(holder) = holder_entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let dir = holder_entry.path();
            remove_temps(&dir)?;
            for entry in fs::read_dir(&dir)? {
                let entry = entry?;
                let name = entry.file_name();
                let Some(key) = name.to_str().and_then(|n| n.strip_suffix(".json")) else {
                    continue;
                };
                // A key record that does not parse stays as it is, as a set-aside run does.
                let Ok(Some(record)) = read_json::<KeyRecord>(&entry.path()) else {
                    continue;
                };
                // A run whose lock is open may still be live, and so may a set-aside one, so its
                // key must not make a second run yet.
                let may_be_live = match self.meta(record.id) {
                    Ok(meta) => meta.is_some_and(|m| m.lock_open()),
                    Err(_) => true,
                };
                if may_be_live {
                    continue;
                }
                let age = now.saturating_sub(record.updated_at);
                if record.state.is_finished() && age >= limits.key_keep_secs {
                    fs::remove_file(entry.path())
                        .with_context(|| format!("cannot remove {}", entry.path().display()))?;
                    removed.push((holder.clone(), key.to_owned()));
                }
            }
            sync_dir(&dir)?;
            // An empty holder folder is made again on that holder's next submit.
            if fs::read_dir(&dir)?.next().is_none() {
                fs::remove_dir(&dir).with_context(|| format!("cannot remove {}", dir.display()))?;
            }
        }
        sync_dir(&keys)?;
        Ok(removed)
    }

    /// Removes a finished run's output, its identity file and its hold file, and records when,
    /// keeping its meta. The sweep calls it only for a run whose slot is free ([`removable`]), so
    /// the hold file goes when the output does.
    fn remove_output(&self, meta: &mut Meta, now: u64) -> Result<()> {
        let path = self.output_path(meta.id);
        for path in [output_id_path(&path), hold_path(&path), path] {
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => {
                    return Err(e).with_context(|| format!("cannot remove {}", path.display()));
                }
            }
        }
        meta.output_removed_at = Some(now);
        // Also fsyncs the run folder, which makes the removal durable.
        self.write_meta(meta)
    }

    fn remove_run(&self, id: RunId) -> Result<()> {
        let dir = self.run_dir(id);
        fs::remove_dir_all(&dir).with_context(|| format!("cannot remove {}", dir.display()))?;
        sync_dir(&self.runs_dir())
    }

    /// The bytes of the files in a run folder.
    pub fn run_bytes(&self, id: RunId) -> Result<u64> {
        let dir = self.run_dir(id);
        let mut total = 0;
        for entry in fs::read_dir(&dir).with_context(|| format!("cannot list {}", dir.display()))? {
            let meta = entry?.metadata()?;
            if meta.is_file() {
                total += meta.len();
            }
        }
        Ok(total)
    }
}

fn removable(meta: &Meta) -> bool {
    meta.state.is_finished() && !meta.lock_open()
}

fn age(meta: &Meta, now: u64) -> u64 {
    now.saturating_sub(meta.ended_at.unwrap_or(meta.submitted_at))
}

fn output_expired(meta: &Meta, now: u64, limits: &Limits) -> bool {
    match meta.state {
        State::Ok => meta.acked || age(meta, now) >= limits.ok_keep_secs,
        _ => age(meta, now) >= limits.finished_keep_secs,
    }
}

fn record_expired(meta: &Meta, now: u64, limits: &Limits) -> bool {
    age(meta, now) >= limits.key_keep_secs
}

fn file_len(path: &Path) -> Result<u64> {
    match fs::metadata(path) {
        Ok(meta) => Ok(meta.len()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(0),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
    }
}

/// The epoch an open settled on.
struct Settled {
    epoch: String,
    /// Why the epoch file was replaced, when it could not be read.
    replaced: Option<String>,
    /// The counter's value the epoch begins from or goes on from.
    floor: u64,
}

/// What the epoch file holds: the epoch, and the counter's value when the file was written.
struct EpochRecord {
    epoch: String,
    counter: u64,
}

/// Keeps the epoch while the run counter goes on from where the epoch file and the run folders
/// saw it, and writes a new one otherwise: in a new state folder, or one whose counter was lost,
/// set back or holds no number. A new epoch's counter starts past every number the store knows it
/// gave out: the counter's own value, the epoch file's mark, every run folder still on disk and
/// every notices file, whatever its epoch. A slot lock whose run's folder is gone then still
/// names a number below the counter, so it reads as this store's claim with no record, not as
/// another holder's. No lock is read: a line with no service id cannot say whose it is. The
/// counter is written after the epoch file, so a crash between the two only renews the epoch once
/// more. A damaged epoch file is replaced, not fatal: a new epoch is always safe, because each run
/// keeps the epoch it was submitted under. Every epoch starts past every number known when it
/// starts, so a notices file of any epoch names a number given out before, and a counter at or
/// below one, even with the epoch file set back to match, renews the epoch too. Only a store
/// that lost its counter, its epoch file, a run's folder and every notices file of that run, its
/// own and every acts file, keeps no mark of its number, and then the number can be given out
/// again.
fn settle_epoch(state: &Path, runs: &Path, notices: &Path) -> Result<Settled> {
    let counter_path = state.join(NEXT_ID_FILE);
    let counter = match fs::read_to_string(&counter_path) {
        Ok(text) => text.trim().parse::<u64>().ok(),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => {
            return Err(e).with_context(|| format!("cannot read {}", counter_path.display()));
        }
    };
    let path = state.join(EPOCH_FILE);
    let (record, replaced) = match read_epoch_file(&path) {
        Ok(record) => (record, None),
        Err(e) => (None, Some(format!("{e:#}"))),
    };
    // The counter is written before a run's folder, so one at or below a folder's number was
    // set back too, even when the epoch file was set back with it.
    let past_runs = highest_run_folder(runs)?.map_or(1, |id| id.0.saturating_add(1));
    let past_notices = highest_notices_run(notices)?.map_or(1, |id| id.0.saturating_add(1));
    let marked = record.as_ref().map_or(1, |record| record.counter);
    if let (Some(counter), Some(record)) = (counter, record)
        && counter >= record.counter
        && counter >= past_runs
        && counter >= past_notices
    {
        return Ok(Settled {
            epoch: record.epoch,
            replaced,
            floor: counter,
        });
    }
    let floor = counter
        .unwrap_or(1)
        .max(marked)
        .max(past_runs)
        .max(past_notices);
    let epoch = random_hex(EPOCH_BYTES).context("cannot make a store epoch")?;
    write_epoch(&path, &epoch, floor)?;
    write_atomic(&counter_path, format!("{floor}\n").as_bytes())?;
    Ok(Settled {
        epoch,
        replaced,
        floor,
    })
}

/// The service id kept in `state/service_id`, made and written when the file is missing, as in a
/// new state folder. A file that cannot be read or does not hold an id is replaced with a new id,
/// and the reason is given back, so the start can say so. A new id is safe: a run whose record
/// names its lock line keeps its claim and its way out, since a recorded line is checked by holder
/// form only ([`RunId::is_line_of`]); any other standing lock line with the old id reads as
/// another service's, which this service frees only on the operator's word; it counts as a busy
/// slot within the waiting limit, and `held` names its folder and its way out, so a person sees
/// each one. Refusing to start would hold every session's runs until a person repaired the file,
/// with no way out from the service. A crash before the new file's rename leaves the old file or
/// none, and no lock carries an id before the open that settled it.
fn settle_service_id(state: &Path) -> Result<(ServiceId, Option<String>)> {
    let path = state.join(SERVICE_ID_FILE);
    let replaced = match read_service_id(&path) {
        Ok(Some(id)) => return Ok((id, None)),
        Ok(None) => None,
        Err(e) => Some(format!("{e:#}")),
    };
    let hex = random_hex(SERVICE_ID_BYTES).context("cannot make a service id")?;
    let id = u32::from_str_radix(&hex, 16)
        .map(ServiceId)
        .context("cannot make a service id")?;
    write_atomic(&path, format!("{id}\n").as_bytes())?;
    Ok((id, replaced))
}

/// The service id the file at `path` holds, `None` when there is no file, or why it cannot be
/// read: exactly 8 lowercase hex digits, with surrounding white space ignored.
fn read_service_id(path: &Path) -> Result<Option<ServiceId>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
    };
    let hex = text.trim();
    let lower_hex = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
    if hex.len() != SERVICE_ID_BYTES * 2 || !hex.bytes().all(lower_hex) {
        bail!("{} does not hold a service id", path.display());
    }
    let id = u32::from_str_radix(hex, 16)
        .with_context(|| format!("{} does not hold a service id", path.display()))?;
    Ok(Some(ServiceId(id)))
}

/// The highest run number a folder under `runs` carries, if any.
fn highest_run_folder(runs: &Path) -> Result<Option<RunId>> {
    let entries = match fs::read_dir(runs) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("cannot list {}", runs.display())),
    };
    let mut highest = None;
    for entry in entries {
        let entry = entry.with_context(|| format!("cannot list {}", runs.display()))?;
        if let Some(id) = entry.file_name().to_str().and_then(RunId::from_folder_name) {
            highest = highest.max(Some(id));
        }
    }
    Ok(highest)
}

/// The highest run number a notices file under `notices` carries, whatever its epoch, if any. It
/// reads names only: a run's own file `<epoch>-r<N>.json` and an operator's acts file
/// `<epoch>-r<N>-acts-<operator>-<tag>.json` both name their run. An epoch is hex, so the first
/// `-` ends it, and the run number ends at the next `-` or at `.json`.
fn highest_notices_run(notices: &Path) -> Result<Option<RunId>> {
    let entries = match fs::read_dir(notices) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("cannot list {}", notices.display())),
    };
    let mut highest = None;
    for entry in entries {
        let entry = entry.with_context(|| format!("cannot list {}", notices.display()))?;
        let run = entry.file_name().to_str().and_then(|name| {
            let rest = name.split_once('-')?.1.strip_suffix(".json")?;
            let run = rest.split_once('-').map_or(rest, |(run, _)| run);
            RunId::from_folder_name(run)
        });
        highest = highest.max(run);
    }
    Ok(highest)
}

fn write_epoch(path: &Path, epoch: &str, counter: u64) -> Result<()> {
    write_atomic(path, format!("{epoch} {counter}\n").as_bytes())
}

/// The epoch of the store under `state_dir`, which an open store has written.
pub fn read_epoch(state_dir: &Path) -> Result<String> {
    let path = state_dir.join("state").join(EPOCH_FILE);
    read_epoch_file(&path)?
        .map(|record| record.epoch)
        .ok_or_else(|| anyhow!("{} is missing; open the store first", path.display()))
}

/// The output file of run `id` under the state folder `state_dir`. It exists only once the run
/// has launched, and until the store sweeps it.
pub fn output_path_in(state_dir: &Path, id: RunId) -> PathBuf {
    state_dir
        .join(RUNS_DIR)
        .join(id.to_string())
        .join(OUTPUT_FILE)
}

/// The identity file beside the output file `output`: the device and inode of the file the run's
/// child got, written before the spawn, so a probe of the path can tell that file from one put
/// there later.
pub fn output_id_path(output: &Path) -> PathBuf {
    let mut name = output.file_name().unwrap_or_default().to_os_string();
    name.push(OUTPUT_ID_SUFFIX);
    output.with_file_name(name)
}

/// The hold file in the folder of the output file `output` ([`HOLD_FILE`]).
pub fn hold_path(output: &Path) -> PathBuf {
    output.with_file_name(HOLD_FILE)
}

fn read_epoch_file(path: &Path) -> Result<Option<EpochRecord>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
    };
    let damaged = || anyhow!("{} does not hold a store epoch", path.display());
    let (epoch, counter) = text.trim().split_once(' ').ok_or_else(damaged)?;
    let hex = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
    if epoch.len() != EPOCH_BYTES * 2 || !epoch.bytes().all(hex) {
        return Err(damaged());
    }
    let counter = counter.parse::<u64>().map_err(|_| damaged())?;
    Ok(Some(EpochRecord {
        epoch: epoch.to_string(),
        counter,
    }))
}

/// `bytes` random bytes from the kernel, as lowercase hex.
pub(super) fn random_hex(bytes: usize) -> io::Result<String> {
    let mut buf = vec![0; bytes];
    File::open("/dev/urandom")?.read_exact(&mut buf)?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}

/// Makes `dir` and its missing parents, and leaves it owner-only even when it already existed.
pub(super) fn private_dir(dir: &Path) -> Result<()> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .with_context(|| format!("cannot make {}", dir.display()))?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
        .with_context(|| format!("cannot make {} owner-only", dir.display()))
}

/// Writes a temp file beside `path`, fsyncs it, renames it over `path` and fsyncs the folder.
pub(super) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| anyhow!("{} has no folder", path.display()))?;
    let name = path
        .file_name()
        .ok_or_else(|| anyhow!("{} has no file name", path.display()))?;
    let temp = dir.join(format!("{}{TEMP_SUFFIX}", name.to_string_lossy()));
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&temp)
        .with_context(|| format!("cannot write {}", temp.display()))?;
    file.write_all(bytes)
        .and_then(|()| durable::sync_file(&file))
        .with_context(|| format!("cannot write {}", temp.display()))?;
    fs::rename(&temp, path).with_context(|| format!("cannot replace {}", path.display()))?;
    sync_dir(dir)
}

/// The held `serve.lock`, made only once its lock is taken, so only the owner unlocks it.
struct ServeLock(File);

impl Drop for ServeLock {
    /// Unlocks before the close. A copy of the descriptor a child is still holding (inherited
    /// between its fork and its exec) shares this lock, so a close alone would leave the lock held
    /// until that copy closes; the unlock frees it now. A failed unlock leaves the close to free it.
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Opens `<root>/serve.lock` and takes an exclusive lock on it without waiting.
fn take_serve_lock(root: &Path) -> Result<ServeLock> {
    let path = root.join(SERVE_LOCK_FILE);
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(&path)
        .with_context(|| format!("cannot open {}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(ServeLock(file)),
        Err(TryLockError::WouldBlock) => bail!(
            "another heavy queue service holds {}; this one opens nothing",
            path.display()
        ),
        Err(TryLockError::Error(e)) => {
            Err(e).with_context(|| format!("cannot lock {}", path.display()))
        }
    }
}

pub(super) fn sync_dir(dir: &Path) -> Result<()> {
    durable::sync_dir(dir).with_context(|| format!("cannot sync {}", dir.display()))
}

/// Temp files a crash left mid-write; the real file beside each holds the last whole write.
pub(super) fn remove_temps(dir: &Path) -> Result<()> {
    for entry in fs::read_dir(dir).with_context(|| format!("cannot list {}", dir.display()))? {
        let entry = entry?;
        let is_temp = entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.ends_with(TEMP_SUFFIX));
        if is_temp && entry.file_type()?.is_file() {
            fs::remove_file(entry.path())
                .with_context(|| format!("cannot remove {}", entry.path().display()))?;
        }
    }
    Ok(())
}

pub(super) fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .with_context(|| format!("{} is not valid", path.display())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    const T0: u64 = 1_800_000_000;

    fn spec(holder: &str, key: &str, hash: &str) -> RunSpec {
        RunSpec {
            holder: holder.into(),
            key: key.into(),
            session: format!("{holder}-requester"),
            grant: None,
            request_hash: hash.into(),
            checkout: PathBuf::from("/repo/lanes/wt-ada"),
            argv: ["cargo", "build", "--locked"].map(String::from).to_vec(),
            env_keys: Vec::new(),
        }
    }

    fn root(dir: &TempDir) -> PathBuf {
        dir.path().join("hq")
    }

    fn reopen(dir: &TempDir, now: u64) -> (Store, Vec<Leftover>) {
        Store::open(OpenKey::for_tests(), &root(dir))
            .unwrap()
            .recover(now)
            .unwrap()
    }

    fn fresh() -> (TempDir, Store) {
        let dir = TempDir::new().unwrap();
        let (store, leftovers) = reopen(&dir, T0);
        assert!(leftovers.is_empty());
        (dir, store)
    }

    fn new_run(store: &mut Store, holder: &str, key: &str) -> RunId {
        match store.submit(&spec(holder, key, "h1"), T0).unwrap() {
            Submitted::New(id) => id,
            other => panic!("expected a new run, got {other:?}"),
        }
    }

    fn counter(dir: &TempDir) -> Option<String> {
        fs::read_to_string(root(dir).join("state").join(NEXT_ID_FILE)).ok()
    }

    fn lock_line(id: RunId, holder: &str) -> String {
        format!("{} pid=4242 at=1", id.lock_holder(holder))
    }

    /// Drives a queued run to `target` through the states the service writes on the way.
    fn drive(store: &mut Store, id: RunId, holder: &str, target: State, at: u64) {
        let order = [State::Admitting, State::Spawning, State::Running];
        for step in order {
            if target == State::Queued {
                return;
            }
            let change = match step {
                State::Admitting => Change {
                    slot: Some("/locks/fable-heavy-1.lock".into()),
                    lock_line: Some(lock_line(id, holder)),
                    ..Change::default()
                },
                State::Running => Change {
                    child_pid: Some(5000 + id.0 as i32),
                    pgid: Some(5000 + id.0 as i32),
                    child_start_time: Some(at),
                    ..Change::default()
                },
                _ => Change::default(),
            };
            store.set_state(id, step, change, at).unwrap();
            if step == target {
                return;
            }
        }
    }

    /// Runs a queued run to a finished state, then frees its lock as the service would.
    fn finish(
        store: &mut Store,
        id: RunId,
        holder: &str,
        state: State,
        code: Option<i32>,
        at: u64,
    ) {
        drive(store, id, holder, State::Running, at);
        let change = Change {
            code,
            ..Change::default()
        };
        store.set_state(id, state, change, at).unwrap();
        store.mark_released(id, at).unwrap();
    }

    fn write_output(store: &Store, id: RunId, bytes: usize) {
        fs::write(store.output_path(id), vec![b'x'; bytes]).unwrap();
    }

    #[test]
    fn open_makes_the_store_folders_owner_only() {
        let (dir, mut store) = fresh();
        new_run(&mut store, "ada", "k1");
        let root = root(&dir);
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        for folder in [
            root.clone(),
            root.join("state"),
            root.join("state/keys"),
            root.join("state/keys/ada"),
            root.join("runs"),
            root.join("runs/r1"),
        ] {
            assert_eq!(mode(&folder), 0o700, "{}", folder.display());
        }
        for file in [
            root.join("runs/r1").join(META_FILE),
            root.join("state/keys/ada/k1.json"),
            root.join("state").join(NEXT_ID_FILE),
        ] {
            assert_eq!(mode(&file), 0o600, "{}", file.display());
        }
    }

    #[test]
    fn open_narrows_an_existing_wide_folder_to_owner_only() {
        let dir = TempDir::new().unwrap();
        fs::create_dir_all(root(&dir).join("runs")).unwrap();
        fs::set_permissions(root(&dir).join("runs"), fs::Permissions::from_mode(0o755)).unwrap();
        reopen(&dir, T0);
        let mode = fs::metadata(root(&dir).join("runs"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o700);
    }

    #[test]
    fn ids_count_up_from_one_and_survive_a_reopen() {
        let (dir, mut store) = fresh();
        assert_eq!(new_run(&mut store, "ada", "k1"), RunId(1));
        assert_eq!(new_run(&mut store, "ada", "k2"), RunId(2));
        drop(store);
        let (mut store, _) = reopen(&dir, T0);
        assert_eq!(new_run(&mut store, "ada", "k3"), RunId(3));
        assert_eq!(counter(&dir).as_deref(), Some("4\n"));
        assert_eq!(RunId(3).to_string(), "r3");
    }

    #[test]
    fn every_number_given_out_is_below_the_issued_bound_and_a_reopen_keeps_it() {
        let (dir, mut store) = fresh();
        assert_eq!(store.issued_below(), 1, "nothing given out yet");
        let first = new_run(&mut store, "ada", "k1");
        let second = new_run(&mut store, "ada", "k2");
        assert_eq!(store.issued_below(), second.0 + 1);
        assert!(first.0 < store.issued_below());
        drop(store);
        let (store, _) = reopen(&dir, T0);
        assert_eq!(store.issued_below(), second.0 + 1);
    }

    #[test]
    fn a_submit_writes_meta_and_key_record_as_queued() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        assert_eq!(store.active_run("ada", |_| false).unwrap(), Some(id));
        assert_eq!(store.active_run("bo", |_| false).unwrap(), None);
        let meta = store.meta(id).unwrap().unwrap();
        assert_eq!(meta.state, State::Queued);
        assert_eq!(meta.holder, "ada");
        assert_eq!(meta.key, "k1");
        assert_eq!(meta.checkout, PathBuf::from("/repo/lanes/wt-ada"));
        assert_eq!(meta.argv, ["cargo", "build", "--locked"]);
        assert_eq!(meta.submitted_at, T0);
        let record = store.key_record("ada", "k1").unwrap().unwrap();
        assert_eq!(
            record,
            KeyRecord {
                id,
                request_hash: "h1".into(),
                state: State::Queued,
                code: None,
                updated_at: T0,
            }
        );
        drive(&mut store, id, "ada", State::Running, T0);
        assert_eq!(store.active_run("ada", |_| false).unwrap(), Some(id));
    }

    #[test]
    fn the_same_request_returns_its_run_and_takes_no_new_id() {
        let (dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        let again = store.submit(&spec("ada", "k1", "h1"), T0 + 5).unwrap();
        assert_eq!(
            again,
            Submitted::Existing {
                id,
                state: State::Queued,
                code: None
            }
        );
        assert_eq!(counter(&dir).as_deref(), Some("2\n"));
        assert_eq!(store.runs().unwrap().len(), 1);
    }

    #[test]
    fn a_resubmit_while_running_returns_the_run_not_a_denial() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        drive(&mut store, id, "ada", State::Running, T0);
        let again = store.submit(&spec("ada", "k1", "h1"), T0).unwrap();
        assert_eq!(
            again,
            Submitted::Existing {
                id,
                state: State::Running,
                code: None
            }
        );
    }

    #[test]
    fn a_key_reused_with_a_different_request_is_refused() {
        let (dir, mut store) = fresh();
        new_run(&mut store, "ada", "k1");
        let err = store.submit(&spec("ada", "k1", "h2"), T0).unwrap_err();
        assert!(matches!(err, SubmitError::KeyReused), "{err:?}");
        assert_eq!(err.to_string(), "key reused with a different request");
        assert_eq!(counter(&dir).as_deref(), Some("2\n"));
    }

    #[test]
    fn a_pass_far_above_the_counter_keeps_it_and_the_take_passes_over_that_number() {
        let (dir, mut store) = fresh();
        let base = store.issued_below();
        let far = [u64::MAX, u64::MAX - 1, base + PASS_MAX + 1];
        let ids: BTreeSet<RunId> = far.iter().copied().map(RunId).collect();
        let mut passed = store.pass(&ids).unwrap();
        passed.sort();
        let mut want: Vec<RunId> = far.iter().copied().map(RunId).collect();
        want.sort();
        assert_eq!(passed, want, "every far number is given back");
        assert_eq!(store.issued_below(), base, "the counter stays");
        assert_eq!(counter(&dir), Some(format!("{base}\n")));
        let first = new_run(&mut store, "ada", "k1");
        assert_eq!(first, RunId(base), "a submit still gets a number");

        // Within the bound the counter moves past the number.
        let near = RunId(store.issued_below() + PASS_MAX);
        assert_eq!(store.pass(&BTreeSet::from([near])).unwrap(), Vec::new());
        assert_eq!(store.issued_below(), near.0 + 1);

        // Once the counter reaches a far number, the take passes over it.
        let skipped = base + PASS_MAX + 1;
        let (dir, mut store) = fresh();
        assert_eq!(
            store.pass(&BTreeSet::from([RunId(skipped)])).unwrap(),
            vec![RunId(skipped)]
        );
        fs::write(
            root(&dir).join("state").join(NEXT_ID_FILE),
            format!("{skipped}\n"),
        )
        .unwrap();
        let id = new_run(&mut store, "ada", "k1");
        assert_eq!(
            id,
            RunId(skipped + 1),
            "the number a standing lock names is never given"
        );
        assert_eq!(counter(&dir), Some(format!("{}\n", skipped + 2)));
        assert_eq!(new_run(&mut store, "bo", "k1"), RunId(skipped + 2));
    }

    #[test]
    fn a_counter_at_its_limit_gives_out_no_number() {
        let (dir, mut store) = fresh();
        let at_limit = format!("{}\n", u64::MAX);
        fs::write(root(&dir).join("state").join(NEXT_ID_FILE), &at_limit).unwrap();
        let err = store.submit(&spec("ada", "k1", "h1"), T0).unwrap_err();
        assert!(matches!(err, SubmitError::Numbering(_)), "{err:?}");
        assert!(err.to_string().contains("is at its limit"), "{err}");
        assert_eq!(counter(&dir), Some(at_limit));
        assert_eq!(store.key_record("ada", "k1").unwrap(), None);
        assert!(store.runs().unwrap().is_empty());
    }

    #[test]
    fn the_same_key_under_another_holder_is_its_own_run() {
        let (_dir, mut store) = fresh();
        assert_eq!(new_run(&mut store, "ada", "k1"), RunId(1));
        assert_eq!(new_run(&mut store, "bo", "k1"), RunId(2));
    }

    #[test]
    fn an_invalid_holder_or_key_is_refused_before_any_write() {
        let (dir, mut store) = fresh();
        for (holder, key, names) in [
            ("..", "k", "holder"),
            ("a/b", "k", "holder"),
            ("", "k", "holder"),
            ("-ada", "k", "holder"),
            ("ada", "a/b", "key"),
            ("ada", "", "key"),
        ] {
            let err = store.submit(&spec(holder, key, "h1"), T0).unwrap_err();
            assert!(
                matches!(err, SubmitError::Invalid(_)),
                "{holder:?} {key:?}: {err:?}"
            );
            assert!(
                err.to_string().starts_with(names),
                "{holder:?} {key:?}: {err}"
            );
        }
        assert_eq!(counter(&dir).as_deref(), Some("1\n"));
        assert!(store.runs().unwrap().is_empty());
    }

    #[test]
    fn an_existing_run_folder_fails_the_submit_and_its_id_is_never_reused() {
        let (dir, mut store) = fresh();
        fs::create_dir(root(&dir).join("runs/r1")).unwrap();
        let err = store.submit(&spec("ada", "k1", "h1"), T0).unwrap_err();
        assert!(matches!(err, SubmitError::Store(_)), "{err:?}");
        assert!(err.to_string().contains("run folder"), "{err}");
        assert_eq!(store.key_record("ada", "k1").unwrap(), None);
        assert_eq!(new_run(&mut store, "ada", "k1"), RunId(2));
    }

    #[test]
    fn meta_keeps_env_key_names_never_values() {
        let (_dir, mut store) = fresh();
        let request: Request = serde_json::from_str(
            r#"{"holder":"ada","key":"k1","checkout":"/repo/lanes/wt-ada","argv":["knip"],"env":{"RUST_LOG":"secret-value"}}"#,
        )
        .unwrap();
        let Submitted::New(id) = store
            .submit(&RunSpec::from_request(&request, "s1", None, "h1"), T0)
            .unwrap()
        else {
            panic!("expected a new run");
        };
        let text = fs::read_to_string(store.run_dir(id).join(META_FILE)).unwrap();
        assert!(text.contains("RUST_LOG"), "{text}");
        assert!(!text.contains("secret-value"), "{text}");
    }

    #[test]
    fn set_state_rewrites_meta_and_its_key_record_and_leaves_no_temp_file() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        store
            .set_state(id, State::Admitting, Change::default(), T0 + 1)
            .unwrap();
        assert_eq!(store.meta(id).unwrap().unwrap().state, State::Admitting);
        let record = store.key_record("ada", "k1").unwrap().unwrap();
        assert_eq!(
            (record.state, record.updated_at),
            (State::Admitting, T0 + 1)
        );
        for folder in [store.run_dir(id), store.keys_dir().join("ada")] {
            for entry in fs::read_dir(folder).unwrap() {
                let name = entry.unwrap().file_name();
                assert!(!name.to_string_lossy().ends_with(TEMP_SUFFIX), "{name:?}");
            }
        }
    }

    #[test]
    fn set_state_records_slot_lock_line_pid_and_times() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        drive(&mut store, id, "ada", State::Running, T0 + 10);
        // Filling in a running run keeps its first start time.
        store
            .set_state(id, State::Running, Change::default(), T0 + 50)
            .unwrap();
        let change = Change {
            code: Some(3),
            ..Change::default()
        };
        let meta = store.set_state(id, State::Failed, change, T0 + 70).unwrap();
        assert_eq!(meta.slot, Some(PathBuf::from("/locks/fable-heavy-1.lock")));
        assert_eq!(meta.lock_line, Some(lock_line(id, "ada")));
        assert_eq!((meta.child_pid, meta.pgid), (Some(5001), Some(5001)));
        assert_eq!(meta.child_start_time, Some(T0 + 10));
        assert_eq!(
            (meta.started_at, meta.ended_at),
            (Some(T0 + 10), Some(T0 + 70))
        );
        assert_eq!(meta.code, Some(3));
        assert_eq!(store.meta(id).unwrap().unwrap(), meta);
        let record = store.key_record("ada", "k1").unwrap().unwrap();
        assert_eq!((record.state, record.code), (State::Failed, Some(3)));
    }

    #[test]
    fn a_finished_run_never_changes_state() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        finish(&mut store, id, "ada", State::Ok, Some(0), T0);
        for state in State::ALL {
            let err = store
                .set_state(id, state, Change::default(), T0 + 1)
                .unwrap_err();
            assert!(
                err.to_string().contains("cannot go from ok"),
                "{state}: {err}"
            );
        }
        assert_eq!(store.meta(id).unwrap().unwrap().state, State::Ok);
    }

    #[test]
    fn ok_needs_an_exit_code_and_failed_an_exit_code_or_a_reason() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        drive(&mut store, id, "ada", State::Running, T0);
        for state in [State::Ok, State::Failed] {
            let err = store
                .set_state(id, state, Change::default(), T0)
                .unwrap_err();
            assert!(err.to_string().contains("exit code"), "{state}: {err}");
        }
        assert_eq!(store.meta(id).unwrap().unwrap().state, State::Running);
        let spawn_failed = Change {
            reason: Some("spawn failed: no such file".into()),
            ..Change::default()
        };
        let meta = store
            .set_state(id, State::Failed, spawn_failed, T0)
            .unwrap();
        assert_eq!(meta.code, None);
    }

    #[test]
    fn states_move_only_forward_through_the_run_order() {
        let ends = [State::Cancelled, State::Lost];
        let allowed: Vec<(State, Vec<State>)> = vec![
            (
                State::Queued,
                vec![State::Queued, State::Admitting, State::Cancelled],
            ),
            (
                State::Admitting,
                [State::Admitting, State::Queued, State::Spawning]
                    .into_iter()
                    .chain(ends)
                    .collect(),
            ),
            (
                State::Spawning,
                [State::Spawning, State::Running, State::Failed]
                    .into_iter()
                    .chain(ends)
                    .collect(),
            ),
            (
                State::Running,
                [State::Running, State::Ok, State::Failed]
                    .into_iter()
                    .chain(ends)
                    .collect(),
            ),
        ];
        // Every pair over all eight states; a finished state moves nowhere.
        for from in State::ALL {
            let tos = allowed
                .iter()
                .find(|(f, _)| *f == from)
                .map(|(_, tos)| tos.as_slice())
                .unwrap_or(&[]);
            for to in State::ALL {
                assert_eq!(from.may_become(to), tos.contains(&to), "{from} -> {to}");
            }
        }
    }

    #[test]
    fn states_are_written_in_the_designs_words() {
        for state in State::ALL {
            let json = serde_json::to_string(&state).unwrap();
            assert_eq!(json, format!("\"{state}\""));
        }
    }

    /// Calls the public submit with a crash set after `point`, drops the store as a crash would,
    /// and reopens it. Returns the counter and the key record as the crash left them, before
    /// recovery can write either.
    fn crash_submit(
        dir: &TempDir,
        mut store: Store,
        point: CrashPoint,
    ) -> (Store, Vec<Leftover>, u64, Option<KeyRecord>) {
        store.crash_after = Some(point);
        let err = store.submit(&spec("ada", "k1", "h1"), T0).unwrap_err();
        assert!(err.to_string().contains("test crash"), "{err}");
        drop(store);
        let at_crash = counter_value(dir);
        let record = read_json::<KeyRecord>(&root(dir).join("state/keys/ada/k1.json")).unwrap();
        let (store, leftovers) = reopen(dir, T0 + 1);
        assert_eq!(counter_value(dir), at_crash, "a restart moved the counter");
        (store, leftovers, at_crash, record)
    }

    /// The counter's next id, or 1 before the first submit.
    fn counter_value(dir: &TempDir) -> u64 {
        counter(dir).map_or(1, |text| text.trim().parse().unwrap())
    }

    /// No run is left runnable or queued for execution after a restart.
    fn assert_nothing_runnable(store: &Store) {
        for meta in store.runs().unwrap() {
            assert!(meta.state.is_finished(), "{} is {}", meta.id, meta.state);
        }
        assert_eq!(store.active_run("ada", |_| false).unwrap(), None);
    }

    /// A resubmit of the crashed key answers from its key record when one survived, and otherwise
    /// makes exactly one new run, which a further resubmit returns.
    fn resubmit_once(dir: &TempDir, store: &mut Store, at_crash: u64) -> Submitted {
        let record = store.key_record("ada", "k1").unwrap();
        let before = store.runs().unwrap().len();
        let again = store.submit(&spec("ada", "k1", "h1"), T0 + 2).unwrap();
        let after = counter_value(dir);
        assert!(
            after >= at_crash,
            "the counter went back from {at_crash} to {after}"
        );
        match (&record, &again) {
            (Some(record), Submitted::Existing { id, .. }) => {
                assert_eq!(*id, record.id);
                assert_eq!(store.runs().unwrap().len(), before);
                assert_eq!(after, at_crash);
            }
            (None, Submitted::New(id)) => {
                assert_eq!(store.runs().unwrap().len(), before + 1);
                assert!(id.0 >= at_crash, "{id} reuses an id below {at_crash}");
                let third = store.submit(&spec("ada", "k1", "h1"), T0 + 3).unwrap();
                assert!(
                    matches!(third, Submitted::Existing { id: same, .. } if same == *id),
                    "{third:?}"
                );
                assert_eq!(store.runs().unwrap().len(), before + 1);
            }
            other => panic!("resubmit disagrees with the key record: {other:?}"),
        }
        again
    }

    #[test]
    fn a_crash_after_the_counter_leaves_no_run_and_the_id_is_skipped() {
        let (dir, store) = fresh();
        let (mut store, leftovers, at_crash, record) =
            crash_submit(&dir, store, CrashPoint::Counter);
        assert_eq!(at_crash, 2);
        assert_eq!(record, None);
        assert!(leftovers.is_empty());
        assert!(store.runs().unwrap().is_empty());
        assert_nothing_runnable(&store);
        let again = resubmit_once(&dir, &mut store, at_crash);
        assert_eq!(again, Submitted::New(RunId(2)));
    }

    #[test]
    fn a_crash_after_the_run_folder_leaves_an_orphan_the_sweep_removes() {
        let (dir, store) = fresh();
        let (mut store, leftovers, at_crash, record) =
            crash_submit(&dir, store, CrashPoint::RunDir);
        assert_eq!(at_crash, 2);
        assert_eq!(record, None);
        assert!(leftovers.is_empty());
        assert!(store.runs().unwrap().is_empty());
        assert_nothing_runnable(&store);
        let swept = store.sweep(T0 + 1, &Limits::default()).unwrap();
        assert_eq!(swept.orphans, [RunId(1)]);
        assert!(!store.run_dir(RunId(1)).exists());
        let again = resubmit_once(&dir, &mut store, at_crash);
        assert_eq!(again, Submitted::New(RunId(2)));
    }

    #[test]
    fn a_crash_after_meta_is_cancelled_on_restart_and_a_resubmit_gets_that_run() {
        let (dir, store) = fresh();
        let (mut store, leftovers, at_crash, record) = crash_submit(&dir, store, CrashPoint::Meta);
        assert_eq!(at_crash, 2);
        // No record survived the crash, so the one a resubmit reads below is recovery's.
        assert_eq!(record, None);
        assert!(leftovers.is_empty());
        assert_nothing_runnable(&store);
        let meta = store.meta(RunId(1)).unwrap().unwrap();
        assert_eq!(meta.state, State::Cancelled);
        assert_eq!(meta.reason.as_deref(), Some("service restarted"));
        let again = resubmit_once(&dir, &mut store, at_crash);
        assert_eq!(
            again,
            Submitted::Existing {
                id: RunId(1),
                state: State::Cancelled,
                code: None
            }
        );
    }

    #[test]
    fn a_crash_after_the_key_record_is_cancelled_on_restart() {
        let (dir, store) = fresh();
        let (mut store, leftovers, at_crash, record) =
            crash_submit(&dir, store, CrashPoint::KeyRecord);
        assert_eq!(at_crash, 2);
        // The submit wrote the record before the crash, so a resubmit gets the same id from it.
        let record = record.expect("the key record was written before the crash");
        assert_eq!((record.id, record.state), (RunId(1), State::Queued));
        assert!(leftovers.is_empty());
        assert_nothing_runnable(&store);
        assert_eq!(
            store.meta(RunId(1)).unwrap().unwrap().state,
            State::Cancelled
        );
        let again = resubmit_once(&dir, &mut store, at_crash);
        assert_eq!(
            again,
            Submitted::Existing {
                id: RunId(1),
                state: State::Cancelled,
                code: None
            }
        );
    }

    #[test]
    fn an_open_lock_line_is_a_leftover_on_every_restart_until_it_is_released() {
        let (dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        store
            .set_state(id, State::Admitting, Change::default(), T0)
            .unwrap();
        let change = Change {
            slot: Some("/locks/fable-heavy-1.lock".into()),
            lock_line: Some(lock_line(id, "ada")),
            ..Change::default()
        };
        store.set_state(id, State::Admitting, change, T0).unwrap();
        drop(store);
        for at in [T0 + 1, T0 + 2] {
            let (store, leftovers) = reopen(&dir, at);
            assert_eq!(leftovers.len(), 1, "{leftovers:?}");
            assert_eq!(leftovers[0].id, id);
            assert_eq!(leftovers[0].interrupted, State::Admitting);
            assert_eq!(leftovers[0].lock_line, Some(lock_line(id, "ada")));
            assert_nothing_runnable(&store);
            drop(store);
        }
        let (mut store, _) = reopen(&dir, T0 + 3);
        store.mark_released(id, T0 + 3).unwrap();
        drop(store);
        let (_store, leftovers) = reopen(&dir, T0 + 4);
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn a_crash_between_meta_and_key_record_in_a_state_change_is_repaired_on_restart() {
        let (dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        drive(&mut store, id, "ada", State::Running, T0);
        let mut meta = store.meta(id).unwrap().unwrap();
        meta.state = State::Failed;
        meta.code = Some(3);
        meta.ended_at = Some(T0 + 5);
        store.write_meta(&meta).unwrap();
        drop(store);
        let (store, _) = reopen(&dir, T0 + 6);
        let record = store.key_record("ada", "k1").unwrap().unwrap();
        assert_eq!(
            (record.id, record.state, record.code),
            (id, State::Failed, Some(3))
        );
    }

    #[test]
    fn restart_turns_running_and_spawning_into_lost_and_queued_and_admitting_into_cancelled() {
        let (dir, mut store) = fresh();
        let cases = [
            ("ada", State::Running, State::Lost),
            ("bo", State::Spawning, State::Lost),
            ("cy", State::Queued, State::Cancelled),
            ("di", State::Admitting, State::Cancelled),
        ];
        let ids: Vec<RunId> = cases
            .iter()
            .map(|(holder, live, _)| {
                let id = new_run(&mut store, holder, "k1");
                drive(&mut store, id, holder, *live, T0);
                id
            })
            .collect();
        drop(store);
        let (store, _) = reopen(&dir, T0 + 9);
        for (id, (holder, live, after)) in ids.into_iter().zip(cases) {
            let meta = store.meta(id).unwrap().unwrap();
            assert_eq!(meta.state, after, "{holder}");
            assert_eq!(meta.interrupted, Some(live), "{holder}");
            assert_eq!(meta.ended_at, Some(T0 + 9), "{holder}");
            assert!(
                meta.reason.unwrap().contains("service restarted"),
                "{holder}"
            );
            let record = store.key_record(holder, "k1").unwrap().unwrap();
            assert_eq!(record.state, after, "{holder}");
        }
    }

    #[test]
    fn restart_returns_admitting_and_lost_runs_with_their_lock_lines_and_pids() {
        let (dir, mut store) = fresh();
        let admitting = new_run(&mut store, "ada", "k1");
        drive(&mut store, admitting, "ada", State::Admitting, T0);
        let spawning = new_run(&mut store, "bo", "k1");
        drive(&mut store, spawning, "bo", State::Spawning, T0);
        let running = new_run(&mut store, "cy", "k1");
        drive(&mut store, running, "cy", State::Running, T0);
        let queued = new_run(&mut store, "di", "k1");
        drop(store);
        let (store, leftovers) = reopen(&dir, T0 + 1);
        let by_id = |id: RunId| leftovers.iter().find(|l| l.id == id);
        assert_eq!(leftovers.len(), 3, "{leftovers:?}");
        assert!(by_id(queued).is_none());

        let a = by_id(admitting).unwrap();
        assert_eq!(a.interrupted, State::Admitting);
        assert_eq!(
            a.lock_holder,
            format!("ada run=r1 svc={}", store.service_id())
        );
        assert_eq!(a.lock_line, Some(lock_line(admitting, "ada")));
        // The drive records a line in the form this store wrote before its lines carried an id.
        assert!(
            a.lock_line
                .as_ref()
                .unwrap()
                .starts_with(&format!("{} ", admitting.lock_holder("ada")))
        );

        let s = by_id(spawning).unwrap();
        assert_eq!(s.interrupted, State::Spawning);
        assert_eq!(s.lock_line, Some(lock_line(spawning, "bo")));
        assert_eq!(s.child_pid, None, "a spawning run may have no child yet");

        let r = by_id(running).unwrap();
        assert_eq!(r.interrupted, State::Running);
        assert_eq!(r.slot, Some(PathBuf::from("/locks/fable-heavy-1.lock")));
        assert_eq!((r.child_pid, r.pgid), (Some(5003), Some(5003)));
        assert_eq!(r.child_start_time, Some(T0));
    }

    /// An incidental duplicate of the lock's descriptor, as a child being started holds one,
    /// never keeps the lock alive past the owner's orderly release, and closing it later never
    /// frees a successor's lock.
    #[test]
    fn an_orderly_release_frees_the_lock_while_a_duplicate_stays_open() {
        let dir = TempDir::new().unwrap();
        let open = || Store::open(OpenKey::for_tests(), &root(&dir));
        let refused = |what: &str| {
            let err = format!(
                "{:#}",
                open().err().unwrap_or_else(|| panic!("{what}: opened"))
            );
            assert!(err.contains("holds"), "{what}: {err}");
        };
        let owner = open().unwrap();
        let duplicate = owner.store.serve_lock_file().try_clone().unwrap();
        refused("a second opener while the owner lives");
        drop(owner);
        let successor = open().expect("a reopen after the owner's release, the duplicate open");
        drop(duplicate);
        refused("a second opener after the old duplicate closed");
        drop(successor);
        open().expect("a reopen after the successor's release");
    }

    #[test]
    fn restart_never_leaves_a_run_runnable() {
        let (dir, mut store) = fresh();
        let holders = ["h0", "h1", "h2", "h3", "h4", "h5", "h6"];
        for (holder, state) in holders.iter().zip([
            State::Queued,
            State::Admitting,
            State::Spawning,
            State::Running,
            State::Ok,
            State::Failed,
            State::Cancelled,
        ]) {
            let id = new_run(&mut store, holder, "k1");
            if state.is_finished() {
                let code = matches!(state, State::Ok | State::Failed).then_some(0);
                finish(&mut store, id, holder, state, code, T0);
            } else {
                drive(&mut store, id, holder, state, T0);
            }
        }
        drop(store);
        let (store, leftovers) = reopen(&dir, T0 + 1);
        for meta in store.runs().unwrap() {
            assert!(meta.state.is_finished(), "{} is {}", meta.id, meta.state);
        }
        for holder in holders {
            assert_eq!(
                store.active_run(holder, |_| false).unwrap(),
                None,
                "{holder}"
            );
        }
        for leftover in &leftovers {
            let state = store.meta(leftover.id).unwrap().unwrap().state;
            assert!(matches!(state, State::Lost | State::Cancelled), "{state}");
        }
        drop(store);
        let (store, _) = reopen(&dir, T0 + 2);
        assert!(store.runs().unwrap().iter().all(|m| m.state.is_finished()));
    }

    #[test]
    fn a_finished_run_keeps_its_state_and_end_time_across_a_restart() {
        let (dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        finish(&mut store, id, "ada", State::Ok, Some(0), T0 + 3);
        drop(store);
        let (store, leftovers) = reopen(&dir, T0 + 9);
        assert!(leftovers.is_empty());
        let meta = store.meta(id).unwrap().unwrap();
        assert_eq!(
            (meta.state, meta.ended_at, meta.interrupted),
            (State::Ok, Some(T0 + 3), None)
        );
    }

    #[test]
    fn a_lost_run_is_returned_on_each_restart_until_its_lock_is_released() {
        let (dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        drive(&mut store, id, "ada", State::Running, T0);
        drop(store);
        let (store, leftovers) = reopen(&dir, T0 + 1);
        assert_eq!(leftovers.len(), 1);
        drop(store);
        let (mut store, leftovers) = reopen(&dir, T0 + 2);
        assert_eq!(leftovers.len(), 1);
        assert_eq!(leftovers[0].interrupted, State::Running);
        store.mark_released(id, T0 + 2).unwrap();
        drop(store);
        let (_store, leftovers) = reopen(&dir, T0 + 3);
        assert!(leftovers.is_empty());
    }

    #[test]
    fn an_acked_ok_run_loses_its_output_at_once() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        finish(&mut store, id, "ada", State::Ok, Some(0), T0);
        write_output(&store, id, 10);
        assert!(store.ack(id, "ada", T0 + 1).unwrap());
        assert!(!store.output_path(id).exists());
        let meta = store.meta(id).unwrap().unwrap();
        assert_eq!(
            (meta.state, meta.code, meta.acked, meta.output_removed_at),
            (State::Ok, Some(0), true, Some(T0 + 1)),
            "result still answers from meta"
        );
        assert!(!store.ack(id, "ada", T0 + 2).unwrap());
    }

    #[test]
    fn only_the_submitting_holder_can_ack() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        finish(&mut store, id, "ada", State::Ok, Some(0), T0);
        let err = store.ack(id, "bo", T0).unwrap_err();
        assert!(err.to_string().contains("belongs to holder"), "{err}");
        assert!(store.run_dir(id).exists());
    }

    #[test]
    fn an_ack_of_a_failed_run_keeps_it() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        finish(&mut store, id, "ada", State::Failed, Some(3), T0);
        write_output(&store, id, 10);
        assert!(!store.ack(id, "ada", T0).unwrap());
        store.sweep(T0 + 1, &Limits::default()).unwrap();
        assert!(store.output_path(id).exists());
    }

    #[test]
    fn an_acked_ok_run_whose_lock_is_held_goes_once_the_lock_is_released() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        drive(&mut store, id, "ada", State::Running, T0);
        let change = Change {
            code: Some(0),
            ..Change::default()
        };
        store.set_state(id, State::Ok, change, T0).unwrap();
        write_output(&store, id, 10);
        assert!(!store.ack(id, "ada", T0).unwrap());
        store.sweep(T0, &Limits::default()).unwrap();
        assert!(store.output_path(id).exists());
        store.mark_released(id, T0).unwrap();
        let swept = store.sweep(T0, &Limits::default()).unwrap();
        assert_eq!(swept.outputs, [id]);
        assert!(swept.runs.is_empty());
        assert!(!store.output_path(id).exists());
        assert!(store.meta(id).unwrap().is_some());
    }

    #[test]
    fn the_sweep_removes_the_hold_file_with_the_output_once_the_slot_is_released() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        drive(&mut store, id, "ada", State::Running, T0);
        let change = Change {
            code: Some(0),
            ..Change::default()
        };
        store.set_state(id, State::Ok, change, T0).unwrap();
        write_output(&store, id, 10);
        let output = store.output_path(id);
        let beside = [output_id_path(&output), hold_path(&output)];
        for path in &beside {
            fs::write(path, b"").unwrap();
        }
        assert!(!store.ack(id, "ada", T0).unwrap());
        store.sweep(T0, &Limits::default()).unwrap();
        for path in &beside {
            assert!(
                path.exists(),
                "kept while the slot is held: {}",
                path.display()
            );
        }
        store.mark_released(id, T0).unwrap();
        let swept = store.sweep(T0, &Limits::default()).unwrap();
        assert_eq!(swept.outputs, [id]);
        assert!(!output.exists());
        for path in &beside {
            assert!(
                !path.exists(),
                "removed with the output: {}",
                path.display()
            );
        }
        assert!(store.meta(id).unwrap().is_some());
    }

    #[test]
    fn an_unacked_ok_runs_folder_is_removed_48_hours_after_its_end() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        finish(&mut store, id, "ada", State::Ok, Some(0), T0);
        write_output(&store, id, 10);
        let limits = Limits::default();
        let swept = store.sweep(T0 + RUN_KEEP_SECS - 1, &limits).unwrap();
        assert_eq!(swept, Swept::default());
        assert!(store.output_path(id).exists());
        let swept = store.sweep(T0 + RUN_KEEP_SECS, &limits).unwrap();
        assert_eq!(swept.runs, [id]);
        assert!(swept.outputs.is_empty());
        assert!(!store.run_dir(id).exists());
    }

    #[test]
    fn a_finished_runs_meta_stays_until_its_key_record_would_go() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        finish(&mut store, id, "ada", State::Ok, Some(0), T0);
        assert!(store.ack(id, "ada", T0).unwrap());
        let limits = Limits::default();
        let swept = store.sweep(T0 + RUN_KEEP_SECS - 1, &limits).unwrap();
        assert_eq!(swept, Swept::default());
        assert!(store.meta(id).unwrap().is_some());
        let swept = store.sweep(T0 + RUN_KEEP_SECS, &limits).unwrap();
        assert_eq!(swept.runs, [id]);
        assert!(!store.run_dir(id).exists());
    }

    #[test]
    fn failed_lost_and_cancelled_runs_are_kept_48_hours() {
        let (_dir, mut store) = fresh();
        let mut ids = Vec::new();
        for (holder, state, code) in [
            ("ada", State::Failed, Some(3)),
            ("bo", State::Lost, None),
            ("cy", State::Cancelled, None),
        ] {
            let id = new_run(&mut store, holder, "k1");
            finish(&mut store, id, holder, state, code, T0);
            ids.push(id);
        }
        let limits = Limits::default();
        assert!(
            store
                .sweep(T0 + RUN_KEEP_SECS - 1, &limits)
                .unwrap()
                .runs
                .is_empty()
        );
        assert_eq!(store.sweep(T0 + RUN_KEEP_SECS, &limits).unwrap().runs, ids);
    }

    #[test]
    fn a_key_record_outlives_its_swept_output_and_answers_with_the_same_id_and_code() {
        let (dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        finish(&mut store, id, "ada", State::Ok, Some(0), T0);
        write_output(&store, id, 10);
        assert!(store.ack(id, "ada", T0).unwrap());
        store.sweep(T0 + 1, &Limits::default()).unwrap();
        assert!(!store.output_path(id).exists());
        let again = store.submit(&spec("ada", "k1", "h1"), T0 + 2).unwrap();
        assert_eq!(
            again,
            Submitted::Existing {
                id,
                state: State::Ok,
                code: Some(0)
            }
        );
        assert_eq!(counter(&dir).as_deref(), Some("2\n"));
    }

    #[test]
    fn the_sweep_removes_only_an_ended_runs_own_folder_past_its_48_hours() {
        use std::os::unix::fs::symlink;
        let (dir, mut store) = fresh();
        let now = T0 + 60 * HOUR;
        let (ended_47, ended_49) = (now - 47 * HOUR, now - 49 * HOUR);
        let kept_47 = new_run(&mut store, "ada", "k47");
        finish(&mut store, kept_47, "ada", State::Ok, Some(0), ended_47);
        write_output(&store, kept_47, 10);
        let gone_49 = new_run(&mut store, "ada", "k49");
        finish(&mut store, gone_49, "ada", State::Failed, Some(1), ended_49);
        write_output(&store, gone_49, 10);
        let running = new_run(&mut store, "ada", "krun");
        drive(&mut store, running, "ada", State::Running, T0);
        write_output(&store, running, 10);
        let queued = new_run(&mut store, "ada", "kq");
        // A folder outside the runs folder, linked from inside a run that goes and from the runs
        // folder itself.
        let outside = dir.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join(META_FILE), b"{}").unwrap();
        symlink(&outside, store.run_dir(gone_49).join("link")).unwrap();
        let linked = store.run_dir(RunId(900));
        symlink(&outside, &linked).unwrap();
        let stray_file = store.runs_dir().join("notes.txt");
        fs::write(&stray_file, b"x").unwrap();
        let stray_folder = store.runs_dir().join("scratch");
        fs::create_dir(&stray_folder).unwrap();

        let swept = store.sweep(now, &Limits::default()).unwrap();

        assert_eq!(swept.runs, [gone_49]);
        assert_eq!(
            swept.line().as_deref(),
            Some("heavy: removed 1 run log older than 48 hours")
        );
        let cases = [
            ("ended 47 hours ago", store.output_path(kept_47), true),
            ("ended 49 hours ago", store.run_dir(gone_49), false),
            ("running for 60 hours", store.output_path(running), true),
            ("queued", store.run_dir(queued).join(META_FILE), true),
            ("a stray file", stray_file, true),
            ("a stray folder", stray_folder, true),
            ("a symlink in the runs folder", linked.clone(), true),
            ("what the symlinks point at", outside.join(META_FILE), true),
        ];
        for (case, path, kept) in cases {
            assert_eq!(path.exists(), kept, "{case}: {}", path.display());
        }
        assert!(fs::symlink_metadata(&linked).unwrap().is_symlink());
    }

    #[test]
    fn the_sweep_line_counts_the_removed_run_folders() {
        for (runs, line) in [
            (vec![], None),
            (
                vec![RunId(1)],
                Some("heavy: removed 1 run log older than 48 hours"),
            ),
            (
                vec![RunId(1), RunId(2)],
                Some("heavy: removed 2 run logs older than 48 hours"),
            ),
        ] {
            let swept = Swept {
                runs,
                ..Swept::default()
            };
            assert_eq!(swept.line().as_deref(), line, "{swept:?}");
        }
    }

    #[test]
    fn key_records_are_removed_48_hours_after_their_run_finished() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        finish(&mut store, id, "ada", State::Failed, Some(1), T0 + 100);
        let limits = Limits::default();
        let swept = store.sweep(T0 + 100 + RUN_KEEP_SECS - 1, &limits).unwrap();
        assert!(swept.keys.is_empty());
        let swept = store.sweep(T0 + 100 + RUN_KEEP_SECS, &limits).unwrap();
        assert_eq!(swept.keys, [("ada".to_string(), "k1".to_string())]);
        assert_eq!(store.key_record("ada", "k1").unwrap(), None);
        assert!(!store.keys_dir().join("ada").exists());
        assert_eq!(new_run(&mut store, "ada", "k1"), RunId(2));
    }

    #[test]
    fn a_key_record_of_an_unfinished_run_is_never_swept() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        drive(&mut store, id, "ada", State::Running, T0);
        write_output(&store, id, 1000);
        let limits = Limits {
            total_bytes: 0,
            ..Limits::default()
        };
        let swept = store.sweep(T0 + 1000 * HOUR, &limits).unwrap();
        assert_eq!(swept, Swept::default());
        assert!(store.key_record("ada", "k1").unwrap().is_some());
        assert!(store.output_path(id).exists());
    }

    #[test]
    fn past_the_size_cap_the_oldest_finished_output_goes_first() {
        let (_dir, mut store) = fresh();
        let mut ids = Vec::new();
        for (n, holder) in ["ada", "bo", "cy"].into_iter().enumerate() {
            let id = new_run(&mut store, holder, "k1");
            // Ended newest first, so age order differs from id order.
            finish(
                &mut store,
                id,
                holder,
                State::Failed,
                Some(1),
                T0 + 30 - n as u64 * 10,
            );
            write_output(&store, id, 100);
            ids.push(id);
        }
        let live = new_run(&mut store, "di", "k1");
        drive(&mut store, live, "di", State::Running, T0);
        write_output(&store, live, 100);
        let total: u64 = ids
            .iter()
            .chain([&live])
            .map(|id| store.run_bytes(*id).unwrap())
            .sum();

        let limits = Limits {
            total_bytes: total - 1,
            ..Limits::default()
        };
        let swept = store.sweep(T0 + 40, &limits).unwrap();
        assert_eq!(
            swept.outputs,
            [ids[2]],
            "the run that ended first goes first"
        );
        assert!(swept.runs.is_empty(), "meta never goes by size");
        assert!(swept.keys.is_empty(), "key records never go by size");

        let limits = Limits {
            total_bytes: 0,
            ..Limits::default()
        };
        let swept = store.sweep(T0 + 40, &limits).unwrap();
        assert_eq!(swept.outputs, [ids[1], ids[0]]);
        for id in &ids {
            assert!(store.meta(*id).unwrap().is_some(), "{id}");
        }
        assert!(
            store.output_path(live).exists(),
            "a live run is never swept"
        );
        for holder in ["ada", "bo", "cy", "di"] {
            assert!(
                store.key_record(holder, "k1").unwrap().is_some(),
                "{holder}"
            );
        }
    }

    #[test]
    fn a_run_whose_lock_is_not_released_is_never_swept() {
        let (dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        drive(&mut store, id, "ada", State::Running, T0);
        drop(store);
        let (mut store, _) = reopen(&dir, T0 + 1);
        let limits = Limits {
            total_bytes: 0,
            ..Limits::default()
        };
        write_output(&store, id, 10);
        let swept = store.sweep(T0 + 1000 * HOUR, &limits).unwrap();
        assert!(
            swept.runs.is_empty() && swept.outputs.is_empty(),
            "{swept:?}"
        );
        assert!(store.meta(id).unwrap().is_some());
        assert!(store.output_path(id).exists());
        store.mark_released(id, T0 + 1000 * HOUR).unwrap();
        assert_eq!(store.sweep(T0 + 1000 * HOUR, &limits).unwrap().runs, [id]);
    }

    #[test]
    fn the_sweep_clears_temp_files_a_crash_left_mid_write() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        let temps = [
            store.run_dir(id).join(format!("{META_FILE}{TEMP_SUFFIX}")),
            store
                .keys_dir()
                .join("ada")
                .join(format!("k2.json{TEMP_SUFFIX}")),
            store
                .state_dir()
                .join(format!("{NEXT_ID_FILE}{TEMP_SUFFIX}")),
        ];
        for temp in &temps {
            fs::write(temp, b"half").unwrap();
        }
        store.sweep(T0, &Limits::default()).unwrap();
        for temp in &temps {
            assert!(!temp.exists(), "{}", temp.display());
        }
        assert_eq!(store.meta(id).unwrap().unwrap().state, State::Queued);
    }

    #[test]
    fn a_finished_run_whose_lock_was_never_released_is_returned_on_restart() {
        let (dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        drive(&mut store, id, "ada", State::Running, T0);
        let change = Change {
            code: Some(0),
            ..Change::default()
        };
        store.set_state(id, State::Ok, change, T0 + 1).unwrap();
        drop(store);
        let (mut store, leftovers) = reopen(&dir, T0 + 2);
        assert_eq!(leftovers.len(), 1, "{leftovers:?}");
        assert_eq!(leftovers[0].id, id);
        assert_eq!(leftovers[0].interrupted, State::Ok);
        assert_eq!(leftovers[0].lock_line, Some(lock_line(id, "ada")));
        assert_eq!(store.meta(id).unwrap().unwrap().state, State::Ok);
        store.mark_released(id, T0 + 3).unwrap();
        drop(store);
        let (_store, leftovers) = reopen(&dir, T0 + 4);
        assert!(leftovers.is_empty());
    }

    #[test]
    fn an_admission_whose_lock_line_meta_missed_is_never_swept_and_comes_back_each_restart() {
        let (dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        store
            .set_state(id, State::Admitting, Change::default(), T0)
            .unwrap();
        drop(store);
        let (mut store, leftovers) = reopen(&dir, T0 + 1);
        assert_eq!(leftovers.len(), 1, "{leftovers:?}");
        assert_eq!(
            (leftovers[0].interrupted, &leftovers[0].lock_line),
            (State::Admitting, &None)
        );
        let limits = Limits {
            total_bytes: 0,
            ..Limits::default()
        };
        let swept = store.sweep(T0 + 1000 * HOUR, &limits).unwrap();
        assert!(swept.runs.is_empty(), "{swept:?}");
        assert!(store.meta(id).unwrap().is_some());
        drop(store);
        let (_store, leftovers) = reopen(&dir, T0 + 1000 * HOUR);
        assert_eq!(leftovers.len(), 1, "{leftovers:?}");
    }

    /// Whose a line is for a store whose id is `0a1b2c3e` and that gave out runs below 2.
    const MINE: Mine = Mine {
        service: ServiceId(0x0a1b_2c3e),
        issued_below: 2,
    };

    #[test]
    fn a_leftover_owns_only_its_own_runs_lock_line() {
        let meta = Meta::queued(RunId(1), &spec("ada", "k1", "h1"), "e", T0);
        let leftover = Leftover::of(&meta, MINE);
        assert!(leftover.owns_lock_line("ada run=r1 pid=7 token=00000000000000ff\n"));
        assert!(
            leftover.owns_lock_line("ada run=r1 svc=0a1b2c3e pid=7 token=00000000000000ff\n"),
            "a line with this service's id"
        );
        for line in [
            "ada run=r12 pid=7 token=00000000000000ff\n",
            "ada run=r1",
            "bo run=r1 pid=7 token=00000000000000ff\n",
            "ada run=r2 pid=7 token=00000000000000ff\n",
            "ada run=r01 pid=7 token=00000000000000ff\n",
            "ada run=r1 svc=0a1b2c3d pid=7 token=00000000000000ff\n",
        ] {
            assert!(!leftover.owns_lock_line(line), "{line}");
        }
    }

    #[test]
    fn a_recorded_line_is_the_runs_by_its_holder_form_whatever_service_id_it_carries() {
        let id = RunId(1);
        for line in [
            "ada run=r1 pid=7 token=00000000000000ff\n",
            "ada run=r1 svc=0a1b2c3e pid=7 token=00000000000000ff\n",
            "ada run=r1 svc=0a1b2c3d pid=7 token=00000000000000ff\n",
        ] {
            assert!(id.is_line_of(line, "ada"), "{line}");
        }
        for line in [
            "ada run=r12 svc=0a1b2c3d pid=7 token=00000000000000ff\n",
            "ada run=r1",
            "bo run=r1 svc=0a1b2c3d pid=7 token=00000000000000ff\n",
            "ada run=r01 svc=0a1b2c3d pid=7 token=00000000000000ff\n",
        ] {
            assert!(!id.is_line_of(line, "ada"), "{line}");
        }
    }

    #[test]
    fn a_lock_line_gives_its_name_in_parts_and_only_the_stores_own_spelling_names_a_run() {
        let line = "ada run=r12 svc=0a1b2c3d pid=7 token=00000000000000ff\n";
        let named = lock_line_name(line).unwrap();
        assert_eq!(
            (named.holder, named.run, named.service),
            ("ada", Some("12"), Some(0x0a1b_2c3d))
        );
        assert!(RunId(12).is_named_by(&named));
        assert!(
            !RunId(12).owns_line(line, "ada", MINE),
            "a line with another service's id is that service's"
        );
        let own = "ada run=r12 svc=0a1b2c3e pid=7 token=00000000000000ff\n";
        assert!(
            RunId(12).owns_line(own, "ada", MINE),
            "a line with this service's id is its own, whatever its number"
        );
        let padded = lock_line_name("ada run=r01 pid=7 token=00000000000000ff\n").unwrap();
        assert_eq!(padded.run_number(), Some(1));
        assert!(!RunId(1).is_named_by(&padded), "r01 is not r1");
        assert!(RunId(1).owns_line("ada run=r1 pid=7 token=00000000000000ff\n", "ada", MINE));
        for other in [
            "ada run=r1 pid=7",
            "ada run=r1 pid=7 token=00000000000000ff",
        ] {
            assert_eq!(lock_line_name(other), None, "{other:?}");
        }
    }

    #[test]
    fn a_leftover_refuses_a_lock_line_cut_short() {
        let meta = Meta::queued(RunId(1), &spec("ada", "k1", "h1"), "e", T0);
        let leftover = Leftover::of(&meta, MINE);
        let line = "ada run=r1 pid=7 token=00000000000000ff\n";
        for cut in 0..line.len() {
            assert!(!leftover.owns_lock_line(&line[..cut]), "{:?}", &line[..cut]);
        }
        assert!(leftover.owns_lock_line(line));
    }

    #[test]
    fn a_run_sent_back_to_the_queue_drops_its_slot_and_is_swept_once_cancelled() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        drive(&mut store, id, "ada", State::Admitting, T0);
        store.mark_released(id, T0).unwrap();
        let meta = store
            .set_state(id, State::Queued, Change::default(), T0)
            .unwrap();
        assert_eq!((meta.slot, meta.lock_line), (None, None));
        store
            .set_state(id, State::Cancelled, Change::default(), T0)
            .unwrap();
        let swept = store.sweep(T0 + 1000 * HOUR, &Limits::default()).unwrap();
        assert_eq!(swept.runs, [id]);
    }

    #[test]
    fn a_readmission_after_a_release_is_returned_when_a_restart_cuts_it() {
        let (dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        drive(&mut store, id, "ada", State::Admitting, T0);
        store.mark_released(id, T0).unwrap();
        store
            .set_state(id, State::Queued, Change::default(), T0)
            .unwrap();
        store
            .set_state(id, State::Admitting, Change::default(), T0 + 1)
            .unwrap();
        drop(store);
        let (_store, leftovers) = reopen(&dir, T0 + 2);
        assert_eq!(leftovers.len(), 1, "{leftovers:?}");
        assert_eq!(leftovers[0].interrupted, State::Admitting);
        assert_eq!(leftovers[0].lock_line, None);
    }

    #[test]
    fn a_key_record_naming_a_later_run_of_the_same_key_is_left_alone_on_restart() {
        let (dir, mut store) = fresh();
        let r1 = new_run(&mut store, "ada", "k1");
        drive(&mut store, r1, "ada", State::Running, T0);
        drop(store);
        let (mut store, _) = reopen(&dir, T0 + 1);
        // The sweep keeps a key record while its run's lock is open; removing it by hand stands
        // for a record gone while r1's meta stays.
        fs::remove_file(store.key_path("ada", "k1")).unwrap();
        let later = T0 + 1 + 72 * HOUR;
        let r2 = match store.submit(&spec("ada", "k1", "h1"), later).unwrap() {
            Submitted::New(id) => id,
            other => panic!("expected a new run, got {other:?}"),
        };
        drive(&mut store, r2, "ada", State::Running, later);
        drop(store);
        let (store, _) = reopen(&dir, later + 1);
        let record = store.key_record("ada", "k1").unwrap().unwrap();
        assert_eq!((record.id, record.state), (r2, State::Lost));
    }

    #[test]
    fn a_missing_key_record_of_a_finished_run_is_not_remade_on_restart() {
        let (dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        drive(&mut store, id, "ada", State::Running, T0);
        let change = Change {
            code: Some(1),
            ..Change::default()
        };
        store.set_state(id, State::Failed, change, T0).unwrap();
        fs::remove_file(store.key_path("ada", "k1")).unwrap();
        drop(store);
        let (store, leftovers) = reopen(&dir, T0 + 72 * HOUR + 1);
        assert_eq!(leftovers.len(), 1, "{leftovers:?}");
        assert_eq!(store.key_record("ada", "k1").unwrap(), None);
    }

    #[test]
    fn a_key_record_past_its_time_is_kept_while_its_runs_lock_is_open() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        drive(&mut store, id, "ada", State::Running, T0);
        let change = Change {
            code: Some(1),
            ..Change::default()
        };
        store.set_state(id, State::Failed, change, T0).unwrap();
        let limits = Limits::default();
        let swept = store.sweep(T0 + 1000 * HOUR, &limits).unwrap();
        assert!(swept.keys.is_empty(), "{swept:?}");
        assert!(store.key_record("ada", "k1").unwrap().is_some());
        store.mark_released(id, T0 + 1000 * HOUR).unwrap();
        let swept = store.sweep(T0 + 1000 * HOUR, &limits).unwrap();
        assert_eq!(swept.keys, [("ada".to_string(), "k1".to_string())]);
        assert_eq!(swept.runs, [id]);
        assert_eq!(store.key_record("ada", "k1").unwrap(), None);
    }

    #[test]
    fn a_move_back_to_the_queue_is_refused_while_the_slot_lock_is_open() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        drive(&mut store, id, "ada", State::Admitting, T0);
        let err = store
            .set_state(id, State::Queued, Change::default(), T0)
            .unwrap_err();
        assert!(err.to_string().contains("slot lock is open"), "{err}");
        let meta = store.meta(id).unwrap().unwrap();
        assert_eq!(
            (meta.state, meta.lock_line),
            (State::Admitting, Some(lock_line(id, "ada")))
        );
        store.mark_released(id, T0).unwrap();
        let meta = store
            .set_state(id, State::Queued, Change::default(), T0)
            .unwrap();
        assert_eq!((meta.state, meta.lock_line), (State::Queued, None));
    }

    #[test]
    fn an_admission_cannot_end_while_its_slot_lock_is_open() {
        for end in [State::Cancelled, State::Lost] {
            let (dir, mut store) = fresh();
            let id = new_run(&mut store, "ada", "k1");
            // Admitting with no lock line yet: the lock may be taken but not recorded.
            store
                .set_state(id, State::Admitting, Change::default(), T0)
                .unwrap();
            let err = store.set_state(id, end, Change::default(), T0).unwrap_err();
            assert!(
                err.to_string().contains("slot lock is open"),
                "{end}: {err}"
            );
            assert_eq!(store.meta(id).unwrap().unwrap().state, State::Admitting);
            // A restart in that window still accounts for the claim, and keeps doing so.
            drop(store);
            for _ in 0..2 {
                let (again, leftovers) = reopen(&dir, T0 + 1);
                let found: Vec<_> = leftovers.iter().map(|l| (l.id, l.interrupted)).collect();
                assert_eq!(found, [(id, State::Admitting)], "{end}");
                drop(again);
            }
            // The control: the caller shows no lock was taken, releases, and only then the claim
            // goes.
            let (mut store, _) = reopen(&dir, T0 + 2);
            store.mark_released(id, T0 + 2).unwrap();
            drop(store);
            let (_store, leftovers) = reopen(&dir, T0 + 3);
            assert!(leftovers.is_empty(), "{end}: {leftovers:?}");
        }
    }

    #[test]
    fn an_admission_ends_once_its_release_is_recorded() {
        for end in [State::Cancelled, State::Lost] {
            let (_dir, mut store) = fresh();
            let id = new_run(&mut store, "ada", "k1");
            store
                .set_state(id, State::Admitting, Change::default(), T0)
                .unwrap();
            store.mark_released(id, T0).unwrap();
            let meta = store.set_state(id, end, Change::default(), T0).unwrap();
            assert_eq!(meta.state, end);
        }
    }

    #[test]
    fn a_move_into_admitting_is_refused_while_the_slot_lock_is_open() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        let mut meta = store.meta(id).unwrap().unwrap();
        meta.lock_line = Some(lock_line(id, "ada"));
        store.write_meta(&meta).unwrap();
        let err = store
            .set_state(id, State::Admitting, Change::default(), T0)
            .unwrap_err();
        assert!(err.to_string().contains("slot lock is open"), "{err}");
        assert_eq!(store.meta(id).unwrap().unwrap(), meta);
    }

    #[test]
    fn a_second_open_fails_while_the_first_store_lives_and_succeeds_after_it_drops() {
        let (dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        drive(&mut store, id, "ada", State::Running, T0);
        let Err(err) = Store::open(OpenKey::for_tests(), &root(&dir)) else {
            panic!("a second open succeeded while the first store lives");
        };
        assert!(err.to_string().contains(SERVE_LOCK_FILE), "{err:#}");
        assert_eq!(
            store.meta(id).unwrap().unwrap().state,
            State::Running,
            "the refused open recovered nothing"
        );
        drop(store);
        let (store, leftovers) = reopen(&dir, T0 + 2);
        assert_eq!(leftovers.len(), 1, "{leftovers:?}");
        assert_eq!(store.meta(id).unwrap().unwrap().state, State::Lost);
    }

    // Assumes a non-root run: root ignores these permission bits.
    #[test]
    fn a_failed_key_record_write_leaves_no_run_behind() {
        let (dir, mut store) = fresh();
        let keys = root(&dir).join("state/keys/ada");
        fs::create_dir(&keys).unwrap();
        fs::set_permissions(&keys, fs::Permissions::from_mode(0o500)).unwrap();
        let err = store.submit(&spec("ada", "k1", "h1"), T0).unwrap_err();
        fs::set_permissions(&keys, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(matches!(err, SubmitError::Store(_)), "{err:?}");
        assert!(!store.run_dir(RunId(1)).exists());
        assert!(store.runs().unwrap().is_empty());
        assert_eq!(store.active_run("ada", |_| false).unwrap(), None);
        assert_eq!(store.key_record("ada", "k1").unwrap(), None);
        assert_eq!(new_run(&mut store, "ada", "k1"), RunId(2));
    }

    #[test]
    fn only_the_stores_own_spelling_names_a_run_folder() {
        assert_eq!(RunId::from_folder_name("r1"), Some(RunId(1)));
        assert_eq!(RunId::from_folder_name("r12"), Some(RunId(12)));
        for name in ["r01", "r+1", "r", "1", "r-1", "rx", "R1"] {
            assert_eq!(RunId::from_folder_name(name), None, "{name}");
        }
    }

    #[test]
    fn a_counter_that_holds_no_number_fails_the_submit() {
        let (dir, mut store) = fresh();
        fs::write(root(&dir).join("state").join(NEXT_ID_FILE), b"x\n").unwrap();
        let err = store.submit(&spec("ada", "k1", "h1"), T0).unwrap_err();
        assert!(matches!(err, SubmitError::Numbering(_)), "{err:?}");
        assert!(err.to_string().contains("does not hold a number"), "{err}");
        assert!(store.runs().unwrap().is_empty());
    }

    #[test]
    fn a_counter_deleted_while_the_store_is_open_gives_out_no_number() {
        let (dir, mut store) = fresh();
        assert_eq!(new_run(&mut store, "ada", "k1"), RunId(1));
        let epoch = store.epoch().to_string();
        fs::remove_file(root(&dir).join("state").join(NEXT_ID_FILE)).unwrap();
        for key in ["k2", "k3"] {
            let err = store.submit(&spec("ada", key, "h1"), T0).unwrap_err();
            assert!(matches!(err, SubmitError::Numbering(_)), "{err:?}");
            assert!(err.to_string().contains("is missing"), "{err}");
            assert!(err.to_string().contains("restarts"), "{err}");
        }
        assert_eq!(counter(&dir), None, "a refused submit writes no counter");
        assert_eq!(store.epoch(), epoch, "only an open renews the epoch");
        assert_eq!(store.runs().unwrap().len(), 1);
        assert_eq!(store.key_record("ada", "k2").unwrap(), None);

        drop(store);
        let (mut store, _) = reopen(&dir, T0);
        assert_ne!(store.epoch(), epoch);
        assert_eq!(
            new_run(&mut store, "ada", "k2"),
            RunId(2),
            "past the run on disk"
        );
    }

    #[test]
    fn a_counter_moved_back_while_the_store_is_open_gives_out_no_number() {
        let (dir, mut store) = fresh();
        new_run(&mut store, "ada", "k1");
        new_run(&mut store, "ada", "k2");
        let epoch = store.epoch().to_string();
        let counter_path = root(&dir).join("state").join(NEXT_ID_FILE);
        fs::write(&counter_path, b"1\n").unwrap();
        let err = store.submit(&spec("ada", "k3", "h1"), T0).unwrap_err();
        assert!(matches!(err, SubmitError::Numbering(_)), "{err:?}");
        assert!(err.to_string().contains("went back to 1"), "{err}");

        // The epoch file moved back with it: the store still knows what it gave out.
        let epoch_path = root(&dir).join("state").join(EPOCH_FILE);
        fs::write(&epoch_path, format!("{epoch} 1\n")).unwrap();
        let err = store.submit(&spec("ada", "k3", "h1"), T0).unwrap_err();
        assert!(matches!(err, SubmitError::Numbering(_)), "{err:?}");
        assert!(err.to_string().contains("below 3"), "{err}");
        assert_eq!(store.epoch(), epoch);
        assert_eq!(store.runs().unwrap().len(), 2);
        assert_eq!(counter(&dir).as_deref(), Some("1\n"));

        drop(store);
        let (mut store, _) = reopen(&dir, T0);
        assert_ne!(store.epoch(), epoch);
        assert_eq!(
            new_run(&mut store, "ada", "k3"),
            RunId(3),
            "no number in use again"
        );
    }

    #[test]
    fn a_state_folder_deleted_before_an_open_gets_a_new_epoch_and_numbers_past_every_run() {
        let (dir, mut store) = fresh();
        let first = new_run(&mut store, "ada", "k1");
        let second = new_run(&mut store, "bo", "k1");
        let epoch = store.epoch().to_string();
        drop(store);
        fs::remove_dir_all(root(&dir).join("state")).unwrap();

        let (mut store, _) = reopen(&dir, T0 + 1);
        assert_ne!(store.epoch(), epoch);
        assert_eq!(read_epoch(&root(&dir)).unwrap(), store.epoch());
        assert_eq!(counter(&dir).as_deref(), Some("3\n"));
        for id in [first, second] {
            assert_eq!(
                store.meta(id).unwrap().unwrap().epoch.as_deref(),
                Some(epoch.as_str()),
                "{id} keeps the epoch it was submitted under"
            );
        }
        let third = new_run(&mut store, "cy", "k1");
        assert_eq!(third, RunId(3));
        assert_eq!(
            store.meta(third).unwrap().unwrap().epoch.as_deref(),
            Some(store.epoch())
        );
    }

    #[test]
    fn a_run_records_the_session_that_submitted_it() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        let meta = store.meta(id).unwrap().unwrap();
        assert_eq!(meta.session.as_deref(), Some("ada-requester"));
        assert!(meta.owned_by("ada-requester", None));
        assert!(!meta.owned_by("bo-requester", None));
    }

    #[test]
    fn a_meta_written_with_no_session_belongs_to_no_session() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        let path = store.run_dir(id).join(META_FILE);
        let mut value: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        value.as_object_mut().unwrap().remove("session");
        fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        let meta = store.meta(id).unwrap().unwrap();
        assert_eq!(meta.session, None);
        assert!(!meta.owned_by("ada-requester", None));
        assert!(!meta.owned_by("", None));
    }

    #[test]
    fn the_job_mark_is_kept_once_written_and_left_out_of_any_other_record() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        let path = store.run_dir(id).join(META_FILE);
        let written = fs::read_to_string(&path).unwrap();
        let value: serde_json::Value = serde_json::from_str(&written).unwrap();
        assert!(value.get("job").is_none(), "{written}");
        assert!(!store.meta(id).unwrap().unwrap().job);
        let marked = Change {
            job: true,
            ..Change::default()
        };
        store.set_state(id, State::Admitting, marked, T0).unwrap();
        store
            .set_state(id, State::Spawning, Change::default(), T0)
            .unwrap();
        assert!(store.meta(id).unwrap().unwrap().job);
    }

    fn grant(generation: u64) -> GrantRef {
        GrantRef {
            assignment_id: "a-ada".into(),
            assignee: "ada-requester".into(),
            generation,
            job: "check".into(),
            card: "card-ada".into(),
        }
    }

    #[test]
    fn a_run_records_the_grant_it_was_submitted_under_and_matches_only_that_authority() {
        let (_dir, mut store) = fresh();
        let mut granted = spec("ada", "k1", "h1");
        granted.grant = Some(grant(2));
        let Submitted::New(id) = store.submit(&granted, T0).unwrap() else {
            panic!("expected a new run");
        };
        let meta = store.meta(id).unwrap().unwrap();
        assert_eq!(meta.grant, Some(grant(2)));
        assert!(meta.owned_by("ada-requester", Some(&grant(2))));
        assert!(meta.submitted_by("ada-requester"));
        assert!(!meta.owned_by("ada-requester", Some(&grant(3))));
        assert!(!meta.owned_by("ada-requester", None));
        assert!(!meta.owned_by("bo-requester", Some(&grant(2))));
    }

    #[test]
    fn a_meta_with_no_grant_reads_back_with_none_and_is_not_rewritten_on_open() {
        let (dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        finish(&mut store, id, "ada", State::Ok, Some(0), T0 + 1);
        let before = store.meta(id).unwrap().unwrap();
        let path = store.run_dir(id).join(META_FILE);
        let bytes = fs::read(&path).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(value.get("grant").is_none(), "{value}");
        drop(store);

        let (store, _) = reopen(&dir, T0 + 2);
        let after = store.meta(id).unwrap().unwrap();
        assert_eq!(after.grant, None);
        assert_eq!(after, before);
        assert!(after.owned_by("ada-requester", None));
        assert!(!after.owned_by("ada-requester", Some(&grant(1))));
        assert_eq!(fs::read(&path).unwrap(), bytes, "the open rewrote nothing");
    }

    #[test]
    fn the_epoch_stays_while_the_counter_goes_on() {
        let (dir, mut store) = fresh();
        let epoch = store.epoch().to_string();
        assert_eq!(epoch.len(), EPOCH_BYTES * 2);
        assert_eq!(read_epoch(&root(&dir)).unwrap(), epoch);
        new_run(&mut store, "ada", "k1");
        drop(store);
        let (store, _) = reopen(&dir, T0);
        assert_eq!(store.epoch(), epoch);
    }

    #[test]
    fn a_counter_that_starts_over_gets_a_new_epoch() {
        let (dir, mut store) = fresh();
        let first = store.epoch().to_string();
        new_run(&mut store, "ada", "k1");
        drop(store);
        fs::remove_file(root(&dir).join("state").join(NEXT_ID_FILE)).unwrap();
        let (store, _) = reopen(&dir, T0);
        assert_ne!(store.epoch(), first);
        assert_eq!(read_epoch(&root(&dir)).unwrap(), store.epoch());
    }

    #[test]
    fn a_damaged_epoch_is_replaced_and_named_and_the_runs_keep_theirs() {
        let (dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        let first = store.epoch().to_string();
        drop(store);
        fs::write(root(&dir).join("state").join(EPOCH_FILE), b"not-hex\n").unwrap();
        let locked = Store::open(OpenKey::for_tests(), &root(&dir)).unwrap();
        let why = locked.replaced_epoch().unwrap().to_string();
        assert!(why.contains("does not hold a store epoch"), "{why}");
        let (mut store, _) = locked.recover(T0).unwrap();
        assert_ne!(store.epoch(), first);
        assert_eq!(read_epoch(&root(&dir)).unwrap(), store.epoch());
        assert_eq!(
            store.meta(id).unwrap().unwrap().epoch.as_deref(),
            Some(first.as_str())
        );
        let next = new_run(&mut store, "ada", "k2");
        assert_eq!(
            store.meta(next).unwrap().unwrap().epoch.as_deref(),
            Some(store.epoch())
        );
        drop(store);
        let locked = Store::open(OpenKey::for_tests(), &root(&dir)).unwrap();
        assert_eq!(
            locked.replaced_epoch(),
            None,
            "the new epoch file reads back"
        );
    }

    fn service_id_path(dir: &TempDir) -> PathBuf {
        root(dir).join("state").join(SERVICE_ID_FILE)
    }

    #[test]
    fn the_service_id_is_made_once_kept_in_its_file_and_read_back_at_every_open() {
        let (dir, store) = fresh();
        let id = store.service_id();
        assert_eq!(
            store.replaced_service_id(),
            None,
            "a new folder has no file to replace"
        );
        assert_eq!(
            fs::read_to_string(service_id_path(&dir)).unwrap(),
            format!("{id}\n")
        );
        assert_eq!(id.to_string().len(), 8);
        assert_eq!(
            store.mine(),
            Mine {
                service: id,
                issued_below: store.issued_below()
            }
        );
        drop(store);
        let (store, _) = reopen(&dir, T0);
        assert_eq!(store.service_id(), id, "the id is read, not made again");
        assert_eq!(store.replaced_service_id(), None);
    }

    #[test]
    fn a_service_id_temp_file_left_before_its_rename_is_replaced_by_a_written_id() {
        let dir = TempDir::new().unwrap();
        let state = root(&dir).join("state");
        fs::create_dir_all(&state).unwrap();
        let temp = state.join(format!("{SERVICE_ID_FILE}{TEMP_SUFFIX}"));
        fs::write(&temp, b"0a1b2c3d\n").unwrap();
        let (store, _) = reopen(&dir, T0);
        assert_eq!(store.replaced_service_id(), None, "no id file stood");
        assert_eq!(
            fs::read_to_string(service_id_path(&dir)).unwrap(),
            format!("{}\n", store.service_id())
        );
        assert!(!temp.exists(), "the write renamed its temp file into place");
    }

    #[test]
    fn a_damaged_or_unreadable_service_id_file_is_replaced_with_a_new_id_and_named() {
        for (bytes, why) in [
            (&b"not-hex\n"[..], "does not hold a service id"),
            (&b"0A1B2C3D\n"[..], "does not hold a service id"),
            (&b"0a1b2c3\n"[..], "does not hold a service id"),
            (&b"\xff\xfe\n"[..], "cannot read"),
        ] {
            let (dir, store) = fresh();
            drop(store);
            fs::write(service_id_path(&dir), bytes).unwrap();
            let (store, _) = reopen(&dir, T0);
            let replaced = store.replaced_service_id().unwrap().to_string();
            assert!(replaced.contains(why), "{bytes:?}: {replaced}");
            let id = store.service_id();
            assert_eq!(
                fs::read_to_string(service_id_path(&dir)).unwrap(),
                format!("{id}\n")
            );
            drop(store);
            let (store, _) = reopen(&dir, T0);
            assert_eq!(store.service_id(), id, "{bytes:?}: the new id reads back");
            assert_eq!(store.replaced_service_id(), None);
        }
    }

    #[test]
    fn a_counter_set_back_below_the_epochs_mark_gets_a_new_epoch() {
        let (dir, mut store) = fresh();
        new_run(&mut store, "ada", "k1");
        new_run(&mut store, "ada", "k2");
        let first = store.epoch().to_string();
        drop(store);
        // As a counter restored from an older copy, or edited by hand, would be.
        fs::write(root(&dir).join("state").join(NEXT_ID_FILE), b"2\n").unwrap();
        let (store, _) = reopen(&dir, T0);
        assert_ne!(store.epoch(), first);
        drop(store);
        let (store, _) = reopen(&dir, T0);
        assert_eq!(
            read_epoch(&root(&dir)).unwrap(),
            store.epoch(),
            "the new epoch stays"
        );
    }

    #[test]
    fn a_counter_and_epoch_set_back_together_below_a_notices_file_get_a_new_epoch() {
        let (dir, mut store) = fresh();
        let first = new_run(&mut store, "ada", "k1");
        let second = new_run(&mut store, "ada", "k2");
        let epoch = store.epoch().to_string();
        drop(store);
        // The runs were swept, but the second run's notices are still on disk.
        let notices = root(&dir).join(NOTICES_DIR);
        fs::create_dir_all(&notices).unwrap();
        fs::write(notices.join(format!("{epoch}-{second}.json")), b"{}").unwrap();
        for id in [first, second] {
            fs::remove_dir_all(root(&dir).join("runs").join(id.to_string())).unwrap();
        }
        let state = root(&dir).join("state");
        fs::write(state.join(NEXT_ID_FILE), b"1\n").unwrap();
        fs::write(state.join(EPOCH_FILE), format!("{epoch} 1\n")).unwrap();

        let (store, _) = reopen(&dir, T0);
        assert_ne!(
            store.epoch(),
            epoch,
            "run numbers given out under it would come back"
        );

        // A notices file of another epoch below the counter names a number the counter covers.
        let kept = store.epoch().to_string();
        let counter = store.issued_below();
        drop(store);
        fs::write(notices.join(format!("{epoch}-r1.json")), b"{}").unwrap();
        let (store, _) = reopen(&dir, T0);
        assert_eq!(store.epoch(), kept);
        assert_eq!(store.issued_below(), counter);

        // One at or above the counter names a number given out under that epoch, so the counter
        // goes past it.
        drop(store);
        fs::write(notices.join(format!("{epoch}-r9.json")), b"{}").unwrap();
        let (store, _) = reopen(&dir, T0);
        assert_ne!(store.epoch(), kept);
        assert!(store.issued_below() > 9, "{}", store.issued_below());
    }

    #[test]
    fn an_acts_file_alone_keeps_its_run_number_from_coming_back() {
        let (dir, mut store) = fresh();
        let ids: Vec<RunId> = (1..=5)
            .map(|k| new_run(&mut store, "ada", &format!("k{k}")))
            .collect();
        let last = ids[4];
        assert_eq!(last, RunId(5));
        let epoch = store.epoch().to_string();
        drop(store);
        // Counter, epoch file and every run folder are lost; one operator's acts on r5 stay.
        let notices = root(&dir).join(NOTICES_DIR);
        fs::create_dir_all(&notices).unwrap();
        fs::write(
            notices.join(format!("{epoch}-{last}-acts-orch-0a1b.json")),
            b"{}",
        )
        .unwrap();
        // Names that carry no run number are not read as one.
        for name in [
            "x-rabc.json",
            "x-r50x.json",
            "x-r60x-acts-orch-0a1b.json",
            "r70.json",
        ] {
            fs::write(notices.join(name), b"{}").unwrap();
        }
        for id in ids {
            fs::remove_dir_all(root(&dir).join("runs").join(id.to_string())).unwrap();
        }
        let state = root(&dir).join("state");
        fs::remove_file(state.join(NEXT_ID_FILE)).unwrap();
        fs::remove_file(state.join(EPOCH_FILE)).unwrap();

        let (store, _) = reopen(&dir, T0);
        assert!(store.issued_below() > 5, "{}", store.issued_below());
        assert!(store.issued_below() <= 6, "{}", store.issued_below());
    }

    #[test]
    fn a_new_run_records_the_epoch_it_was_submitted_under() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        let meta = store.meta(id).unwrap().unwrap();
        assert_eq!(meta.epoch.as_deref(), Some(store.epoch()));
    }

    #[test]
    fn a_state_change_or_release_of_an_unknown_run_fails() {
        let (_dir, mut store) = fresh();
        let err = store
            .set_state(RunId(9), State::Admitting, Change::default(), T0)
            .unwrap_err();
        assert!(err.to_string().contains("r9 has no meta"), "{err}");
        let err = store.mark_released(RunId(9), T0).unwrap_err();
        assert!(err.to_string().contains("r9 has no meta"), "{err}");
    }
    #[test]
    fn a_chosen_write_fails_once_and_the_other_write_of_that_change_is_not_made() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        store
            .set_state(id, State::Admitting, Change::default(), T0)
            .unwrap();
        let with_line = || Change {
            slot: Some("/locks/fable-heavy-1.lock".into()),
            lock_line: Some(lock_line(id, "ada")),
            ..Change::default()
        };

        store.fail_next_write(FailWrite {
            into: State::Admitting,
            lock_line: true,
            step: WriteStep::Meta,
        });
        let err = store
            .set_state(id, State::Admitting, with_line(), T0)
            .unwrap_err();
        assert!(err.to_string().contains("test write failure"), "{err}");
        assert_eq!(store.meta(id).unwrap().unwrap().lock_line, None);
        store
            .set_state(id, State::Admitting, with_line(), T0)
            .unwrap();

        store.fail_next_write(FailWrite {
            into: State::Spawning,
            lock_line: false,
            step: WriteStep::KeyRecord,
        });
        store
            .set_state(id, State::Spawning, Change::default(), T0)
            .unwrap_err();
        assert_eq!(store.meta(id).unwrap().unwrap().state, State::Spawning);
        let record = store.key_record("ada", "k1").unwrap().unwrap();
        assert_eq!(
            record.state,
            State::Admitting,
            "the key record was not written"
        );
        // Fired once: the next write of the same change goes through.
        store
            .set_state(id, State::Running, Change::default(), T0)
            .unwrap();
        assert_eq!(
            store.key_record("ada", "k1").unwrap().unwrap().state,
            State::Running
        );
    }

    #[test]
    fn an_admission_ended_with_its_lock_held_stays_a_leftover_until_released() {
        let (dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        drive(&mut store, id, "ada", State::Admitting, T0);
        let refused = store.set_state(
            id,
            State::Cancelled,
            Change {
                reason: Some("admission failed".into()),
                ..Change::default()
            },
            T0,
        );
        assert!(refused.is_err(), "an open lock needs a held reason");
        let meta = store
            .set_state(
                id,
                State::Cancelled,
                Change {
                    reason: Some("admission failed".into()),
                    held: Some("nothing affirmed the slot is unused".into()),
                    ..Change::default()
                },
                T0,
            )
            .unwrap();
        assert!(meta.lock_open());
        assert_eq!(store.active_run("ada", |_| false).unwrap(), None);
        drop(store);

        let (mut store, leftovers) = reopen(&dir, T0 + 100 * HOUR);
        assert_eq!(leftovers.iter().map(|l| l.id).collect::<Vec<_>>(), vec![id]);
        let swept = store.sweep(T0 + 100 * HOUR, &Limits::default()).unwrap();
        assert!(!swept.runs.contains(&id), "a held run's record stays");
        store.mark_released(id, T0 + 100 * HOUR).unwrap();
        drop(store);
        let (_store, leftovers) = reopen(&dir, T0 + 100 * HOUR);
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn a_finished_runs_lock_is_held_with_a_reason_until_it_is_released() {
        let (_dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        drive(&mut store, id, "ada", State::Running, T0);
        store
            .set_state(
                id,
                State::Ok,
                Change {
                    code: Some(0),
                    ..Change::default()
                },
                T0,
            )
            .unwrap();
        let meta = store.hold_lock(id, "the release failed".into()).unwrap();
        assert_eq!(meta.held.as_deref(), Some("the release failed"));
        assert!(meta.lock_open());
        store.mark_released(id, T0).unwrap();
        assert!(!store.meta(id).unwrap().unwrap().lock_open());
    }

    #[test]
    fn each_evidence_kind_parses_by_its_own_tag_and_an_older_record_still_parses() {
        let older = concat!(
            r#"{"kind":"runner-not-invoked","#,
            r#""lock_line":"ada run=r1 pid=1","at":5,"why":"w"}"#
        );
        assert_eq!(
            serde_json::from_str::<SlotEvidence>(older).unwrap(),
            SlotEvidence::RunnerNotInvoked {
                lock_line: "ada run=r1 pid=1".into(),
                at: 5,
                why: "w".into(),
            }
        );
        let spawn = SlotEvidence::SpawnNotAttempted {
            lock_line: "ada run=r2 pid=1".into(),
            at: 6,
            why: "dispatch check".into(),
        };
        let text = serde_json::to_string(&spawn).unwrap();
        assert!(text.contains(r#""kind":"spawn-not-attempted""#), "{text}");
        assert_eq!(serde_json::from_str::<SlotEvidence>(&text).unwrap(), spawn);
        assert!(spawn.describe().contains("spawn not attempted"));
    }

    /// Writes `bytes` over run `id`'s record, as a crash mid-write or another binary would.
    fn spoil_meta(store: &Store, id: RunId, bytes: &[u8]) {
        fs::write(store.meta_path(id), bytes).unwrap();
    }

    #[test]
    fn a_record_that_does_not_parse_is_set_aside_and_the_other_runs_recover_as_before() {
        let (dir, mut store) = fresh();
        let live = new_run(&mut store, "ada", "k1");
        drive(&mut store, live, "ada", State::Running, T0);
        let done = new_run(&mut store, "bo", "k1");
        finish(&mut store, done, "bo", State::Ok, Some(0), T0);
        // Finished, so only its being set aside keeps its key record at the late sweep below.
        let bad = new_run(&mut store, "cy", "k1");
        finish(&mut store, bad, "cy", State::Ok, Some(0), T0);
        spoil_meta(&store, bad, b"{ \"id\": cut off");
        drop(store);

        let (mut store, leftovers) = reopen(&dir, T0 + 1);
        assert_eq!(
            leftovers.iter().map(|l| l.id).collect::<Vec<_>>(),
            vec![live]
        );
        assert_eq!(store.meta(live).unwrap().unwrap().state, State::Lost);
        assert_eq!(store.meta(done).unwrap().unwrap().state, State::Ok);
        assert_eq!(store.read_runs().unwrap().unreadable[0].owner, None);
        let runs = store.read_runs_owned().unwrap();
        assert_eq!(
            runs.metas.iter().map(|m| m.id).collect::<Vec<_>>(),
            vec![live, done]
        );
        assert_eq!(runs.unreadable.len(), 1, "{:?}", runs.unreadable);
        let set_aside = &runs.unreadable[0];
        assert_eq!(set_aside.id, bad);
        assert_eq!(set_aside.path, store.run_dir(bad).join(META_FILE));
        assert!(
            set_aside.error.contains("is not valid"),
            "{}",
            set_aside.error
        );
        assert_eq!(set_aside.owner, Some(("cy".to_string(), "k1".to_string())));
        assert_eq!(runs.ids().collect::<Vec<_>>(), vec![live, done, bad]);
        let err = store.runs().unwrap_err();
        assert!(err.to_string().contains("is not valid"), "{err}");

        // Its state is unknown, so it counts as its own holder's run and no one else's.
        assert_eq!(store.active_run("cy", |_| false).unwrap(), Some(bad));
        assert_eq!(store.active_run("cy", |id| id == bad).unwrap(), None);
        assert_eq!(store.active_run("ada", |_| false).unwrap(), None);

        // The counter gives a new run a number above it.
        let next = new_run(&mut store, "ada", "k2");
        assert!(next > bad, "{next} after {bad}");

        // Never deleted: a sweep long after keeps its folder, its record's bytes and its key.
        let bytes = fs::read(store.meta_path(bad)).unwrap();
        let swept = store.sweep(T0 + 1000 * HOUR, &Limits::default()).unwrap();
        assert!(
            !swept.runs.contains(&bad) && !swept.orphans.contains(&bad),
            "{swept:?}"
        );
        assert!(
            !swept.keys.contains(&("cy".to_string(), "k1".to_string())),
            "{swept:?}"
        );
        assert_eq!(fs::read(store.meta_path(bad)).unwrap(), bytes);
        assert_eq!(store.key_record("cy", "k1").unwrap().unwrap().id, bad);
    }

    #[test]
    fn each_set_aside_record_is_reported_once_while_it_stays_set_aside() {
        let (_dir, mut store) = fresh();
        let a = new_run(&mut store, "ada", "k1");
        let b = new_run(&mut store, "bo", "k1");
        new_run(&mut store, "cy", "k1");
        let a_bytes = fs::read(store.meta_path(a)).unwrap();
        spoil_meta(&store, a, b"{ \"id\": cut off");
        let reported = |store: &mut Store| -> Vec<(RunId, Option<(String, String)>)> {
            let runs = store.read_runs().unwrap();
            let new = store.newly_set_aside(&runs);
            new.into_iter().map(|bad| (bad.id, bad.owner)).collect()
        };
        let owner = |holder: &str| Some((holder.to_string(), "k1".to_string()));

        // The first read reports it with its owner; the next reads do not.
        assert_eq!(reported(&mut store), vec![(a, owner("ada"))]);
        assert_eq!(reported(&mut store), vec![]);

        // A second record that stops parsing is reported alone.
        spoil_meta(&store, b, b"not json");
        assert_eq!(reported(&mut store), vec![(b, owner("bo"))]);
        assert_eq!(reported(&mut store), vec![]);

        // Repaired, it leaves the set; spoiled again, it is reported again.
        fs::write(store.meta_path(a), a_bytes).unwrap();
        assert_eq!(reported(&mut store), vec![]);
        assert_eq!(store.read_runs().unwrap().metas.len(), 2);
        spoil_meta(&store, a, b"{");
        assert_eq!(reported(&mut store), vec![(a, owner("ada"))]);
    }

    #[test]
    fn a_set_aside_record_no_key_record_names_blocks_no_holder() {
        let (dir, mut store) = fresh();
        let bad = new_run(&mut store, "cy", "k1");
        fs::remove_file(store.key_path("cy", "k1")).unwrap();
        spoil_meta(&store, bad, b"not json");
        drop(store);

        let (store, leftovers) = reopen(&dir, T0 + 1);
        assert!(leftovers.is_empty(), "{leftovers:?}");
        let runs = store.read_runs_owned().unwrap();
        assert_eq!(runs.unreadable.len(), 1);
        assert_eq!(runs.unreadable[0].owner, None);
        assert_eq!(store.active_run("cy", |_| false).unwrap(), None);
    }

    /// Gives a run folder its mode back on drop, so the test's folder can be removed even if the
    /// test panics.
    struct ModeBack(PathBuf);

    impl Drop for ModeBack {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
        }
    }

    #[test]
    fn a_run_folder_that_cannot_be_listed_is_set_aside_and_the_start_and_sweep_go_on() {
        let (dir, mut store) = fresh();
        let id = new_run(&mut store, "cy", "k1");
        let ok = new_run(&mut store, "ada", "k1");
        let locked = ModeBack(store.run_dir(id));
        fs::set_permissions(&locked.0, fs::Permissions::from_mode(0o000)).unwrap();
        drop(store);

        let (mut store, leftovers) = reopen(&dir, T0 + 1);
        assert!(leftovers.is_empty(), "{leftovers:?}");
        let swept = store.sweep(T0 + 1, &Limits::default()).unwrap();
        let kept = !swept.runs.contains(&id) && !swept.orphans.contains(&id);
        assert!(kept, "{swept:?}");
        let runs = store.read_runs().unwrap();
        assert_eq!(runs.unreadable.len(), 1, "{:?}", runs.unreadable);
        assert_eq!(runs.unreadable[0].id, id);
        let good: Vec<RunId> = runs.metas.iter().map(|m| m.id).collect();
        assert_eq!(good, vec![ok]);
        drop(locked);
    }

    #[test]
    fn a_record_in_the_old_killed_at_stop_state_is_set_aside_like_any_other() {
        let (dir, mut store) = fresh();
        let id = new_run(&mut store, "ada", "k1");
        let mut value = serde_json::to_value(store.meta(id).unwrap().unwrap()).unwrap();
        value["state"] = serde_json::Value::from("killed-at-stop");
        value["ended_at"] = serde_json::Value::from(T0);
        spoil_meta(&store, id, &serde_json::to_vec_pretty(&value).unwrap());
        drop(store);

        let (store, leftovers) = reopen(&dir, T0 + 1);
        assert!(leftovers.is_empty(), "{leftovers:?}");
        let runs = store.read_runs().unwrap();
        assert!(runs.metas.is_empty(), "{:?}", runs.metas);
        assert_eq!(runs.unreadable.len(), 1);
        assert_eq!(runs.unreadable[0].id, id);
        assert!(
            runs.unreadable[0].error.contains("is not valid"),
            "{}",
            runs.unreadable[0].error
        );
    }
}
