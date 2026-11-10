//! Integration test: a card tied to no run carries the whole loop end to end
//! through the real `hylla` binary. The orchestrator asks on it over stdio, the
//! developer answers it with no gate open, and an orchestrator board read shows
//! the card at its current column, on its branch, with the question settled.
//!
//! Driven as a binary round trip because the wire shape is the claim: a unit
//! test asserting on `CardDto` would pass with the fields dropped on the way out.

use std::io::Write;
use std::process::Stdio;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_work::{
    Author, DeclaredColumns, NewCard, NewWorkNode, WorkGraph, WorkNode, WorkNodeKind,
};
use serde_json::{Value, json};

mod settings_rows;

const CLIENT_NAME: &str = "board-card-test";
const FREE_CARD: &str = "ka-free-card";
const RUN_CARD: &str = "ka-run-step";
const TITLE: &str = "Orchestrator card, no run";
const BRANCH: &str = "work/ka";
const QUESTION: &str = "take the declared column set from the caller?";
const ANSWER: &str = "yes, the caller declares them";

fn work_cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped definition"));
    cascade
}

fn orch() -> Author {
    Author::new("orchestrator").expect("author")
}

fn response_for(stdout: &str, id: i64) -> Value {
    stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|value| value.get("id") == Some(&json!(id)))
        .unwrap_or_else(|| panic!("no id={id} response on stdout; stdout={stdout:?}"))
}

/// Serves `initialize` then one `tools/call`, with `pin` appended to the serve
/// argv, and returns that call's structured result.
fn serve_one_call(data_dir: &std::path::Path, pin: &[&str], name: &str, args: Value) -> Value {
    let (response, stderr) = serve_one_response(data_dir, pin, name, args);
    assert!(
        response.get("error").is_none(),
        "{name} must succeed: {response} stderr={stderr}"
    );
    response["result"]["structuredContent"].clone()
}

/// As [`serve_one_call`], returning the whole response and stderr, so a
/// refusal can be read.
fn serve_one_response(
    data_dir: &std::path::Path,
    pin: &[&str],
    name: &str,
    args: Value,
) -> (Value, String) {
    let mut child = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"))
        .env("HYLLA_DATA_DIR", data_dir)
        .arg("serve")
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
        let call = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {"name": name, "arguments": args},
        });
        writeln!(stdin, "{call}").expect("write the call");
        stdin.flush().expect("flush stdin");
    }
    let output = child
        .wait_with_output()
        .expect("wait for hylla serve to exit on stdin EOF");
    let stdout = String::from_utf8(output.stdout).expect("stdout utf8");
    let stderr = String::from_utf8(output.stderr).expect("stderr utf8");
    (response_for(&stdout, 2), stderr)
}

/// The board's view of one card key.
fn card_in(board: &Value, key: &str) -> Value {
    board["cards"]
        .as_array()
        .unwrap_or_else(|| panic!("board carries no cards array: {board}"))
        .iter()
        .find(|c| c["card_id"] == json!(key))
        .unwrap_or_else(|| panic!("no card {key} on the board: {board}"))
        .clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_orchestrator_card_is_asked_answered_and_read_back_over_stdio() {
    let config_dir = tempfile::tempdir().expect("tempdir");
    let data_dir = config_dir.path().join("state");
    // A declared embedding route, so serve starts with nothing off; no call here embeds.
    settings_rows::declare_serve(
        &data_dir,
        ":memory:",
        settings_rows::UNREACHABLE_EMBED_BASE_URL,
    );
    let work_db = Utf8PathBuf::from_path_buf(data_dir.join("work.db")).expect("utf8 work db");
    let cascade = work_cascade();

    {
        let work = WorkGraph::open_at(&work_db, &cascade)
            .await
            .expect("open work graph");
        let columns = DeclaredColumns::new(["todo", "doing"]).expect("declared columns");
        // An undeclared column reads as private to an agent, so the serve's
        // settings.db declares the two this card moves through.
        let settings = hylla_settings::SettingsDb::open(
            data_dir
                .join("settings.db")
                .to_str()
                .expect("utf8 settings db"),
        )
        .await
        .expect("open settings.db");
        for (column, position) in [("todo", 90), ("doing", 91)] {
            settings
                .vocab_column_declare(column, position)
                .await
                .expect("declare the test column");
        }
        let created = work
            .create_card(
                NewCard {
                    key: FREE_CARD.to_owned(),
                    author: orch(),
                    title: TITLE.to_owned(),
                    column: "todo".to_owned(),
                    body: "cards not tied to a run".to_owned(),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("create the orchestrator's card");
        let moved = work
            .move_card(&created, orch(), "doing", &columns)
            .await
            .expect("move it");
        work.link_branch(&moved, orch(), BRANCH)
            .await
            .expect("put its work on a branch");
        // A run's card for contrast: its column lives in its body, so the wire
        // must carry none of the three fields for it.
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Card,
                key: RUN_CARD.to_owned(),
                author: orch(),
                body: "todo".to_owned(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("a run-style card");
    }

    let asked = serve_one_call(
        &data_dir,
        &["--card-id", FREE_CARD, "--agent-id", "orchestrator"],
        "hylla_card_ask",
        json!({"card_id": FREE_CARD, "agent_id": "orchestrator", "body": QUESTION}),
    );
    let question_key = asked["key"]
        .as_str()
        .unwrap_or_else(|| panic!("no key in the ask response: {asked}"))
        .to_owned();

    // The developer's leg: no gate opened, so the answer is written directly.
    let answer_id = {
        let work = WorkGraph::open_at(&work_db, &cascade)
            .await
            .expect("reopen work graph");
        let question: WorkNode = work
            .node(
                &work
                    .id_for(WorkNodeKind::Question, &question_key)
                    .expect("question id"),
            )
            .await
            .expect("read the question the binary wrote");
        assert_eq!(question.body, QUESTION);
        work.answer(&question, Author::new("developer").expect("author"), ANSWER)
            .await
            .expect("answer with no gate open")
            .id
            .to_string()
    };

    let board = serve_one_call(&data_dir, &[], "hylla_board_get", json!({}));

    let free = card_in(&board, FREE_CARD);
    assert_eq!(free["title"], json!(TITLE), "{free}");
    assert_eq!(free["column"], json!("doing"), "{free}");
    assert_eq!(free["branch"], json!(BRANCH), "{free}");
    let questions = free["questions"]
        .as_array()
        .unwrap_or_else(|| panic!("no questions array: {free}"));
    assert_eq!(questions.len(), 1, "{free}");
    assert_eq!(questions[0]["body"], json!(QUESTION), "{free}");
    assert_eq!(questions[0]["open"], json!(false), "{free}");
    let answers = questions[0]["answers"]
        .as_array()
        .unwrap_or_else(|| panic!("no answers array: {free}"));
    assert_eq!(answers.len(), 1, "{free}");
    assert_eq!(answers[0]["node_id"], json!(answer_id), "{free}");
    assert_eq!(answers[0]["author"], json!("developer"), "{free}");
    assert_eq!(answers[0]["body"], json!(ANSWER), "{free}");

    let run_card = card_in(&board, RUN_CARD);
    for field in ["title", "column", "branch"] {
        assert!(
            run_card.get(field).is_none(),
            "a run's card carries no {field}: {run_card}"
        );
    }

    // The orchestrator's unpinned serve reads one card by the start of its
    // key, and gets the same card the board shows.
    let one = serve_one_call(
        &data_dir,
        &[],
        "hylla_card_get",
        json!({"card_id": "ka-free"}),
    );
    assert_eq!(one["card_id"], json!(FREE_CARD), "{one}");
    assert_eq!(one["questions"], free["questions"], "{one}");
    assert_eq!(one["updated_seq"], free["updated_seq"], "{one}");
    let (shared, _) =
        serve_one_response(&data_dir, &[], "hylla_card_get", json!({"card_id": "ka-"}));
    assert_eq!(
        shared["error"]["data"]["hylla_error"],
        json!("card-key-ambiguous"),
        "{shared}"
    );
    assert_eq!(
        shared["error"]["data"]["matches"],
        json!([FREE_CARD, RUN_CARD]),
        "{shared}"
    );

    // An agent pinned to one card still reads no other.
    let (refused, _) = serve_one_response(
        &data_dir,
        &["--card-id", FREE_CARD, "--agent-id", "orchestrator"],
        "hylla_card_get",
        json!({"card_id": RUN_CARD}),
    );
    assert_eq!(
        refused["error"]["data"]["hylla_error"],
        json!("card-outside-pin"),
        "{refused}"
    );

    // A narrowed board read carries only the named card, without its thread,
    // and says what it left out.
    let slim = serve_one_call(
        &data_dir,
        &[],
        "hylla_board_get",
        json!({"card_ids": ["ka-free"], "include_threads": false}),
    );
    let cards = slim["cards"].as_array().expect("cards");
    assert_eq!(cards.len(), 1, "{slim}");
    assert_eq!(cards[0]["questions"], json!([]), "{slim}");
    assert_eq!(cards[0]["counts"]["questions"], json!(1), "{slim}");
    // No other card was read, so the wire holds no count of the board.
    for absent in ["on_board", "archived", "not_named"] {
        assert!(slim["filtered"].get(absent).is_none(), "{absent}: {slim}");
    }
    assert_eq!(slim["filtered"]["threads_omitted"], json!(true), "{slim}");
}
