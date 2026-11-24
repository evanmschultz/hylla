//! Opens an ordinary terminal through the session daemon and types one line into it.
//!
//! This is a client of the daemon over its socket. It sends one request that only creates: a
//! session of that name that is already there is left as it is, and its client keeps it. Only
//! when the daemon answers that it created the session does it write the line, once, on that
//! same connection. Once the terminal shows the line back and starts a new line, it lets go of
//! the connection, and the shell runs on.
//!
//! The open request's environment can hold a secret word. Nothing here formats the request, its
//! environment or the line. Every reason an outcome carries is fixed words. The daemon's own
//! words for a refusal are left out, because they can quote the request.
//!
//! Nothing calls this yet: the piece that prepares a start will.

use std::fmt;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use hylla_sessions::client::{Reader, Writer};
use hylla_sessions::{Client, ClientError, Created, Event, Open};

/// What the Enter key of a keyboard sends. A terminal in its line mode turns it into a line
/// feed, and a shell that edits its own line takes it as the end of the line.
const LINE_END: u8 = b'\r';

/// How many of the line's last bytes the terminal must show back, before the line feed that
/// follows them, before the call lets go. The terminal shows them only once the daemon has read
/// the line's frame, and a daemon that drops a connection can lose a frame it has not read yet.
const ECHO_PROOF: usize = 16;

/// The longest bound a call runs under. A longer one is cut to this, so the time the call ends
/// at can always be worked out.
const LONGEST_BOUND: Duration = Duration::from_secs(3600);

/// The caller still waits, and the line is not written.
const WAITING: u8 = 0;
/// The talking thread took the right to write the line.
const WRITING: u8 = 1;
/// The caller stopped waiting before the line was written. The line is never written.
const GIVEN_UP: u8 = 2;

/// How one call of [`open_and_type()`] ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The daemon created the session, the line was written to it once, and the terminal showed
    /// the line's end back with a line feed after it, so the daemon passed the line and its end
    /// to the shell.
    Typed,
    /// The call refused its own input, or could not start, before it connected. Nothing was sent,
    /// so no terminal exists. This says nothing of whether a daemon is listening.
    NotTried(Reason),
    /// The connect failed, so nothing reached a daemon and no terminal exists.
    NotCreated(Reason),
    /// The daemon already held a session of that name. Nothing was typed into it, nothing was
    /// attached to it, and its client was not taken over.
    Existing,
    /// The open request may have been written, so the shell may exist and may hold the
    /// environment. The line was written at most once. Nothing more is written.
    Unknown(Reason),
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Typed => f.write_str("the terminal was opened and the line was typed"),
            Self::NotTried(why) => write!(f, "nothing was sent: {why}"),
            Self::NotCreated(why) => write!(f, "no terminal was opened: {why}"),
            Self::Existing => {
                f.write_str("a terminal of that name was already there; nothing was typed")
            }
            Self::Unknown(why) => write!(f, "the terminal may be open and the line lost: {why}"),
        }
    }
}

/// Why a call did not end as [`Outcome::Typed`]. Each is fixed words: none holds a part of the
/// open request, the line, or the daemon's own words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Reason {
    /// The bound was zero.
    #[error("the bound was zero")]
    NoTime,
    /// The line held a line feed or a carriage return.
    #[error("the line holds a line end, so it is more than one line")]
    ManyLines,
    /// The line held a control byte or a byte that is not plain ASCII, which a terminal or a
    /// shell can act on instead of typing.
    #[error("the line holds a byte that is not a plain character")]
    ControlByte,
    /// The line was empty or held only spaces. The terminal shows nothing that tells such a line
    /// from its prompt, so the call could never prove the line arrived.
    #[error("the line holds no character but spaces, so the terminal cannot show it back")]
    Blank,
    /// The connect failed, so the open request was never written.
    #[error("no session daemon is listening on the socket ({0})")]
    NoDaemon(io::ErrorKind),
    /// The thread that talks to the daemon did not start.
    #[error("the thread that talks to the session daemon did not start ({0})")]
    NoThread(io::ErrorKind),
    /// The daemon did not answer the open in time, or the bound ended before the line could be
    /// written. The line was not written. The session may exist and hold the environment, so the
    /// caller must dismiss it.
    #[error(
        "the session daemon did not answer within the bound; the session may exist and must be \
         dismissed"
    )]
    Unanswered,
    /// The daemon closed the connection before it answered the open.
    #[error("the session daemon closed the connection before it answered the open")]
    DaemonGone,
    /// The daemon refused the open.
    #[error("the session daemon refused the open")]
    Refused,
    /// The daemon speaks another protocol than this client.
    #[error("the session daemon speaks another protocol")]
    ProtocolMismatch,
    /// The open failed in another way, after its request may have been written.
    #[error("the open failed after its request may have been written")]
    OpenFailed,
    /// The daemon attached this call to a session that was already there, where it should have
    /// said the session was there. Its client may have been taken over.
    #[error("the session daemon attached a session that was already there")]
    AttachedExisting,
    /// The one write of the line failed. It may have reached the daemon in part.
    #[error("the write of the line failed")]
    LineNotWritten,
    /// The shell took no input, and the daemon said it dropped the line.
    #[error("the shell took no input, and the session daemon dropped the line")]
    LineDropped,
    /// Another client attached to the session, so the line may not have reached the shell.
    #[error("another client attached to the session")]
    TakenOver,
    /// The shell ended.
    #[error("the shell ended")]
    ShellEnded,
    /// The connection failed after the line was written.
    #[error("the connection failed after the line was written")]
    Unchecked,
    /// The bound ended after the write of the line began and before the terminal showed it.
    #[error("the bound ended before the terminal showed the line")]
    Unfinished,
    /// The thread that talks to the daemon ended without an outcome.
    #[error("the thread that talks to the session daemon ended without an outcome")]
    TalkerLost,
}

/// What the talking thread tells the caller.
enum Word {
    /// The line is written. This handle ends the connection from the caller's thread.
    Armed(Arc<Writer>),
    /// The call ended.
    Done(Outcome),
}

/// The bytes a call types, and the part of them the terminal shows back once it has them. It
/// has no `Debug`, so the line is never formatted.
struct Typing {
    /// The line and its end.
    typed: Vec<u8>,
    /// The line's last bytes, at most [`ECHO_PROOF`] of them. A shell that shows a long line in
    /// part keeps its end, where the cursor is, in view.
    echo: Vec<u8>,
}

impl Typing {
    /// `line` is one that [`refusal`] let through, so it is not empty and every byte of it is
    /// printable.
    fn new(line: &[u8]) -> Self {
        let mut typed = Vec::with_capacity(line.len() + 1);
        typed.extend_from_slice(line);
        typed.push(LINE_END);
        let echo = line[line.len().saturating_sub(ECHO_PROOF)..].to_vec();
        Self { typed, echo }
    }
}

/// Why `line` and `within` are not sent at all, or `None` when they can be.
fn refusal(line: &[u8], within: Duration) -> Option<Reason> {
    if within.is_zero() {
        return Some(Reason::NoTime);
    }
    if line.iter().any(|byte| matches!(byte, b'\n' | b'\r')) {
        return Some(Reason::ManyLines);
    }
    // A terminal acts on a control byte instead of typing it: one can end the shell or erase the
    // line. A shell with no locale can read a byte from 0x80 up as a key command.
    if line.iter().any(|byte| *byte < 0x20 || *byte >= 0x7f) {
        return Some(Reason::ControlByte);
    }
    if line.iter().all(|byte| *byte == b' ') {
        return Some(Reason::Blank);
    }
    None
}

/// Asks the session daemon on `socket` to open `open` and, only if the daemon says it created
/// the session, types `line` into it once, followed by a carriage return. It waits until the
/// terminal shows the line's end back and starts a new line. Then it lets go of the connection:
/// the shell runs on, and another client can attach to it.
///
/// `line` is one line of plain bytes with a character other than a space: one that holds a line
/// end or another control byte, or only spaces, is not sent, and the call is
/// [`Outcome::NotTried`]. The call returns within `within`, cut to one hour.
///
/// The open request is written at most once, and so is the line. No failure is tried again. A
/// daemon that already holds a session of that name says so and leaves it as it is: nothing is
/// typed, and a client attached to it is not taken over. A daemon that predates that request
/// cannot read it and refuses, which is [`Outcome::Unknown`]: it created nothing, but this call
/// cannot tell that refusal from another.
///
/// A thread does the talking, so a daemon that hangs cannot hold the caller past the bound. Once
/// the caller has stopped waiting, that thread writes no line. The thread can outlive the call:
///
/// - Until the line's write ends, each of its reads and writes waits at most the time the bound
///   had left when it connected. So it ends at most that long after the daemon last moved a
///   byte. A daemon that moves a byte within each such wait keeps it for as long as it goes on
///   sending its answer or taking the line.
/// - Once the line is written, the thread hands the caller the connection before it reads.
///   The caller ends the connection at its bound, which ends any read the thread is in, a frame
///   that stops part way among them. A thread that hands the connection over only after the
///   bound has no time left, and ends without a read.
pub fn open_and_type(socket: &Path, open: Open, line: &[u8], within: Duration) -> Outcome {
    if let Some(why) = refusal(line, within) {
        return Outcome::NotTried(why);
    }
    let within = within.min(LONGEST_BOUND);
    let deadline = Instant::now() + within;
    let typing = Typing::new(line);

    let state = Arc::new(AtomicU8::new(WAITING));
    let (tx, rx) = mpsc::channel();
    let talker = {
        let socket = socket.to_owned();
        let state = Arc::clone(&state);
        thread::Builder::new()
            .name("hylla-core-open-and-type".into())
            .spawn(move || {
                let outcome = talk(&socket, open, &typing, deadline, &state, &tx);
                // The caller has gone only when its bound ended first.
                let _ = tx.send(Word::Done(outcome));
            })
    };
    if let Err(e) = talker {
        return Outcome::NotTried(Reason::NoThread(e.kind()));
    }

    let mut armed = None;
    loop {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(Word::Armed(writer)) => armed = Some(writer),
            Ok(Word::Done(outcome)) => return outcome,
            Err(RecvTimeoutError::Disconnected) => return Outcome::Unknown(Reason::TalkerLost),
            Err(RecvTimeoutError::Timeout) => break,
        }
    }
    // The bound has ended. The line is not written from here on, unless its write began already.
    if state
        .compare_exchange(WAITING, GIVEN_UP, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
    {
        return Outcome::Unknown(Reason::Unanswered);
    }
    // The write began. The talking thread may have ended as the bound did.
    loop {
        match rx.try_recv() {
            Ok(Word::Armed(writer)) => armed = Some(writer),
            Ok(Word::Done(outcome)) => return outcome,
            Err(_) => break,
        }
    }
    if let Some(writer) = armed {
        // Ends a read the talking thread still waits in. The session keeps running.
        let _ = writer.disconnect();
    }
    Outcome::Unknown(Reason::Unfinished)
}

/// The whole exchange with the daemon, on the talking thread.
fn talk(
    socket: &Path,
    open: Open,
    typing: &Typing,
    deadline: Instant,
    state: &AtomicU8,
    tx: &Sender<Word>,
) -> Outcome {
    // The caller has stopped waiting, so nothing is sent; it has answered already.
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() || state.load(Ordering::SeqCst) != WAITING {
        return Outcome::Unknown(Reason::Unanswered);
    }
    let opened = Client::create(socket, &open, left);
    // The environment is held no longer than the open needs it.
    drop(open);
    let mut client = match opened {
        Ok(Created::New(client)) => *client,
        Ok(Created::AlreadyThere) => return Outcome::Existing,
        Err(e) => return open_failed(&e),
    };
    if !client.attached().created {
        let_go(client);
        return Outcome::Unknown(Reason::AttachedExisting);
    }
    // The caller's bound ended first: it has answered already, and no line is written.
    if state
        .compare_exchange(WAITING, WRITING, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        let_go(client);
        return Outcome::Unknown(Reason::Unanswered);
    }
    // The one write of the line. A failure drops the client, which closes its connection.
    if client.send(&typing.typed).is_err() {
        return Outcome::Unknown(Reason::LineNotWritten);
    }
    let Ok(parts) = client.into_parts() else {
        return Outcome::Unknown(Reason::Unchecked);
    };
    let mut reader = parts.reader;
    let writer = Arc::new(parts.writer);
    // A split reader waits without a bound, so the caller holds the way to end its read.
    let _ = tx.send(Word::Armed(Arc::clone(&writer)));
    let heard = shown_back(&mut reader, &typing.echo, deadline);
    // Ends this connection only. The daemon detaches it, and the session keeps running.
    let _ = writer.disconnect();
    heard.map_or(Outcome::Typed, Outcome::Unknown)
}

/// The outcome of an open that failed. Only a failed connect proves the request was never
/// written. The daemon's words for a refusal are not kept: they can quote the request.
fn open_failed(e: &ClientError) -> Outcome {
    match e {
        ClientError::DaemonNotRunning { source, .. } => {
            Outcome::NotCreated(Reason::NoDaemon(source.kind()))
        }
        ClientError::NoReply { .. } => Outcome::Unknown(Reason::Unanswered),
        ClientError::DaemonGone => Outcome::Unknown(Reason::DaemonGone),
        ClientError::Refused(_) => Outcome::Unknown(Reason::Refused),
        ClientError::ProtocolMismatch { .. } => Outcome::Unknown(Reason::ProtocolMismatch),
        _ => Outcome::Unknown(Reason::OpenFailed),
    }
}

/// Lets go of a connection on which nothing was typed. The session keeps running.
fn let_go(client: Client) {
    // A split that fails still drops both halves, which closes the connection.
    if let Ok(parts) = client.into_parts() {
        let _ = parts.writer.disconnect();
    }
}

/// Reads the session's output until the terminal has shown `echo` and a new line, and gives
/// `None` then. The daemon acknowledges no input, so the echo is the proof that it read the
/// line's frame. Any word against the line before that is the reason the line may be lost.
///
/// The rule: the line counts as shown when all the echo's bytes and then a line feed come as one
/// run, in order, with no byte between them, in output read after the line's write returned.
/// Escape sequences and carriage returns are left out of the output first: a terminal colours
/// and redraws a line with them, and puts a carriage return before its line feed. The run may
/// span frames. The line feed is the terminal's answer to the line's end, so a prompt or other
/// text that holds the line's bytes but does not end the line there proves nothing.
///
/// - A terminal that puts other bytes inside the run, as a shell can where it wraps a long line,
///   leaves the line unproven, and the call ends as [`Reason::Unfinished`] at its bound. So
///   does a terminal that does not show what is typed.
/// - The daemon marks no output as coming after an input. So output it sent before it read the
///   line can still be read after the write, and output that already holds the run proves the
///   line early.
fn shown_back(reader: &mut Reader, echo: &[u8], deadline: Instant) -> Option<Reason> {
    let mut seen = Echo::new(echo);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Some(Reason::Unfinished);
        }
        // A split reader waits without a bound of its own, so the wait for a frame is bounded
        // here.
        match reader.waiting(left) {
            Ok(true) => {}
            Ok(false) => return Some(Reason::Unfinished),
            Err(_) => return Some(Reason::Unchecked),
        }
        match reader.next_event() {
            Ok(Event::Output(bytes)) => {
                if seen.shown(&bytes) {
                    return None;
                }
            }
            Ok(Event::Exit(_)) => return Some(Reason::ShellEnded),
            Ok(Event::InputDropped { .. }) | Err(ClientError::InputStalled { .. }) => {
                return Some(Reason::LineDropped);
            }
            Err(ClientError::TakenOver) => return Some(Reason::TakenOver),
            Err(_) => return Some(Reason::Unchecked),
        }
    }
}

/// Looks for one run of the echo's bytes and a line feed in output that comes a frame at a
/// time, with escape sequences and carriage returns left out.
struct Echo<'a> {
    /// Never empty, and every byte of it printable.
    echo: &'a [u8],
    /// The output still to look in, with escape sequences and carriage returns left out: the
    /// end of what came before, too short to hold the run, and the newest frame.
    tail: Vec<u8>,
    /// Where the output so far stands in an escape sequence, which can span frames.
    escape: Escape,
}

impl<'a> Echo<'a> {
    fn new(echo: &'a [u8]) -> Self {
        Self {
            echo,
            tail: Vec::new(),
            escape: Escape::Plain,
        }
    }

    /// Whether the run has come, with `bytes` the newest output.
    fn shown(&mut self, bytes: &[u8]) -> bool {
        for &byte in bytes {
            let (shown, next) = self.escape.after(byte);
            self.escape = next;
            if shown {
                self.tail.push(byte);
            }
        }
        let run = self.echo.len() + 1;
        let echo = self.echo;
        let found = self
            .tail
            .windows(run)
            .any(|window| matches!(window.split_last(), Some((&b'\n', head)) if head == echo));
        if found {
            return true;
        }
        // A run that starts in this frame and ends in a later one starts in these bytes.
        let cut = self.tail.len().saturating_sub(run - 1);
        self.tail.drain(..cut);
        false
    }
}

/// Where output stands in an escape sequence. A sequence shows nothing of its own: it moves the
/// cursor, colours text or names the window.
#[derive(Clone, Copy)]
enum Escape {
    /// In no sequence.
    Plain,
    /// Just after the escape byte.
    Begun,
    /// In a control sequence, which ends at its final byte.
    Control,
    /// In a string, such as a window title, which ends at a bell or a string terminator.
    Text,
    /// In a string, just after an escape byte, which can start its terminator.
    TextEnding,
}

impl Escape {
    /// Whether `byte` is shown text, and where the output stands after it.
    fn after(self, byte: u8) -> (bool, Self) {
        match (self, byte) {
            (Self::Plain, 0x1b) => (false, Self::Begun),
            (Self::Plain, b'\r') => (false, Self::Plain),
            (Self::Plain, _) => (true, Self::Plain),
            (Self::Begun, b'[') => (false, Self::Control),
            (Self::Begun, b']' | b'P' | b'X' | b'^' | b'_') => (false, Self::Text),
            // Any other sequence is the escape byte and one more.
            (Self::Begun, _) => (false, Self::Plain),
            (Self::Control, 0x40..=0x7e) => (false, Self::Plain),
            (Self::Control, _) => (false, Self::Control),
            (Self::Text, 0x07) | (Self::TextEnding, b'\\') => (false, Self::Plain),
            (Self::Text | Self::TextEnding, 0x1b) => (false, Self::TextEnding),
            (Self::Text | Self::TextEnding, _) => (false, Self::Text),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixListener;

    use hylla_sessions::Attached;
    use hylla_sessions::proto::{self, Tag};

    use super::*;

    /// The failure bound of every wait here. A passing test never waits this long.
    const BOUND: Duration = Duration::from_secs(10);

    fn shell() -> Open {
        Open {
            session: "agent-1".into(),
            argv: vec!["/bin/sh".into()],
            cwd: None,
            env: Vec::new(),
            cols: 80,
            rows: 24,
            ring_bytes: 1024,
            space: None,
            name: None,
            name_max_chars: None,
        }
    }

    /// The answer of a daemon that created the session, with an empty replay.
    fn created_answer() -> Vec<u8> {
        let attached = Attached {
            pid: 1,
            created: true,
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

    fn listener() -> (tempfile::TempDir, std::path::PathBuf, UnixListener) {
        // Short: a unix socket path is capped near 104 bytes on macOS.
        let dir = tempfile::Builder::new()
            .prefix("ho")
            .tempdir()
            .expect("tempdir");
        let socket = dir.path().join("s.sock");
        let listener = UnixListener::bind(&socket).expect("bind the stand-in");
        (dir, socket, listener)
    }

    /// It fails when the talking thread writes the line after the caller gave up, while the
    /// daemon was still to answer the open.
    #[test]
    fn an_answer_after_the_caller_gave_up_gets_no_line() {
        let (_dir, socket, listener) = listener();
        let state = Arc::new(AtomicU8::new(WAITING));
        let caller = Arc::clone(&state);
        let stand_in = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept the call");
            stream
                .set_read_timeout(Some(BOUND))
                .expect("bound the stand-in's reads");
            for wanted in [Tag::Hello, Tag::Create] {
                let frame = proto::read_frame(&mut stream).expect("read a frame");
                assert_eq!(frame.map(|(tag, _)| tag), Some(wanted));
            }
            // The caller's bound ends between the open and its answer.
            caller.store(GIVEN_UP, Ordering::SeqCst);
            stream
                .write_all(&created_answer())
                .expect("answer the open");
            let mut rest = Vec::new();
            // Ends when the call closes its connection, or on the bound.
            let _ = stream.read_to_end(&mut rest);
            rest
        });
        let (tx, _rx) = mpsc::channel();
        let typing = Typing::new(b"echo typed");
        let outcome = talk(
            &socket,
            shell(),
            &typing,
            Instant::now() + BOUND,
            &state,
            &tx,
        );
        assert_eq!(outcome, Outcome::Unknown(Reason::Unanswered));
        let rest = stand_in.join().expect("the stand-in ran");
        assert!(
            rest.is_empty(),
            "the call wrote {} bytes after the answer",
            rest.len()
        );
    }

    /// It fails when the talking thread connects once the caller has given up.
    #[test]
    fn a_caller_that_gave_up_first_sends_nothing() {
        let (_dir, socket, listener) = listener();
        let state = AtomicU8::new(GIVEN_UP);
        let (tx, _rx) = mpsc::channel();
        let typing = Typing::new(b"echo typed");
        let outcome = talk(
            &socket,
            shell(),
            &typing,
            Instant::now() + BOUND,
            &state,
            &tx,
        );
        assert_eq!(outcome, Outcome::Unknown(Reason::Unanswered));
        listener
            .set_nonblocking(true)
            .expect("ask the listener without waiting");
        assert!(listener.accept().is_err(), "the call connected");
    }

    /// It fails when the proof of the echo is not the line's last bytes, or when the typed bytes
    /// lack the line's end.
    #[test]
    fn the_echo_is_the_line_s_last_bytes() {
        assert_eq!(Typing::new(b"true").echo, b"true");
        assert_eq!(Typing::new(b" x ").echo, b" x ");
        let long: Vec<u8> = (0..40).map(|at| b'a' + at % 26).collect();
        assert_eq!(Typing::new(&long).echo, &long[40 - ECHO_PROOF..]);
        assert_eq!(Typing::new(b"ok").typed, b"ok\r");
    }

    /// Whether `frames`, in order, show the echo `aab` and a new line.
    fn shown(frames: &[&[u8]]) -> bool {
        let mut seen = Echo::new(b"aab");
        frames.iter().any(|frame| seen.shown(frame))
    }

    /// It fails when the echo counts with bytes between its bytes or with no line feed right
    /// after it, when a run cut by a frame's end is missed, or when a false start hides the run
    /// that follows it.
    #[test]
    fn the_echo_is_one_run_with_nothing_between() {
        assert!(shown(&[b"$ aab\r\n"]));
        assert!(shown(&[b"$ a", b"ab\n"]));
        assert!(shown(&[b"a", b"a", b"b", b"\n"]));
        assert!(shown(&[b"aaab\n"]));
        assert!(shown(&[b"xa", b"a", b"", b"b", b"\r", b"\n"]));
        assert!(!shown(&[b"a-a-b\n"]));
        assert!(!shown(&[b"a a", b" b\n"]));
        assert!(!shown(&[b"ab", b"aa\n"]));
        assert!(!shown(&[b"ba", b"ba\n"]));
        assert!(!shown(&[b"$ aab"]));
        assert!(!shown(&[b"$ aab ", b"\n"]));
        assert!(!shown(&[b"aab$ \n"]));
    }

    /// It fails when an escape sequence or a carriage return inside the run hides it, when one
    /// split across frames does, or when an escape sequence's own bytes count as shown text.
    #[test]
    fn escape_sequences_and_carriage_returns_are_left_out() {
        assert!(shown(&[b"\x1b[31ma\x1b[0mab\r\n"]));
        assert!(shown(&[b"a\x1b[3", b"8;5;1ma", b"b\x1b[K\r\n"]));
        assert!(shown(&[b"aa\x1b]0;a title\x07b\n"]));
        assert!(shown(&[b"aa\x1b]0;a title\x1b", b"\\b\n"]));
        assert!(shown(&[b"a\ra\x1b=b\n"]));
        assert!(!shown(&[b"aa\x1b]0;b\n"]));
        assert!(!shown(&[b"\x1b[aab\n"]));
    }
}
