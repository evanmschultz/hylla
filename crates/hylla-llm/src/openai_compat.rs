//! An OpenAI-compatible `reqwest` adapter implementing `Embedder` and
//! `ChatModel` against `/v1/embeddings` and `/v1/chat/completions`.
//!
//! The openai-compat wire adapter — a SUPPORTED backend, NOT an implicit
//! default (DL-41 / SPEC §7.7: no bundled default, fail-loud when the endpoint
//! is unconfigured; the operator picks OpenAI/vLLM/Ollama). One wire shape
//! covers OpenAI/vLLM (bearer-authed) AND Ollama's `http://localhost:11434/v1`
//! (no auth) without provider-specific branches; auth is per-instance
//! ([`OpenAiCompat::with_api_key`]) so an authless local endpoint and an
//! authed hosted one share this code.

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::bounded::BoundedEmbedder;
use crate::traits::{ChatModel, Embedder, LlmError};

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
    /// resolved SECRET VALUE, never serialized (SPEC §14.1: values are
    /// spawn-time-only); the caller resolves it from its key env var.
    api_key: Option<String>,
}

impl OpenAiCompat {
    /// E8-OWNED, UNBOUNDED — do not use on any new path.
    ///
    /// Builds an AUTHLESS adapter for `base_url` (e.g. Ollama's
    /// `http://host:11434/v1`) using `model` for every request. Its client sets
    /// NO timeouts (HYLLA §8 violation), survived only for the E8-owned authless
    /// concept path that has no provider table to declare from (DL-162 F4).
    /// New callers take [`OpenAiCompat::bounded`].
    pub fn new(base_url: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            // TIMEOUT-GUARD-EXEMPT: E8-owned authless concept path (concepts.rs:766-767), DL-162 F4
            client: reqwest::Client::new(),
            base_url: base_url.into(),
            model: model.into(),
            api_key: None,
        }
    }

    /// E8-OWNED, UNBOUNDED — do not use on any new path.
    ///
    /// Builds a bearer-authed adapter — required for hosted providers (OpenAI:
    /// `https://api.openai.com/v1`). `api_key` is the resolved secret value;
    /// pass it spawn-time from the caller's key env var, never persist it.
    /// Sets NO timeouts; retained alongside [`OpenAiCompat::new`] for the same
    /// E8 carve-out (DL-162 F4). New callers take [`OpenAiCompat::bounded`].
    pub fn with_api_key(
        base_url: impl Into<String>,
        model: impl Into<String>,
        api_key: impl Into<String>,
    ) -> Self {
        Self {
            // TIMEOUT-GUARD-EXEMPT: E8-owned authless concept path (concepts.rs:766-767), DL-162 F4
            client: reqwest::Client::new(),
            base_url: base_url.into(),
            model: model.into(),
            api_key: Some(api_key.into()),
        }
    }

    /// The ONLY ctor that can mint a [`BoundedEmbedder`] — both timeouts are
    /// REQUIRED positionally, so an unbounded client cannot reach an embedding
    /// runtime by construction rather than by grep (HYLLA §8).
    ///
    /// `api_key` covers BOTH auth arms (`None` = authless local endpoint), so
    /// there is one bounded ctor, not two. Timeouts arrive as resolved VALUES:
    /// this fn never invents or defaults one (§1 no-hardcoded-policy); the
    /// caller's declaration is the sole source.
    ///
    /// Errors: [`LlmError::Transport`] iff the reqwest TLS/resolver build fails.
    pub fn bounded(
        base_url: impl Into<String>,
        model: impl Into<String>,
        api_key: Option<String>,
        request_timeout: Duration,
        connect_timeout: Duration,
    ) -> Result<BoundedEmbedder, LlmError> {
        let client = reqwest::Client::builder()
            .timeout(request_timeout)
            .connect_timeout(connect_timeout)
            .build()
            .map_err(|e| LlmError::Transport(format!("bounded client build failed: {e}")))?;
        Ok(BoundedEmbedder::new(Arc::new(Self {
            client,
            base_url: base_url.into(),
            model: model.into(),
            api_key,
        })))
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
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    use super::*;

    /// Spins up a one-shot HTTP/1.1 server on an OS-assigned loopback port,
    /// accepts exactly one connection, and replays `status`/`body` verbatim.
    ///
    /// This is NOT a behavioral fake of Ollama's semantics — it never branches
    /// on request content or synthesizes provider-shaped data. It exists so
    /// `OpenAiCompat::embed`/`generate` (URL formation, HTTP send, status
    /// branch, JSON decode, empty-result guard) run under the fast tier
    /// against the exact bytes captured from a real Ollama instance, closing
    /// the coverage gap the `#[ignore]`d live tier alone can't close (that
    /// tier is opt-in and skipped by the merge gate). Built on `std::net`
    /// only — no mock-HTTP crate is wired into this crate's `Cargo.toml`.
    fn spawn_fixture_server(status: u16, body: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback port");
        let addr = listener.local_addr().expect("read bound addr");

        std::thread::spawn(move || {
            let (stream, _) = match listener.accept() {
                Ok(pair) => pair,
                // Test process exit racing the listener teardown is the only
                // realistic cause; there is no result to report to (this runs
                // detached on a background thread), so this is an intentional
                // no-op rather than a panic that would only kill this thread.
                Err(_) => return,
            };
            let mut reader = BufReader::new(stream.try_clone().expect("clone stream for read"));

            // Drain the request line + headers up to the blank line, tracking
            // Content-Length so the request body (the JSON payload the
            // adapter sent) is fully read off the socket before responding —
            // skipping this would leave bytes on the wire and can wedge some
            // HTTP clients waiting on a reused connection.
            let mut content_length = 0usize;
            loop {
                let mut line = String::new();
                let n = reader.read_line(&mut line).unwrap_or(0);
                if n == 0 || line == "\r\n" || line == "\n" {
                    break;
                }
                if let Some(rest) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    content_length = rest.trim().parse().unwrap_or(0);
                }
            }
            let mut discard = vec![0u8; content_length];
            let _ = reader.read_exact(&mut discard);

            let mut stream = stream;
            let header = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n",
                reason = if (200..300).contains(&status) {
                    "OK"
                } else {
                    "ERROR"
                },
                len = body.len(),
            );
            // Best-effort write on a detached background thread — if the test
            // has already dropped its client, there is nowhere to surface a
            // write failure, so it's intentionally not propagated.
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&body);
        });

        format!("http://{addr}")
    }

    /// `embed()` against a server replaying the REAL captured Ollama fixture
    /// exercises URL formation, the HTTP send, the success-status branch, and
    /// the JSON decode all the way to the returned vectors — the exact path
    /// the fast tier previously never executed.
    #[tokio::test]
    async fn embed_executes_full_request_response_path_against_real_fixture() {
        let fixture = include_str!("../tests/fixtures/embeddings_response.json");
        let base_url = spawn_fixture_server(200, fixture.as_bytes().to_vec());

        let adapter = OpenAiCompat::new(base_url, "qwen3-embedding:8b");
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
        let adapter = OpenAiCompat::new(base_url, "qwen3-embedding:8b");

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
        let adapter = OpenAiCompat::new(base_url, "qwen3-embedding:8b");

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
        let adapter = OpenAiCompat::new(base_url, "qwen3-embedding:8b");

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
        let adapter = OpenAiCompat::new("http://127.0.0.1:0", "qwen3-embedding:8b");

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

        let adapter = OpenAiCompat::new(base_url, "qwen3:30b");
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
        let adapter = OpenAiCompat::new(base_url, "qwen3:30b");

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
        let adapter = OpenAiCompat::new(base_url, "qwen3:30b");

        let err = adapter
            .generate("Say OK")
            .await
            .expect_err("zero choices must error");

        assert!(matches!(err, LlmError::EmptyResult(_)), "got {err:?}");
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
        };
        let json = serde_json::to_value(&req).expect("serialize");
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
        let adapter = OpenAiCompat::new("http://localhost:11434/v1", "qwen3-embedding:8b");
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
