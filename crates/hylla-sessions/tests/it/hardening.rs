//! What a connection can hold and for how long: a silent or trickling first
//! frame, a shell that stops reading its input, and a window that resizes.

#![cfg(unix)]

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use hylla_sessions::proto::Tag;
use hylla_sessions::{Client, ClientError, Event, Open};
use hylla_test_support::daemon_fixture::Program;

use crate::common::{HANG, READ, left};

const BIN: &str = env!("CARGO_BIN_EXE_hylla-sessions");
const OPEN_TIMEOUT: Duration = Duration::from_millis(500);
const INPUT_TIMEOUT: Duration = Duration::from_millis(1000);

struct Daemon {
    child: Child,
    socket: PathBuf,
    _program: Program,
}

impl Daemon {
    fn start(socket: &Path, max_files: Option<libc::rlim_t>) -> Self {
        let program = Program::new(Path::new(BIN));
        let mut cmd = Command::new(program.path());
        cmd.args(["serve", "--socket"])
            .arg(socket)
            .arg("--client-write-timeout-ms")
            .arg(HANG.as_millis().to_string())
            .arg("--open-timeout-ms")
            .arg(OPEN_TIMEOUT.as_millis().to_string())
            .arg("--input-timeout-ms")
            .arg(INPUT_TIMEOUT.as_millis().to_string())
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
        let child = cmd.spawn().expect("spawn hylla-sessions");
        let daemon = Self {
            child,
            socket: socket.to_owned(),
            _program: program,
        };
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
            Err(ClientError::NoReply { .. }) => {}
            other => panic!("waiting for {needle:?}: {other:?}"),
        }
    }
}

/// A connection with a read timeout set while the daemon still has it open:
/// macOS refuses to configure a socket once its peer has closed.
fn connect(socket: &Path, read_timeout: Duration) -> UnixStream {
    let stream = UnixStream::connect(socket).expect("connect");
    stream
        .set_read_timeout(Some(read_timeout))
        .expect("read timeout");
    stream
}

/// True once the daemon has closed its end: a read returns end of stream or
/// a reset rather than timing out.
fn closed_by_daemon(stream: &mut UnixStream) -> bool {
    let mut buf = [0u8; 64];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => return true,
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => return true,
            Err(_) => return false,
        }
    }
}

#[test]
fn a_connection_that_never_sends_its_open_is_closed_after_the_open_timeout() {
    let dir = socket_dir();
    let daemon = Daemon::start(&dir.path().join("s.sock"), None);
    let mut silent = connect(&daemon.socket, Duration::from_secs(5));
    let started = Instant::now();
    assert!(
        closed_by_daemon(&mut silent),
        "a silent connection was still open after 5s"
    );
    let took = started.elapsed();
    assert!(took >= OPEN_TIMEOUT && took < OPEN_TIMEOUT * 6, "{took:?}");
}

/// A per-read timeout alone would let one byte just inside each timeout keep
/// the handshake alive for good.
#[test]
fn a_first_frame_trickled_a_byte_at_a_time_is_closed_after_the_open_timeout() {
    let dir = socket_dir();
    let daemon = Daemon::start(&dir.path().join("s.sock"), None);
    let mut slow = connect(&daemon.socket, Duration::from_millis(100));
    let mut header = vec![Tag::Open as u8];
    header.extend_from_slice(&1000u32.to_be_bytes());
    slow.write_all(&header).expect("header");
    let started = Instant::now();
    let gap = OPEN_TIMEOUT / 3;
    let mut sent = 0;
    // Each byte arrives well inside a per-read timeout; only a deadline on
    // the whole frame ends this.
    while started.elapsed() < Duration::from_secs(5) && slow.write_all(b"{").is_ok() {
        sent += 1;
        thread::sleep(gap);
    }
    assert!(
        closed_by_daemon(&mut slow),
        "still open after {sent} bytes over {:?}",
        started.elapsed()
    );
    assert!(
        started.elapsed() < OPEN_TIMEOUT * 6,
        "closed only after {:?}",
        started.elapsed()
    );
}

fn second_paste_blocked(timeout: Duration) {
    let dir = socket_dir();
    let daemon = Daemon::start(&dir.path().join("s.sock"), None);
    let mut client = Client::open(&daemon.socket, &shell("main"), timeout).expect("open");
    let pid = client.attached().pid;
    let busy = INPUT_TIMEOUT * 3;
    client
        .send(
            format!(
                "stty raw -echo; echo ra$((1+1))w; sleep {}; \
                 cat | (grep -a -m1 -q zq9x && echo got$((1+1))it)\n",
                busy.as_secs()
            )
            .as_bytes(),
        )
        .expect("send");
    read_until(&mut client, "ra2w");
    let parts = client.into_parts().expect("split");
    let mut reader = parts.reader;
    let mut writer = parts.writer;
    // The daemon's own bound, and as much again for its word to arrive.
    writer.set_stall_wait(INPUT_TIMEOUT, INPUT_TIMEOUT);
    let stalled_from = Instant::now();

    // Two pastes: the daemon takes the first whole and waits on the shell;
    // the second, larger than any socket buffer, blocks this writer.
    let typing = thread::spawn(move || {
        let first = writer.send(&[b'a'; 64 * 1024]).map_err(|e| e.to_string());
        let from = Instant::now();
        let second = writer
            .send(&vec![b'b'; 1024 * 1024])
            .map_err(|e| e.to_string());
        (writer, [first, second], from.elapsed())
    });

    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let mut seen = Vec::new();
        let mut drops = 0;
        let ended = loop {
            if String::from_utf8_lossy(&seen).contains("got2it") {
                break None;
            }
            match reader.next_event() {
                Ok(Event::Output(bytes)) => seen.extend(bytes),
                Ok(Event::InputDropped { .. }) => {
                    drops += 1;
                    // Typing reaches the program again once it reads.
                    let _ = tx.send(Ok(drops));
                }
                Ok(Event::Exit(exit)) => break Some(format!("the shell exited: {exit:?}")),
                Err(e) => break Some(format!("the connection ended: {e}")),
            }
        };
        let _ = tx.send(ended.map_or(Err(None), |why| Err(Some(why))));
    });

    // The first drop says the terminal came through; then the program reads.
    let first = rx
        .recv_timeout(busy + HANG)
        .expect("no word within the busy spell and the input timeout");
    assert_eq!(first, Ok(1), "{first:?}");
    let (mut writer, sent, blocked) = typing.join().expect("the typing thread");
    // The case under test: the second paste held the writer past its bound.
    assert!(
        blocked >= timeout && sent[1].is_err(),
        "the second paste never blocked the writer: {blocked:?}, {sent:?}"
    );
    let wait = (busy + INPUT_TIMEOUT).saturating_sub(stalled_from.elapsed());
    thread::sleep(wait);
    writer.send(b"zq9x\n").expect("typing after the stall");
    let deadline = Instant::now() + HANG;
    loop {
        match rx
            .recv_timeout(left(deadline))
            .expect("the program never answered the typing after the stall")
        {
            Ok(_) => {}
            Err(None) => break,
            Err(Some(why)) => panic!("{why}; the pastes were {sent:?}"),
        }
    }
    let again = Client::open(&daemon.socket, &shell("main"), HANG).expect("attach");
    assert_eq!(
        (again.attached().pid, again.attached().created),
        (pid, false)
    );
}

/// The daemon this test spawned, stopped; it runs again however the test ends.
struct Stopped(i32);

impl Stopped {
    fn stop(daemon: &Daemon) -> Self {
        let pid = i32::try_from(daemon.child.id()).expect("pid");
        // SAFETY: a signal to this test's own child, by the pid its handle holds.
        assert_eq!(
            unsafe { libc::kill(pid, libc::SIGSTOP) },
            0,
            "stop the daemon"
        );
        Self(pid)
    }
}

impl Drop for Stopped {
    fn drop(&mut self) {
        // SAFETY: as in `stop`; the daemon's own guard then kills and reaps it.
        unsafe { libc::kill(self.0, libc::SIGCONT) };
    }
}

mod real_program {
    use super::*;

    /// Idle connections held open by a local client used to keep every new
    /// client out until they closed; the open timeout frees their descriptors.
    #[test]
    fn idle_connections_that_stay_open_do_not_keep_new_clients_out() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"), Some(32));
        let mut idle = Vec::new();
        for _ in 0..64 {
            if let Ok(stream) = UnixStream::connect(&daemon.socket) {
                idle.push(stream);
            }
            thread::sleep(Duration::from_millis(5));
        }
        thread::sleep(OPEN_TIMEOUT * 3);
        // This bound is the test's subject: the idle connections are freed at once, not one by one.
        let fresh = Client::open(&daemon.socket, &shell("fresh"), OPEN_TIMEOUT * 6);
        assert!(
            fresh.as_ref().is_ok_and(|c| c.attached().created),
            "no new client while {} idle connections stay open: {:?}",
            idle.len(),
            fresh.err()
        );
        drop(idle);
    }

    #[test]
    fn a_shell_that_stops_reading_input_is_said_with_a_typed_event_and_keeps_the_session() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"), None);
        let mut first = Client::open(&daemon.socket, &shell("main"), READ).expect("open");
        let pid = first.attached().pid;
        // Raw mode bounds the PTY's input queue; the sleep never reads it.
        first
            .send(b"stty raw -echo; echo ra$((1+1))w; sleep 30\n")
            .expect("send");
        read_until(&mut first, "ra2w");
        first.send(&[b'a'; 64 * 1024]).expect("send the paste");

        let started = Instant::now();
        let ended = loop {
            assert!(
                started.elapsed() < HANG,
                "the writer was never told its input stalled"
            );
            match first.next_event() {
                Ok(Event::Output(_)) | Err(ClientError::NoReply { .. }) => {}
                other => break other,
            }
        };
        match ended {
            Ok(Event::InputDropped {
                undelivered,
                waited,
            }) => {
                assert!(undelivered > 0, "{undelivered}");
                assert_eq!(waited, INPUT_TIMEOUT);
            }
            other => panic!("{other:?}"),
        }

        // The input lock is free and the shell still runs.
        let again = Client::open(&daemon.socket, &shell("main"), HANG).expect("reattach");
        assert_eq!(
            (again.attached().pid, again.attached().created),
            (pid, false)
        );
    }

    /// A program busy for longer than the input timeout loses the input that
    /// stalled, never its terminal: the same connection goes on carrying the same
    /// shell's output, and what is typed once the program reads again reaches it.
    #[test]
    fn a_stalled_input_drops_only_that_input_and_the_connection_keeps_its_shell() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"), None);
        let mut client = Client::open(&daemon.socket, &shell("main"), READ).expect("open");
        let pid = client.attached().pid;
        // Busy past the input timeout, then reading every byte typed: the marker
        // is found only if input typed after the stall reaches the program.
        let busy = INPUT_TIMEOUT * 3;
        client
            .send(
                format!(
                    "stty raw -echo; echo ra$((1+1))w; sleep {}; \
                 cat | (grep -a -m1 -q zq9x && echo got$((1+1))it)\n",
                    busy.as_secs()
                )
                .as_bytes(),
            )
            .expect("send");
        read_until(&mut client, "ra2w");
        client.send(&[b'a'; 64 * 1024]).expect("send the paste");
        let stalled_from = Instant::now();

        let mut seen = Vec::new();
        let mut sent_marker = false;
        let mut drops = Vec::new();
        loop {
            let text = String::from_utf8_lossy(&seen).into_owned();
            if text.contains("got2it") {
                break;
            }
            assert!(
                stalled_from.elapsed() < HANG,
                "input typed after the stall never reached the program: {text:?}"
            );
            // Past the stall and the program's busy spell, it reads again. Each
            // read waits for its event, so the typing waits on the stall's word.
            if !sent_marker && !drops.is_empty() {
                thread::sleep((busy + INPUT_TIMEOUT).saturating_sub(stalled_from.elapsed()));
                client.send(b"zq9x\n").expect("type after the stall");
                sent_marker = true;
            }
            match client.next_event() {
                Ok(Event::Output(bytes)) => seen.extend(bytes),
                Ok(Event::Exit(exit)) => panic!("the shell exited: {exit:?}"),
                Ok(Event::InputDropped {
                    undelivered,
                    waited,
                }) => drops.push((undelivered, waited)),
                Err(ClientError::NoReply { .. }) => {}
                Err(e) => panic!(
                    "the connection ended {:?} after the input stalled: {e}",
                    stalled_from.elapsed()
                ),
            }
        }
        // Said once, for the paste the program never read.
        assert!(
            matches!(drops[..], [(undelivered, waited)] if undelivered > 0 && waited == INPUT_TIMEOUT),
            "{drops:?}"
        );
        // The program that found the marker is the one started before the stall,
        // in the same shell.
        let again = Client::open(&daemon.socket, &shell("main"), HANG).expect("attach");
        assert_eq!(
            (again.attached().pid, again.attached().created),
            (pid, false)
        );
    }

    /// The app's own shape: a reader on one thread, typing on another, and a
    /// client write bound shorter than the daemon's input timeout. A second paste
    /// sent while the daemon waits on the first fills the socket and blocks the
    /// writer; that must cost only the input, never the terminal.
    #[test]
    fn a_second_paste_blocked_behind_the_stall_still_drops_only_the_input() {
        // Short enough that the blocked write gives up well before the daemon
        // says the input stalled: a write call that moved some bytes returns, so
        // the bound can run twice over before the write fails.
        second_paste_blocked(INPUT_TIMEOUT / 4);
    }

    /// As above, at the app's own ratio of write bound to input timeout, where
    /// the write gives up about when the daemon says the input stalled.
    #[test]
    fn a_second_paste_at_the_apps_bounds_still_drops_only_the_input() {
        second_paste_blocked(INPUT_TIMEOUT / 2);
    }

    /// A client learns the input bound the daemon actually runs with, so it can
    /// wait on the daemon's word of a stall for as long as the daemon waits.
    #[test]
    fn an_attach_says_the_input_bound_the_daemon_runs_with() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"), None);
        let client = Client::open(&daemon.socket, &shell("main"), HANG).expect("open");
        assert_eq!(
            client.attached().input_timeout_ms,
            Some(u64::try_from(INPUT_TIMEOUT.as_millis()).unwrap())
        );
    }

    /// A daemon that hangs says nothing and keeps the socket open: a writer it
    /// blocked must not leave the terminal dark. Past the declared wait for word
    /// of a stall, the connection ends and the reading half hears it.
    #[test]
    fn a_write_blocked_by_a_hung_daemon_ends_the_connection_after_the_stall_wait() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"), None);
        let timeout = INPUT_TIMEOUT / 2;
        let mut client = Client::open(&daemon.socket, &shell("main"), timeout).expect("open");
        client.send(b"echo ra$((1+1))w\n").expect("send");
        read_until(&mut client, "ra2w");
        let parts = client.into_parts().expect("split");
        let mut reader = parts.reader;
        let mut writer = parts.writer;
        // The daemon says its bound, so the wait is that bound and the margin.
        writer.set_stall_wait(INPUT_TIMEOUT, INPUT_TIMEOUT * 10);
        let stall_wait = INPUT_TIMEOUT * 2;
        assert_eq!(writer.stall_wait(), Some(stall_wait));

        let (tx, rx) = std::sync::mpsc::channel();
        thread::spawn(move || {
            let heard = loop {
                match reader.next_event() {
                    Ok(Event::Output(_)) => {}
                    other => break other,
                }
            };
            let _ = tx.send(format!("{heard:?}"));
        });
        let hung = Stopped::stop(&daemon);
        let from = Instant::now();
        let sent = writer.send(&vec![b'a'; 1024 * 1024]);
        assert!(sent.is_err(), "a hung daemon took a whole paste: {sent:?}");

        let heard = rx
            .recv_timeout(timeout + stall_wait + HANG)
            .expect("the connection never ended under a hung daemon");
        assert!(heard.starts_with("Err("), "{heard}");
        // Never before the wait: a daemon that only took its time would say so.
        assert!(
            from.elapsed() >= timeout + stall_wait,
            "ended {:?} after the write, inside the wait: {heard}",
            from.elapsed()
        );
        drop(hung);
    }

    /// A connection the app let go of stays gone: word of a stalled input that
    /// reaches it after the let-go must not attach it to the session again.
    #[test]
    fn a_stall_heard_after_the_connection_was_let_go_never_attaches_it_again() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"), None);
        let mut client = Client::open(&daemon.socket, &shell("main"), READ).expect("open");
        client
            .send(b"stty raw -echo; echo ra$((1+1))w; sleep 30\n")
            .expect("send");
        read_until(&mut client, "ra2w");
        client.send(&[b'a'; 64 * 1024]).expect("send the paste");
        let parts = client.into_parts().expect("split");
        let mut reader = parts.reader;
        // The daemon gives up on the paste and says so while nobody reads. How
        // long the shell's terminal takes input before it stalls differs by
        // kernel, so the let-go waits for the word itself: one sent after the
        // let-go never arrives, and the property would go untested.
        let said = reader.waiting(HANG).expect("wait for the stall word");
        assert!(said, "the daemon never said the paste stalled");
        parts.writer.disconnect().expect("let go");
        // The stall word was already waiting: it is heard, and refused for the
        // let-go, never read as the end of a connection that broke.
        let heard = reader.next_event();
        assert!(
            matches!(
                &heard,
                Err(ClientError::InputStalled { why, .. }) if why == "this connection was let go of"
            ),
            "a connection let go of went on as {heard:?}"
        );
    }

    /// A writer blocked on a shell that stopped reading, whose window was then
    /// taken over, must end only itself when its input stalls: the stall belongs
    /// to the old connection, never to the window that replaced it.
    #[test]
    fn a_stall_on_a_taken_over_writer_never_ends_the_client_that_took_over() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"), None);
        let mut first = Client::open(&daemon.socket, &shell("main"), READ).expect("open");
        first
            .send(b"stty raw -echo; echo ra$((1+1))w; sleep 30\n")
            .expect("send");
        read_until(&mut first, "ra2w");
        // The send returns once the daemon has read all but a socket buffer of
        // it; the pause lets it read the rest and start the write that stalls.
        first.send(&[b'a'; 64 * 1024]).expect("send the paste");
        thread::sleep(Duration::from_millis(200));
        let stalled_from = Instant::now();

        let mut second = Client::open(&daemon.socket, &shell("main"), HANG)
            .expect("take over")
            .into_parts()
            .expect("split");
        assert!(!second.attached.created, "a new shell, not a takeover");
        // Past the first writer's stall, with margin. The window is the test's
        // own, so each wait for a word ends at its edge.
        loop {
            let left = (INPUT_TIMEOUT * 3).saturating_sub(stalled_from.elapsed());
            if left.is_zero() {
                break;
            }
            if !second
                .reader
                .waiting(left)
                .expect("wait on the client that took over")
            {
                continue;
            }
            match second.reader.next_event() {
                Ok(Event::Output(_)) => {}
                other => panic!(
                    "the client that took over ended {:?} after the first writer began stalling: \
                 {other:?}",
                    stalled_from.elapsed()
                ),
            }
        }
        let first_ended = loop {
            match first.next_event() {
                Ok(Event::Output(_)) => {}
                other => break other,
            }
        };
        assert!(
            matches!(first_ended, Err(ClientError::TakenOver)),
            "{first_ended:?}"
        );
    }

    #[test]
    fn a_resize_sets_the_pty_size_and_signals_the_foreground_job() {
        let dir = socket_dir();
        let daemon = Daemon::start(&dir.path().join("s.sock"), None);
        let mut client = Client::open(&daemon.socket, &shell("main"), READ).expect("open");
        client
            .send(
                b"sh -c 'trap \"echo winch-\\$((1+1))\" WINCH; echo arm-$((3+4)); \
              while :; do sleep 0.1; done'\n",
            )
            .expect("send");
        read_until(&mut client, "arm-7");
        client.resize(123, 45).expect("resize");
        read_until(&mut client, "winch-2");
        client.send(b"\x03").expect("interrupt");
        client.send(b"stty size\n").expect("send");
        read_until(&mut client, "45 123");
    }
}
