//! Integration test: the narrow board reads (DL-679 item 3), through the real
//! binary over stdio on a real `work.db`.
//!
//! A child card with a thread reads alone: one entry by its id, the card
//! without its thread, or a card's children by key. No reply carries its
//! parent's, its siblings' or the rest of its thread's text, and each reply's
//! own text is asserted too, so an empty reply cannot pass. A card-pinned
//! agent reads only entries on its own card, and an entry it may not read is
//! refused exactly as an id that names nothing.
//!
//! Driven as a binary round trip because the wire is the claim: a field a
//! unit test sees can still be dropped, or leak, on the way out.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde_json::{Value, json};

mod settings_rows;

const ORCH: &str = "orchestrator";
const PARENT: &str = "np-parent";
const CHILD: &str = "np-child-a";
const SIBLING: &str = "np-child-b";
const DRAFT: &str = "np-child-draft";

/// Every body below carries a word no other body has, so a reply's text says
/// exactly which bodies it carries.
const PARENT_BODY: &str = "parentmarker: the plan, a long index of everything under it";
const PARENT_COMMENT: &str = "parentcommentmarker on the parent";
const CHILD_BODY: &str = "childmarker: the one piece this card holds";
const CHILD_COMMENTS: [&str; 3] = [
    "firstcommentmarker zebrafinch",
    "secondcommentmarker",
    "thirdcommentmarker",
];
const QUESTION_TITLE: &str = "questiontitlemarker";
const QUESTION_BODY: &str = "questionmarker: which column set?";
const ANSWER_BODY: &str = "answermarker: the declared one";
const OUTCOME_BODY: &str = "outcomemarker: done";
const SIBLING_BODY: &str = "siblingmarker: another piece";
const SIBLING_COMMENT: &str = "siblingcommentmarker";
const DRAFT_BODY: &str = "draftmarker: the person's alone";
const DRAFT_COMMENT: &str = "draftcommentmarker";

/// Every marker word, so a reply can be checked for each body it must not
/// carry.
const MARKERS: [&str; 14] = [
    "parentmarker",
    "parentcommentmarker",
    "childmarker",
    "firstcommentmarker",
    "secondcommentmarker",
    "thirdcommentmarker",
    "questiontitlemarker",
    "questionmarker",
    "answermarker",
    "outcomemarker",
    "siblingmarker",
    "siblingcommentmarker",
    "draftmarker",
    "draftcommentmarker",
];

struct Env {
    _dir: tempfile::TempDir,
    data_dir: PathBuf,
}

/// The board's thread entries, by node id.
struct Ids {
    parent_comment: String,
    child_comments: Vec<String>,
    question: String,
    answer: String,
    outcome: String,
    sibling_comment: String,
    draft_comment: String,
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
                "clientInfo": {"name": "board-narrow-read-test", "version": "0.1.0"}}})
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

/// The structured result of a call that must succeed.
fn ok(response: &Value) -> Value {
    assert!(response.get("error").is_none(), "must succeed: {response}");
    response["result"]["structuredContent"].clone()
}

fn refused(response: &Value, code: &str) {
    let error = response
        .get("error")
        .unwrap_or_else(|| panic!("must be refused with {code}: {response}"));
    assert_eq!(error["data"]["hylla_error"], json!(code), "{error}");
}

fn cli(data_dir: &Path, args: &[&str]) -> Value {
    let out = settings_rows::hylla(data_dir)
        .arg("--json")
        .arg("board")
        .args(args)
        .output()
        .expect("run hylla board");
    assert!(
        out.status.success(),
        "board {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("board JSON")
}

#[test]
fn direct_cli_moves_report_actor_and_change_without_rewriting_version_author() {
    let dir = tempfile::tempdir().expect("fresh board");
    let data = dir.path().join("state");
    for (key, writer) in [("human-card", "developer"), ("agent-card", ORCH)] {
        ok(&serve(
            &data,
            &[],
            &[(
                "hylla_card_create",
                json!({"card_id": key, "author": ORCH, "column": "backlog",
                    "title": key, "body": "move fixture"}),
            )],
        )[0]);
        // A style, not an edit: only a card's maker edits its words, and a
        // style by `writer` makes the version theirs all the same.
        cli(
            &data,
            &["card", "style", key, "--colour", "teal", "--author", writer],
        );
    }
    for (key, other, writer, mover) in [
        ("human-card", "agent-card", "developer", ORCH),
        ("agent-card", "human-card", ORCH, "developer"),
    ] {
        let history = || cli(&data, &["card", "history", key])["result"].clone();
        let before = history();
        let version = before["versions"]
            .as_array()
            .expect("versions")
            .last()
            .unwrap()["version"]
            .clone();
        for (column, position, changed, expected_author) in [
            ("backlog", None, false, writer),
            ("backlog", Some("0"), true, writer),
            ("backlog", Some("0"), false, writer),
            ("ready", None, true, mover),
            ("ready", None, false, mover),
        ] {
            // Put the other card first so position zero is a real reorder.
            if column == "backlog" && position.is_some() && changed {
                cli(
                    &data,
                    &["card", "move", other, "backlog", "--position", "0"],
                );
            }
            let prior = history();
            let mut args = vec!["card", "move", key, column, "--author", mover];
            if let Some(position) = position {
                args.extend(["--position", position]);
            }
            let reply = cli(&data, &args);
            let result = &reply["result"];
            assert_eq!(result["actor"], mover, "{reply}");
            assert_eq!(result["changed"], changed, "{reply}");
            assert_eq!(result["author"], expected_author, "{reply}");
            assert_eq!(result["column"], column);
            let after = history();
            if column == "backlog" {
                assert_eq!(result["version"], version, "reorder keeps card version");
                assert_eq!(after, before, "reorder keeps version history");
            } else if changed {
                assert_ne!(result["version"], version);
                assert_eq!(
                    after["versions"].as_array().unwrap().len(),
                    before["versions"].as_array().unwrap().len() + 1
                );
            }
            if !changed {
                assert_eq!(after, prior, "no-op writes no card version");
                assert!(reply["line"].as_str().unwrap().contains("unchanged"));
            }
            if position.is_some() {
                assert_eq!(cli(&data, &["order"])["result"]["columns"][column][0], key);
            }
        }
    }
}

/// The markers `reply` carries, as its wire text holds them.
fn markers_in(reply: &Value) -> Vec<&'static str> {
    let text = reply.to_string();
    let words: Vec<&str> = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    MARKERS.into_iter().filter(|m| words.contains(m)).collect()
}

/// Asserts `reply` carries exactly the bodies named by `markers`.
fn carries_only(reply: &Value, markers: &[&str]) {
    let mut want: Vec<&str> = markers.to_vec();
    want.sort_unstable();
    let mut got = markers_in(reply);
    got.sort_unstable();
    assert_eq!(got, want, "the reply carries other bodies: {reply}");
}

/// A parent card with a comment; two children, one with a full thread and one
/// with a comment; and a third child in the person's own column.
fn fixture() -> (Env, Ids) {
    let dir = tempfile::tempdir().expect("tempdir");
    let data_dir = dir.path().join("state");
    std::fs::create_dir_all(&data_dir).expect("data dir");
    let create = |key: &str, body: &str, parent: Option<&str>| {
        let mut args = json!({
            "card_id": key, "author": ORCH, "column": "backlog", "title": key, "body": body,
        });
        if let Some(parent) = parent {
            args["parent_card_id"] = json!(parent);
        }
        ("hylla_card_create", args)
    };
    let comment = |key: &str, body: &str| {
        (
            "hylla_card_comment",
            json!({"card_key": key, "author": ORCH, "body": body, "notify": false}),
        )
    };
    // One session per card: a session may answer its calls in any order, and
    // a child needs its parent, and the children's order is asserted.
    for (key, body, parent) in [
        (PARENT, PARENT_BODY, None),
        (CHILD, CHILD_BODY, Some(PARENT)),
        (SIBLING, SIBLING_BODY, Some(PARENT)),
        (DRAFT, DRAFT_BODY, Some(PARENT)),
    ] {
        ok(&serve(&data_dir, &[], &[create(key, body, parent)])[0]);
    }
    let mut calls = vec![
        comment(PARENT, PARENT_COMMENT),
        comment(SIBLING, SIBLING_COMMENT),
        comment(DRAFT, DRAFT_COMMENT),
    ];
    calls.extend(CHILD_COMMENTS.iter().map(|body| comment(CHILD, body)));
    calls.push((
        "hylla_question_ask",
        json!({"card_id": CHILD, "author": ORCH, "title": QUESTION_TITLE, "body": QUESTION_BODY}),
    ));
    calls.push((
        "hylla_card_outcome",
        json!({"card_key": CHILD, "author": ORCH, "body": OUTCOME_BODY}),
    ));
    let written: Vec<Value> = serve(&data_dir, &[], &calls).iter().map(ok).collect();
    let id = |i: usize| {
        written[i]["node_id"]
            .as_str()
            .unwrap_or_else(|| panic!("no node_id: {}", written[i]))
            .to_owned()
    };
    let question = id(6);
    let answered = serve(
        &data_dir,
        &[],
        &[(
            "hylla_question_answer",
            json!({"question_id": question, "author": ORCH, "body": ANSWER_BODY}),
        )],
    );
    let answer = ok(&answered[0])["node_id"]
        .as_str()
        .expect("answer id")
        .to_owned();
    cli(&data_dir, &["card", "move", DRAFT, "drafts"]);
    let ids = Ids {
        parent_comment: id(0),
        sibling_comment: id(1),
        draft_comment: id(2),
        child_comments: (3..6).map(id).collect(),
        question,
        answer,
        outcome: id(7),
    };
    (
        Env {
            _dir: dir,
            data_dir,
        },
        ids,
    )
}

fn entry(id: &str) -> (&'static str, Value) {
    ("hylla_board_entry_get", json!({"entry_id": id}))
}

fn pinned_to(card: &str) -> [&str; 4] {
    ["--card-id", card, "--agent-id", "builder"]
}

/// Each entry kind reads alone, with the key of its card; related entries
/// come by id only, so a question's reply has no answer text and an answer's
/// none of its question's.
#[test]
fn each_entry_reads_alone_with_its_card() {
    let (env, ids) = fixture();
    let replies = serve(
        &env.data_dir,
        &[],
        &[
            entry(&ids.child_comments[0]),
            entry(&ids.question),
            entry(&ids.answer),
            entry(&ids.outcome),
        ],
    );
    let comment = ok(&replies[0]);
    assert_eq!(comment["card_id"], json!(CHILD), "{comment}");
    let e = &comment["entry"];
    assert_eq!(e["node_id"], json!(ids.child_comments[0]), "{comment}");
    assert_eq!(e["kind"], json!("comment"), "{comment}");
    assert_eq!(e["author"], json!(ORCH), "{comment}");
    assert_eq!(e["body"], json!(CHILD_COMMENTS[0]), "{comment}");
    assert!(e["sent_at"].is_string(), "{comment}");
    carries_only(&comment, &["firstcommentmarker"]);

    let question = ok(&replies[1]);
    let q = &question["entry"];
    assert_eq!(question["card_id"], json!(CHILD), "{question}");
    assert_eq!(q["kind"], json!("question"), "{question}");
    assert_eq!(q["body"], json!(QUESTION_BODY), "{question}");
    assert_eq!(q["title"], json!(QUESTION_TITLE), "{question}");
    assert_eq!(q["open"], json!(false), "{question}");
    assert_eq!(q["answer_ids"], json!([ids.answer]), "{question}");
    carries_only(&question, &["questionmarker", "questiontitlemarker"]);

    let answer = ok(&replies[2]);
    let a = &answer["entry"];
    assert_eq!(answer["card_id"], json!(CHILD), "{answer}");
    assert_eq!(a["kind"], json!("answer"), "{answer}");
    assert_eq!(a["body"], json!(ANSWER_BODY), "{answer}");
    assert_eq!(a["question_id"], json!(ids.question), "{answer}");
    carries_only(&answer, &["answermarker"]);

    let outcome = ok(&replies[3]);
    assert_eq!(outcome["card_id"], json!(CHILD), "{outcome}");
    assert_eq!(outcome["entry"]["kind"], json!("outcome"), "{outcome}");
    assert_eq!(outcome["entry"]["body"], json!(OUTCOME_BODY), "{outcome}");
    carries_only(&outcome, &["outcomemarker"]);
}

/// A card-pinned agent reads entries on its own card, and an entry on any
/// other card, an answer included, reads as an id that names nothing: the
/// refusal carries neither the entry's text nor its card's key.
#[test]
fn a_pinned_agent_reads_only_its_own_cards_entries() {
    let (env, ids) = fixture();
    let replies = serve(
        &env.data_dir,
        &pinned_to(SIBLING),
        &[
            entry(&ids.sibling_comment),
            entry(&ids.child_comments[1]),
            entry(&ids.question),
            entry(&ids.answer),
            entry(&ids.parent_comment),
            entry("hylla.work@main/comment/never-written"),
        ],
    );
    let own = ok(&replies[0]);
    assert_eq!(own["card_id"], json!(SIBLING), "{own}");
    assert_eq!(own["entry"]["body"], json!(SIBLING_COMMENT), "{own}");
    carries_only(&own, &["siblingcommentmarker"]);
    let unknown = &replies[5]["error"];
    let asked = [
        &ids.child_comments[1],
        &ids.question,
        &ids.answer,
        &ids.parent_comment,
    ];
    for (refusal, asked) in replies[1..5].iter().zip(asked) {
        refused(refusal, "entry-not-found");
        assert!(
            markers_in(refusal).is_empty(),
            "a refusal carries no text: {refusal}"
        );
        // Past the id the caller gave, nothing names the entry's card.
        let text = refusal.to_string().replace(asked.as_str(), "");
        assert!(
            !text.contains(CHILD) && !text.contains(PARENT),
            "a refusal names no card: {refusal}"
        );
        // Shaped as the refusal of an id that names nothing.
        assert_eq!(
            refusal["error"]["code"], unknown["code"],
            "{refusal} vs {unknown}"
        );
    }
    refused(&replies[5], "entry-not-found");
}

/// An id that is not an entry, names nothing, or names an entry on a card in
/// the person's own column is refused with one typed error.
#[test]
fn an_id_that_is_no_readable_entry_is_refused() {
    let (env, ids) = fixture();
    let replies = serve(
        &env.data_dir,
        &[],
        &[
            entry("not an id"),
            entry(""),
            entry(&format!("hylla.work@main/card/{PARENT}")),
            entry("hylla.work@main/comment/never-written"),
            entry(&ids.draft_comment),
            ("hylla_board_entry_get", json!({"node_id": ids.outcome})),
        ],
    );
    for (i, reply) in replies[..5].iter().enumerate() {
        refused(reply, "entry-not-found");
        assert!(markers_in(reply).is_empty(), "call {i}: {reply}");
    }
    assert_eq!(
        replies[4]["error"]["data"]["entry_id"],
        json!(ids.draft_comment)
    );
    // `node_id` is not taken in place of `entry_id`: the call fails to parse.
    assert_eq!(
        replies[5]["result"]["isError"],
        json!(true),
        "{}",
        replies[5]
    );
    assert!(markers_in(&replies[5]).is_empty(), "{}", replies[5]);
}

/// A board search finds an entry without returning its text, and its
/// pointer reads back as exactly that entry.
#[test]
fn a_search_hit_reads_back_as_its_entry() {
    let (env, _) = fixture();
    let found = ok(&serve(
        &env.data_dir,
        &[],
        &[("hylla_board_search", json!({"query": "zebrafinch"}))],
    )[0]);
    let cards = found["cards"].as_array().expect("cards");
    assert_eq!(cards.len(), 1, "{found}");
    assert_eq!(cards[0]["card_id"], json!(CHILD), "{found}");
    // A pointer, not the text: no body's marker is in the hit.
    carries_only(&found, &[]);
    let reason = cards[0]["reasons"]
        .as_array()
        .expect("reasons")
        .iter()
        .find(|r| r["field"] == json!("comment"))
        .unwrap_or_else(|| panic!("no comment reason: {found}"))
        .clone();
    let read = ok(&serve(
        &env.data_dir,
        &[],
        &[entry(reason["node_id"].as_str().expect("node id"))],
    )[0]);
    assert_eq!(read["card_id"], json!(CHILD), "{read}");
    assert_eq!(read["entry"]["body"], json!(CHILD_COMMENTS[0]), "{read}");
    carries_only(&read, &["firstcommentmarker"]);
}

/// `include_threads` on and off over one card: off keeps the card's own text,
/// its counts and its parent, says the thread was left out, and carries no
/// entry's text; omitted reads as off, since one card's thread can be far
/// larger than the card.
#[test]
fn a_card_reads_with_or_without_its_thread() {
    let (env, _) = fixture();
    let replies = serve(
        &env.data_dir,
        &[],
        &[
            ("hylla_card_get", json!({"card_id": CHILD})),
            (
                "hylla_card_get",
                json!({"card_id": CHILD, "include_threads": true}),
            ),
            (
                "hylla_card_get",
                json!({"card_id": CHILD, "include_threads": false}),
            ),
            ("hylla_board_get", json!({"card_ids": [CHILD]})),
        ],
    );
    let full = ok(&replies[1]);
    assert_eq!(ok(&replies[0]), ok(&replies[2]), "omitted means false");
    assert_eq!(full["comments"].as_array().map(Vec::len), Some(3), "{full}");
    assert!(full.get("threads_omitted").is_none(), "{full}");
    carries_only(
        &full,
        &[
            "childmarker",
            "firstcommentmarker",
            "secondcommentmarker",
            "thirdcommentmarker",
            "questiontitlemarker",
            "questionmarker",
            "answermarker",
            "outcomemarker",
        ],
    );

    let slim = ok(&replies[2]);
    assert_eq!(slim["body"], json!(CHILD_BODY), "{slim}");
    assert_eq!(slim["parent_card_id"], json!(PARENT), "{slim}");
    assert_eq!(slim["threads_omitted"], json!(true), "{slim}");
    assert_eq!(slim["counts"], full["counts"], "{slim}");
    assert_eq!(
        slim["counts"],
        json!({"comments": 3, "questions": 1, "open_questions": 0, "outcomes": 1})
    );
    for field in ["comments", "questions", "outcomes"] {
        assert_eq!(slim[field], json!([]), "{field}: {slim}");
    }
    carries_only(&slim, &["childmarker"]);

    // The board read leaves the thread out the same way unless asked.
    let board = ok(&replies[3]);
    assert_eq!(board["filtered"]["threads_omitted"], json!(true), "{board}");
    let listed = &board["cards"][0];
    assert_eq!(listed["card_id"], json!(CHILD), "{board}");
    assert_eq!(listed["counts"], full["counts"], "{board}");
    for field in ["comments", "questions", "outcomes"] {
        assert_eq!(listed[field], json!([]), "{field}: {board}");
    }
    carries_only(&board, &["childmarker"]);

    // Same fixture as the probe: one child card with comments. Sizes in
    // characters of the structured reply, as an agent's context holds it.
    let entry_reply = ok(&serve(
        &env.data_dir,
        &[],
        &[entry(full["comments"][0]["node_id"].as_str().expect("id"))],
    )[0]);
    let size = |v: &Value| v.to_string().chars().count();
    let (full_size, slim_size, entry_size) = (size(&full), size(&slim), size(&entry_reply));
    println!(
        "NARROW_READ_SIZES card_get_full={full_size} card_get_include_threads_false={slim_size} board_entry_get={entry_size}"
    );
    assert!(
        entry_size < slim_size && slim_size < full_size,
        "full {full_size}, slim {slim_size}, entry {entry_size}"
    );
}

/// Children list only on request, by key, title and column, never a body;
/// only children the caller can read are listed or counted; a page cut is
/// reported with a cursor that reaches the rest; a child then reads alone.
#[test]
fn children_list_by_key_and_page_and_read_alone() {
    let (env, _) = fixture();
    let replies = serve(
        &env.data_dir,
        &[],
        &[
            ("hylla_card_children", json!({"card_key": PARENT})),
            (
                "hylla_card_children",
                json!({"card_key": PARENT, "limit": 1}),
            ),
            (
                "hylla_card_children",
                json!({"card_key": PARENT, "limit": 1, "cursor": CHILD}),
            ),
            ("hylla_card_children", json!({"card_key": CHILD})),
            (
                "hylla_card_children",
                json!({"card_key": PARENT, "cursor": "np-never"}),
            ),
            (
                "hylla_card_children",
                json!({"card_key": PARENT, "limit": 0}),
            ),
            ("hylla_card_children", json!({"card_key": DRAFT})),
            (
                "hylla_card_get",
                json!({"card_id": SIBLING, "include_threads": false}),
            ),
            (
                "hylla_card_get",
                json!({"card_id": SIBLING, "include_threads": true}),
            ),
            (
                "hylla_card_get",
                json!({"card_id": PARENT, "include_threads": true}),
            ),
        ],
    );
    let all = ok(&replies[0]);
    let keys = |page: &Value| -> Vec<String> {
        page["children"]
            .as_array()
            .expect("children")
            .iter()
            .map(|c| c["card_id"].as_str().expect("key").to_owned())
            .collect()
    };
    assert_eq!(keys(&all), [CHILD, SIBLING], "oldest first, draft hidden");
    assert_eq!(all["total"], json!(2), "the draft is not counted: {all}");
    assert_eq!(all["truncated"], json!(false), "{all}");
    assert!(all.get("next_cursor").is_none(), "{all}");
    assert_eq!(all["children"][0]["title"], json!(CHILD), "{all}");
    assert_eq!(all["children"][0]["column"], json!("backlog"), "{all}");
    assert!(all["children"][0].get("body").is_none(), "{all}");
    carries_only(&all, &[]);

    let first = ok(&replies[1]);
    assert_eq!(keys(&first), [CHILD], "{first}");
    assert_eq!(first["truncated"], json!(true), "{first}");
    assert_eq!(first["next_cursor"], json!(CHILD), "{first}");
    assert_eq!(first["total"], json!(2), "{first}");
    let second = ok(&replies[2]);
    assert_eq!(keys(&second), [SIBLING], "{second}");
    assert_eq!(second["truncated"], json!(false), "{second}");
    assert!(second.get("next_cursor").is_none(), "{second}");

    let none = ok(&replies[3]);
    assert_eq!(keys(&none), Vec::<String>::new(), "{none}");
    assert_eq!(none["total"], json!(0), "{none}");
    refused(&replies[4], "cursor-stale");
    refused(&replies[5], "limit-invalid");
    refused(&replies[6], "card-not-found");

    // Traversal: from the listing to one child, which reads alone.
    let slim = ok(&replies[7]);
    assert_eq!(slim["body"], json!(SIBLING_BODY), "{slim}");
    carries_only(&slim, &["siblingmarker"]);
    let child = ok(&replies[8]);
    carries_only(&child, &["siblingmarker", "siblingcommentmarker"]);
    // The parent is a short index: its own text and thread, no child's.
    let parent = ok(&replies[9]);
    carries_only(&parent, &["parentmarker", "parentcommentmarker"]);
}

/// A card-pinned agent lists no child it cannot read, and names no card but
/// its own.
#[test]
fn a_pinned_agent_sees_no_child_it_cannot_read() {
    let (env, _) = fixture();
    let replies = serve(
        &env.data_dir,
        &pinned_to(PARENT),
        &[
            ("hylla_card_children", json!({"card_key": PARENT})),
            ("hylla_card_children", json!({"card_key": CHILD})),
        ],
    );
    let own = ok(&replies[0]);
    assert_eq!(own["children"], json!([]), "{own}");
    assert_eq!(own["total"], json!(0), "{own}");
    refused(&replies[1], "card-outside-pin");
}

/// The narrow reads are listed with their generated docs, and neither names
/// a lagom pin argument, so a ceiling keeps them with no card or node pin.
#[test]
fn the_narrow_reads_are_listed_with_their_generated_docs() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data_dir = dir.path().join("state");
    std::fs::create_dir_all(&data_dir).expect("data dir");
    let listed = serve(&data_dir, &[], &[("tools/list", json!({}))]).remove(0);
    let tools = listed["result"]["tools"].as_array().expect("tools");
    for name in [
        "hylla_board_entry_get",
        "hylla_card_children",
        "hylla_card_get",
    ] {
        let tool = tools
            .iter()
            .find(|t| t["name"] == json!(name))
            .unwrap_or_else(|| panic!("{name} not listed"));
        let spec = hylla_mcp::registry::find(name).expect("registered");
        assert_eq!(tool["description"], json!(spec.summary), "{name}");
        let props = tool["inputSchema"]["properties"]
            .as_object()
            .expect("props");
        if name != "hylla_card_get" {
            for pin in ["card_id", "agent_id", "node_id"] {
                assert!(!props.contains_key(pin), "{name} declares {pin}");
            }
        }
    }
}
