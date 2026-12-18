//! Listener, router and the pre-admission gate: the Noise handshake against
//! the link store.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, State};
use axum::http::{header::ORIGIN, HeaderMap};
use axum::response::Response;
use axum::routing::{any, get};
use axum::Router;
use hylla_config::{Cascade, ConfigError};
use hylla_remote_link::gate::{HandshakeGate, HandshakeLimits, HandshakePermit};
use hylla_remote_link::handshake::{
    fingerprint, match_code, Mode, Responder, Session, KEY_LEN, MAX_NOISE_MESSAGE, PSK_LEN,
};
use hylla_remote_link::link::{
    is_unspecified_host as unspecified, LinkFormatError, PairingLink, PairingSecret,
};
use hylla_remote_link::pacing::{KeystrokePolicy, PolicyError};
use hylla_remote_link::record::{BucketError, RecordBuckets, PAIRING_APPROVED, PAIRING_DECLINED};
use tauri::{AppHandle, Runtime};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use super::auth::{OriginAllowList, AUTH_TIMEOUT, CLOSE_REJECTED, REJECTED_REASON};
use super::link::{self, Incoming, SealedSocket};
use super::link_store::{LinkStore, LinkStoreError, Offer};
use super::pairing::{AutoRevoked, DeviceFault, FaultKind, PairedDevice, Pairing, PairingError};
use super::removed::RemovedBook;
use super::share::{positive, SessionLimits};
use super::{pairing, rpc, terminal};
use crate::modules::pty::fanout::{self, FanoutConfigError, FanoutLimits};

/// Absent = the server is OFF and no socket is bound.
pub const BIND_KEY: &str = "remote_terminal.bind";
/// Comma-separated further `ip:port` addresses served beside the bind and listed in the
/// pairing link after it, so one phone reaches this desktop on the LAN or over a tailnet. One
/// this machine cannot bind right now is left out of the link and logged, never fatal: the
/// network it names may simply be down.
pub const ALSO_BIND_KEY: &str = "remote_terminal.also_bind";
/// Comma-separated exact origins admitted beside the bound address itself,
/// e.g. `tauri://localhost` for the phone app's webview.
pub const ORIGINS_KEY: &str = "remote_terminal.origins";
/// Longest wait between two pairing checks, and so the retry pace after a
/// failed one. Required once a bind is declared.
pub const EXPIRY_RECHECK_KEY: &str = "remote_terminal.expiry_recheck_secs";
/// Handshakes in flight before admission, across every source; past it a new
/// connection is refused before any Diffie-Hellman. Required once a bind is declared.
pub const PENDING_HANDSHAKES_KEY: &str = "remote_terminal.pending_handshakes";
/// Handshakes one source address may start per window. Required once a bind is declared.
pub const HANDSHAKES_PER_SOURCE_KEY: &str = "remote_terminal.handshakes_per_source";
/// The window, in seconds, `handshakes_per_source` counts over. Required once a bind is
/// declared.
pub const HANDSHAKE_WINDOW_SECS_KEY: &str = "remote_terminal.handshake_window_secs";
/// Failed authentications one enrolled phone may produce before this desktop unpairs it.
/// Connection rights are lost to an ACTION, never to elapsed time. Required once a bind is
/// declared.
pub const FAILED_AUTHS_KEY: &str = "remote_terminal.failed_auths_before_revoke";
/// Plaintext sizes every sealed record is padded to, strictly ascending; carried to the phone
/// in ADMIT. Required once a bind is declared.
pub const RECORD_BUCKETS_KEY: &str = "remote_terminal.record_buckets";
/// Milliseconds between paced records while the phone types, and so the most a keystroke or
/// its echo waits. Carried to the phone in ADMIT. Required once a bind is declared.
pub const KEYSTROKE_TICK_KEY: &str = "remote_terminal.keystroke_tick_ms";
/// Shortest chaff tail, in ms, after the phone's last real paced record. Required once a bind
/// is declared.
pub const KEYSTROKE_CHAFF_MIN_KEY: &str = "remote_terminal.keystroke_chaff_min_ms";
/// Longest chaff tail, in ms; each tail is drawn uniformly between the two. Required once a
/// bind is declared.
pub const KEYSTROKE_CHAFF_MAX_KEY: &str = "remote_terminal.keystroke_chaff_max_ms";
/// The one record size every paced record is padded to; one of `record_buckets`. A frame
/// larger than it, less the 3-byte header, is bulk and leaves unpaced. Required once a bind is
/// declared.
pub const KEYSTROKE_RECORD_KEY: &str = "remote_terminal.keystroke_record_bytes";

/// The largest app frame either end sends or accepts, in bytes. Carried to the phone in ADMIT,
/// so both ends bound one reassembled frame by one declared number; also the WebSocket's write
/// buffer, so a phone that stops reading holds at most one frame here. Required once a bind is
/// declared.
pub const MAX_FRAME_BYTES_KEY: &str = "remote_terminal.max_frame_bytes";

/// The declared frame bound. It must leave room for a frame's own head, so a frame can carry a
/// body at all.
pub(super) fn declared_max_frame(cascade: &Cascade) -> Result<usize, RemoteError> {
    let max_frame: usize = positive(cascade, MAX_FRAME_BYTES_KEY)?;
    // The largest head any frame carries: a channel frame's tag, channel and index.
    if max_frame <= 9 {
        return Err(RemoteError::InvalidLimit {
            key: MAX_FRAME_BYTES_KEY,
            value: max_frame.to_string(),
            reason: "leaves no room for a frame's body",
        });
    }
    Ok(max_frame)
}

#[derive(Debug)]
pub enum RemoteError {
    Config(ConfigError),
    InvalidBind {
        key: &'static str,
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
    InvalidBuckets {
        value: String,
        source: BucketError,
    },
    InvalidKeystrokes(PolicyError),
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
            | Self::InvalidBuckets { .. }
            | Self::InvalidKeystrokes(_)
            | Self::Fanout(_) => false,
        }
    }
}

impl fmt::Display for RemoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(e) => write!(f, "Pairing settings unreadable: {e}"),
            Self::InvalidBind { key, value, reason } => {
                write!(f, "{key} = {value:?} is not a socket address: {reason}")
            }
            Self::InvalidOrigin { value, reason } => {
                write!(
                    f,
                    "{ORIGINS_KEY} entry {value:?} is not an origin: {reason}"
                )
            }
            // Read under the Pairing switch: the cause in words, then the fix.
            Self::Bind { addr, source } => match source.kind() {
                std::io::ErrorKind::AddrNotAvailable => write!(
                    f,
                    "Can't listen on {addr}. This computer doesn't have that address. Choose Change address."
                ),
                std::io::ErrorKind::AddrInUse => write!(
                    f,
                    "Can't listen on {addr}. Another app is using that port. Try another port."
                ),
                std::io::ErrorKind::PermissionDenied => write!(
                    f,
                    "Can't listen on {addr}. This computer won't allow that port. Try a port above 1024."
                ),
                _ => write!(f, "Can't listen on {addr}. {source}"),
            },
            Self::Undeclared { key } => {
                write!(
                    f,
                    "{BIND_KEY} is declared but {key} is not; every shared session needs it"
                )
            }
            Self::InvalidLimit { key, value, reason } => {
                write!(f, "{key} = {value:?} is invalid: {reason}")
            }
            Self::InvalidBuckets { value, source } => {
                write!(f, "{RECORD_BUCKETS_KEY} = {value:?} is invalid: {source}")
            }
            Self::InvalidKeystrokes(source) => write!(
                f,
                "{KEYSTROKE_TICK_KEY}, {KEYSTROKE_CHAFF_MIN_KEY}, {KEYSTROKE_CHAFF_MAX_KEY} and \
                 {KEYSTROKE_RECORD_KEY} do not declare a usable keystroke pacing: {source}"
            ),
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
            Self::InvalidBuckets { source, .. } => Some(source),
            Self::InvalidKeystrokes(source) => Some(source),
            Self::InvalidBind { .. }
            | Self::InvalidOrigin { .. }
            | Self::Undeclared { .. }
            | Self::InvalidLimit { .. } => None,
        }
    }
}

/// The running server. Dropping it stops serving and ends every connection
/// it admitted, so the owner decides the server's lifetime.
#[derive(Debug)]
pub struct RemoteServer {
    /// The declared bind, as bound when [`start_if_declared`] bound it.
    addr: SocketAddr,
    /// Every address this server may listen on: the bind, then the further ones.
    candidates: Vec<SocketAddr>,
    /// The listeners up now, in the order they came up; each serves the same
    /// router. Never held across an await.
    listeners: Mutex<Vec<(SocketAddr, JoinHandle<()>)>>,
    router: Router,
    shared: Arc<Shared>,
}

/// How long a bind waits for a listener this process just let go of: an
/// aborted accept task drops its socket asynchronously.
const REBIND_WAIT: Duration = Duration::from_secs(2);
const REBIND_RETRY: Duration = Duration::from_millis(25);

impl RemoteServer {
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    fn held(&self) -> MutexGuard<'_, Vec<(SocketAddr, JoinHandle<()>)>> {
        self.listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Every address listened on now.
    pub fn bound(&self) -> Vec<SocketAddr> {
        self.held()
            .iter()
            .filter_map(|(addr, task)| (!task.is_finished()).then_some(*addr))
            .collect()
    }

    /// The further addresses listened on now, beside the bind.
    pub fn also(&self) -> Vec<SocketAddr> {
        self.bound()
            .into_iter()
            .filter(|a| *a != self.addr)
            .collect()
    }

    /// No listener this server holds has ended. One that ended — its accept
    /// loop failed, or it panicked — leaves this value alive but nothing
    /// answering on that address. Holding none is not a fault: nothing asked
    /// for one.
    pub fn is_listening(&self) -> bool {
        self.held().iter().all(|(_, task)| !task.is_finished())
    }

    /// What each held phone's waits have come to, by its key, so a test waits on the
    /// hold itself rather than guessing with the clock.
    #[cfg(test)]
    pub(crate) fn park_seen(&self) -> super::testing::ParkBook {
        super::testing::ParkBook::new(self.shared.park_seen.subscribe())
    }

    /// Ends every serve task as a fault would, leaving this value in place.
    #[cfg(test)]
    pub(crate) fn kill_listener(&self) {
        for (_, task) in self.held().iter() {
            task.abort();
        }
    }

    /// Listens on exactly `wanted`, of this server's candidates: a listener no
    /// longer wanted stops taking connections (the links it admitted run on),
    /// and a wanted one not up yet is bound. Returns each bind that failed;
    /// the rest stand.
    pub async fn listen_only(&self, wanted: &[SocketAddr]) -> Vec<RemoteError> {
        let missing: Vec<SocketAddr> = {
            let mut held = self.held();
            held.retain(|(at, task)| {
                let keep = wanted.contains(at);
                if !keep {
                    task.abort();
                    log::info!("remote terminal stopped listening on {at}: nothing uses it now");
                }
                keep
            });
            wanted
                .iter()
                .filter(|a| !held.iter().any(|(at, _)| at == *a))
                .copied()
                .collect()
        };
        let mut failed = Vec::new();
        for at in missing {
            if !self.candidates.contains(&at) {
                log::error!("remote terminal: {at} was never declared, so it is not listened on");
                continue;
            }
            match bind_settled(at).await {
                Ok(listener) => {
                    let router = self.router.clone();
                    let task = tokio::spawn(async move {
                        if let Err(e) = serve(listener, router).await {
                            log::error!("remote terminal server on {at} stopped: {e}");
                        }
                    });
                    log::info!("remote terminal listening on http://{at}/ (Noise-sealed ws)");
                    self.held().push((at, task));
                }
                Err(source) => failed.push(RemoteError::Bind { addr: at, source }),
            }
        }
        failed
    }

    /// Every admitted link checks its network again: the routes a device may
    /// use changed.
    pub fn routes_changed(&self) {
        // Under the store lock for the same reason as a pause.
        let _store = self.shared.store();
        self.shared.epoch.send_modify(|n| *n += 1);
    }

    #[cfg(test)]
    pub(crate) fn test_listing(&self, addr: SocketAddr, also: &[SocketAddr]) -> Pairing {
        self.shared.pairing(addr, also, SystemTime::now()).unwrap()
    }

    /// The open offer's v2 link, minting a fresh offer when none is open or
    /// the open one has expired.
    pub fn pairing(&self, now: SystemTime) -> Result<Pairing, PairingError> {
        self.shared.pairing(self.addr, &self.also(), now)
    }

    /// The same offer, its link naming `listed` in that order: the networks the
    /// next phone may use, its preferred one first. They need not be listened
    /// on yet: showing the code is what opens them.
    ///
    /// # Errors
    /// [`PairingError::NotServed`] for an address this server may never listen
    /// on, since a phone told to dial it would reach nothing;
    /// [`PairingError::NoAddress`] for an empty list.
    pub fn pairing_listing(
        &self,
        listed: &[SocketAddr],
        now: SystemTime,
    ) -> Result<Pairing, PairingError> {
        if let Some(stray) = listed.iter().find(|a| !self.candidates.contains(a)) {
            return Err(PairingError::NotServed(*stray));
        }
        let (first, rest) = listed.split_first().ok_or(PairingError::NoAddress)?;
        self.shared.pairing(*first, rest, now)
    }

    /// A new desktop identity: every enrolled phone, the open offer and every
    /// admitted connection end.
    pub fn rotate(&self) -> Result<(), LinkStoreError> {
        let mut store = self.shared.store();
        store.rotate()?;
        self.shared.removed.clear();
        self.shared.forget_unenrolled(&store);
        // Bumped under the store lock, which every admission checks and
        // subscribes under, so none can slip between the two.
        self.shared.epoch.send_modify(|n| *n += 1);
        Ok(())
    }

    /// Holds every phone off without unpairing one: live connections end and
    /// new handshakes are refused until this is cleared. The desktop half of
    /// the phone's own pause, so either end can say "not now".
    pub fn set_paused(&self, paused: bool) {
        // Under the store lock, which every admission checks and subscribes
        // under, so no handshake sees the old flag and then enrolls after it.
        let _store = self.shared.store();
        if self.shared.paused.swap(paused, Ordering::SeqCst) == paused {
            return;
        }
        self.shared.epoch.send_modify(|n| *n += 1);
    }

    pub fn paused(&self) -> bool {
        self.shared.paused.load(Ordering::SeqCst)
    }

    /// Unenrolls one phone. Every connection re-checks its own device on the
    /// bump, so only that phone's sessions end.
    pub fn revoke(&self, device_id: &str) -> Result<(), LinkStoreError> {
        self.shared.revoke(device_id)
    }

    /// The public key of every phone enrolled right now.
    pub fn enrolled_keys(&self) -> Vec<[u8; KEY_LEN]> {
        self.shared
            .store()
            .devices()
            .iter()
            .map(|d| d.public)
            .collect()
    }

    /// The id of every phone enrolled right now.
    pub fn enrolled_device_ids(&self) -> Vec<String> {
        self.shared
            .store()
            .devices()
            .iter()
            .map(|d| d.id.clone())
            .collect()
    }

    /// Drops what has expired, ending the connections of any device that did.
    /// Returns the earliest expiry still ahead, when the next prune is due.
    pub fn prune_expired(&self, now: SystemTime) -> Result<Option<SystemTime>, LinkStoreError> {
        let mut store = self.shared.store();
        let before: Vec<[u8; KEY_LEN]> = store.devices().iter().map(|d| d.public).collect();
        let had_offer = store.offer().is_some();
        store.prune_expired(now)?;
        if store.devices().len() != before.len() {
            for public in before
                .iter()
                .filter(|p| !store.devices().iter().any(|d| d.public == **p))
            {
                self.shared.removed.note(*public);
            }
            self.shared.forget_unenrolled(&store);
        }
        if store.devices().len() != before.len() || (had_offer && store.offer().is_none()) {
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

impl RemoteServer {
    /// Stops this server for a new one that follows at once, over the same
    /// key and phones: a phone on the link is told to dial again, where a
    /// plain drop (the link turned off) refuses it.
    pub fn stop_to_restart(self) {
        self.shared.restarting.store(true, Ordering::SeqCst);
        drop(self);
    }
}

impl Drop for RemoteServer {
    fn drop(&mut self) {
        for (_, task) in self.held().iter() {
            task.abort();
        }
        // Under the store lock for the same reason as a pause.
        let _store = self.shared.store();
        self.shared.stopped.store(true, Ordering::SeqCst);
        self.shared.epoch.send_modify(|n| *n += 1);
    }
}

/// What bounds a connection before it is admitted: the pre-handshake gate, and
/// the failed authentications one enrolled phone may reach before it is
/// unpaired. Every key is required once a bind is declared.
pub(super) struct Admission {
    gate: HandshakeGate,
    failed_auths: usize,
}

impl Admission {
    pub(super) fn declared(cascade: &Cascade) -> Result<Self, RemoteError> {
        Ok(Self {
            gate: declared_gate(cascade)?,
            failed_auths: positive(cascade, FAILED_AUTHS_KEY)?,
        })
    }
}

pub(super) struct Shared {
    link: Mutex<LinkStore>,
    /// Bumped whenever an admitted device may have stopped being admissible.
    epoch: watch::Sender<u64>,
    /// Set when the owning server is dropped: every connection it admitted ends.
    stopped: AtomicBool,
    /// Set before a stop that a new listener follows at once, so a phone on
    /// the link is told to dial again rather than that it was refused.
    restarting: AtomicBool,
    /// The user holding the link from the desktop: enrolment stands, nothing
    /// is admitted and nothing admitted survives, until it is cleared.
    paused: AtomicBool,
    origins: OriginAllowList,
    limits: SessionLimits,
    admission: Admission,
    /// Per enrolled phone, its failed authentications since it last proved
    /// itself. An entry only ever holds a count below `failed_auths`: reaching
    /// it revokes and clears. Bounded by the enrolled devices, through
    /// `forget_unenrolled`.
    failures: Mutex<HashMap<[u8; KEY_LEN], usize>>,
    /// What the panel is owed about phones this desktop unpaired on its own.
    /// One entry per device and never truncated, so the count is the user's
    /// own enrolment count rather than a cap here.
    auto_revoked: Mutex<Vec<AutoRevoked>>,
    /// Why each enrolled phone's last attempt did not land. Memory only: it
    /// describes the link as it is running now, and a restart re-answers the
    /// question from what phones actually do next rather than from a record of
    /// a machine that has since changed. Bounded by the enrolled devices,
    /// through `forget_unenrolled`.
    faults: Mutex<HashMap<[u8; KEY_LEN], DeviceFault>>,
    /// What [`park`] has done with each phone, by its key, for tests only.
    #[cfg(test)]
    park_seen: watch::Sender<HashMap<[u8; KEY_LEN], ParkLog>>,
    /// The declared frame bound, [`MAX_FRAME_BYTES_KEY`].
    max_frame: usize,
    buckets: RecordBuckets,
    keystrokes: KeystrokePolicy,
    pub(super) rpc: Arc<rpc::Dispatcher>,
    /// Whether a device may use the network a connection arrived on; `None`
    /// where nothing declares which networks a device chose.
    routes: Option<RouteGate>,
    /// The devices unpaired here, kept across server restarts by the app.
    removed: Arc<RemovedBook>,
}

/// Answers whether the device named (`None`: a phone pairing now) may use the
/// listener at the address given. A refusal is typed for the desktop's log;
/// the phone is told only the uniform refusal.
pub(super) type RouteGate =
    Arc<dyn Fn(SocketAddr, Option<&str>) -> Result<(), crate::phone_link::OffRoute> + Send + Sync>;

/// The app's own record of which networks each device chose. An app with no
/// such record (a bare test app) declares no choice, so nothing is refused.
fn route_gate<R: Runtime>(app: &AppHandle<R>) -> RouteGate {
    let app = app.clone();
    Arc::new(move |arrived, device| {
        tauri::Manager::try_state::<crate::phone_link::RouteBook>(&app)
            .map_or(Ok(()), |book| book.admits(arrived, device))
    })
}

impl fmt::Debug for Shared {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Shared")
            .field("link", &"<redacted>")
            .field("origins", &self.origins)
            .field("gate", &self.admission.gate.limits())
            .field("failed_auths", &self.admission.failed_auths)
            .field("rpc", &self.rpc)
            .finish_non_exhaustive()
    }
}

/// How every admitted link frames its records: the frame bound, the padding
/// buckets and the keystroke pacing, as declared. ADMIT carries all three.
pub(super) struct Framing {
    pub(super) max_frame: usize,
    pub(super) buckets: RecordBuckets,
    pub(super) keystrokes: KeystrokePolicy,
}

/// What the app keeps about its devices that a server consults and outlives:
/// which networks each chose, and which were unpaired.
pub(super) struct Books {
    /// `None` where nothing declares which networks a device chose.
    pub(super) routes: Option<RouteGate>,
    pub(super) removed: Arc<RemovedBook>,
}

impl Shared {
    pub(super) fn new(
        link: LinkStore,
        origins: OriginAllowList,
        limits: SessionLimits,
        admission: Admission,
        framing: Framing,
        rpc: Arc<rpc::Dispatcher>,
        books: Books,
    ) -> Arc<Self> {
        let Framing {
            max_frame,
            buckets,
            keystrokes,
        } = framing;
        let Books { routes, removed } = books;
        Arc::new(Self {
            routes,
            removed,
            link: Mutex::new(link),
            epoch: watch::Sender::new(0),
            stopped: AtomicBool::new(false),
            restarting: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            origins,
            limits,
            admission,
            failures: Mutex::default(),
            auto_revoked: Mutex::default(),
            faults: Mutex::default(),
            #[cfg(test)]
            park_seen: watch::Sender::new(HashMap::new()),
            max_frame,
            buckets,
            keystrokes,
            rpc,
        })
    }

    fn store(&self) -> MutexGuard<'_, LinkStore> {
        self.link.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether `device` (`None`: a phone pairing) may use the listener at
    /// `arrived`.
    fn on_route(
        &self,
        arrived: SocketAddr,
        device: Option<&str>,
    ) -> Result<(), crate::phone_link::OffRoute> {
        self.routes
            .as_ref()
            .map_or(Ok(()), |gate| gate(arrived, device))
    }

    fn device_id(&self, public: &[u8; KEY_LEN]) -> Option<String> {
        self.store()
            .devices()
            .iter()
            .find(|d| d.public == *public)
            .map(|d| d.id.clone())
    }

    /// The ONE way a phone loses its enrolment: the panel's Revoke button and
    /// the failed-authentication count both land here.
    fn revoke(&self, device_id: &str) -> Result<(), LinkStoreError> {
        {
            let mut store = self.store();
            let public = store
                .devices()
                .iter()
                .find(|d| d.id == device_id)
                .map(|d| d.public);
            store.revoke(device_id)?;
            if let Some(public) = public {
                self.removed.note(public);
            }
            self.forget_unenrolled(&store);
        }
        self.epoch.send_modify(|n| *n += 1);
        Ok(())
    }

    /// Both per-device maps are keyed by a phone's key and mean nothing once it
    /// is not enrolled, so EVERY route that drops a device passes through here:
    /// a revoke, a rotation and an expiry prune alike. Keyed removal at each
    /// call site instead would leak one entry per route nobody remembered.
    fn forget_unenrolled(&self, store: &LinkStore) {
        let enrolled: HashSet<[u8; KEY_LEN]> = store.devices().iter().map(|d| d.public).collect();
        self.failures
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|device, _| enrolled.contains(device));
        self.faults
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|device, _| enrolled.contains(device));
    }

    /// Always the innermost lock: a caller may hold the store guard, and no
    /// path takes the store while holding this one.
    fn faulted(&self, device: &[u8; KEY_LEN], kind: FaultKind, at: SystemTime) {
        self.faults
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(*device, DeviceFault { kind, at });
    }

    /// A CONFIRM that did not open, for a hello naming an enrolled phone.
    ///
    /// That is the only failure a device can be charged for. The hello proved
    /// possession of the enrolled key or replayed a recording of one, so the
    /// desktop knows WHICH phone was named; the reply that must finish the
    /// exchange then did not. A phone that loses its network sends no CONFIRM
    /// at all and never reaches here, so a bad connection cannot unpair anyone.
    fn confirm_rejected(&self, device: &[u8; KEY_LEN]) {
        self.faulted(device, FaultKind::WrongKey, SystemTime::now());
        let count = {
            let mut failures = self.failures.lock().unwrap_or_else(PoisonError::into_inner);
            let count = failures.entry(*device).or_insert(0);
            *count += 1;
            let count = *count;
            if count < self.admission.failed_auths {
                log::warn!(
                    "remote: a phone failed to prove itself ({count} of {})",
                    self.admission.failed_auths
                );
                return;
            }
            failures.remove(device);
            count
        };
        // The store lock is released before the revoke takes it again.
        let enrolled = {
            let store = self.store();
            store
                .devices()
                .iter()
                .find(|d| d.public == *device)
                .map(|d| (d.id.clone(), d.label.clone()))
        };
        let Some((id, label)) = enrolled else {
            return;
        };
        if let Err(e) = self.revoke(&id) {
            log::error!(
                "remote: {label} reached {count} failed authentications but stays paired: {e}"
            );
            return;
        }
        log::warn!("remote: unpaired {label} after {count} failed authentications");
        let Ok(fingerprint) = fingerprint(device) else {
            return;
        };
        let mut revoked = self
            .auto_revoked
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        revoked.retain(|r| r.fingerprint != fingerprint);
        revoked.push(AutoRevoked {
            label,
            fingerprint,
            failures: count,
        });
    }

    /// The phone proved itself, so whatever failed before it was noise. Clears
    /// the count and any notice, on both the pairing and the resuming path.
    fn authenticated(&self, device: &[u8; KEY_LEN]) {
        self.failures
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(device);
        self.faults
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(device);
        let Ok(fingerprint) = fingerprint(device) else {
            return;
        };
        self.auto_revoked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|r| r.fingerprint != fingerprint);
    }

    pub(super) fn pairing(
        &self,
        addr: SocketAddr,
        also: &[SocketAddr],
        now: SystemTime,
    ) -> Result<Pairing, PairingError> {
        if unspecified(addr) {
            return Err(PairingError::UnspecifiedHost(addr));
        }
        let mut store = self.store();
        let (secret, expires_at) = match store.offer() {
            Some(offer) if now < offer.expires_at() => (offer.secret().clone(), offer.expires_at()),
            _ => {
                let offer = store.mint_offer(now).map_err(PairingError::Store)?;
                let minted = (offer.secret().clone(), offer.expires_at());
                // A phone still waiting on the old code has nothing left to be allowed on.
                self.epoch.send_modify(|n| *n += 1);
                minted
            }
        };
        // The link carries the admission bound: it is the only one a phone has before its
        // first ADMIT.
        let link = PairingLink::new(addr, *store.keypair().public(), secret, AUTH_TIMEOUT)
            .and_then(|link| link.with_also(also.to_vec()))
            .map_err(|e| match e {
                LinkFormatError::UnspecifiedHost => PairingError::UnspecifiedHost(addr),
                other => PairingError::Link(other),
            })?;
        let devices = {
            let faults = self.faults.lock().unwrap_or_else(PoisonError::into_inner);
            store
                .devices()
                .iter()
                .map(|d| PairedDevice::of(d, faults.get(&d.public).copied()))
                .collect::<Result<Vec<_>, _>>()?
        };
        let auto_revoked = self
            .auto_revoked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        Pairing::new(link, expires_at, devices, auto_revoked)
    }

    /// `public` was unpaired here and is not enrolled again, on a server still
    /// up: the phone proving it may be told it was removed.
    fn removed_here(&self, public: &[u8; KEY_LEN]) -> bool {
        !self.stopped.load(Ordering::SeqCst)
            && self.removed.was(public)
            && !self.store().devices().iter().any(|d| d.public == *public)
    }

    fn device_live(store: &LinkStore, public: &[u8; KEY_LEN], now: SystemTime) -> bool {
        store
            .devices()
            .iter()
            .any(|d| d.public == *public && now < d.expires_at)
    }

    /// A stopped server or a pause admits nothing, and an in-flight handshake
    /// outlives the listener: axum runs each connection on its own task. The
    /// guard is the proof the caller holds the lock stop and pause flip under,
    /// so a flip lands wholly before this read or wholly after the subscribe.
    fn admit_epoch(&self, _store: &MutexGuard<'_, LinkStore>) -> Option<watch::Receiver<u64>> {
        let closed = self.stopped.load(Ordering::SeqCst) || self.paused.load(Ordering::SeqCst);
        (!closed).then(|| self.epoch.subscribe())
    }

    /// CONFIRM may have outlived the offer. Check and subscribe under one
    /// lock so a rotation either refuses admission or wakes the waiter.
    pub(super) fn pair_wait(
        &self,
        secret: &[u8; PSK_LEN],
        now: SystemTime,
    ) -> Option<(watch::Receiver<u64>, PairDeadline)> {
        let store = self.store();
        let remaining = store.offer_remaining(secret, now)?;
        Some((
            self.admit_epoch(&store)?,
            PairDeadline(tokio::time::Instant::now() + remaining),
        ))
    }

    /// Records how `public`'s wait in [`park`] stands, for tests only.
    #[cfg(test)]
    fn park_saw(&self, public: &[u8; KEY_LEN], seen: ParkSeen) {
        self.park_seen
            .send_modify(|book| ParkLog::record(book, public, seen));
    }

    /// Subscribed under the same lock the device was checked under. A pause is
    /// recorded against the phone it refused: the wire refusal is uniform, so
    /// the desktop that did the holding is the one place that can say which of
    /// its own checks refused. An expiry is not, because it takes the row with
    /// it and leaves the reason nowhere to sit.
    ///
    /// A paused desktop still lets an enrolled phone finish proving itself, then
    /// parks it unadmitted ([`park`]), so a Resume here reaches it at once.
    fn resume(&self, public: &[u8; KEY_LEN], now: SystemTime) -> Option<Resumed> {
        let store = self.store();
        if !Self::device_live(&store, public, now) {
            // A phone holding a key this desktop never enrolled can only be fixed by pairing
            // again, so it is named in the default log. The fingerprint prefix is a hash of the
            // public key: enough to match the phone, nothing that stands in for it.
            let print = fingerprint(public).unwrap_or_default();
            let short = print.get(..9).unwrap_or(&print);
            log::warn!("remote: phone key {short} is not paired here, or expired; pair it again");
            return None;
        }
        if let Some(epoch) = self.admit_epoch(&store) {
            return Some(Resumed {
                epoch,
                parked: false,
            });
        }
        if self.stopped.load(Ordering::SeqCst) {
            return None;
        }
        Some(Resumed {
            epoch: self.epoch.subscribe(),
            parked: true,
        })
    }

    /// Consumes the offer the hello was keyed with and enrolls the phone in one
    /// write; a replaced or expired offer refuses.
    fn enroll(
        &self,
        psk: &[u8; PSK_LEN],
        public: &[u8; KEY_LEN],
        label: &str,
        now: SystemTime,
    ) -> Option<watch::Receiver<u64>> {
        let mut store = self.store();
        // Before the write, so a closed server never spends the offer.
        let epoch = self.admit_epoch(&store)?;
        match store.consume_offer_and_enroll(&PairingSecret::from_bytes(*psk), public, label, now) {
            Ok(_) => {
                self.removed.forget(public);
                // The code is spent: every other phone waiting on it is ended.
                self.epoch.send_modify(|n| *n += 1);
                Some(epoch)
            }
            Err(e) => {
                log::debug!("remote terminal: a pairing did not enroll: {e}");
                None
            }
        }
    }

    /// A Deny retires the code it answered: a new offer replaces it, so a
    /// photographed code dies with the Deny. `false` only when the new offer
    /// could not be written and the old one still pairs.
    fn retire_offer(&self, psk: &[u8; PSK_LEN], now: SystemTime) -> bool {
        let mut store = self.store();
        if !store.offer().is_some_and(|o| o.secret().as_bytes() == psk) {
            return true;
        }
        if let Err(e) = store.mint_offer(now) {
            log::error!("remote: a denied code could not be replaced and still pairs: {e}");
            return false;
        }
        self.epoch.send_modify(|n| *n += 1);
        true
    }
}

/// Sealed, so only the phone that asked can read the owner's answer.
pub(super) const CLOSE_APPROVED: (u16, &str) = PAIRING_APPROVED;
pub(super) const CLOSE_DECLINED: (u16, &str) = PAIRING_DECLINED;

/// How a waiting phone's connection ends.
enum Waited {
    Answered((u16, &'static str)),
    /// The phone closed, sealed or bare.
    PhoneClosed,
    Gone,
}

pub(super) struct PairDeadline(tokio::time::Instant);

impl PairDeadline {
    async fn until(self, wait: impl Future<Output = Waited>) -> Waited {
        tokio::time::timeout_at(self.0, wait)
            .await
            .unwrap_or(Waited::Answered(CLOSE_REVOKED))
    }
}

/// Holds a phone that proved the offer until the owner answers on this
/// desktop. It is sealed in but served nothing: no terminal, no call. The caller
/// bounds the wait by the remaining offer lifetime. A hang-up, a stop, a
/// pause, a new offer or an answer to any other request ends it.
async fn await_owner(
    shared: &Shared,
    link: &mut SealedSocket,
    mut epoch: watch::Receiver<u64>,
    psk: [u8; PSK_LEN],
    public: [u8; KEY_LEN],
    label: String,
    mut asked: super::requests::Asked,
) -> Waited {
    use super::requests::Answer;
    loop {
        tokio::select! {
            answer = asked.answer() => match answer {
                Answer::Deny(retired) => {
                    log::info!("remote: the owner declined {label}");
                    // The panel is waiting on this, and a panel that left has nothing to show.
                    let _ = retired.send(shared.retire_offer(&psk, SystemTime::now()));
                    return Waited::Answered(CLOSE_DECLINED);
                }
                Answer::Ended => return Waited::Answered(CLOSE_REVOKED),
                Answer::Allow(landed) => {
                    let enrolled = shared.enroll(&psk, &public, &label, SystemTime::now()).is_some();
                    // As for a Deny: nobody left to tell is not a fault here.
                    let _ = landed.send(enrolled);
                    if !enrolled {
                        return Waited::Answered(CLOSE_REVOKED);
                    }
                    shared.authenticated(&public);
                    log::info!("remote: the owner allowed {label}");
                    return Waited::Answered(CLOSE_APPROVED);
                }
            },
            changed = epoch.changed() => {
                let closed = changed.is_err()
                    || shared.stopped.load(Ordering::SeqCst)
                    || shared.paused.load(Ordering::SeqCst);
                if closed || shared.store().offer_remaining(&psk, SystemTime::now()).is_none() {
                    return Waited::Answered(CLOSE_REVOKED);
                }
            }
            incoming = link.recv() => match incoming {
                // A waiting phone has nothing to ask; what it sends is dropped.
                Incoming::Frame(_) | Incoming::Unsupported => {}
                Incoming::Closed => return Waited::PhoneClosed,
                Incoming::Gone => return Waited::Gone,
            },
        }
    }
}

/// One admitted connection's standing: its device stays enrolled and
/// unexpired, and its server is still up.
pub(super) struct Revocation {
    shared: Arc<Shared>,
    device: [u8; KEY_LEN],
    epoch: watch::Receiver<u64>,
    /// The listener this connection arrived on: its network must stay one
    /// the device chose.
    arrived: SocketAddr,
}

impl Revocation {
    /// The enrolled row this connection authenticated as: its id and label.
    /// Absent only for a device unenrolled between admission and this read.
    pub(super) fn device(&self) -> Option<(String, String)> {
        self.shared
            .store()
            .devices()
            .iter()
            .find(|d| d.public == self.device)
            .map(|d| (d.id.clone(), d.label.clone()))
    }

    /// Resolves once this connection's device is no longer admissible or its
    /// server is gone. Cancel-safe: `changed` is, and the check is synchronous.
    pub(super) async fn revoked(&mut self) -> Ended {
        loop {
            if self.epoch.changed().await.is_err() || self.shared.stopped.load(Ordering::SeqCst) {
                // A restart leaves every phone enrolled and a listener coming
                // back: the phone on it dials again rather than being refused.
                return if self.shared.restarting.load(Ordering::SeqCst) {
                    Ended::Restarting
                } else {
                    Ended::Revoked
                };
            }
            // This phone proved its key on this very link, so it may be told it was
            // unpaired: it stops dialling and asks its person to pair again.
            if !Shared::device_live(&self.shared.store(), &self.device, SystemTime::now()) {
                return Ended::Removed;
            }
            // A network this device no longer uses: it dials again, and lands on one it does.
            if let Some(id) = self.shared.device_id(&self.device) {
                if let Err(why) = self.shared.on_route(self.arrived, Some(&id)) {
                    log::warn!("remote: closing a link: {why}");
                    return Ended::Restarting;
                }
            }
            // After the checks above, so a device revoked during a pause is told
            // the thing it must act on.
            if self.shared.paused.load(Ordering::SeqCst) {
                // A phone dropped by a pause may never dial again, so the row
                // would otherwise carry no reason for a link the user ended.
                self.shared
                    .faulted(&self.device, FaultKind::DesktopPaused, SystemTime::now());
                return Ended::Paused;
            }
        }
    }
}

/// Why an admitted connection is being closed. A pause leaves enrolment
/// standing and the phone can only tell the two apart if the close says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ended {
    Paused,
    /// The link went off: every phone, admitted or not, gets the uniform refusal.
    Revoked,
    /// This phone was unpaired: by the person, by its failed proofs, by its
    /// expiry, or by a new desktop key. Only a phone that proved its key is told.
    Removed,
    /// The listener is restarting with the phone still enrolled, as saving
    /// the phone settings does, or the phone's link runs on a network it no
    /// longer uses; either way the phone dials again by itself.
    Restarting,
}

// Post-admission closes travel sealed to a proven phone, so each may say what
// it is. `CLOSE.PAUSED`, `CLOSE.RESTARTING` and `CLOSE.REMOVED` in
// `src/lib/remote/frames.ts` are 4006's, 4010's and 4011's twins.
pub(super) const CLOSE_PAUSED: (u16, &str) = (4006, "desktop_paused");
pub(super) const CLOSE_RESTARTING: (u16, &str) = (4010, "desktop_restarting");
pub(super) const CLOSE_REMOVED: (u16, &str) = (4011, "device_removed");
pub(super) const CLOSE_REVOKED: (u16, &str) = (CLOSE_REJECTED, REJECTED_REASON);

impl Ended {
    pub(super) fn close(self) -> (u16, &'static str) {
        match self {
            Self::Paused => CLOSE_PAUSED,
            Self::Revoked => CLOSE_REVOKED,
            Self::Removed => CLOSE_REMOVED,
            Self::Restarting => CLOSE_RESTARTING,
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
    let Some(declared) = Declaration::read(cascade, app)? else {
        return Ok(None);
    };
    let listener = tokio::net::TcpListener::bind(declared.requested)
        .await
        .map_err(|source| RemoteError::Bind {
            addr: declared.requested,
            source,
        })?;
    let addr = listener.local_addr().map_err(|source| RemoteError::Bind {
        addr: declared.requested,
        source,
    })?;
    if unspecified(addr) {
        log::warn!(
            "{BIND_KEY} is unspecified ({addr}); no pairing link can be shown until an explicit address is declared"
        );
    }
    let mut also_listeners = Vec::new();
    for requested in &declared.also {
        let bound = match tokio::net::TcpListener::bind(requested).await {
            Ok(listener) => listener.local_addr().map(|at| (at, listener)),
            Err(e) => Err(e),
        };
        match bound {
            Ok((at, listener)) if !unspecified(at) => also_listeners.push((at, listener)),
            Ok((at, _)) => log::warn!("{ALSO_BIND_KEY}: {at} is unspecified; left out"),
            Err(e) => log::warn!("{ALSO_BIND_KEY}: can't listen on {requested}; left out: {e}"),
        }
    }
    let candidates: Vec<SocketAddr> = std::iter::once(addr)
        .chain(also_listeners.iter().map(|(at, _)| *at))
        .collect();
    let server = declared.into_server(addr, candidates, link);
    for (at, listener) in std::iter::once((addr, listener)).chain(also_listeners) {
        let router = server.router.clone();
        let task = tokio::spawn(async move {
            if let Err(e) = serve(listener, router).await {
                log::error!("remote terminal server on {at} stopped: {e}");
            }
        });
        log::info!("remote terminal listening on http://{at}/ (Noise-sealed ws)");
        server.held().push((at, task));
    }
    Ok(Some(server))
}

/// The declared server with no listener up: [`RemoteServer::listen_only`]
/// opens each address once something uses it. The bind and every further
/// address are its candidates, as declared.
pub async fn start_unbound_if_declared<R: Runtime>(
    cascade: &Cascade,
    link: LinkStore,
    app: &AppHandle<R>,
) -> Result<Option<RemoteServer>, RemoteError> {
    let Some(declared) = Declaration::read(cascade, app)? else {
        return Ok(None);
    };
    let addr = declared.requested;
    let candidates: Vec<SocketAddr> = std::iter::once(addr)
        .chain(declared.also.iter().copied())
        .filter(|at| !unspecified(*at))
        .collect();
    Ok(Some(declared.into_server(addr, candidates, link)))
}

/// Everything a declared server is built from, read before any socket is
/// bound.
struct Declaration {
    requested: SocketAddr,
    also: Vec<SocketAddr>,
    origins: Vec<String>,
    limits: SessionLimits,
    admission: Admission,
    framing: Framing,
    rpc: Arc<rpc::Dispatcher>,
    routes: RouteGate,
    removed: Arc<RemovedBook>,
}

impl Declaration {
    fn read<R: Runtime>(
        cascade: &Cascade,
        app: &AppHandle<R>,
    ) -> Result<Option<Self>, RemoteError> {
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
                    key: BIND_KEY,
                    value: bind.value.clone(),
                    reason: e.to_string(),
                })?;
        let also = declared_also_bind(cascade)?;
        let origins = declared_origins(cascade)?;
        // A session opened without a fanout has nothing a viewer can attach to.
        FanoutLimits::declared(cascade)
            .map_err(RemoteError::Fanout)?
            .ok_or(RemoteError::Undeclared {
                key: fanout::RING_BYTES_KEY,
            })?;
        let limits = SessionLimits::declared(cascade)?;
        let admission = Admission::declared(cascade)?;
        let max_frame = declared_max_frame(cascade)?;
        let buckets = declared_buckets(cascade)?;
        let keystrokes = declared_keystrokes(cascade, &buckets)?;
        let rpc = Arc::new(rpc::Dispatcher::declared(cascade, app)?);
        Ok(Some(Self {
            requested,
            also,
            origins,
            limits,
            admission,
            framing: Framing {
                max_frame,
                buckets,
                keystrokes,
            },
            rpc,
            routes: route_gate(app),
            removed: super::removed::of(app),
        }))
    }

    /// `candidates` are admitted as same-origin pages too, as each is its own
    /// origin.
    fn into_server(
        self,
        addr: SocketAddr,
        candidates: Vec<SocketAddr>,
        link: LinkStore,
    ) -> RemoteServer {
        let mut origins = self.origins;
        origins.extend(
            candidates
                .iter()
                .filter(|at| !unspecified(**at))
                .map(|at| format!("http://{at}")),
        );
        let shared = Shared::new(
            link,
            OriginAllowList::new(origins),
            self.limits,
            self.admission,
            self.framing,
            self.rpc,
            Books {
                routes: Some(self.routes),
                removed: self.removed,
            },
        );
        RemoteServer {
            addr,
            candidates,
            listeners: Mutex::new(Vec::new()),
            router: router(shared.clone()),
            shared,
        }
    }
}

/// Binds `at`, waiting out a listener this process is still letting go of.
async fn bind_settled(at: SocketAddr) -> std::io::Result<tokio::net::TcpListener> {
    let deadline = tokio::time::Instant::now() + REBIND_WAIT;
    loop {
        match tokio::net::TcpListener::bind(at).await {
            Err(e)
                if e.kind() == std::io::ErrorKind::AddrInUse
                    && tokio::time::Instant::now() < deadline =>
            {
                tokio::time::sleep(REBIND_RETRY).await;
            }
            other => return other,
        }
    }
}

/// Blank or absent is none. An entry that is not a socket address is a wrong declaration and
/// refuses the start, unlike one that is merely not bindable right now.
fn declared_also_bind(cascade: &Cascade) -> Result<Vec<SocketAddr>, RemoteError> {
    let Some(listed) = cascade
        .resolve_optional::<String>(ALSO_BIND_KEY)
        .map_err(RemoteError::Config)?
    else {
        return Ok(Vec::new());
    };
    listed
        .value
        .split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            entry
                .parse()
                .map_err(|e: std::net::AddrParseError| RemoteError::InvalidBind {
                    key: ALSO_BIND_KEY,
                    value: entry.to_owned(),
                    reason: e.to_string(),
                })
        })
        .collect()
}

/// The listener a connection arrived on: which of this desktop's networks it
/// came over.
#[derive(Debug, Clone, Copy)]
pub(super) struct Arrived(pub(super) SocketAddr);

/// Serves with each connection's peer address, which the handshake gate
/// charges per source, and the address it arrived on, which the device's
/// chosen networks are checked against.
pub(super) async fn serve(
    listener: tokio::net::TcpListener,
    router: Router,
) -> std::io::Result<()> {
    let arrived = listener.local_addr()?;
    axum::serve(
        listener,
        router
            .layer(axum::Extension(Arrived(arrived)))
            .into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
}

/// Every key is required once a bind is declared: an absent cap would be a
/// compiled one.
pub(super) fn declared_gate(cascade: &Cascade) -> Result<HandshakeGate, RemoteError> {
    let window = positive(cascade, HANDSHAKE_WINDOW_SECS_KEY)?;
    let window = u64::try_from(window).map_err(|_| RemoteError::InvalidLimit {
        key: HANDSHAKE_WINDOW_SECS_KEY,
        value: window.to_string(),
        reason: "exceeds the largest duration",
    })?;
    Ok(HandshakeGate::new(HandshakeLimits {
        pending: positive(cascade, PENDING_HANDSHAKES_KEY)?,
        per_source: positive(cascade, HANDSHAKES_PER_SOURCE_KEY)?,
        window: Duration::from_secs(window),
    }))
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Buckets {
    One(usize),
    Many(Vec<usize>),
    Listed(String),
}

/// An array or one comma-separated string of decimal plaintext sizes; a single size arrives as
/// an integer once the environment layer infers it.
pub(super) fn declared_buckets(cascade: &Cascade) -> Result<RecordBuckets, RemoteError> {
    let declared = cascade
        .resolve_optional::<Buckets>(RECORD_BUCKETS_KEY)
        .map_err(RemoteError::Config)?
        .ok_or(RemoteError::Undeclared {
            key: RECORD_BUCKETS_KEY,
        })?
        .value;
    let (sizes, value) = match declared {
        Buckets::One(size) => (vec![size], size.to_string()),
        Buckets::Many(sizes) => {
            let value = format!("{sizes:?}");
            (sizes, value)
        }
        Buckets::Listed(text) => {
            let sizes = text
                .split(',')
                .map(|entry| entry.trim().parse::<usize>())
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| RemoteError::InvalidLimit {
                    key: RECORD_BUCKETS_KEY,
                    value: text.clone(),
                    reason: "every entry must be a decimal byte count",
                })?;
            (sizes, text)
        }
    };
    RecordBuckets::new(sizes).map_err(|source| RemoteError::InvalidBuckets { value, source })
}

/// Every key is required once a bind is declared: a missing one would be a compiled tick.
pub(super) fn declared_keystrokes(
    cascade: &Cascade,
    buckets: &RecordBuckets,
) -> Result<KeystrokePolicy, RemoteError> {
    let millis = |key| {
        let n = positive(cascade, key)?;
        u64::try_from(n).map_err(|_| RemoteError::InvalidLimit {
            key,
            value: n.to_string(),
            reason: "exceeds the largest duration",
        })
    };
    KeystrokePolicy::from_millis(
        millis(KEYSTROKE_TICK_KEY)?,
        millis(KEYSTROKE_CHAFF_MIN_KEY)?,
        millis(KEYSTROKE_CHAFF_MAX_KEY)?,
        positive(cascade, KEYSTROKE_RECORD_KEY)?,
        buckets,
    )
    .map_err(RemoteError::InvalidKeystrokes)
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
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    axum::Extension(Arrived(arrived)): axum::Extension<Arrived>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    upgrade(
        shared,
        (peer, arrived),
        &headers,
        ws,
        WS_PATH,
        |socket, shared, revocation| {
            terminal::serve_authenticated(socket, shared.limits.clone(), revocation)
        },
    )
}

/// The one admission path every endpoint takes: the handshake gate, Origin,
/// the Noise handshake and the uniform refusal, then `serve` over the sealed
/// link. `peer` is who dialled; `arrived` is the listener it reached.
pub(super) fn upgrade<S, F>(
    shared: Arc<Shared>,
    (peer, arrived): (SocketAddr, SocketAddr),
    headers: &HeaderMap,
    ws: WebSocketUpgrade,
    path: &'static str,
    serve: S,
) -> Response
where
    S: FnOnce(SealedSocket, Arc<Shared>, Revocation) -> F + Send + 'static,
    F: Future<Output = ()> + Send + 'static,
{
    log::info!("remote: {path} connect from {peer} on {arrived}");
    // Taken before the upgrade completes, so a connection counts from the
    // moment it can hold a socket.
    let permit = shared
        .admission
        .gate
        .enter(peer.ip(), Instant::now())
        .map_err(|refusal| {
            log::warn!("remote terminal refused a handshake from {peer}: {refusal}");
        })
        .ok();
    // Checked after the upgrade, never answered with an HTTP status, so a
    // refused Origin or gate looks identical to a refused handshake.
    let origin_allowed = shared.origins.allows(headers.get(ORIGIN));
    // One WebSocket message is one Noise message, so nothing larger is ever
    // legitimate, before admission or after.
    ws.max_write_buffer_size(shared.max_frame)
        .max_message_size(MAX_NOISE_MESSAGE)
        .max_frame_size(MAX_NOISE_MESSAGE)
        .on_upgrade(move |socket| {
            admission(
                socket,
                shared,
                (permit, origin_allowed),
                arrived,
                path,
                serve,
            )
        })
}

async fn admission<S, F>(
    mut socket: WebSocket,
    shared: Arc<Shared>,
    (permit, origin_allowed): (Option<HandshakePermit>, bool),
    arrived: SocketAddr,
    path: &'static str,
    serve: S,
) where
    S: FnOnce(SealedSocket, Arc<Shared>, Revocation) -> F,
    F: Future<Output = ()>,
{
    let gated = permit.is_none();
    let started = Instant::now();
    let admitted = if permit.is_some() && origin_allowed {
        tokio::time::timeout(
            AUTH_TIMEOUT,
            handshake(&mut socket, &shared, path, |device| {
                shared.on_route(arrived, device)
            }),
        )
        .await
        .ok()
        .flatten()
    } else {
        None
    };
    // The slot bounds unadmitted handshakes only: an admitted link, or one
    // about to be told it was refused, no longer holds it.
    drop(permit);
    let Some(Handshaken {
        session,
        mut epoch,
        pair,
        parked,
        removed,
    }) = admitted
    else {
        // The wire refusal is uniform by design; only this desktop-local line
        // may say which check refused.
        let why = if gated {
            "handshake gate"
        } else if !origin_allowed {
            "origin"
        } else {
            "noise handshake"
        };
        log::warn!("remote: {path} admission refused: {why}");
        let close = Message::Close(Some(CloseFrame {
            code: CLOSE_REJECTED,
            reason: REJECTED_REASON.into(),
        }));
        // A peer that already hung up has nothing left to be told.
        let _ = socket.send(close).await;
        // A refusal the peer never reads is the same as none: this socket is
        // let go only once the peer has stopped talking, so nothing it sent
        // can still be unread when it does.
        link::settle(&mut socket).await;
        return;
    };
    if let Some((psk, deadline)) = pair {
        let public = *session.remote_static();
        let label = session.device_label().unwrap_or_default().to_owned();
        let (Ok(print), Ok(code)) = (fingerprint(&public), match_code(session.handshake_hash()))
        else {
            return;
        };
        // Listed before ADMIT, so the panel can ask the moment the phone waits.
        let asked = super::requests::ask(label.clone(), print, code);
        log::info!("remote: {label} scanned the code and waits for the owner");
        let mut link = SealedSocket::new(
            socket,
            session,
            shared.max_frame,
            shared.buckets.clone(),
            shared.keystrokes,
        );
        let wait = async {
            if link.admit().await.is_err() {
                return Waited::Gone;
            }
            await_owner(&shared, &mut link, epoch, psk, public, label, asked).await
        };
        match deadline.until(wait).await {
            Waited::Answered(close) => link.close(close).await,
            Waited::PhoneClosed => link.finish().await,
            Waited::Gone => {}
        }
        return;
    }
    if removed {
        log::info!("remote: {path} an unpaired phone proved its key and is told it was removed");
        let (code, reason) = CLOSE_REMOVED;
        let close = Message::Close(Some(CloseFrame {
            code,
            reason: reason.into(),
        }));
        // A peer that already hung up has nothing left to be told.
        let _ = socket.send(close).await;
        link::settle(&mut socket).await;
        return;
    }
    if parked {
        let public = *session.remote_static();
        match park(&shared, epoch, &public, (started + park_bound(), arrived)).await {
            Unparked::Admit {
                fresh,
                #[cfg(test)]
                woken,
            } => {
                #[cfg(test)]
                shared.park_saw(
                    &public,
                    if woken {
                        ParkSeen::LetInByResume
                    } else {
                        ParkSeen::LetInUnwaited
                    },
                );
                log::info!("remote: {path} a parked phone is let in on resume");
                shared.authenticated(&public);
                epoch = fresh;
            }
            outcome => {
                #[cfg(test)]
                shared.park_saw(
                    &public,
                    match outcome {
                        Unparked::StillPaused => ParkSeen::HeldToTheBound,
                        Unparked::Removed => ParkSeen::Removed,
                        Unparked::Ended => ParkSeen::Ended,
                        Unparked::Admit { .. } => {
                            unreachable!("an admitted phone is served by the arm above")
                        }
                    },
                );
                // Only a phone that proved its key reaches here, so it may be told the desktop
                // is paused, or that it was unpaired: the post-admission close tells it the same.
                let (code, reason) = match outcome {
                    Unparked::StillPaused => CLOSE_PAUSED,
                    Unparked::Removed => CLOSE_REMOVED,
                    Unparked::Admit { .. } | Unparked::Ended => (CLOSE_REJECTED, REJECTED_REASON),
                };
                let close = Message::Close(Some(CloseFrame {
                    code,
                    reason: reason.into(),
                }));
                // A peer that already hung up has nothing left to be told.
                let _ = socket.send(close).await;
                link::settle(&mut socket).await;
                return;
            }
        }
    }
    let revocation = Revocation {
        shared: shared.clone(),
        device: *session.remote_static(),
        epoch,
        arrived,
    };
    let device = revocation.device().map_or_else(
        || "unenrolled".to_owned(),
        |(id, label)| format!("{id} {label}"),
    );
    log::info!("remote: {path} admitted: {device}");
    let mut link = SealedSocket::new(
        socket,
        session,
        shared.max_frame,
        shared.buckets.clone(),
        shared.keystrokes,
    );
    // ADMIT is the phone's only proof it was admitted; a phone that cannot take it is gone.
    if link.admit().await.is_err() {
        log::debug!("remote terminal: an admitted phone could not be told so");
        return;
    }
    serve(link, shared, revocation).await;
}

/// A handshake that opened. `pair` holds the offer a PAIR proved: that phone is
/// enrolled only once the owner allows it.
struct Handshaken {
    session: Session,
    epoch: watch::Receiver<u64>,
    pair: Option<([u8; PSK_LEN], PairDeadline)>,
    /// A RESUME to a paused desktop: proven, held unadmitted by [`park`].
    parked: bool,
    /// A RESUME that proved a key unpaired here: told so, never admitted.
    removed: bool,
}

trait HandshakePeer {
    fn now(&self) -> SystemTime;
    async fn read(&mut self) -> Option<Vec<u8>>;
    async fn reply(&mut self, reply: Vec<u8>) -> Option<()>;
}

impl HandshakePeer for WebSocket {
    fn now(&self) -> SystemTime {
        SystemTime::now()
    }
    async fn read(&mut self) -> Option<Vec<u8>> {
        next_binary(self).await
    }
    async fn reply(&mut self, reply: Vec<u8>) -> Option<()> {
        self.send(Message::Binary(reply.into())).await.ok()
    }
}

/// Message 1, the enrollment or offer check, message 2, then CONFIRM. Nothing
/// is admitted, and no offer consumed, until CONFIRM opens.
///
/// A RESUME naming an unknown key, a removed one, or a device on a network it
/// did not choose is answered like any other until CONFIRM, then refused with
/// the uniform close: a phone learns nothing it has not proved.
async fn handshake(
    socket: &mut impl HandshakePeer,
    shared: &Shared,
    path: &str,
    on_route: impl FnOnce(Option<&str>) -> Result<(), crate::phone_link::OffRoute>,
) -> Option<Handshaken> {
    let hello = socket.read().await?;
    let now = socket.now();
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
    let claimed = *responder.initiator_static();
    // A hello alone proves nothing: a recording replays it. So every RESUME is
    // answered the same way up to CONFIRM, whatever it names, and only the
    // phone that then proves the key learns anything: that it was removed.
    // Refusing an unknown or off-network key before the reply, and replying to a
    // removed one, would tell a replayer which keys this desktop once knew.
    let mut removed = false;
    let mut refused = false;
    let resumed = match responder.mode() {
        Mode::Resume => match shared.resume(&claimed, now) {
            Some(resumed) => Some(resumed),
            None if shared.removed_here(&claimed) => {
                removed = true;
                None
            }
            None => {
                refused = true;
                None
            }
        },
        Mode::Pair => None,
    };
    let device = match &resumed {
        Some(_) => Some(shared.device_id(&claimed)?),
        None => None,
    };
    // A removed phone has no networks of its own, and is told only what its proof earns.
    if !removed && !refused {
        if let Err(why) = on_route(device.as_deref()) {
            log::warn!("remote: {path} admission refused: {why}");
            // A pairing hello already proved the shown code, so it may be refused here.
            resumed.as_ref()?;
            refused = true;
        }
    }
    let parked = resumed.as_ref().is_some_and(|r| r.parked);
    let resumed = resumed.map(|r| r.epoch).filter(|_| !refused);
    // Only a RESUME reaching here named a phone that is enrolled now, on its own network.
    let enrolled = resumed.is_some();
    let (awaiting, reply) = responder.respond().ok()?;
    socket.reply(reply).await?;
    let confirm = socket.read().await?;
    let session = match awaiting.admit(&confirm) {
        Ok(session) => session,
        Err(_) => {
            if enrolled {
                shared.confirm_rejected(&claimed);
            }
            return None;
        }
    };
    if refused {
        return None;
    }
    if let Some(epoch) = resumed {
        // Only a proved RESUME, never Allow or a hello, confirms the grant.
        if let Err(e) = shared.store().note_resume(device.as_deref()?) {
            log::warn!("remote: could not save the first connection: {e}");
        }
        shared.authenticated(&claimed);
        if parked {
            // Proven, so its failure count clears; but it is held, and the row says why.
            shared.faulted(&claimed, FaultKind::DesktopPaused, now);
        }
        return Some(Handshaken {
            session,
            epoch,
            pair: None,
            parked,
            removed: false,
        });
    }
    if removed {
        return Some(Handshaken {
            session,
            epoch: shared.epoch.subscribe(),
            pair: None,
            parked: false,
            removed: true,
        });
    }
    let psk = offer?;
    // A stale offer follows the same uniform pre-ADMIT close as every refusal.
    let (epoch, deadline) = shared.pair_wait(&psk, socket.now())?;
    Some(Handshaken {
        session,
        epoch,
        pair: Some((psk, deadline)),
        parked: false,
        removed: false,
    })
}

/// A RESUME that named an enrolled phone: what it waits on, and whether the
/// desktop was paused when it arrived.
struct Resumed {
    epoch: watch::Receiver<u64>,
    parked: bool,
}

/// How a parked phone's wait ended.
enum Unparked {
    /// The desktop resumed; serve it under this fresh subscription.
    Admit {
        fresh: watch::Receiver<u64>,
        /// The dial waited for the Resume, rather than finding the pause already lifted.
        #[cfg(test)]
        woken: bool,
    },
    /// Still paused at the bound; the phone is told so and dials again.
    StillPaused,
    /// Stopped, or its network taken away, meanwhile.
    Ended,
    /// Unpaired meanwhile: revoked, expired, or a new desktop key.
    Removed,
}

/// Holds a phone that proved its key to a paused desktop, unadmitted and served
/// nothing, until the desktop resumes or `until` passes. The phone redials as
/// soon as it is told it is still paused, so one dial is always waiting here
/// and a Resume admits it with no tap on the phone. The bound sits inside the
/// phone's own handshake bound, which counts the same wait. Unpairing the
/// phone ends the wait at once and tells it it was removed; taking away the
/// network it waits on ends it with the uniform refusal. Either way its paused
/// redials stop there.
async fn park(
    shared: &Shared,
    mut epoch: watch::Receiver<u64>,
    public: &[u8; KEY_LEN],
    (until, arrived): (Instant, SocketAddr),
) -> Unparked {
    #[cfg(test)]
    let mut waited = false;
    loop {
        if shared.stopped.load(Ordering::SeqCst) {
            return Unparked::Ended;
        }
        let Some(id) = shared.device_id(public) else {
            return Unparked::Removed;
        };
        if let Err(why) = shared.on_route(arrived, Some(&id)) {
            log::warn!("remote: a held phone is let go: {why}");
            return Unparked::Ended;
        }
        {
            let store = shared.store();
            if !Shared::device_live(&store, public, SystemTime::now()) {
                return Unparked::Removed;
            }
            if !shared.paused.load(Ordering::SeqCst) {
                return shared.admit_epoch(&store).map_or(Unparked::Ended, |fresh| {
                    Unparked::Admit {
                        fresh,
                        #[cfg(test)]
                        woken: waited,
                    }
                });
            }
            // Under the store lock the pause flips under, so a Resume a test sends after
            // seeing this reaches the `changed` below. Once a dial, so each dial's wait
            // counts once.
            #[cfg(test)]
            if !waited {
                shared.park_saw(public, ParkSeen::Waiting);
                waited = true;
            }
        }
        tokio::select! {
            changed = epoch.changed() => {
                if changed.is_err() {
                    return Unparked::Ended;
                }
            }
            () = tokio::time::sleep_until(until.into()) => return Unparked::StillPaused,
        }
    }
}

/// How a held phone's latest wait in [`park`] stands. Tests read it to wait for the
/// hold and to tell a Resume's wake from the bound running out. `park` records
/// [`ParkSeen::Waiting`]; the admission records the end once it acts on what `park`
/// handed back, so that end is already certain. A connection task dropped mid-wait
/// records no end: its last record stays `Waiting`.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ParkSeen {
    /// Proven, held, and waiting on a Resume or the bound.
    Waiting,
    /// Waiting, then let in when a Resume woke the wait.
    LetInByResume,
    /// Let in with no wait: the pause had lifted before the first check.
    LetInUnwaited,
    /// The bound ran out first; the phone is told it is still paused.
    HeldToTheBound,
    /// Unpaired before or during the wait; the phone is told it was removed.
    Removed,
    /// Stopped, or its network taken away; the phone gets the uniform refusal.
    Ended,
}

/// What [`park`] has recorded for one phone, for tests only: how many of its dials have
/// waited, and the newest record. The count keeps a wait seen after its end has become the
/// newest record, so a test task that looks late still finds the hold it waited for.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ParkLog {
    pub(crate) waits: usize,
    pub(crate) latest: ParkSeen,
}

#[cfg(test)]
impl ParkLog {
    /// Adds `seen` to `public`'s log in `book`.
    pub(crate) fn record(
        book: &mut HashMap<[u8; KEY_LEN], ParkLog>,
        public: &[u8; KEY_LEN],
        seen: ParkSeen,
    ) {
        let waited = usize::from(seen == ParkSeen::Waiting);
        book.entry(*public)
            .and_modify(|log| {
                log.waits += waited;
                log.latest = seen;
            })
            .or_insert(ParkLog {
                waits: waited,
                latest: seen,
            });
    }
}

/// How long a paused desktop holds a proven phone before telling it it is still
/// paused: two thirds of the admission bound the phone was handed, so the
/// phone's own count of the same handshake, which began a round trip earlier,
/// has room left to read the answer.
fn park_bound() -> Duration {
    AUTH_TIMEOUT * 2 / 3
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
    const FILTERS: [(&str, &str); 8] = [
        ("HYLLA_REMOTE_TERMINAL__OSC_SELECTORS", "0,2,8"),
        ("HYLLA_REMOTE_TERMINAL__OSC_MAX_BYTES", "4096"),
        ("HYLLA_REMOTE_TERMINAL__REPLY_HOLD_MAX", "64"),
        ("HYLLA_REMOTE_TERMINAL__TYPING_HOLD_MS", "400"),
        ("HYLLA_REMOTE_TERMINAL__TYPING_WAIT_LIMIT_MS", "10000"),
        ("HYLLA_REMOTE_TERMINAL__TYPING_QUEUE_MAX", "256"),
        ("HYLLA_REMOTE_TERMINAL__REPAINT_HOLD_MS", "100"),
        ("HYLLA_REMOTE_TERMINAL__REPAINT_WAIT_LIMIT_MS", "2000"),
    ];
    /// The failed-authentication limit last, so a test can swap or drop it
    /// without disturbing the three before it.
    const GATE: [(&str, &str); 4] = [
        ("HYLLA_REMOTE_TERMINAL__PENDING_HANDSHAKES", "8"),
        ("HYLLA_REMOTE_TERMINAL__HANDSHAKES_PER_SOURCE", "64"),
        ("HYLLA_REMOTE_TERMINAL__HANDSHAKE_WINDOW_SECS", "60"),
        ("HYLLA_REMOTE_TERMINAL__FAILED_AUTHS_BEFORE_REVOKE", "3"),
    ];
    const BUCKETS: (&str, &str) = ("HYLLA_REMOTE_TERMINAL__RECORD_BUCKETS", "64,256,1024,65519");
    /// The record size last, so a test can swap it.
    const PACING: [(&str, &str); 4] = [
        ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_TICK_MS", "1"),
        ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_CHAFF_MIN_MS", "2"),
        ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_CHAFF_MAX_MS", "5"),
        ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_RECORD_BYTES", "256"),
    ];

    fn declared(extra: &[(&str, &str)]) -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(Layer::from_pairs(
            [
                ("HYLLA_REMOTE_TERMINAL__BIND", "127.0.0.1:0"),
                ("HYLLA_REMOTE_TERMINAL__COMMANDS", "pty_list_shells"),
                ("HYLLA_REMOTE_TERMINAL__OUTBOUND_FRAMES", "256"),
                ("HYLLA_REMOTE_TERMINAL__MAX_FRAME_BYTES", "4194304"),
                ("HYLLA_REMOTE_TERMINAL__REPLY_PART_BYTES", "262144"),
                ("HYLLA_REMOTE_TERMINAL__HELD_REPLY_BYTES", "67108864"),
                ("HYLLA_REMOTE_TERMINAL__BOARD_START_WAIT_MS", "60000"),
                ("HYLLA_REMOTE_TERMINAL__HELD_REPLY_IDLE_MS", "60000"),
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

    /// A further address serves the same desktop and rides in the link after the bind; one
    /// this machine does not hold is left out and logged, and the link still starts.
    #[tokio::test]
    async fn a_further_address_is_served_and_listed_and_one_that_cannot_bind_is_left_out() {
        let _fresh = testing::fresh();
        super::super::log_capture::install();
        let whole = [
            &FANOUT[..],
            &FILTERS[..],
            &GATE[..],
            &[BUCKETS],
            &PACING[..],
        ]
        .concat();
        let also = (
            "HYLLA_REMOTE_TERMINAL__ALSO_BIND",
            "[::1]:0, 192.0.2.1:4960",
        );
        let server = testing::serve(
            &declared(&[&whole[..], &[also]].concat()),
            &super::super::mock_app_handle(),
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let shown = testing::pairing_link(&server);
        let listed: Vec<SocketAddr> = shown.addrs().collect();
        let further = listed.get(1).copied().expect("a further address");
        let via_further = PairingLink::new(
            further,
            *shown.desktop_key(),
            shown.secret().clone(),
            shown.handshake_timeout(),
        )
        .expect("a link naming the further address");
        let paired = testing::Phone::try_pair(
            &via_further,
            StaticKeypair::generate().expect("a phone key"),
            WS_PATH,
        )
        .await
        .is_ok();
        let logged = super::super::log_capture::take()
            .iter()
            .any(|l| l.starts_with("WARN") && l.contains("192.0.2.1:4960"));
        let unparsable = refusal(&declared(
            &[
                &whole[..],
                &[("HYLLA_REMOTE_TERMINAL__ALSO_BIND", "tailnet")],
            ]
            .concat(),
        ))
        .await;

        assert_eq!(
            (
                listed.len(),
                listed[0] == server.addr(),
                further.ip() == std::net::Ipv6Addr::LOCALHOST,
                paired,
                logged,
                unparsable.starts_with(ALSO_BIND_KEY),
            ),
            (2, true, true, true, true, true),
            "{listed:?} {unparsable}"
        );
    }

    #[tokio::test]
    async fn a_declared_bind_without_the_session_bounds_is_refused_at_start() {
        let _fresh = testing::fresh();
        let no_fanout = refusal(&declared(&[&FILTERS[..], &GATE[..]].concat())).await;
        let no_filters = refusal(&declared(&[&FANOUT[..], &GATE[..]].concat())).await;
        let no_gate = refusal(&declared(&[&FANOUT[..], &FILTERS[..], &GATE[1..]].concat())).await;
        let zero_window = refusal(&declared(
            &[
                &FANOUT[..],
                &FILTERS[..],
                &GATE[..2],
                &[("HYLLA_REMOTE_TERMINAL__HANDSHAKE_WINDOW_SECS", "0")],
            ]
            .concat(),
        ))
        .await;
        assert_eq!(
            (
                no_gate.contains(PENDING_HANDSHAKES_KEY),
                zero_window.contains(HANDSHAKE_WINDOW_SECS_KEY),
            ),
            (true, true),
            "{no_gate}\n{zero_window}"
        );
        let bad_selector = refusal(&declared(
            &[
                &FANOUT[..],
                &FILTERS[1..],
                &GATE[..],
                &[("HYLLA_REMOTE_TERMINAL__OSC_SELECTORS", "0,x")],
            ]
            .concat(),
        ))
        .await;
        let zero_hold = refusal(&declared(
            &[
                &FANOUT[..],
                &FILTERS[..2],
                &FILTERS[3..],
                &GATE[..],
                &[("HYLLA_REMOTE_TERMINAL__REPLY_HOLD_MAX", "0")],
            ]
            .concat(),
        ))
        .await;
        // The typing hold is a declaration like any other: absent is not zero
        // and zero is not a bound.
        let no_typing_hold =
            refusal(&declared(&[&FANOUT[..], &FILTERS[..3], &GATE[..]].concat())).await;
        let zero_typing_hold = refusal(&declared(
            &[
                &FANOUT[..],
                &FILTERS[..3],
                &GATE[..],
                &[("HYLLA_REMOTE_TERMINAL__TYPING_HOLD_MS", "0")],
            ]
            .concat(),
        ))
        .await;
        // How long a held-off side resends is the user's to set, exactly like
        // the hold itself: absent is not a default and zero is not a bound.
        let no_wait_limit =
            refusal(&declared(&[&FANOUT[..], &FILTERS[..4], &GATE[..]].concat())).await;
        let zero_wait_limit = refusal(&declared(
            &[
                &FANOUT[..],
                &FILTERS[..4],
                &GATE[..],
                &[("HYLLA_REMOTE_TERMINAL__TYPING_WAIT_LIMIT_MS", "0")],
            ]
            .concat(),
        ))
        .await;
        // A queue with no count is unbounded in bytes however tight its clock;
        // declaring it is the user's, exactly as the two above are.
        let no_queue_max =
            refusal(&declared(&[&FANOUT[..], &FILTERS[..5], &GATE[..]].concat())).await;
        let zero_queue_max = refusal(&declared(
            &[
                &FANOUT[..],
                &FILTERS[..5],
                &GATE[..],
                &[("HYLLA_REMOTE_TERMINAL__TYPING_QUEUE_MAX", "0")],
            ]
            .concat(),
        ))
        .await;
        // How long a program must be given to read the taller size depends on
        // the program, so it is the user's: absent and zero are both refused.
        let no_repaint_hold =
            refusal(&declared(&[&FANOUT[..], &FILTERS[..6], &GATE[..]].concat())).await;
        let zero_repaint_hold = refusal(&declared(
            &[
                &FANOUT[..],
                &FILTERS[..6],
                &GATE[..],
                &[("HYLLA_REMOTE_TERMINAL__REPAINT_HOLD_MS", "0")],
            ]
            .concat(),
        ))
        .await;
        assert_eq!(
            (
                no_repaint_hold.contains(super::super::share::REPAINT_HOLD_KEY),
                zero_repaint_hold.contains(super::super::share::REPAINT_HOLD_KEY),
            ),
            (true, true),
            "{no_repaint_hold}\n{zero_repaint_hold}"
        );
        // How long a late program may hold the taller size is the user's too.
        // A limit under the hold is refused by name, never cut to the hold.
        let no_repaint_wait =
            refusal(&declared(&[&FANOUT[..], &FILTERS[..7], &GATE[..]].concat())).await;
        let repaint_wait_under_hold = refusal(&declared(
            &[
                &FANOUT[..],
                &FILTERS[..7],
                &GATE[..],
                &[("HYLLA_REMOTE_TERMINAL__REPAINT_WAIT_LIMIT_MS", "99")],
            ]
            .concat(),
        ))
        .await;
        assert_eq!(
            (
                no_repaint_wait.contains(super::super::share::REPAINT_WAIT_LIMIT_KEY),
                repaint_wait_under_hold.contains(super::super::share::REPAINT_WAIT_LIMIT_KEY),
                repaint_wait_under_hold.contains("99"),
            ),
            (true, true, true),
            "{no_repaint_wait}\n{repaint_wait_under_hold}"
        );
        let whole = whole().await;
        assert_eq!(
            (
                no_queue_max.contains(super::super::share::TYPING_QUEUE_MAX_KEY),
                zero_queue_max.contains(super::super::share::TYPING_QUEUE_MAX_KEY),
                no_fanout.contains("remote_terminal.replay_ring_bytes"),
                no_filters.contains("remote_terminal.osc_selectors"),
                bad_selector.contains("remote_terminal.osc_selectors"),
                zero_hold.contains("remote_terminal.reply_hold_max"),
                no_typing_hold.contains(super::super::share::TYPING_HOLD_KEY),
                zero_typing_hold.contains(super::super::share::TYPING_HOLD_KEY),
                no_wait_limit.contains(super::super::share::TYPING_WAIT_LIMIT_KEY),
                zero_wait_limit.contains(super::super::share::TYPING_WAIT_LIMIT_KEY),
                matches!(whole, Ok(Some(_))),
            ),
            (
                true, true, true, true, true, true, true, true, true, true, true,
            ),
            "{no_queue_max}\n{zero_queue_max}\n{no_fanout}\n{no_filters}\n{bad_selector}\n{zero_hold}\n{no_typing_hold}\n{zero_typing_hold}\n{no_wait_limit}\n{zero_wait_limit}\n{whole:?}"
        );
    }

    async fn unbound(dir: &std::path::Path) -> RemoteServer {
        let cascade = declared(
            &[
                &FANOUT[..],
                &FILTERS[..],
                &GATE[..],
                &[BUCKETS],
                &PACING[..],
            ]
            .concat(),
        );
        start_unbound_if_declared(
            &cascade,
            testing::store_in(dir),
            &super::super::mock_app_handle(),
        )
        .await
        .unwrap()
        .unwrap()
    }

    #[tokio::test]
    async fn pruning_only_an_offer_wakes_the_waiter_at_expiry() {
        let _fresh = testing::fresh();
        let dir = tempfile::tempdir().unwrap();
        let server = unbound(dir.path()).await;
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
        let shown = server.pairing(now).unwrap();
        let link = PairingLink::parse(&shown.link()).unwrap();
        let (epoch, _) = server
            .shared
            .pair_wait(link.secret().as_bytes(), now)
            .unwrap();
        server
            .prune_expired(now + Duration::from_secs(599))
            .unwrap();
        assert!(!epoch.has_changed().unwrap());
        server
            .prune_expired(now + Duration::from_secs(600))
            .unwrap();
        assert!(epoch.has_changed().unwrap());
    }

    #[tokio::test]
    async fn a_confirm_after_rotation_or_expiry_cannot_start_a_wait() {
        let _fresh = testing::fresh();
        let dir = tempfile::tempdir().unwrap();
        let server = unbound(dir.path()).await;
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
        let shown = server.pairing(now).unwrap();
        let link = PairingLink::parse(&shown.link()).unwrap();
        let secret = link.secret().as_bytes();
        assert!(server
            .shared
            .pair_wait(secret, shown.expires_at())
            .is_none());
        server.rotate().unwrap();
        server.pairing(now).unwrap();
        assert!(server.shared.pair_wait(secret, now).is_none());
    }

    #[tokio::test]
    async fn an_elapsed_pair_deadline_ends_a_pending_answer_without_a_prune() {
        let elapsed = tokio::time::Instant::now() - Duration::from_secs(1);
        let mut wait = std::pin::pin!(PairDeadline(elapsed).until(std::future::pending()));
        let result =
            std::future::poll_fn(|cx| std::task::Poll::Ready(wait.as_mut().poll(cx))).await;
        assert!(matches!(
            result,
            std::task::Poll::Ready(Waited::Answered(CLOSE_REVOKED))
        ));
    }

    #[tokio::test]
    async fn only_a_proved_on_route_resume_marks_the_grant_seen_at_hello() {
        use hylla_remote_link::handshake::Initiator;
        struct Peer<'a> {
            hello: Option<Vec<u8>>,
            phone: Option<Initiator>,
            confirm: Option<Vec<u8>>,
            replace: Option<&'a dyn Fn()>,
            corrupt: bool,
            now: SystemTime,
        }
        impl HandshakePeer for Peer<'_> {
            fn now(&self) -> SystemTime {
                self.now
            }
            async fn read(&mut self) -> Option<Vec<u8>> {
                self.hello.take().or_else(|| self.confirm.take())
            }
            async fn reply(&mut self, reply: Vec<u8>) -> Option<()> {
                let (_, mut confirm) = self.phone.take()?.read_reply(&reply).ok()?;
                if self.corrupt {
                    confirm[0] ^= 1;
                }
                if let Some(replace) = self.replace {
                    replace();
                }
                self.confirm = Some(confirm);
                Some(())
            }
        }
        let _fresh = testing::fresh();
        let dir = tempfile::tempdir().unwrap();
        let server = unbound(dir.path()).await;
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
        let phone = StaticKeypair::generate().unwrap();
        let grant = || {
            let link = PairingLink::parse(&server.pairing(now).unwrap().link()).unwrap();
            server
                .shared
                .enroll(link.secret().as_bytes(), phone.public(), "phone", now)
                .unwrap();
        };
        grant();
        let desktop = *server.shared.store().keypair().public();
        for (corrupt, refused, replaced) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
            (false, false, false),
        ] {
            let (initiator, hello) =
                Initiator::resume(&phone, &desktop, WS_PATH.as_bytes()).unwrap();
            let mut peer = Peer {
                hello: Some(hello),
                phone: Some(initiator),
                confirm: None,
                replace: replaced.then_some(&grant),
                corrupt,
                now,
            };
            let arrived = server.addr();
            let result = handshake(&mut peer, &server.shared, WS_PATH, |_| {
                if refused {
                    Err(crate::phone_link::OffRoute::Unrouted { arrived })
                } else {
                    Ok(())
                }
            })
            .await;
            if corrupt || refused {
                assert!(result.is_none());
            }
            assert_eq!(
                server.pairing(now).unwrap().devices()[0].has_resumed,
                Some(!corrupt && !refused && !replaced)
            );
        }
    }

    async fn whole() -> Result<Option<testing::Served>, RemoteError> {
        testing::serve(
            &declared(
                &[
                    &FANOUT[..],
                    &FILTERS[..],
                    &GATE[..],
                    &[BUCKETS],
                    &PACING[..],
                ]
                .concat(),
            ),
            &super::super::mock_app_handle(),
        )
        .await
    }

    #[tokio::test]
    async fn record_buckets_are_required_once_a_bind_is_declared_and_refused_when_unusable() {
        let _fresh = testing::fresh();
        let with = |buckets: &[(&str, &str)]| {
            declared(&[&FANOUT[..], &FILTERS[..], &GATE[..], &PACING[..], buckets].concat())
        };
        let absent = refusal(&with(&[])).await;
        let not_decimal = refusal(&with(&[(BUCKETS.0, "64,x")])).await;
        let descending = refusal(&with(&[(BUCKETS.0, "256,64")])).await;
        let too_small_for_admit = refusal(&with(&[(BUCKETS.0, "48")])).await;
        let single = refusal(&declared(
            &[
                &FANOUT[..],
                &FILTERS[..],
                &GATE[..],
                &PACING[..3],
                &[(BUCKETS.0, "4096"), (PACING[3].0, "4096")],
            ]
            .concat(),
        ))
        .await;
        for refused in [&absent, &not_decimal, &descending, &too_small_for_admit] {
            assert!(refused.contains(RECORD_BUCKETS_KEY), "{refused}");
        }
        assert!(absent.contains("is not"), "{absent}");
        assert!(descending.contains("ascending"), "{descending}");
        assert!(
            too_small_for_admit.contains("ADMIT"),
            "{too_small_for_admit}"
        );
        assert!(single.starts_with("started"), "{single}");
    }

    #[tokio::test]
    async fn keystroke_pacing_is_required_once_a_bind_is_declared_and_refused_when_unusable() {
        let _fresh = testing::fresh();
        let base = [&FANOUT[..], &FILTERS[..], &GATE[..], &[BUCKETS]].concat();
        let with = |pacing: &[(&str, &str)]| declared(&[&base[..], pacing].concat());
        let no_tick = refusal(&with(&PACING[1..])).await;
        let no_record = refusal(&with(&PACING[..3])).await;
        let zero_tick = refusal(&with(&[&[(PACING[0].0, "0")], &PACING[1..]].concat())).await;
        let inverted = refusal(&with(
            &[
                &PACING[..1],
                &[(PACING[1].0, "9"), (PACING[2].0, "3")],
                &PACING[3..],
            ]
            .concat(),
        ))
        .await;
        let not_a_bucket = refusal(&with(&[&PACING[..3], &[(PACING[3].0, "255")]].concat())).await;
        let whole = refusal(&with(&PACING)).await;
        assert_eq!(
            (
                no_tick.contains(KEYSTROKE_TICK_KEY) && no_tick.contains("is not"),
                no_record.contains(KEYSTROKE_RECORD_KEY),
                zero_tick.contains(KEYSTROKE_TICK_KEY),
                inverted.contains("exceeds its maximum"),
                not_a_bucket.contains("not a declared record bucket"),
                whole.starts_with("started"),
            ),
            (true, true, true, true, true, true),
            "{no_tick}\n{no_record}\n{zero_tick}\n{inverted}\n{not_a_bucket}\n{whole}"
        );
    }

    /// Each held socket has upgraded and sent nothing: an unadmitted handshake the desktop
    /// is still waiting on.
    #[tokio::test]
    async fn the_n_plus_first_concurrent_unadmitted_handshake_is_refused_and_logged() {
        let _fresh = testing::fresh();
        super::super::log_capture::install();
        let server = testing::serve(
            &declared(
                &[
                    &FANOUT[..],
                    &FILTERS[..],
                    &[
                        ("HYLLA_REMOTE_TERMINAL__PENDING_HANDSHAKES", "2"),
                        ("HYLLA_REMOTE_TERMINAL__HANDSHAKES_PER_SOURCE", "64"),
                        ("HYLLA_REMOTE_TERMINAL__HANDSHAKE_WINDOW_SECS", "60"),
                        GATE[3],
                        BUCKETS,
                    ],
                    &PACING[..],
                ]
                .concat(),
            ),
            &super::super::mock_app_handle(),
        )
        .await
        .expect("a whole declaration starts")
        .expect("a declared bind yields a server");
        let addr = server.addr();
        let link = testing::pairing_link(&server);
        let _ = super::super::log_capture::take();

        let hold = || async {
            tokio_tungstenite::connect_async(format!("ws://{addr}{WS_PATH}"))
                .await
                .expect("the upgrade")
                .0
        };
        let held = [hold().await, hold().await];
        let asked = std::time::Instant::now();
        let third = testing::answer_to_silence(addr, WS_PATH).await;
        // Refused at once, not by the admission timeout a waiting handshake would hit.
        let at_once = asked.elapsed() < AUTH_TIMEOUT;
        let logged = super::super::log_capture::take()
            .iter()
            .filter(|l| l.starts_with("WARN") && l.contains("2 handshakes are already pending"))
            .count();

        // Ending the held handshakes frees their slots: the cap bounds, it does not wedge.
        for mut ws in held {
            ws.close(None).await.expect("the close is sent");
            let drained = tokio::time::timeout(Duration::from_secs(15), async {
                while let Some(Ok(_)) = futures_util::StreamExt::next(&mut ws).await {}
            })
            .await;
            assert!(drained.is_ok(), "the desktop ended a held handshake");
        }
        let paired = testing::Phone::try_pair(
            &link,
            StaticKeypair::generate().expect("a phone key"),
            WS_PATH,
        )
        .await
        .map(drop);

        assert_eq!(
            (third, at_once, logged, paired),
            (rejected(), true, 1, Ok(()))
        );
    }

    fn rejected() -> Result<(), testing::Ended> {
        Err((CLOSE_REJECTED, REJECTED_REASON.to_owned()))
    }

    /// A phone still talking when it is refused must still be TOLD it was
    /// refused. The desktop reads one hello and no more, so anything after it is
    /// never read; a socket let go in that state IS reset rather than closed, and
    /// the RST takes the refusal with it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_refusal_reaches_a_phone_that_is_still_talking() {
        let _fresh = testing::fresh();
        let server = whole()
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let addr = server.addr();

        let mut answers = Vec::new();
        for _ in 0..8 {
            answers.push(
                testing::answer_to_still_talking(
                    addr,
                    WS_PATH,
                    WsMessage::Binary(vec![0x02, 0x09, 0, 0, 0].into()),
                    64,
                )
                .await,
            );
        }

        assert_eq!(
            answers,
            vec![rejected(); 8],
            "a refusal the phone never reads is the same as none"
        );
    }

    /// Labels of the phones still paired, and of those the desktop unpaired
    /// by itself with the count that earned it.
    fn standing(server: &RemoteServer) -> (Vec<String>, Vec<(String, usize)>) {
        let view = server
            .pairing(SystemTime::now())
            .expect("a pairing to read the lists from");
        let paired = view
            .devices()
            .iter()
            .map(|d| d.fingerprint.clone())
            .collect();
        let gone = view
            .auto_revoked()
            .iter()
            .map(|r| (r.fingerprint.clone(), r.failures))
            .collect();
        (paired, gone)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_declared_number_of_failed_authentications_unpairs_exactly_that_phone() {
        let _fresh = testing::fresh();
        let server = whole()
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let addr = server.addr();
        let a = testing::Phone::pair(&server, WS_PATH).await;
        let b = testing::Phone::pair(&server, WS_PATH).await;
        let desktop = a.desktop();
        let (a_key, b_key) = (a.key.clone(), b.key.clone());
        let print = |k: &StaticKeypair| {
            hylla_remote_link::handshake::fingerprint(k.public()).expect("a fingerprint")
        };
        a.close().await;
        b.close().await;

        let mut ends = Vec::new();
        for _ in 0..3 {
            ends.push(testing::resume_then_bad_confirm(addr, WS_PATH, &a_key, &desktop).await);
        }
        let (paired, gone) = standing(&server);
        // A fourth wrong proof of the unpaired key earns only the uniform refusal; the phone
        // that does hold it is told it was removed; the other one is untouched.
        let a_forged = testing::resume_then_bad_confirm(addr, WS_PATH, &a_key, &desktop).await;
        let a_again = testing::Phone::try_resume(addr, &desktop, a_key.clone(), WS_PATH)
            .await
            .map(drop);
        let b_again = testing::Phone::try_resume(addr, &desktop, b_key.clone(), WS_PATH)
            .await
            .map(drop);

        assert_eq!(
            (
                ends,
                paired,
                gone,
                a_forged,
                a_again,
                b_again.map_err(|e| format!("{e:?}")),
            ),
            (
                vec![(CLOSE_REJECTED, REJECTED_REASON.to_owned()); 3],
                vec![print(&b_key)],
                vec![(print(&a_key), 3)],
                (CLOSE_REJECTED, REJECTED_REASON.to_owned()),
                Err((CLOSE_REMOVED.0, CLOSE_REMOVED.1.to_owned())),
                Ok(()),
            )
        );
    }

    /// "Removed" is told only to the phone that proves the removed key. A hello
    /// alone, which a recording replays, and a hello with a CONFIRM that does not
    /// open are each answered exactly as a key never paired here is, so nothing
    /// before the proof says the key was ever known.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_removed_key_is_told_so_only_after_its_proof_and_otherwise_looks_unknown() {
        let _fresh = testing::fresh();
        let server = whole()
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let addr = server.addr();
        let phone = testing::Phone::pair(&server, WS_PATH).await;
        let (desktop, removed) = (phone.desktop(), phone.key.clone());
        phone.close().await;
        let id = server
            .enrolled_device_ids()
            .pop()
            .expect("the phone is enrolled");
        server.revoke(&id).expect("the revoke lands");
        let stranger = StaticKeypair::generate().expect("a key");

        let hello = |k: StaticKeypair| async move {
            testing::resume_hello(addr, WS_PATH, &k, &desktop).await
        };
        let forged = |k: StaticKeypair| async move {
            testing::resume_then_bad_confirm(addr, WS_PATH, &k, &desktop).await
        };
        let proven = |k: StaticKeypair| async move {
            testing::Phone::try_resume(addr, &desktop, k, WS_PATH)
                .await
                .map(drop)
        };
        let unproven = (
            (hello(removed.clone()).await, hello(stranger.clone()).await),
            (
                forged(removed.clone()).await,
                forged(stranger.clone()).await,
            ),
        );
        let told = (proven(removed).await, proven(stranger).await);

        let refused = (CLOSE_REJECTED, REJECTED_REASON.to_owned());
        assert_eq!(
            (unproven.0 .0 == unproven.0 .1, unproven.1, told),
            (
                true,
                (refused.clone(), refused.clone()),
                (
                    Err((CLOSE_REMOVED.0, CLOSE_REMOVED.1.to_owned())),
                    Err(refused),
                ),
            ),
            "hellos answered {:?}",
            unproven.0
        );
    }

    /// The count is not a running total: a phone on a bad network can fail,
    /// get through, and fail again without ever being unpaired.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn one_successful_authentication_clears_what_failed_before_it() {
        let _fresh = testing::fresh();
        let server = whole()
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let addr = server.addr();
        let phone = testing::Phone::pair(&server, WS_PATH).await;
        let desktop = phone.desktop();
        let key = phone.key.clone();
        let print = hylla_remote_link::handshake::fingerprint(key.public()).expect("a fingerprint");
        phone.close().await;

        for _ in 0..2 {
            testing::resume_then_bad_confirm(addr, WS_PATH, &key, &desktop).await;
        }
        testing::Phone::try_resume(addr, &desktop, key.clone(), WS_PATH)
            .await
            .expect("the genuine phone admits")
            .close()
            .await;
        for _ in 0..2 {
            testing::resume_then_bad_confirm(addr, WS_PATH, &key, &desktop).await;
        }
        let (paired, gone) = standing(&server);
        let still_admitted = testing::Phone::try_resume(addr, &desktop, key, WS_PATH)
            .await
            .map(drop)
            .map_err(|e| format!("{e:?}"));

        assert_eq!(
            (paired, gone, still_admitted),
            (vec![print], Vec::new(), Ok(()))
        );
    }

    /// Each paired phone's fingerprint with the reason its last attempt did
    /// not land, in the panel's own order.
    fn faults(server: &RemoteServer) -> Vec<(String, Option<&'static str>)> {
        server
            .pairing(SystemTime::now())
            .expect("a pairing to read the rows from")
            .devices()
            .iter()
            .map(|d| (d.fingerprint.clone(), d.last_fault.map(|f| f.kind.name())))
            .collect()
    }

    /// "Why will THIS phone not connect" is asked of one row, so the reason
    /// belongs to the phone that failed and to no other.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_failed_proof_is_recorded_against_that_phone_alone() {
        let _fresh = testing::fresh();
        let server = whole()
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let addr = server.addr();
        let a = testing::Phone::pair(&server, WS_PATH).await;
        let b = testing::Phone::pair(&server, WS_PATH).await;
        let desktop = a.desktop();
        let (a_key, b_key) = (a.key.clone(), b.key.clone());
        let print = |k: &StaticKeypair| {
            hylla_remote_link::handshake::fingerprint(k.public()).expect("a fingerprint")
        };
        a.close().await;
        b.close().await;

        let clean = faults(&server);
        testing::resume_then_bad_confirm(addr, WS_PATH, &a_key, &desktop).await;
        let after = faults(&server);
        // The phone gets back in, and the row stops claiming it cannot.
        testing::Phone::try_resume(addr, &desktop, a_key.clone(), WS_PATH)
            .await
            .expect("the genuine phone admits")
            .close()
            .await;
        let cleared = faults(&server);

        assert_eq!(
            (clean, after, cleared),
            (
                vec![(print(&a_key), None), (print(&b_key), None)],
                vec![(print(&a_key), Some("wrongKey")), (print(&b_key), None)],
                vec![(print(&a_key), None), (print(&b_key), None)],
            )
        );
    }

    /// The commonest pause by far: a phone is ON the link when the user holds
    /// it off. That phone may never dial again, so the close is the ONE moment
    /// its row can be given a reason.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_pause_is_recorded_against_a_phone_that_was_on_the_link() {
        let _fresh = testing::fresh();
        let server = whole()
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let mut phone = testing::Phone::pair(&server, WS_PATH).await;
        let print =
            hylla_remote_link::handshake::fingerprint(phone.key.public()).expect("a fingerprint");
        let on_the_link = faults(&server);

        server.set_paused(true);
        // Drains SESSIONS and anything after it: the close is what carries the
        // reason, so reading before it lands races the record.
        let closed = tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                if let Err(ended) = phone.recv().await {
                    return ended;
                }
            }
        })
        .await
        .unwrap_or_else(|_| (0, "the pause never closed it".to_owned()));
        let held = faults(&server);

        assert_eq!(
            (on_the_link, closed, held),
            (
                vec![(print.clone(), None)],
                (4006, "desktop_paused".to_owned()),
                vec![(print, Some("desktopPaused"))],
            )
        );
    }

    /// Saving the phone settings restarts the listener. A phone on the link is
    /// still enrolled, so a close that says "rejected" sends its user to pair
    /// again for nothing; it is told the desktop is restarting, and dials
    /// again. Turning the link off is still a refusal.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_restart_closes_a_phone_on_the_link_as_restarting_never_as_rejected() {
        let _fresh = testing::fresh();
        async fn until_closed(phone: &mut testing::Phone) -> testing::Ended {
            tokio::time::timeout(Duration::from_secs(15), async {
                loop {
                    if let Err(ended) = phone.recv().await {
                        return ended;
                    }
                }
            })
            .await
            .unwrap_or_else(|_| (0, "the stop never closed it".to_owned()))
        }
        let server = whole()
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let mut ws = testing::Phone::pair(&server, WS_PATH).await;
        let mut rpc = testing::Phone::pair(&server, super::rpc::PATH).await;
        let _dir = server.stop_to_restart();
        let ws_closed = until_closed(&mut ws).await;
        let rpc_closed = until_closed(&mut rpc).await;

        let off = whole()
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let mut phone = testing::Phone::pair(&off, super::rpc::PATH).await;
        let _off_dir = off.stop();
        let turned_off = until_closed(&mut phone).await;

        assert_eq!(
            (ws_closed, rpc_closed, turned_off),
            (
                (4010, "desktop_restarting".to_owned()),
                (4010, "desktop_restarting".to_owned()),
                (4000, "rejected".to_owned()),
            )
        );
    }

    /// A phone that has a recorded reason and is still enrolled, plus its id.
    async fn faulted_phone() -> (testing::Served, String) {
        let server = whole()
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let addr = server.addr();
        let phone = testing::Phone::pair(&server, WS_PATH).await;
        let (desktop, key) = (phone.desktop(), phone.key.clone());
        phone.close().await;
        testing::resume_then_bad_confirm(addr, WS_PATH, &key, &desktop).await;
        let id = server
            .pairing(SystemTime::now())
            .expect("a pairing to read the rows from")
            .devices()
            .first()
            .expect("the phone is enrolled")
            .id
            .clone();
        (server, id)
    }

    /// The map is keyed by a phone's KEY, so a route that unenrolls one without
    /// dropping its entry strands that entry forever: the row it describes is
    /// gone, so nothing can ever clear it by connecting.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn every_route_that_unenrolls_a_phone_forgets_its_reason() {
        let _fresh = testing::fresh();
        let recorded = |s: &testing::Served| {
            s.shared
                .faults
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .len()
        };

        let (revoked, id) = faulted_phone().await;
        let before_revoke = recorded(&revoked);
        revoked.revoke(&id).expect("the revoke lands");

        let (rotated, _) = faulted_phone().await;
        rotated.rotate().expect("the rotation lands");

        let (pruned, _) = faulted_phone().await;
        let past = SystemTime::now() + testing::TTLS.device + Duration::from_secs(1);
        pruned.prune_expired(past).expect("the prune lands");

        assert_eq!(
            (
                before_revoke,
                recorded(&revoked),
                recorded(&rotated),
                recorded(&pruned)
            ),
            (1, 0, 0, 0)
        );
    }

    /// An enrolment that runs out takes its row with it: the panel prunes
    /// before it reads, so there is no row a reason could sit on, and a fault
    /// kind for expiry would render nowhere.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_expired_phone_leaves_no_row_for_a_reason_to_sit_on() {
        let _fresh = testing::fresh();
        let server = whole()
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let phone = testing::Phone::pair(&server, WS_PATH).await;
        let print =
            hylla_remote_link::handshake::fingerprint(phone.key.public()).expect("a fingerprint");
        phone.close().await;
        let enrolled = faults(&server);

        // What `PairingHost::view` does: prune, then read.
        let past = SystemTime::now() + testing::TTLS.device + Duration::from_secs(1);
        server.prune_expired(past).expect("the prune lands");
        let listed = server
            .pairing(past)
            .expect("a pairing to read the rows from")
            .devices()
            .len();

        assert_eq!((enrolled, listed), (vec![(print, None)], 0));
    }

    /// The wire refusal is uniform, so a held-off phone can only be told it was
    /// rejected; the desktop that did the holding is the one place that can say
    /// which of its own checks refused.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_pause_is_recorded_against_the_phone_it_refused() {
        let _fresh = testing::fresh();
        let server = whole()
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let addr = server.addr();
        let phone = testing::Phone::pair(&server, WS_PATH).await;
        let desktop = phone.desktop();
        let key = phone.key.clone();
        let print = hylla_remote_link::handshake::fingerprint(key.public()).expect("a fingerprint");
        phone.close().await;

        server.set_paused(true);
        let refused = testing::Phone::try_resume(addr, &desktop, key.clone(), WS_PATH)
            .await
            .map(drop);
        let held = faults(&server);
        server.set_paused(false);
        testing::Phone::try_resume(addr, &desktop, key, WS_PATH)
            .await
            .expect("the phone gets back in once the hold is released")
            .close()
            .await;
        let resumed = faults(&server);

        // A proven phone is held, then told the desktop is paused rather than given the
        // uniform refusal: it dials again into the same wait, so the desktop's Resume reaches it.
        assert_eq!(
            (refused, held, resumed),
            (
                Err((CLOSE_PAUSED.0, CLOSE_PAUSED.1.to_owned())),
                vec![(print.clone(), Some("desktopPaused"))],
                vec![(print, None)],
            )
        );
    }

    #[tokio::test]
    async fn the_failed_authentication_limit_is_required_once_a_bind_is_declared() {
        let _fresh = testing::fresh();
        let base = [&FANOUT[..], &FILTERS[..], &GATE[..3], &[BUCKETS]].concat();
        let absent = refusal(&declared(&[&base[..], &PACING[..]].concat())).await;
        let zero = refusal(&declared(
            &[&base[..], &PACING[..], &[(GATE[3].0, "0")]].concat(),
        ))
        .await;

        assert_eq!(
            (
                absent.contains(FAILED_AUTHS_KEY) && absent.contains("is not"),
                zero.contains(FAILED_AUTHS_KEY) && zero.contains("at least 1"),
            ),
            (true, true),
            "{absent}\n{zero}"
        );
    }

    type RawWs = tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >;

    async fn raw_answer(ws: &mut RawWs) -> Result<Vec<u8>, testing::Ended> {
        match tokio::time::timeout(Duration::from_secs(15), futures_util::StreamExt::next(ws)).await
        {
            Ok(Some(Ok(WsMessage::Binary(b)))) => Ok(b.to_vec()),
            Ok(Some(Ok(WsMessage::Close(Some(f))))) => {
                Err((u16::from(f.code), f.reason.to_string()))
            }
            other => Err((0, format!("{other:?}"))),
        }
    }

    /// A socket upgraded while the server ran, then the server stopped, then
    /// the whole handshake. `Ok` is ADMIT. The store's directory is handed
    /// back so what the stop left enrolled can be read.
    async fn handshake_after_stop(
        served: testing::Served,
        initiator: hylla_remote_link::handshake::Initiator,
        hello: Vec<u8>,
    ) -> (Result<(), testing::Ended>, tempfile::TempDir) {
        use futures_util::SinkExt;
        let addr = served.addr();
        let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}{WS_PATH}"))
            .await
            .expect("the upgrade");
        let dir = served.stop();
        ws.send(WsMessage::Binary(hello.into()))
            .await
            .expect("the hello");
        let reply = match raw_answer(&mut ws).await {
            Ok(reply) => reply,
            Err(ended) => return (Err(ended), dir),
        };
        let (_, confirm) = initiator.read_reply(&reply).expect("the reply opens");
        ws.send(WsMessage::Binary(confirm.into()))
            .await
            .expect("the confirm");
        (raw_answer(&mut ws).await.map(drop), dir)
    }

    /// Stopping ends what was admitted; a handshake still in flight must not
    /// be admitted after, or it holds a link nothing will ever end.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stopped_server_admits_no_resume_still_in_flight() {
        let _fresh = testing::fresh();
        let server = whole()
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let phone = testing::Phone::pair(&server, WS_PATH).await;
        let (key, desktop) = (phone.key.clone(), phone.desktop());
        phone.close().await;
        let (initiator, hello) =
            hylla_remote_link::handshake::Initiator::resume(&key, &desktop, WS_PATH.as_bytes())
                .expect("a hello");

        let (answer, _dir) = handshake_after_stop(server, initiator, hello).await;

        assert_eq!(answer, rejected());
    }

    /// Nor may a pairing spend the offer and enroll a phone into a server
    /// that is gone.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stopped_server_enrolls_no_pairing_still_in_flight() {
        let _fresh = testing::fresh();
        let server = whole()
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let link = testing::pairing_link(&server);
        let phone = StaticKeypair::generate().expect("a phone key");
        let (initiator, hello) = hylla_remote_link::handshake::Initiator::pair(
            &phone,
            link.desktop_key(),
            link.secret().as_bytes(),
            "late phone",
            WS_PATH.as_bytes(),
        )
        .expect("a hello");

        let (answer, dir) = handshake_after_stop(server, initiator, hello).await;
        let enrolled = testing::store_in(dir.path()).devices().len();

        assert_eq!((answer, enrolled), (rejected(), 0));
    }

    fn enrolled(server: &RemoteServer) -> Vec<String> {
        server
            .pairing(SystemTime::now())
            .expect("a pairing")
            .devices()
            .iter()
            .map(|d| d.label.clone())
            .collect()
    }

    /// How a waiting phone's connection ended, bounded so a guard that never
    /// fires fails rather than hangs.
    async fn ended_in_time(phone: &mut testing::Phone) -> Result<(), testing::Ended> {
        tokio::time::timeout(Duration::from_secs(10), phone.ended())
            .await
            .unwrap_or_else(|_| Err((0, "still waiting".to_owned())))
    }

    fn declined() -> Result<(), testing::Ended> {
        Err((CLOSE_DECLINED.0, CLOSE_DECLINED.1.to_owned()))
    }

    /// The code alone pairs nothing: a phone holding it waits, is served
    /// nothing and is not enrolled until the owner allows it. Each waiting
    /// phone is listed under the match code its own screen shows. A Deny
    /// retires the code, so a photographed code dies with it, and ends the
    /// other phone waiting on it; the owner's phone pairs from the new code.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_scanned_code_enrolls_only_on_the_owners_allow_and_a_deny_retires_the_code() {
        let _fresh = testing::fresh();
        let server = whole()
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let link = testing::pairing_link(&server);
        let key = || StaticKeypair::generate().expect("a phone key");

        let mut stranger = testing::Phone::try_ask(&link, key(), WS_PATH)
            .await
            .expect("the code opens the handshake");
        let mut owner = testing::Phone::try_ask(&link, key(), WS_PATH)
            .await
            .expect("a second phone on the same code also waits");
        let listed = super::super::requests::waiting().len();
        let own_codes = (
            stranger.request().map(|r| r.code) == Some(stranger.code()),
            owner.request().map(|r| r.code) == Some(owner.code()),
            stranger.code() != owner.code(),
        );
        let served = tokio::time::timeout(Duration::from_millis(300), stranger.recv()).await;
        let while_waiting = enrolled(&server);
        let denied = stranger.answer(false).await;
        let owner_ended = ended_in_time(&mut owner).await;
        let after_deny = (enrolled(&server), super::super::requests::waiting().len());
        let photographed = testing::Phone::try_ask(&link, key(), WS_PATH)
            .await
            .map(drop);

        let fresh = testing::pairing_link(&server);
        let owner_key = key();
        let allowed = testing::Phone::try_ask(&fresh, owner_key.clone(), WS_PATH)
            .await
            .expect("the new code opens")
            .answer(true)
            .await;
        let after_allow = enrolled(&server);
        assert_eq!(
            server.pairing(SystemTime::now()).unwrap().devices()[0].has_resumed,
            Some(false)
        );
        let resumed =
            testing::Phone::try_resume(server.addr(), fresh.desktop_key(), owner_key, WS_PATH)
                .await;
        assert_eq!(
            server.pairing(SystemTime::now()).unwrap().devices()[0].has_resumed,
            Some(true)
        );
        let spent = testing::Phone::try_ask(&fresh, key(), WS_PATH)
            .await
            .map(drop);

        assert_eq!(
            (
                (listed, own_codes, served.is_err(), while_waiting),
                (denied, owner_ended, after_deny, photographed),
                fresh.to_link_string() != link.to_link_string(),
                (allowed, after_allow, resumed.is_ok(), spent),
            ),
            (
                (2, (true, true, true), true, Vec::<String>::new()),
                (declined(), rejected(), (Vec::new(), 0), rejected()),
                true,
                (Ok(()), vec!["test phone".to_owned()], true, rejected()),
            ),
        );
    }

    /// Allowing one phone ends every other request at once: the racer's
    /// phone is told its code no longer works and its card leaves the panel.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn allowing_one_phone_ends_every_other_request() {
        let _fresh = testing::fresh();
        let server = whole()
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let link = testing::pairing_link(&server);
        let key = || StaticKeypair::generate().expect("a phone key");
        let mut racer = testing::Phone::try_ask(&link, key(), WS_PATH)
            .await
            .expect("the racer waits");
        let owner = testing::Phone::try_ask(&link, key(), WS_PATH)
            .await
            .expect("the owner waits");

        let allowed = owner.answer(true).await;
        let racer_ended = ended_in_time(&mut racer).await;

        assert_eq!(
            (
                allowed,
                racer_ended,
                super::super::requests::waiting(),
                enrolled(&server)
            ),
            (
                Ok(()),
                rejected(),
                Vec::new(),
                vec!["test phone".to_owned()]
            ),
        );
    }

    /// A phone enrolled on the code by any route spends it, so a phone still
    /// waiting on that code is ended rather than left asking for a code that
    /// can no longer pair.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_enrollment_ends_every_phone_waiting_on_the_spent_code() {
        let _fresh = testing::fresh();
        let server = whole()
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let link = testing::pairing_link(&server);
        let key = || StaticKeypair::generate().expect("a phone key");
        let mut waiting = testing::Phone::try_ask(&link, key(), WS_PATH)
            .await
            .expect("the phone waits");

        let other = key();
        let enrolled_other = server
            .shared
            .enroll(
                link.secret().as_bytes(),
                other.public(),
                "other",
                SystemTime::now(),
            )
            .is_some();
        let waiting_ended = ended_in_time(&mut waiting).await;

        assert_eq!((enrolled_other, waiting_ended), (true, rejected()));
    }

    /// A new code, minted when the shown one expired, ends every phone waiting
    /// on the old one: Allow could no longer enroll it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_new_code_ends_every_phone_waiting_on_the_old_one() {
        let _fresh = testing::fresh();
        let server = whole()
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let link = testing::pairing_link(&server);
        let mut waiting = testing::Phone::try_ask(
            &link,
            StaticKeypair::generate().expect("a phone key"),
            WS_PATH,
        )
        .await
        .expect("the phone waits");

        let later = SystemTime::now() + Duration::from_secs(10 * 365 * 24 * 3600);
        let minted = server.pairing(later).expect("a new code").link();
        let waiting_ended = ended_in_time(&mut waiting).await;

        assert_eq!(
            (minted != link.to_link_string(), waiting_ended),
            (true, rejected())
        );
    }

    /// A phone that stops waiting takes its request with it, so the owner is
    /// never asked about a phone that has gone.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_phone_that_stops_waiting_leaves_no_request() {
        let _fresh = testing::fresh();
        let server = whole()
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let link = testing::pairing_link(&server);
        let phone = testing::Phone::try_ask(
            &link,
            StaticKeypair::generate().expect("a phone key"),
            WS_PATH,
        )
        .await
        .expect("the code opens the handshake");
        let before = super::super::requests::waiting().len();
        phone.close().await;
        let deadline = Instant::now() + Duration::from_secs(10);
        while !super::super::requests::waiting().is_empty() {
            assert!(Instant::now() < deadline, "the request outlived its phone");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        assert_eq!((before, enrolled(&server)), (1, Vec::<String>::new()));
    }

    /// Whether `flip` landed while an admission held the store lock, and
    /// whether it landed once the admission let go.
    fn flip_during_admission(shared: &Shared, flip: impl FnOnce() + Send) -> (bool, bool) {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::scope(|s| {
            let admitting = shared.store();
            s.spawn(move || {
                flip();
                tx.send(()).expect("the test is listening");
            });
            let during = rx.recv_timeout(Duration::from_secs(2)).is_ok();
            drop(admitting);
            let after = rx.recv_timeout(Duration::from_secs(15)).is_ok();
            (during, after)
        })
    }

    /// An admission checks the flags and enrolls under one lock; a pause or a
    /// stop landing between the two would enroll a phone it then refuses.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn pause_and_stop_wait_for_an_admission_in_progress() {
        let _fresh = testing::fresh();
        let server = whole()
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let shared = server.shared.clone();

        let paused = flip_during_admission(&shared, || server.set_paused(true));
        let stopped = flip_during_admission(&shared, move || drop(server));

        assert_eq!((paused, stopped), ((false, true), (false, true)));
    }

    /// The IPv4 wildcard spelled as IPv6 is no more reachable than `0.0.0.0`.
    #[tokio::test]
    async fn a_pairing_is_refused_for_every_spelling_of_the_wildcard() {
        let _fresh = testing::fresh();
        let server = whole()
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let refused = ["[::ffff:0.0.0.0]:4953", "[::]:4953", "0.0.0.0:4953"].map(|a| {
            matches!(
                server
                    .shared
                    .pairing(a.parse().expect("an address"), &[], SystemTime::now()),
                Err(PairingError::UnspecifiedHost(_))
            )
        });
        assert_eq!(refused, [true; 3]);
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The strongest plaintext credential a client can hold is the open
    /// offer's secret, read off the shown link; even that never admits.
    #[tokio::test]
    async fn a_plaintext_v1_auth_client_is_refused_with_the_uniform_close() {
        let _fresh = testing::fresh();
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

    /// The wire refusal is uniform, so the desktop's default log is the only place the owner can
    /// learn a phone is presenting a key it never enrolled — and it names that key by a short
    /// fingerprint, never the key itself.
    #[tokio::test]
    async fn a_resume_with_an_unenrolled_key_is_named_in_the_default_log() {
        let _fresh = testing::fresh();
        super::super::log_capture::install();
        let server = whole()
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let addr = server.addr();
        let link = testing::pairing_link(&server);
        let desktop = *link.desktop_key();
        let key = || StaticKeypair::generate().expect("a phone key");
        let unenrolled_warns = || {
            super::super::log_capture::take()
                .into_iter()
                .filter(|l| l.starts_with("WARN") && l.contains("not paired here"))
                .collect::<Vec<_>>()
        };
        let enrolled = testing::Phone::try_pair(&link, key(), WS_PATH)
            .await
            .expect("the genuine pairing admits")
            .key
            .clone();
        let _ = super::super::log_capture::take();

        let stranger = key();
        let print = fingerprint(stranger.public()).expect("a fingerprint");
        let secret = hex(stranger.public());
        let refused = testing::Phone::try_resume(addr, &desktop, stranger, WS_PATH)
            .await
            .map(drop);
        let warned = unenrolled_warns();
        // Control: the enrolled key resumes and is not named.
        let resumed = testing::Phone::try_resume(addr, &desktop, enrolled, WS_PATH)
            .await
            .map(drop);
        let control = unenrolled_warns();

        assert_eq!(
            (
                refused,
                warned.len(),
                warned.iter().all(|l| l.contains(&print[..9])),
                warned.iter().any(|l| l.contains(&secret)),
                resumed,
                control.len(),
            ),
            (rejected(), 1, true, false, Ok(()), 0),
            "{warned:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn every_pre_admission_failure_gets_the_uniform_close_and_only_the_genuine_handshakes_admit(
    ) {
        let _fresh = testing::fresh();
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

    /// A dial seen waiting stays seen once its wait has ended, so a test task that wakes only
    /// after the bound still finds the hold it was waiting for.
    #[tokio::test]
    async fn a_wait_that_ended_before_the_test_looked_is_still_seen_held() {
        let key = [7; KEY_LEN];
        let book = watch::Sender::new(HashMap::new());
        let mut seen = testing::ParkBook::new(book.subscribe());
        for record in [ParkSeen::Waiting, ParkSeen::HeldToTheBound] {
            book.send_modify(|b| ParkLog::record(b, &key, record));
        }
        let mut dial = tokio::spawn(std::future::pending::<()>());
        testing::held_by_the_pause(&mut seen, &key, &mut dial).await;
        dial.abort();
        assert_eq!(seen.latest(&key), Some(ParkSeen::HeldToTheBound));
    }

    /// A parked dial that finds the pause already lifted is let in without waiting, and
    /// says so, so the test record tells it from a dial a Resume woke.
    #[tokio::test]
    async fn a_parked_dial_that_finds_the_pause_lifted_is_admitted_unwaited() {
        let _fresh = testing::fresh();
        let server = whole()
            .await
            .expect("a whole declaration starts")
            .expect("a declared bind yields a server");
        let link = testing::pairing_link(&server);
        let key = testing::Phone::try_pair(
            &link,
            StaticKeypair::generate().expect("a phone key"),
            WS_PATH,
        )
        .await
        .expect("the pairing admits")
        .key
        .clone();
        let epoch = server.shared.epoch.subscribe();
        let until = Instant::now() + park_bound();
        let woken = match park(&server.shared, epoch, key.public(), (until, server.addr())).await {
            Unparked::Admit { woken, .. } => Some(woken),
            Unparked::StillPaused | Unparked::Ended | Unparked::Removed => None,
        };
        assert_eq!(woken, Some(false));
    }
}
