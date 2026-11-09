//! Request-boundary accounting without retaining source text or credentials.

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Provider accounting is distinct from a caller's local token estimate.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct EmbeddingUsage {
    /// Provider-reported input tokens. A present usage object must name them.
    pub prompt_tokens: u64,
    /// Some compatible endpoints report input tokens without a total.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<u64>,
}

/// A safe classification, without provider bodies, URLs or input text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbeddingRequestOutcome {
    /// The returned vectors passed the adapter's checks.
    Accepted,
    /// The HTTP exchange exceeded its declared timeout.
    Timeout,
    /// The exchange failed before a complete response body arrived.
    Transport,
    /// The endpoint returned a non-success status.
    Status,
    /// The response could not be decoded, including malformed usage.
    Decode,
    /// The response returned the wrong number of vectors.
    CountMismatch,
    /// The returned vectors did not match the declared width.
    WidthMismatch,
}

/// One completed HTTP attempt, even when embedding fails.
///
/// Each guard bisection reaches this boundary separately. Callers aggregate the
/// reports rather than mistaking a logical batch for one HTTP request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddingRequestReport {
    /// One invocation of the HTTP send boundary, not a planned batch count.
    pub http_requests: u64,
    /// Number of inputs in this request, including reissued inputs.
    pub input_count: usize,
    /// Monotonic elapsed time from send through response validation.
    pub elapsed: Duration,
    /// Absent when no response headers arrived.
    pub status: Option<u16>,
    /// Missing accounting is unknown, never zero.
    pub usage: Option<EmbeddingUsage>,
    /// Safe classification; the normal result retains the original typed error.
    pub outcome: EmbeddingRequestOutcome,
}

/// Hook failures must stop the caller, not disappear into a telemetry log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum EmbeddingHookError {
    /// The caller refused the next request before HTTP.
    #[error("embedding request admission refused")]
    AdmissionRefused,
    /// The caller could not record the completed request.
    #[error("embedding request observer failed")]
    ObserverFailed,
}

/// Optional caller-owned accounting and admission at the real HTTP boundary.
///
/// `admit` can count the exact inputs with the caller's tokenizer and reserve
/// its own budget. Implementations must synchronize reservations when shared by
/// concurrent requests. Inputs are borrowed only for admission, never retained
/// in a report. No production cap or retry policy is supplied by this hook.
/// Callbacks must not block. Cancellation after send may prevent `observe`;
/// callers must keep admission reservations for such in-flight attempts.
pub trait EmbeddingRequestObserver: Send + Sync {
    /// Reserve this request before any HTTP send; a refusal sends nothing.
    fn admit(&self, inputs: &[&str]) -> Result<(), EmbeddingHookError>;

    /// Record a completed attempt, including failures, before its result returns.
    fn observe(&self, report: &EmbeddingRequestReport) -> Result<(), EmbeddingHookError>;
}
