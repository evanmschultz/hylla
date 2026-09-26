//! Many `hylla serve` processes opening ONE data dir at once all start and
//! answer: every agent's board call starts its own serve, so a lock refusal at
//! open is a lost call. The first wave creates every database, the second
//! reopens them; both race.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

const SERVES: usize = 16;

fn config(dir: &Path) -> std::path::PathBuf {
    let config = dir.join("hylla.toml");
    let data_dir = dir.join("state");
    std::fs::write(
        &config,
        format!(
            "data_dir = {:?}\n\n[storage]\ndb_path = {:?}\n\n{}\n",
            data_dir.to_str().expect("utf8"),
            data_dir.join("hylla.sqlite3").to_str().expect("utf8"),
            // No call here embeds; the declaration only lets serve start.
            hylla_test_support::embed_content_declaration("http://127.0.0.1:1/v1"),
        ),
    )
    .expect("write config");
    config
}

/// One serve answering one board read, or the reason it did not.
fn board_read(config: &Path, n: usize) -> Result<(), String> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args(["--config", config.to_str().expect("utf8"), "serve"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("spawn: {e}"))?;
    {
        let mut stdin = child.stdin.take().expect("stdin");
        for message in [
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-11-25", "capabilities": {},
                "clientInfo": {"name": format!("concurrent-{n}"), "version": "0.1.0"}}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": {"name": "hylla_board_get", "arguments": {}}}),
        ] {
            // A serve that died at startup closes stdin; its stderr says why.
            if writeln!(stdin, "{message}").is_err() {
                break;
            }
        }
    }
    let output = child.wait_with_output().map_err(|e| format!("wait: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let answer = stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|v| v.get("id") == Some(&json!(2)));
    match answer {
        Some(v)
            if v.get("error").is_none() && v["result"]["structuredContent"]["cards"].is_array() =>
        {
            Ok(())
        }
        Some(v) => Err(format!("serve {n} answered with an error: {v}")),
        None => Err(format!(
            "serve {n} gave no answer (exit {:?}); stderr: {stderr}",
            output.status.code()
        )),
    }
}

fn wave(config: &Path) -> Vec<String> {
    let handles: Vec<_> = (0..SERVES)
        .map(|n| {
            let config = config.to_path_buf();
            std::thread::spawn(move || board_read(&config, n))
        })
        .collect();
    handles
        .into_iter()
        .filter_map(|h| h.join().expect("thread").err())
        .collect()
}

#[test]
fn many_serves_open_one_data_dir_at_once_without_a_lock_failure() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(dir.path().join("state")).expect("data dir");
    let config = config(dir.path());
    for round in ["fresh", "existing"] {
        let failures = wave(&config);
        assert!(
            failures.is_empty(),
            "{round} data dir: {} of {SERVES} serves failed:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }
}
