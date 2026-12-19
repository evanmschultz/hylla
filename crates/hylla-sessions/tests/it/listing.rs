//! What a person sees in a list of terminal sessions, and the two things they
//! can do to one without attaching: name it, and reset the modes a killed
//! program left on. Drives the real binary over its socket, with real shells.

#![cfg(unix)]

use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hylla_sessions::modes::{Modes, PROMPT_RESET};
use hylla_sessions::{
    Client, ClientError, Created, Event, Listed, Open, Owner, dismiss, identify, list, list_closed,
    rename, reset_modes, set_owner, watch,
};
use hylla_test_support::daemon_fixture::Program;

use crate::common::{HANG, READ, hang_bounds, left};

const BIN: &str = env!("CARGO_BIN_EXE_hylla-sessions");
/// How long a closed terminal's processes have after the hang-up.
const CLOSE_GRACE: Duration = Duration::from_millis(300);
/// The longest name these tests give.
const NAME_MAX: u64 = 120;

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
            .args(hang_bounds())
            .stdin(Stdio::null())
            .spawn()
            .expect("spawn hylla-sessions");
        let daemon = Self {
            child,
            socket: socket.to_owned(),
            _program: program,
        };
        let deadline = Instant::now() + HANG;
        while UnixStream::connect(socket).is_err() {
            assert!(Instant::now() < deadline, "never listened on {socket:?}");
            thread::sleep(Duration::from_millis(10));
        }
        daemon
    }

    #[cfg(target_os = "macos")]
    fn handover_exe(&self) -> String {
        self._program
            .path()
            .to_str()
            .expect("UTF-8 daemon path")
            .to_owned()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        // A handover leaves a new daemon on the socket; it is this test's to end.
        if let Ok(identity) = identify(&self.socket, HANG)
            && identity.pid != self.child.id()
        {
            // SAFETY: kill(2) on the daemon this test's handover started.
            unsafe { libc::kill(identity.pid as libc::pid_t, libc::SIGKILL) };
        }
        // Already gone is fine; a kill that fails otherwise leaves nothing to do.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn socket_dir() -> tempfile::TempDir {
    // Short: a unix socket path is capped near 104 bytes on macOS.
    tempfile::Builder::new()
        .prefix("hl")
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

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

/// Output until `needle` appears, with everything read on the way.
fn read_until(client: &mut Client, needle: &str) -> Vec<u8> {
    let deadline = Instant::now() + HANG;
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
    seen
}

fn listed(socket: &Path, session: &str) -> Listed {
    listed_within(socket, session, HANG)
}

fn listed_within(socket: &Path, session: &str, within: Duration) -> Listed {
    list(socket, within)
        .expect("list")
        .into_iter()
        .find(|l| l.session == session)
        .unwrap_or_else(|| panic!("{session} is not listed"))
}

fn listed_until(socket: &Path, session: &str, ready: impl Fn(&Listed) -> bool) -> Listed {
    let deadline = Instant::now() + HANG;
    loop {
        let now = listed_within(socket, session, left(deadline));
        if ready(&now) {
            return now;
        }
        assert!(Instant::now() < deadline, "never as wanted: {now:?}");
        thread::sleep(Duration::from_millis(20));
    }
}

/// Lets go of the opener of `session`, made for a space, and returns once a
/// watcher hears it is news, within the bound. The daemon reads the close on
/// its own thread, so a listing asked for straight after the drop could still
/// leave the session out.
fn let_go(socket: &Path, opener: Client, session: &str) {
    let mut watching = watch(socket, HANG).expect("watch");
    drop(opener);
    let deadline = Instant::now() + HANG;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let news = watching
            .next_opened(left)
            .expect("the watch")
            .unwrap_or_else(|| panic!("no news of {session} within {HANG:?}"));
        if news.session == session {
            return;
        }
    }
}

fn canonical(path: &Path) -> String {
    path.canonicalize()
        .unwrap()
        .to_str()
        .expect("UTF-8")
        .to_owned()
}

fn owner(device: &str, label: &str) -> Owner {
    Owner {
        device: device.into(),
        label: label.into(),
    }
}

fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 only asks whether the pid exists.
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

fn a_nohup_job_dies_with_its_terminal(id: u32, argv: Vec<String>) {
    use hylla_sessions::terminals;
    let dir = socket_dir();
    let work = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(&dir.path().join("s.sock"));
    let name = terminals::session_name(id);
    let open = Open {
        argv: argv.clone(),
        ..shell(&name, work.path())
    };
    let mut client = Client::open(&daemon.socket, &open, READ).expect("open");
    let pid = client.attached().pid;
    client
        .send(b"nohup sleep 913 >/dev/null 2>&1 & echo bg-$((1+1)) $!\n")
        .unwrap();
    let seen = String::from_utf8_lossy(&read_until(&mut client, "bg-2 ")).into_owned();
    let job: u32 = seen
        .rsplit("bg-2 ")
        .next()
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|n| n.parse().ok())
        .expect("the job's pid");
    // Positive control: the job is in the terminal's session, so the session,
    // and not the hang-up alone, is what reaches it.
    // SAFETY: getsid takes a pid and no pointers.
    assert_eq!(
        unsafe { libc::getsid(job as libc::pid_t) },
        pid as libc::pid_t
    );

    terminals::close(&daemon.socket, id, CLOSE_GRACE, HANG).unwrap();
    let deadline = Instant::now() + HANG;
    while alive(pid) || alive(job) {
        if Instant::now() >= deadline {
            let (shell, job_alive) = (alive(pid), alive(job));
            // SAFETY: kill(2) on the job this test started, so it never
            // outlives a failed run.
            unsafe { libc::kill(job as libc::pid_t, libc::SIGKILL) };
            panic!("{argv:?}: after closing, shell alive {shell}, nohup job alive {job_alive}");
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// `shell`, opened in `space` under the person's `name`.
fn in_space(session: &str, cwd: &Path, space: &str, name: &str) -> Open {
    Open {
        space: Some(space.into()),
        name: Some(name.into()),
        name_max_chars: Some(NAME_MAX),
        ..shell(session, cwd)
    }
}

mod real_program {
    use super::*;

    /// A session is listed by what is in its foreground and where: the shell in
    /// the folder it opened in at a prompt, then a program started in another
    /// folder for as long as it runs. Its start and its last output are times
    /// every client reads alike.
    #[test]
    fn a_session_is_listed_by_its_foreground_program_and_folder() {
        let dir = socket_dir();
        let work = tempfile::tempdir().unwrap();
        let sub = work.path().join("deeper");
        std::fs::create_dir(&sub).unwrap();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let before = now_ms();
        let mut client =
            Client::open(&daemon.socket, &shell("s", work.path()), READ).expect("open");
        client.send(b"echo re$((2+2))dy\n").unwrap();
        read_until(&mut client, "re4dy");

        let at_prompt = listed_until(&daemon.socket, "s", |l| l.command.is_some());
        assert_eq!(at_prompt.command.as_deref(), Some("sh"));
        assert_eq!(at_prompt.folder, Some(canonical(work.path())));
        assert_eq!(at_prompt.argv, ["/bin/sh"]);
        assert_eq!(at_prompt.name, None);
        let started = at_prompt.started_ms.expect("a start");
        let printed = at_prompt.output_ms.expect("output");
        assert!(before <= started && started <= printed && printed <= now_ms());

        client.send(b"cd deeper && sleep 30\n").unwrap();
        let running = listed_until(&daemon.socket, "s", |l| {
            l.command.as_deref() == Some("sleep")
        });
        assert_eq!(running.folder, Some(canonical(&sub)));
        assert_eq!(running.started_ms, Some(started));

        // Control: an ended session has nothing in its foreground to name. An
        // exit, not a close: a session its client closed is not kept to list.
        client.send(b"\x03").unwrap();
        listed_until(&daemon.socket, "s", |l| l.command.as_deref() == Some("sh"));
        client.send(b"exit\n").unwrap();
        let ended = listed_until(&daemon.socket, "s", |l| l.exited.is_some());
        assert_eq!((ended.command, ended.folder), (None, None));
    }

    /// A name a person gives is kept by the daemon, so every app and device that
    /// lists the session shows it, and taking it away leaves none. A name that
    /// is blank, or would move a terminal's cursor or title, is refused with why.
    #[test]
    fn a_name_is_kept_until_taken_away_and_a_bad_one_is_refused() {
        let dir = socket_dir();
        let work = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let _client = Client::open(&daemon.socket, &shell("s", work.path()), HANG).expect("open");

        assert!(rename(&daemon.socket, "s", Some("HYLLA - MAIN"), NAME_MAX, HANG).unwrap());
        assert_eq!(
            listed(&daemon.socket, "s").name.as_deref(),
            Some("HYLLA - MAIN")
        );

        for bad in ["", "   ", "two\nlines", "\x1b]0;title\x07"] {
            match rename(&daemon.socket, "s", Some(bad), NAME_MAX, HANG) {
                Err(ClientError::Refused(why)) => assert!(why.contains("name"), "{why}"),
                other => panic!("{bad:?} was not refused: {other:?}"),
            }
        }
        assert_eq!(
            listed(&daemon.socket, "s").name.as_deref(),
            Some("HYLLA - MAIN"),
            "a refused name replaced the one kept"
        );

        assert!(rename(&daemon.socket, "s", None, NAME_MAX, HANG).unwrap());
        assert_eq!(listed(&daemon.socket, "s").name, None);
        assert!(!rename(&daemon.socket, "gone", Some("x"), NAME_MAX, HANG).unwrap());
    }

    /// Who has control of a terminal is the terminal's own state: the
    /// app relaunching and a phone coming back on a new link each arrive on a new
    /// connection, and each must find control where a person last left it. An
    /// owner a terminal would act on is refused, and the kept one stays.
    #[test]
    fn control_is_kept_by_the_daemon_across_new_connections() {
        let dir = socket_dir();
        let work = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let mut first = Client::open(&daemon.socket, &shell("s", work.path()), READ).expect("open");
        first.send(b"echo re$((2+2))dy\n").unwrap();
        read_until(&mut first, "re4dy");
        assert_eq!(
            listed(&daemon.socket, "s").owner,
            None,
            "nobody has used it"
        );

        let phone = owner("phone-7f3a", "iPhone");
        assert!(set_owner(&daemon.socket, "s", Some(&phone), HANG).unwrap());
        // The desktop app quitting: its connection goes, the shell stays.
        drop(first);
        let relaunched = Client::attach(&daemon.socket, "s", HANG).expect("attach again");
        assert_eq!(
            listed(&daemon.socket, "s").owner.as_ref(),
            Some(&phone),
            "a relaunch handed control back"
        );
        // And again, as the phone's dropped link comes back.
        drop(relaunched);
        let _back = Client::attach(&daemon.socket, "s", HANG).expect("attach a third time");
        assert_eq!(
            listed(&daemon.socket, "s").owner.as_ref(),
            Some(&phone),
            "a reconnect handed control back"
        );

        for bad in ["", "   ", "two\nlines", "\x1b]0;title\x07"] {
            for kept in [owner(bad, "iPhone"), owner("phone-7f3a", bad)] {
                match set_owner(&daemon.socket, "s", Some(&kept), HANG) {
                    Err(ClientError::Refused(why)) => assert!(why.contains("control"), "{why}"),
                    other => panic!("{kept:?} was not refused: {other:?}"),
                }
            }
        }
        assert_eq!(listed(&daemon.socket, "s").owner.as_ref(), Some(&phone));

        let desktop = owner("desktop", "this Mac");
        assert!(set_owner(&daemon.socket, "s", Some(&desktop), HANG).unwrap());
        assert_eq!(listed(&daemon.socket, "s").owner.as_ref(), Some(&desktop));
        assert!(set_owner(&daemon.socket, "s", None, HANG).unwrap());
        assert_eq!(listed(&daemon.socket, "s").owner, None);
        assert!(!set_owner(&daemon.socket, "gone", Some(&desktop), HANG).unwrap());
    }

    /// A terminal a person closed, from any device and by either way of closing,
    /// is remembered by the daemon, so a relaunched app drops its saved tab and
    /// keeps every other tab whose shell is gone. The record goes only
    /// with the daemon itself.
    #[test]
    fn a_closed_terminal_is_remembered_until_the_daemon_goes() {
        let dir = socket_dir();
        let work = tempfile::tempdir().unwrap();
        let socket = dir.path().join("s.sock");
        let daemon = Daemon::start(&socket);
        let mut clients = Vec::new();
        for name in ["dismissed", "hung-up", "kept"] {
            let mut client =
                Client::open(&daemon.socket, &shell(name, work.path()), READ).expect("open");
            client.send(b"echo re$((2+2))dy\n").unwrap();
            read_until(&mut client, "re4dy");
            clients.push(client);
        }
        assert_eq!(list_closed(&socket, HANG).unwrap(), Vec::<String>::new());

        // Settings, the phone, an agent and a pane closed by number all dismiss.
        assert!(dismiss(&socket, "dismissed", CLOSE_GRACE, HANG).unwrap());
        // A window still attached ends its own shell.
        clients[1].close().unwrap();
        listed_until(&socket, "kept", |_| {
            list_closed(&socket, HANG).unwrap().len() == 2
        });

        // The app quitting and starting again: every connection is new.
        drop(clients);
        assert_eq!(
            list_closed(&socket, HANG).unwrap(),
            vec!["dismissed".to_owned(), "hung-up".to_owned()],
            "a relaunch reads which terminals a person closed"
        );

        // A new terminal under a closed one's name, once the old one is gone, is
        // not closed.
        let deadline = Instant::now() + HANG;
        while list(&socket, left(deadline))
            .unwrap()
            .iter()
            .any(|l| l.session == "dismissed")
        {
            assert!(Instant::now() < deadline, "the closed terminal never went");
            thread::sleep(Duration::from_millis(20));
        }
        let _again = Client::open(&socket, &shell("dismissed", work.path()), HANG).expect("reopen");
        assert_eq!(
            list_closed(&socket, HANG).unwrap(),
            vec!["hung-up".to_owned()]
        );

        // The daemon going takes the record with it: the shells went too.
        drop(daemon);
        let _fresh = Daemon::start(&socket);
        assert_eq!(list_closed(&socket, HANG).unwrap(), Vec::<String>::new());
    }

    /// A move to a newer daemon keeps the record of what a person closed, as it
    /// keeps the terminals.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_handover_keeps_which_terminals_were_closed() {
        let dir = socket_dir();
        let work = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let mut client =
            Client::open(&daemon.socket, &shell("s", work.path()), READ).expect("open");
        client.send(b"echo re$((2+2))dy\n").unwrap();
        read_until(&mut client, "re4dy");
        drop(client);
        assert!(dismiss(&daemon.socket, "s", CLOSE_GRACE, HANG).unwrap());
        let new = hylla_sessions::handover(
            &daemon.socket,
            &hylla_sessions::Handover {
                exe: daemon.handover_exe(),
                timeout_ms: 10_000,
                client_write_timeout_ms: None,
                open_timeout_ms: None,
                input_timeout_ms: None,
            },
            Duration::from_secs(25),
        )
        .expect("the handover");
        assert_ne!(new, daemon.child.id());
        assert_eq!(
            list_closed(&daemon.socket, HANG).unwrap(),
            vec!["s".to_owned()]
        );
    }

    /// An invisible format character (Unicode category Cf) makes a name show
    /// different text from what is stored: a right-to-left override shows
    /// "evil tab" as "bat live". Each is refused, naming its code point, and the
    /// kept name stays.
    #[test]
    fn a_name_with_an_invisible_format_character_is_refused_by_its_code_point() {
        let dir = socket_dir();
        let work = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let _client = Client::open(&daemon.socket, &shell("s", work.path()), HANG).expect("open");

        // Positive control: visible letters from any script are a name.
        let kept = "café ✓ 日本 עברית";
        assert!(rename(&daemon.socket, "s", Some(kept), NAME_MAX, HANG).unwrap());
        assert_eq!(listed(&daemon.socket, "s").name.as_deref(), Some(kept));

        for (bad, point) in [
            ("\u{202E}evil tab", "U+202E"),
            ("zero\u{200B}width", "U+200B"),
            ("joiner\u{200D}", "U+200D"),
            ("\u{FEFF}bom", "U+FEFF"),
            ("isolate \u{2066}x", "U+2066"),
            ("soft\u{00AD}hyphen", "U+00AD"),
            ("tag\u{E0041}", "U+E0041"),
        ] {
            match rename(&daemon.socket, "s", Some(bad), NAME_MAX, HANG) {
                Err(ClientError::Refused(why)) => {
                    assert!(why.contains(point), "{bad:?}: {why}");
                }
                other => panic!("{bad:?} was not refused: {other:?}"),
            }
        }
        assert_eq!(
            listed(&daemon.socket, "s").name.as_deref(),
            Some(kept),
            "a refused name replaced the one kept"
        );
    }

    /// A program that turned the mouse on and never turned it off: a reset
    /// reaches the client attached now, and a client attaching later replays the
    /// session into the same modes the attached one is in.
    #[test]
    fn a_reset_reaches_the_viewer_now_and_every_later_replay() {
        let dir = socket_dir();
        let work = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let mut client =
            Client::open(&daemon.socket, &shell("s", work.path()), READ).expect("open");
        client
            .send(b"printf '\\033[?1049h\\033[?1002h\\033[?1006h\\033[?25lmo%sse\\n' u\n")
            .unwrap();
        let mut seen = client.replay().to_vec();
        seen.extend(read_until(&mut client, "mouse"));
        let replayed = |socket: &Path| {
            let later = Client::attach(socket, "s", HANG).expect("attach");
            let mut modes = Modes::default();
            modes.feed(later.replay());
            String::from_utf8(modes.header()).unwrap()
        };
        // Positive control: the switches reached the session, and its replay.
        assert_eq!(
            replayed(&daemon.socket),
            "\x1b[?1049h\x1b[?1002h\x1b[?1006h\x1b[?25l"
        );
        // That attach took the session over; this client follows by attaching
        // again, as the app does.
        let mut client = Client::attach(&daemon.socket, "s", READ).expect("attach");

        assert!(reset_modes(&daemon.socket, "s", HANG).unwrap());
        let deadline = Instant::now() + HANG;
        let mut live = Vec::new();
        while !live.windows(PROMPT_RESET.len()).any(|w| w == PROMPT_RESET) {
            assert!(
                Instant::now() < deadline,
                "the reset never reached the viewer"
            );
            match client.next_event() {
                Ok(Event::Output(bytes)) => live.extend(bytes),
                Err(ClientError::NoReply { .. }) => {}
                other => panic!("waiting for the reset: {other:?}"),
            }
        }
        assert_eq!(replayed(&daemon.socket), "");
        assert!(!reset_modes(&daemon.socket, "gone", HANG).unwrap());
    }

    /// Closing a terminal by its number hangs its shell up, and the program in
    /// it with it: both are gone, and so is the terminal. A number no terminal
    /// has is refused by name; an ended terminal is forgotten.
    #[test]
    fn closing_a_terminal_by_number_ends_its_shell_and_everything_in_it() {
        use hylla_sessions::terminals::{self, CloseError, Closed};
        let dir = socket_dir();
        let work = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let name = terminals::session_name(7);
        let mut client =
            Client::open(&daemon.socket, &shell(&name, work.path()), READ).expect("open");
        let pid = client.attached().pid;
        client.send(b"sleep 300 & echo bg-$((1+1)) $!\n").unwrap();
        let seen = String::from_utf8_lossy(&read_until(&mut client, "bg-2 ")).into_owned();
        let child: u32 = seen
            .rsplit("bg-2 ")
            .next()
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|n| n.parse().ok())
            .expect("the background program's pid");
        let (listed, others) = terminals::list(&daemon.socket, HANG).unwrap();
        assert_eq!(listed.iter().map(|t| t.id).collect::<Vec<_>>(), [7]);
        assert!(others.is_empty(), "{others:?}");

        assert_eq!(
            terminals::close(&daemon.socket, 7, CLOSE_GRACE, HANG).unwrap(),
            Closed::HungUp { pid }
        );
        let deadline = Instant::now() + HANG;
        while alive(pid)
            || alive(child)
            || !terminals::list(&daemon.socket, left(deadline))
                .unwrap()
                .0
                .is_empty()
        {
            assert!(
                Instant::now() < deadline,
                "after closing: shell alive {}, program alive {}",
                alive(pid),
                alive(child)
            );
            thread::sleep(Duration::from_millis(20));
        }
        assert!(matches!(
            terminals::close(&daemon.socket, 7, CLOSE_GRACE, HANG),
            Err(CloseError::NoSuchTerminal(7))
        ));

        let name = terminals::session_name(8);
        let mut ended =
            Client::open(&daemon.socket, &shell(&name, work.path()), HANG).expect("open");
        ended.send(b"exit 3\n").unwrap();
        listed_until(&daemon.socket, &name, |l| l.exited.is_some());
        drop(ended);
        assert_eq!(
            terminals::close(&daemon.socket, 8, CLOSE_GRACE, HANG).unwrap(),
            Closed::Forgotten
        );
        assert!(terminals::list(&daemon.socket, HANG).unwrap().0.is_empty());
    }

    /// A job kept from hang-ups with `nohup` still ends when its terminal closes:
    /// the hang-up first, then every process left in the terminal's session.
    #[test]
    fn closing_a_terminal_ends_a_nohup_job_in_it_too() {
        let shells: Vec<Vec<String>> = [
            vec!["/bin/sh"],
            vec!["/bin/bash"],
            // The shell most people's terminals run, with no startup files.
            vec!["/bin/zsh", "-f"],
        ]
        .into_iter()
        .filter(|argv| Path::new(argv[0]).is_file())
        .map(|argv| argv.into_iter().map(str::to_owned).collect())
        .collect();
        assert!(!shells.is_empty(), "no shell to test with");
        for (id, argv) in (9..).zip(shells) {
            a_nohup_job_dies_with_its_terminal(id, argv);
        }
    }

    /// A name longer than the declared limit is refused, naming the limit, and is
    /// never kept: the list stays as quick to read as it was.
    #[test]
    fn a_name_past_the_declared_limit_is_refused_and_the_list_stays_quick() {
        let dir = socket_dir();
        let work = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let _client = Client::open(&daemon.socket, &shell("s", work.path()), HANG).expect("open");

        let at_limit = "é".repeat(12);
        assert!(rename(&daemon.socket, "s", Some(&at_limit), 12, HANG).unwrap());
        for over in ["é".repeat(13), "x".repeat(20_000_000)] {
            match rename(&daemon.socket, "s", Some(&over), 12, HANG) {
                Err(ClientError::Refused(why)) => {
                    assert!(why.contains("12 characters"), "{why}");
                    assert!(why.contains("name_max_chars"), "{why}");
                }
                other => panic!(
                    "a {}-character name was not refused: {other:?}",
                    over.chars().count()
                ),
            }
        }
        let started = Instant::now();
        let now = listed(&daemon.socket, "s");
        assert_eq!(now.name.as_deref(), Some(at_limit.as_str()));
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "the list took {:?}",
            started.elapsed()
        );
    }

    /// An update moves every session to a new daemon; the name and the start
    /// move with it. macOS only, like `tests/it/handover.rs`: elsewhere the new daemon
    /// cannot watch adopted shells, so a handover is refused by design.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_handover_keeps_the_name_and_the_start() {
        let dir = socket_dir();
        let work = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let mut client =
            Client::open(&daemon.socket, &shell("s", work.path()), READ).expect("open");
        client.send(b"echo re$((2+2))dy\n").unwrap();
        read_until(&mut client, "re4dy");
        assert!(rename(&daemon.socket, "s", Some("HYLLA - SIG"), NAME_MAX, HANG).unwrap());
        let phone = owner("phone-7f3a", "iPhone");
        assert!(set_owner(&daemon.socket, "s", Some(&phone), HANG).unwrap());
        let before = listed(&daemon.socket, "s");
        drop(client);

        let new = hylla_sessions::handover(
            &daemon.socket,
            &hylla_sessions::Handover {
                exe: daemon.handover_exe(),
                timeout_ms: 10_000,
                client_write_timeout_ms: None,
                open_timeout_ms: None,
                input_timeout_ms: None,
            },
            Duration::from_secs(25),
        )
        .expect("the handover");
        assert_ne!(new, daemon.child.id());
        let after = listed(&daemon.socket, "s");
        assert_eq!(after.name.as_deref(), Some("HYLLA - SIG"));
        assert_eq!(after.owner, Some(phone));
        assert_eq!(after.started_ms, before.started_ms);
        assert_eq!(after.output_ms, before.output_ms);
        assert_eq!(after.argv, before.argv);
    }

    /// It fails when the listing loses a session's space or the name it was opened under, when the
    /// open's answer does not echo the space, or when an ordinary terminal gains either.
    #[test]
    fn the_listing_shows_the_space_and_the_name_and_the_answer_echoes_the_space() {
        let dir = socket_dir();
        let work = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let spaced = in_space("s", work.path(), "space-7", "HYLLA - BUILD");
        let client = Client::open(&daemon.socket, &spaced, HANG).expect("open in a space");
        assert!(client.attached().created);
        assert_eq!(client.attached().space.as_deref(), Some("space-7"));
        let plain = Client::open(&daemon.socket, &shell("p", work.path()), HANG).expect("open");
        assert_eq!(plain.attached().space, None);
        // A session made for a space is listed once its opener lets go of it.
        let_go(&daemon.socket, client, "s");

        let row = listed(&daemon.socket, "s");
        assert_eq!(row.space.as_deref(), Some("space-7"));
        assert_eq!(row.name.as_deref(), Some("HYLLA - BUILD"));
        let ordinary = listed(&daemon.socket, "p");
        assert_eq!((ordinary.space, ordinary.name), (None, None));
    }

    /// It fails when an open of a session already there changes its space or its name, or when the
    /// answer to it echoes the space it asked for instead of the one the session has.
    #[test]
    fn an_open_that_finds_the_session_there_ignores_its_space_and_name() {
        let dir = socket_dir();
        let work = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let first = in_space("s", work.path(), "space-7", "first");
        let first = Client::open(&daemon.socket, &first, HANG).expect("open");
        // Until its opener lets go, a plain open of it is refused as not ready.
        let_go(&daemon.socket, first, "s");
        let again = Open {
            name: Some("\x1b]0;title\x07".into()),
            ..in_space("s", work.path(), "space-8", "x")
        };
        let second = Client::open(&daemon.socket, &again, HANG).expect("open again");
        assert!(!second.attached().created);
        assert_eq!(second.attached().space.as_deref(), Some("space-7"));
        let now = listed(&daemon.socket, "s");
        assert_eq!(now.space.as_deref(), Some("space-7"));
        assert_eq!(now.name.as_deref(), Some("first"));
    }

    /// It fails when a name the rename rule refuses, or a name sent with no declared limit, opens a
    /// terminal.
    #[test]
    fn an_open_whose_name_breaks_the_rename_rule_is_refused_and_opens_nothing() {
        let dir = socket_dir();
        let work = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let over = Open {
            name_max_chars: Some(12),
            ..in_space("over", work.path(), "space-7", &"é".repeat(13))
        };
        let unlimited = Open {
            name_max_chars: None,
            ..in_space("unlimited", work.path(), "space-7", "fine")
        };
        let control = in_space("control", work.path(), "space-7", "two\nlines");
        for (open, said) in [
            (over, "12 characters"),
            (unlimited, "name_max_chars"),
            (control, "one line"),
        ] {
            match Client::open(&daemon.socket, &open, HANG) {
                Err(ClientError::Refused(why)) => assert!(why.contains(said), "{why}"),
                Ok(_) => panic!("{} opened", open.session),
                Err(e) => panic!("{}: {e}", open.session),
            }
        }
        assert_eq!(
            list(&daemon.socket, HANG).expect("list"),
            Vec::<Listed>::new()
        );
    }

    /// It fails when an empty space, or one that holds a control character, opens a terminal by
    /// either request; or when a space of any other shape is refused or changed.
    #[test]
    fn a_space_that_is_empty_or_breaks_a_line_is_refused_and_any_other_is_kept_as_given() {
        let dir = socket_dir();
        let work = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        for (session, space) in [("empty", ""), ("broken", "sp-1\nsp-2"), ("bell", "sp\u{7}")] {
            let open = in_space(session, work.path(), space, "fine");
            match Client::open(&daemon.socket, &open, HANG) {
                Err(ClientError::Refused(why)) => assert!(why.contains("space"), "{why}"),
                Ok(_) => panic!("{session} opened"),
                Err(e) => panic!("{session}: {e}"),
            }
            match Client::create(&daemon.socket, &open, HANG) {
                Err(ClientError::Refused(why)) => assert!(why.contains("space"), "{why}"),
                Ok(_) => panic!("{session} was created"),
                Err(e) => panic!("{session}: {e}"),
            }
        }
        assert_eq!(
            list(&daemon.socket, HANG).expect("list"),
            Vec::<Listed>::new()
        );
        let odd = "Équipe 7 / sp-ü!";
        let client = Client::open(
            &daemon.socket,
            &in_space("odd", work.path(), odd, "fine"),
            HANG,
        )
        .expect("a space of any other shape opens");
        assert_eq!(client.attached().space.as_deref(), Some(odd));
    }

    /// It fails when a request that only creates attaches to a session already there, takes it
    /// from its client, or does not say it was there; or when it does not create a new one.
    #[test]
    fn a_create_of_a_session_already_there_attaches_nobody_and_takes_nothing_over() {
        let dir = socket_dir();
        let work = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let mut first = Client::open(&daemon.socket, &shell("s", work.path()), READ).expect("open");

        let found = Client::create(
            &daemon.socket,
            &in_space("s", work.path(), "space-8", "x"),
            HANG,
        )
        .expect("create");
        assert!(matches!(found, Created::AlreadyThere));
        first.send(b"echo st$((1+1))ill\n").unwrap();
        read_until(&mut first, "st2ill");
        let now = listed(&daemon.socket, "s");
        assert_eq!((now.space, now.name), (None, None));

        let made = Client::create(
            &daemon.socket,
            &in_space("t", work.path(), "space-8", "T"),
            HANG,
        )
        .expect("create");
        let Created::New(made) = made else {
            panic!("a new session was said to be there");
        };
        assert!(made.attached().created);
        assert_eq!(made.attached().space.as_deref(), Some("space-8"));
        // A session made for a space is listed once its opener lets go of it.
        let_go(&daemon.socket, *made, "t");
        assert_eq!(
            listed(&daemon.socket, "t").space.as_deref(),
            Some("space-8")
        );
    }

    /// An update moves every session to a new daemon; its space goes with it. macOS only, like
    /// `tests/it/handover.rs`.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_handover_keeps_the_space() {
        let dir = socket_dir();
        let work = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(&dir.path().join("s.sock"));
        let spaced = in_space("s", work.path(), "space-7", "HYLLA - BUILD");
        let mut client = Client::open(&daemon.socket, &spaced, READ).expect("open");
        client.send(b"echo re$((2+2))dy\n").unwrap();
        read_until(&mut client, "re4dy");
        drop(client);

        let new = hylla_sessions::handover(
            &daemon.socket,
            &hylla_sessions::Handover {
                exe: daemon.handover_exe(),
                timeout_ms: 10_000,
                client_write_timeout_ms: None,
                open_timeout_ms: None,
                input_timeout_ms: None,
            },
            Duration::from_secs(25),
        )
        .expect("the handover");
        assert_ne!(new, daemon.child.id());
        let after = listed(&daemon.socket, "s");
        assert_eq!(after.space.as_deref(), Some("space-7"));
        assert_eq!(after.name.as_deref(), Some("HYLLA - BUILD"));
        let again = Client::attach(&daemon.socket, "s", HANG).expect("attach in the new daemon");
        assert_eq!(again.attached().space.as_deref(), Some("space-7"));
    }
}
