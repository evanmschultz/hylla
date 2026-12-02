//! `hylla serve` under `RUST_LOG=debug` writes no tool call's arguments to stderr: rmcp writes
//! every request it receives whole at DEBUG, and the CLI host holds rmcp at INFO.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::Stdio;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::settings_rows;

/// The whole exchange's deadline, from the spawn to the serve's exit: a serve that never
/// answers, or never ends, is a failure carrying its output, not a hung run.
const DEADLINE: Duration = Duration::from_secs(60);

/// The serve under test: ended when the test ends however it ends, so a failed assertion leaves
/// no process behind.
struct Serve(std::process::Child);

impl Drop for Serve {
    fn drop(&mut self) {
        // Already ended, or ending: either way nothing is left to report from a drop.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Waits for the serve to end within what is left of `deadline`; `None` when it does not.
fn ended_by(
    child: &mut std::process::Child,
    deadline: Instant,
) -> Option<std::process::ExitStatus> {
    loop {
        if let Some(status) = child.try_wait().expect("ask whether the serve ended") {
            return Some(status);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A tool no serve offers: rmcp writes the request before it routes it, so the call reaches the
/// record under test, and it starts nothing on the machine.
const PROBE_TOOL: &str = "hylla_log_hold_probe";

#[test]
fn a_tool_calls_arguments_reach_no_log_under_a_declared_debug() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("the clock is after the epoch")
        .as_nanos();
    let marker = format!("hold-marker-{}-{nanos}", std::process::id());

    let config_dir = tempfile::tempdir().expect("tempdir");
    let data_dir = config_dir.path().join("state");
    settings_rows::declare_serve(
        &data_dir,
        ":memory:",
        settings_rows::UNREACHABLE_EMBED_BASE_URL,
    );

    let deadline = Instant::now() + DEADLINE;
    let mut serve = Serve(
        settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"))
            .env("HYLLA_DATA_DIR", &data_dir)
            .env("RUST_LOG", "debug")
            .arg("serve")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn hylla serve"),
    );
    let child = &mut serve.0;

    // Both streams drain on their own threads: DEBUG fills a pipe faster than one reader
    // waiting on the other stream empties it.
    let stdout = child.stdout.take().expect("child stdout");
    let (lines_tx, lines_rx) = mpsc::channel::<String>();
    let stdout_reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if lines_tx.send(line).is_err() {
                break;
            }
        }
    });
    let mut stderr = child.stderr.take().expect("child stderr");
    let stderr_reader = std::thread::spawn(move || {
        let mut all = String::new();
        stderr.read_to_string(&mut all).expect("read stderr");
        all
    });

    let mut stdin = child.stdin.take().expect("child stdin");
    for message in [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": {"name": "log-hold-test", "version": "0.1.0"},
        }}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
            "name": PROBE_TOOL,
            "arguments": {"prompt": marker},
        }}),
    ] {
        writeln!(stdin, "{message}").expect("write to the serve");
    }
    stdin.flush().expect("flush stdin");

    // The answer to the call is the proof that the request went through rmcp's receive path,
    // where its DEBUG record of the request is written.
    let mut seen = Vec::new();
    let answered = loop {
        // Asked first: a serve that keeps writing other lines must not outrun the deadline
        // through lines already waiting in the channel.
        if Instant::now() >= deadline {
            break false;
        }
        match lines_rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(line) => {
                let is_answer = serde_json::from_str::<Value>(&line)
                    .is_ok_and(|value| value.get("id") == Some(&json!(2)));
                seen.push(line);
                if is_answer {
                    break true;
                }
            }
            Err(_) => break false,
        }
    };
    // With its input closed the serve ends by itself; one that does not is ended here, so the
    // readers below reach the end of their streams either way.
    drop(stdin);
    let status = ended_by(child, deadline);
    if status.is_none() {
        // Already failing; a kill error would replace the output with a less useful message.
        let _ = child.kill();
        let _ = child.wait();
    }
    stdout_reader.join().expect("stdout reader");
    let stderr = stderr_reader.join().expect("stderr reader");
    assert!(
        answered,
        "the serve never answered the tool call within {DEADLINE:?}:\nstdout:\n{}\nstderr:\n{stderr}",
        seen.join("\n")
    );
    assert!(
        status.is_some(),
        "the serve did not end within {DEADLINE:?} of its start once its input closed:\n{stderr}"
    );

    assert!(
        !stderr.contains(&marker),
        "a tool call's arguments reached stderr under RUST_LOG=debug:\n{stderr}"
    );
    assert!(
        !stderr.contains("received request"),
        "rmcp's DEBUG record of a received request reached stderr past the hold:\n{stderr}"
    );
    // Controls: the declared DEBUG reached the install and the hold is live and told, and rmcp's
    // INFO records still pass, so the absences above are the hold's work.
    assert!(
        stderr.contains("rmcp is held at INFO"),
        "the hold was never told, so RUST_LOG=debug never reached the install or the hold is absent:\n{stderr}"
    );
    assert!(
        stderr.contains("Service initialized as server"),
        "rmcp's INFO record is absent, so the hold cuts more than it names or rmcp wrote nothing:\n{stderr}"
    );
}
