//! Scratch prototype (planner evidence only, never landed): the served
//! `tools/list` description of `hylla_ingest` carries DO NOT INGEST UNTRUSTED CODE.

use std::process::{Command, Stdio};

use serde_json::{Value, json};

mod common;

use common::{ServeIo, response_ceiling, send_line};

const WARNING: &str = "DO NOT INGEST UNTRUSTED CODE";

#[test]
fn served_hylla_ingest_description_carries_the_untrusted_code_warning() {
    let config_dir = tempfile::tempdir().expect("tempdir");
    let config_path = config_dir.path().join("hylla.toml");
    let data_dir = config_dir.path().join("state");
    std::fs::write(
        &config_path,
        format!(
            "data_dir = {:?}\n\n[storage]\ndb_path = \":memory:\"\n\n{}",
            data_dir.to_str().expect("utf8 tempdir"),
            hylla_test_support::embed_content_declaration("http://127.0.0.1:1/v1"),
        ),
    )
    .expect("write serve config");

    let mut child = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args(["--config", config_path.to_str().unwrap(), "serve"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn unbound hylla serve");
    let mut stdin = child.stdin.take().expect("child stdin");
    let io = ServeIo::attach(&mut child);

    send_line(
        &mut stdin,
        &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": {"name": "ingest-warning", "version": "0.1.0"}}}),
    );
    let init = io.recv_response(&mut child, response_ceiling());
    assert!(init.get("result").is_some(), "initialize failed: {init}");
    send_line(&mut stdin, &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));

    let mut descriptions: Vec<Option<String>> = Vec::new();
    let mut cursor: Option<String> = None;
    let mut id = 2_u64;
    loop {
        let params = cursor.as_ref().map_or_else(|| json!({}), |c| json!({ "cursor": c }));
        send_line(&mut stdin, &json!({"jsonrpc": "2.0", "id": id, "method": "tools/list", "params": params}));
        id += 1;
        let response: Value = io.recv_response(&mut child, response_ceiling());
        for tool in response["result"]["tools"].as_array().expect("tools array") {
            if tool["name"] == "hylla_ingest" {
                descriptions.push(tool["description"].as_str().map(str::to_owned));
            }
        }
        cursor = response["result"]["nextCursor"].as_str().map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }
    drop(stdin);
    let _ = child.wait();
    io.join();

    assert_eq!(descriptions.len(), 1, "hylla_ingest must be served exactly once");
    let description = descriptions[0].clone().expect("hylla_ingest description present");
    assert!(
        description.contains(WARNING),
        "served hylla_ingest description lacks the DL-250 warning: {description:?}"
    );
}
