//! Integration test: which cards a caller reaches when it comments on, attaches
//! to or records an outcome on a card through the real `hylla` binary.
//!
//! The orchestrator's unpinned serve reaches any card it names; an agent's
//! card-pinned serve reaches its own card and no other. Every claim is read
//! back off a board read from a second serve, so a refusal that still wrote is
//! caught and a success that wrote nothing is too.
//!
//! Driven over stdio because the caller is the serve's argv: whether a pin is
//! present is decided by how the binary was launched, which no in-process call
//! can stand in for.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_work::{Author, NewWorkNode, WorkGraph, WorkNodeKind};
use serde_json::{Value, json};

const CLIENT_NAME: &str = "card-reach-test";
const CARD_A: &str = "reach-card-a";
const CARD_B: &str = "reach-card-b";
const ABSENT_CARD: &str = "reach-card-absent";
const AGENT: &str = "builder-reach";
const ORCH: &str = "orch-main-1";

/// A data dir holding a work graph with two cards, and the config that points
/// `hylla serve` at it.
struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    async fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        // The project serve works in, so a file here is linked where it lies.
        std::fs::create_dir_all(dir.path().join(".git")).expect("a repository");
        let data_dir = dir.path().join("state");
        std::fs::create_dir_all(&data_dir).expect("data dir");
        std::fs::write(
            dir.path().join("hylla.toml"),
            format!(
                "data_dir = {:?}\n\n[storage]\ndb_path = \":memory:\"\n\n{}",
                data_dir.to_str().expect("utf8 tempdir"),
                // A declared embedding route, so serve starts with nothing off; no call here
                // embeds.
                hylla_test_support::embed_content_declaration("http://127.0.0.1:1/v1"),
            ),
        )
        .expect("write config");
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped definition"));
        let work_db = Utf8PathBuf::from_path_buf(data_dir.join("work.db")).expect("utf8 work db");
        let work = WorkGraph::open_at(&work_db, &cascade)
            .await
            .expect("open work graph");
        for key in [CARD_A, CARD_B] {
            work.create(
                NewWorkNode {
                    kind: WorkNodeKind::Card,
                    key: key.to_owned(),
                    author: Author::new(ORCH).expect("author"),
                    body: format!("card {key}"),
                    to: Vec::new(),
                },
                &[],
            )
            .await
            .expect("create card");
        }
        Self { dir }
    }

    fn config(&self) -> PathBuf {
        self.dir.path().join("hylla.toml")
    }

    /// A real file a card can attach.
    fn file(&self, name: &str) -> String {
        let path = self.dir.path().join(name);
        std::fs::write(&path, b"\x89PNG\r\n\x1a\nbody").expect("write file");
        path.to_str().expect("utf8 path").to_owned()
    }

    /// The orchestrator's unpinned serve.
    fn orchestrator(&self, calls: &[(&str, Value)]) -> Vec<Value> {
        serve(&self.config(), &[], calls)
    }

    /// An agent's serve pinned to `card`.
    fn agent_on(&self, card: &str, calls: &[(&str, Value)]) -> Vec<Value> {
        serve(
            &self.config(),
            &["--card-id", card, "--agent-id", AGENT],
            calls,
        )
    }

    /// The whole board, as a fresh orchestrator serve reads it.
    fn board(&self) -> Value {
        let read = self.orchestrator(&[("hylla_board_get", json!({}))]);
        ok(&read[0]).clone()
    }

    /// How many comments, outcomes and card attachments one card carries.
    fn written_on(&self, card: &str) -> (usize, usize, usize) {
        let board = self.board();
        let card = card_in(&board, card);
        let len = |field: &str| card[field].as_array().map_or(0, Vec::len);
        (len("comments"), len("outcomes"), len("attachments"))
    }
}

/// Serves `initialize` then each call in order over stdio, with `pin` appended
/// to the serve argv, and returns every call's raw response.
fn serve(config: &Path, pin: &[&str], calls: &[(&str, Value)]) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args(["--config", config.to_str().expect("utf8 config"), "serve"])
        .args(pin)
        .current_dir(config.parent().expect("the sandbox holds the config"))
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
        for (index, (name, arguments)) in calls.iter().enumerate() {
            let call = json!({
                "jsonrpc": "2.0",
                "id": index + 2,
                "method": "tools/call",
                "params": {"name": name, "arguments": arguments},
            });
            writeln!(stdin, "{call}").expect("write the call");
        }
        stdin.flush().expect("flush stdin");
    }
    let output = child
        .wait_with_output()
        .expect("wait for hylla serve to exit on stdin EOF");
    let stdout = String::from_utf8(output.stdout).expect("stdout utf8");
    let stderr = String::from_utf8(output.stderr).expect("stderr utf8");
    let responses: Vec<Value> = stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .collect();
    (0..calls.len())
        .map(|index| {
            responses
                .iter()
                .find(|value| value.get("id") == Some(&json!(index + 2)))
                .unwrap_or_else(|| {
                    panic!("no response to call {index}; stdout={stdout:?} stderr={stderr}")
                })
                .clone()
        })
        .collect()
}

/// A successful call's structured result.
fn ok(response: &Value) -> &Value {
    assert!(
        response.get("error").is_none(),
        "the call must succeed: {response}"
    );
    &response["result"]["structuredContent"]
}

/// Asserts a typed refusal: its code, and that its message names the tool and
/// every fragment given.
fn refused(response: &Value, code: &str, tool: &str, names: &[&str]) {
    let error = response
        .get("error")
        .unwrap_or_else(|| panic!("`{tool}` must be refused as {code}: {response}"));
    assert_eq!(error["data"]["hylla_error"], json!(code), "{error}");
    let message = error["message"].as_str().unwrap_or_default();
    for fragment in std::iter::once(&tool).chain(names) {
        assert!(
            message.contains(fragment),
            "the refusal must name `{fragment}`: {error}"
        );
    }
}

fn card_in<'b>(board: &'b Value, key: &str) -> &'b Value {
    board["cards"]
        .as_array()
        .unwrap_or_else(|| panic!("board carries no cards array: {board}"))
        .iter()
        .find(|c| c["card_id"] == json!(key))
        .unwrap_or_else(|| panic!("no card {key} on the board: {board}"))
}

/// The orchestrator comments on, attaches to and records an outcome on a card
/// it names, and a board read shows each one on that card and on no other.
#[tokio::test(flavor = "multi_thread")]
async fn the_orchestrator_writes_on_a_card_it_names() {
    let sandbox = Sandbox::new().await;
    let file = sandbox.file("shot.png");

    let written = sandbox.orchestrator(&[
        (
            "hylla_settings_attachment_limits_set",
            json!({"max_bytes": 1024 * 1024}),
        ),
        (
            "hylla_card_comment",
            json!({"card_key": CARD_B, "author": ORCH, "body": "gate is green"}),
        ),
        (
            "hylla_card_outcome",
            json!({"card_key": CARD_B, "author": ORCH, "body": "landed"}),
        ),
        (
            "hylla_card_attach",
            json!({"card_key": CARD_B, "author": ORCH, "paths": [file]}),
        ),
    ]);
    ok(&written[0]);
    let comment = ok(&written[1]);
    assert_eq!(comment["card_id"], json!(CARD_B), "{comment}");
    assert_eq!(comment["author"], json!(ORCH), "{comment}");
    let outcome = ok(&written[2]);
    assert_eq!(outcome["card_id"], json!(CARD_B), "{outcome}");
    ok(&written[3]);

    let board = sandbox.board();
    let card = card_in(&board, CARD_B);
    let comments = card["comments"].as_array().expect("comments");
    assert_eq!(comments.len(), 1, "{card}");
    assert_eq!(comments[0]["body"], json!("gate is green"), "{card}");
    assert_eq!(comments[0]["author"], json!(ORCH), "{card}");
    assert_eq!(comments[0]["node_id"], comment["node_id"], "{card}");
    let outcomes = card["outcomes"].as_array().expect("outcomes");
    assert_eq!(outcomes.len(), 1, "{card}");
    assert_eq!(outcomes[0]["body"], json!("landed"), "{card}");
    assert_eq!(outcomes[0]["author"], json!(ORCH), "{card}");
    let attachments = card["attachments"].as_array().expect("attachments");
    assert_eq!(attachments.len(), 1, "{card}");
    assert_eq!(attachments[0]["file_name"], json!("shot.png"), "{card}");
    assert_eq!(attachments[0]["author"], json!(ORCH), "{card}");

    assert_eq!(
        sandbox.written_on(CARD_A),
        (0, 0, 0),
        "the card not named is untouched"
    );
}

/// An agent pinned to one card that names another is refused by name, on each
/// of the three tools, and a board read shows nothing landed on either card.
#[tokio::test(flavor = "multi_thread")]
async fn a_pinned_agent_naming_another_card_is_refused_and_writes_nothing() {
    let sandbox = Sandbox::new().await;
    let file = sandbox.file("stray.png");
    ok(&sandbox.orchestrator(&[(
        "hylla_settings_attachment_limits_set",
        json!({"max_bytes": 1024 * 1024}),
    )])[0]);

    let answers = sandbox.agent_on(
        CARD_A,
        &[
            (
                "hylla_card_comment",
                json!({"card_id": CARD_A, "agent_id": AGENT, "card_key": CARD_B, "body": "stray"}),
            ),
            (
                "hylla_card_outcome",
                json!({"card_id": CARD_A, "agent_id": AGENT, "card_key": CARD_B, "body": "stray"}),
            ),
            (
                "hylla_card_comment",
                json!({"card_key": CARD_B, "body": "stray, no pin echoed"}),
            ),
            (
                "hylla_card_attach",
                json!({"card_key": CARD_B, "author": AGENT, "paths": [file]}),
            ),
        ],
    );
    refused(
        &answers[0],
        "card-outside-pin",
        "hylla_card_comment",
        &[CARD_A, CARD_B],
    );
    refused(
        &answers[1],
        "card-outside-pin",
        "hylla_card_outcome",
        &[CARD_A, CARD_B],
    );
    refused(
        &answers[2],
        "card-outside-pin",
        "hylla_card_comment",
        &[CARD_A, CARD_B],
    );
    // Attaching is the orchestrator's alone, so an agent is refused before any
    // card is weighed.
    let attach = answers[3]
        .get("error")
        .unwrap_or_else(|| panic!("an agent's attach must be refused: {}", answers[3]));
    let message = attach["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("hylla_card_attach") && message.contains(CARD_A),
        "{attach}"
    );
    assert!(attach["data"]["hylla_error"].is_string(), "{attach}");

    assert_eq!(sandbox.written_on(CARD_B), (0, 0, 0), "nothing on B");
    assert_eq!(sandbox.written_on(CARD_A), (0, 0, 0), "nothing on A");
}

/// A pinned agent that names no card writes onto its own, as itself: with the
/// pin echoed in the arguments as lagom injects it, with nothing but a body,
/// and when it names its own card.
#[tokio::test(flavor = "multi_thread")]
async fn a_pinned_agent_naming_no_card_writes_on_its_own() {
    let sandbox = Sandbox::new().await;

    let answers = sandbox.agent_on(
        CARD_A,
        &[
            (
                "hylla_card_comment",
                json!({"card_id": CARD_A, "agent_id": AGENT, "body": "pin echoed"}),
            ),
            ("hylla_card_comment", json!({"body": "body only"})),
            (
                "hylla_card_outcome",
                json!({"card_id": CARD_A, "agent_id": AGENT, "body": "done"}),
            ),
            (
                "hylla_card_comment",
                json!({"card_key": CARD_A, "body": "own card named"}),
            ),
            (
                "hylla_card_comment",
                json!({"author": "someone-else", "body": "forged author"}),
            ),
        ],
    );
    for answer in &answers[..4] {
        let written = ok(answer);
        assert_eq!(written["card_id"], json!(CARD_A), "{written}");
        assert_eq!(written["author"], json!(AGENT), "{written}");
    }
    refused(
        &answers[4],
        "agent-outside-pin",
        "hylla_card_comment",
        &["someone-else", AGENT],
    );

    let board = sandbox.board();
    let card = card_in(&board, CARD_A);
    let mut bodies: Vec<&str> = card["comments"]
        .as_array()
        .expect("comments")
        .iter()
        .map(|c| {
            assert_eq!(c["author"], json!(AGENT), "{c}");
            c["body"].as_str().expect("body")
        })
        .collect();
    bodies.sort_unstable();
    assert_eq!(bodies, ["body only", "own card named", "pin echoed"]);
    assert_eq!(card["outcomes"].as_array().expect("outcomes").len(), 1);
    assert_eq!(sandbox.written_on(CARD_B), (0, 0, 0), "nothing on B");
}

/// The orchestrator naming a card that does not exist is refused by name on
/// each tool, and nothing is written anywhere.
#[tokio::test(flavor = "multi_thread")]
async fn the_orchestrator_naming_an_absent_card_is_refused_and_writes_nothing() {
    let sandbox = Sandbox::new().await;
    let file = sandbox.file("lost.png");

    let answers = sandbox.orchestrator(&[
        (
            "hylla_settings_attachment_limits_set",
            json!({"max_bytes": 1024 * 1024}),
        ),
        (
            "hylla_card_comment",
            json!({"card_key": ABSENT_CARD, "author": ORCH, "body": "lost"}),
        ),
        (
            "hylla_card_outcome",
            json!({"card_key": ABSENT_CARD, "author": ORCH, "body": "lost"}),
        ),
        (
            "hylla_card_attach",
            json!({"card_key": ABSENT_CARD, "author": ORCH, "paths": [file]}),
        ),
    ]);
    ok(&answers[0]);
    for (answer, tool) in answers[1..].iter().zip([
        "hylla_card_comment",
        "hylla_card_outcome",
        "hylla_card_attach",
    ]) {
        refused(answer, "card-not-found", tool, &[ABSENT_CARD]);
        assert_eq!(
            answer["error"]["data"]["card_id"],
            json!(ABSENT_CARD),
            "{answer}"
        );
    }

    let board = sandbox.board();
    assert_eq!(
        board["cards"].as_array().expect("cards").len(),
        2,
        "no card was minted for the absent key: {board}"
    );
    assert_eq!(sandbox.written_on(CARD_A), (0, 0, 0));
    assert_eq!(sandbox.written_on(CARD_B), (0, 0, 0));
}

/// The orchestrator naming no card is told a card must be named, on each tool,
/// including when it sends the pin arguments an agent's policy would inject,
/// and nothing is written.
#[tokio::test(flavor = "multi_thread")]
async fn the_orchestrator_naming_no_card_is_told_to_name_one() {
    let sandbox = Sandbox::new().await;
    let file = sandbox.file("nowhere.png");

    let answers = sandbox.orchestrator(&[
        (
            "hylla_settings_attachment_limits_set",
            json!({"max_bytes": 1024 * 1024}),
        ),
        (
            "hylla_card_comment",
            json!({"author": ORCH, "body": "nowhere"}),
        ),
        (
            "hylla_card_outcome",
            json!({"author": ORCH, "body": "nowhere"}),
        ),
        (
            "hylla_card_comment",
            json!({"card_id": CARD_A, "agent_id": ORCH, "body": "pin arguments, no pin"}),
        ),
        (
            "hylla_card_comment",
            json!({"card_key": CARD_A, "card_id": CARD_A, "author": ORCH, "body": "both"}),
        ),
        (
            "hylla_card_attach",
            json!({"author": ORCH, "paths": [file]}),
        ),
    ]);
    ok(&answers[0]);
    for (answer, tool) in answers[1..4].iter().zip([
        "hylla_card_comment",
        "hylla_card_outcome",
        "hylla_card_comment",
    ]) {
        refused(answer, "card-not-named", tool, &["card_key"]);
    }
    // A pin argument has no pin to be held to here, so it is refused rather
    // than ignored.
    refused(
        &answers[4],
        "pin-arg-without-pin",
        "hylla_card_comment",
        &["card_id", "card_key"],
    );
    // Only the orchestrator attaches, so its schema requires the card and the
    // call is refused when it is parsed.
    let attach = &answers[5]["result"];
    assert_eq!(attach["isError"], json!(true), "{}", answers[5]);
    assert!(
        attach["content"][0]["text"]
            .as_str()
            .is_some_and(|text| text.contains("missing field `card_key`")),
        "the refusal must say the card is missing: {}",
        answers[5]
    );

    assert_eq!(sandbox.written_on(CARD_A), (0, 0, 0));
    assert_eq!(sandbox.written_on(CARD_B), (0, 0, 0));
}

/// The orchestrator names the writer too: a call with a card and no author is
/// refused and writes nothing.
#[tokio::test(flavor = "multi_thread")]
async fn the_orchestrator_naming_no_author_is_refused() {
    let sandbox = Sandbox::new().await;

    let answers = sandbox.orchestrator(&[(
        "hylla_card_comment",
        json!({"card_key": CARD_A, "body": "anonymous"}),
    )]);
    refused(
        &answers[0],
        "author-not-named",
        "hylla_card_comment",
        &["author"],
    );
    assert_eq!(sandbox.written_on(CARD_A), (0, 0, 0));
}
