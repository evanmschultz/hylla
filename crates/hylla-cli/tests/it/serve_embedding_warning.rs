use std::io::Write;
use std::process::Stdio;

use hylla_test_support::rows::{EmbeddingRow, NodeRow, ScopeKey, Window};
use serde_json::{Value, json};

use crate::settings_rows;

#[tokio::test]
async fn a_corrupt_work_vector_is_reported_once_on_real_serve_stderr() {
    const ARTIFACT: &str = "github.com/hylla-io/serve-stderr-vector";
    const NODE: &str = "github.com/hylla-io/serve-stderr-vector@main/broken";
    let dir = tempfile::tempdir().expect("fixture");
    let data = dir.path().join("state");
    settings_rows::declare_serve(&data, ":memory:", settings_rows::UNREACHABLE_EMBED_BASE_URL);
    let path = data.join("work.db");
    let store = hylla_storage_sqlite::SqliteStorage::open_local_as(
        &path,
        hylla_storage_sqlite::StoreRole::Work,
    )
    .await
    .expect("store");
    store
        .configure_embedding_dim(std::num::NonZeroU32::new(8).expect("dim"))
        .expect("configure");
    store.ensure_schema().await.expect("schema");
    drop(store);
    {
        let conn = rusqlite::Connection::open(&path).expect("fixture connection");
        let start = hylla_model::Snapshot::committed(1)
            .expect("snapshot")
            .value();
        let scope = ScopeKey::artifact(ARTIFACT, "main");
        NodeRow::new(scope, NODE, Window::open(start))
            .kind("fn")
            .name("broken")
            .insert(&conn)
            .expect("node");
        conn.execute("UPDATE nodes SET snapshot_end=-1 WHERE node_id=?1", [NODE])
            .expect("corrupt fixture window");
        EmbeddingRow::new(scope, NODE, "content", vec![0u8; 32], Window::open(start))
            .insert(&conn)
            .expect("vector");
    }
    let mut child = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"))
        .env("HYLLA_DATA_DIR", &data)
        .env("RUST_LOG", "error")
        .arg("serve")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("serve");
    {
        let mut stdin = child.stdin.take().expect("stdin");
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc":"2.0","id":1,"method":"initialize",
            "params":{"protocolVersion":"2025-11-25","capabilities":{},
            "clientInfo":{"name":"warning-stderr-test","version":"0.1.0"}}})
        )
        .expect("initialize");
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc":"2.0","method":"notifications/initialized"})
        )
        .expect("initialized");
        stdin.flush().expect("flush");
    }
    let output = child.wait_with_output().expect("serve EOF");
    let stdout = String::from_utf8(output.stdout).expect("stdout");
    let stderr = String::from_utf8(output.stderr).expect("stderr");
    let initialized = stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|value| value.get("id") == Some(&json!(1)))
        .unwrap_or_else(|| panic!("initialize response missing: stdout={stdout} stderr={stderr}"));
    assert!(
        initialized.get("result").is_some(),
        "{initialized}: {stderr}"
    );
    let lines: Vec<_> = stderr.lines().filter(|line| line.contains(NODE)).collect();
    assert_eq!(lines.len(), 1, "one actual stderr copy: {stderr}");
    assert!(
        lines[0].contains("ERROR") && lines[0].contains("corrupt close -1"),
        "{stderr}"
    );
    assert!(
        !stdout.contains(NODE),
        "diagnostics must not enter MCP stdout: {stdout}"
    );
}
