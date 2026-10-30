//! OpenAI-compatible conversation protocol at the provider's HTTP boundary.
//! Scripted responses prove request/response handling, never model quality.

use std::time::Duration;

use hylla_llm::{
    AssistantMessage, ConversationMessage, ConversationRequest, LlmError, OpenAiCompat, ToolCall,
    ToolDefinition, Usage,
};
use hylla_test_support::fixture_server::spawn_scripted_chat_server;

const TOOL_CALLS: &str = r#"{"choices":[{"message":{"role":"assistant","content":null,"reasoning":"choose both","reasoning_details":[{"type":"reasoning.text","text":"choose both"}],"tool_calls":[{"id":"first","type":"function","function":{"name":"lookup","arguments":"{ \"n\":9007199254740993, \"z\" : 1.2300 }"}},{"id":"second","type":"function","function":{"name":"lookup","arguments":"{\"q\":\"rust\"}"}}],"provider_state":{"token":"opaque"}},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":10,"completion_tokens":15,"total_tokens":25,"completion_tokens_details":{"reasoning_tokens":5},"cost":0.0012},"request_id":"req-1"}"#;
const TEXT_REPLY: &str =
    r#"{"choices":[{"message":{"role":"assistant","content":"done"},"finish_reason":"stop"}]}"#;

fn client(base_url: String) -> OpenAiCompat {
    OpenAiCompat::new(
        base_url,
        "declared-model",
        None,
        Duration::from_secs(10),
        Duration::from_secs(2),
    )
    .expect("timed client")
}

fn tools() -> Vec<ToolDefinition> {
    vec![ToolDefinition {
        name: "lookup".to_owned(),
        description: Some("Look up a value".to_owned()),
        parameters: serde_json::json!({"type":"object","properties":{"q":{"type":"string"}}}),
        strict: Some(true),
    }]
}

fn initial() -> Vec<ConversationMessage> {
    vec![
        ConversationMessage::system("Follow the rules"),
        ConversationMessage::user("Find both"),
    ]
}

#[test]
fn tool_call_arguments_preserve_exact_json_bytes() {
    let arguments =
        " \n{ \"n\":9007199254740993, \"z\" : 1.2300, \"items\": [true, null, \"λ\"] }\t";
    let call = ToolCall::new("call-1", "lookup", arguments).expect("valid object");
    assert_eq!(call.id, "call-1");
    assert_eq!(call.name, "lookup");
    assert_eq!(call.arguments().as_bytes(), arguments.as_bytes());
    assert!(call.arguments_json().expect("parsed object").is_object());
    assert_eq!(call.arguments().as_bytes(), arguments.as_bytes());

    let wire = serde_json::to_string(&call).expect("serialize call");
    let replay: ToolCall = serde_json::from_str(&wire).expect("deserialize call");
    assert_eq!(replay.arguments().as_bytes(), arguments.as_bytes());
}

#[test]
fn tool_call_constructor_requires_nonempty_id_and_name() {
    ToolCall::new("call-1", "lookup", "{}").expect("empty object is valid");
    for (id, name) in [("", "lookup"), ("call-1", ""), ("", "")] {
        let err = ToolCall::new(id, name, "{}").expect_err("empty identity");
        assert!(
            matches!(err, LlmError::InvalidConversation { .. }),
            "{err:?}"
        );
    }
}

#[test]
fn tool_call_constructor_rejects_malformed_and_nonobject_arguments() {
    for arguments in [
        "",
        "{",
        "{\"x\":}",
        "{} trailing",
        "[]",
        "null",
        "true",
        "42",
        "\"text\"",
    ] {
        let err = ToolCall::new("call-1", "lookup", arguments)
            .expect_err("arguments must be a valid JSON object");
        assert!(
            matches!(err, LlmError::InvalidToolArguments { ref id, .. } if id == "call-1"),
            "{arguments:?}: {err:?}"
        );
    }
}

#[tokio::test]
async fn multiple_tool_calls_and_their_results_round_trip_in_order() {
    let (base_url, seen) = spawn_scripted_chat_server(vec![
        (200, TOOL_CALLS.as_bytes().to_vec()),
        (200, TEXT_REPLY.as_bytes().to_vec()),
    ]);
    let client = client(base_url);
    let tools = tools();
    let mut history = initial();

    let first = client
        .complete_conversation(ConversationRequest {
            messages: &history,
            tools: &tools,
        })
        .await
        .expect("tool-only response succeeds");
    assert_eq!(first.message.content, None);
    assert_eq!(first.finish_reason.as_deref(), Some("tool_calls"));
    assert_eq!(first.extra["request_id"], "req-1");
    assert_eq!(first.message.reasoning.as_deref(), Some("choose both"));
    assert_eq!(first.message.tool_calls.len(), 2);
    assert_eq!(
        first.message.tool_calls[0]
            .arguments_json()
            .expect("object")["n"]
            .as_u64(),
        Some(9_007_199_254_740_993)
    );
    assert_eq!(
        first.usage,
        Some(Usage {
            prompt_tokens: 10,
            completion_tokens: 15,
            total_tokens: 25,
            reasoning_tokens: Some(5),
            cost: Some(0.0012),
        })
    );

    history.push(ConversationMessage::Assistant(first.message));
    history.push(ConversationMessage::tool("second", "second result"));
    history.push(ConversationMessage::tool("first", "first result"));
    let second = client
        .complete_conversation(ConversationRequest {
            messages: &history,
            tools: &tools,
        })
        .await
        .expect("resolved history succeeds");
    assert_eq!(second.message.content.as_deref(), Some("done"));

    let seen = seen.lock().expect("request log");
    assert_eq!(seen.len(), 2);
    let body = seen[1].json();
    assert_eq!(body["tools"][0]["type"], "function");
    assert_eq!(body["tools"][0]["function"]["strict"], true);
    assert_eq!(body["messages"].as_array().expect("messages").len(), 5);
    assert_eq!(body["messages"][2]["role"], "assistant");
    assert_eq!(body["messages"][2]["content"], serde_json::Value::Null);
    assert_eq!(body["messages"][2]["tool_calls"][1]["id"], "second");
    assert_eq!(body["messages"][2]["provider_state"]["token"], "opaque");
    assert_eq!(
        body["messages"][2]["reasoning_details"][0]["type"],
        "reasoning.text"
    );
    assert_eq!(body["messages"][3]["tool_call_id"], "second");
    assert_eq!(body["messages"][4]["tool_call_id"], "first");
    let raw = std::str::from_utf8(&seen[1].body).expect("JSON is UTF-8");
    assert!(
        raw.contains(r#"{ \"n\":9007199254740993, \"z\" : 1.2300 }"#),
        "{raw}"
    );
}

#[tokio::test]
async fn malformed_and_unknown_response_calls_are_typed_errors() {
    for (body, expected) in [
        (
            r#"{"choices":[{"message":{"tool_calls":[{"id":"x","type":"function","function":{"name":"lookup","arguments":"{"}}]}}]}"#,
            "arguments",
        ),
        (
            r#"{"choices":[{"message":{"tool_calls":[{"id":"x","type":"function","function":{"name":"unknown","arguments":"{}"}}]}}]}"#,
            "unknown",
        ),
        (
            r#"{"choices":[{"message":{"tool_calls":[{"id":"x","type":"other","function":{"name":"lookup","arguments":"{}"}}]}}]}"#,
            "type",
        ),
    ] {
        let (base_url, _) = spawn_scripted_chat_server(vec![(200, body.as_bytes().to_vec())]);
        let history = initial();
        let err = client(base_url)
            .complete_conversation(ConversationRequest {
                messages: &history,
                tools: &tools(),
            })
            .await
            .expect_err("invalid tool reply must fail");
        assert!(err.to_string().contains(expected), "{err} lacks {expected}");
    }
}

#[tokio::test]
async fn duplicate_response_call_ids_are_refused() {
    let body = r#"{"choices":[{"message":{"tool_calls":[{"id":"same","type":"function","function":{"name":"lookup","arguments":"{}"}},{"id":"same","type":"function","function":{"name":"lookup","arguments":"{}"}}]}}]}"#;
    let (base_url, _) = spawn_scripted_chat_server(vec![(200, body.as_bytes().to_vec())]);
    let err = client(base_url)
        .complete_conversation(ConversationRequest {
            messages: &initial(),
            tools: &tools(),
        })
        .await
        .expect_err("duplicate call id");
    assert!(
        matches!(err, LlmError::DuplicateToolCallId { .. }),
        "{err:?}"
    );
}

#[tokio::test]
async fn invalid_histories_send_no_request() {
    let (base_url, seen) = spawn_scripted_chat_server(vec![(200, TEXT_REPLY.as_bytes().to_vec())]);
    let client = client(base_url);
    let pending = ConversationMessage::Assistant(AssistantMessage {
        content: None,
        tool_calls: vec![ToolCall::new("one", "lookup", "{}").expect("valid arguments")],
        reasoning: None,
        reasoning_details: None,
        extra: Default::default(),
    });
    for history in [
        vec![],
        vec![ConversationMessage::tool("absent", "orphan")],
        vec![pending.clone()],
        vec![
            pending.clone(),
            ConversationMessage::tool("one", "a"),
            ConversationMessage::tool("one", "b"),
        ],
        vec![pending, ConversationMessage::user("next without result")],
    ] {
        let err = client
            .complete_conversation(ConversationRequest {
                messages: &history,
                tools: &tools(),
            })
            .await
            .expect_err("invalid history");
        assert!(
            matches!(
                err,
                LlmError::InvalidConversation { .. } | LlmError::DuplicateToolResult { .. }
            ),
            "{err:?}"
        );
    }
    assert!(seen.lock().expect("request log").is_empty());
}

#[tokio::test]
async fn large_tool_results_survive_exactly() {
    let large = "λ\"\\\n".repeat(400_000);
    let (base_url, seen) = spawn_scripted_chat_server(vec![(200, TEXT_REPLY.as_bytes().to_vec())]);
    let call = ToolCall::new("one", "lookup", "{}").expect("arguments");
    let history = vec![
        ConversationMessage::Assistant(AssistantMessage {
            content: None,
            tool_calls: vec![call],
            reasoning: None,
            reasoning_details: None,
            extra: Default::default(),
        }),
        ConversationMessage::tool("one", large.clone()),
    ];
    client(base_url)
        .complete_conversation(ConversationRequest {
            messages: &history,
            tools: &tools(),
        })
        .await
        .expect("large result");
    let seen = seen.lock().expect("request log");
    assert_eq!(seen[0].json()["messages"][1]["content"], large);
    assert!(seen[0].body.len() > 1_000_000);
}

#[test]
fn request_extras_cannot_claim_tool_authority() {
    for key in ["tools", "tool_choice", "parallel_tool_calls"] {
        let err = client("http://127.0.0.1:1/v1".to_owned())
            .with_request_extra(&format!("{{\"{key}\":[]}}"))
            .err()
            .expect("authority key must fail");
        assert!(
            matches!(err, LlmError::RequestExtraCollision { .. }),
            "{err:?}"
        );
    }
}

#[tokio::test]
async fn conversation_preserves_status_decode_and_timeout_errors() {
    let history = initial();
    let (base_url, _) = spawn_scripted_chat_server(vec![(503, b"unavailable".to_vec())]);
    let err = client(base_url)
        .complete_conversation(ConversationRequest {
            messages: &history,
            tools: &tools(),
        })
        .await
        .expect_err("HTTP status");
    assert!(
        matches!(err, LlmError::Status { status: 503, .. }),
        "{err:?}"
    );

    let (base_url, _) = spawn_scripted_chat_server(vec![(200, b"not JSON".to_vec())]);
    let err = client(base_url)
        .complete_conversation(ConversationRequest {
            messages: &history,
            tools: &tools(),
        })
        .await
        .expect_err("decode");
    assert!(matches!(err, LlmError::Decode(_)), "{err:?}");

    let silent = hylla_test_support::fixture_server::spawn_silent_server();
    let client = OpenAiCompat::new(
        silent,
        "m",
        None,
        Duration::from_millis(150),
        Duration::from_millis(150),
    )
    .expect("client");
    let err = client
        .complete_conversation(ConversationRequest {
            messages: &history,
            tools: &tools(),
        })
        .await
        .expect_err("timeout");
    assert!(matches!(err, LlmError::Timeout { .. }), "{err:?}");
}

#[tokio::test]
async fn dropping_the_conversation_future_disconnects_the_request() {
    let (base_url, mut probe) = hylla_test_support::fixture_server::spawn_cancellation_probe();
    let client = client(base_url);
    let history = initial();
    let tools = tools();
    let mut future = Box::pin(client.complete_conversation(ConversationRequest {
        messages: &history,
        tools: &tools,
    }));
    tokio::time::timeout(Duration::from_secs(2), async {
        tokio::select! {
            result = &mut future => panic!("silent probe unexpectedly replied: {result:?}"),
            arrived = &mut probe.arrived => arrived.expect("request arrived"),
        }
        // Accepted control: a retained, still-polled future survives a socket
        // read timeout without the observer claiming a disconnect.
        tokio::select! {
            result = &mut future => panic!("live request unexpectedly ended: {result:?}"),
            ended = &mut probe.disconnected => panic!("live peer reported disconnected: {ended:?}"),
            pending = &mut probe.pending => pending.expect("live read timed out"),
        }
    })
    .await
    .expect("request arrived and stayed connected");
    assert!(matches!(probe.disconnected.try_recv(), Ok(None)));
    drop(future);
    tokio::time::timeout(Duration::from_secs(2), probe.disconnected)
        .await
        .expect("peer disconnect observed before fixture patience expires")
        .expect("probe completed")
        .expect("EOF or reset, not a fixture timeout");
}

#[tokio::test]
async fn complete_keeps_text_only_no_content_behavior() {
    let (base_url, _) = spawn_scripted_chat_server(vec![(200, TOOL_CALLS.as_bytes().to_vec())]);
    let err = client(base_url)
        .complete("prompt")
        .await
        .expect_err("legacy complete still requires text");
    assert!(matches!(err, LlmError::NoContent { .. }), "{err:?}");
}
