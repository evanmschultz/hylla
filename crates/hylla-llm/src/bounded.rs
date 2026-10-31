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
/// actually set `timeout` + `connect_timeout` (HYLLA §8), or the test hatch's
/// required deadline, can mint one. No route mints an untimed one.
#[derive(Clone)]
pub struct BoundedEmbedder(Arc<dyn Embedder>);

impl BoundedEmbedder {
    /// Mint from an already-timeout-bounded impl. Crate-private ON PURPOSE: a
    /// public un-gated ctor would re-import grep-as-control, which is exactly
    /// what this type replaces.
    pub(crate) fn new(inner: Arc<dyn Embedder>) -> Self {
        Self(inner)
    }

    /// Read-only borrow of the inner port, for call sites that need `&dyn`.
    pub fn as_arc(&self) -> &Arc<dyn Embedder> {
        &self.0
    }

    /// Wraps an in-process test double in a REQUIRED wall-clock deadline.
    ///
    /// A hung embedder is a silent failure, so no build may mint an untimed
    /// one — including a test build. The deadline bounds the whole `embed`
    /// call, connect phase included, because a double exposes no client whose
    /// `timeout`/`connect_timeout` could be set. Expiry is
    /// [`LlmError::Timeout`](crate::LlmError::Timeout), the same class a bounded HTTP client reports, so
    /// callers exercise the real failure path. Tests pass a SHORT value.
    #[cfg(feature = "test-doubles")]
    pub fn from_double_for_tests(inner: Arc<dyn Embedder>, timeout: std::time::Duration) -> Self {
        Self(Arc::new(DeadlineEmbedder { inner, timeout }))
    }
}

/// Enforces the test hatch's deadline around every `embed` call.
#[cfg(feature = "test-doubles")]
struct DeadlineEmbedder {
    inner: Arc<dyn Embedder>,
    timeout: std::time::Duration,
}

#[cfg(feature = "test-doubles")]
#[async_trait::async_trait]
impl Embedder for DeadlineEmbedder {
    async fn embed(&self, inputs: &[&str]) -> Result<Vec<Vec<f32>>, crate::traits::LlmError> {
        tokio::time::timeout(self.timeout, self.inner.embed(inputs))
            .await
            // `connect_phase` is unknowable here: the deadline sits above the transport.
            .map_err(|_elapsed| crate::traits::LlmError::Timeout {
                connect_phase: false,
            })?
    }

    async fn embed_signalled(
        &self,
        inputs: &[&str],
    ) -> Result<crate::traits::Embedded, crate::traits::LlmError> {
        tokio::time::timeout(self.timeout, self.inner.embed_signalled(inputs))
            .await
            .map_err(|_elapsed| crate::traits::LlmError::Timeout {
                connect_phase: false,
            })?
    }

    fn model_id(&self) -> &str {
        self.inner.model_id()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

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

    /// The inner client's own bound sits past the outer guard and the server
    /// never answers, so the only thing that can end the call inside the guard
    /// is the hatch's deadline. The outer bound turns a hatch that stopped
    /// enforcing it into a red test, not a hung suite.
    #[tokio::test]
    async fn test_hatch_deadline_fails_a_never_answering_provider_with_typed_timeout() {
        let base_url = hylla_test_support::fixture_server::spawn_silent_server();
        let inner_bound = Duration::from_secs(600);
        let slow = Arc::new(
            crate::OpenAiCompat::new(base_url, "stub-embed", None, inner_bound, inner_bound)
                .expect("client builds"),
        );
        let bounded = BoundedEmbedder::from_double_for_tests(slow, Duration::from_millis(200));

        let outcome =
            tokio::time::timeout(Duration::from_secs(20), bounded.as_arc().embed(&["hello"]))
                .await
                .expect(
                    "hatch deadline must end the call; an unbounded hang reached the outer bound",
                );

        let err = outcome.expect_err("silent provider must fail");
        assert!(matches!(err, LlmError::Timeout { .. }), "got {err:?}");
    }

    /// The deadline must not alter a call that finishes in time.
    #[tokio::test]
    async fn test_hatch_passes_through_results_and_model_id_within_deadline() {
        let bounded =
            BoundedEmbedder::from_double_for_tests(Arc::new(Stub), Duration::from_secs(5));
        assert_eq!(bounded.as_arc().model_id(), "stub-embed");
        assert_eq!(
            bounded.as_arc().embed(&[]).await.expect("stub answers"),
            Vec::<Vec<f32>>::new()
        );
    }
}
