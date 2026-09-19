//! Listener, router and the pre-auth gate.

use std::fmt;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::{header::ORIGIN, HeaderMap};
use axum::response::Response;
use axum::routing::{any, get};
use axum::Router;
use hylla_config::{Cascade, ConfigError};
use tauri::{AppHandle, Runtime};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use super::auth::{OriginAllowList, RemoteAuth, AUTH_TIMEOUT, CLOSE_REJECTED, REJECTED_REASON};
use super::terminal::SessionLimits;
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

    /// Swaps the secret AUTH checks from the next frame on, and ends every
    /// connection the old one admitted. Returns whether anything changed, so
    /// re-applying the live secret never cuts a session.
    pub fn rekey(&self, auth: RemoteAuth) -> bool {
        let mut key = self
            .shared
            .key
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if key.same_key(&auth) {
            return false;
        }
        *key = auth;
        // Bumped under the write lock: an admission holding the read lock
        // either saw the new secret or subscribed before this bump.
        self.shared.epoch.send_modify(|n| *n += 1);
        true
    }
}

impl Drop for RemoteServer {
    fn drop(&mut self) {
        self.task.abort();
        self.shared.epoch.send_modify(|n| *n += 1);
    }
}

pub(super) struct Shared {
    key: RwLock<RemoteAuth>,
    /// Bumped whenever the admitting secret stops being valid.
    epoch: watch::Sender<u64>,
    origins: OriginAllowList,
    limits: SessionLimits,
    pub(super) rpc: Arc<rpc::Dispatcher>,
}

impl fmt::Debug for Shared {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Shared")
            .field("key", &"<redacted>")
            .field("origins", &self.origins)
            .field("rpc", &self.rpc)
            .finish_non_exhaustive()
    }
}

/// Must run inside a tokio runtime: the serve loop is spawned onto it. `app`
/// is what remote calls run against.
pub async fn start_if_declared<R: Runtime>(
    cascade: &Cascade,
    auth: RemoteAuth,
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
            "{BIND_KEY} is unspecified ({addr}); only {ORIGINS_KEY} entries are admitted until an explicit address is declared"
        );
    } else {
        origins.push(format!("http://{addr}"));
    }

    let shared = Arc::new(Shared {
        key: RwLock::new(auth),
        epoch: watch::Sender::new(0),
        origins: OriginAllowList::new(origins),
        limits,
        rpc,
    });
    let router = Router::new()
        .route("/ws", get(ws_upgrade))
        .route("/pair", any(pairing::handle))
        .route("/rpc", get(rpc::handle))
        .with_state(shared.clone());

    let task = tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, router).await {
            log::error!("remote terminal server stopped: {e}");
        }
    });
    log::info!("remote terminal listening on http://{addr}/ (plaintext ws)");
    Ok(Some(RemoteServer { addr, task, shared }))
}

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
    upgrade(shared, &headers, ws, |socket, shared, epoch| {
        terminal::serve_authenticated(socket, shared.limits.clone(), epoch)
    })
}

/// The one admission path every endpoint takes: Origin, first-frame AUTH and
/// the uniform refusal, then `serve` with the connection's revocation epoch.
pub(super) fn upgrade<S, F>(
    shared: Arc<Shared>,
    headers: &HeaderMap,
    ws: WebSocketUpgrade,
    serve: S,
) -> Response
where
    S: FnOnce(WebSocket, Arc<Shared>, watch::Receiver<u64>) -> F + Send + 'static,
    F: Future<Output = ()> + Send + 'static,
{
    // Checked after the upgrade, never answered with an HTTP status, so a
    // refused Origin looks identical to a refused token.
    let origin_allowed = shared.origins.allows(headers.get(ORIGIN));
    ws.max_write_buffer_size(MAX_WRITE_BUFFER)
        .on_upgrade(move |socket| handshake(socket, shared, origin_allowed, serve))
}

async fn handshake<S, F>(mut socket: WebSocket, shared: Arc<Shared>, origin_allowed: bool, serve: S)
where
    S: FnOnce(WebSocket, Arc<Shared>, watch::Receiver<u64>) -> F,
    F: Future<Output = ()>,
{
    let admitted = if origin_allowed {
        first_frame_admits(&mut socket, &shared).await
    } else {
        None
    };
    let Some(epoch) = admitted else {
        log::debug!("remote terminal refused a connection before auth");
        let close = Message::Close(Some(CloseFrame {
            code: CLOSE_REJECTED,
            reason: REJECTED_REASON.into(),
        }));
        // A peer that already hung up has nothing left to be told.
        let _ = socket.send(close).await;
        return;
    };
    serve(socket, shared, epoch).await;
}

/// The epoch receiver of an admitted connection, subscribed under the same
/// read lock the secret was checked under.
async fn first_frame_admits(
    socket: &mut WebSocket,
    shared: &Shared,
) -> Option<watch::Receiver<u64>> {
    match tokio::time::timeout(AUTH_TIMEOUT, socket.recv()).await {
        Ok(Some(Ok(Message::Binary(frame)))) => {
            let key = shared.key.read().unwrap_or_else(PoisonError::into_inner);
            key.admits(&frame).then(|| shared.epoch.subscribe())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use hylla_config::Layer;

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
        match start_if_declared(
            cascade,
            RemoteAuth::from_bytes([1; 32]),
            &super::super::mock_app_handle(),
        )
        .await
        {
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
        let whole = start_if_declared(
            &declared(&[&FANOUT[..], &FILTERS[..]].concat()),
            RemoteAuth::from_bytes([1; 32]),
            &super::super::mock_app_handle(),
        )
        .await;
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
}
