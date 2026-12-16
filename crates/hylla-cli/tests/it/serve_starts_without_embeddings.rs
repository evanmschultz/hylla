//! Integration test: through the real binary, `hylla serve` starts whatever
//! the embedding declaration's state, the board works through it, and the
//! startup notice on stderr names what is off and why.
//!
//! Two states: nothing declared at all, and a declared provider whose key
//! variable is absent from the server's environment.

use std::path::Path;

use serde_json::{Value, json};

use crate::serve_embed;

use serve_embed::{KEY_VAR, ORCH};

/// Drives the board through the server: card, comment, question, answer, a
/// board read and a keyword search, one session per call so each sees the
/// write before it. Returns every session's stderr.
fn drive_the_board(data_dir: &Path) -> Vec<String> {
    let mut stderr = Vec::new();
    let mut call = |name: &str, args: Value| {
        let (response, served) = serve_embed::one(data_dir, None, name, args);
        serve_embed::assert_stdout_is_json_rpc(&served);
        assert!(
            response.get("error").is_none() && response["result"]["isError"] != json!(true),
            "{name}: {response}\nstderr: {}",
            served.stderr
        );
        stderr.push(served.stderr);
        response["result"]["structuredContent"].clone()
    };
    let card = call(
        "hylla_card_create",
        json!({"card_id": "heron", "author": ORCH, "column": "backlog",
            "title": "Count the herons", "body": "Count the herons at dawn."}),
    );
    assert_eq!(card["card_id"], json!("heron"), "{card}");
    call(
        "hylla_card_comment",
        json!({"card_key": "heron", "author": ORCH, "body": "Started.",
            "label": "note", "notify": false}),
    );
    let asked = call(
        "hylla_question_ask",
        json!({"card_id": "heron", "author": ORCH, "title": "Which pond?",
            "body": "North or south?"}),
    );
    let question = asked["node_id"].as_str().expect("question id").to_owned();
    call(
        "hylla_question_answer",
        json!({"question_id": question, "author": "reviewer", "body": "Is the east pond in?",
            "follow_up": {"title": "East pond too?"}}),
    );
    let board = call("hylla_board_get", json!({"include_threads": true}));
    let heron = board["cards"]
        .as_array()
        .expect("cards")
        .iter()
        .find(|c| c["card_id"] == json!("heron"))
        .unwrap_or_else(|| panic!("the card is on the board: {board}"));
    assert_eq!(heron["comments"][0]["body"], json!("Started."), "{heron}");
    assert_eq!(
        heron["questions"][0]["title"],
        json!("Which pond?"),
        "{heron}"
    );
    let found = call("hylla_board_search", json!({"query": "herons"}));
    assert_eq!(found["cards"][0]["card_id"], json!("heron"), "{found}");
    stderr
}

/// Nothing declared at all: the board works, and the notice names the
/// declaration that turns embeddings on.
#[test]
fn with_no_embedding_declared_the_board_works_and_the_notice_names_the_key() {
    let env = serve_embed::env();
    let stderr = drive_the_board(&env.data_dir);
    for notice in &stderr {
        assert!(
            notice.contains("hylla serve: embeddings are off")
                && notice.contains("models.embed_content"),
            "the notice names the missing declaration: {notice}"
        );
        assert!(
            notice.contains("keyword search work"),
            "the notice says what still works: {notice}"
        );
    }
    let (response, _) = serve_embed::one(
        &env.data_dir,
        None,
        "hylla_ingest",
        serve_embed::ingest_args(&env, "github.com/hylla-io/no-declaration", "embeddings"),
    );
    serve_embed::assert_refusal_reason("hylla_ingest", &response, "corpus-width-unresolved");
}

/// A declared provider whose key variable is absent: the board works, and
/// the notice names the variable, never a value.
#[test]
fn with_the_key_variable_absent_the_board_works_and_the_notice_names_it() {
    let env = serve_embed::env();
    serve_embed::declare_content_embedding(&env.data_dir, "http://127.0.0.1:1/v1");
    let stderr = drive_the_board(&env.data_dir);
    for notice in &stderr {
        assert!(
            notice.contains("hylla serve: embeddings are off") && notice.contains(KEY_VAR),
            "the notice names the variable: {notice}"
        );
        assert!(
            notice.contains("hylla_ingest") && notice.contains("hylla_submit_summary"),
            "the notice names what refuses: {notice}"
        );
    }
}

#[cfg(unix)]
#[test]
fn an_unread_login_shell_reports_embeddings_off_and_refuses_ingest_by_name() {
    let env = serve_embed::env();
    serve_embed::declare_content_embedding(&env.data_dir, "http://127.0.0.1:1/v1");
    // This stand-in exits without printing a reply; it reads no startup files.
    let served = serve_embed::serve_with_env(
        &env.data_dir,
        None,
        &[("SHELL", "/usr/bin/false")],
        &[(
            "hylla_ingest",
            serve_embed::ingest_args(&env, "github.com/hylla-io/unread-terminal", "embeddings"),
        )],
    );
    assert!(
        served.stderr.contains("hylla serve: embeddings are off")
            && served.stderr.contains(KEY_VAR),
        "{}",
        served.stderr
    );
    serve_embed::assert_refusal_reason(
        "hylla_ingest",
        &served.responses[0],
        "api-key-env-var-unset",
    );
}

/// With every embedding resolving, nothing is said: the notice is about what
/// is off, never noise.
#[test]
fn with_every_embedding_resolving_no_notice_is_given() {
    let env = serve_embed::env();
    serve_embed::declare_content_embedding(&env.data_dir, "http://127.0.0.1:1/v1");
    let (response, served) = serve_embed::one(
        &env.data_dir,
        Some(serve_embed::DUMMY_TOKEN),
        "hylla_board_get",
        json!({}),
    );
    assert!(response.get("error").is_none(), "{response}");
    assert!(
        !served.stderr.contains("embeddings are off"),
        "{}",
        served.stderr
    );
}
