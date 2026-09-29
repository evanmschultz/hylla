//! Integration test: through the real binary, the orchestrator moves a card
//! between declared columns, archives, unarchives and deletes it, and creates a
//! card under a parent. A card-pinned agent serve reaches none of the board
//! writes, not even for its own card, and is never offered one.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde_json::{Value, json};

mod settings_rows;

const ORCH: &str = "orchestrator";
const BOARD_STATE_WRITES: [&str; 4] = [
    "hylla_card_move",
    "hylla_card_archive",
    "hylla_card_unarchive",
    "hylla_card_delete",
];

struct Env {
    _dir: tempfile::TempDir,
    data_dir: PathBuf,
}

/// A data root declared through `hylla settings set` alone.
fn env() -> Env {
    let dir = tempfile::tempdir().expect("tempdir");
    let data_dir = dir.path().join("state");
    std::fs::create_dir_all(&data_dir).expect("data dir");
    // No call here embeds; the declaration only lets serve start.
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
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-11-25", "capabilities": {},
                "clientInfo": {"name": "board-move-archive-test", "version": "0.1.0"}}})
        )
        .expect("initialize");
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
        )
        .expect("initialized");
        for (i, (name, args)) in calls.iter().enumerate() {
            let method = if *name == "tools/list" {
                json!({"jsonrpc": "2.0", "id": i + 2, "method": "tools/list", "params": {}})
            } else {
                json!({"jsonrpc": "2.0", "id": i + 2, "method": "tools/call",
                    "params": {"name": name, "arguments": args}})
            };
            writeln!(stdin, "{method}").expect("call");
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

/// One call on its own unpinned serve, which must succeed.
fn ok(data_dir: &Path, name: &str, args: Value) -> Value {
    let response = serve(data_dir, &[], &[(name, args)]).remove(0);
    assert!(response.get("error").is_none(), "{name}: {response}");
    response["result"]["structuredContent"].clone()
}

fn refused(response: &Value, code: &str) {
    let error = response
        .get("error")
        .unwrap_or_else(|| panic!("must be refused with {code}: {response}"));
    assert_eq!(error["data"]["hylla_error"], json!(code), "{error}");
}

fn board(data_dir: &Path, include_archived: bool) -> Vec<Value> {
    ok(
        data_dir,
        "hylla_board_get",
        json!({"include_archived": include_archived}),
    )["cards"]
        .as_array()
        .expect("cards")
        .clone()
}

fn card<'a>(cards: &'a [Value], key: &str) -> Option<&'a Value> {
    cards.iter().find(|c| c["card_id"] == json!(key))
}

/// `hylla_card_delete` arguments naming the card and its thread as a board
/// read returns them now.
fn delete_args(data_dir: &Path, key: &str) -> Value {
    let cards = board(data_dir, true);
    let read = card(&cards, key).unwrap_or_else(|| panic!("{key} on the board"));
    let ids = |field: &str| {
        read[field]
            .as_array()
            .expect("thread entries")
            .iter()
            .map(|entry| entry["node_id"].clone())
            .collect::<Vec<_>>()
    };
    let mut thread = ids("comments");
    thread.extend(ids("outcomes"));
    for question in read["questions"].as_array().expect("questions") {
        thread.push(question["node_id"].clone());
        for answer in question["answers"].as_array().expect("answers") {
            thread.push(answer["node_id"].clone());
        }
    }
    json!({"card_key": key, "version": read["version"], "thread": thread})
}

fn create(data_dir: &Path, key: &str, parent: Option<&str>) -> Value {
    let mut args = json!({
        "card_id": key, "author": ORCH, "column": "backlog", "title": key, "body": "b",
    });
    if let Some(parent) = parent {
        args["parent_card_id"] = json!(parent);
    }
    ok(data_dir, "hylla_card_create", args)
}

#[test]
fn the_board_writes_are_listed_with_their_generated_docs() {
    let env = env();
    let listed = serve(&env.data_dir, &[], &[("tools/list", json!({}))]).remove(0);
    let tools = listed["result"]["tools"].as_array().expect("tools");
    for name in BOARD_STATE_WRITES {
        let tool = tools
            .iter()
            .find(|t| t["name"] == json!(name))
            .unwrap_or_else(|| panic!("{name} not listed"));
        let spec = hylla_mcp::registry::find(name).expect("registered");
        assert_eq!(tool["description"], json!(spec.summary), "{name}");
        let props = tool["inputSchema"]["properties"]
            .as_object()
            .expect("props");
        assert!(
            props.contains_key("card_key") && !props.contains_key("card_id"),
            "{name} names its card card_key, so a lagom ceiling keeps it with no card pin"
        );
    }
}

#[test]
fn a_card_moves_only_to_a_declared_column() {
    let env = env();
    create(&env.data_dir, "mv", None);
    let moved = ok(
        &env.data_dir,
        "hylla_card_move",
        json!({"card_key": "mv", "author": ORCH, "column": "ready"}),
    );
    assert_eq!(moved["column"], json!("ready"), "{moved}");
    assert_eq!(moved["archived"], json!(false), "{moved}");

    let bad = serve(
        &env.data_dir,
        &[],
        &[(
            "hylla_card_move",
            json!({"card_key": "mv", "author": ORCH, "column": "nowhere"}),
        )],
    );
    refused(&bad[0], "column-undeclared");
    let missing = serve(
        &env.data_dir,
        &[],
        &[(
            "hylla_card_move",
            json!({"card_key": "ghost", "author": ORCH, "column": "ready"}),
        )],
    );
    refused(&missing[0], "card-not-found");
    let cards = board(&env.data_dir, false);
    assert_eq!(
        card(&cards, "mv").expect("mv")["column"],
        json!("ready"),
        "a refused move writes nothing"
    );
}

#[test]
fn archive_hides_a_card_keeps_its_thread_and_unarchive_brings_it_back() {
    let env = env();
    create(&env.data_dir, "old", None);
    ok(
        &env.data_dir,
        "hylla_question_ask",
        json!({"card_id": "old", "author": ORCH, "title": "Still needed?", "body": "b"}),
    );
    let archived = ok(
        &env.data_dir,
        "hylla_card_archive",
        json!({"card_key": "old", "author": ORCH}),
    );
    assert_eq!(archived["archived"], json!(true), "{archived}");

    assert!(
        card(&board(&env.data_dir, false), "old").is_none(),
        "default read hides it"
    );
    let all = board(&env.data_dir, true);
    let kept = card(&all, "old").expect("still stored");
    assert_eq!(kept["archived"], json!(true), "{kept}");
    assert_eq!(
        kept["questions"][0]["title"],
        json!("Still needed?"),
        "{kept}"
    );

    let back = ok(
        &env.data_dir,
        "hylla_card_unarchive",
        json!({"card_key": "old", "author": ORCH}),
    );
    assert_eq!(back["archived"], json!(false), "{back}");
    let restored = board(&env.data_dir, false);
    assert_eq!(
        card(&restored, "old").expect("back")["archived"],
        json!(false)
    );
}

#[test]
fn delete_takes_a_card_and_its_thread_off_every_board_read() {
    let env = env();
    create(&env.data_dir, "gone", None);
    create(&env.data_dir, "stays", None);
    ok(
        &env.data_dir,
        "hylla_question_ask",
        json!({"card_id": "gone", "author": ORCH, "title": "Still needed?", "body": "b"}),
    );
    let read = delete_args(&env.data_dir, "gone");
    let unread = serve(
        &env.data_dir,
        &[],
        &[(
            "hylla_card_delete",
            json!({"card_key": "gone", "version": read["version"], "thread": []}),
        )],
    );
    refused(&unread[0], "drift");
    let deleted = ok(&env.data_dir, "hylla_card_delete", read.clone());
    assert_eq!(deleted["card_id"], json!("gone"), "{deleted}");
    assert_eq!(
        deleted["nodes_closed"].as_array().map(Vec::len),
        Some(2),
        "the card and its question: {deleted}"
    );

    let all = board(&env.data_dir, true);
    assert!(
        card(&all, "gone").is_none(),
        "gone from every read: {all:?}"
    );
    assert!(card(&all, "stays").is_some(), "the other card stays");

    let again = serve(&env.data_dir, &[], &[("hylla_card_delete", read)]);
    refused(&again[0], "card-not-found");
}

#[test]
fn delete_refuses_a_parent_with_a_child_and_writes_nothing() {
    let env = env();
    create(&env.data_dir, "decision", None);
    create(&env.data_dir, "lane", Some("decision"));
    let refusal = serve(
        &env.data_dir,
        &[],
        &[("hylla_card_delete", delete_args(&env.data_dir, "decision"))],
    );
    refused(&refusal[0], "still-referenced");
    let cards = board(&env.data_dir, false);
    assert!(
        card(&cards, "decision").is_some(),
        "a refusal closes nothing"
    );
    assert_eq!(
        card(&cards, "lane").expect("lane")["parent_card_id"],
        json!("decision")
    );
}

#[test]
fn a_card_names_its_parent_and_an_unknown_parent_is_refused() {
    let env = env();
    create(&env.data_dir, "decision", None);
    create(&env.data_dir, "lane", Some("decision"));
    let cards = board(&env.data_dir, false);
    assert_eq!(
        card(&cards, "lane").expect("lane")["parent_card_id"],
        json!("decision")
    );
    assert!(card(&cards, "decision").expect("decision")["parent_card_id"].is_null());

    let orphan = serve(
        &env.data_dir,
        &[],
        &[(
            "hylla_card_create",
            json!({"card_id": "orphan", "author": ORCH, "column": "backlog",
                "title": "t", "body": "b", "parent_card_id": "nobody"}),
        )],
    );
    refused(&orphan[0], "parent-not-found");
    assert!(
        card(&board(&env.data_dir, true), "orphan").is_none(),
        "writes nothing"
    );
}

#[test]
fn a_card_pinned_agent_cannot_move_archive_or_delete_even_its_own_card() {
    let env = env();
    create(&env.data_dir, "mine", None);
    let delete = delete_args(&env.data_dir, "mine");
    let pinned = serve(
        &env.data_dir,
        &["--card-id", "mine", "--agent-id", "builder"],
        &[
            (
                "hylla_card_archive",
                json!({"card_key": "mine", "author": "builder"}),
            ),
            (
                "hylla_card_move",
                json!({"card_key": "mine", "author": "builder", "column": "done"}),
            ),
            (
                "hylla_card_unarchive",
                json!({"card_key": "mine", "author": "builder"}),
            ),
            ("hylla_card_delete", delete),
        ],
    );
    for response in &pinned {
        refused(response, "board-write-forbidden");
    }
    let cards = board(&env.data_dir, true);
    let mine = card(&cards, "mine").expect("mine");
    assert_eq!(mine["archived"], json!(false), "{mine}");
    assert_eq!(mine["column"], json!("backlog"), "{mine}");
}

#[test]
fn a_card_pinned_serve_does_not_list_the_board_writes() {
    let env = env();
    create(&env.data_dir, "mine", None);
    let listed = serve(
        &env.data_dir,
        &["--card-id", "mine", "--agent-id", "builder"],
        &[("tools/list", json!({}))],
    )
    .remove(0);
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(
        names.contains(&"hylla_card_comment"),
        "the pinned serve still lists its own card tools: {names:?}"
    );
    for name in BOARD_STATE_WRITES {
        assert!(!names.contains(&name), "{name} offered to an agent");
    }
}

#[test]
fn a_blank_comment_is_refused_and_writes_nothing() {
    let env = env();
    create(&env.data_dir, "quiet", None);
    let responses = serve(
        &env.data_dir,
        &["--card-id", "quiet", "--agent-id", "builder"],
        &[
            (
                "hylla_card_comment",
                json!({"card_id": "quiet", "agent_id": "builder", "body": ""}),
            ),
            (
                "hylla_card_comment",
                json!({"card_id": "quiet", "agent_id": "builder", "body": " \n\t "}),
            ),
        ],
    );
    for response in &responses {
        refused(response, "body-empty");
    }
    let cards = board(&env.data_dir, false);
    let quiet = card(&cards, "quiet").expect("quiet");
    assert!(
        quiet["comments"].as_array().is_none_or(Vec::is_empty),
        "{quiet}"
    );
}
