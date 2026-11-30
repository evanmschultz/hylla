//! The core's host as the daemon's hook keeps it, run in this test's own process with a log the
//! test reads.
//!
//! No test sleeps to pass time. Each wait is bounded and names what it waited for. The tests of the
//! tries give tiny waits between them, or waits far past every bound, which only a drop ends.

#![cfg(unix)]

use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::Duration;

use hylla_core::{Backoff, HostState, SpawnFn, kept_host, kept_host_with};
use hylla_runtime::core_host::{CoreHost, CoreRegistry, ForkLock, HostLimits, StartGate};
use hylla_sessions::serve::Start;

/// The socket the daemon of these hosts serves. No test binds it.
const SOCKET: &str = "/tmp/hc/s.sock";
/// The failure bound of every wait. A passing test never waits this long.
const BOUND: Duration = Duration::from_secs(10);
const LIMITS: HostLimits = HostLimits {
    longest_sleep: Duration::from_secs(60),
    piece_limit: Duration::from_secs(10),
    shutdown_limit: Duration::from_secs(1),
};
const STARTED: &str = "hylla-core: host started;";
const STOPPED: &str = "hylla-core: host stopped";
/// The one line of a host whose handle did not hold it when its pieces were due.
const NOT_STARTED: &str = concat!(
    "hylla-core: host not started; ",
    "the daemon did not hold it when its pieces were due"
);
/// The line of a host the starter did not keep within [`QUICK_KEEP`].
const NOT_KEPT: &str = "hylla-core: host did not start; serving without it: not kept within 1ms";
/// How long a host waits to be kept: far past every bound, so only a keep or a drop ends it.
const KEEP: Duration = Duration::from_secs(600);
/// A keep wait the test's start function outlasts.
const QUICK_KEEP: Duration = Duration::from_millis(1);
/// The name of the piece a recording registry holds.
const RECORDED: &str = "recorded";
/// The line of the recording piece's start.
const RECORDED_START: &str = "hylla-core: host recorded start ran;";
const REFUSED: &str = "hylla-core: host did not start; serving without it:";
/// The start of the line for each failed try.
const FAILED: &str = "hylla-core: host did not start (try ";
/// The last line once the tries have run out.
const GAVE_UP: &str = concat!(
    "hylla-core: host gave up after 3 tries; ",
    "the daemon serves without a core host until it restarts"
);
/// The one line of a start that panicked.
const PANICKED: &str = "hylla-core: host did not start; serving without it: the start panicked";
/// The error each failing try gives.
const NO_RUNTIME: &str = "no runtime";
/// Three tries, with waits of a few milliseconds.
const QUICK: Backoff = Backoff {
    first: Duration::from_millis(1),
    factor: 2,
    cap: Duration::from_millis(4),
    tries: 3,
};
/// Three tries, with waits far past [`BOUND`]: a starter that a drop does not wake is still
/// waiting when the test gives up on it.
const SLOW: Backoff = Backoff {
    first: Duration::from_secs(600),
    factor: 2,
    cap: Duration::from_secs(600),
    tries: 3,
};

/// A daemon's log as a test sees it. The sink the host is given is a plain function, so each test
/// keeps its own log in a static and gives a function that writes there.
struct Log {
    lines: Mutex<Vec<String>>,
    grew: Condvar,
}

impl Log {
    const fn new() -> Self {
        Self {
            lines: Mutex::new(Vec::new()),
            grew: Condvar::new(),
        }
    }

    fn lines(&self) -> MutexGuard<'_, Vec<String>> {
        self.lines.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn push(&self, line: &str) {
        self.lines().push(line.to_owned());
        self.grew.notify_all();
    }

    /// The whole log, once a line starting with `wanted` is in it.
    fn until(&self, what: &str, wanted: &str) -> Vec<String> {
        let (lines, waited) = self
            .grew
            .wait_timeout_while(self.lines(), BOUND, |lines| {
                !lines.iter().any(|line| line.starts_with(wanted))
            })
            .unwrap_or_else(PoisonError::into_inner);
        assert!(
            !waited.timed_out(),
            "waited {BOUND:?} for {what}; the log has {:#?}",
            *lines
        );
        lines.clone()
    }
}

/// The socket each host is given.
fn socket() -> PathBuf {
    PathBuf::from(SOCKET)
}

/// The line of the failed try `tried` of 3.
fn failed(tried: u32) -> String {
    format!("{FAILED}{tried} of 3): {NO_RUNTIME}")
}

/// How many lines of `log` are `line`.
fn count(log: &[String], line: &str) -> usize {
    log.iter().filter(|seen| seen.as_str() == line).count()
}

/// A start function that fails its first `fails` tries and then starts the real host, counting
/// its tries in `tried`. The receiver disconnects once the starter has dropped the function,
/// which it does as its thread ends.
fn failing(fails: u32, tried: Arc<AtomicU32>) -> (SpawnFn, mpsc::Receiver<()>) {
    let (alive, ended) = mpsc::channel::<()>();
    let spawn: SpawnFn = Box::new(move |registry, config, gate| {
        let _alive = &alive;
        let this = tried.fetch_add(1, Ordering::SeqCst) + 1;
        if this <= fails {
            Err(io::Error::other(NO_RUNTIME))
        } else {
            CoreHost::spawn_gated(registry, config, gate)
        }
    });
    (spawn, ended)
}

/// A start function that says on `entered` that it was called, waits until the test sends on
/// `go`, and then starts the real host. With `called`, the host runs over [`recording`] in place
/// of the daemon's registry. The receiver disconnects as in [`failing`].
fn held(
    entered: mpsc::Sender<()>,
    go: mpsc::Receiver<()>,
    called: Option<Arc<AtomicU32>>,
) -> (SpawnFn, mpsc::Receiver<()>) {
    let (alive, ended) = mpsc::channel::<()>();
    let spawn: SpawnFn = Box::new(move |registry, config, gate| {
        let _alive = &alive;
        // The test has already failed when nobody hears this.
        let _ = entered.send(());
        go.recv_timeout(BOUND * 2)
            .map_err(|e| io::Error::other(format!("the test never let the start go: {e}")))?;
        let registry = called.as_ref().map_or(registry, recording);
        CoreHost::spawn_gated(registry, config, gate)
    });
    (spawn, ended)
}

/// A registry of one piece, [`RECORDED`], whose start and tick each count their calls in
/// `called`.
fn recording(called: &Arc<AtomicU32>) -> CoreRegistry {
    let mut registry = CoreRegistry::new();
    let on_start = Arc::clone(called);
    registry.on_start(RECORDED, move |_| {
        on_start.fetch_add(1, Ordering::SeqCst);
        async { Ok::<_, io::Error>(None) }
    });
    let on_tick = Arc::clone(called);
    registry.on_tick(RECORDED, move |_| {
        on_tick.fetch_add(1, Ordering::SeqCst);
        async { Ok::<_, io::Error>(None) }
    });
    registry
}

/// A start function that panics on every call, counting its calls in `tried`. The receiver
/// disconnects as in [`failing`].
fn panicking(tried: Arc<AtomicU32>) -> (SpawnFn, mpsc::Receiver<()>) {
    let (alive, ended) = mpsc::channel::<()>();
    let spawn: SpawnFn = Box::new(move |_, _, _| {
        let _alive = &alive;
        tried.fetch_add(1, Ordering::SeqCst);
        panic!("the test's start panics");
    });
    (spawn, ended)
}

/// Waits for the starter's thread to end, which drops its start function.
fn starter_ended(ended: &mpsc::Receiver<()>) {
    assert_eq!(
        ended.recv_timeout(BOUND),
        Err(mpsc::RecvTimeoutError::Disconnected),
        "the starter still ran after {BOUND:?}"
    );
}

#[test]
fn dropping_the_kept_host_returns_at_once_and_the_host_stops() {
    static LOG: Log = Log::new();
    /// Holds the host's stop report until the test lets it go, so a drop that waited for the host
    /// would not come back in time. It holds twice as long as the test waits for the drop.
    static RELEASED: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
    fn sink(line: &str) {
        if line == STOPPED {
            let (released, freed) = &RELEASED;
            let held = released.lock().unwrap_or_else(PoisonError::into_inner);
            drop(
                freed
                    .wait_timeout_while(held, BOUND * 2, |released| !*released)
                    .unwrap_or_else(PoisonError::into_inner),
            );
        }
        LOG.push(line);
    }
    let kept = kept_host(
        Start::Serve,
        socket(),
        hylla_sessions::fork_lock(),
        sink,
        LIMITS,
    );
    LOG.until("the host's start", STARTED);
    assert!(
        matches!(kept.settled_within(BOUND), HostState::Hosting(_)),
        "the handle holds no host"
    );

    let (returned, came_back) = mpsc::channel();
    let dropping = thread::spawn(move || {
        drop(kept);
        let _ = returned.send(());
    });
    let dropped = came_back.recv_timeout(BOUND);
    let (released, freed) = &RELEASED;
    *released.lock().unwrap_or_else(PoisonError::into_inner) = true;
    freed.notify_all();
    dropping.join().expect("the dropping thread ends");
    let log = LOG.until("the host's stop", STOPPED);

    assert!(dropped.is_ok(), "the drop waited for the host's stop");
    assert_eq!(count(&log, STOPPED), 1, "{log:#?}");
}

#[test]
fn the_hosts_fork_lock_is_the_daemons() {
    static LOG: Log = Log::new();
    fn sink(line: &str) {
        LOG.push(line);
    }
    let kept = kept_host(
        Start::Import,
        socket(),
        hylla_sessions::fork_lock(),
        sink,
        LIMITS,
    );

    let HostState::Hosting(handed_out) = kept.settled_within(BOUND) else {
        panic!("no host within {BOUND:?}: {:#?}", *LOG.lines());
    };

    assert!(handed_out.is_same(&ForkLock::over(hylla_sessions::fork_lock())));
    assert!(!handed_out.is_same(&ForkLock::new()));
    let log = LOG.until("the host's start", STARTED);
    assert!(
        log.iter()
            .any(|line| line.starts_with(&format!("{STARTED} start=import at_ms="))),
        "{log:#?}"
    );
    drop(kept);
    LOG.until("the host's stop", STOPPED);
}

/// Limits the host refuses never pass, so they end the tries at the first: one line, no host.
#[test]
fn refused_limits_are_one_line_and_no_host_with_no_second_try() {
    static LOG: Log = Log::new();
    fn sink(line: &str) {
        LOG.push(line);
    }
    let refused = HostLimits {
        longest_sleep: Duration::ZERO,
        ..LIMITS
    };

    let kept = kept_host(
        Start::Serve,
        socket(),
        hylla_sessions::fork_lock(),
        sink,
        refused,
    );

    assert!(
        matches!(kept.settled_within(BOUND), HostState::Without),
        "a host started on refused limits, or the tries went on: {:#?}",
        *LOG.lines()
    );
    let log = LOG.lines().clone();
    assert_eq!(log.len(), 1, "{log:#?}");
    assert!(log[0].starts_with(REFUSED), "{log:#?}");
    assert!(log[0].contains("longest sleep"), "{log:#?}");
}

#[test]
fn a_start_that_fails_twice_is_tried_again_and_the_host_then_runs() {
    static LOG: Log = Log::new();
    fn sink(line: &str) {
        LOG.push(line);
    }
    let tried = Arc::new(AtomicU32::new(0));
    let (spawn, ended) = failing(2, Arc::clone(&tried));

    let kept = kept_host_with(
        Start::Serve,
        socket(),
        hylla_sessions::fork_lock(),
        sink,
        LIMITS,
        QUICK,
        KEEP,
        spawn,
    );
    let log = LOG.until("the host's start", STARTED);
    let state = kept.settled_within(BOUND);
    starter_ended(&ended);

    assert!(matches!(state, HostState::Hosting(_)), "{log:#?}");
    assert_eq!(tried.load(Ordering::SeqCst), 3);
    assert_eq!(log.len(), 3, "{log:#?}");
    assert_eq!(log[0], failed(1), "{log:#?}");
    assert_eq!(log[1], failed(2), "{log:#?}");
    assert!(log[2].starts_with(STARTED), "{log:#?}");
    drop(kept);
    let log = LOG.until("the host's stop", STOPPED);
    assert_eq!(count(&log, STOPPED), 1, "{log:#?}");
}

#[test]
fn a_start_that_always_fails_is_tried_three_times_then_given_up() {
    static LOG: Log = Log::new();
    fn sink(line: &str) {
        LOG.push(line);
    }
    let tried = Arc::new(AtomicU32::new(0));
    let (spawn, ended) = failing(u32::MAX, Arc::clone(&tried));

    let kept = kept_host_with(
        Start::Serve,
        socket(),
        hylla_sessions::fork_lock(),
        sink,
        LIMITS,
        QUICK,
        KEEP,
        spawn,
    );
    LOG.until("the last line", GAVE_UP);
    let state = kept.settled_within(BOUND);
    starter_ended(&ended);

    assert!(matches!(state, HostState::Without), "{:#?}", *LOG.lines());
    assert_eq!(tried.load(Ordering::SeqCst), 3);
    // The starter has ended and no host ran, so nothing more can come.
    let log = LOG.lines().clone();
    assert_eq!(log, [failed(1), failed(2), failed(3), GAVE_UP.to_owned()]);
}

/// A start that panicked would panic again: one line, no host, and no second try, though the
/// tries left would come within milliseconds.
#[test]
fn a_start_that_panics_is_one_line_and_no_host_with_no_second_try() {
    static LOG: Log = Log::new();
    fn sink(line: &str) {
        LOG.push(line);
    }
    let tried = Arc::new(AtomicU32::new(0));
    let (spawn, ended) = panicking(Arc::clone(&tried));

    let kept = kept_host_with(
        Start::Serve,
        socket(),
        hylla_sessions::fork_lock(),
        sink,
        LIMITS,
        QUICK,
        KEEP,
        spawn,
    );
    LOG.until("the panicked start's line", PANICKED);
    let state = kept.settled_within(BOUND);
    starter_ended(&ended);

    assert!(matches!(state, HostState::Without), "{:#?}", *LOG.lines());
    assert_eq!(tried.load(Ordering::SeqCst), 1, "{:#?}", *LOG.lines());
    // The starter has ended and no host ran, so nothing more can come.
    let log = LOG.lines().clone();
    assert_eq!(log, [PANICKED.to_owned()]);
}

#[test]
fn dropping_the_handle_while_the_starter_waits_ends_the_tries_at_once() {
    static LOG: Log = Log::new();
    fn sink(line: &str) {
        LOG.push(line);
    }
    let tried = Arc::new(AtomicU32::new(0));
    let (spawn, ended) = failing(u32::MAX, Arc::clone(&tried));
    let kept = kept_host_with(
        Start::Serve,
        socket(),
        hylla_sessions::fork_lock(),
        sink,
        LIMITS,
        SLOW,
        KEEP,
        spawn,
    );
    LOG.until("the first failed try", FAILED);

    let (returned, came_back) = mpsc::channel();
    let dropping = thread::spawn(move || {
        drop(kept);
        let _ = returned.send(());
    });
    let dropped = came_back.recv_timeout(BOUND);
    assert!(dropped.is_ok(), "the drop waited for the starter");
    dropping.join().expect("the dropping thread ends");
    starter_ended(&ended);

    assert_eq!(tried.load(Ordering::SeqCst), 1);
    assert_eq!(*LOG.lines(), [failed(1)]);
}

/// The late host of an old daemon: its start returns after the handle was dropped, so it must
/// not run a piece that would write to a store the new daemon owns.
#[test]
fn a_start_that_succeeds_after_the_drop_runs_no_piece() {
    static LOG: Log = Log::new();
    fn sink(line: &str) {
        LOG.push(line);
    }
    let called = Arc::new(AtomicU32::new(0));
    let (entered_tx, entered) = mpsc::channel();
    let (go_tx, go) = mpsc::channel();
    let (spawn, ended) = held(entered_tx, go, Some(Arc::clone(&called)));
    let kept = kept_host_with(
        Start::Serve,
        socket(),
        hylla_sessions::fork_lock(),
        sink,
        LIMITS,
        SLOW,
        KEEP,
        spawn,
    );
    entered
        .recv_timeout(BOUND)
        .expect("the start was tried within the bound");

    drop(kept);
    go_tx.send(()).expect("the start still waits for the test");
    LOG.until("the line of the host started after the drop", NOT_STARTED);
    starter_ended(&ended);

    // The host's loop ended with that line, so nothing more can come.
    let log = LOG.lines().clone();
    assert_eq!(log, [NOT_STARTED.to_owned()]);
    assert_eq!(called.load(Ordering::SeqCst), 0, "{log:#?}");
}

/// The same held start, let go while the handle still holds it: the host runs its pieces.
#[test]
fn a_start_that_succeeds_before_the_drop_runs_its_pieces() {
    static LOG: Log = Log::new();
    fn sink(line: &str) {
        LOG.push(line);
    }
    let called = Arc::new(AtomicU32::new(0));
    let (entered_tx, entered) = mpsc::channel();
    let (go_tx, go) = mpsc::channel();
    let (spawn, ended) = held(entered_tx, go, Some(Arc::clone(&called)));
    let kept = kept_host_with(
        Start::Serve,
        socket(),
        hylla_sessions::fork_lock(),
        sink,
        LIMITS,
        SLOW,
        KEEP,
        spawn,
    );
    entered
        .recv_timeout(BOUND)
        .expect("the start was tried within the bound");

    go_tx.send(()).expect("the start still waits for the test");
    let log = LOG.until("the recording piece's start", RECORDED_START);
    starter_ended(&ended);

    assert!(log[0].starts_with(STARTED), "{log:#?}");
    assert!(called.load(Ordering::SeqCst) >= 1, "{log:#?}");
    assert_eq!(count(&log, NOT_STARTED), 0, "{log:#?}");
    drop(kept);
    LOG.until("the host's stop", STOPPED);
}

/// A host whose gate stops waiting before the starter keeps it runs no piece, and the daemon
/// serves without it.
#[test]
fn a_host_not_kept_within_the_keep_wait_runs_no_piece_and_is_not_kept() {
    static LOG: Log = Log::new();
    fn sink(line: &str) {
        LOG.push(line);
    }
    let called = Arc::new(AtomicU32::new(0));
    let recorded = Arc::clone(&called);
    // The start returns only once the gate has answered, so the gate's wait passes first.
    let spawn: SpawnFn = Box::new(move |_, config, gate| {
        let (answered, answer) = mpsc::channel();
        let gate: StartGate = Box::new(move || {
            let yes = gate();
            // The test has already failed when nobody hears this.
            let _ = answered.send(yes);
            yes
        });
        let host = CoreHost::spawn_gated(recording(&recorded), config, gate)?;
        let yes = answer
            .recv_timeout(BOUND)
            .map_err(|e| io::Error::other(format!("the gate never answered: {e}")))?;
        assert!(!yes, "the gate said yes before the host was kept");
        Ok(host)
    });
    let kept = kept_host_with(
        Start::Serve,
        socket(),
        hylla_sessions::fork_lock(),
        sink,
        LIMITS,
        SLOW,
        QUICK_KEEP,
        spawn,
    );

    let state = kept.settled_within(BOUND);
    LOG.until("the host's own line", NOT_STARTED);
    let log = LOG.until("the starter's line", NOT_KEPT);

    assert!(matches!(state, HostState::Without), "{log:#?}");
    assert_eq!(count(&log, NOT_STARTED), 1, "{log:#?}");
    assert_eq!(count(&log, NOT_KEPT), 1, "{log:#?}");
    assert_eq!(log.len(), 2, "{log:#?}");
    assert_eq!(called.load(Ordering::SeqCst), 0, "{log:#?}");
}

/// The hook's work returns before the first try ends: the try is held until the handle is back.
#[test]
fn the_handle_comes_back_before_the_first_try_ends() {
    static LOG: Log = Log::new();
    fn sink(line: &str) {
        LOG.push(line);
    }
    let (entered_tx, entered) = mpsc::channel();
    let (go_tx, go) = mpsc::channel();
    let (spawn, ended) = held(entered_tx, go, None);
    let (handed, handle) = mpsc::channel();
    let hooking = thread::spawn(move || {
        let kept = kept_host_with(
            Start::Serve,
            socket(),
            hylla_sessions::fork_lock(),
            sink,
            LIMITS,
            SLOW,
            KEEP,
            spawn,
        );
        // The test has already failed when nobody takes it.
        let _ = handed.send(kept);
    });

    let kept = handle
        .recv_timeout(BOUND)
        .expect("the handle came back while the first try was held");
    hooking.join().expect("the hooking thread ends");
    assert!(matches!(
        kept.settled_within(Duration::ZERO),
        HostState::Trying
    ));
    entered
        .recv_timeout(BOUND)
        .expect("the start was tried on its own thread");
    assert!(LOG.lines().is_empty(), "{:#?}", *LOG.lines());
    go_tx.send(()).expect("the start still waits for the test");
    let log = LOG.until("the host's start", STARTED);
    assert!(
        matches!(kept.settled_within(BOUND), HostState::Hosting(_)),
        "{log:#?}"
    );
    drop(kept);
    LOG.until("the host's stop", STOPPED);
    starter_ended(&ended);
}

/// The started line names the socket the host's starter was given. The path is not the one the
/// other tests give, and holds a space, so a path made up or cut by the starter fails here.
#[test]
fn the_started_line_names_the_socket_it_was_given() {
    const GIVEN: &str = "/tmp/hc/a given/s.sock";
    static LOG: Log = Log::new();
    fn sink(line: &str) {
        LOG.push(line);
    }
    let kept = kept_host(
        Start::Serve,
        PathBuf::from(GIVEN),
        hylla_sessions::fork_lock(),
        sink,
        LIMITS,
    );

    let log = LOG.until("the host's start", STARTED);
    let started: Vec<&String> = log
        .iter()
        .filter(|line| line.starts_with(STARTED))
        .collect();
    assert_eq!(started.len(), 1, "{log:#?}");
    assert!(
        started[0].ends_with(&format!(" socket={GIVEN}")),
        "{log:#?}"
    );
    drop(kept);
    LOG.until("the host's stop", STOPPED);
}
