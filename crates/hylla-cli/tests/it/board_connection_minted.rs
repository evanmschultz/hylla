//! A board connection minted by the core from an agent type's stored lagom limit, then launched
//! exactly as its written entry says, through this binary's built-in gate with an empty `PATH`.
//!
//! What the agent sees is read from the gate's own `tools/list`; what it writes is read back from
//! the board. The fixture and the session driver are copied from `policy_mint_board.rs`, whose
//! helpers are private to that file.

use std::path::PathBuf;
use std::process::{Child, ChildStdin, Stdio};
use std::time::Duration;

use camino::Utf8PathBuf;
use hylla_config::{
    Cascade, DATA_DIR_VAR, DataDirs, Layer, STORAGE_WRITE_DEFAULTS_TOML, resolve_data_dirs,
};
use hylla_harness::GateProgram;
use hylla_model::{
    ArtifactRef, ChangeSet, Node, NodeCore, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use hylla_runtime::board_connection::{
    BoardConnection, BoardConnectionError, BoardConnectionRequest, mint_board_connection,
};
#[cfg(target_os = "macos")]
use hylla_runtime::{
    DrawAgent, DrawnAgent, MintSaved, MintSavedError, RecordLeft, SavedConnection, board_admission,
    draw_agent, mint_saved,
};
#[cfg(target_os = "macos")]
use hylla_settings::AgentState;
use hylla_settings::{SettingsDb, ShortId};
use hylla_work::{Author, NewWorkNode, WorkGraph, WorkNodeKind};
use serde_json::{Value, json};

use crate::common;
use crate::settings_rows;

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

/// Every tool the shipped `board-agent` ceiling keeps: the builder set and the answer tool.
const BOARD_AGENT: [&str; 22] = [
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
    "hylla_question_answer",
    "hylla_question_ask",
];

/// The agent types Hylla ships, by name.
#[cfg(target_os = "macos")]
const SHIPPED_TYPES: [&str; 5] = ["builder", "orch", "planner", "researcher", "verifier"];

/// What every shipped type's limit keeps: every card and board read, a comment, a new card and a
/// question to the developer. The queue reads are the orch's alone.
#[cfg(target_os = "macos")]
const EVERY_TYPE_KEEPS: [&str; 13] = [
    "hylla_board_columns",
    "hylla_board_entry_get",
    "hylla_board_get",
    "hylla_board_next",
    "hylla_board_pending",
    "hylla_board_search",
    "hylla_card_children",
    "hylla_card_comment",
    "hylla_card_create",
    "hylla_card_get",
    "hylla_card_history",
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

    /// The data dirs of this fixture's data root.
    fn dirs(&self) -> DataDirs {
        let mut cascade = Cascade::new();
        cascade.push(Layer::from_pairs(std::iter::once((
            DATA_DIR_VAR.to_owned(),
            self.data_dir().to_str().expect("utf8").to_owned(),
        ))));
        resolve_data_dirs(&cascade, None).expect("data dirs")
    }

    /// The built `hylla`, which is both the gate and the serve.
    fn program() -> GateProgram {
        GateProgram::new(Utf8PathBuf::from(env!("CARGO_BIN_EXE_hylla")))
            .expect("an absolute program")
    }

    /// Mints the connection for `type_id` as `name`, short id `short_id`, through the core.
    async fn mint(
        &self,
        settings: &SettingsDb,
        type_id: &str,
        name: &str,
        short_id: &str,
    ) -> Result<BoardConnection, BoardConnectionError> {
        let dirs = self.dirs();
        let short_id = ShortId::parse(short_id).expect("a short id");
        let program = Self::program();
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

    /// Draws and saves an agent of `type_id` as starting: under `name` when given, else by the
    /// type's rule. Its start folder is made under this fixture's root.
    #[cfg(target_os = "macos")]
    async fn draw(&self, settings: &SettingsDb, type_id: &str, name: Option<&str>) -> DrawnAgent {
        let start = self.dir.path().join("start");
        std::fs::create_dir_all(&start).expect("the start folder");
        draw_agent(DrawAgent {
            settings: settings.clone(),
            admission: board_admission(&self.dirs()).expect("the sessions folder"),
            type_id: type_id.to_owned(),
            name: name.map(str::to_owned),
            terminal: None,
            start_folder: start.to_str().expect("utf8").to_owned(),
            hylla_made_start_folder: false,
            working_folder: None,
            started_at: std::time::SystemTime::now(),
            host: None,
            take_over: None,
        })
        .await
        .expect("a saved start")
    }

    /// Mints the board entry of the saved start `short_id` through the core.
    #[cfg(target_os = "macos")]
    async fn mint_saved(
        &self,
        settings: &SettingsDb,
        short_id: &ShortId,
        artifact_id: Option<&str>,
    ) -> Result<SavedConnection, MintSavedError> {
        let dirs = self.dirs();
        let program = Self::program();
        mint_saved(MintSaved {
            artifact_id,
            settings,
            dirs: &dirs,
            short_id,
            program: &program,
            server_name: SERVER,
            probe_timeout: Duration::from_secs(30),
        })
        .await
    }
}

/// The state of the record kept under `short_id`; `None` when no record has it.
#[cfg(target_os = "macos")]
async fn record_state(settings: &SettingsDb, short_id: &ShortId) -> Option<AgentState> {
    settings
        .agent_record_get(short_id)
        .await
        .expect("the record read")
        .map(|record| record.state)
}

/// A stored agent type over the ceiling `limit`; answers its id.
async fn stored_type(settings: &SettingsDb, name: &str, limit: &str) -> String {
    let declared = hylla_settings::AgentTypeDeclaration {
        name: name.to_owned(),
        constitutions: Vec::new(),
        lagom_limit: limit.to_owned(),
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
    settings
        .agent_type_upsert(None, &declared.stated())
        .await
        .expect("a stored type")
        .id
}

#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn saved_graph_entry_exposes_only_reads() {
    let fixture = Fixture::new().await;
    let settings = fixture.settings().await;
    assert!(
        settings
            .setting_get(hylla_config::STORAGE_WRITE_ROW)
            .await
            .unwrap()
            .is_none()
    );
    let type_id = stored_type(&settings, "graph-probe", "builder").await;
    let drawn = fixture.draw(&settings, &type_id, Some("graph-probe")).await;
    let start = fixture.dir.path().join("start");
    std::fs::write(
        start.join("guide.md"),
        "# Lighthouse\n\nAn amber lighthouse.\n",
    )
    .unwrap();
    let ingest = || {
        let output = settings_rows::hylla(&fixture.data_dir())
            .args([
                "ingest",
                "repo",
                "--type",
                "code",
                "--prompt-profile",
                "default",
                "--mode",
                "structural",
                "--artifact-id",
                "lighthouse",
            ])
            .arg(&start)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    ingest();
    let corpus = hylla_storage_sqlite::SqliteStorage::open_read_only(
        fixture.dir.path().join("hylla.sqlite3"),
    )
    .await
    .unwrap();
    let guide = corpus
        .nodes_page(
            hylla_model::NodeQuery {
                file_path: Some("guide.md".into()),
                ..Default::default()
            },
            std::num::NonZeroU32::new(32).unwrap(),
            None,
        )
        .await
        .unwrap();
    let ids: Vec<_> = guide.items.into_iter().map(|node| node.core.id).collect();
    assert!(!ids.is_empty(), "the guide must be indexed");
    let before = corpus.activations(&ids).await.unwrap();
    let saved = fixture
        .mint_saved(&settings, &drawn.short_id, Some("lighthouse"))
        .await
        .unwrap();
    let config: Value =
        serde_json::from_slice(&std::fs::read(saved.connection.config_path).unwrap()).unwrap();
    let servers = &config["mcpServers"];
    assert!(servers[SERVER].is_object());
    let graph = &servers["hylla_graph"];
    assert!(
        graph.is_object(),
        "missing separate graph entry: {}",
        saved.graph
    );
    assert_eq!(
        offered(graph),
        [
            "hylla_god_nodes",
            "hylla_graph_nav",
            "hylla_graph_stats",
            "hylla_imports_find",
            "hylla_node_full",
            "hylla_query",
            "hylla_search",
            "hylla_shortest_path"
        ]
    );
    let mut session = Gated::spawn(graph);
    session.initialize();
    let stats = session.call("hylla_graph_stats", json!({}));
    assert!(
        stats["result"]["content"].is_array() && stats["result"]["isError"] != true,
        "{stats}"
    );
    for args in [
        json!({"query":"lighthouse"}),
        json!({"query":"lighthouse", "reinforce":true}),
    ] {
        let search = session.call("hylla_search", args.clone());
        let hits = search["result"]["structuredContent"]["items"]
            .as_array()
            .unwrap_or_else(|| panic!("{search}"));
        assert!(!hits.is_empty(), "{search}");
        for hit in hits {
            assert!(ids.iter().any(|id| hit["id"] == id.to_string()), "{hit}");
        }
        assert_eq!(corpus.activations(&ids).await.unwrap(), before, "{args}");
    }
    let id = ids[0].to_string();
    for (tool, args) in [
        ("hylla_graph_nav", json!({"start":id,"max_hops":1})),
        ("hylla_query", json!({"keyword":{"text":"lighthouse"}})),
        ("hylla_graph_stats", json!({})),
        ("hylla_god_nodes", json!({"limit":3})),
        ("hylla_imports_find", json!({"import_name":"lighthouse"})),
        ("hylla_node_full", json!({"id":id})),
        ("hylla_search", json!({"query":"lighthouse"})),
        ("hylla_shortest_path", json!({"from":id,"to":id})),
    ] {
        let reply = session.call(tool, args);
        assert_eq!(
            reply["result"]["structuredContent"]["read_at"], 1_000_000,
            "{tool}: {reply}"
        );
    }
    let conflict = session.call("hylla_graph_stats", json!({"branch":"another"}));
    // Lagom replaces caller-supplied pins rather than rejecting the entire call.
    assert_eq!(conflict["result"], stats["result"], "{conflict}");
    for name in [
        "hylla_graph_edit",
        "hylla_card_create",
        "hylla_ingest",
        "hylla_settings_model_set",
    ] {
        let reply = session.call(name, json!({}));
        assert!(is_lagom_refusal(&reply, name), "{name}: {reply}");
    }
    std::fs::write(start.join("pier.md"), "# Pier\n\nA blue boat.\n").unwrap();
    ingest();
    let refreshed = session.call("hylla_graph_stats", json!({}));
    assert_eq!(
        refreshed["result"]["structuredContent"]["read_at"],
        2_000_000
    );
    assert_eq!(stats["result"]["structuredContent"]["node_count"], 3);
    assert_eq!(
        refreshed["result"]["structuredContent"]["node_count"], 5,
        "{refreshed}"
    );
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
        let program = entry["command"].as_str().expect("command");
        let mut child = settings_rows::command_without_login_shell(program)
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
    settings
        .lagom_policy_set(
            "conn-corpus",
            r#"{"lagom_policy":1,"default_presence":"drop","tools":{"hylla_search":{"presence":"keep"}}}"#,
        )
        .await
        .expect("a ceiling keeping a corpus tool");
    let corpus = stored_type(&settings, "conn-corpus", "conn-corpus").await;
    let err = fixture
        .mint(&settings, &corpus, "corpus-un", "dddddd")
        .await
        .expect_err("a corpus type");
    assert!(
        matches!(
            &err,
            BoardConnectionError::CorpusTypeNotServed { tool, .. } if tool.starts_with("hylla_")
        ),
        "{err:?}"
    );
    for (short_id, name) in [("cccccc", "builder-un"), ("dddddd", "corpus-un")] {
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

// The name-lock read exists only on macOS: the tests gated for it start or draw an agent.
/// One launch: a drawn start's entry is minted from its saved record. The run folder is named
/// by the record's short id, the entry binds the record's name, and the record stays starting.
///
/// Red: in `mint_saved` in `crates/hylla-runtime/src/board_connection.rs`, the line
/// `        name: &agent.name,` becomes `        name: "other",`.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn one_launch_mints_the_entry_of_the_saved_name_and_short_id() {
    let fixture = Fixture::new().await;
    let settings = fixture.settings().await;
    let type_id = stored_type(&settings, "saved-builder", "builder").await;
    let drawn = fixture.draw(&settings, &type_id, None).await;
    let saved = fixture
        .mint_saved(&settings, &drawn.short_id, None)
        .await
        .expect("an entry");
    assert_eq!(saved.short_id, drawn.short_id);
    assert_eq!(saved.name, drawn.name);
    assert_eq!(saved.type_id, type_id);
    assert_eq!(saved.start_folder, fixture.dir.path().join("start"));
    assert_eq!(saved.working_folder, None);
    assert!(saved.graph.starts_with("No graph:"), "{}", saved.graph);
    assert!(
        saved.graph.contains("no git origin") && saved.graph.contains("the name used to ingest"),
        "{}",
        saved.graph
    );
    let config: Value =
        serde_json::from_slice(&std::fs::read(&saved.connection.config_path).unwrap()).unwrap();
    assert!(config["mcpServers"].get("hylla_graph").is_none());
    assert_eq!(saved.connection.name, drawn.name);
    let folder = fixture.run_folder(drawn.short_id.as_str());
    assert_eq!(saved.connection.run.root().as_std_path(), folder);
    assert_eq!(
        saved.connection.config_path,
        folder.join("claude").join("board.json")
    );
    let args = strings(&entry_of(&saved.connection)["args"]);
    assert!(
        args.windows(2)
            .any(|pair| pair[0] == "--board-channel" && pair[1] == drawn.name),
        "the entry binds the saved name: {args:?}"
    );
    assert_eq!(
        record_state(&settings, &drawn.short_id).await,
        Some(AgentState::Starting)
    );
}

/// A mint that refuses removes the saved record and leaves no run folder. The name given is
/// the person's, which the mint refuses before its probe.
///
/// Red: in `mint_saved`, inside the `else` of the failed mint, the line
/// `                remove_saved(ask.settings, &agent.short_id).await` becomes
/// `                RecordLeft::LeftAsFound`.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_mint_removes_the_saved_record() {
    let fixture = Fixture::new().await;
    let settings = fixture.settings().await;
    let type_id = stored_type(&settings, "saved-person", "builder").await;
    let drawn = fixture
        .draw(&settings, &type_id, Some(hylla_work::DEVELOPER))
        .await;
    let err = fixture
        .mint_saved(&settings, &drawn.short_id, None)
        .await
        .expect_err("the person's name");
    assert!(
        matches!(
            &err,
            MintSavedError::Mint {
                source: BoardConnectionError::Person { .. },
                record: RecordLeft::Removed,
            }
        ),
        "{err:?}"
    );
    assert_eq!(record_state(&settings, &drawn.short_id).await, None);
    assert!(
        !fixture.run_folder(drawn.short_id.as_str()).exists(),
        "no run folder is left"
    );
}

/// A record that is living already is refused, and nothing is minted or removed.
///
/// Red: in `mint_saved`, the line `    if record.state != AgentState::Starting {` becomes
/// `    if false {`.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn a_mint_for_a_living_record_is_refused() {
    let fixture = Fixture::new().await;
    let settings = fixture.settings().await;
    let type_id = stored_type(&settings, "saved-living", "builder").await;
    let drawn = fixture.draw(&settings, &type_id, None).await;
    settings
        .agent_record_mark_living(&drawn.short_id)
        .await
        .expect("living");
    let err = fixture
        .mint_saved(&settings, &drawn.short_id, None)
        .await
        .expect_err("a living record");
    assert!(
        matches!(
            &err,
            MintSavedError::NotStarting {
                state: AgentState::Living,
                ..
            }
        ),
        "{err:?}"
    );
    assert!(
        !fixture.run_folder(drawn.short_id.as_str()).exists(),
        "nothing is minted"
    );
    assert_eq!(
        record_state(&settings, &drawn.short_id).await,
        Some(AgentState::Living)
    );
}

/// A second mint of one saved start finds the first's run folder, and leaves the record and
/// that folder as found: they belong to the launch already running.
///
/// Red: in `mint_saved`, the line `                RecordLeft::LeftAsFound` becomes
/// `                remove_saved(ask.settings, &agent.short_id).await`.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn a_second_mint_of_one_saved_start_leaves_the_record() {
    let fixture = Fixture::new().await;
    let settings = fixture.settings().await;
    let type_id = stored_type(&settings, "saved-twice", "builder").await;
    let drawn = fixture.draw(&settings, &type_id, None).await;
    let first = fixture
        .mint_saved(&settings, &drawn.short_id, None)
        .await
        .expect("the first entry");
    let err = fixture
        .mint_saved(&settings, &drawn.short_id, None)
        .await
        .expect_err("a second mint");
    assert!(
        matches!(
            &err,
            MintSavedError::Mint {
                source: BoardConnectionError::RunDir(
                    hylla_harness::RunDirError::RunDirExists { .. }
                ),
                record: RecordLeft::LeftAsFound,
            }
        ),
        "{err:?}"
    );
    assert_eq!(
        record_state(&settings, &drawn.short_id).await,
        Some(AgentState::Starting)
    );
    assert!(
        first.connection.config_path.exists(),
        "the first entry is kept"
    );
}

/// A name a live session holds after the draw is refused as already connected, and the saved
/// record is removed.
///
/// Red: in `mint_saved`, the line `BoardConnectionError::RunDir(RunDirError::RunDirExists { .. })`
/// gets ` | BoardConnectionError::Claim(_)` at its end, so a held name is left as found.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn a_held_name_is_refused_already_connected() {
    let fixture = Fixture::new().await;
    let settings = fixture.settings().await;
    let type_id = stored_type(&settings, "saved-held", "builder").await;
    let drawn = fixture.draw(&settings, &type_id, None).await;
    let sessions = fixture.dirs().board_sessions().path.into_std_path_buf();
    let held = hylla_settings::claim_board_name(&sessions, &drawn.name).expect("a live session");
    let err = fixture
        .mint_saved(&settings, &drawn.short_id, None)
        .await
        .expect_err("a held name");
    assert!(
        matches!(
            &err,
            MintSavedError::Mint {
                source: BoardConnectionError::Claim(
                    hylla_settings::BoardNameClaimError::Taken { .. }
                ),
                record: RecordLeft::Removed,
            }
        ),
        "{err:?}"
    );
    assert!(
        err.to_string().contains("is already connected"),
        "the words say so: {err}"
    );
    assert_eq!(record_state(&settings, &drawn.short_id).await, None);
    drop(held);
}

/// The settings of `fixture` with the shipped start rows and agent types seeded.
#[cfg(target_os = "macos")]
async fn shipped_settings(fixture: &Fixture) -> SettingsDb {
    let settings = fixture.settings().await;
    settings
        .seed_default_start_rows()
        .await
        .expect("the shipped start rows");
    settings
        .seed_default_agent_types()
        .await
        .expect("the shipped agent types");
    settings
}

/// The id of the stored agent type `name`.
#[cfg(target_os = "macos")]
async fn type_id_of(settings: &SettingsDb, name: &str) -> String {
    settings
        .agent_type_get_by_name(name)
        .await
        .expect("the type read")
        .unwrap_or_else(|| panic!("the shipped type {name}"))
        .id
}

/// Each type Hylla ships launches: a draw saves its start, and the mint makes its board
/// connection over its shipped limit with no corpus refusal. The connection offers every board
/// read, a comment, a new card and a question, and nothing its limit drops. No agent program
/// starts: the session is this test's own.
///
/// Red: in `seed/lagom_policies.json`, add `"hylla_search": { "presence": "keep" }` to the tools
/// of the `researcher` limit, so its mint is refused as a corpus type.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn every_shipped_type_launches_with_its_board_connection() {
    let fixture = Fixture::new().await;
    let settings = shipped_settings(&fixture).await;
    let ceilings = hylla_settings::shipped_lagom_policies().expect("the shipped ceilings");
    for name in SHIPPED_TYPES {
        let type_id = type_id_of(&settings, name).await;
        let limit = settings
            .agent_type_get(&type_id)
            .await
            .expect("the type read")
            .expect("the type")
            .declaration
            .lagom_limit;
        let drawn = fixture.draw(&settings, &type_id, None).await;
        let saved = fixture
            .mint_saved(&settings, &drawn.short_id, None)
            .await
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let offered = offered(&entry_of(&saved.connection));
        let ceiling = ceilings
            .iter()
            .find(|c| c.name == limit)
            .unwrap_or_else(|| panic!("{name}: the limit {limit} ships"));
        let document = serde_json::to_value(&ceiling.policy).expect("a policy serializes");
        let kept: Vec<&str> = document["tools"]
            .as_object()
            .expect("tools")
            .iter()
            .filter(|(_, tool)| tool["presence"] == "keep")
            .map(|(tool, _)| tool.as_str())
            .collect();
        for tool in EVERY_TYPE_KEEPS {
            assert!(
                offered.iter().any(|o| o == tool),
                "{name} is offered {tool}: {offered:?}"
            );
        }
        for tool in &offered {
            assert!(
                kept.contains(&tool.as_str()),
                "{name} is offered {tool}, which its limit {limit} drops"
            );
        }
    }
}

/// The shipped orch type names its agents `{type}{n}`: the first orch drawn is `orch1`, and a
/// second drawn while the first is starting is `orch2`. A builder draws as before. This is a
/// draw and saves the starts; it makes no connection.
///
/// Red: in `seed/agent_types.json`, set the orch's `"naming_rule"` back to `"{type}"`.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn the_shipped_orch_draws_orch1_then_orch2() {
    let fixture = Fixture::new().await;
    let settings = shipped_settings(&fixture).await;
    let orch = type_id_of(&settings, "orch").await;
    let builder = type_id_of(&settings, "builder").await;
    let first = fixture.draw(&settings, &orch, None).await;
    let second = fixture.draw(&settings, &orch, None).await;
    let built = fixture.draw(&settings, &builder, None).await;
    assert_eq!(
        [
            first.name.as_str(),
            second.name.as_str(),
            built.name.as_str(),
        ],
        ["orch1", "orch2", "builder1"]
    );
    for drawn in [&first, &second, &built] {
        assert_eq!(
            record_state(&settings, &drawn.short_id).await,
            Some(AgentState::Starting),
            "{} is saved as starting",
            drawn.name
        );
    }
}
