//! Live check of the conversation client against one real OpenAI-compatible
//! endpoint: one summary prompt, one submit tool, one well-formed tool call.
//!
//! Ignored by default, so no gate run sends anything out. The run names its
//! endpoint, its model and the NAME of the variable that holds the key; the
//! key's value is read only from that variable and is never printed:
//!
//! ```text
//! HYLLA_LIVE_BASE_URL=<base url, e.g. https://openrouter.ai/api/v1> \
//! HYLLA_LIVE_MODEL=<model id> \
//! HYLLA_LIVE_KEY_ENV=<name of the variable holding the key> \
//! cargo nextest run -p hylla-llm --test it --run-ignored ignored-only --no-capture live_check::
//! ```
//!
//! Model quality is not judged: only the shape of the reply.

use std::time::Duration;

use hylla_llm::{ConversationMessage, ConversationRequest, OpenAiCompat, ToolDefinition};

/// A hosted round trip only has to be bounded, not fast.
const LIVE_BOUND: Duration = Duration::from_secs(600);

/// One small sample module from the end-to-end seed tree, never Hylla's own
/// product source.
const FIXTURE: &str = include_str!("../../../../fixtures/e2e-seed/src/lib.rs");
const FIXTURE_PATH: &str = "src/lib.rs";
const ARTIFACT_ID: &str = "live-check-seed";
const BRANCH: &str = "main";
const NODE_ID: &str = "live-check-seed@main/file/src/lib.rs";

const SUBMIT_TOOL: &str = "hylla_submit_summary";

fn require_env(name: &str, what: &str) -> String {
    match std::env::var(name) {
        Ok(value) if !value.trim().is_empty() => value,
        _ => panic!("set {name} to {what} to run the live check"),
    }
}

/// Reads the key from the variable the run names. Only names reach a message.
fn require_key() -> String {
    let key_env = require_env(
        "HYLLA_LIVE_KEY_ENV",
        "the NAME of the variable that holds the API key",
    );
    match std::env::var(&key_env) {
        Ok(key) if !key.trim().is_empty() => key,
        _ => panic!("set {key_env} (named by HYLLA_LIVE_KEY_ENV) to the API key"),
    }
}

/// The submit tool's model-facing arguments. The authority fields `node_id`
/// and `caller_id` are left out: the core sets them, never the model.
fn submit_tool() -> ToolDefinition {
    ToolDefinition {
        name: SUBMIT_TOOL.to_owned(),
        description: Some(
            "Writes a grounded summary; rejected if any CONTAINMENT child is unsummarized."
                .to_owned(),
        ),
        parameters: serde_json::json!({
            "type": "object",
            "properties": {
                "artifact_id": {
                    "type": "string",
                    "description": "The artifact every submitted node lives in."
                },
                "branch": {
                    "type": "string",
                    "description": "The artifact's branch."
                },
                "items": {
                    "type": "array",
                    "description": "The batch of submissions; each is independently gated.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "node_id": {
                                "type": "string",
                                "description": "The node being summarized."
                            },
                            "summary": {
                                "type": "string",
                                "description": "The grounded summary prose itself."
                            },
                            "algo_provenance": {
                                "type": "string",
                                "description": "`<algo-name>@<semver>` (or `human-curated`) \
                                                identifying what produced this summary."
                            },
                            "algo_version": {
                                "type": "string",
                                "description": "The prompt/algorithm version used."
                            }
                        },
                        "required": ["node_id", "summary", "algo_provenance", "algo_version"]
                    }
                }
            },
            "required": ["artifact_id", "branch", "items"]
        }),
        strict: None,
    }
}

fn prompt() -> String {
    format!(
        "Summarize the Rust source file below in two or three sentences: what it does and \
         what it exposes. Submit the summary by calling `{SUBMIT_TOOL}` exactly once, with \
         artifact_id `{ARTIFACT_ID}`, branch `{BRANCH}`, and one item whose node_id is \
         `{NODE_ID}`, algo_provenance `live-check@0.0.1` and algo_version `1`. \
         Reply with the tool call only.\n\nFile `{FIXTURE_PATH}`:\n```rust\n{FIXTURE}```\n"
    )
}

fn non_empty_str<'a>(value: &'a serde_json::Value, field: &str) -> &'a str {
    let text = value[field]
        .as_str()
        .unwrap_or_else(|| panic!("`{field}` must be a string: {value}"));
    assert!(!text.trim().is_empty(), "`{field}` must not be empty");
    text
}

#[tokio::test]
#[ignore = "live: sends one fixture file to a real endpoint; run by hand"]
async fn one_summary_prompt_returns_one_well_formed_submit_call() {
    let base_url = require_env("HYLLA_LIVE_BASE_URL", "the endpoint's base URL");
    let model = require_env("HYLLA_LIVE_MODEL", "the model id");
    let client = OpenAiCompat::new(base_url, model, Some(require_key()), LIVE_BOUND, LIVE_BOUND)
        .expect("timed client builds");

    let messages = vec![ConversationMessage::user(prompt())];
    let tools = vec![submit_tool()];
    let completion = client
        .complete_conversation(ConversationRequest {
            messages: &messages,
            tools: &tools,
        })
        .await
        .expect("conversation against the live endpoint");

    eprintln!("finish_reason: {:?}", completion.finish_reason);
    eprintln!("usage: {:?}", completion.usage);

    let calls = &completion.message.tool_calls;
    assert_eq!(calls.len(), 1, "exactly one tool call expected: {calls:?}");
    let call = &calls[0];
    assert_eq!(call.name, SUBMIT_TOOL);
    eprintln!("tool call arguments: {}", call.arguments());

    let arguments = call.arguments_json().expect("arguments parse as JSON");
    for authority in ["node_id", "caller_id"] {
        assert!(
            arguments.get(authority).is_none(),
            "the model must not send the authority field `{authority}`: {arguments}"
        );
    }
    non_empty_str(&arguments, "artifact_id");
    non_empty_str(&arguments, "branch");
    let items = arguments["items"]
        .as_array()
        .unwrap_or_else(|| panic!("`items` must be an array: {arguments}"));
    assert_eq!(
        items.len(),
        1,
        "`items` must hold one submission: {arguments}"
    );
    for field in ["node_id", "summary", "algo_provenance", "algo_version"] {
        non_empty_str(&items[0], field);
    }
}
