//! The board's queue through the real binary, over its real stdio transport.
//!
//! A session kept open across another process's write sees what a live agent
//! sees. A session closed and started again sees what a restart sees. Every
//! write comes from its own process, as it does on a live board.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_settings::{OpenLockBudget, SettingsDb};
use hylla_work::{Author, DeclaredColumns, NewCard, WorkGraph, WorkNodeKind};
use serde_json::{Value, json};

mod common;
mod settings_rows;

use common::{ServeIo, response_ceiling, send_line};

const ORCH: &str = "orchestrator";
const SET: &str = "hylla_assignment_set";
const NEXT: &str = "hylla_board_next";
const AVAILABLE: &str = "hylla_board_available";
const REPORT: &str = "hylla_assignment_report";
const HOLES: &str = "hylla_board_holes";
const QUEUE: &str = "hylla_board_queue";
const CHANNEL_METHOD: &str = "notifications/claude/channel";
const SENT_AGAIN: &str = "(sent again: not yet acknowledged)";
const POLL_MS: u64 = 100;
/// Longer than the test runner lets a test live. A session's first poll waits one
/// whole interval, and that poll ends a session whose name has become an alias, so a
/// test of what such a session still answers needs this to find it running.
const NO_POLL_MS: u64 = 600_000;
/// The name the shipped `board.queue` row writes its lines as.
const QUEUE_WRITER: &str = "queue";
/// The shipped queue's holder.
const HOLDER: &str = "orch";

struct Env {
    _dir: tempfile::TempDir,
    data_dir: PathBuf,
}

fn env() -> Env {
    env_polling(POLL_MS)
}

fn env_polling(poll_ms: u64) -> Env {
    let dir = tempfile::tempdir().expect("tempdir");
    let data_dir = dir.path().join("state");
    std::fs::create_dir_all(&data_dir).expect("data dir");
    settings_rows::settings_set(
        &data_dir,
        "board.channel",
        &format!("{{\"poll_interval_ms\":{poll_ms}}}"),
    );
    Env {
        _dir: dir,
        data_dir,
    }
}

/// A `hylla serve` session, initialized, its input open until it is closed. A
/// channel event that arrives during a call waits for [`Self::next_event`], as
/// a client holds one for its next turn.
struct Session {
    child: Child,
    stdin: Option<ChildStdin>,
    io: ServeIo,
    next_id: u64,
    events: VecDeque<Value>,
    instructions: String,
}

impl Session {
    fn open(data_dir: &Path, serve: &[&str]) -> Self {
        let mut child = settings_rows::hylla(data_dir)
            .args(serve)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn hylla serve");
        let stdin = child.stdin.take();
        let io = ServeIo::attach(&mut child);
        let mut session = Self {
            child,
            stdin,
            io,
            next_id: 2,
            events: VecDeque::new(),
            instructions: String::new(),
        };
        session.send(&json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25", "capabilities": {},
                "clientInfo": {"name": "board-queue-test", "version": "0.1.0"},
            },
        }));
        let init = session.answer_to(1);
        session.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        session.instructions = init["result"]["instructions"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        session
    }

    /// A session whose channel speaks for `agent`.
    fn as_agent(data_dir: &Path, agent: &str) -> Self {
        Self::open(data_dir, &["serve", "--board-channel", agent])
    }

    /// A session pinned to `card` as `agent`.
    fn pinned(data_dir: &Path, card: &str, agent: &str) -> Self {
        Self::open(
            data_dir,
            &[
                "serve",
                "--card-id",
                card,
                "--agent-id",
                agent,
                "--board-channel",
                agent,
            ],
        )
    }

    fn send(&mut self, message: &Value) {
        send_line(self.stdin.as_mut().expect("stdin open"), message);
    }

    fn recv(&mut self) -> Value {
        self.io.recv_response(&mut self.child, response_ceiling())
    }

    fn answer_to(&mut self, id: u64) -> Value {
        loop {
            let message = self.recv();
            if message["id"] == json!(id) {
                return message;
            }
            if message["method"] == json!(CHANNEL_METHOD) {
                self.events.push_back(message["params"].clone());
            }
        }
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        self.answer_to(id)
    }

    fn call(&mut self, tool: &str, arguments: Value) -> Value {
        self.request("tools/call", json!({"name": tool, "arguments": arguments}))
    }

    fn ok(&mut self, tool: &str, arguments: Value) -> Value {
        let response = self.call(tool, arguments);
        assert!(response.get("error").is_none(), "{tool}: {response}");
        assert_ne!(response["result"]["isError"], true, "{tool}: {response}");
        response["result"]["structuredContent"].clone()
    }

    fn ack(&mut self, card: &str, item: &str) -> Value {
        self.ok("hylla_card_ack", json!({"card_key": card, "item_id": item}))
    }

    /// The next channel event. Anything else the serve volunteers meanwhile,
    /// a changed tool list, says nothing about the queue.
    fn next_event(&mut self) -> Value {
        if let Some(event) = self.events.pop_front() {
            return event;
        }
        loop {
            let message = self.recv();
            if message["method"] == json!(CHANNEL_METHOD) {
                return message["params"].clone();
            }
        }
    }

    /// Waits until this session's serve has recorded `item` as delivered. The
    /// serve records it just after the send, so the event can reach the client
    /// first, and only a recorded delivery is offered as sent again.
    fn await_delivered(&mut self, item: &str) {
        let started = Instant::now();
        loop {
            let pending = self.ok("hylla_board_pending", json!({}));
            let delivered = pending["items"]
                .as_array()
                .expect("items")
                .iter()
                .any(|i| i["item_id"] == json!(item) && i["delivered"] == json!(true));
            if delivered {
                return;
            }
            assert!(
                started.elapsed() < response_ceiling(),
                "{item} never read as delivered: {pending}"
            );
            std::thread::sleep(Duration::from_millis(POLL_MS));
        }
    }

    /// Closes its input, requires a clean exit, and answers every channel event
    /// not yet read.
    fn close(mut self) -> Vec<Value> {
        drop(self.stdin.take());
        let status = self.child.wait().expect("wait for hylla serve");
        assert!(
            status.success(),
            "hylla serve exited {status:?}\n{}",
            self.io.stderr_so_far()
        );
        let mut rest: Vec<Value> = self.events.drain(..).collect();
        rest.extend(
            self.io
                .remaining_after_exit()
                .into_iter()
                .filter(|m| m["method"] == json!(CHANNEL_METHOD))
                .map(|m| m["params"].clone()),
        );
        self.io.join();
        rest
    }
}

/// One call on its own serve session, as a separate process does it, its input
/// open until the answer comes, as a real client's is.
fn one_on(data_dir: &Path, serve: &[&str], name: &str, args: Value) -> Value {
    let mut session = Session::open(data_dir, serve);
    let answer = session.call(name, args);
    drop(session.stdin.take());
    session.child.wait().expect("wait");
    answer
}

/// One call as the orchestrator makes it: a write of the queue takes a serve
/// bound as its holder, as [`only_a_serve_bound_as_the_holder_writes_as_it`]
/// proves, so every other test here writes through one.
fn one(data_dir: &Path, name: &str, args: Value) -> Value {
    if name == SET {
        return as_agent(data_dir, HOLDER, name, args);
    }
    one_on(data_dir, &["serve"], name, args)
}

/// [`one`] on a serve whose channel speaks for `agent`.
fn as_agent(data_dir: &Path, agent: &str, name: &str, args: Value) -> Value {
    one_on(data_dir, &["serve", "--board-channel", agent], name, args)
}

fn landed(name: &str, response: Value) -> Value {
    assert!(response.get("error").is_none(), "{name}: {response}");
    assert_ne!(response["result"]["isError"], true, "{name}: {response}");
    response["result"]["structuredContent"].clone()
}

fn ok(data_dir: &Path, name: &str, args: Value) -> Value {
    landed(name, one(data_dir, name, args))
}

/// [`ok`] on a serve with no channel, whatever the call.
fn ok_plain(data_dir: &Path, name: &str, args: Value) -> Value {
    landed(name, one_on(data_dir, &["serve"], name, args))
}

/// [`as_agent`] for a call that must succeed.
fn ok_as(data_dir: &Path, agent: &str, name: &str, args: Value) -> Value {
    landed(name, as_agent(data_dir, agent, name, args))
}

/// Starts and ends a session for each name, so each is a bound session, as one
/// that ever started is.
fn bind(data_dir: &Path, names: &[&str]) {
    for name in names {
        ok_as(data_dir, name, "hylla_board_pending", json!({}));
    }
}

fn refusal_code(response: &Value) -> &str {
    response["error"]["data"]["hylla_error"]
        .as_str()
        .unwrap_or_else(|| panic!("not a typed refusal: {response}"))
}

/// The whole refusal with the name it was given taken out, so two refusals can
/// be compared for anything else they say.
fn refusal_without(response: &Value, name: &str) -> String {
    assert!(response.get("error").is_some(), "not a refusal: {response}");
    response["error"].to_string().replace(name, "<name>")
}

fn create(data_dir: &Path, key: &str, column: &str) -> Value {
    ok(
        data_dir,
        "hylla_card_create",
        json!({"card_id": key, "author": ORCH, "column": column, "title": key, "body": "body"}),
    )
}

fn set_private(data_dir: &Path, column: &str, private: bool) {
    let private = private.to_string();
    let output = settings_rows::hylla(data_dir)
        .args(["board", "column", "private", column, private.as_str()])
        .output()
        .expect("hylla board column private");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

async fn settings_db(data_dir: &Path) -> SettingsDb {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
    let declared =
        hylla_config::resolve_storage_write_contention(&cascade).expect("the storage.write row");
    SettingsDb::open_with_lock_budget(
        Utf8PathBuf::from_path_buf(data_dir.join("settings.db")).expect("utf8"),
        OpenLockBudget::from_declared(&declared).expect("budget"),
    )
    .await
    .expect("open settings.db")
}

fn on_settings<T>(data_dir: &Path, work: impl AsyncFnOnce(SettingsDb) -> T) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(async { work(settings_db(data_dir).await).await })
}

fn assignment(card: &str) -> Value {
    json!({"card_key": card, "author": ORCH, "owner": "orch", "assignee": "b-an1",
        "rank": 3, "state": "queued", "scope": "the whole scope"})
}

fn assigned_to(card: &str, agent: &str, rank: u32) -> Value {
    json!({"card_key": card, "author": ORCH, "owner": "orch", "assignee": agent,
        "rank": rank, "state": "queued", "scope": "the whole scope"})
}

fn report(row: &Value, state: &str) -> Value {
    json!({"assignment_id": row["assignment_id"], "version": row["version"], "state": state})
}

fn uuid_like() -> &'static str {
    "00000000-0000-4000-8000-000000000000"
}

/// The node id of every line the queue wrote on `card`, oldest first.
fn queue_lines(data_dir: &Path, card: &str) -> Vec<Value> {
    ok(data_dir, "hylla_card_get", json!({"card_id": card}))["comments"]
        .as_array()
        .expect("comments")
        .iter()
        .filter(|c| c["author"] == json!(QUEUE_WRITER))
        .cloned()
        .collect()
}

/// A comment addressed to `to`, so a session that reads it next has nothing
/// else due; answers its id.
fn sentinel(data_dir: &Path, card: &str, to: &str) -> Value {
    ok(
        data_dir,
        "hylla_card_comment",
        json!({"card_key": card, "author": ORCH, "body": "sentinel", "to": [to]}),
    )["node_id"]
        .clone()
}

/// A write answers with what was written, later reads go on from its version
/// across processes, a stale one is refused as drift, and on a card no work is
/// handed out from the card stays as it was: same version, no thread line.
#[test]
fn an_assignment_writes_and_guards_over_stdio_leaving_the_card_alone() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-an1", "b-an2"]);
    create(dir, "work", "backlog");
    let before = ok(dir, "hylla_card_get", json!({"card_id": "work"}));

    let first = ok(dir, SET, assignment("work"));
    assert_eq!(first["card_id"], "work");
    assert_eq!(first["owner"], "orch");
    assert_eq!(first["assignee"], "b-an1");
    assert_eq!(first["rank"], 3);
    assert_eq!(first["state"], "queued");
    assert_eq!(first["scope"], "the whole scope");
    let version = first["version"].as_str().expect("version");

    let again = one(dir, SET, assignment("work"));
    assert_eq!(refusal_code(&again), "drift", "{again}");
    assert!(
        again.to_string().contains(version),
        "says what is there: {again}"
    );

    let mut next = assignment("work");
    next["version"] = json!(version);
    next["assignee"] = json!("b-an2");
    let second = ok(dir, SET, next.clone());
    assert_eq!(second["assignee"], "b-an2");
    assert_eq!(refusal_code(&one(dir, SET, next)), "drift");

    let after = ok(dir, "hylla_card_get", json!({"card_id": "work"}));
    assert_eq!(after["version"], before["version"]);
    assert_eq!(after["updated_seq"], before["updated_seq"]);
    assert_eq!(after["counts"], before["counts"]);
}

/// The whole cycle by one agent, each call its own process, as a session that
/// restarts between them: handed over with one addressed line, read the same
/// twice, started, finished, and the next handed over in the same write.
#[test]
fn an_agent_works_through_its_queue_across_restarts() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    create(dir, "first", "ready");
    create(dir, "second", "ready");

    let given = ok(dir, SET, assigned_to("first", "b-x", 1));
    let line = given["handed_over"]["line"].as_str().expect("handed over");
    assert_eq!(given["handed_over"]["cause"], "assigned");
    ok(dir, SET, assigned_to("second", "b-x", 2));

    let pending = ok_as(dir, "b-x", "hylla_board_pending", json!({}));
    let lines: Vec<&str> = pending["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|item| item["item_id"].as_str())
        .collect();
    assert_eq!(lines, [line], "one line, for the first alone: {pending}");

    let read = ok_as(dir, "b-x", NEXT, json!({}));
    assert_eq!(read["status"], "next");
    assert_eq!(read["who"], "b-x");
    assert_eq!(read["assignment"]["card_id"], "first");
    assert_eq!(read, ok_as(dir, "b-x", NEXT, json!({})));
    let id = read["assignment"]["assignment_id"].clone();

    let started = ok_as(dir, "b-x", REPORT, report(&read["assignment"], "started"));
    let on = ok_as(dir, "b-x", NEXT, json!({}));
    assert_eq!(on["status"], "current");
    assert_eq!(on["assignment"]["version"], started["version"]);
    assert_eq!(started["assignment_id"], id);

    ok_as(dir, "b-x", REPORT, report(&started, "done"));
    let after = ok_as(dir, "b-x", NEXT, json!({}));
    assert_eq!(after["status"], "next");
    assert_eq!(after["assignment"]["card_id"], "second");
    assert_eq!(after["assignment"]["handed_over"]["cause"], "finished");

    let free = ok_as(dir, "b-x", AVAILABLE, json!({}));
    assert_eq!(
        free["assignment"]["version"],
        after["assignment"]["version"]
    );
    let handed = queue_lines(dir, "second");
    assert_eq!(handed.len(), 1, "one line: {handed:?}");
    assert_eq!(handed[0]["to"], json!(["b-x"]));
}

/// A report acts as the serve's own name: no one else's assignment, and no
/// argument can name a writer, even the name that holds it.
#[test]
fn a_report_is_the_assignees_alone() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x", "b-y"]);
    create(dir, "work", "ready");
    let given = ok(dir, SET, assigned_to("work", "b-x", 1));
    let plain = report(&given, "started");

    let other = as_agent(dir, "b-y", REPORT, plain.clone());
    assert_eq!(refusal_code(&other), "assignment-invalid", "{other}");

    // Sent by the true assignee, so only the argument itself can refuse it.
    let mut named = plain.clone();
    named["author"] = json!("b-x");
    let refused = as_agent(dir, "b-x", REPORT, named);
    assert!(refused.get("error").is_none(), "{refused}");
    assert_eq!(refused["result"]["isError"], true, "{refused}");
    assert!(
        refused["result"]["content"][0]["text"]
            .as_str()
            .is_some_and(|text| text.contains("unknown field `author`")),
        "says which argument: {refused}"
    );

    let next = ok_as(dir, "b-y", NEXT, json!({}));
    assert_eq!(next["status"], "waiting");
    assert_eq!(next["who"], "b-y");
    assert!(next.get("waiting").is_none(), "nothing is its: {next}");

    let mut stale = plain.clone();
    stale["version"] = json!(uuid_like());
    assert_eq!(refusal_code(&as_agent(dir, "b-x", REPORT, stale)), "drift");

    // The same report with no writer named lands, so nothing above refused it
    // for another reason.
    let landed = ok_as(dir, "b-x", REPORT, plain);
    assert_eq!(landed["state"], "started");
    assert_eq!(landed["author"], "b-x");
}

/// A serve with no channel has no name to act as, and says so.
#[test]
fn the_queue_needs_a_channel() {
    let env = env();
    let dir = env.data_dir.as_path();
    for (tool, args) in [
        (NEXT, json!({})),
        (AVAILABLE, json!({})),
        (
            REPORT,
            json!({"assignment_id": "x", "version": uuid_like(), "state": "started"}),
        ),
    ] {
        let refused = one(dir, tool, args);
        assert_eq!(
            refusal_code(&refused),
            "board-channel-off",
            "{tool}: {refused}"
        );
    }
}

/// A serve pinned to a card has no queue: it is neither offered the tools nor
/// told of them, and calling one says that, not that the tool is the
/// orchestrator's, which it is not.
#[test]
fn a_pinned_serve_is_told_it_has_no_queue() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "work", "ready");

    let mut open = Session::as_agent(dir, "b-x");
    assert!(open.instructions.contains(NEXT), "{}", open.instructions);
    let listed = open.request("tools/list", json!({}));
    for tool in [NEXT, AVAILABLE, REPORT] {
        assert!(
            listed.to_string().contains(tool),
            "offered {tool}: {listed}"
        );
    }
    open.close();

    let mut pinned = Session::pinned(dir, "work", "b-x");
    assert!(
        !pinned.instructions.contains(NEXT),
        "{}",
        pinned.instructions
    );
    let listed = pinned.request("tools/list", json!({}));
    for (tool, args) in [
        (NEXT, json!({})),
        (AVAILABLE, json!({})),
        (
            REPORT,
            json!({"assignment_id": "x", "version": uuid_like(), "state": "started"}),
        ),
    ] {
        assert!(
            !listed.to_string().contains(tool),
            "offered {tool}: {listed}"
        );
        let refused = pinned.call(tool, args);
        assert_eq!(refusal_code(&refused), "queue-pinned", "{tool}: {refused}");
        let message = refused["error"]["message"].as_str().expect("message");
        assert!(message.contains(tool), "{message}");
        assert!(message.contains("`work`"), "names its pin: {message}");
        assert!(!message.contains("orchestrator"), "{message}");
    }
    // The pin itself still reads, so nothing else refused those calls.
    let read = pinned.ok("hylla_card_get", json!({"card_id": "work"}));
    assert_eq!(read["card_id"], "work");
    pinned.close();
}

const ASSIGNMENTS: &str = "hylla_card_assignments";

fn tool_names(listed: &Value) -> Vec<String> {
    listed["result"]["tools"]
        .as_array()
        .unwrap_or_else(|| panic!("a tool list: {listed}"))
        .iter()
        .map(|tool| tool["name"].as_str().expect("a name").to_owned())
        .collect()
}

/// A builder's channel session is offered the read of who holds each card's duties
/// and reads it, a stored none said as a value of null. The orchestrator's own
/// channel session is offered it beside the whole queue.
#[test]
fn a_builder_session_lists_and_reads_card_assignments() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    create(dir, "work", "ready");
    create(dir, "spare", "ready");
    let given = ok(dir, SET, assigned_to("work", "b-x", 1));

    let mut builder = Session::as_agent(dir, "b-builder");
    let listed = builder.request("tools/list", json!({}));
    assert!(
        tool_names(&listed).iter().any(|name| name == ASSIGNMENTS),
        "{listed}"
    );
    let read = builder.ok(ASSIGNMENTS, json!({"card_keys": ["work", "spare"]}));
    assert_eq!(read["coverage"], "bounded_by_sight", "{read}");
    let cards = read["cards"].as_array().expect("cards");
    assert_eq!(cards.len(), 2, "{read}");
    assert_eq!(cards[0]["card_id"], "work", "{read}");
    assert_eq!(cards[0]["status"], "assigned", "{read}");
    let duty = &cards[0]["duties"][0];
    assert_eq!(duty["assignment_id"], given["assignment_id"], "{read}");
    assert_eq!(duty["version"], given["version"], "{read}");
    assert_eq!(duty["owner"], json!({"value": "orch"}), "{read}");
    assert_eq!(duty["assignee"], json!({"value": "b-x"}), "{read}");
    assert_eq!(duty["rank"], json!({"value": 1}), "{read}");
    assert_eq!(duty["duty"], json!({"value": null}), "{read}");
    assert_eq!(cards[1]["card_id"], "spare", "{read}");
    assert_eq!(cards[1]["status"], "no_assignment", "{read}");
    builder.close();

    let mut orch = Session::as_agent(dir, HOLDER);
    let names = tool_names(&orch.request("tools/list", json!({})));
    for tool in [QUEUE, ASSIGNMENTS] {
        assert!(names.iter().any(|name| name == tool), "{tool}: {names:?}");
    }
    orch.close();
}

/// A serve pinned to a card is offered the read and reads its own card's duties. A
/// read naming any other card is refused as outside its pin.
#[test]
fn a_card_pinned_serve_reads_only_its_own_cards_assignments() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    create(dir, "work", "ready");
    create(dir, "other", "ready");
    let given = ok(dir, SET, assigned_to("work", "b-x", 1));
    ok(dir, SET, assigned_to("other", "b-x", 2));

    let mut pinned = Session::pinned(dir, "work", "b-x");
    let listed = pinned.request("tools/list", json!({}));
    assert!(
        tool_names(&listed).iter().any(|name| name == ASSIGNMENTS),
        "{listed}"
    );
    let own = pinned.ok(ASSIGNMENTS, json!({"card_keys": ["work"]}));
    assert_eq!(own["cards"][0]["status"], "assigned", "{own}");
    assert_eq!(
        own["cards"][0]["duties"][0]["assignment_id"], given["assignment_id"],
        "{own}"
    );
    for keys in [json!(["other"]), json!(["work", "other"])] {
        let refused = pinned.call(ASSIGNMENTS, json!({"card_keys": keys}));
        assert_eq!(
            refusal_code(&refused),
            "card-outside-pin",
            "{keys}: {refused}"
        );
    }
    pinned.close();
}

/// A card gone private leaves the queue's answers, naming nothing, and what it
/// held back is what comes next.
#[test]
fn a_private_card_leaves_the_queue() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    create(dir, "public", "running");
    create(dir, "secret", "ready");
    ok(dir, SET, assigned_to("secret", "b-x", 1));
    ok(dir, SET, assigned_to("public", "b-x", 2));

    let before = ok_as(dir, "b-x", NEXT, json!({}));
    assert_eq!(before["status"], "next");
    assert_eq!(before["assignment"]["card_id"], "secret", "{before}");

    set_private(dir, "ready", true);
    let next = ok_as(dir, "b-x", NEXT, json!({}));
    assert_eq!(next["status"], "next");
    assert_eq!(next["assignment"]["card_id"], "public", "{next}");
    assert!(!next.to_string().contains("secret"), "{next}");
}

/// Each refusal is its own typed code, for a state, a blocker or a version that
/// cannot stand.
#[test]
fn what_cannot_stand_is_refused_by_type() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "work", "backlog");
    let mut undeclared = assignment("work");
    undeclared["state"] = json!("whenever");
    assert_eq!(
        refusal_code(&one(dir, SET, undeclared)),
        "assignment-invalid"
    );
    let mut blocker = assignment("work");
    blocker["blocked_by"] = json!(["no-such-card"]);
    assert_eq!(refusal_code(&one(dir, SET, blocker)), "assignment-invalid");
    let mut version = assignment("work");
    version["version"] = json!("not-a-version");
    assert_eq!(refusal_code(&one(dir, SET, version)), "assignment-invalid");
    let missing = one(dir, SET, assignment("no-such-card"));
    assert_eq!(refusal_code(&missing), "card-not-found", "{missing}");
}

/// A card in a private column is refused word for word as a key naming nothing,
/// as the card and as a blocker, so the refusal gives nothing away.
#[test]
fn a_private_card_never_shows() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "public", "backlog");
    create(dir, "secret", "done");
    set_private(dir, "done", true);

    let as_card = one(dir, SET, assignment("secret"));
    let as_missing = one(dir, SET, assignment("no-such-card"));
    assert_eq!(refusal_code(&as_card), refusal_code(&as_missing));
    assert_eq!(
        refusal_without(&as_card, "secret"),
        refusal_without(&as_missing, "no-such-card"),
    );

    let mut blocked = assignment("public");
    blocked["blocked_by"] = json!(["secret"]);
    let as_blocker = one(dir, SET, blocked);
    let mut none = assignment("public");
    none["blocked_by"] = json!(["no-such-card"]);
    let as_nothing = one(dir, SET, none);
    assert_eq!(refusal_code(&as_blocker), refusal_code(&as_nothing));
    assert_eq!(
        refusal_without(&as_blocker, "secret"),
        refusal_without(&as_nothing, "no-such-card"),
    );
    assert!(!as_blocker.to_string().contains("done"), "{as_blocker}");
}

/// A blocker gone private is counted and never named, on every answer that
/// carries the row: the read, a report, a rewrite, and a row it no longer holds.
/// An assignment blocker's id embeds its card's key, so it counts too. The
/// rewrite that does not name it keeps it.
#[test]
fn a_blocker_gone_private_is_counted_and_never_named() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x", "b-other", "b-z"]);
    create(dir, "secret-plan", "backlog");
    create(dir, "secret-done", "done");
    create(dir, "work", "ready");
    create(dir, "freed", "ready");
    let hold = ok(dir, SET, assigned_to("secret-plan", "b-other", 1));

    let mut blocked = assigned_to("work", "b-x", 1);
    blocked["blocked_by"] = json!(["secret-plan", hold["assignment_id"]]);
    let row = ok(dir, SET, blocked);
    assert_eq!(row["blocked_by"].as_array().expect("named").len(), 2);
    assert!(row.get("blocked_out_of_sight").is_none(), "{row}");
    let mut released = assigned_to("freed", "b-z", 1);
    released["blocked_by"] = json!(["secret-done"]);
    ok(dir, SET, released);

    let seen = ok_as(dir, "b-x", NEXT, json!({}));
    assert_eq!(seen["waiting"][0]["why"], "blocked", "{seen}");
    assert_eq!(
        seen["waiting"][0]["blocked_by"]
            .as_array()
            .expect("named")
            .len(),
        2,
        "the control names both: {seen}"
    );
    assert!(seen.to_string().contains("secret-plan"), "{seen}");

    set_private(dir, "backlog", true);
    let next = ok_as(dir, "b-x", NEXT, json!({}));
    let waiting = &next["waiting"][0];
    assert_eq!(waiting["why"], "blocked", "{next}");
    assert!(waiting.get("blocked_by").is_none(), "{next}");
    assert_eq!(waiting["blocked_out_of_sight"], 2, "{next}");
    assert!(waiting["assignment"].get("blocked_by").is_none(), "{next}");
    assert_eq!(waiting["assignment"]["blocked_out_of_sight"], 2, "{next}");
    assert!(!next.to_string().contains("secret-plan"), "{next}");

    let mut stop = report(&waiting["assignment"], "blocked");
    stop["note"] = json!("waiting on the plan");
    let stopped = ok_as(dir, "b-x", REPORT, stop);
    assert_eq!(stopped["blocked_out_of_sight"], 2, "{stopped}");
    assert!(!stopped.to_string().contains("secret-plan"), "{stopped}");

    let mut rewrite = assigned_to("work", "b-x", 2);
    rewrite["version"] = stopped["version"].clone();
    let rewritten = ok(dir, SET, rewrite);
    assert_eq!(rewritten["blocked_out_of_sight"], 2, "kept: {rewritten}");
    assert!(
        !rewritten.to_string().contains("secret-plan"),
        "{rewritten}"
    );
    let still = ok_as(dir, "b-x", NEXT, json!({}));
    assert_eq!(still["waiting"][0]["why"], "blocked", "{still}");

    let free = ok_as(dir, "b-x", AVAILABLE, json!({}));
    assert!(!free.to_string().contains("secret-plan"), "{free}");

    // Deleted since: nothing left proves its id may be shown, so it stays a
    // count, the card as gone and its still-open duty as out of sight.
    set_private(dir, "backlog", false);
    let doomed = ok(dir, "hylla_card_get", json!({"card_id": "secret-plan"}));
    ok(
        dir,
        "hylla_card_delete",
        json!({"card_key": "secret-plan", "version": doomed["version"], "thread": []}),
    );
    set_private(dir, "backlog", true);
    let gone = ok_as(dir, "b-x", NEXT, json!({}));
    let waiting = &gone["waiting"][0];
    assert_eq!(waiting["why"], "blocked", "{gone}");
    assert_eq!(waiting["blocked_gone"], 1, "{gone}");
    assert_eq!(waiting["blocked_out_of_sight"], 1, "{gone}");
    assert!(!gone.to_string().contains("secret-plan"), "{gone}");

    set_private(dir, "done", true);
    let handed = ok_as(dir, "b-z", NEXT, json!({}));
    assert_eq!(handed["status"], "next", "a finished blocker holds nothing");
    assert_eq!(handed["assignment"]["blocked_out_of_sight"], 1, "{handed}");
    assert!(!handed.to_string().contains("secret-done"), "{handed}");
}

/// An assignee goes through what any `to` write goes through: a name no session
/// has is refused and writes nothing, an old name is stored as its current one,
/// a writer on the card counts, and the name the queue writes as cannot be
/// handed work.
#[test]
fn an_assignee_is_addressed_as_a_recipient_is() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["orch", "b-x"]);
    create(dir, "work", "ready");
    let before = ok(dir, "hylla_card_get", json!({"card_id": "work"}));

    let unknown = one(dir, SET, assigned_to("work", "b-nobody", 1));
    assert_eq!(refusal_code(&unknown), "assignment-invalid", "{unknown}");
    assert!(unknown.to_string().contains("b-nobody"), "{unknown}");
    let shape = one(dir, SET, assigned_to("work", "Not A Name", 1));
    assert_eq!(refusal_code(&shape), "recipient-invalid", "{shape}");
    let itself = one(dir, SET, assigned_to("work", QUEUE_WRITER, 1));
    assert_eq!(refusal_code(&itself), "assignment-invalid", "{itself}");

    let after = ok(dir, "hylla_card_get", json!({"card_id": "work"}));
    assert_eq!(after["counts"], before["counts"], "a refusal wrote a line");
    let free = ok_as(dir, "b-x", NEXT, json!({}));
    assert!(free.get("waiting").is_none(), "no row was written: {free}");

    let given = ok(dir, SET, assigned_to("work", ORCH, 1));
    assert_eq!(given["assignee"], "orch", "stored as its current name");
    let lines = queue_lines(dir, "work");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0]["to"], json!(["orch"]));
    let by_current = ok_as(dir, "orch", NEXT, json!({}));
    assert_eq!(by_current["assignment"]["card_id"], "work", "{by_current}");
    let by_old = ok_as(dir, ORCH, NEXT, json!({}));
    assert_eq!(by_old["who"], "orch", "{by_old}");
    assert_eq!(by_old["assignment"]["card_id"], "work", "{by_old}");

    create(dir, "commented", "backlog");
    ok(
        dir,
        "hylla_card_comment",
        json!({"card_key": "commented", "author": "b-writer", "body": "here"}),
    );
    let writer = ok(dir, SET, assigned_to("commented", "b-writer", 1));
    assert_eq!(
        writer["assignee"], "b-writer",
        "a writer on the card counts"
    );
}

/// A queue line reaches a session kept open across the write as a real channel
/// event, naming the assignment and the version it carries, with the recorded
/// event as its cause. The next work reads the same, and an ack is recorded.
#[test]
fn a_queue_line_arrives_as_a_channel_event_on_an_open_session() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "work", "ready");
    let mut session = Session::as_agent(dir, "b-x");
    assert_eq!(
        session.ok("hylla_board_pending", json!({}))["items"],
        json!([]),
        "nothing is due before the write"
    );

    let given = ok(dir, SET, assigned_to("work", "b-x", 1));
    let line = given["handed_over"]["line"].as_str().expect("line");
    let version = given["version"].as_str().expect("version");
    assert_eq!(given["handed_over"]["generation"], given["version"]);

    let event = session.next_event();
    assert_eq!(event["meta"]["kind"], "comment", "{event}");
    assert_eq!(event["meta"]["card_id"], "work", "{event}");
    assert_eq!(event["meta"]["item_id"], json!(line), "{event}");
    assert_eq!(event["meta"]["to"], "b-x", "{event}");
    let content = event["content"].as_str().expect("content");
    assert!(content.contains(NEXT), "{content}");
    assert!(content.contains(version), "{content}");
    assert!(
        content.contains(given["assignment_id"].as_str().expect("id")),
        "{content}"
    );
    assert!(!content.contains(SENT_AGAIN), "{content}");

    let lines = queue_lines(dir, "work");
    assert_eq!(lines.len(), 1, "{lines:?}");
    let read = ok(dir, "hylla_board_entry_get", json!({"entry_id": line}));
    assert_eq!(read["card_id"], "work", "{read}");
    assert_eq!(
        read["entry"]["caused_by"],
        json!([given["handed_over"]["event"]]),
        "the line says what caused it: {read}"
    );

    let next = session.ok(NEXT, json!({}));
    assert_eq!(next["assignment"]["version"], given["version"], "{next}");
    assert_eq!(next["assignment"]["handed_over"]["line"], json!(line));

    session.await_delivered(line);
    assert_eq!(session.ack("work", line)["written"], true);

    let last = sentinel(dir, "work", "b-x");
    assert_eq!(session.next_event()["meta"]["item_id"], last);
    let rest = session.close();
    assert!(rest.is_empty(), "stray events: {rest:?}");
}

/// A lost ack: the serve went away before the agent said it read the line. A new
/// serve offers the same line again, marked so, and writes no second one, and
/// asking or saying free writes none either. An edit in between keeps the line,
/// which still names the version it carried, so a report from it is refused and
/// the row's own version runs once.
#[test]
fn a_lost_ack_offers_the_line_again_with_no_second_line_and_no_second_run() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "work", "ready");

    let mut first = Session::as_agent(dir, "b-x");
    let given = ok(dir, SET, assigned_to("work", "b-x", 1));
    let line = given["handed_over"]["line"].as_str().expect("line");
    let carried = given["version"].as_str().expect("version");
    let event = first.next_event();
    assert_eq!(event["meta"]["item_id"], json!(line), "{event}");
    assert!(!event["content"].as_str().expect("c").contains(SENT_AGAIN));
    first.await_delivered(line);
    assert!(first.close().is_empty());

    let mut edit = assigned_to("work", "b-x", 2);
    edit["version"] = given["version"].clone();
    let edited = ok(dir, SET, edit);
    assert_ne!(edited["version"], given["version"]);
    assert_eq!(edited["handed_over"]["line"], json!(line));
    assert_eq!(edited["handed_over"]["generation"], json!(carried));

    let mut second = Session::as_agent(dir, "b-x");
    let again = second.next_event();
    assert_eq!(again["meta"]["item_id"], json!(line), "{again}");
    let content = again["content"].as_str().expect("content");
    assert!(content.contains(SENT_AGAIN), "{content}");
    assert!(content.contains(carried), "the same line: {content}");

    let read = second.ok(NEXT, json!({}));
    assert_eq!(read["assignment"]["version"], edited["version"], "{read}");
    let free = second.ok(AVAILABLE, json!({}));
    assert_eq!(free["assignment"]["version"], edited["version"], "{free}");
    assert_eq!(free["assignment"]["handed_over"]["line"], json!(line));
    assert_eq!(queue_lines(dir, "work").len(), 1, "no second line");

    // What the line named is not the row's version any more.
    let from_line = second.call(
        REPORT,
        json!({"assignment_id": given["assignment_id"], "version": carried, "state": "started"}),
    );
    assert_eq!(refusal_code(&from_line), "drift", "{from_line}");
    assert!(
        from_line
            .to_string()
            .contains(edited["version"].as_str().expect("version")),
        "says what is there: {from_line}"
    );

    let started = second.ok(REPORT, report(&edited, "started"));
    assert_eq!(started["state"], "started");
    let twice = second.call(REPORT, report(&edited, "started"));
    assert_eq!(refusal_code(&twice), "drift", "no second start: {twice}");
    let at_current = second.call(REPORT, report(&started, "started"));
    assert_eq!(
        refusal_code(&at_current),
        "assignment-invalid",
        "no second start at the version there: {at_current}"
    );
    second.await_delivered(line);
    assert_eq!(second.ack("work", line)["written"], true);
    assert!(second.close().is_empty());

    let mut third = Session::as_agent(dir, "b-x");
    let last = sentinel(dir, "work", "b-x");
    assert_eq!(
        third.next_event()["meta"]["item_id"],
        last,
        "an acknowledged line is not offered again"
    );
    assert!(third.close().is_empty());
    assert_eq!(queue_lines(dir, "work").len(), 1, "no second line");
}

/// A session reconnecting after work was handed to it while it was away gets
/// that line once, as a first offer, not one marked as sent again.
#[test]
fn a_line_written_while_a_session_is_away_arrives_when_it_reconnects() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "work", "ready");
    assert!(Session::as_agent(dir, "b-x").close().is_empty());

    let given = ok(dir, SET, assigned_to("work", "b-x", 1));
    let line = given["handed_over"]["line"].as_str().expect("line");

    let mut back = Session::as_agent(dir, "b-x");
    let event = back.next_event();
    assert_eq!(event["meta"]["item_id"], json!(line), "{event}");
    assert!(!event["content"].as_str().expect("c").contains(SENT_AGAIN));
    back.await_delivered(line);
    assert_eq!(back.ack("work", line)["written"], true);
    assert!(back.close().is_empty());
}

/// A restart in the middle of work loses nothing: the new serve reads the same
/// row at the same version, the finish lands once, and the next line comes to
/// the session that finished, on its open channel.
#[test]
fn a_restart_keeps_the_work_and_a_finish_pushes_the_next_to_the_open_session() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "first", "ready");
    create(dir, "second", "ready");

    let mut before = Session::as_agent(dir, "b-x");
    let given = ok(dir, SET, assigned_to("first", "b-x", 1));
    ok(dir, SET, assigned_to("second", "b-x", 2));
    let line = given["handed_over"]["line"].as_str().expect("line");
    assert_eq!(before.next_event()["meta"]["item_id"], json!(line));
    before.await_delivered(line);
    before.ack("first", line);
    let started = before.ok(REPORT, report(&given, "started"));
    assert!(before.close().is_empty());

    let mut after = Session::as_agent(dir, "b-x");
    let on = after.ok(NEXT, json!({}));
    assert_eq!(on["status"], "current", "{on}");
    assert_eq!(on["assignment"]["version"], started["version"], "{on}");
    after.ok(REPORT, report(&started, "done"));

    let pushed = after.next_event();
    assert_eq!(pushed["meta"]["card_id"], "second", "{pushed}");
    let next = after.ok(NEXT, json!({}));
    assert_eq!(next["assignment"]["card_id"], "second", "{next}");
    assert_eq!(next["assignment"]["handed_over"]["cause"], "finished");
    assert_eq!(
        next["assignment"]["handed_over"]["line"],
        pushed["meta"]["item_id"]
    );
    assert!(after.close().is_empty());
    assert_eq!(queue_lines(dir, "first").len(), 1);
    assert_eq!(queue_lines(dir, "second").len(), 1);
}

/// Rights are read at each report. An assignee whose card went private is
/// refused as if it held nothing, the row untouched, and is heard again once the
/// card is back.
#[test]
fn an_assignee_reporting_after_its_card_went_private_is_refused() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    create(dir, "work", "ready");
    let given = ok(dir, SET, assigned_to("work", "b-x", 1));
    let started = ok_as(dir, "b-x", REPORT, report(&given, "started"));

    set_private(dir, "ready", true);
    let late = as_agent(dir, "b-x", REPORT, report(&started, "done"));
    assert_eq!(refusal_code(&late), "assignment-invalid", "{late}");
    let mut nothing = report(&started, "done");
    nothing["assignment_id"] = json!("hylla.work@main/assignment/no-such-row");
    assert_eq!(
        late["error"],
        as_agent(dir, "b-x", REPORT, nothing)["error"],
        "the same as a row that does not exist"
    );
    let read = ok_as(dir, "b-x", NEXT, json!({}));
    assert!(read.get("assignment").is_none(), "{read}");

    set_private(dir, "ready", false);
    let back = ok_as(dir, "b-x", NEXT, json!({}));
    assert_eq!(back["status"], "current", "{back}");
    assert_eq!(back["assignment"]["version"], started["version"], "{back}");
    let done = ok_as(dir, "b-x", REPORT, report(&started, "done"));
    assert_eq!(done["state"], "done");
}

/// Reassigning started work tells the old hands to stop and the new to take it,
/// each on its open session, and the old hands' word no longer counts.
#[test]
fn reassigning_started_work_reaches_both_sessions_and_ends_the_old_rights() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "work", "ready");
    let mut old = Session::as_agent(dir, "b-x");
    let mut new = Session::as_agent(dir, "b-y");

    let given = ok(dir, SET, assigned_to("work", "b-x", 1));
    let line = given["handed_over"]["line"].as_str().expect("line");
    assert_eq!(old.next_event()["meta"]["item_id"], json!(line));
    let started = old.ok(REPORT, report(&given, "started"));

    let mut change = assigned_to("work", "b-y", 1);
    change["state"] = json!("started");
    change["version"] = started["version"].clone();
    let moved = ok(dir, SET, change);
    assert_eq!(moved["assignee"], "b-y");

    let told = old.next_event();
    let says = told["content"].as_str().expect("content");
    assert!(says.contains("b-y"), "names who holds it: {says}");
    let taken = new.next_event();
    assert_eq!(taken["meta"]["item_id"], moved["handed_over"]["line"]);
    assert_eq!(taken["meta"]["to"], "b-y", "{taken}");

    let late = old.call(REPORT, report(&moved, "done"));
    assert_eq!(refusal_code(&late), "assignment-invalid", "{late}");
    let free = old.ok(NEXT, json!({}));
    assert_eq!(free["status"], "waiting", "{free}");
    assert!(free.get("waiting").is_none(), "{free}");

    let on = new.ok(NEXT, json!({}));
    assert_eq!(on["status"], "current", "{on}");
    assert_eq!(on["assignment"]["version"], moved["version"]);
    let done = new.ok(REPORT, report(&moved, "done"));
    assert_eq!(done["state"], "done");

    assert_eq!(
        queue_lines(dir, "work").len(),
        3,
        "the old, the stop, the new"
    );
    assert!(old.close().is_empty());
    assert!(new.close().is_empty());
}

/// Running work stopped by a move or an archive gets one line saying so, on its card.
/// It reaches its holder's open session unless the declared delivery row skips that
/// card: under the shipped row an archived card's stop is written and held back, and a
/// later item reaches the session first. Once `archived` leaves the row, the same
/// session gets the held-back stop. With no next row, nothing follows it. The
/// held-back case is card queue-stop-line-archived-undelivered-2026-11-05.
#[test]
fn a_stop_line_reaches_the_session_running_the_work() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "moved-away", "ready");
    create(dir, "shelved", "ready");
    let mut session = Session::as_agent(dir, "b-x");

    let moved = stop_case(
        dir,
        &mut session,
        (
            "moved-away",
            "hylla_card_move",
            json!({"card_key": "moved-away", "author": ORCH, "column": "backlog"}),
            "backlog",
        ),
    );
    let stop = session.next_event();
    assert_eq!(stop["meta"]["item_id"], moved, "{stop}");
    session.ack("moved-away", moved.as_str().expect("id"));

    let held = stop_case(
        dir,
        &mut session,
        (
            "shelved",
            "hylla_card_archive",
            json!({"card_key": "shelved", "author": ORCH}),
            "archived",
        ),
    );
    create(dir, "after", "ready");
    let after = sentinel(dir, "after", "b-x");
    let next = session.next_event();
    assert_eq!(
        next["meta"]["item_id"], after,
        "the held-back stop never comes first: {next}"
    );
    session.ack("after", after.as_str().expect("id"));

    on_settings(dir, async |settings| {
        settings
            .setting_set(
                hylla_settings::BOARD_DELIVERY_KEY,
                &json!({"skip_states": [], "skip_columns": []}),
            )
            .await
            .expect("the row skips nothing");
    });
    let stop = session.next_event();
    assert_eq!(
        stop["meta"]["item_id"], held,
        "the stop held back by the row arrives once the row lets it: {stop}"
    );
    assert_eq!(stop["meta"]["card_id"], "shelved", "{stop}");
    session.ack("shelved", held.as_str().expect("id"));
    assert!(session.close().is_empty());
}

/// Assigns `card` to `b-x`, starts it from `session`, stops it with `tool`, and answers
/// the stop line's id once it is written on the card, naming the row and why.
fn stop_case(
    dir: &Path,
    session: &mut Session,
    (card, tool, args, says): (&str, &str, Value, &str),
) -> Value {
    let given = ok(dir, SET, assigned_to(card, "b-x", 1));
    let line = given["handed_over"]["line"].as_str().expect("line");
    assert_eq!(session.next_event()["meta"]["item_id"], json!(line));
    session.await_delivered(line);
    session.ack(card, line);
    let started = session.ok(REPORT, report(&given, "started"));

    let stopped = ok(dir, tool, args);
    assert!(stopped.get("queue_push_failed").is_none(), "{stopped}");
    let lines = queue_lines(dir, card);
    assert_eq!(lines.len(), 2, "its line and the stop");
    let written = lines
        .iter()
        .find(|l| {
            l["body"]
                .as_str()
                .is_some_and(|b| b.starts_with("Stop work on"))
        })
        .expect("the stop is written");
    let body = written["body"].as_str().expect("body");
    assert!(body.contains(says), "{body}");
    assert!(
        body.contains(started["assignment_id"].as_str().expect("id")),
        "{body}"
    );
    written["node_id"].clone()
}

/// A line caused by a card gone private names that card nowhere a reader reaches: not
/// in the line, not through its event, which no entry read serves, and not on the
/// event's own read, which shows the source only while the card is public.
#[test]
fn a_line_caused_by_a_private_card_never_names_it() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    create(dir, "secret-gate", "backlog");
    create(dir, "work", "ready");
    let mut blocked = assigned_to("work", "b-x", 1);
    blocked["blocked_by"] = json!(["secret-gate"]);
    ok(dir, SET, blocked);
    ok(
        dir,
        "hylla_card_move",
        json!({"card_key": "secret-gate", "author": ORCH, "column": "done"}),
    );
    set_private(dir, "done", true);

    let next = ok_as(dir, "b-x", NEXT, json!({}));
    let line = next["assignment"]["handed_over"]["line"].clone();
    assert!(line.is_string(), "{next}");
    let entry = ok(dir, "hylla_board_entry_get", json!({"entry_id": line}));
    assert!(!entry.to_string().contains("secret-gate"), "{entry}");

    let event = on_work(dir, async |work| {
        let card = work.id_for(WorkNodeKind::Card, "work").expect("card id");
        let row = work
            .assignment(&card, None)
            .await
            .expect("read")
            .expect("its row");
        let event = row.record.offer.expect("offered").event;
        let public = hylla_work::Sight::new(hylla_work::Reader::Agent, Default::default());
        let hidden = hylla_work::Sight::new(
            hylla_work::Reader::Agent,
            std::collections::BTreeSet::from(["done".to_owned()]),
        );
        let shown = work.queue_event(&event, &public).await.expect("the event");
        assert!(
            shown
                .source
                .expect("the control")
                .node
                .as_str()
                .contains("secret-gate")
        );
        let withheld = work.queue_event(&event, &hidden).await.expect("the event");
        assert_eq!(withheld.source, None);
        event
    });
    let refused = one(
        dir,
        "hylla_board_entry_get",
        json!({"entry_id": event.as_str()}),
    );
    assert_eq!(refusal_code(&refused), "entry-not-found", "{refused}");
}

/// A row its assignee has come to mean the queue's own name, by a stored alias, is
/// loud on the holes and shown by name on the queue, while every other session's work
/// goes on. An unrelated row is no such hole, the control.
#[test]
fn a_row_the_queues_name_holds_is_loud_and_stops_no_one_else() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x", "b-y"]);
    create(dir, "work", "ready");
    create(dir, "other", "ready");
    ok(dir, SET, assigned_to("work", "b-x", 1));
    ok(dir, SET, assigned_to("other", "b-y", 1));
    set_aliases(dir, &[("b-x", QUEUE_WRITER)]);

    let read = holes(dir);
    let named = hole(&read, "work", "queue_name").expect("loud");
    assert_eq!(named["assignee"], QUEUE_WRITER, "{named}");
    assert_eq!(named["escalate_to"], HOLDER, "{named}");
    assert_eq!(named["source"]["kind"], "assignment", "{named}");
    assert!(hole(&read, "other", "queue_name").is_none(), "{read}");
    let queue = ok(dir, QUEUE, json!({}));
    assert_eq!(
        queue_row(&queue, "work")["assignee"],
        QUEUE_WRITER,
        "{queue}"
    );

    let free = ok_as(dir, "b-y", AVAILABLE, json!({}));
    assert_eq!(free["assignment"]["card_id"], "other", "{free}");
    let moved = ok(
        dir,
        "hylla_card_move",
        json!({"card_key": "work", "author": ORCH, "column": "backlog"}),
    );
    assert!(moved.get("queue_push_failed").is_none(), "{moved}");
}

/// A hold orch set is not its assignee's to clear, while a stop the assignee
/// set is.
#[test]
fn an_assignee_clears_only_its_own_stop() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    create(dir, "held", "ready");
    let mut hold = assigned_to("held", "b-x", 1);
    hold["state"] = json!("blocked");
    let held = ok(dir, SET, hold);
    assert_eq!(held["held_by"], "orch", "{held}");

    let next = ok_as(dir, "b-x", NEXT, json!({}));
    assert_eq!(next["waiting"][0]["why"], "held", "{next}");
    assert_eq!(
        next["waiting"][0]["assignment"]["held_by"], "orch",
        "{next}"
    );
    let refused = as_agent(dir, "b-x", REPORT, report(&held, "started"));
    assert_eq!(refusal_code(&refused), "assignment-invalid", "{refused}");

    create(dir, "own", "ready");
    let given = ok(dir, SET, assigned_to("own", "b-x", 2));
    let mut stop = report(&given, "blocked");
    stop["note"] = json!("needs a look");
    let stopped = ok_as(dir, "b-x", REPORT, stop);
    assert_eq!(stopped["held_by"], "b-x", "{stopped}");
    let resumed = ok_as(dir, "b-x", REPORT, report(&stopped, "started"));
    assert_eq!(resumed["state"], "started");

    // Orch holding work its assignee had stopped: that hold is orch's.
    create(dir, "embargoed", "ready");
    let given = ok(dir, SET, assigned_to("embargoed", "b-x", 3));
    let mut stop = report(&given, "blocked");
    stop["note"] = json!("needs a look");
    let stopped = ok_as(dir, "b-x", REPORT, stop);
    let mut embargo = assigned_to("embargoed", "b-x", 3);
    embargo["state"] = json!("blocked");
    embargo["version"] = stopped["version"].clone();
    let embargoed = ok(dir, SET, embargo);
    assert_eq!(embargoed["held_by"], "orch", "{embargoed}");
    let refused = as_agent(dir, "b-x", REPORT, report(&embargoed, "started"));
    assert_eq!(refusal_code(&refused), "assignment-invalid", "{refused}");
}

/// A stop stays its session's own under a later name: the name it was stored under
/// and the name reporting are one session, so it clears it. Another session is the
/// control, which holds no such assignment.
#[test]
fn an_assignee_clears_its_own_stop_under_its_new_name() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-old", "b-other"]);
    create(dir, "own", "ready");
    let given = ok(dir, SET, assigned_to("own", "b-old", 1));
    let mut stop = report(&given, "blocked");
    stop["note"] = json!("needs a look");
    let stopped = ok_as(dir, "b-old", REPORT, stop);
    assert_eq!(stopped["held_by"], "b-old", "{stopped}");
    set_aliases(dir, &[("b-old", "b-new")]);

    let refused = as_agent(dir, "b-other", REPORT, report(&stopped, "started"));
    assert_eq!(refusal_code(&refused), "assignment-invalid", "{refused}");
    let resumed = ok_as(dir, "b-new", REPORT, report(&stopped, "started"));
    assert_eq!(resumed["state"], "started", "{resumed}");
    assert!(resumed.get("held_by").is_none(), "{resumed}");
    let read = ok(dir, QUEUE, json!({}));
    assert_eq!(queue_row(&read, "own")["started_by"], "b-new", "{read}");
}

/// Work told to an agent, then held by a blocker, then freed, reaches the agent's
/// open session again, at the version there, and it runs once.
#[test]
fn work_offered_then_blocked_reaches_the_open_session_again_when_freed() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "work", "ready");
    create(dir, "gate", "backlog");
    let mut session = Session::as_agent(dir, "b-x");
    let given = ok(dir, SET, assigned_to("work", "b-x", 1));
    let first = given["handed_over"]["line"].as_str().expect("line");
    assert_eq!(session.next_event()["meta"]["item_id"], json!(first));
    session.await_delivered(first);
    session.ack("work", first);

    let mut block = assigned_to("work", "b-x", 1);
    block["blocked_by"] = json!(["gate"]);
    block["version"] = given["version"].clone();
    let blocked = ok(dir, SET, block);
    assert!(blocked.get("handed_over").is_none(), "{blocked}");
    let read = session.ok(NEXT, json!({}));
    assert_eq!(read["waiting"][0]["why"], "blocked", "{read}");

    ok(
        dir,
        "hylla_card_move",
        json!({"card_key": "gate", "author": ORCH, "column": "done"}),
    );
    let event = session.next_event();
    assert_eq!(event["meta"]["card_id"], "work", "{event}");
    assert_ne!(
        event["meta"]["item_id"],
        json!(first),
        "a new line: {event}"
    );
    let next = session.ok(NEXT, json!({}));
    assert_eq!(next["status"], "next", "{next}");
    assert_eq!(next["assignment"]["handed_over"]["cause"], "released");
    assert_eq!(
        next["assignment"]["handed_over"]["line"],
        event["meta"]["item_id"]
    );
    let content = event["content"].as_str().expect("content");
    assert!(
        content.contains(next["assignment"]["version"].as_str().expect("version")),
        "the line names the generation there: {content}"
    );

    let started = session.ok(REPORT, report(&next["assignment"], "started"));
    assert_eq!(started["state"], "started");
    let twice = session.call(REPORT, report(&next["assignment"], "started"));
    assert_eq!(refusal_code(&twice), "drift", "{twice}");
    assert_eq!(queue_lines(dir, "work").len(), 2, "one line per handover");
    assert!(session.close().is_empty());
}

/// Work on a card moved to a column work is handed out from reaches its agent's
/// open session: the commonest way a row comes to be ready.
#[test]
fn a_card_moved_to_an_eligible_column_pushes_its_own_work() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "parked", "backlog");
    let mut session = Session::as_agent(dir, "b-x");
    let given = ok(dir, SET, assigned_to("parked", "b-x", 1));
    assert!(given.get("handed_over").is_none(), "{given}");
    let read = session.ok(NEXT, json!({}));
    assert_eq!(read["waiting"][0]["why"], "not_eligible", "{read}");

    let moved = ok(
        dir,
        "hylla_card_move",
        json!({"card_key": "parked", "author": ORCH, "column": "ready"}),
    );
    assert!(moved.get("queue_push_failed").is_none(), "{moved}");
    let event = session.next_event();
    assert_eq!(event["meta"]["card_id"], "parked", "{event}");
    let next = session.ok(NEXT, json!({}));
    assert_eq!(next["status"], "next", "{next}");
    assert_eq!(
        next["assignment"]["handed_over"]["line"],
        event["meta"]["item_id"]
    );
    assert!(session.close().is_empty());
}

/// A card moved out of the columns work is handed out from pushes its agent's next
/// row to its open session: one line, about that row, and no line about the moved card.
#[test]
fn a_card_leaving_an_eligible_column_pushes_the_next_row() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "first", "ready");
    create(dir, "second", "ready");
    let mut session = Session::as_agent(dir, "b-x");
    ok(dir, SET, assigned_to("first", "b-x", 1));
    let told = session.next_event();
    assert_eq!(told["meta"]["card_id"], "first", "control: {told}");
    let later = ok(dir, SET, assigned_to("second", "b-x", 2));
    assert!(later.get("handed_over").is_none(), "control: {later}");

    let moved = ok(
        dir,
        "hylla_card_move",
        json!({"card_key": "first", "author": ORCH, "column": "backlog"}),
    );
    assert!(moved.get("queue_push_failed").is_none(), "{moved}");
    let event = session.next_event();
    assert_eq!(event["meta"]["card_id"], "second", "{event}");
    let next = session.ok(NEXT, json!({}));
    assert_eq!(next["status"], "next", "{next}");
    assert_eq!(next["assignment"]["handed_over"]["cause"], "released");
    assert_eq!(
        next["assignment"]["handed_over"]["line"],
        event["meta"]["item_id"]
    );

    // A move to the column it is in writes nothing and releases nothing, so the
    // replay goes on to another column work is not handed out from: a real write
    // whose release finds the row already settled.
    let again = ok(
        dir,
        "hylla_card_move",
        json!({"card_key": "first", "author": ORCH, "column": "done"}),
    );
    assert_eq!(again["changed"], true, "control: a release ran: {again}");
    assert!(again.get("queue_push_failed").is_none(), "{again}");
    assert_eq!(queue_lines(dir, "first").len(), 1, "no line about it");
    assert_eq!(queue_lines(dir, "second").len(), 1, "one line");
    let last = sentinel(dir, "second", "b-x");
    assert_eq!(
        session.next_event()["meta"]["item_id"],
        last,
        "nothing reached the session before this"
    );
    assert!(session.close().is_empty());
}

/// An unfinished duty whose card was deleted keeps holding what waits on it: a
/// rewrite that leaves it out keeps it, a rewrite may name it, and the answer
/// counts it without naming it.
#[test]
fn a_rewrite_keeps_a_duty_whose_card_was_deleted() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x", "b-y"]);
    create(dir, "duty-card", "backlog");
    let duty = ok(dir, SET, assigned_to("duty-card", "b-y", 1));
    create(dir, "work", "ready");
    let mut blocked = assigned_to("work", "b-x", 1);
    blocked["blocked_by"] = json!([duty["assignment_id"]]);
    let row = ok(dir, SET, blocked.clone());
    let card = ok(dir, "hylla_card_get", json!({"card_id": "duty-card"}));
    ok(
        dir,
        "hylla_card_delete",
        json!({"card_key": "duty-card", "version": card["version"], "thread": []}),
    );

    let mut rank = assigned_to("work", "b-x", 2);
    rank["version"] = row["version"].clone();
    let kept = ok(dir, SET, rank);
    assert_eq!(kept["blocked_out_of_sight"], 1, "{kept}");
    assert!(kept.get("gone_blockers_cleared").is_none(), "{kept}");
    assert!(kept.get("handed_over").is_none(), "{kept}");
    let read = ok_as(dir, "b-x", NEXT, json!({}));
    assert_eq!(read["waiting"][0]["why"], "blocked", "{read}");
    assert!(!read.to_string().contains("duty-card"), "{read}");

    blocked["version"] = kept["version"].clone();
    let named = ok(dir, SET, blocked);
    assert_eq!(named["blocked_out_of_sight"], 1, "{named}");
}

/// A blocker with no row left can never finish. A rewrite may keep it by naming
/// it; leaving it out clears it and says so, so no wait ends without a word. A
/// card's id, as an answer shows it, names a live blocker as its key does.
#[test]
fn clearing_a_gone_blocker_says_so() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    create(dir, "gone", "backlog");
    create(dir, "open", "backlog");
    create(dir, "work", "ready");
    let mut blocked = assigned_to("work", "b-x", 1);
    blocked["blocked_by"] = json!(["gone", "open"]);
    let row = ok(dir, SET, blocked.clone());
    let ids = row["blocked_by"].as_array().expect("named").clone();
    assert_eq!(ids.len(), 2, "{row}");
    let card = ok(dir, "hylla_card_get", json!({"card_id": "gone"}));
    ok(
        dir,
        "hylla_card_delete",
        json!({"card_key": "gone", "version": card["version"], "thread": []}),
    );
    let read = ok_as(dir, "b-x", NEXT, json!({}));
    assert_eq!(read["waiting"][0]["blocked_gone"], 1, "{read}");
    assert!(!read.to_string().contains("\"gone\""), "{read}");

    blocked["version"] = row["version"].clone();
    let kept = ok(dir, SET, blocked);
    assert!(kept.get("gone_blockers_cleared").is_none(), "{kept}");
    assert_eq!(kept["blocked_out_of_sight"], 1, "{kept}");
    let unheld = one(
        dir,
        SET,
        json!({"card_key": "open", "author": ORCH, "state": "queued", "scope": "s",
            "blocked_by": ["gone"]}),
    );
    assert_eq!(
        refusal_code(&unheld),
        "assignment-invalid",
        "not on this row: {unheld}"
    );

    let mut by_id = assigned_to("work", "b-x", 1);
    by_id["version"] = kept["version"].clone();
    by_id["blocked_by"] = json!(kept["blocked_by"]);
    let cleared = ok(dir, SET, by_id);
    assert_eq!(cleared["gone_blockers_cleared"], 1, "{cleared}");
    assert_eq!(
        cleared["blocked_by"].as_array().expect("named").len(),
        1,
        "the live one, named by its id: {cleared}"
    );
    let still = ok_as(dir, "b-x", NEXT, json!({}));
    assert_eq!(still["waiting"][0]["why"], "blocked", "{still}");
    assert!(still["waiting"][0].get("blocked_gone").is_none(), "{still}");
}

/// An agent waiting on `blocker` with its session open, and nothing else due.
fn an_agent_held_by(dir: &Path, blocker: &Value) -> Session {
    create(dir, "held", "ready");
    let mut held = assigned_to("held", "b-held", 1);
    held["blocked_by"] = json!([blocker]);
    let mut session = Session::as_agent(dir, "b-held");
    let row = ok(dir, SET, held);
    assert!(row.get("handed_over").is_none(), "{row}");
    let next = session.ok(NEXT, json!({}));
    assert_eq!(next["waiting"][0]["why"], "blocked", "{next}");
    session
}

/// What a release pushed reached the held agent's open session as its one line,
/// caused by the release.
fn assert_pushed_by_release(session: &mut Session, dir: &Path) {
    let event = session.next_event();
    assert_eq!(event["meta"]["card_id"], "held", "{event}");
    let next = session.ok(NEXT, json!({}));
    assert_eq!(next["status"], "next", "{next}");
    assert_eq!(next["assignment"]["handed_over"]["cause"], "released");
    assert_eq!(
        next["assignment"]["handed_over"]["line"],
        event["meta"]["item_id"]
    );
    assert_eq!(queue_lines(dir, "held").len(), 1, "one line");
}

/// An assignment finishing pushes to the agent it held.
#[test]
fn an_assignment_finishing_pushes_to_the_agent_it_held() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    create(dir, "first", "ready");
    let given = ok(dir, SET, assigned_to("first", "b-x", 1));
    let mut session = an_agent_held_by(dir, &given["assignment_id"]);

    let started = ok_as(dir, "b-x", REPORT, report(&given, "started"));
    ok_as(dir, "b-x", REPORT, report(&started, "done"));

    assert_pushed_by_release(&mut session, dir);
    assert!(session.close().is_empty());
}

/// A card moved to a releasing column pushes to the agent it held, and the
/// tool's answer reports no failed push.
#[test]
fn a_card_moved_to_a_releasing_column_pushes_to_the_agent_it_held() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "gate", "backlog");
    let mut session = an_agent_held_by(dir, &json!("gate"));

    let moved = ok(
        dir,
        "hylla_card_move",
        json!({"card_key": "gate", "author": ORCH, "column": "done"}),
    );
    assert!(moved.get("queue_push_failed").is_none(), "{moved}");

    assert_pushed_by_release(&mut session, dir);
    assert!(session.close().is_empty());
}

/// A question answered through the tool pushes to the agent it held, and the
/// tool's answer reports no failed push.
#[test]
fn a_question_answered_pushes_to_the_agent_it_held() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-asked"]);
    create(dir, "asked", "backlog");
    let question = ok(
        dir,
        "hylla_question_ask",
        json!({"card_id": "asked", "author": ORCH, "title": "Which way?", "body": "b",
            "to": ["b-asked"]}),
    )["node_id"]
        .clone();
    let mut session = an_agent_held_by(dir, &question);

    let answered = ok(
        dir,
        "hylla_question_answer",
        json!({"question_id": question, "author": "b-asked", "body": "This way."}),
    );
    assert_eq!(answered["kind"], "work.answer", "{answered}");
    assert!(answered.get("queue_push_failed").is_none(), "{answered}");

    assert_pushed_by_release(&mut session, dir);
    assert!(session.close().is_empty());
}

/// A declaration that cannot be read does not undo a move or an answer that has
/// landed: each stands and says the push failed.
#[test]
fn a_failed_push_leaves_the_write_standing_and_says_so() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "gate", "backlog");
    create(dir, "asked", "backlog");
    let question = ok(
        dir,
        "hylla_question_ask",
        json!({"card_id": "asked", "author": ORCH, "title": "Which way?", "body": "b"}),
    )["node_id"]
        .clone();
    on_settings(dir, async |db| {
        db.setting_set("board.queue", &json!({"states": "not a list"}))
            .await
            .expect("write the row");
    });

    let moved = ok(
        dir,
        "hylla_card_move",
        json!({"card_key": "gate", "author": ORCH, "column": "done"}),
    );
    assert_eq!(moved["column"], "done", "{moved}");
    assert!(moved["queue_push_failed"].is_string(), "{moved}");

    // The command line's move says so as well.
    let output = settings_rows::hylla(dir)
        .args(["--json", "board", "card", "move", "gate", "ready"])
        .output()
        .expect("hylla board card move");
    let printed = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(printed.contains("queue_push_failed"), "{printed}");

    let answered = ok(
        dir,
        "hylla_question_answer",
        json!({"question_id": question, "author": ORCH, "body": "This way."}),
    );
    assert_eq!(answered["kind"], "work.answer", "{answered}");
    assert!(answered["queue_push_failed"].is_string(), "{answered}");
}

/// A delete names the duties left on the card. A duty on a gone card reads as
/// gone and takes only the write that finishes it. A private card is not gone:
/// that write reads as a key naming nothing.
#[test]
fn a_duty_on_a_deleted_card_is_named_and_can_only_be_finished() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    create(dir, "doomed", "backlog");
    create(dir, "hidden", "done");
    let given = ok(dir, SET, assigned_to("doomed", "b-x", 1));
    let hidden = ok(dir, SET, assigned_to("hidden", "b-x", 2));

    let card = ok(dir, "hylla_card_get", json!({"card_id": "doomed"}));
    let deleted = ok(
        dir,
        "hylla_card_delete",
        json!({"card_key": "doomed", "version": card["version"], "thread": []}),
    );
    assert_eq!(
        deleted["assignments_left"],
        json!([given["assignment_id"]]),
        "{deleted}"
    );

    let next = ok_as(dir, "b-x", NEXT, json!({}));
    let waits: Vec<&str> = next["waiting"]
        .as_array()
        .expect("waiting")
        .iter()
        .filter_map(|row| row["why"].as_str())
        .collect();
    assert!(waits.contains(&"card_gone"), "{next}");

    let mut requeue = assigned_to("doomed", "b-x", 1);
    requeue["version"] = given["version"].clone();
    let refused = one(dir, SET, requeue.clone());
    assert_eq!(refusal_code(&refused), "card-not-found", "{refused}");
    let never = one(
        dir,
        SET,
        json!({"card_key": "never", "author": ORCH, "state": "done",
        "scope": "s"}),
    );
    assert_eq!(refusal_code(&never), "card-not-found", "{never}");

    set_private(dir, "done", true);
    let mut closing = assigned_to("hidden", "b-x", 2);
    closing["state"] = json!("done");
    closing["version"] = hidden["version"].clone();
    let private = one(dir, SET, closing);
    assert_eq!(refusal_code(&private), "card-not-found", "{private}");

    requeue["state"] = json!("done");
    let closed = ok(dir, SET, requeue);
    assert_eq!(closed["state"], "done", "{closed}");
    let after = ok_as(dir, "b-x", NEXT, json!({}));
    assert!(!after.to_string().contains("card_gone"), "{after}");
}

/// A queue no row declares refuses on every queue tool rather than reading as
/// an empty one, and a serve started since does not put the row back. What else
/// the board does goes on without it: a move still lands and pushes nothing.
#[test]
fn an_absent_queue_row_refuses_through_every_tool() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    create(dir, "work", "backlog");
    assert_eq!(ok_as(dir, "b-x", NEXT, json!({}))["status"], "waiting");

    let removed = on_settings(dir, async |db| {
        db.setting_delete("board.queue").await.expect("delete")
    });
    assert!(removed, "the row was there to remove");

    for (tool, args) in [
        (NEXT, json!({})),
        (AVAILABLE, json!({})),
        (
            REPORT,
            json!({"assignment_id": "x", "version": uuid_like(), "state": "started"}),
        ),
    ] {
        let refused = as_agent(dir, "b-x", tool, args);
        assert_eq!(
            refusal_code(&refused),
            "assignment-invalid",
            "{tool}: {refused}"
        );
    }
    let refused = one(dir, SET, assigned_to("work", "b-x", 1));
    assert_eq!(refusal_code(&refused), "assignment-invalid", "{refused}");

    let moved = ok(
        dir,
        "hylla_card_move",
        json!({"card_key": "work", "author": ORCH, "column": "done"}),
    );
    assert_eq!(moved["column"], "done", "{moved}");
    assert!(moved.get("queue_push_failed").is_none(), "{moved}");
}

async fn open_work(data_dir: &Path) -> WorkGraph {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("definition"));
    let path = Utf8PathBuf::from_path_buf(data_dir.join("work.db")).expect("utf8");
    WorkGraph::open_at(&path, &cascade)
        .await
        .expect("open work.db")
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
}

/// A write no tool can make: an MCP write is never the person's.
fn on_work<T>(data_dir: &Path, work: impl AsyncFnOnce(WorkGraph) -> T) -> T {
    runtime().block_on(async { work(open_work(data_dir).await).await })
}

fn set_queue(data_dir: &Path, change: impl FnOnce(&mut Value)) {
    let mut queue =
        serde_json::to_value(hylla_settings::shipped_board_queue().expect("the shipped queue"))
            .expect("a queue serializes");
    change(&mut queue);
    on_settings(data_dir, async |db| {
        db.setting_set("board.queue", &queue)
            .await
            .expect("write the row");
    });
}

fn holes(data_dir: &Path) -> Value {
    ok(data_dir, HOLES, json!({}))
}

fn hole<'a>(read: &'a Value, card: &str, state: &str) -> Option<&'a Value> {
    read["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| row["card_id"] == json!(card) && row["state"] == json!(state))
}

fn unknown<'a>(read: &'a Value, card: &str, observation: &str) -> Option<&'a Value> {
    read["unknown_evidence"]
        .as_array()
        .expect("unknown_evidence")
        .iter()
        .find(|row| row["card_id"] == json!(card) && row["observation"] == json!(observation))
}

fn queue_row<'a>(read: &'a Value, card: &str) -> &'a Value {
    read["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|row| row["card_id"] == json!(card))
        .unwrap_or_else(|| panic!("no row on {card}: {read}"))
}

fn delete_card(data_dir: &Path, key: &str) {
    let card = ok(data_dir, "hylla_card_get", json!({"card_id": key}));
    ok(
        data_dir,
        "hylla_card_delete",
        json!({"card_key": key, "version": card["version"], "thread": []}),
    );
}

fn lock_of(data_dir: &Path, name: &str) -> PathBuf {
    data_dir.join("board-sessions").join(format!("{name}.lock"))
}

/// Declares each `(old, new)`, keeping the shipped alias a write as `ORCH` needs.
fn set_aliases(data_dir: &Path, pairs: &[(&str, &str)]) {
    let mut aliases = serde_json::Map::new();
    aliases.insert("orchestrator".to_owned(), json!("orch"));
    for (old, new) in pairs {
        aliases.insert((*old).to_owned(), json!(new));
    }
    on_settings(data_dir, async |db| {
        db.setting_set(
            hylla_settings::BOARD_ALIASES_KEY,
            &json!({"aliases": aliases}),
        )
        .await
        .expect("write the row");
    });
}

#[cfg(target_os = "macos")]
fn quiet_about<'a>(read: &'a Value, card: &str, item: &Value) -> Option<&'a Value> {
    read["rows"].as_array().expect("rows").iter().find(|row| {
        row["card_id"] == json!(card)
            && row["state"] == json!("quiet")
            && row["source"]["node"] == *item
    })
}

/// Each structural state on its own row, with what it rests on. "Unassigned" by
/// authorship goes by the card's first version alone: a later version by the
/// person does not make an agent's card theirs, nor the reverse. A finished duty
/// on a deleted card owes nothing and gives no row.
#[test]
fn holes_name_each_structural_state() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x", "b-y"]);
    create(dir, "bare-ready", "ready");
    create(dir, "agent-made", "backlog");
    on_work(dir, async |work| {
        let developer = Author::new(hylla_work::DEVELOPER).expect("author");
        let columns = DeclaredColumns::new(["backlog"]).expect("columns");
        let made = work
            .create_card(
                NewCard {
                    key: "dev-made".to_owned(),
                    author: developer.clone(),
                    title: "dev-made".to_owned(),
                    column: "backlog".to_owned(),
                    body: "body".to_owned(),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("the person's card");
        work.revise(&made, Author::new("orch").expect("author"), "edited")
            .await
            .expect("an agent's later version");
        let id = work
            .id_for(WorkNodeKind::Card, "agent-made")
            .expect("card id");
        let theirs = work.node(&id).await.expect("the agent's card");
        work.revise(&theirs, developer, "edited")
            .await
            .expect("the person's later version");
    });

    create(dir, "no-owner", "ready");
    ok(
        dir,
        SET,
        json!({"card_key": "no-owner", "author": ORCH, "assignee": "b-x", "rank": 11,
            "state": "queued", "scope": "s"}),
    );
    create(dir, "no-staff", "ready");
    ok(
        dir,
        SET,
        json!({"card_key": "no-staff", "author": ORCH, "owner": "orch", "rank": 12,
            "state": "queued", "scope": "s"}),
    );
    create(dir, "no-rank", "ready");
    ok(
        dir,
        SET,
        json!({"card_key": "no-rank", "author": ORCH, "owner": "orch", "assignee": "b-x",
            "state": "queued", "scope": "s"}),
    );
    create(dir, "tie-a", "ready");
    create(dir, "tie-b", "ready");
    let tie_a = ok(dir, SET, assigned_to("tie-a", "b-y", 3));
    let tie_b = ok(dir, SET, assigned_to("tie-b", "b-y", 3));

    create(dir, "parked-card", "ready");
    set_queue(dir, |queue| {
        queue["states"]
            .as_array_mut()
            .expect("states")
            .push(json!({"name": "parked", "means": "waiting"}));
    });
    let mut parked = assigned_to("parked-card", "b-x", 20);
    parked["state"] = json!("parked");
    ok(dir, SET, parked);
    set_queue(dir, |_| {});

    create(dir, "gone-card", "backlog");
    let gone = ok(dir, SET, assigned_to("gone-card", "b-x", 21));
    delete_card(dir, "gone-card");
    create(dir, "done-gone", "backlog");
    let mut finished = assigned_to("done-gone", "b-x", 22);
    finished["state"] = json!("done");
    ok(dir, SET, finished);
    delete_card(dir, "done-gone");

    let read = holes(dir);
    assert!(read["snapshot"].as_i64().is_some(), "{read}");
    let mut found: Vec<(String, String)> = read["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .filter(|row| row["state"] != json!("gone"))
        .map(|row| {
            (
                row["card_id"].as_str().expect("card").to_owned(),
                row["state"].as_str().expect("state").to_owned(),
            )
        })
        .collect();
    found.sort();
    let want: Vec<(String, String)> = [
        ("bare-ready", "unassigned"),
        ("dev-made", "unassigned"),
        ("gone-card", "card_gone"),
        ("no-owner", "unowned"),
        ("no-rank", "no_rank"),
        ("no-staff", "unstaffed"),
        ("parked-card", "undeclared_state"),
        ("tie-a", "rank_tied"),
        ("tie-b", "rank_tied"),
    ]
    .into_iter()
    .map(|(card, state)| (card.to_owned(), state.to_owned()))
    .collect();
    assert_eq!(found, want, "{read}");

    let column = hole(&read, "bare-ready", "unassigned").expect("row");
    assert_eq!(column["source"]["kind"], "column", "{column}");
    assert!(column.get("assignment_id").is_none(), "{column}");
    assert_eq!(column["escalate_to"], "orch", "{column}");
    let author = hole(&read, "dev-made", "unassigned").expect("row");
    assert_eq!(author["source"]["kind"], "first_author", "{author}");

    let no_owner = hole(&read, "no-owner", "unowned").expect("row");
    assert_eq!(no_owner["source"]["kind"], "assignment", "{no_owner}");
    assert_eq!(no_owner["escalate_to"], "orch", "{no_owner}");
    assert_eq!(no_owner["assignee"], "b-x", "{no_owner}");
    assert!(no_owner["observed_at"].is_string(), "{no_owner}");

    assert_eq!(
        hole(&read, "tie-a", "rank_tied").expect("row")["assignment_id"],
        tie_a["assignment_id"]
    );
    assert_eq!(
        hole(&read, "tie-b", "rank_tied").expect("row")["assignment_id"],
        tie_b["assignment_id"]
    );

    let card_gone = hole(&read, "gone-card", "card_gone").expect("row");
    assert_eq!(
        card_gone["assignment_id"], gone["assignment_id"],
        "{card_gone}"
    );
    assert_eq!(card_gone["source"]["kind"], "last_placement", "{card_gone}");
    assert!(card_gone["source"]["version"].is_string(), "{card_gone}");
    assert!(card_gone["source"]["closed_at"].is_i64(), "{card_gone}");
}

/// A column turning private on an open session takes everything on its cards
/// out: rows, ties that needed them, activity written on them, and any count of
/// them. Sight is read on each call, so the rows come back with the column.
#[test]
fn a_column_turning_private_removes_row_count_and_evidence() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    create(dir, "secret-work", "ready");
    create(dir, "secret-free", "ready");
    create(dir, "public-work", "running");
    ok(dir, SET, assigned_to("secret-work", "b-x", 1));
    ok(dir, SET, assigned_to("public-work", "b-x", 1));
    ok(
        dir,
        "hylla_card_comment",
        json!({"card_key": "secret-work", "author": "b-x", "body": "on it"}),
    );

    let mut reader = Session::open(dir, &["serve"]);
    let before = reader.ok(HOLES, json!({}));
    assert!(
        hole(&before, "secret-free", "unassigned").is_some(),
        "{before}"
    );
    assert!(
        hole(&before, "secret-work", "rank_tied").is_some(),
        "{before}"
    );
    assert!(
        hole(&before, "public-work", "rank_tied").is_some(),
        "{before}"
    );
    assert!(
        unknown(&before, "public-work", "actual_write_or_ack").is_none(),
        "the control: its comment counts while its card is seen: {before}"
    );

    set_private(dir, "ready", true);
    let hidden = reader.ok(HOLES, json!({}));
    assert!(!hidden.to_string().contains("secret"), "{hidden}");
    assert!(
        hole(&hidden, "public-work", "rank_tied").is_none(),
        "one visible row is no tie: {hidden}"
    );
    assert!(
        unknown(&hidden, "public-work", "actual_write_or_ack").is_some(),
        "a comment on a private card proves nothing to this reader: {hidden}"
    );
    assert!(
        hidden["rows"].as_array().expect("rows").len()
            < before["rows"].as_array().expect("rows").len(),
        "{hidden}"
    );

    set_private(dir, "ready", false);
    let back = reader.ok(HOLES, json!({}));
    assert_eq!(back["rows"], {
        let mut rows = before["rows"].clone();
        for (row, then) in rows
            .as_array_mut()
            .expect("rows")
            .iter_mut()
            .zip(back["rows"].as_array().expect("rows"))
        {
            row["observed_at"] = then["observed_at"].clone();
        }
        rows
    });
    assert!(reader.close().is_empty());
}

/// An unread item on a card turning private is out of the reader's sight, so no
/// quiet row names it, even past the wait and with its session holding its name.
/// The row for what the reader still sees is the control that the evidence was read.
#[cfg(target_os = "macos")]
#[test]
fn a_quiet_row_never_names_an_unread_item_on_a_card_turned_private() {
    const SHORT_WAIT_SECONDS: u64 = 1;
    const PAUSE_SECONDS: u64 = 2;
    let env = env();
    let dir = env.data_dir.as_path();
    set_queue(dir, |queue| {
        queue["quiet_seconds"] = json!(SHORT_WAIT_SECONDS);
    });
    create(dir, "secret-work", "ready");
    create(dir, "public-work", "running");
    let session = Session::as_agent(dir, "b-x");
    let given = ok(dir, SET, assigned_to("public-work", "b-x", 1));
    let line = json!(given["handed_over"]["line"].as_str().expect("line"));
    let unread = sentinel(dir, "secret-work", "b-x");
    std::thread::sleep(Duration::from_secs(PAUSE_SECONDS));

    let seen = holes(dir);
    assert!(
        quiet_about(&seen, "public-work", &unread).is_some(),
        "{seen}"
    );

    set_private(dir, "ready", true);
    let hidden = holes(dir);
    assert!(
        quiet_about(&hidden, "public-work", &line).is_some(),
        "{hidden}"
    );
    assert!(
        quiet_about(&hidden, "public-work", &unread).is_none(),
        "{hidden}"
    );
    let said = hidden.to_string();
    assert!(
        !said.contains(unread.as_str().expect("id")) && !said.contains("secret"),
        "{hidden}"
    );
    session.close();
}

/// A real session holding its name is seen, and its going is seen, with nothing
/// inferred from a lease or a last-seen time.
#[cfg(target_os = "macos")]
#[test]
fn a_held_lock_then_a_free_one_says_gone() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "work", "ready");
    let session = Session::as_agent(dir, "b-x");
    ok(dir, SET, assigned_to("work", "b-x", 1));

    let held = holes(dir);
    assert!(hole(&held, "work", "gone").is_none(), "{held}");
    assert!(unknown(&held, "work", "holder").is_none(), "{held}");

    session.close();
    let free = holes(dir);
    let gone = hole(&free, "work", "gone").expect("the name is free");
    assert_eq!(gone["source"]["kind"], "holder_observation", "{gone}");
    assert_eq!(gone["escalate_to"], "orch", "{gone}");
    assert!(gone.get("source_at").is_none(), "{gone}");

    let again = Session::as_agent(dir, "b-x");
    let back = holes(dir);
    assert!(hole(&back, "work", "gone").is_none(), "{back}");
    again.close();
}

/// Reading a holder never claims it. A claim would refuse a serve starting at
/// that moment, so the lock's file stays byte for byte and a new serve starts.
#[cfg(target_os = "macos")]
#[test]
fn reading_holes_never_claims_a_name() {
    use std::os::unix::fs::MetadataExt;
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    create(dir, "work", "ready");
    ok(dir, SET, assigned_to("work", "b-x", 1));
    let lock = lock_of(dir, "b-x");
    let bytes = std::fs::read(&lock).expect("the lock a session left");
    let before = std::fs::metadata(&lock).expect("metadata");

    for _ in 0..3 {
        assert!(hole(&holes(dir), "work", "gone").is_some());
    }

    let after = std::fs::metadata(&lock).expect("metadata");
    assert_eq!(std::fs::read(&lock).expect("bytes"), bytes);
    assert_eq!(
        (
            before.ino(),
            before.len(),
            before.mtime(),
            before.mtime_nsec()
        ),
        (after.ino(), after.len(), after.mtime(), after.mtime_nsec())
    );
    Session::as_agent(dir, "b-x").close();
}

/// An old name means its current session, so the lock read is the current name's:
/// the old name's own free lock says nothing about a session running as the new.
#[cfg(target_os = "macos")]
#[test]
fn an_alias_observes_the_current_names_lock() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-old", "b-new"]);
    create(dir, "work", "ready");
    ok(dir, SET, assigned_to("work", "b-old", 1));
    assert!(hole(&holes(dir), "work", "gone").is_some(), "both free");
    on_settings(dir, async |db| {
        db.setting_set(
            hylla_settings::BOARD_ALIASES_KEY,
            &json!({"aliases": {"orchestrator": "orch", "b-old": "b-new"}}),
        )
        .await
        .expect("write the row");
    });
    assert!(lock_of(dir, "b-old").exists(), "the old name's free lock");

    let session = Session::as_agent(dir, "b-new");
    let read = holes(dir);
    assert!(hole(&read, "work", "gone").is_none(), "{read}");
    session.close();
}

/// A serve keeps the name it resolved when it started. Declaring an alias under a
/// running session leaves its lock on the old name and the new name's free, and
/// that session is not gone until both are free.
#[cfg(target_os = "macos")]
#[test]
fn a_session_still_holding_its_old_name_is_not_gone() {
    let env = env_polling(NO_POLL_MS);
    let dir = env.data_dir.as_path();
    bind(dir, &["b-new"]);
    create(dir, "work", "ready");
    let session = Session::as_agent(dir, "b-old");
    ok(dir, SET, assigned_to("work", "b-old", 1));
    set_aliases(dir, &[("b-old", "b-new")]);
    assert!(lock_of(dir, "b-new").exists(), "the new name's free lock");

    let read = holes(dir);
    assert!(hole(&read, "work", "gone").is_none(), "{read}");
    assert!(unknown(&read, "work", "holder").is_none(), "{read}");

    session.close();
    let free = holes(dir);
    assert!(hole(&free, "work", "gone").is_some(), "{free}");
}

/// A comment under an older name is the session's own act, so the wired read must
/// look under every name it goes by.
#[test]
fn a_comment_under_an_old_name_is_the_sessions_own_act() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-old"]);
    create(dir, "work", "ready");
    ok(dir, SET, assigned_to("work", "b-old", 1));
    let before = holes(dir);
    assert!(
        unknown(&before, "work", "actual_write_or_ack").is_some(),
        "the control: {before}"
    );
    ok(
        dir,
        "hylla_card_comment",
        json!({"card_key": "work", "author": "b-old", "body": "on it"}),
    );
    set_aliases(dir, &[("b-old", "b-new")]);
    let read = holes(dir);
    assert!(
        unknown(&read, "work", "actual_write_or_ack").is_none(),
        "{read}"
    );
}

/// Session evidence speaks only of a duty in an eligible column: nothing is
/// handed out of any other, so a session owes it no sign of life.
#[test]
fn session_evidence_speaks_only_of_an_eligible_column() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    create(dir, "now", "ready");
    create(dir, "later", "backlog");
    ok(dir, SET, assigned_to("now", "b-x", 1));
    ok(dir, SET, assigned_to("later", "b-x", 2));
    let read = holes(dir);
    assert!(
        unknown(&read, "now", "actual_write_or_ack").is_some(),
        "the control: {read}"
    );
    assert!(
        unknown(&read, "later", "actual_write_or_ack").is_none(),
        "{read}"
    );
    assert!(unknown(&read, "later", "holder").is_none(), "{read}");
    assert!(hole(&read, "later", "gone").is_none(), "{read}");
    if cfg!(target_os = "macos") {
        assert!(hole(&read, "now", "gone").is_some(), "the control: {read}");
    }
}

/// No lock file is not a free lock: the name was never observed. Holder JSON in
/// a lock nobody holds is not evidence of a holder either.
#[test]
fn no_lock_file_is_unknown_and_stale_holder_words_are_not_held() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "work", "ready");
    ok(
        dir,
        "hylla_card_comment",
        json!({"card_key": "work", "author": "b-writer", "body": "here"}),
    );
    ok(dir, SET, assigned_to("work", "b-writer", 1));

    let never = holes(dir);
    assert!(hole(&never, "work", "gone").is_none(), "{never}");
    assert!(unknown(&never, "work", "holder").is_some(), "{never}");

    let lock = lock_of(dir, "b-writer");
    std::fs::create_dir_all(lock.parent().expect("parent")).expect("dir");
    std::fs::write(&lock, br#"{"pid":1,"started_at":"old","cwd":"fixture"}"#).expect("lock");
    let stale = holes(dir);
    if cfg!(target_os = "macos") {
        assert!(hole(&stale, "work", "gone").is_some(), "{stale}");
        assert!(unknown(&stale, "work", "holder").is_none(), "{stale}");
    } else {
        assert!(hole(&stale, "work", "gone").is_none(), "{stale}");
        assert!(unknown(&stale, "work", "holder").is_some(), "{stale}");
    }
}

/// Off macOS no lock read is proven, so nothing is claimed either way.
#[cfg(not(target_os = "macos"))]
#[test]
fn other_platforms_say_unknown() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "work", "ready");
    let session = Session::as_agent(dir, "b-x");
    ok(dir, SET, assigned_to("work", "b-x", 1));
    let held = holes(dir);
    assert!(hole(&held, "work", "gone").is_none(), "{held}");
    assert!(unknown(&held, "work", "holder").is_some(), "{held}");
    session.close();
    let closed = holes(dir);
    assert!(hole(&closed, "work", "gone").is_none(), "{closed}");
    assert!(unknown(&closed, "work", "holder").is_some(), "{closed}");
}

/// An owner editing a rank is no act of the assignee's. Until the assignee acts
/// the read says the evidence is missing, never `no_signal`, and a fresh comment
/// of its own settles it with no row.
#[test]
fn activity_is_unknown_and_never_inferred() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "work", "ready");
    let session = Session::as_agent(dir, "b-x");
    let given = ok(dir, SET, assigned_to("work", "b-x", 1));
    let mut edit = assigned_to("work", "b-x", 2);
    edit["version"] = given["version"].clone();
    ok(dir, SET, edit);

    let silent = holes(dir);
    assert!(hole(&silent, "work", "no_signal").is_none(), "{silent}");
    assert!(
        unknown(&silent, "work", "actual_write_or_ack").is_some(),
        "{silent}"
    );

    ok(
        dir,
        "hylla_card_comment",
        json!({"card_key": "work", "author": "b-x", "body": "on it"}),
    );
    let active = holes(dir);
    assert!(hole(&active, "work", "no_signal").is_none(), "{active}");
    assert!(
        unknown(&active, "work", "actual_write_or_ack").is_none(),
        "{active}"
    );
    session.close();
}

/// A declared wait spent, on a real session, with only the declaration changed
/// between the two reads. An item this session was handed and did not acknowledge
/// is `quiet`, since delivered is not received, until it acknowledges. The offer
/// stands past an edit, whose line names the generation it carried. An old comment
/// proves nothing about now, so activity goes back to unknown and `no_signal` still
/// does not fire. An item sent to an older name is overdue for the session too.
/// Only macOS observes a held lock, which `quiet` needs.
#[cfg(target_os = "macos")]
#[test]
fn delivered_is_not_received_and_an_offer_survives_an_edit() {
    // No setup on a loaded host outlasts the long wait, and every read is its own
    // serve, so each reads the row as declared when it starts. The pause outlasts
    // the short wait, so a slow host only makes the late read later.
    const LONG_WAIT_SECONDS: u64 = 3600;
    const SHORT_WAIT_SECONDS: u64 = 1;
    const PAUSE_SECONDS: u64 = 2;
    let env = env();
    let dir = env.data_dir.as_path();
    set_queue(dir, |queue| {
        queue["quiet_seconds"] = json!(LONG_WAIT_SECONDS);
    });
    bind(dir, &["b-was"]);
    create(dir, "work", "ready");
    let to_old_name = ok(
        dir,
        "hylla_card_comment",
        json!({"card_key": "work", "author": ORCH, "body": "to the old name", "to": ["b-was"]}),
    )["node_id"]
        .clone();
    set_aliases(dir, &[("b-was", "b-x")]);
    let mut session = Session::as_agent(dir, "b-x");
    let given = ok(dir, SET, assigned_to("work", "b-x", 1));
    let line = given["handed_over"]["line"].as_str().expect("line");
    let line_id = json!(line);
    let mut heard = session.next_event();
    if heard["meta"]["item_id"] != line_id {
        assert_eq!(heard["meta"]["item_id"], to_old_name, "{heard}");
        heard = session.next_event();
    }
    assert_eq!(heard["meta"]["item_id"], line_id, "{heard}");
    session.await_delivered(line);
    let mut edit = assigned_to("work", "b-x", 2);
    edit["version"] = given["version"].clone();
    let edited = ok(dir, SET, edit);
    assert_ne!(edited["version"], edited["handed_over"]["generation"]);
    ok(
        dir,
        "hylla_card_comment",
        json!({"card_key": "work", "author": "b-x", "body": "on it"}),
    );

    let fresh = holes(dir);
    assert!(hole(&fresh, "work", "quiet").is_none(), "{fresh}");
    assert!(hole(&fresh, "work", "not_started").is_none(), "{fresh}");
    assert!(
        unknown(&fresh, "work", "actual_write_or_ack").is_none(),
        "the comment is fresh: {fresh}"
    );

    set_queue(dir, |queue| {
        queue["quiet_seconds"] = json!(SHORT_WAIT_SECONDS);
    });
    std::thread::sleep(Duration::from_secs(PAUSE_SECONDS));

    let late = holes(dir);
    let quiet = quiet_about(&late, "work", &line_id).expect("delivered and unread");
    assert_eq!(quiet["source"]["kind"], "pending", "{quiet}");
    assert_ne!(quiet["source_at"], quiet["observed_at"], "{quiet}");
    assert!(
        quiet_about(&late, "work", &to_old_name).is_some(),
        "sent to an older name of this session: {late}"
    );
    let unstarted = hole(&late, "work", "not_started").expect("still waiting");
    assert_eq!(unstarted["source"]["kind"], "offer", "{unstarted}");
    assert_eq!(unstarted["source"]["node"], json!(line), "{unstarted}");
    assert_eq!(
        unstarted["source_at"], edited["handed_over"]["at"],
        "{unstarted}"
    );
    assert_eq!(
        unstarted["assignment_id"], edited["assignment_id"],
        "{unstarted}"
    );
    assert!(hole(&late, "work", "no_signal").is_none(), "{late}");
    assert!(
        unknown(&late, "work", "actual_write_or_ack").is_some(),
        "{late}"
    );

    session.ack("work", line);
    let read = holes(dir);
    assert!(quiet_about(&read, "work", &line_id).is_none(), "{read}");
    assert!(hole(&read, "work", "not_started").is_some(), "{read}");
    session.close();
}

/// Neither read can answer with no queue declared: an empty answer would read as
/// a queue with nothing wrong.
#[test]
fn an_absent_queue_refuses_both_reads() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "work", "ready");
    assert!(
        holes(dir)["rows"].as_array().is_some(),
        "the control answers"
    );
    assert!(ok(dir, QUEUE, json!({}))["rows"].as_array().is_some());
    let removed = on_settings(dir, async |db| {
        db.setting_delete("board.queue").await.expect("delete")
    });
    assert!(removed, "the row was there to remove");
    for tool in [HOLES, QUEUE] {
        let refused = one(dir, tool, json!({}));
        assert_eq!(refusal_code(&refused), "assignment-invalid", "{refused}");
        assert!(refused.get("result").is_none(), "{refused}");
    }
}

/// Both reads are the orchestrator's: a plain serve with no channel answers, a
/// serve pinned to a card is refused, and an argument neither declares is refused
/// rather than ignored.
#[test]
fn the_reads_are_the_orchestrators_and_need_no_channel() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "work", "ready");
    let mut plain = Session::open(dir, &["serve"]);
    let mut pinned = Session::pinned(dir, "work", "b-x");
    for tool in [HOLES, QUEUE] {
        plain.ok(tool, json!({}));
        let refused = pinned.call(tool, json!({}));
        assert_eq!(
            refusal_code(&refused),
            "settings-admin-forbidden",
            "{tool}: {refused}"
        );
        let odd = plain.call(tool, json!({"not_declared": 1}));
        assert_eq!(odd["result"]["isError"], true, "{tool}: {odd}");
    }
    plain.close();
    pinned.close();
}

/// Takes the bytes of `settings.db` and its write-ahead log, so a settings write
/// shows however it was made. The log's shared-memory index changes on any read,
/// so it says nothing here.
fn settings_bytes(data_dir: &Path) -> [Option<Vec<u8>>; 2] {
    ["settings.db", "settings.db-wal"].map(|file| std::fs::read(data_dir.join(file)).ok())
}

/// A projection falls behind on a raw write, and a read that refreshed it would
/// write. Both reads leave it behind, on a file this process watches. A refresh
/// moving the same token is the control, so the watch can see one.
#[test]
fn neither_read_refreshes_a_projection_that_is_behind() {
    use hylla_model::{ArtifactRef, ChangeSet, Scope, Snapshot, SnapshotWindow};
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    create(dir, "work", "ready");
    ok(dir, SET, assigned_to("work", "b-x", 1));

    let runtime = runtime();
    let mut reader = Session::open(dir, &["serve"]);
    let observer = runtime.block_on(open_work(dir));
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("scope"));
    let ready = || {
        runtime
            .block_on(observer.storage().work_addressed_projection_state(&scope))
            .expect("state")
            .ready
    };
    assert!(ready(), "opening the graph brings it up to date");
    runtime.block_on(async {
        let id = observer
            .id_for(WorkNodeKind::Card, "work")
            .expect("card id");
        let mut row = observer
            .storage()
            .get_node(&scope, &id)
            .await
            .expect("the card's row");
        let next = observer.high_water().await.expect("read").value() / Snapshot::SCALE + 1;
        row.version = SnapshotWindow::open(Snapshot::committed(next).expect("pin"));
        observer
            .storage()
            .apply(ChangeSet {
                scope: scope.clone(),
                nodes: vec![row],
                edges: vec![],
                evict_file_paths: vec![],
            })
            .await
            .expect("a raw write");
    });
    assert!(!ready(), "a raw write leaves it behind");
    let token = runtime
        .block_on(observer.data_version())
        .expect("read")
        .expect("a file reader");

    for _ in 0..3 {
        reader.ok(HOLES, json!({}));
        reader.ok(QUEUE, json!({}));
    }

    assert_eq!(
        runtime
            .block_on(observer.data_version())
            .expect("read")
            .expect("a file reader"),
        token,
        "a read wrote"
    );
    assert!(!ready(), "a read refreshed the projection");
    reader.close();

    // The control: a new serve opening the graph refreshes it, in its own process.
    ok(dir, "hylla_card_get", json!({"card_id": "work"}));
    assert!(ready(), "the control refreshes");
    assert_ne!(
        runtime
            .block_on(observer.data_version())
            .expect("read")
            .expect("a file reader"),
        token,
        "a refresh moves the token"
    );
}

/// Neither read writes to the board or its settings: no receipt, no projection, no
/// new version, no claim, as another process watching the files sees. A real write
/// is the control. Every tool call has an audit row in `audit.db`, so that file is
/// outside this claim.
#[test]
fn the_reads_write_nothing() {
    // A serve's board-channel heartbeat writes settings.db, and every settings
    // write refuses a pending read, so this test keeps the watcher's first tick
    // out of its window.
    let env = env_polling(NO_POLL_MS);
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    create(dir, "work", "ready");
    ok(dir, SET, assigned_to("work", "b-x", 1));
    let pending_ids = |pending: &Value| {
        pending["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|item| item["item_id"].clone())
            .collect::<Vec<_>>()
    };
    let pending = pending_ids(&ok_as(dir, "b-x", "hylla_board_pending", json!({})));
    assert_eq!(pending.len(), 1);

    let runtime = runtime();
    let observer = runtime.block_on(open_work(dir));
    let mut reader = Session::open(dir, &["serve"]);
    let card = reader.ok("hylla_card_get", json!({"card_id": "work"}));
    let token = runtime
        .block_on(observer.data_version())
        .expect("read")
        .expect("a file reader");
    let water = runtime.block_on(observer.high_water()).expect("read");
    let settings = settings_bytes(dir);
    assert!(settings[0].is_some(), "the settings file to watch");

    for _ in 0..3 {
        reader.ok(HOLES, json!({}));
        reader.ok(QUEUE, json!({}));
    }

    assert_eq!(settings_bytes(dir), settings, "a read wrote settings");
    let read = |what: &str| {
        runtime
            .block_on(observer.data_version())
            .unwrap_or_else(|e| panic!("{what}: {e}"))
            .expect("a file reader")
    };
    assert_eq!(read("after the reads"), token);
    assert_eq!(
        runtime.block_on(observer.high_water()).expect("read"),
        water
    );
    let after = reader.ok("hylla_card_get", json!({"card_id": "work"}));
    assert_eq!(after["version"], card["version"]);
    assert_eq!(after["updated_seq"], card["updated_seq"]);
    assert_eq!(after["counts"], card["counts"]);
    reader.close();

    assert_eq!(
        pending_ids(&ok_as(dir, "b-x", "hylla_board_pending", json!({}))),
        pending
    );
    ok(
        dir,
        "hylla_card_comment",
        json!({"card_key": "work", "author": ORCH, "body": "a real write"}),
    );
    assert_ne!(read("after the control"), token, "the token can move");
}

/// Two duties on one card never collapse into one row.
#[test]
fn two_duties_on_one_card_stay_two_rows() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x", "b-y"]);
    create(dir, "work", "backlog");
    let mut build = assigned_to("work", "b-x", 1);
    build["duty"] = json!("build");
    let build = ok(dir, SET, build);
    let mut review = assigned_to("work", "b-y", 2);
    review["duty"] = json!("review");
    let review = ok(dir, SET, review);

    let read = ok(dir, QUEUE, json!({}));
    let rows = read["rows"].as_array().expect("rows");
    assert_eq!(rows.len(), 2, "{read}");
    assert_eq!(rows[0]["card_id"], "work");
    assert_eq!(rows[1]["card_id"], "work");
    assert_eq!(rows[0]["card_version"], rows[1]["card_version"]);
    for (duty, written, assignee, rank) in
        [("build", &build, "b-x", 1), ("review", &review, "b-y", 2)]
    {
        let row = rows
            .iter()
            .find(|row| row["duty"] == json!(duty))
            .unwrap_or_else(|| panic!("no {duty}: {read}"));
        assert_eq!(row["assignment_id"], written["assignment_id"], "{row}");
        assert_eq!(row["version"], written["version"], "{row}");
        assert_eq!(row["assignee"], assignee, "{row}");
        assert_eq!(row["owner"], "orch", "{row}");
        assert_eq!(row["rank"], rank, "{row}");
        assert_eq!(row["state"], "queued", "{row}");
        assert_eq!(row["blocked_by"], json!([]), "{row}");
        assert_eq!(row["blocked_out_of_sight"], 0, "{row}");
        assert_eq!(row["card_on_board"], true, "{row}");
    }
}

/// Two duties on one card are two holes, each naming its own duty and assignment.
#[test]
fn two_duties_on_one_card_stay_two_holes() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    create(dir, "work", "ready");
    let mut written = Vec::new();
    for (duty, rank) in [("build", 1), ("review", 2)] {
        written.push((
            duty,
            ok(
                dir,
                SET,
                json!({"card_key": "work", "author": ORCH, "assignee": "b-x", "rank": rank,
                    "duty": duty, "state": "queued", "scope": "s"}),
            ),
        ));
    }
    let read = holes(dir);
    let unowned: Vec<&Value> = read["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .filter(|row| row["state"] == json!("unowned"))
        .collect();
    assert_eq!(unowned.len(), 2, "{read}");
    for (duty, row) in &written {
        let hole = unowned
            .iter()
            .find(|hole| hole["duty"] == json!(duty))
            .unwrap_or_else(|| panic!("no {duty}: {read}"));
        assert_eq!(hole["assignment_id"], row["assignment_id"], "{hole}");
    }
}

/// Each row says who by current name, however it was stored, and carries what its
/// assignee said: its stop's reason and who stopped it, and who started it.
#[test]
fn a_queue_row_gives_current_names_and_what_its_assignee_said() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-old"]);
    create(dir, "stopped", "ready");
    create(dir, "begun", "ready");
    let on = |card: &str, rank: u32| {
        json!({"card_key": card, "author": ORCH, "owner": "o-old", "assignee": "b-old",
            "rank": rank, "state": "queued", "scope": "s"})
    };
    let first = ok(dir, SET, on("stopped", 1));
    let second = ok(dir, SET, on("begun", 2));
    let mut stop = report(&first, "blocked");
    stop["note"] = json!("needs a look");
    ok_as(dir, "b-old", REPORT, stop);
    // The stop hands its assignee the next work, whose line names a new version.
    let handed = ok(dir, QUEUE, json!({}));
    let handed = queue_row(&handed, "begun");
    assert_ne!(handed["version"], second["version"], "{handed}");
    ok_as(dir, "b-old", REPORT, report(handed, "started"));
    set_aliases(dir, &[("b-old", "b-new"), ("o-old", "o-new")]);

    let read = ok(dir, QUEUE, json!({}));
    let stopped = queue_row(&read, "stopped");
    assert_eq!(stopped["assignee"], "b-new", "{stopped}");
    assert_eq!(stopped["owner"], "o-new", "{stopped}");
    assert_eq!(stopped["held_by"], "b-new", "{stopped}");
    assert_eq!(stopped["note"], "needs a look", "{stopped}");
    assert!(stopped.get("started_by").is_none(), "{stopped}");
    let begun = queue_row(&read, "begun");
    assert_eq!(begun["started_by"], "b-new", "{begun}");
    assert!(begun.get("held_by").is_none(), "{begun}");
    assert!(begun.get("note").is_none(), "{begun}");
}

/// A drain reads one board. A row written meanwhile, which sorts before the cursor
/// or after it, and an edit to a row still to come, wait for a new read, so no page
/// says "the last" over a board it did not read whole.
#[test]
fn a_drain_reads_one_board() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    let mut seeded = Vec::new();
    for (index, key) in ["m-a", "m-b", "m-c"].into_iter().enumerate() {
        create(dir, key, "backlog");
        seeded.push(ok(dir, SET, assigned_to(key, "b-x", index as u32 + 1)));
    }
    let first = ok(dir, QUEUE, json!({"limit": 1}));
    assert_eq!(first["truncated"], true, "{first}");

    for (key, rank) in [("a-early", 10), ("z-late", 11)] {
        create(dir, key, "backlog");
        ok(dir, SET, assigned_to(key, "b-x", rank));
    }
    let mut edit = assigned_to("m-b", "b-x", 99);
    edit["version"] = seeded[1]["version"].clone();
    ok(dir, SET, edit);

    let mut rows: Vec<Value> = first["rows"].as_array().expect("rows").clone();
    let mut cursor = first["next_cursor"].clone();
    loop {
        let page = ok(dir, QUEUE, json!({"limit": 1, "cursor": cursor}));
        assert_eq!(page["snapshot"], first["snapshot"], "{page}");
        rows.extend(page["rows"].as_array().expect("rows").iter().cloned());
        if page["truncated"] == json!(false) {
            break;
        }
        cursor = page["next_cursor"].clone();
    }
    let drained: Vec<&Value> = rows.iter().map(|row| &row["card_id"]).collect();
    assert_eq!(drained, [&json!("m-a"), &json!("m-b"), &json!("m-c")]);
    assert_eq!(rows[1]["rank"], 2, "as the first page's board had it");
    assert_eq!(rows[1]["version"], seeded[1]["version"]);

    let again = ok(dir, QUEUE, json!({}));
    assert_eq!(again["rows"].as_array().expect("rows").len(), 5, "{again}");
    assert_eq!(queue_row(&again, "m-b")["rank"], 99, "{again}");
}

/// A cursor no page gave is refused rather than read as a finished drain. Its form
/// alone decides, so naming a row that does not exist answers as any cursor does
/// and a cursor cannot probe for a hidden one.
#[test]
fn a_cursor_no_page_gave_is_refused_by_its_form_alone() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    for (key, rank) in [("work-1", 1), ("work-2", 2)] {
        create(dir, key, "backlog");
        ok(dir, SET, assigned_to(key, "b-x", rank));
    }
    for bad in [
        "zzzz",
        "12",
        "x:hylla.work@main/assignment/a",
        "1:hylla.work@main/card/a",
        "1:other@main/assignment/a",
        "1:hylla.work@main/assignment/a/b",
        "-1:hylla.work@main/assignment/a",
        "999999999999999:hylla.work@main/assignment/a",
    ] {
        let refused = one(dir, QUEUE, json!({"cursor": bad}));
        assert_eq!(refusal_code(&refused), "cursor-invalid", "{bad}: {refused}");
        assert!(
            !refusal_without(&refused, bad).contains("work-"),
            "{refused}"
        );
    }
    let page = ok(dir, QUEUE, json!({"limit": 1}));
    let given = page["next_cursor"].as_str().expect("a cursor");
    let (pin, _) = given.split_once(':').expect("a pin");
    let absent = format!("{pin}:hylla.work@main/assignment/zzzz-nothing");
    let read = ok(dir, QUEUE, json!({"cursor": absent}));
    assert_eq!(read["rows"], json!([]), "{read}");
    assert_eq!(read["truncated"], false, "{read}");
}

/// The pin fixes the board and never the reader's sight: a column turning private
/// during a drain takes its rows out of the pages still to come.
#[test]
fn a_column_turning_private_during_a_drain_leaves_the_later_pages() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    create(dir, "p-a", "backlog");
    create(dir, "p-b", "ready");
    ok(dir, SET, assigned_to("p-a", "b-x", 1));
    ok(dir, SET, assigned_to("p-b", "b-x", 2));
    let first = ok(dir, QUEUE, json!({"limit": 1}));
    assert_eq!(first["truncated"], true, "{first}");
    set_private(dir, "ready", true);
    let rest = ok(dir, QUEUE, json!({"cursor": first["next_cursor"]}));
    assert!(!rest.to_string().contains("p-b"), "{rest}");
    assert_eq!(rest["truncated"], false, "{rest}");
}

/// Both uncapped reads cross a bounded transport, so both are carried at the size
/// of a real board, whole and drained.
#[test]
fn both_reads_carry_a_board_of_realistic_size_over_stdio() {
    const DUTIES: usize = 300;
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    on_work(dir, async |work| {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
        cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("definition"));
        let limits = hylla_work::WorkLimits::resolve(&cascade).expect("limits");
        let mut queue = hylla_settings::shipped_board_queue().expect("the shipped queue");
        queue.triggers.clear();
        let sight = hylla_work::Sight::new(hylla_work::Reader::Agent, Default::default());
        let names = hylla_settings::BoardNames::default();
        let columns = DeclaredColumns::new(["ready"]).expect("columns");
        let orch = Author::new("orch").expect("author");
        for index in 0..DUTIES {
            let card = work
                .create_card(
                    NewCard {
                        key: format!("bulk-{index:04}"),
                        author: orch.clone(),
                        title: format!("bulk-{index:04}"),
                        column: "ready".to_owned(),
                        body: "body".to_owned(),
                        to: Vec::new(),
                    },
                    &columns,
                )
                .await
                .expect("card");
            work.assignment_set(
                hylla_work::AssignmentSet {
                    card: card.id,
                    duty: Some(format!("duty-{index:04}")),
                    owner: Some("orch".to_owned()),
                    assignee: Some("b-x".to_owned()),
                    rank: Some(u32::try_from(index).expect("small") + 1),
                    state: "queued".to_owned(),
                    blocked_by: Vec::new(),
                    scope: "s".to_owned(),
                    author: orch.clone(),
                },
                None,
                hylla_work::QueueRules {
                    queue: &queue,
                    sight: &sight,
                    names: &names,
                },
                &["b-x".to_owned()],
                &limits,
            )
            .await
            .expect("assignment");
        }
    });

    let mut reader = Session::open(dir, &["serve"]);
    let found = reader.ok(HOLES, json!({}));
    let unknowns = found["unknown_evidence"]
        .as_array()
        .expect("unknown_evidence");
    assert!(unknowns.len() >= DUTIES, "{}", unknowns.len());
    assert!(found.to_string().len() > 64 * 1024, "a real size");

    let whole = reader.ok(QUEUE, json!({}));
    assert_eq!(whole["truncated"], false);
    let rows = whole["rows"].as_array().expect("rows");
    assert_eq!(rows.len(), DUTIES);
    assert!(whole.to_string().len() > 64 * 1024, "a real size");

    let mut drained = 0;
    let mut args = json!({"limit": 97});
    loop {
        let page = reader.ok(QUEUE, args.clone());
        drained += page["rows"].as_array().expect("rows").len();
        if page["truncated"] == json!(false) {
            break;
        }
        args["cursor"] = page["next_cursor"].clone();
    }
    assert_eq!(drained, DUTIES);
    reader.close();
}

/// A card written straight to the work graph, as a board of real size is built.
async fn new_card(work: &WorkGraph, key: &str, column: &str) -> hylla_work::WorkNode {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author: Author::new("writer").expect("author"),
            title: key.to_owned(),
            column: column.to_owned(),
            body: "body".to_owned(),
            to: Vec::new(),
        },
        &DeclaredColumns::new(["backlog", "ready", "running", "done"]).expect("columns"),
    )
    .await
    .expect("card")
}

/// A duty written straight to the work graph, under the shipped queue with no
/// triggers, so building the board hands nothing out.
async fn assign_in(
    work: &WorkGraph,
    card: &hylla_model::NodeId,
    duty: Option<&str>,
    who: &str,
    blocked_by: Vec<hylla_model::NodeId>,
) -> hylla_work::Assignment {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("definition"));
    let limits = hylla_work::WorkLimits::resolve(&cascade).expect("limits");
    let mut queue = hylla_settings::shipped_board_queue().expect("the shipped queue");
    queue.triggers.clear();
    let sight = hylla_work::Sight::new(hylla_work::Reader::Agent, Default::default());
    let names = hylla_settings::BoardNames::default();
    work.assignment_set(
        hylla_work::AssignmentSet {
            card: card.clone(),
            duty: duty.map(str::to_owned),
            owner: Some("orch".to_owned()),
            assignee: Some(who.to_owned()),
            rank: Some(1),
            state: "queued".to_owned(),
            blocked_by,
            scope: "s".to_owned(),
            author: Author::new("orch").expect("author"),
        },
        None,
        hylla_work::QueueRules {
            queue: &queue,
            sight: &sight,
            names: &names,
        },
        &[who.to_owned()],
        &limits,
    )
    .await
    .expect("assignment")
}

/// The card ids `keys` name, as the serve makes them.
fn card_ids(work: &WorkGraph, keys: &[&str]) -> Vec<hylla_model::NodeId> {
    keys.iter()
        .map(|key| work.id_for(WorkNodeKind::Card, key).expect("a card id"))
        .collect()
}

/// The ids a duty's reply names as its blockers, sorted, so the check does not
/// depend on the order the row stores them in.
fn blockers_of(duty: &Value) -> Vec<String> {
    let mut named: Vec<String> = duty["blocked_by"]
        .as_array()
        .unwrap_or_else(|| panic!("blocked_by: {duty}"))
        .iter()
        .map(|id| id.as_str().expect("an id").to_owned())
        .collect();
    named.sort();
    named
}

/// The read of named cards' duties, at the size of a real board, over the real
/// transport: each card in the order named, its duties and blockers as written, a
/// later page after an unrelated write read at the first page's pin, and each page
/// reading what its named cards hold, never what the board holds.
///
/// The serve's read counter lives in its own process and no reply or log line
/// carries it, and wall time would measure the machine. So each page is read again,
/// at the same pin, by the same work-graph call the serve makes, on the same file,
/// and counted there. A whole head read is the control: it must cost the board.
#[allow(clippy::too_many_lines)]
#[test]
fn assignments_on_a_realistic_board_read_only_the_named_cards_over_stdio() {
    const CARDS: usize = 1_500;
    /// One bulk card in this many carries a duty, so a page that read every duty on
    /// the board could not pass the bound.
    const DUTY_EVERY: usize = 5;
    const PER_PAGE: u64 = 2;
    const COLUMNS: [&str; 4] = ["backlog", "ready", "running", "done"];
    let named = ["named-a", "named-blocked", "named-none", "named-two"];
    let env = env();
    let dir = env.data_dir.as_path();

    let (a, gate_duty, blocker_card, blocked, two) = on_work(dir, async |work| {
        let reader = Author::new("orch").expect("author");
        for index in 0..CARDS {
            let card = new_card(
                &work,
                &format!("bulk-{index:04}"),
                COLUMNS[index % COLUMNS.len()],
            )
            .await;
            let said = work
                .create(
                    hylla_work::NewWorkNode {
                        kind: WorkNodeKind::Comment,
                        key: format!("said-{index:04}"),
                        author: Author::new("writer").expect("author"),
                        body: "a comment of ordinary length".to_owned(),
                        to: Vec::new(),
                    },
                    &[(hylla_work::WorkEdgeKind::On, card.id.clone())],
                )
                .await
                .expect("comment");
            work.record_receipt(&said.id, &reader, hylla_work::ReceiptStage::Delivered)
                .await
                .expect("receipt");
            if index % DUTY_EVERY == 0 {
                let duty = format!("d-{index:04}");
                assign_in(&work, &card.id, Some(&duty), "b-z", Vec::new()).await;
            }
        }
        let named_a = new_card(&work, "named-a", "ready").await;
        let gate = new_card(&work, "gate", "running").await;
        let blocker_card = new_card(&work, "blocker-card", "backlog").await;
        let named_blocked = new_card(&work, "named-blocked", "ready").await;
        new_card(&work, "named-none", "ready").await;
        let named_two = new_card(&work, "named-two", "ready").await;
        let a = assign_in(&work, &named_a.id, None, "b-x", Vec::new()).await;
        let gate_duty = assign_in(&work, &gate.id, Some("build"), "b-g", Vec::new()).await;
        let blocked = assign_in(
            &work,
            &named_blocked.id,
            Some("review"),
            "b-y",
            vec![gate_duty.id.clone(), blocker_card.id.clone()],
        )
        .await;
        let first = assign_in(&work, &named_two.id, Some("first"), "b-x", Vec::new()).await;
        let second = assign_in(&work, &named_two.id, Some("second"), "b-y", Vec::new()).await;
        (a, gate_duty, blocker_card, blocked, [first, second])
    });
    let sight = || hylla_work::Sight::new(hylla_work::Reader::Agent, Default::default());
    // Per page: the named cards, their rows and their blockers' cards, then the
    // queue's declaration, as the in-process cost tests bound it.
    let bound = 2 * (4 * PER_PAGE + 32);
    let elsewhere = (CARDS / DUTY_EVERY) as u64;
    assert!(
        elsewhere > bound && (2 * CARDS) as u64 > bound,
        "a bound a read of every duty or the whole board would pass says nothing"
    );

    let mut reader = Session::as_agent(dir, "b-reader");
    let first = reader.ok(ASSIGNMENTS, json!({"card_keys": named, "limit": PER_PAGE}));
    assert_eq!(first["coverage"], "bounded_by_sight", "{first}");
    assert_eq!(first["truncated"], true, "{first}");
    let cursor = first["next_cursor"].as_str().expect("a cursor").to_owned();
    let pin: i64 = cursor
        .split(':')
        .next()
        .and_then(|pin| pin.parse().ok())
        .unwrap_or_else(|| panic!("a pin: {cursor}"));
    let order: Vec<&Value> = first["cards"]
        .as_array()
        .expect("cards")
        .iter()
        .map(|card| &card["card_id"])
        .collect();
    assert_eq!(
        order,
        [&json!("named-a"), &json!("named-blocked")],
        "{first}"
    );
    let cards = first["cards"].as_array().expect("cards");
    assert_eq!(cards[0]["status"], "assigned", "{first}");
    let duty = &cards[0]["duties"][0];
    assert_eq!(cards[0]["duties"].as_array().expect("duties").len(), 1);
    assert_eq!(duty["assignment_id"], json!(a.id.to_string()), "{duty}");
    assert_eq!(duty["version"], json!(a.version.to_string()), "{duty}");
    assert_eq!(duty["assignee"], json!({"value": "b-x"}), "{duty}");
    assert_eq!(duty["owner"], json!({"value": "orch"}), "{duty}");
    assert_eq!(duty["duty"], json!({"value": null}), "{duty}");
    assert_eq!(duty["blocked_by"], json!([]), "{duty}");
    assert_eq!(duty["blocked_out_of_sight"], 0, "{duty}");
    assert_eq!(cards[1]["status"], "assigned", "{first}");
    let duty = &cards[1]["duties"][0];
    assert_eq!(
        duty["assignment_id"],
        json!(blocked.id.to_string()),
        "{duty}"
    );
    assert_eq!(duty["duty"], json!({"value": "review"}), "{duty}");
    assert_eq!(duty["assignee"], json!({"value": "b-y"}), "{duty}");
    let mut expected = vec![gate_duty.id.to_string(), blocker_card.id.to_string()];
    expected.sort();
    assert_eq!(
        blockers_of(duty),
        expected,
        "a duty on a card not named, and a public card, both named: {duty}"
    );
    assert_eq!(duty["blocked_out_of_sight"], 0, "{duty}");

    let (first_cost, whole) = on_work(dir, async |work| {
        let rows = || work.reader_payload_row_count().expect("the file's counter");
        let page = card_ids(&work, &named[..2]);
        let before = rows();
        let read = work
            .card_assignments(&sight(), &page, None)
            .await
            .expect("page 1");
        let cost = rows() - before;
        assert_eq!(read.snapshot.value(), pin, "the pin the serve read at");
        assert_eq!(read.cards.len(), 2);
        let before = rows();
        work.head().await.expect("the control");
        (cost, rows() - before)
    });
    eprintln!("{ASSIGNMENTS} stdio board cards={CARDS} page=1 payload_rows={first_cost}");
    assert!(
        whole >= (2 * CARDS) as u64,
        "the counter sees a head: {whole}"
    );
    assert!(
        first_cost <= bound,
        "page 1 read {first_cost} rows, bound {bound}"
    );

    // An unrelated write, from another process, between the pages.
    ok(
        dir,
        "hylla_card_comment",
        json!({"card_key": "bulk-0003", "author": ORCH, "body": "an unrelated write"}),
    );

    let second = reader.ok(
        ASSIGNMENTS,
        json!({"card_keys": named, "limit": PER_PAGE, "cursor": cursor}),
    );
    assert_eq!(second["snapshot"], first["snapshot"], "one pin: {second}");
    assert_eq!(second["truncated"], false, "{second}");
    assert!(second.get("next_cursor").is_none(), "{second}");
    let cards = second["cards"].as_array().expect("cards");
    let order: Vec<&Value> = cards.iter().map(|card| &card["card_id"]).collect();
    assert_eq!(
        order,
        [&json!("named-none"), &json!("named-two")],
        "{second}"
    );
    assert_eq!(cards[0]["status"], "no_assignment", "{second}");
    assert_eq!(cards[0]["duties"], json!([]), "{second}");
    assert_eq!(cards[1]["status"], "assigned", "{second}");
    let duties = cards[1]["duties"].as_array().expect("duties");
    assert_eq!(duties.len(), 2, "two duties on one card stay two: {second}");
    let mut written: Vec<&hylla_work::Assignment> = two.iter().collect();
    written.sort_by(|left, right| left.id.cmp(&right.id));
    for (duty, row) in duties.iter().zip(written) {
        assert_eq!(
            duty["assignment_id"],
            json!(row.id.to_string()),
            "in id order: {duty}"
        );
        assert_eq!(duty["version"], json!(row.version.to_string()), "{duty}");
        assert_eq!(duty["blocked_by"], json!([]), "{duty}");
        assert_eq!(duty["blocked_out_of_sight"], 0, "{duty}");
    }
    let duty_names: Vec<&Value> = duties.iter().map(|duty| &duty["duty"]).collect();
    assert!(duty_names.contains(&&json!({"value": "first"})), "{second}");
    assert!(
        duty_names.contains(&&json!({"value": "second"})),
        "{second}"
    );

    let second_cost = on_work(dir, async |work| {
        let rows = || work.reader_payload_row_count().expect("the file's counter");
        let page = card_ids(&work, &named[2..]);
        assert!(
            work.high_water().await.expect("latest").value() > pin,
            "control: the write landed after the pin"
        );
        let before = rows();
        let read = work
            .card_assignments(&sight(), &page, Some(hylla_model::Snapshot::new(pin)))
            .await
            .expect("page 2");
        let cost = rows() - before;
        assert_eq!(read.snapshot.value(), pin);
        assert_eq!(read.cards.len(), 2);
        cost
    });
    eprintln!("{ASSIGNMENTS} stdio board cards={CARDS} page=2 payload_rows={second_cost}");
    assert!(
        second_cost <= bound,
        "page 2 read {second_cost} rows after a write, with {elsewhere} duties elsewhere"
    );

    let fresh = reader.ok(ASSIGNMENTS, json!({"card_keys": named}));
    assert_ne!(fresh["snapshot"], first["snapshot"], "control: {fresh}");
    reader.close();
}

/// The row pins the card's exact version: a change to the card's text moves the
/// pin and leaves the assignment's own version alone, so a reader can tell a card
/// changed under its duty.
#[test]
fn a_card_version_pin_moves_when_its_body_changes() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    create(dir, "work", "backlog");
    ok(dir, SET, assigned_to("work", "b-x", 1));

    let before = ok(dir, QUEUE, json!({}));
    let card = ok(dir, "hylla_card_get", json!({"card_id": "work"}));
    assert_eq!(queue_row(&before, "work")["card_version"], card["version"]);

    ok(
        dir,
        "hylla_card_edit",
        json!({"card_key": "work", "author": ORCH, "body": "changed text"}),
    );
    let after = ok(dir, QUEUE, json!({}));
    let row = queue_row(&after, "work");
    assert_ne!(row["card_version"], card["version"], "{after}");
    assert_eq!(
        row["card_version"],
        ok(dir, "hylla_card_get", json!({"card_id": "work"}))["version"]
    );
    assert_eq!(
        row["version"],
        queue_row(&before, "work")["version"],
        "{after}"
    );
}

/// A cursor drains every row once, each cut is reported, and the last page says
/// it is the last. No limit means no cut. A zero limit asks for nothing and is
/// refused. A gone card's row is marked as a closed join, never assumed live.
#[test]
fn a_cursor_drains_every_row_and_a_cut_is_reported() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    for index in 0..5 {
        let key = format!("work-{index}");
        create(dir, &key, "backlog");
        ok(dir, SET, assigned_to(&key, "b-x", index + 1));
    }
    let doomed = ok(dir, "hylla_card_get", json!({"card_id": "work-4"}));
    delete_card(dir, "work-4");

    let whole = ok(dir, QUEUE, json!({}));
    assert_eq!(whole["truncated"], false, "{whole}");
    assert!(whole.get("next_cursor").is_none(), "{whole}");
    assert_eq!(whole["coverage"], "bounded_by_sight", "{whole}");
    let all: Vec<Value> = whole["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["assignment_id"].clone())
        .collect();
    assert_eq!(all.len(), 5, "{whole}");
    let closed = queue_row(&whole, "work-4");
    assert_eq!(closed["card_on_board"], false, "{closed}");
    assert_eq!(closed["card_version"], doomed["version"], "{closed}");

    let mut seen = Vec::new();
    let mut cursor: Option<Value> = None;
    let mut pages = 0;
    loop {
        let mut args = json!({"limit": 2});
        if let Some(cursor) = &cursor {
            args["cursor"] = cursor.clone();
        }
        let page = ok(dir, QUEUE, args);
        pages += 1;
        let rows = page["rows"].as_array().expect("rows");
        assert!(rows.len() <= 2, "{page}");
        seen.extend(rows.iter().map(|row| row["assignment_id"].clone()));
        if page["truncated"] == json!(false) {
            assert!(page.get("next_cursor").is_none(), "{page}");
            break;
        }
        assert_eq!(rows.len(), 2, "{page}");
        cursor = Some(page["next_cursor"].clone());
        assert!(pages < 10, "the cursor does not advance: {page}");
    }
    assert_eq!(pages, 3);
    assert_eq!(seen, all, "each row once, in id order");

    let zero = one(dir, QUEUE, json!({"limit": 0}));
    assert_eq!(refusal_code(&zero), "limit-invalid", "{zero}");
}

/// A card turning private leaves no row and no count, and no field appears to
/// speak of it, so even a full read cannot be read as conservation. `snapshot` is
/// the one thing that moves with hidden work: it is the board's write number and
/// says only that something was written.
#[test]
fn a_card_turning_private_gives_no_row_and_no_count() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    create(dir, "secret", "ready");
    create(dir, "public", "running");
    ok(dir, SET, assigned_to("secret", "b-x", 1));
    ok(dir, SET, assigned_to("public", "b-x", 2));

    let before = ok(dir, QUEUE, json!({}));
    assert_eq!(
        before["rows"].as_array().expect("rows").len(),
        2,
        "{before}"
    );
    let fields: Vec<&String> = before.as_object().expect("object").keys().collect();

    set_private(dir, "ready", true);
    let after = ok(dir, QUEUE, json!({}));
    assert_eq!(after["rows"].as_array().expect("rows").len(), 1, "{after}");
    assert!(!after.to_string().contains("secret"), "{after}");
    assert_eq!(
        after
            .as_object()
            .expect("object")
            .keys()
            .collect::<Vec<_>>(),
        fields,
        "no field appears to speak of the hidden row"
    );
    assert_eq!(after["coverage"], before["coverage"], "{after}");
    assert_eq!(after["truncated"], false, "{after}");

    set_private(dir, "ready", false);
    let back = ok(dir, QUEUE, json!({}));
    assert_eq!(back["rows"], before["rows"]);
}

/// A blocker gone private is counted and never named, its card's key included in
/// an assignment blocker's id.
#[test]
fn a_private_blocker_is_never_named_in_the_queue() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x", "b-other"]);
    create(dir, "secret-plan", "backlog");
    create(dir, "work", "ready");
    let duty = ok(dir, SET, assigned_to("secret-plan", "b-other", 1));
    let mut blocked = assigned_to("work", "b-x", 1);
    blocked["blocked_by"] = json!(["secret-plan", duty["assignment_id"]]);
    ok(dir, SET, blocked);

    let seen = ok(dir, QUEUE, json!({}));
    let row = queue_row(&seen, "work");
    assert_eq!(
        row["blocked_by"].as_array().expect("named").len(),
        2,
        "{row}"
    );
    assert_eq!(row["blocked_out_of_sight"], 0, "{row}");

    set_private(dir, "backlog", true);
    let hidden = ok(dir, QUEUE, json!({}));
    let row = queue_row(&hidden, "work");
    assert_eq!(row["blocked_by"], json!([]), "{row}");
    assert_eq!(row["blocked_out_of_sight"], 2, "{row}");
    assert!(!hidden.to_string().contains("secret-plan"), "{hidden}");
}

/// Only orch lifts or takes over its hold, whatever a session names itself, and a
/// session writes no stop through this tool. Orch lifting is the control.
#[test]
fn only_orch_lifts_or_takes_over_a_hold() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    create(dir, "held-work", "ready");
    let mut hold = assigned_to("held-work", "b-x", 1);
    hold["state"] = json!("blocked");
    let held = ok(dir, SET, hold);
    assert_eq!(held["held_by"], "orch", "{held}");

    let over = |author: &str, state: &str| {
        let mut args = assigned_to("held-work", "b-x", 1);
        args["author"] = json!(author);
        args["state"] = json!(state);
        args["version"] = held["version"].clone();
        args
    };
    for state in ["queued", "started", "blocked", "done"] {
        for (who, as_whom, code) in [
            ("b-x", "b-x", "assignment-invalid"),
            ("b-x", "orch", "holder-not-bound"),
            ("b-x", ORCH, "holder-not-bound"),
        ] {
            let refused = as_agent(dir, who, SET, over(as_whom, state));
            assert_eq!(
                refusal_code(&refused),
                code,
                "{who} as {as_whom} to {state}: {refused}"
            );
        }
        let refused = one_on(dir, &["serve"], SET, over("b-x", state));
        assert_eq!(refusal_code(&refused), "assignment-invalid", "{refused}");
    }
    let read = ok(dir, QUEUE, json!({}));
    let row = queue_row(&read, "held-work");
    assert_eq!(row["version"], held["version"], "{row}");
    assert_eq!(row["held_by"], "orch", "{row}");

    create(dir, "another", "ready");
    let mut stop = assigned_to("another", "b-x", 2);
    stop["author"] = json!("b-x");
    stop["state"] = json!("blocked");
    let refused = one_on(dir, &["serve"], SET, stop);
    assert_eq!(refusal_code(&refused), "assignment-invalid", "{refused}");

    let lifted = ok_as(dir, "orch", SET, over(ORCH, "queued"));
    assert_eq!(lifted["state"], "queued", "{lifted}");
    assert!(lifted.get("held_by").is_none(), "{lifted}");

    // A bound serve speaks for its own session and no other, on a row with no hold.
    // A plain serve carries no name to check, which is the control.
    let mut named = assigned_to("another", "b-x", 2);
    named["author"] = json!("b-y");
    let refused = as_agent(dir, "b-x", SET, named.clone());
    assert_eq!(refusal_code(&refused), "assignment-invalid", "{refused}");
    assert!(refused.to_string().contains("speaks for"), "{refused}");
    ok_plain(dir, SET, named);
}

/// Writing as the holder takes a serve bound as it, holding its lock. The name in
/// the arguments proves nothing, a live holder elsewhere lends nothing, and its name
/// cannot be claimed beside it, by itself or by an older name. Writing as either
/// name, and a serve started under either, is the control.
#[test]
fn only_a_serve_bound_as_the_holder_writes_as_it() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    create(dir, "held-work", "ready");
    let mut hold = assigned_to("held-work", "b-x", 1);
    hold["state"] = json!("blocked");
    let held = ok(dir, SET, hold);
    let write = |author: &str, state: &str, version: &Value| {
        let mut args = assigned_to("held-work", "b-x", 1);
        args["author"] = json!(author);
        args["state"] = json!(state);
        args["version"] = version.clone();
        args
    };
    let assert_refused = |refused: &Value, what: &str| {
        assert_eq!(
            refusal_code(refused),
            "holder-not-bound",
            "{what}: {refused}"
        );
        let read = ok(dir, QUEUE, json!({}));
        let row = queue_row(&read, "held-work");
        assert_eq!(row["version"], held["version"], "{what}: {row}");
    };
    let lift = write("orch", "queued", &held["version"]);
    for (serve, author, what) in [
        (&["serve"][..], "orch", "a plain serve as the holder"),
        (&["serve"][..], ORCH, "a plain serve as its older name"),
        (
            &["serve", "--board-channel", "b-x"][..],
            "orch",
            "another's serve as the holder",
        ),
    ] {
        let mut args = lift.clone();
        args["author"] = json!(author);
        assert_refused(&one_on(dir, serve, SET, args), what);
    }

    let mut live = Session::as_agent(dir, HOLDER);
    assert_refused(
        &one_on(dir, &["serve"], SET, lift.clone()),
        "a plain serve beside a live holder",
    );
    for name in [HOLDER, ORCH] {
        let second = settings_rows::hylla(dir)
            .args(["serve", "--board-channel", name])
            .stdin(Stdio::null())
            .output()
            .expect("run hylla serve");
        let stderr = String::from_utf8_lossy(&second.stderr);
        assert!(!second.status.success(), "{name}: {stderr}");
        assert!(
            stderr.contains(&format!("--board-channel {HOLDER} is already connected")),
            "{name}: {stderr}"
        );
    }

    let lifted = live.ok(SET, lift);
    assert_eq!(lifted["state"], "queued", "{lifted}");
    let again = live.ok(SET, write(ORCH, "blocked", &lifted["version"]));
    assert_eq!(again["held_by"], HOLDER, "{again}");
    let lifted = live.ok(SET, write(ORCH, "queued", &again["version"]));
    assert_eq!(lifted["state"], "queued", "{lifted}");
    let again = live.ok(SET, write("orch", "blocked", &lifted["version"]));
    live.close();

    let mut older_name = Session::as_agent(dir, ORCH);
    let lifted = older_name.ok(SET, write("orch", "queued", &again["version"]));
    assert_eq!(lifted["state"], "queued", "{lifted}");
    older_name.close();
}

/// A serve keeps the name it took at its start. An alias making that name mean the
/// holder gives it no lock on the holder, so it stays refused under any name for it.
#[test]
fn a_serve_whose_name_became_an_alias_of_the_holder_holds_nothing() {
    let env = env_polling(NO_POLL_MS);
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    create(dir, "held-work", "ready");
    let mut hold = assigned_to("held-work", "b-x", 1);
    hold["state"] = json!("blocked");
    let held = ok(dir, SET, hold);
    let mut running = Session::as_agent(dir, "b-y");
    set_aliases(dir, &[("b-y", HOLDER)]);
    for author in ["b-y", HOLDER, ORCH] {
        let mut lift = assigned_to("held-work", "b-x", 1);
        lift["author"] = json!(author);
        lift["version"] = held["version"].clone();
        let refused = running.call(SET, lift);
        assert_eq!(
            refusal_code(&refused),
            "holder-not-bound",
            "{author}: {refused}"
        );
    }
    let read = ok(dir, QUEUE, json!({}));
    let row = queue_row(&read, "held-work");
    assert_eq!(row["version"], held["version"], "{row}");
    running.close();
}

/// A running serve whose name became an alias ends loudly when it next marks that
/// name, which its first poll does, and tells its session to reconnect.
///
/// The alias must land before that first poll, or the serve runs on until its next
/// mark. Only time since before the serve started proves it did, so a try too slow
/// to prove it under load goes again on a longer poll. A rung stays under the
/// response ceiling of 30 s.
#[test]
fn a_running_serve_whose_name_became_an_alias_ends_loudly() {
    for poll_ms in [1_000, 4_000, 16_000] {
        let env = env_polling(poll_ms);
        let dir = env.data_dir.as_path();
        let began = Instant::now();
        let mut running = Session::as_agent(dir, "b-y");
        set_aliases(dir, &[("b-y", HOLDER)]);
        if began.elapsed() >= Duration::from_millis(poll_ms) {
            drop(running.stdin.take());
            running.child.wait().expect("wait for hylla serve");
            continue;
        }
        let said = format!("\"b-y\" is an alias of \"{HOLDER}\"; bind \"{HOLDER}\" instead");
        running.io.wait_for_stderr(&mut running.child, &said);
        let status = running.child.wait().expect("wait for hylla serve");
        let stderr = running.io.stderr_so_far();
        assert!(!status.success(), "a failed serve exited clean\n{stderr}");
        assert!(
            stderr.contains("board channel could not read settings.db"),
            "{stderr}"
        );
        assert!(
            stderr.contains("the serve ends so the session can reconnect (/mcp)"),
            "{stderr}"
        );
        return;
    }
    panic!("no try set the alias before its serve's first poll");
}

/// Its report is refused the same way, or it could clear the holder's stop on its
/// own row, which the set route refuses. The holder's own serve reports, the control.
#[test]
fn a_report_as_the_holder_takes_the_holders_lock_too() {
    let env = env_polling(NO_POLL_MS);
    let dir = env.data_dir.as_path();
    bind(dir, &["b-y", HOLDER]);
    create(dir, "theirs", "ready");
    create(dir, "own-work", "ready");
    let mut hold = assigned_to("theirs", "b-y", 1);
    hold["state"] = json!("blocked");
    let held = ok(dir, SET, hold);
    let mut running = Session::as_agent(dir, "b-y");
    set_aliases(dir, &[("b-y", HOLDER)]);
    let refused = running.call(REPORT, report(&held, "started"));
    assert_eq!(refusal_code(&refused), "holder-not-bound", "{refused}");
    let read = ok(dir, QUEUE, json!({}));
    let row = queue_row(&read, "theirs");
    assert_eq!(row["version"], held["version"], "{row}");
    running.close();

    set_aliases(dir, &[]);
    let own = ok(dir, SET, assigned_to("own-work", HOLDER, 2));
    let started = ok_as(dir, HOLDER, REPORT, report(&own, "started"));
    assert_eq!(started["state"], "started", "{started}");
}

/// A stored holder under an older name means the session it reaches. A plain serve
/// writing as that session is refused and its own serve writes, so the guard reads
/// the name it means and never the stored text.
#[test]
fn the_holder_is_the_session_its_stored_name_means() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    let mut stored = hylla_settings::shipped_board_queue().expect("the seed");
    stored.holds_by = ORCH.to_owned();
    on_settings(dir, async |db| {
        db.setting_set(
            hylla_settings::BOARD_QUEUE_KEY,
            &serde_json::to_value(&stored).expect("json"),
        )
        .await
        .expect("write the row");
    });
    create(dir, "held-work", "ready");
    let mut hold = assigned_to("held-work", "b-x", 1);
    hold["author"] = json!(HOLDER);
    hold["state"] = json!("blocked");
    let held = ok(dir, SET, hold);
    let mut lift = assigned_to("held-work", "b-x", 1);
    lift["author"] = json!(HOLDER);
    lift["version"] = held["version"].clone();
    let refused = one_on(dir, &["serve"], SET, lift.clone());
    assert_eq!(refusal_code(&refused), "holder-not-bound", "{refused}");
    let lifted = ok_as(dir, HOLDER, SET, lift);
    assert_eq!(lifted["state"], "queued", "{lifted}");
}

/// Longer than the short interval these tests declare, so a look had time to happen
/// more than once and any line it would send has landed.
const LOOKS_PASS: Duration = Duration::from_secs(3);

/// Every trigger but `assigned`, so a row written here gets no offer, whatever left
/// a row that way on a live board.
const ALL_BUT_ASSIGNED: [&str; 4] = ["available", "finished", "released", "owed_check"];

/// A queue that leaves a written row unoffered, and whose serves look every second.
fn looks_every_second(data_dir: &Path) {
    set_queue(data_dir, |queue| {
        queue["owed_check_seconds"] = json!(1);
        queue["triggers"] = json!(ALL_BUT_ASSIGNED);
    });
}

/// A row with no offer, written after a live session's look at start, reaches that
/// session as one line within the declared interval, saying what happened. Later
/// looks send nothing more.
#[test]
fn a_look_tells_a_live_session_of_a_row_with_no_offer_once() {
    let env = env();
    let dir = env.data_dir.as_path();
    looks_every_second(dir);
    create(dir, "work", "ready");
    let mut session = Session::as_agent(dir, "b-x");
    let given = ok(dir, SET, assigned_to("work", "b-x", 1));
    assert!(given.get("handed_over").is_none(), "{given}");

    let event = session.next_event();
    assert_eq!(event["meta"]["card_id"], "work", "{event}");
    let content = event["content"].as_str().expect("content");
    assert!(content.contains("Next work for b-x"), "{content}");
    let item = event["meta"]["item_id"].as_str().expect("item").to_owned();
    session.await_delivered(&item);
    session.ack("work", &item);

    let read = session.ok(NEXT, json!({}));
    let told = &read["assignment"]["handed_over"];
    assert_eq!(told["cause"], "owed_check", "{read}");
    assert_eq!(told["by"], "b-x", "{read}");
    assert_eq!(told["line"], json!(item), "{read}");

    std::thread::sleep(LOOKS_PASS);
    assert_eq!(queue_lines(dir, "work").len(), 1, "no second line");
    assert!(session.close().is_empty());
}

/// A row with no offer waiting while no session ran reaches the next one at its
/// channel's start, long before the shipped interval. A restart offers that same line
/// again rather than writing another.
#[test]
fn a_look_at_channel_start_tells_a_restarted_session_once() {
    let env = env();
    let dir = env.data_dir.as_path();
    set_queue(dir, |queue| queue["triggers"] = json!(ALL_BUT_ASSIGNED));
    bind(dir, &["b-x"]);
    create(dir, "work", "ready");
    ok(dir, SET, assigned_to("work", "b-x", 1));
    assert!(queue_lines(dir, "work").is_empty(), "control: no line yet");

    let mut session = Session::as_agent(dir, "b-x");
    let event = session.next_event();
    let content = event["content"].as_str().expect("content");
    assert!(content.contains("Next work for b-x"), "{content}");
    let item = event["meta"]["item_id"].as_str().expect("item").to_owned();
    session.await_delivered(&item);
    session.close();
    assert_eq!(queue_lines(dir, "work").len(), 1);

    let mut again = Session::as_agent(dir, "b-x");
    let event = again.next_event();
    assert_eq!(event["meta"]["item_id"], json!(item), "{event}");
    let content = event["content"].as_str().expect("content");
    assert!(content.contains(SENT_AGAIN), "{content}");
    again.ack("work", &item);
    assert_eq!(queue_lines(dir, "work").len(), 1, "no second line");
    assert!(again.close().is_empty());
}

/// A serve's first tick waits a whole poll interval, longer here than this test lives,
/// so only the look before the loop can write this line.
#[test]
fn the_look_before_the_loop_is_what_tells_at_channel_start() {
    let env = env_polling(NO_POLL_MS);
    let dir = env.data_dir.as_path();
    set_queue(dir, |queue| queue["triggers"] = json!(ALL_BUT_ASSIGNED));
    bind(dir, &["b-x"]);
    create(dir, "work", "ready");
    ok(dir, SET, assigned_to("work", "b-x", 1));
    assert!(queue_lines(dir, "work").is_empty(), "control: no line yet");

    let session = Session::as_agent(dir, "b-x");
    let started = Instant::now();
    while queue_lines(dir, "work").is_empty() {
        assert!(
            started.elapsed() < response_ceiling(),
            "no line at channel start"
        );
        std::thread::sleep(Duration::from_millis(POLL_MS));
    }
    assert_eq!(queue_lines(dir, "work").len(), 1);
    session.close();
}

/// A private column, a card deleted from it, the column removed: nothing left proves
/// the column was public, so neither read shows the row's key, duty, assignee or note.
/// A row deleted from a column declared now and public still shows, the control.
///
/// The queue's holder is told of the hidden row by a handle alone, and closes it by
/// that. A guessed key and every wrong handle get a reply that tells them apart from
/// nothing. The close releases the row waiting on it, whose assignee hears by the
/// declared trigger.
#[allow(clippy::too_many_lines)]
#[test]
fn a_row_deleted_from_a_removed_private_column_is_hidden_and_closable() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-vaulted", "b-x", "b-waiter"]);
    let board_column = |args: &[&str]| {
        let output = settings_rows::hylla(dir)
            .args(["board", "column"])
            .args(args)
            .output()
            .expect("hylla board column");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    board_column(&["add", "vault"]);
    create(dir, "vault-key", "vault");
    create(dir, "public-key", "backlog");
    let public = ok(dir, SET, assigned_to("public-key", "b-x", 2));
    let mut duty = assigned_to("vault-key", "b-vaulted", 1);
    duty["duty"] = json!("vault-duty");
    let given = ok(dir, SET, duty.clone());
    let stopped = ok_as(
        dir,
        "b-vaulted",
        REPORT,
        json!({"assignment_id": given["assignment_id"], "version": given["version"],
            "state": "blocked", "note": "vault-note"}),
    );
    create(dir, "waits-key", "ready");
    let mut waits = assigned_to("waits-key", "b-waiter", 1);
    waits["blocked_by"] = json!([given["assignment_id"]]);
    let waiting = ok(dir, SET, waits);
    assert!(waiting.get("handed_over").is_none(), "{waiting}");
    delete_card(dir, "public-key");

    set_private(dir, "vault", true);
    on_work(dir, async |work| {
        let id = work.id_for(WorkNodeKind::Card, "vault-key").expect("an id");
        let card = work.node(&id).await.expect("the card");
        work.delete_card(&card).await.expect("deleted");
    });
    board_column(&["remove", "vault"]);

    for read in [ok(dir, QUEUE, json!({})), holes(dir)] {
        assert_eq!(
            queue_row(&read, "public-key")["card_id"],
            "public-key",
            "the control: {read}"
        );
        let shown = read.to_string();
        for hidden in ["vault-key", "vault-duty", "b-vaulted", "vault-note"] {
            assert!(!shown.contains(hidden), "{hidden}: {shown}");
        }
    }

    let plain = holes(dir);
    assert_eq!(plain["hidden_rows"], json!([]), "{plain}");
    let told = ok_as(dir, HOLDER, HOLES, json!({}));
    let shown = told.to_string();
    for hidden in ["vault-key", "vault-duty", "b-vaulted", "vault-note"] {
        assert!(!shown.contains(hidden), "{hidden}: {shown}");
    }
    let hidden_rows = told["hidden_rows"].as_array().expect("hidden_rows");
    assert_eq!(hidden_rows.len(), 1, "{told}");
    let entry = hidden_rows[0].as_object().expect("an entry");
    let mut fields: Vec<&str> = entry.keys().map(String::as_str).collect();
    fields.sort_unstable();
    assert_eq!(fields, ["close_handle", "kind", "observed_at"], "{entry:?}");
    assert_eq!(entry["kind"], "card_gone_out_of_sight", "{entry:?}");
    let handle = entry["close_handle"].as_str().expect("handle").to_owned();
    assert_eq!(handle, stopped["version"].as_str().expect("version"));

    // Its own assignee reads nothing of it, and its word on it is a word on nothing.
    for read in [
        ok_as(dir, "b-vaulted", NEXT, json!({})),
        ok_as(dir, "b-vaulted", AVAILABLE, json!({})),
    ] {
        assert_eq!(read["status"], "waiting", "{read}");
        let shown = read.to_string();
        for hidden in ["vault-key", "vault-duty", "vault-note"] {
            assert!(!shown.contains(hidden), "{hidden}: {shown}");
        }
    }
    let mut no_such_row = report(&stopped, "started");
    no_such_row["assignment_id"] = json!("hylla.work@main/assignment/no-such-row");
    let refused = as_agent(dir, "b-vaulted", REPORT, report(&stopped, "started"));
    assert_eq!(refusal_code(&refused), "assignment-invalid", "{refused}");
    assert_eq!(
        refused["error"],
        as_agent(dir, "b-vaulted", REPORT, no_such_row)["error"],
        "the same as a row that does not exist"
    );
    let held_up = ok_as(dir, "b-waiter", NEXT, json!({}));
    assert_eq!(held_up["status"], "waiting", "{held_up}");
    assert_eq!(
        held_up["waiting"][0]["blocked_out_of_sight"], 1,
        "{held_up}"
    );

    // A key on this row reads as a key naming nothing, whatever else the write says.
    duty["state"] = json!("done");
    let mut guessed_at_its_version = duty.clone();
    guessed_at_its_version["version"] = stopped["version"].clone();
    let mut never_was = duty.clone();
    never_was["card_key"] = json!("never-was");
    let nothing = refusal_without(&one(dir, SET, never_was), "never-was");
    for guess in [duty, guessed_at_its_version] {
        let refused = one(dir, SET, guess);
        assert_eq!(refusal_code(&refused), "card-not-found", "{refused}");
        assert_eq!(refusal_without(&refused, "vault-key"), nothing);
    }

    // A handle reads as a handle naming nothing, whatever it does name.
    let close = |handle: &str| json!({"close_handle": handle, "author": ORCH, "state": "done"});
    let unknown = one(dir, SET, close(uuid_like()));
    assert_eq!(refusal_code(&unknown), "assignment-invalid", "{unknown}");
    for wrong in [
        "not-a-handle",
        public["version"].as_str().expect("a row deleted in sight"),
        waiting["version"].as_str().expect("a row in sight"),
    ] {
        let refused = one(dir, SET, close(wrong));
        assert_eq!(refused["error"], unknown["error"], "{wrong}");
    }
    let by_another = as_agent(
        dir,
        "b-x",
        SET,
        json!({"close_handle": handle, "author": "b-x", "state": "done"}),
    );
    assert_eq!(
        refusal_code(&by_another),
        "holder-not-bound",
        "{by_another}"
    );

    let closed = ok(dir, SET, close(&handle));
    assert_eq!(closed["state"], "done", "{closed}");
    let mut fields: Vec<&str> = closed
        .as_object()
        .expect("a reply")
        .keys()
        .map(String::as_str)
        .collect();
    fields.sort_unstable();
    assert_eq!(fields, ["at", "author", "state", "version"], "{closed}");
    let refused = one(dir, SET, close(&handle));
    assert_eq!(
        refused["error"], unknown["error"],
        "a handle spent: {refused}"
    );
    let told = ok_as(dir, HOLDER, HOLES, json!({}));
    assert_eq!(told["hidden_rows"], json!([]), "{told}");

    let after = ok_as(dir, "b-vaulted", NEXT, json!({}));
    assert!(!after.to_string().contains("card_gone"), "{after}");
    let freed = ok_as(dir, "b-waiter", NEXT, json!({}));
    assert_eq!(freed["status"], "next", "{freed}");
    assert_eq!(freed["assignment"]["card_id"], "waits-key", "{freed}");
    assert_eq!(
        freed["assignment"]["handed_over"]["cause"], "released",
        "{freed}"
    );
    let lines = queue_lines(dir, "waits-key");
    assert_eq!(lines.len(), 1, "{lines:?}");
    let said = lines[0].to_string();
    assert!(said.contains("Next work for b-waiter"), "{said}");
    assert!(!said.contains("vault-key"), "{said}");
}

/// Nothing owed writes nothing: `work.db` does not move across several looks, and a
/// real write does, the control. The looks were running all along: a row owed at last
/// is told.
#[test]
fn a_look_with_nothing_owed_leaves_work_db_alone() {
    let env = env();
    let dir = env.data_dir.as_path();
    looks_every_second(dir);
    bind(dir, &["b-x"]);
    create(dir, "gate", "backlog");
    create(dir, "blocked", "ready");
    let mut blocked = assigned_to("blocked", "b-x", 1);
    blocked["blocked_by"] = json!(["gate"]);
    ok(dir, SET, blocked);

    let mut session = Session::as_agent(dir, "b-x");
    // A first read may publish what later reads go by, so it comes before the sample.
    let warm = sentinel(dir, "blocked", "b-x");
    assert_eq!(session.next_event()["meta"]["item_id"], warm);
    let warm = warm.as_str().expect("id");
    session.await_delivered(warm);
    session.ack("blocked", warm);
    std::thread::sleep(Duration::from_millis(POLL_MS * 5));

    let moved_by_a_write = on_work(dir, async |work| {
        let version = work.data_version().await.expect("a sample");
        assert!(version.is_some(), "a file reader answers");
        let mark = work.high_water().await.expect("mark");
        std::thread::sleep(LOOKS_PASS);
        assert_eq!(
            work.data_version().await.expect("a sample"),
            version,
            "looks wrote nothing"
        );
        assert_eq!(work.high_water().await.expect("mark"), mark);
        create(dir, "control", "backlog");
        work.data_version().await.expect("a sample") != version
    });
    assert!(moved_by_a_write, "control: a write moves it");
    assert!(queue_lines(dir, "blocked").is_empty());

    create(dir, "free", "ready");
    ok(dir, SET, assigned_to("free", "b-x", 2));
    let event = session.next_event();
    assert_eq!(event["meta"]["card_id"], "free", "{event}");
    session.close();
}

/// An undeclared trigger sends nothing, however short the interval. Declaring it takes
/// effect on the running serve, the control.
#[test]
fn a_look_under_an_undeclared_trigger_sends_nothing() {
    let env = env();
    let dir = env.data_dir.as_path();
    set_queue(dir, |queue| {
        queue["owed_check_seconds"] = json!(1);
        queue["triggers"] = json!(["available", "finished", "released"]);
    });
    create(dir, "work", "ready");
    let mut session = Session::as_agent(dir, "b-x");
    ok(dir, SET, assigned_to("work", "b-x", 1));

    std::thread::sleep(LOOKS_PASS);
    assert!(queue_lines(dir, "work").is_empty());

    looks_every_second(dir);
    let event = session.next_event();
    assert_eq!(event["meta"]["card_id"], "work", "{event}");
    assert_eq!(queue_lines(dir, "work").len(), 1);
    session.close();
}

/// A hold stays held: looks send nothing and touch nothing. Lifting it leaves a row
/// with no offer, and a look tells of it, the control.
#[test]
fn a_look_leaves_a_hold_held() {
    let env = env();
    let dir = env.data_dir.as_path();
    looks_every_second(dir);
    create(dir, "work", "ready");
    let mut session = Session::as_agent(dir, "b-x");
    let mut hold = assigned_to("work", "b-x", 1);
    hold["state"] = json!("blocked");
    let held = ok(dir, SET, hold);
    assert_eq!(held["held_by"], "orch", "{held}");

    std::thread::sleep(LOOKS_PASS);
    assert!(queue_lines(dir, "work").is_empty());
    let read = ok(dir, QUEUE, json!({}));
    let row = queue_row(&read, "work");
    assert_eq!(row["version"], held["version"], "{row}");
    assert_eq!(row["state"], "blocked", "{row}");

    let mut lift = assigned_to("work", "b-x", 1);
    lift["version"] = held["version"].clone();
    ok(dir, SET, lift);
    let event = session.next_event();
    assert_eq!(event["meta"]["card_id"], "work", "{event}");
    session.close();
}

/// A column turning public is a settings write, which sends nothing, and a look is what
/// tells the row it brought into sight, within the declared interval. A row told before
/// its column went private keeps its offer, so going private and back sends no second
/// line, and only a read says it is there again.
#[test]
fn a_column_turning_public_is_told_by_the_next_look() {
    let env = env();
    let dir = env.data_dir.as_path();
    looks_every_second(dir);
    bind(dir, &["b-x"]);
    create(dir, "work", "ready");
    let given = ok(dir, SET, assigned_to("work", "b-x", 1));
    assert!(given.get("handed_over").is_none(), "{given}");
    set_private(dir, "ready", true);

    let mut session = Session::as_agent(dir, "b-x");
    std::thread::sleep(LOOKS_PASS);
    let read = session.ok(NEXT, json!({}));
    assert!(read.get("assignment").is_none(), "control: hidden: {read}");

    set_private(dir, "ready", false);
    let event = session.next_event();
    assert_eq!(event["meta"]["card_id"], "work", "{event}");
    let content = event["content"].as_str().expect("content");
    assert!(content.contains("Next work for b-x"), "{content}");
    assert_eq!(
        queue_lines(dir, "work").len(),
        1,
        "no line while it was hidden"
    );
    let read = session.ok(NEXT, json!({}));
    let told = &read["assignment"]["handed_over"];
    assert_eq!(told["cause"], "owed_check", "{read}");
    assert_eq!(told["line"], event["meta"]["item_id"], "{read}");

    set_private(dir, "ready", true);
    std::thread::sleep(LOOKS_PASS);
    set_private(dir, "ready", false);
    std::thread::sleep(LOOKS_PASS);
    assert_eq!(
        queue_lines(dir, "work").len(),
        1,
        "told once, however it hid"
    );
    let again = session.ok(NEXT, json!({}));
    assert_eq!(again["status"], "next", "{again}");
    assert_eq!(again["assignment"]["handed_over"]["line"], told["line"]);
    session.close();
}

/// A look hands a row with no offer to its session by a new version, so a report over
/// the version read before that look is refused as drift, and the read gives the new one.
/// Nothing is raced: the look has landed before the report starts.
#[test]
fn a_report_over_the_version_a_look_replaced_is_told_drift() {
    let env = env();
    let dir = env.data_dir.as_path();
    set_queue(dir, |queue| queue["triggers"] = json!(ALL_BUT_ASSIGNED));
    bind(dir, &["b-x"]);
    create(dir, "work", "ready");
    let given = ok(dir, SET, assigned_to("work", "b-x", 1));
    assert!(given.get("handed_over").is_none(), "{given}");

    let session = Session::as_agent(dir, "b-x");
    let started = Instant::now();
    while queue_lines(dir, "work").is_empty() {
        assert!(started.elapsed() < response_ceiling(), "no look landed");
        std::thread::sleep(Duration::from_millis(POLL_MS));
    }
    session.close();

    let refused = as_agent(dir, "b-x", REPORT, report(&given, "started"));
    assert_eq!(refusal_code(&refused), "drift", "{refused}");
    let read = ok_as(dir, "b-x", NEXT, json!({}));
    assert_ne!(read["assignment"]["version"], given["version"], "{read}");
    let started = ok_as(dir, "b-x", REPORT, report(&read["assignment"], "started"));
    assert_eq!(started["state"], "started", "{started}");
}

/// A report can only go from what was started, so an assignee closes a duty it never
/// began through a write of the row. That write takes a row with no stop on it, and a row
/// on a card deleted in its sight. A hold stays the holder's.
#[test]
fn an_assignee_closes_its_unstarted_duty_only_through_a_set() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    create(dir, "work", "ready");
    let given = ok(dir, SET, assigned_to("work", "b-x", 1));
    let by_report = as_agent(dir, "b-x", REPORT, report(&given, "done"));
    assert_eq!(
        refusal_code(&by_report),
        "assignment-invalid",
        "{by_report}"
    );
    let closing = |card: &str, row: &Value| {
        let mut close = assigned_to(card, "b-x", 1);
        close["author"] = json!("b-x");
        close["state"] = json!("done");
        close["version"] = row["version"].clone();
        close
    };
    let closed = ok_as(dir, "b-x", SET, closing("work", &given));
    assert_eq!(closed["state"], "done", "{closed}");
    assert_eq!(closed["author"], "b-x", "{closed}");

    create(dir, "doomed", "backlog");
    let doomed = ok(dir, SET, assigned_to("doomed", "b-x", 1));
    delete_card(dir, "doomed");
    let closed = ok_as(dir, "b-x", SET, closing("doomed", &doomed));
    assert_eq!(closed["state"], "done", "{closed}");

    create(dir, "held", "ready");
    let mut hold = assigned_to("held", "b-x", 1);
    hold["state"] = json!("blocked");
    let held = ok(dir, SET, hold);
    let refused = as_agent(dir, "b-x", SET, closing("held", &held));
    assert_eq!(refusal_code(&refused), "assignment-invalid", "{refused}");
    let read = ok(dir, QUEUE, json!({}));
    let row = queue_row(&read, "held");
    assert_eq!(row["version"], held["version"], "{row}");
}

/// `hylla board column` with `args`, which must succeed.
fn board_column(data_dir: &Path, args: &[&str]) {
    let output = settings_rows::hylla(data_dir)
        .args(["board", "column"])
        .args(args)
        .output()
        .expect("hylla board column");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Only a column's name is compared, so a name removed and declared again goes by what
/// it is now. Public, the row on a card deleted from the old column shows again and its
/// key closes it. Private, it stays hidden and takes the holder's handle. Between the two,
/// neither read shows it.
#[test]
fn a_removed_columns_name_declared_again_goes_by_its_new_sight() {
    for private_again in [false, true] {
        let env = env();
        let dir = env.data_dir.as_path();
        bind(dir, &["b-x"]);
        board_column(dir, &["add", "vault"]);
        create(dir, "vault-key", "vault");
        let given = ok(dir, SET, assigned_to("vault-key", "b-x", 1));
        set_private(dir, "vault", true);
        on_work(dir, async |work| {
            let id = work.id_for(WorkNodeKind::Card, "vault-key").expect("an id");
            let card = work.node(&id).await.expect("the card");
            work.delete_card(&card).await.expect("deleted");
        });
        board_column(dir, &["remove", "vault"]);
        assert!(
            !ok(dir, QUEUE, json!({})).to_string().contains("vault-key"),
            "control: removed, it proves nothing"
        );

        board_column(dir, &["add", "vault"]);
        let mut by_key = assigned_to("vault-key", "b-x", 1);
        by_key["state"] = json!("done");
        by_key["version"] = given["version"].clone();
        if private_again {
            set_private(dir, "vault", true);
            let shown = ok(dir, QUEUE, json!({})).to_string();
            assert!(!shown.contains("vault-key"), "{shown}");
            let next = ok_as(dir, "b-x", NEXT, json!({})).to_string();
            assert!(!next.contains("vault-key"), "{next}");
            let refused = one(dir, SET, by_key);
            assert_eq!(refusal_code(&refused), "card-not-found", "{refused}");
            let told = ok_as(dir, HOLDER, HOLES, json!({}));
            let handle = told["hidden_rows"][0]["close_handle"].clone();
            assert!(handle.is_string(), "{told}");
            let closed = ok(
                dir,
                SET,
                json!({"close_handle": handle, "author": ORCH, "state": "done"}),
            );
            assert_eq!(closed["state"], "done", "{closed}");
        } else {
            let read = ok(dir, QUEUE, json!({}));
            let row = queue_row(&read, "vault-key");
            assert_eq!(row["card_on_board"], false, "{row}");
            let next = ok_as(dir, "b-x", NEXT, json!({}));
            assert_eq!(next["waiting"][0]["why"], "card_gone", "{next}");
            assert!(next.to_string().contains("vault-key"), "{next}");
            let closed = ok(dir, SET, by_key);
            assert_eq!(closed["state"], "done", "{closed}");
        }
    }
}

/// Work on an archived card reaches its agent's open session when the card comes back,
/// as a card moved to an eligible column's does: a read said it was stopped, so nothing
/// else would tell the agent.
#[test]
fn restoring_an_archived_card_pushes_its_own_work() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "parked", "ready");
    let mut session = Session::as_agent(dir, "b-x");
    ok(dir, SET, assigned_to("parked", "b-x", 1));
    let told = session.next_event();
    assert_eq!(told["meta"]["card_id"], "parked", "control: {told}");

    let card = json!({"card_key": "parked", "author": ORCH});
    let archived = ok(dir, "hylla_card_archive", card.clone());
    assert!(archived.get("queue_push_failed").is_none(), "{archived}");
    let read = session.ok(NEXT, json!({}));
    assert_eq!(read["status"], "waiting", "control: stopped: {read}");

    let restored = ok(dir, "hylla_card_unarchive", card);
    assert!(restored.get("queue_push_failed").is_none(), "{restored}");
    // The card's own change lines may be addressed to this session too.
    let event = loop {
        let event = session.next_event();
        let says = event["content"].as_str().expect("content");
        if says.contains("Next work for b-x") {
            break event;
        }
    };
    assert_eq!(event["meta"]["card_id"], "parked", "{event}");
    assert_ne!(event["meta"]["item_id"], told["meta"]["item_id"], "{event}");
    let next = session.ok(NEXT, json!({}));
    assert_eq!(next["status"], "next", "{next}");
    assert_eq!(
        next["assignment"]["handed_over"]["line"],
        event["meta"]["item_id"]
    );
    session.close();
}

/// A row's content changed as another build could have written it, answering the bytes.
fn break_row(data_dir: &Path, id: &str) -> String {
    let plain = rusqlite::Connection::open(data_dir.join("work.db")).expect("plain connection");
    let changed = plain
        .execute(
            "UPDATE nodes SET content = json_remove(content, '$.assignment.at') \
             WHERE node_id = ?1 AND version_end IS NULL",
            [id],
        )
        .expect("write the row");
    assert_eq!(changed, 1, "{id}");
    plain
        .query_row(
            "SELECT content FROM nodes WHERE node_id = ?1 AND version_end IS NULL",
            [id],
            |row| row.get(0),
        )
        .expect("the bytes")
}

/// Every stored version of a row, oldest first: its bytes, and whether its window closed.
fn row_versions(data_dir: &Path, id: &str) -> Vec<(String, bool)> {
    let plain = rusqlite::Connection::open(data_dir.join("work.db")).expect("plain connection");
    let mut versions = plain
        .prepare(
            "SELECT content, version_end IS NOT NULL FROM nodes \
             WHERE node_id = ?1 ORDER BY version_start",
        )
        .expect("the read");
    versions
        .query_map([id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?))
        })
        .expect("the rows")
        .collect::<Result<Vec<_>, _>>()
        .expect("each row")
}

/// One row that cannot be read stops the queue's tools, for everyone but the push past
/// it. The queue's holder alone repairs it, by its id, through the real binary. The tools
/// work again, what waited on it goes on, and its old bytes stay as closed history. A
/// plain serve and another's serve are refused, the controls, and an id naming a row that
/// reads, or nothing, gets one refusal.
#[allow(clippy::too_many_lines)]
#[test]
fn a_bad_row_is_repaired_by_the_holder_and_the_queue_works_again() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x", "b-y", "b-w"]);
    create(dir, "bad-on", "ready");
    create(dir, "later", "ready");
    create(dir, "waits", "ready");
    let bad = ok(dir, SET, assigned_to("bad-on", "b-x", 1));
    let later = ok(dir, SET, assigned_to("later", "b-y", 1));
    let mut waits = assigned_to("waits", "b-w", 1);
    waits["blocked_by"] = json!([bad["assignment_id"]]);
    let waiting = ok(dir, SET, waits);
    assert!(waiting.get("handed_over").is_none(), "{waiting}");
    let bad_id = bad["assignment_id"].as_str().expect("id").to_owned();
    let bytes = break_row(dir, &bad_id);

    for (tool, read) in [
        (NEXT, as_agent(dir, "b-y", NEXT, json!({}))),
        (AVAILABLE, as_agent(dir, "b-y", AVAILABLE, json!({}))),
        (
            REPORT,
            as_agent(dir, "b-y", REPORT, report(&later, "started")),
        ),
    ] {
        assert!(read.get("error").is_some(), "control: {tool}: {read}");
    }
    create(dir, "another", "ready");
    let write = one(dir, SET, assigned_to("another", "b-y", 2));
    assert!(write.get("error").is_some(), "control: {SET}: {write}");

    let repair =
        |row: &str, state: &str| json!({"repair_row": row, "author": ORCH, "state": state});
    let plain = one_on(dir, &["serve"], SET, repair(&bad_id, "done"));
    assert_eq!(refusal_code(&plain), "holder-not-bound", "{plain}");
    let another = as_agent(dir, "b-x", SET, repair(&bad_id, "done"));
    assert_eq!(refusal_code(&another), "holder-not-bound", "{another}");
    let held = as_agent(
        dir,
        "b-x",
        SET,
        json!({"repair_row": bad_id, "author": "b-x", "state": "done"}),
    );
    assert_eq!(refusal_code(&held), "holder-not-bound", "{held}");
    let wrong_state = one(dir, SET, repair(&bad_id, "queued"));
    assert_eq!(
        refusal_code(&wrong_state),
        "assignment-invalid",
        "{wrong_state}"
    );
    assert_eq!(row_versions(dir, &bad_id).last().expect("a row").0, bytes);

    let nothing = one(
        dir,
        SET,
        repair("hylla.work@main/assignment/no-such-row", "done"),
    );
    assert_eq!(refusal_code(&nothing), "assignment-invalid", "{nothing}");
    let reads = one(
        dir,
        SET,
        repair(later["assignment_id"].as_str().expect("id"), "done"),
    );
    assert_eq!(reads["error"], nothing["error"], "{reads}");

    let repaired = ok(dir, SET, repair(&bad_id, "done"));
    assert_eq!(repaired["state"], "done", "{repaired}");
    let mut fields: Vec<&str> = repaired
        .as_object()
        .expect("a reply")
        .keys()
        .map(String::as_str)
        .collect();
    fields.sort_unstable();
    assert_eq!(
        fields,
        ["at", "author", "repair_warning", "state", "version"],
        "{repaired}"
    );
    let warned = repaired["repair_warning"].as_str().expect("said");
    for word in ["newer build", "old bytes stay closed", "no tool restores"] {
        assert!(warned.contains(word), "{word}: {warned}");
    }
    assert!(
        bad.get("repair_warning").is_none(),
        "control: an ordinary write says nothing of it: {bad}"
    );
    let again = one(dir, SET, repair(&bad_id, "done"));
    assert_eq!(again["error"], nothing["error"], "{again}");

    let versions = row_versions(dir, &bad_id);
    assert_eq!(
        versions
            .iter()
            .filter(|(content, closed)| *closed && *content == bytes)
            .count(),
        1,
        "the old bytes stay, closed: {versions:?}"
    );
    let open: Vec<&String> = versions
        .iter()
        .filter(|(_, closed)| !closed)
        .map(|(content, _)| content)
        .collect();
    assert_eq!(open.len(), 1, "{versions:?}");
    assert_ne!(open[0], &bytes, "{versions:?}");

    let next = ok_as(dir, "b-y", NEXT, json!({}));
    assert_eq!(next["assignment"]["card_id"], "later", "{next}");
    let free = ok_as(dir, "b-y", AVAILABLE, json!({}));
    assert_eq!(free["assignment"]["card_id"], "later", "{free}");
    let started = ok_as(dir, "b-y", REPORT, report(&next["assignment"], "started"));
    assert_eq!(started["state"], "started", "{started}");
    ok(dir, SET, assigned_to("another", "b-y", 2));

    let read = ok(dir, QUEUE, json!({}));
    let row = queue_row(&read, "bad-on");
    assert_eq!(row["state"], "done", "{row}");
    assert!(row["assignee"].is_null(), "{row}");
    holes(dir);
    let held_by_no_one = ok_as(dir, "b-x", NEXT, json!({}));
    assert_eq!(held_by_no_one["status"], "waiting", "{held_by_no_one}");

    let freed = ok_as(dir, "b-w", NEXT, json!({}));
    assert_eq!(freed["status"], "next", "{freed}");
    assert_eq!(freed["assignment"]["card_id"], "waits", "{freed}");
    assert_eq!(
        freed["assignment"]["handed_over"]["cause"], "released",
        "{freed}"
    );
    assert_eq!(queue_lines(dir, "waits").len(), 1);
    assert!(
        !queue_lines(dir, "waits")[0].to_string().contains("bad-on"),
        "the line says only what its session is to do"
    );
}

/// A pinned serve has no queue, a plain serve has no channel, and with no queue row
/// nothing is declared: each sends nothing, fails nothing and goes on answering.
#[test]
fn a_look_does_nothing_on_a_pinned_or_plain_serve_or_with_no_queue_row() {
    let env = env();
    let dir = env.data_dir.as_path();
    looks_every_second(dir);
    bind(dir, &["b-x"]);
    create(dir, "work", "ready");
    ok(dir, SET, assigned_to("work", "b-x", 1));

    let mut pinned = Session::pinned(dir, "work", "b-x");
    let mut plain = Session::open(dir, &["serve"]);
    std::thread::sleep(LOOKS_PASS);
    assert!(queue_lines(dir, "work").is_empty());
    pinned.ok("hylla_card_get", json!({"card_id": "work"}));
    plain.ok("hylla_card_get", json!({"card_id": "work"}));
    pinned.close();
    plain.close();

    let removed = on_settings(dir, async |db| {
        db.setting_delete("board.queue").await.expect("delete")
    });
    assert!(removed, "the row was there to remove");
    let mut session = Session::as_agent(dir, "b-x");
    std::thread::sleep(LOOKS_PASS);
    session.ok("hylla_board_pending", json!({}));
    assert!(queue_lines(dir, "work").is_empty());
    assert!(session.close().is_empty());
}

/// A queue row the look cannot read is said loudly, once the serve has looked, and the
/// serve goes on answering and ends cleanly.
#[test]
fn a_failed_look_is_loud_and_leaves_the_serve_running() {
    let env = env();
    let dir = env.data_dir.as_path();
    set_queue(dir, |queue| {
        queue
            .as_object_mut()
            .expect("an object")
            .remove("owed_check_seconds");
    });
    let mut session = Session::as_agent(dir, "b-x");
    let started = Instant::now();
    while !session.io.stderr_so_far().contains("queue row is refused") {
        assert!(
            started.elapsed() < response_ceiling(),
            "never said: {}",
            session.io.stderr_so_far()
        );
        std::thread::sleep(Duration::from_millis(POLL_MS));
    }
    session.ok("hylla_board_pending", json!({}));
    assert!(session.close().is_empty());
}

/// The tools an agent archives, restores and deletes through reach the queue: each
/// is a stop an agent's read says, so what frees the work tells it again.
#[test]
fn the_archive_and_delete_tools_settle_what_they_stop() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x", "b-y"]);
    create(dir, "parked", "ready");
    ok(dir, SET, assigned_to("parked", "b-x", 1));
    assert_eq!(queue_lines(dir, "parked").len(), 1, "control: told once");
    let card = json!({"card_key": "parked", "author": ORCH});
    let archived = ok(dir, "hylla_card_archive", card.clone());
    assert!(archived.get("queue_push_failed").is_none(), "{archived}");
    let restored = ok(dir, "hylla_card_unarchive", card);
    assert!(restored.get("queue_push_failed").is_none(), "{restored}");
    assert_eq!(
        queue_lines(dir, "parked").len(),
        2,
        "the restore tells again"
    );

    create(dir, "gate", "done");
    create(dir, "waiting", "ready");
    let mut named = assigned_to("waiting", "b-y", 1);
    named["blocked_by"] = json!(["gate"]);
    ok(dir, SET, named);
    assert_eq!(
        queue_lines(dir, "waiting").len(),
        1,
        "control: it has finished"
    );
    let gate = ok(dir, "hylla_card_get", json!({"card_id": "gate"}));
    let deleted = ok(
        dir,
        "hylla_card_delete",
        json!({"card_key": "gate", "version": gate["version"], "thread": []}),
    );
    assert!(deleted.get("queue_push_failed").is_none(), "{deleted}");
    let read = ok(dir, QUEUE, json!({}));
    let mut clear = assigned_to("waiting", "b-y", 1);
    clear["version"] = queue_row(&read, "waiting")["version"].clone();
    ok(dir, SET, clear);
    assert_eq!(
        queue_lines(dir, "waiting").len(),
        2,
        "the write that stopped naming it tells again"
    );
}

/// An approval is an orch hold, and only orch lifts it. Over the real transport,
/// neither answer to a question blocker lifts it, nor a card reaching a releasing
/// column, nor a move said again. The row keeps its version, its assignee's report
/// is refused each time, and the session hears nothing before the sentinel.
#[test]
fn an_orch_hold_outlives_answers_and_releases_over_stdio() {
    let env = env();
    let dir = env.data_dir.as_path();
    create(dir, "held-work", "ready");
    create(dir, "asked", "backlog");
    create(dir, "gate", "backlog");
    let ask = |title: &str| {
        ok(
            dir,
            "hylla_question_ask",
            json!({"card_id": "asked", "author": ORCH, "title": title, "body": "b"}),
        )["node_id"]
            .clone()
    };
    let said_no = ask("Approve the first?");
    let said_yes = ask("Approve the second?");
    let mut session = Session::as_agent(dir, "b-x");
    let mut hold = assigned_to("held-work", "b-x", 1);
    hold["state"] = json!("blocked");
    hold["blocked_by"] = json!([said_no, said_yes, "gate"]);
    let held = ok(dir, SET, hold);
    assert_eq!(held["held_by"], "orch", "{held}");
    assert!(held.get("handed_over").is_none(), "{held}");

    let mut still_held = |after: &str| {
        let row = ok(dir, QUEUE, json!({}));
        let row = queue_row(&row, "held-work").clone();
        assert_eq!(row["version"], held["version"], "{after}: {row}");
        assert_eq!(row["state"], "blocked", "{after}: {row}");
        assert_eq!(row["held_by"], "orch", "{after}: {row}");
        for (state, note) in [
            ("started", None),
            ("done", None),
            ("blocked", Some("mine now")),
        ] {
            let mut word = report(&held, state);
            if let Some(note) = note {
                word["note"] = json!(note);
            }
            let refused = session.call(REPORT, word);
            assert_eq!(
                refusal_code(&refused),
                "assignment-invalid",
                "{after}, reporting {state}: {refused}"
            );
        }
    };
    still_held("the hold");

    for (question, word) in [(&said_no, "no"), (&said_yes, "yes")] {
        let answered = ok(
            dir,
            "hylla_question_answer",
            json!({"question_id": question, "author": ORCH, "body": word}),
        );
        assert!(answered.get("queue_push_failed").is_none(), "{answered}");
        still_held(word);
    }
    for (card, column, after) in [
        ("gate", "done", "a blocker card released"),
        ("gate", "done", "the same move said again"),
        (
            "held-work",
            "running",
            "its card to another eligible column",
        ),
        ("held-work", "done", "its card to a released column"),
    ] {
        let moved = ok(
            dir,
            "hylla_card_move",
            json!({"card_key": card, "author": ORCH, "column": column}),
        );
        assert!(moved.get("queue_push_failed").is_none(), "{moved}");
        still_held(after);
    }

    assert!(
        queue_lines(dir, "held-work").is_empty(),
        "no line was written"
    );
    let last = sentinel(dir, "held-work", "b-x");
    assert_eq!(
        session.next_event()["meta"]["item_id"],
        last,
        "nothing reached the session before this"
    );
    assert!(session.close().is_empty());
}
