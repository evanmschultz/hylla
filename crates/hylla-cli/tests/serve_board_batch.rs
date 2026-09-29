//! Integration test: through the real binary, the batch board tools check every
//! item before writing any, write in order, give each item its own `audit.db`
//! row and outcome, and hold the single tools' authority: a card-pinned serve
//! writes only onto its own card and reaches no board-state write.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde_json::{Value, json};

mod settings_rows;

const ORCH: &str = "orchestrator";
const CLIENT_NAME: &str = "board-batch-test";

struct Env {
    _dir: tempfile::TempDir,
    data_dir: PathBuf,
}

fn env() -> Env {
    let dir = tempfile::tempdir().expect("tempdir");
    let data_dir = dir.path().join("state");
    std::fs::create_dir_all(&data_dir).expect("data dir");
    settings_rows::declare_embedding(&data_dir);
    Env {
        _dir: dir,
        data_dir,
    }
}

/// One serve session running `calls` in order; returns each response.
fn serve(data_dir: &Path, pin: &[&str], calls: &[(&str, Value)]) -> Vec<Value> {
    let mut child = settings_rows::hylla(data_dir)
        .arg("serve")
        .args(pin)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hylla serve");
    {
        let mut stdin = child.stdin.take().expect("stdin");
        for message in [
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-11-25", "capabilities": {},
                "clientInfo": {"name": CLIENT_NAME, "version": "0.1.0"}}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        ] {
            writeln!(stdin, "{message}").expect("handshake");
        }
        for (i, (name, args)) in calls.iter().enumerate() {
            let call = json!({"jsonrpc": "2.0", "id": i + 2, "method": "tools/call",
                "params": {"name": name, "arguments": args}});
            writeln!(stdin, "{call}").expect("call");
        }
    }
    let output = child.wait_with_output().expect("wait");
    let stdout = String::from_utf8(output.stdout).expect("utf8");
    (0..calls.len())
        .map(|i| {
            stdout
                .lines()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .find(|v| v.get("id") == Some(&json!(i + 2)))
                .unwrap_or_else(|| {
                    panic!(
                        "no answer to call {i}; stderr: {}",
                        String::from_utf8_lossy(&output.stderr)
                    )
                })
        })
        .collect()
}

fn ok(data_dir: &Path, name: &str, args: Value) -> Value {
    let response = serve(data_dir, &[], &[(name, args)]).remove(0);
    assert!(response.get("error").is_none(), "{name}: {response}");
    response["result"]["structuredContent"].clone()
}

fn refused<'a>(response: &'a Value, code: &str) -> &'a Value {
    let error = response
        .get("error")
        .unwrap_or_else(|| panic!("must be refused with {code}: {response}"));
    assert_eq!(error["data"]["hylla_error"], json!(code), "{error}");
    error
}

fn cards(data_dir: &Path) -> Vec<Value> {
    ok(
        data_dir,
        "hylla_board_get",
        json!({"include_archived": true}),
    )["cards"]
        .as_array()
        .expect("cards")
        .clone()
}

fn card<'a>(cards: &'a [Value], key: &str) -> &'a Value {
    cards
        .iter()
        .find(|c| c["card_id"] == json!(key))
        .unwrap_or_else(|| panic!("no card {key}: {cards:?}"))
}

/// Every item lands in order, a later item acting on a card an earlier one
/// created, and each gets its own audit row under its single tool's name.
#[tokio::test(flavor = "multi_thread")]
async fn a_valid_batch_lands_every_item_in_order_with_one_audit_row_each() {
    let env = env();
    let items = json!([
        {"op": "create", "card_key": "a", "column": "backlog", "title": "A", "body": "a"},
        {"op": "create", "card_key": "b", "column": "backlog", "title": "B", "body": "b",
         "parent_card_key": "a"},
        {"op": "move", "card_key": "a", "column": "ready"},
        {"op": "ask", "card_key": "a", "title": "Which one?", "body": "Pick A or B."},
        {"op": "move", "card_key": "b", "column": "waiting_on_human"},
        {"op": "archive", "card_key": "b"},
    ]);
    let out = ok(
        &env.data_dir,
        "hylla_board_batch",
        json!({"author": ORCH, "items": items}),
    );
    let outcomes = out["items"].as_array().expect("items");
    let tools: Vec<&str> = outcomes
        .iter()
        .map(|o| o["tool"].as_str().expect("tool"))
        .collect();
    assert_eq!(
        tools,
        [
            "hylla_card_create",
            "hylla_card_create",
            "hylla_card_move",
            "hylla_question_ask",
            "hylla_card_move",
            "hylla_card_archive",
        ]
    );
    for (i, outcome) in outcomes.iter().enumerate() {
        assert_eq!(outcome["index"], json!(i), "{outcome}");
        assert_eq!(outcome["status"], json!("landed"), "{outcome}");
    }
    assert_eq!(outcomes[2]["result"]["column"], json!("ready"));
    assert_eq!(outcomes[3]["result"]["kind"], json!("work.question"));
    assert_eq!(
        outcomes[4]["result"]["needs_you"]["raised"],
        json!(true),
        "a batch move into needs-you asks too: {}",
        outcomes[4]
    );

    let board = cards(&env.data_dir);
    assert_eq!(card(&board, "a")["column"], json!("ready"));
    assert_eq!(
        card(&board, "a")["questions"][0]["title"],
        json!("Which one?")
    );
    assert_eq!(card(&board, "b")["parent_card_id"], json!("a"));
    assert_eq!(card(&board, "b")["archived"], json!(true));

    let audit = hylla_audit::AuditDb::open(
        camino::Utf8PathBuf::from_path_buf(env.data_dir.join("audit.db")).expect("utf8"),
    )
    .await
    .expect("open audit.db");
    let runs = audit.runs_by_agent(CLIENT_NAME, None).await.expect("runs");
    let mut batch_calls = None;
    for run in &runs.items {
        let calls = audit
            .tool_call_lifecycles(&run.run_id, None)
            .await
            .expect("calls");
        if calls
            .items
            .iter()
            .any(|c| c.record.tool_name == "hylla_board_batch")
        {
            batch_calls = Some(calls);
        }
    }
    let calls = batch_calls.expect("the batch's run");
    let item_rows: Vec<&hylla_audit::LifecycleToolCall> = calls
        .items
        .iter()
        .filter(|c| c.record.args_json.contains("\"batch_index\""))
        .collect();
    assert_eq!(item_rows.len(), 6, "one row per item: {:?}", calls.items);
    for (i, (row, tool)) in item_rows.iter().zip(tools).enumerate() {
        assert_eq!(row.record.tool_name, tool);
        assert_eq!(row.lifecycle, hylla_audit::ToolCallLifecycle::Finished);
        assert!(!row.record.is_error, "{:?}", row.record);
        let args: Value = serde_json::from_str(&row.record.args_json).expect("json");
        assert_eq!(args["batch_index"], json!(i), "{args}");
        assert_eq!(args["batch"], json!("hylla_board_batch"), "{args}");
    }
}

/// One bad item anywhere refuses the whole batch before any write, naming the
/// item and its single tool's code.
#[test]
fn one_invalid_item_refuses_the_batch_and_writes_nothing() {
    let env = env();
    let cases = [
        (
            json!([
                {"op": "create", "card_key": "a", "column": "backlog", "title": "A", "body": "a"},
                {"op": "move", "card_key": "a", "column": "not-a-column"},
            ]),
            1,
            "column-undeclared",
        ),
        (
            json!([
                {"op": "create", "card_key": "a", "column": "backlog", "title": "A", "body": "a"},
                {"op": "create", "card_key": "a", "column": "backlog", "title": "A", "body": "a"},
            ]),
            1,
            "already-exists",
        ),
        (
            json!([
                {"op": "create", "card_key": "a", "column": "backlog", "title": "A", "body": "a"},
                {"op": "ask", "card_key": "missing", "title": "q", "body": "b"},
            ]),
            1,
            "card-not-found",
        ),
        (
            json!([
                {"op": "create", "card_key": "a", "column": "backlog", "title": "A", "body": "a"},
                {"op": "archive", "card_key": "a"},
                {"op": "ask", "card_key": "a", "title": "two\nlines", "body": "b"},
            ]),
            2,
            "title-invalid",
        ),
    ];
    let calls: Vec<(&str, Value)> = cases
        .iter()
        .map(|(items, _, _)| ("hylla_board_batch", json!({"author": ORCH, "items": items})))
        .collect();
    let responses = serve(&env.data_dir, &[], &calls);
    for (response, (_, index, code)) in responses.iter().zip(&cases) {
        let error = refused(response, code);
        assert_eq!(error["data"]["batch_index"], json!(index), "{error}");
        assert!(
            error["message"]
                .as_str()
                .is_some_and(|m| m.contains("nothing was written")),
            "{error}"
        );
    }
    assert_eq!(cards(&env.data_dir), Vec::<Value>::new(), "zero writes");
}

/// A card-pinned serve writes onto its own card through the card batch, is
/// refused another card or author with nothing written, and never reaches the
/// board batch.
#[test]
fn a_pinned_serve_batches_only_onto_its_own_card() {
    let env = env();
    for key in ["mine", "theirs"] {
        ok(
            &env.data_dir,
            "hylla_card_create",
            json!({"card_id": key, "author": ORCH, "column": "backlog", "title": key,
                   "body": "b"}),
        );
    }
    let pin = ["--card-id", "mine", "--agent-id", "builder"];
    let notes = json!([
        {"op": "comment", "body": "started"},
        {"op": "ask", "body": "which branch?"},
        {"op": "outcome", "body": "done"},
    ]);
    let responses = serve(
        &env.data_dir,
        &pin,
        &[
            (
                "hylla_card_batch",
                json!({"card_id": "mine", "agent_id": "builder", "items": notes}),
            ),
            (
                "hylla_card_batch",
                json!({"card_id": "theirs", "agent_id": "builder", "items": notes}),
            ),
            (
                "hylla_card_batch",
                json!({"card_id": "mine", "agent_id": "forger", "items": notes}),
            ),
            (
                "hylla_card_batch",
                json!({"card_id": "mine", "agent_id": "builder",
                       "items": [{"op": "comment", "body": "fine"}, {"op": "outcome", "body": " "}]}),
            ),
            (
                "hylla_board_batch",
                json!({"author": ORCH, "items": [{"op": "archive", "card_key": "mine"}]}),
            ),
        ],
    );
    let landed = &responses[0]["result"]["structuredContent"]["items"];
    assert_eq!(
        landed
            .as_array()
            .expect("items")
            .iter()
            .map(|o| (o["tool"].clone(), o["status"].clone()))
            .collect::<Vec<_>>(),
        [
            (json!("hylla_card_comment"), json!("landed")),
            (json!("hylla_card_ask"), json!("landed")),
            (json!("hylla_card_outcome"), json!("landed")),
        ],
        "{}",
        responses[0]
    );
    refused(&responses[1], "card-outside-pin");
    refused(&responses[2], "agent-outside-pin");
    let blank = refused(&responses[3], "body-empty");
    assert_eq!(blank["data"]["batch_index"], json!(1), "{blank}");
    refused(&responses[4], "board-write-forbidden");

    let board = cards(&env.data_dir);
    let mine = card(&board, "mine");
    assert_eq!(mine["comments"].as_array().expect("comments").len(), 1);
    assert_eq!(mine["questions"].as_array().expect("questions").len(), 1);
    assert_eq!(mine["outcomes"].as_array().expect("outcomes").len(), 1);
    assert_eq!(mine["archived"], json!(false));
    let theirs = card(&board, "theirs");
    assert_eq!(theirs["comments"], json!([]), "{theirs}");
    assert_eq!(theirs["outcomes"], json!([]), "{theirs}");
}
