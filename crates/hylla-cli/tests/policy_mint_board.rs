//! `hylla policy mint` for a board session, driven through the real binary: a board-only
//! ceiling minted with no corpus pins, bound to one `--board-channel` name, and launched
//! exactly as the printed `mcpServers` entry says, through this binary's built-in gate with an
//! empty `PATH`.
//!
//! What a session sees is read from the gate's own `tools/list`; what it writes is read back
//! from the board; what it hears is the channel event on the gate's stdout.

use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_model::{
    ArtifactRef, ChangeSet, Node, NodeCore, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use hylla_work::{
    Author, DeclaredColumns, NewCard, NewWorkNode, WorkEdgeKind, WorkGraph, WorkNodeKind,
};
use serde_json::{Value, json};

mod common;
mod settings_rows;

use common::{ServeIo, response_ceiling, send_line};
use hylla_test_support::rows::open_sql;

const ARTIFACT: &str = "github.com/hylla-io/board-policy-fixture";
const BRANCH: &str = "main";
const CARD: &str = "kb-card";
const CHANNEL_METHOD: &str = "notifications/claude/channel";
/// lagom's refusal code for a call its projection does not allow.
const LAGOM_REFUSAL: i64 = -32001;

/// Every tool the shipped `builder` ceiling keeps.
const BUILDER: [&str; 21] = [
    "hylla_assignment_report",
    "hylla_board_agents",
    "hylla_board_available",
    "hylla_board_columns",
    "hylla_board_entry_get",
    "hylla_board_get",
    "hylla_board_next",
    "hylla_board_pending",
    "hylla_board_search",
    "hylla_card_ack",
    "hylla_card_ack_batch",
    "hylla_card_archive",
    "hylla_card_attach",
    "hylla_card_children",
    "hylla_card_comment",
    "hylla_card_create",
    "hylla_card_get",
    "hylla_card_history",
    "hylla_card_move",
    "hylla_card_outline",
    "hylla_question_ask",
];

/// A data root with one corpus node, one card, the channel's cadence row and an embedding
/// route, so `serve` starts with nothing off.
struct Fixture {
    dir: tempfile::TempDir,
}

impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let state = dir.path().join("state");
        std::fs::create_dir_all(&state).expect("state dir");
        let db = dir.path().join("hylla.sqlite3");
        settings_rows::declare_serve(
            &state,
            db.to_str().expect("utf8"),
            settings_rows::UNREACHABLE_EMBED_BASE_URL,
        );
        settings_rows::settings_set(&state, "board.channel", r#"{"poll_interval_ms":50}"#);
        settings_rows::settings_set(&state, "board.recipients", r#"{"default":["orch"]}"#);

        let storage = hylla_storage_sqlite::SqliteStorage::open_local(&db)
            .await
            .expect("open corpus");
        storage.ensure_schema().await.expect("schema");
        let artifact = ArtifactRef::new(ARTIFACT, BRANCH).expect("artifact ref");
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(artifact.clone()),
                evict_file_paths: Vec::new(),
                nodes: vec![Node {
                    core: NodeCore {
                        id: NodeIdBuilder::new(&artifact).segment("lib.rs").build(),
                        scope: Scope::Artifact(artifact),
                        kind: "code.Function".into(),
                        name: "lib.rs".into(),
                        locator: None,
                        content: None,
                        veracity: None,
                        embedding_rejected: false,
                        external_calls: Vec::new(),
                        split_label: None,
                        structural_only: false,
                    },
                    version: SnapshotWindow::open(Snapshot::committed(1).expect("band 1")),
                    enrichment: None,
                    position: None,
                }],
                edges: Vec::new(),
            })
            .await
            .expect("seed node");
        drop(storage);

        let fixture = Self { dir };
        fixture
            .work()
            .await
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Card,
                    key: CARD.to_owned(),
                    author: Author::new("developer").expect("author"),
                    body: "wire the builder".to_owned(),
                    to: Vec::new(),
                },
                &[],
            )
            .await
            .expect("card");
        fixture
    }

    fn data_dir(&self) -> PathBuf {
        self.dir.path().join("state")
    }

    async fn work(&self) -> WorkGraph {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
        WorkGraph::open_at(
            &Utf8PathBuf::from_path_buf(self.data_dir().join("work.db")).expect("utf8"),
            &cascade,
        )
        .await
        .expect("open work graph")
    }

    /// `hylla policy mint` with `args` after the subcommand, run as `program`.
    fn mint_as(&self, program: &Path, args: &[&str]) -> std::process::Output {
        settings_rows::command_without_login_shell(program)
            .env("HYLLA_DATA_DIR", self.data_dir())
            .args(["policy", "mint"])
            .args(args)
            .output()
            .expect("run hylla policy mint")
    }

    fn mint(&self, args: &[&str]) -> std::process::Output {
        self.mint_as(Path::new(env!("CARGO_BIN_EXE_hylla")), args)
    }

    /// The builder ceiling for `name`, on session `session`, as the launch kit mints it.
    fn mint_builder(&self, session: &str, name: &str) -> std::process::Output {
        self.mint(&builder_args(session, name))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plain_channel_serve_can_archive_another_authors_card() {
    let fixture = Fixture::new().await;
    fixture
        .work()
        .await
        .create_card(
            hylla_work::NewCard {
                key: "developer-owned".into(),
                author: Author::new(hylla_work::DEVELOPER).unwrap(),
                title: "Keep orchestrator reach".into(),
                column: "running".into(),
                body: "body".into(),
                to: Vec::new(),
            },
            &hylla_work::DeclaredColumns::new(["running"]).unwrap(),
        )
        .await
        .unwrap();
    let entry = json!({
        "command": env!("CARGO_BIN_EXE_hylla"),
        "args": ["serve", "--board-channel", "orch"],
        "env": {"HYLLA_DATA_DIR": fixture.data_dir().to_str().unwrap()},
    });
    let mut serve = Gated::spawn(&entry);
    serve.initialize();
    let invalid = serve.call(
        "hylla_card_archive",
        json!({"card_key": "developer-owned", "author": "orch", "archive_reach": "anything"}),
    );
    assert_eq!(invalid["result"]["isError"], true, "{invalid}");
    assert!(
        invalid["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("unknown variant `anything`, expected `own`"),
        "{invalid}"
    );
    let archived = serve.call(
        "hylla_card_archive",
        json!({"card_key": "developer-owned", "author": "orch"}),
    );
    assert!(archived.get("error").is_none(), "{archived}");
    assert_ne!(archived["result"]["isError"], json!(true), "{archived}");
    let read = serve.call("hylla_card_get", json!({"card_id": "developer-owned"}));
    assert_eq!(
        read["result"]["structuredContent"]["archived"], true,
        "{read}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_minted_channel_refuses_a_same_name_card_with_another_stored_id() {
    let fixture = Fixture::new().await;
    let entry = entry_of(&fixture.mint_builder("identity-run", "builder-identity"));
    fixture
        .work()
        .await
        .create_card(
            hylla_work::NewCard {
                key: "another-identity".into(),
                author: Author::new("builder-identity")
                    .unwrap()
                    .with_id("another-id"),
                title: "Same name, another identity".into(),
                column: "running".into(),
                body: "body".into(),
                to: Vec::new(),
            },
            &hylla_work::DeclaredColumns::new(["running"]).unwrap(),
        )
        .await
        .unwrap();
    let mut serve = Gated::spawn(&entry);
    serve.initialize();
    let archived = serve.call(
        "hylla_card_archive",
        json!({"card_key": "another-identity"}),
    );
    assert_eq!(
        archived["error"]["data"]["hylla_error"], "archive-not-owned",
        "stored identity must win over a matching name: {archived}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn moving_a_foreign_card_does_not_transfer_archive_ownership() {
    let fixture = Fixture::new().await;
    let entry = entry_of(&fixture.mint_builder("creator-run", "builder-creator"));
    fixture
        .work()
        .await
        .create_card(
            hylla_work::NewCard {
                key: "developer-created".into(),
                author: Author::new(hylla_work::DEVELOPER).unwrap(),
                title: "Creator keeps ownership".into(),
                column: "ready".into(),
                body: "body".into(),
                to: Vec::new(),
            },
            &hylla_work::DeclaredColumns::new(["ready", "running"]).unwrap(),
        )
        .await
        .unwrap();
    let mut serve = Gated::spawn(&entry);
    serve.initialize();
    let moved = serve.call(
        "hylla_card_move",
        json!({"card_key": "developer-created", "column": "running"}),
    );
    assert!(moved.get("error").is_none(), "{moved}");
    assert_ne!(moved["result"]["isError"], json!(true), "{moved}");
    assert_eq!(
        moved["result"]["structuredContent"]["author"], "builder-creator",
        "{moved}"
    );
    let archived = serve.call(
        "hylla_card_archive",
        json!({"card_key": "developer-created"}),
    );
    assert_eq!(
        archived["error"]["data"]["hylla_error"], "archive-not-owned",
        "moving another creator's card must not grant archive reach: {archived}"
    );
    let read = serve.call("hylla_card_get", json!({"card_id": "developer-created"}));
    assert_eq!(
        read["result"]["structuredContent"]["column"], "running",
        "{read}"
    );
    assert_eq!(
        read["result"]["structuredContent"]["archived"], false,
        "{read}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn declared_own_reach_also_refuses_foreign_unarchive() {
    let fixture = Fixture::new().await;
    let work = fixture.work().await;
    let card = work
        .create_card(
            hylla_work::NewCard {
                key: "foreign-archived".into(),
                author: Author::new(hylla_work::DEVELOPER).unwrap(),
                title: "Foreign archived card".into(),
                column: "running".into(),
                body: "body".into(),
                to: Vec::new(),
            },
            &hylla_work::DeclaredColumns::new(["running"]).unwrap(),
        )
        .await
        .unwrap();
    work.archive_card(&card, Author::new(hylla_work::DEVELOPER).unwrap())
        .await
        .unwrap();
    settings_rows::settings_set(
        &fixture.data_dir(),
        "lagom.policy.restore-own",
        r#"{"lagom_policy":1,"default_presence":"drop","tools":{"hylla_card_unarchive":{"presence":"keep","args":{"archive_reach":{"pin":"own"}}}}}"#,
    );
    let entry = entry_of(&fixture.mint(&[
        "--ceiling",
        "restore-own",
        "--board-channel",
        "builder-restore",
        "--card-scope",
        "free",
        "--serve",
        "unbound",
    ]));
    let mut serve = Gated::spawn(&entry);
    serve.initialize();
    let restored = serve.call(
        "hylla_card_unarchive",
        json!({"card_key": "foreign-archived"}),
    );
    assert_eq!(
        restored["error"]["data"]["hylla_error"], "archive-not-owned",
        "{restored}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_contributor_restores_its_own_card_after_orch_moves_it() {
    let fixture = Fixture::new().await;
    settings_rows::settings_set(
        &fixture.data_dir(),
        "lagom.policy.restore-own",
        r#"{"lagom_policy":1,"default_presence":"drop","tools":{"hylla_card_unarchive":{"presence":"keep","args":{"archive_reach":{"pin":"own"}}}}}"#,
    );
    let entry = entry_of(&fixture.mint(&[
        "--ceiling",
        "restore-own",
        "--board-channel",
        "builder-restore-own",
        "--card-scope",
        "free",
        "--serve",
        "unbound",
    ]));
    let work = fixture.work().await;
    let settings = hylla_settings::SettingsDb::open(
        Utf8PathBuf::from_path_buf(fixture.data_dir().join("settings.db")).unwrap(),
    )
    .await
    .unwrap();
    let names = settings.board_names().await.unwrap();
    work.create_card(
        hylla_work::NewCard {
            key: "restore-created".into(),
            author: Author::new("builder-restore-own")
                .unwrap()
                .with_id(names.id_of("builder-restore-own").expect("minted identity")),
            title: "Restore creator reach".into(),
            column: "running".into(),
            body: "body".into(),
            to: Vec::new(),
        },
        &hylla_work::DeclaredColumns::new(["running"]).unwrap(),
    )
    .await
    .unwrap();
    let orch_entry = json!({
        "command": env!("CARGO_BIN_EXE_hylla"),
        "args": ["serve", "--board-channel", "orch"],
        "env": {"HYLLA_DATA_DIR": fixture.data_dir().to_str().unwrap()},
    });
    {
        let mut orch = Gated::spawn(&orch_entry);
        orch.initialize();
        for (tool, args) in [
            (
                "hylla_card_move",
                json!({"card_key": "restore-created", "author": "orch", "column": "ready"}),
            ),
            (
                "hylla_card_archive",
                json!({"card_key": "restore-created", "author": "orch"}),
            ),
        ] {
            let result = orch.call(tool, args);
            assert!(result.get("error").is_none(), "{result}");
            assert_ne!(result["result"]["isError"], json!(true), "{result}");
            assert_eq!(
                result["result"]["structuredContent"]["author"], "orch",
                "{result}"
            );
        }
    }
    let mut contributor = Gated::spawn(&entry);
    contributor.initialize();
    let restored = contributor.call(
        "hylla_card_unarchive",
        json!({"card_key": "restore-created"}),
    );
    assert!(restored.get("error").is_none(), "{restored}");
    assert_ne!(restored["result"]["isError"], json!(true), "{restored}");
    assert_eq!(
        restored["result"]["structuredContent"]["archived"], false,
        "{restored}"
    );
    assert_eq!(
        restored["result"]["structuredContent"]["column"], "ready",
        "{restored}"
    );
    assert_eq!(
        restored["result"]["structuredContent"]["author"], "builder-restore-own",
        "{restored}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn own_archive_reach_refuses_nested_batch_ceilings() {
    let fixture = Fixture::new().await;
    for batch in ["hylla_board_batch", "hylla_card_batch"] {
        let document = json!({
            "lagom_policy": 1,
            "default_presence": "drop",
            "tools": {
                "hylla_card_archive": {"presence": "keep", "args": {"archive_reach": {"pin": "own"}}},
                batch: {"presence": "keep"},
            },
        });
        settings_rows::settings_set(
            &fixture.data_dir(),
            "lagom.policy.batch-own",
            &document.to_string(),
        );
        let stderr = refused(&fixture.mint(&[
            "--ceiling",
            "batch-own",
            "--board-channel",
            "builder-batch",
            "--card-scope",
            "free",
            "--serve",
            "unbound",
        ]));
        assert!(
            stderr.contains(batch) && stderr.contains("archive_reach own"),
            "{stderr}"
        );
    }
}

fn builder_args<'a>(session: &'a str, name: &'a str) -> Vec<&'a str> {
    vec![
        "--ceiling",
        "builder",
        "--board-channel",
        name,
        "--card-scope",
        "free",
        "--serve",
        "unbound",
        "--session",
        session,
    ]
}

fn stderr_of(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// The printed `mcpServers.hylla` entry of a successful mint.
fn entry_of(out: &std::process::Output) -> Value {
    let stderr = stderr_of(out);
    assert!(out.status.success(), "mint failed: {stderr}");
    let printed: Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("stdout is not the JSON entry alone ({e}): {stderr}"));
    printed["mcpServers"]["hylla"].clone()
}

/// A refused mint: non-zero, nothing on stdout, and its stderr.
fn refused(out: &std::process::Output) -> String {
    let stderr = stderr_of(out);
    assert!(!out.status.success(), "the mint must be refused: {stderr}");
    assert!(out.stdout.is_empty(), "an entry was printed on refusal");
    stderr
}

fn record_path(entry: &Value) -> PathBuf {
    let args = entry["args"].as_array().expect("args");
    assert_eq!(args[..3], ["lagom-gate", "refire", "--record"], "{entry}");
    PathBuf::from(args[3].as_str().expect("record path"))
}

fn read_record(entry: &Value) -> Value {
    serde_json::from_slice(&std::fs::read(record_path(entry)).expect("the printed record exists"))
        .expect("record is JSON")
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .expect("array")
        .iter()
        .map(|a| a.as_str().expect("string").to_owned())
        .collect()
}

/// One session over a minted entry, launched as Claude Code would: the entry's command, args and
/// env, with an EMPTY `PATH`, so nothing but the binary the entry names can gate it.
struct Gated {
    child: Child,
    stdin: Option<ChildStdin>,
    io: Option<ServeIo>,
    next_id: u64,
    _no_path: tempfile::TempDir,
}

impl Drop for Gated {
    fn drop(&mut self) {
        drop(self.stdin.take());
        // Reaped so no gate or server outlives the test; its status carries nothing asserted.
        let _ = self.child.wait();
        if let Some(io) = self.io.take() {
            io.join();
        }
    }
}

impl Gated {
    fn spawn(entry: &Value) -> Self {
        let no_path = tempfile::tempdir().expect("an empty PATH dir");
        let declared: Vec<(String, String)> = entry["env"]
            .as_object()
            .expect("the entry names its data root")
            .iter()
            .map(|(k, v)| (k.clone(), v.as_str().expect("string value").to_owned()))
            .collect();
        let program = entry["command"].as_str().expect("command");
        let mut child = settings_rows::command_without_login_shell(program)
            .args(strings(&entry["args"]))
            .envs(declared)
            .env("PATH", no_path.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn the minted entry");
        let stdin = child.stdin.take();
        let io = ServeIo::attach(&mut child);
        Self {
            child,
            stdin,
            io: Some(io),
            next_id: 2,
            _no_path: no_path,
        }
    }

    fn send(&mut self, message: &Value) {
        send_line(self.stdin.as_mut().expect("stdin open"), message);
    }

    fn recv(&mut self) -> Value {
        self.io
            .as_ref()
            .expect("io attached")
            .recv_response(&mut self.child, response_ceiling())
    }

    /// Initializes and returns the `initialize` result.
    fn initialize(&mut self) -> Value {
        self.send(&json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "board-policy-test", "version": "0.1.0"},
            },
        }));
        let init = self.recv();
        self.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        init["result"].clone()
    }

    /// Sends `method` and returns its response, setting aside any channel event in between,
    /// and the tool list's change notice a column change sends a serve that is running.
    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let msg = self.recv();
            if msg["id"] == json!(id) {
                return msg;
            }
            if msg["method"] == json!("notifications/tools/list_changed") {
                continue;
            }
            assert_eq!(msg["method"], json!(CHANNEL_METHOD), "stray line: {msg}");
        }
    }

    fn call(&mut self, tool: &str, arguments: Value) -> Value {
        self.request("tools/call", json!({"name": tool, "arguments": arguments}))
    }

    /// The next channel event; any other line first is a failure.
    fn next_event(&mut self) -> Value {
        let msg = self.recv();
        assert_eq!(msg["method"], json!(CHANNEL_METHOD), "{msg}");
        msg["params"].clone()
    }
}

/// Whether `text` holds `word` with no word character on either side, so a name is not
/// found inside a longer one: `hidden_rows_withheld` is another field.
fn names_whole(text: &str, word: &str) -> bool {
    let in_a_word = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(word).any(|(at, _)| {
        !text[..at].chars().next_back().is_some_and(in_a_word)
            && !text[at + word.len()..]
                .chars()
                .next()
                .is_some_and(in_a_word)
    })
}

/// Every stored version of a row, as bytes, because a broken row reads as nothing else.
fn stored_versions(plain: &rusqlite::Connection, id: &str) -> Vec<(i64, Option<i64>, Vec<u8>)> {
    plain
        .prepare(
            "SELECT snapshot_start, snapshot_end, CAST(content AS BLOB) FROM nodes \
             WHERE node_id = ?1 ORDER BY snapshot_start",
        )
        .expect("a read")
        .query_map([id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .expect("a read")
        .collect::<Result<_, _>>()
        .expect("the row's versions")
}

fn is_lagom_refusal(answer: &Value, naming: &str) -> bool {
    answer["error"]["code"] == json!(LAGOM_REFUSAL)
        && answer["error"]["message"]
            .as_str()
            .is_some_and(|m| m.starts_with("rejected by lagom"))
        && answer.to_string().contains(naming)
}

/// The builder session sees exactly the builder set, a dropped tool is refused by the gate as
/// one it does not serve, and a comment naming another author is stored under the bound name.
#[tokio::test(flavor = "multi_thread")]
async fn a_builder_session_sees_its_set_and_writes_as_its_bound_name() {
    const NAME: &str = "builder-kb";
    let fixture = Fixture::new().await;
    let entry = entry_of(&fixture.mint_builder("kb-builder", NAME));
    let record = read_record(&entry);

    let upstream = strings(&record["resolved"]["upstream"]["args"]);
    assert_eq!(
        upstream,
        ["serve", "--board-channel", NAME],
        "the recorded upstream is the serve bound to the name"
    );
    let tools = &record["resolved"]["policy"]["tools"];
    assert_eq!(tools["hylla_card_comment"]["args"]["author"]["pin"], NAME);
    assert_eq!(tools["hylla_card_move"]["args"]["author"]["pin"], NAME);
    assert_eq!(tools["hylla_card_archive"]["args"]["author"]["pin"], NAME);
    assert_eq!(
        tools["hylla_card_get"]["args"]["card_id"], "passthrough",
        "free card reach is recorded on the card read: {}",
        tools["hylla_card_get"]
    );

    let mut session = Gated::spawn(&entry);
    let init = session.initialize();
    assert!(init.is_object(), "{init}");
    let listed = session.request("tools/list", json!({}));
    let offered = listed["result"]["tools"].as_array().expect("tools");
    let mut names: Vec<&str> = offered
        .iter()
        .map(|t| t["name"].as_str().expect("name"))
        .collect();
    names.sort_unstable();
    assert_eq!(names, BUILDER, "the session sees exactly the builder set");
    let comment = offered
        .iter()
        .find(|t| t["name"] == "hylla_card_comment")
        .expect("comment listed");
    let props = comment["inputSchema"]["properties"]
        .as_object()
        .expect("properties");
    for denied in [
        "hylla_card_unarchive",
        "hylla_card_delete",
        "hylla_board_batch",
        "hylla_card_batch",
    ] {
        assert!(!names.contains(&denied), "{denied} must stay dropped");
    }
    for hidden in ["author", "agent_id", "card_id"] {
        assert!(
            !props.contains_key(hidden),
            "hylla_card_comment advertises {hidden}"
        );
    }

    assert!(
        !props.contains_key("escalate"),
        "contributors cannot escalate"
    );
    assert!(props.contains_key("to"), "contributors must address orch");
    let escalation = session.call(
        "hylla_card_comment",
        json!({"card_key": CARD, "body": "forbidden escalation", "escalate": true, "to": ["orch"]}),
    );
    assert!(is_lagom_refusal(&escalation, "escalate"), "{escalation}");

    let dropped = session.call(
        "hylla_card_delete",
        json!({"card_key": CARD, "author": NAME}),
    );
    assert!(
        is_lagom_refusal(&dropped, "hylla_card_delete"),
        "a dropped tool must be refused by the gate: {dropped}"
    );
    let forged = session.call(
        "hylla_card_comment",
        json!({"card_key": CARD, "agent_id": "orch", "body": "forged", "notify": false}),
    );
    assert!(
        is_lagom_refusal(&forged, "agent_id"),
        "agent_id is not the session's to send: {forged}"
    );

    let wrote = session.call(
        "hylla_card_comment",
        json!({"card_key": CARD, "author": "orch", "body": "as builder", "to": ["orch"]}),
    );
    assert!(wrote.get("error").is_none(), "{wrote}");
    assert_ne!(wrote["result"]["isError"], json!(true), "{wrote}");

    let read = session.call(
        "hylla_card_get",
        json!({"card_id": CARD, "include_threads": true}),
    );
    assert!(read.get("error").is_none(), "{read}");
    let comments = read["result"]["structuredContent"]["comments"]
        .as_array()
        .expect("comments");
    let mine: Vec<&Value> = comments
        .iter()
        .filter(|c| c["body"] == "as builder")
        .collect();
    assert_eq!(mine.len(), 1, "{comments:?}");
    assert_eq!(
        mine[0]["author"], NAME,
        "stored under the bound name: {comments:?}"
    );
    assert!(
        !comments.iter().any(|c| c["body"] == "forged"),
        "the forged call never landed: {comments:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resumed_builder_reads_and_archives_its_own_handoff() {
    const NAME: &str = "builder-handoff";
    const HANDOFF: &str = "own-handoff";
    let fixture = Fixture::new().await;
    let work = fixture.work().await;
    work.create_card(
        hylla_work::NewCard {
            key: "developer-owned".to_owned(),
            author: Author::new("developer").expect("author"),
            title: "Developer card".to_owned(),
            column: "running".to_owned(),
            body: "Keep this card".to_owned(),
            to: Vec::new(),
        },
        &hylla_work::DeclaredColumns::new(["running"]).expect("columns"),
    )
    .await
    .expect("developer board card");
    let entry = entry_of(&fixture.mint_builder("handoff-run", NAME));
    {
        let mut session = Gated::spawn(&entry);
        session.initialize();
        let wrote = session.call(
            "hylla_card_create",
            json!({
                "card_id": HANDOFF, "author": "orch", "column": "running",
                "title": "HANDOFF: resume proof", "body": "Read then archive this owned handoff."
            }),
        );
        assert_ne!(wrote["result"]["isError"], json!(true), "{wrote}");
        assert!(wrote.get("error").is_none(), "{wrote}");
    }
    {
        let orch_entry = json!({
            "command": env!("CARGO_BIN_EXE_hylla"),
            "args": ["serve", "--board-channel", "orch"],
            "env": {"HYLLA_DATA_DIR": fixture.data_dir().to_str().unwrap()},
        });
        let mut orch = Gated::spawn(&orch_entry);
        orch.initialize();
        let moved = orch.call(
            "hylla_card_move",
            json!({"card_key": HANDOFF, "author": "orch", "column": "ready"}),
        );
        assert!(moved.get("error").is_none(), "{moved}");
        assert_ne!(moved["result"]["isError"], json!(true), "{moved}");
        assert_eq!(
            moved["result"]["structuredContent"]["author"], "orch",
            "{moved}"
        );
    }
    let mut resumed = Gated::spawn(&entry);
    resumed.initialize();
    let foreign = resumed.call(
        "hylla_card_archive",
        json!({"card_key": "developer-owned", "author": "developer"}),
    );
    assert_eq!(
        foreign["error"]["data"]["hylla_error"], "archive-not-owned",
        "developer card must be refused: {foreign}"
    );
    let foreign_read = resumed.call("hylla_card_get", json!({"card_id": "developer-owned"}));
    assert_eq!(
        foreign_read["result"]["structuredContent"]["author"], "developer",
        "{foreign_read}"
    );
    assert_eq!(
        foreign_read["result"]["structuredContent"]["archived"], false,
        "{foreign_read}"
    );
    let read = resumed.call("hylla_card_get", json!({"card_id": HANDOFF}));
    assert_eq!(
        read["result"]["structuredContent"]["author"], "orch",
        "{read}"
    );
    assert_eq!(
        read["result"]["structuredContent"]["archived"], false,
        "{read}"
    );
    let archived = resumed.call(
        "hylla_card_archive",
        json!({"card_key": HANDOFF, "author": "orch"}),
    );
    assert!(archived.get("error").is_none(), "{archived}");
    assert_ne!(archived["result"]["isError"], json!(true), "{archived}");
    assert_eq!(
        archived["result"]["structuredContent"]["author"], NAME,
        "{archived}"
    );
    let read = resumed.call("hylla_card_get", json!({"card_id": HANDOFF}));
    assert_eq!(
        read["result"]["structuredContent"]["archived"], true,
        "{read}"
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires HYLLA_POLICY_APP_BIN naming the lane-built app"]
async fn the_app_host_serves_the_board_gate_and_channel() {
    const NAME: &str = "builder-app-host";
    let app = std::env::var_os("HYLLA_POLICY_APP_BIN").expect("HYLLA_POLICY_APP_BIN is required");
    let app = std::fs::canonicalize(app).expect("lane app binary");
    let fixture = Fixture::new().await;
    let link = fixture.dir.path().join("hylla");
    std::os::unix::fs::symlink(&app, &link).expect("app CLI link");
    let entry = entry_of(&fixture.mint_as(&link, &builder_args("app-host", NAME)));
    assert_eq!(entry["command"], app.to_str().expect("utf8"));
    let mut session = Gated::spawn(&entry);
    let init = session.initialize();
    assert_eq!(
        init["capabilities"]["experimental"]["claude/channel"],
        json!({})
    );
    let list = session.request("tools/list", json!({}));
    let mut names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|tool| tool["name"].as_str().expect("name"))
        .collect();
    names.sort_unstable();
    assert_eq!(names, BUILDER);
    let wrote = session.call(
        "hylla_card_comment",
        json!({"card_key": CARD, "body": "app-host write", "author": "orch", "notify": false}),
    );
    assert!(wrote.get("error").is_none(), "{wrote}");
    let read = session.call(
        "hylla_card_get",
        json!({"card_id": CARD, "include_threads": true}),
    );
    let comments = read["result"]["structuredContent"]["comments"]
        .as_array()
        .expect("comments");
    assert!(
        comments
            .iter()
            .any(|comment| comment["body"] == "app-host write" && comment["author"] == NAME),
        "{read}"
    );
    let work = fixture.work().await;
    let card = work.id_for(WorkNodeKind::Card, CARD).expect("card");
    let item = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "app-host-event".to_owned(),
                author: Author::new("developer").expect("author"),
                body: "app host channel".to_owned(),
                to: vec![NAME.to_owned()],
            },
            &[(WorkEdgeKind::On, card)],
        )
        .await
        .expect("event");
    let event = session.next_event();
    assert_eq!(event["meta"]["item_id"], item.id.to_string());
    let ack = session.call(
        "hylla_card_ack",
        json!({"card_key": CARD, "item_id": item.id.to_string()}),
    );
    assert_eq!(ack["result"]["structuredContent"]["written"], true, "{ack}");
    assert_eq!(
        ack["result"]["structuredContent"]["recipient"], NAME,
        "{ack}"
    );
}

/// Through the gate, the session is offered the channel, an item addressed to the bound name
/// arrives as a channel event, and its ack through the gate is recorded.
#[tokio::test(flavor = "multi_thread")]
async fn a_minted_board_session_hears_its_channel_through_the_gate() {
    const NAME: &str = "builder-kc";
    let fixture = Fixture::new().await;
    let entry = entry_of(&fixture.mint_builder("kc-builder", NAME));
    let mut session = Gated::spawn(&entry);
    let init = session.initialize();
    assert_eq!(
        init["capabilities"]["experimental"]["claude/channel"],
        json!({}),
        "{init}"
    );

    let work = fixture.work().await;
    let card = work.id_for(WorkNodeKind::Card, CARD).expect("card id");
    let item = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "kc-for-builder".to_owned(),
                author: Author::new("developer").expect("author"),
                body: "over to you".to_owned(),
                to: vec![NAME.to_owned()],
            },
            &[(WorkEdgeKind::On, card)],
        )
        .await
        .expect("comment");
    let event = session.next_event();
    assert_eq!(
        event["meta"]["item_id"],
        json!(item.id.to_string()),
        "{event}"
    );
    assert_eq!(event["meta"]["to"], json!(NAME), "{event}");

    let acked = session.call(
        "hylla_card_ack",
        json!({"card_key": CARD, "item_id": item.id.to_string()}),
    );
    let ack = &acked["result"]["structuredContent"];
    assert_eq!(ack["written"], json!(true), "{acked}");
    assert_eq!(ack["recipient"], json!(NAME), "{acked}");
}

#[tokio::test(flavor = "multi_thread")]
async fn unsafe_explicit_run_ids_fail_at_the_session_boundary() {
    let fixture = Fixture::new().await;
    for name in [".", "..", "nested/run", "has space", "$(id)"] {
        let stderr = refused(&fixture.mint_builder(name, "builder-run-check"));
        assert!(
            stderr.contains("must be one path segment"),
            "{name:?}: {stderr}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_mint_registers_no_board_identity() {
    let fixture = Fixture::new().await;
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("defaults"));
    let declared = hylla_config::resolve_storage_write_contention(&cascade).expect("contention");
    let settings = hylla_settings::SettingsDb::open_with_lock_budget(
        Utf8PathBuf::from_path_buf(fixture.data_dir().join("settings.db")).expect("utf8"),
        hylla_settings::OpenLockBudget::from_declared(&declared).expect("budget"),
    )
    .await
    .expect("settings");
    let before = settings
        .board_identity("builder-refused")
        .await
        .expect("identity");
    assert!(before.is_none());
    let args = builder_args("refused-name", "builder-refused");
    let args: Vec<&str> = args
        .into_iter()
        .filter(|arg| !["--card-scope", "free"].contains(arg))
        .collect();
    refused(&fixture.mint(&args));
    assert!(
        settings
            .board_identity("builder-refused")
            .await
            .expect("identity")
            .is_none(),
        "a refused mint must leave no registered name"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_live_board_name_cannot_be_minted_again() {
    let fixture = Fixture::new().await;
    let entry = entry_of(&fixture.mint_builder("live-first", "builder-live"));
    let mut session = Gated::spawn(&entry);
    session.initialize();
    let out = fixture.mint_builder("live-second", "builder-live");
    let stderr = refused(&out);
    assert!(stderr.contains("builder-live"), "{stderr}");
}

/// A name an agent Hylla started holds in its record is minted, by its own spelling and by an
/// older name of it: a record is metadata, which the mint's claim does not read. Each mint binds
/// the current name, the name is registered, and the record still holds it. Fails when the mint
/// reads the agent records. Unix only: elsewhere no folder can be proven, so every claim refuses.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_name_an_agent_record_holds_is_minted() {
    let fixture = Fixture::new().await;
    let settings = hylla_settings::SettingsDb::open(
        Utf8PathBuf::from_path_buf(fixture.data_dir().join("settings.db")).expect("utf8"),
    )
    .await
    .expect("settings");
    settings
        .seed_default_board_aliases()
        .await
        .expect("aliases");
    assert_eq!(
        settings
            .board_names()
            .await
            .expect("names")
            .current("orchestrator"),
        "orch",
        "orchestrator is an older name of orch"
    );
    let declared = hylla_settings::AgentTypeDeclaration {
        name: "mint-test-holder".to_owned(),
        constitutions: Vec::new(),
        lagom_limit: "builder".to_owned(),
        profile: String::new(),
        prompt_parts: Vec::new(),
        skills: Vec::new(),
        naming_rule: "{type}-{n}".to_owned(),
        start_folder_rule: "a fresh folder".to_owned(),
        working_folder_rule: "a lent checkout".to_owned(),
        when_cut_off: hylla_settings::WhenCutOff::Offer,
        fresh_or_kept: hylla_settings::AgentTypeFreshOrKept::FollowBoard,
        model: String::new(),
    };
    let created = settings
        .agent_type_upsert(None, &declared.stated())
        .await
        .expect("a stored type");
    settings
        .agent_record_save(&hylla_settings::NewAgentRecord {
            short_id: hylla_settings::ShortId::parse("aaaaaa").expect("a short id"),
            name: "orch".to_owned(),
            type_id: created.id,
            terminal: None,
            start_folder: Utf8PathBuf::from("/agents/aaaaaa"),
            hylla_made_start_folder: true,
            working_folder: None,
            started_at: time::OffsetDateTime::now_utc(),
            host: None,
        })
        .await
        .expect("an agent holds orch");
    for (session, name) in [("held-own", "orch"), ("held-older", "orchestrator")] {
        let entry = entry_of(&fixture.mint_builder(session, name));
        assert_eq!(
            strings(&read_record(&entry)["resolved"]["upstream"]["args"]),
            ["serve", "--board-channel", "orch"],
            "{name}"
        );
    }
    assert!(
        settings
            .board_identity("orch")
            .await
            .expect("identity")
            .is_some(),
        "the mint registers the name"
    );
    assert!(
        settings
            .agent_record_holding_name("orch")
            .await
            .expect("records")
            .is_some(),
        "the record still holds orch"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_person_cannot_be_a_minted_board_session() {
    let fixture = Fixture::new().await;
    let stderr = refused(&fixture.mint_builder("person-name", "developer"));
    assert!(stderr.contains("developer"), "{stderr}");
}

/// A name the board cannot hold is refused before anything is claimed; an older name resolves to
/// the identity it means, and the refusal or note names both.
#[tokio::test(flavor = "multi_thread")]
async fn the_board_name_is_checked_at_mint() {
    let fixture = Fixture::new().await;
    let stderr = refused(&fixture.mint_builder("kd-bad", "Not A Name"));
    assert!(
        stderr.contains("Not A Name") && stderr.contains("--board-channel"),
        "the refusal names the flag and the name: {stderr}"
    );
    // Nothing was claimed: the same session name still mints.
    entry_of(&fixture.mint_builder("kd-bad", "builder-kd"));

    let out = fixture.mint_builder("kd-alias", "orchestrator");
    let entry = entry_of(&out);
    let stderr = stderr_of(&out);
    assert!(
        stderr.contains("orchestrator") && stderr.contains("orch"),
        "the note names the alias and the name it means: {stderr}"
    );
    assert_eq!(
        strings(&read_record(&entry)["resolved"]["upstream"]["args"]),
        ["serve", "--board-channel", "orch"],
        "the session is bound to the name the alias means"
    );
}

/// Corpus pins are demanded exactly when the ceiling keeps a corpus tool: refused on a board
/// ceiling, and demanded by one that reads the corpus.
#[tokio::test(flavor = "multi_thread")]
async fn corpus_pins_are_refused_where_unused_and_demanded_where_kept() {
    let fixture = Fixture::new().await;
    let mut args = builder_args("ke-corpus", "builder-ke");
    args.extend([
        "--artifact-id",
        ARTIFACT,
        "--branch",
        BRANCH,
        "--version-pin",
        "@LATEST",
    ]);
    let stderr = refused(&fixture.mint(&args));
    assert!(
        stderr.contains("keeps no tool that reads or writes the corpus"),
        "corpus pins on a board ceiling are refused: {stderr}"
    );

    let stderr = refused(&fixture.mint(&[
        "--ceiling",
        "concept",
        "--serve",
        "unbound",
        "--session",
        "ke-concept",
    ]));
    assert!(
        stderr.contains("binds no corpus") && stderr.contains("hylla_"),
        "a corpus ceiling without pins is refused naming a tool: {stderr}"
    );
}

/// Without `--card-scope free`, a kept card tool still needs a card pin, as before.
#[tokio::test(flavor = "multi_thread")]
async fn card_tools_without_free_card_scope_are_refused() {
    let fixture = Fixture::new().await;
    let stderr = refused(&fixture.mint(&[
        "--ceiling",
        "builder",
        "--board-channel",
        "builder-kf",
        "--serve",
        "unbound",
        "--session",
        "kf-builder",
    ]));
    assert!(
        stderr.contains("takes a card pin") && stderr.contains("hylla_card_"),
        "{stderr}"
    );
}

/// The entry is launched with another name in its trailing upstream: the gate refuses it, since
/// the record names the upstream it was minted for.
#[tokio::test(flavor = "multi_thread")]
async fn a_changed_name_at_launch_is_refused_by_the_gate() {
    let fixture = Fixture::new().await;
    let entry = entry_of(&fixture.mint_builder("kg-builder", "builder-kg"));
    let mut args = strings(&entry["args"]);
    let last = args.last_mut().expect("args");
    assert_eq!(last, "builder-kg");
    *last = "orch".to_owned();
    let program = entry["command"].as_str().expect("command");
    let out = settings_rows::command_without_login_shell(program)
        .args(&args)
        .env("HYLLA_DATA_DIR", fixture.data_dir())
        .stdin(Stdio::null())
        .output()
        .expect("run the gate");
    let stderr = stderr_of(&out);
    assert!(!out.status.success(), "a changed name must not serve");
    assert!(out.stdout.is_empty(), "nothing served: {stderr}");
    assert!(
        stderr.contains("is not the recorded upstream") && stderr.contains("builder-kg"),
        "{stderr}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_mint_command_restarts_the_board_name_with_a_fresh_run() {
    let fixture = Fixture::new().await;
    let args = [
        "--ceiling",
        "builder",
        "--board-channel",
        "builder-restart",
        "--card-scope",
        "free",
        "--serve",
        "unbound",
    ];
    let first = entry_of(&fixture.mint(&args));
    {
        let mut session = Gated::spawn(&first);
        session.initialize();
        let read = session.call("hylla_card_get", json!({"card_id": CARD}));
        assert!(read.get("error").is_none(), "{read}");
        assert_ne!(read["result"]["isError"], json!(true), "{read}");
    }
    let second = entry_of(&fixture.mint(&args));
    assert_ne!(record_path(&first), record_path(&second));
    let mut session = Gated::spawn(&second);
    session.initialize();
    let read = session.call("hylla_card_get", json!({"card_id": CARD}));
    assert!(read.get("error").is_none(), "{read}");
    assert_ne!(read["result"]["isError"], json!(true), "{read}");
    assert_eq!(
        strings(&read_record(&first)["resolved"]["upstream"]["args"]),
        strings(&read_record(&second)["resolved"]["upstream"]["args"])
    );
}

/// Explicit run ids stay exclusive even after a gate ends.
#[tokio::test(flavor = "multi_thread")]
async fn an_explicit_session_id_cannot_be_replaced() {
    const SESSION: &str = "kh-builder";
    let fixture = Fixture::new().await;
    let first = entry_of(&fixture.mint_builder(SESSION, "builder-kh"));

    let stderr = refused(&fixture.mint_builder(SESSION, "builder-kh"));
    assert!(
        stderr.contains(&format!("session-{SESSION}")) && stderr.contains("omit --session"),
        "the refusal names the run dir and the fix: {stderr}"
    );

    assert_eq!(
        strings(&read_record(&first)["resolved"]["upstream"]["args"]),
        ["serve", "--board-channel", "builder-kh"]
    );
    let mut args = builder_args(SESSION, "builder-kh2");
    args.push("--replace");
    let stderr = refused(&fixture.mint(&args));
    assert!(
        stderr.contains("unexpected argument '--replace'"),
        "replacement is refused by the removed flag, not another error: {stderr}"
    );
}

/// The planner and board-agent ceilings mint through the same session path as the builder: each
/// session sees exactly its ceiling's set, and a question it asks is stored under the bound name.
#[tokio::test(flavor = "multi_thread")]
async fn the_planner_and_board_agent_sessions_see_their_sets_and_ask_as_their_name() {
    let fixture = Fixture::new().await;
    let shipped = hylla_settings::shipped_lagom_policies().expect("shipped ceilings");
    for (ceiling, name) in [("planner", "planner-kj"), ("board-agent", "board-kj")] {
        let declared = &shipped
            .iter()
            .find(|c| c.name == ceiling)
            .unwrap_or_else(|| panic!("{ceiling} ships"))
            .policy;
        let mut expected: Vec<&str> = declared.tools.keys().map(String::as_str).collect();
        expected.sort_unstable();
        let session = format!("kj-{ceiling}");
        let entry = entry_of(&fixture.mint(&[
            "--ceiling",
            ceiling,
            "--board-channel",
            name,
            "--card-scope",
            "free",
            "--serve",
            "unbound",
            "--session",
            &session,
        ]));
        let mut gated = Gated::spawn(&entry);
        gated.initialize();
        let listed = gated.request("tools/list", json!({}));
        let mut names: Vec<&str> = listed["result"]["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .map(|t| t["name"].as_str().expect("name"))
            .collect();
        names.sort_unstable();
        assert_eq!(names, expected, "{ceiling} sees exactly its ceiling");
        let comment = listed["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == "hylla_card_comment")
            .expect("comment");
        let props = comment["inputSchema"]["properties"]
            .as_object()
            .expect("properties");
        assert!(!props.contains_key("escalate"), "{ceiling} cannot escalate");
        assert!(props.contains_key("to"), "{ceiling} must address orch");
        let escalation = gated.call(
            "hylla_card_comment",
            json!({"card_key": CARD, "body": "forbidden", "escalate": true, "to": ["orch"]}),
        );
        assert!(is_lagom_refusal(&escalation, "escalate"), "{escalation}");
        let addressed = gated.call(
            "hylla_card_comment",
            json!({"card_key": CARD, "body": "addressed to orch", "to": ["orch"]}),
        );
        assert!(addressed.get("error").is_none(), "{addressed}");
        assert_ne!(addressed["result"]["isError"], json!(true), "{addressed}");

        // A question hangs on a board card, so the session makes one first.
        let card = format!("kj-{ceiling}-card");
        let created = gated.call(
            "hylla_card_create",
            json!({
                "card_id": card, "author": "orch", "column": "backlog",
                "title": "a board card", "body": "for a question",
            }),
        );
        assert!(created.get("error").is_none(), "{ceiling}: {created}");
        assert_ne!(
            created["result"]["isError"],
            json!(true),
            "{ceiling}: {created}"
        );
        let title = format!("{ceiling} asks");
        let asked = gated.call(
            "hylla_question_ask",
            json!({
                "card_id": card, "author": "orch", "title": title,
                "body": "which way?",
            }),
        );
        assert!(asked.get("error").is_none(), "{ceiling}: {asked}");
        assert_ne!(
            asked["result"]["isError"],
            json!(true),
            "{ceiling}: {asked}"
        );
        let read = gated.call(
            "hylla_card_get",
            json!({"card_id": card, "include_threads": true}),
        );
        assert_eq!(
            read["result"]["structuredContent"]["author"], name,
            "{ceiling}: the card is stored under the bound name: {read}"
        );
        let questions = read["result"]["structuredContent"]["questions"]
            .as_array()
            .unwrap_or_else(|| panic!("{ceiling}: questions in {read}"));
        let mine: Vec<&Value> = questions.iter().filter(|q| q["title"] == title).collect();
        assert_eq!(mine.len(), 1, "{ceiling}: {questions:?}");
        assert_eq!(mine[0]["author"], name, "{ceiling}: {questions:?}");
    }
}

/// The queue tools a board-agent keeps act on its bound name alone: one session reads and reports
/// its own assignment, another reads nothing of it and is refused its report, and neither can
/// write an assignment.
#[tokio::test(flavor = "multi_thread")]
async fn a_board_agent_reaches_only_its_own_assignments() {
    let fixture = Fixture::new().await;
    let session = |name: &str, session: &str| {
        let entry = entry_of(&fixture.mint(&[
            "--ceiling",
            "board-agent",
            "--board-channel",
            name,
            "--card-scope",
            "free",
            "--serve",
            "unbound",
            "--session",
            session,
        ]));
        let mut gated = Gated::spawn(&entry);
        gated.initialize();
        gated
    };
    let mut mine = session("board-mine", "kq-mine");
    let mut other = session("board-other", "kq-other");

    let mut orch = Gated::spawn(&json!({
        "command": env!("CARGO_BIN_EXE_hylla"),
        "args": ["serve", "--board-channel", "orch"],
        "env": {"HYLLA_DATA_DIR": fixture.data_dir().to_str().expect("utf8")},
    }));
    orch.initialize();
    let created = orch.call(
        "hylla_card_create",
        json!({"card_id": "kq-work", "author": "orch", "column": "ready",
            "title": "the work", "body": "scope"}),
    );
    assert!(created.get("error").is_none(), "{created}");
    let set = json!({"card_key": "kq-work", "author": "orch", "assignee": "board-mine",
        "rank": 1, "state": "queued", "scope": "the whole scope"});
    let written = orch.call("hylla_assignment_set", set.clone());
    assert!(written.get("error").is_none(), "{written}");
    let row = &written["result"]["structuredContent"];

    let dropped = mine.call("hylla_assignment_set", set);
    assert!(
        is_lagom_refusal(&dropped, "hylla_assignment_set"),
        "{dropped}"
    );

    let read = mine.call("hylla_board_next", json!({}));
    let read = &read["result"]["structuredContent"];
    assert_eq!(read["who"], "board-mine", "{read}");
    assert_eq!(read["assignment"]["card_id"], "kq-work", "{read}");

    let seen = other.call("hylla_board_next", json!({}));
    assert_eq!(
        seen["result"]["structuredContent"]["status"],
        json!("waiting"),
        "{seen}"
    );
    assert!(!seen.to_string().contains("kq-work"), "{seen}");

    // Its line tells this session to call this when it is free, so this ceiling
    // must reach it, and only for its own work.
    let free = mine.call("hylla_board_available", json!({}));
    assert_eq!(
        free["result"]["structuredContent"]["assignment"]["card_id"],
        json!("kq-work"),
        "{free}"
    );
    let free_other = other.call("hylla_board_available", json!({}));
    assert_eq!(
        free_other["result"]["structuredContent"]["status"],
        json!("waiting"),
        "{free_other}"
    );
    assert!(!free_other.to_string().contains("kq-work"), "{free_other}");

    let report = json!({"assignment_id": row["assignment_id"], "version": row["version"],
        "state": "started"});
    let refused = other.call("hylla_assignment_report", report.clone());
    assert_eq!(
        refused["error"]["data"]["hylla_error"],
        json!("assignment-invalid"),
        "{refused}"
    );
    let reported = mine.call("hylla_assignment_report", report);
    assert_eq!(
        reported["result"]["structuredContent"]["state"],
        json!("started"),
        "{reported}"
    );
}

/// The row's assignee finishes its own card: a builder started from its type, behind its minted
/// limit, moves the card it is assigned from Running to Done, and the move is written under its
/// own name. Nothing narrows the move to that card or that column: the limit keeps the tool whole.
#[tokio::test(flavor = "multi_thread")]
async fn a_builder_that_is_the_rows_assignee_moves_its_card_from_running_to_done() {
    let fixture = Fixture::new().await;
    let entry = entry_of(&fixture.mint_builder("kc-run", "builder-assigned"));
    let mut builder = Gated::spawn(&entry);
    builder.initialize();

    let mut orch = Gated::spawn(&json!({
        "command": env!("CARGO_BIN_EXE_hylla"),
        "args": ["serve", "--board-channel", "orch"],
        "env": {"HYLLA_DATA_DIR": fixture.data_dir().to_str().expect("utf8")},
    }));
    orch.initialize();
    let created = orch.call(
        "hylla_card_create",
        json!({"card_id": "kc-work", "author": "orch", "column": "running",
            "title": "the work", "body": "scope"}),
    );
    assert!(created.get("error").is_none(), "{created}");
    let written = orch.call(
        "hylla_assignment_set",
        json!({"card_key": "kc-work", "author": "orch", "assignee": "builder-assigned",
            "rank": 1, "state": "queued", "scope": "the whole scope"}),
    );
    assert!(written.get("error").is_none(), "{written}");
    let row = &written["result"]["structuredContent"];
    let started = builder.call(
        "hylla_assignment_report",
        json!({"assignment_id": row["assignment_id"], "version": row["version"],
            "state": "started"}),
    );
    assert_eq!(
        started["result"]["structuredContent"]["state"],
        json!("started"),
        "{started}"
    );

    let moved = builder.call(
        "hylla_card_move",
        json!({"card_key": "kc-work", "column": "done"}),
    );
    assert!(moved.get("error").is_none(), "{moved}");
    assert_ne!(moved["result"]["isError"], json!(true), "{moved}");
    let moved = &moved["result"]["structuredContent"];
    assert_eq!(moved["column"], "done", "{moved}");
    assert_eq!(moved["author"], "builder-assigned", "{moved}");
    // The move is the one finishing act: the builder's started row is finished in that write.
    assert_eq!(moved["finished"], json!([row["assignment_id"]]), "{moved}");

    let read = orch.call("hylla_card_get", json!({"card_id": "kc-work"}));
    assert_eq!(
        read["result"]["structuredContent"]["column"], "done",
        "{read}"
    );
}

/// The holder's two routes through a minted orchestrator ceiling, bound to its name. A close of
/// a handle naming nothing gets the row lookup's answer, past the seal and the holder check. A
/// ceiling that drops the tool stops a real close and a real repair at the gate, with a row
/// still hidden and a row still broken left byte for byte. The holder then does both, so those
/// rows were there to be reached. Arguments the seal stripped would not reach either answer: a
/// write naming no card is refused first.
#[allow(clippy::too_many_lines)]
#[tokio::test(flavor = "multi_thread")]
async fn the_holders_close_and_repair_pass_the_orchestrator_seal_and_stop_where_it_drops_them() {
    const SET: &str = "hylla_assignment_set";
    const HOLES: &str = "hylla_board_holes";
    let fixture = Fixture::new().await;
    let work = fixture.work().await;
    let board_column = |args: &[&str]| {
        let output = settings_rows::hylla(&fixture.data_dir())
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
    let hidden_card = work
        .create_card(
            NewCard {
                key: "kr-hidden".to_owned(),
                author: Author::new("orch").expect("author"),
                title: "the hidden row".to_owned(),
                column: "vault".to_owned(),
                body: "scope".to_owned(),
                to: Vec::new(),
            },
            &DeclaredColumns::new(["vault"]).expect("columns"),
        )
        .await
        .expect("card");
    let card = work
        .create_card(
            NewCard {
                key: "kr-row".to_owned(),
                author: Author::new("orch").expect("author"),
                title: "the row".to_owned(),
                column: "ready".to_owned(),
                body: "scope".to_owned(),
                to: Vec::new(),
            },
            &DeclaredColumns::new(["ready"]).expect("columns"),
        )
        .await
        .expect("card");
    let session = |ceiling: &str, name: &str, session: &str| {
        let entry = entry_of(&fixture.mint(&[
            "--ceiling",
            ceiling,
            "--serve",
            "unbound",
            "--board-channel",
            name,
            "--card-scope",
            "free",
            "--session",
            session,
        ]));
        let mut gated = Gated::spawn(&entry);
        gated.initialize();
        gated
    };
    let close = json!({"close_handle": "00000000-0000-4000-8000-000000000001", "state": "done"});

    let mut holder = session("orchestrator", "orch", "kr-orch");
    let listed = holder.request("tools/list", json!({}));
    let tools = listed["result"]["tools"].as_array().expect("tools");
    let tool = |name: &str| {
        tools
            .iter()
            .find(|tool| tool["name"] == name)
            .unwrap_or_else(|| panic!("{name} is kept: {listed}"))
    };
    let set = tool(SET);
    for route in ["close_handle", "repair_row"] {
        assert!(
            set["inputSchema"]["properties"].get(route).is_some(),
            "the seal keeps {route}: {set}"
        );
        assert!(
            set["description"].to_string().contains(route),
            "the text the session reads names {route}: {set}"
        );
    }
    let holes_text = tool(HOLES)["description"].as_str().expect("its text");
    assert!(
        names_whole(holes_text, "hidden_rows"),
        "the text names the field, not only hidden_rows_withheld: {holes_text}"
    );

    let written = holder.call(
        SET,
        json!({"card_key": "kr-row", "state": "queued", "scope": "the whole scope"}),
    );
    let row_id = written["result"]["structuredContent"]["assignment_id"]
        .as_str()
        .unwrap_or_else(|| panic!("the row is written: {written}"))
        .to_owned();

    let hidden_written = holder.call(
        SET,
        json!({"card_key": "kr-hidden", "state": "queued", "scope": "the hidden scope"}),
    );
    let hidden_id = hidden_written["result"]["structuredContent"]["assignment_id"]
        .as_str()
        .unwrap_or_else(|| panic!("the row is written: {hidden_written}"))
        .to_owned();
    board_column(&["private", "vault", "true"]);
    work.delete_card(&hidden_card).await.expect("deleted");
    board_column(&["remove", "vault"]);
    // Read while every row still reads: a bad row refuses a holes read.
    let holes = holder.call(HOLES, json!({}));
    let listed_hidden = &holes["result"]["structuredContent"]["hidden_rows"];
    assert_eq!(
        listed_hidden.as_array().map(Vec::len),
        Some(1),
        "the holder reads the hidden row: {holes}"
    );
    let handle = listed_hidden[0]["close_handle"]
        .as_str()
        .expect("a handle")
        .to_owned();
    let close_hidden = json!({"close_handle": handle, "state": "done"});

    let plain = rusqlite::Connection::open(fixture.data_dir().join("work.db")).expect("connection");
    let broken = plain
        .execute(
            &format!(
                "UPDATE nodes SET content = json_remove(content, '$.assignment.at') \
             WHERE node_id = ?1 AND {open}",
                open = open_sql("")
            ),
            [row_id.as_str()],
        )
        .expect("break the row");
    assert_eq!(broken, 1, "{row_id}");
    let repair = json!({"repair_row": row_id, "state": "done"});

    let closed = holder.call(SET, close);
    assert_ne!(closed["error"]["code"], json!(LAGOM_REFUSAL), "{closed}");
    assert_eq!(
        closed["error"]["data"]["hylla_error"],
        json!("assignment-invalid"),
        "{closed}"
    );
    assert!(
        closed.to_string().contains("names no row you can close"),
        "the close reached its own route: {closed}"
    );

    let mut narrowed = hylla_settings::shipped_lagom_policies()
        .expect("the shipped ceilings")
        .into_iter()
        .find(|ceiling| ceiling.name == "orchestrator")
        .map(|ceiling| serde_json::to_value(&ceiling.policy).expect("a policy serializes"))
        .expect("the orchestrator ceiling ships");
    narrowed["lagom_policy"] = json!(1);
    assert_eq!(narrowed["tools"][SET]["presence"], json!("keep"));
    narrowed["tools"][SET]["presence"] = json!("drop");
    settings_rows::settings_set(
        &fixture.data_dir(),
        "lagom.policy.orchestrator-no-assignments",
        &narrowed.to_string(),
    );
    let mut dropped = session("orchestrator-no-assignments", "orch-narrow", "kr-narrow");
    let broken_bytes = stored_versions(&plain, &row_id);
    let hidden_bytes = stored_versions(&plain, &hidden_id);
    assert!(!broken_bytes.is_empty() && !hidden_bytes.is_empty());
    for call in [close_hidden.clone(), repair.clone()] {
        let refused = dropped.call(SET, call);
        assert!(is_lagom_refusal(&refused, SET), "{refused}");
    }
    assert_eq!(
        stored_versions(&plain, &row_id),
        broken_bytes,
        "nothing reached the server: the broken row"
    );
    assert_eq!(
        stored_versions(&plain, &hidden_id),
        hidden_bytes,
        "nothing reached the server: the hidden row"
    );

    let repaired = holder.call(SET, repair);
    let reply = &repaired["result"]["structuredContent"];
    assert_eq!(reply["state"], json!("done"), "{repaired}");
    assert!(reply["repair_warning"].is_string(), "{repaired}");
    let row = work
        .assignment(&card.id, None)
        .await
        .expect("it reads")
        .expect("there");
    assert_eq!(row.record.state, "done");
    assert_ne!(
        stored_versions(&plain, &row_id),
        broken_bytes,
        "control: this write reaches the bytes the refused one left"
    );

    let closed = holder.call(SET, close_hidden);
    assert_eq!(
        closed["result"]["structuredContent"]["state"],
        json!("done"),
        "{closed}"
    );
    let row = work
        .assignment(&hidden_card.id, None)
        .await
        .expect("it reads")
        .expect("there");
    assert_eq!(row.record.state, "done");
    assert_eq!(row.scope, "the hidden scope", "it keeps what it holds");
    let holes = holder.call(HOLES, json!({}));
    assert_eq!(
        holes["result"]["structuredContent"]["hidden_rows"],
        json!([]),
        "{holes}"
    );
}

/// The emptiness probe reads the pinned branch at the pinned snapshot: a pin on a branch holding
/// nothing is refused even when another branch holds a node at that snapshot, and a pin before
/// the branch's first node is refused even though the branch holds one later.
#[tokio::test(flavor = "multi_thread")]
async fn a_pin_that_sees_nothing_on_its_own_branch_and_snapshot_is_refused() {
    let fixture = Fixture::new().await;
    let band_one = format!(
        "snapshot:{}",
        Snapshot::committed(1).expect("band 1").value()
    );
    for (branch, pin, session) in [
        ("nope", band_one.as_str(), "kk-other-branch"),
        (BRANCH, "snapshot:0", "kk-before-first"),
    ] {
        let stderr = refused(&fixture.mint(&[
            "--ceiling",
            "concept",
            "--artifact-id",
            ARTIFACT,
            "--branch",
            branch,
            "--version-pin",
            pin,
            "--serve",
            "unbound",
            "--session",
            session,
        ]));
        assert!(
            stderr.contains(&format!("{ARTIFACT}@{branch} holds nothing")),
            "{branch} at {pin}: {stderr}"
        );
    }
}

/// Minted through a symlink, the entry and the record name the real binary, so the gate and the
/// served upstream come from the build the link points at.
#[tokio::test(flavor = "multi_thread")]
async fn a_mint_through_a_symlink_records_the_canonical_binary() {
    let fixture = Fixture::new().await;
    let link_dir = tempfile::tempdir().expect("link dir");
    let link = link_dir.path().join("hylla");
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_hylla"), &link).expect("symlink");
    let canonical = std::fs::canonicalize(env!("CARGO_BIN_EXE_hylla")).expect("canonical");
    let canonical = canonical.to_str().expect("utf8");
    assert_ne!(link.to_str(), Some(canonical));

    // A ceiling and flags the mint took before board sessions, so only the path is under test.
    let entry = entry_of(&fixture.mint_as(
        &link,
        &[
            "--ceiling",
            "concept",
            "--artifact-id",
            ARTIFACT,
            "--branch",
            BRANCH,
            "--version-pin",
            "@LATEST",
            "--serve",
            "unbound",
            "--session",
            "ki-concept",
        ],
    ));
    assert_eq!(entry["command"], canonical, "{entry}");
    let record = read_record(&entry);
    assert_eq!(
        record["resolved"]["upstream"]["command"], canonical,
        "{record}"
    );
}

/// It fails when lagom lets a minted session see or call `hylla_agent_launch` while its limit
/// does not keep it. A board name grants no tool, so the session speaks as the queue holder only
/// to show that. It is a control on lagom alone: the refusal comes before the serve, so it does
/// not reach the serve's own check of the agent record that holds the name.
#[tokio::test(flavor = "multi_thread")]
async fn a_minted_limit_without_the_launch_tool_refuses_it_under_the_holders_name() {
    let fixture = Fixture::new().await;
    let holder = hylla_settings::shipped_board_queue()
        .expect("the shipped queue")
        .escalation_name(&hylla_settings::BoardNames::default());
    settings_rows::settings_set(
        &fixture.data_dir(),
        "lagom.policy.no-launch",
        r#"{"lagom_policy":1,"default_presence":"drop","tools":{"hylla_board_columns":{"presence":"keep"}}}"#,
    );
    let entry = entry_of(&fixture.mint(&[
        "--ceiling",
        "no-launch",
        "--board-channel",
        &holder,
        "--card-scope",
        "free",
        "--serve",
        "unbound",
    ]));
    let mut session = Gated::spawn(&entry);
    session.initialize();
    let listed = session.request("tools/list", json!({}));
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|t| t["name"].as_str().expect("name"))
        .collect();
    assert_eq!(
        names,
        ["hylla_board_columns"],
        "the control: the kept tool is seen"
    );
    let launched = session.call(
        "hylla_agent_launch",
        json!({"type": "builder", "name": "b-ada", "prompt": "p", "folder": "/abs/lane"}),
    );
    assert!(
        is_lagom_refusal(&launched, "hylla_agent_launch"),
        "{launched}"
    );
}

/// The name of the agent each who-runs test reads: it runs, an agent record with a terminal holds
/// its name, and it is started on a row of rank 1 on [`WHO_CARD`].
#[cfg(target_os = "macos")]
const WHO_RUNS: &str = "b-run";
/// The card [`WHO_RUNS`] is on.
#[cfg(target_os = "macos")]
const WHO_CARD: &str = "kw-work";
/// The terminal the record holding [`WHO_RUNS`] names.
#[cfg(target_os = "macos")]
const WHO_TERMINAL: &str = "term-run";

/// Every field a read of who runs can leave out, as `withheld` names them.
#[cfg(target_os = "macos")]
const ALL_WITHHELD: [&str; 4] = [
    "agent.terminal",
    "work.assignment_id",
    "work.state",
    "work.rank",
];

/// Who runs, as a session minted with `mint_args` reads it through its gate, while
/// [`WHO_RUNS`] runs on its row; and the row's assignment id. The command line's read is the
/// control that the record's terminal and the row's standing are there to leave out: the person
/// reads every field.
#[cfg(target_os = "macos")]
async fn who_runs_through(fixture: &Fixture, mint_args: &[&str]) -> (Value, Value) {
    let settings = hylla_settings::SettingsDb::open(
        Utf8PathBuf::from_path_buf(fixture.data_dir().join("settings.db")).expect("utf8"),
    )
    .await
    .expect("settings");
    let declared = hylla_settings::AgentTypeDeclaration {
        name: "who-runs".to_owned(),
        constitutions: Vec::new(),
        lagom_limit: "builder".to_owned(),
        profile: String::new(),
        prompt_parts: Vec::new(),
        skills: Vec::new(),
        naming_rule: "{type}-{n}".to_owned(),
        start_folder_rule: "a fresh folder".to_owned(),
        working_folder_rule: "a lent checkout".to_owned(),
        when_cut_off: hylla_settings::WhenCutOff::Offer,
        fresh_or_kept: hylla_settings::AgentTypeFreshOrKept::FollowBoard,
        model: String::new(),
    };
    let stored = settings
        .agent_type_upsert(None, &declared.stated())
        .await
        .expect("a stored type");
    settings
        .agent_record_save(&hylla_settings::NewAgentRecord {
            short_id: hylla_settings::ShortId::parse("aaaaaa").expect("a short id"),
            name: WHO_RUNS.to_owned(),
            type_id: stored.id,
            terminal: Some(WHO_TERMINAL.to_owned()),
            start_folder: Utf8PathBuf::from("/agents/aaaaaa"),
            hylla_made_start_folder: true,
            working_folder: None,
            started_at: time::OffsetDateTime::now_utc(),
            host: None,
        })
        .await
        .expect("an agent holds the name");
    let plain = |name: &str| {
        let mut serve = Gated::spawn(&json!({
            "command": env!("CARGO_BIN_EXE_hylla"),
            "args": ["serve", "--board-channel", name],
            "env": {"HYLLA_DATA_DIR": fixture.data_dir().to_str().expect("utf8")},
        }));
        serve.initialize();
        serve
    };
    let mut running = plain(WHO_RUNS);
    {
        let mut orch = plain("orch");
        let created = orch.call(
            "hylla_card_create",
            json!({"card_id": WHO_CARD, "author": "orch", "column": "ready",
                "title": "the work", "body": "scope"}),
        );
        assert!(created.get("error").is_none(), "{created}");
        let written = orch.call(
            "hylla_assignment_set",
            json!({"card_key": WHO_CARD, "author": "orch", "assignee": WHO_RUNS,
                "rank": 1, "state": "queued", "scope": "the whole scope"}),
        );
        assert!(written.get("error").is_none(), "{written}");
    }
    let next = running.call("hylla_board_next", json!({}));
    let row = next["result"]["structuredContent"]["assignment"].clone();
    let assignment = row["assignment_id"].clone();
    assert!(assignment.is_string(), "{next}");
    let started = running.call(
        "hylla_assignment_report",
        json!({"assignment_id": assignment, "version": row["version"], "state": "started"}),
    );
    assert_eq!(
        started["result"]["structuredContent"]["state"],
        json!("started"),
        "{started}"
    );

    let person = settings_rows::hylla(&fixture.data_dir())
        .args(["board", "agents", "--json"])
        .output()
        .expect("hylla board agents");
    assert!(person.status.success(), "{}", stderr_of(&person));
    let person: Value = serde_json::from_slice(&person.stdout).expect("the report is JSON");
    let whole = entry_named(&person["result"], WHO_RUNS);
    assert_eq!(
        whole["agent"]["terminal"], WHO_TERMINAL,
        "control: {person}"
    );
    assert_eq!(
        whole["work"]["assignment_id"], assignment,
        "control: {person}"
    );
    assert_eq!(whole["work"]["state"], "started", "control: {person}");
    assert_eq!(whole["work"]["rank"], 1, "control: {person}");

    let mut gated = Gated::spawn(&entry_of(&fixture.mint(mint_args)));
    gated.initialize();
    let listed = gated.call("hylla_board_agents", json!({}));
    assert!(listed.get("error").is_none(), "{listed}");
    drop(running);
    (listed["result"]["structuredContent"].clone(), assignment)
}

/// The entry for `name` in a read of who runs.
#[cfg(target_os = "macos")]
fn entry_named<'a>(listed: &'a Value, name: &str) -> &'a Value {
    listed["running"]
        .as_array()
        .unwrap_or_else(|| panic!("running: {listed}"))
        .iter()
        .find(|entry| entry["name"] == name)
        .unwrap_or_else(|| panic!("{name} is listed: {listed}"))
}

/// What every session reads of who runs through the tool, whatever its limit and its name:
/// every name, the record's short id and type, and the row's card, and no terminal and no row's
/// assignment id, state or rank, each named in `withheld`.
#[cfg(target_os = "macos")]
fn assert_names_and_cards_only(listed: &Value, own: &str) {
    entry_named(listed, own);
    let other = entry_named(listed, WHO_RUNS);
    assert_eq!(other["agent"]["short_id"], "aaaaaa", "{listed}");
    assert_eq!(other["agent"]["type_name"], "who-runs", "{listed}");
    assert_eq!(other["agent"]["terminal"], Value::Null, "{listed}");
    assert_eq!(other["work"]["card_key"], WHO_CARD, "{listed}");
    assert_eq!(other["work"]["card_title"], "the work", "{listed}");
    for field in ["assignment_id", "state", "rank"] {
        assert_eq!(other["work"][field], Value::Null, "{field}: {listed}");
    }
    assert_eq!(listed["withheld"], json!(ALL_WITHHELD), "{listed}");
}

/// A builder behind its shipped limit reads who runs, by name and card, and no terminal and no
/// other agent's assignment id, state or rank: its limit keeps neither `hylla_terminal_list`
/// nor `hylla_board_queue`.
///
/// Red: in `AGENTS_DETAIL` in `crates/hylla-mcp/src/tools/board_name.rs`, `rows: false`
/// becomes `rows: true`, or `terminal: false` becomes `terminal: true`; or, in `agents_running`
/// in `crates/hylla-work`, the line `rank: row.record.rank.filter(|_| detail.rows),` becomes
/// `rank: row.record.rank,`.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn a_builder_reads_who_runs_with_no_terminal_and_no_rows_standing() {
    let fixture = Fixture::new().await;
    let (listed, _) = who_runs_through(&fixture, &builder_args("kw-builder", "builder-kw")).await;
    assert_names_and_cards_only(&listed, "builder-kw");
}

/// A planner behind its shipped limit reads who runs as a builder does. Red: as for
/// [`a_builder_reads_who_runs_with_no_terminal_and_no_rows_standing`].
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn a_planner_reads_who_runs_with_no_terminal_and_no_rows_standing() {
    let fixture = Fixture::new().await;
    let (listed, _) = who_runs_through(
        &fixture,
        &[
            "--ceiling",
            "planner",
            "--board-channel",
            "planner-kw",
            "--card-scope",
            "free",
            "--serve",
            "unbound",
            "--session",
            "kw-planner",
        ],
    )
    .await;
    assert_names_and_cards_only(&listed, "planner-kw");
}

/// A researcher behind its shipped limit reads who runs as a builder does. Red: as for
/// [`a_builder_reads_who_runs_with_no_terminal_and_no_rows_standing`].
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn a_researcher_reads_who_runs_with_no_terminal_and_no_rows_standing() {
    let fixture = Fixture::new().await;
    let (listed, _) = who_runs_through(
        &fixture,
        &[
            "--ceiling",
            "researcher",
            "--board-channel",
            "researcher-kw",
            "--card-scope",
            "free",
            "--serve",
            "unbound",
            "--session",
            "kw-researcher",
        ],
    )
    .await;
    assert_names_and_cards_only(&listed, "researcher-kw");
}

/// A board agent behind its shipped limit reads who runs as a builder does. Red: as for
/// [`a_builder_reads_who_runs_with_no_terminal_and_no_rows_standing`].
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn a_board_agent_reads_who_runs_with_no_terminal_and_no_rows_standing() {
    let fixture = Fixture::new().await;
    let (listed, _) = who_runs_through(
        &fixture,
        &[
            "--ceiling",
            "board-agent",
            "--board-channel",
            "board-kw",
            "--card-scope",
            "free",
            "--serve",
            "unbound",
            "--session",
            "kw-board",
        ],
    )
    .await;
    assert_names_and_cards_only(&listed, "board-kw");
}

/// The orchestrator behind its shipped limit reads who runs by names and cards only, as `orch`,
/// as `orch2` and under a name no pattern of the queue's `holds_by` matches: the serve cannot
/// read its caller's limit, so it gives no caller a row's assignment id, state or rank, which the
/// queue's holders read through `hylla_board_queue`, and no terminal.
///
/// Red: put the holder check back: in `run_board_agents` in
/// `crates/hylla-mcp/src/tools/board_name.rs`, pass `rows: true` to a serve for which
/// `BoardChannel::serve_is_holder` holds; `orch` and `orch2` then read the three fields.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn the_orchestrator_reads_who_runs_by_names_and_cards_only_under_any_name() {
    let orchestrator = |name: &'static str, session: &'static str| {
        [
            "--ceiling",
            "orchestrator",
            "--serve",
            "unbound",
            "--board-channel",
            name,
            "--card-scope",
            "free",
            "--session",
            session,
        ]
    };
    for (name, session) in [
        ("orch", "kw-orch"),
        ("orch2", "kw-orch-two"),
        ("orch-kw", "kw-orch-other"),
    ] {
        let fixture = Fixture::new().await;
        let (listed, _) = who_runs_through(&fixture, &orchestrator(name, session)).await;
        assert_names_and_cards_only(&listed, name);
    }
}

/// The control at the returned fields: a builder behind its shipped limit, whose limit keeps
/// no `hylla_board_queue`, minted under `orch`, a name the queue's `holds_by` matches, reads
/// who runs by names and cards only.
///
/// Red: put the holder check back: in `run_board_agents` in
/// `crates/hylla-mcp/src/tools/board_name.rs`, pass `rows: true` to a serve for which
/// `BoardChannel::serve_is_holder` holds; this session then reads the three fields.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn a_builder_under_the_holders_name_reads_who_runs_by_names_and_cards_only() {
    let fixture = Fixture::new().await;
    let (listed, _) = who_runs_through(&fixture, &builder_args("kw-builder-orch", "orch")).await;
    assert_names_and_cards_only(&listed, "orch");
}
