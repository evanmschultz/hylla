//! The news of a new session: a watcher hears of each session as it becomes
//! attachable, and a session made for a space becomes attachable only once its
//! creator lets go of it, whatever it typed. Drives the real binary over its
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
use hylla_test_support::daemon_fixture::Program;

const BIN: &str = env!("CARGO_BIN_EXE_hylla-sessions");
const TIMEOUT: Duration = Duration::from_secs(5);

struct Daemon {
    child: Child,
    socket: PathBuf,
    _program: Program,
}

impl Daemon {
    fn start(socket: &Path) -> Self {
        Self::spawn(socket, None, "2000")
    }

    /// With `fault` as its declared test fault, and `write_ms` as the bound
    /// on a write to a client that does not read.
    fn spawn(socket: &Path, fault: Option<&str>, write_ms: &str) -> Self {
        let program = Program::new(Path::new(BIN));
        let mut command = Command::new(program.path());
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
        requested_space: None,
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

/// `in_space`, whose program writes each line its terminal passes it to
/// `out`, so what reached the terminal can be read back exactly.
fn recording(session: &str, cwd: &Path, space: &str, out: &Path) -> Open {
    let script = format!("exec cat > '{}'", out.display());
    Open {
        argv: vec!["/bin/sh".into(), "-c".into(), script],
        ..in_space(session, cwd, space)
    }
}

/// What `file` holds once it ends with `end`, which must be within the bound.
fn written_within(file: &Path, end: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let now = std::fs::read_to_string(file).unwrap_or_default();
        if now.ends_with(end) {
            return now;
        }
        assert!(
            Instant::now() < deadline,
            "{file:?} never ended with {end:?}: {now:?}"
        );
        thread::sleep(Duration::from_millis(10));
    }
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

mod real_program {
    use super::*;

    /// THE ACCEPTANCE TEST, the interval control. A session made for a space
    /// stays hidden while its creator holds it, even once the creator's line has
    /// run: a watcher registered before the create hears nothing of it, and a
    /// listing leaves it out. Once the creator lets go it is news exactly once,
    /// listed with its space, and the shell ran the line exactly once. It fails
    /// when the line makes the session news or listed, when letting go does not
    /// make it news, when it is announced twice, or when the line runs other than
    /// once.
    #[test]
    fn an_assigned_session_is_news_only_once_its_creator_lets_go_after_its_line() {
        let dir = socket_dir();
        let work = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let mut watching = watch(&daemon.socket, TIMEOUT).expect("watch");
        let mut held = opener(&daemon.socket, &in_space("a", work.path(), "space-7"));

        let hits = work.path().join("hits");
        let line = format!("echo hit >> '{}'; echo do$((1+1))ne\n", hits.display());
        held.send(line.as_bytes()).expect("the line");
        read_until(&mut held, "do2ne");
        // News comes in order: the marker's coming first means none came for the
        // assigned session while its creator held it.
        let _first = marker(&daemon.socket, work.path(), &mut watching, "mark");
        assert_eq!(names(&daemon.socket), ["mark"]);

        drop(held);
        let news = next(&mut watching);
        assert_eq!(news.session, "a");
        assert_eq!(news.space.as_deref(), Some("space-7"));
        let row = list(&daemon.socket, TIMEOUT)
            .expect("list")
            .into_iter()
            .find(|l| l.session == "a")
            .expect("listed once its creator let go");
        assert_eq!(row.space.as_deref(), Some("space-7"));
        let _second = marker(&daemon.socket, work.path(), &mut watching, "mark2");
        assert_eq!(
            std::fs::read_to_string(&hits).expect("the shell's file"),
            "hit\n"
        );
    }

    /// A session made for a space whose creator lets go having written nothing
    /// is news then, once, and listed with its space, and its program received
    /// nothing. Being listed proves no launch: it says only that the creator let
    /// go, and nothing was ever typed here. It fails when letting go leaves the
    /// session hidden, when it was news before, when it is announced twice, or
    /// when any byte reached its terminal before the test's own line.
    #[test]
    fn an_assigned_session_is_news_once_its_creator_lets_go_without_typing() {
        let dir = socket_dir();
        let work = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let got = work.path().join("got");
        let open = recording("a", work.path(), "space-7", &got);
        let held = opener(&daemon.socket, &open);
        let mut watching = watch(&daemon.socket, TIMEOUT).expect("watch");
        assert_eq!(names(&daemon.socket), Vec::<String>::new());
        let _first = marker(&daemon.socket, work.path(), &mut watching, "mark");

        drop(held);
        let news = next(&mut watching);
        assert_eq!(news.session, "a");
        assert_eq!(news.space.as_deref(), Some("space-7"));
        // A terminal with no space lists before every space.
        assert_eq!(names(&daemon.socket), ["mark", "a"]);
        let _second = marker(&daemon.socket, work.path(), &mut watching, "mark2");

        // The program takes its input in order, so anything sent before the
        // test's own line would be in the file ahead of it.
        let mut after = Client::attach(&daemon.socket, "a", TIMEOUT).expect("attach");
        after.send(b"end\n").expect("the test's line");
        assert_eq!(written_within(&got, "end\n"), "end\n");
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
                    Client::open(&socket, &shell(&format!("s{n:02}"), &cwd), TIMEOUT)
                        .expect("open");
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

    /// While its creator holds a session made for a space, nobody else can take
    /// it: a plain open and an attach that does not resume are each refused as not
    /// ready yet, and a create answers that it is already there. None of them
    /// starts, takes over or shows anything. Once the creator lets go, the same
    /// plain open attaches. It fails when another client takes the session from
    /// its creator before the creator lets go, when a refusal costs the creator
    /// its terminal, when the session shows or is news before the creator lets
    /// go, or when the refusal outlives the creator's hold.
    #[test]
    fn a_plain_open_or_attach_of_a_session_its_creator_holds_is_refused_as_not_ready() {
        let dir = socket_dir();
        let work = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let mut watching = watch(&daemon.socket, TIMEOUT).expect("watch");
        let open = in_space("a", work.path(), "space-7");
        let mut held = opener(&daemon.socket, &open);

        match Client::open(&daemon.socket, &open, TIMEOUT) {
            Err(ClientError::Refused(why)) => assert!(why.contains("not ready yet"), "{why}"),
            other => panic!(
                "a plain open of a held session: {:?}",
                other.map(|c| c.attached())
            ),
        }
        match Client::attach(&daemon.socket, "a", TIMEOUT) {
            Err(ClientError::Refused(why)) => assert!(why.contains("not ready yet"), "{why}"),
            other => panic!(
                "an attach to a held session: {:?}",
                other.map(|c| c.attached())
            ),
        }
        let again = Client::create(&daemon.socket, &open, TIMEOUT).expect("create");
        assert!(
            matches!(again, Created::AlreadyThere),
            "a held session was made again"
        );

        // A take-over would end the creator's connection before this output.
        held.send(b"echo st$((1+1))ill\n")
            .expect("the creator's line");
        read_until(&mut held, "st2ill");
        // News comes in order: the marker's coming first means none came for the
        // held session.
        let _first = marker(&daemon.socket, work.path(), &mut watching, "mark");
        assert_eq!(names(&daemon.socket), ["mark"]);

        drop(held);
        let news = next(&mut watching);
        assert_eq!(
            (news.session.as_str(), news.space.as_deref()),
            ("a", Some("space-7"))
        );
        let mut after = Client::open(&daemon.socket, &open, TIMEOUT).expect("an open once let go");
        assert!(!after.attached().created);
        after.send(b"echo ag$((1+1))ain\n").expect("send");
        read_until(&mut after, "ag2ain");
        let _second = marker(&daemon.socket, work.path(), &mut watching, "mark2");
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
}
