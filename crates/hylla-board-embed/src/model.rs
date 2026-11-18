//! The model port: the embedding provider.

use async_trait::async_trait;

use crate::error::PortError;

/// Whether the model can be called at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prepared {
    Ready,
    /// No key is set for the provider.
    NoKey,
}

/// The model's answer for one text.
#[derive(Debug, Clone, PartialEq)]
pub enum TextResult {
    Vector(Vec<f32>),
    /// The text is longer than the model takes.
    TooLong,
}

/// The fixed text the worker sends alone when no real piece was answered
/// in a turn. It is not board content. An answer proves only that the
/// provider answers the probe, not that any board text is at fault.
pub const PROBE_TEXT: &str = "probe";

/// Why a request got no answer. The class says what the adapter saw, not
/// who is at fault. A piece that fails alone with `ProviderWide` or
/// `Request` may be charged a try under the worker's charge rule: that is
/// a bounded retry policy (`max_tries` and the delays between tries), not
/// a finding of cause. A failed piece comes back to waiting when its text
/// or the model changes, when an orchestrator asks for it from the failed
/// list, and by itself with one more try after `failed_retry_wait_ms`.
/// `Later` pauses the provider at once: no probe, no try.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelFailure {
    /// The provider looks down for every text: no key, key refused, no
    /// credit, service down, unreachable, an error status.
    ProviderWide { reason: String },
    /// The provider itself says to come back later: a rate limit, an
    /// overload, or a gateway that cannot reach the provider behind it. A
    /// tiny probe may still get through, so no probe is sent.
    Later { reason: String },
    /// This request's content may be at fault, a timeout included.
    Request { reason: String },
    /// The request names a generation the model is not bound to. Nothing
    /// was sent.
    OtherModel,
}

/// A generation names one provider, model and width. Results are stored
/// under the generation the worker names, so the model must embed with
/// exactly that one.
#[async_trait]
pub trait Model: Send + Sync {
    /// Binds the model to `generation` and readies the provider. The worker
    /// calls it once per claim, and again when the declared generation
    /// changes. A generation the adapter cannot serve is a `PortError`.
    async fn prepare(&self, generation: &str) -> Result<Prepared, PortError>;

    /// One answer per text, in order, from the model of `generation`.
    ///
    /// The adapter must:
    /// - return `OtherModel`, sending nothing, when `generation` is not the
    ///   one it was last prepared with;
    /// - bound the whole external request by `timeout_ms`;
    /// - be safe to drop mid-call, and end the underlying request when
    ///   dropped: the worker drops the call when its own timer ends first,
    ///   and treats that as a request failure.
    async fn embed(
        &self,
        generation: &str,
        texts: Vec<String>,
        timeout_ms: i64,
    ) -> Result<Vec<TextResult>, ModelFailure>;
}
