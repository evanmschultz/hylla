//! The wire between a client and the daemon: one tag byte, a big-endian
//! `u32` payload length, then the payload. Control frames carry JSON; input
//! and output frames carry raw terminal bytes, so no escape sequence is ever
//! re-encoded on the way through.

use std::io::{self, Read, Write};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// A length above this is a corrupt or hostile peer, refused outright. It is
/// far above one PTY read or one replay chunk. A length at or below it is
/// still only a claim: the payload buffer grows with the bytes that arrive.
pub const MAX_FRAME: u32 = 64 * 1024 * 1024;

/// The payload buffer starts no larger than this, so a header's claim alone
/// never costs more memory than one small read.
const FIRST_PAYLOAD_ALLOC: usize = 64 * 1024;

/// The replay goes out in frames of at most this many bytes, so a declared
/// ring of any size stays attachable and no single frame costs more than
/// this to build. A ring this size or smaller replays as one frame.
pub const REPLAY_CHUNK: usize = 1024 * 1024;

/// The version of everything after [`Tag::Hello`]. The daemon outlives the
/// app, so an updated app meets the daemon an older one started; each side
/// must learn that they differ before either reads the other's frames.
///
/// A build made with [`TEST_PROTOCOL_VAR`] set at compile time speaks that
/// number instead, so the app's tests run, as real daemons, what an older or
/// newer build left running. No feature turns it on, so no `--all-features`
/// build speaks anything but the shipped number.
pub const PROTOCOL: u32 = match option_env!("HYLLA_SESSIONS_TEST_PROTOCOL") {
    None => SHIPPED_PROTOCOL,
    Some(n) => parse_protocol(n),
};

/// The protocol a release speaks.
const SHIPPED_PROTOCOL: u32 = 1;

/// The compile-time variable a test sets to build a daemon of another
/// protocol. Read only by the compiler, never at run time.
pub const TEST_PROTOCOL_VAR: &str = "HYLLA_SESSIONS_TEST_PROTOCOL";

/// A decimal number, or a build that fails naming the variable.
const fn parse_protocol(text: &str) -> u32 {
    let bytes = text.as_bytes();
    assert!(
        !bytes.is_empty(),
        "HYLLA_SESSIONS_TEST_PROTOCOL is empty; give a protocol number"
    );
    let mut n: u32 = 0;
    let mut i = 0;
    while i < bytes.len() {
        assert!(
            bytes[i].is_ascii_digit() && n < u32::MAX / 10,
            "HYLLA_SESSIONS_TEST_PROTOCOL is not a protocol number"
        );
        n = n * 10 + (bytes[i] - b'0') as u32;
        i += 1;
    }
    n
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Tag {
    /// Client → daemon, the first frame of every connection: [`Hello`]. The
    /// frame header, this frame, [`Tag::Mismatch`], [`Tag::Identify`] and
    /// [`Tag::Handover`] with their answers never change, so any two versions
    /// can tell that they differ and an older daemon can still be moved.
    Hello = 8,
    /// Client → daemon, the request after `Hello`: [`Open`].
    Open = 1,
    /// Client → daemon: bytes for the shell.
    Input = 2,
    /// Client → daemon: [`Resize`]; the shell's window changed size.
    Resize = 3,
    /// Client → daemon after attaching, no payload: end the shell. Its exit
    /// then reaches this client as any exit does.
    Close = 5,
    /// Client → daemon, the request after `Hello`, no payload: the daemon
    /// answers with [`Tag::Listing`] and closes.
    List = 6,
    /// Client → daemon, the request after `Hello`: [`AttachOnly`]; attach to a
    /// session that must already exist, never create one.
    Attach = 7,
    /// Client → daemon, the request after `Hello`: [`Dismiss`]; the user is
    /// done with this session. The daemon answers [`Tag::Dismissed`] or
    /// [`Tag::NoSession`] and closes.
    Dismiss = 9,
    /// Daemon → client: [`Attached`].
    Attached = 10,
    /// Daemon → client, straight after `Attached`: what the ring kept, in
    /// one or more frames that add up to [`Attached::replay_bytes`].
    Replay = 11,
    /// Daemon → client: live shell output.
    Output = 12,
    /// Daemon → client: [`Exited`]; the shell is gone, and the session stays
    /// listed as ended until it is dismissed.
    Exit = 13,
    /// Daemon → client, in place of `Attached` or at any point after it:
    /// [`Refused`]; the connection closes and any session keeps running.
    Refused = 14,
    /// Daemon → client, no payload: another client attached to this session;
    /// the connection closes and the session keeps running.
    TakenOver = 15,
    /// Daemon → client: [`InputStalled`]; the shell stopped taking input, the
    /// connection closes and the session keeps running.
    InputStalled = 16,
    /// Daemon → client, the whole answer to [`Tag::List`]: a JSON array of
    /// [`Listed`]. An ordinary session is in it from its creation. One made
    /// for a space is left out while its opener holds it, typed into or not,
    /// and is in it once that opener lets go (detaches or closes the
    /// connection). Meanwhile a plain open or an attach that does not resume
    /// is refused as not ready yet. An attach that resumes goes on, as the
    /// daemon cannot tell another client's resume from the opener's own, and a
    /// request that names the session, such as a dismiss, still reaches it. The
    /// daemon puts no bound of its own on this: it stays hidden while the
    /// opener's connection is open. A daemon that took sessions over at an
    /// update lists every one at once; see [`Tag::Opened`]. The array is sorted
    /// by [`Listed::project`], then [`Listed::space`], each absent first and
    /// then by its id's text, as the daemon holds no order of projects or spaces;
    /// then by [`Listed::at`], then by [`Listed::pane`].
    Listing = 17,
    /// Daemon → client, in place of `Attached`: [`NoSession`]; an
    /// [`Tag::Attach`] named a session this daemon does not hold.
    NoSession = 18,
    /// Daemon → client, no payload: the answer to [`Tag::Dismiss`].
    Dismissed = 19,
    /// Daemon → client, in place of any answer: [`Mismatch`]; the client's
    /// `Hello` named another protocol, and the connection closes.
    Mismatch = 20,
    /// Daemon → an attached client: [`Moving`]; the session is moving to a
    /// newer daemon on the same socket. The client sends nothing more on
    /// this connection, closes its writing side, and attaches again from
    /// the offset it had reached.
    Moving = 21,
    /// Client → daemon, as the first frame in place of `Hello`, no payload:
    /// the daemon answers [`Tag::Identity`] and closes. Never changes shape,
    /// so any version can ask any other what it is.
    Identify = 22,
    /// Daemon → client: [`Identity`].
    Identity = 23,
    /// Client → daemon, as the first frame in place of `Hello`: [`Handover`];
    /// the daemon hands every session to a new daemon started from its own
    /// executable, and answers [`Tag::HandoverResult`].
    Handover = 24,
    /// Daemon → client: [`HandoverResult`], then the connection closes.
    HandoverResult = 25,
    /// Old daemon ↔ new daemon, on their private channel only: one step of
    /// a handover, as JSON.
    Step = 26,
    /// Client → daemon, the request after `Hello`: [`Rename`]; the daemon
    /// answers [`Tag::Done`] or [`Tag::NoSession`] and closes.
    Rename = 27,
    /// Client → daemon, the request after `Hello`: [`ResetModes`]; the
    /// daemon answers [`Tag::Done`] or [`Tag::NoSession`] and closes.
    ResetModes = 28,
    /// Daemon → client, no payload: the request was carried out.
    Done = 29,
    /// Client → daemon, the request after `Hello`: [`Own`]; the daemon
    /// answers [`Tag::Done`] or [`Tag::NoSession`] and closes.
    Own = 30,
    /// Client → daemon, the request after `Hello`, no payload: the daemon
    /// answers with [`Tag::ClosedListing`] and closes.
    ListClosed = 31,
    /// Daemon → client, the whole answer to [`Tag::ListClosed`]: a JSON array
    /// of the session names a person closed in this daemon's life, sorted.
    /// A saved tab on one of them is gone for good; a saved tab on a session
    /// that is neither listed nor here lost its shell some other way.
    ClosedListing = 32,
    /// Client → daemon, the request after `Hello`: an [`Open`] that only
    /// creates. A session of that name that is already there is left as it
    /// is: nobody is attached to it and its client is not taken over. The
    /// daemon answers [`Tag::Attached`] for a session it created, or
    /// [`Tag::AlreadyThere`]. A daemon that predates it cannot read the tag
    /// and refuses the connection, so it creates and takes over nothing.
    Create = 33,
    /// Daemon → client, the answer to [`Tag::Create`] for a session that was
    /// already there: [`AlreadyThere`], then the connection closes.
    AlreadyThere = 34,
    /// Client → daemon, the request after `Hello`, no payload: the daemon
    /// answers [`Tag::Watching`] and keeps the connection open, sending a
    /// [`Tag::Opened`] for each session that becomes attachable in this
    /// daemon. A handover ends the watch: a client watches the new daemon
    /// again and lists what it took over. Any frame the client sends after
    /// it, or its close, ends the watch. A daemon that predates it cannot read
    /// the tag and refuses the connection.
    Watch = 35,
    /// Daemon → client, no payload: the answer to [`Tag::Watch`]. Every
    /// session that becomes attachable after it is announced on this
    /// connection, so a listing asked for after it misses none. A watcher
    /// whose waiting news passes the daemon's backlog bound is dropped.
    Watching = 36,
    /// Daemon → a watching client: one [`Listed`], a session that has just
    /// become attachable. An ordinary session is news as it is created. One
    /// made for a space is news once, when its opener lets go of it; what the
    /// opener types does not make it news. Until then a plain open or an
    /// attach that does not resume is refused. A session a daemon took over at an
    /// update is never announced there: it is listed at once.
    /// A session can be both in a listing asked for after [`Tag::Watching`]
    /// and announced, never in neither, so a client keeps one entry per
    /// `session`.
    Opened = 37,
    /// Client → daemon, the request after `Hello`: [`AgentLaunchAsk`]; the
    /// daemon hands it to the launch handler its host set, answers
    /// [`Tag::AgentLaunched`] and closes. A daemon with no handler answers a
    /// refusal coded [`NOT_HOSTED_CODE`] and starts nothing. A daemon that
    /// predates it cannot read the tag and refuses the connection, so it
    /// starts nothing.
    AgentLaunch = 47,
    /// Daemon → client, the whole answer to [`Tag::AgentLaunch`]:
    /// [`AgentLaunchAnswer`], then the connection closes.
    AgentLaunched = 48,
    /// Client → daemon, the request after `Hello`: [`IngestAsk`]; the daemon
    /// hands it to the ingest handler its host set. While the ingest runs the
    /// daemon sends [`Tag::IngestProgress`] frames, then one
    /// [`Tag::IngestAnswer`], and closes. A daemon with no handler answers a
    /// refusal coded [`NOT_HOSTED_CODE`] and ingests nothing. A daemon that
    /// predates it cannot read the tag and refuses the connection, so it
    /// ingests nothing.
    IngestAsk = 49,
    /// Daemon → client while an ingest runs: [`IngestProgress`]. At most one
    /// waits to be sent: a newer one replaces it, and the count of those
    /// replaced rides on the next one sent.
    IngestProgress = 50,
    /// Daemon → client, the end of an ingest ask: [`IngestAnswered`], the
    /// answer and the daemon's build, then the connection closes. Never
    /// dropped for progress.
    IngestAnswer = 51,
    /// Client → daemon after an [`Tag::IngestAsk`], no payload: stop the
    /// ingest. Its answer still comes. A connection that closes stops it too.
    IngestCancel = 52,
    /// Client → daemon after `Hello`: [`TerminalStartAsk`].
    TerminalStart = 53,
    /// Daemon → client: [`TerminalStartAnswer`], then the connection closes.
    TerminalStarted = 54,
    /// Client → daemon, the request after `Hello`: [`AgentEndedAsk`]; the daemon hands it to
    /// the ended handler its host set, answers [`Tag::AgentEndAnswer`] and closes. A daemon with
    /// no handler answers a refusal coded [`NOT_HOSTED_CODE`]. A daemon that predates it cannot
    /// read the tag and refuses the connection.
    AgentEnded = 55,
    /// Daemon → client, the whole answer to [`Tag::AgentEnded`]: [`AgentEndedAnswer`], then the
    /// connection closes.
    AgentEndAnswer = 56,
}

impl Tag {
    fn from_byte(b: u8) -> Option<Self> {
        Some(match b {
            21 => Self::Moving,
            22 => Self::Identify,
            23 => Self::Identity,
            24 => Self::Handover,
            25 => Self::HandoverResult,
            26 => Self::Step,
            27 => Self::Rename,
            28 => Self::ResetModes,
            29 => Self::Done,
            30 => Self::Own,
            31 => Self::ListClosed,
            32 => Self::ClosedListing,
            33 => Self::Create,
            34 => Self::AlreadyThere,
            35 => Self::Watch,
            36 => Self::Watching,
            37 => Self::Opened,
            47 => Self::AgentLaunch,
            48 => Self::AgentLaunched,
            49 => Self::IngestAsk,
            50 => Self::IngestProgress,
            51 => Self::IngestAnswer,
            52 => Self::IngestCancel,
            53 => Self::TerminalStart,
            54 => Self::TerminalStarted,
            55 => Self::AgentEnded,
            56 => Self::AgentEndAnswer,
            1 => Self::Open,
            2 => Self::Input,
            3 => Self::Resize,
            5 => Self::Close,
            6 => Self::List,
            7 => Self::Attach,
            8 => Self::Hello,
            9 => Self::Dismiss,
            10 => Self::Attached,
            11 => Self::Replay,
            12 => Self::Output,
            13 => Self::Exit,
            14 => Self::Refused,
            15 => Self::TakenOver,
            16 => Self::InputStalled,
            17 => Self::Listing,
            18 => Self::NoSession,
            19 => Self::Dismissed,
            20 => Self::Mismatch,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub protocol: u32,
}

/// The daemon's own protocol, and its pid, so a user told that the two differ
/// can find the daemon to end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mismatch {
    pub protocol: u32,
    pub pid: u32,
}

/// End `session`: a running shell is hung up and the session goes when it
/// does; an ended one goes now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dismiss {
    pub session: String,
    /// How long a hung-up shell's session has to end on its own before
    /// whatever is left in it is killed: a job started with `nohup` ignores
    /// the hang-up. Absent from a client that predates it, whose close only
    /// hangs up.
    #[serde(default)]
    pub grace_ms: Option<u64>,
}

/// Give `session` the person's own name, or take it away with `None`. The
/// daemon keeps it, so every app and device that lists the session shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rename {
    pub session: String,
    pub name: Option<String>,
    /// The longest name kept, in characters, as the client's settings declare
    /// it (`terminal.sessions` `name_max_chars`). Carried with each rename,
    /// so a daemon an older build started, or one a handover moved, holds
    /// every name to the limit declared now.
    pub max_chars: u64,
}

/// Record which device has control of `session`, or that nobody has used it
/// with `None`. Kept by the daemon because control belongs to the terminal: it
/// must outlive every app and link that draws it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Own {
    pub session: String,
    pub owner: Option<Owner>,
}

/// A device with control of a terminal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Owner {
    /// What the device is known by however often it reconnects: its enrolled
    /// id, or the computer's own word for itself.
    pub device: String,
    /// What a person reads for it while it is away.
    pub label: String,
}

/// Write [`crate::modes::PROMPT_RESET`] into `session`'s output, as if its
/// shell had: every viewer, and every later replay, reads it in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResetModes {
    pub session: String,
}

/// Attach to `session`, creating it from `argv` when no such session is
/// running. An existing session is attached as it is; the rest of the
/// request only describes how to create one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Open {
    pub session: String,
    pub argv: Vec<String>,
    pub cwd: Option<String>,
    pub env: Vec<(String, String)>,
    pub cols: u16,
    pub rows: u16,
    /// Output kept for the next client to attach. Declared by the caller,
    /// because the app already holds this setting.
    pub ring_bytes: usize,
    /// The space the session belongs to, kept with it for its whole life,
    /// across a handover too. `None` for an ordinary terminal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    /// The destination the launch asked for; absent leaves the choice to the desktop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_space: Option<String>,
    /// The person's own name for the session, held to the rule a [`Rename`]
    /// is held to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The longest `name` kept, in characters, as the client's settings
    /// declare it (`terminal.sessions` `name_max_chars`). A name sent
    /// without it is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_max_chars: Option<u64>,
}

pub use crate::ring::SizeAt;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attached {
    pub pid: u32,
    /// False when an existing session was attached.
    pub created: bool,
    /// The replay that follows is not the session's whole history.
    pub truncated: bool,
    /// Total length of the replay frames that follow, so a client knows
    /// where the replay ends and live output begins.
    pub replay_bytes: u64,
    /// The terminal's size now, which the replay's newest output was drawn
    /// at; a client parses the replay at this size.
    pub cols: u16,
    pub rows: u16,
    /// How many bytes the session has printed in all, up to the end of the
    /// replay. A client counts on from here, so a later attach can ask for
    /// exactly what it has not seen.
    #[serde(default)]
    pub offset: u64,
    /// The replay starts at the offset the attach asked for, so it follows
    /// on from what the client already has with nothing missing or repeated.
    #[serde(default)]
    pub resumed: bool,
    /// The size each part of the replay was drawn at, `at` counted from the
    /// replay's first byte. A shell draws a wrapped line for the width it
    /// has, so a part read at another width can erase what it drew. Empty
    /// when the daemon does not know: the replay then parses at `cols`.
    #[serde(default)]
    pub sizes: Vec<SizeAt>,
    /// How long this daemon waits on a shell that takes no input before it
    /// drops that input: the bound it started with, which may not be what
    /// the client declares now. `None` from a daemon that does not say.
    #[serde(default)]
    pub input_timeout_ms: Option<u64>,
    /// The space the session belongs to, as the daemon keeps it. A client
    /// that asked for a space and reads `None` here met a daemon that does
    /// not keep one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
}

/// The answer to [`Tag::Create`] for a session that was already there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlreadyThere {
    pub session: String,
}

/// Attach to `session` only if it exists: a client restoring what it had
/// holds no command to start a shell with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachOnly {
    pub session: String,
    /// Replay from this offset rather than the whole ring: a client that was
    /// moved to a new daemon already holds everything before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<u64>,
}

/// The session is moving to a newer daemon; see [`Tag::Moving`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Moving {
    /// Bytes of output this client was sent before this frame.
    pub offset: u64,
    /// How long the client may take to attach again. The session's output
    /// is held for it until then, so nothing it has not seen is dropped.
    pub wait_ms: u64,
}

/// What a daemon is, for a client deciding whether it should hand over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub protocol: u32,
    pub pid: u32,
    /// The executable this daemon started from, and the file it was then:
    /// a different file at the same path is a newer build.
    pub exe: Option<String>,
    pub exe_dev: Option<u64>,
    pub exe_ino: Option<u64>,
    /// Whether this daemon can hand its sessions to a new one at all; one
    /// served inside another program cannot.
    pub can_hand_over: bool,
}

/// Hand every session to a new daemon started from `exe`, which must be
/// the path this daemon started from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handover {
    pub exe: String,
    /// The whole handover's bound; past it the old daemon takes everything
    /// back and keeps serving.
    pub timeout_ms: u64,
    /// The new daemon's own bounds; `None` keeps the old daemon's.
    #[serde(default)]
    pub client_write_timeout_ms: Option<u64>,
    #[serde(default)]
    pub open_timeout_ms: Option<u64>,
    #[serde(default)]
    pub input_timeout_ms: Option<u64>,
}

/// `new_pid` on success; otherwise `failed` says why, and the old daemon is
/// still serving every session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoverResult {
    pub new_pid: Option<u32>,
    pub failed: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoSession {
    pub session: String,
}

/// One session a daemon holds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listed {
    pub session: String,
    pub pid: u32,
    /// The output kept for the next attach, as the session was opened with,
    /// so a client restoring it keeps as much as its opener asked for.
    pub ring_bytes: usize,
    /// Set once the shell has ended. The session stays listed, ended, until a
    /// client dismisses it, so its last output and exit are never lost to a
    /// client that heard them and then went away.
    pub exited: Option<Exited>,
    /// The person's own name for it, when they gave one.
    #[serde(default)]
    pub name: Option<String>,
    /// The space it belongs to, as it was opened with; `None` for an
    /// ordinary terminal.
    #[serde(default)]
    pub space: Option<String>,
    /// The destination the launch asked for, independent of the space holding the session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_space: Option<String>,
    /// The project it is nested in; `None` for this computer's one project.
    #[serde(default)]
    pub project: Option<String>,
    /// Its tab's id, which every shell of a split shares and no other live tab
    /// holds: the session id of the tab's first shell, kept after that shell
    /// goes. `None` from a daemon that keeps no places.
    #[serde(default)]
    pub tab: Option<String>,
    /// Its tab's place within its project and space, counted from 0, the same
    /// for every shell of the tab. In every listing, the tabs of one project
    /// and space hold 0..n, with no gap and no repeat. A [`Tag::Opened`] news
    /// is the session's place when it became news: a later close moves the
    /// tabs behind it and sends no news, so a client takes places from a
    /// listing.
    #[serde(default)]
    pub at: Option<u64>,
    /// Its place within its tab, counted from 0, the shells of one tab holding
    /// 0..k with no gap and no repeat.
    #[serde(default)]
    pub pane: Option<u64>,
    /// The device that has control of it, as [`Own`] last recorded; `None`
    /// when nobody has used it.
    #[serde(default)]
    pub owner: Option<Owner>,
    /// The program the session started, and its arguments.
    #[serde(default)]
    pub argv: Vec<String>,
    /// The program in the terminal's foreground now, as it was typed: the
    /// shell itself at a prompt. `None` once the shell has ended, or where
    /// the system will not say.
    #[serde(default)]
    pub command: Option<String>,
    /// The folder that program is in now, under the same terms.
    #[serde(default)]
    pub folder: Option<String>,
    /// When the session started, in milliseconds since the Unix epoch.
    #[serde(default)]
    pub started_ms: Option<u64>,
    /// When it last printed anything, in the same units; `None` if never.
    #[serde(default)]
    pub output_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exited {
    pub code: Option<i32>,
    pub signal: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refused {
    pub message: String,
}

/// A board shell line or the literal words supplied to the CLI.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
pub enum TerminalStartCommand {
    Shell(String),
    Words(Vec<String>),
}

/// Open a named terminal and run a command. `asker` is a label, not a credential.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalStartAsk {
    pub name: String,
    pub folder: String,
    pub command: TerminalStartCommand,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asker: Option<String>,
}

/// What the host knows about the command. A refusal means nothing started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum TerminalStartAnswer {
    Opened {
        terminal: u32,
        other_same_name: Vec<u32>,
    },
    Refused {
        code: String,
        words: String,
    },
    /// The terminal opened, but the host cannot confirm the command started.
    Unknown {
        terminal: u32,
        other_same_name: Vec<u32>,
        words: String,
    },
}

/// Start an agent of a type in a new tab. No `Debug`: the prompt must never
/// reach a log line or an error's words.
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentLaunchAsk {
    /// The agent type's shown name, never its id.
    pub agent_type: String,
    /// The name the agent is known by.
    pub name: String,
    /// What the agent is told first.
    pub prompt: String,
    /// The absolute folder the agent starts in.
    pub folder: String,
    /// The space the tab opens in; `None` leaves the choice to the handler.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    /// The start profile this launch uses in place of its type's own, by name; `None` uses
    /// the type's. Left off the wire when `None`, so an ask without it reads as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// The model that fills the start line's `{model}` slot for this launch, before the start
    /// profile's and the type's own. Left off the wire when `None`; the core checks its form.
    /// No other change to the start line is part of the ask: see [`LAUNCH_EDIT_KEYS`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// The keys of the start line's changes a launch ask never carries. The ask comes from the
/// board, and a board launch may pick a start profile and a model only; a change to a word, a
/// component or a variable stays with a person, at the command line or on the launch screen,
/// which start their launch without this ask. An ask with one of these keys is refused with
/// [`LAUNCH_EDIT_REFUSED_WORDS`], and nothing is started.
pub const LAUNCH_EDIT_KEYS: [&str; 6] = ["set", "unset", "use", "word", "add", "drop"];

/// The code of the refusal of an ask with a key of [`LAUNCH_EDIT_KEYS`].
pub const LAUNCH_EDIT_REFUSED_CODE: &str = "board-launch-edit-refused";

/// The words of that refusal. They name the rule and hold nothing the asker sent.
pub const LAUNCH_EDIT_REFUSED_WORDS: &str = "a board launch may pick a start profile and a \
     model only; a change to a word, a component or a variable stays with a person, through \
     hylla launch or its launch screen; nothing was started";

/// Whether `payload`, the body of a launch ask, is a JSON object with a key of
/// [`LAUNCH_EDIT_KEYS`]. The parser's own words are never kept: they can quote the prompt.
pub fn asks_a_launch_edit(payload: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(payload)
        .is_ok_and(|keys| LAUNCH_EDIT_KEYS.iter().any(|key| keys.contains_key(*key)))
}

/// What became of an [`AgentLaunchAsk`]. It holds no prompt, so it may be
/// logged. `words` is for a person, `code` for a program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum AgentLaunchAnswer {
    /// The launch line was typed into the new tab.
    Typed {
        short_id: String,
        name: String,
        session: String,
        terminal: Option<u32>,
        words: String,
    },
    /// The tab was opened, and whether the agent started is not known.
    Unknown {
        short_id: String,
        name: String,
        session: String,
        words: String,
    },
    /// Nothing was started.
    Refused { code: String, words: String },
    /// The launch failed after its record was saved, and was taken back as
    /// far as the two flags say.
    Undone {
        code: String,
        words: String,
        short_id: String,
        record_removed: bool,
        prompt_file_removed: bool,
    },
}

/// How long a client waits, with nothing arriving, for the answer to a sent
/// [`AgentLaunchAsk`]: the bound of each read, not of the whole answer. Every
/// bound of the launch itself must add up to less.
pub const AGENT_LAUNCH_BOUND: Duration = Duration::from_secs(60);

/// The code of the refusal a daemon whose host set no launch handler answers.
pub const NOT_HOSTED_CODE: &str = "core-not-hosted";

/// Tell the core that the program of the agent whose record has `short_id` has ended and its
/// record was marked ended, so the core marks that agent's unfinished board duties. It names
/// the record alone: the record need hold no terminal.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentEndedAsk {
    /// The ended record's short id.
    pub short_id: String,
}

/// What became of an [`AgentEndedAsk`]. `words` is for a person, `code` for a program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum AgentEndedAnswer {
    /// The core took the board step, which runs after this answer; its log says how it went.
    Taken { words: String },
    /// The core runs no board step for this ask.
    Refused { code: String, words: String },
}

/// How long a client waits, with nothing arriving, for the answer to a sent [`AgentEndedAsk`].
/// The core answers before it runs the step, so the answer is quick.
pub const AGENT_ENDED_BOUND: Duration = Duration::from_secs(10);

/// Ingest a repository through the daemon's own ingest code and its kept
/// language servers. It carries only resolved, non-secret inputs: never a key
/// or a token. No `Debug` derive is needed by the wire, and none is given, so
/// the ask never reaches a log line whole.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IngestAsk {
    /// The build that asks, as [`INGEST_BUILD`] reads in the client. The
    /// daemon runs an ask from any build with its own ingest code, and its
    /// answer names its own build, so the client can say when they differ.
    pub build: String,
    /// The absolute folder of the repository.
    pub repo: String,
    /// The artifact the graph is written under.
    pub artifact_id: String,
    pub branch: String,
    /// The absolute data root whose corpus, settings and blobs the ingest
    /// uses, as the client resolved it.
    pub data_root: String,
    pub mode: IngestAskMode,
    /// The declared artifact type and prompt set.
    pub artifact_type: String,
    pub prompt_profile: String,
    /// decode-only so an older client still connects; goes at the next protocol version
    #[serde(
        rename = "allow_dirty",
        default,
        skip_serializing,
        deserialize_with = "discard_legacy_flag"
    )]
    pub legacy_allow_dirty: (),
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ignore: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split_max_chars: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doi: Option<String>,
}

fn discard_legacy_flag<'de, D: serde::Deserializer<'de>>(de: D) -> Result<(), D::Error> {
    bool::deserialize(de).map(drop)
}

/// Which ingest tiers an [`IngestAsk`] runs, as the CLI's `--mode` names them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IngestAskMode {
    /// The graph only, with no embedding: no key is needed.
    #[default]
    Structural,
    /// The graph and content embeddings: the embedding key is needed.
    Embeddings,
    /// Everything, enrichment too: the embedding key is needed.
    Full,
}

impl IngestAskMode {
    /// Whether an ingest in this mode needs the embedding provider's key.
    #[must_use]
    pub fn needs_a_key(self) -> bool {
        match self {
            Self::Structural => false,
            Self::Embeddings | Self::Full => true,
        }
    }
}

/// How an ingest the daemon runs stands.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IngestProgress {
    /// The step the ingest is at, in a few words; `running` when nothing newer
    /// was said since the last frame.
    pub phase: String,
    /// How many progress frames were replaced before this one could be sent.
    #[serde(default)]
    pub dropped: u64,
}

/// What became of an [`IngestAsk`]. `words` is for a person, `code` for a
/// program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum IngestAnswer {
    /// The ingest published; `report` is the ingest's own report.
    Done { report: serde_json::Value },
    /// Nothing was ingested: the ask was refused before the ingest started.
    Refused { code: String, words: String },
    /// The ingest started and failed. `code` names the kind of failure.
    Failed { code: String, words: String },
    /// The ingest stopped because its asker cancelled it or left.
    Cancelled { words: String },
}

/// The build of this program: an [`IngestAsk`] names the client's, and an
/// [`IngestAnswered`] the daemon's. This workspace's version, which every
/// build of the app and the `hylla` program steps.
pub const INGEST_BUILD: &str = env!("CARGO_PKG_VERSION");

/// The frame of [`Tag::IngestAnswer`]: the answer, with the build of the
/// daemon that gave it as one more key beside the answer's own. A client that
/// reads the frame as a bare [`IngestAnswer`] skips that key, and a frame with
/// no `build` reads with `None`, so each side reads the other's frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IngestAnswered {
    #[serde(flatten)]
    pub answer: IngestAnswer,
    /// The daemon's [`INGEST_BUILD`]; `None` from a daemon that predates it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
}

impl IngestAnswered {
    /// The one line a command whose own build is `this` prints after the
    /// daemon ingested for it, when the daemon is another build; `None` when
    /// it is the same build, or when the answer is not [`IngestAnswer::Done`],
    /// since then nothing was ingested. Builds are compared as plain strings,
    /// never ordered, so the line holds whichever of the two is newer.
    #[must_use]
    pub fn other_build_line(&self, this: &str) -> Option<String> {
        if !matches!(self.answer, IngestAnswer::Done { .. }) {
            return None;
        }
        let daemon = match self.build.as_deref() {
            Some(build) if build == this => return None,
            Some(build) => format!("build {build}"),
            None => "a build older than this command, which does not name itself".to_owned(),
        };
        Some(format!(
            "ingested by the running daemon, {daemon}; this command is build {this}; the \
             daemon and this command are different builds: restart the daemon to run this \
             command's build"
        ))
    }
}

/// The largest frame of the ingest ask's set: an ask, a progress frame or an
/// answer. Far above any of them; an ask past it is refused unread, and an
/// answer past it is replaced by a failure that says so.
pub const INGEST_FRAME_BOUND: usize = 1024 * 1024;

/// The longest the daemon goes without a frame to the asker while an ingest
/// runs: a progress frame comes at least this often.
pub const INGEST_BEAT: Duration = Duration::from_secs(10);

/// How long a client waits with nothing arriving for the next frame of an
/// ingest ask: several beats, so only a daemon that is gone or stuck passes it.
pub const INGEST_IDLE_BOUND: Duration = Duration::from_secs(60);

/// The size the shell's terminal now has, in character cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resize {
    pub cols: u16,
    pub rows: u16,
}

/// The shell took none of the pending input within the daemon's declared
/// input timeout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputStalled {
    /// Bytes of the frame being written that never reached the shell. Any
    /// input frame sent after it was never read, so it never arrived either.
    pub undelivered: u64,
    pub waited_ms: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum ProtoError {
    #[error("i/o on the session socket: {0}")]
    Io(#[from] io::Error),
    #[error("the peer closed the connection partway through a frame")]
    Truncated,
    #[error("unknown frame tag {0}")]
    UnknownTag(u8),
    #[error("frame of {0} bytes exceeds the {MAX_FRAME}-byte limit")]
    TooLarge(u32),
    #[error("{tag:?} frame is not valid JSON: {source}")]
    Json { tag: Tag, source: serde_json::Error },
    #[error("expected a {expected:?} frame, got {got:?}")]
    Unexpected { expected: Tag, got: Tag },
    #[error("the replay was declared as {declared} bytes but {got} arrived")]
    ReplayOverrun { declared: u64, got: u64 },
}

/// One `write_all` per frame, so a frame is never split by a failed write
/// halfway through its header.
pub fn write_frame(w: &mut impl Write, tag: Tag, payload: &[u8]) -> Result<(), ProtoError> {
    let len = u32::try_from(payload.len())
        .ok()
        .filter(|&n| n <= MAX_FRAME)
        .ok_or(ProtoError::TooLarge(
            u32::try_from(payload.len()).unwrap_or(u32::MAX),
        ))?;
    let mut frame = Vec::with_capacity(5 + payload.len());
    frame.push(tag as u8);
    frame.extend_from_slice(&len.to_be_bytes());
    frame.extend_from_slice(payload);
    w.write_all(&frame)?;
    Ok(())
}

/// Always at least one frame, so an empty replay still marks where live
/// output begins.
pub fn write_replay(w: &mut impl Write, replay: &[u8]) -> Result<(), ProtoError> {
    if replay.is_empty() {
        return write_frame(w, Tag::Replay, replay);
    }
    for chunk in replay.chunks(REPLAY_CHUNK) {
        write_frame(w, Tag::Replay, chunk)?;
    }
    Ok(())
}

pub fn write_json<T: Serialize>(w: &mut impl Write, tag: Tag, value: &T) -> Result<(), ProtoError> {
    let body = serde_json::to_vec(value).map_err(|source| ProtoError::Json { tag, source })?;
    write_frame(w, tag, &body)
}

/// A socket timeout's setting, with the refusal of a socket whose peer has
/// already closed taken as done. macOS refuses to configure such a socket
/// with EINVAL; Linux does not. No call on it can block: a read returns what
/// the peer sent before closing, then the end, and a write fails at once with
/// the close. So that refusal leaves nothing to bound, and the work the
/// timeout was for still runs. Any other error stays an error.
pub(crate) fn unless_peer_closed(set: io::Result<()>) -> io::Result<()> {
    match set {
        Err(e) if e.raw_os_error() == Some(libc::EINVAL) => Ok(()),
        other => other,
    }
}

/// `Ok(None)` is a clean close between frames; a close inside one is
/// [`ProtoError::Truncated`].
pub fn read_frame(r: &mut impl Read) -> Result<Option<(Tag, Vec<u8>)>, ProtoError> {
    let mut header = [0u8; 5];
    let mut got = 0;
    while got < header.len() {
        match r.read(&mut header[got..]) {
            Ok(0) if got == 0 => return Ok(None),
            Ok(0) => return Err(ProtoError::Truncated),
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.into()),
        }
    }
    let tag = Tag::from_byte(header[0]).ok_or(ProtoError::UnknownTag(header[0]))?;
    let len = u32::from_be_bytes([header[1], header[2], header[3], header[4]]);
    if len > MAX_FRAME {
        return Err(ProtoError::TooLarge(len));
    }
    let mut payload = Vec::with_capacity((len as usize).min(FIRST_PAYLOAD_ALLOC));
    r.take(u64::from(len)).read_to_end(&mut payload)?;
    if payload.len() != len as usize {
        return Err(ProtoError::Truncated);
    }
    Ok(Some((tag, payload)))
}

pub fn parse<T: for<'de> Deserialize<'de>>(tag: Tag, payload: &[u8]) -> Result<T, ProtoError> {
    serde_json::from_slice(payload).map_err(|source| ProtoError::Json { tag, source })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The protocol every suite here tests is the one that ships, under any
    /// feature set the gate turns on: only a build the app's own tests make
    /// on purpose speaks another.
    #[test]
    fn the_protocol_tested_is_the_one_shipped() {
        assert_eq!(PROTOCOL, 1);
    }

    /// An older daemon's attach answer, which says nothing of its input
    /// bound, still reads: the bound is unknown, never a parse error.
    #[test]
    fn an_attach_answer_without_the_input_bound_reads_as_unknown() {
        let older =
            br#"{"pid":7,"created":false,"truncated":false,"replay_bytes":0,"cols":80,"rows":24}"#;
        let attached: Attached = parse(Tag::Attached, older).unwrap();
        assert_eq!((attached.pid, attached.input_timeout_ms), (7, None));
        let newer = br#"{"pid":7,"created":false,"truncated":false,"replay_bytes":0,"cols":80,"rows":24,"input_timeout_ms":4333}"#;
        let attached: Attached = parse(Tag::Attached, newer).unwrap();
        assert_eq!(attached.input_timeout_ms, Some(4333));
    }

    /// It fails when a request or an answer from a build that predates the
    /// space and the name no longer parses, or when an ordinary open gains
    /// keys an older daemon would see.
    #[test]
    fn the_shapes_from_before_the_space_and_the_name_still_read() {
        let open = br#"{"session":"s","argv":["/bin/sh"],"cwd":null,"env":[],"cols":80,"rows":24,"ring_bytes":1024}"#;
        let open: Open = parse(Tag::Open, open).unwrap();
        assert_eq!(
            (
                open.space.as_deref(),
                open.name.as_deref(),
                open.name_max_chars
            ),
            (None, None, None)
        );
        let sent = serde_json::to_string(&open).unwrap();
        assert!(!sent.contains("space") && !sent.contains("name"), "{sent}");

        let listed = br#"{"session":"s","pid":7,"ring_bytes":1024,"exited":null,"name":"main"}"#;
        let listed: Listed = parse(Tag::Listing, listed).unwrap();
        assert_eq!((listed.name.as_deref(), listed.space), (Some("main"), None));
        assert_eq!(
            (listed.project, listed.tab, listed.at, listed.pane),
            (None, None, None, None)
        );

        let attached =
            br#"{"pid":7,"created":true,"truncated":false,"replay_bytes":0,"cols":80,"rows":24}"#;
        let attached: Attached = parse(Tag::Attached, attached).unwrap();
        assert_eq!(attached.space, None);
    }

    /// It fails when a listing from a daemon that keeps places loses one on the
    /// way through the wire, or when a client that predates places can no
    /// longer read it.
    #[test]
    fn a_listed_session_carries_its_project_and_places_and_an_older_reader_still_reads_it() {
        let listed = Listed {
            session: "desktop-3".into(),
            project: Some("hylla".into()),
            space: Some("work".into()),
            tab: Some("desktop-2".into()),
            at: Some(4),
            pane: Some(1),
            ..Listed::default()
        };
        let sent = serde_json::to_string(&listed).unwrap();
        for key in [
            r#""project":"hylla""#,
            r#""tab":"desktop-2""#,
            r#""at":4"#,
            r#""pane":1"#,
        ] {
            assert!(sent.contains(key), "{sent}");
        }
        let read: Listed = parse(Tag::Listing, sent.as_bytes()).unwrap();
        assert_eq!(read, listed);

        /// A listed session as a client that predates places declares it.
        #[derive(Deserialize)]
        struct Older {
            session: String,
            space: Option<String>,
        }
        let older: Older = serde_json::from_str(&sent).unwrap();
        assert_eq!(
            (older.session.as_str(), older.space.as_deref()),
            ("desktop-3", Some("work"))
        );
    }

    /// It fails when the space or the name is lost on the way through the
    /// wire.
    #[test]
    fn an_open_with_a_space_and_a_name_round_trips() {
        let open = br#"{"session":"s","argv":["/bin/sh"],"cwd":null,"env":[],"cols":80,"rows":24,"ring_bytes":1024,"space":"work","name":"Build","name_max_chars":40}"#;
        let open: Open = parse(Tag::Create, open).unwrap();
        assert_eq!(open.space.as_deref(), Some("work"));
        assert_eq!(open.name.as_deref(), Some("Build"));
        assert_eq!(open.name_max_chars, Some(40));
        let again: Open = parse(Tag::Open, &serde_json::to_vec(&open).unwrap()).unwrap();
        assert_eq!(again, open);
        assert_eq!(Tag::from_byte(Tag::Create as u8), Some(Tag::Create));
        assert_eq!(
            Tag::from_byte(Tag::AlreadyThere as u8),
            Some(Tag::AlreadyThere)
        );
    }

    /// It fails when a tag of the watch is not read back as itself, or when
    /// one takes a byte another tag already has.
    #[test]
    fn the_watch_tags_read_back_and_take_new_bytes() {
        for tag in [Tag::Watch, Tag::Watching, Tag::Opened] {
            assert_eq!(Tag::from_byte(tag as u8), Some(tag));
        }
        assert_eq!(
            (Tag::Watch as u8, Tag::Watching as u8, Tag::Opened as u8),
            (35, 36, 37)
        );
        assert_eq!(Tag::from_byte(38), None);
    }

    /// It fails when a tag of the launch is not read back as itself, when one
    /// takes a byte another tag already has, or when the byte after them is
    /// not the ingest ask's.
    #[test]
    fn the_launch_tags_read_back_and_the_first_free_byte_is_not_a_tag() {
        let tags = [Tag::AgentLaunch, Tag::AgentLaunched];
        for tag in tags {
            assert_eq!(Tag::from_byte(tag as u8), Some(tag));
        }
        assert_eq!(tags.map(|tag| tag as u8), [47, 48]);
        assert_eq!(Tag::from_byte(49), Some(Tag::IngestAsk));
    }

    /// Ingest, terminal start and agent end must not claim each other's wire bytes.
    #[test]
    fn ingest_terminal_start_and_agent_end_tags_read_back_and_leave_the_next_byte_free() {
        let tags = [
            Tag::IngestAsk,
            Tag::IngestProgress,
            Tag::IngestAnswer,
            Tag::IngestCancel,
            Tag::TerminalStart,
            Tag::TerminalStarted,
            Tag::AgentEnded,
            Tag::AgentEndAnswer,
        ];
        for tag in tags {
            assert_eq!(Tag::from_byte(tag as u8), Some(tag));
        }
        assert_eq!(tags.map(|tag| tag as u8), [49, 50, 51, 52, 53, 54, 55, 56]);
        assert_eq!(Tag::from_byte(57), None);
    }

    /// It fails when the ended ask or its answers lose a field on the wire, or when an unknown
    /// key in the ask is read rather than refused.
    #[test]
    fn an_ended_ask_and_its_answers_round_trip_and_an_unknown_key_is_refused() {
        let ask: AgentEndedAsk = parse(Tag::AgentEnded, br#"{"short_id":"abc234"}"#).unwrap();
        assert_eq!(ask.short_id, "abc234");
        let sent = serde_json::to_vec(&ask).unwrap();
        assert_eq!(parse::<AgentEndedAsk>(Tag::AgentEnded, &sent).unwrap(), ask);
        let extra = br#"{"short_id":"abc234","name":"builder7"}"#;
        assert!(parse::<AgentEndedAsk>(Tag::AgentEnded, extra).is_err());
        for answer in [
            AgentEndedAnswer::Taken {
                words: "taken".into(),
            },
            AgentEndedAnswer::Refused {
                code: NOT_HOSTED_CODE.into(),
                words: "no core".into(),
            },
        ] {
            let sent = serde_json::to_vec(&answer).unwrap();
            assert_eq!(
                parse::<AgentEndedAnswer>(Tag::AgentEndAnswer, &sent).unwrap(),
                answer
            );
        }
    }

    /// It fails when an ingest ask loses a field on the way through the wire,
    /// when an ask with only the needed keys does not read, when an unknown
    /// key (a key, say) is read rather than refused, or when a mode that needs
    /// the embedding key is not told apart.
    #[test]
    fn an_ingest_ask_round_trips_and_refuses_an_unknown_key() {
        let plain = br#"{"build":"0.0.9","repo":"/abs/repo","artifact_id":"a","branch":"main","data_root":"/abs/data","mode":"structural","artifact_type":"code","prompt_profile":"p"}"#;
        let ask: IngestAsk = parse(Tag::IngestAsk, plain).unwrap();
        assert_eq!(
            (ask.build.as_str(), ask.repo.as_str(), ask.mode),
            ("0.0.9", "/abs/repo", IngestAskMode::Structural)
        );
        let mut legacy: serde_json::Value = serde_json::from_slice(plain).unwrap();
        for flag in [true, false] {
            legacy["allow_dirty"] = flag.into();
            let bytes = serde_json::to_vec(&legacy).unwrap();
            assert!(parse::<IngestAsk>(Tag::IngestAsk, &bytes).unwrap() == ask);
        }
        let full = IngestAsk {
            mode: IngestAskMode::Embeddings,
            ignore: vec!["x".into()],
            split_max_chars: Some(400),
            release_version: Some("1.2.3".into()),
            release_label: Some("r".into()),
            doi: Some("10.1/x".into()),
            ..ask
        };
        let sent = serde_json::to_vec(&full).unwrap();
        let encoded: serde_json::Value = serde_json::from_slice(&sent).unwrap();
        assert!(encoded.get("allow_dirty").is_none());
        assert!(parse::<IngestAsk>(Tag::IngestAsk, &sent).unwrap() == full);
        let keyed = br#"{"build":"b","repo":"/r","artifact_id":"a","branch":"m","data_root":"/d","mode":"embeddings","artifact_type":"c","prompt_profile":"p","api_key":"k"}"#;
        assert!(parse::<IngestAsk>(Tag::IngestAsk, keyed).is_err());
        let cases = [
            (IngestAskMode::Structural, false, "structural"),
            (IngestAskMode::Embeddings, true, "embeddings"),
            (IngestAskMode::Full, true, "full"),
        ];
        for (mode, needs, word) in cases {
            assert_eq!(mode.needs_a_key(), needs, "{word}");
            assert_eq!(serde_json::to_string(&mode).unwrap(), format!("\"{word}\""));
        }
    }

    /// It fails when an ingest answer or a progress frame loses a field on the
    /// way through the wire, or when an answer is not written with its outcome
    /// as a word.
    #[test]
    fn an_ingest_answer_and_progress_round_trip() {
        let refused = IngestAnswer::Refused {
            code: NOT_HOSTED_CODE.into(),
            words: "w".into(),
        };
        assert_eq!(
            serde_json::to_string(&refused).unwrap(),
            r#"{"outcome":"refused","code":"core-not-hosted","words":"w"}"#
        );
        let answers = [
            refused,
            IngestAnswer::Done {
                report: serde_json::json!({"nodes_written": 3}),
            },
            IngestAnswer::Failed {
                code: "f".into(),
                words: "w".into(),
            },
            IngestAnswer::Cancelled { words: "w".into() },
        ];
        for answer in answers {
            let sent = serde_json::to_vec(&answer).unwrap();
            assert_eq!(
                parse::<IngestAnswer>(Tag::IngestAnswer, &sent).unwrap(),
                answer
            );
        }
        let progress = IngestProgress {
            phase: "parse".into(),
            dropped: 2,
        };
        let sent = serde_json::to_vec(&progress).unwrap();
        assert_eq!(
            parse::<IngestProgress>(Tag::IngestProgress, &sent).unwrap(),
            progress
        );
        let bare: IngestProgress = parse(Tag::IngestProgress, br#"{"phase":"walk"}"#).unwrap();
        assert_eq!(bare.dropped, 0);
    }

    /// It fails when the answer frame loses its answer or the daemon's build
    /// on the way through the wire, when the build is not one more key beside
    /// the answer's own, when a client that reads a bare answer cannot read the
    /// frame, or when a frame with no build (an older daemon's) does not read.
    #[test]
    fn an_answer_frame_round_trips_with_the_daemons_build() {
        let answered = IngestAnswered {
            answer: IngestAnswer::Refused {
                code: NOT_HOSTED_CODE.into(),
                words: "w".into(),
            },
            build: Some("0.0.9".into()),
        };
        let sent = serde_json::to_vec(&answered).unwrap();
        assert_eq!(
            std::str::from_utf8(&sent).unwrap(),
            r#"{"outcome":"refused","code":"core-not-hosted","words":"w","build":"0.0.9"}"#
        );
        assert_eq!(
            parse::<IngestAnswered>(Tag::IngestAnswer, &sent).unwrap(),
            answered
        );
        assert_eq!(
            parse::<IngestAnswer>(Tag::IngestAnswer, &sent).unwrap(),
            answered.answer
        );
        let answers = [
            IngestAnswer::Done {
                report: serde_json::json!({"nodes_written": 3, "build": "x"}),
            },
            IngestAnswer::Failed {
                code: "f".into(),
                words: "w".into(),
            },
            IngestAnswer::Cancelled { words: "w".into() },
        ];
        for answer in answers {
            let answered = IngestAnswered {
                answer,
                build: Some("0.0.9".into()),
            };
            let sent = serde_json::to_vec(&answered).unwrap();
            assert_eq!(
                parse::<IngestAnswered>(Tag::IngestAnswer, &sent).unwrap(),
                answered
            );
        }
        let older: IngestAnswered =
            parse(Tag::IngestAnswer, br#"{"outcome":"cancelled","words":"w"}"#).unwrap();
        assert_eq!(older.build, None);
        assert_eq!(older.answer, IngestAnswer::Cancelled { words: "w".into() });
    }

    /// It fails when the same build gives a line, when an answer that
    /// ingested nothing (refused, failed, cancelled) gives one, or when a done
    /// ingest from another build, or from a daemon that does not name its
    /// build, gives no line or one that does not name both builds and the
    /// restart.
    #[test]
    fn only_a_done_ingest_by_another_build_gives_the_restart_line() {
        let done = || IngestAnswer::Done {
            report: serde_json::Value::Null,
        };
        let cases = [
            ("same", done(), Some("0.0.9"), "0.0.9", None),
            (
                "older daemon",
                done(),
                Some("0.0.8"),
                "0.0.9",
                Some("build 0.0.8"),
            ),
            (
                "newer daemon",
                done(),
                Some("0.0.10"),
                "0.0.9",
                Some("build 0.0.10"),
            ),
            (
                "unnamed daemon",
                done(),
                None,
                "0.0.9",
                Some("does not name itself"),
            ),
            (
                "refused, other build",
                IngestAnswer::Refused {
                    code: "c".into(),
                    words: "w".into(),
                },
                Some("0.0.8"),
                "0.0.9",
                None,
            ),
            (
                "failed, other build",
                IngestAnswer::Failed {
                    code: "c".into(),
                    words: "w".into(),
                },
                Some("0.0.8"),
                "0.0.9",
                None,
            ),
            (
                "cancelled, other build",
                IngestAnswer::Cancelled { words: "w".into() },
                Some("0.0.8"),
                "0.0.9",
                None,
            ),
        ];
        for (name, answer, daemon, this, names) in cases {
            let answered = IngestAnswered {
                answer,
                build: daemon.map(str::to_owned),
            };
            let line = answered.other_build_line(this);
            assert_eq!(line.is_some(), names.is_some(), "{name}: {line:?}");
            if let (Some(line), Some(names)) = (line, names) {
                assert!(
                    line.starts_with("ingested by the running daemon, ")
                        && line.contains(names)
                        && line.contains(&format!("this command is build {this};"))
                        && line.ends_with(
                            "the daemon and this command are different builds: restart the \
                             daemon to run this command's build"
                        ),
                    "{name}: {line}"
                );
            }
        }
    }

    /// It fails when an answer serializes a top-level key `build`, which would
    /// clash with the daemon's build that [`IngestAnswered`] flattens beside
    /// it. A `build` inside a done report is the report's own and is fine.
    #[test]
    fn no_answer_has_a_top_level_build_key() {
        let answers = [
            IngestAnswer::Done {
                report: serde_json::json!({"build": "x"}),
            },
            IngestAnswer::Refused {
                code: "c".into(),
                words: "w".into(),
            },
            IngestAnswer::Failed {
                code: "c".into(),
                words: "w".into(),
            },
            IngestAnswer::Cancelled { words: "w".into() },
        ];
        for answer in answers {
            let value = serde_json::to_value(&answer).unwrap();
            let object = value.as_object().unwrap_or_else(|| panic!("{value}"));
            assert!(!object.contains_key("build"), "{value}");
        }
    }

    /// It fails when an ask loses or swaps a field on the way through the
    /// wire, when no space is written as a key, when an ask without a space
    /// does not read, or when an unknown key is read rather than refused.
    #[test]
    fn a_launch_ask_round_trips_and_refuses_an_unknown_key() {
        let plain = br#"{"agent_type":"builder","name":"b-ada","prompt":"p","folder":"/abs/lane"}"#;
        let ask: AgentLaunchAsk = parse(Tag::AgentLaunch, plain).unwrap();
        assert_eq!(
            (
                ask.agent_type.as_str(),
                ask.name.as_str(),
                ask.prompt.as_str(),
                ask.folder.as_str(),
                ask.space.as_deref(),
            ),
            ("builder", "b-ada", "p", "/abs/lane", None)
        );
        assert_eq!(serde_json::to_vec(&ask).unwrap(), plain.to_vec());

        let spaced = AgentLaunchAsk {
            space: Some("work".into()),
            ..ask
        };
        let sent = serde_json::to_vec(&spaced).unwrap();
        let read: AgentLaunchAsk = parse(Tag::AgentLaunch, &sent).unwrap();
        assert_eq!(read.space.as_deref(), Some("work"));
        assert_eq!(read.profile, None);

        let profiled = AgentLaunchAsk {
            profile: Some("codex".into()),
            ..read
        };
        let sent = serde_json::to_vec(&profiled).unwrap();
        assert!(
            String::from_utf8_lossy(&sent).contains(r#""profile":"codex""#),
            "{}",
            String::from_utf8_lossy(&sent)
        );
        let read: AgentLaunchAsk = parse(Tag::AgentLaunch, &sent).unwrap();
        assert_eq!(read.profile.as_deref(), Some("codex"));

        let unknown = br#"{"agent_type":"b","name":"n","prompt":"p","folder":"/f","Prompt":"x"}"#;
        assert!(parse::<AgentLaunchAsk>(Tag::AgentLaunch, unknown).is_err());
        assert!(!asks_a_launch_edit(unknown));
    }

    /// It fails when an ask that changes the start line reads, or is not told apart from any
    /// other ask that does not read; or when an ask with a start profile and a model, the
    /// control, does not read or is taken for an edit.
    #[test]
    fn a_launch_ask_carries_a_profile_and_a_model_and_no_start_line_edit() {
        let plain =
            br#"{"agent_type":"b","name":"n","prompt":"p","folder":"/f","profile":"c","model":"m"}"#;
        let ask: AgentLaunchAsk = parse(Tag::AgentLaunch, plain).unwrap();
        assert_eq!(
            (ask.profile.as_deref(), ask.model.as_deref()),
            (Some("c"), Some("m"))
        );
        assert!(!asks_a_launch_edit(plain));
        assert!(!asks_a_launch_edit(b"not json"));
        for key in LAUNCH_EDIT_KEYS {
            let body =
                format!(r#"{{"agent_type":"b","name":"n","prompt":"p","folder":"/f","{key}":[]}}"#);
            assert!(
                parse::<AgentLaunchAsk>(Tag::AgentLaunch, body.as_bytes()).is_err(),
                "{key} read"
            );
            assert!(asks_a_launch_edit(body.as_bytes()), "{key}");
        }
    }

    /// It fails when an answer is not written with its outcome as a word, or
    /// when an answer loses a field on the way through the wire.
    #[test]
    fn a_launch_answer_names_its_outcome_and_round_trips() {
        let typed = AgentLaunchAnswer::Typed {
            short_id: "k3f9".into(),
            name: "b-ada".into(),
            session: "desktop-57".into(),
            terminal: Some(57),
            words: "w".into(),
        };
        assert_eq!(
            serde_json::to_string(&typed).unwrap(),
            r#"{"outcome":"typed","short_id":"k3f9","name":"b-ada","session":"desktop-57","terminal":57,"words":"w"}"#
        );
        let answers = [
            typed,
            AgentLaunchAnswer::Unknown {
                short_id: "k3f9".into(),
                name: "b-ada".into(),
                session: "desktop-57".into(),
                words: "w".into(),
            },
            AgentLaunchAnswer::Refused {
                code: NOT_HOSTED_CODE.into(),
                words: "w".into(),
            },
            AgentLaunchAnswer::Undone {
                code: "launch-undone".into(),
                words: "w".into(),
                short_id: "k3f9".into(),
                record_removed: true,
                prompt_file_removed: false,
            },
        ];
        for answer in answers {
            let sent = serde_json::to_vec(&answer).unwrap();
            assert_eq!(
                parse::<AgentLaunchAnswer>(Tag::AgentLaunched, &sent).unwrap(),
                answer
            );
        }
    }

    #[test]
    fn a_frame_round_trips_and_a_clean_close_is_not_an_error() {
        let mut buf = Vec::new();
        write_frame(&mut buf, Tag::Output, b"\x1b[31mred\x1b[0m").unwrap();
        let mut r = &buf[..];
        assert_eq!(
            read_frame(&mut r).unwrap(),
            Some((Tag::Output, b"\x1b[31mred\x1b[0m".to_vec()))
        );
        assert!(read_frame(&mut r).unwrap().is_none());
    }

    #[test]
    fn a_replay_larger_than_a_chunk_splits_and_an_empty_one_is_still_a_frame() {
        let replay: Vec<u8> = (0..REPLAY_CHUNK * 5 / 2).map(|i| i as u8).collect();
        let mut buf = Vec::new();
        write_replay(&mut buf, &replay).unwrap();
        let mut r = &buf[..];
        let mut frames = Vec::new();
        while let Some((tag, body)) = read_frame(&mut r).unwrap() {
            assert_eq!(tag, Tag::Replay);
            frames.push(body);
        }
        assert_eq!(frames.len(), 3);
        assert_eq!(frames.concat(), replay);

        let mut buf = Vec::new();
        write_replay(&mut buf, b"").unwrap();
        assert_eq!(
            read_frame(&mut &buf[..]).unwrap(),
            Some((Tag::Replay, vec![]))
        );
    }

    #[test]
    fn a_close_inside_a_frame_and_an_oversized_length_are_refused() {
        let mut buf = Vec::new();
        write_frame(&mut buf, Tag::Input, b"abcdef").unwrap();
        let cut = &buf[..buf.len() - 2];
        assert!(matches!(
            read_frame(&mut &cut[..]),
            Err(ProtoError::Truncated)
        ));
        let huge = [Tag::Output as u8, 0xff, 0xff, 0xff, 0xff];
        assert!(matches!(
            read_frame(&mut &huge[..]),
            Err(ProtoError::TooLarge(_))
        ));
        assert!(matches!(
            read_frame(&mut &[0x7f, 0, 0, 0, 0][..]),
            Err(ProtoError::UnknownTag(0x7f))
        ));
    }
}
