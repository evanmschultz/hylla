//! Probe: does an exhaustive no-rest destructure red clippy -D warnings when a
//! declared bound is NOT applied to the client? Three evasions below.
use std::time::Duration;

/// Declared bounds.
pub struct Bounds {
    /// a
    pub call_timeout: Duration,
    /// b
    pub query_deadline: Duration,
    /// c
    pub ready_deadline: Duration,
    /// d
    pub max_sessions: usize,
}

/// Client stand-in.
#[derive(Default)]
pub struct Client {
    /// a
    pub call_timeout: Duration,
    /// b
    pub query_deadline: Duration,
    /// c
    pub ready_deadline: Duration,
}

/// Evasion 1: `field: _` placeholder; Evasion 2: read-but-not-applied
/// (tracing-style log); Evasion 3: underscore-prefixed binding.
pub fn session(bounds: Bounds) -> Client {
    let Bounds {
        call_timeout,
        query_deadline: _,
        ready_deadline,
        max_sessions: _max_sessions,
    } = bounds;
    eprintln!("declared ready_deadline {ready_deadline:?}");
    Client {
        call_timeout,
        ..Client::default()
    }
}
