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
use hylla_sessions::proto::{self, InputStalled, Mismatch, ProtoError, Refused, Tag};
use hylla_sessions::{
    Attached, Client, ClientError, Config, Daemon, Event, Exited, Listed, Open, Watch, list, watch,
};

/// The failure bound of every wait. A passing test never waits this long.
const BOUND: Duration = Duration::from_secs(10);
/// The bound a call gets where the daemon is expected to answer.
const CALL: Duration = Duration::from_secs(5);
/// The bound a call gets where the test waits for it to run out.
const SHORT: Duration = Duration::from_millis(300);
/// How late past its bound a call may return. A call that waits out a fixed timeout of its own
/// instead of the bound returns later than this.
const LATE: Duration = Duration::from_millis(1500);
/// How early before its bound a call that waited the bound out may return. The call's wait for
/// the daemon counts whole milliseconds and drops the rest, so it can end up to one millisecond
/// before the bound. A call that returned for another reason returns far earlier than this.
const EARLY: Duration = Duration::from_millis(20);

/// Fails the test unless a call bounded by [`SHORT`] that took `took` waited its bound out and
/// returned soon after it.
#[track_caller]
fn waited_the_bound_out(took: Duration) {
    assert!(
        took + EARLY >= SHORT && took < SHORT + LATE,
        "a call bounded by {SHORT:?} took {took:?}"
    );
}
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
/// The space a session made for an agent belongs to.
const SPACE: &str = "space-7";
/// The terminal type a launch tells its shell.
const LAUNCH_TERM: &str = "xterm-256color";
/// How long a stand-in listens, after it answered the open, to hear that the call types nothing
/// before the shell's first output. A call that typed at once is heard far sooner.
const QUIET: Duration = Duration::from_millis(200);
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
        requested_space: None,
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

/// No text `outcome` gives holds the secret word or the line. A line of only spaces is in any
/// text with a space, so it is not looked for.
fn says_nothing_secret(outcome: Outcome, line: &[u8]) {
    let blank = line.iter().all(|byte| *byte == b' ');
    let line = String::from_utf8_lossy(line);
    let mut texts = vec![
        format!("{outcome:?}"),
        format!("{outcome:#?}"),
        outcome.to_string(),
    ];
    if let Outcome::NotTried(why)
    | Outcome::NotCreated(why)
    | Outcome::NotTyped(why)
    | Outcome::Unknown(why) = outcome
    {
        texts.extend([format!("{why:?}"), why.to_string()]);
    }
    for text in texts {
        assert!(!text.contains(SECRET), "the secret word is in {text:?}");
        assert!(
            blank || !text.contains(line.as_ref()),
            "the line is in {text:?}"
        );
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

/// What `session` has shown so far, as the daemon replays it to a new client, for a failure's
/// message: a line the call did not prove shows there as the terminal showed it. The shells
/// here never print their environment, so it holds no secret word.
fn shown_so_far(socket: &Path, session: &str) -> String {
    match Client::attach(socket, session, CALL) {
        Ok(client) => format!("{:?}", String::from_utf8_lossy(client.replay())),
        Err(e) => format!("nothing: a client could not attach to {session} ({e})"),
    }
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

/// `shell`, made for [`SPACE`], as the start of an agent makes its terminal.
fn in_space(session: &str, folder: &Path) -> Open {
    Open {
        space: Some(SPACE.into()),
        ..shell(session, folder)
    }
}

/// The next session `watching` hears of, which must come within the bound.
fn news(watching: &mut Watch) -> Listed {
    match watching.next_opened(BOUND) {
        Ok(Some(news)) => news,
        other => panic!("waited {BOUND:?} for news of a session: {other:?}"),
    }
}

/// It fails when a session made for a space stays hidden once the call is typed, because the
/// call never let go of it, or when it shows without its space. A watcher there before the call
/// hears of it once the call has returned, and the listing then shows it. That the session stays
/// hidden while the call still holds it is the daemon's rule, which the sessions crate's watch
/// tests prove: a call returns only once it let go, so this check cannot see inside that time.
#[test]
fn a_session_made_for_a_space_is_visible_once_the_call_is_typed() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let folder = fs::canonicalize(dir.path()).expect("the folder's real path");
    let _daemon = Started::new(&socket);
    let mut watching = watch(&socket, CALL).expect("watch the daemon");

    let (outcome, _) = call(&socket, in_space(SESSION, &folder), b"true", CALL);
    assert_eq!(outcome, Outcome::Typed);

    let heard = news(&mut watching);
    assert_eq!(
        (heard.session.as_str(), heard.space.as_deref()),
        (SESSION, Some(SPACE))
    );
    let listed = list(&socket, CALL).expect("list the sessions");
    let ours: Vec<_> = listed.iter().filter(|s| s.session == SESSION).collect();
    assert_eq!(ours.len(), 1, "{listed:#?}");
    assert_eq!(ours[0].space.as_deref(), Some(SPACE), "{listed:#?}");
    let second = shell_has_run_what_it_got(&socket, SESSION);
    end_shell(second);
}

/// It fails when a call that ends unknown after the daemon created its session leaves that
/// session hidden, where a person could never see or dismiss it, or when the line reaches it.
/// Under its test fault the daemon, once it has created the session, waits for a handover that
/// never comes, for longer than the call's bound, so the call ends unanswered with the session
/// made. The call's bound ends before any answer, so this drops the connection inside the
/// create and never reaches the call's own let-go after an answer; reaching that against a real
/// daemon needs an answer inside the bound that the caller has already given up on, which no
/// fault of the daemon makes. The other unknown ends that follow a created session (the line's
/// write failed, the connection was lost, the shell ended, the line was dropped or not shown in
/// time) are reached
/// only by stand-ins here, which keep no listing; each of them closes its connection as this one
/// does. A release build reads no test fault.
#[cfg(debug_assertions)]
#[test]
fn a_session_made_for_a_space_is_visible_after_a_call_that_ends_unanswered() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let folder = fs::canonicalize(dir.path()).expect("the folder's real path");
    let out = folder.join("told");
    let fault = hylla_sessions::daemon::OPEN_WAITS_FOR_HANDOVER_FAULT;
    let _daemon = Started::with_fault(&socket, Some(fault));
    let mut watching = watch(&socket, CALL).expect("watch the daemon");
    let line = telling_line(&out);

    let (outcome, _) = call(&socket, in_space(SESSION, &folder), &line, SHORT);
    assert_eq!(outcome, Outcome::Unknown(Reason::Unanswered));
    says_nothing_secret(outcome, &line);

    let heard = news(&mut watching);
    assert_eq!(
        (heard.session.as_str(), heard.space.as_deref()),
        (SESSION, Some(SPACE))
    );
    let listed = list(&socket, CALL).expect("list the sessions");
    let ours: Vec<_> = listed.iter().filter(|s| s.session == SESSION).collect();
    assert_eq!(ours.len(), 1, "{listed:#?}");
    assert_eq!(ours[0].space.as_deref(), Some(SPACE), "{listed:#?}");
    let second = shell_has_run_what_it_got(&socket, SESSION);
    assert!(!out.exists(), "the shell ran the call's line");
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

/// It fails when a line that is not one plain line, a line with no character but spaces, or a
/// zero bound is sent to the daemon instead of refused first, or when such a refusal is told as
/// anything but not tried, which a caller could read as "no daemon".
#[test]
fn a_line_that_is_not_plain_or_a_zero_bound_is_refused_before_anything_is_sent() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let listener = UnixListener::bind(&socket).expect("bind a listener");
    let cases: [(&[u8], Duration, Reason); 13] = [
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
        (b"", CALL, Reason::Blank),
        (b"   ", CALL, Reason::Blank),
        (b"", Duration::ZERO, Reason::NoTime),
    ];
    for (line, within, why) in cases {
        let (outcome, _) = call(&socket, shell(SESSION, dir.path()), line, within);
        assert_eq!(outcome, Outcome::NotTried(why));
        says_nothing_secret(outcome, line);
    }
    listener
        .set_nonblocking(true)
        .expect("ask the listener without waiting");
    assert!(listener.accept().is_err(), "a refused call connected");
}

/// It fails when a start folder that is missing, so that the daemon cannot start the shell, is
/// reported as anything but not created, or when the daemon holds a session of that name after.
#[test]
fn a_start_folder_that_is_missing_is_not_created_and_leaves_no_session() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let folder = fs::canonicalize(dir.path()).expect("the folder's real path");
    let _daemon = Started::new(&socket);
    let line = b"true";

    let open = shell(SESSION, &folder.join("missing"));
    let (outcome, _) = call(&socket, open, line, CALL);
    assert_eq!(outcome, Outcome::NotCreated(Reason::TerminalNotStarted));
    says_nothing_secret(outcome, line);
    let listed = list(&socket, CALL).expect("list the sessions");
    assert!(listed.iter().all(|s| s.session != SESSION), "{listed:#?}");
    match Client::attach(&socket, SESSION, CALL) {
        Err(ClientError::NoSession(_)) => {}
        Err(e) => panic!("attaching to {SESSION}: {e}"),
        Ok(_) => panic!("the daemon holds a session {SESSION}"),
    }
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

/// [`created_answer`], then the new shell's first output, its prompt, so the call types.
fn prompted_answer() -> Vec<u8> {
    let mut answer = created_answer();
    proto::write_frame(&mut answer, Tag::Output, b"$ ").expect("frame the prompt");
    answer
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
    waited_the_bound_out(took);
    says_nothing_secret(outcome, line);
    let frames = recorded(&seen);
    assert!(
        frames.is_empty(),
        "frames after the open request: {frames:?}"
    );
}

/// It fails when a refusal whose words do not say the terminal could not start is reported as
/// anything but unknown, when a line follows it, or when the daemon's words, which here hold the
/// secret word and the line, reach the outcome's text.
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

/// The daemon's own words for refusals that do not say the terminal could not start, copied from
/// it: while it moves to a newer version, which it can say after it made the session; for a
/// session whose maker has not let go of it; and when it cannot start a connection's thread.
const OTHER_DAEMON_REFUSALS: [&str; 3] = [
    "the terminal service is moving to a newer version; try again in a moment",
    "this terminal is not ready yet: its maker has not let go of it; try again once it is listed",
    "the session daemon cannot start a thread for this connection: x",
];

/// It fails when one of the daemon's own refusals that does not say the terminal could not
/// start is reported as anything but unknown, or when a line follows it. Words that match too
/// widely would take back the launch of a terminal that may exist.
#[test]
fn the_daemon_s_other_refusals_are_unknown_and_get_no_line() {
    for words in OTHER_DAEMON_REFUSALS {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let seen = stand_in(&socket, move |mut stream| {
            let message = words.to_owned();
            proto::write_json(&mut stream, Tag::Refused, &Refused { message }).expect("refuse");
            frames_until_closed(&mut stream)
        });

        let (outcome, _) = call(&socket, shell(SESSION, dir.path()), b"echo typed", CALL);
        assert_eq!(outcome, Outcome::Unknown(Reason::Refused), "{words}");
        let frames = recorded(&seen);
        assert!(
            frames.is_empty(),
            "{words}: frames after the open: {frames:?}"
        );
    }
}

/// It fails when a refusal that says the terminal could not start is reported as anything but
/// not created, when a line follows it, or when the daemon's words, which here hold the secret
/// word and the line, reach the outcome's text.
#[test]
fn a_refusal_that_says_the_terminal_could_not_start_is_not_created_and_gets_no_line() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let line = b"echo typed";
    let seen = stand_in(&socket, move |mut stream| {
        let message = format!(
            "cannot start [\"{SECRET}\"]: {}",
            String::from_utf8_lossy(line)
        );
        proto::write_json(&mut stream, Tag::Refused, &Refused { message }).expect("refuse");
        frames_until_closed(&mut stream)
    });

    let (outcome, _) = call(&socket, shell(SESSION, dir.path()), line, CALL);
    assert_eq!(outcome, Outcome::NotCreated(Reason::TerminalNotStarted));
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
        // One write, so the word against the line waits before the call's line is read.
        let mut answer = prompted_answer();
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

/// It fails when a shell that ended at once after its prompt is reported as typed, or when the
/// line is written more than once.
#[test]
fn a_shell_that_ends_at_once_is_unknown_and_is_written_once() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let line = b"echo typed";
    let seen = stand_in(&socket, |mut stream| {
        // One write, so the exit waits before the call's line is read.
        let mut answer = prompted_answer();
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

/// The answer of a daemon that created the session, whose replay holds `replay`: what the shell
/// printed before the call was attached.
fn replayed_answer(replay: &[u8]) -> Vec<u8> {
    let attached = Attached {
        pid: 1,
        created: true,
        truncated: false,
        replay_bytes: replay.len() as u64,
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
    proto::write_frame(&mut answer, Tag::Replay, replay).expect("frame the replay");
    answer
}

/// Fails the test when the call writes anything on `stream` within [`QUIET`].
fn nothing_written_yet(stream: &mut UnixStream, case: &str) {
    stream
        .set_read_timeout(Some(QUIET))
        .expect("listen for a while");
    match proto::read_frame(stream) {
        Err(ProtoError::Io(e))
            if matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            ) => {}
        other => panic!("{case}: the call wrote before the shell showed anything: {other:?}"),
    }
    stream
        .set_read_timeout(Some(BOUND))
        .expect("bound the stand-in's reads");
}

/// It fails when the call types before the new shell has shown output, or does not type once it
/// has: output the daemon's answer replays, output that comes late but inside the bound, and
/// output that comes in pieces after an empty frame. The stand-in shows the line back once it
/// has read it, after the rest of the shell's output.
#[test]
fn the_line_is_typed_only_after_the_shell_s_first_output() {
    #[derive(Clone, Copy)]
    struct Case {
        name: &'static str,
        replay: &'static [u8],
        late: bool,
        pieces: &'static [&'static [u8]],
        after: &'static [u8],
    }
    let cases = [
        Case {
            name: "in the replay",
            replay: b"$ ",
            late: false,
            pieces: &[],
            after: b"",
        },
        Case {
            name: "late, inside the bound",
            replay: b"",
            late: true,
            pieces: &[b"welcome
$ "],
            after: b"",
        },
        Case {
            name: "in pieces after an empty frame",
            replay: b"",
            late: true,
            pieces: &[b"", b"$"],
            after: b" ",
        },
    ];
    let line = b"echo typed";
    for case in cases {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let seen = stand_in(&socket, move |mut stream| {
            stream
                .write_all(&replayed_answer(case.replay))
                .expect("answer the open");
            if case.late {
                nothing_written_yet(&mut stream, case.name);
            }
            for piece in case.pieces {
                proto::write_frame(&mut stream, Tag::Output, piece).expect("show a piece");
            }
            let input = proto::read_frame(&mut stream).expect("read the line");
            let mut shown = case.after.to_vec();
            shown.extend_from_slice(b"echo typed\r\n");
            proto::write_frame(&mut stream, Tag::Output, &shown).expect("show the line");
            (input, frames_until_closed(&mut stream))
        });

        let (outcome, _) = call(&socket, shell(SESSION, dir.path()), line, CALL);
        assert_eq!(outcome, Outcome::Typed, "{}", case.name);
        let (input, rest) = recorded(&seen);
        assert_eq!(
            input,
            Some((Tag::Input, b"echo typed\r".to_vec())),
            "{}",
            case.name
        );
        assert!(
            rest.is_empty(),
            "{}: frames after the line: {rest:?}",
            case.name
        );
    }
}

/// It fails when a shell that shows nothing within the bound gets the line, when the call
/// outruns its bound or tells it as anything but not typed for that reason, or when the call
/// does not ask the daemon to close that terminal on its own connection.
#[test]
fn a_shell_that_shows_nothing_gets_no_line_and_its_terminal_is_closed() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let seen = stand_in(&socket, |mut stream| {
        stream
            .write_all(&created_answer())
            .expect("answer the open");
        frames_until_closed(&mut stream)
    });
    let line = b"echo typed";

    let (outcome, took) = call(&socket, shell(SESSION, dir.path()), line, SHORT);
    assert_eq!(outcome, Outcome::NotTyped(Reason::ShellSilent));
    waited_the_bound_out(took);
    says_nothing_secret(outcome, line);
    assert_eq!(
        recorded(&seen),
        vec![(Tag::Close, Vec::new())],
        "frames after the open request"
    );
}

/// It fails when a shell that ends before it shows anything gets the line, or is told as
/// anything but not typed because the shell ended.
#[test]
fn a_shell_that_ends_before_it_shows_anything_gets_no_line() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let seen = stand_in(&socket, |mut stream| {
        let mut answer = created_answer();
        let exit = Exited {
            code: Some(1),
            signal: None,
        };
        proto::write_json(&mut answer, Tag::Exit, &exit).expect("frame the exit");
        stream.write_all(&answer).expect("answer the open");
        frames_until_closed(&mut stream)
    });
    let line = b"echo typed";

    let (outcome, _) = call(&socket, shell(SESSION, dir.path()), line, CALL);
    assert_eq!(outcome, Outcome::NotTyped(Reason::ShellEnded));
    says_nothing_secret(outcome, line);
    let frames = recorded(&seen);
    assert!(
        frames.is_empty(),
        "frames after the open request: {frames:?}"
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
            .write_all(&prompted_answer())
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

/// It fails when a bound that ends after the line's write began is told as anything but
/// unfinished, when the call outruns its bound, or when the line is written a second time on the
/// connection or on a new one. The stand-in takes the line and never shows it back.
#[test]
fn a_bound_that_ends_after_the_line_was_written_is_unfinished_and_nothing_is_written_again() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let line = b"echo typed";
    let seen = stand_in(&socket, |mut stream| {
        stream
            .write_all(&prompted_answer())
            .expect("answer the open");
        frames_until_closed(&mut stream)
    });

    let (outcome, took) = call(&socket, shell(SESSION, dir.path()), line, SHORT);
    assert_eq!(outcome, Outcome::Unknown(Reason::Unfinished));
    waited_the_bound_out(took);
    says_nothing_secret(outcome, line);
    assert_eq!(
        recorded(&seen),
        vec![(Tag::Input, b"echo typed\r".to_vec())],
        "frames after the open request"
    );
}

/// It fails when output that holds the line's bytes in order, but with other bytes between them,
/// proves the line. The stand-in shows that output after it took the line.
#[test]
fn the_line_s_bytes_with_others_between_them_do_not_prove_it() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let line = b"echo typed";
    let seen = stand_in(&socket, |mut stream| {
        stream
            .write_all(&prompted_answer())
            .expect("answer the open");
        let input = proto::read_frame(&mut stream).expect("read the line");
        proto::write_frame(&mut stream, Tag::Output, b"$ e-c-h-o- -t-y-p-e-d\r\n")
            .expect("show the line with bytes between");
        (input, frames_until_closed(&mut stream))
    });

    let (outcome, _) = call(&socket, shell(SESSION, dir.path()), line, SHORT);
    assert_eq!(outcome, Outcome::Unknown(Reason::Unfinished));
    let (input, rest) = recorded(&seen);
    assert_eq!(input, Some((Tag::Input, b"echo typed\r".to_vec())));
    assert!(rest.is_empty(), "frames after the line: {rest:?}");
}

/// It fails when the line's end shown as one run, split across two frames, does not prove the
/// line, or when the call writes more than the line.
#[test]
fn the_line_s_end_in_one_run_across_frames_proves_it() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let line = b"echo typed";
    let seen = stand_in(&socket, |mut stream| {
        stream
            .write_all(&prompted_answer())
            .expect("answer the open");
        let input = proto::read_frame(&mut stream).expect("read the line");
        for part in [&b"$ echo t"[..], &b"yped\r\n"[..]] {
            proto::write_frame(&mut stream, Tag::Output, part).expect("show the line");
        }
        (input, frames_until_closed(&mut stream))
    });

    let (outcome, _) = call(&socket, shell(SESSION, dir.path()), line, CALL);
    assert_eq!(outcome, Outcome::Typed);
    let (input, rest) = recorded(&seen);
    assert_eq!(input, Some((Tag::Input, b"echo typed\r".to_vec())));
    assert!(rest.is_empty(), "frames after the line: {rest:?}");
}

/// It fails when colour, a window title or a carriage return that the terminal puts inside the
/// line's end keeps the line from being proven. The stand-in shows the line as a shell that
/// colours what is typed does.
#[test]
fn the_line_s_end_shown_in_colour_proves_it() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let line = b"echo typed";
    let seen = stand_in(&socket, |mut stream| {
        stream
            .write_all(&prompted_answer())
            .expect("answer the open");
        let input = proto::read_frame(&mut stream).expect("read the line");
        let shown = b"$ \x1b[31me\x1b[0mcho ty\x1b]0;title\x07ped\x1b[K\r\n";
        proto::write_frame(&mut stream, Tag::Output, shown).expect("show the line in colour");
        (input, frames_until_closed(&mut stream))
    });

    let (outcome, _) = call(&socket, shell(SESSION, dir.path()), line, CALL);
    assert_eq!(outcome, Outcome::Typed);
    let (input, rest) = recorded(&seen);
    assert_eq!(input, Some((Tag::Input, b"echo typed\r".to_vec())));
    assert!(rest.is_empty(), "frames after the line: {rest:?}");
}

/// It fails when a long line that the terminal wraps inside its last bytes is not proven, or
/// when the call writes more than the line. The stand-in shows the line as a line editor does
/// at the terminal's right edge: a space, a carriage return and an erase to the end of the line
/// inside the line's end, and the rest of the line in a frame of its own.
#[test]
fn a_long_line_wrapped_inside_its_end_proves_it() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let mut line = b"echo ".to_vec();
    line.extend((0..195).map(|at| b'a' + at % 26));
    let shown = line.clone();
    let seen = stand_in(&socket, move |mut stream| {
        stream
            .write_all(&prompted_answer())
            .expect("answer the open");
        let input = proto::read_frame(&mut stream).expect("read the line");
        let mut head = b"$ ".to_vec();
        head.extend_from_slice(&shown[..190]);
        head.extend_from_slice(b" \r\x1b[K");
        let mut tail = shown[190..].to_vec();
        tail.extend_from_slice(b"\r\n");
        for part in [head, tail] {
            proto::write_frame(&mut stream, Tag::Output, &part).expect("show the wrapped line");
        }
        (input, frames_until_closed(&mut stream))
    });

    let (outcome, _) = call(&socket, shell(SESSION, dir.path()), &line, CALL);
    assert_eq!(outcome, Outcome::Typed);
    let mut typed = line;
    typed.push(b'\r');
    let (input, rest) = recorded(&seen);
    assert_eq!(input, Some((Tag::Input, typed)));
    assert!(rest.is_empty(), "frames after the line: {rest:?}");
}

/// The outcome of a call whose stand-in shows `line` back with a wrap of a space, a carriage
/// return and an erase to the end of the line after each of its first `ats` bytes, on a
/// terminal `cols` columns wide, with the call bounded by `within`. It fails when the call
/// writes more than the line.
fn shown_wrapped_at(line: &[u8], ats: &'static [usize], cols: u16, within: Duration) -> Outcome {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let shown = line.to_vec();
    let seen = stand_in(&socket, move |mut stream| {
        stream
            .write_all(&prompted_answer())
            .expect("answer the open");
        let input = proto::read_frame(&mut stream).expect("read the line");
        let mut out = b"$ ".to_vec();
        let mut from = 0;
        for &at in ats {
            out.extend_from_slice(&shown[from..at]);
            out.extend_from_slice(b" \r\x1b[K");
            from = at;
        }
        out.extend_from_slice(&shown[from..]);
        out.extend_from_slice(b"\r\n");
        proto::write_frame(&mut stream, Tag::Output, &out).expect("show the wrapped line");
        (input, frames_until_closed(&mut stream))
    });

    let mut open = shell(SESSION, dir.path());
    open.cols = cols;
    let (outcome, _) = call(&socket, open, line, within);
    let mut typed = line.to_vec();
    typed.push(b'\r');
    let (input, rest) = recorded(&seen);
    assert_eq!(input, Some((Tag::Input, typed)));
    assert!(rest.is_empty(), "frames after the line: {rest:?}");
    outcome
}

/// It fails when the width the open asks for does not reach the proof: two wraps 14 bytes apart
/// inside a long line's end must prove it on a terminal 14 columns wide, which can wrap twice
/// there, and must not on one 80 columns wide, which can wrap only once.
#[test]
fn two_wraps_in_the_line_s_end_prove_it_only_on_a_narrow_terminal() {
    let mut line = b"echo ".to_vec();
    line.extend((0..195).map(|at| b'a' + at % 26));
    assert_eq!(
        shown_wrapped_at(&line, &[185, 199], 14, CALL),
        Outcome::Typed
    );
    assert_eq!(
        shown_wrapped_at(&line, &[185, 199], 80, SHORT),
        Outcome::Unknown(Reason::Unfinished)
    );
}

/// It fails when start-up text that shows the line's bytes each on a line of its own proves the
/// line. The stand-in shows that text after it took the line `true`, and nothing after.
#[test]
fn the_line_s_bytes_each_on_its_own_line_do_not_prove_it() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let line = b"true";
    let seen = stand_in(&socket, |mut stream| {
        stream
            .write_all(&prompted_answer())
            .expect("answer the open");
        let input = proto::read_frame(&mut stream).expect("read the line");
        proto::write_frame(&mut stream, Tag::Output, b"t\r\nr\r\nu\r\ne\r\n")
            .expect("show the line's bytes on lines of their own");
        (input, frames_until_closed(&mut stream))
    });

    let (outcome, _) = call(&socket, shell(SESSION, dir.path()), line, SHORT);
    assert_eq!(outcome, Outcome::Unknown(Reason::Unfinished));
    let (input, rest) = recorded(&seen);
    assert_eq!(input, Some((Tag::Input, b"true\r".to_vec())));
    assert!(rest.is_empty(), "frames after the line: {rest:?}");
}

/// It fails when a prompt that holds a short line's bytes, shown before the daemon read the
/// line, proves the line. The stand-in shows the prompt `$ ` before it reads the line `$`,
/// and shows nothing after.
#[test]
fn a_prompt_that_holds_a_short_line_does_not_prove_it() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let line = b"$";
    let seen = stand_in(&socket, |mut stream| {
        let mut answer = created_answer();
        proto::write_frame(&mut answer, Tag::Output, b"$ ").expect("frame the prompt");
        stream.write_all(&answer).expect("answer the open");
        let input = proto::read_frame(&mut stream).expect("read the line");
        (input, frames_until_closed(&mut stream))
    });

    let (outcome, _) = call(&socket, shell(SESSION, dir.path()), line, SHORT);
    assert_eq!(outcome, Outcome::Unknown(Reason::Unfinished));
    let (input, rest) = recorded(&seen);
    assert_eq!(input, Some((Tag::Input, b"$\r".to_vec())));
    assert!(rest.is_empty(), "frames after the line: {rest:?}");
}

/// It fails when the caller does not end the connection at its bound while the talking thread
/// is stuck inside a frame, which holds that thread and the connection until the daemon closes
/// it. The stand-in takes the line, then sends a frame's header and none of its body.
#[test]
fn a_bound_that_ends_inside_a_frame_is_unfinished_and_the_caller_ends_the_connection() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let line = b"echo typed";
    let seen = stand_in(&socket, |mut stream| {
        stream
            .write_all(&prompted_answer())
            .expect("answer the open");
        let input = proto::read_frame(&mut stream).expect("read the line");
        let header = [Tag::Output as u8, 0, 0, 0, 16];
        stream.write_all(&header).expect("begin a frame");
        (input, frames_until_closed(&mut stream))
    });

    let (outcome, took) = call(&socket, shell(SESSION, dir.path()), line, SHORT);
    assert_eq!(outcome, Outcome::Unknown(Reason::Unfinished));
    waited_the_bound_out(took);
    let (input, rest) = recorded(&seen);
    assert_eq!(input, Some((Tag::Input, b"echo typed\r".to_vec())));
    assert!(rest.is_empty(), "frames after the line: {rest:?}");
}

/// It fails when a daemon of another protocol is told as anything but unknown for that reason,
/// or when the call writes anything after the open request.
#[test]
fn a_daemon_of_another_protocol_is_unknown_and_gets_no_line() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let seen = stand_in(&socket, |mut stream| {
        let theirs = Mismatch {
            protocol: proto::PROTOCOL + 1,
            pid: 1,
        };
        proto::write_json(&mut stream, Tag::Mismatch, &theirs).expect("say the protocol");
        frames_until_closed(&mut stream)
    });
    let line = b"echo typed";

    let (outcome, _) = call(&socket, shell(SESSION, dir.path()), line, CALL);
    assert_eq!(outcome, Outcome::Unknown(Reason::ProtocolMismatch));
    says_nothing_secret(outcome, line);
    let frames = recorded(&seen);
    assert!(
        frames.is_empty(),
        "frames after the open request: {frames:?}"
    );
}

/// It fails when an answer to the open that the call cannot read is told as anything but an
/// open that failed, when a line follows it, or when the answer's bytes, which here hold the
/// secret word, reach the outcome's text.
#[test]
fn an_answer_the_call_cannot_read_is_unknown_and_gets_no_line() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let seen = stand_in(&socket, |mut stream| {
        proto::write_frame(&mut stream, Tag::Output, SECRET.as_bytes()).expect("answer wrongly");
        frames_until_closed(&mut stream)
    });
    let line = b"echo typed";

    let (outcome, _) = call(&socket, shell(SESSION, dir.path()), line, CALL);
    assert_eq!(outcome, Outcome::Unknown(Reason::OpenFailed));
    says_nothing_secret(outcome, line);
    let frames = recorded(&seen);
    assert!(
        frames.is_empty(),
        "frames after the open request: {frames:?}"
    );
}

/// It fails when a connection that ends after the line was written is told as typed or as
/// anything but unchecked, or when the call connects again to write the line a second time.
#[test]
fn a_connection_lost_after_the_line_is_unchecked_and_the_line_is_not_written_again() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let line = b"echo typed";
    let seen = stand_in(&socket, |mut stream| {
        stream
            .write_all(&prompted_answer())
            .expect("answer the open");
        // Leaving once the line is read ends the connection before the line is shown.
        proto::read_frame(&mut stream).expect("read the line")
    });

    let (outcome, _) = call(&socket, shell(SESSION, dir.path()), line, CALL);
    assert_eq!(outcome, Outcome::Unknown(Reason::Unchecked));
    says_nothing_secret(outcome, line);
    assert_eq!(
        recorded(&seen),
        Some((Tag::Input, b"echo typed\r".to_vec()))
    );
}

/// It fails when a line the daemon says the shell never took is told as typed or as anything but
/// dropped, or when the line is written again. The client attaches again by itself after such a
/// word, as the sessions client does for every caller; the stand-in reads that attach and leaves,
/// and the test checks that it carries no line and that no third connection follows.
#[test]
fn a_line_the_shell_never_took_is_dropped_and_not_written_again() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let listener = UnixListener::bind(&socket).expect("bind the stand-in");
    let line = b"echo typed";
    let (returned, go) = mpsc::channel::<()>();
    let (tx, seen) = mpsc::channel();
    thread::spawn(move || {
        let (mut first, _) = listener.accept().expect("accept the call");
        first
            .set_read_timeout(Some(BOUND))
            .expect("bound the stand-in's reads");
        for wanted in [Tag::Hello, Tag::Create] {
            let frame = proto::read_frame(&mut first).expect("read a frame");
            assert_eq!(frame.map(|(tag, _)| tag), Some(wanted));
        }
        first
            .write_all(&prompted_answer())
            .expect("answer the open");
        let input = proto::read_frame(&mut first).expect("read the line");
        let stalled = InputStalled {
            undelivered: 11,
            waited_ms: 10,
        };
        proto::write_json(&mut first, Tag::InputStalled, &stalled).expect("say the line stalled");
        // The client ends its side before it attaches again.
        let after = frames_until_closed(&mut first);
        drop(first);
        let (mut second, _) = listener.accept().expect("accept the attach again");
        second
            .set_read_timeout(Some(BOUND))
            .expect("bound the stand-in's reads");
        let mut again = Vec::new();
        for _ in 0..2 {
            let frame = proto::read_frame(&mut second).expect("read a frame of the attach");
            again.extend(frame.map(|(tag, _)| tag));
        }
        // Leaving fails the attach again.
        drop(second);
        go.recv_timeout(BOUND)
            .expect("the call returned and the test said so");
        listener
            .set_nonblocking(true)
            .expect("ask the listener without waiting");
        let third = listener.accept().is_ok();
        // The receiver is gone only when the test already failed.
        let _ = tx.send((input, after, again, third));
    });

    let (outcome, _) = call(&socket, shell(SESSION, dir.path()), line, CALL);
    assert_eq!(outcome, Outcome::Unknown(Reason::LineDropped));
    says_nothing_secret(outcome, line);
    returned
        .send(())
        .expect("tell the stand-in the call returned");
    let (input, after, again, third) = seen
        .recv_timeout(BOUND * 2)
        .unwrap_or_else(|e| panic!("waited for the stand-in to see the call end ({e})"));
    assert_eq!(input, Some((Tag::Input, b"echo typed\r".to_vec())));
    assert!(after.is_empty(), "frames after the stall: {after:?}");
    assert_eq!(again, [Tag::Hello, Tag::Attach], "the attach again");
    assert!(!third, "the call connected a third time");
}

/// The answer of a daemon that attached a call again from where it was, with an empty replay.
fn resumed_answer() -> Vec<u8> {
    let attached = Attached {
        pid: 1,
        created: false,
        truncated: false,
        replay_bytes: 0,
        cols: 80,
        rows: 24,
        offset: 0,
        resumed: true,
        sizes: Vec::new(),
        input_timeout_ms: None,
        space: None,
    };
    let mut answer = Vec::new();
    proto::write_json(&mut answer, Tag::Attached, &attached).expect("frame the answer");
    proto::write_frame(&mut answer, Tag::Replay, &[]).expect("frame the replay");
    answer
}

/// It fails when output that comes after the daemon said it dropped the line proves the line,
/// or when the line is written again. The client attaches again by itself after such a word, and
/// here that attach works: the stand-in answers it and then shows the line on the new
/// connection.
#[test]
fn a_line_dropped_and_then_shown_on_the_joined_connection_is_still_dropped() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let listener = UnixListener::bind(&socket).expect("bind the stand-in");
    let line = b"echo typed";
    let (tx, seen) = mpsc::channel();
    thread::spawn(move || {
        let (mut first, _) = listener.accept().expect("accept the call");
        first
            .set_read_timeout(Some(BOUND))
            .expect("bound the stand-in's reads");
        for wanted in [Tag::Hello, Tag::Create] {
            let frame = proto::read_frame(&mut first).expect("read a frame");
            assert_eq!(frame.map(|(tag, _)| tag), Some(wanted));
        }
        first
            .write_all(&prompted_answer())
            .expect("answer the open");
        let input = proto::read_frame(&mut first).expect("read the line");
        let stalled = InputStalled {
            undelivered: 11,
            waited_ms: 10,
        };
        proto::write_json(&mut first, Tag::InputStalled, &stalled).expect("say the line stalled");
        // The client ends its side before it attaches again.
        let after = frames_until_closed(&mut first);
        drop(first);
        let (mut second, _) = listener.accept().expect("accept the attach again");
        second
            .set_read_timeout(Some(BOUND))
            .expect("bound the stand-in's reads");
        let mut again = Vec::new();
        for _ in 0..2 {
            let frame = proto::read_frame(&mut second).expect("read a frame of the attach");
            again.extend(frame.map(|(tag, _)| tag));
        }
        // One write: the call leaves once the attach is answered, so a later write could meet a
        // connection it has already closed.
        let mut shown = resumed_answer();
        proto::write_frame(&mut shown, Tag::Output, b"$ echo typed\r\n")
            .expect("frame the line shown on the new connection");
        second
            .write_all(&shown)
            .expect("answer the attach again and show the line");
        let later = frames_until_closed(&mut second);
        listener
            .set_nonblocking(true)
            .expect("ask the listener without waiting");
        let third = listener.accept().is_ok();
        // The receiver is gone only when the test already failed.
        let _ = tx.send((input, after, again, later, third));
    });

    let (outcome, _) = call(&socket, shell(SESSION, dir.path()), line, CALL);
    assert_eq!(outcome, Outcome::Unknown(Reason::LineDropped));
    says_nothing_secret(outcome, line);
    let (input, after, again, later, third) = seen
        .recv_timeout(BOUND * 2)
        .unwrap_or_else(|e| panic!("waited for the stand-in to see the call end ({e})"));
    assert_eq!(input, Some((Tag::Input, b"echo typed\r".to_vec())));
    assert!(after.is_empty(), "frames after the stall: {after:?}");
    assert_eq!(again, [Tag::Hello, Tag::Attach], "the attach again");
    assert!(later.is_empty(), "frames after the attach again: {later:?}");
    assert!(!third, "the call connected a third time");
}

/// It fails when a launch line of several hundred bytes, built by the line builder and typed on a
/// terminal 40 columns wide, is not proven typed, or when the program it starts does not run once
/// with exactly its words: a word split, joined, expanded or run as a command, or the line run
/// twice. The program is `/bin/sh` itself: its script word appends each word after its name to a
/// file, on a line of its own. Each `!!` follows a lone quote, so a history scanner that took an
/// escaped quote as opening a quoted run would find it outside quotes and expand it.
/// The terminal type is the one a launch tells its shell, whose line editor wraps a long line
/// where the proof can read it; the line is typed once the shell has shown its prompt.
#[test]
fn a_launch_line_of_hundreds_of_bytes_is_typed_narrow_and_runs_once_with_its_words() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let folder = fs::canonicalize(dir.path()).expect("the folder's real path");
    let out = folder.join("told");
    let _daemon = Started::new(&socket);
    let hostile = [
        "'",
        "!!",
        "''",
        r"\",
        r"\'",
        r"x\",
        ";touch p;#",
        "$(touch q)",
        "`touch r`",
        ";",
        "*",
        "~",
        "-n",
        " ",
        r"a'\'b\\",
        "   ",
    ];
    let words: Vec<&str> = hostile.into_iter().cycle().take(64).collect();
    let script = format!(r#"printf '%s\n' "$@" >> '{}'"#, out.display());
    let mut argv = vec!["-c", script.as_str(), "launch"];
    argv.extend(&words);
    let line = hylla_core::launch_line(Path::new("/bin/sh"), &argv).expect("build the line");
    assert!(
        (400..1000).contains(&line.len()),
        "the line is {} bytes",
        line.len()
    );
    let mut quoted = false;
    let bare = line.iter().any(|byte| {
        if *byte == b'\'' {
            quoted = !quoted;
        }
        *byte == b'!' && !quoted
    });
    assert!(
        bare,
        "no `!` stands outside quotes when every quote is taken to open or close a run"
    );
    let mut open = shell(SESSION, &folder);
    open.cols = 40;
    open.env.retain(|(key, _)| key != "TERM");
    open.env.push(("TERM".into(), LAUNCH_TERM.into()));

    let (outcome, _) = call(&socket, open, &line, CALL);
    assert_eq!(
        outcome,
        Outcome::Typed,
        "the terminal showed: {}",
        shown_so_far(&socket, SESSION)
    );
    says_nothing_secret(outcome, &line);

    let second = shell_has_run_what_it_got(&socket, SESSION);
    let told = fs::read_to_string(&out).expect("the program wrote its words");
    let want: String = words.iter().map(|word| format!("{word}\n")).collect();
    assert_eq!(
        told, want,
        "the program ran with other words, or more than once"
    );
    for made in ["p", "q", "r"] {
        assert!(
            !folder.join(made).exists(),
            "a word ran as a command: it made {made}"
        );
    }
    end_shell(second);
}
