//! Proves the real `hylla serve` binary tolerates lagom's DOUBLE-initialize
//! handshake shape (see `packaging/lagom/README.md`'s caveats section and
//! `scratchpad/preflight/lagom_digest.md` § 5): lagom completes its OWN
//! `initialize` → `notifications/initialized` → `tools/list` drift probe
//! against the upstream at spawn time, then forwards the harness's own
//! LATER `initialize` verbatim on the same stdio session. An rmcp server
//! that errored out (or dropped the connection) on a second `initialize`
//! would break every consumer wrapped by lagom, so this is a hard
//! acceptance gate, not a nice-to-have.
//!
//! Modeled directly on `serve_stdout_purity.rs`'s spawn shape (same crate,
//! same `CARGO_BIN_EXE_hylla` binary, same `[storage]\ndb_path = ":memory:"`
//! config) — the difference is this test drives a full two-round
//! initialize/initialized/tools-list JSON-RPC exchange instead of an
//! immediate stdin close.

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};

/// Writes one JSON-RPC message as a single newline-delimited line — the
/// framing `rmcp`'s `transport-io` stdio transport uses (verified by
/// `serve_stdout_purity.rs`'s own line-oriented stdout assertions).
fn send_line(stdin: &mut impl Write, msg: &Value) {
    let line = serde_json::to_string(msg).expect("serialize JSON-RPC message");
    writeln!(stdin, "{line}").expect("write JSON-RPC line to hylla serve's stdin");
    stdin.flush().expect("flush stdin");
}

/// Extracts the sorted set of tool names from a `tools/list` JSON-RPC
/// response, panicking with the full response on any unexpected shape —
/// preferable to a silent `unwrap_or_default` here since a malformed
/// response IS the failure this test exists to catch.
fn tool_names(response: &Value) -> HashSet<String> {
    response["result"]["tools"]
        .as_array()
        .unwrap_or_else(|| panic!("tools/list response missing result.tools array: {response}"))
        .iter()
        .map(|t| {
            t["name"]
                .as_str()
                .unwrap_or_else(|| panic!("tool entry missing string name: {t}"))
                .to_string()
        })
        .collect()
}

/// Spawns the real `hylla serve` binary against an in-memory (`:memory:`)
/// config, sends lagom's spawn-time `initialize`/`initialized`/`tools/list`
/// probe sequence, then sends a SECOND `initialize`/`initialized`/
/// `tools/list` sequence verbatim (exactly what lagom's forwarded-harness
/// handshake looks like) and asserts: (1) neither `initialize` call errors,
/// (2) the connection survives to answer the second `tools/list`, and (3)
/// the visible tool set is identical across both rounds (no session-state
/// corruption from having seen `initialize` twice).
#[test]
fn hylla_serve_tolerates_lagoms_double_initialize_probe() {
    let config_dir = tempfile::tempdir().expect("tempdir");
    let config_path = config_dir.path().join("hylla.toml");
    // Root the settings.db trust store serve wires under a tmp `data_dir` so it
    // never contends on the shared platform settings.db with a sibling serve
    // test process (`database is locked`); the corpus stays in-memory.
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

    let mut stdin = child.stdin.take().expect("child stdin");
    let stdout = child.stdout.take().expect("child stdout");

    // Read stdout on a background thread into a channel so each `recv`
    // below can bound its wait — a hang here (rather than a clean error)
    // is exactly the failure mode a broken double-initialize handshake
    // would produce, and a test that could hang forever on that failure
    // would be worse than useless in CI.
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

    // lagom's drift-probe protocol version (`PROBE_PROTOCOL_VERSION`,
    // `crates/lagom-proxy/src/bridge.rs:73` per the verified digest) —
    // lagom reads but does not enforce the version rmcp actually returns.
    let init_params = json!({
        "protocolVersion": "2025-11-25",
        "capabilities": {},
        "clientInfo": {"name": "lagom-probe", "version": "0.1.0"},
    });

    // --- Round 1: lagom's own spawn-time handshake against the upstream ---
    send_line(
        &mut stdin,
        &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": init_params}),
    );
    let first_init = recv_response();
    assert!(
        first_init.get("result").is_some(),
        "first initialize did not succeed: {first_init}"
    );

    send_line(
        &mut stdin,
        &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    );

    send_line(
        &mut stdin,
        &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
    );
    let first_tools = tool_names(&recv_response());
    assert!(
        !first_tools.is_empty(),
        "expected a non-empty tool set from the first tools/list"
    );

    // --- Round 2: the harness's own `initialize`, forwarded verbatim by
    // lagom on the SAME stdio session (bridge.rs module doc, per the
    // digest) — this is the exact double-initialize shape being tested.
    send_line(
        &mut stdin,
        &json!({"jsonrpc": "2.0", "id": 3, "method": "initialize", "params": init_params}),
    );
    let second_init = recv_response();
    assert!(
        second_init.get("result").is_some(),
        "second (lagom-forwarded) initialize errored the session instead of \
         being tolerated: {second_init}"
    );

    send_line(
        &mut stdin,
        &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    );

    send_line(
        &mut stdin,
        &json!({"jsonrpc": "2.0", "id": 4, "method": "tools/list", "params": {}}),
    );
    let second_tools = tool_names(&recv_response());
    assert_eq!(
        first_tools, second_tools,
        "tool set changed across the double-initialize — session state corrupted"
    );

    // Clean shutdown: close stdin (the documented EOF cancellation point)
    // and confirm the process actually exits rather than leaving a zombie
    // from a crash that only manifested after the handshake completed.
    drop(stdin);
    let status = child
        .wait()
        .expect("wait for hylla serve to exit on stdin EOF");
    assert!(
        status.success(),
        "hylla serve exited non-zero after the double-initialize probe: {status:?}"
    );

    reader_handle.join().expect("stdout reader thread panicked");
}
