//! An OpenAI-compatible `reqwest` adapter implementing `Embedder` and
//! `ChatModel` against `/v1/embeddings` and `/v1/chat/completions`.
//!
//! The openai-compat wire adapter — a SUPPORTED backend, NOT an implicit
//! default (no bundled default, fail-loud when the endpoint is unconfigured;
//! the operator picks OpenAI/vLLM/Ollama). One wire shape
//! covers OpenAI/vLLM (bearer-authed) AND Ollama's `http://localhost:11434/v1`
//! (no auth) without provider-specific branches; auth is per-instance
//! ([`OpenAiCompat::new`]'s `api_key`) so an authless local endpoint and an
//! authed hosted one share this code.

use std::collections::HashSet;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::embedding_report::{
    EmbeddingRequestObserver, EmbeddingRequestOutcome, EmbeddingRequestReport, EmbeddingUsage,
};

use serde::{Deserialize, Serialize};

use crate::bounded::BoundedEmbedder;
use crate::call_record::{
    KeyScrub, ModelCallEnd, ModelCallOutcome, ModelCallRecorder, ModelCallStart, RecordStage,
    recorded_endpoint,
};
use crate::conversation::{
    ConversationCompletion, ConversationMessage, ConversationRequest, WireMessage, WireTool,
};
use crate::traits::{ChatModel, Embedder, LlmError};

/// The vector width an operator declared for one embedding model.
///
/// `request` is its own declaration rather than implied by `width`: only some
/// models accept the wire `dimensions` field, and a model that refuses it
/// fails every call, so asking is the operator's choice, never Hylla's.
/// The width is checked on every response either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeclaredWidth {
    /// Width every returned vector must have.
    pub width: NonZeroU32,
    /// Send `dimensions = width` so a shortening-capable model returns it.
    pub request: bool,
}

/// An OpenAI-compatible HTTP client bound to one `base_url` and one model.
///
/// One instance is one (base_url, model) pair — a corpus that embeds with one
/// model and judges with another constructs two `OpenAiCompat` values, never
/// a single client juggling model strings per call. This keeps `model_id()`
/// truthful without a runtime override parameter nobody asked for.
pub struct OpenAiCompat {
    client: reqwest::Client,
    guarded_client: std::sync::OnceLock<reqwest::Client>,
    request_timeout: Duration,
    connect_timeout: Duration,
    /// e.g. `"http://localhost:11434/v1"` — no trailing slash assumed; paths
    /// are joined with an explicit `/`.
    base_url: String,
    model: String,
    /// Bearer token sent as `Authorization: Bearer <token>` on every request,
    /// or `None` for an authless endpoint (e.g. a local Ollama). Held as the
    /// resolved SECRET VALUE, never serialized (values are spawn-time-only);
    /// the caller resolves it from its key env var.
    api_key: Option<String>,
    /// A key read at the first embedding request instead, set only through
    /// [`OpenAiCompat::into_bounded_with_key_later`], so no chat call reaches it.
    key_later: Option<Arc<dyn crate::traits::ApiKeyLater>>,
    /// `None` = no width declared to this client; downstream storage still
    /// refuses a vector that does not fit its index.
    width: Option<DeclaredWidth>,
    /// The caller's DECLARED structured-output constraint, sent verbatim as
    /// `response_format` on every chat request. `None` = the declaration named
    /// none, so the body carries no such key at all.
    response_format: Option<serde_json::Value>,
    /// The caller's DECLARED reasoning-effort token, sent verbatim as
    /// `reasoning_effort` on every chat request. `None` = the declaration named
    /// none, so the body carries no such key at all.
    reasoning_effort: Option<String>,
    /// The caller's DECLARED extra body fields, merged into every chat request
    /// unchanged. Empty = the declaration named none.
    request_extra: serde_json::Map<String, serde_json::Value>,
    embedding_observer: Option<Arc<dyn EmbeddingRequestObserver>>,
}

/// Token and cost accounting one chat completion reported.
///
/// The three counts are required by the OpenAI-compatible `usage` shape; the
/// rest are OpenRouter additions (Context7 `/openrouterteam/docs`, openapi
/// `ChatUsage`) that other endpoints omit, so absence is recorded as `None`.
#[derive(Debug, Clone, PartialEq)]
pub struct Usage {
    /// Tokens in the prompt.
    pub prompt_tokens: u64,
    /// Tokens generated, reasoning included.
    pub completion_tokens: u64,
    /// Provider-reported total.
    pub total_tokens: u64,
    /// The share of `completion_tokens` spent reasoning, when reported.
    pub reasoning_tokens: Option<u64>,
    /// Cost of the call in the provider's billing unit (USD on OpenRouter).
    pub cost: Option<f64>,
}

/// One chat completion with the accounting the audit records beside it.
#[derive(Debug, Clone, PartialEq)]
pub struct Completion {
    /// The first choice's text; never empty.
    pub content: String,
    /// Why the provider stopped, when it said.
    pub finish_reason: Option<String>,
    /// `None` only when the endpoint sent no `usage` object at all.
    pub usage: Option<Usage>,
}

impl OpenAiCompat {
    /// The SOLE ctor. Both timeouts are REQUIRED positionally because reqwest's
    /// async client defaults to NO timeout, and a hung provider is a silent
    /// failure: no build can reach an untimed client.
    ///
    /// `api_key` covers BOTH auth arms (`None` = authless local endpoint) and is
    /// the resolved secret VALUE, supplied at call time and never persisted.
    /// Timeouts arrive as resolved VALUES from the caller's declaration; this fn
    /// never invents or defaults one.
    ///
    /// Errors: [`LlmError::Transport`] iff the reqwest TLS/resolver build fails.
    pub fn new(
        base_url: impl Into<String>,
        model: impl Into<String>,
        api_key: Option<String>,
        request_timeout: Duration,
        connect_timeout: Duration,
    ) -> Result<Self, LlmError> {
        let client = reqwest::Client::builder()
            .timeout(request_timeout)
            .connect_timeout(connect_timeout)
            .build()
            .map_err(|e| LlmError::Transport(format!("bounded client build failed: {e}")))?;
        Ok(Self {
            client,
            guarded_client: Default::default(),
            request_timeout,
            connect_timeout,
            base_url: base_url.into(),
            model: model.into(),
            api_key,
            key_later: None,
            width: None,
            response_format: None,
            reasoning_effort: None,
            request_extra: serde_json::Map::new(),
            embedding_observer: None,
        })
    }

    /// Binds caller-owned admission and accounting before wrapping as bounded.
    /// Every embedding HTTP attempt, including guard bisections, uses this hook.
    #[must_use]
    pub fn with_embedding_observer(mut self, observer: Arc<dyn EmbeddingRequestObserver>) -> Self {
        self.embedding_observer = Some(observer);
        self
    }

    /// Binds the declared vector width: every response is checked against it,
    /// and the request asks for it when `declared.request` is set.
    #[must_use]
    pub fn with_declared_width(mut self, declared: DeclaredWidth) -> Self {
        self.width = Some(declared);
        self
    }

    /// Wraps an already-timed client as a [`BoundedEmbedder`] bound to the
    /// declared width. Sound because [`OpenAiCompat::new`] is the only ctor and
    /// it requires both timeouts; the width is required here so no embedding
    /// runtime can hold a client that never checks what it was given.
    #[must_use]
    pub fn into_bounded(self, declared: DeclaredWidth) -> BoundedEmbedder {
        BoundedEmbedder::new(Arc::new(self.with_declared_width(declared)))
    }

    /// As [`Self::into_bounded`], for a client built with no key whose key is read by `key`
    /// when an embedding request first needs it. A request with no key sends nothing and fails
    /// with `key`'s reason.
    #[must_use]
    pub fn into_bounded_with_key_later(
        mut self,
        declared: DeclaredWidth,
        key: Arc<dyn crate::traits::ApiKeyLater>,
    ) -> BoundedEmbedder {
        self.key_later = Some(key);
        self.into_bounded(declared)
    }

    /// Binds the caller's DECLARED reasoning-effort token, sent verbatim as the
    /// chat body's top-level `reasoning_effort`
    /// (Context7 `/websites/developers_openai_api`, "Body Parameters >
    /// reasoning_effort" on `POST /v1/chat/completions`: optional, and which
    /// tokens a model accepts varies BY MODEL).
    ///
    /// Infallible and unvalidated BY DESIGN: the domain belongs to the endpoint,
    /// not to Hylla (Hylla hardcodes nothing), so a token this adapter does not
    /// recognise must reach the provider and surface the provider's own refusal
    /// rather than a guess made here. The caller supplies a token its own
    /// declaration layer already resolved.
    #[must_use]
    pub fn with_reasoning_effort(mut self, declared: &str) -> Self {
        self.reasoning_effort = Some(declared.to_owned());
        self
    }

    /// Binds the caller's DECLARED `response_format`, supplied as its own JSON
    /// text and passed to the endpoint verbatim.
    ///
    /// Hylla picks no schema and no provider: this is the only route by which
    /// the chat body gains the key, and an endpoint that refuses the value
    /// surfaces its own error rather than being worked around.
    ///
    /// Errors: [`LlmError::UnparseableResponseFormat`] iff the declaration is
    /// not JSON, [`LlmError::NonObjectResponseFormat`] iff it is JSON of the
    /// wrong shape. Two causes, two variants: one remedy is fixing syntax and
    /// the other is fixing shape, and a caller must not have to read a message
    /// to tell them apart.
    pub fn with_response_format(mut self, declared: &str) -> Result<Self, LlmError> {
        let value: serde_json::Value =
            serde_json::from_str(declared).map_err(|e| LlmError::UnparseableResponseFormat {
                reason: e.to_string(),
            })?;
        let serde_json::Value::Object(_) = &value else {
            return Err(LlmError::NonObjectResponseFormat {
                found: json_kind(&value),
            });
        };
        self.response_format = Some(value);
        Ok(self)
    }

    /// Binds the caller's DECLARED extra body fields, supplied as JSON object
    /// text and merged into every chat request unchanged.
    ///
    /// This is how a provider-specific field reaches the wire without Hylla
    /// knowing it — OpenRouter's `provider` pin and `reasoning` budget among
    /// them. A key the adapter sets itself is refused, whether or not this
    /// client currently sets it, so binding order cannot decide who wins.
    ///
    /// The API key's value is refused anywhere in the declaration, so a key
    /// can never ride a request body, where a recorder would store it. A key
    /// too short to be a secret ([`crate::call_record::MIN_SEARCHED_KEY_LEN`])
    /// is not searched for.
    ///
    /// Errors: [`LlmError::UnparseableRequestExtra`], [`LlmError::NonObjectRequestExtra`],
    /// [`LlmError::RequestExtraCollision`] naming the first colliding key, or
    /// [`LlmError::RequestExtraHoldsApiKey`].
    pub fn with_request_extra(mut self, declared: &str) -> Result<Self, LlmError> {
        let value: serde_json::Value =
            serde_json::from_str(declared).map_err(|e| LlmError::UnparseableRequestExtra {
                reason: e.to_string(),
            })?;
        let serde_json::Value::Object(extra) = value else {
            return Err(LlmError::NonObjectRequestExtra {
                found: json_kind(&value),
            });
        };
        let owned = chat_keys_hylla_sets()?;
        if let Some(key) = extra.keys().find(|key| {
            owned.contains(key) || matches!(key.as_str(), "tool_choice" | "parallel_tool_calls")
        }) {
            return Err(LlmError::RequestExtraCollision { key: key.clone() });
        }
        if let Some(key) = crate::call_record::searched_key(self.api_key.as_deref())
            && extra
                .iter()
                .any(|(name, value)| name.contains(key) || mentions(value, key))
        {
            return Err(LlmError::RequestExtraHoldsApiKey);
        }
        self.request_extra = extra;
        Ok(self)
    }

    /// [`OpenAiCompat::new`] wrapped as the width-checked [`BoundedEmbedder`]
    /// embedding runtimes demand.
    ///
    /// Errors: as [`OpenAiCompat::new`].
    pub fn bounded(
        base_url: impl Into<String>,
        model: impl Into<String>,
        api_key: Option<String>,
        request_timeout: Duration,
        connect_timeout: Duration,
        declared: DeclaredWidth,
    ) -> Result<BoundedEmbedder, LlmError> {
        Ok(
            Self::new(base_url, model, api_key, request_timeout, connect_timeout)?
                .into_bounded(declared),
        )
    }

    /// Applies bearer auth iff this instance was built with a key — keeps the
    /// two request sites (`embed`/`generate`) from duplicating the branch.
    fn authed(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.api_key {
            Some(key) => req.bearer_auth(key),
            None => req,
        }
    }
}

/// Names a JSON value's kind for a refusal, so the message says what was
/// declared without echoing the declaration back.
fn json_kind(value: &serde_json::Value) -> &'static str {
    match value {
        serde_json::Value::Null => "null",
        serde_json::Value::Bool(_) => "boolean",
        serde_json::Value::Number(_) => "number",
        serde_json::Value::String(_) => "string",
        serde_json::Value::Array(_) => "array",
        serde_json::Value::Object(_) => "object",
    }
}

/// Whether `needle` appears in any key, string or number inside `value`. The
/// parsed text is searched, so an escape in the declaration cannot hide it.
fn mentions(value: &serde_json::Value, needle: &str) -> bool {
    match value {
        serde_json::Value::Null | serde_json::Value::Bool(_) => false,
        serde_json::Value::Number(number) => number.to_string().contains(needle),
        serde_json::Value::String(text) => text.contains(needle),
        serde_json::Value::Array(items) => items.iter().any(|item| mentions(item, needle)),
        serde_json::Value::Object(fields) => fields
            .iter()
            .any(|(name, item)| name.contains(needle) || mentions(item, needle)),
    }
}

/// Every top-level key the adapter can put in a chat body, read off the
/// request type itself with every optional field populated, so a field added
/// to [`ChatCompletionsRequest`] is protected without a second list to update.
fn chat_keys_hylla_sets() -> Result<Vec<String>, LlmError> {
    let empty = serde_json::Map::new();
    let populated = serde_json::Value::Object(serde_json::Map::new());
    let tools = [crate::ToolDefinition {
        name: String::new(),
        description: None,
        parameters: populated.clone(),
        strict: None,
    }];
    let probe = ChatCompletionsRequest {
        model: "",
        messages: vec![],
        stream: false,
        response_format: Some(&populated),
        reasoning_effort: Some(""),
        tools: tools.iter().map(WireTool::from).collect(),
        extra: &empty,
    };
    // A body that does not serialize here would not serialize on send either,
    // where it is reported as a transport-side failure.
    match serde_json::to_value(&probe) {
        Ok(serde_json::Value::Object(body)) => Ok(body.keys().cloned().collect()),
        Ok(other) => Err(LlmError::Transport(format!(
            "chat request serializes as a JSON {}, not an object",
            json_kind(&other)
        ))),
        Err(e) => Err(LlmError::Transport(format!(
            "chat request does not serialize: {e}"
        ))),
    }
}

/// Discriminates a reqwest failure into [`LlmError::Timeout`] vs
/// [`LlmError::Transport`] — the SOLE conversion for send/body failures.
///
/// Why a fn and not inline closures: every send site must classify identically,
/// or "the declared timeout fired" becomes unassertable at one of them.
/// `connect_phase` is recorded (see [`LlmError::Timeout`]), never branched on.
fn map_transport(e: reqwest::Error) -> LlmError {
    if e.is_timeout() {
        LlmError::Timeout {
            connect_phase: e.is_connect(),
        }
    } else {
        LlmError::Transport(e.to_string())
    }
}

/// Request body for `POST /v1/embeddings`.
#[derive(Debug, Serialize)]
struct EmbeddingsRequest<'a> {
    model: &'a str,
    input: &'a [&'a str],
    /// Omitted unless declared: a model without shortening support rejects
    /// the field outright.
    #[serde(skip_serializing_if = "Option::is_none")]
    dimensions: Option<u32>,
}

/// One vector entry inside an `/v1/embeddings` response's `data` array.
#[derive(Debug, Deserialize)]
#[cfg_attr(test, derive(Serialize))]
struct EmbeddingDatum {
    embedding: Vec<f32>,
}

/// Response body for `POST /v1/embeddings` (OpenAI-compatible shape, verified
/// live against Ollama's `/v1/embeddings`: `{"object":"list","data":[...]}`).
#[derive(Debug, Deserialize)]
#[cfg_attr(test, derive(Serialize))]
struct EmbeddingsResponse {
    data: Vec<EmbeddingDatum>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    usage: Option<EmbeddingUsage>,
}

/// Request body for `POST /v1/chat/completions` — non-streaming only; this
/// adapter never sets `"stream": true`, so the response is always a single
/// complete JSON object, never an SSE chunk stream.
#[derive(Debug, Serialize)]
struct ChatCompletionsRequest<'a> {
    model: &'a str,
    messages: Vec<WireMessage<'a>>,
    stream: bool,
    /// Omitted entirely when undeclared: a `null` here is a value the endpoint
    /// may reject, and Hylla declares no schema of its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    response_format: Option<&'a serde_json::Value>,
    /// Omitted entirely when undeclared, for the same reason as
    /// `response_format`: a model that takes no effort token rejects the key
    /// even carrying `null`.
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_effort: Option<&'a str>,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    tools: Vec<WireTool<'a>>,
    /// Declared extra fields, inlined at the top level. Collisions with the
    /// fields above are refused when the client is built.
    #[serde(flatten)]
    extra: &'a serde_json::Map<String, serde_json::Value>,
}

/// One choice's message body inside a chat-completions response. `content`
/// is optional because a reasoning model that exhausts its budget sends
/// `null`, and that must reach [`LlmError::NoContent`], not a decode error.
#[derive(Debug, Deserialize)]
struct ResponseMessage {
    content: Option<String>,
    #[serde(default)]
    tool_calls: Vec<crate::ToolCall>,
    #[serde(default)]
    reasoning: Option<String>,
    #[serde(default)]
    reasoning_details: Option<serde_json::Value>,
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct Choice {
    message: ResponseMessage,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CompletionTokensDetails {
    #[serde(default)]
    reasoning_tokens: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct WireUsage {
    prompt_tokens: u64,
    completion_tokens: u64,
    total_tokens: u64,
    #[serde(default)]
    completion_tokens_details: Option<CompletionTokensDetails>,
    #[serde(default)]
    cost: Option<f64>,
}

impl From<WireUsage> for Usage {
    fn from(wire: WireUsage) -> Self {
        Self {
            prompt_tokens: wire.prompt_tokens,
            completion_tokens: wire.completion_tokens,
            total_tokens: wire.total_tokens,
            reasoning_tokens: wire
                .completion_tokens_details
                .and_then(|details| details.reasoning_tokens),
            cost: wire.cost,
        }
    }
}

/// Response body for `POST /v1/chat/completions` (verified live against
/// Ollama's OpenAI-compat endpoint: `{"choices":[{"message":{"content":...}}]}`).
#[derive(Debug, Deserialize)]
struct ChatCompletionsResponse {
    choices: Vec<Choice>,
    #[serde(default)]
    usage: Option<WireUsage>,
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

#[async_trait::async_trait]
impl Embedder for OpenAiCompat {
    async fn embed(&self, inputs: &[&str]) -> Result<Vec<Vec<f32>>, LlmError> {
        self.embed_observed(inputs, None).await
    }

    async fn embed_admitted(
        &self,
        inputs: &[&str],
        admission: &dyn crate::traits::RequestAdmission,
    ) -> Result<Vec<Vec<f32>>, LlmError> {
        self.embed_observed(inputs, Some(admission)).await
    }

    fn model_id(&self) -> &str {
        &self.model
    }
}

impl OpenAiCompat {
    async fn embed_observed(
        &self,
        inputs: &[&str],
        admission: Option<&dyn crate::traits::RequestAdmission>,
    ) -> Result<Vec<Vec<f32>>, LlmError> {
        // Before the report: no request is counted when there is no key to send.
        let later_key = match &self.key_later {
            Some(later) => Some(later.api_key().await?),
            None => None,
        };
        let started = Instant::now();
        let mut report = EmbeddingRequestReport {
            http_requests: 1,
            input_count: inputs.len(),
            elapsed: Duration::ZERO,
            status: None,
            usage: None,
            outcome: EmbeddingRequestOutcome::Transport,
        };
        let result = self
            .embed_request(inputs, &mut report, admission, later_key.as_deref())
            .await;
        if matches!(result, Err(LlmError::EmbeddingAdmission(_))) {
            return result;
        }
        report.elapsed = started.elapsed();
        report.outcome = match &result {
            Ok(_) => EmbeddingRequestOutcome::Accepted,
            Err(LlmError::Timeout { .. }) => EmbeddingRequestOutcome::Timeout,
            Err(LlmError::Status { .. }) => EmbeddingRequestOutcome::Status,
            Err(LlmError::Decode(_)) => EmbeddingRequestOutcome::Decode,
            Err(LlmError::EmptyResult(_)) => EmbeddingRequestOutcome::CountMismatch,
            Err(LlmError::WidthMismatch { .. }) => EmbeddingRequestOutcome::WidthMismatch,
            Err(_) => EmbeddingRequestOutcome::Transport,
        };
        if let Some(observer) = &self.embedding_observer
            && let Err(error) = observer.observe(&report)
        {
            return Err(LlmError::EmbeddingObserver {
                error,
                report: Box::new(report),
                source: result.err().map(Box::new),
            });
        }
        result
    }

    async fn embed_request(
        &self,
        inputs: &[&str],
        report: &mut EmbeddingRequestReport,
        admission: Option<&dyn crate::traits::RequestAdmission>,
        later_key: Option<&str>,
    ) -> Result<Vec<Vec<f32>>, LlmError> {
        let url = format!("{}/embeddings", self.base_url);
        let body = EmbeddingsRequest {
            model: &self.model,
            input: inputs,
            dimensions: self
                .width
                .filter(|declared| declared.request)
                .map(|declared| declared.width.get()),
        };

        // An automatic redirect or replay would bypass call-scoped admission.
        let client = if admission.is_some() {
            if let Some(client) = self.guarded_client.get() {
                client
            } else {
                let guarded = reqwest::Client::builder()
                    .timeout(self.request_timeout)
                    .connect_timeout(self.connect_timeout)
                    .redirect(reqwest::redirect::Policy::none())
                    .retry(reqwest::retry::never())
                    .build()
                    .map_err(|e| {
                        LlmError::Transport(format!("guarded client build failed: {e}"))
                    })?;
                self.guarded_client.get_or_init(|| guarded)
            }
        } else {
            &self.client
        };
        let request = match later_key {
            Some(key) => client.post(&url).json(&body).bearer_auth(key),
            None => self.authed(client.post(&url).json(&body)),
        };
        if let Some(permission) = admission {
            permission
                .admit()
                .await
                .map_err(LlmError::EmbeddingAdmission)?;
        }
        if let Some(observer) = &self.embedding_observer {
            observer
                .admit(inputs)
                .map_err(LlmError::EmbeddingAdmission)?;
        }
        if let Some(permission) = admission {
            permission
                .dispatch()
                .map_err(LlmError::EmbeddingAdmission)?;
        }
        let resp = request.send().await.map_err(map_transport)?;

        let status = resp.status();
        report.status = Some(status.as_u16());
        let text = resp.text().await.map_err(map_transport)?;
        // Error envelopes can carry billable usage too, independently of data.
        if let Ok(envelope) = serde_json::from_str::<serde_json::Value>(&text)
            && let Some(usage) = envelope.get("usage")
        {
            report.usage = Some(
                serde_json::from_value(usage.clone())
                    .map_err(|e| LlmError::Decode(e.to_string()))?,
            );
        }
        if !status.is_success() {
            return Err(LlmError::Status {
                status: status.as_u16(),
                body: text,
            });
        }

        let parsed: EmbeddingsResponse =
            serde_json::from_str(&text).map_err(|e| LlmError::Decode(e.to_string()))?;
        report.usage = parsed.usage;

        if parsed.data.len() != inputs.len() {
            return Err(LlmError::EmptyResult(format!(
                "expected {} embedding vectors, got {}",
                inputs.len(),
                parsed.data.len()
            )));
        }

        if let Some(declared) = self.width {
            let want = declared.width.get();
            if let Some((index, datum)) = parsed
                .data
                .iter()
                .enumerate()
                .find(|(_, d)| u32::try_from(d.embedding.len()) != Ok(want))
            {
                return Err(LlmError::WidthMismatch {
                    declared: want,
                    returned: datum.embedding.len(),
                    index,
                });
            }
        }

        Ok(parsed.data.into_iter().map(|d| d.embedding).collect())
    }
}

#[async_trait::async_trait]
impl ChatModel for OpenAiCompat {
    async fn generate(&self, prompt: &str) -> Result<String, LlmError> {
        self.complete(prompt).await.map(|done| done.content)
    }
}

impl OpenAiCompat {
    /// One non-streaming chat completion, with its finish reason and usage so
    /// a caller can record tokens and cost. [`ChatModel::generate`] is this
    /// minus the accounting.
    ///
    /// Errors: as `generate`, plus [`LlmError::NoContent`] when the first
    /// choice's text is null or empty.
    pub async fn complete(&self, prompt: &str) -> Result<Completion, LlmError> {
        let messages = [ConversationMessage::user(prompt)];
        let done = self
            .send_chat(
                ConversationRequest {
                    messages: &messages,
                    tools: &[],
                },
                None,
            )
            .await?;
        let content = match done.message.content {
            Some(text) if !text.is_empty() => text,
            _ => {
                return Err(LlmError::NoContent {
                    finish_reason: done.finish_reason,
                });
            }
        };
        Ok(Completion {
            content,
            finish_reason: done.finish_reason,
            usage: done.usage,
        })
    }

    /// Sends one ordered conversation. Dropping this future drops its HTTP work.
    pub async fn complete_conversation(
        &self,
        request: ConversationRequest<'_>,
    ) -> Result<ConversationCompletion, LlmError> {
        self.send_chat(request, None).await
    }

    /// [`OpenAiCompat::complete_conversation`] with the call recorded through
    /// `recorder`: `begin` before the send, `finish` on every path that ends
    /// after it. Both bodies reach the recorder with this client's API key
    /// replaced by [`crate::REDACTED_API_KEY`], unless it is too short to be a
    /// secret; no header is handed over. The
    /// returned error is not scrubbed: see [`ModelCallRecorder`].
    ///
    /// Errors: as `complete_conversation`, plus [`LlmError::Recorder`]. A
    /// `begin` failure sends nothing. A `finish` failure is returned after the
    /// response, in place of the call's own result.
    pub async fn complete_conversation_recorded(
        &self,
        request: ConversationRequest<'_>,
        recorder: &dyn ModelCallRecorder,
    ) -> Result<ConversationCompletion, LlmError> {
        self.send_chat(request, Some(recorder)).await
    }

    /// The one chat send. The body is serialized once, and those exact bytes
    /// are both posted and, scrubbed, handed to the recorder.
    async fn send_chat(
        &self,
        request: ConversationRequest<'_>,
        recorder: Option<&dyn ModelCallRecorder>,
    ) -> Result<ConversationCompletion, LlmError> {
        validate_history(request.messages)?;
        let body = ChatCompletionsRequest {
            model: &self.model,
            messages: request.messages.iter().map(WireMessage::from).collect(),
            stream: false,
            response_format: self.response_format.as_ref(),
            reasoning_effort: self.reasoning_effort.as_deref(),
            tools: request.tools.iter().map(WireTool::from).collect(),
            extra: &self.request_extra,
        };
        let posted = serde_json::to_string(&body)
            .map_err(|e| LlmError::Transport(format!("chat request does not serialize: {e}")))?;
        let url = format!("{}/chat/completions", self.base_url);
        let Some(recorder) = recorder else {
            return self.exchange_chat(&url, posted, request.tools).await.result;
        };

        let scrub = KeyScrub::new(self.api_key.as_deref());
        recorder
            .begin(&ModelCallStart {
                model: &self.model,
                endpoint: &recorded_endpoint(&url, &scrub),
                request_body: scrub.text(&posted).as_bytes(),
            })
            .await
            .map_err(|error| LlmError::Recorder {
                stage: RecordStage::Begin,
                error,
                source: None,
            })?;

        let started = Instant::now();
        let exchange = self.exchange_chat(&url, posted, request.tools).await;
        let elapsed = started.elapsed();
        let response = exchange.text.as_deref().map(|text| scrub.text(text));
        let finished = recorder
            .finish(&ModelCallEnd {
                status: exchange.status,
                response_body: response.as_deref().map(str::as_bytes),
                usage: exchange.usage.as_ref(),
                outcome: exchange.outcome,
                elapsed,
            })
            .await;
        match finished {
            Ok(()) => exchange.result,
            Err(error) => Err(LlmError::Recorder {
                stage: RecordStage::Finish,
                error,
                source: exchange.result.err().map(Box::new),
            }),
        }
    }

    /// Posts `body` and reads the reply, keeping what a recorder needs on
    /// every path: the status and text when they arrived, and the usage when
    /// the body decoded.
    async fn exchange_chat(
        &self,
        url: &str,
        body: String,
        tools: &[crate::ToolDefinition],
    ) -> ChatExchange {
        let sent = self
            .authed(
                self.client
                    .post(url)
                    .header(reqwest::header::CONTENT_TYPE, "application/json")
                    .body(body.into_bytes()),
            )
            .send()
            .await;
        let resp = match sent {
            Ok(resp) => resp,
            Err(e) => return ChatExchange::cut_short(None, map_transport(e)),
        };
        let status = resp.status();
        let text = match resp.text().await {
            Ok(text) => text,
            Err(e) => return ChatExchange::cut_short(Some(status.as_u16()), map_transport(e)),
        };
        if !status.is_success() {
            return ChatExchange {
                status: Some(status.as_u16()),
                result: Err(LlmError::Status {
                    status: status.as_u16(),
                    body: text.clone(),
                }),
                text: Some(text),
                usage: None,
                outcome: ModelCallOutcome::Status,
            };
        }
        let mut parsed = match serde_json::from_str::<ChatCompletionsResponse>(&text) {
            Ok(parsed) => parsed,
            Err(e) => {
                return ChatExchange {
                    status: Some(status.as_u16()),
                    text: Some(text),
                    usage: None,
                    outcome: ModelCallOutcome::Decode,
                    result: Err(LlmError::Decode(e.to_string())),
                };
            }
        };
        let usage = parsed.usage.take().map(Usage::from);
        let result = accept_completion(parsed, usage.clone(), tools);
        ChatExchange {
            status: Some(status.as_u16()),
            text: Some(text),
            usage,
            outcome: if result.is_ok() {
                ModelCallOutcome::Completed
            } else {
                ModelCallOutcome::Rejected
            },
            result,
        }
    }
}

/// One chat exchange with what a recorder needs beside the call's result.
struct ChatExchange {
    status: Option<u16>,
    text: Option<String>,
    usage: Option<Usage>,
    outcome: ModelCallOutcome,
    result: Result<ConversationCompletion, LlmError>,
}

impl ChatExchange {
    /// The send or the body read failed, so no complete response arrived.
    fn cut_short(status: Option<u16>, error: LlmError) -> Self {
        Self {
            status,
            text: None,
            usage: None,
            outcome: if matches!(error, LlmError::Timeout { .. }) {
                ModelCallOutcome::Timeout
            } else {
                ModelCallOutcome::Transport
            },
            result: Err(error),
        }
    }
}

/// Takes the first choice of a decoded response, refusing one with no choice,
/// a repeated tool call id, or a call to a tool the request did not declare.
fn accept_completion(
    mut parsed: ChatCompletionsResponse,
    usage: Option<Usage>,
    tools: &[crate::ToolDefinition],
) -> Result<ConversationCompletion, LlmError> {
    if parsed.choices.is_empty() {
        return Err(LlmError::EmptyResult(
            "chat/completions response had zero choices".to_string(),
        ));
    }
    let first = parsed.choices.remove(0);
    let message = crate::AssistantMessage {
        content: first.message.content,
        tool_calls: first.message.tool_calls,
        reasoning: first.message.reasoning,
        reasoning_details: first.message.reasoning_details,
        extra: first.message.extra,
    };
    let mut ids = HashSet::new();
    for (index, call) in message.tool_calls.iter().enumerate() {
        if !ids.insert(call.id.clone()) {
            return Err(LlmError::DuplicateToolCallId {
                id: call.id.clone(),
                index,
            });
        }
        if !tools.is_empty() && !tools.iter().any(|tool| tool.name == call.name) {
            return Err(LlmError::UnknownToolCall {
                id: call.id.clone(),
                name: call.name.clone(),
            });
        }
    }
    Ok(ConversationCompletion {
        message,
        finish_reason: first.finish_reason,
        usage,
        extra: parsed.extra,
    })
}

fn validate_history(messages: &[ConversationMessage]) -> Result<(), LlmError> {
    if messages.is_empty() {
        return Err(LlmError::InvalidConversation {
            reason: "at least one message is required".to_owned(),
        });
    }
    let mut pending = HashSet::new();
    for (index, message) in messages.iter().enumerate() {
        match message {
            ConversationMessage::Assistant(assistant) => {
                ensure_resolved(&pending, index)?;
                pending.clear();
                let mut ids = HashSet::new();
                for call in &assistant.tool_calls {
                    if !ids.insert(call.id.clone()) {
                        return Err(LlmError::DuplicateToolCallId {
                            id: call.id.clone(),
                            index,
                        });
                    }
                }
                pending = ids;
            }
            ConversationMessage::Tool { tool_call_id, .. } => {
                if pending.is_empty() {
                    return Err(LlmError::InvalidConversation {
                        reason: format!(
                            "tool result `{tool_call_id}` has no preceding pending call"
                        ),
                    });
                }
                if !pending.remove(tool_call_id) {
                    return Err(LlmError::DuplicateToolResult {
                        id: tool_call_id.clone(),
                    });
                }
            }
            ConversationMessage::System { .. } | ConversationMessage::User { .. } => {
                ensure_resolved(&pending, index)?;
                pending.clear();
            }
        }
    }
    if matches!(messages.last(), Some(ConversationMessage::Assistant(assistant)) if !assistant.tool_calls.is_empty())
    {
        return Err(LlmError::InvalidConversation {
            reason: "an outbound history cannot end with unresolved tool calls".to_owned(),
        });
    }
    ensure_resolved(&pending, messages.len())
}

fn ensure_resolved(pending: &HashSet<String>, index: usize) -> Result<(), LlmError> {
    if pending.is_empty() {
        Ok(())
    } else {
        Err(LlmError::InvalidConversation {
            reason: format!("unresolved tool calls before message {index}: {pending:?}"),
        })
    }
}

#[cfg(test)]
#[path = "embedding_report_tests.rs"]
mod embedding_report_tests;

#[cfg(test)]
#[path = "call_record_tests.rs"]
mod call_record_tests;

#[cfg(test)]
mod tests {
    // Not a fixture-server use: `bounded_embed_maps_declared_timeout_to_timeout_error`
    // binds its own silent listener (accept-then-never-reply), which the shared
    // replaying server deliberately cannot express.
    use std::net::TcpListener;

    use hylla_test_support::fixture_server::spawn_fixture_server;

    use super::*;

    /// Generous enough that a local fixture answers well inside it; any hang
    /// still ends red instead of stalling the suite.
    const TEST_BOUND: Duration = Duration::from_secs(10);

    fn width(width: u32, request: bool) -> DeclaredWidth {
        DeclaredWidth {
            width: NonZeroU32::new(width).expect("non-zero fixture width"),
            request,
        }
    }

    fn timed(base_url: impl Into<String>, model: &str) -> OpenAiCompat {
        OpenAiCompat::new(base_url, model, None, TEST_BOUND, TEST_BOUND)
            .expect("timed client builds")
    }

    /// `embed()` against a server replaying the REAL captured Ollama fixture
    /// exercises URL formation, the HTTP send, the success-status branch, and
    /// the JSON decode all the way to the returned vectors — the exact path
    /// the fast tier previously never executed.
    #[tokio::test]
    async fn embed_executes_full_request_response_path_against_real_fixture() {
        let fixture = include_str!("../tests/fixtures/embeddings_response.json");
        let base_url = spawn_fixture_server(200, fixture.as_bytes().to_vec());

        let adapter = timed(base_url, "qwen3-embedding:8b");
        let vectors = adapter
            .embed(&["hello world", "second string"])
            .await
            .expect("embed against fixture server");

        assert_eq!(vectors.len(), 2);
        assert!(!vectors[0].is_empty());
        assert!(!vectors[1].is_empty());
    }

    #[test]
    fn embedding_wire_response_roundtrip_preserves_provider_input_usage() {
        let supplied = serde_json::json!({
            "object": "list",
            "data": [{ "embedding": [0.25, -0.5, 0.75] }],
            "usage": { "prompt_tokens": 17, "total_tokens": 17 }
        });
        let decoded: EmbeddingsResponse =
            serde_json::from_value(supplied.clone()).expect("valid embedding response");
        assert_eq!(decoded.data.len(), 1);
        assert_eq!(decoded.data[0].embedding, vec![0.25, -0.5, 0.75]);

        // Accounting must survive the production decoder before a caller can report it.
        let report = serde_json::to_value(decoded).expect("serialize decoded response");
        assert_eq!(
            report.get("usage"),
            supplied.get("usage"),
            "embedding response decoding must preserve provider-reported input usage"
        );
    }

    /// A non-2xx response maps to `LlmError::Status`, preserving the body —
    /// exercises the status-branch that a mutated/regressed adapter could
    /// silently skip.
    #[tokio::test]
    async fn embed_maps_non_success_status_to_status_error() {
        let base_url = spawn_fixture_server(500, b"internal error".to_vec());
        let adapter = timed(base_url, "qwen3-embedding:8b");

        let err = adapter
            .embed(&["hello"])
            .await
            .expect_err("non-2xx must error");

        match err {
            LlmError::Status { status, body } => {
                assert_eq!(status, 500);
                assert_eq!(body, "internal error");
            }
            other => panic!("expected LlmError::Status, got {other:?}"),
        }
    }

    /// A 2xx response with a body that isn't valid `EmbeddingsResponse` JSON
    /// maps to `LlmError::Decode` — exercises the decode branch distinctly
    /// from the status branch.
    #[tokio::test]
    async fn embed_maps_malformed_json_to_decode_error() {
        let base_url = spawn_fixture_server(200, b"not json at all".to_vec());
        let adapter = timed(base_url, "qwen3-embedding:8b");

        let err = adapter
            .embed(&["hello"])
            .await
            .expect_err("malformed body must error");

        assert!(matches!(err, LlmError::Decode(_)), "got {err:?}");
    }

    /// A well-formed but count-mismatched response (fewer vectors than
    /// inputs) maps to `LlmError::EmptyResult` rather than silently returning
    /// a short/empty vector list — the exact regression the mutation test in
    /// QA's finding (always-empty `embed`) would otherwise slip through.
    #[tokio::test]
    async fn embed_maps_vector_count_mismatch_to_empty_result_error() {
        let base_url = spawn_fixture_server(200, br#"{"object":"list","data":[]}"#.to_vec());
        let adapter = timed(base_url, "qwen3-embedding:8b");

        let err = adapter
            .embed(&["hello", "world"])
            .await
            .expect_err("count mismatch must error");

        assert!(matches!(err, LlmError::EmptyResult(_)), "got {err:?}");
    }

    /// A request to a port nothing is listening on maps to `LlmError::Transport`
    /// — the connection-refused branch `reqwest::Client::send` surfaces.
    #[tokio::test]
    async fn embed_maps_connection_refused_to_transport_error() {
        // Port 0 is never a valid connect target (it's the "any" wildcard,
        // not a listener), so the OS refuses the connection immediately —
        // deterministic and fast, no bound-then-dropped-listener race.
        let adapter = timed("http://127.0.0.1:0", "qwen3-embedding:8b");

        let err = adapter.embed(&["hello"]).await.expect_err("must error");

        assert!(matches!(err, LlmError::Transport(_)), "got {err:?}");
    }

    /// A server that ACCEPTS and never replies must surface
    /// `LlmError::Timeout`, not `Transport` — the declared bound firing is a
    /// distinct, assertable class. `connect_phase` is deliberately NOT
    /// asserted (reqwest 0.13 does not document its value here).
    #[tokio::test]
    async fn bounded_embed_maps_declared_timeout_to_timeout_error() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback port");
        let addr = listener.local_addr().expect("read bound addr");
        // Hold the accepted stream so the peer stays connected but silent;
        // the listener must outlive the call or the OS would refuse instead.
        std::thread::spawn(move || {
            let held = listener.accept();
            std::thread::sleep(Duration::from_secs(5));
            drop(held);
        });

        let bounded = OpenAiCompat::bounded(
            format!("http://{addr}"),
            "qwen3-embedding:8b",
            None,
            Duration::from_millis(150),
            Duration::from_millis(150),
            width(3, false),
        )
        .expect("bounded client builds");

        let err = bounded
            .as_arc()
            .embed(&["hello"])
            .await
            .expect_err("silent peer must time out");

        assert!(matches!(err, LlmError::Timeout { .. }), "got {err:?}");
    }

    /// The chat leg shares the sole ctor, so the declared bound must end a
    /// generation against a silent peer exactly as it ends an embedding.
    #[tokio::test]
    async fn generate_maps_declared_timeout_to_timeout_error() {
        let silent = hylla_test_support::fixture_server::spawn_silent_server();
        let chat = OpenAiCompat::new(
            silent,
            "z-ai/glm-5.3-flash",
            None,
            Duration::from_millis(150),
            Duration::from_millis(150),
        )
        .expect("timed client builds");

        let err = tokio::time::timeout(TEST_BOUND, chat.generate("Say OK"))
            .await
            .expect("declared bound must end the call before the hang guard")
            .expect_err("silent peer must time out");

        assert!(matches!(err, LlmError::Timeout { .. }), "got {err:?}");
    }

    /// The discriminator's REASON FOR EXISTING: a refused connection must stay
    /// `Transport`. Without this arm the `Timeout` variant proves nothing —
    /// mapping every failure to `Timeout` would also pass the timeout test.
    #[tokio::test]
    async fn bounded_embed_keeps_connection_refused_as_transport_error() {
        let bounded = OpenAiCompat::bounded(
            "http://127.0.0.1:1",
            "qwen3-embedding:8b",
            None,
            Duration::from_millis(150),
            Duration::from_millis(150),
            width(3, false),
        )
        .expect("bounded client builds");

        let err = bounded
            .as_arc()
            .embed(&["hello"])
            .await
            .expect_err("closed port must error");

        assert!(matches!(err, LlmError::Transport(_)), "got {err:?}");
    }

    /// `generate()` against a server replaying the REAL captured Ollama
    /// fixture exercises the same URL/send/status/decode/extract path as
    /// `embed()`, proving the chat-completions leg isn't a rubber stamp of
    /// the embeddings leg's tests.
    #[tokio::test]
    async fn generate_executes_full_request_response_path_against_real_fixture() {
        let fixture = include_str!("../tests/fixtures/chat_completions_response.json");
        let base_url = spawn_fixture_server(200, fixture.as_bytes().to_vec());

        let adapter = timed(base_url, "z-ai/glm-5.3-flash");
        let reply = adapter
            .generate("Say OK")
            .await
            .expect("generate against fixture server");

        assert_eq!(reply, "OK");
    }

    /// A non-2xx response from the chat-completions endpoint maps to
    /// `LlmError::Status`, mirroring the embeddings-leg status branch.
    #[tokio::test]
    async fn generate_maps_non_success_status_to_status_error() {
        let base_url = spawn_fixture_server(503, b"unavailable".to_vec());
        let adapter = timed(base_url, "z-ai/glm-5.3-flash");

        let err = adapter
            .generate("Say OK")
            .await
            .expect_err("non-2xx must error");

        match err {
            LlmError::Status { status, body } => {
                assert_eq!(status, 503);
                assert_eq!(body, "unavailable");
            }
            other => panic!("expected LlmError::Status, got {other:?}"),
        }
    }

    /// A well-formed response with zero `choices` maps to `LlmError::EmptyResult`
    /// rather than panicking on `remove(0)` of an empty `Vec` — exercises the
    /// empty-choices guard that sits directly before the indexed removal.
    #[tokio::test]
    async fn generate_maps_zero_choices_to_empty_result_error() {
        let base_url = spawn_fixture_server(200, br#"{"choices":[]}"#.to_vec());
        let adapter = timed(base_url, "z-ai/glm-5.3-flash");

        let err = adapter
            .generate("Say OK")
            .await
            .expect_err("zero choices must error");

        assert!(matches!(err, LlmError::EmptyResult(_)), "got {err:?}");
    }

    /// Two three-wide vectors: the width the declared-width tests pin.
    const THREE_WIDE: &[u8] = br#"{"object":"list","data":[{"object":"embedding","embedding":[0.1,0.2,0.3]},{"object":"embedding","embedding":[0.4,0.5,0.6]}]}"#;

    fn three() -> NonZeroU32 {
        NonZeroU32::new(3).expect("non-zero")
    }

    /// The one request the fixture recorded. The server logs before it replies,
    /// so a returned `embed` guarantees the entry exists.
    fn posted(
        seen: &std::sync::Mutex<Vec<hylla_test_support::fixture_server::RecordedRequest>>,
    ) -> serde_json::Value {
        let log = seen.lock().expect("fixture log");
        assert_eq!(log.len(), 1, "exactly one request");
        log[0].json()
    }

    /// The wire body carries the declared width when the operator asked for it.
    #[tokio::test]
    async fn embed_sends_declared_dimensions_on_the_wire() {
        let (base_url, seen) = hylla_test_support::fixture_server::spawn_recording_fixture_server(
            200,
            THREE_WIDE.to_vec(),
        );
        let adapter =
            timed(base_url, "openai/text-embedding-3-small").with_declared_width(DeclaredWidth {
                width: three(),
                request: true,
            });

        let vectors = adapter.embed(&["a", "b"]).await.expect("embed");

        assert_eq!(vectors.len(), 2);
        let body = posted(&seen);
        assert_eq!(body["dimensions"], 3, "body: {body}");
        assert_eq!(body["model"], "openai/text-embedding-3-small");
    }

    mod request_building {
        use super::*;

        #[tokio::test]
        async fn a_non_ascii_embedding_key_is_refused_without_echoing_it() {
            const KEY: &str = "fixture-über";
            let adapter = OpenAiCompat::new(
                "http://127.0.0.1:0",
                "m",
                Some(KEY.to_owned()),
                TEST_BOUND,
                TEST_BOUND,
            )
            .expect("client builds");
            let err = adapter
                .embed(&["hello"])
                .await
                .expect_err("invalid bearer header");
            assert!(
                matches!(&err, LlmError::Transport(reason) if reason.contains("builder error"))
            );
            assert!(!err.to_string().contains(KEY));
        }
    }

    /// A key read at the first request: the answer it reads is sent as the bearer token,
    /// and a key that is not there fails before any request is sent, with its own reason.
    #[tokio::test]
    async fn a_key_read_later_is_sent_when_found_and_nothing_is_sent_without_it() {
        struct Later(Result<&'static str, &'static str>);
        #[async_trait::async_trait]
        impl crate::traits::ApiKeyLater for Later {
            async fn api_key(&self) -> Result<String, LlmError> {
                self.0
                    .map(str::to_owned)
                    .map_err(|reason| LlmError::ApiKeyUnavailable {
                        reason: reason.to_owned(),
                    })
            }
        }
        let declared = DeclaredWidth {
            width: three(),
            request: false,
        };
        let cases = [
            ("the key is found", Ok("sk-fake-later"), 1),
            ("the key is not there", Err("KEY is unset or blank"), 0),
        ];
        for (case, key, requests) in cases {
            let (base_url, seen) =
                hylla_test_support::fixture_server::spawn_recording_fixture_server(
                    200,
                    THREE_WIDE.to_vec(),
                );
            let embedder =
                timed(base_url, "m").into_bounded_with_key_later(declared, Arc::new(Later(key)));

            let got = embedder.as_arc().embed(&["a", "b"]).await;

            let log = seen.lock().expect("fixture log");
            assert_eq!(log.len(), requests, "{case}");
            match key {
                Ok(value) => {
                    got.expect(case);
                    assert_eq!(
                        log[0].header_values("authorization"),
                        [format!("Bearer {value}").as_str()],
                        "{case}"
                    );
                }
                Err(reason) => assert!(
                    matches!(&got, Err(LlmError::ApiKeyUnavailable { reason: r }) if r == reason),
                    "{case}: {got:?}"
                ),
            }
        }
    }

    /// Not asked = not sent: a model without shortening support refuses the
    /// field, so a declared width alone must not add it.
    #[tokio::test]
    async fn embed_omits_dimensions_unless_requested() {
        let (base_url, seen) = hylla_test_support::fixture_server::spawn_recording_fixture_server(
            200,
            THREE_WIDE.to_vec(),
        );
        let adapter =
            timed(base_url, "text-embedding-ada-002").with_declared_width(DeclaredWidth {
                width: three(),
                request: false,
            });

        adapter.embed(&["a", "b"]).await.expect("embed");

        let body = posted(&seen);
        assert!(body.get("dimensions").is_none(), "body: {body}");
    }

    /// A provider that returns a width other than the declared one is refused
    /// with both widths named, never passed on.
    #[tokio::test]
    async fn embed_refuses_a_width_other_than_declared() {
        let base_url = spawn_fixture_server(200, THREE_WIDE.to_vec());
        let adapter = timed(base_url, "m").with_declared_width(DeclaredWidth {
            width: NonZeroU32::new(4).expect("non-zero"),
            request: true,
        });

        let err = adapter
            .embed(&["a", "b"])
            .await
            .expect_err("width mismatch must error");

        match err {
            LlmError::WidthMismatch {
                declared,
                returned,
                index,
            } => {
                assert_eq!((declared, returned, index), (4, 3, 0));
            }
            other => panic!("expected WidthMismatch, got {other:?}"),
        }
    }

    /// One short vector among correct ones is still caught, at its index.
    #[tokio::test]
    async fn embed_names_the_first_vector_off_the_declared_width() {
        let ragged =
            br#"{"object":"list","data":[{"embedding":[0.1,0.2,0.3]},{"embedding":[0.4,0.5]}]}"#;
        let base_url = spawn_fixture_server(200, ragged.to_vec());
        let adapter = timed(base_url, "m").with_declared_width(DeclaredWidth {
            width: three(),
            request: false,
        });

        let err = adapter.embed(&["a", "b"]).await.expect_err("ragged");

        assert!(
            matches!(
                err,
                LlmError::WidthMismatch {
                    declared: 3,
                    returned: 2,
                    index: 1
                }
            ),
            "got {err:?}"
        );
    }

    /// The embeddings request serializes exactly the OpenAI-compatible shape
    /// (`model` + `input` array) that Ollama's `/v1/embeddings` expects — a
    /// pure serde round-trip, not a network call.
    #[test]
    fn embeddings_request_serializes_model_and_input() {
        let inputs = ["hello world", "second string"];
        let req = EmbeddingsRequest {
            model: "qwen3-embedding:8b",
            input: &inputs,
            dimensions: None,
        };
        let json = serde_json::to_value(&req).expect("serialize");
        assert!(json.get("dimensions").is_none(), "json: {json}");
        assert_eq!(json["model"], "qwen3-embedding:8b");
        assert_eq!(json["input"][0], "hello world");
        assert_eq!(json["input"][1], "second string");
    }

    /// Deserializes a REAL captured response from a live Ollama instance
    /// (`crates/hylla-llm/tests/fixtures/embeddings_response.json`, produced
    /// by `curl http://localhost:11434/v1/embeddings` against
    /// `qwen3-embedding:8b`) — proves the adapter's response shape matches an
    /// actual provider, not an invented one.
    #[test]
    fn embeddings_response_parses_real_ollama_fixture() {
        let raw = include_str!("../tests/fixtures/embeddings_response.json");
        let parsed: EmbeddingsResponse = serde_json::from_str(raw).expect("parse fixture");
        assert_eq!(parsed.data.len(), 2);
        assert!(!parsed.data[0].embedding.is_empty());
        assert!(!parsed.data[1].embedding.is_empty());
        assert_eq!(
            parsed.data[0].embedding.len(),
            parsed.data[1].embedding.len()
        );
    }

    /// The chat-completions request serializes non-streaming with a single
    /// user message.
    #[test]
    fn chat_completions_request_serializes_single_user_message() {
        let messages = [ConversationMessage::user("Say OK")];
        let req = ChatCompletionsRequest {
            model: "z-ai/glm-5.3-flash",
            messages: messages.iter().map(WireMessage::from).collect(),
            stream: false,
            response_format: None,
            reasoning_effort: None,
            tools: vec![],
            extra: &serde_json::Map::new(),
        };
        let json = serde_json::to_value(&req).expect("serialize");
        assert_eq!(json["model"], "z-ai/glm-5.3-flash");
        assert_eq!(json["stream"], false);
        assert_eq!(json["messages"][0]["role"], "user");
        assert_eq!(json["messages"][0]["content"], "Say OK");
        assert!(
            json.get("response_format").is_none(),
            "an undeclared schema must not appear on the wire: {json}"
        );
        assert!(
            json.get("reasoning_effort").is_none(),
            "an undeclared effort must not appear on the wire: {json}"
        );
    }

    /// A DECLARED reasoning effort reaches the POSTED BYTES verbatim, and an
    /// undeclared one leaves the key off entirely.
    ///
    /// Driven through `generate()` against a recording server for the same
    /// reason the `response_format` pair is: a client holding the binding and
    /// one without it are indistinguishable until a request leaves, so only the
    /// posted body can see the line under test. Both arms share ONE instrument
    /// so the "absent" half cannot pass by no request having been sent. The
    /// token is deliberately NOT one of Hylla's own tiers: the adapter owes the
    /// endpoint whatever was declared, never a set it recognises.
    #[tokio::test]
    async fn a_declared_reasoning_effort_rides_the_posted_chat_body_verbatim() {
        let fixture = include_str!("../tests/fixtures/chat_completions_response.json");
        let (base_url, seen) = hylla_test_support::fixture_server::spawn_recording_fixture_server(
            200,
            fixture.as_bytes().to_vec(),
        );

        timed(base_url.clone(), "m")
            .with_reasoning_effort("xhigh")
            .generate("Say OK")
            .await
            .expect("declared-effort generation reaches the fixture");
        timed(base_url, "m")
            .generate("Say OK")
            .await
            .expect("undeclared generation reaches the fixture");

        let posted = seen.lock().expect("recorder log").clone();
        assert_eq!(posted.len(), 2, "both calls left the machine: {posted:?}");

        let with = posted[0].json();
        assert_eq!(
            with["reasoning_effort"], "xhigh",
            "the declaration must ride VERBATIM: {with}"
        );

        let without = posted[1].json();
        assert!(
            without.get("reasoning_effort").is_none(),
            "an undeclared effort must not appear on the wire: {without}"
        );
    }

    /// A token outside Hylla's own tier vocabulary still reaches the endpoint —
    /// the effort domain is the PROVIDER's, and "varies by model" is the
    /// documented rule, so an adapter-side filter would refuse a value the
    /// endpoint accepts (Hylla hardcodes nothing).
    ///
    /// No production surface can hand over `minimal` today: the one caller
    /// passes `ReasoningEffort::as_str()`, whose domain is the compiled set. The
    /// lock is on the ADAPTER anyway, because the compiled set is the defect
    /// (`docs/DEFERRED.md` AF59) — opening it must not also need a change here,
    /// and a filter added meanwhile would be invisible until it was.
    #[tokio::test]
    async fn an_effort_token_hylla_does_not_know_still_reaches_the_endpoint() {
        let fixture = include_str!("../tests/fixtures/chat_completions_response.json");
        let (base_url, seen) = hylla_test_support::fixture_server::spawn_recording_fixture_server(
            200,
            fixture.as_bytes().to_vec(),
        );

        timed(base_url, "m")
            .with_reasoning_effort("minimal")
            .generate("Say OK")
            .await
            .expect("an unrecognised token is still sent");

        let posted = seen.lock().expect("recorder log").clone();
        assert_eq!(posted[0].json()["reasoning_effort"], "minimal");
    }

    /// A DECLARED `response_format` reaches the POSTED BYTES verbatim, and an
    /// undeclared one leaves the key off the posted bytes entirely.
    ///
    /// Driven through `generate()` against a recording server, never assembled
    /// by hand: a test that fills `ChatCompletionsRequest` itself re-implements
    /// the one line under test, so deleting that line stays green. Both arms run
    /// on ONE instrument so the "absent" half cannot pass by the request never
    /// having been sent.
    #[tokio::test]
    async fn a_declared_response_format_rides_the_posted_chat_body_verbatim() {
        let fixture = include_str!("../tests/fixtures/chat_completions_response.json");
        let (base_url, seen) = hylla_test_support::fixture_server::spawn_recording_fixture_server(
            200,
            fixture.as_bytes().to_vec(),
        );

        let declared = r#"{"type":"json_schema","json_schema":{"name":"verdict","strict":true}}"#;
        timed(base_url.clone(), "m")
            .with_response_format(declared)
            .expect("a JSON object is accepted")
            .generate("Say OK")
            .await
            .expect("declared-format generation reaches the fixture");
        timed(base_url, "m")
            .generate("Say OK")
            .await
            .expect("undeclared generation reaches the fixture");

        let posted = seen.lock().expect("recorder log").clone();
        assert_eq!(posted.len(), 2, "both calls left the machine: {posted:?}");

        assert_eq!(posted[0].request_line, "POST /chat/completions HTTP/1.1");
        let with = posted[0].json();
        assert_eq!(
            with["response_format"],
            serde_json::from_str::<serde_json::Value>(declared).expect("declared is JSON"),
            "the declaration must ride VERBATIM: {with}"
        );

        let without = posted[1].json();
        assert!(
            without.get("response_format").is_none(),
            "an undeclared schema must not appear on the wire: {without}"
        );
    }

    /// A declaration Hylla cannot send is refused when the client is built —
    /// before any request — and the two causes are DIFFERENT typed variants, so
    /// rewording either message cannot make a test pass against the wrong one.
    #[test]
    fn an_unusable_response_format_declaration_is_refused_at_build() {
        let not_json = timed("http://127.0.0.1:1/v1", "m")
            .with_response_format("{nope")
            .err()
            .expect("unparseable JSON is refused");
        assert!(
            matches!(&not_json, LlmError::UnparseableResponseFormat { .. }),
            "{not_json:?}"
        );

        // Every non-object JSON kind, so the refusal ranges over the shape
        // domain rather than over one example of it.
        for (declared, kind) in [
            ("\"text\"", "string"),
            ("7", "number"),
            ("true", "boolean"),
            ("null", "null"),
            ("[{}]", "array"),
        ] {
            let err = timed("http://127.0.0.1:1/v1", "m")
                .with_response_format(declared)
                .err()
                .unwrap_or_else(|| panic!("a JSON {kind} is refused"));
            assert!(
                matches!(&err, LlmError::NonObjectResponseFormat { found } if *found == kind),
                "{declared}: {err:?}"
            );
        }
    }

    /// OpenRouter's provider pin plus a reasoning budget: the declaration
    /// `request_extra` exists to carry.
    const OPENROUTER_EXTRA: &str = r#"{"provider":{"only":["together"],"allow_fallbacks":false,"require_parameters":true},"reasoning":{"max_tokens":2048}}"#;

    /// Declared extra fields reach the POSTED BYTES unchanged at the top level,
    /// beside Hylla's own fields; an undeclared client posts none. One
    /// recorder serves both arms so the absent half cannot pass unsent.
    #[tokio::test]
    async fn declared_request_extra_rides_the_posted_chat_body_unchanged() {
        let fixture = include_str!("../tests/fixtures/chat_completions_response.json");
        let (base_url, seen) = hylla_test_support::fixture_server::spawn_recording_fixture_server(
            200,
            fixture.as_bytes().to_vec(),
        );

        timed(base_url.clone(), "z-ai/glm-5.3-flash")
            .with_reasoning_effort("low")
            .with_request_extra(OPENROUTER_EXTRA)
            .expect("a non-colliding object is accepted")
            .complete("Say OK")
            .await
            .expect("declared-extra completion reaches the fixture");
        timed(base_url, "z-ai/glm-5.3-flash")
            .complete("Say OK")
            .await
            .expect("undeclared completion reaches the fixture");

        let posted = seen.lock().expect("recorder log").clone();
        assert_eq!(posted.len(), 2, "both calls left the machine: {posted:?}");

        let with = posted[0].json();
        let declared: serde_json::Value =
            serde_json::from_str(OPENROUTER_EXTRA).expect("fixture is JSON");
        for (key, value) in declared.as_object().expect("fixture is an object") {
            assert_eq!(&with[key], value, "`{key}` must ride unchanged: {with}");
        }
        assert_eq!(with["model"], "z-ai/glm-5.3-flash", "{with}");
        assert_eq!(with["reasoning_effort"], "low", "{with}");
        assert_eq!(with["messages"][0]["content"], "Say OK", "{with}");

        let without = posted[1].json();
        for key in ["provider", "reasoning"] {
            assert!(without.get(key).is_none(), "undeclared `{key}`: {without}");
        }
    }

    /// Every key Hylla sets is refused as an extra, naming the key, ranged over
    /// the adapter's own derived set rather than a hand list. The positive
    /// control pins that the derived set is not vacuous.
    #[test]
    fn a_request_extra_key_hylla_sets_is_refused_naming_the_key() {
        let owned = chat_keys_hylla_sets().expect("request type serializes");
        for expected in [
            "model",
            "messages",
            "stream",
            "response_format",
            "reasoning_effort",
        ] {
            assert!(
                owned.iter().any(|k| k == expected),
                "{expected} missing from {owned:?}"
            );
        }

        for key in &owned {
            let declared = format!(r#"{{"provider":{{}},"{key}":1}}"#);
            let err = timed("http://127.0.0.1:1/v1", "m")
                .with_request_extra(&declared)
                .err()
                .unwrap_or_else(|| panic!("`{key}` must be refused"));
            assert!(
                matches!(&err, LlmError::RequestExtraCollision { key: named } if named == key),
                "{key}: {err:?}"
            );
            assert!(err.to_string().contains(key.as_str()), "{err}");
        }
    }

    /// Unparseable and non-object declarations are refused at build, each as
    /// its own variant, over every non-object JSON kind.
    #[test]
    fn an_unusable_request_extra_is_refused_at_build() {
        let not_json = timed("http://127.0.0.1:1/v1", "m")
            .with_request_extra("{nope")
            .err()
            .expect("unparseable JSON is refused");
        assert!(
            matches!(&not_json, LlmError::UnparseableRequestExtra { .. }),
            "{not_json:?}"
        );

        for (declared, kind) in [
            ("\"text\"", "string"),
            ("7", "number"),
            ("true", "boolean"),
            ("null", "null"),
            ("[{}]", "array"),
        ] {
            let err = timed("http://127.0.0.1:1/v1", "m")
                .with_request_extra(declared)
                .err()
                .unwrap_or_else(|| panic!("a JSON {kind} is refused"));
            assert!(
                matches!(&err, LlmError::NonObjectRequestExtra { found } if *found == kind),
                "{declared}: {err:?}"
            );
        }
    }

    /// `content: null` — a reasoning model out of budget — is the typed
    /// no-content error carrying `finish_reason`, and so is an empty string.
    #[tokio::test]
    async fn a_reply_with_no_content_names_its_finish_reason() {
        for (body, want) in [
            (
                r#"{"choices":[{"message":{"role":"assistant","content":null,"reasoning":"..."},"finish_reason":"length"}]}"#,
                Some("length"),
            ),
            (
                r#"{"choices":[{"message":{"role":"assistant","content":""},"finish_reason":"stop"}]}"#,
                Some("stop"),
            ),
            (r#"{"choices":[{"message":{"content":null}}]}"#, None),
        ] {
            let base_url = spawn_fixture_server(200, body.as_bytes().to_vec());
            let err = timed(base_url, "m")
                .generate("Say OK")
                .await
                .expect_err("no content must error");
            match &err {
                LlmError::NoContent { finish_reason } => {
                    assert_eq!(finish_reason.as_deref(), want, "{body}");
                }
                other => panic!("expected NoContent for {body}, got {other:?}"),
            }
            if let Some(reason) = want {
                assert!(err.to_string().contains(reason), "{err}");
            }
        }
    }

    /// Usage is decoded and returned: OpenRouter's cost and reasoning share
    /// when sent, the three counts alone from Ollama, and `None` when the
    /// endpoint sends no usage object.
    #[tokio::test]
    async fn usage_is_decoded_and_returned_with_the_completion() {
        let openrouter = r#"{"choices":[{"message":{"content":"OK"},"finish_reason":"stop"}],"usage":{"prompt_tokens":10,"completion_tokens":15,"total_tokens":25,"completion_tokens_details":{"reasoning_tokens":5},"cost":0.0012}}"#;
        let done = timed(
            spawn_fixture_server(200, openrouter.as_bytes().to_vec()),
            "m",
        )
        .complete("Say OK")
        .await
        .expect("completion");
        assert_eq!(
            done,
            Completion {
                content: "OK".to_owned(),
                finish_reason: Some("stop".to_owned()),
                usage: Some(Usage {
                    prompt_tokens: 10,
                    completion_tokens: 15,
                    total_tokens: 25,
                    reasoning_tokens: Some(5),
                    cost: Some(0.0012),
                }),
            }
        );

        let ollama = include_str!("../tests/fixtures/chat_completions_response.json");
        let done = timed(spawn_fixture_server(200, ollama.as_bytes().to_vec()), "m")
            .complete("Say OK")
            .await
            .expect("completion");
        assert_eq!(
            done.usage,
            Some(Usage {
                prompt_tokens: 12,
                completion_tokens: 50,
                total_tokens: 62,
                reasoning_tokens: None,
                cost: None,
            })
        );

        let bare = br#"{"choices":[{"message":{"content":"OK"}}]}"#;
        let done = timed(spawn_fixture_server(200, bare.to_vec()), "m")
            .complete("Say OK")
            .await
            .expect("completion");
        assert_eq!(done.usage, None);
    }

    /// Deserializes a REAL captured response from a live Ollama instance
    /// (`crates/hylla-llm/tests/fixtures/chat_completions_response.json`,
    /// produced by `curl http://localhost:11434/v1/chat/completions` against
    /// `qwen3:30b`) — proves the response shape matches an actual provider.
    #[test]
    fn chat_completions_response_parses_real_ollama_fixture() {
        let raw = include_str!("../tests/fixtures/chat_completions_response.json");
        let parsed: ChatCompletionsResponse = serde_json::from_str(raw).expect("parse fixture");
        assert_eq!(parsed.choices.len(), 1);
        assert_eq!(parsed.choices[0].message.content.as_deref(), Some("OK"));
    }

    /// `model_id()` returns exactly the model this instance was constructed
    /// with — this is the field per-model thresholds key off.
    #[test]
    fn model_id_returns_constructed_model() {
        let adapter = timed("http://localhost:11434/v1", "qwen3-embedding:8b");
        assert_eq!(Embedder::model_id(&adapter), "qwen3-embedding:8b");
    }

    /// `bounded()` mints the wrapper on the authless arm and carries the model
    /// through — the ONE path by which a `BoundedEmbedder` can exist in prod.
    #[test]
    fn bounded_mints_wrapper_carrying_the_constructed_model() {
        let bounded = OpenAiCompat::bounded(
            "http://localhost:11434/v1",
            "m",
            None,
            Duration::from_secs(30),
            Duration::from_secs(5),
            width(3, false),
        )
        .expect("bounded client builds");
        assert_eq!(bounded.as_arc().model_id(), "m");
    }

    /// Every `BoundedEmbedder` a runtime can hold checks its width: the minted
    /// wrapper refuses a vector off the width it was bound to.
    #[tokio::test]
    async fn bounded_refuses_a_width_other_than_the_bound_one() {
        let base_url = spawn_fixture_server(
            200,
            br#"{"object":"list","data":[{"embedding":[0.1,0.2]}]}"#.to_vec(),
        );
        let bounded =
            OpenAiCompat::bounded(base_url, "m", None, TEST_BOUND, TEST_BOUND, width(3, false))
                .expect("bounded client builds");

        let err = bounded
            .as_arc()
            .embed(&["a"])
            .await
            .expect_err("a two-wide vector under a three-wide binding");

        assert!(
            matches!(
                err,
                LlmError::WidthMismatch {
                    declared: 3,
                    returned: 2,
                    index: 0
                }
            ),
            "{err:?}"
        );
    }
}
