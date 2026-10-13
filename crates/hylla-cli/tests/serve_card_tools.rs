//! Integration test: the real `hylla` binary serving a CARD-PINNED surface
//! writes comments and questions into `work.db` as the pinned agent, refuses a
//! write aimed at any other card by name, and records every call in `audit.db`.
//!
//! The binary round trip is the only observation: the pin arrives through the
//! serve argv exactly as a lagom-spawned upstream receives it, and rmcp's
//! `RequestContext` cannot be built from a unit test.

use std::io::Write;
use std::process::{Command, Stdio};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_work::{Author, NewWorkNode, WorkEdgeKind, WorkGraph, WorkNodeKind};
use serde_json::{Value, json};

const CLIENT_NAME: &str = "card-tools-test";
const CARD: &str = "w7-card";
const OTHER_CARD: &str = "w7-other-card";
const AGENT: &str = "builder-w7";

fn response_for(stdout: &str, id: i64) -> Value {
    stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|value| value.get("id") == Some(&json!(id)))
        .unwrap_or_else(|| panic!("no id={id} response on stdout; stdout={stdout:?}"))
}

fn work_cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped definition"));
    cascade
}

fn call(id: i64, name: &str, arguments: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": {"name": name, "arguments": arguments},
    })
}

/// The created node's key, read off a successful card-tool response.
fn created_key(response: &Value, stderr: &str) -> String {
    assert!(
        response.get("error").is_none(),
        "card write must succeed: {response} stderr={stderr}"
    );
    response["result"]["structuredContent"]["key"]
        .as_str()
        .unwrap_or_else(|| panic!("no key in structuredContent: {response}"))
        .to_owned()
}

/// Serves `initialize` then one `hylla_settings_model_list` call over stdio,
/// with `pin` appended to the serve argv, and returns that call's response.
fn orch_only_list_response(pin: &[&str]) -> Value {
    let config_dir = tempfile::tempdir().expect("tempdir");
    let config_path = config_dir.path().join("hylla.toml");
    let data_dir = config_dir.path().join("state");
    std::fs::create_dir_all(&data_dir).expect("data dir");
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
        .args(["--config", config_path.to_str().unwrap(), "serve"])
        .args(pin)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hylla serve");
    {
        let mut stdin = child.stdin.take().expect("child stdin");
        let init = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": CLIENT_NAME, "version": "0.1.0"},
            },
        });
        writeln!(stdin, "{init}").expect("write initialize");
        let initialized = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        writeln!(stdin, "{initialized}").expect("write initialized");
        writeln!(stdin, "{}", call(2, "hylla_settings_model_list", json!({})))
            .expect("write the orch-only call");
        stdin.flush().expect("flush stdin");
    }
    let output = child
        .wait_with_output()
        .expect("wait for hylla serve to exit on stdin EOF");
    let stdout = String::from_utf8(output.stdout).expect("stdout utf8");
    response_for(&stdout, 2)
}

/// A card-pinned serve refuses an orchestrator-only (Sm) tool by name even with
/// no authority tuple bound, while the same call on an unpinned serve is
/// answered — so the refusal is the pin's, not the tool's.
#[test]
fn a_card_pinned_serve_refuses_orchestrator_only_tools_an_unpinned_serve_answers() {
    let pinned = orch_only_list_response(&["--card-id", CARD, "--agent-id", AGENT]);
    let refusal = pinned
        .get("error")
        .unwrap_or_else(|| panic!("a card-pinned serve must refuse an Sm tool: {pinned}"));
    assert_eq!(
        refusal["data"]["hylla_error"], "settings-admin-forbidden",
        "{refusal}"
    );
    assert!(
        refusal["message"]
            .as_str()
            .is_some_and(|m| m.contains("hylla_settings_model_list") && m.contains(CARD)),
        "the refusal must name the tool and the pinned card: {refusal}"
    );

    let unpinned = orch_only_list_response(&[]);
    assert!(
        unpinned.get("error").is_none(),
        "an unpinned serve answers the Sm tool: {unpinned}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn pinned_card_tools_write_work_db_as_the_pinned_agent_and_refuse_other_cards() {
    let config_dir = tempfile::tempdir().expect("tempdir");
    let config_path = config_dir.path().join("hylla.toml");
    let data_dir = config_dir.path().join("state");
    std::fs::create_dir_all(&data_dir).expect("data dir");
    std::fs::write(
        &config_path,
        format!(
            "data_dir = {:?}\n\n[storage]\ndb_path = \":memory:\"\n\n{}",
            data_dir.to_str().expect("utf8 tempdir"),
            // A declared embedding route, so serve starts with nothing off; no call here embeds.
            hylla_test_support::embed_content_declaration("http://127.0.0.1:1/v1"),
        ),
    )
    .expect("write config");
    let work_db = Utf8PathBuf::from_path_buf(data_dir.join("work.db")).expect("utf8 work db");
    let cascade = work_cascade();

    let card_id = {
        let work = WorkGraph::open_at(&work_db, &cascade)
            .await
            .expect("open work graph");
        for key in [CARD, OTHER_CARD] {
            work.create(
                NewWorkNode {
                    kind: WorkNodeKind::Card,
                    key: key.to_owned(),
                    author: Author::new("orchestrator").expect("author"),
                    body: format!("card {key}"),
                    to: Vec::new(),
                },
                &[],
            )
            .await
            .expect("create card");
        }
        work.id_for(WorkNodeKind::Card, CARD).expect("card id")
    };

    let mut child = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args([
            "--config",
            config_path.to_str().unwrap(),
            "serve",
            "--card-id",
            CARD,
            "--agent-id",
            AGENT,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hylla serve");

    {
        let mut stdin = child.stdin.take().expect("child stdin");
        let init = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": CLIENT_NAME, "version": "0.1.0"},
            },
        });
        writeln!(stdin, "{init}").expect("write initialize");
        let initialized = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        writeln!(stdin, "{initialized}").expect("write initialized");
        let pinned = |body: &str| json!({"card_id": CARD, "agent_id": AGENT, "body": body});
        writeln!(
            stdin,
            "{}",
            call(2, "hylla_card_comment", pinned("tests are red first"))
        )
        .expect("write comment");
        writeln!(
            stdin,
            "{}",
            call(3, "hylla_card_ask", pinned("which lane owns serve?"))
        )
        .expect("write ask");
        writeln!(
            stdin,
            "{}",
            call(
                4,
                "hylla_card_comment",
                json!({"card_id": OTHER_CARD, "agent_id": AGENT, "body": "stray"}),
            )
        )
        .expect("write refused comment");
        stdin.flush().expect("flush stdin");
    }

    let output = child
        .wait_with_output()
        .expect("wait for hylla serve to exit on stdin EOF");
    let stdout = String::from_utf8(output.stdout).expect("stdout utf8");
    let stderr = String::from_utf8(output.stderr).expect("stderr utf8");

    let comment_key = created_key(&response_for(&stdout, 2), &stderr);
    let question_key = created_key(&response_for(&stdout, 3), &stderr);
    let refused = response_for(&stdout, 4);
    let refusal = refused
        .get("error")
        .unwrap_or_else(|| panic!("a comment on an unpinned card must be refused: {refused}"));
    assert!(
        refusal.to_string().contains(OTHER_CARD),
        "the refusal must name the card it refused: {refusal}"
    );

    let work = WorkGraph::open_at(&work_db, &cascade)
        .await
        .expect("reopen work graph");
    let comment_id = work
        .id_for(WorkNodeKind::Comment, &comment_key)
        .expect("comment id");
    let comment = work.node(&comment_id).await.expect("read comment back");
    assert_eq!(comment.kind, WorkNodeKind::Comment);
    assert_eq!(comment.author.as_str(), AGENT);
    assert_eq!(comment.body, "tests are red first");
    let edges = work.edges_from(&comment_id).await.expect("comment edges");
    assert_eq!(
        edges
            .iter()
            .filter(|e| e.kind == WorkEdgeKind::On && e.to == card_id)
            .count(),
        1,
        "comment must carry exactly one `on` edge to the pinned card: {edges:?}"
    );

    let question_id = work
        .id_for(WorkNodeKind::Question, &question_key)
        .expect("question id");
    let question = work.node(&question_id).await.expect("read question back");
    assert_eq!(question.kind, WorkNodeKind::Question);
    assert_eq!(question.author.as_str(), AGENT);
    assert!(
        work.edges_from(&question_id)
            .await
            .expect("question edges")
            .iter()
            .any(|e| e.kind == WorkEdgeKind::On && e.to == card_id),
        "question must hang on the pinned card"
    );

    let audit = hylla_audit::AuditDb::open(
        Utf8PathBuf::from_path_buf(data_dir.join("audit.db")).expect("utf8 audit path"),
    )
    .await
    .expect("open audit.db");
    // A pinned serve keys its run to the pinned agent, not the client.
    let runs = audit
        .runs_by_agent(AGENT, None)
        .await
        .expect("runs by agent");
    assert_eq!(runs.items.len(), 1, "one live run: {:?}", runs.items);
    let calls = audit
        .tool_call_lifecycles(&runs.items[0].run_id, None)
        .await
        .expect("tool calls");
    let rows = |name: &str| {
        calls
            .items
            .iter()
            .filter(|c| c.record.tool_name == name)
            .collect::<Vec<_>>()
    };
    let comments = rows("hylla_card_comment");
    assert_eq!(
        comments.len(),
        2,
        "both comment calls audited: {comments:?}"
    );
    assert_eq!(
        comments.iter().filter(|c| c.record.is_error).count(),
        1,
        "exactly the refused comment is an error row: {comments:?}"
    );
    let asks = rows("hylla_card_ask");
    assert_eq!(asks.len(), 1, "ask audited: {:?}", calls.items);
    assert!(!asks[0].record.is_error);
}
