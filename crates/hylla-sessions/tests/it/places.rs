//! Where each terminal sits, as the daemon lists it: its tab's place within its project and space,
//! and its own place within its tab, the same for every client. Drives the real binary over its
//! socket, with real shells.

#![cfg(unix)]

use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, Instant};

use hylla_sessions::{Client, Listed, Open, dismiss, list, watch};
use hylla_test_support::daemon_fixture::Program;

const BIN: &str = env!("CARGO_BIN_EXE_hylla-sessions");
const TIMEOUT: Duration = Duration::from_secs(5);
/// How long a closed terminal's processes have after the hang-up.
const CLOSE_GRACE: Duration = Duration::from_millis(300);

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
        .prefix("hp")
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

fn in_space(session: &str, cwd: &Path, space: &str) -> Open {
    Open {
        space: Some(space.into()),
        ..shell(session, cwd)
    }
}

/// Opens a session and lets go of it at once.
fn opened(socket: &Path, open: &Open) {
    drop(Client::open(socket, open, TIMEOUT).expect("open"));
}

/// Opens a session and holds it.
fn opener(socket: &Path, open: &Open) -> Client {
    Client::open(socket, open, TIMEOUT).expect("open")
}

/// Dismisses `session`, which must be there.
fn dismissed(socket: &Path, session: &str) {
    let found = dismiss(socket, session, CLOSE_GRACE, TIMEOUT).expect("dismiss");
    assert!(found, "{session} was not there to dismiss");
}

/// Lets go of the opener of `session`, made for a space, and returns once a watcher hears it is
/// news, within the bound: the daemon reads the close on its own thread.
fn let_go(socket: &Path, opener: Client, session: &str) {
    let mut watching = watch(socket, TIMEOUT).expect("watch");
    drop(opener);
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let news = watching
            .next_opened(left)
            .expect("the watch")
            .unwrap_or_else(|| panic!("no news of {session} within {TIMEOUT:?}"));
        if news.session == session {
            return;
        }
    }
}

/// A listed session's place: session, space, tab, at, pane.
type Row = (String, Option<String>, Option<String>, u64, u64);

/// Every listed session's place, in the listing's order.
fn places(listed: &[Listed]) -> Vec<Row> {
    listed
        .iter()
        .map(|l| {
            let (Some(at), Some(pane)) = (l.at, l.pane) else {
                panic!("{} is listed without a place: {listed:?}", l.session);
            };
            (l.session.clone(), l.space.clone(), l.tab.clone(), at, pane)
        })
        .collect()
}

/// A tab of its own: `session` in `space`, its tab named for it, at `at`, its only pane.
fn own_tab(session: &str, space: Option<&str>, at: u64) -> Row {
    let space = space.map(str::to_owned);
    (session.to_owned(), space, Some(session.to_owned()), at, 0)
}

/// The listing is sorted by project, space, tab place and pane; every project and space holds
/// tabs 0..n, one tab id per place; and every tab holds shells 0..k.
fn assert_whole(listed: &[Listed]) {
    let key = |l: &Listed| (l.project.clone(), l.space.clone(), l.at, l.pane);
    let keys: Vec<_> = listed.iter().map(key).collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted, "not in order: {listed:?}");
    type Tabs = BTreeMap<u64, (String, Vec<u64>)>;
    let mut groups: BTreeMap<(Option<String>, Option<String>), Tabs> = BTreeMap::new();
    for l in listed {
        let (Some(tab), Some(at), Some(pane)) = (l.tab.clone(), l.at, l.pane) else {
            panic!("{} is listed without a place: {listed:?}", l.session);
        };
        let tabs = groups
            .entry((l.project.clone(), l.space.clone()))
            .or_default();
        let (id, panes) = tabs.entry(at).or_insert_with(|| (tab.clone(), Vec::new()));
        assert_eq!(*id, tab, "two tabs at {at}: {listed:?}");
        panes.push(pane);
    }
    for (group, tabs) in groups {
        let ats: Vec<u64> = tabs.keys().copied().collect();
        let whole: Vec<u64> = (0..ats.len() as u64).collect();
        assert_eq!(ats, whole, "{group:?}: {listed:?}");
        for (at, (_, mut panes)) in tabs {
            panes.sort_unstable();
            let whole: Vec<u64> = (0..panes.len() as u64).collect();
            assert_eq!(panes, whole, "{group:?} at {at}: {listed:?}");
        }
    }
}

/// Lists until `done` holds, within the bound, and checks that every listing on the way is
/// whole.
fn listed_until(socket: &Path, what: &str, done: impl Fn(&[Listed]) -> bool) -> Vec<Listed> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let now = list(socket, TIMEOUT).expect("list");
        assert_whole(&now);
        if done(&now) {
            return now;
        }
        assert!(Instant::now() < deadline, "never {what}: {now:?}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn names(listed: &[Listed]) -> BTreeSet<String> {
    listed.iter().map(|l| l.session.clone()).collect()
}

mod real_program {
    use super::*;

    /// It fails when tabs are listed by session id instead of by place, when a new tab does not go
    /// to the end of its own space, or when two spaces share one count.
    #[test]
    fn tabs_take_places_in_the_order_they_opened_and_each_space_counts_apart() {
        let dir = socket_dir();
        let work = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        for session in ["c", "a", "b"] {
            opened(&daemon.socket, &shell(session, work.path()));
        }
        for (session, space) in [("y", "space-7"), ("z", "space-8"), ("x", "space-7")] {
            let held = opener(&daemon.socket, &in_space(session, work.path(), space));
            let_go(&daemon.socket, held, session);
        }
        let listed = list(&daemon.socket, TIMEOUT).expect("list");
        assert_whole(&listed);
        assert_eq!(
            places(&listed),
            [
                own_tab("c", None, 0),
                own_tab("a", None, 1),
                own_tab("b", None, 2),
                own_tab("y", Some("space-7"), 0),
                own_tab("x", Some("space-7"), 1),
                own_tab("z", Some("space-8"), 0),
            ]
        );
    }

    /// It fails when a dismissed middle tab leaves a gap or a repeat, in the listing that follows or
    /// in any listing on the way.
    #[test]
    fn dismissing_the_middle_tab_moves_the_tabs_behind_it_up() {
        let dir = socket_dir();
        let work = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        for session in ["t1", "t2", "t3", "t4"] {
            opened(&daemon.socket, &shell(session, work.path()));
        }
        dismissed(&daemon.socket, "t2");
        let listed = listed_until(&daemon.socket, "t2 gone", |l| !names(l).contains("t2"));
        assert_eq!(
            places(&listed),
            [
                own_tab("t1", None, 0),
                own_tab("t3", None, 1),
                own_tab("t4", None, 2),
            ]
        );
    }

    /// It fails when a shell that ended, and is still listed, loses its place or lets a later tab
    /// take it; or when its dismissal leaves a gap.
    #[test]
    fn an_ended_shell_keeps_its_place_until_it_is_dismissed() {
        let dir = socket_dir();
        let work = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        opened(&daemon.socket, &shell("e1", work.path()));
        let mut ending = opener(&daemon.socket, &shell("e2", work.path()));
        opened(&daemon.socket, &shell("e3", work.path()));
        ending.send(b"exit 0\n").expect("send");
        drop(ending);
        let ended = listed_until(&daemon.socket, "e2 ended", |l| {
            l.iter().any(|s| s.session == "e2" && s.exited.is_some())
        });
        assert_eq!(
            places(&ended),
            [
                own_tab("e1", None, 0),
                own_tab("e2", None, 1),
                own_tab("e3", None, 2),
            ]
        );
        opened(&daemon.socket, &shell("e4", work.path()));
        dismissed(&daemon.socket, "e2");
        // An ended session goes at once.
        let listed = list(&daemon.socket, TIMEOUT).expect("list");
        assert_whole(&listed);
        assert_eq!(
            places(&listed),
            [
                own_tab("e1", None, 0),
                own_tab("e3", None, 1),
                own_tab("e4", None, 2),
            ]
        );
    }

    /// It fails when a session its opener still holds takes a place the listing then shows as a
    /// gap, or when it does not go to the end of its space once its opener lets go.
    #[test]
    fn a_hidden_session_leaves_no_gap_and_takes_the_end_when_its_opener_lets_go() {
        let dir = socket_dir();
        let work = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let open =
            |session: &str| opener(&daemon.socket, &in_space(session, work.path(), "space-7"));
        let a = open("a");
        let_go(&daemon.socket, a, "a");
        let held = open("b");
        let c = open("c");
        let_go(&daemon.socket, c, "c");
        let listed = list(&daemon.socket, TIMEOUT).expect("list");
        assert_whole(&listed);
        assert_eq!(
            places(&listed),
            [
                own_tab("a", Some("space-7"), 0),
                own_tab("c", Some("space-7"), 1),
            ]
        );
        let_go(&daemon.socket, held, "b");
        assert_eq!(
            places(&list(&daemon.socket, TIMEOUT).expect("list")),
            [
                own_tab("a", Some("space-7"), 0),
                own_tab("c", Some("space-7"), 1),
                own_tab("b", Some("space-7"), 2),
            ]
        );
    }

    /// It fails when opens and dismissals from several clients at once leave a gap or a repeat in
    /// any project and space, in a listing taken while they run or in the last one.
    #[test]
    fn many_opens_and_dismisses_at_once_leave_every_group_whole() {
        let dir = socket_dir();
        let work = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let start = Arc::new(Barrier::new(5));
        let done = Arc::new(AtomicBool::new(false));
        // Lists over and over, from the moment the workers start until they are all done.
        let lister = {
            let (socket, start, done) = (daemon.socket.clone(), start.clone(), done.clone());
            thread::spawn(move || {
                start.wait();
                let deadline = Instant::now() + Duration::from_secs(60);
                loop {
                    assert_whole(&list(&socket, TIMEOUT).expect("list"));
                    if done.load(Ordering::Acquire) {
                        return;
                    }
                    assert!(Instant::now() < deadline, "the workers never finished");
                }
            })
        };
        let kept: Vec<Vec<String>> = (0..4)
            .map(|worker| {
                let socket = daemon.socket.clone();
                let cwd = work.path().to_owned();
                let start = start.clone();
                thread::spawn(move || {
                    start.wait();
                    let mut kept = Vec::new();
                    for i in 0..8 {
                        let session = format!("t{worker}-{i}");
                        let open = if i % 2 == 0 {
                            shell(&session, &cwd)
                        } else {
                            in_space(&session, &cwd, &format!("space-{}", worker % 2))
                        };
                        // A session made for a space is let go of here too.
                        opened(&socket, &open);
                        if i % 3 == 0 {
                            dismissed(&socket, &session);
                        } else {
                            kept.push(session);
                        }
                    }
                    kept
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|running| running.join().expect("a worker"))
            .collect();
        done.store(true, Ordering::Release);
        lister
            .join()
            .expect("every listing while the workers ran was whole");
        let kept: BTreeSet<String> = kept.into_iter().flatten().collect();
        let listed = listed_until(&daemon.socket, "only the kept sessions listed", |l| {
            names(l) == kept
        });
        assert_eq!(listed.len(), kept.len());
    }
}
