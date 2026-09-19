//! Pairing: the v2 link the pairing panel shows, naming the desktop's public
//! key and the link store's one-time offer.

use std::fmt;
use std::net::SocketAddr;
use std::time::SystemTime;

use axum::http::StatusCode;

use super::link_store::LinkStoreError;

/// Seconds a minted pairing offer stays valid. Required once a bind is
/// declared: an undeclared lifetime would be a compiled one.
pub const PAIRING_TTL_KEY: &str = "remote_terminal.pairing_ttl_secs";

pub(super) async fn handle() -> StatusCode {
    StatusCode::NOT_IMPLEMENTED
}

#[derive(Debug)]
pub enum PairingError {
    Store(LinkStoreError),
    UnspecifiedHost(SocketAddr),
}

impl fmt::Display for PairingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Store(e) => write!(f, "{e}"),
            Self::UnspecifiedHost(addr) => write!(
                f,
                "remote terminal is bound to {addr}, which a phone cannot dial; declare an explicit address to show a pairing link"
            ),
        }
    }
}

impl PairingError {
    /// On-disk or OS state rather than the declaration: the app still launches
    /// so the operator can repair it from inside.
    pub fn is_state(&self) -> bool {
        match self {
            Self::Store(e) => e.is_state(),
            Self::UnspecifiedHost(_) => false,
        }
    }
}

impl std::error::Error for PairingError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Store(e) => Some(e),
            Self::UnspecifiedHost(_) => None,
        }
    }
}

/// What the pairing panel shows. No `Display`: the link holds the one-time
/// secret, so rendering it is an explicit call.
pub struct Pairing {
    link: hylla_remote_link::link::PairingLink,
    expires_at: SystemTime,
}

impl Pairing {
    pub(super) fn new(link: hylla_remote_link::link::PairingLink, expires_at: SystemTime) -> Self {
        Self { link, expires_at }
    }

    pub fn link(&self) -> String {
        self.link.to_link_string()
    }

    pub fn expires_at(&self) -> SystemTime {
        self.expires_at
    }
}

impl fmt::Debug for Pairing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pairing")
            .field("addr", &self.link.addr())
            .field("secret", &"<redacted>")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}
