//! `hylla_ingest` over MCP stdio, on code whose declared language server cannot
//! run, answers a typed caller-actionable error carrying the server and its
//! install hint as data, driven through the real `hylla serve` binary.

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

use hylla_settings::{LspServer, SettingsDb};
use serde_json::{Value, json};

const ABSENT_SERVER: &str = "hylla-serve-absent-language-server";
const INSTALL_HINT: &str = "cargo install hylla-serve-absent-language-server";
/// JSON-RPC `invalid_params`: the fix is the caller's, not a server fault.
const INVALID_PARAMS: i64 = -32602;

#[tokio::test(flavor = "multi_thread")]
async fn mcp_ingest_missing_server_is_a_typed_error_with_install_hint() {
    let root = tempfile::tempdir().expect("tempdir");
    let config_path = root.path().join("hylla.toml");
    let data_dir = root.path().join("state");
    let repo = root.path().join("repo");
    std::fs::create_dir_all(&repo).expect("repo dir");
    std::fs::write(repo.join("lib.rs"), "pub fn f() -> u32 {\n    1\n}\n").expect("write source");
    std::fs::write(
        &config_path,
        format!(
            "data_dir = {:?}\n\n[storage]\ndb_path = \":memory:\"\n\n{}",
            data_dir.to_str().expect("utf8 tempdir"),
            // The refusal precedes any embedding call, so the route is never dialled.
            hylla_test_support::embed_content_declaration("http://127.0.0.1:1/v1"),
        ),
    )
    .expect("write config");
    let config = config_path.to_str().expect("utf8 config");

    // Seed first, so the declaration below overrides the shipped rust row.
    let seeded = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args(["--config", config, "--json", "lsp", "list"])
        .output()
        .expect("spawn hylla lsp list");
    assert!(
        seeded.status.success(),
        "setup: `hylla lsp list` failed: {}",
        String::from_utf8_lossy(&seeded.stderr)
    );
    let settings_path = camino::Utf8PathBuf::from_path_buf(data_dir.join("settings.db"))
        .expect("utf8 settings path");
    SettingsDb::open(&settings_path)
        .await
        .expect("setup: open settings.db")
        .lsp_set(&LspServer {
            language: "rust".to_owned(),
            command: ABSENT_SERVER.to_owned(),
            args: vec![],
            root_markers: None,
            install_hint: Some(INSTALL_HINT.to_owned()),
        })
        .await
        .expect("setup: declare an absent rust server");

    let mut child = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args(["--config", config, "serve"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hylla serve");
    let mut stdin = child.stdin.take().expect("child stdin");
    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-11-25",
        "capabilities": {},
        "clientInfo": {"name": "ingest-missing-server-test", "version": "0.1.0"},
    }});
    writeln!(stdin, "{init}").expect("write initialize");
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
    )
    .expect("write initialized");
    let call = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
        "name": "hylla_ingest",
        "arguments": {
            "repo": repo.to_str().expect("utf8 repo"),
            "artifact_id": "github.com/hylla-io/missing-server-fixture",
            "branch": "main",
            "version": "0.0.1",
            "mode": "structural",
            "blob_root": root.path().join("blobs").to_str().expect("utf8 blobs"),
            "artifact_type": "code",
            "prompt_profile": "default",
        },
    }});
    writeln!(stdin, "{call}").expect("write tools/call");
    stdin.flush().expect("flush");

    // Read until the id=2 answer BEFORE closing stdin, so EOF cannot cancel the
    // call ahead of its response.
    let stdout = child.stdout.take().expect("child stdout");
    let mut response = None;
    let mut seen = Vec::new();
    for line in BufReader::new(stdout).lines() {
        let line = line.expect("read stdout line");
        let value: Value = serde_json::from_str(&line)
            .unwrap_or_else(|e| panic!("non-JSON-RPC line on serve stdout ({e}): {line}"));
        if value.get("id") == Some(&json!(2)) {
            response = Some(value);
            break;
        }
        seen.push(line);
    }
    drop(stdin);
    let output = child.wait_with_output().expect("wait for serve");
    let response = response.unwrap_or_else(|| {
        panic!(
            "no id=2 response; stdout={seen:?} stderr={}",
            String::from_utf8_lossy(&output.stderr)
        )
    });

    let error = response
        .get("error")
        .unwrap_or_else(|| panic!("ingest with an absent server did not fail: {response}"));
    assert_eq!(error["code"], INVALID_PARAMS, "{response}");
    let message = error["message"].as_str().expect("message");
    assert!(
        message.contains(ABSENT_SERVER) && message.contains(INSTALL_HINT),
        "message does not carry the server and install hint: {response}"
    );
    let data = &error["data"];
    assert_eq!(data["type"], "language_server_missing", "{response}");
    assert_eq!(data["language"], "rust", "{response}");
    assert_eq!(data["expected"][0]["command"], ABSENT_SERVER, "{response}");
    assert_eq!(
        data["expected"][0]["install_hint"], INSTALL_HINT,
        "{response}"
    );
}
