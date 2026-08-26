//! Shared test-only construction of a [`ContentEmbeddingRuntime`].
//!
//! Dozens of fixture sites across this crate's unit AND `tests/` targets must
//! attach a runtime; each minting its own would make every declared test value
//! a separate source of truth for what a content-embedding runtime looks like.
//!
//! Feature-gated rather than `#[cfg(test)]` because `tests/` cannot reach a
//! `cfg(test)` module, and dev-dependency-only so a shipped artifact cannot
//! contain it.

use std::num::NonZeroU32;
use std::time::Duration;

use hylla_llm::{CL100K_BASE, FallbackPolicy, GuardConfig, OpenAiCompat, TokenCounter};

use crate::embedding::ContentEmbeddingRuntime;

/// Test model identity. [`ContentEmbeddingRuntime::new`] demands byte-identity
/// with `Embedder::model_id`, so the same constant feeds both.
pub const MODEL: &str = "hylla-ingest-test-embedding-model";

/// Declared test vector width.
pub const DIMENSION: u32 = 8;

/// Unroutable loopback base — a test that reaches the network is a test that
/// asserts the wrong thing.
const BASE_URL: &str = "http://127.0.0.1:1/v1";

/// A resolved [`ContentEmbeddingRuntime`] carrying declared TEST values.
///
/// No network, no filesystem, no env: [`OpenAiCompat::bounded`] only builds a
/// reqwest client, so the helper is safe with `HYLLA_*` unset and no route out.
///
/// # Panics
/// On a failure that can only be a defect in this file's own declared values —
/// a client that cannot be built, an unwired tokenizer, or a model/embedder
/// mismatch.
#[must_use]
pub fn content_embedding_runtime() -> ContentEmbeddingRuntime {
    let embedder = OpenAiCompat::bounded(
        BASE_URL,
        MODEL,
        None,
        Duration::from_secs(1),
        Duration::from_secs(1),
    )
    .expect("bounded client build");

    ContentEmbeddingRuntime::new(
        embedder,
        GuardConfig {
            max_input_tokens: 8_192,
            margin: 0,
        },
        TokenCounter::resolve(CL100K_BASE).expect("wired tokenizer"),
        MODEL,
        NonZeroU32::new(DIMENSION).expect("nonzero test dimension"),
        FallbackPolicy::Reject,
    )
    .expect("test runtime values are self-consistent")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embedding::ContentFallback;

    #[test]
    fn content_embedding_runtime_carries_declared_test_values() {
        let runtime = content_embedding_runtime();

        assert_eq!(runtime.model(), MODEL);
        assert_eq!(runtime.embedder().model_id(), MODEL);
        assert_eq!(runtime.dimension().get(), DIMENSION);
        assert_eq!(runtime.guard().effective_cap(), 8_192);
        assert_eq!(runtime.token_counter().tokenizer_name(), CL100K_BASE);
        assert_eq!(runtime.fallback(), ContentFallback::Reject);
    }
}
