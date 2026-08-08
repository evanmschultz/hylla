//! The ONE shared cascade→[`crate::embedding::ContentEmbeddingRuntime`] resolver.
//!
//! WHY HERE: the resolver was CLI-local (`hylla-cli/src/cmd/common.rs`), so MCP,
//! devserver, and Tauri published ingests with no embedding runtime at all — the
//! DL-161 graph-validity defect. Every surface must resolve IDENTICALLY, so the
//! single definition lives in this crate, not in `embedding.rs` (2400+ lines).
//! The CLI original leaned on untyped `Context`/`ensure!` error strings, which a
//! library crate may not use (§8: `thiserror` typed, never the binary-edge crate)
//! — hence the typed error below. This droplet lays only that error foundation;
//! the resolver fn arrives with EMB2-A-fn.

use thiserror::Error;

/// Fail-loud reasons a content-embedding runtime could not be resolved.
///
/// Every variant names the DECLARATION at fault: a missing key is invalid input
/// the surface REJECTS before publication, never a Hylla-chosen default nor a
/// silent vector-less downgrade (DL-161, §1 HARDCODES-NOTHING). Payload-carrying
/// variants (dimension disagreement, wrapped sources) land in EMB2-A-err-payload.
#[derive(Debug, Error)]
pub enum ContentRuntimeError {
    /// Corpus opened vector-less, so an embedding has nowhere to land. Formerly
    /// an `Ok(None)` silent downgrade; DL-161 makes it a reject.
    #[error("corpus was opened vector-less; declare models.embed_content.embedding_dim")]
    CorpusWidthUnresolved,
    /// Model entry present but declares no width — cannot guess one.
    #[error("models.embed_content.embedding_dim is required")]
    MissingEmbeddingDim,
    /// No tokenizer, so the §6.3.2 pre-flight token guard cannot count input.
    #[error("models.embed_content.tokenizer is required to count embedding input tokens")]
    MissingTokenizer,
    /// No input cap, so the guard has no bound to enforce (NO SILENT CAPS).
    #[error("models.embed_content.max_input_tokens is required")]
    MissingMaxInputTokens,
    /// No over-cap policy; split-vs-reject is the operator's call, never ours.
    #[error("models.embed_content.fallback_policy is required (split|reject for content)")]
    MissingFallbackPolicy,
    /// `auth_mode = "api_key"` but the NAMED variable is unset/blank. Carries the
    /// variable NAME only — the secret value never enters an error, log, or store.
    #[error("api key environment variable `{var}` (providers.<p>.key_env_var) is unset or blank")]
    ApiKeyEnvVarUnset {
        /// Variable name declared by `providers.<p>.key_env_var`.
        var: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unset_api_key_display_names_the_variable_never_a_value() {
        let err = ContentRuntimeError::ApiKeyEnvVarUnset {
            var: "OPENROUTER_API_KEY".to_string(),
        };
        let rendered = err.to_string();
        assert!(rendered.contains("OPENROUTER_API_KEY"), "{rendered}");
    }
}
