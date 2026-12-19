//! Drives the real `hylla-sessions` binary over its socket, as the app will.

#![cfg(unix)]

use crate::common::{self, HANG, READ, hang_bounds};

use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use hylla_sessions::{Client, ClientError, Event, Open};

const BIN: &str = env!("CARGO_BIN_EXE_hylla-sessions");

use hylla_test_support::daemon_fixture::Program;

fn daemon_command() -> (Program, Command) {
    let program = Program::new(Path::new(BIN));
    let command = Command::new(program.path());
    (program, command)
}

struct Daemon {
    _copy: Program,
    child: Child,
    socket: PathBuf,
}

impl Daemon {
    fn start(socket: &Path) -> Self {
        let (copy, mut command) = daemon_command();
        let child = command
            .args(["serve", "--socket"])
            .arg(socket)
            .args(hang_bounds())
            .stdin(Stdio::null())
            .spawn()
            .expect("spawn hylla-sessions");
        let deadline = Instant::now() + HANG;
        while UnixStream::connect(socket).is_err() {
            assert!(
                Instant::now() < deadline,
                "daemon never listened on {socket:?}"
            );
            thread::sleep(Duration::from_millis(10));
        }
        Self {
            _copy: copy,
            child,
            socket: socket.to_owned(),
        }
    }

    fn kill(&mut self) {
        self.child.kill().expect("kill daemon");
        self.child.wait().expect("reap daemon");
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            self.kill();
        }
    }
}

fn socket_dir() -> tempfile::TempDir {
    // Short, because a unix socket path is capped near 104 bytes on macOS.
    tempfile::Builder::new()
        .prefix("hs")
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

fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 only asks whether the pid exists.
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

/// Reads until `needle` appears in the live output. The shell echoes the
/// typed command too, so needles are what only the shell's arithmetic prints.
fn read_until(client: &mut Client, needle: &str) -> String {
    let deadline = Instant::now() + HANG;
    let mut seen = Vec::new();
    loop {
        let text = String::from_utf8_lossy(&seen).into_owned();
        if text.contains(needle) {
            return text;
        }
        assert!(Instant::now() < deadline, "no {needle:?} in {text:?}");
        match client.next_event() {
            Ok(Event::Output(bytes)) => seen.extend(bytes),
            Ok(Event::Exit(exit)) => {
                panic!("shell exited ({exit:?}) before {needle:?}; saw {text:?}")
            }
            Ok(dropped @ Event::InputDropped { .. }) => {
                panic!("waiting for {needle:?}: {dropped:?}")
            }
            Err(ClientError::NoReply { .. }) => {}
            Err(e) => panic!("waiting for {needle:?}: {e}"),
        }
    }
}

/// Runs `f` on its own thread and fails the test if it has not returned by
/// `limit`, so a regression to a blocking read fails instead of hanging.
fn within<T: Send + 'static>(
    limit: Duration,
    f: impl FnOnce() -> T + Send + 'static,
) -> (T, Duration) {
    let (tx, rx) = mpsc::channel();
    let started = Instant::now();
    thread::spawn(move || {
        // The receiver is gone only when the test already failed on time.
        let _ = tx.send(f());
    });
    match rx.recv_timeout(limit) {
        Ok(value) => (value, started.elapsed()),
        Err(_) => panic!("still blocked after {limit:?}: a dead daemon must never hang the client"),
    }
}

struct GroupLeader(Child);

impl Drop for GroupLeader {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

#[test]
fn a_dead_daemon_is_a_typed_error_within_the_timeout_never_a_hang() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let mut daemon = Daemon::start(&socket);
    // The bound under test, against a missing or a silent peer only; the
    // live daemon is waited on for the hang guard.
    let timeout = Duration::from_millis(300);
    let limit = Duration::from_secs(5);

    // A second daemon on a live socket refuses rather than splitting sessions.
    let (_copy, mut command) = daemon_command();
    let Output { status, stderr, .. } = command
        .args(["serve", "--socket"])
        .arg(&socket)
        .args(hang_bounds())
        .output()
        .expect("run a second daemon");
    let stderr = String::from_utf8_lossy(&stderr);
    assert!(
        !status.success() && stderr.contains("already serving"),
        "{status} {stderr}"
    );

    let mut client = Client::open(&socket, &shell("doomed"), READ).expect("open");
    client.send(b"echo up-$((1+1))\n").expect("send");
    read_until(&mut client, "up-2");

    daemon.kill();

    // The attached client: output already in flight, then the connection's
    // end, not a wait.
    let (ended, took) = within(limit, move || {
        loop {
            match client.next_event() {
                Ok(Event::Output(_)) => {}
                other => break other,
            }
        }
    });
    assert!(
        matches!(ended, Err(ClientError::DaemonGone(_))),
        "{ended:?} after {took:?}"
    );

    // A new client on the socket the dead daemon left behind.
    let stale = socket.clone();
    let (opened, took) = within(limit, move || {
        Client::open(&stale, &shell("x"), timeout).err()
    });
    assert!(
        matches!(opened, Some(ClientError::DaemonNotRunning { .. })),
        "{opened:?} after {took:?}"
    );

    // No socket at all.
    let missing = dir.path().join("none.sock");
    let (opened, _) = within(limit, move || {
        Client::open(&missing, &shell("x"), timeout).err()
    });
    assert!(
        matches!(opened, Some(ClientError::DaemonNotRunning { .. })),
        "{opened:?}"
    );

    // A daemon that accepts but never answers: bounded by the caller's timeout.
    let hung = dir.path().join("hung.sock");
    let _listener = UnixListener::bind(&hung).expect("bind a silent listener");
    let (opened, took) = within(limit, move || {
        Client::open(&hung, &shell("x"), timeout).err()
    });
    assert!(
        matches!(opened, Some(ClientError::NoReply { .. })),
        "{opened:?}"
    );
    assert!(
        took >= timeout && took < timeout * 4,
        "gave up after {took:?}"
    );

    // The stale socket does not block the next daemon.
    let restarted = Daemon::start(&socket);
    let client =
        Client::open(&restarted.socket, &shell("fresh"), HANG).expect("open after restart");
    assert!(client.attached().created);
}

mod real_program {
    use super::*;

    /// Check the executable selected for the initial start without launching it:
    /// an incorrect selection must not itself put a consent prompt on screen.
    #[cfg(target_os = "macos")]
    #[test]
    fn daemon_program_is_staged_on_the_user_temp_volume_before_spawn() {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::MetadataExt;

        let (copy, selected) = daemon_command();
        let executable = Path::new(selected.get_program())
            .canonicalize()
            .expect("selected executable");
        let staging = copy
            .path()
            .parent()
            .expect("staging directory")
            .canonicalize()
            .expect("staging directory exists");
        assert_eq!(staging.parent(), Some(Path::new("/private/tmp")));
        assert_eq!(executable.parent(), Some(staging.as_path()));
        assert_ne!(
            executable,
            Path::new(BIN).canonicalize().expect("build executable")
        );
        let temp = Command::new("/usr/bin/getconf")
            .arg("DARWIN_USER_TEMP_DIR")
            .output()
            .expect("ask Darwin for the user's temporary directory");
        assert!(temp.status.success(), "getconf: {:?}", temp.stderr);
        let dir =
            std::ffi::OsStr::from_bytes(temp.stdout.strip_suffix(b"\n").unwrap_or(&temp.stdout));
        let actual = std::fs::metadata(selected.get_program()).expect("selected executable");
        let expected = std::fs::metadata(dir).expect("Darwin user temporary directory");
        assert_eq!(
            actual.dev(),
            expected.dev(),
            "daemon executable is not on the Darwin user temporary volume"
        );
    }

    #[test]
    fn a_shell_outlives_its_client_and_the_next_client_gets_the_replay() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"));

        let mut first = Client::open(&daemon.socket, &shell("main"), READ).expect("open");
        let pid = first.attached().pid;
        assert!(first.attached().created);
        first.send(b"echo mark-$((40+2))\n").expect("send");
        read_until(&mut first, "mark-42");

        // The app quits: its connection closes with no goodbye.
        drop(first);
        thread::sleep(Duration::from_millis(200));
        assert!(alive(pid), "shell {pid} died with its client");

        let mut second = Client::open(&daemon.socket, &shell("main"), READ).expect("reopen");
        let replay = String::from_utf8_lossy(second.replay()).into_owned();
        assert_eq!(
            (
                second.attached().pid,
                second.attached().created,
                replay.contains("mark-42")
            ),
            (pid, false, true),
            "replay {replay:?}"
        );

        // The same shell still runs commands, and its exit reaches the client.
        second.send(b"echo again-$((6*7))\n").expect("send");
        read_until(&mut second, "again-42");
        second.send(b"exit 3\n").expect("send");
        let deadline = Instant::now() + HANG;
        let exit = loop {
            assert!(Instant::now() < deadline, "no exit event");
            match second.next_event() {
                Ok(Event::Exit(exit)) => break exit,
                Ok(Event::Output(_)) | Err(ClientError::NoReply { .. }) => {}
                Ok(dropped @ Event::InputDropped { .. }) => panic!("waiting for exit: {dropped:?}"),
                Err(e) => panic!("waiting for exit: {e}"),
            }
        };
        assert_eq!(exit.code, Some(3));
    }

    /// The race two daemons can lose, frozen at its worst moment: one holds the
    /// start lock but has not yet listened, so the socket still looks stale. The
    /// second must not unlink it and serve.
    #[test]
    fn a_daemon_that_is_still_starting_is_never_replaced_by_a_second() {
        use std::os::unix::fs::MetadataExt;

        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        drop(UnixListener::bind(&socket).expect("leave a stale socket"));
        let inode = std::fs::metadata(&socket).expect("stale socket").ino();
        let starting = std::fs::File::create(dir.path().join("s.sock.lock")).expect("lock file");
        starting.try_lock().expect("take the start lock");

        let (_copy, mut command) = daemon_command();
        let mut second = command
            .args(["serve", "--socket"])
            .arg(&socket)
            .args(hang_bounds())
            .stdin(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn the second daemon");
        // Judged on what the daemon did, never on how long it took: it either
        // says it is serving or exits. Only a real hang reaches the deadline.
        let settled = common::settle(&mut second).recv_timeout(HANG);
        let stderr = match settled {
            Ok((false, stderr)) => stderr,
            other => {
                second.kill().expect("kill");
                second.wait().expect("reap");
                panic!("the second daemon served or hung instead of exiting: {other:?}");
            }
        };
        let status = second.wait().expect("reap");
        assert!(
            !status.success() && stderr.contains("already serving"),
            "{status} {stderr}"
        );
        assert_eq!(
            std::fs::metadata(&socket)
                .expect("socket still there")
                .ino(),
            inode,
            "the socket was replaced"
        );
    }

    /// A daemon started in the launcher's group detaches and serves its shell after that group ends.
    #[test]
    fn a_signal_to_the_launchers_process_group_reaches_neither_the_daemon_nor_its_shells() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let (copy, mut command) = daemon_command();
        let mut launcher = GroupLeader(
            Command::new("/bin/cat")
                .process_group(0)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()
                .expect("spawn the launcher group leader"),
        );
        let group = libc::pid_t::try_from(launcher.0.id()).expect("launcher group");
        let child = command
            .args(["serve", "--socket"])
            .arg(&socket)
            .args(hang_bounds())
            .process_group(group)
            .stdin(Stdio::null())
            .spawn()
            .expect("start daemon in launcher's group");
        let _daemon = Daemon {
            _copy: copy,
            child,
            socket: socket.clone(),
        };
        let deadline = Instant::now() + HANG;
        while UnixStream::connect(&socket).is_err() {
            assert!(Instant::now() < deadline, "daemon never listened");
            thread::sleep(Duration::from_millis(10));
        }
        let mut client = Client::open(&socket, &shell("main"), READ).expect("open");
        // SAFETY: this test holds the unreaped leader of the group it just created.
        let rc = unsafe { libc::killpg(group, libc::SIGTERM) };
        assert_eq!(rc, 0, "killpg: {}", std::io::Error::last_os_error());
        let deadline = Instant::now() + HANG;
        while launcher.0.try_wait().expect("reap launcher").is_none() {
            assert!(
                Instant::now() < deadline,
                "launcher survived its group signal"
            );
            thread::sleep(Duration::from_millis(10));
        }
        client.send(b"echo kept-$((5+5))\n").expect("send");
        read_until(&mut client, "kept-10");
    }

    /// Unlike a sibling in the same group, this daemon also loses its actual parent.
    #[cfg(debug_assertions)]
    #[test]
    fn an_orphaned_daemon_serves_until_its_fixture_closes() {
        use std::io::Read;
        use std::net::Shutdown;
        use std::os::fd::OwnedFd;
        use std::os::unix::process::ExitStatusExt;

        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let program = Program::new(Path::new(BIN));
        let (mut lifetime, theirs) = UnixStream::pair().expect("lifetime channel");
        lifetime
            .set_read_timeout(Some(HANG))
            .expect("bound lifetime waits");
        let mut launcher = GroupLeader(
            Command::new("/bin/sh")
                .args([
                    "-c",
                    "exec 4<&0; exec </dev/null; \"$@\" & wait",
                    "launcher",
                ])
                .arg(program.path())
                .args(["serve", "--socket"])
                .arg(&socket)
                .args(hang_bounds())
                .env("HYLLA_SESSIONS_TEST_IMPORT_FAULT", "fixture-lifetime")
                .stdin(Stdio::from(OwnedFd::from(theirs)))
                .process_group(0)
                .spawn()
                .expect("spawn parent"),
        );
        let mut ack = [0];
        lifetime
            .read_exact(&mut ack)
            .expect("daemon adopted lifetime channel");
        assert_eq!(ack, [1]);
        let deadline = Instant::now() + HANG;
        while UnixStream::connect(&socket).is_err() {
            assert!(Instant::now() < deadline, "daemon never listened");
            thread::sleep(Duration::from_millis(10));
        }
        let mut client = Client::open(&socket, &shell("main"), READ).expect("open");
        let group = libc::pid_t::try_from(launcher.0.id()).expect("launcher group");
        // SAFETY: the unreaped launcher is the leader of this fixture's own group.
        assert_eq!(unsafe { libc::killpg(group, libc::SIGTERM) }, 0);
        let deadline = Instant::now() + HANG;
        loop {
            if let Some(status) = launcher.0.try_wait().expect("reap parent") {
                assert_eq!(status.signal(), Some(libc::SIGTERM));
                break;
            }
            assert!(
                Instant::now() < deadline,
                "launcher survived its group signal"
            );
            thread::sleep(Duration::from_millis(10));
        }
        client.send(b"echo orphan-$((5+5))\n").expect("send");
        read_until(&mut client, "orphan-10");
        lifetime.shutdown(Shutdown::Write).expect("end fixture");
        assert_eq!(lifetime.read(&mut ack).expect("daemon closed its end"), 0);
    }

    /// A full-screen program's start-up switches, then far more output than the
    /// ring keeps: the next client's replay must still open in the alternate
    /// screen with the mouse on, or it scrolls only what it was sent.
    #[test]
    fn a_cut_replay_opens_in_the_modes_the_session_is_in() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let open = Open {
            argv: vec![
                "/bin/sh".into(),
                "-c".into(),
                "printf '\\033[?1049h\\033[?1002h\\033[?1006h\\033[?2004h'; \
             yes 'history line' | head -n 20000; echo drawn-$((6*7)); exec cat"
                    .into(),
            ],
            ..shell("fullscreen")
        };

        let mut first = Client::open(&daemon.socket, &open, READ).expect("open");
        read_until(&mut first, "drawn-42");
        drop(first);
        let second = Client::open(&daemon.socket, &open, HANG).expect("reopen");
        let replay = second.replay();
        let header: &[u8] = b"\x1b[?1049h\x1b[?1002h\x1b[?1006h\x1b[?2004h";
        let mut modes = hylla_sessions::modes::Modes::default();
        modes.feed(replay);

        assert_eq!(
            (
                second.attached().truncated,
                replay.starts_with(header),
                modes.header(),
                replay.len() <= 64 * 1024 + header.len(),
            ),
            (true, true, header.to_vec(), true),
            "replay opens {:?}",
            String::from_utf8_lossy(&replay[..64.min(replay.len())])
        );
    }

    /// zsh draws a line it wraps for the width it has: at the margin it writes a
    /// space to wrap, then `\r\x1b[K`. Read at a wider width the space does not
    /// wrap, and the erase wipes the line's first row, so a client must parse
    /// each part of the replay at the size it was drawn at.
    #[test]
    fn a_replay_says_the_size_each_part_was_drawn_at() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let open = Open {
            argv: vec!["/bin/zsh".into(), "-f".into()],
            env: vec![
                ("PS1".into(), "P> ".into()),
                ("TERM".into(), "xterm-256color".into()),
            ],
            cols: 30,
            ..shell("narrow-then-wide")
        };
        let typed = "i=0; while [ $i -lt 2 ]; do i=$((i+1)); echo tick-$i; done";

        let mut first = Client::open(&daemon.socket, &open, READ).expect("open");
        read_until(&mut first, "P> ");
        first.send(format!("{typed}\r").as_bytes()).expect("send");
        read_until(&mut first, "tick-2");
        first.resize(120, 24).expect("resize");
        first.send(b"echo wide-$((20+1))\r").expect("send");
        read_until(&mut first, "wide-21");
        drop(first);

        let second = Client::attach(&daemon.socket, "narrow-then-wide", HANG).expect("attach");
        let sizes = second.attached().sizes.clone();
        let replay = second.replay();
        let at = |cols: u16| sizes.iter().find(|s| s.cols == cols).map(|s| s.at as usize);
        let (narrow, wide) = (at(30), at(120));
        let text = |from: Option<usize>, to: Option<usize>| {
            let (from, to) = (from.unwrap_or(0), to.unwrap_or(replay.len()));
            String::from_utf8_lossy(&replay[from.min(to)..to]).into_owned()
        };
        assert_eq!(
            (
                sizes.iter().map(|s| (s.cols, s.rows)).collect::<Vec<_>>(),
                narrow,
                text(narrow, wide).contains("tick-2"),
                text(wide, None).contains("wide-21"),
                text(wide, None).contains("tick-2"),
            ),
            (vec![(30, 24), (120, 24)], Some(0), true, true, false),
            "sizes {sizes:?}"
        );
    }

    /// A daemon started by a launcher that ignores SIGCHLD still reports its
    /// shell's exit code. The "ignore" survives exec; the daemon must undo it, or
    /// the kernel reaps the shell itself and the waiter's wait finds no child.
    /// The daemon is ended through its held `Child`, never by pid.
    ///
    /// Catches: a daemon that keeps an inherited SIGCHLD "ignore", so its shells
    /// are reaped outside the status lock and every exit code reads as unknown.
    #[test]
    fn a_daemon_launched_with_sigchld_ignored_still_reports_the_exit_code() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let (copy, mut serve) = daemon_command();
        serve
            .args(["serve", "--socket"])
            .arg(&socket)
            .args(hang_bounds())
            .stdin(Stdio::null());
        // SAFETY: the closure runs in the forked child before exec and calls only
        // signal, which is async-signal-safe. Only the daemon gets the "ignore".
        unsafe {
            serve.pre_exec(|| {
                if libc::signal(libc::SIGCHLD, libc::SIG_IGN) == libc::SIG_ERR {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = serve.spawn().expect("spawn hylla-sessions");
        let daemon = Daemon {
            _copy: copy,
            child,
            socket: socket.clone(),
        };
        let deadline = Instant::now() + HANG;
        while UnixStream::connect(&socket).is_err() {
            assert!(
                Instant::now() < deadline,
                "daemon never listened on {socket:?}"
            );
            thread::sleep(Duration::from_millis(10));
        }

        let mut client = Client::open(&daemon.socket, &shell("main"), READ).expect("open");
        client.send(b"echo up-$((1+1))\n").expect("send");
        read_until(&mut client, "up-2");
        client.send(b"exit 7\n").expect("send");
        let deadline = Instant::now() + HANG;
        let exit = loop {
            assert!(Instant::now() < deadline, "no exit event");
            match client.next_event() {
                Ok(Event::Exit(exit)) => break exit,
                Ok(Event::Output(_)) | Err(ClientError::NoReply { .. }) => {}
                Ok(dropped @ Event::InputDropped { .. }) => panic!("waiting for exit: {dropped:?}"),
                Err(e) => panic!("waiting for exit: {e}"),
            }
        };
        assert_eq!(exit.code, Some(7), "{exit:?}");
    }
}
