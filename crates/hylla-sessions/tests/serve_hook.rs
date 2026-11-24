//! The pre-serve hook on the daemon's real entries: a copy of this test binary
//! runs the daemon through `main_from_with` or `app_entry_with` with a hook,
//! and each check reads that daemon's log. A handover starts its new daemon
//! from the old one's own program with only the daemon's own arguments, which
//! a test binary cannot take, so no test reaches the hook on a real take-over:
//! `serve.rs` checks only the label the hook is told, and this file only that
//! the re-exec of an app-run import runs no hook.

#![cfg(unix)]

use std::ffi::OsString;
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use hylla_sessions::identify;
use hylla_sessions::serve::{APP_ARG, ServeHook, app_entry_with, main_from_with};

const TIMEOUT: Duration = Duration::from_secs(5);
/// The bound on a daemon's start, up to the line a check waits for.
const STARTED: Duration = Duration::from_secs(10);
/// How long the hook's own client waits on the bound daemon, where no answer
/// may come before the hook returns.
const UNANSWERED: Duration = Duration::from_millis(300);
/// The test that a copy of this binary runs to be a daemon.
const DAEMON_TEST: &str = "a_copy_of_this_binary_runs_a_daemon_here";
/// Marks a copy of this binary as a daemon; the entry and the socket follow.
const ROLE: &str = "hylla-sessions-hook-daemon";
/// The start of the line the reporting hook writes through its sink.
const HOOK_LINE: &str = "hook ran:";
/// The start of the daemon's own line for a hook that panicked.
const PANIC_LINE: &str = "hylla-sessions: the start-up hook panicked";
const BOUNDS: [&str; 6] = [
    "--client-write-timeout-ms",
    "2000",
    "--open-timeout-ms",
    "2000",
    "--input-timeout-ms",
    "2000",
];

/// Not a check of its own: a copy of this binary that a check below starts,
/// with [`ROLE`] among its arguments, runs a daemon here. Run plainly, it
/// returns at once.
#[test]
fn a_copy_of_this_binary_runs_a_daemon_here() {
    let args: Vec<String> = std::env::args().collect();
    let Some(at) = args.iter().position(|a| a == ROLE) else {
        return;
    };
    let entry = args[at + 1].as_str();
    let line = command_line(entry, Path::new(&args[at + 2]));
    let hook = if entry == "panic" {
        ServeHook::new(|_| panic!("the hook's own panic"))
    } else {
        reporting()
    };
    if line.get(1).is_some_and(|a| a == APP_ARG) {
        let _ = app_entry_with(&line, Some(hook)).expect("started behind the app's argument");
    } else {
        let _ = main_from_with(line, Some(hook));
    }
    // An entry that returns did not serve.
    std::process::exit(3);
}

/// The daemon's command line for `entry`: this crate's own (`main`,
/// `panic`) or the app's (`app`, `reexec`).
fn command_line(entry: &str, socket: &Path) -> Vec<OsString> {
    let mut line: Vec<OsString> = match entry {
        "main" | "panic" => vec!["hylla-sessions".into()],
        "app" | "reexec" => vec![
            std::env::current_exe().expect("this binary's path").into(),
            APP_ARG.into(),
        ],
        other => panic!("no entry {other}"),
    };
    if entry == "reexec" {
        line.extend(["import", "--channel-fd", "9", "--timeout-ms", "1000"].map(OsString::from));
    } else {
        line.extend(["serve", "--socket"].map(OsString::from));
        line.push(socket.into());
    }
    line.extend(BOUNDS.map(OsString::from));
    line
}

/// Writes one line through the daemon's log sink: what the hook was told,
/// whether the socket is bound, and whether a client is answered yet.
fn reporting() -> ServeHook {
    ServeHook::new(|context| {
        let socket = context.socket();
        let line = format!(
            "{HOOK_LINE} start={:?} socket={} bound={} answered={}",
            context.start(),
            socket.display(),
            UnixStream::connect(socket).is_ok(),
            identify(socket, UNANSWERED).is_ok(),
        );
        (context.log_sink())(&line);
        None
    })
}

/// A daemon a check started from a copy of this binary, with its log read
/// line by line. Killed when the check leaves, however it leaves.
struct Started {
    child: Child,
    lines: mpsc::Receiver<String>,
}

impl Started {
    fn new(entry: &str, socket: &Path) -> Self {
        let mut child = Command::new(std::env::current_exe().expect("this binary's path"))
            .args(["--exact", DAEMON_TEST, "--nocapture", "--", ROLE, entry])
            .arg(socket)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start a copy of this binary as the daemon");
        let stderr = child.stderr.take().expect("piped stderr");
        let (tx, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stderr).lines() {
                let Ok(line) = line else { break };
                // The receiver is gone only once the check has already failed.
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Self { child, lines }
    }

    /// The log up to and with the first line holding `wanted`.
    fn log_until(&self, wanted: &str) -> Vec<String> {
        let deadline = Instant::now() + STARTED;
        let mut seen = Vec::new();
        loop {
            match self
                .lines
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(line) => {
                    let found = line.contains(wanted);
                    seen.push(line);
                    if found {
                        return seen;
                    }
                }
                Err(e) => panic!("no {wanted:?} in the daemon's log ({e}): {seen:#?}"),
            }
        }
    }

    /// The rest of the log, once the daemon has closed it by ending.
    fn rest(&self) -> Vec<String> {
        let mut seen = Vec::new();
        loop {
            match self.lines.recv_timeout(TIMEOUT) {
                Ok(line) => seen.push(line),
                Err(RecvTimeoutError::Disconnected) => return seen,
                Err(RecvTimeoutError::Timeout) => {
                    panic!("the daemon's log stayed open {TIMEOUT:?} on: {seen:#?}")
                }
            }
        }
    }

    /// Ends the daemon and returns the rest of its log.
    fn end(&mut self) -> Vec<String> {
        // Already gone is fine; a kill that fails otherwise leaves nothing to do.
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.rest()
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        // Already gone is fine; a kill that fails otherwise leaves nothing to do.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn socket_at(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("s.sock")
}

fn socket_dir() -> tempfile::TempDir {
    // Short: a unix socket path is capped near 104 bytes on macOS.
    tempfile::Builder::new()
        .prefix("hk")
        .tempdir()
        .expect("tempdir")
}

/// Through this crate's own entry and through the app's: the hook runs once,
/// inside the daemon, once the socket is bound and before any client is
/// answered. It is told the socket and that the daemon bound it, and its line
/// reaches the daemon's log through the sink it was given. The fork lock's
/// address is checked in `serve.rs`.
#[test]
fn the_hook_runs_once_on_each_entry_after_the_bind_and_before_any_answer() {
    for entry in ["main", "app"] {
        let dir = socket_dir();
        let socket = socket_at(&dir);
        let mut daemon = Started::new(entry, &socket);
        let first = daemon.log_until(HOOK_LINE);
        let identity = identify(&socket, TIMEOUT)
            .unwrap_or_else(|e| panic!("{entry}: not serving after the hook: {e}"));
        assert_eq!(identity.pid, daemon.child.id(), "{entry}");
        let rest = daemon.end();
        let ran: Vec<&String> = first
            .iter()
            .chain(&rest)
            .filter(|l| l.starts_with(HOOK_LINE))
            .collect();
        assert_eq!(ran.len(), 1, "{entry}: {ran:#?}");
        assert_eq!(
            ran[0],
            &format!(
                "{HOOK_LINE} start=Serve socket={} bound=true answered=false",
                socket.display()
            ),
            "{entry}"
        );
    }
}

/// A hook that panics is caught: one line in the daemon's log says so, and
/// the daemon serves without it.
#[test]
fn a_hook_that_panics_is_logged_once_and_the_daemon_still_serves() {
    let dir = socket_dir();
    let socket = socket_at(&dir);
    let mut daemon = Started::new("panic", &socket);
    let first = daemon.log_until(PANIC_LINE);
    let identity = identify(&socket, TIMEOUT).expect("serving after the hook panicked");
    assert_eq!(identity.pid, daemon.child.id());
    let rest = daemon.end();
    let logged: Vec<&String> = first
        .iter()
        .chain(&rest)
        .filter(|l| l.starts_with(PANIC_LINE))
        .collect();
    assert_eq!(logged.len(), 1, "{logged:#?}");
    assert!(logged[0].contains("the hook's own panic"), "{logged:#?}");
}

/// A daemon an older app ran from its own executable first re-executes the
/// daemon's own program to take over, and that step runs no hook: the hook
/// belongs to the process that serves.
#[test]
fn the_re_exec_of_an_app_run_import_runs_no_hook() {
    let dir = socket_dir();
    let mut daemon = Started::new("reexec", &socket_at(&dir));
    let log = daemon.rest();
    let status = daemon.child.wait().expect("wait for the import");
    assert!(!status.success(), "{status}: {log:#?}");
    assert!(log.iter().all(|l| !l.starts_with(HOOK_LINE)), "{log:#?}");
    assert!(
        log.iter().any(|l| l.starts_with("hylla-sessions: ")),
        "the import gave no reason: {log:#?}"
    );
}
