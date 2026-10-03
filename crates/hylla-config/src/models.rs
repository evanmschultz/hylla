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
//! model = "openrouter/z-ai/glm-5.3-flash" # provider-prefixed identifier (required)
//! reasoning_effort = "low"          # low|medium|high|xhigh|max (optional)
//! max_input_tokens = 8192           # embedding algos only (optional)
//! max_batch_tokens = 300000         # embedding algos only (optional)
//! max_batch_items = 2048            # embedding algos only (optional)
//! max_batch_bytes = 1200000         # embedding algos only (optional)
//! embedding_dim = 1536              # embedding algos only (optional; vector index width)
//! request_dimensions = true         # send `dimensions = embedding_dim` (optional)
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
//! - `.max_batch_tokens` ≤ 0 = [`ConfigError::InvalidCap`] naming the exact
//!   keypath, so the AGGREGATE per-request budget is never conflated with the
//!   PER-ITEM `.max_input_tokens` cap in the operator's error. Absence stays a
//!   genuine `None` at this layer; the shipped definition, not this file,
//!   supplies the concrete budget.
//! - `.max_batch_items` / `.max_batch_bytes` ≤ 0 = [`ConfigError::InvalidCap`],
//!   keyed the same way.
//!   Absence falls through to the shipped `embeddings.batch` definition here
//!   (DL-227), so the item bound reaches a planner without a compiled default —
//!   the number stays in an operator-editable asset.
//! - `.embedding_dim` ≤ 0 = [`ConfigError::InvalidEmbeddingDim`] (the vector
//!   index width is a fixed parameter, no `0 = unset`). Optional at the cascade
//!   layer (non-embedding algos carry none); an algo KNOWN to embed reads it via
//!   the fail-loud [`ModelEntry::require_embedding_dim`] so a missing width
//!   surfaces typed ([`ConfigError::MissingEmbeddingDim`]) rather than a silently
//!   guessed default — the storage adapter is configured FROM this value (dim =
//!   parameter, DL-88/89), it never hardcodes one.
//! - `.request_dimensions = true` with no `.embedding_dim` =
//!   [`ConfigError::RequestDimensionsWithoutWidth`]: nothing to ask for.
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

use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};

use crate::ConfigError;
use crate::cascade::Cascade;
use crate::layers::{ENV_PREFIX, PinnedLeaf};
use crate::provenance::Resolved;

/// Fail-loud gate that `algo_id` is a CANONICAL keypath segment.
///
/// The env-layer projection ([`AlgoModelSetting::to_layer_pairs`]) uppercases
/// the id into `HYLLA_MODELS__<ALGO>__<FIELD>`; the cascade reader
/// ([`crate::Layer::from_pairs`]) lowercases and splits on `__`. Only a
/// non-empty lowercase `[a-z0-9_]` id with NO embedded `__` survives that
/// round-trip to the SAME keypath [`resolve_algo_model`] reads. An UPPERCASE
/// char case-folds to a different segment (write `models.foo.*`, read
/// `models.Foo.*`); an embedded `__` collapses to a `.` (write
/// `models.foo__bar.*`, read `models.foo.bar.*`); a TRAILING `_` abuts the
/// `__<FIELD>` delimiter into `___`, which the reader's left-to-right
/// `replace("__", ".")` mis-splits (write `foo_` → key `..FOO___MODEL` folds
/// to `models.foo._model`, read `models.foo_.model`); any other punctuation
/// (`.`, `-`, space) is likewise non-canonical. (A LEADING `_` is fold-SAFE:
/// `_foo` → `MODELS___FOO__` folds to `models._foo.` = the read key, so it is
/// NOT rejected.) Each unsafe form would SILENTLY misroute the setting, so it
/// is rejected here (§1.1.22 no silent misroute) rather than written to a
/// divergent key. Shared by [`AlgoModelSetting::validate`] and
/// [`AlgoModelSetting::to_layer_pairs`] so the two gates never drift.
fn validate_algo_id(algo_id: &str) -> Result<(), ConfigError> {
    let reason = if algo_id.is_empty() {
        Some("empty")
    } else if algo_id.contains("__") {
        Some("contains `__`")
    } else if algo_id.ends_with('_') {
        Some("trailing `_`")
    } else if !algo_id
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    {
        Some("non `[a-z0-9_]` character")
    } else {
        None
    };
    match reason {
        Some(reason) => Err(ConfigError::InvalidAlgoId {
            algo_id: algo_id.to_owned(),
            reason,
        }),
        None => Ok(()),
    }
}

/// The reasoning-effort domain, written ONCE.
///
/// The variants, the ordered inventory, the parser and the canonical tokens all
/// come out of the list below, so a tier cannot exist in one of them and not
/// the others. Hand-keeping them separately compiles: a variant added to the
/// enum and to a `match` satisfies every compiler question the crate can ask,
/// while an inventory 15 lines away silently goes one short — and the surfaces
/// that range over that inventory then report coverage they do not have.
macro_rules! reasoning_effort_domain {
    ($( $(#[$doc:meta])* $variant:ident = $token:literal ),+ $(,)?) => {
        /// Normalized reasoning-effort tier; see [`ReasoningEffort::ALL`].
        ///
        /// This layer pins membership in the normalized domain and nothing
        /// more: which tokens a given model actually accepts is the PROVIDER's,
        /// and varies by model, so an adapter sends the resolved token and
        /// surfaces the endpoint's own refusal rather than deciding here.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum ReasoningEffort {
            $( $(#[$doc])* $variant, )+
        }

        impl ReasoningEffort {
            /// Every tier, in the order the scale runs.
            pub const ALL: &'static [Self] = &[ $( Self::$variant ),+ ];

            /// Parse a normalized effort token, case-insensitive; `None` for
            /// any token outside the domain (the caller turns `None` into a
            /// typed error naming the algo + offending value, never a silent
            /// default).
            #[must_use]
            pub fn from_normalized(raw: &str) -> Option<Self> {
                match raw.trim().to_ascii_lowercase().as_str() {
                    $( $token => Some(Self::$variant), )+
                    _ => None,
                }
            }

            /// The canonical lowercase token, for round-trip + adapter mapping.
            #[must_use]
            pub fn as_str(self) -> &'static str {
                match self {
                    $( Self::$variant => $token, )+
                }
            }
        }
    };
}

reasoning_effort_domain! {
    /// Least reasoning (default enrichment-summary tier).
    Low = "low",
    /// Medium reasoning.
    Medium = "medium",
    /// High reasoning (concept mapping tier).
    High = "high",
    /// Above high; the usual ceiling for coding and long-horizon agentic work.
    XHigh = "xhigh",
    /// Top of the scale — correctness above cost, for the hardest passes.
    Max = "max",
}

impl ReasoningEffort {
    /// The domain as a refusal spells it: `low|medium|high|xhigh|max`.
    ///
    /// Built from [`ReasoningEffort::ALL`] because the one message whose job is
    /// to NAME the domain is the worst place for a copy of it — a tier added
    /// with the literal left alone leaves the operator reading a list that
    /// excludes what they just typed.
    #[must_use]
    pub fn domain() -> String {
        Self::ALL
            .iter()
            .map(|tier| tier.as_str())
            .collect::<Vec<_>>()
            .join("|")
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
    /// Reasoning-effort tier, if configured — see [`ReasoningEffort`].
    pub reasoning_effort: Option<Resolved<ReasoningEffort>>,
    /// Embedding input-token cap (`> 0`), embedding algos only, if configured.
    pub max_input_tokens: Option<Resolved<u64>>,
    /// Embedding AGGREGATE per-request token budget (`> 0`), embedding algos
    /// only, if configured. Distinct axis from [`Self::max_input_tokens`]: that
    /// bounds ONE item, this bounds how many items may ride one request, so a
    /// consumer that reads either for the other's purpose is wrong by
    /// construction.
    pub max_batch_tokens: Option<Resolved<u64>>,
    /// Embedding AGGREGATE per-request ITEM count (`> 0`), embedding algos only.
    /// Binds where [`Self::max_batch_tokens`] does not: many small items exhaust
    /// a provider's array limit long before its token budget, so a planner
    /// reading only the token axis emits over-long requests.
    ///
    /// Unlike every sibling leaf, absence here is NOT the end of the lookup: the
    /// shipped `embeddings.batch` definition answers, so an operator who
    /// declares nothing still gets a concrete bound rather than an unbounded
    /// request (DL-227). `None` therefore means neither the declaration NOR the
    /// definition layer was present — an honestly unconfigured cascade.
    pub max_batch_items: Option<Resolved<u64>>,
    /// Embedding AGGREGATE per-request UTF-8 BYTE total (`> 0`), embedding algos
    /// only. Binds where [`Self::max_batch_tokens`] cannot: a provider that
    /// enforces its per-request cap as a byte-derived estimate refuses requests a
    /// true token count admits, and no local tokenizer reproduces that estimate.
    /// Falls through to the shipped `embeddings.batch` definition exactly as
    /// [`Self::max_batch_items`] does.
    pub max_batch_bytes: Option<Resolved<u64>>,
    /// Vector-index dimensionality (`1..=u32::MAX`), embedding algos only, if
    /// configured. Stored as [`NonZeroU32`] — the EXACT type the storage adapter
    /// `configure_embedding_dim` consumes (`F32_BLOB(n)`, dim = parameter never a
    /// hardcoded constant) — so a resolved width is PROVABLY convertible with no
    /// downstream `as u32` truncation or `NonZeroU32::new` unwrap (S5). The
    /// bound + nonzero-ness are enforced once at [`resolve_algo_model`]; read via
    /// [`Self::require_embedding_dim`] when the algo is known to embed.
    pub embedding_dim: Option<Resolved<NonZeroU32>>,
    /// Whether the embedding request asks the model for
    /// [`Self::embedding_dim`] (wire `dimensions`). Present only with a width:
    /// `true` without one is [`ConfigError::RequestDimensionsWithoutWidth`].
    pub request_dimensions: Option<Resolved<bool>>,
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

    /// Fail-loud vector-width accessor for an algorithm KNOWN to embed.
    ///
    /// [`Self::embedding_dim`] is `Option` because non-embedding algos carry no
    /// vector width. But the storage vector index (`F32_BLOB(n)`, plan E4a) has
    /// NO default width: a `None` silently read as some fixed dimension is the
    /// exact hardcoded-constant footgun the dim-as-parameter ruling (DL-88/89)
    /// kills. The consuming wiring unit calls THIS instead of unwrapping the
    /// field, so a missing width surfaces as a typed
    /// [`ConfigError::MissingEmbeddingDim`] naming the algo — the fail-loud lives
    /// in the config authority, never deferred to a downstream default width.
    /// Returns a [`NonZeroU32`] already provably in `1..=u32::MAX`, feedable
    /// straight to `configure_embedding_dim` with no re-validation (S5).
    pub fn require_embedding_dim(
        &self,
        algo_id: &str,
    ) -> Result<&Resolved<NonZeroU32>, ConfigError> {
        self.embedding_dim
            .as_ref()
            .ok_or_else(|| ConfigError::MissingEmbeddingDim {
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

/// A FE/orch-MCP-EDITABLE `models.<algo_id>` table value, pre-cascade.
///
/// This is the WRITE-side DTO (§7.7/§5.4 "tiering keys editable FE + orch MCP"):
/// the FE/orch send raw JSON, it deserializes HERE, [`Self::validate`] gates it
/// against the SAME normalized domains [`resolve_algo_model`] enforces on the
/// READ side, and [`Self::to_layer_pairs`] projects it into the exact env-layer
/// pairs a future settings.db cascade layer feeds through [`Layer::from_pairs`]
/// (DL-89: this unit is the value contract + flatten helper ONLY — no
/// cascade-precedence wiring). Round-tripping a validated setting through the
/// flatten→cascade→[`resolve_algo_model`] path reproduces it exactly, so the
/// write DTO and the read [`ModelEntry`] can never drift out of key/domain sync.
///
/// Field shape mirrors [`ModelEntry`] but PRE-normalization: `reasoning_effort`
/// / `fallback_policy` are raw tokens (validated into the closed domains, never
/// coerced), and the integer fields are `i64` so a `<= 0` cap / negative margin
/// is a LOUD typed error at [`Self::validate`] rather than a silent `u64` wrap.
/// `deny_unknown_fields` = a typo'd/stale key from the FE fails loud instead of
/// being dropped and silently defaulting (§1.1.22).
///
/// [`Layer::from_pairs`]: crate::Layer::from_pairs
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlgoModelSetting {
    /// Provider-prefixed model identifier (required; blank = loud
    /// [`ConfigError::EmptyModelId`], there is no bundled default).
    pub model: String,
    /// Raw reasoning-effort token (`low|medium|high|xhigh|max`), validated via
    /// [`ReasoningEffort::from_normalized`]; `None` when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    /// Embedding input-token cap; `i64` so `<= 0` is a loud
    /// [`ConfigError::InvalidModelCap`] (caps always on, no `0 = unlimited`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_input_tokens: Option<i64>,
    /// Aggregate per-request token budget; `i64` so `<= 0` is a loud keyed
    /// [`ConfigError::InvalidCap`]. Distinct axis from [`Self::max_input_tokens`]:
    /// that bounds ONE item, this bounds a whole request. Absent stays absent —
    /// no compiled default lives on this path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_batch_tokens: Option<i64>,
    /// Aggregate per-request item count; `<= 0` is a loud keyed
    /// [`ConfigError::InvalidCap`]. Absent falls through to the shipped
    /// `embeddings.batch` definition on the read side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_batch_items: Option<i64>,
    /// Aggregate per-request UTF-8 byte total; `<= 0` is a loud keyed
    /// [`ConfigError::InvalidCap`]. Absent falls through as `max_batch_items`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_batch_bytes: Option<i64>,
    /// Vector-index dimensionality; `i64` so `<= 0` is a loud
    /// [`ConfigError::InvalidEmbeddingDim`] (fixed width, no `0 = unset`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedding_dim: Option<i64>,
    /// Ask the model for [`Self::embedding_dim`] on the wire (`dimensions`).
    /// Only shortening-capable models accept it, so it is declared, never
    /// inferred; `true` without a width is a loud
    /// [`ConfigError::RequestDimensionsWithoutWidth`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_dimensions: Option<bool>,
    /// Tokenizer name for the pre-flight guard; embedding algos only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokenizer: Option<String>,
    /// Raw over-cap fallback token (`resummarize|split|reject`), validated via
    /// [`FallbackPolicy::from_normalized`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_policy: Option<String>,
    /// Safety margin (tokens); `i64` so a negative value is a loud
    /// [`ConfigError::InvalidModelMargin`] (absent = no buffer, honest not silent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin: Option<i64>,
}

impl AlgoModelSetting {
    /// Fail-loud validation REUSING the read-side domain rules (`Em3`).
    ///
    /// Every check is the SAME predicate [`resolve_algo_model`] applies after a
    /// cascade resolve — [`validate_algo_id`] for a canonical keypath segment,
    /// [`ReasoningEffort::from_normalized`] / [`FallbackPolicy::from_normalized`]
    /// for the closed token domains, `cap > 0`, `margin >= 0`. Together with the
    /// non-inferring [`Self::to_layer_pairs`] projection, this establishes the
    /// invariant `validate()`-accepted ⇒ [`resolve_algo_model`]-resolvable: a
    /// value this accepts round-trips through flatten→cascade→resolve WITHOUT a
    /// mis-classed error — no write/read domain OR type skew, no misrouted key.
    /// Returns the FIRST offending field as its typed [`ConfigError`] variant
    /// naming `algo_id` + value; never string-matches, never silently coerces an
    /// out-of-domain token. `algo_id` is threaded in both to name the offender
    /// and to gate the routing charset — a provider-CAPABILITY mismatch (effort
    /// unsupported by the provider) is a separate adapter-time check, NOT this
    /// membership gate.
    pub fn validate(&self, algo_id: &str) -> Result<(), ConfigError> {
        validate_algo_id(algo_id)?;
        if self.model.trim().is_empty() {
            return Err(ConfigError::EmptyModelId {
                algo_id: algo_id.to_owned(),
                keypath: format!("models.{algo_id}.model"),
            });
        }
        if let Some(effort) = &self.reasoning_effort {
            ReasoningEffort::from_normalized(effort).ok_or_else(|| {
                ConfigError::UnsupportedEffort {
                    algo_id: algo_id.to_owned(),
                    value: effort.clone(),
                }
            })?;
        }
        if let Some(cap) = self.max_input_tokens
            && cap <= 0
        {
            return Err(ConfigError::InvalidModelCap {
                algo_id: algo_id.to_owned(),
                value: cap,
            });
        }
        // Keyed, not algo-keyed: two token axes exist and the operator must be
        // told which one broke — the same error the read side raises.
        if let Some(budget) = self.max_batch_tokens
            && budget <= 0
        {
            return Err(ConfigError::InvalidCap {
                key: format!("models.{algo_id}.max_batch_tokens"),
                value: budget,
            });
        }
        for (field, cap) in [
            ("max_batch_items", self.max_batch_items),
            ("max_batch_bytes", self.max_batch_bytes),
        ] {
            if let Some(cap) = cap
                && cap <= 0
            {
                return Err(ConfigError::InvalidCap {
                    key: format!("models.{algo_id}.{field}"),
                    value: cap,
                });
            }
        }
        if self.request_dimensions == Some(true) && self.embedding_dim.is_none() {
            return Err(ConfigError::RequestDimensionsWithoutWidth {
                algo_id: algo_id.to_owned(),
            });
        }
        // Bound to `1..=u32::MAX`: the width is wired downstream as a
        // `NonZeroU32` (`configure_embedding_dim`), so a value ≤ 0 OR > u32::MAX
        // is unrepresentable — reject at the write boundary rather than persist a
        // width that later panics on `as u32` truncation (S5).
        if let Some(dim) = self.embedding_dim
            && !(1..=i64::from(u32::MAX)).contains(&dim)
        {
            return Err(ConfigError::InvalidEmbeddingDim {
                algo_id: algo_id.to_owned(),
                value: dim,
            });
        }
        if let Some(margin) = self.margin
            && margin < 0
        {
            return Err(ConfigError::InvalidModelMargin {
                algo_id: algo_id.to_owned(),
                value: margin,
            });
        }
        if let Some(policy) = &self.fallback_policy {
            FallbackPolicy::from_normalized(policy).ok_or_else(|| {
                ConfigError::UnsupportedFallbackPolicy {
                    algo_id: algo_id.to_owned(),
                    value: policy.clone(),
                }
            })?;
        }
        Ok(())
    }

    /// Project into TYPED env-layer `(name, leaf)` pairs for
    /// [`Layer::from_typed_pairs`].
    ///
    /// Emits EXACTLY the leaf keys [`resolve_algo_model`] reads —
    /// `models.<algo_id>.{model,reasoning_effort,max_input_tokens,`
    /// `max_batch_tokens,max_batch_items,max_batch_bytes,embedding_dim,`
    /// `request_dimensions,tokenizer,fallback_policy,margin}` —
    /// encoded in the
    /// `HYLLA_MODELS__<ALGO>__<FIELD>` form (`__` = the dotted-key delimiter the
    /// reader lowercases + splits on). Unset optionals emit NOTHING (genuine
    /// absence, never a guessed leaf) and the BARE `models.<algo_id>` key is
    /// NEVER emitted, so a flattened setting can never trip
    /// [`ConfigError::BareScalarModel`].
    ///
    /// Each leaf carries its TYPE via [`PinnedLeaf`]: the free-form STRING leaves
    /// (`model`, `tokenizer`, and the domain-validated `reasoning_effort` /
    /// `fallback_policy` tokens) are [`PinnedLeaf::Str`] so a scalar-lookalike
    /// value (`model = "123"`, `tokenizer = "true"`) survives inference intact;
    /// the INTEGER leaves (`max_input_tokens`, `max_batch_tokens`, `margin`) are
    /// [`PinnedLeaf::Inferred`] so they re-infer to `i64`. Without the pin those
    /// string leaves would coerce to the wrong TOML type and fail
    /// `resolve::<String>` — a value `validate()` accepted yet the read side
    /// could not resolve.
    ///
    /// Fails LOUD with [`ConfigError::InvalidAlgoId`] via [`validate_algo_id`]
    /// when `algo_id` is not a canonical key segment — an uppercase char or an
    /// embedded `__` would case-fold/`__`-split to a DIFFERENT keypath than
    /// [`resolve_algo_model`] reads, silently misrouting the setting. Together
    /// with the type pins this makes the projection round-trip-exact for any
    /// `validate()`-accepted setting. Single-sources the future settings.db
    /// cascade layer: the ONLY place that knows how the write DTO becomes
    /// cascade input (DL-89: helper only, no precedence wiring here).
    ///
    /// [`Layer::from_typed_pairs`]: crate::Layer::from_typed_pairs
    pub fn to_layer_pairs(&self, algo_id: &str) -> Result<Vec<(String, PinnedLeaf)>, ConfigError> {
        validate_algo_id(algo_id)?;
        let key = |field: &str| {
            format!(
                "{ENV_PREFIX}MODELS__{}__{field}",
                algo_id.to_ascii_uppercase()
            )
        };
        let mut pairs = vec![(key("MODEL"), PinnedLeaf::Str(self.model.clone()))];
        if let Some(effort) = &self.reasoning_effort {
            pairs.push((key("REASONING_EFFORT"), PinnedLeaf::Str(effort.clone())));
        }
        if let Some(cap) = self.max_input_tokens {
            pairs.push((
                key("MAX_INPUT_TOKENS"),
                PinnedLeaf::Inferred(cap.to_string()),
            ));
        }
        if let Some(budget) = self.max_batch_tokens {
            pairs.push((
                key("MAX_BATCH_TOKENS"),
                PinnedLeaf::Inferred(budget.to_string()),
            ));
        }
        if let Some(items) = self.max_batch_items {
            pairs.push((
                key("MAX_BATCH_ITEMS"),
                PinnedLeaf::Inferred(items.to_string()),
            ));
        }
        if let Some(bytes) = self.max_batch_bytes {
            pairs.push((
                key("MAX_BATCH_BYTES"),
                PinnedLeaf::Inferred(bytes.to_string()),
            ));
        }
        if let Some(dim) = self.embedding_dim {
            pairs.push((key("EMBEDDING_DIM"), PinnedLeaf::Inferred(dim.to_string())));
        }
        if let Some(request) = self.request_dimensions {
            pairs.push((
                key("REQUEST_DIMENSIONS"),
                PinnedLeaf::Inferred(request.to_string()),
            ));
        }
        if let Some(tokenizer) = &self.tokenizer {
            pairs.push((key("TOKENIZER"), PinnedLeaf::Str(tokenizer.clone())));
        }
        if let Some(policy) = &self.fallback_policy {
            pairs.push((key("FALLBACK_POLICY"), PinnedLeaf::Str(policy.clone())));
        }
        if let Some(margin) = self.margin {
            pairs.push((key("MARGIN"), PinnedLeaf::Inferred(margin.to_string())));
        }
        Ok(pairs)
    }
}

/// Algo-independent keypath of the shipped batch-item bound
/// ([`crate::EMBED_BATCH_DEFAULTS_TOML`]). Outside the `models.*` family on
/// purpose: a defaults layer seeding `models.<algo>.*` would make every install
/// look configured to [`algo_probe_keys`].
const BATCH_ITEMS_DEFINITION_KEY: &str = "embeddings.batch.max_batch_items";

/// Algo-independent keypath of the shipped batch-byte bound, outside `models.*`
/// for the same reason as [`BATCH_ITEMS_DEFINITION_KEY`].
const BATCH_BYTES_DEFINITION_KEY: &str = "embeddings.batch.max_batch_bytes";

/// Gate a resolved cap at `> 0`, naming the exact keypath that broke.
///
/// Keyed rather than algo-keyed because a batch bound may arrive from either the
/// per-model leaf or the shared definition, and the operator must be told which.
fn positive_cap(raw: Resolved<i64>, key: &str) -> Result<Resolved<u64>, ConfigError> {
    if raw.value <= 0 {
        return Err(ConfigError::InvalidCap {
            key: key.to_owned(),
            value: raw.value,
        });
    }
    Ok(Resolved {
        // Positive i64 -> u64 is total and lossless.
        value: raw.value as u64,
        provenance: raw.provenance,
    })
}

/// Resolve the `models.<algo_id>` table for one algorithm, fail-loud.
///
/// Order matters: the canonical algorithm-id gate runs before constructing or
/// looking up any dotted keypath. For a valid id, the BARE-SCALAR migrate check
/// then runs first so a legacy `models.<algo_id> = "some/model"` is a loud
/// [`ConfigError::BareScalarModel`] rather than being silently reinterpreted as
/// the `.model` field. Flattening (see `layers::flatten`) only ever emits a leaf
/// entry at the exact key `models.<algo_id>` for the scalar form; the table form
/// emits `models.<algo_id>.model` etc. — so a hit at the bare key in ANY layer
/// is unambiguously the old shape.
pub fn resolve_algo_model(cascade: &Cascade, algo_id: &str) -> Result<ModelEntry, ConfigError> {
    validate_algo_id(algo_id)?;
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

    // Aggregate per-request budget. Keyed error, not the algo-keyed
    // `InvalidModelCap`, so the operator sees WHICH of the two token axes it is.
    let batch_key = format!("models.{algo_id}.max_batch_tokens");
    let max_batch_tokens = cascade
        .resolve_optional::<i64>(&batch_key)?
        .map(|r| {
            if r.value <= 0 {
                Err(ConfigError::InvalidCap {
                    key: batch_key.clone(),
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

    // Per-model declaration first, shipped definition second: the number itself
    // is never in this file, so an operator can always override it.
    let items_key = format!("models.{algo_id}.max_batch_items");
    let max_batch_items = match cascade.resolve_optional::<i64>(&items_key)? {
        Some(declared) => Some(positive_cap(declared, &items_key)?),
        None => cascade
            .resolve_optional::<i64>(BATCH_ITEMS_DEFINITION_KEY)?
            .map(|r| positive_cap(r, BATCH_ITEMS_DEFINITION_KEY))
            .transpose()?,
    };

    let bytes_key = format!("models.{algo_id}.max_batch_bytes");
    let max_batch_bytes = match cascade.resolve_optional::<i64>(&bytes_key)? {
        Some(declared) => Some(positive_cap(declared, &bytes_key)?),
        None => cascade
            .resolve_optional::<i64>(BATCH_BYTES_DEFINITION_KEY)?
            .map(|r| positive_cap(r, BATCH_BYTES_DEFINITION_KEY))
            .transpose()?,
    };

    let embedding_dim = cascade
        .resolve_optional::<i64>(&format!("models.{algo_id}.embedding_dim"))?
        .map(|r| {
            // Bound to `1..=u32::MAX`: the storage adapter latches the width as a
            // `NonZeroU32`, so anything ≤ 0 or > u32::MAX is unrepresentable
            // downstream and must fail LOUD here, not truncate at `as u32` (S5).
            if !(1..=i64::from(u32::MAX)).contains(&r.value) {
                return Err(ConfigError::InvalidEmbeddingDim {
                    algo_id: algo_id.to_owned(),
                    value: r.value,
                });
            }
            // The range check above proves `1..=u32::MAX`, so both the `as u32`
            // narrowing and the nonzero-ness are total — a `NonZeroU32` that
            // `configure_embedding_dim` consumes without re-validation.
            let dim = NonZeroU32::new(r.value as u32)
                .expect("range check guarantees 1..=u32::MAX, hence nonzero u32");
            Ok(Resolved {
                value: dim,
                provenance: r.provenance,
            })
        })
        .transpose()?;

    let request_dimensions =
        cascade.resolve_optional::<bool>(&format!("models.{algo_id}.request_dimensions"))?;
    if request_dimensions.as_ref().is_some_and(|r| r.value) && embedding_dim.is_none() {
        return Err(ConfigError::RequestDimensionsWithoutWidth {
            algo_id: algo_id.to_owned(),
        });
    }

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
        max_batch_tokens,
        max_batch_items,
        max_batch_bytes,
        embedding_dim,
        request_dimensions,
        tokenizer,
        fallback_policy,
        margin,
    })
}

/// The ELEVEN leaf fields a `models.<algo_id>` table can carry, in the exact
/// order [`ModelEntry`] declares them.
///
/// Single-sourced so every consumer that must NAME what it probed (the
/// fail-loud "no width configured" diagnostics in the CLI, the Tauri shell and
/// the FE devserver) reports the SAME inventory this crate actually reads —
/// a hand-copied list in a consumer would drift into a claim wider or narrower
/// than the probe set (§1.1.22 no vaguer-than-provable reporting).
pub const MODEL_ENTRY_LEAF_FIELDS: [&str; 11] = [
    "model",
    "reasoning_effort",
    "max_input_tokens",
    "max_batch_tokens",
    "max_batch_items",
    "max_batch_bytes",
    "embedding_dim",
    "request_dimensions",
    "tokenizer",
    "fallback_policy",
    "margin",
];

/// The EXACT twelve cascade keys that decide whether `models.<algo_id>` is
/// configured AT ALL: the BARE key first (so a legacy scalar routes into
/// [`resolve_algo_model`]'s loud migrate error rather than reading as absence)
/// followed by the eleven [`MODEL_ENTRY_LEAF_FIELDS`] leaves.
///
/// Fails loud with [`ConfigError::InvalidAlgoId`] BEFORE constructing any
/// keypath — a non-canonical id would address a different family than
/// [`resolve_algo_model`] reads.
pub fn algo_probe_keys(algo_id: &str) -> Result<Vec<String>, ConfigError> {
    validate_algo_id(algo_id)?;
    let mut keys = Vec::with_capacity(1 + MODEL_ENTRY_LEAF_FIELDS.len());
    keys.push(format!("models.{algo_id}"));
    keys.extend(
        MODEL_ENTRY_LEAF_FIELDS
            .iter()
            .map(|field| format!("models.{algo_id}.{field}")),
    );
    Ok(keys)
}

/// Resolve ONE algorithm's vector width from an INJECTED cascade: `Some` = a
/// configured `models.<algo_id>.embedding_dim` (value + provenance), `None` =
/// the algorithm is genuinely unconfigured ⇒ the caller opens honestly
/// vector-less.
///
/// The SHARED bootstrap primitive behind every corpus opener (CLI, Tauri shell,
/// FE devserver): each surface keeps its own cascade AUTHORITY (which layers it
/// stacks) and its own absence DIAGNOSTIC, but the probe inventory, the ordering
/// and the fail-loud rules live here once so the three can never diverge.
///
/// SCOPE: width ONLY. Deliberately never touches `resolve_provider_model` — no
/// provider, auth, secret, or network lookup happens at bootstrap. settings.db
/// rows are NOT consulted either (the settings-aware consumer cascade remains
/// pending under DL-89), so a width persisted only there is invisible to this.
///
/// Absence is decided by probing [`algo_probe_keys`]. ANY hit means
/// "configured", so the entry then goes through this crate's own fail-loud path
/// ([`resolve_algo_model`] + [`ModelEntry::require_embedding_dim`]): a
/// partial/bare/dimension-less entry is a typed [`ConfigError`], never a silent
/// downgrade to vector-less.
///
/// CURRENT LIMITS (Em5K — both because [`Cascade`] can only probe EXACT keys,
/// never ENUMERATE them; a key-enumeration/prefix-presence API is the separately
/// registered follow-up, NOT fixed here): an EMPTY `[models.<algo_id>]` table
/// flattens to no leaf and is indistinguishable from absence, and an entry
/// carrying ONLY unrecognized leaves is likewise invisible. Both currently open
/// vector-less instead of failing loud on the operator's typo. Consumers link
/// here rather than restating it.
pub fn resolve_optional_embedding_dim(
    cascade: &Cascade,
    algo_id: &str,
) -> Result<Option<Resolved<NonZeroU32>>, ConfigError> {
    let probes = algo_probe_keys(algo_id)?;
    if !probes.iter().any(|key| cascade.resolve_raw(key).is_ok()) {
        return Ok(None);
    }
    let entry = resolve_algo_model(cascade, algo_id)?;
    Ok(Some(entry.require_embedding_dim(algo_id)?.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::Layer;
    use crate::provenance::Provenance;

    #[test]
    fn the_leaf_list_is_exactly_what_a_model_row_serializes() {
        let full = AlgoModelSetting {
            model: String::new(),
            reasoning_effort: Some(String::new()),
            max_input_tokens: Some(1),
            max_batch_tokens: Some(1),
            max_batch_items: Some(1),
            max_batch_bytes: Some(1),
            embedding_dim: Some(1),
            request_dimensions: Some(true),
            tokenizer: Some(String::new()),
            fallback_policy: Some(String::new()),
            margin: Some(1),
        };
        let serde_json::Value::Object(row) = serde_json::to_value(full).expect("serialize") else {
            panic!("a model row is an object");
        };
        let mut got: Vec<&str> = row.keys().map(String::as_str).collect();
        let mut want = MODEL_ENTRY_LEAF_FIELDS.to_vec();
        got.sort_unstable();
        want.sort_unstable();
        assert_eq!(got, want);
    }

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
            max_batch_tokens = 300000
            max_batch_items = 2048
            embedding_dim = 1536
            tokenizer = "cl100k_base"
            fallback_policy = "split"
            margin = 64
            "#,
        );
        let entry = resolve_algo_model(&c, "embed_content").unwrap();
        assert_eq!(entry.model.value, "openai/text-embedding-3-small");
        assert_eq!(entry.model.provenance, Provenance::Default);
        assert_eq!(entry.embedding_dim.as_ref().unwrap().value.get(), 1536);
        assert_eq!(
            entry.reasoning_effort.as_ref().unwrap().value,
            ReasoningEffort::High
        );
        assert_eq!(entry.max_input_tokens.as_ref().unwrap().value, 8192);
        assert_eq!(entry.max_batch_tokens.as_ref().unwrap().value, 300_000);
        assert_eq!(entry.max_batch_items.as_ref().unwrap().value, 2048);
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
        let c = cascade_of("[models.summarization]\nmodel = \"openrouter/z-ai/glm-5.3-flash\"\n");
        let entry = resolve_algo_model(&c, "summarization").unwrap();
        assert_eq!(entry.model.value, "openrouter/z-ai/glm-5.3-flash");
        assert!(entry.reasoning_effort.is_none());
        assert!(entry.max_input_tokens.is_none());
        assert!(entry.max_batch_tokens.is_none());
        // No declaration AND no definition layer in this cascade: honestly
        // unconfigured, never a compiled bound conjured from nowhere.
        assert!(entry.max_batch_items.is_none());
        assert!(entry.embedding_dim.is_none());
        assert!(entry.tokenizer.is_none());
        assert!(entry.fallback_policy.is_none());
        assert!(entry.margin.is_none());
        // Absent margin = 0 buffer (honest: hard cap still enforces), never a
        // guessed value and never a silent-cap coercion.
        assert_eq!(entry.margin_tokens(), 0);
    }

    #[test]
    fn bare_scalar_is_a_loud_migrate_error_never_silent_coercion() {
        let c = cascade_of("[models]\nsummarization = \"openrouter/z-ai/glm-5.3-flash\"\n");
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
    fn invalid_algo_ids_fail_before_any_dotted_lookup() {
        let c = Cascade::new();
        for invalid in ["embed.content", "EmbedContent", "embed_content_"] {
            let err = resolve_algo_model(&c, invalid).unwrap_err();
            assert!(
                matches!(
                    err,
                    ConfigError::InvalidAlgoId {
                        ref algo_id,
                        reason: _
                    } if algo_id == invalid
                ),
                "invalid algorithm id must fail at the canonical-id gate, got {err:?}"
            );
        }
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
        assert_eq!(
            ReasoningEffort::from_normalized(" MAX "),
            Some(ReasoningEffort::Max)
        );
        assert_eq!(ReasoningEffort::from_normalized("x-high"), None);
        assert_eq!(ReasoningEffort::from_normalized("maximum"), None);
        assert_eq!(ReasoningEffort::XHigh.as_str(), "xhigh");
        assert_eq!(ReasoningEffort::Max.as_str(), "max");
    }

    #[test]
    fn every_effort_token_round_trips_through_the_domain() {
        for &tier in ReasoningEffort::ALL {
            assert_eq!(
                ReasoningEffort::from_normalized(tier.as_str()),
                Some(tier),
                "{tier:?}"
            );
        }
    }

    #[test]
    fn the_refusal_names_the_whole_domain_it_refused_against() {
        let refusal = ConfigError::UnsupportedEffort {
            algo_id: "judge".into(),
            value: "ultra".into(),
        }
        .to_string();
        for &tier in ReasoningEffort::ALL {
            assert!(
                refusal.contains(tier.as_str()),
                "`{}` is in the domain but absent from the refusal: {refusal}",
                tier.as_str()
            );
        }
        assert!(
            !refusal.contains("|ultra"),
            "the refusal must not offer the token it refused: {refusal}"
        );
    }

    #[test]
    fn max_effort_resolves_from_a_declaration() {
        let c = cascade_of("[models.judge]\nmodel = \"a/b\"\nreasoning_effort = \"max\"\n");
        let entry = resolve_algo_model(&c, "judge").expect("max is in the domain");
        assert_eq!(
            entry.reasoning_effort.map(|r| r.value),
            Some(ReasoningEffort::Max)
        );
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
    fn max_batch_tokens_carries_the_declaring_layer_not_a_default() {
        let mut c = cascade_of("[models.embed_content]\nmodel = \"a/b\"\n");
        c.push(Layer::from_pairs(
            vec![(
                "HYLLA_MODELS__EMBED_CONTENT__MAX_BATCH_TOKENS".to_owned(),
                "300000".to_owned(),
            )]
            .into_iter(),
        ));
        let entry = resolve_algo_model(&c, "embed_content").unwrap();
        let batch = entry.max_batch_tokens.as_ref().expect("declared budget");
        assert_eq!(batch.value, 300_000);
        assert_eq!(
            batch.provenance,
            Provenance::Env("HYLLA_MODELS__EMBED_CONTENT__MAX_BATCH_TOKENS".to_owned())
        );
    }

    #[test]
    fn non_positive_max_batch_tokens_is_a_loud_keyed_invalid_cap() {
        let c = cascade_of("[models.embed]\nmodel = \"a/b\"\nmax_batch_tokens = 0\n");
        let err = resolve_algo_model(&c, "embed").unwrap_err();
        assert!(
            matches!(
                err,
                ConfigError::InvalidCap { ref key, value }
                    if key == "models.embed.max_batch_tokens" && value == 0
            ),
            "zero budget must fail loud naming the batch keypath, got {err:?}"
        );
    }

    /// Cascade carrying the shipped batch definition under an undeclared algo.
    fn defined_cascade(declaration: &str) -> Cascade {
        let mut c = cascade_of(crate::EMBED_BATCH_DEFAULTS_TOML);
        c.push(Layer::defaults(declaration).expect("valid declaration toml"));
        c
    }

    #[test]
    fn declared_max_batch_items_reaches_the_entry_with_its_declaring_layer() {
        let mut c = defined_cascade("[models.embed_content]\nmodel = \"a/b\"\n");
        c.push(Layer::from_pairs(
            vec![(
                "HYLLA_MODELS__EMBED_CONTENT__MAX_BATCH_ITEMS".to_owned(),
                "64".to_owned(),
            )]
            .into_iter(),
        ));
        let items = resolve_algo_model(&c, "embed_content")
            .unwrap()
            .max_batch_items
            .expect("declared item bound");
        assert_eq!(items.value, 64);
        assert_eq!(
            items.provenance,
            Provenance::Env("HYLLA_MODELS__EMBED_CONTENT__MAX_BATCH_ITEMS".to_owned())
        );
    }

    #[test]
    fn absent_max_batch_items_resolves_through_the_shipped_definition() {
        let c = defined_cascade("[models.embed_content]\nmodel = \"a/b\"\n");
        let items = resolve_algo_model(&c, "embed_content")
            .unwrap()
            .max_batch_items
            .expect("definition answers an undeclared algo");
        assert_eq!(items.value, 2048);
        assert_eq!(items.provenance, Provenance::Default);
    }

    #[test]
    fn editing_the_definition_asset_changes_the_bound_that_arrives() {
        // The HARDCODES-NOTHING oracle: the value tracks the asset, so no
        // unoverridable constant can be hiding behind the resolved number.
        let edited = crate::EMBED_BATCH_DEFAULTS_TOML.replace("2048", "7");
        let mut c = cascade_of(&edited);
        c.push(Layer::defaults("[models.embed_content]\nmodel = \"a/b\"\n").unwrap());
        assert_eq!(
            resolve_algo_model(&c, "embed_content")
                .unwrap()
                .max_batch_items
                .expect("edited definition answers")
                .value,
            7
        );
    }

    #[test]
    fn non_positive_max_batch_items_is_a_loud_keyed_invalid_cap() {
        let c = defined_cascade("[models.embed]\nmodel = \"a/b\"\nmax_batch_items = 0\n");
        let err = resolve_algo_model(&c, "embed").unwrap_err();
        assert!(
            matches!(
                err,
                ConfigError::InvalidCap { ref key, value }
                    if key == "models.embed.max_batch_items" && value == 0
            ),
            "zero item bound must name the model keypath, got {err:?}"
        );
    }

    #[test]
    fn absent_max_batch_bytes_resolves_through_the_shipped_definition() {
        let c = defined_cascade("[models.embed_content]\nmodel = \"a/b\"\n");
        let bytes = resolve_algo_model(&c, "embed_content")
            .unwrap()
            .max_batch_bytes
            .expect("definition answers an undeclared algo");
        assert_eq!(bytes.value, 1_200_000);
        assert_eq!(bytes.provenance, Provenance::Default);
    }

    #[test]
    fn declared_max_batch_bytes_reaches_the_entry_with_its_declaring_layer() {
        let mut c = defined_cascade("[models.embed_content]\nmodel = \"a/b\"\n");
        c.push(Layer::from_pairs(
            vec![(
                "HYLLA_MODELS__EMBED_CONTENT__MAX_BATCH_BYTES".to_owned(),
                "4096".to_owned(),
            )]
            .into_iter(),
        ));
        let bytes = resolve_algo_model(&c, "embed_content")
            .unwrap()
            .max_batch_bytes
            .expect("declared byte bound");
        assert_eq!(bytes.value, 4096);
        assert_eq!(
            bytes.provenance,
            Provenance::Env("HYLLA_MODELS__EMBED_CONTENT__MAX_BATCH_BYTES".to_owned())
        );
    }

    #[test]
    fn editing_the_definition_asset_changes_the_byte_bound_that_arrives() {
        let edited = crate::EMBED_BATCH_DEFAULTS_TOML.replace("1200000", "999");
        let mut c = cascade_of(&edited);
        c.push(Layer::defaults("[models.embed_content]\nmodel = \"a/b\"\n").unwrap());
        assert_eq!(
            resolve_algo_model(&c, "embed_content")
                .unwrap()
                .max_batch_bytes
                .expect("edited definition answers")
                .value,
            999
        );
    }

    #[test]
    fn non_positive_max_batch_bytes_is_a_loud_keyed_invalid_cap() {
        let c = defined_cascade("[models.embed]\nmodel = \"a/b\"\nmax_batch_bytes = 0\n");
        let err = resolve_algo_model(&c, "embed").unwrap_err();
        assert!(
            matches!(
                err,
                ConfigError::InvalidCap { ref key, value }
                    if key == "models.embed.max_batch_bytes" && value == 0
            ),
            "zero byte bound must name the model keypath, got {err:?}"
        );
        let broken = cascade_of(&crate::EMBED_BATCH_DEFAULTS_TOML.replace("1200000", "-5"));
        let mut broken = broken;
        broken.push(Layer::defaults("[models.embed]\nmodel = \"a/b\"\n").unwrap());
        let err = resolve_algo_model(&broken, "embed").unwrap_err();
        assert!(
            matches!(
                err,
                ConfigError::InvalidCap { ref key, value }
                    if key == "embeddings.batch.max_batch_bytes" && value == -5
            ),
            "a broken definition must name the definition keypath, got {err:?}"
        );
    }

    #[test]
    fn non_positive_definition_item_bound_is_a_loud_keyed_invalid_cap() {
        let c = cascade_of(&crate::EMBED_BATCH_DEFAULTS_TOML.replace("2048", "-3"));
        let mut c = c;
        c.push(Layer::defaults("[models.embed]\nmodel = \"a/b\"\n").unwrap());
        let err = resolve_algo_model(&c, "embed").unwrap_err();
        assert!(
            matches!(
                err,
                ConfigError::InvalidCap { ref key, value }
                    if key == "embeddings.batch.max_batch_items" && value == -3
            ),
            "a broken definition must name the definition keypath, got {err:?}"
        );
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
    fn embedding_dim_resolves_and_non_positive_is_a_loud_typed_error() {
        // Present, positive dim resolves with provenance.
        let c = cascade_of("[models.embed]\nmodel = \"a/b\"\nembedding_dim = 1536\n");
        let entry = resolve_algo_model(&c, "embed").unwrap();
        assert_eq!(entry.embedding_dim.as_ref().unwrap().value.get(), 1536);
        assert_eq!(
            entry.embedding_dim.as_ref().unwrap().provenance,
            Provenance::Default
        );

        // Zero / negative / OVER-u32::MAX dim is a loud typed error, never
        // coerced or truncated to a default width (S5: `1..=u32::MAX` bound).
        for bad in [0_i64, -3, i64::from(u32::MAX) + 1, 1 << 40] {
            let z = cascade_of(&format!(
                "[models.embed]\nmodel = \"a/b\"\nembedding_dim = {bad}\n"
            ));
            let err = resolve_algo_model(&z, "embed").unwrap_err();
            assert!(
                matches!(
                    err,
                    ConfigError::InvalidEmbeddingDim { ref algo_id, value }
                        if algo_id == "embed" && value == bad
                ),
                "embedding_dim {bad} must reject typed at resolve, got {err:?}"
            );
        }
    }

    #[test]
    fn embedding_dim_at_u32_max_resolves_to_provably_convertible_nonzero_u32() {
        // S5: the exact upper bound resolves to a NonZeroU32 (provably feedable
        // to `configure_embedding_dim` — no `as u32` truncation, no unwrap).
        let c = cascade_of(&format!(
            "[models.embed]\nmodel = \"a/b\"\nembedding_dim = {}\n",
            u32::MAX
        ));
        let entry = resolve_algo_model(&c, "embed").unwrap();
        assert_eq!(
            entry.require_embedding_dim("embed").unwrap().value.get(),
            u32::MAX
        );
    }

    #[test]
    fn setting_embedding_dim_bound_rejects_above_u32_max_accepts_u32_max() {
        // S5 write-boundary: `validate()` mirrors the resolve bound so a width the
        // storage adapter cannot latch never persists in the first place.
        let over = i64::from(u32::MAX) + 1; // 2^32 — a positive i64, yet unrepresentable as u32
        let s: AlgoModelSetting =
            serde_json::from_str(&format!(r#"{{"model":"a/b","embedding_dim":{over}}}"#)).unwrap();
        assert!(
            matches!(
                s.validate("embed").unwrap_err(),
                ConfigError::InvalidEmbeddingDim { algo_id, value }
                    if algo_id == "embed" && value == over
            ),
            "2^32 must reject typed at validate"
        );

        // The exact upper bound is accepted.
        let at: AlgoModelSetting = serde_json::from_str(&format!(
            r#"{{"model":"a/b","embedding_dim":{}}}"#,
            u32::MAX
        ))
        .unwrap();
        at.validate("embed").expect("u32::MAX is a valid width");
        // And 1 (the lower bound) is accepted.
        let one: AlgoModelSetting =
            serde_json::from_str(r#"{"model":"a/b","embedding_dim":1}"#).unwrap();
        one.validate("embed").expect("1 is a valid width");
    }

    #[test]
    fn require_embedding_dim_returns_configured_and_fails_loud_when_absent() {
        // Configured: returns the concrete width.
        let c = cascade_of("[models.embed]\nmodel = \"a/b\"\nembedding_dim = 384\n");
        let entry = resolve_algo_model(&c, "embed").unwrap();
        assert_eq!(
            entry.require_embedding_dim("embed").unwrap().value.get(),
            384
        );

        // Absent for an algo KNOWN to embed = loud MissingEmbeddingDim, never a
        // silently-guessed default width.
        let bare = cascade_of("[models.embed]\nmodel = \"a/b\"\n");
        let entry = resolve_algo_model(&bare, "embed").unwrap();
        assert!(entry.embedding_dim.is_none());
        let err = entry.require_embedding_dim("embed").unwrap_err();
        assert!(matches!(
            err,
            ConfigError::MissingEmbeddingDim { algo_id } if algo_id == "embed"
        ));
    }

    #[test]
    fn setting_non_positive_embedding_dim_is_a_loud_invalid_dim() {
        let s: AlgoModelSetting =
            serde_json::from_str(r#"{"model":"a/b","embedding_dim":0}"#).unwrap();
        assert!(matches!(
            s.validate("embed").unwrap_err(),
            ConfigError::InvalidEmbeddingDim { algo_id, value } if algo_id == "embed" && value == 0
        ));
    }

    // --- AlgoModelSetting (EM4A): FE/MCP-edited value contract ---------------

    #[test]
    fn setting_valid_json_round_trips_and_validates_ok() {
        // (a) valid full table: serde round-trip + validate == Ok.
        let json = r#"{
            "model": "openai/text-embedding-3-small",
            "reasoning_effort": "high",
            "max_input_tokens": 8192,
            "tokenizer": "cl100k_base",
            "fallback_policy": "split",
            "margin": 64
        }"#;
        let s: AlgoModelSetting = serde_json::from_str(json).unwrap();
        assert!(s.validate("embed_content").is_ok());
        // serde is lossless (deny_unknown_fields + skip-none) both directions.
        let reser = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<AlgoModelSetting>(&reser).unwrap(), s);
    }

    #[test]
    fn setting_minimal_json_defaults_optionals_to_none() {
        let s: AlgoModelSetting =
            serde_json::from_str(r#"{"model":"openrouter/z-ai/glm-5.3-flash"}"#).unwrap();
        assert!(s.reasoning_effort.is_none());
        assert!(s.max_input_tokens.is_none());
        assert!(s.max_batch_tokens.is_none());
        assert!(s.embedding_dim.is_none());
        assert!(s.tokenizer.is_none());
        assert!(s.fallback_policy.is_none());
        assert!(s.margin.is_none());
        assert!(s.validate("summarization").is_ok());
        // absent optionals serialize away → JSON stays a bare {model}.
        assert_eq!(
            serde_json::to_string(&s).unwrap(),
            r#"{"model":"openrouter/z-ai/glm-5.3-flash"}"#
        );
    }

    #[test]
    fn setting_unknown_field_is_a_loud_deserialize_error_never_dropped() {
        // deny_unknown_fields: a stale/typo'd FE key fails loud, not silently lost.
        let err =
            serde_json::from_str::<AlgoModelSetting>(r#"{"model":"a/b","reasoing_effort":"low"}"#)
                .unwrap_err();
        assert!(err.to_string().contains("unknown field"));
    }

    #[test]
    fn setting_empty_model_is_a_loud_empty_model_id() {
        // (b) negative family — reuse the read-side EmptyModelId rule.
        let s = AlgoModelSetting {
            model: "   ".to_owned(),
            reasoning_effort: None,
            max_input_tokens: None,
            max_batch_tokens: None,
            max_batch_items: None,
            max_batch_bytes: None,
            embedding_dim: None,
            request_dimensions: None,
            tokenizer: None,
            fallback_policy: None,
            margin: None,
        };
        assert!(matches!(
            s.validate("summarization").unwrap_err(),
            ConfigError::EmptyModelId { algo_id, .. } if algo_id == "summarization"
        ));
    }

    #[test]
    fn setting_bad_effort_is_a_loud_unsupported_effort() {
        let s: AlgoModelSetting =
            serde_json::from_str(r#"{"model":"a/b","reasoning_effort":"maximum"}"#).unwrap();
        assert!(matches!(
            s.validate("summarization").unwrap_err(),
            ConfigError::UnsupportedEffort { algo_id, value }
                if algo_id == "summarization" && value == "maximum"
        ));
    }

    #[test]
    fn setting_bad_fallback_policy_is_a_loud_typed_error() {
        let s: AlgoModelSetting =
            serde_json::from_str(r#"{"model":"a/b","fallback_policy":"truncate"}"#).unwrap();
        assert!(matches!(
            s.validate("embed").unwrap_err(),
            ConfigError::UnsupportedFallbackPolicy { algo_id, value }
                if algo_id == "embed" && value == "truncate"
        ));
    }

    #[test]
    fn setting_non_positive_cap_is_a_loud_invalid_cap() {
        let s: AlgoModelSetting =
            serde_json::from_str(r#"{"model":"a/b","max_input_tokens":0}"#).unwrap();
        assert!(matches!(
            s.validate("embed").unwrap_err(),
            ConfigError::InvalidModelCap { algo_id, value } if algo_id == "embed" && value == 0
        ));
    }

    #[test]
    fn setting_non_positive_batch_budget_is_a_loud_keyed_invalid_cap() {
        for bad in [0, -1] {
            let s: AlgoModelSetting =
                serde_json::from_str(&format!(r#"{{"model":"a/b","max_batch_tokens":{bad}}}"#))
                    .unwrap();
            assert!(
                matches!(
                    s.validate("embed_content").unwrap_err(),
                    ConfigError::InvalidCap { ref key, value }
                        if key == "models.embed_content.max_batch_tokens" && value == bad
                ),
                "validate must refuse a non-positive budget `{bad}`"
            );
        }
    }

    #[test]
    fn setting_misspelled_batch_budget_key_is_a_loud_deserialize_error() {
        let err =
            serde_json::from_str::<AlgoModelSetting>(r#"{"model":"a/b","max_batch_token":300000}"#)
                .unwrap_err();
        assert!(err.to_string().contains("unknown field"));
    }

    #[test]
    fn setting_negative_margin_is_a_loud_invalid_margin_never_coerced() {
        let s: AlgoModelSetting = serde_json::from_str(r#"{"model":"a/b","margin":-1}"#).unwrap();
        assert!(matches!(
            s.validate("embed").unwrap_err(),
            ConfigError::InvalidModelMargin { algo_id, value }
                if algo_id == "embed" && value == -1
        ));
    }

    #[test]
    fn setting_flatten_round_trips_through_cascade_to_resolve_algo_model() {
        // (c) flatten emits EXACTLY the keys resolve_algo_model reads:
        // setting -> to_layer_pairs -> Layer::from_pairs -> cascade -> resolve.
        let s = AlgoModelSetting {
            model: "openai/text-embedding-3-small".to_owned(),
            reasoning_effort: Some("high".to_owned()),
            max_input_tokens: Some(8192),
            max_batch_tokens: Some(300_000),
            max_batch_items: Some(96),
            max_batch_bytes: Some(400_000),
            embedding_dim: Some(1536),
            request_dimensions: Some(true),
            tokenizer: Some("cl100k_base".to_owned()),
            fallback_policy: Some("split".to_owned()),
            margin: Some(64),
        };
        s.validate("embed_content").unwrap();

        let pairs = s.to_layer_pairs("embed_content").unwrap();
        let mut c = Cascade::new();
        c.push(Layer::from_typed_pairs(pairs.clone().into_iter()));
        let entry = resolve_algo_model(&c, "embed_content").unwrap();

        let batch = entry
            .max_batch_tokens
            .as_ref()
            .expect("declared budget must read back off the projected layer");
        assert_eq!(batch.value, 300_000);
        assert_eq!(
            batch.provenance,
            Provenance::Env("HYLLA_MODELS__EMBED_CONTENT__MAX_BATCH_TOKENS".to_owned())
        );
        assert!(
            pairs.contains(&(
                "HYLLA_MODELS__EMBED_CONTENT__MAX_BATCH_TOKENS".to_owned(),
                PinnedLeaf::Inferred("300000".to_owned())
            )),
            "batch budget must project as an inferred leaf: {pairs:?}"
        );

        assert_eq!(entry.model.value, s.model);
        assert_eq!(
            entry.reasoning_effort.as_ref().unwrap().value,
            ReasoningEffort::from_normalized(s.reasoning_effort.as_ref().unwrap()).unwrap()
        );
        assert_eq!(entry.max_input_tokens.as_ref().unwrap().value, 8192);
        assert_eq!(entry.embedding_dim.as_ref().unwrap().value.get(), 1536);
        assert_eq!(entry.tokenizer.as_ref().unwrap().value, "cl100k_base");
        assert_eq!(
            entry.fallback_policy.as_ref().unwrap().value,
            FallbackPolicy::from_normalized(s.fallback_policy.as_ref().unwrap()).unwrap()
        );
        assert_eq!(entry.margin.as_ref().unwrap().value, 64);
        // A settings.db row is a declaration layer: its batch bounds must win
        // over the shipped definition, with the row as provenance.
        let items = entry.max_batch_items.as_ref().expect("declared items");
        assert_eq!(items.value, 96);
        assert_eq!(
            items.provenance,
            Provenance::Env("HYLLA_MODELS__EMBED_CONTENT__MAX_BATCH_ITEMS".to_owned())
        );
        assert_eq!(entry.max_batch_bytes.as_ref().unwrap().value, 400_000);
        assert!(entry.request_dimensions.as_ref().unwrap().value);
    }

    #[test]
    fn setting_non_positive_batch_items_or_bytes_is_a_loud_keyed_invalid_cap() {
        for field in ["max_batch_items", "max_batch_bytes"] {
            for bad in [0, -3] {
                let s: AlgoModelSetting =
                    serde_json::from_str(&format!(r#"{{"model":"a/b","{field}":{bad}}}"#)).unwrap();
                let want = format!("models.embed_content.{field}");
                assert!(
                    matches!(
                        s.validate("embed_content").unwrap_err(),
                        ConfigError::InvalidCap { ref key, value } if *key == want && value == bad
                    ),
                    "validate must refuse `{field} = {bad}`"
                );
            }
        }
    }

    #[test]
    fn request_dimensions_without_a_width_is_refused_on_both_sides() {
        let s: AlgoModelSetting =
            serde_json::from_str(r#"{"model":"a/b","request_dimensions":true}"#).unwrap();
        assert!(matches!(
            s.validate("embed").unwrap_err(),
            ConfigError::RequestDimensionsWithoutWidth { ref algo_id } if algo_id == "embed"
        ));
        let c = cascade_of("[models.embed]\nmodel = \"a/b\"\nrequest_dimensions = true\n");
        assert!(matches!(
            resolve_algo_model(&c, "embed").unwrap_err(),
            ConfigError::RequestDimensionsWithoutWidth { ref algo_id } if algo_id == "embed"
        ));
        // `false` needs no width: it asks for nothing.
        let off = cascade_of("[models.embed]\nmodel = \"a/b\"\nrequest_dimensions = false\n");
        assert!(
            !resolve_algo_model(&off, "embed")
                .unwrap()
                .request_dimensions
                .unwrap()
                .value
        );
    }

    #[test]
    fn setting_flatten_minimal_omits_optional_leaves_and_bare_key() {
        // Unset optionals emit nothing; bare `models.<algo>` never emitted, so
        // a flattened minimal setting resolves clean (no BareScalarModel).
        let s = AlgoModelSetting {
            model: "openrouter/z-ai/glm-5.3-flash".to_owned(),
            reasoning_effort: None,
            max_input_tokens: None,
            max_batch_tokens: None,
            max_batch_items: None,
            max_batch_bytes: None,
            embedding_dim: None,
            request_dimensions: None,
            tokenizer: None,
            fallback_policy: None,
            margin: None,
        };
        s.validate("summarization").unwrap();
        let pairs = s.to_layer_pairs("summarization").unwrap();
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].0, "HYLLA_MODELS__SUMMARIZATION__MODEL");
        assert_eq!(
            pairs[0].1,
            PinnedLeaf::Str("openrouter/z-ai/glm-5.3-flash".to_owned())
        );

        let mut c = Cascade::new();
        c.push(Layer::from_typed_pairs(pairs.into_iter()));
        let entry = resolve_algo_model(&c, "summarization").unwrap();
        assert_eq!(entry.model.value, "openrouter/z-ai/glm-5.3-flash");
        assert!(entry.reasoning_effort.is_none());
        assert!(entry.margin.is_none());
        // An undeclared budget stays undeclared: no compiled default here.
        assert!(entry.max_batch_tokens.is_none());
    }

    #[test]
    fn setting_flatten_never_emits_the_bare_scalar_key() {
        // (d) BareScalarModel regression stays: the flattened form is the TABLE
        // shape — the bare `models.<algo>` leaf is absent, so the legacy-shape
        // guard is not tripped by our own output.
        let s = AlgoModelSetting {
            model: "a/b".to_owned(),
            reasoning_effort: None,
            max_input_tokens: None,
            max_batch_tokens: None,
            max_batch_items: None,
            max_batch_bytes: None,
            embedding_dim: None,
            request_dimensions: None,
            tokenizer: None,
            fallback_policy: None,
            margin: None,
        };
        let pairs = s.to_layer_pairs("dm_llm").unwrap();
        assert!(
            !pairs
                .iter()
                .any(|(k, _)| k == "HYLLA_MODELS__DM_LLM" || k == "HYLLA_MODELS")
        );
        // and a genuinely bare scalar STILL fails loud (unchanged behavior).
        let bare = cascade_of("[models]\ndm_llm = \"legacy/model\"\n");
        assert!(matches!(
            resolve_algo_model(&bare, "dm_llm").unwrap_err(),
            ConfigError::BareScalarModel { .. }
        ));
    }

    #[test]
    fn setting_scalar_lookalike_string_leaves_round_trip_without_type_skew() {
        // S7 regression: a `model`/`tokenizer` string whose value LOOKS scalar
        // ("123", "true", "1.5", "-9") must survive flatten→cascade→resolve as
        // the exact string `validate()` accepted. Before the PinnedLeaf::Str
        // pin, `to_layer_pairs`→`from_pairs` inferred these to Integer/Bool/
        // Float and `resolve::<String>` failed with a mis-classed Deserialize —
        // a value validate() accepted yet the read side could not resolve.
        for lookalike in ["123", "true", "1.5", "-9", "false", "0"] {
            let s = AlgoModelSetting {
                model: lookalike.to_owned(),
                reasoning_effort: None,
                max_input_tokens: None,
                max_batch_tokens: None,
                max_batch_items: None,
                max_batch_bytes: None,
                embedding_dim: None,
                request_dimensions: None,
                tokenizer: Some(lookalike.to_owned()),
                fallback_policy: None,
                margin: None,
            };
            s.validate("embed")
                .expect("validate accepts scalar-lookalike string leaves");

            let mut c = Cascade::new();
            c.push(Layer::from_typed_pairs(
                s.to_layer_pairs("embed").unwrap().into_iter(),
            ));
            // Invariant: validate()-accepted ⇒ resolve_algo_model-resolvable.
            let entry = resolve_algo_model(&c, "embed").unwrap_or_else(|e| {
                panic!("validate-accepted `{lookalike}` must resolve (no type skew), got {e}")
            });
            assert_eq!(entry.model.value, lookalike);
            assert_eq!(entry.tokenizer.as_ref().unwrap().value, lookalike);
        }
    }

    #[test]
    fn setting_integer_leaves_still_infer_to_i64_not_over_pinned() {
        // Guard the OTHER side of the pin: max_input_tokens/margin must remain
        // PinnedLeaf::Inferred so they re-infer to i64 (a String "8192" would
        // fail resolve::<i64>). Locks that the S7 fix did not over-pin.
        let s = AlgoModelSetting {
            model: "openai/text-embedding-3-small".to_owned(),
            reasoning_effort: None,
            max_input_tokens: Some(8192),
            max_batch_tokens: None,
            max_batch_items: None,
            max_batch_bytes: None,
            embedding_dim: Some(1536),
            request_dimensions: None,
            tokenizer: None,
            fallback_policy: None,
            margin: Some(64),
        };
        let pairs = s.to_layer_pairs("embed").unwrap();
        assert!(pairs.contains(&(
            "HYLLA_MODELS__EMBED__MAX_INPUT_TOKENS".to_owned(),
            PinnedLeaf::Inferred("8192".to_owned())
        )));
        assert!(pairs.contains(&(
            "HYLLA_MODELS__EMBED__MARGIN".to_owned(),
            PinnedLeaf::Inferred("64".to_owned())
        )));
        assert!(pairs.contains(&(
            "HYLLA_MODELS__EMBED__EMBEDDING_DIM".to_owned(),
            PinnedLeaf::Inferred("1536".to_owned())
        )));

        let mut c = Cascade::new();
        c.push(Layer::from_typed_pairs(pairs.into_iter()));
        let entry = resolve_algo_model(&c, "embed").unwrap();
        assert_eq!(entry.max_input_tokens.as_ref().unwrap().value, 8192);
        assert_eq!(entry.margin.as_ref().unwrap().value, 64);
        assert_eq!(entry.embedding_dim.as_ref().unwrap().value.get(), 1536);
    }

    #[test]
    fn setting_non_canonical_algo_id_fails_typed_at_both_boundaries() {
        // S8 regression: an algo id outside the canonical keypath charset would
        // case-fold/`__`-split to a DIFFERENT keypath than resolve reads,
        // silently misrouting the setting. Both write boundaries reject it.
        let s = AlgoModelSetting {
            model: "openrouter/z-ai/glm-5.3-flash".to_owned(),
            reasoning_effort: None,
            max_input_tokens: None,
            max_batch_tokens: None,
            max_batch_items: None,
            max_batch_bytes: None,
            embedding_dim: None,
            request_dimensions: None,
            tokenizer: None,
            fallback_policy: None,
            margin: None,
        };
        for bad in [
            "Foo", "foo__bar", "foo_", "foo.bar", "foo-bar", "foo bar", "",
        ] {
            assert!(
                matches!(
                    s.validate(bad).unwrap_err(),
                    ConfigError::InvalidAlgoId { ref algo_id, .. } if algo_id == bad
                ),
                "validate must reject non-canonical algo id `{bad}`"
            );
            assert!(
                matches!(
                    s.to_layer_pairs(bad).unwrap_err(),
                    ConfigError::InvalidAlgoId { ref algo_id, .. } if algo_id == bad
                ),
                "to_layer_pairs must reject non-canonical algo id `{bad}`"
            );
        }
        // Canonical ids (single `_`, digits, LEADING `_` = fold-safe) still
        // succeed at both boundaries. `_foo` folds to `models._foo.model` = the
        // read key, so it is NOT rejected (only a TRAILING `_` abuts the `__`
        // delimiter into a mis-split `___`).
        for good in [
            "embed_content",
            "dm_llm",
            "concept_extraction",
            "algo7",
            "_foo",
        ] {
            s.validate(good).unwrap();
            s.to_layer_pairs(good).unwrap();
        }
    }

    // --- E4C-1B0F: the promoted shared optional-width resolver ---------------

    /// The canonical inventory is the BARE key first, then the eleven leaves in
    /// [`ModelEntry`] order — the exact set [`resolve_optional_embedding_dim`]
    /// probes and every consumer names in its absence diagnostic.
    #[test]
    fn algo_probe_keys_are_the_bare_key_plus_eleven_leaves() {
        let keys = algo_probe_keys("embed_content").unwrap();
        assert_eq!(
            keys,
            vec![
                "models.embed_content",
                "models.embed_content.model",
                "models.embed_content.reasoning_effort",
                "models.embed_content.max_input_tokens",
                "models.embed_content.max_batch_tokens",
                "models.embed_content.max_batch_items",
                "models.embed_content.max_batch_bytes",
                "models.embed_content.embedding_dim",
                "models.embed_content.request_dimensions",
                "models.embed_content.tokenizer",
                "models.embed_content.fallback_policy",
                "models.embed_content.margin",
            ]
        );
    }

    /// Both the inventory and the resolver gate the algorithm id BEFORE any
    /// keypath is constructed or probed — a non-canonical id can never silently
    /// address a different family.
    #[test]
    fn shared_resolver_rejects_invalid_algo_ids_before_probing() {
        let c = cascade_of("[models.embed]\nmodel = \"a/b\"\nembedding_dim = 8\n");
        for invalid in [
            "embed.content",
            "EmbedContent",
            "embed_content_",
            "",
            "a__b",
        ] {
            assert!(
                matches!(
                    algo_probe_keys(invalid).unwrap_err(),
                    ConfigError::InvalidAlgoId { ref algo_id, .. } if algo_id == invalid
                ),
                "algo_probe_keys must reject `{invalid}` at the canonical-id gate"
            );
            assert!(
                matches!(
                    resolve_optional_embedding_dim(&c, invalid).unwrap_err(),
                    ConfigError::InvalidAlgoId { ref algo_id, .. } if algo_id == invalid
                ),
                "resolve_optional_embedding_dim must reject `{invalid}` before probing"
            );
        }
    }

    /// A known configured width resolves to the exact value AND the exact
    /// winning layer's provenance.
    #[test]
    fn shared_resolver_returns_the_configured_width_and_provenance() {
        let c = cascade_of("[models.embed_content]\nmodel = \"a/b\"\nembedding_dim = 1536\n");
        let dim = resolve_optional_embedding_dim(&c, "embed_content")
            .unwrap()
            .expect("a configured width is Some");
        assert_eq!(dim.value.get(), 1536);
        assert_eq!(dim.provenance, Provenance::Default);

        let mut env = cascade_of("[models.embed_content]\nmodel = \"a/b\"\nembedding_dim = 8\n");
        env.push(Layer::from_pairs(
            vec![(
                "HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM".to_owned(),
                "16".to_owned(),
            )]
            .into_iter(),
        ));
        let dim = resolve_optional_embedding_dim(&env, "embed_content")
            .unwrap()
            .expect("configured");
        assert_eq!(dim.value.get(), 16);
        assert_eq!(
            dim.provenance,
            Provenance::Env("HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM".to_owned())
        );
    }

    /// TRUE nine-key absence is `None` (vector-less is legitimate), but ANY
    /// probe hit routes into the typed fail-loud family — never a silent
    /// downgrade to vector-less.
    #[test]
    fn shared_resolver_absence_is_none_and_any_hit_fails_loud_typed() {
        let unrelated = cascade_of("[storage]\nbackend = \"sqlite\"\n");
        assert!(
            resolve_optional_embedding_dim(&unrelated, "embed_content")
                .expect("absence is not an error")
                .is_none()
        );

        // model present, width absent → MissingEmbeddingDim (never a default).
        let no_dim = cascade_of("[models.embed_content]\nmodel = \"a/b\"\n");
        assert!(matches!(
            resolve_optional_embedding_dim(&no_dim, "embed_content").unwrap_err(),
            ConfigError::MissingEmbeddingDim { algo_id } if algo_id == "embed_content"
        ));

        // width present, model absent → MissingKey (a hit means "configured").
        let partial = cascade_of("[models.embed_content]\nembedding_dim = 8\n");
        assert!(matches!(
            resolve_optional_embedding_dim(&partial, "embed_content").unwrap_err(),
            ConfigError::MissingKey(k) if k == "models.embed_content.model"
        ));

        // legacy bare scalar → loud migrate error, never read as absence.
        let bare = cascade_of("[models]\nembed_content = \"openai/legacy\"\n");
        assert!(matches!(
            resolve_optional_embedding_dim(&bare, "embed_content").unwrap_err(),
            ConfigError::BareScalarModel { .. }
        ));

        // out-of-domain width → typed reject, never a silent clamp.
        let zero = cascade_of("[models.embed_content]\nmodel = \"a/b\"\nembedding_dim = 0\n");
        assert!(matches!(
            resolve_optional_embedding_dim(&zero, "embed_content").unwrap_err(),
            ConfigError::InvalidEmbeddingDim { value, .. } if value == 0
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
