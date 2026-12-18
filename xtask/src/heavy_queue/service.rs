//! The heavy queue service: a Unix socket in the config's `state_dir`, one thread per
//! connection, one FIFO per holder and a scheduler that hands each admitted run to a [`Runner`] once a
//! slot is free.
//!
//! [`start_private`] makes the same service with no socket and no listener: its owner hands it
//! one end of a socket pair per connection ([`PrivateService::serve_stream`]) and keeps the other,
//! so only that process reaches it. `heavy serve-fixture` runs one this way.
//!
//! The service opens the run store first, which takes `serve.lock`, so only one service binds the
//! socket and a socket file left behind is stale. Only a peer of the service's own uid is served.
//! Neither the peer's uid nor a name a client sends proves who asks. A lane names its own checkout,
//! and the facts reader proves it is a worktree git lists for this repository; that folder's name
//! is the lane's holder and session, with no grant ([`request::lane_of`]). An operator presents a
//! credential, the trusted [`Issuer`] names the session and holder it was issued to, and the holder
//! an operator op names must be that holder. A wait asks the issuer again before each line it
//! sends, so a credential revoked mid-wait gets no more of the run. A submit proves its lane first,
//! then is looked up by holder and key, then checked, stored with the submitting session and its
//! grant, its submitted notice recorded, and queued. Only that session, presenting a grant of the
//! same authority ([`grants_match`]), may wait on the run, cancel it while it is still queued, read
//! its result, see it in a list, or look at, claim or settle its notices; a list counts other runs
//! and names none of them. Another session's run, and a run submitted under another grant, get the
//! same denial as a run that does not exist. Only an operator's act (below) reaches another
//! session's run. A submit whose key names its own session's run under a retired grant is denied
//! with a fixed text and starts nothing; the run itself goes on. A submit the run counter cannot
//! number safely is denied. A counter restored at or past every number already given out resumes
//! numbering safely, and a restart renews the store epoch. A client in a wait blocks on a condition
//! variable the run's end signals, so it is woken without polling. The service makes no board call:
//! the submitting session's client claims its notices and reports what became of each; a claim
//! whose reply the service could not send becomes uncertain. Every event goes to `audit.jsonl` with
//! env key names only, never their values, and never a credential.
//!
//! The scheduler calls the slots' checks under a panic guard. A panic there, or any exit of its
//! thread while the service runs, marks the scheduler stopped with one audit line: every submit is
//! then denied and every list shows why, so a dead scheduler never accepts a run it will not start.
//!
//! The scheduler's start decision is taken under the service's one lock: the admission checks the
//! stop flag and marks the run it will hand to the runner in flight as one step, before its take.
//! A stop sets that flag no later than it takes the lock, so once a stop has begun no new start
//! begins, and a start decided before it is in flight, named by the stop. A private service's
//! stop that times out with a start in flight says so and names the run, since its child and its
//! reap are not yet accounted for; nothing may then claim a completed stop. Its stop takes the lock
//! within its bound too: a lock not taken in time leaves the stop unresolved in the same way.
//!
//! A runner's start that fails is uncertain unless the runner affirms that it attempted no spawn
//! ([`StartError::SpawnNotAttempted`]), as when its dispatch check fails. An uncertain start, a
//! runner that panics and an ambiguous spawn error all end the run failed with its slot held. A
//! start whose spawn was not attempted, with no spawn called and its completion let go of, ends the
//! run failed with that outcome recorded as proof ([`SlotEvidence::SpawnNotAttempted`]) against the
//! run's exact lock line, before its slot is released once by that line; the next run is then
//! admitted. That proof is distinct from a runner never invoked (a failed admission) and from an
//! uncertain spawn. An outcome that cannot be recorded, or a release that fails, keeps the claim.
//!
//! An operator frees a held slot through the service's own console
//! ([`Service::until_stopped_on_stdin`]), or as a holder the config's `[operators]` names, over
//! the socket (`operator_act`): the console's commands, through the same functions and checks,
//! with a required reason in place of typing the run id again, plus the cancel of any holder's
//! queued run and the runner's cancel of a running one. Every act is audited and noticed to that
//! operator. No other requester can free, cancel or stop another's work. The scheduler frees a
//! leftover claim on its own, on each tick, only on the console's plain proof that the run's child
//! is gone or that it started nothing (`leftovers`); every other held claim waits for the console
//! or an operator's act. The tick also reads the output size of each run no owner reads; once it
//! passes the bound, that run's holder is refused at submit and at the queue's head until the run's
//! claim is freed. Nothing is signalled, so the file can still grow until an operator ends what
//! writes it. When claims only an operator's act frees hold every slot, every submit and every
//! queued head is refused with one fixed text until one is freed (`lost_slots`), so no run waits
//! without end; claims the tick frees by itself make runs queue, with the wait in the hold.
//!
//! A requester hears its run's number, holder, key, state, exit code and a fixed reason
//! ([`RunRow`]), and [`protocol::CAPACITY_HELD`] while the run's slot is kept. The slot, its lock
//! line, why it is kept and every error a fixed reason stands for stay with the console and the
//! audit log. Each error, built reason, kept-slot text, lock line and run-home path the service
//! writes there is cut to [`AUDIT_DETAIL_MAX`]. Its other fields are fixed texts, numbers and ids;
//! slot and notice-file paths the service builds from its config; stored proof, whose lock line
//! the service built and whose reason was cut when stored; and a request's own fields (holder,
//! key, checkout, argv and env key names, notice id), logged as the request sent them, inside the
//! protocol's line bound. A denial quotes a requester's value cut to [`request::ECHO_MAX`] (its
//! checkout to [`request::ECHO_PATH_MAX`]), and a submit's denial is itself cut to
//! [`AUDIT_DETAIL_MAX`], so its reply stays inside that bound too. What it hears of a stored
//! reason or notice body is decided when it asks, from the record's structured fields and the
//! service's fixed texts, so a record an older service wrote with paths or argv in its texts shows
//! none.
//!
//! Facts can change while a run waits (a jobs cap raised, a build folder gone, the gate's mark
//! made), so just before the queue's head takes a slot the service reads its facts again and runs
//! the submit check on them. A run that now fails the check, or whose start or jobs cap differ from
//! what its submit admitted, ends cancelled with the reason before any write of its admission and
//! before any slot is taken, and the runs behind it go on. That read runs with the service's lock
//! let go, so a slow checkout stalls no other session's calls; a read the queue changed under while
//! it ran starts nothing, and the head as it is then is read again. One scheduler thread makes the
//! read, so a read stuck in the kernel (a stalled mount) still stops all admission and the
//! scheduler's join at shutdown.
//!
//! A grant can be withdrawn while a run waits too (its session reassigned), so after the facts
//! read, still with the lock let go, the scheduler asks the [`GrantCheck`] whether the submitting
//! principal's grant still holds. A refusal ends the run as a failed recheck does, with a fixed
//! reason; only the audit keeps the check's own. A withdrawal after that answer, during the store
//! writes, the take or the spawn, is not seen: nothing orders a grant change against admission.
//! A principal with no grant is not asked about.
//!
//! Each admitted run gets its own folders under `state_dir` ([`RunHome`]): its `CARGO_HOME`, its
//! `HOME` and its `TMPDIR`, named in the run's environment by the submit check. They are made
//! fresh once the run's slot claim is recorded, so they live with that claim: they go when the
//! claim is recorded free, and stay with a claim an uncertain end keeps. Making them is part of
//! the admission, so a failure there ends the admission with the claim kept, as any other failure
//! after the take. Only folders whose owner file names the run are removed, so a leftover a make
//! refused is never deleted; at start the service also removes each run's folders whose claim is
//! no longer open, since a crash between the release and the removal leaves them behind.
//!
//! A runner that starts the request's own program starts it only through
//! [`Admitted::command`], with the checked environment and working directory. The fixture runner
//! starts no request's program: it runs its own reviewed job in its own owned folders with its own
//! cleared environment, so the admitted environment and folders do not reach that job.
//!
//! An operator job ([`super::operator_job`]) is no queued run: the service starts it itself on a
//! thread of its own, with no slot, no runner and no submit check, through the same store, outbox
//! and audit as a run. A strict job starts once no ordinary run is live, and while it waits to
//! start, runs, or its marker still stands, every session's admission is held with one fixed
//! reason. A beside job starts with ordinary runs live, and holds their admission, with another
//! fixed reason, only while its marker stands. While a beside job is live, at most the config's
//! `max_runs_beside_job` runs are admitted beside it, counted as the slots count `max_runs`, with
//! a third fixed reason; runs already live go on. While the gate's job waits, runs or keeps its hold,
//! a run on a Tauri crate at the queue's head is held with one more fixed reason, since its test
//! apps would share ids with the gate's, and the first queued run behind it that is no Tauri run
//! goes ahead of it. A second job is refused, never queued.
//!
//! Slots, the facts a submit check reads, the runner and the process table the console reads are
//! traits, so tests drive the whole service with stand-ins and no real job starts.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::{self, BufReader, ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::command_runner::{Boundary, Settling};
use super::config::Config;
use super::durable;
use super::identity::{Credential, GrantCheck, Issuer, Principal, grants_match};
use super::lock_slots::{self, GatePastLimit};
use super::operator_job::{Active, JobControl};
use super::outbox::{
    ClientReport, Delivery, EventId, EventKind, NO_OWNER, Outbox, REPLY_UNSENT, Record,
    ReportRefused,
};
use super::owned::{self, Owned};
use super::protocol::{
    self, Hello, ListView, Op, OtherRuns, Reply, Requester, RunRow, capacity_held,
};
use super::request::{
    self, Admitted, Denied, Facts, Request, RunHome, cut_to, echo, valid_holder, valid_key,
};
use super::run_home;
use super::store::{
    Change, Limits, Meta, RunId, RunSpec, Runs, SlotEvidence, State, Store, SubmitError, Submitted,
    Unreadable,
};
use super::weight;

mod console;
pub(crate) use console::ATTESTED_STOP_LIMIT;
pub use console::input_is_terminal;
mod leftovers;
mod lost_slots;
mod operator;
mod operator_act;
mod overdue;
mod quit;
use quit::{QUIT_DRAINING, QUIT_FORCED, Quit};
mod requester_text;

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
/// A live run does not take one of its holder's waiting places.
pub(super) const MAX_WAITING: usize = 3;

/// The end of a queued run whose admitted request the service no longer has.
const LOST_START: &str = "the service lost what the run starts";
/// The one denial for a run that is missing or another session's, so it tells nothing of either.
/// It names the sweep's limit ([`super::store::RUN_KEEP_HOURS`]), since an ended run's folder is gone once
/// that passes.
const NO_SUCH_RUN: &str =
    "no such run for this session; an ended run is removed 48 hours after its end";
/// The start of the end reason of a run whose dispatch recheck failed.
pub const DISPATCH_REFUSED: &str = "refused at dispatch";
/// The end reason of a run whose runner accepted a cancel.
const CANCELLED: &str = "cancelled";
/// The end reason of a queued run its own session cancelled before it started.
const CANCELLED_QUEUED: &str = "cancelled by its submitter while queued; it never started";
/// The end reason of a queued run an operator's `cancel-run` act ended.
const CANCELLED_BY_OPERATOR: &str = "cancelled by an operator while queued; it never started";
/// The end reason of a run whose admission failed; the `admission-failed` audit line keeps why.
const ADMISSION_FAILED: &str = "admission failed: the operator's audit log has the detail";
/// What a run's end reason adds when the store could not record that end; the `end-unrecorded`
/// audit line keeps why.
const END_UNRECORDED: &str = "the service could not record this end, so its capacity may stay \
     held until an operator check; the operator's audit log has the detail";
/// The message of an error reply; the `service-error` audit line keeps the error itself, since
/// a store error names the service's own paths.
const SERVICE_ERROR: &str = "the service failed to answer; the operator's audit log has the detail";
/// The end reason of a run whose start failed; the `start-failed` or
/// `start-spawn-not-attempted` audit line keeps the runner's reason, which may name the runner's
/// own paths.
const START_FAILED: &str = "start failed: the operator's audit log has the detail";
/// The end reason, and the recorded proof's why, of a run whose runner affirmed it attempted no
/// spawn; the `start-spawn-not-attempted` audit line keeps the runner's reason.
const SPAWN_NOT_ATTEMPTED: &str = "spawn not attempted: the operator's audit log has the detail";
/// Why a run keeps its slot when releasing it failed; the `release-failed` audit line keeps the
/// error, which names the slot and the line found in its lock.
const RELEASE_FAILED: &str = "releasing the slot failed; the operator's audit log has the detail";
/// The hold of a queued head whose slot take failed for a cause outside the run and left no lock;
/// the `take-failed` audit line keeps the cause, which may name the lock root.
const TAKE_FAILED: &str =
    "taking a slot failed and left no lock; the operator's audit log has the detail";
/// The denial when the store cannot give out a run number; the `denied` audit line keeps why,
/// which names the store's own files.
const NUMBERING_DENIED: &str =
    "the store cannot give out a run number now; the operator's audit log has the detail";
/// The denial of a credential the issuer refused; the `identity-refused` audit line keeps the
/// issuer's reason.
const CREDENTIAL_REFUSED: &str = "credential refused";
/// What follows [`DISPATCH_REFUSED`] in the end reason of a queued run whose grant the grant check
/// refused; the `dispatch-refused` audit line keeps the check's reason.
const GRANT_NOT_HELD: &str = "the session's grant for this run no longer holds";
/// The denial of a submit whose key names a run its own session submitted under another grant;
/// the `denied` audit line keeps both grants.
const RETIRED_GRANT: &str = "this key names a run submitted under a retired grant; use another key";
/// The denial of a submit, and the end reason of a queued run that reaches the head, whose holder
/// has a run no owner reads with output past the bound; the `output-bound-unowned` audit line names
/// that run. The refusal lifts when that run's slot is freed, by the tick or by a reconcile.
const OVER_BOUND: &str = "an earlier run of this holder has output past the bound and still holds \
     its slot; this holder's runs are refused until that slot is freed";
/// The denial of a submit, and the end reason of a queued run that reaches the head, while every
/// slot is held by a lost claim: one the tick does not free by itself, or one that waited past
/// the config's `waiting_limit_secs`. The `all-slots-lost` audit line names those runs and which
/// kind each is. It lifts the moment one of them is freed, by an operator act or by the tick once
/// a run's processes end. The plain reconcile frees such a claim on its proof; the attested one
/// frees, on the operator's word, one whose proof never was recorded.
const ALL_SLOTS_LOST: &str = "every slot is held by a run whose end was not proven within the \
     service's limits; orch frees them with an operator act (`heavy operator reconcile \
     <id> --holder <operator> --reason <text>`, or `reconcile-attest` in its place). Until one \
     is freed, the old locks (`cargo xtask heavy-run`) are the route";
/// The most bytes of operator detail one audit field keeps, so one long error cannot swell the
/// log.
const AUDIT_DETAIL_MAX: usize = 4096;
/// Once the scheduler has stopped: every submit's denial, every list's and the console's
/// scheduler note, and the start of the end reason of each queued run the stop cancels.
const SCHEDULER_DOWN: &str = "the scheduler is not running";

/// The hold while the live runs' weight and the head's own would pass `max_weight`.
pub const WEIGHT_FULL: &str = "the live runs' weight leaves no room for this run";

/// The hold while the live runs cannot be counted for the weight cap.
pub const WEIGHT_UNCOUNTED: &str =
    "the live runs' weight cannot be counted, so nothing is admitted";

/// What a submit's denial says, after the key, when its key record names a set-aside run: one
/// whose record cannot be read or does not parse. The `denied` audit line keeps the read's error.
const SET_ASIDE_KEY: &str = "names a run whose record does not parse, so its state is unknown; \
     this key is refused until an operator repairs or removes that record";
/// The most bytes of a set-aside record's error its start line keeps; the audit keeps more.
const SET_ASIDE_LINE_MAX: usize = 300;

/// An admitted run, as the service hands it to a [`Runner`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartRun {
    pub id: RunId,
    pub holder: String,
    pub admitted: Admitted,
    /// Where the run's merged output goes.
    pub output: PathBuf,
    pub slot: PathBuf,
    /// The evidence the run's slot is freed on, from the program word its request named first
    /// ([`Boundary::of_argv`]), as the console and the tick read it from the record.
    pub boundary: Boundary,
}

/// Why a runner's start failed, as the runner affirms it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartError {
    /// The runner was invoked but affirms it attempted no spawn for the run, such as when its
    /// dispatch check failed: no process, no file outside its own scratch, nothing to clean, and
    /// it lets go of the run's [`Completion`] before `start` returns. The service records that as
    /// proof and frees the run's slot. A start that called [`Completion::spawned`], or kept its
    /// completion, never stands as this: the service treats it as uncertain.
    SpawnNotAttempted(String),
    /// The runner may have done something before it failed, so the run's slot stays held.
    Uncertain(String),
}

/// A plain error says nothing about what the runner did, so it is uncertain.
impl From<String> for StartError {
    fn from(reason: String) -> Self {
        StartError::Uncertain(reason)
    }
}

/// Starts admitted runs. `start` returns once the run is under way, and the run reports its end
/// through `done`, from any thread. An uncertain error, like a panic, ends the run for its client,
/// but its slot stays held: the service cannot tell what the runner did before it failed. A
/// spawn-not-attempted error frees the slot, since the runner affirms no spawn was attempted. A
/// runner that spawns a process records it through [`Completion::spawned`] before `start`
/// returns.
pub trait Runner: Send + Sync {
    fn start(&self, run: StartRun, done: Completion) -> std::result::Result<(), StartError>;

    /// Asks the runner to cancel run `id`. It only posts a message to whatever owns the run, and
    /// never signals from the calling thread; the run still reports its own end. A runner with
    /// no way to cancel refuses. An error that starts with
    /// [`CANCEL_UNWOKEN`](super::command_runner::CANCEL_UNWOKEN)
    /// ([`is_unwoken_cancel`](super::command_runner::is_unwoken_cancel)) is a cancel the runner
    /// accepted whose wake of the run's owner failed: the cancel stands. Any other error is a
    /// refusal.
    fn cancel(&self, id: RunId) -> std::result::Result<(), String> {
        Err(format!("this runner cannot cancel run {id}"))
    }

    /// Asks the runner to send `pid`, a process of run `id` that the token alone found and that
    /// a view showed with start `start_us`, one SIGTERM once the run's owner has read it again
    /// ([`super::command_runner::CommandRunner`]). It only hands the ask over and never signals
    /// from the calling thread. A runner that keeps no whole run refuses.
    fn stop_pid(&self, id: RunId, _pid: i32, _start_us: u64) -> std::result::Result<(), String> {
        Err(format!("this runner keeps no whole run of run {id}"))
    }

    /// Asks the runner to stop what live run `id` left running after its main program ended,
    /// at `leftover_stop_secs`: each tracked process gets one SIGTERM, then one SIGKILL after
    /// the grace, and the run keeps its program's own exit, with a reason that names this stop
    /// ([`super::command_runner::CommandRunner`]). It only hands the ask over and never signals
    /// from the calling thread. A runner that keeps no whole run refuses.
    fn stop_leftovers(&self, id: RunId) -> std::result::Result<(), String> {
        Err(format!("this runner keeps no whole run of run {id}"))
    }
}

/// Why a slot take failed, split by whether a lock of the run's may stand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TakeError {
    /// The run itself cannot take a slot (its holder text cannot name a lock), so nothing was
    /// made: the run holds no claim and ends. The text says why; it is that run's own end reason.
    Refused(String),
    /// The take failed for a cause outside the run, such as a lock root that refuses a folder or a
    /// holder file that could not be written, and made nothing or removed what it made: the run
    /// holds no claim and stays queued, held with a fixed reason. Only the operator's audit log
    /// keeps this text.
    Failed(String),
    /// A lock the take made may still stand, at `slot` when the take knows which, so the run's
    /// claim is kept and never freed without proof.
    Uncertain { slot: Option<PathBuf>, why: String },
}

/// Why no run may be admitted now: what every session sees, and what only the operator's audit
/// keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hold {
    /// Every session's list and wait lines show this fixed text, so it names no holder, run, lock
    /// line, path, measured value or system error.
    pub reason: String,
    /// What only the `held` audit line keeps: a measured value or a system error.
    pub detail: Option<String>,
}

impl Hold {
    /// A hold whose reason is all there is to say.
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            detail: None,
        }
    }

    /// A hold whose `detail` only the operator reads.
    pub fn with_detail(reason: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            detail: Some(detail.into()),
        }
    }
}

/// What one read of a standing lock folder's holder file found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HolderRead {
    /// The holder file's whole text.
    Line(String),
    /// The folder stands with no holder file, as a take cut off before its rename leaves it.
    NoHolder,
    /// The holder file stands but could not be read; the text says why.
    Unreadable(String),
}

/// What heavy-run's own rule (`heavy_run::judge`) says of the holder of one of its own lock
/// folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OldRouteVerdict {
    /// Its wrapper, or a member of its program's group, still runs.
    Live,
    /// Its work is proven ended, so heavy-run frees it at its next try.
    Ended,
    /// Neither is proven; the text says why.
    Unproven(String),
}

/// One lock folder that stands among the names the slots count as busy, as one read found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
    /// The lock folder.
    pub slot: PathBuf,
    /// What its holder file holds.
    pub holder: HolderRead,
    /// The holder file's modified time in unix seconds, when it could be read.
    pub modified: Option<u64>,
    /// For one of heavy-run's own lock folders (`heavy_run::LOCK_DIRS`), what its rule says of the
    /// holder; `None` for a slot name of the run service.
    pub old_route: Option<OldRouteVerdict>,
}

impl Standing {
    /// The exact line its holder file holds, when it was read.
    pub fn line(&self) -> Option<&str> {
        match &self.holder {
            HolderRead::Line(line) => Some(line.as_str()),
            HolderRead::NoHolder | HolderRead::Unreadable(_) => None,
        }
    }
}

/// One read of every lock folder that stands among the names the slots count as busy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandingRead {
    /// Each folder found standing, in the slots' order.
    pub folders: Vec<Standing>,
    /// `Ok` when every name was read; why not otherwise, so a folder missing from `folders` is not
    /// taken as gone.
    pub whole: std::result::Result<(), String>,
}

/// What a lock folder holds when one look finds one of the shapes a take or a free leaves: the
/// one file in it with its exact text, or nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockContent {
    /// The holder file alone, with its text.
    Holder(String),
    /// The take's temporary file alone, `holder.part`, with its text: a take cut off after it
    /// opened that file.
    Part(String),
    /// One holder file a free moved aside, `holder.freeing-<token>`, alone: its name and text. A
    /// free cut off midway leaves it.
    Freeing { name: String, text: String },
    /// Nothing: a take cut off between making the folder and opening its file.
    Empty,
}

impl LockContent {
    /// The name and the exact text of its one file; `None` for an empty folder.
    pub fn file(&self) -> Option<(&str, &str)> {
        match self {
            LockContent::Holder(text) => Some((crate::heavy_run::HOLDER_FILE, text.as_str())),
            LockContent::Part(text) => Some((crate::heavy_run::HOLDER_TEMP, text.as_str())),
            LockContent::Freeing { name, text } => Some((name.as_str(), text.as_str())),
            LockContent::Empty => None,
        }
    }
}

/// One look at a lock folder, for `free-lock`: which folder it was, what it held, its file's
/// modified time and, for one of heavy-run's own lock folders, what heavy-run's rule reads of its
/// file's line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockLook {
    /// The lock folder.
    pub slot: PathBuf,
    /// The folder's device and file number, so a free touches only the folder that was looked at.
    pub folder: (u64, u64),
    /// What it held.
    pub content: LockContent,
    /// Its one file's modified time in unix seconds, when it could be read.
    pub modified: Option<u64>,
    /// For one of heavy-run's own lock folders, what heavy-run's rule says of its file's line.
    pub old_route: Option<OldRouteVerdict>,
}

/// What a look at a lock folder by its name found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockLookRead {
    /// The name is none of the lock folders the slots count as busy.
    NotKnown,
    /// No folder stands under that name.
    Gone,
    /// The folder, in one of the shapes [`LockContent`] names.
    Found(LockLook),
    /// The folder cannot be read, or holds something else; the text says why and lists what is
    /// there.
    Refused(String),
}

/// What a free of a looked-at lock folder did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockFreed {
    /// The folder and its file are gone.
    Removed,
    /// The folder is gone, is no longer the folder that was looked at, or holds something else:
    /// nothing was removed.
    Changed,
    /// A step failed; the text says what happened and what stays.
    Failed(String),
}

/// Why a search of the slot locks is not complete: its text, and every lock folder that text
/// names, when the slots can tell them. A folder named here is the one whose state stopped the
/// search, so a refusal points the operator at it and at no other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchError {
    /// What stopped the search, as the operator reads it.
    pub why: String,
    /// The lock folders that text names, in search order; empty when it names none.
    pub folders: Vec<PathBuf>,
}

impl SearchError {
    /// An error whose text names no folder the slots can tell.
    pub fn unnamed(why: String) -> Self {
        Self {
            why,
            folders: Vec::new(),
        }
    }
}

impl std::fmt::Display for SearchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.why)
    }
}

/// The builder slots a run takes before it starts.
pub trait Slots: Send + Sync {
    /// Why no run may be admitted now (a full set of slots, the gate's marker, low disk), if so.
    fn hold(&self) -> Option<Hold>;
    /// Takes a free slot for `holder` (the text [`RunId::service_lock_holder`] gives) and returns
    /// the slot and the exact line written into its lock, or `None` when every slot is busy or a
    /// hold set since the hold check, and nothing was taken. A [`TakeError::Refused`] took nothing
    /// and ends the admission with no claim; a [`TakeError::Failed`] took nothing and holds the run
    /// with its reason; a [`TakeError::Uncertain`] may have left a lock in place, so the run's
    /// claim is kept.
    fn take(&self, holder: &str) -> std::result::Result<Option<(PathBuf, String)>, TakeError>;
    /// Measured slots have a separate pool for non-building commands. Fixed slot sets
    /// without that pool retain their ordinary admission and ownership rules.
    fn light_hold(&self, volume: &Path) -> Option<Hold> {
        self.hold_on(volume, false)
    }
    fn take_light(
        &self,
        holder: &str,
        volume: &Path,
        cap: Option<u32>,
    ) -> std::result::Result<Option<(PathBuf, String)>, TakeError> {
        self.take_on(holder, cap, volume, false)
    }
    /// Recovery classifies a lock by path, not argv: old format runs took builder locks.
    fn is_light_slot(&self, _slot: &Path) -> bool {
        false
    }
    /// The operator's beside limit covers both pools.
    fn beside_live(&self) -> Option<std::result::Result<u32, String>> {
        self.live()
    }
    /// As [`Slots::take`] while an operator job declared beside is live: also takes nothing while
    /// [`Slots::live`] reads `cap` or more. Slots that do not count their runs take as
    /// [`Slots::take`] does; the service's own check of [`Slots::live`] holds before it.
    fn take_within(
        &self,
        holder: &str,
        _cap: u32,
    ) -> std::result::Result<Option<(PathBuf, String)>, TakeError> {
        self.take(holder)
    }
    /// As [`Slots::hold`] for a run whose own build folder lies on `volume`: a check of a build
    /// volume, its mount and its free-space floor, is made on `volume`, and the floor on `disk`
    /// too, the same floor on each volume. `disk` under its floor holds every run; another
    /// volume under it holds only the runs on it. `own_live` says whether a run this service
    /// admitted is live now: slots that hold at memory pressure warn hold only while one is, so a
    /// lock the service did not take never holds the queue at warn alone. Slots that read no
    /// volume hold as [`Slots::hold`] does.
    fn hold_on(&self, _volume: &Path, _own_live: bool) -> Option<Hold> {
        self.hold()
    }
    /// As [`Slots::take`], or with `cap` [`Slots::take_within`], for a run whose own build
    /// folder lies on `volume`, its volume checks and `own_live` read again as
    /// [`Slots::hold_on`] reads them.
    fn take_on(
        &self,
        holder: &str,
        cap: Option<u32>,
        _volume: &Path,
        _own_live: bool,
    ) -> std::result::Result<Option<(PathBuf, String)>, TakeError> {
        match cap {
            Some(cap) => self.take_within(holder, cap),
            None => self.take(holder),
        }
    }
    /// Whether every slot is taken now, counted apart from the gate, the volumes and their floor,
    /// so a hold those checks give first never hides it. By default, whether [`Slots::hold`]
    /// says every slot is busy.
    fn every_slot_busy(&self) -> bool {
        matches!(self.hold(), Some(hold) if lock_slots::is_all_busy(&hold))
    }
    /// How many runs the slots count as live now, whoever holds them, as their run limit counts
    /// them, or why that cannot be read; `None` from slots that do not count, which a beside
    /// operator job's run limit then never holds. By default, the folders [`Slots::standing`]
    /// lists.
    fn live(&self) -> Option<std::result::Result<u32, String>> {
        let read = self.standing()?;
        Some(
            read.whole
                .map(|()| u32::try_from(read.folders.len()).unwrap_or(u32::MAX)),
        )
    }
    /// Frees `slot` only if its lock still carries `line`.
    fn release(&self, slot: &Path, line: &str) -> std::result::Result<(), String>;
    /// Whether the lock of `slot` still carries exactly `line`. False when the lock is free or
    /// carries another line; an error when the lock cannot be read.
    fn holds(&self, slot: &Path, line: &str) -> std::result::Result<bool, String>;
    /// The slot whose lock carries a line `owns` accepts, with that exact line, or `None` when no
    /// lock does and every lock was read. An error when no lock carries the line and some lock
    /// cannot be read or stands with no holder line, so a lock that may be the one sought is never
    /// taken as gone; slots that cannot be searched always err.
    fn find_line(
        &self,
        _owns: &dyn Fn(&str) -> bool,
    ) -> std::result::Result<Option<(PathBuf, String)>, String> {
        Err("these slots cannot be searched for a lock line".to_string())
    }
    /// As [`Slots::find_line`], with the lock folders that stopped a search that is not complete;
    /// slots that cannot tell them give the error with none.
    fn search_line(
        &self,
        owns: &dyn Fn(&str) -> bool,
    ) -> std::result::Result<Option<(PathBuf, String)>, SearchError> {
        self.find_line(owns).map_err(SearchError::unnamed)
    }
    /// What the slots measured when they admitted the run whose lock carries `lock_line`, for the
    /// `admitted` audit line; `None` from slots that measure nothing.
    fn admitted_readings(&self, _lock_line: &str) -> Option<String> {
        None
    }
    /// The gate marker, when it stands past the slots' time limit and so no longer holds; `None`
    /// from slots that read no gate marker.
    fn gate_past_limit(&self) -> Option<GatePastLimit> {
        None
    }
    /// As [`Slots::gate_past_limit`], but given only once per marker file instance, for its one
    /// audit line.
    fn gate_past_limit_news(&self) -> Option<GatePastLimit> {
        None
    }
    /// How many slots a run may take, so the service can tell when every one is held by a claim
    /// no end freed; `None` from slots that do not say, which then never refuse a run on it.
    fn count(&self) -> Option<usize> {
        None
    }
    /// Every lock folder that stands among the names the slots count as busy, whoever made it,
    /// with its holder file's text and modified time; `None` from slots that do not list them,
    /// which then never count another holder's lock toward a refusal.
    fn standing(&self) -> Option<StandingRead> {
        None
    }
    /// The lock folder named `name` among the names the slots count as busy, as one look finds
    /// it; slots that cannot look at a folder by name refuse.
    fn look(&self, _name: &str) -> LockLookRead {
        LockLookRead::Refused("these slots cannot look at a lock folder by name".to_string())
    }
    /// Frees the folder `look` found, only while it is still that folder and holds what the look
    /// read; slots that cannot free a folder fail and remove nothing.
    fn free_looked(&self, _look: &LockLook) -> LockFreed {
        LockFreed::Failed("these slots cannot free a lock folder".to_string())
    }
}

/// What the console reads of the process table, and of a run's output file, to free the slot of a
/// run a restart found live, and the one call an attested stop sends its SIGTERM through. A test
/// stands in for both, so it counts every send and signals only a group it owns.
pub trait Processes: Send + Sync {
    /// Whether one whole listing of process group `pgid` reads empty; `None` when none could be
    /// read whole.
    fn group_is_empty(&self, pgid: i32) -> Option<bool>;
    /// The start time of process `pid` in microseconds since the epoch, as a spawn record takes
    /// it; `Ok(None)` when no process has that pid, the errno of a read that failed otherwise.
    fn start_time(&self, pid: i32) -> std::result::Result<Option<u64>, i32>;
    /// Whether no process holds a lock on the run output file at `path`, as
    /// `command_runner::output_free_at` reads it.
    fn output_free(&self, path: &Path) -> std::result::Result<bool, String>;
    /// Whether no open copy of the hold file of the run whose output is at `path` holds a lock, as
    /// `command_runner::hold_free_at` reads it. Required, so no stand-in reads the real disk
    /// unless it says so.
    fn hold_free(&self, path: &Path) -> std::result::Result<bool, String>;
    /// One SIGTERM to process group `pgid`; the errno when it was not sent.
    fn terminate_group(&self, pgid: i32) -> std::result::Result<(), i32>;
}

/// The process table itself.
pub struct ProcessTable;

impl Processes for ProcessTable {
    fn group_is_empty(&self, pgid: i32) -> Option<bool> {
        super::command_runner::group_is_empty(pgid)
    }

    fn start_time(&self, pid: i32) -> std::result::Result<Option<u64>, i32> {
        match super::fixture_runner::read_proc_info(pid) {
            Ok(info) => Ok(Some(info.start)),
            Err(libc::ESRCH) => Ok(None),
            Err(errno) => Err(errno),
        }
    }

    fn output_free(&self, path: &Path) -> std::result::Result<bool, String> {
        super::command_runner::output_free_at(path)
    }

    fn hold_free(&self, path: &Path) -> std::result::Result<bool, String> {
        super::command_runner::hold_free_at(path)
    }

    fn terminate_group(&self, pgid: i32) -> std::result::Result<(), i32> {
        super::command_runner::terminate_group(pgid)
    }
}

/// Reads what a submit check needs about a request's checkout. The dispatch recheck calls it again
/// with the service's lock let go, so a slow read stalls no other session's calls, though it still
/// stops admission, which one scheduler thread makes; a reader starts no process, and the
/// production reader opens every file without blocking and reads only regular files of bounded
/// size.
pub trait FactsReader: Send + Sync {
    fn read(&self, config: &Config, request: &Request) -> Facts;
}

/// What a service is built from.
pub struct Parts {
    pub config: Config,
    pub runner: Arc<dyn Runner>,
    pub slots: Arc<dyn Slots>,
    pub facts: Arc<dyn FactsReader>,
    /// Says which session and holder each request's credential was issued to.
    pub issuer: Arc<dyn Issuer>,
    /// Says whether a queued run's grant still holds when the run is about to start.
    pub grant_check: Arc<dyn GrantCheck>,
    /// The only peer uid served; `None` serves the service's own effective uid.
    pub peer_uid: Option<u32>,
    /// How often a waiting client hears why its run has not ended; normally
    /// [`protocol::STATUS_EVERY`].
    pub status_every: Duration,
}

/// How a run ended, as its runner reports it.
enum Outcome {
    Exit(i32),
    /// An exit with its code, and a reason the requester reads beside it.
    ExitNoted(i32, String),
    Failed(String),
    /// An accepted cancel, whatever the exit: the exit code, when there was one, is kept apart,
    /// with the fixed reason the run's record gets.
    Cancelled(Option<i32>, &'static str),
}

/// What becomes of a run's slot at its end. The outcome never decides it: only affirmative
/// evidence that no work of the run remains frees the slot.
enum SlotEnd {
    Released,
    /// The runner affirmed it attempted no spawn, with why: the slot is freed on that proof,
    /// recorded first.
    SpawnNotAttempted(String),
    /// Kept, with why.
    Held(String),
}

struct End {
    outcome: Outcome,
    slot: SlotEnd,
}

impl End {
    /// An end nobody can vouch for: the run's client hears it, and its slot stays held with the
    /// same reason.
    fn unconfirmed(reason: String) -> Self {
        Self {
            outcome: Outcome::Failed(reason.clone()),
            slot: SlotEnd::Held(reason),
        }
    }
}

/// A started run's way to report its end. Reporting twice changes nothing. Dropped without a
/// report while the service runs, it ends the run as failed and keeps its slot held, since
/// nothing affirmed that the run's work is gone.
pub struct Completion {
    shared: Arc<Shared>,
    id: RunId,
    reported: bool,
}

impl Completion {
    pub fn id(&self) -> RunId {
        self.id
    }

    /// Records the run's child (its pid, process group and start time as the process table gives
    /// it) while the run is still spawning, so a restart finds the process the claim belongs to.
    /// The runner calls it before `start` returns. An error means nothing was recorded: the
    /// runner still owns the child, and must end the run with its claim held.
    pub fn spawned(&self, pid: i32, pgid: i32, start_time: u64) -> std::result::Result<(), String> {
        // Marked before the record, so a spawn whose record fails still makes a spawn-not-attempted
        // error uncertain.
        if let Some(start) = self
            .shared
            .starting
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
            .filter(|start| start.id == self.id)
        {
            start.spawn_called = true;
        }
        let mut inner = self.shared.lock();
        let id = self.id;
        let holder = match inner.store.meta(id) {
            Ok(Some(meta)) if meta.state == State::Spawning => meta.holder,
            Ok(Some(meta)) => return Err(format!("run {id} is {}, not spawning", meta.state)),
            Ok(None) => return Err(format!("run {id} has no meta")),
            Err(e) => return Err(format!("{e:#}")),
        };
        let change = Change {
            child_pid: Some(pid),
            pgid: Some(pgid),
            child_start_time: Some(start_time),
            ..Change::default()
        };
        inner
            .store
            .set_state(id, State::Spawning, change, unix_now())
            .map_err(|e| format!("{e:#}"))?;
        // The claim keeps the child too, so an end whose record no longer reads can still be
        // proven.
        if let Some(claim) = inner.live_claims.get_mut(&id) {
            claim.child = Some((pid, pgid, start_time));
        }
        // The holder and the store's epoch tie the line to this run's claim, so a line of another
        // run of the same number, of another holder or an earlier epoch, never answers for it.
        let epoch = inner.store.epoch().to_string();
        self.shared.audit.write(
            "spawned",
            json!({
                "id": id.to_string(),
                "holder": holder,
                "epoch": epoch,
                "pid": pid,
                "pgid": pgid,
                "start_time": start_time,
            }),
        );
        Ok(())
    }

    /// The run's program exited with `code` (ok for 0, failed for any other), and the runner has
    /// affirmative evidence that no work of the run remains, so its slot is freed.
    pub fn exited_released(self, code: i32) {
        self.report(Outcome::Exit(code), SlotEnd::Released);
    }

    /// The run's program exited with `code`, but the runner cannot affirm that no work of the run
    /// remains: the slot stays held, with `reason` as why; no recorded proof can free it.
    pub fn exited_held(self, code: i32, reason: impl Into<String>) {
        self.report(Outcome::Exit(code), SlotEnd::Held(reason.into()));
    }

    /// The run's program exited with `code` by itself, and the service's own stop at
    /// `leftover_stop_secs` reached what it left running: the exit stands, and `why` says what
    /// that stop reached. The slot is freed when `held` is `None`, and otherwise stays held
    /// with that reason, as for [`Self::exited_released`] and [`Self::exited_held`].
    pub fn exited_noted(self, code: i32, why: String, held: Option<&str>) {
        let slot = held.map_or(SlotEnd::Released, |held| SlotEnd::Held(held.to_string()));
        self.report(Outcome::ExitNoted(code, why), slot);
    }

    /// The run ended without an exit code of its own, and no work of the run remains.
    pub fn failed_released(self, reason: impl Into<String>) {
        self.report(Outcome::Failed(reason.into()), SlotEnd::Released);
    }

    /// The run ended without an exit code of its own, and the runner cannot affirm that no work
    /// of the run remains: the slot stays held with the same reason.
    pub fn failed_held(self, reason: impl Into<String>) {
        self.report_end(End::unconfirmed(reason.into()));
    }

    /// The run was cancelled and the cancel was accepted: it ends cancelled even when its program
    /// then exited 0, with the observed exit `code` kept apart. A cancel never affirms that no
    /// work remains, so the slot stays held with `reason`.
    pub fn cancelled_held(self, code: Option<i32>, reason: impl Into<String>) {
        self.report(
            Outcome::Cancelled(code, CANCELLED),
            SlotEnd::Held(reason.into()),
        );
    }

    /// The runner stopped the run because its output passed the bound
    /// ([`super::command_runner::OUTPUT_MAX`]): it ends cancelled, as an accepted cancel does,
    /// with [`super::command_runner::OUTPUT_STOPPED_KILLED`] as its reason when the run outlived
    /// that SIGTERM and got its SIGKILL, [`super::command_runner::OUTPUT_STOPPED`] otherwise, and
    /// its slot stays held with `reason`.
    pub fn output_stopped_held(self, code: Option<i32>, killed: bool, reason: impl Into<String>) {
        let reason_shown = super::command_runner::output_stopped_reason(killed);
        let outcome = Outcome::Cancelled(code, reason_shown);
        self.report(outcome, SlotEnd::Held(reason.into()));
    }

    /// The runner stopped the run at its `max_run_secs`
    /// ([`super::command_runner::CommandRunner::with_run_limit`]): it ends cancelled, as an
    /// accepted cancel does, with [`super::command_runner::RUN_LIMIT_KILLED`] as its reason when
    /// the run outlived its SIGTERM and got its SIGKILL, [`super::command_runner::RUN_LIMITED`]
    /// otherwise, and its slot stays held with `reason`.
    pub fn run_limited_held(self, code: Option<i32>, killed: bool, reason: impl Into<String>) {
        let outcome = Outcome::Cancelled(code, super::command_runner::run_limited_reason(killed));
        self.report(outcome, SlotEnd::Held(reason.into()));
    }

    /// The run reached its `limit`. `signalled` says whether the runner sent the run's one
    /// SIGTERM for it, `earlier` that the run already had that SIGTERM from another cause, and
    /// `errno` names a `killpg` that failed. Only the audit hears it.
    pub fn run_limit_passed(
        &self,
        limit: Duration,
        signalled: bool,
        earlier: bool,
        errno: Option<i32>,
    ) {
        if signalled || earlier {
            self.sigterm_sent();
        } else {
            self.stop_has_news(super::command_runner::Unenforced::RunLimit);
        }
        self.shared.audit.write(
            "run-limit",
            json!({
                "id": self.id.to_string(),
                "max_run_secs": limit.as_secs(),
                "signalled": signalled,
                "earlier_sigterm": earlier,
                "errno": errno,
            }),
        );
    }

    /// The runner's one SIGKILL to the run's own group, for `cause`: `tried` is the proof it
    /// stood on when it was sent, or why it was not sent. One audit line names who asked: the
    /// limit, or the operator whose `stop-run` the runner's cancel serves, with that act's own
    /// intent fields.
    pub fn killed(
        &self,
        cause: super::command_runner::KillCause,
        tried: &std::result::Result<super::command_runner::KillProof, String>,
    ) {
        use super::command_runner::KillCause;
        // A SIGKILL is tried only after the run's SIGTERM was sent.
        self.sigterm_sent();
        let who = match cause {
            KillCause::RunLimit => json!({ "by": "max_run_secs" }),
            KillCause::StopRun => {
                let asked = self.shared.lock().run_stops.get(&self.id).cloned();
                asked.unwrap_or_else(|| json!({ "by": "a cancel no stop-run recorded" }))
            }
        };
        let fields = match tried {
            Ok(proof) => json!({
                "id": self.id.to_string(),
                "cause": cause.word(),
                "signal": "SIGKILL",
                "sent": true,
                "pid": proof.pid,
                "pgid": proof.pgid,
                "recorded_start": proof.recorded_start,
                "start_now": proof.start_now,
                "ppid": proof.ppid,
                "reaped": false,
            }),
            Err(why) => json!({
                "id": self.id.to_string(),
                "cause": cause.word(),
                "signal": "SIGKILL",
                "sent": false,
                "why": why,
            }),
        };
        self.shared.audit.write("run-kill", with(&fields, who));
    }

    /// The runner's `stop`, the output bound or the run limit, read nothing of the process table
    /// for `tries` tries: the run goes on and keeps its slot, and the runner tries the stop again
    /// at its slow pace while the run lives. The audit hears it once per stop, and the console's
    /// `held` and the requester's `list` name it while the run lives, so a run that outlives its
    /// limit is not silent. Once the run's one SIGTERM is heard as sent, by either stop, by a
    /// limit that found it sent earlier, or by the SIGKILL tried after it, neither stop is tried
    /// again, so every note of the run goes ([`Self::output_passed`], [`Self::run_limit_passed`],
    /// [`Self::killed`]). A later try that ends one stop with no send clears that stop's note. A
    /// cancel's own SIGTERM is not heard here: a note stays after it until the cancel's SIGKILL is
    /// tried or the run leaves the live set, so the kill grace bounds that wait.
    pub fn unenforced(&self, stop: super::command_runner::Unenforced, tries: u32) {
        let mut inner = self.shared.lock();
        let stops = inner.unenforced.entry(self.id).or_default();
        stops.retain(|(seen, _)| *seen != stop);
        stops.push((stop, tries));
        drop(inner);
        self.shared.audit.write(
            "stop-unenforced",
            json!({
                "id": self.id.to_string(),
                "stop": stop.word(),
                "unread_tries": tries,
            }),
        );
    }

    /// Drops the shown note of `stop` for this run: past its cap the runner hears a try of it only
    /// once that try sent its SIGTERM or ended the stop, so the stop is no longer retried.
    fn stop_has_news(&self, stop: super::command_runner::Unenforced) {
        if let Some(stops) = self.shared.lock().unenforced.get_mut(&self.id) {
            stops.retain(|(seen, _)| *seen != stop);
        }
    }

    /// Drops every shown note of this run's stops: its one SIGTERM was sent, and after it neither
    /// the output bound nor the run limit is tried again.
    fn sigterm_sent(&self) {
        self.shared.lock().unenforced.remove(&self.id);
    }

    /// The run's output passed `bound` at `size` bytes, and `signalled` says whether the runner
    /// sent the run's one SIGTERM for it; `errno` names a `killpg` that failed. Only the audit
    /// hears it: a run not signalled goes on, and the end comes as for any run.
    pub fn output_passed(&self, size: u64, bound: u64, signalled: bool, errno: Option<i32>) {
        if signalled {
            self.sigterm_sent();
        } else {
            self.stop_has_news(super::command_runner::Unenforced::OutputBound);
        }
        self.shared.audit.write(
            "output-bound",
            json!({
                "id": self.id.to_string(),
                "size": size,
                "bound": bound,
                "signalled": signalled,
                "errno": errno,
            }),
        );
    }

    /// Keeps `pipe`, the read end of this run's held pipe, as the runner hands it over before it
    /// ends the run kept for `no-eof`: the tick and a plain reconcile free that claim only once
    /// the pipe reads end of file ([`console`]).
    pub(crate) fn keep_held_pipe(&self, pipe: super::command_runner::KeptPipe) {
        self.shared.lock().held_pipes.insert(self.id, pipe);
    }

    /// Keeps what the runner's one reading found holding this run's output as it ends the run
    /// kept for `no-eof`, so the run's `ended` audit line and the console's `held` list name it.
    /// No decision reads it.
    pub(crate) fn holders_read(&self, reading: super::command_runner::HoldersRead) {
        self.shared.lock().end_holders.insert(self.id, reading);
    }

    fn report(self, outcome: Outcome, slot: SlotEnd) {
        self.report_end(End { outcome, slot });
    }

    fn report_end(mut self, end: End) {
        self.reported = true;
        self.shared.end(self.id, end);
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
            if let Some(start) = starting.as_mut().filter(|start| start.id == self.id) {
                start.dropped = true;
                return;
            }
        }
        self.shared.end(self.id, End::unconfirmed(DROPPED.into()));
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

    /// One line for each run this start found keeping a slot, naming the run, its slot and what
    /// at the console frees it, then one for the operator job's run whose hold it kept, if any.
    pub fn leftover_lines(&self) -> &[String] {
        &self.shared.leftover_lines
    }

    /// Stops accepting, ends every wait without an end line, joins the service's threads and
    /// removes the socket. Runs already handed to the runner are the runner's.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        signal_stop(&self.shared);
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
            Err(e) => warn(format_args!(
                "heavy: cannot remove the socket {}: {e}",
                self.socket.display()
            )),
        }
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// What the scheduler's tick does beside admission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Tick {
    /// The scheduler frees a leftover claim on its own once its plain proof holds.
    pub(crate) frees_leftovers: bool,
    /// The most bytes the output file of a run no owner reads may hold before its holder is
    /// refused.
    pub(crate) output_max: u64,
}

impl Tick {
    /// The tick a served service runs: it frees leftovers on their proof, and bounds an unowned
    /// output at [`command_runner::OUTPUT_MAX`](super::command_runner::OUTPUT_MAX).
    pub(crate) const SERVED: Self = Self {
        frees_leftovers: true,
        output_max: super::command_runner::OUTPUT_MAX,
    };
}

/// Opens the store and the outbox together (taking `serve.lock`, then `outbox.lock`), records the
/// notices a crash may have left unrecorded, reports any notices file set apart, removes the run
/// folders no open claim keeps, and makes the state a service runs on. It starts no thread.
/// `tick` says whether the scheduler frees a leftover claim on its own once its plain proof holds,
/// and the bound of an output no owner reads; a leftover already past that bound is audited and
/// named in its start line here.
fn open_shared(parts: Parts, processes: Arc<dyn Processes>, tick: Tick) -> Result<Arc<Shared>> {
    let Tick {
        frees_leftovers,
        output_max,
    } = tick;
    let Parts {
        config,
        runner,
        slots,
        facts,
        issuer,
        grant_check,
        peer_uid,
        status_every,
    } = parts;
    let state_dir = config.state_dir.clone();
    let now = unix_now();
    let Owned {
        mut store,
        mut outbox,
        leftovers,
        replaced_epoch,
    } = owned::open(&state_dir, now)?;
    let audit = Audit::new(&state_dir);
    if let Some(reason) = &replaced_epoch {
        audit.write(
            "epoch-replaced",
            json!({ "reason": cut_to(reason, AUDIT_DETAIL_MAX), "epoch": store.epoch() }),
        );
    }
    let replaced_service_id = store.replaced_service_id().map(|why| {
        let service = store.service_id().to_string();
        audit.write(
            "service-id-replaced",
            json!({ "reason": cut_to(why, AUDIT_DETAIL_MAX), "service_id": &service }),
        );
        lost_slots::service_id_replaced_line(&cut_to(why, AUDIT_DETAIL_MAX), &service)
    });
    for left in &leftovers {
        audit.write(
            "leftover",
            json!({
                "id": left.id.to_string(),
                "holder": left.holder,
                "interrupted": left.interrupted.as_str(),
                "lock_line": left.lock_line.as_deref().map(|l| cut_to(l, AUDIT_DETAIL_MAX)),
            }),
        );
    }
    // A record that does not parse is set aside, so one bad file never stops the start.
    let at_start = store.read_runs_owned()?;
    for bad in store.newly_set_aside(&at_start) {
        audit_unreadable(&audit, &bad);
    }
    let reconciled = outbox.reconcile(&config, &at_start.metas, now)?;
    for id in &reconciled.unbound {
        audit.write("notice-unbound", json!({ "id": id.to_string() }));
    }
    for (id, error) in &reconciled.failed {
        audit.write(
            "notice-error",
            json!({
                "id": id.to_string(),
                "kind": "reconcile",
                "error": cut_to(error, AUDIT_DETAIL_MAX),
            }),
        );
    }
    settle_no_owner(&audit, &mut outbox, &config, &*facts, now);
    let mut broken_seen = HashSet::new();
    report_broken(&audit, &outbox, &mut broken_seen);
    let leftover_ids: BTreeSet<RunId> = leftovers
        .iter()
        .filter(|left| !config.operators.contains_key(&left.holder))
        .map(|left| left.id)
        .collect();
    // Every ordinary leftover with a recorded spawn, whatever state it was left in: no owner of
    // this service reads its output.
    let unowned: BTreeSet<RunId> = leftovers
        .iter()
        .filter(|left| {
            leftover_ids.contains(&left.id)
                && spawn_recorded(left.child_pid, left.pgid, left.child_start_time)
        })
        .map(|left| left.id)
        .collect();
    let mut over_bound = BTreeMap::new();
    let mut bound_erred = HashSet::new();
    for left in leftovers.iter().filter(|left| unowned.contains(&left.id)) {
        match super::command_runner::output_size_at(&store.output_path(left.id)) {
            Ok(Some(size)) if size > output_max => {
                let stopped = store
                    .meta(left.id)
                    .ok()
                    .flatten()
                    .is_some_and(|m| stopped_at_bound(&m));
                audit_over_bound(&audit, left.id, &left.holder, size, output_max, stopped);
                let over = OverBound {
                    holder: left.holder.clone(),
                    size,
                };
                over_bound.insert(left.id, over);
            }
            Ok(_) => {}
            Err(why) => {
                audit_bound_failed(&audit, left.id, &why);
                bound_erred.insert(left.id);
            }
        }
    }
    let past = Past {
        runs: &over_bound,
        bound: output_max,
    };
    let unslotted = held_without_slot(&store, &leftovers);
    let mut leftover_lines = leftover_lines(
        &config,
        &store,
        &leftovers,
        &unslotted,
        frees_leftovers,
        &past,
    );
    leftover_lines.extend(replaced_service_id);
    let recovered_job = operator::recovered(&config, &mut store, &leftovers, &audit, now);
    leftover_lines.extend(recovered_job.as_ref().map(operator::recovered_line));
    leftover_lines.extend(at_start.unreadable.iter().map(set_aside_line));
    if let Some(line) = store.sweep(now, &Limits::default())?.line() {
        warn(line);
    }
    let runs = store.read_runs()?;
    // A lock that names a run with no record is a claim only the attested reconcile frees.
    let names = lost_slots::lock_names(&*slots);
    // A lock with this service's id names a number it gave out, so that number is never given
    // out again, even when the counter lost it. A number too far above the counter to move it
    // there is named, and a take passes over it.
    let counter = store.issued_below();
    let far = store.pass(&names.own_runs(store.service_id()))?;
    let mine = store.mine();
    for id in far {
        let slot = lost_slots::slot_naming(&*slots, id, mine).map(|(slot, _)| slot);
        audit.write(
            "own-lock-far-above",
            json!({
                "id": id.to_string(),
                "issued_below": counter,
                "path": slot.as_ref().map(|s| cut_to(&s.display().to_string(), AUDIT_DETAIL_MAX)),
            }),
        );
        leftover_lines.push(lost_slots::far_own_line(slot.as_deref(), id, counter));
    }
    let recordless = lost_slots::recordless(&runs, &names, mine);
    leftover_lines.extend(
        recordless
            .iter()
            .map(|&id| format!("heavy: {}", lost_slots::recordless_line(&*slots, id, mine))),
    );
    // A set-aside run's claim may be open, as may one a lock names with no record, so their
    // folders stay.
    let claim_open = |owner: &str| {
        runs.metas
            .iter()
            .any(|m| m.id.to_string() == owner && m.lock_released_at.is_none())
            || runs
                .unreadable
                .iter()
                .any(|bad| bad.id.to_string() == owner)
            || recordless.iter().any(|id| id.to_string() == owner)
    };
    // A lock that cannot be read may name a run with no record, whose folders a live run may
    // still use, so no folder is swept then.
    let swept = match &names.whole {
        Ok(()) => run_home::sweep(&state_dir, claim_open),
        Err(why) => {
            audit.write(
                "home-sweep-skipped",
                json!({ "error": cut_to(why, AUDIT_DETAIL_MAX) }),
            );
            Vec::new()
        }
    };
    for swept in swept {
        match swept {
            run_home::Swept::Removed { root, owner } => audit.write(
                "home-swept",
                json!({
                    "id": owner,
                    "path": cut_to(&root.display().to_string(), AUDIT_DETAIL_MAX),
                }),
            ),
            run_home::Swept::Left { root, why } => audit.write(
                "home-left",
                json!({
                    "path": cut_to(&root.display().to_string(), AUDIT_DETAIL_MAX),
                    "error": cut_to(&why, AUDIT_DETAIL_MAX),
                }),
            ),
        }
    }

    Ok(Arc::new(Shared {
        config,
        runner,
        slots,
        facts,
        issuer,
        grant_check,
        processes,
        leftover_lines,
        frees_leftovers,
        output_max,
        peer_uid: peer_uid.unwrap_or_else(effective_uid),
        status_every,
        starting: Mutex::new(None),
        job_starting: Mutex::new(None),
        inner: Mutex::new(Inner {
            store,
            outbox,
            queue: VecDeque::new(),
            admitted: HashMap::new(),
            hold: None,
            held_audited: None,
            volume_passer: None,
            take_failed_cause: None,
            generation: 0,
            unrecorded: HashMap::new(),
            waiters: 0,
            sending: 0,
            quit: Quit::Serving,
            broken_seen,
            operator: recovered_job,
            job_thread: None,
            job_control: None,
            leftovers: leftover_ids,
            leftover_erred: HashMap::new(),
            unowned,
            over_bound,
            bound_erred,
            run_stops: HashMap::new(),
            attested_stops: HashSet::new(),
            all_lost: None,
            claims_unread: None,
            claims_seen: BTreeMap::new(),
            others_seen: BTreeMap::new(),
            others_lost: None,
            live: BTreeSet::new(),
            live_claims: HashMap::new(),
            unparsed_kept: HashMap::new(),
            held_pipes: HashMap::new(),
            end_holders: HashMap::new(),
            unenforced: BTreeMap::new(),
            settling: BTreeMap::new(),
            warned: BTreeMap::new(),
            leftover_stopped: BTreeSet::new(),
            pid_stops: BTreeSet::new(),
        }),
        changed: Condvar::new(),
        stopping: AtomicBool::new(false),
        scheduler_up: AtomicBool::new(true),
        scheduler_stop: Mutex::new(None),
        audit,
    }))
}

/// The leftovers whose output a start found past the bound, and that bound.
struct Past<'a> {
    runs: &'a BTreeMap<RunId, OverBound>,
    bound: u64,
}

impl Past<'_> {
    /// What run `id`'s start line adds when its output is past the bound, or nothing.
    fn named(&self, id: RunId) -> String {
        let Some(OverBound { holder, size }) = self.runs.get(&id) else {
            return String::new();
        };
        format!(
            "; its output is past the bound ({size} bytes, bound {}); nothing stops it and it can \
             still grow; holder {holder}'s runs are refused until it is freed",
            self.bound
        )
    }
}

/// The held reason of each leftover in `leftovers` whose record names no slot but keeps its claim
/// with a reason, such as an admission whose take panicked or came back uncertain. A record that
/// cannot be read again keeps its line, with the read's error as its reason.
fn held_without_slot(
    store: &Store,
    leftovers: &[super::store::Leftover],
) -> BTreeMap<RunId, String> {
    leftovers
        .iter()
        .filter(|left| left.slot.is_none())
        .filter_map(|left| {
            let meta = match store.meta(left.id) {
                Ok(meta) => meta?,
                Err(err) => {
                    return Some((
                        left.id,
                        format!("its record could not be read again: {err}"),
                    ));
                }
            };
            if !meta.lock_open() {
                return None;
            }
            Some((left.id, meta.held?))
        })
        .collect()
}

/// The start's line for each ordinary run in `leftovers` that may keep a slot: one whose record
/// names its slot, one found admitting, whose lock may stand before its record names it, or one in
/// `unslotted`, which keeps a claim with that reason though its record names no slot. An operator
/// job's run takes no slot, so it has none, and neither has a run [`operator::orphan_job`] names:
/// the operator job's recovery takes that one instead. Each line names, from the run's record, what
/// at the console frees it, and, when `frees`, that the scheduler frees it on its own on the same
/// proof; a run in `past` adds that its output is past the bound.
fn leftover_lines(
    config: &Config,
    store: &Store,
    leftovers: &[super::store::Leftover],
    unslotted: &BTreeMap<RunId, String>,
    frees: bool,
    past: &Past<'_>,
) -> Vec<String> {
    let by_itself = if frees {
        "; the scheduler also frees it on its own on that proof"
    } else {
        ""
    };
    let mut lines = Vec::new();
    for left in leftovers {
        if config.operators.contains_key(&left.holder) {
            continue;
        }
        let (id, holder, was) = (left.id, &left.holder, left.interrupted);
        let Some(slot) = &left.slot else {
            let orphan = operator::orphan_job(left, store.meta(id).ok().flatten().as_ref());
            if was == State::Admitting && !orphan {
                lines.push(format!(
                    "heavy: {id} ({holder}) was found admitting by a restart, so it started \
                     nothing, and may keep a slot its record does not name; reconcile {id} at \
                     the console finds and frees it{by_itself}"
                ));
            } else if let Some(held) = unslotted.get(&id)
                && !orphan
            {
                // No proof names its lock, so only the attested reconcile frees its record.
                let held = cut_to(held, AUDIT_DETAIL_MAX);
                let line = format!(
                    "heavy: {id} ({holder}) ended {was} and keeps a claim whose slot is not \
                     known (slot unknown): {held}; reconcile {id} attest at the console frees its \
                     record once no lock of its own stands; held at the console says why"
                );
                lines.push(line + &past.named(id));
            }
            continue;
        };
        let slot = slot.display();
        let spawned = matches!(
            (left.child_pid, left.pgid, left.child_start_time),
            (Some(pid), Some(pgid), Some(_)) if pid > 1 && pgid > 1
        );
        let line = match was {
            State::Admitting => format!(
                "heavy: {id} ({holder}) was found admitting by a restart, so it started nothing, \
                 and keeps slot {slot}; reconcile {id} at the console frees it{by_itself}"
            ),
            State::Spawning | State::Running if spawned => {
                // The tick frees only a record that names its exact slot and lock line.
                let by_itself = if left.lock_line.is_some() {
                    by_itself
                } else {
                    ""
                };
                format!(
                    "heavy: {id} ({holder}) was found {was} by a restart and keeps slot {slot}; \
                     reconcile {id} at the console frees it once its group has ended{by_itself}"
                )
            }
            State::Spawning | State::Running => format!(
                "heavy: {id} ({holder}) was found {was} by a restart and keeps slot {slot}; no \
                 spawn was recorded, so only reconcile {id} attest at the console frees it, on \
                 your word"
            ),
            _ => format!(
                "heavy: {id} ({holder}) ended {was} and keeps slot {slot}; held at the console \
                 says why"
            ),
        };
        lines.push(line + &past.named(id));
    }
    lines
}

/// The start's line for a run whose record is set aside: what it is, why, that it counts as a held
/// slot while a slot's lock names it, that `reconcile <run id> attest` frees the slot a lock names
/// for it, and what a person does to clear the record ([`clear_record`]).
fn set_aside_line(bad: &Unreadable) -> String {
    let id = bad.id;
    let holder = match &bad.owner {
        Some((holder, _)) => format!(" ({holder})"),
        None => String::new(),
    };
    let path = bad.path.display().to_string();
    // The line names the path at its end, so the cut keeps the reason, not the path.
    let why = bad.error.replacen(&path, "it", 1);
    format!(
        "heavy: {id}{holder}: its record does not parse ({}); its state is unknown, so it \
         counts as a held slot while a slot's lock names it, and its key and number stay taken; \
         reconcile {id} attest at the console frees the slot a lock names for it, on your word, \
         once you checked by hand that none of its processes remain; {}",
        cut_to(&why, SET_ASIDE_LINE_MAX),
        clear_record(id, &path),
    )
}

/// How a person clears the set-aside record of run `id` at `path`: by hand, with no restart. A
/// lock that still names the run once its record is removed is a claim with no record, which only
/// `reconcile <run id> attest` frees, so the text says so.
fn clear_record(id: RunId, path: &str) -> String {
    format!(
        "to clear the record, repair or remove {path} by hand, with no restart; once it is \
         removed, a slot lock that still names {id} is freed only by reconcile {id} attest"
    )
}

/// Why an act on run `id` changes nothing when its record cannot be read or does not parse, with
/// the read's `error`: its state is unknown, so only the attested reconcile acts on it, as its
/// start line says.
fn set_aside_act(id: RunId, error: &anyhow::Error) -> String {
    format!(
        "run {id}'s record does not parse or cannot be read ({error:#}), so its state is unknown \
         and nothing is done; no command frees it but reconcile {id} attest, which frees the slot \
         a lock names for it, on your word, once you checked by hand that none of its processes \
         remain; {}",
        clear_record(id, "it")
    )
}

/// Whether run `id`'s end keeps its claim for `no-eof`, so its kept held pipe still serves a
/// reading: its recorded end says so, or, when its record was gone or could not be read at its
/// end, the end the service holds in memory does. Any other end the store could not record, or a
/// record that cannot be read, keeps no pipe: no plain proof frees such a claim.
fn keeps_pipe(inner: &Inner, id: RunId) -> bool {
    if let Some(kept) = inner.unparsed_kept.get(&id) {
        return console::output_kept(Some(kept.held.as_str()));
    }
    !inner.unrecorded.contains_key(&id)
        && matches!(
            inner.store.meta(id),
            Ok(Some(meta)) if meta.lock_open() && console::output_kept(meta.held.as_deref())
        )
}

/// Whether a run's record names its child's pid, `pgid` group and `start` time.
fn spawn_recorded(pid: Option<i32>, pgid: Option<i32>, start: Option<u64>) -> bool {
    matches!((pid, pgid, start), (Some(_), Some(_), Some(_)))
}

/// Whether run `meta`'s owner stopped it because its output passed the bound.
fn stopped_at_bound(meta: &Meta) -> bool {
    let stopped = [
        super::command_runner::OUTPUT_STOPPED,
        super::command_runner::OUTPUT_STOPPED_KILLED,
    ];
    meta.reason
        .as_deref()
        .is_some_and(|reason| stopped.contains(&reason))
}

/// Audits once that run `id`'s output, which no owner reads, holds `size` bytes, past `bound`.
/// `stopped` says its owner signalled its group at the bound before its end kept the slot.
fn audit_over_bound(audit: &Audit, id: RunId, holder: &str, size: u64, bound: u64, stopped: bool) {
    let why = if stopped {
        "its owner signalled the run's group at the bound, and its slot stayed held at its end"
    } else {
        "the service is not the run's parent, so no signal can rest on proof"
    };
    audit.write(
        "output-bound-unowned",
        json!({
            "id": id.to_string(),
            "holder": holder,
            "size": size,
            "bound": bound,
            "signalled": stopped,
            "why": why,
        }),
    );
}

/// Audits that the size of run `id`'s output, which no owner reads, cannot be read, with `why`.
fn audit_bound_failed(audit: &Audit, id: RunId, why: &str) {
    audit.write(
        "leftover-check-failed",
        json!({
            "id": id.to_string(),
            "step": "output-size",
            "error": cut_to(why, AUDIT_DETAIL_MAX),
        }),
    );
}

/// Writes `line` to the service's standard error and drops a write that fails: the service
/// outlives a terminal that went away, and `eprintln!` panics there.
fn warn(line: impl std::fmt::Display) {
    let _ = writeln!(io::stderr(), "{line}");
}

/// Why run `id`, taken out of the queue when `what` happened, keeps its claim: a head left
/// admitting may have taken its slot's lock before its record held the line, and no recorded
/// proof can free it. None for a run that is not admitting, which took no lock.
fn admitting_claim(inner: &Inner, id: RunId, what: &str) -> Option<String> {
    match inner.store.meta(id) {
        Ok(Some(meta)) if meta.state == State::Admitting => Some(format!(
            "{what} while {id} was admitting; a lock of {id} may be left in place, so the claim \
             is held; no proof exists to free it"
        )),
        _ => None,
    }
}

/// Starts the scheduler thread.
fn spawn_scheduler(shared: &Arc<Shared>) -> Result<JoinHandle<()>> {
    let shared = Arc::clone(shared);
    thread::Builder::new()
        .name("heavy-scheduler".into())
        .spawn(move || schedule(&shared))
        .context("cannot start the scheduler thread")
}

/// Tells the scheduler and every waiter to stop, and returns the run whose start the scheduler
/// had already decided, if one is in flight. The flag is set under the service's lock, where the
/// scheduler also checks it and decides each start, so a start is either decided before the stop
/// (and named here) or never decided: once this returns no new start begins.
fn signal_stop(shared: &Shared) -> Option<RunId> {
    let _inner = shared.lock();
    shared.stopping.store(true, Ordering::SeqCst);
    // Under the lock, so no waiter checks the flag and then misses this wake-up.
    shared.changed.notify_all();
    in_flight(shared)
}

/// [`signal_stop`] within `limit`, or why the service's lock was not taken in time.
fn signal_stop_within(
    shared: &Arc<Shared>,
    limit: Duration,
) -> std::result::Result<Option<RunId>, String> {
    // Unlocked: an admission checks this and marks its start in flight as one step, so it is named.
    shared.stopping.store(true, Ordering::SeqCst);
    // std Mutex has no timed lock, so a helper takes it; late, it only re-signals, then ends.
    let (tx, rx) = mpsc::channel();
    let helper = Arc::clone(shared);
    let spawned = thread::Builder::new()
        .name("heavy-stop".into())
        .spawn(move || {
            let _ = tx.send(signal_stop(&helper));
        });
    if let Err(e) = spawned {
        return Err(format!(
            "the stop did not take the service's lock: it could not start the thread that takes \
             it ({e})"
        ));
    }
    match rx.recv_timeout(limit) {
        Ok(decided) => Ok(decided),
        Err(mpsc::RecvTimeoutError::Timeout) => Err(format!(
            "the stop did not take the service's lock within {}s",
            limit.as_secs_f64()
        )),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(
            "the stop did not take the service's lock: the thread that takes it ended with no \
             result"
                .into(),
        ),
    }
}

/// The run the scheduler is admitting or handing to the runner now, or the operator job whose start
/// is under way, if any.
fn in_flight(shared: &Shared) -> Option<RunId> {
    let run = shared
        .starting
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|start| start.id);
    run.or_else(|| {
        *shared
            .job_starting
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    })
}

/// Stops the scheduler and joins it: a scheduler that panicked is an error.
fn stop_scheduler(
    shared: &Shared,
    scheduler: Option<JoinHandle<()>>,
) -> std::result::Result<(), String> {
    signal_stop(shared);
    match scheduler {
        Some(scheduler) => scheduler
            .join()
            .map_err(|_| "the scheduler thread panicked".to_string()),
        None => Ok(()),
    }
}

/// Opens the store and the outbox together (taking `serve.lock`, then `outbox.lock`), records the
/// notices a crash may have left unrecorded, reports any notices file set apart, binds the socket
/// owner-only, and starts the scheduler and the accept loop.
pub fn start(parts: Parts) -> Result<Service> {
    start_reading(parts, Arc::new(ProcessTable), Tick::SERVED)
}

/// Makes every later sync of this process's stores, outboxes and run homes skip the drive, until
/// the process exits. Only a test harness that starts its service in process calls it, for a state
/// folder it throws away: on macOS a sync flushes the whole drive and stalls every other writer. A
/// crash or a power loss can then lose or tear that state. The `heavy` binary never calls it.
#[doc(hidden)]
pub fn skip_syncs_for_this_test_process() {
    durable::skip_syncs();
}

/// Starts as [`start`] does, with `processes` as the process table the console and the
/// scheduler read and the attested stop sends through, so a test can stand in for it. `tick` says
/// whether the scheduler frees a leftover claim on its own, which a test of the console's own
/// reconcile turns off, and the bound of an output no owner reads, which a test makes small.
pub(crate) fn start_reading(
    parts: Parts,
    processes: Arc<dyn Processes>,
    tick: Tick,
) -> Result<Service> {
    let shared = open_shared(parts, processes, tick)?;
    let socket = shared.config.state_dir.join(SOCKET_FILE);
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
    let scheduler = spawn_scheduler(&shared)?;
    let accept = {
        let shared = Arc::clone(&shared);
        thread::Builder::new()
            .name("heavy-accept".into())
            .spawn(move || accept_loop(&shared, &listener))
    };
    let accept = match accept {
        Ok(accept) => accept,
        Err(e) => {
            let _ = stop_scheduler(&shared, Some(scheduler));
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

/// A service with no socket and no listener: it serves only the connected streams its owner hands
/// it ([`PrivateService::serve_stream`]), each one end of a socket pair whose other end the owner
/// keeps, so no other process can reach it. Dropping it stops it.
pub struct PrivateService {
    shared: Arc<Shared>,
    scheduler: Option<JoinHandle<()>>,
    /// Why an earlier stop could not confirm the scheduler's end; every later stop says it again.
    unconfirmed: Option<String>,
}

/// Opens the state as [`start`] does, then starts the scheduler; nothing is bound and no listener
/// runs.
pub fn start_private(parts: Parts) -> Result<PrivateService> {
    let shared = open_shared(parts, Arc::new(ProcessTable), Tick::SERVED)?;
    let scheduler = spawn_scheduler(&shared)?;
    shared.audit.write(
        "serving",
        json!({ "pid": std::process::id(), "private": true }),
    );
    Ok(PrivateService {
        shared,
        scheduler: Some(scheduler),
        unconfirmed: None,
    })
}

impl PrivateService {
    /// Serves `stream` on its own thread, as the accept loop serves a connection, and returns that
    /// thread. The owner made `stream` as one end of a socket pair and holds the other, so the
    /// peer is this process: the peer is recorded as this process and its uid, not read from the
    /// kernel.
    pub fn serve_stream(&self, stream: UnixStream) -> io::Result<JoinHandle<()>> {
        let shared = Arc::clone(&self.shared);
        let peer_pid = i32::try_from(std::process::id()).ok();
        thread::Builder::new()
            .name("heavy-conn".into())
            .spawn(move || {
                let peer_uid = shared.peer_uid;
                serve_session(&shared, stream, peer_uid, peer_pid);
            })
    }

    /// Run `id`'s record as the store holds it now.
    pub fn run_meta(&self, id: RunId) -> Result<Option<Meta>> {
        self.shared.lock().store.meta(id)
    }

    /// Where run `id`'s merged output goes.
    pub fn output_path(&self, id: RunId) -> PathBuf {
        self.shared.lock().store.output_path(id)
    }

    /// Every run in the store, oldest id first, with each record that does not parse set aside
    /// ([`Store::read_runs`]). Fails only when the runs folder cannot be listed.
    pub fn read_runs(&self) -> Result<Runs> {
        self.shared.lock().store.read_runs()
    }

    /// Ends every wait without an end line and joins the scheduler within `limit`. The stop sets
    /// the flag the scheduler checks before each start, then takes the lock within `limit`
    /// ([`signal_stop_within`]), so once it begins no new start begins. An error says the
    /// scheduler panicked or did not end in time, or that the lock was not taken in time. A
    /// scheduler that did not end, or whose lock was not taken, is let go unjoined, so dropping the
    /// service does not wait on it either, and when a start was in flight then, the error names
    /// that run: its child and its reap are unresolved, since the runner may still be spawning it.
    /// A second stop gives the first one's error again, or does nothing after a confirmed stop.
    /// Runs already handed to the runner are the runner's, connection threads are their owner's to
    /// join, and the store stays open for [`PrivateService::run_meta`] until the service drops.
    /// After an error, read nothing from the store: each reader takes the lock with no bound.
    pub fn stop(&mut self, limit: Duration) -> std::result::Result<(), String> {
        if let Some(why) = &self.unconfirmed {
            return Err(why.clone());
        }
        if self.scheduler.is_none() {
            return Ok(());
        }
        let deadline = Instant::now() + limit;
        let decided = match signal_stop_within(&self.shared, limit) {
            Ok(decided) => decided,
            Err(lock) => {
                // Let go unjoined, as at the bound below, so the drop does not wait on it.
                drop(self.scheduler.take());
                let why = match in_flight(&self.shared) {
                    Some(id) => format!(
                        "{lock} while the start of {id} was in flight, so {id}'s child and its \
                         reap are unresolved"
                    ),
                    None => format!("{lock}, so the scheduler's end is unconfirmed"),
                };
                self.unconfirmed = Some(why.clone());
                return Err(why);
            }
        };
        let Some(scheduler) = self.scheduler.take() else {
            return Ok(());
        };
        while !scheduler.is_finished() {
            if Instant::now() >= deadline {
                let secs = limit.as_secs_f64();
                let why = match in_flight(&self.shared).or(decided) {
                    Some(id) => format!(
                        "the scheduler thread did not end within {secs}s while the start of {id} \
                         was in flight, so {id}'s child and its reap are unresolved"
                    ),
                    None => format!("the scheduler thread did not end within {secs}s"),
                };
                self.unconfirmed = Some(why.clone());
                return Err(why);
            }
            thread::sleep(Duration::from_millis(10));
        }
        scheduler.join().map_err(|_| {
            let why = "the scheduler thread panicked".to_string();
            self.unconfirmed = Some(why.clone());
            why
        })
    }
}

impl Drop for PrivateService {
    fn drop(&mut self) {
        // An unconfirmed stop has set the flag already, and the lock may still be held.
        if self.unconfirmed.is_some() {
            return;
        }
        let _ = stop_scheduler(&self.shared, self.scheduler.take());
    }
}

/// What a run's completion did while the runner's start was under way, which decides whether a
/// refusal stands.
#[derive(Debug, Clone, Copy)]
struct Starting {
    id: RunId,
    /// The completion was dropped inside the start, so the runner kept no way to act for the run.
    dropped: bool,
    /// [`Completion::spawned`] was entered, whether or not its record was written.
    spawn_called: bool,
}

impl Starting {
    fn new(id: RunId) -> Self {
        Self {
            id,
            dropped: false,
            spawn_called: false,
        }
    }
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
    issuer: Arc<dyn Issuer>,
    grant_check: Arc<dyn GrantCheck>,
    processes: Arc<dyn Processes>,
    /// What [`Service::leftover_lines`] gives.
    leftover_lines: Vec<String>,
    /// The scheduler frees a leftover claim on its own once its plain proof holds.
    frees_leftovers: bool,
    /// The most bytes the output of a run no owner reads may hold before its holder is refused.
    output_max: u64,
    peer_uid: u32,
    status_every: Duration,
    /// The run the scheduler is admitting or handing to the runner, and what its completion saw
    /// meanwhile.
    starting: Mutex<Option<Starting>>,
    /// The operator job run whose start is under way: marked where its start checks the stop,
    /// cleared once its program's start or its end is recorded.
    job_starting: Mutex<Option<RunId>>,
    inner: Mutex<Inner>,
    /// Signalled on every submit and every run state change.
    changed: Condvar,
    stopping: AtomicBool,
    /// False once the scheduler has stopped while the service runs; it never comes back.
    scheduler_up: AtomicBool,
    /// Why the scheduler stopped; set once, under this lock, with its one audit line.
    scheduler_stop: Mutex<Option<String>>,
    audit: Audit,
}

struct Inner {
    store: Store,
    outbox: Outbox,
    queue: VecDeque<RunId>,
    /// Each queued run's request and what its submit check admitted. A restart cancels queued
    /// runs, so this lives in memory only.
    admitted: HashMap<RunId, Queued>,
    /// Why the queue's head last could not start.
    hold: Option<String>,
    /// The run and the hold reason the last `held` audit line named, so a head that a run on
    /// another build volume passed, which clears `hold` as it starts, is not audited again for
    /// the same hold. Cleared when any other run starts or leaves the queue, so a later hold of
    /// its own is audited.
    held_audited: Option<(RunId, String)>,
    /// The run the last move past a held head's build volume put at the head, whose start keeps
    /// `held_audited`.
    volume_passer: Option<RunId>,
    /// The cause the last `take-failed` audit line named, so a new cause under the one fixed
    /// hold is audited too.
    take_failed_cause: Option<String>,
    /// Bumped on every change to `queue` or `admitted`, so a head read with the lock let go is
    /// known stale when the lock comes back. A queued run's grant is not tracked here: the head
    /// read asks the grant check instead.
    generation: u64,
    /// Runs whose end the store could not record. Each client still hears its end, with the held
    /// capacity text while the run's record keeps its claim, and the run's meta, still live, comes
    /// back from the next start's recovery as a leftover with that claim.
    unrecorded: HashMap<RunId, Unrecorded>,
    waiters: usize,
    /// The waits whose end line is being sent, so a quit does not end the process over one.
    sending: usize,
    /// Whether the service serves, drains or forces its stop.
    quit: Quit,
    /// The broken notices files already reported to the audit log.
    broken_seen: HashSet<PathBuf>,
    /// The operator job that waits to start, runs, or whose hold is kept past its end; while it is
    /// set, no other job starts, and every session's admission is held as its form says.
    operator: Option<Active>,
    /// The operator job run whose thread in this service still owns its end: until its end is
    /// recorded and, for output a process of the job holds open, until that output's bound passes.
    job_thread: Option<RunId>,
    /// The one stop of the operator job run whose program this service runs, once spawned.
    job_control: Option<(RunId, Arc<JobControl>)>,
    /// The runs whose record may still hold a slot claim the scheduler could free on its own: a
    /// restart's ordinary leftovers and each run whose end kept its slot. Each tick reads only
    /// these, and a run leaves once it is freed or its record shows another kind.
    leftovers: BTreeSet<RunId>,
    /// The candidates whose check has already failed once, so the audit names a failure once per
    /// run, never once per tick. The value says whether a cause only the attested reconcile lifts
    /// was audited: such a cause gets its own line even after a wait was audited.
    leftover_erred: HashMap<RunId, bool>,
    /// The ordinary runs with a recorded spawn whose record still holds a slot claim and whose
    /// output no owner of this service reads: a restart's leftovers, whatever state they were left
    /// in, and each run whose end kept its slot. Each tick reads the size of their output files.
    /// It is rebuilt from the records and the files at each start, so the store keeps nothing of
    /// it.
    unowned: BTreeSet<RunId>,
    /// The runs of `unowned` whose output passed the bound: their holders' runs are refused until
    /// the run's claim is freed.
    over_bound: BTreeMap<RunId, OverBound>,
    /// The runs of `unowned` whose output size could not be read once, so the audit names a
    /// failure once per run.
    bound_erred: HashSet<RunId>,
    /// The ordinary runs whose cancel an operator's `stop-run` has asked the runner for, each
    /// with who asked as its intent line names them, so the same act again asks nothing more and
    /// the runner's SIGKILL for that cancel is audited as that operator's act. An entry goes when
    /// the sweep removes its run's record or its orphaned folder, so a run number used again
    /// never inherits it.
    run_stops: HashMap<RunId, Value>,
    /// The runs a restart left whose group an attested stop has sent its one SIGTERM while this
    /// service runs, so the same act again sends nothing. It lives in memory only, so after another
    /// restart the operator may send one again. An entry goes when the sweep removes its run's
    /// record or its orphaned folder, so a run number used again never inherits it.
    attested_stops: HashSet<RunId>,
    /// The episode in which every slot is lost, while it stands, so its audit line and console
    /// line come once.
    all_lost: Option<lost_slots::AllLost>,
    /// The stretch in which the slot claims cannot be read, while it stands, so its limit is
    /// counted from its first failed read and its lines come once.
    claims_unread: Option<lost_slots::Unread>,
    /// The unix second this service first counted each slot claim, so a claim whose record names
    /// an end in the future, or a clock stepped back, still reaches the waiting limit. It lives in
    /// memory only, so a restart counts again from its own first look.
    claims_seen: BTreeMap<RunId, u64>,
    /// The unix second this service first saw each standing lock folder that no live run or claim
    /// of its own holds, keyed by the folder and its exact line, or no line, so a folder whose
    /// holder file has no readable time still reaches the waiting limit. It lives in memory only;
    /// across a restart the holder file's own time carries the clock.
    others_seen: BTreeMap<lost_slots::FolderKey, u64>,
    /// The episode in which other holders' locks past the waiting limit, with the lost claims,
    /// hold every slot, while it stands, so its audit line and console line come once.
    others_lost: Option<lost_slots::OthersLost>,
    /// The ordinary runs handed to the runner whose end this service has not yet taken: a slot one
    /// of them holds frees by itself when it ends.
    live: BTreeSet<RunId>,
    /// The slot and exact lock line each run of `live` took at its admission, so an end whose
    /// record no longer reads still frees that slot on the runner's word. An entry goes at the
    /// run's end. It lives in memory only.
    live_claims: HashMap<RunId, LiveClaim>,
    /// Each run whose end kept its slot while its record was gone or could not be read, with what
    /// its live claim and its end said, so the tick and a reconcile free that slot on the proofs a
    /// readable record's kept claim needs. An entry goes when its slot is freed or its record
    /// reads again. It lives in memory only, so a restart has none.
    unparsed_kept: HashMap<RunId, KeptUnparsed>,
    /// The read end of the held pipe of each run whose recorded end keeps its claim for `no-eof`,
    /// as its runner handed it over, so the tick and a plain reconcile can read that pipe's end of
    /// file. One per such claim at most: an entry goes when its claim is freed, by any path, or at
    /// an end that keeps no such claim. It lives in memory only, so a restart has none.
    held_pipes: HashMap<RunId, super::command_runner::KeptPipe>,
    /// What the runner's reading found holding the output of each run that ended `no-eof`, as
    /// the run's `ended` line and the console's `held` list name it. An entry goes when the sweep
    /// removes its run's record or its orphaned folder. It lives in memory only.
    end_holders: HashMap<RunId, super::command_runner::HoldersRead>,
    /// Each stop of a live run that reached its cap of unread tries, with that count, as the
    /// console's `held` and the requester's `list` name it while the run lives. An entry goes
    /// when the sweep removes its run's record or its orphaned folder. It lives in memory only.
    unenforced: BTreeMap<RunId, Vec<(super::command_runner::Unenforced, u32)>>,
    /// What still keeps each live `playwright`, `knip` or `vitest` run's slot after its main
    /// program ended, as its runner last read it ([`Completion::settling`]), for the lane's `list`
    /// and `wait` and the console's `held`. An entry goes at the run's end. It lives in memory
    /// only.
    settling: BTreeMap<RunId, Settling>,
    /// The warnings each live run got ([`overdue`]), so each is said once while this service
    /// runs; the outbox keeps the notice once across restarts too. An entry goes at the run's end.
    warned: BTreeMap<RunId, BTreeSet<EventKind>>,
    /// The live runs the service stopped itself at `leftover_stop_secs`, so it asks once.
    leftover_stopped: BTreeSet<RunId>,
    /// The processes of live runs an operator's attested `stop-pid` asked the runner to stop, so
    /// the same act again asks nothing more. An entry goes at its run's end.
    pid_stops: BTreeSet<(RunId, i32)>,
}

/// The slot a live run took, the exact line its lock carries, the holder and key that name its
/// owned folders, and its child once the runner recorded it.
#[derive(Debug)]
struct LiveClaim {
    slot: PathBuf,
    line: String,
    holder: String,
    key: String,
    /// The child's pid, process group and start time, as its spawn record wrote them.
    child: Option<(i32, i32, u64)>,
    /// Whether its record marked it an operator job's run, or a run beside the slots.
    job: bool,
    beside: bool,
    /// Its weight ([`weight::weight_of`]), which the weight cap counts while it lives.
    weight: u32,
}

/// A run whose end kept its slot while its record was gone or could not be read: its live claim,
/// the state its end took, why the runner kept the slot, and the unix second of that end.
#[derive(Debug)]
struct KeptUnparsed {
    claim: LiveClaim,
    state: State,
    held: String,
    ended_at: u64,
}

impl KeptUnparsed {
    /// A record of run `id` built from what the service holds of it in memory: ended with its slot
    /// kept for its held reason and no proof recorded, so the proofs a readable record's kept claim
    /// needs read it unchanged. Fields the service does not hold are empty, and nothing writes it.
    fn meta(&self, id: RunId) -> Meta {
        let claim = &self.claim;
        let (child_pid, pgid, child_start_time) = match claim.child {
            Some((pid, pgid, start)) => (Some(pid), Some(pgid), Some(start)),
            None => (None, None, None),
        };
        Meta {
            id,
            holder: claim.holder.clone(),
            key: claim.key.clone(),
            session: None,
            grant: None,
            epoch: None,
            request_hash: String::new(),
            checkout: PathBuf::new(),
            argv: Vec::new(),
            env_keys: Vec::new(),
            state: self.state,
            reason: None,
            interrupted: None,
            submitted_at: self.ended_at,
            slot: Some(claim.slot.clone()),
            lock_line: Some(claim.line.clone()),
            lock_released_at: None,
            held: Some(self.held.clone()),
            evidence: None,
            child_pid,
            pgid,
            child_start_time,
            started_at: None,
            ended_at: Some(self.ended_at),
            code: None,
            acked: false,
            output_removed_at: None,
            texts: 0,
            beside: claim.beside,
            job: claim.job,
        }
    }
}

/// A run no owner reads whose output passed the bound: its holder, and the size first read past
/// the bound.
#[derive(Debug, Clone, PartialEq, Eq)]
struct OverBound {
    holder: String,
    size: u64,
}

/// An end its client hears though the store could not record it.
struct Unrecorded {
    state: State,
    code: Option<i32>,
    reason: Option<String>,
}

impl Unrecorded {
    /// The end its client hears; `meta` is the run's record as the store still holds it.
    fn reply(&self, meta: &Meta) -> Reply {
        Reply::End {
            id: meta.id,
            state: self.state,
            code: self.code,
            reason: self.reason.clone(),
            held: unrecorded_held(meta),
        }
    }

    /// The run's row for its requester: the end it heard, with the held capacity text while the
    /// run's record keeps its claim.
    fn row(&self, meta: &Meta, now: u64) -> RunRow {
        RunRow {
            state: self.state,
            code: self.code,
            held: unrecorded_held(meta),
            ..RunRow::of(meta, self.reason.clone(), now)
        }
    }
}

/// Whether a builder this service admitted in this process is live now: the one notion the weight cap
/// and the slots' hold at memory pressure warn both read, so a lock the service did not take (a
/// route-2 lock, a slot a restart left) never holds the queue by itself.
fn own_run_live(inner: &Inner) -> bool {
    inner
        .live_claims
        .values()
        .any(|claim| claim.weight != weight::LIGHT)
}

/// [`protocol::CAPACITY_HELD`] while a run whose end went unrecorded may still hold its slot: its
/// record shows an open claim, or names a slot with no recorded release. Its slot stays taken until
/// an operator check. A record that could not be read at the end, and reads again after the
/// runner's end freed the slot by the claim held in memory ([`Shared::unreadable_end_slot`]),
/// still shows its claim open, so this says held then too: a claim too many, never one too few.
fn unrecorded_held(meta: &Meta) -> Option<String> {
    let claim = meta.lock_open() || (meta.slot.is_some() && meta.lock_released_at.is_none());
    claim.then(|| protocol::CAPACITY_HELD.to_string())
}

impl Inner {
    /// What a live run's stops that reached their cap of unread tries say, joined, if it has any.
    fn unenforced_text(&self, id: RunId) -> Option<String> {
        let stops = self
            .unenforced
            .get(&id)
            .filter(|_| self.live.contains(&id))?;
        let texts: Vec<String> = stops
            .iter()
            .map(|&(stop, tries)| super::command_runner::unenforced_text(stop, tries))
            .collect();
        (!texts.is_empty()).then(|| texts.join("; "))
    }

    /// Whether a run of `holder` no owner reads has output past the bound.
    fn over_bound_holds(&self, holder: &str) -> bool {
        self.over_bound.values().any(|over| over.holder == holder)
    }

    /// Queues run `id` at the tail with what its submit admitted.
    fn enqueue(&mut self, id: RunId, queued: Queued) {
        self.admitted.insert(id, queued);
        self.queue.push_back(id);
        self.generation = self.generation.wrapping_add(1);
    }

    /// Takes the head out of the queue, with what its submit admitted, and returns its id.
    fn pop_head(&mut self) -> Option<RunId> {
        let id = self.queue.pop_front()?;
        self.admitted.remove(&id);
        self.left_queue(id);
        self.generation = self.generation.wrapping_add(1);
        Some(id)
    }

    fn light(&self, id: RunId) -> bool {
        self.admitted
            .get(&id)
            .is_some_and(|q| q.weight == weight::LIGHT)
    }

    /// Queue promotions may pass other holders but never an earlier key of the same holder.
    fn predecessor(&self, id: RunId) -> Option<RunId> {
        let holder = &self.admitted.get(&id)?.request.holder;
        self.queue
            .iter()
            .take_while(|&&other| other != id)
            .copied()
            .filter(|other| {
                self.admitted
                    .get(other)
                    .is_some_and(|q| q.request.holder == *holder)
            })
            .last()
            .or_else(|| {
                self.live_claims
                    .iter()
                    .find_map(|(&other, claim)| (claim.holder == *holder).then_some(other))
            })
    }

    fn promote(&mut self, at: usize) {
        if at != 0
            && let Some(id) = self.queue.remove(at)
        {
            self.queue.push_front(id);
            self.hold = None;
            self.generation = self.generation.wrapping_add(1);
        }
    }

    /// Moves the first queued run that is no run on a Tauri crate to the head, ahead of the Tauri
    /// runs before it. False when every queued run is one. The generation moves, so a head read
    /// under way starts nothing.
    fn promote_past_tauri(&mut self) -> bool {
        let tauri = |id: &RunId| self.admitted.get(id).is_some_and(|q| q.admitted.tauri);
        let Some(at) = self
            .queue
            .iter()
            .position(|id| !tauri(id) && !self.light(*id) && self.predecessor(*id).is_none())
        else {
            return false;
        };
        if at == 0 {
            return false;
        }
        self.promote(at);
        true
    }

    /// Takes run `id` out of the queue wherever it stands, with what its submit admitted. False
    /// when it is not queued. The generation moves, so a head read under way for it starts
    /// nothing.
    fn remove_queued(&mut self, id: RunId) -> bool {
        let Some(at) = self.queue.iter().position(|queued| *queued == id) else {
            return false;
        };
        self.queue.remove(at);
        self.admitted.remove(&id);
        self.left_queue(id);
        self.generation = self.generation.wrapping_add(1);
        true
    }

    /// Forgets the last `held` audit line as run `id` starts or leaves the queue, unless `id` is
    /// the run moved past that line's head for its build volume.
    fn left_queue(&mut self, id: RunId) {
        let passer = self.volume_passer == Some(id);
        if passer {
            self.volume_passer = None;
        }
        if !passer || self.held_audited.as_ref().is_some_and(|(at, _)| *at == id) {
            self.held_audited = None;
        }
    }
}

/// A queued run's request and the principal that submitted it, kept for its dispatch recheck,
/// and what its submit check admitted.
#[derive(Clone, PartialEq, Eq)]
struct Queued {
    request: Request,
    weight: u32,
    principal: Principal,
    admitted: Admitted,
}

/// The queue's head as the scheduler took it to read its facts with the lock let go: its id, its
/// queued entry, and the queue's generation then.
struct HeadRead {
    id: RunId,
    queued: Queued,
    generation: u64,
}

/// What the queue's head comes to before its facts are read.
enum Head {
    /// Read the head's facts, then try its admission.
    Read(Box<HeadRead>),
    /// Nothing starts now.
    Idle,
    /// The head left the queue; the next one may start.
    Next,
}

/// What a failed admission may hold.
enum Claim {
    /// No lock of the run's was taken.
    Nothing,
    /// A slot take failed, so a lock of the run's may be left in place: at `slot` when the take
    /// knows which, with the take's error.
    Unknown { slot: Option<PathBuf>, why: String },
    /// The slot and the lock line the take returned.
    Taken(PathBuf, String),
}

/// What one try at the queue's head came to.
enum Admission {
    Start(Box<(StartRun, Completion)>),
    /// Nothing starts now.
    Idle,
    /// The head left the queue; the next one may start.
    Next,
}

/// One served connection. Its writer is the socket; tests put a writer of their own there to
/// make a reply's send fail on purpose.
struct Conn {
    out: Box<dyn Write + Send>,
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

    /// Marks the scheduler stopped, with why, and ends every queued run and an operator job that
    /// waits to start, since nothing will start them. Only the first call counts and audits.
    /// Called under the service's lock, so no submit checks the scheduler between the stop and the
    /// queue's end.
    fn scheduler_stopped(&self, inner: &mut Inner, why: String) {
        {
            let mut stop = self
                .scheduler_stop
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if stop.is_some() {
                return;
            }
            self.audit.write(
                "scheduler-stopped",
                json!({ "reason": cut_to(&why, AUDIT_DETAIL_MAX) }),
            );
            *stop = Some(why.clone());
            self.scheduler_up.store(false, Ordering::SeqCst);
        }
        let reason = format!("{SCHEDULER_DOWN}: {why}");
        inner.hold = None;
        while let Some(id) = inner.pop_head() {
            let held = admitting_claim(inner, id, "the scheduler stopped");
            self.cancel_queued(inner, id, &reason, held);
        }
        if let Some(id) = operator::pending_job(inner) {
            self.cancel_pending(inner, id, &reason, "scheduler-stopped");
        }
        self.changed.notify_all();
    }

    /// Why no run will start, when the scheduler has stopped.
    fn scheduler_down(&self) -> Option<String> {
        if self.scheduler_up.load(Ordering::SeqCst) {
            return None;
        }
        let stop = self
            .scheduler_stop
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        Some(match stop.as_deref() {
            Some(why) => format!("{SCHEDULER_DOWN}: {why}"),
            None => SCHEDULER_DOWN.to_string(),
        })
    }

    /// Whether the slots count every slot busy, apart from any volume's hold; a count that
    /// panics reads as not busy, and the hold check reports that panic.
    pub(super) fn slots_all_busy(&self) -> bool {
        panic::catch_unwind(AssertUnwindSafe(|| self.slots.every_slot_busy())).unwrap_or(false)
    }

    /// Whether `hold` leaves every slot busy: it says so itself, or it is a build volume's floor,
    /// which the slots read before their count, and the count apart from it is full. Any other
    /// hold, such as the gate's marker, says nothing of the slots beneath it.
    pub(super) fn busy_under(&self, hold: &Hold) -> bool {
        lock_slots::is_all_busy(hold) || (lock_slots::is_below_floor(hold) && self.slots_all_busy())
    }

    /// Whether the slots' hold on `disk` leaves every slot busy, as [`Shared::busy_under`]
    /// reads it; a hold check that panics reads as not busy, and the head's own check reports it.
    pub(super) fn slots_busy(&self) -> bool {
        match panic::catch_unwind(AssertUnwindSafe(|| self.slots.hold())) {
            Ok(Some(hold)) => self.busy_under(&hold),
            _ => false,
        }
    }

    /// What holds a run on each build volume, for a list with no run queued: each distinct
    /// reason once, in the config's order, so a volume under its floor is named while another has
    /// room. The first goes through [`Shared::with_slots_wait`]; a hold check that fails gives its
    /// error alone.
    fn volumes_hold(&self, inner: &mut Inner) -> Option<String> {
        let mut holds: Vec<Hold> = Vec::new();
        let own_live = own_run_live(inner);
        for volume in self.config.build_volumes() {
            match self.slots_hold_on(volume, own_live) {
                Ok(Some(hold)) if !holds.iter().any(|seen| seen.reason == hold.reason) => {
                    holds.push(hold);
                }
                Ok(_) => {}
                Err(why) => return Some(why),
            }
        }
        let mut holds = holds.into_iter();
        let first = self.with_slots_wait(inner, holds.next()?).reason;
        Some(holds.fold(first, |shown, hold| format!("{shown}; {}", hold.reason)))
    }

    /// The slots' hold check for a run whose own build folder lies on `volume`, with
    /// `own_live` as [`own_run_live`] reads it, and a panic turned into an error.
    fn slots_hold_on(
        &self,
        volume: &Path,
        own_live: bool,
    ) -> std::result::Result<Option<Hold>, String> {
        panic::catch_unwind(AssertUnwindSafe(|| self.slots.hold_on(volume, own_live)))
            .map_err(|_| "the slots' hold check panicked".to_string())
    }

    /// The hold on queued run `id` while the live runs' weight and its own pass the config's
    /// `max_weight`, with [`WEIGHT_FULL`]; a live count that cannot be read holds too, with
    /// [`WEIGHT_UNCOUNTED`], so doubt never admits a run. A run the queue no longer holds weighs
    /// [`weight::HEAVY`]. The detail is `weight=<live>/<cap> run=<its own>`. Only new admissions
    /// wait. A count that panics is an error, as the slots' hold check's is. With no run of this
    /// service live the cap holds nothing: no end of ours would ever lift it, and the slots' own
    /// count (`max_runs`) still counts every other lock.
    fn weight_hold(&self, inner: &Inner, id: RunId) -> std::result::Result<Option<Hold>, String> {
        if !own_run_live(inner) {
            return Ok(None);
        }
        let run = inner
            .admitted
            .get(&id)
            .map_or(weight::HEAVY, |queued| queued.weight);
        let cap = self.config.max_weight;
        let live = panic::catch_unwind(AssertUnwindSafe(|| self.live_weight(inner)))
            .map_err(|_| "the slots' live count panicked".to_string())?;
        Ok(match live {
            Ok(live) if live.saturating_add(run) <= cap => None,
            Ok(live) => Some(Hold::with_detail(
                WEIGHT_FULL,
                format!("weight={live}/{cap} run={run}"),
            )),
            Err(e) => Some(Hold::with_detail(
                WEIGHT_UNCOUNTED,
                format!("the live runs cannot be counted: {e}"),
            )),
        })
    }

    /// The weight the live runs hold now ([`weight::live_weight`]): each run this service admitted
    /// and still holds weighs its own, and each other lock folder the slots count (a route-2 lock,
    /// a slot a restart or a kept end left) weighs [`weight::FOREIGN`]. Slots that do not count
    /// give the live runs' own alone.
    fn live_weight(&self, inner: &Inner) -> std::result::Result<u32, String> {
        let own: Vec<u32> = inner
            .live_claims
            .values()
            .filter(|claim| claim.weight != weight::LIGHT)
            .map(|claim| claim.weight)
            .collect();
        let counted = match self.slots.live() {
            None => u32::try_from(own.len()).unwrap_or(u32::MAX),
            Some(read) => read?,
        };
        Ok(weight::live_weight(&own, counted))
    }

    /// The build volume queued run `id`'s own build folder lies on, as its submit check found
    /// it; the config's `disk` for a run the queue no longer holds.
    fn run_volume(&self, inner: &Inner, id: RunId) -> PathBuf {
        inner.admitted.get(&id).map_or_else(
            || self.config.disk.clone(),
            |q| q.admitted.build_volume.clone(),
        )
    }

    /// Moves to the head the first queued run behind it that builds on another build volume
    /// than `held`, the head's, and that neither the slots' hold on its own volume nor the
    /// gate's job for a Tauri run keeps waiting now: a volume other than `disk` under the floor,
    /// or not mounted, holds only the runs on it, while `disk` under it holds every run. False when no run qualifies, so a hold every run shares moves
    /// nothing. Each volume's hold is read once. The generation moves, so a head read under way
    /// starts nothing. A hold check that panics moves nothing; the head's own check reports it.
    fn promote_past_volume(&self, inner: &mut Inner, held: &Path) -> bool {
        if self.config.build_volumes().len() < 2 {
            return false;
        }
        let own_live = own_run_live(inner);
        let mut open: BTreeMap<PathBuf, bool> = BTreeMap::new();
        let mut found = None;
        for (at, id) in inner.queue.iter().enumerate().skip(1) {
            let volume = self.run_volume(inner, *id);
            if inner.light(*id)
                || inner.predecessor(*id).is_some()
                || volume == held
                || self.tauri_hold(inner, *id).is_some()
            {
                continue;
            }
            let free = *open
                .entry(volume)
                .or_insert_with_key(|v| matches!(self.slots_hold_on(v, own_live), Ok(None)));
            if free {
                found = Some(at);
                break;
            }
        }
        let Some(id) = found.and_then(|at| inner.queue.remove(at)) else {
            return false;
        };
        inner.queue.push_front(id);
        inner.volume_passer = Some(id);
        inner.generation = inner.generation.wrapping_add(1);
        true
    }

    /// The session and holder `credential` was issued to, when the issuer accepts it and
    /// `holder`, if the request names one, is that holder. Otherwise the denial to send.
    fn authorize(
        &self,
        op: &str,
        credential: &Credential,
        holder: Option<&str>,
        conn: &Conn,
    ) -> std::result::Result<Principal, Reply> {
        let fields = json!({ "op": op, "peer_uid": conn.peer_uid, "peer_pid": conn.peer_pid });
        let principal = match self.issuer.verify(credential) {
            Ok(principal) => principal,
            // The issuer's own words may name its internals, so only the audit keeps them.
            Err(refused) => {
                let detail = cut_to(&refused.0, AUDIT_DETAIL_MAX);
                self.audit.write(
                    "identity-refused",
                    with(
                        &fields,
                        json!({ "reason": CREDENTIAL_REFUSED, "detail": detail }),
                    ),
                );
                return Err(Reply::Denied {
                    reason: CREDENTIAL_REFUSED.into(),
                });
            }
        };
        if let Some(holder) = holder
            && holder != principal.holder
        {
            let reason = format!(
                "holder {} is not the credential's holder {}",
                echo(holder),
                echo(&principal.holder)
            );
            let audited = cut_to(&reason, AUDIT_DETAIL_MAX);
            self.audit.write(
                "identity-refused",
                with(
                    &fields,
                    json!({ "reason": audited, "session": principal.session_id }),
                ),
            );
            return Err(Reply::Denied { reason });
        }
        Ok(principal)
    }

    /// Who `from` is: the lane its checkout proves ([`Shared::lane`]), with no grant, or the
    /// operator its credential names ([`Shared::authorize`]). Otherwise the denial to send.
    fn authorize_from(
        &self,
        op: &str,
        from: &Requester,
        conn: &Conn,
    ) -> std::result::Result<Principal, Reply> {
        match from {
            Requester::Credential(credential) => self.authorize(op, credential, None, conn),
            Requester::Checkout(checkout) => {
                let fields = json!({
                    "op": op,
                    "checkout": checkout.to_string_lossy(),
                    "peer_uid": conn.peer_uid,
                    "peer_pid": conn.peer_pid,
                });
                self.lane(checkout)
                    .map(lane_principal)
                    .map_err(|denied| self.deny_with(&fields, denied))
            }
        }
    }

    /// The lane `checkout` names, by its folder name, once the facts reader proves it is a worktree
    /// git lists for this repository ([`request::lane_of`]). The read runs with the lock let go. The
    /// probe asks for no run: it carries no argv and no env. The reader still reads the checkout's
    /// run inputs, such as its cargo config, but only a failed read of who the checkout is changes
    /// the answer ([`Facts::identity_unreadable`](request::Facts::identity_unreadable)).
    fn lane(&self, checkout: &Path) -> std::result::Result<String, Denied> {
        let probe = Request::lane_probe(checkout);
        let facts = self.read_facts(&probe).map_err(Denied::new)?;
        request::lane_of(&self.config, checkout, &facts)
    }

    /// `authorize_from` again, for a reply sent long after the request. A lane's checkout is the
    /// same one the request named, so it is not read again: a run that goes on is not cut off by a
    /// passing failure of that read. An operator's credential must still be accepted, and still
    /// name the same session and a grant of the same authority.
    fn reauthorize(
        &self,
        op: &str,
        from: &Requester,
        principal: &Principal,
        conn: &Conn,
    ) -> std::result::Result<(), Reply> {
        let Requester::Credential(credential) = from else {
            return Ok(());
        };
        let now = self.authorize(op, credential, Some(principal.holder.as_str()), conn)?;
        if now.session_id != principal.session_id {
            let reason = "the credential now names another session".to_string();
            self.audit.write(
                "identity-refused",
                json!({ "op": op, "reason": reason, "session": principal.session_id }),
            );
            return Err(Reply::Denied { reason });
        }
        if !grants_match(now.grant.as_ref(), principal.grant.as_ref()) {
            let reason = "the credential now names another grant".to_string();
            self.audit.write(
                "identity-refused",
                json!({ "op": op, "reason": reason, "session": principal.session_id }),
            );
            return Err(Reply::Denied { reason });
        }
        Ok(())
    }

    /// Run `id`'s meta when `principal`'s session submitted it under a grant of the same
    /// authority; otherwise the reply to send. A missing run, another session's run and a run
    /// submitted under another grant get the same denial.
    fn run_of(
        &self,
        inner: &Inner,
        op: &str,
        id: RunId,
        principal: &Principal,
    ) -> std::result::Result<Meta, Reply> {
        let meta = match inner.store.meta(id) {
            Ok(meta) => meta.filter(|meta| owns(principal, meta)),
            Err(e) => return Err(self.error_reply(op, &e)),
        };
        meta.ok_or_else(|| {
            self.audit.write(
                "access-denied",
                json!({
                    "op": op,
                    "id": id.to_string(),
                    "session": principal.session_id,
                    "reason": NO_SUCH_RUN,
                }),
            );
            Reply::Denied {
                reason: NO_SUCH_RUN.into(),
            }
        })
    }

    fn submit(&self, request: &Request, conn: &Conn) -> Result<Reply> {
        // The lane is proven before the key lookup, so a path that only looks like a lane's never
        // gets that lane's run back. Its holder is the proven folder name, never the client's.
        let principal = match self.authorize_from(
            "submit",
            &Requester::Checkout(request.checkout.clone()),
            conn,
        ) {
            Ok(principal) => principal,
            Err(reply) => return Ok(reply),
        };
        let request = &Request {
            holder: principal.holder.clone(),
            ..request.clone()
        };
        let env_keys: Vec<&String> = request.env.keys().collect();
        let fields = json!({
            "holder": request.holder,
            "session": principal.session_id,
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
                    "holder {} is not 1 to 64 of [A-Za-z0-9._-] starting with no '-'",
                    echo(&request.holder)
                ),
            ));
        }
        if !valid_key(&request.key) {
            return Ok(self.deny(
                &fields,
                format!(
                    "key {} is not 1 to 128 of [A-Za-z0-9._-]",
                    echo(&request.key)
                ),
            ));
        }
        let hash = request_hash(request);
        // The key lookup runs before any check, so a reconnecting client gets its own run back.
        if let Some(reply) = self.dedup(&self.lock(), request, &principal, &hash, &fields)? {
            return Ok(reply);
        }
        // Read outside the lock: it may list worktrees.
        let facts = self.facts.read(&self.config, request);
        let admitted = match request::check(&self.config, request, &facts) {
            Ok(admitted) => admitted,
            Err(denied) => return Ok(self.deny_with(&fields, denied)),
        };
        let mut inner = self.lock();
        if let Some(reply) = self.dedup(&inner, request, &principal, &hash, &fields)? {
            return Ok(reply);
        }
        // Checked under the lock, where every stop happens, so no run queues behind a stopped
        // scheduler; after the key lookup, so a reconnecting client still gets its own run back.
        if let Some(down) = self.scheduler_down() {
            return Ok(self.deny(&fields, down));
        }
        // Under the same lock the drain begins under, so no run queues behind it.
        if !inner.quit.serving() {
            return Ok(self.deny(&fields, QUIT_DRAINING.into()));
        }
        // Before the run lookup, which reads every record too, so claims unread past their limit
        // deny with the fixed text rather than the store's error.
        if self.claims_unread_refused(&mut inner) {
            return Ok(self.deny(&fields, lost_slots::CLAIMS_UNREAD.into()));
        }
        // Only this scheduler's queued and live runs can safely have successors.
        let runs = inner.store.read_runs_owned()?;
        if runs.unreadable.iter().any(|bad| {
            bad.owner
                .as_ref()
                .is_some_and(|(owner, _)| owner == &request.holder)
                && !inner.unrecorded.contains_key(&bad.id)
        }) {
            return Ok(self.deny(
                &fields,
                format!(
                    "holder {} has a run whose record does not parse, so it may still be live; \
                 one at a time until an operator repairs or removes that record",
                    echo(&request.holder)
                ),
            ));
        }
        if runs.metas.iter().any(|m| {
            m.holder == request.holder
                && !m.state.is_finished()
                && !inner.unrecorded.contains_key(&m.id)
                && !inner.admitted.contains_key(&m.id)
                && !inner.live_claims.contains_key(&m.id)
        }) {
            return Ok(self.deny(
                &fields,
                "a run outside this scheduler may still be live for this holder".into(),
            ));
        }
        if inner
            .admitted
            .values()
            .filter(|q| q.request.holder == request.holder)
            .count()
            >= MAX_WAITING
        {
            return Ok(self.deny(
                &fields,
                format!(
                    "holder {} has reached the limit of {MAX_WAITING} waiting runs",
                    echo(&request.holder)
                ),
            ));
        }
        if inner.over_bound_holds(&request.holder) {
            return Ok(self.deny(&fields, OVER_BOUND.into()));
        }
        let weight = weight::weight_of(&request.argv);
        let (refusal, searched) = if weight == weight::LIGHT {
            self.light_refusal(&mut inner, unix_now())
        } else {
            self.slots_refusal(&mut inner)
        };
        if let Some(reason) = refusal {
            return Ok(self.deny(&fields, reason.into()));
        }
        let now = unix_now();
        let spec = RunSpec::from_request(
            request,
            principal.session_id.as_str(),
            principal.grant.clone(),
            hash,
        );
        // A lock with this service's id written since the start names a number the start did not
        // pass over; a new run given it would share that number, so the take passes over every
        // number such a lock names now. The search the refusal's read of the claims made serves;
        // only when the claims were not read does this search the slot locks itself.
        let named = searched
            .unwrap_or_else(|| lost_slots::lock_names(&*self.slots))
            .own_runs(inner.store.service_id());
        let id = match inner.store.submit_past(&spec, now, &named) {
            Ok(Submitted::New(id)) => id,
            Ok(Submitted::Existing { id, state, .. }) => {
                if let Err(reply) = self.run_of(&inner, "submit", id, &principal) {
                    return Ok(reply);
                }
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
            Err(SubmitError::Invalid(why)) => {
                return Ok(self.deny(&fields, why));
            }
            Err(SubmitError::Numbering(why)) => {
                let denied = Denied {
                    reason: NUMBERING_DENIED.into(),
                    detail: Some(why),
                };
                return Ok(self.deny_with(&fields, denied));
            }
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
                json!({
                    "id": id.to_string(),
                    "kind": "submitted",
                    "error": cut_to(&format!("{e:#}"), AUDIT_DETAIL_MAX),
                }),
            );
        }
        inner.enqueue(
            id,
            Queued {
                request: request.clone(),
                weight,
                principal: principal.clone(),
                admitted,
            },
        );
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

    /// The reply for a holder and key seen before: the same run to the session that submitted it
    /// under a grant of the same authority, or a denial for another session, a retired grant or a
    /// changed request. A grant is retired when the session that submitted the run under it now
    /// presents a grant of another authority; that denial is a fixed text, and its audit line
    /// keeps both grants.
    fn dedup(
        &self,
        inner: &Inner,
        request: &Request,
        principal: &Principal,
        hash: &str,
        fields: &Value,
    ) -> Result<Option<Reply>> {
        let Some(record) = inner.store.key_record(&request.holder, &request.key)? else {
            return Ok(None);
        };
        // A run whose meta is gone has no session to match, so its key is no one's. A set-aside
        // run's state is unknown, so its key makes no second run.
        let meta = match inner.store.meta(record.id) {
            Ok(meta) => meta,
            Err(e) => {
                let denied = Denied {
                    reason: format!("key {} {SET_ASIDE_KEY}", echo(&request.key)),
                    detail: Some(format!("{e:#}")),
                };
                return Ok(Some(self.deny_with(fields, denied)));
            }
        };
        if let Some(meta) = &meta
            && meta.submitted_by(&principal.session_id)
            && let (Some(stored), Some(presented)) = (&meta.grant, &principal.grant)
            && !stored.same_authority(presented)
        {
            let detail = json!({
                "id": record.id.to_string(),
                "stored": stored,
                "presented": presented,
            });
            let denied = Denied {
                reason: RETIRED_GRANT.into(),
                detail: Some(detail.to_string()),
            };
            return Ok(Some(self.deny_with(fields, denied)));
        }
        let Some(meta) = meta.filter(|meta| owns(principal, meta)) else {
            return Ok(Some(self.deny(
                fields,
                format!(
                    "key {} names a run this session did not submit; use another key",
                    echo(&request.key)
                ),
            )));
        };
        if record.request_hash != hash {
            return Ok(Some(
                self.deny(fields, "key reused with a different request".into()),
            ));
        }
        let state = meta.state;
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

    /// The error reply for `op`: the requester hears [`SERVICE_ERROR`], and the audit log keeps
    /// the error, which may name the service's own paths.
    fn error_reply(&self, op: &str, e: &anyhow::Error) -> Reply {
        self.audit.write(
            "service-error",
            json!({ "op": op, "error": cut_to(&format!("{e:#}"), AUDIT_DETAIL_MAX) }),
        );
        Reply::Error {
            message: SERVICE_ERROR.into(),
        }
    }

    fn deny(&self, fields: &Value, reason: String) -> Reply {
        self.deny_with(fields, Denied::new(reason))
    }

    /// Audits `denied` with its operator-only detail and replies with its reason alone. The
    /// reason is cut to [`AUDIT_DETAIL_MAX`] for both, so the reply stays inside the protocol's
    /// line bound whatever the reason quotes.
    fn deny_with(&self, fields: &Value, denied: Denied) -> Reply {
        let Denied { reason, detail } = denied;
        let reason = cut_to(&reason, AUDIT_DETAIL_MAX);
        self.audit.write(
            "denied",
            with_detail(with(fields, json!({ "reason": reason })), detail),
        );
        Reply::Denied { reason }
    }

    /// Admits the queue's head when nothing holds it and a slot is free. Returns the run to hand
    /// to the runner, which the caller does outside the lock. A head that cannot be admitted and
    /// never will (its request lost, its admission failed part way) leaves the queue, so the runs
    /// behind it go on. The head's facts are read with the lock let go, so a slow checkout read
    /// stalls no other session's calls, only admission; the lock comes back before anything of the
    /// admission happens.
    fn admit_head<'a>(
        self: &'a Arc<Self>,
        mut inner: MutexGuard<'a, Inner>,
    ) -> (MutexGuard<'a, Inner>, Option<(StartRun, Completion)>) {
        loop {
            let read = match self.head_to_read(&mut inner) {
                Head::Read(read) => *read,
                Head::Idle => return (inner, None),
                Head::Next => continue,
            };
            drop(inner);
            // The grant is asked after the facts read, which may be slow, so no slow read
            // stands between its answer and the start: only the store writes, the take and the
            // spawn do.
            let facts = self.read_facts(&read.queued.request).map_err(Denied::new);
            let checked = self.check_grant(&read.queued.principal).and(facts);
            inner = self.lock();
            match self.try_admit(&mut inner, read, checked) {
                Admission::Start(start) => return (inner, Some(*start)),
                Admission::Idle => {
                    self.unmark_start();
                    return (inner, None);
                }
                Admission::Next => self.unmark_start(),
            }
        }
    }

    /// Clears the in-flight mark [`Shared::try_admit`] sets, for a try that started nothing.
    fn unmark_start(&self) {
        *self.starting.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// The head and what its facts read needs, when nothing holds it and its request is kept.
    fn head_to_read(&self, inner: &mut Inner) -> Head {
        self.head_to_read_at(inner, unix_now())
    }

    /// [`Shared::head_to_read`] at unix second `now`, which every waiting limit of the head look is
    /// measured on, so a test drives the head look at a moment and sleeps for none.
    fn head_to_read_at(&self, inner: &mut Inner, now: u64) -> Head {
        // An available light slot can pass a held heavy head. A full light pool cannot
        // stop a builder, and neither path can jump a key of the same holder.
        let mut busy: HashSet<&str> = inner
            .live_claims
            .values()
            .map(|c| c.holder.as_str())
            .collect();
        let mut heavy = None;
        let mut light = None;
        let mut blocked_light = None;
        for (at, &id) in inner.queue.iter().enumerate() {
            if inner
                .admitted
                .get(&id)
                .is_some_and(|q| !busy.insert(&q.request.holder))
            {
                continue;
            }
            if !inner.light(id) {
                heavy.get_or_insert(at);
            } else if self.tauri_hold(inner, id).is_none()
                && self.slots.light_hold(&self.run_volume(inner, id)).is_none()
            {
                light = Some(at);
                break;
            } else {
                blocked_light.get_or_insert(at);
            }
        }
        // A heavy hold must not hide the terminal answer for lost light capacity.
        let light_refusal = if light.is_none() && blocked_light.is_some() {
            self.light_refusal(inner, now).0
        } else {
            None
        };
        if light_refusal.is_some() {
            light = blocked_light;
        }
        let Some(at) = light.or(heavy).or(blocked_light) else {
            inner.hold = None;
            return Head::Idle;
        };
        inner.promote(at);
        let id = inner.queue[0];
        // Before any hold, so a run queued before its holder's earlier output passed the bound
        // ends at once: it neither waits behind a hold nor starts. Only the scheduler's own tick
        // sets the bound, so nothing changes it before this head's admission.
        let over = inner
            .admitted
            .get(&id)
            .is_some_and(|queued| inner.over_bound_holds(&queued.request.holder));
        if over {
            inner.pop_head();
            self.audit.write(
                "dispatch-refused",
                json!({ "id": id.to_string(), "reason": OVER_BOUND }),
            );
            self.cancel_queued(inner, id, OVER_BOUND, None);
            return Head::Next;
        }
        // Before any hold too: no hold lifts while every slot is lost, while other holders' locks
        // past the limit fill the rest, or while claims unread past their limit leave every slot
        // busy, so the run ends now rather than wait without end.
        let refusal = if inner.light(id) {
            light_refusal
        } else {
            self.still_refused_at(inner, now)
        };
        if let Some(reason) = refusal {
            inner.pop_head();
            self.audit.write(
                "dispatch-refused",
                json!({ "id": id.to_string(), "reason": reason }),
            );
            self.cancel_queued(inner, id, reason, None);
            return Head::Next;
        }
        if self.head_held_at(inner, id, now) {
            // A run on another build volume moved ahead of a head its own volume holds.
            if inner.queue.front() != Some(&id) {
                return Head::Next;
            }
            // Only the gate's job holds a Tauri run alone, so a run behind it that is no Tauri
            // run goes first rather than wait the whole job out.
            let tauri = inner.hold.as_deref() == Some(super::operator_job::TAURI_WAITS_FOR_GATE);
            if tauri && inner.promote_past_tauri() {
                return Head::Next;
            }
            return Head::Idle;
        }
        let Some(queued) = inner.admitted.get(&id).cloned() else {
            inner.pop_head();
            self.cancel_queued(inner, id, LOST_START, None);
            return Head::Next;
        };
        Head::Read(Box::new(HeadRead {
            id,
            queued,
            generation: inner.generation,
        }))
    }

    /// Whether an operator job, the gate's job for a Tauri run, a beside job's run limit, the
    /// slots' hold or the weight cap ([`Shared::weight_held_at`]) keeps head `id` waiting. The
    /// job's hold is asked first, so its text is the one shown when both hold; the run limit's
    /// text is shown over the slots' unless every slot is busy, and either goes through
    /// [`Shared::with_slots_wait_at`]. The weight cap is asked last. A hold check that panics
    /// stops the scheduler, which holds the head too.
    fn head_held(&self, inner: &mut Inner, id: RunId) -> bool {
        self.head_held_at(inner, id, unix_now())
    }

    /// [`Shared::head_held`] at unix second `now`, which the slots' wait is measured on.
    fn head_held_at(&self, inner: &mut Inner, id: RunId, now: u64) -> bool {
        if let Some(hold) = self.operator_hold(inner) {
            self.set_hold(inner, id, hold);
            return true;
        }
        if let Some(hold) = self.tauri_hold(inner, id) {
            self.set_hold(inner, id, hold);
            return true;
        }
        match self.beside_hold(inner) {
            Ok(Some(hold)) => {
                // Every slot busy keeps the slots' own hold, so lost slots and other holders'
                // locks past the waiting limit are judged as they are with no job live.
                let volume = self.run_volume(inner, id);
                let hold = match self.slots_hold_on(&volume, own_run_live(inner)) {
                    Ok(Some(slots)) if lock_slots::is_all_busy(&slots) => slots,
                    Ok(_) => hold,
                    Err(why) => {
                        self.scheduler_stopped(inner, why);
                        return true;
                    }
                };
                let hold = self.with_slots_wait_at(inner, hold, now);
                self.set_hold(inner, id, hold);
                return true;
            }
            Ok(None) => {}
            Err(why) => {
                self.scheduler_stopped(inner, why);
                return true;
            }
        }
        if inner.light(id) {
            if let Some(hold) = self.slots.light_hold(&self.run_volume(inner, id)) {
                self.set_hold(inner, id, hold);
                return true;
            }
            return false;
        }
        let volume = self.run_volume(inner, id);
        match self.slots_hold_on(&volume, own_run_live(inner)) {
            Ok(Some(hold)) => {
                // The caller sees the head moved and reads the new one.
                if self.promote_past_volume(inner, &volume) {
                    return true;
                }
                let hold = self.with_slots_wait_at(inner, hold, now);
                self.set_hold(inner, id, hold);
                true
            }
            Ok(None) => self.weight_held_at(inner, id, now),
            Err(why) => {
                self.scheduler_stopped(inner, why);
                true
            }
        }
    }

    /// Whether the weight cap ([`Shared::weight_hold`]) keeps head `id` waiting, asked last, so
    /// every other hold's text, and the lost slots and other holders' locks judged under it, come
    /// first. It never moves a smaller build ahead of a larger one.
    fn weight_held_at(&self, inner: &mut Inner, id: RunId, now: u64) -> bool {
        match self.weight_hold(inner, id) {
            Ok(Some(hold)) => {
                let hold = self.with_slots_wait_at(inner, hold, now);
                self.set_hold(inner, id, hold);
                true
            }
            Ok(None) => false,
            Err(why) => {
                self.scheduler_stopped(inner, why);
                true
            }
        }
    }

    /// One try at the head, with what the head read found (its grant check, then its facts):
    /// admitting is recorded before the slot is taken, the slot and its lock line after, then
    /// spawning. A read the queue changed under is stale and starts nothing, writes nothing and
    /// audits nothing, so the caller reads again for the head as it is now. A failed write, a
    /// refused take or a take that may have left a lock ends the head's admission at once, so a
    /// failure is audited once and never blocks the runs behind it. A take that failed for a cause
    /// outside the run and left nothing holds the head with that reason instead, so one lasting
    /// cause ends no run. A claim the run may hold is kept: never freed here, so no lock is
    /// released twice or left unaccounted for.
    fn try_admit(
        self: &Arc<Self>,
        inner: &mut Inner,
        read: HeadRead,
        checked: std::result::Result<Facts, Denied>,
    ) -> Admission {
        let HeadRead {
            id,
            queued,
            generation,
        } = read;
        if !inner.quit.serving() {
            return Admission::Idle;
        }
        {
            // One step under the start mark's lock: a stop that sets the flag unlocked and then
            // reads the mark either finds this run marked or was seen by this check.
            let mut starting = self.starting.lock().unwrap_or_else(|e| e.into_inner());
            if self.stopping.load(Ordering::SeqCst) || !self.scheduler_up.load(Ordering::SeqCst) {
                return Admission::Idle;
            }
            // The caller clears it after a try that starts nothing.
            *starting = Some(Starting::new(id));
        }
        let current = inner.generation == generation
            && inner.queue.front() == Some(&id)
            && inner.admitted.get(&id) == Some(&queued);
        if !current {
            return Admission::Next;
        }
        if self.head_held(inner, id) {
            // A run on another build volume moved ahead of a head its own volume holds.
            if inner.queue.front() != Some(&id) {
                return Admission::Next;
            }
            return Admission::Idle;
        }
        // Before the admitting write and the take, so a refused run holds no claim.
        if let Err(Denied { reason, detail }) = self.recheck(&queued, checked) {
            inner.pop_head();
            self.audit.write(
                "dispatch-refused",
                with_detail(
                    json!({ "id": id.to_string(), "reason": cut_to(&reason, AUDIT_DETAIL_MAX) }),
                    detail,
                ),
            );
            self.cancel_queued(inner, id, &reason, None);
            return Admission::Next;
        }
        let run_weight = queued.weight;
        let admitted = queued.admitted;
        let now = unix_now();
        let meta = match inner
            .store
            .set_state(id, State::Admitting, Change::default(), now)
        {
            Ok(meta) => meta,
            Err(e) => {
                self.fail_admission(inner, id, Claim::Nothing, &e, now);
                return Admission::Next;
            }
        };
        let holder = id.service_lock_holder(&meta.holder, inner.store.service_id());
        // Under the lock that just asked [`Shared::head_held`], so the take counts against the same
        // limit the hold check read.
        let cap = self.beside_cap(inner);
        // Read before the take, as the readings are, so it shows what the decision read.
        let live = panic::catch_unwind(AssertUnwindSafe(|| self.live_weight(inner)));
        let weighed = match live {
            Ok(Ok(live)) => format!("weight={live}/{} run={run_weight}", self.config.max_weight),
            _ => format!("weight=unknown/{} run={run_weight}", self.config.max_weight),
        };
        let volume = admitted.build_volume.clone();
        let own_live = own_run_live(inner);
        let take = || {
            if run_weight == weight::LIGHT {
                self.slots.take_light(&holder, &volume, cap)
            } else {
                self.slots.take_on(&holder, cap, &volume, own_live)
            }
        };
        let Ok(taken) = panic::catch_unwind(AssertUnwindSafe(take)) else {
            // The take may have left its lock in place, so the claim is kept; a slot set that
            // panics is not trusted with the next run.
            let why = "taking a slot panicked";
            let e = anyhow!("{why}");
            let claim = Claim::Unknown {
                slot: None,
                why: why.into(),
            };
            self.fail_admission(inner, id, claim, &e, now);
            self.scheduler_stopped(inner, why.into());
            return Admission::Idle;
        };
        let (slot, line) = match taken {
            Ok(Some(taken)) => taken,
            Ok(None) => {
                // A take rechecks what the hold check read, so a hold that set in between (the
                // floor, the gate marker, the volume) is the true reason.
                return self.hold_head(inner, id, None, now);
            }
            // Nothing of the run's stands, and the cause lies outside it, so the run waits held
            // with a fixed reason, each new cause audited once, rather than every queued run ending
            // on one lasting cause.
            Err(TakeError::Failed(why)) => {
                let new_cause = inner.take_failed_cause.as_deref() != Some(why.as_str());
                if inner.hold.as_deref() != Some(TAKE_FAILED) || new_cause {
                    self.audit.write(
                        "take-failed",
                        json!({ "id": id.to_string(), "error": cut_to(&why, AUDIT_DETAIL_MAX) }),
                    );
                    inner.take_failed_cause = Some(why);
                }
                return self.hold_head(inner, id, Some(TAKE_FAILED.into()), now);
            }
            // The run itself can never take a slot, so it ends with no claim, its reason audited.
            Err(TakeError::Refused(why)) => {
                let e = anyhow!("taking a slot was refused and left no lock: {why}");
                self.fail_admission(inner, id, Claim::Nothing, &e, now);
                return Admission::Next;
            }
            // A failed take may have left its lock in place, so the claim is kept.
            Err(TakeError::Uncertain { slot, why }) => {
                let e = anyhow!("taking a slot failed: {why}");
                let claim = Claim::Unknown {
                    slot,
                    why: format!("{e:#}"),
                };
                self.fail_admission(inner, id, claim, &e, now);
                return Admission::Next;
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
            self.fail_admission(inner, id, Claim::Taken(slot, line), &e, now);
            return Admission::Next;
        }
        // Only now, so the folders exist only while a recorded claim can account for them.
        if let Err(why) = run_home::create(&admitted.home, &id.to_string()) {
            let e = anyhow!("making the run's owned folders failed: {why}");
            self.fail_admission(inner, id, Claim::Taken(slot, line), &e, now);
            return Admission::Next;
        }
        self.audit.write(
            "admitted",
            json!({
                "id": id.to_string(),
                "holder": meta.holder,
                "slot": slot.to_string_lossy(),
                "lock_line": cut_to(&line, AUDIT_DETAIL_MAX),
                "readings": self.slots.admitted_readings(&line),
                "weight": weighed,
                "run_env": self.config.run_env.word(),
            }),
        );
        if let Err(e) = inner
            .store
            .set_state(id, State::Spawning, Change::default(), now)
        {
            self.fail_admission(inner, id, Claim::Taken(slot, line), &e, now);
            return Admission::Next;
        }
        inner.pop_head();
        inner.hold = None;
        inner.live.insert(id);
        let claim = LiveClaim {
            slot: slot.clone(),
            line,
            holder: meta.holder.clone(),
            key: meta.key.clone(),
            child: None,
            job: meta.job,
            beside: meta.beside,
            weight: run_weight,
        };
        inner.live_claims.insert(id, claim);
        let run = StartRun {
            id,
            boundary: Boundary::of_argv(&meta.argv),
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
        Admission::Start(Box::new((run, done)))
    }

    /// Asks the grant check whether `principal`'s grant still holds, with a panic turned into a
    /// refusal. A principal with no grant is not asked about. The run's end reason is a fixed
    /// text; only the audit detail keeps the check's own reason. The scheduler calls it with the
    /// service's lock let go.
    fn check_grant(&self, principal: &Principal) -> std::result::Result<(), Denied> {
        let Some(grant) = &principal.grant else {
            return Ok(());
        };
        let holds = || self.grant_check.holds(&principal.session_id, grant);
        let detail = match panic::catch_unwind(AssertUnwindSafe(holds)) {
            Ok(Ok(())) => return Ok(()),
            Ok(Err(refused)) => refused.0,
            Err(_) => "the grant check panicked".to_string(),
        };
        Err(Denied {
            reason: format!("{DISPATCH_REFUSED}: {GRANT_NOT_HELD}"),
            detail: Some(detail),
        })
    }

    /// Reads a queued run's facts again, with a panic turned into the run's refusal reason. The
    /// scheduler calls it with the service's lock let go.
    fn read_facts(&self, request: &Request) -> std::result::Result<Facts, String> {
        panic::catch_unwind(AssertUnwindSafe(|| self.facts.read(&self.config, request)))
            .map_err(|_| format!("{DISPATCH_REFUSED}: reading the run's facts panicked"))
    }

    /// Reruns the queued run's submit check on the facts read again. Why the run may not start, if
    /// its grant was refused, the check now fails, the read panicked, or the start or the jobs cap
    /// the check gives differ from what the submit admitted. Only the reason reaches the run's
    /// end; the detail stays in the audit log.
    fn recheck(
        &self,
        queued: &Queued,
        checked: std::result::Result<Facts, Denied>,
    ) -> std::result::Result<(), Denied> {
        let facts = checked?;
        let now = match request::check(&self.config, &queued.request, &facts) {
            Ok(now) => now,
            Err(denied) => {
                return Err(Denied {
                    reason: format!("{DISPATCH_REFUSED}: {}", denied.reason),
                    ..denied
                });
            }
        };
        let was = &queued.admitted;
        // The caps are the checkout's config values, so only the audit detail names them.
        if now.jobs != was.jobs {
            return Err(Denied {
                reason: format!(
                    "{DISPATCH_REFUSED}: the jobs value in {} changed since its submit was checked",
                    now.jobs.from.display()
                ),
                detail: Some(format!(
                    "the jobs cap is {} from {} now, not the {} from {} its submit was checked \
                     with",
                    now.jobs.jobs,
                    now.jobs.from.display(),
                    was.jobs.jobs,
                    was.jobs.from.display()
                )),
            });
        }
        if now != *was {
            return Err(Denied::new(format!(
                "{DISPATCH_REFUSED}: what the run would start changed since its submit"
            )));
        }
        Ok(())
    }

    /// Takes the head, whose admission failed, out of the queue and ends it cancelled. A run
    /// that took no lock is recorded free; any other keeps its claim with why, and with the slot
    /// and line it took when it has them. The failure is audited once. Should that record fail
    /// too, the client still hears the end, and the run's meta, still live, comes back from the
    /// next start's recovery as a leftover.
    fn fail_admission(
        &self,
        inner: &mut Inner,
        id: RunId,
        claim: Claim,
        error: &anyhow::Error,
        now: u64,
    ) {
        inner.pop_head();
        inner.hold = None;
        let error = format!("{error:#}");
        let reason = ADMISSION_FAILED.to_string();
        // Every failure here comes before the runner is called, which the run's own record keeps
        // as proof, against the exact lock line taken, with the failure's cause for the operator:
        // no requester view reads the evidence.
        let evidence = match &claim {
            Claim::Taken(_, line) => Some(SlotEvidence::RunnerNotInvoked {
                lock_line: line.clone(),
                at: now,
                why: cut_to(&error, AUDIT_DETAIL_MAX),
            }),
            Claim::Nothing | Claim::Unknown { .. } => None,
        };
        let (slot, line, held) = match claim {
            Claim::Nothing => (None, None, None),
            Claim::Unknown { slot, why } => (
                slot,
                None,
                Some(format!(
                    "{why}; a lock of {id} may be left in place, so the claim is held; no proof \
                     exists to free it"
                )),
            ),
            Claim::Taken(slot, line) => (
                Some(slot),
                Some(line),
                Some(format!(
                    "the admission of {id} failed after its slot was taken; the slot is kept \
                     until a console reconcile frees it on proof"
                )),
            ),
        };
        let freed = if held.is_none() {
            inner.store.mark_released(id, now)
        } else {
            Ok(())
        };
        let ended = freed.and_then(|()| {
            inner.store.set_state(
                id,
                State::Cancelled,
                Change {
                    slot: slot.clone(),
                    lock_line: line.clone(),
                    reason: Some(reason.clone()),
                    held: held.clone(),
                    evidence,
                    ..Change::default()
                },
                now,
            )
        });
        let mut fields = json!({
            "id": id.to_string(),
            "slot": slot.as_ref().map(|s| s.to_string_lossy()),
            "lock_line": line.as_deref().map(|l| cut_to(l, AUDIT_DETAIL_MAX)),
            "held": held.as_deref().map(|held| cut_to(held, AUDIT_DETAIL_MAX)),
            "error": cut_to(&error, AUDIT_DETAIL_MAX),
            "recorded": ended.is_ok(),
        });
        if let Err(e) = &ended {
            let record_error = cut_to(&format!("{e:#}"), AUDIT_DETAIL_MAX);
            fields = with(&fields, json!({ "record_error": record_error }));
        }
        self.audit.write("admission-failed", fields);
        match ended {
            Ok(meta) => self.record_end(inner, &meta, now),
            Err(_) => {
                inner.unrecorded.insert(
                    id,
                    Unrecorded {
                        state: State::Cancelled,
                        code: None,
                        reason: Some(format!("{reason}; {END_UNRECORDED}")),
                    },
                );
                // Its record keeps any claim it had, so it may be the end that leaves no slot free.
                self.all_slots_lost(inner);
            }
        }
        self.changed.notify_all();
    }

    /// Cancels a run already out of the queue, with `reason`. A run that may hold a slot lock
    /// passes `held`, why its claim is kept; a run that took no slot passes none.
    fn cancel_queued(&self, inner: &mut Inner, id: RunId, reason: &str, held: Option<String>) {
        let now = unix_now();
        let cancelled = inner.store.set_state(
            id,
            State::Cancelled,
            Change {
                reason: Some(reason.into()),
                held,
                ..Change::default()
            },
            now,
        );
        match cancelled {
            Ok(meta) => self.record_end(inner, &meta, now),
            Err(e) => {
                let reason = Some(reason.to_string());
                self.unrecorded_end(inner, id, State::Cancelled, None, reason, &e);
            }
        }
        self.changed.notify_all();
    }

    /// Ends run `id` for its client though the store could not record the end, and audits it once.
    /// Nothing is released here: the run's meta keeps its claim for the next start's recovery. The
    /// client hears the reason as [`requester_text::told`] gives it; only the audit keeps it as
    /// given.
    fn unrecorded_end(
        &self,
        inner: &mut Inner,
        id: RunId,
        state: State,
        code: Option<i32>,
        reason: Option<String>,
        error: &anyhow::Error,
    ) {
        let error = format!("{error:#}");
        self.audit.write(
            "end-unrecorded",
            json!({
                "id": id.to_string(),
                "state": state.as_str(),
                "code": code,
                "reason": reason.as_deref().map(|r| cut_to(r, AUDIT_DETAIL_MAX)),
                "error": cut_to(&error, AUDIT_DETAIL_MAX),
            }),
        );
        let reason = Some(match reason {
            Some(reason) => format!("{}; {END_UNRECORDED}", requester_text::told(state, &reason)),
            None => END_UNRECORDED.to_string(),
        });
        inner.unrecorded.insert(
            id,
            Unrecorded {
                state,
                code,
                reason,
            },
        );
        // Its record keeps any claim it had, so it may be the end that leaves no slot free.
        self.all_slots_lost(inner);
    }

    /// Puts the head `id`, whose take left no lock, back in the queue and holds it with `reason`,
    /// or, when none is given, with a beside job's run limit or else the slots' own hold.
    fn hold_head(
        &self,
        inner: &mut Inner,
        id: RunId,
        reason: Option<String>,
        now: u64,
    ) -> Admission {
        let undone = inner.store.mark_released(id, now).and_then(|()| {
            inner
                .store
                .set_state(id, State::Queued, Change::default(), now)
        });
        if let Err(e) = undone {
            self.fail_admission(inner, id, Claim::Nothing, &e, now);
            return Admission::Next;
        }
        let hold = match reason {
            Some(reason) => Hold::new(reason),
            None if inner.light(id) => self
                .slots
                .light_hold(&self.run_volume(inner, id))
                .unwrap_or_else(|| Hold::new("no free light slot")),
            None => match self.beside_hold(inner) {
                Ok(Some(hold)) => hold,
                _ => match self.slots_hold_on(&self.run_volume(inner, id), own_run_live(inner)) {
                    Ok(Some(hold)) => hold,
                    _ => Hold::new("no free slot"),
                },
            },
        };
        self.set_hold(inner, id, hold);
        Admission::Idle
    }

    /// Shows `hold`'s reason, audited with its detail once per reason, so a measured value that
    /// moves under one hold adds no line. A head held again for the reason its last line named,
    /// after a run on another build volume moved ahead of it and started, adds no line either.
    fn set_hold(&self, inner: &mut Inner, id: RunId, hold: Hold) {
        let Hold { reason, detail } = hold;
        if inner.hold.as_deref() == Some(reason.as_str()) {
            return;
        }
        let audited = inner
            .held_audited
            .as_ref()
            .is_some_and(|(at, said)| *at == id && *said == reason);
        if !audited {
            self.audit.write(
                "held",
                with_detail(json!({ "id": id.to_string(), "reason": reason }), detail),
            );
            inner.held_audited = Some((id, reason.clone()));
        }
        inner.hold = Some(reason);
    }

    /// Audits a gate marker that stands past the slots' limit, once per marker file instance. A
    /// check that panics writes nothing; the slots' hold check reports that panic.
    fn audit_gate_past_limit(&self) {
        let news = panic::catch_unwind(AssertUnwindSafe(|| self.slots.gate_past_limit_news()));
        if let Ok(Some(past)) = news {
            self.audit
                .write(lock_slots::GATE_PAST_LIMIT_EVENT, past.fields());
        }
    }

    /// The gate marker that stands past the slots' limit, if one does; a check that panics gives
    /// none.
    fn gate_past_limit(&self) -> Option<GatePastLimit> {
        panic::catch_unwind(AssertUnwindSafe(|| self.slots.gate_past_limit()))
            .ok()
            .flatten()
    }

    /// Removes run `meta`'s owned folders, once its claim is recorded free. A failure, or folders
    /// another run or no run made, is audited, and the folders stay for the operator.
    fn remove_home(&self, meta: &Meta) {
        self.remove_home_of(meta.id, &meta.holder, &meta.key);
    }

    /// Removes the owned folders of run `id`, whose slot was freed from its live claim alone. A
    /// failure is audited, and the folders stay for the operator.
    fn remove_claim_home(&self, id: RunId, claim: &LiveClaim) {
        self.remove_home_of(id, &claim.holder, &claim.key);
    }

    /// Removes the owned folders of run `id` of `holder` under `key`, as [`Shared::remove_home`]
    /// says.
    fn remove_home_of(&self, id: RunId, holder: &str, key: &str) {
        let home = RunHome::of(&self.config.state_dir, holder, key);
        if let Err(why) = run_home::remove(&home, &id.to_string()) {
            self.audit.write(
                "home-left",
                json!({ "id": id.to_string(), "error": cut_to(&why, AUDIT_DETAIL_MAX) }),
            );
        }
    }

    /// Frees `slot` if its lock still carries `line`; a failure is audited and returned.
    fn release_slot(&self, id: RunId, slot: &Path, line: &str) -> std::result::Result<(), String> {
        self.slots.release(slot, line).inspect_err(|e| {
            self.audit.write(
                "release-failed",
                json!({
                    "id": id.to_string(),
                    "slot": slot.to_string_lossy(),
                    "lock_line": cut_to(line, AUDIT_DETAIL_MAX),
                    "error": cut_to(e, AUDIT_DETAIL_MAX),
                }),
            );
        })
    }

    /// Records what the runner's start did.
    fn after_start(
        &self,
        inner: &mut Inner,
        seen: Starting,
        started: std::result::Result<(), StartError>,
    ) {
        let id = seen.id;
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
            // An uncertain error may come after the runner did something, so the slot stays held.
            Err(StartError::Uncertain(reason)) => {
                self.audit.write(
                    "start-failed",
                    json!({ "id": id.to_string(), "reason": cut_to(&reason, AUDIT_DETAIL_MAX) }),
                );
                self.end_locked(inner, id, End::unconfirmed(START_FAILED.into()));
            }
            Err(StartError::SpawnNotAttempted(reason)) => {
                self.spawn_not_attempted(inner, seen, reason);
            }
        }
    }

    /// Ends a run whose runner affirmed it attempted no spawn. That stands only for a run still
    /// spawning, with its lock line recorded, no spawn called or recorded, and a completion the
    /// runner let go of inside the start: a spawn wins, a kept completion could still act, and any
    /// doubt ends the run as an uncertain start, its slot held. A run that already ended through
    /// its completion stays ended.
    fn spawn_not_attempted(&self, inner: &mut Inner, seen: Starting, reason: String) {
        let id = seen.id;
        // A store error names the service's own paths, so only the audit line keeps it.
        let mut read_error = None;
        let doubt = match inner.store.meta(id) {
            Ok(Some(meta)) if meta.state != State::Spawning => {
                self.audit.write(
                    "start-spawn-not-attempted",
                    json!({
                        "id": id.to_string(),
                        "reason": cut_to(&reason, AUDIT_DETAIL_MAX),
                        "ignored": format!("the run already ended {}", meta.state),
                    }),
                );
                self.changed.notify_all();
                return;
            }
            Ok(Some(meta)) if meta.child_pid.is_some() => Some(
                "the runner said spawn not attempted after a child was recorded, so its start is \
                 uncertain"
                    .to_string(),
            ),
            Ok(Some(_)) if seen.spawn_called => Some(
                "the runner said spawn not attempted after it reported a spawn, so its start is \
                 uncertain"
                    .to_string(),
            ),
            Ok(Some(_)) if !seen.dropped => Some(
                "the runner said spawn not attempted but kept its completion, so its start is \
                 uncertain"
                    .to_string(),
            ),
            Ok(Some(meta)) if meta.lock_line.is_none() => Some(
                "the runner said spawn not attempted, but the run's lock line is not recorded, so \
                 its start is uncertain"
                    .to_string(),
            ),
            Ok(Some(_)) => None,
            Ok(None) => Some(format!("run {id} has no meta")),
            Err(e) => {
                read_error = Some(cut_to(&format!("{e:#}"), AUDIT_DETAIL_MAX));
                Some(
                    "reading the run whose spawn was not attempted failed, so its start is \
                     uncertain"
                        .to_string(),
                )
            }
        };
        self.audit.write(
            "start-spawn-not-attempted",
            json!({
                "id": id.to_string(),
                "reason": cut_to(&reason, AUDIT_DETAIL_MAX),
                "uncertain": doubt,
                "error": read_error,
            }),
        );
        let end = match doubt {
            Some(doubt) => End::unconfirmed(format!("{START_FAILED}; {doubt}")),
            // The proof keeps the runner's cause for the operator: no requester view reads it.
            None => End {
                outcome: Outcome::Failed(SPAWN_NOT_ATTEMPTED.into()),
                slot: SlotEnd::SpawnNotAttempted(cut_to(&reason, AUDIT_DETAIL_MAX)),
            },
        };
        self.end_locked(inner, id, end);
    }

    fn end(&self, id: RunId, end: End) {
        let mut inner = self.lock();
        self.end_locked(&mut inner, id, end);
    }

    fn end_locked(&self, inner: &mut Inner, id: RunId, end: End) {
        inner.live.remove(&id);
        inner.settling.remove(&id);
        inner.warned.remove(&id);
        inner.leftover_stopped.remove(&id);
        inner.pid_stops.retain(|(run, _)| *run != id);
        self.try_end(inner, id, end);
        if inner.held_pipes.contains_key(&id) && !keeps_pipe(inner, id) {
            inner.held_pipes.remove(&id);
        }
        self.changed.notify_all();
    }

    /// Records the end; frees the slot by its exact line only when the end says no work remains,
    /// and otherwise records why the slot is held; then records the ended notice and sweeps. An end
    /// the store cannot record still reaches its client, and frees nothing, except when the run's
    /// record is gone or no longer reads: then [`Shared::unreadable_end_slot`] decides its slot.
    fn try_end(&self, inner: &mut Inner, id: RunId, end: End) {
        let now = unix_now();
        let claim = inner.live_claims.remove(&id);
        let End {
            outcome,
            slot: slot_end,
        } = end;
        let (state, code, reason) = match outcome {
            Outcome::Exit(0) => (State::Ok, Some(0), None),
            Outcome::Exit(code) => (State::Failed, Some(code), None),
            Outcome::ExitNoted(0, why) => (State::Ok, Some(0), Some(why)),
            Outcome::ExitNoted(code, why) => (State::Failed, Some(code), Some(why)),
            Outcome::Failed(reason) => (State::Failed, None, Some(reason)),
            // A cancel the force quit asked for says so, since its requester reads only this.
            Outcome::Cancelled(code, CANCELLED) if inner.quit.forced(id) => {
                (State::Cancelled, code, Some(QUIT_FORCED.to_string()))
            }
            Outcome::Cancelled(code, why) => (State::Cancelled, code, Some(why.to_string())),
        };
        let held = match &slot_end {
            SlotEnd::Released | SlotEnd::SpawnNotAttempted(_) => None,
            SlotEnd::Held(reason) => Some(reason.clone()),
        };
        let outcome_text = match (code, &reason) {
            (Some(code), _) => format!("{state} exit {code}"),
            (None, Some(reason)) => format!("{state}: {reason}"),
            (None, None) => state.to_string(),
        };
        let meta = match inner.store.meta(id) {
            Ok(Some(meta)) => meta,
            Ok(None) => {
                let e = anyhow!("run {id} has no meta");
                self.error(&format!("ending run {id}"), &e);
                self.unreadable_end_slot(inner, id, state, &slot_end, claim);
                // A kept end is not recorded, so a record restored by hand later is not taken
                // as holding it.
                if matches!(slot_end, SlotEnd::Held(_)) {
                    self.unrecorded_end(inner, id, state, code, reason, &e);
                }
                return;
            }
            Err(e) => {
                // Before the end's own line, which counts the claims with this slot as it is left.
                self.unreadable_end_slot(inner, id, state, &slot_end, claim);
                self.unrecorded_end(inner, id, state, code, reason, &e);
                return;
            }
        };
        if meta.state.is_finished() || inner.unrecorded.contains_key(&id) {
            return;
        }
        let ran = if meta.state == State::Spawning && code.is_some() {
            inner
                .store
                .set_state(id, State::Running, Change::default(), now)
                .map(drop)
        } else {
            Ok(())
        };
        // The runner's affirmation is recorded with the end, before any release is tried, so a
        // release or its record that fails, or a restart between them, leaves proof an operator
        // may reconcile on, and the claim stays open until the release is recorded.
        let evidence = match (&slot_end, &meta.lock_line) {
            (SlotEnd::Released, Some(line)) => Some(SlotEvidence::RunnerCompleted {
                lock_line: line.clone(),
                at: now,
                outcome: cut_to(&outcome_text, AUDIT_DETAIL_MAX),
            }),
            (SlotEnd::SpawnNotAttempted(why), Some(line)) => {
                Some(SlotEvidence::SpawnNotAttempted {
                    lock_line: line.clone(),
                    at: now,
                    why: why.clone(),
                })
            }
            _ => None,
        };
        let change = Change {
            code,
            reason: reason.clone(),
            held,
            evidence,
            ..Change::default()
        };
        let recorded = ran.and_then(|()| inner.store.set_state(id, state, change, now));
        let mut meta = match recorded {
            Ok(meta) => meta,
            Err(e) => match inner.store.meta(id) {
                // Only the key record's write failed: meta holds the end, which stands.
                Ok(Some(meta)) if meta.state.is_finished() => {
                    self.error(&format!("recording the end of run {id}"), &e);
                    meta
                }
                // A store write never leaves a torn record, so the record is gone or unreadable
                // now by a read that failed or a change from outside the service. The claim held
                // in memory decides the slot, as when the end's first read finds it so.
                Ok(None) | Err(_) => {
                    self.unreadable_end_slot(inner, id, state, &slot_end, claim);
                    self.unrecorded_end(inner, id, state, code, reason, &e);
                    return;
                }
                _ => {
                    self.unrecorded_end(inner, id, state, code, reason, &e);
                    return;
                }
            },
        };
        if matches!(slot_end, SlotEnd::Released | SlotEnd::SpawnNotAttempted(_))
            && let (Some(slot), Some(line)) = (meta.slot.clone(), meta.lock_line.clone())
        {
            match self.release_slot(id, &slot, &line) {
                Ok(()) => match inner.store.mark_released(id, now) {
                    Ok(()) => {
                        meta.lock_released_at = Some(now);
                        self.remove_home(&meta);
                    }
                    // The lock is free but meta says open: a claim too many, never one too few.
                    // The end's recorded proof lets an operator's reconcile record it free.
                    Err(e) => self.error(&format!("recording the release of run {id}"), &e),
                },
                // `release_slot` audits the error; the run keeps only the fixed text.
                Err(_) => {
                    let why = RELEASE_FAILED.to_string();
                    match inner.store.hold_lock(id, why.clone()) {
                        Ok(held) => meta = held,
                        Err(e) => {
                            self.error(&format!("recording why run {id} keeps its slot"), &e);
                            meta.held = Some(why);
                        }
                    }
                }
            }
        }
        if meta.lock_open() {
            inner.leftovers.insert(id);
            // The owner is gone once its end is reported, so nothing else reads this output.
            let spawned = spawn_recorded(meta.child_pid, meta.pgid, meta.child_start_time);
            if spawned && !self.operator_run(inner, &meta) {
                inner.unowned.insert(id);
            }
        }
        self.record_end(inner, &meta, now);
    }

    /// Frees or keeps the slot of run `id`, whose record was gone or could not be read at its end,
    /// from what its admission took. An end that would free the slot on a readable record frees it
    /// the same way, by its exact lock line, and removes the run's owned folders; the record stays
    /// set aside and, naming no slot then, stops counting at the waiting limit. A kept end keeps
    /// the slot, as does a run with no taken slot known or a release that fails: nothing is freed
    /// on a guess. A kept end with its claim known goes to [`Inner::unparsed_kept`], so the tick
    /// frees it on the proof its held reason needs and `reconcile <run id> attest` on the
    /// operator's word. One `end-unreadable-slot` audit line says which and why.
    fn unreadable_end_slot(
        &self,
        inner: &mut Inner,
        id: RunId,
        state: State,
        slot_end: &SlotEnd,
        claim: Option<LiveClaim>,
    ) {
        let Some(claim) = claim else {
            self.audit.write(
                "end-unreadable-slot",
                json!({
                    "id": id.to_string(),
                    "slot": "kept",
                    "why": "the run's record could not be read and the service holds no slot \
                            and lock line it took, so nothing is released",
                }),
            );
            return;
        };
        let path = claim.slot.to_string_lossy().into_owned();
        let lock_line = cut_to(&claim.line, AUDIT_DETAIL_MAX);
        let (left, why) = match slot_end {
            SlotEnd::Held(held) => ("kept", self.keep_unparsed(inner, id, state, held, claim)),
            SlotEnd::Released | SlotEnd::SpawnNotAttempted(_) => {
                match self.release_slot(id, &claim.slot, &claim.line) {
                    Ok(()) => {
                        self.remove_claim_home(id, &claim);
                        (
                            "released",
                            "the run's record could not be updated; the slot was released on the \
                             runner's end"
                                .to_string(),
                        )
                    }
                    // `release_slot` audits the error.
                    Err(_) => (
                        "kept",
                        "the run's record could not be read and releasing the slot failed; the \
                         release-failed line has the error"
                            .to_string(),
                    ),
                }
            }
        };
        self.audit.write(
            "end-unreadable-slot",
            json!({
                "id": id.to_string(),
                "slot": left,
                "path": path,
                "lock_line": lock_line,
                "why": why,
            }),
        );
    }

    /// Keeps `claim`, the claim of run `id` whose end in `state` kept its slot for `held` while
    /// its record was gone or could not be read, for the tick and a reconcile, and says what frees
    /// it.
    fn keep_unparsed(
        &self,
        inner: &mut Inner,
        id: RunId,
        state: State,
        held: &str,
        claim: LiveClaim,
    ) -> String {
        let kept = KeptUnparsed {
            claim,
            state,
            held: held.to_string(),
            ended_at: unix_now(),
        };
        let by_tick = self.frees_leftovers
            && leftovers::proof_of_claim(self, inner, &kept.meta(id)).is_some();
        inner.unparsed_kept.insert(id, kept);
        let way_out = if by_tick {
            format!(
                "the scheduler's tick frees it once the proof its held reason needs holds, as it \
                 frees a readable record's; reconcile {id} attest at the console frees it on your \
                 word before then"
            )
        } else {
            format!(
                "reconcile {id} attest at the console frees it on your word, once you checked by \
                 hand that none of the run's processes remain"
            )
        };
        format!(
            "the run's record could not be read and the runner's end kept the slot ({}); {way_out}",
            cut_to(held, AUDIT_DETAIL_MAX)
        )
    }

    /// Audits a run's end, with who held its output at a `no-eof` end when the runner read it,
    /// records its ended notice and sweeps.
    fn record_end(&self, inner: &mut Inner, meta: &Meta, now: u64) {
        let id = meta.id;
        let ended = json!({
            "id": id.to_string(),
            "holder": meta.holder,
            "state": meta.state.as_str(),
            "code": meta.code,
            "reason": meta.reason.as_deref().map(|r| cut_to(r, AUDIT_DETAIL_MAX)),
            "held": meta
                .held
                .as_deref()
                .filter(|_| meta.lock_open())
                .map(|held| cut_to(held, AUDIT_DETAIL_MAX)),
            "duration_secs": meta.started_at.map(|s| now.saturating_sub(s)),
        });
        let ended = match inner.end_holders.get(&id) {
            Some(reading) => with(&ended, holders_fields(reading)),
            None => ended,
        };
        self.audit.write("ended", ended);
        if let Err(e) = inner
            .outbox
            .enqueue(&self.config, meta, EventKind::Ended, now)
        {
            self.audit.write(
                "notice-error",
                json!({
                    "id": id.to_string(),
                    "kind": "ended",
                    "error": cut_to(&format!("{e:#}"), AUDIT_DETAIL_MAX),
                }),
            );
        }
        self.sweep(inner, now);
        // An end that keeps its claim may be the one that leaves no slot free.
        if meta.lock_open() {
            self.all_slots_lost(inner);
        }
    }

    fn sweep(&self, inner: &mut Inner, now: u64) {
        match inner.store.sweep(now, &Limits::default()) {
            Ok(swept) => {
                if let Some(line) = swept.line() {
                    warn(line);
                }
                for id in swept.runs.iter().chain(&swept.orphans) {
                    inner.run_stops.remove(id);
                    inner.attested_stops.remove(id);
                    inner.end_holders.remove(id);
                    inner.unenforced.remove(id);
                }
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
        let runs = match inner.store.read_runs() {
            Ok(runs) => runs,
            Err(e) => {
                self.error("listing runs for the notice prune", &e);
                return;
            }
        };
        // A record that stops parsing while the service runs gets its one audit line here.
        for bad in inner.store.newly_set_aside(&runs) {
            audit_unreadable(&self.audit, &bad);
        }
        // A set-aside run is still held, so its notices stay.
        let held: Vec<RunId> = runs.ids().collect();
        if let Err(e) = inner.outbox.prune(now, NOTICE_KEEP_SECS, &held) {
            self.error("pruning notices", &e);
        }
        report_broken(&self.audit, &inner.outbox, &mut inner.broken_seen);
    }

    /// Why queued run `id` waits, as its wait line and its own `list` row say it: at the head,
    /// the hold the scheduler last set; behind it, a run on a Tauri crate held for the gate's job
    /// gets that hold, since it waits on it wherever it stands, and any other run its place and
    /// the head's hold. `None` when the run is not queued, or at the head before the scheduler's
    /// first look.
    fn queued_reason(&self, inner: &Inner, id: RunId) -> Option<String> {
        let at = inner.queue.iter().position(|q| *q == id)?;
        if let Some(prior) = inner.predecessor(id) {
            let viewer = &inner.admitted[&id].principal;
            return Some(match inner.store.meta(prior) {
                Ok(Some(meta)) if owns(viewer, &meta) => {
                    format!("queued behind run {prior} of this holder")
                }
                _ => "queued behind another run of this holder".into(),
            });
        }
        if at == 0 {
            return inner.hold.clone();
        }
        let ahead = format!("queued behind {at} run{}", if at == 1 { "" } else { "s" });
        if let Some(hold) = self.tauri_hold(inner, id) {
            return Some(format!("{}; {ahead}", hold.reason));
        }
        Some(match &inner.hold {
            Some(hold) => format!("{ahead}; the first waits: {hold}"),
            None => ahead,
        })
    }

    /// Blocks until run `id` ends, its timeout passes or the service stops, sending a progress
    /// line every `status_every`. A stop ends the wait with no line, so the client reads the
    /// service as gone. A timeout too far off to count is no deadline. Only the session that
    /// submitted the run may wait on it, and the issuer is asked again before each line, so a
    /// credential revoked meanwhile gets a denial instead.
    fn wait(
        &self,
        conn: &mut Conn,
        from: &Requester,
        principal: &Principal,
        id: RunId,
        timeout: Option<Duration>,
    ) -> io::Result<()> {
        let started = Instant::now();
        let deadline = timeout.and_then(|t| started.checked_add(t));
        let mut next_status = started + self.status_every;
        let mut inner = self.lock();
        if let Err(reply) = self.run_of(&inner, "wait", id, principal) {
            drop(inner);
            return conn.send(&reply);
        }
        inner.waiters += 1;
        let reply = loop {
            let meta = match inner.store.meta(id) {
                Ok(Some(meta)) => meta,
                Ok(None) => {
                    break Some(Reply::Denied {
                        reason: NO_SUCH_RUN.into(),
                    });
                }
                Err(e) => break Some(self.error_reply("wait", &e)),
            };
            if meta.state.is_finished() {
                break Some(end_reply(&meta));
            }
            if let Some(end) = inner.unrecorded.get(&id) {
                break Some(end.reply(&meta));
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
                // A stopped scheduler ends every queued run and a job that waits to start, so
                // either has a live one.
                let hold = if inner.queue.contains(&id) {
                    self.queued_reason(&inner, id)
                } else if operator::pending_job(&inner) == Some(id) {
                    Some(operator::pending_waits(&inner).to_string())
                } else {
                    self.settling_text(&inner, id, true)
                };
                let line = Reply::Waiting {
                    id,
                    state: meta.state,
                    hold,
                };
                drop(inner);
                if let Err(denied) = self.reauthorize("wait", from, principal, conn) {
                    inner = self.lock();
                    break Some(denied);
                }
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
        // Counted until the line is out, so a quit waits for it.
        inner.sending += 1;
        drop(inner);
        let sent = match reply {
            Some(reply @ Reply::Denied { .. }) => conn.send(&reply),
            Some(reply) => {
                let reply = self
                    .reauthorize("wait", from, principal, conn)
                    .map_or_else(|denied| denied, |()| reply);
                conn.send(&reply)
            }
            None => Err(io::Error::other("the wait ended without an end line")),
        };
        self.lock().sending -= 1;
        self.changed.notify_all();
        sent
    }

    /// Ends run `id`, which `principal`'s session submitted and which is still queued, cancelled
    /// with [`CANCELLED_QUEUED`]. A queued run took no slot and has no process, so nothing is
    /// signalled or released; its ended notice follows as for any end, and the runs behind it
    /// move up. The reply is the run's end, as a wait hears it, and a run this op already
    /// cancelled answers that same end again. Another session's run gets the denial of a run that
    /// does not exist; an operator job that waits to start, and a run in any other state, get a
    /// fixed denial, and nothing changes.
    fn cancel(&self, principal: &Principal, id: RunId) -> Reply {
        let mut guard = self.lock();
        let inner = &mut *guard;
        let meta = match self.run_of(inner, "cancel", id, principal) {
            Ok(meta) => meta,
            Err(reply) => return reply,
        };
        let fields = json!({
            "op": "cancel",
            "id": id.to_string(),
            "holder": meta.holder,
            "session": principal.session_id,
        });
        if operator::pending_job(inner) == Some(id) {
            let reason = format!(
                "run {id} is an operator job; only the service's console or an operator's \
                 clear-job act can cancel it"
            );
            return self.deny(&fields, reason);
        }
        // A cancel this op already made answers its end again, recorded or not.
        if let Some(reply) = cancelled_end(inner, &meta, CANCELLED_QUEUED) {
            self.audit.write("cancel-repeated", fields);
            return reply;
        }
        let audit = || self.audit.write("cancel-queued", fields.clone());
        match self.cancel_if_queued(inner, &meta, CANCELLED_QUEUED, audit) {
            Some(reply) => reply,
            None => {
                let reason = format!("run {id} is not queued; only a queued run can be cancelled");
                self.deny(&fields, reason)
            }
        }
    }

    /// Ends run `meta`, while this service still queues it, cancelled with `reason`, once `audit`
    /// has written its line, and gives its end as a wait hears it. `None` when it is not queued
    /// here; then nothing changed.
    fn cancel_if_queued(
        &self,
        inner: &mut Inner,
        meta: &Meta,
        reason: &str,
        audit: impl FnOnce(),
    ) -> Option<Reply> {
        let id = meta.id;
        let queued = meta.state == State::Queued && !inner.unrecorded.contains_key(&id);
        if !(queued && inner.remove_queued(id)) {
            return None;
        }
        audit();
        self.cancel_queued(inner, id, reason, None);
        Some(match inner.store.meta(id) {
            Ok(Some(meta)) => match inner.unrecorded.get(&id) {
                Some(end) => end.reply(&meta),
                None => end_reply(&meta),
            },
            Ok(None) => Reply::Denied {
                reason: NO_SUCH_RUN.into(),
            },
            Err(e) => self.error_reply("cancel", &e),
        })
    }

    /// The run's row once it has finished, for the session that submitted it. The record's slot,
    /// lock line, evidence and held reason stay with the operator's console.
    fn result(&self, principal: &Principal, id: RunId) -> Reply {
        let inner = self.lock();
        let meta = match self.run_of(&inner, "result", id, principal) {
            Ok(meta) => meta,
            Err(reply) => return reply,
        };
        if meta.state.is_finished() {
            Reply::RunResult {
                run: Box::new(requester_text::row(&meta, unix_now())),
            }
        } else if let Some(end) = inner.unrecorded.get(&id) {
            // The requester already heard this end, so its result is that end.
            Reply::RunResult {
                run: Box::new(end.row(&meta, unix_now())),
            }
        } else {
            Reply::NotFinished {
                id,
                state: meta.state,
            }
        }
    }

    /// The queue as the asking session may see it. Its own live runs, its ended runs whose slot is
    /// still held and its latest finished runs show as rows; every other session's run in each of
    /// those rows is only counted, with no id, holder, checkout, argv, slot or pid, so a session
    /// learns how busy the queue is and nothing of what others run.
    fn list(&self, principal: &Principal) -> Result<Reply> {
        let mut inner = self.lock();
        let operator_hold = self.operator_hold(&mut inner).map(|hold| hold.reason);
        let now = unix_now();
        // A set-aside run names no session, so no session's rows show it.
        let runs = inner.store.read_runs()?.metas;
        let by_id: HashMap<RunId, &Meta> = runs.iter().map(|m| (m.id, m)).collect();
        let unrecorded = |m: &Meta| inner.unrecorded.contains_key(&m.id);
        let (mut running, running_others) = own_rows(
            runs.iter().filter(|m| {
                matches!(m.state, State::Admitting | State::Spawning | State::Running)
                    && !unrecorded(m)
            }),
            principal,
            now,
        );
        // A stop the runner could not enforce, and what still keeps the slot once the main
        // program ended, are named on the run's own row while it runs.
        for row in &mut running {
            let texts = [
                inner.unenforced_text(row.id),
                self.settling_text(&inner, row.id, true),
            ];
            for text in texts.into_iter().flatten() {
                row.reason = Some(match row.reason.take() {
                    Some(reason) => format!("{reason}; {text}"),
                    None => text,
                });
            }
        }
        let (lost, lost_others) = own_rows(
            runs.iter()
                .filter(|m| m.state == State::Lost && m.lock_released_at.is_none()),
            principal,
            now,
        );
        let (held, held_others) = own_rows(
            runs.iter().filter(|m| {
                let kept = m.state.is_finished() && m.state != State::Lost && m.lock_open();
                kept || (unrecorded(m) && unrecorded_held(m).is_some())
            }),
            principal,
            now,
        );
        // A run whose end went unrecorded shows the end its requester heard.
        let held = held
            .into_iter()
            .map(
                |row| match (inner.unrecorded.get(&row.id), by_id.get(&row.id)) {
                    (Some(end), Some(meta)) => end.row(meta, now),
                    _ => row,
                },
            )
            .collect();
        // An operator job that waits to start is queued too, though not in the queue.
        let pending = operator::pending_job(&inner);
        let (mut queued, queued_others) = own_rows(
            inner
                .queue
                .iter()
                .chain(pending.iter())
                .filter_map(|id| by_id.get(id).copied()),
            principal,
            now,
        );
        // Each own queued run names why it waits, as its wait line does.
        for row in &mut queued {
            row.reason = if Some(row.id) == pending {
                Some(operator::pending_waits(&inner).to_string())
            } else {
                self.queued_reason(&inner, row.id)
            };
        }
        // A run whose end went unrecorded and that keeps no claim holds no capacity, so it shows
        // with the finished runs, as the end its requester heard. Its store record has no end
        // time, so it sorts as ending now.
        let ended_free = |m: &Meta| unrecorded(m) && unrecorded_held(m).is_none();
        let (mut finished, finished_others): (Vec<&Meta>, Vec<&Meta>) = runs
            .iter()
            .filter(|m| m.state.is_finished() || ended_free(m))
            .partition(|m| owns(principal, m));
        finished.sort_by_key(|m| {
            let ended = if ended_free(m) {
                now
            } else {
                m.ended_at.unwrap_or(0)
            };
            std::cmp::Reverse((ended, m.id))
        });
        let finished = finished
            .into_iter()
            .take(FINISHED_SHOWN)
            .map(|m| match inner.unrecorded.get(&m.id) {
                Some(end) if !m.state.is_finished() => end.row(m, now),
                _ => requester_text::row(m, now),
            })
            .collect();
        let others = OtherRuns {
            running: running_others,
            queued: queued_others,
            lost: lost_others,
            held: held_others,
            finished: finished_others.len(),
        };
        let scheduler = self.scheduler_down();
        let hold = if scheduler.is_some() {
            scheduler.clone()
        } else if let Some(reason) = self.still_refused(&mut inner) {
            Some(reason.to_string())
        } else if inner.queue.is_empty() {
            match operator_hold {
                Some(hold) => Some(hold),
                None => match self.beside_hold(&inner) {
                    Ok(Some(hold)) => Some(hold.reason),
                    Err(why) => Some(why),
                    Ok(None) => self.volumes_hold(&mut inner),
                },
            }
        } else {
            inner.hold.clone()
        };
        // A gate marker past its limit holds nothing, but every session is told it stands. A gate
        // hold read before the marker passed its limit is stale, so the note takes its place, and
        // the slots' wait added to it stays.
        let hold = match (hold, self.gate_past_limit()) {
            (Some(hold), Some(past)) if gate_hold(&hold) => Some(format!(
                "{}{}",
                past.shown(),
                &hold[lock_slots::GATE_ON.len()..]
            )),
            (Some(hold), Some(past)) => Some(format!("{hold}; {}", past.shown())),
            (None, Some(past)) => Some(past.shown().to_string()),
            (hold, None) => hold,
        };
        // A folder that cannot be listed counts as one broken file; the audit log says why.
        let broken_notices = inner.outbox.broken().map_or(1, |broken| broken.len());
        Ok(Reply::List {
            view: Box::new(ListView {
                hold,
                waiters: inner.waiters,
                running,
                queued,
                lost,
                held,
                finished,
                others,
                broken_notices,
                scheduler,
            }),
        })
    }

    /// The owed notices of the principal's own runs, as they stand; a look marks nothing.
    fn notices(&self, principal: &Principal) -> Result<Reply> {
        let inner = self.lock();
        let mut records = inner.outbox.owed(
            &principal.holder,
            &principal.session_id,
            principal.grant.as_ref(),
            unix_now(),
        )?;
        requester_text::tell_ends(&inner.store, principal, &mut records);
        requester_text::address(&self.config, principal, &mut records);
        Ok(Reply::Notices { records })
    }

    /// Claims the pending notices of the principal's own runs for its client to write; each is
    /// claimed first and never handed out again.
    fn claim_notices(&self, principal: &Principal) -> Result<Vec<Record>> {
        let mut guard = self.lock();
        let inner = &mut *guard;
        let mut records = inner.outbox.hand_out(
            &principal.holder,
            &principal.session_id,
            principal.grant.as_ref(),
            unix_now(),
        )?;
        requester_text::tell_ends(&inner.store, principal, &mut records);
        requester_text::address(&self.config, principal, &mut records);
        if !records.is_empty() {
            self.audit.write(
                "notices-handed-out",
                json!({
                    "holder": principal.holder,
                    "session": principal.session_id,
                    "events": records.iter().map(|r| r.event.id.to_string()).collect::<Vec<_>>(),
                }),
            );
        }
        report_broken(&self.audit, &inner.outbox, &mut inner.broken_seen);
        Ok(records)
    }

    /// Sends the notices a claim handed out. A send the OS reports failed may still have put part
    /// of the reply in front of the client, so exactly the notices this claim handed out, while
    /// still under it, become uncertain; none is resent. A send the OS accepted proves nothing
    /// about the client reading it, so it changes nothing and the claim's own expiry
    /// ([`CLAIM_TIMEOUT_SECS`](super::outbox::CLAIM_TIMEOUT_SECS)) settles an unread one.
    fn hand_over(
        &self,
        conn: &mut Conn,
        principal: &Principal,
        records: Vec<Record>,
    ) -> io::Result<()> {
        let handed: Vec<(EventId, u64)> = records
            .iter()
            .filter_map(|r| match r.delivery {
                Delivery::Claimed { at } => Some((r.event.id.clone(), at)),
                _ => None,
            })
            .collect();
        let sent = conn.send(&Reply::Notices { records });
        if let Err(e) = &sent
            && !handed.is_empty()
        {
            let settled = self.lock().outbox.claim_unsent(
                &principal.holder,
                &principal.session_id,
                principal.grant.as_ref(),
                &handed,
                REPLY_UNSENT,
                unix_now(),
            );
            match settled {
                Ok(events) => self.audit.write(
                    "notices-unsent",
                    json!({
                        "holder": principal.holder,
                        "session": principal.session_id,
                        "events": events.iter().map(ToString::to_string).collect::<Vec<_>>(),
                        "error": cut_to(&e.to_string(), AUDIT_DETAIL_MAX),
                    }),
                ),
                Err(err) => self.error("recording a claim whose reply failed to send", &err),
            }
        }
        sent
    }

    fn report(&self, event: EventId, principal: &Principal, report: ClientReport) -> Reply {
        let (name, detail) = match &report {
            ClientReport::Delivered { item_id } => ("notice-acked", json!({ "item": item_id })),
            ClientReport::Uncertain { reason } => (
                "notice-uncertain",
                json!({ "reason": cut_to(reason, AUDIT_DETAIL_MAX) }),
            ),
        };
        // "event" names the audit line itself, so the notice goes under its own key.
        let fields = json!({
            "notice": event.to_string(),
            "holder": principal.holder,
            "session": principal.session_id,
        });
        let reported = {
            let mut inner = self.lock();
            inner.outbox.report(
                &event,
                &principal.holder,
                &principal.session_id,
                principal.grant.as_ref(),
                report,
                unix_now(),
            )
        };
        match reported {
            Ok(delivery) => {
                self.audit.write(name, with(&fields, detail));
                Reply::NoticeSettled { event, delivery }
            }
            // A refusal names only what the client sent; any other error is the store's own,
            // which names the service's files.
            Err(e) => match e.downcast_ref::<ReportRefused>() {
                Some(refused) => {
                    let reason = refused.0.clone();
                    self.audit.write(
                        "notice-report-denied",
                        with(
                            &fields,
                            json!({ "reason": cut_to(&reason, AUDIT_DETAIL_MAX) }),
                        ),
                    );
                    Reply::Denied { reason }
                }
                None => self.error_reply("notice-report", &e),
            },
        }
    }

    fn error(&self, what: &str, e: &anyhow::Error) {
        self.audit.write(
            "error",
            json!({ "what": what, "error": cut_to(&format!("{e:#}"), AUDIT_DETAIL_MAX) }),
        );
    }
}

/// Marks the scheduler stopped when its thread ends, by a return or a panic, while the service
/// still runs.
struct SchedulerExit<'a>(&'a Shared);

impl Drop for SchedulerExit<'_> {
    fn drop(&mut self) {
        if self.0.stopping.load(Ordering::SeqCst) {
            return;
        }
        let why = if thread::panicking() {
            "the scheduler thread panicked"
        } else {
            "the scheduler thread ended"
        };
        // Under the service's lock, as every stop is, so a submit that checks the scheduler
        // under it never queues a run behind a dead scheduler.
        let mut inner = self.0.lock();
        self.0.scheduler_stopped(&mut inner, why.into());
    }
}

fn schedule(shared: &Arc<Shared>) {
    // Declared before the lock guard, so it drops after it.
    let _exit = SchedulerExit(shared);
    let mut inner = shared.lock();
    // Once at the start, so claims a restart left that hold every slot are told before any submit.
    shared.all_slots_lost(&mut inner);
    loop {
        if shared.stopping.load(Ordering::SeqCst) {
            return;
        }
        if !shared.scheduler_up.load(Ordering::SeqCst) {
            return;
        }
        // Each tick, so a job's marker that goes lifts its hold with no run queued, a hold whose
        // limit passes is lifted and audited at that moment, and a job that waits to start
        // starts once nothing it waits on remains.
        shared.refresh_operator(&mut inner);
        shared.expire_operator_hold_at(&mut inner, unix_now());
        // Each tick, so a gate marker that passes the slots' limit is audited with no run queued.
        shared.audit_gate_past_limit();
        // Before the job's look, so a leftover freed now lets a job that waits on it start.
        shared.free_leftovers(&mut inner);
        // A run that runs long, or whose processes keep its slot after its main program ended,
        // is told; a stop the config asks for then is asked with the lock let go, since the
        // runner's cancel may report an end meanwhile.
        let stops = shared.warn_overdue_at(&mut inner, unix_now());
        if !stops.is_empty() {
            drop(inner);
            for id in stops {
                shared.leftover_stop(id);
            }
            inner = shared.lock();
        }
        // After the free, so a run freed now is not read; before the head's look, so a holder
        // past the bound is refused this tick.
        shared.bound_unowned_outputs(&mut inner);
        shared.start_pending_job(&mut inner);
        let (guard, admitted) = shared.admit_head(inner);
        inner = guard;
        if let Some((run, done)) = admitted {
            let id = run.id;
            // The admission marked this start in flight where it checked the stop, so a stop
            // either came first and no start was decided, or finds this start in flight.
            drop(inner);
            // Outside the lock: the runner may report the end before it returns. A runner that
            // panics fails its run, keeps its slot held and leaves the scheduler running.
            let started = panic::catch_unwind(AssertUnwindSafe(|| shared.runner.start(run, done)))
                .unwrap_or_else(|_| Err(StartError::Uncertain("the runner panicked".into())));
            // The service's lock first, then the start mark, as every stop that takes the lock
            // takes them, and the mark cleared only under that lock: such a stop either finds this
            // start in flight or comes once its result is recorded. A stop that cannot take the
            // lock within its bound reads the mark alone, so it names this start while the mark
            // is still set.
            inner = shared.lock();
            let seen = shared
                .starting
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
                .unwrap_or_else(|| Starting::new(id));
            if seen.dropped && started.is_ok() {
                shared.end_locked(&mut inner, id, End::unconfirmed(DROPPED.into()));
            } else {
                shared.after_start(&mut inner, seen, started);
            }
            continue;
        }
        // A stop that came while the facts were read with the lock let go has already woken
        // everyone, so the loop ends now rather than a tick later.
        if shared.stopping.load(Ordering::SeqCst) {
            continue;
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
                json!({
                    "reason": cut_to(&format!("cannot read the peer's uid: {e}"), AUDIT_DETAIL_MAX)
                }),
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
    serve_session(shared, stream, peer_uid, peer_pid);
}

/// Serves one connection whose peer is known: the hello, then one request at a time until the
/// peer closes its end.
fn serve_session(shared: &Arc<Shared>, stream: UnixStream, peer_uid: u32, peer_pid: Option<i32>) {
    if stream.set_write_timeout(Some(WRITE_TIMEOUT)).is_err() {
        return;
    }
    let Ok(read_half) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(LineDeadline::new(read_half, protocol::HANDSHAKE));
    let mut conn = Conn {
        out: Box::new(stream),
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
            key,
            checkout,
            argv,
            env,
        } => {
            let request = Request {
                holder: String::new(),
                key,
                checkout,
                argv,
                env,
            };
            shared
                .submit(&request, conn)
                .unwrap_or_else(|e| shared.error_reply("submit", &e))
        }
        Op::SubmitJob {
            credential,
            holder,
            job,
            key,
        } => shared
            .submit_job(&credential, &holder, &job, &key, conn)
            .unwrap_or_else(|e| shared.error_reply("submit-job", &e)),
        Op::Wait {
            from,
            id,
            timeout_secs,
        } => match shared.authorize_from("wait", &from, conn) {
            Ok(principal) => {
                let timeout = timeout_secs.map(Duration::from_secs);
                return shared.wait(conn, &from, &principal, id, timeout);
            }
            Err(reply) => reply,
        },
        Op::RunResult { from, id } => match shared.authorize_from("result", &from, conn) {
            Ok(principal) => shared.result(&principal, id),
            Err(reply) => reply,
        },
        Op::Cancel { from, id } => match shared.authorize_from("cancel", &from, conn) {
            Ok(principal) => shared.cancel(&principal, id),
            Err(reply) => reply,
        },
        Op::List { from } => match shared.authorize_from("list", &from, conn) {
            Ok(principal) => shared
                .list(&principal)
                .unwrap_or_else(|e| shared.error_reply("list", &e)),
            Err(reply) => reply,
        },
        Op::Stop { from, id } => match shared.authorize_from("stop", &from, conn) {
            Ok(principal) => shared.lane_stop(&principal, id, conn),
            Err(reply) => reply,
        },
        Op::Warnings { from } => match shared.authorize_from("warnings", &from, conn) {
            Ok(principal) => shared.warnings(&principal),
            Err(reply) => reply,
        },
        Op::Notices { from } => match shared.authorize_from("notices", &from, conn) {
            Ok(principal) => shared
                .notices(&principal)
                .unwrap_or_else(|e| shared.error_reply("notices", &e)),
            Err(reply) => reply,
        },
        Op::NoticesClaim { from } => match shared.authorize_from("notices-claim", &from, conn) {
            Ok(principal) => match shared.claim_notices(&principal) {
                Ok(records) => return shared.hand_over(conn, &principal, records),
                Err(e) => shared.error_reply("notices-claim", &e),
            },
            Err(reply) => reply,
        },
        Op::NoticeAck { from, event, item } => {
            let authorized = shared.authorize_from("notice-ack", &from, conn);
            let principal = match authorized {
                Ok(principal) => principal,
                Err(reply) => return conn.send(&reply),
            };
            if item.is_empty()
                || item.len() > ITEM_MAX
                || !item.bytes().all(|b| b.is_ascii_graphic())
            {
                Reply::Denied {
                    reason: format!(
                        "item {} is not 1 to {ITEM_MAX} printable characters with no space",
                        echo(&item)
                    ),
                }
            } else {
                shared.report(event, &principal, ClientReport::Delivered { item_id: item })
            }
        }
        Op::NoticeUncertain {
            from,
            event,
            reason,
        } => {
            let authorized = shared.authorize_from("notice-uncertain", &from, conn);
            let principal = match authorized {
                Ok(principal) => principal,
                Err(reply) => return conn.send(&reply),
            };
            if reason.trim().is_empty() || reason.len() > REASON_MAX {
                Reply::Denied {
                    reason: format!("a reason needs 1 to {REASON_MAX} characters"),
                }
            } else {
                shared.report(event, &principal, ClientReport::Uncertain { reason })
            }
        }
        Op::OperatorAct {
            credential,
            holder,
            action,
            id,
            reason,
            pid,
        } => {
            let ask = operator_act::Ask {
                credential: &credential,
                holder: &holder,
                action,
                id,
                reason: &reason,
                pid,
            };
            shared.operator_act(&ask, conn)
        }
    };
    conn.send(&reply)
}

/// Run `meta`'s end when a cancel with `reason` already ended it, recorded or not.
fn cancelled_end(inner: &Inner, meta: &Meta, reason: &str) -> Option<Reply> {
    match inner.unrecorded.get(&meta.id) {
        Some(end) => {
            let ours = end.reason.as_deref().is_some_and(|r| r.starts_with(reason));
            (end.state == State::Cancelled && ours).then(|| end.reply(meta))
        }
        None => {
            let ours = meta.reason.as_deref() == Some(reason);
            (meta.state == State::Cancelled && ours).then(|| end_reply(meta))
        }
    }
}

/// The principal of the lane named `lane`: its holder and session are the lane's folder name, and
/// it has no grant, so no operator's run matches it ([`grants_match`]).
fn lane_principal(lane: String) -> Principal {
    Principal {
        session_id: lane.clone(),
        holder: lane,
        grant: None,
    }
}

/// Whether `principal` may see run `meta`: its session submitted the run under a grant of the
/// same authority.
fn owns(principal: &Principal, meta: &Meta) -> bool {
    meta.owned_by(&principal.session_id, principal.grant.as_ref())
}

/// The rows of the runs `principal` may see, and how many other runs there are.
fn own_rows<'a>(
    runs: impl Iterator<Item = &'a Meta>,
    principal: &Principal,
    now: u64,
) -> (Vec<RunRow>, usize) {
    let mut rows = Vec::new();
    let mut others = 0;
    for meta in runs {
        if owns(principal, meta) {
            rows.push(requester_text::row(meta, now));
        } else {
            others += 1;
        }
    }
    (rows, others)
}

/// Fails, once per state folder, the owed notices of runs whose holder is no lane and no operator
/// ([`Outbox::settle_no_owner`]), with one audit line for each. The lanes are the folder names of
/// the worktrees git lists, read as a lane's identity is ([`Request::lane_probe`]). When that read
/// fails, nothing is settled and the next open tries again.
fn settle_no_owner(
    audit: &Audit,
    outbox: &mut Outbox,
    config: &Config,
    facts: &dyn FactsReader,
    now: u64,
) {
    // The state folder is no worktree, so the probe binds nothing and reads no checkout's files.
    let probe = Request::lane_probe(&config.state_dir);
    let read = match panic::catch_unwind(AssertUnwindSafe(|| facts.read(config, &probe))) {
        Ok(read) if !read.identity_unreadable => read,
        Ok(read) => {
            let why = read.unreadable.join("; ");
            audit.write(
                "notice-owners-unread",
                json!({ "error": cut_to(&why, AUDIT_DETAIL_MAX) }),
            );
            return;
        }
        Err(_) => {
            audit.write(
                "notice-owners-unread",
                json!({ "error": "reading the worktree list panicked" }),
            );
            return;
        }
    };
    let lanes: HashSet<&str> = read
        .worktrees
        .iter()
        .filter(|tree| **tree != read.main_checkout)
        .filter_map(|tree| tree.file_name()?.to_str())
        .collect();
    let known = |holder: &str| lanes.contains(holder) || config.operators.contains_key(holder);
    match outbox.settle_no_owner(known, now) {
        Ok(None) => {}
        Ok(Some(failed)) => {
            for (id, event, holder) in failed {
                audit.write(
                    "notice-no-owner",
                    json!({
                        "id": id.to_string(),
                        "notice": event.0,
                        "holder": holder,
                        "reason": NO_OWNER,
                    }),
                );
            }
        }
        Err(e) => audit.write(
            "notice-error",
            json!({
                "kind": "no-owner",
                "error": cut_to(&format!("{e:#}"), AUDIT_DETAIL_MAX),
            }),
        ),
    }
}

/// Writes the one audit line of a run record that was set aside because it does not parse.
fn audit_unreadable(audit: &Audit, bad: &Unreadable) {
    audit.write(
        "record-unreadable",
        json!({
            "id": bad.id.to_string(),
            "holder": bad.owner.as_ref().map(|(holder, _)| holder),
            "key": bad.owner.as_ref().map(|(_, key)| key),
            "path": cut_to(&bad.path.display().to_string(), AUDIT_DETAIL_MAX),
            "error": cut_to(&bad.error, AUDIT_DETAIL_MAX),
        }),
    );
}

/// Writes each notices file the outbox has set apart to the audit log once, with its path.
fn report_broken(audit: &Audit, outbox: &Outbox, seen: &mut HashSet<PathBuf>) {
    match outbox.broken() {
        Ok(broken) => {
            for file in broken {
                if seen.insert(file.path.clone()) {
                    audit.write(
                        "notice-file-broken",
                        json!({
                            "path": file.path.to_string_lossy(),
                            "error": cut_to(&file.error, AUDIT_DETAIL_MAX),
                        }),
                    );
                }
            }
        }
        Err(e) => audit.write(
            "error",
            json!({
                "what": "listing the notices files",
                "error": cut_to(&format!("{e:#}"), AUDIT_DETAIL_MAX),
            }),
        ),
    }
}

fn end_reply(meta: &Meta) -> Reply {
    Reply::End {
        id: meta.id,
        state: meta.state,
        code: meta.code,
        reason: requester_text::reason(meta),
        held: capacity_held(meta),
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

/// `fields` with a denial's operator-only detail, cut to [`AUDIT_DETAIL_MAX`], when it has one.
fn with_detail(fields: Value, detail: Option<String>) -> Value {
    match detail {
        Some(detail) => with(
            &fields,
            json!({ "detail": cut_to(&detail, AUDIT_DETAIL_MAX) }),
        ),
        None => fields,
    }
}

/// The `ended` line's fields for one reading of who held a run's output at its end: each holder's
/// pid and program name and how many more it found, or why it was not read. `holders_scope` says
/// what it read: the output file, not the held pipe.
fn holders_fields(reading: &super::command_runner::HoldersRead) -> Value {
    match reading {
        Ok(holders) => {
            let named: Vec<Value> = holders
                .named
                .iter()
                .map(|holder| json!({ "pid": holder.pid, "program": holder.program }))
                .collect();
            json!({
                "holders": named,
                "holders_more": holders.more,
                "holders_scope": "output file",
            })
        }
        Err(why) => {
            let why = cut_to(why, AUDIT_DETAIL_MAX);
            json!({ "holders": format!("not read ({why})") })
        }
    }
}

/// `base` with `extra`'s fields added.
fn with(base: &Value, extra: Value) -> Value {
    let mut merged = base.clone();
    if let (Value::Object(target), Value::Object(fields)) = (&mut merged, extra) {
        target.extend(fields);
    }
    merged
}

/// Whether `hold` is the gate's hold, alone or with the slots' wait added to it.
fn gate_hold(hold: &str) -> bool {
    hold.strip_prefix(lock_slots::GATE_ON)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with("; "))
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub(super) fn effective_uid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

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
            libc::SOL_LOCAL,
            libc::LOCAL_PEERPID,
            (&raw mut pid).cast(),
            &mut len,
        )
    };
    Ok((uid, (rc == 0).then_some(pid)))
}

/// A run's child as a `spawned` audit line names it: its pid, group and start time.
pub(super) type SpawnedChild = (i32, i32, u64);

/// What the audit says of the child of a run with no record that can be read, as
/// `Audit::spawn_of` reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SpawnRead {
    /// The newest spawn line of the run under its lock's holder and of this store's epoch.
    Found(SpawnedChild),
    /// With no line that matches, the newest spawn line of the run that names no holder, or that
    /// names its holder and another epoch or none: it cannot be tied to this run, so it adds a
    /// check and proves nothing.
    Unmatched(SpawnedChild),
    /// The run of the line that answers ended here and released its slot after that line.
    EndedAfter,
    /// Every file read whole and no line names the run.
    NoneNamed,
    /// A file or a line that may be the run's spawn line cannot be read, with why.
    Unreadable(String),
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
            warn(format_args!(
                "heavy: cannot write the audit log {}: {e}",
                self.path.display()
            ));
        }
    }

    /// What this store's audit says of the child of run `id`, whose slot lock names `holder`,
    /// for a store of epoch `epoch`. It reads the rotated file, then the current one, as bytes,
    /// line by line, so one bad byte spoils only its own line.
    ///
    /// A `spawned` line matches when it names the run, that holder and the store's epoch; the
    /// newest such line answers. A line of another holder is another run of the same number and
    /// is passed over. With no matching line, the newest line of the run that names no holder, or
    /// that names that holder and another epoch or none, answers as [`SpawnRead::Unmatched`]: it
    /// may be this run's, as after a lost counter renewed the epoch, but it cannot be tied to it.
    /// Either answers [`SpawnRead::EndedAfter`] when an `ended` line of the run, under that
    /// holder or none, with no kept slot, comes after it: a run of that number ended here and
    /// released its slot after that line, so the line cannot vouch for the lock's run.
    ///
    /// A line is parsed only when its bytes hold the quoted run id and `spawned` or `ended`, or
    /// an escape that could hide them, or when it could be a cut spawn or end line of the run
    /// ([`may_be_runs_line`]): the files hold up to 32 MiB and are read under the audit lock.
    ///
    /// It answers [`SpawnRead::Unreadable`] when a file cannot be read, when a `spawned` line
    /// that names the run under that holder or none lacks its child, or when a line that does not
    /// parse may be a `spawned` or `ended` line of the run ([`may_be_runs_line`]).
    /// [`SpawnRead::NoneNamed`] only when every file read and no line names the run.
    fn spawn_of(&self, id: RunId, holder: &str, epoch: &str) -> SpawnRead {
        // Held so no rotation moves the file between the two reads.
        let _guard = self.write.lock().unwrap_or_else(|e| e.into_inner());
        let wanted = id.to_string();
        let quoted = format!("\"{wanted}\"");
        let may_name_run = |raw: &[u8]| {
            holds(raw, b"\\")
                || (holds(raw, quoted.as_bytes())
                    && (holds(raw, b"\"spawned\"") || holds(raw, b"\"ended\"")))
        };
        let child = |line: &Value| -> Option<SpawnedChild> {
            let pid = i32::try_from(line["pid"].as_i64()?).ok()?;
            let pgid = i32::try_from(line["pgid"].as_i64()?).ok()?;
            Some((pid, pgid, line["start_time"].as_u64()?))
        };
        // Each read line's place, counted over both files, oldest first.
        let mut at = 0u64;
        let mut named: Option<(u64, SpawnedChild)> = None;
        // The newest line that names no holder, or that names the holder and another epoch or none.
        let mut unmatched: Option<(u64, SpawnedChild)> = None;
        let mut released: Option<u64> = None;
        let of_holder = |line: &Value| {
            line.get("holder")
                .is_none_or(|name| name.as_str() == Some(holder))
        };
        for path in [self.path.with_extension("jsonl.1"), self.path.clone()] {
            let bytes = match fs::read(&path) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) => {
                    return SpawnRead::Unreadable(format!(
                        "{} cannot be read: {e}",
                        path.display()
                    ));
                }
            };
            for (index, raw) in bytes.split(|&b| b == b'\n').enumerate() {
                if raw.is_empty() {
                    continue;
                }
                at += 1;
                if !may_name_run(raw) && !may_be_runs_line(raw, wanted.as_bytes()) {
                    continue;
                }
                let Ok(line) = serde_json::from_slice::<Value>(raw) else {
                    if may_be_runs_line(raw, wanted.as_bytes()) {
                        return SpawnRead::Unreadable(format!(
                            "line {} of {} does not parse and may be a spawn or end line of {wanted}",
                            index + 1,
                            path.display()
                        ));
                    }
                    continue;
                };
                if line["id"] != wanted.as_str() {
                    continue;
                }
                match line["event"].as_str() {
                    Some("spawned") if of_holder(&line) => {
                        let tied = line.get("holder").is_some()
                            && line.get("epoch").and_then(Value::as_str) == Some(epoch);
                        let Some(child) = child(&line) else {
                            return SpawnRead::Unreadable(format!(
                                "line {} of {} is a spawn line of {wanted} with no whole child",
                                index + 1,
                                path.display()
                            ));
                        };
                        if tied {
                            named = Some((at, child));
                        } else {
                            unmatched = Some((at, child));
                        }
                    }
                    Some("ended")
                        if of_holder(&line) && line.get("held").is_none_or(Value::is_null) =>
                    {
                        released = Some(at);
                    }
                    _ => {}
                }
            }
        }
        let ended_after = |spawned: u64| released.is_some_and(|end| end > spawned);
        match (named, unmatched) {
            (Some((spawned, _)), _) | (None, Some((spawned, _))) if ended_after(spawned) => {
                SpawnRead::EndedAfter
            }
            (Some((_, child)), _) => SpawnRead::Found(child),
            (None, Some((_, child))) => SpawnRead::Unmatched(child),
            (None, None) => SpawnRead::NoneNamed,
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

/// How every audit line starts: `Audit::write` puts the time first, then the event, then the
/// event's fields, the run id among them.
const AUDIT_LINE_START: &[u8] = b"{\"time\":";

/// Whether `raw`, an audit line that does not parse, may hold a `spawned` or `ended` line of
/// run `wanted`, the two kinds `Audit::spawn_of` reads. A torn write may be followed on the
/// same line by the next whole line, so each part that starts as a line starts is judged alone.
/// A part is ruled out when its bytes, as read, cannot be such a line: its event, whole or cut,
/// cannot be `spawned` or `ended`, or its run id, whole or cut, cannot be `wanted`. A part cut before
/// its event or its id proves nothing, so it may be one. A value runs to the first byte it cannot
/// hold ([`field_value`]), so a tear followed by a zero-filled tail is judged as a tear at the
/// end of the line. A tear followed by bytes a value can hold cannot be told from the value. The
/// joined bytes are read as the value: a whole one when a quote follows (a cut `r1` and a
/// following `2"` read as `r12`), a cut one otherwise. Either way the part is judged by those
/// bytes, so such a part of run `r1` can be ruled out.
fn may_be_runs_line(raw: &[u8], wanted: &[u8]) -> bool {
    let starts: Vec<usize> = std::iter::once(0)
        .chain((1..raw.len()).filter(|&at| raw[at..].starts_with(AUDIT_LINE_START)))
        .collect();
    let could_be = |value: Option<(&[u8], bool)>, of: &[u8]| match value {
        Some((value, true)) => value == of,
        Some((value, false)) => of.starts_with(value),
        None => true,
    };
    starts.iter().enumerate().any(|(n, &start)| {
        let part = &raw[start..starts.get(n + 1).copied().unwrap_or(raw.len())];
        let event = field_value(part, b"\"event\":\"");
        could_be(field_value(part, b"\"id\":\""), wanted)
            && [&b"spawned"[..], b"ended"]
                .into_iter()
                .any(|kind| could_be(event, kind))
    })
}

/// Whether `needle` occurs in `hay`.
fn holds(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// The string value that follows the first `key` in `part`, with whether its closing quote is
/// there, or `None` when `key` is not. A quote inside a string value is escaped, so the bytes
/// of a key never appear inside a value. The two values read, a run id and an event, hold only
/// ASCII letters, digits, `_` and `-`, so a value is cut at the first other byte: when that byte
/// is not the closing quote, the bytes from it on (a zero-filled tail, say) are not its own. Bytes
/// a value can hold that a tear left after it are read as part of it: nothing in the bytes tells
/// them apart, and a quote after them reads as the value's closing quote.
fn field_value<'a>(part: &'a [u8], key: &[u8]) -> Option<(&'a [u8], bool)> {
    let start = part.windows(key.len()).position(|w| w == key)? + key.len();
    let rest = &part[start..];
    let own = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-';
    Some(match rest.iter().position(|&b| !own(b)) {
        Some(end) => (&rest[..end], rest[end] == b'"'),
        None => (rest, false),
    })
}

// The admission's partial-write failures, through the store's test-only write seam.
#[cfg(test)]
mod admission_tests;

// The console's reconcile over the admission tests' harness and the store's write seams.
#[cfg(test)]
mod reconcile_tests;

#[cfg(test)]
mod claim_reply_tests;

// Where a lane's notices go, by the owner its folder's branch has, over the admission tests'
// harness.
#[cfg(test)]
mod lane_owner_tests;

// A runner's spawn record and a cancelled end, over the admission tests' harness.
#[cfg(test)]
mod spawned_tests;

// A start whose spawn the runner did not attempt, or could not vouch for, over the admission
// tests' harness.
#[cfg(test)]
mod refused_tests;

// The production lock-folder slots under an owned lock root, over the admission tests' harness.
#[cfg(test)]
mod lock_slots_tests;

// Each run's owned CARGO_HOME and HOME, over the admission tests' harness.
#[cfg(test)]
mod home_tests;

// A state folder an older service wrote, opened again, over the admission tests' harness.
#[cfg(test)]
mod upgrade_tests;

// A private service's stop against the scheduler's start decision, over the admission tests'
// harness.
#[cfg(test)]
mod stop_tests;

// A queued run's grant asked about just before its start, over the admission tests' harness.
#[cfg(test)]
mod grant_tests;

// Operator jobs started by name with real sh children, over the admission tests' harness.
#[cfg(test)]
mod operator_job_tests;

// The console's reconcile of a run a restart found live, over the admission tests' harness.
#[cfg(test)]
mod restart_reconcile_tests;

// A session's cancel of its own queued run, over the admission tests' harness.
#[cfg(test)]
mod cancel_tests;

// The scheduler's own free of a leftover claim, over the admission tests' harness.
#[cfg(test)]
mod leftover_tick_tests;

// An operator's acts over the socket, over the admission tests' harness and the operator job
// tests' setups.
#[cfg(test)]
mod operator_act_tests;
#[cfg(test)]
mod overdue_tests;

// Every slot lost to claims no end freed, over the admission tests' harness.
#[cfg(test)]
mod lost_slots_tests;

// One table of every state this service's code can leave at a restart, each walked and bounded.
#[cfg(test)]
mod restart_state_tests;

// Quit with drain and force quit, over the admission tests' harness and the operator job tests'
// setups.
#[cfg(test)]
mod quit_tests;

#[cfg(test)]
mod keep_tests {
    use super::NO_SUCH_RUN;
    use crate::heavy_queue::store::RUN_KEEP_HOURS;

    #[test]
    fn the_no_such_run_denial_names_the_sweeps_limit() {
        let limit = format!("removed {RUN_KEEP_HOURS} hours after its end");
        assert!(NO_SUCH_RUN.ends_with(&limit), "{NO_SUCH_RUN}");
    }
}

// The run limit beside a live beside operator job, over the admission tests' harness and the
// operator job tests' setups.
#[cfg(test)]
mod beside_limit_tests;

// The weight cap, over the admission tests' harness and the beside limit tests' slots.
#[cfg(test)]
mod weight_tests;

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

    /// A `spawned` line of run `id` under `holder` (none when empty) and `epoch` (none when
    /// empty), naming `pid` as its child and group, in the order `Audit::write` and
    /// `Completion::spawned` write its fields: the time first.
    fn spawned(id: &str, holder: &str, epoch: &str, pid: i32) -> String {
        let mut line = Map::new();
        line.insert("time".into(), json!(5));
        line.insert("event".into(), json!("spawned"));
        line.insert("id".into(), json!(id));
        if !holder.is_empty() {
            line.insert("holder".into(), json!(holder));
        }
        if !epoch.is_empty() {
            line.insert("epoch".into(), json!(epoch));
        }
        line.insert("pid".into(), json!(pid));
        line.insert("pgid".into(), json!(pid));
        line.insert("start_time".into(), json!(7));
        Value::Object(line).to_string()
    }

    /// An audit under a new folder whose rotated and current files hold `rotated` and `current`.
    fn audit_of(rotated: &[u8], current: &[u8]) -> (tempfile::TempDir, Audit) {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(format!("{AUDIT_FILE}.1")), rotated).unwrap();
        fs::write(dir.path().join(AUDIT_FILE), current).unwrap();
        let audit = Audit::new(dir.path());
        (dir, audit)
    }

    const EPOCH: &str = "e1";

    #[test]
    fn a_runs_spawn_is_read_from_its_newest_matching_spawned_line_in_the_current_or_rotated_audit()
    {
        // The rotated file holds r1's line, which names its holder and no epoch, and r2's; the
        // current one a newer line of r2's, then a newer one of bo's r2, a newer one of ada's r2 of
        // another epoch, a still newer r2 line and a line of r5 that name no holder, and of r3 a
        // line that names no holder, then a newer one of ada's of another epoch.
        let rotated = format!(
            "{}\n{}\n",
            spawned("r1", "ada", "", 11),
            spawned("r2", "ada", EPOCH, 21)
        );
        let current = format!(
            "{}\n{}\n{}\n{}\n{}\n{}\n",
            spawned("r2", "ada", EPOCH, 22),
            spawned("r2", "bo", EPOCH, 23),
            spawned("r2", "ada", "e0", 25),
            spawned("r2", "", "", 24),
            json!({ "event": "ended", "id": "r1", "holder": "bo", "held": null }),
            spawned("r5", "", "", 51)
        ) + &format!(
            "{}\n{}\n",
            spawned("r3", "", "", 31),
            spawned("r3", "ada", "e0", 32)
        );
        let (_dir, audit) = audit_of(rotated.as_bytes(), current.as_bytes());
        let read = |id: u64, holder: &str| audit.spawn_of(RunId(id), holder, EPOCH);
        assert_eq!(
            read(2, "ada"),
            SpawnRead::Found((22, 22, 7)),
            "the newest line of its holder and epoch, before one of another epoch or no holder"
        );
        assert_eq!(
            read(2, "bo"),
            SpawnRead::Found((23, 23, 7)),
            "the other holder's"
        );
        assert_eq!(
            read(1, "ada"),
            SpawnRead::Unmatched((11, 11, 7)),
            "from the rotated file: a line that names no epoch is not tied; another holder's end \
             is not its own"
        );
        assert_eq!(
            read(1, "bo"),
            SpawnRead::NoneNamed,
            "another holder's line answers nothing"
        );
        assert_eq!(read(4, "ada"), SpawnRead::NoneNamed, "no line names it");
        assert_eq!(
            read(5, "ada"),
            SpawnRead::Unmatched((51, 51, 7)),
            "with no line of its holder, a line that names no holder is read and proves nothing"
        );
        assert_eq!(
            read(3, "ada"),
            SpawnRead::Unmatched((32, 32, 7)),
            "with no line of its epoch, the newer of its holder's line of another epoch and one that \
             names no holder is read and proves nothing"
        );
        assert_eq!(
            read(3, "bo"),
            SpawnRead::Unmatched((31, 31, 7)),
            "another holder's line of another epoch is passed over"
        );
    }

    #[test]
    fn a_tear_inside_the_id_or_the_event_is_unreadable_whatever_follows_it() {
        let whole = spawned("r4", "ada", EPOCH, 41);
        let next = spawned("r7", "ada", EPOCH, 71);
        let zeros = [0u8; 64];
        let torn_id = b"{\"time\":5,\"event\":\"spawned\",\"id\":\"r1".as_slice();
        let torn_event = b"{\"time\":5,\"event\":\"spa".as_slice();
        let tails: [(&str, Vec<u8>); 4] = [
            ("a zero-filled tail", zeros.to_vec()),
            ("a tail of 0xFF bytes", [0xFFu8; 64].to_vec()),
            (
                "zeros, then the next whole line",
                [&zeros[..], next.as_bytes()].concat(),
            ),
            ("the next whole line", next.as_bytes().to_vec()),
        ];
        for (what, tail) in &tails {
            let audit_with = |torn: &[u8]| {
                let current: Vec<u8> = [
                    format!("{whole}\n").as_bytes(),
                    torn,
                    tail.as_slice(),
                    b"\n".as_slice(),
                ]
                .concat();
                audit_of(b"", &current)
            };
            let unreadable = |audit: &Audit, id: u64| {
                let read = audit.spawn_of(RunId(id), "ada", EPOCH);
                assert!(
                    matches!(&read, SpawnRead::Unreadable(why) if why.contains("line 2 of")),
                    "{what}: r{id}: {read:?}"
                );
            };

            // A tear inside the id may be any run whose id starts with the bytes it kept.
            let (_dir, audit) = audit_with(torn_id);
            for id in [1, 12] {
                unreadable(&audit, id);
            }
            assert_eq!(
                audit.spawn_of(RunId(4), "ada", EPOCH),
                SpawnRead::Found((41, 41, 7)),
                "{what}: its cut id cannot be r4's"
            );

            // A tear inside the event, before the id, may be any run's.
            let (_dir, audit) = audit_with(torn_event);
            for id in [1, 4] {
                unreadable(&audit, id);
            }
        }
    }

    #[test]
    fn a_spawn_line_that_may_be_the_runs_and_cannot_be_read_makes_the_audit_unreadable() {
        // A line cut short that names a spawn, of a run it no longer names whole.
        let (_dir, audit) = audit_of(
            b"",
            format!(
                "{}\n{{\"event\":\"spawned\",\"holder\":\"ada\",\"id\":\"r1",
                spawned("r4", "ada", EPOCH, 41)
            )
            .as_bytes(),
        );
        for id in [1, 12] {
            let read = audit.spawn_of(RunId(id), "ada", EPOCH);
            assert!(
                matches!(&read, SpawnRead::Unreadable(why) if why.contains("line 2 of")),
                "r{id}: {read:?}"
            );
        }
        // Its cut id cannot be r4's.
        assert_eq!(
            audit.spawn_of(RunId(4), "ada", EPOCH),
            SpawnRead::Found((41, 41, 7))
        );

        // A spawn line cut after its whole id is only that run's.
        let (_dir, audit) = audit_of(
            b"",
            format!(
                "{}\n{{\"time\":5,\"event\":\"spawned\",\"id\":\"r9\",\"pid\":\n",
                spawned("r4", "ada", EPOCH, 41)
            )
            .as_bytes(),
        );
        assert_eq!(
            audit.spawn_of(RunId(4), "ada", EPOCH),
            SpawnRead::Found((41, 41, 7))
        );
        let read = audit.spawn_of(RunId(9), "ada", EPOCH);
        assert!(matches!(&read, SpawnRead::Unreadable(_)), "{read:?}");

        // A line cut before its event, or before the id of a spawn, may be any run's, even when
        // the next whole line follows it on the same line.
        for torn in [
            "{\"time\":5,\"ev",
            "{\"time\":5,\"event\":\"spa{\"time\":6,\"event\":\"ended\",\"id\":\"r9\"}",
        ] {
            let (_dir, audit) = audit_of(
                b"",
                format!("{}\n{torn}\n", spawned("r4", "ada", EPOCH, 41)).as_bytes(),
            );
            let read = audit.spawn_of(RunId(4), "ada", EPOCH);
            assert!(
                matches!(&read, SpawnRead::Unreadable(why) if why.contains("line 2 of")),
                "{torn}: {read:?}"
            );
        }

        // One byte that is not UTF-8 spoils only its own line, which names r3 whole.
        let mut current = b"{\"event\":\"ended\",\"id\":\"r3\",\"reason\":\"".to_vec();
        current.extend_from_slice(b"\xff\"}\n");
        current.extend_from_slice(format!("{}\n", spawned("r4", "ada", EPOCH, 41)).as_bytes());
        // A line cut inside an event that is neither a spawn nor an end cannot be either.
        current.extend_from_slice(b"{\"event\":\"conn");
        let (_dir, audit) = audit_of(b"", &current);
        let read = audit.spawn_of(RunId(3), "ada", EPOCH);
        assert!(
            matches!(&read, SpawnRead::Unreadable(why) if why.contains("line 1 of")),
            "{read:?}"
        );
        assert_eq!(
            audit.spawn_of(RunId(4), "ada", EPOCH),
            SpawnRead::Found((41, 41, 7))
        );

        // A whole spawn line of the run under its holder with no whole child.
        let broken = json!({ "event": "spawned", "id": "r6", "holder": "ada", "pid": "x" });
        let (_dir, audit) = audit_of(b"", format!("{broken}\n").as_bytes());
        let read = audit.spawn_of(RunId(6), "ada", EPOCH);
        assert!(
            matches!(&read, SpawnRead::Unreadable(why) if why.contains("no whole child")),
            "{read:?}"
        );
        assert_eq!(audit.spawn_of(RunId(6), "bo", EPOCH), SpawnRead::NoneNamed);

        // A file that cannot be read: the current audit is a folder.
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(AUDIT_FILE)).unwrap();
        let read = Audit::new(dir.path()).spawn_of(RunId(1), "ada", EPOCH);
        assert!(
            matches!(&read, SpawnRead::Unreadable(why) if why.contains("cannot be read")),
            "{read:?}"
        );

        // A missing file is no line, not an unreadable one.
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            Audit::new(dir.path()).spawn_of(RunId(1), "ada", EPOCH),
            SpawnRead::NoneNamed
        );
    }

    #[test]
    fn a_spawn_line_whose_run_then_ended_here_with_its_slot_released_answers_for_no_lock() {
        let ended = |id: &str, holder: &str, held: Value| {
            json!({ "event": "ended", "id": id, "holder": holder, "held": held }).to_string()
        };
        let current = [
            // r1: ended with its slot released, then a line of it that names no holder.
            ended("r1", "ada", Value::Null),
            spawned("r1", "", "", 11),
            // r2: a line that names no holder, then its end with the slot released.
            spawned("r2", "", "", 21),
            ended("r2", "ada", Value::Null),
            // r3: its holder's line, then its end with the slot released.
            spawned("r3", "ada", EPOCH, 31),
            ended("r3", "ada", Value::Null),
            // r4: its holder's line, then an end that kept its slot, and another holder's end.
            spawned("r4", "ada", EPOCH, 41),
            ended("r4", "ada", json!("group-live")),
            ended("r4", "bo", Value::Null),
        ]
        .join("\n")
            + "\n";
        let (_dir, audit) = audit_of(b"", current.as_bytes());
        let read = |id: u64| audit.spawn_of(RunId(id), "ada", EPOCH);
        assert_eq!(
            read(1),
            SpawnRead::Unmatched((11, 11, 7)),
            "an end before the line"
        );
        assert_eq!(
            read(2),
            SpawnRead::EndedAfter,
            "an unnamed line, then the end"
        );
        assert_eq!(
            read(3),
            SpawnRead::EndedAfter,
            "its holder's line, then the end"
        );
        assert_eq!(
            read(4),
            SpawnRead::Found((41, 41, 7)),
            "an end that kept the slot, or another holder's end, leaves the lock the run's"
        );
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
