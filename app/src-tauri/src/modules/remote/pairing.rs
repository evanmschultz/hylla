//! Pairing: the v2 link the pairing panel shows, naming the desktop's public
//! key and the link store's one-time offer.

use std::fmt;
use std::net::SocketAddr;
use std::time::SystemTime;

use axum::http::StatusCode;
use hylla_remote_link::camera;
use hylla_remote_link::handshake::{fingerprint, LinkError};
use hylla_remote_link::link::LinkFormatError;
use qrcode::render::svg;
use qrcode::types::QrError;
use qrcode::{EcLevel, QrCode};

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
    /// The link does not fit a QR code; the panel would otherwise show a link
    /// with no code beside it.
    Qr(QrError),
    /// An address asked for that nothing here listens on.
    NotServed(SocketAddr),
    /// No network to offer at all.
    NoAddress,
}

impl fmt::Display for PairingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Store(e) => write!(f, "{e}"),
            Self::Link(e) => write!(f, "no pairing link to show: {e}"),
            Self::UnspecifiedHost(addr) => write!(
                f,
                "Pairing listens on {addr}, which a phone cannot dial. Pick this computer's own address."
            ),
            Self::Fingerprint(e) => write!(f, "no key fingerprint to show: {e}"),
            Self::Qr(e) => write!(f, "no pairing QR code to show: {e}"),
            Self::NotServed(addr) => write!(
                f,
                "Pairing would send your phone to {addr}, which this computer is not listening on."
            ),
            Self::NoAddress => f.write_str(
                "None of the networks picked for pairing is on this computer now. Join Wi-Fi or start Tailscale.",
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
            Self::UnspecifiedHost(_)
            | Self::Link(_)
            | Self::Qr(_)
            | Self::NotServed(_)
            | Self::NoAddress => false,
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
            Self::Qr(e) => Some(e),
            Self::UnspecifiedHost(_) | Self::NotServed(_) | Self::NoAddress => None,
        }
    }
}

/// Why one phone's last attempt did not land. Per device and never per link:
/// the question a user asks is "why will THIS phone not connect", and a single
/// link-wide reason answers it for at most one of them.
///
/// Only what the desktop can attribute to a phone the panel STILL LISTS. A gate
/// or Origin refusal happens before any phone is named; a phone that lost its
/// network sends nothing at all; and an expiry takes the row with it, because
/// the panel prunes before it reads. None of the three has a row to sit on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaultKind {
    /// A hello named this phone and the reply proving its key did not open.
    WrongKey,
    /// The desktop was holding every phone off.
    DesktopPaused,
}

impl FaultKind {
    /// The wire name the panel keys its wording on; stable across renames here.
    pub fn name(self) -> &'static str {
        match self {
            Self::WrongKey => "wrongKey",
            Self::DesktopPaused => "desktopPaused",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceFault {
    pub kind: FaultKind,
    pub at: SystemTime,
}

/// An enrolled phone as the panel lists it: its key only as the fingerprint
/// the phone shows for itself, so the operator can tell which to revoke.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairedDevice {
    pub has_resumed: Option<bool>,
    pub id: String,
    pub label: String,
    pub enrolled_at: SystemTime,
    pub expires_at: SystemTime,
    pub fingerprint: String,
    /// Cleared the moment this phone proves itself, so a row carrying one is a
    /// phone that has not connected since.
    pub last_fault: Option<DeviceFault>,
}

impl PairedDevice {
    pub(super) fn of(
        device: &Device,
        last_fault: Option<DeviceFault>,
    ) -> Result<Self, PairingError> {
        Ok(Self {
            id: device.id.clone(),
            label: device.label.clone(),
            has_resumed: device.has_resumed,
            enrolled_at: device.enrolled_at,
            expires_at: device.expires_at,
            fingerprint: fingerprint(&device.public).map_err(PairingError::Fingerprint)?,
            last_fault,
        })
    }
}

/// A phone the desktop unpaired by itself, and what earned it. A device that
/// vanishes from the list with no reason beside it is indistinguishable from a
/// bug, so the panel is owed this.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoRevoked {
    pub label: String,
    pub fingerprint: String,
    /// Failed authentications that reached the declared limit.
    pub failures: usize,
}

/// Camera is optional: a wrapper that fails must not hide the original code.
#[derive(Debug, serde::Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CameraQr {
    Ready { svg: String },
    Address,
    TooLong,
}

/// What the pairing panel shows. No `Display`: the link holds the one-time
/// secret, so rendering it is an explicit call.
pub struct Pairing {
    link: hylla_remote_link::link::PairingLink,
    /// Holds the same one-time secret as `link`.
    qr_svg: String,
    expires_at: SystemTime,
    fingerprint: String,
    devices: Vec<PairedDevice>,
    auto_revoked: Vec<AutoRevoked>,
}

impl Pairing {
    /// Read under the same store lock as the offer, so the list and the link
    /// describe one moment.
    pub(super) fn new(
        link: hylla_remote_link::link::PairingLink,
        expires_at: SystemTime,
        devices: Vec<PairedDevice>,
        auto_revoked: Vec<AutoRevoked>,
    ) -> Result<Self, PairingError> {
        // M, not Q or H: the code is read off a screen, which has glare but
        // no smudge or tear; the extra recovery would grow the version and
        // shrink each module at the same panel size, which is what makes a
        // camera miss a screen.
        let qr = QrCode::with_error_correction_level(link.to_link_string(), EcLevel::M)
            .map_err(PairingError::Qr)?;
        Ok(Self {
            fingerprint: fingerprint(link.desktop_key()).map_err(PairingError::Fingerprint)?,
            qr_svg: qr.render::<svg::Color>().build(),
            link,
            expires_at,
            devices,
            auto_revoked,
        })
    }

    pub fn link(&self) -> String {
        self.link.to_link_string()
    }

    /// `link()` as a QR code in SVG, quiet zone included: the camera needs it to
    /// find the code against whatever surrounds the panel.
    pub fn qr_svg(&self) -> &str {
        &self.qr_svg
    }

    /// Render outside the store lock, using the same decoder as an OS open.
    pub fn camera_qr(&self) -> CameraQr {
        const SCHEME: &str = "hylla";
        let Some(wrapper) = camera::encode(&self.link, SCHEME) else {
            return CameraQr::TooLong;
        };
        if camera::opened(&wrapper, SCHEME).is_none() {
            return CameraQr::Address;
        }
        // Version 16: 81 modules plus the four-module quiet zone on each
        // side. The panel leaves 200 CSS px after padding, about 2.25 per
        // module. A larger code fits the wire but gets harder to scan.
        const MAX_CAMERA_MODULES: usize = 81;
        match QrCode::with_error_correction_level(wrapper, EcLevel::M) {
            Ok(qr) if qr.width() <= MAX_CAMERA_MODULES => CameraQr::Ready {
                svg: qr.render::<svg::Color>().build(),
            },
            _ => CameraQr::TooLong,
        }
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

    /// Phones this desktop unpaired on its own, newest last. An entry goes as
    /// soon as its phone pairs again.
    pub fn auto_revoked(&self) -> &[AutoRevoked] {
        &self.auto_revoked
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
            .field("auto_revoked", &self.auto_revoked)
            .finish()
    }
}
