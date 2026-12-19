//! Integration test: through the real binary over stdio, `hylla_card_outline` gives a card's
//! units, `hylla_card_patch` changes one by its address and leaves every other byte and link,
//! and `hylla_card_edit` refuses an edit that drops a link to a card still open while an
//! explicit `links_remove` of it passes.
//!
//! Driven over stdio because the claim is about the tools as they ship: their wire names,
//! their argument shapes and their refusals as an agent receives them.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde_json::{Value, json};

use crate::settings_rows;

const ORCH: &str = "orchestrator";
const CLIENT_NAME: &str = "card-patch-test";

struct Env {
    _dir: tempfile::TempDir,
    data_dir: PathBuf,
}

fn env() -> Env {
    let dir = tempfile::tempdir().expect("tempdir");
    let data_dir = dir.path().join("state");
    std::fs::create_dir_all(&data_dir).expect("data dir");
    // Which columns settle a card is the board's declaration, set as an operator sets it.
    // This board ships no `deferred`, so `done` is the one named.
    settings_rows::settings_set(
        &data_dir,
        "board.settled",
        r#"{"settled_columns":["done"]}"#,
    );
    Env {
        _dir: dir,
        data_dir,
    }
}

/// One serve session answering one call.
fn call(data_dir: &Path, name: &str, arguments: Value) -> Value {
    let mut child = settings_rows::hylla(data_dir)
        .arg("serve")
        .current_dir(
            data_dir
                .parent()
                .expect("the sandbox holds the data folder"),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hylla serve");
    {
        let mut stdin = child.stdin.take().expect("stdin");
        for message in [
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-11-25", "capabilities": {},
                "clientInfo": {"name": CLIENT_NAME, "version": "0.1.0"}}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": {"name": name, "arguments": arguments}}),
        ] {
            writeln!(stdin, "{message}").expect("write");
        }
    }
    let output = child.wait_with_output().expect("wait");
    let stdout = String::from_utf8(output.stdout).expect("utf8");
    stdout
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v.get("id") == Some(&json!(2)))
        .unwrap_or_else(|| {
            panic!(
                "no answer to {name}; stderr: {}",
                String::from_utf8_lossy(&output.stderr)
            )
        })
}

fn ok(data_dir: &Path, name: &str, arguments: Value) -> Value {
    let response = call(data_dir, name, arguments);
    assert!(response.get("error").is_none(), "{name}: {response}");
    assert_ne!(
        response["result"]["isError"],
        json!(true),
        "{name}: {response}"
    );
    response["result"]["structuredContent"].clone()
}

fn refused(data_dir: &Path, name: &str, arguments: Value) -> Value {
    let response = call(data_dir, name, arguments);
    response
        .get("error")
        .unwrap_or_else(|| panic!("{name} must be refused: {response}"))
        .clone()
}

fn card(data_dir: &Path, key: &str) -> Value {
    ok(
        data_dir,
        "hylla_card_get",
        json!({"card_id": key, "include_threads": false}),
    )
}

fn create(data_dir: &Path, key: &str, column: &str, body: &str) {
    ok(
        data_dir,
        "hylla_card_create",
        json!({"card_id": key, "author": ORCH, "column": column, "title": key, "body": body}),
    );
}

fn joined(lines: &[&str]) -> String {
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

const PLAN: [&str; 7] = [
    "# Plan",
    "",
    "| key | state | card |",
    "| --- | --- | --- |",
    "| a | open | [open](./ref/k-open) |",
    "| b | open | [done](./ref/k-done) |",
    "| c | open | [other](./ref/k-other) |",
];

/// A patch read from the outline changes its row; the body reads back with that row alone
/// changed and every link as it was. A patch on the version read before is refused as drift.
#[test]
fn a_patch_over_stdio_changes_one_row_and_keeps_every_link() {
    let env = env();
    let dir = &env.data_dir;
    create(dir, "open-card", "backlog", "open");
    create(dir, "done-card", "done", "done");
    create(dir, "other-card", "backlog", "other");
    ok(
        dir,
        "hylla_card_create",
        json!({"card_id": "plan", "author": ORCH, "column": "backlog", "title": "Plan",
        "body": joined(&PLAN), "links": [
            {"key": "k-open", "target": {"kind": "card", "card_id": "open-card"}},
            {"key": "k-done", "target": {"kind": "card", "card_id": "done-card"}},
            {"key": "k-other", "target": {"kind": "card", "card_id": "other-card"}},
        ]}),
    );
    let before = card(dir, "plan");
    let outline = ok(dir, "hylla_card_outline", json!({"card_key": "plan"}));
    assert_eq!(outline["version"], before["version"], "{outline}");
    let row = outline["units"]
        .as_array()
        .expect("units")
        .iter()
        .find(|u| u["kind"] == json!("pipe_table_row") && u["start_line"] == json!(6))
        .unwrap_or_else(|| panic!("the b row: {outline}"))
        .clone();
    ok(
        dir,
        "hylla_card_patch",
        json!({"card_key": "plan", "author": ORCH, "version": before["version"],
               "ops": [{"op": "replace",
                        "unit": {"region_hash": row["region_hash"],
                                 "lines": {"start": 6, "end": 6}},
                        "text": "| b | done | [done](./ref/k-done) |"}]}),
    );
    let after = card(dir, "plan");
    let mut expected = PLAN;
    expected[5] = "| b | done | [done](./ref/k-done) |";
    assert_eq!(after["body"], json!(joined(&expected)));
    assert_eq!(after["links"], before["links"], "every link as it was");
    assert_ne!(after["version"], before["version"]);

    let stale = refused(
        dir,
        "hylla_card_patch",
        json!({"card_key": "plan", "author": ORCH, "version": before["version"],
               "ops": [{"op": "remove", "unit": {"region_hash": row["region_hash"]}}]}),
    );
    assert_eq!(stale["data"]["hylla_error"], json!("drift"), "{stale}");
    assert_eq!(
        card(dir, "plan")["body"],
        json!(joined(&expected)),
        "nothing written"
    );
}

/// Resending the text with the open card's link left out is refused naming that card;
/// leaving out the Done card's passes; `links_remove` of the open card's passes.
#[test]
fn the_link_drop_guard_holds_over_stdio() {
    let env = env();
    let dir = &env.data_dir;
    create(dir, "open-card", "backlog", "open");
    create(dir, "done-card", "done", "done");
    let link =
        |key: &str, card: &str| json!({"key": key, "target": {"kind": "card", "card_id": card}});
    ok(
        dir,
        "hylla_card_create",
        json!({"card_id": "source", "author": ORCH, "column": "backlog", "title": "Source",
               "body": "[o](./ref/k-open) [d](./ref/k-done)\n",
               "links": [link("k-open", "open-card"), link("k-done", "done-card")]}),
    );
    let version = card(dir, "source")["version"].clone();

    let refusal = refused(
        dir,
        "hylla_card_edit",
        json!({"card_key": "source", "author": ORCH, "version": version,
               "body": "[d](./ref/k-done)\n", "links": [link("k-done", "done-card")]}),
    );
    assert_eq!(
        refusal["data"]["hylla_error"],
        json!("link-drop-open"),
        "{refusal}"
    );
    let said = refusal["message"].as_str().unwrap_or_default();
    assert!(said.contains("open-card"), "names the card: {refusal}");
    assert_eq!(card(dir, "source")["version"], version, "nothing written");

    ok(
        dir,
        "hylla_card_edit",
        json!({"card_key": "source", "author": ORCH, "version": version,
               "body": "[o](./ref/k-open)\n", "links": [link("k-open", "open-card")]}),
    );
    let version = card(dir, "source")["version"].clone();
    let outline = ok(dir, "hylla_card_outline", json!({"card_key":"source"}));
    ok(
        dir,
        "hylla_card_patch",
        json!({"card_key": "source", "author": ORCH, "version": version,
               "ops": [{"op":"replace", "unit":{"region_hash":outline["units"][0]["region_hash"]}, "text":"removed"}],
               "links_remove": ["k-open"]}),
    );
    assert!(
        card(dir, "source")
            .get("links")
            .is_none_or(|l| l == &json!([])),
        "the open card's link went by name"
    );
}
