//! Integration test: through the real binary, the batch board tools check every
//! item before writing any, write in order, give each item its own `audit.db`
//! row and outcome, and hold the single tools' authority: a card-pinned serve
//! writes only onto its own card and reaches no board-state write.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde_json::{Value, json};

use crate::settings_rows;

const ORCH: &str = "orchestrator";
const CLIENT_NAME: &str = "board-batch-test";

struct Env {
    _dir: tempfile::TempDir,
    data_dir: PathBuf,
}

fn env() -> Env {
    let dir = tempfile::tempdir().expect("tempdir");
    // The project serve works in, so a file here is linked where it lies.
    std::fs::create_dir_all(dir.path().join(".git")).expect("a repository");
    let data_dir = dir.path().join("state");
    std::fs::create_dir_all(&data_dir).expect("data dir");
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
        .current_dir(
            data_dir
                .parent()
                .expect("the sandbox holds the data folder"),
        )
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
        json!({"include_archived": true, "include_threads": true}),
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

#[test]
fn a_later_batch_item_links_to_an_earlier_created_card() {
    let env = env();
    let out = ok(
        &env.data_dir,
        "hylla_board_batch",
        json!({"author": ORCH, "items": [
            {"op": "create", "card_key": "target", "column": "backlog", "title": "Target", "body": "target"},
            {"op": "create", "card_key": "source", "column": "backlog", "title": "Source", "body": "source"},
            {"op": "comment", "card_key": "source", "body": "[Target](./ref/target)",
             "links": [{"key": "target", "target": {"kind": "card", "card_id": "target"}}]}
        ]}),
    );
    for item in out["items"].as_array().expect("items") {
        assert_eq!(item["status"], json!("landed"), "{item}");
    }
    let board = cards(&env.data_dir);
    assert_eq!(board.len(), 2);
    let note = &card(&board, "source")["comments"][0];
    assert_eq!(
        note["links"][0]["target"]["card_id"],
        json!("target"),
        "{note}"
    );
}

#[test]
fn batch_links_to_missing_forward_and_current_create_targets_write_nothing() {
    for target in ["missing", "later", "source"] {
        let env = env();
        let response = serve(
            &env.data_dir,
            &[],
            &[("hylla_board_batch", json!({"author": ORCH, "items": [
                {"op": "create", "card_key": "earlier", "column": "backlog", "title": "Earlier", "body": "earlier"},
                {"op": "create", "card_key": "source", "column": "backlog", "title": "Source", "body": "[target](./ref/target)",
                 "links": [{"key": "target", "target": {"kind": "card", "card_id": target}}]},
                {"op": "create", "card_key": "later", "column": "backlog", "title": "Later", "body": "later"}
            ]}))],
        ).remove(0);
        assert_eq!(
            refused(&response, "card-not-found")["data"]["batch_index"],
            json!(1)
        );
        assert!(cards(&env.data_dir).is_empty(), "target {target}");
    }
}

#[test]
fn every_link_bearing_batch_item_resolves_an_earlier_create() {
    let env = env();
    let link = json!([{"key": "target", "target": {"kind": "card", "card_id": "target"}}]);
    let out = ok(
        &env.data_dir,
        "hylla_board_batch",
        json!({"author": ORCH, "items": [
            {"op": "create", "card_key": "target", "column": "backlog", "title": "Target", "body": "target"},
            {"op": "create", "card_key": "source", "column": "backlog", "title": "Source", "body": "source", "links": link},
            {"op": "ask", "card_key": "source", "title": "Question", "body": "question", "links": link},
            {"op": "comment", "card_key": "source", "body": "comment", "links": link},
            {"op": "outcome", "card_key": "source", "body": "outcome", "links": link}
        ]}),
    );
    assert_eq!(out["items"].as_array().expect("items").len(), 5);
    for item in out["items"].as_array().expect("items") {
        assert_eq!(item["status"], json!("landed"), "{item}");
    }
    let board = cards(&env.data_dir);
    let source = card(&board, "source");
    for item in [
        source,
        &source["questions"][0],
        &source["comments"][0],
        &source["outcomes"][0],
    ] {
        assert_eq!(
            item["links"][0]["target"]["card_id"],
            json!("target"),
            "{item}"
        );
    }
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
        hylla_test_support::shipped_lock_policy(),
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

// An independent SHA-1 implementation checks only bytes supplied on stdin.
// No audit hashing code or host files participate in this oracle.
fn sha1(bytes: &[u8]) -> String {
    let mut child = settings_rows::fixture_command("shasum")
        .args(["-a", "1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("system shasum must be available");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(bytes)
        .expect("hash owned bytes");
    let output = child.wait_with_output().expect("wait for shasum");
    assert!(
        output.status.success(),
        "shasum failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("shasum utf8");
    let digest = stdout.split_whitespace().next().expect("digest");
    assert_eq!(digest.len(), 40, "{stdout}");
    assert!(digest.bytes().all(|b| b.is_ascii_hexdigit()), "{stdout}");
    digest.to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn batch_move_replies_report_the_actor_and_actual_change() {
    assert_eq!(sha1(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
    for (writer, mover) in [(ORCH, "planner"), ("planner", ORCH)] {
        let env = env();
        for key in ["target", "peer"] {
            ok(
                &env.data_dir,
                "hylla_card_create",
                json!({"card_id": key, "author": writer,
                "column": "backlog", "title": key, "body": "b"}),
            );
        }
        let out = ok(
            &env.data_dir,
            "hylla_board_batch",
            json!({"author": mover, "items": [
                {"op": "move", "card_key": "target", "column": "backlog", "position": 0},
                {"op": "move", "card_key": "target", "column": "backlog", "position": 0},
                {"op": "move", "card_key": "target", "column": "ready"}
            ]}),
        );
        for (i, (changed, author)) in [(true, writer), (false, writer), (true, mover)]
            .into_iter()
            .enumerate()
        {
            let item = &out["items"][i];
            assert_eq!(item["status"], json!("landed"), "{out}");
            assert_eq!(item["result"]["actor"], json!(mover), "{out}");
            assert_eq!(item["result"]["changed"], json!(changed), "{out}");
            assert_eq!(item["result"]["author"], json!(author), "{out}");
        }
        assert_eq!(
            out["items"][0]["result"]["version"],
            out["items"][1]["result"]["version"]
        );
        assert_ne!(
            out["items"][1]["result"]["version"],
            out["items"][2]["result"]["version"]
        );
        let audit = hylla_audit::AuditDb::open(
            camino::Utf8PathBuf::from_path_buf(env.data_dir.join("audit.db")).expect("utf8"),
            hylla_test_support::shipped_lock_policy(),
        )
        .await
        .expect("audit.db");
        let mut seen = 0;
        for run in audit
            .runs_by_agent(CLIENT_NAME, None)
            .await
            .expect("runs")
            .items
        {
            for row in audit
                .tool_call_lifecycles(&run.run_id, None)
                .await
                .expect("calls")
                .items
            {
                let args: Value = serde_json::from_str(&row.record.args_json).expect("args");
                if row.record.tool_name != "hylla_card_move" || args["batch_index"].is_null() {
                    continue;
                }
                let index = args["batch_index"].as_u64().expect("index") as usize;
                assert_eq!(args["author"], json!(mover), "{args}");
                let payload = serde_json::to_vec(&out["items"][index]).expect("outcome");
                assert_eq!(row.record.result_digest, sha1(&payload));
                for field in ["actor", "changed"] {
                    let mut stripped = out["items"][index].clone();
                    assert!(
                        stripped["result"]
                            .as_object_mut()
                            .expect("move result")
                            .remove(field)
                            .is_some(),
                        "the control must remove {field}"
                    );
                    assert_ne!(
                        row.record.result_digest,
                        sha1(&serde_json::to_vec(&stripped).expect("stripped outcome")),
                        "the digest must cover {field}"
                    );
                }
                assert_eq!(row.record.result_bytes, payload.len() as i64);
                assert!(!row.record.is_error);
                seen += 1;
            }
        }
        assert_eq!(seen, 3);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn archived_batch_moves_are_no_ops_even_with_positions() {
    let env = env();
    for key in ["archived", "peer"] {
        ok(
            &env.data_dir,
            "hylla_card_create",
            json!({"card_id": key, "author": ORCH, "column": "backlog",
                "title": key, "body": "b"}),
        );
    }
    let archived = ok(
        &env.data_dir,
        "hylla_card_archive",
        json!({"card_key": "archived", "author": ORCH}),
    );
    let mut cascade = hylla_config::Cascade::new();
    cascade.push(
        hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML).expect("defaults"),
    );
    cascade.push(hylla_config::Layer::from_pairs(std::iter::once((
        "HYLLA_DATA_DIR".to_owned(),
        env.data_dir.to_str().expect("utf8").to_owned(),
    ))));
    let dirs = hylla_config::resolve_data_dirs(&cascade, None).expect("dirs");
    let work = hylla_work::WorkGraph::open(&dirs, &cascade)
        .await
        .expect("work.db");
    let before = work.high_water().await.expect("before");
    let stored = cards(&env.data_dir);
    for position in [None, Some(0), Some(1), Some(999)] {
        let out = ok(
            &env.data_dir,
            "hylla_board_batch",
            json!({"author": "planner", "items": [
                {"op": "move", "card_key": "archived", "column": "backlog",
                    "position": position}
            ]}),
        );
        let item = &out["items"][0];
        assert_eq!(item["status"], json!("landed"), "{out}");
        let result = &item["result"];
        assert_eq!(result["actor"], json!("planner"), "{out}");
        assert_eq!(result["changed"], json!(false), "{out}");
        assert_eq!(result["author"], archived["author"], "{out}");
        assert_eq!(result["version"], archived["version"], "{out}");
        assert_eq!(result["archived"], json!(true), "{out}");
        assert_eq!(work.high_water().await.expect("after"), before);
        assert_eq!(cards(&env.data_dir), stored);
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

/// Declares the largest file a card may attach, which an attach needs before it
/// can size anything, as the person declares it: an agent's MCP call would wait
/// for their yes on a card of its own.
fn declare_attachment_limit(data_dir: &Path) {
    settings_rows::settings_set(
        data_dir,
        hylla_settings::ATTACHMENT_LIMITS_KEY,
        &json!({"max_bytes": 1024 * 1024}).to_string(),
    );
}

/// A real file a card can attach: beside the data folder, never inside it,
/// since Hylla refuses to attach its own data.
fn png(data_dir: &Path, name: &str) -> String {
    png_in(
        data_dir
            .parent()
            .expect("the sandbox holds the data folder"),
        name,
    )
}

/// A real file written into `dir`.
fn png_in(dir: &Path, name: &str) -> String {
    let path = dir.join(name);
    std::fs::write(&path, b"\x89PNG\r\n\x1a\nbody").expect("write file");
    path.to_str().expect("utf8 path").to_owned()
}

/// One batch creates a card and then comments on it, attaches a file to it and
/// records an outcome on it, each item under its single tool's name; a board
/// read shows all four.
#[test]
fn a_batch_comments_attaches_and_records_an_outcome_on_a_card_it_creates() {
    let env = env();
    declare_attachment_limit(&env.data_dir);
    let file = png(&env.data_dir, "shot.png");
    let items = json!([
        {"op": "create", "card_key": "fresh", "column": "backlog", "title": "Fresh",
         "body": "made in this batch"},
        {"op": "comment", "card_key": "fresh", "body": "gate is green"},
        {"op": "attach", "card_key": "fresh", "paths": [file]},
        {"op": "outcome", "card_key": "fresh", "body": "landed"},
    ]);
    let out = ok(
        &env.data_dir,
        "hylla_board_batch",
        json!({"author": ORCH, "items": items}),
    );
    let outcomes = out["items"].as_array().expect("items");
    let tools: Vec<(&str, &str)> = outcomes
        .iter()
        .map(|o| {
            (
                o["tool"].as_str().expect("tool"),
                o["status"].as_str().expect("status"),
            )
        })
        .collect();
    assert_eq!(
        tools,
        [
            ("hylla_card_create", "landed"),
            ("hylla_card_comment", "landed"),
            ("hylla_card_attach", "landed"),
            ("hylla_card_outcome", "landed"),
        ],
        "{out}"
    );
    assert_eq!(
        outcomes[1]["result"]["kind"],
        json!("work.comment"),
        "{out}"
    );
    assert_eq!(outcomes[1]["result"]["card_id"], json!("fresh"), "{out}");
    assert_eq!(outcomes[1]["result"]["author"], json!(ORCH), "{out}");
    assert_eq!(
        outcomes[2]["result"]["attachments"][0]["file_name"],
        json!("shot.png"),
        "{out}"
    );
    assert_eq!(
        outcomes[3]["result"]["kind"],
        json!("work.outcome"),
        "{out}"
    );

    let board = cards(&env.data_dir);
    assert_eq!(board.len(), 1, "{board:?}");
    let fresh = card(&board, "fresh");
    assert_eq!(fresh["column"], json!("backlog"), "{fresh}");
    let comments = fresh["comments"].as_array().expect("comments");
    assert_eq!(comments.len(), 1, "{fresh}");
    assert_eq!(comments[0]["body"], json!("gate is green"), "{fresh}");
    assert_eq!(comments[0]["author"], json!(ORCH), "{fresh}");
    assert_eq!(comments[0]["node_id"], outcomes[1]["result"]["node_id"]);
    let attachments = fresh["attachments"].as_array().expect("attachments");
    assert_eq!(attachments.len(), 1, "{fresh}");
    assert_eq!(attachments[0]["file_name"], json!("shot.png"), "{fresh}");
    assert_eq!(attachments[0]["author"], json!(ORCH), "{fresh}");
    let recorded = fresh["outcomes"].as_array().expect("outcomes");
    assert_eq!(recorded.len(), 1, "{fresh}");
    assert_eq!(recorded[0]["body"], json!("landed"), "{fresh}");
    assert_eq!(recorded[0]["author"], json!(ORCH), "{fresh}");
}

/// The real binary, started in a project: a file an agent attaches from
/// outside the project, as from a build volume, lands as a copy in the
/// project's attachments folder, and the card links the copy.
#[test]
fn serve_copies_a_file_from_outside_its_project_into_it() {
    let env = env();
    declare_attachment_limit(&env.data_dir);
    let elsewhere = tempfile::tempdir().expect("elsewhere");
    let file = png_in(elsewhere.path(), "evidence.png");
    let items = json!([
        {"op": "create", "card_key": "proof", "column": "backlog", "title": "Proof",
         "body": "b"},
        {"op": "attach", "card_key": "proof", "paths": [file]},
    ]);
    let out = ok(
        &env.data_dir,
        "hylla_board_batch",
        json!({"author": ORCH, "items": items}),
    );
    let project = std::fs::canonicalize(env.data_dir.parent().expect("sandbox")).expect("real");
    let copy = project.join(".hylla/attachments/evidence.png");
    assert_eq!(
        out["items"][1]["result"]["attachments"][0]["path"],
        json!(copy.display().to_string()),
        "{out}"
    );
    assert_eq!(
        std::fs::read(&copy).expect("the copy"),
        b"\x89PNG\r\n\x1a\nbody"
    );
    let board = cards(&env.data_dir);
    let proof = card(&board, "proof");
    assert_eq!(
        proof["attachments"][0]["path"],
        json!(copy.display().to_string()),
        "{proof}"
    );
}

/// An attach item may name a comment already on the card as its target, as the
/// single tool may, and a target that is not on the card refuses the batch.
#[test]
fn a_batch_attach_targets_a_node_on_the_card_and_nothing_else() {
    let env = env();
    declare_attachment_limit(&env.data_dir);
    let file = png(&env.data_dir, "log.png");
    for key in ["home", "away"] {
        ok(
            &env.data_dir,
            "hylla_card_create",
            json!({"card_id": key, "author": ORCH, "column": "backlog", "title": key,
                   "body": "b"}),
        );
    }
    let comment = ok(
        &env.data_dir,
        "hylla_card_comment",
        json!({"card_key": "home", "author": ORCH, "body": "see the log"}),
    );
    let target = comment["node_id"].clone();

    let responses = serve(
        &env.data_dir,
        &[],
        &[
            (
                "hylla_board_batch",
                json!({"author": ORCH, "items": [
                    {"op": "attach", "card_key": "away", "target_id": target, "paths": [file]},
                ]}),
            ),
            (
                "hylla_board_batch",
                json!({"author": ORCH, "items": [
                    {"op": "attach", "card_key": "home", "target_id": target, "paths": [file]},
                ]}),
            ),
        ],
    );
    let error = refused(&responses[0], "attachment-target-invalid");
    assert_eq!(error["data"]["batch_index"], json!(0), "{error}");
    assert!(
        responses[1].get("error").is_none(),
        "attach to a comment on the card: {}",
        responses[1]
    );

    let board = cards(&env.data_dir);
    let home = card(&board, "home");
    assert_eq!(home["attachments"], json!(null), "{home}");
    let on_comment = home["comments"][0]["attachments"]
        .as_array()
        .expect("the comment carries the file");
    assert_eq!(on_comment.len(), 1, "{home}");
    assert_eq!(on_comment[0]["file_name"], json!("log.png"), "{home}");
    assert_eq!(card(&board, "away")["attachments"], json!(null));
}

/// A batch whose LAST item is a bad comment, outcome or attach is refused
/// whole, naming that item and its single tool's code, and a board read shows
/// that nothing, the card the batch created included, was written.
#[test]
fn a_bad_last_note_or_attach_item_refuses_the_batch_and_writes_nothing() {
    let env = env();
    declare_attachment_limit(&env.data_dir);
    let file = png(&env.data_dir, "fine.png");
    let missing = env
        ._dir
        .path()
        .join("no-such-file.png")
        .to_str()
        .expect("utf8")
        .to_owned();
    // A real, readable file the write itself would refuse: the batch must
    // refuse it before the items ahead of it land.
    let own_data = png_in(&env.data_dir, "inside-data.png");
    let lead = |key: &str| {
        json!([
            {"op": "create", "card_key": key, "column": "backlog", "title": key, "body": "b"},
            {"op": "comment", "card_key": key, "body": "first"},
            {"op": "attach", "card_key": key, "paths": [file]},
            {"op": "outcome", "card_key": key, "body": "done"},
        ])
    };
    let with_last = |key: &str, last: Value| {
        let mut items = lead(key);
        items.as_array_mut().expect("items").push(last);
        items
    };
    let cases = [
        (
            with_last(
                "a",
                json!({"op": "comment", "card_key": "nowhere", "body": "lost"}),
            ),
            "card-not-found",
            "hylla_card_comment",
        ),
        (
            with_last(
                "b",
                json!({"op": "outcome", "card_key": "nowhere", "body": "lost"}),
            ),
            "card-not-found",
            "hylla_card_outcome",
        ),
        (
            with_last(
                "c",
                json!({"op": "attach", "card_key": "nowhere", "paths": [file]}),
            ),
            "card-not-found",
            "hylla_card_attach",
        ),
        (
            with_last(
                "d",
                json!({"op": "attach", "card_key": "d", "paths": [missing]}),
            ),
            "attachment-invalid",
            "hylla_card_attach",
        ),
        (
            with_last(
                "g",
                json!({"op": "attach", "card_key": "g", "paths": [own_data]}),
            ),
            "attachment-invalid",
            "hylla_card_attach",
        ),
        (
            with_last("e", json!({"op": "attach", "card_key": "e", "paths": []})),
            "body-empty",
            "hylla_card_attach",
        ),
        (
            with_last("f", json!({"op": "comment", "card_key": "f", "body": "  "})),
            "body-empty",
            "hylla_card_comment",
        ),
    ];
    let calls: Vec<(&str, Value)> = cases
        .iter()
        .map(|(items, _, _)| ("hylla_board_batch", json!({"author": ORCH, "items": items})))
        .collect();
    let responses = serve(&env.data_dir, &[], &calls);
    for (response, (_, code, tool)) in responses.iter().zip(&cases) {
        let error = refused(response, code);
        assert_eq!(error["data"]["batch_index"], json!(4), "{error}");
        let message = error["message"].as_str().unwrap_or_default();
        assert!(message.contains("nothing was written"), "{error}");
        assert!(message.contains(tool), "names `{tool}`: {error}");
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
            (
                "hylla_board_batch",
                json!({"author": "builder", "items": [
                    {"op": "comment", "card_key": "mine", "body": "own card, wrong batch"},
                ]}),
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
    refused(&responses[5], "board-write-forbidden");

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
