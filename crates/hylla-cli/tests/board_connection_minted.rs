//! A board connection minted by the core from an agent type's stored lagom limit, then launched
//! exactly as its written entry says, through this binary's built-in gate with an empty `PATH`.
//!
//! What the agent sees is read from the gate's own `tools/list`; what it writes is read back from
//! the board. The fixture and the session driver are copied from `policy_mint_board.rs`, whose
//! helpers are private to that file.

use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::Duration;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, DATA_DIR_VAR, Layer, STORAGE_WRITE_DEFAULTS_TOML, resolve_data_dirs};
use hylla_harness::GateProgram;
use hylla_model::{
    ArtifactRef, ChangeSet, Node, NodeCore, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use hylla_runtime::board_connection::{
    BoardConnection, BoardConnectionError, BoardConnectionRequest, mint_board_connection,
};
use hylla_settings::{SettingsDb, ShortId};
use hylla_work::{Author, NewWorkNode, WorkGraph, WorkNodeKind};
use serde_json::{Value, json};

mod common;
mod settings_rows;

use common::{ServeIo, response_ceiling, send_line};

const ARTIFACT: &str = "github.com/hylla-io/board-connection-fixture";
const BRANCH: &str = "main";
const CARD: &str = "kb-card";
const CHANNEL_METHOD: &str = "notifications/claude/channel";
/// The entry's key, the server name the start line's channel component names.
const SERVER: &str = "hylla_board";
/// lagom's refusal code for a call its projection does not allow.
const LAGOM_REFUSAL: i64 = -32001;

/// Every tool the shipped `builder` ceiling keeps.
const BUILDER: [&str; 19] = [
    "hylla_assignment_report",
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
];

/// Every tool the shipped `board-agent` ceiling keeps: the builder set and the two question
/// tools.
const BOARD_AGENT: [&str; 21] = [
    "hylla_assignment_report",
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
    "hylla_question_answer",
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

    async fn settings(&self) -> SettingsDb {
        SettingsDb::open(
            Utf8PathBuf::from_path_buf(self.data_dir().join("settings.db")).expect("utf8"),
        )
        .await
        .expect("settings")
    }

    /// The run folder a mint under `short_id` makes.
    fn run_folder(&self, short_id: &str) -> PathBuf {
        self.data_dir()
            .join("agent-runs")
            .join("runs")
            .join(format!("agent-{short_id}"))
    }

    /// Mints the connection for `type_id` as `name`, short id `short_id`, through the core.
    async fn mint(
        &self,
        settings: &SettingsDb,
        type_id: &str,
        name: &str,
        short_id: &str,
    ) -> Result<BoardConnection, BoardConnectionError> {
        let mut cascade = Cascade::new();
        cascade.push(Layer::from_pairs(std::iter::once((
            DATA_DIR_VAR.to_owned(),
            self.data_dir().to_str().expect("utf8").to_owned(),
        ))));
        let dirs = resolve_data_dirs(&cascade, None).expect("data dirs");
        let short_id = ShortId::parse(short_id).expect("a short id");
        let program = GateProgram::new(Utf8PathBuf::from(env!("CARGO_BIN_EXE_hylla")))
            .expect("an absolute program");
        mint_board_connection(&BoardConnectionRequest {
            settings,
            dirs: &dirs,
            type_id,
            name,
            short_id: &short_id,
            program: &program,
            server_name: SERVER,
            probe_timeout: Duration::from_secs(30),
        })
        .await
    }
}

/// A stored agent type over the ceiling `limit`; answers its id.
async fn stored_type(settings: &SettingsDb, name: &str, limit: &str) -> String {
    let declared = hylla_settings::AgentTypeDeclaration {
        name: name.to_owned(),
        constitutions: Vec::new(),
        lagom_limit: limit.to_owned(),
        profile: "start-builder".to_owned(),
        prompt_parts: Vec::new(),
        skills: Vec::new(),
        naming_rule: "{type}-{n}".to_owned(),
        start_folder_rule: "a fresh folder".to_owned(),
        working_folder_rule: "a lent checkout".to_owned(),
        when_cut_off: hylla_settings::WhenCutOff::Offer,
        fresh_or_kept: hylla_settings::AgentTypeFreshOrKept::FollowBoard,
    };
    settings
        .agent_type_upsert(None, &declared.stated())
        .await
        .expect("a stored type")
        .id
}

/// The written entry's `mcpServers` entry.
fn entry_of(connection: &BoardConnection) -> Value {
    let written: Value =
        serde_json::from_slice(&std::fs::read(&connection.config_path).expect("the entry"))
            .expect("the entry is JSON");
    written["mcpServers"][SERVER].clone()
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .expect("array")
        .iter()
        .map(|a| a.as_str().expect("string").to_owned())
        .collect()
}

fn is_lagom_refusal(answer: &Value, naming: &str) -> bool {
    answer["error"]["code"] == json!(LAGOM_REFUSAL)
        && answer["error"]["message"]
            .as_str()
            .is_some_and(|m| m.starts_with("rejected by lagom"))
        && answer.to_string().contains(naming)
}

/// The sorted tool names a session over `entry` is offered.
fn offered(entry: &Value) -> Vec<String> {
    let mut session = Gated::spawn(entry);
    session.initialize();
    let listed = session.request("tools/list", json!({}));
    let mut names: Vec<String> = listed["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|t| t["name"].as_str().expect("name").to_owned())
        .collect();
    names.sort_unstable();
    names
}

/// One session over a written entry, launched as Claude Code would: the entry's command, args
/// and env, with an EMPTY `PATH`, so nothing but the binary the entry names can gate it.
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
            .expect("spawn the written entry");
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

    fn initialize(&mut self) {
        self.send(&json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "board-connection-test", "version": "0.1.0"},
            },
        }));
        let init = self.recv();
        assert!(init["result"].is_object(), "{init}");
        self.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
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
}

/// A connection minted for a builder type offers exactly the builder set, the gate refuses a
/// tool outside the limit, and a comment naming another author lands under the bound name. The
/// entry's environment holds the data root only. Fails when the mint ignores the type's limit,
/// leaves the author unpinned, or copies another environment value into the entry.
#[tokio::test(flavor = "multi_thread")]
async fn a_type_minted_connection_offers_its_limit_and_refuses_the_rest() {
    const NAME: &str = "builder-tm";
    let fixture = Fixture::new().await;
    let settings = fixture.settings().await;
    let type_id = stored_type(&settings, "conn-builder", "builder").await;
    let connection = fixture
        .mint(&settings, &type_id, NAME, "aaaaaa")
        .await
        .expect("a connection");
    assert_eq!(connection.name, NAME);
    let entry = entry_of(&connection);
    let env: Vec<&String> = entry["env"].as_object().expect("env").keys().collect();
    assert_eq!(env, [DATA_DIR_VAR], "the data root only: {entry}");
    assert_eq!(
        entry["env"][DATA_DIR_VAR],
        fixture.data_dir().to_str().expect("utf8")
    );
    assert_eq!(
        strings(&entry["args"]).last().map(String::as_str),
        Some(NAME),
        "the gated serve is bound to the name: {entry}"
    );

    assert_eq!(offered(&entry), BUILDER, "exactly the builder set");
    let mut session = Gated::spawn(&entry);
    session.initialize();
    let dropped = session.call(
        "hylla_card_delete",
        json!({"card_key": CARD, "author": NAME}),
    );
    assert!(
        is_lagom_refusal(&dropped, "hylla_card_delete"),
        "a tool outside the limit is refused by the gate: {dropped}"
    );
    let wrote = session.call(
        "hylla_card_comment",
        json!({"card_key": CARD, "author": "orch", "body": "as the type", "to": ["orch"]}),
    );
    assert!(wrote.get("error").is_none(), "{wrote}");
    assert_ne!(wrote["result"]["isError"], json!(true), "{wrote}");
    let read = session.call(
        "hylla_card_get",
        json!({"card_id": CARD, "include_threads": true}),
    );
    let comments = read["result"]["structuredContent"]["comments"]
        .as_array()
        .expect("comments");
    let mine: Vec<&Value> = comments
        .iter()
        .filter(|c| c["body"] == "as the type")
        .collect();
    assert_eq!(mine.len(), 1, "{comments:?}");
    assert_eq!(mine[0]["author"], NAME, "stored under the bound name");
}

/// Control: a type over another shipped ceiling is offered that ceiling's set. Fails when the
/// mint holds one limit whatever the type.
#[tokio::test(flavor = "multi_thread")]
async fn a_type_over_another_ceiling_offers_that_set() {
    let fixture = Fixture::new().await;
    let settings = fixture.settings().await;
    let type_id = stored_type(&settings, "conn-board", "board-agent").await;
    let connection = fixture
        .mint(&settings, &type_id, "board-tm", "bbbbbb")
        .await
        .expect("a connection");
    assert_eq!(offered(&entry_of(&connection)), BOARD_AGENT);
}

/// An unknown type and a corpus type are refused, and neither leaves a run folder or an
/// identity. Fails when the mint writes before the type is read, or keeps the run folder of a
/// refused corpus type. A type whose limit is unknown is not among them: the store refuses to
/// save such a type, so no such row can be made.
#[tokio::test(flavor = "multi_thread")]
async fn a_type_the_mint_cannot_serve_leaves_no_run_or_identity() {
    let fixture = Fixture::new().await;
    let settings = fixture.settings().await;
    let err = fixture
        .mint(&settings, "no-such-type", "builder-un", "cccccc")
        .await
        .expect_err("an unknown type");
    assert!(
        matches!(err, BoardConnectionError::UnknownAgentType { .. }),
        "{err:?}"
    );
    let researcher = stored_type(&settings, "conn-researcher", "researcher").await;
    let err = fixture
        .mint(&settings, &researcher, "researcher-un", "dddddd")
        .await
        .expect_err("a corpus type");
    assert!(
        matches!(
            &err,
            BoardConnectionError::CorpusTypeNotServed { tool, .. } if tool.starts_with("hylla_")
        ),
        "{err:?}"
    );
    for (short_id, name) in [("cccccc", "builder-un"), ("dddddd", "researcher-un")] {
        assert!(
            !fixture.run_folder(short_id).exists(),
            "{name}: no run folder is left"
        );
        assert!(
            settings
                .board_identity(name)
                .await
                .expect("identity")
                .is_none(),
            "{name}: no identity is bound"
        );
    }
}

/// A run folder of this run's name, made before the mint, refuses the mint and is left as it
/// was, and no identity is bound. Fails when the mint reuses or removes a folder it did not make.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_folder_made_before_is_refused_and_kept() {
    const NAME: &str = "builder-old";
    let fixture = Fixture::new().await;
    let settings = fixture.settings().await;
    let type_id = stored_type(&settings, "conn-old", "builder").await;
    let old = fixture.run_folder("gggggg");
    std::fs::create_dir_all(&old).expect("an older run folder");
    std::fs::write(old.join("kept.txt"), "older").expect("an older file");
    let err = fixture
        .mint(&settings, &type_id, NAME, "gggggg")
        .await
        .expect_err("a run folder of that name");
    assert!(
        matches!(
            err,
            BoardConnectionError::RunDir(hylla_harness::RunDirError::RunDirExists { .. })
        ),
        "{err:?}"
    );
    assert_eq!(
        std::fs::read_to_string(old.join("kept.txt")).expect("the older file is kept"),
        "older"
    );
    assert!(
        settings
            .board_identity(NAME)
            .await
            .expect("identity")
            .is_none(),
        "no identity is bound"
    );
}

/// A name an agent record holds is minted: a record is metadata, which the mint's claim does
/// not read. The run folder is made and the identity bound, and the record still holds its
/// name. Fails when the mint reads the agent records. Unix only, as the claim proves its folder
/// only there.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_name_an_agent_record_holds_is_minted() {
    const NAME: &str = "builder-held";
    let fixture = Fixture::new().await;
    let settings = fixture.settings().await;
    let type_id = stored_type(&settings, "conn-held", "builder").await;
    settings
        .agent_record_save(&hylla_settings::NewAgentRecord {
            short_id: ShortId::parse("eeeeee").expect("a short id"),
            name: NAME.to_owned(),
            type_id: type_id.clone(),
            terminal: None,
            start_folder: Utf8PathBuf::from("/agents/eeeeee"),
            hylla_made_start_folder: true,
            working_folder: None,
            started_at: time::OffsetDateTime::now_utc(),
            host: None,
        })
        .await
        .expect("an agent holds the name");
    let connection = fixture
        .mint(&settings, &type_id, NAME, "ffffff")
        .await
        .expect("a record refuses no mint");
    assert_eq!(connection.name, NAME);
    assert!(
        fixture.run_folder("ffffff").is_dir(),
        "the run folder is kept"
    );
    assert!(
        settings
            .board_identity(NAME)
            .await
            .expect("identity")
            .is_some(),
        "the identity is bound"
    );
    assert!(
        settings
            .agent_record_holding_name(NAME)
            .await
            .expect("records")
            .is_some(),
        "the record still holds its name"
    );
}
