//! The pre-serve hook on the daemon's real entries: a copy of this test binary
//! runs the daemon through `main_from_with` or `app_entry_with` with a hook,
//! and each check reads that daemon's log. For a real take-over, the old daemon
//! is bound in a copy of this binary with a relaunch line that starts another
//! copy on its helper test, so the new daemon runs this crate's import entry
//! with the hook. That old daemon has no hook, so the drop of an old daemon's
//! kept value at a handover is not checked here. The re-exec of an app-run
//! import is checked to run no hook.

#![cfg(unix)]

use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Write};
#[cfg(target_os = "macos")]
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
#[cfg(target_os = "macos")]
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use hylla_sessions::serve::{APP_ARG, ServeHook, app_entry_with, main_from_with};
use hylla_sessions::{Config, Daemon, identify};
#[cfg(target_os = "macos")]
use hylla_sessions::{Handover, handover};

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
/// The entry of the old daemon of a take-over; the socket follows.
const OLD: &str = "old";
/// The entry of the new daemon of a take-over; the import's arguments follow.
const TAKEN: &str = "taken";
/// The start of the line the old daemon writes once it is bound.
const OLD_LINE: &str = "old daemon bound:";
/// The old daemon's bound on each client, as [`BOUNDS`] gives the others.
const BOUND: Duration = Duration::from_millis(2000);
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
    match entry {
        OLD => old_daemon(Path::new(&args[at + 2])),
        TAKEN => {
            let line: Vec<OsString> = std::iter::once(OsString::from("hylla-sessions"))
                .chain(args[at + 2..].iter().map(OsString::from))
                .collect();
            let _ = main_from_with(line, Some(reporting()));
            std::process::exit(3);
        }
        _ => {}
    }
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

/// The test harness's arguments that make a copy of this binary run
/// [`DAEMON_TEST`] alone as `entry`. The harness takes whatever follows them
/// as test name filters, and with `--exact` they match no test.
fn harness_args(entry: &str) -> [&str; 6] {
    ["--exact", DAEMON_TEST, "--nocapture", "--", ROLE, entry]
}

/// The old daemon of a take-over, bound on `socket` with no hook. Its
/// relaunch line starts a copy of this binary as [`TAKEN`], and a handover
/// appends the import's arguments to it, so the new daemon runs this crate's
/// import entry with the reporting hook. It serves until a handover ends it.
fn old_daemon(socket: &Path) -> ! {
    let mut relaunch: Vec<OsString> =
        vec![std::env::current_exe().expect("this binary's path").into()];
    relaunch.extend(harness_args(TAKEN).map(OsString::from));
    let daemon = Daemon::bind(Config {
        socket: socket.to_owned(),
        client_write_timeout: BOUND,
        open_timeout: BOUND,
        input_timeout: BOUND,
        relaunch: Some(relaunch),
    })
    .unwrap_or_else(|e| panic!("bind the old daemon: {e}"));
    // The check waits on this line; a lost line fails it with the log.
    let _ = writeln!(io::stderr(), "{OLD_LINE} {}", socket.display());
    let _ = daemon.serve();
    // A daemon whose serving returns did not hand over.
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
            .args(harness_args(entry))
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

/// An exit watch on a process that may be no child of this check. kqueue
/// tells any process that may signal it, and the watch is taken while the
/// process still runs, so its exit is seen even after another reaps it.
#[cfg(target_os = "macos")]
struct Watch {
    pid: u32,
    kq: OwnedFd,
    /// Its wait status once seen; from then on the pid may be another's.
    exited: Option<libc::c_int>,
    /// Gone before the watch was taken: no status, and nothing to end.
    gone_unwatched: bool,
}

#[cfg(target_os = "macos")]
impl Watch {
    fn new(pid: u32) -> Self {
        // SAFETY: kqueue takes no arguments.
        let fd = unsafe { libc::kqueue() };
        assert!(fd >= 0, "kqueue: {}", io::Error::last_os_error());
        // SAFETY: kqueue succeeded, so the descriptor is open and ours.
        let kq = unsafe { OwnedFd::from_raw_fd(fd) };
        let change = proc_exit(pid, libc::EV_ADD | libc::EV_RECEIPT | libc::EV_ONESHOT);
        let mut out = proc_exit(pid, 0);
        let zero = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: one change and one result slot, both live locals.
        let n = unsafe { libc::kevent(kq.as_raw_fd(), &change, 1, &mut out, 1, &zero) };
        assert_eq!(n, 1, "watching pid {pid}: {}", io::Error::last_os_error());
        // EV_RECEIPT answers the change with EV_ERROR; data 0 is success.
        // A copy: the struct is packed, so its fields take no reference.
        let errno = { out.data };
        let gone_unwatched = match errno {
            0 => false,
            e if e == libc::ESRCH as isize => true,
            e => panic!("watching pid {pid}: errno {e}"),
        };
        Self {
            pid,
            kq,
            exited: None,
            gone_unwatched,
        }
    }

    /// Its exit status once it has exited, within `limit`.
    fn exited_within(&mut self, limit: Duration) -> Option<std::process::ExitStatus> {
        assert!(
            !self.gone_unwatched,
            "pid {} was gone before it was watched",
            self.pid
        );
        if self.exited.is_none() {
            self.exited = self.exit_event(limit);
        }
        self.exited.map(std::process::ExitStatus::from_raw)
    }

    /// The wait status the watch reported within `limit`, if any.
    fn exit_event(&self, limit: Duration) -> Option<libc::c_int> {
        let mut out = proc_exit(self.pid, 0);
        let deadline = Instant::now() + limit;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let wait = libc::timespec {
                tv_sec: left.as_secs() as libc::time_t,
                tv_nsec: libc::c_long::from(left.subsec_nanos()),
            };
            let kq = self.kq.as_raw_fd();
            // SAFETY: no changes and one result slot, a live local.
            let n = unsafe { libc::kevent(kq, std::ptr::null(), 0, &mut out, 1, &wait) };
            if n == 1 && out.fflags & libc::NOTE_EXIT != 0 {
                return Some(libc::c_int::try_from(out.data).expect("a wait status"));
            }
            if n == -1 {
                let e = io::Error::last_os_error();
                assert_eq!(
                    e.kind(),
                    io::ErrorKind::Interrupted,
                    "waiting on pid {}: {e}",
                    self.pid
                );
            } else if left.is_zero() {
                return None;
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn proc_exit(pid: u32, flags: u16) -> libc::kevent {
    libc::kevent {
        ident: pid as libc::uintptr_t,
        filter: libc::EVFILT_PROC,
        flags,
        fflags: libc::NOTE_EXIT | libc::NOTE_EXITSTATUS,
        data: 0,
        udata: std::ptr::null_mut(),
    }
}

/// The daemon a take-over started. No child of this check, so it is killed
/// when the check leaves, unless its watch saw it exit.
#[cfg(target_os = "macos")]
struct Successor(Watch);

#[cfg(target_os = "macos")]
impl Drop for Successor {
    fn drop(&mut self) {
        let watch = &self.0;
        let exited = watch.exited.is_some() || watch.exit_event(Duration::ZERO).is_some();
        if watch.gone_unwatched || exited {
            // Exited: its pid may already be another process's.
            return;
        }
        // SAFETY: kill(2) on the pid a take-over named as its new daemon,
        // which the watch says has not exited.
        unsafe { libc::kill(watch.pid as libc::pid_t, libc::SIGKILL) };
    }
}

/// Kills the daemon that serves `socket` when it is not `old`: a new daemon
/// that a failed take-over left serving this check's own socket.
#[cfg(target_os = "macos")]
fn end_a_left_successor(socket: &Path, old: u32) {
    if let Ok(identity) = identify(socket, UNANSWERED)
        && identity.pid != old
    {
        // SAFETY: kill(2) on the pid that just answered on this check's socket.
        unsafe { libc::kill(identity.pid as libc::pid_t, libc::SIGKILL) };
    }
}

/// A real take-over whose new daemon runs this crate's import entry with a
/// hook: the new daemon runs it once, after the take and before it answers
/// any client, told the socket the old daemon served and that it took that
/// socket over. The old daemon exits by itself.
#[cfg(target_os = "macos")]
#[test]
fn the_new_daemon_of_a_take_over_runs_the_hook_once_after_the_take() {
    let dir = socket_dir();
    let socket = socket_at(&dir);
    let old = Started::new(OLD, &socket);
    let mut log = old.log_until(OLD_LINE);
    let mut old_exit = Watch::new(old.child.id());
    let exe = std::env::current_exe().expect("this binary's path");
    let request = Handover {
        exe: exe.display().to_string(),
        timeout_ms: 5000,
        client_write_timeout_ms: None,
        open_timeout_ms: None,
        input_timeout_ms: None,
    };
    let pid = handover(&socket, &request, STARTED).unwrap_or_else(|e| {
        end_a_left_successor(&socket, old.child.id());
        panic!("the take-over: {e}")
    });
    let successor = Successor(Watch::new(pid));
    assert_ne!(pid, old.child.id(), "the old daemon named itself");
    log.extend(old.log_until(HOOK_LINE));
    let identity = identify(&socket, TIMEOUT).expect("served after the take-over");
    assert_eq!(identity.pid, pid);
    let status = old_exit
        .exited_within(STARTED)
        .unwrap_or_else(|| panic!("the old daemon still ran {STARTED:?} after handing over"));
    assert!(status.success(), "{status}: {log:#?}");
    drop(successor);
    log.extend(old.rest());
    let ran: Vec<usize> = log
        .iter()
        .enumerate()
        .filter(|(_, l)| l.starts_with(HOOK_LINE))
        .map(|(at, _)| at)
        .collect();
    assert_eq!(ran.len(), 1, "{log:#?}");
    assert_eq!(
        log[ran[0]],
        format!(
            "{HOOK_LINE} start=Import socket={} bound=true answered=false",
            socket.display()
        ),
        "{log:#?}"
    );
    let taken = format!("hylla-sessions: serving {} (taken over)", socket.display());
    let took = log
        .iter()
        .position(|l| *l == taken)
        .unwrap_or_else(|| panic!("no take-over in the log: {log:#?}"));
    assert!(took < ran[0], "the hook ran before the take: {log:#?}");
}
