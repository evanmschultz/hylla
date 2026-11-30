//! The heavy queue's socket protocol and the thin client that speaks it.
//!
//! One JSON object per line each way. The client's first line is a hello naming the protocol
//! version, and a mismatch is refused: a reinstall while the service runs pairs a new client with
//! an old service. A line over [`MAX_LINE`] is refused, and the service waits at most
//! [`HANDSHAKE`] for each line it reads.
//!
//! Every request says who asks ([`Requester`]). A lane names its own checkout, and the service
//! proves that the checkout is a worktree git lists for this repository: that folder's name is the
//! lane, and its runs build only into its own build folder. A submit names only its checkout. An
//! operator presents its credential, and the service asks its trusted issuer who that is; the
//! operator ops carry only a credential, and the holder they name must be the credential's own.

use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::identity::Credential;
use super::outbox::{Delivery, EventId, Record};
use super::store::{Meta, RunId, State};

/// The protocol version a hello names.
pub const VERSION: u32 = 6;
/// The longest line either side accepts, newline excluded.
pub const MAX_LINE: usize = 64 * 1024;
/// How long the service waits for each line a client sends.
pub const HANDSHAKE: Duration = Duration::from_secs(5);
/// How often a waiting client hears why its queued run has not started.
pub const STATUS_EVERY: Duration = Duration::from_secs(30);
/// What a requester hears of a run whose slot is kept past its end. Why it is kept, which slot and
/// which lock line stay with the operator's console and audit log.
pub const CAPACITY_HELD: &str = "capacity held; operator check needed";

/// The client's exit codes besides a run's own. A program may return any of these itself, so the
/// last stderr line ([`end_line`]) is the authoritative result.
pub mod exit {
    /// The service gave an error reply.
    pub const ERROR: i32 = 1;
    /// A usage error in the client's own arguments.
    pub const USAGE: i32 = 64;
    /// No service, or the service went away before the end.
    pub const NO_SERVICE: i32 = 69;
    /// The run ended without an exit code of its own: lost, cancelled, or never started.
    pub const NO_CODE: i32 = 70;
    /// A result asked for while the run is still queued or running.
    pub const NOT_FINISHED: i32 = 75;
    /// The request was denied.
    pub const DENIED: i32 = 77;
    /// A wait ran out of time.
    pub const TIMEOUT: i32 = 124;
}

/// A client's first line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hello {
    pub hello: u32,
}

/// Who asks: a lane by its own checkout, or an operator by its credential.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Requester {
    Credential(Credential),
    /// The absolute path of the lane's own worktree.
    Checkout(PathBuf),
}

/// One request after the hello.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Op {
    /// A lane's run in `checkout`, which is the whole identity of the request: its folder name is
    /// the run's holder.
    Submit {
        key: String,
        checkout: PathBuf,
        argv: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
    /// Starts the operator job `job` the operator's config declares, as the requester `holder`
    /// names, which must be the credential's own. Nothing else comes from the request: the
    /// job's folder, argv and environment are the config's ([`super::operator_job`]). The reply
    /// is a submit's, and wait, result, list and notices then work as for any run.
    SubmitJob {
        credential: Credential,
        holder: String,
        job: String,
        key: String,
    },
    /// Blocks until the run ends, or until `timeout_secs` passes. Only for the session that
    /// submitted the run.
    Wait {
        from: Requester,
        id: RunId,
        #[serde(default)]
        timeout_secs: Option<u64>,
    },
    /// Only for the session that submitted the run.
    #[serde(rename = "result")]
    RunResult { from: Requester, id: RunId },
    /// Ends the run cancelled while it is still queued: it holds no slot and has no process, so
    /// nothing is signalled. Only for the session that submitted the run, and never for an
    /// operator job. The reply is the run's end, as a wait hears it; a run in any other state is
    /// denied, and the same cancel again answers the same end.
    Cancel { from: Requester, id: RunId },
    /// The requester's own runs, and only a count of every other session's.
    List { from: Requester },
    /// Stops the requester's own running run, as an operator's `stop-run` does: the runner sends
    /// its group one SIGTERM under its own identity checks, and one SIGKILL after its grace, and
    /// once its leader was reaped each process of the run a proven link ties to it gets its own,
    /// each checked right before the send. Only for the session that submitted the run, and never
    /// for an operator job; a queued run is cancelled instead ([`Op::Cancel`]). The reply is
    /// [`Reply::Acted`] for a stop asked or already asked, a denial otherwise. A service older
    /// than this op answers `Reply::Error` with "not a request: unknown variant ..." at once, and
    /// nothing changes.
    Stop { from: Requester, id: RunId },
    /// The requester's open warnings: each of its live runs that runs past the config's
    /// `run_warn_secs`, or whose processes keep its slot past `leftover_warn_secs` after its main
    /// program ended, as one line each. It marks nothing and claims no notice. A service older than
    /// this op answers `Reply::Error` with its parse refusal.
    Warnings { from: Requester },
    /// An operator's act on run `id`: the same command the service's console has, through the
    /// same checks, with `reason` in place of typing the run id twice. Only a holder in the
    /// config's `[operators]` may ask, for any run of any holder; every other requester hears one
    /// fixed denial that names no run or job. The reply is [`Reply::Acted`] for an act that
    /// changed something or found it already done, and a denial for a refusal, each with the
    /// console's own line. A service older than this op refuses it as a request it cannot parse,
    /// and a service older than an action answers that action the same way: its request does not
    /// parse, so the reply is `Reply::Error` with "not a request: unknown variant ...", at once,
    /// and nothing changes.
    OperatorAct {
        credential: Credential,
        /// Must be the credential's own holder, and an operator.
        holder: String,
        action: OperatorAction,
        id: RunId,
        /// Why the operator acts: 1 to 500 bytes, not blank, no control character.
        reason: String,
        /// The process of run `id` that [`OperatorAction::StopPidAttest`] stops, with the start
        /// the views showed it with; no other action takes it. Absent from every other act, so an
        /// older service still parses those.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pid: Option<PidStart>,
    },
    /// The pending, claimed or uncertain notices of the runs the requester submitted, as they
    /// stand. A look marks nothing.
    Notices { from: Requester },
    /// Hands the pending ones of those notices to the session's client to write. Each is claimed
    /// and never handed out again; the records show the claim. A claimed notice is settled only by
    /// the client's ack with the board entry's id, or its report that the write is uncertain.
    NoticesClaim { from: Requester },
    /// The submitting session's client wrote the notice to the board as entry `item`.
    NoticeAck {
        from: Requester,
        event: EventId,
        item: String,
    },
    /// The submitting session's client cannot tell whether its write of the notice landed.
    NoticeUncertain {
        from: Requester,
        event: EventId,
        reason: String,
    },
}

/// One reply line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reply", rename_all = "kebab-case")]
pub enum Reply {
    Hello {
        hello: u32,
    },
    /// The hello was refused; the connection closes.
    Refused {
        reason: String,
    },
    /// Queued now, or the same session, holder, key and request came before (`dedup`).
    Submitted {
        id: RunId,
        state: State,
        dedup: bool,
    },
    Denied {
        reason: String,
    },
    /// A waiting client's progress line while its run has not ended.
    Waiting {
        id: RunId,
        state: State,
        hold: Option<String>,
    },
    End {
        id: RunId,
        state: State,
        code: Option<i32>,
        reason: Option<String>,
        /// [`CAPACITY_HELD`] while the run's slot is kept past its end.
        #[serde(default)]
        held: Option<String>,
    },
    Timeout {
        id: RunId,
        state: State,
    },
    NotFinished {
        id: RunId,
        state: State,
    },
    /// A finished run, as its requester may see it.
    #[serde(rename = "result")]
    RunResult {
        run: Box<RunRow>,
    },
    List {
        view: Box<ListView>,
    },
    Notices {
        records: Vec<Record>,
    },
    /// The requester's open warnings, one line each ([`Op::Warnings`]).
    Warnings {
        lines: Vec<String>,
    },
    NoticeSettled {
        event: EventId,
        delivery: Delivery,
    },
    /// An operator's act changed something, or found it already done; `text` is the console's
    /// line for it.
    Acted {
        id: RunId,
        text: String,
    },
    Error {
        message: String,
    },
}

/// What an operator's act ([`Op::OperatorAct`]) does. Each is the service's console command of
/// the same name, through the same checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OperatorAction {
    /// Cancels an operator job that waits to start, or lifts its kept hold on its evidence.
    ClearJob,
    /// The attested form of `clear-job`: lifts the hold on the operator's word.
    ClearJobAttest,
    /// Ends a queued ordinary run of any holder cancelled; it has no process.
    CancelRun,
    /// Frees an ended run's kept slot on its recorded proof.
    Reconcile,
    /// The attested form of `reconcile`: for a run a restart found live, or an ended run whose kept
    /// slot no recorded proof covers.
    ReconcileAttest,
    /// Sends the running operator job's group the service's one SIGTERM, then one SIGKILL after
    /// its grace if the job's program is still the service's own unreaped child.
    StopJob,
    /// Asks the runner to end a running ordinary run; the runner sends its group one SIGTERM
    /// under its own identity checks, then one SIGKILL after its grace if the run is still the
    /// service's own unreaped child.
    StopRun,
    /// The attested stop of an operator job's run a restart found live: one SIGTERM to its
    /// recorded group on the operator's word, sent only while its leader's pid still has its
    /// recorded start time, once per run while this service runs, and never a SIGKILL.
    StopJobAttest,
    /// The attested stop of an ordinary run a restart found live, on the same terms as
    /// `stop-job-attest`.
    StopRunAttest,
    /// The attested stop of one process of a live `playwright`, `knip` or `vitest` run that the
    /// run's token alone found, so no stop of the run signals it: its owner reads it again and
    /// sends it one SIGTERM only while it still has the start it was shown with, belongs to this
    /// user, started at or after the run's leader and still carries the run's token. Never a
    /// SIGKILL. It names the process in [`Op::OperatorAct::pid`].
    StopPidAttest,
}

/// A process as a view showed it: its pid and its start, in microseconds since the epoch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PidStart {
    pub pid: i32,
    pub start_us: u64,
}

impl OperatorAction {
    /// Every action, in the order the client's usage names them.
    pub const ALL: [OperatorAction; 10] = [
        Self::ClearJob,
        Self::ClearJobAttest,
        Self::CancelRun,
        Self::Reconcile,
        Self::ReconcileAttest,
        Self::StopJob,
        Self::StopRun,
        Self::StopJobAttest,
        Self::StopRunAttest,
        Self::StopPidAttest,
    ];

    /// The word the client takes, the audit writes and a notice names.
    pub fn word(self) -> &'static str {
        match self {
            Self::ClearJob => "clear-job",
            Self::ClearJobAttest => "clear-job-attest",
            Self::CancelRun => "cancel-run",
            Self::Reconcile => "reconcile",
            Self::ReconcileAttest => "reconcile-attest",
            Self::StopJob => "stop-job",
            Self::StopRun => "stop-run",
            Self::StopJobAttest => "stop-job-attest",
            Self::StopRunAttest => "stop-run-attest",
            Self::StopPidAttest => "stop-pid-attest",
        }
    }

    /// The action `word` names, if one does.
    pub fn from_word(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|action| action.word() == word)
    }
}

/// The queue as one session sees it: its own runs as rows, every other session's as counts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListView {
    /// Why the queue's head has not started, or why no capacity is free now. It may also carry the
    /// fixed note [`super::lock_slots::GATE_PAST_LIMIT`], alone or after a hold, which holds
    /// nothing: a reader compares against it before treating the field as held.
    pub hold: Option<String>,
    /// Clients blocked in a wait.
    pub waiters: usize,
    pub running: Vec<RunRow>,
    /// In FIFO order.
    pub queued: Vec<RunRow>,
    /// Runs a restart found live whose slot lock is not yet free.
    pub lost: Vec<RunRow>,
    /// Ended runs whose slot is kept because nothing affirmed that their work is gone; each
    /// row says why.
    #[serde(default)]
    pub held: Vec<RunRow>,
    /// The latest finished runs of the asking session, newest first.
    pub finished: Vec<RunRow>,
    /// How many runs of other sessions each row holds.
    #[serde(default)]
    pub others: OtherRuns,
    /// How many notices files the outbox set apart because it cannot read or write them; what they
    /// owe waits on disk. Only a count: a file's name carries its run's number, which may be
    /// another session's. The audit log names each file.
    #[serde(default)]
    pub broken_notices: usize,
    /// Why the scheduler is not running, when it is not: no run starts and every submit is
    /// denied. Absent while it runs.
    #[serde(default)]
    pub scheduler: Option<String>,
}

/// Counts of other sessions' runs, one per row of a [`ListView`]. A count names no run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtherRuns {
    pub running: usize,
    pub queued: usize,
    pub lost: usize,
    pub held: usize,
    pub finished: usize,
}

/// One of the asking session's own runs, as its requester may see it: the run's number, the
/// holder and key of its own request, its state and age, its exit code, the reason the service
/// shows for it, and [`CAPACITY_HELD`] while its slot is kept. A row names no slot, lock line, path
/// or other holder's text: those stay with the operator's console and audit log. It names a pid
/// only in one place: the reason of a lane's own running row names each process of that run that
/// still keeps its slot after its main program ended, with its program and age, since the lane
/// may stop the run. The list rows and the result reply both carry it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunRow {
    pub id: RunId,
    pub holder: String,
    pub key: String,
    pub state: State,
    pub age_secs: u64,
    pub code: Option<i32>,
    pub reason: Option<String>,
    /// [`CAPACITY_HELD`] while the run's slot is kept past its end.
    #[serde(default)]
    pub held: Option<String>,
}

impl RunRow {
    /// `meta`'s row, for the session that submitted the run, with `reason` as its reason: the
    /// service decides what of a stored reason a requester may read, so the row never copies it.
    pub fn of(meta: &Meta, reason: Option<String>, now: u64) -> Self {
        Self {
            id: meta.id,
            holder: meta.holder.clone(),
            key: meta.key.clone(),
            state: meta.state,
            age_secs: now.saturating_sub(meta.started_at.unwrap_or(meta.submitted_at)),
            code: meta.code,
            reason,
            held: capacity_held(meta),
        }
    }
}

/// [`CAPACITY_HELD`] while `meta`'s slot is kept past its end; why it is kept stays with the
/// operator.
pub fn capacity_held(meta: &Meta) -> Option<String> {
    (meta.held.is_some() && meta.lock_open()).then(|| CAPACITY_HELD.to_string())
}

/// Reads one line of at most [`MAX_LINE`] bytes. `None` at a clean end of stream; an error for
/// a line too long, a line cut off by the end, or bytes that are not UTF-8.
pub fn read_line<R: BufRead>(reader: &mut R) -> io::Result<Option<String>> {
    let mut buf = Vec::new();
    let read = reader
        .by_ref()
        .take(MAX_LINE as u64 + 1)
        .read_until(b'\n', &mut buf)?;
    if read == 0 {
        return Ok(None);
    }
    if buf.last() == Some(&b'\n') {
        buf.pop();
    } else if buf.len() > MAX_LINE {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "a line is over 64 KiB",
        ));
    } else {
        return Err(io::Error::new(
            ErrorKind::UnexpectedEof,
            "the stream ended inside a line",
        ));
    }
    String::from_utf8(buf)
        .map(Some)
        .map_err(|_| io::Error::new(ErrorKind::InvalidData, "a line is not UTF-8"))
}

/// Writes `value` as one JSON line and flushes it.
pub fn write_line<W: Write, T: Serialize>(writer: &mut W, value: &T) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    bytes.push(b'\n');
    writer.write_all(&bytes)?;
    writer.flush()
}

pub fn parse<T: DeserializeOwned>(line: &str) -> Result<T, String> {
    serde_json::from_str(line).map_err(|e| e.to_string())
}

/// The exit code a client returns for a reply. A run's own code for an ok or failed run that has
/// one; see [`exit`] for the rest.
pub fn exit_code(reply: &Reply) -> i32 {
    match reply {
        Reply::End { state, code, .. } => run_exit(*state, *code),
        Reply::RunResult { run } if run.state.is_finished() => run_exit(run.state, run.code),
        Reply::RunResult { .. } | Reply::NotFinished { .. } => exit::NOT_FINISHED,
        Reply::Denied { .. } => exit::DENIED,
        Reply::Timeout { .. } => exit::TIMEOUT,
        Reply::Refused { .. } => exit::NO_SERVICE,
        Reply::Error { .. } => exit::ERROR,
        _ => 0,
    }
}

/// A failed run's code passes through only when a process exit can carry it and it reads as a
/// failure; any other code would let a failed run look ok.
fn run_exit(state: State, code: Option<i32>) -> i32 {
    match (state, code) {
        (State::Ok, Some(0)) => 0,
        (State::Failed, Some(code)) if (1..=255).contains(&code) => code,
        _ => exit::NO_CODE,
    }
}

/// The authoritative last stderr line of a finished run.
pub fn end_line(id: RunId, state: State, exit: i32) -> String {
    format!("heavy: {id} {state} exit {exit}")
}

#[derive(Debug)]
pub enum ClientError {
    /// Nothing listens on the socket.
    NoService(io::Error),
    /// The service closed the connection before its reply.
    Gone,
    /// The service refused the hello.
    Refused(String),
    /// A reply the client cannot read.
    Protocol(String),
}

impl ClientError {
    pub fn exit_code(&self) -> i32 {
        match self {
            ClientError::NoService(_) | ClientError::Gone | ClientError::Refused(_) => {
                exit::NO_SERVICE
            }
            ClientError::Protocol(_) => exit::ERROR,
        }
    }
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClientError::NoService(e) => write!(f, "no service: {e}"),
            ClientError::Gone => f.write_str("service gone"),
            ClientError::Refused(reason) => write!(f, "refused: {reason}"),
            ClientError::Protocol(why) => write!(f, "unreadable reply: {why}"),
        }
    }
}

impl std::error::Error for ClientError {}

/// One connection to the service, past its hello.
pub struct Client {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
}

impl Client {
    /// Connects to `socket` and exchanges the hello.
    pub fn connect(socket: &Path) -> Result<Self, ClientError> {
        let stream = UnixStream::connect(socket).map_err(ClientError::NoService)?;
        Self::over(stream)
    }

    /// Exchanges the hello over `stream`, a connection to the service already made, such as one
    /// end of a socket pair whose other end a private service serves.
    pub fn over(stream: UnixStream) -> Result<Self, ClientError> {
        let writer = stream.try_clone().map_err(ClientError::NoService)?;
        stream
            .set_read_timeout(Some(HANDSHAKE))
            .map_err(ClientError::NoService)?;
        let mut client = Self {
            reader: BufReader::new(stream),
            writer,
        };
        client.send(&Hello { hello: VERSION })?;
        let reply = client.recv()?;
        // A wait blocks for as long as its run takes; the service wakes it.
        client
            .reader
            .get_ref()
            .set_read_timeout(None)
            .map_err(ClientError::NoService)?;
        match reply {
            Reply::Hello { hello } if hello == VERSION => Ok(client),
            Reply::Refused { reason } => Err(ClientError::Refused(reason)),
            other => Err(ClientError::Protocol(format!(
                "expected a hello, got {other:?}"
            ))),
        }
    }

    /// Bounds each read of a reply, for a caller that must not block on a stuck service; `None`,
    /// the default after the hello, waits as long as a run takes. A read past the bound fails as
    /// [`ClientError::Gone`].
    pub fn set_read_timeout(&self, limit: Option<Duration>) -> io::Result<()> {
        self.reader.get_ref().set_read_timeout(limit)
    }

    fn send<T: Serialize>(&mut self, value: &T) -> Result<(), ClientError> {
        write_line(&mut self.writer, value).map_err(|_| ClientError::Gone)
    }

    fn recv(&mut self) -> Result<Reply, ClientError> {
        match read_line(&mut self.reader) {
            Ok(Some(line)) => parse(&line).map_err(ClientError::Protocol),
            Ok(None) => Err(ClientError::Gone),
            Err(e) if e.kind() == ErrorKind::InvalidData => {
                Err(ClientError::Protocol(e.to_string()))
            }
            Err(_) => Err(ClientError::Gone),
        }
    }

    /// Sends one request and reads its one reply. A wait goes through [`Client::wait`].
    pub fn call(&mut self, op: &Op) -> Result<Reply, ClientError> {
        self.send(op)?;
        self.recv()
    }

    /// Blocks until run `id` ends or `timeout_secs` passes, handing each progress line to
    /// `progress`. Returns the end, timeout or error reply. The service wakes the client; the
    /// client never polls.
    pub fn wait(
        &mut self,
        from: &Requester,
        id: RunId,
        timeout_secs: Option<u64>,
        mut progress: impl FnMut(&Reply),
    ) -> Result<Reply, ClientError> {
        self.send(&Op::Wait {
            from: from.clone(),
            id,
            timeout_secs,
        })?;
        loop {
            let reply = self.recv()?;
            match reply {
                Reply::Waiting { .. } => progress(&reply),
                other => return Ok(other),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn end(state: State, code: Option<i32>) -> Reply {
        Reply::End {
            id: RunId(1),
            state,
            code,
            reason: None,
            held: None,
        }
    }

    #[test]
    fn a_failed_run_never_exits_zero() {
        assert_eq!(exit_code(&end(State::Ok, Some(0))), 0);
        assert_eq!(exit_code(&end(State::Failed, Some(3))), 3);
        assert_eq!(exit_code(&end(State::Failed, Some(255))), 255);
        for code in [0, -1, -9, 256, i32::MIN, i32::MAX] {
            assert_eq!(
                exit_code(&end(State::Failed, Some(code))),
                exit::NO_CODE,
                "{code}"
            );
        }
        assert_eq!(exit_code(&end(State::Failed, None)), exit::NO_CODE);
        assert_eq!(exit_code(&end(State::Lost, None)), exit::NO_CODE);
    }

    #[test]
    fn client_errors_map_to_their_exit_codes() {
        let gone = io::Error::from(ErrorKind::NotFound);
        assert_eq!(ClientError::NoService(gone).exit_code(), exit::NO_SERVICE);
        assert_eq!(ClientError::Gone.exit_code(), exit::NO_SERVICE);
        assert_eq!(
            ClientError::Refused("old".into()).exit_code(),
            exit::NO_SERVICE
        );
        assert_eq!(ClientError::Protocol("bad".into()).exit_code(), exit::ERROR);
        assert_eq!(
            exit_code(&Reply::Timeout {
                id: RunId(1),
                state: State::Running
            }),
            exit::TIMEOUT
        );
    }

    #[test]
    fn a_line_over_the_cap_is_refused() {
        let mut long = vec![b'a'; MAX_LINE + 1];
        long.push(b'\n');
        let err = read_line(&mut &long[..]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidData);
    }

    #[test]
    fn a_line_at_the_cap_is_read() {
        let mut line = vec![b'a'; MAX_LINE];
        line.push(b'\n');
        assert_eq!(read_line(&mut &line[..]).unwrap().unwrap().len(), MAX_LINE);
    }

    #[test]
    fn a_cut_line_is_not_a_line() {
        let err = read_line(&mut &b"{\"hello\":1"[..]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::UnexpectedEof);
    }

    #[test]
    fn ops_round_trip() {
        let op = Op::Wait {
            from: Requester::Credential(Credential::new("opaque")),
            id: RunId(4),
            timeout_secs: None,
        };
        let line = serde_json::to_string(&op).unwrap();
        assert_eq!(parse::<Op>(&line).unwrap(), op);
        assert!(
            !format!("{op:?}").contains("opaque"),
            "a debug line shows no credential"
        );
        assert_eq!(
            parse::<Op>(r#"{"op":"list","from":{"credential":"opaque"}}"#).unwrap(),
            Op::List {
                from: Requester::Credential(Credential::new("opaque"))
            }
        );
        assert_eq!(
            parse::<Op>(r#"{"op":"list","from":{"checkout":"/lanes/wt-ada"}}"#).unwrap(),
            Op::List {
                from: Requester::Checkout("/lanes/wt-ada".into())
            }
        );
        assert!(
            parse::<Op>(r#"{"op":"list"}"#).is_err(),
            "a list needs a requester"
        );
        assert!(
            parse::<Op>(r#"{"op":"list","from":{"checkout":"/a","credential":"x"}}"#).is_err(),
            "a requester is one of the two"
        );
        let cancel = r#"{"op":"cancel","from":{"checkout":"/lanes/wt-ada"},"id":3}"#;
        assert_eq!(
            parse::<Op>(cancel).unwrap(),
            Op::Cancel {
                from: Requester::Checkout("/lanes/wt-ada".into()),
                id: RunId(3),
            }
        );
        let extra = r#"{"op":"cancel","from":{"checkout":"/lanes/wt-ada"},"holder":"ada","id":3}"#;
        assert!(parse::<Op>(extra).is_err(), "a cancel takes no other field");
        let submit = r#"{"op":"submit","key":"k","checkout":"/lanes/wt-ada","argv":["cargo"]}"#;
        assert!(
            parse::<Op>(submit).is_ok(),
            "a submit names only its checkout"
        );
        for field in [r#""credential":"opaque""#, r#""holder":"ada""#] {
            let named = submit.replace(r#""key":"k""#, &format!(r#""key":"k",{field}"#));
            assert!(parse::<Op>(&named).is_err(), "a submit takes no {field}");
        }
        // The operator ops take a credential only, so a lane cannot even ask for one.
        for op in [
            r#"{"op":"submit-job","from":{"checkout":"/lanes/wt-ada"},"holder":"orch","job":"gate","key":"k"}"#,
            r#"{"op":"operator-act","from":{"checkout":"/lanes/wt-ada"},"holder":"orch","action":"stop-run","id":7,"reason":"hung"}"#,
        ] {
            assert!(parse::<Op>(op).is_err(), "{op}");
        }
    }

    #[test]
    fn an_operator_act_round_trips_and_takes_no_other_field() {
        let act = r#"{"op":"operator-act","credential":"opaque","holder":"orch","action":"stop-run","id":7,"reason":"hung"}"#;
        assert_eq!(
            parse::<Op>(act).unwrap(),
            Op::OperatorAct {
                credential: Credential::new("opaque"),
                holder: "orch".into(),
                action: OperatorAction::StopRun,
                id: RunId(7),
                reason: "hung".into(),
                pid: None,
            }
        );
        assert!(
            !serde_json::to_string(&parse::<Op>(act).unwrap())
                .unwrap()
                .contains("pid"),
            "an act with no pid sends none, so an older service still parses it"
        );
        let extra = act.replace(r#""reason":"hung""#, r#""reason":"hung","force":true"#);
        assert!(parse::<Op>(&extra).is_err(), "an act takes no other field");
        let unknown = act.replace("stop-run", "kill-run");
        assert!(parse::<Op>(&unknown).is_err(), "no other action exists");
        for action in OperatorAction::ALL {
            assert_eq!(OperatorAction::from_word(action.word()), Some(action));
            let line = serde_json::to_string(&action).unwrap();
            assert_eq!(line, format!("{:?}", action.word()));
        }
        assert_eq!(
            exit_code(&Reply::Acted {
                id: RunId(7),
                text: "r7: done".into()
            }),
            0
        );
    }

    #[test]
    fn the_older_actions_keep_their_words_and_order_and_the_attested_stops_come_after() {
        let older = [
            "clear-job",
            "clear-job-attest",
            "cancel-run",
            "reconcile",
            "reconcile-attest",
            "stop-job",
            "stop-run",
        ];
        let words: Vec<&str> = OperatorAction::ALL.iter().map(|a| a.word()).collect();
        assert_eq!(words[..older.len()], older);
        assert_eq!(
            words[older.len()..],
            ["stop-job-attest", "stop-run-attest", "stop-pid-attest"]
        );
        let pid = r#"{"op":"operator-act","credential":"opaque","holder":"orch","action":"stop-pid-attest","id":7,"reason":"left","pid":{"pid":4130,"start_us":12}}"#;
        match parse::<Op>(pid).unwrap() {
            Op::OperatorAct {
                action,
                pid: Some(named),
                ..
            } => {
                assert_eq!(action, OperatorAction::StopPidAttest);
                assert_eq!(
                    named,
                    PidStart {
                        pid: 4130,
                        start_us: 12
                    }
                );
            }
            other => panic!("not an act with a pid: {other:?}"),
        }
        let act = r#"{"op":"operator-act","credential":"opaque","holder":"orch","action":"stop-run-attest","id":7,"reason":"left"}"#;
        match parse::<Op>(act).unwrap() {
            Op::OperatorAct { action, .. } => assert_eq!(action, OperatorAction::StopRunAttest),
            other => panic!("not an act: {other:?}"),
        }
        // An action a service does not know fails the request's parse, as these two do on a
        // service older than them, so it answers its parse error at once.
        let unknown = act.replace("stop-run-attest", "stop-group-attest");
        let err = parse::<Op>(&unknown).unwrap_err();
        assert!(err.contains("unknown variant"), "{err}");
    }

    #[test]
    fn a_lanes_stop_and_warnings_round_trip_and_take_no_other_field() {
        let stop = r#"{"op":"stop","from":{"checkout":"/lanes/wt-ada"},"id":3}"#;
        assert_eq!(
            parse::<Op>(stop).unwrap(),
            Op::Stop {
                from: Requester::Checkout("/lanes/wt-ada".into()),
                id: RunId(3),
            }
        );
        let extra = stop.replace(r#""id":3"#, r#""id":3,"pid":5"#);
        assert!(parse::<Op>(&extra).is_err(), "a stop takes no other field");
        let warnings = r#"{"op":"warnings","from":{"checkout":"/lanes/wt-ada"}}"#;
        assert_eq!(
            parse::<Op>(warnings).unwrap(),
            Op::Warnings {
                from: Requester::Checkout("/lanes/wt-ada".into()),
            }
        );
        let reply = Reply::Warnings {
            lines: vec!["r3 still runs".into()],
        };
        let line = serde_json::to_string(&reply).unwrap();
        assert_eq!(parse::<Reply>(&line).unwrap(), reply);
        assert_eq!(exit_code(&reply), 0);
    }

    #[test]
    fn exit_codes_follow_the_end() {
        let end = |state, code| Reply::End {
            id: RunId(1),
            state,
            code,
            reason: None,
            held: None,
        };
        assert_eq!(exit_code(&end(State::Ok, Some(0))), 0);
        assert_eq!(exit_code(&end(State::Failed, Some(3))), 3);
        assert_eq!(exit_code(&end(State::Lost, None)), exit::NO_CODE);
        assert_eq!(exit_code(&end(State::Failed, None)), exit::NO_CODE);
        assert_eq!(
            exit_code(&Reply::Denied {
                reason: "no".into()
            }),
            exit::DENIED
        );
    }
}
