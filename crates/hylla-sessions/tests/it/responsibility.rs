//! On macOS a session daemon started through the one daemon start,
//! [`DaemonCommand`], answers for itself: it is its own responsible process,
//! a shell it opens answers to it, and so does a program started in that
//! shell. A daemon a hand-over starts answers for itself too. A daemon
//! started plainly answers to whatever started it, which is the control.
//! macOS only: the responsible process and the calls that read and set it are
//! macOS's own, and private.

#![cfg(target_os = "macos")]

use std::io::{ErrorKind, Read};
use std::net::Shutdown;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use hylla_sessions::launch::{DaemonChild, DaemonCommand, responsible_for};
use hylla_sessions::{Client, ClientError, Event, Handover, Open, identify, list};
use hylla_test_support::daemon_fixture::Program;

const BIN: &str = env!("CARGO_BIN_EXE_hylla-sessions");
const TIMEOUT: Duration = Duration::from_secs(5);
/// How long a daemon may take to serve, after the fixture warms its executable.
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

/// The fixture's warm-up also spawns, so it holds the same lock.
fn staged_program() -> Program {
    let _spawn_guard = spawning();
    Program::new(Path::new(BIN))
}

/// How a daemon of this test was started.
enum Started {
    /// Through the one daemon start.
    Launched(DaemonChild),
    /// Through `Command`, as the ordinary fixtures start one.
    Plain(Child),
}

impl Started {
    fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        match self {
            Self::Launched(c) => c.try_wait(),
            Self::Plain(c) => c.try_wait(),
        }
    }

    fn kill_and_reap(&mut self) {
        // Errors are ignored: this runs while a failed test may unwind.
        match self {
            Self::Launched(c) => {
                let _ = c.kill();
                let _ = c.wait();
            }
            Self::Plain(c) => {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }
}

/// A daemon this test started, tied to the test by its lifetime channel: it,
/// and every daemon a hand-over starts from it, exits by itself once this
/// test's end closes, also when the test fails.
struct Daemon {
    pid: u32,
    child: Started,
    lifetime: UnixStream,
    log: std::path::PathBuf,
    /// The daemons hand-overs started from it, ended by pid if they hang.
    successors: Vec<u32>,
    program: Program,
}

impl Daemon {
    /// `serve` in `dir` through the one daemon start.
    fn launch(dir: &Path, program: Program) -> Self {
        let log = dir.join("daemon.log");
        let log_file = std::fs::File::create(&log).expect("the log");
        let spawn_guard = spawning();
        let (ours, theirs) = lifetime_pair();
        let child = DaemonCommand::new(program.path())
            .args(["serve", "--socket"])
            .arg(dir.join("s.sock"))
            .args(BOUNDS)
            .env(FAULT_ENV, LIFETIME)
            .place(log_file, 2)
            .place(theirs, LIFETIME_FD)
            .spawn()
            .expect("spawn hylla-sessions");
        drop(spawn_guard);
        Self::serving(Started::Launched(child), ours, log, dir, program)
    }

    /// `serve` in `dir` through `Command`, with `blocked`, when given,
    /// blocked in the signal mask it starts with.
    fn plain(dir: &Path, blocked: Option<libc::c_int>) -> Self {
        let program = staged_program();
        let log = dir.join("daemon.log");
        let mut cmd = Command::new(program.path());
        cmd.args(["serve", "--socket"])
            .arg(dir.join("s.sock"))
            .args(BOUNDS)
            .env(FAULT_ENV, LIFETIME)
            .stdin(Stdio::null())
            .stderr(std::fs::File::create(&log).expect("the log"));
        let spawn_guard = spawning();
        let (ours, theirs) = lifetime_pair();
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
        Self::serving(Started::Plain(child), ours, log, dir, program)
    }

    /// Waits until the daemon holds its lifetime channel and serves.
    fn serving(
        child: Started,
        lifetime: UnixStream,
        log: std::path::PathBuf,
        dir: &Path,
        program: Program,
    ) -> Self {
        let pid = match &child {
            Started::Launched(c) => c.id(),
            Started::Plain(c) => c.id(),
        };
        let daemon = Self {
            pid,
            child,
            lifetime,
            log,
            successors: Vec::new(),
            program,
        };
        let _ = daemon.lifetime.set_read_timeout(Some(STARTING));
        let mut ready = [0u8; 1];
        if let Err(e) = (&daemon.lifetime).read_exact(&mut ready) {
            panic!(
                "the daemon never took its lifetime channel: {e}; {}",
                daemon.log_text()
            );
        }
        assert_eq!(ready, [1]);
        let socket = dir.join("s.sock");
        let deadline = Instant::now() + STARTING;
        while UnixStream::connect(&socket).is_err() {
            assert!(Instant::now() < deadline, "never listened on {socket:?}");
            thread::sleep(Duration::from_millis(10));
        }
        daemon
    }

    /// Waits for the byte `new`, the daemon this one hands over to, writes
    /// once it holds the lifetime channel too. From here `new` is ended with
    /// this daemon if it hangs.
    fn successor_took_the_channel(&mut self, new: u32) {
        self.successors.push(new);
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
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            self.child.kill_and_reap();
        }
        if !drained {
            for &successor in &self.successors {
                kill_if_running(successor, self.program.path());
            }
        }
    }
}

/// This test's end and the daemon's end of a fresh lifetime channel, both
/// close-on-exec. Made while [`spawning`] is held.
fn lifetime_pair() -> (UnixStream, UnixStream) {
    let (ours, theirs) = UnixStream::pair().expect("the lifetime channel");
    close_on_exec(&ours);
    close_on_exec(&theirs);
    (ours, theirs)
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
/// The installed daemon has the same file name as the staged daemon but another path.
fn kill_if_running(pid: u32, program: &Path) {
    let Ok(out) = Command::new("ps")
        .args(["-o", "comm=", "-p", &pid.to_string()])
        .output()
    else {
        return;
    };
    let comm = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let runs = Path::new(&comm) == program;
    if pid > 1 && runs {
        // SAFETY: kill(2) on a process this test started, checked by name.
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
    }
}

/// A process a shell of this test started, ended when the test leaves.
struct Kid(u32, &'static str);

impl Drop for Kid {
    fn drop(&mut self) {
        kill_if_running(self.0, Path::new(self.1));
    }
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
        requested_space: None,
    }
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
fn a_shell_and_a_program(socket: &Path, session: &str) -> (Client, u32, Kid) {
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
    (client, shell_pid, Kid(kid, "sleep"))
}

/// The daemon a hand-over to this same program starts, once it serves.
fn hand_over(socket: &Path, daemon: &Daemon) -> u32 {
    let request = Handover {
        exe: daemon.program.path().display().to_string(),
        timeout_ms: 10_000,
        client_write_timeout_ms: None,
        open_timeout_ms: None,
        input_timeout_ms: None,
    };
    hylla_sessions::handover(socket, &request, Duration::from_secs(25)).expect("the hand-over")
}

mod real_program {
    use super::*;

    /// A daemon the one daemon start started answers for itself, and so do a
    /// shell it opens and a program in that shell. The daemon a hand-over starts
    /// from it answers for itself too: the hand-over keeps the shell it carries,
    /// and a shell opened after it answers to the new daemon. The control, a
    /// daemon started plainly, does not have its shell answer to it. A process
    /// whose responsible process has ended is named as its own, so only the
    /// shells tell a real disclaim apart.
    #[test]
    fn a_launched_daemon_and_its_successor_each_answer_for_themselves() {
        let control_dir = socket_dir();
        let control = Daemon::plain(control_dir.path(), None);
        let (_c, control_shell, _ck) =
            a_shell_and_a_program(&control_dir.path().join("s.sock"), "control");
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let mut daemon = Daemon::launch(dir.path(), staged_program());
        let disclaimed = match &daemon.child {
            Started::Launched(c) => c.not_disclaimed().map(str::to_owned),
            Started::Plain(_) => unreachable!("launched"),
        };
        let (client, before_shell, kid) = a_shell_and_a_program(&socket, "kept");
        assert_eq!(
            (
                disclaimed,
                identify(&socket, TIMEOUT).expect("identify").pid,
                responsible_for(daemon.pid),
                responsible_for(before_shell),
                responsible_for(kid.0),
                responsible_for(control_shell) == Some(control.pid),
            ),
            (
                None,
                daemon.pid,
                Some(daemon.pid),
                Some(daemon.pid),
                Some(daemon.pid),
                false
            ),
            "{}",
            daemon.log_text()
        );
        drop(client);

        let new = hand_over(&socket, &daemon);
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
                responsible_for(after_shell),
                responsible_for(after_kid.0),
            ),
            (Some(new), Some(new), Some(new)),
            "{}",
            daemon.log_text()
        );
    }

    /// The one daemon start leaves no signal blocked, as `Command` does, even
    /// when the thread that starts the daemon blocks one. `ps` shows no mask on
    /// macOS, so the test sends the daemon SIGUSR2, which the daemon does not
    /// handle: unblocked, it ends the daemon. The control, a plain daemon started
    /// with it blocked, keeps it blocked and serves on, which shows the daemon
    /// does not unblock it itself.
    #[test]
    fn the_launch_leaves_no_signal_blocked() {
        let control_dir = socket_dir();
        let control = Daemon::plain(control_dir.path(), Some(libc::SIGUSR2));
        let dir = socket_dir();
        let program = staged_program();
        // SAFETY: each call writes or reads one live local signal set and changes
        // only this thread's mask.
        let mut set: libc::sigset_t = 0;
        let mut before: libc::sigset_t = 0;
        unsafe {
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGUSR2);
            assert_eq!(libc::pthread_sigmask(libc::SIG_BLOCK, &set, &mut before), 0);
        }
        let daemon = std::panic::catch_unwind(|| Daemon::launch(dir.path(), program));
        // SAFETY: as above, putting this thread's mask back.
        unsafe {
            assert_eq!(
                libc::pthread_sigmask(libc::SIG_SETMASK, &before, std::ptr::null_mut()),
                0
            );
        }
        let mut daemon = daemon.unwrap_or_else(|p| std::panic::resume_unwind(p));
        for pid in [control.pid, daemon.pid] {
            // SAFETY: kill(2) on a daemon this test started and still holds.
            assert_eq!(unsafe { libc::kill(pid as libc::pid_t, libc::SIGUSR2) }, 0);
        }
        // The control must run to answer, and a signal it did not block would
        // be taken on that way back to its own code.
        let control_serves = identify(&control_dir.path().join("s.sock"), TIMEOUT).map(|i| i.pid);
        let deadline = Instant::now() + EXITING;
        let ended = loop {
            if let Some(status) = daemon.child.try_wait().expect("try_wait") {
                break std::os::unix::process::ExitStatusExt::signal(&status);
            }
            if Instant::now() > deadline {
                break None;
            }
            thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(
            (ended, control_serves.ok()),
            (Some(libc::SIGUSR2), Some(control.pid)),
            "{}\n{}",
            daemon.log_text(),
            control.log_text()
        );
    }
}
