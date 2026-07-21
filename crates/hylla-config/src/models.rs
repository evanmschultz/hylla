//! Per-algorithm model + tiering config family: the `models.<algo_id>`
//! cascade keypath family (SPEC §7.7; DL-41 tiering amendment; plan Em3).
//!
//! Each algorithm registered in the algorithm registry (§4.3 — e.g.
//! `dm_llm`, `summarization`, `concept_extraction`, embeddings) resolves its
//! model + effort INDEPENDENTLY from `models.<algo_id>`. The value shape is a
//! TABLE, NOT a bare scalar:
//!
//! ```toml
//! [models.summarization]
//! model = "openai/gpt-5-mini"      # provider-prefixed identifier (required)
//! reasoning_effort = "low"          # low|medium|high|xhigh (optional)
//! max_input_tokens = 8192           # embedding algos only (optional)
//! tokenizer = "cl100k_base"         # embedding algos only (optional)
//! fallback_policy = "resummarize"   # resummarize|split|reject (optional)
//! margin = 64                       # tokens; effective_cap = cap − margin (optional)
//! ```
//!
//! Fail-loud, no silent coercion (§1.1.22, §7.7):
//! - A BARE SCALAR at `models.<algo_id>` (the pre-DL-41 form) is REJECTED with
//!   [`ConfigError::BareScalarModel`] — the operator must migrate to the table,
//!   never silently reinterpreted as `.model`.
//! - `.model` unset at every layer = [`ConfigError::MissingKey`]; empty/blank =
//!   [`ConfigError::EmptyModelId`] (there is no bundled algorithm-model default,
//!   §7.7 "No bundled ALGORITHM-MODEL defaults").
//! - `.reasoning_effort` / `.fallback_policy` outside their normalized domains =
//!   typed [`ConfigError::UnsupportedEffort`] / [`ConfigError::UnsupportedFallbackPolicy`].
//! - `.max_input_tokens` ≤ 0 = [`ConfigError::InvalidModelCap`] (caps are always
//!   on, no `0 = unlimited`).
//! - `.margin` &lt; 0 = [`ConfigError::InvalidModelMargin`]; absent = 0 (no buffer,
//!   effective cap = hard cap — the hard cap still enforces, so absence is not a
//!   silent cap). Read via [`ModelEntry::margin_tokens`].
//! - The field is syntactically OPTIONAL (a non-embedding algo has no cap), so
//!   absence resolves to `None`. An algo KNOWN to embed must NOT read that
//!   `None` as "uncapped" (§1.1.22 NO SILENT CAPS): the embedding guard/wiring
//!   consumer calls [`ModelEntry::require_max_input_tokens`], which fails loud
//!   with [`ConfigError::MissingEmbeddingCap`] — the cap-required check lives in
//!   this config authority, never punted to a downstream default-coercion.
//!
//! Provider-CAPABILITY validation (e.g. a provider that rejects `reasoning_effort`)
//! is the adapter/consumer's job at map time — this layer validates only that the
//! value is in the normalized domain. Settings-change vector invalidation (§6.3.2.5)
//! rides the E4/Em2 storage units; here it is a documentation note only.

use crate::ConfigError;
use crate::cascade::Cascade;
use crate::provenance::Resolved;

/// Normalized reasoning-effort tier (SPEC §7.7 domain `low|medium|high|xhigh`).
///
/// Adapter-mapped per provider by the consumer (a provider without effort
/// support + a non-default value = a typed fail-loud error at map time, NOT
/// here — this layer only pins membership in the normalized domain).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReasoningEffort {
    /// Least reasoning (default enrichment-summary tier).
    Low,
    /// Medium reasoning.
    Medium,
    /// High reasoning (concept mapping tier).
    High,
    /// Maximum reasoning (largest corpora / hardest passes).
    XHigh,
}

impl ReasoningEffort {
    /// Parse a normalized effort token, case-insensitive; `None` for any token
    /// outside the domain (the caller turns `None` into a typed error naming
    /// the algo + offending value, never a silent default).
    #[must_use]
    pub fn from_normalized(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            "xhigh" => Some(Self::XHigh),
            _ => None,
        }
    }

    /// The canonical lowercase token, for round-trip + adapter mapping.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::XHigh => "xhigh",
        }
    }
}

/// Over-cap embedding fallback policy (SPEC §6.3.2 phase matrix).
///
/// PHASE VALIDITY (`resummarize` invalid for content embeddings, etc.) is the
/// consuming phase's check — this layer only pins the domain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FallbackPolicy {
    /// Regenerate a shorter summary targeting `effective_cap` (summary phase).
    Resummarize,
    /// Split the node into semantic fragments (§6.10 cascade).
    Split,
    /// Terminal: persist an `embedding_rejected` flag, reported.
    Reject,
}

impl FallbackPolicy {
    /// Parse a normalized policy token, case-insensitive; `None` outside domain.
    #[must_use]
    pub fn from_normalized(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "resummarize" => Some(Self::Resummarize),
            "split" => Some(Self::Split),
            "reject" => Some(Self::Reject),
            _ => None,
        }
    }

    /// The canonical lowercase token.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Resummarize => "resummarize",
            Self::Split => "split",
            Self::Reject => "reject",
        }
    }
}

/// A resolved `models.<algo_id>` table entry, each field provenance-tracked.
///
/// `model` is mandatory; the rest are `None` when unset (an algo that never
/// embeds has no `max_input_tokens`/`tokenizer`/`fallback_policy`, a non-effort
/// provider has no `reasoning_effort`). Absence is a genuine `None`, never a
/// guessed value — a PRESENT-but-malformed field is a loud typed error instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelEntry {
    /// Provider-prefixed model identifier (the former scalar's meaning).
    pub model: Resolved<String>,
    /// Reasoning-effort tier, if configured.
    pub reasoning_effort: Option<Resolved<ReasoningEffort>>,
    /// Embedding input-token cap (`> 0`), embedding algos only, if configured.
    pub max_input_tokens: Option<Resolved<u64>>,
    /// Tokenizer name for the pre-flight guard, embedding algos only.
    pub tokenizer: Option<Resolved<String>>,
    /// Over-cap fallback policy, embedding algos only, if configured.
    pub fallback_policy: Option<Resolved<FallbackPolicy>>,
    /// Safety margin (tokens) subtracted from [`Self::max_input_tokens`] to form
    /// the guard's effective pre-flight cap, embedding algos only. Optional:
    /// absent = 0 (no buffer, effective cap = hard cap — honest, the hard cap
    /// still enforces, so absence is NOT a silent cap). Read via
    /// [`Self::margin_tokens`], never unwrapped to a guessed value.
    pub margin: Option<Resolved<u64>>,
}

impl ModelEntry {
    /// Fail-loud cap accessor for an algorithm KNOWN to embed.
    ///
    /// [`Self::max_input_tokens`] is `Option` because non-embedding algos
    /// legitimately carry no cap. But the embedding pre-flight guard
    /// (SPEC §6.3.2, DL-41) has NO uncapped mode: a `None` silently read as
    /// "no ceiling" is precisely the SILENT CAP §1.1.22 forbids. The consuming
    /// embedding-guard/wiring unit calls THIS instead of unwrapping the field,
    /// so a missing cap surfaces as a typed [`ConfigError::MissingEmbeddingCap`]
    /// naming the algo — the fail-loud lives in the config authority, never
    /// deferred to a downstream `None`-to-unlimited coercion.
    pub fn require_max_input_tokens(&self, algo_id: &str) -> Result<&Resolved<u64>, ConfigError> {
        self.max_input_tokens
            .as_ref()
            .ok_or_else(|| ConfigError::MissingEmbeddingCap {
                algo_id: algo_id.to_owned(),
            })
    }

    /// The configured safety margin in tokens, or `0` when unset.
    ///
    /// Unlike the cap ([`Self::require_max_input_tokens`]), the margin is a
    /// genuinely OPTIONAL buffer: absence means "no buffer", which leaves the
    /// hard cap fully in force — that is honest, not a silent cap, so `None`
    /// coerces to `0` here rather than failing loud. The guard subtracts this
    /// (saturating) from the cap; a margin ≥ the cap surfaces loud at embed time.
    #[must_use]
    pub fn margin_tokens(&self) -> u64 {
        self.margin.as_ref().map_or(0, |r| r.value)
    }
}

/// Resolve the `models.<algo_id>` table for one algorithm, fail-loud.
///
/// Order matters: the BARE-SCALAR migrate check runs FIRST so a legacy
/// `models.<algo_id> = "some/model"` is a loud [`ConfigError::BareScalarModel`]
/// rather than being silently reinterpreted as the `.model` field. Flattening
/// (see `layers::flatten`) only ever emits a leaf entry at the exact key
/// `models.<algo_id>` for the scalar form; the table form emits
/// `models.<algo_id>.model` etc. — so a hit at the bare key in ANY layer is
/// unambiguously the old shape.
pub fn resolve_algo_model(cascade: &Cascade, algo_id: &str) -> Result<ModelEntry, ConfigError> {
    let bare = format!("models.{algo_id}");
    // Bare scalar present in any layer → migrate error, never silent coercion.
    if cascade.resolve_raw(&bare).is_ok() {
        return Err(ConfigError::BareScalarModel {
            algo_id: algo_id.to_owned(),
            keypath: bare,
        });
    }

    let model_key = format!("models.{algo_id}.model");
    let model: Resolved<String> = cascade.resolve(&model_key)?;
    if model.value.trim().is_empty() {
        return Err(ConfigError::EmptyModelId {
            algo_id: algo_id.to_owned(),
            keypath: model_key,
        });
    }

    let reasoning_effort = cascade
        .resolve_optional::<String>(&format!("models.{algo_id}.reasoning_effort"))?
        .map(|r| {
            ReasoningEffort::from_normalized(&r.value)
                .map(|value| Resolved {
                    value,
                    provenance: r.provenance,
                })
                .ok_or_else(|| ConfigError::UnsupportedEffort {
                    algo_id: algo_id.to_owned(),
                    value: r.value,
                })
        })
        .transpose()?;

    let max_input_tokens = cascade
        .resolve_optional::<i64>(&format!("models.{algo_id}.max_input_tokens"))?
        .map(|r| {
            if r.value <= 0 {
                Err(ConfigError::InvalidModelCap {
                    algo_id: algo_id.to_owned(),
                    value: r.value,
                })
            } else {
                Ok(Resolved {
                    // Positive i64 → u64 is total and lossless.
                    value: r.value as u64,
                    provenance: r.provenance,
                })
            }
        })
        .transpose()?;

    let tokenizer = cascade.resolve_optional::<String>(&format!("models.{algo_id}.tokenizer"))?;

    // Optional safety buffer; present ⇒ must be ≥ 0 (a value ≥ the cap is a live
    // choice the guard reports at embed time, not a parse-time reject here).
    let margin = cascade
        .resolve_optional::<i64>(&format!("models.{algo_id}.margin"))?
        .map(|r| {
            if r.value < 0 {
                Err(ConfigError::InvalidModelMargin {
                    algo_id: algo_id.to_owned(),
                    value: r.value,
                })
            } else {
                Ok(Resolved {
                    // Non-negative i64 → u64 is total and lossless.
                    value: r.value as u64,
                    provenance: r.provenance,
                })
            }
        })
        .transpose()?;

    let fallback_policy = cascade
        .resolve_optional::<String>(&format!("models.{algo_id}.fallback_policy"))?
        .map(|r| {
            FallbackPolicy::from_normalized(&r.value)
                .map(|value| Resolved {
                    value,
                    provenance: r.provenance,
                })
                .ok_or_else(|| ConfigError::UnsupportedFallbackPolicy {
                    algo_id: algo_id.to_owned(),
                    value: r.value,
                })
        })
        .transpose()?;

    Ok(ModelEntry {
        model,
        reasoning_effort,
        max_input_tokens,
        tokenizer,
        fallback_policy,
        margin,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::Layer;
    use crate::provenance::Provenance;

    fn cascade_of(toml: &str) -> Cascade {
        let mut c = Cascade::new();
        c.push(Layer::defaults(toml).expect("valid toml"));
        c
    }

    #[test]
    fn full_table_resolves_every_field_with_provenance() {
        let c = cascade_of(
            r#"
            [models.embed_content]
            model = "openai/text-embedding-3-small"
            reasoning_effort = "high"
            max_input_tokens = 8192
            tokenizer = "cl100k_base"
            fallback_policy = "split"
            margin = 64
            "#,
        );
        let entry = resolve_algo_model(&c, "embed_content").unwrap();
        assert_eq!(entry.model.value, "openai/text-embedding-3-small");
        assert_eq!(entry.model.provenance, Provenance::Default);
        assert_eq!(
            entry.reasoning_effort.as_ref().unwrap().value,
            ReasoningEffort::High
        );
        assert_eq!(entry.max_input_tokens.as_ref().unwrap().value, 8192);
        assert_eq!(entry.tokenizer.as_ref().unwrap().value, "cl100k_base");
        assert_eq!(
            entry.fallback_policy.as_ref().unwrap().value,
            FallbackPolicy::Split
        );
        assert_eq!(entry.margin.as_ref().unwrap().value, 64);
        assert_eq!(entry.margin_tokens(), 64);
    }

    #[test]
    fn minimal_table_resolves_model_only_rest_none() {
        let c = cascade_of("[models.summarization]\nmodel = \"openai/gpt-5-mini\"\n");
        let entry = resolve_algo_model(&c, "summarization").unwrap();
        assert_eq!(entry.model.value, "openai/gpt-5-mini");
        assert!(entry.reasoning_effort.is_none());
        assert!(entry.max_input_tokens.is_none());
        assert!(entry.tokenizer.is_none());
        assert!(entry.fallback_policy.is_none());
        assert!(entry.margin.is_none());
        // Absent margin = 0 buffer (honest: hard cap still enforces), never a
        // guessed value and never a silent-cap coercion.
        assert_eq!(entry.margin_tokens(), 0);
    }

    #[test]
    fn bare_scalar_is_a_loud_migrate_error_never_silent_coercion() {
        let c = cascade_of("[models]\nsummarization = \"openai/gpt-5-mini\"\n");
        let err = resolve_algo_model(&c, "summarization").unwrap_err();
        assert!(matches!(
            err,
            ConfigError::BareScalarModel { algo_id, keypath }
                if algo_id == "summarization" && keypath == "models.summarization"
        ));
    }

    #[test]
    fn bare_scalar_from_env_layer_also_rejected() {
        // Even if a table exists in defaults, a bare-scalar override in a more
        // specific layer is the legacy shape and must fail loud, not silently win.
        let mut c = cascade_of("[models.dm_llm]\nmodel = \"a/b\"\n");
        c.push(Layer::from_pairs(
            vec![("HYLLA_MODELS__DM_LLM".to_owned(), "legacy/model".to_owned())].into_iter(),
        ));
        let err = resolve_algo_model(&c, "dm_llm").unwrap_err();
        assert!(matches!(err, ConfigError::BareScalarModel { .. }));
    }

    #[test]
    fn missing_model_key_is_a_loud_missing_key() {
        let c = cascade_of("[models.summarization]\nreasoning_effort = \"low\"\n");
        let err = resolve_algo_model(&c, "summarization").unwrap_err();
        assert!(matches!(err, ConfigError::MissingKey(k) if k == "models.summarization.model"));
    }

    #[test]
    fn absent_algo_is_a_loud_missing_key_never_a_default_model() {
        let c = cascade_of("[models.other]\nmodel = \"a/b\"\n");
        let err = resolve_algo_model(&c, "summarization").unwrap_err();
        assert!(matches!(err, ConfigError::MissingKey(k) if k == "models.summarization.model"));
    }

    #[test]
    fn empty_model_is_a_loud_empty_model_id() {
        let c = cascade_of("[models.summarization]\nmodel = \"   \"\n");
        let err = resolve_algo_model(&c, "summarization").unwrap_err();
        assert!(
            matches!(err, ConfigError::EmptyModelId { algo_id, .. } if algo_id == "summarization")
        );
    }

    #[test]
    fn unsupported_effort_is_a_loud_typed_error() {
        let c =
            cascade_of("[models.summarization]\nmodel = \"a/b\"\nreasoning_effort = \"maximum\"\n");
        let err = resolve_algo_model(&c, "summarization").unwrap_err();
        assert!(matches!(
            err,
            ConfigError::UnsupportedEffort { algo_id, value }
                if algo_id == "summarization" && value == "maximum"
        ));
    }

    #[test]
    fn effort_parse_is_case_insensitive_and_covers_the_domain() {
        assert_eq!(
            ReasoningEffort::from_normalized("LOW"),
            Some(ReasoningEffort::Low)
        );
        assert_eq!(
            ReasoningEffort::from_normalized(" High "),
            Some(ReasoningEffort::High)
        );
        assert_eq!(
            ReasoningEffort::from_normalized("XHigh"),
            Some(ReasoningEffort::XHigh)
        );
        assert_eq!(
            ReasoningEffort::from_normalized("medium"),
            Some(ReasoningEffort::Medium)
        );
        assert_eq!(ReasoningEffort::from_normalized("x-high"), None);
        assert_eq!(ReasoningEffort::XHigh.as_str(), "xhigh");
    }

    #[test]
    fn non_positive_max_input_tokens_is_a_loud_invalid_cap() {
        let c = cascade_of("[models.embed]\nmodel = \"a/b\"\nmax_input_tokens = 0\n");
        let err = resolve_algo_model(&c, "embed").unwrap_err();
        assert!(matches!(
            err,
            ConfigError::InvalidModelCap { algo_id, value }
                if algo_id == "embed" && value == 0
        ));
    }

    #[test]
    fn unsupported_fallback_policy_is_a_loud_typed_error() {
        let c = cascade_of("[models.embed]\nmodel = \"a/b\"\nfallback_policy = \"truncate\"\n");
        let err = resolve_algo_model(&c, "embed").unwrap_err();
        assert!(matches!(
            err,
            ConfigError::UnsupportedFallbackPolicy { algo_id, value }
                if algo_id == "embed" && value == "truncate"
        ));
        assert_eq!(
            FallbackPolicy::from_normalized("REJECT"),
            Some(FallbackPolicy::Reject)
        );
        assert_eq!(FallbackPolicy::Resummarize.as_str(), "resummarize");
    }

    #[test]
    fn margin_resolves_with_provenance_and_negative_is_a_loud_typed_error() {
        // Present, non-negative margin resolves and is readable via the accessor.
        let c =
            cascade_of("[models.embed]\nmodel = \"a/b\"\nmax_input_tokens = 8192\nmargin = 128\n");
        let entry = resolve_algo_model(&c, "embed").unwrap();
        assert_eq!(entry.margin.as_ref().unwrap().value, 128);
        assert_eq!(
            entry.margin.as_ref().unwrap().provenance,
            Provenance::Default
        );
        assert_eq!(entry.margin_tokens(), 128);

        // Zero margin is valid (explicit "no buffer"), distinct from absent.
        let z = cascade_of("[models.embed]\nmodel = \"a/b\"\nmargin = 0\n");
        assert_eq!(resolve_algo_model(&z, "embed").unwrap().margin_tokens(), 0);

        // Negative margin is a loud typed error, never coerced to 0.
        let neg = cascade_of("[models.embed]\nmodel = \"a/b\"\nmargin = -1\n");
        let err = resolve_algo_model(&neg, "embed").unwrap_err();
        assert!(matches!(
            err,
            ConfigError::InvalidModelMargin { algo_id, value }
                if algo_id == "embed" && value == -1
        ));
    }

    #[test]
    fn require_cap_returns_the_configured_cap_for_an_embedding_algo() {
        let c = cascade_of("[models.embed]\nmodel = \"a/b\"\nmax_input_tokens = 8192\n");
        let entry = resolve_algo_model(&c, "embed").unwrap();
        assert_eq!(entry.require_max_input_tokens("embed").unwrap().value, 8192);
    }

    #[test]
    fn require_cap_on_a_capless_embedding_algo_fails_loud_never_silent_unlimited() {
        // Field is optional at the cascade layer (resolves None), but an algo
        // that embeds MUST have a cap — None must NOT be read as "uncapped".
        let c = cascade_of("[models.embed]\nmodel = \"a/b\"\n");
        let entry = resolve_algo_model(&c, "embed").unwrap();
        assert!(entry.max_input_tokens.is_none());
        let err = entry.require_max_input_tokens("embed").unwrap_err();
        assert!(matches!(
            err,
            ConfigError::MissingEmbeddingCap { algo_id } if algo_id == "embed"
        ));
    }

    #[test]
    fn env_layer_overrides_a_field_and_reports_env_provenance() {
        let mut c = cascade_of("[models.summarization]\nmodel = \"defaults/model\"\n");
        c.push(Layer::from_pairs(
            vec![(
                "HYLLA_MODELS__SUMMARIZATION__MODEL".to_owned(),
                "env/model".to_owned(),
            )]
            .into_iter(),
        ));
        let entry = resolve_algo_model(&c, "summarization").unwrap();
        assert_eq!(entry.model.value, "env/model");
        assert_eq!(
            entry.model.provenance,
            Provenance::Env("HYLLA_MODELS__SUMMARIZATION__MODEL".to_owned())
        );
    }
}
