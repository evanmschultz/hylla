//! The core's start and tick registry, and the two hosts that call it.
//!
//! A piece of the core registers a function to call at start, a function to call on a tick, or
//! both. A host calls them with a time. Each function returns the next time it wants to be woken,
//! or `None`, so a host can sleep until then instead of polling. A function registered with a
//! noting form ([`CoreRegistry::on_start_noting`], [`CoreRegistry::on_tick_noting`]) may also
//! return a [`PieceNote`]: what it found, for its host to pass on. [`TestHost`] returns each note
//! in its [`HostCall`]; [`CoreHost`] gives each one to its report function.
//!
//! [`TestHost`] reads no clock, sets no timer and starts no thread: a test gives it each time and
//! it calls the pieces one after another. [`CoreHost`] is the real host. It runs on its own
//! thread with its own runtimes, reads the time from the [`HostClock`] it is given, runs each call
//! as its own task with a time limit, and says everything through one report function. Nothing
//! in this module starts a process: [`ForkLock`] names the lock a piece that does must hold.
//!
//! A piece's name is a `&'static str`: pieces are fixed parts of the core, named in its code.
//!
//! [`CoreRegistry::on_start_noting`]: crate::core_host::CoreRegistry::on_start_noting
//! [`CoreRegistry::on_tick_noting`]: crate::core_host::CoreRegistry::on_tick_noting
//! [`PieceNote`]: crate::core_host::PieceNote
//! [`TestHost`]: crate::core_host::TestHost
//! [`HostCall`]: crate::core_host::HostCall
//! [`CoreHost`]: crate::core_host::CoreHost
//! [`HostClock`]: crate::core_host::HostClock
//! [`ForkLock`]: crate::core_host::ForkLock

use std::any::Any;
use std::error::Error;
use std::fmt;
use std::future::Future;
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

use futures::FutureExt as _;
use futures::future::BoxFuture;
use futures::stream::{FuturesUnordered, StreamExt};
use tokio::runtime::Handle;
use tokio::sync::oneshot;
use tokio::task::JoinError;

/// The error a piece's function returned, kept whole.
type PieceError = Box<dyn Error + Send + Sync + 'static>;

/// What a registered function gives back: its wake time and its note, if any.
type PieceResult = Result<PieceOutcome, PieceError>;

/// A registered function. Shared, so the real host can call it inside a task of its own.
type PieceFn = Arc<dyn Fn(SystemTime) -> BoxFuture<'static, PieceResult> + Send + Sync>;

/// What a piece tells its host besides its wake time, such as what a start-up pass found.
///
/// It keeps the line a log writes and the value itself, so a reader that knows the piece can take
/// the typed value back. The host itself never reads the value.
///
/// A note also says whether its line is already written by the rule of [`crate::one_line`], so
/// a log writer escapes each line once: it escapes a line that is not, and only cuts one that is.
pub struct PieceNote {
    line: String,
    line_is_written: bool,
    value: Box<dyn Any + Send + Sync>,
}

impl PieceNote {
    /// A note holding `value`. Its line is `value`'s `Display`, taken now.
    #[must_use]
    pub fn new<T>(value: T) -> Self
    where
        T: fmt::Display + Send + Sync + 'static,
    {
        Self {
            line: value.to_string(),
            line_is_written: false,
            value: Box::new(value),
        }
    }

    /// A note holding `value`, whose `Display` already writes one line by the rule of
    /// [`crate::one_line`]: it escapes each part where it joins them. Its line is taken now.
    /// A part may instead be in the form of a path's `Debug`, which also writes `\"`, `\'` and
    /// `\xNN`: [`crate::one_line::OneLine::written_cut_at`] keeps those escapes whole too.
    #[must_use]
    pub fn written<T>(value: T) -> Self
    where
        T: fmt::Display + Send + Sync + 'static,
    {
        Self {
            line_is_written: true,
            ..Self::new(value)
        }
    }

    /// The note's line, for a log. It is one line by the rule of [`crate::one_line`] only when
    /// [`Self::line_is_written`] says so.
    #[must_use]
    pub fn line(&self) -> &str {
        &self.line
    }

    /// Whether the line is already written by the rule of [`crate::one_line`], so a log writer
    /// must not escape it again.
    #[must_use]
    pub const fn line_is_written(&self) -> bool {
        self.line_is_written
    }

    /// The value, when it is a `T`.
    #[must_use]
    pub fn downcast_ref<T: Any>(&self) -> Option<&T> {
        self.value.downcast_ref()
    }

    /// The value, when it is a `T`.
    ///
    /// # Errors
    ///
    /// The note itself, unchanged, when its value is not a `T`.
    pub fn downcast<T: Any>(self) -> Result<T, Self> {
        match self.value.downcast::<T>() {
            Ok(value) => Ok(*value),
            Err(value) => Err(Self {
                line: self.line,
                line_is_written: self.line_is_written,
                value,
            }),
        }
    }
}

impl fmt::Display for PieceNote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.line)
    }
}

impl fmt::Debug for PieceNote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PieceNote")
            .field("line", &self.line)
            .finish_non_exhaustive()
    }
}

/// What a function registered with a noting form returns: its wake time and, when it has
/// something to say, a note for its host.
#[derive(Debug, Default)]
pub struct PieceOutcome {
    /// The next time the piece wants to be woken, or `None`.
    pub wake_at: Option<SystemTime>,
    /// What the piece tells its host, or `None`.
    pub note: Option<PieceNote>,
}

impl PieceOutcome {
    /// An outcome that wants `wake_at` and carries `note`.
    #[must_use]
    pub fn noted<T>(wake_at: Option<SystemTime>, note: T) -> Self
    where
        T: fmt::Display + Send + Sync + 'static,
    {
        Self {
            wake_at,
            note: Some(PieceNote::new(note)),
        }
    }

    /// An outcome that wants `wake_at` and carries `note` as [`PieceNote::written`] keeps it.
    #[must_use]
    pub fn noted_written<T>(wake_at: Option<SystemTime>, note: T) -> Self
    where
        T: fmt::Display + Send + Sync + 'static,
    {
        Self {
            wake_at,
            note: Some(PieceNote::written(note)),
        }
    }
}

impl From<Option<SystemTime>> for PieceOutcome {
    fn from(wake_at: Option<SystemTime>) -> Self {
        Self {
            wake_at,
            note: None,
        }
    }
}

/// A note a piece returned, named with the piece.
#[derive(Debug)]
pub struct PieceNoted {
    /// The name the piece registered under.
    pub piece: &'static str,
    /// What the piece said.
    pub note: PieceNote,
}

/// A piece whose function failed, named with the error it returned.
#[derive(Debug, thiserror::Error)]
#[error("{piece}: {error}")]
pub struct PieceFailed {
    /// The name the piece registered under.
    pub piece: &'static str,
    /// The error the piece's function returned.
    pub error: PieceError,
}

/// A piece whose function ran and succeeded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PieceRan {
    /// The name the piece registered under.
    pub piece: &'static str,
    /// The next time the piece wants to be woken, or `None`.
    pub wake_at: Option<SystemTime>,
}

/// What one host call did: each piece it called, in registration order, with its result, and
/// each note a piece returned.
#[derive(Debug, Default)]
pub struct HostCall {
    /// One entry per piece called. Empty when nothing ran.
    pub results: Vec<Result<PieceRan, PieceFailed>>,
    /// One entry per note a piece returned, in registration order. A piece that failed or said
    /// nothing has none.
    pub notes: Vec<PieceNoted>,
}

impl HostCall {
    /// The earliest time any piece wants to be woken, or `None` when no piece wants one.
    ///
    /// A failed piece wants no wake time.
    #[must_use]
    pub fn earliest_wake(&self) -> Option<SystemTime> {
        self.results
            .iter()
            .filter_map(|result| result.as_ref().ok().and_then(|ran| ran.wake_at))
            .min()
    }
}

/// The functions the core calls at its start and on each tick.
///
/// A [`TestHost`] call runs the functions one after another on the caller's task. A returned
/// error is recorded and the rest still run. A panic is not caught: it ends the call, and the
/// later functions do not run. A function that never returns holds the whole call. [`CoreHost`]
/// runs each call as its own task, with a time limit, and reports a panic.
#[derive(Default)]
pub struct CoreRegistry {
    starts: Vec<(&'static str, PieceFn)>,
    ticks: Vec<(&'static str, PieceFn)>,
}

impl CoreRegistry {
    /// An empty registry: a host call on it runs nothing.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers `f` to run once when the core starts, given the start time.
    pub fn on_start<F, Fut, E>(&mut self, piece: &'static str, f: F)
    where
        F: Fn(SystemTime) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Option<SystemTime>, E>> + Send + 'static,
        E: Error + Send + Sync + 'static,
    {
        self.starts.push((piece, piece_fn(f)));
    }

    /// Registers `f` to run on each tick, given the tick's time.
    pub fn on_tick<F, Fut, E>(&mut self, piece: &'static str, f: F)
    where
        F: Fn(SystemTime) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Option<SystemTime>, E>> + Send + 'static,
        E: Error + Send + Sync + 'static,
    {
        self.ticks.push((piece, piece_fn(f)));
    }

    /// Registers `f` to run once when the core starts, like [`Self::on_start`], where `f` may
    /// also return a note for the host.
    pub fn on_start_noting<F, Fut, E>(&mut self, piece: &'static str, f: F)
    where
        F: Fn(SystemTime) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<PieceOutcome, E>> + Send + 'static,
        E: Error + Send + Sync + 'static,
    {
        self.starts.push((piece, piece_fn(f)));
    }

    /// Registers `f` to run on each tick, like [`Self::on_tick`], where `f` may also return a
    /// note for the host.
    pub fn on_tick_noting<F, Fut, E>(&mut self, piece: &'static str, f: F)
    where
        F: Fn(SystemTime) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<PieceOutcome, E>> + Send + 'static,
        E: Error + Send + Sync + 'static,
    {
        self.ticks.push((piece, piece_fn(f)));
    }

    /// Calls every start function once, in registration order, with `now`.
    pub(crate) async fn call_starts(&self, now: SystemTime) -> HostCall {
        call_each(&self.starts, now).await
    }

    /// Calls every tick function once, in registration order, with `now`.
    pub(crate) async fn call_ticks(&self, now: SystemTime) -> HostCall {
        call_each(&self.ticks, now).await
    }
}

fn piece_fn<F, Fut, T, E>(f: F) -> PieceFn
where
    F: Fn(SystemTime) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<T, E>> + Send + 'static,
    T: Into<PieceOutcome> + Send + 'static,
    E: Error + Send + Sync + 'static,
{
    Arc::new(move |now| {
        let fut = f(now);
        Box::pin(async move { fut.await.map(Into::into).map_err(PieceError::from) })
    })
}

/// Calls each function in turn. A returned error is recorded by name and the rest still run. A
/// panic is not caught and ends the call.
async fn call_each(pieces: &[(&'static str, PieceFn)], now: SystemTime) -> HostCall {
    let mut call = HostCall {
        results: Vec::with_capacity(pieces.len()),
        notes: Vec::new(),
    };
    for (piece, f) in pieces {
        let piece = *piece;
        let result = match f(now).await {
            Ok(PieceOutcome { wake_at, note }) => {
                if let Some(note) = note {
                    call.notes.push(PieceNoted { piece, note });
                }
                Ok(PieceRan { piece, wake_at })
            }
            Err(error) => Err(PieceFailed { piece, error }),
        };
        call.results.push(result);
    }
    call
}

/// A host for tests: no process, no timer, no clock. The test drives it with the times it builds.
///
/// It runs the start functions on its first `start` only. A note a piece returns is kept in the
/// [`HostCall`] of that call. It does not check that `start` came before `tick`: [`CoreHost`]
/// owns that order.
pub struct TestHost {
    registry: CoreRegistry,
    started: bool,
}

impl TestHost {
    /// A host over `registry` that has not started.
    #[must_use]
    pub fn new(registry: CoreRegistry) -> Self {
        Self {
            registry,
            started: false,
        }
    }

    /// Calls every start function once, with `now`. A later call runs nothing and returns an
    /// empty [`HostCall`]. The host counts as started even when a start function panics or the
    /// call is dropped part way.
    pub async fn start(&mut self, now: SystemTime) -> HostCall {
        if self.started {
            return HostCall::default();
        }
        self.started = true;
        self.registry.call_starts(now).await
    }

    /// Calls every tick function once, with `now`.
    pub async fn tick(&mut self, now: SystemTime) -> HostCall {
        self.registry.call_ticks(now).await
    }
}

/// The clock the real host reads and sleeps on.
///
/// The host owns both halves, so a test can give it a clock it drives by hand.
pub trait HostClock: Send + Sync + 'static {
    /// The wall-clock time now.
    fn now(&self) -> SystemTime;

    /// A future that completes once the clock reaches `at`. It completes at once when `at` has
    /// passed.
    fn sleep_until(&self, at: SystemTime) -> BoxFuture<'static, ()>;
}

/// The machine's clock: [`SystemTime::now`] and tokio's timer.
///
/// tokio's timer counts time the machine is awake, so after the machine sleeps a timer can fire
/// late. The host never sleeps longer than [`HostLimits::longest_sleep`] at once, which bounds
/// that lateness.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl HostClock for SystemClock {
    fn now(&self) -> SystemTime {
        SystemTime::now()
    }

    fn sleep_until(&self, at: SystemTime) -> BoxFuture<'static, ()> {
        let wait = at
            .duration_since(SystemTime::now())
            .unwrap_or(Duration::ZERO);
        Box::pin(tokio::time::sleep(wait))
    }
}

/// The one lock every fork in the process that hosts the core must hold.
///
/// A child forked between a file's open and its close-on-exec mark inherits that file, such as a
/// terminal's descriptor. So the code that opens such a file and the code that starts a process
/// both hold this lock: a piece that starts a process holds it across the fork. Clones share one
/// lock. The lock guards no data, so a poisoned lock is still taken.
///
/// Hold it only from making a descriptor to its close-on-exec mark, or to the fork. Never hold
/// it across I/O or a call to the daemon. A thread still running after the daemon's hook bound
/// must not hold it: every terminal open and every hand-over waits on it.
///
/// A process that already has such a lock, as the session daemon does, gives it with
/// [`ForkLock::over`]. [`ForkLock::new`] makes a lock of its own, for a host in a process with
/// no other.
#[derive(Debug, Clone)]
pub struct ForkLock(LockHome);

/// Where a [`ForkLock`]'s mutex lives.
#[derive(Debug, Clone)]
enum LockHome {
    /// A lock of the host's own, shared by its clones.
    Own(Arc<Mutex<()>>),
    /// The process's own lock, which every fork in it already holds.
    Process(&'static Mutex<()>),
}

impl Default for ForkLock {
    fn default() -> Self {
        Self(LockHome::Own(Arc::new(Mutex::new(()))))
    }
}

impl ForkLock {
    /// A new lock, shared by its clones only.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The process's own lock `lock`: [`Self::hold`] takes that very mutex, so the host's
    /// pieces and the code that already holds it exclude each other.
    #[must_use]
    pub fn over(lock: &'static Mutex<()>) -> Self {
        Self(LockHome::Process(lock))
    }

    /// Takes the lock, waiting while another holder has it.
    pub fn hold(&self) -> MutexGuard<'_, ()> {
        self.mutex().lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether `other` is the same lock as this one.
    #[must_use]
    pub fn is_same(&self, other: &Self) -> bool {
        std::ptr::eq(self.mutex(), other.mutex())
    }

    fn mutex(&self) -> &Mutex<()> {
        match &self.0 {
            LockHome::Own(lock) => lock,
            LockHome::Process(lock) => lock,
        }
    }
}

/// Which registered function a report is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallKind {
    /// The function registered with [`CoreRegistry::on_start`] or
    /// [`CoreRegistry::on_start_noting`].
    Start,
    /// The function registered with [`CoreRegistry::on_tick`] or
    /// [`CoreRegistry::on_tick_noting`].
    Tick,
}

/// The text of the error a piece's call returned, taken inside that call's own task.
///
/// The real host formats the error and drops it in the call's task, so a panic in the error's
/// `Display` or `Drop` is that call's panic, reported as [`HostReport::Panicked`]. The host's
/// loop only ever holds this text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PieceErrorText(String);

impl PieceErrorText {
    /// The text of `error`'s `Display`. `error` is dropped here, so a panic in its `Display`
    /// or its `Drop` unwinds in the caller.
    fn taken(error: PieceError) -> Self {
        let text = error.to_string();
        drop(error);
        Self(text)
    }

    /// The error's text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PieceErrorText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for PieceErrorText {}

/// Everything the real host has to say, given to its report function.
#[derive(Debug)]
pub enum HostReport {
    /// The host began, at this time. Its start functions are called next.
    Started {
        /// The clock's time, given to every start function.
        at: SystemTime,
    },
    /// The host woke to call the tick functions, at this time.
    Woke {
        /// The clock's time, given to every tick function called at this wake.
        at: SystemTime,
    },
    /// A call returned.
    Ran {
        /// The name the piece registered under.
        piece: &'static str,
        /// Which of its functions ran.
        call: CallKind,
        /// The next time the piece wants to be woken, or `None`.
        wake_at: Option<SystemTime>,
    },
    /// A call returned a note. It comes just before that call's [`HostReport::Ran`].
    Noted {
        /// The name the piece registered under.
        piece: &'static str,
        /// Which of its functions returned the note.
        call: CallKind,
        /// What the piece said.
        note: PieceNote,
    },
    /// A call returned an error.
    Failed {
        /// The name the piece registered under.
        piece: &'static str,
        /// Which of its functions failed.
        call: CallKind,
        /// The text of the error the function returned.
        error: PieceErrorText,
    },
    /// A call panicked. The other pieces go on.
    Panicked {
        /// The name the piece registered under.
        piece: &'static str,
        /// Which of its functions panicked.
        call: CallKind,
        /// The panic's message, when it was a string.
        message: Option<String>,
    },
    /// A call is still running past [`HostLimits::piece_limit`]. It is not stopped: it goes on
    /// until it returns, and the piece is not called again before then. The limit is measured on
    /// the wall clock, so after a forward step of that clock a call that did not run long is
    /// reported here too.
    Overdue {
        /// The name the piece registered under.
        piece: &'static str,
        /// Which of its functions is still running.
        call: CallKind,
        /// The time the call was given.
        called_at: SystemTime,
    },
    /// The host saw its stop and calls nothing more. Each call whose result is ready is reported
    /// before this, as usual; a call that ends at the moment of the stop may go unreported, and a
    /// call still running is left and never reported.
    Stopped,
    /// The host's start gate said no, or the host was told to stop while its gate was asked: the
    /// host called no function, and its loop has ended. It is that host's only report, with no
    /// [`HostReport::Started`] or [`HostReport::Stopped`].
    NotStarted,
}

/// The function the real host says everything through. The host itself never prints.
///
/// The host calls it inline, on its loop's own thread, so it must return at once: a report that
/// blocks stalls all scheduling, overdue reports included. A report that panics ends the loop; the
/// handle then says so through [`CoreHost::died`] and [`ShutdownOutcome::Died`].
pub type ReportFn = Box<dyn Fn(HostReport) + Send>;

/// The question the real host asks once, on its loop's own thread, just before its start round:
/// may it call its pieces? `false` ends the host with [`HostReport::NotStarted`] and no call. A
/// stop that comes before the answer ends the host the same way, whatever the answer.
///
/// The host waits for its answer, so a gate that waits must be bounded. A gate that panics ends
/// the loop as a panicking report function does.
pub type StartGate = Box<dyn FnOnce() -> bool + Send>;

/// The least time the real host leaves between two rounds of tick calls, whatever wake times the
/// calls ask for, so no piece can make the host call it, and every other free tick piece, without
/// pause. A backward jump of the wall clock past the last round, however small, starts a round at
/// the host's next wake without waiting for this gap, once every start has settled.
pub const LEAST_ROUND_GAP: Duration = Duration::from_millis(100);

/// The real host's time limits.
#[derive(Debug, Clone, Copy)]
pub struct HostLimits {
    /// The longest the host sleeps at once, even when no piece asked for a time. It is also the
    /// most the host is late after the wall clock jumps forward, as when the machine sleeps. It
    /// must be at least [`LEAST_ROUND_GAP`]: [`CoreHost::spawn`] refuses less.
    pub longest_sleep: Duration,
    /// How long one call may run before the host reports it overdue.
    ///
    /// It is measured on the host's clock, the wall clock. A forward step of that clock (a wake
    /// from sleep, a time correction) brings every running call to its limit early: a call that
    /// did not run long is reported overdue, and a start counts as settled early. After a
    /// backward step a running call's limit counts from no later than the time after the step.
    /// [`CoreHost::spawn`] refuses a limit that cannot be added to the clock's time.
    pub piece_limit: Duration,
    /// How long shutdown waits for the runtime's tasks. [`CoreHost::shutdown`] waits at most
    /// twice this.
    pub shutdown_limit: Duration,
}

/// What the real host is given besides its registry.
pub struct HostConfig {
    /// The host's time limits.
    pub limits: HostLimits,
    /// The clock the host reads and sleeps on.
    pub clock: Arc<dyn HostClock>,
    /// The function the host reports everything through.
    pub report: ReportFn,
    /// The process's fork lock, handed out by [`CoreHost::fork_lock`].
    pub fork_lock: ForkLock,
}

/// How [`CoreHost::shutdown`] ended.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShutdownOutcome {
    /// The host's loop ended and its runtime shut down within the limit. A call still blocking
    /// its thread may go on after this.
    Finished,
    /// The host's thread did not end within the bound. It is left to end by itself.
    TimedOut,
    /// The host's loop or its thread ended by a panic. [`CoreHost::died`] gives the message
    /// when the panic was in the loop's report function, its clock or its start gate, even in the
    /// report of its stop.
    Died,
}

/// How the real host's loop ended when a panic, in its report function, its clock or its start
/// gate, ended it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoopDied {
    /// The panic's message, when it was a string.
    pub message: Option<String>,
}

/// The core's real host: one per process that hosts the core, started once.
///
/// It runs on its own thread and needs no runtime from its caller. Its calls run on its own
/// runtime of two worker threads, so one call that blocks its thread does not stall the rest. Two
/// calls that block at once take both workers, and then the other calls wait. Its loop runs on a
/// third, single-thread runtime that drives its own timer, so the loop still wakes and reports
/// overdue calls while every worker blocks.
///
/// The host calls every start function once, with the time it began. Ticks begin once every
/// start call has returned or passed the piece limit. Then the host calls every tick function at
/// the earliest time any call asked for, and at least once every
/// [`HostLimits::longest_sleep`]. A wake time a call asks for counts only when it is later than
/// the time that call was given, and two rounds are at least [`LEAST_ROUND_GAP`] apart, so a
/// piece cannot make the host call it without pause. When the wall clock jumps back past the last
/// round, the host's next wake, at most [`HostLimits::longest_sleep`] later, starts a round
/// without waiting for the least gap, once every start has settled. A running call's limit then
/// counts from no later than the time after the jump. A start once reported overdue stays settled
/// after such a jump.
///
/// A host started with [`CoreHost::spawn_gated`] asks its [`StartGate`] first, on its own
/// thread. When the gate says no, or the host is told to stop while the gate is asked, the host
/// calls no function and ends at once. This lets a caller that let go of a host before it started
/// keep it from running its pieces. A stop that comes after that check finds the start round
/// already begun: it is seen at the loop's next look, as for any host.
///
/// Each call runs as its own task. A call past [`HostLimits::piece_limit`] is reported overdue
/// and the host goes on; it does not stop the call. A piece whose last call is still running is
/// not called again. At each later wake it is reported overdue again, until it returns. A piece
/// whose own start is still running gets no tick call until that start returns.
///
/// A panic in the report function, the clock or the start gate while the loop runs ends the loop,
/// and no call is made after it. The handle then says so: [`CoreHost::died`] gives the panic's
/// message, and [`CoreHost::shutdown`] returns [`ShutdownOutcome::Died`]. The panic itself goes to
/// the process's panic hook.
///
/// A call's error is formatted and dropped inside the call's own task, so the loop holds only its
/// text: an error whose `Display` or `Drop` panics is reported as that call's panic.
///
/// A panicking call is reported through its task's join error, and the other pieces go on. This
/// works only where panics unwind, as every build of the desktop app does. A build with
/// `panic = "abort"`, as the root workspace's release profile sets, ends the whole process at a
/// panic.
///
/// Dropping the host tells it to stop and does not wait. [`CoreHost::shutdown`] stops it and
/// waits within a bound. Either way a host that started first reports each call whose result is
/// ready, with its note, then [`HostReport::Stopped`]; a host that did not start has already
/// ended with [`HostReport::NotStarted`]. A call that ends at the moment of the stop may go
/// unreported. A call still running is left and never reported:
/// a task is dropped when the runtime shuts down, and work that blocks its thread goes on until it
/// returns.
pub struct CoreHost {
    stop: Option<oneshot::Sender<()>>,
    done: mpsc::Receiver<()>,
    thread: JoinHandle<()>,
    shutdown_limit: Duration,
    fork_lock: ForkLock,
    death: Arc<OnceLock<LoopDied>>,
    /// The runtime the calls run on, given out by [`Self::handle`].
    calls: Handle,
}

impl CoreHost {
    /// Starts the host over `registry` on a new thread and returns its handle. It has no gate and
    /// always starts its pieces.
    ///
    /// # Errors
    ///
    /// As [`Self::spawn_gated`].
    ///
    /// # Panics
    ///
    /// As [`Self::spawn_gated`].
    pub fn spawn(registry: CoreRegistry, config: HostConfig) -> io::Result<Self> {
        Self::launch(registry, config, None)
    }

    /// Starts the host over `registry` on a new thread and returns its handle. The host's own
    /// thread asks `gate` just before the start round, and calls nothing when it says no.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] when `longest_sleep` is under [`LEAST_ROUND_GAP`], when
    /// `piece_limit` cannot be added to the clock's time, or when two start functions, or two
    /// tick functions, are registered under one name. Any other error when a runtime or the
    /// thread cannot be made.
    ///
    /// # Panics
    ///
    /// When the clock panics while `spawn` reads it to check the piece limit.
    pub fn spawn_gated(
        registry: CoreRegistry,
        config: HostConfig,
        gate: StartGate,
    ) -> io::Result<Self> {
        Self::launch(registry, config, Some(gate))
    }

    /// [`Self::spawn`] and [`Self::spawn_gated`], with the gate when there is one.
    fn launch(
        registry: CoreRegistry,
        config: HostConfig,
        gate: Option<StartGate>,
    ) -> io::Result<Self> {
        check(&registry, &config)?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("core-host-worker")
            // The board watch sends phone notices from a worker, never the scheduling loop.
            .enable_io()
            .enable_time()
            .build()?;
        let loop_runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()?;
        let (stop, stop_seen) = oneshot::channel();
        let (done_tx, done) = mpsc::channel();
        let shutdown_limit = config.limits.shutdown_limit;
        let fork_lock = config.fork_lock.clone();
        let death = Arc::new(OnceLock::new());
        let death_seen = Arc::clone(&death);
        let calls = runtime.handle().clone();
        let host = HostLoop::new(registry, config, gate, calls.clone());
        let thread = std::thread::Builder::new()
            .name("core-host".to_owned())
            .spawn(move || {
                // A panic in the report function, the clock or the gate ends the loop. It is caught
                // so the handle can say the loop died and the runtime still shuts down in time.
                let ended = panic::catch_unwind(AssertUnwindSafe(|| {
                    loop_runtime.block_on(host.run(stop_seen));
                }));
                if let Err(payload) = ended {
                    let message = panic_message(payload);
                    // Only this thread sets it, once.
                    let _ = death_seen.set(LoopDied { message });
                }
                runtime.shutdown_timeout(shutdown_limit);
                // The handle may be gone already; then nobody waits for this.
                let _ = done_tx.send(());
            })?;
        Ok(Self {
            stop: Some(stop),
            done,
            thread,
            shutdown_limit,
            fork_lock,
            death,
            calls,
        })
    }

    /// How the host's loop died, when a panic in its report function, its clock or its start gate
    /// ended it.
    /// `None` while the loop runs or after it ended by the stop.
    #[must_use]
    pub fn died(&self) -> Option<LoopDied> {
        self.death.get().cloned()
    }

    /// A handle to the runtime the host's calls run on, so a caller on another thread can spawn
    /// work there, such as the record jobs of a launch.
    ///
    /// A task spawned through it shares the host's two workers with the calls, so a task that
    /// blocks its thread holds one of them. The host neither reports nor limits such a task.
    ///
    /// The runtime runs while the host lives. The host's thread shuts it down once the loop has
    /// ended, by the stop or by a panic. After [`Self::shutdown`] has returned
    /// [`ShutdownOutcome::Finished`] or [`ShutdownOutcome::Died`], a spawn through the handle
    /// returns at once, the task never runs, and its join handle gives a cancelled
    /// [`JoinError`]. Right after a drop, after [`ShutdownOutcome::TimedOut`], or while
    /// [`Self::died`] already says the loop died, the runtime may still run, so a task spawned
    /// then may run or be dropped. A task still running at the shutdown is dropped at its next
    /// await, as a call is.
    ///
    /// A task on this runtime must not call `block_on` on the handle: that panics.
    #[must_use]
    pub fn handle(&self) -> Handle {
        self.calls.clone()
    }

    /// The process's fork lock, the one the host was given.
    #[must_use]
    pub fn fork_lock(&self) -> ForkLock {
        self.fork_lock.clone()
    }

    /// Stops the host and waits at most twice [`HostLimits::shutdown_limit`]: once for its loop
    /// to see the stop, once for its runtime's tasks. It never waits for a call that blocks. A
    /// loop a panic had ended gives [`ShutdownOutcome::Died`], never `Finished`.
    pub fn shutdown(mut self) -> ShutdownOutcome {
        drop(self.stop.take());
        match self
            .done
            .recv_timeout(self.shutdown_limit.saturating_mul(2))
        {
            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                // The thread has ended or sent its last message, so this join returns at once.
                let joined = self.thread.join();
                if joined.is_err() || self.death.get().is_some() {
                    ShutdownOutcome::Died
                } else {
                    ShutdownOutcome::Finished
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => ShutdownOutcome::TimedOut,
        }
    }
}

/// A call that has not returned yet.
struct Running {
    called_at: SystemTime,
    /// `None` when the limit is past the end of time: the call is never overdue, and a start
    /// with none counts as settled, so it cannot hold every tick.
    deadline: Option<SystemTime>,
    /// Whether it was reported overdue at least once.
    overdue_seen: bool,
}

struct Piece {
    name: &'static str,
    f: PieceFn,
    running: Option<Running>,
}

/// What a call's task gives back: the call's outcome, or the text of its error.
type CallResult = Result<PieceOutcome, PieceErrorText>;

/// A call that ended: which piece, and its task's outcome.
type Finished = (CallKind, usize, Result<CallResult, JoinError>);

type InFlight = FuturesUnordered<BoxFuture<'static, Finished>>;

/// The real host's loop and state, run on the host's own thread.
struct HostLoop {
    clock: Arc<dyn HostClock>,
    report: ReportFn,
    limits: HostLimits,
    /// The runtime the calls run on, apart from the loop's own.
    calls: Handle,
    /// Asked once, just before the start round; `None` for a host with none, and once asked.
    gate: Option<StartGate>,
    starts: Vec<Piece>,
    ticks: Vec<Piece>,
    in_flight: InFlight,
    last_round: SystemTime,
    /// The earliest wake time a call asked for since the last round.
    asked: Option<SystemTime>,
}

impl HostLoop {
    fn new(
        registry: CoreRegistry,
        config: HostConfig,
        gate: Option<StartGate>,
        calls: Handle,
    ) -> Self {
        let pieces = |list: Vec<(&'static str, PieceFn)>| -> Vec<Piece> {
            list.into_iter()
                .map(|(name, f)| Piece {
                    name,
                    f,
                    running: None,
                })
                .collect()
        };
        Self {
            clock: config.clock,
            report: config.report,
            limits: config.limits,
            calls,
            gate,
            starts: pieces(registry.starts),
            ticks: pieces(registry.ticks),
            in_flight: FuturesUnordered::new(),
            last_round: SystemTime::UNIX_EPOCH,
            asked: None,
        }
    }

    async fn run(mut self, mut stop: oneshot::Receiver<()>) {
        if let Some(gate) = self.gate.take() {
            // A stop that came while the gate was asked wins over the start round.
            if !gate() || !matches!(stop.try_recv(), Err(oneshot::error::TryRecvError::Empty)) {
                (self.report)(HostReport::NotStarted);
                return;
            }
        }
        let began = self.clock.now();
        (self.report)(HostReport::Started { at: began });
        self.last_round = began;
        for index in 0..self.starts.len() {
            self.call(CallKind::Start, index, began);
        }
        loop {
            let now = self.clock.now();
            let sleep = match self.step(now) {
                Some(at) => self.clock.sleep_until(at),
                None => Box::pin(futures::future::pending()),
            };
            tokio::select! {
                biased;
                _ = &mut stop => break,
                Some(finished) = self.in_flight.next(), if !self.in_flight.is_empty() => {
                    self.finish(finished);
                }
                () = sleep => {}
            }
        }
        // The stop wins the select, so a call that returned just before it is still waiting here.
        // It is reported; a call still running is not waited for.
        while let Some(Some(finished)) = self.in_flight.next().now_or_never() {
            self.finish(finished);
        }
        (self.report)(HostReport::Stopped);
    }

    /// Does what is due at `now` and returns when to look again.
    fn step(&mut self, now: SystemTime) -> Option<SystemTime> {
        self.cap_deadlines(now);
        let round_due = now < self.last_round || self.next_round().is_some_and(|at| at <= now);
        if self.starts_settled(now) && round_due {
            self.round(now);
        } else {
            self.report_overdue(now, false);
        }
        let mut target = later(now, self.limits.longest_sleep);
        if self.starts_settled(now) {
            target = earliest(target, self.next_round());
        }
        for piece in self.starts.iter().chain(&self.ticks) {
            if let Some(running) = &piece.running
                && !running.overdue_seen
            {
                target = earliest(target, running.deadline);
            }
        }
        target
    }

    /// Brings each running call's deadline to at most one piece limit from `now`. Only a backward
    /// jump of the wall clock moves a deadline that far out.
    fn cap_deadlines(&mut self, now: SystemTime) {
        let Some(cap) = later(now, self.limits.piece_limit) else {
            return;
        };
        for piece in self.starts.iter_mut().chain(self.ticks.iter_mut()) {
            if let Some(running) = &mut piece.running
                && running.deadline.is_some_and(|at| at > cap)
            {
                running.deadline = Some(cap);
            }
        }
    }

    /// The time of the next round, never sooner than [`LEAST_ROUND_GAP`] after the last.
    fn next_round(&self) -> Option<SystemTime> {
        let next = earliest(
            later(self.last_round, self.limits.longest_sleep),
            self.asked,
        )?;
        let floor = later(self.last_round, LEAST_ROUND_GAP);
        Some(floor.map_or(next, |floor| next.max(floor)))
    }

    /// Whether every start call has returned, passed the piece limit, or has no deadline. A
    /// start once reported overdue stays settled, even when a backward jump of the wall clock
    /// moves its deadline out again.
    fn starts_settled(&self, now: SystemTime) -> bool {
        self.starts.iter().all(|piece| {
            piece.running.as_ref().is_none_or(|running| {
                running.overdue_seen || running.deadline.is_none_or(|at| at <= now)
            })
        })
    }

    /// One wake: reports every overdue call, then calls each tick function not held.
    fn round(&mut self, now: SystemTime) {
        (self.report)(HostReport::Woke { at: now });
        self.report_overdue(now, true);
        let free: Vec<usize> = self
            .ticks
            .iter()
            .enumerate()
            .filter(|(_, piece)| piece.running.is_none() && !self.start_running(piece.name))
            .map(|(index, _)| index)
            .collect();
        for index in free {
            self.call(CallKind::Tick, index, now);
        }
        self.last_round = now;
        self.asked = None;
    }

    /// Whether the start function of the piece named `name` is still running.
    fn start_running(&self, name: &str) -> bool {
        self.starts
            .iter()
            .any(|start| start.name == name && start.running.is_some())
    }

    /// Reports each call past its deadline or reported overdue before: every one when `again`,
    /// else only those not yet reported. A call once overdue stays overdue, even when a backward
    /// jump of the wall clock moves its deadline out again.
    fn report_overdue(&mut self, now: SystemTime, again: bool) {
        let kinds = [
            (CallKind::Start, &mut self.starts),
            (CallKind::Tick, &mut self.ticks),
        ];
        for (call, pieces) in kinds {
            for piece in pieces.iter_mut() {
                if let Some(running) = &mut piece.running
                    && (running.overdue_seen || running.deadline.is_some_and(|at| at <= now))
                    && (again || !running.overdue_seen)
                {
                    running.overdue_seen = true;
                    (self.report)(HostReport::Overdue {
                        piece: piece.name,
                        call,
                        called_at: running.called_at,
                    });
                }
            }
        }
    }

    /// Starts one call as its own task. The function itself is called inside the task, so a
    /// function that blocks before it returns its future holds a worker, not the loop. Its error's
    /// text is taken inside the task too, so a panic there is the call's panic.
    fn call(&mut self, call: CallKind, index: usize, now: SystemTime) {
        let deadline = later(now, self.limits.piece_limit);
        let piece = &mut self.pieces_mut(call)[index];
        piece.running = Some(Running {
            called_at: now,
            deadline,
            overdue_seen: false,
        });
        let f = Arc::clone(&piece.f);
        let run = async move { f(now).await.map_err(PieceErrorText::taken) };
        let task = self.calls.spawn(run);
        self.in_flight
            .push(Box::pin(async move { (call, index, task.await) }));
    }

    fn finish(&mut self, (call, index, outcome): Finished) {
        let piece = &mut self.pieces_mut(call)[index];
        let called_at = piece.running.take().map(|running| running.called_at);
        let piece = piece.name;
        let report = match outcome {
            Ok(Ok(PieceOutcome { wake_at, note })) => {
                let asked = wake_at.filter(|at| called_at.is_none_or(|given| *at > given));
                self.asked = earliest(self.asked, asked);
                if let Some(note) = note {
                    (self.report)(HostReport::Noted { piece, call, note });
                }
                HostReport::Ran {
                    piece,
                    call,
                    wake_at,
                }
            }
            Ok(Err(error)) => HostReport::Failed { piece, call, error },
            // The host aborts no task, and the calls' runtime outlives the loop, so a join
            // error here is a panic.
            Err(join) => HostReport::Panicked {
                piece,
                call,
                message: join.try_into_panic().ok().and_then(panic_message),
            },
        };
        (self.report)(report);
    }

    fn pieces_mut(&mut self, call: CallKind) -> &mut [Piece] {
        match call {
            CallKind::Start => &mut self.starts,
            CallKind::Tick => &mut self.ticks,
        }
    }
}

/// Refuses limits and registries the host cannot run as its docs say.
fn check(registry: &CoreRegistry, config: &HostConfig) -> io::Result<()> {
    let refuse = |message: String| io::Error::new(io::ErrorKind::InvalidInput, message);
    if config.limits.longest_sleep < LEAST_ROUND_GAP {
        return Err(refuse(format!(
            "the core host's longest sleep must be at least {LEAST_ROUND_GAP:?}"
        )));
    }
    if later(config.clock.now(), config.limits.piece_limit).is_none() {
        return Err(refuse(format!(
            "the core host's piece limit of {:?} reaches past the end of time",
            config.limits.piece_limit
        )));
    }
    for (kind, list) in [("start", &registry.starts), ("tick", &registry.ticks)] {
        if let Some(name) = repeated_name(list) {
            return Err(refuse(format!(
                "two {kind} functions are registered under the name {name:?}"
            )));
        }
    }
    Ok(())
}

/// A name two entries of `list` share, if any.
fn repeated_name(list: &[(&'static str, PieceFn)]) -> Option<&'static str> {
    list.iter().enumerate().find_map(|(index, (name, _))| {
        list[..index]
            .iter()
            .any(|(earlier, _)| earlier == name)
            .then_some(*name)
    })
}

/// `at` plus `by`, or `None` past the end of time.
fn later(at: SystemTime, by: Duration) -> Option<SystemTime> {
    at.checked_add(by)
}

/// The earlier of two times, where `None` is never.
fn earliest(a: Option<SystemTime>, b: Option<SystemTime>) -> Option<SystemTime> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, None) => a,
        (None, b) => b,
    }
}

fn panic_message(payload: Box<dyn Any + Send>) -> Option<String> {
    match payload.downcast::<String>() {
        Ok(message) => Some(*message),
        Err(payload) => payload
            .downcast_ref::<&str>()
            .map(|message| (*message).to_owned()),
    }
}
