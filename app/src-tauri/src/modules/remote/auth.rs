//! Admission: the first-frame token and the Origin allow-list.

use std::fmt;
use std::time::{Duration, SystemTime};

use axum::http::HeaderValue;

/// Client to server, first frame only.
pub(super) const TAG_AUTH: u8 = 0x01;
/// Carried in AUTH so a later key-exchange hello can replace it without
/// reusing the tag space.
pub(super) const PROTO_V1: u8 = 0x01;
/// ONE code and ONE reason for every pre-auth failure, so a prober cannot tell
/// which check refused it.
pub(super) const CLOSE_REJECTED: u16 = 4000;
pub(super) const REJECTED_REASON: &str = "rejected";
/// Bounds how long an unauthenticated socket may hold a slot.
pub(super) const AUTH_TIMEOUT: Duration = Duration::from_secs(5);

const SECRET_LEN: usize = 32;
const AUTH_FRAME_LEN: usize = 2 + SECRET_LEN * 2;

/// The 256-bit secret a client must present. Constructed by the caller so the
/// persistent pairing secret can replace the per-launch one without touching
/// the server.
#[derive(Clone)]
pub struct RemoteAuth {
    secret: [u8; SECRET_LEN],
    /// Checked against the wall clock at every AUTH: a timer that sleeps
    /// through a suspend cannot be what keeps an expired secret out.
    expires_at: Option<SystemTime>,
}

impl RemoteAuth {
    pub fn from_bytes(secret: [u8; SECRET_LEN]) -> Self {
        Self {
            secret,
            expires_at: None,
        }
    }

    pub fn generate() -> Result<Self, getrandom::Error> {
        let mut secret = [0u8; SECRET_LEN];
        getrandom::fill(&mut secret)?;
        Ok(Self::from_bytes(secret))
    }

    pub fn expiring_at(self, expires_at: SystemTime) -> Self {
        Self {
            expires_at: Some(expires_at),
            ..self
        }
    }

    /// Same secret and same lifetime; not a credential check, so not
    /// constant-time.
    pub(super) fn same_key(&self, other: &Self) -> bool {
        self.secret == other.secret && self.expires_at == other.expires_at
    }

    /// Whether `frame` is exactly `[TAG_AUTH, PROTO_V1] ++ 64 lowercase hex`
    /// naming this secret, while it is unexpired.
    pub(super) fn admits(&self, frame: &[u8]) -> bool {
        if frame.len() != AUTH_FRAME_LEN || frame[0] != TAG_AUTH || frame[1] != PROTO_V1 {
            return false;
        }
        if self
            .expires_at
            .is_some_and(|expiry| SystemTime::now() >= expiry)
        {
            return false;
        }
        let Some(candidate) = decode_hex(&frame[2..]) else {
            return false;
        };
        // Folded over the full width so the time taken does not reveal where
        // the first mismatching byte sits.
        let diff = self
            .secret
            .iter()
            .zip(candidate.iter())
            .fold(0u8, |acc, (a, b)| std::hint::black_box(acc | (a ^ b)));
        std::hint::black_box(diff) == 0
    }
}

impl fmt::Debug for RemoteAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RemoteAuth(<redacted>)")
    }
}

fn decode_hex(ascii: &[u8]) -> Option<[u8; SECRET_LEN]> {
    let mut out = [0u8; SECRET_LEN];
    let (pairs, _) = ascii.as_chunks::<2>();
    for (slot, pair) in out.iter_mut().zip(pairs) {
        *slot = (nibble(pair[0])? << 4) | nibble(pair[1])?;
    }
    Some(out)
}

fn nibble(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    }
}

/// Exact-match Origin allow-list. Never `Origin == Host`: a DNS-rebound page
/// satisfies that by construction.
#[derive(Debug, Clone)]
pub(super) struct OriginAllowList(Vec<String>);

impl OriginAllowList {
    pub(super) fn new(origins: Vec<String>) -> Self {
        Self(origins)
    }

    /// A missing header is refused: a browser always sends one on a WebSocket
    /// upgrade, so absence means a non-browser client the list cannot vouch for.
    pub(super) fn allows(&self, origin: Option<&HeaderValue>) -> bool {
        let Some(origin) = origin.and_then(|v| v.to_str().ok()) else {
            return false;
        };
        self.0.iter().any(|allowed| allowed == origin)
    }
}
