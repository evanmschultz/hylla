//! A shell's exit must reach its window as an exit, however the window was
//! using the session when it happened.

#![cfg(unix)]

use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use hylla_sessions::{Client, ClientError, Event, Open};
use hylla_test_support::daemon_fixture::Program;

const BIN: &str = env!("CARGO_BIN_EXE_hylla-sessions");

struct Daemon {
    child: Child,
    socket: PathBuf,
    _program: Program,
}

impl Daemon {
    fn start(socket: &Path) -> Self {
        let program = Program::new(Path::new(BIN));
        let child = Command::new(program.path())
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
            assert!(
                Instant::now() < deadline,
                "daemon never listened on {socket:?}"
            );
            thread::sleep(Duration::from_millis(10));
        }
        daemon
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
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

fn run(session: &str, script: &str) -> Open {
    Open {
        session: session.into(),
        argv: vec!["/bin/sh".into(), "-c".into(), script.into()],
        cwd: None,
        env: vec![],
        cols: 80,
        rows: 24,
        ring_bytes: 64 * 1024,
        space: None,
        name: None,
        name_max_chars: None,
        requested_space: None,
    }
}

/// How a connection ended: `Ok` for an exit frame, else the error that ended
/// it.
fn until_end(client: &mut Client, limit: Duration) -> Result<(), ClientError> {
    let deadline = Instant::now() + limit;
    loop {
        if Instant::now() > deadline {
            return Err(ClientError::NoReply { waited: limit });
        }
        match client.next_event() {
            Ok(Event::Exit(_)) => return Ok(()),
            Ok(Event::Output(_)) | Err(ClientError::NoReply { .. }) => {}
            Ok(dropped @ Event::InputDropped { .. }) => panic!("waiting for the end: {dropped:?}"),
            Err(e) => return Err(e),
        }
    }
}

mod real_program {
    use super::*;

    /// The daemon outlives the app by design, so an app updated past it can send
    /// a frame this daemon does not know. A bare close then reads as a dead
    /// daemon; the daemon must say why.
    #[test]
    fn a_frame_the_daemon_cannot_read_after_attaching_never_ends_in_a_bare_close() {
        use hylla_sessions::proto::{self, Tag};

        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let mut raw = UnixStream::connect(&daemon.socket).expect("connect");
        raw.set_read_timeout(Some(Duration::from_secs(2)))
            .expect("read timeout");
        proto::write_json(
            &mut raw,
            Tag::Hello,
            &proto::Hello {
                protocol: proto::PROTOCOL,
            },
        )
        .expect("hello");
        proto::write_json(&mut raw, Tag::Open, &run("newer", "sleep 30")).expect("open");
        let attached = proto::read_frame(&mut raw).expect("attached");
        assert!(matches!(attached, Some((Tag::Attached, _))), "{attached:?}");
        let replay = proto::read_frame(&mut raw).expect("replay");
        assert!(matches!(replay, Some((Tag::Replay, _))), "{replay:?}");
        // Tag 4 is unassigned: what a newer app's first new frame looks like here.
        raw.write_all(&[4, 0, 0, 0, 0]).expect("an unknown frame");
        let refused = match proto::read_frame(&mut raw) {
            Ok(Some((Tag::Refused, body))) => {
                proto::parse::<proto::Refused>(Tag::Refused, &body).expect("a refusal")
            }
            other => panic!("a live daemon ended the connection without a reason: {other:?}"),
        };
        assert!(
            refused.message.contains("unknown frame tag 4"),
            "{refused:?}"
        );
        assert!(
            matches!(proto::read_frame(&mut raw), Ok(None)),
            "the connection stayed open after its refusal"
        );
    }

    /// A window typing while its shell exits must hear of the exit. `DaemonGone`
    /// tells the app the daemon died, which it did not.
    #[test]
    fn input_that_races_the_shells_exit_still_ends_with_the_exit_not_daemon_gone() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let mut wrong = Vec::new();
        for round in 0..10 {
            // A short timeout keeps the loop acting while it waits for events; an
            // open that misses it under load attaches again to the same session.
            let open = run(&format!("r{round}"), "sleep 0.3");
            let mut tries = 0;
            let mut client = loop {
                match Client::open(&daemon.socket, &open, Duration::from_millis(20)) {
                    Ok(client) => break client,
                    Err(ClientError::NoReply { .. }) if tries < 100 => tries += 1,
                    Err(e) => panic!("round {round}: open: {e:?}"),
                }
            };
            let started = Instant::now();
            let ended = loop {
                assert!(
                    started.elapsed() < Duration::from_secs(10),
                    "round {round}: no end"
                );
                if client.send(b"x").is_err() {
                    // The daemon closed; whatever it sent first is still buffered.
                    break until_end(&mut client, Duration::from_secs(2));
                }
                match client.next_event() {
                    Ok(Event::Exit(_)) => break Ok(()),
                    Ok(Event::Output(_)) | Err(ClientError::NoReply { .. }) => {}
                    Ok(dropped @ Event::InputDropped { .. }) => {
                        panic!("round {round}: {dropped:?}")
                    }
                    Err(e) => break Err(e),
                }
            };
            if let Err(e) = ended {
                wrong.push(format!("round {round}: {e:?}"));
            }
        }
        assert!(
            wrong.is_empty(),
            "{} of 10 shells that exited while their window typed were not reported as an exit: \
         {wrong:?}",
            wrong.len()
        );
    }
}
