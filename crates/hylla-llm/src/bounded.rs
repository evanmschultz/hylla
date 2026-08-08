//! Type-level proof that an [`Embedder`] was built with bounded HTTP timeouts.
//!
//! Replaces an allowlist grep, which is one-time and evadable (aliases, helper
//! fns, later/out-of-scan crates, or simply a DIFFERENT unbounded `Embedder`).
//! The compiler enforces this instead: runtimes that demand a
//! [`BoundedEmbedder`] cannot be handed a raw `Arc<dyn Embedder>`.

use std::sync::Arc;

use crate::traits::Embedder;

/// An [`Embedder`] whose construction went through a timeout-setting ctor.
///
/// GUARANTEE = UNFORGEABILITY OF THE WRAPPER, not secrecy of the inner value.
/// [`as_arc`](Self::as_arc) hands the inner `Arc` back, and that is fine: the
/// control is that runtimes take the WRAPPER, so an unbounded
/// `Arc<dyn Embedder>` has no path in — regardless of who may read one out.
///
/// Field private + [`new`](Self::new) crate-private ⇒ only in-crate ctors that
/// actually set `timeout` + `connect_timeout` (HYLLA §8) can mint one.
#[derive(Clone)]
pub struct BoundedEmbedder(Arc<dyn Embedder>);

impl BoundedEmbedder {
    /// Mint from an already-timeout-bounded impl. Crate-private ON PURPOSE: a
    /// public un-gated ctor would re-import grep-as-control, which is exactly
    /// what this type replaces.
    // `expect`, never `allow`: the ONLY in-crate caller lands with the bounded
    // `openai_compat` ctor (EMB2-J2b). When it does, this attribute becomes an
    // unfulfilled-expectation error under `-D warnings` and must be deleted —
    // self-clearing scaffolding rather than a permanent silencer.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "in-crate bounded ctor arrives in EMB2-J2b")
    )]
    pub(crate) fn new(inner: Arc<dyn Embedder>) -> Self {
        Self(inner)
    }

    /// Read-only borrow of the inner port, for call sites that need `&dyn`.
    pub fn as_arc(&self) -> &Arc<dyn Embedder> {
        &self.0
    }

    /// Test-only escape hatch for arbitrary (untimed) doubles.
    ///
    /// Behind the dev-dependency-only `test-doubles` feature: under resolver
    /// v2/v3 that feature is NOT unified into a `cargo build` of a binary, so
    /// the hatch structurally cannot exist in a shipped artifact — a compiler
    /// guarantee, not a convention.
    #[cfg(feature = "test-doubles")]
    pub fn from_untimed_for_tests(inner: Arc<dyn Embedder>) -> Self {
        Self(inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::traits::LlmError;
    use async_trait::async_trait;

    struct Stub;

    #[async_trait]
    impl Embedder for Stub {
        async fn embed(&self, _inputs: &[&str]) -> Result<Vec<Vec<f32>>, LlmError> {
            Ok(vec![])
        }
        fn model_id(&self) -> &str {
            "stub-embed"
        }
    }

    #[test]
    fn as_arc_returns_the_wrapped_port_without_consuming_the_wrapper() {
        let bounded = BoundedEmbedder::new(Arc::new(Stub));
        assert_eq!(bounded.as_arc().model_id(), "stub-embed");
        assert_eq!(bounded.clone().as_arc().model_id(), "stub-embed");
    }
}
