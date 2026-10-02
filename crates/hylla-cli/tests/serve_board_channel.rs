//! The board channel through the real `hylla serve` binary: an answer written
//! into `work.db` by ANOTHER process reaches the session as one
//! `notifications/claude/channel` message, once, and never after a restart —
//! and a serve that did not declare the channel neither advertises nor sends it.
//!
//! Each "later" event is proven by a SENTINEL written after it: events of one
//! scan go out in node-id order and every sentinel key sorts after the keys it
//! guards, so a duplicate or a stray event would arrive BEFORE the sentinel.

use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::Duration;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_work::{
    Author, DeclaredColumns, NewCard, NewWorkNode, WorkEdgeKind, WorkGraph, WorkNode, WorkNodeKind,
};
use serde_json::{Value, json};

mod common;
mod settings_rows;

use common::{ServeIo, response_ceiling, send_line};

const CHANNEL_METHOD: &str = "notifications/claude/channel";
const CARD: &str = "c-board";
const ASKER: &str = "orchestrator";
const INTERVAL_MS: u64 = 50;

struct Fixture {
    _dir: tempfile::TempDir,
    data_dir: PathBuf,
    work_db: Utf8PathBuf,
}

impl Fixture {
    /// A data root holding the embedding route and the channel's cadence row.
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let data_dir = dir.path().join("state");
        std::fs::create_dir_all(&data_dir).expect("data dir");
        settings_rows::declare_embedding(&data_dir);
        settings_rows::settings_set(
            &data_dir,
            "board.channel",
            &format!("{{\"poll_interval_ms\":{INTERVAL_MS}}}"),
        );
        let work_db = Utf8PathBuf::from_path_buf(data_dir.join("work.db")).expect("utf8 work db");
        Self {
            _dir: dir,
            data_dir,
            work_db,
        }
    }

    /// A SEPARATE handle on `work.db`, as the desktop app holds one.
    async fn work(&self) -> WorkGraph {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
        WorkGraph::open_at(&self.work_db, &cascade)
            .await
            .expect("open work graph")
    }
}

fn author(name: &str) -> Author {
    Author::new(name).expect("author")
}

async fn card(work: &WorkGraph) -> WorkNode {
    work.create_card(
        NewCard {
            key: CARD.to_owned(),
            author: author(ASKER),
            title: "channel card".to_owned(),
            column: "todo".to_owned(),
            body: String::new(),
        },
        &DeclaredColumns::new(["todo"]).expect("columns"),
    )
    .await
    .expect("card")
}

async fn ask(work: &WorkGraph, key: &str, by: &str) -> WorkNode {
    let card = work
        .node(&work.id_for(WorkNodeKind::Card, CARD).expect("card id"))
        .await
        .expect("card");
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Question,
            key: key.to_owned(),
            author: author(by),
            body: format!("{key}?"),
        },
        &[(WorkEdgeKind::On, card.id)],
    )
    .await
    .expect("question")
}

async fn answer(work: &WorkGraph, question: &WorkNode, body: &str) -> WorkNode {
    work.answer(question, author("evan"), body)
        .await
        .expect("answer")
}

struct Serve {
    child: Child,
    stdin: Option<ChildStdin>,
    io: ServeIo,
}

impl Serve {
    /// `hylla serve`, watching `ASKER` when `channel` is set.
    fn spawn(data_dir: &Path, channel: bool) -> Self {
        let mut command = settings_rows::hylla(data_dir);
        command.arg("serve");
        if channel {
            command.args(["--board-channel", ASKER]);
        }
        Self::spawn_command(command)
    }

    /// `hylla serve` behind the gate built into `hylla`, the way a minted `.mcp.json` entry
    /// launches it: `record` is a persisted mint record naming that serve as its upstream. The
    /// gate runs with an EMPTY `PATH`, so no separate `lagom` can stand in for it.
    fn spawn_behind_gate(record: &Path, data_dir: &Path, no_path: &Path) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_hylla"));
        command.env("HYLLA_DATA_DIR", data_dir).env("PATH", no_path);
        command.args([
            hylla_harness::GATE_SUBCOMMAND,
            hylla_harness::GATE_ACTION,
            "--record",
            record.to_str().expect("utf8"),
        ]);
        Self::spawn_command(command)
    }

    fn spawn_command(mut command: Command) -> Self {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn hylla serve");
        let stdin = child.stdin.take();
        let io = ServeIo::attach(&mut child);
        Self { child, stdin, io }
    }

    fn send(&mut self, msg: &Value) {
        send_line(self.stdin.as_mut().expect("stdin open"), msg);
    }

    fn recv(&mut self) -> Value {
        self.io.recv_response(&mut self.child, response_ceiling())
    }

    /// Initializes and returns the `initialize` result.
    fn initialize(&mut self) -> Value {
        self.send(&json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "board-channel-test", "version": "0.1.0"},
            },
        }));
        let init = self.recv();
        self.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        init["result"].clone()
    }

    /// The next channel event; any other line in between is a failure, since
    /// nothing else is asked of the serve while waiting.
    fn next_event(&mut self) -> Value {
        let msg = self.recv();
        assert_eq!(msg["method"], json!(CHANNEL_METHOD), "{msg}");
        msg["params"].clone()
    }

    /// Closes stdin, requires a clean exit, and returns what stdout still held.
    fn finish(mut self) -> Vec<Value> {
        drop(self.stdin.take());
        let status = self.child.wait().expect("wait for hylla serve");
        assert!(status.success(), "hylla serve exited {status:?}");
        let rest = self.io.remaining_after_exit();
        self.io.join();
        rest
    }
}

fn channel_events(lines: &[Value]) -> Vec<&Value> {
    lines
        .iter()
        .filter(|m| m["method"] == json!(CHANNEL_METHOD))
        .collect()
}

fn assert_answer_event(event: &Value, question: &WorkNode, answer: &WorkNode) {
    assert_eq!(event["meta"]["kind"], json!("answer"), "{event}");
    assert_eq!(event["meta"]["card_id"], json!(CARD), "{event}");
    assert_eq!(
        event["meta"]["question_id"],
        json!(question.id.to_string()),
        "{event}"
    );
    assert_eq!(
        event["meta"]["answer_id"],
        json!(answer.id.to_string()),
        "{event}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_from_another_process_reaches_the_session_once() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work).await;
    let old = ask(&work, "a-old", ASKER).await;
    answer(&work, &old, "answered before serve started").await;
    let mine = ask(&work, "a-mine", ASKER).await;
    let theirs = ask(&work, "b-theirs", "someone-else").await;

    let mut serve = Serve::spawn(&fixture.data_dir, true);
    let init = serve.initialize();
    assert_eq!(
        init["capabilities"]["experimental"]["claude/channel"],
        json!({}),
        "{init}"
    );
    assert!(
        init["instructions"]
            .as_str()
            .is_some_and(|s| s.contains("hylla_board_get")),
        "{init}"
    );

    let mine_answer = answer(&work, &mine, "yes, ship it").await;
    answer(&work, &theirs, "not yours").await;
    let event = serve.next_event();
    assert_answer_event(&event, &mine, &mine_answer);
    assert_eq!(
        event["content"],
        json!("evan answered: a-mine?\nyes, ship it"),
        "{event}"
    );

    let sentinel = ask(&work, "z-sentinel", ASKER).await;
    let sentinel_answer = answer(&work, &sentinel, "done").await;
    assert_answer_event(&serve.next_event(), &sentinel, &sentinel_answer);

    let rest = serve.finish();
    assert!(channel_events(&rest).is_empty(), "stray events: {rest:?}");

    // A restart replays nothing: the first event it sends is the one written
    // after it started.
    let mut restarted = Serve::spawn(&fixture.data_dir, true);
    restarted.initialize();
    let after = ask(&work, "z2-after-restart", ASKER).await;
    let after_answer = answer(&work, &after, "again").await;
    assert_answer_event(&restarted.next_event(), &after, &after_answer);
    let rest = restarted.finish();
    assert!(channel_events(&rest).is_empty(), "stray events: {rest:?}");
}

/// A session that ends on an error exits non-zero on its own, its client still holding stdin, and
/// closes its audit run as `failed`. The watcher is broken after a tool call opened the run: a
/// question row it can no longer decode, then a write that moves the head so the next poll reads
/// it.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_that_fails_closes_its_audit_run_as_failed() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work).await;
    ask(&work, "a-mine", ASKER).await;

    let mut serve = Serve::spawn(&fixture.data_dir, true);
    serve.initialize();
    serve.send(&json!({
        "jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": {"name": "hylla_board_get", "arguments": {}},
    }));
    let answered = serve.recv();
    assert_eq!(answered["id"], json!(2), "{answered}");

    // Counted from the rows the statement itself returned.
    let corrupted: Vec<String> = rusqlite::Connection::open(fixture.work_db.as_std_path())
        .expect("open work.db")
        .prepare("UPDATE nodes SET content = 'not a payload' WHERE kind = ?1 RETURNING kind")
        .expect("prepare the corruption")
        .query_map([WorkNodeKind::Question.as_str()], |row| row.get(0))
        .expect("corrupt the question")
        .collect::<Result<_, _>>()
        .expect("corrupted rows");
    assert_eq!(
        corrupted,
        [WorkNodeKind::Question.as_str()],
        "exactly the one question row"
    );
    ask(&work, "b-moves-the-head", "someone-else").await;

    serve
        .io
        .wait_for_stderr(&mut serve.child, "board channel could not read work.db");
    // A failed serve exits on its own, its client still holding stdin open.
    let deadline = std::time::Instant::now() + response_ceiling();
    let status = loop {
        if let Some(status) = serve.child.try_wait().expect("poll hylla serve") {
            break status;
        }
        if std::time::Instant::now() >= deadline {
            let _ = serve.child.kill();
            let _ = serve.child.wait();
            panic!("the serve outlived a broken watcher");
        }
        std::thread::sleep(Duration::from_millis(INTERVAL_MS));
    };
    assert!(!status.success(), "a broken watcher must end the serve");
    drop(serve.stdin.take());
    serve.io.join();

    let audit = hylla_audit::AuditDb::open(
        Utf8PathBuf::from_path_buf(fixture.data_dir.join("audit.db")).expect("utf8"),
    )
    .await
    .expect("open audit.db");
    let runs = audit
        .runs_by_agent("board-channel-test", None)
        .await
        .expect("runs");
    assert_eq!(runs.items.len(), 1, "{:?}", runs.items);
    assert_eq!(runs.items[0].outcome, "failed", "{:?}", runs.items[0]);
    assert!(runs.items[0].ended_ms.is_some(), "{:?}", runs.items[0]);
}

/// No flag: the cadence row alone declares nothing and sends nothing within
/// forty intervals of an answer the on-test sees within one or two.
#[tokio::test(flavor = "multi_thread")]
async fn with_the_channel_off_nothing_is_declared_or_sent() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work).await;
    let mine = ask(&work, "a-mine", ASKER).await;

    let mut serve = Serve::spawn(&fixture.data_dir, false);
    let init = serve.initialize();
    assert!(init["capabilities"].get("experimental").is_none(), "{init}");
    assert!(init.get("instructions").is_none(), "{init}");

    answer(&work, &mine, "yes").await;
    tokio::time::sleep(Duration::from_millis(40 * INTERVAL_MS)).await;
    serve.send(&json!({
        "jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": {"name": "hylla_board_get", "arguments": {}},
    }));
    let mut seen = Vec::new();
    loop {
        let msg = serve.recv();
        let done = msg["id"] == json!(2);
        seen.push(msg);
        if done {
            break;
        }
    }
    seen.extend(serve.finish());
    assert!(channel_events(&seen).is_empty(), "sent while off: {seen:?}");
}

/// A minted `.mcp.json` entry routes hylla through the gate built into `hylla`. The capability
/// and the event must cross it unchanged.
#[tokio::test(flavor = "multi_thread")]
async fn the_capability_and_the_event_cross_lagom() {
    let fixture = Fixture::new();
    let keep: hylla_harness::Policy =
        serde_json::from_value(json!({"default_presence": "keep"})).expect("policy");
    let record = hylla_harness::mint_gate(
        "board-channel",
        &keep,
        None,
        hylla_harness::UpstreamCommand {
            command: env!("CARGO_BIN_EXE_hylla").to_owned(),
            args: vec![
                "serve".to_owned(),
                "--board-channel".to_owned(),
                ASKER.to_owned(),
            ],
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
    let work = fixture.work().await;
    card(&work).await;
    let mine = ask(&work, "a-mine", ASKER).await;

    let mut serve = Serve::spawn_behind_gate(&record_path, &fixture.data_dir, &no_path);
    let init = serve.initialize();
    assert_eq!(
        init["capabilities"]["experimental"]["claude/channel"],
        json!({}),
        "{init}"
    );
    let mine_answer = answer(&work, &mine, "yes").await;
    assert_answer_event(&serve.next_event(), &mine, &mine_answer);
    let rest = serve.finish();
    assert!(channel_events(&rest).is_empty(), "stray events: {rest:?}");
}

/// `hylla serve <args>` against `data_dir` with stdin closed: it must refuse
/// before serving a byte. Returns stderr.
fn refused_serve(data_dir: &Path, args: &[&str]) -> String {
    refused_serve_with(settings_rows::hylla(data_dir), args)
}

fn refused_serve_with(mut command: Command, args: &[&str]) -> String {
    let output = command
        .arg("serve")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("run hylla serve");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(!output.status.success(), "{args:?} must refuse: {stderr}");
    assert!(output.stdout.is_empty(), "served bytes before refusing");
    stderr
}

#[test]
fn the_flag_without_a_cadence_row_names_the_command() {
    let dir = tempfile::tempdir().expect("tempdir");
    settings_rows::declare_embedding(dir.path());
    let stderr = refused_serve(dir.path(), &["--board-channel", ASKER]);
    assert!(
        stderr.contains("hylla settings set board.channel"),
        "{stderr}"
    );
}

#[test]
fn a_flag_contradicting_the_card_pin_refuses() {
    let fixture = Fixture::new();
    let stderr = refused_serve(
        &fixture.data_dir,
        &[
            "--board-channel",
            "builder",
            "--card-id",
            "x",
            "--agent-id",
            "other",
        ],
    );
    assert!(stderr.contains("contradicts"), "{stderr}");
}

#[test]
fn a_retired_key_in_a_config_file_refuses_naming_the_flag() {
    for line in ["enabled = true", "author = \"orchestrator\""] {
        let fixture = Fixture::new();
        let file = fixture.data_dir.join("old-board.toml");
        std::fs::write(
            &file,
            format!("[board.channel]\npoll_interval_ms = 2000\n{line}\n"),
        )
        .expect("write config");
        let stderr = refused_serve(
            &fixture.data_dir,
            &["--config", file.to_str().expect("utf8")],
        );
        assert!(
            stderr.contains("--board-channel <author>"),
            "{line}: {stderr}"
        );
        assert!(stderr.contains("old-board.toml"), "{line}: {stderr}");
    }
}

#[test]
fn a_retired_key_in_env_refuses_naming_the_variable() {
    for (var, value) in [
        ("HYLLA_BOARD__CHANNEL__ENABLED", "true"),
        ("HYLLA_BOARD__CHANNEL__AUTHOR", "orchestrator"),
    ] {
        let fixture = Fixture::new();
        let mut command = settings_rows::hylla(&fixture.data_dir);
        command.env(var, value);
        let stderr = refused_serve_with(command, &["--board-channel", ASKER]);
        assert!(
            stderr.contains("--board-channel <author>"),
            "{var}: {stderr}"
        );
        assert!(stderr.contains(var), "{var}: {stderr}");
    }
}

#[test]
fn a_padded_author_refuses() {
    let fixture = Fixture::new();
    let stderr = refused_serve(&fixture.data_dir, &["--board-channel", "  a"]);
    assert!(stderr.contains("non-blank and unpadded"), "{stderr}");
}
