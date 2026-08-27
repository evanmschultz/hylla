//! Integration test: spawns the real `hylla` binary running `serve` and drives
//! a `tools/call hylla_settings_model_list` round-trip over the MCP stdio
//! stream, proving the orch-only settings-admin family (EM4B/DL-89) is actually
//! WIRED on the production `build_server` path.
//!
//! This is the behavioral proof of finding W25A-1: `build_server` now calls
//! `.with_settings(...)`, so `HyllaServer::settings_db()` resolves to a real
//! store rather than fail-loud `SettingsNotConfigured`. `settings_db()` is
//! `pub(crate)` to `hylla-mcp`, so it cannot be asserted from an in-crate
//! `hylla-cli` unit test — the full binary round-trip (the exact `run` →
//! `build_server` → `.with_settings` path, mirroring `serve_stdout_purity.rs`'s
//! harness) is the only way to observe the wiring end-to-end.
//!
//! An UNBOUND (no `--artifact-id/--branch/--version-pin`) serve is the
//! orchestrator's own surface, so `enforce_orch_only` PASSES; the only
//! remaining failure mode for `hylla_settings_model_list` is an unwired store.
//! Before the fix the call returned a JSON-RPC error ("no settings.db
//! configured on this server"); after it, a success `result` with an empty
//! `models` list. This test asserts the success shape and the absence of the
//! not-configured error string.

use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

/// Runs `hylla serve` (unbound) against an in-memory corpus rooted at a tmp
/// `data_dir`, completes the MCP handshake, then issues one
/// `tools/call hylla_settings_model_list` and asserts its response is a success
/// `result` — proving the settings-admin store is wired on the real serve path.
#[test]
fn serve_wires_the_orch_only_settings_admin_store() {
    let config_dir = tempfile::tempdir().expect("tempdir");
    let config_path = config_dir.path().join("hylla.toml");
    let data_dir = config_dir.path().join("state");
    std::fs::write(
        &config_path,
        format!(
            "data_dir = {:?}\n\n[storage]\ndb_path = \":memory:\"\n\n{}",
            data_dir.to_str().expect("utf8 tempdir"),
            // Serve RESOLVES the declaration; only an ingest would dial the
            // route, and this run never ingests.
            hylla_test_support::embed_content_declaration("http://127.0.0.1:1/v1"),
        ),
    )
    .expect("write config");

    let mut child = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args(["--config", config_path.to_str().unwrap(), "serve"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hylla serve");

    {
        let mut stdin = child.stdin.take().expect("child stdin");
        let init_params = json!({
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": {"name": "settings-wired-test", "version": "0.1.0"},
        });
        let init_request =
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": init_params});
        writeln!(stdin, "{init_request}").expect("write initialize request");
        let initialized = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        writeln!(stdin, "{initialized}").expect("write initialized notification");
        // The load-bearing call: list the orch-only model-tiering settings. An
        // unbound serve passes the orch-only gate, so a NON-error response
        // proves `.with_settings` wired a real store (empty `models` list).
        let list_call = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {"name": "hylla_settings_model_list", "arguments": {}},
        });
        writeln!(stdin, "{list_call}").expect("write tools/call request");
        stdin.flush().expect("flush stdin");
        // `stdin` drops here (EOF) — the post-handshake cancellation point.
    }

    let output = child
        .wait_with_output()
        .expect("wait for hylla serve to exit on stdin EOF");
    let stdout = String::from_utf8(output.stdout).expect("stdout is valid utf8");
    let stderr = String::from_utf8(output.stderr).expect("stderr is valid utf8");

    // The negative proof: the fail-loud "no settings.db configured" surface must
    // NOT appear — its presence would mean `.with_settings` was never called.
    assert!(
        !stdout.contains("no settings.db configured"),
        "settings-admin store was NOT wired (SettingsNotConfigured surfaced): {stdout:?}"
    );

    // The positive proof: locate the id=2 response and assert it is a success
    // `result` (structured list), never a JSON-RPC `error`.
    let response = stdout
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v.get("id") == Some(&json!(2)))
        .unwrap_or_else(|| {
            panic!("no id=2 tools/call response on stdout; stdout={stdout:?} stderr={stderr:?}")
        });
    assert!(
        response.get("error").is_none(),
        "hylla_settings_model_list returned an error (store unwired?): {response}"
    );
    let result = response
        .get("result")
        .unwrap_or_else(|| panic!("id=2 response missing `result`: {response}"));
    // rmcp wraps the `Json<SettingsModelListOutput>` under `structuredContent`;
    // an empty store lists zero models with no truncation. Assert the shape
    // rather than exact serialization so an rmcp envelope tweak never
    // false-fails this wiring proof.
    let text = result.to_string();
    assert!(
        text.contains("\"models\""),
        "expected a SettingsModelListOutput (models field) in the result: {result}"
    );
}
