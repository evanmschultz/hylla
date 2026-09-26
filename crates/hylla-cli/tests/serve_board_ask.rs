//! Integration test: the orchestrator, on an UNPINNED `hylla serve`, posts a
//! card, asks the developer a question with refs, records a clarifying
//! question as a reply, answers, and reads it all back through
//! `hylla_board_get`. Malformed input is refused by name and writes nothing; a
//! card-pinned serve cannot reach any of the three tools.
//!
//! Driven through the real binary over stdio: the dispatcher's orch-only gate
//! and the wire shape are the claims, and neither exists below the binary.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

const CLIENT_NAME: &str = "board-ask-test";
const CARD: &str = "board-ask-card";
const COLUMN: &str = "backlog";
const ORCH: &str = "orchestrator";
const PATH_REF: &str = "hylla@main/crates/hylla-work/src/lib.rs/WorkGraph";
const UUID_REF: &str = "5f0c2a9e-3b1d-4c6e-9a7f-2d8b1e4c6a30";
const TITLE: &str = "Which column should blocked cards go to?";
const BODY: &str = "The board has no column for cards waiting on a review. Pick one.";

struct Env {
    _dir: tempfile::TempDir,
    config: PathBuf,
}

fn env() -> Env {
    let dir = tempfile::tempdir().expect("tempdir");
    let config = dir.path().join("hylla.toml");
    let data_dir = dir.path().join("state");
    std::fs::create_dir_all(&data_dir).expect("data dir");
    std::fs::write(
        &config,
        format!(
            "data_dir = {:?}\n\n[storage]\ndb_path = \":memory:\"\n\n{}",
            data_dir.to_str().expect("utf8 tempdir"),
            // No call here embeds; the declaration only lets serve start.
            hylla_test_support::embed_content_declaration("http://127.0.0.1:1/v1"),
        ),
    )
    .expect("write config");
    Env { _dir: dir, config }
}

fn response_for(stdout: &str, id: i64) -> Value {
    stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|value| value.get("id") == Some(&json!(id)))
        .unwrap_or_else(|| panic!("no id={id} response on stdout; stdout={stdout:?}"))
}

/// One serve session: `initialize`, then each call as ids 2, 3, … Calls in one
/// session may run concurrently, so only independent calls share one.
fn serve(config: &Path, pin: &[&str], calls: &[(&str, Value)]) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args(["--config", config.to_str().expect("utf8 config"), "serve"])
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
        for (i, (name, args)) in calls.iter().enumerate() {
            let call = json!({
                "jsonrpc": "2.0",
                "id": i as i64 + 2,
                "method": "tools/call",
                "params": {"name": name, "arguments": args},
            });
            writeln!(stdin, "{call}").expect("write call");
        }
        stdin.flush().expect("flush stdin");
    }
    let output = child
        .wait_with_output()
        .expect("wait for hylla serve to exit on stdin EOF");
    let stdout = String::from_utf8(output.stdout).expect("stdout utf8");
    (0..calls.len())
        .map(|i| response_for(&stdout, i as i64 + 2))
        .collect()
}

/// The structured result of one successful call.
fn ok(config: &Path, name: &str, args: Value) -> Value {
    let response = serve(config, &[], &[(name, args)]).remove(0);
    assert!(
        response.get("error").is_none(),
        "{name} must succeed: {response}"
    );
    response["result"]["structuredContent"].clone()
}

/// The error of a refused call, checked for its code and a word it must name.
fn refused(response: &Value, code: &str, names: &str) -> Value {
    let error = response
        .get("error")
        .unwrap_or_else(|| panic!("must be refused with {code}: {response}"))
        .clone();
    assert_eq!(error["data"]["hylla_error"], json!(code), "{error}");
    assert!(
        error["message"].as_str().is_some_and(|m| m.contains(names)),
        "the refusal must name {names:?}: {error}"
    );
    error
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("not a string: {v}"))
}

#[test]
fn an_unpinned_orchestrator_posts_asks_follows_up_answers_and_reads_back() {
    let env = env();
    let config = env.config.as_path();

    let card = ok(
        config,
        "hylla_card_create",
        json!({
            "card_id": CARD,
            "author": ORCH,
            "column": COLUMN,
            "title": "Board columns",
            "body": "Decide the review column.",
            "refs": [{"artifact_id": "hylla", "branch": "main", "path_id": PATH_REF}],
        }),
    );
    assert_eq!(card["card_id"], json!(CARD), "{card}");
    let card_node = text(&card["node_id"]).to_owned();

    let asked = ok(
        config,
        "hylla_question_ask",
        json!({
            "card_id": CARD,
            "author": ORCH,
            "title": TITLE,
            "body": BODY,
            "refs": [{"artifact_id": "hylla", "branch": "main", "uuid": UUID_REF}],
            "work_refs": [card_node],
        }),
    );
    assert_eq!(asked["kind"], json!("work.question"), "{asked}");
    let question = text(&asked["node_id"]).to_owned();

    let clarifying = ok(
        config,
        "hylla_question_answer",
        json!({
            "question_id": question,
            "author": "developer",
            "body": "Is this for run cards too, or only board cards?",
            "follow_up": {"title": "Run cards too?"},
        }),
    );
    assert_eq!(clarifying["kind"], json!("work.question"), "{clarifying}");
    let follow_up = text(&clarifying["node_id"]).to_owned();

    let answered = ok(
        config,
        "hylla_question_answer",
        json!({"question_id": question, "author": "developer", "body": "use blocked"}),
    );
    assert_eq!(answered["kind"], json!("work.answer"), "{answered}");

    let again = serve(
        config,
        &[],
        &[(
            "hylla_question_answer",
            json!({"question_id": question, "author": ORCH, "body": "again"}),
        )],
    );
    refused(&again[0], "already-answered", "already answered");

    let board = ok(config, "hylla_board_get", json!({}));
    let cards = board["cards"].as_array().expect("cards array");
    assert_eq!(cards.len(), 1, "{board}");
    let got = &cards[0];
    assert_eq!(got["card_id"], json!(CARD), "{got}");
    assert_eq!(got["title"], json!("Board columns"), "{got}");
    assert_eq!(got["column"], json!(COLUMN), "{got}");
    assert_eq!(
        got["refs"],
        json!([{"artifact_id": "hylla", "branch": "main", "path_id": PATH_REF}]),
        "{got}"
    );

    let questions = got["questions"].as_array().expect("questions array");
    assert_eq!(questions.len(), 2, "{got}");
    let find = |id: &str| {
        questions
            .iter()
            .find(|q| q["node_id"] == json!(id))
            .unwrap_or_else(|| panic!("no question {id}: {got}"))
    };
    let original = find(&question);
    assert_eq!(original["title"], json!(TITLE), "{original}");
    assert_eq!(original["body"], json!(BODY), "{original}");
    assert_eq!(original["open"], json!(false), "{original}");
    assert_eq!(
        original["refs"],
        json!([{"artifact_id": "hylla", "branch": "main", "uuid": UUID_REF}]),
        "{original}"
    );
    assert_eq!(original["work_refs"], json!([card_node]), "{original}");
    let answers = original["answers"].as_array().expect("answers");
    assert_eq!(answers.len(), 1, "{original}");
    assert_eq!(answers[0]["body"], json!("use blocked"), "{original}");
    assert_eq!(answers[0]["author"], json!("developer"), "{original}");

    let reply = find(&follow_up);
    assert_eq!(reply["title"], json!("Run cards too?"), "{reply}");
    assert_eq!(reply["author"], json!("developer"), "{reply}");
    assert_eq!(reply["open"], json!(true), "{reply}");
    assert_eq!(reply["caused_by"], json!([question]), "{reply}");
}

#[test]
fn an_undeclared_column_is_refused_and_writes_nothing() {
    let env = env();
    let responses = serve(
        &env.config,
        &[],
        &[(
            "hylla_card_create",
            json!({"author": ORCH, "column": "not-a-column", "title": "t", "body": "b"}),
        )],
    );
    refused(&responses[0], "column-undeclared", "not-a-column");
    let board = ok(&env.config, "hylla_board_get", json!({}));
    assert_eq!(board["cards"], json!([]), "{board}");
}

#[test]
fn malformed_refs_are_refused_and_write_nothing() {
    let env = env();
    let config = env.config.as_path();
    ok(
        config,
        "hylla_card_create",
        json!({"card_id": CARD, "author": ORCH, "column": COLUMN, "title": "t", "body": "b"}),
    );
    let ask = |refs: Value, work_refs: Value| {
        (
            "hylla_question_ask",
            json!({
                "card_id": CARD, "author": ORCH, "title": "q", "body": "b",
                "refs": refs, "work_refs": work_refs,
            }),
        )
    };
    let responses = serve(
        config,
        &[],
        &[
            // A path id rooted in another artifact.
            ask(
                json!([{"artifact_id": "hylla", "branch": "main", "path_id": "other@main/x"}]),
                json!([]),
            ),
            // Both targets at once.
            ask(
                json!([{"artifact_id": "hylla", "branch": "main",
                        "path_id": "hylla@main/x", "uuid": UUID_REF}]),
                json!([]),
            ),
            // A work ref that names no work node.
            ask(json!([]), json!(["hylla.work@main/card/missing"])),
            (
                "hylla_card_create",
                json!({"author": ORCH, "column": COLUMN, "title": "t", "body": "b",
                       "refs": [{"artifact_id": "hylla", "branch": "main", "uuid": "not-a-uuid"}]}),
            ),
        ],
    );
    refused(&responses[0], "ref-invalid", "other@main/x");
    refused(&responses[1], "ref-invalid", "not both");
    refused(
        &responses[2],
        "ref-not-found",
        "hylla.work@main/card/missing",
    );
    refused(&responses[3], "ref-invalid", "not-a-uuid");

    let board = ok(config, "hylla_board_get", json!({}));
    let cards = board["cards"].as_array().expect("cards");
    assert_eq!(cards.len(), 1, "only the valid card: {board}");
    assert_eq!(cards[0]["questions"], json!([]), "{board}");
}

#[test]
fn a_card_pinned_serve_cannot_reach_the_orchestrator_board_tools() {
    let env = env();
    let pin = ["--card-id", CARD, "--agent-id", "builder"];
    let responses = serve(
        &env.config,
        &pin,
        &[
            (
                "hylla_card_create",
                json!({"author": ORCH, "column": COLUMN, "title": "t", "body": "b"}),
            ),
            (
                "hylla_question_ask",
                json!({"card_id": CARD, "author": ORCH, "title": "q", "body": "b"}),
            ),
            (
                "hylla_question_answer",
                json!({"question_id": "hylla.work@main/question/x", "author": ORCH, "body": "b"}),
            ),
        ],
    );
    for (response, tool) in responses.iter().zip([
        "hylla_card_create",
        "hylla_question_ask",
        "hylla_question_answer",
    ]) {
        let error = refused(response, "settings-admin-forbidden", tool);
        assert!(text(&error["message"]).contains(CARD), "{error}");
    }
    let board = ok(&env.config, "hylla_board_get", json!({}));
    assert_eq!(
        board["cards"],
        json!([]),
        "a refused create wrote nothing: {board}"
    );
}
