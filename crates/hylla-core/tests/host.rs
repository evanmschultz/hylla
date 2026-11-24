//! The core's host as the daemon's hook keeps it, run in this test's own process with a log the
//! test reads.
//!
//! No test sleeps to pass time. Each wait is bounded and names what it waited for.

#![cfg(unix)]

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::Duration;

use hylla_core::kept_host;
use hylla_runtime::core_host::{CoreHost, ForkLock, HostLimits};
use hylla_sessions::serve::Start;

/// The failure bound of every wait. A passing test never waits this long.
const BOUND: Duration = Duration::from_secs(10);
const LIMITS: HostLimits = HostLimits {
    longest_sleep: Duration::from_secs(60),
    piece_limit: Duration::from_secs(10),
    shutdown_limit: Duration::from_secs(1),
};
const STARTED: &str = "hylla-core: host started;";
const STOPPED: &str = "hylla-core: host stopped";
const REFUSED: &str = "hylla-core: host did not start; serving without it:";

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

#[test]
fn dropping_the_kept_host_returns_at_once_and_the_host_stops() {
    static LOG: Log = Log::new();
    /// Holds the host's stop report until the test lets it go, so a drop that waited for the host
    /// would not come back in time.
    static RELEASED: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
    fn sink(line: &str) {
        if line == STOPPED {
            let (released, freed) = &RELEASED;
            let held = released.lock().unwrap_or_else(PoisonError::into_inner);
            drop(
                freed
                    .wait_timeout_while(held, BOUND, |released| !*released)
                    .unwrap_or_else(PoisonError::into_inner),
            );
        }
        LOG.push(line);
    }
    let kept = kept_host(Start::Serve, hylla_sessions::fork_lock(), sink, LIMITS)
        .expect("the host starts");
    LOG.until("the host's start", STARTED);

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
    let stopped = log.iter().filter(|line| line.as_str() == STOPPED).count();
    assert_eq!(stopped, 1, "{log:#?}");
}

#[test]
fn the_hosts_fork_lock_is_the_daemons() {
    static LOG: Log = Log::new();
    fn sink(line: &str) {
        LOG.push(line);
    }
    let kept = kept_host(Start::Import, hylla_sessions::fork_lock(), sink, LIMITS)
        .expect("the host starts");

    let handed_out = kept
        .downcast_ref::<CoreHost>()
        .expect("the kept value is the host's handle")
        .fork_lock();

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

#[test]
fn a_host_that_cannot_start_is_one_line_and_nothing_kept() {
    static LOG: Log = Log::new();
    fn sink(line: &str) {
        LOG.push(line);
    }
    let refused = HostLimits {
        longest_sleep: Duration::ZERO,
        ..LIMITS
    };

    let kept = kept_host(Start::Serve, hylla_sessions::fork_lock(), sink, refused);

    assert!(kept.is_none(), "a host started on refused limits");
    let log = LOG.lines().clone();
    assert_eq!(log.len(), 1, "{log:#?}");
    assert!(log[0].starts_with(REFUSED), "{log:#?}");
    assert!(log[0].contains("longest sleep"), "{log:#?}");
}
