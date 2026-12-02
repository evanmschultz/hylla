//! Live chat tier for the `OpenAiCompat` adapter, on the declared dev route:
//! GLM 5.3 Flash through OpenRouter, pinned to Together AI
//! (`hylla_test_support::dev_route`).
//!
//! Ignored by default because it spends money on the developer's key. A
//! deliberate run without the key FAILS naming it, never a silent pass:
//!
//! ```text
//! OPENROUTER_API_KEY=… cargo nextest run -p hylla-llm --run-ignored ignored-only declared_dev_route
//! ```

use std::time::Duration;

use hylla_llm::{ChatModel, OpenAiCompat};
use hylla_test_support::dev_route::{
    DEV_CHAT_BASE_URL, DEV_CHAT_KEY_ENV_VAR, DEV_CHAT_MODEL, DEV_CHAT_REQUEST_EXTRA,
};

/// A hosted round trip only has to be bounded, not fast.
const LIVE_BOUND: Duration = Duration::from_secs(600);

fn require_key() -> String {
    match std::env::var(DEV_CHAT_KEY_ENV_VAR) {
        Ok(key) if !key.is_empty() => key,
        _ => panic!("{DEV_CHAT_KEY_ENV_VAR} must be set to run the OpenRouter chat tier"),
    }
}

#[tokio::test]
#[ignore = "spends money on OpenRouter; set OPENROUTER_API_KEY and run ignored"]
async fn generate_round_trips_against_the_declared_dev_route() {
    let adapter = OpenAiCompat::new(
        DEV_CHAT_BASE_URL,
        DEV_CHAT_MODEL,
        Some(require_key()),
        LIVE_BOUND,
        LIVE_BOUND,
    )
    .expect("timed client builds")
    .with_request_extra(DEV_CHAT_REQUEST_EXTRA)
    .expect("the Together pin is a usable request_extra");

    let reply = adapter
        .generate("Reply with exactly the single word: OK")
        .await
        .expect("generate against the declared dev route");

    assert!(
        !reply.trim().is_empty(),
        "generate must return non-empty text"
    );
}
