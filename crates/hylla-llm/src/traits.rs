//! The LLM seam: `Embedder`, `ChatModel`, and `AnalogyJudge` ports.
//!
//! Hylla is a deterministic provider, not an agent harness (SPEC 1.1.20) — but two
//! subsystems need a model call: embedding concept summaries for the analogy
//! prefilter, and judging whether two cross-domain concepts are analogous. Both
//! are expressed as traits here so `hylla-concept` (the consumer) depends on an
//! abstract seam, never a concrete HTTP client — the OpenAI-compatible adapter in
//! `openai_compat` is one implementation, not the contract.

use std::time::Duration;

use async_trait::async_trait;
use thiserror::Error;

/// What a provider said about its own load beside an answer: the wait it
/// asked for and its rate-limit headers. A caller that slows down on pressure
/// needs these, and a status code alone does not carry them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProviderSignals {
    /// The `Retry-After` header, when sent.
    pub retry_after: Option<RetryAfter>,
    /// Every `x-ratelimit-*` header, name lowercased, in name order. Kept as
    /// sent: providers name and format these differently, and Hylla reads
    /// what the operator's provider sends rather than guessing one shape.
    pub rate_limit: Vec<(String, String)>,
}

impl ProviderSignals {
    /// The value of rate-limit header `name`, matched case-insensitively.
    #[must_use]
    pub fn rate_limit_header(&self, name: &str) -> Option<&str> {
        let name = name.to_ascii_lowercase();
        self.rate_limit
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.as_str())
    }
}

/// A provider's `Retry-After` (RFC 9110 §10.2.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetryAfter {
    /// How long the provider asked the caller to wait, from the moment the
    /// answer arrived. Both header forms land here: delay-seconds as sent,
    /// and an HTTP-date as its distance from then (zero for a past date).
    Delay(Duration),
    /// A value that is neither form, kept as sent so a caller can name it.
    Unreadable(String),
}

/// Which descriptor table was full when the transport could not open a
/// socket. A system fault, not a provider answer: the request never left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DescriptorScope {
    /// This process hit its own open-file limit (`EMFILE`).
    Process,
    /// The whole system ran out of file slots (`ENFILE`).
    System,
}

/// One embedding call's vectors with what the provider said beside them.
#[derive(Debug, Clone, PartialEq)]
pub struct Embedded {
    /// `vectors[i]` embeds `inputs[i]`.
    pub vectors: Vec<Vec<f32>>,
    /// The provider's rate-limit headers; empty when it sent none.
    pub signals: ProviderSignals,
    /// The model the provider says served the call, when it says.
    pub served_model: Option<String>,
}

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
    /// bound fired" apart from "the peer refused". NOT a full descriptor
    /// table either: that is [`LlmError::DescriptorsExhausted`].
    #[error("llm transport error: {0}")]
    Transport(String),

    /// The transport could not open a socket because a descriptor table was
    /// full. Its own variant, not [`LlmError::Transport`]: it is load this
    /// host made, which slowing down relieves, while a refused connection is
    /// not, and a caller must tell them apart without reading a message.
    #[error("llm transport could not open a socket: {scope:?} descriptor table full: {detail}")]
    DescriptorsExhausted {
        /// Whose table was full.
        scope: DescriptorScope,
        /// The transport's own message.
        detail: String,
    },

    /// The call exceeded its DECLARED timeout (§8 requires both `timeout` and
    /// `connect_timeout` on every outbound client). Separate from `Transport`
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
        /// The wait the provider asked for and its rate-limit headers, so a
        /// caller can honour them instead of guessing. Boxed: this error
        /// travels inside many callers' own errors, and the headers would
        /// make every one of them large.
        signals: Box<ProviderSignals>,
    },

    /// The caller cancelled the call. Every request it had in flight was
    /// dropped and no new one started.
    #[error("llm call cancelled by the caller")]
    Cancelled,

    /// The declared total wait for back-off was spent while the provider or
    /// the host was still under pressure. Names the last cause, so the
    /// operator sees what kept failing.
    #[error(
        "llm back-off gave up after waiting {waited:?} of the declared {budget:?}; last cause: {last}"
    )]
    BackoffExhausted {
        /// The back-off already waited.
        waited: Duration,
        /// The declared total wait.
        budget: Duration,
        /// The last pressure fault seen.
        last: Box<LlmError>,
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
    /// re-parsing text (HYLLA.md §8 typed-variants rule).
    #[error("llm prompt template error: {0}")]
    Prompt(#[from] crate::prompts::PromptError),

    /// A tokenizer NAME from Em3 `models.<algo>.tokenizer` did not resolve to a
    /// wired counter. `cl100k_base` is the ONLY supported encoding today
    /// (`o200k_base` deferred — naming it links a second vocab asset and no
    /// consumer requests it).
    /// Fail-loud (§1.1.22): a wrong/guessed tokenizer yields wrong pre-flight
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

/// Turns text into dense vectors for the concept-analogy embeddings prefilter
/// (SPEC 4.3.2: embeddings PREFILTER + LLM pairwise VERDICT, both required).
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

    /// [`Self::embed`] with what the provider said beside the vectors. An
    /// implementer that reads no provider signals keeps this default, which
    /// reports none; one that does overrides it, and its `embed` drops them.
    async fn embed_signalled(&self, inputs: &[&str]) -> Result<Embedded, LlmError> {
        Ok(Embedded {
            vectors: self.embed(inputs).await?,
            signals: ProviderSignals::default(),
            served_model: None,
        })
    }

    /// The concrete model identifier (e.g. `"qwen3-embedding:8b"`) — thresholds
    /// are per-model (SPEC 1.1.25, never a universal constant), so callers need
    /// this to look up the right threshold.
    fn model_id(&self) -> &str;
}

/// Generates free-text completions. This is the minimal general-purpose chat
/// seam; deliberately NOT a chat-capability class Hylla exposes to consumers
/// (SPEC-delta DROP: `hylla.chat.completion` cuts against provider-not-harness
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
/// grounded summary (never a bare label — SPEC-delta CHANGE: label-only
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
    /// ceiling per SPEC 4.1 — an LLM judge should never emit exactly `1.0`.
    pub confidence: f32,
    /// The judge's stated rationale, persisted for provenance/debuggability.
    pub rationale: String,
}

/// Judges whether two cross-domain concepts are analogous — the LLM pairwise
/// VERDICT half of the required prefilter+verdict pipeline (SPEC 4.3.2).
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
    /// with `model_id()` into `algo_provenance` per SPEC 4.1, since changing the
    /// prompt changes the effective algorithm even if the model is unchanged.
    fn prompt_version(&self) -> &str;
}
