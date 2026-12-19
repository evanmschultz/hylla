//! The launch ask on the wire. A daemon hands it to the handler its host set, refuses it before
//! anything is made while none is set, and keeps a slow or panicking handler from holding up any
//! other client. The client keeps an ask that never arrived whole apart from one whose answer was
//! lost. A daemon served in this process through `serve_with` gets its handler from its hook; the
//! real binary stands for a daemon whose host set none.

#![cfg(unix)]

use std::io::{self, Read};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use hylla_sessions::proto::{self, Hello, Mismatch, ProtoError, Refused, Tag};
use hylla_sessions::serve::{LaunchHandler, LaunchSlot, ServeHook, Start, serve_with};
use hylla_sessions::{
    AgentLaunchAnswer, AgentLaunchAsk, AgentLaunchError, ClientError, Config, Daemon,
    NOT_HOSTED_CODE, PROTOCOL, agent_launch, list,
};
use hylla_test_support::daemon_fixture::Program;

const BIN: &str = env!("CARGO_BIN_EXE_hylla-sessions");
const TIMEOUT: Duration = Duration::from_secs(5);
/// The longest a handler that waits to be let go waits; a check that failed lets it go sooner
/// by dropping its sender.
const HELD: Duration = Duration::from_secs(10);
/// The words a daemon answers an ask whose body does not read with.
const UNREADABLE_WORDS: &str =
    "the session daemon cannot read this launch ask; nothing was started";

fn socket_dir() -> tempfile::TempDir {
    // Short: a unix socket path is capped near 104 bytes on macOS.
    tempfile::Builder::new()
        .prefix("hs")
        .tempdir()
        .expect("tempdir")
}

fn ask(name: &str, prompt: &str, space: Option<&str>) -> AgentLaunchAsk {
    AgentLaunchAsk {
        agent_type: "builder".into(),
        name: name.into(),
        prompt: prompt.into(),
        folder: "/abs/lane".into(),
        space: space.map(str::to_owned),
        ..AgentLaunchAsk::default()
    }
}

/// An answer that carries every field of `ask` back: the type as the short id, the folder as
/// the session, and the prompt and the space in the words.
fn echoed(ask: AgentLaunchAsk) -> AgentLaunchAnswer {
    AgentLaunchAnswer::Typed {
        short_id: ask.agent_type,
        name: ask.name,
        session: ask.folder,
        terminal: Some(1),
        words: format!("{}|{:?}", ask.prompt, ask.space),
    }
}

fn echo() -> LaunchHandler {
    Box::new(echoed)
}

/// A handler that refuses every ask with `code`.
fn refusing(code: &'static str) -> LaunchHandler {
    Box::new(move |_: AgentLaunchAsk| AgentLaunchAnswer::Refused {
        code: code.into(),
        words: "refused".into(),
    })
}

/// Binds a daemon on `socket` in this process and serves it on a thread of its own, with
/// `handler` set by its start-up hook. The bind comes first, so a client that connects before
/// serving starts waits in the socket's queue. A daemon served in a process has no way to be
/// stopped, so its thread ends with this test's own process; it starts no process of its own.
fn serving(socket: &Path, handler: LaunchHandler) {
    let daemon = Daemon::bind(Config {
        socket: socket.to_owned(),
        client_write_timeout: TIMEOUT,
        open_timeout: TIMEOUT,
        input_timeout: TIMEOUT,
        relaunch: None,
    })
    .expect("bind a daemon");
    let (set, was_set) = mpsc::channel();
    let hook = ServeHook::new(move |context| {
        // WHY: the receiver is gone only once the check has already failed.
        let _ = set.send(context.launch_slot().answer_with(handler).is_ok());
        None
    });
    let socket = socket.to_owned();
    thread::spawn(move || {
        // WHY: a daemon that stops serving fails the check that talks to it.
        let _ = serve_with(daemon, &socket, Start::Serve, Some(hook));
    });
    assert_eq!(
        was_set.recv_timeout(TIMEOUT),
        Ok(true),
        "the hook set no handler"
    );
}

/// The real binary, serving on its socket, whose host sets no handler.
struct Binary {
    child: Child,
    socket: PathBuf,
    _program: Program,
}

impl Binary {
    /// With `fault` as its declared test fault.
    fn spawn(socket: &Path, fault: Option<&str>) -> Self {
        let program = Program::new(Path::new(BIN));
        let mut command = Command::new(program.path());
        command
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
            .stdin(Stdio::null());
        if let Some(fault) = fault {
            command.env("HYLLA_SESSIONS_TEST_IMPORT_FAULT", fault);
        }
        let child = command.spawn().expect("spawn hylla-sessions");
        // Owned from here, so a daemon that never listens is still ended by this check.
        let binary = Self {
            child,
            socket: socket.to_owned(),
            _program: program,
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while UnixStream::connect(socket).is_err() {
            assert!(Instant::now() < deadline, "never listened on {socket:?}");
            thread::sleep(Duration::from_millis(10));
        }
        binary
    }
}

impl Drop for Binary {
    fn drop(&mut self) {
        // Ends only this check's own child, through the handle it holds; already gone is fine.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Sends `body` as a launch ask on a connection of its own and reads the one answer frame.
fn raw_ask(socket: &Path, body: &[u8]) -> AgentLaunchAnswer {
    let mut stream = UnixStream::connect(socket).expect("connect");
    stream
        .set_read_timeout(Some(TIMEOUT))
        .expect("a read timeout");
    proto::write_json(&mut stream, Tag::Hello, &Hello { protocol: PROTOCOL }).expect("hello");
    proto::write_frame(&mut stream, Tag::AgentLaunch, body).expect("the ask");
    match proto::read_frame(&mut stream).expect("an answer frame") {
        Some((Tag::AgentLaunched, answer)) => {
            proto::parse(Tag::AgentLaunched, &answer).expect("an answer that reads")
        }
        other => panic!("not a launch answer: {other:?}"),
    }
}

/// The code of `answer`'s refusal, or `typed` and `unknown` for the other two outcomes.
fn code_of_raw(answer: &AgentLaunchAnswer) -> &str {
    match answer {
        AgentLaunchAnswer::Refused { code, .. } | AgentLaunchAnswer::Undone { code, .. } => code,
        AgentLaunchAnswer::Typed { .. } => "typed",
        AgentLaunchAnswer::Unknown { .. } => "unknown",
    }
}

mod real_program {
    use super::*;

    #[test]
    fn terminal_start_recognizes_its_own_ask_and_refuses_unknown_fields() {
        use std::io::Write;

        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let _daemon = Binary::spawn(&socket, None);
        let plain = serde_json::json!({"name":"check", "command":"pwd", "folder":"/"});
        let mut scoped = plain.clone();
        scoped["space"] = "work".into();
        scoped["asker"] = "builder".into();
        let mut unknown = plain.clone();
        unknown["prompt"] = "not an agent launch".into();

        for (case, ask, expected) in [
            ("plain", plain, NOT_HOSTED_CODE),
            ("scoped", scoped, NOT_HOSTED_CODE),
            ("unknown field", unknown, "ask-unreadable"),
        ] {
            let mut stream = UnixStream::connect(&socket).expect("connect");
            stream.set_read_timeout(Some(TIMEOUT)).expect("timeout");
            proto::write_json(&mut stream, Tag::Hello, &Hello { protocol: PROTOCOL })
                .expect("hello");
            // Send the public wire bytes, independent of the client's choice of tag.
            let body = serde_json::to_vec(&ask).unwrap();
            let mut frame = vec![53];
            frame.extend_from_slice(&u32::try_from(body.len()).unwrap().to_be_bytes());
            frame.extend_from_slice(&body);
            stream.write_all(&frame).expect("terminal start ask");
            let (tag, answer) = proto::read_frame(&mut stream)
                .unwrap()
                .unwrap_or_else(|| panic!("{case}: no terminal start answer"));
            assert_eq!(tag as u8, 54, "{case}: not a terminal start answer");
            let answer: serde_json::Value = proto::parse(tag, &answer).unwrap();
            assert_eq!(answer["outcome"], "refused", "{case}");
            assert_eq!(answer["code"], expected, "{case}");
        }
    }

    /// It fails when a daemon with no handler panics, hangs or answers anything but the refusal
    /// coded `core-not-hosted`, or when it makes a session before it refuses.
    #[test]
    fn a_daemon_with_no_handler_refuses_and_makes_nothing() {
        let dir = socket_dir();
        let daemon = Binary::spawn(&dir.path().join("s.sock"), None);
        let got =
            agent_launch(&daemon.socket, &ask("b-ada", "p", None), TIMEOUT).expect("an answer");
        match got {
            AgentLaunchAnswer::Refused { code, words } => {
                assert_eq!(code, NOT_HOSTED_CODE);
                assert!(!words.is_empty());
            }
            other => panic!("a daemon with no handler answered {other:?}"),
        }
        let listed = list(&daemon.socket, TIMEOUT).expect("a listing after the refusal");
        assert!(listed.is_empty(), "a session was made: {listed:?}");
    }

    /// It fails when an ask to a daemon too old to read it is anything but too old, for a small ask
    /// and for one larger than a socket's buffer. This daemon reads the whole ask before it refuses,
    /// so its answer always comes on the read path.
    #[cfg(debug_assertions)]
    #[test]
    fn a_daemon_too_old_for_the_launch_is_too_old() {
        for prompt_bytes in [2, 64 * 1024] {
            let dir = socket_dir();
            let daemon = Binary::spawn(
                &dir.path().join("s.sock"),
                Some(hylla_sessions::daemon::NO_AGENT_LAUNCH_FAULT),
            );
            let prompt = "p".repeat(prompt_bytes);
            match agent_launch(&daemon.socket, &ask("b-ada", &prompt, None), TIMEOUT) {
                Err(AgentLaunchError::TooOld(why)) => assert!(!why.is_empty(), "no reason"),
                other => panic!("{prompt_bytes} bytes: a daemon too old answered {other:?}"),
            }
            list(&daemon.socket, TIMEOUT).expect("it still lists its sessions");
        }
    }

    /// It fails when the parser's own words, which can quote the ask, reach the answer, or when an
    /// ask that does not read is answered with anything but the fixed refusal.
    #[test]
    fn an_ask_that_does_not_read_gets_the_fixed_words() {
        let dir = socket_dir();
        let daemon = Binary::spawn(&dir.path().join("s.sock"), None);
        for body in [
            &br#"{"agent_type":1}"#[..],
            &br#"{"agent_type":"b","name":"n","prompt":"SECRET-WORDS","folder":"/f","extra":"x"}"#
                [..],
        ] {
            match raw_ask(&daemon.socket, body) {
                AgentLaunchAnswer::Refused { code, words } => {
                    assert_eq!(code, "ask-unreadable");
                    assert_eq!(words, UNREADABLE_WORDS);
                }
                other => panic!("an ask that does not read was answered {other:?}"),
            }
        }
    }
}

/// Accepts one connection on `listener` within `TIMEOUT`, as a blocking stream.
fn accept_within(listener: &UnixListener) -> UnixStream {
    listener
        .set_nonblocking(true)
        .expect("a non-blocking listener");
    let deadline = Instant::now() + TIMEOUT;
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).expect("a blocking stream");
                return stream;
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                assert!(Instant::now() < deadline, "no client connected");
                thread::sleep(Duration::from_millis(10));
            }
            Err(e) => panic!("accept: {e}"),
        }
    }
}

/// Runs `agent_launch` against a peer on `socket` that stands for a daemon, with an ask whose
/// prompt is `prompt`. The peer reads the client's `Hello` and the 5-byte header of the ask,
/// then hands both the stream and that header to `peer`, and closes once `peer` returns.
fn against_peer(
    socket: &Path,
    prompt: &str,
    peer: impl FnOnce(&mut UnixStream, [u8; 5]),
) -> Result<AgentLaunchAnswer, AgentLaunchError> {
    let listener = UnixListener::bind(socket).expect("bind the peer");
    let (answered, answer) = mpsc::channel();
    let asker = {
        let socket = socket.to_owned();
        let sent = ask("b-ada", prompt, None);
        thread::spawn(move || {
            // WHY: the receiver is gone only once the check has already failed.
            let _ = answered.send(agent_launch(&socket, &sent, TIMEOUT));
        })
    };
    let mut stream = accept_within(&listener);
    stream
        .set_read_timeout(Some(TIMEOUT))
        .expect("a read timeout");
    match proto::read_frame(&mut stream).expect("a frame") {
        Some((Tag::Hello, _)) => {}
        other => panic!("the client did not open with hello: {other:?}"),
    }
    let mut header = [0u8; 5];
    stream.read_exact(&mut header).expect("the ask's header");
    assert_eq!(header[0], Tag::AgentLaunch as u8, "not a launch ask");
    peer(&mut stream, header);
    drop(stream);
    let got = answer.recv_timeout(TIMEOUT).expect("the client gave up");
    asker.join().expect("the asker");
    got
}

/// Reads the rest of the frame whose 5-byte header was `header`, so the ask arrived whole.
fn read_rest(stream: &mut UnixStream, header: [u8; 5]) {
    let len = u32::from_be_bytes([header[1], header[2], header[3], header[4]]);
    let mut body = vec![0u8; usize::try_from(len).expect("a length that fits")];
    stream.read_exact(&mut body).expect("the ask's body");
}

/// The error of an ask sent whole that may have started an agent; anything else fails the check.
fn may_have_started(got: Result<AgentLaunchAnswer, AgentLaunchError>) -> ClientError {
    match got {
        Err(AgentLaunchError::MayHaveStarted(e)) => e,
        other => panic!("an ask sent whole was read as {other:?}"),
    }
}

mod real_wait {
    use super::*;

    #[test]
    fn terminal_start_reports_an_old_daemons_unknown_tag_as_too_old() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let listener = UnixListener::bind(&socket).expect("private peer");
        let peer = thread::spawn(move || {
            let mut stream = accept_within(&listener);
            stream.set_read_timeout(Some(TIMEOUT)).unwrap();
            for tag in [Tag::Hello, Tag::TerminalStart] {
                assert_eq!(proto::read_frame(&mut stream).unwrap().unwrap().0, tag);
            }
            let message = "the session daemon cannot read a frame on this connection: unknown frame tag 53; any session keeps running".to_owned();
            proto::write_json(&mut stream, Tag::Refused, &Refused { message }).unwrap();
        });
        let ask = proto::TerminalStartAsk {
            name: "example".into(),
            folder: "/".into(),
            command: proto::TerminalStartCommand::Shell(":".into()),
            space: None,
            asker: None,
        };
        let answer = hylla_sessions::terminal_start(&socket, &ask, TIMEOUT);
        peer.join().unwrap();
        assert!(
            matches!(answer, Err(AgentLaunchError::TooOld(_))),
            "{answer:?}"
        );
    }

    /// It fails when a field of the ask is dropped or swapped on the way to the handler, when the
    /// handler's answer is changed on the way back, or when an ask with no space no longer reads.
    #[test]
    fn an_echo_handler_gets_every_field_of_the_ask() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        serving(&socket, echo());
        for space in [Some("work"), None] {
            let sent = ask("b-ada", "the first words", space);
            let got = agent_launch(&socket, &sent, TIMEOUT).expect("an answer");
            assert_eq!(got, echoed(ask("b-ada", "the first words", space)));
        }
    }

    /// It fails when the start profile an ask names is dropped or changed on the way to the
    /// daemon's handler, or when an ask that names none reaches it with one.
    #[test]
    fn the_daemon_hands_its_handler_the_start_profile_the_ask_names() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        serving(
            &socket,
            Box::new(|ask: AgentLaunchAsk| AgentLaunchAnswer::Refused {
                code: "seen".into(),
                words: format!("{:?}", ask.profile),
            }),
        );
        for profile in [Some("codex"), None] {
            let sent = AgentLaunchAsk {
                profile: profile.map(str::to_owned),
                ..ask("b-ada", "the first words", None)
            };
            let got = agent_launch(&socket, &sent, TIMEOUT).expect("an answer");
            assert_eq!(
                got,
                AgentLaunchAnswer::Refused {
                    code: "seen".into(),
                    words: format!("{:?}", profile.map(str::to_owned)),
                }
            );
        }
    }

    /// It fails when an ask that changes a word, a component or a variable of the start line
    /// reaches the handler, is refused without the words of the rule, or is refused as only
    /// unreadable; or when an ask with a start profile and a model, the control, does not reach the
    /// handler with both. A board launch may pick a start profile and a model only.
    #[test]
    fn a_launch_ask_with_a_start_line_edit_is_refused_by_the_rule_and_reaches_no_handler() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let (seen, heard) = mpsc::channel();
        let seen = Mutex::new(seen);
        serving(
            &socket,
            Box::new(move |ask: AgentLaunchAsk| {
                // WHY: the receiver is gone only once the check has already failed.
                let _ = seen
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .send((ask.profile.clone(), ask.model.clone()));
                AgentLaunchAnswer::Refused {
                    code: "seen".into(),
                    words: "seen".into(),
                }
            }),
        );
        let plain = br#"{"agent_type":"builder","name":"b-ada","prompt":"p","folder":"/abs/lane","profile":"codex","model":"m"}"#;
        assert_eq!(code_of_raw(&raw_ask(&socket, plain)), "seen");
        assert_eq!(
            heard.recv_timeout(TIMEOUT),
            Ok((Some("codex".to_owned()), Some("m".to_owned())))
        );
        assert_eq!(
            hylla_sessions::LAUNCH_EDIT_KEYS,
            ["set", "unset", "use", "word", "add", "drop"]
        );
        for (key, value) in [
            ("set", r#"["A=1"]"#),
            ("unset", r#"["B"]"#),
            ("use", r#"["2=c"]"#),
            ("word", r#"["1.1=x"]"#),
            ("add", r#"["3=d"]"#),
            ("drop", r#"["4"]"#),
        ] {
            let body = format!(
                r#"{{"agent_type":"builder","name":"b-ada","prompt":"p","folder":"/abs/lane","profile":"codex","model":"m","{key}":{value}}}"#
            );
            let got = raw_ask(&socket, body.as_bytes());
            assert_eq!(
                got,
                AgentLaunchAnswer::Refused {
                    code: hylla_sessions::LAUNCH_EDIT_REFUSED_CODE.into(),
                    words: hylla_sessions::LAUNCH_EDIT_REFUSED_WORDS.into(),
                },
                "{key}"
            );
            assert!(
                heard.try_recv().is_err(),
                "an ask with {key} reached the handler"
            );
        }
        let rule = "a board launch may pick a start profile and a model only";
        assert!(
            hylla_sessions::LAUNCH_EDIT_REFUSED_WORDS.contains(rule),
            "the refusal names the rule"
        );
        let misspelt =
        br#"{"agent_type":"builder","name":"b-ada","prompt":"p","folder":"/abs/lane","Model":"m"}"#;
        let AgentLaunchAnswer::Refused { words, .. } = raw_ask(&socket, misspelt) else {
            panic!("an unknown key was not refused");
        };
        assert_eq!(
            words, UNREADABLE_WORDS,
            "only a start line edit gets the rule's words"
        );
    }

    /// It fails when the handler runs on the accept loop or under a lock of the daemon: a listing
    /// asked for while the handler waits then never comes.
    #[test]
    fn a_waiting_handler_holds_up_no_other_client() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let (entered, handler_entered) = mpsc::channel::<()>();
        let (release, released) = mpsc::channel::<()>();
        let released = Mutex::new(released);
        let handler: LaunchHandler = Box::new(move |ask: AgentLaunchAsk| {
            // WHY: the receiver is gone only once the check has already failed.
            let _ = entered.send(());
            let _ = released
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .recv_timeout(HELD);
            echoed(ask)
        });
        serving(&socket, handler);
        let (answered, answer) = mpsc::channel();
        let asker = {
            let socket = socket.clone();
            thread::spawn(move || {
                // WHY: the receiver is gone only once the check has already failed.
                let _ = answered.send(agent_launch(&socket, &ask("b-ada", "p", None), TIMEOUT));
            })
        };
        handler_entered
            .recv_timeout(TIMEOUT)
            .expect("the handler was called");
        let listed = list(&socket, TIMEOUT).expect("a listing while the handler waits");
        assert!(listed.is_empty(), "{listed:?}");
        release.send(()).expect("the handler waits to be let go");
        let got = answer
            .recv_timeout(TIMEOUT)
            .expect("the launch answered")
            .expect("an answer");
        assert_eq!(got, echoed(ask("b-ada", "p", None)));
        asker.join().expect("the asker");
    }

    /// It fails when a handler that acted and then panicked is answered as a refusal, which says
    /// nothing was started, or when the panic stops the daemon answering others. The handler marks
    /// that it was reached before it panics, as a launch that started its agent would have.
    #[test]
    fn a_handler_that_panics_after_acting_may_have_started_and_costs_only_its_ask() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let (acted, did_act) = mpsc::channel();
        let acted = Mutex::new(acted);
        let handler: LaunchHandler = Box::new(move |_: AgentLaunchAsk| -> AgentLaunchAnswer {
            // WHY: the receiver is gone only once the check has already failed.
            let _ = acted
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .send(());
            panic!("the handler's own panic")
        });
        serving(&socket, handler);
        for _ in 0..2 {
            match agent_launch(&socket, &ask("b-ada", "p", None), TIMEOUT) {
                Err(AgentLaunchError::MayHaveStarted(_)) => {}
                other => panic!("a handler that acted and panicked was read as {other:?}"),
            }
            assert_eq!(
                did_act.recv_timeout(TIMEOUT),
                Ok(()),
                "the handler was reached"
            );
            list(&socket, TIMEOUT).expect("a listing after the panic");
        }
    }

    /// It fails when the slot is shared between daemons, as a static slot would be: one daemon then
    /// answers with the other's handler.
    #[test]
    fn two_daemons_in_one_process_answer_each_with_its_own_handler() {
        let dir = socket_dir();
        let (first, second) = (dir.path().join("a.sock"), dir.path().join("b.sock"));
        serving(&first, refusing("from-first"));
        serving(&second, refusing("from-second"));
        for (socket, want) in [(&first, "from-first"), (&second, "from-second")] {
            match agent_launch(socket, &ask("b-ada", "p", None), TIMEOUT).expect("an answer") {
                AgentLaunchAnswer::Refused { code, .. } => assert_eq!(code, want),
                other => panic!("{socket:?} answered {other:?}"),
            }
        }
    }

    /// It fails when an ask sent whole whose answer is lost is read as never sent, or when an ask
    /// to a socket nobody serves is read as one that may have started.
    #[test]
    fn a_lost_answer_may_have_started_and_no_daemon_sent_nothing() {
        let dir = socket_dir();
        let nobody = dir.path().join("none.sock");
        match agent_launch(&nobody, &ask("b-ada", "p", None), TIMEOUT) {
            Err(AgentLaunchError::NotSent(ClientError::DaemonNotRunning { .. })) => {}
            other => panic!("an ask to no daemon answered {other:?}"),
        }

        let lost = against_peer(&dir.path().join("s.sock"), "p", read_rest);
        may_have_started(lost);
    }

    /// It fails when a daemon too old for the launch, one that refuses the ask after its header
    /// and closes while the ask is still being sent, is read as anything but too old.
    #[test]
    fn a_daemon_that_refuses_during_the_send_is_too_old() {
        let dir = socket_dir();
        // Larger than both socket buffers, so the send is still under way when the peer closes.
        let prompt = "p".repeat(1024 * 1024);
        let got = against_peer(&dir.path().join("s.sock"), &prompt, |stream, _| {
            let message = format!(
                "the session daemon cannot read a frame on this connection: {}; any session keeps \
             running",
                ProtoError::UnknownTag(Tag::AgentLaunch as u8)
            );
            proto::write_json(stream, Tag::Refused, &Refused { message }).expect("the refusal");
        });
        match got {
            Err(AgentLaunchError::TooOld(why)) => assert!(!why.is_empty(), "no reason"),
            other => panic!("a refusal during the send was read as {other:?}"),
        }
    }

    /// It fails when a daemon of another protocol is read as one that may have started the agent:
    /// such a daemon reads nothing past the `Hello`.
    #[test]
    fn a_mismatch_after_the_ask_sent_nothing() {
        let dir = socket_dir();
        let got = against_peer(&dir.path().join("s.sock"), "p", |stream, header| {
            read_rest(stream, header);
            let theirs = Mismatch {
                protocol: PROTOCOL + 1,
                pid: 1,
            };
            proto::write_json(stream, Tag::Mismatch, &theirs).expect("the mismatch");
        });
        match got {
            Err(AgentLaunchError::NotSent(ClientError::ProtocolMismatch { .. })) => {}
            other => panic!("a mismatch was read as {other:?}"),
        }
    }

    /// It fails when an answer of the wrong kind, or a launch answer that does not read, to an ask
    /// sent whole is read as an ask that never arrived.
    #[test]
    fn a_wrong_answer_to_an_ask_sent_whole_may_have_started() {
        let dir = socket_dir();
        let listing = against_peer(&dir.path().join("a.sock"), "p", |stream, header| {
            read_rest(stream, header);
            proto::write_frame(stream, Tag::Listing, b"[]").expect("the answer");
        });
        let unexpected = may_have_started(listing);
        assert!(
            matches!(
                unexpected,
                ClientError::Proto(ProtoError::Unexpected { .. })
            ),
            "{unexpected:?}"
        );
        let unread = against_peer(&dir.path().join("b.sock"), "p", |stream, header| {
            read_rest(stream, header);
            proto::write_frame(stream, Tag::AgentLaunched, b"{}").expect("the answer");
        });
        let unread = may_have_started(unread);
        assert!(
            matches!(unread, ClientError::Proto(ProtoError::Json { .. })),
            "{unread:?}"
        );
    }

    /// It fails when the client waits for the launch's answer only as long as its connect bound,
    /// and not the launch's own: a launch slower than that bound is then read as lost.
    #[test]
    fn the_answer_is_waited_for_past_the_connect_bound() {
        let connect = Duration::from_millis(200);
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let (entered, handler_entered) = mpsc::channel::<()>();
        let (release, released) = mpsc::channel::<()>();
        let released = Mutex::new(released);
        let handler: LaunchHandler = Box::new(move |ask: AgentLaunchAsk| {
            // WHY: the receiver is gone only once the check has already failed.
            let _ = entered.send(());
            let _ = released
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .recv_timeout(HELD);
            echoed(ask)
        });
        serving(&socket, handler);
        let (answered, answer) = mpsc::channel();
        let asker = {
            let socket = socket.clone();
            thread::spawn(move || {
                // WHY: the receiver is gone only once the check has already failed.
                let _ = answered.send(agent_launch(&socket, &ask("b-ada", "p", None), connect));
            })
        };
        handler_entered
            .recv_timeout(TIMEOUT)
            .expect("the handler was called");
        // Three connect bounds on, the client must still be waiting.
        match answer.recv_timeout(connect * 3) {
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            other => panic!("the client stopped waiting at its connect bound: {other:?}"),
        }
        release.send(()).expect("the handler waits to be let go");
        let got = answer
            .recv_timeout(TIMEOUT)
            .expect("the launch answered")
            .expect("an answer");
        assert_eq!(got, echoed(ask("b-ada", "p", None)));
        asker.join().expect("the asker");
    }
}

/// It fails when a slot already set can be set again, or when a clone of a slot is a slot of
/// its own.
#[test]
fn a_set_slot_keeps_its_first_handler() {
    let slot = LaunchSlot::default();
    assert!(slot.answer_with(echo()).is_ok());
    assert!(slot.answer_with(echo()).is_err());
    assert!(slot.clone().answer_with(echo()).is_err());
}
