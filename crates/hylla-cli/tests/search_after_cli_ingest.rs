//! Regression test for the `ensure_schema` inherent-vs-trait bug: a database
//! created the way the real `hylla` binary creates one (`hylla ingest`
//! opening storage via `cmd::common::open_storage`) must be searchable by
//! `hylla_search` afterward — before the fix, `open_storage` called the
//! `LibsqlStorage` inherent `ensure_schema` (core tables only, method
//! resolution prefers inherent methods over the `Storage` trait method of
//! the same name), so `nodes_fts` was never created and every CLI-created
//! database's first search died with `no such table: nodes_fts`.
//!
//! Modeled on `lagom_compat.rs`'s real-binary JSON-RPC spawn shape: this
//! drives the actual `hylla` binary twice against the SAME on-disk database
//! (an on-disk path, not `:memory:`, since `ingest` and `serve` are separate
//! process invocations that must share persisted state) — first `hylla
//! ingest` a tiny real fixture repo, then `hylla serve` and a real MCP
//! `tools/call` for `hylla_search` — and asserts the search actually recalls
//! the ingested function by name.

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};

fn send_line(stdin: &mut impl Write, msg: &Value) {
    let line = serde_json::to_string(msg).expect("serialize JSON-RPC message");
    writeln!(stdin, "{line}").expect("write JSON-RPC line to hylla serve's stdin");
    stdin.flush().expect("flush stdin");
}

/// Real, on-disk, two-process proof: `hylla ingest` a tiny fixture repo into
/// a fresh on-disk db, then `hylla serve` against that same db and confirm a
/// real `hylla_search` MCP call recalls the ingested function.
#[test]
fn hylla_search_finds_a_node_ingested_via_the_cli_binary() {
    let workdir = tempfile::tempdir().expect("tempdir");
    let db_path = workdir.path().join("hylla.sqlite3");
    let config_path = workdir.path().join("hylla.toml");
    // The endpoint is bound HERE, in the parent, and both spawned `hylla`
    // processes reach it through the port the declaration below names: ingest
    // dials it, serve only resolves it. It echoes one vector per posted input,
    // so nothing pins the node count this real fixture walk decides.
    let embed_base_url = hylla_test_support::fixture_server::spawn_echo_embeddings_server(
        hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM,
    );
    std::fs::write(
        &config_path,
        format!(
            "[storage]\ndb_path = {:?}\n{}",
            db_path.to_str().expect("utf8 tmp path"),
            hylla_test_support::embed_content_declaration(&format!("{embed_base_url}/v1"))
        ),
    )
    .expect("write config");

    let repo_dir = workdir.path().join("repo");
    std::fs::create_dir_all(&repo_dir).expect("create repo dir");
    std::fs::write(
        repo_dir.join("lib.rs"),
        "pub fn distinctivecliingestsearchtarget() -> u32 {\n    42\n}\n",
    )
    .expect("write fixture source file");

    // --- Step 1: `hylla ingest` the fixture repo through the real binary,
    // exactly the code path `cmd::common::open_storage` guards.
    let ingest_status = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args([
            "--config",
            config_path.to_str().unwrap(),
            "ingest",
            "repo",
            repo_dir.to_str().unwrap(),
            "--artifact-id",
            "github.com/hylla-io/cli-search-regression-fixture",
            "--branch",
            "main",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("run hylla ingest");
    assert!(
        ingest_status.status.success(),
        "hylla ingest failed: stdout={} stderr={}",
        String::from_utf8_lossy(&ingest_status.stdout),
        String::from_utf8_lossy(&ingest_status.stderr)
    );

    // --- Step 2: `hylla serve` against that SAME on-disk db, drive a real
    // MCP handshake, then call `hylla_search`.
    let mut child = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args(["--config", config_path.to_str().unwrap(), "serve"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hylla serve");

    let mut stdin = child.stdin.take().expect("child stdin");
    let stdout = child.stdout.take().expect("child stdout");

    let (tx, rx) = mpsc::channel::<String>();
    let reader_handle = std::thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            if line.trim().is_empty() {
                continue;
            }
            if tx.send(line).is_err() {
                break;
            }
        }
    });

    let recv_response = || -> Value {
        let line = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("hylla serve did not respond within 10s");
        serde_json::from_str(&line)
            .unwrap_or_else(|e| panic!("response line is not valid JSON: {line:?}: {e}"))
    };

    let init_params = json!({
        "protocolVersion": "2025-11-25",
        "capabilities": {},
        "clientInfo": {"name": "search-regression-test", "version": "0.1.0"},
    });
    send_line(
        &mut stdin,
        &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": init_params}),
    );
    let init_response = recv_response();
    assert!(
        init_response.get("result").is_some(),
        "initialize did not succeed: {init_response}"
    );
    send_line(
        &mut stdin,
        &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    );

    send_line(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "hylla_search",
                // G14-B3: the primary read tools now require the mandatory
                // authority triple (artifact_id/branch/version_pin) at the top
                // level under `deny_unknown_fields`. Pin the SAME artifact the
                // ingest above created; `@LATEST` resolves to the sole committed
                // snapshot this fresh single-ingest db holds (deterministic — one
                // ingest, one snapshot).
                "arguments": {
                    "query": "distinctivecliingestsearchtarget",
                    "artifact_id": "github.com/hylla-io/cli-search-regression-fixture",
                    "branch": "main",
                    "version_pin": "@LATEST",
                },
            },
        }),
    );
    let search_response = recv_response();

    // The load-bearing regression assertion: before the fix this call
    // errors with `no such table: nodes_fts` (surfaced as a JSON-RPC error
    // object or an `isError: true` tool result) rather than returning hits.
    assert!(
        search_response.get("error").is_none(),
        "hylla_search returned a JSON-RPC error (regression: nodes_fts likely \
         missing on a CLI-created database): {search_response}"
    );
    let result = &search_response["result"];
    assert_ne!(
        result.get("isError"),
        Some(&Value::Bool(true)),
        "hylla_search tool call reported isError: {search_response}"
    );

    let content = result["content"]
        .as_array()
        .unwrap_or_else(|| panic!("tools/call result missing content array: {search_response}"));
    let text = content
        .iter()
        .find_map(|c| c["text"].as_str())
        .unwrap_or_else(|| panic!("tools/call content had no text block: {search_response}"));
    let output: Value =
        serde_json::from_str(text).expect("hylla_search tool output text is valid JSON");
    eprintln!("hylla_search live output: {output}");

    let items = output["items"]
        .as_array()
        .unwrap_or_else(|| panic!("hylla_search output missing items array: {output}"));
    assert!(
        items
            .iter()
            .any(|i| i["name"].as_str() == Some("distinctivecliingestsearchtarget")),
        "expected hylla_search to recall the CLI-ingested function, got: {output}"
    );

    drop(stdin);
    let status = child
        .wait()
        .expect("wait for hylla serve to exit on stdin EOF");
    assert!(status.success(), "hylla serve exited non-zero: {status:?}");
    reader_handle.join().expect("stdout reader thread panicked");
}
