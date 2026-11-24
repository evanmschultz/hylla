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
    /// the line's end back with a line feed after it, which the call takes as its sign that the
    /// daemon passed the line on. A wrap that a line editor puts inside that end, where a long
    /// line meets the terminal's edge, does not break the proof, and a line feed counts as such a
    /// wrap, so the end can show on more than one line. Then the call let go. A session made for
    /// a space becomes visible to a listing and a watcher once the daemon has read that close,
    /// which can be just after the call returns: a caller who must see it waits for the
    /// watcher's news.
    ///
    /// The proof is not an acknowledgement by the daemon: output the daemon sent before it read
    /// the line can hold the same bytes and prove the line early. It does not prove that the
    /// shell ran the line, nor that an agent the line starts has started.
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
    /// environment. The line was written at most once. Nothing more is written. A connection
    /// the daemon answered is let go of, at the latest when the talking thread ends, so a
    /// session it created becomes visible and a person can dismiss it.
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
/// The rule, on output read after the line's write returned, with escape sequences left out:
///
/// - The echo's bytes come in order, and a line feed follows the last of them.
/// - A carriage return may come anywhere in the run: a terminal redraws a line with it and puts
///   one before its line feed.
/// - Between two of the echo's bytes at most one wrap may come, as a line editor puts one where a
///   long line meets the terminal's right edge: a line feed, or one space followed by a carriage
///   return, a line feed or both. A space the line itself has there may be read either way.
/// - Nothing else may come in the run. A second line feed between the same two bytes breaks it,
///   and so does a space after the echo's last byte.
///
/// The run may span frames. The final line feed is the terminal's answer to the line's end, so a
/// prompt or other text that holds the line's bytes but does not end the line there proves
/// nothing.
///
/// - A terminal that wraps in another way, such as with a backspace or by writing a byte of the
///   line again, leaves the line unproven, and the call ends as [`Reason::Unfinished`] at its
///   bound. So does a terminal that does not show what is typed.
/// - The daemon marks no output as coming after an input. So output it sent before it read the
///   line can still be read after the write, and output that already holds the run proves the
///   line early. A line feed in the run is read as a wrap, so such a run can span lines.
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

// The echo has at most `ECHO_PROOF` bytes, and each reading of it is one bit of a `u32`.
const _: () = assert!(ECHO_PROOF < u32::BITS as usize);

/// Looks for one run of the echo's bytes and a line feed, by the rule of [`shown_back`], in
/// output that comes a frame at a time. It keeps every way the output so far can be read as the
/// start of the run, one bit for each, so its memory does not grow with the output.
struct Echo<'a> {
    /// Never empty, at most [`ECHO_PROOF`] bytes, and every byte of it printable.
    echo: &'a [u8],
    /// Bit `i` is set when the output so far ends with the echo's first `i` bytes, as the rule
    /// reads them, and no wrap since. Bit 0 is never stored in any set: a run can start at any
    /// byte.
    at: u32,
    /// As `at`, then a space that can start a wrap. Only a carriage return or a line feed may
    /// follow it.
    spaced: u32,
    /// As `at`, then a space and a carriage return: a wrap, which a line feed may still end.
    returned: u32,
    /// As `at`, then a wrap that held a line feed. Another line feed ends the reading.
    fed: u32,
    /// Where the output so far stands in an escape sequence, which can span frames.
    escape: Escape,
}

impl<'a> Echo<'a> {
    fn new(echo: &'a [u8]) -> Self {
        Self {
            echo,
            at: 0,
            spaced: 0,
            returned: 0,
            fed: 0,
            escape: Escape::Plain,
        }
    }

    /// Whether the run has come, with `bytes` the newest output.
    fn shown(&mut self, bytes: &[u8]) -> bool {
        for &byte in bytes {
            let (shown, next) = self.escape.after(byte);
            self.escape = next;
            if shown && self.step(byte) {
                return true;
            }
        }
        false
    }

    /// Moves every reading on by one byte that is not part of an escape sequence, and gives
    /// whether that byte ends the run.
    fn step(&mut self, byte: u8) -> bool {
        let whole = 1_u32 << self.echo.len();
        match byte {
            b'\n' if self.at & whole != 0 => return true,
            // A carriage return keeps every reading, and makes a wrap of a space before it.
            b'\r' => {
                self.returned |= self.spaced;
                self.spaced = 0;
            }
            // A line feed is the one wrap a gap may hold, or ends the wrap a space began. A
            // reading that already had a line feed in this gap ends.
            b'\n' => {
                self.fed = self.at | self.spaced | self.returned;
                self.at = 0;
                self.spaced = 0;
                self.returned = 0;
            }
            _ => {
                let from = self.at | self.returned | self.fed | 1;
                let mut at = 0;
                for (i, &want) in self.echo.iter().enumerate() {
                    if from & (1 << i) != 0 && want == byte {
                        at |= 1 << (i + 1);
                    }
                }
                // A space can begin a wrap only between two of the echo's bytes.
                self.spaced = if byte == b' ' { self.at & !whole } else { 0 };
                self.at = at;
                self.returned = 0;
                self.fed = 0;
            }
        }
        false
    }
}

/// Where output stands in an escape sequence. A sequence shows nothing of its own: it moves the
/// cursor, colours text, picks a character set or names the window.
#[derive(Clone, Copy)]
enum Escape {
    /// In no sequence.
    Plain,
    /// Just after the escape byte.
    Begun,
    /// After the escape byte and one or more intermediate bytes, from 0x20 to 0x2f.
    Intermediate,
    /// In a control sequence, which ends at its final byte.
    Control,
    /// In a string, such as a window title, which ends at a bell or a string terminator.
    Text,
}

impl Escape {
    /// Whether `byte` is outside every escape sequence, and where the output stands after it.
    fn after(self, byte: u8) -> (bool, Self) {
        match (self, byte) {
            // An escape byte starts a sequence wherever it comes. In a string it also starts the
            // terminator, an escape byte and a backslash, which ends like any other sequence.
            (_, 0x1b) => (false, Self::Begun),
            (Self::Plain, _) => (true, Self::Plain),
            // These two cancel any sequence.
            (_, 0x18 | 0x1a) => (false, Self::Plain),
            // A terminal acts on any other control byte inside a sequence, which goes on after it.
            (Self::Begun | Self::Intermediate | Self::Control, 0x00..=0x1f) => (true, self),
            (Self::Begun, b'[') => (false, Self::Control),
            (Self::Begun, b']' | b'P' | b'X' | b'^' | b'_') => (false, Self::Text),
            (Self::Begun | Self::Intermediate, 0x20..=0x2f) => (false, Self::Intermediate),
            // Any other sequence ends at the byte after the escape byte or its intermediates.
            (Self::Begun | Self::Intermediate, _) => (false, Self::Plain),
            (Self::Control, 0x40..=0x7e) => (false, Self::Plain),
            (Self::Control, _) => (false, Self::Control),
            (Self::Text, 0x07) => (false, Self::Plain),
            (Self::Text, _) => (false, Self::Text),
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

    /// It fails when the echo counts with other bytes between its bytes or with no line feed
    /// right after it, when a run cut by a frame's end is missed, or when a false start hides the
    /// run that follows it.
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

    /// `line` as a terminal shows it with `wrap` put in after its first `at` bytes, after a
    /// prompt, and with the line feed of its end when `ended`.
    fn wrapped(line: &[u8], at: usize, wrap: &[u8], ended: bool) -> Vec<u8> {
        let mut out = b"$ ".to_vec();
        out.extend_from_slice(&line[..at]);
        out.extend_from_slice(wrap);
        out.extend_from_slice(&line[at..]);
        if ended {
            out.extend_from_slice(b"\r\n");
        }
        out
    }

    /// It fails when a long line that a line editor wraps inside its last bytes stays unproven,
    /// for a wrap of a space and a carriage return, of a carriage return and a line feed, or of
    /// either beside an erase to the end of the line; or when such output proves the line with
    /// no line feed after it.
    #[test]
    fn a_wrap_inside_the_echo_of_a_long_line_proves_it() {
        let line: Vec<u8> = (0..200).map(|at| b'a' + at % 26).collect();
        let typing = Typing::new(&line);
        let wraps: [&[u8]; 5] = [b" \r", b"\r\n", b" \x1b[K\r", b"\x1b[K\r\n", b" \r\x1b[K"];
        for wrap in wraps {
            for at in line.len() - ECHO_PROOF + 1..line.len() {
                let out = wrapped(&line, at, wrap, true);
                assert!(
                    Echo::new(&typing.echo).shown(&out),
                    "a wrap after byte {at}"
                );
                let cut = wrapped(&line, at, wrap, false);
                assert!(
                    !Echo::new(&typing.echo).shown(&cut),
                    "no line end, wrap after {at}"
                );
            }
        }
    }

    /// It fails when a line with two spaces where it wraps stays unproven: the wrap's space can
    /// be taken for one of the line's own.
    #[test]
    fn a_wrap_at_the_line_s_own_spaces_proves_it() {
        let mut line = vec![b'a'; 24];
        line.extend_from_slice(b"go  on");
        let typing = Typing::new(&line);
        for at in [26, 27, 28] {
            for wrap in [&b" \r"[..], b"\r\n"] {
                let out = wrapped(&line, at, wrap, true);
                assert!(
                    Echo::new(&typing.echo).shown(&out),
                    "a wrap after byte {at}"
                );
            }
        }
    }

    /// It fails when a byte that is no wrap counts as one: a space with no carriage return or
    /// line feed after it, two spaces, other output after the wrap, or a space after the line's
    /// last byte. It also fails when a wrap split across frames is missed.
    #[test]
    fn only_a_wrap_may_come_inside_the_echo() {
        assert!(shown(&[b"a", b" ", b"\r", b"ab\n"]));
        assert!(shown(&[b"a\r\nab\n"]));
        assert!(shown(&[b"a \nab\r\n"]));
        assert!(!shown(&[b"a ab\n"]));
        assert!(!shown(&[b"a  \rab\n"]));
        assert!(!shown(&[b"a \r-ab\n"]));
        assert!(!shown(&[b"aab \r\n"]));
        assert!(!shown(&[b"aa \rb"]));
    }

    /// It fails when a gap between two of the echo's bytes may hold more than one wrap: two line
    /// feeds, a blank line, two wraps of a space and a carriage return, or a space after a line
    /// feed. It also fails when a space, a carriage return and a line feed are not read as one
    /// wrap, or when each gap cannot hold a wrap of its own.
    #[test]
    fn at_most_one_wrap_comes_between_two_of_the_echo_s_bytes() {
        assert!(shown(&[b"a \r\nab\n"]));
        assert!(shown(&[b"a\n\rab\n"]));
        assert!(shown(&[b"a\na\nb\n"]));
        assert!(!shown(&[b"a\n\nab\n"]));
        assert!(!shown(&[b"a\r\n\r\nab\n"]));
        assert!(!shown(&[b"a \r \rab\n"]));
        assert!(!shown(&[b"a \r\n\nab\n"]));
        let line: Vec<u8> = (0..200).map(|at| b'a' + at % 26).collect();
        let typing = Typing::new(&line);
        for wrap in [&b"\r\n\r\n"[..], b" \r \r", b"\n \r"] {
            for at in line.len() - ECHO_PROOF + 1..line.len() {
                let out = wrapped(&line, at, wrap, true);
                assert!(
                    !Echo::new(&typing.echo).shown(&out),
                    "two wraps after byte {at}"
                );
            }
        }
    }

    /// It fails when a wrap whose erase sequence is cut by a frame's end is missed, or when the
    /// part before the cut proves the line.
    #[test]
    fn a_wrap_split_inside_its_escape_sequence_proves_it() {
        let line: Vec<u8> = (0..200).map(|at| b'a' + at % 26).collect();
        let typing = Typing::new(&line);
        for at in line.len() - ECHO_PROOF + 1..line.len() {
            let out = wrapped(&line, at, b" \x1b[K\r", true);
            // The prompt, the line's first `at` bytes, and the wrap's space, escape byte and `[`.
            let cut = 2 + at + 3;
            let mut seen = Echo::new(&typing.echo);
            assert!(
                !seen.shown(&out[..cut]),
                "proven before the wrap, after byte {at}"
            );
            assert!(seen.shown(&out[cut..]), "a wrap split after byte {at}");
        }
    }

    /// It fails when an escape byte inside a sequence or a string does not start a new sequence,
    /// so that the new sequence's bytes count as shown text or the text after it stays hidden;
    /// when a byte that cancels a sequence does not end it; or when a control byte a terminal acts
    /// on inside a sequence does not break the run.
    #[test]
    fn an_escape_byte_starts_a_new_sequence_wherever_it_comes() {
        assert!(shown(&[b"a\x1b[\x1b[31mab\n"]));
        assert!(shown(&[b"a\x1b\x1b[31mab\n"]));
        assert!(shown(&[b"aa\x1b]0;title\x1b[mb\n"]));
        assert!(shown(&[b"a\x1b[3\x18ab\n"]));
        assert!(!shown(&[b"a\x1b[3\x07mab\n"]));
    }

    /// It fails when an escape sequence with an intermediate byte, such as the one that picks a
    /// character set, is not left out whole, also when split across frames, or when its final
    /// byte counts as shown text.
    #[test]
    fn an_escape_sequence_with_intermediate_bytes_is_left_out_whole() {
        assert!(shown(&[b"a\x1b(Bab\n"]));
        assert!(shown(&[b"a\x1b", b"(", b"Bab\n"]));
        assert!(shown(&[b"a\x1b #8ab\n"]));
        assert!(!shown(&[b"a\x1b(ab\n"]));
    }
}
