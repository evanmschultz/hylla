use serde_json::{Value, json};

use super::{Client, Duration, board_channel, serve_fixture, served, server};

async fn request(client: &mut Client, id: u64, method: &str, params: Value) -> Value {
    client
        .send(&json!({"jsonrpc":"2.0", "id":id, "method":method, "params":params}))
        .await;
    let reply = client.line().await.expect("reply");
    assert_eq!(reply["id"], id, "{method}: {reply}");
    reply
}

// Clients can probe these methods even when the server only offers tools.
#[tokio::test]
async fn discovery_probes_keep_empty_replies_without_advertising_more_capabilities() {
    for channel in [false, true] {
        let mut service = server().await;
        let mut capabilities = json!({"tools":{}});
        if channel {
            service = service.with_board_channel(board_channel::BoardChannel::new(
                Duration::from_millis(1),
                hylla_work::Author::new("probe").expect("author"),
                None,
            ));
            capabilities =
                json!({"tools":{"listChanged":true},"experimental":{"claude/channel":{}}});
        }
        let (running, mut client) = serve_fixture(service, 65536).await;
        assert_eq!(client.init["capabilities"], capabilities);
        for (id, method, params, expected) in [
            (2, "resources/list", json!({}), json!({"resources":[]})),
            (
                3,
                "resources/templates/list",
                json!({}),
                json!({"resourceTemplates":[]}),
            ),
            (4, "prompts/list", json!({}), json!({"prompts":[]})),
            (
                5,
                "completion/complete",
                json!({
                    "ref":{"type":"ref/prompt","name":"probe"},
                    "argument":{"name":"query","value":""}
                }),
                json!({"completion":{"values":[]}}),
            ),
            (6, "ping", json!({}), json!({})),
        ] {
            let reply = request(&mut client, id, method, params).await;
            assert_eq!(reply["result"], expected, "{method}: {reply}");
        }
        let reply = request(&mut client, 7, "logging/setLevel", json!({"level":"info"})).await;
        assert_eq!(reply["error"]["code"], -32601, "{reply}");
        drop(client);
        running.waiting().await.expect("join");
    }
}

#[tokio::test]
async fn legacy_tool_input_and_output_schemas_are_objects() {
    let (running, mut client) = served().await;
    let list = request(&mut client, 2, "tools/list", json!({})).await;
    let tools = list["result"]["tools"].as_array().expect("tools");
    assert!(!tools.is_empty());
    for tool in tools {
        assert_eq!(tool["inputSchema"]["type"], "object", "{}", tool["name"]);
        if tool["name"] == "hylla_settings_request" {
            // Approval requests return text, not structured content.
            assert!(tool.get("outputSchema").is_none());
        } else {
            assert_eq!(tool["outputSchema"]["type"], "object", "{}", tool["name"]);
        }
    }
    drop(client);
    running.waiting().await.expect("join");
}

#[tokio::test]
async fn a_no_argument_call_accepts_missing_or_empty_arguments_but_not_null() {
    let (running, mut client) = served().await;
    for (id, params) in [
        (2, json!({"name":"hylla_skill_list"})),
        (3, json!({"name":"hylla_skill_list","arguments":{}})),
    ] {
        let reply = request(&mut client, id, "tools/call", params).await;
        assert!(
            reply["result"]["structuredContent"]["skills"].is_array(),
            "{reply}"
        );
    }
    let reply = request(
        &mut client,
        4,
        "tools/call",
        json!({"name":"hylla_skill_list","arguments":null}),
    )
    .await;
    assert_eq!(reply["error"]["code"], -32602, "{reply}");
    drop(client);
    running.waiting().await.expect("join");
}
