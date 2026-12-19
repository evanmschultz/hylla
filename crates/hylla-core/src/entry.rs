//! The daemon's entries with the core's host, and the hook that starts the host.

use std::ffi::OsString;
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hylla_config::{DataDirs, account_from_passwd};
use hylla_runtime::audit_retention::AuditRetention;
use hylla_runtime::core_host::{
    CallKind, CoreHost, CoreRegistry, ForkLock, HostConfig, HostLimits, HostReport, StartGate,
    SystemClock,
};
use hylla_runtime::one_line::OneLine;
use hylla_sessions::serve::{Kept, ServeHook, Start, app_entry_with, main_from_with};

use crate::ingest_ask::{IngestAsks, NotWired};
use crate::ingest_host::{self, IngestHost};
use crate::launch_ask::{AccountFn, Asks};
use crate::settings_starts::RecordJob;
use crate::terminal_end;

/// The longest the host sleeps when no piece asked for a time. It bounds how late a tick comes
/// after the machine wakes from sleep.
const LONGEST_SLEEP: Duration = Duration::from_secs(60);

/// How long one call runs before the log says it is overdue: room for a start-up pass over a
/// large data folder, short enough that a stuck call shows within minutes.
const PIECE_LIMIT: Duration = Duration::from_secs(120);

/// How long the host's own thread waits for its tasks after a stop. The daemon never waits on it.
const SHUTDOWN_LIMIT: Duration = Duration::from_secs(2);

/// The host's limits in the daemon.
const LIMITS: HostLimits = HostLimits {
    longest_sleep: LONGEST_SLEEP,
    piece_limit: PIECE_LIMIT,
    shutdown_limit: SHUTDOWN_LIMIT,
};

/// The start of every line the host writes to the daemon's log.
const LINE_START: &str = "hylla-core: host";

/// The most characters of a report a log line keeps, so one piece's long words cannot flood the
/// daemon's log. They are counted before any is escaped; those of a note's line that is already
/// written by the rule are counted as written.
const LINE_CAP: usize = 1000;

/// The longest a new host's own thread waits for the starter to keep it, or give it up, before
/// it decides whether to call its pieces. The starter does so as soon as its start returns.
const KEEP_WAIT: Duration = Duration::from_secs(2);

/// How long the starter waits after the host's first failed start before it tries again.
const FIRST_WAIT: Duration = Duration::from_secs(1);

/// What each wait between two starts is multiplied by for the next one.
const WAIT_FACTOR: u32 = 2;

/// The longest wait between two starts.
const LONGEST_WAIT: Duration = Duration::from_secs(60);

/// The most starts the starter tries. The waits between them are 1, 2, 4, 8, 16, 32 and 60 s, so
/// the last try comes about two minutes after the first.
const TRIES: u32 = 8;

/// How the daemon tries the host's start again.
const BACKOFF: Backoff = Backoff {
    first: FIRST_WAIT,
    factor: WAIT_FACTOR,
    cap: LONGEST_WAIT,
    tries: TRIES,
};

/// How often, and how far apart, the host's start is tried.
#[doc(hidden)]
#[derive(Debug, Clone, Copy)]
pub struct Backoff {
    /// The wait after the first failed try.
    pub first: Duration,
    /// What each wait is multiplied by for the next one.
    pub factor: u32,
    /// The longest wait.
    pub cap: Duration,
    /// The most tries. 0 counts as 1.
    pub tries: u32,
}

/// The function that starts the host: `CoreHost::spawn_gated` in the daemon, another in a test.
/// It passes the gate it is given on to the host.
#[doc(hidden)]
pub type SpawnFn =
    Box<dyn FnMut(CoreRegistry, HostConfig, StartGate) -> io::Result<CoreHost> + Send>;

/// The daemon's command line with the core's host: [`hylla_sessions::serve::main_from`], with
/// [`core_hook`] run before the daemon serves.
///
/// The daemon program the installed app carries calls it.
pub fn main_from(args: impl IntoIterator<Item = OsString>) -> ExitCode {
    main_from_with(args, Some(core_hook()))
}

/// An app's entry with the core's host: [`hylla_sessions::serve::app_entry`], with
/// [`core_hook`] run before the daemon serves.
///
/// The installed app calls it first. Started as the daemon with `serve`, the app serves with the
/// host. On a take-over it becomes the daemon's own program first, which starts the host through
/// [`main_from`].
pub fn app_entry(argv: &[OsString]) -> Option<ExitCode> {
    app_entry_with(argv, Some(core_hook()))
}

/// The hook that starts the core's host inside the daemon. It returns at once with what the
/// daemon keeps, and the host starts on a thread of its own.
///
/// The starter keeps the socket the daemon serves, as the hook's context names it, and each try's
/// started line names it. A daemon that took over has an empty environment, so a piece that needs
/// the core's files finds them from this path, never from the environment: the pieces are given
/// the data root the socket sits in where they are registered. The host itself holds no copy.
///
/// The host runs the audit retention ([`AuditRetention`]): at its start and once a day it prunes
/// the data root's `audit.db` by the declared `audit.retention_days`. A socket that is not a data
/// root's registers no retention; one line says so.
///
/// A start that fails is one line in the daemon's log and is tried again after a wait. The wait
/// is 1 s at first, doubles after each try, and is at most 60 s. There are at most 8 tries, about
/// two minutes in all. After the last one, one line says the daemon serves without a core host
/// until it restarts, and nothing is tried again. Limits the host refuses never pass, so that
/// error ends the tries at the first. Dropping what the daemon keeps stops the tries and tells a
/// started host to stop, and waits for neither.
///
/// The hook also sets the daemon's launch handler. While the host runs, a launch ask opens a tab
/// and launches an agent of a stored type in it, as the account this process runs as; while no
/// host runs, the ask is refused before anything is made. The handler holds no share of the host.
///
/// The hook also starts the daemon's ingest host ([`crate::ingest_host`]): one pool of language
/// servers and one runtime for the daemon's life, which first ends the recorded servers of a gone
/// daemon on the same data root. Dropping what the daemon keeps closes the servers the pool
/// holds, within the daemon's bound on that drop. While the ingest host runs, the hook sets the
/// daemon's ingest handler ([`IngestAsks`]), which holds no share of the host's pool.
///
/// The hook also sets the daemon's exit handler, once the host's start has settled: when a
/// terminal ends, the record of the agent that holds it is ended on the host's runtime, so its
/// name is free again. The daemon keeps the ends told before then for it. It holds no share of
/// the host either; while none runs, the end is one log line and the record stays. A daemon
/// whose data root cannot be found gets a handler that writes one line per end saying why its
/// record cannot be written.
///
/// The installed app and its daemon program run this hook through [`main_from`] and
/// [`app_entry`].
#[must_use]
pub fn core_hook() -> ServeHook {
    core_hook_with(LIMITS)
}

/// [`core_hook`] with the host's limits given, so a test can give limits the host refuses.
#[doc(hidden)]
#[must_use]
pub fn core_hook_with(limits: HostLimits) -> ServeHook {
    core_hook_with_account(limits, Arc::new(account_from_passwd))
}

/// [`core_hook_with`] with the account a launch runs its agent as given, so a test can give one
/// whose home folder and login shell are its own.
///
/// Besides the host, the hook sets the daemon's launch handler: each launch ask opens a tab and
/// launches an agent in it while the host runs, and is refused while it does not. The handler
/// holds no share of the host, so a host the daemon dropped is not kept alive by it. It sets
/// the exit handler and the ended handler, which end agent records and mark their board duties
/// (see `terminal_end`). It also starts the ingest host.
#[doc(hidden)]
#[must_use]
pub fn core_hook_with_account(limits: HostLimits, account: AccountFn) -> ServeHook {
    ServeHook::new(move |context| {
        let host = kept_host(
            context.start(),
            context.socket().to_owned(),
            context.fork_lock(),
            context.log_sink(),
            limits,
        );
        let asks = Asks::new(
            host.runtimes(),
            context.socket().to_owned(),
            context.log_sink(),
            context.fork_lock(),
            account,
        );
        if context
            .launch_slot()
            .answer_with(asks.clone().into_handler())
            .is_err()
        {
            (context.log_sink())(
                "hylla-core: a launch handler was already set; this one is not used",
            );
        }
        if context
            .terminal_start_slot()
            .answer_with(Box::new(asks))
            .is_err()
        {
            (context.log_sink())(
                "hylla-core: a terminal start handler was already set; this one is not used",
            );
        }
        match terminal_end::Stored::of(context.socket()) {
            Ok(records) => terminal_end::answer_once_settled(
                &host,
                context.exit_slot(),
                &context.ended_slot(),
                records,
                context.log_sink(),
            ),
            Err(why) => {
                terminal_end::set_ended(
                    &context.ended_slot(),
                    terminal_end::unwritable_ended(why.clone()),
                    context.log_sink(),
                );
                terminal_end::set(
                    &context.exit_slot(),
                    terminal_end::unwritable(why, context.log_sink()),
                    context.log_sink(),
                );
            }
        }
        if let Err(why) = DataDirs::of_terminal_sessions_socket(context.socket()) {
            (context.log_sink())(&format!(
                "hylla-core: audit retention does not run: no data root: {}",
                OneLine::cut_at(&why.to_string(), LINE_CAP)
            ));
        }
        let ingest = ingest_host::in_daemon(context.socket(), context.log_sink());
        if let Some(host) = &ingest {
            let asks = IngestAsks::new(host, Arc::new(NotWired), context.log_sink());
            if context
                .ingest_slot()
                .answer_with(asks.into_handler())
                .is_err()
            {
                (context.log_sink())(
                    "hylla-core: an ingest handler was already set; this one is not used",
                );
            }
        }
        let kept: Kept = Box::new(CoreKept {
            _host: host,
            _ingest: ingest,
        });
        Some(kept)
    })
}

/// What the core's hook gives the daemon to keep. Its fields drop in order: the core's host is
/// told to stop, which returns at once, then the ingest host closes its language servers within
/// its own bound.
struct CoreKept {
    _host: KeptHost,
    _ingest: Option<IngestHost>,
}

/// Starts the core's host in a daemon that came in by `start`, serves `socket` and whose forks
/// hold `fork_lock`, with the daemon's own tries. The host writes one line to `sink` for each
/// thing it reports; see [`kept_host_with`].
#[doc(hidden)]
#[must_use]
pub fn kept_host(
    start: Start,
    socket: PathBuf,
    fork_lock: &'static Mutex<()>,
    sink: fn(&str),
    limits: HostLimits,
) -> KeptHost {
    kept_host_with(
        start,
        socket,
        fork_lock,
        sink,
        limits,
        BACKOFF,
        KEEP_WAIT,
        daemon_spawn(),
    )
}

/// How the daemon starts its host.
#[cfg(not(feature = "start-fault"))]
fn daemon_spawn() -> SpawnFn {
    Box::new(CoreHost::spawn_gated)
}

/// How the daemon starts its host, in a build with the `start-fault` feature: the start panics
/// when [`hylla_config::sessions_env::core_start_fault_panics`] says so, inside the starter's
/// catch. A shipped build is made without the feature, so it holds neither the variable's name
/// nor this panic.
#[cfg(feature = "start-fault")]
fn daemon_spawn() -> SpawnFn {
    Box::new(
        |registry: CoreRegistry, config: HostConfig, gate: StartGate| {
            if hylla_config::sessions_env::core_start_fault_panics() {
                panic!("hylla-core: the start fault panics the host's start");
            }
            CoreHost::spawn_gated(registry, config, gate)
        },
    )
}

/// Starts a thread that starts the host through `spawn`, tried as `backoff` says, and returns
/// the handle at once, before the first try.
///
/// A started host waits at most `keep_wait` for the starter to keep it before it calls its pieces.
/// A host not kept by then calls none, is not kept, and one line says the daemon serves without
/// it.
///
/// Each failed try is one line to `sink`. An `InvalidInput` error means the host refused its
/// limits or its registry, which no later try changes: its line says the daemon serves without the
/// host, and the tries end. Any other error, a runtime or a thread that could not be made, is tried
/// again until the tries run out; then one last line says so. A thread for the tries that cannot
/// be made is one line too, and no host.
#[doc(hidden)]
#[must_use]
#[expect(
    clippy::too_many_arguments,
    reason = "a test seam: each argument is one thing a test replaces"
)]
pub fn kept_host_with(
    start: Start,
    socket: PathBuf,
    fork_lock: &'static Mutex<()>,
    sink: fn(&str),
    limits: HostLimits,
    backoff: Backoff,
    keep_wait: Duration,
    spawn: SpawnFn,
) -> KeptHost {
    let shared = Arc::new(Shared::default());
    let starter = Starter {
        shared: Arc::clone(&shared),
        start,
        socket,
        fork_lock,
        sink,
        limits,
        backoff,
        keep_wait,
        spawn,
    };
    let spawned = thread::Builder::new()
        .name("hylla-core-host-start".to_owned())
        .spawn(move || starter.run());
    if let Err(error) = spawned {
        sink(&log_line(&format!(
            "did not start; serving without it: no thread to start it on: {error}"
        )));
        shared.end();
    }
    KeptHost { shared }
}

/// What the core's hook gives the daemon to keep: the host once it has started, and a stop for
/// the tries while it has not.
///
/// Dropping it returns at once. It stops the tries: no try starts after it, and a try already
/// running writes at most its own line. It tells a host it holds to stop, and waits for neither.
/// A host that a try running at the drop starts calls none of its pieces: it writes one line that
/// says it did not start, and ends. So an old daemon's late host runs no piece. A host the handle
/// held before the drop may already be in its start round when the drop comes; it stops at its
/// next look at the stop. Nothing at the store yet keeps such a host from writing beside a new
/// daemon's owner.
#[doc(hidden)]
pub struct KeptHost {
    shared: Arc<Shared>,
}

/// Where the host's start stands, as [`KeptHost::settled_within`] sees it.
#[doc(hidden)]
pub enum HostState {
    /// The start is still being tried.
    Trying,
    /// The host runs, over this fork lock.
    Hosting(ForkLock),
    /// The tries ended with no host.
    Without,
}

impl KeptHost {
    /// Finds the host's runtime for a launch, without keeping the host alive.
    pub(crate) fn runtimes(&self) -> Runtimes {
        Runtimes(Arc::downgrade(&self.shared))
    }

    /// Runs `then` once the tries have ended, with a host or without: at once, on this thread,
    /// when they already have, else on the starter's thread as they end, after a started host is
    /// kept. It never runs once the handle is dropped first. A second call replaces the first's
    /// `then` while the tries go on.
    pub(crate) fn when_settled(&self, then: Settled) {
        let mut state = self.shared.lock();
        if state.ended {
            drop(state);
            then();
        } else {
            state.settled = Some(then);
        }
    }

    /// Where the start stands once the tries have ended, or [`HostState::Trying`] when they have
    /// not ended within `limit`.
    #[must_use]
    pub fn settled_within(&self, limit: Duration) -> HostState {
        let (state, _) = self
            .shared
            .changed
            .wait_timeout_while(self.shared.lock(), limit, |state| !state.ended)
            .unwrap_or_else(PoisonError::into_inner);
        match (&state.host, state.ended) {
            (Some(host), _) => HostState::Hosting(host.fork_lock()),
            (None, true) => HostState::Without,
            (None, false) => HostState::Trying,
        }
    }
}

impl Drop for KeptHost {
    fn drop(&mut self) {
        let (host, settled) = {
            let mut state = self.shared.lock();
            state.dropped = true;
            (state.host.take(), state.settled.take())
        };
        self.shared.changed.notify_all();
        // Dropping the host tells it to stop and does not wait.
        drop(host);
        drop(settled);
    }
}

/// Runs a job on the runtime of the host that was running when it was made.
pub(crate) type Runner = Arc<dyn Fn(RecordJob) + Send + Sync>;

/// A weak way to the host's runtime. It holds no share of the host: once the daemon drops
/// what the hook gave it, no runner is found.
#[derive(Clone)]
pub(crate) struct Runtimes(Weak<Shared>);

impl Runtimes {
    /// A terminal ask may arrive as soon as the daemon listens, before the host has started.
    pub(crate) fn runner_within(&self, wait: Duration) -> Option<Runner> {
        let shared = self.0.upgrade()?;
        drop(
            shared
                .changed
                .wait_timeout_while(shared.lock(), wait, |state| !state.ended && !state.dropped)
                .unwrap_or_else(PoisonError::into_inner),
        );
        self.runner()
    }

    /// A runner on the host's runtime, or `None` while no host runs: before it started, after its
    /// tries ended without one, after its loop died, or once the daemon dropped it. The lock is
    /// held only while the runtime's handle is taken.
    pub(crate) fn runner(&self) -> Option<Runner> {
        let shared = self.0.upgrade()?;
        let calls = {
            let state = shared.lock();
            // A host kept after the daemon dropped its handle runs no piece, so it runs no job.
            if state.dropped {
                return None;
            }
            state
                .host
                .as_ref()
                .filter(|host| host.died().is_none())
                .map(CoreHost::handle)?
        };
        Some(Arc::new(move |job: RecordJob| {
            // Each job sends its own answer, so its join handle is not needed.
            drop(calls.spawn(job));
        }))
    }
}

/// What the handle and the starter's thread share. Every choice between them is made under its
/// one lock: the drop sets `dropped` and takes the host; the starter reads `dropped` before each
/// try and after each failed one, and keeps a started host in [`Shared::keep`]; the host's gate
/// reads [`Shared::held_within`]. So a host kept before the drop runs its pieces and is held for
/// the drop to stop. One whose handle was dropped first, or whose gate stopped waiting first, runs
/// none, and its handle is gone once the
/// starter's thread ends and lets go of the last share.
#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    /// Told when the handle is dropped and when the tries end.
    changed: Condvar,
}

#[derive(Default)]
struct State {
    /// The handle is gone: no more tries, and no host is kept.
    dropped: bool,
    /// The tries are over, with a host or without.
    ended: bool,
    /// The host's gate stopped waiting before the starter kept the host, so that host runs no
    /// piece and is not kept.
    given_up: bool,
    host: Option<CoreHost>,
    /// What runs as the tries end; see [`KeptHost::when_settled`].
    settled: Option<Settled>,
}

/// What runs once the host's tries have ended.
pub(crate) type Settled = Box<dyn FnOnce() + Send>;

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn dropped(&self) -> bool {
        self.lock().dropped
    }

    /// Keeps `host` for the handle, unless its gate gave up waiting: then the tries end without a
    /// host, and this returns `false`. When the handle is gone, the starter's thread holds the last
    /// share, so a kept host stops as that thread ends.
    fn keep(&self, host: CoreHost) -> bool {
        let mut state = self.lock();
        state.ended = true;
        let unkept = if state.given_up {
            Some(host)
        } else {
            state.host = Some(host);
            None
        };
        let settled = state.settled.take();
        drop(state);
        self.changed.notify_all();
        let kept = unkept.is_none();
        // An unkept host's loop has already ended, so dropping it here waits for nothing.
        drop(unkept);
        if let Some(then) = settled {
            then();
        }
        kept
    }

    /// Whether the handle holds the host, once the starter has kept it or given it up, or after
    /// `wait` at most. A drop or a keep wakes this at once. `false` when the handle is dropped,
    /// when no host was kept, or when `wait` passed first; then [`Shared::keep`] keeps no host.
    fn held_within(&self, wait: Duration) -> bool {
        let (mut state, _) = self
            .changed
            .wait_timeout_while(self.lock(), wait, |state| !state.ended && !state.dropped)
            .unwrap_or_else(PoisonError::into_inner);
        if !state.ended && !state.dropped {
            state.given_up = true;
        }
        !state.dropped && state.host.is_some()
    }

    /// Marks the tries over with no host.
    fn end(&self) {
        let settled = {
            let mut state = self.lock();
            state.ended = true;
            state.settled.take()
        };
        self.changed.notify_all();
        if let Some(then) = settled {
            then();
        }
    }

    /// Whether the handle is dropped within `wait`. A drop wakes this at once.
    fn dropped_within(&self, wait: Duration) -> bool {
        let (state, _) = self
            .changed
            .wait_timeout_while(self.lock(), wait, |state| !state.dropped)
            .unwrap_or_else(PoisonError::into_inner);
        state.dropped
    }
}

/// What the starter's thread owns.
struct Starter {
    shared: Arc<Shared>,
    start: Start,
    /// The socket the daemon serves: the core's one home of the path. Each try's started line
    /// names it. A piece that needs the data root gets it from here when it is registered.
    socket: PathBuf,
    fork_lock: &'static Mutex<()>,
    sink: fn(&str),
    limits: HostLimits,
    backoff: Backoff,
    keep_wait: Duration,
    spawn: SpawnFn,
}

impl Starter {
    /// Tries the host's start until it starts, the tries run out or the handle is dropped. Lines
    /// are written outside the lock, so a slow log never holds the drop.
    fn run(mut self) {
        let tries = self.backoff.tries.max(1);
        let mut wait = self.backoff.first.min(self.backoff.cap);
        for tried in 1..=tries {
            if self.shared.dropped() {
                return;
            }
            let (config, gate) = (self.config(), self.gate());
            let spawn = &mut self.spawn;
            let pieces = registry(&self.socket, self.fork_lock, self.sink);
            let started = panic::catch_unwind(AssertUnwindSafe(|| spawn(pieces, config, gate)));
            let error = match started {
                Ok(Ok(host)) => {
                    if !self.shared.keep(host) && !self.shared.dropped() {
                        self.say(&format!(
                            "did not start; serving without it: not kept within {:?}",
                            self.keep_wait
                        ));
                    }
                    return;
                }
                Ok(Err(error)) => error,
                // A start that panicked would panic again, so it ends the tries like a refusal.
                Err(_) => {
                    if !self.shared.dropped() {
                        self.say("did not start; serving without it: the start panicked");
                    }
                    self.shared.end();
                    return;
                }
            };
            // The daemon serves no more, so nobody needs another line or try.
            if self.shared.dropped() {
                return;
            }
            if error.kind() == io::ErrorKind::InvalidInput {
                self.say(&format!("did not start; serving without it: {error}"));
                self.shared.end();
                return;
            }
            self.say(&format!("did not start (try {tried} of {tries}): {error}"));
            if tried < tries {
                if self.shared.dropped_within(wait) {
                    return;
                }
                wait = wait
                    .saturating_mul(self.backoff.factor)
                    .min(self.backoff.cap);
            }
        }
        if self.shared.dropped() {
            return;
        }
        self.say(&format!(
            "gave up after {tries} tries; the daemon serves without a core host until it restarts"
        ));
        self.shared.end();
    }

    /// A new config for one try. The host writes one line to the sink for each thing it reports.
    fn config(&self) -> HostConfig {
        let (start, sink, socket) = (self.start, self.sink, self.socket.clone());
        HostConfig {
            limits: self.limits,
            clock: Arc::new(SystemClock),
            report: Box::new(move |report| {
                if let Some(line) = report_line(start, &socket, &report) {
                    sink(&line);
                }
            }),
            fork_lock: ForkLock::over(self.fork_lock),
        }
    }

    /// The gate for one try's host: it may call its pieces only when the handle holds it. A host
    /// whose handle was dropped before the starter kept it calls none.
    fn gate(&self) -> StartGate {
        let (shared, wait) = (Arc::downgrade(&self.shared), self.keep_wait);
        Box::new(move || {
            shared
                .upgrade()
                .is_some_and(|shared| shared.held_within(wait))
        })
    }

    fn say(&self, said: &str) {
        (self.sink)(&log_line(said));
    }
}

/// The pieces the core's host runs, for the daemon that serves `socket`. Each piece of the core
/// registers here. The audit retention needs the data root the socket sits in; a socket that is
/// not a data root's gets none, and the hook has already said so.
fn registry(socket: &Path, fork: &'static Mutex<()>, sink: fn(&str)) -> CoreRegistry {
    let mut registry = CoreRegistry::new();
    if let Ok(dirs) = DataDirs::of_terminal_sessions_socket(socket) {
        Arc::new(AuditRetention::in_data_root(&dirs)).register(&mut registry);
        crate::board_notice::register(&mut registry, dirs, fork, move |line| sink(&log_line(line)));
    }
    registry
}

/// The one line the daemon's log gets for `report`, from a daemon that came in by `start` and
/// serves `socket`, or none for a wake, which each call's own line already dates, and none for a
/// tick that ran, which says what it found by its note. The started line names the socket last,
/// so a path with spaces stays whole at the end of the line.
fn report_line(start: Start, socket: &Path, report: &HostReport) -> Option<String> {
    let said = match report {
        HostReport::Started { at } => {
            format!(
                "started; start={} at_ms={} socket={}",
                start_label(start),
                millis(*at),
                socket.display()
            )
        }
        HostReport::Woke { .. } => return None,
        // A tick that ran says what it found by its note; its wake time is scheduling.
        HostReport::Ran {
            call: CallKind::Tick,
            ..
        } => return None,
        HostReport::Ran {
            piece,
            call,
            wake_at: Some(at),
        } => format!(
            "{piece} {} ran; wake at_ms={}",
            call_label(*call),
            millis(*at)
        ),
        HostReport::Ran {
            piece,
            call,
            wake_at: None,
        } => format!("{piece} {} ran; no wake asked", call_label(*call)),
        HostReport::Noted { piece, call, note } => {
            let head = format!("{piece} {} noted: ", call_label(*call));
            if note.line_is_written() {
                return Some(written_note_line(&head, note.line()));
            }
            format!("{head}{}", note.line())
        }
        HostReport::Failed { piece, call, error } => {
            format!("{piece} {} failed: {error}", call_label(*call))
        }
        HostReport::Panicked {
            piece,
            call,
            message,
        } => format!(
            "{piece} {} panicked: {}",
            call_label(*call),
            message.as_deref().unwrap_or("no message")
        ),
        HostReport::Overdue {
            piece,
            call,
            called_at,
        } => format!(
            "{piece} {} overdue; called at_ms={}",
            call_label(*call),
            millis(*called_at)
        ),
        HostReport::Stopped => "stopped".to_owned(),
        HostReport::NotStarted => {
            "not started; the daemon did not hold it when its pieces were due".to_owned()
        }
    };
    Some(log_line(&said))
}

/// `said` as one line of the daemon's log, after [`LINE_START`], written by the one rule of
/// [`hylla_runtime::one_line`]. `said` is cut first, at [`LINE_CAP`] characters, and a cut line
/// ends with [`hylla_runtime::one_line::CUT_MARK`], so a cut never splits an escape. A line break
/// is written as an escape.
fn log_line(said: &str) -> String {
    format!("{LINE_START} {}", OneLine::cut_at(said, LINE_CAP))
}

/// The log line of a note whose line is already written by the rule of
/// [`hylla_runtime::one_line`]. `head` is escaped by the rule. The note's line is kept as
/// written and only cut, so no escape in it is escaped again and a cut never splits one. The
/// line keeps at most [`LINE_CAP`] characters after [`LINE_START`]: `head` whole, then what
/// room it leaves for the note's line.
fn written_note_line(head: &str, written: &str) -> String {
    let room = LINE_CAP.saturating_sub(head.chars().count());
    format!(
        "{LINE_START} {}{}",
        OneLine::whole(head),
        OneLine::written_cut_at(written, room)
    )
}

fn start_label(start: Start) -> &'static str {
    match start {
        Start::Serve => "serve",
        Start::Import => "import",
    }
}

fn call_label(call: CallKind) -> &'static str {
    match call {
        CallKind::Start => "start",
        CallKind::Tick => "tick",
    }
}

/// Milliseconds since the Unix epoch; a time before it is 0.
fn millis(at: SystemTime) -> u128 {
    at.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis())
}

#[cfg(test)]
mod tests {
    use std::fmt;
    use std::path::PathBuf;

    use hylla_runtime::command_run::{
        CommandRunStoreError, LostMarkRetry, RecordReadError, StartUpPass, UnreadableRun,
    };
    use hylla_runtime::core_host::PieceNote;

    use super::*;

    #[tokio::test]
    async fn board_watch_wakes_every_two_minutes_without_creating_settings() {
        use hylla_runtime::core_host::TestHost;
        use std::time::UNIX_EPOCH;
        static FORK: Mutex<()> = Mutex::new(());
        let root = tempfile::tempdir().expect("root");
        let socket = root.path().join("sessions.sock");
        let dirs = DataDirs::of_terminal_sessions_socket(&socket).expect("data root");
        let mut host = TestHost::new(registry(&socket, &FORK, |_| panic!("no outage")));
        let at = |seconds| UNIX_EPOCH + Duration::from_secs(seconds);
        for (now, wake) in [(0, 120), (60, 120), (119, 120), (120, 240), (90, 210)] {
            assert_eq!(host.tick(at(now)).await.earliest_wake(), Some(at(wake)));
        }
        assert!(!dirs.settings_db.path.exists());
    }

    /// The socket the daemon of these lines serves.
    const SOCKET: &str = "/tmp/hc/s.sock";

    /// A value whose `Display` is the text it holds, as it stands.
    struct AsItStands(String);

    impl fmt::Display for AsItStands {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(&self.0)
        }
    }

    /// The log line of `note`, returned by the tick of the piece `scan`.
    fn noted_line(note: PieceNote) -> String {
        report_line(
            Start::Serve,
            Path::new(SOCKET),
            &HostReport::Noted {
                piece: "scan",
                call: CallKind::Tick,
                note,
            },
        )
        .expect("a note is a line")
    }

    #[test]
    fn a_line_break_in_a_noted_reason_reaches_the_log_with_one_escape() {
        let retry = LostMarkRetry {
            pass_failed: Some(CommandRunStoreError::Io {
                place: PathBuf::from("/runs/x"),
                source: io::Error::other("first\nsecond \\ third"),
            }),
            ..LostMarkRetry::default()
        };

        let line = noted_line(PieceNote::written(retry));

        assert_eq!(
            line,
            concat!(
                "hylla-core: host scan tick noted: command runs on tick: 0 marked lost, ",
                "0 not marked; start-up pass failed again: /runs/x: first\\nsecond \\\\ third"
            )
        );
    }

    /// The place of an unreadable record is written in a path's `Debug` form, whose escapes
    /// are not all the rule's. The log keeps each as the pass wrote it, once.
    #[cfg(unix)]
    #[test]
    fn an_unreadable_place_with_a_quote_a_line_break_and_a_byte_that_is_no_text_is_kept_once() {
        use std::os::unix::ffi::OsStringExt;

        let place = PathBuf::from(OsString::from_vec(b"/runs/a\"b\nc\xff".to_vec()));
        let place_written = format!("{place:?}");
        assert!(place_written.contains("a\\\"b\\nc\\x"), "{place_written}");
        let pass = StartUpPass {
            unreadable: vec![UnreadableRun {
                place,
                reason: RecordReadError::Io(io::Error::other("first\nsecond")),
                folder: None,
            }],
            ..StartUpPass::default()
        };

        let line = noted_line(PieceNote::written(pass));

        assert_eq!(
            line,
            format!(
                "hylla-core: host scan tick noted: command runs at start: 0 marked lost, \
                 0 not marked, 1 unreadable; unreadable {place_written}: \
                 the record file cannot be read: first\\nsecond"
            )
        );
    }

    #[test]
    fn a_long_written_note_is_cut_without_splitting_an_escape() {
        let head = "scan tick noted: ";
        let room = LINE_CAP - head.chars().count();
        let fits = "a".repeat(room - 3);
        let written = format!("{fits}\\u{{1b}}tail");

        let line = noted_line(PieceNote::written(AsItStands(written)));

        assert_eq!(line, format!("hylla-core: host {head}{fits} [cut]"));
    }

    #[test]
    fn a_written_note_that_fits_is_kept_as_written() {
        let written = "one\\ntwo\\\\three\\u{1b}".to_owned();

        let line = noted_line(PieceNote::written(AsItStands(written.clone())));

        assert_eq!(line, format!("hylla-core: host scan tick noted: {written}"));
    }

    #[test]
    fn a_note_not_said_to_be_written_is_escaped() {
        let line = noted_line(PieceNote::new("first\nsecond\\n".to_owned()));

        assert_eq!(
            line,
            "hylla-core: host scan tick noted: first\\nsecond\\\\n"
        );
    }

    #[test]
    fn a_line_break_in_a_note_said_to_be_written_is_still_one_line() {
        let line = noted_line(PieceNote::written(AsItStands("first\nsecond".to_owned())));

        assert_eq!(line, "hylla-core: host scan tick noted: first\\nsecond");
    }

    #[test]
    fn every_report_is_one_line_that_names_the_host() {
        let line = report_line(
            Start::Import,
            Path::new(SOCKET),
            &HostReport::Panicked {
                piece: "scan",
                call: CallKind::Tick,
                message: Some("first\nsecond\r\nthird".to_owned()),
            },
        );

        assert_eq!(
            line.as_deref(),
            Some("hylla-core: host scan tick panicked: first\\nsecond\\r\\nthird")
        );
    }

    #[test]
    fn a_host_that_did_not_start_writes_one_line_that_says_so() {
        assert_eq!(
            report_line(Start::Serve, Path::new(SOCKET), &HostReport::NotStarted).as_deref(),
            Some(concat!(
                "hylla-core: host not started; ",
                "the daemon did not hold it when its pieces were due"
            ))
        );
    }

    #[test]
    fn a_wake_writes_no_line() {
        let at = UNIX_EPOCH + Duration::from_millis(1_234);

        assert_eq!(
            report_line(Start::Serve, Path::new(SOCKET), &HostReport::Woke { at }),
            None
        );
    }

    /// A tick that ran writes no line of its own: what it found is its note's line, so a tick
    /// that did nothing writes nothing. A start that ran still writes its line, the one record
    /// that the start returned.
    #[test]
    fn a_tick_that_ran_writes_no_line_and_a_start_that_ran_does() {
        let at = UNIX_EPOCH + Duration::from_millis(1_234);
        for (call, wake_at, line) in [
            (CallKind::Tick, Some(at), None),
            (CallKind::Tick, None, None),
            (
                CallKind::Start,
                Some(at),
                Some("hylla-core: host scan start ran; wake at_ms=1234"),
            ),
            (
                CallKind::Start,
                None,
                Some("hylla-core: host scan start ran; no wake asked"),
            ),
        ] {
            let report = HostReport::Ran {
                piece: "scan",
                call,
                wake_at,
            };
            assert_eq!(
                report_line(Start::Serve, Path::new(SOCKET), &report).as_deref(),
                line,
                "{call:?} {wake_at:?}"
            );
        }
    }

    #[test]
    fn a_long_report_is_cut_at_the_cap_and_says_so() {
        let line = report_line(
            Start::Serve,
            Path::new(SOCKET),
            &HostReport::Panicked {
                piece: "scan",
                call: CallKind::Tick,
                message: Some("é".repeat(5_000)),
            },
        )
        .expect("a panic is a line");

        assert!(line.ends_with(" [cut]"), "{line}");
        let kept = "hylla-core: host ".chars().count() + LINE_CAP + " [cut]".chars().count();
        assert_eq!(line.chars().count(), kept);
    }

    #[test]
    fn the_started_line_names_how_the_daemon_came_in_and_its_socket() {
        let at = UNIX_EPOCH + Duration::from_millis(1_234);
        let socket = Path::new(SOCKET);

        let served = report_line(Start::Serve, socket, &HostReport::Started { at });
        let taken = report_line(Start::Import, socket, &HostReport::Started { at });

        assert_eq!(
            served.as_deref(),
            Some("hylla-core: host started; start=serve at_ms=1234 socket=/tmp/hc/s.sock")
        );
        assert_eq!(
            taken.as_deref(),
            Some("hylla-core: host started; start=import at_ms=1234 socket=/tmp/hc/s.sock")
        );
    }
}
