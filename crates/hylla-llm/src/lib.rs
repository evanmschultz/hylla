//! LLM seam for Hylla: embedder, chat model, and analogy judge ports.
//!
//! Hylla is a deterministic PROVIDER, not an agent harness (SPEC 1.1.20) —
//! this crate is the narrow seam where a model call is unavoidable: embedding
//! concept summaries for the analogy prefilter and judging cross-domain
//! analogy pairs. `traits` defines the abstract ports; `openai_compat` is the
//! default HTTP adapter (Ollama-compatible, `/v1/embeddings` +
//! `/v1/chat/completions`) that other crates (`hylla-concept`, `hylla-enrich`)
//! depend on only through the traits, never this module directly.

pub mod openai_compat;
pub mod traits;

pub use openai_compat::OpenAiCompat;
pub use traits::{AnalogyJudge, ChatModel, ConceptCard, Embedder, LlmError, Verdict};
