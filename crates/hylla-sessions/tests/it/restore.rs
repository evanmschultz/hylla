//! What an app restoring its terminals after a restart relies on: finding
//! every session, attaching without starting one, hearing an exit it missed,
//! ending a shell on purpose, and reading output however long the shell is
//! quiet. Drives the real binary over its socket.

#![cfg(unix)]

use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use hylla_sessions::{Client, ClientError, Event, Listed, Open, dismiss, list};
use hylla_test_support::daemon_fixture::Program;

use crate::common::{REAPED_AFTER_EXIT, reaped_within};

const BIN: &str = env!("CARGO_BIN_EXE_hylla-sessions");
const TIMEOUT: Duration = Duration::from_secs(2);
/// Longer than a shell takes to die of its hang-up, so the exit these tests
/// read is the hang-up's.
const CLOSE_GRACE: Duration = Duration::from_secs(2);

struct Daemon {
    child: Child,
    socket: PathBuf,
    _program: Program,
}

impl Daemon {
    fn start(socket: &Path) -> Self {
        Self::start_with(socket, &[])
    }

    /// `env` is added to the daemon's own environment, as the launch that
    /// started it would have had.
    fn start_with(socket: &Path, env: &[(&str, &str)]) -> Self {
        let program = Program::new(Path::new(BIN));
        let child = Command::new(program.path())
            .envs(env.iter().copied())
            .args(["serve", "--socket"])
            .arg(socket)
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
            .expect("spawn hylla-sessions");
        let daemon = Self {
            child,
            socket: socket.to_owned(),
            _program: program,
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while UnixStream::connect(socket).is_err() {
            assert!(Instant::now() < deadline, "never listened on {socket:?}");
            thread::sleep(Duration::from_millis(10));
        }
        daemon
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        // Already gone is fine; a kill that fails otherwise leaves nothing to do.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn socket_dir() -> tempfile::TempDir {
    // Short: a unix socket path is capped near 104 bytes on macOS.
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

/// Output until `needle` appears; the typed command is echoed too, so needles
/// are what only the shell's arithmetic prints.
fn read_until(client: &mut Client, needle: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut seen = Vec::new();
    while !String::from_utf8_lossy(&seen).contains(needle) {
        assert!(
            Instant::now() < deadline,
            "no {needle:?} in {:?}",
            String::from_utf8_lossy(&seen)
        );
        match client.next_event() {
            Ok(Event::Output(bytes)) => seen.extend(bytes),
            Err(ClientError::NoReply { .. }) => {}
            other => panic!("waiting for {needle:?}: {other:?}"),
        }
    }
}

/// Waits for a new shell's first prompt, which may already be in the replay.
fn wait_prompt(client: &mut Client) {
    if !String::from_utf8_lossy(client.replay()).contains("$ ") {
        read_until(client, "$ ");
    }
}

fn listed_until(socket: &Path, what: &str, ready: impl Fn(&[Listed]) -> bool) -> Vec<Listed> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let now = list(socket, TIMEOUT).expect("list");
        if ready(&now) {
            return now;
        }
        assert!(Instant::now() < deadline, "never {what}: {now:?}");
        thread::sleep(Duration::from_millis(20));
    }
}

mod real_program {
    use super::*;

    #[test]
    fn every_session_is_listed_by_name_with_its_shells_pid() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        assert_eq!(list(&daemon.socket, TIMEOUT).expect("list"), []);
        let a = Client::open(&daemon.socket, &shell("a"), TIMEOUT).expect("open a");
        let b = Client::open(&daemon.socket, &shell("b"), TIMEOUT).expect("open b");
        let got = list(&daemon.socket, TIMEOUT).expect("list");
        // What the system says of each shell, and when it printed, are
        // `tests/it/listing.rs`'s subject; here only who is listed.
        let who = |l: &Listed| Listed {
            command: None,
            folder: None,
            started_ms: None,
            output_ms: None,
            ..l.clone()
        };
        assert_eq!(
            got.iter().map(who).collect::<Vec<_>>(),
            [
                Listed {
                    session: "a".into(),
                    pid: a.attached().pid,
                    ring_bytes: 64 * 1024,
                    argv: vec!["/bin/sh".into()],
                    tab: Some("a".into()),
                    at: Some(0),
                    pane: Some(0),
                    ..Listed::default()
                },
                Listed {
                    session: "b".into(),
                    pid: b.attached().pid,
                    ring_bytes: 64 * 1024,
                    argv: vec!["/bin/sh".into()],
                    tab: Some("b".into()),
                    at: Some(1),
                    pane: Some(0),
                    ..Listed::default()
                },
            ]
        );
        assert!(got.iter().all(|l| l.started_ms.is_some()), "{got:?}");
    }

    /// A restoring app has no command to start a shell with, so a session that
    /// is gone must be reported gone, never silently replaced by a new shell.
    #[test]
    fn an_attach_only_request_for_a_missing_session_starts_nothing() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        match Client::attach(&daemon.socket, "gone", TIMEOUT) {
            Err(ClientError::NoSession(name)) => assert_eq!(name, "gone"),
            other => panic!("{:?}", other.map(|c| c.attached())),
        }
        assert_eq!(list(&daemon.socket, TIMEOUT).expect("list"), []);
    }

    /// The app was closed when the shell ended: the session stays, marked
    /// ended, through any number of attaches that hear its exit, because each
    /// of those apps may quit before its user sees it. Only a dismissal frees
    /// its name.
    #[test]
    fn a_shell_that_ends_with_no_client_is_kept_ended_until_it_is_dismissed() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let mut client = Client::open(&daemon.socket, &shell("s"), TIMEOUT).expect("open");
        let pid = client.attached().pid;
        client
            .send(b"sleep 0.3; echo ga$((1+1))ne; exit 7\n")
            .expect("send");
        drop(client);

        let listed = listed_until(&daemon.socket, "ended", |l| {
            l.iter().any(|s| s.exited.is_some())
        });
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(
            (listed[0].pid, listed[0].exited.and_then(|e| e.code)),
            (pid, Some(7))
        );
        // Listing is not being told: the session is still there afterwards.
        assert_eq!(list(&daemon.socket, TIMEOUT).expect("list"), listed);

        for attach in 0..3 {
            let mut back = Client::attach(&daemon.socket, "s", TIMEOUT).expect("attach");
            assert!(
                String::from_utf8_lossy(back.replay()).contains("ga2ne"),
                "attach {attach}: {:?}",
                String::from_utf8_lossy(back.replay())
            );
            match back.next_event() {
                Ok(Event::Exit(exit)) => assert_eq!(exit.code, Some(7), "attach {attach}"),
                other => panic!("attach {attach}: {other:?}"),
            }
            drop(back);
            assert_eq!(
                list(&daemon.socket, TIMEOUT).expect("list"),
                listed,
                "attach {attach} made the daemon forget an ended session"
            );
        }
        assert!(dismiss(&daemon.socket, "s", CLOSE_GRACE, TIMEOUT).expect("dismiss"));
        assert_eq!(list(&daemon.socket, TIMEOUT).expect("list"), []);
        assert!(
            !dismiss(&daemon.socket, "s", CLOSE_GRACE, TIMEOUT).expect("dismiss again"),
            "a dismissed session was still held"
        );
        let fresh = Client::open(&daemon.socket, &shell("s"), TIMEOUT).expect("reopen");
        assert!(
            fresh.attached().created,
            "the told name must start a new shell"
        );
    }

    #[test]
    fn close_hangs_up_the_shell_and_its_exit_reaches_the_client() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let mut client = Client::open(&daemon.socket, &shell("s"), TIMEOUT).expect("open");
        let pid = client.attached().pid;
        client.send(b"echo re$((2+2))dy\n").expect("send");
        read_until(&mut client, "re4dy");
        client.close().expect("close");
        let deadline = Instant::now() + Duration::from_secs(10);
        let exit = loop {
            assert!(Instant::now() < deadline, "no exit after close");
            match client.next_event() {
                Ok(Event::Output(_)) | Err(ClientError::NoReply { .. }) => {}
                Ok(Event::Exit(exit)) => break exit,
                Ok(dropped @ Event::InputDropped { .. }) => panic!("{dropped:?}"),
                Err(e) => panic!("{e}"),
            }
        };
        assert_eq!(exit.signal, Some(libc::SIGHUP), "{exit:?}");
        if let Err(lingering) = reaped_within(pid, REAPED_AFTER_EXIT) {
            panic!("the shell survived its close: {lingering}");
        }
        assert_eq!(list(&daemon.socket, TIMEOUT).expect("list"), []);
    }

    /// A closed tab's shell is nobody's news once it ends: the closer may be gone
    /// before the exit, and the session must not linger as ended.
    #[test]
    fn a_shell_closed_by_a_client_that_left_is_not_kept_as_ended() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let mut client = Client::open(&daemon.socket, &shell("s"), TIMEOUT).expect("open");
        let pid = client.attached().pid;
        client.close().expect("close");
        drop(client);
        listed_until(&daemon.socket, "gone", <[Listed]>::is_empty);
        if let Err(lingering) = reaped_within(pid, REAPED_AFTER_EXIT) {
            panic!("the shell survived its close: {lingering}");
        }
    }

    /// A client that hears the exit may be an app about to quit, or one that
    /// holds the session for a window never shown: hearing it is not the user
    /// seeing it, so the session stays listed as ended.
    #[test]
    fn a_shell_whose_exit_a_client_heard_is_still_listed_ended() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let mut client = Client::open(&daemon.socket, &shell("s"), TIMEOUT).expect("open");
        client.send(b"echo he$((2+2))ard; exit 3\n").expect("send");
        let deadline = Instant::now() + Duration::from_secs(10);
        let exit = loop {
            assert!(Instant::now() < deadline, "no exit");
            match client.next_event() {
                Ok(Event::Output(_)) | Err(ClientError::NoReply { .. }) => {}
                Ok(Event::Exit(exit)) => break exit,
                Ok(dropped @ Event::InputDropped { .. }) => panic!("{dropped:?}"),
                Err(e) => panic!("{e}"),
            }
        };
        assert_eq!(exit.code, Some(3));
        drop(client);
        let listed = list(&daemon.socket, TIMEOUT).expect("list");
        assert_eq!(
            listed
                .iter()
                .map(|l| (l.session.as_str(), l.exited.and_then(|e| e.code)))
                .collect::<Vec<_>>(),
            [("s", Some(3))],
            "a heard exit made the daemon forget the session"
        );
        let back = Client::attach(&daemon.socket, "s", TIMEOUT).expect("attach");
        assert!(
            String::from_utf8_lossy(back.replay()).contains("he4ard"),
            "its last output is gone"
        );
    }

    /// Dismissing by name ends a running shell without attaching, so a client
    /// that holds it hears the exit, never a takeover; the session goes with the
    /// shell.
    #[test]
    fn a_dismissed_running_shell_is_hung_up_and_its_holder_hears_the_exit() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let mut holder = Client::open(&daemon.socket, &shell("s"), TIMEOUT).expect("open");
        let pid = holder.attached().pid;
        holder.send(b"echo up$((1+1))\n").expect("send");
        read_until(&mut holder, "up2");
        let dismissed_at = Instant::now();
        assert!(dismiss(&daemon.socket, "s", CLOSE_GRACE, TIMEOUT).expect("dismiss"));
        let deadline = Instant::now() + Duration::from_secs(10);
        let exit = loop {
            assert!(Instant::now() < deadline, "no exit after the dismissal");
            match holder.next_event() {
                Ok(Event::Output(_)) | Err(ClientError::NoReply { .. }) => {}
                Ok(Event::Exit(exit)) => break exit,
                Ok(dropped @ Event::InputDropped { .. }) => {
                    panic!("the holder was not told the exit: {dropped:?}")
                }
                Err(e) => panic!("the holder was not told the exit: {e}"),
            }
        };
        assert_eq!(exit.signal, Some(libc::SIGHUP), "{exit:?}");
        // The exit is told before the reap, which the close holds while it ends
        // what the hang-up left: its grace, then its kill rounds, the longest
        // part one listing of every process on the machine, slow under load.
        // Ten seconds covers the rounds; a shell the close never let go of
        // stays alive past any bound.
        let reaped_by = dismissed_at + CLOSE_GRACE + Duration::from_secs(10);
        let bound = reaped_by.saturating_duration_since(Instant::now());
        if let Err(lingering) = reaped_within(pid, bound) {
            panic!("the shell survived its dismissal: {lingering}");
        }
        listed_until(&daemon.socket, "gone", <[Listed]>::is_empty);
        assert!(
            !dismiss(&daemon.socket, "gone", CLOSE_GRACE, TIMEOUT).expect("dismiss"),
            "a name the daemon never held was dismissed"
        );
    }

    /// The daemon was started by some earlier launch, whose environment may be
    /// another user's session or long stale: a shell gets exactly what its
    /// opener declared, nothing of the daemon's own.
    #[test]
    fn a_shell_gets_exactly_the_openers_environment_never_the_daemons() {
        let dir = socket_dir();
        let daemon = Daemon::start_with(
            &dir.path().join("s.sock"),
            &[("HYLLA_DAEMON_ONLY", "leaked"), ("MARK", "daemon")],
        );
        let mut open = shell("s");
        open.env.push(("MARK".into(), "opener".into()));
        let mut client = Client::open(&daemon.socket, &open, TIMEOUT).expect("open");
        // The terminal echoes input the moment it arrives, so a command sent before
        // the first prompt puts that prompt at the start of the answer's line
        // (`$ [unset|…]`), where the match below never looks.
        wait_prompt(&mut client);
        client
            .send(b"echo \"[${HYLLA_DAEMON_ONLY-unset}|$MARK|$(env | wc -l | tr -d ' ')]\"\n")
            .expect("send");
        // The echoed command holds no closing bracket after `unset`, so only the
        // shell's own expansion matches.
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut seen = Vec::new();
        let line = loop {
            assert!(
                Instant::now() < deadline,
                "no answer: {:?}",
                String::from_utf8_lossy(&seen)
            );
            match client.next_event() {
                Ok(Event::Output(bytes)) => seen.extend(bytes),
                Err(ClientError::NoReply { .. }) => {}
                other => panic!("{other:?}"),
            }
            let text = String::from_utf8_lossy(&seen).into_owned();
            if let Some(found) = text
                .lines()
                .find(|l| l.starts_with('[') && l.trim_end().ends_with(']'))
            {
                break found.trim_end().to_owned();
            }
        };
        let fields: Vec<&str> = line.trim_matches(['[', ']']).split('|').collect();
        assert_eq!(fields[..2], ["unset", "opener"], "{line}");
        // PS1, TERM and MARK, plus what the shell sets for itself (PWD, SHLVL,
        // `_`): nowhere near the dozens a real launch environment holds.
        let count: usize = fields[2].parse().expect("a count");
        assert!(count < 10, "the shell saw {count} variables: {line}");
    }

    /// The replay was drawn at the terminal's current size, so a client that
    /// reattaches must learn that size to parse it the same way.
    #[test]
    fn an_attach_is_told_the_terminals_size() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let mut client = Client::open(&daemon.socket, &shell("s"), TIMEOUT).expect("open");
        assert_eq!((client.attached().cols, client.attached().rows), (80, 24));
        client.resize(101, 37).expect("resize");
        client.send(b"echo si$((3+3))ze\n").expect("send");
        read_until(&mut client, "si6ze");
        drop(client);
        let back = Client::attach(&daemon.socket, "s", TIMEOUT).expect("attach");
        assert_eq!((back.attached().cols, back.attached().rows), (101, 37));
    }

    /// A shell can end between a relaunch's listing and its attach, so the app
    /// splits a connection the daemon closes straight after the exit. The split
    /// must hold, and the reading half must still hear the exit.
    #[test]
    fn a_connection_the_daemon_closed_after_the_exit_still_splits_and_reads_the_exit() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let mut client = Client::open(&daemon.socket, &shell("s"), TIMEOUT).expect("open");
        client.send(b"exit 5\n").expect("send");
        drop(client);
        listed_until(&daemon.socket, "ended", |l| {
            l.iter().any(|s| s.exited.is_some())
        });
        // The daemon closes as soon as it has sent the exit, racing the split, so
        // the race is run until it has surely been lost at least once.
        for attach in 0..50 {
            let back = Client::attach(&daemon.socket, "s", TIMEOUT).expect("attach");
            let mut reader = match back.into_parts() {
                Ok(parts) => parts.reader,
                Err(e) => panic!("attach {attach}: split: {e}"),
            };
            match reader.next_event() {
                Ok(Event::Exit(exit)) => assert_eq!(exit.code, Some(5), "attach {attach}"),
                other => panic!("attach {attach}: {other:?}"),
            }
        }
    }

    /// A terminal left open overnight prints nothing for hours; the reading half
    /// must wait that out, not report a stuck daemon after the handshake timeout.
    #[test]
    fn a_split_reader_waits_out_a_quiet_shell_longer_than_the_handshake_timeout() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let handshake = Duration::from_millis(200);
        let client = Client::open(&daemon.socket, &shell("s"), handshake).expect("open");
        let parts = client.into_parts().expect("split");
        let mut reader = parts.reader;
        let mut writer = parts.writer;
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut seen = Vec::new();
            loop {
                match reader.next_event() {
                    Ok(Event::Output(bytes)) => {
                        seen.extend(bytes);
                        if String::from_utf8_lossy(&seen).contains("qu5et") {
                            // The receiver is gone only once the test has failed.
                            let _ = tx.send(Ok(()));
                            return;
                        }
                    }
                    other => {
                        let _ = tx.send(Err(format!("{other:?}")));
                        return;
                    }
                }
            }
        });
        thread::sleep(handshake * 4);
        writer.send(b"echo qu$((2+3))et\n").expect("send");
        match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(())) => {}
            Ok(Err(e)) => panic!("the reader gave up on a quiet shell: {e}"),
            Err(e) => panic!("no output within 10s: {e}"),
        }
        writer.disconnect().expect("disconnect");
    }
}
