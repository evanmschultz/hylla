//! What the app holds: one connection to one session. Every way the daemon
//! can be missing, dead or stuck comes back as a typed error within the
//! caller's timeout, never as a hang. A session moving to a newer daemon is
//! followed without the caller seeing it: the connection is replaced and
//! output resumes exactly where it left off.

use std::io;
use std::net::Shutdown;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::proto::{
    self, AGENT_LAUNCH_BOUND, AgentLaunchAnswer, AgentLaunchAsk, AlreadyThere, AttachOnly,
    Attached, Dismiss, Exited, Handover, HandoverResult, Hello, Identity, InputStalled, Listed,
    Mismatch, Moving, NoSession, Open, Own, Owner, PROTOCOL, ProtoError, Refused, Rename,
    ResetModes, Resize, Tag,
};
use crate::proto::{AGENT_ENDED_BOUND, AgentEndedAnswer, AgentEndedAsk};
use crate::proto::{INGEST_IDLE_BOUND, IngestAnswered, IngestAsk, IngestProgress};

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// No socket, or a socket whose daemon has died.
    #[error("no session daemon is listening on {socket}: {source}")]
    DaemonNotRunning { socket: PathBuf, source: io::Error },
    #[error("the session daemon sent nothing within {waited:?}")]
    NoReply { waited: Duration },
    /// The attached connection heard nothing for `quiet`, and the daemon did
    /// not answer a check on a new connection within `waited`: it is stopped
    /// or hung. Its sessions may still be running.
    #[error(
        "the session daemon sent nothing for {quiet:?} and did not answer a check within \
         {waited:?}: {why}"
    )]
    DaemonUnanswered {
        quiet: Duration,
        waited: Duration,
        why: String,
    },
    /// The connection ended with no reason given: the daemon died, or it
    /// dropped a client that stopped reading or missed the open deadline.
    /// The cause says how the end showed, as these read alike otherwise.
    #[error("the session daemon closed the connection ({0})")]
    DaemonGone(Gone),
    /// Another client attached to this session. The daemon and the session
    /// are healthy, so this is never a reason to restart the daemon.
    #[error("another client attached to this session")]
    TakenOver,
    /// The shell took no input within the daemon's input timeout, and this
    /// client could not attach again; the session is still running and can
    /// be attached again.
    #[error(
        "the shell took no input for {waited:?}; {undelivered} bytes of the pending frame, \
         and every frame sent after it, never reached it; attaching again failed: {why}"
    )]
    InputStalled {
        undelivered: u64,
        waited: Duration,
        why: String,
    },
    /// The daemon cannot serve this connection, at open or later, and says
    /// why. It is still running, so this is never a reason to restart it.
    #[error("the session daemon refused: {0}")]
    Refused(String),
    /// An attach-only request named a session the daemon does not hold.
    #[error("the session daemon holds no session named {0:?}")]
    NoSession(String),
    /// The daemon running now speaks another protocol than this client, so
    /// nothing past the handshake was read by either side. Its sessions keep
    /// running.
    #[error("the session daemon (pid {pid}) speaks protocol {daemon}; this client speaks {client}")]
    ProtocolMismatch { daemon: u32, client: u32, pid: u32 },
    /// The session moved to a newer daemon and this connection could not
    /// follow it. The session itself is still running.
    #[error(
        "the terminal service moved to a newer version and this terminal could not follow: {0}"
    )]
    MoveFailed(String),
    /// The daemon did not hand its sessions over, and still serves them.
    #[error("the terminal service did not move to the newer version: {0}")]
    HandoverFailed(String),
    /// The daemon is too old to read this request, and did nothing; a caller
    /// does what an older daemon can, such as listing.
    #[error("the session daemon is too old for this request: {0}")]
    NotSupported(String),
    #[error(transparent)]
    Proto(ProtoError),
}

/// How a connection that ended with no reason given showed its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gone {
    /// The end came between frames.
    EndBeforeFrame,
    /// The end came part way through a frame.
    CutShort,
    /// The other side reset the connection.
    Reset,
    /// A write met a connection the other side had closed.
    BrokenPipe,
}

impl std::fmt::Display for Gone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::EndBeforeFrame => "end of file before a frame",
            Self::CutShort => "end of file part way through a frame",
            Self::Reset => "connection reset",
            Self::BrokenPipe => "broken pipe",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Output(Vec<u8>),
    Exit(Exited),
    /// The shell took no input for `waited`, so the daemon dropped the input
    /// it could not deliver, `undelivered` bytes of it and everything sent
    /// after, and ended that connection. This client is attached again, from
    /// the last byte of output it had; the shell never stopped.
    InputDropped {
        undelivered: u64,
        waited: Duration,
    },
}

/// One socket and the timeout its handshake runs under.
struct Conn {
    stream: UnixStream,
    timeout: Duration,
}

impl Conn {
    /// Connected, with nothing sent yet.
    fn raw(socket: &Path, timeout: Duration) -> Result<Self, ClientError> {
        let stream =
            UnixStream::connect(socket).map_err(|source| ClientError::DaemonNotRunning {
                socket: socket.to_owned(),
                source,
            })?;
        let io = |e: io::Error| ClientError::Proto(e.into());
        // A daemon that refused and closed first leaves its `Refused` to read.
        proto::unless_peer_closed(stream.set_read_timeout(Some(timeout))).map_err(io)?;
        proto::unless_peer_closed(stream.set_write_timeout(Some(timeout))).map_err(io)?;
        Ok(Self { stream, timeout })
    }

    fn connect(socket: &Path, timeout: Duration) -> Result<Self, ClientError> {
        let mut conn = Self::raw(socket, timeout)?;
        conn.write_json(Tag::Hello, &Hello { protocol: PROTOCOL })?;
        Ok(conn)
    }

    /// A daemon of another protocol answers anything with `Mismatch`, which
    /// is read here so every request reports it the same way.
    fn frame(&mut self) -> Result<(Tag, Vec<u8>), ClientError> {
        read_frame(&mut self.stream, self.timeout)
    }

    fn write(&mut self, tag: Tag, payload: &[u8]) -> Result<(), ClientError> {
        proto::write_frame(&mut self.stream, tag, payload).map_err(|e| self.unsent(e))
    }

    fn write_json<T: serde::Serialize>(&mut self, tag: Tag, value: &T) -> Result<(), ClientError> {
        proto::write_json(&mut self.stream, tag, value).map_err(|e| self.unsent(e))
    }

    /// A daemon that answers before reading the whole request — one of another
    /// protocol, or one refusing this peer — closes straight after, so the rest
    /// of the request can meet a closed socket while that answer already waits
    /// to be read. The answer is the reason; a bare close is only what is left
    /// when there is none.
    fn unsent(&mut self, e: ProtoError) -> ClientError {
        match classify(e, self.timeout) {
            ClientError::DaemonGone(gone) => match self.frame() {
                Err(mismatch @ ClientError::ProtocolMismatch { .. }) => mismatch,
                Ok((Tag::Refused, body)) => refused(&body),
                _ => ClientError::DaemonGone(gone),
            },
            other => other,
        }
    }
}

fn read_frame(stream: &mut UnixStream, timeout: Duration) -> Result<(Tag, Vec<u8>), ClientError> {
    read_frame_counted(stream, timeout).0
}

/// A stream that counts the bytes read through it.
struct Counted<'a> {
    stream: &'a mut UnixStream,
    got: usize,
}

impl io::Read for Counted<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = io::Read::read(self.stream, buf)?;
        self.got += n;
        Ok(n)
    }
}

/// One frame, and how many of its bytes arrived, so a read that fails says
/// where in the frame the connection ended.
fn read_frame_counted(
    stream: &mut UnixStream,
    timeout: Duration,
) -> (Result<(Tag, Vec<u8>), ClientError>, usize) {
    let mut counted = Counted { stream, got: 0 };
    let read = proto::read_frame(&mut counted);
    (frame_of(read, timeout), counted.got)
}

fn frame_of(
    read: Result<Option<(Tag, Vec<u8>)>, ProtoError>,
    timeout: Duration,
) -> Result<(Tag, Vec<u8>), ClientError> {
    match read {
        Ok(Some((Tag::Mismatch, body))) => {
            let theirs: Mismatch =
                proto::parse(Tag::Mismatch, &body).map_err(ClientError::Proto)?;
            Err(ClientError::ProtocolMismatch {
                daemon: theirs.protocol,
                client: PROTOCOL,
                pid: theirs.pid,
            })
        }
        Ok(Some(frame)) => Ok(frame),
        Ok(None) => Err(ClientError::DaemonGone(Gone::EndBeforeFrame)),
        Err(e) => Err(classify(e, timeout)),
    }
}

fn classify(e: ProtoError, timeout: Duration) -> ClientError {
    match e {
        ProtoError::Truncated => ClientError::DaemonGone(Gone::CutShort),
        ProtoError::Io(io) => match io.kind() {
            kind if is_time_out(kind) => ClientError::NoReply { waited: timeout },
            io::ErrorKind::ConnectionReset => ClientError::DaemonGone(Gone::Reset),
            io::ErrorKind::BrokenPipe => ClientError::DaemonGone(Gone::BrokenPipe),
            // No path here yields it today: `proto::read_frame` reports a cut
            // frame as `Truncated`, and a socket's own read and write never
            // return it. A reader that reports a cut frame this way, as
            // `read_exact` does, means the same end.
            io::ErrorKind::UnexpectedEof => ClientError::DaemonGone(Gone::CutShort),
            _ => ClientError::Proto(ProtoError::Io(io)),
        },
        other => ClientError::Proto(other),
    }
}

/// Whether `stream` has something to read, or its end, within `wait`; it
/// reads nothing, so no frame is ever cut by the wait.
fn readable(stream: &UnixStream, wait: Duration) -> io::Result<bool> {
    let mut fd = libc::pollfd {
        fd: stream.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let ms = libc::c_int::try_from(wait.as_millis()).unwrap_or(libc::c_int::MAX);
    loop {
        // SAFETY: `fd` is one valid pollfd for a descriptor `stream` holds open.
        match unsafe { libc::poll(&mut fd, 1, ms) } {
            -1 => {
                let e = io::Error::last_os_error();
                if e.kind() != io::ErrorKind::Interrupted {
                    return Err(e);
                }
            }
            0 => return Ok(false),
            _ => return Ok(true),
        }
    }
}

/// The stderr line of a read in a move or a rejoin that failed: which
/// connection, its descriptor, and how much of the frame had arrived, so a
/// cut frame, a clean end and a reset read apart. Ids and counts only, never
/// output.
fn move_read_words(
    session: &str,
    which: &str,
    reason: &str,
    fd: std::os::fd::RawFd,
    arrived: usize,
    error: &dyn std::fmt::Display,
) -> String {
    format!(
        "hylla-sessions: a client of {session:?} in pid {}: its first read on the {which} \
         connection of a {reason} (descriptor {fd}) failed with {arrived} byte(s) of the frame \
         in: {error}",
        std::process::id()
    )
}

/// Whether a failed first read after a move is worth its log line: an end or
/// a protocol fault. A quiet shell's time-out says nothing of the move.
fn says_of_the_move(e: &ClientError) -> bool {
    matches!(
        e,
        ClientError::DaemonGone(_) | ClientError::Proto(_) | ClientError::ProtocolMismatch { .. }
    )
}

/// A timed-out read on a unix socket surfaces as either kind.
fn is_time_out(kind: io::ErrorKind) -> bool {
    matches!(kind, io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The socket input goes out on, shared by both halves so a move can swap
/// it under the writer; a write waits while a move is under way.
struct Line {
    stream: UnixStream,
    timeout: Duration,
    /// Why this connection can no longer carry input.
    broken: Option<Broken>,
    /// How a write that timed out waits for the daemon to say the input
    /// stalled; `None` ends the connection at once.
    stall: Option<Stall>,
    /// The input bound the daemon now serving this connection said it runs
    /// with; `None` from a daemon that does not say.
    daemon_bound: Option<Duration>,
    /// Counts the cuts left waiting on word of a stall, so a wait that ends
    /// after the line was mended, or cut again, ends nothing.
    cuts: u64,
    /// A cut just left waiting, for the writer to time.
    waiting: Option<Duration>,
}

/// The wait for word of a stall: the serving daemon's own input bound, or
/// `fallback` where it does not say, and `margin` over it for the word to
/// travel.
#[derive(Clone, Copy)]
struct Stall {
    margin: Duration,
    fallback: Duration,
}

/// Why a connection carries no more input.
enum Broken {
    /// A move to a newer daemon failed.
    Moved(String),
    /// A write failed, perhaps part way through its frame; `gone` is how
    /// the connection showed its end, if it did.
    Cut {
        waited: Duration,
        gone: Option<Gone>,
    },
}

impl Broken {
    fn error(&self) -> ClientError {
        match self {
            Self::Moved(why) => ClientError::MoveFailed(why.clone()),
            Self::Cut {
                gone: Some(gone), ..
            } => ClientError::DaemonGone(*gone),
            Self::Cut { waited, .. } => ClientError::NoReply { waited: *waited },
        }
    }
}

const LET_GO: &str = "this connection was let go of";

/// What letting go ends, kept apart from the [`Line`] so a let-go never waits
/// behind a write or an attach that a hung daemon holds up.
#[derive(Default)]
struct Ends {
    /// The connection was let go of: it is never attached again.
    let_go: bool,
    /// The socket now carrying the session, and one being attached again.
    current: Option<UnixStream>,
    attaching: Option<UnixStream>,
}

impl Ends {
    fn holding(stream: &UnixStream) -> io::Result<Arc<Mutex<Self>>> {
        Ok(Arc::new(Mutex::new(Self {
            current: Some(stream.try_clone()?),
            ..Self::default()
        })))
    }
}

/// Ends a socket's both halves; one ended already is not an error.
fn shut(stream: &UnixStream) -> io::Result<()> {
    match stream.shutdown(Shutdown::Both) {
        Err(e) if e.kind() != io::ErrorKind::NotConnected => Err(e),
        _ => Ok(()),
    }
}

impl Line {
    fn stall_wait(&self) -> Option<Duration> {
        self.stall
            .map(|s| self.daemon_bound.unwrap_or(s.fallback) + s.margin)
    }

    fn write(&mut self, tag: Tag, payload: &[u8]) -> Result<(), ClientError> {
        if let Some(why) = &self.broken {
            return Err(why.error());
        }
        proto::write_frame(&mut self.stream, tag, payload).map_err(|e| {
            let error = classify(e, self.timeout);
            // A frame cut part way would have the daemon read the next one
            // from its middle, and nothing typed would reach the shell
            // again: no later write goes on this connection.
            self.broken = Some(Broken::Cut {
                waited: self.timeout,
                gone: match &error {
                    ClientError::DaemonGone(gone) => Some(*gone),
                    _ => None,
                },
            });
            // A write the daemon is too busy to take is most often one behind
            // an input the shell does not read, and the daemon says so: the
            // reading half then attaches again and only the input is lost.
            // A daemon that hangs says nothing, so the wait is bounded.
            if let (ClientError::NoReply { .. }, Some(wait)) = (&error, self.stall_wait()) {
                self.cuts += 1;
                self.waiting = Some(wait);
                return error;
            }
            // Otherwise the connection ends: the reading half hears the end,
            // and the terminal is said to be lost. A socket the failed write
            // found closed is ended already, and the write's own error is the
            // one that says what happened.
            let _ = self.stream.shutdown(Shutdown::Both);
            error
        })
    }

    fn write_json<T: serde::Serialize>(&mut self, tag: Tag, value: &T) -> Result<(), ClientError> {
        let body = serde_json::to_vec(value)
            .map_err(|source| ClientError::Proto(ProtoError::Json { tag, source }))?;
        self.write(tag, &body)
    }
}

pub struct Client {
    attached: Attached,
    replay: Vec<u8>,
    reader: Reader,
    writer: Writer,
}

/// The first attach of a connection, as the daemon answered it.
fn attach_reply(conn: &mut Conn) -> Result<(Attached, Vec<u8>), ClientError> {
    let (tag, body) = conn.frame()?;
    attach_answered(conn, tag, &body)
}

/// The first attach of a connection, from the answer's first frame on.
fn attach_answered(
    conn: &mut Conn,
    tag: Tag,
    body: &[u8],
) -> Result<(Attached, Vec<u8>), ClientError> {
    let attached: Attached = match tag {
        Tag::Attached => proto::parse(tag, body).map_err(ClientError::Proto)?,
        Tag::Refused => return Err(refused(body)),
        Tag::NoSession => {
            let missing: NoSession = proto::parse(tag, body).map_err(ClientError::Proto)?;
            return Err(ClientError::NoSession(missing.session));
        }
        got => return Err(unexpected(Tag::Attached, got)),
    };
    let declared = attached.replay_bytes;
    let mut replay = Vec::new();
    // At least one frame, even for an empty replay.
    loop {
        match conn.frame()? {
            (Tag::Replay, bytes) => replay.extend(bytes),
            (got, _) => return Err(unexpected(Tag::Replay, got)),
        }
        let got = replay.len() as u64;
        if got > declared {
            return Err(ClientError::Proto(ProtoError::ReplayOverrun {
                declared,
                got,
            }));
        }
        if got == declared {
            break;
        }
    }
    Ok((attached, replay))
}

impl Client {
    /// `timeout` bounds every read and write on this connection; a daemon
    /// that accepts and then says nothing is [`ClientError::NoReply`].
    pub fn open(socket: &Path, open: &Open, timeout: Duration) -> Result<Self, ClientError> {
        let mut conn = Conn::connect(socket, timeout)?;
        conn.write_json(Tag::Open, open)?;
        Self::handshake(socket, &open.session, conn)
    }

    /// Creates `open.session` and attaches to it, only if the daemon does not
    /// hold a session of that name. One it holds is left as it is: nothing
    /// attaches to it, its client is not taken over, and the answer is
    /// [`Created::AlreadyThere`]. A daemon that predates this request cannot
    /// read it and answers [`ClientError::Refused`], having created and taken
    /// over nothing.
    pub fn create(socket: &Path, open: &Open, timeout: Duration) -> Result<Created, ClientError> {
        let mut conn = Conn::connect(socket, timeout)?;
        conn.write_json(Tag::Create, open)?;
        let (tag, body) = conn.frame()?;
        if tag == Tag::AlreadyThere {
            let _: AlreadyThere = proto::parse(tag, &body).map_err(ClientError::Proto)?;
            return Ok(Created::AlreadyThere);
        }
        let reply = attach_answered(&mut conn, tag, &body)?;
        Self::joined(socket, &open.session, conn, reply)
            .map(|client| Created::New(Box::new(client)))
    }

    /// Attaches to `session` only if the daemon holds it; one it does not is
    /// [`ClientError::NoSession`], and nothing is started. One made for a space
    /// whose opener has not let go of it yet is [`ClientError::Refused`] as not
    /// ready, and its opener keeps it; so is a plain [`Client::open`] of it.
    pub fn attach(socket: &Path, session: &str, timeout: Duration) -> Result<Self, ClientError> {
        let mut conn = Conn::connect(socket, timeout)?;
        conn.write_json(
            Tag::Attach,
            &AttachOnly {
                session: session.to_owned(),
                from: None,
            },
        )?;
        Self::handshake(socket, session, conn)
    }

    fn handshake(socket: &Path, session: &str, mut conn: Conn) -> Result<Self, ClientError> {
        let reply = attach_reply(&mut conn)?;
        Self::joined(socket, session, conn, reply)
    }

    /// The client of a connection whose attach the daemon has answered.
    fn joined(
        socket: &Path,
        session: &str,
        conn: Conn,
        (attached, replay): (Attached, Vec<u8>),
    ) -> Result<Self, ClientError> {
        let offset = attached.offset;
        let io = |e: io::Error| ClientError::Proto(e.into());
        let read = conn.stream.try_clone().map_err(io)?;
        let ends = Ends::holding(&conn.stream).map_err(io)?;
        let line = Arc::new(Mutex::new(Line {
            stream: conn.stream,
            timeout: conn.timeout,
            broken: None,
            stall: None,
            daemon_bound: attached.input_timeout_ms.map(Duration::from_millis),
            cuts: 0,
            waiting: None,
        }));
        Ok(Self {
            attached,
            replay,
            reader: Reader {
                stream: read,
                timeout: conn.timeout,
                read_timeout: Some(conn.timeout),
                line: line.clone(),
                ends: ends.clone(),
                socket: socket.to_owned(),
                session: session.to_owned(),
                offset,
                missed: Vec::new(),
                liveness: None,
                after_move: false,
            },
            writer: Writer { line, ends },
        })
    }

    pub fn attached(&self) -> Attached {
        self.attached.clone()
    }

    /// What the session printed before this client attached.
    pub fn replay(&self) -> &[u8] {
        &self.replay
    }

    pub fn send(&mut self, input: &[u8]) -> Result<(), ClientError> {
        self.writer.send(input)
    }

    /// Tells the shell its window is now `cols` by `rows` cells; the
    /// daemon sets the PTY's size and the kernel signals the shell.
    pub fn resize(&mut self, cols: u16, rows: u16) -> Result<(), ClientError> {
        self.writer.resize(cols, rows)
    }

    /// Ends the shell; its exit follows as [`Event::Exit`].
    pub fn close(&mut self) -> Result<(), ClientError> {
        self.writer.close()
    }

    pub fn next_event(&mut self) -> Result<Event, ClientError> {
        self.reader.next_event()
    }

    /// Splits the connection so one thread can wait on output for as long as
    /// the shell stays quiet while another writes. The reading half has no
    /// timeout: an idle shell is not a stuck daemon, and a dead daemon closes
    /// the socket.
    pub fn into_parts(self) -> Result<Parts, ClientError> {
        let mut reader = self.reader;
        proto::unless_peer_closed(reader.stream.set_read_timeout(None))
            .map_err(|e| ClientError::Proto(e.into()))?;
        reader.read_timeout = None;
        Ok(Parts {
            attached: self.attached,
            replay: self.replay,
            reader,
            writer: self.writer,
        })
    }
}

/// What a [`Client::create`] found.
pub enum Created {
    /// The daemon created the session, and this client is attached to it.
    New(Box<Client>),
    /// The daemon already held a session of that name, and left it as it is.
    AlreadyThere,
}

/// An attached connection, split.
pub struct Parts {
    pub attached: Attached,
    pub replay: Vec<u8>,
    pub reader: Reader,
    pub writer: Writer,
}

pub struct Reader {
    stream: UnixStream,
    /// The bound on a handshake, and what a timed-out read reports.
    timeout: Duration,
    /// The bound on waiting for output: `None` once split.
    read_timeout: Option<Duration>,
    line: Arc<Mutex<Line>>,
    ends: Arc<Mutex<Ends>>,
    socket: PathBuf,
    session: String,
    /// Bytes of output the session printed up to the last one this client
    /// has, so a move resumes exactly there.
    offset: u64,
    /// Output printed while this client attached again, after an input it
    /// sent was dropped: the next event, so nothing printed is lost.
    missed: Vec<u8>,
    /// How long the connection may say nothing before the daemon is checked,
    /// and how long the check may take; `None` checks nothing.
    liveness: Option<(Duration, Duration)>,
    /// The next read is the first on a connection a move just made, and a
    /// failure there is logged with where in its frame it came.
    after_move: bool,
}

impl Reader {
    /// Once the connection has said nothing for `quiet`, asks the daemon on a
    /// new connection whether it still answers ([`identify`]), within
    /// `answer_within`; no answer ends the connection as
    /// [`ClientError::DaemonUnanswered`]. Checked only between frames: a frame
    /// that stops part way still holds the read.
    pub fn set_liveness(&mut self, quiet: Duration, answer_within: Duration) {
        self.liveness = Some((quiet, answer_within));
    }

    /// Whether an event, or the connection's end, waits to be read within
    /// `within`. It reads nothing, so [`Reader::next_event`] still has it: a
    /// caller can learn that the daemon has spoken before it acts, without
    /// taking the word.
    pub fn waiting(&self, within: Duration) -> Result<bool, ClientError> {
        if !self.missed.is_empty() {
            return Ok(true);
        }
        readable(&self.stream, within).map_err(|e| ClientError::Proto(e.into()))
    }

    /// Waits until the connection has something to read, checking the daemon
    /// at each quiet spell.
    fn await_frame(&self) -> Result<(), ClientError> {
        let Some((quiet, within)) = self.liveness else {
            return Ok(());
        };
        loop {
            if readable(&self.stream, quiet).map_err(|e| ClientError::Proto(e.into()))? {
                return Ok(());
            }
            if let Err(e) = identify(&self.socket, within) {
                return Err(ClientError::DaemonUnanswered {
                    quiet,
                    waited: within,
                    why: e.to_string(),
                });
            }
        }
    }

    pub fn next_event(&mut self) -> Result<Event, ClientError> {
        if !self.missed.is_empty() {
            return Ok(Event::Output(std::mem::take(&mut self.missed)));
        }
        loop {
            self.await_frame()?;
            let (read, arrived) = read_frame_counted(&mut self.stream, self.timeout);
            let first_after_move = std::mem::take(&mut self.after_move);
            let frame = match read {
                Ok(frame) => frame,
                Err(e) => {
                    if first_after_move && says_of_the_move(&e) {
                        crate::daemon::log_line(&move_read_words(
                            &self.session,
                            "new",
                            "move",
                            self.stream.as_raw_fd(),
                            arrived,
                            &e,
                        ));
                    }
                    return Err(e);
                }
            };
            match frame {
                (Tag::Output, bytes) => {
                    self.offset += bytes.len() as u64;
                    return Ok(Event::Output(bytes));
                }
                (Tag::Exit, body) => {
                    return Ok(Event::Exit(
                        proto::parse(Tag::Exit, &body).map_err(ClientError::Proto)?,
                    ));
                }
                (Tag::Moving, body) => {
                    let moving: Moving =
                        proto::parse(Tag::Moving, &body).map_err(ClientError::Proto)?;
                    let missed = self.follow(moving)?;
                    if !missed.is_empty() {
                        return Ok(Event::Output(missed));
                    }
                }
                (Tag::TakenOver, _) => return Err(ClientError::TakenOver),
                (Tag::Refused, body) => return Err(refused(&body)),
                (Tag::InputStalled, body) => {
                    let stalled: InputStalled =
                        proto::parse(Tag::InputStalled, &body).map_err(ClientError::Proto)?;
                    let waited = Duration::from_millis(stalled.waited_ms);
                    self.missed = self.rejoin(stalled.undelivered, waited)?;
                    return Ok(Event::InputDropped {
                        undelivered: stalled.undelivered,
                        waited,
                    });
                }
                (got, _) => return Err(unexpected(Tag::Output, got)),
            }
        }
    }

    /// Follows the session to the daemon it is moving to: every input sent
    /// so far reaches the shell first, then this client attaches again from
    /// its offset, and gets back exactly the output it has not seen.
    fn follow(&mut self, moving: Moving) -> Result<Vec<u8>, ClientError> {
        let shared = self.line.clone();
        let mut line = lock(&shared);
        let deadline = Instant::now() + Duration::from_millis(moving.wait_ms);
        match self.move_line(&mut line, deadline, "move") {
            Ok(missed) => {
                // A write cut on the old connection leaves the new one sound,
                // and a stall wait armed by that cut finds nothing to end.
                line.broken = None;
                self.after_move = true;
                Ok(missed)
            }
            Err(why) => {
                line.broken = Some(Broken::Moved(why.clone()));
                // Nothing more can travel on the old connection either.
                if let Err(e) = line.stream.shutdown(Shutdown::Both)
                    && e.kind() != io::ErrorKind::NotConnected
                {
                    return Err(ClientError::MoveFailed(format!("{why}; and closing: {e}")));
                }
                Err(ClientError::MoveFailed(why))
            }
        }
    }

    /// Attaches again to the same daemon, from this client's offset, after
    /// the daemon ended the connection over an input the shell never took:
    /// the shell runs on, so only that input is lost. Returns the output
    /// printed meanwhile. A writer cut by the same end takes input again.
    fn rejoin(&mut self, undelivered: u64, waited: Duration) -> Result<Vec<u8>, ClientError> {
        let shared = self.line.clone();
        let mut line = lock(&shared);
        let deadline = Instant::now() + self.timeout;
        match self.move_line(&mut line, deadline, "rejoin") {
            Ok(missed) => {
                line.broken = None;
                Ok(missed)
            }
            Err(why) => {
                line.broken = Some(Broken::Moved(why.clone()));
                Err(ClientError::InputStalled {
                    undelivered,
                    waited,
                    why,
                })
            }
        }
    }

    /// Closes the old connection and attaches again on a new one. `reason`
    /// names why, a move or a rejoin, for the log line of a failed read.
    fn move_line(
        &mut self,
        line: &mut Line,
        deadline: Instant,
        reason: &str,
    ) -> Result<Vec<u8>, String> {
        // Attaching again would take the session from whoever holds it now.
        if lock(&self.ends).let_go {
            return Err(LET_GO.to_owned());
        }
        // The old daemon reads until this side closes, and writes every
        // input it read to the shell before the new daemon takes the
        // terminal over.
        if let Err(e) = line.stream.shutdown(Shutdown::Write)
            && e.kind() != io::ErrorKind::NotConnected
        {
            return Err(format!("closing the old connection: {e}"));
        }
        let left = |at: Instant| {
            let left = at.saturating_duration_since(Instant::now());
            if left.is_zero() {
                Err("it did not answer in time".to_owned())
            } else {
                Ok(left)
            }
        };
        // The old daemon sends nothing after `Moving`, so its end comes next.
        // macOS refuses to configure a socket both sides have shut, which is
        // that end already.
        let (ended, arrived) = match self.stream.set_read_timeout(Some(left(deadline)?)) {
            Ok(()) => {
                let mut counted = Counted {
                    stream: &mut self.stream,
                    got: 0,
                };
                let read = proto::read_frame(&mut counted);
                (read, counted.got)
            }
            Err(e) if e.raw_os_error() == Some(libc::EINVAL) => (Ok(None), 0),
            Err(e) => return Err(format!("closing the old connection: {e}")),
        };
        match ended {
            Ok(None) => {}
            Ok(Some((tag, _))) => {
                return Err(format!(
                    "the old connection sent a {tag:?} frame after moving"
                ));
            }
            Err(ProtoError::Io(e)) if e.kind() == io::ErrorKind::ConnectionReset => {}
            // Nothing more was due, so even a time-out here is a fault.
            Err(e) => {
                crate::daemon::log_line(&move_read_words(
                    &self.session,
                    "old",
                    reason,
                    self.stream.as_raw_fd(),
                    arrived,
                    &e,
                ));
                return Err(format!("closing the old connection: {e}"));
            }
        }
        // The socket is never unbound during a move, so a connection waits
        // in its queue until the new daemon serves it.
        let stream = loop {
            match UnixStream::connect(&self.socket) {
                Ok(stream) => break stream,
                Err(e) => {
                    if lock(&self.ends).let_go {
                        return Err(LET_GO.to_owned());
                    }
                    if Instant::now() >= deadline {
                        return Err(format!("reconnecting: {e}"));
                    }
                    thread::sleep(Duration::from_millis(20));
                }
            }
        };
        // A let-go from here on ends this attach where it stands.
        {
            let mut ends = lock(&self.ends);
            if ends.let_go {
                return Err(LET_GO.to_owned());
            }
            ends.attaching = Some(stream.try_clone().map_err(|e| e.to_string())?);
        }
        let attached = self.attach_again(stream, deadline, line);
        let mut ends = lock(&self.ends);
        let attaching = ends.attaching.take();
        if ends.let_go {
            return Err(LET_GO.to_owned());
        }
        let (attached, missed, stream, read) = attached?;
        line.stream = stream;
        // The daemon now serving may be a newer one, with its own bound.
        line.daemon_bound = attached.input_timeout_ms.map(Duration::from_millis);
        self.stream = read;
        self.offset = attached.offset;
        ends.current = attaching;
        Ok(missed)
    }

    /// Attaches `stream` to this session from this client's offset: the
    /// session's own output it missed, the socket for input, and a clone of
    /// it for output.
    fn attach_again(
        &self,
        stream: UnixStream,
        deadline: Instant,
        line: &Line,
    ) -> Result<(Attached, Vec<u8>, UnixStream, UnixStream), String> {
        let wait = deadline.saturating_duration_since(Instant::now());
        if wait.is_zero() {
            return Err("it did not answer in time".to_owned());
        }
        // A daemon that refused and closed first leaves its `Refused` to read.
        proto::unless_peer_closed(stream.set_read_timeout(Some(wait)))
            .and_then(|()| proto::unless_peer_closed(stream.set_write_timeout(Some(wait))))
            .map_err(|e| e.to_string())?;
        let mut conn = Conn {
            stream,
            timeout: wait,
        };
        let from = self.offset;
        let attach = conn
            .write_json(Tag::Hello, &Hello { protocol: PROTOCOL })
            .and_then(|()| {
                conn.write_json(
                    Tag::Attach,
                    &AttachOnly {
                        session: self.session.clone(),
                        from: Some(from),
                    },
                )
            })
            .and_then(|()| attach_reply(&mut conn));
        let (attached, missed) = attach.map_err(|e| e.to_string())?;
        if !attached.resumed {
            return Err(format!(
                "the new terminal service no longer holds its output from byte {from}"
            ));
        }
        let read = conn.stream.try_clone().map_err(|e| e.to_string())?;
        // A session that ended meanwhile is told of its exit, and the daemon
        // closes this connection straight after.
        proto::unless_peer_closed(read.set_read_timeout(self.read_timeout))
            .and_then(|()| {
                proto::unless_peer_closed(conn.stream.set_write_timeout(Some(line.timeout)))
            })
            .map_err(|e| e.to_string())?;
        Ok((attached, missed, conn.stream, read))
    }
}

pub struct Writer {
    line: Arc<Mutex<Line>>,
    ends: Arc<Mutex<Ends>>,
}

impl Writer {
    pub fn send(&mut self, input: &[u8]) -> Result<(), ClientError> {
        self.write(|line| line.write(Tag::Input, input))
    }

    pub fn resize(&mut self, cols: u16, rows: u16) -> Result<(), ClientError> {
        self.write(|line| line.write_json(Tag::Resize, &Resize { cols, rows }))
    }

    /// Ends the shell; its exit reaches the reading half.
    pub fn close(&mut self) -> Result<(), ClientError> {
        self.write(|line| line.write(Tag::Close, &[]))
    }

    fn write(
        &self,
        write: impl FnOnce(&mut Line) -> Result<(), ClientError>,
    ) -> Result<(), ClientError> {
        let mut line = lock(&self.line);
        let written = write(&mut line);
        if let Some(wait) = line.waiting.take() {
            let cut = line.cuts;
            // Never keeps the line: a connection dropped meanwhile closes.
            let shared = Arc::downgrade(&self.line);
            // No word of a stall within the wait: the daemon hangs, and the
            // connection ends as any cut one does, so the terminal is said to
            // be lost rather than left dark.
            let watch = thread::Builder::new()
                .name("hylla-sessions-stall-wait".into())
                .spawn(move || {
                    thread::sleep(wait);
                    let Some(shared) = shared.upgrade() else {
                        return;
                    };
                    let line = lock(&shared);
                    if line.cuts == cut && line.broken.is_some() {
                        // Ended already when the daemon closed it.
                        let _ = line.stream.shutdown(Shutdown::Both);
                    }
                });
            // No thread to time the wait: end the connection now.
            if watch.is_err() {
                let _ = line.stream.shutdown(Shutdown::Both);
            }
        }
        written
    }

    /// A write that timed out waits for the daemon to say the input stalled
    /// before the connection ends: as long as the serving daemon says it
    /// waits on a shell, or `fallback` where it does not say, and `margin`
    /// over it. Unset, the connection ends at once.
    pub fn set_stall_wait(&mut self, margin: Duration, fallback: Duration) {
        lock(&self.line).stall = Some(Stall { margin, fallback });
    }

    /// How long a write that times out now waits for word of a stall.
    pub fn stall_wait(&self) -> Option<Duration> {
        lock(&self.line).stall_wait()
    }

    /// Ends this connection only, both halves, for good, and any attach of it
    /// under way; the session keeps running. Returns at once, whatever a hung
    /// daemon holds up.
    pub fn disconnect(&self) -> io::Result<()> {
        let mut ends = lock(&self.ends);
        ends.let_go = true;
        let current = ends.current.as_ref().map(shut).transpose();
        let attaching = ends.attaching.as_ref().map(shut).transpose();
        current.and(attaching).map(drop)
    }
}

/// Every session the daemon on `socket` holds, running or ended but not yet
/// reported. A session made for a space is listed once its opener lets go of
/// it, whatever the opener typed into it. In the daemon's order: see
/// [`Tag::Listing`].
pub fn list(socket: &Path, timeout: Duration) -> Result<Vec<Listed>, ClientError> {
    let mut conn = Conn::connect(socket, timeout)?;
    conn.write(Tag::List, &[])?;
    match conn.frame()? {
        (Tag::Listing, body) => proto::parse(Tag::Listing, &body).map_err(ClientError::Proto),
        (Tag::Refused, body) => Err(refused(&body)),
        (got, _) => Err(unexpected(Tag::Listing, got)),
    }
}

/// The sessions a person closed while the daemon on `socket` has run: from
/// any device, by number or from the window attached to it.
pub fn list_closed(socket: &Path, timeout: Duration) -> Result<Vec<String>, ClientError> {
    let mut conn = Conn::connect(socket, timeout)?;
    conn.write(Tag::ListClosed, &[])?;
    match conn.frame()? {
        (Tag::ClosedListing, body) => {
            proto::parse(Tag::ClosedListing, &body).map_err(ClientError::Proto)
        }
        (Tag::Refused, body) => Err(refused(&body)),
        (got, _) => Err(unexpected(Tag::ClosedListing, got)),
    }
}

/// Ends `session` without attaching to it, so no client that holds it is
/// taken over: a running shell is hung up, and whatever is still running in
/// its session `grace` later is killed; an ended session is forgotten.
/// False when the daemon holds no such session.
pub fn dismiss(
    socket: &Path,
    session: &str,
    grace: Duration,
    timeout: Duration,
) -> Result<bool, ClientError> {
    let mut conn = Conn::connect(socket, timeout)?;
    conn.write_json(
        Tag::Dismiss,
        &Dismiss {
            session: session.to_owned(),
            grace_ms: Some(u64::try_from(grace.as_millis()).unwrap_or(u64::MAX)),
        },
    )?;
    match conn.frame()? {
        (Tag::Dismissed, _) => Ok(true),
        (Tag::NoSession, _) => Ok(false),
        (Tag::Refused, body) => Err(refused(&body)),
        (got, _) => Err(unexpected(Tag::Dismissed, got)),
    }
}

/// Gives `session` the person's own name, or takes it away with `None`.
/// False when the daemon holds no such session. A name longer than
/// `max_chars` characters, and a daemon too old to keep names, answer
/// [`ClientError::Refused`] saying why.
pub fn rename(
    socket: &Path,
    session: &str,
    name: Option<&str>,
    max_chars: u64,
    timeout: Duration,
) -> Result<bool, ClientError> {
    let mut conn = Conn::connect(socket, timeout)?;
    conn.write_json(
        Tag::Rename,
        &Rename {
            session: session.to_owned(),
            name: name.map(str::to_owned),
            max_chars,
        },
    )?;
    done(&mut conn)
}

/// Records which device has control of `session`, or that nobody has used it
/// with `None`. False when the daemon holds no such session. An owner that is
/// blank or holds a control character, and a daemon too old to keep one,
/// answer [`ClientError::Refused`] saying why.
pub fn set_owner(
    socket: &Path,
    session: &str,
    owner: Option<&Owner>,
    timeout: Duration,
) -> Result<bool, ClientError> {
    let mut conn = Conn::connect(socket, timeout)?;
    conn.write_json(
        Tag::Own,
        &Own {
            session: session.to_owned(),
            owner: owner.cloned(),
        },
    )?;
    done(&mut conn)
}

/// Writes [`crate::modes::PROMPT_RESET`] into `session`'s output, so every
/// viewer and every later replay turns the mouse, focus reports and the
/// alternate screen off, and shows the cursor. False when the daemon holds no
/// such session.
pub fn reset_modes(socket: &Path, session: &str, timeout: Duration) -> Result<bool, ClientError> {
    let mut conn = Conn::connect(socket, timeout)?;
    conn.write_json(
        Tag::ResetModes,
        &ResetModes {
            session: session.to_owned(),
        },
    )?;
    done(&mut conn)
}

fn done(conn: &mut Conn) -> Result<bool, ClientError> {
    match conn.frame()? {
        (Tag::Done, _) => Ok(true),
        (Tag::NoSession, _) => Ok(false),
        (Tag::Refused, body) => Err(refused(&body)),
        (got, _) => Err(unexpected(Tag::Done, got)),
    }
}

/// What the daemon on `socket` is. A daemon too old to say answers
/// [`ClientError::Refused`], naming the frame it could not read.
pub fn identify(socket: &Path, timeout: Duration) -> Result<Identity, ClientError> {
    let mut conn = Conn::raw(socket, timeout)?;
    conn.write(Tag::Identify, &[])?;
    match conn.frame()? {
        (Tag::Identity, body) => proto::parse(Tag::Identity, &body).map_err(ClientError::Proto),
        (Tag::Refused, body) => Err(refused(&body)),
        (got, _) => Err(unexpected(Tag::Identity, got)),
    }
}

/// Asks the daemon on `socket` to hand every session to a new daemon, and
/// waits up to `reply_within` for its answer: the new daemon's pid, or
/// [`ClientError::HandoverFailed`] with the old daemon still serving.
pub fn handover(
    socket: &Path,
    request: &Handover,
    reply_within: Duration,
) -> Result<u32, ClientError> {
    let mut conn = Conn::raw(socket, reply_within)?;
    conn.write_json(Tag::Handover, request)?;
    match conn.frame()? {
        (Tag::HandoverResult, body) => {
            let result: HandoverResult =
                proto::parse(Tag::HandoverResult, &body).map_err(ClientError::Proto)?;
            match (result.new_pid, result.failed) {
                (Some(pid), None) => Ok(pid),
                (_, Some(why)) => Err(ClientError::HandoverFailed(why)),
                (None, None) => Err(ClientError::HandoverFailed(
                    "the answer named no new service and no reason".into(),
                )),
            }
        }
        (Tag::Refused, body) => Err(refused(&body)),
        (got, _) => Err(unexpected(Tag::HandoverResult, got)),
    }
}

/// A connection on which the daemon announces each session as it becomes
/// attachable: an ordinary session as it is created, one made for a space
/// once its opener lets go of it, whatever it typed. A handover ends the
/// connection; a caller then watches again and lists.
pub struct Watch {
    stream: UnixStream,
    /// The bound on reading one frame once it has begun.
    timeout: Duration,
}

/// Starts a [`Watch`] on the daemon on `socket`, and returns once the daemon
/// says it is watching, within `timeout`. Every session that becomes
/// attachable after that is announced, so a listing asked for after this
/// returns misses none. A session in that listing can be announced too, so a
/// caller keeps one entry per `session`. A daemon too old to announce answers
/// [`ClientError::NotSupported`], having changed nothing, and a caller lists
/// instead.
pub fn watch(socket: &Path, timeout: Duration) -> Result<Watch, ClientError> {
    let mut conn = Conn::connect(socket, timeout)?;
    let answer = conn
        .write(Tag::Watch, &[])
        .and_then(|()| conn.frame())
        .map_err(|e| too_old(e, Tag::Watch))?;
    match answer {
        (Tag::Watching, _) => Ok(Watch {
            stream: conn.stream,
            timeout,
        }),
        (Tag::Refused, body) => Err(too_old(refused(&body), Tag::Watch)),
        (got, _) => Err(unexpected(Tag::Watching, got)),
    }
}

/// A partial frame must not restart the wait for a terminal to become visible.
struct Until<'a> {
    stream: &'a mut UnixStream,
    deadline: Instant,
}

impl io::Read for Until<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            // Do not wait, but keep a whole announcement the peer already sent.
            self.stream.set_nonblocking(true)?;
        } else {
            proto::unless_peer_closed(self.stream.set_read_timeout(Some(left)))?;
        }
        io::Read::read(self.stream, buf)
    }
}

impl Watch {
    /// Waits for the named session's complete announcement before `deadline`.
    /// Consumes the watch: a timeout can leave it in the middle of a frame.
    pub fn wait_for_session(mut self, session: &str, deadline: Instant) -> Result<(), ClientError> {
        let budget = deadline.saturating_duration_since(Instant::now());
        let mut reader = Until {
            stream: &mut self.stream,
            deadline,
        };
        loop {
            let tab = announced(frame_of(proto::read_frame(&mut reader), budget)?)?;
            if tab.session == session {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(ClientError::NoReply { waited: budget });
            }
        }
    }

    /// The next session announced, waiting at most `within` for it to begin;
    /// `None` when none came in that time. The connection's end, as at a
    /// handover, is [`ClientError::DaemonGone`].
    pub fn next_opened(&mut self, within: Duration) -> Result<Option<Listed>, ClientError> {
        if !readable(&self.stream, within).map_err(|e| ClientError::Proto(e.into()))? {
            return Ok(None);
        }
        announced(read_frame(&mut self.stream, self.timeout)?).map(Some)
    }
}

fn announced(frame: (Tag, Vec<u8>)) -> Result<Listed, ClientError> {
    match frame {
        (Tag::Opened, body) => proto::parse(Tag::Opened, &body).map_err(ClientError::Proto),
        (Tag::Refused, body) => Err(refused(&body)),
        (got, _) => Err(unexpected(Tag::Opened, got)),
    }
}

/// Why an agent launch or terminal start brought back no answer. Only a whole ask can start work.
#[derive(Debug, thiserror::Error)]
pub enum AgentLaunchError {
    /// The ask was not sent whole, or the daemon refused it unread. Nothing was started.
    #[error("the launch ask did not reach the session daemon; nothing was started: {0}")]
    NotSent(ClientError),
    /// The ask was sent whole and no answer came. It may have started.
    #[error("the launch ask was sent and no answer came; it may have started: {0}")]
    MayHaveStarted(ClientError),
    /// The daemon is too old to read this ask, and started nothing.
    #[error("the session daemon is too old to read this launch ask: {0}")]
    TooOld(String),
}

/// Asks the daemon on `socket` to launch the agent `ask` describes. Once the ask is sent whole,
/// each read of the answer waits at most [`AGENT_LAUNCH_BOUND`] with nothing arriving; the answer
/// is one small frame, so no total is promised beyond that. `connect` bounds the connection and
/// the sending. It never retries: an ask sent twice could start two agents. A daemon that closes
/// without an answer, as it does when its handler panicked, reads as
/// [`AgentLaunchError::MayHaveStarted`].
pub fn agent_launch(
    socket: &Path,
    ask: &AgentLaunchAsk,
    connect: Duration,
) -> Result<AgentLaunchAnswer, AgentLaunchError> {
    agent_launch_after(socket, ask, connect, || {})
}

/// [`agent_launch`], running `after_sent` once the ask is sent whole and before the wait for its
/// answer is set, so a test can let the daemon answer and close there.
fn agent_launch_after(
    socket: &Path,
    ask: &AgentLaunchAsk,
    connect: Duration,
    after_sent: impl FnOnce(),
) -> Result<AgentLaunchAnswer, AgentLaunchError> {
    launch_request(
        socket,
        ask,
        connect,
        Tag::AgentLaunch,
        Tag::AgentLaunched,
        after_sent,
    )
}

/// Ask once. A missing answer after sending is ambiguous; never retry automatically.
pub fn terminal_start(
    socket: &Path,
    ask: &proto::TerminalStartAsk,
    connect: Duration,
) -> Result<proto::TerminalStartAnswer, AgentLaunchError> {
    launch_request(
        socket,
        ask,
        connect,
        Tag::TerminalStart,
        Tag::TerminalStarted,
        || {},
    )
}

fn launch_request<T: serde::de::DeserializeOwned>(
    socket: &Path,
    ask: &impl serde::Serialize,
    connect: Duration,
    request: Tag,
    reply: Tag,
    after_sent: impl FnOnce(),
) -> Result<T, AgentLaunchError> {
    let mut conn = Conn::connect(socket, connect).map_err(AgentLaunchError::NotSent)?;
    conn.write_json(request, ask)
        .map_err(|e| unsent_launch(too_old(e, request)))?;
    // From here on the daemon may have acted on the ask.
    let sent = AgentLaunchError::MayHaveStarted;
    after_sent();
    // A daemon may answer and close before this runs: its answer then waits to be read, and
    // the refusal to set a wait on such a socket must not read as "no answer came".
    proto::unless_peer_closed(conn.stream.set_read_timeout(Some(AGENT_LAUNCH_BOUND)))
        .map_err(|e| sent(ClientError::Proto(e.into())))?;
    conn.timeout = AGENT_LAUNCH_BOUND;
    match conn.frame() {
        Ok((got, body)) if got == reply => {
            proto::parse(reply, &body).map_err(|e| sent(ClientError::Proto(e)))
        }
        // A daemon refuses only a connection it did not act on.
        Ok((Tag::Refused, body)) => Err(unsent_launch(too_old(refused(&body), request))),
        Ok((got, _)) => Err(sent(unexpected(reply, got))),
        // A daemon of another protocol reads nothing past the `Hello`.
        Err(mismatch @ ClientError::ProtocolMismatch { .. }) => {
            Err(AgentLaunchError::NotSent(mismatch))
        }
        Err(e) => Err(sent(e)),
    }
}

/// Why [`agent_ended`] brought back no answer.
#[derive(Debug, thiserror::Error)]
pub enum AgentEndedError {
    /// The ask was not sent whole, or the daemon refused it unread.
    #[error("the ended ask did not reach the session daemon: {0}")]
    NotSent(ClientError),
    /// The ask was sent whole and no answer came: whether the core took it is not known.
    #[error("the ended ask was sent and no answer came: {0}")]
    NoAnswer(ClientError),
    /// The daemon is too old to read an ended ask.
    #[error("the session daemon is too old to take an ended ask: {0}")]
    TooOld(String),
}

/// Tells the daemon on `socket` that the agent of the record `ask` names has ended, so its core
/// marks the agent's unfinished board duties. Each read of the answer waits at most
/// [`AGENT_ENDED_BOUND`] with nothing arriving; `connect` bounds the connection and the sending.
/// It never retries: the core runs its own tries of the step.
pub fn agent_ended(
    socket: &Path,
    ask: &AgentEndedAsk,
    connect: Duration,
) -> Result<AgentEndedAnswer, AgentEndedError> {
    let unsent = |e: ClientError| match too_old(e, Tag::AgentEnded) {
        ClientError::NotSupported(why) => AgentEndedError::TooOld(why),
        other => AgentEndedError::NotSent(other),
    };
    let mut conn = Conn::connect(socket, connect).map_err(AgentEndedError::NotSent)?;
    conn.write_json(Tag::AgentEnded, ask).map_err(unsent)?;
    let sent = AgentEndedError::NoAnswer;
    proto::unless_peer_closed(conn.stream.set_read_timeout(Some(AGENT_ENDED_BOUND)))
        .map_err(|e| sent(ClientError::Proto(e.into())))?;
    conn.timeout = AGENT_ENDED_BOUND;
    match conn.frame() {
        Ok((Tag::AgentEndAnswer, body)) => {
            proto::parse(Tag::AgentEndAnswer, &body).map_err(|e| sent(ClientError::Proto(e)))
        }
        Ok((Tag::Refused, body)) => Err(unsent(refused(&body))),
        Ok((got, _)) => Err(sent(unexpected(Tag::AgentEndAnswer, got))),
        Err(mismatch @ ClientError::ProtocolMismatch { .. }) => {
            Err(AgentEndedError::NotSent(mismatch))
        }
        Err(e) => Err(sent(e)),
    }
}

/// Why [`ingest`] brought back no answer. What splits the first two is whether the ask reached
/// the daemon whole: only then may an ingest have run.
#[derive(Debug, thiserror::Error)]
pub enum IngestAskError {
    /// The ask was not sent whole, or the daemon refused it unread. Nothing was ingested.
    #[error("the ingest ask did not reach the session daemon; nothing was ingested: {0}")]
    NotSent(ClientError),
    /// The ask was sent whole and no answer came. The ingest may have run, and may still.
    #[error("the ingest ask was sent and no answer came; the ingest may have run: {0}")]
    MayHaveRun(ClientError),
    /// The daemon is too old to read an ingest ask, and ingested nothing.
    #[error("the session daemon is too old to ingest: {0}")]
    TooOld(String),
}

/// Asks the daemon on `socket` to run the ingest `ask` describes, and gives each progress frame
/// to `progress` as it comes. The daemon runs an ask from any build; its answer names its own
/// build beside the outcome, and [`IngestAnswered::other_build_line`] gives the line to print
/// when that build is not this one. Each read waits at most [`INGEST_IDLE_BOUND`] with nothing
/// arriving; the daemon sends a frame at least each [`crate::proto::INGEST_BEAT`]. `connect`
/// bounds the connection and the sending. It never retries. Closing the connection, as this does
/// when it returns early, stops the ingest in the daemon.
pub fn ingest(
    socket: &Path,
    ask: &IngestAsk,
    connect: Duration,
    mut progress: impl FnMut(IngestProgress),
) -> Result<IngestAnswered, IngestAskError> {
    let mut conn = Conn::connect(socket, connect).map_err(IngestAskError::NotSent)?;
    conn.write_json(Tag::IngestAsk, ask)
        .map_err(|e| unsent_ingest(too_old(e, Tag::IngestAsk)))?;
    let sent = IngestAskError::MayHaveRun;
    proto::unless_peer_closed(conn.stream.set_read_timeout(Some(INGEST_IDLE_BOUND)))
        .map_err(|e| sent(ClientError::Proto(e.into())))?;
    conn.timeout = INGEST_IDLE_BOUND;
    loop {
        match conn.frame() {
            Ok((Tag::IngestProgress, body)) => {
                progress(
                    proto::parse(Tag::IngestProgress, &body)
                        .map_err(|e| sent(ClientError::Proto(e)))?,
                );
            }
            Ok((Tag::IngestAnswer, body)) => {
                return proto::parse(Tag::IngestAnswer, &body)
                    .map_err(|e| sent(ClientError::Proto(e)));
            }
            // A daemon refuses only a connection it did not act on.
            Ok((Tag::Refused, body)) => {
                return Err(unsent_ingest(too_old(refused(&body), Tag::IngestAsk)));
            }
            Ok((got, _)) => return Err(sent(unexpected(Tag::IngestAnswer, got))),
            Err(mismatch @ ClientError::ProtocolMismatch { .. }) => {
                return Err(IngestAskError::NotSent(mismatch));
            }
            Err(e) => return Err(sent(e)),
        }
    }
}

/// An error from before the daemon acted on an ingest ask: too old, or not sent.
fn unsent_ingest(e: ClientError) -> IngestAskError {
    match e {
        ClientError::NotSupported(why) => IngestAskError::TooOld(why),
        other => IngestAskError::NotSent(other),
    }
}

/// An error from before the daemon acted on a launch ask: too old, or not sent.
fn unsent_launch(e: ClientError) -> AgentLaunchError {
    match e {
        ClientError::NotSupported(why) => AgentLaunchError::TooOld(why),
        other => AgentLaunchError::NotSent(other),
    }
}

/// A refusal that names `tag` as a frame the daemon cannot read comes from a
/// daemon that predates the request; any other error stays as it is.
fn too_old(e: ClientError, tag: Tag) -> ClientError {
    let unknown = ProtoError::UnknownTag(tag as u8).to_string();
    match e {
        ClientError::Refused(why) if why.contains(&unknown) => ClientError::NotSupported(why),
        other => other,
    }
}

fn refused(body: &[u8]) -> ClientError {
    match proto::parse::<Refused>(Tag::Refused, body) {
        Ok(refused) => ClientError::Refused(refused.message),
        Err(e) => ClientError::Proto(e),
    }
}

fn unexpected(expected: Tag, got: Tag) -> ClientError {
    ClientError::Proto(ProtoError::Unexpected { expected, got })
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::os::unix::net::UnixListener;

    /// Only an end, a protocol fault or a protocol mismatch on the new
    /// connection's first read after a move is logged; a quiet shell's
    /// time-out is not. Catches: a move line for a shell that only printed
    /// nothing, or a mismatch that goes unlogged.
    #[test]
    fn a_move_line_is_written_only_for_an_end_or_a_fault() {
        let waited = Duration::from_secs(1);
        let cases = [
            ("a cut frame", ClientError::DaemonGone(Gone::CutShort), true),
            (
                "a fault",
                ClientError::Proto(ProtoError::UnknownTag(200)),
                true,
            ),
            (
                "a protocol mismatch",
                ClientError::ProtocolMismatch {
                    daemon: 2,
                    client: 1,
                    pid: 7,
                },
                true,
            ),
            ("a quiet shell", ClientError::NoReply { waited }, false),
        ];
        for (case, error, logged) in cases {
            assert_eq!(says_of_the_move(&error), logged, "{case}");
        }
        let reads = [
            ("would block", io::ErrorKind::WouldBlock, true),
            ("timed out", io::ErrorKind::TimedOut, true),
            ("reset", io::ErrorKind::ConnectionReset, false),
        ];
        for (case, kind, quiet) in reads {
            assert_eq!(is_time_out(kind), quiet, "{case}");
        }
    }

    use super::*;

    fn shell() -> Open {
        Open {
            session: "s".into(),
            argv: vec!["/bin/sh".into()],
            cwd: None,
            env: vec![],
            cols: 80,
            rows: 24,
            ring_bytes: 1024,
            space: None,
            name: None,
            name_max_chars: None,
            requested_space: None,
        }
    }

    fn attached(replay_bytes: u64, offset: u64, resumed: bool) -> Attached {
        Attached {
            pid: 1,
            created: true,
            truncated: false,
            replay_bytes,
            cols: 80,
            rows: 24,
            offset,
            resumed,
            sizes: Vec::new(),
            input_timeout_ms: None,
            space: None,
        }
    }

    /// Whether `peer`'s other end has ended: past what it already sent, the
    /// end reads as nothing, while an open end has nothing to read yet.
    fn ended(peer: &mut UnixStream) -> bool {
        peer.set_nonblocking(true).unwrap();
        let mut buf = vec![0; 64 * 1024];
        loop {
            match peer.read(&mut buf) {
                Ok(0) => return true,
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return false,
                Err(e) => panic!("{e}"),
            }
        }
    }

    extern "C" fn ignore(_: libc::c_int) {}

    /// A daemon serving `stream`'s session: attaches it with no replay.
    fn attach_one(stream: &mut UnixStream) {
        for want in [Tag::Hello, Tag::Open] {
            assert_eq!(proto::read_frame(stream).unwrap().unwrap().0, want);
        }
        proto::write_json(stream, Tag::Attached, &attached(0, 0, false)).unwrap();
        proto::write_replay(stream, b"").unwrap();
    }

    fn identity_of(pid: u32) -> Identity {
        Identity {
            protocol: PROTOCOL,
            pid,
            exe: None,
            exe_dev: None,
            exe_ino: None,
            can_hand_over: false,
        }
    }

    /// A daemon that stops reading the first connection until told a write
    /// was cut on it, then moves the session: the new connection, attached
    /// from offset 0 with `hi` missed, goes to `then`.
    fn moves_after_a_cut(
        then: impl FnOnce(UnixStream) + Send + 'static,
    ) -> (
        tempfile::TempDir,
        std::path::PathBuf,
        std::sync::mpsc::Sender<()>,
        thread::JoinHandle<()>,
    ) {
        let dir = tempfile::Builder::new().prefix("hs").tempdir().unwrap();
        let socket = dir.path().join("s.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let (cut, was_cut) = std::sync::mpsc::channel::<()>();
        let daemon = thread::spawn(move || {
            let (mut old, _) = listener.accept().unwrap();
            proto::read_frame(&mut old).unwrap().unwrap();
            proto::read_frame(&mut old).unwrap().unwrap();
            proto::write_json(&mut old, Tag::Attached, &attached(0, 0, false)).unwrap();
            proto::write_replay(&mut old, b"").unwrap();
            was_cut.recv().unwrap();
            let moving = Moving {
                offset: 0,
                wait_ms: 5000,
            };
            proto::write_json(&mut old, Tag::Moving, &moving).unwrap();
            old.shutdown(Shutdown::Write).unwrap();
            // The cut frame's torn bytes, up to the client's end.
            let _ = std::io::copy(&mut old, &mut std::io::sink());
            let (mut new, _) = listener.accept().unwrap();
            proto::read_frame(&mut new).unwrap().unwrap();
            proto::read_frame(&mut new).unwrap().unwrap();
            proto::write_json(&mut new, Tag::Attached, &attached(2, 2, true)).unwrap();
            proto::write_replay(&mut new, b"hi").unwrap();
            then(new);
        });
        (dir, socket, cut, daemon)
    }

    /// Cuts a write on the client's first connection, with `margin` as its
    /// stall wait, and follows the move that comes after: returns both halves
    /// and a time by which the stall wait was armed.
    fn cut_then_followed(
        socket: &std::path::Path,
        cut: &std::sync::mpsc::Sender<()>,
        margin: Duration,
    ) -> (Reader, Writer, Instant) {
        let client = Client::open(socket, &shell(), Duration::from_millis(300)).unwrap();
        let Parts {
            mut reader,
            mut writer,
            ..
        } = client.into_parts().unwrap();
        writer.set_stall_wait(margin, Duration::ZERO);
        // More than any socket buffer holds, so the write stops part way.
        assert!(matches!(
            writer.send(&vec![b'x'; 8 << 20]),
            Err(ClientError::NoReply { .. })
        ));
        // The send arms the stall wait before it returns.
        let armed = Instant::now();
        cut.send(()).unwrap();
        assert_eq!(reader.next_event().unwrap(), Event::Output(b"hi".to_vec()));
        (reader, writer, armed)
    }

    mod real_wait {
        use super::*;

        /// A bare close says how it showed, and a read counts the bytes of the
        /// frame that came before it: none at a clean end between frames, some
        /// when a header is cut. Catches: two ends that read alike, or a count
        /// that misses part of a frame.
        #[test]
        fn a_bare_close_says_how_it_showed_and_how_much_of_the_frame_came() {
            let cases = [
                (Gone::EndBeforeFrame, "end of file before a frame"),
                (Gone::CutShort, "end of file part way through a frame"),
                (Gone::Reset, "connection reset"),
                (Gone::BrokenPipe, "broken pipe"),
            ];
            for (gone, words) in cases {
                assert_eq!(
                    ClientError::DaemonGone(gone).to_string(),
                    format!("the session daemon closed the connection ({words})"),
                    "{gone:?}"
                );
            }
            for (case, sent) in [("a clean end", &[][..]), ("a cut header", &[1, 0, 0][..])] {
                let (mut ours, mut theirs) = UnixStream::pair().unwrap();
                std::io::Write::write_all(&mut theirs, sent).unwrap();
                drop(theirs);
                let (read, arrived) = read_frame_counted(&mut ours, Duration::from_secs(5));
                let gone = if sent.is_empty() {
                    Gone::EndBeforeFrame
                } else {
                    Gone::CutShort
                };
                assert!(
                    matches!(read, Err(ClientError::DaemonGone(g)) if g == gone),
                    "{case}: {read:?}"
                );
                assert_eq!(arrived, sent.len(), "{case}");
            }
            let cut = ClientError::DaemonGone(Gone::CutShort);
            let cases = [
                (
                    "new",
                    "move",
                    ": its first read on the new connection of a move (descriptor 7) failed with 3 \
                 byte(s) of the frame in: the session daemon closed the connection (end of file \
                 part way through a frame)",
                ),
                (
                    "old",
                    "rejoin",
                    ": its first read on the old connection of a rejoin (descriptor 7) failed with 3 \
                 byte(s) of the frame in: the session daemon closed the connection (end of file \
                 part way through a frame)",
                ),
            ];
            for (which, reason, ends) in cases {
                let line = move_read_words("count", which, reason, 7, 3, &cut);
                assert!(
                    line.starts_with("hylla-sessions: a client of \"count\" in pid "),
                    "{line}"
                );
                assert!(line.ends_with(ends), "{line}");
            }
        }

        /// A daemon that answers a launch ask and closes before the asker sets its wait is still
        /// heard: the answer is read. Fails when that close reads as "the agent may have started",
        /// which is what a launch that was answered would then tell its caller.
        #[test]
        fn a_launch_answer_sent_before_the_asker_sets_its_wait_is_read() {
            let wait = Duration::from_secs(10);
            let dir = tempfile::tempdir().unwrap();
            let socket = dir.path().join("s.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            let (closed, was_closed) = std::sync::mpsc::channel();
            let daemon = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                stream.set_read_timeout(Some(wait)).unwrap();
                for expected in [Tag::Hello, Tag::AgentLaunch] {
                    match proto::read_frame(&mut stream).unwrap() {
                        Some((tag, _)) if tag == expected => {}
                        other => panic!(
                            "expected {expected:?}, read {:?}",
                            other.map(|(tag, _)| tag)
                        ),
                    }
                }
                let answer = AgentLaunchAnswer::Refused {
                    code: "no-such-type".into(),
                    words: "no agent type is named builder".into(),
                };
                proto::write_json(&mut stream, Tag::AgentLaunched, &answer).unwrap();
                drop(stream);
                closed.send(()).unwrap();
            });
            let ask = AgentLaunchAsk {
                agent_type: "builder".into(),
                name: "b-ada".into(),
                prompt: "the work".into(),
                folder: "/work".into(),
                space: None,
                ..AgentLaunchAsk::default()
            };
            let answer = agent_launch_after(&socket, &ask, wait, || {
                was_closed
                    .recv_timeout(wait)
                    .expect("the daemon answered and closed");
            });
            daemon.join().unwrap();
            match answer {
                Ok(AgentLaunchAnswer::Refused { code, .. }) => assert_eq!(code, "no-such-type"),
                Ok(_) => panic!("another answer than the one sent"),
                Err(e) => panic!("the answer that was sent was not read: {e}"),
            }
        }

        /// The wait for word of a stall belongs to one cut: once the line was
        /// mended and cut again, the first cut's wait ends nothing, and only the
        /// second cut's wait ends the connection.
        #[test]
        fn a_stall_wait_from_an_earlier_cut_never_ends_a_later_one() {
            let wait = Duration::from_millis(3000);
            let (stream, mut peer) = UnixStream::pair().unwrap();
            stream
                .set_write_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            let line = Arc::new(Mutex::new(Line {
                stream,
                timeout: Duration::from_millis(20),
                broken: None,
                stall: Some(Stall {
                    margin: wait,
                    fallback: Duration::ZERO,
                }),
                daemon_bound: None,
                cuts: 0,
                waiting: None,
            }));
            let mut writer = Writer {
                line: line.clone(),
                ends: Arc::default(),
            };
            let big = vec![b'a'; 1024 * 1024];
            assert!(matches!(
                writer.send(&big),
                Err(ClientError::NoReply { .. })
            ));
            // Mended as a rejoin mends it, most of a wait later: the first cut's
            // wait ends after the mend, and nine tenths of a wait before the
            // second's can, so only a scheduler that late could hide a stale end.
            thread::sleep(wait * 9 / 10);
            lock(&line).broken = None;
            let second = Instant::now();
            assert!(matches!(
                writer.send(&big),
                Err(ClientError::NoReply { .. })
            ));

            // A wait never ends early, however loaded the machine: only the
            // second cut's, begun after `second`, may end the line.
            let ended_at = loop {
                if ended(&mut peer) {
                    break Instant::now();
                }
                assert!(
                    second.elapsed() < wait * 10,
                    "the second cut's wait never ended the line"
                );
                thread::sleep(Duration::from_millis(10));
            };
            assert!(
                ended_at >= second + wait,
                "the line ended {:?} into the second cut's wait of {wait:?}",
                ended_at - second
            );
        }

        /// A connection both halves let go of closes at once, though a cut on it
        /// still waits for word of a stall: the wait never keeps its socket open.
        #[test]
        fn a_stall_wait_never_keeps_a_dropped_connection_open() {
            let wait = Duration::from_secs(30);
            let (stream, mut peer) = UnixStream::pair().unwrap();
            stream
                .set_write_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            let mut writer = Writer {
                line: Arc::new(Mutex::new(Line {
                    stream,
                    timeout: Duration::from_millis(20),
                    broken: None,
                    stall: Some(Stall {
                        margin: wait,
                        fallback: Duration::ZERO,
                    }),
                    daemon_bound: None,
                    cuts: 0,
                    waiting: None,
                })),
                ends: Arc::default(),
            };
            assert!(matches!(
                writer.send(&vec![b'a'; 1024 * 1024]),
                Err(ClientError::NoReply { .. })
            ));
            drop(writer);
            let dropped = Instant::now();
            while !ended(&mut peer) {
                assert!(
                    dropped.elapsed() < Duration::from_secs(3),
                    "the socket stayed open after both halves were dropped"
                );
                thread::sleep(Duration::from_millis(10));
            }
        }

        /// Letting go while the reading half attaches again, after a stall, to a
        /// daemon that has not answered yet: the let-go returns at once, the
        /// attach in flight ends, and the reading half says it was let go of.
        #[test]
        fn letting_go_during_an_attach_again_returns_at_once_and_ends_the_attach() {
            let dir = tempfile::Builder::new().prefix("hs").tempdir().unwrap();
            let socket = dir.path().join("s.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            let (asked, attaching) = std::sync::mpsc::channel();
            let (go, ready) = std::sync::mpsc::channel::<()>();
            let daemon = thread::spawn(move || {
                let (mut first, _) = listener.accept().unwrap();
                for want in [Tag::Hello, Tag::Open] {
                    assert_eq!(proto::read_frame(&mut first).unwrap().unwrap().0, want);
                }
                proto::write_json(&mut first, Tag::Attached, &attached(0, 0, false)).unwrap();
                proto::write_replay(&mut first, b"").unwrap();
                ready.recv().unwrap();
                let stalled = InputStalled {
                    undelivered: 1,
                    waited_ms: 10,
                };
                proto::write_json(&mut first, Tag::InputStalled, &stalled).unwrap();
                drop(first);
                let (mut again, _) = listener.accept().unwrap();
                for want in [Tag::Hello, Tag::Attach] {
                    assert_eq!(proto::read_frame(&mut again).unwrap().unwrap().0, want);
                }
                // Never answers: the attach waits on it.
                asked.send(()).unwrap();
                again
            });
            let timeout = Duration::from_secs(10);
            let client = Client::open(&socket, &shell(), timeout).unwrap();
            let Parts {
                mut reader, writer, ..
            } = client.into_parts().unwrap();
            let (told, hear) = std::sync::mpsc::channel();
            let reading = thread::spawn(move || told.send(reader.next_event()).unwrap());
            go.send(()).unwrap();
            attaching.recv_timeout(timeout).unwrap();
            let mut again = daemon.join().unwrap();

            let from = Instant::now();
            let let_go = writer.disconnect();
            let took = from.elapsed();
            let heard = hear.recv_timeout(timeout * 2);
            reading.join().unwrap();
            assert!(let_go.is_ok(), "{let_go:?}");
            assert!(
                took < Duration::from_secs(2),
                "letting go waited {took:?} on the attach"
            );
            assert!(
                matches!(
                    &heard,
                    Ok(Err(ClientError::InputStalled { why, .. })) if why == "this connection was let go of"
                ),
                "{heard:?}"
            );
            assert!(
                from.elapsed() < Duration::from_secs(2),
                "the reading half heard of the let-go {:?} after it",
                from.elapsed()
            );
            assert!(ended(&mut again), "the attach in flight was left open");
        }

        /// Letting go ends the attached connection itself, both halves: the
        /// daemon hears the end, the reading half stops waiting, and letting go
        /// again of a connection already ended is no error.
        #[test]
        fn letting_go_ends_the_attached_connection_and_twice_is_no_error() {
            let dir = tempfile::Builder::new().prefix("hs").tempdir().unwrap();
            let socket = dir.path().join("s.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            let daemon = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                attach_one(&mut stream);
                // Reads to the end the client's let-go makes.
                while let Ok(Some(_)) = proto::read_frame(&mut stream) {}
            });
            let client = Client::open(&socket, &shell(), Duration::from_secs(5)).unwrap();
            let Parts {
                mut reader, writer, ..
            } = client.into_parts().unwrap();
            let (told, hear) = std::sync::mpsc::channel();
            let reading = thread::spawn(move || told.send(reader.next_event()).unwrap());
            writer.disconnect().unwrap();
            let heard = hear.recv_timeout(Duration::from_secs(5));
            assert!(heard.as_ref().is_ok_and(Result::is_err), "{heard:?}");
            reading.join().unwrap();
            daemon.join().unwrap();
            let again = writer.disconnect();
            assert!(again.is_ok(), "{again:?}");
        }

        /// A signal that interrupts the wait for output is no error: the wait
        /// goes on, and ends as a quiet spell.
        #[test]
        fn a_signal_during_the_wait_for_output_is_no_error() {
            // SAFETY: a handler that does nothing, for a signal only this test sends.
            unsafe {
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = ignore as *const () as usize;
                assert_eq!(
                    libc::sigaction(libc::SIGUSR1, &action, std::ptr::null_mut()),
                    0
                );
            }
            let (stream, _peer) = UnixStream::pair().unwrap();
            // SAFETY: the calling thread's own handle.
            let me = unsafe { libc::pthread_self() } as usize;
            let poke = thread::spawn(move || {
                thread::sleep(Duration::from_millis(100));
                // SAFETY: `me` is the waiting test thread, alive until `poke` is joined.
                unsafe { libc::pthread_kill(me as libc::pthread_t, libc::SIGUSR1) };
            });
            let quiet = readable(&stream, Duration::from_millis(400));
            poke.join().unwrap();
            assert!(matches!(quiet, Ok(false)), "{quiet:?}");
        }

        /// A connection quiet for the declared time asks, on a new connection,
        /// whether the daemon still answers; one that does not answer within the
        /// bound ends the reading half, saying both times, never left dark.
        #[test]
        fn a_quiet_connection_to_a_daemon_that_does_not_answer_a_check_ends_loudly() {
            let dir = tempfile::Builder::new().prefix("hs").tempdir().unwrap();
            let socket = dir.path().join("s.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            let (held, hold) = std::sync::mpsc::channel();
            let daemon = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                attach_one(&mut stream);
                // Hung: it accepts nothing more, and says nothing more.
                held.send((listener, stream)).unwrap();
            });
            let client = Client::open(&socket, &shell(), Duration::from_secs(5)).unwrap();
            let _hung = hold.recv().unwrap();
            daemon.join().unwrap();
            let mut reader = client.into_parts().unwrap().reader;
            let (quiet, within) = (Duration::from_millis(200), Duration::from_millis(300));
            reader.set_liveness(quiet, within);
            let from = Instant::now();
            let heard = reader.next_event();
            let took = from.elapsed();
            assert!(
                matches!(
                    &heard,
                    Err(ClientError::DaemonUnanswered { quiet: q, waited, .. })
                        if *q == quiet && *waited == within
                ),
                "{heard:?}"
            );
            assert!(
                took >= quiet + within && took < Duration::from_secs(5),
                "ended {took:?} after the read began"
            );
        }

        /// The edge the check cannot see, as it is today: a daemon that answers
        /// the check while this session's own connection says nothing (one
        /// session's stuck thread). The reading half waits on, dark, through every
        /// check, and reads what comes once the connection speaks.
        #[test]
        fn a_quiet_connection_to_a_daemon_that_answers_the_check_waits_on() {
            let dir = tempfile::Builder::new().prefix("hs").tempdir().unwrap();
            let socket = dir.path().join("s.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            let checks = 3;
            let daemon = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                attach_one(&mut stream);
                for _ in 0..checks {
                    let (mut check, _) = listener.accept().unwrap();
                    let (tag, _) = proto::read_frame(&mut check).unwrap().unwrap();
                    assert_eq!(tag, Tag::Identify);
                    proto::write_json(&mut check, Tag::Identity, &identity_of(7)).unwrap();
                }
                proto::write_frame(&mut stream, Tag::Output, b"late").unwrap();
                stream
            });
            let client = Client::open(&socket, &shell(), Duration::from_secs(5)).unwrap();
            let mut reader = client.into_parts().unwrap().reader;
            let quiet = Duration::from_millis(150);
            reader.set_liveness(quiet, Duration::from_secs(2));
            let from = Instant::now();
            let heard = reader.next_event();
            let _open = daemon.join().unwrap();
            assert_eq!(heard.unwrap(), Event::Output(b"late".to_vec()));
            assert!(from.elapsed() >= quiet * checks, "{:?}", from.elapsed());
        }

        /// A known gap, as it is today: the check runs only between frames, so a
        /// daemon that stops part way through one holds the read past every
        /// check; its end, when it comes, is still heard.
        #[test]
        fn a_daemon_stopped_inside_a_frame_holds_the_read_past_the_check() {
            let dir = tempfile::Builder::new().prefix("hs").tempdir().unwrap();
            let socket = dir.path().join("s.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            let (held, hold) = std::sync::mpsc::channel();
            let daemon = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                attach_one(&mut stream);
                // The header of a ten-byte frame, and nothing of its body.
                std::io::Write::write_all(&mut stream, &[Tag::Output as u8, 0, 0, 0, 10]).unwrap();
                held.send((listener, stream)).unwrap();
            });
            let client = Client::open(&socket, &shell(), Duration::from_secs(5)).unwrap();
            let (listener, stream) = hold.recv().unwrap();
            daemon.join().unwrap();
            let mut reader = client.into_parts().unwrap().reader;
            reader.set_liveness(Duration::from_millis(100), Duration::from_millis(200));
            let (told, hear) = std::sync::mpsc::channel();
            let reading = thread::spawn(move || told.send(reader.next_event()).unwrap());
            assert!(
                hear.recv_timeout(Duration::from_millis(1500)).is_err(),
                "the read inside a frame ended: the gap is closed, so this test is stale"
            );
            drop((listener, stream));
            let heard = hear.recv_timeout(Duration::from_secs(5)).unwrap();
            reading.join().unwrap();
            assert!(
                matches!(heard, Err(ClientError::DaemonGone(Gone::CutShort))),
                "{heard:?}"
            );
        }

        /// The daemon a connection attaches to again says its own input bound, as
        /// a newer one taking over can: the stall wait follows it, never the
        /// bound of the daemon first attached.
        #[test]
        fn the_stall_wait_follows_the_bound_of_the_daemon_attached_again() {
            let dir = tempfile::Builder::new().prefix("hs").tempdir().unwrap();
            let socket = dir.path().join("s.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            let (held, hold) = std::sync::mpsc::channel();
            let (go, ready) = std::sync::mpsc::channel::<()>();
            let daemon = thread::spawn(move || {
                let (mut first, _) = listener.accept().unwrap();
                for want in [Tag::Hello, Tag::Open] {
                    assert_eq!(proto::read_frame(&mut first).unwrap().unwrap().0, want);
                }
                let started = Attached {
                    input_timeout_ms: Some(100_000),
                    ..attached(0, 0, false)
                };
                proto::write_json(&mut first, Tag::Attached, &started).unwrap();
                proto::write_replay(&mut first, b"").unwrap();
                // Once the client has split: a socket both sides have shut can
                // no longer be configured.
                ready.recv().unwrap();
                let stalled = InputStalled {
                    undelivered: 1,
                    waited_ms: 100_000,
                };
                proto::write_json(&mut first, Tag::InputStalled, &stalled).unwrap();
                drop(first);
                let (mut again, _) = listener.accept().unwrap();
                for want in [Tag::Hello, Tag::Attach] {
                    assert_eq!(proto::read_frame(&mut again).unwrap().unwrap().0, want);
                }
                let newer = Attached {
                    input_timeout_ms: Some(2000),
                    ..attached(0, 0, true)
                };
                proto::write_json(&mut again, Tag::Attached, &newer).unwrap();
                proto::write_replay(&mut again, b"").unwrap();
                held.send(again).unwrap();
            });
            let margin = Duration::from_millis(300);
            let client = Client::open(&socket, &shell(), Duration::from_secs(5)).unwrap();
            let Parts {
                mut reader,
                mut writer,
                ..
            } = client.into_parts().unwrap();
            writer.set_stall_wait(margin, Duration::from_secs(9));
            assert_eq!(
                writer.stall_wait(),
                Some(Duration::from_millis(100_000) + margin)
            );

            go.send(()).unwrap();
            let heard = reader.next_event();
            assert!(matches!(heard, Ok(Event::InputDropped { .. })), "{heard:?}");
            let _open = hold.recv().unwrap();
            daemon.join().unwrap();
            assert_eq!(
                writer.stall_wait(),
                Some(Duration::from_millis(2000) + margin)
            );
        }

        /// An older daemon says nothing of its input bound: the stall wait is the
        /// caller's fallback and margin.
        #[test]
        fn the_stall_wait_falls_back_where_the_daemon_does_not_say_its_bound() {
            let dir = tempfile::Builder::new().prefix("hs").tempdir().unwrap();
            let socket = dir.path().join("s.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            let (held, hold) = std::sync::mpsc::channel();
            let daemon = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                for want in [Tag::Hello, Tag::Open] {
                    assert_eq!(proto::read_frame(&mut stream).unwrap().unwrap().0, want);
                }
                proto::write_json(&mut stream, Tag::Attached, &attached(0, 0, false)).unwrap();
                proto::write_replay(&mut stream, b"").unwrap();
                held.send(stream).unwrap();
            });
            let mut client = Client::open(&socket, &shell(), Duration::from_secs(5)).unwrap();
            let _open = hold.recv().unwrap();
            daemon.join().unwrap();
            assert_eq!(client.attached().input_timeout_ms, None);
            client
                .writer
                .set_stall_wait(Duration::from_millis(300), Duration::from_secs(9));
            assert_eq!(
                client.writer.stall_wait(),
                Some(Duration::from_secs(9) + Duration::from_millis(300))
            );
        }

        /// A refusal after attaching carries the daemon's reason to the app, which
        /// must not mistake it for a dead daemon or a protocol fault.
        #[test]
        fn a_refusal_after_attaching_is_refused_with_the_reason() {
            let dir = tempfile::Builder::new().prefix("hs").tempdir().unwrap();
            let socket = dir.path().join("s.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            let daemon = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let (tag, _) = proto::read_frame(&mut stream).unwrap().unwrap();
                assert_eq!(tag, Tag::Hello);
                let (tag, _) = proto::read_frame(&mut stream).unwrap().unwrap();
                assert_eq!(tag, Tag::Open);
                proto::write_json(&mut stream, Tag::Attached, &attached(0, 0, false)).unwrap();
                proto::write_replay(&mut stream, b"").unwrap();
                let why = Refused {
                    message: "the terminal failed".into(),
                };
                proto::write_json(&mut stream, Tag::Refused, &why).unwrap();
            });
            let mut client = Client::open(&socket, &shell(), Duration::from_secs(5)).unwrap();
            daemon.join().unwrap();
            match client.next_event() {
                Err(ClientError::Refused(message)) => assert_eq!(message, "the terminal failed"),
                other => panic!("{other:?}"),
            }
        }

        /// Every request opens with this client's protocol, and a daemon of
        /// another one is reported as a mismatch naming both and the daemon's
        /// pid, never as a refusal, a dead daemon or a garbled frame.
        #[test]
        fn a_daemon_of_another_protocol_is_reported_as_a_mismatch_by_every_request() {
            let dir = tempfile::Builder::new().prefix("hs").tempdir().unwrap();
            let socket = dir.path().join("s.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            let daemon = thread::spawn(move || {
                let mut said = Vec::new();
                for _ in 0..3 {
                    let (mut stream, _) = listener.accept().unwrap();
                    let (tag, body) = proto::read_frame(&mut stream).unwrap().unwrap();
                    assert_eq!(tag, Tag::Hello);
                    said.push(proto::parse::<Hello>(tag, &body).unwrap().protocol);
                    let theirs = Mismatch {
                        protocol: PROTOCOL + 1,
                        pid: 4242,
                    };
                    proto::write_json(&mut stream, Tag::Mismatch, &theirs).unwrap();
                }
                said
            });
            let timeout = Duration::from_secs(5);
            let results = [
                Client::open(&socket, &shell(), timeout).map(drop),
                list(&socket, timeout).map(drop),
                dismiss(&socket, "s", Duration::ZERO, timeout).map(drop),
            ];
            assert_eq!(daemon.join().unwrap(), [PROTOCOL; 3]);
            for got in results {
                match got {
                    Err(ClientError::ProtocolMismatch {
                        daemon,
                        client,
                        pid,
                    }) => assert_eq!((daemon, client, pid), (PROTOCOL + 1, PROTOCOL, 4242)),
                    other => panic!("{other:?}"),
                }
            }
        }

        /// It fails when a daemon that cannot read the watch is not told apart
        /// from one that refuses for another reason: only the first is too old.
        #[test]
        fn a_watch_refused_as_an_unknown_frame_is_not_supported_and_any_other_refusal_stays() {
            let dir = tempfile::Builder::new().prefix("hs").tempdir().unwrap();
            let socket = dir.path().join("s.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            let old_words = format!(
                "the session daemon cannot read a frame on this connection: {}; any session keeps \
             running",
                ProtoError::UnknownTag(Tag::Watch as u8)
            );
            let answers = [old_words, "another user's client".to_owned()];
            let daemon = thread::spawn(move || {
                for message in answers {
                    let (mut stream, _) = listener.accept().unwrap();
                    let (hello, _) = proto::read_frame(&mut stream).unwrap().unwrap();
                    assert_eq!(hello, Tag::Hello);
                    let (asked, _) = proto::read_frame(&mut stream).unwrap().unwrap();
                    assert_eq!(asked, Tag::Watch);
                    proto::write_json(&mut stream, Tag::Refused, &Refused { message }).unwrap();
                }
            });
            let timeout = Duration::from_secs(5);
            match watch(&socket, timeout) {
                Err(ClientError::NotSupported(why)) => assert!(why.contains("tag 35"), "{why}"),
                Ok(_) => panic!("an old daemon was said to watch"),
                Err(e) => panic!("{e:?}"),
            }
            match watch(&socket, timeout) {
                Err(ClientError::Refused(why)) => assert_eq!(why, "another user's client"),
                Ok(_) => panic!("a refusing daemon was said to watch"),
                Err(e) => panic!("{e:?}"),
            }
            daemon.join().unwrap();
        }

        #[test]
        fn a_buffered_matching_announcement_survives_the_peer_closing() {
            for remaining in [Duration::from_secs(1), Duration::ZERO] {
                let dir = tempfile::tempdir().unwrap();
                let socket = dir.path().join("s.sock");
                let listener = UnixListener::bind(&socket).unwrap();
                let daemon = thread::spawn(move || {
                    let (mut stream, _) = listener.accept().unwrap();
                    for expected in [Tag::Hello, Tag::Watch] {
                        assert_eq!(proto::read_frame(&mut stream).unwrap().unwrap().0, expected);
                    }
                    proto::write_frame(&mut stream, Tag::Watching, &[]).unwrap();
                    let tab = Listed {
                        session: "desktop-2".into(),
                        ..Listed::default()
                    };
                    proto::write_json(&mut stream, Tag::Opened, &tab).unwrap();
                });
                let watching = watch(&socket, Duration::from_secs(5)).unwrap();
                daemon.join().unwrap();
                let result = watching.wait_for_session("desktop-2", Instant::now() + remaining);
                assert!(result.is_ok(), "remaining {remaining:?}: {result:?}");
            }
        }

        #[test]
        fn a_partial_announcement_cannot_outlive_the_session_wait() {
            let dir = tempfile::tempdir().unwrap();
            let socket = dir.path().join("s.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            let (release, held) = std::sync::mpsc::channel::<()>();
            let daemon = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                for expected in [Tag::Hello, Tag::Watch] {
                    assert_eq!(proto::read_frame(&mut stream).unwrap().unwrap().0, expected);
                }
                proto::write_frame(&mut stream, Tag::Watching, &[]).unwrap();
                io::Write::write_all(&mut stream, &[0]).unwrap();
                let _ = held.recv_timeout(Duration::from_secs(2));
            });
            let watch = watch(&socket, Duration::from_secs(5)).unwrap();
            let answer =
                watch.wait_for_session("desktop-2", Instant::now() + Duration::from_millis(100));
            drop(release);
            daemon.join().unwrap();
            assert!(
                matches!(answer, Err(ClientError::NoReply { .. })),
                "{answer:?}"
            );
        }

        /// A daemon that answers the greeting and closes before the request is
        /// written: the request meets a closed socket, and the answer already
        /// waiting is still what the caller is told.
        #[test]
        fn an_answer_that_closed_the_socket_before_the_request_is_still_reported() {
            let dir = tempfile::Builder::new().prefix("hs").tempdir().unwrap();
            let socket = dir.path().join("s.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            let (closed, gone) = std::sync::mpsc::channel();
            let daemon = thread::spawn(move || {
                let theirs = Mismatch {
                    protocol: PROTOCOL + 1,
                    pid: 4242,
                };
                let why = Refused {
                    message: "another user's client".into(),
                };
                let answers = [
                    (Tag::Mismatch, serde_json::to_vec(&theirs).unwrap()),
                    (Tag::Refused, serde_json::to_vec(&why).unwrap()),
                ];
                for (tag, body) in answers {
                    let (mut stream, _) = listener.accept().unwrap();
                    let (hello, _) = proto::read_frame(&mut stream).unwrap().unwrap();
                    assert_eq!(hello, Tag::Hello);
                    proto::write_frame(&mut stream, tag, &body).unwrap();
                    drop(stream);
                    closed.send(()).unwrap();
                }
            });
            let timeout = Duration::from_secs(5);
            let request = || {
                let mut conn = Conn::connect(&socket, timeout).unwrap();
                gone.recv_timeout(timeout).unwrap();
                conn.write_json(Tag::Open, &shell())
                    .and_then(|()| conn.frame())
                    .map(drop)
            };
            match request() {
                Err(ClientError::ProtocolMismatch {
                    daemon,
                    client,
                    pid,
                }) => assert_eq!((daemon, client, pid), (PROTOCOL + 1, PROTOCOL, 4242)),
                other => panic!("{other:?}"),
            }
            match request() {
                Err(ClientError::Refused(message)) => assert_eq!(message, "another user's client"),
                other => panic!("{other:?}"),
            }
            daemon.join().unwrap();
        }

        /// A moved client sends the rest of its input and closes its side on the
        /// old connection, attaches again from exactly its offset, and hands the
        /// caller what it missed as ordinary output; its next input goes out on
        /// the new connection.
        #[test]
        fn a_moving_session_is_followed_from_the_exact_offset_with_input_kept_in_order() {
            let dir = tempfile::Builder::new().prefix("hs").tempdir().unwrap();
            let socket = dir.path().join("s.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            let daemon = thread::spawn(move || {
                let (mut old, _) = listener.accept().unwrap();
                proto::read_frame(&mut old).unwrap().unwrap();
                proto::read_frame(&mut old).unwrap().unwrap();
                proto::write_json(&mut old, Tag::Attached, &attached(3, 3, false)).unwrap();
                proto::write_replay(&mut old, b"abc").unwrap();
                proto::write_frame(&mut old, Tag::Output, b"defg").unwrap();
                let (tag, typed) = proto::read_frame(&mut old).unwrap().unwrap();
                assert_eq!((tag, typed.as_slice()), (Tag::Input, &b"before"[..]));
                let moving = Moving {
                    offset: 7,
                    wait_ms: 5000,
                };
                proto::write_json(&mut old, Tag::Moving, &moving).unwrap();
                old.shutdown(Shutdown::Write).unwrap();
                // Nothing else arrives on the old connection before its end.
                assert_eq!(proto::read_frame(&mut old).unwrap(), None);
                let (mut new, _) = listener.accept().unwrap();
                let (tag, _) = proto::read_frame(&mut new).unwrap().unwrap();
                assert_eq!(tag, Tag::Hello);
                let (tag, body) = proto::read_frame(&mut new).unwrap().unwrap();
                assert_eq!(tag, Tag::Attach);
                let asked: AttachOnly = proto::parse(tag, &body).unwrap();
                assert_eq!(asked.from, Some(7), "the client's own count");
                proto::write_json(&mut new, Tag::Attached, &attached(2, 9, true)).unwrap();
                proto::write_replay(&mut new, b"hi").unwrap();
                proto::write_frame(&mut new, Tag::Output, b"jk").unwrap();
                let (tag, typed) = proto::read_frame(&mut new).unwrap().unwrap();
                assert_eq!((tag, typed.as_slice()), (Tag::Input, &b"after"[..]));
            });
            let client = Client::open(&socket, &shell(), Duration::from_secs(5)).unwrap();
            let Parts {
                mut reader,
                mut writer,
                replay,
                ..
            } = client.into_parts().unwrap();
            assert_eq!(replay, b"abc");
            assert_eq!(
                reader.next_event().unwrap(),
                Event::Output(b"defg".to_vec())
            );
            writer.send(b"before").unwrap();
            assert_eq!(reader.next_event().unwrap(), Event::Output(b"hi".to_vec()));
            assert_eq!(reader.next_event().unwrap(), Event::Output(b"jk".to_vec()));
            writer.send(b"after").unwrap();
            daemon.join().unwrap();
        }

        /// A session that ended during a move is told of its exit by the new
        /// daemon, which closes the connection straight after: the follow still
        /// lands, and the exit reaches the caller.
        #[test]
        fn a_session_that_ended_during_a_move_is_followed_to_its_exit() {
            let dir = tempfile::Builder::new().prefix("hs").tempdir().unwrap();
            let socket = dir.path().join("s.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            let exit = Exited {
                code: Some(5),
                signal: None,
            };
            let daemon = thread::spawn(move || {
                let (mut old, _) = listener.accept().unwrap();
                proto::read_frame(&mut old).unwrap().unwrap();
                proto::read_frame(&mut old).unwrap().unwrap();
                proto::write_json(&mut old, Tag::Attached, &attached(0, 0, false)).unwrap();
                proto::write_replay(&mut old, b"").unwrap();
                let moving = Moving {
                    offset: 0,
                    wait_ms: 5000,
                };
                proto::write_json(&mut old, Tag::Moving, &moving).unwrap();
                old.shutdown(Shutdown::Write).unwrap();
                assert_eq!(proto::read_frame(&mut old).unwrap(), None);
                let (mut new, _) = listener.accept().unwrap();
                proto::read_frame(&mut new).unwrap().unwrap();
                proto::read_frame(&mut new).unwrap().unwrap();
                proto::write_json(&mut new, Tag::Attached, &attached(0, 0, true)).unwrap();
                proto::write_replay(&mut new, b"").unwrap();
                proto::write_json(&mut new, Tag::Exit, &exit).unwrap();
            });
            let client = Client::open(&socket, &shell(), Duration::from_secs(5)).unwrap();
            let mut reader = client.into_parts().unwrap().reader;
            let heard = reader.next_event();
            daemon.join().unwrap();
            assert_eq!(heard.unwrap(), Event::Exit(exit));
        }

        /// Seen with the service paused (SIGSTOP): an input timed out part way
        /// through its frame, the next frames went out after the torn one, and
        /// once the service resumed it read them from the torn frame's middle, so
        /// nothing typed ever reached the shell again and the pane never said so.
        /// A write that fails ends the connection: no later input goes out, and
        /// the reading half hears the end, so the terminal is said to be lost.
        #[test]
        fn an_input_cut_part_way_ends_the_connection_and_nothing_follows_it() {
            let dir = tempfile::Builder::new().prefix("hs").tempdir().unwrap();
            let socket = dir.path().join("s.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            let (resume, paused) = std::sync::mpsc::channel::<()>();
            let daemon = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                proto::read_frame(&mut stream).unwrap().unwrap();
                proto::read_frame(&mut stream).unwrap().unwrap();
                proto::write_json(&mut stream, Tag::Attached, &attached(0, 0, false)).unwrap();
                proto::write_replay(&mut stream, b"").unwrap();
                // Paused: reads nothing until told, as a stopped process.
                paused.recv().unwrap();
                let mut frames = Vec::new();
                // To the connection's end, or the first frame it cannot read.
                while let Ok(Some((tag, body))) = proto::read_frame(&mut stream) {
                    frames.push((tag, body.len()));
                }
                frames
            });
            let client = Client::open(&socket, &shell(), Duration::from_millis(300)).unwrap();
            let Parts {
                mut reader,
                mut writer,
                ..
            } = client.into_parts().unwrap();
            let (told, hear) = std::sync::mpsc::channel();
            let reading = thread::spawn(move || told.send(reader.next_event()).unwrap());
            // More than any socket buffer holds, so the write stops part way.
            let flood = vec![b'x'; 8 << 20];
            let cut = writer.send(&flood);
            let after = writer.send(b"after");
            let heard = hear.recv_timeout(Duration::from_secs(5));
            // Bounded either way: a reading half still waiting is let go here.
            writer.disconnect().unwrap();
            resume.send(()).unwrap();
            let frames = daemon.join().unwrap();
            reading.join().unwrap();
            let heard = heard.map_err(|e| format!("the reading half heard nothing: {e}"));
            assert!(
                matches!(cut, Err(ClientError::NoReply { .. }))
                    && after.is_err()
                    && heard.as_ref().is_ok_and(Result::is_err)
                    && !frames.iter().any(|(_, len)| *len == b"after".len()),
                "cut {cut:?}\nafter {after:?}\nheard {heard:?}\nframes {frames:?}"
            );
        }

        /// A new daemon that no longer holds the client's offset cannot resume
        /// it exactly; the client says so rather than show a screen with a hole
        /// or a repeat in it.
        #[test]
        fn a_move_that_cannot_resume_exactly_fails_loudly_and_input_fails_with_it() {
            let dir = tempfile::Builder::new().prefix("hs").tempdir().unwrap();
            let socket = dir.path().join("s.sock");
            let listener = UnixListener::bind(&socket).unwrap();
            let daemon = thread::spawn(move || {
                let (mut old, _) = listener.accept().unwrap();
                proto::read_frame(&mut old).unwrap().unwrap();
                proto::read_frame(&mut old).unwrap().unwrap();
                proto::write_json(&mut old, Tag::Attached, &attached(0, 0, false)).unwrap();
                proto::write_replay(&mut old, b"").unwrap();
                let moving = Moving {
                    offset: 0,
                    wait_ms: 5000,
                };
                proto::write_json(&mut old, Tag::Moving, &moving).unwrap();
                old.shutdown(Shutdown::Write).unwrap();
                let (mut new, _) = listener.accept().unwrap();
                proto::read_frame(&mut new).unwrap().unwrap();
                proto::read_frame(&mut new).unwrap().unwrap();
                proto::write_json(&mut new, Tag::Attached, &attached(1, 50, false)).unwrap();
                proto::write_replay(&mut new, b"z").unwrap();
            });
            let client = Client::open(&socket, &shell(), Duration::from_secs(5)).unwrap();
            let Parts {
                mut reader,
                mut writer,
                ..
            } = client.into_parts().unwrap();
            match reader.next_event() {
                Err(ClientError::MoveFailed(why)) => assert!(why.contains("byte 0"), "{why}"),
                other => panic!("{other:?}"),
            }
            assert!(matches!(writer.send(b"x"), Err(ClientError::MoveFailed(_))));
            daemon.join().unwrap();
        }

        /// A write cut on the old connection marks only that connection: once a
        /// move lands, input goes out on the new one.
        #[test]
        fn a_write_cut_before_a_move_does_not_break_the_line_after_it() {
            let (_dir, socket, cut, daemon) = moves_after_a_cut(|mut new| {
                let (tag, typed) = proto::read_frame(&mut new).unwrap().unwrap();
                assert_eq!((tag, typed.as_slice()), (Tag::Input, &b"after"[..]));
            });
            let (_reader, mut writer, _) = cut_then_followed(&socket, &cut, Duration::from_secs(5));
            let after = writer.send(b"after");
            assert!(after.is_ok(), "input after the move: {after:?}");
            daemon.join().unwrap();
        }

        /// A stall wait armed by a cut on the old connection, and ending after a
        /// move landed, never ends the connection the move put in place.
        #[test]
        fn a_stall_wait_armed_before_a_move_never_ends_the_new_connection() {
            // Long enough that only a hung runner has the wait end before the
            // move lands; the move landing is awaited, never slept for.
            let wait = Duration::from_secs(3);
            let (late, send_late) = std::sync::mpsc::channel::<()>();
            let (_dir, socket, cut, daemon) = moves_after_a_cut(move |mut new| {
                send_late.recv().unwrap();
                // A connection ended meanwhile fails this write; the reading
                // half then says what it heard.
                let _ = proto::write_frame(&mut new, Tag::Output, b"late");
            });
            let (mut reader, _writer, armed) = cut_then_followed(&socket, &cut, wait);
            // The move has landed; the stall wait has ended once this passes.
            let ended = armed + wait + Duration::from_millis(500);
            thread::sleep(ended.saturating_duration_since(Instant::now()));
            late.send(()).unwrap();
            let heard = reader.next_event();
            daemon.join().unwrap();
            assert_eq!(heard.unwrap(), Event::Output(b"late".to_vec()));
        }
    }
}
