//! Second break pass: what the fixes for descriptor exhaustion and chunked
//! replay left unguarded, and the daemon's survival once the process that
//! read its stderr has gone.

#![cfg(unix)]

use std::io::{BufRead, BufReader};
use std::os::fd::FromRawFd;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use hylla_sessions::proto::REPLAY_CHUNK;
use hylla_sessions::{Client, ClientError, Event, Open};
use hylla_test_support::daemon_fixture::Program;

use crate::common::{HANG, READ, hang_bounds, left};

const BIN: &str = env!("CARGO_BIN_EXE_hylla-sessions");

struct Daemon {
    child: Child,
    socket: PathBuf,
    _program: Program,
}

/// How the daemon's stderr is wired for one test.
#[derive(Clone, Copy)]
enum Stderr {
    /// Inherited from the test runner, which keeps reading it.
    Open,
    /// A pipe whose read end the test closes once the daemon is serving, as
    /// when the app that launched the daemon and read its log has quit.
    ReaderGone,
}

impl Daemon {
    fn start(socket: &Path, stderr: Stderr, max_files: Option<libc::rlim_t>) -> Self {
        let program = Program::new(Path::new(BIN));
        let mut cmd = Command::new(program.path());
        // The client write bound is what the stuck-client checks are about;
        // the other two are at the hang guard.
        cmd.args(["serve", "--socket"])
            .arg(socket)
            .args(["--client-write-timeout-ms", "2000"])
            .arg("--open-timeout-ms")
            .arg(HANG.as_millis().to_string())
            .arg("--input-timeout-ms")
            .arg(HANG.as_millis().to_string())
            .stdin(Stdio::null());
        if let Some(n) = max_files {
            // SAFETY: setrlimit is async-signal-safe and touches only the child.
            unsafe {
                cmd.pre_exec(move || {
                    let lim = libc::rlimit {
                        rlim_cur: n,
                        rlim_max: n,
                    };
                    if libc::setrlimit(libc::RLIMIT_NOFILE, &lim) == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        if let Stderr::ReaderGone = stderr {
            cmd.stderr(Stdio::piped());
        }
        let child = cmd.spawn().expect("spawn hylla-sessions");
        let mut daemon = Self {
            child,
            socket: socket.to_owned(),
            _program: program,
        };
        if let Stderr::ReaderGone = stderr {
            // Wait for the line printed after bind, so the close lands on a
            // serving daemon and not on its own startup message.
            let mut reader = BufReader::new(daemon.child.stderr.take().expect("stderr pipe"));
            let mut line = String::new();
            reader.read_line(&mut line).expect("read the serving line");
            assert!(line.contains("serving"), "daemon said {line:?}");
            drop(reader);
        }
        let deadline = Instant::now() + HANG;
        while UnixStream::connect(socket).is_err() {
            assert!(
                Instant::now() < deadline,
                "daemon never listened on {socket:?}"
            );
            thread::sleep(Duration::from_millis(10));
        }
        daemon
    }

    fn running(&mut self) -> bool {
        self.child.try_wait().expect("try_wait").is_none()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        if self.running() {
            self.child.kill().expect("kill daemon");
            self.child.wait().expect("reap daemon");
        }
    }
}

fn socket_dir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("hs")
        .tempdir()
        .expect("tempdir")
}

fn shell(session: &str, ring_bytes: usize) -> Open {
    Open {
        session: session.into(),
        argv: vec!["/bin/sh".into()],
        cwd: None,
        env: vec![("PS1".into(), "$ ".into()), ("TERM".into(), "dumb".into())],
        cols: 80,
        rows: 24,
        ring_bytes,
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

fn tail_contains(tail: &mut Vec<u8>, more: &[u8], needle: &str) -> bool {
    tail.extend_from_slice(more);
    if tail.len() > 256 {
        tail.drain(..tail.len() - 256);
    }
    String::from_utf8_lossy(tail).contains(needle)
}

/// Live output only, keeping a short tail, so a multi-megabyte flood is not
/// re-decoded on every frame.
fn live_until(client: &mut Client, needle: &str, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    let mut tail = Vec::new();
    while Instant::now() < deadline {
        match client.next_event() {
            Ok(Event::Output(bytes)) => {
                if tail_contains(&mut tail, &bytes, needle) {
                    return true;
                }
            }
            Err(ClientError::NoReply { .. }) => {}
            other => panic!("waiting for {needle:?}: {other:?}"),
        }
    }
    false
}

/// Whether a second client, attaching after a stuck first client was dropped
/// mid-flood, still sees the flood finish.
fn stuck_client_then_reattach(stderr: Stderr) -> Result<(), String> {
    let dir = socket_dir();
    let mut daemon = Daemon::start(&dir.path().join("s.sock"), stderr, None);
    let open = shell("main", 1024 * 1024);

    // Never reads: the daemon's 2s write timeout drops it mid-flood, and the
    // drop is logged from the thread that reads the shell's output.
    let mut stuck = Client::open(&daemon.socket, &open, HANG).expect("open");
    let pid = stuck.attached().pid;
    stuck
        .send(b"head -c 2000000 /dev/zero | tr '\\0' x; echo; echo done-$((2*8))\n")
        .expect("send");
    thread::sleep(Duration::from_millis(3500));

    if !daemon.running() {
        return Err("the daemon exited when it dropped the stuck client".into());
    }
    let mut next = Client::open(&daemon.socket, &open, READ).map_err(|e| format!("{e}"))?;
    if (next.attached().pid, next.attached().created) != (pid, false) {
        return Err(format!("attached {:?}, not shell {pid}", next.attached()));
    }
    let mut tail = Vec::new();
    if tail_contains(&mut tail, next.replay(), "done-16") || live_until(&mut next, "done-16", HANG)
    {
        drop(stuck);
        return Ok(());
    }
    Err("the shell's output stopped being read after the stuck client was dropped".into())
}

mod real_program {
    use super::*;

    /// The existing exhaustion test only checks that the daemon and one attached
    /// shell survive. A daemon that stays up but never accepts again passes it.
    #[test]
    fn the_daemon_accepts_a_new_client_once_descriptors_free_up() {
        let dir = socket_dir();
        let mut daemon = Daemon::start(&dir.path().join("s.sock"), Stderr::Open, Some(32));
        let keep = Client::open(&daemon.socket, &shell("keep", 64 * 1024), HANG).expect("open");

        let mut idle = Vec::new();
        for _ in 0..64 {
            if let Ok(stream) = UnixStream::connect(&daemon.socket) {
                idle.push(stream);
            }
            thread::sleep(Duration::from_millis(5));
        }
        thread::sleep(Duration::from_millis(300));
        drop(idle);
        thread::sleep(Duration::from_millis(500));
        assert!(daemon.running(), "daemon exited");

        let fresh = Client::open(&daemon.socket, &shell("fresh", 64 * 1024), HANG);
        assert!(
            fresh.as_ref().is_ok_and(|c| c.attached().created),
            "no new client after descriptors freed up: {:?}",
            fresh.err()
        );
        drop(keep);
    }

    /// The chunked-replay test only asks that a reattach returns `Ok`. A client
    /// that stopped after the first replay frame passes it and loses the rest.
    #[test]
    fn a_replay_of_several_frames_reaches_the_client_whole() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"), Stderr::Open, None);
        let flood = REPLAY_CHUNK * 5 / 2;
        let open = shell("multi", REPLAY_CHUNK * 3);

        let mut first = Client::open(&daemon.socket, &open, READ).expect("open");
        first
            .send(
                format!("head -c {flood} /dev/zero | tr '\\0' x; echo; echo end-$((3*3))\n")
                    .as_bytes(),
            )
            .expect("send");
        assert!(
            live_until(&mut first, "end-9", HANG),
            "the flood never finished"
        );
        drop(first);

        let mut again = Client::open(&daemon.socket, &open, READ).expect("reattach");
        let replay = again.replay();
        let attached = again.attached();
        assert_eq!(
            (replay.len() as u64, attached.truncated),
            (attached.replay_bytes, false),
            "the client kept part of a declared replay"
        );
        assert!(
            replay.len() > flood,
            "replay of {} bytes is shorter than the {flood}-byte flood",
            replay.len()
        );
        let end = String::from_utf8_lossy(&replay[replay.len().saturating_sub(256)..]).into_owned();
        assert!(end.contains("end-9"), "replay ends {end:?}");
        // The next frame after the replay is live output, not a leftover chunk.
        again.send(b"echo live-$((2+5))\n").expect("send");
        assert!(
            live_until(&mut again, "live-7", HANG),
            "no live output after the replay"
        );
    }

    /// A log line to a stderr nobody reads any more must not panic the accept
    /// loop: the launcher that read the daemon's stderr may have quit, and a
    /// failed accept is logged. `running_out_of_descriptors_does_not_kill_the_daemon_or_its_shells`
    /// is the control: the same flood with stderr still read.
    #[test]
    fn a_daemon_whose_stderr_reader_is_gone_survives_a_failed_accept() {
        let dir = socket_dir();
        let mut daemon = Daemon::start(&dir.path().join("s.sock"), Stderr::ReaderGone, Some(32));
        let keep = Client::open(&daemon.socket, &shell("keep", 64 * 1024), HANG).expect("open");
        let pid = keep.attached().pid;

        let mut idle = Vec::new();
        for _ in 0..64 {
            if let Ok(stream) = UnixStream::connect(&daemon.socket) {
                idle.push(stream);
            }
            thread::sleep(Duration::from_millis(5));
        }
        thread::sleep(Duration::from_millis(300));
        let (up, shell_up) = (daemon.running(), alive(pid));
        drop(idle);
        assert!(
            up && shell_up,
            "daemon running={up}, shell {pid} alive={shell_up}"
        );
    }

    /// The launcher may quit before the daemon has said it is serving; the line
    /// that says so must not cost the daemon its life.
    #[test]
    fn a_daemon_whose_stderr_reader_is_gone_before_it_starts_still_serves() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let program = Program::new(Path::new(BIN));
        let mut fds = [0; 2];
        // SAFETY: pipe(2) writes two descriptors into a live local.
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0, "pipe");
        // SAFETY: pipe succeeded, so both are open descriptors owned by nobody else.
        let (read_end, write_end) = unsafe {
            (
                std::os::fd::OwnedFd::from_raw_fd(fds[0]),
                std::os::fd::OwnedFd::from_raw_fd(fds[1]),
            )
        };
        drop(read_end);
        let child = Command::new(program.path())
            .args(["serve", "--socket"])
            .arg(&socket)
            .args(hang_bounds())
            .stdin(Stdio::null())
            .stderr(Stdio::from(write_end))
            .spawn()
            .expect("spawn hylla-sessions");
        let mut daemon = Daemon {
            child,
            socket: socket.clone(),
            _program: program,
        };
        let deadline = Instant::now() + HANG;
        let served = loop {
            if let Ok(client) = Client::open(&socket, &shell("s", 1024), left(deadline)) {
                break Some(client);
            }
            if !daemon.running() || Instant::now() > deadline {
                break None;
            }
            thread::sleep(Duration::from_millis(20));
        };
        assert!(
            served.is_some() && daemon.running(),
            "a daemon with no stderr reader stopped serving: running={}",
            daemon.running()
        );
    }

    /// The reader thread logs the dropped client. With stderr's reader gone, a
    /// log line that panicked would kill the thread holding the only read end of
    /// the PTY, and in a build whose panics abort, the daemon.
    #[test]
    fn a_session_keeps_streaming_when_a_stuck_client_is_dropped_after_stderrs_reader_is_gone() {
        if let Err(e) = stuck_client_then_reattach(Stderr::ReaderGone) {
            panic!("{e}");
        }
    }

    /// Control for the test above: the same stuck client with stderr still read.
    #[test]
    fn a_session_keeps_streaming_when_a_stuck_client_is_dropped_with_stderr_open() {
        if let Err(e) = stuck_client_then_reattach(Stderr::Open) {
            panic!("{e}");
        }
    }
}
