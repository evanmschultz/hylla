//! On macOS the session daemon answers for itself: it is its own responsible
//! process, a shell it opens answers to it, and so does a program started in
//! that shell. A daemon a hand-over starts answers for itself too. Without the
//! private calls this needs, a daemon serves as before and logs one line.
//! macOS only: the responsible process and the calls that read and set it are
//! macOS's own, and private.

#![cfg(target_os = "macos")]

use std::cell::RefCell;
use std::ffi::CString;
use std::io::{ErrorKind, Read};
use std::net::Shutdown;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use hylla_sessions::own_responsibility::{
    AGAIN_FLAG, DEGRADED_LINE, EXEC_FAULT, NO_CALL_FAULT, responsible_for,
};
use hylla_sessions::{Client, ClientError, Event, Handover, Open, identify, list};

const BIN: &str = env!("CARGO_BIN_EXE_hylla-sessions");
const TIMEOUT: Duration = Duration::from_secs(5);
/// How long a daemon may take to serve. A test binary is a new file, and
/// macOS checks a new file on its first start.
const STARTING: Duration = Duration::from_secs(60);
/// How long a daemon may take to exit once its lifetime channel closes.
const EXITING: Duration = Duration::from_secs(10);
const FAULT_ENV: &str = "HYLLA_SESSIONS_TEST_IMPORT_FAULT";
/// The test fault that tells a daemon this test placed a lifetime channel.
const LIFETIME: &str = "fixture-lifetime";
/// The descriptor a daemon finds its end of the lifetime channel on.
const LIFETIME_FD: RawFd = 4;
const BOUNDS: [&str; 6] = [
    "--client-write-timeout-ms",
    "2000",
    "--open-timeout-ms",
    "2000",
    "--input-timeout-ms",
    "2000",
];

/// Held by every spawn in this file, from making a descriptor to the spawn
/// it is placed in, so no other test's child inherits it.
static SPAWNING: Mutex<()> = Mutex::new(());

fn spawning() -> MutexGuard<'static, ()> {
    SPAWNING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A daemon this test started, tied to the test by its lifetime channel: it,
/// and every daemon a hand-over starts from it, exits by itself once this
/// test's end closes, also when the test fails.
struct Daemon {
    pid: u32,
    /// The handle, when the test is its parent.
    child: Option<Child>,
    lifetime: UnixStream,
    log: PathBuf,
    /// The daemons hand-overs started from it, ended by pid if they hang.
    successors: RefCell<Vec<u32>>,
}

impl Daemon {
    /// `serve` on `socket` as the test's child, with `faults` declared
    /// beside the lifetime one and `extra` after its command line.
    fn start(dir: &Path, faults: &[&str], extra: &[&str]) -> Self {
        Self::start_blocking(dir, faults, extra, None)
    }

    /// As [`Daemon::start`], with `blocked`, when given, blocked in the
    /// signal mask the daemon starts with.
    fn start_blocking(
        dir: &Path,
        faults: &[&str],
        extra: &[&str],
        blocked: Option<libc::c_int>,
    ) -> Self {
        let log = dir.join("daemon.log");
        let mut cmd = Command::new(BIN);
        cmd.args(["serve", "--socket"])
            .arg(dir.join("s.sock"))
            .args(BOUNDS)
            .args(extra)
            .env(FAULT_ENV, fault_list(faults))
            .stdin(Stdio::null())
            .stderr(std::fs::File::create(&log).expect("the log"));
        let spawn_guard = spawning();
        let (ours, theirs) = UnixStream::pair().expect("the lifetime channel");
        close_on_exec(&ours);
        close_on_exec(&theirs);
        let theirs_fd = theirs.as_raw_fd();
        // SAFETY: runs in the forked child before exec and calls only dup2,
        // fcntl, sigemptyset, sigaddset and sigprocmask, all async-signal-safe.
        unsafe {
            cmd.pre_exec(move || {
                if let Some(signal) = blocked {
                    let mut set: libc::sigset_t = 0;
                    libc::sigemptyset(&mut set);
                    libc::sigaddset(&mut set, signal);
                    if libc::sigprocmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                if theirs_fd == LIFETIME_FD {
                    let flags = libc::fcntl(LIFETIME_FD, libc::F_GETFD);
                    if flags == -1
                        || libc::fcntl(LIFETIME_FD, libc::F_SETFD, flags & !libc::FD_CLOEXEC) == -1
                    {
                        return Err(std::io::Error::last_os_error());
                    }
                } else if libc::dup2(theirs_fd, LIFETIME_FD) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = cmd.spawn().expect("spawn hylla-sessions");
        drop(theirs);
        drop(spawn_guard);
        let daemon = Self {
            pid: child.id(),
            child: Some(child),
            lifetime: ours,
            log,
            successors: RefCell::default(),
        };
        daemon.serving(dir);
        daemon
    }

    /// `serve` on `socket`, started by a shell that is its own responsible
    /// process and exits at once, so the daemon starts under a responsible
    /// process that has ended, as the stable daemon does once its app quits.
    fn start_under_an_ended_parent(dir: &Path) -> Self {
        let log = dir.join("daemon.log");
        let socket = dir.join("s.sock");
        let script = format!(
            "\"$0\" serve --socket \"$1\" {} </dev/null >/dev/null & echo $!",
            BOUNDS.join(" ")
        );
        let argv = [
            "/bin/sh".as_bytes(),
            "-c".as_bytes(),
            script.as_bytes(),
            BIN.as_bytes(),
            socket.as_os_str().as_bytes(),
        ]
        .map(|a| CString::new(a).expect("no nul"));
        let env = [
            "PATH=/usr/bin:/bin".to_owned(),
            format!("{FAULT_ENV}={LIFETIME}"),
        ]
        .map(|e| CString::new(e).expect("no nul"));
        let log_file = std::fs::File::create(&log).expect("the log");
        let spawn_guard = spawning();
        let (ours, theirs) = UnixStream::pair().expect("the lifetime channel");
        close_on_exec(&ours);
        close_on_exec(&theirs);
        let (pid_out, pid_in) = std::io::pipe().expect("a pipe");
        close_on_exec(&pid_out);
        close_on_exec(&pid_in);
        close_on_exec(&log_file);
        let sh = spawn_disclaimed(
            &argv,
            &env,
            &[
                (pid_in.as_raw_fd(), 1),
                (log_file.as_raw_fd(), 2),
                (theirs.as_raw_fd(), LIFETIME_FD),
            ],
        );
        drop((theirs, pid_in, log_file));
        drop(spawn_guard);
        let mut printed = String::new();
        let read = (&pid_out).read_to_string(&mut printed);
        reap(sh);
        read.expect("the shell's output");
        let pid = printed.trim().parse().expect("the daemon's pid");
        let daemon = Self {
            pid,
            child: None,
            lifetime: ours,
            log,
            successors: RefCell::default(),
        };
        daemon.serving(dir);
        daemon
    }

    /// Waits until this daemon holds its lifetime channel and serves.
    fn serving(&self, dir: &Path) {
        let _ = self.lifetime.set_read_timeout(Some(STARTING));
        let mut ready = [0u8; 1];
        if let Err(e) = (&self.lifetime).read_exact(&mut ready) {
            panic!(
                "the daemon never took its lifetime channel: {e}; {}",
                self.log_text()
            );
        }
        assert_eq!(ready, [1]);
        let socket = dir.join("s.sock");
        let deadline = Instant::now() + STARTING;
        while UnixStream::connect(&socket).is_err() {
            assert!(Instant::now() < deadline, "never listened on {socket:?}");
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Waits for the byte `new`, the daemon this one hands over to, writes
    /// once it holds the lifetime channel too. From here `new` is ended with
    /// this daemon if it hangs.
    fn successor_took_the_channel(&self, new: u32) {
        self.successors.borrow_mut().push(new);
        let _ = self.lifetime.set_read_timeout(Some(STARTING));
        let mut ready = [0u8; 1];
        (&self.lifetime)
            .read_exact(&mut ready)
            .expect("no new daemon took the lifetime channel");
        assert_eq!(ready, [1]);
    }

    fn log_text(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }

    /// How many lines of the log say that programs answer for themselves.
    fn degraded_lines(&self) -> usize {
        self.log_text()
            .lines()
            .filter(|l| l.starts_with(DEGRADED_LINE))
            .count()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        // Every error is ignored: a panic here, while a failed test unwinds,
        // would abort.
        let _ = self
            .lifetime
            .set_read_timeout(Some(Duration::from_millis(100)));
        let _ = self.lifetime.shutdown(Shutdown::Write);
        let drained = drained(&self.lifetime, EXITING);
        if let Some(child) = &mut self.child {
            if !matches!(child.try_wait(), Ok(Some(_))) {
                let _ = child.kill();
                let _ = child.wait();
            }
        } else if !drained {
            kill_if_running(self.pid, BIN);
        }
        if !drained {
            for &successor in self.successors.borrow().iter() {
                kill_if_running(successor, BIN);
            }
        }
    }
}

/// The declared faults: the lifetime one first.
fn fault_list(faults: &[&str]) -> String {
    std::iter::once(LIFETIME)
        .chain(faults.iter().copied())
        .collect::<Vec<_>>()
        .join(",")
}

/// Reads `stream` until the end of the file, within `limit`. The end comes
/// once every process that held the other end has closed it.
fn drained(stream: &UnixStream, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    let mut reader = stream;
    let mut buf = [0u8; 64];
    while Instant::now() < deadline {
        match reader.read(&mut buf) {
            Ok(0) => return true,
            Ok(_) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::Interrupted | ErrorKind::WouldBlock | ErrorKind::TimedOut
                ) => {}
            Err(_) => return false,
        }
    }
    false
}

fn close_on_exec(fd: &impl AsRawFd) {
    // SAFETY: fcntl on a descriptor this function borrows.
    let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFD) };
    // SAFETY: as above.
    let set = flags != -1
        && unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, flags | libc::FD_CLOEXEC) } != -1;
    assert!(set, "close-on-exec: {}", std::io::Error::last_os_error());
}

/// Ends `pid` only while it still runs `program`, compared as the whole
/// path `ps` prints, so a pid reused by another process is never signalled.
/// The installed daemon has the same file name as `BIN` but another path.
fn kill_if_running(pid: u32, program: &str) {
    let Ok(out) = Command::new("ps")
        .args(["-o", "comm=", "-p", &pid.to_string()])
        .output()
    else {
        return;
    };
    let comm = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let runs = Path::new(&comm) == Path::new(program);
    if pid > 1 && runs {
        // SAFETY: kill(2) on a process this test started, checked by name.
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
    }
}

/// A process a shell of this test started, ended when the test leaves.
struct Started(u32, &'static str);

impl Drop for Started {
    fn drop(&mut self) {
        kill_if_running(self.0, self.1);
    }
}

/// Starts `argv` with `env` as its own responsible process, with each
/// `(from, to)` descriptor placed on `to` and stdin on /dev/null.
fn spawn_disclaimed(argv: &[CString], env: &[CString], fds: &[(RawFd, RawFd)]) -> libc::pid_t {
    type SetDisclaim =
        unsafe extern "C" fn(*mut libc::posix_spawnattr_t, libc::c_int) -> libc::c_int;
    // SAFETY: dlsym reads one NUL-terminated name.
    let found = unsafe {
        libc::dlsym(
            libc::RTLD_DEFAULT,
            c"responsibility_spawnattrs_setdisclaim".as_ptr(),
        )
    };
    assert!(!found.is_null(), "this macOS has no disclaim call");
    // SAFETY: the export takes a spawn attribute pointer and an int and
    // returns an int, as this type says.
    let disclaim = unsafe { std::mem::transmute::<*mut libc::c_void, SetDisclaim>(found) };
    let ptrs = |v: &[CString]| {
        v.iter()
            .map(|s| s.as_ptr().cast_mut())
            .chain(std::iter::once(std::ptr::null_mut()))
            .collect::<Vec<_>>()
    };
    let (argv_ptrs, env_ptrs) = (ptrs(argv), ptrs(env));
    let mut attr: libc::posix_spawnattr_t = std::ptr::null_mut();
    let mut actions: libc::posix_spawn_file_actions_t = std::ptr::null_mut();
    let mut pid: libc::pid_t = 0;
    // SAFETY: each call works on the attribute and action objects made here,
    // which live to the end of this block and are destroyed once; every
    // string is NUL-terminated and every array null-terminated, and all of
    // them live past the spawn.
    let rc = unsafe {
        assert_eq!(libc::posix_spawnattr_init(&mut attr), 0);
        assert_eq!(libc::posix_spawn_file_actions_init(&mut actions), 0);
        assert_eq!(disclaim(&mut attr, 1), 0);
        assert_eq!(
            libc::posix_spawn_file_actions_addopen(
                &mut actions,
                0,
                c"/dev/null".as_ptr(),
                libc::O_RDONLY,
                0,
            ),
            0
        );
        for &(from, to) in fds {
            assert_ne!(
                from, to,
                "a descriptor already on its place keeps close-on-exec"
            );
            assert_eq!(
                libc::posix_spawn_file_actions_adddup2(&mut actions, from, to),
                0
            );
        }
        let rc = libc::posix_spawn(
            &mut pid,
            argv[0].as_ptr(),
            &actions,
            &attr,
            argv_ptrs.as_ptr(),
            env_ptrs.as_ptr(),
        );
        libc::posix_spawn_file_actions_destroy(&mut actions);
        libc::posix_spawnattr_destroy(&mut attr);
        rc
    };
    assert_eq!(
        rc,
        0,
        "posix_spawn: {}",
        std::io::Error::from_raw_os_error(rc)
    );
    pid
}

fn reap(pid: libc::pid_t) {
    let mut status = 0;
    // SAFETY: waits on a child this test spawned and writes one live int.
    while unsafe { libc::waitpid(pid, &mut status, 0) } == -1
        && std::io::Error::last_os_error().kind() == ErrorKind::Interrupted
    {}
}

fn socket_dir() -> tempfile::TempDir {
    // Short: a unix socket path is capped near 104 bytes on macOS.
    tempfile::Builder::new()
        .prefix("hr")
        .tempdir()
        .expect("tempdir")
}

fn shell(session: &str) -> Open {
    Open {
        session: session.into(),
        argv: vec!["/bin/sh".into()],
        cwd: None,
        env: vec![("PS1".into(), "$ ".into()), ("TERM".into(), "dumb".into())],
        cols: 80,
        rows: 24,
        ring_bytes: 64 * 1024,
        space: None,
        name: None,
        name_max_chars: None,
    }
}

/// How many times the command line of `pid` carries the flag a daemon adds
/// when it starts itself again in place.
fn again_flags(pid: u32) -> usize {
    let out = Command::new("ps")
        .args(["-o", "args=", "-p", &pid.to_string()])
        .output()
        .expect("run ps");
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .filter(|a| *a == AGAIN_FLAG)
        .count()
}

/// Reads the live output until `found` finds what it looks for in all of it.
fn read_until<T>(client: &mut Client, found: impl Fn(&str) -> Option<T>) -> T {
    let deadline = Instant::now() + TIMEOUT * 2;
    let mut seen = Vec::new();
    loop {
        let text = String::from_utf8_lossy(&seen).into_owned();
        if let Some(value) = found(&text) {
            return value;
        }
        assert!(Instant::now() < deadline, "not found in {text:?}");
        match client.next_event() {
            Ok(Event::Output(bytes)) => seen.extend(bytes),
            Ok(other) => panic!("{other:?} before the output looked for; saw {text:?}"),
            Err(ClientError::NoReply { .. }) => {}
            Err(e) => panic!("reading the output: {e}"),
        }
    }
}

/// Opens a shell on `socket` and starts a program in it; hands back the
/// client, the shell's pid and the program's.
fn a_shell_and_a_program(socket: &Path, session: &str) -> (Client, u32, Started) {
    let mut client = Client::open(socket, &shell(session), TIMEOUT).expect("open a shell");
    let shell_pid = client.attached().pid;
    // `$!` ends its line: an interactive shell's history expansion reads a
    // `!` followed by a quote as a history event. Only the expansion prints
    // `kid-2`, never the echoed command.
    client
        .send(b"sleep 60 & echo kid-$((1+1)) $!\n")
        .expect("send");
    let kid = read_until(&mut client, |text| {
        text.split("kid-2 ")
            .skip(1)
            .find_map(|part| part.split_once('\r').and_then(|(n, _)| n.parse().ok()))
    });
    // A shell starts `sleep` by that name, and `ps` prints it so.
    (client, shell_pid, Started(kid, "sleep"))
}

/// The daemon a hand-over to this same program starts, once it serves.
fn hand_over(socket: &Path) -> u32 {
    let request = Handover {
        exe: BIN.into(),
        timeout_ms: 10_000,
        client_write_timeout_ms: None,
        open_timeout_ms: None,
        input_timeout_ms: None,
    };
    hylla_sessions::handover(socket, &request, Duration::from_secs(25)).expect("the hand-over")
}

/// A daemon started by this test, which answers to whatever ran the test,
/// answers for itself under the pid it was started as, after one start in
/// place. A shell it opens answers to it, and so does a program the shell
/// starts.
#[test]
fn a_started_daemon_answers_for_itself_and_its_shells_answer_to_it() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let daemon = Daemon::start(dir.path(), &[], &[]);
    let identity = identify(&socket, TIMEOUT).expect("identify");
    let (_client, shell_pid, kid) = a_shell_and_a_program(&socket, "own");
    assert_eq!(
        (
            identity.pid,
            responsible_for(daemon.pid),
            again_flags(daemon.pid),
            responsible_for(shell_pid),
            responsible_for(kid.0),
            daemon.degraded_lines(),
        ),
        (
            daemon.pid,
            Some(daemon.pid),
            1,
            Some(daemon.pid),
            Some(daemon.pid),
            0
        ),
        "{}",
        daemon.log_text()
    );
}

/// A daemon whose starter has ended, and whose responsible process has
/// ended with it, still answers for itself. On this macOS such a process was
/// seen named as its own before it disclaims, so it must not skip the start
/// in place; this test does not assert that naming.
/// The daemon a hand-over starts from it answers for itself too, the
/// hand-over keeps the shell it carries, and a shell opened after it answers
/// to the new daemon.
#[test]
fn a_daemon_under_an_ended_parent_and_its_successor_each_answer_for_themselves() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let daemon = Daemon::start_under_an_ended_parent(dir.path());
    let (client, before_shell, _kid) = a_shell_and_a_program(&socket, "kept");
    assert_eq!(
        (
            responsible_for(daemon.pid),
            again_flags(daemon.pid),
            responsible_for(before_shell),
        ),
        (Some(daemon.pid), 1, Some(daemon.pid)),
        "{}",
        daemon.log_text()
    );
    drop(client);

    let new = hand_over(&socket);
    daemon.successor_took_the_channel(new);
    assert_ne!(new, daemon.pid);
    assert_eq!(identify(&socket, TIMEOUT).expect("identify").pid, new);
    let listed = list(&socket, TIMEOUT).expect("list");
    assert_eq!(
        listed
            .iter()
            .map(|l| (l.session.as_str(), l.pid, l.exited.is_none()))
            .collect::<Vec<_>>(),
        [("kept", before_shell, true)],
        "the hand-over lost the shell"
    );
    let (_client, after_shell, after_kid) = a_shell_and_a_program(&socket, "after");
    assert_eq!(
        (
            responsible_for(new),
            again_flags(new),
            responsible_for(after_shell),
            responsible_for(after_kid.0),
            daemon.degraded_lines(),
        ),
        (Some(new), 1, Some(new), Some(new), 0),
        "{}",
        daemon.log_text()
    );
}

/// On a macOS without the private calls, here forced by a test fault, the
/// daemon starts no second time, serves and opens shells as before, and logs
/// one line that programs in terminals answer for themselves. A hand-over
/// still works, and its new daemon does the same.
#[test]
fn without_the_private_calls_a_daemon_serves_as_before_and_logs_one_line() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let daemon = Daemon::start(dir.path(), &[NO_CALL_FAULT], &[]);
    let identity = identify(&socket, TIMEOUT).expect("identify");
    let (client, shell_pid, _kid) = a_shell_and_a_program(&socket, "kept");
    assert_eq!(
        (
            identity.pid,
            again_flags(daemon.pid),
            daemon.degraded_lines()
        ),
        (daemon.pid, 0, 1),
        "{}",
        daemon.log_text()
    );
    drop(client);

    let new = hand_over(&socket);
    daemon.successor_took_the_channel(new);
    assert_eq!(identify(&socket, TIMEOUT).expect("identify").pid, new);
    let listed = list(&socket, TIMEOUT).expect("list");
    assert_eq!(
        listed
            .iter()
            .map(|l| (l.session.as_str(), l.pid))
            .collect::<Vec<_>>(),
        [("kept", shell_pid)]
    );
    // The two daemons share one log.
    assert_eq!(
        (again_flags(new), daemon.degraded_lines()),
        (0, 2),
        "{}",
        daemon.log_text()
    );
}

/// A daemon started with the flag it adds when it starts itself again never
/// starts again: it checks, finds that it still answers to another, logs one
/// line and serves.
#[test]
fn a_daemon_started_with_the_flag_never_starts_again_and_still_serves() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let daemon = Daemon::start(dir.path(), &[], &[AGAIN_FLAG]);
    let identity = identify(&socket, TIMEOUT).expect("identify");
    // The line is logged before the bind, so it is in the log once identify
    // answers.
    assert_eq!(
        (
            identity.pid,
            again_flags(daemon.pid),
            daemon.degraded_lines()
        ),
        (daemon.pid, 1, 1),
        "{}",
        daemon.log_text()
    );
    assert!(
        responsible_for(daemon.pid) != Some(daemon.pid)
            || daemon.log_text().contains("a child of this daemon"),
        "{}",
        daemon.log_text()
    );
}

/// When the start in place itself fails, here forced by a test fault, the
/// daemon carries no flag, logs one line that programs in terminals answer
/// for themselves, and serves and opens shells as before.
#[test]
fn when_the_start_in_place_fails_a_daemon_logs_one_line_and_serves() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let daemon = Daemon::start(dir.path(), &[EXEC_FAULT], &[]);
    let identity = identify(&socket, TIMEOUT).expect("identify");
    let (_client, shell_pid, _kid) = a_shell_and_a_program(&socket, "kept");
    let listed = list(&socket, TIMEOUT).expect("list");
    assert_eq!(
        (
            identity.pid,
            again_flags(daemon.pid),
            daemon.degraded_lines(),
            listed
                .iter()
                .map(|l| (l.session.as_str(), l.pid))
                .collect::<Vec<_>>(),
        ),
        (daemon.pid, 0, 1, vec![("kept", shell_pid)]),
        "{}",
        daemon.log_text()
    );
    assert!(
        daemon.log_text().contains(EXEC_FAULT),
        "{}",
        daemon.log_text()
    );
}

/// The start in place leaves no signal blocked, as an exec through
/// `Command` does. `ps` shows no mask on macOS, so the test sends the
/// daemon it started SIGUSR2, which the daemon does not handle: unblocked, it
/// ends the daemon. The control, a daemon that cannot start in place, keeps
/// it blocked and serves on, which shows the mask reached the daemon.
#[test]
fn the_start_in_place_leaves_no_signal_blocked() {
    let control_dir = socket_dir();
    let control = Daemon::start_blocking(
        control_dir.path(),
        &[NO_CALL_FAULT],
        &[],
        Some(libc::SIGUSR2),
    );
    let dir = socket_dir();
    let mut daemon = Daemon::start_blocking(dir.path(), &[], &[], Some(libc::SIGUSR2));
    let flags = (again_flags(daemon.pid), again_flags(control.pid));
    for pid in [control.pid, daemon.pid] {
        // SAFETY: kill(2) on a daemon this test started and still holds.
        assert_eq!(unsafe { libc::kill(pid as libc::pid_t, libc::SIGUSR2) }, 0);
    }
    // The control must run to answer, and a signal it did not block would
    // be taken on that way back to its own code.
    let control_serves = identify(&control_dir.path().join("s.sock"), TIMEOUT).map(|i| i.pid);
    let child = daemon.child.as_mut().expect("the test's child");
    let deadline = Instant::now() + EXITING;
    let ended = loop {
        if let Some(status) = child.try_wait().expect("try_wait") {
            break std::os::unix::process::ExitStatusExt::signal(&status);
        }
        if Instant::now() > deadline {
            break None;
        }
        thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(
        (flags, ended, control_serves.ok()),
        ((1, 0), Some(libc::SIGUSR2), Some(control.pid)),
        "{}\n{}",
        daemon.log_text(),
        control.log_text()
    );
}
