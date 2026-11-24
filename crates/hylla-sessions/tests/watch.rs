//! The news of a new session: a watcher hears of each session as it becomes
//! attachable, and a session made for a space becomes attachable only once its
//! opener has typed into it or let go of it. Drives the real binary over its
//! socket, with real shells.

#![cfg(unix)]

use std::collections::BTreeSet;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use hylla_sessions::proto::{self, Hello, ProtoError, Tag};
use hylla_sessions::{
    Client, ClientError, Created, Event, Listed, Open, PROTOCOL, Watch, list, watch,
};

const BIN: &str = env!("CARGO_BIN_EXE_hylla-sessions");
const TIMEOUT: Duration = Duration::from_secs(5);

struct Daemon {
    child: Child,
    socket: PathBuf,
}

impl Daemon {
    fn start(socket: &Path) -> Self {
        Self::spawn(socket, None, "2000")
    }

    /// With `fault` as its declared test fault, and `write_ms` as the bound
    /// on a write to a client that does not read.
    fn spawn(socket: &Path, fault: Option<&str>, write_ms: &str) -> Self {
        let mut command = Command::new(BIN);
        command
            .args(["serve", "--socket"])
            .arg(socket)
            .args([
                "--client-write-timeout-ms",
                write_ms,
                "--open-timeout-ms",
                "2000",
                "--input-timeout-ms",
                "2000",
            ])
            .stdin(Stdio::null());
        if let Some(fault) = fault {
            command.env("HYLLA_SESSIONS_TEST_IMPORT_FAULT", fault);
        }
        let child = command.spawn().expect("spawn hylla-sessions");
        let deadline = Instant::now() + Duration::from_secs(10);
        while UnixStream::connect(socket).is_err() {
            assert!(Instant::now() < deadline, "never listened on {socket:?}");
            thread::sleep(Duration::from_millis(10));
        }
        Self {
            child,
            socket: socket.to_owned(),
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        // No test here hands over, so this child is the only daemon. Already
        // gone is fine; a kill that fails otherwise leaves nothing to do.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn socket_dir() -> tempfile::TempDir {
    // Short: a unix socket path is capped near 104 bytes on macOS.
    tempfile::Builder::new()
        .prefix("hw")
        .tempdir()
        .expect("tempdir")
}

fn shell(session: &str, cwd: &Path) -> Open {
    Open {
        session: session.into(),
        argv: vec!["/bin/sh".into()],
        cwd: Some(cwd.to_str().expect("a UTF-8 folder").to_owned()),
        env: vec![("PS1".into(), "$ ".into()), ("TERM".into(), "dumb".into())],
        cols: 80,
        rows: 24,
        ring_bytes: 64 * 1024,
        space: None,
        name: None,
        name_max_chars: None,
    }
}

/// `shell`, made for `space`.
fn in_space(session: &str, cwd: &Path, space: &str) -> Open {
    Open {
        space: Some(space.into()),
        ..shell(session, cwd)
    }
}

/// A new session made for a space, attached to the test, nothing typed yet.
fn opener(socket: &Path, open: &Open) -> Client {
    match Client::create(socket, open, TIMEOUT).expect("create") {
        Created::New(client) => *client,
        Created::AlreadyThere => panic!("a new session was said to be there"),
    }
}

/// Output until `needle`; the typed command is echoed too, so needles are
/// what only the shell's arithmetic prints.
fn read_until(client: &mut Client, needle: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut seen = Vec::new();
    while !String::from_utf8_lossy(&seen).contains(needle) {
        assert!(Instant::now() < deadline, "no {needle:?}");
        match client.next_event() {
            Ok(Event::Output(bytes)) => seen.extend(bytes),
            Err(ClientError::NoReply { .. }) => {}
            other => panic!("waiting for {needle:?}: {other:?}"),
        }
    }
}

/// The next news, which must come within the bound.
fn next(watching: &mut Watch) -> Listed {
    watching
        .next_opened(TIMEOUT)
        .expect("the watch")
        .unwrap_or_else(|| panic!("no news within {TIMEOUT:?}"))
}

fn names(socket: &Path) -> Vec<String> {
    list(socket, TIMEOUT)
        .expect("list")
        .into_iter()
        .map(|l| l.session)
        .collect()
}

/// Opens an ordinary session and returns the next news, which must be its
/// own: news comes in order, so nothing was announced before it that was not
/// already read.
fn marker(socket: &Path, cwd: &Path, watching: &mut Watch, name: &str) -> Client {
    let client = Client::open(socket, &shell(name, cwd), TIMEOUT).expect("open the marker");
    assert_eq!(next(watching).session, name, "news came before the marker");
    client
}

/// THE ACCEPTANCE TEST. A session made for a space is neither listed nor
/// announced while its opener holds it and has typed nothing; the opener's
/// first line makes it news exactly once, listed with its space, and the
/// shell runs that line exactly once. It fails when the session is listed or
/// announced before the line, never announced after it, announced twice, or
/// when the line runs other than once.
#[test]
fn an_assigned_session_is_news_only_once_its_opener_has_typed() {
    let dir = socket_dir();
    let work = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(&dir.path().join("s.sock"));
    let mut held = opener(&daemon.socket, &in_space("a", work.path(), "space-7"));
    let mut watching = watch(&daemon.socket, TIMEOUT).expect("watch");
    assert_eq!(names(&daemon.socket), Vec::<String>::new());
    let _first = marker(&daemon.socket, work.path(), &mut watching, "mark");

    let hits = work.path().join("hits");
    let line = format!("echo hit >> '{}'; echo do$((1+1))ne\n", hits.display());
    held.send(line.as_bytes()).expect("the line");
    read_until(&mut held, "do2ne");
    let news = next(&mut watching);
    assert_eq!(news.session, "a");
    assert_eq!(news.space.as_deref(), Some("space-7"));
    let row = list(&daemon.socket, TIMEOUT)
        .expect("list")
        .into_iter()
        .find(|l| l.session == "a")
        .expect("listed once its opener typed");
    assert_eq!(row.space.as_deref(), Some("space-7"));
    let _second = marker(&daemon.socket, work.path(), &mut watching, "mark2");
    assert_eq!(
        std::fs::read_to_string(&hits).expect("the shell's file"),
        "hit\n"
    );
}

/// A session made for a space whose opener lets go without typing is news
/// then. It fails when letting go leaves the session hidden, or when it was
/// news before.
#[test]
fn an_assigned_session_is_news_once_its_opener_lets_go_without_typing() {
    let dir = socket_dir();
    let work = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(&dir.path().join("s.sock"));
    let held = opener(&daemon.socket, &in_space("a", work.path(), "space-7"));
    let mut watching = watch(&daemon.socket, TIMEOUT).expect("watch");
    assert_eq!(names(&daemon.socket), Vec::<String>::new());
    let _first = marker(&daemon.socket, work.path(), &mut watching, "mark");

    drop(held);
    let news = next(&mut watching);
    assert_eq!(news.session, "a");
    assert_eq!(news.space.as_deref(), Some("space-7"));
    assert_eq!(names(&daemon.socket), ["a", "mark"]);
}

/// An ordinary session is news as it is made, and listed at once. It fails
/// when one waits for its opener's input, or is never announced.
#[test]
fn an_ordinary_session_is_announced_and_listed_at_once() {
    let dir = socket_dir();
    let work = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(&dir.path().join("s.sock"));
    let mut watching = watch(&daemon.socket, TIMEOUT).expect("watch");
    let _plain = Client::open(&daemon.socket, &shell("p", work.path()), TIMEOUT).expect("open");
    let news = next(&mut watching);
    assert_eq!((news.session.as_str(), news.space), ("p", None));
    assert_eq!(names(&daemon.socket), ["p"]);
}

/// A watch, then a listing, while sessions are made all along: each session
/// is in the listing or announced, and announced at most once. A session made
/// between the watch and the listing can be in both, under the same
/// `session`, so a client keeps one entry per `session`. It fails when one
/// session is announced twice. A watch answered before it is registered fails
/// it only when a create lands in that short gap;
/// `a_session_made_right_after_the_watch_is_answered_is_news` puts a create
/// there every time.
#[test]
fn a_watch_then_a_listing_while_sessions_are_made_misses_none_and_repeats_none() {
    const MADE: usize = 12;
    let dir = socket_dir();
    let work = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(&dir.path().join("s.sock"));
    let making = {
        let socket = daemon.socket.clone();
        let cwd = work.path().to_owned();
        thread::spawn(move || {
            for n in 0..MADE {
                Client::open(&socket, &shell(&format!("s{n:02}"), &cwd), TIMEOUT).expect("open");
            }
        })
    };
    let mut watching = watch(&daemon.socket, TIMEOUT).expect("watch");
    let listed: BTreeSet<String> = names(&daemon.socket).into_iter().collect();
    making.join().expect("the making thread");

    let all: BTreeSet<String> = (0..MADE).map(|n| format!("s{n:02}")).collect();
    let mut heard = Vec::new();
    let _end = Client::open(&daemon.socket, &shell("end", work.path()), TIMEOUT).expect("open");
    loop {
        let news = next(&mut watching).session;
        if news == "end" {
            break;
        }
        heard.push(news);
    }
    let unique: BTreeSet<String> = heard.iter().cloned().collect();
    assert_eq!(unique.len(), heard.len(), "announced twice: {heard:?}");
    let seen: BTreeSet<String> = listed.union(&unique).cloned().collect();
    assert_eq!(seen, all, "listed {listed:?}, heard {heard:?}");
}

/// Under the test fault the daemon waits, right after it answers the watch,
/// until a session is made, so that session is made in the gap between the
/// answer and anything after it. It fails when the watch is registered after
/// its answer, which misses that session. A release build reads no test
/// fault.
#[cfg(debug_assertions)]
#[test]
fn a_session_made_right_after_the_watch_is_answered_is_news() {
    let dir = socket_dir();
    let work = tempfile::tempdir().unwrap();
    let socket = dir.path().join("s.sock");
    let fault = hylla_sessions::daemon::WATCH_WAITS_AFTER_ANSWER_FAULT;
    let daemon = Daemon::spawn(&socket, Some(fault), "2000");
    let mut watching = watch(&daemon.socket, TIMEOUT).expect("watch");
    let _plain = Client::open(&daemon.socket, &shell("p", work.path()), TIMEOUT).expect("open");
    assert_eq!(next(&mut watching).session, "p");
}

/// Another client that attaches without resuming takes a session made for a
/// space from its opener, who has typed nothing: the session is news then,
/// once, and listed with its space before that attach is answered. It fails
/// when such an attach leaves the session hidden, or when the opener's end
/// announces it again.
#[test]
fn an_attach_that_takes_an_assigned_session_from_its_opener_makes_it_news_once() {
    let dir = socket_dir();
    let work = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(&dir.path().join("s.sock"));
    let mut held = opener(&daemon.socket, &in_space("a", work.path(), "space-7"));
    let mut watching = watch(&daemon.socket, TIMEOUT).expect("watch");
    assert_eq!(names(&daemon.socket), Vec::<String>::new());

    let taker = Client::attach(&daemon.socket, "a", TIMEOUT).expect("attach");
    assert_eq!(taker.attached().space.as_deref(), Some("space-7"));
    assert_eq!(names(&daemon.socket), ["a"]);
    let news = next(&mut watching);
    assert_eq!(
        (news.session.as_str(), news.space.as_deref()),
        ("a", Some("space-7"))
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < deadline, "the opener was never taken over");
        match held.next_event() {
            Err(ClientError::TakenOver) => break,
            Ok(Event::Output(_)) | Err(ClientError::NoReply { .. }) => {}
            other => panic!("waiting for the take-over: {other:?}"),
        }
    }
    drop(held);
    let _mark = marker(&daemon.socket, work.path(), &mut watching, "mark");
}

/// A daemon from before the watch refuses it, and the client says so as its
/// own error, so a caller lists instead. A release build reads no test fault.
#[cfg(debug_assertions)]
#[test]
fn a_daemon_too_old_to_watch_is_not_supported_and_still_lists() {
    let dir = socket_dir();
    let work = tempfile::tempdir().unwrap();
    let socket = dir.path().join("s.sock");
    let fault = hylla_sessions::daemon::NO_WATCH_FAULT;
    let daemon = Daemon::spawn(&socket, Some(fault), "2000");
    match watch(&daemon.socket, TIMEOUT) {
        Err(ClientError::NotSupported(_)) => {}
        Ok(_) => panic!("a daemon too old to watch was said to watch"),
        Err(e) => panic!("{e:?}"),
    }
    let _plain = Client::open(&daemon.socket, &shell("p", work.path()), TIMEOUT).expect("open");
    assert_eq!(names(&daemon.socket), ["p"]);
}

/// A session whose listing entry is larger than any socket's buffer: its
/// program's arguments are listed.
fn padded(session: &str, cwd: &Path) -> Open {
    let words = ["/bin/sh", "-c", "exec sleep 60", "pad"];
    let mut argv = words.map(String::from).to_vec();
    argv.extend(std::iter::repeat_n("x".repeat(100_000), 4));
    Open {
        argv,
        ..shell(session, cwd)
    }
}

/// A watcher that never reads delays neither a create nor another watcher,
/// and is dropped once the news waiting for it passes its bound. Each entry is
/// larger than any socket's buffer, so the first one stalls the stuck
/// watcher's write. The daemon waits a minute on a client that does not read,
/// longer than each create's own bound, so news written by the create itself
/// would fail it. It fails when a create waits on the stuck watcher, when the
/// reading watcher misses an entry, or when the stuck watcher is kept.
#[test]
fn a_watcher_that_never_reads_delays_neither_a_create_nor_another_watcher() {
    let dir = socket_dir();
    let work = tempfile::tempdir().unwrap();
    let socket = dir.path().join("s.sock");
    let daemon = Daemon::spawn(&socket, None, "60000");
    let mut stuck = UnixStream::connect(&daemon.socket).expect("connect");
    stuck.set_read_timeout(Some(TIMEOUT)).expect("read timeout");
    proto::write_json(&mut stuck, Tag::Hello, &Hello { protocol: PROTOCOL }).expect("hello");
    proto::write_frame(&mut stuck, Tag::Watch, &[]).expect("watch");
    let answer = proto::read_frame(&mut stuck).expect("the answer");
    assert_eq!(answer.map(|(tag, _)| tag), Some(Tag::Watching));
    let mut reading = watch(&daemon.socket, TIMEOUT).expect("watch");

    // One in the stuck watcher's write, two waiting, and a fourth past the
    // bound of what may wait.
    for n in 0..4 {
        let name = format!("big{n}");
        let _client = Client::open(&daemon.socket, &padded(&name, work.path()), TIMEOUT)
            .expect("a create beside a watcher that never reads");
        let news = next(&mut reading);
        assert_eq!((news.session, news.argv.len()), (name, 8));
    }

    // Dropped part way through the first entry: what was sent of it, then the
    // end.
    let ended = match proto::read_frame(&mut stuck) {
        Ok(Some((Tag::Opened, _))) => panic!("a whole entry fit; the pad is too small"),
        Ok(Some((tag, _))) => panic!("a {tag:?} frame"),
        Ok(None) => None,
        Err(e) => Some(e),
    };
    assert!(
        matches!(ended, None | Some(ProtoError::Truncated)),
        "the stuck watcher was kept: {ended:?}"
    );
}
