//! The core's real host, driven through a fake clock the test sets by hand.
//!
//! No test sleeps to pass time: every time is a value the test sets on the fake clock. Each wait
//! is a bounded receive that names what it waited for. A piece that blocks its thread is released
//! by the test through a channel, and it gives up after the same bound, so no thread outlives a
//! failed test for long.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures::channel::oneshot;
use futures::future::BoxFuture;
use hylla_runtime::core_host::{
    CallKind, CoreHost, CoreRegistry, ForkLock, HostClock, HostConfig, HostLimits, HostReport,
    LEAST_ROUND_GAP, LoopDied, PieceOutcome, ReportFn, ShutdownOutcome, StartGate,
};

/// The failure bound of every wait. A passing test never waits this long.
const BOUND: Duration = Duration::from_secs(10);

const LONGEST: u64 = 60;
const LIMIT: u64 = 10;

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

const T0: u64 = 1_000;

#[derive(Debug, thiserror::Error)]
#[error("the store is closed")]
struct StoreClosed;

struct FakeState {
    now: SystemTime,
    waiters: Vec<(SystemTime, oneshot::Sender<()>)>,
    /// Each sleep the host asked for: the time then, and the time it asked to wake.
    asked: Vec<(SystemTime, SystemTime)>,
}

/// A clock the test drives. A sleep completes when the test sets the time to or past it.
struct FakeClock {
    state: Mutex<FakeState>,
    asked_signal: Condvar,
}

impl FakeClock {
    fn new(now: SystemTime) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(FakeState {
                now,
                waiters: Vec::new(),
                asked: Vec::new(),
            }),
            asked_signal: Condvar::new(),
        })
    }

    fn state(&self) -> std::sync::MutexGuard<'_, FakeState> {
        self.state.lock().expect("no test thread panicked")
    }

    fn set(&self, now: SystemTime) {
        let mut state = self.state();
        state.now = now;
        let waiters = std::mem::take(&mut state.waiters);
        for (wake, tx) in waiters {
            if wake <= now {
                // The host may have dropped this sleep for another one.
                let _ = tx.send(());
            } else {
                state.waiters.push((wake, tx));
            }
        }
    }

    /// Waits until the host has asked to sleep until `wake`: it has done all it had to do.
    fn wait_for_sleep_until(&self, wake: SystemTime) {
        let state = self.state();
        let (state, timeout) = self
            .asked_signal
            .wait_timeout_while(state, BOUND, |state| {
                !state.asked.iter().any(|(_, asked)| *asked == wake)
            })
            .expect("no test thread panicked");
        assert!(
            !timeout.timed_out(),
            "waited {BOUND:?} for the host to sleep until {wake:?}; it asked {:?}",
            state.asked
        );
    }

    /// How many sleeps the host has asked for so far.
    fn asks(&self) -> usize {
        self.state().asked.len()
    }

    /// Waits until the host has asked for more than `seen` sleeps: it has acted on what came
    /// after it asked the `seen`th.
    fn wait_for_asks_past(&self, seen: usize) {
        let state = self.state();
        let (state, timeout) = self
            .asked_signal
            .wait_timeout_while(state, BOUND, |state| state.asked.len() <= seen)
            .expect("no test thread panicked");
        assert!(
            !timeout.timed_out(),
            "waited {BOUND:?} for the host to ask for sleep {}; it asked {:?}",
            seen + 1,
            state.asked
        );
    }

    /// Each wake time the host asked for, in order.
    fn wakes_asked(&self) -> Vec<SystemTime> {
        self.state().asked.iter().map(|(_, wake)| *wake).collect()
    }

    /// The longest single sleep the host asked for, measured from the time it asked.
    fn longest_sleep_asked(&self) -> Duration {
        self.state()
            .asked
            .iter()
            .map(|(now, wake)| wake.duration_since(*now).unwrap_or(Duration::ZERO))
            .max()
            .unwrap_or(Duration::ZERO)
    }
}

impl HostClock for FakeClock {
    fn now(&self) -> SystemTime {
        self.state().now
    }

    fn sleep_until(&self, wake: SystemTime) -> BoxFuture<'static, ()> {
        let mut state = self.state();
        let now = state.now;
        state.asked.push((now, wake));
        self.asked_signal.notify_all();
        if wake <= now {
            return Box::pin(async {});
        }
        let (tx, rx) = oneshot::channel();
        state.waiters.retain(|(_, tx)| !tx.is_canceled());
        state.waiters.push((wake, tx));
        Box::pin(async move {
            // A dropped sender only happens when the clock is gone; then wake too.
            let _ = rx.await;
        })
    }
}

/// The host's reports, read with a bounded wait.
struct Reports(Receiver<HostReport>);

impl Reports {
    /// Every report up to and including the first that `done` accepts.
    fn until(&self, what: &str, done: impl Fn(&HostReport) -> bool) -> Vec<HostReport> {
        let mut seen = Vec::new();
        loop {
            match self.0.recv_timeout(BOUND) {
                Ok(report) => {
                    let last = done(&report);
                    seen.push(report);
                    if last {
                        return seen;
                    }
                }
                Err(_) => panic!("waited {BOUND:?} for {what}; saw {seen:?}"),
            }
        }
    }

    /// Every report up to the point where one report met `first` and one met `second`, in any
    /// order.
    fn until_both(
        &self,
        what: &str,
        first: impl Fn(&HostReport) -> bool,
        second: impl Fn(&HostReport) -> bool,
    ) -> Vec<HostReport> {
        let mut seen: Vec<HostReport> = Vec::new();
        while !(seen.iter().any(&first) && seen.iter().any(&second)) {
            match self.0.recv_timeout(BOUND) {
                Ok(report) => seen.push(report),
                Err(_) => panic!("waited {BOUND:?} for {what}; saw {seen:?}"),
            }
        }
        seen
    }

    /// Every report that has arrived so far, without waiting.
    fn drain(&self) -> Vec<HostReport> {
        self.0.try_iter().collect()
    }
}

fn ran(report: &HostReport, name: &str, kind: CallKind) -> bool {
    matches!(report, HostReport::Ran { piece, call, .. } if *piece == name && *call == kind)
}

fn woke(report: &HostReport, secs: u64) -> bool {
    matches!(report, HostReport::Woke { at: woke_at } if *woke_at == at(secs))
}

fn overdue(report: &HostReport, name: &str) -> bool {
    matches!(report, HostReport::Overdue { piece, .. } if *piece == name)
}

fn limits() -> HostLimits {
    HostLimits {
        longest_sleep: Duration::from_secs(LONGEST),
        piece_limit: Duration::from_secs(LIMIT),
        // Real time: shutdown waits this long for a piece that still blocks.
        shutdown_limit: Duration::from_secs(1),
    }
}

fn spawn(registry: CoreRegistry, clock: &Arc<FakeClock>) -> (CoreHost, Reports) {
    spawn_with(registry, clock, limits(), ForkLock::new())
}

fn spawn_with_lock(
    registry: CoreRegistry,
    clock: &Arc<FakeClock>,
    fork_lock: ForkLock,
) -> (CoreHost, Reports) {
    spawn_with(registry, clock, limits(), fork_lock)
}

fn spawn_with(
    registry: CoreRegistry,
    clock: &Arc<FakeClock>,
    limits: HostLimits,
    fork_lock: ForkLock,
) -> (CoreHost, Reports) {
    let (tx, rx) = mpsc::channel();
    let report: ReportFn = Box::new(move |report| {
        // The test may have stopped reading; the report is then dropped.
        let _ = tx.send(report);
    });
    let config = HostConfig {
        fork_lock,
        ..config(clock, limits, report)
    };
    let host = CoreHost::spawn(registry, config).expect("the host starts");
    (host, Reports(rx))
}

fn config(clock: &Arc<FakeClock>, limits: HostLimits, report: ReportFn) -> HostConfig {
    HostConfig {
        limits,
        clock: Arc::clone(clock) as Arc<dyn HostClock>,
        report,
        fork_lock: ForkLock::new(),
    }
}

fn stop(host: CoreHost) {
    assert_eq!(host.shutdown(), ShutdownOutcome::Finished);
}

type Seen = Arc<Mutex<Vec<SystemTime>>>;

fn seen() -> Seen {
    Arc::new(Mutex::new(Vec::new()))
}

fn read(seen: &Seen) -> Vec<SystemTime> {
    seen.lock().expect("no test thread panicked").clone()
}

/// Registers a tick under `piece` that records each time it is given and wants `wake`.
fn record_tick(
    registry: &mut CoreRegistry,
    piece: &'static str,
    seen: &Seen,
    wake: Option<SystemTime>,
) {
    let seen = Arc::clone(seen);
    registry.on_tick(piece, move |now| {
        let seen = Arc::clone(&seen);
        async move {
            seen.lock().expect("no test thread panicked").push(now);
            Ok::<_, StoreClosed>(wake)
        }
    });
}

/// A gate a piece blocks its thread on until the test opens it, or the bound passes.
#[derive(Clone)]
struct Gate {
    entered: Arc<Mutex<Sender<()>>>,
    open: Arc<Mutex<Receiver<()>>>,
}

struct GateKeys {
    entered: Receiver<()>,
    open: Sender<()>,
}

impl GateKeys {
    fn wait_entered(&self, what: &str) {
        self.entered
            .recv_timeout(BOUND)
            .unwrap_or_else(|_| panic!("waited {BOUND:?} for {what} to block"));
    }

    fn open(&self) {
        self.open.send(()).expect("the blocked piece still waits");
    }
}

fn gate() -> (Gate, GateKeys) {
    let (entered_tx, entered) = mpsc::channel();
    let (open, open_rx) = mpsc::channel();
    (
        Gate {
            entered: Arc::new(Mutex::new(entered_tx)),
            open: Arc::new(Mutex::new(open_rx)),
        },
        GateKeys { entered, open },
    )
}

impl Gate {
    /// Blocks this thread, with no await, until the test opens the gate.
    fn block(&self) {
        let _ = self
            .entered
            .lock()
            .expect("no test thread panicked")
            .send(());
        let _ = self
            .open
            .lock()
            .expect("no test thread panicked")
            .recv_timeout(BOUND);
    }
}

/// Registers a start under `piece` that blocks on `gate`, then wants `wake`.
fn blocking_start(
    registry: &mut CoreRegistry,
    piece: &'static str,
    gate: &Gate,
    wake: Option<SystemTime>,
) {
    let gate = gate.clone();
    registry.on_start(piece, move |_| {
        let gate = gate.clone();
        async move {
            gate.block();
            Ok::<_, StoreClosed>(wake)
        }
    });
}

/// Registers a tick under `piece` whose first call waits, holding no thread, until the test
/// sends on the returned key or drops it. Later calls return at once.
fn waiting_tick(registry: &mut CoreRegistry, piece: &'static str) -> oneshot::Sender<()> {
    let (key, wait) = oneshot::channel();
    let wait = Arc::new(Mutex::new(Some(wait)));
    registry.on_tick(piece, move |_| {
        let wait = wait.lock().expect("no test thread panicked").take();
        async move {
            if let Some(wait) = wait {
                // A dropped key ends the wait too.
                let _ = wait.await;
            }
            Ok::<_, StoreClosed>(None)
        }
    });
    key
}

/// Registers a tick under `piece` whose first call blocks on `gate`; later calls return at once.
/// `calls` counts every call.
fn blocking_tick(
    registry: &mut CoreRegistry,
    piece: &'static str,
    gate: &Gate,
    calls: &Arc<AtomicUsize>,
) {
    let gate = gate.clone();
    let calls = Arc::clone(calls);
    registry.on_tick(piece, move |_| {
        let gate = gate.clone();
        let calls = Arc::clone(&calls);
        async move {
            if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                gate.block();
            }
            Ok::<_, StoreClosed>(None)
        }
    });
}

#[test]
fn the_starts_run_once_then_a_tick_comes_at_the_time_asked_and_not_before() {
    let clock = FakeClock::new(at(T0));
    let starts = seen();
    let ticks = seen();
    let mut registry = CoreRegistry::new();
    let start_seen = Arc::clone(&starts);
    registry.on_start("reminders", move |now| {
        let start_seen = Arc::clone(&start_seen);
        async move {
            start_seen
                .lock()
                .expect("no test thread panicked")
                .push(now);
            Ok::<_, StoreClosed>(Some(now + Duration::from_secs(30)))
        }
    });
    record_tick(&mut registry, "reminders", &ticks, None);
    let (host, reports) = spawn(registry, &clock);

    let first = reports.until("the start to run", |r| ran(r, "reminders", CallKind::Start));
    assert!(matches!(first[0], HostReport::Started { at: began } if began == at(T0)));
    clock.wait_for_sleep_until(at(T0 + 30));
    assert!(read(&ticks).is_empty(), "no tick before the time asked");

    clock.set(at(T0 + 30));
    let round = reports.until("the first tick", |r| ran(r, "reminders", CallKind::Tick));
    assert!(woke(&round[0], T0 + 30), "saw {round:?}");
    clock.set(at(T0 + 90));
    reports.until("the second tick", |r| ran(r, "reminders", CallKind::Tick));

    assert_eq!(read(&starts), vec![at(T0)]);
    assert_eq!(read(&ticks), vec![at(T0 + 30), at(T0 + 90)]);
    stop(host);
}

#[test]
fn with_no_wake_time_asked_a_tick_comes_after_the_longest_sleep() {
    let clock = FakeClock::new(at(T0));
    let ticks = seen();
    let mut registry = CoreRegistry::new();
    record_tick(&mut registry, "idle", &ticks, None);
    let (host, reports) = spawn(registry, &clock);

    clock.wait_for_sleep_until(at(T0 + LONGEST));
    assert!(read(&ticks).is_empty(), "no tick before the longest sleep");
    clock.set(at(T0 + LONGEST));
    reports.until("the tick after one longest sleep", |r| {
        ran(r, "idle", CallKind::Tick)
    });
    clock.wait_for_sleep_until(at(T0 + 2 * LONGEST));
    clock.set(at(T0 + 2 * LONGEST));
    reports.until("the tick after two longest sleeps", |r| {
        ran(r, "idle", CallKind::Tick)
    });

    assert_eq!(read(&ticks), vec![at(T0 + LONGEST), at(T0 + 2 * LONGEST)]);
    stop(host);
}

#[test]
fn after_a_wall_clock_jump_the_tick_comes_at_once_with_the_jumped_time() {
    let clock = FakeClock::new(at(T0));
    let ticks = seen();
    let mut registry = CoreRegistry::new();
    // Asks for a time far past the longest sleep, so the host must cap its sleep.
    record_tick(&mut registry, "late", &ticks, Some(at(T0 + 10_000)));
    let (host, reports) = spawn(registry, &clock);
    clock.wait_for_sleep_until(at(T0 + LONGEST));

    clock.set(at(T0 + LONGEST));
    reports.until("the first tick", |r| ran(r, "late", CallKind::Tick));
    clock.wait_for_sleep_until(at(T0 + 2 * LONGEST));

    clock.set(at(T0 + 5_000));
    let round = reports.until("the tick after the jump", |r| {
        ran(r, "late", CallKind::Tick)
    });
    assert!(woke(&round[0], T0 + 5_000), "saw {round:?}");

    assert_eq!(read(&ticks), vec![at(T0 + LONGEST), at(T0 + 5_000)]);
    assert!(
        clock.longest_sleep_asked() <= Duration::from_secs(LONGEST),
        "the host asked to sleep {:?} at once",
        clock.longest_sleep_asked()
    );
    stop(host);
}

#[test]
fn an_overdue_piece_is_named_and_the_next_piece_still_runs() {
    let clock = FakeClock::new(at(T0));
    let (gate, keys) = gate();
    let calls = Arc::new(AtomicUsize::new(0));
    let next = seen();
    let mut registry = CoreRegistry::new();
    blocking_tick(&mut registry, "slow", &gate, &calls);
    record_tick(&mut registry, "next", &next, None);
    let (host, reports) = spawn(registry, &clock);
    clock.wait_for_sleep_until(at(T0 + LONGEST));

    clock.set(at(T0 + LONGEST));
    keys.wait_entered("the slow piece");
    reports.until("the next piece's first tick", |r| {
        ran(r, "next", CallKind::Tick)
    });
    clock.set(at(T0 + LONGEST + LIMIT));
    let late = reports.until("the slow piece to be overdue", |r| overdue(r, "slow"));
    assert!(
        matches!(
            late.last(),
            Some(HostReport::Overdue { piece: "slow", call: CallKind::Tick, called_at })
                if *called_at == at(T0 + LONGEST)
        ),
        "saw {late:?}"
    );
    clock.set(at(T0 + 2 * LONGEST));
    reports.until("the next piece's later tick", |r| {
        ran(r, "next", CallKind::Tick)
    });

    assert_eq!(read(&next), vec![at(T0 + LONGEST), at(T0 + 2 * LONGEST)]);
    keys.open();
    reports.until("the slow piece to return", |r| {
        ran(r, "slow", CallKind::Tick)
    });
    stop(host);
}

#[test]
fn an_overdue_tick_is_not_started_twice_and_runs_again_after_it_returns() {
    let clock = FakeClock::new(at(T0));
    let (gate, keys) = gate();
    let calls = Arc::new(AtomicUsize::new(0));
    let steady = seen();
    let mut registry = CoreRegistry::new();
    blocking_tick(&mut registry, "stuck", &gate, &calls);
    record_tick(&mut registry, "steady", &steady, None);
    let (host, reports) = spawn(registry, &clock);
    clock.wait_for_sleep_until(at(T0 + LONGEST));
    let mut log = Vec::new();

    clock.set(at(T0 + LONGEST));
    keys.wait_entered("the stuck piece");
    log.extend(reports.until("the first round", |r| ran(r, "steady", CallKind::Tick)));
    clock.set(at(T0 + LONGEST + LIMIT));
    log.extend(reports.until("the first overdue", |r| overdue(r, "stuck")));
    for round in [2, 3] {
        clock.set(at(T0 + round * LONGEST));
        log.extend(reports.until("a later round", |r| ran(r, "steady", CallKind::Tick)));
    }
    keys.open();
    log.extend(reports.until("the stuck call to return", |r| {
        ran(r, "stuck", CallKind::Tick)
    }));
    clock.set(at(T0 + 4 * LONGEST));
    log.extend(reports.until("the stuck piece's next call", |r| {
        ran(r, "stuck", CallKind::Tick)
    }));
    log.extend(reports.drain());

    let story: Vec<String> = log
        .iter()
        .filter_map(|report| match report {
            HostReport::Woke { at: woke_at } => Some(format!(
                "woke {}",
                woke_at.duration_since(at(T0)).expect("after T0").as_secs()
            )),
            HostReport::Overdue { piece: "stuck", .. } => Some("overdue".to_owned()),
            HostReport::Ran { piece: "stuck", .. } => Some("ran".to_owned()),
            _ => None,
        })
        .collect();
    assert_eq!(
        story,
        vec![
            "woke 60", "overdue", "woke 120", "overdue", "woke 180", "overdue", "ran", "woke 240",
            "ran"
        ]
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    stop(host);
}

#[test]
fn a_piece_that_blocks_its_thread_does_not_delay_another_piece() {
    let clock = FakeClock::new(at(T0));
    let (gate, keys) = gate();
    let calls = Arc::new(AtomicUsize::new(0));
    let other = seen();
    let mut registry = CoreRegistry::new();
    blocking_tick(&mut registry, "blocker", &gate, &calls);
    record_tick(&mut registry, "other", &other, None);
    let (host, reports) = spawn(registry, &clock);
    clock.wait_for_sleep_until(at(T0 + LONGEST));

    clock.set(at(T0 + LONGEST));
    keys.wait_entered("the blocking piece");
    reports.until("the other piece's tick", |r| {
        ran(r, "other", CallKind::Tick)
    });
    // The blocker holds one worker now, so this tick needs the other worker and the host's loop.
    clock.set(at(T0 + 2 * LONGEST));
    reports.until("the other piece's tick while one blocks", |r| {
        ran(r, "other", CallKind::Tick)
    });

    assert_eq!(read(&other), vec![at(T0 + LONGEST), at(T0 + 2 * LONGEST)]);
    keys.open();
    reports.until("the blocking piece to return", |r| {
        ran(r, "blocker", CallKind::Tick)
    });
    stop(host);
}

#[test]
fn a_panicking_piece_is_named_and_the_others_still_run() {
    let clock = FakeClock::new(at(T0));
    let after = seen();
    let mut registry = CoreRegistry::new();
    registry.on_tick("boom", |_| async { broke() });
    record_tick(&mut registry, "after", &after, None);
    let (host, reports) = spawn(registry, &clock);
    clock.wait_for_sleep_until(at(T0 + LONGEST));

    clock.set(at(T0 + LONGEST));
    let round = reports.until_both(
        "a report on the panicking piece and the other piece's tick",
        |r| {
            matches!(
                r,
                HostReport::Panicked { .. } | HostReport::Ran { piece: "boom", .. }
            )
        },
        |r| ran(r, "after", CallKind::Tick),
    );
    assert_one_panic_named_boom(&round);
    clock.set(at(T0 + 2 * LONGEST));
    reports.until("the other piece's next tick", |r| {
        ran(r, "after", CallKind::Tick)
    });

    assert_eq!(read(&after), vec![at(T0 + LONGEST), at(T0 + 2 * LONGEST)]);
    stop(host);
}

fn broke() -> Result<Option<SystemTime>, StoreClosed> {
    panic!("the piece broke")
}

fn assert_one_panic_named_boom(round: &[HostReport]) {
    let panicked: Vec<_> = round
        .iter()
        .filter(|r| matches!(r, HostReport::Panicked { .. }))
        .collect();
    assert!(
        matches!(
            panicked.as_slice(),
            [HostReport::Panicked { piece: "boom", call: CallKind::Tick, message: Some(message) }]
                if message == "the piece broke"
        ),
        "saw {round:?}"
    );
}

#[test]
fn a_failing_piece_is_reported_with_its_error_and_the_others_still_run() {
    let clock = FakeClock::new(at(T0));
    let runs = seen();
    let mut registry = CoreRegistry::new();
    registry.on_tick("write", |_| async { Err(StoreClosed) });
    record_tick(&mut registry, "runs", &runs, Some(at(T0 + LONGEST + 5)));
    let (host, reports) = spawn(registry, &clock);
    clock.wait_for_sleep_until(at(T0 + LONGEST));

    clock.set(at(T0 + LONGEST));
    let round = reports.until_both(
        "the failing piece's report and the other piece's tick",
        |r| {
            matches!(
                r,
                HostReport::Failed { .. } | HostReport::Ran { piece: "write", .. }
            )
        },
        |r| ran(r, "runs", CallKind::Tick),
    );
    let failed: Vec<String> = round
        .iter()
        .filter_map(|r| match r {
            HostReport::Failed {
                piece,
                call: CallKind::Tick,
                error,
            } => Some(format!("{piece}: {error}")),
            _ => None,
        })
        .collect();
    assert_eq!(failed, vec!["write: the store is closed"], "saw {round:?}");
    // The working piece's wake time still leads the host.
    clock.wait_for_sleep_until(at(T0 + LONGEST + 5));
    assert_eq!(read(&runs), vec![at(T0 + LONGEST)]);
    stop(host);
}

/// An error whose `Display` panics.
#[derive(Debug)]
struct DisplayBreaks;

impl std::fmt::Display for DisplayBreaks {
    fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        panic!("the error's display broke")
    }
}

impl std::error::Error for DisplayBreaks {}

fn display_breaks() -> Result<Option<SystemTime>, DisplayBreaks> {
    Err(DisplayBreaks)
}

/// An error whose `Drop` panics.
#[derive(Debug, thiserror::Error)]
#[error("the store is closed")]
struct DropBreaks;

impl Drop for DropBreaks {
    fn drop(&mut self) {
        panic!("the error's drop broke")
    }
}

fn drop_breaks() -> Result<Option<SystemTime>, DropBreaks> {
    Err(DropBreaks)
}

/// The host's reports as plain lines, read with a bounded wait.
struct Lines(Receiver<String>);

impl Lines {
    /// Every line up to the point where one line is `first` and one is `second`, in any order.
    fn until_both(&self, what: &str, first: &str, second: &str) -> Vec<String> {
        let mut seen: Vec<String> = Vec::new();
        while !(seen.iter().any(|line| line == first) && seen.iter().any(|line| line == second)) {
            match self.0.recv_timeout(BOUND) {
                Ok(line) => seen.push(line),
                Err(_) => panic!("waited {BOUND:?} for {what}; saw {seen:?}"),
            }
        }
        seen
    }
}

/// What `report` says, as one line, formatted as the core's own report formats it.
fn line_of(report: &HostReport) -> String {
    match report {
        HostReport::Ran { piece, call, .. } => format!("{piece} {call:?} ran"),
        HostReport::Failed { piece, call, error } => format!("{piece} {call:?} failed: {error}"),
        HostReport::Panicked {
            piece,
            call,
            message,
        } => format!(
            "{piece} {call:?} panicked: {}",
            message.as_deref().unwrap_or("no message")
        ),
        other => format!("{other:?}"),
    }
}

/// A host whose report function formats each report and drops it on the host's own loop thread,
/// as the core's report does, and passes on only the line.
fn spawn_lined(registry: CoreRegistry, clock: &Arc<FakeClock>) -> (CoreHost, Lines) {
    let (tx, rx) = mpsc::channel();
    let report: ReportFn = Box::new(move |report| {
        let line = line_of(&report);
        drop(report);
        // The test may have stopped reading; the line is then dropped.
        let _ = tx.send(line);
    });
    let config = config(clock, limits(), report);
    let host = CoreHost::spawn(registry, config).expect("the host starts");
    (host, Lines(rx))
}

#[test]
fn an_error_whose_display_panics_is_that_calls_panic_and_the_host_goes_on() {
    let clock = FakeClock::new(at(T0));
    let after = seen();
    let mut registry = CoreRegistry::new();
    registry.on_tick("boom", |_| async { display_breaks() });
    record_tick(&mut registry, "after", &after, None);
    let (host, lines) = spawn_lined(registry, &clock);
    clock.wait_for_sleep_until(at(T0 + LONGEST));
    let panicked = "boom Tick panicked: the error's display broke";

    clock.set(at(T0 + LONGEST));
    let round = lines.until_both("the panic and the other tick", panicked, "after Tick ran");
    assert!(
        !round
            .iter()
            .any(|line| line.starts_with("boom Tick failed")),
        "saw {round:?}"
    );
    assert_eq!(host.died(), None, "the loop runs");
    clock.set(at(T0 + 2 * LONGEST));
    lines.until_both("both pieces' next calls", panicked, "after Tick ran");

    assert_eq!(read(&after), vec![at(T0 + LONGEST), at(T0 + 2 * LONGEST)]);
    assert_eq!(host.died(), None, "the loop runs");
    stop(host);
}

#[test]
fn an_error_whose_drop_panics_is_that_calls_panic_and_the_host_goes_on() {
    let clock = FakeClock::new(at(T0));
    let after = seen();
    let mut registry = CoreRegistry::new();
    registry.on_tick("boom", |_| async { drop_breaks() });
    record_tick(&mut registry, "after", &after, None);
    let (host, lines) = spawn_lined(registry, &clock);
    clock.wait_for_sleep_until(at(T0 + LONGEST));
    let panicked = "boom Tick panicked: the error's drop broke";

    clock.set(at(T0 + LONGEST));
    lines.until_both("the panic and the other tick", panicked, "after Tick ran");
    assert_eq!(host.died(), None, "the loop runs");
    clock.set(at(T0 + 2 * LONGEST));
    lines.until_both("both pieces' next calls", panicked, "after Tick ran");

    assert_eq!(read(&after), vec![at(T0 + LONGEST), at(T0 + 2 * LONGEST)]);
    assert_eq!(host.died(), None, "the loop runs");
    stop(host);
}

#[test]
fn a_panicking_start_is_named_with_its_kind_and_the_others_still_start_and_tick() {
    let clock = FakeClock::new(at(T0));
    let starts = seen();
    let ticks = seen();
    let mut registry = CoreRegistry::new();
    registry.on_start("boom", |_| async { broke() });
    record_start(&mut registry, "after", &starts);
    record_tick(&mut registry, "after", &ticks, None);
    let (host, reports) = spawn(registry, &clock);

    let round = reports.until_both(
        "a report on the panicking start and the other piece's start",
        |r| {
            matches!(
                r,
                HostReport::Panicked { .. } | HostReport::Ran { piece: "boom", .. }
            )
        },
        |r| ran(r, "after", CallKind::Start),
    );
    let panicked: Vec<_> = round
        .iter()
        .filter(|r| matches!(r, HostReport::Panicked { .. }))
        .collect();
    assert!(
        matches!(
            panicked.as_slice(),
            [HostReport::Panicked { piece: "boom", call: CallKind::Start, message: Some(message) }]
                if message == "the piece broke"
        ),
        "saw {round:?}"
    );
    assert_eq!(host.died(), None, "the loop runs");
    clock.wait_for_sleep_until(at(T0 + LONGEST));
    clock.set(at(T0 + LONGEST));
    reports.until("the other piece's tick", |r| {
        ran(r, "after", CallKind::Tick)
    });

    assert_eq!(read(&starts), vec![at(T0)]);
    assert_eq!(read(&ticks), vec![at(T0 + LONGEST)]);
    assert_eq!(host.died(), None, "the loop runs");
    stop(host);
}

#[test]
fn the_fork_lock_given_is_the_one_handed_out() {
    let clock = FakeClock::new(at(T0));
    let given = ForkLock::new();
    let (host, _reports) = spawn_with_lock(CoreRegistry::new(), &clock, given.clone());

    let handed_out = host.fork_lock();

    assert!(handed_out.is_same(&given));
    assert!(!handed_out.is_same(&ForkLock::new()));
    drop(handed_out.hold());
    stop(host);
}

#[test]
fn a_fork_lock_over_a_static_holds_that_very_mutex() {
    static PROCESS_LOCK: Mutex<()> = Mutex::new(());
    let lock = ForkLock::over(&PROCESS_LOCK);

    let guard = lock.hold();
    let taken_while_held = PROCESS_LOCK.try_lock().is_ok();
    drop(guard);
    let taken_after = PROCESS_LOCK.try_lock().is_ok();

    assert!(
        !taken_while_held,
        "the static was free while the fork lock was held"
    );
    assert!(
        taken_after,
        "the static stayed taken after the guard was dropped"
    );
}

#[test]
fn two_fork_locks_over_one_static_are_the_same_lock_and_a_new_one_is_not() {
    static PROCESS_LOCK: Mutex<()> = Mutex::new(());
    let first = ForkLock::over(&PROCESS_LOCK);
    let second = ForkLock::over(&PROCESS_LOCK);
    let own = ForkLock::new();

    assert!(first.is_same(&second));
    assert!(first.is_same(&first.clone()));
    assert!(!first.is_same(&own));
    assert!(!own.is_same(&first));
}

#[test]
fn after_the_wall_clock_jumps_back_the_tick_comes_at_once_and_limits_count_from_the_new_time() {
    let clock = FakeClock::new(at(T0));
    let (back_gate, back_keys) = gate();
    let (held_gate, held_keys) = gate();
    let back_calls = Arc::new(AtomicUsize::new(0));
    let held_calls = Arc::new(AtomicUsize::new(0));
    let mut registry = CoreRegistry::new();
    blocking_tick(&mut registry, "back", &back_gate, &back_calls);
    blocking_tick(&mut registry, "held", &held_gate, &held_calls);
    let (host, reports) = spawn(registry, &clock);
    clock.wait_for_sleep_until(at(T0 + LONGEST));

    clock.set(at(T0 + LONGEST));
    back_keys.wait_entered("the piece that returns after the jump");
    held_keys.wait_entered("the piece that stays held");
    clock.wait_for_sleep_until(at(T0 + LONGEST + LIMIT));
    // Far before the last wake. The return of the first call wakes the host's loop.
    clock.set(at(100));
    back_keys.open();
    reports.until("the wake right after the jump", |r| woke(r, 100));
    reports.until("the next call after the jump", |r| {
        ran(r, "back", CallKind::Tick)
    });
    clock.wait_for_sleep_until(at(100 + LIMIT));
    clock.set(at(100 + LIMIT));
    let late = reports.until("the held piece to be overdue", |r| overdue(r, "held"));
    assert!(
        matches!(
            late.last(),
            Some(HostReport::Overdue { piece: "held", call: CallKind::Tick, called_at })
                if *called_at == at(T0 + LONGEST)
        ),
        "saw {late:?}"
    );

    held_keys.open();
    reports.until("the held piece to return", |r| {
        ran(r, "held", CallKind::Tick)
    });
    assert_eq!(back_calls.load(Ordering::SeqCst), 2);
    stop(host);
}

#[test]
fn a_longest_sleep_of_zero_is_refused() {
    let clock = FakeClock::new(at(T0));
    let config = HostConfig {
        limits: HostLimits {
            longest_sleep: Duration::ZERO,
            ..limits()
        },
        clock: clock as Arc<dyn HostClock>,
        report: Box::new(|_| {}),
        fork_lock: ForkLock::new(),
    };

    let refused = CoreHost::spawn(CoreRegistry::new(), config).err();

    assert_eq!(
        refused.map(|error| error.kind()),
        Some(std::io::ErrorKind::InvalidInput)
    );
}

#[test]
fn a_note_a_tick_returns_is_reported_just_before_its_ran() {
    let clock = FakeClock::new(at(T0));
    let mut registry = CoreRegistry::new();
    registry.on_tick_noting("counts", |now| async move {
        Ok::<_, StoreClosed>(PieceOutcome::noted(
            Some(now + Duration::from_secs(5)),
            7_u32,
        ))
    });
    record_tick(&mut registry, "quiet", &seen(), None);
    let (host, reports) = spawn(registry, &clock);
    clock.wait_for_sleep_until(at(T0 + LONGEST));

    clock.set(at(T0 + LONGEST));
    let round = reports.until_both(
        "both ticks to return",
        |r| ran(r, "counts", CallKind::Tick),
        |r| ran(r, "quiet", CallKind::Tick),
    );
    let story: Vec<String> = round
        .iter()
        .filter_map(|report| match report {
            HostReport::Noted { piece, call, note } => {
                Some(format!("noted {piece} {call:?} {note}"))
            }
            HostReport::Ran { piece, .. } => Some(format!("ran {piece}")),
            _ => None,
        })
        .filter(|line| line.contains("counts"))
        .collect();
    assert_eq!(
        story,
        vec!["noted counts Tick 7", "ran counts"],
        "saw {round:?}"
    );
    let notes: Vec<_> = round
        .iter()
        .filter_map(|report| match report {
            HostReport::Noted { note, .. } => Some(note),
            _ => None,
        })
        .collect();
    assert_eq!(
        notes.len(),
        1,
        "the quiet piece says nothing; saw {round:?}"
    );
    assert_eq!(notes[0].downcast_ref::<u32>(), Some(&7));
    assert_eq!(notes[0].downcast_ref::<String>(), None);
    // The noting piece's wake time still leads the host.
    clock.wait_for_sleep_until(at(T0 + LONGEST + 5));
    stop(host);
}

#[test]
fn a_report_that_panics_ends_the_loop_and_the_handle_says_it_died() {
    let clock = FakeClock::new(at(T0));
    let ticks = seen();
    let mut registry = CoreRegistry::new();
    record_tick(&mut registry, "after", &ticks, None);
    let (tx, rx) = mpsc::channel();
    let report: ReportFn = Box::new(move |report| {
        if matches!(report, HostReport::Woke { .. }) {
            panic!("the report broke");
        }
        let _ = tx.send(report);
    });
    let host =
        CoreHost::spawn(registry, config(&clock, limits(), report)).expect("the host starts");
    let reports = Reports(rx);
    clock.wait_for_sleep_until(at(T0 + LONGEST));
    assert_eq!(host.died(), None, "the loop runs");

    clock.set(at(T0 + LONGEST));
    // The unwinding loop drops its report function, and with it the sender, just before it sets
    // the death. So the spin below is short.
    let mut seen_reports = Vec::new();
    loop {
        match reports.0.recv_timeout(BOUND) {
            Ok(report) => seen_reports.push(report),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => panic!(
                "waited {BOUND:?} for the dead loop to drop its reports; saw {seen_reports:?}"
            ),
        }
    }
    let deadline = Instant::now() + BOUND;
    let died = loop {
        if let Some(died) = host.died() {
            break died;
        }
        assert!(
            Instant::now() < deadline,
            "waited {BOUND:?} for the handle to say its loop died"
        );
        thread::yield_now();
    };

    assert_eq!(died.message.as_deref(), Some("the report broke"));
    assert!(read(&ticks).is_empty(), "the round died before its calls");
    assert_eq!(host.shutdown(), ShutdownOutcome::Died);
    assert!(
        !seen_reports
            .iter()
            .any(|r| matches!(r, HostReport::Stopped)),
        "a dead loop does not report a stop; saw {seen_reports:?}"
    );
}

mod real_wait {
    use super::*;

    #[test]
    fn shutdown_returns_within_its_bound_while_a_piece_still_blocks() {
        let clock = FakeClock::new(at(T0));
        let (gate, keys) = gate();
        let calls = Arc::new(AtomicUsize::new(0));
        let mut registry = CoreRegistry::new();
        blocking_tick(&mut registry, "hold", &gate, &calls);
        // The runtime waits its whole limit for the blocked worker, so the limit is the headroom
        // between a `Finished` and a `TimedOut` shutdown.
        let limits = HostLimits {
            shutdown_limit: Duration::from_secs(2),
            ..limits()
        };
        let (host, reports) = spawn_with(registry, &clock, limits, ForkLock::new());
        clock.wait_for_sleep_until(at(T0 + LONGEST));

        clock.set(at(T0 + LONGEST));
        keys.wait_entered("the holding piece");
        let (done_tx, done) = mpsc::channel();
        let stopper = thread::spawn(move || {
            let _ = done_tx.send(host.shutdown());
        });
        // Wide against the shutdown's own bound, and shorter than the gate's give-up time, so a
        // shutdown that waits for the piece fails.
        let wait = limits.shutdown_limit * 2 + Duration::from_secs(1);
        assert!(wait < BOUND, "the wait must end before the gate gives up");
        let outcome = done.recv_timeout(wait);
        keys.open();

        assert_eq!(
            outcome.expect("shutdown returned while the piece blocked"),
            ShutdownOutcome::Finished
        );
        stopper.join().expect("the stopping thread ends");
        assert!(
            reports
                .drain()
                .iter()
                .any(|r| matches!(r, HostReport::Stopped)),
            "the host reports its stop"
        );
    }

    #[test]
    fn shutdown_times_out_while_a_report_blocks_the_loop() {
        let clock = FakeClock::new(at(T0));
        let (gate, keys) = gate();
        let mut registry = CoreRegistry::new();
        record_tick(&mut registry, "idle", &seen(), None);
        let report: ReportFn = Box::new(move |report| {
            if matches!(report, HostReport::Woke { .. }) {
                gate.block();
            }
        });
        let limits = HostLimits {
            shutdown_limit: Duration::from_millis(100),
            ..limits()
        };
        let host =
            CoreHost::spawn(registry, config(&clock, limits, report)).expect("the host starts");
        clock.wait_for_sleep_until(at(T0 + LONGEST));

        clock.set(at(T0 + LONGEST));
        keys.wait_entered("the report");
        let outcome = host.shutdown();
        keys.open();

        assert_eq!(outcome, ShutdownOutcome::TimedOut);
    }
}

#[test]
fn dropping_the_host_returns_at_once_while_a_piece_still_blocks() {
    let clock = FakeClock::new(at(T0));
    let (gate, keys) = gate();
    let calls = Arc::new(AtomicUsize::new(0));
    let mut registry = CoreRegistry::new();
    blocking_tick(&mut registry, "hold", &gate, &calls);
    let (host, reports) = spawn(registry, &clock);
    clock.wait_for_sleep_until(at(T0 + LONGEST));

    clock.set(at(T0 + LONGEST));
    keys.wait_entered("the holding piece");
    let (dropped_tx, dropped) = mpsc::channel();
    let dropper = thread::spawn(move || {
        drop(host);
        let _ = dropped_tx.send(());
    });
    // Shorter than the gate's give-up time, so a drop that waits for the piece fails.
    let returned = dropped.recv_timeout(BOUND / 2);
    keys.open();

    returned.expect("dropping the host returned while the piece blocked");
    dropper.join().expect("the dropping thread ends");
    reports.until("the stop the drop asked for", |r| {
        matches!(r, HostReport::Stopped)
    });
}

#[test]
fn the_first_tick_waits_until_the_starts_are_settled() {
    let clock = FakeClock::new(at(T0));
    let (boot_gate, boot_keys) = gate();
    let (late_gate, late_keys) = gate();
    let ticks = seen();
    let mut registry = CoreRegistry::new();
    blocking_start(&mut registry, "boot", &boot_gate, None);
    // Asks for a tick while the boot start is still inside its limit.
    blocking_start(&mut registry, "late", &late_gate, Some(at(T0 + 5)));
    record_tick(&mut registry, "other", &ticks, None);
    let (host, reports) = spawn(registry, &clock);
    boot_keys.wait_entered("the boot start");
    late_keys.wait_entered("the late start");
    clock.wait_for_sleep_until(at(T0 + LIMIT));
    let asks = clock.asks();

    clock.set(at(T0 + 5));
    late_keys.open();
    reports.until("the late start to return", |r| {
        ran(r, "late", CallKind::Start)
    });
    clock.wait_for_asks_past(asks);
    let held = reports.drain();
    assert!(
        !held.iter().any(|r| matches!(r, HostReport::Woke { .. })),
        "no round while a start is inside its limit; saw {held:?}"
    );
    assert!(
        read(&ticks).is_empty(),
        "no tick while a start is inside its limit"
    );

    clock.set(at(T0 + LIMIT));
    let round = reports.until("the first tick", |r| ran(r, "other", CallKind::Tick));
    assert!(woke(&round[0], T0 + LIMIT), "saw {round:?}");
    assert!(
        round.iter().any(|r| matches!(
            r,
            HostReport::Overdue { piece: "boot", call: CallKind::Start, called_at }
                if *called_at == at(T0)
        )),
        "the boot start is reported overdue as a start; saw {round:?}"
    );
    assert_eq!(read(&ticks), vec![at(T0 + LIMIT)]);

    boot_keys.open();
    reports.until("the boot start to return", |r| {
        ran(r, "boot", CallKind::Start)
    });
    stop(host);
}

#[test]
fn a_piece_tick_waits_for_its_own_start_after_the_starts_are_settled() {
    let clock = FakeClock::new(at(T0));
    let (gate, keys) = gate();
    let own = seen();
    let other = seen();
    let mut registry = CoreRegistry::new();
    blocking_start(&mut registry, "boot", &gate, None);
    record_tick(&mut registry, "boot", &own, None);
    record_tick(&mut registry, "other", &other, None);
    let (host, reports) = spawn(registry, &clock);
    keys.wait_entered("the boot start");
    clock.wait_for_sleep_until(at(T0 + LIMIT));

    clock.set(at(T0 + LIMIT));
    reports.until("the boot start to be overdue", |r| overdue(r, "boot"));
    clock.wait_for_sleep_until(at(T0 + LONGEST));
    clock.set(at(T0 + LONGEST));
    reports.until("the other piece's first tick", |r| {
        ran(r, "other", CallKind::Tick)
    });
    assert!(
        read(&own).is_empty(),
        "no tick while the piece's own start runs"
    );

    keys.open();
    reports.until("the boot start to return", |r| {
        ran(r, "boot", CallKind::Start)
    });
    clock.set(at(T0 + 2 * LONGEST));
    reports.until_both(
        "both ticks after the start returned",
        |r| ran(r, "boot", CallKind::Tick),
        |r| ran(r, "other", CallKind::Tick),
    );

    assert_eq!(read(&own), vec![at(T0 + 2 * LONGEST)]);
    assert_eq!(read(&other), vec![at(T0 + LONGEST), at(T0 + 2 * LONGEST)]);
    stop(host);
}

#[test]
fn a_wake_time_at_the_call_time_is_ignored() {
    let clock = FakeClock::new(at(T0));
    let mut registry = CoreRegistry::new();
    registry.on_tick("same", |now| async move { Ok::<_, StoreClosed>(Some(now)) });
    let (host, reports) = spawn(registry, &clock);
    clock.wait_for_sleep_until(at(T0 + LONGEST));

    clock.set(at(T0 + LONGEST));
    reports.until("the tick", |r| ran(r, "same", CallKind::Tick));
    clock.wait_for_sleep_until(at(T0 + 2 * LONGEST));

    let early: Vec<SystemTime> = clock
        .wakes_asked()
        .into_iter()
        .filter(|wake| *wake > at(T0 + LONGEST) && *wake < at(T0 + LONGEST + LIMIT))
        .collect();
    assert!(
        early.is_empty(),
        "the host asked to wake early at {early:?}"
    );
    stop(host);
}

#[test]
fn a_wake_a_nanosecond_after_the_call_waits_for_the_least_round_gap() {
    let clock = FakeClock::new(at(T0));
    let ticks = seen();
    let mut registry = CoreRegistry::new();
    let tick_seen = Arc::clone(&ticks);
    registry.on_tick("eager", move |now| {
        let tick_seen = Arc::clone(&tick_seen);
        async move {
            tick_seen.lock().expect("no test thread panicked").push(now);
            Ok::<_, StoreClosed>(Some(now + Duration::from_nanos(1)))
        }
    });
    let (host, reports) = spawn(registry, &clock);
    clock.wait_for_sleep_until(at(T0 + LONGEST));

    clock.set(at(T0 + LONGEST));
    reports.until("the first tick", |r| ran(r, "eager", CallKind::Tick));
    let gap_end = at(T0 + LONGEST) + LEAST_ROUND_GAP;
    clock.wait_for_sleep_until(gap_end);
    let early: Vec<SystemTime> = clock
        .wakes_asked()
        .into_iter()
        .filter(|wake| *wake > at(T0 + LONGEST) && *wake < gap_end)
        .collect();
    assert!(
        early.is_empty(),
        "the host asked to wake early at {early:?}"
    );
    assert_eq!(read(&ticks), vec![at(T0 + LONGEST)]);

    clock.set(gap_end);
    reports.until("the tick after the gap", |r| {
        ran(r, "eager", CallKind::Tick)
    });
    assert_eq!(read(&ticks), vec![at(T0 + LONGEST), gap_end]);
    stop(host);
}

#[test]
fn an_overdue_start_stays_settled_after_the_wall_clock_jumps_back() {
    let clock = FakeClock::new(at(T0));
    let (gate, keys) = gate();
    let steady = seen();
    let mut registry = CoreRegistry::new();
    blocking_start(&mut registry, "boot", &gate, None);
    let waker = waiting_tick(&mut registry, "waker");
    record_tick(&mut registry, "steady", &steady, None);
    let (host, reports) = spawn(registry, &clock);
    keys.wait_entered("the boot start");
    clock.wait_for_sleep_until(at(T0 + LIMIT));

    clock.set(at(T0 + LIMIT));
    reports.until("the boot start to be overdue", |r| overdue(r, "boot"));
    clock.wait_for_sleep_until(at(T0 + LONGEST));
    clock.set(at(T0 + LONGEST));
    reports.until("the first round", |r| ran(r, "steady", CallKind::Tick));
    // Far before the last wake. The return of the waiting call wakes the host's loop.
    clock.set(at(100));
    waker.send(()).expect("the waiting tick still waits");
    let after = reports.until("the round right after the jump", |r| {
        ran(r, "steady", CallKind::Tick)
    });

    assert!(after.iter().any(|r| woke(r, 100)), "saw {after:?}");
    assert!(
        after.iter().any(|r| matches!(
            r,
            HostReport::Overdue {
                piece: "boot",
                call: CallKind::Start,
                ..
            }
        )),
        "the overdue start is reported again after the jump; saw {after:?}"
    );
    assert_eq!(read(&steady), vec![at(T0 + LONGEST), at(100)]);
    keys.open();
    reports.until("the boot start to return", |r| {
        ran(r, "boot", CallKind::Start)
    });
    stop(host);
}

/// The error `CoreHost::spawn` gives for `registry` under `limits`.
fn refusal(registry: CoreRegistry, limits: HostLimits) -> std::io::Error {
    let clock = FakeClock::new(at(T0));
    let given = config(&clock, limits, Box::new(|_| {}));
    match CoreHost::spawn(registry, given) {
        Ok(host) => {
            stop(host);
            panic!("the host started");
        }
        Err(error) => error,
    }
}

#[test]
fn a_piece_limit_past_the_end_of_time_is_refused() {
    let limits = HostLimits {
        piece_limit: Duration::MAX,
        ..limits()
    };

    let refused = refusal(CoreRegistry::new(), limits);

    assert_eq!(refused.kind(), std::io::ErrorKind::InvalidInput);
    assert!(
        refused.to_string().contains("piece limit"),
        "said {refused}"
    );
}

#[test]
fn a_longest_sleep_under_the_least_round_gap_is_refused() {
    let limits = HostLimits {
        longest_sleep: LEAST_ROUND_GAP / 2,
        ..limits()
    };

    let refused = refusal(CoreRegistry::new(), limits);

    assert_eq!(refused.kind(), std::io::ErrorKind::InvalidInput);
    assert!(
        refused.to_string().contains("longest sleep"),
        "said {refused}"
    );
}

#[test]
fn two_starts_or_two_ticks_under_one_name_are_refused() {
    let mut starts = CoreRegistry::new();
    starts.on_start("twice", |_| async { Ok::<_, StoreClosed>(None) });
    starts.on_start("twice", |_| async { Ok::<_, StoreClosed>(None) });
    let mut ticks = CoreRegistry::new();
    record_tick(&mut ticks, "again", &seen(), None);
    record_tick(&mut ticks, "again", &seen(), None);

    let refused_starts = refusal(starts, limits());
    let refused_ticks = refusal(ticks, limits());

    assert_eq!(refused_starts.kind(), std::io::ErrorKind::InvalidInput);
    assert_eq!(
        refused_starts.to_string(),
        r#"two start functions are registered under the name "twice""#
    );
    assert_eq!(refused_ticks.kind(), std::io::ErrorKind::InvalidInput);
    assert_eq!(
        refused_ticks.to_string(),
        r#"two tick functions are registered under the name "again""#
    );
}

/// Which half of a `ShimClock` panics once the test breaks it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Half {
    Now,
    Sleep,
}

/// A `FakeClock` seen through a shim: its first reading can be one of its own, and the test can
/// make one half panic.
struct ShimClock {
    inner: Arc<FakeClock>,
    /// The time the first `now` gives instead of the fake clock's, once.
    first_now: Mutex<Option<SystemTime>>,
    broken: Mutex<Option<Half>>,
}

impl ShimClock {
    fn new(inner: &Arc<FakeClock>, first_now: Option<SystemTime>) -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::clone(inner),
            first_now: Mutex::new(first_now),
            broken: Mutex::new(None),
        })
    }

    fn breaks(&self, half: Half) {
        *self.broken.lock().expect("no test thread panicked") = Some(half);
    }

    /// Panics when `half` is the broken one. No lock is held when it panics.
    fn panic_if_broken(&self, half: Half) {
        let broken = *self.broken.lock().expect("no test thread panicked");
        if broken == Some(half) {
            panic!("the clock broke");
        }
    }
}

impl HostClock for ShimClock {
    fn now(&self) -> SystemTime {
        self.panic_if_broken(Half::Now);
        let first = self
            .first_now
            .lock()
            .expect("no test thread panicked")
            .take();
        first.unwrap_or_else(|| self.inner.now())
    }

    fn sleep_until(&self, wake: SystemTime) -> BoxFuture<'static, ()> {
        self.panic_if_broken(Half::Sleep);
        self.inner.sleep_until(wake)
    }
}

/// Starts a host over `registry` that reads `clock` and reports through a channel.
fn spawn_on(
    registry: CoreRegistry,
    clock: Arc<ShimClock>,
    limits: HostLimits,
) -> (CoreHost, Reports) {
    let (tx, rx) = mpsc::channel();
    let config = HostConfig {
        limits,
        clock: clock as Arc<dyn HostClock>,
        report: Box::new(move |report| {
            // The test may have stopped reading; the report is then dropped.
            let _ = tx.send(report);
        }),
        fork_lock: ForkLock::new(),
    };
    let host = CoreHost::spawn(registry, config).expect("the host starts");
    (host, Reports(rx))
}

/// Waits until the host's loop has died: its report function is dropped, then the handle says
/// so. Returns how it died and every report it gave first.
fn wait_for_death(host: &CoreHost, reports: &Reports) -> (LoopDied, Vec<HostReport>) {
    let mut seen_reports = Vec::new();
    loop {
        match reports.0.recv_timeout(BOUND) {
            Ok(report) => seen_reports.push(report),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => panic!(
                "waited {BOUND:?} for the dead loop to drop its reports; saw {seen_reports:?}"
            ),
        }
    }
    let deadline = Instant::now() + BOUND;
    loop {
        if let Some(died) = host.died() {
            return (died, seen_reports);
        }
        assert!(
            Instant::now() < deadline,
            "waited {BOUND:?} for the handle to say its loop died"
        );
        thread::yield_now();
    }
}

/// Breaks `half` of the clock while the host sleeps, wakes it, and checks that the loop died.
fn a_clock_that_panics_ends_the_loop(half: Half) {
    let clock = FakeClock::new(at(T0));
    let shim = ShimClock::new(&clock, None);
    let mut registry = CoreRegistry::new();
    record_tick(&mut registry, "idle", &seen(), None);
    let (host, reports) = spawn_on(registry, Arc::clone(&shim), limits());
    clock.wait_for_sleep_until(at(T0 + LONGEST));
    assert_eq!(host.died(), None, "the loop runs");

    shim.breaks(half);
    clock.set(at(T0 + LONGEST));
    let (died, seen_reports) = wait_for_death(&host, &reports);

    assert_eq!(died.message.as_deref(), Some("the clock broke"), "{half:?}");
    assert_eq!(host.shutdown(), ShutdownOutcome::Died, "{half:?}");
    assert!(
        !seen_reports
            .iter()
            .any(|r| matches!(r, HostReport::Stopped)),
        "a dead loop does not report a stop; saw {seen_reports:?}"
    );
}

#[test]
fn a_clock_whose_now_panics_ends_the_loop_and_the_handle_says_it_died() {
    a_clock_that_panics_ends_the_loop(Half::Now);
}

#[test]
fn a_clock_whose_sleep_panics_ends_the_loop_and_the_handle_says_it_died() {
    a_clock_that_panics_ends_the_loop(Half::Sleep);
}

#[test]
fn a_report_that_panics_on_the_stop_makes_shutdown_say_died() {
    let clock = FakeClock::new(at(T0));
    let mut registry = CoreRegistry::new();
    record_tick(&mut registry, "idle", &seen(), None);
    let report: ReportFn = Box::new(|report| {
        if matches!(report, HostReport::Stopped) {
            panic!("the stop report broke");
        }
    });
    let host =
        CoreHost::spawn(registry, config(&clock, limits(), report)).expect("the host starts");
    clock.wait_for_sleep_until(at(T0 + LONGEST));
    assert_eq!(host.died(), None, "the loop runs");

    // A panic in the report of the stop makes shutdown say Died, not Finished.
    assert_eq!(host.shutdown(), ShutdownOutcome::Died);
}

/// The longest whole number of seconds that can still be added to `from`.
fn longest_addable(from: SystemTime) -> Duration {
    assert!(
        from.checked_add(Duration::from_secs(u64::MAX)).is_none(),
        "this platform's time reaches past u64::MAX seconds"
    );
    let (mut fits, mut overflows) = (0_u64, u64::MAX);
    while overflows - fits > 1 {
        let mid = fits + (overflows - fits) / 2;
        if from.checked_add(Duration::from_secs(mid)).is_some() {
            fits = mid;
        } else {
            overflows = mid;
        }
    }
    Duration::from_secs(fits)
}

#[test]
fn a_start_with_no_deadline_counts_as_settled() {
    // `spawn` checks the limit at the shim's first reading, T0. The loop begins one second
    // later, where the same limit reaches past the end of time, so the start has no deadline.
    let clock = FakeClock::new(at(T0 + 1));
    let shim = ShimClock::new(&clock, Some(at(T0)));
    let piece_limit = longest_addable(at(T0));
    assert!(at(T0 + 1).checked_add(piece_limit).is_none());
    let ticks = seen();
    let mut registry = CoreRegistry::new();
    let (key, wait) = oneshot::channel::<()>();
    let wait = Arc::new(Mutex::new(Some(wait)));
    registry.on_start("endless", move |_| {
        let wait = wait.lock().expect("no test thread panicked").take();
        async move {
            if let Some(wait) = wait {
                // A dropped key ends the wait too.
                let _ = wait.await;
            }
            Ok::<_, StoreClosed>(None)
        }
    });
    record_tick(&mut registry, "other", &ticks, None);
    let limits = HostLimits {
        piece_limit,
        ..limits()
    };
    let (host, reports) = spawn_on(registry, shim, limits);
    let began = reports.until("the host to begin", |r| {
        matches!(r, HostReport::Started { .. })
    });
    assert!(
        matches!(began.last(), Some(HostReport::Started { at: b }) if *b == at(T0 + 1)),
        "saw {began:?}"
    );
    clock.wait_for_sleep_until(at(T0 + 1 + LONGEST));

    clock.set(at(T0 + 1 + LONGEST));
    let round = reports.until("the first tick while the start still runs", |r| {
        ran(r, "other", CallKind::Tick)
    });

    assert!(
        round.iter().any(|r| woke(r, T0 + 1 + LONGEST)),
        "saw {round:?}"
    );
    assert!(
        !round.iter().any(|r| matches!(
            r,
            HostReport::Overdue { .. }
                | HostReport::Ran {
                    call: CallKind::Start,
                    ..
                }
        )),
        "the start still runs and is never overdue; saw {round:?}"
    );
    assert_eq!(read(&ticks), vec![at(T0 + 1 + LONGEST)]);
    key.send(()).expect("the start still waits");
    reports.until("the start to return", |r| {
        ran(r, "endless", CallKind::Start)
    });
    stop(host);
}

/// A host started with a gate, with its reports read as [`spawn`] reads them.
fn spawn_gated(
    registry: CoreRegistry,
    clock: &Arc<FakeClock>,
    gate: StartGate,
) -> (CoreHost, Reports) {
    let (tx, rx) = mpsc::channel();
    let report: ReportFn = Box::new(move |report| {
        // The test may have stopped reading; the report is then dropped.
        let _ = tx.send(report);
    });
    let host = CoreHost::spawn_gated(registry, config(clock, limits(), report), gate)
        .expect("the host starts");
    (host, Reports(rx))
}

/// A gate that answers `answer`, counts its calls in `asked` and sends the name of the thread
/// that asked it on `asker`.
fn answering(answer: bool, asked: &Arc<AtomicUsize>, asker: Sender<Option<String>>) -> StartGate {
    let asked = Arc::clone(asked);
    Box::new(move || {
        asked.fetch_add(1, Ordering::SeqCst);
        // The test has already failed when nobody hears this.
        let _ = asker.send(thread::current().name().map(str::to_owned));
        answer
    })
}

/// Registers a start under `piece` that records each time it is given and wants no wake.
fn record_start(registry: &mut CoreRegistry, piece: &'static str, seen: &Seen) {
    let seen = Arc::clone(seen);
    registry.on_start(piece, move |now| {
        let seen = Arc::clone(&seen);
        async move {
            seen.lock().expect("no test thread panicked").push(now);
            Ok::<_, StoreClosed>(None)
        }
    });
}

#[test]
fn a_host_whose_gate_says_no_calls_nothing_and_says_it_did_not_start() {
    let clock = FakeClock::new(at(T0));
    let starts = seen();
    let ticks = seen();
    let mut registry = CoreRegistry::new();
    record_start(&mut registry, "reminders", &starts);
    record_tick(&mut registry, "reminders", &ticks, None);
    let asked = Arc::new(AtomicUsize::new(0));
    let (asker, asking) = mpsc::channel();

    let (host, reports) = spawn_gated(registry, &clock, answering(false, &asked, asker));
    let seen_reports = reports.until("the host's end", |r| matches!(r, HostReport::NotStarted));
    let asking_thread = asking
        .recv_timeout(BOUND)
        .expect("the gate was asked within the bound");

    assert!(
        matches!(seen_reports.as_slice(), [HostReport::NotStarted]),
        "{seen_reports:?}"
    );
    assert_eq!(asking_thread.as_deref(), Some("core-host"));
    stop(host);
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert!(read(&starts).is_empty(), "a start ran: {:?}", read(&starts));
    assert!(read(&ticks).is_empty(), "a tick ran: {:?}", read(&ticks));
    assert_eq!(clock.asks(), 0, "the host's loop ran past its gate");
    let after = reports.drain();
    assert!(after.is_empty(), "{after:?}");
}

#[test]
fn a_host_whose_gate_says_yes_starts_and_ticks_as_before() {
    let clock = FakeClock::new(at(T0));
    let starts = seen();
    let ticks = seen();
    let mut registry = CoreRegistry::new();
    record_start(&mut registry, "reminders", &starts);
    record_tick(&mut registry, "reminders", &ticks, None);
    let asked = Arc::new(AtomicUsize::new(0));
    let (asker, asking) = mpsc::channel();

    let (host, reports) = spawn_gated(registry, &clock, answering(true, &asked, asker));
    let first = reports.until("the start's return", |r| {
        ran(r, "reminders", CallKind::Start)
    });
    assert!(
        matches!(first[0], HostReport::Started { at: began } if began == at(T0)),
        "{first:?}"
    );
    assert_eq!(read(&starts), [at(T0)]);
    assert!(read(&ticks).is_empty());

    clock.wait_for_sleep_until(at(T0 + LONGEST));
    clock.set(at(T0 + LONGEST));
    reports.until("the first tick", |r| ran(r, "reminders", CallKind::Tick));
    assert_eq!(read(&ticks), [at(T0 + LONGEST)]);
    assert_eq!(
        asking
            .recv_timeout(BOUND)
            .expect("the gate was asked")
            .as_deref(),
        Some("core-host")
    );
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    stop(host);
}

#[test]
fn a_stop_while_the_gate_is_asked_ends_the_host_before_its_start_round() {
    let clock = FakeClock::new(at(T0));
    let starts = seen();
    let ticks = seen();
    let mut registry = CoreRegistry::new();
    record_start(&mut registry, "reminders", &starts);
    record_tick(&mut registry, "reminders", &ticks, None);
    let (asked, asking) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let gate: StartGate = Box::new(move || {
        // The test has already failed when nobody hears this.
        let _ = asked.send(());
        released.recv_timeout(BOUND).is_ok()
    });

    let (host, reports) = spawn_gated(registry, &clock, gate);
    asking
        .recv_timeout(BOUND)
        .expect("the gate was asked within the bound");
    drop(host);
    release.send(()).expect("the gate still waits for the test");
    let seen_reports = reports.until("the host's end", |r| matches!(r, HostReport::NotStarted));

    assert!(
        matches!(seen_reports.as_slice(), [HostReport::NotStarted]),
        "{seen_reports:?}"
    );
    assert!(read(&starts).is_empty(), "a start ran: {:?}", read(&starts));
    assert!(read(&ticks).is_empty(), "a tick ran: {:?}", read(&ticks));
    assert_eq!(clock.asks(), 0, "the host's loop ran past its gate");
}

/// It fails when a job spawned through the host's handle from a plain thread does not run on the
/// host's runtime.
#[test]
fn a_job_spawned_through_the_handle_from_a_plain_thread_runs() {
    let clock = FakeClock::new(at(T0));
    let (host, _reports) = spawn(CoreRegistry::new(), &clock);
    let handle = host.handle();
    let (ran_tx, ran_rx) = mpsc::channel();

    let spawner = thread::spawn(move || {
        drop(handle.spawn(async move {
            // The test has already failed when nobody hears this.
            let _ = ran_tx.send(thread::current().name().map(str::to_owned));
        }));
    });
    spawner.join().expect("the spawning thread ends");

    let worker = ran_rx
        .recv_timeout(BOUND)
        .expect("the job ran within the bound");
    assert_eq!(worker.as_deref(), Some("core-host-worker"));
    stop(host);
}

/// It fails when a spawn through the handle of a host that has shut down hangs its caller, or
/// when the job still runs.
#[test]
fn a_spawn_after_shutdown_returns_at_once_and_the_job_never_runs() {
    let clock = FakeClock::new(at(T0));
    let (host, _reports) = spawn(CoreRegistry::new(), &clock);
    let handle = host.handle();
    stop(host);

    assert_a_spawn_is_cancelled(handle);
}

/// It fails when a spawn through the handle of a host whose loop died hangs its caller once
/// `shutdown` has said so, or when the job still runs.
#[test]
fn a_spawn_after_the_loop_died_returns_at_once_and_the_job_never_runs() {
    let clock = FakeClock::new(at(T0));
    let report: ReportFn = Box::new(|report| {
        if matches!(report, HostReport::Woke { .. }) {
            panic!("the report broke");
        }
    });
    let mut registry = CoreRegistry::new();
    record_tick(&mut registry, "idle", &seen(), None);
    let host =
        CoreHost::spawn(registry, config(&clock, limits(), report)).expect("the host starts");
    let handle = host.handle();
    clock.wait_for_sleep_until(at(T0 + LONGEST));
    clock.set(at(T0 + LONGEST));
    let deadline = Instant::now() + BOUND;
    while host.died().is_none() {
        assert!(
            Instant::now() < deadline,
            "waited {BOUND:?} for the handle to say its loop died"
        );
        thread::yield_now();
    }
    assert_eq!(host.shutdown(), ShutdownOutcome::Died);

    assert_a_spawn_is_cancelled(handle);
}

/// Spawns a job through `handle` of a host that has ended, from a plain thread, and checks that
/// the spawn and its join return within the bound, the join is cancelled, and the job never ran.
fn assert_a_spawn_is_cancelled(handle: tokio::runtime::Handle) {
    let (ran_tx, ran_rx) = mpsc::channel::<()>();
    let (joined_tx, joined_rx) = mpsc::channel();

    let spawner = thread::spawn(move || {
        let job = handle.spawn(async move {
            // The test has already failed when nobody hears this.
            let _ = ran_tx.send(());
        });
        let waiter = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("the test's own runtime starts");
        let joined = waiter.block_on(job).map_err(|error| error.is_cancelled());
        // The test has already failed when nobody hears this.
        let _ = joined_tx.send(joined);
    });

    let joined = joined_rx
        .recv_timeout(BOUND)
        .expect("the spawn and its join returned within the bound");
    assert_eq!(joined, Err(true), "the job was not cancelled");
    assert!(
        matches!(
            ran_rx.recv_timeout(BOUND),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ),
        "the job ran after the shutdown"
    );
    spawner.join().expect("the spawning thread ends");
}
