//! The ingest ask on the wire. A daemon hands it to the handler its host set and refuses it
//! before anything runs while none is set. Progress reaches the asker, then the one answer. A
//! cancel frame or a dropped connection stops the ingest, and a handler that panics or gives no
//! answer costs only its own ask. Every answer names the daemon's build.

#![cfg(unix)]

use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use hylla_sessions::ingest::{
    INGEST_PANICKED_CODE, INGEST_UNANSWERED_CODE, INGEST_UNREADABLE_CODE, IngestHandler, IngestStop,
};
use hylla_sessions::proto::{self, Hello, Tag};
use hylla_sessions::serve::{ServeHook, Start, serve_with};
use hylla_sessions::{
    Config, Daemon, INGEST_BUILD, IngestAnswer, IngestAnswered, IngestAsk, IngestAskMode,
    NOT_HOSTED_CODE, PROTOCOL, ingest, list,
};

const TIMEOUT: Duration = Duration::from_secs(5);
/// The longest a handler that waits to be let go waits; a check that failed lets it go sooner
/// by dropping its sender.
const HELD: Duration = Duration::from_secs(10);

fn socket_dir() -> tempfile::TempDir {
    // Short: a unix socket path is capped near 104 bytes on macOS.
    tempfile::Builder::new()
        .prefix("hi")
        .tempdir()
        .expect("tempdir")
}

fn ask() -> IngestAsk {
    IngestAsk {
        build: INGEST_BUILD.into(),
        repo: "/abs/repo".into(),
        artifact_id: "a".into(),
        branch: "main".into(),
        data_root: "/abs/data".into(),
        mode: IngestAskMode::Structural,
        artifact_type: "code".into(),
        prompt_profile: "p".into(),
        ..IngestAsk::default()
    }
}

/// Binds a daemon on `socket` in this process and serves it on a thread of its own, with
/// `handler` set by its start-up hook when there is one. A daemon served in a process has no
/// way to be stopped, so its thread ends with this test's own process; it starts no process.
fn serving(socket: &Path, handler: Option<IngestHandler>) {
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
        let worked =
            handler.is_none_or(|handler| context.ingest_slot().answer_with(handler).is_ok());
        // WHY: the receiver is gone only once the check has already failed.
        let _ = set.send(worked);
        None
    });
    let socket = socket.to_owned();
    thread::spawn(move || {
        // WHY: a daemon that stops serving fails the check that talks to it.
        let _ = serve_with(daemon, &socket, Start::Serve, Some(hook));
    });
    assert!(
        matches!(was_set.recv_timeout(TIMEOUT), Ok(true)),
        "the hook did not run as asked"
    );
}

fn no_stop() -> IngestStop {
    Box::new(|| {})
}

/// A connection that has sent its `Hello` and `body` as an ingest ask.
fn raw_ask(socket: &Path, body: &[u8]) -> UnixStream {
    let mut stream = UnixStream::connect(socket).expect("connect");
    stream
        .set_read_timeout(Some(TIMEOUT))
        .expect("a read timeout");
    proto::write_json(&mut stream, Tag::Hello, &Hello { protocol: PROTOCOL }).expect("hello");
    proto::write_frame(&mut stream, Tag::IngestAsk, body).expect("the ask");
    stream
}

/// Reads frames past any progress to the answer, and checks that it names the daemon's build.
fn answer_on(stream: &mut UnixStream) -> IngestAnswer {
    loop {
        match proto::read_frame(stream).expect("a frame") {
            Some((Tag::IngestProgress, _)) => {}
            Some((Tag::IngestAnswer, body)) => {
                let answered: IngestAnswered =
                    proto::parse(Tag::IngestAnswer, &body).expect("an answer that reads");
                assert_eq!(answered.build.as_deref(), Some(INGEST_BUILD));
                return answered.answer;
            }
            other => panic!("not an ingest frame: {other:?}"),
        }
    }
}

fn code_of(answer: &IngestAnswer) -> &str {
    match answer {
        IngestAnswer::Refused { code, .. } | IngestAnswer::Failed { code, .. } => code,
        IngestAnswer::Done { .. } => "done",
        IngestAnswer::Cancelled { .. } => "cancelled",
    }
}

mod real_wait {
    use super::*;

    /// It fails when a daemon with no ingest handler hangs or answers anything but the refusal
    /// coded `core-not-hosted`, or makes a session before it refuses.
    #[test]
    fn a_daemon_with_no_ingest_handler_refuses_and_ingests_nothing() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        serving(&socket, None);
        let got = ingest(&socket, &ask(), TIMEOUT, |_| {}).expect("an answer");
        assert_eq!(code_of(&got.answer), NOT_HOSTED_CODE, "{got:?}");
        assert_eq!(got.build.as_deref(), Some(INGEST_BUILD), "{got:?}");
        assert!(list(&socket, TIMEOUT).expect("a listing").is_empty());
    }

    /// It fails when a progress frame the ingest says never reaches the asker, when the answer is
    /// lost or changed, or when a field of the ask is lost on the way to the handler.
    #[test]
    fn progress_then_the_answer_reach_the_asker() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let (seen_tx, seen_rx) = mpsc::channel::<()>();
        let seen_rx = std::sync::Mutex::new(Some(seen_rx));
        let handler: IngestHandler = Box::new(move |ask: IngestAsk, reply| {
            let seen = seen_rx
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
                .expect("one ask");
            thread::spawn(move || {
                reply.progress().say("walk");
                // The asker read the progress before the answer is given.
                let heard = seen.recv_timeout(HELD).is_ok();
                reply.answer(IngestAnswer::Done {
                    report: serde_json::json!({"repo": ask.repo, "heard": heard}),
                });
            });
            no_stop()
        });
        serving(&socket, Some(handler));
        let mut phases = Vec::new();
        let got = ingest(&socket, &ask(), TIMEOUT, |progress| {
            if progress.phase == "walk" {
                // WHY: the handler is gone only once the check has already failed.
                let _ = seen_tx.send(());
            }
            phases.push(progress.phase);
        })
        .expect("an answer");
        assert_eq!(
            got,
            IngestAnswered {
                answer: IngestAnswer::Done {
                    report: serde_json::json!({"repo": "/abs/repo", "heard": true})
                },
                build: Some(INGEST_BUILD.to_owned()),
            }
        );
        assert!(phases.contains(&"walk".to_owned()), "{phases:?}");
    }

    /// For a cancel frame and for a dropped connection: it fails when the handler's stop is not
    /// called; and, for the cancel frame, when the answer that follows is lost.
    #[test]
    fn a_cancel_frame_and_a_dropped_connection_each_stop_the_ingest_once() {
        for cancel_frame in [true, false] {
            let dir = socket_dir();
            let socket = dir.path().join("s.sock");
            let (stops_tx, stops) = mpsc::channel::<()>();
            let (entered_tx, entered) = mpsc::channel::<()>();
            let handler: IngestHandler = Box::new(move |_: IngestAsk, reply| {
                let (stop_tx, stop_rx) = mpsc::channel::<()>();
                // WHY: the receiver is gone only once the check has already failed.
                let _ = entered_tx.send(());
                thread::spawn(move || {
                    if stop_rx.recv_timeout(HELD).is_ok() {
                        reply.answer(IngestAnswer::Cancelled {
                            words: "stopped".into(),
                        });
                    }
                });
                let stops_tx = stops_tx.clone();
                Box::new(move || {
                    let _ = stops_tx.send(());
                    let _ = stop_tx.send(());
                })
            });
            serving(&socket, Some(handler));
            let body = serde_json::to_vec(&ask()).expect("an ask");
            let mut stream = raw_ask(&socket, &body);
            entered
                .recv_timeout(TIMEOUT)
                .expect("the handler got the ask");
            if cancel_frame {
                proto::write_frame(&mut stream, Tag::IngestCancel, &[]).expect("the cancel");
                assert_eq!(code_of(&answer_on(&mut stream)), "cancelled");
            } else {
                drop(stream);
            }
            assert!(
                stops.recv_timeout(TIMEOUT).is_ok(),
                "cancel frame {cancel_frame}: no stop"
            );
        }
    }

    /// It fails when a handler that panics, or one that drops its reply with no answer, leaves its
    /// asker with no answer, or takes the daemon down.
    #[test]
    fn a_panicking_or_silent_handler_answers_failed_and_the_daemon_serves_on() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let handler: IngestHandler = Box::new(|ask: IngestAsk, reply| {
            assert!(ask.artifact_id != "panics", "the handler's own panic");
            drop(reply);
            no_stop()
        });
        serving(&socket, Some(handler));
        let cases = [
            ("panics", INGEST_PANICKED_CODE),
            ("silent", INGEST_UNANSWERED_CODE),
        ];
        for (artifact_id, code) in cases {
            let sent = IngestAsk {
                artifact_id: artifact_id.into(),
                ..ask()
            };
            let got = ingest(&socket, &sent, TIMEOUT, |_| {})
                .expect("an answer")
                .answer;
            assert_eq!(code_of(&got), code, "{artifact_id}: {got:?}");
            list(&socket, TIMEOUT).expect("the daemon serves on");
        }
    }

    /// It fails when an ask that carries a key the ask does not declare (a secret, say) reaches the
    /// handler, or is answered with anything but the unreadable refusal.
    #[test]
    fn an_unreadable_ingest_ask_is_refused_and_reaches_no_handler() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        let (seen_tx, seen) = mpsc::channel::<()>();
        let handler: IngestHandler = Box::new(move |_: IngestAsk, _reply| {
            // WHY: the receiver is gone only once the check has already failed.
            let _ = seen_tx.send(());
            no_stop()
        });
        serving(&socket, Some(handler));
        let mut body = serde_json::to_value(ask()).expect("an ask");
        body["api_key"] = serde_json::json!("k");
        let mut stream = raw_ask(&socket, &serde_json::to_vec(&body).expect("a body"));
        assert_eq!(code_of(&answer_on(&mut stream)), INGEST_UNREADABLE_CODE);
        assert!(seen.try_recv().is_err(), "the ask reached the handler");
    }
}
