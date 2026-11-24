//! The open-and-type call against a real session daemon, and against stand-in listeners.
//!
//! The real daemon runs in a copy of this test binary, bound on its own socket in a temporary
//! folder, and is killed when its check leaves. What a shell did is read from what the shell
//! itself wrote. No test sleeps to pass time: each wait is bounded and names what it waited for.

#![cfg(unix)]

use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use hylla_core::{Outcome, Reason, open_and_type};
use hylla_sessions::proto::{self, ProtoError, Refused, Tag};
use hylla_sessions::{Attached, Client, ClientError, Config, Daemon, Event, Exited, Open, list};

/// The failure bound of every wait. A passing test never waits this long.
const BOUND: Duration = Duration::from_secs(10);
/// The bound a call gets where the daemon is expected to answer.
const CALL: Duration = Duration::from_secs(5);
/// The bound a call gets where the test waits for it to run out.
const SHORT: Duration = Duration::from_millis(300);
/// How late past its bound a call may return. A call that waits out a fixed timeout of its own
/// instead of the bound returns later than this.
const LATE: Duration = Duration::from_millis(1500);
/// The daemon's own bound on each client.
const DAEMON_BOUND: Duration = Duration::from_millis(2000);
/// The test that a copy of this binary runs to be a daemon.
const DAEMON_TEST: &str = "a_copy_of_this_binary_runs_a_daemon_here";
/// Marks a copy of this binary as a daemon; the socket follows.
const ROLE: &str = "open-and-type-daemon";
/// The line the daemon writes once it is bound.
const BOUND_LINE: &str = "open-and-type daemon bound";
/// The variable that carries the secret word.
const VARIABLE: &str = "HYLLA_START_HANDOFF";
/// The secret word. No text an outcome gives may hold it.
const SECRET: &str = "word-7f3a9c1e-secret";
/// The session every check opens.
const SESSION: &str = "agent-1";
/// The variable that names the test faults a debug daemon plays.
const FAULT_VAR: &str = "HYLLA_SESSIONS_TEST_IMPORT_FAULT";

/// Not a check of its own: a copy of this binary that a check below starts, with [`ROLE`] among
/// its arguments, runs a daemon here. Run plainly, it returns at once.
#[test]
fn a_copy_of_this_binary_runs_a_daemon_here() {
    let args: Vec<String> = std::env::args().collect();
    let Some(at) = args.iter().position(|a| a == ROLE) else {
        return;
    };
    let daemon = Daemon::bind(Config {
        socket: PathBuf::from(&args[at + 1]),
        client_write_timeout: DAEMON_BOUND,
        open_timeout: DAEMON_BOUND,
        input_timeout: DAEMON_BOUND,
        relaunch: None,
    })
    .unwrap_or_else(|e| panic!("bind the daemon: {e}"));
    // The check waits on this line; a lost line fails it.
    let _ = writeln!(io::stderr(), "{BOUND_LINE}");
    let _ = daemon.serve();
    // A daemon whose serving returns did not serve.
    std::process::exit(3);
}

/// A daemon a check started from a copy of this binary. Killed when the check leaves, however
/// it leaves; its shells end with it.
struct Started {
    child: Child,
}

impl Started {
    fn new(socket: &Path) -> Self {
        Self::with_fault(socket, None)
    }

    /// A daemon that plays the test fault `fault`, when one is given.
    fn with_fault(socket: &Path, fault: Option<&str>) -> Self {
        let mut command = Command::new(std::env::current_exe().expect("this binary's path"));
        command
            .args(["--exact", DAEMON_TEST, "--nocapture", "--", ROLE])
            .arg(socket)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        if let Some(fault) = fault {
            command.env(FAULT_VAR, fault);
        }
        let mut child = command
            .spawn()
            .expect("start a copy of this binary as the daemon");
        let stderr = child.stderr.take().expect("piped stderr");
        let (tx, lines) = mpsc::channel();
        // Reads the log to its end, so the daemon never waits on a full pipe.
        thread::spawn(move || {
            for line in BufReader::new(stderr).lines() {
                let Ok(line) = line else { break };
                // The receiver is gone once the check has what it waited for.
                let _ = tx.send(line);
            }
        });
        let started = Self { child };
        let deadline = Instant::now() + BOUND;
        let mut seen = Vec::new();
        loop {
            match lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(line) if line.starts_with(BOUND_LINE) => return started,
                Ok(line) => seen.push(line),
                Err(e) => panic!("waited {BOUND:?} for the daemon to bind ({e}): {seen:#?}"),
            }
        }
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        // Already gone is fine; a kill that fails otherwise leaves nothing to do.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn socket_dir() -> tempfile::TempDir {
    // Short: a unix socket path is capped near 104 bytes on macOS.
    tempfile::Builder::new()
        .prefix("ho")
        .tempdir()
        .expect("tempdir")
}

/// A shell to open as `session`, started in `folder`, with the secret word in its environment.
/// Its home is `folder` too, so it reads and writes nothing outside the temporary folder.
fn shell(session: &str, folder: &Path) -> Open {
    let folder = folder.to_str().expect("a utf-8 folder");
    Open {
        session: session.into(),
        argv: vec!["/bin/sh".into()],
        cwd: Some(folder.into()),
        env: vec![
            ("PS1".into(), "$ ".into()),
            ("TERM".into(), "dumb".into()),
            ("HOME".into(), folder.into()),
            ("HISTFILE".into(), "/dev/null".into()),
            (VARIABLE.into(), SECRET.into()),
        ],
        cols: 80,
        rows: 24,
        ring_bytes: 64 * 1024,
        space: None,
        name: None,
        name_max_chars: None,
    }
}

/// Runs the call on its own thread and fails the test if it has not returned by [`BOUND`], so a
/// call that outruns its bound fails instead of hanging. Returns how long it took.
fn call(socket: &Path, open: Open, line: &[u8], within: Duration) -> (Outcome, Duration) {
    let (tx, rx) = mpsc::channel();
    let (socket, line) = (socket.to_owned(), line.to_vec());
    let started = Instant::now();
    thread::spawn(move || {
        // The receiver is gone only when the test already failed on time.
        let _ = tx.send(open_and_type(&socket, open, &line, within));
    });
    match rx.recv_timeout(BOUND) {
        Ok(outcome) => (outcome, started.elapsed()),
        Err(e) => panic!("waited {BOUND:?} for a call bounded by {within:?} to return ({e})"),
    }
}

/// No text `outcome` gives holds the secret word or the line.
fn says_nothing_secret(outcome: Outcome, line: &[u8]) {
    let line = String::from_utf8_lossy(line);
    let mut texts = vec![
        format!("{outcome:?}"),
        format!("{outcome:#?}"),
        outcome.to_string(),
    ];
    if let Outcome::NotCreated(why) | Outcome::Unknown(why) = outcome {
        texts.extend([format!("{why:?}"), why.to_string()]);
    }
    for text in texts {
        assert!(!text.contains(SECRET), "the secret word is in {text:?}");
        assert!(!text.contains(line.as_ref()), "the line is in {text:?}");
    }
}

/// Reads until `needle` appears in the live output. The shell echoes the typed command too, so
/// a needle is what only the shell's arithmetic prints.
fn read_until(client: &mut Client, needle: &str) -> String {
    let deadline = Instant::now() + BOUND;
    let mut seen = Vec::new();
    loop {
        let text = String::from_utf8_lossy(&seen).into_owned();
        if text.contains(needle) {
            return text;
        }
        assert!(
            Instant::now() < deadline,
            "waited {BOUND:?} for the shell to print {needle:?}; it printed {text:?}"
        );
        match client.next_event() {
            Ok(Event::Output(bytes)) => seen.extend(bytes),
            Ok(Event::Exit(exit)) => panic!("the shell ended ({exit:?}) before {needle:?}"),
            Ok(dropped @ Event::InputDropped { .. }) => {
                panic!("waiting for {needle:?}: {dropped:?}")
            }
            Err(ClientError::NoReply { .. }) => {}
            Err(e) => panic!("waiting for {needle:?}: {e}"),
        }
    }
}

/// Attaches a new client to `session` and has its shell print a mark. The shell takes its input
/// in order, so everything typed before this has run once the mark is read.
fn shell_has_run_what_it_got(socket: &Path, session: &str) -> Client {
    let mut client = Client::attach(socket, session, CALL)
        .unwrap_or_else(|e| panic!("a second client could not attach to {session}: {e}"));
    client
        .send(b"printf 'end-%s\\n' $((40+2))\r")
        .expect("type the mark");
    read_until(&mut client, "end-42");
    client
}

/// Ends the shell `client` is attached to, so no shell outlives its check.
fn end_shell(mut client: Client) {
    client.close().expect("ask the daemon to end the shell");
    let deadline = Instant::now() + BOUND;
    loop {
        assert!(
            Instant::now() < deadline,
            "waited {BOUND:?} for the shell to end"
        );
        match client.next_event() {
            Ok(Event::Exit(_)) => return,
            Ok(_) | Err(ClientError::NoReply { .. }) => {}
            Err(e) => panic!("waiting for the shell to end: {e}"),
        }
    }
}

/// The line that makes the shell write its variable and its folder to `out`, each on a line.
fn telling_line(out: &Path) -> Vec<u8> {
    format!(
        "printf '%s\\n' \"${VARIABLE}\" \"$(pwd -P)\" >> {}",
        out.display()
    )
    .into_bytes()
}

/// The red. It fails when the shell lacks the variable or the start folder, when no line or a
/// second line reaches it, or when the line is typed with no line end.
#[test]
fn the_new_shell_holds_the_word_and_the_folder_and_gets_the_line_once() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let folder = fs::canonicalize(dir.path()).expect("the folder's real path");
    let out = folder.join("told");
    let _daemon = Started::new(&socket);
    let line = telling_line(&out);

    let (outcome, _) = call(&socket, shell(SESSION, &folder), &line, CALL);
    assert_eq!(outcome, Outcome::Typed);
    says_nothing_secret(outcome, &line);

    let second = shell_has_run_what_it_got(&socket, SESSION);
    let told = fs::read_to_string(&out).expect("the shell wrote what it holds");
    assert_eq!(told, format!("{SECRET}\n{}\n", folder.display()));
    end_shell(second);
}

/// It fails when letting go ends the shell, when the session is not listed after the call, or
/// when a second client cannot attach and type.
#[test]
fn after_the_line_the_session_lives_is_listed_and_takes_a_second_client() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let folder = fs::canonicalize(dir.path()).expect("the folder's real path");
    let _daemon = Started::new(&socket);

    let (outcome, _) = call(&socket, shell(SESSION, &folder), b"true", CALL);
    assert_eq!(outcome, Outcome::Typed);

    let second = shell_has_run_what_it_got(&socket, SESSION);
    let listed = list(&socket, CALL).expect("list the sessions");
    let ours: Vec<_> = listed.iter().filter(|s| s.session == SESSION).collect();
    assert_eq!(ours.len(), 1, "{listed:#?}");
    assert_eq!(ours[0].exited, None, "the shell ended: {listed:#?}");
    end_shell(second);
}

/// It fails when a line is typed into a session that was already there, or when the call does
/// not say the session was there.
#[test]
fn a_session_already_there_is_told_and_gets_no_line() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let folder = fs::canonicalize(dir.path()).expect("the folder's real path");
    let out = folder.join("told");
    let _daemon = Started::new(&socket);
    let first = Client::open(&socket, &shell(SESSION, &folder), CALL).expect("open the first");
    assert!(first.attached().created);
    let line = telling_line(&out);

    let (outcome, _) = call(&socket, shell(SESSION, &folder), &line, CALL);
    assert_eq!(outcome, Outcome::Existing);
    says_nothing_secret(outcome, &line);

    let third = shell_has_run_what_it_got(&socket, SESSION);
    assert!(!out.exists(), "the first shell ran the line");
    end_shell(third);
}

/// Has the shell `client` is attached to print a mark, on that same connection, and gives what
/// the client read until the mark. A client taken over fails here.
fn still_holds(client: &mut Client) -> String {
    client
        .send(b"printf 'end-%s\\n' $((40+2))\r")
        .expect("the client still types");
    read_until(client, "end-42")
}

/// It fails when the call takes the session away from the client attached to it, or when that
/// client hears anything of the call.
#[test]
fn a_client_attached_to_a_session_already_there_keeps_it_and_hears_nothing() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let folder = fs::canonicalize(dir.path()).expect("the folder's real path");
    let out = folder.join("told");
    let _daemon = Started::new(&socket);
    let mut first = Client::open(&socket, &shell(SESSION, &folder), CALL).expect("open the first");
    assert!(first.attached().created);
    let line = telling_line(&out);

    let (outcome, _) = call(&socket, shell(SESSION, &folder), &line, CALL);
    assert_eq!(outcome, Outcome::Existing);

    let seen = still_holds(&mut first);
    assert!(
        !seen.contains("told"),
        "the call's line reached the first client: {seen:?}"
    );
    assert!(!out.exists(), "the shell ran the call's line");
    end_shell(first);
}

/// It fails when a daemon that cannot read the request that only creates is reported as
/// anything but unknown, when it takes a session from its client, or when it creates one.
#[test]
fn a_daemon_from_before_the_create_request_is_unknown_and_creates_or_takes_nothing() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let folder = fs::canonicalize(dir.path()).expect("the folder's real path");
    let _daemon = Started::with_fault(&socket, Some(hylla_sessions::daemon::NO_CREATE_FAULT));
    let mut first = Client::open(&socket, &shell(SESSION, &folder), CALL).expect("open the first");
    let line = b"true";

    for session in [SESSION, "agent-2"] {
        let (outcome, _) = call(&socket, shell(session, &folder), line, CALL);
        assert_eq!(outcome, Outcome::Unknown(Reason::Refused), "{session}");
        says_nothing_secret(outcome, line);
    }

    let listed = list(&socket, CALL).expect("list the sessions");
    let names: Vec<&str> = listed.iter().map(|s| s.session.as_str()).collect();
    assert_eq!(names, [SESSION], "{listed:#?}");
    still_holds(&mut first);
    end_shell(first);
}

/// It fails when a line that is not one plain line, or a zero bound, is sent to the daemon
/// instead of refused first.
#[test]
fn a_line_that_is_not_plain_or_a_zero_bound_is_refused_before_anything_is_sent() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let listener = UnixListener::bind(&socket).expect("bind a listener");
    let cases: [(&[u8], Duration, Reason); 10] = [
        (b"echo one\necho two", CALL, Reason::ManyLines),
        (b"echo one\r", CALL, Reason::ManyLines),
        (b"echo \x03", CALL, Reason::ControlByte),
        (b"echo\tone", CALL, Reason::ControlByte),
        (b"echo \x7f", CALL, Reason::ControlByte),
        (b"echo \x8d", CALL, Reason::ControlByte),
        (b"echo \x84", CALL, Reason::ControlByte),
        (b"echo \xc2\x85", CALL, Reason::ControlByte),
        (b"echo \xe2\x80\xa8", CALL, Reason::ControlByte),
        (b"echo typed", Duration::ZERO, Reason::NoTime),
    ];
    for (line, within, why) in cases {
        let (outcome, _) = call(&socket, shell(SESSION, dir.path()), line, within);
        assert_eq!(outcome, Outcome::NotCreated(why));
        says_nothing_secret(outcome, line);
    }
    listener
        .set_nonblocking(true)
        .expect("ask the listener without waiting");
    assert!(listener.accept().is_err(), "a refused call connected");
}

/// It fails when a missing daemon is reported as anything but "not created".
#[test]
fn no_daemon_at_the_socket_is_not_created() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let line = b"echo typed";

    let (outcome, _) = call(&socket, shell(SESSION, dir.path()), line, CALL);
    assert!(
        matches!(outcome, Outcome::NotCreated(Reason::NoDaemon(_))),
        "{outcome:?}"
    );
    says_nothing_secret(outcome, line);
}

/// One frame a stand-in read after the open request.
type Frame = (Tag, Vec<u8>);

/// A listener on `socket` that plays the daemon for one connection: it reads the hello and the
/// open request, then runs `script`. The receiver gets what the script returns.
fn stand_in<T: Send + 'static>(
    socket: &Path,
    script: impl FnOnce(UnixStream) -> T + Send + 'static,
) -> mpsc::Receiver<(T, bool)> {
    let listener = UnixListener::bind(socket).expect("bind the stand-in");
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept the call");
        stream
            .set_read_timeout(Some(BOUND))
            .expect("bound the stand-in's reads");
        for wanted in [Tag::Hello, Tag::Create] {
            match proto::read_frame(&mut stream) {
                Ok(Some((tag, _))) if tag == wanted => {}
                other => {
                    let got = other.map(|frame| frame.map(|(tag, _)| tag));
                    panic!("the stand-in wanted a {wanted:?} frame and got {got:?}")
                }
            }
        }
        let told = script(stream);
        // A connection that waits now is a second try of the call.
        listener
            .set_nonblocking(true)
            .expect("ask the listener without waiting");
        let again = listener.accept().is_ok();
        // The receiver is gone only when the test already failed.
        let _ = tx.send((told, again));
    });
    rx
}

/// What a stand-in's script returned, once the call has let go of its connection. It fails when
/// the call connected a second time before then.
fn recorded<T>(rx: &mpsc::Receiver<(T, bool)>) -> T {
    let (told, again) = rx
        .recv_timeout(BOUND * 2)
        .unwrap_or_else(|e| panic!("waited for the stand-in to see the connection end ({e})"));
    assert!(!again, "the call connected to the daemon a second time");
    told
}

/// Every frame the call sends until it closes the connection. A call that holds the connection
/// open for [`BOUND`] fails here.
fn frames_until_closed(stream: &mut UnixStream) -> Vec<Frame> {
    let mut frames = Vec::new();
    loop {
        match proto::read_frame(stream) {
            Ok(Some(frame)) => frames.push(frame),
            Ok(None) => return frames,
            Err(ProtoError::Io(e))
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                panic!("the call held its connection for {BOUND:?} after {frames:?}")
            }
            // A connection cut inside a frame has ended too.
            Err(_) => return frames,
        }
    }
}

/// The answer of a daemon that created the session, with an empty replay.
fn created_answer() -> Vec<u8> {
    attached_answer(true)
}

/// The answer of a daemon that attached the call, which says whether it `created` the session,
/// with an empty replay.
fn attached_answer(created: bool) -> Vec<u8> {
    let attached = Attached {
        pid: 1,
        created,
        truncated: false,
        replay_bytes: 0,
        cols: 80,
        rows: 24,
        offset: 0,
        resumed: false,
        sizes: Vec::new(),
        input_timeout_ms: None,
        space: None,
    };
    let mut answer = Vec::new();
    proto::write_json(&mut answer, Tag::Attached, &attached).expect("frame the answer");
    proto::write_frame(&mut answer, Tag::Replay, &[]).expect("frame the replay");
    answer
}

/// It fails when a daemon that never answers holds the call past its bound, when the call
/// writes a line with no answer, or when that is reported as anything but unknown.
#[test]
fn a_daemon_that_never_answers_is_unknown_within_the_bound_and_gets_no_line() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let seen = stand_in(&socket, |mut stream| frames_until_closed(&mut stream));
    let line = b"echo typed";

    let (outcome, took) = call(&socket, shell(SESSION, dir.path()), line, SHORT);
    assert_eq!(outcome, Outcome::Unknown(Reason::Unanswered));
    assert!(
        took >= SHORT && took < SHORT + LATE,
        "a call bounded by {SHORT:?} took {took:?}"
    );
    says_nothing_secret(outcome, line);
    let frames = recorded(&seen);
    assert!(
        frames.is_empty(),
        "frames after the open request: {frames:?}"
    );
}

/// It fails when a refusal is reported as anything but unknown, when a line follows it, or when
/// the daemon's words, which here hold the secret word and the line, reach the outcome's text.
#[test]
fn a_refusal_is_unknown_gets_no_line_and_its_words_are_not_repeated() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let line = b"echo typed";
    let seen = stand_in(&socket, move |mut stream| {
        let message = format!(
            "cannot start with {SECRET} and {}",
            String::from_utf8_lossy(line)
        );
        proto::write_json(&mut stream, Tag::Refused, &Refused { message }).expect("refuse");
        frames_until_closed(&mut stream)
    });

    let (outcome, _) = call(&socket, shell(SESSION, dir.path()), line, CALL);
    assert_eq!(outcome, Outcome::Unknown(Reason::Refused));
    says_nothing_secret(outcome, line);
    let frames = recorded(&seen);
    assert!(
        frames.is_empty(),
        "frames after the open request: {frames:?}"
    );
}

/// It fails when the line is written again after the daemon took the session away, or when a
/// line the daemon spoke against is reported as typed.
#[test]
fn a_line_the_daemon_speaks_against_is_unknown_and_is_written_once() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let line = b"echo typed";
    let seen = stand_in(&socket, |mut stream| {
        // One write, so the word against the line waits before the call can type.
        let mut answer = created_answer();
        proto::write_frame(&mut answer, Tag::TakenOver, &[]).expect("frame the take-over");
        stream.write_all(&answer).expect("answer the open");
        frames_until_closed(&mut stream)
    });

    let (outcome, _) = call(&socket, shell(SESSION, dir.path()), line, CALL);
    assert_eq!(outcome, Outcome::Unknown(Reason::TakenOver));
    says_nothing_secret(outcome, line);
    assert_eq!(
        recorded(&seen),
        vec![(Tag::Input, b"echo typed\r".to_vec())],
        "frames after the open request"
    );
}

/// It fails when a daemon that answers a create by attaching the call to a session it did not
/// create gets the line, or when that is reported as anything but unknown for that reason.
#[test]
fn a_create_answered_by_an_attach_to_a_session_already_there_is_unknown_and_gets_no_line() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let seen = stand_in(&socket, |mut stream| {
        stream
            .write_all(&attached_answer(false))
            .expect("answer the open");
        frames_until_closed(&mut stream)
    });
    let line = b"echo typed";

    let (outcome, _) = call(&socket, shell(SESSION, dir.path()), line, CALL);
    assert_eq!(outcome, Outcome::Unknown(Reason::AttachedExisting));
    says_nothing_secret(outcome, line);
    let frames = recorded(&seen);
    assert!(
        frames.is_empty(),
        "frames after the open request: {frames:?}"
    );
}

/// It fails when the daemon closing the connection before it answered is reported as anything
/// but unknown, or when the call connects again.
#[test]
fn a_daemon_gone_before_its_answer_is_unknown() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let seen = stand_in(&socket, drop::<UnixStream>);
    let line = b"echo typed";

    let (outcome, _) = call(&socket, shell(SESSION, dir.path()), line, CALL);
    assert_eq!(outcome, Outcome::Unknown(Reason::DaemonGone));
    says_nothing_secret(outcome, line);
    recorded(&seen);
}

/// It fails when a shell that ended at once is reported as typed, or when the line is written
/// more than once.
#[test]
fn a_shell_that_ends_at_once_is_unknown_and_is_written_once() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let line = b"echo typed";
    let seen = stand_in(&socket, |mut stream| {
        // One write, so the exit waits before the call can type.
        let mut answer = created_answer();
        let exit = Exited {
            code: Some(0),
            signal: None,
        };
        proto::write_json(&mut answer, Tag::Exit, &exit).expect("frame the exit");
        stream.write_all(&answer).expect("answer the open");
        frames_until_closed(&mut stream)
    });

    let (outcome, _) = call(&socket, shell(SESSION, dir.path()), line, CALL);
    assert_eq!(outcome, Outcome::Unknown(Reason::ShellEnded));
    says_nothing_secret(outcome, line);
    assert_eq!(
        recorded(&seen),
        vec![(Tag::Input, b"echo typed\r".to_vec())],
        "frames after the open request"
    );
}

/// It fails when a failed write of the line is reported as typed or as anything but a write
/// that failed, or when the line is written again on a new connection. The line is far longer
/// than a socket holds, so its write is still under way when the stand-in reads its start and
/// leaves; the write then fails.
#[test]
fn a_line_whose_write_fails_is_unknown_and_is_not_written_again() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let line = vec![b'x'; 4 * 1024 * 1024];
    let (returned, go) = mpsc::channel::<()>();
    let seen = stand_in(&socket, move |mut stream| {
        stream
            .write_all(&created_answer())
            .expect("answer the open");
        let mut head = [0_u8; 5];
        stream
            .read_exact(&mut head)
            .expect("read the input frame's header");
        let mut start = vec![0_u8; 64 * 1024];
        stream
            .read_exact(&mut start)
            .expect("read the start of the line");
        // Leaving cuts the write in its middle.
        drop(stream);
        // A second try of the call would connect before the call returns.
        go.recv_timeout(BOUND)
            .expect("the call returned and the test said so");
        head
    });

    let (outcome, _) = call(&socket, shell(SESSION, dir.path()), &line, CALL);
    assert_eq!(outcome, Outcome::Unknown(Reason::LineNotWritten));
    says_nothing_secret(outcome, &line);
    returned
        .send(())
        .expect("tell the stand-in the call returned");

    let head = recorded(&seen);
    assert_eq!(head[0], Tag::Input as u8, "the first frame is not input");
    let declared = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
    assert_eq!(
        declared,
        line.len() + 1,
        "the input frame is not the line and its end"
    );
}
