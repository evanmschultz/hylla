//! Integration test: through the real binary, an agent's comment, outcome and
//! pinned question are held to the declared body limit on every route that
//! writes one, single and batched: one character over is refused by name
//! before anything is written, and exactly the limit lands. The person's own
//! writes are never cut: a comment the person stored far over the limit
//! reads back whole, and a long card of theirs still moves into the column
//! that asks. An agent's card edit keeps its limit.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde_json::{Value, json};

mod settings_rows;

const ORCH: &str = "orchestrator";
const AGENT: &str = "builder";
const CARD: &str = "limits";
const CLIENT_NAME: &str = "board-note-limits-test";
const LIMIT: usize = 20;
const LIMIT_VAR: (&str, &str) = ("HYLLA_WORK__LIMITS__BODY_MAX_CHARS", "20");
const NEEDS_YOU: &str = "waiting_on_human";

struct Env {
    _dir: tempfile::TempDir,
    data_dir: PathBuf,
}

fn env() -> Env {
    let dir = tempfile::tempdir().expect("tempdir");
    let data_dir = dir.path().join("state");
    std::fs::create_dir_all(&data_dir).expect("data dir");
    Env {
        _dir: dir,
        data_dir,
    }
}

/// One serve session under `vars`, pinned by `pin`, running `calls`; returns
/// each response. Calls in one session may run concurrently, so only
/// independent calls share one.
fn serve(
    data_dir: &Path,
    vars: &[(&str, &str)],
    pin: &[&str],
    calls: &[(&str, Value)],
) -> Vec<Value> {
    let mut child = settings_rows::hylla(data_dir)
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
        stdin.flush().expect("flush");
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

fn ok(data_dir: &Path, vars: &[(&str, &str)], name: &str, args: Value) -> Value {
    let response = serve(data_dir, vars, &[], &[(name, args)]).remove(0);
    assert!(response.get("error").is_none(), "{name}: {response}");
    response["result"]["structuredContent"].clone()
}

/// The refusal a body one character over the limit meets: `too-long`, naming
/// the body field and its length.
fn too_long(response: &Value) -> &Value {
    let error = response
        .get("error")
        .unwrap_or_else(|| panic!("must be refused as too-long: {response}"));
    assert_eq!(error["data"]["hylla_error"], json!("too-long"), "{error}");
    assert_eq!(error["data"]["field"], json!("body"), "{error}");
    let over = format!("body is {} characters", LIMIT + 1);
    assert!(
        error["message"].as_str().is_some_and(|m| m.contains(&over)),
        "names the length: {error}"
    );
    error
}

fn landed(response: &Value) {
    assert!(response.get("error").is_none(), "must land: {response}");
}

fn card_get(data_dir: &Path, key: &str) -> Value {
    ok(data_dir, &[], "hylla_card_get", json!({"card_id": key}))
}

/// How many comments, questions and outcomes hang on `key`.
fn thread(data_dir: &Path, key: &str) -> (usize, usize, usize) {
    let card = card_get(data_dir, key);
    let n = |list: &str| card[list].as_array().expect(list).len();
    (n("comments"), n("questions"), n("outcomes"))
}

fn create(data_dir: &Path, key: &str) {
    ok(
        data_dir,
        &[],
        "hylla_card_create",
        json!({"card_id": key, "author": ORCH, "column": "backlog", "title": key,
               "body": "b"}),
    );
}

/// Opens the data root's `work.db` and `settings.db` the way the desktop does
/// and runs `f` as the person.
fn as_person<T>(
    data_dir: &Path,
    f: impl AsyncFnOnce(&hylla_work::WorkGraph, &hylla_settings::SettingsDb) -> T,
) -> T {
    tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(async {
            let mut cascade = hylla_config::Cascade::new();
            cascade.push(
                hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML)
                    .expect("shipped definition"),
            );
            cascade.push(hylla_config::Layer::from_pairs(std::iter::once((
                "HYLLA_DATA_DIR".to_owned(),
                data_dir.to_str().expect("utf8").to_owned(),
            ))));
            let dirs = hylla_config::resolve_data_dirs(&cascade, None).expect("data dirs");
            let settings = hylla_settings::SettingsDb::open(&dirs.settings_db.path)
                .await
                .expect("settings.db");
            let work = hylla_work::WorkGraph::open(&dirs, &cascade)
                .await
                .expect("work.db");
            f(&work, &settings).await
        })
}

fn person() -> hylla_work::Author {
    hylla_work::Author::new(hylla_work::DEVELOPER).expect("the person")
}

/// Every route an agent writes a comment, outcome or pinned question through
/// refuses a body one character over the declared limit, before anything is
/// written; a batch holding one such item writes none of its items.
#[test]
fn an_agent_note_over_the_body_limit_is_refused_on_every_route_with_nothing_written() {
    let env = env();
    let data = env.data_dir.as_path();
    create(data, CARD);
    let over = "x".repeat(LIMIT + 1);
    let fine = "fits";

    let orch = serve(
        data,
        &[LIMIT_VAR],
        &[],
        &[
            (
                "hylla_card_comment",
                json!({"card_key": CARD, "author": ORCH, "body": over, "notify": false}),
            ),
            (
                "hylla_card_outcome",
                json!({"card_key": CARD, "author": ORCH, "body": over}),
            ),
            (
                "hylla_board_batch",
                json!({"author": ORCH, "items": [
                    {"op": "comment", "card_key": CARD, "body": fine},
                    {"op": "comment", "card_key": CARD, "body": over},
                ]}),
            ),
            (
                "hylla_board_batch",
                json!({"author": ORCH, "items": [
                    {"op": "outcome", "card_key": CARD, "body": fine},
                    {"op": "outcome", "card_key": CARD, "body": over},
                ]}),
            ),
        ],
    );
    too_long(&orch[0]);
    too_long(&orch[1]);
    for batch in &orch[2..] {
        assert_eq!(too_long(batch)["data"]["batch_index"], json!(1), "{batch}");
    }

    let pin = ["--card-id", CARD, "--agent-id", AGENT];
    let pinned = |body: &str| json!({"card_id": CARD, "agent_id": AGENT, "body": body});
    let agent = serve(
        data,
        &[LIMIT_VAR],
        &pin,
        &[
            ("hylla_card_comment", pinned(&over)),
            ("hylla_card_outcome", pinned(&over)),
            ("hylla_card_ask", pinned(&over)),
            (
                "hylla_card_batch",
                json!({"card_id": CARD, "agent_id": AGENT, "items": [
                    {"op": "comment", "body": fine},
                    {"op": "ask", "body": fine},
                    {"op": "comment", "body": over},
                ]}),
            ),
            (
                "hylla_card_batch",
                json!({"card_id": CARD, "agent_id": AGENT, "items": [
                    {"op": "outcome", "body": fine},
                    {"op": "ask", "body": over},
                ]}),
            ),
            (
                "hylla_card_batch",
                json!({"card_id": CARD, "agent_id": AGENT, "items": [
                    {"op": "outcome", "body": over},
                ]}),
            ),
        ],
    );
    for response in &agent[..3] {
        too_long(response);
    }
    assert_eq!(too_long(&agent[3])["data"]["batch_index"], json!(2));
    assert_eq!(too_long(&agent[4])["data"]["batch_index"], json!(1));
    assert_eq!(too_long(&agent[5])["data"]["batch_index"], json!(0));

    assert_eq!(thread(data, CARD), (0, 0, 0), "nothing was written");
}

/// A body of exactly the declared limit lands on every agent route.
#[test]
fn an_agent_note_at_exactly_the_body_limit_lands_on_every_route() {
    let env = env();
    let data = env.data_dir.as_path();
    create(data, CARD);
    let exact = "x".repeat(LIMIT);

    let orch = serve(
        data,
        &[LIMIT_VAR],
        &[],
        &[
            (
                "hylla_card_comment",
                json!({"card_key": CARD, "author": ORCH, "body": exact, "notify": false}),
            ),
            (
                "hylla_card_outcome",
                json!({"card_key": CARD, "author": ORCH, "body": exact}),
            ),
            (
                "hylla_board_batch",
                json!({"author": ORCH, "items": [
                    {"op": "comment", "card_key": CARD, "body": exact},
                    {"op": "outcome", "card_key": CARD, "body": exact},
                ]}),
            ),
        ],
    );
    orch.iter().for_each(landed);

    let pin = ["--card-id", CARD, "--agent-id", AGENT];
    let pinned = json!({"card_id": CARD, "agent_id": AGENT, "body": exact});
    let agent = serve(
        data,
        &[LIMIT_VAR],
        &pin,
        &[
            ("hylla_card_comment", pinned.clone()),
            ("hylla_card_outcome", pinned.clone()),
            ("hylla_card_ask", pinned),
            (
                "hylla_card_batch",
                json!({"card_id": CARD, "agent_id": AGENT, "items": [
                    {"op": "comment", "body": exact},
                    {"op": "ask", "body": exact},
                    {"op": "outcome", "body": exact},
                ]}),
            ),
        ],
    );
    agent.iter().for_each(landed);

    assert_eq!(thread(data, CARD), (4, 2, 4));
    let card = card_get(data, CARD);
    for list in ["comments", "questions", "outcomes"] {
        for item in card[list].as_array().expect(list) {
            assert_eq!(item["body"], json!(exact), "{item}");
        }
    }
}

/// A comment the person stored far over the agent limit reads back whole to
/// an agent's serve under that limit: the limit refuses writes, never cuts a
/// read.
#[test]
fn a_persons_comment_over_the_limit_reads_back_whole() {
    let env = env();
    let data = env.data_dir.as_path();
    create(data, CARD);
    let long = "p".repeat(60_000);
    as_person(data, async |work, settings| {
        let card = work
            .id_for(hylla_work::WorkNodeKind::Card, CARD)
            .expect("card id");
        hylla_fe_api::card_write::card_comment(
            work,
            settings,
            &person(),
            hylla_fe_api::dto::CardCommentRequest {
                card_id: card.to_string(),
                key: "long-comment".to_owned(),
                text: long.clone(),
                to: Some(vec![ORCH.to_owned()]),
                attachments: Vec::new(),
                markups: Vec::new(),
                label: None,
                links: Vec::new(),
            },
        )
        .await
        .expect("the person's long comment lands");
    });
    let read = ok(
        data,
        &[LIMIT_VAR],
        "hylla_card_get",
        json!({"card_id": CARD}),
    );
    let comments = read["comments"].as_array().expect("comments");
    assert_eq!(comments.len(), 1, "{read}");
    let body = comments[0]["body"].as_str().expect("body");
    assert_eq!(body.chars().count(), 60_000);
    assert_eq!(body, long);
}

/// The person's card, written far over the declared body limit, moves into a
/// column that asks under the shipped limits: the question carries the
/// card's whole text.
#[test]
fn a_persons_long_card_moves_into_the_column_that_asks_whole() {
    let env = env();
    let data = env.data_dir.as_path();
    // The first serve seeds the board's columns the person's card goes in.
    create(data, "seed");
    let long = "q".repeat(60_000);
    let key = "persons-long";
    as_person(data, async |work, settings| {
        hylla_fe_api::card_write::card_create(
            work,
            settings,
            &person(),
            hylla_fe_api::dto::CardCreateRequest {
                key: key.to_owned(),
                title: "A long card".to_owned(),
                body: long.clone(),
                column: "backlog".to_owned(),
                to: Some(vec![ORCH.to_owned()]),
                attachments: Vec::new(),
                links: Vec::new(),
            },
        )
        .await
        .expect("the person's long card lands");
    });
    let moved = ok(
        data,
        &[],
        "hylla_card_move",
        json!({"card_key": key, "author": ORCH, "column": NEEDS_YOU}),
    );
    assert_eq!(moved["column"], json!(NEEDS_YOU), "{moved}");
    assert_eq!(moved["needs_you"]["raised"], json!(true), "{moved}");
    let card = card_get(data, key);
    let questions = card["questions"].as_array().expect("questions");
    assert_eq!(questions.len(), 1, "{card}");
    let body = questions[0]["body"].as_str().expect("body");
    assert_eq!(body.chars().count(), 60_000);
    assert_eq!(body, long);
}

/// An agent's card edit keeps the declared body limit: one character over is
/// refused and the card keeps its text; exactly the limit lands.
#[test]
fn an_agent_card_edit_over_the_body_limit_is_still_refused() {
    let env = env();
    let data = env.data_dir.as_path();
    create(data, CARD);
    let refused = serve(
        data,
        &[LIMIT_VAR],
        &[],
        &[(
            "hylla_card_edit",
            json!({"card_key": CARD, "author": ORCH, "body": "x".repeat(LIMIT + 1)}),
        )],
    )
    .remove(0);
    too_long(&refused);
    assert_eq!(card_get(data, CARD)["body"], json!("b"), "the text is kept");
    let exact = "x".repeat(LIMIT);
    ok(
        data,
        &[LIMIT_VAR],
        "hylla_card_edit",
        json!({"card_key": CARD, "author": ORCH, "body": exact}),
    );
    assert_eq!(card_get(data, CARD)["body"], json!(exact));
}
