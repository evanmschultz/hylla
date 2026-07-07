//! An OpenAI-compatible `reqwest` adapter implementing `Embedder` and
//! `ChatModel` against `/v1/embeddings` and `/v1/chat/completions`.
//!
//! This is the default embed/chat backend for Hylla (SPEC-delta CHANGE:
//! agent-driven enrichment is the default write path; MCP sampling is an
//! optional fast path, NOT the assumed backend). Ollama serves this exact
//! wire shape at `http://localhost:11434/v1` when run with `ollama serve`, so
//! one adapter covers Ollama/OpenAI/vLLM without provider-specific branches.

use serde::{Deserialize, Serialize};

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
}

impl OpenAiCompat {
    /// Builds an adapter for `base_url` (e.g. Ollama's `http://host:11434/v1`)
    /// using `model` for every request this instance makes.
    pub fn new(base_url: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            client: reqwest::Client::new(),
            base_url: base_url.into(),
            model: model.into(),
        }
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
            .client
            .post(&url)
            .json(&body)
            .send()
            .await
            .map_err(|e| LlmError::Transport(e.to_string()))?;

        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| LlmError::Transport(e.to_string()))?;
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
            .client
            .post(&url)
            .json(&body)
            .send()
            .await
            .map_err(|e| LlmError::Transport(e.to_string()))?;

        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| LlmError::Transport(e.to_string()))?;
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
    use super::*;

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
}
