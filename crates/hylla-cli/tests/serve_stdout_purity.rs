//! Integration test: spawns the real `hylla` binary running `serve` and
//! proves stdout carries NOTHING but the MCP JSON-RPC stream — every
//! diagnostic (this test forces `info`-level tracing via `RUST_LOG`) lands
//! on stderr instead. A single stray `println!`/log line reaching stdout
//! would corrupt every MCP client's JSON-RPC framing, so this is a hard
//! acceptance gate for `hylla serve`, not a nice-to-have.

use std::process::{Command, Stdio};

/// Runs `hylla serve` against an in-memory (`:memory:`) config so the test
/// touches no real filesystem state, immediately closes stdin (the
/// documented EOF cancellation point — see `hylla_mcp::serve_stdio`'s doc),
/// and asserts every byte written to stdout parses as a JSON value while
/// stderr carries this run's own tracing output.
#[test]
fn serve_writes_only_json_rpc_to_stdout_and_logs_go_to_stderr() {
    let config_dir = tempfile::tempdir().expect("tempdir");
    let config_path = config_dir.path().join("hylla.toml");
    std::fs::write(&config_path, "[storage]\ndb_path = \":memory:\"\n").expect("write config");

    let mut child = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args(["--config", config_path.to_str().unwrap(), "serve"])
        .env("RUST_LOG", "info")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hylla serve");

    // Close stdin immediately: `serve_stdio`'s natural cancellation point is
    // EOF on stdin, so dropping the write end here lets the process exit on
    // its own rather than requiring a kill.
    drop(child.stdin.take());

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
    // MCP JSON-RPC framing) — never a log line, a banner, or free text. No
    // client ever sent a request here, so the strongest available
    // assertion for an unattended handshake-less run is "stdout is either
    // empty or, if not, every line is well-formed JSON" — a stray log line
    // would fail the JSON parse and fail this test.
    let stdout = String::from_utf8(output.stdout).expect("stdout is valid utf8");
    for line in stdout.lines().filter(|l| !l.trim().is_empty()) {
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
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hylla"));
    cmd.arg("--help")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let output = cmd.output().expect("run --help");
    assert!(output.status.success());
}
