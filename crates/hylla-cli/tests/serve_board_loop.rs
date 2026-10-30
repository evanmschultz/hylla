//! The whole developer loop on real binaries, no screen: the orchestrator's
//! `hylla serve` asks on a board card, the declared ntfy sink receives one
//! well-formed push, the developer answers through the runner the desktop's
//! `hylla_card_answer` command and the phone link both call, and the waiting
//! serve wakes its session with the answer as a channel event.
//!
//! The answer is written by a SEPARATE handle on `work.db`, opened exactly as
//! the desktop opens it, because in production it is another process.

use std::path::Path;
use std::process::{Child, ChildStdin, Stdio};

use camino::Utf8PathBuf;
use hylla_cli::cmd::common::{open_audit_at, open_settings_at};
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, resolve_data_dirs};
use hylla_fe_api::card_answer::CardAnswerRunner;
use hylla_work::Author;
use serde_json::{Value, json};

mod common;
mod settings_rows;

use common::{ServeIo, response_ceiling, send_line};

const CHANNEL_METHOD: &str = "notifications/claude/channel";
const TOPIC: &str = "hylla-board-loop";
const CARD: &str = "board-loop";
const ASKER: &str = "orchestrator";
/// The desktop authors every answer typed into it as this.
const DEVELOPER: &str = "developer";
const TITLE: &str = "Ship the phone build tonight?";
const BODY: &str = "The link reconnects now. Say yes to install it on your phone.";
const ANSWER: &str = "yes, ship it";

struct Fixture {
    _dir: tempfile::TempDir,
    data_dir: Utf8PathBuf,
}

impl Fixture {
    /// A data root declaring the ntfy sink at `sink` and the channel cadence,
    /// through `hylla settings set` alone.
    fn new(sink: &str) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let data_dir = Utf8PathBuf::from_path_buf(dir.path().join("state")).expect("utf8 data dir");
        std::fs::create_dir_all(&data_dir).expect("data dir");
        settings_rows::settings_set(
            data_dir.as_std_path(),
            "notify",
            &json!({"enabled": true, "kind": "ntfy", "url": format!("{sink}/{TOPIC}"),
                    "timeout_ms": 5000, "connect_timeout_ms": 5000})
            .to_string(),
        );
        settings_rows::settings_set(
            data_dir.as_std_path(),
            "board.channel",
            r#"{"poll_interval_ms":50}"#,
        );
        Self {
            _dir: dir,
            data_dir,
        }
    }

    /// The desktop's answer runner over the same data root, built as
    /// `build_state_from` builds it: both files opened under the declared
    /// `storage.write.*` policy, because `hylla serve` holds them at the same
    /// time.
    async fn desktop_runner(&self) -> CardAnswerRunner {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
        cascade.push(
            Layer::defaults(hylla_config::shipped::BOARD_WRITE_EMBEDDINGS_DEFAULTS_TOML)
                .expect("board write bounds"),
        );
        cascade.push(
            Layer::defaults(&format!("data_dir = {:?}\n", self.data_dir.as_str()))
                .expect("data dir layer"),
        );
        let dirs = resolve_data_dirs(&cascade, None).expect("resolve data dirs");
        let settings = open_settings_at(&cascade, &dirs.settings_db.path)
            .await
            .expect("open settings.db");
        let audit = open_audit_at(&cascade, &dirs.audit_db().path)
            .await
            .expect("open audit.db");
        CardAnswerRunner::open(
            settings,
            audit,
            dirs,
            cascade,
            Author::new(DEVELOPER).expect("author"),
            hylla_fe_api::GateProgram::new(env!("CARGO_BIN_EXE_hylla")).expect("absolute"),
        )
        .await
        .expect("open the desktop's answer runner")
    }
}

struct Serve {
    child: Child,
    stdin: Option<ChildStdin>,
    io: ServeIo,
    next_id: i64,
}

impl Serve {
    fn spawn(data_dir: &Path) -> Self {
        let mut child = settings_rows::hylla(data_dir)
            .args(["serve", "--board-channel", ASKER])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn hylla serve");
        let stdin = child.stdin.take();
        let io = ServeIo::attach(&mut child);
        Self {
            child,
            stdin,
            io,
            next_id: 1,
        }
    }

    fn send(&mut self, msg: &Value) {
        send_line(self.stdin.as_mut().expect("stdin open"), msg);
    }

    fn recv(&mut self) -> Value {
        self.io.recv_response(&mut self.child, response_ceiling())
    }

    fn initialize(&mut self) -> Value {
        self.send(&json!({
            "jsonrpc": "2.0", "id": 0, "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "board-loop-test", "version": "0.1.0"},
            },
        }));
        let init = self.recv();
        self.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        init["result"].clone()
    }

    /// One tool call's structured result; nothing else may arrive first.
    fn call(&mut self, name: &str, args: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": name, "arguments": args},
        }));
        let msg = self.recv();
        assert_eq!(msg["id"], json!(id), "{name}: {msg}");
        assert!(msg.get("error").is_none(), "{name} must succeed: {msg}");
        msg["result"]["structuredContent"].clone()
    }

    fn next_event(&mut self) -> Value {
        let msg = self.recv();
        assert_eq!(msg["method"], json!(CHANNEL_METHOD), "{msg}");
        msg["params"].clone()
    }

    fn finish(mut self) -> Vec<Value> {
        drop(self.stdin.take());
        let status = self.child.wait().expect("wait for hylla serve");
        assert!(status.success(), "hylla serve exited {status:?}");
        let rest = self.io.remaining_after_exit();
        self.io.join();
        rest
    }
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("not a string: {v}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn ask_push_desktop_answer_and_the_session_wakes() {
    let (sink, pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let fixture = Fixture::new(&sink);

    let mut serve = Serve::spawn(fixture.data_dir.as_std_path());
    let init = serve.initialize();
    assert_eq!(
        init["capabilities"]["experimental"]["claude/channel"],
        json!({}),
        "{init}"
    );

    let card = serve.call(
        "hylla_card_create",
        json!({"card_id": CARD, "author": ASKER, "column": "backlog",
               "title": "Phone build", "body": "Tonight's phone build."}),
    );
    let card_node = text(&card["node_id"]).to_owned();
    let asked = serve.call(
        "hylla_question_ask",
        json!({"card_id": CARD, "author": ASKER, "title": TITLE, "body": BODY}),
    );
    assert_eq!(asked["notify"], json!({"status": "sent"}), "{asked}");
    let question = text(&asked["node_id"]).to_owned();

    {
        let seen = pushes.lock().expect("push log");
        assert_eq!(seen.len(), 1, "one push per question: {seen:?}");
        let push = &seen[0];
        assert!(
            push.request_line.starts_with(&format!("POST /{TOPIC} ")),
            "{}",
            push.request_line
        );
        assert_eq!(push.header_values("title"), ["Hylla has a question"]);
        assert_eq!(
            push.header_values("content-type"),
            ["text/plain; charset=utf-8"]
        );
        assert!(
            push.header_values("authorization").is_empty(),
            "no token declared"
        );
        assert_eq!(
            String::from_utf8(push.body.clone()).expect("utf8 push"),
            TITLE,
            "the push carries the title and never the body"
        );
    }

    let runner = fixture.desktop_runner().await;
    let outcome = runner
        .answer(&card_node, &question, ANSWER)
        .await
        .expect("the desktop's answer is accepted");
    assert_eq!(outcome.run_id, None, "a board card resumes no run");

    let event = serve.next_event();
    assert_eq!(event["meta"]["kind"], json!("answer"), "{event}");
    assert_eq!(event["meta"]["card_id"], json!(CARD), "{event}");
    assert_eq!(event["meta"]["question_id"], json!(question), "{event}");
    assert_eq!(
        event["meta"]["answer_id"],
        json!(outcome.answer_id),
        "{event}"
    );
    assert_eq!(
        event["content"],
        json!(format!("{DEVELOPER} answered: {TITLE}\n{ANSWER}")),
        "{event}"
    );

    let board = serve.call("hylla_board_get", json!({}));
    let answers = &board["cards"][0]["questions"][0]["answers"];
    assert_eq!(answers[0]["body"], json!(ANSWER), "{board}");
    assert_eq!(answers[0]["author"], json!(DEVELOPER), "{board}");

    let rest = serve.finish();
    assert!(
        rest.iter().all(|m| m["method"] != json!(CHANNEL_METHOD)),
        "one wake per answer: {rest:?}"
    );
    assert_eq!(pushes.lock().expect("push log").len(), 1, "no second push");
}
