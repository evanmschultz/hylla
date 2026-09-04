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
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};

mod common;

use common::{ServeIo, response_ceiling, send_line};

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
    // Read both pipes on background threads so each `recv` below can bound
    // its wait — a hang here (rather than a clean error) is exactly the
    // failure mode a broken double-initialize handshake would produce, and a
    // test that could hang forever on that failure would be worse than
    // useless in CI.
    let io = ServeIo::attach(&mut child);

    let ceiling = response_ceiling();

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
    let first_init = io.recv_response(&mut child, ceiling);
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
    let first_tools = tool_names(&io.recv_response(&mut child, ceiling));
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
    let second_init = io.recv_response(&mut child, ceiling);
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
    let second_tools = tool_names(&io.recv_response(&mut child, ceiling));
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

    io.join();
}

/// Locks the stderr drain against an undecodable line. A child's diagnosis is
/// the ONLY evidence available in the alive-but-wedged arm, so a decode error
/// on one line may not end the drain: doing so silences every later line and
/// stops emptying the pipe, which at 64 KiB wedges the child for real.
///
/// Drives the ceiling directly with a `Duration` rather than
/// [`response_ceiling`] — a test that set the env var would decide the value
/// for every other test sharing the process.
#[test]
fn a_bad_utf8_stderr_line_does_not_silence_the_lines_after_it() {
    let mut child = Command::new("sh")
        .args([
            "-c",
            // `\377` is never valid UTF-8. The sleep outlives the ceiling
            // below so the child is still ALIVE when the sink is read; `exec`
            // makes it the SAME pid, so the kill below closes the pipes
            // instead of leaving a sleeper holding them past the test.
            "printf 'first\\377line\\nSECOND-PLAIN-LINE\\n' >&2; exec sleep 30",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn stderr probe child");

    let io = ServeIo::attach(&mut child);

    // The drain, not the clock, decides when the sink is ready to be read: the
    // ceiling below is the CONTROL that the child is alive and silent, so it
    // must not double as the wait for bytes the child may not have written yet.

    io.wait_for_stderr(&mut child, "SECOND-PLAIN-LINE");

    // The ceiling panic is the EXPECTED outcome here, so its default report
    // would be noise indistinguishable from a real failure.
    let previous_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        io.recv_response(&mut child, Duration::from_secs(1));
    }));
    std::panic::set_hook(previous_hook);

    child.kill().expect("kill stderr probe child");
    child.wait().expect("reap stderr probe child");
    io.join();

    let payload = caught.expect_err("the wedged child should have hit the response ceiling");
    let message = payload
        .downcast_ref::<String>()
        .cloned()
        .expect("ceiling panic payload is a formatted String");
    assert!(
        message.contains("SECOND-PLAIN-LINE"),
        "the line after the undecodable one never reached the ceiling panic: {message}"
    );
}
