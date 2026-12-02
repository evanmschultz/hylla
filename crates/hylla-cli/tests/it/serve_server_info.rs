//! Integration test: the real `hylla serve` binary names itself `hylla` in its
//! MCP `initialize` response. Clients show `serverInfo` to the user and key
//! per-server config on it, so a wrong name mislabels every Hylla connection.

use std::io::Write;
use std::process::Stdio;

use serde_json::{Value, json};

use crate::settings_rows;

#[test]
fn initialize_advertises_hylla_name_and_version() {
    let config_dir = tempfile::tempdir().expect("tempdir");
    let data_dir = config_dir.path().join("state");
    // Serve resolves the declaration; nothing here ingests, so the route is
    // never dialled.
    settings_rows::declare_serve(
        &data_dir,
        ":memory:",
        settings_rows::UNREACHABLE_EMBED_BASE_URL,
    );

    let mut child = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"))
        .env("HYLLA_DATA_DIR", &data_dir)
        .arg("serve")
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
                "clientInfo": {"name": "server-info-test", "version": "0.1.0"},
            },
        });
        writeln!(stdin, "{init_request}").expect("write initialize request");
        let initialized = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        writeln!(stdin, "{initialized}").expect("write initialized notification");
        stdin.flush().expect("flush stdin");
    }

    let output = child
        .wait_with_output()
        .expect("wait for hylla serve to exit on stdin EOF");
    let stdout = String::from_utf8(output.stdout).expect("stdout is valid utf8");
    let stderr = String::from_utf8_lossy(&output.stderr);

    let response = stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|value| value.get("id") == Some(&json!(1)))
        .unwrap_or_else(|| {
            panic!("no initialize response on stdout; stdout={stdout:?} stderr={stderr}")
        });
    let server_info = response
        .pointer("/result/serverInfo")
        .unwrap_or_else(|| panic!("initialize result missing serverInfo: {response}"));

    assert_eq!(
        server_info.get("name"),
        Some(&json!("hylla")),
        "server must advertise itself as hylla: {server_info}"
    );
    assert_eq!(
        server_info.get("version"),
        Some(&json!(env!("CARGO_PKG_VERSION"))),
        "server must advertise the workspace version: {server_info}"
    );
}
