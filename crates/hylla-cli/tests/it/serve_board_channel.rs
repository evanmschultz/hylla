//! Nightly wiring proofs: minted gate handoff and a client losing stdout.
//! The two ignored load diagnostics also need a real process.

use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_fe_api::card_write::{card_comment, card_create};
use hylla_fe_api::{CardCommentRequest, CardCreateRequest};
use hylla_settings::SettingsDb;
use hylla_work::{
    Author, DeclaredColumns, NewCard, NewWorkNode, ReceiptStage, WorkEdgeKind, WorkGraph, WorkNode,
    WorkNodeKind,
};
use serde_json::{Value, json};

#[path = "../support/board_send_load.rs"]
mod board_send_load;
use crate::common;
use crate::settings_rows;

use common::{ServeIo, response_ceiling, send_line};
use hylla_test_support::rows::open_sql;

const CHANNEL_METHOD: &str = "notifications/claude/channel";
const CARD: &str = "c-board";
const TITLE: &str = "channel card";
/// The channel author, and the board's one default recipient.
const ASKER: &str = "orch";
/// Who the person's writes are written as.
const PERSON: &str = "developer";
const INTERVAL_MS: u64 = 50;
/// A column every `settings.db` declares from its first migration.
const COLUMN: &str = "backlog";

struct Fixture {
    _dir: tempfile::TempDir,
    data_dir: PathBuf,
    work_db: Utf8PathBuf,
}

impl Fixture {
    /// A data root holding the embedding route, the channel's cadence row and
    /// the channel author as the board's default recipient.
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

    /// A SEPARATE handle on `work.db`, as the desktop app holds one: what it
    /// writes stores each writer's id.
    async fn work(&self) -> WorkGraph {
        WorkGraph::open_at(&self.work_db, &self.cascade())
            .await
            .expect("open work graph")
            .with_author_ids(self.settings().await)
    }

    /// A handle on `settings.db` opened as every Hylla host opens it, under
    /// the declared lock budget: the serves under test write the same file,
    /// so meeting one mid-write is contention to wait out, not a failure.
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

    /// The person's comment on `card`, through the write core every host
    /// uses; answers the comment's id.
    async fn comment(&self, card: &str, key: &str, text: &str, to: &[&str]) -> String {
        let work = self.work().await;
        let card_id = work
            .id_for(WorkNodeKind::Card, card)
            .expect("card id")
            .to_string();
        card_comment(
            &work,
            &self.settings().await,
            &author(PERSON),
            CardCommentRequest {
                card_id,
                key: key.to_owned(),
                text: text.to_owned(),
                to: Some(names(to)),
                attachments: Vec::new(),
                markups: Vec::new(),
                label: None,
                links: Vec::new(),
            },
        )
        .await
        .expect("the person's comment")
        .node_id
    }
}

fn author(name: &str) -> Author {
    Author::new(name).expect("author")
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

/// A card the channel author made for itself, addressed to no one.
async fn card(work: &WorkGraph, key: &str) -> WorkNode {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author: author(ASKER),
            title: TITLE.to_owned(),
            column: COLUMN.to_owned(),
            body: String::new(),
            to: Vec::new(),
        },
        &DeclaredColumns::new([COLUMN]).expect("columns"),
    )
    .await
    .expect("card")
}

/// Every `(recipient, stage)` recorded on `item`, in the order written.
async fn receipts(work: &WorkGraph, item: &str) -> Vec<(String, ReceiptStage)> {
    let id = hylla_fe_api::parse_node_id(item).expect("item id");
    work.receipts_of(std::slice::from_ref(&id))
        .await
        .expect("receipts")
        .remove(&id)
        .unwrap_or_default()
        .into_iter()
        .map(|r| (r.to, r.stage))
        .collect()
}

/// Waits until `item` carries a `stage` receipt from the channel author. The
/// serve writes `delivered` just after the send, so the event can reach the
/// test before the row does; the wait ends on the row, bounded by the same
/// backstop every serve response is.
async fn await_receipt(work: &WorkGraph, item: &str, stage: ReceiptStage) {
    await_receipt_by(work, item, ASKER, stage).await;
}

/// As [`await_receipt`], for `who`'s receipt. A serve records delivery only
/// after the client has the event, so a serve ended at once may not have
/// recorded it yet.
async fn await_receipt_by(work: &WorkGraph, item: &str, who: &str, stage: ReceiptStage) {
    let started = Instant::now();
    let want = (who.to_owned(), stage);
    loop {
        if receipts(work, item).await.contains(&want) {
            return;
        }
        assert!(
            started.elapsed() < response_ceiling(),
            "no {stage:?} receipt on {item} within {:?}",
            response_ceiling()
        );
        tokio::time::sleep(Duration::from_millis(INTERVAL_MS)).await;
    }
}

struct Serve {
    child: Child,
    stdin: Option<ChildStdin>,
    io: ServeIo,
    next_id: u64,
}

impl Serve {
    /// `hylla serve`, watching for `ASKER` when `channel` is set.
    fn spawn(data_dir: &Path, channel: bool) -> Self {
        let mut command = settings_rows::hylla(data_dir);
        command.arg("serve");
        if channel {
            command.args(["--board-channel", ASKER]);
        }
        Self::spawn_command(command)
    }

    /// `hylla serve`, watching for `session`.
    fn spawn_as(data_dir: &Path, session: &str) -> Self {
        let mut command = settings_rows::hylla(data_dir);
        command.args(["serve", "--board-channel", session]);
        Self::spawn_command(command)
    }

    /// `hylla serve` behind the gate built into `hylla`, the way a minted `.mcp.json` entry
    /// launches it: `record` is a persisted mint record naming that serve as its upstream. The
    /// gate runs with an EMPTY `PATH`, so no separate `lagom` can stand in for it.
    /// `digest` is the record's SHA-256, which the entry carries and the gate checks at start.
    fn spawn_behind_gate(record: &Path, digest: &str, data_dir: &Path, no_path: &Path) -> Self {
        let mut command = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"));
        command.env("HYLLA_DATA_DIR", data_dir).env("PATH", no_path);
        command.args([
            hylla_harness::GATE_SUBCOMMAND,
            hylla_harness::GATE_ACTION,
            "--record",
            record.to_str().expect("utf8"),
            "--sha256",
            digest,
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
        Self {
            child,
            stdin,
            io,
            next_id: 2,
        }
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

    /// Calls `tool` and returns its response. A channel event in between is a
    /// failure: each test calls only once nothing is due.
    fn call(&mut self, tool: &str, arguments: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": tool, "arguments": arguments},
        }));
        let msg = self.recv();
        assert_eq!(msg["id"], json!(id), "{msg}");
        msg
    }

    /// `hylla_card_ack` for `item` on `card`.
    fn ack(&mut self, card: &str, item: &str) -> Value {
        self.call("hylla_card_ack", json!({"card_key": card, "item_id": item}))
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

fn assert_comment_event(event: &Value, item: &str, text: &str) {
    assert_eq!(event["meta"]["kind"], json!("comment"), "{event}");
    assert_eq!(event["meta"]["card_id"], json!(CARD), "{event}");
    assert_eq!(event["meta"]["item_id"], json!(item), "{event}");
    assert_eq!(event["meta"]["to"], json!(ASKER), "{event}");
    assert_eq!(
        event["content"],
        json!(format!("{PERSON} commented on {CARD} \"{TITLE}\":\n{text}")),
        "{event}"
    );
}

/// A minted `.mcp.json` entry routes hylla through the gate built into
/// `hylla`, whose own probe initialises the serve before the session does.
/// With items already waiting and a 50 ms poll, the serve may notify while
/// that probe waits for its replies: twenty times over, the capability, every
/// waiting event and every ack still cross the gate.
#[tokio::test(flavor = "multi_thread")]
async fn through_the_gate_waiting_items_arrive_and_are_acknowledged_every_time() {
    const RUNS: usize = 20;
    const BACKLOG: usize = 3;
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
    let record_bytes = serde_json::to_vec(&record).expect("record serializes");
    let sha = hylla_harness::RecordDigest::of(&record_bytes).to_string();
    std::fs::write(&record_path, &record_bytes).expect("write the mint record");
    let no_path = fixture.data_dir.with_file_name("empty-path");
    std::fs::create_dir_all(&no_path).expect("create the empty PATH dir");
    let work = fixture.work().await;
    card(&work, CARD).await;

    for run in 0..RUNS {
        let mut waiting = Vec::new();
        for n in 0..BACKLOG {
            let text = format!("run {run:02} item {n}");
            let key = format!("r{run:02}-{n}");
            waiting.push((fixture.comment(CARD, &key, &text, &[ASKER]).await, text));
        }
        let mut serve = Serve::spawn_behind_gate(&record_path, &sha, &fixture.data_dir, &no_path);
        let init = serve.initialize();
        assert_eq!(
            init["capabilities"]["experimental"]["claude/channel"],
            json!({}),
            "run {run}: {init}"
        );
        for (item, text) in &waiting {
            assert_comment_event(&serve.next_event(), item, text);
        }
        for (item, _) in &waiting {
            await_receipt(&work, item, ReceiptStage::Delivered).await;
            let acked = serve.ack(CARD, item);
            assert_eq!(
                acked["result"]["structuredContent"]["written"],
                json!(true),
                "run {run}: {acked}"
            );
            assert_eq!(
                receipts(&work, item).await.last(),
                Some(&(ASKER.to_owned(), ReceiptStage::Received)),
                "run {run}"
            );
        }
        let rest = serve.finish();
        assert!(
            channel_events(&rest).is_empty(),
            "run {run}: stray events: {rest:?}"
        );
    }
}

/// A client that keeps the serve's stdin open but no longer reads its stdout: what the serve
/// writes next fails, while what it is sent still arrives.
struct Unread {
    child: Child,
    stdin: ChildStdin,
    stderr: std::sync::Arc<std::sync::Mutex<String>>,
}

impl Unread {
    /// A `--board-channel` serve past its handshake, whose stdout the client has closed.
    fn spawn(data_dir: &Path) -> Self {
        use std::io::{BufRead as _, BufReader, Read as _};
        let mut child = settings_rows::hylla(data_dir)
            .args(["serve", "--board-channel", ASKER])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn hylla serve");
        let mut stdin = child.stdin.take().expect("stdin");
        let stdout = child.stdout.take().expect("stdout");
        let mut stderr_pipe = child.stderr.take().expect("stderr");
        let stderr = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let sink = std::sync::Arc::clone(&stderr);
        std::thread::spawn(move || {
            let mut chunk = [0_u8; 4096];
            while let Ok(read) = stderr_pipe.read(&mut chunk) {
                if read == 0 {
                    break;
                }
                sink.lock()
                    .expect("stderr sink")
                    .push_str(&String::from_utf8_lossy(&chunk[..read]));
            }
        });
        send_line(
            &mut stdin,
            &json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {
                    "protocolVersion": "2025-11-25",
                    "capabilities": {},
                    "clientInfo": {"name": "board-channel-test", "version": "0.1.0"},
                },
            }),
        );
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            let read = reader.read_line(&mut line);
            // The reader goes back with the line: dropping it is the client stopping reading.
            let _sent_back = tx.send((read.map(|_| line), reader));
        });
        let (line, reader) = rx
            .recv_timeout(response_ceiling())
            .expect("the serve answers initialize");
        let init: Value = serde_json::from_str(&line.expect("read stdout")).expect("JSON");
        assert_eq!(init["id"], json!(1), "{init}");
        send_line(
            &mut stdin,
            &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        );
        drop(reader);
        Self {
            child,
            stdin,
            stderr,
        }
    }

    /// Writes `msg` if the serve still reads; a serve that has already exited cannot.
    fn try_send(&mut self, msg: &Value) {
        use std::io::Write as _;
        let _ended_first = writeln!(self.stdin, "{msg}").and_then(|()| self.stdin.flush());
    }

    fn stderr(&self) -> String {
        self.stderr.lock().expect("stderr sink").clone()
    }

    /// The exit the serve reaches on its own, the client still holding stdin open.
    fn exit(&mut self) -> std::process::ExitStatus {
        let deadline = Instant::now() + response_ceiling();
        loop {
            if let Some(status) = self.child.try_wait().expect("poll hylla serve") {
                // The drain may still hold the last bytes the serve wrote.
                std::thread::sleep(Duration::from_millis(INTERVAL_MS));
                return status;
            }
            if Instant::now() >= deadline {
                // Best effort before the verdict: a child that just exited rejects the kill.
                let _ = self.child.kill();
                let _ = self.child.wait();
                panic!(
                    "the serve kept running with stdin open\n--- stderr ---\n{}",
                    self.stderr()
                );
            }
            std::thread::sleep(Duration::from_millis(INTERVAL_MS));
        }
    }
}

/// A client that stops reading the serve's stdout but keeps stdin open: the next board item
/// cannot be written, so the serve ends on its own, says why in one line, and frees its name.
/// The session then starts again under that name, and the item it lost arrives.
#[tokio::test(flavor = "multi_thread")]
async fn a_serve_that_cannot_write_its_channel_ends_loudly_and_frees_its_name() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work, CARD).await;

    let mut unread = Unread::spawn(&fixture.data_dir);
    let held = refused_serve(&fixture.data_dir, &["--board-channel", ASKER]);
    assert!(
        held.contains(&format!("--board-channel {ASKER} is already connected")),
        "{held}"
    );

    let lost = fixture
        .comment(CARD, "c-lost", "Are you there?", &[ASKER])
        .await;
    let deadline = Instant::now() + response_ceiling();
    while !unread
        .stderr()
        .contains("board channel could not send an event")
    {
        if unread.child.try_wait().expect("poll").is_some() || Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(INTERVAL_MS));
    }
    unread.try_send(&json!({
        "jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": {"name": "hylla_board_get", "arguments": {}},
    }));
    let status = unread.exit();
    let stderr = unread.stderr();
    assert!(
        !status.success(),
        "a serve that lost its channel exited clean\n{stderr}"
    );
    let errors: Vec<&str> = stderr
        .lines()
        .filter(|line| line.starts_with("error: "))
        .collect();
    assert_eq!(errors.len(), 1, "one line says why\n{stderr}");
    assert!(
        errors[0].contains("board channel could not send an event"),
        "{stderr}"
    );
    assert!(
        !receipts(&work, &lost)
            .await
            .contains(&(ASKER.to_owned(), ReceiptStage::Delivered)),
        "an item never written is not delivered"
    );

    let mut again = Serve::spawn(&fixture.data_dir, true);
    again.initialize();
    assert_comment_event(&again.next_event(), &lost, "Are you there?");
    drop(unread);
    again.finish();
}

/// Keeps diagnostic children owned through assertion failures as well as normal shutdown.
struct DiagnosticServe(Option<Serve>);

impl DiagnosticServe {
    fn command(binary: &Path, data_dir: &Path) -> Command {
        let mut command = settings_rows::fixture_command(binary);
        command.env("HYLLA_DATA_DIR", data_dir);
        command
    }

    fn spawn(binary: &Path, data_dir: &Path, session: Option<&str>) -> Self {
        let mut command = Self::command(binary, data_dir);
        command.arg("serve");
        if let Some(session) = session {
            command.args(["--board-channel", session]);
        }
        Self(Some(Serve::spawn_command(command)))
    }

    fn serve(&mut self) -> &mut Serve {
        self.0.as_mut().expect("diagnostic child owned")
    }

    fn finish(mut self) {
        let serve = self.serve();
        drop(serve.stdin.take());
        let deadline = Instant::now() + response_ceiling();
        while serve
            .child
            .try_wait()
            .expect("poll diagnostic child")
            .is_none()
        {
            assert!(Instant::now() < deadline, "diagnostic child did not stop");
            std::thread::sleep(Duration::from_millis(10));
        }
        let rest = self.0.take().expect("diagnostic child owned").finish();
        assert!(rest.is_empty(), "unexpected diagnostic output: {rest:?}");
    }
}

impl Drop for DiagnosticServe {
    fn drop(&mut self) {
        if let Some(mut serve) = self.0.take() {
            drop(serve.stdin.take());
            // Cleanup must also run while unwinding; an exited child may reject kill.
            let _ = serve.child.kill();
            let _ = serve.child.wait();
            serve.io.join();
        }
    }
}

impl Fixture {
    /// No process environment or external database supplies this synthetic template.
    async fn diagnostic_template(root: &Path, binary: &Path) -> Self {
        let mut dir = tempfile::Builder::new()
            .prefix("template-")
            .tempdir_in(root)
            .expect("diagnostic template root");
        dir.disable_cleanup(true);
        let data_dir = dir.path().join("state");
        std::fs::create_dir_all(&data_dir).expect("diagnostic template data");
        let fixture = Self {
            work_db: Utf8PathBuf::from_path_buf(data_dir.join("work.db")).expect("utf8"),
            data_dir,
            _dir: dir,
        };
        // Only the baseline executable may initialize the shared source schema.
        for (key, value) in [
            ("board.channel", json!({"poll_interval_ms": INTERVAL_MS})),
            (
                "board.recipients",
                json!({"default": [ASKER, "diagnostic-sink"]}),
            ),
        ] {
            let output = DiagnosticServe::command(binary, &fixture.data_dir)
                .args(["settings", "set", key, &value.to_string()])
                .output()
                .expect("baseline settings command");
            assert!(output.status.success(), "baseline settings: {output:?}");
        }
        let mut seed = DiagnosticServe::spawn(binary, &fixture.data_dir, None);
        seed.serve().initialize();
        for key in std::iter::once(CARD.to_owned()).chain((0..32).map(|n| format!("seed-{n:02}"))) {
            let made = seed.serve().call(
                "hylla_card_create",
                json!({
                    "card_id": key, "author": ASKER, "column": COLUMN,
                    "title": TITLE, "body": "Synthetic fixture card", "to": ["diagnostic-sink"],
                }),
            );
            assert!(made.get("error").is_none(), "{made}");
            assert!(
                made["result"]["structuredContent"]["card_id"].is_string(),
                "{made}"
            );
        }
        seed.finish();
        fixture
    }

    fn diagnostic_copy(&self, root: &Path, label: &str) -> Self {
        let mut dir = tempfile::Builder::new()
            .prefix(label)
            .tempdir_in(root)
            .expect("diagnostic copy root");
        dir.disable_cleanup(true);
        let data_dir = dir.path().join("state");
        std::fs::create_dir_all(&data_dir).expect("diagnostic copy data");
        for name in ["settings.db", "work.db", "audit.db", "hylla.db"] {
            let source = self.data_dir.join(name);
            assert!(source.is_file(), "template database missing: {source:?}");
            let conn = rusqlite::Connection::open_with_flags(
                &source,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .expect("open fixture template only");
            // VACUUM INTO includes committed WAL data without the optional backup feature.
            conn.execute(
                "VACUUM INTO ?1",
                [data_dir.join(name).to_str().expect("utf8")],
            )
            .expect("copy synthetic database through SQLite");
        }
        Self {
            work_db: Utf8PathBuf::from_path_buf(data_dir.join("work.db")).expect("utf8"),
            data_dir,
            _dir: dir,
        }
    }
}

/// A received and acknowledged sentinel proves each initialized watcher has actually polled.
async fn diagnostic_barrier(
    fixture: &Fixture,
    writer: &mut DiagnosticServe,
    serves: &mut [(String, DiagnosticServe)],
    phase: &str,
) {
    for (name, child) in serves {
        let made = writer.serve().call(
            "hylla_card_comment",
            json!({
                "card_key": CARD, "author": "diagnostic-writer",
                "body": format!("diagnostic barrier {phase}"), "to": [name.as_str()],
            }),
        );
        assert!(made.get("error").is_none(), "{made}");
        assert_ne!(made["result"]["isError"], json!(true), "{made}");
        let written = &made["result"]["structuredContent"];
        assert_eq!(written["card_id"], json!(CARD), "{made}");
        assert_eq!(written["kind"], WorkNodeKind::Comment.as_str(), "{made}");
        let item = written["node_id"]
            .as_str()
            .unwrap_or_else(|| panic!("no barrier node id: {made}"));
        let event = child.serve().next_event();
        assert_eq!(event["meta"]["card_id"], json!(CARD), "{event}");
        assert_eq!(event["meta"]["item_id"], json!(item), "{event}");
        diagnostic_receipt(fixture, item, name, ReceiptStage::Delivered).await;
        let ack = child.serve().ack(CARD, item);
        assert_eq!(
            ack["result"]["structuredContent"]["written"],
            json!(true),
            "{ack}"
        );
        diagnostic_receipt(fixture, item, name, ReceiptStage::Received).await;
    }
}

/// Read-only SQL keeps verification from installing the current adapter's schema.
async fn diagnostic_receipt(fixture: &Fixture, item: &str, who: &str, stage: ReceiptStage) {
    let conn = rusqlite::Connection::open_with_flags(
        fixture.work_db.as_std_path(),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .expect("read-only diagnostic receipts");
    let started = Instant::now();
    loop {
        let found: bool = conn.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM edges e JOIN nodes n ON n.node_id = e.from_id
             AND n.scope_kind = e.scope_kind AND n.artifact_id = e.artifact_id AND n.branch = e.branch
             WHERE e.to_id = ?1 AND e.relation_kind = 'receipt_of'
             AND {open_e} AND {open_n}
             AND json_extract(n.content, '$.receipt.to') = ?2
             AND json_extract(n.content, '$.receipt.stage') = ?3)", open_e = open_sql("e."), open_n = open_sql("n.")),
            rusqlite::params![item, who, stage.as_str()], |row| row.get(0),
        ).expect("read receipt without schema initialization");
        if found {
            return;
        }
        assert!(
            started.elapsed() < response_ceiling(),
            "no {stage:?} receipt for {who} on {item}"
        );
        tokio::time::sleep(Duration::from_millis(INTERVAL_MS)).await;
    }
}

/// Compares every stored value, including UUIDs, without depending on physical SQLite pages.
fn diagnostic_rows(data_dir: &Path) -> Vec<(String, Vec<String>)> {
    let mut snapshot = Vec::new();
    for db in ["settings.db", "work.db", "audit.db", "hylla.db"] {
        let conn = rusqlite::Connection::open_with_flags(
            data_dir.join(db),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .expect("open synthetic database only");
        let tables: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")
            .expect("tables")
            .query_map([], |row| row.get(0))
            .expect("table rows")
            .collect::<Result<_, _>>()
            .expect("table names");
        for table in tables {
            let sql = format!("SELECT * FROM \"{}\"", table.replace('"', "\"\""));
            let mut statement = conn.prepare(&sql).expect("read stored table");
            let columns = statement.column_count();
            let mut rows: Vec<String> = statement
                .query_map([], |row| {
                    let values = (0..columns)
                        .map(|n| row.get_ref(n).map(|v| format!("{v:?}")))
                        .collect::<Result<Vec<_>, _>>()?;
                    Ok(format!("{values:?}"))
                })
                .expect("stored rows")
                .collect::<Result<_, _>>()
                .expect("stored values");
            rows.sort();
            snapshot.push((format!("{db}/{table}"), rows));
        }
    }
    snapshot
}

/// Explicit stress diagnostic, not a production workload or a statistical benchmark.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "explicit diagnostic: baseline/current real writers, copied synthetic DBs, 0/8 watchers"]
async fn diagnostic_card_and_claim_latency_with_zero_and_eight_idle_serves() {
    // A small fixed sample bounds the explicit probe's writes and retained evidence, not product work.
    const SAMPLES: usize = 24;
    const ARTIFACT: &str = "diagnostic/synthetic";
    let root = std::env::var_os("HYLLA_TEST_DIAGNOSTIC_DIR")
        .map(std::path::PathBuf::from)
        .expect("declare HYLLA_TEST_DIAGNOSTIC_DIR for retained diagnostic evidence");
    assert!(
        root.is_absolute(),
        "diagnostic evidence root must be absolute"
    );
    std::fs::create_dir_all(&root).expect("declared diagnostic evidence root");
    let root = root.as_path();
    let baseline = root.join("hylla-baseline-0d5fa01b3");
    let current = Path::new(env!("CARGO_BIN_EXE_hylla"));
    assert!(baseline.is_file(), "baseline binary missing: {baseline:?}");
    let template = Fixture::diagnostic_template(root, &baseline).await;
    let pristine = diagnostic_rows(&template.data_dir);
    for (table, rows) in &pristine {
        eprintln!(
            "servepoll template={} table={table} rows={}",
            template.data_dir.display(),
            rows.len()
        );
    }
    eprintln!(
        "servepoll order=baseline:0,8;current:0,8 samples={SAMPLES} cadence_ms={INTERVAL_MS}; \
        binary retries=unobserved; claim/release=current implementation; fixed order, no statistical claim"
    );
    for (label, binary) in [("baseline", baseline.as_path()), ("current", current)] {
        for idle in [0, 8] {
            let fixture = template.diagnostic_copy(root, &format!("{label}-{idle}-"));
            assert_eq!(
                diagnostic_rows(&fixture.data_dir),
                pristine,
                "pristine logical rows and IDs"
            );
            eprintln!(
                "servepoll binary={label} path={} idle={idle} data={} pristine_rows_equal=true",
                binary.display(),
                fixture.data_dir.display()
            );
            let mut writer = DiagnosticServe::spawn(binary, &fixture.data_dir, None);
            writer.serve().initialize();
            let mut serves = Vec::new();
            for n in 0..idle {
                let name = format!("diagnostic-idle-{n}");
                serves.push((
                    name.clone(),
                    DiagnosticServe::spawn(binary, &fixture.data_dir, Some(&name)),
                ));
                let init = serves.last_mut().expect("child").1.serve().initialize();
                assert_eq!(
                    init["capabilities"]["experimental"]["claude/channel"],
                    json!({})
                );
            }
            diagnostic_barrier(&fixture, &mut writer, &mut serves, "ready").await;
            let mut pace = tokio::time::interval(Duration::from_millis(INTERVAL_MS));
            pace.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            for sample in 0..SAMPLES {
                pace.tick().await;
                let key = format!("measured-{sample:02}");
                let started = Instant::now();
                let made = writer.serve().call("hylla_card_create", json!({
                    "card_id": key, "author": "diagnostic-writer", "column": COLUMN,
                    "title": "Synthetic measured card", "body": "Fixture-owned diagnostic write",
                    "to": ["diagnostic-sink"],
                }));
                let card_us = started.elapsed().as_micros();
                assert!(made.get("error").is_none(), "{made}");
                assert_ne!(made["result"]["isError"], json!(true), "{made}");
                let written = &made["result"]["structuredContent"];
                assert_eq!(written["card_id"], json!(key), "{made}");
                assert_eq!(written["key"], json!(key), "{made}");
                assert_eq!(written["kind"], WorkNodeKind::Card.as_str(), "{made}");
                // The card key names the user-facing card; SQL stores the canonical node id.
                let id = written["node_id"]
                    .as_str()
                    .unwrap_or_else(|| panic!("no card node id: {made}"));
                let conn = rusqlite::Connection::open_with_flags(
                    fixture.work_db.as_std_path(),
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
                )
                .expect("read-only measured card verification");
                let (kind, content): (String, String) = conn
                    .query_row(
                        &format!(
                            "SELECT kind, content FROM nodes WHERE node_id = ?1 AND {open}",
                            open = open_sql("")
                        ),
                        [id],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .expect("measured card persisted");
                let row: Value = serde_json::from_str(&content).expect("stored payload");
                assert_eq!(kind, WorkNodeKind::Card.as_str());
                assert_eq!(row["body"], "Fixture-owned diagnostic write");
                assert_eq!(row["title"], "Synthetic measured card");
                assert_eq!(row["author"], "diagnostic-writer");
                assert_eq!(row["to"], json!(["diagnostic-sink"]));
                eprintln!(
                    "servepoll binary={label} idle={idle} sample={sample:02} card_key={key} node_id={id} \
                    binary_card_us={card_us} binary_retries=unobserved"
                );
            }
            diagnostic_barrier(&fixture, &mut writer, &mut serves, "finished").await;
            for (_, child) in serves {
                child.finish();
            }
            writer.finish();
            for (table, rows) in diagnostic_rows(&fixture.data_dir) {
                eprintln!(
                    "servepoll final binary={label} idle={idle} table={table} rows={}",
                    rows.len()
                );
            }
        }
    }
    // Every binary-write condition is closed before current adapters open independent copies.
    for (label, binary) in [("baseline", baseline.as_path()), ("current", current)] {
        for idle in [0, 8] {
            let fixture =
                template.diagnostic_copy(root, &format!("current-observer-{label}-{idle}-"));
            assert_eq!(
                diagnostic_rows(&fixture.data_dir),
                pristine,
                "observer source rows"
            );
            let settings = fixture.settings().await;
            let work = fixture.work().await;
            let mut writer = DiagnosticServe::spawn(binary, &fixture.data_dir, None);
            writer.serve().initialize();
            let mut serves = Vec::new();
            for n in 0..idle {
                let name = format!("diagnostic-idle-{n}");
                let mut child = DiagnosticServe::spawn(binary, &fixture.data_dir, Some(&name));
                let init = child.serve().initialize();
                assert_eq!(
                    init["capabilities"]["experimental"]["claude/channel"],
                    json!({})
                );
                serves.push((name, child));
            }
            diagnostic_barrier(&fixture, &mut writer, &mut serves, "ready").await;
            eprintln!(
                "servepoll current_observer data={} watcher_binary={label} path={} idle={idle}; \
                schema=current, not a baseline binary-write measurement",
                fixture.data_dir.display(),
                binary.display()
            );
            let caller = hylla_settings::ClaimCaller::new("diagnostic-writer").expect("caller");
            let lease = std::num::NonZeroU64::new(60_000).expect("lease");
            let mut pace = tokio::time::interval(Duration::from_millis(INTERVAL_MS));
            pace.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            for sample in 0..SAMPLES {
                pace.tick().await;
                // These counters observe only these handles, never either binary process.
                let work_before = work
                    .lock_retry_snapshot()
                    .expect("file-backed work observer");
                let settings_before = settings.lock_retry_snapshot();
                let started = Instant::now();
                let inprocess = card_create(
                    &work,
                    &settings,
                    &author("diagnostic-writer"),
                    CardCreateRequest {
                        key: format!("inprocess-{sample:02}"),
                        title: "Separate current counter sample".to_owned(),
                        body: "Not a binary write measurement".to_owned(),
                        column: COLUMN.to_owned(),
                        to: Some(names(&["diagnostic-sink"])),
                        attachments: Vec::new(),
                        links: Vec::new(),
                    },
                )
                .await;
                let inprocess_us = started.elapsed().as_micros();
                let work_after = work
                    .lock_retry_snapshot()
                    .expect("file-backed work observer");
                let settings_after = settings.lock_retry_snapshot();
                let inprocess = inprocess.expect("current in-process card sample");
                let stored = work
                    .node(&hylla_fe_api::parse_node_id(&inprocess.card_id).expect("id"))
                    .await
                    .expect("counter sample persisted");
                assert_eq!(stored.body, "Not a binary write measurement");
                eprintln!(
                    "servepoll current_inprocess idle={idle} watcher_binary={label} sample={sample:02} \
                    card_us={inprocess_us} work_before={work_before:?} work_after={work_after:?} \
                    settings_before={settings_before:?} settings_after={settings_after:?}"
                );

                let members = vec![format!("synthetic-node-{sample:02}")];
                let now = i64::try_from(sample).expect("sample time");
                let claim_counters_before = settings.lock_retry_snapshot();
                let started = Instant::now();
                let claimed = settings
                    .enrichment_claim_unit(ARTIFACT, "main", &caller, &members, now, lease)
                    .await;
                let claim_us = started.elapsed().as_micros();
                let claim_counters_after = settings.lock_retry_snapshot();
                assert_eq!(claimed.expect("claim write"), Some(now + 60_000));
                let held = settings
                    .enrichment_claim_holder(ARTIFACT, "main", &members[0], now)
                    .await
                    .expect("read claimed row")
                    .expect("claim persisted");
                assert_eq!(held.node_id, members[0]);
                assert_eq!(held.caller, caller.as_str());
                assert_eq!(held.expires_at_ms, now + 60_000);
                let release_counters_before = settings.lock_retry_snapshot();
                let started = Instant::now();
                let released = settings
                    .enrichment_claim_release(ARTIFACT, "main", &members[0], Some(&caller))
                    .await;
                let release_us = started.elapsed().as_micros();
                let release_counters_after = settings.lock_retry_snapshot();
                assert!(released.expect("release deleted a row"));
                eprintln!(
                    "servepoll current_claim watcher_binary={label} idle={idle} sample={sample:02} \
                    claim_us={claim_us} before={claim_counters_before:?} after={claim_counters_after:?}"
                );
                eprintln!(
                    "servepoll current_release watcher_binary={label} idle={idle} sample={sample:02} \
                    release_us={release_us} before={release_counters_before:?} after={release_counters_after:?}"
                );
                assert!(
                    settings
                        .enrichment_claim_holder(ARTIFACT, "main", &members[0], now)
                        .await
                        .expect("read released claim")
                        .is_none()
                );
            }
            diagnostic_barrier(&fixture, &mut writer, &mut serves, "finished").await;
            for (_, child) in serves {
                child.finish();
            }
            writer.finish();
            drop(work);
            drop(settings);
            for (table, rows) in diagnostic_rows(&fixture.data_dir) {
                eprintln!(
                    "servepoll final current_observer watcher_binary={label} idle={idle} table={table} rows={}",
                    rows.len()
                );
            }
        }
    }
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
