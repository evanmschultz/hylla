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
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_settings::{OpenLockBudget, SettingsDb};
use serde_json::{Value, json};

mod common;
mod settings_rows;

use common::{ServeIo, response_ceiling, send_line};

const ORCH: &str = "orchestrator";
const SET: &str = "hylla_assignment_set";
const NEXT: &str = "hylla_board_next";
const AVAILABLE: &str = "hylla_board_available";
const REPORT: &str = "hylla_assignment_report";
const CHANNEL_METHOD: &str = "notifications/claude/channel";
const SENT_AGAIN: &str = "(sent again: not yet acknowledged)";
const POLL_MS: u64 = 100;
/// The name the shipped `board.queue` row writes its lines as.
const QUEUE_WRITER: &str = "queue";

struct Env {
    _dir: tempfile::TempDir,
    data_dir: PathBuf,
}

fn env() -> Env {
    let dir = tempfile::tempdir().expect("tempdir");
    let data_dir = dir.path().join("state");
    std::fs::create_dir_all(&data_dir).expect("data dir");
    settings_rows::settings_set(
        &data_dir,
        "board.channel",
        &format!("{{\"poll_interval_ms\":{POLL_MS}}}"),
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

fn one(data_dir: &Path, name: &str, args: Value) -> Value {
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
