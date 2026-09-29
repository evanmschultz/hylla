//! Integration test: spawns the real `hylla` binary running a BOUND `serve`,
//! drives one authorised `hylla_search` and one orch-only tool the bound spawn
//! may not call, then reads `audit.db` and asserts BOTH calls left a terminal
//! `tool_calls` row at the server boundary — the refused one included, because
//! an audit that records only what succeeded cannot show what an agent tried.
//!
//! The live `call_tool` path is unreachable from a Rust unit test (rmcp's
//! `RequestContext` constructor is crate-private), so the binary round trip is
//! the only observation of the chokepoint.

use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

/// The client name the server records as the run's `agent_id`; the test finds
/// its run by it.
const CLIENT_NAME: &str = "call-audit-test";
const ARTIFACT: &str = "hylla-fixture/call-audit";
const BRANCH: &str = "main";
const PIN: &str = "snapshot:1";

fn response_for(stdout: &str, id: i64) -> Value {
    stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|value| value.get("id") == Some(&json!(id)))
        .unwrap_or_else(|| panic!("no id={id} response on stdout; stdout={stdout:?}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn every_served_tool_call_is_recorded_including_refusals() {
    let config_dir = tempfile::tempdir().expect("tempdir");
    let config_path = config_dir.path().join("hylla.toml");
    let data_dir = config_dir.path().join("state");
    std::fs::write(
        &config_path,
        format!(
            "data_dir = {:?}\n\n[storage]\ndb_path = \":memory:\"\n\n{}",
            data_dir.to_str().expect("utf8 tempdir"),
            // Keyword search never dials the embedding route.
            hylla_test_support::embed_content_declaration("http://127.0.0.1:1/v1"),
        ),
    )
    .expect("write config");

    let mut child = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args([
            "--config",
            config_path.to_str().unwrap(),
            "serve",
            "--artifact-id",
            ARTIFACT,
            "--branch",
            BRANCH,
            "--version-pin",
            PIN,
        ])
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
                "clientInfo": {"name": CLIENT_NAME, "version": "0.1.0"},
            },
        });
        writeln!(stdin, "{init_request}").expect("write initialize");
        let initialized = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        writeln!(stdin, "{initialized}").expect("write initialized");
        let search = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "hylla_search",
                "arguments": {
                    "query": "anything",
                    "artifact_id": ARTIFACT,
                    "branch": BRANCH,
                    "version_pin": PIN,
                    "reinforce": false,
                },
            },
        });
        writeln!(stdin, "{search}").expect("write search call");
        // Orch-only: a bound spawn is structurally refused.
        let refused = json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {"name": "hylla_settings_model_list", "arguments": {}},
        });
        writeln!(stdin, "{refused}").expect("write refused call");
        stdin.flush().expect("flush stdin");
    }

    let output = child
        .wait_with_output()
        .expect("wait for hylla serve to exit on stdin EOF");
    let stdout = String::from_utf8(output.stdout).expect("stdout utf8");
    let stderr = String::from_utf8(output.stderr).expect("stderr utf8");

    let search_response = response_for(&stdout, 2);
    assert!(
        search_response.get("error").is_none(),
        "hylla_search must succeed: {search_response} stderr={stderr}"
    );
    let search_result = search_response
        .get("result")
        .unwrap_or_else(|| panic!("search response missing result: {search_response}"));
    assert_ne!(
        search_result.get("isError"),
        Some(&json!(true)),
        "hylla_search returned a tool-level error: {search_result}"
    );
    let refused_response = response_for(&stdout, 3);
    assert!(
        refused_response.get("error").is_some(),
        "orch-only tool must be refused on a bound spawn: {refused_response}"
    );

    let audit = hylla_audit::AuditDb::open(
        camino::Utf8PathBuf::from_path_buf(data_dir.join("audit.db")).expect("utf8 audit path"),
    )
    .await
    .expect("open audit.db");
    let runs = audit
        .runs_by_agent(CLIENT_NAME, None)
        .await
        .expect("runs by agent");
    assert_eq!(
        runs.items.len(),
        1,
        "exactly one live run for this session: {:?} stderr={stderr}",
        runs.items
    );
    // The session ended on EOF, so its run is closed as exited, never left running.
    let run = &runs.items[0];
    assert!(
        output.status.success(),
        "serve exits cleanly on EOF: stderr={stderr}"
    );
    assert_eq!(run.outcome, "exited", "{run:?} stderr={stderr}");
    assert!(run.ended_ms.is_some(), "{run:?}");
    let calls = audit
        .tool_call_lifecycles(&runs.items[0].run_id, None)
        .await
        .expect("tool calls");
    let row = |name: &str| {
        calls
            .items
            .iter()
            .find(|c| c.record.tool_name == name)
            .unwrap_or_else(|| panic!("no audit row for {name}: {:?}", calls.items))
    };
    let search_row = row("hylla_search");
    assert_eq!(
        search_row.lifecycle,
        hylla_audit::ToolCallLifecycle::Finished
    );
    assert!(!search_row.record.is_error, "{:?}", search_row.record);
    assert!(
        search_row
            .record
            .args_json
            .contains("\"query\":\"anything\""),
        "arguments recorded verbatim: {}",
        search_row.record.args_json
    );
    let refused_row = row("hylla_settings_model_list");
    assert_eq!(
        refused_row.lifecycle,
        hylla_audit::ToolCallLifecycle::Finished
    );
    assert!(refused_row.record.is_error, "{:?}", refused_row.record);
}

/// A pinned serve keys its run to the pinned agent, so whoever kills it can close what it could
/// not: SIGKILLed after a call, the run reads running under that agent until the killer's close.
#[tokio::test(flavor = "multi_thread")]
async fn a_killed_pinned_serve_is_closed_by_whoever_killed_it() {
    use std::io::BufRead;

    const AGENT: &str = "spawn-agent-7";
    let config_dir = tempfile::tempdir().expect("tempdir");
    let config_path = config_dir.path().join("hylla.toml");
    let data_dir = config_dir.path().join("state");
    std::fs::write(
        &config_path,
        format!(
            "data_dir = {:?}\n\n[storage]\ndb_path = \":memory:\"\n\n{}",
            data_dir.to_str().expect("utf8 tempdir"),
            hylla_test_support::embed_content_declaration("http://127.0.0.1:1/v1"),
        ),
    )
    .expect("write config");
    let mut child = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args(["--config", config_path.to_str().expect("utf8"), "serve"])
        .args(["--artifact-id", ARTIFACT, "--branch", BRANCH])
        .args([
            "--version-pin",
            PIN,
            "--card-id",
            "card-k",
            "--agent-id",
            AGENT,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn hylla serve");
    let mut stdin = child.stdin.take().expect("stdin");
    for message in [
        json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": CLIENT_NAME, "version": "0.1.0"},
            },
        }),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {"name": "hylla_search", "arguments": {
                "query": "anything", "artifact_id": ARTIFACT, "branch": BRANCH,
                "version_pin": PIN, "reinforce": false,
            }},
        }),
    ] {
        writeln!(stdin, "{message}").expect("write");
    }
    stdin.flush().expect("flush");
    let stdout = std::io::BufReader::new(child.stdout.take().expect("stdout"));
    let answered = stdout
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_str::<Value>(&line).ok())
        .any(|message| message["id"] == json!(2));
    assert!(answered, "the call was never answered");
    child.kill().expect("SIGKILL the serve");
    child.wait().expect("reap");
    drop(stdin);

    let audit = hylla_audit::AuditDb::open(
        camino::Utf8PathBuf::from_path_buf(data_dir.join("audit.db")).expect("utf8 audit path"),
    )
    .await
    .expect("open audit.db");
    assert!(
        audit
            .runs_by_agent(CLIENT_NAME, None)
            .await
            .expect("runs")
            .items
            .is_empty(),
        "a pinned serve's run is not keyed to the client"
    );
    let runs = audit.runs_by_agent(AGENT, None).await.expect("runs");
    assert_eq!(runs.items.len(), 1, "{:?}", runs.items);
    assert_eq!(runs.items[0].outcome, "running", "{:?}", runs.items[0]);

    let finish = hylla_audit::LiveRunFinish {
        ended_ms: runs.items[0].started_ms,
        outcome: "killed".to_owned(),
        usage_json: "{}".to_owned(),
        transcript_xxh64: "ef46db3751d8e999".to_owned(),
    };
    let closed = audit
        .close_abandoned_live_runs(AGENT, &finish)
        .await
        .expect("close");
    assert_eq!(closed, [runs.items[0].run_id.clone()]);
    let run = audit
        .run(&runs.items[0].run_id)
        .await
        .expect("read")
        .expect("row");
    assert_eq!(run.outcome, "killed");
}

/// The coverage run's profile path, for a server this test starts with a cleared environment.
/// An instrumented binary with none writes its profile into its working dir, where the coverage
/// report never reads it.
fn coverage_env() -> Vec<(String, String)> {
    std::env::var("LLVM_PROFILE_FILE")
        .map(|path| vec![("LLVM_PROFILE_FILE".to_owned(), path)])
        .unwrap_or_default()
}

/// A run's drive talks to its server through a session and then drops it. The server's audit run
/// must end closed — the drop gives it EOF and time to close, and a kill that landed first would
/// leave the row reading as running forever.
#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_drive_session_leaves_its_server_run_closed() {
    let config_dir = tempfile::tempdir().expect("tempdir");
    let config_path = config_dir.path().join("hylla.toml");
    let data_dir = config_dir.path().join("state");
    std::fs::write(
        &config_path,
        format!(
            "data_dir = {:?}\n\n[storage]\ndb_path = \":memory:\"\n\n{}",
            data_dir.to_str().expect("utf8 tempdir"),
            hylla_test_support::embed_content_declaration("http://127.0.0.1:1/v1"),
        ),
    )
    .expect("write config");
    let upstream = hylla_runtime::upstream::UpstreamCommand {
        command: env!("CARGO_BIN_EXE_hylla").to_owned(),
        args: vec![
            "--config".to_owned(),
            config_path.to_str().expect("utf8").to_owned(),
            "serve".to_owned(),
            "--artifact-id".to_owned(),
            ARTIFACT.to_owned(),
            "--branch".to_owned(),
            BRANCH.to_owned(),
            "--version-pin".to_owned(),
            PIN.to_owned(),
        ],
        env: coverage_env(),
    };
    let cwd = config_dir.path().to_path_buf();
    tokio::task::spawn_blocking(move || {
        let mut session = hylla_runtime::upstream::UpstreamSession::open(
            &upstream,
            &cwd,
            std::time::Duration::from_secs(60),
        )
        .expect("the real serve answers the handshake");
        session
            .call_tool(
                "hylla_search",
                json!({
                    "query": "anything",
                    "artifact_id": ARTIFACT,
                    "branch": BRANCH,
                    "version_pin": PIN,
                    "reinforce": false,
                }),
            )
            .expect("a served call");
        drop(session);
    })
    .await
    .expect("the session thread");

    let audit = hylla_audit::AuditDb::open(
        camino::Utf8PathBuf::from_path_buf(data_dir.join("audit.db")).expect("utf8 audit path"),
    )
    .await
    .expect("open audit.db");
    let runs = audit
        .runs_by_agent("hylla-runtime-driver", None)
        .await
        .expect("runs by agent");
    assert_eq!(runs.items.len(), 1, "{:?}", runs.items);
    assert_eq!(runs.items[0].outcome, "exited", "{:?}", runs.items[0]);
    assert!(runs.items[0].ended_ms.is_some(), "{:?}", runs.items[0]);
}
