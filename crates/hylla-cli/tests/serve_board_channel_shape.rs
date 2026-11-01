//! How a board item reaches a session, through the real `hylla serve` binary:
//! each read a cut item names answers as written, a timed shape ends on the
//! wire by itself, and changing a shape over MCP waits for the person's yes
//! like every other setting (DL-482, DL-483 item 1, DL-631 item 2).
//!
//! No test here depends on a sent byte count: each compares what crossed stdio
//! with the text it must carry.

use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::Duration;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_fe_api::CardDecision;
use hylla_settings::SettingsDb;
use hylla_work::{
    Author, DeclaredColumns, NewCard, NewQuestion, NewWorkNode, WorkEdgeKind, WorkGraph,
    WorkLimits, WorkNode, WorkNodeKind,
};
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

mod common;
mod settings_approval;
mod settings_rows;

use common::{ServeIo, response_ceiling, send_line};
use settings_approval::{Waiting, approve_async, decide, waiting};

const CHANNEL_METHOD: &str = "notifications/claude/channel";
const SET: &str = "hylla_settings_board_channel_shape_set";
const GET: &str = "hylla_settings_board_channel_shape_get";
const CARD: &str = "c-shape";
const TITLE: &str = "shape card";
/// The channel author, and the board's one default recipient.
const ASKER: &str = "orch";
const OWN_ROW: &str = "board.channel_shape.orch";
const DEFAULT_ROW: &str = "board.channel_shape";
const PERSON: &str = "developer";
const INTERVAL_MS: u64 = 50;
const COLUMN: &str = "backlog";
const FIRST: &str = "Hold the migration until X.";
/// What a cut item says first about what it hid.
const CUT: &str = "\nCUT: ";
/// The read an unpinned reader is told to make for an entry, written out so a
/// hint that loses a read goes red.
const READ_ENTRY: &str =
    "hylla_board_entry_get with entry_id = this item_id, or hylla_card_get with this card_id";
/// The same for a card. The seeded orchestrator has only the second read, and an
/// archived card answers only with `include_archived`.
const READ_CARD: &str = "hylla_card_get with this card_id and include_threads false, or \
                         hylla_board_get with card_ids [this card_id], include_threads false, \
                         include_archived true";
/// Words of the set tool's description that must stay true of a late approval.
const LATE_APPROVAL_WORDS: [&str; 4] = [
    "The time starts at this call, not at the approval.",
    "An approval after the end still writes that lapsed value, and the answer still says \
     approved: it replaces any live timed shape, so its base is in force, or the default if it \
     holds none.",
    "With no row of this session's own, that write leaves a row holding no base, which follows \
     the default",
    "with only an older name's row, it leaves a new row holding that row's base.",
];

struct Fixture {
    _dir: tempfile::TempDir,
    data_dir: PathBuf,
    work_db: Utf8PathBuf,
}

impl Fixture {
    /// A data root the CLI has opened, so the default shape row is seeded as
    /// every host seeds it, with a fast poll and the channel author as the
    /// board's default recipient.
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let data_dir = dir.path().join("state");
        std::fs::create_dir_all(&data_dir).expect("data dir");
        settings_rows::settings_set(
            &data_dir,
            "board.channel",
            &format!("{{\"poll_interval_ms\":{INTERVAL_MS}}}"),
        );
        settings_rows::settings_set(
            &data_dir,
            "board.recipients",
            &format!("{{\"default\":[\"{ASKER}\"]}}"),
        );
        let work_db = Utf8PathBuf::from_path_buf(data_dir.join("work.db")).expect("utf8 work db");
        Self {
            _dir: dir,
            data_dir,
            work_db,
        }
    }

    fn cascade(&self) -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
        cascade.push(Layer::from_pairs(std::iter::once((
            "HYLLA_DATA_DIR".to_owned(),
            self.data_dir.to_str().expect("utf8").to_owned(),
        ))));
        cascade
    }

    async fn work(&self) -> WorkGraph {
        WorkGraph::open_at(&self.work_db, &self.cascade())
            .await
            .expect("open work graph")
            .with_author_ids(self.settings().await)
    }

    /// `settings.db` as every host opens it: the serves under test write it too.
    async fn settings(&self) -> SettingsDb {
        let declared = hylla_config::resolve_storage_write_contention(&self.cascade())
            .expect("the storage.write declaration");
        SettingsDb::open_with_lock_budget(
            Utf8PathBuf::from_path_buf(self.data_dir.join("settings.db")).expect("utf8"),
            hylla_settings::OpenLockBudget::from_declared(&declared).expect("budget"),
        )
        .await
        .expect("open settings.db")
    }

    /// A shape row written straight in, as the app writes one, so a test about
    /// the wire does not wait on a request.
    async fn set_row(&self, key: &str, row: Value) {
        self.settings()
            .await
            .setting_set(key, &row)
            .await
            .expect("write a shape row");
    }

    async fn row(&self, key: &str) -> Option<Value> {
        self.settings()
            .await
            .setting_get(key)
            .await
            .expect("read a row")
            .map(|entry| entry.value)
    }
}

fn author(name: &str) -> Author {
    Author::new(name).expect("author")
}

fn limits() -> WorkLimits {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
    WorkLimits::resolve(&cascade).expect("limits")
}

async fn card(work: &WorkGraph, key: &str, by: &str, to: &[&str], body: &str) -> WorkNode {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author: author(by),
            title: TITLE.to_owned(),
            column: COLUMN.to_owned(),
            body: body.to_owned(),
            to: to.iter().map(|s| (*s).to_owned()).collect(),
        },
        &DeclaredColumns::new([COLUMN]).expect("columns"),
    )
    .await
    .expect("card")
}

async fn comment(work: &WorkGraph, on: &NodeRef, key: &str, to: &[&str], body: &str) -> WorkNode {
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: key.to_owned(),
            author: author(PERSON),
            body: body.to_owned(),
            to: to.iter().map(|s| (*s).to_owned()).collect(),
        },
        &[(WorkEdgeKind::On, on.clone())],
    )
    .await
    .expect("comment")
}

type NodeRef = hylla_model::NodeId;

fn question(key: &str, by: &str, body: &str, to: &[&str]) -> NewQuestion {
    NewQuestion {
        key: key.to_owned(),
        author: author(by),
        title: format!("Ask {key}"),
        body: body.to_owned(),
        refs: Vec::new(),
        to: to.iter().map(|s| (*s).to_owned()).collect(),
        terminal: None,
    }
}

/// A text whose first line is [`FIRST`], whose last words are `marker`: they
/// show only if the whole text does, and long enough that a cut saves bytes.
fn long_text(marker: &str) -> String {
    format!("{FIRST}\n\n{}\n{marker}", "One more reason. ".repeat(40))
}

fn rfc3339(at: OffsetDateTime) -> String {
    at.format(&Rfc3339).expect("a time")
}

fn in_seconds(seconds: i64) -> String {
    rfc3339(OffsetDateTime::now_utc() + time::Duration::seconds(seconds))
}

struct Serve {
    child: Child,
    stdin: Option<ChildStdin>,
    io: ServeIo,
    next_id: i64,
    events: std::collections::VecDeque<Value>,
}

impl Serve {
    /// `hylla serve`, watching for `session`.
    fn channel(data_dir: &Path, session: &str) -> Self {
        let mut command = settings_rows::hylla(data_dir);
        command.args(["serve", "--board-channel", session]);
        Self::spawn(command)
    }

    fn spawn(mut command: Command) -> Self {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn hylla serve");
        let stdin = child.stdin.take();
        let io = ServeIo::attach(&mut child);
        let mut serve = Self {
            child,
            stdin,
            io,
            next_id: 1,
            events: std::collections::VecDeque::new(),
        };
        serve.send(&json!({
            "jsonrpc": "2.0", "id": 0, "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "channel-shape-test", "version": "0.1.0"},
            },
        }));
        serve.recv();
        serve.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        serve
    }

    fn send(&mut self, msg: &Value) {
        send_line(self.stdin.as_mut().expect("stdin open"), msg);
    }

    fn recv(&mut self) -> Value {
        self.io.recv_response(&mut self.child, response_ceiling())
    }

    /// One tool call's whole response; a board event arriving meanwhile is kept
    /// for [`Self::next_event`], in order.
    fn call(&mut self, name: &str, args: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": name, "arguments": args},
        }));
        loop {
            let msg = self.recv();
            if msg["method"] == json!(CHANNEL_METHOD) {
                self.events.push_back(msg["params"].clone());
                continue;
            }
            assert_eq!(msg["id"], json!(id), "{name}: {msg}");
            return msg;
        }
    }

    fn tools(&mut self) -> Vec<Value> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": "tools/list", "params": {}}));
        loop {
            let msg = self.recv();
            if msg["method"] == json!(CHANNEL_METHOD) {
                self.events.push_back(msg["params"].clone());
                continue;
            }
            assert_eq!(msg["id"], json!(id), "{msg}");
            return msg["result"]["tools"].as_array().expect("tools").clone();
        }
    }

    fn next_event(&mut self) -> Value {
        if let Some(event) = self.events.pop_front() {
            return event;
        }
        let msg = self.recv();
        assert_eq!(msg["method"], json!(CHANNEL_METHOD), "{msg}");
        msg["params"].clone()
    }

    /// The next event, its text read out.
    fn next_text(&mut self) -> (Value, String) {
        let event = self.next_event();
        let text = event["content"].as_str().expect("content").to_owned();
        (event, text)
    }

    fn finish(mut self) {
        drop(self.stdin.take());
        let status = self.child.wait().expect("wait for hylla serve");
        assert!(status.success(), "hylla serve exited {status:?}");
        self.io.remaining_after_exit();
        self.io.join();
    }
}

fn structured(response: &Value) -> &Value {
    let content = &response["result"]["structuredContent"];
    assert!(content.is_object(), "no structured answer: {response}");
    content
}

/// The typed refusal `response` carries.
fn refusal(response: &Value) -> &str {
    response["error"]["data"]["hylla_error"]
        .as_str()
        .unwrap_or_else(|| panic!("not a typed refusal: {response}"))
}

/// An event's `card_id` and `item_id`.
fn ids(event: &Value) -> (String, String) {
    (
        event["meta"]["card_id"]
            .as_str()
            .expect("card_id")
            .to_owned(),
        event["meta"]["item_id"]
            .as_str()
            .expect("item_id")
            .to_owned(),
    )
}

/// Each call the event's own words name, built from those words alone, so a read
/// that cannot be followed as written cannot pass by a test knowing better. A
/// word no reader could turn into a value stops the test.
fn named_reads(text: &str, event: &Value) -> Vec<(String, Value)> {
    let (card_id, item_id) = ids(event);
    let value_of = |word: &str| match word {
        "this card_id" => json!(card_id),
        "this item_id" => json!(item_id),
        "true" => json!(true),
        "false" => json!(false),
        other => panic!("no reader can give {other:?}: {text}"),
    };
    let (_, hint) = text
        .split_once("Read before you act: ")
        .unwrap_or_else(|| panic!("no read named: {text}"));
    let hint = hint.lines().next().expect("the hint");
    hint.split(", or ")
        .map(|read| {
            let (tool, given) = read
                .split_once(" with ")
                .unwrap_or_else(|| panic!("no arguments in {read:?}"));
            let mut args = serde_json::Map::new();
            for clause in given.split(", ").flat_map(|part| part.split(" and ")) {
                let (name, value) = if clause == "this card_id" {
                    ("card_id", value_of(clause))
                } else if let Some((name, word)) = clause.split_once(" = ") {
                    (name, value_of(word))
                } else if let Some((name, word)) = clause.split_once(" [") {
                    (name, json!([value_of(word.trim_end_matches(']'))]))
                } else {
                    let (name, word) = clause
                        .split_once(' ')
                        .unwrap_or_else(|| panic!("not an argument: {clause:?}"));
                    (name, value_of(word))
                };
                args.insert(name.to_owned(), value);
            }
            (tool.to_owned(), Value::Object(args))
        })
        .collect()
}

/// Each read `text` names reaches the whole item in one call.
fn runs_the_named_reads(serve: &mut Serve, event: &Value, text: &str, marker: &str) {
    for (tool, args) in named_reads(text, event) {
        let reply = serve.call(&tool, args);
        assert!(
            reply.get("error").is_none()
                && reply["result"]["isError"] != json!(true)
                && reply.to_string().contains(marker),
            "{tool} must bring {marker}: {reply}"
        );
    }
}

/// `text` names exactly `read`, whole.
fn names_the_read(text: &str, read: &str) {
    assert!(
        text.ends_with(&format!("Read before you act: {read}")),
        "{text}"
    );
}

/// Stops the test when `end` has passed by the time `what` was seen. Whatever
/// came back before the end was judged inside the period. Whatever comes back
/// after it may fall on either side, so it proves nothing about the shape, and
/// the failure must blame the machine's load, not the shape.
fn seen_inside_the_period(end: OffsetDateTime, what: &str) {
    let now = OffsetDateTime::now_utc();
    assert!(
        now < end,
        "fixture too slow, the shape is not judged: {what} was seen at {}, after the period \
         ended at {}, so it may have gone out on either side of the end",
        rfc3339(now),
        rfc3339(end)
    );
}

/// THE READ-BACK. Every kind a cut can reach names a read that returns all of
/// that one item, and each read runs as the event's own words say to call it. A
/// board change is one short line, so the cost rule keeps it whole; the unit test
/// pins that.
#[tokio::test(flavor = "multi_thread")]
async fn a_preview_reads_back_in_one_call_for_each_kind() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    fixture
        .set_row(
            OWN_ROW,
            json!({"base": {"mode": "preview", "preview_chars": 100}}),
        )
        .await;
    let on = card(&work, CARD, ASKER, &[], "").await;
    let mut serve = Serve::channel(&fixture.data_dir, ASKER);

    comment(&work, &on.id, "said", &[ASKER], &long_text("comment-tail")).await;
    let (event, text) = serve.next_text();
    assert_eq!(event["meta"]["kind"], "comment", "{event}");
    assert!(
        text.contains(CUT) && !text.contains("comment-tail"),
        "{text}"
    );
    names_the_read(&text, READ_ENTRY);
    runs_the_named_reads(&mut serve, &event, &text, "comment-tail");

    work.ask(
        &on.id,
        question("q-theirs", PERSON, &long_text("question-tail"), &[ASKER]),
        &limits(),
        &[],
    )
    .await
    .expect("question");
    let (event, text) = serve.next_text();
    assert_eq!(event["meta"]["kind"], "question", "{event}");
    assert!(
        text.contains(CUT) && !text.contains("question-tail"),
        "{text}"
    );
    names_the_read(&text, READ_ENTRY);
    runs_the_named_reads(&mut serve, &event, &text, "question-tail");

    let mine = work
        .ask(
            &on.id,
            question("q-mine", ASKER, "mine?", &[]),
            &limits(),
            &[],
        )
        .await
        .expect("my question");
    work.answer(&mine, author(PERSON), long_text("answer-tail"))
        .await
        .expect("answer");
    let (event, text) = serve.next_text();
    assert_eq!(event["meta"]["kind"], "answer", "{event}");
    assert!(
        text.contains(CUT) && !text.contains("answer-tail"),
        "{text}"
    );
    names_the_read(&text, READ_ENTRY);
    runs_the_named_reads(&mut serve, &event, &text, "answer-tail");

    work.follow_up(
        &mine.id,
        question("q-follow", PERSON, &long_text("follow-tail"), &[]),
        &limits(),
        &[],
    )
    .await
    .expect("follow-up");
    let (event, text) = serve.next_text();
    assert_eq!(event["meta"]["kind"], "follow_up", "{event}");
    assert!(
        text.contains(CUT) && !text.contains("follow-tail"),
        "{text}"
    );
    names_the_read(&text, READ_ENTRY);
    runs_the_named_reads(&mut serve, &event, &text, "follow-tail");

    card(
        &work,
        "c-addressed",
        PERSON,
        &[ASKER],
        &long_text("card-tail"),
    )
    .await;
    let (event, text) = serve.next_text();
    assert_eq!(event["meta"]["kind"], "card", "{event}");
    assert!(text.contains(CUT) && !text.contains("card-tail"), "{text}");
    names_the_read(&text, READ_CARD);
    runs_the_named_reads(&mut serve, &event, &text, "card-tail");
    serve.finish();
}

/// A pinned agent's schema has no card id: through the gate as a workflow step
/// it reads its preview with exactly the arguments the event names.
#[tokio::test(flavor = "multi_thread")]
async fn a_pinned_agent_reads_its_preview_in_one_call() {
    const AGENT: &str = "step-agent";
    let fixture = Fixture::new();
    let work = fixture.work().await;
    fixture
        .set_row(
            "board.channel_shape.step-agent",
            json!({"base": {"mode": "preview", "preview_chars": 100}}),
        )
        .await;
    let on = card(
        &work,
        CARD,
        PERSON,
        &[AGENT],
        &long_text("pinned-card-tail"),
    )
    .await;

    let ceiling = hylla_settings::shipped_lagom_policies()
        .expect("shipped ceilings")
        .into_iter()
        .find(|p| p.name == "workflow-step")
        .expect("the workflow-step ceiling ships")
        .policy;
    let mut document = serde_json::to_value(&ceiling).expect("policy serializes");
    document["tools"]["hylla_card_get"]["args"] = json!({"card_id": {"pin": CARD}});
    let policy: hylla_harness::Policy = serde_json::from_value(document).expect("policy");
    let record = hylla_harness::mint_gate(
        "workflow-step",
        &policy,
        None,
        hylla_harness::UpstreamCommand {
            command: env!("CARGO_BIN_EXE_hylla").to_owned(),
            args: [
                "serve",
                "--card-id",
                CARD,
                "--agent-id",
                AGENT,
                "--board-channel",
                AGENT,
            ]
            .map(str::to_owned)
            .to_vec(),
            env: Vec::new(),
        },
    )
    .expect("mint");
    let record_path = fixture.data_dir.with_file_name("mint.json");
    std::fs::write(
        &record_path,
        serde_json::to_vec(&record).expect("record serializes"),
    )
    .expect("write the mint record");
    let no_path = fixture.data_dir.with_file_name("empty-path");
    std::fs::create_dir_all(&no_path).expect("create the empty PATH dir");
    let mut command = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"));
    command
        .env("HYLLA_DATA_DIR", &fixture.data_dir)
        .env("PATH", &no_path)
        .args([
            hylla_harness::GATE_SUBCOMMAND,
            hylla_harness::GATE_ACTION,
            "--record",
            record_path.to_str().expect("utf8"),
        ]);
    let mut serve = Serve::spawn(command);

    let tools = serve.tools();
    let card_get = tools
        .iter()
        .find(|t| t["name"] == "hylla_card_get")
        .expect("the pinned read is offered");
    assert!(
        card_get["inputSchema"]["properties"]
            .get("card_id")
            .is_none(),
        "the gate hides the pinned argument: {card_get}"
    );
    assert!(
        !tools.iter().any(|t| t["name"] == "hylla_board_get"),
        "a pinned agent is never told to use the board read"
    );

    let (event, text) = serve.next_text();
    assert_eq!(event["meta"]["kind"], "card", "{event}");
    assert!(
        text.ends_with("hylla_card_get with include_threads false"),
        "{text}"
    );
    assert!(
        !text.contains("this card_id") && !text.contains("hylla_board_get"),
        "{text}"
    );
    let read = serve.call("hylla_card_get", json!({"include_threads": false}));
    assert!(read.to_string().contains("pinned-card-tail"), "{read}");

    comment(
        &work,
        &on.id,
        "to-step",
        &[AGENT],
        &long_text("pinned-entry-tail"),
    )
    .await;
    let (event, text) = serve.next_text();
    assert!(
        text.ends_with("hylla_board_entry_get with entry_id = this item_id"),
        "{text}"
    );
    let (_, item_id) = ids(&event);
    let read = serve.call("hylla_board_entry_get", json!({"entry_id": item_id}));
    assert!(read.to_string().contains("pinned-entry-tail"), "{read}");
    serve.finish();
}

/// The board read a preview names returns that one card, archived or not, and
/// nothing of the rest of the board. The seeded orchestrator has this read and
/// not the card read, which is why a card's hint names both.
#[tokio::test(flavor = "multi_thread")]
async fn a_preview_of_a_card_reads_only_that_card() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    fixture
        .set_row(
            OWN_ROW,
            json!({"base": {"mode": "preview", "preview_chars": 100}}),
        )
        .await;
    card(&work, "c-other", PERSON, &[], &long_text("other-tail")).await;
    let named = card(&work, CARD, PERSON, &[ASKER], &long_text("named-tail")).await;
    let mut serve = Serve::channel(&fixture.data_dir, ASKER);
    let (event, text) = serve.next_text();
    assert!(text.contains(CUT), "{text}");
    names_the_read(&text, READ_CARD);
    let reads = named_reads(&text, &event);
    for (tool, args) in &reads {
        let reply = serve.call(tool, args.clone());
        let said = reply.to_string();
        assert!(
            said.contains("named-tail") && !said.contains("other-tail"),
            "{tool}: {reply}"
        );
    }
    let (_, board_read) = reads
        .iter()
        .find(|(tool, _)| tool == "hylla_board_get")
        .expect("the hint names the board read");
    work.archive_card(&named, author(hylla_work::DEVELOPER))
        .await
        .expect("archive");

    let mut without_archived = board_read.clone();
    without_archived
        .as_object_mut()
        .expect("arguments")
        .remove("include_archived");
    let refused = serve.call("hylla_board_get", without_archived);
    assert!(refused.get("error").is_some(), "the control: {refused}");
    let board = serve.call("hylla_board_get", board_read.clone());
    let said = board.to_string();
    assert!(said.contains("named-tail"), "{board}");
    assert!(!said.contains("other-tail"), "{board}");
    assert_eq!(
        structured(&board)["cards"].as_array().expect("cards").len(),
        1,
        "{board}"
    );
    serve.finish();

    let orchestrator = hylla_settings::shipped_lagom_policies()
        .expect("shipped ceilings")
        .into_iter()
        .find(|p| p.name == "orchestrator")
        .expect("the orchestrator ceiling ships")
        .policy;
    let document = serde_json::to_value(&orchestrator).expect("policy serializes");
    assert_eq!(document["tools"]["hylla_board_get"]["presence"], "keep");
    assert_eq!(document["tools"]["hylla_card_get"]["presence"], "drop");
}

/// With the no-prompt entry held (Q1), a timed set waits like any setting:
/// nothing is written until the yes. After it the shape holds on the wire, and
/// it ends by itself, with no write and no restart.
#[tokio::test(flavor = "multi_thread")]
async fn a_timed_shape_set_waits_for_approval_then_takes_effect_and_reverts() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    let on = card(&work, CARD, ASKER, &[], "").await;
    let mut serve = Serve::channel(&fixture.data_dir, ASKER);

    let asked = serve.call(
        SET,
        json!({"shape": "preview", "preview_chars": 100, "for_seconds": 15}),
    );
    let request = waiting(&asked);
    assert_eq!(fixture.row(OWN_ROW).await, None, "nothing before the yes");
    let once = approve_async(&fixture.data_dir, &asked).await;
    assert_eq!(once["source"], "name_timed", "{once}");
    let (answer, text) = serve.next_text();
    assert_eq!(answer["meta"]["kind"], "answer", "{answer}");
    assert_eq!(
        answer["meta"]["question_id"],
        json!(request.question),
        "{answer}"
    );
    assert!(
        !text.contains(CUT),
        "a settings decision goes whole: {text}"
    );
    let stored = fixture.row(OWN_ROW).await.expect("the yes wrote it");
    let until = OffsetDateTime::parse(stored["timed"]["until"].as_str().expect("until"), &Rfc3339)
        .expect("an end");

    comment(&work, &on.id, "during", &[ASKER], &long_text("during-tail")).await;
    let (_, text) = serve.next_text();
    seen_inside_the_period(until, "the event for a comment");
    assert!(
        text.contains(CUT) && !text.contains("during-tail"),
        "the shape holds on the wire: {text}"
    );
    let live = serve.call(GET, json!({}));
    seen_inside_the_period(until, "the read of what holds");
    assert_eq!(structured(&live)["source"], "name_timed", "{live}");

    let left = until - OffsetDateTime::now_utc();
    if left.is_positive() {
        tokio::time::sleep(Duration::from_secs_f64(left.as_seconds_f64())).await;
    }
    comment(&work, &on.id, "after", &[ASKER], &long_text("after-tail")).await;
    let (_, text) = serve.next_text();
    assert!(
        text.ends_with("after-tail") && !text.contains(CUT),
        "the end reverts it with no restart: {text}"
    );
    assert_eq!(
        fixture.row(OWN_ROW).await,
        Some(stored),
        "the end writes nothing"
    );
    let ended = serve.call(GET, json!({}));
    assert_eq!(structured(&ended)["source"], "default_base", "{ended}");
    serve.finish();
}

/// Asks for one second of a preview, waits past that second, then says yes.
/// Time only moves forward, so nothing here races. Orch's answer is the one
/// judged at the ask, so it still reads as if the shape took effect.
async fn approve_after_the_end(fixture: &Fixture, serve: &mut Serve) {
    let asked = serve.call(
        SET,
        json!({"shape": "preview", "preview_chars": 100, "for_seconds": 1}),
    );
    waiting(&asked);
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    let once = approve_async(&fixture.data_dir, &asked).await;
    assert_eq!(
        once["source"], "name_timed",
        "the answer is as of the ask: {once}"
    );
    let (answer, text) = serve.next_text();
    assert_eq!(answer["meta"]["kind"], "answer", "{answer}");
    assert!(
        text.contains("Approved."),
        "orch still reads approved: {text}"
    );
}

/// LIMIT, until Q1 rules the fix for a lapsed change: a late yes writes the
/// lapsed value over a live timed shape, so that shape ends at once and the row's
/// base is in force, while orch reads approved. The tool's words must say so.
#[tokio::test(flavor = "multi_thread")]
async fn a_late_approval_over_a_live_timed_shape_ends_it_limit() {
    let fixture = Fixture::new();
    let live_end = in_seconds(3600);
    fixture
        .set_row(
            OWN_ROW,
            json!({
                "base": {"mode": "preview", "preview_chars": 200},
                "timed": {"mode": "preview", "preview_chars": 50, "until": live_end},
            }),
        )
        .await;
    let mut serve = Serve::channel(&fixture.data_dir, ASKER);
    let tools = serve.tools();
    let said = tools
        .iter()
        .find(|t| t["name"] == SET)
        .expect("the set tool is offered")["description"]
        .as_str()
        .expect("a description")
        .to_owned();
    for words in LATE_APPROVAL_WORDS {
        assert!(said.contains(words), "{words:?} is not in {said}");
    }

    let before = serve.call(GET, json!({}));
    assert_eq!(structured(&before)["source"], "name_timed", "{before}");
    assert_eq!(structured(&before)["until"], json!(live_end), "{before}");

    approve_after_the_end(&fixture, &mut serve).await;

    let stored = fixture.row(OWN_ROW).await.expect("the row stays");
    assert_eq!(
        stored["timed"]["preview_chars"], 100,
        "the lapsed value: {stored}"
    );
    assert_eq!(stored["base"]["preview_chars"], 200, "{stored}");
    let read = serve.call(GET, json!({}));
    let read = structured(&read);
    assert_eq!(read["row"], OWN_ROW, "{read}");
    assert_eq!(read["preview_chars"], 200, "{read}");
    assert_eq!(read["source"], "name_base", "{read}");
    assert_eq!(read["until"], Value::Null, "{read}");
    serve.finish();
}

/// LIMIT, until Q1 rules the fix for a lapsed change: a late yes over a live
/// timed shape on a row with no base ends that shape at once, and the default is
/// in force, while orch reads approved.
#[tokio::test(flavor = "multi_thread")]
async fn a_late_approval_over_a_live_timed_shape_with_no_base_follows_the_default_limit() {
    let fixture = Fixture::new();
    fixture
        .set_row(
            DEFAULT_ROW,
            json!({"base": {"mode": "preview", "preview_chars": 33}}),
        )
        .await;
    fixture
        .set_row(
            OWN_ROW,
            json!({"timed": {"mode": "preview", "preview_chars": 50, "until": in_seconds(3600)}}),
        )
        .await;
    let mut serve = Serve::channel(&fixture.data_dir, ASKER);
    let before = serve.call(GET, json!({}));
    assert_eq!(structured(&before)["source"], "name_timed", "{before}");
    assert_eq!(structured(&before)["preview_chars"], 50, "{before}");

    approve_after_the_end(&fixture, &mut serve).await;

    let stored = fixture.row(OWN_ROW).await.expect("the row stays");
    assert_eq!(
        stored["timed"]["preview_chars"], 100,
        "the lapsed value: {stored}"
    );
    assert_eq!(stored.get("base"), None, "{stored}");
    let read = serve.call(GET, json!({}));
    let read = structured(&read);
    assert_eq!(read["row"], OWN_ROW, "{read}");
    assert_eq!(read["preview_chars"], 33, "{read}");
    assert_eq!(read["source"], "default_base", "{read}");
    assert_eq!(read["until"], Value::Null, "{read}");
    serve.finish();
}

/// LIMIT, until Q1 rules the fix for a lapsed change: with no row, a late yes
/// leaves a row holding no base and a lapsed value. The session follows the
/// default, a later change to it included, and the read names the new row.
#[tokio::test(flavor = "multi_thread")]
async fn a_late_approval_with_no_row_leaves_a_row_with_no_base_limit() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    let on = card(&work, CARD, ASKER, &[], "").await;
    let mut serve = Serve::channel(&fixture.data_dir, ASKER);

    approve_after_the_end(&fixture, &mut serve).await;

    let stored = fixture.row(OWN_ROW).await.expect("the yes applied it");
    assert_eq!(stored.get("base"), None, "{stored}");
    let read = serve.call(GET, json!({}));
    let read = structured(&read);
    assert_eq!(read["row"], OWN_ROW, "{read}");
    assert_eq!(read["shape"], "full", "{read}");
    assert_eq!(read["source"], "default_base", "{read}");
    assert_eq!(read["until"], Value::Null, "{read}");
    comment(&work, &on.id, "whole", &[ASKER], &long_text("whole-tail")).await;
    let (_, text) = serve.next_text();
    assert!(
        text.ends_with("whole-tail") && !text.contains(CUT),
        "{text}"
    );

    fixture
        .set_row(
            DEFAULT_ROW,
            json!({"base": {"mode": "preview", "preview_chars": 33}}),
        )
        .await;
    let read = serve.call(GET, json!({}));
    let read = structured(&read);
    assert_eq!(read["preview_chars"], 33, "it follows the default: {read}");
    assert_eq!(read["source"], "default_base", "{read}");
    serve.finish();
}

/// LIMIT, until Q1 rules the fix for a lapsed change: with only an older name's
/// row, a late yes leaves a new row under the current name holding that row's
/// base. The shape does not move, and the older row is left alone.
#[tokio::test(flavor = "multi_thread")]
async fn a_late_approval_with_only_an_alias_row_copies_its_base_limit() {
    const ALIAS_ROW: &str = "board.channel_shape.orchestrator";
    let fixture = Fixture::new();
    let old = json!({"base": {"mode": "preview", "preview_chars": 200}});
    fixture.set_row(ALIAS_ROW, old.clone()).await;
    let mut serve = Serve::channel(&fixture.data_dir, ASKER);
    let before = serve.call(GET, json!({}));
    assert_eq!(structured(&before)["row"], ALIAS_ROW, "{before}");

    approve_after_the_end(&fixture, &mut serve).await;

    let stored = fixture.row(OWN_ROW).await.expect("a new row");
    assert_eq!(stored["base"], old["base"], "{stored}");
    assert_eq!(fixture.row(ALIAS_ROW).await, Some(old));
    let read = serve.call(GET, json!({}));
    let read = structured(&read);
    assert_eq!(read["row"], OWN_ROW, "{read}");
    assert_eq!(read["preview_chars"], 200, "{read}");
    assert_eq!(read["source"], "name_base", "{read}");
    assert_eq!(read["until"], Value::Null, "{read}");
    serve.finish();
}

/// What goes out on the wire walks every name a session goes by, as the read of
/// what holds does: an older name's row counts while the current name has none.
#[tokio::test(flavor = "multi_thread")]
async fn an_item_for_a_session_with_only_an_alias_row_goes_by_that_row() {
    const ALIAS_ROW: &str = "board.channel_shape.orchestrator";
    let fixture = Fixture::new();
    let work = fixture.work().await;
    fixture
        .set_row(
            ALIAS_ROW,
            json!({"base": {"mode": "preview", "preview_chars": 100}}),
        )
        .await;
    let on = card(&work, CARD, ASKER, &[], "").await;
    let mut serve = Serve::channel(&fixture.data_dir, ASKER);
    comment(&work, &on.id, "said", &[ASKER], &long_text("alias-tail")).await;
    let (event, text) = serve.next_text();
    assert_eq!(event["meta"]["kind"], "comment", "{event}");
    assert!(
        text.contains(CUT) && !text.contains("alias-tail"),
        "the older name's row decides the shape: {text}"
    );
    assert_eq!(text.lines().nth(1), Some(FIRST), "{text}");
    serve.finish();
}

/// A restart reads the stored end: a live timed shape still holds, a lapsed one
/// does not, and no flag is left to flip.
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_keeps_a_live_timed_shape_and_drops_a_lapsed_one() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    let on = card(&work, CARD, ASKER, &[], "").await;
    fixture
        .set_row(
            OWN_ROW,
            json!({"timed": {"mode": "preview", "preview_chars": 100, "until": in_seconds(3600)}}),
        )
        .await;
    let said = comment(&work, &on.id, "live", &[ASKER], &long_text("live-tail")).await;
    let mut serve = Serve::channel(&fixture.data_dir, ASKER);
    let (_, text) = serve.next_text();
    assert!(text.contains(CUT), "{text}");
    serve.call(
        "hylla_card_ack",
        json!({"card_key": CARD, "item_id": said.id.to_string()}),
    );
    serve.finish();

    let mut serve = Serve::channel(&fixture.data_dir, ASKER);
    let read = serve.call(GET, json!({}));
    assert_eq!(structured(&read)["source"], "name_timed", "{read}");
    serve.finish();

    fixture
        .set_row(
            OWN_ROW,
            json!({"timed": {"mode": "preview", "preview_chars": 100, "until": in_seconds(-1)}}),
        )
        .await;
    comment(&work, &on.id, "lapsed", &[ASKER], &long_text("lapsed-tail")).await;
    let mut serve = Serve::channel(&fixture.data_dir, ASKER);
    let (_, text) = serve.next_text();
    assert!(
        text.ends_with("lapsed-tail") && !text.contains(CUT),
        "{text}"
    );
    serve.finish();
}

/// The class stays orch-only: a pinned serve and a bound serve refuse the tool
/// before anything is asked.
#[tokio::test(flavor = "multi_thread")]
async fn shape_set_is_refused_on_a_pinned_and_a_bound_serve() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work, CARD, PERSON, &[], "").await;
    let mut command = settings_rows::hylla(&fixture.data_dir);
    command.args([
        "serve",
        "--card-id",
        CARD,
        "--agent-id",
        "step",
        "--board-channel",
        "step",
    ]);
    let mut pinned = Serve::spawn(command);
    let refused = pinned.call(SET, json!({"shape": "full"}));
    assert_eq!(refusal(&refused), "settings-admin-forbidden", "{refused}");
    pinned.finish();

    settings_rows::declare_embedding(&fixture.data_dir);
    let mut command = settings_rows::hylla(&fixture.data_dir);
    command.args([
        "serve",
        "--artifact-id",
        "github.com/hylla-io/shape",
        "--branch",
        "main",
        "--version-pin",
        "@LATEST",
    ]);
    let mut bound = Serve::spawn(command);
    let refused = bound.call(SET, json!({"shape": "full"}));
    assert_eq!(refusal(&refused), "settings-admin-forbidden", "{refused}");
    bound.finish();
    assert_eq!(fixture.row("board.channel_shape.step").await, None);
}

/// A shape changes the asking session and no other: it takes no name, and
/// another session's items stay as they were.
#[tokio::test(flavor = "multi_thread")]
async fn shape_set_changes_only_its_own_channel() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    let on = card(&work, CARD, ASKER, &[], "").await;
    let default_before = fixture.row(DEFAULT_ROW).await.expect("seeded");
    let mut orch = Serve::channel(&fixture.data_dir, ASKER);
    let mut planner = Serve::channel(&fixture.data_dir, "planner");

    let named = orch.call(SET, json!({"shape": "full", "name": "planner"}));
    assert!(
        named.get("error").is_some() || named["result"]["isError"] == json!(true),
        "a name is no argument: {named}"
    );
    assert!(
        !named.to_string().contains("waiting_for_approval"),
        "{named}"
    );

    let asked = orch.call(SET, json!({"shape": "preview", "preview_chars": 100}));
    approve_async(&fixture.data_dir, &asked).await;
    orch.next_event();

    assert!(fixture.row(OWN_ROW).await.is_some());
    assert_eq!(fixture.row("board.channel_shape.planner").await, None);
    assert_eq!(fixture.row(DEFAULT_ROW).await, Some(default_before));

    comment(
        &work,
        &on.id,
        "both",
        &[ASKER, "planner"],
        &long_text("both-tail"),
    )
    .await;
    let (_, text) = orch.next_text();
    assert!(text.contains(CUT) && !text.contains("both-tail"), "{text}");
    let (_, text) = planner.next_text();
    assert!(text.ends_with("both-tail") && !text.contains(CUT), "{text}");
    orch.finish();
    planner.finish();
}

/// While Q1 is open no setter is exempt, this one included: each waits, and the
/// registry's whole family still asks.
#[tokio::test(flavor = "multi_thread")]
async fn every_setter_still_asks_while_the_exemption_is_held() {
    let fixture = Fixture::new();
    let settings = fixture.settings().await;
    let mut serve = Serve::channel(&fixture.data_dir, ASKER);
    let before = settings.board_sessions().await.expect("window");
    let control = serve.call(
        "hylla_settings_board_sessions_set",
        json!({"shown_days": 9}),
    );
    waiting(&control);
    assert_eq!(settings.board_sessions().await.expect("window"), before);
    let shape = serve.call(SET, json!({"shape": "preview", "preview_chars": 100}));
    waiting(&shape);
    assert_eq!(fixture.row(OWN_ROW).await, None);
    serve.finish();

    use hylla_mcp::registry::{REGISTRY, ToolCategory};
    use hylla_mcp::tools::settings_request::{NOT_A_SETTING, REQUEST_TOOL, needs_approval};
    for spec in REGISTRY {
        let setter = spec.category == ToolCategory::Settings
            && spec.mutating
            && spec.wire_name != REQUEST_TOOL
            && !NOT_A_SETTING
                .iter()
                .any(|(name, _)| *name == spec.wire_name);
        assert_eq!(needs_approval(spec.wire_name), setter, "{}", spec.wire_name);
    }
    assert!(needs_approval(SET));
    assert!(!needs_approval(GET));
}

/// Pins a named gap, not the contract's record: the attributed audit row is not
/// built, and that question is orch's. Today the audit stream has only the
/// call's own row, under the client's name, which cannot say whose row or until
/// when. The request card says both, in the person's words.
#[tokio::test(flavor = "multi_thread")]
async fn the_shape_change_is_recorded_by_its_call_and_its_request() {
    let fixture = Fixture::new();
    let mut serve = Serve::channel(&fixture.data_dir, ASKER);
    let asked = serve.call(
        SET,
        json!({"shape": "preview", "preview_chars": 100, "for_seconds": 600}),
    );
    let request: Waiting = waiting(&asked);
    let words = request.body["changes_in_words"].to_string();
    assert!(words.contains("How board items reach orch"), "{words}");
    assert!(words.contains("First line only"), "{words}");
    assert!(words.contains(" UTC"), "the end reads as a time: {words}");
    for raw in ["board.channel_shape", "value.timed"] {
        assert!(!words.contains(raw), "{raw} in {words}");
    }
    let shown = request.body["changes"].to_string();
    assert!(
        shown.contains(OWN_ROW),
        "the stored name stays beside the words: {shown}"
    );

    let refused = serve.call(SET, json!({"shape": "preview"}));
    assert_eq!(refusal(&refused), "invalid-declaration", "{refused}");
    serve.finish();
    assert_eq!(fixture.row(OWN_ROW).await, None, "neither call wrote");

    let audit = rusqlite::Connection::open(fixture.data_dir.join("audit.db")).expect("audit.db");
    audit
        .busy_timeout(Duration::from_secs(10))
        .expect("busy timeout");
    let rows: i64 = audit
        .query_row(
            "SELECT count(*) FROM tool_calls WHERE tool_name = ?1",
            [SET],
            |row| row.get(0),
        )
        .expect("read tool_calls");
    assert_eq!(rows, 2, "one row per call, the trial adding none");
    let attributed: i64 = audit
        .query_row(
            "SELECT count(*) FROM tool_calls WHERE tool_name = ?1 AND args_json LIKE '%board_name%'",
            [SET],
            |row| row.get(0),
        )
        .expect("read tool_calls");
    assert_eq!(attributed, 0, "the attributed row is not built");
}

/// A card going private after its preview hides the rest: each named read and
/// the ack refuse, and nothing of the card leaks. The reader knows only that the
/// read failed; that is the named limit.
#[tokio::test(flavor = "multi_thread")]
async fn a_card_going_private_after_a_preview_refuses_read_and_ack_and_leaks_nothing() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    let settings = fixture.settings().await;
    fixture
        .set_row(
            OWN_ROW,
            json!({"base": {"mode": "preview", "preview_chars": 100}}),
        )
        .await;
    let on = card(&work, CARD, PERSON, &[], "").await;
    let said = comment(&work, &on.id, "said", &[ASKER], &long_text("secret-tail")).await;
    let mut serve = Serve::channel(&fixture.data_dir, ASKER);
    let (event, text) = serve.next_text();
    assert!(text.contains(CUT), "{text}");
    let (_, item_id) = ids(&event);
    assert_eq!(item_id, said.id.to_string());

    let on = work.node(&on.id).await.expect("read");
    hylla_work::Board::new(&work, &settings)
        .place(&on, &author(hylla_work::DEVELOPER), "drafts", None)
        .await
        .expect("into the person's own column");

    let entry = serve.call("hylla_board_entry_get", json!({"entry_id": item_id}));
    assert_eq!(refusal(&entry), "entry-not-found", "{entry}");
    assert!(!entry.to_string().contains("secret-tail"), "{entry}");
    let read = serve.call("hylla_card_get", json!({"card_id": CARD}));
    assert_eq!(refusal(&read), "card-not-found", "{read}");
    assert!(!read.to_string().contains("secret-tail"), "{read}");
    let ack = serve.call(
        "hylla_card_ack",
        json!({"card_key": CARD, "item_id": item_id}),
    );
    assert_eq!(refusal(&ack), "card-not-found", "{ack}");

    // The one line that still goes out names no read it would be refused.
    let (line, text) = serve.next_text();
    assert_eq!(line["meta"]["kind"], "board_change", "{line}");
    assert!(!text.contains(CUT) && !text.contains("hylla_"), "{text}");
    serve.finish();
}

/// A card deleted after its preview: the rest is gone. Each read says not found
/// and leaks nothing. "Not found" does not say why; that is the named limit.
#[tokio::test(flavor = "multi_thread")]
async fn a_card_deleted_after_a_preview_reads_not_found_and_leaks_nothing() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    fixture
        .set_row(
            OWN_ROW,
            json!({"base": {"mode": "preview", "preview_chars": 100}}),
        )
        .await;
    let on = card(&work, CARD, PERSON, &[], "").await;
    comment(&work, &on.id, "said", &[ASKER], &long_text("gone-tail")).await;
    let mut serve = Serve::channel(&fixture.data_dir, ASKER);
    let (event, text) = serve.next_text();
    assert!(text.contains(CUT), "{text}");
    let (_, item_id) = ids(&event);

    let board = serve.call("hylla_board_get", json!({"card_ids": [CARD]}));
    let version = structured(&board)["cards"][0]["version"].clone();
    let deleted = serve.call(
        "hylla_card_delete",
        json!({"card_key": CARD, "version": version, "thread": [item_id]}),
    );
    assert!(deleted.get("error").is_none(), "{deleted}");

    let entry = serve.call("hylla_board_entry_get", json!({"entry_id": item_id}));
    assert_eq!(refusal(&entry), "entry-not-found", "{entry}");
    assert!(!entry.to_string().contains("gone-tail"), "{entry}");
    let read = serve.call("hylla_card_get", json!({"card_id": CARD}));
    assert_eq!(refusal(&read), "card-not-found", "{read}");
    assert!(!read.to_string().contains("gone-tail"), "{read}");
    serve.finish();
}

/// The batch the shape exists for: several answers arrive as one line each.
/// DL-699's batch send is not built, so these are separate answers; each is its
/// own event, its own CUT line, and its own ack.
#[tokio::test(flavor = "multi_thread")]
async fn a_batch_of_answers_arrives_as_one_line_each() {
    const ANSWERS: usize = 5;
    let fixture = Fixture::new();
    let work = fixture.work().await;
    fixture
        .set_row(
            OWN_ROW,
            json!({"base": {"mode": "preview", "preview_chars": 100}}),
        )
        .await;
    let on = card(&work, CARD, ASKER, &[], "").await;
    for n in 0..ANSWERS {
        let asked = work
            .ask(
                &on.id,
                question(&format!("q-{n}"), ASKER, "which?", &[]),
                &limits(),
                &[],
            )
            .await
            .expect("question");
        work.answer(
            &asked,
            author(PERSON),
            long_text(&format!("answer-{n}-tail")),
        )
        .await
        .expect("answer");
    }
    let mut serve = Serve::channel(&fixture.data_dir, ASKER);
    for _ in 0..ANSWERS {
        let (event, text) = serve.next_text();
        assert_eq!(event["meta"]["kind"], "answer", "{event}");
        let said: Vec<&str> = text.lines().collect();
        assert_eq!(said.len(), 3, "head, line, CUT: {text}");
        assert_eq!(said[1], FIRST, "{text}");
        assert!(said[2].starts_with("CUT: "), "{text}");
        let (_, item_id) = ids(&event);
        let acked = serve.call(
            "hylla_card_ack",
            json!({"card_key": CARD, "item_id": item_id}),
        );
        assert_eq!(structured(&acked)["written"], json!(true), "{acked}");
    }
    serve.finish();
}

/// On a channel serve, the tool asks, writes no row before the yes, and after it
/// the one changed row is its own. A call that changes nothing asks no one.
#[tokio::test(flavor = "multi_thread")]
async fn the_shape_tool_writes_only_its_own_row() {
    let fixture = Fixture::new();
    let settings = fixture.settings().await;
    let mut serve = Serve::channel(&fixture.data_dir, ASKER);

    let unchanged = serve.call(SET, json!({"shape": "default"}));
    assert_ne!(unchanged["result"]["isError"], json!(true), "{unchanged}");
    assert_eq!(
        structured(&unchanged)["row"],
        Value::Null,
        "nothing to ask: {unchanged}"
    );

    let before = declared_rows(&settings).await;
    let asked = serve.call(SET, json!({"shape": "preview", "preview_chars": 100}));
    let request = waiting(&asked);
    assert_eq!(
        declared_rows(&settings).await,
        before,
        "nothing before the yes"
    );
    let changes = request.body["changes"].as_array().expect("changes");
    assert!(!changes.is_empty(), "{}", request.body);
    for change in changes {
        assert_eq!(
            change["setting"],
            format!("settings · {OWN_ROW}"),
            "{change}"
        );
    }

    approve_async(&fixture.data_dir, &asked).await;
    let after = declared_rows(&settings).await;
    assert!(
        before.iter().all(|row| after.contains(row)),
        "the yes changed a row it did not show"
    );
    let shape_rows: Vec<&str> = after
        .iter()
        .map(|(key, _)| key.as_str())
        .filter(|key| key.starts_with(DEFAULT_ROW) && *key != DEFAULT_ROW)
        .collect();
    assert_eq!(shape_rows, [OWN_ROW], "only its own row");
    serve.finish();
}

/// Every declared row. The session's name rows move on their own: a liveness mark
/// on a timer, and a writer's id the first time it writes.
async fn declared_rows(settings: &SettingsDb) -> Vec<(String, Value)> {
    settings
        .setting_list(None)
        .await
        .expect("list")
        .items
        .into_iter()
        .filter(|entry| {
            !entry
                .key
                .starts_with(hylla_settings::BOARD_IDENTITY_KEY_PREFIX)
                && !entry
                    .key
                    .starts_with(hylla_settings::BOARD_AUTHOR_KEY_PREFIX)
        })
        .map(|entry| (entry.key, entry.value))
        .collect()
}

/// What is live and why, from each source, and refused with no channel.
#[tokio::test(flavor = "multi_thread")]
async fn shape_get_shows_the_source_and_the_end() {
    let fixture = Fixture::new();
    let mut serve = Serve::channel(&fixture.data_dir, ASKER);
    let read = serve.call(GET, json!({}));
    let got = structured(&read);
    assert_eq!(got["session"], ASKER, "{read}");
    assert_eq!(got["row"], Value::Null, "{read}");
    assert_eq!(got["shape"], "full", "{read}");
    assert_eq!(got["source"], "default_base", "{read}");
    assert_eq!(got["until"], Value::Null, "{read}");

    let end = in_seconds(3600);
    let timed = json!({"mode": "preview", "preview_chars": 7, "until": end});
    fixture
        .set_row(
            DEFAULT_ROW,
            json!({"base": {"mode": "full"}, "timed": timed}),
        )
        .await;
    let read = serve.call(GET, json!({}));
    let got = structured(&read);
    assert_eq!(got["source"], "default_timed", "{read}");
    assert_eq!(got["until"], json!(end), "{read}");
    fixture
        .set_row(DEFAULT_ROW, json!({"base": {"mode": "full"}}))
        .await;

    fixture
        .set_row(
            OWN_ROW,
            json!({"base": {"mode": "preview", "preview_chars": 200}, "timed": timed}),
        )
        .await;
    let read = serve.call(GET, json!({}));
    let got = structured(&read);
    assert_eq!(got["row"], OWN_ROW, "{read}");
    assert_eq!(got["shape"], "preview", "{read}");
    assert_eq!(got["preview_chars"], 7, "{read}");
    assert_eq!(got["source"], "name_timed", "{read}");
    assert_eq!(got["until"], json!(end), "{read}");

    fixture
        .set_row(
            OWN_ROW,
            json!({"base": {"mode": "preview", "preview_chars": 200}}),
        )
        .await;
    let read = serve.call(GET, json!({}));
    let got = structured(&read);
    assert_eq!(got["preview_chars"], 200, "{read}");
    assert_eq!(got["source"], "name_base", "{read}");
    assert_eq!(got["until"], Value::Null, "{read}");
    serve.finish();

    let mut off = Serve::spawn({
        let mut command = settings_rows::hylla(&fixture.data_dir);
        command.arg("serve");
        command
    });
    for (tool, args) in [(GET, json!({})), (SET, json!({"shape": "full"}))] {
        let refused = off.call(tool, args);
        assert_eq!(refusal(&refused), "board-channel-off", "{tool}: {refused}");
    }
    off.finish();
}

/// A timed preview over a preview base ends on the wire at the base's length,
/// with no restart. The first proof that settings alone do not give.
#[tokio::test(flavor = "multi_thread")]
async fn a_timed_preview_over_a_base_returns_to_it_on_the_wire() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    let on = card(&work, CARD, ASKER, &[], "").await;
    let body = format!("{}\n{}", "ab".repeat(150), "tail ".repeat(100));
    let mut serve = Serve::channel(&fixture.data_dir, ASKER);
    // The period starts only once the serve has answered, so a slow start cannot
    // spend it.
    let end = OffsetDateTime::now_utc() + time::Duration::seconds(10);
    fixture
        .set_row(
            OWN_ROW,
            json!({
                "base": {"mode": "preview", "preview_chars": 200},
                "timed": {"mode": "preview", "preview_chars": 8, "until": rfc3339(end)},
            }),
        )
        .await;
    comment(&work, &on.id, "during", &[ASKER], &body).await;
    let (_, text) = serve.next_text();
    seen_inside_the_period(end, "the event for a comment");
    assert_eq!(text.lines().nth(1), Some("abababab…"), "{text}");

    let left = end - OffsetDateTime::now_utc();
    if left.is_positive() {
        tokio::time::sleep(Duration::from_secs_f64(left.as_seconds_f64())).await;
    }
    comment(&work, &on.id, "after", &[ASKER], &body).await;
    let (_, text) = serve.next_text();
    let base_line = format!("{}…", "ab".repeat(100));
    assert_eq!(text.lines().nth(1), Some(base_line.as_str()), "{text}");
    serve.finish();
}

/// A person's decision on a settings request goes whole under any shape: a
/// denial's words are the decision, and no read need bring them.
#[tokio::test(flavor = "multi_thread")]
async fn a_settings_decision_keeps_its_reason_under_preview() {
    let fixture = Fixture::new();
    fixture
        .set_row(
            DEFAULT_ROW,
            json!({"base": {"mode": "preview", "preview_chars": 1}}),
        )
        .await;
    let mut serve = Serve::channel(&fixture.data_dir, ASKER);
    let request = waiting(&serve.call(
        "hylla_settings_board_sessions_set",
        json!({"shown_days": 9}),
    ));
    let reason = format!("Not nine. {}Use a week.", "Here is why. ".repeat(50));
    decide(&fixture.data_dir, &request, CardDecision::Deny, &reason)
        .await
        .expect("deny");
    let (event, text) = serve.next_text();
    assert_eq!(event["meta"]["kind"], "answer", "{event}");
    assert!(text.ends_with(&reason), "{text}");
    assert!(!text.contains(CUT) && !text.contains("hylla_"), "{text}");
    serve.finish();
}

/// A body at the declared limit crosses stdio whole under the whole-text shape,
/// cut under a preview, and read back whole: a line this long is what a bounded
/// transport would break first (DL-628).
#[tokio::test(flavor = "multi_thread")]
async fn a_body_at_the_limit_crosses_stdio_whole_cut_and_read_back() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    let on = card(&work, CARD, ASKER, &[], "").await;
    let limit = limits().body_max_chars();
    let head_line = format!("{FIRST}\n");
    let body = format!(
        "{head_line}{}",
        "語".repeat(limit - head_line.chars().count())
    );
    assert_eq!(body.chars().count(), limit);
    let mut serve = Serve::channel(&fixture.data_dir, ASKER);

    comment(&work, &on.id, "whole", &[ASKER], &body).await;
    let (_, text) = serve.next_text();
    assert_eq!(
        text,
        format!("{PERSON} commented on {CARD} \"{TITLE}\":\n{body}"),
        "the whole text crosses unchanged"
    );

    fixture
        .set_row(
            OWN_ROW,
            json!({"base": {"mode": "preview", "preview_chars": 100}}),
        )
        .await;
    comment(&work, &on.id, "cut", &[ASKER], &body).await;
    let (event, text) = serve.next_text();
    assert!(
        text.len() < 1_000,
        "cut, not sent whole: {} bytes",
        text.len()
    );
    assert_eq!(text.lines().nth(1), Some(FIRST), "{text}");
    let unseen = limit - FIRST.chars().count();
    assert!(
        text.contains(&format!("CUT: {unseen} more characters unseen.")),
        "{text}"
    );
    let (_, item_id) = ids(&event);
    let read = serve.call("hylla_board_entry_get", json!({"entry_id": item_id}));
    assert_eq!(
        structured(&read)["entry"]["body"],
        json!(body),
        "the read returns all of it: {} bytes",
        read.to_string().len()
    );
    serve.finish();
}
