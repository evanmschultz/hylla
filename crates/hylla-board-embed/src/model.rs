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

/// Why a request got no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelFailure {
    /// The provider fails for every text: no key, key refused, no credit,
    /// service down, timeout.
    ProviderWide { reason: String },
    /// Something about this request's content.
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
    ///   and treats that as a provider-wide failure.
    async fn embed(
        &self,
        generation: &str,
        texts: Vec<String>,
        timeout_ms: i64,
    ) -> Result<Vec<TextResult>, ModelFailure>;
}
