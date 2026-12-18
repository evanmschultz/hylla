//! Nightly wiring proofs. The queue cases run over memory pipes in
//! hylla-mcp/src/board_channel/tests/queue.rs.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_settings::{OpenLockBudget, SettingsDb};
use serde_json::{Value, json};

use crate::common;
use crate::settings_rows;

use common::{ServeIo, response_ceiling, send_line};

const ORCH: &str = "orchestrator";
const SET: &str = "hylla_assignment_set";
const NEXT: &str = "hylla_board_next";
const CHANNEL_METHOD: &str = "notifications/claude/channel";
const SENT_AGAIN: &str = "(sent again: not yet acknowledged)";
const POLL_MS: u64 = 100;
/// The name the shipped `board.queue` row writes its lines as.
const QUEUE_WRITER: &str = "queue";
/// The shipped queue's holder.
const HOLDER: &str = "orch";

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
        };
        session.send(&json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25", "capabilities": {},
                "clientInfo": {"name": "board-queue-test", "version": "0.1.0"},
            },
        }));
        session.answer_to(1);
        session.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        session
    }

    /// A session whose channel speaks for `agent`.
    fn as_agent(data_dir: &Path, agent: &str) -> Self {
        Self::open(data_dir, &["serve", "--board-channel", agent])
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

fn create(data_dir: &Path, key: &str, column: &str) -> Value {
    ok(
        data_dir,
        "hylla_card_create",
        json!({"card_id": key, "author": ORCH, "column": column, "title": key, "body": "body"}),
    )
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

fn assigned_to(card: &str, agent: &str, rank: u32) -> Value {
    json!({"card_key": card, "author": ORCH, "owner": "orch", "assignee": agent,
        "rank": rank, "state": "queued", "scope": "the whole scope"})
}

/// The node id of every line the queue wrote on `card`, oldest first.
fn queue_lines(data_dir: &Path, card: &str) -> Vec<Value> {
    ok(
        data_dir,
        "hylla_card_get",
        json!({"card_id": card, "include_threads": true}),
    )["comments"]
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
/// The command line's move says what the queue left undone beside it: here, a card it
/// freed stays, since the queue's declared column takes no card.
/// Red: in `card_change`, delete the `queue_warning` arm of the move.
#[test]
fn a_move_says_what_the_queue_left_undone_on_the_command_line() {
    let env = env();
    let dir = env.data_dir.as_path();
    bind(dir, &["b-x"]);
    create(dir, "gate", "backlog");
    create(dir, "waits", "ready");
    let mut queue = hylla_settings::shipped_board_queue().expect("the shipped queue");
    queue.eligible_columns.push("nowhere".to_owned());
    queue.moves_into = Some("nowhere".to_owned());
    on_settings(dir, async |db| {
        db.setting_set(
            "board.queue",
            &serde_json::to_value(&queue).expect("the queue"),
        )
        .await
        .expect("write the row");
    });
    let mut blocked = assigned_to("waits", "b-x", 1);
    blocked["blocked_by"] = json!(["gate"]);
    ok(dir, SET, blocked);

    let output = settings_rows::hylla(dir)
        .args(["--json", "board", "card", "move", "gate", "done"])
        .output()
        .expect("hylla board card move");
    let printed = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(printed.contains("queue_warning"), "{printed}");
    assert!(printed.contains("moves_into"), "{printed}");

    // A declaration that cannot be read leaves the move standing and reports the failed push.
    on_settings(dir, async |db| {
        db.setting_set("board.queue", &json!({"states": "not a list"}))
            .await
            .expect("write the row");
    });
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
}
