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

use common::{ServeIo, response_ceiling, send_line};

const CHANNEL_METHOD: &str = "notifications/claude/channel";
const CARD: &str = "c-board";
const ASKER: &str = "orchestrator";
const INTERVAL_MS: u64 = 50;

fn channel_on() -> String {
    format!(
        "[board.channel]\nenabled = true\npoll_interval_ms = {INTERVAL_MS}\nauthor = \"{ASKER}\"\n"
    )
}

struct Fixture {
    _dir: tempfile::TempDir,
    config: PathBuf,
    work_db: Utf8PathBuf,
}

impl Fixture {
    fn new(extra: &str) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let config = dir.path().join("hylla.toml");
        let data_dir = dir.path().join("state");
        std::fs::create_dir_all(&data_dir).expect("data dir");
        std::fs::write(
            &config,
            format!(
                "data_dir = {:?}\n\n[storage]\ndb_path = \":memory:\"\n\n{}\n{extra}",
                data_dir.to_str().expect("utf8 tempdir"),
                // Nothing here embeds; the declaration only lets serve start.
                hylla_test_support::embed_content_declaration("http://127.0.0.1:1/v1"),
            ),
        )
        .expect("write config");
        let work_db = Utf8PathBuf::from_path_buf(data_dir.join("work.db")).expect("utf8 work db");
        Self {
            _dir: dir,
            config,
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
    fn spawn(config: &Path) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_hylla"));
        command.args(["--config", config.to_str().expect("utf8"), "serve"]);
        Self::spawn_command(command)
    }

    /// `hylla serve` behind `lagom serve`, the way `.mcp.json` launches it.
    fn spawn_behind_lagom(lagom: &str, policy: &Path, config: &Path) -> Self {
        let mut command = Command::new(lagom);
        command.args([
            "serve",
            "--config",
            policy.to_str().expect("utf8"),
            "--",
            env!("CARGO_BIN_EXE_hylla"),
            "--config",
            config.to_str().expect("utf8"),
            "serve",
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
    let fixture = Fixture::new(&channel_on());
    let work = fixture.work().await;
    card(&work).await;
    let old = ask(&work, "a-old", ASKER).await;
    answer(&work, &old, "answered before serve started").await;
    let mine = ask(&work, "a-mine", ASKER).await;
    let theirs = ask(&work, "b-theirs", "someone-else").await;

    let mut serve = Serve::spawn(&fixture.config);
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
    let mut restarted = Serve::spawn(&fixture.config);
    restarted.initialize();
    let after = ask(&work, "z2-after-restart", ASKER).await;
    let after_answer = answer(&work, &after, "again").await;
    assert_answer_event(&restarted.next_event(), &after, &after_answer);
    let rest = restarted.finish();
    assert!(channel_events(&rest).is_empty(), "stray events: {rest:?}");
}

/// No declaration: no capability, no instructions, and no event within forty
/// declared-on intervals of an answer the on-test sees within one or two.
#[tokio::test(flavor = "multi_thread")]
async fn with_the_channel_off_nothing_is_declared_or_sent() {
    let fixture = Fixture::new("");
    let work = fixture.work().await;
    card(&work).await;
    let mine = ask(&work, "a-mine", ASKER).await;

    let mut serve = Serve::spawn(&fixture.config);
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

/// `.mcp.json` routes hylla through `lagom serve`. The capability and the
/// event must cross it unchanged. Run with `--run-ignored all`; set
/// `HYLLA_TEST_LAGOM_BIN` to test a lagom other than the one on PATH.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the lagom binary"]
async fn the_capability_and_the_event_cross_lagom() {
    let lagom = std::env::var("HYLLA_TEST_LAGOM_BIN").unwrap_or_else(|_| "lagom".to_owned());
    let fixture = Fixture::new(&channel_on());
    let policy = fixture.config.with_file_name("lagom.toml");
    std::fs::write(&policy, "default-presence = \"keep\"\n").expect("write lagom policy");
    let work = fixture.work().await;
    card(&work).await;
    let mine = ask(&work, "a-mine", ASKER).await;

    let mut serve = Serve::spawn_behind_lagom(&lagom, &policy, &fixture.config);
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

#[test]
fn an_unpinned_channel_naming_no_author_refuses_to_start() {
    let fixture = Fixture::new(&format!(
        "[board.channel]\nenabled = true\npoll_interval_ms = {INTERVAL_MS}\n"
    ));
    let output = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args(["--config", fixture.config.to_str().expect("utf8"), "serve"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("run hylla serve");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "stderr={stderr}");
    assert!(stderr.contains("board.channel.author"), "stderr={stderr}");
    assert!(output.stdout.is_empty(), "served bytes before refusing");
}
