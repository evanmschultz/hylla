//! Integration test: spawns the real `hylla` binary running `serve` and drives a
//! `tools/call hylla_audit_query_run` round trip over the MCP stdio stream,
//! proving the `audit.db` read handle the three `hylla_audit_query_*` tools
//! resolve through is actually WIRED on the production `build_server` path.
//!
//! `HyllaServer::audit_db()` is `pub(crate)` to `hylla-mcp`, and a live
//! `call_tool` round trip is unreachable from a Rust unit test (rmcp's
//! `RequestContext` constructor is crate-private and the `client` role is absent
//! from the workspace feature pin), so the full binary round trip is the only
//! observation of this wiring that exists.
//!
//! The distinction the typed refusal exists for — "configured but no runs" vs
//! "no audit store at all" — is held by the two `hylla-mcp` siblings
//! `tools::audit::tests::unknown_key_is_empty_not_error` (wired, unknown key,
//! `Ok(empty)`) and `tools::audit::tests::no_audit_db_configured_is_typed_fail_loud`
//! (unwired, typed `AuditNotConfigured`). A change collapsing the two states
//! would satisfy this test and redden that pair.

use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

/// The fail-loud refusal text a serve with NO audit store wired returns. Matched
/// as a NEGATIVE: its presence on stdout means `build_server` never called
/// `with_audit`.
const NOT_CONFIGURED: &str = "no audit.db configured";

/// Runs `hylla serve` (unbound) against an in-memory corpus rooted at a tmp
/// `data_dir`, completes the MCP handshake, then issues one
/// `tools/call hylla_audit_query_run` for a run id that was never minted and
/// asserts the response is a success `result` carrying an empty `tool_calls`
/// stream — a real answer, which only a wired store can produce.
#[test]
fn serve_wires_the_audit_query_store() {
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
        let init_request = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "audit-wired-test", "version": "0.1.0"},
            },
        });
        writeln!(stdin, "{init_request}").expect("write initialize request");
        let initialized = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        writeln!(stdin, "{initialized}").expect("write initialized notification");
        // The load-bearing call. The run id is deliberately one nothing minted:
        // an EMPTY stream is the correct answer, and only a server holding a real
        // handle can give it — an unwired one refuses instead.
        let query = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "hylla_audit_query_run",
                "arguments": {"run_id": "run-that-was-never-minted"},
            },
        });
        writeln!(stdin, "{query}").expect("write tools/call request");
        stdin.flush().expect("flush stdin");
        // `stdin` drops here (EOF) — the post-handshake cancellation point.
    }

    let output = child
        .wait_with_output()
        .expect("wait for hylla serve to exit on stdin EOF");
    let stdout = String::from_utf8(output.stdout).expect("stdout is valid utf8");
    let stderr = String::from_utf8(output.stderr).expect("stderr is valid utf8");

    assert!(
        !stdout.contains(NOT_CONFIGURED),
        "audit store was NOT wired (AuditNotConfigured surfaced): {stdout:?}"
    );

    let response = stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|value| value.get("id") == Some(&json!(2)))
        .unwrap_or_else(|| {
            panic!("no id=2 tools/call response on stdout; stdout={stdout:?} stderr={stderr:?}")
        });
    assert!(
        response.get("error").is_none(),
        "hylla_audit_query_run returned an error (store unwired?): {response}"
    );
    let result = response
        .get("result")
        .unwrap_or_else(|| panic!("id=2 response missing `result`: {response}"));
    // rmcp wraps `Json<AuditRunCallsOutput>` under `structuredContent`. Assert
    // the shape rather than an exact serialization so an rmcp envelope tweak
    // never false-fails this wiring proof.
    let structured = result
        .get("structuredContent")
        .unwrap_or_else(|| panic!("id=2 result missing `structuredContent`: {result}"));
    assert_eq!(
        structured.get("tool_calls"),
        Some(&json!([])),
        "a never-minted run must answer with an EMPTY stream: {structured}"
    );
    assert_eq!(
        structured.get("truncated"),
        Some(&json!(false)),
        "a limit-less query is cursor-drained, never truncated: {structured}"
    );
}
