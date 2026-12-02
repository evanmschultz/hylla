//! Integration test: through the real binary, a board card that enters a column
//! declared `needs_human` asks the developer — one push, and an open question on
//! the card he answers like any other. The rule is keyed on the declared column
//! property, never on a column name: turning it off silences the shipped column,
//! and a user's own column with it on asks. A comment anyone but the developer
//! writes tells him through the same push, and an escalated one also puts its
//! card back on top.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use hylla_test_support::fixture_server::{RecordedRequest, spawn_recording_fixture_server};
use serde_json::{Value, json};

use crate::person;
use crate::settings_rows;

const ORCH: &str = "orchestrator";
const NEEDS_YOU: &str = "waiting_on_human";
const TITLE: &str = "Approve the release notes?";

struct Env {
    _dir: tempfile::TempDir,
    data_dir: PathBuf,
    log: Arc<Mutex<Vec<RecordedRequest>>>,
}

/// A data root whose notify sink is a recording fixture.
fn env() -> Env {
    let dir = tempfile::tempdir().expect("tempdir");
    let data_dir = dir.path().join("state");
    std::fs::create_dir_all(&data_dir).expect("data dir");
    let (base, log) = spawn_recording_fixture_server(200, Vec::new());
    settings_rows::settings_set(
        &data_dir,
        "notify",
        &json!({"enabled": true, "kind": "ntfy", "url": format!("{base}/hylla-q"),
                "timeout_ms": 5000, "connect_timeout_ms": 5000})
        .to_string(),
    );
    Env {
        _dir: dir,
        data_dir,
        log,
    }
}

impl Env {
    /// The bodies the sink received, in order.
    fn pushed(&self) -> Vec<String> {
        self.log
            .lock()
            .expect("log")
            .iter()
            .map(|r| String::from_utf8(r.body.clone()).expect("utf8"))
            .collect()
    }

    /// Each push's heading and tap target, in order.
    fn headed(&self) -> Vec<(String, String)> {
        self.log
            .lock()
            .expect("log")
            .iter()
            .map(|r| {
                let one = |name| r.header_values(name).concat();
                (one("title"), one("click"))
            })
            .collect()
    }
}

/// One serve session running `calls` in order; returns each response.
fn serve(data_dir: &Path, calls: &[(&str, Value)]) -> Vec<Value> {
    serve_with(data_dir, &[], calls)
}

/// [`serve`] with extra `HYLLA_*` declarations in its environment.
fn serve_with(data_dir: &Path, vars: &[(&str, &str)], calls: &[(&str, Value)]) -> Vec<Value> {
    session(data_dir, vars, &[], calls)
}

/// [`serve`] pinned to one card as one agent, as a workflow launches it.
fn serve_pinned(data_dir: &Path, card: &str, agent: &str, calls: &[(&str, Value)]) -> Vec<Value> {
    session(
        data_dir,
        &[],
        &["--card-id", card, "--agent-id", agent],
        calls,
    )
}

fn session(
    data_dir: &Path,
    vars: &[(&str, &str)],
    args: &[&str],
    calls: &[(&str, Value)],
) -> Vec<Value> {
    let mut child = settings_rows::hylla(data_dir)
        .envs(vars.iter().copied())
        .arg("serve")
        .args(args)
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
                "clientInfo": {"name": "board-needs-you-test", "version": "0.1.0"}}}),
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

/// One call on its own serve, which must succeed.
fn ok(data_dir: &Path, name: &str, args: Value) -> Value {
    let response = serve(data_dir, &[(name, args)]).remove(0);
    assert!(response.get("error").is_none(), "{name}: {response}");
    response["result"]["structuredContent"].clone()
}

fn create(data_dir: &Path, key: &str, column: &str) -> Value {
    ok(
        data_dir,
        "hylla_card_create",
        json!({"card_id": key, "author": ORCH, "column": column, "title": TITLE,
               "body": "Read the draft and say yes or no."}),
    )
}

fn move_to(data_dir: &Path, key: &str, column: &str) -> Value {
    ok(
        data_dir,
        "hylla_card_move",
        json!({"card_key": key, "author": ORCH, "column": column}),
    )
}

fn board_card(data_dir: &Path, key: &str) -> Value {
    let board = ok(
        data_dir,
        "hylla_board_get",
        json!({"include_threads": true}),
    );
    board["cards"]
        .as_array()
        .expect("cards")
        .iter()
        .find(|c| c["card_id"] == json!(key))
        .unwrap_or_else(|| panic!("no card {key}: {board}"))
        .clone()
}

/// Runs `f` against the serve root's settings.db, the way the desktop app
/// writes it: no CLI verb declares a column property.
fn with_settings<F>(data_dir: &Path, f: F)
where
    F: AsyncFnOnce(&hylla_settings::SettingsDb),
{
    let path = data_dir.join("settings.db");
    let path = path.to_str().expect("utf8").to_owned();
    tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(async {
            let db = hylla_settings::SettingsDb::open(&path)
                .await
                .expect("open settings.db");
            f(&db).await;
        });
}

#[test]
fn a_card_created_in_the_needs_you_column_pushes_once_and_is_answerable() {
    let env = env();
    let card = create(&env.data_dir, "rel", NEEDS_YOU);
    let needs_you = &card["needs_you"];
    assert_eq!(needs_you["raised"], json!(true), "{card}");
    assert_eq!(needs_you["notify"], json!({"status": "sent"}), "{card}");
    assert_eq!(env.pushed(), [TITLE], "one push carrying the card's title");
    let question = needs_you["question_id"].as_str().expect("id").to_owned();

    let listed = board_card(&env.data_dir, "rel");
    let questions = listed["questions"].as_array().expect("questions");
    assert_eq!(questions.len(), 1, "{listed}");
    assert_eq!(questions[0]["node_id"], json!(question), "{listed}");
    assert_eq!(questions[0]["open"], json!(true), "the board lists it open");
    assert_eq!(questions[0]["title"], json!(TITLE), "{listed}");
    assert_eq!(
        questions[0]["caused_by"],
        json!([card["node_id"]]),
        "it is the card's own question: {listed}"
    );

    person::answer(&env.data_dir, &question, "yes, ship it");
    let listed = board_card(&env.data_dir, "rel");
    let answer = &listed["questions"][0];
    assert_eq!(answer["open"], json!(false), "{listed}");
    assert_eq!(answer["answers"][0]["body"], json!("yes, ship it"));
    assert_eq!(env.pushed().len(), 1, "answering pushes nothing");
}

#[test]
fn an_explicit_question_beside_the_cards_automatic_question_is_two_distinct_open_records() {
    let env = env();
    let made = create(&env.data_dir, "two-open", NEEDS_YOU);
    let automatic = made["needs_you"]["question_id"]
        .as_str()
        .expect("automatic question");
    ok(
        &env.data_dir,
        "hylla_question_ask",
        json!({"card_id": "two-open", "author": ORCH,
               "title": "Which build?", "body": "Name the build to release."}),
    );
    let listed = board_card(&env.data_dir, "two-open");
    let questions = listed["questions"].as_array().expect("questions");
    assert_eq!(questions.len(), 2, "{listed}");
    assert!(
        questions.iter().all(|q| q["open"] == json!(true)),
        "{listed}"
    );
    assert_ne!(questions[0]["node_id"], questions[1]["node_id"], "{listed}");
    assert!(
        questions.iter().any(|q| q["node_id"] == json!(automatic)),
        "{listed}"
    );
    assert!(
        questions
            .iter()
            .any(|q| q["title"] == json!("Which build?")),
        "{listed}"
    );
}

#[test]
fn moving_in_pushes_and_staying_or_returning_while_open_does_not() {
    let env = env();
    let created = create(&env.data_dir, "mv", "backlog");
    assert!(created.get("needs_you").is_none(), "{created}");
    assert!(env.pushed().is_empty(), "backlog asks nobody");

    let moved = move_to(&env.data_dir, "mv", NEEDS_YOU);
    assert_eq!(moved["needs_you"]["raised"], json!(true), "{moved}");
    let question = moved["needs_you"]["question_id"].clone();
    assert_eq!(env.pushed(), [TITLE]);

    let again = move_to(&env.data_dir, "mv", NEEDS_YOU);
    assert!(
        again.get("needs_you").is_none(),
        "a card already there did not enter: {again}"
    );
    move_to(&env.data_dir, "mv", "backlog");
    let back = move_to(&env.data_dir, "mv", NEEDS_YOU);
    assert_eq!(
        back["needs_you"],
        json!({"question_id": question, "raised": false}),
        "its question is still open, so it is not asked again"
    );
    assert_eq!(env.pushed().len(), 1, "no re-push: {:?}", env.pushed());

    person::answer(
        &env.data_dir,
        question.as_str().expect("question id"),
        "done",
    );
    move_to(&env.data_dir, "mv", "backlog");
    let reentered = move_to(&env.data_dir, "mv", NEEDS_YOU);
    assert_eq!(
        reentered["needs_you"],
        json!({"question_id": question, "raised": false}),
        "its question was answered, so it is not asked again"
    );
    assert_eq!(env.pushed().len(), 1, "no re-push: {:?}", env.pushed());
}

#[test]
fn the_declared_property_decides_never_the_column_name() {
    let env = env();
    with_settings(&env.data_dir, async |db| {
        assert!(
            db.vocab_column_set_needs_human(NEEDS_YOU, false)
                .await
                .expect("off")
        );
        db.vocab_column_declare("Needs Evan", 9)
            .await
            .expect("declare");
        assert!(
            db.vocab_column_set_needs_human("Needs Evan", true)
                .await
                .expect("on")
        );
    });

    let quiet = create(&env.data_dir, "quiet", NEEDS_YOU);
    assert!(quiet.get("needs_you").is_none(), "{quiet}");
    assert!(env.pushed().is_empty(), "the shipped column was turned off");

    let moved = move_to(&env.data_dir, "quiet", "Needs Evan");
    assert_eq!(moved["needs_you"]["raised"], json!(true), "{moved}");
    assert_eq!(env.pushed(), [TITLE], "the user's own column asks");
}

/// A card whose stored title is over a lowered limit still moves in and is
/// asked: the question carries the card's own words, which a move never
/// refuses for size. Catches a move that checks carried text against the
/// limits an agent's new words keep.
#[test]
fn a_card_over_a_lowered_limit_still_moves_in_and_is_asked() {
    let env = env();
    create(&env.data_dir, "long", "backlog");
    let response = serve_with(
        &env.data_dir,
        &[("HYLLA_WORK__LIMITS__TITLE_MAX_CHARS", "12")],
        &[(
            "hylla_card_move",
            json!({"card_key": "long", "author": ORCH, "column": NEEDS_YOU}),
        )],
    )
    .remove(0);
    assert!(response.get("error").is_none(), "must move: {response}");
    let moved = &response["result"]["structuredContent"];
    assert_eq!(moved["needs_you"]["raised"], json!(true), "{moved}");
    let listed = board_card(&env.data_dir, "long");
    assert_eq!(listed["column"], json!(NEEDS_YOU), "{listed}");
    assert_eq!(listed["questions"][0]["title"], json!(TITLE), "{listed}");
    assert_eq!(env.pushed(), [TITLE], "asked once, with the card's title");
}

/// The developer's phone choice governs this push exactly as it governs a
/// question: off sends nothing and says so, and the card is still answerable.
#[test]
fn phone_questions_turned_off_send_nothing_and_say_off() {
    let env = env();
    let shipped = hylla_settings::shipped_notices().expect("seed");
    let off = hylla_settings::Notices {
        phone: hylla_settings::DeviceNotices {
            question: false,
            ..shipped.phone
        },
        ..shipped
    };
    with_settings(&env.data_dir, async |db| {
        db.notices_set(&off).await.expect("notices");
    });
    let card = create(&env.data_dir, "off", NEEDS_YOU);
    assert_eq!(
        card["needs_you"]["notify"],
        json!({"status": "off"}),
        "{card}"
    );
    assert!(env.pushed().is_empty());
    let listed = board_card(&env.data_dir, "off");
    assert_eq!(listed["questions"][0]["open"], json!(true), "{listed}");
}

/// A removed notices row is a choice nobody can read: the push fails loudly
/// naming the setting, and the question stays.
#[test]
fn a_removed_notices_row_sends_nothing_and_says_why() {
    let env = env();
    with_settings(&env.data_dir, async |db| {
        db.seed_default_notices().await.expect("seed");
        assert!(
            db.setting_delete(hylla_settings::NOTICES_KEY)
                .await
                .expect("remove")
        );
    });
    let card = create(&env.data_dir, "gone", NEEDS_YOU);
    let notify = &card["needs_you"]["notify"];
    assert_eq!(notify["status"], json!("failed"), "{card}");
    assert!(
        notify["error"]
            .as_str()
            .is_some_and(|e| e.contains(hylla_settings::NOTICES_KEY)),
        "{card}"
    );
    assert!(env.pushed().is_empty());
}

fn comment(data_dir: &Path, key: &str, author: &str, escalate: bool) -> Value {
    ok(
        data_dir,
        "hylla_card_comment",
        json!({"card_key": key, "author": author, "body": "Line one.\n\nLine two.",
               "escalate": escalate}),
    )
}

/// A tap target names the node it opens percent-encoded; this reads it back.
fn opens(click: &str) -> String {
    click.replace("%2F", "/").replace("%40", "@")
}

/// A comment someone else writes is pushed exactly as a question is: one push
/// naming the card, whose tap opens that comment. No board tool writes as the
/// developer, so a comment naming him is refused and pushes nothing.
#[test]
fn a_comment_by_anyone_but_the_developer_pushes_once() {
    let env = env();
    create(&env.data_dir, "tf", "backlog");
    assert!(env.pushed().is_empty(), "backlog asks nobody");

    let written = comment(&env.data_dir, "tf", ORCH, false);
    assert_eq!(written["notify"], json!({"status": "sent"}), "{written}");
    assert_eq!(env.pushed(), [TITLE], "one push carrying the card's title");
    let (heading, click) = env.headed().remove(0);
    assert_eq!(heading, "New comment on a card");
    let id = written["node_id"].as_str().expect("id");
    assert!(opens(&click).contains(id), "{click} opens {id}");

    let as_him = serve(
        &env.data_dir,
        &[(
            "hylla_card_comment",
            json!({"card_key": "tf", "author": "developer", "body": "Mine."}),
        )],
    )
    .remove(0);
    assert_eq!(refusal(&as_him), &json!("author-is-the-person"), "{as_him}");
    assert_eq!(env.pushed().len(), 1, "a refused comment tells nobody");

    let listed = board_card(&env.data_dir, "tf");
    assert_eq!(listed["comments"].as_array().map(Vec::len), Some(1));
}

/// The phone choice that silences a question silences a comment.
#[test]
fn phone_questions_turned_off_silence_comments_too() {
    let env = env();
    let shipped = hylla_settings::shipped_notices().expect("seed");
    let off = hylla_settings::Notices {
        phone: hylla_settings::DeviceNotices {
            question: false,
            ..shipped.phone
        },
        ..shipped
    };
    with_settings(&env.data_dir, async |db| {
        db.notices_set(&off).await.expect("notices");
    });
    create(&env.data_dir, "quiet", "backlog");
    let written = comment(&env.data_dir, "quiet", ORCH, false);
    assert_eq!(written["notify"], json!({"status": "off"}), "{written}");
    assert!(env.pushed().is_empty());
}

/// An escalation is a comment that also tops its card: the board puts it back
/// on top, and the comment says it was one. Through the batch as through the
/// single tool. Its creation stays where it was: `created_seq` still means
/// created, and only `topped_seq` moves.
#[test]
fn an_escalated_comment_puts_its_card_back_on_top() {
    let env = env();
    create(&env.data_dir, "old", "backlog");
    create(&env.data_dir, "new", "backlog");
    let seq = |key, field: &str| {
        board_card(&env.data_dir, key)[field]
            .as_i64()
            .unwrap_or_else(|| panic!("{field} on {key}"))
    };
    let age = |key| seq(key, "topped_seq");
    let (old, new) = (age("old"), age("new"));
    assert!(old < new, "created in order");
    let created = seq("old", "created_seq");
    assert_eq!(created, old, "never escalated, so topped when created");

    comment(&env.data_dir, "old", ORCH, false);
    assert_eq!(age("old"), old, "a plain comment is no arrival");

    let up = comment(&env.data_dir, "old", ORCH, true);
    assert_eq!(up["notify"], json!({"status": "sent"}), "{up}");
    let back = age("old");
    assert!(back > new, "escalated to the top: {back} vs {new}");
    assert_eq!(
        seq("old", "created_seq"),
        created,
        "an escalation is not a creation"
    );
    let listed = board_card(&env.data_dir, "old");
    let escalated: Vec<bool> = listed["comments"]
        .as_array()
        .expect("comments")
        .iter()
        .map(|c| c["escalated"] == json!(true))
        .collect();
    assert_eq!(escalated, [false, true], "{listed}");

    let batch = ok(
        &env.data_dir,
        "hylla_board_batch",
        json!({"author": ORCH, "items": [
            {"op": "comment", "card_key": "new", "body": "Now this one.", "escalate": true}
        ]}),
    );
    assert_eq!(
        batch["items"][0]["result"]["notify"],
        json!({"status": "sent"}),
        "{batch}"
    );
    assert!(age("new") > back, "the batch escalation tops it again");
    assert_eq!(env.pushed().len(), 3, "every comment pushed once");
}

/// The error code a refused call carries.
fn refusal(response: &Value) -> &Value {
    let error = response
        .get("error")
        .unwrap_or_else(|| panic!("must be refused: {response}"));
    &error["data"]["hylla_error"]
}

/// The stored card, archived or not, with its thread.
fn stored(data_dir: &Path, key: &str) -> Value {
    ok(
        data_dir,
        "hylla_card_get",
        json!({"card_id": key, "include_threads": true}),
    )
}

/// An agent's comment tells the developer as the orchestrator's does, through
/// its own batch and through the single tool: one push each, headed as a
/// comment, naming the card.
#[test]
fn an_agents_comment_pushes_once() {
    let env = env();
    create(&env.data_dir, "work", "backlog");
    let responses = serve_pinned(
        &env.data_dir,
        "work",
        "builder",
        &[
            (
                "hylla_card_batch",
                json!({"card_id": "work", "agent_id": "builder",
                       "items": [{"op": "comment", "body": "Built it."}]}),
            ),
            (
                "hylla_card_comment",
                json!({"card_id": "work", "agent_id": "builder", "body": "Tested it."}),
            ),
        ],
    );
    let batch = &responses[0]["result"]["structuredContent"];
    assert_eq!(
        batch["items"][0]["result"]["notify"],
        json!({"status": "sent"}),
        "{responses:?}"
    );
    let single = &responses[1]["result"]["structuredContent"];
    assert_eq!(single["notify"], json!({"status": "sent"}), "{responses:?}");
    assert_eq!(env.pushed(), [TITLE, TITLE], "one push per comment");
    let headings: Vec<String> = env.headed().into_iter().map(|(h, _)| h).collect();
    assert_eq!(headings, ["New comment on a card", "New comment on a card"]);
    let authors: Vec<Value> = stored(&env.data_dir, "work")["comments"]
        .as_array()
        .expect("comments")
        .iter()
        .map(|c| c["author"].clone())
        .collect();
    assert_eq!(authors, [json!("builder"), json!("builder")]);
}

/// A comment on an archived card is kept in its stored thread but tells
/// nobody: the card is off the board, so a tap would find nothing. The result
/// says why. An escalation there is refused with nothing written: it could
/// not put a card nobody sees on top. A batch that archives a card first
/// is held to the same, item by item.
#[test]
fn an_archived_card_takes_a_quiet_comment_and_refuses_an_escalation() {
    let env = env();
    create(&env.data_dir, "shelf", "backlog");
    ok(
        &env.data_dir,
        "hylla_card_archive",
        json!({"card_key": "shelf", "author": ORCH}),
    );

    let quiet = comment(&env.data_dir, "shelf", ORCH, false);
    assert_eq!(quiet["notify"], json!({"status": "archived"}), "{quiet}");

    let up = serve(
        &env.data_dir,
        &[(
            "hylla_card_comment",
            json!({"card_key": "shelf", "author": ORCH, "body": "Look now.",
                   "escalate": true}),
        )],
    )
    .remove(0);
    assert_eq!(refusal(&up), &json!("escalate-archived"), "{up}");
    let message = up["error"]["message"].as_str().unwrap_or_default();
    assert!(message.contains("archived"), "{up}");

    create(&env.data_dir, "later", "backlog");
    let batch = ok(
        &env.data_dir,
        "hylla_board_batch",
        json!({"author": ORCH, "items": [
            {"op": "archive", "card_key": "later"},
            {"op": "comment", "card_key": "later", "body": "For the record."}
        ]}),
    );
    assert_eq!(
        batch["items"][1]["result"]["notify"],
        json!({"status": "archived"}),
        "{batch}"
    );
    let refused = serve(
        &env.data_dir,
        &[(
            "hylla_board_batch",
            json!({"author": ORCH, "items": [
                {"op": "comment", "card_key": "later", "body": "Plain."},
                {"op": "comment", "card_key": "later", "body": "Up.", "escalate": true}
            ]}),
        )],
    )
    .remove(0);
    assert_eq!(refusal(&refused), &json!("escalate-archived"), "{refused}");

    assert!(env.pushed().is_empty(), "{:?}", env.pushed());
    for (key, kept) in [("shelf", 1), ("later", 1)] {
        let card = stored(&env.data_dir, key);
        // The archive's own line is the card's history, never its thread.
        let comments: Vec<&Value> = card["comments"]
            .as_array()
            .expect("comments")
            .iter()
            .collect();
        assert!(
            comments.iter().all(|c| c["kind"] != json!("board_change")),
            "{card}"
        );
        assert_eq!(comments.len(), kept, "nothing refused was written: {card}");
        assert!(comments.iter().all(|c| c.get("escalated").is_none()));
    }
}

/// An escalation tells the developer, so it is never written as him: the
/// orchestrator naming `developer` is refused with nothing written, through
/// the single tool and the batch, as every board write naming him is.
#[test]
fn an_escalation_is_never_written_as_the_developer() {
    let env = env();
    create(&env.data_dir, "mine", "backlog");
    let before = board_card(&env.data_dir, "mine")["topped_seq"].clone();
    let responses = serve(
        &env.data_dir,
        &[
            (
                "hylla_card_comment",
                json!({"card_key": "mine", "author": "developer", "body": "Up.",
                       "escalate": true}),
            ),
            (
                "hylla_board_batch",
                json!({"author": "developer", "items": [
                    {"op": "comment", "card_key": "mine", "body": "Up.", "escalate": true}
                ]}),
            ),
        ],
    );
    for response in &responses {
        assert_eq!(
            refusal(response),
            &json!("author-is-the-person"),
            "{response}"
        );
    }
    let card = board_card(&env.data_dir, "mine");
    assert_eq!(card["comments"], json!([]), "nothing written: {card}");
    assert_eq!(card["topped_seq"], before, "not topped: {card}");
    assert!(env.pushed().is_empty());
}
