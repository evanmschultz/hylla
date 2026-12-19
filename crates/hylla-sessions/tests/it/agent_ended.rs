//! The ended ask on the wire. A daemon hands it to the ended handler its host set and sends the
//! handler's answer back, refuses it while none is set, and a socket with no daemon on it is an
//! ask that was not sent.

#![cfg(unix)]

use std::io::Read;
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use hylla_sessions::proto::{self, Refused, Tag};
use hylla_sessions::serve::{EndedHandler, ServeHook, Start, serve_with};
use hylla_sessions::{
    AgentEndedAnswer, AgentEndedAsk, AgentEndedError, Config, Daemon, NOT_HOSTED_CODE, agent_ended,
};

const TIMEOUT: Duration = Duration::from_secs(5);

fn socket_dir() -> tempfile::TempDir {
    // Short: a unix socket path is capped near 104 bytes on macOS.
    tempfile::Builder::new()
        .prefix("he")
        .tempdir()
        .expect("tempdir")
}

/// Binds a daemon on `socket` in this process and serves it on a thread of its own, with
/// `handler`, when given, set by its start-up hook. A daemon served in a process has no way to
/// be stopped, so its thread ends with this test's own process; it starts no process of its own.
fn serving(socket: &Path, handler: Option<EndedHandler>) {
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
        let done = handler.is_none_or(|handler| context.ended_slot().answer_with(handler).is_ok());
        // WHY: the receiver is gone only once the check has already failed.
        let _ = set.send(done);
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

fn ask(short_id: &str) -> AgentEndedAsk {
    AgentEndedAsk {
        short_id: short_id.to_owned(),
    }
}

mod real_wait {
    use super::*;

    /// The handler gets the short id the ask names, and its answer comes back as it gave it, a
    /// refusal too. Fails when the short id is changed on the way, or the answer is.
    ///
    /// Red: in `answer_ended` in `daemon.rs`, answer `Taken` with fixed words in place of
    /// `handler(ask)`.
    #[test]
    fn the_handler_gets_the_short_id_and_its_answer_comes_back() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        serving(
            &socket,
            Some(Box::new(|ask: AgentEndedAsk| {
                if ask.short_id == "nope00" {
                    AgentEndedAnswer::Refused {
                        code: "no-record".into(),
                        words: ask.short_id,
                    }
                } else {
                    AgentEndedAnswer::Taken {
                        words: ask.short_id,
                    }
                }
            })),
        );
        for (sent, want) in [
            (
                "abc234",
                AgentEndedAnswer::Taken {
                    words: "abc234".into(),
                },
            ),
            (
                "nope00",
                AgentEndedAnswer::Refused {
                    code: "no-record".into(),
                    words: "nope00".into(),
                },
            ),
        ] {
            let got = agent_ended(&socket, &ask(sent), TIMEOUT).expect("an answer");
            assert_eq!(got, want, "{sent}");
        }
    }

    /// A daemon whose host set no ended handler refuses the ask as hosting no core.
    ///
    /// Red: in `answer_ended`, answer `Taken` when no handler is set.
    #[test]
    fn a_daemon_with_no_handler_refuses_as_not_hosted() {
        let dir = socket_dir();
        let socket = dir.path().join("s.sock");
        serving(&socket, None);
        match agent_ended(&socket, &ask("abc234"), TIMEOUT) {
            Ok(AgentEndedAnswer::Refused { code, .. }) => assert_eq!(code, NOT_HOSTED_CODE),
            other => panic!("not refused as not hosted: {other:?}"),
        }
    }

    /// An old daemon's refusal identifies the ended tag, whether it reads the body or closes
    /// after the header. The large body keeps the send in progress for the early refusal.
    #[test]
    fn a_daemon_that_does_not_know_the_ended_tag_is_too_old() {
        const OLD_REFUSAL: &str = "the session daemon cannot read a frame on this connection: unknown frame tag 55; any session keeps running";
        for (read_body, short_id) in [
            (true, "abc234".to_owned()),
            (false, "a".repeat(1024 * 1024)),
        ] {
            let dir = socket_dir();
            let socket = dir.path().join("s.sock");
            let listener = UnixListener::bind(&socket).expect("bind the old peer");
            let peer = thread::spawn(move || {
                let (mut stream, _) = listener.accept().expect("accept the client");
                stream
                    .set_read_timeout(Some(TIMEOUT))
                    .expect("a read timeout");
                assert!(matches!(
                    proto::read_frame(&mut stream).expect("hello"),
                    Some((Tag::Hello, _))
                ));
                let mut header = [0; 5];
                stream.read_exact(&mut header).expect("the ended header");
                assert_eq!(header[0], 55, "the ended tag on the wire");
                if read_body {
                    let mut body = [0; br#"{"short_id":"abc234"}"#.len()];
                    let len = u32::try_from(body.len()).expect("small ask");
                    assert_eq!(header[1..], len.to_be_bytes());
                    stream.read_exact(&mut body).expect("the whole ended ask");
                    assert_eq!(&body, br#"{"short_id":"abc234"}"#);
                }
                let refusal = Refused {
                    message: OLD_REFUSAL.to_owned(),
                };
                proto::write_json(&mut stream, Tag::Refused, &refusal)
                    .expect("refuse the unknown tag");
            });
            let got = agent_ended(&socket, &ask(&short_id), TIMEOUT);
            peer.join().expect("the old peer");
            assert!(
                matches!(&got, Err(AgentEndedError::TooOld(why)) if why == OLD_REFUSAL),
                "read body: {read_body}, got {got:?}"
            );
        }
    }
}

/// A socket no daemon serves is an ask that was not sent.
#[test]
fn no_daemon_is_an_ask_not_sent() {
    let dir = socket_dir();
    let socket = dir.path().join("s.sock");
    let got = agent_ended(&socket, &ask("abc234"), TIMEOUT);
    assert!(matches!(got, Err(AgentEndedError::NotSent(_))), "{got:?}");
}
