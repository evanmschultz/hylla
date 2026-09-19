//! A fresh install served through the real `hylla serve` binary holds the shipped default
//! workflow, answers it over stdio, and never reverts a user's edit to it on restart.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use hylla_settings::SettingsDb;
use hylla_workflow::{WorkflowDefinition, validate};
use serde_json::{Value, json};

const SHIPPED_ID: &str = "plan-build-review";

fn write_config(root: &Path) -> std::path::PathBuf {
    let config_path = root.join("hylla.toml");
    std::fs::write(
        &config_path,
        format!(
            "data_dir = {:?}\n\n[storage]\ndb_path = \":memory:\"\n\n{}",
            root.join("state").to_str().expect("utf8 tempdir"),
            hylla_test_support::embed_content_declaration("http://127.0.0.1:1/v1"),
        ),
    )
    .expect("write config");
    config_path
}

/// Serves once, issues one `hylla_admin_workflow_get`, and returns the id=2 response.
fn serve_get(config_path: &Path, id: &str) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args(["--config", config_path.to_str().unwrap(), "serve"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hylla serve");
    {
        let mut stdin = child.stdin.take().expect("child stdin");
        let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": {"name": "shipped-workflows-test", "version": "0.1.0"},
        }});
        writeln!(stdin, "{init}").expect("write initialize");
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
        )
        .expect("write initialized");
        let call = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
            "name": "hylla_admin_workflow_get", "arguments": {"id": id},
        }});
        writeln!(stdin, "{call}").expect("write tools/call");
        stdin.flush().expect("flush stdin");
    }
    let output = child.wait_with_output().expect("wait for hylla serve");
    let stdout = String::from_utf8(output.stdout).expect("utf8 stdout");
    let stderr = String::from_utf8(output.stderr).expect("utf8 stderr");
    stdout
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v.get("id") == Some(&json!(2)))
        .unwrap_or_else(|| panic!("no id=2 response; stdout={stdout:?} stderr={stderr:?}"))
}

fn structured(response: &Value) -> &Value {
    assert!(
        response.get("error").is_none(),
        "hylla_admin_workflow_get refused: {response}"
    );
    response
        .pointer("/result/structuredContent")
        .unwrap_or_else(|| panic!("no structuredContent: {response}"))
}

#[test]
fn fresh_serve_answers_the_shipped_default_and_it_validates() {
    let root = tempfile::tempdir().expect("tempdir");
    let config_path = write_config(root.path());

    let response = serve_get(&config_path, SHIPPED_ID);
    let got = structured(&response);
    assert_eq!(got["id"], json!(SHIPPED_ID));
    let def: WorkflowDefinition =
        serde_json::from_value(got["definition"].clone()).expect("a WorkflowDefinition body");
    assert_eq!(def.id, SHIPPED_ID);
    validate(&def).expect("the served default validates");

    let absent = serve_get(&config_path, "never-declared");
    assert_eq!(
        absent.pointer("/error/data/hylla_error"),
        Some(&json!("workflow-not-found")),
        "{absent}"
    );
}

#[tokio::test]
async fn an_edited_default_survives_a_restart() {
    let root = tempfile::tempdir().expect("tempdir");
    let config_path = write_config(root.path());
    structured(&serve_get(&config_path, SHIPPED_ID));

    let settings_path = root.path().join("state").join("settings.db");
    let db = SettingsDb::open(settings_path.to_str().expect("utf8"))
        .await
        .expect("open the served settings.db");
    let listed = db.workflow_list(None).await.expect("list");
    assert!(
        listed.items.iter().any(|w| w.id == SHIPPED_ID),
        "fresh serve did not seed {SHIPPED_ID}"
    );
    let mut row = db
        .workflow_get(SHIPPED_ID)
        .await
        .expect("read")
        .expect("seeded row");
    row.definition["name"] = json!("my edited process");
    db.workflow_upsert(
        SHIPPED_ID,
        "my edited process",
        row.schema_version,
        &row.definition,
    )
    .await
    .expect("edit");
    drop(db);

    let again = serve_get(&config_path, SHIPPED_ID);
    let got = structured(&again);
    assert_eq!(got["name"], json!("my edited process"));
    assert_eq!(got["definition"]["name"], json!("my edited process"));
}
