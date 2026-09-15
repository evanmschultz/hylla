//! Control: plain unused binding in an exhaustive destructure (the guard's
//! intended red).
use std::time::Duration;

/// Declared bounds.
pub struct Bounds {
    /// a
    pub call_timeout: Duration,
    /// b
    pub query_deadline: Duration,
}

/// Client stand-in.
#[derive(Default)]
pub struct Client {
    /// a
    pub call_timeout: Duration,
    /// b
    pub query_deadline: Duration,
}

/// query_deadline bound but never used.
pub fn session(bounds: Bounds) -> Client {
    let Bounds {
        call_timeout,
        query_deadline,
    } = bounds;
    Client {
        call_timeout,
        ..Client::default()
    }
}
