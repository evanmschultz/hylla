//! Shared test-only construction for this crate's server fixtures.
//!
//! `HyllaServer` is built at ~114 `#[cfg(test)]` sites in this crate; each one
//! minting its own runtime would make every declared test value a separate
//! source of truth for what a content-embedding runtime looks like here.

use std::num::{NonZeroU32, NonZeroUsize};
use std::sync::Arc;

use hylla_ingest::embedding::ContentEmbeddingRuntime;
use hylla_llm::{
    BatchLimits, BoundedEmbedder, CL100K_BASE, Embedder, FallbackPolicy, GuardConfig, LlmError,
    TokenCounter,
};

/// Declared aggregate budget wide enough that a fixture's inputs ride ONE
/// request — these fixtures assert server wiring, never the partition.
pub(crate) fn one_request_limits() -> BatchLimits {
    BatchLimits {
        max_batch_tokens: NonZeroUsize::new(usize::MAX).expect("non-zero"),
        max_batch_items: None,
        max_batch_bytes: None,
    }
}

/// Test model identity. [`ContentEmbeddingRuntime::new`] demands byte-identity
/// with `Embedder::model_id`, so the same constant feeds both.
const MODEL: &str = "hylla-mcp-test-embedding-model";

/// Declared test vector width.
const DIMENSION: u32 = 8;

/// Value of every component of the fixture vector. One repeated component makes
/// a persisted row exactly predictable, so a probe can assert identity rather
/// than proximity.
const COMPONENT: f32 = 0.125;

/// Declared width in the form the SQLite vector index is configured with. A
/// store built at any other width rejects on the runtime/storage dimension
/// match before an embed is ever attempted.
pub(crate) fn dimension() -> NonZeroU32 {
    NonZeroU32::new(DIMENSION).expect("nonzero test dimension")
}

/// Exact vector [`content_embedding_runtime`] produces, for probes that query
/// or assert on persisted rows.
pub(crate) fn expected_vector() -> Vec<f32> {
    vec![COMPONENT; DIMENSION as usize]
}

/// In-process fixed-vector [`Embedder`].
///
/// In-process is what makes "reaches no network" a property of the TYPE rather
/// than a bet on an address being unroutable — there is no client here to make
/// a request with.
struct FixedEmbedder;

#[async_trait::async_trait]
impl Embedder for FixedEmbedder {
    async fn embed(&self, inputs: &[&str]) -> Result<Vec<Vec<f32>>, LlmError> {
        Ok(inputs.iter().map(|_| expected_vector()).collect())
    }

    fn model_id(&self) -> &str {
        MODEL
    }
}

/// A resolved [`ContentEmbeddingRuntime`] carrying declared TEST values that
/// also EMBEDS: an ingest executes the embedder, so a runtime that only
/// constructs is not a usable fixture.
///
/// # Panics
/// On a failure that can only be a defect in this file's own declared values —
/// an unwired tokenizer, or a model/embedder mismatch.
pub(crate) fn content_embedding_runtime() -> ContentEmbeddingRuntime {
    ContentEmbeddingRuntime::new(
        BoundedEmbedder::from_double_for_tests(
            Arc::new(FixedEmbedder),
            std::time::Duration::from_secs(5),
        ),
        GuardConfig {
            max_input_tokens: 8_192,
            margin: 0,
            batch: one_request_limits(),
        },
        TokenCounter::resolve(CL100K_BASE).expect("wired tokenizer"),
        MODEL,
        dimension(),
        FallbackPolicy::Reject,
    )
    .expect("test runtime values are self-consistent")
}

/// A `split`-policy runtime capped at `max_input_tokens`, for the per-ingest
/// split-size surface.
///
/// The cap is the caller's so a fixture can sit ABOVE it unsplit: a pass that
/// came from a cap nothing reaches would prove nothing about splitting.
///
/// # Panics
/// On a failure that can only be a defect in this file's own declared values.
pub(crate) fn splitting_content_embedding_runtime(
    max_input_tokens: usize,
) -> ContentEmbeddingRuntime {
    ContentEmbeddingRuntime::new(
        BoundedEmbedder::from_double_for_tests(
            Arc::new(FixedEmbedder),
            std::time::Duration::from_secs(5),
        ),
        GuardConfig {
            max_input_tokens,
            margin: 0,
            batch: one_request_limits(),
        },
        TokenCounter::resolve(CL100K_BASE).expect("wired tokenizer"),
        MODEL,
        dimension(),
        FallbackPolicy::Split,
    )
    .expect("test runtime values are self-consistent")
}

/// A declaration for hand-built fixtures: every node routes to language
/// `fixture`, whose kinds are spelled as the fixtures store them.
pub(crate) fn eligibility_policy() -> hylla_enrich::DeclaredEligibilityPolicy {
    use hylla_model::{UnitClass, UnitRules};
    let unit = ["function", "method", "struct", "secret_child"];
    let pairs = unit
        .into_iter()
        .map(|k| (k.to_string(), UnitClass::Unit))
        .chain(
            ["block", "lock_acquire"]
                .into_iter()
                .map(|k| (k.to_string(), UnitClass::GraphOnly)),
        );
    let rules = UnitRules::new("fixture", pairs).expect("fixture kinds are distinct");
    hylla_enrich::DeclaredEligibilityPolicy::new([rules], |_| Some("fixture"))
        .expect("one language")
}

/// A settings.db holding the shipped unit declaration, artifact types and
/// prompt sets, for a server whose ingest embeds real parser output. Every
/// language is then declared as NOT requiring a language server and no server
/// row is seeded, so a fixture ingest never depends on a server installed on
/// the test host.
pub(crate) async fn unit_declared_settings() -> hylla_settings::SettingsDb {
    let settings = hylla_settings::SettingsDb::open_in_memory()
        .await
        .expect("in-memory settings.db");
    settings
        .seed_default_unit_rules()
        .await
        .expect("shipped unit-rule seed");
    settings
        .seed_default_artifact_types()
        .await
        .expect("shipped artifact types");
    hylla_workflow::seed_shipped_defaults(&settings)
        .await
        .expect("shipped prompt sets");
    let languages = settings
        .unit_language_requirements()
        .await
        .expect("read the seeded server requirements");
    for language in languages.keys() {
        settings
            .unit_language_set_requires_server(language, false)
            .await
            .expect("declare the language serverless");
    }
    settings
}

/// The shipped unit declaration in the ingest crate's own type, for a fixture
/// that drives the pipeline directly rather than through the ingest tool.
pub(crate) fn shipped_embedding_units() -> hylla_ingest::EmbeddingUnits {
    hylla_ingest::EmbeddingUnits::new(
        hylla_settings::shipped_unit_rules().expect("shipped unit-rule seed parses"),
    )
    .expect("the shipped seed declares each language once")
}

/// The shipped language set with every language declared as needing no
/// server, for a fixture that drives the pipeline directly on a host with no
/// server installed: an empty declaration refuses every code file.
pub(crate) fn serverless_languages() -> hylla_ingest::LanguageServers {
    hylla_ingest::LanguageServers::default().with_language_requirements(
        hylla_settings::shipped_language_requirements()
            .expect("shipped unit-rule seed parses")
            .into_keys()
            .map(|language| (language, false)),
    )
}

/// The pairing declaration for hand-built fixtures: every node routes to
/// language `fixture`, whose tier-2 sites sit under a `function_item` unit.
pub(crate) fn pairing_units() -> hylla_checks::DeclaredUnits {
    use hylla_model::{UnitClass, UnitRules};
    let rules = UnitRules::new("fixture", [("function_item".to_string(), UnitClass::Unit)])
        .expect("fixture kinds are distinct");
    hylla_checks::DeclaredUnits::new([rules], |_| Some("fixture")).expect("one language")
}

/// The `hylla-storage` bytes that DEFINE the trait, bound at COMPILE time.
///
/// WHY A SOURCE SCAN IS THE INSTRUMENT: Rust exposes no reflection over a
/// trait's item set — a `dyn Storage` vtable is not introspectable, and no
/// macro in THIS crate can enumerate a FOREIGN crate's trait items. The
/// defining bytes are the only thing holding the whole set, and
/// `include_str!` makes them a BUILD input, so a method added over there
/// rebuilds every guard reading them rather than waiting for a reader to
/// notice a count went stale.
pub(crate) const STORAGE_TRAIT_SRC: &str = include_str!("../../hylla-storage/src/traits.rs");

/// Names declared at the TOP level of the block whose header line starts
/// with `header`. Indentation is the block test: a trait item and an impl
/// item both sit one level in, anything deeper belongs to a default body,
/// and a column-0 `}` closes the block. A header that matches nothing
/// returns the empty set, which every guard's set equality then fails on.
pub(crate) fn method_names_in_block(src: &str, header: &str) -> std::collections::BTreeSet<String> {
    let mut names = std::collections::BTreeSet::new();
    let mut inside = false;
    for line in src.lines() {
        if !inside {
            inside = line.starts_with(header);
            continue;
        }
        if line == "}" {
            break;
        }
        let Some(item) = line.strip_prefix("    ") else {
            continue;
        };
        let item = item.strip_prefix("async ").unwrap_or(item);
        let Some(sig) = item.strip_prefix("fn ") else {
            continue;
        };
        let name: String = sig
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if !name.is_empty() {
            names.insert(name);
        }
    }
    names
}

/// The [`hylla_storage::Storage`] methods, scanned from the trait's bytes.
pub(crate) fn storage_trait_methods() -> std::collections::BTreeSet<String> {
    method_names_in_block(STORAGE_TRAIT_SRC, "pub trait Storage")
}

#[cfg(test)]
mod tests {
    use hylla_ingest::embedding::ContentFallback;

    use super::*;

    #[tokio::test]
    async fn content_embedding_runtime_embeds_in_process_at_the_declared_width() {
        let runtime = content_embedding_runtime();

        let vectors = runtime
            .embedder()
            .embed(&["alpha", "beta"])
            .await
            .expect("in-process embedder cannot fail");

        assert_eq!(vectors, vec![expected_vector(), expected_vector()]);
        assert_eq!(vectors[0].len(), runtime.dimension().get() as usize);
        assert_eq!(runtime.dimension(), dimension());
        assert_eq!(runtime.guard().effective_cap(), 8_192);
        assert_eq!(runtime.fallback(), ContentFallback::Reject);
    }
}
