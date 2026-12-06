//! The LLM seam: `Embedder`, `ChatModel`, and `AnalogyJudge` ports.
//!
//! Hylla is a deterministic provider, not an agent harness — but two
//! subsystems need a model call: embedding concept summaries for the analogy
//! prefilter, and judging whether two cross-domain concepts are analogous. Both
//! are expressed as traits here so `hylla-concept` (the consumer) depends on an
//! abstract seam, never a concrete HTTP client — the OpenAI-compatible adapter in
//! `openai_compat` is one implementation, not the contract.

use async_trait::async_trait;
use thiserror::Error;

/// Errors from any LLM-seam call (embed, generate, or judge).
///
/// Typed so callers branch on the failure kind (e.g. retry on `Http`, surface
/// `ModelUnavailable` to the user) instead of string-matching a message.
#[derive(Debug, Error)]
pub enum LlmError {
    /// Caller-owned admission refused before any HTTP request.
    #[error("{0}")]
    EmbeddingAdmission(crate::embedding_report::EmbeddingHookError),

    /// An observer failed; retain accounting and any original request error.
    #[error("embedding observer failed: {error}; request report: {report:?}")]
    EmbeddingObserver {
        /// Typed callback failure without caller-provided secret text.
        error: crate::embedding_report::EmbeddingHookError,
        /// The report the callback could not record.
        report: Box<crate::embedding_report::EmbeddingRequestReport>,
        /// The original request failure, if the request itself failed too.
        #[source]
        source: Option<Box<LlmError>>,
    },

    /// The transport (HTTP request/response) failed outright — network error,
    /// connection refused, DNS failure, TLS failure. NOT timeouts: those get
    /// [`LlmError::Timeout`] so callers (and tests) can tell "the declared
    /// bound fired" apart from "the peer refused".
    #[error("llm transport error: {0}")]
    Transport(String),

    /// The call exceeded its DECLARED timeout (every outbound client sets both
    /// `timeout` and `connect_timeout`). Separate from `Transport`
    /// because a stringized message is not branchable: without this variant a
    /// timeout and an `ECONNREFUSED` are the same value, so nothing can assert
    /// that the bound — rather than the network — is what fired.
    ///
    /// `connect_phase` is DIAGNOSTIC ONLY, sourced from `reqwest::Error::
    /// is_connect()`. reqwest 0.13's docs do not state whether a connect-phase
    /// timeout sets it, so it is recorded, never relied upon for control flow.
    #[error("llm call exceeded its declared timeout (connect_phase={connect_phase})")]
    Timeout {
        /// Whether reqwest also classified the failure as connect-phase.
        connect_phase: bool,
    },

    /// The endpoint responded but with a non-success status code; the body is
    /// preserved so callers can log the provider's error detail.
    #[error("llm endpoint returned status {status}: {body}")]
    Status {
        /// HTTP status code returned by the endpoint.
        status: u16,
        /// Response body, kept for diagnostics (may be an error JSON payload).
        body: String,
    },

    /// A DECLARED `response_format` is not JSON at all, so nothing can be sent
    /// for it. Its OWN variant, not [`LlmError::Decode`]: that one means the
    /// PROVIDER answered in a shape this adapter could not read, which is a
    /// remote fault reached after a request was spent. This one is a local
    /// declaration refused before any request, and a caller that cannot tell
    /// them apart retries a config error against the network.
    #[error("declared response_format is not JSON: {reason}")]
    UnparseableResponseFormat {
        /// The parser's own reason, positioned in the declared text.
        reason: String,
    },

    /// A DECLARED `response_format` parsed but is not a JSON object, so it
    /// cannot be the value of the wire's `response_format` key. Distinct from
    /// [`LlmError::UnparseableResponseFormat`] because the remedy differs:
    /// unparseable means fix the syntax, this means the syntax is fine and the
    /// SHAPE is wrong.
    #[error("declared response_format must be a JSON object, got a JSON {found}")]
    NonObjectResponseFormat {
        /// The declared value's JSON kind — never the declaration itself.
        found: &'static str,
    },

    /// A DECLARED `request_extra` is not JSON. Local and pre-request, like
    /// [`LlmError::UnparseableResponseFormat`], and its own variant so the
    /// caller learns which declaration to fix.
    #[error("declared request_extra is not JSON: {reason}")]
    UnparseableRequestExtra {
        /// The parser's own reason, positioned in the declared text.
        reason: String,
    },

    /// A DECLARED `request_extra` parsed but is not a JSON object, so it has no
    /// keys to merge into a request body.
    #[error("declared request_extra must be a JSON object, got a JSON {found}")]
    NonObjectRequestExtra {
        /// The declared value's JSON kind — never the declaration itself.
        found: &'static str,
    },

    /// A DECLARED `request_extra` names a key the adapter itself sets. Merging
    /// it would either send a duplicate key, whose winner is the provider's
    /// parser's choice, or silently override Hylla's own field.
    #[error(
        "declared request_extra sets `{key}`, which Hylla sets itself; declare it through its own setting"
    )]
    RequestExtraCollision {
        /// The colliding top-level key.
        key: String,
    },

    /// A DECLARED `request_extra` contains this client's API key value. It
    /// would ride every request body, where a recorder stores bodies, so it is
    /// refused when the client is built. The message never echoes the value.
    #[error(
        "declared request_extra contains the API key's value; the key travels only in its own setting"
    )]
    RequestExtraHoldsApiKey,

    /// A client whose key is read at its first request found none. Nothing was sent. The
    /// reason names where the key was looked for, never a value.
    #[error("api key unavailable: {reason}")]
    ApiKeyUnavailable {
        /// Where the key was looked for and why it was not found.
        reason: String,
    },

    /// A caller's model-call recorder failed. At `Begin` nothing was sent; at
    /// `Finish` the request was spent and `source` holds the call's own error
    /// when it failed too.
    #[error("model call recorder failed at {stage}: {error}")]
    Recorder {
        /// Which recorder step failed.
        stage: crate::call_record::RecordStage,
        /// The recorder's own failure.
        error: crate::call_record::RecordError,
        /// The call's own failure, if the call failed as well.
        #[source]
        source: Option<Box<LlmError>>,
    },

    /// The first choice carried no text: `content` null or empty. A reasoning
    /// model that spends its whole budget thinking answers this way, and
    /// `finish_reason` is what tells the operator why.
    #[error("llm returned no content (finish_reason={})", finish_reason.as_deref().unwrap_or("<absent>"))]
    NoContent {
        /// The provider's stated reason, or `None` when it sent none.
        finish_reason: Option<String>,
    },

    /// A conversation cannot be sent without losing call/result correlation.
    #[error("invalid conversation: {reason}")]
    InvalidConversation { reason: String },

    /// One provider call repeated an ID within its assistant turn.
    #[error("duplicate tool call id `{id}` at index {index}")]
    DuplicateToolCallId { id: String, index: usize },

    /// One result repeated an earlier result's call ID.
    #[error("duplicate tool result for call `{id}`")]
    DuplicateToolResult { id: String },

    /// A provider named a tool absent from this request's declarations.
    #[error("provider called undeclared tool `{name}` with id `{id}`")]
    UnknownToolCall { id: String, name: String },

    /// Arguments were not one complete JSON object.
    #[error("tool call `{id}` has invalid arguments: {reason}")]
    InvalidToolArguments { id: String, reason: String },

    /// The response body could not be deserialized into the expected shape —
    /// distinct from `Transport`/`Status` because the request succeeded but the
    /// provider's response shape didn't match what this adapter expects.
    #[error("llm response decode error: {0}")]
    Decode(String),

    /// The response was well-formed but semantically empty (e.g. zero embedding
    /// vectors returned for a non-empty input batch) — a provider bug, not a
    /// transport failure, so it gets its own variant rather than being silently
    /// swallowed into an empty `Vec`.
    #[error("llm returned an empty or short result: {0}")]
    EmptyResult(String),

    /// A returned vector's width differs from the declared width. A provider
    /// that ignores `dimensions`, or a swapped model, would otherwise reach the
    /// index with the wrong shape.
    #[error(
        "embedding width mismatch: declared {declared}, provider returned {returned} (input {index})"
    )]
    WidthMismatch {
        /// Width the operator declared.
        declared: u32,
        /// Width the provider returned.
        returned: usize,
        /// Position of the first offending vector in the request.
        index: usize,
    },

    /// A prompt template required for this call could not be resolved from the
    /// per-node-type registry (`crate::prompts`) — a fail-loud configuration/
    /// registry error surfaced before any model call, kept distinct so callers
    /// never confuse a missing template with a provider fault. Carries the
    /// TYPED [`crate::prompts::PromptError`] (not a stringized message) so a
    /// caller can branch `UnknownNodeType` vs `Unregistered` without
    /// re-parsing text (typed-variants rule).
    #[error("llm prompt template error: {0}")]
    Prompt(#[from] crate::prompts::PromptError),

    /// A tokenizer NAME from Em3 `models.<algo>.tokenizer` did not resolve to a
    /// wired counter. `cl100k_base` is the ONLY supported encoding today
    /// (`o200k_base` deferred — naming it links a second vocab asset and no
    /// consumer requests it).
    /// Fail-loud: a wrong/guessed tokenizer yields wrong pre-flight
    /// token counts (the silent-cap class), so an unknown name errors at guard
    /// setup rather than counting with the wrong BPE.
    #[error(
        "unknown embedding tokenizer '{name}' (only 'cl100k_base' is wired; o200k_base deferred)"
    )]
    UnknownTokenizer {
        /// The unresolved tokenizer name as configured.
        name: String,
    },
}

/// Call-scoped permission, checked after request construction and before dispatch.
#[async_trait]
pub trait RequestAdmission: Send + Sync {
    async fn admit(&self) -> Result<(), crate::EmbeddingHookError>;
    /// Commit this admitted attempt once all local observers allow it.
    fn dispatch(&self) -> Result<(), crate::EmbeddingHookError> {
        Ok(())
    }
}

/// An API key read when the first request needs it, not when the client is built.
#[async_trait]
pub trait ApiKeyLater: Send + Sync {
    /// The key's value, or [`LlmError::ApiKeyUnavailable`] naming why there is none.
    async fn api_key(&self) -> Result<String, LlmError>;
}

/// Turns text into dense vectors for the concept-analogy embeddings prefilter
/// (embeddings PREFILTER + LLM pairwise VERDICT, both required).
///
/// Batched (`inputs: &[&str]`) rather than one-at-a-time because the prefilter
/// embeds whole batches of concept summaries per corpus pass — a per-call
/// trait would force N round-trips where the provider already supports one.
#[async_trait]
pub trait Embedder: Send + Sync {
    /// Embeds each input string, preserving order: `result[i]` corresponds to
    /// `inputs[i]`. A provider that can't preserve order is not a valid
    /// implementer of this trait.
    async fn embed(&self, inputs: &[&str]) -> Result<Vec<Vec<f32>>, LlmError>;

    /// A transport without an admission boundary cannot carry guarded text.
    async fn embed_admitted(
        &self,
        _inputs: &[&str],
        _admission: &dyn RequestAdmission,
    ) -> Result<Vec<Vec<f32>>, LlmError> {
        Err(LlmError::EmbeddingAdmission(
            crate::EmbeddingHookError::AdmissionRefused,
        ))
    }

    /// The concrete model identifier (e.g. `"qwen3-embedding:8b"`) — thresholds
    /// are per-model (never a universal constant), so callers need
    /// this to look up the right threshold.
    fn model_id(&self) -> &str;
}

/// Generates free-text completions. This is the minimal general-purpose chat
/// seam; deliberately NOT a chat-capability class Hylla exposes to consumers
/// (a `hylla.chat.completion` capability would cut against provider-not-harness
/// identity) — it exists only as plumbing other traits/adapters build on.
#[async_trait]
pub trait ChatModel: Send + Sync {
    /// Generates a single completion for `prompt`. No streaming, no
    /// multi-turn history — callers that need more compose it themselves; this
    /// trait stays the smallest concrete shape until a second real use demands
    /// more.
    async fn generate(&self, prompt: &str) -> Result<String, LlmError>;
}

/// One side of a pairwise analogy judgment: a concept's identity plus its
/// grounded summary (never a bare label — label-only
/// embeddings-as-verdict is the exact degenerate baseline the concept-analogy
/// ruling forbids).
#[derive(Debug, Clone, Copy)]
pub struct ConceptCard<'a> {
    /// The concept's slug (stable identity, e.g. `"binary-search"`).
    pub slug: &'a str,
    /// The domain this concept instance was extracted from (e.g.
    /// `"rust-source"`, `"paper-pdf"`) — analogy is only interesting when the
    /// two cards' domains are disparate.
    pub domain: &'a str,
    /// The bottom-up, containment-grounded summary text (never a label) that
    /// the judge reasons over.
    pub summary: &'a str,
}

/// The result of an `AnalogyJudge::judge` call: whether the pair is
/// analogous, how confident the judge is, and why — mirrors the edge contract
/// fields the caller will persist (`confidence`, `algo_provenance` rationale).
#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    /// Whether the judge considers the two concepts analogous.
    pub analogous: bool,
    /// Confidence in `[0.0, 1.0]`; `1.0` is reserved as the human-curated
    /// ceiling — an LLM judge should never emit exactly `1.0`.
    pub confidence: f32,
    /// The judge's stated rationale, persisted for provenance/debuggability.
    pub rationale: String,
}

/// Judges whether two cross-domain concepts are analogous — the LLM pairwise
/// VERDICT half of the required prefilter+verdict pipeline.
///
/// Distinct from `Embedder`: the prefilter narrows candidates cheaply via
/// vector distance, then THIS trait issues the actual analogy verdict per
/// surviving pair. An `Embedder`-only "verdict" (comparing vector distance
/// directly) is the degenerate baseline this split explicitly forbids.
#[async_trait]
pub trait AnalogyJudge: Send + Sync {
    /// Judges the pair `(a, b)`. Order should not matter semantically, but
    /// implementations are free to be asymmetric if the prompt is.
    async fn judge(&self, a: &ConceptCard<'_>, b: &ConceptCard<'_>) -> Result<Verdict, LlmError>;

    /// The concrete model identifier — feeds `algo_provenance` (`<algo>@<model>`
    /// style) so persisted edges are auditable back to the model that judged them.
    fn model_id(&self) -> &str;

    /// The prompt template version this judge uses (e.g. `"v0.1.0"`) — bundled
    /// with `model_id()` into `algo_provenance`, since changing the
    /// prompt changes the effective algorithm even if the model is unchanged.
    fn prompt_version(&self) -> &str;
}
