//! Admission constants and the Origin allow-list; the Noise handshake itself is
//! in `server.rs`.

use std::time::Duration;

use axum::http::HeaderValue;

/// ONE code and ONE reason for every pre-admission failure, so a prober cannot
/// tell which check refused it.
pub(super) const CLOSE_REJECTED: u16 = 4000;
pub(super) const REJECTED_REASON: &str = "rejected";
/// Bounds the whole handshake, CONFIRM included, so an unadmitted socket
/// cannot hold a slot.
pub(crate) const AUTH_TIMEOUT: Duration = Duration::from_secs(5);

/// Exact-match Origin allow-list. Never `Origin == Host`: a DNS-rebound page
/// satisfies that by construction.
#[derive(Debug, Clone)]
pub(super) struct OriginAllowList(Vec<String>);

impl OriginAllowList {
    pub(super) fn new(origins: Vec<String>) -> Self {
        Self(origins)
    }

    /// A missing header is admitted to the handshake: the phone's native
    /// client sends none, and the Noise handshake, not the header, is what
    /// authenticates it. A browser always sends one, so a page from a foreign
    /// origin is still refused before it can try.
    pub(super) fn allows(&self, origin: Option<&HeaderValue>) -> bool {
        let Some(origin) = origin else {
            return true;
        };
        let Ok(origin) = origin.to_str() else {
            return false;
        };
        self.0.iter().any(|allowed| allowed == origin)
    }
}
