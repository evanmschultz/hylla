//! The worker's settings, all passed in by its caller.

/// Every limit and wait the worker uses. Times are milliseconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub lease_ms: i64,
    /// Renew the lease when less than this is left.
    pub renew_when_left_ms: i64,
    /// Lease time kept back from a model call, so the publication that
    /// follows still runs under a live lease.
    pub lease_margin_ms: i64,
    pub request_timeout_ms: i64,
    pub batch_pieces: u32,
    pub close_page: u32,
    pub fill_page: u32,
    pub first_delay_ms: i64,
    pub max_delay_ms: i64,
    /// At this many failed tries the store marks a piece failed.
    pub max_tries: u32,
    pub no_key_wait_ms: i64,
    pub idle_wait_ms: i64,
    /// How long a piece policy holds back waits before it is read again.
    pub held_wait_ms: i64,
    /// How long a failed piece waits before the worker gives it one more try.
    pub failed_retry_wait_ms: i64,
}
