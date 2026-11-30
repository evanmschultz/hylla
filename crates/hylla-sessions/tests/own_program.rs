//! The daemon runs as its own program, `hylla-sessions`, never as the app: a
//! process listing names the file a process runs, and a daemon that reads as
//! the app is one a person ends as a stuck app, with every terminal in it.
//!
//! An older app ran the daemon from its own executable. Updating that app
//! moves its terminals to a daemon running the new install's own program, and
//! every shell keeps running. These run that move on the real binary: one copy
//! of it in a folder stands for the app's executable, another beside it for
//! the daemon's own program, as the two sit in a bundle.

#![cfg(target_os = "macos")]

use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use hylla_sessions::own_responsibility::{AGAIN_FLAG, DEGRADED_LINE, EXEC_FAULT, responsible_for};
use hylla_sessions::serve::{APP_ARG, PROGRAM};
use hylla_sessions::{Client, ClientError, Handover, Open, identify, list};

const BIN: &str = env!("CARGO_BIN_EXE_hylla-sessions");
const TIMEOUT: Duration = Duration::from_secs(5);
const FAULT_ENV: &str = "HYLLA_SESSIONS_TEST_IMPORT_FAULT";

/// A folder laid out as a bundle's `Contents/MacOS`: the app's executable,
/// and the daemon's own program beside it unless `with_program` is false.
struct Install {
    dir: tempfile::TempDir,
    app: PathBuf,
    program: PathBuf,
}

impl Install {
    fn new(with_program: bool) -> Self {
        // Short: a unix socket path inside it is capped near 104 bytes.
        let dir = tempfile::Builder::new()
            .prefix("ho")
            .tempdir()
            .expect("tempdir");
        let app = dir.path().join("Hylla");
        let program = dir.path().join(PROGRAM);
        // A clone on APFS: a file of its own, as a bundle's executables are.
        std::fs::copy(BIN, &app).expect("the app's executable");
        // Each copy is a new file macOS checks on its first start. That start is paid here, so
        // the listen and move bounds below time the daemon, not the OS. `--help` prints and
        // exits, starting nothing.
        admit(&app, &["--help"]);
        if with_program {
            std::fs::copy(BIN, &program).expect("the daemon's own program");
            admit(&program, &["--help"]);
        }
        let install = Self { dir, app, program };
        assert!(
            !install.socket().exists(),
            "the warm-up start served a socket"
        );
        install
    }

    fn socket(&self) -> PathBuf {
        self.dir.path().join("s.sock")
    }
}

/// Every daemon still running one of this install's two files is ended with
/// it, whatever started it: a failed check can leave one that no handle of the
/// test holds, a daemon named `Hylla` in a temp folder. Only these two paths,
/// both inside the test's own folder, are ever matched.
impl Drop for Install {
    fn drop(&mut self) {
        let Ok(out) = Command::new("ps")
            .args(["-axww", "-o", "pid=,comm="])
            .output()
        else {
            return;
        };
        let ours = [self.app.as_path(), self.program.as_path()];
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let Some((pid, comm)) = line.trim_start().split_once(' ') else {
                continue;
            };
            let Ok(pid) = pid.parse::<libc::pid_t>() else {
                continue;
            };
            let comm = Path::new(comm.trim());
            if pid > 1 && ours.iter().any(|p| canonical_or(p) == canonical_or(comm)) {
                // SAFETY: kill(2) on a process running this test's own file.
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
        }
    }
}

// A copy of hylla-test-support's `admit`; it folds into one shared helper when the crate map is ruled. Card tests-program-start-helper-for-the-sessions-and-config-crates-2026-11-15.

/// How long macOS may take to admit a program file it has never started. This bounds the OS,
/// never the code under test: past it the machine is at fault, and the failure says so. It is
/// not a limit on our code and must never be used to cover a wait on it.
const ADMISSION_BOUND: Duration = Duration::from_secs(120);

/// Starts `program` with `args` once and waits for it to exit 0, so macOS has admitted this file
/// before a test starts it under the test's own limit. Call it after each write or copy of the
/// file: a new file, even at an old path, is checked again. Pass arguments that make the program
/// exit at once and leave nothing behind.
///
/// The start runs on a thread of its own, since the OS may hold the start itself, so the whole
/// warm-up is bounded by [`ADMISSION_BOUND`].
fn admit(program: &Path, args: &[&str]) {
    let shown = std::iter::once(program.display().to_string())
        .chain(args.iter().map(|a| (*a).to_owned()))
        .collect::<Vec<_>>()
        .join(" ");
    let late = || {
        format!(
            "macOS did not start a new program file within {}s: `{shown}`. This bounds the OS's \
             check of a new file, not the code under test",
            ADMISSION_BOUND.as_secs()
        )
    };
    let deadline = Instant::now() + ADMISSION_BOUND;
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let (started, spawned) = std::sync::mpsc::channel();
    thread::spawn(move || {
        // WHY: the receiver is gone only once the test has already failed on the bound.
        let _ = started.send(command.spawn());
    });
    // A start still held past the bound is left to its thread: the test fails here either way,
    // and the program exits at once on these arguments once the OS lets it run.
    let mut child = spawned
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .unwrap_or_else(|_| panic!("{}", late()))
        .unwrap_or_else(|e| panic!("admit: cannot start `{shown}`: {e}"));
    let status = loop {
        if let Some(status) = child
            .try_wait()
            .unwrap_or_else(|e| panic!("cannot poll `{shown}`: {e}"))
        {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill(); // WHY: the panic below is the verdict; a kill error adds nothing.
            let _ = child.wait();
            panic!("{}", late());
        }
        thread::sleep(Duration::from_millis(20));
    };
    let stderr = child
        .wait_with_output()
        .map(|out| String::from_utf8_lossy(&out.stderr).into_owned())
        .unwrap_or_default();
    assert!(status.success(), "`{shown}` exited {status}: {stderr}");
}

/// `path` made real when it can be, else as given.
fn canonical_or(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// A daemon this test started, killed with whatever it started if the test
/// leaves it running.
struct Started(Child);

impl Drop for Started {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(Some(_))) {
            return;
        }
        // Already gone is fine; a kill that fails otherwise leaves nothing to do.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A daemon a move started: no child of this test, so it is killed by pid
/// when the test leaves, however it leaves.
struct Moved(u32);

impl Drop for Moved {
    fn drop(&mut self) {
        // SAFETY: kill(2) on the daemon this test's own daemon started.
        unsafe { libc::kill(self.0 as libc::pid_t, libc::SIGKILL) };
    }
}

/// The daemon serving `socket` once it is no longer `old`, reaped with the
/// test.
fn moved_from(socket: &Path, old: u32) -> Moved {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Ok(identity) = identify(socket, Duration::from_millis(500))
            && identity.pid != old
        {
            return Moved(identity.pid);
        }
        assert!(Instant::now() < deadline, "no daemon but pid {old} served");
        thread::sleep(Duration::from_millis(20));
    }
}

/// A daemon as an older app ran it: the app's executable behind [`APP_ARG`].
fn serve_as_the_app(install: &Install) -> Started {
    serve_as_the_app_with(install, Command::new(&install.app))
}

/// As [`serve_as_the_app`], with test fault `fault` declared and the log of
/// this daemon, and of every daemon it starts, written to `log`.
fn serve_as_the_app_faulted(install: &Install, fault: &str, log: &Path) -> Started {
    let mut cmd = Command::new(&install.app);
    cmd.env(FAULT_ENV, fault)
        .stderr(std::fs::File::create(log).expect("the log"));
    serve_as_the_app_with(install, cmd)
}

/// `cmd`, a command on the app's executable, run as an older app ran the
/// daemon.
fn serve_as_the_app_with(install: &Install, mut cmd: Command) -> Started {
    let socket = install.socket();
    let child = cmd
        .arg(APP_ARG)
        .args(["serve", "--socket"])
        .arg(&socket)
        .args([
            "--client-write-timeout-ms",
            "2000",
            "--open-timeout-ms",
            "2000",
            "--input-timeout-ms",
            "2000",
        ])
        .stdin(Stdio::null())
        .spawn()
        .expect("start the daemon from the app's executable");
    let deadline = Instant::now() + Duration::from_secs(10);
    while UnixStream::connect(&socket).is_err() {
        assert!(Instant::now() < deadline, "never listened on {socket:?}");
        thread::sleep(Duration::from_millis(10));
    }
    Started(child)
}

/// The name a process listing shows for `pid`: the path of the file it runs.
fn listed_name(pid: u32) -> String {
    let out = Command::new("ps")
        .args(["-o", "comm=", "-p", &pid.to_string()])
        .output()
        .expect("run ps");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// How many times the command line of `pid` carries the flag a daemon adds
/// when it starts in place to answer for itself.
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

/// The text of `log`, empty when it cannot be read.
fn log_text(log: &Path) -> String {
    std::fs::read_to_string(log).unwrap_or_default()
}

/// How many lines of `log` say that programs in terminals answer for
/// themselves.
fn degraded_lines(log: &Path) -> usize {
    log_text(log)
        .lines()
        .filter(|l| l.starts_with(DEGRADED_LINE))
        .count()
}

fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 only asks whether the pid exists.
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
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

/// What the new app asks of a daemon it finds running its own executable:
/// move, restarting the program it started from, which is the one path it
/// will start.
fn move_from(socket: &Path, exe: &Path) -> Result<u32, ClientError> {
    let request = Handover {
        exe: exe.display().to_string(),
        timeout_ms: 10_000,
        client_write_timeout_ms: None,
        open_timeout_ms: None,
        input_timeout_ms: None,
    };
    hylla_sessions::handover(socket, &request, Duration::from_secs(25))
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The move off the app's executable: the daemon that takes over runs the
/// daemon's own program, is listed under that name, and holds the same shell,
/// still running.
#[test]
fn a_daemon_run_as_the_app_moves_to_its_own_program_and_keeps_every_shell() {
    let install = Install::new(true);
    let socket = install.socket();
    let mut old = serve_as_the_app(&install);
    let before = identify(&socket, TIMEOUT).expect("identify the old daemon");
    assert_eq!(
        before.exe.as_deref().map(|e| canonical(Path::new(e))),
        Some(canonical(&install.app)),
        "the old daemon runs the app's executable"
    );
    assert!(
        listed_name(before.pid).ends_with("/Hylla"),
        "listed as {:?}",
        listed_name(before.pid)
    );
    let client = Client::open(&socket, &shell("kept"), TIMEOUT).expect("open a shell");
    let shell_pid = client.attached().pid;
    drop(client);

    let asked = move_from(&socket, &install.app);
    let moved = moved_from(&socket, before.pid);
    let new_pid = asked.expect("the move");
    assert_eq!(moved.0, new_pid);

    let after = identify(&socket, TIMEOUT).expect("identify the new daemon");
    assert_eq!(after.pid, new_pid);
    assert_ne!(after.pid, before.pid);
    assert_eq!(
        after.exe.as_deref().map(|e| canonical(Path::new(e))),
        Some(canonical(&install.program)),
        "the new daemon runs its own program"
    );
    let name = listed_name(after.pid);
    assert!(
        name.ends_with(&format!("/{PROGRAM}")),
        "the new daemon is listed as {name:?}"
    );
    // The one exec that made it its own program also made it answer for
    // itself, and it started no second time.
    let listed = list(&socket, TIMEOUT).expect("list");
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(
        (listed[0].session.as_str(), listed[0].pid),
        ("kept", shell_pid)
    );
    assert!(listed[0].exited.is_none(), "{listed:?}");
    assert!(alive(shell_pid), "the shell died in the move");
    let opened = Client::open(&socket, &shell("after"), TIMEOUT).expect("open a shell");
    let opened_pid = opened.attached().pid;
    drop(opened);
    assert_eq!(
        (
            responsible_for(after.pid),
            again_flags(after.pid),
            responsible_for(opened_pid)
        ),
        (Some(after.pid), 1, Some(after.pid))
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while old.0.try_wait().expect("try_wait").is_none() {
        assert!(Instant::now() < deadline, "the old daemon never left");
        thread::sleep(Duration::from_millis(10));
    }
}

/// When the start that makes a daemon answer for itself fails, here forced by
/// a test fault, the old daemon serves without the flag, the move still lands
/// on the daemon's own program with the flag once, each daemon logs one line
/// that programs in terminals answer for themselves, and the new one serves.
#[test]
fn when_answering_for_itself_fails_the_move_still_lands_and_each_daemon_logs_one_line() {
    let install = Install::new(true);
    let socket = install.socket();
    let log = install.dir.path().join("daemon.log");
    let _old = serve_as_the_app_faulted(&install, EXEC_FAULT, &log);
    let before = identify(&socket, TIMEOUT).expect("identify the old daemon");
    // The line is logged before the bind, so it is in the log once identify
    // answers.
    let at_start = (again_flags(before.pid), degraded_lines(&log));
    let client = Client::open(&socket, &shell("kept"), TIMEOUT).expect("open a shell");
    let shell_pid = client.attached().pid;
    drop(client);

    let asked = move_from(&socket, &install.app);
    let moved = moved_from(&socket, before.pid);
    let new_pid = asked.expect("the move");
    assert_eq!(moved.0, new_pid);
    let after = identify(&socket, TIMEOUT).expect("identify the new daemon");
    let opened = Client::open(&socket, &shell("after"), TIMEOUT).expect("open a shell");
    drop(opened);
    let listed = list(&socket, TIMEOUT).expect("list");
    assert_eq!(
        (
            at_start,
            after.pid,
            after.exe.as_deref().map(|e| canonical(Path::new(e))),
            again_flags(new_pid),
            degraded_lines(&log),
            {
                let mut sessions: Vec<_> = listed.iter().map(|l| l.session.as_str()).collect();
                sessions.sort_unstable();
                sessions
            },
        ),
        (
            (0, 1),
            new_pid,
            Some(canonical(&install.program)),
            1,
            2,
            vec!["after", "kept"],
        ),
        "{}",
        log_text(&log)
    );
    assert!(alive(shell_pid), "the shell died in the move");
}

/// An install missing the daemon's own program cannot take the terminals:
/// the move fails, saying which file is missing, and the old daemon keeps
/// serving every shell.
#[test]
fn without_its_own_program_the_move_fails_loudly_and_the_old_daemon_keeps_every_shell() {
    let install = Install::new(false);
    let socket = install.socket();
    let _old = serve_as_the_app(&install);
    let before = identify(&socket, TIMEOUT).expect("identify");
    let client = Client::open(&socket, &shell("kept"), TIMEOUT).expect("open a shell");
    let shell_pid = client.attached().pid;
    drop(client);

    let asked = move_from(&socket, &install.app);
    // A move that wrongly worked leaves a daemon no child of this test.
    let _stray = identify(&socket, TIMEOUT)
        .ok()
        .filter(|i| i.pid != before.pid)
        .map(|i| Moved(i.pid));
    match asked {
        Err(ClientError::HandoverFailed(why)) => {
            // The new process exits before it says a word; which of the two
            // the old daemon notices first is a race.
            assert!(
                why.contains("closed the channel") || why.contains("exited"),
                "{why}"
            );
        }
        other => panic!("the move was meant to fail: {other:?}"),
    }
    let after = identify(&socket, TIMEOUT).expect("identify");
    assert_eq!(after.pid, before.pid, "the old daemon still serves");
    let listed = list(&socket, TIMEOUT).expect("list");
    assert_eq!(
        listed
            .iter()
            .map(|l| (l.session.as_str(), l.pid))
            .collect::<Vec<_>>(),
        [("kept", shell_pid)]
    );
    assert!(alive(shell_pid));
}

/// The command line the install tool reads: which daemon serves, and what it
/// holds, as JSON, starting nothing.
#[test]
fn identify_and_list_print_json_and_start_nothing() {
    let install = Install::new(true);
    let socket = install.socket();
    let run = |what: &str| {
        Command::new(&install.program)
            .args([what, "--socket"])
            .arg(&socket)
            .args(["--timeout-ms", "2000"])
            .output()
            .expect("run")
    };
    let none = run("identify");
    assert!(!none.status.success(), "no daemon runs yet");
    // `.claude/tools/stable_install.py` reads "nothing is running" from these words.
    assert!(
        String::from_utf8_lossy(&none.stderr).contains("no session daemon is listening"),
        "{none:?}"
    );
    assert!(
        UnixStream::connect(&socket).is_err(),
        "identify started a daemon"
    );
    let _old = serve_as_the_app(&install);
    let client = Client::open(&socket, &shell("kept"), TIMEOUT).expect("open a shell");
    let shell_pid = client.attached().pid;
    drop(client);
    let out = run("identify");
    assert!(out.status.success(), "{out:?}");
    let identity: hylla_sessions::Identity =
        serde_json::from_slice(&out.stdout).expect("identity json");
    assert_eq!(
        identity,
        identify(&socket, TIMEOUT).expect("identify"),
        "the same answer the client reads"
    );
    let out = run("list");
    assert!(out.status.success(), "{out:?}");
    let listed: Vec<hylla_sessions::Listed> =
        serde_json::from_slice(&out.stdout).expect("listing json");
    assert_eq!(
        listed
            .iter()
            .map(|l| (l.session.as_str(), l.pid))
            .collect::<Vec<_>>(),
        [("kept", shell_pid)]
    );
}
