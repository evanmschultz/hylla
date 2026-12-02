//! A fresh install served through the real `hylla serve` binary holds the shipped default
//! workflow, answers it over stdio, and never reverts a user's edit to it on restart.

use std::io::Write;
use std::path::Path;
use std::process::Stdio;

use hylla_settings::SettingsDb;
use hylla_workflow::{WorkflowDefinition, validate};
use serde_json::{Value, json};

const SHIPPED_ID: &str = "plan-build-review";

use crate::settings_rows;

/// Declares what serve needs under `root/state` and returns that data root.
fn write_config(root: &Path) -> std::path::PathBuf {
    let data_dir = root.join("state");
    settings_rows::declare_serve(
        &data_dir,
        ":memory:",
        settings_rows::UNREACHABLE_EMBED_BASE_URL,
    );
    data_dir
}

/// Serves once, issues one `hylla_admin_workflow_get`, and returns the id=2 response.
fn serve_get(data_dir: &Path, id: &str) -> Value {
    serve_session(data_dir, id).0
}

/// [`serve_get`], also returning the process's whole stdout and stderr.
fn serve_session(data_dir: &Path, id: &str) -> (Value, String, String) {
    let mut child = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"))
        .env("HYLLA_DATA_DIR", data_dir)
        .arg("serve")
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
    let response = stdout
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v.get("id") == Some(&json!(2)))
        .unwrap_or_else(|| panic!("no id=2 response; stdout={stdout:?} stderr={stderr:?}"));
    (response, stdout, stderr)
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

/// A data dir opened only by `hylla serve` holds the shipped harness profiles and agent routes, as
/// one the CLI run, the devserver or the desktop app opened does: without them every shipped
/// workflow run over MCP is refused for want of a route. Graded against an empty db seeded the
/// shipped way, so the test names no route itself and moves when the shipped set does.
#[tokio::test]
async fn a_fresh_serve_seeds_the_shipped_harness_profiles_and_agent_routes() {
    let root = tempfile::tempdir().expect("tempdir");
    let config_path = write_config(root.path());
    structured(&serve_get(&config_path, SHIPPED_ID));

    let shipped = SettingsDb::open_in_memory()
        .await
        .expect("open a reference db");
    let report = shipped
        .seed_default_agent_routes()
        .await
        .expect("seed the reference db");
    assert!(
        !report.inserted.is_empty(),
        "control: the shipped seed writes nothing, so this test grades nothing"
    );
    let routes = |db: SettingsDb| async move {
        db.routes_list(None)
            .await
            .expect("list routes")
            .items
            .into_iter()
            .map(|r| r.agent_type)
            .collect::<Vec<_>>()
    };
    let profiles = |db: SettingsDb| async move {
        db.harness_list(None)
            .await
            .expect("list harness profiles")
            .items
            .into_iter()
            .map(|p| p.name)
            .collect::<Vec<_>>()
    };

    let settings_path = root.path().join("state").join("settings.db");
    let served = SettingsDb::open(settings_path.to_str().expect("utf8"))
        .await
        .expect("open the served settings.db");
    assert_eq!(
        routes(served.clone()).await,
        routes(shipped.clone()).await,
        "a fresh serve does not hold the shipped agent routes"
    );
    assert_eq!(
        profiles(served).await,
        profiles(shipped).await,
        "a fresh serve does not hold the shipped harness profiles"
    );
}

/// A shipped harness profile the user edited is kept on restart and named on stderr with the line
/// every host prints, while stdout, the MCP channel, carries only JSON-RPC.
#[tokio::test]
async fn an_edited_shipped_profile_is_named_on_stderr_and_never_on_stdout() {
    let root = tempfile::tempdir().expect("tempdir");
    let config_path = write_config(root.path());
    structured(&serve_get(&config_path, SHIPPED_ID));

    let settings_path = root.path().join("state").join("settings.db");
    let db = SettingsDb::open(settings_path.to_str().expect("utf8"))
        .await
        .expect("open the served settings.db");
    let mut edited = db
        .harness_list(None)
        .await
        .expect("list harness profiles")
        .items
        .into_iter()
        .next()
        .expect("a fresh serve seeded a harness profile");
    edited.timeout_ms += 1;
    db.harness_upsert(&edited).await.expect("edit the profile");
    drop(db);

    // The id the seed reports for this edit, read from a reference db edited the same way.
    let reference = SettingsDb::open_in_memory()
        .await
        .expect("open a reference db");
    reference
        .seed_default_agent_routes()
        .await
        .expect("seed the reference db");
    reference
        .harness_upsert(&edited)
        .await
        .expect("edit the reference");
    let kept = reference
        .seed_default_agent_routes()
        .await
        .expect("re-seed the reference")
        .edited_kept;
    assert_eq!(
        kept.len(),
        1,
        "control: the reference names one kept edit: {kept:?}"
    );
    let warning = hylla_settings::kept_edit_warning(&kept[0]);

    let (response, stdout, stderr) = serve_session(&config_path, SHIPPED_ID);
    structured(&response);
    assert!(
        stderr.contains(&warning),
        "stderr does not name the kept edit {warning:?}: {stderr}"
    );
    for line in stdout.lines() {
        serde_json::from_str::<Value>(line)
            .unwrap_or_else(|e| panic!("stdout carries a non-JSON-RPC line ({e}): {line:?}"));
    }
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
