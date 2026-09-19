//! Pairing: the v2 link the pairing panel shows, naming the desktop's public
//! key and the link store's one-time offer.

use std::fmt;
use std::net::SocketAddr;
use std::time::SystemTime;

use axum::http::StatusCode;
use hylla_remote_link::handshake::{fingerprint, LinkError};
use hylla_remote_link::link::LinkFormatError;

use super::link_store::{Device, LinkStoreError};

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
    Fingerprint(LinkError),
    /// A value the link cannot carry exactly, such as an admission bound that is not whole
    /// milliseconds.
    Link(LinkFormatError),
}

impl fmt::Display for PairingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Store(e) => write!(f, "{e}"),
            Self::Link(e) => write!(f, "no pairing link to show: {e}"),
            Self::UnspecifiedHost(addr) => write!(
                f,
                "remote terminal is bound to {addr}, which a phone cannot dial; declare an explicit address to show a pairing link"
            ),
            Self::Fingerprint(e) => write!(f, "no key fingerprint to show: {e}"),
        }
    }
}

impl PairingError {
    /// On-disk or OS state rather than the declaration: the app still launches
    /// so the operator can repair it from inside.
    pub fn is_state(&self) -> bool {
        match self {
            Self::Store(e) => e.is_state(),
            Self::UnspecifiedHost(_) | Self::Link(_) => false,
            Self::Fingerprint(_) => true,
        }
    }
}

impl std::error::Error for PairingError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Store(e) => Some(e),
            Self::Fingerprint(e) => Some(e),
            Self::Link(e) => Some(e),
            Self::UnspecifiedHost(_) => None,
        }
    }
}

/// An enrolled phone as the panel lists it: its key only as the fingerprint
/// the phone shows for itself, so the operator can tell which to revoke.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairedDevice {
    pub id: String,
    pub label: String,
    pub enrolled_at: SystemTime,
    pub expires_at: SystemTime,
    pub fingerprint: String,
}

impl PairedDevice {
    pub(super) fn of(device: &Device) -> Result<Self, PairingError> {
        Ok(Self {
            id: device.id.clone(),
            label: device.label.clone(),
            enrolled_at: device.enrolled_at,
            expires_at: device.expires_at,
            fingerprint: fingerprint(&device.public).map_err(PairingError::Fingerprint)?,
        })
    }
}

/// What the pairing panel shows. No `Display`: the link holds the one-time
/// secret, so rendering it is an explicit call.
pub struct Pairing {
    link: hylla_remote_link::link::PairingLink,
    expires_at: SystemTime,
    fingerprint: String,
    devices: Vec<PairedDevice>,
}

impl Pairing {
    /// Read under the same store lock as the offer, so the list and the link
    /// describe one moment.
    pub(super) fn new(
        link: hylla_remote_link::link::PairingLink,
        expires_at: SystemTime,
        devices: Vec<PairedDevice>,
    ) -> Result<Self, PairingError> {
        Ok(Self {
            fingerprint: fingerprint(link.desktop_key()).map_err(PairingError::Fingerprint)?,
            link,
            expires_at,
            devices,
        })
    }

    pub fn link(&self) -> String {
        self.link.to_link_string()
    }

    pub fn expires_at(&self) -> SystemTime {
        self.expires_at
    }

    /// The desktop key's fingerprint, which a paired phone shows for the
    /// desktop it pinned.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    pub fn devices(&self) -> &[PairedDevice] {
        &self.devices
    }
}

impl fmt::Debug for Pairing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pairing")
            .field("addr", &self.link.addr())
            .field("secret", &"<redacted>")
            .field("expires_at", &self.expires_at)
            .field("fingerprint", &self.fingerprint)
            .field("devices", &self.devices)
            .finish()
    }
}
