//! An OpenAI-compatible `reqwest` adapter implementing `Embedder` and
//! `ChatModel` against `/v1/embeddings` and `/v1/chat/completions`.
//!
//! The openai-compat wire adapter — a SUPPORTED backend, NOT an implicit
//! default (DL-41 / SPEC §7.7: no bundled default, fail-loud when the endpoint
//! is unconfigured; the operator picks OpenAI/vLLM/Ollama). One wire shape
//! covers OpenAI/vLLM (bearer-authed) AND Ollama's `http://localhost:11434/v1`
//! (no auth) without provider-specific branches; auth is per-instance
//! ([`OpenAiCompat::new`]'s `api_key`) so an authless local endpoint and an
//! authed hosted one share this code.

use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::bounded::BoundedEmbedder;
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
    /// e.g. `"http://localhost:11434/v1"` — no trailing slash assumed; paths
    /// are joined with an explicit `/`.
    base_url: String,
    model: String,
    /// Bearer token sent as `Authorization: Bearer <token>` on every request,
    /// or `None` for an authless endpoint (e.g. a local Ollama). Held as the
    /// resolved SECRET VALUE, never serialized (INV-205: values are
    /// spawn-time-only); the caller resolves it from its key env var.
    api_key: Option<String>,
    /// `None` = no width declared to this client; downstream storage still
    /// refuses a vector that does not fit its index.
    width: Option<DeclaredWidth>,
}

impl OpenAiCompat {
    /// The SOLE ctor. Both timeouts are REQUIRED positionally because reqwest's
    /// async client defaults to NO timeout, and a hung provider is a silent
    /// failure (HYLLA §1, §8): no build can reach an untimed client.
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
            base_url: base_url.into(),
            model: model.into(),
            api_key,
            width: None,
        })
    }

    /// Binds the declared vector width: every response is checked against it,
    /// and the request asks for it when `declared.request` is set.
    #[must_use]
    pub fn with_declared_width(mut self, declared: DeclaredWidth) -> Self {
        self.width = Some(declared);
        self
    }

    /// Wraps an already-timed client as a [`BoundedEmbedder`]. Sound because
    /// [`OpenAiCompat::new`] is the only ctor and it requires both timeouts.
    #[must_use]
    pub fn into_bounded(self) -> BoundedEmbedder {
        BoundedEmbedder::new(Arc::new(self))
    }

    /// [`OpenAiCompat::new`] wrapped as the [`BoundedEmbedder`] embedding
    /// runtimes demand.
    ///
    /// Errors: as [`OpenAiCompat::new`].
    pub fn bounded(
        base_url: impl Into<String>,
        model: impl Into<String>,
        api_key: Option<String>,
        request_timeout: Duration,
        connect_timeout: Duration,
    ) -> Result<BoundedEmbedder, LlmError> {
        Ok(Self::new(base_url, model, api_key, request_timeout, connect_timeout)?.into_bounded())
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
struct EmbeddingDatum {
    embedding: Vec<f32>,
}

/// Response body for `POST /v1/embeddings` (OpenAI-compatible shape, verified
/// live against Ollama's `/v1/embeddings`: `{"object":"list","data":[...]}`).
#[derive(Debug, Deserialize)]
struct EmbeddingsResponse {
    data: Vec<EmbeddingDatum>,
}

/// Request body for `POST /v1/chat/completions` — non-streaming only; this
/// adapter never sets `"stream": true`, so the response is always a single
/// complete JSON object, never an SSE chunk stream.
#[derive(Debug, Serialize)]
struct ChatCompletionsRequest<'a> {
    model: &'a str,
    messages: &'a [ChatMessage<'a>],
    stream: bool,
}

#[derive(Debug, Serialize)]
struct ChatMessage<'a> {
    role: &'a str,
    content: &'a str,
}

/// One choice's message body inside a chat-completions response.
#[derive(Debug, Deserialize)]
struct ResponseMessage {
    content: String,
}

#[derive(Debug, Deserialize)]
struct Choice {
    message: ResponseMessage,
}

/// Response body for `POST /v1/chat/completions` (verified live against
/// Ollama's OpenAI-compat endpoint: `{"choices":[{"message":{"content":...}}]}`).
#[derive(Debug, Deserialize)]
struct ChatCompletionsResponse {
    choices: Vec<Choice>,
}

#[async_trait::async_trait]
impl Embedder for OpenAiCompat {
    async fn embed(&self, inputs: &[&str]) -> Result<Vec<Vec<f32>>, LlmError> {
        let url = format!("{}/embeddings", self.base_url);
        let body = EmbeddingsRequest {
            model: &self.model,
            input: inputs,
            dimensions: self
                .width
                .filter(|declared| declared.request)
                .map(|declared| declared.width.get()),
        };

        let resp = self
            .authed(self.client.post(&url).json(&body))
            .send()
            .await
            .map_err(map_transport)?;

        let status = resp.status();
        let text = resp.text().await.map_err(map_transport)?;
        if !status.is_success() {
            return Err(LlmError::Status {
                status: status.as_u16(),
                body: text,
            });
        }

        let parsed: EmbeddingsResponse =
            serde_json::from_str(&text).map_err(|e| LlmError::Decode(e.to_string()))?;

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

    fn model_id(&self) -> &str {
        &self.model
    }
}

#[async_trait::async_trait]
impl ChatModel for OpenAiCompat {
    async fn generate(&self, prompt: &str) -> Result<String, LlmError> {
        let url = format!("{}/chat/completions", self.base_url);
        let messages = [ChatMessage {
            role: "user",
            content: prompt,
        }];
        let body = ChatCompletionsRequest {
            model: &self.model,
            messages: &messages,
            stream: false,
        };

        let resp = self
            .authed(self.client.post(&url).json(&body))
            .send()
            .await
            .map_err(map_transport)?;

        let status = resp.status();
        let text = resp.text().await.map_err(map_transport)?;
        if !status.is_success() {
            return Err(LlmError::Status {
                status: status.as_u16(),
                body: text,
            });
        }

        let mut parsed: ChatCompletionsResponse =
            serde_json::from_str(&text).map_err(|e| LlmError::Decode(e.to_string()))?;

        if parsed.choices.is_empty() {
            return Err(LlmError::EmptyResult(
                "chat/completions response had zero choices".to_string(),
            ));
        }

        Ok(parsed.choices.remove(0).message.content)
    }
}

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
            "qwen3:30b",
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

        let adapter = timed(base_url, "qwen3:30b");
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
        let adapter = timed(base_url, "qwen3:30b");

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
        let adapter = timed(base_url, "qwen3:30b");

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

    fn posted(rx: &std::sync::mpsc::Receiver<Vec<u8>>) -> serde_json::Value {
        let raw = rx
            .recv_timeout(TEST_BOUND)
            .expect("fixture captured the request");
        serde_json::from_slice(&raw).expect("request body is JSON")
    }

    /// The wire body carries the declared width when the operator asked for it.
    #[tokio::test]
    async fn embed_sends_declared_dimensions_on_the_wire() {
        let (base_url, rx) =
            hylla_test_support::fixture_server::spawn_capturing_fixture_server(200, THREE_WIDE.to_vec());
        let adapter = timed(base_url, "openai/text-embedding-3-small").with_declared_width(
            DeclaredWidth {
                width: three(),
                request: true,
            },
        );

        let vectors = adapter.embed(&["a", "b"]).await.expect("embed");

        assert_eq!(vectors.len(), 2);
        let body = posted(&rx);
        assert_eq!(body["dimensions"], 3, "body: {body}");
        assert_eq!(body["model"], "openai/text-embedding-3-small");
    }

    /// Not asked = not sent: a model without shortening support refuses the
    /// field, so a declared width alone must not add it.
    #[tokio::test]
    async fn embed_omits_dimensions_unless_requested() {
        let (base_url, rx) =
            hylla_test_support::fixture_server::spawn_capturing_fixture_server(200, THREE_WIDE.to_vec());
        let adapter = timed(base_url, "text-embedding-ada-002").with_declared_width(
            DeclaredWidth {
                width: three(),
                request: false,
            },
        );

        adapter.embed(&["a", "b"]).await.expect("embed");

        let body = posted(&rx);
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
        let ragged = br#"{"object":"list","data":[{"embedding":[0.1,0.2,0.3]},{"embedding":[0.4,0.5]}]}"#;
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
        let messages = [ChatMessage {
            role: "user",
            content: "Say OK",
        }];
        let req = ChatCompletionsRequest {
            model: "qwen3:30b",
            messages: &messages,
            stream: false,
        };
        let json = serde_json::to_value(&req).expect("serialize");
        assert_eq!(json["model"], "qwen3:30b");
        assert_eq!(json["stream"], false);
        assert_eq!(json["messages"][0]["role"], "user");
        assert_eq!(json["messages"][0]["content"], "Say OK");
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
        assert_eq!(parsed.choices[0].message.content, "OK");
    }

    /// `model_id()` returns exactly the model this instance was constructed
    /// with — this is the field per-model thresholds key off (SPEC 1.1.25).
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
        )
        .expect("bounded client builds");
        assert_eq!(bounded.as_arc().model_id(), "m");
    }
}
