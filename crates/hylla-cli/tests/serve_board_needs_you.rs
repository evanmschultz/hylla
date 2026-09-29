//! Integration test: through the real binary, a board card that enters a column
//! declared `needs_human` asks the developer — one push, and an open question on
//! the card he answers like any other. The rule is keyed on the declared column
//! property, never on a column name: turning it off silences the shipped column,
//! and a user's own column with it on asks.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use hylla_test_support::fixture_server::{RecordedRequest, spawn_recording_fixture_server};
use serde_json::{Value, json};

mod settings_rows;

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
    settings_rows::declare_embedding(&data_dir);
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
}

/// One serve session running `calls` in order; returns each response.
fn serve(data_dir: &Path, calls: &[(&str, Value)]) -> Vec<Value> {
    serve_with(data_dir, &[], calls)
}

/// [`serve`] with extra `HYLLA_*` declarations in its environment.
fn serve_with(data_dir: &Path, vars: &[(&str, &str)], calls: &[(&str, Value)]) -> Vec<Value> {
    let mut child = settings_rows::hylla(data_dir)
        .envs(vars.iter().copied())
        .arg("serve")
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
    let board = ok(data_dir, "hylla_board_get", json!({}));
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

    let answered = ok(
        &env.data_dir,
        "hylla_question_answer",
        json!({"question_id": question, "author": "developer", "body": "yes, ship it"}),
    );
    assert_eq!(answered["kind"], json!("work.answer"), "{answered}");
    let listed = board_card(&env.data_dir, "rel");
    let answer = &listed["questions"][0];
    assert_eq!(answer["open"], json!(false), "{listed}");
    assert_eq!(answer["answers"][0]["body"], json!("yes, ship it"));
    assert_eq!(env.pushed().len(), 1, "answering pushes nothing");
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

    ok(
        &env.data_dir,
        "hylla_question_answer",
        json!({"question_id": question, "author": "developer", "body": "done"}),
    );
    move_to(&env.data_dir, "mv", "backlog");
    let reentered = move_to(&env.data_dir, "mv", NEEDS_YOU);
    assert_eq!(reentered["needs_you"]["raised"], json!(true), "{reentered}");
    assert_ne!(reentered["needs_you"]["question_id"], question);
    assert_eq!(
        env.pushed().len(),
        2,
        "answered, so a new arrival asks anew"
    );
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

/// A card that could not be asked about under the declared limits is refused
/// the move, so it never sits in the column asking nobody.
#[test]
fn a_card_that_cannot_be_asked_is_refused_the_move_and_stays() {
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
    let error = response
        .get("error")
        .unwrap_or_else(|| panic!("must be refused: {response}"));
    assert_eq!(error["data"]["hylla_error"], json!("too-long"), "{error}");
    let listed = board_card(&env.data_dir, "long");
    assert_eq!(listed["column"], json!("backlog"), "{listed}");
    assert_eq!(listed["questions"], json!([]), "{listed}");
    assert!(env.pushed().is_empty());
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
