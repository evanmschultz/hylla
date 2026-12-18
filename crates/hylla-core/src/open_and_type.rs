//! Opens an ordinary terminal through the session daemon and types one line into it.
//!
//! This is a client of the daemon over its socket. It sends one request that only creates: a
//! session of that name that is already there is left as it is, and its client keeps it. Only
//! when the daemon answers that it created the session, and only once the new shell has shown
//! its first output, does it write the line, once, on that same connection. Any output counts:
//! what the daemon's answer replays, a banner, an rc file's text, zsh's end-of-line mark, a lone
//! escape. So nothing is typed ahead of the shell. The wait makes it unlikely, not impossible,
//! that the shell's first prompt lands inside the line's echo: where the terminal layer echoes
//! typed input on its own time, a prompt written after that first output can still come between
//! the echo's bytes. The proof then ends as unknown at the bound, unless a line editor draws the
//! whole line again and proves it before then. A shell that shows nothing
//! within the call's bound gets no line: the call asks the daemon to close that terminal. Once
//! the terminal shows the line back and starts a new line, it lets go of the connection, and the
//! shell runs on.
//!
//! The open request's environment can hold a secret word. Nothing here formats the request, its
//! environment or the line. Every reason an outcome carries is fixed words. The daemon's own
//! words for a refusal are left out, because they can quote the request.

use std::fmt;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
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
/// The daemon created the session, and the shell has shown no output yet. The caller still
/// waits, and the line is not written. A caller whose bound ends here answers that the shell
/// showed nothing, and the talking thread then closes the terminal.
const HEARING: u8 = 3;
/// The talking thread ended the wait for the shell's first output itself, so the line is never
/// written. It sends its outcome next, before it reads or writes again, so a caller whose bound
/// ends here waits for that outcome.
const ENDED: u8 = 4;

/// How one call of [`open_and_type()`] ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The daemon created the session, the line was written to it once, and the terminal showed
    /// the line's end back with a line feed after it, which the call takes as its sign that the
    /// daemon passed the line on. A wrap that a line editor puts inside that end, where a long
    /// line meets the terminal's edge, does not break the proof, and a line feed counts as such a
    /// wrap, so the end can show on more than one line. The byte after a wrap of a space and a
    /// carriage return may come once more after a carriage return, as zsh's line editor draws it
    /// again there; that is part of the same wrap. After the end's last byte, one wrap of a space
    /// and a carriage return may come before the line feed, as zsh's line editor writes when that
    /// byte lands in the terminal's last column. The end may hold no more wraps than a terminal
    /// of the session's width can put in it; where they fall is not checked. Then the call let go.
    /// A session made for a space becomes visible to a listing and a watcher once the daemon has
    /// read that close, which can be just after the call returns: a caller who must see it waits
    /// for the watcher's news.
    ///
    /// The proof is not an acknowledgement by the daemon: output the daemon sent before it read
    /// the line can hold the same bytes and prove the line early. It does not prove that the
    /// shell ran the line, nor that an agent the line starts has started.
    Typed,
    /// The call refused its own input, or could not start, before it connected. Nothing was sent,
    /// so no terminal exists. This says nothing of whether a daemon is listening.
    NotTried(Reason),
    /// No terminal exists: the connect failed, so nothing reached a daemon, or the daemon said it
    /// could not start the terminal, which it says only before it holds the session.
    NotCreated(Reason),
    /// The daemon already held a session of that name. Nothing was typed into it, nothing was
    /// attached to it, and its client was not taken over.
    Existing,
    /// The daemon created the session, and nothing was typed into it. With
    /// [`Reason::ShellSilent`] the shell showed no output within the bound, and the call asks the
    /// daemon, on its own connection to that session, to close the terminal; that close is sent
    /// by the talking thread, can come just after the call returns, and is not confirmed. With
    /// [`Reason::ShellEnded`] the shell ended before it showed any output.
    NotTyped(Reason),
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
            Self::NotTyped(why) => {
                write!(f, "the terminal was opened and nothing was typed: {why}")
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
    /// The daemon refused the open, in words that can also come after it made the session.
    #[error("the session daemon refused the open")]
    Refused,
    /// The daemon said it could not start the terminal. It says so only before it holds the
    /// session, so no terminal exists. It tries to end a shell it had started; one it could not
    /// stop may run on, outside any session.
    #[error("the session daemon could not start the terminal")]
    TerminalNotStarted,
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
    /// The shell showed no output within the bound, so the line was not written. The daemon was
    /// asked to close the terminal.
    #[error("the shell showed nothing within the bound; the terminal was asked to close")]
    ShellSilent,
    /// The connection failed after the daemon created the session and before the shell showed any
    /// output. The line was not written.
    #[error("the connection failed before the shell showed any output; nothing was typed")]
    Unheard,
    /// The daemon did not confirm publication after typing.
    #[error("the line was typed but the terminal was not confirmed listed")]
    NotListed,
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
pub(crate) fn refusal(line: &[u8], within: Duration) -> Option<Reason> {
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
/// the session, waits for the shell's first output and then types `line` into it once, followed
/// by a carriage return. It waits until the terminal shows the line's end back and starts a new
/// line. Then it lets go of the connection: the shell runs on, and another client can attach to
/// it.
///
/// Any output of the new session is its first output: what the daemon's answer replays, or a
/// frame of output after it. Output read before the line is written is never read as the line's
/// echo: the proof reads only frames read after the write, and a frame is read whole on one side
/// of the write. A shell that shows nothing before the bound ends gets no line, and the call is
/// [`Outcome::NotTyped`] with [`Reason::ShellSilent`]: the talking thread sends the daemon's
/// close for that session on its own connection, which hangs the shell up. A shell that ends
/// before it shows anything is [`Outcome::NotTyped`] with [`Reason::ShellEnded`].
///
/// `line` is one line of plain bytes with a character other than a space: one that holds a line
/// end or another control byte, or only spaces, is not sent, and the call is
/// [`Outcome::NotTried`]. The call returns within `within`, cut to one hour.
///
/// The open request is written at most once, and so is the line. No failure is tried again. A
/// daemon that already holds a session of that name says so and leaves it as it is: nothing is
/// typed, and a client attached to it is not taken over. A daemon that could not start the
/// terminal, such as a shell whose start folder is missing, says so before it holds the session,
/// which is [`Outcome::NotCreated`]. A daemon that predates that request cannot read it and
/// refuses, which is [`Outcome::Unknown`]: it created nothing, but this call cannot tell that
/// refusal from one that comes after the session is made.
///
/// A thread does the talking, so a daemon that hangs cannot hold the caller past the bound. Once
/// the caller has stopped waiting, that thread writes no line. The thread can outlive the call:
///
/// - Until the line's write ends, each of its reads and writes waits at most the time the bound
///   had left when it connected. So it ends at most that long after the daemon last moved a
///   byte. A daemon that moves a byte within each such wait keeps it for as long as it goes on
///   sending its answer or taking the line. The wait for the shell's first output is such a read.
///   It starts once the connect and the open's answer are done, and no new read starts after the
///   bound. So the thread hears that the shell stayed silent, and sends the close, at most the
///   time the bound had left at the connect after the bound ends.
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
                // The caller has gone only when its bound ended first.
                if let Some(outcome) = talk(&socket, open, &typing, deadline, &state, &tx) {
                    let _ = tx.send(Word::Done(outcome));
                }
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
    after_bound(&state, &rx, armed)
}

/// How the call ends once its bound has ended and the talking thread has not said, given the
/// connection the thread handed over, if it did.
fn after_bound(state: &AtomicU8, rx: &Receiver<Word>, mut armed: Option<Arc<Writer>>) -> Outcome {
    // The bound has ended. The line is not written from here on, unless its write began already.
    if state
        .compare_exchange(WAITING, GIVEN_UP, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
    {
        return Outcome::Unknown(Reason::Unanswered);
    }
    // The session was made and its shell has shown nothing: the talking thread closes it.
    if state
        .compare_exchange(HEARING, GIVEN_UP, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
    {
        return Outcome::NotTyped(Reason::ShellSilent);
    }
    // The talking thread ended the wait itself, and nothing was written. Its outcome comes next,
    // with no read or write before it, so this wait is short.
    if state.load(Ordering::SeqCst) == ENDED {
        return match rx.recv() {
            Ok(Word::Done(outcome)) => outcome,
            // No line was written, so no connection was handed over.
            Ok(Word::Armed(_)) | Err(_) => Outcome::Unknown(Reason::TalkerLost),
        };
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

/// The whole exchange with the daemon, on the talking thread. `None` when it has sent its
/// outcome on `tx` itself.
fn talk(
    socket: &Path,
    open: Open,
    typing: &Typing,
    deadline: Instant,
    state: &AtomicU8,
    tx: &Sender<Word>,
) -> Option<Outcome> {
    // The caller has stopped waiting, so nothing is sent; it has answered already.
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() || state.load(Ordering::SeqCst) != WAITING {
        return Some(Outcome::Unknown(Reason::Unanswered));
    }
    // The width bounds how many wraps the terminal can put inside the line's end.
    let cols = open.cols;
    let opened = Client::create(socket, &open, left);
    // The environment is held no longer than the open needs it.
    drop(open);
    let mut client = match opened {
        Ok(Created::New(client)) => *client,
        Ok(Created::AlreadyThere) => return Some(Outcome::Existing),
        Err(e) => return Some(open_failed(&e)),
    };
    if !client.attached().created {
        let_go(client);
        return Some(Outcome::Unknown(Reason::AttachedExisting));
    }
    // The caller's bound ended first: it has answered already, and no line is written.
    if state
        .compare_exchange(WAITING, HEARING, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        let_go(client);
        return Some(Outcome::Unknown(Reason::Unanswered));
    }
    let ended = first_output(&mut client, deadline, state).err();
    let next = if ended.is_some() { ENDED } else { WRITING };
    // A caller whose bound ended while the shell had shown nothing has answered that it stayed
    // silent, so its terminal is closed, whatever came after.
    if state
        .compare_exchange(HEARING, next, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Some(silent(client));
    }
    if let Some(outcome) = ended {
        // A caller whose bound ends now waits for this word, so it goes before the close and the
        // let-go, which can wait on the daemon.
        let _ = tx.send(Word::Done(outcome));
        if outcome == Outcome::NotTyped(Reason::ShellSilent) {
            let _ = silent(client);
        } else {
            let_go(client);
        }
        return None;
    }
    // The one write of the line. A failure drops the client, which closes its connection.
    if client.send(&typing.typed).is_err() {
        return Some(Outcome::Unknown(Reason::LineNotWritten));
    }
    let Ok(parts) = client.into_parts() else {
        return Some(Outcome::Unknown(Reason::Unchecked));
    };
    let mut reader = parts.reader;
    let writer = Arc::new(parts.writer);
    // A split reader waits without a bound, so the caller holds the way to end its read.
    let _ = tx.send(Word::Armed(Arc::clone(&writer)));
    let heard = shown_back(&mut reader, &typing.echo, cols, deadline);
    // Ends this connection only. The daemon detaches it, and the session keeps running.
    let _ = writer.disconnect();
    Some(heard.map_or(Outcome::Typed, Outcome::Unknown))
}

/// The outcome of an open that failed. Only a failed connect, or the daemon's words that it could
/// not start the terminal, prove that no session exists. The daemon's words for a refusal are
/// read only for that and are not kept: they can quote the request.
fn open_failed(e: &ClientError) -> Outcome {
    match e {
        ClientError::DaemonNotRunning { source, .. } => {
            Outcome::NotCreated(Reason::NoDaemon(source.kind()))
        }
        ClientError::NoReply { .. } => Outcome::Unknown(Reason::Unanswered),
        ClientError::DaemonGone(_) => Outcome::Unknown(Reason::DaemonGone),
        ClientError::Refused(words) if not_started(words) => {
            Outcome::NotCreated(Reason::TerminalNotStarted)
        }
        ClientError::Refused(_) => Outcome::Unknown(Reason::Refused),
        ClientError::ProtocolMismatch { .. } => Outcome::Unknown(Reason::ProtocolMismatch),
        _ => Outcome::Unknown(Reason::OpenFailed),
    }
}

/// How the daemon's refusal of a create begins when it could not start the terminal. It sends
/// these only from the part of the create that runs before the session is held, and it tries to
/// end a shell it had started there. The first quotes the shell's arguments in brackets. The
/// refusal while the daemon moves to a newer version can come after the session is made, in the
/// same words as before it, so it stays unknown. So do the other refusals, which made nothing
/// but name no such step. These are the words of this daemon: the protocol gives a refusal no
/// kind that says nothing was made.
const NOT_STARTED_WORDS: [&str; 4] = [
    "cannot start [",
    "cannot set up the PTY: ",
    "cannot start the output reader: ",
    "cannot start the exit waiter: ",
];

/// Whether the daemon's `words` for a refusal say it could not start the terminal.
fn not_started(words: &str) -> bool {
    NOT_STARTED_WORDS
        .iter()
        .any(|start| words.starts_with(start))
}

/// Waits on `client`, a connection to a session the daemon has just created, until the shell
/// has shown its first output, and gives `Ok` then. The replay the daemon's answer carried
/// counts. The bytes read here are dropped: they come before the line, so they are never its
/// echo. Each read waits at most the time the bound had left when the call connected, and none
/// starts once `deadline` has passed or the caller has stopped waiting. The `Err` is how the
/// call ends instead, with nothing typed.
fn first_output(client: &mut Client, deadline: Instant, state: &AtomicU8) -> Result<(), Outcome> {
    if !client.replay().is_empty() {
        return Ok(());
    }
    loop {
        if Instant::now() >= deadline || state.load(Ordering::SeqCst) != HEARING {
            return Err(Outcome::NotTyped(Reason::ShellSilent));
        }
        match client.next_event() {
            Ok(Event::Output(bytes)) if !bytes.is_empty() => return Ok(()),
            Ok(Event::Output(_)) => {}
            Ok(Event::Exit(_)) => return Err(Outcome::NotTyped(Reason::ShellEnded)),
            Err(ClientError::NoReply { .. }) => {
                return Err(Outcome::NotTyped(Reason::ShellSilent));
            }
            Err(ClientError::TakenOver) => return Err(Outcome::Unknown(Reason::TakenOver)),
            Ok(Event::InputDropped { .. }) | Err(_) => {
                return Err(Outcome::Unknown(Reason::Unheard));
            }
        }
    }
}

/// Ends the terminal of a shell that showed nothing, through the daemon's close for the session
/// `client` is attached to, and lets go of the connection. The daemon hangs the shell up; it
/// reads the close before the connection's end, as frames come in order. A close that cannot be
/// sent is not tried again.
fn silent(mut client: Client) -> Outcome {
    let _ = client.close();
    let_go(client);
    Outcome::NotTyped(Reason::ShellSilent)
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
/// - After a wrap of one space and a carriage return, with no line feed, the one byte that comes
///   next may come once more after a carriage return, as zsh's line editor draws it again there.
///   That is still the same one wrap. A byte drawn again anywhere else breaks the run.
/// - The whole run holds at most [`wraps_allowed`] wraps for the echo's length and the
///   session's width `cols`: one for each `cols` gaps between the echo's bytes, rounded up,
///   and never fewer than one. That is the most a terminal of that width can put in the echo.
///   A width of zero allows one. So an echo of [`ECHO_PROOF`] bytes at a width of one less than
///   that or more allows exactly one wrap.
/// - After the echo's last byte, one space followed by a carriage return may come before the
///   line feed, as zsh's line editor wraps a line whose last byte lands in the terminal's last
///   column. It is one wrap, counted like the others.
/// - Nothing else may come in the run. A second line feed between the same two bytes breaks it,
///   and so does, after the echo's last byte, a space with no carriage return after it, a second
///   space, or any other byte that shows.
///
/// The run may span frames. The final line feed is the terminal's answer to the line's end, so a
/// prompt or other text that holds the line's bytes but does not end the line there proves
/// nothing.
///
/// - A terminal that wraps in another way, such as with a backspace, by writing more than one
///   byte again, or with a line feed and no carriage return after a space after the echo's last
///   byte, leaves the line unproven, and the
///   call ends as [`Reason::Unfinished`] at its bound. So does a terminal that does not show what is typed.
/// - The daemon marks no output as coming after an input. So output it sent before it read the
///   line can still be read after the write, and output that already holds the run proves the
///   line early. A line feed in the run is read as a wrap, so such a run can span as many lines
///   as the width allows wraps.
/// - Only the count of wraps is checked, not the distance between them. A terminal puts its
///   wraps `cols` bytes apart, so on a narrow terminal output with wraps closer together can
///   still prove the line.
fn shown_back(reader: &mut Reader, echo: &[u8], cols: u16, deadline: Instant) -> Option<Reason> {
    let mut seen = Echo::new(echo, cols);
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

/// The most wraps the run of [`shown_back`] may hold, for an echo of `len` bytes on a terminal
/// `cols` columns wide. A wrap comes only in a gap between two of the echo's bytes, and a
/// terminal wraps once in each `cols` columns, so it allows one for each `cols` gaps, rounded
/// up, and never fewer than one. A terminal reports a width of zero when it does not know its
/// width, and that allows one.
fn wraps_allowed(len: usize, cols: u16) -> usize {
    match cols {
        0 => 1,
        cols => len.saturating_sub(1).div_ceil(usize::from(cols)).max(1),
    }
}

/// Bit sets of readings, one for each count of wraps a reading holds. A reading holds at most
/// [`Echo::most`] wraps, which is below [`ECHO_PROOF`].
type ByWraps = [u32; ECHO_PROOF];

/// Looks for one run of the echo's bytes and a line feed, by the rule of [`shown_back`], in
/// output that comes a frame at a time. It keeps every way the output so far can be read as the
/// start of the run, one bit for each, under the count of wraps that reading holds, so its
/// memory does not grow with the output.
struct Echo<'a> {
    /// Never empty, at most [`ECHO_PROOF`] bytes, and every byte of it printable.
    echo: &'a [u8],
    /// The most wraps a reading may hold. Always below [`ECHO_PROOF`].
    most: usize,
    /// In set `k`, bit `i` is set when the output so far ends with the echo's first `i` bytes,
    /// as the rule reads them, with `k` wraps among them and no wrap since. Bit 0 is never
    /// stored in any set: a run can start at any byte.
    at: ByWraps,
    /// As `at`, then a space that can start a wrap. Only a carriage return or a line feed may
    /// follow it. The wrap is not counted yet. After the echo's last byte, only a carriage
    /// return may follow it.
    spaced: ByWraps,
    /// As `at`, then a space and a carriage return: a wrap, counted, which a line feed may
    /// still end. After the echo's last byte, that line feed ends the run.
    returned: ByWraps,
    /// As `at`, then a wrap that held a line feed, counted. Another line feed ends the reading.
    fed: ByWraps,
    /// As `at`, where the reading's last byte came right after a wrap of a space and a carriage
    /// return, with no line feed. zsh's line editor may draw that byte again after a carriage
    /// return.
    drawn: ByWraps,
    /// As `drawn`, then a carriage return. The reading's last byte may come once more here, and
    /// the reading then stays where it is.
    redraw: ByWraps,
    /// Where the output so far stands in an escape sequence, which can span frames.
    escape: Escape,
}

impl<'a> Echo<'a> {
    /// Looks for `echo` on a terminal `cols` columns wide.
    fn new(echo: &'a [u8], cols: u16) -> Self {
        Self {
            echo,
            most: wraps_allowed(echo.len(), cols).min(ECHO_PROOF - 1),
            at: [0; ECHO_PROOF],
            spaced: [0; ECHO_PROOF],
            returned: [0; ECHO_PROOF],
            fed: [0; ECHO_PROOF],
            drawn: [0; ECHO_PROOF],
            redraw: [0; ECHO_PROOF],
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
    /// whether that byte ends the run. A reading that would hold more than [`Echo::most`] wraps
    /// ends.
    fn step(&mut self, byte: u8) -> bool {
        let whole = 1_u32 << self.echo.len();
        match byte {
            // The echo's last byte, then nothing or one wrap of a space and a carriage return.
            b'\n'
                if self
                    .at
                    .iter()
                    .chain(&self.returned)
                    .any(|set| set & whole != 0) =>
            {
                return true;
            }
            // A carriage return keeps every reading, and makes a wrap of a space before it. After
            // the one byte that followed a wrap of a space and a carriage return, it lets that
            // byte come again; a second carriage return takes that back.
            b'\r' => {
                let spaced = std::mem::take(&mut self.spaced);
                for (into, from) in self.returned[1..=self.most].iter_mut().zip(spaced) {
                    *into |= from;
                }
                self.redraw = std::mem::take(&mut self.drawn);
            }
            // A line feed is the one wrap a gap may hold, or ends the wrap a space and a carriage
            // return began, which is counted already. A reading that already had a line feed in
            // this gap ends.
            b'\n' => {
                let mut fed = std::mem::take(&mut self.returned);
                let at = std::mem::take(&mut self.at);
                let spaced = std::mem::take(&mut self.spaced);
                // A line feed after the echo's last byte is the run's end, never a wrap.
                let begun = at
                    .into_iter()
                    .zip(spaced)
                    .map(|(at, spaced)| (at | spaced) & !whole);
                for (into, from) in fed[1..=self.most].iter_mut().zip(begun) {
                    *into |= from;
                }
                self.fed = fed;
                self.drawn = [0; ECHO_PROOF];
                self.redraw = [0; ECHO_PROOF];
            }
            _ => {
                let mut at = [0; ECHO_PROOF];
                let mut drawn = [0; ECHO_PROOF];
                for (wraps, next) in at.iter_mut().enumerate().take(self.most + 1) {
                    let from = self.at[wraps] | self.returned[wraps] | self.fed[wraps];
                    // A new reading, with no wrap yet, can start at this byte. A reading whose
                    // last byte zsh draws again stays where it is.
                    *next = self.advance(from | u32::from(wraps == 0), byte)
                        | self.again(self.redraw[wraps], byte);
                    drawn[wraps] = self.advance(self.returned[wraps], byte);
                }
                // A space can begin a wrap between two of the echo's bytes, or after its last
                // byte, where zsh's line editor wraps a line that ends at the right edge.
                self.spaced = if byte == b' ' {
                    self.at
                } else {
                    [0; ECHO_PROOF]
                };
                self.at = at;
                self.returned = [0; ECHO_PROOF];
                self.fed = [0; ECHO_PROOF];
                self.drawn = drawn;
                self.redraw = [0; ECHO_PROOF];
            }
        }
        false
    }

    /// The readings in `from` whose last byte is `byte`, where they are.
    fn again(&self, from: u32, byte: u8) -> u32 {
        let mut at = 0;
        for (i, &want) in self.echo.iter().enumerate() {
            if from & (1 << (i + 1)) != 0 && want == byte {
                at |= 1 << (i + 1);
            }
        }
        at
    }

    /// The readings in `from` that `byte` moves on by one of the echo's bytes.
    fn advance(&self, from: u32, byte: u8) -> u32 {
        let mut at = 0;
        for (i, &want) in self.echo.iter().enumerate() {
            if from & (1 << i) != 0 && want == byte {
                at |= 1 << (i + 1);
            }
        }
        at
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
            requested_space: None,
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
        assert_eq!(outcome, Some(Outcome::Unknown(Reason::Unanswered)));
        let rest = stand_in.join().expect("the stand-in ran");
        assert!(
            rest.is_empty(),
            "the call wrote {} bytes after the answer",
            rest.len()
        );
    }

    /// It fails when the talking thread writes the line after the caller gave up while the shell
    /// had shown nothing, or does not then close the terminal. The stand-in shows output only
    /// once the caller has given up.
    #[test]
    fn output_after_the_caller_gave_up_on_a_silent_shell_gets_no_line() {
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
            stream
                .write_all(&created_answer())
                .expect("answer the open");
            // The caller's bound ends while the call waits for the shell's first output.
            let deadline = Instant::now() + BOUND;
            while caller
                .compare_exchange(HEARING, GIVEN_UP, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                assert!(
                    Instant::now() < deadline,
                    "the call did not wait for output within {BOUND:?}"
                );
                thread::yield_now();
            }
            proto::write_frame(&mut stream, Tag::Output, b"$ ").expect("show the prompt");
            let mut frames = Vec::new();
            while let Ok(Some((tag, body))) = proto::read_frame(&mut stream) {
                frames.push((tag, body));
            }
            frames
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
        assert_eq!(outcome, Some(Outcome::NotTyped(Reason::ShellSilent)));
        let frames = stand_in.join().expect("the stand-in ran");
        assert_eq!(frames, vec![(Tag::Close, Vec::new())]);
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
        assert_eq!(outcome, Some(Outcome::Unknown(Reason::Unanswered)));
        listener
            .set_nonblocking(true)
            .expect("ask the listener without waiting");
        assert!(listener.accept().is_err(), "the call connected");
    }

    /// It fails when a caller whose bound ends after the talking thread ended the wait for the
    /// shell's first output itself, and before that thread's word came, answers anything but
    /// that word. Nothing was written then, so the answer is not unknown.
    #[test]
    fn a_bound_that_ends_as_the_talker_ends_the_wait_gets_the_talker_s_word() {
        let state = AtomicU8::new(ENDED);
        let (tx, rx) = mpsc::channel();
        let (open_tx, open_rx) = mpsc::channel::<()>();
        // The talking thread, held between its end of the wait and its word until the caller
        // has begun to answer.
        let talker = thread::spawn(move || {
            open_rx.recv().expect("the caller begins");
            tx.send(Word::Done(Outcome::NotTyped(Reason::ShellEnded)))
                .expect("the caller waits for the word");
        });
        open_tx.send(()).expect("the talker waits");
        let outcome = after_bound(&state, &rx, None);
        talker.join().expect("the talker ran");
        assert_eq!(outcome, Outcome::NotTyped(Reason::ShellEnded));
        assert_eq!(state.load(Ordering::SeqCst), ENDED);
    }

    /// It fails when the talking thread that ends the wait for the shell's first output itself
    /// does not mark that end, does not send its word itself, or writes after the shell ended.
    #[test]
    fn a_talker_that_ends_the_wait_itself_marks_it_and_sends_its_word() {
        let (_dir, socket, listener) = listener();
        let state = Arc::new(AtomicU8::new(WAITING));
        let (tx, rx) = mpsc::channel();
        let stand_in = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept the call");
            stream
                .set_read_timeout(Some(BOUND))
                .expect("bound the stand-in's reads");
            for wanted in [Tag::Hello, Tag::Create] {
                let frame = proto::read_frame(&mut stream).expect("read a frame");
                assert_eq!(frame.map(|(tag, _)| tag), Some(wanted));
            }
            stream
                .write_all(&created_answer())
                .expect("answer the open");
            proto::write_json(
                &mut stream,
                Tag::Exit,
                &proto::Exited {
                    code: None,
                    signal: None,
                },
            )
            .expect("end the shell");
            let mut rest = Vec::new();
            let _ = stream.read_to_end(&mut rest);
            rest
        });
        let typing = Typing::new(b"echo typed");
        let deadline = Instant::now() + BOUND;
        let talker = {
            let state = Arc::clone(&state);
            thread::spawn(move || talk(&socket, shell(), &typing, deadline, &state, &tx))
        };
        let word = rx.recv_timeout(BOUND).expect("the talker's word");
        assert!(matches!(
            word,
            Word::Done(Outcome::NotTyped(Reason::ShellEnded))
        ));
        assert_eq!(state.load(Ordering::SeqCst), ENDED);
        assert_eq!(talker.join().expect("the talker ran"), None);
        assert!(stand_in.join().expect("the stand-in ran").is_empty());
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

    /// The width of the terminal the tests read output from, unless a test names its own.
    const COLS: u16 = 80;

    /// Whether `frames`, in order, show the echo `aab` and a new line at a width of [`COLS`].
    fn shown(frames: &[&[u8]]) -> bool {
        shown_at(COLS, frames)
    }

    /// Whether `frames`, in order, show the echo `aab` and a new line at a width of `cols`.
    fn shown_at(cols: u16, frames: &[&[u8]]) -> bool {
        let mut seen = Echo::new(b"aab", cols);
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
        assert!(!shown(&[b"$ aab \n\r\n"]));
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
                    Echo::new(&typing.echo, COLS).shown(&out),
                    "a wrap after byte {at}"
                );
                let cut = wrapped(&line, at, wrap, false);
                assert!(
                    !Echo::new(&typing.echo, COLS).shown(&cut),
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
                    Echo::new(&typing.echo, COLS).shown(&out),
                    "a wrap after byte {at}"
                );
            }
        }
    }

    /// It fails when a byte that is no wrap counts as one: a space with no carriage return or
    /// line feed after it, two spaces, or other output after the wrap. It also fails when a wrap
    /// split across frames is missed.
    #[test]
    fn only_a_wrap_may_come_inside_the_echo() {
        assert!(shown(&[b"a", b" ", b"\r", b"ab\n"]));
        assert!(shown(&[b"a\r\nab\n"]));
        assert!(shown(&[b"a \nab\r\n"]));
        assert!(!shown(&[b"a ab\n"]));
        assert!(!shown(&[b"a  \rab\n"]));
        assert!(!shown(&[b"a \r-ab\n"]));
        assert!(!shown(&[b"aa \rb"]));
    }

    /// It fails when a gap between two of the echo's bytes may hold more than one wrap: two line
    /// feeds, a blank line, two wraps of a space and a carriage return, or a space after a line
    /// feed. It also fails when a space, a carriage return and a line feed are not read as one
    /// wrap, or when a wrap in each gap proves the line at a width that allows only one, or does
    /// not prove it at a width that allows two.
    #[test]
    fn at_most_one_wrap_comes_between_two_of_the_echo_s_bytes() {
        assert!(shown(&[b"a \r\nab\n"]));
        assert!(shown(&[b"a\n\rab\n"]));
        assert!(!shown(&[b"a\na\nb\n"]));
        assert!(shown_at(1, &[b"a\na\nb\n"]));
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
                    !Echo::new(&typing.echo, COLS).shown(&out),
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
            let mut seen = Echo::new(&typing.echo, COLS);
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

    /// The line of 200 bytes the wrap tests type, and the bytes the terminal shows back for it.
    fn long_line() -> (Vec<u8>, Typing) {
        let line: Vec<u8> = (0..200).map(|at| b'a' + at % 26).collect();
        let typing = Typing::new(&line);
        (line, typing)
    }

    /// `line` as a terminal shows it with `wrap` put in after each of its first `ats` bytes,
    /// after a prompt, and with the line feed of its end. `ats` rise.
    fn wrapped_at(line: &[u8], ats: &[usize], wrap: &[u8]) -> Vec<u8> {
        let mut out = b"$ ".to_vec();
        let mut from = 0;
        for &at in ats {
            out.extend_from_slice(&line[from..at]);
            out.extend_from_slice(wrap);
            from = at;
        }
        out.extend_from_slice(&line[from..]);
        out.extend_from_slice(b"\r\n");
        out
    }

    /// Every place a wrap can come inside the echo of a line of `len` bytes: after each of the
    /// line's bytes but the echo's last.
    fn gaps(len: usize) -> std::ops::Range<usize> {
        len - ECHO_PROOF + 1..len
    }

    /// It fails when the wraps allowed are not one for each `cols` gaps between the echo's bytes,
    /// rounded up, at least one, and one for a width of zero; or when a narrow width lets a
    /// reading hold more wraps than its sets can count.
    #[test]
    fn the_wraps_allowed_are_one_for_each_width_of_the_echo() {
        for (len, cols, most) in [
            (16, 16, 1),
            (16, 80, 1),
            (16, 15, 1),
            (16, 14, 2),
            (16, 8, 2),
            (16, 7, 3),
            (16, 5, 3),
            (16, 3, 5),
            (16, 1, 15),
            (16, 0, 1),
            (3, 80, 1),
            (3, 2, 1),
            (3, 1, 2),
            (1, 1, 1),
        ] {
            assert_eq!(
                wraps_allowed(len, cols),
                most,
                "{len} bytes at a width of {cols}"
            );
        }
        let (_, typing) = long_line();
        assert_eq!(Echo::new(&typing.echo, 1).most, ECHO_PROOF - 1);
    }

    /// It fails when start-up text that shows the line's end broken over many lines proves the
    /// line at a width that allows fewer wraps, or when one wrap in it does not prove the line.
    #[test]
    fn the_line_s_end_broken_over_many_lines_does_not_prove_it() {
        for cols in [COLS, 16, 4, 2, 0] {
            for text in [
                &b"t\nr\nu\ne\n"[..],
                b"t\r\nr\r\nu\r\ne\r\n",
                b"t \rr \ru \re\r\n",
            ] {
                assert!(
                    !Echo::new(b"true", cols).shown(text),
                    "at a width of {cols}"
                );
            }
            assert!(
                Echo::new(b"true", cols).shown(b"tr\r\nue\r\n"),
                "one wrap at a width of {cols}"
            );
        }
        // A width of one wraps after every byte.
        assert!(Echo::new(b"true", 1).shown(b"t\nr\nu\ne\n"));
    }

    /// It fails when one wrap in any gap of the echo does not prove the line at any width.
    #[test]
    fn one_wrap_anywhere_in_the_echo_proves_it_at_any_width() {
        let (line, typing) = long_line();
        for cols in [0, 1, 8, 15, 16, COLS, u16::MAX] {
            for wrap in [&b" \r"[..], b"\r\n"] {
                for at in gaps(line.len()) {
                    let out = wrapped_at(&line, &[at], wrap);
                    assert!(
                        Echo::new(&typing.echo, cols).shown(&out),
                        "a wrap after byte {at} at a width of {cols}"
                    );
                }
            }
        }
    }

    /// It fails when the wrap zsh's line editor writes at the right edge does not prove the line
    /// at each place inside the echo, also split across frames at each byte: a space, a carriage
    /// return, an erase to the end of the line, the next byte, a carriage return and that byte
    /// again. It also fails when a near miss proves it: that byte again with no carriage return
    /// or after a wrap that held a line feed or after no wrap; another byte after the carriage
    /// return; two bytes drawn again; the byte drawn twice again; or a foreign byte. The plain
    /// echo and the older wraps still prove it.
    #[test]
    fn zsh_s_wrap_that_draws_one_byte_again_proves_the_line() {
        let (line, typing) = long_line();
        for at in gaps(line.len()) {
            // `X` stands for the byte after the wrap and `Y` for the one after that.
            let cases: [(&str, &[u8], bool); 14] = [
                ("zsh's wrap", b" \r\x1b[KX\r", true),
                ("zsh's wrap, no erase", b" \rX\r", true),
                ("no wrap", b"", true),
                ("a space and a carriage return", b" \r", true),
                ("a line feed", b"\r\n", true),
                ("again, no carriage return", b" \rX", false),
                ("again after a line feed", b" \r\nX\r", false),
                ("again after no wrap", b"X\r", false),
                ("again after a carriage return", b"\rX\r", false),
                ("another byte", b" \rX\r-", false),
                ("a foreign byte", b" \rX-\r", false),
                ("drawn twice again", b" \rX\rX\r", false),
                ("a wrap after the byte drawn again", b" \rX\r \r", false),
                ("two drawn again", b" \rXY\r", false),
            ];
            for (name, form, proven) in cases {
                let Some(wrap) = form
                    .iter()
                    .map(|byte| match byte {
                        b'X' => line.get(at).copied(),
                        b'Y' => line.get(at + 1).copied(),
                        byte => Some(*byte),
                    })
                    .collect::<Option<Vec<u8>>>()
                else {
                    // The line has no byte after the wrap's next one.
                    continue;
                };
                let out = wrapped(&line, at, &wrap, true);
                assert_eq!(
                    Echo::new(&typing.echo, COLS).shown(&out),
                    proven,
                    "{name} after byte {at}"
                );
                if proven {
                    for cut in 0..out.len() {
                        let mut seen = Echo::new(&typing.echo, COLS);
                        assert!(
                            !seen.shown(&out[..cut]) && seen.shown(&out[cut..]),
                            "{name} after byte {at}, split at {cut}"
                        );
                    }
                }
            }
        }
    }

    /// It fails when zsh's wrap counts as more than one wrap, or as none: two of them prove the
    /// line at a width that allows two and not at one that allows one.
    #[test]
    fn zsh_s_wrap_counts_as_one_wrap() {
        let (line, typing) = long_line();
        let first = gaps(line.len()).start;
        let second = first + 7;
        let mut out = b"$ ".to_vec();
        out.extend_from_slice(&line[..first]);
        for (from, to) in [(first, second), (second, line.len())] {
            out.extend_from_slice(b" \r\x1b[K");
            out.push(line[from]);
            out.push(b'\r');
            out.extend_from_slice(&line[from..to]);
        }
        out.extend_from_slice(b"\r\n");
        for (cols, proven) in [(14, true), (15, false), (COLS, false)] {
            assert_eq!(
                Echo::new(&typing.echo, cols).shown(&out),
                proven,
                "at a width of {cols}"
            );
        }
    }

    /// It fails when the wrap zsh's line editor writes after a line whose last byte lands in the
    /// terminal's last column does not prove the line, with or without its erases, also split
    /// across frames at each byte, and also when the line's last byte is a space. It also fails
    /// when a near miss proves it after the echo's last byte: a space with no carriage return, a
    /// space and a line feed, two spaces, a space then a byte that shows, a byte that shows, or
    /// two such wraps.
    #[test]
    fn zsh_s_wrap_after_the_line_s_last_byte_proves_the_line() {
        let (line, typing) = long_line();
        let mut spaced = line.clone();
        if let Some(last) = spaced.last_mut() {
            *last = b' ';
        }
        let spaced_typing = Typing::new(&spaced);
        let cases: [(&str, &[u8], bool); 11] = [
            ("zsh's wrap", b" \r\x1b[K\x1b[K\x1b[?2004l\r\r\n", true),
            ("zsh's wrap, no erase", b" \r\r\r\n", true),
            ("a space and a carriage return", b" \r\n", true),
            ("no wrap", b"\r\n", true),
            ("a space and a line feed", b" \n", false),
            ("a space, no carriage return", b" \x1b[K\n", false),
            ("two spaces", b"  \r\r\n", false),
            ("a space and a byte", b" -\r\n", false),
            ("a space, a return and a byte", b" \r-\r\n", false),
            ("a byte", b"-\r\n", false),
            ("two wraps", b" \r \r\r\n", false),
        ];
        for (line, typing) in [(&line, &typing), (&spaced, &spaced_typing)] {
            for (name, end, proven) in cases {
                let mut out = b"$ ".to_vec();
                out.extend_from_slice(line);
                out.extend_from_slice(end);
                assert_eq!(Echo::new(&typing.echo, COLS).shown(&out), proven, "{name}");
                if proven {
                    for cut in 0..out.len() {
                        let mut seen = Echo::new(&typing.echo, COLS);
                        assert!(
                            !seen.shown(&out[..cut]) && seen.shown(&out[cut..]),
                            "{name}, split at {cut}"
                        );
                    }
                }
            }
        }
    }

    /// It fails when zsh's wrap after the line's last byte is not counted as a wrap: with one
    /// wrap inside the echo it proves the line at a width that allows two and not at one that
    /// allows one.
    #[test]
    fn zsh_s_wrap_after_the_line_s_last_byte_counts_as_a_wrap() {
        let (line, typing) = long_line();
        for at in gaps(line.len()) {
            for inner in [&b" \r"[..], b"\r\n", b" \rX\r"] {
                let inner: Vec<u8> = inner
                    .iter()
                    .map(|byte| if *byte == b'X' { line[at] } else { *byte })
                    .collect();
                let mut out = wrapped(&line, at, &inner, false);
                out.extend_from_slice(b" \r\x1b[K\x1b[K\r\r\n");
                for (cols, proven) in [(14, true), (15, false), (COLS, false)] {
                    assert_eq!(
                        Echo::new(&typing.echo, cols).shown(&out),
                        proven,
                        "a wrap after byte {at} at a width of {cols}"
                    );
                }
            }
        }
        assert!(!shown(&[b"a \rab \r\r\n"]));
        assert!(shown_at(1, &[b"a \rab \r\r\n"]));
    }

    /// It fails when two wraps in two gaps of the echo prove the line at a width that allows one,
    /// or do not prove it at a width that allows two; or when three prove it at a width that
    /// allows two, or do not at a width that allows more.
    #[test]
    fn more_wraps_prove_the_line_only_at_a_width_that_allows_them() {
        let (line, typing) = long_line();
        for wrap in [&b" \r"[..], b"\r\n", b" \x1b[K\r\n"] {
            for first in gaps(line.len()) {
                for second in first + 1..line.len() {
                    let out = wrapped_at(&line, &[first, second], wrap);
                    let at = format!("wraps after bytes {first} and {second}");
                    for cols in [0, 16, COLS] {
                        assert!(
                            !Echo::new(&typing.echo, cols).shown(&out),
                            "{at}, width {cols}"
                        );
                    }
                    for cols in [8, 14] {
                        assert!(
                            Echo::new(&typing.echo, cols).shown(&out),
                            "{at}, width {cols}"
                        );
                    }
                }
            }
            let at = gaps(line.len()).start;
            let out = wrapped_at(&line, &[at, at + 5, at + 10], wrap);
            assert!(
                !Echo::new(&typing.echo, 8).shown(&out),
                "three wraps at a width of 8"
            );
            assert!(
                Echo::new(&typing.echo, 7).shown(&out),
                "three wraps at a width of 7"
            );
        }
    }

    /// It fails when wraps that the width allows stop counting once a frame ends: two wraps, each
    /// in its own frame, prove the line at a width that allows two and not at one that allows one.
    #[test]
    fn the_count_of_wraps_is_carried_across_frames() {
        let (line, typing) = long_line();
        let first = gaps(line.len()).start;
        let out = wrapped_at(&line, &[first, first + 7], b" \r");
        // The prompt, the line's bytes before the second wrap, and the second wrap's space.
        let cut = 2 + first + 7 + 2 + 1;
        for (cols, proven) in [(14, true), (15, false)] {
            let mut seen = Echo::new(&typing.echo, cols);
            assert!(
                !seen.shown(&out[..cut]),
                "proven early at a width of {cols}"
            );
            assert_eq!(seen.shown(&out[cut..]), proven, "at a width of {cols}");
        }
    }

    /// A line of `len` bytes as long as a launch's, of words the shell runs as a no-op, so the
    /// shell prints its next prompt and nothing else after it. Its last byte is no space.
    #[cfg(target_os = "macos")]
    fn no_op_line(len: usize) -> Vec<u8> {
        let mut line = b": ".to_vec();
        line.extend((2..len).map(|at| match at % 9 {
            0 => b' ',
            _ => b"abcdefghijklmnopqrstuvwxyz"[at % 26],
        }));
        if let Some(last) = line.last_mut() {
            *last = b'z';
        }
        line
    }

    /// Whether `seen` holds a prompt of `$ ` after its first line feed, or anywhere when
    /// `anywhere`. zsh writes escape sequences after its prompt, so the prompt need not end it.
    #[cfg(target_os = "macos")]
    fn prompted(seen: &[u8], anywhere: bool) -> bool {
        let from = match seen.iter().position(|byte| *byte == b'\n') {
            Some(at) => at,
            None if anywhere => 0,
            None => return false,
        };
        seen[from..].windows(2).any(|pair| pair == b"$ ")
    }

    /// Reads `terminal` into `seen` until it holds a prompt, after a line feed unless
    /// `anywhere`, or fails at `deadline`.
    #[cfg(target_os = "macos")]
    fn read_to_prompt(
        terminal: &mut std::fs::File,
        seen: &mut Vec<u8>,
        deadline: Instant,
        anywhere: bool,
    ) {
        use std::os::fd::AsRawFd;
        let mut buf = [0_u8; 4096];
        while !prompted(seen, anywhere) {
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(
                !left.is_zero(),
                "no prompt within {BOUND:?}: {}",
                seen.escape_ascii()
            );
            let mut ready = libc::pollfd {
                fd: terminal.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let ms = libc::c_int::try_from(left.as_millis()).unwrap_or(libc::c_int::MAX);
            // SAFETY: one pollfd, a live local, as poll(2) takes.
            if unsafe { libc::poll(&mut ready, 1, ms) } > 0 {
                let n = terminal.read(&mut buf).expect("read the terminal");
                seen.extend_from_slice(&buf[..n]);
            }
        }
    }

    /// What the shell `argv` starts, told `term` and a prompt of `$ `, shows on a terminal
    /// [`COLS`] wide once `line` is typed after its line editor is up: from the typed line to
    /// its next prompt.
    /// The editor is up once the prompt shows and the terminal no longer echoes by itself, so
    /// every byte shown is the editor's own: the terminal's own echo, which proves a line typed
    /// before the editor is up, is not there to prove it.
    #[cfg(target_os = "macos")]
    fn shown_by_a_ready_shell(argv: &[&str], term: &str, line: &[u8]) -> Vec<u8> {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};

        let home = tempfile::Builder::new()
            .prefix("ho")
            .tempdir()
            .expect("tempdir");
        let (mut master, mut slave) = (-1, -1);
        let mut size = libc::winsize {
            ws_row: 24,
            ws_col: COLS,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // SAFETY: openpty writes two descriptors into live locals and reads the size it is given.
        let opened = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut size,
            )
        };
        assert_eq!(opened, 0, "openpty: {}", io::Error::last_os_error());
        // SAFETY: openpty succeeded, so both are open and owned by nobody else.
        let (master, slave) =
            unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
        let mut shell = Command::new(argv[0]);
        shell
            .args(&argv[1..])
            .env_clear()
            .envs([
                ("PS1", "$ "),
                ("TERM", term),
                ("HISTFILE", "/dev/null"),
                ("PATH", "/usr/bin:/bin"),
            ])
            .env("HOME", home.path())
            .stdin(Stdio::from(slave.try_clone().expect("the terminal")))
            .stdout(Stdio::from(slave.try_clone().expect("the terminal")))
            .stderr(Stdio::from(slave));
        // SAFETY: runs in the forked child before exec, and calls only setsid and ioctl.
        unsafe {
            shell.pre_exec(|| {
                if libc::setsid() == -1 || libc::ioctl(0, libc::TIOCSCTTY.into(), 0) == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = shell.spawn().expect("start the shell");
        // The command holds copies of the terminal's other end, which keep it open.
        drop(shell);
        let mut terminal = std::fs::File::from(master);
        let deadline = Instant::now() + BOUND;

        read_to_prompt(&mut terminal, &mut Vec::new(), deadline, true);
        loop {
            // SAFETY: an all-zero termios is a valid value of a plain C struct.
            let mut mode: libc::termios = unsafe { std::mem::zeroed() };
            // SAFETY: tcgetattr writes only into the live local it is given.
            let read = unsafe { libc::tcgetattr(terminal.as_raw_fd(), &mut mode) };
            assert_eq!(read, 0, "tcgetattr: {}", io::Error::last_os_error());
            if mode.c_lflag & libc::ECHO == 0 {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the line editor was not up within {BOUND:?}"
            );
            thread::yield_now();
        }
        terminal
            .write_all(&Typing::new(line).typed)
            .expect("type the line");
        let mut shown = Vec::new();
        read_to_prompt(&mut terminal, &mut shown, deadline, false);
        // The shell is this test's own child; it ends with the test either way.
        let _ = child.kill();
        let _ = child.wait();
        shown
    }

    /// It fails when a line typed after the shell's line editor is up is not proven on the
    /// terminal type a launch tells its shell, by `/bin/sh`, bash or zsh: a line that wraps
    /// nowhere in its proof, lines that wrap at places inside it, where zsh draws the byte after
    /// the wrap again, and a line whose last byte lands in the last column, where zsh wraps after
    /// it. Control: on a dumb terminal the editor scrolls a long line sideways
    /// with backspaces, which the proof does not take, so there such a line is proven only when it
    /// comes before the editor is up.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_line_typed_after_the_line_editor_is_up_is_proven_on_the_launch_s_terminal() {
        let long = no_op_line(155);
        let shown = shown_by_a_ready_shell(&["/bin/sh"], "dumb", &long);
        assert!(
            !Echo::new(&Typing::new(&long).echo, COLS).shown(&shown),
            "control: a dumb terminal proved the line: {}",
            shown.escape_ascii()
        );
        let shells: [&[&str]; 3] = [
            &["/bin/sh"],
            &["/bin/bash", "--norc", "--noprofile"],
            &["/bin/zsh", "-f"],
        ];
        for argv in shells {
            if !Path::new(argv[0]).is_file() {
                println!("SKIP: {} is not on this machine", argv[0]);
                continue;
            }
            // The prompt takes two columns, so the first wrap comes after the line's 78th byte:
            // at 80 bytes it falls before the echo's 15th byte, at 93 after its first, and at 78
            // the line's last byte lands in the last column, where zsh wraps after it.
            for len in [155, 80, 86, 93, 78] {
                let line = no_op_line(len);
                let shown = shown_by_a_ready_shell(argv, crate::launch_ask::TERM, &line);
                assert!(
                    Echo::new(&Typing::new(&line).echo, COLS).shown(&shown),
                    "{} and a line of {len} bytes: {}",
                    argv[0],
                    shown.escape_ascii()
                );
            }
        }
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
