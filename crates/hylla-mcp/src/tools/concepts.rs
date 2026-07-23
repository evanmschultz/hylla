//! `hylla_submit_concepts` / `hylla_link_corpus` — the storage-backed halves
//! of the cross-domain concept-group killer feature (SPEC §1.1.18/§1.1.21,
//! §4.10, §7).
//!
//! `hylla_submit_concepts` is a thin wrapper over
//! [`hylla_concept::handlers::submit_concepts`] — that function's signature
//! already takes `&dyn hylla_storage::Storage` directly, so this tool does
//! only wire-shape translation, no adapter glue.
//!
//! `hylla_link_corpus` wraps [`hylla_concept::handlers::link_corpus`], which
//! needs a live [`hylla_llm::Embedder`]/[`hylla_llm::AnalogyJudge`] pair and
//! a [`hylla_config::ThresholdTable`]. `HyllaServer` holds neither (this
//! build unit's file scope is this module plus `lib.rs` module
//! declarations, not `HyllaServer`'s own field set), so the wire params
//! carry the OpenAI-compatible endpoint/model to build a fresh
//! [`hylla_llm::OpenAiCompat`] pair and the threshold table as a TOML
//! fragment per call — no server-side LLM state, no hidden defaults, and
//! per-model thresholds are still sourced from data the caller supplies
//! rather than a hardcoded constant (SPEC §1.1.25).
use hylla_llm::OpenAiCompat;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;

/// Every tool method in this module ultimately fails with one of these — see
/// `tools::enrich::EnrichToolError`'s doc for why this is a local type
/// rather than a shared one.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ConceptToolError {
    /// A storage read/write failed.
    #[error(transparent)]
    Storage(#[from] hylla_storage::StorageError),
    /// `hylla_submit_concepts`'s handler failed (a mint/gate rejection or a
    /// storage error).
    #[error(transparent)]
    Submit(#[from] hylla_concept::handlers::SubmitConceptsError),
    /// `hylla_link_corpus`'s handler failed (prefilter, judge, or storage).
    #[error(transparent)]
    Link(#[from] hylla_concept::handlers::LinkCorpusError),
    /// The E6 extract-phase gate/marker handler failed (a marker read/write or
    /// a summary-frontier computation error).
    #[error(transparent)]
    ExtractReady(#[from] hylla_concept::handlers::ExtractReadyError),
    /// Authority resolution (`resolve_authority`) rejected
    /// `hylla_concept_extract_ready`'s artifact/branch/pin tuple — carries the
    /// shared [`super::search::ToolError`] so the typed [`crate::McpError`] tag
    /// (`authority-missing`/`artifact-out-of-scope`/`branch-mismatch`/…)
    /// survives to the wire unflattened.
    #[error(transparent)]
    Authority(#[from] super::search::ToolError),
    /// The caller-supplied `thresholds_toml`/`models_toml` failed to resolve,
    /// or the embedding algo has no `max_input_tokens` cap
    /// ([`hylla_config::ConfigError::MissingEmbeddingCap`], fail-loud — never an
    /// uncapped embed, §1.1.22).
    #[error(transparent)]
    Config(#[from] hylla_config::ConfigError),
    /// The embeddings pre-flight token counter could not be built — an unknown
    /// `models.<algo>.tokenizer` name. Fail-loud: a wrong tokenizer yields wrong
    /// pre-flight counts (the silent-cap class §1.1.22 forbids).
    #[error(transparent)]
    Llm(#[from] hylla_llm::LlmError),
    /// The embedding algorithm has no `models.<algo>.tokenizer` configured; the
    /// pre-flight guard needs one to count input tokens (no silent default).
    #[error(
        "embedding algorithm `{algo_id}` has no `models.{algo_id}.tokenizer` configured \
         (the pre-flight guard needs one; no silent default)"
    )]
    MissingTokenizer {
        /// The embedding algorithm id with no tokenizer.
        algo_id: String,
    },
    /// The embedding algorithm has no `models.<algo>.fallback_policy` configured;
    /// over-cap handling needs one (no silent default).
    #[error(
        "embedding algorithm `{algo_id}` has no `models.{algo_id}.fallback_policy` configured \
         (over-cap handling needs one; no silent default)"
    )]
    MissingFallbackPolicy {
        /// The embedding algorithm id with no fallback policy.
        algo_id: String,
    },
    /// `ArtifactRef::new` rejected an empty `artifact_id`/`branch`.
    #[error(transparent)]
    InvalidArtifactRef(#[from] hylla_model::ModelError),
    /// Deriving the committed edge snapshot from `edge_version` failed — a
    /// negative band or an astronomically large one overflowing `band*SCALE`
    /// (BC1: `expresses` edges land committed-band `N*SCALE`, never a raw
    /// band-0 value a GDD edit / reconcile sweep would treat as working
    /// residue). Typed via the domain model, never a silent `i64` wrap.
    #[error(transparent)]
    SnapshotDerive(hylla_model::ModelError),
    /// A caller-supplied bound (`edge_version`, `budget`, `resummarize_attempt`)
    /// was invalid — every such bound in this crate's tools is required and
    /// explicit (SPEC §1.1.22 NO SILENT CAPS).
    #[error("`{field}` must be greater than zero")]
    ZeroBound {
        /// Which param was zero.
        field: &'static str,
    },
    /// `embed_model` (the model the embedder actually calls + the per-model
    /// threshold key) diverged from the `model` the resolved
    /// `models.<embed_algo_id>` entry declares (finding S1). The pre-flight guard
    /// derives its cap/margin/tokenizer from that ENTRY, so a divergent
    /// `embed_model` would guard model-B's input with model-A's cap and
    /// tokenizer — a silent cross-model mismatch. Fail loud: the guard, its
    /// cap/tokenizer, and the embedder must all resolve to ONE `ModelEntry`.
    #[error(
        "`embed_model` (`{embed_model}`) diverges from the model declared by \
         `models.{embed_algo_id}` (`{entry_model}`): the pre-flight guard's cap/tokenizer \
         are resolved from that entry, so the embedder and the guard must name the same model"
    )]
    EmbedModelMismatch {
        /// The `embed_model` wire param (embedder + threshold key).
        embed_model: String,
        /// The `models.<algo>` key resolved for the guard.
        embed_algo_id: String,
        /// The `model` the resolved entry declares.
        entry_model: String,
    },
}

impl From<ConceptToolError> for rmcp::ErrorData {
    fn from(err: ConceptToolError) -> Self {
        match err {
            // Reuse `ToolError`'s own conversion so the scope/authority typed
            // tags reach the client exactly as `McpError` defines them
            // (`authority-missing`/`artifact-out-of-scope`/…), never flattened.
            ConceptToolError::Authority(inner) => inner.into(),
            other => rmcp::ErrorData::internal_error(other.to_string(), None),
        }
    }
}

/// One caller-submitted concept candidate, wire-shaped.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ConceptRequestParam {
    /// Display name this candidate was extracted under.
    pub name: String,
    /// The grounded summary — required (a label-only summary is rejected by
    /// [`hylla_concept::candidate::gate`]).
    pub summary: String,
    /// The domain this candidate was extracted from (e.g. `"rust-source"`).
    pub domain: String,
    /// Node ids, within the submitting artifact, that express this concept.
    pub node_ids: Vec<String>,
}

/// Wire params for `hylla_submit_concepts`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct SubmitConceptsParams {
    /// The artifact submitting these concepts.
    pub artifact_id: String,
    /// The artifact's branch.
    pub branch: String,
    /// Committed ingest-count BAND `N` the `expresses` edges are written at
    /// (BC1: encoded `N*SCALE` via [`Snapshot::committed`], never a raw
    /// band-0 value). Must be a non-negative band; overflow/negative =
    /// typed [`ConceptToolError::SnapshotDerive`].
    pub edge_version: i64,
    /// The candidates to submit.
    pub concepts: Vec<ConceptRequestParam>,
}

/// One concept's submission outcome, wire-shaped.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SubmitConceptOutcomeDto {
    /// The concept's stable slug.
    pub slug: String,
    /// `true` if this submission minted a brand-new physical concept node.
    pub created: bool,
    /// How many `expresses` edges this submission wrote.
    pub expresses_written: u64,
}

/// `hylla_submit_concepts` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SubmitConceptsOutput {
    /// Per-concept outcomes, in request order.
    pub outcomes: Vec<SubmitConceptOutcomeDto>,
}

/// One concept card to run the analogy pipeline over, wire-shaped.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ConceptCardParam {
    /// The concept's stable slug (typically already minted via a prior
    /// `hylla_submit_concepts` call).
    pub slug: String,
    /// The grounded summary the embedder/judge reason over.
    pub summary: String,
    /// The domain this concept instance belongs to.
    pub domain: String,
}

/// Wire params for `hylla_link_corpus`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct LinkCorpusParams {
    /// The concepts to run prefilter + judge over.
    pub concepts: Vec<ConceptCardParam>,
    /// OpenAI-compatible embeddings endpoint base URL, e.g.
    /// `http://localhost:11434/v1`.
    pub embed_base_url: String,
    /// The embedding model id — also the per-model threshold lookup key.
    pub embed_model: String,
    /// OpenAI-compatible chat-completions endpoint base URL for the
    /// pairwise judge.
    pub judge_base_url: String,
    /// The chat model id backing the judge — also the per-model threshold
    /// lookup key.
    pub judge_model: String,
    // NOTE: no `judge_prompt_version` param — the analogy-judge prompt version
    // is single-sourced from the prompt registry inside `ChatAnalogyJudge`
    // (E1 F1); a caller knob here would silently diverge from the rendered
    // template's actual version.
    /// A [`hylla_config::ThresholdTable`] TOML fragment; must contain
    /// entries for both `embed_model` and `judge_model` (SPEC §1.1.25 — a
    /// missing entry is a loud error, never a fallback constant).
    pub thresholds_toml: String,
    /// Max candidate pairs the embeddings prefilter may keep before the
    /// judge stage runs; required, no default (SPEC §1.1.22).
    pub budget: u32,
    /// A `models.<algo_id>` TOML fragment (same per-call-config, no-server-state
    /// pattern as `thresholds_toml`) supplying the embedding algo's cap,
    /// margin, tokenizer, and fallback policy for the Em1 pre-flight guard.
    pub models_toml: String,
    /// The embedding algorithm id to resolve in `models_toml` — also the
    /// [`hylla_config::ConfigError::MissingEmbeddingCap`] subject if it has no
    /// `max_input_tokens` (fail-loud, never uncapped; §1.1.22).
    pub embed_algo_id: String,
    /// Caller-supplied run/pass id correlating every reported fallback event
    /// (a plain String; no server-side id minting).
    pub run_id: String,
    /// 1-based resummarize attempt for this pass (default 1). Threaded into the
    /// §6.3.2.3 fallback phase matrix so a re-run of an over-cap SUMMARY past
    /// [`hylla_llm::MAX_RESUMMARIZE_ATTEMPTS`] reports terminal `reject` instead
    /// of looping (finding S4). Validated ≥ 1 — a `0` is a loud
    /// [`ConceptToolError::ZeroBound`], never coerced to "try 1" (§1.1.22).
    #[serde(default = "default_resummarize_attempt")]
    pub resummarize_attempt: u8,
}

/// serde default for [`LinkCorpusParams::resummarize_attempt`]: the FIRST pass is
/// attempt 1 (1-based), so an omitted field means "this is the first try", never
/// a 0-based counter that would mis-measure the terminal-reject boundary.
fn default_resummarize_attempt() -> u8 {
    1
}

/// One REPORTED over-cap embedding fallback, wire-shaped
/// ([`hylla_llm::FallbackEvent`] projected for MCP output — §6.3.2, §1.1.22).
#[derive(Debug, Serialize, JsonSchema)]
pub struct FallbackEventDto {
    /// Identity of the over-cap node (a concept slug).
    pub node: String,
    /// Embedding phase: `"content"` or `"summary"`.
    pub field: String,
    /// The embedding model the cap was enforced for.
    pub model: String,
    /// Diagnostic local token count; `null` when the provider isolated the
    /// offender (no fabricated count). `u64` mirrors
    /// [`hylla_llm::FallbackEvent::tokens`] so the real count projects verbatim,
    /// never a `u32::MAX` clamp on a pathologically large input (finding S6).
    pub tokens: Option<u64>,
    /// The effective cap (`max_input_tokens − margin`) in force.
    pub cap: u64,
    /// The canonical fallback-policy token (`resummarize|split|reject`).
    pub policy: String,
    /// The §6.3.2.3-resolved action token (`resummarize|split|reject`).
    pub outcome: String,
    /// The resummarize attempt number iff `outcome == "resummarize"`.
    pub resummarize_attempt: Option<u8>,
    /// The caller's run/pass id this fallback belongs to.
    pub run_id: String,
}

/// `hylla_link_corpus` output — counts, never the edges themselves (a caller
/// wanting the minted edges follows up with `hylla_graph_nav`/`hylla_search`,
/// same pattern as every other mutating tool in this crate).
#[derive(Debug, Serialize, JsonSchema)]
pub struct LinkCorpusOutput {
    /// Pairs accepted and persisted as canonical or demoted-candidate edges.
    pub accepted: u64,
    /// Pairs the judge rejected.
    pub rejected: u64,
    /// Accepted pairs that lost to an existing human-curated edge.
    pub demoted: u64,
    /// How many pairs cleared the embed threshold before `budget` truncation.
    pub prefilter_considered: u64,
    /// Whether `budget` cut candidates the embed threshold kept.
    pub prefilter_truncated: bool,
    /// Every over-cap concept the embeddings pre-flight guard rejected —
    /// REPORTED, never silent (§6.3.2, §1.1.22 NO SILENT CAPS).
    pub fallback_events: Vec<FallbackEventDto>,
}

/// Wire params for `hylla_concept_extract_ready`.
///
/// `deny_unknown_fields`: an extra/misspelled param is a loud deserialization
/// error, never a silently-dropped no-op (SPEC §1.1.22 NO SILENT CAPS). The
/// artifact/branch/pin triple is schema-mandatory (this is a bounded READ that
/// funnels the shared `resolve_authority`).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConceptExtractReadyParams {
    /// The artifact whose extract-readiness to report — MANDATORY authority
    /// (SPEC §3.1.3/§14.1); the frontier is artifact/branch/snapshot-pinned.
    pub artifact_id: String,
    /// The artifact's branch — MANDATORY; branch is an identity key.
    pub branch: String,
    /// The snapshot the summary frontier is computed AS OF, in canonical wire
    /// spelling (`@LATEST` | `snapshot:<i64>` | `release:<x.y.z>` |
    /// `git_hash:<hash>`).
    pub version_pin: String,
    /// Optional fixed diff window (`<lower>..<upper>`); its resolved upper may
    /// never exceed the pin (AC3).
    #[serde(default)]
    pub version_range: Option<String>,
}

/// `hylla_concept_extract_ready` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConceptExtractReadyOutput {
    /// `true` iff the artifact is ready to run the concept extract phase NOW
    /// (summary frontier empty AND not already marked done).
    pub ready: bool,
    /// How many dep-leveled ready units the summary frontier still holds
    /// (`0` = every eligible node summarized) — reported, never a silent bool.
    pub summary_frontier_remaining: u64,
    /// `true` iff an extract-done marker already exists for the artifact.
    pub already_marked: bool,
}

/// Wire params for `hylla_concept_extract_mark_done` — a corpus metadata WRITE
/// (`Wm`), so like `hylla_submit_concepts` it takes only the artifact identity
/// (no `version_pin`): the marker mints at the fixed committed BC1 band.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConceptExtractMarkDoneParams {
    /// The artifact to mark extract-done.
    pub artifact_id: String,
    /// The artifact's branch.
    pub branch: String,
}

/// `hylla_concept_extract_mark_done` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConceptExtractMarkDoneOutput {
    /// The marker node's corpus id.
    pub marker_id: String,
    /// `true` if this call minted the marker, `false` if it already existed
    /// (an idempotent in-place re-mark).
    pub newly_marked: bool,
}

#[tool_router(router = concepts_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Converges/mints the corpus-scope concept node for each candidate and
    /// writes artifact-scoped `expresses` edges (SPEC §1.1.18).
    #[tool(
        name = "hylla_submit_concepts",
        description = "Submits LLM-judged cross-domain concept links for a node."
    )]
    async fn hylla_submit_concepts_tool(
        &self,
        Parameters(params): Parameters<SubmitConceptsParams>,
    ) -> Result<Json<SubmitConceptsOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_submit_concepts")?;
        self.run_submit_concepts(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Runs the embeddings-prefilter + LLM-pairwise-verdict analogy pipeline
    /// over a caller-supplied concept batch and mints `analogous-to` edges
    /// (SPEC §4.3.2).
    #[tool(
        name = "hylla_link_corpus",
        description = "Runs the embeddings-prefilter + LLM-pairwise-verdict analogy pipeline and mints analogous-to edges."
    )]
    async fn hylla_link_corpus_tool(
        &self,
        Parameters(params): Parameters<LinkCorpusParams>,
    ) -> Result<Json<LinkCorpusOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_link_corpus")?;
        self.run_link_corpus(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Reports whether an artifact is ready for the concept EXTRACT phase:
    /// its summary frontier is empty AND it is not already marked done
    /// (SPEC §4.11.1 phase 1).
    #[tool(
        name = "hylla_concept_extract_ready",
        description = "Reports whether an artifact is ready for the concept extract phase: its summary frontier is empty and it is not already marked done."
    )]
    async fn hylla_concept_extract_ready_tool(
        &self,
        Parameters(params): Parameters<ConceptExtractReadyParams>,
    ) -> Result<Json<ConceptExtractReadyOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_concept_extract_ready")?;
        self.run_concept_extract_ready(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Writes an artifact's durable extract-done marker so the extract-ready
    /// feed stops re-emitting it — idempotent (SPEC §4.11.1 phase 1).
    #[tool(
        name = "hylla_concept_extract_mark_done",
        description = "Writes an artifact's durable extract-done marker so the extract-ready feed stops re-emitting it (idempotent)."
    )]
    async fn hylla_concept_extract_mark_done_tool(
        &self,
        Parameters(params): Parameters<ConceptExtractMarkDoneParams>,
    ) -> Result<Json<ConceptExtractMarkDoneOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_concept_extract_mark_done")?;
        self.run_concept_extract_mark_done(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

impl HyllaServer {
    async fn run_submit_concepts(
        &self,
        params: SubmitConceptsParams,
    ) -> Result<SubmitConceptsOutput, ConceptToolError> {
        // C1-class (SOL): a `Wm` corpus-metadata WRITE MUST funnel the SAME
        // authority gate every bounded read does — a bare `ArtifactRef::new` from
        // params let an artifact-A-bound spawn pass artifact B here and mint corpus
        // `concept.Concept` nodes + `Scope::Artifact(B)` `expresses` edges with ZERO
        // refusal. `resolve_authority` makes the binding's pinned artifact+branch
        // WIN over the params: a divergent B is a typed `ArtifactOutOfScope` /
        // `BranchMismatch` refusal BEFORE any write (the identity gate runs
        // pre-storage in `resolve_bounded_read`), while an UNBOUND orch call
        // (binding None) is used as-is. No `version_pin` param exists (the
        // `expresses` edges mint at the caller's committed BC1 `edge_version` band,
        // NOT at the pin), so `@LATEST` supplies the authority ceiling only — the
        // resolved snapshot gates the call, it never sets the edges' band.
        let bounded = self
            .resolve_authority(params.artifact_id, params.branch, "@LATEST", None)
            .await?;
        let artifact = bounded.artifact_ref;

        // Symmetric kind gate (the `Wm` write half, SPEC §1.1.16): the corpus
        // `concept.Concept` node this submission converges/mints (kind minted as
        // `"concept.Concept"` in `hylla_concept::handlers::submit_concepts`) must be
        // in scope, raising `out-of-scope-write` rather than silently minting under
        // a binding that denies the concept kind. The artifact-scoped `expresses`
        // edge write is already gated by the resolved artifact pin above (binding
        // artifact wins), so the two gates together close the whole write surface.
        self.scope()
            .check_write("concept.Concept")
            // Route `OutOfScopeWrite` through `Authority`→`ToolError::Scope` so the
            // SPEC-named `out-of-scope-write` tag survives to the wire unflattened
            // (the same path `resolve_authority`/`mark_done` use for typed tags).
            .map_err(|e| ConceptToolError::Authority(e.into()))?;

        let requests: Vec<hylla_concept::handlers::SubmitConceptRequest> = params
            .concepts
            .into_iter()
            .map(|c| hylla_concept::handlers::SubmitConceptRequest {
                name: c.name.into(),
                summary: c.summary.into(),
                domain: c.domain.into(),
                node_ids: c
                    .node_ids
                    .into_iter()
                    .map(super::search::parse_node_id)
                    .collect(),
            })
            .collect();

        // BC1: `edge_version` is a committed ingest-count BAND `N`, encoded as
        // `N*SCALE` — NOT a raw snapshot value. A raw band-0 `Snapshot::new`
        // would sit at a working-looking sub-`SCALE` value a later GDD edit /
        // reconcile sweep would destroy as residue (DL-18/DL-25). Fail-loud on
        // a negative or overflowing band, never a coerced snapshot.
        let edge_snapshot = hylla_model::Snapshot::committed(params.edge_version)
            .map_err(ConceptToolError::SnapshotDerive)?;

        // DL-92 (§1.1.30 — lagom bounds gate WRITES too): `edge_version` is a
        // CALLER-CHOSEN band independent of the authority pin, so a spawn bound at
        // `Snapshot(N)` could otherwise mint `expresses` edges at `M > N` —
        // committed graph state PAST its ceiling. Route the SHARED write-band
        // ceiling gate: bound + band above the resolved ceiling (`bounded.at`, Copy,
        // still readable after the artifact_ref move) is a typed refusal naming both
        // numbers; an UNBOUND orch call is unchanged. Routed through
        // `Authority`→`ToolError::Scope` so the `snapshot-bound-exceeded` tag reaches
        // the wire unflattened, same path the identity gate uses.
        crate::authority_gate::enforce_write_band_ceiling(
            edge_snapshot,
            bounded.at,
            self.scope().authority.as_ref(),
        )
        .map_err(|e| ConceptToolError::Authority(e.into()))?;

        let outcomes = hylla_concept::handlers::submit_concepts(
            self.storage(),
            &artifact,
            edge_snapshot,
            requests,
        )
        .await?;

        Ok(SubmitConceptsOutput {
            outcomes: outcomes
                .into_iter()
                .map(|o| SubmitConceptOutcomeDto {
                    slug: o.slug.to_string(),
                    created: o.created,
                    expresses_written: o.expresses_written,
                })
                .collect(),
        })
    }

    async fn run_link_corpus(
        &self,
        params: LinkCorpusParams,
    ) -> Result<LinkCorpusOutput, ConceptToolError> {
        if params.budget == 0 {
            return Err(ConceptToolError::ZeroBound { field: "budget" });
        }
        if params.resummarize_attempt == 0 {
            // 1-based domain (finding S4/S5): a 0 attempt cannot measure the
            // terminal-reject boundary; fail loud rather than coerce to "try 1".
            return Err(ConceptToolError::ZeroBound {
                field: "resummarize_attempt",
            });
        }
        let budget = params.budget as usize;

        let concepts: Vec<hylla_concept::Concept> = params
            .concepts
            .into_iter()
            .map(|c| hylla_concept::Concept {
                slug: hylla_concept::ConceptSlug::from_raw(c.slug),
                summary: c.summary.into(),
                domain: c.domain.into(),
            })
            .collect();

        // Resolve the Em1 pre-flight guard AND its model from ONE
        // `models.<embed_algo_id>` entry BEFORE any network call, so a missing
        // embedding cap fails loud (§1.1.22, never uncapped) up front rather than
        // after a doomed round trip. `guard_model` = the model that entry's
        // cap/tokenizer belong to (finding S1).
        let (guard, guard_model) = build_embed_guard(
            &params.models_toml,
            &params.embed_algo_id,
            &params.run_id,
            params.resummarize_attempt,
        )?;

        // Single-resolution-source invariant (finding S1): the embedder must call
        // the SAME model the guard's cap/tokenizer were resolved for. A divergent
        // `embed_model` would guard model-B's input with model-A's cap — a silent
        // cross-model mismatch. Fail loud; never guard one model with another's
        // ceiling.
        if params.embed_model != guard_model {
            return Err(ConceptToolError::EmbedModelMismatch {
                embed_model: params.embed_model,
                embed_algo_id: params.embed_algo_id,
                entry_model: guard_model,
            });
        }

        // Build the embedder from the resolved entry model, so the guard, its
        // cap/tokenizer, the embedder, and the threshold key (= `model_id()`) all
        // derive from that one entry.
        let embedder = OpenAiCompat::new(params.embed_base_url, guard_model);
        let chat = OpenAiCompat::new(params.judge_base_url, params.judge_model.clone());
        let judge = hylla_concept::analogy::ChatAnalogyJudge::new(chat, params.judge_model);
        let thresholds = hylla_config::ThresholdTable::from_toml(&params.thresholds_toml)?;

        let outcome = hylla_concept::handlers::link_corpus(
            self.storage(),
            &embedder,
            &judge,
            &concepts,
            &thresholds,
            budget,
            &guard,
        )
        .await?;

        Ok(LinkCorpusOutput {
            accepted: outcome.accepted,
            rejected: outcome.rejected,
            demoted: outcome.demoted,
            prefilter_considered: outcome.prefilter_considered as u64,
            prefilter_truncated: outcome.prefilter_truncated,
            fallback_events: outcome
                .fallback_events
                .iter()
                .map(fallback_event_dto)
                .collect(),
        })
    }

    async fn run_concept_extract_ready(
        &self,
        params: ConceptExtractReadyParams,
    ) -> Result<ConceptExtractReadyOutput, ConceptToolError> {
        // Authority mandatory: the summary frontier is computed over the pinned
        // committed view of the bound artifact (a later ingest or another
        // session's working edit never changes a bound spawn's readiness).
        // Funnels the ONE shared `resolve_authority` every bounded read uses.
        let bounded = self
            .resolve_authority(
                params.artifact_id,
                params.branch,
                &params.version_pin,
                params.version_range.as_deref(),
            )
            .await?;
        let status = hylla_concept::handlers::extract_ready(
            self.storage(),
            &bounded.artifact_ref,
            bounded.at,
        )
        .await?;
        Ok(ConceptExtractReadyOutput {
            ready: status.ready,
            summary_frontier_remaining: status.summary_frontier_remaining,
            already_marked: status.already_marked,
        })
    }

    async fn run_concept_extract_mark_done(
        &self,
        params: ConceptExtractMarkDoneParams,
    ) -> Result<ConceptExtractMarkDoneOutput, ConceptToolError> {
        // C1 (SOL BLOCKER): a `Wm` corpus-metadata WRITE MUST funnel the SAME
        // authority gate every bounded read does — a bare `ArtifactRef::new` from
        // params let an artifact-A-bound spawn pass artifact B here and
        // PERMANENTLY suppress B's concept extraction (couples with the no-unmark
        // gap). `resolve_authority` makes the binding's pinned artifact+branch WIN
        // over the params: a divergent B is a typed `ArtifactOutOfScope` /
        // `BranchMismatch` refusal BEFORE any write (identity gate runs pre-storage
        // in `resolve_bounded_read`), while an UNBOUND orch call (binding None) is
        // used as-is. No `version_pin` param exists (the marker mints at the fixed
        // committed BC1 band, not at the pin, per `ConceptExtractMarkDoneParams`),
        // so `@LATEST` supplies the authority ceiling only — the resolved snapshot
        // gates the call, it never sets the marker's band.
        let bounded = self
            .resolve_authority(params.artifact_id, params.branch, "@LATEST", None)
            .await?;
        // Symmetric kind gate (the `Wm` write half): the extract-done marker's kind
        // must be in scope, raising `out-of-scope-write` rather than silently
        // marking done under a binding that denies `concept.ExtractDone`.
        self.scope()
            .check_write(hylla_concept::handlers::EXTRACT_DONE_KIND)
            // Route the `OutOfScopeWrite` tag through `Authority`→`ToolError::Scope`
            // so the SPEC-named `out-of-scope-write` survives to the wire unflattened
            // (same path `resolve_authority` uses for its typed tags).
            .map_err(|e| ConceptToolError::Authority(e.into()))?;
        let outcome =
            hylla_concept::handlers::mark_extract_done(self.storage(), &bounded.artifact_ref)
                .await?;
        Ok(ConceptExtractMarkDoneOutput {
            marker_id: outcome.marker_id.to_string(),
            newly_marked: outcome.newly_marked,
        })
    }
}

/// Resolves the [`hylla_concept::analogy::EmbedGuard`] for the embedding algo
/// from a `models.<algo>` TOML fragment — cap/margin via
/// [`hylla_config::ModelEntry::require_max_input_tokens`]/`margin_tokens`
/// (fail-loud [`hylla_config::ConfigError::MissingEmbeddingCap`], never
/// uncapped), the counter via [`hylla_llm::TokenCounter::resolve`], and the
/// canonical policy token via [`hylla_config::FallbackPolicy::as_str`] — so the
/// config authority owns every fail-loud, none deferred to a silent default.
///
/// Returns the guard AND the resolved entry's `model` string (finding S1) so the
/// caller can enforce that the embedder calls the SAME model the guard's
/// cap/tokenizer belong to — the guard, cap, tokenizer, and embedder model must
/// all derive from this one entry, never independently chosen.
///
/// `resummarize_attempt` is the caller's validated (≥ 1) 1-based attempt for this
/// pass (finding S4), stamped onto the guard so the §6.3.2.3 terminal-reject
/// boundary is reachable.
fn build_embed_guard(
    models_toml: &str,
    embed_algo_id: &str,
    run_id: &str,
    resummarize_attempt: u8,
) -> Result<(hylla_concept::analogy::EmbedGuard, String), ConceptToolError> {
    let mut cascade = hylla_config::Cascade::new();
    cascade.push(hylla_config::Layer::defaults(models_toml)?);
    let entry = hylla_config::resolve_algo_model(&cascade, embed_algo_id)?;

    let cap = entry.require_max_input_tokens(embed_algo_id)?.value;
    let margin = entry.margin_tokens();
    let tokenizer = entry
        .tokenizer
        .as_ref()
        .ok_or_else(|| ConceptToolError::MissingTokenizer {
            algo_id: embed_algo_id.to_owned(),
        })?;
    let counter = hylla_llm::TokenCounter::resolve(&tokenizer.value)?;
    let policy =
        entry
            .fallback_policy
            .as_ref()
            .ok_or_else(|| ConceptToolError::MissingFallbackPolicy {
                algo_id: embed_algo_id.to_owned(),
            })?;

    Ok((
        hylla_concept::analogy::EmbedGuard {
            config: hylla_llm::GuardConfig {
                // u64→usize is lossless on Hylla's 64-bit targets; the cap is a
                // configured positive integer, never an unbounded value.
                max_input_tokens: cap as usize,
                margin: margin as usize,
            },
            counter,
            // Canonical token (`FallbackPolicy::as_str()`), so it round-trips into
            // the phase matrix and the reported event verbatim.
            fallback_policy: policy.value.as_str().into(),
            run_id: run_id.into(),
            resummarize_attempt,
        },
        // The entry's declared model — the single source the embedder must match.
        entry.model.value.clone(),
    ))
}

/// Projects a [`hylla_llm::FallbackEvent`] into its wire DTO — splitting the
/// typed [`hylla_llm::FallbackAction`] into an `outcome` token + optional
/// resummarize attempt so the JSON stays flat and schema-stable.
fn fallback_event_dto(ev: &hylla_llm::FallbackEvent) -> FallbackEventDto {
    let field = match ev.field {
        hylla_llm::FallbackField::Content => "content",
        hylla_llm::FallbackField::Summary => "summary",
    };
    let (outcome, resummarize_attempt) = match ev.outcome {
        hylla_llm::FallbackAction::Resummarize { attempt } => ("resummarize", Some(attempt)),
        hylla_llm::FallbackAction::Split => ("split", None),
        hylla_llm::FallbackAction::Reject => ("reject", None),
    };
    FallbackEventDto {
        node: ev.node.clone(),
        field: field.to_owned(),
        model: ev.model.clone(),
        tokens: ev.tokens,
        cap: ev.cap as u64,
        policy: ev.policy.clone(),
        outcome: outcome.to_owned(),
        resummarize_attempt,
        run_id: ev.run_id.clone(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_model::{
        ArtifactRef, ChangeSet, Enrichment, EnrichmentStatus, Node, NodeCore, NodeIdBuilder, Scope,
        Snapshot, SnapshotWindow,
    };
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ScopeBinding;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/mcp-concepts-fixture", "main").unwrap()
    }

    async fn server() -> HyllaServer {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
    }

    /// One artifact-scoped node at committed band 1, optionally already enriched.
    fn seed_node(artifact: &ArtifactRef, segment: &str, enriched: bool) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: "code.Function".into(),
                name: segment.into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
            enrichment: enriched.then(|| Enrichment {
                algo_provenance: "summarize@0.1.0".into(),
                algo_version: "v1".into(),
                review_due: false,
                last_reviewed_at: None,
                review_pass: 1,
                status: EnrichmentStatus::Enriched,
                summary: "a grounded summary".to_string(),
            }),
        }
    }

    /// An unrestricted server over a store seeded (in the artifact scope) with
    /// `nodes`.
    async fn server_seeded(artifact: &ArtifactRef, nodes: Vec<Node>) -> HyllaServer {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(artifact.clone()),
                evict_file_paths: Vec::new(),
                nodes,
                edges: Vec::new(),
            })
            .await
            .expect("apply fixture");
        HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
    }

    fn extract_ready_params(artifact: &ArtifactRef, pin: &str) -> ConceptExtractReadyParams {
        ConceptExtractReadyParams {
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            version_pin: pin.into(),
            version_range: None,
        }
    }

    fn mark_done_params(artifact: &ArtifactRef) -> ConceptExtractMarkDoneParams {
        ConceptExtractMarkDoneParams {
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
        }
    }

    #[tokio::test]
    async fn hylla_concept_extract_ready_reports_ready_then_mark_done_flips_it() {
        let artifact = artifact();
        let server = server_seeded(&artifact, vec![seed_node(&artifact, "f.rs", true)]).await;

        let before = server
            .run_concept_extract_ready(extract_ready_params(&artifact, "@LATEST"))
            .await
            .expect("extract_ready");
        assert_eq!(before.summary_frontier_remaining, 0);
        assert!(!before.already_marked);
        assert!(
            before.ready,
            "a fully-summarized, unmarked artifact is ready"
        );

        let marked = server
            .run_concept_extract_mark_done(mark_done_params(&artifact))
            .await
            .expect("mark_done");
        assert!(marked.newly_marked);
        assert!(
            marked
                .marker_id
                .starts_with("__corpus__@concepts/__extract_done__/")
        );

        let after = server
            .run_concept_extract_ready(extract_ready_params(&artifact, "@LATEST"))
            .await
            .expect("extract_ready");
        assert!(after.already_marked);
        assert!(!after.ready, "a marked artifact is no longer extract-ready");
        assert_eq!(
            after.summary_frontier_remaining, 0,
            "the corpus marker must not pollute the artifact enrichment frontier"
        );

        let remark = server
            .run_concept_extract_mark_done(mark_done_params(&artifact))
            .await
            .expect("re-mark");
        assert!(!remark.newly_marked, "a re-mark is idempotent");
    }

    #[tokio::test]
    async fn mark_done_refuses_a_divergent_artifact_under_a_bound_spawn_and_writes_nothing() {
        use hylla_storage::StorageError;

        use crate::authority::{AuthorityBinding, VersionPin};
        // C1 (SOL BLOCKER): an artifact-A-bound spawn passing artifact B in params
        // MUST be a typed authority refusal BEFORE any write — otherwise it could
        // permanently suppress B's concept extraction. The identity gate runs
        // pre-storage in `resolve_bounded_read`, so no seeding of B is needed.
        let artifact_a = ArtifactRef::new("github.com/hylla-io/bound-artifact-a", "main").unwrap();
        let artifact_b = artifact(); // the divergent target
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let binding = AuthorityBinding {
            artifact: artifact_a.clone(),
            version_pin: VersionPin::Latest,
            version_range: None,
            identity: None,
        };
        let server = HyllaServer::new(
            ScopeBinding::unrestricted().with_authority(Some(binding)),
            Arc::new(storage),
        );

        let err = server
            .run_concept_extract_mark_done(mark_done_params(&artifact_b))
            .await
            .expect_err("a bound spawn must not mark a divergent artifact done");
        assert!(
            matches!(
                err,
                ConceptToolError::Authority(super::super::search::ToolError::Scope(
                    crate::McpError::ArtifactOutOfScope { .. }
                ))
            ),
            "got {err:?}"
        );

        // Zero write: B's extract-done marker must not exist.
        let marker_id = hylla_concept::handlers::extract_done_marker_id(&artifact_b);
        let got = server.storage().get_node(&Scope::Corpus, &marker_id).await;
        assert!(
            matches!(got, Err(StorageError::NodeNotFound { .. })),
            "no marker may be written on a refused bound call, got {got:?}"
        );
    }

    #[tokio::test]
    async fn mark_done_refuses_a_divergent_branch_under_a_bound_spawn_and_writes_nothing() {
        use hylla_storage::StorageError;

        use crate::authority::{AuthorityBinding, VersionPin};
        // Parameterizes the divergence axis of the C1 gate: same `artifact_id`,
        // DIFFERENT branch under a bound spawn is a typed `BranchMismatch` refusal
        // (branch is an identity key) BEFORE any write.
        let artifact_main = artifact(); // ...mcp-concepts-fixture @ main
        let artifact_dev =
            ArtifactRef::new("github.com/hylla-io/mcp-concepts-fixture", "dev").unwrap();
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let binding = AuthorityBinding {
            artifact: artifact_main.clone(),
            version_pin: VersionPin::Latest,
            version_range: None,
            identity: None,
        };
        let server = HyllaServer::new(
            ScopeBinding::unrestricted().with_authority(Some(binding)),
            Arc::new(storage),
        );

        let err = server
            .run_concept_extract_mark_done(mark_done_params(&artifact_dev))
            .await
            .expect_err("a main-bound spawn must not mark a dev-branch artifact done");
        assert!(
            matches!(
                err,
                ConceptToolError::Authority(super::super::search::ToolError::Scope(
                    crate::McpError::BranchMismatch { .. }
                ))
            ),
            "got {err:?}"
        );

        let marker_id = hylla_concept::handlers::extract_done_marker_id(&artifact_dev);
        let got = server.storage().get_node(&Scope::Corpus, &marker_id).await;
        assert!(
            matches!(got, Err(StorageError::NodeNotFound { .. })),
            "no marker may be written on a branch-refused bound call, got {got:?}"
        );
    }

    #[tokio::test]
    async fn mark_done_refuses_when_the_binding_denies_the_extract_done_kind() {
        use hylla_storage::StorageError;
        // The `Wm` write half (symmetric kind gate): a binding that denies
        // `concept.ExtractDone` raises `out-of-scope-write`, never silently marking
        // done. Authority is UNBOUND (identity gate passes), isolating the KIND gate
        // as the sole refusal.
        let artifact = artifact();
        let mut binding = ScopeBinding::unrestricted();
        binding.kinds_deny = std::collections::HashSet::from([String::from(
            hylla_concept::handlers::EXTRACT_DONE_KIND,
        )]);
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let server = HyllaServer::new(binding, Arc::new(storage));

        let err = server
            .run_concept_extract_mark_done(mark_done_params(&artifact))
            .await
            .expect_err("a kinds_deny of the marker kind must refuse the write");
        assert!(
            matches!(
                err,
                ConceptToolError::Authority(super::super::search::ToolError::Scope(
                    crate::McpError::OutOfScopeWrite { .. }
                ))
            ),
            "got {err:?}"
        );

        let marker_id = hylla_concept::handlers::extract_done_marker_id(&artifact);
        let got = server.storage().get_node(&Scope::Corpus, &marker_id).await;
        assert!(
            matches!(got, Err(StorageError::NodeNotFound { .. })),
            "no marker may be written on a kind-refused call, got {got:?}"
        );
    }

    #[tokio::test]
    async fn submit_concepts_refuses_a_divergent_artifact_under_a_bound_spawn_and_writes_nothing() {
        use futures::StreamExt;
        use hylla_model::NodeQuery;

        use crate::authority::{AuthorityBinding, VersionPin};
        // C1-class (SOL): an artifact-A-bound spawn passing artifact B in params MUST
        // be a typed authority refusal BEFORE any write — otherwise it mints corpus
        // `concept.Concept` nodes + B-scoped `expresses` edges under A's binding. The
        // identity gate runs pre-storage in `resolve_bounded_read`, so B needs no
        // seeding.
        let artifact_a = ArtifactRef::new("github.com/hylla-io/bound-artifact-a", "main").unwrap();
        let artifact_b = artifact(); // the divergent target
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let binding = AuthorityBinding {
            artifact: artifact_a.clone(),
            version_pin: VersionPin::Latest,
            version_range: None,
            identity: None,
        };
        let server = HyllaServer::new(
            ScopeBinding::unrestricted().with_authority(Some(binding)),
            Arc::new(storage),
        );

        let expressing_node = NodeIdBuilder::new(&artifact_b)
            .segment("bsearch.rs")
            .build();
        let err = server
            .run_submit_concepts(SubmitConceptsParams {
                artifact_id: artifact_b.artifact_id.to_string(),
                branch: artifact_b.branch.to_string(),
                edge_version: 1,
                concepts: vec![ConceptRequestParam {
                    name: "Binary Search".into(),
                    summary: "A search algorithm over sorted collections.".into(),
                    domain: "rust-source".into(),
                    node_ids: vec![expressing_node.to_string()],
                }],
            })
            .await
            .expect_err("a bound spawn must not submit concepts for a divergent artifact");
        assert!(
            matches!(
                err,
                ConceptToolError::Authority(super::super::search::ToolError::Scope(
                    crate::McpError::ArtifactOutOfScope { .. }
                ))
            ),
            "got {err:?}"
        );

        // ZERO write: no corpus concept node may have been minted.
        let mut nodes = server.storage().nodes(NodeQuery {
            scope: Some(Scope::Corpus),
            ..Default::default()
        });
        while let Some(node) = nodes.next().await {
            let node = node.expect("node read");
            assert_ne!(
                node.core.kind.as_str(),
                "concept.Concept",
                "no concept node may be minted on a refused bound call"
            );
        }
    }

    #[tokio::test]
    async fn hylla_concept_extract_ready_is_false_while_a_node_is_unsummarized() {
        let artifact = artifact();
        let server = server_seeded(&artifact, vec![seed_node(&artifact, "f.rs", false)]).await;

        let out = server
            .run_concept_extract_ready(extract_ready_params(&artifact, "@LATEST"))
            .await
            .expect("extract_ready");
        assert!(out.summary_frontier_remaining > 0);
        assert!(!out.ready, "an unsummarized artifact is not extract-ready");
    }

    #[tokio::test]
    async fn hylla_concept_extract_ready_empty_pin_is_authority_missing_pre_storage() {
        let artifact = artifact();
        let server = server_seeded(&artifact, vec![seed_node(&artifact, "f.rs", true)]).await;
        let err = server
            .run_concept_extract_ready(extract_ready_params(&artifact, ""))
            .await
            .expect_err("empty version_pin is authority-missing");
        assert!(matches!(
            err,
            ConceptToolError::Authority(super::super::search::ToolError::Scope(
                crate::McpError::AuthorityMissing { .. }
            ))
        ));
    }

    #[tokio::test]
    async fn hylla_submit_concepts_mints_a_new_concept_and_writes_expresses_edges() {
        let artifact = artifact();
        let server = server().await;
        let expressing_node = NodeIdBuilder::new(&artifact).segment("bsearch.rs").build();

        let out = server
            .run_submit_concepts(SubmitConceptsParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                edge_version: 1,
                concepts: vec![ConceptRequestParam {
                    name: "Binary Search".into(),
                    summary: "A search algorithm over sorted collections.".into(),
                    domain: "rust-source".into(),
                    node_ids: vec![expressing_node.to_string()],
                }],
            })
            .await
            .expect("submit_concepts");

        assert_eq!(out.outcomes.len(), 1);
        assert_eq!(out.outcomes[0].slug, "binary-search");
        assert!(out.outcomes[0].created);
        assert_eq!(out.outcomes[0].expresses_written, 1);
    }

    #[tokio::test]
    async fn hylla_submit_concepts_writes_expresses_edges_at_a_committed_band() {
        // BC1 acceptance: `edge_version = 1` derives `committed(1)` (= SCALE),
        // so every stored `expresses` edge sits on a committed band boundary
        // (`value() % SCALE == 0`), NOT a raw band-0 value a GDD edit /
        // reconcile sweep would destroy as working residue (DL-18/DL-25).
        use futures::StreamExt;
        use hylla_model::{EdgeQuery, Scope, Snapshot};

        let artifact = artifact();
        let server = server().await;
        let expressing_node = NodeIdBuilder::new(&artifact).segment("bsearch.rs").build();

        server
            .run_submit_concepts(SubmitConceptsParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                edge_version: 1,
                concepts: vec![ConceptRequestParam {
                    name: "Binary Search".into(),
                    summary: "A search algorithm over sorted collections.".into(),
                    domain: "rust-source".into(),
                    node_ids: vec![expressing_node.to_string()],
                }],
            })
            .await
            .expect("submit_concepts");

        let mut edges = server.storage().edges(EdgeQuery {
            scope: Some(Scope::Artifact(artifact.clone())),
            kinds: Vec::new(),
            from: None,
            to: None,
            snapshot: None,
        });
        let mut seen = 0u64;
        while let Some(edge) = edges.next().await {
            let edge = edge.expect("edge read");
            let start = edge.version.version_start;
            assert_eq!(
                start.seq(),
                0,
                "expresses edge must land committed-band, got {start:?}"
            );
            assert_eq!(start, Snapshot::committed(1).unwrap());
            seen += 1;
        }
        assert_eq!(seen, 1, "exactly one expresses edge expected");
    }

    #[tokio::test]
    async fn hylla_submit_concepts_rejects_a_negative_edge_version_as_a_typed_snapshot_error() {
        // Fail-loud: a negative band cannot encode a committed snapshot; the
        // tool surfaces `SnapshotDerive`, never a coerced/silent value.
        let artifact = artifact();
        let server = server().await;
        let node = NodeIdBuilder::new(&artifact).segment("x.rs").build();

        let err = server
            .run_submit_concepts(SubmitConceptsParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                edge_version: -1,
                concepts: vec![ConceptRequestParam {
                    name: "Binary Search".into(),
                    summary: "A search algorithm over sorted collections.".into(),
                    domain: "rust-source".into(),
                    node_ids: vec![node.to_string()],
                }],
            })
            .await
            .expect_err("negative edge_version must be rejected");
        assert!(matches!(err, ConceptToolError::SnapshotDerive(_)));
    }

    #[tokio::test]
    async fn submit_concepts_bound_spawn_gates_the_edge_version_against_its_ceiling() {
        use crate::authority::{AuthorityBinding, VersionPin};
        // DL-92 (§1.1.30 — lagom bounds gate WRITES too): `edge_version` is a
        // caller-chosen band independent of the pin. A spawn bound at `Snapshot(N)`
        // may mint at band N but NOT N+1 — the shared write-band ceiling gate refuses
        // a band past the pin, so it cannot stamp committed graph state above its
        // ceiling. Seed one committed band-1 node so `@LATEST` resolves the authority
        // ceiling to `committed(1)`, then bind the spawn to that same pin.
        let artifact = artifact();
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(artifact.clone()),
                evict_file_paths: Vec::new(),
                nodes: vec![seed_node(&artifact, "f.rs", false)],
                edges: Vec::new(),
            })
            .await
            .expect("seed head");
        let binding = AuthorityBinding {
            artifact: artifact.clone(),
            version_pin: VersionPin::Snapshot(Snapshot::committed(1).unwrap()),
            version_range: None,
            identity: None,
        };
        let server = HyllaServer::new(
            ScopeBinding::unrestricted().with_authority(Some(binding)),
            Arc::new(storage),
        );
        let node_id = NodeIdBuilder::new(&artifact).segment("bsearch.rs").build();
        let req = |edge_version: i64| SubmitConceptsParams {
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            edge_version,
            concepts: vec![ConceptRequestParam {
                name: "Binary Search".into(),
                summary: "A search algorithm over sorted collections.".into(),
                domain: "rust-source".into(),
                node_ids: vec![node_id.to_string()],
            }],
        };

        // band == ceiling → passes and mints.
        let ok = server
            .run_submit_concepts(req(1))
            .await
            .expect("a bound submit at the pinned ceiling passes");
        assert!(ok.outcomes[0].created);

        // band == ceiling + 1 → typed refusal (naming both numbers), no mint.
        let err = server
            .run_submit_concepts(req(2))
            .await
            .expect_err("a bound submit past the pinned ceiling must be refused");
        assert!(
            matches!(
                err,
                ConceptToolError::Authority(super::super::search::ToolError::Scope(
                    crate::McpError::SnapshotBoundExceeded { .. }
                ))
            ),
            "got {err:?}"
        );
    }

    #[tokio::test]
    async fn submit_concepts_unbound_serve_allows_any_edge_version_band() {
        // DL-92 unbound = unchanged: with no binding, an orch call chooses its own
        // band — a high `edge_version` far above HEAD still mints (the write-band
        // ceiling gate only bites a lagom-bound spawn).
        let artifact = artifact();
        let server = server().await;
        let node_id = NodeIdBuilder::new(&artifact).segment("bsearch.rs").build();

        let out = server
            .run_submit_concepts(SubmitConceptsParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                edge_version: 5,
                concepts: vec![ConceptRequestParam {
                    name: "Binary Search".into(),
                    summary: "A search algorithm over sorted collections.".into(),
                    domain: "rust-source".into(),
                    node_ids: vec![node_id.to_string()],
                }],
            })
            .await
            .expect("an unbound serve mints at any band");
        assert!(out.outcomes[0].created);
    }

    #[tokio::test]
    async fn hylla_submit_concepts_converges_a_second_submission_onto_the_same_slug() {
        let artifact = artifact();
        let server = server().await;
        let node_a = NodeIdBuilder::new(&artifact).segment("a.rs").build();
        let node_b = NodeIdBuilder::new(&artifact).segment("b.rs").build();

        let request = |name: &str, node_id: String| SubmitConceptsParams {
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            edge_version: 1,
            concepts: vec![ConceptRequestParam {
                name: name.into(),
                summary: "A search algorithm over sorted collections.".into(),
                domain: "rust-source".into(),
                node_ids: vec![node_id],
            }],
        };

        let first = server
            .run_submit_concepts(request("Binary Search", node_a.to_string()))
            .await
            .expect("first submit");
        assert!(first.outcomes[0].created);

        let second = server
            .run_submit_concepts(request("binary search", node_b.to_string()))
            .await
            .expect("second submit");
        assert!(
            !second.outcomes[0].created,
            "a casing-only variant must converge onto the same physical node"
        );
        assert_eq!(second.outcomes[0].slug, first.outcomes[0].slug);
    }

    #[tokio::test]
    async fn hylla_link_corpus_rejects_a_zero_budget() {
        let server = server().await;
        let err = server
            .run_link_corpus(LinkCorpusParams {
                concepts: Vec::new(),
                embed_base_url: "http://127.0.0.1:0".into(),
                embed_model: "embed-model".into(),
                judge_base_url: "http://127.0.0.1:0".into(),
                judge_model: "judge-model".into(),
                thresholds_toml: String::new(),
                budget: 0,
                models_toml: String::new(),
                embed_algo_id: "embed-model".into(),
                run_id: "run-x".into(),
                resummarize_attempt: 1,
            })
            .await
            .expect_err("budget=0 must be rejected");
        assert!(matches!(
            err,
            ConceptToolError::ZeroBound { field: "budget" }
        ));
    }

    /// A well-formed embedding `models.<algo>` fragment with every guard field.
    fn embed_models_toml() -> String {
        "[models.embed-model]\nmodel = \"text-embedding-3-small\"\n\
         max_input_tokens = 8192\ntokenizer = \"cl100k_base\"\nfallback_policy = \"reject\"\n"
            .to_owned()
    }

    #[tokio::test]
    async fn hylla_link_corpus_fails_loud_when_the_embedding_algo_has_no_cap() {
        // EM1WB acceptance (e): a `models.<algo>` with no `max_input_tokens` is
        // NEVER read as uncapped — the guard resolution surfaces the config
        // authority's typed `MissingEmbeddingCap` BEFORE any network call.
        let server = server().await;
        let err = server
            .run_link_corpus(LinkCorpusParams {
                concepts: Vec::new(),
                embed_base_url: "http://127.0.0.1:0".into(),
                embed_model: "embed-model".into(),
                judge_base_url: "http://127.0.0.1:0".into(),
                judge_model: "judge-model".into(),
                thresholds_toml: String::new(),
                budget: 10,
                models_toml: "[models.embed-model]\nmodel = \"m\"\ntokenizer = \"cl100k_base\"\n"
                    .into(),
                embed_algo_id: "embed-model".into(),
                run_id: "run-x".into(),
                resummarize_attempt: 1,
            })
            .await
            .expect_err("a missing embedding cap must fail loud, never uncapped");
        assert!(matches!(
            err,
            ConceptToolError::Config(hylla_config::ConfigError::MissingEmbeddingCap { algo_id })
                if algo_id == "embed-model"
        ));
    }

    #[tokio::test]
    async fn hylla_link_corpus_fails_loud_when_the_embedding_algo_has_no_tokenizer() {
        // The pre-flight guard needs a tokenizer to count input tokens; absence
        // is a loud typed error, never a silent default counter.
        let server = server().await;
        let err = server
            .run_link_corpus(LinkCorpusParams {
                concepts: Vec::new(),
                embed_base_url: "http://127.0.0.1:0".into(),
                embed_model: "embed-model".into(),
                judge_base_url: "http://127.0.0.1:0".into(),
                judge_model: "judge-model".into(),
                thresholds_toml: String::new(),
                budget: 10,
                models_toml:
                    "[models.embed-model]\nmodel = \"m\"\nmax_input_tokens = 8192\nfallback_policy = \"reject\"\n"
                        .into(),
                embed_algo_id: "embed-model".into(),
                run_id: "run-x".into(),
                resummarize_attempt: 1,
            })
            .await
            .expect_err("a missing tokenizer must fail loud");
        assert!(matches!(
            err,
            ConceptToolError::MissingTokenizer { algo_id } if algo_id == "embed-model"
        ));
    }

    #[tokio::test]
    async fn hylla_link_corpus_surfaces_a_missing_threshold_entry_as_a_typed_config_error() {
        let server = server().await;
        let err = server
            .run_link_corpus(LinkCorpusParams {
                concepts: vec![
                    ConceptCardParam {
                        slug: "a".into(),
                        summary: "summary a".into(),
                        domain: "domain-a".into(),
                    },
                    ConceptCardParam {
                        slug: "b".into(),
                        summary: "summary b".into(),
                        domain: "domain-b".into(),
                    },
                ],
                embed_base_url: "http://127.0.0.1:0".into(),
                // Must match the resolved entry's `model` (S1 single-source
                // invariant), so the divergence check passes and the MISSING
                // THRESHOLD is the surfaced fault rather than an EmbedModelMismatch.
                embed_model: "text-embedding-3-small".into(),
                judge_base_url: "http://127.0.0.1:0".into(),
                judge_model: "judge-model".into(),
                // No threshold entries at all: the embed-model lookup fails
                // loudly before any network call is attempted. The guard config
                // is well-formed so resolution passes and the missing threshold
                // is the surfaced fault.
                thresholds_toml: String::new(),
                budget: 10,
                models_toml: embed_models_toml(),
                embed_algo_id: "embed-model".into(),
                run_id: "run-x".into(),
                resummarize_attempt: 1,
            })
            .await
            .expect_err("a missing threshold entry must be a typed error");
        assert!(matches!(err, ConceptToolError::Link(_)));
    }

    #[tokio::test]
    async fn hylla_link_corpus_fails_loud_when_embed_model_diverges_from_the_guard_entry() {
        // Finding S1: `embed_model` (the model the embedder + threshold key name)
        // must equal the `model` the resolved `models.<embed_algo_id>` entry
        // declares — otherwise the guard would enforce entry-A's cap/tokenizer on
        // embed_model-B's input. A divergence is a loud typed error BEFORE any
        // network call, never a silent cross-model cap.
        let server = server().await;
        let err = server
            .run_link_corpus(LinkCorpusParams {
                concepts: Vec::new(),
                embed_base_url: "http://127.0.0.1:0".into(),
                // Entry declares `text-embedding-3-small`; caller names another.
                embed_model: "some-other-model".into(),
                judge_base_url: "http://127.0.0.1:0".into(),
                judge_model: "judge-model".into(),
                thresholds_toml: String::new(),
                budget: 10,
                models_toml: embed_models_toml(),
                embed_algo_id: "embed-model".into(),
                run_id: "run-x".into(),
                resummarize_attempt: 1,
            })
            .await
            .expect_err("a divergent embed_model must fail loud");
        assert!(
            matches!(
                &err,
                ConceptToolError::EmbedModelMismatch {
                    embed_model,
                    embed_algo_id,
                    entry_model,
                } if embed_model == "some-other-model"
                    && embed_algo_id == "embed-model"
                    && entry_model == "text-embedding-3-small"
            ),
            "got {err:?}"
        );
    }

    #[tokio::test]
    async fn hylla_link_corpus_rejects_a_zero_resummarize_attempt() {
        // Finding S4/S5 at the wire seam: a 0 attempt is out of the 1-based
        // domain and fails loud, never coerced.
        let server = server().await;
        let err = server
            .run_link_corpus(LinkCorpusParams {
                concepts: Vec::new(),
                embed_base_url: "http://127.0.0.1:0".into(),
                embed_model: "text-embedding-3-small".into(),
                judge_base_url: "http://127.0.0.1:0".into(),
                judge_model: "judge-model".into(),
                thresholds_toml: String::new(),
                budget: 10,
                models_toml: embed_models_toml(),
                embed_algo_id: "embed-model".into(),
                run_id: "run-x".into(),
                resummarize_attempt: 0,
            })
            .await
            .expect_err("a zero resummarize_attempt must be rejected");
        assert!(matches!(
            err,
            ConceptToolError::ZeroBound {
                field: "resummarize_attempt"
            }
        ));
    }

    #[tokio::test]
    async fn hylla_link_corpus_populates_and_projects_over_cap_fallback_events() {
        // Finding Q1: the SUCCESS path must carry every over-cap concept into
        // `LinkCorpusOutput.fallback_events`, projected through `FallbackEventDto`
        // with the real token count + resolved action. Real in-memory libsql
        // backs the server; `max_input_tokens=1, margin=1` = effective cap 0, so
        // EVERY concept is over-cap pre-flight — the embedder (dead port) is never
        // called, and the judge (no surviving pairs) is never called, yet the run
        // succeeds and REPORTS all three fallbacks (§6.3.2, §1.1.22).
        let server = server().await;
        let out = server
            .run_link_corpus(LinkCorpusParams {
                concepts: vec![
                    ConceptCardParam {
                        slug: "binary-search".into(),
                        summary: "a search over sorted collections".into(),
                        domain: "rust-source".into(),
                    },
                    ConceptCardParam {
                        slug: "bisection".into(),
                        summary: "a root-finding interval halving".into(),
                        domain: "paper-pdf".into(),
                    },
                ],
                embed_base_url: "http://127.0.0.1:0".into(),
                embed_model: "text-embedding-3-small".into(),
                judge_base_url: "http://127.0.0.1:0".into(),
                judge_model: "judge-model".into(),
                // A threshold entry for the embedder model so per-model lookup
                // succeeds even though ranking sees an empty (all-over-cap) batch.
                thresholds_toml: "[\"text-embedding-3-small\"]\nembed = 0.5\njudge = 0.5\n\
                     [\"judge-model\"]\nembed = 0.5\njudge = 0.5\n"
                    .into(),
                budget: 10,
                // cap 1, margin 1 → effective cap 0: every summary is over-cap.
                models_toml: "[models.embed-model]\nmodel = \"text-embedding-3-small\"\n\
                     max_input_tokens = 1\nmargin = 1\ntokenizer = \"cl100k_base\"\n\
                     fallback_policy = \"resummarize\"\n"
                    .into(),
                embed_algo_id: "embed-model".into(),
                run_id: "run-q1".into(),
                resummarize_attempt: 1,
            })
            .await
            .expect("all-over-cap run succeeds and reports fallbacks");

        // No pairs survived, so nothing accepted/rejected/demoted, but every
        // over-cap concept is REPORTED and DTO-projected.
        assert_eq!(out.accepted, 0);
        assert_eq!(out.rejected, 0);
        assert_eq!(out.demoted, 0);
        assert_eq!(out.fallback_events.len(), 2);
        for ev in &out.fallback_events {
            assert_eq!(ev.field, "summary");
            assert_eq!(ev.model, "text-embedding-3-small");
            assert_eq!(ev.cap, 0);
            assert_eq!(ev.policy, "resummarize");
            assert_eq!(ev.outcome, "resummarize");
            assert_eq!(ev.resummarize_attempt, Some(1));
            assert_eq!(ev.run_id, "run-q1");
            // Real pre-flight count carried verbatim (S6 u64), never fabricated.
            assert!(ev.tokens.is_some_and(|t| t > 0));
        }
        let nodes: Vec<&str> = out
            .fallback_events
            .iter()
            .map(|e| e.node.as_str())
            .collect();
        assert!(nodes.contains(&"binary-search") && nodes.contains(&"bisection"));
    }
}
