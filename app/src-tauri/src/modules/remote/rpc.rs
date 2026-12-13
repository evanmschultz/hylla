//! Authenticated request/response calls beside the terminal stream: the phone
//! runs the desktop UI and every command it invokes runs here.

mod channel;
mod cmd_fs;
mod cmd_git;
mod cmd_hylla;
mod cmd_misc;
mod cmd_push;
mod events;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "channel and event frames are sent by the units that stream"
    )
)]
mod frames;
mod pty;

pub(crate) use pty::terminal_ended;
#[cfg(test)]
pub(super) use pty::{
    reset as reset_terminals, touched as touched_terminals, viewed_without_a_shell,
};

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::net::SocketAddr;
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};

use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{ConnectInfo, State};
use axum::http::HeaderMap;
use axum::response::Response;
use futures_util::FutureExt;
use hylla_config::Cascade;
use serde_json::{Map, Value};
use sha2::{Digest as _, Sha256};
use tauri::{AppHandle, Runtime};
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{mpsc, Notify, Semaphore};
use tokio::task::JoinSet;

use super::link::{Incoming, SealedSocket};
use super::presence;
use super::server::{upgrade, RemoteError, Revocation, Shared};
use super::share::{self, next_connection, positive, SessionLimits};
use frames::{DesktopFrame, FrameError, PhoneFrame};

/// Bound into the handshake prologue, so a hello for one endpoint never admits
/// on another.
pub(super) const PATH: &str = "/rpc";

/// Commands a paired phone may invoke: exact names, or `prefix|*` for every
/// command of one plugin. Required once a bind is declared.
pub const COMMANDS_KEY: &str = "remote_terminal.commands";
/// Where a person edits [`COMMANDS_KEY`]; a refusal names this, not the key.
pub const COMMANDS_PLACE: &str = "Settings > Pairing > What the phone may start";
/// Frames one connection may have waiting for the phone to read. Required once
/// a bind is declared.
pub const OUTBOUND_FRAMES_KEY: &str = "remote_terminal.outbound_frames";
/// Calls one connection may have running at once. Required once a bind is
/// declared.
pub const CONCURRENT_CALLS_KEY: &str = "remote_terminal.concurrent_calls";

// Post-admission closes travel sealed to a proven phone, so each may say what it is.
const CLOSE_UNSUPPORTED: (u16, &str) = (1003, "unsupported");
const CLOSE_INVALID_FRAME: (u16, &str) = (1007, "invalid_frame");
/// An answer that cannot even be framed as ERR leaves the call unanswerable.
const CLOSE_UNANSWERABLE: (u16, &str) = (1011, "unanswerable");
/// The phone stopped reading; waiting on it would stall whatever produces
/// frames, a PTY included.
const CLOSE_OUTBOUND_FULL: (u16, &str) = (4005, "outbound_full");

#[derive(Debug, Clone, Copy)]
struct CallLimits {
    outbound_frames: usize,
    concurrent_calls: usize,
}

impl CallLimits {
    fn declared(cascade: &Cascade) -> Result<Self, RemoteError> {
        let outbound_frames = positive(cascade, OUTBOUND_FRAMES_KEY)?;
        // Past this the queue cannot be built, and that must refuse the launch
        // rather than panic on the first connection.
        if outbound_frames > Semaphore::MAX_PERMITS {
            return Err(RemoteError::InvalidLimit {
                key: OUTBOUND_FRAMES_KEY,
                value: outbound_frames.to_string(),
                reason: "exceeds the largest queue tokio can build",
            });
        }
        Ok(Self {
            outbound_frames,
            concurrent_calls: positive(cascade, CONCURRENT_CALLS_KEY)?,
        })
    }
}

/// The most bytes one answer frame carries before the answer is held and read
/// in parts. Required once a bind is declared.
pub const REPLY_PART_BYTES_KEY: &str = "remote_terminal.reply_part_bytes";
/// The most answer bytes one connection may hold for the phone to read in
/// parts. Required once a bind is declared.
pub const HELD_REPLY_BYTES_KEY: &str = "remote_terminal.held_reply_bytes";
/// How long a held answer nobody reads is kept. Required once a bind is
/// declared.
pub const HELD_REPLY_IDLE_MS_KEY: &str = "remote_terminal.held_reply_idle_ms";

/// How a large answer is split. Small parts let terminal output and other
/// answers pass between them, and the phone pulls each part, so the desktop
/// never queues more than one part of an answer at a time.
#[derive(Debug, Clone, Copy)]
pub(super) struct PartLimits {
    part_bytes: usize,
    held_bytes: usize,
    idle: std::time::Duration,
    board_start_wait_ms: usize,
}

impl PartLimits {
    fn declared(cascade: &Cascade, max_frame: usize) -> Result<Self, RemoteError> {
        let part_bytes = positive(cascade, REPLY_PART_BYTES_KEY)?;
        // A part must fit one frame beside its tag and id.
        if part_bytes > frames::max_raw_reply(max_frame) {
            return Err(RemoteError::InvalidLimit {
                key: REPLY_PART_BYTES_KEY,
                value: part_bytes.to_string(),
                reason: "exceeds what one frame carries",
            });
        }
        let idle_ms: usize = positive(cascade, HELD_REPLY_IDLE_MS_KEY)?;
        Ok(Self {
            part_bytes,
            held_bytes: positive(cascade, HELD_REPLY_BYTES_KEY)?,
            idle: std::time::Duration::from_millis(u64::try_from(idle_ms).unwrap_or(u64::MAX)),
            board_start_wait_ms: positive(cascade, "remote_terminal.board_start_wait_ms")?,
        })
    }
}

/// Why an answer could not be held or a part could not be read. Each names
/// the declared bound or the token, so the phone's error says what to change.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum PartError {
    Full {
        len: usize,
        held: usize,
        limit: usize,
    },
    Gone {
        token: u32,
    },
    Offset {
        token: u32,
        offset: u64,
        len: usize,
    },
}

impl std::fmt::Display for PartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Full { len, held, limit } => write!(
                f,
                "held_reply_full: this answer is {len} bytes and this phone already has {held} held; {HELD_REPLY_BYTES_KEY} allows {limit} (Settings > Pairing)"
            ),
            Self::Gone { token } => write!(
                f,
                "held_reply_gone: no held answer {token}: it was read to its end, was idle past {HELD_REPLY_IDLE_MS_KEY}, or was never held for this connection"
            ),
            Self::Offset { token, offset, len } => write!(
                f,
                "held_reply_offset: offset {offset} is past the {len} bytes of held answer {token}"
            ),
        }
    }
}

struct HeldReply {
    body: Vec<u8>,
    touched: std::time::Instant,
}

/// One connection's answers waiting to be read in parts. Dropped with the
/// connection, so a phone that goes away leaves nothing held.
struct Held {
    limits: PartLimits,
    /// Set once the phone said it reads split answers ([`SPLIT_ACCEPT_CMD`]).
    /// Until then every answer goes whole, as to a phone built before splits,
    /// which would drop the link on a frame kind it does not know.
    accepted: std::sync::atomic::AtomicBool,
    inner: Mutex<HeldInner>,
}

#[derive(Default)]
struct HeldInner {
    next: u32,
    bytes: usize,
    replies: HashMap<u32, HeldReply>,
}

impl HeldInner {
    fn drop_idle(&mut self, idle: std::time::Duration) {
        let now = std::time::Instant::now();
        let mut freed = 0;
        self.replies.retain(|_, reply| {
            let keep = now.duration_since(reply.touched) < idle;
            if !keep {
                freed += reply.body.len();
            }
            keep
        });
        self.bytes -= freed;
    }
}

impl Held {
    fn new(limits: PartLimits) -> Self {
        Self {
            limits,
            accepted: std::sync::atomic::AtomicBool::new(false),
            inner: Mutex::default(),
        }
    }

    fn accept(&self) {
        self.accepted
            .store(true, std::sync::atomic::Ordering::Release);
    }

    fn accepted(&self) -> bool {
        self.accepted.load(std::sync::atomic::Ordering::Acquire)
    }

    fn hold(&self, body: Vec<u8>) -> Result<u32, PartError> {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.drop_idle(self.limits.idle);
        if inner.bytes + body.len() > self.limits.held_bytes {
            return Err(PartError::Full {
                len: body.len(),
                held: inner.bytes,
                limit: self.limits.held_bytes,
            });
        }
        let token = inner.next;
        inner.next = inner.next.wrapping_add(1);
        inner.bytes += body.len();
        inner.replies.insert(
            token,
            HeldReply {
                body,
                touched: std::time::Instant::now(),
            },
        );
        Ok(token)
    }

    /// A reader can give back the space for an unfinished answer on its own connection.
    fn cancel(&self, token: u32) {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(reply) = inner.replies.remove(&token) {
            inner.bytes -= reply.body.len();
        }
    }

    /// Older phones release on the last byte. A reader that requests explicit
    /// release can ask for the last part again until it has checked the hash.
    fn part(
        &self,
        token: u32,
        offset: u64,
        keep_until_release: bool,
    ) -> Result<Vec<u8>, PartError> {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.drop_idle(self.limits.idle);
        let reply = inner
            .replies
            .get_mut(&token)
            .ok_or(PartError::Gone { token })?;
        let len = reply.body.len();
        let start = usize::try_from(offset)
            .ok()
            .filter(|start| *start <= len)
            .ok_or(PartError::Offset { token, offset, len })?;
        let end = len.min(start.saturating_add(self.limits.part_bytes));
        let part = reply.body[start..end].to_vec();
        reply.touched = std::time::Instant::now();
        if end == len && !keep_until_release {
            inner.replies.remove(&token);
            inner.bytes -= len;
        }
        Ok(part)
    }

    /// The frame that answers call `id` with `reply`: whole when it fits one
    /// part, else held and announced as a split. Never refused for its size
    /// alone; refused loudly only past the declared ceiling of held bytes. A
    /// phone that has not accepted splits gets every answer whole, because a
    /// split frame would end its link; one larger than a frame cannot reach it
    /// at all, and is refused by name ([`NEEDS_SPLIT`]).
    fn frame_for(&self, id: u32, reply: Reply, max_frame: usize) -> DesktopFrame {
        if !self.accepted() {
            let whole = match reply {
                Reply::Json(value) => DesktopFrame::OkJson { id, value },
                Reply::Raw(bytes) => DesktopFrame::OkRaw { id, bytes },
            };
            return match whole.encode_within(max_frame) {
                Ok(_) => whole,
                Err(e) => {
                    log::warn!(
                        "remote rpc: call id={id} needs a split this phone never accepted: {e}"
                    );
                    DesktopFrame::Error {
                        id,
                        message: format!("{NEEDS_SPLIT}: {e}. {NEEDS_SPLIT_WHY}"),
                    }
                }
            };
        }
        let (kind, body) = match reply {
            Reply::Json(value) => match serde_json::to_vec(&value) {
                Ok(text) if text.len() > self.limits.part_bytes => (frames::SplitKind::Json, text),
                Ok(_) => return DesktopFrame::OkJson { id, value },
                Err(e) => {
                    return DesktopFrame::Error {
                        id,
                        message: e.to_string(),
                    }
                }
            },
            Reply::Raw(bytes) if bytes.len() > self.limits.part_bytes => {
                (frames::SplitKind::Raw, bytes)
            }
            Reply::Raw(bytes) => return DesktopFrame::OkRaw { id, bytes },
        };
        let sha256: String = Sha256::digest(&body)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let wide = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
        let total_bytes = wide(body.len());
        match self.hold(body) {
            Ok(token) => DesktopFrame::OkSplit {
                id,
                split: frames::Split {
                    token,
                    kind,
                    total_bytes,
                    part_bytes: wide(self.limits.part_bytes),
                    sha256,
                },
            },
            Err(e) => {
                log::warn!("remote rpc: call id={id} not held: {e}");
                DesktopFrame::Error {
                    id,
                    message: e.to_string(),
                }
            }
        }
    }
}

/// The error an answer larger than one frame gets when the phone never said
/// it reads split answers: a phone app built before splits.
const NEEDS_SPLIT: &str = "reply_needs_split";
/// What that phone is told, and the open question it rests on.
const NEEDS_SPLIT_WHY: &str = "This phone app does not read answers sent in parts \
     (it never called rpc_split_accept), so an answer this large cannot reach it: update the \
     phone app. Whether a phone app older than the desktop is owed these answers is an open \
     question for the developer (board sync: old-phone compatibility).";

/// The call that reads one part of a held answer.
const PART_CMD: &str = "rpc_part";
const CANCEL_PARTS_CMD: &str = "rpc_parts_cancel";

/// The call a phone makes, first on a connection, to say it reads split
/// answers. Answered with the part size; taken before any later call on the
/// connection is read, so every answer after it may be split.
const SPLIT_ACCEPT_CMD: &str = "rpc_split_accept";
const BOARD_READ_CMD: &str = "hylla_kanban_board_since";

/// True for the calls that belong to the link itself rather than to a
/// command: they read or shape only answers to calls the allowlist already
/// let through, on the same connection, so no list can leave an answer
/// unreadable.
fn link_own(cmd: &str) -> bool {
    matches!(
        cmd,
        PART_CMD | CANCEL_PARTS_CMD | SPLIT_ACCEPT_CMD | ROUTES_CMD
    )
}

/// The call a phone makes once admitted to learn where to dial this desktop
/// next time: its own routes' addresses, preferred first. Belongs to the link:
/// it names only addresses the phone may already dial, for the phone asking.
pub(super) const ROUTES_CMD: &str = "rpc_routes";

/// `rpc_routes`: `{addrs: ["ip:port", …]}` for the calling device. Empty while
/// nothing is known, which the phone reads as "keep what you have".
fn register_routes<R: Runtime>(table: &mut Table, app: &AppHandle<R>) {
    let app = app.clone();
    table.add(ROUTES_CMD, move |_: Args, out: Outbound| {
        let app = app.clone();
        async move {
            let addrs: Vec<String> = match (
                tauri::Manager::try_state::<crate::phone_link::RouteBook>(&app),
                out.device.as_deref(),
            ) {
                (Some(book), Some(id)) => book
                    .for_device(id)
                    .iter()
                    .map(ToString::to_string)
                    .collect(),
                _ => Vec::new(),
            };
            Ok(Reply::Json(serde_json::json!({ "addrs": addrs })))
        }
    });
}

/// `rpc_part { token, offset }`: one part of an answer this connection holds,
/// as raw bytes. Reads nothing another connection holds.
fn register_parts(table: &mut Table) {
    table.add(CANCEL_PARTS_CMD, |args: Args, out: Outbound| async move {
        let Args::Json(map) = args else {
            return Err("rpc_parts_cancel expects a token".to_owned());
        };
        let token = map
            .get("token")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| "rpc_parts_cancel expects an unsigned 32-bit token".to_owned())?;
        out.held.cancel(token);
        Ok(Reply::Json(Value::Null))
    });
    table.add(PART_CMD, |args: Args, out: Outbound| async move {
        let Args::Json(map) = args else {
            return Err("`rpc_part` takes {token, offset}, not a raw body".to_owned());
        };
        let field = |key: &str| {
            map.get(key).and_then(Value::as_u64).ok_or_else(|| {
                format!("invalid args `{key}` for command `rpc_part`: not an unsigned integer")
            })
        };
        let token = u32::try_from(field("token")?)
            .map_err(|_| "invalid args `token` for command `rpc_part`: not a u32".to_owned())?;
        out.held
            .part(
                token,
                field("offset")?,
                map.get("keep_until_release") == Some(&Value::Bool(true)),
            )
            .map(Reply::Raw)
            .map_err(|e| e.to_string())
    });
    // The flag itself is set by the serve loop as the call is read, so it
    // holds for every call read after; this answers it.
    table.add(SPLIT_ACCEPT_CMD, |_: Args, out: Outbound| async move {
        out.held.accept();
        Ok(Reply::Json(serde_json::json!({
            "part_bytes": out.held.limits.part_bytes,
            "max_frame": out.max_frame,
            "explicit_release": true,
            "board_start_wait_ms": out.held.limits.board_start_wait_ms,
        })))
    });
}

/// Where a connection's frames wait for the phone. Pushing never waits, so a
/// producer is never held by a phone that stopped reading: a full queue ends
/// the connection instead.
#[derive(Clone)]
pub(super) struct Outbound {
    frames: mpsc::Sender<Vec<u8>>,
    ending: Arc<Ending>,
    /// Names this connection wherever it holds something another may ask about.
    connection: u64,
    /// That phone's enrolled id, read when the connection was admitted; `None`
    /// only for a phone unenrolled between its admission and that read.
    device: Option<String>,
    /// Answers waiting to be read in parts, this connection's alone.
    held: Arc<Held>,
    /// The declared frame bound; no frame pushed here is larger.
    max_frame: usize,
}

#[derive(Default)]
struct Ending {
    /// The first reason wins; later ones describe the same collapse.
    reason: Mutex<Option<(u16, &'static str)>>,
    notify: Notify,
}

#[derive(Debug)]
pub(super) enum PushError {
    Unframable(FrameError),
    /// The connection is ending; nothing more reaches the phone.
    Closed,
}

impl Outbound {
    fn new(
        bound: usize,
        max_frame: usize,
        parts: PartLimits,
        device: Option<String>,
    ) -> (Self, mpsc::Receiver<Vec<u8>>) {
        let (frames, queued) = mpsc::channel(bound);
        let ending = Arc::default();
        let connection = next_connection();
        (
            Self {
                frames,
                ending,
                connection,
                device,
                held: Arc::new(Held::new(parts)),
                max_frame,
            },
            queued,
        )
    }

    /// The most bytes one raw answer should carry so it travels as one frame:
    /// one part once the phone reads split answers, else one whole frame.
    pub(super) fn reply_room(&self) -> usize {
        if self.held.accepted() {
            self.held.limits.part_bytes
        } else {
            frames::max_raw_reply(self.max_frame)
        }
    }

    pub(super) fn push(&self, frame: &DesktopFrame) -> Result<(), PushError> {
        let bytes = frame
            .encode_within(self.max_frame)
            .map_err(PushError::Unframable)?;
        match self.frames.try_send(bytes) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) => {
                self.end(CLOSE_OUTBOUND_FULL);
                Err(PushError::Closed)
            }
            Err(TrySendError::Closed(_)) => Err(PushError::Closed),
        }
    }

    fn end(&self, reason: (u16, &'static str)) {
        let mut slot = self
            .ending
            .reason
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if slot.is_none() {
            log::warn!("remote rpc: closing the connection: {}", reason.1);
            *slot = Some(reason);
            self.ending.notify.notify_one();
        }
    }

    /// Only the serve loop waits here: `notify_one` wakes a single waiter.
    async fn ended(&self) -> (u16, &'static str) {
        loop {
            self.ending.notify.notified().await;
            let reason = *self
                .ending
                .reason
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(reason) = reason {
                return reason;
            }
        }
    }
}

/// What the phone sent with the command.
#[allow(
    dead_code,
    reason = "each group's arms read the shapes their commands take"
)]
#[derive(Clone, PartialEq)]
enum Args {
    Json(Map<String, Value>),
    Raw {
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    },
}

#[allow(
    dead_code,
    reason = "raw replies are built by the groups whose commands return bytes"
)]
#[derive(Clone)]
enum Reply {
    Json(Value),
    Raw(Vec<u8>),
}

type ArmFuture = Pin<Box<dyn Future<Output = Result<Reply, String>> + Send>>;
/// `Outbound` carries the call's CH and EVENT frames, which may outlive its answer.
type Arm = Box<dyn Fn(Args, Outbound) -> ArmFuture + Send + Sync>;

/// Filled by each group's `register`, so adding a command never edits this file.
#[derive(Default)]
struct Table {
    arms: HashMap<&'static str, Arm>,
}

impl Table {
    fn add<F, Fut>(&mut self, cmd: &'static str, arm: F)
    where
        F: Fn(Args, Outbound) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Reply, String>> + Send + 'static,
    {
        let previous = self
            .arms
            .insert(cmd, Box::new(move |args, out| Box::pin(arm(args, out))));
        // Two arms for one name means one of them silently never runs.
        assert!(
            previous.is_none(),
            "rpc command {cmd:?} is registered twice"
        );
    }
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Declared {
    Many(Vec<String>),
    Listed(String),
}

#[derive(Debug)]
struct Allowlist {
    exact: HashSet<String>,
    /// Each ends in `|`, so `plugin:fs|*` never admits `plugin:fsx|read`.
    prefixes: Vec<String>,
}

impl Allowlist {
    fn declared(cascade: &Cascade) -> Result<Self, RemoteError> {
        let declared = cascade
            .resolve_optional::<Declared>(COMMANDS_KEY)
            .map_err(RemoteError::Config)?
            .ok_or(RemoteError::Undeclared { key: COMMANDS_KEY })?
            .value;
        let entries = match declared {
            Declared::Many(list) => list,
            Declared::Listed(text) => text.split(',').map(str::to_owned).collect(),
        };
        let mut allow = Self {
            exact: HashSet::new(),
            prefixes: Vec::new(),
        };
        for entry in entries {
            let entry = entry.trim();
            let invalid = |reason| RemoteError::InvalidLimit {
                key: COMMANDS_KEY,
                value: entry.to_owned(),
                reason,
            };
            if entry.is_empty() {
                return Err(invalid("empty entry"));
            }
            match entry.strip_suffix("|*") {
                Some(prefix) if !prefix.is_empty() && !prefix.contains('*') => {
                    allow.prefixes.push(format!("{prefix}|"));
                }
                Some(_) => return Err(invalid("a `|*` pattern needs a plain prefix")),
                None if entry.contains('*') => {
                    return Err(invalid("`*` is only allowed as a trailing `|*`"))
                }
                None => {
                    allow.exact.insert(entry.to_owned());
                }
            }
        }
        Ok(allow)
    }

    fn admits(&self, cmd: &str) -> bool {
        self.exact.contains(cmd)
            || self
                .prefixes
                .iter()
                .any(|p| cmd.len() > p.len() && cmd.starts_with(p.as_str()))
    }
}

/// The declared allowlist over the compiled arms. Built before the socket is
/// bound, so a bad declaration refuses the launch rather than a later call.
pub(super) struct Dispatcher {
    allow: Allowlist,
    arms: HashMap<&'static str, Arm>,
    limits: CallLimits,
    parts: PartLimits,
    max_frame: usize,
}

impl std::fmt::Debug for Dispatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dispatcher")
            .field("allow", &self.allow)
            .field("arms", &self.arms.len())
            .field("limits", &self.limits)
            .field("parts", &self.parts)
            .field("max_frame", &self.max_frame)
            .finish()
    }
}

impl Dispatcher {
    pub(super) fn declared<R: Runtime>(
        cascade: &Cascade,
        app: &AppHandle<R>,
    ) -> Result<Self, RemoteError> {
        let allow = Allowlist::declared(cascade)?;
        let limits = CallLimits::declared(cascade)?;
        let max_frame = super::server::declared_max_frame(cascade)?;
        let parts = PartLimits::declared(cascade, max_frame)?;
        let session_limits = SessionLimits::declared(cascade)?;
        let mut table = Table::default();
        register_parts(&mut table);
        register_routes(&mut table, app);
        channel::register(&mut table, app);
        cmd_fs::register(&mut table, app);
        cmd_git::register(&mut table, app);
        cmd_hylla::register(&mut table, app);
        cmd_misc::register(&mut table, app);
        cmd_push::register(&mut table, app);
        events::register(&mut table, app);
        pty::register(&mut table, app, session_limits);
        Ok(Self {
            allow,
            arms: table.arms,
            limits,
            parts,
            max_frame,
        })
    }

    async fn dispatch(&self, cmd: &str, args: Args, out: Outbound) -> Result<Reply, String> {
        if !link_own(cmd) && !self.allow.admits(cmd) {
            return Err(format!("{cmd:?} is not declared in {COMMANDS_PLACE}"));
        }
        let Some(arm) = self.arms.get(cmd) else {
            return Err(format!(
                "{cmd:?} is declared in {COMMANDS_PLACE} but is not yet remotable"
            ));
        };
        arm(args, out).await
    }
}

/// Runs `cmd` with `args` through the arm a phone's call reaches, as a call
/// runs once its frame is read, and returns what the phone is answered. For a
/// test outside this module that runs a phone's write on a runtime of its own.
/// The caller holds [`testing::fresh`](super::testing::fresh): the call takes
/// a connection number from the shared counter.
#[cfg(all(test, unix))]
pub(crate) async fn phone_call<R: Runtime>(
    app: &AppHandle<R>,
    cmd: &str,
    args: Map<String, Value>,
) -> Result<Value, String> {
    let mut table = Table::default();
    cmd_hylla::register(&mut table, app);
    let arm = table
        .arms
        .get(cmd)
        .ok_or_else(|| format!("{cmd:?} has no arm in the hylla group"))?;
    let (out, _queued) = Outbound::new(1, frames::shipped_max_frame(), tests::parts(), None);
    match arm(Args::Json(args), out).await? {
        Reply::Json(value) => Ok(value),
        Reply::Raw(_) => Err(format!("{cmd:?} answered raw bytes")),
    }
}

/// One call, start to answer. A panicking arm still answers, so the phone's
/// promise for that id never hangs.
async fn run_call(rpc: Arc<Dispatcher>, call: PhoneFrame, out: Outbound) {
    let (id, cmd, args) = match call {
        PhoneFrame::Call { id, cmd, args } => (id, cmd, Args::Json(args)),
        PhoneFrame::CallRaw {
            id,
            cmd,
            headers,
            body,
        } => (id, cmd, Args::Raw { headers, body }),
    };
    let outcome = AssertUnwindSafe(rpc.dispatch(&cmd, args, out.clone()))
        .catch_unwind()
        .await
        .unwrap_or_else(|_| Err(format!("{cmd:?} panicked on the desktop")));
    answer(&out, id, outcome);
}

pub(super) async fn handle(
    State(shared): State<Arc<Shared>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    axum::Extension(super::server::Arrived(arrived)): axum::Extension<super::server::Arrived>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    upgrade(
        shared,
        (peer, arrived),
        &headers,
        ws,
        PATH,
        |socket, shared, revocation| serve(socket, shared.rpc.clone(), revocation),
    )
}

/// How the loop ended. The socket is dealt with AFTER `calls` is dropped: the
/// closing handshake waits on the phone, and a cancelled call must not stay
/// alive for that wait.
enum LastWord {
    Close((u16, &'static str)),
    /// The phone closed; complete its handshake.
    Finish,
    /// Nothing left to say, and nobody left to say it to.
    Quiet,
}

/// Each PTY's writes in the order the phone sent them. A phone sends every
/// keystroke as its own call without waiting for the answer, and calls run side
/// by side, so a slow write's successor would otherwise reach the shell first.
#[derive(Default)]
struct WriteOrder(HashMap<u32, tokio::sync::oneshot::Receiver<()>>);

impl WriteOrder {
    /// For a `pty_write`: the write before it on the same PTY, if any, and the
    /// sender whose drop tells the next one this write is over.
    fn place(
        &mut self,
        call: &PhoneFrame,
    ) -> Option<(
        Option<tokio::sync::oneshot::Receiver<()>>,
        tokio::sync::oneshot::Sender<()>,
    )> {
        let PhoneFrame::CallRaw { cmd, headers, .. } = call else {
            return None;
        };
        if cmd != "pty_write" {
            return None;
        }
        let id = pty::written_pty(headers)?;
        let (over, next) = tokio::sync::oneshot::channel();
        Some((self.0.insert(id, next), over))
    }
}

struct BoardWaiter {
    id: u32,
    args: Args,
    until: tokio::time::Instant,
    in_snapshot: bool,
}

const BOARD_TIMEOUT: &str = "The board took too long to answer.";

enum BoardCompletion {
    Snapshot(Result<Reply, String>),
    TimedOut,
}

/// A caller's wait ends independently of the computation warming the board cache.
/// Only this connection owns the task; no finished reply is cached here.
#[derive(Default)]
struct BoardCalls {
    task: JoinSet<BoardCompletion>,
    waiting: Vec<BoardWaiter>,
}

impl BoardCalls {
    fn expire(&mut self, out: &Outbound) {
        let now = tokio::time::Instant::now();
        self.waiting.retain(|w| {
            if w.until > now {
                return true;
            }
            answer(out, w.id, Err(BOARD_TIMEOUT.into()));
            false
        });
    }

    fn admit(&mut self, id: u32, args: Args, rpc: &Arc<Dispatcher>, out: &Outbound) {
        // Reap a completed computation before admitting a new caller so an
        // earlier hard timeout cannot discard the new request.
        if let Some(result) = self.task.try_join_next() {
            self.finish(result, rpc, out);
        }
        self.expire(out);
        if self.waiting.len() >= rpc.limits.concurrent_calls {
            answer(
                out,
                id,
                Err("Too many board requests are waiting. Try again.".into()),
            );
            return;
        }
        let until = tokio::time::Instant::now()
            + std::time::Duration::from_millis(rpc.parts.board_start_wait_ms as u64);
        self.waiting.push(BoardWaiter {
            id,
            args,
            until,
            in_snapshot: false,
        });
        self.start(rpc, out);
    }

    fn start(&mut self, rpc: &Arc<Dispatcher>, out: &Outbound) {
        if !self.task.is_empty() {
            return;
        }
        let Some(first) = self.waiting.first() else {
            return;
        };
        let args = first.args.clone();
        // A later request can follow an acknowledged write, even with identical arguments.
        for waiter in &mut self.waiting {
            waiter.in_snapshot = waiter.args == args;
        }
        let limit = std::time::Duration::from_millis(
            (rpc.parts.board_start_wait_ms as u64).saturating_mul(4),
        );
        let (rpc, out) = (rpc.clone(), out.clone());
        self.task.spawn(async move {
            match tokio::time::timeout(limit, rpc.dispatch(BOARD_READ_CMD, args, out)).await {
                Ok(result) => BoardCompletion::Snapshot(result),
                Err(_) => BoardCompletion::TimedOut,
            }
        });
    }

    fn finish(
        &mut self,
        result: Result<BoardCompletion, tokio::task::JoinError>,
        rpc: &Arc<Dispatcher>,
        out: &Outbound,
    ) {
        self.expire(out);
        let result = match result {
            Ok(BoardCompletion::TimedOut) => {
                for waiter in self.waiting.drain(..) {
                    answer(out, waiter.id, Err(BOARD_TIMEOUT.into()));
                }
                return;
            }
            Ok(BoardCompletion::Snapshot(result)) => result,
            Err(_) => Err(format!("{BOARD_READ_CMD:?} ended on the desktop")),
        };
        let mut ids = Vec::new();
        self.waiting.retain(|w| {
            if !w.in_snapshot {
                return true;
            }
            ids.push(w.id);
            false
        });
        // Each split reserves held bytes: give the newest waiter first claim.
        let mut newest_first = ids.into_iter().rev();
        if let Some(oldest) = newest_first.next_back() {
            for id in newest_first {
                answer(out, id, result.clone());
            }
            answer(out, oldest, result);
        }
        self.expire(out);
        self.start(rpc, out);
    }
}

/// Each call runs as its own task and answers by id when it finishes. Leaving
/// the loop drops `calls`, which aborts whatever is still running.
async fn serve(mut socket: SealedSocket, rpc: Arc<Dispatcher>, mut revocation: Revocation) {
    let device = revocation.device();
    let (out, mut queued) = Outbound::new(
        rpc.limits.outbound_frames,
        rpc.max_frame,
        rpc.parts,
        device.as_ref().map(|(id, _)| id.clone()),
    );
    let (device_id, label) = device.unwrap_or_default();
    // Held for the whole loop and released with it, never across the closing
    // handshake: a connection may not be listed as present while it is only
    // waiting for a phone that has already been told it is over.
    let present = presence::join(presence::LiveConnection {
        connection: out.connection,
        device_id,
        label,
    });
    if let Some(key) = out.device.as_deref() {
        share::device_back(key, out.connection);
    }
    let mut calls = JoinSet::new();
    let mut boards = BoardCalls::default();
    let mut writes = WriteOrder::default();
    let last = loop {
        let admit = calls.len() < rpc.limits.concurrent_calls;
        // Unbiased, so streamed output never starves the phone's input and a
        // busy phone never starves the output.
        let deadline = boards.waiting.iter().map(|w| w.until).min();
        let traffic = async {
            tokio::select! {
                Some(result) = boards.task.join_next() => Step::BoardDone(result),
                () = async { if let Some(at) = deadline { tokio::time::sleep_until(at).await; } }, if deadline.is_some() => Step::BoardDeadline,
                Some(bytes) = queued.recv() => Step::Send(bytes),
                Some(finished) = calls.join_next() => Step::Finished(finished),
                // Past the limit the phone's next frame waits unread.
                incoming = socket.recv(), if admit => Step::Received(incoming),
            }
        };
        let step = tokio::select! {
            biased;
            ended = revocation.revoked() => break LastWord::Close(ended.close()),
            reason = out.ended() => break LastWord::Close(reason),
            step = traffic => step,
        };
        let incoming = match step {
            Step::Send(bytes) => {
                // A phone that stops reading stalls this send; revocation and
                // a full queue must still end the connection meanwhile.
                let sent = tokio::select! {
                    biased;
                    _ = revocation.revoked() => break LastWord::Quiet,
                    _ = out.ended() => break LastWord::Quiet,
                    sent = socket.send(&bytes) => sent,
                };
                if sent.is_err() {
                    break LastWord::Quiet;
                }
                continue;
            }
            Step::BoardDone(result) => {
                boards.finish(result, &rpc, &out);
                continue;
            }
            Step::BoardDeadline => {
                boards.expire(&out);
                continue;
            }
            Step::Finished(finished) => {
                if let Err(e) = finished {
                    log::debug!("remote rpc: a call ended unanswered: {e}");
                }
                continue;
            }
            Step::Received(incoming) => incoming,
        };
        let bytes = match incoming {
            Incoming::Frame(bytes) => bytes,
            Incoming::Unsupported => break LastWord::Close(CLOSE_UNSUPPORTED),
            Incoming::Closed => break LastWord::Finish,
            Incoming::Gone => break LastWord::Quiet,
        };
        let call = match PhoneFrame::decode_within(&bytes, rpc.max_frame) {
            Ok(call) => call,
            Err(e) => {
                log::debug!("remote rpc: refused a frame: {e}");
                break LastWord::Close(CLOSE_INVALID_FRAME);
            }
        };
        // Taken as the call is read, before any later one: calls run side by
        // side, and an answer to the next call may already be a split.
        if matches!(&call, PhoneFrame::Call { cmd, .. } if cmd == SPLIT_ACCEPT_CMD) {
            out.held.accept();
        }
        let call = match call {
            PhoneFrame::Call { id, cmd, args } if cmd == BOARD_READ_CMD => {
                boards.admit(id, Args::Json(args), &rpc, &out);
                continue;
            }
            PhoneFrame::CallRaw {
                id,
                cmd,
                headers,
                body,
            } if cmd == BOARD_READ_CMD => {
                boards.admit(id, Args::Raw { headers, body }, &rpc, &out);
                continue;
            }
            other => other,
        };
        let (before, over) = writes.place(&call).unzip();
        let (rpc, out) = (rpc.clone(), out.clone());
        calls.spawn(async move {
            if let Some(before) = before.flatten() {
                // A write that ended unanswered is over all the same; only
                // that it is over matters here.
                let _ = before.await;
            }
            run_call(rpc, call, out).await;
            drop(over);
        });
    };
    drop(boards);
    drop(calls);
    drop(present);
    match last {
        LastWord::Close(reason) => socket.close(reason).await,
        LastWord::Finish => socket.finish().await,
        LastWord::Quiet => {}
    }
}

enum Step {
    BoardDone(Result<BoardCompletion, tokio::task::JoinError>),
    BoardDeadline,
    Send(Vec<u8>),
    Finished(Result<(), tokio::task::JoinError>),
    Received(Incoming),
}

/// A reply larger than one part is held and read by the phone in parts; one
/// that still cannot be framed reaches the phone as ERR on its call id.
fn answer(out: &Outbound, id: u32, outcome: Result<Reply, String>) {
    let frame = match outcome {
        Ok(reply) => out.held.frame_for(id, reply, out.max_frame),
        Err(message) => DesktopFrame::Error { id, message },
    };
    let Err(PushError::Unframable(e)) = out.push(&frame) else {
        // Closed means the connection is already ending with its own reason.
        return;
    };
    log::debug!("remote rpc: call id={id} answered with ERR: {e}");
    let fallback = DesktopFrame::Error {
        id,
        message: e.to_string(),
    };
    if let Err(PushError::Unframable(_)) = out.push(&fallback) {
        out.end(CLOSE_UNANSWERABLE);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::net::SocketAddr;
    use std::sync::atomic::Ordering;
    use std::sync::Arc;
    use std::time::Duration;

    use hylla_config::{Cascade, Layer};
    use hylla_remote_link::handshake::StaticKeypair;
    use sha2::Digest as _;

    use super::frames::{DesktopFrame, PhoneFrame};
    use super::{
        CallLimits, Dispatcher, Outbound, Reply, Table, COMMANDS_KEY, COMMANDS_PLACE,
        CONCURRENT_CALLS_KEY, OUTBOUND_FRAMES_KEY, PATH,
    };
    use crate::modules::pty::test_support::{Flood, REDRAWN_AT_ITS_SIZE};
    use crate::modules::remote::auth::OriginAllowList;
    use crate::modules::remote::mock_app_handle;
    use crate::modules::remote::server::{
        declared_buckets, declared_keystrokes, router, serve, Admission, Shared,
    };
    use crate::modules::remote::share::SessionLimits;
    use crate::modules::remote::testing::{self, Phone, Served};

    type Ws = Phone;
    type RemoteServer = Served;

    const ORIGIN: &str = "tauri://localhost";
    const COMMANDS_ENV: &str = "HYLLA_REMOTE_TERMINAL__COMMANDS";

    const BOUNDS: [(&str, &str); 2] = [
        ("HYLLA_REMOTE_TERMINAL__OUTBOUND_FRAMES", "256"),
        ("HYLLA_REMOTE_TERMINAL__CONCURRENT_CALLS", "8"),
    ];

    /// Long enough that a test's own pauses never move control by accident;
    /// a test about the switch declares its own.
    const HOLD_MS: &str = "5000";
    /// For a test that is not about control yet has the desktop type into a
    /// terminal a phone just opened: the opener's hold refuses that keystroke,
    /// so the hold is short and the desktop tries again.
    const SHORT_HOLD_MS: &str = "100";

    /// The desktop typing `bytes` into `pty` as a person does: refused inside
    /// another device's opener hold, it tries again until the hold is over.
    async fn desktop_types(pty: u32, bytes: &[u8]) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            match crate::modules::pty::test_support::desktop_write(pty, bytes) {
                Ok(()) => return,
                Err(held)
                    if held.starts_with("session_held:")
                        && tokio::time::Instant::now() < deadline =>
                {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                Err(e) => panic!("the desktop could not type into pty {pty}: {e}"),
            }
        }
    }
    /// The shipped part size, so the split tests measure what ships.
    const PART_BYTES: &str = "262144";
    /// Room for the largest answer the split tests send, ten frames.
    const HELD_BYTES: &str = "67108864";

    /// The shipped frame bound, as the fixture declares it.
    const MAX_FRAME_BYTES: &str = "4194304";

    /// Past the [`STOPPED_AT_MOST`] a late-run test keeps its program
    /// stopped, so the repaint still holds the taller size when the program
    /// goes on, and well short of `next`'s 15 s, so a repaint that never
    /// ends fails as silence. A test whose program answers waits no longer.
    const REPAINT_WAIT_LIMIT_MS: &str = "10000";

    /// The declared frame bound, as a unit outside a served link sees it.
    pub(super) fn max_frame() -> usize {
        super::super::server::declared_max_frame(&declaration(None)).expect("a declared bound")
    }

    /// The declared session limits, as a unit outside a served link sees them.
    pub(super) fn session_limits() -> SessionLimits {
        SessionLimits::declared(&declaration(None)).expect("the session limits")
    }

    /// The declared part bounds, as a unit outside a served link sees them.
    pub(super) fn parts() -> super::PartLimits {
        super::PartLimits::declared(&declaration(None), max_frame()).expect("declared parts")
    }

    fn declaration(commands: Option<&str>) -> Cascade {
        declared_with(commands, &BOUNDS)
    }

    fn declared_with(commands: Option<&str>, bounds: &[(&'static str, &'static str)]) -> Cascade {
        declared_holding(commands, bounds, HOLD_MS)
    }

    fn declared_holding(
        commands: Option<&str>,
        bounds: &[(&'static str, &'static str)],
        typing_hold_ms: &str,
    ) -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(Layer::from_pairs(
            [
                ("HYLLA_REMOTE_TERMINAL__BIND", "127.0.0.1:0"),
                ("HYLLA_REMOTE_TERMINAL__ORIGINS", ORIGIN),
                ("HYLLA_REMOTE_TERMINAL__REPLAY_RING_BYTES", "65536"),
                ("HYLLA_REMOTE_TERMINAL__BROADCAST_CHUNKS", "64"),
                ("HYLLA_REMOTE_TERMINAL__OSC_SELECTORS", "0,2,8"),
                ("HYLLA_REMOTE_TERMINAL__OSC_MAX_BYTES", "4096"),
                ("HYLLA_REMOTE_TERMINAL__REPLY_HOLD_MAX", "64"),
                ("HYLLA_REMOTE_TERMINAL__PENDING_HANDSHAKES", "8"),
                ("HYLLA_REMOTE_TERMINAL__HANDSHAKES_PER_SOURCE", "64"),
                ("HYLLA_REMOTE_TERMINAL__HANDSHAKE_WINDOW_SECS", "60"),
                ("HYLLA_REMOTE_TERMINAL__FAILED_AUTHS_BEFORE_REVOKE", "3"),
                ("HYLLA_REMOTE_TERMINAL__RECORD_BUCKETS", "64,256,1024,65519"),
                ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_TICK_MS", "1"),
                ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_CHAFF_MIN_MS", "2"),
                ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_CHAFF_MAX_MS", "5"),
                ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_RECORD_BYTES", "256"),
                ("HYLLA_REMOTE_TERMINAL__TYPING_HOLD_MS", typing_hold_ms),
                ("HYLLA_REMOTE_TERMINAL__TYPING_WAIT_LIMIT_MS", "10000"),
                ("HYLLA_REMOTE_TERMINAL__TYPING_QUEUE_MAX", "256"),
                ("HYLLA_REMOTE_TERMINAL__REPAINT_HOLD_MS", "50"),
                (
                    "HYLLA_REMOTE_TERMINAL__REPAINT_WAIT_LIMIT_MS",
                    REPAINT_WAIT_LIMIT_MS,
                ),
                ("HYLLA_REMOTE_TERMINAL__MAX_FRAME_BYTES", MAX_FRAME_BYTES),
                ("HYLLA_REMOTE_TERMINAL__REPLY_PART_BYTES", PART_BYTES),
                ("HYLLA_REMOTE_TERMINAL__HELD_REPLY_BYTES", HELD_BYTES),
                ("HYLLA_REMOTE_TERMINAL__HELD_REPLY_IDLE_MS", "60000"),
                ("HYLLA_REMOTE_TERMINAL__BOARD_START_WAIT_MS", "60000"),
            ]
            .into_iter()
            .chain(bounds.iter().copied())
            .chain(commands.map(|c| (COMMANDS_ENV, c)))
            .map(|(k, v)| (k.to_owned(), v.to_owned())),
        ));
        cascade
    }

    async fn start(commands: Option<&str>) -> Result<Option<RemoteServer>, String> {
        testing::serve(&declaration(commands), &mock_app_handle())
            .await
            .map_err(|e| e.to_string())
    }

    /// A phone freshly PAIRed on `/rpc`.
    async fn phone(server: &RemoteServer) -> Ws {
        Phone::pair(server, PATH).await
    }

    #[derive(Debug, Clone, PartialEq)]
    enum Answer {
        Frame(DesktopFrame),
        Closed(u16, String),
        Other(String),
    }

    async fn next(ws: &mut Ws) -> Answer {
        match tokio::time::timeout(Duration::from_secs(15), ws.recv()).await {
            Ok(Ok(b)) => match DesktopFrame::decode(&b) {
                Ok(frame) => Answer::Frame(frame),
                Err(e) => Answer::Other(format!("undecodable: {e}")),
            },
            Ok(Err((0, other))) => Answer::Other(other),
            Ok(Err((code, reason))) => Answer::Closed(code, reason),
            Err(_) => Answer::Other("nothing within 15 s".to_owned()),
        }
    }

    async fn call(ws: &mut Ws, frame: PhoneFrame) -> Answer {
        let bytes = frame.encode().expect("the CALL encodes");
        ws.send(&bytes).await;
        next(ws).await
    }

    fn plain(id: u32, cmd: &str) -> PhoneFrame {
        PhoneFrame::Call {
            id,
            cmd: cmd.to_owned(),
            args: serde_json::Map::new(),
        }
    }

    fn err_naming(answer: &Answer, id: u32, needles: &[&str]) -> bool {
        matches!(answer, Answer::Frame(DesktopFrame::Error { id: got, message })
            if *got == id && needles.iter().all(|n| message.contains(n)))
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_undeclared_command_is_refused_naming_remote_terminal_commands_and_a_declared_pty_shell_name_answers(
    ) {
        let _fresh = testing::fresh();
        let server = start(Some("pty_list_shells, plugin:dialog|*"))
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let addr = server.addr();
        let direct = serde_json::to_value(crate::modules::pty::pty_list_shells())
            .expect("the direct answer serializes");

        let mut ws = phone(&server).await;
        let shells = call(&mut ws, plain(1, "pty_list_shells")).await;
        let raw = call(
            &mut ws,
            PhoneFrame::CallRaw {
                id: 2,
                cmd: "pty_list_shells".to_owned(),
                headers: Vec::new(),
                body: Vec::new(),
            },
        )
        .await;
        let undeclared = call(&mut ws, plain(3, "secrets_get")).await;
        let unimplemented = call(&mut ws, plain(4, "plugin:dialog|open")).await;
        let bare_prefix = call(&mut ws, plain(5, "plugin:dialog|")).await;

        let as_answer = |refused: Result<(), testing::Ended>| match refused {
            Ok(()) => Answer::Other("admitted".to_owned()),
            Err((code, reason)) => Answer::Closed(code, reason),
        };
        let foreign = as_answer(
            testing::resume_hello_from(addr, PATH, "http://evil.example", &ws.key, &ws.desktop())
                .await,
        );
        let stranger = StaticKeypair::generate().expect("a phone key");
        let wrong_token = as_answer(
            Phone::try_resume(addr, &ws.desktop(), stranger, PATH)
                .await
                .map(drop),
        );
        server.rotate().expect("a rotation");
        let revoked = next(&mut ws).await;

        let rejected = Answer::Closed(4000, "rejected".to_owned());
        assert_eq!(
            (
                shells,
                raw,
                err_naming(
                    &undeclared,
                    3,
                    &["\"secrets_get\"", "is not declared in", COMMANDS_PLACE]
                ),
                err_naming(
                    &unimplemented,
                    4,
                    &["\"plugin:dialog|open\"", COMMANDS_PLACE, "not yet remotable"]
                ),
                err_naming(&bare_prefix, 5, &["\"plugin:dialog|\"", "is not declared in"]),
                foreign,
                wrong_token,
                revoked,
            ),
            (
                Answer::Frame(DesktopFrame::OkJson {
                    id: 1,
                    value: direct.clone()
                }),
                Answer::Frame(DesktopFrame::OkJson {
                    id: 2,
                    value: direct
                }),
                true,
                true,
                true,
                rejected.clone(),
                rejected,
                // A new desktop key unpairs the phone on this link, which proved it was paired.
                Answer::Closed(4011, "device_removed".to_owned()),
            ),
            "undeclared {undeclared:?}\nunimplemented {unimplemented:?}\nbare prefix {bare_prefix:?}"
        );
    }

    /// A phone learns where to dial this desktop from the link itself, whatever the declared
    /// command list says: its own routes' addresses, in its own order. Sized past anything real:
    /// a desktop on many networks at once, both families at their widest spelling, in a book of
    /// hundreds of paired devices with long ids. The answer names this phone's addresses only,
    /// so the book's size never reaches the wire, and it travels whole in one frame.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_phone_reads_its_own_routes_over_the_link_whatever_the_command_list() {
        let _fresh = testing::fresh();
        use hylla_settings::{PhoneLinkRoutes, Route};
        let app = tauri::test::mock_builder()
            .manage(crate::phone_link::RouteBook::default())
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .expect("the mock app builds");
        let lans: Vec<SocketAddr> = (0..16)
            .map(|i| format!("192.168.{i}.254:65535").parse().expect("addr"))
            .collect();
        let tailnet: Vec<SocketAddr> = vec![
            "100.127.255.254:65535".parse().expect("addr"),
            "[fd7a:115c:a1e0:ffff:ffff:ffff:ffff:ffff]:65535"
                .parse()
                .expect("addr"),
        ];
        let served: Vec<(SocketAddr, Route)> = tailnet
            .iter()
            .map(|a| (*a, Route::Tailscale))
            .chain(lans.iter().map(|a| (*a, Route::Lan)))
            .collect();
        let server = testing::serve(&declaration(Some("pty_list_shells")), app.handle())
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        // The phone pairs from a code on screen, as the panel shows it.
        tauri::Manager::state::<crate::phone_link::RouteBook>(&app).set_code_shown(true);
        let mut ws = phone(&server).await;
        let own = server
            .enrolled_device_ids()
            .into_iter()
            .next()
            .expect("the phone is enrolled");
        // Hundreds of other devices, each id far longer than any real one, each with a choice
        // that would change the answer if it leaked into this phone's.
        let mut devices: std::collections::BTreeMap<String, Vec<Route>> = (0..512)
            .map(|i| (format!("{i:0>256}"), vec![Route::Lan]))
            .collect();
        devices.insert(own, vec![Route::Tailscale, Route::Lan]);
        tauri::Manager::state::<crate::phone_link::RouteBook>(&app).set(
            served,
            Some(PhoneLinkRoutes {
                next: vec![Route::Lan],
                devices,
            }),
        );

        let answer = call(&mut ws, plain(1, super::ROUTES_CMD)).await;

        let want: Vec<String> = tailnet
            .iter()
            .chain(lans.iter())
            .map(ToString::to_string)
            .collect();
        let Answer::Frame(DesktopFrame::OkJson { id: 1, value }) = &answer else {
            panic!("rpc_routes answered {answer:?}");
        };
        let size = serde_json::to_vec(value).expect("json").len();
        eprintln!(
            "MEASURED rpc_routes answer: {size} bytes for {} addresses",
            want.len()
        );
        assert_eq!(value, &serde_json::json!({ "addrs": want }));
        let part: usize = PART_BYTES.parse().expect("declared part size");
        let frame: usize = MAX_FRAME_BYTES.parse().expect("declared frame bound");
        assert!(
            size < part.min(super::frames::max_raw_reply(frame)),
            "{size} bytes do not fit one part of {part} or one frame of {frame}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_paired_phone_resumes_and_calls_pty_list_shells_over_rpc() {
        let _fresh = testing::fresh();
        let server = start(Some("pty_list_shells"))
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let direct = serde_json::to_value(crate::modules::pty::pty_list_shells())
            .expect("the direct answer serializes");

        let paired = Phone::pair(&server, super::super::server::WS_PATH).await;
        let (key, desktop) = (paired.key.clone(), paired.desktop());
        paired.close().await;
        let mut resumed = Phone::try_resume(server.addr(), &desktop, key, PATH)
            .await
            .expect("the enrolled phone resumes");
        let shells = call(&mut resumed, plain(1, "pty_list_shells")).await;

        assert_eq!(
            shells,
            Answer::Frame(DesktopFrame::OkJson {
                id: 1,
                value: direct
            })
        );
    }

    /// "Allow the whole app" is one click, so the gate itself, reading the
    /// shipped list, must keep out what no phone should hold.
    #[test]
    fn the_shipped_full_app_list_parses_and_keeps_out_secrets_and_the_reaper() {
        let _fresh = testing::fresh();
        let declared = crate::phone_link::full_app_declaration();
        let allow = super::Allowlist::declared(&declared).expect("the shipped list is valid");
        let admitted = |cmd: &str| allow.admits(cmd);

        assert_eq!(
            (
                (
                    admitted("pty_list_shells"),
                    admitted("plugin:event|listen"),
                    admitted("remote_sessions"),
                    admitted("remote_pty_attach"),
                ),
                (
                    // Control follows whoever types, so no command takes over.
                    admitted("remote_pty_take_over"),
                    admitted("secrets_get"),
                    admitted("secrets_get_all"),
                    admitted("pty_reap_unclaimed"),
                    admitted("open_settings_window"),
                    admitted("remote_pairing_show"),
                    admitted("remote_device_revoke"),
                    admitted("remote_link_rotate"),
                    admitted("plugin:process|restart"),
                ),
                (
                    // The desktop's own hold over every phone, and the
                    // indicator behind it: a phone that could set these could
                    // hold the machine's owner off, or hide itself.
                    admitted("remote_set_paused"),
                    admitted("remote_paused"),
                    admitted("remote_connections"),
                ),
            ),
            (
                (true, true, true, true),
                (false, false, false, false, false, false, false, false, false),
                (false, false, false),
            ),
        );
    }

    /// Frees the gate `wait` blocks on; counts a `wait` dropped before it ran out.
    #[derive(Default)]
    struct Gates {
        gate: tokio::sync::Notify,
        cancelled: std::sync::atomic::AtomicUsize,
    }

    struct Unfinished(Arc<Gates>, bool);

    impl Drop for Unfinished {
        fn drop(&mut self) {
            if !self.1 {
                self.0.cancelled.fetch_add(1, Ordering::SeqCst);
            }
        }
    }

    /// `wait` blocks until a `release` runs; `flood` pushes one frame more than
    /// the queue holds, without ever yielding.
    fn gated(limits: CallLimits) -> (Dispatcher, Arc<Gates>) {
        let gates = Arc::new(Gates::default());
        let mut table = Table::default();
        let held = gates.clone();
        table.add("wait", move |_, _| {
            let gates = held.clone();
            async move {
                let mut guard = Unfinished(gates.clone(), false);
                gates.gate.notified().await;
                guard.1 = true;
                Ok(Reply::Json(serde_json::json!("waited")))
            }
        });
        let held = gates.clone();
        table.add("release", move |_, _| {
            held.gate.notify_one();
            async { Ok(Reply::Json(serde_json::json!("released"))) }
        });
        let frames = limits.outbound_frames;
        table.add("flood", move |_, out: Outbound| async move {
            for index in 0..=frames {
                let frame = DesktopFrame::ChJson {
                    channel: 7,
                    index: u32::try_from(index).expect("a small index"),
                    payload: serde_json::json!(index),
                };
                if out.push(&frame).is_err() {
                    break;
                }
            }
            Ok(Reply::Json(serde_json::json!("flooded")))
        });
        let allow = super::Allowlist {
            exact: ["wait", "release", "flood"].map(str::to_owned).into(),
            prefixes: Vec::new(),
        };
        let rpc = Dispatcher {
            allow,
            arms: table.arms,
            limits,
            parts: parts(),
            max_frame: max_frame(),
        };
        (rpc, gates)
    }

    /// A hand-built dispatcher behind the production router and handshake: the
    /// call loop is what is under test.
    struct Bare {
        addr: SocketAddr,
        shared: Arc<Shared>,
        _dir: tempfile::TempDir,
    }

    impl Bare {
        async fn phone(&self) -> Ws {
            let shown = self
                .shared
                .pairing(self.addr, &[], std::time::SystemTime::now())
                .expect("a pairing")
                .link();
            let link =
                hylla_remote_link::link::PairingLink::parse(&shown).expect("the shown link parses");
            Phone::try_pair(&link, StaticKeypair::generate().expect("a phone key"), PATH)
                .await
                .expect("the pairing admits")
        }
    }

    async fn serve_bare(rpc: Dispatcher) -> Bare {
        let dir = tempfile::tempdir().expect("a temp dir");
        let limits = SessionLimits::declared(&declaration(None)).expect("the session limits");
        let admission = Admission::declared(&declaration(None)).expect("the admission bounds");
        let buckets = declared_buckets(&declaration(None)).expect("the record buckets");
        let keystrokes =
            declared_keystrokes(&declaration(None), &buckets).expect("the keystroke pacing");
        let shared = Shared::new(
            testing::store_in(dir.path()),
            OriginAllowList::new(Vec::new()),
            limits,
            admission,
            super::super::server::Framing {
                // The link's bound is the dispatcher's, as one declaration
                // gives both in a served link.
                max_frame: rpc.max_frame,
                buckets,
                keystrokes,
            },
            Arc::new(rpc),
            super::super::server::Books {
                routes: None,
                removed: Arc::default(),
            },
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a loopback port");
        let addr = listener.local_addr().expect("the bound address");
        let router = router(shared.clone());
        tokio::spawn(serve(listener, router));
        Bare {
            addr,
            shared,
            _dir: dir,
        }
    }

    async fn send(ws: &mut Ws, frame: PhoneFrame) {
        let bytes = frame.encode().expect("the CALL encodes");
        ws.send(&bytes).await;
    }

    fn ok(id: u32, value: &str) -> Answer {
        Answer::Frame(DesktopFrame::OkJson {
            id,
            value: serde_json::json!(value),
        })
    }

    // One thread: `flood` fills the queue before the serve loop can drain it.
    #[tokio::test]
    async fn two_slow_calls_answer_out_of_order_by_id_and_a_full_outbound_queue_closes_the_connection(
    ) {
        let _fresh = testing::fresh();
        let (rpc, gates) = gated(CallLimits {
            outbound_frames: 4,
            concurrent_calls: 4,
        });
        crate::modules::remote::log_capture::install();
        let bare = serve_bare(rpc).await;
        let mut ws = bare.phone().await;

        send(&mut ws, plain(1, "wait")).await;
        send(&mut ws, plain(2, "release")).await;
        let first = next(&mut ws).await;
        let second = next(&mut ws).await;

        send(&mut ws, plain(3, "wait")).await;
        send(&mut ws, plain(4, "flood")).await;
        let flooded = next(&mut ws).await;
        let mut cancelled = 0;
        for _ in 0..200 {
            cancelled = gates.cancelled.load(Ordering::SeqCst);
            if cancelled > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let warned = crate::modules::remote::log_capture::take()
            .iter()
            .any(|line| line.starts_with("WARN") && line.contains("outbound_full"));

        assert_eq!(
            (first, second, flooded, cancelled, warned),
            (
                ok(2, "released"),
                ok(1, "waited"),
                Answer::Closed(4005, "outbound_full".to_owned()),
                1,
                true,
            )
        );
    }

    #[derive(Debug)]
    struct BoardRead {
        since: u64,
        finish: tokio::sync::mpsc::Sender<&'static str>,
    }

    async fn board_link(wait_ms: usize) -> (Bare, Ws, tokio::sync::mpsc::Receiver<BoardRead>) {
        let (started, reads) = tokio::sync::mpsc::channel(8);
        let mut table = Table::default();
        let mark = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let written = mark.clone();
        table.add("write", move |_, _| {
            written.store(true, Ordering::SeqCst);
            async { Ok(Reply::Json(serde_json::json!("written"))) }
        });
        table.add(super::BOARD_READ_CMD, move |args, _| {
            let marked = mark.load(Ordering::SeqCst);
            let started = started.clone();
            async move {
                let super::Args::Json(args) = args else {
                    return Err("expected a board request".to_owned());
                };
                let since = args["request"]["since"].as_u64().expect("a revision");
                let (finish, mut result) = tokio::sync::mpsc::channel(1);
                started
                    .try_send(BoardRead { since, finish })
                    .expect("room for the read");
                let delta = result.recv().await.expect("the test supplies the delta");
                Ok(Reply::Json(serde_json::json!(if marked {
                    "updated board"
                } else {
                    delta
                })))
            }
        });
        table.add("ping", |_, _| async {
            Ok(Reply::Json(serde_json::json!("pong")))
        });
        let bare = serve_bare(Dispatcher {
            allow: super::Allowlist {
                exact: [super::BOARD_READ_CMD, "ping", "write"]
                    .map(str::to_owned)
                    .into(),
                prefixes: Vec::new(),
            },
            arms: table.arms,
            limits: CallLimits {
                outbound_frames: 8,
                concurrent_calls: 2,
            },
            parts: super::PartLimits {
                board_start_wait_ms: wait_ms,
                ..parts()
            },
            max_frame: max_frame(),
        })
        .await;
        let ws = bare.phone().await;
        (bare, ws, reads)
    }

    fn board_since(id: u32, since: u64) -> PhoneFrame {
        with_args(
            id,
            super::BOARD_READ_CMD,
            serde_json::json!({"request": {"since": since}}),
        )
    }

    async fn started_read(
        reads: &mut tokio::sync::mpsc::Receiver<BoardRead>,
        since: u64,
    ) -> BoardRead {
        let read = tokio::time::timeout(Duration::from_secs(5), reads.recv())
            .await
            .expect("board computation started")
            .expect("the dispatcher is live");
        assert_eq!(read.since, since);
        read
    }

    #[tokio::test]
    async fn board_retries_after_an_acknowledged_write_share_only_the_new_snapshot() {
        let _fresh = testing::fresh();
        let (_bare, mut ws, mut reads) = board_link(1_000).await;
        send(&mut ws, board_since(1, 7)).await;
        let first = started_read(&mut reads, 7).await;
        let expired = next(&mut ws).await;
        assert!(err_naming(&expired, 1, &["too long"]), "{expired:?}");

        assert_eq!(call(&mut ws, plain(6, "write")).await, ok(6, "written"));
        send(&mut ws, board_since(2, 7)).await;
        send(&mut ws, board_since(3, 7)).await;
        // The ping follows both waiters on the wire and must pass before the board is released.
        assert_eq!(call(&mut ws, plain(4, "ping")).await, ok(4, "pong"));
        first
            .finish
            .try_send("first delta")
            .expect("the original computation is live");
        started_read(&mut reads, 7)
            .await
            .finish
            .try_send("second delta")
            .expect("new snapshot");
        assert_eq!(next(&mut ws).await, ok(3, "updated board"));
        assert_eq!(next(&mut ws).await, ok(2, "updated board"));
        assert!(
            matches!(
                reads.try_recv(),
                Err(tokio::sync::mpsc::error::TryRecvError::Empty)
            ),
            "retries must not compute another delta"
        );

        send(&mut ws, board_since(5, 7)).await;
        started_read(&mut reads, 7)
            .await
            .finish
            .try_send("fresh delta")
            .expect("fresh read");
        assert_eq!(next(&mut ws).await, ok(5, "updated board"));
    }

    #[tokio::test]
    async fn overlapping_board_reads_with_different_arguments_get_their_own_deltas() {
        let _fresh = testing::fresh();
        let (_bare, mut ws, mut reads) = board_link(10_000).await;
        send(&mut ws, board_since(1, 7)).await;
        let first = started_read(&mut reads, 7).await;
        send(&mut ws, board_since(2, 8)).await;
        assert_eq!(call(&mut ws, plain(3, "ping")).await, ok(3, "pong"));
        first.finish.try_send("since seven").expect("first read");
        started_read(&mut reads, 8)
            .await
            .finish
            .try_send("since eight")
            .expect("second read");
        let replies = [next(&mut ws).await, next(&mut ws).await];
        assert!(
            replies.contains(&ok(1, "since seven")) && replies.contains(&ok(2, "since eight")),
            "{replies:?}"
        );
    }

    #[tokio::test]
    async fn board_waiter_limit_refuses_only_the_excess_request() {
        let _fresh = testing::fresh();
        let (_bare, mut ws, mut reads) = board_link(10_000).await;
        send(&mut ws, board_since(1, 0)).await;
        let first = started_read(&mut reads, 0).await;
        send(&mut ws, board_since(2, 0)).await;
        let refused = call(&mut ws, board_since(3, 0)).await;
        assert!(
            err_naming(
                &refused,
                3,
                &["Too many board requests are waiting. Try again."]
            ),
            "{refused:?}"
        );
        assert_eq!(call(&mut ws, plain(4, "ping")).await, ok(4, "pong"));
        first
            .finish
            .try_send("shared")
            .expect("computation still live");
        assert_eq!(next(&mut ws).await, ok(1, "shared"));
        started_read(&mut reads, 0)
            .await
            .finish
            .try_send("next")
            .expect("second snapshot");
        assert_eq!(next(&mut ws).await, ok(2, "next"));
    }

    #[tokio::test]
    async fn stalled_board_computation_releases_the_same_connection_at_its_hard_limit() {
        let _fresh = testing::fresh();
        let (_bare, mut ws, mut reads) = board_link(200).await;
        send(&mut ws, board_since(1, 0)).await;
        let stalled = started_read(&mut reads, 0).await;
        assert!(err_naming(&next(&mut ws).await, 1, &["too long"]));
        assert!(
            !stalled.finish.is_closed(),
            "one caller deadline must not cancel warming"
        );
        tokio::time::timeout(Duration::from_secs(2), stalled.finish.closed())
            .await
            .expect("four waits bound the computation");
        send(&mut ws, board_since(2, 0)).await;
        started_read(&mut reads, 0)
            .await
            .finish
            .try_send("recovered")
            .expect("fresh read");
        assert_eq!(next(&mut ws).await, ok(2, "recovered"));
    }

    #[tokio::test]
    async fn disconnect_drops_board_computation_after_its_caller_expires() {
        let _fresh = testing::fresh();
        let (_bare, mut ws, mut reads) = board_link(100).await;
        send(&mut ws, board_since(1, 7)).await;
        let read = started_read(&mut reads, 7).await;
        let expired = next(&mut ws).await;
        assert!(err_naming(&expired, 1, &["too long"]), "{expired:?}");
        assert!(
            !read.finish.is_closed(),
            "caller expiry dropped the computation"
        );
        drop(ws);
        tokio::time::timeout(Duration::from_secs(5), read.finish.closed())
            .await
            .expect("disconnect must drop the outstanding computation");
    }

    #[tokio::test]
    async fn the_declared_concurrency_limit_holds_a_call_past_it_until_one_finishes() {
        let _fresh = testing::fresh();
        let (rpc, gates) = gated(CallLimits {
            outbound_frames: 4,
            concurrent_calls: 1,
        });
        let bare = serve_bare(rpc).await;
        let mut ws = bare.phone().await;

        send(&mut ws, plain(1, "wait")).await;
        send(&mut ws, plain(2, "release")).await;
        let held = tokio::time::timeout(Duration::from_millis(300), ws.recv()).await;
        gates.gate.notify_one();
        let first = next(&mut ws).await;
        let second = next(&mut ws).await;

        assert_eq!(
            (held.is_err(), first, second),
            (true, ok(1, "waited"), ok(2, "released")),
        );
    }

    /// `sized {bytes, raw}` answers exactly `bytes` bytes, JSON text or raw;
    /// `tick {count, every_ms}` streams `count` channel frames while other
    /// calls run, as a terminal's output does. Parts are read with the
    /// production `rpc_part`.
    fn sized(outbound_frames: usize, parts: super::PartLimits) -> Dispatcher {
        let mut table = Table::default();
        super::register_parts(&mut table);
        table.add("sized", |args: super::Args, _| async move {
            let super::Args::Json(map) = args else {
                return Err("json args".to_owned());
            };
            let n = usize::try_from(map["bytes"].as_u64().expect("bytes")).expect("fits");
            Ok(if map["raw"].as_bool().expect("raw") {
                Reply::Raw(pattern(n))
            } else {
                // A JSON string `n` bytes long once printed: its quotes and
                // `n - 2` letters.
                Reply::Json(serde_json::Value::String(
                    pattern(n - 2)
                        .iter()
                        .map(|b| char::from(b'a' + b % 26))
                        .collect(),
                ))
            })
        });
        table.add("tick", |args: super::Args, out: Outbound| async move {
            let super::Args::Json(map) = args else {
                return Err("json args".to_owned());
            };
            let count = map["count"].as_u64().expect("count");
            let every = Duration::from_millis(map["every_ms"].as_u64().expect("every_ms"));
            tokio::spawn(async move {
                for index in 0..count {
                    let frame = DesktopFrame::ChJson {
                        channel: 9,
                        index: u32::try_from(index).expect("small"),
                        payload: serde_json::json!(index),
                    };
                    if out.push(&frame).is_err() {
                        return;
                    }
                    tokio::time::sleep(every).await;
                }
            });
            Ok(Reply::Json(serde_json::json!("ticking")))
        });
        // An answer's parts pushed all at once, as a desktop that split by
        // pushing would: the control the pulled split is measured against.
        let part_bytes = parts.part_bytes;
        table.add(
            "push_all",
            move |args: super::Args, out: Outbound| async move {
                let super::Args::Json(map) = args else {
                    return Err("json args".to_owned());
                };
                let count = map["parts"].as_u64().expect("parts");
                for index in 0..count {
                    let frame = DesktopFrame::ChRaw {
                        channel: 9,
                        index: u32::try_from(index).expect("small"),
                        bytes: pattern(part_bytes),
                    };
                    if out.push(&frame).is_err() {
                        break;
                    }
                }
                Ok(Reply::Json(serde_json::json!("pushed")))
            },
        );
        Dispatcher {
            allow: super::Allowlist {
                exact: ["sized", "tick", "push_all"].map(str::to_owned).into(),
                prefixes: Vec::new(),
            },
            arms: table.arms,
            limits: CallLimits {
                outbound_frames,
                concurrent_calls: 8,
            },
            parts,
            max_frame: max_frame(),
        }
    }

    /// Bytes no two offsets of which a misplaced part could pass for.
    fn pattern(n: usize) -> Vec<u8> {
        (0..n)
            .map(|i| u8::try_from((i * 7 + i / 251) % 251).expect("fits"))
            .collect()
    }

    /// The phone's side of a split answer, as `rpcClient.ts` does it: every
    /// part asked for in turn, the whole checked against its length and
    /// SHA-256. Channel frames arriving meanwhile are kept in order.
    struct Puller {
        ws: Ws,
        next_id: u32,
        ticks: Vec<u32>,
        parts: usize,
    }

    impl Puller {
        async fn frame(&mut self) -> Result<DesktopFrame, String> {
            loop {
                match next(&mut self.ws).await {
                    Answer::Frame(DesktopFrame::ChJson { index, .. }) => self.ticks.push(index),
                    Answer::Frame(DesktopFrame::ChRaw { .. }) => {}
                    Answer::Frame(frame) => return Ok(frame),
                    other => return Err(format!("{other:?}")),
                }
            }
        }

        async fn ask(
            &mut self,
            cmd: &str,
            args: serde_json::Value,
        ) -> Result<DesktopFrame, String> {
            self.next_id += 1;
            let id = self.next_id;
            send(
                &mut self.ws,
                PhoneFrame::Call {
                    id,
                    cmd: cmd.to_owned(),
                    args: args.as_object().cloned().expect("an object"),
                },
            )
            .await;
            let frame = self.frame().await?;
            let answered = match &frame {
                DesktopFrame::OkJson { id: got, .. }
                | DesktopFrame::OkRaw { id: got, .. }
                | DesktopFrame::Error { id: got, .. }
                | DesktopFrame::OkSplit { id: got, .. } => *got,
                other => return Err(format!("not an answer: {other:?}")),
            };
            assert_eq!(answered, id, "answers arrive for the call asked");
            Ok(frame)
        }

        /// The whole answer's bytes: JSON text as printed, or raw bytes.
        async fn whole(&mut self, cmd: &str, args: serde_json::Value) -> Result<Vec<u8>, String> {
            match self.ask(cmd, args).await? {
                DesktopFrame::OkJson { value, .. } => Ok(serde_json::to_vec(&value).expect("json")),
                DesktopFrame::OkRaw { bytes, .. } => Ok(bytes),
                DesktopFrame::Error { message, .. } => Err(message),
                DesktopFrame::OkSplit { split, .. } => {
                    let mut body = Vec::new();
                    while (body.len() as u64) < split.total_bytes {
                        let part = self
                            .ask(
                                "rpc_part",
                                serde_json::json!({"token": split.token, "offset": body.len()}),
                            )
                            .await?;
                        let DesktopFrame::OkRaw { bytes, .. } = part else {
                            return Err(format!("a part is raw: {part:?}"));
                        };
                        assert!(
                            bytes.len() as u64 <= split.part_bytes && !bytes.is_empty(),
                            "{} bytes in one part",
                            bytes.len()
                        );
                        body.extend_from_slice(&bytes);
                        self.parts += 1;
                    }
                    let sha: String = super::Sha256::digest(&body)
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect();
                    if body.len() as u64 != split.total_bytes || sha != split.sha256 {
                        return Err("the parts do not make the answer".to_owned());
                    }
                    Ok(body)
                }
                other => Err(format!("{other:?}")),
            }
        }
    }

    /// A phone that, as the phone's client does, first says it reads splits.
    async fn puller(rpc: Dispatcher) -> (Bare, Puller) {
        let (bare, mut phone) = puller_before_splits(rpc).await;
        let accepted = phone
            .ask("rpc_split_accept", serde_json::json!({}))
            .await
            .expect("an answer");
        assert!(
            matches!(&accepted, DesktopFrame::OkJson { value, .. } if value["part_bytes"].is_u64()),
            "{accepted:?}"
        );
        (bare, phone)
    }

    #[tokio::test]
    async fn preparation_wait_does_not_extend_held_reply_lifetime() {
        let _fresh = testing::fresh();
        let mut config = declaration(None);
        config.push(Layer::from_pairs(
            [
                ("HYLLA_REMOTE_TERMINAL__BOARD_START_WAIT_MS", "45000"),
                ("HYLLA_REMOTE_TERMINAL__HELD_REPLY_IDLE_MS", "2000"),
            ]
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value.to_owned())),
        ));
        let limits = super::PartLimits::declared(&config, max_frame()).expect("valid tuning");
        let (_bare, mut device) = puller_before_splits(sized(64, limits)).await;
        let accepted = device
            .ask("rpc_split_accept", serde_json::json!({}))
            .await
            .unwrap();
        assert!(
            matches!(&accepted, DesktopFrame::OkJson { value, .. } if value["board_start_wait_ms"] == 45_000),
            "{accepted:?}"
        );
        let split = device
            .ask(
                "sized",
                serde_json::json!({"bytes": limits.part_bytes + 1, "raw": true}),
            )
            .await
            .unwrap();
        let DesktopFrame::OkSplit { split, .. } = split else {
            panic!("expected a held reply")
        };
        tokio::time::sleep(Duration::from_secs(2)).await;
        let expired = device
            .ask(
                "rpc_part",
                serde_json::json!({"token": split.token, "offset": 0}),
            )
            .await
            .unwrap();
        assert!(
            matches!(&expired, DesktopFrame::Error { message, .. } if message.contains("held_reply_gone")),
            "{expired:?}"
        );
    }

    /// A phone built before splits: it never says it reads them.
    async fn puller_before_splits(rpc: Dispatcher) -> (Bare, Puller) {
        let bare = serve_bare(rpc).await;
        let ws = bare.phone().await;
        (
            bare,
            Puller {
                ws,
                next_id: 0,
                ticks: Vec::new(),
                parts: 0,
            },
        )
    }

    /// The frame bound is the declared one, not a compiled number: on a link
    /// declaring a smaller frame, an answer one byte past it is refused as too
    /// large for a phone that reads no splits, and the frame just inside it
    /// arrives whole; a phone that reads splits gets the larger one in parts.
    #[tokio::test]
    async fn a_declared_frame_bound_is_the_one_the_link_answers_by() {
        let _fresh = testing::fresh();
        let declared = 300_000;
        let small = super::PartLimits {
            part_bytes: 65_536,
            ..parts()
        };
        let link = || Dispatcher {
            max_frame: declared,
            ..sized(64, small)
        };
        let room = super::frames::max_raw_reply(declared);
        let (_bare, mut old) = puller_before_splits(link()).await;
        let fits = old
            .ask("sized", serde_json::json!({"bytes": room, "raw": true}))
            .await
            .expect("an answer");
        let over = old
            .ask("sized", serde_json::json!({"bytes": room + 1, "raw": true}))
            .await
            .expect("an answer");
        assert!(
            matches!(&fits, DesktopFrame::OkRaw { bytes, .. } if bytes.len() == room),
            "{fits:?}"
        );
        assert!(
            matches!(&over, DesktopFrame::Error { message, .. }
                if message.starts_with(super::NEEDS_SPLIT) && message.contains(&declared.to_string())),
            "{over:?}"
        );
        let (_bare, mut new) = puller(link()).await;
        assert_eq!(
            new.whole("sized", serde_json::json!({"bytes": room + 1, "raw": true}))
                .await,
            Ok(pattern(room + 1))
        );
    }

    /// A phone that never said it reads splits is answered whole up to one
    /// frame, refused by name past it, and never sent a frame kind it does not
    /// know, so an older phone keeps its link. The same answers to a phone
    /// that accepted come split.
    #[tokio::test]
    async fn a_phone_that_never_accepted_splits_gets_whole_answers_and_no_split_frame() {
        let _fresh = testing::fresh();
        let max = max_frame();
        let part = parts().part_bytes;
        let (_bare, mut old) = puller_before_splits(sized(64, parts())).await;
        let under = old
            .ask("sized", serde_json::json!({"bytes": part + 1, "raw": true}))
            .await
            .expect("an answer");
        let over = old
            .ask("sized", serde_json::json!({"bytes": max, "raw": true}))
            .await
            .expect("an answer");
        assert!(
            matches!(&under, DesktopFrame::OkRaw { bytes, .. } if bytes.len() == part + 1),
            "one frame's worth goes whole: {under:?}"
        );
        assert!(
            matches!(&over, DesktopFrame::Error { message, .. }
                if message.starts_with(super::NEEDS_SPLIT)
                    && message.contains("update the phone app")
                    && message.contains("open question")),
            "past one frame it is refused by name, naming the fix and the open question: {over:?}"
        );
        let (_bare, mut new) = puller(sized(64, parts())).await;
        let split = new
            .ask("sized", serde_json::json!({"bytes": part + 1, "raw": true}))
            .await
            .expect("an answer");
        assert!(matches!(split, DesktopFrame::OkSplit { .. }), "{split:?}");
    }

    /// Every answer arrives whole and byte-identical, however large: at and
    /// around the part size, the frame bound and well past it, JSON and raw
    /// alike. None is refused for its size, none ends the link.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_answer_of_any_size_arrives_whole_in_parts_and_never_closes_the_link() {
        let _fresh = testing::fresh();
        #[expect(non_snake_case, reason = "reads as the bound it is")]
        let MAX_FRAME = max_frame();
        let part = parts().part_bytes;
        let (_bare, mut phone) = puller(sized(64, parts())).await;
        let mut measured = Vec::new();
        for bytes in [
            part - 1,
            part,
            part + 1,
            MAX_FRAME - 1,
            MAX_FRAME,
            MAX_FRAME + 1,
            2 * MAX_FRAME,
            10 * MAX_FRAME,
        ] {
            for raw in [false, true] {
                let want = if raw {
                    pattern(bytes)
                } else {
                    let text: String = pattern(bytes - 2)
                        .iter()
                        .map(|b| char::from(b'a' + b % 26))
                        .collect();
                    serde_json::to_vec(&text).expect("json")
                };
                phone.parts = 0;
                let started = std::time::Instant::now();
                let got = phone
                    .whole("sized", serde_json::json!({"bytes": bytes, "raw": raw}))
                    .await
                    .unwrap_or_else(|e| panic!("{bytes} bytes (raw {raw}): {e}"));
                assert!(
                    got == want,
                    "{bytes} bytes (raw {raw}) arrive byte-identical"
                );
                measured.push(format!(
                    "{bytes:>9} B {kind}: {parts:>3} parts in {ms} ms",
                    kind = if raw { "raw " } else { "json" },
                    parts = phone.parts,
                    ms = started.elapsed().as_millis()
                ));
            }
        }
        println!(
            "split measurements (part {part} B, frame {MAX_FRAME} B):\n{}",
            measured.join("\n")
        );
        // The link is still up: a small answer after the largest.
        assert_eq!(
            phone
                .whole("sized", serde_json::json!({"bytes": 10, "raw": true}))
                .await,
            Ok(pattern(10))
        );
    }

    /// While a ten-frame answer drains, a stream keeps flowing in order on
    /// the same link and the outbound queue never fills: the desktop queues
    /// one part at a time, only when the phone asks for it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stream_keeps_flowing_while_a_large_answer_drains_and_the_queue_never_fills() {
        let _fresh = testing::fresh();
        #[expect(non_snake_case, reason = "reads as the bound it is")]
        let MAX_FRAME = max_frame();
        crate::modules::remote::log_capture::install();
        // A queue far smaller than the answer's 160 parts: pushing them all
        // at once would close the link with 4005. Room for a stream frame
        // every 20 ms while one part is on the wire, with a wide margin for
        // a loaded test machine.
        let (_bare, mut phone) = puller(sized(32, parts())).await;
        const TICKS: u64 = 100;
        let ticking = phone
            .ask("tick", serde_json::json!({"count": TICKS, "every_ms": 20}))
            .await
            .expect("tick");
        assert!(matches!(ticking, DesktopFrame::OkJson { .. }));
        let bytes = 10 * MAX_FRAME;
        let got = phone
            .whole("sized", serde_json::json!({"bytes": bytes, "raw": true}))
            .await
            .expect("the large answer");
        assert!(got == pattern(bytes));
        let during = phone.ticks.len();
        while phone.ticks.len() < usize::try_from(TICKS).expect("fits") {
            phone
                .frame()
                .await
                .map(|_| ())
                .unwrap_or_else(|e| panic!("{e}"));
        }
        let full = crate::modules::remote::log_capture::take()
            .iter()
            .any(|line| line.contains("outbound_full"));
        assert_eq!(
            (phone.ticks.clone(), full, during > 0,),
            (
                (0..u32::try_from(TICKS).expect("fits")).collect::<Vec<_>>(),
                false,
                true
            ),
            "every tick, in order, some of them between parts; no close"
        );
    }

    /// The control: the same answer's parts pushed all at once fill the same
    /// queue and close the link, which is why the split is pulled.
    #[tokio::test]
    async fn the_same_parts_pushed_at_once_fill_the_queue_and_close_the_link() {
        let _fresh = testing::fresh();
        let (_bare, mut phone) = puller(sized(32, parts())).await;
        let pushed = phone
            .ask("push_all", serde_json::json!({"parts": 160}))
            .await;
        assert_eq!(
            pushed,
            Err(format!(
                "{:?}",
                Answer::Closed(4005, "outbound_full".to_owned())
            ))
        );
    }

    #[tokio::test]
    async fn a_phone_can_reread_the_last_part_until_it_releases_the_answer() {
        let _fresh = testing::fresh();
        let limits = parts();
        let width = limits.part_bytes;
        let (_bare, mut phone) = puller(sized(64, limits)).await;
        let ask = serde_json::json!({"bytes": width + 1, "raw": true});
        let DesktopFrame::OkSplit { split, .. } = phone.ask("sized", ask).await.expect("reply")
        else {
            panic!("expected split")
        };
        let last =
            serde_json::json!({"token":split.token,"offset":width,"keep_until_release":true});
        let expected = pattern(width + 1)[width..].to_vec();
        for _ in 0..2 {
            assert_eq!(
                phone.whole("rpc_part", last.clone()).await,
                Ok(expected.clone())
            );
        }
        phone
            .whole("rpc_parts_cancel", serde_json::json!({"token":split.token}))
            .await
            .expect("release");
        assert!(phone
            .whole("rpc_part", last)
            .await
            .expect_err("released")
            .starts_with("held_reply_gone"));
    }

    #[tokio::test]
    async fn cancelling_an_unfinished_answer_frees_space_for_the_next_answer() {
        let _fresh = testing::fresh();
        let size = 512 * 1024;
        let small = super::PartLimits {
            held_bytes: size,
            ..parts()
        };
        let (_bare, mut phone) = puller(sized(64, small)).await;
        let ask = serde_json::json!({"bytes": size, "raw": true});
        let DesktopFrame::OkSplit { split, .. } =
            phone.ask("sized", ask.clone()).await.expect("reply")
        else {
            panic!("expected a split reply");
        };
        assert!(phone
            .whole("sized", ask.clone())
            .await
            .expect_err("still held")
            .starts_with("held_reply_full"));
        phone
            .whole(
                "rpc_parts_cancel",
                serde_json::json!({"token": split.token}),
            )
            .await
            .expect("cancel");
        assert_eq!(phone.whole("sized", ask).await, Ok(pattern(size)));
    }

    /// Past the declared ceiling of held bytes an answer is refused by name,
    /// never cut short, and the link stays up; a part of an answer that is not
    /// held, or at an offset past its end, is refused by name too.
    #[tokio::test]
    async fn an_answer_past_the_held_ceiling_is_refused_by_name_and_the_link_stays_up() {
        let _fresh = testing::fresh();
        let small = super::PartLimits {
            held_bytes: 1024 * 1024,
            ..parts()
        };
        let (_bare, mut phone) = puller(sized(64, small)).await;
        let refused = phone
            .whole(
                "sized",
                serde_json::json!({"bytes": 2 * 1024 * 1024, "raw": true}),
            )
            .await;
        assert!(
            matches!(&refused, Err(m) if m.starts_with("held_reply_full") && m.contains(super::HELD_REPLY_BYTES_KEY)),
            "{refused:?}"
        );
        let gone = phone
            .whole("rpc_part", serde_json::json!({"token": 99, "offset": 0}))
            .await;
        assert!(
            matches!(&gone, Err(m) if m.starts_with("held_reply_gone")),
            "{gone:?}"
        );
        assert_eq!(
            phone
                .whole(
                    "sized",
                    serde_json::json!({"bytes": 512 * 1024, "raw": true})
                )
                .await,
            Ok(pattern(512 * 1024)),
            "under the ceiling it still arrives"
        );
    }

    /// A `pty_write` arm that records what it writes, per pty, and holds any
    /// write whose body is `slow` until the gate opens.
    fn recording_writes() -> (Dispatcher, Arc<Gates>, Arc<std::sync::Mutex<Vec<String>>>) {
        let gates = Arc::new(Gates::default());
        let written = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut table = Table::default();
        let (held, log) = (gates.clone(), written.clone());
        table.add("pty_write", move |args, _| {
            let (gates, log) = (held.clone(), log.clone());
            async move {
                let super::Args::Raw { headers, body } = args else {
                    return Err("expected a raw body".to_owned());
                };
                if body == b"slow" {
                    gates.gate.notified().await;
                }
                let pty = headers
                    .iter()
                    .find(|(k, _)| k == "x-pty-id")
                    .map(|(_, v)| v.clone())
                    .unwrap_or_default();
                let body = String::from_utf8_lossy(&body);
                log.lock().expect("the log").push(format!("{pty}:{body}"));
                Ok(Reply::Json(serde_json::Value::Null))
            }
        });
        let allow = super::Allowlist {
            exact: ["pty_write".to_owned()].into(),
            prefixes: Vec::new(),
        };
        let rpc = Dispatcher {
            allow,
            arms: table.arms,
            limits: CallLimits {
                outbound_frames: 16,
                concurrent_calls: 16,
            },
            parts: parts(),
            max_frame: max_frame(),
        };
        (rpc, gates, written)
    }

    fn write_to(id: u32, pty: u32, body: &str) -> PhoneFrame {
        PhoneFrame::CallRaw {
            id,
            cmd: "pty_write".to_owned(),
            headers: vec![("x-pty-id".to_owned(), pty.to_string())],
            body: body.as_bytes().to_vec(),
        }
    }

    // A phone sends each keystroke as its own call and does not wait for the
    // answer, so calls running side by side put a slow write's successor into
    // the shell first: "hello" arrived as "olhel".
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn writes_to_one_pty_land_in_the_order_sent_and_another_pty_is_not_held_behind_them() {
        let _fresh = testing::fresh();
        let (rpc, gates, written) = recording_writes();
        let bare = serve_bare(rpc).await;
        let mut ws = bare.phone().await;

        send(&mut ws, write_to(1, 3, "slow")).await;
        send(&mut ws, write_to(2, 3, "next")).await;
        send(&mut ws, write_to(3, 4, "other")).await;
        let other = next(&mut ws).await;
        let before = written.lock().expect("the log").clone();
        gates.gate.notify_one();
        let first = next(&mut ws).await;
        let second = next(&mut ws).await;
        let after = written.lock().expect("the log").clone();

        assert_eq!(
            (other, before, first, second, after),
            (
                Answer::Frame(DesktopFrame::OkJson {
                    id: 3,
                    value: serde_json::Value::Null
                }),
                vec!["4:other".to_owned()],
                Answer::Frame(DesktopFrame::OkJson {
                    id: 1,
                    value: serde_json::Value::Null
                }),
                Answer::Frame(DesktopFrame::OkJson {
                    id: 2,
                    value: serde_json::Value::Null
                }),
                vec![
                    "4:other".to_owned(),
                    "3:slow".to_owned(),
                    "3:next".to_owned()
                ],
            )
        );
    }

    const ON_DATA: u32 = 41;
    const PTY_COMMANDS: &str = "pty_open,pty_write,pty_resize,pty_close";

    /// What `pty_open` reads from the app: PTY state, a workspace registry, and
    /// settings declaring the fanout, all under `root`.
    fn pty_app(_root: &std::path::Path) -> tauri::App<tauri::test::MockRuntime> {
        let mut link = hylla_settings::shipped_phone_link().expect("the seed parses");
        link.tuning.replay_ring_bytes = 1_048_576;
        link.tuning.broadcast_chunks = 256;
        let bounds = crate::phone_link::FanoutBounds::default();
        bounds.follow(Some(&link));
        tauri::test::mock_builder()
            .manage(crate::modules::pty::PtyState::default())
            .manage(crate::modules::workspace::WorkspaceRegistry::default())
            .manage(bounds)
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .expect("the mock app builds")
    }

    /// What a phone's `pty_open` sends: the terminal's size and how to start
    /// it, and no channel, since no terminal is the phone's to hold.
    fn phone_open_args() -> serde_json::Map<String, serde_json::Value> {
        let serde_json::Value::Object(args) = serde_json::json!({
            "cols": 80,
            "rows": 24,
            "cwd": null,
            "workspace": null,
            "blocks": false,
            // Enumerated in /etc/shells and integration-free, so the spawn
            // writes nothing under the home directory.
            "shell": "/bin/sh",
            "replayRingBytes": 65_536,
            // Who opened it: that device holds it first, from the open itself.
            "device": "the phone",
        }) else {
            unreachable!("a json object literal")
        };
        args
    }

    fn occurrences(hay: &[u8], needle: &[u8]) -> usize {
        hay.windows(needle.len()).filter(|w| *w == needle).count()
    }

    /// [`occurrences`] of one needle in a buffer that only grows, each byte read
    /// once. A poll counts only the windows that end in bytes the last poll had
    /// not seen, so a needle cut by the buffer's end is counted when it is whole.
    #[derive(Default)]
    struct Counted {
        /// The first window start not yet counted.
        from: usize,
        /// The buffer's length at the last poll.
        seen: usize,
        count: usize,
    }

    impl Counted {
        fn update(&mut self, hay: &[u8], needle: &[u8]) -> usize {
            assert!(hay.len() >= self.seen, "the buffer only grows");
            self.count += occurrences(&hay[self.from..], needle);
            self.seen = hay.len();
            self.from = self.from.max((hay.len() + 1).saturating_sub(needle.len()));
            self.count
        }
    }

    /// Every prefix of a growing buffer, fed in uneven steps, gets the count a
    /// whole scan gives: overlapping matches, and matches cut by a step's end.
    #[test]
    fn a_growing_count_equals_a_whole_scan() {
        let hay = b"aaabaabababaaaabab";
        for needle in [&b"a"[..], b"aa", b"aba", b"abab", b"baab", b"aaaabab"] {
            for steps in [&[1usize][..], &[2], &[3], &[1, 4, 2], &[5, 1], &[18]] {
                let mut counted = Counted::default();
                let mut end = 0;
                for step in steps.iter().cycle() {
                    end = (end + step).min(hay.len());
                    assert_eq!(
                        counted.update(&hay[..end], needle),
                        occurrences(&hay[..end], needle),
                        "{needle:?} at {end} in steps {steps:?}"
                    );
                    // A poll with no new bytes counts nothing again.
                    assert_eq!(
                        counted.update(&hay[..end], needle),
                        occurrences(&hay[..end], needle)
                    );
                    if end == hay.len() {
                        break;
                    }
                }
            }
        }
    }

    /// A phone's Try again on a tab the desktop could not read reaches the
    /// desktop's windows, which read their shells again as their own Try
    /// again does. A plain listing asks for no read.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_phone_asks_the_desktop_to_read_its_shells_again_only_when_it_says_so() {
        let _fresh = testing::fresh();
        use tauri::Listener;
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let heard = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let into = heard.clone();
        app.listen_any(crate::modules::pty::READ_AGAIN_EVENT, move |_| {
            into.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        let server = testing::serve(&declaration(Some("remote_sessions")), app.handle())
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let mut ws = phone(&server).await;
        let mut got = Viewer::default();
        let plain_list = ask(&mut ws, &mut got, plain(1, "remote_sessions")).await;
        // Tauri runs a Rust listener inside `emit`, before the reply is sent,
        // so a read the plain listing asked for would already be counted.
        let heard_after_plain = heard.load(std::sync::atomic::Ordering::SeqCst);
        let serde_json::Value::Object(args) = serde_json::json!({ "readAgain": true }) else {
            unreachable!("a json object literal")
        };
        let asked = ask(
            &mut ws,
            &mut got,
            PhoneFrame::Call {
                id: 2,
                cmd: "remote_sessions".to_owned(),
                args,
            },
        )
        .await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while heard.load(std::sync::atomic::Ordering::SeqCst) == 0
            && tokio::time::Instant::now() < deadline
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            matches!(plain_list, DesktopFrame::OkJson { .. })
                && matches!(asked, DesktopFrame::OkJson { .. }),
            "{plain_list:?} {asked:?}"
        );
        assert_eq!(heard_after_plain, 0, "a plain listing asked for a read");
        assert_eq!(heard.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    /// A phone's "Start a new shell" on a tab the desktop keeps ended: the
    /// computer starts it in that tab's place, and the next listing every
    /// phone reads names the tab it filled, so a phone showing that tab
    /// follows it instead of still saying its shell ended.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_shell_started_in_a_kept_tabs_place_is_listed_as_filling_it() {
        let _fresh = testing::fresh();
        use crate::modules::pty::{KeptTab, KeptWhy};
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        // A number no terminal of this process holds, so only the kept tab
        // carries it.
        let kept_id = 4_000_007;
        crate::modules::pty::test_support::keep(vec![KeptTab {
            id: kept_id,
            name: "build".to_owned(),
            why: KeptWhy::Restart,
        }])
        .expect("the window hands its kept tab over");
        let server = testing::serve(
            &declaration(Some(&format!("{PTY_COMMANDS},remote_sessions"))),
            app.handle(),
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let mut ws = phone(&server).await;
        let mut got = Viewer::default();
        let before = ask(&mut ws, &mut got, plain(1, "remote_sessions")).await;
        let mut args = phone_open_args();
        args.insert("replaces".to_owned(), serde_json::json!(kept_id));
        let opened = ask(
            &mut ws,
            &mut got,
            PhoneFrame::Call {
                id: 2,
                cmd: "pty_open".to_owned(),
                args,
            },
        )
        .await;
        let pty = match &opened {
            DesktopFrame::OkJson { value, .. } => value["id"].as_u64(),
            _ => None,
        };
        let Some(pty) = pty else {
            panic!("pty_open answered {opened:?}, not a terminal");
        };
        let after = ask(&mut ws, &mut got, plain(3, "remote_sessions")).await;
        let entries = |frame: &DesktopFrame| match frame {
            DesktopFrame::OkJson { value, .. } => value.as_array().cloned().unwrap_or_default(),
            _ => Vec::new(),
        };
        let kept_ended = |frame: &DesktopFrame| {
            entries(frame)
                .iter()
                .any(|e| e["id"] == kept_id && e.get("kept").is_some())
        };
        let filling = entries(&after)
            .iter()
            .find(|e| e["id"] == pty)
            .map(|e| e["replaces"].clone());
        let why = format!("before {before:?}\nopened {opened:?}\nafter {after:?}");
        crate::modules::pty::pty_close(
            app.handle().clone(),
            tauri::Manager::state(&app),
            u32::try_from(pty).expect("a terminal number"),
        )
        .expect("the desktop closes");
        assert_eq!(
            (kept_ended(&before), filling, kept_ended(&after)),
            (true, Some(serde_json::json!(kept_id)), false),
            "{why}"
        );
    }

    /// The phone never owns a terminal: one it
    /// starts is a desktop terminal from the moment it opens. The desktop's
    /// windows are told at once, so a running desktop shows it as a tab; the
    /// desktop binds it and types into it; the phone reaches it by attaching,
    /// as it reaches every desktop terminal, and both see each other's typing.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_terminal_the_phone_opens_is_a_desktop_tab_at_once() {
        let _fresh = testing::fresh();
        use crate::modules::pty::test_support::{desktop_reattach, desktop_tabs, desktop_write};
        use tauri::Listener;
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let told = std::sync::Arc::new(std::sync::Mutex::new(Vec::<serde_json::Value>::new()));
        let into = told.clone();
        app.listen_any(crate::modules::pty::OPENED_EVENT, move |e| {
            if let Ok(payload) = serde_json::from_str(e.payload()) {
                into.lock().unwrap().push(payload);
            }
        });
        let server = testing::serve(
            &declaration(Some(&format!("{PTY_COMMANDS},remote_pty_attach"))),
            app.handle(),
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let mut ws = phone(&server).await;
        let mut got = Viewer::default();
        let opened = ask(
            &mut ws,
            &mut got,
            PhoneFrame::Call {
                id: 1,
                cmd: "pty_open".to_owned(),
                args: phone_open_args(),
            },
        )
        .await;
        let (pty, shell) = match &opened {
            DesktopFrame::OkJson { value, .. } => (
                value["id"].as_u64().and_then(|n| u32::try_from(n).ok()),
                value["shellPid"]
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok()),
            ),
            _ => (None, None),
        };
        let (Some(pty), Some(shell)) = (pty, shell) else {
            panic!("pty_open answered {opened:?}, not a terminal and its shell");
        };
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while told.lock().unwrap().is_empty() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let tabs = desktop_tabs();

        let desk = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
        let page_into = desk.clone();
        let page = tauri::ipc::Channel::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Raw(bytes) = body {
                page_into.lock().unwrap().extend_from_slice(&bytes);
            }
            Ok(())
        });
        let bound = desktop_reattach(pty, page).map(|r| (r.exited, r.lost));
        let attached = ask(&mut ws, &mut got, attach_to(2, pty, "the phone")).await;
        watch_until(&mut ws, &mut got, |g| g.saw(&replay_end())).await;
        let typed_in = ask(&mut ws, &mut got, typed(3, pty, b"echo ph$((2+2))one\r")).await;
        desktop_write(pty, b"echo de$((3+3))sk\r").expect("the desktop types");
        watch_until(&mut ws, &mut got, |g| {
            occurrences(&g.output(), b"de6sk") >= 1 || !g.stray.is_empty()
        })
        .await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let desk_saw = loop {
            let seen = desk.lock().unwrap().clone();
            if (occurrences(&seen, b"ph4one") >= 1 && occurrences(&seen, b"de6sk") >= 1)
                || tokio::time::Instant::now() >= deadline
            {
                break seen;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        let phone_saw = got.output();
        let why = format!(
            "told {:?}\ntabs {tabs:?}\nattach {attached:?}\ntyped {typed_in:?}\nphone {:?}\n\
             desktop {:?}\nstray {:?}",
            told.lock().unwrap(),
            String::from_utf8_lossy(&phone_saw),
            String::from_utf8_lossy(&desk_saw),
            got.stray,
        );
        assert_eq!(
            (
                told.lock().unwrap().clone(),
                tabs.contains(&pty),
                bound,
                matches!(attached, DesktopFrame::OkJson { .. }),
                matches!(typed_in, DesktopFrame::OkJson { .. }),
                occurrences(&phone_saw, b"ph4one") >= 1,
                occurrences(&phone_saw, b"de6sk") >= 1,
                occurrences(&desk_saw, b"ph4one") >= 1,
                occurrences(&desk_saw, b"de6sk") >= 1,
            ),
            (
                vec![serde_json::json!({"id": pty, "shellPid": shell})],
                true,
                Ok((None, None)),
                true,
                true,
                true,
                true,
                true,
                true,
            ),
            "{why}"
        );
        crate::modules::pty::pty_close(app.handle().clone(), tauri::Manager::state(&app), pty)
            .expect("the desktop closes");
    }

    /// The opener's hold binds every device alike, keystrokes too, and it
    /// stands before any window can see the terminal: a desktop
    /// keystroke sent the moment the windows hear that a phone opened one is
    /// refused in the opener's words, takes nothing, and reaches no shell.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_desktop_key_the_moment_a_phone_opens_a_terminal_is_held_off() {
        let _fresh = testing::fresh();
        use tauri::Listener;
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let typed = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let into = typed.clone();
        app.listen_any(crate::modules::pty::OPENED_EVENT, move |e| {
            let id = serde_json::from_str::<serde_json::Value>(e.payload())
                .ok()
                .and_then(|v| v["id"].as_u64())
                .and_then(|n| u32::try_from(n).ok());
            if let Some(id) = id {
                let sent = crate::modules::pty::test_support::desktop_write(id, b"x");
                into.lock().unwrap().push(sent);
            }
        });
        let server = testing::serve(&declaration(Some(PTY_COMMANDS)), app.handle())
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let mut ws = phone(&server).await;
        let pty = open_pty(&mut ws, 1).await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while typed.lock().unwrap().is_empty() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let owner = crate::modules::remote::control_of(pty).map(|h| h.device);
        let sent = typed.lock().unwrap().clone();
        crate::modules::pty::pty_close(app.handle().clone(), tauri::Manager::state(&app), pty)
            .expect("the desktop closes");
        let refused_as_opened = |r: &Result<(), String>| {
            r.as_ref().err().is_some_and(|e| {
                e.starts_with(&format!(
                    "session_held: pty {pty} was just opened by \"the phone\""
                )) && e.contains("held_for=opened")
            })
        };
        assert_eq!(
            (
                sent.len(),
                sent.iter().all(refused_as_opened),
                owner.as_deref()
            ),
            (1, true, Some("the phone")),
            "the desktop's keystroke was answered {sent:?}"
        );
    }

    /// Writing or resizing a desktop PTY from here would skip the attach
    /// path's lease and sanitizing, so both are refused. Closing has neither
    /// to skip, and every terminal is the desktop's to end from any device:
    /// the phone's close ends it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_phone_writes_and_sizes_a_desktop_pty_only_by_attaching_but_may_close_it() {
        let _fresh = testing::fresh();
        const DESKTOP_PTY: u32 = 9101;
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let spawned = crate::modules::pty::test_support::spawn(
            DESKTOP_PTY,
            portable_pty::CommandBuilder::new("/bin/cat"),
            tauri::ipc::Channel::new(|_| Ok(())),
        );
        let server = testing::serve(&declaration(Some(PTY_COMMANDS)), app.handle())
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let mut ws = phone(&server).await;
        let id = serde_json::json!(DESKTOP_PTY);

        let write = call(
            &mut ws,
            PhoneFrame::CallRaw {
                id: 1,
                cmd: "pty_write".to_owned(),
                headers: vec![("x-pty-id".to_owned(), DESKTOP_PTY.to_string())],
                body: b"x".to_vec(),
            },
        )
        .await;
        let mut sized = serde_json::Map::new();
        sized.insert("id".to_owned(), id.clone());
        sized.insert("cols".to_owned(), serde_json::json!(10));
        sized.insert("rows".to_owned(), serde_json::json!(5));
        let resize = call(
            &mut ws,
            PhoneFrame::Call {
                id: 2,
                cmd: "pty_resize".to_owned(),
                args: sized,
            },
        )
        .await;
        let mut closing = serde_json::Map::new();
        closing.insert("id".to_owned(), id);
        let close = call(
            &mut ws,
            PhoneFrame::Call {
                id: 3,
                cmd: "pty_close".to_owned(),
                args: closing,
            },
        )
        .await;
        let still_listed = crate::modules::pty::remote_attach(DESKTOP_PTY).is_some();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while spawned.alive() && std::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }

        let refused = |answer: &Answer, id: u32, cmd: &str| {
            err_naming(answer, id, &[cmd, "is not attached on this link"])
        };
        assert_eq!(
            (
                refused(&write, 1, "pty_write"),
                refused(&resize, 2, "pty_resize"),
                close,
                // Kept, ended, until the desktop's own pane closes it: the
                // page hears the exit as it hears any shell's.
                still_listed,
                spawned.alive(),
            ),
            (
                true,
                true,
                Answer::Frame(DesktopFrame::OkJson {
                    id: 3,
                    value: serde_json::Value::Null
                }),
                true,
                false
            ),
            "write {write:?}\nresize {resize:?}"
        );
    }

    /// `pty_open` on `ws`, answered by call `id`: the new terminal's id.
    async fn open_pty(ws: &mut Ws, id: u32) -> u32 {
        send(
            ws,
            PhoneFrame::Call {
                id,
                cmd: "pty_open".to_owned(),
                args: phone_open_args(),
            },
        )
        .await;
        match answer_to(ws, id).await {
            Some(DesktopFrame::OkJson { value, .. }) => value["id"]
                .as_u64()
                .and_then(|pty| u32::try_from(pty).ok())
                .expect("pty_open answers the terminal's id"),
            other => panic!("pty_open answered {other:?}"),
        }
    }

    /// The answer to call `id`, skipping whatever the phone's terminals stream
    /// meanwhile; `None` when the link ends first.
    async fn answer_to(ws: &mut Ws, id: u32) -> Option<DesktopFrame> {
        loop {
            match next(ws).await {
                Answer::Frame(
                    answer @ (DesktopFrame::OkJson { id: got, .. }
                    | DesktopFrame::Error { id: got, .. }),
                ) if got == id => return Some(answer),
                Answer::Frame(_) => {}
                _ => return None,
            }
        }
    }

    fn refused_with(answer: Option<&DesktopFrame>, needles: &[&str]) -> bool {
        matches!(answer, Some(DesktopFrame::Error { message, .. })
            if needles.iter().all(|n| message.contains(n)))
    }

    const SESSION_COMMANDS: &str = "pty_open,pty_write,pty_close,pty_sessions,pty_rename,\
                                    pty_end,pty_reset_modes,plugin:event|*";

    /// What a phone hears on its link: output on `ON_DATA`, the answers to its
    /// calls, and the payloads of the desktop events it listens to.
    #[derive(Default)]
    struct Heard {
        output: Vec<u8>,
        answers: Vec<DesktopFrame>,
        events: Vec<serde_json::Value>,
    }

    impl Heard {
        fn answered(&self, id: u32) -> Option<&DesktopFrame> {
            self.answers.iter().find(|f| {
                matches!(f, DesktopFrame::OkJson { id: got, .. } | DesktopFrame::Error { id: got, .. } if *got == id)
            })
        }

        /// Terminal `pty` in the list call `id` answered with.
        fn listed(&self, id: u32, pty: u32) -> Option<serde_json::Value> {
            match self.answered(id) {
                Some(DesktopFrame::OkJson { value, .. }) => value
                    .as_array()?
                    .iter()
                    .find(|t| t["id"] == serde_json::json!(pty))
                    .cloned(),
                other => panic!("pty_sessions {id} answered {other:?}"),
            }
        }
    }

    async fn hear_until(ws: &mut Ws, heard: &mut Heard, done: impl Fn(&Heard) -> bool) {
        while !done(heard) {
            match next(ws).await {
                Answer::Frame(DesktopFrame::ChRaw {
                    channel: ON_DATA,
                    bytes,
                    ..
                }) => heard.output.extend_from_slice(&bytes),
                Answer::Frame(DesktopFrame::Event { payload, .. }) => heard.events.push(payload),
                Answer::Frame(
                    answer @ (DesktopFrame::OkJson { .. } | DesktopFrame::Error { .. }),
                ) => heard.answers.push(answer),
                // The terminal's exit, on its own channel.
                Answer::Frame(_) => {}
                other => panic!("the link ended while waiting: {other:?}"),
            }
        }
    }

    /// The phone's own view of the terminal service, through
    /// its link and against the real daemon: it lists the terminals, names
    /// one, hears every rename as it happens, the desktop's included, resets
    /// one, and ends one. A name past the declared limit is refused naming
    /// it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_phone_lists_names_resets_and_ends_a_terminal_and_hears_every_rename() {
        let _fresh = testing::fresh();
        use hylla_sessions::modes::PROMPT_RESET;
        const RENAMED: u32 = 77;
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let server = testing::serve(&declaration(Some(SESSION_COMMANDS)), app.handle())
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let mut mine = phone(&server).await;
        let pty = open_pty(&mut mine, 1).await;
        let watched = crate::modules::pty::remote_attach(pty).expect("the terminal is shared");
        let (mut screen, mut viewer) = (watched.replay.bytes, watched.subscriber);
        let mut heard = Heard::default();
        let id_only = serde_json::json!({ "id": pty });

        send(
            &mut mine,
            with_args(
                2,
                "plugin:event|listen",
                serde_json::json!({
                    "event": crate::modules::pty::RENAMED_EVENT,
                    "target": {"kind": "Any"},
                    "handler": RENAMED,
                }),
            ),
        )
        .await;
        send(
            &mut mine,
            with_args(3, "pty_sessions", serde_json::json!({})),
        )
        .await;
        hear_until(&mut mine, &mut heard, |h| h.answered(3).is_some()).await;
        let first = heard
            .listed(3, pty)
            .expect("the phone's terminal is listed");
        let shell = u32::try_from(first["shellPid"].as_u64().expect("a pid")).expect("a u32");
        assert_eq!(
            (
                heard
                    .answered(2)
                    .map(|f| matches!(f, DesktopFrame::OkJson { .. })),
                first["name"].clone(),
                first["ended"].clone(),
            ),
            (Some(true), serde_json::Value::Null, serde_json::Value::Null),
            "{first}"
        );

        // Named on the phone, then on the desktop: each reaches the phone as
        // it happens, never only on its next read.
        send(
            &mut mine,
            with_args(
                4,
                "pty_rename",
                serde_json::json!({"id": pty, "name": "ON THE PHONE"}),
            ),
        )
        .await;
        hear_until(&mut mine, &mut heard, |h| {
            h.answered(4).is_some() && !h.events.is_empty()
        })
        .await;
        let handle = app.handle().clone();
        tokio::task::spawn_blocking(move || {
            crate::modules::pty::rename(&handle, pty, Some("FROM THE DESKTOP".into()))
        })
        .await
        .expect("the desktop's rename ran")
        .expect("the desktop renames it");
        hear_until(&mut mine, &mut heard, |h| h.events.len() >= 2).await;
        send(
            &mut mine,
            with_args(5, "pty_sessions", serde_json::json!({})),
        )
        .await;
        send(
            &mut mine,
            with_args(
                6,
                "pty_rename",
                serde_json::json!({"id": pty, "name": "x".repeat(121)}),
            ),
        )
        .await;
        hear_until(&mut mine, &mut heard, |h| {
            h.answered(5).is_some() && h.answered(6).is_some()
        })
        .await;

        send(&mut mine, with_args(7, "pty_reset_modes", id_only.clone())).await;
        hear_until(&mut mine, &mut heard, |h| h.answered(7).is_some()).await;
        let reset_reached_the_terminal = shown(&mut viewer, &mut screen, PROMPT_RESET).await;
        // SAFETY: signal 0 only asks whether the pid exists.
        let alive = |pid: u32| unsafe { libc::kill(pid as libc::pid_t, 0) == 0 };
        let alive_before_end = alive(shell);
        send(&mut mine, with_args(8, "pty_end", id_only.clone())).await;
        hear_until(&mut mine, &mut heard, |h| h.answered(8).is_some()).await;
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while alive(shell) {
            assert!(
                std::time::Instant::now() < deadline,
                "the shell outlived pty_end"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let null = |id| {
            Some(DesktopFrame::OkJson {
                id,
                value: serde_json::Value::Null,
            })
        };
        assert_eq!(
            (
                heard.answered(4).cloned(),
                heard.events[..2].to_vec(),
                heard.listed(5, pty).map(|t| t["name"].clone()),
                refused_with(heard.answered(6), &["at most 120 characters"]),
                heard.answered(7).cloned(),
                reset_reached_the_terminal,
                alive_before_end,
                heard.answered(8).cloned(),
            ),
            (
                null(4),
                vec![
                    serde_json::json!({"id": pty, "name": "ON THE PHONE"}),
                    serde_json::json!({"id": pty, "name": "FROM THE DESKTOP"}),
                ],
                Some(serde_json::json!("FROM THE DESKTOP")),
                true,
                null(7),
                true,
                true,
                null(8),
            ),
            "too long: {:?}",
            heard.answered(6)
        );
        crate::modules::pty::pty_close(app.handle().clone(), tauri::Manager::state(&app), pty)
            .expect("the owner closes");
    }

    /// Every paired phone hears a terminal open and close the moment it does,
    /// whoever opened or closed it, so its list never waits on a read.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn every_phone_hears_a_terminal_open_and_close_at_once() {
        let _fresh = testing::fresh();
        const TOLD: u32 = 78;
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let server = testing::serve(&declaration(Some(SESSION_COMMANDS)), app.handle())
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let mut watching = phone(&server).await;
        let mut opening = phone(&server).await;
        let mut heard = Heard::default();
        send(
            &mut watching,
            with_args(
                1,
                "plugin:event|listen",
                serde_json::json!({
                    "event": crate::modules::pty::SESSIONS_EVENT,
                    "target": {"kind": "Any"},
                    "handler": TOLD,
                }),
            ),
        )
        .await;
        hear_until(&mut watching, &mut heard, |h| h.answered(1).is_some()).await;

        let pty = open_pty(&mut opening, 1).await;
        let opened = tokio::time::timeout(
            Duration::from_secs(10),
            hear_until(&mut watching, &mut heard, |h| !h.events.is_empty()),
        )
        .await
        .is_ok();
        crate::modules::pty::pty_close(app.handle().clone(), tauri::Manager::state(&app), pty)
            .expect("the desktop closes it");
        let closed = tokio::time::timeout(
            Duration::from_secs(10),
            hear_until(&mut watching, &mut heard, |h| h.events.len() >= 2),
        )
        .await
        .is_ok();

        assert_eq!(
            (opened, closed, heard.events.clone()),
            (
                true,
                true,
                vec![
                    serde_json::json!({"id": pty}),
                    serde_json::json!({"id": pty, "closed": true}),
                ]
            ),
        );
    }

    /// A phone that starts listening to the terminal list, and a second
    /// phone, over the real daemon.
    async fn list_watcher(
        app: &tauri::App<tauri::test::MockRuntime>,
    ) -> (testing::Served, Ws, Ws, Heard) {
        const TOLD: u32 = 79;
        let declared = declared_holding(Some(SESSION_COMMANDS), &BOUNDS, SHORT_HOLD_MS);
        let server = testing::serve(&declared, app.handle())
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let mut watching = phone(&server).await;
        let opening = phone(&server).await;
        let mut heard = Heard::default();
        send(
            &mut watching,
            with_args(
                1,
                "plugin:event|listen",
                serde_json::json!({
                    "event": crate::modules::pty::SESSIONS_EVENT,
                    "target": {"kind": "Any"},
                    "handler": TOLD,
                }),
            ),
        )
        .await;
        hear_until(&mut watching, &mut heard, |h| h.answered(1).is_some()).await;
        (server, watching, opening, heard)
    }

    /// Whether `watching` hears at least `count` list events within a bound.
    async fn told_at_least(watching: &mut Ws, heard: &mut Heard, count: usize) -> bool {
        tokio::time::timeout(
            Duration::from_secs(10),
            hear_until(watching, heard, |h| h.events.len() >= count),
        )
        .await
        .is_ok()
    }

    /// Terminal `pty` as the service lists it once its shell has ended.
    async fn listed_ended(pty: u32) -> bool {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while tokio::time::Instant::now() < deadline {
            let ended = tokio::task::spawn_blocking(crate::modules::pty::terminal_sessions)
                .await
                .expect("the list ran")
                .expect("the service lists")
                .iter()
                .any(|t| t.id == pty && t.ended.is_some());
            if ended {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        false
    }

    /// A shell that exits by itself reaches every phone's list at once, as a
    /// close, and the phone that opened it but never attached
    /// holds nothing of it after.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn every_phone_hears_a_shell_that_exits_by_itself_at_once() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let (_server, mut watching, mut opening, mut heard) = list_watcher(&app).await;
        let pty = open_pty(&mut opening, 1).await;
        let opened = told_at_least(&mut watching, &mut heard, 1).await;
        let held_before = super::pty::opener_of(pty).is_some();
        desktop_types(pty, b"exit 4\r").await;
        let exited = told_at_least(&mut watching, &mut heard, 2).await;
        let ended = listed_gone(pty).await;
        let held_after = super::pty::opener_of(pty);
        crate::modules::pty::pty_close(app.handle().clone(), tauri::Manager::state(&app), pty)
            .expect("the desktop closes it");
        assert_eq!(
            (
                opened,
                held_before,
                exited,
                ended,
                held_after,
                heard.events.clone()
            ),
            (
                true,
                true,
                true,
                true,
                None,
                vec![
                    serde_json::json!({"id": pty}),
                    serde_json::json!({"id": pty, "closed": true}),
                ]
            ),
        );
    }

    /// A shell the person ends with `exit` counts as closed:
    /// it leaves every list and the terminal service at once, so no tab keeps
    /// it as ended and no launch brings it back.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_shell_ended_with_exit_is_closed_everywhere_and_never_comes_back() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let (_server, mut watching, mut opening, mut heard) = list_watcher(&app).await;
        let pty = open_pty(&mut opening, 1).await;
        told_at_least(&mut watching, &mut heard, 1).await;
        desktop_types(pty, b"exit\r").await;
        told_at_least(&mut watching, &mut heard, 2).await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let listed = || async {
            tokio::task::spawn_blocking(crate::modules::pty::terminal_sessions)
                .await
                .expect("the list ran")
                .expect("the service lists")
                .into_iter()
                .find(|t| t.id == pty)
                .map(|t| t.ended)
        };
        let mut still = listed().await;
        while still.is_some() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
            still = listed().await;
        }
        let in_service = crate::modules::pty::daemon::link()
            .expect("the test daemon")
            .list()
            .expect("the service lists")
            .into_iter()
            .any(|l| l.session == crate::modules::pty::daemon::session_name(pty));
        let told = heard.events.last().cloned();
        crate::modules::pty::pty_close(app.handle().clone(), tauri::Manager::state(&app), pty)
            .expect("the desktop closes it");
        assert_eq!(
            (still, in_service, told),
            (
                None,
                false,
                Some(serde_json::json!({"id": pty, "closed": true}))
            )
        );
    }

    /// A phone closing a terminal reaches every phone's list at once, as a
    /// close a person made.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn every_phone_hears_a_phone_close_a_terminal_at_once() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let (_server, mut watching, mut opening, mut heard) = list_watcher(&app).await;
        let pty = open_pty(&mut opening, 1).await;
        let ended = told_at_least(&mut watching, &mut heard, 1).await;
        // Whatever the open told is heard before the close.
        let before = settle(&mut watching, &mut heard).await;
        send(
            &mut opening,
            with_args(2, "pty_close", serde_json::json!({ "id": pty })),
        )
        .await;
        let closed = matches!(
            answer_to(&mut opening, 2).await,
            Some(DesktopFrame::OkJson { .. })
        );
        let told = told_at_least(&mut watching, &mut heard, before + 1).await;
        let gone = listed_gone(pty).await;
        crate::modules::pty::pty_close(app.handle().clone(), tauri::Manager::state(&app), pty)
            .expect("the desktop closes it");
        assert_eq!(
            (ended, closed, told, gone, heard.events.get(before).cloned()),
            (
                true,
                true,
                true,
                true,
                Some(serde_json::json!({"id": pty, "closed": true}))
            ),
        );
    }

    /// What `hylla_terminal_close` does to terminal `pty`: the same service
    /// call, from outside the app, as an agent's MCP server makes it.
    async fn agent_closes(pty: u32) -> Result<hylla_sessions::terminals::Closed, String> {
        let socket = crate::modules::pty::daemon::link()?.service().to_path_buf();
        tokio::task::spawn_blocking(move || {
            hylla_sessions::terminals::close(
                &socket,
                pty,
                Duration::from_millis(500),
                Duration::from_secs(5),
            )
            .map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())?
    }

    /// Hears whatever is already on its way, so a count taken after it holds
    /// only what comes next; the wait always times out, since nothing is
    /// awaited but the quiet.
    async fn settle(watching: &mut Ws, heard: &mut Heard) -> usize {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let _ = tokio::time::timeout(
            Duration::from_millis(200),
            hear_until(watching, heard, |_| false),
        )
        .await;
        heard.events.len()
    }

    /// An agent closing a running terminal reaches every list at once, as a
    /// phone's close does.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn every_phone_hears_an_agent_close_a_running_terminal() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let (_server, mut watching, mut opening, mut heard) = list_watcher(&app).await;
        let pty = open_pty(&mut opening, 1).await;
        let opened = told_at_least(&mut watching, &mut heard, 1).await;
        let before = settle(&mut watching, &mut heard).await;
        let closed = agent_closes(pty).await;
        let told = told_at_least(&mut watching, &mut heard, before + 1).await;
        let gone = listed_gone(pty).await;
        // Only what the agent's close left behind; once it worked there is
        // nothing to close, and the answer is no part of what is tested.
        let _ =
            crate::modules::pty::pty_close(app.handle().clone(), tauri::Manager::state(&app), pty);
        let hung_up = closed.map(|c| matches!(c, hylla_sessions::terminals::Closed::HungUp { .. }));
        assert_eq!((opened, hung_up, told, gone), (true, Ok(true), true, true));
    }

    /// An agent closing a terminal already ended reaches every list at once,
    /// though no shell is left to exit and say so.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "OPEN: nothing tells the app when another process forgets an ended terminal; \
                the way the service tells it is a ruling owed (card 8e951b6c)"]
    async fn every_phone_hears_an_agent_close_an_ended_terminal() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let (_server, mut watching, mut opening, mut heard) = list_watcher(&app).await;
        let pty = open_pty(&mut opening, 1).await;
        desktop_types(pty, b"exit 4\r").await;
        let ended = listed_ended(pty).await;
        let before = settle(&mut watching, &mut heard).await;
        let closed = agent_closes(pty).await;
        let told = told_at_least(&mut watching, &mut heard, before + 1).await;
        let gone = listed_gone(pty).await;
        // Only what the agent's close left behind; once it worked there is
        // nothing to close, and the answer is no part of what is tested.
        let _ =
            crate::modules::pty::pty_close(app.handle().clone(), tauri::Manager::state(&app), pty);
        assert_eq!(
            (ended, closed, told, gone),
            (
                true,
                Ok(hylla_sessions::terminals::Closed::Forgotten),
                true,
                true
            ),
        );
    }

    /// Whether terminal `pty` leaves the service's list within a bound.
    async fn listed_gone(pty: u32) -> bool {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while tokio::time::Instant::now() < deadline {
            let gone = tokio::task::spawn_blocking(crate::modules::pty::terminal_sessions)
                .await
                .expect("the list ran")
                .expect("the service lists")
                .iter()
                .all(|t| t.id != pty);
            if gone {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        false
    }

    /// A terminal starting another program reaches every phone's list, so
    /// the program each list names follows the shell.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn every_phone_hears_a_terminal_run_another_program() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let (_server, mut watching, mut opening, mut heard) = list_watcher(&app).await;
        let pty = open_pty(&mut opening, 1).await;
        let opened = told_at_least(&mut watching, &mut heard, 1).await;
        // Whatever the open told is heard before the mark; the wait always
        // times out, since nothing is awaited but the quiet.
        tokio::time::sleep(Duration::from_millis(500)).await;
        let _ = tokio::time::timeout(
            Duration::from_millis(200),
            hear_until(&mut watching, &mut heard, |_| false),
        )
        .await;
        let before = heard.events.len();
        // The echo carries backslashes, never an escape, so only the printed
        // mark is a program change.
        desktop_types(pty, b"printf '\\033]133;C;vim notes\\007'\r").await;
        let told = told_at_least(&mut watching, &mut heard, before + 1).await;
        crate::modules::pty::pty_close(app.handle().clone(), tauri::Manager::state(&app), pty)
            .expect("the desktop closes it");
        assert_eq!(
            (opened, told, heard.events.get(before).cloned()),
            (true, true, Some(serde_json::json!({"id": pty}))),
        );
    }

    /// Whether `sub`'s viewer comes to show `needle` at least once.
    async fn shown(
        sub: &mut crate::modules::pty::fanout::Subscriber,
        screen: &mut Vec<u8>,
        needle: &[u8],
    ) -> bool {
        use crate::modules::pty::fanout::Delivery;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while occurrences(screen, needle) < 1 {
            match tokio::time::timeout_at(deadline, sub.recv()).await {
                Ok(Some(Delivery::Output(chunk))) => screen.extend_from_slice(&chunk),
                Ok(Some(Delivery::Resync(replay))) => *screen = replay.bytes,
                Ok(None) | Err(_) => return false,
            }
        }
        true
    }

    /// The phone never owns a terminal. One it starts lives on
    /// through a quit of the app, and the next launch brings it back as a
    /// normal desktop tab with what it printed before the quit: the desktop
    /// lists it, binds it and types into it, and the phone
    /// that started it attaches it again, as it attaches any terminal.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_terminal_the_phone_opened_outlives_a_quit_and_comes_back_as_a_desktop_tab() {
        let _fresh = testing::fresh();
        use crate::modules::pty::test_support::{
            desktop_reattach, desktop_tabs, desktop_write, quit_one, relaunch,
        };
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let server = testing::serve(
            &declaration(Some(&format!("{PTY_COMMANDS},remote_pty_attach"))),
            app.handle(),
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let mut first = phone(&server).await;
        let (key, pinned) = (first.key.clone(), first.desktop());
        let pty = open_pty(&mut first, 1).await;
        let mut before = Viewer::default();
        ask(&mut first, &mut before, attach_to(2, pty, "the phone")).await;
        watch_until(&mut first, &mut before, |g| g.saw(&replay_end())).await;
        ask(
            &mut first,
            &mut before,
            typed(3, pty, b"echo be$((1+1))fore\r"),
        )
        .await;
        watch_until(&mut first, &mut before, |g| {
            occurrences(&g.output(), b"be2fore") >= 1 || !g.stray.is_empty()
        })
        .await;
        let shell = tokio::task::spawn_blocking(crate::modules::pty::terminal_sessions)
            .await
            .expect("the listing ran")
            .expect("the daemon lists")
            .into_iter()
            .find(|t| t.id == pty)
            .expect("the phone's terminal is listed")
            .shell_pid;
        drop(first);

        let ended = tokio::task::spawn_blocking(move || quit_one(pty))
            .await
            .expect("the quit ran");
        // SAFETY: signal 0 only asks whether the pid exists.
        let alive = |pid: u32| unsafe { libc::kill(pid as libc::pid_t, 0) == 0 };
        tokio::time::sleep(Duration::from_millis(400)).await;
        let lived = alive(shell);
        let handle = app.handle().clone();
        let relaunched = tokio::task::spawn_blocking(move || relaunch(&handle))
            .await
            .expect("the relaunch ran");

        // The desktop: a tab for it, bound with its screen, typed into.
        let tabs = desktop_tabs();
        let desk = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
        let into = desk.clone();
        let page = tauri::ipc::Channel::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Raw(bytes) = body {
                into.lock().unwrap().extend_from_slice(&bytes);
            }
            Ok(())
        });
        let bound = desktop_reattach(pty, page).map(|r| (r.exited, r.lost));

        // The phone attaches it again and types, as into any terminal.
        let mut again = Phone::try_resume(server.addr(), &pinned, key, PATH)
            .await
            .expect("the same phone comes back");
        let mut got = Viewer::default();
        let attached = ask(&mut again, &mut got, attach_to(2, pty, "the phone")).await;
        watch_until(&mut again, &mut got, |g| g.saw(&replay_end())).await;
        let typed = ask(&mut again, &mut got, typed(3, pty, b"echo af$((2+2))ter\r")).await;
        // Then the desktop types, which nothing holds off.
        desktop_write(pty, b"echo de$((3+3))sk\r").expect("the desktop types");
        watch_until(&mut again, &mut got, |g| {
            occurrences(&g.output(), b"de6sk") >= 1 || !g.stray.is_empty()
        })
        .await;
        let desk_saw = {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
            loop {
                let seen = desk.lock().unwrap().clone();
                let both = occurrences(&seen, b"af4ter") >= 1 && occurrences(&seen, b"de6sk") >= 1;
                if both || tokio::time::Instant::now() >= deadline {
                    break seen;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let shell_after = tokio::task::spawn_blocking(crate::modules::pty::terminal_sessions)
            .await
            .expect("the listing ran")
            .expect("the daemon lists")
            .into_iter()
            .find(|t| t.id == pty)
            .map(|t| t.shell_pid);
        let phone_saw = got.output();

        let why = format!(
            "attach {attached:?}\ntyped {typed:?}\nphone {:?}\ndesktop {:?}\nstray {:?}",
            String::from_utf8_lossy(&phone_saw),
            String::from_utf8_lossy(&desk_saw),
            got.stray,
        );
        assert_eq!(
            (
                ended,
                lived,
                relaunched,
                shell_after,
                tabs.contains(&pty),
                bound,
            ),
            (0, true, Ok(()), Some(shell), true, Ok((None, None))),
            "{why}"
        );
        assert_eq!(
            (
                matches!(attached, DesktopFrame::OkJson { .. }),
                matches!(typed, DesktopFrame::OkJson { .. }),
                occurrences(&phone_saw, b"be2fore") >= 1,
                occurrences(&phone_saw, b"af4ter") >= 1,
                occurrences(&phone_saw, b"de6sk") >= 1,
                occurrences(&desk_saw, b"be2fore") >= 1,
                occurrences(&desk_saw, b"af4ter") >= 1,
                occurrences(&desk_saw, b"de6sk") >= 1,
            ),
            (true, true, true, true, true, true, true, true),
            "{why}"
        );
        crate::modules::pty::pty_close(app.handle().clone(), tauri::Manager::state(&app), pty)
            .expect("the owner closes");
    }

    /// A phone naming a terminal that is gone is told so, by name, and the
    /// next terminal never takes that number over. One still running that
    /// this link has not attached is refused as such, never typed into.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_write_to_a_gone_or_unattached_pty_fails_loudly_and_an_id_is_never_handed_out_again()
    {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let server = testing::serve(&declaration(Some(PTY_COMMANDS)), app.handle())
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let mut ws = phone(&server).await;
        let gone = open_pty(&mut ws, 1).await;
        send(
            &mut ws,
            with_args(2, "pty_close", serde_json::json!({"id": gone})),
        )
        .await;
        let closed = answer_to(&mut ws, 2).await;
        // The desktop tab that heard it end closes its pane.
        crate::modules::pty::pty_close(app.handle().clone(), tauri::Manager::state(&app), gone)
            .expect("the desktop closes the ended pane");
        let next = open_pty(&mut ws, 3).await;
        send(&mut ws, write_to(4, gone, "touch strangerfile\r")).await;
        let stale = answer_to(&mut ws, 4).await;
        send(&mut ws, write_to(5, next, "touch strangerfile\r")).await;
        let unattached = answer_to(&mut ws, 5).await;

        assert_eq!(
            (
                closed,
                next != gone,
                // The phone reads the lead to tell a gone terminal from a
                // failed write; `PTY_GONE` in `src/lib/remote/ptyGone.ts`.
                matches!(&stale, Some(DesktopFrame::Error { message, .. })
                    if message.starts_with("pty-gone: ")),
                refused_with(stale.as_ref(), &["pty_write", &gone.to_string(), "gone"]),
                refused_with(
                    unattached.as_ref(),
                    &["pty_write", &next.to_string(), "not attached"]
                ),
            ),
            (
                Some(DesktopFrame::OkJson {
                    id: 2,
                    value: serde_json::Value::Null,
                }),
                true,
                true,
                true,
                true,
            ),
            "stale {stale:?}\nunattached {unattached:?}"
        );
        crate::modules::pty::pty_close(app.handle().clone(), tauri::Manager::state(&app), next)
            .expect("the owner closes");
    }

    /// The phone's bell is the desktop's: it reads the notices the desktop
    /// keeps, its clear takes one off the desktop's list, and it hears each
    /// change as it happens, the desktop's and its own. On both board formats.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_phones_bell_is_the_desktops_and_hears_every_change() {
        for format in hylla_test_support::board_format::BOARD_FORMATS {
            let _fresh = testing::fresh();
            the_phones_bell_on(format).await;
        }
    }

    async fn the_phones_bell_on(format: hylla_test_support::board_format::BoardFormat) {
        use crate::bell;
        use tauri::Manager;

        const BELL: u32 = 31;
        let root = tempfile::tempdir().expect("a temp dir");
        let app = tauri::test::mock_app();
        let (state, _storage) = crate::hylla::test_state_in(root.path(), format).await;
        assert_eq!(state.work().format(), format);
        app.manage(state);
        let handle = app.handle().clone();
        let server = testing::serve(
            &declaration(Some("hylla_bell_list,hylla_bell_clear,plugin:event|*")),
            &handle,
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let mut ws = phone(&server).await;
        let mut heard = Heard::default();
        send(
            &mut ws,
            with_args(
                1,
                "plugin:event|listen",
                serde_json::json!({
                    "event": bell::BELL_CHANGED_EVENT, "target": {"kind": "Any"}, "handler": BELL,
                }),
            ),
        )
        .await;
        hear_until(&mut ws, &mut heard, |h| h.answered(1).is_some()).await;

        let work = || handle.state::<crate::hylla::HyllaState>();
        let id = uuid::Uuid::new_v4().to_string();
        let notice = serde_json::from_value(serde_json::json!({
            "id": id, "source": "terminal", "agent": "claude", "kind": "attention",
            "tabId": 4, "leafId": 9, "session": null, "title": null, "questionId": null,
            "origin": "desktop-page", "read": false,
        }))
        .expect("the webview's shape");
        bell::add_told(&handle, work().work(), notice)
            .await
            .expect("the desktop keeps it");
        hear_until(&mut ws, &mut heard, |h| h.events.len() == 1).await;

        send(
            &mut ws,
            with_args(2, "hylla_bell_list", serde_json::json!({})),
        )
        .await;
        hear_until(&mut ws, &mut heard, |h| h.answered(2).is_some()).await;
        let Some(DesktopFrame::OkJson { value: listed, .. }) = heard.answered(2) else {
            panic!("the list answered {:?}", heard.answered(2));
        };
        assert_eq!(listed[0]["id"], serde_json::json!(id), "{listed}");

        send(
            &mut ws,
            with_args(3, "hylla_bell_clear", serde_json::json!({ "ids": [id] })),
        )
        .await;
        hear_until(&mut ws, &mut heard, |h| {
            h.answered(3).is_some() && h.events.len() == 2
        })
        .await;
        assert!(
            matches!(heard.answered(3), Some(DesktopFrame::OkJson { value, .. }) if *value == serde_json::json!(1)),
            "{:?}",
            heard.answered(3)
        );
        assert!(bell::list(work().work())
            .await
            .expect("the desktop reads")
            .is_empty());
    }

    fn with_args(id: u32, cmd: &str, args: serde_json::Value) -> PhoneFrame {
        let serde_json::Value::Object(args) = args else {
            panic!("args are an object");
        };
        PhoneFrame::Call {
            id,
            cmd: cmd.to_owned(),
            args,
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_listened_desktop_emit_reaches_the_phone_and_stops_after_unlisten_and_after_disconnect(
    ) {
        let _fresh = testing::fresh();
        use tauri::{Emitter, Manager};

        const PROBE: &str = "hylla://probe";
        let app = mock_app_handle();
        let rpc = Dispatcher::declared(&declaration(Some("plugin:event|*")), &app)
            .expect("a whole declaration builds");
        let bare = serve_bare(rpc).await;
        let connect = || bare.phone();
        let live = || app.state::<Arc<super::events::Listeners>>().live();
        let listen = |id, event: &str, handler: u32| {
            with_args(
                id,
                "plugin:event|listen",
                serde_json::json!({"event": event, "target": {"kind": "Any"}, "handler": handler}),
            )
        };
        let unlisten = |id, event_id: &serde_json::Value| {
            with_args(
                id,
                "plugin:event|unlisten",
                serde_json::json!({"event": PROBE, "eventId": event_id}),
            )
        };
        let listened = |answer: Answer, id: u32| match answer {
            Answer::Frame(DesktopFrame::OkJson { id: got, value }) if got == id => value,
            other => panic!("listen {id} answered {other:?}"),
        };

        let mut ws = connect().await;
        let probe_id = listened(call(&mut ws, listen(1, PROBE, 41)).await, 1);
        app.emit(PROBE, serde_json::json!({"n": 1}))
            .expect("the emit");
        let delivered = next(&mut ws).await;

        let unlistened = call(&mut ws, unlisten(2, &probe_id)).await;
        app.emit(PROBE, serde_json::json!({"n": 2}))
            .expect("the emit");
        // Emits run their listeners before returning, so an EVENT would precede this answer.
        let fence_id = listened(call(&mut ws, listen(3, "hylla://fence", 42)).await, 3);
        let twice = call(&mut ws, unlisten(4, &probe_id)).await;

        let mut other = connect().await;
        let foreign = call(
            &mut other,
            with_args(
                1,
                "plugin:event|unlisten",
                serde_json::json!({"event": "hylla://fence", "eventId": fence_id}),
            ),
        )
        .await;
        let before_disconnect = live();

        drop(ws);
        let mut after_disconnect = live();
        for _ in 0..200 {
            if after_disconnect == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
            after_disconnect = live();
        }
        crate::modules::remote::log_capture::install();
        crate::modules::remote::log_capture::take();
        app.emit("hylla://fence", serde_json::json!({"n": 3}))
            .expect("the emit");
        let reached_the_ended = crate::modules::remote::log_capture::take()
            .iter()
            .any(|line| line.contains("reached a connection that has ended"));

        assert_eq!(
            (
                delivered,
                unlistened,
                err_naming(&twice, 4, &["not a listener this connection holds"]),
                err_naming(&foreign, 1, &["not a listener this connection holds"]),
                before_disconnect,
                after_disconnect,
                reached_the_ended,
            ),
            (
                Answer::Frame(DesktopFrame::Event {
                    handler: 41,
                    event: PROBE.to_owned(),
                    id: u32::try_from(probe_id.as_u64().expect("an event id"))
                        .expect("a u32 event id"),
                    payload: serde_json::json!({"n": 1}),
                }),
                Answer::Frame(DesktopFrame::OkJson {
                    id: 2,
                    value: serde_json::Value::Null,
                }),
                true,
                true,
                1,
                0,
                false,
            ),
            "twice {twice:?}\nforeign {foreign:?}"
        );
    }

    /// A terminal the desktop page opens, the way its own `pty_open` does.
    async fn desktop_terminal(app: &tauri::App<tauri::test::MockRuntime>) -> u32 {
        use tauri::Manager;
        let request = crate::modules::pty::OpenRequest {
            cols: 80,
            rows: 24,
            cwd: None,
            workspace: None,
            blocks: Some(false),
            shell: Some("/bin/sh".to_owned()),
            replay_ring_bytes: Some(65_536),
            page: Some((
                tauri::ipc::Channel::new(|_| Ok(())),
                tauri::ipc::Channel::new(|_| Ok(())),
            )),
            replaces: None,
            hold_first: None,
        };
        crate::modules::pty::open(
            app.handle().clone(),
            &app.state::<crate::modules::pty::PtyState>(),
            &app.state::<crate::modules::workspace::WorkspaceRegistry>(),
            request,
        )
        .await
        .expect("the desktop opens a terminal")
        .id
    }

    /// The agent signals of terminal `pty` a phone has heard, in order.
    fn agent_events(heard: &Heard, pty: u32) -> Vec<serde_json::Value> {
        heard
            .events
            .iter()
            .filter(|e| e["id"] == serde_json::json!(pty))
            .cloned()
            .collect()
    }

    /// Hears `ws` until `done`, or for at most ten seconds: whether `done`.
    async fn heard_within(ws: &mut Ws, heard: &mut Heard, done: impl Fn(&Heard) -> bool) -> bool {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !done(heard) {
            let Ok(answer) = tokio::time::timeout_at(deadline, next(ws)).await else {
                return false;
            };
            match answer {
                Answer::Frame(DesktopFrame::Event { payload, .. }) => heard.events.push(payload),
                Answer::Frame(
                    answer @ (DesktopFrame::OkJson { .. } | DesktopFrame::Error { .. }),
                ) => heard.answers.push(answer),
                Answer::Frame(_) => {}
                _ => return false,
            }
        }
        true
    }

    /// An agent hook's mark, as the shell prints it into the terminal.
    fn agent_mark(event: &str) -> Vec<u8> {
        format!(
            "printf '\\033]777;{}{event}\\007'\r",
            crate::modules::agent::MARKER
        )
        .into_bytes()
    }

    /// A desktop agent's waits reach the phone with the desktop's own
    /// terminal id, as they happen and as they clear. A phone that starts
    /// listening later, as one does after a relaunch or a dropped link, is
    /// told at once where that agent stands, and so is one listening while
    /// no agent runs there.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_desktop_agents_waits_reach_a_listening_phone_and_a_late_one_hears_where_it_stands() {
        let _fresh = testing::fresh();
        const ON_AGENT: u32 = 51;
        let agent_event = crate::modules::pty::AGENT_EVENT;
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let server = testing::serve(&declaration(Some(SESSION_COMMANDS)), app.handle())
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let pty = desktop_terminal(&app).await;
        let listen = |id| {
            with_args(
                id,
                "plugin:event|listen",
                serde_json::json!({"event": agent_event, "target": {"kind": "Any"}, "handler": ON_AGENT}),
            )
        };
        let now = |agent: Option<&str>, state: Option<&str>| serde_json::json!({"id": pty, "kind": "now", "agent": agent, "state": state, "idle": false});
        let signal = |kind: &str, agent: Option<&str>| serde_json::json!({"id": pty, "kind": kind, "agent": agent, "idle": false});

        let mut early = phone(&server).await;
        let mut early_heard = Heard::default();
        send(&mut early, listen(1)).await;
        let early_listening = heard_within(&mut early, &mut early_heard, |h| {
            h.answered(1).is_some() && !agent_events(h, pty).is_empty()
        })
        .await;
        crate::modules::pty::test_support::desktop_write(pty, &agent_mark("attention"))
            .expect("the desktop types");
        let early_waited = heard_within(&mut early, &mut early_heard, |h| {
            agent_events(h, pty).len() >= 3
        })
        .await;

        let mut late = phone(&server).await;
        let mut late_heard = Heard::default();
        send(&mut late, listen(1)).await;
        let late_told = heard_within(&mut late, &mut late_heard, |h| {
            h.answered(1).is_some() && !agent_events(h, pty).is_empty()
        })
        .await;

        crate::modules::pty::test_support::desktop_write(pty, &agent_mark("working"))
            .expect("the desktop types");
        let early_cleared = heard_within(&mut early, &mut early_heard, |h| {
            agent_events(h, pty).len() >= 4
        })
        .await;
        let mut later = phone(&server).await;
        let mut later_heard = Heard::default();
        send(&mut later, listen(1)).await;
        let later_told = heard_within(&mut later, &mut later_heard, |h| {
            h.answered(1).is_some() && !agent_events(h, pty).is_empty()
        })
        .await;
        crate::modules::pty::pty_close(app.handle().clone(), tauri::Manager::state(&app), pty)
            .expect("the desktop closes");

        assert_eq!(
            (
                (
                    early_listening,
                    early_waited,
                    late_told,
                    early_cleared,
                    later_told
                ),
                agent_events(&early_heard, pty),
                agent_events(&late_heard, pty),
                agent_events(&later_heard, pty),
            ),
            (
                (true, true, true, true, true),
                vec![
                    now(None, None),
                    signal("started", Some("claude")),
                    signal("attention", None),
                    signal("working", None),
                ],
                vec![now(Some("claude"), Some("attention"))],
                vec![now(Some("claude"), Some("working"))],
            ),
        );
    }

    /// No terminal is a phone's own: an agent in one a phone
    /// started is heard by every paired phone, live and caught up, as the
    /// agent in one the desktop opened is.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_agent_in_a_terminal_a_phone_started_is_heard_by_every_phone() {
        let _fresh = testing::fresh();
        const ON_AGENT: u32 = 52;
        let agent_event = crate::modules::pty::AGENT_EVENT;
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let declared = declared_holding(Some(SESSION_COMMANDS), &BOUNDS, SHORT_HOLD_MS);
        let server = testing::serve(&declared, app.handle())
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let desk = desktop_terminal(&app).await;
        let mut mine = phone(&server).await;
        let mut other = phone(&server).await;
        let own = open_pty(&mut mine, 1).await;
        let listen = |id| {
            with_args(
                id,
                "plugin:event|listen",
                serde_json::json!({"event": agent_event, "target": {"kind": "Any"}, "handler": ON_AGENT}),
            )
        };
        let now = |pty: u32, agent: Option<&str>, state: Option<&str>| serde_json::json!({"id": pty, "kind": "now", "agent": agent, "state": state, "idle": false});
        let signal = |pty: u32, kind: &str, agent: Option<&str>| serde_json::json!({"id": pty, "kind": kind, "agent": agent, "idle": false});

        let (mut mine_heard, mut other_heard) = (Heard::default(), Heard::default());
        send(&mut mine, listen(2)).await;
        send(&mut other, listen(1)).await;
        let mine_listening = heard_within(&mut mine, &mut mine_heard, |h| {
            h.answered(2).is_some() && !agent_events(h, desk).is_empty()
        })
        .await;
        let other_listening = heard_within(&mut other, &mut other_heard, |h| {
            h.answered(1).is_some() && !agent_events(h, desk).is_empty()
        })
        .await;

        // The agent in the phone's terminal waits; the desktop's waits after
        // it, so the other phone hearing the desktop's wait has had every
        // earlier signal.
        desktop_types(own, &agent_mark("attention")).await;
        let mine_waited = heard_within(&mut mine, &mut mine_heard, |h| {
            agent_events(h, own).len() >= 3
        })
        .await;
        crate::modules::pty::test_support::desktop_write(desk, &agent_mark("attention"))
            .expect("the desktop types");
        let other_heard_desk = heard_within(&mut other, &mut other_heard, |h| {
            agent_events(h, desk).len() >= 3
        })
        .await;

        let mut late = phone(&server).await;
        let mut late_heard = Heard::default();
        send(&mut late, listen(1)).await;
        let late_told = heard_within(&mut late, &mut late_heard, |h| {
            h.answered(1).is_some() && !agent_events(h, desk).is_empty()
        })
        .await;
        send(&mut mine, listen(3)).await;
        let mine_told = heard_within(&mut mine, &mut mine_heard, |h| {
            h.answered(3).is_some() && agent_events(h, own).len() >= 4
        })
        .await;
        for pty in [own, desk] {
            crate::modules::pty::pty_close(app.handle().clone(), tauri::Manager::state(&app), pty)
                .expect("the terminal closes");
        }

        assert_eq!(
            (
                (
                    mine_listening,
                    other_listening,
                    mine_waited,
                    other_heard_desk,
                    late_told,
                    mine_told
                ),
                agent_events(&mine_heard, own),
                agent_events(&other_heard, own),
                agent_events(&late_heard, own),
                agent_events(&other_heard, desk),
                agent_events(&late_heard, desk),
            ),
            (
                (true, true, true, true, true, true),
                vec![
                    now(own, None, None),
                    signal(own, "started", Some("claude")),
                    signal(own, "attention", None),
                    now(own, Some("claude"), Some("attention")),
                ],
                vec![
                    now(own, None, None),
                    signal(own, "started", Some("claude")),
                    signal(own, "attention", None),
                ],
                vec![now(own, Some("claude"), Some("attention"))],
                vec![
                    now(desk, None, None),
                    signal(desk, "started", Some("claude")),
                    signal(desk, "attention", None),
                ],
                vec![now(desk, Some("claude"), Some("attention"))],
            ),
        );
    }

    const ATTACH_COMMANDS: &str =
        "pty_write,pty_resize,remote_sessions,remote_pty_attach,plugin:event|*";

    enum Piece {
        Json(serde_json::Value),
        Raw(Vec<u8>),
    }

    /// One phone's view of an attached session: the `onData` stream in order,
    /// every call's answer, and every EVENT.
    #[derive(Default)]
    struct Viewer {
        pieces: Vec<Piece>,
        answers: Vec<DesktopFrame>,
        events: Vec<DesktopFrame>,
        stray: Vec<Answer>,
        /// The `onData` channel ended. Its end and a call's answer are both
        /// normal frames in no set order, so the watch reads on past it; a
        /// wait for more output after it fails at `next`'s 15 s bound.
        ended: bool,
    }

    impl Viewer {
        fn answered(&self, id: u32) -> Option<&DesktopFrame> {
            self.answers.iter().find(|f| {
                matches!(f, DesktopFrame::OkJson { id: got, .. } | DesktopFrame::Error { id: got, .. } if *got == id)
            })
        }

        fn output(&self) -> Vec<u8> {
            self.pieces
                .iter()
                .filter_map(|p| match p {
                    Piece::Raw(b) => Some(b.as_slice()),
                    Piece::Json(_) => None,
                })
                .flatten()
                .copied()
                .collect()
        }

        fn saw(&self, json: &serde_json::Value) -> bool {
            self.pieces
                .iter()
                .any(|p| matches!(p, Piece::Json(v) if v == json))
        }

        /// The output read live since the newest replay ended; nothing while
        /// a replay is still arriving.
        fn live_since_replays(&self) -> Vec<u8> {
            let newest = self
                .pieces
                .iter()
                .rposition(|p| matches!(p, Piece::Json(v) if v.get("replay").is_some()));
            let from = match newest {
                Some(at) if matches!(&self.pieces[at], Piece::Json(v) if *v == replay_end()) => {
                    at + 1
                }
                Some(_) => return Vec::new(),
                None => 0,
            };
            self.pieces[from..]
                .iter()
                .filter_map(|p| match p {
                    Piece::Raw(b) => Some(b.as_slice()),
                    Piece::Json(_) => None,
                })
                .flatten()
                .copied()
                .collect()
        }
    }

    /// Where `watch_until` reads its frames: the phone's socket, or a script
    /// for a test of the watch itself.
    trait Frames {
        async fn frame(&mut self) -> Answer;
    }

    impl Frames for Ws {
        async fn frame(&mut self) -> Answer {
            next(self).await
        }
    }

    /// Read out, a script answers as a socket that sent nothing more.
    impl Frames for std::collections::VecDeque<Answer> {
        async fn frame(&mut self) -> Answer {
            self.pop_front()
                .unwrap_or_else(|| Answer::Other("nothing more scripted".to_owned()))
        }
    }

    /// Reads frames into `got` until `done`. Any frame it has no place for
    /// is a stray and ends the watch at once.
    async fn watch_until(
        frames: &mut impl Frames,
        got: &mut Viewer,
        done: impl Fn(&Viewer) -> bool,
    ) {
        while !done(got) {
            match frames.frame().await {
                Answer::Frame(DesktopFrame::ChRaw {
                    channel: ON_DATA,
                    bytes,
                    ..
                }) => got.pieces.push(Piece::Raw(bytes)),
                Answer::Frame(DesktopFrame::ChJson {
                    channel: ON_DATA,
                    payload,
                    ..
                }) => got.pieces.push(Piece::Json(payload)),
                Answer::Frame(
                    answer @ (DesktopFrame::OkJson { .. } | DesktopFrame::Error { .. }),
                ) => got.answers.push(answer),
                Answer::Frame(event @ DesktopFrame::Event { .. }) => got.events.push(event),
                Answer::Frame(DesktopFrame::ChEnd {
                    channel: ON_DATA, ..
                }) => got.ended = true,
                stray => {
                    got.stray.push(stray);
                    return;
                }
            }
        }
    }

    fn attach_to(id: u32, pty: u32, device: &str) -> PhoneFrame {
        with_args(
            id,
            "remote_pty_attach",
            serde_json::json!({"id": pty, "onData": format!("__CHANNEL__:{ON_DATA}"), "device": device}),
        )
    }

    fn typed(id: u32, pty: u32, bytes: &[u8]) -> PhoneFrame {
        PhoneFrame::CallRaw {
            id,
            cmd: "pty_write".to_owned(),
            headers: vec![("x-pty-id".to_owned(), pty.to_string())],
            body: bytes.to_vec(),
        }
    }

    fn replay_end() -> serde_json::Value {
        serde_json::json!({"replay": "end"})
    }

    /// Sends `frame` and watches until its answer arrives.
    async fn ask(ws: &mut Ws, got: &mut Viewer, frame: PhoneFrame) -> DesktopFrame {
        let id = match &frame {
            PhoneFrame::Call { id, .. } | PhoneFrame::CallRaw { id, .. } => *id,
        };
        send(ws, frame).await;
        watch_for_answer(ws, got, id).await
    }

    /// Watches until call `id`'s answer arrives.
    async fn watch_for_answer(frames: &mut impl Frames, got: &mut Viewer, id: u32) -> DesktopFrame {
        watch_until(frames, got, |g| g.answered(id).is_some()).await;
        got.answered(id)
            .cloned()
            .unwrap_or_else(|| panic!("call {id} unanswered; stray {:?}", got.stray))
    }

    fn scripted(frames: Vec<DesktopFrame>) -> std::collections::VecDeque<Answer> {
        frames.into_iter().map(Answer::Frame).collect()
    }

    fn answer_3() -> DesktopFrame {
        DesktopFrame::OkJson {
            id: 3,
            value: serde_json::Value::Null,
        }
    }

    /// A closed terminal ends its `onData` channel and answers the close; the
    /// end may come first, and the answer after it still counts.
    #[tokio::test]
    async fn an_answer_after_the_end_of_the_on_data_channel_is_read() {
        let end = DesktopFrame::ChEnd {
            channel: ON_DATA,
            index: 5,
        };
        let mut frames = scripted(vec![end, answer_3()]);
        let mut got = Viewer::default();
        let answer = watch_for_answer(&mut frames, &mut got, 3).await;
        assert_eq!(
            (answer, got.ended, got.stray),
            (answer_3(), true, Vec::new())
        );
    }

    /// Only the `onData` channel is watched: the end of any other is a stray.
    #[tokio::test]
    async fn the_end_of_another_channel_is_a_stray() {
        let end = DesktopFrame::ChEnd {
            channel: ON_DATA + 1,
            index: 5,
        };
        let mut frames = scripted(vec![end.clone(), answer_3()]);
        let mut got = Viewer::default();
        watch_until(&mut frames, &mut got, |g| g.answered(3).is_some()).await;
        assert_eq!(
            (got.stray, got.answers.len(), got.ended, frames.len()),
            (vec![Answer::Frame(end)], 0, false, 1)
        );
    }

    /// An answer that never comes after the end still fails the call.
    #[tokio::test]
    #[should_panic(expected = "call 3 unanswered")]
    async fn no_answer_after_the_end_of_the_on_data_channel_fails() {
        let end = DesktopFrame::ChEnd {
            channel: ON_DATA,
            index: 5,
        };
        let mut frames = scripted(vec![end]);
        watch_for_answer(&mut frames, &mut Viewer::default(), 3).await;
    }

    type Screen = std::sync::Arc<std::sync::Mutex<Vec<u8>>>;

    fn desktop_cat(id: u32) -> (crate::modules::pty::test_support::Spawned, Screen) {
        let screen: Screen = Screen::default();
        let into = screen.clone();
        let channel = tauri::ipc::Channel::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Raw(bytes) = body {
                into.lock().unwrap().extend_from_slice(&bytes);
            }
            Ok(())
        });
        let spawned = crate::modules::pty::test_support::spawn(
            id,
            portable_pty::CommandBuilder::new("/bin/cat"),
            channel,
        );
        (spawned, screen)
    }

    /// Whether `screen` comes to hold `needle` `times` times, counted as
    /// [`occurrences`] counts them over the whole screen. Each poll reads only
    /// the bytes the last poll had not seen.
    async fn shows(screen: &Screen, needle: &[u8], times: usize) -> bool {
        shows_after(screen, 0, needle, times).await
    }

    /// [`shows`], counting only from byte `start` on. A caller passes the
    /// screen's length read before it wrote a needle no earlier byte holds, so
    /// no call scans the megabytes before it.
    async fn shows_after(screen: &Screen, start: usize, needle: &[u8], times: usize) -> bool {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let mut counted = Counted {
            from: start,
            seen: start,
            count: 0,
        };
        while counted.update(&screen.lock().unwrap(), needle) < times {
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        true
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn encrypted_attach_preserves_hundreds_of_sizes_in_a_truncated_real_pty_replay() {
        let _fresh = testing::fresh();
        use crate::modules::pty::{resize_live, test_support::desktop_write};

        const PTY: u32 = 9257;
        const RESIZES: u16 = 600;
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let (spawned, desktop) = desktop_cat(PTY);
        // Short lines stay below the real terminal's canonical input limit.
        // Waiting for both echo and cat output separates each sizing turn.
        let padding = "x".repeat(255);
        for turn in 0..RESIZES {
            resize_live(PTY, 80 + turn, 24 + turn % 17).expect("resize the owned PTY");
            for line in 0..7 {
                let marker = format!("replay-size-{turn:04}-{line}\n");
                let input = format!("{padding}{marker}");
                // Each marker is unique to its turn and line, so the bytes
                // before this write cannot hold it.
                let start = desktop.lock().unwrap().len();
                desktop_write(PTY, input.as_bytes()).expect("write one bounded line to cat");
                assert!(
                    shows_after(&desktop, start, marker.replace('\n', "\r\n").as_bytes(), 2).await,
                    "cat did not confirm output at sizing turn {turn}, line {line}"
                );
            }
        }

        let source_bytes = desktop.lock().unwrap().len();
        let snapshot = crate::modules::pty::remote_attach(PTY).expect("the owned PTY is shared");
        let expected = session_limits().replay(&snapshot.replay);
        drop(snapshot);
        assert!(
            (2 * 1024 * 1024..3 * 1024 * 1024).contains(&source_bytes),
            "expected near 2 MiB of real output, got {source_bytes} bytes"
        );
        assert!(
            expected.truncated,
            "real output must overflow the replay ring"
        );
        assert!(
            expected.sizes.len() > 200,
            "retain hundreds of sizing turns"
        );
        assert!(expected.bytes.len() > source_bytes / 3);
        let expected_sizes: Vec<(u64, u16, u16)> = expected
            .sizes
            .iter()
            .map(|size| (size.at, size.cols, size.rows))
            .collect();

        let server = testing::serve(&declaration(Some(ATTACH_COMMANDS)), app.handle())
            .await
            .expect("the encrypted server starts")
            .expect("a declared bind yields a server");
        let mut phone = phone(&server).await;
        let mut seen = Viewer::default();
        let attached = ask(&mut phone, &mut seen, attach_to(1, PTY, "replay-phone")).await;
        assert!(matches!(attached, DesktopFrame::OkJson { id: 1, .. }));
        watch_until(&mut phone, &mut seen, |view| view.saw(&replay_end())).await;
        assert!(
            seen.stray.is_empty(),
            "replay transport closed: {:?}",
            seen.stray
        );
        assert!(seen.saw(&serde_json::json!({"replay": "begin", "truncated": true})));
        assert!(seen.saw(&replay_end()), "the replay must finish");
        let delivered = seen.output();
        let mut sizes = Vec::<(u64, u16, u16)>::new();
        let mut sizes_messages = 0;
        for piece in &seen.pieces {
            if let Piece::Json(payload) = piece {
                if payload["replay"] == "sizes" {
                    sizes_messages += 1;
                    sizes.extend(
                        serde_json::from_value::<Vec<(u64, u16, u16)>>(payload["sizes"].clone())
                            .expect("each encrypted sizes message contains complete triples"),
                    );
                }
            }
        }
        assert_eq!(sizes, expected_sizes, "no sizing turn is lost or reordered");
        assert!(sizes.iter().all(|size| size.0 <= delivered.len() as u64));
        assert!(sizes.windows(2).all(|pair| pair[0].0 <= pair[1].0));
        assert_eq!(
            delivered, expected.bytes,
            "the complete sanitized replay arrives"
        );

        let live_start = delivered.len();
        desktop_write(PTY, b"encrypted-replay-live-sentinel\n").expect("cat remains writable");
        watch_until(&mut phone, &mut seen, |view| {
            occurrences(
                &view.output()[live_start..],
                b"encrypted-replay-live-sentinel\r\n",
            ) == 2
        })
        .await;
        assert!(
            seen.stray.is_empty(),
            "live transport closed: {:?}",
            seen.stray
        );
        assert_eq!(
            occurrences(
                &seen.output()[live_start..],
                b"encrypted-replay-live-sentinel\r\n"
            ),
            2,
            "both echo and cat output arrive after replay-end"
        );
        assert!(spawned.alive(), "the owned cat remains live");
        eprintln!(
            "encrypted real PTY: {RESIZES} resizes, {source_bytes} source bytes, {} replay bytes, {} complete triples in {sizes_messages} sizes messages; live sentinel received",
            delivered.len(), sizes.len()
        );
        drop(phone);
        drop(server.stop());
        drop(spawned);
    }

    fn held_by(answer: &DesktopFrame, device: &str) -> bool {
        matches!(answer, DesktopFrame::Error { message, .. }
            if message.starts_with("session_held:") && message.contains(&format!("{device:?}")))
    }

    fn refused(answer: &DesktopFrame, id: u32, needles: &[&str]) -> bool {
        matches!(answer, DesktopFrame::Error { id: got, message }
            if *got == id && needles.iter().all(|n| message.contains(n)))
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_attached_desktop_session_over_rpc_is_sanitized_absorbed_and_typed_by_either_phone()
    {
        let _fresh = testing::fresh();
        const PTY: u32 = 9201;
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let (spawned, desktop) = desktop_cat(PTY);
        crate::modules::pty::test_support::desktop_write(PTY, b"\x1b]52;c;aGk=\x07before\n")
            .expect("the desktop writes");
        let before_in_ring = shows(&desktop, b"before\r\n", 2).await;
        // 1ms: this test is about the filters, so nothing here should wait on
        // whoever typed last. The switch itself has its own tests.
        let server = testing::serve(
            &declared_holding(Some(ATTACH_COMMANDS), &BOUNDS, "1"),
            app.handle(),
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");

        let mut a = phone(&server).await;
        let mut seen_a = Viewer::default();
        let sessions = ask(&mut a, &mut seen_a, plain(1, "remote_sessions")).await;
        let listed = matches!(&sessions, DesktopFrame::OkJson { value, .. }
            if value.as_array().is_some_and(|all| all.iter().any(|s| s["id"] == PTY && s["cols"] == 80 && s["rows"] == 24)));
        let mut attached = ask(&mut a, &mut seen_a, attach_to(2, PTY, "phone-a")).await;
        let a_connection = attach_connection(&mut attached);
        watch_until(&mut a, &mut seen_a, |g| g.saw(&replay_end())).await;
        let head: Vec<serde_json::Value> = seen_a
            .pieces
            .iter()
            .filter_map(|p| match p {
                Piece::Json(v) => Some(v.clone()),
                Piece::Raw(_) => None,
            })
            .collect();
        let replayed = seen_a.output();

        let wrote = ask(&mut a, &mut seen_a, typed(3, PTY, b"a\x1b[24;80Rb\n")).await;
        let absorbed = shows(&desktop, b"ab\r\n", 2).await;
        crate::modules::pty::test_support::desktop_write(PTY, b"\x1b]52;c;aGk=\x07Z\nend-marker\n")
            .expect("the desktop writes");
        watch_until(&mut a, &mut seen_a, |g| {
            occurrences(&g.output(), b"end-marker\r\n") >= 2
        })
        .await;
        let resized = ask(
            &mut a,
            &mut seen_a,
            with_args(
                4,
                "pty_resize",
                serde_json::json!({"id": PTY, "cols": 10, "rows": 5}),
            ),
        )
        .await;

        let mut b = phone(&server).await;
        let mut seen_b = Viewer::default();
        let mut b_attached = ask(&mut b, &mut seen_b, attach_to(1, PTY, "phone-b")).await;
        // Each phone is told which connection it IS, and no two share one:
        // without it neither can tell its own hold from the other end's.
        let named_apart = match (a_connection, attach_connection(&mut b_attached)) {
            (Some(a), Some(b)) => a != b && a != crate::modules::remote::share::DESKTOP_CONNECTION,
            _ => false,
        };
        let b_wrote = ask(&mut b, &mut seen_b, typed(2, PTY, b"x-from-b\n")).await;
        let b_typed = shows(&desktop, b"x-from-b\r\n", 2).await;
        drop(a);

        let desktop = desktop.lock().unwrap().clone();
        let phone_a = seen_a.output();
        assert_eq!(
            (
                (
                    before_in_ring,
                    listed,
                    attach_size(&attached),
                    head.first().cloned(),
                    head.get(1).cloned(),
                    occurrences(&replayed, b"before\r\n") >= 2,
                ),
                (
                    occurrences(&phone_a, b"\x1b]52"),
                    wrote,
                    absorbed,
                    occurrences(&desktop, b"24;80R"),
                    matches!(&resized, DesktopFrame::OkJson { id: 4, value } if value.is_null()),
                ),
                (
                    b_attached,
                    b_wrote.clone(),
                    b_typed,
                    spawned.alive(),
                    named_apart,
                ),
            ),
            (
                (
                    true,
                    true,
                    serde_json::json!({"cols": 80, "rows": 24}),
                    Some(serde_json::json!({"size": {"cols": 80, "rows": 24}})),
                    Some(serde_json::json!({"replay": "begin", "truncated": false})),
                    true,
                ),
                (
                    0,
                    DesktopFrame::OkJson {
                        id: 3,
                        value: serde_json::Value::Null,
                    },
                    true,
                    0,
                    true,
                ),
                (
                    DesktopFrame::OkJson {
                        id: 1,
                        // The declared resend bound rides the attach reply: the
                        // phone must never compile one in.
                        value: serde_json::json!({
                            "cols": 80,
                            "rows": 24,
                            "typingWaitLimitMs": 10_000,
                        }),
                    },
                    DesktopFrame::OkJson {
                        id: 2,
                        value: serde_json::Value::Null,
                    },
                    true,
                    true,
                    true,
                ),
            ),
            "sessions {sessions:?}\nresized {resized:?}\nb wrote {b_wrote:?}\nphone a {:?}\ndesktop {:?}\nstray a {:?} b {:?}",
            String::from_utf8_lossy(&phone_a),
            String::from_utf8_lossy(&desktop),
            seen_a.stray,
            seen_b.stray,
        );
    }

    /// The desktop's size, as the attach answered it.
    /// The connection the attach reply names, taken out of the compared body:
    /// the counter is process-wide, so the number depends on what else ran.
    fn attach_connection(answer: &mut DesktopFrame) -> Option<u64> {
        match answer {
            DesktopFrame::OkJson { value, .. } => value
                .as_object_mut()
                .and_then(|o| o.remove("connection"))
                .and_then(|c| c.as_u64()),
            other => panic!("remote_pty_attach answered {other:?}"),
        }
    }

    fn attach_size(answer: &DesktopFrame) -> serde_json::Value {
        match answer {
            DesktopFrame::OkJson { value, .. } => {
                serde_json::json!({"cols": value["cols"], "rows": value["rows"]})
            }
            other => panic!("remote_pty_attach answered {other:?}"),
        }
    }

    /// Milliseconds the refusal says to wait, which is what makes it
    /// self-clearing: the refused side resends itself.
    fn retry_after_ms(answer: &DesktopFrame) -> Option<u64> {
        let DesktopFrame::Error { message, .. } = answer else {
            return None;
        };
        message
            .split("retry_after_ms=")
            .nth(1)?
            .trim()
            .parse::<u64>()
            .ok()
    }

    /// The whole switching rule: attaching claims nothing, typing moves
    /// control, and the other side waits only out the declared window.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn control_follows_whoever_typed_last_and_switches_once_that_side_stops() {
        let _fresh = testing::fresh();
        const PTY: u32 = 9203;
        const HOLD: Duration = Duration::from_millis(150);
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let (spawned, desktop) = desktop_cat(PTY);
        let server = testing::serve(
            &declared_holding(Some(ATTACH_COMMANDS), &BOUNDS, "150"),
            app.handle(),
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");

        let mut a = phone(&server).await;
        let mut seen_a = Viewer::default();
        let mut b = phone(&server).await;
        let mut seen_b = Viewer::default();
        // Both attached before either types: attaching grants nothing.
        ask(&mut a, &mut seen_a, attach_to(1, PTY, "phone-a")).await;
        ask(&mut b, &mut seen_b, attach_to(1, PTY, "phone-b")).await;

        let a_typed = ask(&mut a, &mut seen_a, typed(2, PTY, b"one\n")).await;
        let b_mid_burst = ask(&mut b, &mut seen_b, typed(2, PTY, b"two\n")).await;
        tokio::time::sleep(HOLD + Duration::from_millis(50)).await;
        let b_after = ask(&mut b, &mut seen_b, typed(3, PTY, b"two\n")).await;
        let a_now_waits = ask(&mut a, &mut seen_a, typed(3, PTY, b"three\n")).await;
        let both_landed =
            shows(&desktop, b"one\r\n", 2).await && shows(&desktop, b"two\r\n", 2).await;

        let screen = desktop.lock().unwrap().clone();
        assert_eq!(
            (
                a_typed.clone(),
                held_by(&b_mid_burst, "phone-a"),
                retry_after_ms(&b_mid_burst).is_some_and(|ms| ms > 0 && ms <= 150),
                b_after.clone(),
                held_by(&a_now_waits, "phone-b"),
                both_landed,
                occurrences(&screen, b"three"),
                spawned.alive(),
            ),
            (
                DesktopFrame::OkJson {
                    id: 2,
                    value: serde_json::Value::Null,
                },
                true,
                true,
                DesktopFrame::OkJson {
                    id: 3,
                    value: serde_json::Value::Null,
                },
                true,
                true,
                0,
                true,
            ),
            "a {a_typed:?}\nb mid-burst {b_mid_burst:?}\nb after {b_after:?}\na now {a_now_waits:?}\ndesktop {:?}",
            String::from_utf8_lossy(&screen),
        );
    }

    /// The developer's own case: he types on the phone, then turns to the Mac.
    /// The Mac is never delayed or refused, and it takes control back by
    /// typing — while both sides keep seeing everything.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_mac_takes_control_back_by_typing_and_both_sides_see_both() {
        let _fresh = testing::fresh();
        const PTY: u32 = 9204;
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let (spawned, desktop) = desktop_cat(PTY);
        let server = testing::serve(&declaration(Some(ATTACH_COMMANDS)), app.handle())
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");

        let mut ip = phone(&server).await;
        let mut seen = Viewer::default();
        ask(&mut ip, &mut seen, attach_to(1, PTY, "iphone")).await;
        watch_until(&mut ip, &mut seen, |g| g.saw(&replay_end())).await;

        let phone_typed = ask(&mut ip, &mut seen, typed(2, PTY, b"from-phone\n")).await;
        let phone_landed = shows(&desktop, b"from-phone\r\n", 2).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        let mac = crate::modules::pty::test_support::desktop_write(PTY, b"from-mac\n");
        let mac_landed = shows(&desktop, b"from-mac\r\n", 2).await;
        let phone_now_waits = ask(&mut ip, &mut seen, typed(3, PTY, b"again\n")).await;
        watch_until(&mut ip, &mut seen, |g| {
            occurrences(&g.output(), b"from-mac\r\n") >= 2
        })
        .await;
        let mirrored = seen.output();

        let screen = desktop.lock().unwrap().clone();
        assert_eq!(
            (
                phone_typed.clone(),
                phone_landed,
                mac,
                mac_landed,
                held_by(&phone_now_waits, "this Mac"),
                occurrences(&mirrored, b"from-phone\r\n") >= 2,
                occurrences(&screen, b"again"),
                spawned.alive(),
            ),
            (
                DesktopFrame::OkJson {
                    id: 2,
                    value: serde_json::Value::Null,
                },
                true,
                Ok(()),
                true,
                true,
                true,
                0,
                true,
            ),
            "phone {phone_typed:?}\nwaits {phone_now_waits:?}\nmirrored {:?}\ndesktop {:?}",
            String::from_utf8_lossy(&mirrored),
            String::from_utf8_lossy(&screen),
        );
    }

    /// One PTY, one size: the screen of whoever used the terminal last. The
    /// phone says what fits it on attach and nothing moves until it takes
    /// control; the Mac's own size waits while the phone has it and comes back
    /// the moment the Mac types, or the moment the phone goes away. A
    /// terminal's own answers to a query, from either app, move nothing.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_terminal_takes_the_size_of_whoever_takes_control() {
        let _fresh = testing::fresh();
        use tauri::Manager as _;
        const PTY: u32 = 9206;
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let (spawned, desktop) = desktop_cat(PTY);
        let server = testing::serve(
            &declared_holding(Some(ATTACH_COMMANDS), &BOUNDS, "1"),
            app.handle(),
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let size = || crate::modules::pty::live_size(PTY);
        let resize = |id: u32, cols: u16, rows: u16| {
            with_args(
                id,
                "pty_resize",
                serde_json::json!({"id": PTY, "cols": cols, "rows": rows}),
            )
        };
        let sized =
            |cols: u16, rows: u16| serde_json::json!({"size": {"cols": cols, "rows": rows}});

        let mut ip = phone(&server).await;
        let mut seen = Viewer::default();
        ask(&mut ip, &mut seen, attach_to(1, PTY, "iphone")).await;
        watch_until(&mut ip, &mut seen, |g| g.saw(&replay_end())).await;
        let told = ask(&mut ip, &mut seen, resize(2, 43, 28)).await;
        let attached_only = size();
        // Zero is not a size: a pty at zero cells has nowhere to put a
        // character, and the terminal would be kept there until someone typed.
        let no_cols = ask(&mut ip, &mut seen, resize(7, 0, 28)).await;
        let no_rows = ask(&mut ip, &mut seen, resize(8, 43, 0)).await;
        let zero_moved_nothing = size();

        ask(&mut ip, &mut seen, typed(3, PTY, b"phone\n")).await;
        let phone_took = size();
        // What the DESKTOP's own view reads: the size rides the ownership word,
        // because a window that may not move the PTY has no other way to learn
        // its grid moved.
        let told_the_desktop = super::super::share::owner_of(PTY)
            .and_then(|o| o.size)
            .map(|s| (s.cols, s.rows));
        watch_until(&mut ip, &mut seen, |g| g.saw(&sized(43, 28))).await;
        ask(&mut ip, &mut seen, resize(4, 60, 20)).await;
        let phone_turned = size();

        let mac_resized = crate::modules::pty::pty_resize(
            app.state::<crate::modules::pty::PtyState>(),
            PTY,
            120,
            40,
        );
        let mac_waits = size();
        tokio::time::sleep(Duration::from_millis(20)).await;
        let mac_answered =
            crate::modules::pty::test_support::desktop_write(PTY, b"\x1b[5;1R\x1b[I");
        let mac_answer_moved_nothing = size();
        let mac = crate::modules::pty::test_support::desktop_write(PTY, b"mac\n");
        let mac_took = size();
        let mac_landed = shows(&desktop, b"mac\r\n", 2).await;

        tokio::time::sleep(Duration::from_millis(20)).await;
        ask(&mut ip, &mut seen, typed(5, PTY, b"\x1b[24;80R")).await;
        let phone_answer_moved_nothing = size();
        ask(&mut ip, &mut seen, typed(6, PTY, b"again\n")).await;
        let phone_again = size();
        drop(ip);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while size() != Some((120, 40)) && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let phone_gone = size();

        assert_eq!(
            (
                (
                    told.clone(),
                    attached_only,
                    phone_took,
                    phone_turned,
                    mac_resized,
                    mac_waits,
                ),
                (
                    mac_answered,
                    mac_answer_moved_nothing,
                    mac,
                    mac_took,
                    mac_landed
                ),
                (
                    phone_answer_moved_nothing,
                    phone_again,
                    phone_gone,
                    spawned.alive(),
                ),
                (
                    refused(&no_cols, 7, &["`cols`", "at least 1 cell"]),
                    refused(&no_rows, 8, &["`rows`", "at least 1 cell"]),
                    zero_moved_nothing,
                    told_the_desktop,
                ),
            ),
            (
                (
                    DesktopFrame::OkJson {
                        id: 2,
                        value: serde_json::Value::Null,
                    },
                    Some((80, 24)),
                    Some((43, 28)),
                    Some((60, 20)),
                    Ok(()),
                    Some((60, 20)),
                ),
                (Ok(()), Some((60, 20)), Ok(()), Some((120, 40)), true),
                (Some((120, 40)), Some((60, 20)), Some((120, 40)), true),
                (true, true, Some((80, 24)), Some((43, 28))),
            ),
            "told {told:?}\nno cols {no_cols:?}\nno rows {no_rows:?}\nstray {:?}",
            seen.stray,
        );
    }

    /// Scrolling a full-screen program from the phone sends it wheel
    /// steps, and reading is not typing. The steps reach the program, while
    /// the terminal keeps its owner and its size; a key typed after them
    /// takes it as before.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_phones_wheel_steps_reach_the_program_and_never_take_the_terminal() {
        let _fresh = testing::fresh();
        const PTY: u32 = 9301;
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let (spawned, desktop) = desktop_cat(PTY);
        let server = testing::serve(
            &declared_holding(Some(ATTACH_COMMANDS), &BOUNDS, "1"),
            app.handle(),
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let size = || crate::modules::pty::live_size(PTY);
        let owner = || super::super::share::owner_of(PTY).and_then(|o| o.owner);

        let mut ip = phone(&server).await;
        let mut seen = Viewer::default();
        ask(&mut ip, &mut seen, attach_to(1, PTY, "iphone")).await;
        watch_until(&mut ip, &mut seen, |g| g.saw(&replay_end())).await;
        let screen = with_args(
            2,
            "pty_resize",
            serde_json::json!({"id": PTY, "cols": 43, "rows": 28}),
        );
        ask(&mut ip, &mut seen, screen).await;
        let mut scrolled = Vec::new();
        for (id, step) in [
            (3, &b"\x1b[<64;10;5M"[..]),
            (4, b"\x1b[<65;10;5M"),
            (5, b"\x1b[M`*%"),
        ] {
            scrolled.push(ask(&mut ip, &mut seen, typed(id, PTY, step)).await);
        }
        let landed = shows(&desktop, b"<65;10;5M", 1).await;
        let after_scroll = (size(), owner());

        ask(&mut ip, &mut seen, typed(6, PTY, b"k")).await;
        let after_key = (size(), owner().map(|o| o.device));

        let ok = |id| DesktopFrame::OkJson {
            id,
            value: serde_json::Value::Null,
        };
        assert_eq!(
            (scrolled, landed, after_scroll, after_key, spawned.alive()),
            (
                vec![ok(3), ok(4), ok(5)],
                true,
                (Some((80, 24)), None),
                (Some((43, 28)), Some("iphone".to_owned())),
                true,
            ),
            "desktop {:?}\nstray {:?}",
            String::from_utf8_lossy(&desktop.lock().unwrap()),
            seen.stray,
        );
    }

    /// A phone attaching to a full-screen program that has printed
    /// more than the replay keeps. The replay opens in the program's modes,
    /// though the bytes that set them are long gone, and the program is made
    /// to draw its whole screen again, since the cut replay holds only its
    /// newest changes to it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_phone_attaching_to_a_cut_full_screen_program_gets_its_modes_and_a_repaint() {
        let _fresh = testing::fresh();
        const PTY: u32 = 9302;
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let (spawned, screen) = resize_listener(PTY, Flood::AtStart);
        let ready = shows(&screen, b"ready-42", 1).await;
        let server = testing::serve(
            &declared_holding(Some(ATTACH_COMMANDS), &BOUNDS, "1"),
            app.handle(),
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");

        let mut ip = phone(&server).await;
        let mut seen = Viewer::default();
        ask(&mut ip, &mut seen, attach_to(1, PTY, "iphone")).await;
        watch_until(&mut ip, &mut seen, |g| g.saw(&replay_end())).await;
        // Ends on its own once nothing more arrives, so a missing repaint
        // fails below rather than hanging.
        watch_until(&mut ip, &mut seen, |g| {
            occurrences(&g.output(), REDRAWN_AT_ITS_SIZE) > 0
        })
        .await;
        let begin = seen.pieces.iter().find_map(|p| match p {
            Piece::Json(v) if v.get("replay").is_some() => Some(v.clone()),
            _ => None,
        });
        let output = seen.output();

        assert_eq!(
            (
                ready,
                begin,
                output.starts_with(b"\x1b[?1049h\x1b[?1002h\x1b[?1006h"),
                occurrences(&output, REDRAWN_AT_ITS_SIZE) > 0,
                crate::modules::pty::live_size(PTY),
                spawned.alive(),
            ),
            (
                true,
                Some(serde_json::json!({"replay": "begin", "truncated": true})),
                true,
                true,
                Some((80, 24)),
                true,
            ),
            "phone opens {:?}\nphone ends {:?}",
            String::from_utf8_lossy(&output[..64.min(output.len())]),
            String::from_utf8_lossy(&output[output.len().saturating_sub(200)..]),
        );
    }

    /// On a resync, a phone that fell behind a full-screen program is
    /// sent a fresh replay, cut like any other, so the program draws its whole
    /// screen again then too. The replay it attached to was whole, so nothing
    /// was redrawn before it fell behind.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_phone_resynced_to_a_cut_full_screen_program_gets_a_repaint() {
        let _fresh = testing::fresh();
        const PTY: u32 = 9303;
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let (spawned, screen) = resize_listener(PTY, Flood::Never);
        let ready = shows(&screen, b"ready-42", 1).await;
        let server = testing::serve(
            &declared_holding(Some(ATTACH_COMMANDS), &BOUNDS, "1"),
            app.handle(),
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");

        let mut ip = phone(&server).await;
        let mut seen = Viewer::default();
        ask(&mut ip, &mut seen, attach_to(1, PTY, "iphone")).await;
        watch_until(&mut ip, &mut seen, |g| g.saw(&replay_end())).await;
        let whole = seen.saw(&serde_json::json!({"replay": "begin", "truncated": false}));
        spawned.outrun_viewers();
        let cut = serde_json::json!({"replay": "begin", "truncated": true});
        watch_until(&mut ip, &mut seen, |g| g.saw(&cut)).await;
        let resynced = seen.saw(&cut);
        watch_until(&mut ip, &mut seen, |g| {
            occurrences(&g.output(), REDRAWN_AT_ITS_SIZE) > 0
        })
        .await;
        let output = seen.output();

        assert_eq!(
            (
                ready,
                whole,
                resynced,
                occurrences(&output, REDRAWN_AT_ITS_SIZE) > 0,
                crate::modules::pty::live_size(PTY),
                spawned.alive(),
            ),
            (true, true, true, true, Some((80, 24)), true),
            "phone ends {:?}\nstray {:?}",
            String::from_utf8_lossy(&output[output.len().saturating_sub(200)..]),
            seen.stray,
        );
    }

    /// The repaint on an attach holds for a program a busy machine does not
    /// run while its terminal is a row taller. The program reads the size only when it
    /// runs, so it must still find a size it has not seen and redraw.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_phone_attaching_to_a_cut_full_screen_program_gets_a_repaint_though_the_program_runs_late(
    ) {
        let _fresh = testing::fresh();
        const PTY: u32 = 9304;
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let (spawned, screen) = resize_listener(PTY, Flood::AtStart);
        let ready = shows(&screen, b"ready-42", 1).await;
        let server = testing::serve(
            &declared_holding(Some(ATTACH_COMMANDS), &BOUNDS, "1"),
            app.handle(),
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");

        let stopped = Stopped::stop(&spawned);
        let mut ip = phone(&server).await;
        let mut seen = Viewer::default();
        ask(&mut ip, &mut seen, attach_to(1, PTY, "iphone")).await;
        let cut = serde_json::json!({"replay": "begin", "truncated": true});
        watch_until(&mut ip, &mut seen, |g| g.saw(&cut)).await;
        let attached_cut = seen.saw(&cut);
        let over = go_on_after_repaints(&mut ip, &mut seen, &spawned, stopped).await;
        watch_until(&mut ip, &mut seen, |g| {
            occurrences(&g.output(), REDRAWN_AT_ITS_SIZE) > 0
        })
        .await;
        let output = seen.output();

        assert_eq!(
            (
                ready,
                attached_cut,
                over,
                occurrences(&output, REDRAWN_AT_ITS_SIZE) > 0,
                crate::modules::pty::live_size(PTY),
                spawned.alive(),
            ),
            (true, true, true, true, Some((80, 24)), true),
            "phone ends {:?}\nstray {:?}",
            String::from_utf8_lossy(&output[output.len().saturating_sub(200)..]),
            seen.stray,
        );
    }

    /// The repaint on a resync holds for a program a busy machine does not
    /// run while its terminal is a row taller: it must still redraw for the phone.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_phone_resynced_to_a_cut_full_screen_program_gets_a_repaint_though_the_program_runs_late(
    ) {
        let _fresh = testing::fresh();
        const PTY: u32 = 9305;
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let (spawned, screen) = resize_listener(PTY, Flood::Never);
        let ready = shows(&screen, b"ready-42", 1).await;
        let server = testing::serve(
            &declared_holding(Some(ATTACH_COMMANDS), &BOUNDS, "1"),
            app.handle(),
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");

        let mut ip = phone(&server).await;
        let mut seen = Viewer::default();
        ask(&mut ip, &mut seen, attach_to(1, PTY, "iphone")).await;
        watch_until(&mut ip, &mut seen, |g| g.saw(&replay_end())).await;
        let whole = seen.saw(&serde_json::json!({"replay": "begin", "truncated": false}));
        let stopped = Stopped::stop(&spawned);
        spawned.outrun_viewers();
        let cut = serde_json::json!({"replay": "begin", "truncated": true});
        watch_until(&mut ip, &mut seen, |g| g.saw(&cut)).await;
        let resynced = seen.saw(&cut);
        let over = go_on_after_repaints(&mut ip, &mut seen, &spawned, stopped).await;
        watch_until(&mut ip, &mut seen, |g| {
            occurrences(&g.output(), REDRAWN_AT_ITS_SIZE) > 0
        })
        .await;
        let output = seen.output();

        assert_eq!(
            (
                ready,
                whole,
                resynced,
                over,
                occurrences(&output, REDRAWN_AT_ITS_SIZE) > 0,
                crate::modules::pty::live_size(PTY),
                spawned.alive(),
            ),
            (true, true, true, true, true, Some((80, 24)), true),
            "phone ends {:?}\nstray {:?}",
            String::from_utf8_lossy(&output[output.len().saturating_sub(200)..]),
            seen.stray,
        );
    }

    /// The taller size is bounded: a program that never answers the taller size keeps it
    /// only until the declared wait limit. The size then goes back though the
    /// program is still stopped, and the phone's live output goes on.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_program_that_never_answers_a_repaint_has_its_size_back_at_the_wait_limit() {
        let _fresh = testing::fresh();
        const PTY: u32 = 9306;
        // Past the 50 ms hold, so the wait limit is what ends the repaint.
        const WAIT_LIMIT: Duration = Duration::from_millis(300);
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let (spawned, screen) = resize_listener(PTY, Flood::AtStart);
        let ready = shows(&screen, b"ready-42", 1).await;
        let mut declared = declared_holding(Some(ATTACH_COMMANDS), &BOUNDS, "1");
        declared.push(Layer::from_pairs(std::iter::once((
            "HYLLA_REMOTE_TERMINAL__REPAINT_WAIT_LIMIT_MS".to_owned(),
            WAIT_LIMIT.as_millis().to_string(),
        ))));
        let server = testing::serve(&declared, app.handle())
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");

        let stopped = Stopped::stop(&spawned);
        let attached_at = tokio::time::Instant::now();
        let mut ip = phone(&server).await;
        let mut seen = Viewer::default();
        ask(&mut ip, &mut seen, attach_to(1, PTY, "iphone")).await;
        let cut = serde_json::json!({"replay": "begin", "truncated": true});
        watch_until(&mut ip, &mut seen, |g| g.saw(&replay_end())).await;
        let attached_cut = seen.saw(&cut);
        // Read live only once the repaint is over.
        spawned.tell_viewers(b"after-the-repaint");
        watch_until(&mut ip, &mut seen, |g| {
            occurrences(&g.live_since_replays(), b"after-the-repaint") > 0
        })
        .await;
        let streamed = occurrences(&seen.live_since_replays(), b"after-the-repaint") > 0;
        let waited = attached_at.elapsed();
        let size_while_stopped = crate::modules::pty::live_size(PTY);
        drop(stopped);

        assert_eq!(
            (
                ready,
                attached_cut,
                streamed,
                waited >= WAIT_LIMIT,
                size_while_stopped,
                spawned.alive(),
            ),
            (true, true, true, true, Some((80, 24)), true),
            "waited {waited:?}\nstray {:?}",
            seen.stray,
        );
    }

    /// Far past the 50 ms repaint hold the tests declare, so the hold is over
    /// while the program is stopped, far short of the declared wait limit, so
    /// the taller size is still held when the program goes on, and far short
    /// of `next`'s 15 s.
    const STOPPED_AT_MOST: Duration = Duration::from_secs(2);

    /// `sig` to this test's own child `pid`.
    fn signal(pid: u32, sig: libc::c_int) -> std::io::Result<()> {
        assert_ne!(pid, 0, "a pid of 0 would signal the test's own group");
        // SAFETY: kill only sends a signal, and `pid` is the test's own child,
        // not reaped while its `Spawned` lives.
        if unsafe { libc::kill(pid as libc::pid_t, sig) } == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    /// The program stopped, as a busy machine may leave a program unrun. A
    /// SIGWINCH sent meanwhile waits, and is handled only once it goes on.
    /// It goes on when this is dropped, so a failing test leaves it free.
    struct Stopped(u32);

    impl Stopped {
        fn stop(spawned: &crate::modules::pty::test_support::Spawned) -> Self {
            let pid = spawned.pid();
            signal(pid, libc::SIGSTOP).expect("the program stops");
            Self(pid)
        }
    }

    impl Drop for Stopped {
        fn drop(&mut self) {
            // Fails only for a program already gone, which needs nothing.
            let _ = signal(self.0, libc::SIGCONT);
        }
    }

    /// Lets the stopped program go on once every repaint begun for the phone
    /// is over, so all it can read is the size those repaints left. True when
    /// they were seen over. A product that keeps the taller size until the
    /// program answers never ends its repaint while the program is stopped,
    /// so the program goes on after [`STOPPED_AT_MOST`] regardless.
    async fn go_on_after_repaints(
        ip: &mut Ws,
        seen: &mut Viewer,
        spawned: &crate::modules::pty::test_support::Spawned,
        stopped: Stopped,
    ) -> bool {
        let pid = stopped.0;
        let regardless = tokio::spawn(async move {
            tokio::time::sleep(STOPPED_AT_MOST).await;
            let _ = signal(pid, libc::SIGCONT);
        });
        // The stream reads live output only once the repaint after its newest
        // replay is over. So a marker read live, after every replay, shows
        // every repaint over. A marker that rode in a later replay comes
        // before that replay's repaint, so another one is sent.
        let mut over = false;
        for round in 0..3 {
            let marker = format!("repaints-over-{round}");
            spawned.tell_viewers(marker.as_bytes());
            watch_until(ip, seen, |g| {
                occurrences(&g.output(), marker.as_bytes()) > 0
            })
            .await;
            if occurrences(&seen.live_since_replays(), marker.as_bytes()) > 0 {
                over = true;
                break;
            }
        }
        regardless.abort();
        drop(stopped);
        over
    }

    fn resize_listener(
        id: u32,
        flood: Flood,
    ) -> (crate::modules::pty::test_support::Spawned, Screen) {
        let screen: Screen = Screen::default();
        let into = screen.clone();
        let channel = tauri::ipc::Channel::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Raw(bytes) = body {
                into.lock().unwrap().extend_from_slice(&bytes);
            }
            Ok(())
        });
        let spawned = crate::modules::pty::test_support::resize_listener(id, flood, channel);
        (spawned, screen)
    }

    /// A tap draws from the take's own answer, so a phone whose owner event
    /// never arrives still stops blurring the terminal it just took.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_take_answers_with_the_owner_it_leaves() {
        let _fresh = testing::fresh();
        const PTY: u32 = 9208;
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let (_spawned, _desktop) = desktop_cat(PTY);
        let server = testing::serve(
            &declared_holding(
                Some("remote_pty_attach,terminal_take,plugin:event|*"),
                &BOUNDS,
                "1",
            ),
            app.handle(),
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");

        let mut ip = phone(&server).await;
        let mut seen = Viewer::default();
        ask(&mut ip, &mut seen, attach_to(1, PTY, "iphone")).await;
        watch_until(&mut ip, &mut seen, |g| g.saw(&replay_end())).await;
        let took = ask(
            &mut ip,
            &mut seen,
            with_args(2, "terminal_take", serde_json::json!({"id": PTY})),
        )
        .await;
        // The holder lapses within the 1ms typing hold, so only who owns it is fixed.
        let answered = match &took {
            DesktopFrame::OkJson { id: 2, value } => {
                Some((value.get("pty").cloned(), value.get("owner").cloned()))
            }
            _ => None,
        };

        assert_eq!(
            answered,
            Some((
                Some(serde_json::json!(PTY)),
                Some(serde_json::json!({"device": "iphone", "connection": 1})),
            )),
            "took {took:?}\nstray {:?}",
            seen.stray,
        );
    }

    /// The device that opens a terminal holds control first: a phone
    /// that opened one and attached to it must not find it blurred as the
    /// desktop's. Another phone attaching the same terminal takes nothing.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_phone_that_opens_a_terminal_holds_it_first() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let server = testing::serve(
            &declaration(Some(
                "pty_open,pty_close,remote_pty_attach,terminal_owner,plugin:event|*",
            )),
            app.handle(),
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");

        let mut opener = phone(&server).await;
        let pty = open_pty(&mut opener, 1).await;
        let mut seen = Viewer::default();
        let attached = ask(&mut opener, &mut seen, attach_to(2, pty, "iphone")).await;
        let mine = match &attached {
            DesktopFrame::OkJson { value, .. } => value["connection"].as_u64(),
            _ => None,
        };
        let owner = || {
            super::super::share::owner_of(pty)
                .and_then(|o| o.owner)
                .map(|h| (h.device, h.connection))
        };
        let after_open = owner();
        // Holding is not typing: no end is told the opener types.
        let typing = super::super::share::owner_of(pty).and_then(|o| o.holder);

        let mut other = phone(&server).await;
        let mut theirs = Viewer::default();
        ask(&mut other, &mut theirs, attach_to(1, pty, "ipad")).await;
        let after_other = owner();
        ask(
            &mut opener,
            &mut seen,
            with_args(3, "pty_close", serde_json::json!({"id": pty})),
        )
        .await;

        let expected = mine.map(|c| ("iphone".to_owned(), c));
        assert_eq!(
            (mine.is_some(), after_open, typing, after_other),
            (true, expected.clone(), None, expected),
            "attach {attached:?}"
        );
    }

    /// The desktop that opens a terminal holds it first too,
    /// a new shell in a kept tab's place included: a phone that follows that
    /// tab onto the new shell attaches it and takes nothing, so both devices
    /// say the desktop has control until the phone types or taps.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_desktop_that_opens_a_terminal_holds_it_first() {
        let _fresh = testing::fresh();
        use tauri::Manager as _;
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        // Served first: the declared hold is what lets anyone read control.
        let server = testing::serve(
            &declaration(Some("pty_close,remote_pty_attach,terminal_owner")),
            app.handle(),
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let request = crate::modules::pty::OpenRequest {
            cols: 80,
            rows: 24,
            cwd: None,
            workspace: None,
            blocks: Some(false),
            shell: Some("/bin/sh".to_owned()),
            replay_ring_bytes: Some(65_536),
            page: Some((
                tauri::ipc::Channel::new(|_| Ok(())),
                tauri::ipc::Channel::new(|_| Ok(())),
            )),
            // A kept tab's "Start a new shell" on the desktop.
            replaces: Some(4_000_011),
            hold_first: None,
        };
        let opened = crate::modules::pty::open(
            app.handle().clone(),
            &app.state::<crate::modules::pty::PtyState>(),
            &app.state::<crate::modules::workspace::WorkspaceRegistry>(),
            request,
        )
        .await
        .expect("the desktop window opens a terminal");
        let pty = opened.id;
        let owner = || {
            super::super::share::owner_of(pty)
                .and_then(|o| o.owner)
                .map(|h| (h.device, h.connection))
        };
        let after_open = owner();
        let mut ip = phone(&server).await;
        let mut seen = Viewer::default();
        let attached = ask(&mut ip, &mut seen, attach_to(1, pty, "iphone")).await;
        let after_attach = owner();
        let asked = ask(
            &mut ip,
            &mut seen,
            with_args(2, "terminal_owner", serde_json::json!({"id": pty})),
        )
        .await;
        let phone_reads = match &asked {
            DesktopFrame::OkJson { value, .. } => Some(value["owner"].clone()),
            _ => None,
        };
        crate::modules::pty::pty_close(app.handle().clone(), app.state(), pty)
            .expect("the desktop closes it");
        let desktop = Some(("this Mac".to_owned(), 0));
        assert_eq!(
            (after_open, after_attach, phone_reads),
            (
                desktop.clone(),
                desktop,
                Some(serde_json::json!({"device": "this Mac", "connection": 0}))
            ),
            "attach {attached:?}\nasked {asked:?}"
        );
    }

    /// Opens a terminal as a desktop window does, through the real `open`.
    async fn desktop_opens(app: &tauri::App<tauri::test::MockRuntime>) -> u32 {
        use tauri::Manager as _;
        let request = crate::modules::pty::OpenRequest {
            cols: 80,
            rows: 24,
            cwd: None,
            workspace: None,
            blocks: Some(false),
            shell: Some("/bin/sh".to_owned()),
            replay_ring_bytes: Some(65_536),
            page: Some((
                tauri::ipc::Channel::new(|_| Ok(())),
                tauri::ipc::Channel::new(|_| Ok(())),
            )),
            replaces: None,
            hold_first: None,
        };
        crate::modules::pty::open(
            app.handle().clone(),
            &app.state::<crate::modules::pty::PtyState>(),
            &app.state::<crate::modules::workspace::WorkspaceRegistry>(),
            request,
        )
        .await
        .expect("the desktop window opens a terminal")
        .id
    }

    fn owner_now(pty: u32) -> Option<(String, u64)> {
        super::super::share::owner_of(pty)
            .and_then(|o| o.owner)
            .map(|h| (h.device, h.connection))
    }

    /// Opening is using, so for one hold after a desktop
    /// window opens a terminal the desktop keeps it: a phone's tap or write
    /// in that hold is held off, never a take, and control stays the
    /// desktop's on both ends until the hold has run out.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_phone_tap_or_write_inside_the_openers_hold_takes_nothing() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let server = testing::serve(
            &declaration(Some(
                "pty_write,pty_close,remote_pty_attach,terminal_owner,terminal_take,plugin:event|*",
            )),
            app.handle(),
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let pty = desktop_opens(&app).await;
        let mut ip = phone(&server).await;
        let mut seen = Viewer::default();
        ask(&mut ip, &mut seen, attach_to(1, pty, "iphone")).await;
        // Nobody typed: the phone reads the desktop as holding it, not typing.
        let read = ask(
            &mut ip,
            &mut seen,
            with_args(4, "terminal_owner", serde_json::json!({"id": pty})),
        )
        .await;
        let reads = match &read {
            DesktopFrame::OkJson { value, .. } => {
                Some((value["owner"].clone(), value["holder"].clone()))
            }
            _ => None,
        };
        let tapped = ask(
            &mut ip,
            &mut seen,
            with_args(2, "terminal_take", serde_json::json!({"id": pty})),
        )
        .await;
        let after_tap = owner_now(pty);
        let wrote = ask(&mut ip, &mut seen, typed(3, pty, b"echo x\n")).await;
        let after_write = owner_now(pty);
        crate::modules::pty::pty_close(app.handle().clone(), tauri::Manager::state(&app), pty)
            .expect("the desktop closes it");
        let desktop = Some(("this Mac".to_owned(), 0));
        assert_eq!(
            (
                reads,
                held_by(&tapped, "this Mac"),
                after_tap,
                held_by(&wrote, "this Mac"),
                after_write
            ),
            (
                Some((
                    serde_json::json!({"device": "this Mac", "connection": 0}),
                    serde_json::Value::Null
                )),
                true,
                desktop.clone(),
                true,
                desktop
            ),
            "tap {tapped:?}\nwrite {wrote:?}"
        );
    }

    /// The opener's hold binds every device alike, keystrokes as well as clicks.
    /// Inside a phone's hold on a terminal it
    /// just opened, the desktop's keystroke through its own write path and its
    /// click through `terminal_take` are both refused with the words a phone
    /// gets there; the keystroke reaches no shell and neither takes control.
    /// Past the hold, both go through.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_desktop_keystroke_or_click_inside_a_phones_opener_hold_takes_nothing() {
        let _fresh = testing::fresh();
        use crate::modules::pty::test_support::desktop_write;
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let server = testing::serve(
            &declared_holding(
                Some("pty_open,pty_close,remote_pty_attach,terminal_owner,plugin:event|*"),
                &BOUNDS,
                "1500",
            ),
            app.handle(),
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let mut opener = phone(&server).await;
        let pty = open_pty(&mut opener, 1).await;
        let mut seen = Viewer::default();
        let mut attached = ask(&mut opener, &mut seen, attach_to(2, pty, "iphone")).await;
        let mine = attach_connection(&mut attached).expect("the attach names its connection");
        let words = format!(
            "session_held: pty {pty} was just opened by \"iphone\" (connection {mine}); \
             held_for=opened; retry_after_ms="
        );
        let key_in_hold = desktop_write(pty, b"echo in$((1+1))hold\r");
        let after_key = owner_now(pty);
        let click_in_hold = crate::terminal_take(pty);
        let after_click = owner_now(pty);

        tokio::time::sleep(Duration::from_millis(1600)).await;
        let key_after_hold = desktop_write(pty, b"echo af$((2+2))ter\r");
        watch_until(&mut opener, &mut seen, |g| {
            occurrences(&g.output(), b"af4ter") >= 1 || !g.stray.is_empty()
        })
        .await;
        let ran_in_hold = occurrences(&seen.output(), b"in2hold");
        let after_hold = owner_now(pty);
        crate::modules::pty::pty_close(app.handle().clone(), tauri::Manager::state(&app), pty)
            .expect("the desktop closes it");
        let iphone = Some(("iphone".to_owned(), mine));
        let refused_so =
            |r: &Result<(), String>| r.as_ref().err().is_some_and(|e| e.starts_with(&words));
        assert_eq!(
            (
                refused_so(&key_in_hold),
                after_key,
                refused_so(&click_in_hold),
                after_click,
                ran_in_hold,
                key_after_hold,
                after_hold,
            ),
            (
                true,
                iphone.clone(),
                true,
                iphone,
                0,
                Ok(()),
                Some(("this Mac".to_owned(), 0)),
            ),
            "key {key_in_hold:?}\nclick {click_in_hold:?}"
        );
    }

    /// Control is the device's, not the link's. A phone killed and
    /// opened again comes back on a new connection and attaches only the
    /// terminal on its screen; every OTHER terminal it holds must be on that
    /// new connection too, or the phone reads its own holds as someone
    /// else's and the desktop says it is not connected while it is.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_phone_opened_again_holds_every_terminal_it_held_on_its_new_connection() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let server = testing::serve(
            &declared_holding(
                Some("pty_close,remote_pty_attach,terminal_owner,terminal_take,plugin:event|*"),
                &BOUNDS,
                "1",
            ),
            app.handle(),
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let on_screen = desktop_opens(&app).await;
        let off_screen = desktop_opens(&app).await;
        // Past the desktop opener's 1 ms hold, so the phone's taps take both.
        tokio::time::sleep(Duration::from_millis(20)).await;

        let first = phone(&server).await;
        let (key, desktop) = (first.key.clone(), first.desktop());
        let mut first = first;
        let mut seen = Viewer::default();
        for (n, pty) in [(1, on_screen), (3, off_screen)] {
            ask(&mut first, &mut seen, attach_to(n, pty, "iphone")).await;
            let took = ask(
                &mut first,
                &mut seen,
                with_args(n + 1, "terminal_take", serde_json::json!({"id": pty})),
            )
            .await;
            assert!(
                matches!(took, DesktopFrame::OkJson { .. }),
                "the first link took {pty}: {took:?}"
            );
        }
        // Killed: the link is not closed, it is simply never used again.
        drop(first);

        let mut back = Phone::try_resume(server.addr(), &desktop, key, PATH)
            .await
            .expect("the same phone opens again");
        let mut again = Viewer::default();
        let mut attached = ask(&mut back, &mut again, attach_to(1, on_screen, "iphone")).await;
        let now = attach_connection(&mut attached);
        let held = (owner_now(on_screen), owner_now(off_screen));
        for pty in [on_screen, off_screen] {
            crate::modules::pty::pty_close(app.handle().clone(), tauri::Manager::state(&app), pty)
                .expect("the desktop closes it");
        }
        let mine = now.map(|c| ("iphone".to_owned(), c));
        assert!(mine.is_some(), "attach {attached:?}");
        assert_eq!(held, (mine.clone(), mine));
    }

    /// The desktop's own window has no way to learn its grid moved except the
    /// SIZE riding the ownership word, so the FIRST word after a take must
    /// already carry the size the PTY ended at. A word built before the size
    /// followed carries the size the terminal was LEAVING, and the desktop then
    /// snaps its grid to a column count the PTY is not at — with nothing typing
    /// again to correct it. A live PTY, because a size is what the fake ids the
    /// unit tests use have none of — which is also the only place the desktop's
    /// own `pty_resize` can be watched refusing a zero, so that rides here too.
    // The listening turn is held across the awaits deliberately: it exists to
    // keep a second listener from replacing the watcher mid-test, which is
    // exactly the span the awaits cover. Nothing awaited re-takes it.
    #[allow(clippy::await_holding_lock)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_first_word_after_a_take_carries_the_size_the_pty_ended_at() {
        let fresh = testing::fresh();
        const PTY: u32 = 9207;
        let root = tempfile::tempdir().expect("a temp dir");
        let app = pty_app(root.path());
        let (_spawned, _desktop) = desktop_cat(PTY);
        let heard = super::super::share::tests::Heard::listening(&fresh);
        let server = testing::serve(
            &declared_holding(Some(ATTACH_COMMANDS), &BOUNDS, "1"),
            app.handle(),
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");

        let mut ip = phone(&server).await;
        let mut seen = Viewer::default();
        ask(&mut ip, &mut seen, attach_to(1, PTY, "iphone")).await;
        watch_until(&mut ip, &mut seen, |g| g.saw(&replay_end())).await;
        let opened_at = crate::modules::pty::live_size(PTY);
        // Said, not applied: nothing moves until this phone takes the terminal.
        ask(
            &mut ip,
            &mut seen,
            with_args(
                2,
                "pty_resize",
                serde_json::json!({"id": PTY, "cols": 43, "rows": 28}),
            ),
        )
        .await;
        ask(&mut ip, &mut seen, typed(3, PTY, b"phone\n")).await;
        let took = crate::modules::pty::live_size(PTY);
        // The desktop's own command, not the RPC surface: a zero refused at one
        // of them is not refused at the write, and the write is what matters.
        use tauri::Manager as _;
        let state = || app.state::<crate::modules::pty::PtyState>();
        let no_cols = crate::modules::pty::pty_resize(state(), PTY, 0, 40);
        let no_rows = crate::modules::pty::pty_resize(state(), PTY, 120, 0);

        assert_eq!(
            (
                opened_at,
                heard.sizes_about(PTY).first().copied(),
                took,
                no_cols.is_err(),
                no_rows.is_err(),
                crate::modules::pty::live_size(PTY),
            ),
            (
                Some((80, 24)),
                Some(Some((43, 28))),
                Some((43, 28)),
                true,
                true,
                Some((43, 28)),
            ),
            "every word's size {:?}\nrefusals {no_cols:?} {no_rows:?}",
            heard.sizes_about(PTY),
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_served_connection_is_present_only_while_its_socket_lasts() {
        let _fresh = testing::fresh();
        let (rpc, _gates) = gated(CallLimits {
            outbound_frames: 4,
            concurrent_calls: 4,
        });
        let bare = serve_bare(rpc).await;
        let before = super::presence::live().len();

        let mut ws = bare.phone().await;
        send(&mut ws, plain(1, "release")).await;
        let answered = next(&mut ws).await;
        let during = super::presence::live().len();

        drop(ws);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let mut after = during;
        while after != before && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
            after = super::presence::live().len();
        }

        assert_eq!(
            (during, after, answered),
            (before + 1, before, ok(1, "released")),
        );
    }

    #[tokio::test]
    async fn a_declared_bind_without_the_rpc_bounds_refuses_the_launch_naming_them() {
        let _fresh = testing::fresh();
        let refusal = |bounds: &[(&'static str, &'static str)]| {
            let cascade = declared_with(Some("pty_list_shells"), bounds);
            async move {
                match testing::serve(&cascade, &mock_app_handle()).await {
                    Ok(server) => format!("started: {server:?}"),
                    Err(e) => e.to_string(),
                }
            }
        };
        let no_queue = refusal(&BOUNDS[1..]).await;
        let no_limit = refusal(&BOUNDS[..1]).await;
        let zero_queue =
            refusal(&[BOUNDS[1], ("HYLLA_REMOTE_TERMINAL__OUTBOUND_FRAMES", "0")]).await;
        let zero_limit =
            refusal(&[BOUNDS[0], ("HYLLA_REMOTE_TERMINAL__CONCURRENT_CALLS", "0")]).await;

        assert_eq!(
            (
                no_queue.contains(OUTBOUND_FRAMES_KEY),
                no_limit.contains(CONCURRENT_CALLS_KEY),
                zero_queue.contains(OUTBOUND_FRAMES_KEY),
                zero_limit.contains(CONCURRENT_CALLS_KEY),
            ),
            (true, true, true, true),
            "{no_queue}\n{no_limit}\n{zero_queue}\n{zero_limit}"
        );
    }

    #[tokio::test]
    async fn a_declared_bind_without_remote_terminal_commands_refuses_the_launch_naming_it() {
        let _fresh = testing::fresh();
        let refusal = |got: Result<Option<RemoteServer>, String>| match got {
            Ok(server) => format!("started: {server:?}"),
            Err(e) => e,
        };
        let absent = refusal(start(None).await);
        let empty_entry = refusal(start(Some("pty_list_shells,")).await);
        let inner_star = refusal(start(Some("pty_*")).await);
        let bare_star = refusal(start(Some("|*")).await);
        let whole = start(Some("pty_list_shells,plugin:event|*")).await;

        assert_eq!(
            (
                absent.contains(COMMANDS_KEY),
                empty_entry.contains(COMMANDS_KEY),
                inner_star.contains(COMMANDS_KEY) && inner_star.contains("pty_*"),
                bare_star.contains(COMMANDS_KEY),
                matches!(whole, Ok(Some(_))),
            ),
            (true, true, true, true, true),
            "{absent}\n{empty_entry}\n{inner_star}\n{bare_star}\n{whole:?}"
        );
    }

    /// The shipped row, turned on with its command list left empty, is served
    /// and a paired phone asks it for a shell. The same row listing `pty_open`
    /// is the control: it proves the refusal comes from the empty list.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_empty_command_list_serves_a_phone_that_cannot_start_a_shell() {
        let _fresh = testing::fresh();
        let ask = |commands: Vec<String>| async move {
            let port = std::net::TcpListener::bind("127.0.0.1:0")
                .and_then(|l| l.local_addr())
                .expect("a free port")
                .port();
            let link = hylla_settings::PhoneLink {
                enabled: true,
                listen: Some(format!("127.0.0.1:{port}")),
                commands,
                ..hylla_settings::shipped_phone_link().expect("the seed parses")
            };
            let root = camino::Utf8Path::new("/nonexistent/hylla-phone-link-test");
            let cascade = crate::phone_link::cascade(&link, root).expect("a valid row");
            let server = testing::serve(&cascade, &mock_app_handle())
                .await
                .expect("the row starts")
                .expect("an enabled row binds");
            let mut ws = phone(&server).await;
            let mut answers = Vec::new();
            for (id, cmd) in [
                (1, "pty_open"),
                (2, "shell_run_command"),
                (3, "remote_sessions"),
                // The computer's own name, which the phone's first screen
                // names it by.
                (4, "desktop_name"),
            ] {
                let answer = call(&mut ws, plain(id, cmd)).await;
                answers.push(err_naming(
                    &answer,
                    id,
                    &["is not declared in", COMMANDS_PLACE],
                ));
            }
            answers
        };

        let empty = ask(Vec::new()).await;
        let listed = ask(vec!["pty_open".to_owned()]).await;

        assert_eq!(
            (empty, listed),
            (
                vec![true, true, false, false],
                vec![false, true, false, false]
            )
        );
    }
}
