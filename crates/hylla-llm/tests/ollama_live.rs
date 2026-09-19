//! Real-Ollama integration tier for the `OpenAiCompat` adapter.
//!
//! Gated behind `HYLLA_TEST_OLLAMA=1` (never run by default — a skipped tier
//! must report SKIP, never a false PASS) because it needs a live `ollama
//! serve` on `localhost:11434` with an embedding-capable and a chat-capable
//! model pulled. Run explicitly:
//!
//! ```text
//! HYLLA_TEST_OLLAMA=1 cargo nextest run -p hylla-llm --run-ignored ignored-only
//! ```

use std::time::Duration;

use hylla_llm::{ChatModel, Embedder, OpenAiCompat};

/// A cold local model load can take minutes; the bound only has to end a hang.
const LIVE_BOUND: Duration = Duration::from_secs(600);

fn local(model: &str) -> OpenAiCompat {
    OpenAiCompat::new(
        "http://localhost:11434/v1",
        model,
        None,
        LIVE_BOUND,
        LIVE_BOUND,
    )
    .expect("timed client builds")
}

/// Bails out loudly (not silently) when the live-Ollama tier isn't opted in,
/// so a bare `cargo nextest run -p hylla-llm` still marks this `#[ignore]`d
/// and a deliberately-run one without the env var fails with a clear reason
/// rather than silently no-op'ing.
fn require_ollama_opt_in() {
    assert_eq!(
        std::env::var("HYLLA_TEST_OLLAMA").as_deref(),
        Ok("1"),
        "HYLLA_TEST_OLLAMA=1 must be set to run the real-Ollama tier (needs `ollama serve` on \
         localhost:11434 with qwen3-embedding:8b and qwen3:30b pulled)"
    );
}

#[tokio::test]
#[ignore = "needs a live `ollama serve` on localhost:11434; set HYLLA_TEST_OLLAMA=1 to run"]
async fn embed_round_trips_against_real_ollama() {
    require_ollama_opt_in();

    let adapter = local("qwen3-embedding:8b");
    let inputs = ["hello world", "second string"];
    let vectors = adapter
        .embed(&inputs)
        .await
        .expect("embed against live ollama");

    assert_eq!(vectors.len(), inputs.len());
    for v in &vectors {
        assert!(!v.is_empty(), "embedding vector must not be empty");
    }
    assert_eq!(Embedder::model_id(&adapter), "qwen3-embedding:8b");
}

#[tokio::test]
#[ignore = "needs a live `ollama serve` on localhost:11434; set HYLLA_TEST_OLLAMA=1 to run"]
async fn generate_round_trips_against_real_ollama() {
    require_ollama_opt_in();

    let adapter = local("qwen3:30b");
    let reply = adapter
        .generate("Reply with exactly the single word: OK")
        .await
        .expect("generate against live ollama");

    assert!(
        !reply.trim().is_empty(),
        "generate must return non-empty text"
    );
}
