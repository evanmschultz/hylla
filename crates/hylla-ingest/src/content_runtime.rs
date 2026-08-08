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

use std::num::NonZeroU32;

use hylla_config::{ConfigError, Provenance};
use hylla_llm::LlmError;
use thiserror::Error;

use crate::embedding::EmbeddingRuntimeError;

/// Fail-loud reasons a content-embedding runtime could not be resolved.
///
/// Every variant names the DECLARATION at fault: a missing key is invalid input
/// the surface REJECTS before publication, never a Hylla-chosen default nor a
/// silent vector-less downgrade (DL-161, §1 HARDCODES-NOTHING). Payload-carrying
/// variants keep the underlying typed source rather than restating it as prose.
/// Deliberately NOT `PartialEq`/`Eq`: wrapped sources need not be either.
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
    /// Model-entry width contradicts the width the corpus was opened at. Carries
    /// BOTH widths AND BOTH provenances so the operator sees which declaration
    /// disagreed with which; Hylla coerces to neither side.
    #[error(
        "models.embed_content.embedding_dim {entry_dim} (from {entry_provenance}) disagrees with the width the corpus was opened at, {corpus_dim} (from {corpus_provenance})"
    )]
    DimensionMismatch {
        /// Width declared by the `models.embed_content` entry.
        entry_dim: NonZeroU32,
        /// Layer that supplied `entry_dim`.
        entry_provenance: Provenance,
        /// Width the corpus vector index was opened at.
        corpus_dim: NonZeroU32,
        /// Layer that supplied `corpus_dim`.
        corpus_provenance: Provenance,
    },
    /// `models.embed_content` names no resolvable provider/model route; the
    /// cascade's own typed reason is kept as the source, never restated.
    #[error("resolve models.embed_content provider route")]
    ProviderRouteUnresolved(#[from] ConfigError),
    /// Declared tokenizer is not one this build can construct, so the §6.3.2
    /// pre-flight guard cannot be armed. Names the DECLARED tokenizer.
    #[error("models.embed_content.tokenizer `{tokenizer}` could not be resolved")]
    TokenizerUnresolved {
        /// Tokenizer id declared by `models.embed_content.tokenizer`.
        tokenizer: String,
        /// Underlying resolve failure.
        #[source]
        source: LlmError,
    },
    /// A declared token count exceeds this platform's `usize`. Names the KEY so
    /// the operator knows which declaration to shrink.
    #[error("{key} value {value} exceeds this platform's usize")]
    TokenCountOverflow {
        /// Overflowing key: `…max_input_tokens` or `…margin`.
        key: String,
        /// Declared value that would not convert.
        value: u64,
    },
    /// Declared fallback token has no counterpart in the embedding fallback
    /// domain — bridged by the SHARED canonical token, never a hand-written map.
    #[error("models.embed_content.fallback_policy `{token}` maps to no embedding fallback policy")]
    FallbackPolicyUnmapped {
        /// The declared, unmapped token.
        token: String,
    },
    /// Dependencies resolved; the runtime rejected them (blank or mismatched
    /// model id, content-illegal `resummarize`).
    #[error("construct the content embedding runtime")]
    RuntimeInvalid(#[from] EmbeddingRuntimeError),
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use camino::Utf8PathBuf;

    use super::*;

    #[test]
    fn unset_api_key_display_names_the_variable_never_a_value() {
        let err = ContentRuntimeError::ApiKeyEnvVarUnset {
            var: "OPENROUTER_API_KEY".to_string(),
        };
        let rendered = err.to_string();
        assert!(rendered.contains("OPENROUTER_API_KEY"), "{rendered}");
    }

    /// The key-resolution variant is the ONLY place a secret could leak; lock
    /// the shape so a later `value`/source field cannot smuggle one into `{:?}`.
    #[test]
    fn key_resolution_debug_never_carries_the_secret_value() {
        let secret = "sk-fake-0123456789abcdef";
        let err = ContentRuntimeError::ApiKeyEnvVarUnset {
            var: "OPENROUTER_API_KEY".to_string(),
        };
        let debug = format!("{err:?}");
        assert!(!debug.contains(secret), "{debug}");
        assert!(debug.contains("OPENROUTER_API_KEY"), "{debug}");
    }

    #[test]
    fn dimension_mismatch_displays_both_widths_and_both_provenances() {
        let err = ContentRuntimeError::DimensionMismatch {
            entry_dim: NonZeroU32::new(1536).expect("nonzero"),
            entry_provenance: Provenance::File(Utf8PathBuf::from("/etc/hylla/config.toml")),
            corpus_dim: NonZeroU32::new(384).expect("nonzero"),
            corpus_provenance: Provenance::Env("HYLLA_MODELS__EMBED_CONTENT".to_string()),
        };
        let rendered = err.to_string();
        assert!(rendered.contains("1536"), "{rendered}");
        assert!(
            rendered.contains("file:/etc/hylla/config.toml"),
            "{rendered}"
        );
        assert!(rendered.contains("384"), "{rendered}");
        assert!(
            rendered.contains("env:HYLLA_MODELS__EMBED_CONTENT"),
            "{rendered}"
        );
    }

    #[test]
    fn provider_route_displays_the_key_and_keeps_the_typed_source() {
        let err = ContentRuntimeError::ProviderRouteUnresolved(ConfigError::SecretEnvVarUnset {
            var: "OPENROUTER_API_KEY".to_string(),
        });
        let rendered = err.to_string();
        assert!(rendered.contains("models.embed_content"), "{rendered}");
        assert!(err.source().is_some(), "typed source dropped");
    }

    #[test]
    fn tokenizer_unresolved_displays_the_declared_tokenizer_name() {
        let err = ContentRuntimeError::TokenizerUnresolved {
            tokenizer: "not-a-tokenizer".to_string(),
            source: LlmError::UnknownTokenizer {
                name: "not-a-tokenizer".to_string(),
            },
        };
        let rendered = err.to_string();
        assert!(rendered.contains("not-a-tokenizer"), "{rendered}");
        assert!(err.source().is_some(), "typed source dropped");
    }

    #[test]
    fn token_count_overflow_displays_the_offending_key() {
        let err = ContentRuntimeError::TokenCountOverflow {
            key: "models.embed_content.max_input_tokens".to_string(),
            value: u64::MAX,
        };
        let rendered = err.to_string();
        assert!(
            rendered.contains("models.embed_content.max_input_tokens"),
            "{rendered}"
        );
    }

    #[test]
    fn fallback_policy_unmapped_displays_the_declared_token() {
        let err = ContentRuntimeError::FallbackPolicyUnmapped {
            token: "resummarize".to_string(),
        };
        let rendered = err.to_string();
        assert!(rendered.contains("resummarize"), "{rendered}");
    }

    #[test]
    fn runtime_invalid_displays_the_stage_and_keeps_the_typed_source() {
        let err = ContentRuntimeError::RuntimeInvalid(EmbeddingRuntimeError::BlankModel);
        let rendered = err.to_string();
        assert!(rendered.contains("content embedding runtime"), "{rendered}");
        assert!(err.source().is_some(), "typed source dropped");
    }
}
