//! `hylla_submit_concepts` / `hylla_link_corpus` +
//! `hylla_concept_extract_{ready,mark_done}` — the storage-backed halves of
//! the cross-domain concept-group killer feature (SPEC §1.1.18/§1.1.21,
//! §4.10, §7).
//!
//! `hylla_submit_concepts` is a thin wrapper over
//! [`hylla_concept::handlers::submit_selected_concepts`] — that function's
//! signature already takes `&dyn hylla_storage::Storage` directly, so this
//! tool does only wire-shape translation, no adapter glue.
//!
//! `hylla_link_corpus` wraps [`hylla_concept::handlers::link_corpus`], which
//! needs a live [`hylla_llm::Embedder`]/[`hylla_llm::AnalogyJudge`] pair and
//! a [`hylla_config::ThresholdTable`]. The caller names which declared
//! `models.<algo>` and `providers.<id>` rows to use, by id; the models, the
//! providers and the per-model thresholds themselves are read from the
//! user's `settings.db` rows on every call (DL-631 item 5), so what the user
//! set in Settings is what runs and an agent cannot substitute its own. A row
//! the call needs and the user never set is refused by name, never defaulted
//! (SPEC §1.1.25).
use std::num::NonZeroUsize;

use hylla_chat_client::{DeclaredClientError, declared_client};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::publication_position::PublicationPosition;
use crate::HyllaServer;

/// Every tool method in this module ultimately fails with one of these — see
/// `tools::enrich::EnrichToolError`'s doc for why this is a local type
/// rather than a shared one.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ConceptToolError {
    /// The caller's explicit corpus operation clocks are invalid.
    #[error(transparent)]
    CorpusPosition(#[from] hylla_model::TemporalError),
    /// A storage read/write failed.
    #[error(transparent)]
    Storage(#[from] hylla_storage::StorageError),
    /// `hylla_submit_concepts`'s selected-sense handler failed.
    #[error(transparent)]
    Submit(#[from] hylla_concept::handlers::SubmitConceptsError),
    /// `hylla_link_corpus`'s handler failed (prefilter, judge, or storage).
    #[error(transparent)]
    Link(#[from] hylla_concept::handlers::LinkCorpusError),
    /// The E6 extract-phase gate/marker handler failed (a marker read/write or
    /// a summary-frontier computation error).
    #[error(transparent)]
    ExtractReady(#[from] hylla_concept::handlers::ExtractReadyError),
    /// No unit-rule declaration is wired, so the summary frontier the extract
    /// gate reads cannot be computed.
    #[error(transparent)]
    EligibilityNotConfigured(#[from] crate::EligibilityNotConfigured),
    /// Authority resolution (`resolve_authority`) rejected
    /// `hylla_concept_extract_ready`'s artifact/branch/pin tuple — carries the
    /// shared [`super::search::ToolError`] so the typed [`crate::McpError`] tag
    /// (`authority-missing`/`artifact-out-of-scope`/`branch-mismatch`/…)
    /// survives to the wire unflattened.
    #[error(transparent)]
    Authority(#[from] super::search::ToolError),
    /// The declared model or provider rows failed to resolve, or the
    /// embedding algo has no `max_input_tokens` cap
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
    /// A declared prompt body was asked for on a server with no `settings.db`
    /// wired. Fail loud: Hylla ships no compiled body to fall back to (§1
    /// HARDCODES-NOTHING), so there is nothing to render.
    #[error(
        "no settings.db is wired, so the declared prompt \
         ({group:?}, {node_type:?}, {action:?}) cannot be resolved"
    )]
    DeclaredPromptStoreNotConfigured {
        /// Group half of the key that could not be read.
        group: String,
        /// Node type half of the key that could not be read.
        node_type: String,
        /// Action half of the key that could not be read.
        action: String,
    },
    /// A declared prompt group is not a usable group name.
    #[error("prompt group {group:?} is not a usable name: {source}")]
    DeclaredPromptGroup {
        /// The rejected group.
        group: String,
        /// Why it was refused.
        source: hylla_settings::ProfileNameError,
    },
    /// Reading a declared prompt row failed — including the fail-loud
    /// `PromptNotFound`, which names the group, node type and action that
    /// missed. Never substituted from another key (SPEC `INV-101`).
    #[error(transparent)]
    Settings(#[from] hylla_settings::SettingsError),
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
    /// An exact selection carried a malformed or out-of-namespace sense id.
    #[error("invalid exact concept sense selection: {0}")]
    InvalidExactSelection(hylla_concept::ConceptSenseIdError),
    /// A new selection carried a string that was not a UUID.
    #[error("invalid concept sense mint key `{mint_key}`: {source}")]
    InvalidMintKeyUuid {
        /// The rejected caller key.
        mint_key: String,
        /// UUID syntax failure.
        source: uuid::Error,
    },
    /// A new selection carried a UUID outside the accepted RFC4122 UUIDv4
    /// domain.
    #[error("invalid concept sense mint key: {0}")]
    InvalidMintKey(hylla_concept::ConceptSenseIdError),
    /// A submitted source id is not structurally rooted beneath the resolved
    /// artifact identity.
    #[error("source node {node_id} is outside resolved artifact {artifact}")]
    SourceOutsideArtifact {
        /// Rejected source id.
        node_id: hylla_model::NodeId,
        /// Authoritative resolved artifact.
        artifact: hylla_model::ArtifactRef,
    },
    /// A caller-supplied bound (`edge_version`, `resummarize_attempt`)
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
    /// `judge_model` (the model the judge actually calls + the per-model
    /// threshold key) diverged from the `model` the resolved
    /// `models.<judge_algo_id>` entry declares. That entry supplies the
    /// `reasoning_effort` spent on the call, so a divergent `judge_model` would
    /// spend model-A's declared tier on model-B — the same cross-model mismatch
    /// [`ConceptToolError::EmbedModelMismatch`] refuses on the embedding half.
    #[error(
        "`judge_model` (`{judge_model}`) diverges from the model declared by \
         `models.{judge_algo_id}` (`{entry_model}`): the judge's reasoning_effort is \
         resolved from that entry, so the judge and the entry must name the same model"
    )]
    JudgeModelMismatch {
        /// The `judge_model` wire param (chat client + threshold key).
        judge_model: String,
        /// The `models.<algo>` key resolved for the judge.
        judge_algo_id: String,
        /// The `model` the resolved entry declares.
        entry_model: String,
    },
    /// A declared aggregate batch bound resolved to a value this platform cannot
    /// use as a request-shape bound. Names the KEYPATH, because the operator must
    /// edit the declaration in force — Hylla compiles no batch number to fall back
    /// to (DL-227, §1 HARDCODES-NOTHING).
    #[error("`{key}` value {value} is not a usable per-request batch bound on this platform")]
    UnusableBatchBound {
        /// Keypath that supplied the unusable value.
        key: String,
        /// The declared value.
        value: u64,
    },
    /// The prefilter/verdict queue failed.
    #[error(transparent)]
    Queue(#[from] hylla_concept::handlers::AnalogyQueueError),
    /// A refine was refused by the live registry or by storage.
    #[error(transparent)]
    Refine(#[from] hylla_concept::handlers::RefineConceptsError),
    /// A call that needs a `settings.db` row reached a server with none wired.
    #[error("{purpose} needs a settings store; none is wired to this server")]
    SettingsNotConfigured {
        /// What the store was needed for.
        purpose: &'static str,
    },
    /// A settings row the corpus linker reads is absent. Named, with how to
    /// set it, because only the user can declare it and nothing stands in.
    #[error("hylla_link_corpus needs the settings row `{row}`, and it is not set. {fix}")]
    SettingsRowMissing {
        /// The absent row's key.
        row: String,
        /// How the user sets it.
        fix: String,
    },
    /// Pairs are waiting to be scored or a verdict to be thresholded, and no
    /// analogy policy is declared. Nothing is compiled to stand in for it.
    #[error(
        "concept linking needs per-model thresholds and a pair budget, and none are set. \
         Set them in Settings > Models > Concept link thresholds, or set settings `{key}` \
         to {{\"thresholds\": {{\"<model id>\": {{\"embed\": <0 to 1>, \"judge\": <0 to 1>}}}}, \
         \"budget\": <pair budget, 1 or more>}}"
    )]
    AnalogyPolicyUndeclared {
        /// The settings key to declare.
        key: &'static str,
    },
    /// The stored analogy policy row is not a complete policy.
    #[error("settings `{key}` is not a concept analogy policy: {source}")]
    AnalogyPolicyCorrupt {
        /// The settings key read.
        key: &'static str,
        /// Why it did not parse.
        source: serde_json::Error,
    },
    /// The refine committed, and queueing the pairs that opened for the
    /// senses it took members from failed afterwards.
    #[error(
        "the refine landed, but queueing the analogy pairs of the sense it took members from \
         failed: {source}. Resubmitting that sense with an exact selection queues them"
    )]
    RefineRequeueFailed {
        /// Why the prefilter failed.
        source: Box<ConceptToolError>,
    },
    /// A verdict names a blank route or model, so there is no model to hold
    /// it to.
    #[error("a verdict must name the route and model that judged it; `{field}` is blank")]
    BlankJudgeRoute {
        /// The blank field.
        field: &'static str,
    },
    /// A concept names a node other than the one this call is pinned to.
    #[error("concept `{concept}` names node {node_id}; this call may only write on {pinned}")]
    NodeOutOfPin {
        /// The concept's name.
        concept: String,
        /// The node it named.
        node_id: hylla_model::NodeId,
        /// The node the call is pinned to.
        pinned: hylla_model::NodeId,
    },
    /// The item is not one the named feed offers now.
    #[error("`{item}` is not offered by {feed} now")]
    NotOffered {
        /// The item asked about.
        item: String,
        /// The feed that would offer it.
        feed: &'static str,
    },
    /// A string that is not an analogy pair id.
    #[error(transparent)]
    InvalidPair(hylla_concept::handlers::AnalogyPairIdError),
    /// Neither end of the pair is expressed in the bound artifact.
    #[error("analogy pair {pair} concerns no sense artifact {artifact} expresses")]
    PairOutOfScope {
        /// The pair.
        pair: String,
        /// The bound artifact.
        artifact: hylla_model::ArtifactRef,
    },
    /// A refine crosses artifacts, so only an unbound caller may run one.
    #[error(
        "`hylla_concept_refine` rewrites memberships across artifacts and is orchestrator-only"
    )]
    RefineForbidden,
    /// Resolving the artifact's prompt profile or its context failed; the
    /// enrichment tools' own classification applies unchanged.
    #[error(transparent)]
    Enrich(#[from] super::enrich::EnrichToolError),
    /// The analogy prefilter embeds every sense it compares, and this server
    /// cannot embed. Raised before any concept is written.
    #[error(transparent)]
    EmbeddingUnavailable(#[from] crate::EmbeddingUnavailable),
}

impl From<ConceptToolError> for rmcp::ErrorData {
    fn from(err: ConceptToolError) -> Self {
        use hylla_concept::analogy::AnalogyError;
        use hylla_concept::handlers::LinkCorpusError;

        match err {
            // Reuse `ToolError`'s own conversion so the scope/authority typed
            // tags reach the client exactly as `McpError` defines them
            // (`authority-missing`/`artifact-out-of-scope`/…), never flattened.
            ConceptToolError::CorpusPosition(error) => {
                caller_submit_error(error.to_string(), "invalid-corpus-position")
            }
            ConceptToolError::Authority(inner) => inner.into(),
            ConceptToolError::EmbeddingUnavailable(unavailable) => unavailable.error_data(),
            ConceptToolError::Submit(inner) => submit_error_data(inner),
            ConceptToolError::Link(inner) if link_refusal(&inner) => link_error_data(inner),
            ConceptToolError::SnapshotDerive(error) => rmcp::ErrorData::invalid_params(
                error.to_string(),
                Some(serde_json::json!({ "hylla_error": "invalid-edge-version" })),
            ),
            ConceptToolError::InvalidExactSelection(error) => rmcp::ErrorData::invalid_params(
                error.to_string(),
                Some(serde_json::json!({ "hylla_error": "invalid-concept-sense-id" })),
            ),
            ConceptToolError::InvalidMintKeyUuid { mint_key, source } => {
                rmcp::ErrorData::invalid_params(
                    format!("invalid concept sense mint key `{mint_key}`: {source}"),
                    Some(serde_json::json!({ "hylla_error": "invalid-concept-mint-key" })),
                )
            }
            ConceptToolError::InvalidMintKey(error) => rmcp::ErrorData::invalid_params(
                error.to_string(),
                Some(serde_json::json!({ "hylla_error": "invalid-concept-mint-key" })),
            ),
            ConceptToolError::SourceOutsideArtifact { node_id, artifact } => {
                rmcp::ErrorData::invalid_params(
                    format!("source node {node_id} is outside resolved artifact {artifact}"),
                    Some(serde_json::json!({ "hylla_error": "concept-source-invalid" })),
                )
            }
            // CALLER FAULT, tagged: decided entirely by the request's own bytes.
            other @ ConceptToolError::InvalidArtifactRef(_) => {
                caller_submit_error(other.to_string(), "invalid-artifact-ref")
            }
            other @ ConceptToolError::ZeroBound { .. } => {
                caller_submit_error(other.to_string(), "invalid-bound")
            }
            other @ (ConceptToolError::EmbedModelMismatch { .. }
            | ConceptToolError::JudgeModelMismatch { .. }) => {
                caller_submit_error(other.to_string(), "model-entry-mismatch")
            }
            // The model, provider and threshold declarations are the user's
            // settings rows, not the request's bytes: the agent cannot fix
            // them, so they are internal, tagged so the report names the row.
            other @ (ConceptToolError::Config(_)
            | ConceptToolError::MissingTokenizer { .. }
            | ConceptToolError::MissingFallbackPolicy { .. }
            | ConceptToolError::UnusableBatchBound { .. }) => {
                internal_tagged(other.to_string(), "invalid-declaration")
            }
            other @ ConceptToolError::SettingsRowMissing { .. } => {
                internal_tagged(other.to_string(), "settings-row-missing")
            }
            other @ (ConceptToolError::DeclaredPromptGroup { .. }
            | ConceptToolError::Settings(
                hylla_settings::SettingsError::PromptNotFound { .. },
            )) => caller_submit_error(other.to_string(), "invalid-prompt-key"),
            // Split by WHO CAN FIX IT, never by carrier: these are a declared
            // model or provider row refused on its own bytes before any request
            // leaves, so they are the user's exactly as a missing key is. Every
            // other `Llm` failure is reached only after a request was spent.
            other @ ConceptToolError::Llm(
                hylla_llm::LlmError::UnknownTokenizer { .. }
                | hylla_llm::LlmError::UnparseableResponseFormat { .. }
                | hylla_llm::LlmError::NonObjectResponseFormat { .. }
                | hylla_llm::LlmError::UnparseableRequestExtra { .. }
                | hylla_llm::LlmError::NonObjectRequestExtra { .. }
                | hylla_llm::LlmError::RequestExtraCollision { .. },
            ) => internal_tagged(other.to_string(), "invalid-declaration"),
            // Conversation state belongs to the server, not the MCP request.
            // Free-form reasons can quote argument content, so expose correlation
            // fields without replaying those reasons to the client.
            ConceptToolError::Llm(hylla_llm::LlmError::InvalidConversation { .. }) => {
                internal_tagged(
                    "invalid LLM conversation".into(),
                    "llm-invalid-conversation",
                )
            }
            ConceptToolError::Llm(hylla_llm::LlmError::DuplicateToolCallId { id, index }) => {
                rmcp::ErrorData::internal_error(
                    "LLM conversation repeated a tool call ID",
                    Some(serde_json::json!({
                        "hylla_error": "llm-duplicate-tool-call-id",
                        "id": id,
                        "index": index,
                    })),
                )
            }
            ConceptToolError::Llm(hylla_llm::LlmError::DuplicateToolResult { id }) => {
                rmcp::ErrorData::internal_error(
                    "LLM conversation repeated a tool result",
                    Some(serde_json::json!({
                        "hylla_error": "llm-duplicate-tool-result",
                        "id": id,
                    })),
                )
            }
            ConceptToolError::Llm(hylla_llm::LlmError::UnknownToolCall { id, name }) => {
                rmcp::ErrorData::internal_error(
                    "LLM provider called an undeclared tool",
                    Some(serde_json::json!({
                        "hylla_error": "llm-unknown-tool-call",
                        "id": id,
                        "name": name,
                    })),
                )
            }
            ConceptToolError::Llm(hylla_llm::LlmError::InvalidToolArguments { id, .. }) => {
                rmcp::ErrorData::internal_error(
                    "LLM tool call arguments must be one complete JSON object",
                    Some(serde_json::json!({
                        "hylla_error": "llm-invalid-tool-arguments",
                        "id": id,
                    })),
                )
            }
            ConceptToolError::Llm(hylla_llm::LlmError::EmbeddingAdmission(error)) => {
                internal_tagged(error.to_string(), "embedding-admission-refused")
            }
            other @ ConceptToolError::Llm(hylla_llm::LlmError::EmbeddingObserver { .. }) => {
                internal_tagged(other.to_string(), "embedding-observer-failed")
            }
            // The same split one carrier deeper. `link_corpus` reads both
            // per-model thresholds and the over-cap fallback policy out of the
            // user's declared rows before it touches an embedder or a judge, so a
            // miss there is the user's to fix exactly as the `Config(_)` that
            // carries it directly is.
            other @ ConceptToolError::Link(LinkCorpusError::Prefilter(
                AnalogyError::Config(_) | AnalogyError::Fallback(_),
            )) => internal_tagged(other.to_string(), "invalid-declaration"),
            // `concepts: []` with otherwise-valid params. The batch is the
            // request's own bytes and the remedy is to send cards, so the agent
            // must be told that rather than that the server broke.
            other
            @ ConceptToolError::Link(LinkCorpusError::Prefilter(AnalogyError::EmptyBatch)) => {
                caller_submit_error(other.to_string(), "empty-concept-batch")
            }
            ConceptToolError::Enrich(inner) => inner.into(),
            ConceptToolError::Queue(inner) => queue_error_data(inner),
            ConceptToolError::Refine(inner) => refine_error_data(inner),
            other @ ConceptToolError::NodeOutOfPin { .. } => {
                caller_submit_error(other.to_string(), "node-out-of-scope")
            }
            other @ (ConceptToolError::NotOffered { .. }
            | ConceptToolError::ExtractReady(
                hylla_concept::handlers::ExtractReadyError::NotAContainer { .. }
                | hylla_concept::handlers::ExtractReadyError::NotInArtifact { .. },
            )) => caller_submit_error(other.to_string(), "item-not-offered"),
            other @ ConceptToolError::InvalidPair(_) => {
                caller_submit_error(other.to_string(), "invalid-analogy-pair")
            }
            other @ ConceptToolError::PairOutOfScope { .. } => {
                caller_submit_error(other.to_string(), "analogy-pair-out-of-scope")
            }
            other @ ConceptToolError::RefineForbidden => {
                caller_submit_error(other.to_string(), "corpus-admin-forbidden")
            }
            // The operator's declarations, not the request's bytes: the agent
            // cannot fix them, so they are internal, but tagged so the report
            // names the row to fix.
            other @ ConceptToolError::AnalogyPolicyUndeclared { .. } => {
                internal_tagged(other.to_string(), "concept-analogy-policy-undeclared")
            }
            other @ ConceptToolError::AnalogyPolicyCorrupt { .. } => {
                internal_tagged(other.to_string(), "concept-analogy-policy-invalid")
            }
            other @ ConceptToolError::BlankJudgeRoute { .. } => {
                caller_submit_error(other.to_string(), "invalid-judge-route")
            }
            other @ ConceptToolError::RefineRequeueFailed { .. } => {
                internal_tagged(other.to_string(), "concept-refine-requeue-failed")
            }
            other @ ConceptToolError::SettingsNotConfigured { .. } => {
                internal_tagged(other.to_string(), "settings-not-configured")
            }
            // INTERNAL FAULT, named rather than fallen through: a store, corpus
            // or provider failure no request can fix. A fired declared timeout is
            // the one actionable signal in this set — it names the bound, so the
            // caller can widen its own declaration.
            //
            // Exhaustive with no wildcard, THROUGH the `Llm` and `Link` carriers
            // as well: a catch-all would ship a NEW caller-fault variant untagged,
            // and untagged is what an agent cannot act on. A new variant must fail
            // to COMPILE here instead. `Judge` stays opaque as a whole because the
            // declaration half of `LlmError` is raised while BUILDING the client,
            // which happens before `link_corpus` is entered; what reaches here
            // spent a request. The four refusal variants below are owned by the
            // guarded arm above and listed only to keep this match wildcard-free.
            other @ (ConceptToolError::Storage(_)
            | ConceptToolError::Link(
                LinkCorpusError::Prefilter(
                    AnalogyError::Llm(_)
                    | AnalogyError::EmbeddingCountMismatch { .. }
                    | AnalogyError::EmbeddingWidthMismatch { .. },
                )
                | LinkCorpusError::Judge(_)
                | LinkCorpusError::Storage(_)
                | LinkCorpusError::Resolve(_)
                | LinkCorpusError::Ambiguous { .. }
                | LinkCorpusError::NoLiveSense { .. }
                | LinkCorpusError::DuplicateSense { .. },
            )
            | ConceptToolError::Llm(
                hylla_llm::LlmError::Transport(_)
                | hylla_llm::LlmError::Timeout { .. }
                | hylla_llm::LlmError::Status { .. }
                | hylla_llm::LlmError::Decode(_)
                | hylla_llm::LlmError::EmptyResult(_)
                | hylla_llm::LlmError::NoContent { .. }
                | hylla_llm::LlmError::WidthMismatch { .. }
                | hylla_llm::LlmError::Prompt(_),
            )
            | ConceptToolError::ExtractReady(_)
            | ConceptToolError::EligibilityNotConfigured(_)
            | ConceptToolError::DeclaredPromptStoreNotConfigured { .. }
            | ConceptToolError::Settings(_)) => match declared_timeout(&other) {
                Some(connect_phase) => rmcp::ErrorData::internal_error(
                    other.to_string(),
                    Some(serde_json::json!({
                        "hylla_error": "llm-timeout",
                        "connect_phase": connect_phase,
                    })),
                ),
                None => rmcp::ErrorData::internal_error(other.to_string(), None),
            },
        }
    }
}

/// First `StorageError` a submit failure CARRIES, whatever variant wraps it.
///
/// WHY typed and not a `source()` walk: every carrier here is
/// `#[error(transparent)]`, and thiserror forwards `source()` to the inner
/// error's OWN source, so the `StorageError` is never a chain node and a
/// downcast walk finds nothing.
///
/// The compile guarantee is bounded by what is matched here: a new variant on
/// `SubmitConceptsError` or `ResolveSenseError` fails to COMPILE rather than
/// being silently capped. For `ResolveSenseError` this is the ONLY such site,
/// so a new caller-fault variant of it is compiler-ANNOUNCED here and, until
/// the wire classifier names it too, still ships through the opaque arm with
/// data `None` — announced, not prevented.
///
/// A `StorageError` field added to an enum that reaches the wire ONLY through
/// that opaque arm — `ConceptSenseRefError`, `ConceptSenseMatchError` — is not
/// caught and is capped silently. `MintError`, and `ConceptSenseIdError` on its
/// `Submit::SenseId` path, are not caught either and fail differently: a typed
/// caller-fault arm renders their transparent inner `Display`, so a storage
/// refusal there ships MIS-TAGGED as `invalid_params` rather than capped.
fn storage_source(
    error: &hylla_concept::handlers::SubmitConceptsError,
) -> Option<&hylla_storage::StorageError> {
    use hylla_concept::handlers::{ResolveSenseError as Resolve, SubmitConceptsError as Submit};

    match error {
        Submit::Storage(storage) => Some(storage),
        Submit::Resolve(resolve) => match resolve {
            Resolve::Storage(storage) => Some(storage),
            Resolve::SenseRef(_)
            | Resolve::SenseId(_)
            | Resolve::CandidateCorruption(_)
            | Resolve::DuplicateLiveNode { .. }
            | Resolve::DivergentFetchedTarget { .. }
            | Resolve::ExactNotLive { .. }
            | Resolve::AliasEdgeCardinality { .. }
            | Resolve::AliasWrongFamily { .. }
            | Resolve::AliasTargetMismatch { .. }
            | Resolve::AliasMissingContent { .. }
            | Resolve::AliasLegacyTargetMismatch { .. }
            | Resolve::AliasInvalidName { .. }
            | Resolve::AliasLegacyNameMismatch { .. }
            | Resolve::AliasDangling { .. }
            | Resolve::AliasCycle { .. }
            | Resolve::AliasTargetNotConcept { .. } => None,
        },
        Submit::Mint(_)
        | Submit::SenseId(_)
        | Submit::SenseRef(_)
        | Submit::Ambiguous { .. }
        | Submit::Retired { .. }
        | Submit::ExactSlugMismatch { .. }
        | Submit::MintKeySlugMismatch { .. }
        | Submit::SelectedNodeMismatch { .. }
        | Submit::BatchSenseSlugConflict { .. }
        | Submit::RetiredMintKey { .. }
        | Submit::InvalidSourceNode { .. } => None,
    }
}

fn submit_error_data(error: hylla_concept::handlers::SubmitConceptsError) -> rmcp::ErrorData {
    use hylla_concept::handlers::{ResolveSenseError, SubmitConceptsError};

    let message = error.to_string();
    match error {
        SubmitConceptsError::Ambiguous { slug, candidates } => rmcp::ErrorData::invalid_params(
            message,
            Some(serde_json::json!({
                "hylla_error": "concept-sense-ambiguous",
                "slug": slug.as_str(),
                "candidates": candidates.into_vec(),
            })),
        ),
        SubmitConceptsError::Mint(_) => caller_submit_error(message, "concept-candidate-invalid"),
        SubmitConceptsError::SenseId(_) => caller_submit_error(message, "invalid-concept-sense-id"),
        SubmitConceptsError::Resolve(ResolveSenseError::ExactNotLive { .. }) => {
            caller_submit_error(message, "concept-sense-not-live")
        }
        SubmitConceptsError::Retired { .. } => {
            caller_submit_error(message, "concept-sense-retired")
        }
        SubmitConceptsError::ExactSlugMismatch { .. } => {
            caller_submit_error(message, "concept-sense-slug-mismatch")
        }
        SubmitConceptsError::MintKeySlugMismatch { .. } => {
            caller_submit_error(message, "concept-mint-key-slug-mismatch")
        }
        SubmitConceptsError::BatchSenseSlugConflict { .. } => {
            caller_submit_error(message, "concept-batch-sense-conflict")
        }
        SubmitConceptsError::RetiredMintKey { .. } => {
            caller_submit_error(message, "concept-mint-key-retired")
        }
        SubmitConceptsError::InvalidSourceNode { .. } => {
            caller_submit_error(message, "concept-source-invalid")
        }
        // Classified by what the variant CARRIES, not by its name: resolution
        // is the first storage touch on every submit and its refusal arrives a
        // wrapper hop away as `Resolve(Storage)`, so a name-keyed arm caps the
        // most reachable refusals of all. A storage refusal is the ONLY thing
        // telling the submitting agent what to do next — the working-clobber
        // and CAS-drift refusals carry a `To proceed:` remedy tail — and
        // dropping it for a constant is a silent cap on the operator surface
        // (§1 NO SILENT CAPS). Safe to echo: the refusal text is built from
        // node ids, scopes, snapshots and compiled remedy sentences; no
        // declared env value reaches the storage layer. The code stays
        // INTERNAL_ERROR — the agent cannot fix its own request.
        //
        // Everything left carries no storage source: corruption of the corpus's
        // own lineage, nothing the caller can act on, and the detail names
        // persisted identities the request never supplied, so it stays opaque.
        other @ (SubmitConceptsError::Storage(_)
        | SubmitConceptsError::SenseRef(_)
        | SubmitConceptsError::Resolve(_)
        | SubmitConceptsError::SelectedNodeMismatch { .. }) => match storage_source(&other) {
            Some(storage) => rmcp::ErrorData::internal_error(storage.to_string(), None),
            None => rmcp::ErrorData::internal_error("concept submission failed", None),
        },
    }
}

/// `true` for a link failure raised while resolving card senses, before any
/// model call — the arms [`link_error_data`] classifies. Every other link
/// failure is classified by the wire match itself, which tags the caller's own
/// declaration misses and a fired declared timeout.
///
/// Exhaustive with no wildcard: a catch-all would classify a NEW caller-fault
/// variant as not-a-refusal, shipping it as an untagged `internal_error` the
/// agent cannot act on. A new variant must fail to COMPILE here instead.
fn link_refusal(error: &hylla_concept::handlers::LinkCorpusError) -> bool {
    use hylla_concept::handlers::LinkCorpusError as Link;
    match error {
        Link::Ambiguous { .. }
        | Link::NoLiveSense { .. }
        | Link::DuplicateSense { .. }
        | Link::Resolve(_) => true,
        Link::Prefilter(_) | Link::Judge(_) | Link::Storage(_) => false,
    }
}

fn link_error_data(error: hylla_concept::handlers::LinkCorpusError) -> rmcp::ErrorData {
    use hylla_concept::handlers::{LinkCorpusError as Link, ResolveSenseError as Resolve};

    let message = error.to_string();
    match error {
        Link::Ambiguous { slug, candidates } => rmcp::ErrorData::invalid_params(
            message,
            Some(serde_json::json!({
                "hylla_error": "concept-sense-ambiguous",
                "slug": slug.as_str(),
                "candidates": candidates.into_vec(),
            })),
        ),
        Link::NoLiveSense { .. } | Link::Resolve(Resolve::ExactNotLive { .. }) => {
            caller_submit_error(message, "concept-sense-not-live")
        }
        Link::DuplicateSense { .. } => caller_submit_error(message, "concept-batch-sense-conflict"),
        // A storage refusal carries the remedy the caller needs; registry
        // corruption names persisted ids the request never supplied, so it
        // stays opaque — the same split submit makes.
        Link::Resolve(Resolve::Storage(storage)) => {
            rmcp::ErrorData::internal_error(storage.to_string(), None)
        }
        Link::Resolve(_) => {
            rmcp::ErrorData::internal_error("concept sense resolution failed", None)
        }
        // Named, never a wildcard: [`link_refusal`] gates this function to the
        // arms above, so these are unreachable in production and exist only to
        // make a new variant a compile error here too.
        other @ (Link::Prefilter(_) | Link::Judge(_) | Link::Storage(_)) => {
            rmcp::ErrorData::internal_error(other.to_string(), None)
        }
    }
}

fn caller_submit_error(message: String, tag: &'static str) -> rmcp::ErrorData {
    rmcp::ErrorData::invalid_params(message, Some(serde_json::json!({ "hylla_error": tag })))
}

fn internal_tagged(message: String, tag: &'static str) -> rmcp::ErrorData {
    rmcp::ErrorData::internal_error(message, Some(serde_json::json!({ "hylla_error": tag })))
}

/// Split by who can fix it, as every other arm here is: the pair and the
/// confidence are the request's own bytes; the thresholds and the embedding
/// model are the operator's declarations; the rest is the store or provider.
/// Exhaustive with no wildcard, so a new variant must be classified here.
fn queue_error_data(error: hylla_concept::handlers::AnalogyQueueError) -> rmcp::ErrorData {
    use hylla_concept::analogy::AnalogyError;
    use hylla_concept::handlers::AnalogyQueueError as Queue;

    let message = error.to_string();
    match error {
        Queue::NotPending { .. } => caller_submit_error(message, "analogy-pair-not-pending"),
        Queue::NotLive { .. } => caller_submit_error(message, "analogy-pair-stale"),
        Queue::InvalidConfidence { .. } => {
            caller_submit_error(message, "invalid-verdict-confidence")
        }
        Queue::Pair(_) => caller_submit_error(message, "invalid-analogy-pair"),
        Queue::InvalidThreshold { .. }
        | Queue::Prefilter(AnalogyError::Config(_) | AnalogyError::Fallback(_)) => {
            internal_tagged(message, "concept-analogy-policy-invalid")
        }
        Queue::Prefilter(AnalogyError::Llm(hylla_llm::LlmError::Timeout { connect_phase })) => {
            rmcp::ErrorData::internal_error(
                message,
                Some(serde_json::json!({
                    "hylla_error": "llm-timeout",
                    "connect_phase": connect_phase,
                })),
            )
        }
        Queue::Storage(_)
        | Queue::SenseRef(_)
        | Queue::FocusNotLive { .. }
        | Queue::EmbeddingWidthMismatch { .. }
        | Queue::CorruptVerdictRecord { .. }
        | Queue::Prefilter(
            AnalogyError::Llm(_)
            | AnalogyError::EmptyBatch
            | AnalogyError::EmbeddingCountMismatch { .. }
            | AnalogyError::EmbeddingWidthMismatch { .. },
        ) => rmcp::ErrorData::internal_error(message, None),
    }
}

/// A refine the live registry refuses is the caller's to rethink; a band that
/// is not committed is the request's own bytes; the rest is the store.
fn refine_error_data(error: hylla_concept::handlers::RefineConceptsError) -> rmcp::ErrorData {
    use hylla_concept::handlers::RefineConceptsError as Refine;

    let message = error.to_string();
    match error {
        Refine::Refine(_) => caller_submit_error(message, "concept-refine-refused"),
        Refine::UncommittedBand { .. } => caller_submit_error(message, "invalid-edge-version"),
        Refine::Storage(_)
        | Refine::SenseRef(_)
        | Refine::AliasRef(_)
        | Refine::SenseId(_)
        | Refine::AliasProjection { .. }
        | Refine::Lower(_) => rmcp::ErrorData::internal_error(message, None),
    }
}

/// Caller-selected exact-sense behavior for one concept request.
///
/// This is deliberately MCP-local: named variant fields produce an explicit
/// wire contract while the domain keeps its strongly typed tuple variants.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(tag = "mode", rename_all = "lowercase", deny_unknown_fields)]
pub enum SenseSelectionParam {
    /// Resolve by slug, preserving the compatibility behavior.
    Auto {},
    /// Select an existing exact canonical sense or valid alias.
    Exact {
        /// Exact corpus concept-sense node id.
        sense_id: String,
    },
    /// Mint or converge on the opaque sense derived from a caller-stable key.
    New {
        /// Caller-generated RFC4122 UUIDv4, never minted by the server.
        mint_key: String,
    },
}

impl Default for SenseSelectionParam {
    fn default() -> Self {
        Self::Auto {}
    }
}

fn parse_sense_selection(
    selection: SenseSelectionParam,
) -> Result<hylla_concept::SenseSelection, ConceptToolError> {
    match selection {
        SenseSelectionParam::Auto {} => Ok(hylla_concept::SenseSelection::Auto),
        SenseSelectionParam::Exact { sense_id } => {
            let node_id = super::search::parse_node_id(sense_id);
            hylla_concept::ConceptSenseId::new(node_id)
                .map(hylla_concept::SenseSelection::Exact)
                .map_err(ConceptToolError::InvalidExactSelection)
        }
        SenseSelectionParam::New { mint_key } => {
            let parsed = uuid::Uuid::parse_str(&mint_key)
                .map_err(|source| ConceptToolError::InvalidMintKeyUuid { mint_key, source })?;
            hylla_concept::SenseMintKey::new(parsed)
                .map(hylla_concept::SenseSelection::New)
                .map_err(ConceptToolError::InvalidMintKey)
        }
    }
}

/// Checks the artifact boundary as `<artifact-ref>/...`, including the slash.
///
/// Comparing either the exact artifact root or its delimiter-qualified prefix
/// prevents `main` from accepting `mainline` and rejects corpus ids while
/// preserving the model's valid artifact-root node identity. The domain still
/// performs the authoritative live-source read.
fn source_id_is_within_artifact(
    node_id: &hylla_model::NodeId,
    artifact: &hylla_model::ArtifactRef,
) -> bool {
    let root = artifact.to_string();
    node_id.as_str() == root
        || node_id
            .as_str()
            .strip_prefix(&format!("{root}/"))
            .is_some_and(|relative| !relative.is_empty())
}

/// One caller-submitted concept candidate, wire-shaped.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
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
    /// Exact-sense selection. Omission is backward-compatible `auto`; explicit
    /// `null` is rejected by the non-optional tagged enum.
    #[serde(default)]
    pub selection: SenseSelectionParam,
}

/// Wire params for `hylla_submit_concepts`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SubmitConceptsParams {
    /// Explicit corpus operation provenance, independent of the artifact's
    /// stored published position and the committed edge band. All coordinates
    /// are required; gitless corpus operations supply git_ordinal: null.
    pub corpus_position: PublicationPosition,
    /// The artifact submitting these concepts.
    pub artifact_id: String,
    /// The artifact's branch.
    pub branch: String,
    /// Committed ingest-count BAND `N` the `expresses` edges are written at
    /// (BC1: encoded `N*SCALE` via [`Snapshot::committed`](hylla_model::Snapshot::committed), never a raw
    /// band-0 value). Must be a non-negative band; overflow/negative =
    /// typed [`ConceptToolError::SnapshotDerive`].
    pub edge_version: i64,
    /// The candidates to submit.
    pub concepts: Vec<ConceptRequestParam>,
    /// The ONE container this call extracts. Present, every concept is
    /// expressed on it (a concept naming no node takes it; one naming another
    /// node is refused `node-out-of-scope`), and a landed call marks the
    /// container extracted. An extract agent's mint pins it.
    #[serde(default)]
    pub node_id: Option<String>,
}

/// What the embeddings prefilter did for one submission — every narrowing
/// counted, never a bare count of what survived.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct PrefilterReportDto {
    /// Cross-artifact pairs written as candidates, now awaiting a verdict.
    pub queued: u64,
    /// Pairs at or above the embed threshold before the budget cut.
    pub considered: u64,
    /// Whether the declared budget cut pairs that cleared the threshold.
    pub truncated: bool,
    /// Pairs scored below the threshold.
    pub below_threshold: u64,
    /// Pairs not scored because a summary was over the embedding cap.
    pub unscored: u64,
    /// Pairs already queued by an earlier submission, not scored again.
    pub already_queued: u64,
    /// Submitted senses no artifact expresses, which pair with nothing.
    pub unexpressed: Vec<String>,
    /// Every over-cap summary, reported.
    pub fallback_events: Vec<FallbackEventDto>,
}

/// One concept's submission outcome, wire-shaped.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SubmitConceptOutcomeDto {
    /// The concept's stable slug.
    pub slug: String,
    /// The authoritative exact canonical sense id.
    pub sense_id: String,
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
    /// The embeddings prefilter run over the submitted senses.
    pub prefilter: PrefilterReportDto,
    /// With `node_id`: `true` if this call marked the container extracted,
    /// `false` if it already was. Absent without `node_id`.
    pub container_marked: Option<bool>,
}

/// One concept card to run the analogy pipeline over, wire-shaped.
///
/// `deny_unknown_fields`: the sense moved from a bare `slug` to the tagged
/// `sense`, so a caller sending both would otherwise be told it succeeded while
/// the server silently acted on only one of the two.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConceptCardParam {
    /// Which live sense this card is for. Use `exact` with the `sense_id`
    /// `hylla_submit_concepts` returned; `slug` works only when one live
    /// sense has that slug.
    pub sense: LinkSenseParam,
    /// The grounded summary the embedder/judge reason over.
    pub summary: String,
    /// The domain this concept instance belongs to.
    pub domain: String,
}

/// How a `hylla_link_corpus` card names its sense.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(tag = "mode", rename_all = "lowercase", deny_unknown_fields)]
pub enum LinkSenseParam {
    /// One exact live sense, or an alias of one.
    Exact {
        /// Exact corpus concept-sense node id.
        sense_id: String,
    },
    /// A slug naming exactly one live sense. Zero or several is refused.
    Slug {
        /// The concept slug.
        slug: String,
    },
}

fn parse_link_sense(
    sense: LinkSenseParam,
) -> Result<hylla_concept::handlers::LinkSense, ConceptToolError> {
    match sense {
        LinkSenseParam::Exact { sense_id } => {
            hylla_concept::ConceptSenseId::new(super::search::parse_node_id(sense_id))
                .map(hylla_concept::handlers::LinkSense::Exact)
                .map_err(ConceptToolError::InvalidExactSelection)
        }
        LinkSenseParam::Slug { slug } => Ok(hylla_concept::handlers::LinkSense::Slug(
            hylla_concept::ConceptSlug::from_raw(slug),
        )),
    }
}

/// The full `prompt_templates` primary key, as declared on the wire.
///
/// All three halves, because the registry is keyed on all three (DL-253): a
/// group alone selects a SET of bodies, and picking one out of that set would be
/// Hylla choosing a prompt the caller did not name.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PromptKeyParam {
    /// User-named prompt group. No compiled vocabulary.
    pub group: String,
    /// Node type half of the key.
    pub node_type: String,
    /// Action half of the key.
    pub action: String,
}

/// Wire params for `hylla_link_corpus`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LinkCorpusParams {
    /// Explicit corpus operation clocks, never taken from a triggering artifact.
    /// All coordinates are required, including explicit null for gitless git.
    pub corpus_position: PublicationPosition,
    /// The concepts to run prefilter + judge over.
    pub concepts: Vec<ConceptCardParam>,
    /// Id of the `providers.<id>` settings row serving embeddings. That row
    /// declares `base_url`, `auth_mode`, optional `key_env_var`, and the
    /// REQUIRED `timeout_ms` + `connect_timeout_ms` — the same provider
    /// declaration ingest resolves, so no call reaches an endpoint without a
    /// declared bound.
    pub embed_provider: String,
    /// The embedding model id — also the per-model threshold lookup key. Must
    /// equal the `model` the `models.<embed_algo_id>` row declares.
    pub embed_model: String,
    /// Id of the `providers.<id>` settings row serving the pairwise judge's
    /// chat completions; same required fields as `embed_provider`.
    pub judge_provider: String,
    /// The chat model id backing the judge — also the per-model threshold
    /// lookup key. Must equal the `model` the `models.<judge_algo_id>` row
    /// declares.
    pub judge_model: String,
    /// Id of the `models.<algo>` settings row the judge runs under. Required,
    /// with no default: that row carries the judge's declared
    /// `reasoning_effort`, which every judge request sends.
    pub judge_algo_id: String,
    /// The DECLARED `prompt_templates` key whose body the pairwise judge
    /// renders. Required, with no compiled default: the body is the user's to
    /// own, and a key this tool chose for them would be exactly the compiled
    /// policy §1 forbids.
    ///
    /// The version travels WITH the resolved row, so it cannot diverge from the
    /// body actually rendered — which is why there is no `judge_prompt_version`
    /// param beside this one.
    pub judge_prompt: PromptKeyParam,
    /// Id of the `models.<algo>` settings row for the embedder: its cap,
    /// margin, tokenizer and fallback policy drive the Em1 pre-flight guard,
    /// and a row with no `max_input_tokens` is refused
    /// ([`hylla_config::ConfigError::MissingEmbeddingCap`]; never uncapped,
    /// §1.1.22). The thresholds for both models, and the most candidate pairs
    /// the prefilter keeps, come from the `concepts.analogy_policy` settings
    /// row — the one place a user declares them, so no call can run under
    /// another budget than the one Settings shows.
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
    /// Exact sense id of the over-cap concept.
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
/// artifact and branch are schema-mandatory and an absent pin is the latest
/// (this is a bounded READ that funnels the shared `resolve_authority`).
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
    /// `git_hash:<hash>`). Omit it to read the latest.
    #[serde(default)]
    pub version_pin: Option<String>,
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
    /// Explicit corpus marker provenance. Never the artifact's published clock.
    pub corpus_position: PublicationPosition,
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
        description = "Submits concepts with auto, exact, or caller-keyed new sense selection and returns each canonical exact sense id. Requires explicit corpus_position for corpus nodes, markers and candidate pairs; expresses edges use the artifact's stored published position, never its clock for corpus writes."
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
        description = "Runs the embeddings-prefilter + LLM-pairwise-verdict analogy pipeline and mints analogous-to edges, using the models, providers, per-model thresholds and pair budget the user declared in settings. Requires all corpus_position coordinates; no artifact clock or default is substituted."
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
    pub(crate) async fn concept_artifact_position(
        &self,
        artifact: &hylla_model::ArtifactRef,
    ) -> Result<hylla_model::IngestPosition, ConceptToolError> {
        match self.storage().ingest_producer_state(artifact).await? {
            hylla_storage::IngestProducerState::Published(provenance) => Ok(provenance.position),
            hylla_storage::IngestProducerState::FreshScope => {
                Err(hylla_storage::StorageError::IngestPosition(
                    hylla_storage::IngestPositionError::MissingRequired(
                        "authoritative published concept artifact position",
                    ),
                )
                .into())
            }
        }
    }

    pub(crate) async fn run_submit_concepts(
        &self,
        params: SubmitConceptsParams,
    ) -> Result<SubmitConceptsOutput, ConceptToolError> {
        let corpus_position = params.corpus_position.resolve()?;
        // Before anything: the prefilter that runs after the concepts land
        // embeds them, so refusing there would leave the write half done.
        self.content_embedding()?;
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
            .resolve_authority(params.artifact_id, params.branch, Some("@LATEST"), None)
            .await?;
        let artifact = bounded.artifact_ref;

        // Symmetric kind gate (the `Wm` write half, SPEC §1.1.16): the corpus
        // `concept.Concept` node this submission converges/mints (kind minted as
        // `"concept.Concept"` in
        // `hylla_concept::handlers::submit_selected_concepts`) must be in scope,
        // raising `out-of-scope-write` rather than silently minting under a binding
        // that denies the concept kind. The artifact-scoped `expresses` edge write
        // is already gated by the resolved artifact pin above (binding artifact
        // wins), so the two gates together close the whole write surface.
        self.scope()
            .check_write("concept.Concept")
            // Route `OutOfScopeWrite` through `Authority`→`ToolError::Scope` so the
            // SPEC-named `out-of-scope-write` tag survives to the wire unflattened
            // (the same path `resolve_authority`/`mark_done` use for typed tags).
            .map_err(|e| ConceptToolError::Authority(e.into()))?;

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

        let pinned = params.node_id.map(super::search::parse_node_id);
        if let Some(pinned) = &pinned
            && !source_id_is_within_artifact(pinned, &artifact)
        {
            return Err(ConceptToolError::SourceOutsideArtifact {
                node_id: pinned.clone(),
                artifact: artifact.clone(),
            });
        }
        // Only a live container is an extract item, so anything else is
        // refused before a concept is written on it.
        let grounding = match &pinned {
            Some(container) => Some(
                hylla_concept::handlers::container_grounding(
                    self.storage(),
                    self.eligibility()?,
                    &artifact,
                    container,
                    bounded.at,
                )
                .await?,
            ),
            None => None,
        };
        let requests: Vec<hylla_concept::handlers::SelectedSubmitConceptRequest> = params
            .concepts
            .into_iter()
            .map(|c| {
                let selection = parse_sense_selection(c.selection)?;
                let mut node_ids = c
                    .node_ids
                    .into_iter()
                    .map(super::search::parse_node_id)
                    .collect::<Vec<_>>();
                if let Some(node_id) = node_ids
                    .iter()
                    .find(|node_id| !source_id_is_within_artifact(node_id, &artifact))
                {
                    return Err(ConceptToolError::SourceOutsideArtifact {
                        node_id: node_id.clone(),
                        artifact: artifact.clone(),
                    });
                }
                if let Some(pinned) = &pinned {
                    if let Some(other) = node_ids.iter().find(|id| *id != pinned) {
                        return Err(ConceptToolError::NodeOutOfPin {
                            concept: c.name,
                            node_id: other.clone(),
                            pinned: pinned.clone(),
                        });
                    }
                    node_ids = vec![pinned.clone()];
                }
                Ok(hylla_concept::handlers::SelectedSubmitConceptRequest {
                    name: c.name.into(),
                    summary: c.summary.into(),
                    domain: c.domain.into(),
                    node_ids,
                    selection,
                })
            })
            .collect::<Result<_, _>>()?;

        let outcomes = hylla_concept::handlers::submit_selected_concepts(
            self.storage(),
            &artifact,
            edge_snapshot,
            self.concept_artifact_position(&artifact).await?,
            corpus_position,
            requests,
        )
        .await?;

        // The prefilter runs over what just landed, so a sense first minted by
        // this call is compared too. A failure here leaves the senses written
        // and the container unmarked: the drive offers it again, a retry
        // converges on the same senses, and pairs already queued are skipped.
        let focus: Vec<hylla_concept::ConceptSenseId> =
            outcomes.iter().map(|o| o.sense_id.clone()).collect();
        let prefilter = self
            .queue_analogy_candidates(
                format!("hylla_submit_concepts:{artifact}"),
                &focus,
                corpus_position,
            )
            .await?;

        // Last, so a container is marked only once its concepts and their
        // candidate pairs are durable.
        // The cut is recorded on the marker, so the feed's totals — what a
        // drive reports — carry it after this response is gone.
        let container_marked = match &grounding {
            Some(grounding) => Some(
                hylla_concept::handlers::mark_container_extracted(
                    self.storage(),
                    grounding,
                    prefilter.considered - prefilter.queued,
                    corpus_position,
                )
                .await?,
            ),
            None => None,
        };

        Ok(SubmitConceptsOutput {
            outcomes: outcomes
                .into_iter()
                .map(|o| SubmitConceptOutcomeDto {
                    slug: o.slug.to_string(),
                    sense_id: o.sense_id.to_string(),
                    created: o.created,
                    expresses_written: o.expresses_written,
                })
                .collect(),
            prefilter,
            container_marked,
        })
    }

    /// Runs the embeddings prefilter for `focus` and queues every kept pair.
    ///
    /// The graph is read first: when no cross-artifact pair exists, nothing is
    /// embedded and no policy is needed. Otherwise the declared policy and the
    /// server's declared embedder are required — the same embedder every
    /// summary here is embedded with, so one corpus has one embedding model.
    pub(crate) async fn queue_analogy_candidates(
        &self,
        run_id: String,
        focus: &[hylla_concept::ConceptSenseId],
        corpus_position: hylla_model::IngestPosition,
    ) -> Result<PrefilterReportDto, ConceptToolError> {
        let plan = hylla_concept::handlers::plan_candidates(self.storage(), focus).await?;
        if plan.is_empty() {
            return Ok(PrefilterReportDto {
                already_queued: plan.already_queued() as u64,
                unexpressed: plan.unexpressed().iter().map(ToString::to_string).collect(),
                ..PrefilterReportDto::default()
            });
        }
        let policy = self.concept_analogy_policy().await?;
        let runtime = self.content_embedding()?;
        let embed_threshold =
            hylla_concept::analogy::thresholds_for(&policy.thresholds, runtime.model())
                .map_err(hylla_concept::handlers::AnalogyQueueError::from)?
                .embed;
        let fallback_policy = match runtime.fallback() {
            hylla_ingest::embedding::ContentFallback::Split => hylla_llm::FallbackPolicy::Split,
            hylla_ingest::embedding::ContentFallback::Reject => hylla_llm::FallbackPolicy::Reject,
        };
        let guard = hylla_concept::analogy::EmbedGuard {
            config: *runtime.guard(),
            counter: *runtime.token_counter(),
            fallback_policy: fallback_policy.as_str().into(),
            run_id: run_id.into(),
            resummarize_attempt: 1,
        };
        let outcome = plan
            .queue(
                self.storage(),
                &hylla_concept::handlers::PrefilterRun {
                    embedder: runtime.embedder().as_ref(),
                    embed_threshold,
                    budget: usize::try_from(policy.budget.get()).unwrap_or(usize::MAX),
                    guard: &guard,
                },
                corpus_position,
            )
            .await?;
        Ok(PrefilterReportDto {
            queued: outcome.queued.len() as u64,
            considered: outcome.considered as u64,
            truncated: outcome.truncated,
            below_threshold: outcome.below_threshold as u64,
            unscored: outcome.unscored as u64,
            already_queued: outcome.already_queued as u64,
            unexpressed: outcome
                .unexpressed
                .iter()
                .map(ToString::to_string)
                .collect(),
            fallback_events: outcome
                .fallback_events
                .iter()
                .map(fallback_event_dto)
                .collect(),
        })
    }

    /// The declared analogy policy; absent or unreadable is a loud refusal.
    pub(crate) async fn concept_analogy_policy(
        &self,
    ) -> Result<hylla_config::ConceptAnalogyPolicy, ConceptToolError> {
        use hylla_config::{CONCEPT_ANALOGY_POLICY_KEY, ConceptAnalogyPolicy};
        let db = self
            .settings
            .as_ref()
            .ok_or(ConceptToolError::SettingsNotConfigured {
                purpose: "the concept analogy policy",
            })?;
        let row = db.setting_get(CONCEPT_ANALOGY_POLICY_KEY).await?.ok_or(
            ConceptToolError::AnalogyPolicyUndeclared {
                key: CONCEPT_ANALOGY_POLICY_KEY,
            },
        )?;
        ConceptAnalogyPolicy::from_json(row.value).map_err(|source| {
            ConceptToolError::AnalogyPolicyCorrupt {
                key: CONCEPT_ANALOGY_POLICY_KEY,
                source,
            }
        })
    }

    /// The declarations a link run resolves through: the shipped definitions,
    /// then the user's `settings.db` rows, then the environment, read fresh
    /// so an edit in Settings reaches the next call.
    ///
    /// Each row the call names, and the thresholds row, must be set: a model
    /// or provider the user never declared is refused by name before anything
    /// is resolved, rather than surfacing as a missing leaf key.
    async fn link_declarations(
        &self,
        params: &LinkCorpusParams,
    ) -> Result<hylla_config::Cascade, ConceptToolError> {
        let db = self
            .settings
            .as_ref()
            .ok_or(ConceptToolError::SettingsNotConfigured {
                purpose: "hylla_link_corpus's models, providers and thresholds",
            })?;
        let model = |algo: &str| {
            let row = hylla_settings::model_setting_key(algo);
            let fix = format!(
                "Add it in Settings > Models > Per-algo models, or with \
                 `hylla settings set {row} '<JSON>'`."
            );
            (row, fix)
        };
        let provider = |id: &str| {
            let row = hylla_settings::provider_setting_key(id);
            let fix = format!(
                "Add it with `hylla settings set {row} '<JSON>'`; \
                 `hylla settings get {row}` lists its fields."
            );
            (row, fix)
        };
        let thresholds = (
            hylla_config::CONCEPT_ANALOGY_POLICY_KEY.to_owned(),
            "Add the models' thresholds in Settings > Models > Concept link thresholds, \
             or with `hylla settings set concepts.analogy_policy '<JSON>' --expected null`."
                .to_owned(),
        );
        for (row, fix) in [
            model(&params.embed_algo_id),
            model(&params.judge_algo_id),
            provider(&params.embed_provider),
            provider(&params.judge_provider),
            thresholds,
        ] {
            if db.setting_get(&row).await?.is_none() {
                return Err(ConceptToolError::SettingsRowMissing { row, fix });
            }
        }
        let rows = db.setting_list(None).await?;
        Ok(hylla_config::cascade_over_rows(
            rows.items.into_iter().map(|entry| (entry.key, entry.value)),
        )?)
    }

    /// Lifts the DECLARED row `key` names into a renderable template.
    ///
    /// Every miss is loud and names the coordinate that missed: an unwired
    /// store, an unusable group name, and an absent row are three different
    /// fixes, and no arm substitutes a body from another key or another group.
    pub(crate) async fn declared_template(
        &self,
        key: &PromptKeyParam,
    ) -> Result<hylla_llm::Template, ConceptToolError> {
        let db = self.settings.as_ref().ok_or_else(|| {
            ConceptToolError::DeclaredPromptStoreNotConfigured {
                group: key.group.clone(),
                node_type: key.node_type.clone(),
                action: key.action.clone(),
            }
        })?;
        let group = hylla_settings::ProfileName::parse(&key.group).map_err(|source| {
            ConceptToolError::DeclaredPromptGroup {
                group: key.group.clone(),
                source,
            }
        })?;
        let row = db.prompt_get(&group, &key.node_type, &key.action).await?;
        let prompt_version = row.version()?;
        Ok(hylla_llm::Template {
            body: row.template.into(),
            prompt_version: prompt_version.into(),
        })
    }

    async fn run_link_corpus(
        &self,
        mut params: LinkCorpusParams,
    ) -> Result<LinkCorpusOutput, ConceptToolError> {
        let corpus_position = params.corpus_position.resolve()?;
        if params.resummarize_attempt == 0 {
            // 1-based domain (finding S4/S5): a 0 attempt cannot measure the
            // terminal-reject boundary; fail loud rather than coerce to "try 1".
            return Err(ConceptToolError::ZeroBound {
                field: "resummarize_attempt",
            });
        }

        let concepts: Vec<hylla_concept::handlers::LinkConcept> =
            std::mem::take(&mut params.concepts)
                .into_iter()
                .map(|c| {
                    Ok(hylla_concept::handlers::LinkConcept {
                        sense: parse_link_sense(c.sense)?,
                        summary: c.summary.into(),
                        domain: c.domain.into(),
                    })
                })
                .collect::<Result<_, ConceptToolError>>()?;

        let cascade = self.link_declarations(&params).await?;

        // Resolve the Em1 pre-flight guard AND its model from ONE
        // `models.<embed_algo_id>` entry BEFORE any network call, so a missing
        // embedding cap fails loud (§1.1.22, never uncapped) up front rather than
        // after a doomed round trip. `guard_model` = the model that entry's
        // cap/tokenizer belong to (finding S1).
        let (guard, guard_model, declared_width) = build_embed_guard(
            &cascade,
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
        // No effort on the embeddings route: `/v1/embeddings` takes no such
        // parameter, so a tier here would be a key the endpoint rejects.
        let embedder = declared_client(&cascade, params.embed_provider, guard_model, None)?;
        let embedder = match declared_width {
            Some(declared) => embedder.with_declared_width(declared),
            None => embedder,
        };
        // The judge's DECLARED entry, from the SAME cascade: `reasoning_effort`
        // lives on a `models.<algo>` entry, so the tier and the model it is spent
        // on must come from one entry — applying entry-A's tier to model B is the
        // same cross-model mismatch the embed half refuses above.
        let judge_entry = hylla_config::resolve_algo_model(&cascade, &params.judge_algo_id)?;
        let judge_entry_model = judge_entry.model.value.clone();
        if params.judge_model != judge_entry_model {
            return Err(ConceptToolError::JudgeModelMismatch {
                judge_model: params.judge_model,
                judge_algo_id: params.judge_algo_id,
                entry_model: judge_entry_model,
            });
        }
        let chat = declared_client(
            &cascade,
            params.judge_provider,
            params.judge_model.clone(),
            judge_entry
                .reasoning_effort
                .as_ref()
                .map(|effort| effort.value.as_str()),
        )?;
        // The body is resolved HERE, by the caller, not inside the judge: the
        // judge reports the version of the template it was handed, so the two
        // cannot diverge.
        let judge_template = self.declared_template(&params.judge_prompt).await?;
        let judge =
            hylla_concept::analogy::ChatAnalogyJudge::new(chat, params.judge_model, judge_template);
        let policy = self.concept_analogy_policy().await?;

        let outcome = hylla_concept::handlers::link_corpus(
            self.storage(),
            &embedder,
            &judge,
            &concepts,
            hylla_concept::handlers::LinkPolicy {
                thresholds: &policy.thresholds,
                budget: usize::try_from(policy.budget.get()).unwrap_or(usize::MAX),
            },
            &guard,
            corpus_position,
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
                params.version_pin.as_deref(),
                params.version_range.as_deref(),
            )
            .await?;
        let status = hylla_concept::handlers::extract_ready(
            self.storage(),
            self.eligibility()?,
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
            .resolve_authority(params.artifact_id, params.branch, Some("@LATEST"), None)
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
        let outcome = hylla_concept::handlers::mark_extract_done(
            self.storage(),
            &bounded.artifact_ref,
            params.corpus_position.resolve()?,
        )
        .await?;
        Ok(ConceptExtractMarkDoneOutput {
            marker_id: outcome.marker_id.to_string(),
            newly_marked: outcome.newly_marked,
        })
    }
}

/// Flattened onto the existing arms so `declared_timeout` and the wire mapping
/// see a build refusal exactly as they see a call failure.
impl From<DeclaredClientError> for ConceptToolError {
    fn from(err: DeclaredClientError) -> Self {
        match err {
            DeclaredClientError::Config(e) => Self::Config(e),
            DeclaredClientError::Llm(e) => Self::Llm(e),
        }
    }
}

/// `Some(connect_phase)` iff a declared provider timeout ended the call, so the
/// wire can tag it apart from every other internal failure. The arms are the
/// routes by which an [`hylla_llm::LlmError`] reaches this tool.
fn declared_timeout(err: &ConceptToolError) -> Option<bool> {
    use hylla_concept::analogy::AnalogyError;
    use hylla_concept::handlers::LinkCorpusError;
    let llm = match err {
        ConceptToolError::Llm(llm)
        | ConceptToolError::Link(LinkCorpusError::Judge(llm))
        | ConceptToolError::Link(LinkCorpusError::Prefilter(AnalogyError::Llm(llm))) => llm,
        _ => return None,
    };
    match llm {
        hylla_llm::LlmError::Timeout { connect_phase } => Some(*connect_phase),
        _ => None,
    }
}

/// Narrows a resolved batch bound to the planner's [`NonZeroUsize`].
///
/// Zero is unrepresentable downstream, and coercing it to `1` or to an unbounded
/// request is exactly the silent cap SPEC §1.1.22 forbids — so it fails loud with
/// the keypaths even though `hylla-config` already gates both bounds `> 0`.
fn batch_bound(value: u64, key: &str) -> Result<NonZeroUsize, ConceptToolError> {
    usize::try_from(value)
        .ok()
        .and_then(NonZeroUsize::new)
        .ok_or_else(|| ConceptToolError::UnusableBatchBound {
            key: key.to_owned(),
            value,
        })
}

/// Resolves the [`hylla_concept::analogy::EmbedGuard`] for the embedding algo
/// from its declared `models.<algo>` entry — cap/margin via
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
///
/// The aggregate batch bounds resolve from the SAME `models.<embed_algo_id>`
/// cascade the cap and tokenizer come from, so a caller cannot guard one algo's
/// input with another algo's request shape. Absent from both the model leaf and
/// an `embeddings.batch` layer, resolution is a loud keyed
/// [`hylla_config::ConfigError`] — an unlimited batch is never the answer, and
/// there is no compiled number to substitute (DL-227).
fn build_embed_guard(
    cascade: &hylla_config::Cascade,
    embed_algo_id: &str,
    run_id: &str,
    resummarize_attempt: u8,
) -> Result<
    (
        hylla_concept::analogy::EmbedGuard,
        String,
        Option<hylla_llm::DeclaredWidth>,
    ),
    ConceptToolError,
> {
    let entry = hylla_config::resolve_algo_model(cascade, embed_algo_id)?;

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

    // Both keypaths are named because the value falls back from the model leaf to
    // an `embeddings.batch` layer, and an operator sent to only one of them may
    // edit a declaration that is not in force.
    let tokens_keys =
        format!("models.{embed_algo_id}.max_batch_tokens or embeddings.batch.max_batch_tokens");
    let items_keys =
        format!("models.{embed_algo_id}.max_batch_items or embeddings.batch.max_batch_items");
    let tokens = hylla_config::resolve_max_batch_tokens(cascade, &entry)?;
    // `None` item bound = the token budget deciding alone, NOT an unbounded array:
    // `resolve_algo_model` already folds the `embeddings.batch` layer into the
    // entry, and a cascade carrying neither layer fails loud on the token axis
    // above before this line is reached.
    let items = entry
        .max_batch_items
        .as_ref()
        .map(|items| batch_bound(items.value, &items_keys))
        .transpose()?;
    let bytes_keys =
        format!("models.{embed_algo_id}.max_batch_bytes or embeddings.batch.max_batch_bytes");
    let bytes = entry
        .max_batch_bytes
        .as_ref()
        .map(|bytes| batch_bound(bytes.value, &bytes_keys))
        .transpose()?;

    Ok((
        hylla_concept::analogy::EmbedGuard {
            config: hylla_llm::GuardConfig {
                // u64→usize is lossless on Hylla's 64-bit targets; the cap is a
                // configured positive integer, never an unbounded value.
                max_input_tokens: cap as usize,
                margin: margin as usize,
                batch: hylla_llm::BatchLimits {
                    max_batch_tokens: batch_bound(tokens.value, &tokens_keys)?,
                    max_batch_items: items,
                    max_batch_bytes: bytes,
                },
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
        // Same entry, so the width checked is the one declared for this model.
        entry
            .embedding_dim
            .as_ref()
            .map(|dim| hylla_llm::DeclaredWidth {
                width: dim.value,
                request: entry.request_dimensions.as_ref().is_some_and(|r| r.value),
            }),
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
pub(crate) fn corpus_position_fixture() -> PublicationPosition {
    let position: PublicationPosition = serde_json::from_value(serde_json::json!({
        "release_value": 1,
        "release_scheme": "release_draft",
        "draft": true,
        "git_ordinal": null,
        "ingest_count": 1,
    }))
    .expect("explicit corpus operation fixture");
    let resolved = position
        .resolve()
        .expect("valid corpus release/draft coordinates");
    assert_eq!(
        resolved.release,
        hylla_model::ReleasePosition::release_draft(0, 1).unwrap()
    );
    assert_ne!(resolved, artifact_position_fixture());
    position
}

#[cfg(test)]
pub(crate) fn artifact_position_fixture() -> hylla_model::IngestPosition {
    let mut position = hylla_test_support::fixtures::fixture_position();
    position.snapshot = hylla_model::IngestCount::try_from(1).expect("first full ingest");
    position
}

/// Publish fixture graph bytes through the same candidate and finalize boundary
/// that makes an artifact's provenance authoritative for concept writes.
#[cfg(test)]
pub(crate) async fn publish_concept_artifact_fixture(
    storage: &dyn hylla_storage::Storage,
    artifact: &hylla_model::ArtifactRef,
    mut changes: hylla_model::ChangeSet,
) {
    use hylla_storage::{IngestCandidateApply, IngestDigest, IngestFinalize};

    let position_request = hylla_storage::IngestPositionRequest {
        scheme: hylla_model::ReleaseAxisScheme::SemverBitpack,
        release: Some(1 << 42),
        git: hylla_storage::IngestGit::Tip {
            hash: "concept-fixture-tip".into(),
            ordinal: 17,
        },
    };
    let state = storage
        .ingest_producer_state(artifact)
        .await
        .expect("producer state");
    let provenance = state
        .resolve(&position_request)
        .expect("fixture provenance");
    assert_eq!(provenance.position, artifact_position_fixture());
    changes.position = provenance.position;
    let axes = hylla_model::AxisWindows::open(provenance.position).expect("artifact axes");
    for node in &mut changes.nodes {
        node.axes = axes;
    }
    for edge in &mut changes.edges {
        edge.axes = axes;
    }
    let candidate = hylla_model::Snapshot::committed(1).expect("candidate band");
    let digest =
        IngestDigest::new("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
            .expect("fixture digest");
    let applied = storage
        .apply_ingest_candidate(IngestCandidateApply {
            position_request,
            artifact: artifact.clone(),
            expected_base: None,
            expected_mutation_epoch: storage
                .artifact_mutation_epoch(artifact)
                .await
                .expect("epoch"),
            candidate,
            publication_mapping: None,
            request_digest: digest.clone(),
            write_digest: digest.clone(),
            changes,
            retained_summary_invalidations: Vec::new(),
            embeddings: Vec::new(),
            payload_version: hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION,
            receipt_seed: vec![1],
        })
        .await
        .expect("apply real artifact candidate");
    assert!(applied.newly_applied);
    let finalized = storage
        .finalize_ingest_candidate(IngestFinalize {
            artifact: artifact.clone(),
            candidate,
            publication_mapping: None,
            request_digest: digest,
            payload_version: hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION,
            result_receipt: vec![1],
            split_label: None,
            structural_only: false,
        })
        .await
        .expect("publish real artifact candidate");
    assert!(finalized.newly_finalized);
    assert!(matches!(
        storage.ingest_producer_state(artifact).await.expect("published state"),
        hylla_storage::IngestProducerState::Published(published)
            if published.position == provenance.position
    ));
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use futures::StreamExt;
    use hylla_concept::analogy::AnalogyError;
    use hylla_concept::handlers::LinkCorpusError;
    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, EdgeQuery, Enrichment,
        EnrichmentStatus, Node, NodeCore, NodeId, NodeIdBuilder, NodeQuery, Scope, Snapshot,
        SnapshotWindow,
    };
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ScopeBinding;

    #[tokio::test]
    async fn invalid_corpus_position_is_refused_at_the_tool_before_write() {
        let server = server().await;
        let mut position = corpus_position_fixture();
        position.ingest_count = -1;
        let error = server
            .hylla_submit_concepts_tool(Parameters(SubmitConceptsParams {
                corpus_position: position,
                artifact_id: artifact().artifact_id.to_string(),
                branch: "main".into(),
                edge_version: 1,
                concepts: Vec::new(),
                node_id: None,
            }))
            .await
            .err()
            .expect("invalid corpus clocks must refuse");
        assert_eq!(
            error.data.unwrap()["hylla_error"],
            "invalid-corpus-position"
        );
        assert_eq!(concept_node_count(&server).await, 0);
    }

    #[test]
    fn conversation_errors_preserve_protocol_tags_and_safe_context() {
        use hylla_llm::LlmError;

        let cases = [
            (
                LlmError::InvalidConversation {
                    reason: "private conversation content".into(),
                },
                "invalid LLM conversation",
                serde_json::json!({ "hylla_error": "llm-invalid-conversation" }),
            ),
            (
                LlmError::DuplicateToolCallId {
                    id: "call-duplicate".into(),
                    index: 7,
                },
                "LLM conversation repeated a tool call ID",
                serde_json::json!({
                    "hylla_error": "llm-duplicate-tool-call-id",
                    "id": "call-duplicate",
                    "index": 7,
                }),
            ),
            (
                LlmError::DuplicateToolResult {
                    id: "result-duplicate".into(),
                },
                "LLM conversation repeated a tool result",
                serde_json::json!({
                    "hylla_error": "llm-duplicate-tool-result",
                    "id": "result-duplicate",
                }),
            ),
            (
                LlmError::UnknownToolCall {
                    id: "call-unknown".into(),
                    name: "undeclared-tool".into(),
                },
                "LLM provider called an undeclared tool",
                serde_json::json!({
                    "hylla_error": "llm-unknown-tool-call",
                    "id": "call-unknown",
                    "name": "undeclared-tool",
                }),
            ),
            (
                LlmError::InvalidToolArguments {
                    id: "call-invalid".into(),
                    reason: "private argument content".into(),
                },
                "LLM tool call arguments must be one complete JSON object",
                serde_json::json!({
                    "hylla_error": "llm-invalid-tool-arguments",
                    "id": "call-invalid",
                }),
            ),
        ];
        for (error, message, data) in cases {
            let wire: rmcp::ErrorData = ConceptToolError::Llm(error).into();
            assert_eq!(wire.code, rmcp::model::ErrorCode::INTERNAL_ERROR);
            assert_eq!(wire.message.as_ref(), message);
            assert_eq!(wire.data, Some(data));
        }

        let timeout: rmcp::ErrorData = ConceptToolError::Llm(LlmError::Timeout {
            connect_phase: true,
        })
        .into();
        assert_eq!(
            timeout.data,
            Some(serde_json::json!({
                "hylla_error": "llm-timeout",
                "connect_phase": true,
            }))
        );
        let transport: rmcp::ErrorData =
            ConceptToolError::Llm(LlmError::Transport("connection refused".into())).into();
        assert_eq!(transport.code, rmcp::model::ErrorCode::INTERNAL_ERROR);
        assert_eq!(transport.data, None);
    }

    #[tokio::test]
    async fn empty_prefilter_preserves_unexpressed_sense_ids() {
        let server = server().await;
        let sense = submit_link_sense(
            &server,
            "Unexpressed meaning",
            hylla_concept::SenseSelection::Auto,
        )
        .await;
        let Json(output) = server
            .hylla_submit_concepts_tool(Parameters(SubmitConceptsParams {
                corpus_position: corpus_position_fixture(),
                artifact_id: artifact().artifact_id.to_string(),
                branch: "main".into(),
                edge_version: 1,
                concepts: vec![ConceptRequestParam {
                    name: "Unexpressed meaning".into(),
                    summary: "The grounded meaning without an expressing source".into(),
                    domain: "docs".into(),
                    node_ids: Vec::new(),
                    selection: SenseSelectionParam::Exact {
                        sense_id: sense.to_string(),
                    },
                }],
                node_id: None,
            }))
            .await
            .expect("submit reports an empty unexpressed plan");
        let wire = serde_json::to_value(output.prefilter).expect("serialize reporting consumer");
        assert_eq!(wire["unexpressed"], serde_json::json!([sense.to_string()]));
        assert_eq!(wire["already_queued"], 0);
        assert_eq!(wire["queued"], 0);
        assert_eq!(wire["considered"], 0);
    }

    #[tokio::test]
    async fn empty_prefilter_preserves_already_queued_pair_count() {
        let first = artifact();
        let second = ArtifactRef::new("github.com/hylla-io/other-concepts", "main").unwrap();
        let server = server_seeded(&first, vec![seed_node(&first, "source", true)]).await;
        publish_concept_artifact_fixture(
            server.storage(),
            &second,
            ChangeSet {
                position: artifact_position_fixture(),
                scope: Scope::Artifact(second.clone()),
                evict_file_paths: Vec::new(),
                nodes: vec![seed_node(&second, "source", true)],
                edges: Vec::new(),
            },
        )
        .await;
        let mut senses = Vec::new();
        for (artifact, name) in [(&first, "Interval search"), (&second, "Interval halving")] {
            let outcome = hylla_concept::handlers::submit_selected_concepts(
                server.storage(),
                artifact,
                Snapshot::committed(1).unwrap(),
                artifact_position_fixture(),
                corpus_position_fixture().resolve().unwrap(),
                vec![hylla_concept::handlers::SelectedSubmitConceptRequest {
                    name: name.into(),
                    summary: format!("The grounded meaning of {name}").into(),
                    domain: "docs".into(),
                    node_ids: vec![seed_node(artifact, "source", true).core.id],
                    selection: hylla_concept::SenseSelection::Auto,
                }],
            )
            .await
            .expect("submit an expressed sense")
            .remove(0);
            assert_eq!(outcome.expresses_written, 1);
            senses.push(outcome.sense_id);
        }
        let plan = hylla_concept::handlers::plan_candidates(server.storage(), &senses)
            .await
            .expect("read the real cross-artifact plan");
        assert_eq!(plan.pairs().len(), 1);
        let pair = &plan.pairs()[0];
        server
            .storage()
            .apply(ChangeSet {
                position: corpus_position_fixture().resolve().unwrap(),
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: Vec::new(),
                edges: vec![Edge {
                    from: pair.low().as_node_id().clone(),
                    to: pair.high().as_node_id().clone(),
                    edge_family: EdgeFamily::DependsOn,
                    relation_kind: Some(hylla_concept::handlers::ANALOGY_CANDIDATE.into()),
                    scope: Scope::Corpus,
                    algo_provenance: "prefilter-fixture".into(),
                    confidence: 1.0,
                    confidence_tier: ConfidenceTier::Inferred,
                    veracity: None,
                    span: None,
                    axes: hylla_model::AxisWindows::open(
                        corpus_position_fixture().resolve().unwrap(),
                    )
                    .unwrap(),
                    version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
                }],
            })
            .await
            .expect("persist the already queued pair");
        let Json(output) = server
            .hylla_submit_concepts_tool(Parameters(SubmitConceptsParams {
                corpus_position: corpus_position_fixture(),
                artifact_id: first.artifact_id.to_string(),
                branch: first.branch.to_string(),
                edge_version: 1,
                concepts: vec![ConceptRequestParam {
                    name: "Interval search".into(),
                    summary: "The grounded meaning of Interval search".into(),
                    domain: "docs".into(),
                    node_ids: vec![seed_node(&first, "source", true).core.id.to_string()],
                    selection: SenseSelectionParam::Exact {
                        sense_id: senses[0].to_string(),
                    },
                }],
                node_id: None,
            }))
            .await
            .expect("submit reports the already queued pair");
        let wire = serde_json::to_value(output.prefilter).expect("serialize reporting consumer");
        assert_eq!(wire["already_queued"], 1);
        assert_eq!(wire["unexpressed"], serde_json::json!([]));
        assert_eq!(wire["queued"], 0);
        assert_eq!(wire["considered"], 0);
    }

    #[test]
    fn embedding_admission_refusal_has_its_own_internal_wire_tag() {
        let wire: rmcp::ErrorData = ConceptToolError::Llm(hylla_llm::LlmError::EmbeddingAdmission(
            hylla_llm::EmbeddingHookError::AdmissionRefused,
        ))
        .into();
        assert_eq!(wire.code, rmcp::model::ErrorCode::INTERNAL_ERROR);
        assert_eq!(
            wire.data.unwrap()["hylla_error"],
            "embedding-admission-refused"
        );
        assert!(wire.message.contains("embedding request admission refused"));
    }

    #[test]
    fn embedding_observer_failure_retains_report_and_has_its_own_wire_tag() {
        let report = hylla_llm::EmbeddingRequestReport {
            http_requests: 1,
            input_count: 2,
            elapsed: std::time::Duration::from_millis(3),
            status: Some(429),
            usage: None,
            outcome: hylla_llm::EmbeddingRequestOutcome::Status,
        };
        let error = hylla_llm::LlmError::EmbeddingObserver {
            error: hylla_llm::EmbeddingHookError::ObserverFailed,
            report: Box::new(report),
            source: Some(Box::new(hylla_llm::LlmError::Status {
                status: 429,
                body: "external provider detail".into(),
            })),
        };
        let expected = error.to_string();
        let wire: rmcp::ErrorData = ConceptToolError::Llm(error).into();
        assert_eq!(wire.code, rmcp::model::ErrorCode::INTERNAL_ERROR);
        assert_eq!(
            wire.data.unwrap()["hylla_error"],
            "embedding-observer-failed"
        );
        assert_eq!(wire.message.as_ref(), expected);
        assert!(wire.message.contains("429"));
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/mcp-concepts-fixture", "main").unwrap()
    }

    /// A settings store holding the SHIPPED rows, seeded through the production
    /// pass — so a test that renders a prompt renders the body a fresh install
    /// actually has, never one the test wrote for itself.
    async fn seeded_settings() -> hylla_settings::SettingsDb {
        let db = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("open settings.db");
        hylla_workflow::seed_shipped_defaults(&db)
            .await
            .expect("seed the shipped defaults");
        db
    }

    async fn server() -> HyllaServer {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let artifact = artifact();
        publish_concept_artifact_fixture(
            &storage,
            &artifact,
            ChangeSet {
                position: artifact_position_fixture(),
                scope: Scope::Artifact(artifact.clone()),
                evict_file_paths: Vec::new(),
                nodes: Vec::new(),
                edges: Vec::new(),
            },
        )
        .await;
        HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_settings(seeded_settings().await)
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
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            axes: hylla_model::AxisWindows::open(artifact_position_fixture()).unwrap(),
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
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        publish_concept_artifact_fixture(
            &storage,
            artifact,
            ChangeSet {
                position: artifact_position_fixture(),
                scope: Scope::Artifact(artifact.clone()),
                evict_file_paths: Vec::new(),
                nodes,
                edges: Vec::new(),
            },
        )
        .await;
        HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
    }

    fn extract_ready_params(artifact: &ArtifactRef, pin: &str) -> ConceptExtractReadyParams {
        ConceptExtractReadyParams {
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            version_pin: Some(pin.into()),
            version_range: None,
        }
    }

    fn mark_done_params(artifact: &ArtifactRef) -> ConceptExtractMarkDoneParams {
        ConceptExtractMarkDoneParams {
            corpus_position: corpus_position_fixture(),
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
        }
    }

    fn concept_param(
        name: &str,
        node_id: &NodeId,
        selection: SenseSelectionParam,
    ) -> ConceptRequestParam {
        ConceptRequestParam {
            name: name.into(),
            summary: format!("A grounded explanation of {name} across domains."),
            domain: "rust-source".into(),
            node_ids: vec![node_id.to_string()],
            selection,
        }
    }

    fn submit_params(
        artifact: &ArtifactRef,
        edge_version: i64,
        concepts: Vec<ConceptRequestParam>,
    ) -> SubmitConceptsParams {
        SubmitConceptsParams {
            corpus_position: corpus_position_fixture(),
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            edge_version,
            concepts,
            node_id: None,
        }
    }

    async fn concept_node_count(server: &HyllaServer) -> usize {
        let mut nodes = server.storage().nodes(NodeQuery {
            scope: Some(Scope::Corpus),
            ..Default::default()
        });
        let mut count = 0;
        while let Some(node) = nodes.next().await {
            if node.expect("concept node read").core.kind.as_str() == "concept.Concept" {
                count += 1;
            }
        }
        count
    }

    async fn expresses_edge_count(server: &HyllaServer, artifact: &ArtifactRef) -> usize {
        let mut edges = server.storage().edges(EdgeQuery {
            scope: Some(Scope::Artifact(artifact.clone())),
            kinds: Vec::new(),
            from: None,
            to: None,
            snapshot: None,
            axes: None,
        });
        let mut count = 0;
        while let Some(edge) = edges.next().await {
            if edge.expect("expresses edge read").relation_kind.as_deref() == Some("expresses") {
                count += 1;
            }
        }
        count
    }

    #[test]
    fn selection_wire_modes_are_explicit_and_omission_is_schema_optional_auto() {
        let omitted: ConceptRequestParam = serde_json::from_value(serde_json::json!({
            "name": "Closure",
            "summary": "A grounded explanation of closure.",
            "domain": "rust-source",
            "node_ids": ["github.com/me/repo@main/a.rs"]
        }))
        .expect("omitted selection defaults to Auto");
        assert_eq!(omitted.selection, SenseSelectionParam::Auto {});

        let explicit_auto: ConceptRequestParam = serde_json::from_value(serde_json::json!({
            "name": "Closure",
            "summary": "A grounded explanation of closure.",
            "domain": "rust-source",
            "node_ids": [],
            "selection": {"mode": "auto"}
        }))
        .expect("explicit auto mode");
        assert_eq!(explicit_auto.selection, SenseSelectionParam::Auto {});

        let exact: ConceptRequestParam = serde_json::from_value(serde_json::json!({
            "name": "Closure",
            "summary": "A grounded explanation of closure.",
            "domain": "rust-source",
            "node_ids": [],
            "selection": {
                "mode": "exact",
                "sense_id": "__corpus__@concepts/closure"
            }
        }))
        .expect("named exact mode");
        assert_eq!(
            exact.selection,
            SenseSelectionParam::Exact {
                sense_id: "__corpus__@concepts/closure".into()
            }
        );

        let new: ConceptRequestParam = serde_json::from_value(serde_json::json!({
            "name": "Closure",
            "summary": "A grounded explanation of closure.",
            "domain": "rust-source",
            "node_ids": [],
            "selection": {
                "mode": "new",
                "mint_key": "00000000-0000-4000-8000-000000000001"
            }
        }))
        .expect("named new mode");
        assert_eq!(
            new.selection,
            SenseSelectionParam::New {
                mint_key: "00000000-0000-4000-8000-000000000001".into()
            }
        );

        let schema =
            serde_json::to_value(schemars::schema_for!(ConceptRequestParam)).expect("schema JSON");
        let required = schema["required"].as_array().expect("required fields");
        assert!(
            !required
                .iter()
                .any(|field| field.as_str() == Some("selection")),
            "selection omission must remain schema-valid Auto"
        );
    }

    #[test]
    fn selection_wire_rejects_null_unknown_mixed_and_extra_fields() {
        let base = serde_json::json!({
            "name": "Closure",
            "summary": "A grounded explanation of closure.",
            "domain": "rust-source",
            "node_ids": []
        });
        for invalid in [
            serde_json::Value::Null,
            serde_json::json!({"mode": "unknown"}),
            serde_json::json!({
                "mode": "exact",
                "sense_id": "__corpus__@concepts/closure",
                "mint_key": "00000000-0000-4000-8000-000000000001"
            }),
            serde_json::json!({"mode": "auto", "extra": true}),
            serde_json::json!({
                "mode": "new",
                "mint_key": "00000000-0000-4000-8000-000000000001",
                "extra": true
            }),
        ] {
            let mut request = base.clone();
            request["selection"] = invalid.clone();
            assert!(
                serde_json::from_value::<ConceptRequestParam>(request).is_err(),
                "invalid selection shape must fail: {invalid}"
            );
        }

        assert!(
            serde_json::from_value::<SubmitConceptsParams>(serde_json::json!({
                "artifact_id": "github.com/me/repo",
                "branch": "main",
                "corpus_position": {
                    "release_value": 1, "release_scheme": "release_draft",
                    "draft": true, "git_ordinal": null, "ingest_count": 1
                },
                "edge_version": 1,
                "concepts": [],
                "extra": true
            }))
            .is_err(),
            "outer extras must be rejected"
        );
        assert!(
            serde_json::from_value::<SubmitConceptsParams>(serde_json::json!({
                "artifact_id": "github.com/me/repo",
                "branch": "main",
                "corpus_position": {
                    "release_value": 1, "release_scheme": "release_draft",
                    "draft": true, "git_ordinal": null, "ingest_count": 1
                },
                "edge_version": 1,
                "concepts": [{
                    "name": "Closure",
                    "summary": "A grounded explanation of closure.",
                    "domain": "rust-source",
                    "node_ids": [],
                    "nested_extra": true
                }]
            }))
            .is_err(),
            "concept-request extras must be rejected"
        );
    }

    #[test]
    fn link_sense_wire_modes_are_explicit_and_the_card_requires_one() {
        let exact: ConceptCardParam = serde_json::from_value(serde_json::json!({
            "sense": {"mode": "exact", "sense_id": "__corpus__@concepts/closure"},
            "summary": "A grounded explanation of closure.",
            "domain": "rust-source"
        }))
        .expect("named exact mode");
        assert_eq!(
            exact.sense,
            LinkSenseParam::Exact {
                sense_id: "__corpus__@concepts/closure".into()
            }
        );

        let slug: ConceptCardParam = serde_json::from_value(serde_json::json!({
            "sense": {"mode": "slug", "slug": "closure"},
            "summary": "A grounded explanation of closure.",
            "domain": "rust-source"
        }))
        .expect("named slug mode");
        assert_eq!(
            slug.sense,
            LinkSenseParam::Slug {
                slug: "closure".into()
            }
        );

        let schema =
            serde_json::to_value(schemars::schema_for!(ConceptCardParam)).expect("schema JSON");
        let required = schema["required"].as_array().expect("required fields");
        assert!(
            required.iter().any(|field| field.as_str() == Some("sense")),
            "a card must name its sense; there is no default endpoint"
        );
    }

    /// The flat `slug` a card carried before exact senses is a DIFFERENT wire
    /// contract, and it must refuse rather than resolve some default sense.
    #[test]
    fn link_sense_wire_rejects_null_unknown_mixed_extras_and_the_flat_slug() {
        let base = serde_json::json!({
            "summary": "A grounded explanation of closure.",
            "domain": "rust-source"
        });
        for invalid in [
            serde_json::Value::Null,
            serde_json::json!({"mode": "unknown"}),
            serde_json::json!({"mode": "Exact", "sense_id": "__corpus__@concepts/closure"}),
            serde_json::json!({
                "mode": "exact",
                "sense_id": "__corpus__@concepts/closure",
                "slug": "closure"
            }),
            serde_json::json!({"mode": "slug", "slug": "closure", "extra": true}),
            serde_json::json!({"mode": "exact"}),
            serde_json::json!("closure"),
        ] {
            let mut card = base.clone();
            card["sense"] = invalid.clone();
            assert!(
                serde_json::from_value::<ConceptCardParam>(card).is_err(),
                "invalid sense shape must fail: {invalid}"
            );
        }

        // A VALID `sense` alongside the stale flat `slug`, so the only thing
        // left to refuse it is the unknown field. Without the sense the case
        // passes on the missing-sense arm and guards nothing.
        let mut flat = base.clone();
        flat["sense"] = serde_json::json!({"mode": "slug", "slug": "closure"});
        flat["slug"] = serde_json::json!("closure");
        assert!(
            serde_json::from_value::<ConceptCardParam>(flat).is_err(),
            "the pre-exact-sense flat slug card must be refused"
        );
        assert!(
            serde_json::from_value::<ConceptCardParam>(base).is_err(),
            "a card with no sense at all must be refused"
        );
    }

    #[test]
    fn malformed_v1_and_nil_mint_keys_are_invalid_params_with_stable_tag() {
        for mint_key in [
            "not-a-uuid",
            "67e55044-10b1-11f0-9a8a-0242ac120002",
            "00000000-0000-0000-0000-000000000000",
        ] {
            let error = parse_sense_selection(SenseSelectionParam::New {
                mint_key: mint_key.into(),
            })
            .expect_err("only RFC4122 UUIDv4 keys are valid");
            let wire = rmcp::ErrorData::from(error);
            assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS);
            assert_eq!(
                wire.data.expect("stable error data")["hylla_error"],
                "invalid-concept-mint-key"
            );
        }
    }

    #[tokio::test]
    async fn malformed_outside_and_unknown_exact_selections_are_mcp_invalid_params() {
        let artifact = artifact();
        let source = NodeIdBuilder::new(&artifact).segment("source.rs").build();
        let server = server_seeded(&artifact, vec![seed_node(&artifact, "source.rs", false)]).await;
        let outside = source.to_string();
        for sense_id in ["__corpus__@concepts/sense/not-a-uuid".to_owned(), outside] {
            let error = server
                .run_submit_concepts(submit_params(
                    &artifact,
                    1,
                    vec![concept_param(
                        "Exact Failure",
                        &source,
                        SenseSelectionParam::Exact { sense_id },
                    )],
                ))
                .await
                .expect_err("malformed/outside exact id must fail at MCP conversion");
            assert!(matches!(&error, ConceptToolError::InvalidExactSelection(_)));
            let wire = rmcp::ErrorData::from(error);
            assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS);
            let data = wire.data.expect("exact-id tag");
            assert_eq!(data["hylla_error"], "invalid-concept-sense-id");
            assert_eq!(data.as_object().expect("tag object").len(), 1);
        }

        let error = server
            .run_submit_concepts(submit_params(
                &artifact,
                1,
                vec![concept_param(
                    "Unknown Exact",
                    &source,
                    SenseSelectionParam::Exact {
                        sense_id: "__corpus__@concepts/no-such-sense".into(),
                    },
                )],
            ))
            .await
            .expect_err("well-shaped but non-live exact id must fail");
        assert!(matches!(
            &error,
            ConceptToolError::Submit(hylla_concept::handlers::SubmitConceptsError::Resolve(
                hylla_concept::handlers::ResolveSenseError::ExactNotLive { .. }
            ))
        ));
        let wire = rmcp::ErrorData::from(error);
        assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert_eq!(
            wire.data.expect("not-live tag")["hylla_error"],
            "concept-sense-not-live"
        );
        assert_eq!(concept_node_count(&server).await, 0);
        assert_eq!(expresses_edge_count(&server, &artifact).await, 0);
    }

    #[test]
    fn submit_caller_faults_are_tagged_while_corruption_stays_opaque() {
        use hylla_concept::handlers::{ResolveSenseError, SubmitConceptsError};

        let artifact = artifact();
        let outside = NodeIdBuilder::new(&artifact).segment("outside").build();
        let sense_id = hylla_concept::ConceptSenseId::new(super::super::search::parse_node_id(
            "__corpus__@concepts/closure",
        ))
        .unwrap();
        let other_id = hylla_concept::ConceptSenseId::new(super::super::search::parse_node_id(
            "__corpus__@concepts/other",
        ))
        .unwrap();
        let slug = hylla_concept::ConceptSlug::from_raw("closure");
        let invalid_sense_error =
            hylla_concept::ConceptSenseId::new(outside.clone()).expect_err("outside sense id");
        let caller_faults = [
            (
                SubmitConceptsError::Mint(hylla_concept::mint::MintError::Candidate(
                    hylla_concept::CandidateError::EmptyName,
                )),
                "concept-candidate-invalid",
            ),
            (
                SubmitConceptsError::SenseId(invalid_sense_error),
                "invalid-concept-sense-id",
            ),
            (
                SubmitConceptsError::Retired {
                    slug: slug.clone(),
                    sense_id: sense_id.clone(),
                },
                "concept-sense-retired",
            ),
            (
                SubmitConceptsError::ExactSlugMismatch {
                    slug: slug.clone(),
                    requested: other_id.clone(),
                    canonical: sense_id.clone(),
                },
                "concept-sense-slug-mismatch",
            ),
            (
                SubmitConceptsError::MintKeySlugMismatch {
                    sense_id: other_id.clone(),
                    canonical: sense_id.clone(),
                    slug: slug.clone(),
                },
                "concept-mint-key-slug-mismatch",
            ),
            (
                SubmitConceptsError::BatchSenseSlugConflict {
                    sense_id: sense_id.clone(),
                    first_slug: slug.clone(),
                    second_slug: hylla_concept::ConceptSlug::from_raw("other"),
                },
                "concept-batch-sense-conflict",
            ),
            (
                SubmitConceptsError::RetiredMintKey {
                    sense_id: other_id.clone(),
                    slug: slug.clone(),
                },
                "concept-mint-key-retired",
            ),
            (
                SubmitConceptsError::InvalidSourceNode {
                    node_id: outside.clone(),
                    artifact: artifact.clone(),
                },
                "concept-source-invalid",
            ),
            (
                SubmitConceptsError::Resolve(ResolveSenseError::ExactNotLive {
                    sense_id: sense_id.clone(),
                }),
                "concept-sense-not-live",
            ),
        ];
        for (error, tag) in caller_faults {
            let wire = submit_error_data(error);
            assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS);
            let data = wire.data.expect("caller-fault tag");
            assert_eq!(data["hylla_error"], tag);
            assert_eq!(data.as_object().expect("tag object").len(), 1);
        }

        for error in [
            SubmitConceptsError::Resolve(ResolveSenseError::AliasEdgeCardinality {
                alias_id: sense_id.clone(),
                actual: 2,
            }),
            SubmitConceptsError::SelectedNodeMismatch {
                sense_id: sense_id.clone(),
                persisted: slug.clone(),
                expected: hylla_concept::ConceptSlug::from_raw("secret-other"),
            },
        ] {
            let wire = submit_error_data(error);
            assert_eq!(wire.code, rmcp::model::ErrorCode::INTERNAL_ERROR);
            assert_eq!(wire.message, "concept submission failed");
            assert!(wire.data.is_none());
        }
    }

    /// The storage refusal is the only thing that tells the submitting agent
    /// WHAT to do next, so a fixed literal here is a silent cap on the operator
    /// surface. Fixture mirrors the real producer: `reject_working_clobber` in
    /// `hylla-storage-sqlite` builds `CasDrift.detail` as the clobber sentence
    /// plus a `To proceed: {remedy}.` tail rendered from `ClobberRemedy`.
    #[test]
    fn storage_refusal_detail_reaches_the_wire_verbatim() {
        use hylla_concept::handlers::SubmitConceptsError;

        let sense_id = hylla_concept::ConceptSenseId::new(super::super::search::parse_node_id(
            "__corpus__@concepts/closure",
        ))
        .unwrap();
        let remedy = "resubmit this concept once the GDD session on the artifact has promoted or \
                      been abandoned";
        let refusal = hylla_storage::StorageError::CasDrift {
            id: sense_id.as_node_id().clone(),
            cause: hylla_storage::CasDriftCause::WorkingBandClobber {
                remedy: hylla_storage::ClobberRemedy::ConceptSubmit,
            },
            detail: format!(
                "concept-submit would close a LIVE GDD working open row (version_start 1000001) \
                 into the committed band — a committed apply must not clobber an in-flight edit \
                 (advance_working/promote_working own the working band). To proceed: {remedy}."
            ),
        };
        let rendered = refusal.to_string();
        let wire = submit_error_data(SubmitConceptsError::Storage(refusal));
        assert_eq!(wire.code, rmcp::model::ErrorCode::INTERNAL_ERROR);
        let carrier = wire_detail_text(&wire);
        assert!(
            carrier.contains(&rendered),
            "storage refusal must reach the wire verbatim, got {carrier}"
        );
        assert!(
            carrier.contains("To proceed:"),
            "remedy tail lost: {carrier}"
        );
        assert!(carrier.contains(remedy), "remedy sentence lost: {carrier}");

        let backend = hylla_storage::StorageError::Backend(Box::new(std::io::Error::other(
            "wal segment truncated",
        )));
        let backend_rendered = backend.to_string();
        let control = submit_error_data(SubmitConceptsError::Storage(backend));
        assert_eq!(control.code, rmcp::model::ErrorCode::INTERNAL_ERROR);
        let control_carrier = wire_detail_text(&control);
        assert!(
            control_carrier.contains(&backend_rendered),
            "plain backend refusal must also carry its rendered text, got {control_carrier}"
        );
    }

    /// Resolution is the FIRST storage touch on every submit, so its refusals
    /// are the most reachable ones — and they arrive one wrapper hop away, as
    /// `Resolve(Storage)` rather than `Storage`. Classifying by variant NAME
    /// caps them silently; classifying by what the variant CARRIES does not.
    #[test]
    fn storage_refusal_on_the_resolve_leg_reaches_the_wire_verbatim() {
        use hylla_concept::handlers::{ResolveSenseError, SubmitConceptsError};

        let sense_id = hylla_concept::ConceptSenseId::new(super::super::search::parse_node_id(
            "__corpus__@concepts/closure",
        ))
        .unwrap();
        let remedy = "resubmit this concept once the GDD session on the artifact has promoted or \
                      been abandoned";
        let refusal = hylla_storage::StorageError::CasDrift {
            id: sense_id.as_node_id().clone(),
            cause: hylla_storage::CasDriftCause::WorkingBandClobber {
                remedy: hylla_storage::ClobberRemedy::ConceptSubmit,
            },
            detail: format!("registry load hit a live working row. To proceed: {remedy}."),
        };
        let rendered = refusal.to_string();
        let wire = submit_error_data(SubmitConceptsError::Resolve(ResolveSenseError::Storage(
            refusal,
        )));
        assert_eq!(wire.code, rmcp::model::ErrorCode::INTERNAL_ERROR);
        let carrier = wire_detail_text(&wire);
        assert!(
            carrier.contains(&rendered),
            "resolve-leg storage refusal must reach the wire verbatim, got {carrier}"
        );
        assert!(
            carrier.contains("To proceed:"),
            "remedy tail lost on the resolve leg: {carrier}"
        );

        let not_live = submit_error_data(SubmitConceptsError::Resolve(
            ResolveSenseError::ExactNotLive {
                sense_id: sense_id.clone(),
            },
        ));
        assert_eq!(not_live.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert_eq!(
            not_live.data.expect("caller-fault tag")["hylla_error"],
            "concept-sense-not-live"
        );

        let corruption = submit_error_data(SubmitConceptsError::Resolve(
            ResolveSenseError::DuplicateLiveNode {
                node_id: sense_id.as_node_id().clone(),
            },
        ));
        assert_eq!(corruption.code, rmcp::model::ErrorCode::INTERNAL_ERROR);
        assert_eq!(corruption.message, "concept submission failed");
        assert!(corruption.data.is_none());
    }

    /// Reads the detail out of whichever half of the wire error carries it, so
    /// the oracle asserts the agent CAN see the refusal rather than pinning
    /// which field holds it.
    fn wire_detail_text(wire: &rmcp::ErrorData) -> String {
        match &wire.data {
            Some(data) => format!("{} {data}", wire.message),
            None => wire.message.to_string(),
        }
    }

    #[test]
    fn source_boundary_accepts_root_and_children_without_prefix_collisions() {
        let artifact = artifact();
        let root = NodeIdBuilder::new(&artifact).build();
        let child = NodeIdBuilder::new(&artifact).segment("a.rs").build();
        let mainline =
            ArtifactRef::new(artifact.artifact_id.as_str(), "mainline").expect("mainline");
        let foreign = ArtifactRef::new("github.com/other/repo", "main").expect("foreign");
        assert!(source_id_is_within_artifact(&root, &artifact));
        assert!(source_id_is_within_artifact(&child, &artifact));
        assert!(!source_id_is_within_artifact(
            &NodeIdBuilder::new(&mainline).segment("a.rs").build(),
            &artifact
        ));
        assert!(!source_id_is_within_artifact(
            &NodeIdBuilder::new(&foreign).segment("a.rs").build(),
            &artifact
        ));
        assert!(!source_id_is_within_artifact(
            &super::super::search::parse_node_id("__corpus__@concepts/closure"),
            &artifact
        ));
    }

    #[tokio::test]
    async fn source_validation_accepts_live_root_and_rejects_missing_or_foreign_without_writes() {
        let artifact = artifact();
        let root_id = NodeIdBuilder::new(&artifact).build();
        let mut root_node = seed_node(&artifact, "placeholder", false);
        root_node.core.id = root_id.clone();
        root_node.core.name = "artifact-root".into();
        let rooted = server_seeded(&artifact, vec![root_node]).await;
        let success = rooted
            .run_submit_concepts(submit_params(
                &artifact,
                1,
                vec![concept_param(
                    "Root Concept",
                    &root_id,
                    SenseSelectionParam::Auto {},
                )],
            ))
            .await
            .expect("the model permits a live artifact-root source");
        assert_eq!(
            success.outcomes[0].sense_id,
            "__corpus__@concepts/root-concept"
        );
        assert_eq!(concept_node_count(&rooted).await, 1);
        assert_eq!(expresses_edge_count(&rooted, &artifact).await, 1);

        let server = server().await;
        let missing = NodeIdBuilder::new(&artifact).segment("missing.rs").build();
        let concepts_before = concept_node_count(&server).await;
        let edges_before = expresses_edge_count(&server, &artifact).await;
        let missing_error = server
            .run_submit_concepts(submit_params(
                &artifact,
                1,
                vec![concept_param(
                    "Missing Source",
                    &missing,
                    SenseSelectionParam::Auto {},
                )],
            ))
            .await
            .expect_err("same-artifact source still must be live");
        assert!(matches!(
            &missing_error,
            ConceptToolError::Submit(
                hylla_concept::handlers::SubmitConceptsError::InvalidSourceNode { .. }
            )
        ));
        let missing_wire = rmcp::ErrorData::from(missing_error);
        assert_eq!(missing_wire.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert_eq!(
            missing_wire.data.expect("source tag")["hylla_error"],
            "concept-source-invalid"
        );
        assert_eq!(concept_node_count(&server).await, concepts_before);
        assert_eq!(expresses_edge_count(&server, &artifact).await, edges_before);

        let foreign = ArtifactRef::new("github.com/other/repo", "main").unwrap();
        let wrong_branch =
            ArtifactRef::new(artifact.artifact_id.as_str(), "dev").expect("dev branch");
        let mainline =
            ArtifactRef::new(artifact.artifact_id.as_str(), "mainline").expect("mainline");
        let invalid_sources = [
            super::super::search::parse_node_id("__corpus__@concepts/closure"),
            NodeIdBuilder::new(&foreign).segment("f.rs").build(),
            NodeIdBuilder::new(&wrong_branch).segment("f.rs").build(),
            NodeIdBuilder::new(&mainline).segment("f.rs").build(),
        ];
        for source_id in invalid_sources {
            let concepts_before = concept_node_count(&server).await;
            let edges_before = expresses_edge_count(&server, &artifact).await;
            let error = server
                .run_submit_concepts(submit_params(
                    &artifact,
                    1,
                    vec![concept_param(
                        "Boundary Rejected",
                        &source_id,
                        SenseSelectionParam::Auto {},
                    )],
                ))
                .await
                .expect_err("structurally foreign source must be rejected");
            assert!(matches!(
                &error,
                ConceptToolError::SourceOutsideArtifact { .. }
            ));
            let wire = rmcp::ErrorData::from(error);
            assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS);
            let data = wire.data.expect("source tag");
            assert_eq!(data["hylla_error"], "concept-source-invalid");
            assert_eq!(
                data.as_object().expect("tag object").len(),
                1,
                "caller-fault data must not leak graph facts"
            );
            assert_eq!(concept_node_count(&server).await, concepts_before);
            assert_eq!(expresses_edge_count(&server, &artifact).await, edges_before);
        }
    }

    #[tokio::test]
    async fn concept_kind_gate_precedes_selection_and_source_parsing() {
        let artifact = artifact();
        let mut binding = ScopeBinding::unrestricted();
        binding.kinds_deny.insert("concept.Concept".to_owned());
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let server = HyllaServer::new(binding, Arc::new(storage));
        let corpus_source = super::super::search::parse_node_id("__corpus__@concepts/not-a-source");
        let error = server
            .run_submit_concepts(submit_params(
                &artifact,
                1,
                vec![concept_param(
                    "Denied",
                    &corpus_source,
                    SenseSelectionParam::New {
                        mint_key: "not-a-uuid".into(),
                    },
                )],
            ))
            .await
            .expect_err("kind denial must win before malformed wire conversion");
        assert!(matches!(
            error,
            ConceptToolError::Authority(super::super::search::ToolError::Scope(
                crate::McpError::OutOfScopeWrite { .. }
            ))
        ));
        assert_eq!(concept_node_count(&server).await, 0);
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
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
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
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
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
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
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
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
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
                corpus_position: corpus_position_fixture(),
                artifact_id: artifact_b.artifact_id.to_string(),
                branch: artifact_b.branch.to_string(),
                edge_version: 1,
                concepts: vec![ConceptRequestParam {
                    name: "Binary Search".into(),
                    summary: "A search algorithm over sorted collections.".into(),
                    domain: "rust-source".into(),
                    node_ids: vec![expressing_node.to_string()],
                    selection: SenseSelectionParam::New {
                        mint_key: "not-a-uuid".into(),
                    },
                }],
                node_id: None,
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

        let unpinned = server
            .run_concept_extract_ready(ConceptExtractReadyParams {
                version_pin: None,
                ..extract_ready_params(&artifact, "@LATEST")
            })
            .await
            .expect("extract_ready unpinned (DL-257)");
        assert_eq!(
            (unpinned.ready, unpinned.summary_frontier_remaining),
            (out.ready, out.summary_frontier_remaining),
            "no pin answers exactly as @LATEST"
        );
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
        let expressing_node = NodeIdBuilder::new(&artifact).segment("bsearch.rs").build();
        let server =
            server_seeded(&artifact, vec![seed_node(&artifact, "bsearch.rs", false)]).await;

        let out = server
            .run_submit_concepts(SubmitConceptsParams {
                corpus_position: corpus_position_fixture(),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                edge_version: 1,
                concepts: vec![ConceptRequestParam {
                    name: "Binary Search".into(),
                    summary: "A search algorithm over sorted collections.".into(),
                    domain: "rust-source".into(),
                    node_ids: vec![expressing_node.to_string()],
                    selection: SenseSelectionParam::Auto {},
                }],
                node_id: None,
            })
            .await
            .expect("submit_concepts");

        assert_eq!(out.outcomes.len(), 1);
        assert_eq!(out.outcomes[0].slug, "binary-search");
        assert_eq!(
            out.outcomes[0].sense_id,
            "__corpus__@concepts/binary-search"
        );
        assert!(out.outcomes[0].created);
        assert_eq!(out.outcomes[0].expresses_written, 1);
    }

    #[tokio::test]
    async fn selected_submit_supports_homonyms_atomic_ambiguity_exact_alias_and_retry() {
        let artifact = artifact();
        let source_segments = ["new-a", "new-b", "auto", "exact", "alias", "retry"];
        let server = server_seeded(
            &artifact,
            source_segments
                .iter()
                .map(|segment| seed_node(&artifact, segment, false))
                .collect(),
        )
        .await;
        let source = |segment: &str| NodeIdBuilder::new(&artifact).segment(segment).build();
        let first_key = "00000000-0000-4000-8000-000000000101";
        let second_key = "00000000-0000-4000-8000-000000000102";
        let first_id =
            hylla_concept::ConceptSenseId::from_mint_key(uuid::Uuid::parse_str(first_key).unwrap())
                .unwrap();
        let second_id = hylla_concept::ConceptSenseId::from_mint_key(
            uuid::Uuid::parse_str(second_key).unwrap(),
        )
        .unwrap();

        let first = server
            .run_submit_concepts(submit_params(
                &artifact,
                1,
                vec![concept_param(
                    "Closure",
                    &source("new-a"),
                    SenseSelectionParam::New {
                        mint_key: first_key.into(),
                    },
                )],
            ))
            .await
            .expect("first explicit homonym");
        let second = server
            .run_submit_concepts(submit_params(
                &artifact,
                1,
                vec![concept_param(
                    "Closure",
                    &source("new-b"),
                    SenseSelectionParam::New {
                        mint_key: second_key.into(),
                    },
                )],
            ))
            .await
            .expect("second explicit homonym");
        assert!(first.outcomes[0].created);
        assert!(second.outcomes[0].created);
        assert_eq!(first.outcomes[0].sense_id, first_id.as_str());
        assert_eq!(second.outcomes[0].sense_id, second_id.as_str());

        let concepts_before = concept_node_count(&server).await;
        let edges_before = expresses_edge_count(&server, &artifact).await;
        let ambiguous = server
            .run_submit_concepts(submit_params(
                &artifact,
                1,
                vec![concept_param(
                    "Closure",
                    &source("auto"),
                    SenseSelectionParam::Auto {},
                )],
            ))
            .await
            .expect_err("Auto must reject two exact homonyms");
        assert_eq!(concept_node_count(&server).await, concepts_before);
        assert_eq!(expresses_edge_count(&server, &artifact).await, edges_before);

        let wire = rmcp::ErrorData::from(ambiguous);
        assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        let data = wire.data.expect("structured ambiguity");
        assert_eq!(data["hylla_error"], "concept-sense-ambiguous");
        assert_eq!(data["slug"], "closure");
        let candidates = data["candidates"].as_array().expect("candidate array");
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0]["sense_id"], first_id.as_str());
        assert_eq!(candidates[1]["sense_id"], second_id.as_str());
        for candidate in candidates {
            let object = candidate.as_object().expect("candidate object");
            assert_eq!(object.len(), 3);
            assert!(object.contains_key("sense_id"));
            assert!(object.contains_key("slug"));
            assert!(object.contains_key("summary"));
        }

        let exact = server
            .run_submit_concepts(submit_params(
                &artifact,
                1,
                vec![concept_param(
                    "Closure",
                    &source("exact"),
                    SenseSelectionParam::Exact {
                        sense_id: first_id.as_str().into(),
                    },
                )],
            ))
            .await
            .expect("exact canonical selection");
        assert_eq!(exact.outcomes[0].sense_id, first_id.as_str());
        assert!(!exact.outcomes[0].created);

        let alias_id = hylla_concept::ConceptSenseId::from_mint_key(
            uuid::Uuid::parse_str("00000000-0000-4000-8000-000000000103").unwrap(),
        )
        .unwrap();
        server
            .storage()
            .apply(ChangeSet {
                position: corpus_position_fixture().resolve().unwrap(),
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![Node {
                    core: NodeCore {
                        id: alias_id.as_node_id().clone(),
                        scope: Scope::Corpus,
                        kind: "concept.ConceptAlias".into(),
                        name: "closure".into(),
                        locator: None,
                        content: Some(first_id.as_str().to_owned()),
                        veracity: None,
                        embedding_rejected: false,
                        external_calls: Vec::new(),
                        split_label: None,
                        structural_only: false,
                    },
                    axes: hylla_model::AxisWindows::open(
                        corpus_position_fixture().resolve().unwrap(),
                    )
                    .unwrap(),
                    version: SnapshotWindow::open(Snapshot::committed(2).unwrap()),
                    enrichment: None,
                }],
                edges: vec![Edge {
                    from: alias_id.as_node_id().clone(),
                    to: first_id.as_node_id().clone(),
                    edge_family: EdgeFamily::DependsOn,
                    relation_kind: Some("alias-of".into()),
                    scope: Scope::Corpus,
                    algo_provenance: "concept-refine@v1".into(),
                    confidence: 1.0,
                    confidence_tier: ConfidenceTier::Extracted,
                    veracity: None,
                    span: None,
                    axes: hylla_model::AxisWindows::open(
                        corpus_position_fixture().resolve().unwrap(),
                    )
                    .unwrap(),
                    version: SnapshotWindow::open(Snapshot::committed(2).unwrap()),
                }],
            })
            .await
            .expect("seed exact alias");
        let through_alias = server
            .run_submit_concepts(submit_params(
                &artifact,
                1,
                vec![concept_param(
                    "Closure",
                    &source("alias"),
                    SenseSelectionParam::Exact {
                        sense_id: alias_id.as_str().into(),
                    },
                )],
            ))
            .await
            .expect("exact alias selection");
        assert_eq!(through_alias.outcomes[0].sense_id, first_id.as_str());

        let retry = server
            .run_submit_concepts(submit_params(
                &artifact,
                1,
                vec![concept_param(
                    "Closure",
                    &source("retry"),
                    SenseSelectionParam::New {
                        mint_key: first_key.into(),
                    },
                )],
            ))
            .await
            .expect("same caller key retry");
        assert_eq!(retry.outcomes[0].sense_id, first_id.as_str());
        assert!(!retry.outcomes[0].created);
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
        let expressing_node = NodeIdBuilder::new(&artifact).segment("bsearch.rs").build();
        let server =
            server_seeded(&artifact, vec![seed_node(&artifact, "bsearch.rs", false)]).await;

        server
            .run_submit_concepts(SubmitConceptsParams {
                corpus_position: corpus_position_fixture(),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                edge_version: 1,
                concepts: vec![ConceptRequestParam {
                    name: "Binary Search".into(),
                    summary: "A search algorithm over sorted collections.".into(),
                    domain: "rust-source".into(),
                    node_ids: vec![expressing_node.to_string()],
                    selection: SenseSelectionParam::Auto {},
                }],
                node_id: None,
            })
            .await
            .expect("submit_concepts");

        let mut edges = server.storage().edges(EdgeQuery {
            scope: Some(Scope::Artifact(artifact.clone())),
            kinds: Vec::new(),
            from: None,
            to: None,
            snapshot: None,
            axes: None,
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
    async fn submit_concepts_edge_band_errors_beat_malformed_selection_and_foreign_source() {
        let artifact = artifact();
        let server = server().await;
        let foreign_artifact =
            ArtifactRef::new("github.com/foreign/repo", "main").expect("valid artifact");
        let foreign_node = NodeIdBuilder::new(&foreign_artifact)
            .segment("x.rs")
            .build();

        for (edge_version, selection) in [
            (
                -1,
                SenseSelectionParam::Exact {
                    sense_id: "not-a-sense".into(),
                },
            ),
            (
                i64::MAX,
                SenseSelectionParam::New {
                    mint_key: "not-a-uuid".into(),
                },
            ),
        ] {
            let concepts_before = concept_node_count(&server).await;
            let edges_before = expresses_edge_count(&server, &artifact).await;
            let error = server
                .run_submit_concepts(submit_params(
                    &artifact,
                    edge_version,
                    vec![concept_param("Collision", &foreign_node, selection)],
                ))
                .await
                .expect_err("invalid edge_version must be rejected");
            assert!(matches!(&error, ConceptToolError::SnapshotDerive(_)));
            let wire = rmcp::ErrorData::from(error);
            assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS);
            assert_eq!(
                wire.data.expect("snapshot tag")["hylla_error"],
                "invalid-edge-version"
            );
            assert_eq!(concept_node_count(&server).await, concepts_before);
            assert_eq!(expresses_edge_count(&server, &artifact).await, edges_before);
        }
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
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        publish_concept_artifact_fixture(
            &storage,
            &artifact,
            ChangeSet {
                position: artifact_position_fixture(),
                scope: Scope::Artifact(artifact.clone()),
                evict_file_paths: Vec::new(),
                nodes: vec![seed_node(&artifact, "f.rs", false)],
                edges: Vec::new(),
            },
        )
        .await;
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
        let node_id = NodeIdBuilder::new(&artifact).segment("f.rs").build();
        let req = |edge_version: i64| SubmitConceptsParams {
            corpus_position: corpus_position_fixture(),
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            edge_version,
            concepts: vec![ConceptRequestParam {
                name: "Binary Search".into(),
                summary: "A search algorithm over sorted collections.".into(),
                domain: "rust-source".into(),
                node_ids: vec![node_id.to_string()],
                selection: SenseSelectionParam::Auto {},
            }],
            node_id: None,
        };

        // band == ceiling → passes and mints.
        let ok = server
            .run_submit_concepts(req(1))
            .await
            .expect("a bound submit at the pinned ceiling passes");
        assert!(ok.outcomes[0].created);

        let concepts_before = concept_node_count(&server).await;
        let edges_before = expresses_edge_count(&server, &artifact).await;
        let foreign_artifact =
            ArtifactRef::new("github.com/foreign/repo", "main").expect("valid artifact");
        let foreign_node = NodeIdBuilder::new(&foreign_artifact)
            .segment("x.rs")
            .build();

        // The ceiling refusal wins over malformed selection and foreign-source errors.
        let err = server
            .run_submit_concepts(submit_params(
                &artifact,
                2,
                vec![concept_param(
                    "Collision",
                    &foreign_node,
                    SenseSelectionParam::New {
                        mint_key: "not-a-uuid".into(),
                    },
                )],
            ))
            .await
            .expect_err("a bound submit past the pinned ceiling must be refused");
        assert!(
            matches!(
                &err,
                ConceptToolError::Authority(super::super::search::ToolError::Scope(
                    crate::McpError::SnapshotBoundExceeded { .. }
                ))
            ),
            "got {err:?}"
        );
        let wire = rmcp::ErrorData::from(err);
        assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert_eq!(
            wire.data.expect("ceiling tag")["hylla_error"],
            "snapshot-bound-exceeded"
        );
        assert_eq!(concept_node_count(&server).await, concepts_before);
        assert_eq!(expresses_edge_count(&server, &artifact).await, edges_before);
    }

    #[tokio::test]
    async fn submit_concepts_unbound_serve_allows_any_edge_version_band() {
        // DL-92 unbound = unchanged: with no binding, an orch call chooses its own
        // band — a high `edge_version` far above HEAD still mints (the write-band
        // ceiling gate only bites a lagom-bound spawn).
        let artifact = artifact();
        let node_id = NodeIdBuilder::new(&artifact).segment("bsearch.rs").build();
        let server =
            server_seeded(&artifact, vec![seed_node(&artifact, "bsearch.rs", false)]).await;

        let out = server
            .run_submit_concepts(SubmitConceptsParams {
                corpus_position: corpus_position_fixture(),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                edge_version: 5,
                concepts: vec![ConceptRequestParam {
                    name: "Binary Search".into(),
                    summary: "A search algorithm over sorted collections.".into(),
                    domain: "rust-source".into(),
                    node_ids: vec![node_id.to_string()],
                    selection: SenseSelectionParam::Auto {},
                }],
                node_id: None,
            })
            .await
            .expect("an unbound serve mints at any band");
        assert!(out.outcomes[0].created);
    }

    #[tokio::test]
    async fn hylla_submit_concepts_converges_a_second_submission_onto_the_same_slug() {
        let artifact = artifact();
        let node_a = NodeIdBuilder::new(&artifact).segment("a.rs").build();
        let node_b = NodeIdBuilder::new(&artifact).segment("b.rs").build();
        let server = server_seeded(
            &artifact,
            vec![
                seed_node(&artifact, "a.rs", false),
                seed_node(&artifact, "b.rs", false),
            ],
        )
        .await;

        let request = |name: &str, node_id: String| SubmitConceptsParams {
            corpus_position: corpus_position_fixture(),
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            edge_version: 1,
            concepts: vec![ConceptRequestParam {
                name: name.into(),
                summary: "A search algorithm over sorted collections.".into(),
                domain: "rust-source".into(),
                node_ids: vec![node_id],
                selection: SenseSelectionParam::Auto {},
            }],
            node_id: None,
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

    /// ORACLE: the pairwise judge's body is a DECLARED row. Editing it replaces
    /// the prompt the judge would send, IN FULL.
    ///
    /// FULL EQUALITY, never containment: a substring check passes while a stale
    /// body survives beside the new one — the exact state a second, compiled
    /// registry produces.
    #[tokio::test]
    async fn editing_the_seeded_judge_body_replaces_the_rendered_prompt_in_full() {
        let server = server().await;
        let key = shipped_judge_key();
        let group = hylla_settings::ProfileName::parse(&key.group).expect("group parses");

        // PRECONDITION: seeding supplied the body, and resolution renders that
        // body — so the post-edit assertion is evidence about the EDIT.
        let seeded = server
            .settings
            .as_ref()
            .expect("settings wired")
            .prompt_get(&group, &key.node_type, &key.action)
            .await
            .expect("seeding supplies the judge body as a declared row");
        let before = server
            .declared_template(&key)
            .await
            .expect("the seeded body resolves")
            .render("CARD-PAYLOAD");
        assert_eq!(
            before,
            hylla_llm::fence::render_body(&seeded.template, "CARD-PAYLOAD"),
            "the rendered prompt must be the seeded body in full"
        );

        // The replacement, assembled from parts so it shares no expression with
        // the expectation below.
        let opening = "WHY THE FENCE: editor-facing, never rendered.";
        let task = "Your task: say whether the two fenced concepts rhyme.";
        let edited = format!(
            "{opening}\n⟦HYLLA_CLAUSE⟧{task}\n⟪HYLLA_DATA⟫\n⟦HYLLA_CONTENT⟧\n⟪/HYLLA_DATA⟫"
        );
        server
            .settings
            .as_ref()
            .expect("settings wired")
            .prompt_upsert(&[], &group, &key.node_type, &key.action, &edited)
            .await
            .expect("replace the seeded body");

        let after = server
            .declared_template(&key)
            .await
            .expect("the edited body resolves")
            .render("CARD-PAYLOAD");
        assert_eq!(
            after,
            "Your task: say whether the two fenced concepts rhyme.\n\
             ⟪HYLLA_DATA⟫\n\
             CARD-PAYLOAD\n\
             ⟪/HYLLA_DATA⟫",
            "the rendered prompt must be the edited body in full, not merely contain it"
        );
        assert_ne!(after, before, "a stale body must not survive the edit");
    }

    /// A declared key nobody filed a body under is a LOUD refusal naming the
    /// coordinate that missed — never another key's body, and never a compiled
    /// one (SPEC `INV-101`).
    #[tokio::test]
    async fn an_undeclared_judge_key_fails_loud_naming_the_coordinate() {
        let server = server().await;
        let err = server
            .declared_template(&PromptKeyParam {
                group: hylla_settings::DEFAULT_PROFILE.as_str().to_string(),
                node_type: "concept".into(),
                action: "an-action-nobody-declared".into(),
            })
            .await
            .expect_err("an undeclared action must refuse");

        match err {
            ConceptToolError::Settings(hylla_settings::SettingsError::PromptNotFound {
                prompt_group,
                node_type,
                action,
            }) => {
                assert_eq!(prompt_group.as_str(), "default");
                assert_eq!(node_type, "concept");
                assert_eq!(action, "an-action-nobody-declared");
            }
            other => panic!("expected PromptNotFound, got {other:?}"),
        }
    }

    /// With no settings store wired there is no body at all, and Hylla ships
    /// none to fall back to. The refusal names the coordinate so an operator
    /// knows which declaration the server could not reach.
    #[tokio::test]
    async fn an_unwired_settings_store_refuses_rather_than_compiling_a_body_in() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let bare = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let err = bare
            .declared_template(&shipped_judge_key())
            .await
            .expect_err("an unwired store must refuse");

        match err {
            ConceptToolError::DeclaredPromptStoreNotConfigured {
                group,
                node_type,
                action,
            } => {
                assert_eq!(group, "default");
                assert_eq!(node_type, "concept");
                assert_eq!(action, "analogy_judge");
            }
            other => panic!("expected DeclaredPromptStoreNotConfigured, got {other:?}"),
        }
    }

    /// The prefilter keeps as many pairs as the thresholds row's `budget`
    /// says, read on every call: the same three cross-domain cards (three
    /// pairs, all clearing the embed threshold) are cut to one pair under a
    /// row declaring 1 and kept whole under a row declaring 10, with the judge
    /// called once per kept pair.
    #[tokio::test]
    async fn the_link_run_keeps_as_many_pairs_as_the_declared_row_budget() {
        let embed = hylla_test_support::fixture_server::spawn_echo_embeddings_server(8);
        let verdict = br#"{"choices":[{"message":{"content":"{\"analogous\":false,\"confidence\":0.9,\"rationale\":\"r\"}"}}]}"#;
        let (judge, seen) = hylla_test_support::fixture_server::spawn_recording_fixture_server(
            200,
            verdict.to_vec(),
        );
        let rows = |budget: u32| {
            with(
                link_rows(&format!("{embed}/v1"), &judge, 30_000),
                hylla_config::CONCEPT_ANALOGY_POLICY_KEY,
                "budget",
                serde_json::json!(budget),
            )
        };
        let three_cards = || {
            let mut params = linkable_params();
            params.concepts.push(ConceptCardParam {
                sense: LinkSenseParam::Slug {
                    slug: "interval-halving".into(),
                },
                summary: "a halving of an interval".into(),
                domain: "math-notes".into(),
            });
            params
        };

        let mut judged = Vec::new();
        for budget in [1, 10] {
            let server = declared(&rows(budget)).await;
            seed_linkable_senses(&server).await;
            submit_link_sense(
                &server,
                "Interval Halving",
                hylla_concept::SenseSelection::Auto,
            )
            .await;
            let out = server
                .run_link_corpus(three_cards())
                .await
                .unwrap_or_else(|e| panic!("budget {budget}: {e}"));
            judged.push((
                budget,
                out.prefilter_considered,
                out.prefilter_truncated,
                seen.lock().expect("recorder log").len(),
            ));
        }
        assert_eq!(judged, vec![(1, 3, true, 1), (10, 3, false, 4)]);
    }

    type Rows = Vec<(String, serde_json::Value)>;

    /// An authless provider row with the declared request AND connect bound.
    fn provider_row(base_url: &str, timeout_ms: u64) -> serde_json::Value {
        serde_json::json!({
            "base_url": base_url,
            "auth_mode": "none",
            "timeout_ms": timeout_ms,
            "connect_timeout_ms": timeout_ms,
        })
    }

    /// Every settings row a link run reads, as the user would declare them:
    /// a well-formed embedding model with every guard field, the judge model
    /// (declaring no effort, so the default request carries none), the two
    /// providers pointed at `embed_url`/`judge_url`, and thresholds for both
    /// models.
    fn link_rows(embed_url: &str, judge_url: &str, timeout_ms: u64) -> Rows {
        vec![
            (
                "models.embed_model".into(),
                serde_json::json!({
                    "model": "text-embedding-3-small",
                    "max_input_tokens": 8192,
                    "tokenizer": "cl100k_base",
                    "fallback_policy": "reject",
                    "max_batch_tokens": 300_000,
                    "max_batch_items": 2048,
                }),
            ),
            (
                "models.judge_algo".into(),
                serde_json::json!({"model": "judge-model"}),
            ),
            (
                "providers.embed".into(),
                provider_row(embed_url, timeout_ms),
            ),
            (
                "providers.judge".into(),
                provider_row(judge_url, timeout_ms),
            ),
            (
                hylla_config::CONCEPT_ANALOGY_POLICY_KEY.into(),
                serde_json::json!({
                    "thresholds": {
                        "text-embedding-3-small": {"embed": 0.5, "judge": 0.5},
                        "judge-model": {"embed": 0.5, "judge": 0.5},
                    },
                    "budget": 10,
                }),
            ),
        ]
    }

    /// [`link_rows`] pointed at a port nothing serves.
    fn dead_rows() -> Rows {
        link_rows("http://127.0.0.1:1", "http://127.0.0.1:1", 30_000)
    }

    /// `rows` with `field` of row `key` set to `value`; `null` removes it.
    fn with(mut rows: Rows, key: &str, field: &str, value: serde_json::Value) -> Rows {
        let row = rows
            .iter_mut()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
            .unwrap_or_else(|| panic!("no row {key}"));
        let fields = row.as_object_mut().expect("an object row");
        if value.is_null() {
            fields.remove(field);
        } else {
            fields.insert(field.to_owned(), value);
        }
        rows
    }

    /// Writes `rows` into `server`'s settings store, as Settings would.
    async fn declare(server: &HyllaServer, rows: &Rows) {
        let db = server.settings.as_ref().expect("a settings store");
        for (key, value) in rows {
            db.setting_set(key, value).await.expect("declare a row");
        }
    }

    /// A seeded server holding `rows`.
    async fn declared(rows: &Rows) -> HyllaServer {
        let server = server().await;
        declare(&server, rows).await;
        server
    }

    /// A cascade over `rows` alone: no shipped definitions, so a value the
    /// rows leave out stays undeclared.
    fn rows_cascade(rows: Rows) -> hylla_config::Cascade {
        let mut cascade = hylla_config::Cascade::new();
        cascade.push(hylla_config::settings_row_layer(rows).expect("rows read"));
        cascade
    }

    #[test]
    fn batch_limits_trace_to_the_declared_embed_algo_leaf_never_a_literal() {
        // THE oracle: values found nowhere in this crate's Rust, declared under the
        // embed algo, with a DIFFERENT pair declared under the ingest algo. A
        // compiled constant, or a read of the wrong `models.<algo>` entry, cannot
        // reproduce them.
        let cascade = rows_cascade(vec![
            (
                "models.embed_content".into(),
                serde_json::json!({"model": "ingest", "max_batch_tokens": 111, "max_batch_items": 3}),
            ),
            (
                "models.embed_concepts".into(),
                serde_json::json!({"model": "m", "max_input_tokens": 8192,
                    "tokenizer": "cl100k_base", "fallback_policy": "reject",
                    "max_batch_tokens": 4242, "max_batch_items": 7}),
            ),
        ]);
        let (guard, _, _) = build_embed_guard(&cascade, "embed_concepts", "run-b8", 1)
            .expect("declaration resolves");

        assert_eq!(guard.config.batch.max_batch_tokens.get(), 4242);
        assert_eq!(
            guard.config.batch.max_batch_items.map(NonZeroUsize::get),
            Some(7)
        );
    }

    #[test]
    fn an_algo_independent_batch_layer_answers_when_the_leaf_declares_none() {
        // The shipped definition is a DECLARATION the operator supplies through the
        // same cascade, not a compiled fallback: absent leaf, present layer.
        let cascade = rows_cascade(vec![
            (
                "embeddings.batch".into(),
                serde_json::json!({"max_batch_tokens": 555, "max_batch_items": 9}),
            ),
            (
                "models.embed_concepts".into(),
                serde_json::json!({"model": "m", "max_input_tokens": 8192,
                    "tokenizer": "cl100k_base", "fallback_policy": "reject"}),
            ),
        ]);
        let (guard, _, _) =
            build_embed_guard(&cascade, "embed_concepts", "run-b8", 1).expect("definition answers");

        assert_eq!(guard.config.batch.max_batch_tokens.get(), 555);
        assert_eq!(
            guard.config.batch.max_batch_items.map(NonZeroUsize::get),
            Some(9)
        );
    }

    #[test]
    fn no_declared_batch_budget_is_a_loud_missing_key_never_an_unlimited_request() {
        let cascade = rows_cascade(vec![(
            "models.embed_concepts".into(),
            serde_json::json!({"model": "m", "max_input_tokens": 8192,
                "tokenizer": "cl100k_base", "fallback_policy": "reject"}),
        )]);
        let err = build_embed_guard(&cascade, "embed_concepts", "run-b8", 1)
            .expect_err("an undeclared batch budget must fail loud");

        assert!(
            matches!(
                &err,
                ConceptToolError::Config(hylla_config::ConfigError::MissingKey(key))
                    if key == "embeddings.batch.max_batch_tokens"
            ),
            "got {err:?}"
        );
    }

    /// The builder's wire tests live in `hylla-chat-client`; this locks the
    /// flattening `declared_timeout` and the wire mapping match on, so a build
    /// refusal reaches them as `Config`/`Llm`.
    #[test]
    fn a_declared_client_refusal_keeps_its_typed_arm() {
        let config: ConceptToolError =
            DeclaredClientError::Config(hylla_config::ConfigError::SecretEnvVarUnset {
                var: "K".to_owned(),
            })
            .into();
        assert!(
            matches!(
                &config,
                ConceptToolError::Config(hylla_config::ConfigError::SecretEnvVarUnset { var })
                    if var == "K"
            ),
            "got {config:?}"
        );
        let llm: ConceptToolError = DeclaredClientError::Llm(hylla_llm::LlmError::Timeout {
            connect_phase: true,
        })
        .into();
        assert_eq!(declared_timeout(&llm), Some(true), "got {llm:?}");
    }

    #[tokio::test]
    async fn hylla_link_corpus_fails_loud_when_the_embedding_algo_has_no_cap() {
        // EM1WB acceptance (e): a `models.<algo>` with no `max_input_tokens` is
        // NEVER read as uncapped — the guard resolution surfaces the config
        // authority's typed `MissingEmbeddingCap` BEFORE any network call.
        let server = declared(&with(
            dead_rows(),
            "models.embed_model",
            "max_input_tokens",
            serde_json::Value::Null,
        ))
        .await;
        let err = server
            .run_link_corpus(linkable_params())
            .await
            .expect_err("a missing embedding cap must fail loud, never uncapped");
        assert!(matches!(
            err,
            ConceptToolError::Config(hylla_config::ConfigError::MissingEmbeddingCap { algo_id })
                if algo_id == "embed_model"
        ));
    }

    #[tokio::test]
    async fn hylla_link_corpus_fails_loud_when_the_embedding_algo_has_no_tokenizer() {
        // The pre-flight guard needs a tokenizer to count input tokens; absence
        // is a loud typed error, never a silent default counter.
        let server = declared(&with(
            dead_rows(),
            "models.embed_model",
            "tokenizer",
            serde_json::Value::Null,
        ))
        .await;
        let err = server
            .run_link_corpus(linkable_params())
            .await
            .expect_err("a missing tokenizer must fail loud");
        assert!(matches!(
            err,
            ConceptToolError::MissingTokenizer { algo_id } if algo_id == "embed_model"
        ));
    }

    #[tokio::test]
    async fn hylla_link_corpus_surfaces_a_missing_threshold_entry_as_a_typed_config_error() {
        // A thresholds row with no entry at all: the embed-model lookup fails
        // loudly before any network call is attempted. The guard declaration
        // is well-formed so resolution passes and the missing threshold is the
        // surfaced fault.
        let server = declared(&with(
            dead_rows(),
            hylla_config::CONCEPT_ANALOGY_POLICY_KEY,
            "thresholds",
            serde_json::json!({}),
        ))
        .await;
        let mut params = linkable_params();
        params.concepts = vec![
            ConceptCardParam {
                sense: LinkSenseParam::Slug { slug: "a".into() },
                summary: "summary a".into(),
                domain: "domain-a".into(),
            },
            ConceptCardParam {
                sense: LinkSenseParam::Slug { slug: "b".into() },
                summary: "summary b".into(),
                domain: "domain-b".into(),
            },
        ];
        let err = server
            .run_link_corpus(params)
            .await
            .expect_err("a missing threshold entry must be a typed error");
        assert!(matches!(err, ConceptToolError::Link(_)), "got {err:?}");
    }

    #[tokio::test]
    async fn hylla_link_corpus_fails_loud_when_embed_model_diverges_from_the_guard_entry() {
        // Finding S1: `embed_model` (the model the embedder + threshold key name)
        // must equal the `model` the resolved `models.<embed_algo_id>` entry
        // declares — otherwise the guard would enforce entry-A's cap/tokenizer on
        // embed_model-B's input. A divergence is a loud typed error BEFORE any
        // network call, never a silent cross-model cap.
        let server = declared(&dead_rows()).await;
        let mut params = linkable_params();
        // The row declares `text-embedding-3-small`; the caller names another.
        params.embed_model = "some-other-model".into();
        let err = server
            .run_link_corpus(params)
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
                    && embed_algo_id == "embed_model"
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
        let mut params = linkable_params();
        params.resummarize_attempt = 0;
        let err = server
            .run_link_corpus(params)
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
        // with the real token count + resolved action. Real in-memory SQLite
        // backs the server; `max_input_tokens=1, margin=1` = effective cap 0, so
        // EVERY concept is over-cap pre-flight — the embedder (dead port) is never
        // called, and the judge (no surviving pairs) is never called, yet the run
        // succeeds and REPORTS all three fallbacks (§6.3.2, §1.1.22).
        let server = declared(&with(
            over_cap_rows(),
            "models.embed_model",
            "fallback_policy",
            serde_json::json!("resummarize"),
        ))
        .await;
        seed_linkable_senses(&server).await;
        let mut params = linkable_params();
        params.run_id = "run-q1".into();
        let out = server
            .run_link_corpus(params)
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
        for slug in ["binary-search", "bisection"] {
            let id = hylla_concept::handlers::submit::concept_node_id(
                &hylla_concept::ConceptSlug::from_raw(slug),
            );
            assert!(nodes.contains(&id.as_str()), "{slug} reported by exact id");
        }
    }

    /// Two cross-domain concepts whose summaries fit the declared cap, so the
    /// run must actually reach the embedder and, past it, the judge. Their
    /// senses exist only once [`seed_linkable_senses`] has run.
    fn two_linkable_concepts() -> Vec<ConceptCardParam> {
        vec![
            ConceptCardParam {
                sense: LinkSenseParam::Slug {
                    slug: "binary-search".into(),
                },
                summary: "a search over sorted collections".into(),
                domain: "rust-source".into(),
            },
            ConceptCardParam {
                sense: LinkSenseParam::Slug {
                    slug: "bisection".into(),
                },
                summary: "a root-finding interval halving".into(),
                domain: "paper-pdf".into(),
            },
        ]
    }

    /// Mints one sense through the production submit handler.
    async fn submit_link_sense(
        server: &HyllaServer,
        name: &str,
        selection: hylla_concept::SenseSelection,
    ) -> hylla_concept::ConceptSenseId {
        hylla_concept::handlers::submit_selected_concepts(
            server.storage(),
            &ArtifactRef::new("github.com/me/link-senses", "main").unwrap(),
            Snapshot::new(Snapshot::SCALE),
            artifact_position_fixture(),
            corpus_position_fixture().resolve().unwrap(),
            vec![hylla_concept::handlers::SelectedSubmitConceptRequest {
                name: name.into(),
                summary: format!("grounded meaning of {name}").into(),
                domain: "docs".into(),
                node_ids: Vec::new(),
                selection,
            }],
        )
        .await
        .expect("submit link sense")
        .remove(0)
        .sense_id
    }

    /// The live senses [`two_linkable_concepts`] name by slug.
    ///
    /// Submit derives the stored slug, and `derive_slug` drops punctuation —
    /// seeding "binary-search" mints `binarysearch`, a sense no card can name.
    /// The assertion makes that mis-seed loud here instead of surfacing as an
    /// unrelated refusal in whatever test seeded.
    async fn seed_linkable_senses(server: &HyllaServer) {
        for display in ["Binary Search", "Bisection"] {
            submit_link_sense(server, display, hylla_concept::SenseSelection::Auto).await;
        }
        for card in two_linkable_concepts() {
            let LinkSenseParam::Slug { slug } = card.sense else {
                panic!("the linkable cards name their senses by slug");
            };
            let resolved = hylla_concept::handlers::resolve_slug(
                server.storage(),
                &hylla_concept::ConceptSlug::from_raw(slug.clone()),
            )
            .await
            .expect("resolve seeded slug");
            assert!(
                matches!(
                    resolved,
                    hylla_concept::handlers::ResolveSlugResult::Unique(_)
                ),
                "seeded no live sense for card slug {slug}: {resolved:?}"
            );
        }
    }

    /// Two live senses both carrying the slug `closure`.
    async fn seed_closure_homonyms(
        server: &HyllaServer,
    ) -> (hylla_concept::ConceptSenseId, hylla_concept::ConceptSenseId) {
        let key = |n: u128| {
            hylla_concept::SenseSelection::new(uuid::Uuid::from_u128(
                0x7c2d_0a11_5e3f_4b2a_8c9d_0000_0000_0000 | n,
            ))
            .expect("v4 key")
        };
        (
            submit_link_sense(server, "closure", key(1)).await,
            submit_link_sense(server, "closure", key(2)).await,
        )
    }

    /// Rows whose effective embed cap is 0 (cap 1, margin 1): every card is
    /// reported as over-cap, so no provider is ever called and the run still
    /// resolves every card's sense first.
    fn over_cap_rows() -> Rows {
        let rows = with(
            dead_rows(),
            "models.embed_model",
            "max_input_tokens",
            serde_json::json!(1),
        );
        with(rows, "models.embed_model", "margin", serde_json::json!(1))
    }

    /// [`linkable_params`] over `concepts`.
    fn all_over_cap_params(concepts: Vec<ConceptCardParam>) -> LinkCorpusParams {
        LinkCorpusParams {
            concepts,
            run_id: "run-exact".into(),
            ..linkable_params()
        }
    }

    #[tokio::test]
    async fn hylla_link_corpus_carries_exact_homonym_ids_from_the_wire() {
        let server = declared(&over_cap_rows()).await;
        let (first, second) = seed_closure_homonyms(&server).await;
        let card = |id: &hylla_concept::ConceptSenseId, domain: &str| ConceptCardParam {
            sense: LinkSenseParam::Exact {
                sense_id: id.to_string(),
            },
            summary: "a closure".into(),
            domain: domain.into(),
        };
        let out = server
            .run_link_corpus(all_over_cap_params(vec![
                card(&first, "rust-source"),
                card(&second, "paper-pdf"),
            ]))
            .await
            .expect("exact homonym cards resolve");

        let mut nodes: Vec<String> = out.fallback_events.into_iter().map(|e| e.node).collect();
        nodes.sort();
        let mut want = vec![first.to_string(), second.to_string()];
        want.sort();
        assert_eq!(nodes, want, "each card keeps its own exact sense id");
    }

    #[tokio::test]
    async fn hylla_link_corpus_refuses_an_ambiguous_slug_on_the_wire() {
        let server = declared(&over_cap_rows()).await;
        let (first, second) = seed_closure_homonyms(&server).await;
        seed_linkable_senses(&server).await;
        let mut concepts = two_linkable_concepts();
        concepts[0].sense = LinkSenseParam::Slug {
            slug: "closure".into(),
        };
        let Err(err) = server
            .hylla_link_corpus_tool(Parameters(all_over_cap_params(concepts)))
            .await
        else {
            panic!("an ambiguous slug must refuse");
        };

        assert_eq!(
            err.code,
            rmcp::model::ErrorCode::INVALID_PARAMS,
            "got {err:?}"
        );
        let data = err.data.expect("typed error data");
        assert_eq!(data["hylla_error"], "concept-sense-ambiguous");
        assert_eq!(data["slug"], "closure");
        let mut ids: Vec<String> = data["candidates"]
            .as_array()
            .expect("candidate list")
            .iter()
            .map(|c| c["sense_id"].as_str().expect("sense id").to_owned())
            .collect();
        ids.sort();
        let mut want = vec![first.to_string(), second.to_string()];
        want.sort();
        assert_eq!(ids, want, "every live homonym is named, none chosen");
    }

    /// The bound each provider declares in the timeout tests.
    const DECLARED_MS: u64 = 300;

    /// The key the shipped seeding files the rendered judge body under.
    fn shipped_judge_key() -> PromptKeyParam {
        PromptKeyParam {
            group: hylla_settings::DEFAULT_PROFILE.as_str().to_string(),
            node_type: "concept".into(),
            action: "analogy_judge".into(),
        }
    }

    /// The ids every [`link_rows`] declaration answers, over the two linkable
    /// cards. Names rows only: no model, provider or threshold rides along.
    fn linkable_params() -> LinkCorpusParams {
        LinkCorpusParams {
            corpus_position: corpus_position_fixture(),
            judge_prompt: shipped_judge_key(),
            concepts: two_linkable_concepts(),
            embed_provider: "embed".into(),
            embed_model: "text-embedding-3-small".into(),
            judge_provider: "judge".into(),
            judge_model: "judge-model".into(),
            judge_algo_id: "judge_algo".into(),
            embed_algo_id: "embed_model".into(),
            run_id: "run-timeout".into(),
            resummarize_attempt: 1,
        }
    }

    /// [`link_rows`] with the short declared timeout on both providers.
    fn timed_rows(embed_url: &str, judge_url: &str) -> Rows {
        link_rows(embed_url, judge_url, DECLARED_MS)
    }

    /// Outer bound far above the declared one: it only turns an unbounded hang
    /// into a red test instead of a stuck suite.
    const HANG_GUARD: std::time::Duration = std::time::Duration::from_secs(10);

    /// Drives the MCP tool method itself, on a server holding `rows`, so the
    /// assertion is on the wire error a client receives, and returns how long
    /// the refusal took.
    async fn link_corpus_at_the_tool_boundary(
        rows: &Rows,
        params: LinkCorpusParams,
    ) -> (rmcp::ErrorData, std::time::Duration) {
        let server = declared(rows).await;
        seed_linkable_senses(&server).await;
        let started = std::time::Instant::now();
        let call = server.hylla_link_corpus_tool(Parameters(params));
        match tokio::time::timeout(HANG_GUARD, call).await {
            Ok(Ok(_)) => panic!("a never-answering provider cannot yield a result"),
            Ok(Err(err)) => (err, started.elapsed()),
            Err(_) => panic!("the call hung past {HANG_GUARD:?}: no declared timeout bound it"),
        }
    }

    /// The failure is the DECLARED bound firing: tagged `llm-timeout`, no
    /// earlier than the declaration, and far inside the hang guard.
    fn assert_declared_timeout(err: &rmcp::ErrorData, elapsed: std::time::Duration) {
        assert_eq!(
            err.data.as_ref().map(|d| d["hylla_error"].clone()),
            Some(serde_json::json!("llm-timeout")),
            "got {err:?}"
        );
        assert!(
            err.message.contains("declared timeout"),
            "the wire message must name the fired bound, got {:?}",
            err.message
        );
        let declared = std::time::Duration::from_millis(DECLARED_MS);
        assert!(
            elapsed >= declared && elapsed < HANG_GUARD / 2,
            "expected the {declared:?} declaration to end the call, took {elapsed:?}"
        );
    }

    #[tokio::test]
    async fn a_silent_embed_provider_fails_the_tool_with_the_typed_timeout() {
        let silent = hylla_test_support::fixture_server::spawn_silent_server();
        let (err, elapsed) = link_corpus_at_the_tool_boundary(
            &timed_rows(&silent, "http://127.0.0.1:1"),
            linkable_params(),
        )
        .await;
        assert_declared_timeout(&err, elapsed);
    }

    #[tokio::test]
    async fn a_silent_judge_provider_fails_the_tool_with_the_typed_timeout() {
        // Constant echo vectors make every cross-domain pair clear the embed
        // threshold, so the run provably reaches the judge.
        let embed = hylla_test_support::fixture_server::spawn_echo_embeddings_server(8);
        let silent = hylla_test_support::fixture_server::spawn_silent_server();
        let (err, elapsed) = link_corpus_at_the_tool_boundary(
            &timed_rows(&format!("{embed}/v1"), &silent),
            linkable_params(),
        )
        .await;
        assert_declared_timeout(&err, elapsed);
    }

    /// The `reasoning_effort` the user saved on the judge's `models.<algo>`
    /// row reaches the judge's POSTED chat body, and once the row declares
    /// none the key is gone from the next request.
    ///
    /// End to end through `run_link_corpus` against a local server, the true
    /// HTTP boundary: the question is whether the tool READS the tier off the
    /// stored row and hands it to the client. ONE server and ONE recording
    /// judge for both runs, with the row changed between them, so the second
    /// half proves the row is read on every call rather than once, and cannot
    /// pass by no request having been sent.
    #[tokio::test]
    async fn the_saved_judge_reasoning_effort_reaches_the_posted_chat_body() {
        let embed = hylla_test_support::fixture_server::spawn_echo_embeddings_server(8);
        let verdict = br#"{"choices":[{"message":{"content":"{\"analogous\":true,\"confidence\":0.9,\"rationale\":\"r\"}"}}]}"#;
        let (judge, seen) = hylla_test_support::fixture_server::spawn_recording_fixture_server(
            200,
            verdict.to_vec(),
        );
        let rows = link_rows(&format!("{embed}/v1"), &judge, 30_000);

        let server = declared(&with(
            rows.clone(),
            "models.judge_algo",
            "reasoning_effort",
            serde_json::json!("xhigh"),
        ))
        .await;
        seed_linkable_senses(&server).await;
        server
            .run_link_corpus(linkable_params())
            .await
            .expect("the declaring run reaches the judge");
        declare(&server, &rows).await;
        server
            .run_link_corpus(linkable_params())
            .await
            .expect("the run after the effort was cleared reaches the judge");

        let posted = seen.lock().expect("recorder log").clone();
        assert_eq!(
            posted.len(),
            2,
            "both judge calls left the machine: {posted:?}"
        );
        assert_eq!(
            posted[0].json()["reasoning_effort"],
            "xhigh",
            "the saved tier must ride the wire: {}",
            posted[0].json()
        );
        assert!(
            posted[1].json().get("reasoning_effort").is_none(),
            "a cleared tier must not appear: {}",
            posted[1].json()
        );
    }

    /// The concept embedder checks the width its entry declares: a provider
    /// answering 8-wide under a 4-wide declaration fails the run, and the same
    /// run declaring 8 reaches the judge.
    #[tokio::test]
    async fn a_declared_embed_width_the_provider_misses_fails_the_link_run() {
        let embed = hylla_test_support::fixture_server::spawn_echo_embeddings_server(8);
        let verdict = br#"{"choices":[{"message":{"content":"{\"analogous\":true,\"confidence\":0.9,\"rationale\":\"r\"}"}}]}"#;
        let (judge, seen) = hylla_test_support::fixture_server::spawn_recording_fixture_server(
            200,
            verdict.to_vec(),
        );
        let rows = |dim: u32| {
            with(
                link_rows(&format!("{embed}/v1"), &judge, 30_000),
                "models.embed_model",
                "embedding_dim",
                serde_json::json!(dim),
            )
        };

        let wrong = declared(&rows(4)).await;
        seed_linkable_senses(&wrong).await;
        let err = wrong
            .run_link_corpus(linkable_params())
            .await
            .expect_err("an 8-wide answer under a 4-wide declaration");
        assert!(
            err.to_string()
                .contains("embedding width mismatch: declared 4, provider returned 8"),
            "got {err}"
        );
        assert!(
            seen.lock().expect("recorder log").is_empty(),
            "no judge call after a refused embedding"
        );

        let right = declared(&rows(8)).await;
        seed_linkable_senses(&right).await;
        right
            .run_link_corpus(linkable_params())
            .await
            .expect("the matching declaration reaches the judge");
        assert!(!seen.lock().expect("recorder log").is_empty());
    }

    /// The link run asks the provider for the declared width only when the
    /// entry says so: a model that cannot shorten vectors rejects the field.
    #[tokio::test]
    async fn the_link_run_sends_dimensions_only_when_the_entry_asks() {
        let verdict = br#"{"choices":[{"message":{"content":"{\"analogous\":true,\"confidence\":0.9,\"rationale\":\"r\"}"}}]}"#;
        let (judge, _) = hylla_test_support::fixture_server::spawn_recording_fixture_server(
            200,
            verdict.to_vec(),
        );
        let null = serde_json::Value::Null;
        for (dim, request, expected) in [
            (null.clone(), null.clone(), None),
            (serde_json::json!(8), null.clone(), None),
            (serde_json::json!(8), serde_json::json!(false), None),
            (serde_json::json!(8), serde_json::json!(true), Some(8)),
        ] {
            let extra = format!("dim {dim}, request {request}");
            let (embed, seen) =
                hylla_test_support::fixture_server::spawn_recording_echo_embeddings_server(8);
            let rows = with(
                link_rows(&format!("{embed}/v1"), &judge, 30_000),
                "models.embed_model",
                "embedding_dim",
                dim,
            );
            let rows = with(rows, "models.embed_model", "request_dimensions", request);
            let run = declared(&rows).await;
            seed_linkable_senses(&run).await;
            run.run_link_corpus(linkable_params())
                .await
                .expect("the run reaches the judge");

            let posted = seen.lock().expect("recorder log").clone();
            assert!(!posted.is_empty(), "{extra:?}: no embed request left");
            for request in posted {
                let body = request.json();
                assert_eq!(
                    body.get("dimensions").and_then(serde_json::Value::as_u64),
                    expected,
                    "{extra:?}: {body}"
                );
            }
        }
    }

    /// The width bound on the embedder comes from the embed algo's own entry,
    /// with its `request_dimensions` choice.
    #[test]
    fn the_embed_entry_declares_the_width_and_whether_to_request_it() {
        let entry = |extra: serde_json::Value| {
            let mut row = serde_json::json!({"model": "m", "max_input_tokens": 8192,
                "tokenizer": "cl100k_base", "fallback_policy": "reject", "max_batch_tokens": 10});
            row.as_object_mut()
                .expect("object")
                .extend(extra.as_object().expect("object").clone());
            rows_cascade(vec![("models.embed_concepts".into(), row)])
        };
        let declared = entry(serde_json::json!({"embedding_dim": 64, "request_dimensions": true}));
        let (_, _, width) =
            build_embed_guard(&declared, "embed_concepts", "run", 1).expect("resolves");
        assert_eq!(
            width,
            Some(hylla_llm::DeclaredWidth {
                width: std::num::NonZeroU32::new(64).expect("non-zero"),
                request: true,
            })
        );
        let undeclared = entry(serde_json::json!({}));
        let (_, _, none) =
            build_embed_guard(&undeclared, "embed_concepts", "run", 1).expect("resolves");
        assert_eq!(none, None);
    }

    /// A `judge_model` that is not the one its declared entry names is refused
    /// BEFORE any request: that entry supplies the effort tier, so accepting the
    /// divergence would spend one model's declared tier on another.
    #[tokio::test]
    async fn hylla_link_corpus_fails_loud_when_judge_model_diverges_from_its_entry() {
        let mut params = linkable_params();
        params.judge_model = "some-other-judge".into();
        let err = declared(&dead_rows())
            .await
            .run_link_corpus(params)
            .await
            .expect_err("a divergent judge_model must fail loud");
        assert!(
            matches!(
                &err,
                ConceptToolError::JudgeModelMismatch {
                    judge_model,
                    judge_algo_id,
                    entry_model,
                } if judge_model == "some-other-judge"
                    && judge_algo_id == "judge_algo"
                    && entry_model == "judge-model"
            ),
            "got {err:?}"
        );
    }

    /// Every request-decided failure reaches the agent TAGGED and as
    /// `invalid_params`. An untagged `internal_error` tells it the server broke
    /// over its own malformed call, which is the one thing it cannot act on.
    #[test]
    fn request_decided_failures_reach_the_wire_tagged_never_as_an_opaque_internal() {
        let cases: Vec<(ConceptToolError, &str)> = vec![
            (
                ConceptToolError::ZeroBound {
                    field: "resummarize_attempt",
                },
                "invalid-bound",
            ),
            (
                ConceptToolError::InvalidArtifactRef(
                    ArtifactRef::new("", "main").expect_err("an empty artifact id is refused"),
                ),
                "invalid-artifact-ref",
            ),
            (
                ConceptToolError::EmbedModelMismatch {
                    embed_model: "a".into(),
                    embed_algo_id: "embed_model".into(),
                    entry_model: "b".into(),
                },
                "model-entry-mismatch",
            ),
            (
                ConceptToolError::JudgeModelMismatch {
                    judge_model: "a".into(),
                    judge_algo_id: "judge_algo".into(),
                    entry_model: "b".into(),
                },
                "model-entry-mismatch",
            ),
            (
                ConceptToolError::DeclaredPromptGroup {
                    group: "\u{200b}".into(),
                    source: hylla_settings::ProfileName::parse("\u{200b}")
                        .expect_err("an all-invisible group name is refused"),
                },
                "invalid-prompt-key",
            ),
            // Ordered BEFORE the opaque `Settings(_)` arm, so the assertion is
            // what keeps it there.
            (
                ConceptToolError::Settings(hylla_settings::SettingsError::PromptNotFound {
                    prompt_group: hylla_settings::DEFAULT_PROFILE.clone(),
                    node_type: "concept".into(),
                    action: "an-action-nobody-declared".into(),
                }),
                "invalid-prompt-key",
            ),
            (
                ConceptToolError::Link(LinkCorpusError::Prefilter(AnalogyError::EmptyBatch)),
                "empty-concept-batch",
            ),
        ];

        for (error, tag) in cases {
            let shown = error.to_string();
            let wire = rmcp::ErrorData::from(error);
            assert_eq!(
                wire.code,
                rmcp::model::ErrorCode::INVALID_PARAMS,
                "{shown} is the caller's to fix"
            );
            assert_eq!(
                wire.data.expect("caller-fault tag")["hylla_error"],
                tag,
                "{shown}"
            );
        }
    }

    /// A model, provider or threshold the link run reads is the USER's
    /// settings row, not the request's bytes, so the agent cannot fix it: it
    /// reaches the wire as an internal error, still TAGGED so the report names
    /// what to change. `invalid_params` would send the agent to rewrite a call
    /// that was never wrong.
    #[test]
    fn settings_declared_failures_reach_the_wire_as_internal_and_tagged() {
        let cases: Vec<(ConceptToolError, &str)> = vec![
            (
                ConceptToolError::SettingsRowMissing {
                    row: "models.judge_algo".into(),
                    fix: "Add it.".into(),
                },
                "settings-row-missing",
            ),
            (
                ConceptToolError::Config(hylla_config::ConfigError::MissingKey(
                    "providers.embed.timeout_ms".into(),
                )),
                "invalid-declaration",
            ),
            (
                ConceptToolError::MissingTokenizer {
                    algo_id: "embed_model".into(),
                },
                "invalid-declaration",
            ),
            (
                ConceptToolError::MissingFallbackPolicy {
                    algo_id: "embed_model".into(),
                },
                "invalid-declaration",
            ),
            (
                ConceptToolError::UnusableBatchBound {
                    key: "embeddings.batch.max_batch_items".into(),
                    value: u64::MAX,
                },
                "invalid-declaration",
            ),
            // The same `models.<algo>` key as `MissingTokenizer`, merely
            // misspelled rather than absent.
            (
                ConceptToolError::Llm(hylla_llm::LlmError::UnknownTokenizer {
                    name: "o200k_base".into(),
                }),
                "invalid-declaration",
            ),
            (
                ConceptToolError::Llm(hylla_llm::LlmError::UnparseableResponseFormat {
                    reason: "expected value at line 1".into(),
                }),
                "invalid-declaration",
            ),
            (
                ConceptToolError::Llm(hylla_llm::LlmError::NonObjectResponseFormat {
                    found: "string",
                }),
                "invalid-declaration",
            ),
            // The same declaration faults one carrier deeper, where the `Link`
            // wrapper is the only difference.
            (
                ConceptToolError::Link(LinkCorpusError::Prefilter(AnalogyError::Config(
                    hylla_config::ConfigError::MissingModelThresholds(
                        "text-embedding-3-small".into(),
                    ),
                ))),
                "invalid-declaration",
            ),
            (
                ConceptToolError::Link(LinkCorpusError::Prefilter(AnalogyError::Fallback(
                    hylla_llm::FallbackMatrixError::UnknownPolicy("truncate".into()),
                ))),
                "invalid-declaration",
            ),
        ];

        for (error, tag) in cases {
            let shown = error.to_string();
            let wire = rmcp::ErrorData::from(error);
            assert_eq!(
                wire.code,
                rmcp::model::ErrorCode::INTERNAL_ERROR,
                "{shown} is the user's settings to fix"
            );
            assert_eq!(
                wire.data.expect("declaration tag")["hylla_error"],
                tag,
                "{shown}"
            );
        }
    }

    /// An unknown wire field is REFUSED on every concept param, never dropped.
    ///
    /// The card's sense moved from a bare `slug` to the tagged `sense`, so a
    /// caller still sending the old field beside the new one would otherwise be
    /// told it succeeded while the server acted on only one of the two.
    #[test]
    fn an_unknown_wire_field_is_refused_on_every_concept_param() {
        let card = serde_json::json!({
            "sense": {"mode": "slug", "slug": "closure"},
            "summary": "a grounded summary",
            "domain": "rust-source",
            "slug": "a-different-one",
        });
        let err = serde_json::from_value::<ConceptCardParam>(card)
            .expect_err("a stale `slug` beside `sense` must be refused");
        assert!(err.to_string().contains("unknown field"), "got {err}");

        let key = serde_json::json!({
            "group": "g",
            "node_type": "n",
            "action": "a",
            "profile": "p",
        });
        assert!(
            serde_json::from_value::<PromptKeyParam>(key).is_err(),
            "a fourth prompt-key half must be refused"
        );

        let params = serde_json::json!({
            "corpus_position": {
                "release_value": 1, "release_scheme": "release_draft",
                "draft": true, "git_ordinal": null, "ingest_count": 1
            },
            "concepts": [],
            "embed_provider": "embed",
            "embed_model": "embed-model",
            "judge_provider": "judge",
            "judge_model": "judge-model",
            "judge_algo_id": "judge_algo",
            "judge_prompt": {"group": "g", "node_type": "n", "action": "a"},
            "embed_algo_id": "embed_model",
            "run_id": "run-x",
            "embed_algo": "the-old-name",
        });
        assert!(
            serde_json::from_value::<LinkCorpusParams>(params.clone()).is_err(),
            "a misspelled param must be refused"
        );
        let mut accepted = params;
        accepted
            .as_object_mut()
            .expect("params object")
            .remove("embed_algo");
        serde_json::from_value::<LinkCorpusParams>(accepted.clone())
            .expect("the declared field set still decodes");

        // DL-631 item 5: the caller can no longer hand in its own models,
        // providers or thresholds. Either retired argument is refused, even
        // empty, so an agent still sending one learns it is ignored.
        // The prefilter budget lives in the thresholds row too, so a caller's
        // own `budget` is refused rather than silently overruling Settings.
        for (retired, value) in [
            ("models_toml", serde_json::json!("")),
            ("thresholds_toml", serde_json::json!("")),
            ("budget", serde_json::json!(10)),
        ] {
            let mut sent = accepted.clone();
            sent.as_object_mut()
                .expect("params object")
                .insert(retired.into(), value);
            let err = serde_json::from_value::<LinkCorpusParams>(sent)
                .expect_err("a retired declaration argument must be refused");
            assert!(err.to_string().contains(retired), "{retired}: {err}");
        }
    }

    /// Every row a link run reads is refused BY NAME when the user never set
    /// it, before any provider is called, and the refusal says how to set it.
    /// Ranged over all five rows: removing any one is the whole test.
    #[tokio::test]
    async fn each_unset_row_the_link_run_reads_is_refused_by_name() {
        for (missing, how) in [
            ("models.embed_model", "Settings > Models"),
            ("models.judge_algo", "Settings > Models"),
            ("providers.embed", "hylla settings set providers.embed"),
            ("providers.judge", "hylla settings set providers.judge"),
            (
                hylla_config::CONCEPT_ANALOGY_POLICY_KEY,
                "Concept link thresholds",
            ),
        ] {
            let rows: Rows = dead_rows()
                .into_iter()
                .filter(|(key, _)| key != missing)
                .collect();
            let (err, _) = link_corpus_at_the_tool_boundary(&rows, linkable_params()).await;
            assert_eq!(
                err.code,
                rmcp::model::ErrorCode::INTERNAL_ERROR,
                "{missing}: got {err:?}"
            );
            assert_eq!(
                err.data.expect("declaration tag")["hylla_error"],
                "settings-row-missing",
                "{missing}"
            );
            assert!(
                err.message.contains(&format!("`{missing}`")) && err.message.contains(how),
                "{missing}: the refusal names the row and how to set it: {}",
                err.message
            );
        }
    }

    /// A thresholds row with no entry for a declared model is the user's
    /// declaration, decided on `link_corpus`'s first statement, before an
    /// embedder or a judge is touched. Both halves, because they share one
    /// carrier.
    #[tokio::test]
    async fn a_missing_threshold_entry_reaches_the_wire_as_the_users_declaration() {
        for (missing, kept) in [
            ("text-embedding-3-small", "judge-model"),
            ("judge-model", "text-embedding-3-small"),
        ] {
            let rows = with(
                timed_rows("http://127.0.0.1:1", "http://127.0.0.1:1"),
                hylla_config::CONCEPT_ANALOGY_POLICY_KEY,
                "thresholds",
                serde_json::json!({ kept: {"embed": 0.5, "judge": 0.5} }),
            );
            let (err, _) = link_corpus_at_the_tool_boundary(&rows, linkable_params()).await;
            assert_eq!(
                err.code,
                rmcp::model::ErrorCode::INTERNAL_ERROR,
                "{missing}: got {err:?}"
            );
            assert_eq!(
                err.data.expect("declaration tag")["hylla_error"],
                "invalid-declaration",
                "{missing}"
            );
            assert!(
                err.message.contains(missing),
                "the refusal names the unconfigured model: {}",
                err.message
            );
        }
    }

    /// `concepts: []` with every other param valid: the batch is the request's
    /// own bytes, so the agent is told to send cards, not that the server broke.
    #[tokio::test]
    async fn an_empty_concept_batch_reaches_the_wire_as_the_callers_batch() {
        let mut params = linkable_params();
        params.concepts = Vec::new();
        let (err, _) = link_corpus_at_the_tool_boundary(
            &timed_rows("http://127.0.0.1:1", "http://127.0.0.1:1"),
            params,
        )
        .await;
        assert_eq!(
            err.code,
            rmcp::model::ErrorCode::INVALID_PARAMS,
            "got {err:?}"
        );
        assert_eq!(
            err.data.expect("caller-fault tag")["hylla_error"],
            "empty-concept-batch"
        );
    }

    /// A provider row with no `timeout_ms` is refused naming that row, before
    /// any request: the row is not a provider declaration without its bound.
    #[tokio::test]
    async fn an_undeclared_provider_timeout_fails_loud_naming_the_row() {
        let rows = with(
            timed_rows("http://127.0.0.1:1", "http://127.0.0.1:1"),
            "providers.embed",
            "timeout_ms",
            serde_json::Value::Null,
        );
        let err = declared(&rows)
            .await
            .run_link_corpus(linkable_params())
            .await
            .expect_err("an undeclared timeout must refuse before any request");
        assert!(
            matches!(
                &err,
                ConceptToolError::Config(hylla_config::ConfigError::InvalidSettingsRow {
                    key,
                    detail,
                }) if key == "providers.embed" && detail.contains("timeout_ms")
            ),
            "got {err:?}"
        );
    }
}
