//! `hylla policy mint` for a board session, driven through the real binary: a board-only
//! ceiling minted with no corpus pins, bound to one `--board-channel` name, and launched
//! exactly as the printed `mcpServers` entry says, through this binary's built-in gate with an
//! empty `PATH`.
//!
//! What a session sees is read from the gate's own `tools/list`; what it writes is read back
//! from the board; what it hears is the channel event on the gate's stdout.

use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_model::{
    ArtifactRef, ChangeSet, Node, NodeCore, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use hylla_work::{Author, NewWorkNode, WorkEdgeKind, WorkGraph, WorkNodeKind};
use serde_json::{Value, json};

mod common;
mod settings_rows;

use common::{ServeIo, response_ceiling, send_line};

const ARTIFACT: &str = "github.com/hylla-io/board-policy-fixture";
const BRANCH: &str = "main";
const CARD: &str = "kb-card";
const CHANNEL_METHOD: &str = "notifications/claude/channel";
/// lagom's refusal code for a call its projection does not allow.
const LAGOM_REFUSAL: i64 = -32001;

/// Every tool the shipped `builder` ceiling keeps.
const BUILDER: [&str; 12] = [
    "hylla_board_columns",
    "hylla_board_entry_get",
    "hylla_board_get",
    "hylla_board_search",
    "hylla_card_ack",
    "hylla_card_attach",
    "hylla_card_children",
    "hylla_card_comment",
    "hylla_card_create",
    "hylla_card_get",
    "hylla_card_history",
    "hylla_card_move",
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
        Command::new(program)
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
        let mut child = Command::new(entry["command"].as_str().expect("command"))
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

    /// Sends `method` and returns its response, setting aside any channel event in between.
    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let msg = self.recv();
            if msg["id"] == json!(id) {
                return msg;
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
    for hidden in ["author", "agent_id", "card_id"] {
        assert!(
            !props.contains_key(hidden),
            "hylla_card_comment advertises {hidden}"
        );
    }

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
        json!({"card_key": CARD, "author": "orch", "body": "as builder", "notify": false}),
    );
    assert!(wrote.get("error").is_none(), "{wrote}");
    assert_ne!(wrote["result"]["isError"], json!(true), "{wrote}");

    let read = session.call("hylla_card_get", json!({"card_id": CARD}));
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
        "orchestrator",
        "--serve",
        "unbound",
        "--session",
        "ke-orch",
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
    let out = Command::new(entry["command"].as_str().expect("command"))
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

/// A session name re-mints only with `--replace`, which rewrites that session's record in place.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_re_mints_only_with_replace() {
    const SESSION: &str = "kh-builder";
    let fixture = Fixture::new().await;
    let first = entry_of(&fixture.mint_builder(SESSION, "builder-kh"));

    let stderr = refused(&fixture.mint_builder(SESSION, "builder-kh"));
    assert!(
        stderr.contains(&format!("session-{SESSION}")) && stderr.contains("--replace"),
        "the refusal names the run dir and the fix: {stderr}"
    );

    let mut args = builder_args(SESSION, "builder-kh2");
    args.push("--replace");
    let second = entry_of(&fixture.mint(&args));
    assert_eq!(
        record_path(&first),
        record_path(&second),
        "the same session record is rewritten"
    );
    assert_eq!(
        strings(&read_record(&second)["resolved"]["upstream"]["args"]),
        ["serve", "--board-channel", "builder-kh2"],
    );
    let lagom = record_path(&second)
        .parent()
        .expect("lagom dir")
        .to_path_buf();
    let names: Vec<String> = std::fs::read_dir(&lagom)
        .expect("read lagom dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["mint.json"], "no temp file is left behind");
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
        let read = gated.call("hylla_card_get", json!({"card_id": card}));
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
            "orchestrator",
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
            "orchestrator",
            "--artifact-id",
            ARTIFACT,
            "--branch",
            BRANCH,
            "--version-pin",
            "@LATEST",
            "--serve",
            "unbound",
            "--session",
            "ki-orch",
        ],
    ));
    assert_eq!(entry["command"], canonical, "{entry}");
    let record = read_record(&entry);
    assert_eq!(
        record["resolved"]["upstream"]["command"], canonical,
        "{record}"
    );
}
