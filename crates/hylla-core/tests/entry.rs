//! The core daemon's entries, run for real: a copy of this test binary runs the daemon through
//! this crate's `main_from` or `app_entry`, and each check reads that daemon's log. For a real
//! take-over, the old daemon is bound in a copy of this binary with a relaunch line that starts
//! another copy on its helper test, so the new daemon runs this crate's import entry. That old
//! daemon has no host, so the drop of an old daemon's host at a handover is not checked here.

#![cfg(unix)]

use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Write};
#[cfg(target_os = "macos")]
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
#[cfg(target_os = "macos")]
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use hylla_runtime::core_host::HostLimits;
use hylla_sessions::serve::{APP_ARG, main_from_with};
use hylla_sessions::{Config, Daemon, identify};
#[cfg(target_os = "macos")]
use hylla_sessions::{Handover, handover};

const TIMEOUT: Duration = Duration::from_secs(5);
/// The bound on a daemon's start, up to the line a check waits for.
const STARTED: Duration = Duration::from_secs(10);
/// The start of the line in which the old daemon of a take-over names its new daemon's pid.
#[cfg(target_os = "macos")]
const HANDING_LINE: &str = "hylla-sessions: handing over to pid ";
/// The test that a copy of this binary runs to be a daemon.
const DAEMON_TEST: &str = "a_copy_of_this_binary_runs_a_daemon_here";
/// Marks a copy of this binary as a daemon; the entry and the socket follow.
const ROLE: &str = "hylla-core-daemon";
/// The start of the host's line once it has begun.
const HOST_STARTED: &str = "hylla-core: host started;";
/// The start of the line for a host that could not start.
const HOST_REFUSED: &str = "hylla-core: host did not start; serving without it:";
/// Limits the host refuses: a longest sleep under its least round gap.
const REFUSED: HostLimits = HostLimits {
    longest_sleep: Duration::ZERO,
    piece_limit: Duration::from_secs(10),
    shutdown_limit: Duration::from_secs(1),
};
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

/// Not a check of its own: a copy of this binary that a check below starts, with [`ROLE`] among
/// its arguments, runs a daemon here. Run plainly, it returns at once.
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
            let _ = hylla_core::main_from(line);
        }
        "main" => {
            let _ = hylla_core::main_from(command_line(entry, Path::new(&args[at + 2])));
        }
        "app" => {
            let line = command_line(entry, Path::new(&args[at + 2]));
            let _ = hylla_core::app_entry(&line).expect("started behind the app's argument");
        }
        "refused" => {
            let line = command_line(entry, Path::new(&args[at + 2]));
            let _ = main_from_with(line, Some(hylla_core::core_hook_with(REFUSED)));
        }
        other => panic!("no entry {other}"),
    }
    // An entry that returns did not serve.
    std::process::exit(3);
}

/// The test harness's arguments that make a copy of this binary run [`DAEMON_TEST`] alone as
/// `entry`. The harness takes whatever follows them as test name filters, and with `--exact`
/// they match no test.
fn harness_args(entry: &str) -> [&str; 6] {
    ["--exact", DAEMON_TEST, "--nocapture", "--", ROLE, entry]
}

/// The old daemon of a take-over, bound on `socket` with no hook. Its relaunch line starts a copy
/// of this binary as [`TAKEN`], and a handover appends the import's arguments to it, so the new
/// daemon runs this crate's import entry. It serves until a handover ends it.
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

/// The daemon's command line for `entry`: the daemon's own (`main`, `refused`) or the app's
/// (`app`).
fn command_line(entry: &str, socket: &Path) -> Vec<OsString> {
    let mut line: Vec<OsString> = match entry {
        "main" | "refused" => vec!["hylla-sessions".into()],
        "app" => vec![
            std::env::current_exe().expect("this binary's path").into(),
            APP_ARG.into(),
        ],
        other => panic!("no entry {other}"),
    };
    line.extend(["serve", "--socket"].map(OsString::from));
    line.push(socket.into());
    line.extend(BOUNDS.map(OsString::from));
    line
}

/// A daemon a check started from a copy of this binary, with its log read line by line. Killed
/// when the check leaves, however it leaves.
struct Started {
    child: Child,
    lines: mpsc::Receiver<String>,
}

impl Started {
    fn new(entry: &str, socket: &Path) -> Self {
        Self::from_program(
            &std::env::current_exe().expect("this binary's path"),
            entry,
            socket,
        )
    }

    /// As [`Started::new`], with `program` a copy of this binary.
    fn from_program(program: &Path, entry: &str, socket: &Path) -> Self {
        let mut child = Command::new(program)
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

    /// The log up to and with the first line that starts with `wanted`.
    fn log_until(&self, wanted: &str) -> Vec<String> {
        let deadline = Instant::now() + STARTED;
        let mut seen = Vec::new();
        loop {
            match self
                .lines
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(line) => {
                    let found = line.starts_with(wanted);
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

/// A copy of this binary in a folder of its own, with that folder; dropping the folder removes
/// both. macOS checks the program of a disclaimed start before it runs, and for a program in the
/// build folder's `deps`, with its many files, that check alone can outlast a handover's bound;
/// for the same program in a small folder it is short. A take-over starts its new daemon
/// disclaimed, so both daemons of a take-over run from this copy.
#[cfg(target_os = "macos")]
fn this_binary_alone() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::Builder::new()
        .prefix("hb")
        .tempdir()
        .expect("a folder for this binary's copy");
    let exe = std::env::current_exe().expect("this binary's path");
    let copy = dir
        .path()
        .join(exe.file_name().expect("this binary's file name"));
    // A copy keeps the source's permissions, so it stays executable.
    std::fs::copy(&exe, &copy).expect("copy this binary into its own folder");
    (dir, copy)
}

fn socket_at(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("s.sock")
}

fn socket_dir() -> tempfile::TempDir {
    // Short: a unix socket path is capped near 104 bytes on macOS.
    tempfile::Builder::new()
        .prefix("hc")
        .tempdir()
        .expect("tempdir")
}

/// The index of each line of `log` that starts with `wanted`.
fn lines_starting(log: &[String], wanted: &str) -> Vec<usize> {
    log.iter()
        .enumerate()
        .filter(|(_, line)| line.starts_with(wanted))
        .map(|(at, _)| at)
        .collect()
}

/// A daemon started through `entry` starts the core's host once, after it holds its socket, says
/// so in one line that names how it came in and the socket it bound, and serves a client.
fn the_host_starts_once_and_the_daemon_serves(entry: &str) {
    let dir = socket_dir();
    let socket = socket_at(&dir);
    let mut daemon = Started::new(entry, &socket);
    let mut log = daemon.log_until(HOST_STARTED);
    let identity = identify(&socket, TIMEOUT)
        .unwrap_or_else(|e| panic!("{entry}: not serving with the host: {e}"));
    assert_eq!(identity.pid, daemon.child.id(), "{entry}");
    log.extend(daemon.end());

    let started = lines_starting(&log, HOST_STARTED);
    assert_eq!(started.len(), 1, "{entry}: {log:#?}");
    assert!(
        log[started[0]].starts_with(&format!("{HOST_STARTED} start=serve at_ms=")),
        "{entry}: {log:#?}"
    );
    assert!(
        log[started[0]].ends_with(&format!(" socket={}", socket.display())),
        "{entry}: the host does not hold the socket the daemon bound: {log:#?}"
    );
    let serving = format!("hylla-sessions: serving {}", socket.display());
    let bound = log
        .iter()
        .position(|line| *line == serving)
        .unwrap_or_else(|| panic!("{entry}: no bind in the log: {log:#?}"));
    assert!(
        bound < started[0],
        "{entry}: the host started before the bind: {log:#?}"
    );
}

#[test]
fn a_daemon_started_through_main_from_starts_the_host_and_serves() {
    the_host_starts_once_and_the_daemon_serves("main");
}

#[test]
fn a_daemon_started_through_app_entry_starts_the_host_and_serves() {
    the_host_starts_once_and_the_daemon_serves("app");
}

/// A host the daemon cannot start costs only itself: one line says why, no host starts, and the
/// daemon serves.
#[test]
fn a_host_that_cannot_start_is_one_line_and_the_daemon_still_serves() {
    let dir = socket_dir();
    let socket = socket_at(&dir);
    let mut daemon = Started::new("refused", &socket);
    let mut log = daemon.log_until(HOST_REFUSED);
    let identity = identify(&socket, TIMEOUT).expect("serving without the host");
    assert_eq!(identity.pid, daemon.child.id());
    log.extend(daemon.end());

    let refused = lines_starting(&log, HOST_REFUSED);
    assert_eq!(refused.len(), 1, "{log:#?}");
    assert!(log[refused[0]].contains("longest sleep"), "{log:#?}");
    assert!(lines_starting(&log, HOST_STARTED).is_empty(), "{log:#?}");
}

/// An exit watch on a process that may be no child of this check. kqueue tells any process that
/// may signal it, and the watch is taken while the process still runs, so its exit is seen even
/// after another reaps it.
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

/// The daemon a take-over started. No child of this check, so it is killed when the check
/// leaves, unless its watch saw it exit.
#[cfg(target_os = "macos")]
struct Successor {
    pid: u32,
    /// None only while the watch is taken, or when taking it failed.
    watch: Option<Watch>,
}

#[cfg(target_os = "macos")]
impl Successor {
    /// Guards `pid` first, so a failed watch still ends it.
    fn new(pid: u32) -> Self {
        let mut successor = Self { pid, watch: None };
        successor.watch = Some(Watch::new(pid));
        successor
    }
}

#[cfg(target_os = "macos")]
impl Drop for Successor {
    fn drop(&mut self) {
        if let Some(watch) = &self.watch {
            let exited = watch.exited.is_some() || watch.exit_event(Duration::ZERO).is_some();
            if watch.gone_unwatched || exited {
                // Exited: its pid may already be another process's.
                return;
            }
        }
        // SAFETY: kill(2) on the pid the old daemon named as its new daemon, which no watch saw
        // exit.
        unsafe { libc::kill(self.pid as libc::pid_t, libc::SIGKILL) };
    }
}

/// Asks the daemon `old` runs on `socket` to hand over to `exe`, the copy of this binary it runs
/// from, and returns the new daemon's pid with its guard. The guard is taken from the old daemon's
/// line that names the new daemon, before the handover's result is checked, so a new daemon is
/// ended on every path.
#[cfg(target_os = "macos")]
fn take_over(old: &Started, exe: &Path, socket: &Path, log: &mut Vec<String>) -> (u32, Successor) {
    let request = Handover {
        exe: exe.display().to_string(),
        timeout_ms: 5000,
        client_write_timeout_ms: None,
        open_timeout_ms: None,
        input_timeout_ms: None,
    };
    let handed = handover(socket, &request, STARTED);
    log.extend(old.log_until(HANDING_LINE));
    let named: u32 = log
        .last()
        .and_then(|l| l.split(HANDING_LINE).nth(1))
        .and_then(|pid| pid.trim().parse().ok())
        .unwrap_or_else(|| panic!("no new daemon's pid in the old daemon's log: {log:#?}"));
    let successor = Successor::new(named);
    let pid = handed.unwrap_or_else(|e| panic!("the take-over: {e}: {log:#?}"));
    assert_eq!(
        pid, named,
        "the handover named another daemon than its log: {log:#?}"
    );
    assert_ne!(pid, old.child.id(), "the old daemon named itself");
    (pid, successor)
}

/// A real take-over whose new daemon runs this crate's import entry: the new daemon starts its
/// host once, after the take, on the socket it took, and says it came in by import. The old
/// daemon exits by itself.
#[cfg(target_os = "macos")]
#[test]
fn the_new_daemon_of_a_take_over_starts_its_host_after_the_take() {
    let (_bin, exe) = this_binary_alone();
    let dir = socket_dir();
    let socket = socket_at(&dir);
    let old = Started::from_program(&exe, OLD, &socket);
    let mut log = old.log_until(OLD_LINE);
    let mut old_exit = Watch::new(old.child.id());
    let (pid, successor) = take_over(&old, &exe, &socket, &mut log);
    log.extend(old.log_until(HOST_STARTED));
    let identity = identify(&socket, TIMEOUT).expect("served after the take-over");
    assert_eq!(identity.pid, pid);
    let status = old_exit
        .exited_within(STARTED)
        .unwrap_or_else(|| panic!("the old daemon still ran {STARTED:?} after handing over"));
    assert!(status.success(), "{status}: {log:#?}");
    drop(successor);
    log.extend(old.rest());

    let started = lines_starting(&log, HOST_STARTED);
    assert_eq!(started.len(), 1, "{log:#?}");
    assert!(
        log[started[0]].starts_with(&format!("{HOST_STARTED} start=import at_ms=")),
        "{log:#?}"
    );
    assert!(
        log[started[0]].ends_with(&format!(" socket={}", socket.display())),
        "the new host does not hold the socket it took: {log:#?}"
    );
    let taken = format!("hylla-sessions: serving {} (taken over)", socket.display());
    let took = log
        .iter()
        .position(|line| *line == taken)
        .unwrap_or_else(|| panic!("no take-over in the log: {log:#?}"));
    assert!(
        took < started[0],
        "the host started before the take: {log:#?}"
    );
}
