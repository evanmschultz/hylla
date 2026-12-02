//! Integration test: spawns the real `hylla` binary running `serve` and
//! proves stdout carries NOTHING but the MCP JSON-RPC stream — every
//! diagnostic (this test forces `info`-level tracing via `RUST_LOG`) lands
//! on stderr instead. A single stray `println!`/log line reaching stdout
//! would corrupt every MCP client's JSON-RPC framing, so this is a hard
//! acceptance gate for `hylla serve`, not a nice-to-have.

use std::io::Write;
use std::process::Stdio;

use serde_json::json;

use crate::settings_rows;

/// Runs `hylla serve` against an in-memory (`:memory:`) corpus rooted at a
/// tmp `data_dir` (so the one on-disk file serve now needs — the settings.db
/// trust store it wires unconditionally — lands in the sandbox, never the
/// shared platform dir where concurrent test processes would lock it), drives
/// a minimal real
/// `initialize`/`notifications/initialized` MCP handshake (rmcp's
/// `ServiceExt::serve` only considers the connection established once
/// `initialize` completes — an EOF on stdin BEFORE that point is reported as
/// a real `ServeStdioError::Initialize`, not a clean shutdown, so this test
/// completes the handshake first rather than asserting a false "immediate
/// EOF exits cleanly" claim), then closes stdin (the documented EOF
/// cancellation point post-handshake — see `hylla_mcp::serve_stdio`'s doc)
/// and asserts every byte written to stdout parses as a JSON value while
/// stderr carries this run's own tracing output.
#[test]
fn serve_writes_only_json_rpc_to_stdout_and_logs_go_to_stderr() {
    let config_dir = tempfile::tempdir().expect("tempdir");
    let data_dir = config_dir.path().join("state");
    // Serve RESOLVES the declaration; only an ingest would dial the route, and
    // this run never ingests.
    settings_rows::declare_serve(
        &data_dir,
        ":memory:",
        settings_rows::UNREACHABLE_EMBED_BASE_URL,
    );

    let mut child = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"))
        .env("HYLLA_DATA_DIR", &data_dir)
        .arg("serve")
        .env("RUST_LOG", "info")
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
            "clientInfo": {"name": "stdout-purity-test", "version": "0.1.0"},
        });
        let init_request =
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": init_params});
        writeln!(stdin, "{init_request}").expect("write initialize request");
        let initialized = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        writeln!(stdin, "{initialized}").expect("write initialized notification");
        stdin.flush().expect("flush stdin");
        // `stdin` drops here, closing the write end: `serve_stdio`'s
        // natural cancellation point (EOF on stdin) is reached only AFTER
        // the handshake above completed, letting the process exit cleanly.
    }

    let output = child
        .wait_with_output()
        .expect("wait for hylla serve to exit on stdin EOF");

    assert!(
        output.status.success(),
        "hylla serve did not exit cleanly on stdin EOF: status={:?} stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );

    // Stdout protocol purity: every non-empty line must be valid JSON (the
    // MCP JSON-RPC framing, here the real `initialize` response) — never a
    // log line, a banner, or free text. A stray log line would fail the
    // JSON parse and fail this test.
    let stdout = String::from_utf8(output.stdout).expect("stdout is valid utf8");
    let stdout_lines: Vec<&str> = stdout.lines().filter(|l| !l.trim().is_empty()).collect();
    assert!(
        !stdout_lines.is_empty(),
        "expected at least the initialize response on stdout"
    );
    for line in &stdout_lines {
        serde_json::from_str::<serde_json::Value>(line).unwrap_or_else(|e| {
            panic!("stdout line is not valid JSON-RPC (protocol purity violated): {line:?}: {e}")
        });
    }

    // The load-bearing negative: our own startup log line must NOT have
    // leaked into stdout.
    assert!(
        !stdout.contains("serving MCP over stdio"),
        "a tracing log line leaked into stdout: {stdout:?}"
    );

    // And the positive: that same log line DID land on stderr, proving
    // tracing is actually wired to stderr rather than merely absent.
    let stderr = String::from_utf8(output.stderr).expect("stderr is valid utf8");
    assert!(
        stderr.contains("serving MCP over stdio"),
        "expected the startup log line on stderr, got: {stderr:?}"
    );
}

/// Sanity check the test binary itself is reachable and the harness'
/// `CARGO_BIN_EXE_hylla` wiring works, independent of the serve-specific
/// assertions above — a `--help` invocation should always succeed and
/// print to stdout (not a protocol stream, so unrestricted here).
#[test]
fn help_flag_exits_successfully() {
    let data_dir = tempfile::tempdir().expect("help fixture root");
    let mut cmd = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"));
    cmd.env("HYLLA_DATA_DIR", data_dir.path())
        .arg("--help")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let output = cmd.output().expect("run --help");
    assert!(output.status.success());
}
