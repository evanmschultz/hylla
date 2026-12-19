//! The phone's encrypted link to its desktop. Socket, Noise handshake, keys and nonces stay in
//! this process; the webview only ever sees plaintext app frames and a final typed end message.
//! Every bound is the desktop's declaration — from the pairing link, then from its sealed ADMIT —
//! so this shell compiles none.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

use hylla_remote_link::client::{ClientError, PinnedDesktop, SealedClient};
use hylla_remote_link::handshake::{fingerprint, match_code, LinkError, StaticKeypair, KEY_LEN};
use hylla_remote_link::link::{is_unspecified_host, PairingLink};
use hylla_remote_link::pacing::{Pace, PacingError};
use hylla_remote_link::record::Inbound;
use tauri::async_runtime::{self, Mutex, Receiver, Sender};
use tauri::http::HeaderValue;
use tauri::ipc::{Channel, InvokeBody, InvokeResponseBody, IpcResponse, Request};
use tauri::{Manager, State};

use crate::link_identity::{self, AccessPolicy, IdentityError, SecretStore, Secrets};
use crate::link_pace::{pace_of, BadPace};
use crate::phone_lock::{PhoneLock, Refusal, ERR_SEC_INTERACTION_NOT_ALLOWED};
use crate::question_link::Moment;

/// Every command that reaches the desktop passes here first, so a webview that skips the lock
/// screen is still refused before any socket or key is touched.
fn admit(lock: &PhoneLock) -> Result<Option<StaticKeypair>, LinkCommandError> {
    lock.unlocked_key().map_err(|refusal| match refusal {
        Refusal::Locked => LinkCommandError::Locked,
        Refusal::Undeclared(e) => LinkCommandError::Identity(IdentityError::LockDeclaration(e)),
    })
}

/// Keychain account holding the pinned desktop: its 32-byte static public key, its declared
/// handshake timeout as big-endian milliseconds, then its `ip:port` addresses as UTF-8, joined
/// by commas, host first.
pub const PIN_ACCOUNT: &str = "desktop";
const PIN_TIMEOUT_LEN: usize = 8;

/// Close code the phone sends when the webview ends the link or forgets the desktop.
const PHONE_CLOSE_CODE: u16 = 1000;

/// `link_send`'s body is the raw frame, so the link it names travels in this header.
pub const LINK_ID_HEADER: &str = "x-hylla-link-id";

#[derive(Debug)]
pub enum LinkCommandError {
    Recovering,
    RemovalMark,
    ApprovalTimeout,
    Identity(IdentityError),
    BadLink,
    Client(ClientError),
    Crypto(LinkError),
    NotPaired,
    /// The pin entry cannot be the key, timeout, address layout; never guessed at or rewritten.
    CorruptPin {
        len: usize,
    },
    /// A declared handshake timeout the pin's millisecond field cannot hold.
    UnstorableTimeout(Duration),
    NotOpen,
    RawBodyRequired,
    Locked,
    /// The phone's user ended a pairing still waiting for the owner.
    Cancelled,
    /// A new address list that is empty, unreadable, undialable or repeats one; names the
    /// offending entry, empty for an empty list.
    BadAddresses(String),
    /// This phone cut the link off while the call was waiting on it. Distinct from `NotOpen`,
    /// which a link that merely ended gives, and from the network kinds, which would blame a
    /// network nobody tried.
    Abandoned,
    /// A send naming no link `link_open` minted: a webview bug, never the routine replaced link.
    BadLinkId,
    BadPace(BadPace),
}

impl std::fmt::Display for LinkCommandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Recovering => f.write_str("Open Hylla again to finish saving the pairing."),
            Self::ApprovalTimeout => f.write_str("The computer did not answer. Scan again."),
            Self::RemovalMark => f.write_str("Could not save the cleared removal mark. Scan again."),
            Self::Identity(e) => write!(f, "{e}"),
            Self::BadLink => f.write_str("That is not a valid Hylla pairing code."),
            Self::Client(e) => f.write_str(&chain(e)),
            Self::Crypto(e) => f.write_str(&chain(e)),
            Self::NotPaired => f.write_str("no desktop is paired"),
            Self::CorruptPin { len } => write!(
                f,
                "stored desktop pin is {len} bytes and unreadable; forget the link to reset"
            ),
            Self::UnstorableTimeout(d) => write!(
                f,
                "desktop declared a handshake timeout of {d:?}, which cannot be pinned"
            ),
            Self::NotOpen => f.write_str("no link is open"),
            Self::RawBodyRequired => f.write_str("link_send takes the frame as a raw byte body"),
            Self::Locked => f.write_str("the phone is locked; unlock it to reach the desktop"),
            Self::Cancelled => f.write_str("pairing cancelled on this phone"),
            Self::BadAddresses(a) if a.is_empty() => {
                f.write_str("the desktop listed no address to dial; the pin is unchanged")
            }
            Self::BadAddresses(a) => write!(
                f,
                "the desktop listed {a:?}, which cannot be dialled or is listed twice; the pin is unchanged"
            ),
            Self::Abandoned => f.write_str("this phone cut the link off before this finished"),
            Self::BadLinkId => f.write_str("the send named no link this phone opened"),
            Self::BadPace(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for LinkCommandError {}

/// Which posture the webview takes, by the cause this side can actually name. `refused` is the
/// desktop ANSWERING no and `unreachable` is a desktop never reached. The webview redials both
/// within the declared budget and stops as refused only when every dial in the run was refused,
/// a stop no hint redials; so an arm in the wrong posture either keeps asking a desktop that can
/// never admit this phone, or settles as refused on one a later dial would have reached.
/// Matched arm by arm with no wildcard: a new client failure must be placed by hand rather than
/// inherit a cause nobody checked.
fn client_kind(e: &ClientError) -> &'static str {
    match e {
        ClientError::Rejected { .. } => "refused",
        ClientError::WebSocket(_)
        | ClientError::Unreachable(_)
        | ClientError::HandshakeTimeout(_)
        | ClientError::Disconnected => "unreachable",
        // This phone and nothing else: an endpoint it asked for wrongly, or its own OS refusing
        // entropy for the chaff tail. Neither is the desktop or the network, and no redial
        // changes either.
        ClientError::BadPath(_) | ClientError::Pacing(PacingError::NoRandomness) => "phone-fault",
        // Something answered and would not open. Which side is at fault is not decidable here,
        // and the message travels with the kind, so the honest answer is that it is unknown. A
        // sealed record that failed under the pacer is the same failure as one that failed
        // without it, so the pacer it happened to ride may not change the answer.
        ClientError::Handshake(_)
        | ClientError::Record(_)
        | ClientError::Pacing(PacingError::Record(_))
        | ClientError::UnexpectedText
        | ClientError::UnsealedClose { .. } => "unknown",
    }
}

/// An address iOS treats as the local network: private IPv4, and link-local in either family.
/// A tailnet address — 100.64/10, or Tailscale's ULA — rides the VPN, which the Local Network
/// setting never governs (Apple TN3179: a local network excludes VPN interfaces).
fn on_local_network(addr: std::net::SocketAddr) -> bool {
    match addr.ip().to_canonical() {
        std::net::IpAddr::V4(ip) => ip.is_private() || ip.is_link_local(),
        std::net::IpAddr::V6(ip) => ip.is_unicast_link_local(),
    }
}

/// `local-network` when a LAN address got "No route to host": what iOS answers while its Local
/// Network permission for this app is off, and also what a phone on another Wi-Fi gets. The
/// webview words the fix; nothing here claims which of the two it was.
fn hint(e: &LinkCommandError) -> Option<&'static str> {
    let LinkCommandError::Client(ClientError::Unreachable(tried)) = e else {
        return None;
    };
    tried
        .iter()
        .any(|t| t.error.kind() == std::io::ErrorKind::HostUnreachable && on_local_network(t.addr))
        .then_some("local-network")
}

impl LinkCommandError {
    /// What the webview may act on; see [`client_kind`] for the postures.
    /// `identity-not-ready` is iOS refusing the Keychain while the app is not yet active; it
    /// passes in a moment, unlike `identity`, which is a damaged, doubled or undeclared key.
    fn kind(&self) -> &'static str {
        match self {
            Self::Client(e) => client_kind(e),
            Self::Identity(IdentityError::Keychain {
                status: ERR_SEC_INTERACTION_NOT_ALLOWED,
            }) => "identity-not-ready",
            Self::Identity(IdentityError::UnlockRequired) => "recovery-locked",
            Self::Identity(_) => "identity",
            Self::RemovalMark => "removal-mark",
            Self::Recovering => "recovering",
            Self::ApprovalTimeout => "approval-timeout",
            Self::BadLink => "bad-link",
            Self::Crypto(_) => "crypto",
            Self::NotPaired => "not-paired",
            Self::CorruptPin { .. } => "corrupt-pin",
            Self::UnstorableTimeout(_) => "unstorable-timeout",
            Self::NotOpen => "not-open",
            Self::RawBodyRequired => "raw-body-required",
            Self::Locked => "locked",
            Self::Cancelled => "cancelled",
            Self::BadAddresses(_) => "bad-addresses",
            Self::Abandoned => "abandoned",
            Self::BadLinkId => "bad-link-id",
            Self::BadPace(_) => "bad-pace",
        }
    }
}

/// `{kind, message}`, plus the desktop's own close `code` and `reason` on a refusal, so the
/// webview can stop dialling a desktop that said no without reading prose, and a `hint` when
/// the likely fix is on this phone.
impl serde::Serialize for LinkCommandError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let refusal = match self {
            Self::Client(ClientError::Rejected { code, reason }) => Some((*code, reason)),
            _ => None,
        };
        let hint = hint(self);
        // serde's contract is that the declared count equals the fields emitted. serde_json reads
        // the names and ignores it, so only a non-self-describing format would be misled.
        let declared = 2 + 2 * usize::from(refusal.is_some()) + usize::from(hint.is_some());
        let mut out = s.serialize_struct("LinkCommandError", declared)?;
        out.serialize_field("kind", self.kind())?;
        out.serialize_field("message", &self.to_string())?;
        if let Some((code, reason)) = refusal {
            out.serialize_field("code", &code)?;
            out.serialize_field("reason", reason)?;
        }
        if let Some(hint) = hint {
            out.serialize_field("hint", hint)?;
        }
        out.end()
    }
}

/// The whole source chain: the client's top-level messages name only the layer that failed.
fn chain(e: &dyn std::error::Error) -> String {
    let mut out = e.to_string();
    let mut next = e.source();
    while let Some(cause) = next {
        out.push_str(": ");
        out.push_str(&cause.to_string());
        next = cause.source();
    }
    out
}

/// What the webview may know about the pinned desktop: where it is and a fingerprint to compare
/// against the desktop's screen. Never a key.
#[derive(Debug, serde::Serialize, PartialEq, Eq)]
pub struct Paired {
    pub host: String,
    pub fingerprint: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous: Option<Box<Paired>>,
}

/// What an opened link tells the webview: the bounds the desktop declared in its sealed ADMIT,
/// so the webview's frame codec holds to the same number the link does, and which of the
/// desktop's networks it runs over, so the link dot can say so.
#[derive(Debug, serde::Serialize, PartialEq, Eq)]
pub struct LinkOpened {
    pub link_id: String,
    pub max_frame: usize,
    /// `ip:port` the link reached.
    pub via: String,
    /// `lan`, `tailscale`, or `other` for an address neither names.
    pub route: &'static str,
}

/// Which network an address is on, by its range: Tailscale hands out 100.64.0.0/10 and
/// fd7a:115c:a1e0::/48, and a home network private IPv4 or link-local. The desktop offers only
/// addresses it has classified the same way, so the range is enough here.
fn route_of(addr: std::net::SocketAddr) -> &'static str {
    match addr.ip().to_canonical() {
        std::net::IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            if a == 100 && (64..128).contains(&b) {
                "tailscale"
            } else if ip.is_private() || ip.is_link_local() {
                "lan"
            } else {
                "other"
            }
        }
        std::net::IpAddr::V6(ip) => {
            let s = ip.segments();
            if s[0] == 0xfd7a && s[1] == 0x115c && s[2] == 0xa1e0 {
                "tailscale"
            } else if ip.is_unicast_link_local() {
                "lan"
            } else {
                "other"
            }
        }
    }
}

/// The local address the OS would send from to reach `addr`, or `None` with no route. A UDP
/// connect only consults the routing table; no packet leaves the phone.
fn route_source(addr: std::net::SocketAddr) -> Option<std::net::IpAddr> {
    let any: std::net::SocketAddr = if addr.is_ipv4() {
        (std::net::Ipv4Addr::UNSPECIFIED, 0).into()
    } else {
        (std::net::Ipv6Addr::UNSPECIFIED, 0).into()
    };
    let socket = std::net::UdpSocket::bind(any).ok()?;
    socket.connect(addr).ok()?;
    Some(socket.local_addr().ok()?.ip())
}

/// One line per pinned address: where this phone would leave from to reach it. It changes
/// exactly when the phone's networks do — Wi-Fi joined or left, Tailscale up or down — so the
/// webview redials on a change and the fastest network that is there now wins.
fn path_of(pin: &PinnedDesktop) -> String {
    pin.addrs()
        .iter()
        .map(|addr| match route_source(*addr) {
            Some(from) => format!("{addr} from {from}"),
            None => format!("{addr} unrouted"),
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// The last message on a `link_open` channel; every earlier message is a raw app frame.
#[derive(Debug, serde::Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum LinkEnd {
    /// The desktop's sealed CLOSE.
    Close { code: u16, reason: String },
    /// The link failed without one.
    Error { message: String },
}

fn encode_pin(pin: &PinnedDesktop) -> Result<Vec<u8>, LinkCommandError> {
    let ms = u64::try_from(pin.handshake_timeout.as_millis())
        .ok()
        .filter(|&ms| ms > 0)
        .ok_or(LinkCommandError::UnstorableTimeout(pin.handshake_timeout))?;
    let mut out = pin.public.to_vec();
    out.extend_from_slice(&ms.to_be_bytes());
    let listed: Vec<String> = pin.addrs().iter().map(ToString::to_string).collect();
    out.extend_from_slice(listed.join(",").as_bytes());
    Ok(out)
}

pub(crate) fn decode_pin(stored: &[u8]) -> Result<PinnedDesktop, LinkCommandError> {
    let corrupt = || LinkCommandError::CorruptPin { len: stored.len() };
    let (key, rest) = stored.split_first_chunk::<KEY_LEN>().ok_or_else(corrupt)?;
    let (ms, addr) = rest
        .split_first_chunk::<PIN_TIMEOUT_LEN>()
        .ok_or_else(corrupt)?;
    let ms = u64::from_be_bytes(*ms);
    if ms == 0 {
        return Err(corrupt());
    }
    let addrs: Vec<std::net::SocketAddr> = std::str::from_utf8(addr)
        .ok()
        .and_then(|listed| listed.split(',').map(|a| a.parse().ok()).collect())
        .ok_or_else(corrupt)?;
    let (addr, also) = addrs.split_first().ok_or_else(corrupt)?;
    Ok(PinnedDesktop {
        addr: *addr,
        also: also.to_vec(),
        public: *key,
        handshake_timeout: Duration::from_millis(ms),
    })
}

fn describe(pin: &PinnedDesktop) -> Result<Paired, LinkCommandError> {
    Ok(Paired {
        previous: None,
        host: pin.addr.to_string(),
        fingerprint: fingerprint(&pin.public).map_err(LinkCommandError::Crypto)?,
    })
}

fn read_pin(store: &dyn SecretStore) -> Result<Option<PinnedDesktop>, LinkCommandError> {
    store
        .read(PIN_ACCOUNT)
        .map_err(LinkCommandError::Identity)?
        .map(|stored| decode_pin(&stored))
        .transpose()
}

/// The strict inverse of how `link_open` mints an id: a parser that trims, signs, pads or wraps
/// would read some other text as the live link's number.
fn parse_minted_id(text: &str) -> Option<u64> {
    let id: u64 = text.parse().ok()?;
    (id.to_string() == text).then_some(id)
}

fn parse_link_id(value: Option<&HeaderValue>) -> Option<u64> {
    parse_minted_id(value?.to_str().ok()?)
}

enum Outgoing {
    Frame(Vec<u8>, Pace, Sender<Result<(), LinkCommandError>>),
    Close(Sender<Result<(), LinkCommandError>>),
}

/// What a call answers when its link stopped taking it: a cut-off link says so, any other is
/// merely not open.
fn ended_as(abandoned: &AtomicBool) -> LinkCommandError {
    if abandoned.load(Ordering::SeqCst) {
        LinkCommandError::Abandoned
    } else {
        LinkCommandError::NotOpen
    }
}

/// A call's answer, `None` for a channel that closed with none coming. The reply alone can wait
/// forever: a send that reserved its slot just before the pump drained still lands its value, and
/// that value then sits in the channel holding the reply's sender while `tx` stays alive.
async fn reply_or_ended(
    tx: &Sender<Outgoing>,
    reply: &mut Receiver<Result<(), LinkCommandError>>,
) -> Option<Result<(), LinkCommandError>> {
    let mut closed = std::pin::pin!(tx.closed());
    std::future::poll_fn(|cx| {
        if let Poll::Ready(answer) = reply.poll_recv(cx) {
            return Poll::Ready(answer);
        }
        // The pump replies before it lets the channel go, so a reply landing after the check above
        // is there to read once the channel reads closed.
        closed.as_mut().poll(cx).map(|()| reply.try_recv().ok())
    })
    .await
}

/// The reach into one running pump, kept apart from `live` so it still finds a link that was
/// superseded or is being closed.
struct LinkCancel {
    fire: Sender<()>,
    /// The pump is inside a call's send or a close. A chaff write from the receive arm can stall
    /// too and does not set this: there the dropped sender's close takes over, under its own bound.
    writing: Arc<AtomicBool>,
    abandoned: Arc<AtomicBool>,
}

impl LinkCancel {
    /// `abandoned` is set first, so a call freed by the cancel always reads it.
    fn fire(&self) {
        self.abandoned.store(true, Ordering::SeqCst);
        // Full means already fired and closed means the pump has ended; neither leaves work.
        let _ = self.fire.try_send(());
    }
}

type Cancels = Arc<std::sync::Mutex<HashMap<u64, LinkCancel>>>;

/// A panic elsewhere leaves the entries valid, and a cancel must still be able to reach them.
fn lock_cancels(cancels: &Cancels) -> std::sync::MutexGuard<'_, HashMap<u64, LinkCancel>> {
    cancels
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A pump's own hold on its cancel entry. Dropped with the pump, so no exit can leave a token
/// behind that a later cancel would fire at nothing.
struct PumpTicket {
    id: u64,
    cancels: Cancels,
    writing: Arc<AtomicBool>,
    abandoned: Arc<AtomicBool>,
}

impl PumpTicket {
    fn set_writing(&self, writing: bool) {
        self.writing.store(writing, Ordering::SeqCst);
    }
}

impl Drop for PumpTicket {
    fn drop(&mut self) {
        lock_cancels(&self.cancels).remove(&self.id);
    }
}

/// The one live link. Dropping its sender asks the pump for a sealed CLOSE; a pump the peer holds
/// in a send or a close never looks at that, so `cancels` is the reach that ends it.
#[derive(Default)]
pub struct LinkSession {
    live: Mutex<Option<LiveLink>>,
    next_id: AtomicU64,
    /// The pairing waiting for the owner, if any; dropping it ends that wait.
    pairing: Mutex<Option<Sender<()>>>,
    /// Every running pump, live or not. A plain mutex never held across an await, because
    /// `link_open` holds `live` across a whole dial and a cancel must not wait that out.
    cancels: Cancels,
}

struct LiveLink {
    id: String,
    sender: Sender<Outgoing>,
    abandoned: Arc<AtomicBool>,
}

impl LinkSession {
    /// A sender whose pump has ended is a closed link, not an open one, and a link other than the
    /// one named is not the caller's to write to.
    async fn open_link(&self, id: u64) -> Option<(Sender<Outgoing>, Arc<AtomicBool>)> {
        let live = self.live.lock().await;
        let link = live.as_ref()?;
        (link.id == id.to_string() && !link.sender.is_closed())
            .then(|| (link.sender.clone(), link.abandoned.clone()))
    }

    /// Dropping the sender is the pump's signal to send a sealed CLOSE and stop.
    pub async fn end(&self) {
        self.live.lock().await.take();
    }

    pub(crate) async fn stop_forget(&self) {
        self.pairing.lock().await.take();
        self.fire_wedged();
        self.end().await;
    }

    fn register(&self, id: u64) -> (Receiver<()>, PumpTicket) {
        let (fire, cancel) = async_runtime::channel(1);
        let writing = Arc::new(AtomicBool::new(false));
        let abandoned = Arc::new(AtomicBool::new(false));
        lock_cancels(&self.cancels).insert(
            id,
            LinkCancel {
                fire,
                writing: writing.clone(),
                abandoned: abandoned.clone(),
            },
        );
        let ticket = PumpTicket {
            id,
            cancels: self.cancels.clone(),
            writing,
            abandoned,
        };
        (cancel, ticket)
    }

    /// Cuts off every pump inside a send or a close. An idle pump is left alone: it can still take
    /// the dropped sender and say goodbye with a sealed CLOSE, inside the close's own bound. A
    /// healthy paced send caught here loses that CLOSE, and a send starting just after this scan
    /// stays stuck until a later fire or an abandon.
    fn fire_wedged(&self) {
        for cancel in lock_cancels(&self.cancels).values() {
            if cancel.writing.load(Ordering::SeqCst) {
                cancel.fire();
            }
        }
    }

    /// One line about the link's life, with the newest id so a reader can tell a stale id from a
    /// bad one. Only for these rare events, never per frame, and never a payload: a line per send
    /// would be a timing trace of keystrokes, which the pacer exists to hide.
    fn note(&self, event: &str, id: &str) {
        match self.next_id.load(Ordering::Relaxed).checked_sub(1) {
            Some(newest) => eprintln!("link: {event} id={id:?} newest={newest}"),
            None => eprintln!("link: {event} id={id:?} newest=none"),
        }
    }

    #[cfg(test)]
    fn pump_tokens(&self) -> usize {
        lock_cancels(&self.cancels).len()
    }
}

/// Handles travel separately from scan text. A pasted string can never name
/// an offer held by the OS URL handler, even if it looks like its generation.
#[derive(serde::Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum PairInput {
    Scan(String),
    Opened { handle: String },
}

fn start_scan(
    raw: &str,
    scheme: &str,
    entered: Moment,
) -> Result<(PairingLink, Moment), LinkCommandError> {
    let link = hylla_remote_link::camera::scan(raw, scheme).ok_or(LinkCommandError::BadLink)?;
    Ok((link, entered))
}

impl LinkSession {
    async fn approval<T>(
        &self,
        answer: Option<Result<(), ClientError>>,
        cancelled: &Receiver<()>,
        opened: Moment,
        now: impl FnOnce() -> Moment,
        commit: impl FnOnce() -> Result<T, LinkCommandError>,
    ) -> Result<T, LinkCommandError> {
        answer
            .ok_or(LinkCommandError::ApprovalTimeout)?
            .map_err(LinkCommandError::Client)?;
        // A cancellation, another pairing or expiry can win after the reply.
        let _guard = self.pairing.lock().await;
        if cancelled.is_closed() {
            return Err(LinkCommandError::Cancelled);
        }
        if now().remaining_since(opened).is_zero() {
            return Err(LinkCommandError::ApprovalTimeout);
        }
        commit()
    }
}

trait RemovalMark {
    fn clear_and_save(&self) -> Result<(), LinkCommandError>;
}

impl<R: tauri::Runtime> RemovalMark for tauri::AppHandle<R> {
    fn clear_and_save(&self) -> Result<(), LinkCommandError> {
        use tauri_plugin_store::StoreExt;
        let store = self
            .store(crate::phone_lock::STORE)
            .map_err(|_| LinkCommandError::RemovalMark)?;
        store.delete("link.removed_by");
        // Save even if absent: a prior attempt may have deleted only in memory.
        store.save().map_err(|_| LinkCommandError::RemovalMark)
    }
}

impl PairInput {
    fn save_pin(
        &self,
        store: &dyn SecretStore,
        encoded: &[u8],
        mark: &dyn RemovalMark,
    ) -> Result<(), LinkCommandError> {
        if matches!(self, Self::Opened { .. }) {
            if read_pin(store)?.is_some() {
                return Err(LinkCommandError::Cancelled);
            }
            // Clear and save first, then write the pin. The worst cut leaves a
            // device unpaired and unmarked, which is only a second scan.
            mark.clear_and_save()?;
        }
        // The pin holds no secret and link_status reads it at every launch.
        store
            .write(PIN_ACCOUNT, encoded, AccessPolicy::DeviceUnlocked)
            .map_err(LinkCommandError::Identity)
    }
}

/// Pairs with the desktop named by a v2 link and pins it. `path` is the endpoint the desktop
/// serves the link on; the handshake binds it, so it must match byte for byte. `on_code` gets
/// the match code once the phone is waiting: the desktop lists this phone under the same code,
/// which is how its owner tells this phone from one racing it.
#[tauri::command]
pub async fn link_pair<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    lock: State<'_, PhoneLock>,
    session: State<'_, LinkSession>,
    link: PairInput,
    label: String,
    path: String,
    on_code: Channel<String>,
) -> Result<Paired, LinkCommandError> {
    let entered = Moment::now();
    let secrets = app.state::<Secrets>();
    let mut input = link;
    let (link, opened) = match &mut input {
        PairInput::Scan(raw) => {
            let scheme = crate::question_link::scheme_of(app.config()).unwrap_or_default();
            start_scan(&std::mem::take(raw), &scheme, entered)?
        }
        PairInput::Opened { handle } => {
            let pending = app.state::<crate::question_link::Pending>();
            let ready = secrets
                .ready()
                .await
                .map_err(|_| LinkCommandError::Recovering)?;
            if read_pin(ready.store().as_ref())?.is_some() {
                pending.dismiss(handle);
                return Err(LinkCommandError::Cancelled);
            }
            drop(ready);
            pending
                .confirm(handle)
                .await
                .ok_or(LinkCommandError::Cancelled)?
        }
    };
    let desktop = Desktop {
        link,
        label,
        path,
        on_code,
        opened,
    };
    pair_with(
        &secrets,
        &lock,
        &session,
        &input,
        &app,
        desktop,
        Moment::now,
    )
    .await
}

struct Desktop {
    link: PairingLink,
    label: String,
    path: String,
    on_code: Channel<String>,
    opened: Moment,
}

type Answer = (PinnedDesktop, Moment, Option<Result<(), ClientError>>);

trait Enrollment {
    fn enroll(
        self,
        device: &StaticKeypair,
        cancelled: &mut Receiver<()>,
    ) -> impl Future<Output = Result<Answer, LinkCommandError>> + Send;
}

impl Enrollment for Desktop {
    async fn enroll(
        self,
        device: &StaticKeypair,
        cancelled: &mut Receiver<()>,
    ) -> Result<Answer, LinkCommandError> {
        let Self {
            link,
            label,
            path,
            on_code,
            opened,
        } = self;
        let mut client = SealedClient::pair(&link, device, &label, &path)
            .await
            .map_err(LinkCommandError::Client)?;
        drop(link); // Wipe the one-use secret before waiting for approval.
        let pin = client.pinned();
        let code =
            match_code(client.session().handshake_hash()).map_err(LinkCommandError::Crypto)?;
        if on_code.send(code).is_err() {
            // A screen that cannot show the code leaves the owner nothing to check against.
            let _ = client.close(PHONE_CLOSE_CODE, "").await;
            return Err(LinkCommandError::Cancelled);
        }
        // Sealed in, but enrolled only once the owner allows this phone on the desktop. A newer
        // pair or `link_pair_cancel` ends the wait: a stale sender is a cancelled wait.
        let answer = {
            let mut wait = std::pin::pin!(
                client.owner_answer_within(|| Moment::now().remaining_since(opened))
            );
            std::future::poll_fn(|cx| {
                if cancelled.poll_recv(cx).is_ready() {
                    return Poll::Ready(None);
                }
                wait.as_mut().poll(cx).map(Some)
            })
            .await
        };
        let Some(answer) = answer else {
            // The user walked away from the wait; the desktop drops the request when this closes.
            let _ = client.close(PHONE_CLOSE_CODE, "").await;
            return Err(LinkCommandError::Cancelled);
        };
        Ok((pin, opened, answer))
    }
}

async fn pair_with(
    secrets: &Secrets,
    lock: &PhoneLock,
    session: &LinkSession,
    input: &PairInput,
    mark: &(impl RemovalMark + Sync),
    desktop: impl Enrollment,
    now: impl FnOnce() -> Moment,
) -> Result<Paired, LinkCommandError> {
    let policy = lock
        .device_key_policy()
        .map_err(|e| LinkCommandError::Identity(IdentityError::LockDeclaration(e)))?;
    // Cancel is independent of the store guard, even during the handshake.
    let (tx, mut cancelled) = async_runtime::channel::<()>(1);
    *session.pairing.lock().await = Some(tx);
    let mut ready = secrets
        .ready()
        .await
        .map_err(|_| LinkCommandError::Recovering)?;
    if ready.previous().is_some() {
        return Err(LinkCommandError::Recovering);
    }
    if cancelled.is_closed() {
        return Err(LinkCommandError::Cancelled);
    }
    let storage = ready.store();
    let store = storage.as_ref();
    let replacement = match store
        .read(PIN_ACCOUNT)
        .map_err(LinkCommandError::Identity)?
    {
        Some(old) => {
            if matches!(input, PairInput::Opened { .. }) {
                return Err(LinkCommandError::Cancelled);
            }
            admit(lock)?;
            decode_pin(&old)?;
            Some(
                ready
                    .begin(policy, old)
                    .map_err(LinkCommandError::Identity)?,
            )
        }
        None => None,
    };
    let device = match &replacement {
        Some((_, attempt)) => attempt.device.clone(),
        None => ready
            .device(policy)
            .await
            .map_err(LinkCommandError::Identity)?,
    };
    drop(ready);
    // No store or session lock spans the handshake or the owner's decision.
    let enrolled = desktop.enroll(&device, &mut cancelled).await;
    let mut ready = secrets
        .ready()
        .await
        .map_err(|_| LinkCommandError::Recovering)?;
    if replacement.as_ref().is_some_and(|(id, _)| !ready.owns(*id)) {
        return Err(LinkCommandError::Cancelled);
    }
    let result = async {
        let (pin, opened, answer) = enrolled?;
        let mut live = session.live.lock().await;
        session
            .approval(answer, &cancelled, opened, now, || {
                let mut paired = describe(&pin)?;
                let encoded = encode_pin(&pin)?;
                if let Some((_, attempt)) = &replacement {
                    paired.previous = Some(Box::new(describe(&decode_pin(attempt.previous())?)?));
                    attempt
                        .stage(store, &encoded)
                        .map_err(LinkCommandError::Identity)?;
                    session.fire_wedged();
                    live.take();
                    lock.recache(None);
                    ready
                        .promote(attempt, &encoded)
                        .map_err(|_| LinkCommandError::Recovering)?;
                } else {
                    input.save_pin(store, &encoded, mark)?;
                }
                lock.recache(Some(device));
                Ok(paired)
            })
            .await
    }
    .await;
    // Once promotion starts, only recovery may touch staging. An older
    // cancelled waiter must never discard a newer attempt's key.
    if let Some((id, _)) = replacement {
        ready
            .abandon(id)
            .map_err(|_| LinkCommandError::Recovering)?;
    }
    result
}

/// Checks an offer before a replacement can discard the saved computer. No key or socket is opened.
#[tauri::command]
pub fn link_pair_validate<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    link: PairInput,
) -> Result<(), LinkCommandError> {
    let PairInput::Scan(raw) = link else {
        return Err(LinkCommandError::BadLink);
    };
    let scheme = crate::question_link::scheme_of(app.config()).unwrap_or_default();
    hylla_remote_link::camera::scan(&raw, &scheme)
        .map(drop)
        .ok_or(LinkCommandError::BadLink)
}

/// Ends a `link_pair` still waiting for the owner. Nothing waiting is not an error: the wait may
/// have ended the same instant.
#[tauri::command]
pub async fn link_pair_cancel<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    session: State<'_, LinkSession>,
    handle: Option<String>,
) -> Result<(), LinkCommandError> {
    if let Some(id) = handle {
        app.state::<crate::question_link::Pending>().dismiss(&id);
        return Ok(());
    }
    session.pairing.lock().await.take();
    Ok(())
}

async fn resume_identity(
    ready: &link_identity::Ready,
    lock: &PhoneLock,
    cached: Option<StaticKeypair>,
) -> Result<(PinnedDesktop, StaticKeypair), LinkCommandError> {
    let storage = ready.store();
    let store = storage.as_ref();
    let pin = read_pin(store)?.ok_or(LinkCommandError::NotPaired)?;
    // Unlocked with a cached key: reconnects never prompt again.
    let device = match cached {
        Some(key) => key,
        None => ready
            .device(
                lock.device_key_policy()
                    .map_err(|e| LinkCommandError::Identity(IdentityError::LockDeclaration(e)))?,
            )
            .await
            .map_err(LinkCommandError::Identity)?,
    };
    Ok((pin, device))
}

/// RESUMEs against the pinned desktop and streams every received app frame to `channel` as raw
/// bytes, ending with one typed [`LinkEnd`].
#[tauri::command]
pub async fn link_open(
    secrets: State<'_, Secrets>,
    lock: State<'_, PhoneLock>,
    session: State<'_, LinkSession>,
    path: String,
    channel: Channel<InvokeResponseBody>,
) -> Result<LinkOpened, LinkCommandError> {
    // Checked under the session lock, so a lock landing mid-open still ends this link: its
    // CLOSE waits on the same mutex.
    admit(&lock)?;
    let ready = secrets
        .ready()
        .await
        .map_err(|_| LinkCommandError::Recovering)?;
    if ready.previous().is_some() {
        return Err(LinkCommandError::Recovering);
    }
    let mut live = session.live.lock().await;
    let cached = admit(&lock)?;
    // A pump stuck in a write never sees its sender drop, so it would keep its socket and hold
    // the webview's queue with it.
    session.fire_wedged();
    // Supersede rather than refuse: a webview that reloaded, crashed or redialled before its
    // close landed would otherwise be locked out of a session nobody can reach, and refusing
    // the dial strands the phone until the app restarts. Dropping the sender is the previous
    // pump's signal to send its sealed CLOSE and stop. Taken AFTER `admit`, so a locked phone
    // never ends the live link.
    live.take();
    let (pin, device) = resume_identity(&ready, &lock, cached).await?;
    drop(ready);
    let client = SealedClient::resume(&pin, &device, &path)
        .await
        .map_err(LinkCommandError::Client)?;
    let id = session.next_id.fetch_add(1, Ordering::Relaxed);
    let link_id = id.to_string();
    session.note("link_open", &link_id);
    let opened = LinkOpened {
        link_id: link_id.clone(),
        max_frame: client.bounds().max_frame,
        via: client.reached().to_string(),
        route: route_of(client.reached()),
    };
    // Depth 1: a send waits for the previous one to reach the socket, so the webview feels
    // backpressure instead of queueing unboundedly in this process.
    let (tx, commands) = async_runtime::channel(1);
    let (cancel, ticket) = session.register(id);
    let abandoned = ticket.abandoned.clone();
    async_runtime::spawn(pump(client, commands, channel, cancel, ticket));
    *live = Some(LiveLink {
        id: link_id,
        sender: tx,
        abandoned,
    });
    Ok(opened)
}

/// Where this phone would leave from to reach each pinned address, as one comparable line; see
/// [`path_of`]. Reads the routing table only.
#[tauri::command]
pub async fn link_path(secrets: State<'_, Secrets>) -> Result<String, LinkCommandError> {
    let ready = secrets
        .ready()
        .await
        .map_err(|_| LinkCommandError::Recovering)?;
    let pin = read_pin(ready.store().as_ref())?.ok_or(LinkCommandError::NotPaired)?;
    Ok(path_of(&pin))
}

/// Replaces the pinned desktop's addresses with `addrs`, preferred first, as the desktop listed
/// them for this phone over the sealed link. The key and the handshake bound stay as pinned, so
/// an address that is not the desktop's only ever reaches a handshake that refuses.
#[tauri::command]
pub async fn link_repin(
    secrets: State<'_, Secrets>,
    lock: State<'_, PhoneLock>,
    addrs: Vec<String>,
) -> Result<Paired, LinkCommandError> {
    admit(&lock)?;
    let ready = secrets
        .ready()
        .await
        .map_err(|_| LinkCommandError::Recovering)?;
    // An address refresh queued behind replacement belongs to the old link.
    if ready.previous().is_some() {
        return Err(LinkCommandError::Cancelled);
    }
    let storage = ready.store();
    let store = storage.as_ref();
    let mut pin = read_pin(store)?.ok_or(LinkCommandError::NotPaired)?;
    let parsed: Vec<std::net::SocketAddr> = addrs
        .iter()
        .map(|a| {
            a.parse()
                .map_err(|_| LinkCommandError::BadAddresses(a.clone()))
        })
        .collect::<Result<_, _>>()?;
    // The pairing link's own rules: dialable, and each named once.
    for (i, addr) in parsed.iter().enumerate() {
        if is_unspecified_host(*addr) || parsed[..i].contains(addr) {
            return Err(LinkCommandError::BadAddresses(addr.to_string()));
        }
    }
    let (first, rest) = parsed
        .split_first()
        .ok_or_else(|| LinkCommandError::BadAddresses(String::new()))?;
    if pin.addr == *first && pin.also == rest {
        return describe(&pin);
    }
    pin.addr = *first;
    pin.also = rest.to_vec();
    store
        .write(
            PIN_ACCOUNT,
            &encode_pin(&pin)?,
            AccessPolicy::DeviceUnlocked,
        )
        .map_err(LinkCommandError::Identity)?;
    describe(&pin)
}

/// Sends one app frame on the link [`LINK_ID_HEADER`] names; the request body is the frame's raw
/// bytes. Naming the link keeps a socket the webview still holds out of the link that replaced it.
#[tauri::command]
pub async fn link_send(
    lock: State<'_, PhoneLock>,
    session: State<'_, LinkSession>,
    request: Request<'_>,
) -> Result<(), LinkCommandError> {
    admit(&lock)?;
    let InvokeBody::Raw(frame) = request.body() else {
        return Err(LinkCommandError::RawBodyRequired);
    };
    let pace = pace_of(request.headers())?;
    let Some(id) = parse_link_id(request.headers().get(LINK_ID_HEADER)) else {
        session.note("link_send refused, unreadable id", "unreadable");
        return Err(LinkCommandError::BadLinkId);
    };
    if id >= session.next_id.load(Ordering::Relaxed) {
        session.note("link_send refused, never opened", &id.to_string());
        return Err(LinkCommandError::BadLinkId);
    }
    let Some((tx, abandoned)) = session.open_link(id).await else {
        session.note("link_send refused, not open", &id.to_string());
        return Err(LinkCommandError::NotOpen);
    };
    let (reply, mut sent) = async_runtime::channel(1);
    let answer = match tx.send(Outgoing::Frame(frame.clone(), pace, reply)).await {
        Ok(()) => reply_or_ended(&tx, &mut sent).await,
        Err(_) => None,
    };
    answer.unwrap_or_else(|| {
        session.note("link_send refused, link ended", &id.to_string());
        Err(ended_as(&abandoned))
    })
}

#[tauri::command]
pub async fn link_close(
    session: State<'_, LinkSession>,
    link_id: String,
) -> Result<(), LinkCommandError> {
    session.note("link_close", &link_id);
    let link = {
        let mut live = session.live.lock().await;
        if live.as_ref().is_none_or(|link| link.id != link_id) {
            return Ok(());
        }
        live.take().expect("matching live link")
    };
    let (reply, mut closed) = async_runtime::channel(1);
    if link.sender.send(Outgoing::Close(reply)).await.is_err() {
        return Err(ended_as(&link.abandoned));
    }
    match reply_or_ended(&link.sender, &mut closed).await {
        Some(result) => result,
        None => Err(ended_as(&link.abandoned)),
    }
}

/// Cuts off the link `link_id` names, wherever it has got to, with no sealed CLOSE: the last
/// resort for a call stuck on a peer that stopped reading. Takes neither the lock gate, because a
/// lock must never keep a link from ending, nor `live`, because a dial may hold that for its whole
/// bound. An id naming nothing still running is not an error: this can lose a race with the link
/// ending.
#[tauri::command]
pub async fn link_abandon(
    session: State<'_, LinkSession>,
    link_id: String,
) -> Result<(), LinkCommandError> {
    session.note("link_abandon", &link_id);
    if let Some(id) = parse_minted_id(&link_id) {
        if let Some(cancel) = lock_cancels(&session.cancels).get(&id) {
            cancel.fire();
        }
    }
    Ok(())
}

/// Ends any live link, then deletes the desktop pin and the device key.
#[tauri::command]
pub async fn link_forget(
    secrets: State<'_, Secrets>,
    lock: State<'_, PhoneLock>,
    session: State<'_, LinkSession>,
) -> Result<(), LinkCommandError> {
    session.note("link_forget", "none");
    secrets
        .erase(&lock, &session)
        .await
        .map_err(LinkCommandError::Identity)
}

#[tauri::command]
pub async fn link_status(secrets: State<'_, Secrets>) -> Result<Option<Paired>, LinkCommandError> {
    let ready = secrets.ready().await.map_err(|e| match e {
        IdentityError::UnlockRequired => LinkCommandError::Identity(e),
        _ => LinkCommandError::Recovering,
    })?;
    let mut paired = read_pin(ready.store().as_ref())?
        .map(|pin| describe(&pin))
        .transpose()?;
    if let (Some(desktop), Some(old)) = (&mut paired, ready.previous()) {
        desktop.previous = Some(Box::new(describe(&decode_pin(old)?)?));
    }
    Ok(paired)
}

#[tauri::command]
pub async fn link_pair_cleaned(secrets: State<'_, Secrets>) -> Result<(), LinkCommandError> {
    let mut ready = secrets
        .ready()
        .await
        .map_err(|_| LinkCommandError::Recovering)?;
    ready.cleaned().map_err(|_| LinkCommandError::Recovering)
}

enum Event {
    Cancelled,
    Command(Option<Outgoing>),
    Inbound(Result<Inbound, ClientError>),
}

/// Runs `work` until it finishes or the cancel fires, `None` for the cancel. The cancel is polled
/// first, so work that is always ready can never starve it.
async fn or_cancelled<F: Future>(cancel: &mut Receiver<()>, work: F) -> Option<F::Output> {
    let mut work = std::pin::pin!(work);
    std::future::poll_fn(|cx| {
        if cancel.poll_recv(cx).is_ready() {
            return Poll::Ready(None);
        }
        work.as_mut().poll(cx).map(Some)
    })
    .await
}

/// A cancelled link's last act: refuses further calls, answers the call it was stuck on and every
/// call queued behind it, then tells the webview once. A reply channel is depth 1 and holds only
/// this answer, so `try_send` can only fail on a caller that has already gone.
fn cut_off(
    commands: &mut Receiver<Outgoing>,
    channel: &Channel<InvokeResponseBody>,
    stuck: Option<Sender<Result<(), LinkCommandError>>>,
) {
    commands.close();
    if let Some(reply) = stuck {
        let _ = reply.try_send(Err(LinkCommandError::Abandoned));
    }
    while let Ok(queued) = commands.try_recv() {
        let (Outgoing::Frame(_, _, reply) | Outgoing::Close(reply)) = queued;
        let _ = reply.try_send(Err(LinkCommandError::Abandoned));
    }
    let message = LinkCommandError::Abandoned.to_string();
    end(channel, LinkEnd::Error { message });
}

/// Owns the client for the link's lifetime. `SealedClient::recv` is dropped mid-wait whenever a
/// command arrives; that is safe because its only suspension point is the socket read, and a
/// partially reassembled frame lives in the codec, not the future. `send` and `close` are not
/// cancel-safe, so a cancel during either ends the client with them and never goes on to a CLOSE.
async fn pump(
    mut client: SealedClient,
    mut commands: Receiver<Outgoing>,
    channel: Channel<InvokeResponseBody>,
    mut cancel: Receiver<()>,
    ticket: PumpTicket,
) {
    loop {
        let event = {
            let mut recv = std::pin::pin!(client.recv());
            std::future::poll_fn(|cx| {
                if cancel.poll_recv(cx).is_ready() {
                    return Poll::Ready(Event::Cancelled);
                }
                if let Poll::Ready(command) = commands.poll_recv(cx) {
                    return Poll::Ready(Event::Command(command));
                }
                recv.as_mut().poll(cx).map(Event::Inbound)
            })
            .await
        };
        match event {
            Event::Cancelled => {
                // The socket ends first, so anyone freed below finds it already gone.
                drop(client);
                return cut_off(&mut commands, &channel, None);
            }
            Event::Command(Some(Outgoing::Frame(frame, pace, reply))) => {
                ticket.set_writing(true);
                let send = client.send_with(&frame, pace);
                let Some(sent) = or_cancelled(&mut cancel, send).await else {
                    drop(client);
                    return cut_off(&mut commands, &channel, Some(reply));
                };
                ticket.set_writing(false);
                let failure = sent.as_ref().err().map(|e| chain(e));
                // The caller may have stopped waiting; the failure still ends the stream below.
                let _ = reply.send(sent.map_err(LinkCommandError::Client)).await;
                if let Some(message) = failure {
                    return end(&channel, LinkEnd::Error { message });
                }
            }
            Event::Command(Some(Outgoing::Close(reply))) => {
                ticket.set_writing(true);
                // `close` owns the client, so a cancel drops the socket with its future.
                let close = client.close(PHONE_CLOSE_CODE, "");
                let Some(closed) = or_cancelled(&mut cancel, close).await else {
                    return cut_off(&mut commands, &channel, Some(reply));
                };
                // The caller may have stopped waiting; nothing else can take the result.
                let _ = reply.send(closed.map_err(LinkCommandError::Client)).await;
                return;
            }
            Event::Command(None) => {
                ticket.set_writing(true);
                // Forgotten or superseded: nobody is left to hand a close failure to, or to read
                // a channel end if a cancel stops this close.
                let _ = or_cancelled(&mut cancel, client.close(PHONE_CLOSE_CODE, "")).await;
                return;
            }
            Event::Inbound(Ok(Inbound::Frame(frame))) => {
                if channel.send(InvokeResponseBody::Raw(frame)).is_err() {
                    ticket.set_writing(true);
                    // The webview is gone; no reader remains for a close failure or a channel end.
                    let _ = or_cancelled(&mut cancel, client.close(PHONE_CLOSE_CODE, "")).await;
                    return;
                }
            }
            Event::Inbound(Ok(Inbound::Close { code, reason })) => {
                return end(&channel, LinkEnd::Close { code, reason });
            }
            Event::Inbound(Err(e)) => {
                return end(&channel, LinkEnd::Error { message: chain(&e) });
            }
        }
    }
}

fn end(channel: &Channel<InvokeResponseBody>, last: LinkEnd) {
    // The link is over either way; a webview that cannot take its end message has already gone.
    let _ = last.body().and_then(|body| channel.send(body));
}

#[cfg(test)]
mod tests {
    use std::mem::ManuallyDrop;
    use std::net::{TcpListener, TcpStream};
    use std::sync::{mpsc, Arc};
    use std::time::Instant;

    use hylla_remote_link::handshake::{fingerprint, Mode, PSK_LEN};
    use hylla_remote_link::pacing::KeystrokePolicy;
    use hylla_remote_link::record::{
        Inbound, LinkBounds, RecordBuckets, RecordError, PAIRING_APPROVED, PAIRING_DECLINED,
    };
    use hylla_remote_link::test_responder::{Admitted, InProcessDesktop, PhoneRecord, PhoneWrites};
    use serde_json::{json, Value};
    use tauri::async_runtime::block_on;
    use tauri::ipc::{CallbackFn, InvokeBody, InvokeResponseBody};
    use tauri::test::{
        get_ipc_response, mock_builder, mock_context, noop_assets, MockRuntime, INVOKE_KEY,
    };
    use tauri::webview::InvokeRequest;
    use tauri::{WebviewWindow, WebviewWindowBuilder};

    use super::*;
    use crate::link_identity::{self, MemoryStore, StoreOp};
    use crate::phone_lock::{self, LockDeclaration, SHIPPED_DEFAULT};
    mod pace;
    mod replacement;

    #[test]
    fn scan_budget_starts_at_entry_and_expiry_while_waiting_for_the_commit_lock_refuses_allow() {
        use std::cell::Cell;
        use std::task::{Context, Waker};
        block_on(async {
            let origin = Instant::now();
            let at = |seconds| {
                let elapsed = Duration::from_secs(seconds);
                Moment::new(
                    std::time::SystemTime::UNIX_EPOCH + elapsed,
                    origin + elapsed,
                )
            };
            let entered = at(0);
            let raw = format!(
                "http://10.0.0.1:4953/#v=2&k={}&p={}&h=5000",
                "a".repeat(64),
                "b".repeat(64)
            );
            let (_, opened) = start_scan(&raw, "hylla", entered).unwrap();
            assert_eq!(entered.remaining_since(opened), Duration::from_secs(600));
            let session = LinkSession::default();
            let (tx, cancelled) = async_runtime::channel(1);
            let mut held = session.pairing.lock().await;
            *held = Some(tx);
            let now = Cell::new(entered);
            let pinned = Cell::new(false);
            let commit = || {
                pinned.set(true);
                Ok(())
            };
            let mut allow = std::pin::pin!(session.approval(
                Some(Ok(())),
                &cancelled,
                opened,
                || now.get(),
                commit
            ));
            let mut cx = Context::from_waker(Waker::noop());
            assert!(allow.as_mut().poll(&mut cx).is_pending());
            now.set(at(600));
            drop(held);
            assert!(matches!(
                allow.await,
                Err(LinkCommandError::ApprovalTimeout)
            ));
            assert!(matches!(
                session
                    .approval(None, &cancelled, opened, || entered, commit)
                    .await,
                Err(LinkCommandError::ApprovalTimeout)
            ));
            assert!(!pinned.get());
            session
                .approval(Some(Ok(())), &cancelled, opened, || at(599), commit)
                .await
                .unwrap();
            assert!(pinned.get());
        });
    }

    #[test]
    fn camera_pin_never_survives_with_an_old_removal_even_across_a_crash() {
        use std::cell::Cell;
        struct Mark {
            saved: Cell<bool>,
            fail: Cell<bool>,
        }
        impl RemovalMark for Mark {
            fn clear_and_save(&self) -> Result<(), LinkCommandError> {
                if self.fail.get() {
                    return Err(LinkCommandError::RemovalMark);
                }
                self.saved.set(false);
                Ok(())
            }
        }
        let mark = Mark {
            saved: Cell::new(true),
            fail: Cell::new(true),
        };
        let store = MemoryStore::default();
        let camera: PairInput = serde_json::from_value(json!({"handle":"1"})).unwrap();
        let scan: PairInput = serde_json::from_value(json!("scanned text")).unwrap();
        let scanned = MemoryStore::default();
        // The mark refuses every request. A scan must still save its pin.
        scan.save_pin(&scanned, b"scan pin", &mark).unwrap();
        assert_eq!(
            scanned.get(PIN_ACCOUNT).as_deref(),
            Some(b"scan pin".as_slice())
        );
        let commit = || camera.save_pin(&store, b"new pin", &mark);
        assert!(matches!(commit(), Err(LinkCommandError::RemovalMark)));
        assert!(mark.saved.get());
        assert_eq!(store.get(PIN_ACCOUNT), None);
        mark.fail.set(false);
        store.crash_after(Some(0));
        let crash = std::panic::catch_unwind(std::panic::AssertUnwindSafe(&commit)).unwrap_err();
        assert!(crash.is::<link_identity::Crash>());
        assert!(!mark.saved.get());
        assert_eq!(store.get(PIN_ACCOUNT), None);
        store.crash_after(None);
        store.break_writes_to(Some(PIN_ACCOUNT));
        assert!(commit().is_err());
        assert_eq!(store.get(PIN_ACCOUNT), None);
        store.break_writes_to(None);
        mark.saved.set(true);
        commit().unwrap();
        // State at restart, without any webview cleanup.
        assert!(!mark.saved.get());
        assert_eq!(
            store.get(PIN_ACCOUNT).as_deref(),
            Some(b"new pin".as_slice())
        );
    }

    fn refusal(response: Result<InvokeResponseBody, Value>) -> Value {
        response.expect_err("the command was refused")
    }

    fn shipped_lock() -> PhoneLock {
        let shipped: Value = serde_json::from_str(SHIPPED_DEFAULT).expect("shipped default");
        PhoneLock::new(LockDeclaration::parse(|k| shipped.get(k).cloned()))
    }

    /// A mock app over `store` with every link and lock command, frames to the webview landing on
    /// the returned receiver.
    fn link_app(
        store: Arc<MemoryStore>,
        lock: PhoneLock,
    ) -> (
        tauri::App<MockRuntime>,
        WebviewWindow<MockRuntime>,
        mpsc::Receiver<InvokeResponseBody>,
    ) {
        let (app, webview, mut frames) = link_app_on(store, lock, &[CHANNEL_ID]);
        (app, webview, frames.remove(0))
    }

    /// [`link_app`] with one receiver per channel id in `channels`, in that order, so each link
    /// opened on its own channel is heard alone.
    fn link_app_on(
        store: Arc<MemoryStore>,
        lock: PhoneLock,
        channels: &[u32],
    ) -> (
        tauri::App<MockRuntime>,
        WebviewWindow<MockRuntime>,
        Vec<mpsc::Receiver<InvokeResponseBody>>,
    ) {
        let (to_webview, from_link): (HashMap<_, _>, Vec<_>) = channels
            .iter()
            .map(|&id| {
                let (to, from) = mpsc::channel::<InvokeResponseBody>();
                ((id, to), from)
            })
            .unzip();
        let app = mock_builder()
            .manage(Secrets::new(store))
            .manage(lock)
            .manage(LinkSession::default())
            .channel_interceptor(move |_, callback, _, body| {
                let Some(to_webview) = to_webview.get(&callback.0) else {
                    return false;
                };
                // The test may have finished reading; late frames have nowhere to go.
                let _ = to_webview.send(body.clone());
                true
            })
            .invoke_handler(tauri::generate_handler![
                link_pair,
                link_open,
                link_send,
                link_close,
                link_abandon,
                link_forget,
                phone_lock::phone_unlock
            ])
            .build(mock_context(noop_assets()))
            .expect("mock app");
        let webview = WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("webview");
        (app, webview, from_link)
    }

    /// Forgetting and pairing again inside one unlocked launch mints a new device key, and the
    /// desktop enrols only that one. A resume presenting the forgotten key is refused, so the
    /// phone would stay cut off until the app restarts. The new key is cached at pairing, so that
    /// resume needs no second Face ID prompt either.
    #[test]
    fn a_repair_after_forget_resumes_with_the_new_key_not_the_forgotten_one() {
        use tauri::Manager;
        let store = Arc::new(MemoryStore::default());
        let (app, webview, _frames) = link_app(store.clone(), shipped_lock());
        let cached = || {
            app.state::<PhoneLock>()
                .unlocked_key()
                .expect("unlocked")
                .map(|k| *k.public())
        };
        let mut desktop = owner_allows(block_on(InProcessDesktop::start(
            PATH,
            declared_bounds(),
            Some(PSK),
        )));
        pair(&webview, &desktop);
        let first = block_on(desktop.next_admitted()).phone;
        invoke(&webview, "phone_unlock", InvokeBody::default()).expect("unlock");

        assert_eq!(cached(), Some(first));

        invoke(&webview, "link_forget", InvokeBody::default()).expect("link_forget");
        assert_eq!(cached(), None, "the forgotten key is still cached");
        // The desktop no longer admits the forgotten key, as when its owner removes the phone.
        desktop.state().enrolled.clear();
        desktop.state().offer = Some(PSK);
        pair(&webview, &desktop);
        let second = block_on(desktop.next_admitted()).phone;
        assert_ne!(first, second, "the second pair reused the forgotten key");

        let reads = store.ops().len();
        let opened =
            invoke(&webview, "link_open", open_body()).expect("link_open after the second pair");
        // The webview's frame codec is bounded by what the desktop sealed in ADMIT, not by a
        // number of its own.
        assert_eq!(
            opened.deserialize::<Value>().expect("a JSON answer"),
            json!({
                "link_id": "0",
                "max_frame": declared_bounds().max_frame,
                "via": desktop.addr().to_string(),
                "route": "other",
            }),
        );
        let live = block_on(desktop.next_admitted());
        assert_eq!((live.mode, live.phone), (Mode::Resume, second));
        assert!(
            !store.ops()[reads..].iter().any(|op| matches!(
                op,
                StoreOp::Read(a) | StoreOp::ReadUnprotected(a) if a == link_identity::ACCOUNT
            )),
            "the resume went back to the Keychain, which prompts again"
        );
    }

    /// Forget and a fresh pair on a locked phone never open the gate: the new key is not cached,
    /// and the link still waits for Face ID.
    #[test]
    fn forget_then_pair_while_locked_stays_locked() {
        use tauri::Manager;
        let store = Arc::new(MemoryStore::default());
        let (app, webview, _frames) = link_app(store.clone(), shipped_lock());
        let mut desktop = owner_allows(block_on(InProcessDesktop::start(
            PATH,
            declared_bounds(),
            Some(PSK),
        )));
        pair(&webview, &desktop);
        block_on(desktop.next_admitted());
        invoke(&webview, "link_forget", InvokeBody::default()).expect("link_forget");
        let after_forget = app.state::<PhoneLock>().is_locked();
        desktop.state().enrolled.clear();
        desktop.state().offer = Some(PSK);
        pair(&webview, &desktop);
        block_on(desktop.next_admitted());
        let locked = json!({"kind": "locked", "message": LinkCommandError::Locked.to_string()});
        assert_eq!(
            (
                after_forget,
                app.state::<PhoneLock>().is_locked(),
                refusal(invoke(&webview, "link_open", open_body())),
            ),
            (true, true, locked)
        );
    }

    /// The link screens show a refusal's message as it is, so an undeclared lock must reach them
    /// in the declaration's own plain words: never a bare "locked", never a raw store key, and
    /// before any key is read or written.
    #[test]
    fn an_undeclared_lock_refuses_open_and_pair_in_the_declarations_plain_words() {
        let shipped: Value = serde_json::from_str(SHIPPED_DEFAULT).expect("shipped default");
        let missing = phone_lock::KEY_KEYCHAIN_POLICY;
        let lock = PhoneLock::new(LockDeclaration::parse(|k| {
            (k != missing).then(|| shipped.get(k).cloned()).flatten()
        }));
        let expected = json!({
            "kind": "identity",
            "message": phone_lock::LockDeclarationError::Missing { key: missing }.to_string(),
        });
        let store = Arc::new(MemoryStore::default());
        let (_app, webview, _frames) = link_app(store.clone(), lock);
        let desktop = block_on(InProcessDesktop::start(PATH, declared_bounds(), Some(PSK)));
        let link = desktop.link(*desktop.public(), PSK).to_link_string();

        let opened = refusal(invoke(&webview, "link_open", open_body()));
        let paired = refusal(invoke(&webview, "link_pair", pair_body(&link)));
        assert_eq!((&opened, &paired), (&expected, &expected));
        let message = expected["message"].as_str().expect("message");
        for key in phone_lock::KEYS {
            assert!(!message.contains(key), "{message} shows the raw key {key}");
        }
        assert_eq!(store.ops().len(), 0, "an undeclared lock touched the store");
    }

    /// Catches a Keychain that is not ready yet reaching the webview as a broken device key.
    #[test]
    fn a_keychain_not_yet_ready_refuses_open_as_identity_not_ready() {
        let shipped: Value = serde_json::from_str(SHIPPED_DEFAULT).expect("shipped default");
        // Lock off: a new launch holds no cached key, so `link_open` reads it from the Keychain.
        let lock_off = || {
            PhoneLock::new(LockDeclaration::parse(|k| {
                if k == phone_lock::KEY_ENABLED {
                    Some(json!(false))
                } else {
                    shipped.get(k).cloned()
                }
            }))
        };
        let store = Arc::new(MemoryStore::default());
        let (_paired_app, paired, _paired_frames) = link_app(store.clone(), lock_off());
        let mut desktop = owner_allows(block_on(InProcessDesktop::start(
            PATH,
            declared_bounds(),
            Some(PSK),
        )));
        pair(&paired, &desktop);
        block_on(desktop.next_admitted());
        let (_app, relaunched, _frames) = link_app(store.clone(), lock_off());
        // The test double fails this read with errSecInteractionNotAllowed.
        store.break_reads_of(Some(link_identity::ACCOUNT));

        assert_eq!(
            refusal(invoke(&relaunched, "link_open", open_body())),
            json!({
                "kind": "identity-not-ready",
                "message": "keychain error, OSStatus -25308",
            }),
        );
    }

    /// Catches the not-ready kind spreading to other keychain statuses or to a damaged key.
    #[test]
    fn only_errsec_interaction_not_allowed_is_identity_not_ready() {
        let kind = |e| LinkCommandError::Identity(e).kind();
        assert_eq!(
            (
                kind(IdentityError::Keychain { status: -25308 }),
                kind(IdentityError::Keychain { status: -25300 }),
                kind(IdentityError::Corrupt { len: 31 }),
            ),
            ("identity-not-ready", "identity", "identity"),
        );
    }

    fn open_body() -> InvokeBody {
        open_body_on(CHANNEL_ID)
    }

    fn open_body_on(channel: u32) -> InvokeBody {
        InvokeBody::Json(json!({"channel": format!("__CHANNEL__:{channel}"), "path": PATH}))
    }

    fn pair(webview: &WebviewWindow<MockRuntime>, desktop: &InProcessDesktop) {
        let link = desktop.link(*desktop.public(), PSK).to_link_string();
        invoke(webview, "link_pair", pair_body(&link)).expect("link_pair");
    }

    #[test]
    fn a_locked_phone_is_refused_before_any_socket_or_key_and_unlocking_opens_the_link() {
        let store = Arc::new(MemoryStore::default());
        let (_app, webview, _frames) = link_app(store.clone(), shipped_lock());
        let mut desktop = owner_allows(block_on(InProcessDesktop::start(
            PATH,
            declared_bounds(),
            Some(PSK),
        )));
        pair(&webview, &desktop);
        block_on(desktop.next_admitted());
        let locked = json!({"kind": "locked", "message": LinkCommandError::Locked.to_string()});
        // Both send paths must meet the gate: a keystroke-sized frame is queued on the pacer, a
        // larger one leaves as bulk.
        let record_body = declared_bounds().keystrokes.record_body();
        let paced = b"while locked".to_vec();
        let bulk = vec![0x5a; record_body + 1];
        assert!(
            paced.len() <= record_body,
            "the locked frame would not be paced"
        );

        // Cold start is locked: no RESUME, and the device key is not even read.
        let reads = store.ops().len();
        assert_eq!(refusal(invoke(&webview, "link_open", open_body())), locked);
        assert!(
            !store.ops()[reads..].iter().any(|op| matches!(
                op,
                StoreOp::Read(a) | StoreOp::ReadUnprotected(a) if a == link_identity::ACCOUNT
            )),
            "a locked link_open read the device key"
        );

        // The gate is ahead of the session, so a locked send names the lock rather than the
        // absent link the webview could otherwise read as "just reconnect".
        assert_eq!(
            refusal(invoke(&webview, "link_send", InvokeBody::Raw(paced))),
            locked
        );
        assert_eq!(
            refusal(invoke(&webview, "link_send", InvokeBody::Raw(bulk))),
            locked
        );

        invoke(&webview, "phone_unlock", InvokeBody::default()).expect("unlock");
        let opened =
            json_of(invoke(&webview, "link_open", open_body()).expect("link_open after unlock"));
        let mut live = block_on(desktop.next_admitted());
        assert_eq!(live.mode, Mode::Resume);
        send_naming(&webview, &opened["link_id"], b"after unlock").expect("link_send after unlock");

        // The first frame the desktop sees is the one sent after unlocking: neither refused frame
        // arrived, not even as a queued paced record.
        assert_eq!(
            block_on(live.link.next()),
            Some(Inbound::Frame(b"after unlock".to_vec()))
        );
    }

    /// A redial while the previous link is still live: React's cleanup only QUEUES `link_close`,
    /// so the dial that follows it can reach the native side first. Refusing that dial strands
    /// the phone on a session nothing can reach.
    #[test]
    fn a_redial_supersedes_the_live_link_instead_of_being_refused() {
        let store = Arc::new(MemoryStore::default());
        let (_app, webview, _frames) = link_app(store, shipped_lock());
        let mut desktop = owner_allows(block_on(InProcessDesktop::start(
            PATH,
            declared_bounds(),
            Some(PSK),
        )));
        pair(&webview, &desktop);
        block_on(desktop.next_admitted());
        invoke(&webview, "phone_unlock", InvokeBody::default()).expect("unlock");
        invoke(&webview, "link_open", open_body()).expect("first link_open");
        let mut first = block_on(desktop.next_admitted());

        let redialled =
            json_of(invoke(&webview, "link_open", open_body()).expect("the redial was refused"));

        let mut second = block_on(desktop.next_admitted());
        assert_eq!(second.mode, Mode::Resume);
        assert_eq!(
            block_on(first.link.next()),
            Some(Inbound::Close {
                code: PHONE_CLOSE_CODE,
                reason: String::new()
            }),
            "the superseded link stayed open"
        );

        // The surviving session is the new one: a frame leaves on it, not the one it replaced.
        send_naming(&webview, &redialled["link_id"], b"after the redial").expect("link_send");
        assert_eq!(
            block_on(second.link.next()),
            Some(Inbound::Frame(b"after the redial".to_vec()))
        );
    }

    #[test]
    fn a_stale_close_leaves_the_replacement_link_usable() {
        let store = Arc::new(MemoryStore::default());
        let (_app, webview, _frames) = link_app(store, shipped_lock());
        let mut desktop = owner_allows(block_on(InProcessDesktop::start(
            PATH,
            declared_bounds(),
            Some(PSK),
        )));
        pair(&webview, &desktop);
        block_on(desktop.next_admitted());
        invoke(&webview, "phone_unlock", InvokeBody::default()).expect("unlock");
        let first = json_of(invoke(&webview, "link_open", open_body()).expect("first open"));
        let _first_link = block_on(desktop.next_admitted());
        let second = json_of(invoke(&webview, "link_open", open_body()).expect("second open"));
        let mut second_link = block_on(desktop.next_admitted());
        invoke(
            &webview,
            "link_close",
            InvokeBody::Json(json!({ "linkId": first["link_id"] })),
        )
        .expect("stale close is harmless");
        send_naming(&webview, &second["link_id"], b"still the replacement")
            .expect("replacement stayed open");
        assert_eq!(
            block_on(second_link.link.next()),
            Some(Inbound::Frame(b"still the replacement".to_vec()))
        );
        for opened in [&first, &second] {
            assert!(
                opened["link_id"].as_str().is_some_and(|id| !id.is_empty()),
                "a successful open must return a nonempty link identity"
            );
        }
        assert_ne!(first["link_id"], second["link_id"]);
        invoke(
            &webview,
            "link_close",
            InvokeBody::Json(json!({ "linkId": second["link_id"] })),
        )
        .expect("matching close");
        assert_eq!(
            block_on(second_link.link.next()),
            Some(Inbound::Close {
                code: PHONE_CLOSE_CODE,
                reason: String::new()
            })
        );
        invoke(
            &webview,
            "link_close",
            InvokeBody::Json(json!({ "linkId": second["link_id"] })),
        )
        .expect("repeated close is harmless");
    }

    /// Two links opened in turn, with the desktop's end of each: the first is superseded, the
    /// second is live. Superseding ends the first link's socket; its end is returned so a test
    /// can read what reached it.
    fn superseded_and_live(
        webview: &WebviewWindow<MockRuntime>,
        desktop: &mut InProcessDesktop,
    ) -> (Value, Admitted, Value, Admitted) {
        superseded_and_live_on(webview, desktop, CHANNEL_ID, CHANNEL_ID)
    }

    /// [`superseded_and_live`] with each link opened on the channel id given for it.
    fn superseded_and_live_on(
        webview: &WebviewWindow<MockRuntime>,
        desktop: &mut InProcessDesktop,
        stale_channel: u32,
        live_channel: u32,
    ) -> (Value, Admitted, Value, Admitted) {
        pair(webview, desktop);
        block_on(desktop.next_admitted());
        invoke(webview, "phone_unlock", InvokeBody::default()).expect("unlock");
        let stale =
            json_of(invoke(webview, "link_open", open_body_on(stale_channel)).expect("first open"));
        let stale_link = block_on(desktop.next_admitted());
        let live =
            json_of(invoke(webview, "link_open", open_body_on(live_channel)).expect("second open"));
        let live_link = block_on(desktop.next_admitted());
        assert_ne!(stale["link_id"], live["link_id"]);
        (
            stale["link_id"].clone(),
            stale_link,
            live["link_id"].clone(),
            live_link,
        )
    }

    /// A socket the webview still holds after its link was replaced must not write into the newer
    /// link: those frames carry the old session's protocol state, so they stop here, before the
    /// desktop could see them.
    #[test]
    fn a_send_naming_a_replaced_link_is_refused_and_never_reaches_the_live_link() {
        let store = Arc::new(MemoryStore::default());
        let (_app, webview, _frames) = link_app(store, shipped_lock());
        let mut desktop = owner_allows(block_on(InProcessDesktop::start(
            PATH,
            declared_bounds(),
            Some(PSK),
        )));
        let (stale, _stale_link, live, mut live_link) = superseded_and_live(&webview, &mut desktop);

        let stale_send = send_naming(&webview, &stale, b"from the replaced link");
        let live_send = send_naming(&webview, &live, b"from the live link");

        let refused = stale_send.expect_err("a send naming the replaced link was accepted");
        assert_eq!(
            refused,
            json!({"kind": "not-open", "message": LinkCommandError::NotOpen.to_string()})
        );
        live_send.expect("a send naming the live link was refused");
        assert_eq!(
            block_on(live_link.link.next()),
            Some(Inbound::Frame(b"from the live link".to_vec())),
            "the first frame on the live link is not the send that named it"
        );
    }

    /// The accepted half of the refusal above: naming a link must not itself stop a send, and it
    /// must be the newest link that counts as live, not the first one this launch opened.
    #[test]
    fn a_send_naming_the_live_link_is_delivered() {
        let store = Arc::new(MemoryStore::default());
        let (_app, webview, _frames) = link_app(store, shipped_lock());
        let mut desktop = owner_allows(block_on(InProcessDesktop::start(
            PATH,
            declared_bounds(),
            Some(PSK),
        )));
        let (_stale, _stale_link, live, mut live_link) =
            superseded_and_live(&webview, &mut desktop);

        send_naming(&webview, &live, b"from the live link")
            .expect("a send naming the live link was refused");

        assert_eq!(
            block_on(live_link.link.next()),
            Some(Inbound::Frame(b"from the live link".to_vec()))
        );
    }

    /// A header value for the case tables, which mix byte strings of different lengths.
    fn header(value: &[u8]) -> Option<&[u8]> {
        Some(value)
    }

    /// A send carrying this header value, or none.
    fn send_with_header(
        webview: &WebviewWindow<MockRuntime>,
        value: Option<&[u8]>,
        frame: &[u8],
    ) -> Result<InvokeResponseBody, Value> {
        let mut headers = tauri::http::HeaderMap::new();
        if let Some(value) = value {
            headers.insert(
                LINK_ID_HEADER,
                tauri::http::HeaderValue::from_bytes(value).expect("a legal header value"),
            );
        }
        invoke_with_headers(
            webview,
            "link_send",
            InvokeBody::Raw(frame.to_vec()),
            headers,
        )
    }

    /// The ruled refusal for a send naming no real link. `not-open` is the routine answer for a
    /// link that was replaced, so a webview bug must not wear it.
    const BAD_LINK_ID: &str = "bad-link-id";

    /// Each named case whose send was not refused as [`BAD_LINK_ID`], and how.
    fn not_refused_as_bad_link_id(
        webview: &WebviewWindow<MockRuntime>,
        cases: &[(&str, Option<&[u8]>)],
    ) -> Vec<String> {
        let mut wrong = Vec::new();
        for (name, value) in cases {
            match send_with_header(webview, *value, name.as_bytes()) {
                Ok(_) => wrong.push(format!("{name}: accepted")),
                Err(refused) => {
                    let worded = refused["message"]
                        .as_str()
                        .is_some_and(|words| !words.is_empty());
                    if refused["kind"] != json!(BAD_LINK_ID) || !worded {
                        wrong.push(format!("{name}: refused as {refused}"));
                    }
                }
            }
        }
        wrong
    }

    /// A send naming nothing is a webview bug. Taking it would put the frame on whichever link
    /// happens to be live, which is what naming a link exists to stop.
    #[test]
    fn a_send_naming_no_link_is_refused_as_bad_link_id_and_never_reaches_the_live_link() {
        let store = Arc::new(MemoryStore::default());
        let (_app, webview, _frames) = link_app(store, shipped_lock());
        let mut desktop = owner_allows(block_on(InProcessDesktop::start(
            PATH,
            declared_bounds(),
            Some(PSK),
        )));
        let (_stale, _stale_link, live, mut live_link) =
            superseded_and_live(&webview, &mut desktop);

        let wrong = not_refused_as_bad_link_id(&webview, &[("no header", None)]);

        assert!(wrong.is_empty(), "not refused as bad-link-id: {wrong:#?}");
        send_naming(&webview, &live, b"marker").expect("a send naming the live link");
        assert_eq!(
            block_on(live_link.link.next()),
            Some(Inbound::Frame(b"marker".to_vec())),
            "the refused send reached the live link"
        );
    }

    /// Only the ids `link_open` mints are ids. `+1`, `01` and ` 1 ` read as the live link's number
    /// to a parser that trims or forgives, and `18446744073709551617` reads as it to one that
    /// wraps. The link they would then reach is the live one.
    #[test]
    fn a_send_with_a_malformed_link_id_is_refused_as_bad_link_id_and_never_reaches_the_live_link() {
        let store = Arc::new(MemoryStore::default());
        let (_app, webview, _frames) = link_app(store, shipped_lock());
        let mut desktop = owner_allows(block_on(InProcessDesktop::start(
            PATH,
            declared_bounds(),
            Some(PSK),
        )));
        let (_stale, _stale_link, live, mut live_link) =
            superseded_and_live(&webview, &mut desktop);
        assert_eq!(live, json!("1"), "the cases below name this id");

        let wrong = not_refused_as_bad_link_id(
            &webview,
            &[
                ("empty", header(b"")),
                ("words", header(b"not-a-link")),
                ("negative", header(b"-1")),
                ("signed live id", header(b"+1")),
                ("zero-padded live id", header(b"01")),
                ("not UTF-8", header(b"\xff\xfe")),
                ("spaces around the live id", header(b" 1 ")),
                ("space before the live id", header(b" 1")),
                ("space after the live id", header(b"1 ")),
                ("tab before the live id", header(b"\t1")),
                ("one past the id range", header(b"18446744073709551616")),
                (
                    "overflow that wraps to the live id",
                    header(b"18446744073709551617"),
                ),
            ],
        );

        assert!(wrong.is_empty(), "not refused as bad-link-id: {wrong:#?}");
        send_naming(&webview, &live, b"marker").expect("a send naming the live link");
        assert_eq!(
            block_on(live_link.link.next()),
            Some(Inbound::Frame(b"marker".to_vec())),
            "a refused send reached the live link"
        );
    }

    /// An id no link ever had is a webview bug too, not the routine race a replaced link is. `2`
    /// is the next id this launch would mint, the case an off-by-one in the check lets through.
    #[test]
    fn a_send_naming_a_link_never_opened_is_refused_as_bad_link_id_and_never_reaches_the_live_link()
    {
        let store = Arc::new(MemoryStore::default());
        let (_app, webview, _frames) = link_app(store, shipped_lock());
        let mut desktop = owner_allows(block_on(InProcessDesktop::start(
            PATH,
            declared_bounds(),
            Some(PSK),
        )));
        let (_stale, _stale_link, live, mut live_link) =
            superseded_and_live(&webview, &mut desktop);
        assert_eq!(live, json!("1"), "the cases below rely on this id");

        let wrong = not_refused_as_bad_link_id(
            &webview,
            &[("next to mint", header(b"2")), ("far off", header(b"999"))],
        );

        assert!(wrong.is_empty(), "not refused as bad-link-id: {wrong:#?}");
        send_naming(&webview, &live, b"marker").expect("a send naming the live link");
        assert_eq!(
            block_on(live_link.link.next()),
            Some(Inbound::Frame(b"marker".to_vec())),
            "a refused send reached the live link"
        );
    }

    /// With nothing open the same bugs must still read as bugs: checking for a live link first
    /// would answer each with the routine `not-open`.
    #[test]
    fn a_send_that_names_no_real_link_is_refused_as_bad_link_id_with_no_link_open() {
        let store = Arc::new(MemoryStore::default());
        let (_app, webview, _frames) = link_app(store, shipped_lock());
        let mut desktop = owner_allows(block_on(InProcessDesktop::start(
            PATH,
            declared_bounds(),
            Some(PSK),
        )));
        pair(&webview, &desktop);
        block_on(desktop.next_admitted());
        invoke(&webview, "phone_unlock", InvokeBody::default()).expect("unlock");

        let wrong = not_refused_as_bad_link_id(
            &webview,
            &[
                ("no header", None),
                ("words", header(b"not-a-link")),
                ("never opened", header(b"0")),
            ],
        );

        assert!(wrong.is_empty(), "not refused as bad-link-id: {wrong:#?}");
    }

    /// The lock answers first, whatever the send names: the webview must learn the phone is
    /// locked, not that its link is gone. `0` is the id a webview that outlived its link would
    /// still hold. Nothing re-locks a phone in one launch, so a link replaced while locked cannot
    /// be built here.
    #[test]
    fn a_locked_phone_is_told_it_is_locked_whatever_link_its_send_names() {
        let store = Arc::new(MemoryStore::default());
        let (_app, webview, _frames) = link_app(store, shipped_lock());
        let mut desktop = owner_allows(block_on(InProcessDesktop::start(
            PATH,
            declared_bounds(),
            Some(PSK),
        )));
        pair(&webview, &desktop);
        block_on(desktop.next_admitted());
        let locked = json!({"kind": "locked", "message": LinkCommandError::Locked.to_string()});

        for value in [
            header(b"0"),
            header(b"999"),
            None,
            header(b"not-a-link"),
            header(b"\xff\xfe"),
        ] {
            assert_eq!(
                refusal(send_with_header(&webview, value, b"while locked")),
                locked,
                "a locked send carrying {value:?}"
            );
        }
    }

    /// The short bound on anything an abandon frees. Far under [`wedge_bounds`]' handshake bound,
    /// so a close that merely waits that bound out does not pass as freed.
    const FREED_WITHIN: Duration = Duration::from_secs(10);
    /// How long a channel must stay quiet to count as finished. Only a negative rests on this, so
    /// a slow run can miss a second end but never invent one.
    const QUIET_FOR: Duration = Duration::from_millis(500);

    fn wedge_bounds() -> LinkBounds {
        LinkBounds {
            handshake_timeout: Duration::from_secs(60),
            ..declared_bounds()
        }
    }

    /// One whole-bucket record each millisecond for an hour after one paced frame. The pump writes
    /// that chaff from its receive arm, with no call in flight, so only this reaches that write.
    fn stall_bounds() -> LinkBounds {
        let bounds = wedge_bounds();
        LinkBounds {
            keystrokes: KeystrokePolicy::from_millis(
                1,
                3_600_000,
                3_600_000,
                30_011,
                &bounds.buckets,
            )
            .expect("pacing"),
            ..bounds
        }
    }

    /// An unlocked phone with one open link to a real desktop over a real socket.
    struct OpenLink {
        _app: tauri::App<MockRuntime>,
        webview: WebviewWindow<MockRuntime>,
        frames: mpsc::Receiver<InvokeResponseBody>,
        desktop: InProcessDesktop,
        store: Arc<MemoryStore>,
        id: Value,
        /// Never dropped: a dropped handle reads again, and on a failing run a pump still writing
        /// chaff would then spin for the rest of the test process.
        end: ManuallyDrop<Admitted>,
    }

    fn open_link() -> OpenLink {
        open_link_on(wedge_bounds())
    }

    fn open_link_on(bounds: LinkBounds) -> OpenLink {
        let store = Arc::new(MemoryStore::default());
        let (_app, webview, frames) = link_app(store.clone(), shipped_lock());
        let mut desktop = owner_allows(block_on(InProcessDesktop::start(PATH, bounds, Some(PSK))));
        pair(&webview, &desktop);
        block_on(desktop.next_admitted());
        invoke(&webview, "phone_unlock", InvokeBody::default()).expect("unlock");
        let id = json_of(invoke(&webview, "link_open", open_body()).expect("link_open"))["link_id"]
            .clone();
        let end = ManuallyDrop::new(block_on(desktop.next_admitted()));
        OpenLink {
            _app,
            webview,
            frames,
            desktop,
            store,
            id,
            end,
        }
    }

    /// A command the test expects to stay out, on its own thread, so the test can act meanwhile
    /// and bound the wait itself.
    fn off_thread(
        webview: &WebviewWindow<MockRuntime>,
        cmd: &'static str,
        body: InvokeBody,
    ) -> mpsc::Receiver<Result<(), Value>> {
        let webview = webview.clone();
        let (answer, answered) = mpsc::channel();
        std::thread::spawn(move || {
            // The test may already have failed and stopped listening.
            let _ = answer.send(ipc_call(&webview, cmd, body, Default::default()).map(drop));
        });
        answered
    }

    /// A send naming `id`, on its own thread for the same reason.
    fn send_off_thread(
        webview: &WebviewWindow<MockRuntime>,
        id: &Value,
        frame: Vec<u8>,
    ) -> mpsc::Receiver<Result<(), Value>> {
        let (webview, id) = (webview.clone(), id.clone());
        let (answer, answered) = mpsc::channel();
        std::thread::spawn(move || {
            let headers = link_id_headers(&id);
            let sent = ipc_call(&webview, "link_send", InvokeBody::Raw(frame), headers);
            // The test may already have failed and stopped listening.
            let _ = answer.send(sent.map(drop));
        });
        answered
    }

    /// Polls until `reached`, failing as setup past the short bound. `what` names the state.
    fn wait_for_setup(what: &str, mut reached: impl FnMut() -> bool) {
        let started = Instant::now();
        while !reached() {
            assert!(
                started.elapsed() < FREED_WITHIN,
                "setup: {what} not seen within {FREED_WITHIN:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The pump holds the stuck frame and a send has taken the queue's one slot, so that send is
    /// the queued call a cancel must answer. A depth-1 sender with no capacity shows exactly this.
    fn wait_until_a_send_is_queued(link: &OpenLink) {
        use tauri::Manager;
        let session = link.webview.state::<LinkSession>();
        wait_for_setup("a send queued behind the stuck one", || {
            session
                .live
                .try_lock()
                .ok()
                .is_some_and(|live| live.as_ref().is_some_and(|l| l.sender.capacity() == 0))
        });
    }

    /// `link_close` has taken the link out of the session, so only a reach beyond `live` finds it.
    fn wait_until_the_link_left_live(link: &OpenLink) {
        use tauri::Manager;
        let session = link.webview.state::<LinkSession>();
        wait_for_setup("the link leaving the session", || {
            session
                .live
                .try_lock()
                .ok()
                .is_some_and(|live| live.is_none())
        });
    }

    /// The pump has taken a call's send or a close off the queue and is inside it. With the
    /// phone's writes held, that call is stuck from here.
    fn wait_until_the_pump_is_writing(link: &OpenLink) {
        use tauri::Manager;
        let session = link.webview.state::<LinkSession>();
        let id = parse_minted_id(link.id.as_str().expect("setup: the link id is a string"))
            .expect("setup: the link id was minted");
        wait_for_setup("the pump inside a write", || {
            lock_cancels(&session.cancels)
                .get(&id)
                .is_some_and(|cancel| cancel.writing.load(Ordering::SeqCst))
        });
    }

    fn link_id_body(id: &Value) -> InvokeBody {
        InvokeBody::Json(json!({ "linkId": id }))
    }

    fn answer_within(
        answered: &mpsc::Receiver<Result<(), Value>>,
        what: &str,
    ) -> Result<(), Value> {
        answered
            .recv_timeout(FREED_WITHIN)
            .unwrap_or_else(|e| panic!("{what} did not return within {FREED_WITHIN:?}: {e}"))
    }

    /// Abandons `id` under the short bound.
    fn abandon(webview: &WebviewWindow<MockRuntime>, id: &Value) {
        let answered = off_thread(webview, "link_abandon", link_id_body(id));
        answer_within(&answered, "link_abandon").expect("link_abandon was refused");
    }

    /// What a call freed by a cancel answers. Distinct because every existing kind says something
    /// false here: `not-open` is what a dropped reply already gives, so a pump that merely stopped
    /// would pass as cancelled; `unreachable`, which a handshake timeout maps to, makes the
    /// webview blame the network; `cancelled` is the user walking away from a pairing.
    const ABANDONED: &str = "abandoned";

    fn assert_freed_by_cancel(answer: Result<(), Value>, what: &str) {
        let Err(failure) = answer else {
            panic!("{what} reported success, not freed as {ABANDONED}");
        };
        assert_eq!(
            failure["kind"],
            json!(ABANDONED),
            "{what} was not freed as {ABANDONED}: {failure}"
        );
        assert!(
            failure["message"]
                .as_str()
                .is_some_and(|words| !words.is_empty()),
            "{what} carried no words: {failure}"
        );
    }

    /// A link cut off by a cancel tells the webview so once, as a failure.
    fn assert_error_channel_end(frames: &mpsc::Receiver<InvokeResponseBody>) {
        let end = json_of(
            frames
                .recv_timeout(FREED_WITHIN)
                .expect("the cancelled link's channel got no end"),
        );
        assert_eq!(end["kind"], json!("error"), "{end}");
        assert!(
            end["message"]
                .as_str()
                .is_some_and(|words| !words.is_empty()),
            "{end}"
        );
    }

    /// The webview treats an end as the end, so a second one would land on whatever it did next.
    fn assert_no_further_channel_end(frames: &mpsc::Receiver<InvokeResponseBody>) {
        match frames.recv_timeout(QUIET_FOR) {
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                panic!("setup: the channel's test end is gone, so nothing can be seen on it")
            }
            Ok(extra) => panic!("a channel got a further end: {extra:?}"),
        }
    }

    /// A replaced idle link's pump takes its dropped sender and sends no end, or meets its cancel
    /// first and sends the cut-off's error end. Either way, never more than one.
    fn assert_no_end_or_one_error_end(frames: &mpsc::Receiver<InvokeResponseBody>) {
        match frames.recv_timeout(QUIET_FOR) {
            Err(mpsc::RecvTimeoutError::Timeout) => return,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                panic!("setup: the channel's test end is gone, so nothing can be seen on it")
            }
            Ok(end) => {
                let end = json_of(end);
                assert_eq!(
                    end,
                    json!({"kind": "error", "message": LinkCommandError::Abandoned.to_string()}),
                    "the replaced link's channel got an end other than its cut-off"
                );
            }
        }
        assert_no_further_channel_end(frames);
    }

    /// A link whose send cannot finish: the phone's writes are held and one send stops at its
    /// write. The test holds it there, so the send is stuck by setup, not by a wait running out.
    struct Wedge {
        writes: PhoneWrites,
        sends: mpsc::Receiver<Result<(), Value>>,
    }

    impl Wedge {
        fn stuck_send_answer(&self) -> Result<(), Value> {
            answer_within(&self.sends, "the stuck link_send")
        }
    }

    /// Holds the phone's writes, then sends one frame and returns once that send has tried to
    /// write. Nothing else writes on a fresh link, so the write the valve saw is this send's.
    fn wedge(link: &OpenLink) -> Wedge {
        let writes = link.end.link.phone_writes();
        writes.hold();
        let sends = send_off_thread(&link.webview, &link.id, b"stuck".to_vec());
        block_on(writes.entered());
        Wedge { writes, sends }
    }

    /// Everything the desktop could read off the socket, up to its end.
    struct Drained {
        frames: usize,
        sealed_close: Option<(u16, String)>,
    }

    /// Reads again and follows the socket to its end. A socket still up and silent fails by name.
    fn drain_to_end(end: &mut Admitted) -> Drained {
        end.link.read_again();
        let mut drained = Drained {
            frames: 0,
            sealed_close: None,
        };
        loop {
            match block_on(end.link.next_within(FREED_WITHIN)) {
                PhoneRecord::Inbound(Inbound::Frame(_)) => drained.frames += 1,
                PhoneRecord::Inbound(Inbound::Close { code, reason }) => {
                    drained.sealed_close = Some((code, reason));
                }
                PhoneRecord::Ended => return drained,
                PhoneRecord::Silent => panic!(
                    "the phone's socket was still up and silent after {FREED_WITHIN:?}, {} frames in",
                    drained.frames
                ),
            }
        }
    }

    /// What a cancel owes a wedged link's stuck send and its socket: the send freed as
    /// [`ABANDONED`], none of its frame on the socket, and no sealed CLOSE.
    fn assert_wedged_link_cut_off(link: &mut OpenLink, wedge: &Wedge) {
        assert_freed_by_cancel(wedge.stuck_send_answer(), "the stuck link_send");
        let drained = drain_to_end(&mut link.end);
        assert_eq!(
            drained.frames, 0,
            "the held send's frame reached the desktop"
        );
        assert_eq!(
            drained.sealed_close, None,
            "a sealed CLOSE left after the cancel"
        );
    }

    /// The stuck send is what holds the webview's queue, and every later command with it. It must
    /// come back as a failure, the frame queued behind it too, and the phone must be able to dial.
    /// A pump that stops without answering its queue fails here: that call would read `not-open`.
    #[test]
    fn link_abandon_frees_a_send_stuck_on_a_peer_that_stopped_reading() {
        let mut link = open_link();
        let wedge = wedge(&link);
        let queued = send_off_thread(&link.webview, &link.id, b"queued behind".to_vec());
        wait_until_a_send_is_queued(&link);

        abandon(&link.webview, &link.id);

        assert_wedged_link_cut_off(&mut link, &wedge);
        assert_freed_by_cancel(
            answer_within(&queued, "the queued link_send"),
            "the queued link_send",
        );
        assert_error_channel_end(&link.frames);
        assert_no_further_channel_end(&link.frames);
        let reopened = off_thread(&link.webview, "link_open", open_body());
        answer_within(&reopened, "link_open after the abandon")
            .expect("link_open after the abandon");
        let mut next = block_on(link.desktop.next_admitted());
        assert_eq!(next.mode, Mode::Resume);
        send_naming(&link.webview, &json!("1"), b"on the new link")
            .expect("a send on the new link");
        assert_eq!(
            block_on(next.link.next()),
            Some(Inbound::Frame(b"on the new link".to_vec()))
        );
    }

    /// `link_close` has already taken the link out of the session by the time it waits, so the
    /// abandon must reach a link the session no longer lists as live.
    #[test]
    fn link_abandon_frees_a_close_queued_behind_a_stuck_send() {
        let mut link = open_link();
        let wedge = wedge(&link);
        let closing = off_thread(&link.webview, "link_close", link_id_body(&link.id));
        wait_until_the_link_left_live(&link);
        assert!(
            matches!(closing.try_recv(), Err(mpsc::TryRecvError::Empty)),
            "wedge setup: link_close returned on a wedged link"
        );

        abandon(&link.webview, &link.id);

        assert_freed_by_cancel(
            answer_within(&closing, "the stuck link_close"),
            "the stuck link_close",
        );
        assert_wedged_link_cut_off(&mut link, &wedge);
    }

    /// The same stuck close with forget as the cancel. The link has left the session, so a forget
    /// that only ends what `live` holds finds nothing and leaves the socket to a desktop this
    /// phone no longer knows.
    #[test]
    fn link_forget_during_a_stuck_close_frees_it_and_ends_the_socket() {
        let mut link = open_link();
        let wedge = wedge(&link);
        let closing = off_thread(&link.webview, "link_close", link_id_body(&link.id));
        wait_until_the_link_left_live(&link);
        assert!(
            matches!(closing.try_recv(), Err(mpsc::TryRecvError::Empty)),
            "wedge setup: link_close returned on a wedged link"
        );

        let forgot = off_thread(&link.webview, "link_forget", InvokeBody::default());
        answer_within(&forgot, "link_forget").expect("link_forget");

        assert_freed_by_cancel(
            answer_within(&closing, "the stuck link_close"),
            "the stuck link_close",
        );
        assert_wedged_link_cut_off(&mut link, &wedge);
    }

    /// The sealed CLOSE has left and the pump waits for a closing handshake the silent peer never
    /// answers. Only the declared handshake bound ends that wait, and it is far longer than the
    /// bound on an abandon. The desktop reading that CLOSE before the abandon is what shows the
    /// pump had passed the write and this is the handshake wait, not a stall before it. A fix
    /// racing the token against the write alone leaves the handshake wait running.
    #[test]
    fn link_abandon_frees_a_close_waiting_on_a_silent_peer_in_its_closing_handshake() {
        let mut link = open_link();
        block_on(link.end.link.silent_after_close());
        let closing = off_thread(&link.webview, "link_close", link_id_body(&link.id));
        assert_eq!(
            block_on(link.end.link.next()),
            Some(Inbound::Close {
                code: PHONE_CLOSE_CODE,
                reason: String::new()
            }),
            "setup: the sealed CLOSE never reached the socket, so this was no handshake wait"
        );
        assert!(
            matches!(closing.try_recv(), Err(mpsc::TryRecvError::Empty)),
            "setup: link_close returned with its peer silent"
        );

        abandon(&link.webview, &link.id);

        assert_freed_by_cancel(
            answer_within(&closing, "the waiting link_close"),
            "the waiting link_close",
        );
        let drained = drain_to_end(&mut link.end);
        assert_eq!(
            drained.frames, 0,
            "setup: a frame left on a link that sent none"
        );
    }

    /// A pump stalled writing chaff: one small frame starts the tail and reaches the desktop, then
    /// the phone's writes are held and the next chaff record, written from the receive arm with no
    /// call in flight, stops at its write. No chaff at all fails as setup.
    fn chaff_stalled_link() -> OpenLink {
        chaff_stalled_link_on(stall_bounds())
    }

    fn chaff_stalled_link_on(bounds: LinkBounds) -> OpenLink {
        let link = open_link_on(bounds);
        send_naming(&link.webview, &link.id, b"one paced frame")
            .expect("setup: the frame that starts the chaff tail");
        let writes = link.end.link.phone_writes();
        writes.hold();
        block_on(writes.entered());
        link
    }

    /// No call is in flight here, so a token checked only when a command arrives is never seen and
    /// the pump stays stalled with its socket.
    #[test]
    fn link_abandon_frees_a_pump_stalled_writing_chaff() {
        let mut link = chaff_stalled_link();

        abandon(&link.webview, &link.id);

        assert_error_channel_end(&link.frames);
        let drained = drain_to_end(&mut link.end);
        assert_eq!(
            drained.frames, 1,
            "the one paced frame did not arrive alone"
        );
        assert_eq!(
            drained.sealed_close, None,
            "a sealed CLOSE left after abandon"
        );
    }

    /// The whole of a close gets this much in the forget tests, far under [`FREED_WITHIN`], so a
    /// pump that reached its bound is told from one with no bound.
    const CLOSE_BUDGET: Duration = Duration::from_secs(3);

    fn short_close_stall_bounds() -> LinkBounds {
        LinkBounds {
            handshake_timeout: CLOSE_BUDGET,
            ..stall_bounds()
        }
    }

    /// A chaff write sets no `writing` flag, so forget leaves this pump to its close, and only the
    /// close's own bound can end it. The pump giving up its token is the socket gone, since the
    /// close owns the client. The phone's writes stay held, so nothing but that bound can free the
    /// close. No sealed CLOSE on the socket shows the close did stall.
    #[test]
    fn link_forget_ends_the_socket_of_a_pump_stalled_writing_chaff() {
        use tauri::Manager;
        let mut link = chaff_stalled_link_on(short_close_stall_bounds());

        let forgot = off_thread(&link.webview, "link_forget", InvokeBody::default());
        answer_within(&forgot, "link_forget").expect("link_forget");

        let session = link.webview.state::<LinkSession>();
        let started = Instant::now();
        while session.pump_tokens() != 0 {
            assert!(
                started.elapsed() < FREED_WITHIN,
                "the forgotten link's pump still held its socket after {FREED_WITHIN:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let drained = drain_to_end(&mut link.end);
        assert_eq!(
            drained.frames, 1,
            "the one paced frame did not arrive alone"
        );
        assert_eq!(
            drained.sealed_close, None,
            "setup: the sealed CLOSE reached the socket, so the close never stalled"
        );
    }

    /// The same chaff and the same bound with the desktop reading: the pump is not cut off, so
    /// forgetting a link that can still take it says goodbye.
    #[test]
    fn link_forget_on_a_healthy_chaffing_link_still_seals_its_close() {
        let mut link = open_link_on(short_close_stall_bounds());
        send_naming(&link.webview, &link.id, b"one paced frame")
            .expect("setup: the frame that starts the chaff tail");

        let forgot = off_thread(&link.webview, "link_forget", InvokeBody::default());
        answer_within(&forgot, "link_forget").expect("link_forget");

        let drained = drain_to_end(&mut link.end);
        assert_eq!(
            drained.frames, 1,
            "the one paced frame did not arrive alone"
        );
        assert_eq!(
            drained.sealed_close,
            Some((PHONE_CLOSE_CODE, String::new())),
            "a healthy forget did not seal"
        );
    }

    /// The close stalls behind the chaff, before its sealed CLOSE reaches the socket. The phone's
    /// writes stay held, so only a cut-off ends this socket: a pump left finishing that close
    /// keeps it up, and the drain fails on that.
    #[test]
    fn link_abandon_frees_a_close_stuck_draining_into_a_full_socket() {
        let mut link = chaff_stalled_link();
        let closing = off_thread(&link.webview, "link_close", link_id_body(&link.id));
        wait_until_the_link_left_live(&link);
        wait_until_the_pump_is_writing(&link);

        abandon(&link.webview, &link.id);

        assert_freed_by_cancel(
            answer_within(&closing, "the draining link_close"),
            "the draining link_close",
        );
        let drained = drain_to_end(&mut link.end);
        assert_eq!(
            drained.frames, 1,
            "the one paced frame did not arrive alone"
        );
        assert_eq!(
            drained.sealed_close, None,
            "a sealed CLOSE left after abandon"
        );
    }

    /// A peer that takes the TCP connection and never answers the upgrade, pinned as the desktop,
    /// with a `link_open` waiting on it. Returning proves the dial reached this peer, past the
    /// point where it holds the session. The pin's declared bound keeps it waiting a whole
    /// [`wedge_bounds`] handshake, far past [`FREED_WITHIN`]. Keep the returned sockets alive.
    fn a_dial_held_by_a_silent_peer(
        link: &OpenLink,
    ) -> (mpsc::Receiver<Result<(), Value>>, TcpListener, TcpStream) {
        let silent = TcpListener::bind("127.0.0.1:0").expect("setup: a silent peer");
        silent
            .set_nonblocking(true)
            .expect("setup: a silent peer that can be polled");
        let mut pin = decode_pin(&link.store.get(PIN_ACCOUNT).expect("setup: the pin"))
            .expect("setup: the pin decodes");
        pin.addr = silent.local_addr().expect("setup: the silent peer's port");
        pin.also = Vec::new();
        link.store
            .write(
                PIN_ACCOUNT,
                &encode_pin(&pin).expect("setup: the pin encodes"),
                AccessPolicy::DeviceUnlocked,
            )
            .expect("setup: the pin rewritten");
        let dialling = off_thread(&link.webview, "link_open", open_body());
        let mut taken = None;
        wait_for_setup("the dial reaching the silent peer", || {
            match silent.accept() {
                Ok((socket, _)) => taken = Some(socket),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => panic!("setup: the silent peer failed: {e}"),
            }
            taken.is_some()
        });
        let socket = taken.expect("setup: the dial reached the silent peer");
        (dialling, silent, socket)
    }

    /// The webview abandons because the phone may be stuck, and a redial may be what it is stuck
    /// on: `link_open` holds the session lock across its whole dial, so an abandon that takes that
    /// lock waits out the handshake bound. The dial must still be out when the abandon returns,
    /// or the bound shows nothing, and an abandon naming the old link has no business ending it.
    #[test]
    fn link_abandon_during_an_in_flight_open_frees_the_older_link_without_waiting_for_the_dial() {
        let mut link = open_link();
        let wedge = wedge(&link);
        let (dialling, _silent, _socket) = a_dial_held_by_a_silent_peer(&link);

        abandon(&link.webview, &link.id);

        assert!(
            matches!(dialling.try_recv(), Err(mpsc::TryRecvError::Empty)),
            "the dial ended while the abandon ran, so the abandon did not wait on a dial in flight"
        );
        assert_wedged_link_cut_off(&mut link, &wedge);
    }

    /// `link_open` only drops the old sender, which a pump stuck in a write never looks at, so the
    /// link it replaced keeps its socket and its stuck send. The open that replaces it must free
    /// it, with no abandon. This reads the ruling as that open itself, not a later one.
    #[test]
    fn link_open_frees_the_link_it_supersedes_while_wedged() {
        let mut link = open_link();
        let wedge = wedge(&link);

        let reopened = off_thread(&link.webview, "link_open", open_body());
        answer_within(&reopened, "the superseding link_open").expect("the superseding link_open");
        let mut next = block_on(link.desktop.next_admitted());

        assert_wedged_link_cut_off(&mut link, &wedge);
        send_naming(&link.webview, &json!("1"), b"on the new link")
            .expect("a send on the new link");
        assert_eq!(
            block_on(next.link.next()),
            Some(Inbound::Frame(b"on the new link".to_vec()))
        );
    }

    /// The id, not the session's `live` slot, decides what an abandon reaches: this link has left
    /// `live`, and the one that has replaced it must survive. An abandon that ends whatever is
    /// live fails on the new link. Once `link_open` frees a wedged link itself, this cannot tell
    /// which of the two freed it. The stuck-close test holds abandon's own reach; the in-flight
    /// test proves only that abandon does not wait on `live`.
    #[test]
    fn link_abandon_reaches_a_link_superseded_while_wedged_and_leaves_its_replacement() {
        let mut link = open_link();
        let wedge = wedge(&link);
        let reopened = off_thread(&link.webview, "link_open", open_body());
        answer_within(&reopened, "the superseding link_open").expect("the superseding link_open");
        let mut next = block_on(link.desktop.next_admitted());

        abandon(&link.webview, &link.id);

        assert_wedged_link_cut_off(&mut link, &wedge);
        send_naming(&link.webview, &json!("1"), b"on the new link")
            .expect("a send on the new link");
        assert_eq!(
            block_on(next.link.next()),
            Some(Inbound::Frame(b"on the new link".to_vec()))
        );
    }

    /// Superseding is routine, and a healthy link it replaces still says goodbye. A fix that fires
    /// the token of every older link on `link_open`, without the exception, loses this CLOSE. More
    /// than one redial, so a link is also superseded after an older one has ended. Each ended pump
    /// must also give up its token, leaving only the live link's.
    #[test]
    fn a_healthy_superseded_link_keeps_its_sealed_close_across_repeated_redials() {
        use tauri::Manager;
        let mut link = open_link();
        for redial in 0..3 {
            invoke(&link.webview, "link_open", open_body()).expect("a redial");
            let next = ManuallyDrop::new(block_on(link.desktop.next_admitted()));
            let mut superseded = std::mem::replace(&mut link.end, next);

            let drained = drain_to_end(&mut superseded);

            assert_eq!(
                drained.sealed_close,
                Some((PHONE_CLOSE_CODE, String::new())),
                "redial {redial} cut off a healthy link without its sealed CLOSE"
            );
        }
        let session = link.webview.state::<LinkSession>();
        let started = Instant::now();
        while session.pump_tokens() != 1 {
            assert!(
                started.elapsed() < FREED_WITHIN,
                "{} pump tokens remain with one live link after {FREED_WITHIN:?}",
                session.pump_tokens()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Only records that reach the socket can be seen: the desktop reads again after the abandon,
    /// so a pump still trying to close flushes its CLOSE to where this finds it. A record sealed
    /// and dropped unflushed leaves no trace anyone can observe.
    #[test]
    fn link_abandon_writes_no_sealed_close_and_ends_the_socket() {
        let mut link = open_link();
        let wedge = wedge(&link);

        abandon(&link.webview, &link.id);

        assert_wedged_link_cut_off(&mut link, &wedge);
    }

    /// An idle pump sits in its receive arm, so this is the abandon racing that arm: the one a
    /// chaff write also runs in. The link ends like a wedged one: no sealed CLOSE, a typed end on
    /// the channel, and later sends told it is not open.
    #[test]
    fn link_abandon_on_an_idle_link_ends_it_without_a_sealed_close() {
        let mut link = open_link();

        abandon(&link.webview, &link.id);

        assert_error_channel_end(&link.frames);
        let drained = drain_to_end(&mut link.end);
        assert_eq!(
            drained.sealed_close, None,
            "a sealed CLOSE left after abandon"
        );
        assert_eq!(
            refusal(send_naming(&link.webview, &link.id, b"late")),
            json!({"kind": "not-open", "message": LinkCommandError::NotOpen.to_string()})
        );
    }

    /// Forgetting must not leave a socket to a desktop this phone no longer knows, held up by a
    /// send nobody can finish. The send must come back before the desktop reads again: reading is
    /// what would free it without any fix.
    #[test]
    fn link_forget_during_a_wedge_frees_the_send_and_ends_the_old_socket() {
        let mut link = open_link();
        let wedge = wedge(&link);

        let forgot = off_thread(&link.webview, "link_forget", InvokeBody::default());
        answer_within(&forgot, "link_forget").expect("link_forget");

        assert_wedged_link_cut_off(&mut link, &wedge);
        assert_error_channel_end(&link.frames);
        assert_no_further_channel_end(&link.frames);
    }

    /// The webview abandons on a timer, so its call can land after a redial. The id decides which
    /// link it ends, and one that was replaced ends nothing that is live. The replaced link's own
    /// channel may hear one error end or none: its pump takes either the dropped sender or the
    /// cancel first, and nothing orders the two.
    #[test]
    fn link_abandon_naming_a_replaced_link_leaves_the_live_link_usable() {
        let store = Arc::new(MemoryStore::default());
        let (_app, webview, frames) =
            link_app_on(store, shipped_lock(), &[STALE_CHANNEL_ID, CHANNEL_ID]);
        let [stale_frames, live_frames] =
            <[_; 2]>::try_from(frames).expect("setup: one receiver per channel");
        let mut desktop = owner_allows(block_on(InProcessDesktop::start(
            PATH,
            declared_bounds(),
            Some(PSK),
        )));
        let (stale, _stale_link, live, mut live_link) =
            superseded_and_live_on(&webview, &mut desktop, STALE_CHANNEL_ID, CHANNEL_ID);

        abandon(&webview, &stale);

        send_naming(&webview, &live, b"still live").expect("the live link was ended");
        assert_eq!(
            block_on(live_link.link.next()),
            Some(Inbound::Frame(b"still live".to_vec()))
        );
        assert_no_further_channel_end(&live_frames);
        assert_no_end_or_one_error_end(&stale_frames);
    }

    /// The order that left an end where the live link's channel was read: the replaced link is
    /// cut off by its abandon before its pump takes the dropped sender. Here the abandon lands
    /// first by the order of the calls, so its error end is certain, and it must reach the
    /// replaced link's channel only.
    #[test]
    fn a_cut_off_links_error_end_reaches_only_its_own_channel_not_the_link_that_replaces_it() {
        let store = Arc::new(MemoryStore::default());
        let (_app, webview, frames) =
            link_app_on(store, shipped_lock(), &[STALE_CHANNEL_ID, CHANNEL_ID]);
        let [stale_frames, live_frames] =
            <[_; 2]>::try_from(frames).expect("setup: one receiver per channel");
        let mut desktop = owner_allows(block_on(InProcessDesktop::start(
            PATH,
            declared_bounds(),
            Some(PSK),
        )));
        pair(&webview, &desktop);
        block_on(desktop.next_admitted());
        invoke(&webview, "phone_unlock", InvokeBody::default()).expect("unlock");
        let stale = json_of(
            invoke(&webview, "link_open", open_body_on(STALE_CHANNEL_ID)).expect("first open"),
        );
        let _stale_link = block_on(desktop.next_admitted());

        abandon(&webview, &stale["link_id"]);
        let live =
            json_of(invoke(&webview, "link_open", open_body_on(CHANNEL_ID)).expect("second open"));
        let mut live_link = block_on(desktop.next_admitted());

        send_naming(&webview, &live["link_id"], b"still live").expect("the live link was ended");
        assert_eq!(
            block_on(live_link.link.next()),
            Some(Inbound::Frame(b"still live".to_vec()))
        );
        assert_no_further_channel_end(&live_frames);
        assert_error_channel_end(&stale_frames);
        assert_no_further_channel_end(&stale_frames);
    }

    /// Abandon is a cleanup that can lose a race with the link ending, so with nothing to end it
    /// has nothing to report. The first case is also a locked phone: abandon has no lock check,
    /// because a lock must never keep a link from ending.
    #[test]
    fn link_abandon_naming_no_live_link_is_harmless() {
        let (_app, fresh, _frames) = link_app(Arc::new(MemoryStore::default()), shipped_lock());
        abandon(&fresh, &json!("0"));

        let mut link = open_link();
        abandon(&link.webview, &json!("999"));
        send_naming(&link.webview, &link.id, b"still live").expect("the live link was ended");
        assert_eq!(
            block_on(link.end.link.next()),
            Some(Inbound::Frame(b"still live".to_vec()))
        );

        abandon(&link.webview, &link.id);
        assert_error_channel_end(&link.frames);
        abandon(&link.webview, &link.id);
        assert_no_further_channel_end(&link.frames);
    }

    /// The webview abandons on a timer, so its call can land after the desktop already ended the
    /// link. The channel has had its end, and a fix that writes one on every abandon sends another.
    #[test]
    fn a_late_abandon_after_the_link_ended_itself_sends_no_second_channel_end() {
        let link = open_link();
        link.end.link.close(CLOSE_CODE, CLOSE_REASON);
        let end = link
            .frames
            .recv_timeout(FREED_WITHIN)
            .expect("the desktop's close on the channel");
        assert_eq!(
            json_of(end),
            json!({"kind": "close", "code": CLOSE_CODE, "reason": CLOSE_REASON})
        );

        abandon(&link.webview, &link.id);
        abandon(&link.webview, &link.id);

        assert_no_further_channel_end(&link.frames);
    }

    /// The other side of every wedge test: with the phone's writes open, the same send returns,
    /// the close completes and the CLOSE is sealed, and the observer that finds no CLOSE after an
    /// abandon finds this one.
    #[test]
    fn a_healthy_send_and_close_complete_and_the_close_seals_with_no_abandon() {
        let mut link = open_link();
        let sent = send_off_thread(&link.webview, &link.id, b"stuck".to_vec());
        answer_within(&sent, "a healthy link_send").expect("a healthy send failed");

        let closing = off_thread(&link.webview, "link_close", link_id_body(&link.id));
        answer_within(&closing, "a healthy link_close").expect("a healthy link_close");

        let drained = drain_to_end(&mut link.end);
        assert_eq!(drained.frames, 1);
        assert_eq!(
            drained.sealed_close,
            Some((PHONE_CLOSE_CODE, String::new())),
            "a healthy close did not seal"
        );
    }

    /// A wedge is the held writes and nothing else: released with no abandon, the stuck send
    /// finishes, its frame arrives, and the close seals. So a stuck send in the tests above is the
    /// valve, not something else the harness did.
    #[test]
    fn a_wedged_send_finishes_once_its_writes_are_released_and_the_close_still_seals() {
        let mut link = open_link();
        let wedge = wedge(&link);

        wedge.writes.release();

        wedge
            .stuck_send_answer()
            .expect("the send failed once its writes were released");
        let closing = off_thread(&link.webview, "link_close", link_id_body(&link.id));
        answer_within(&closing, "link_close").expect("link_close");
        let drained = drain_to_end(&mut link.end);
        assert_eq!(drained.frames, 1, "the released frame went missing");
        assert_eq!(
            drained.sealed_close,
            Some((PHONE_CLOSE_CODE, String::new())),
            "the close did not seal"
        );
    }

    /// The webview keeps redialling a desktop it cannot reach and stops for one that answered
    /// no, so the two must arrive as different kinds, the refusal carrying the desktop's code.
    #[test]
    fn a_refused_resume_and_an_unreachable_desktop_fail_with_different_kinds() {
        let store = Arc::new(MemoryStore::default());
        let (_app, webview, _frames) = link_app(store.clone(), shipped_lock());
        let mut desktop = owner_allows(block_on(InProcessDesktop::start(
            PATH,
            declared_bounds(),
            Some(PSK),
        )));
        pair(&webview, &desktop);
        block_on(desktop.next_admitted());
        invoke(&webview, "phone_unlock", InvokeBody::default()).expect("unlock");

        desktop.state().refuse_admission = true;
        let refused = refusal(invoke(&webview, "link_open", open_body()));
        assert_eq!(
            (&refused["kind"], &refused["code"], &refused["reason"]),
            (
                &json!("refused"),
                &json!(hylla_remote_link::test_responder::REJECT_CODE),
                &json!(hylla_remote_link::test_responder::REJECT_REASON),
            ),
            "{refused}"
        );

        // Nothing listens on a port just released, so the dial never reaches a desktop.
        let closed = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .expect("a free port");
        let mut pin = decode_pin(&store.get(PIN_ACCOUNT).expect("pin")).expect("pin decodes");
        pin.addr = closed;
        store
            .write(
                PIN_ACCOUNT,
                &encode_pin(&pin).expect("pin encodes"),
                AccessPolicy::DeviceUnlocked,
            )
            .expect("pin rewritten");
        let unreachable = refusal(invoke(&webview, "link_open", open_body()));
        assert_eq!(unreachable["kind"], json!("unreachable"), "{unreachable}");
        assert!(
            unreachable.get("code").is_none(),
            "an unreached desktop carried a close code: {unreachable}"
        );
    }

    /// `unreachable` is the one kind the webview keeps dialling, so a failure this phone caused
    /// and a failure nobody can place must not wear it: both would spend the whole declared
    /// budget and then blame a network the phone may never have touched. `WebSocket` is absent
    /// only because tungstenite is not a dependency here; a real dial at a dead port covers it in
    /// `a_refused_resume_and_an_unreachable_desktop_fail_with_different_kinds`.
    #[test]
    fn every_client_failure_is_placed_by_the_cause_this_side_can_name() {
        let cases = [
            (
                ClientError::Rejected {
                    code: 4000,
                    reason: "rejected".into(),
                },
                "refused",
            ),
            (
                ClientError::HandshakeTimeout(Duration::from_millis(1)),
                "unreachable",
            ),
            (ClientError::Disconnected, "unreachable"),
            (ClientError::BadPath("ws".into()), "phone-fault"),
            (
                ClientError::Pacing(PacingError::NoRandomness),
                "phone-fault",
            ),
            (ClientError::Handshake(LinkError::Truncated), "unknown"),
            (ClientError::Record(RecordError::Dead), "unknown"),
            // The same record failure reaching here through the pacer instead of around it: the
            // route it took is not evidence about which side broke.
            (
                ClientError::Pacing(PacingError::Record(RecordError::Dead)),
                "unknown",
            ),
            (ClientError::UnexpectedText, "unknown"),
            (ClientError::UnsealedClose { code: 1006 }, "unknown"),
        ];
        for (failure, expected) in cases {
            let named = failure.to_string();
            assert_eq!(
                LinkCommandError::Client(failure).kind(),
                expected,
                "{named}"
            );
        }
    }

    /// An endpoint this phone asked for wrongly never reaches a socket, so reporting it as a
    /// desktop it could not reach would retry what no retry changes.
    #[test]
    fn an_endpoint_this_phone_asked_for_wrongly_is_not_reported_as_unreachable() {
        let store = Arc::new(MemoryStore::default());
        let (_app, webview, _frames) = link_app(store, shipped_lock());
        let mut desktop = owner_allows(block_on(InProcessDesktop::start(
            PATH,
            declared_bounds(),
            Some(PSK),
        )));
        pair(&webview, &desktop);
        block_on(desktop.next_admitted());
        invoke(&webview, "phone_unlock", InvokeBody::default()).expect("unlock");

        let failed = refusal(invoke(
            &webview,
            "link_open",
            InvokeBody::Json(json!({"channel": format!("__CHANNEL__:{CHANNEL_ID}"), "path": "ws"})),
        ));

        assert_eq!(failed["kind"], json!("phone-fault"), "{failed}");
        // Control: the same dial on the declared endpoint is admitted.
        invoke(&webview, "link_open", open_body()).expect("link_open on the declared path");
        assert_eq!(block_on(desktop.next_admitted()).mode, Mode::Resume);
    }

    /// A desktop that re-keyed cannot read a hello sealed to the key this phone pinned, so it
    /// answers with the uniform refusal. The webview redials both kinds within the declared
    /// budget, but only a run refused on every dial stops as `refused`, which no foreground or
    /// network hint redials. Calling this the network would stop as "can't reach" instead and
    /// redial on every hint against a desktop that can never admit this pin.
    #[test]
    fn a_desktop_that_rekeyed_is_refused_rather_than_reported_unreachable() {
        let store = Arc::new(MemoryStore::default());
        let (_app, webview, _frames) = link_app(store.clone(), shipped_lock());
        let mut desktop = owner_allows(block_on(InProcessDesktop::start(
            PATH,
            declared_bounds(),
            Some(PSK),
        )));
        pair(&webview, &desktop);
        block_on(desktop.next_admitted());
        invoke(&webview, "phone_unlock", InvokeBody::default()).expect("unlock");
        // Control: the pin as written resumes against this desktop.
        invoke(&webview, "link_open", open_body()).expect("link_open on the pinned key");
        assert_eq!(block_on(desktop.next_admitted()).mode, Mode::Resume);

        // The address still answers; the key behind it is no longer the one this phone pinned.
        let rekeyed = StaticKeypair::generate().expect("a second desktop key");
        let mut pin = decode_pin(&store.get(PIN_ACCOUNT).expect("pin")).expect("pin decodes");
        pin.public = *rekeyed.public();
        store
            .write(
                PIN_ACCOUNT,
                &encode_pin(&pin).expect("pin encodes"),
                AccessPolicy::DeviceUnlocked,
            )
            .expect("pin rewritten");

        let failed = refusal(invoke(&webview, "link_open", open_body()));
        assert_eq!(failed["kind"], json!("refused"), "{failed}");
        assert!(
            block_on(desktop.admitted_within(Duration::from_millis(200))).is_none(),
            "the stale pin was admitted"
        );
    }

    const PATH: &str = "/ws";
    /// Values no phone would pick on its own: a pass proves they came from the desktop.
    fn declared_bounds() -> LinkBounds {
        let buckets = RecordBuckets::new(vec![53, 999, 30_011]).expect("buckets");
        LinkBounds {
            max_frame: 2 * 1024 * 1024 + 3,
            handshake_timeout: Duration::from_millis(3217),
            keystrokes: KeystrokePolicy::from_millis(3, 13, 31, 999, &buckets).expect("pacing"),
            buckets,
        }
    }
    const PSK: [u8; PSK_LEN] = [0x42; PSK_LEN];

    /// A desktop whose owner allows every phone that scans its code.
    fn owner_allows(desktop: InProcessDesktop) -> InProcessDesktop {
        desktop.state().pair_answer = Some((PAIRING_APPROVED.0, PAIRING_APPROVED.1.to_owned()));
        desktop
    }
    const CHANNEL_ID: u32 = 7;
    /// Where a test that holds two links at once opens the one it replaces, so each link's channel
    /// is heard alone.
    const STALE_CHANNEL_ID: u32 = 8;
    /// Where `link_pair` sends the match code.
    const CODE_CHANNEL_ID: u32 = 9;

    fn pair_body(link: &str) -> InvokeBody {
        InvokeBody::Json(json!({
            "link": link,
            "label": "test phone",
            "path": PATH,
            "onCode": format!("__CHANNEL__:{CODE_CHANNEL_ID}"),
        }))
    }
    const WAIT: Duration = Duration::from_secs(5);
    const CLOSE_CODE: u16 = 4100;
    const CLOSE_REASON: &str = "desktop ended the session";

    fn invoke(
        webview: &WebviewWindow<MockRuntime>,
        cmd: &str,
        body: InvokeBody,
    ) -> Result<InvokeResponseBody, Value> {
        invoke_with_headers(webview, cmd, body, Default::default())
    }

    fn link_id_headers(link_id: &Value) -> tauri::http::HeaderMap {
        let mut headers = tauri::http::HeaderMap::new();
        headers.insert(
            LINK_ID_HEADER,
            tauri::http::HeaderValue::from_str(link_id.as_str().expect("a link id string"))
                .expect("a link id fits a header"),
        );
        headers
    }

    fn send_naming(
        webview: &WebviewWindow<MockRuntime>,
        link_id: &Value,
        frame: &[u8],
    ) -> Result<InvokeResponseBody, Value> {
        invoke_with_headers(
            webview,
            "link_send",
            InvokeBody::Raw(frame.to_vec()),
            link_id_headers(link_id),
        )
    }

    /// Longer than any command here takes when it works, even under load, since a command that
    /// outlasts it fails its test. A test expecting a command to stay out uses [`off_thread`].
    const COMMAND_BOUND: Duration = Duration::from_secs(60);

    /// `get_ipc_response` waits with no bound, and a command that panics may never answer it, so
    /// every call a test makes in line goes through here and fails instead of hanging the run.
    fn invoke_with_headers(
        webview: &WebviewWindow<MockRuntime>,
        cmd: &str,
        body: InvokeBody,
        headers: tauri::http::HeaderMap,
    ) -> Result<InvokeResponseBody, Value> {
        let (on_thread, named) = (webview.clone(), cmd.to_owned());
        let (answer, answered) = mpsc::channel();
        std::thread::spawn(move || {
            // The test may already have failed and stopped listening.
            let _ = answer.send(ipc_call(&on_thread, &named, body, headers));
        });
        answered
            .recv_timeout(COMMAND_BOUND)
            .unwrap_or_else(|e| panic!("{cmd} did not answer within {COMMAND_BOUND:?}: {e}"))
    }

    /// The bare call, with no bound: only for a thread of its own.
    fn ipc_call(
        webview: &WebviewWindow<MockRuntime>,
        cmd: &str,
        body: InvokeBody,
        headers: tauri::http::HeaderMap,
    ) -> Result<InvokeResponseBody, Value> {
        get_ipc_response(
            webview,
            InvokeRequest {
                cmd: cmd.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                // The app's own origin: the phone shell ships no ACL manifest, so only a local
                // origin reaches app commands.
                url: "tauri://localhost".parse().expect("url"),
                body,
                headers,
                invoke_key: INVOKE_KEY.to_string(),
            },
        )
    }

    fn json_of(body: InvokeResponseBody) -> Value {
        body.deserialize().expect("json response")
    }

    #[test]
    fn a_pair_the_desktop_refuses_after_confirm_stores_no_pin() {
        let store = Arc::new(MemoryStore::default());
        let app = mock_builder()
            .manage(Secrets::new(store.clone()))
            .manage(shipped_lock())
            .manage(LinkSession::default())
            .invoke_handler(tauri::generate_handler![link_pair, link_status])
            .build(mock_context(noop_assets()))
            .expect("mock app");
        let webview = WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("webview");
        let desktop = owner_allows(block_on(InProcessDesktop::start(
            PATH,
            declared_bounds(),
            Some(PSK),
        )));
        desktop.state().refuse_admission = true;
        let link = desktop.link(*desktop.public(), PSK).to_link_string();

        let refused = invoke(&webview, "link_pair", pair_body(&link));

        assert!(refused.is_err(), "the refused pair reported success");
        assert_eq!(store.get(PIN_ACCOUNT), None, "a refused pair stored a pin");
        let status = invoke(&webview, "link_status", InvokeBody::default()).expect("status");
        assert_eq!(json_of(status), Value::Null);

        // Control: once the desktop admits, the same link pins it.
        desktop.state().refuse_admission = false;
        invoke(&webview, "link_pair", pair_body(&link)).expect("admitted pair");
        assert!(store.get(PIN_ACCOUNT).is_some());
    }

    /// Scanning the code is not pairing: only the owner's Allow on the desktop pins it, and a
    /// Deny reaches the webview as a refusal carrying the desktop's own code. While it waits, the
    /// webview is handed the match code the desktop derives from the same handshake.
    #[test]
    fn only_the_owners_allow_pins_the_desktop_and_a_deny_says_so() {
        let store = Arc::new(MemoryStore::default());
        let (to_webview, codes) = mpsc::channel::<String>();
        let app = mock_builder()
            .manage(Secrets::new(store.clone()))
            .manage(shipped_lock())
            .manage(LinkSession::default())
            .channel_interceptor(move |_, callback, _, body| {
                if callback.0 != CODE_CHANNEL_ID {
                    return false;
                }
                let code: String = body.clone().deserialize().expect("a code");
                to_webview.send(code).expect("test alive");
                true
            })
            .invoke_handler(tauri::generate_handler![link_pair])
            .build(mock_context(noop_assets()))
            .expect("mock app");
        let webview = WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("webview");
        let mut desktop = block_on(InProcessDesktop::start(PATH, declared_bounds(), Some(PSK)));
        desktop.state().pair_answer = Some((PAIRING_DECLINED.0, PAIRING_DECLINED.1.to_owned()));
        let link = desktop.link(*desktop.public(), PSK).to_link_string();
        let desktop_code =
            |admitted: Admitted| match_code(&admitted.handshake_hash).expect("a code");

        let declined = refusal(invoke(&webview, "link_pair", pair_body(&link)));
        let denied_codes = (
            codes
                .recv_timeout(WAIT)
                .expect("the code reached the webview"),
            desktop_code(block_on(desktop.next_admitted())),
        );
        let pinned_after_deny = store.get(PIN_ACCOUNT).is_some();
        desktop.state().offer = Some(PSK);
        desktop.state().pair_answer = Some((PAIRING_APPROVED.0, PAIRING_APPROVED.1.to_owned()));
        let allowed = invoke(&webview, "link_pair", pair_body(&link)).is_ok();
        let allowed_code = codes
            .recv_timeout(WAIT)
            .expect("the code reached the webview");

        assert_eq!(
            (
                (&declined["kind"], &declined["code"], &declined["reason"]),
                denied_codes.0 == denied_codes.1,
                denied_codes.0 != allowed_code,
                pinned_after_deny,
                allowed,
                store.get(PIN_ACCOUNT).is_some(),
            ),
            (
                (
                    &json!("refused"),
                    &json!(PAIRING_DECLINED.0),
                    &json!(PAIRING_DECLINED.1)
                ),
                true,
                true,
                false,
                true,
                true,
            )
        );
    }

    #[test]
    fn a_link_without_the_desktops_handshake_timeout_is_refused_before_any_connection() {
        let store = Arc::new(MemoryStore::default());
        let app = mock_builder()
            .manage(Secrets::new(store.clone()))
            .manage(shipped_lock())
            .manage(LinkSession::default())
            .invoke_handler(tauri::generate_handler![link_pair])
            .build(mock_context(noop_assets()))
            .expect("mock app");
        let webview = WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("webview");
        let mut desktop = owner_allows(block_on(InProcessDesktop::start(
            PATH,
            declared_bounds(),
            Some(PSK),
        )));
        let whole = desktop.link(*desktop.public(), PSK).to_link_string();
        let (without_h, _) = whole.rsplit_once("&h=").expect("the link carries h");

        let refused = invoke(&webview, "link_pair", pair_body(without_h))
            .expect_err("a link without h is refused");

        assert_eq!(
            refused,
            json!({
                "kind": "bad-link",
                "message": "That is not a valid Hylla pairing code.",
            })
        );
        assert_eq!(store.get(PIN_ACCOUNT), None);
        assert_eq!(
            desktop.state().offer,
            Some(PSK),
            "the refused link consumed the offer"
        );
        // Control: the whole link pairs.
        invoke(&webview, "link_pair", pair_body(&whole)).expect("whole link pairs");
        assert_eq!(block_on(desktop.next_admitted()).mode, Mode::Pair);
    }

    #[test]
    fn link_open_streams_desktop_frames_to_the_channel_and_link_send_reaches_the_desktop() {
        let store = Arc::new(MemoryStore::default());
        let (to_webview, from_link) = mpsc::channel::<InvokeResponseBody>();
        let app = mock_builder()
            .manage(Secrets::new(store.clone()))
            .manage(shipped_lock())
            .manage(LinkSession::default())
            // Stands in for the webview end of the channel: what reaches it is exactly what
            // JavaScript would receive.
            .channel_interceptor(move |_, callback, _, body| {
                if callback.0 != CHANNEL_ID {
                    return false;
                }
                to_webview.send(body.clone()).expect("test alive");
                true
            })
            .invoke_handler(tauri::generate_handler![
                link_pair,
                link_open,
                link_send,
                link_close,
                link_forget,
                link_status,
                phone_lock::phone_unlock
            ])
            .build(mock_context(noop_assets()))
            .expect("mock app");
        let webview = WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("webview");
        let mut desktop = owner_allows(block_on(InProcessDesktop::start(
            PATH,
            declared_bounds(),
            Some(PSK),
        )));
        let expected = json!({
            "host": desktop.addr().to_string(),
            "fingerprint": fingerprint(desktop.public()).expect("fingerprint"),
        });

        // PAIR pins the desktop and reports it by host and fingerprint.
        let link = desktop.link(*desktop.public(), PSK).to_link_string();
        let paired = invoke(&webview, "link_pair", pair_body(&link)).expect("link_pair");
        assert_eq!(json_of(paired), expected);
        let device = link_identity::decode(&store.get(link_identity::ACCOUNT).expect("device key"))
            .expect("device key decodes");
        let enrolled = block_on(desktop.next_admitted());
        assert_eq!(
            (enrolled.mode, enrolled.label.as_deref()),
            (Mode::Pair, Some("test phone"))
        );
        assert_eq!(&enrolled.phone, device.public());
        let status = invoke(&webview, "link_status", InvokeBody::default()).expect("status");
        assert_eq!(json_of(status), expected);
        // The pin holds the handshake bound the desktop declared, not one the phone chose.
        let pin = decode_pin(&store.get(PIN_ACCOUNT).expect("pin")).expect("pin decodes");
        assert_eq!(pin.handshake_timeout, declared_bounds().handshake_timeout);

        // RESUME against the pin; the desktop's frame arrives on the channel as raw bytes.
        invoke(&webview, "phone_unlock", InvokeBody::default()).expect("phone_unlock");
        let opened = json_of(
            invoke(
                &webview,
                "link_open",
                InvokeBody::Json(
                    json!({"channel": format!("__CHANNEL__:{CHANNEL_ID}"), "path": PATH}),
                ),
            )
            .expect("link_open"),
        );
        let mut live = block_on(desktop.next_admitted());
        assert_eq!(live.mode, Mode::Resume);
        assert_eq!(&live.phone, device.public());
        live.link.send(b"desktop frame");
        match from_link
            .recv_timeout(WAIT)
            .expect("desktop frame on the channel")
        {
            InvokeResponseBody::Raw(bytes) => assert_eq!(bytes, b"desktop frame"),
            other => panic!("expected raw frame bytes, got {other:?}"),
        }

        // A raw request body reaches the desktop as one app frame.
        send_naming(&webview, &opened["link_id"], b"phone frame").expect("link_send");
        assert_eq!(
            block_on(live.link.next()),
            Some(Inbound::Frame(b"phone frame".to_vec()))
        );

        // A sealed CLOSE ends the stream with a typed message carrying its code and reason.
        live.link.close(CLOSE_CODE, CLOSE_REASON);
        let end = from_link.recv_timeout(WAIT).expect("close on the channel");
        assert_eq!(
            json_of(end),
            json!({"kind": "close", "code": CLOSE_CODE, "reason": CLOSE_REASON})
        );
        assert!(send_naming(&webview, &opened["link_id"], b"late").is_err());
    }

    /// Reads the length `serialize_struct` declares and the fields actually emitted. serde_json
    /// discards the length, so no JSON assertion can see the two disagree.
    mod counted {
        use serde::ser::{Impossible, SerializeStruct, Serializer};
        use serde::Serialize;

        #[derive(Debug)]
        pub struct Unused;

        impl std::fmt::Display for Unused {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("this serializer only reads structs")
            }
        }

        impl std::error::Error for Unused {}
        impl serde::ser::Error for Unused {
            fn custom<T: std::fmt::Display>(_: T) -> Self {
                Self
            }
        }

        pub struct Counts {
            pub declared: usize,
            pub emitted: usize,
        }

        pub struct Reader;

        pub struct Fields(Counts);

        impl SerializeStruct for Fields {
            type Ok = Counts;
            type Error = Unused;

            fn serialize_field<T: ?Sized + Serialize>(
                &mut self,
                _: &'static str,
                _: &T,
            ) -> Result<(), Unused> {
                self.0.emitted += 1;
                Ok(())
            }

            fn end(self) -> Result<Counts, Unused> {
                Ok(self.0)
            }
        }

        macro_rules! refuse {
            ($($m:ident($($a:ty),*);)*) => { $(
                fn $m(self $(, _: $a)*) -> Result<Counts, Unused> { Err(Unused) }
            )* };
        }

        impl Serializer for Reader {
            type Ok = Counts;
            type Error = Unused;
            type SerializeSeq = Impossible<Counts, Unused>;
            type SerializeTuple = Impossible<Counts, Unused>;
            type SerializeTupleStruct = Impossible<Counts, Unused>;
            type SerializeTupleVariant = Impossible<Counts, Unused>;
            type SerializeMap = Impossible<Counts, Unused>;
            type SerializeStruct = Fields;
            type SerializeStructVariant = Impossible<Counts, Unused>;

            fn serialize_struct(self, _: &'static str, len: usize) -> Result<Fields, Unused> {
                Ok(Fields(Counts {
                    declared: len,
                    emitted: 0,
                }))
            }

            refuse! {
                serialize_bool(bool);
                serialize_i8(i8);
                serialize_i16(i16);
                serialize_i32(i32);
                serialize_i64(i64);
                serialize_u8(u8);
                serialize_u16(u16);
                serialize_u32(u32);
                serialize_u64(u64);
                serialize_f32(f32);
                serialize_f64(f64);
                serialize_char(char);
                serialize_str(&str);
                serialize_bytes(&[u8]);
                serialize_none();
                serialize_unit();
                serialize_unit_struct(&'static str);
                serialize_unit_variant(&'static str, u32, &'static str);
            }

            fn serialize_some<T: ?Sized + Serialize>(self, _: &T) -> Result<Counts, Unused> {
                Err(Unused)
            }

            fn serialize_newtype_struct<T: ?Sized + Serialize>(
                self,
                _: &'static str,
                _: &T,
            ) -> Result<Counts, Unused> {
                Err(Unused)
            }

            fn serialize_newtype_variant<T: ?Sized + Serialize>(
                self,
                _: &'static str,
                _: u32,
                _: &'static str,
                _: &T,
            ) -> Result<Counts, Unused> {
                Err(Unused)
            }

            fn serialize_seq(self, _: Option<usize>) -> Result<Self::SerializeSeq, Unused> {
                Err(Unused)
            }

            fn serialize_tuple(self, _: usize) -> Result<Self::SerializeTuple, Unused> {
                Err(Unused)
            }

            fn serialize_tuple_struct(
                self,
                _: &'static str,
                _: usize,
            ) -> Result<Self::SerializeTupleStruct, Unused> {
                Err(Unused)
            }

            fn serialize_tuple_variant(
                self,
                _: &'static str,
                _: u32,
                _: &'static str,
                _: usize,
            ) -> Result<Self::SerializeTupleVariant, Unused> {
                Err(Unused)
            }

            fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap, Unused> {
                Err(Unused)
            }

            fn serialize_struct_variant(
                self,
                _: &'static str,
                _: u32,
                _: &'static str,
                _: usize,
            ) -> Result<Self::SerializeStructVariant, Unused> {
                Err(Unused)
            }
        }
    }

    fn unreached(addr: &str, kind: std::io::ErrorKind) -> hylla_remote_link::client::Unreached {
        hylla_remote_link::client::Unreached {
            addr: addr.parse().expect("socket address"),
            error: kind.into(),
        }
    }

    /// iOS answers a LAN dial it will not allow with "No route to host", the same words a
    /// wrong Wi-Fi gets. Only a LAN address earns the Local Network hint: a tailnet address
    /// rides the VPN, which the setting never governs.
    #[test]
    fn no_route_to_a_lan_address_carries_the_local_network_hint_and_nothing_else_does() {
        use std::io::ErrorKind::{ConnectionRefused, HostUnreachable};
        let hint = |tried: Vec<hylla_remote_link::client::Unreached>| {
            let e = LinkCommandError::Client(ClientError::Unreachable(tried));
            let json = serde_json::to_value(&e).expect("serializes");
            (json["kind"].clone(), json.get("hint").cloned())
        };
        let local = Some(json!("local-network"));
        assert_eq!(
            [
                hint(vec![unreached("192.168.1.81:4960", HostUnreachable)]),
                hint(vec![
                    unreached("10.0.0.2:4960", HostUnreachable),
                    unreached("100.109.253.88:4960", std::io::ErrorKind::TimedOut),
                ]),
                hint(vec![unreached("169.254.3.4:4960", HostUnreachable)]),
                hint(vec![unreached("[fe80::1]:4960", HostUnreachable)]),
                hint(vec![unreached("192.168.1.81:4960", ConnectionRefused)]),
                hint(vec![unreached("100.109.253.88:4960", HostUnreachable)]),
                hint(vec![unreached("[fd7a:115c:a1e0::1]:4960", HostUnreachable)]),
            ],
            [
                (json!("unreachable"), local.clone()),
                (json!("unreachable"), local.clone()),
                (json!("unreachable"), local.clone()),
                (json!("unreachable"), local),
                (json!("unreachable"), None),
                (json!("unreachable"), None),
                (json!("unreachable"), None),
            ]
        );
    }

    /// Every address the link listed survives the Keychain, and a pin written before further
    /// addresses existed still reads.
    #[test]
    fn a_pin_keeps_every_address_and_a_single_address_pin_still_reads() {
        let pin = PinnedDesktop {
            addr: "192.168.1.81:4960".parse().expect("addr"),
            also: vec![
                "100.109.253.88:4960".parse().expect("addr"),
                "[fd7a:115c:a1e0::1]:4960".parse().expect("addr"),
            ],
            public: [7; KEY_LEN],
            handshake_timeout: Duration::from_millis(5000),
        };
        let mut single = [7u8; KEY_LEN].to_vec();
        single.extend_from_slice(&5000u64.to_be_bytes());
        single.extend_from_slice(b"192.168.1.81:4960");

        assert_eq!(
            (
                decode_pin(&encode_pin(&pin).expect("encodes")).expect("decodes"),
                decode_pin(&single).expect("decodes").also,
            ),
            (pin, Vec::new())
        );
    }

    /// The link dot names the network by the address the link reached.
    #[test]
    fn each_address_is_named_by_the_network_its_range_is() {
        let route = |a: &str| route_of(a.parse().expect("socket address"));
        assert_eq!(
            [
                "192.168.1.20:4960",
                "10.0.0.7:4960",
                "172.16.4.4:4960",
                "169.254.3.4:4960",
                "[fe80::1]:4960",
                "100.64.0.1:4960",
                "100.127.255.254:4960",
                "[fd7a:115c:a1e0::1]:4960",
                "127.0.0.1:4960",
                "8.8.8.8:4960",
                "100.128.0.1:4960",
            ]
            .map(route),
            [
                "lan",
                "lan",
                "lan",
                "lan",
                "lan",
                "tailscale",
                "tailscale",
                "tailscale",
                "other",
                "other",
                "other",
            ]
        );
    }

    fn repin_app(
        store: Arc<MemoryStore>,
        lock: PhoneLock,
    ) -> (tauri::App<MockRuntime>, WebviewWindow<MockRuntime>) {
        let app = mock_builder()
            .manage(Secrets::new(store))
            .manage(lock)
            .manage(LinkSession::default())
            .invoke_handler(tauri::generate_handler![
                link_pair,
                link_repin,
                link_path,
                link_open,
                phone_lock::phone_unlock
            ])
            .build(mock_context(noop_assets()))
            .expect("mock app");
        let webview = WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("webview");
        (app, webview)
    }

    fn repin_body(addrs: &[&str]) -> InvokeBody {
        InvokeBody::Json(json!({ "addrs": addrs }))
    }

    /// The desktop's own listing replaces where the phone dials, preferred first, and keeps the
    /// key and the handshake bound pinned at pairing. A bad listing changes nothing, and a locked
    /// phone is refused before the pin is touched.
    #[test]
    fn a_repin_takes_the_desktops_listing_and_keeps_the_key() {
        let store = Arc::new(MemoryStore::default());
        let (_app, webview) = repin_app(store.clone(), shipped_lock());
        let mut desktop = owner_allows(block_on(InProcessDesktop::start(
            PATH,
            declared_bounds(),
            Some(PSK),
        )));
        pair(&webview, &desktop);
        block_on(desktop.next_admitted());
        let before = decode_pin(&store.get(PIN_ACCOUNT).expect("pin")).expect("pin decodes");
        let locked = refusal(invoke(
            &webview,
            "link_repin",
            repin_body(&["192.168.1.20:4960"]),
        ));
        invoke(&webview, "phone_unlock", InvokeBody::default()).expect("unlock");
        let refused = [
            refusal(invoke(&webview, "link_repin", repin_body(&[]))),
            refusal(invoke(
                &webview,
                "link_repin",
                repin_body(&["0.0.0.0:4960"]),
            )),
            refusal(invoke(
                &webview,
                "link_repin",
                repin_body(&["192.168.1.20:4960", "192.168.1.20:4960"]),
            )),
            refusal(invoke(&webview, "link_repin", repin_body(&["wifi"]))),
        ]
        .map(|r| r["kind"].clone());
        let untouched = decode_pin(&store.get(PIN_ACCOUNT).expect("pin")).expect("pin decodes");
        let lan = desktop.addr().to_string();
        invoke(
            &webview,
            "link_repin",
            repin_body(&[&lan, "100.64.0.9:4960"]),
        )
        .expect("a repin");
        let after = decode_pin(&store.get(PIN_ACCOUNT).expect("pin")).expect("pin decodes");
        // Still the desktop: the repinned first address resumes it.
        let resumed = invoke(&webview, "link_open", open_body()).is_ok();

        assert_eq!(
            (
                locked["kind"].clone(),
                refused,
                untouched == before,
                (after.addr, after.also.clone()),
                (after.public, after.handshake_timeout),
                resumed,
            ),
            (
                json!("locked"),
                [
                    json!("bad-addresses"),
                    json!("bad-addresses"),
                    json!("bad-addresses"),
                    json!("bad-addresses"),
                ],
                true,
                (
                    desktop.addr(),
                    vec!["100.64.0.9:4960".parse().expect("addr")]
                ),
                (before.public, before.handshake_timeout),
                true,
            )
        );
    }

    /// One line per pinned address saying where the phone would leave from, so a change of
    /// network changes the line and nothing else does.
    #[test]
    fn the_path_names_where_each_pinned_address_is_reached_from() {
        let store = Arc::new(MemoryStore::default());
        let (_app, webview) = repin_app(store.clone(), shipped_lock());
        let unpaired = refusal(invoke(&webview, "link_path", InvokeBody::default()));
        let pin = PinnedDesktop {
            addr: "127.0.0.1:4960".parse().expect("addr"),
            also: vec!["[::1]:4960".parse().expect("addr")],
            public: [7; KEY_LEN],
            handshake_timeout: Duration::from_millis(5000),
        };
        store
            .write(
                PIN_ACCOUNT,
                &encode_pin(&pin).expect("pin encodes"),
                AccessPolicy::DeviceUnlocked,
            )
            .expect("pin written");
        let first = json_of(invoke(&webview, "link_path", InvokeBody::default()).expect("path"));
        let again = json_of(invoke(&webview, "link_path", InvokeBody::default()).expect("path"));

        assert_eq!(
            (unpaired["kind"].clone(), first.clone(), again),
            (
                json!("not-paired"),
                json!("127.0.0.1:4960 from 127.0.0.1; [::1]:4960 from ::1"),
                first,
            )
        );
    }

    #[test]
    fn every_error_declares_the_field_count_it_emits() {
        let cases = [
            LinkCommandError::Client(ClientError::Unreachable(vec![unreached(
                "192.168.1.81:4960",
                std::io::ErrorKind::HostUnreachable,
            )])),
            LinkCommandError::NotPaired,
            LinkCommandError::Locked,
            LinkCommandError::BadAddresses("wifi".into()),
            LinkCommandError::NotOpen,
            LinkCommandError::RawBodyRequired,
            LinkCommandError::Abandoned,
            LinkCommandError::BadLinkId,
            LinkCommandError::CorruptPin { len: 3 },
            LinkCommandError::UnstorableTimeout(Duration::from_secs(1)),
            LinkCommandError::Client(ClientError::Rejected {
                code: 4000,
                reason: "rejected".into(),
            }),
            LinkCommandError::Client(ClientError::Handshake(LinkError::Truncated)),
            LinkCommandError::Crypto(LinkError::Mac1Mismatch),
        ];
        for e in cases {
            let counts = serde::Serialize::serialize(&e, counted::Reader)
                .expect("the error serializes as a struct");
            assert_eq!(
                counts.declared,
                counts.emitted,
                "{} declared {} fields and emitted {}",
                e.kind(),
                counts.declared,
                counts.emitted
            );
        }
    }
}
