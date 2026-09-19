//! Listener, router and the pre-admission gate: the Noise handshake against
//! the link store.

use std::fmt;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::{header::ORIGIN, HeaderMap};
use axum::response::Response;
use axum::routing::{any, get};
use axum::Router;
use hylla_config::{Cascade, ConfigError};
use hylla_remote_link::handshake::{Mode, Responder, Session, KEY_LEN, MAX_NOISE_MESSAGE, PSK_LEN};
use hylla_remote_link::link::{LinkFormatError, PairingLink, PairingSecret};
use tauri::{AppHandle, Runtime};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use super::auth::{OriginAllowList, AUTH_TIMEOUT, CLOSE_REJECTED, REJECTED_REASON};
use super::link::SealedSocket;
use super::link_store::{LinkStore, LinkStoreError, Offer};
use super::pairing::{PairedDevice, Pairing, PairingError};
use super::share::SessionLimits;
use super::{pairing, rpc, terminal};
use crate::modules::pty::fanout::{self, FanoutConfigError, FanoutLimits};

/// Absent = the server is OFF and no socket is bound.
pub const BIND_KEY: &str = "remote_terminal.bind";
/// Comma-separated exact origins admitted beside the bound address itself,
/// e.g. `tauri://localhost` for the phone app's webview.
pub const ORIGINS_KEY: &str = "remote_terminal.origins";
/// Longest wait between two pairing checks, and so the retry pace after a
/// failed one. Required once a bind is declared.
pub const EXPIRY_RECHECK_KEY: &str = "remote_terminal.expiry_recheck_secs";

/// Backpressure for a phone that stops reading; axum's default is unbounded.
/// Also the largest RPC frame, so no single frame can overrun it.
pub(super) const MAX_WRITE_BUFFER: usize = 4 * 1024 * 1024;

#[derive(Debug)]
pub enum RemoteError {
    Config(ConfigError),
    InvalidBind {
        value: String,
        reason: String,
    },
    InvalidOrigin {
        value: String,
        reason: &'static str,
    },
    Bind {
        addr: SocketAddr,
        source: std::io::Error,
    },
    /// A bind is declared but a bound every session needs is not.
    Undeclared {
        key: &'static str,
    },
    InvalidLimit {
        key: &'static str,
        value: String,
        reason: &'static str,
    },
    Fanout(FanoutConfigError),
}

impl RemoteError {
    /// The OS refused the socket rather than the declaration being wrong: the
    /// app still launches and the failure is shown where the operator pairs.
    pub fn is_state(&self) -> bool {
        match self {
            Self::Bind { .. } => true,
            Self::Config(_)
            | Self::InvalidBind { .. }
            | Self::InvalidOrigin { .. }
            | Self::Undeclared { .. }
            | Self::InvalidLimit { .. }
            | Self::Fanout(_) => false,
        }
    }
}

impl fmt::Display for RemoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(e) => write!(f, "remote terminal declaration unreadable: {e}"),
            Self::InvalidBind { value, reason } => {
                write!(
                    f,
                    "{BIND_KEY} = {value:?} is not a socket address: {reason}"
                )
            }
            Self::InvalidOrigin { value, reason } => {
                write!(
                    f,
                    "{ORIGINS_KEY} entry {value:?} is not an origin: {reason}"
                )
            }
            Self::Bind { addr, source } => {
                write!(
                    f,
                    "remote terminal could not bind {addr} ({BIND_KEY}): {source}"
                )
            }
            Self::Undeclared { key } => write!(
                f,
                "{BIND_KEY} is declared but {key} is not; every shared session needs it"
            ),
            Self::InvalidLimit { key, value, reason } => {
                write!(f, "{key} = {value:?} is invalid: {reason}")
            }
            Self::Fanout(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for RemoteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Config(e) => Some(e),
            Self::Bind { source, .. } => Some(source),
            Self::Fanout(e) => Some(e),
            Self::InvalidBind { .. }
            | Self::InvalidOrigin { .. }
            | Self::Undeclared { .. }
            | Self::InvalidLimit { .. } => None,
        }
    }
}

/// The running listener. Dropping it stops serving and ends every connection
/// it admitted, so the owner decides the server's lifetime.
#[derive(Debug)]
pub struct RemoteServer {
    addr: SocketAddr,
    task: JoinHandle<()>,
    shared: Arc<Shared>,
}

impl RemoteServer {
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// The open offer's v2 link, minting a fresh offer when none is open or
    /// the open one has expired.
    pub fn pairing(&self, now: SystemTime) -> Result<Pairing, PairingError> {
        self.shared.pairing(self.addr, now)
    }

    /// A new desktop identity: every enrolled phone, the open offer and every
    /// admitted connection end.
    pub fn rotate(&self) -> Result<(), LinkStoreError> {
        let mut store = self.shared.store();
        store.rotate()?;
        // Bumped under the store lock, which every admission checks and
        // subscribes under, so none can slip between the two.
        self.shared.epoch.send_modify(|n| *n += 1);
        Ok(())
    }

    /// Unenrolls one phone. Every connection re-checks its own device on the
    /// bump, so only that phone's sessions end.
    pub fn revoke(&self, device_id: &str) -> Result<(), LinkStoreError> {
        let mut store = self.shared.store();
        store.revoke(device_id)?;
        self.shared.epoch.send_modify(|n| *n += 1);
        Ok(())
    }

    /// Drops what has expired, ending the connections of any device that did.
    /// Returns the earliest expiry still ahead, when the next prune is due.
    pub fn prune_expired(&self, now: SystemTime) -> Result<Option<SystemTime>, LinkStoreError> {
        let mut store = self.shared.store();
        let before = store.devices().len();
        store.prune_expired(now)?;
        if store.devices().len() != before {
            self.shared.epoch.send_modify(|n| *n += 1);
        }
        Ok(store
            .devices()
            .iter()
            .map(|d| d.expires_at)
            .chain(store.offer().map(Offer::expires_at))
            .min())
    }
}

impl Drop for RemoteServer {
    fn drop(&mut self) {
        self.task.abort();
        self.shared.stopped.store(true, Ordering::SeqCst);
        self.shared.epoch.send_modify(|n| *n += 1);
    }
}

pub(super) struct Shared {
    link: Mutex<LinkStore>,
    /// Bumped whenever an admitted device may have stopped being admissible.
    epoch: watch::Sender<u64>,
    /// Set when the owning server is dropped: every connection it admitted ends.
    stopped: AtomicBool,
    origins: OriginAllowList,
    limits: SessionLimits,
    pub(super) rpc: Arc<rpc::Dispatcher>,
}

impl fmt::Debug for Shared {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Shared")
            .field("link", &"<redacted>")
            .field("origins", &self.origins)
            .field("rpc", &self.rpc)
            .finish_non_exhaustive()
    }
}

impl Shared {
    pub(super) fn new(
        link: LinkStore,
        origins: OriginAllowList,
        limits: SessionLimits,
        rpc: Arc<rpc::Dispatcher>,
    ) -> Arc<Self> {
        Arc::new(Self {
            link: Mutex::new(link),
            epoch: watch::Sender::new(0),
            stopped: AtomicBool::new(false),
            origins,
            limits,
            rpc,
        })
    }

    fn store(&self) -> MutexGuard<'_, LinkStore> {
        self.link.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn pairing(
        &self,
        addr: SocketAddr,
        now: SystemTime,
    ) -> Result<Pairing, PairingError> {
        if addr.ip().is_unspecified() {
            return Err(PairingError::UnspecifiedHost(addr));
        }
        let mut store = self.store();
        let (secret, expires_at) = match store.offer() {
            Some(offer) if now < offer.expires_at() => (offer.secret().clone(), offer.expires_at()),
            _ => {
                let offer = store.mint_offer(now).map_err(PairingError::Store)?;
                (offer.secret().clone(), offer.expires_at())
            }
        };
        // The link carries the admission bound: it is the only one a phone has before its
        // first ADMIT.
        let link = PairingLink::new(addr, *store.keypair().public(), secret, AUTH_TIMEOUT)
            .map_err(|e| match e {
                LinkFormatError::UnspecifiedHost => PairingError::UnspecifiedHost(addr),
                other => PairingError::Link(other),
            })?;
        let devices = store
            .devices()
            .iter()
            .map(PairedDevice::of)
            .collect::<Result<Vec<_>, _>>()?;
        Pairing::new(link, expires_at, devices)
    }

    fn device_live(store: &LinkStore, public: &[u8; KEY_LEN], now: SystemTime) -> bool {
        store
            .devices()
            .iter()
            .any(|d| d.public == *public && now < d.expires_at)
    }

    /// Subscribed under the same lock the device was checked under.
    fn resume(&self, public: &[u8; KEY_LEN], now: SystemTime) -> Option<watch::Receiver<u64>> {
        let store = self.store();
        Self::device_live(&store, public, now).then(|| self.epoch.subscribe())
    }

    /// Consumes the offer the hello was keyed with and enrolls the phone in one
    /// write; a replaced or expired offer refuses.
    fn enroll(
        &self,
        psk: &[u8; PSK_LEN],
        session: &Session,
        now: SystemTime,
    ) -> Option<watch::Receiver<u64>> {
        let mut store = self.store();
        let label = session.device_label().unwrap_or_default();
        match store.consume_offer_and_enroll(
            &PairingSecret::from_bytes(*psk),
            session.remote_static(),
            label,
            now,
        ) {
            Ok(_) => Some(self.epoch.subscribe()),
            Err(e) => {
                log::debug!("remote terminal: a pairing did not enroll: {e}");
                None
            }
        }
    }
}

/// One admitted connection's standing: its device stays enrolled and
/// unexpired, and its server is still up.
pub(super) struct Revocation {
    shared: Arc<Shared>,
    device: [u8; KEY_LEN],
    epoch: watch::Receiver<u64>,
}

impl Revocation {
    /// Resolves once this connection's device is no longer admissible or its
    /// server is gone. Cancel-safe: `changed` is, and the check is synchronous.
    pub(super) async fn revoked(&mut self) {
        while self.epoch.changed().await.is_ok() {
            if self.shared.stopped.load(Ordering::SeqCst)
                || !Shared::device_live(&self.shared.store(), &self.device, SystemTime::now())
            {
                return;
            }
        }
    }
}

/// Must run inside a tokio runtime: the serve loop is spawned onto it. `app`
/// is what remote calls run against; `link` is the desktop key, the pairing
/// offer and the enrolled phones every handshake is checked against.
pub async fn start_if_declared<R: Runtime>(
    cascade: &Cascade,
    link: LinkStore,
    app: &AppHandle<R>,
) -> Result<Option<RemoteServer>, RemoteError> {
    let Some(bind) = cascade
        .resolve_optional::<String>(BIND_KEY)
        .map_err(RemoteError::Config)?
    else {
        return Ok(None);
    };
    let requested: SocketAddr =
        bind.value
            .parse()
            .map_err(|e: std::net::AddrParseError| RemoteError::InvalidBind {
                value: bind.value.clone(),
                reason: e.to_string(),
            })?;
    let mut origins = declared_origins(cascade)?;
    // A session opened without a fanout has nothing a viewer can attach to.
    FanoutLimits::declared(cascade)
        .map_err(RemoteError::Fanout)?
        .ok_or(RemoteError::Undeclared {
            key: fanout::RING_BYTES_KEY,
        })?;
    let limits = SessionLimits::declared(cascade)?;
    let rpc = Arc::new(rpc::Dispatcher::declared(cascade, app)?);

    let listener = tokio::net::TcpListener::bind(requested)
        .await
        .map_err(|source| RemoteError::Bind {
            addr: requested,
            source,
        })?;
    let addr = listener.local_addr().map_err(|source| RemoteError::Bind {
        addr: requested,
        source,
    })?;

    if addr.ip().is_unspecified() {
        log::warn!(
            "{BIND_KEY} is unspecified ({addr}); no pairing link can be shown until an explicit address is declared"
        );
    } else {
        origins.push(format!("http://{addr}"));
    }

    let shared = Shared::new(link, OriginAllowList::new(origins), limits, rpc);
    let router = router(shared.clone());
    let task = tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, router).await {
            log::error!("remote terminal server stopped: {e}");
        }
    });
    log::info!("remote terminal listening on http://{addr}/ (Noise-sealed ws)");
    Ok(Some(RemoteServer { addr, task, shared }))
}

pub(super) fn router(shared: Arc<Shared>) -> Router {
    Router::new()
        .route(WS_PATH, get(ws_upgrade))
        .route("/pair", any(pairing::handle))
        .route(rpc::PATH, get(rpc::handle))
        .with_state(shared)
}

/// Bound into the handshake prologue, so a hello for one endpoint never admits
/// on another.
pub(super) const WS_PATH: &str = "/ws";

/// `None` without a bind: nothing is served, so nothing expires.
pub fn declared_expiry_recheck(cascade: &Cascade) -> Result<Option<Duration>, RemoteError> {
    let bind = cascade
        .resolve_optional::<String>(BIND_KEY)
        .map_err(RemoteError::Config)?;
    if bind.is_none() {
        return Ok(None);
    }
    let secs = cascade
        .resolve_optional::<u64>(EXPIRY_RECHECK_KEY)
        .map_err(RemoteError::Config)?
        .ok_or(RemoteError::Undeclared {
            key: EXPIRY_RECHECK_KEY,
        })?
        .value;
    if secs == 0 {
        return Err(RemoteError::InvalidLimit {
            key: EXPIRY_RECHECK_KEY,
            value: "0".to_owned(),
            reason: "must be at least 1",
        });
    }
    Ok(Some(Duration::from_secs(secs)))
}

fn declared_origins(cascade: &Cascade) -> Result<Vec<String>, RemoteError> {
    let Some(raw) = cascade
        .resolve_optional::<String>(ORIGINS_KEY)
        .map_err(RemoteError::Config)?
    else {
        return Ok(Vec::new());
    };
    raw.value
        .split(',')
        .map(|entry| {
            let entry = entry.trim();
            let invalid = |reason| RemoteError::InvalidOrigin {
                value: entry.to_owned(),
                reason,
            };
            if entry.is_empty() {
                return Err(invalid("empty entry"));
            }
            if !entry.contains("://") {
                return Err(invalid("no scheme"));
            }
            // A browser never sends a trailing slash, so such an entry could
            // never match and would silently admit nobody.
            if entry.ends_with('/') {
                return Err(invalid("trailing slash"));
            }
            Ok(entry.to_owned())
        })
        .collect()
}

async fn ws_upgrade(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    upgrade(
        shared,
        &headers,
        ws,
        WS_PATH,
        |socket, shared, revocation| {
            terminal::serve_authenticated(socket, shared.limits.clone(), revocation)
        },
    )
}

/// The one admission path every endpoint takes: Origin, the Noise handshake
/// and the uniform refusal, then `serve` over the sealed link.
pub(super) fn upgrade<S, F>(
    shared: Arc<Shared>,
    headers: &HeaderMap,
    ws: WebSocketUpgrade,
    path: &'static str,
    serve: S,
) -> Response
where
    S: FnOnce(SealedSocket, Arc<Shared>, Revocation) -> F + Send + 'static,
    F: Future<Output = ()> + Send + 'static,
{
    // Checked after the upgrade, never answered with an HTTP status, so a
    // refused Origin looks identical to a refused handshake.
    let origin_allowed = shared.origins.allows(headers.get(ORIGIN));
    // One WebSocket message is one Noise message, so nothing larger is ever
    // legitimate, before admission or after.
    ws.max_write_buffer_size(MAX_WRITE_BUFFER)
        .max_message_size(MAX_NOISE_MESSAGE)
        .max_frame_size(MAX_NOISE_MESSAGE)
        .on_upgrade(move |socket| admission(socket, shared, origin_allowed, path, serve))
}

async fn admission<S, F>(
    mut socket: WebSocket,
    shared: Arc<Shared>,
    origin_allowed: bool,
    path: &'static str,
    serve: S,
) where
    S: FnOnce(SealedSocket, Arc<Shared>, Revocation) -> F,
    F: Future<Output = ()>,
{
    let admitted = if origin_allowed {
        tokio::time::timeout(AUTH_TIMEOUT, handshake(&mut socket, &shared, path))
            .await
            .ok()
            .flatten()
    } else {
        None
    };
    let Some((session, epoch)) = admitted else {
        log::debug!("remote terminal refused a connection before admission");
        let close = Message::Close(Some(CloseFrame {
            code: CLOSE_REJECTED,
            reason: REJECTED_REASON.into(),
        }));
        // A peer that already hung up has nothing left to be told.
        let _ = socket.send(close).await;
        return;
    };
    let revocation = Revocation {
        shared: shared.clone(),
        device: *session.remote_static(),
        epoch,
    };
    let mut link = SealedSocket::new(socket, session);
    // ADMIT is the phone's only proof it was admitted; a phone that cannot take it is gone.
    if link.admit().await.is_err() {
        log::debug!("remote terminal: an admitted phone could not be told so");
        return;
    }
    serve(link, shared, revocation).await;
}

/// Message 1, the enrollment or offer check, message 2, then CONFIRM. Nothing
/// is admitted, and no offer consumed, until CONFIRM opens.
async fn handshake(
    socket: &mut WebSocket,
    shared: &Shared,
    path: &str,
) -> Option<(Session, watch::Receiver<u64>)> {
    let hello = next_binary(socket).await?;
    let now = SystemTime::now();
    let (keys, offer) = {
        let store = shared.store();
        let offer = store
            .offer()
            .filter(|o| now < o.expires_at())
            .map(|o| *o.secret().as_bytes());
        (store.keypair().clone(), offer)
    };
    let responder = Responder::read_hello(&keys, path.as_bytes(), &hello, offer.as_ref())
        .map_err(|e| log::debug!("remote terminal: a hello was refused: {e}"))
        .ok()?;
    let resumed = match responder.mode() {
        Mode::Resume => Some(shared.resume(responder.initiator_static(), now)?),
        Mode::Pair => None,
    };
    let (awaiting, reply) = responder.respond().ok()?;
    socket.send(Message::Binary(reply.into())).await.ok()?;
    let confirm = next_binary(socket).await?;
    let session = awaiting.admit(&confirm).ok()?;
    let epoch = match resumed {
        Some(epoch) => epoch,
        None => shared.enroll(offer.as_ref()?, &session, SystemTime::now())?,
    };
    Some((session, epoch))
}

/// Pre-admission, only a binary message carries a handshake; anything else
/// refuses.
async fn next_binary(socket: &mut WebSocket) -> Option<Vec<u8>> {
    loop {
        match socket.recv().await? {
            Ok(Message::Binary(bytes)) => return Some(bytes.to_vec()),
            Ok(Message::Ping(_) | Message::Pong(_)) => {}
            Ok(Message::Text(_) | Message::Close(_)) | Err(_) => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use hylla_config::Layer;
    use hylla_remote_link::handshake::StaticKeypair;
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    use super::super::testing;
    use super::*;

    const FANOUT: [(&str, &str); 2] = [
        ("HYLLA_REMOTE_TERMINAL__REPLAY_RING_BYTES", "65536"),
        ("HYLLA_REMOTE_TERMINAL__BROADCAST_CHUNKS", "64"),
    ];
    const FILTERS: [(&str, &str); 3] = [
        ("HYLLA_REMOTE_TERMINAL__OSC_SELECTORS", "0,2,8"),
        ("HYLLA_REMOTE_TERMINAL__OSC_MAX_BYTES", "4096"),
        ("HYLLA_REMOTE_TERMINAL__REPLY_HOLD_MAX", "64"),
    ];

    fn declared(extra: &[(&str, &str)]) -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(Layer::from_pairs(
            [
                ("HYLLA_REMOTE_TERMINAL__BIND", "127.0.0.1:0"),
                ("HYLLA_REMOTE_TERMINAL__COMMANDS", "pty_list_shells"),
                ("HYLLA_REMOTE_TERMINAL__OUTBOUND_FRAMES", "256"),
                ("HYLLA_REMOTE_TERMINAL__CONCURRENT_CALLS", "8"),
            ]
            .iter()
            .chain(extra)
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
        ));
        cascade
    }

    async fn refusal(cascade: &Cascade) -> String {
        match testing::serve(cascade, &super::super::mock_app_handle()).await {
            Ok(server) => format!("started: {server:?}"),
            Err(e) => e.to_string(),
        }
    }

    #[tokio::test]
    async fn a_declared_bind_without_the_session_bounds_is_refused_at_start() {
        let no_fanout = refusal(&declared(&FILTERS)).await;
        let no_filters = refusal(&declared(&FANOUT)).await;
        let bad_selector = refusal(&declared(
            &[
                &FANOUT[..],
                &FILTERS[1..],
                &[("HYLLA_REMOTE_TERMINAL__OSC_SELECTORS", "0,x")],
            ]
            .concat(),
        ))
        .await;
        let zero_hold = refusal(&declared(
            &[
                &FANOUT[..],
                &FILTERS[..2],
                &[("HYLLA_REMOTE_TERMINAL__REPLY_HOLD_MAX", "0")],
            ]
            .concat(),
        ))
        .await;
        let whole = whole().await;
        assert_eq!(
            (
                no_fanout.contains("remote_terminal.replay_ring_bytes"),
                no_filters.contains("remote_terminal.osc_selectors"),
                bad_selector.contains("remote_terminal.osc_selectors"),
                zero_hold.contains("remote_terminal.reply_hold_max"),
                matches!(whole, Ok(Some(_))),
            ),
            (true, true, true, true, true),
            "{no_fanout}\n{no_filters}\n{bad_selector}\n{zero_hold}\n{whole:?}"
        );
    }

    async fn whole() -> Result<Option<testing::Served>, RemoteError> {
        testing::serve(
            &declared(&[&FANOUT[..], &FILTERS[..]].concat()),
            &super::super::mock_app_handle(),
        )
        .await
    }

    fn rejected() -> Result<(), testing::Ended> {
        Err((CLOSE_REJECTED, REJECTED_REASON.to_owned()))
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The strongest plaintext credential a client can hold is the open
    /// offer's secret, read off the shown link; even that never admits.
    #[tokio::test]
    async fn a_plaintext_v1_auth_client_is_refused_with_the_uniform_close() {
        let server = whole()
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let link = testing::pairing_link(&server);
        let mut v1 = vec![0x01, 0x01];
        v1.extend(hex(link.secret().as_bytes()).bytes());
        let v1 = || WsMessage::Binary(v1.clone().into());

        let on_ws = testing::answer_to(server.addr(), WS_PATH, v1()).await;
        let on_rpc = testing::answer_to(server.addr(), rpc::PATH, v1()).await;
        // The offer is still open, so the refusals were not a spent secret.
        let paired = testing::Phone::try_pair(
            &link,
            StaticKeypair::generate().expect("a phone key"),
            rpc::PATH,
        )
        .await
        .map(drop);

        assert_eq!((on_ws, on_rpc, paired), (rejected(), rejected(), Ok(())));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn every_pre_admission_failure_gets_the_uniform_close_and_only_the_genuine_handshakes_admit(
    ) {
        let server = whole()
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let addr = server.addr();
        let link = testing::pairing_link(&server);
        let desktop = *link.desktop_key();
        let key = || StaticKeypair::generate().expect("a phone key");

        let text = testing::answer_to(addr, WS_PATH, WsMessage::Text("hello".into())).await;
        let bad_mode = testing::answer_to(
            addr,
            WS_PATH,
            WsMessage::Binary(vec![0x02, 0x09, 0, 0, 0].into()),
        )
        .await;
        let stranger = key();
        let unenrolled = testing::Phone::try_resume(addr, &desktop, stranger, WS_PATH)
            .await
            .map(drop);
        let impostor = key();
        let foreign_desktop = PairingLink::new(
            addr,
            *impostor.public(),
            link.secret().clone(),
            link.handshake_timeout(),
        )
        .expect("a link");
        let wrong_key = testing::Phone::try_pair(&foreign_desktop, key(), WS_PATH)
            .await
            .map(drop);
        // A hello keyed for /ws does not admit on /rpc.
        let spliced = {
            let phone = key();
            let (_, hello) = hylla_remote_link::handshake::Initiator::pair(
                &phone,
                &desktop,
                link.secret().as_bytes(),
                "spliced",
                WS_PATH.as_bytes(),
            )
            .expect("a hello");
            testing::answer_to(addr, rpc::PATH, WsMessage::Binary(hello.into())).await
        };

        let phone = testing::Phone::try_pair(&link, key(), WS_PATH)
            .await
            .expect("the genuine pairing admits");
        let enrolled = phone.key.clone();
        let replayed = testing::Phone::try_pair(&link, key(), WS_PATH)
            .await
            .map(drop);
        let past = SystemTime::now() - testing::TTLS.offer - Duration::from_secs(60);
        let stale = server.pairing(past).expect("an already-expired offer");
        let expired = testing::Phone::try_pair(
            &PairingLink::parse(&stale.link()).expect("a link"),
            key(),
            WS_PATH,
        )
        .await
        .map(drop);
        let foreign_origin =
            testing::resume_hello_from(addr, WS_PATH, "http://evil.example", &enrolled, &desktop)
                .await;
        let own_origin = testing::resume_hello_from(
            addr,
            WS_PATH,
            &format!("http://{addr}"),
            &enrolled,
            &desktop,
        )
        .await;
        let resumed = testing::Phone::try_resume(addr, &desktop, enrolled, rpc::PATH)
            .await
            .map(drop);
        let silent = testing::answer_to_silence(addr, WS_PATH).await;

        assert_eq!(
            (
                (text, bad_mode, unenrolled, wrong_key, spliced),
                (replayed, expired, foreign_origin, silent),
                (own_origin, resumed),
            ),
            (
                (rejected(), rejected(), rejected(), rejected(), rejected()),
                (rejected(), rejected(), rejected(), rejected()),
                (Ok(()), Ok(())),
            )
        );
        drop(phone);
    }
}
