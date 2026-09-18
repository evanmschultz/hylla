//! Listener, router and the pre-auth gate.

use std::fmt;
use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::{header::ORIGIN, HeaderMap};
use axum::response::Response;
use axum::routing::{any, get};
use axum::Router;
use hylla_config::{Cascade, ConfigError};
use tokio::task::JoinHandle;

use super::auth::{OriginAllowList, RemoteAuth, AUTH_TIMEOUT, CLOSE_REJECTED, REJECTED_REASON};
use super::{pairing, rpc, terminal};

/// Absent = the server is OFF and no socket is bound.
pub const BIND_KEY: &str = "remote_terminal.bind";
/// Comma-separated exact origins admitted beside the bound address itself,
/// e.g. `tauri://localhost` for the phone app's webview.
pub const ORIGINS_KEY: &str = "remote_terminal.origins";

/// Backpressure for a phone that stops reading; axum's default is unbounded.
const MAX_WRITE_BUFFER: usize = 4 * 1024 * 1024;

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
        }
    }
}

impl std::error::Error for RemoteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Config(e) => Some(e),
            Self::Bind { source, .. } => Some(source),
            Self::InvalidBind { .. } | Self::InvalidOrigin { .. } => None,
        }
    }
}

/// The running listener. Dropping it stops serving, so the owner decides the
/// server's lifetime.
#[derive(Debug)]
pub struct RemoteServer {
    addr: SocketAddr,
    task: JoinHandle<()>,
}

impl RemoteServer {
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }
}

impl Drop for RemoteServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Shared {
    auth: RemoteAuth,
    origins: OriginAllowList,
}

/// Must run inside a tokio runtime: the serve loop is spawned onto it.
pub async fn start_if_declared(
    cascade: &Cascade,
    auth: RemoteAuth,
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
        auth,
        origins: OriginAllowList::new(origins),
    });
    let app = Router::new()
        .route("/ws", get(ws_upgrade))
        .route("/pair", any(pairing::handle))
        .route("/rpc", any(rpc::handle))
        .with_state(shared);

    let task = tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            log::error!("remote terminal server stopped: {e}");
        }
    });
    log::info!("remote terminal listening on http://{addr}/ (plaintext ws)");
    Ok(Some(RemoteServer { addr, task }))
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
    // Checked after the upgrade, never answered with an HTTP status, so a
    // refused Origin looks identical to a refused token.
    let origin_allowed = shared.origins.allows(headers.get(ORIGIN));
    ws.max_write_buffer_size(MAX_WRITE_BUFFER)
        .on_upgrade(move |socket| handshake(socket, shared, origin_allowed))
}

async fn handshake(mut socket: WebSocket, shared: Arc<Shared>, origin_allowed: bool) {
    let admitted = origin_allowed && first_frame_admits(&mut socket, &shared.auth).await;
    if !admitted {
        log::debug!("remote terminal refused a connection before auth");
        let close = Message::Close(Some(CloseFrame {
            code: CLOSE_REJECTED,
            reason: REJECTED_REASON.into(),
        }));
        // A peer that already hung up has nothing left to be told.
        let _ = socket.send(close).await;
        return;
    }
    terminal::serve_authenticated(socket).await;
}

async fn first_frame_admits(socket: &mut WebSocket, auth: &RemoteAuth) -> bool {
    match tokio::time::timeout(AUTH_TIMEOUT, socket.recv()).await {
        Ok(Some(Ok(Message::Binary(frame)))) => auth.admits(&frame),
        _ => false,
    }
}
