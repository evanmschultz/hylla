//! Integration test: drives `hylla_admin_prompt_{upsert,get,delete}` over the
//! REAL `hylla serve` stdio stream.
//!
//! The property is not visual and not in-crate: the handlers resolve
//! `settings_db()`, which is `pub(crate)` to `hylla-mcp`, so only the full
//! binary round-trip observes that the admin prompt family reaches real
//! `settings.db` rows on the production `build_server` path. An unbound serve
//! is the orchestrator's own surface, so the Sm orch-only gate passes and the
//! only remaining failure mode is an unwired or stubbed handler.
//!
//! Each response is READ BEFORE the next request is written: the server
//! dispatches concurrently, so a batch of pipelined writes lets the read race
//! its own write and reports a miss that never happened.

use std::io::{BufRead, BufReader, Write};
use std::process::{ChildStdin, ChildStdout, Stdio};

use serde_json::{Value, json};

use crate::settings_approval;
use crate::settings_rows;

/// The declared body; distinctive bytes so an echo cannot be confused with a
/// default, a schema string, or another row.
const BODY: &str = "R12 declared body: ⟪HYLLA_DATA⟫ marker 7f3a";

/// Writes one JSON-RPC line and drains stdout until that exact id answers.
fn request(
    stdin: &mut ChildStdin,
    stdout: &mut BufReader<ChildStdout>,
    id: i64,
    body: Value,
) -> Value {
    writeln!(stdin, "{body}").expect("write request");
    stdin.flush().expect("flush request");
    loop {
        let mut line = String::new();
        let read = stdout.read_line(&mut line).expect("read stdout");
        assert!(read > 0, "stdout closed before id={id} answered");
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if value.get("id") == Some(&json!(id)) {
            return value;
        }
    }
}

fn call(
    stdin: &mut ChildStdin,
    stdout: &mut BufReader<ChildStdout>,
    id: i64,
    name: &str,
    args: Value,
) -> Value {
    request(
        stdin,
        stdout,
        id,
        json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": name, "arguments": args},
        }),
    )
}

#[test]
fn serve_admin_prompt_upsert_get_delete_round_trip() {
    let config_dir = tempfile::tempdir().expect("tempdir");
    let data_dir = config_dir.path().join("state");
    // Serve RESOLVES the declaration; only an ingest would dial it.
    settings_rows::declare_serve(
        &data_dir,
        ":memory:",
        settings_rows::UNREACHABLE_EMBED_BASE_URL,
    );

    let mut child = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"))
        .env("HYLLA_DATA_DIR", &data_dir)
        .arg("serve")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hylla serve");

    let mut stdin = child.stdin.take().expect("child stdin");
    let mut stdout = BufReader::new(child.stdout.take().expect("child stdout"));

    let init = request(
        &mut stdin,
        &mut stdout,
        1,
        json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "admin-prompt-roundtrip", "version": "0.1.0"},
            },
        }),
    );
    assert!(init.get("error").is_none(), "initialize failed: {init}");
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
    )
    .expect("write initialized");
    stdin.flush().expect("flush initialized");

    let key = json!({"prompt_group": "default", "node_type": "code.fn", "action": "summarize"});
    let mut upsert_args = key.clone();
    upsert_args["template"] = json!(BODY);

    let upsert = call(
        &mut stdin,
        &mut stdout,
        2,
        "hylla_admin_prompt_upsert",
        upsert_args,
    );
    assert!(upsert.get("error").is_none(), "upsert failed: {upsert}");
    // The write waits for the person; nothing is stored until they approve.
    let unapproved = call(
        &mut stdin,
        &mut stdout,
        20,
        "hylla_admin_prompt_get",
        key.clone(),
    );
    assert_eq!(
        unapproved
            .pointer("/error/data/hylla_error")
            .and_then(Value::as_str),
        Some("prompt-not-found"),
        "an unapproved upsert stored a template: {unapproved}"
    );
    settings_approval::approve(&data_dir, &upsert);

    // The echo: a get after the write reproduces the declared body byte for byte.
    let got = call(
        &mut stdin,
        &mut stdout,
        3,
        "hylla_admin_prompt_get",
        key.clone(),
    );
    assert!(got.get("error").is_none(), "get failed: {got}");
    assert_eq!(
        got.pointer("/result/structuredContent/template")
            .and_then(Value::as_str),
        Some(BODY),
        "get must echo the exact declared body: {got}"
    );

    let deleted = call(
        &mut stdin,
        &mut stdout,
        4,
        "hylla_admin_prompt_delete",
        key.clone(),
    );
    assert!(deleted.get("error").is_none(), "delete failed: {deleted}");
    assert_eq!(
        settings_approval::approve(&data_dir, &deleted)
            .pointer("/deleted")
            .and_then(Value::as_bool),
        Some(true),
        "delete must report the row it removed: {deleted}"
    );

    // After delete the key is GONE and the refusal is typed — never a silent
    // empty success that a caller would read as "the template is blank".
    let after = call(&mut stdin, &mut stdout, 5, "hylla_admin_prompt_get", key);
    let err = after
        .get("error")
        .unwrap_or_else(|| panic!("get after delete must be a typed error, got: {after}"));
    assert_eq!(
        err.pointer("/data/hylla_error").and_then(Value::as_str),
        Some("prompt-not-found"),
        "get after delete must carry the typed not-found tag: {after}"
    );

    drop(stdin);
    child.wait().expect("serve exits on stdin EOF");
}
