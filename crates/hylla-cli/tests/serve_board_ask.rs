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
use std::process::Stdio;

use serde_json::{Value, json};

const CLIENT_NAME: &str = "board-ask-test";
const CARD: &str = "board-ask-card";
const COLUMN: &str = "backlog";
const ORCH: &str = "orchestrator";
/// An agent that replies to the orchestrator's question with one of its own.
const REVIEWER: &str = "reviewer";
const PATH_REF: &str = "hylla@main/crates/hylla-work/src/lib.rs/WorkGraph";
const UUID_REF: &str = "5f0c2a9e-3b1d-4c6e-9a7f-2d8b1e4c6a30";
const TITLE: &str = "Which column should blocked cards go to?";
const BODY: &str = "The board has no column for cards waiting on a review. Pick one.";

mod person;
mod settings_rows;

struct Env {
    _dir: tempfile::TempDir,
    /// The data root every serve here runs against.
    data_dir: PathBuf,
    work_db: PathBuf,
}

/// A data root holding only the embedding route serve requires.
fn env() -> Env {
    env_at("state")
}

/// [`env`] under a root whose leaf is `leaf`.
fn env_at(leaf: &str) -> Env {
    let dir = tempfile::tempdir().expect("tempdir");
    let data_dir = dir.path().join(leaf);
    std::fs::create_dir_all(&data_dir).expect("data dir");
    let work_db = data_dir.join("work.db");
    Env {
        _dir: dir,
        data_dir,
        work_db,
    }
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
    serve_with(config, &[], pin, calls)
}

/// [`serve`] with extra `HYLLA_*` declarations in its environment.
fn serve_with(
    config: &Path,
    vars: &[(&str, &str)],
    pin: &[&str],
    calls: &[(&str, Value)],
) -> Vec<Value> {
    // A run inside one of the app's terminals inherits its name; only a test
    // that declares one gets one.
    let mut child = settings_rows::hylla(config)
        .env_remove(hylla_config::TERMINAL_IDENTITY_VAR)
        .envs(vars.iter().copied())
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
    ok_with(config, &[], name, args)
}

/// [`ok`] under [`serve_with`]'s extra declarations.
fn ok_with(config: &Path, vars: &[(&str, &str)], name: &str, args: Value) -> Value {
    let response = serve_with(config, vars, &[], &[(name, args)]).remove(0);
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
    let config = env.data_dir.as_path();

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
            "author": REVIEWER,
            "body": "Is this for run cards too, or only board cards?",
            "follow_up": {"title": "Run cards too?"},
        }),
    );
    assert_eq!(clarifying["kind"], json!("work.question"), "{clarifying}");
    let follow_up = text(&clarifying["node_id"]).to_owned();

    // The person answers in the app; no board tool writes as them.
    person::answer(config, &question, "use blocked");

    let again = serve(
        config,
        &[],
        &[(
            "hylla_question_answer",
            json!({"question_id": question, "author": ORCH, "body": "again"}),
        )],
    );
    refused(&again[0], "already-answered", "already answered");

    let board = ok(config, "hylla_board_get", json!({"include_threads": true}));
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
    assert_eq!(original["follow_ups"], json!([follow_up]), "{original}");
    assert_eq!(
        questions[0]["node_id"],
        json!(question),
        "asked first: {got}"
    );
    let answers = original["answers"].as_array().expect("answers");
    assert_eq!(answers.len(), 1, "{original}");
    assert_eq!(answers[0]["body"], json!("use blocked"), "{original}");
    assert_eq!(answers[0]["author"], json!("developer"), "{original}");

    let reply = find(&follow_up);
    assert_eq!(reply["title"], json!("Run cards too?"), "{reply}");
    assert_eq!(reply["author"], json!(REVIEWER), "{reply}");
    assert_eq!(reply["open"], json!(true), "{reply}");
    assert_eq!(reply["caused_by"], json!([question]), "{reply}");
}

#[test]
fn an_undeclared_column_is_refused_and_writes_nothing() {
    let env = env();
    let responses = serve(
        &env.data_dir,
        &[],
        &[(
            "hylla_card_create",
            json!({"author": ORCH, "column": "not-a-column", "title": "t", "body": "b"}),
        )],
    );
    refused(&responses[0], "column-undeclared", "not-a-column");
    let board = ok(
        &env.data_dir,
        "hylla_board_get",
        json!({"include_threads": true}),
    );
    assert_eq!(board["cards"], json!([]), "{board}");
}

#[test]
fn malformed_refs_are_refused_and_write_nothing() {
    let env = env();
    let config = env.data_dir.as_path();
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

    let board = ok(config, "hylla_board_get", json!({"include_threads": true}));
    let cards = board["cards"].as_array().expect("cards");
    assert_eq!(cards.len(), 1, "only the valid card: {board}");
    assert_eq!(cards[0]["questions"], json!([]), "{board}");
}

#[test]
fn a_card_pinned_serve_cannot_reach_the_orchestrator_board_tools() {
    let env = env();
    let pin = ["--card-id", CARD, "--agent-id", "builder"];
    let responses = serve(
        &env.data_dir,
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
    let board = ok(
        &env.data_dir,
        "hylla_board_get",
        json!({"include_threads": true}),
    );
    assert_eq!(
        board["cards"],
        json!([]),
        "a refused create wrote nothing: {board}"
    );
}

fn work_cascade() -> hylla_config::Cascade {
    let mut cascade = hylla_config::Cascade::new();
    cascade.push(
        hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML)
            .expect("shipped definition"),
    );
    cascade
}

/// A workflow run's card answers through its gate, so the orchestrator may
/// neither ask on it nor raise a follow-up to a question already on it.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_card_is_refused_for_asks_and_follow_ups() {
    use hylla_work::{Author, NewWorkNode, WorkEdgeKind, WorkGraph, WorkNodeKind};
    let env = env();
    let run_question = {
        let path = camino::Utf8PathBuf::from_path_buf(env.work_db.clone()).expect("utf8");
        let work = WorkGraph::open_at(&path, &work_cascade())
            .await
            .expect("open work graph");
        let author = || Author::new(ORCH).expect("author");
        let card = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Card,
                    key: "run-step".to_owned(),
                    author: author(),
                    body: "running".to_owned(),
                    to: Vec::new(),
                },
                &[],
            )
            .await
            .expect("a run's card");
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "gate-q".to_owned(),
                author: author(),
                body: "gate question".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, card.id)],
        )
        .await
        .expect("a gate's question")
        .id
        .to_string()
    };
    let responses = serve(
        &env.data_dir,
        &[],
        &[
            (
                "hylla_question_ask",
                json!({"card_id": "run-step", "author": ORCH, "title": "q", "body": "b"}),
            ),
            (
                "hylla_question_answer",
                json!({"question_id": run_question, "author": REVIEWER, "body": "b",
                       "follow_up": {"title": "q"}}),
            ),
        ],
    );
    refused(&responses[0], "not-a-board-card", "run-step");
    refused(&responses[1], "not-a-board-card", "run-step");
}

#[test]
fn titles_that_are_not_one_plain_line_are_refused_on_cards_and_questions() {
    let env = env();
    let config = env.data_dir.as_path();
    ok(
        config,
        "hylla_card_create",
        json!({"card_id": CARD, "author": ORCH, "column": COLUMN, "title": "t", "body": "b"}),
    );
    let bad = [
        ("a\nb", "control character"),
        ("a\u{1B}[31mb", "control character"),
        ("a\u{2028}b", "separator"),
        ("a\u{202E}b", "bidi"),
        ("a ", "whitespace"),
    ];
    let mut calls = Vec::new();
    for (title, _) in bad {
        calls.push((
            "hylla_card_create",
            json!({"author": ORCH, "column": COLUMN, "title": title, "body": "b"}),
        ));
        calls.push((
            "hylla_question_ask",
            json!({"card_id": CARD, "author": ORCH, "title": title, "body": "b"}),
        ));
    }
    let responses = serve(config, &[], &calls);
    for (i, (_, names)) in bad.iter().enumerate() {
        refused(&responses[2 * i], "title-invalid", names);
        refused(&responses[2 * i + 1], "title-invalid", names);
    }
    let board = ok(config, "hylla_board_get", json!({"include_threads": true}));
    let cards = board["cards"].as_array().expect("cards");
    assert_eq!(cards.len(), 1, "{board}");
    assert_eq!(cards[0]["questions"], json!([]), "{board}");
}

#[test]
fn inherited_limits_do_not_override_fixture_declarations() {
    const TARGET: &str = "sizes_over_the_declared_limits_and_empty_bodies_are_refused";
    // The limit must be inherited by the fixture, not applied as a caller override.
    let output = settings_rows::fixture_command(std::env::current_exe().expect("test binary"))
        .args(["--exact", TARGET, "--nocapture"])
        .env("HYLLA_WORK__LIMITS__BODY_MAX_CHARS", "50000")
        .output()
        .expect("run limits test with inherited hostile limit");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "nested limits test failed: {stdout}\n{stderr}"
    );
    assert!(
        stdout.lines().any(|line| line == "running 1 test")
            && stdout.lines().any(|line| {
                line.starts_with("test result: ok. 1 passed; 0 failed; 0 ignored;")
            }),
        "nested limits test must execute and pass exactly one test: {stdout}\n{stderr}"
    );
}

/// The limits come from the declaration: an operator's smaller title limit is
/// the one that refuses, and it is named.
#[test]
fn sizes_over_the_declared_limits_and_empty_bodies_are_refused() {
    // `work.limits` has no settings row yet, so the operator's limits arrive by env.
    const LIMITS: &[(&str, &str)] = &[
        ("HYLLA_WORK__LIMITS__TITLE_MAX_CHARS", "12"),
        ("HYLLA_WORK__LIMITS__KEY_MAX_CHARS", "8"),
    ];
    let env = env();
    let config = env.data_dir.as_path();
    let ok = |config: &Path, name: &str, args: Value| ok_with(config, LIMITS, name, args);
    ok(
        config,
        "hylla_card_create",
        json!({"card_id": CARD[..8].to_owned(), "author": ORCH, "column": COLUMN,
               "title": "twelve chars", "body": "b"}),
    );
    let asked = ok(
        config,
        "hylla_question_ask",
        json!({"card_id": &CARD[..8], "author": ORCH, "title": "q", "body": "b"}),
    );
    let question = text(&asked["node_id"]).to_owned();
    // A minted key is 36 characters; the key limit governs chosen keys only.
    ok(
        config,
        "hylla_card_create",
        json!({"author": ORCH, "column": COLUMN, "title": "minted", "body": "b"}),
    );
    let long_body = "x".repeat(20_001);
    let responses = serve_with(
        config,
        LIMITS,
        &[],
        &[
            (
                "hylla_card_create",
                json!({"author": ORCH, "column": COLUMN, "title": "thirteen char", "body": "b"}),
            ),
            (
                "hylla_card_create",
                json!({"card_id": "ninechars", "author": ORCH, "column": COLUMN,
                       "title": "t", "body": "b"}),
            ),
            (
                "hylla_question_ask",
                json!({"card_id": &CARD[..8], "author": ORCH, "title": "q", "body": long_body}),
            ),
            (
                "hylla_card_create",
                json!({"author": ORCH, "column": COLUMN, "title": "t", "body": " "}),
            ),
            (
                "hylla_question_ask",
                json!({"card_id": &CARD[..8], "author": ORCH, "title": "q", "body": ""}),
            ),
            (
                "hylla_question_answer",
                json!({"question_id": question, "author": REVIEWER, "body": ""}),
            ),
            (
                "hylla_question_answer",
                json!({"question_id": question, "author": REVIEWER, "body": "\n",
                       "follow_up": {"title": "q"}}),
            ),
        ],
    );
    refused(&responses[0], "too-long", "limit is 12");
    refused(&responses[1], "too-long", "limit is 8");
    refused(&responses[2], "too-long", "limit is 20000");
    refused(&responses[3], "body-empty", "body must not be empty");
    refused(&responses[4], "body-empty", "body must not be empty");
    refused(&responses[5], "body-empty", "answer must not be empty");
    refused(&responses[6], "body-empty", "body must not be empty");

    let board = ok(config, "hylla_board_get", json!({"include_threads": true}));
    let cards = board["cards"].as_array().expect("cards");
    assert_eq!(cards.len(), 2, "the two valid cards only: {board}");
    let questions: Vec<&Value> = cards
        .iter()
        .flat_map(|c| c["questions"].as_array().expect("questions"))
        .collect();
    assert_eq!(questions.len(), 1, "{board}");
    assert_eq!(questions[0]["answers"], json!([]), "{board}");
}

#[test]
fn bad_card_ids_are_refused() {
    let env = env();
    let create = |card_id: &str| {
        (
            "hylla_card_create",
            json!({"card_id": card_id, "author": ORCH, "column": COLUMN, "title": "t", "body": "b"}),
        )
    };
    let responses = serve(
        &env.data_dir,
        &[],
        &[
            create("."),
            create(".."),
            create("a\u{7}b"),
            create(&"k".repeat(201)),
        ],
    );
    refused(&responses[0], "name-invalid", "\".\"");
    refused(&responses[1], "name-invalid", "\"..\"");
    refused(&responses[2], "name-invalid", "control character");
    refused(&responses[3], "too-long", "limit is 200");
    let board = ok(
        &env.data_dir,
        "hylla_board_get",
        json!({"include_threads": true}),
    );
    assert_eq!(board["cards"], json!([]), "{board}");
}

#[test]
fn malformed_ref_paths_and_repeated_or_foreign_refs_are_refused() {
    let env = env();
    let config = env.data_dir.as_path();
    let card = ok(
        config,
        "hylla_card_create",
        json!({"card_id": CARD, "author": ORCH, "column": COLUMN, "title": "t", "body": "b"}),
    );
    let card_node = text(&card["node_id"]).to_owned();
    let path = |p: &str| json!([{"artifact_id": "hylla", "branch": "main", "path_id": p}]);
    let ask = |refs: Value, work_refs: Value| {
        (
            "hylla_question_ask",
            json!({"card_id": CARD, "author": ORCH, "title": "q", "body": "b",
                   "refs": refs, "work_refs": work_refs}),
        )
    };
    let one = json!({"artifact_id": "hylla", "branch": "main", "uuid": UUID_REF});
    let responses = serve(
        config,
        &[],
        &[
            ask(path("hylla@main/a/../b"), json!([])),
            ask(path("hylla@main//b"), json!([])),
            ask(path("hylla@main/a/"), json!([])),
            ask(path("hylla@main"), json!([])),
            ask(json!([one, one]), json!([])),
            ask(json!([]), json!([card_node, card_node])),
            ask(json!([]), json!(["hylla@main/crates/x.rs"])),
        ],
    );
    refused(&responses[0], "ref-invalid", "`..` segment");
    refused(&responses[1], "ref-invalid", "empty segment");
    refused(&responses[2], "ref-invalid", "empty segment");
    refused(&responses[3], "ref-invalid", "not a node under");
    refused(&responses[4], "ref-invalid", "listed twice");
    refused(&responses[5], "ref-invalid", "listed twice");
    refused(&responses[6], "ref-invalid", "not a work node id");
    let board = ok(config, "hylla_board_get", json!({"include_threads": true}));
    assert_eq!(board["cards"][0]["questions"], json!([]), "{board}");
}

/// Question ids are random uuids, so id order would shuffle them; the board
/// lists them in the order they were asked.
#[test]
fn the_board_lists_questions_in_the_order_they_were_asked() {
    let env = env();
    let config = env.data_dir.as_path();
    ok(
        config,
        "hylla_card_create",
        json!({"card_id": CARD, "author": ORCH, "column": COLUMN, "title": "t", "body": "b"}),
    );
    let asked: Vec<String> = (0..6)
        .map(|i| {
            let out = ok(
                config,
                "hylla_question_ask",
                json!({"card_id": CARD, "author": ORCH, "title": format!("q{i}"), "body": "b"}),
            );
            text(&out["node_id"]).to_owned()
        })
        .collect();
    let board = ok(config, "hylla_board_get", json!({"include_threads": true}));
    let listed: Vec<String> = board["cards"][0]["questions"]
        .as_array()
        .expect("questions")
        .iter()
        .map(|q| text(&q["node_id"]).to_owned())
        .collect();
    assert_eq!(listed, asked, "{board}");
}

/// A serve whose notify sink is the recording fixture at `base`.
fn env_notifying(base: &str, enabled: bool) -> Env {
    env_notifying_at("state", base, enabled)
}

/// [`env_notifying`] under a root whose leaf is `leaf`.
fn env_notifying_at(leaf: &str, base: &str, enabled: bool) -> Env {
    let env = env_at(leaf);
    settings_rows::settings_set(
        &env.data_dir,
        "notify",
        &json!({"enabled": enabled, "kind": "ntfy", "url": format!("{base}/hylla-q"),
                "timeout_ms": 5000, "connect_timeout_ms": 5000})
        .to_string(),
    );
    env
}

/// Posts the card, asks `TITLE`, then raises a follow-up titled `follow`;
/// returns both responses' `notify` objects and the two question ids.
fn ask_and_follow_up(config: &Path, follow: &str) -> (Value, Value, String, String) {
    ok(
        config,
        "hylla_card_create",
        json!({"card_id": CARD, "author": ORCH, "column": COLUMN, "title": "t", "body": "b"}),
    );
    let asked = ok(
        config,
        "hylla_question_ask",
        json!({"card_id": CARD, "author": ORCH, "title": TITLE, "body": BODY}),
    );
    let question = text(&asked["node_id"]).to_owned();
    let followed = ok(
        config,
        "hylla_question_answer",
        json!({"question_id": question, "author": REVIEWER, "body": "which lane?",
               "follow_up": {"title": follow}}),
    );
    let follow_id = text(&followed["node_id"]).to_owned();
    (
        asked["notify"].clone(),
        followed["notify"].clone(),
        question,
        follow_id,
    )
}

#[test]
fn an_enabled_sink_gets_one_post_per_question_carrying_only_its_title() {
    let (base, log) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let env = env_notifying(&base, true);

    let (asked, followed, _, _) = ask_and_follow_up(&env.data_dir, "Run cards too?");

    assert_eq!(asked, json!({"status": "sent"}));
    assert_eq!(followed, json!({"status": "sent"}));
    let seen = log.lock().expect("log");
    assert_eq!(seen.len(), 2, "one POST per question: {seen:?}");
    for (req, title) in seen.iter().zip([TITLE, "Run cards too?"]) {
        assert!(
            req.request_line.starts_with("POST /hylla-q "),
            "{}",
            req.request_line
        );
        assert_eq!(String::from_utf8(req.body.clone()).expect("utf8"), title);
    }
}

/// `application/x-www-form-urlencoded`, the encoding a URL query pair takes.
fn form_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                (b as char).to_string()
            }
            b' ' => "+".to_owned(),
            other => format!("%{other:02X}"),
        })
        .collect()
}

/// The tap target follows the ROOT the question was written to; this test's `hylla` is a debug
/// build. The installed app's root opens the stable phone app; a `-dev` root's push has none.
#[test]
fn only_the_stable_root_links_the_phone_app() {
    for (leaf, scheme) in [("io.hylla.app", Some("hylla")), ("io.hylla.app-dev", None)] {
        let (base, log) =
            hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
        let env = env_notifying_at(leaf, &base, true);

        let (_, _, question, follow_id) = ask_and_follow_up(&env.data_dir, "Run cards too?");

        let seen = log.lock().expect("log");
        let clicks: Vec<Vec<String>> = seen
            .iter()
            .map(|r| {
                r.header_values("click")
                    .into_iter()
                    .map(str::to_owned)
                    .collect()
            })
            .collect();
        let link = |id: &str| scheme.map(|s| format!("{s}://question?id={}", form_encode(id)));
        let want: Vec<Vec<String>> = [&question, &follow_id]
            .iter()
            .map(|id| link(id.as_str()).into_iter().collect())
            .collect();
        assert_eq!(clicks, want, "{leaf}");
    }
}

#[test]
fn a_disabled_sink_gets_no_request_and_says_disabled() {
    let (base, log) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let env = env_notifying(&base, false);

    let (asked, followed, _, _) = ask_and_follow_up(&env.data_dir, "Run cards too?");

    assert_eq!(asked, json!({"status": "disabled"}));
    assert_eq!(followed, json!({"status": "disabled"}));
    assert!(log.lock().expect("log").is_empty());
}

/// Writes the notices row the way the desktop app does, through `settings.db`
/// itself: no CLI verb declares it.
fn set_notices(data_dir: &Path, notices: &hylla_settings::Notices) {
    let path = data_dir.join("settings.db");
    let path = path.to_str().expect("utf8 data dir").to_owned();
    tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(async {
            let db = hylla_settings::SettingsDb::open(&path)
                .await
                .expect("open settings.db");
            db.notices_set(notices).await.expect("write notices");
        });
}

/// The developer's phone choice outranks an enabled sink: with phone questions
/// off, nothing is sent and the call says so. With it on again, the same serve
/// root sends, so the choice is read per question rather than at startup.
#[test]
fn phone_questions_turned_off_send_nothing_and_say_off() {
    let (base, log) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let env = env_notifying(&base, true);
    let shipped = hylla_settings::shipped_notices().expect("seed");
    let off = hylla_settings::Notices {
        phone: hylla_settings::DeviceNotices {
            question: false,
            ..shipped.phone
        },
        ..shipped
    };
    set_notices(&env.data_dir, &off);

    let (asked, followed, _, _) = ask_and_follow_up(&env.data_dir, "Run cards too?");

    assert_eq!(asked, json!({"status": "off"}));
    assert_eq!(followed, json!({"status": "off"}));
    assert!(log.lock().expect("log").is_empty());

    set_notices(&env.data_dir, &shipped);
    let asked = ok(
        &env.data_dir,
        "hylla_question_ask",
        json!({"card_id": CARD, "author": ORCH, "title": TITLE, "body": BODY}),
    );
    assert_eq!(asked["notify"], json!({"status": "sent"}));
    assert_eq!(log.lock().expect("log").len(), 1);
}

/// A removed notices row is a choice nobody can read, so the push is refused
/// loudly rather than sent by default, and the question stays on the board.
#[test]
fn a_removed_notices_row_sends_nothing_and_says_why() {
    let (base, log) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let env = env_notifying(&base, true);
    let path = env.data_dir.join("settings.db");
    let path = path.to_str().expect("utf8 data dir").to_owned();
    tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(async {
            let db = hylla_settings::SettingsDb::open(&path)
                .await
                .expect("open settings.db");
            // Seeded first, so the removal is the developer's and serve keeps it.
            db.seed_default_notices().await.expect("seed");
            assert!(
                db.setting_delete(hylla_settings::NOTICES_KEY)
                    .await
                    .expect("remove")
            );
        });

    let (asked, followed, question, _) = ask_and_follow_up(&env.data_dir, "Run cards too?");

    for notify in [&asked, &followed] {
        assert_eq!(notify["status"], json!("failed"), "{notify}");
        assert!(
            text(&notify["error"]).contains(hylla_settings::NOTICES_KEY),
            "the failure names the missing setting: {notify}"
        );
    }
    assert!(log.lock().expect("log").is_empty());
    let board = ok(
        &env.data_dir,
        "hylla_board_get",
        json!({"include_threads": true}),
    );
    assert_eq!(
        board["cards"][0]["questions"][0]["node_id"],
        json!(question),
        "{board}"
    );
}

/// The question is written before the push, so a sink that refuses leaves the
/// question on the board and says why the push failed.
#[test]
fn a_failing_sink_keeps_the_question_and_reports_the_failure() {
    let (base, log) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(500, Vec::new());
    let env = env_notifying(&base, true);

    let (asked, followed, question, follow_id) = ask_and_follow_up(&env.data_dir, "Run cards too?");

    for notify in [&asked, &followed] {
        assert_eq!(notify["status"], json!("failed"), "{notify}");
        assert!(
            text(&notify["error"]).contains("HTTP 500"),
            "the failure names why: {notify}"
        );
    }
    assert_eq!(log.lock().expect("log").len(), 2);
    let board = ok(
        &env.data_dir,
        "hylla_board_get",
        json!({"include_threads": true}),
    );
    let ids: Vec<&Value> = board["cards"][0]["questions"]
        .as_array()
        .expect("questions")
        .iter()
        .map(|q| &q["node_id"])
        .collect();
    assert_eq!(ids, [&json!(question), &json!(follow_id)], "{board}");
}

/// The questions in `data_dir`'s `work.db` that cover `terminal`'s wait, read
/// the way the desktop reads them.
fn open_from(data_dir: &Path, terminal: &str) -> Vec<String> {
    let data_dir = camino::Utf8Path::from_path(data_dir).expect("utf8 data dir");
    tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(async {
            let mut cascade = hylla_config::Cascade::new();
            hylla_config::push_shipped_defaults(&mut cascade).expect("shipped definitions");
            cascade.push(
                hylla_config::Layer::defaults(&format!("data_dir = {:?}\n", data_dir.as_str()))
                    .expect("data dir layer"),
            );
            let dirs = hylla_config::resolve_data_dirs(&cascade, None).expect("data dirs");
            let work = hylla_work::WorkGraph::open_at(&dirs.work_db().path, &cascade)
                .await
                .expect("work.db");
            work.questions_covering(terminal)
                .await
                .expect("read")
                .iter()
                .map(ToString::to_string)
                .collect()
        })
}

const TERMINAL: &str = "0b6f2d1e-58c4-4a57-9d3e-7f1c2a9b4e60.7";

/// A serve started in one of the app's terminals names it on every question
/// it raises, a follow-up included; one started outside any names none.
#[test]
fn a_serve_in_an_app_terminal_names_it_on_each_question_it_raises() {
    let (base, _) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let env = env_notifying(&base, true);
    let config = env.data_dir.as_path();
    let in_terminal = [(hylla_config::TERMINAL_IDENTITY_VAR, TERMINAL)];
    let card = ok(
        config,
        "hylla_card_create",
        json!({"card_id": CARD, "author": ORCH, "column": COLUMN, "title": "Board columns",
               "body": "Decide the review column."}),
    );
    assert_eq!(card["card_id"], json!(CARD), "{card}");
    let outside = ok(
        config,
        "hylla_question_ask",
        json!({"card_id": CARD, "author": ORCH, "title": "Outside?", "body": "Asked outside."}),
    );
    let asked = ok_with(
        config,
        &in_terminal,
        "hylla_question_ask",
        json!({"card_id": CARD, "author": ORCH, "title": TITLE, "body": BODY}),
    );
    let question = text(&asked["node_id"]).to_owned();
    let followed = ok_with(
        config,
        &in_terminal,
        "hylla_question_answer",
        json!({"question_id": text(&outside["node_id"]), "author": REVIEWER,
               "body": "Which board?", "follow_up": {"title": "Which board?"}}),
    );
    let follow_up = text(&followed["node_id"]).to_owned();

    let mut want = vec![question.clone(), follow_up];
    want.sort();
    assert_eq!(open_from(config, TERMINAL), want);

    person::answer(config, &question, "the left one");
    assert_eq!(
        open_from(config, TERMINAL),
        want[..]
            .iter()
            .filter(|id| **id != question)
            .cloned()
            .collect::<Vec<_>>(),
        "an answered question still names its terminal as waiting"
    );
}

/// Asks one question from [`TERMINAL`] on a fresh card; returns the call's
/// `notify` object and the question's id.
fn ask_in_terminal(config: &Path) -> (Value, String) {
    ok(
        config,
        "hylla_card_create",
        json!({"card_id": CARD, "author": ORCH, "column": COLUMN, "title": "t", "body": "b"}),
    );
    let asked = ok_with(
        config,
        &[(hylla_config::TERMINAL_IDENTITY_VAR, TERMINAL)],
        "hylla_question_ask",
        json!({"card_id": CARD, "author": ORCH, "title": TITLE, "body": BODY}),
    );
    (asked["notify"].clone(), text(&asked["node_id"]).to_owned())
}

/// A question covers its terminal's idle wait only once its push reached the
/// sink: the person heard about it, so a second push would say it twice.
#[test]
fn a_question_whose_push_went_out_covers_its_terminal() {
    let (base, log) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let env = env_notifying(&base, true);

    let (notify, question) = ask_in_terminal(&env.data_dir);

    assert_eq!(notify, json!({"status": "sent"}));
    assert_eq!(log.lock().expect("log").len(), 1);
    assert_eq!(open_from(&env.data_dir, TERMINAL), vec![question]);
}

/// With phone questions turned off nothing reached the person, so the
/// question covers nothing and the terminal's own wait must still be pushed.
#[test]
fn a_question_with_phone_questions_off_covers_nothing() {
    let (base, log) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let env = env_notifying(&base, true);
    let shipped = hylla_settings::shipped_notices().expect("seed");
    set_notices(
        &env.data_dir,
        &hylla_settings::Notices {
            phone: hylla_settings::DeviceNotices {
                question: false,
                ..shipped.phone
            },
            ..shipped
        },
    );

    let (notify, _) = ask_in_terminal(&env.data_dir);

    assert_eq!(notify, json!({"status": "off"}));
    assert!(log.lock().expect("log").is_empty());
    assert_eq!(open_from(&env.data_dir, TERMINAL), Vec::<String>::new());
}

/// A push the sink refused, a declared-off sink, and a missing Notices row
/// each told nobody, so none of those questions covers its terminal.
#[test]
fn a_question_whose_push_failed_or_was_not_sent_covers_nothing() {
    let (failing, _) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(500, Vec::new());
    let refused = env_notifying(&failing, true);
    let (notify, _) = ask_in_terminal(&refused.data_dir);
    assert_eq!(notify["status"], json!("failed"), "{notify}");
    assert_eq!(open_from(&refused.data_dir, TERMINAL), Vec::<String>::new());

    let (base, _) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let disabled = env_notifying(&base, false);
    let (notify, _) = ask_in_terminal(&disabled.data_dir);
    assert_eq!(notify, json!({"status": "disabled"}));
    assert_eq!(
        open_from(&disabled.data_dir, TERMINAL),
        Vec::<String>::new()
    );

    let missing = env_notifying(&base, true);
    let path = missing.data_dir.join("settings.db");
    let path = path.to_str().expect("utf8 data dir").to_owned();
    tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(async {
            let db = hylla_settings::SettingsDb::open(&path)
                .await
                .expect("open settings.db");
            db.seed_default_notices().await.expect("seed");
            assert!(
                db.setting_delete(hylla_settings::NOTICES_KEY)
                    .await
                    .expect("remove")
            );
        });
    let (notify, _) = ask_in_terminal(&missing.data_dir);
    assert_eq!(notify["status"], json!("failed"), "{notify}");
    assert_eq!(open_from(&missing.data_dir, TERMINAL), Vec::<String>::new());
}

/// A terminal name the app could never have written refuses startup by name.
#[test]
fn a_terminal_name_the_app_never_writes_refuses_serve_startup() {
    let env = env();
    let output = settings_rows::hylla(&env.data_dir)
        .arg("serve")
        .env(hylla_config::TERMINAL_IDENTITY_VAR, "not a name")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("run serve");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "serve must refuse: {stderr}");
    assert!(
        stderr.contains(hylla_config::TERMINAL_IDENTITY_VAR),
        "{stderr}"
    );
}

/// `settings set` refuses an incomplete sink, so the incomplete declaration
/// arrives by env, the other layer serve reads.
#[test]
fn an_undeclarable_sink_refuses_serve_startup() {
    let env = env();
    let output = settings_rows::hylla(&env.data_dir)
        .arg("serve")
        .env("HYLLA_NOTIFY__ENABLED", "true")
        .env("HYLLA_NOTIFY__KIND", "ntfy")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("run serve");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "serve must refuse: {stderr}");
    assert!(stderr.contains("notify"), "{stderr}");
}
