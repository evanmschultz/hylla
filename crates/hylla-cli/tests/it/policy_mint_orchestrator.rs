//! `hylla policy mint` over the shipped orchestrator ceiling with corpus reads added, driven
//! through the real binary.
//!
//! Two tiers, both always run. The first mints, then reads the persisted record back and
//! checks what lagom will enforce. The second is the proof by execution: it launches the
//! EXACT `mcpServers` entry the mint printed — this `hylla` binary's built-in gate over the
//! real `hylla serve`, with an empty `PATH` so no separate `lagom` can be what answers — and
//! watches reads answer, writes and a foreign branch fail to land, and the calls reach
//! `audit.db`.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::Stdio;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_model::{
    ArtifactRef, ChangeSet, Node, NodeCore, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use hylla_work::{Author, NewWorkNode, WorkEdgeKind, WorkGraph, WorkNodeKind};
use serde_json::{Value, json};

use crate::settings_rows;

const ARTIFACT: &str = "github.com/hylla-io/orchestrator-policy-fixture";
const BRANCH: &str = "main";
const FOREIGN_BRANCH: &str = "feature-x";
const CARD: &str = "kc-card";
const CLIENT_NAME: &str = "orchestrator-policy-test";

/// Every tool [`CEILING`] keeps: the shipped orchestrator's board tools and [`ADDED`]. The corpus
/// reads carry the full authority triple; the board tools and skill list touch no corpus.
const KEPT: [&str; 51] = [
    "hylla_agent_launch",
    "hylla_assignment_report",
    "hylla_assignment_set",
    "hylla_board_agents",
    "hylla_board_available",
    "hylla_board_column_change",
    "hylla_board_columns",
    "hylla_board_embed_failed",
    "hylla_board_embed_retry",
    "hylla_board_entry_get",
    "hylla_board_get",
    "hylla_board_holes",
    "hylla_board_name_remove",
    "hylla_board_next",
    "hylla_board_pending",
    "hylla_board_queue",
    "hylla_board_search",
    "hylla_card_ack",
    "hylla_card_ack_batch",
    "hylla_card_archive",
    "hylla_card_attach",
    "hylla_card_children",
    "hylla_card_comment",
    "hylla_card_create",
    "hylla_card_delete",
    "hylla_card_edit",
    "hylla_card_get",
    "hylla_card_history",
    "hylla_card_move",
    "hylla_card_outline",
    "hylla_card_patch",
    "hylla_card_pin",
    "hylla_card_reparent",
    "hylla_card_style",
    "hylla_card_unarchive",
    "hylla_concept_group",
    "hylla_god_nodes",
    "hylla_graph_nav",
    "hylla_graph_stats",
    "hylla_imports_find",
    "hylla_node_full",
    "hylla_query",
    "hylla_question_answer",
    "hylla_question_ask",
    "hylla_search",
    "hylla_shortest_path",
    "hylla_skill_list",
    "hylla_skill_run",
    "hylla_terminal_close",
    "hylla_terminal_list",
    "hylla_terminal_start",
];
const UNPINNED: [&str; 41] = [
    "hylla_agent_launch",
    "hylla_assignment_report",
    "hylla_assignment_set",
    "hylla_board_agents",
    "hylla_board_available",
    "hylla_board_column_change",
    "hylla_board_columns",
    "hylla_board_embed_failed",
    "hylla_board_embed_retry",
    "hylla_board_entry_get",
    "hylla_board_get",
    "hylla_board_holes",
    "hylla_board_name_remove",
    "hylla_board_next",
    "hylla_board_pending",
    "hylla_board_queue",
    "hylla_board_search",
    "hylla_card_ack",
    "hylla_card_ack_batch",
    "hylla_card_archive",
    "hylla_card_attach",
    "hylla_card_children",
    "hylla_card_comment",
    "hylla_card_create",
    "hylla_card_delete",
    "hylla_card_edit",
    "hylla_card_get",
    "hylla_card_history",
    "hylla_card_move",
    "hylla_card_outline",
    "hylla_card_patch",
    "hylla_card_pin",
    "hylla_card_reparent",
    "hylla_card_style",
    "hylla_card_unarchive",
    "hylla_question_answer",
    "hylla_question_ask",
    "hylla_skill_list",
    "hylla_terminal_close",
    "hylla_terminal_list",
    "hylla_terminal_start",
];
/// The kept tools only an unbound serve answers.
const ORCHESTRATOR_ONLY: [&str; 29] = [
    "hylla_agent_launch",
    "hylla_assignment_set",
    "hylla_board_agents",
    "hylla_board_column_change",
    "hylla_board_columns",
    "hylla_board_embed_failed",
    "hylla_board_embed_retry",
    "hylla_board_get",
    "hylla_board_holes",
    "hylla_board_name_remove",
    "hylla_board_queue",
    "hylla_board_search",
    "hylla_card_archive",
    "hylla_card_attach",
    "hylla_card_create",
    "hylla_card_delete",
    "hylla_card_edit",
    "hylla_card_history",
    "hylla_card_move",
    "hylla_card_patch",
    "hylla_card_pin",
    "hylla_card_reparent",
    "hylla_card_style",
    "hylla_card_unarchive",
    "hylla_question_answer",
    "hylla_question_ask",
    "hylla_terminal_close",
    "hylla_terminal_list",
    "hylla_terminal_start",
];
/// The reads [`CEILING`] adds to the shipped orchestrator ceiling. The shipped one keeps no corpus
/// read, so a launched orch's board connection binds no corpus; a mint here pins them.
const ADDED: [&str; 11] = [
    "hylla_concept_group",
    "hylla_god_nodes",
    "hylla_graph_nav",
    "hylla_graph_stats",
    "hylla_imports_find",
    "hylla_node_full",
    "hylla_query",
    "hylla_search",
    "hylla_shortest_path",
    "hylla_skill_list",
    "hylla_skill_run",
];
const PINNED_ARGS: [&str; 3] = ["artifact_id", "branch", "version_pin"];

/// The ceiling this file mints over, by the name `--ceiling` uses: the shipped orchestrator
/// ceiling and [`ADDED`], declared by [`Fixture::new`].
const CEILING: &str = "orchestrator-with-corpus";
/// The shipped ceiling [`CEILING`] is made from.
const SHIPPED_CEILING: &str = "orchestrator";
/// The shipped ceiling whose one tool, `hylla_submit_concepts`, is pair-shaped: it takes
/// `artifact_id` and `branch` and no snapshot argument.
const PAIR_CEILING: &str = "concept";
const PAIR_TOOL: &str = "hylla_submit_concepts";

fn artifact(branch: &str) -> ArtifactRef {
    ArtifactRef::new(ARTIFACT, branch).expect("artifact ref")
}

fn node(branch: &str, segment: &str) -> Node {
    let artifact = artifact(branch);
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(&artifact).segment(segment).build(),
            scope: Scope::Artifact(artifact),
            kind: "code.Function".into(),
            name: segment.into(),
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
    }
}

fn node_id(branch: &str, segment: &str) -> String {
    NodeIdBuilder::new(&artifact(branch))
        .segment(segment)
        .build()
        .to_string()
}

/// A sandbox with a corpus holding one node on each branch and a work graph holding one card.
struct Fixture {
    dir: tempfile::TempDir,
}

impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("hylla.sqlite3");
        // A declared embedding route, so `serve` starts with nothing off; nothing here embeds.
        settings_rows::declare_serve(
            &dir.path().join("state"),
            db.to_str().expect("utf8"),
            settings_rows::UNREACHABLE_EMBED_BASE_URL,
        );

        let storage = hylla_storage_sqlite::SqliteStorage::open_local(&db)
            .await
            .expect("open corpus");
        storage.ensure_schema().await.expect("schema");
        for (branch, segment) in [(BRANCH, "on_main.rs"), (FOREIGN_BRANCH, "on_feature.rs")] {
            storage
                .apply(ChangeSet {
                    scope: Scope::Artifact(artifact(branch)),
                    evict_file_paths: Vec::new(),
                    nodes: vec![node(branch, segment)],
                    edges: Vec::new(),
                })
                .await
                .expect("seed node");
        }
        drop(storage);

        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
        let state = dir.path().join("state");
        std::fs::create_dir_all(&state).expect("state dir");
        settings_rows::settings_set(
            &state,
            &format!("lagom.policy.{CEILING}"),
            &corpus_ceiling().to_string(),
        );
        let work = WorkGraph::open_at(
            &Utf8PathBuf::from_path_buf(state.join("work.db")).expect("utf8"),
            &cascade,
        )
        .await
        .expect("open work graph");
        let card = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Card,
                    key: CARD.to_owned(),
                    author: Author::new("developer").expect("author"),
                    body: "wire the orchestrator".to_owned(),
                    to: Vec::new(),
                },
                &[],
            )
            .await
            .expect("card");
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "kc-comment".to_owned(),
                author: Author::new("builder").expect("author"),
                body: "tests red first".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, card.id)],
        )
        .await
        .expect("comment");
        Self { dir }
    }

    fn data_dir(&self) -> PathBuf {
        self.dir.path().join("state")
    }

    fn mint(&self, session: &str) -> std::process::Output {
        self.mint_with(&Mint::unbound(session))
    }

    fn mint_with(&self, mint: &Mint<'_>) -> std::process::Output {
        let mut command = settings_rows::command_without_login_shell(env!("CARGO_BIN_EXE_hylla"));
        command
            .env("HYLLA_DATA_DIR", self.data_dir())
            .args(["policy", "mint", "--ceiling"])
            .arg(&mint.ceiling)
            .args([
                "--artifact-id",
                ARTIFACT,
                "--branch",
                mint.branch,
                "--version-pin",
                "@LATEST",
                "--serve",
                mint.serve,
                "--card-scope",
                "free",
                "--session",
                mint.session,
            ]);
        for (name, value) in &mint.env {
            command.args(["--upstream-env", name]).env(name, value);
        }
        command.output().expect("run hylla policy mint")
    }

    /// Mints and returns the printed `mcpServers.hylla` entry.
    fn minted_entry(&self, session: &str) -> Value {
        entry_of(&self.mint(session))
    }

    /// Declares, through `hylla settings set`, a sealed ceiling identical to [`CEILING`] minus
    /// its orchestrator-only tools, and returns its name.
    fn reads_only_ceiling(&self) -> String {
        const NAME: &str = "orchestrator-reads-only";
        let mut document = corpus_ceiling();
        for tool in ORCHESTRATOR_ONLY {
            let presence = &mut document["tools"][tool]["presence"];
            assert_eq!(*presence, "keep", "the shipped ceiling keeps {tool}");
            *presence = json!("drop");
        }
        let out = settings_rows::command_without_login_shell(env!("CARGO_BIN_EXE_hylla"))
            .env("HYLLA_DATA_DIR", self.data_dir())
            .args(["settings", "set", &format!("lagom.policy.{NAME}")])
            .arg(document.to_string())
            .output()
            .expect("run hylla settings set");
        assert!(
            out.status.success(),
            "declare the ceiling: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        NAME.to_owned()
    }
}

/// The document of [`CEILING`]: the shipped orchestrator ceiling with [`ADDED`] kept, search
/// reinforcement pinned off.
fn corpus_ceiling() -> Value {
    let shipped = hylla_settings::shipped_lagom_policies()
        .expect("shipped ceilings")
        .into_iter()
        .find(|p| p.name == SHIPPED_CEILING)
        .expect("the orchestrator ceiling ships")
        .policy;
    let mut document = serde_json::to_value(&shipped).expect("policy serializes");
    document["lagom_policy"] = json!(1);
    for tool in ADDED {
        document["tools"][tool] = json!({"presence": "keep"});
    }
    document["tools"]["hylla_search"]["args"] = json!({"reinforce": {"pin": false}});
    document
}

/// One `hylla policy mint` invocation's variable inputs.
struct Mint<'a> {
    session: &'a str,
    serve: &'a str,
    branch: &'a str,
    ceiling: String,
    env: Vec<(&'a str, &'a str)>,
}

impl<'a> Mint<'a> {
    fn unbound(session: &'a str) -> Self {
        Self {
            session,
            serve: "unbound",
            branch: BRANCH,
            ceiling: CEILING.to_owned(),
            env: Vec::new(),
        }
    }
}

/// The printed `mcpServers.hylla` entry of a successful mint.
fn entry_of(out: &std::process::Output) -> Value {
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "mint failed: {stderr}");
    let printed: Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("stdout is not the JSON entry alone ({e}): {stderr}"));
    printed["mcpServers"]["hylla"].clone()
}

/// The only snapshot the fixture writes, so `@LATEST` must resolve to exactly it.
fn head_pin() -> String {
    format!(
        "snapshot:{}",
        Snapshot::committed(1).expect("band 1").value()
    )
}

fn read_record(entry: &Value) -> Value {
    serde_json::from_slice(&std::fs::read(record_path(entry)).expect("the printed record exists"))
        .expect("record is JSON")
}

fn record_path(entry: &Value) -> PathBuf {
    let args = entry["args"].as_array().expect("args");
    assert_eq!(args[..3], ["lagom-gate", "refire", "--record"], "{entry}");
    PathBuf::from(args[3].as_str().expect("record path"))
}

/// The mint persists a record the gate can refire, pinning the one branch and a concrete
/// snapshot on every kept corpus read, dropping everything else, and serving unbound. The
/// entry launches this `hylla` binary by absolute path: no separate `lagom` is named. The search
/// reinforcement pin is [`corpus_ceiling`]'s own, so it shows that a mint carries a ceiling's
/// argument pin; no shipped ceiling holds that pin.
#[tokio::test(flavor = "multi_thread")]
async fn mint_pins_every_kept_read_to_one_branch_and_drops_writes() {
    let fixture = Fixture::new().await;
    let entry = fixture.minted_entry("orch-a");
    assert_eq!(entry["command"], env!("CARGO_BIN_EXE_hylla"), "{entry}");
    let record = read_record(&entry);

    let policy = &record["resolved"]["policy"];
    assert_eq!(policy["default_presence"], "drop");
    let tools = policy["tools"].as_object().expect("tools");
    let mut kept: Vec<&str> = tools
        .iter()
        .filter(|(_, t)| t["presence"] == "keep")
        .map(|(name, _)| name.as_str())
        .collect();
    kept.sort_unstable();
    assert_eq!(kept, KEPT);

    let version_pin = tools["hylla_node_full"]["args"]["version_pin"]["pin"]
        .as_str()
        .expect("node_full pins a version")
        .to_owned();
    assert_eq!(
        version_pin,
        head_pin(),
        "@LATEST must resolve to the head snapshot before minting"
    );
    for name in KEPT.iter().filter(|n| !UNPINNED.contains(n)) {
        let args = &tools[*name]["args"];
        assert_eq!(args["artifact_id"]["pin"], ARTIFACT, "{name}");
        assert_eq!(args["branch"]["pin"], BRANCH, "{name}");
        assert_eq!(args["version_pin"]["pin"], version_pin.as_str(), "{name}");
    }
    assert_eq!(tools["hylla_search"]["args"]["reinforce"]["pin"], false);

    // Unbound: `hylla_board_get` is refused by any serve that binds a tuple.
    let upstream_args = record["resolved"]["upstream"]["args"]
        .as_array()
        .expect("upstream args");
    assert_eq!(upstream_args.last(), Some(&json!("serve")));
    assert!(
        !upstream_args.iter().any(|a| a == "--branch"),
        "{upstream_args:?}"
    );
    assert_eq!(record["resolved"]["upstream"]["env"], json!([]));

    let again = fixture.mint("orch-a");
    assert!(!again.status.success(), "a reused session must be refused");
    assert!(
        String::from_utf8_lossy(&again.stderr).contains("session-orch-a"),
        "the refusal names the run dir: {}",
        String::from_utf8_lossy(&again.stderr)
    );
}

/// The probed server runs in the session's own workspace, never in the dir the mint was typed
/// in. The probe kills its server, so nothing the server writes on exit can show this; what
/// shows it is a path the server opens relative to its working dir. Here that is the corpus:
/// the `storage` row names it relatively, the mint resolves it against its own dir (the seeded
/// one), and the probed server opening it creates a fresh file wherever it was started.
#[tokio::test(flavor = "multi_thread")]
async fn the_mint_probes_its_server_in_the_session_workspace() {
    const SESSION: &str = "orch-probe-cwd";
    let fixture = Fixture::new().await;
    settings_rows::declare_corpus(&fixture.data_dir(), "hylla.sqlite3");

    let out = settings_rows::command_without_login_shell(env!("CARGO_BIN_EXE_hylla"))
        .env("HYLLA_DATA_DIR", fixture.data_dir())
        .args(["policy", "mint", "--ceiling", CEILING])
        .args(["--artifact-id", ARTIFACT, "--branch", BRANCH])
        .args(["--version-pin", "@LATEST", "--serve", "unbound"])
        .args(["--card-scope", "free", "--session", SESSION])
        .current_dir(fixture.dir.path())
        .output()
        .expect("run hylla policy mint");
    entry_of(&out);

    let workspace = fixture
        .dir
        .path()
        .join(format!("state/agent-runs/runs/session-{SESSION}/workspace"));
    assert!(
        workspace.join("hylla.sqlite3").is_file(),
        "the probed server did not start in the session workspace {}",
        workspace.display()
    );
}

/// A bound serve refuses every orchestrator-only call, so minting one over a ceiling that
/// keeps the board is refused before anything is claimed.
#[tokio::test(flavor = "multi_thread")]
async fn a_bound_serve_over_the_orchestrator_ceiling_is_refused() {
    let fixture = Fixture::new().await;
    let out = fixture.mint_with(&Mint {
        serve: "bound",
        ..Mint::unbound("orch-bound")
    });
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "bound over the board must be refused"
    );
    assert!(out.stdout.is_empty(), "no entry printed on refusal");
    assert!(
        stderr.contains("hylla_board_get") && stderr.contains("--serve unbound"),
        "the refusal names the tool and the fix: {stderr}"
    );
    // Nothing was claimed: the same session name still mints.
    entry_of(&fixture.mint("orch-bound"));
}

/// A bound serve over a ceiling with no orchestrator-only tool carries the whole tuple in
/// the served argv, so the server refuses a call outside it too.
#[tokio::test(flavor = "multi_thread")]
async fn a_bound_serve_carries_the_authority_tuple_in_its_argv() {
    let fixture = Fixture::new().await;
    let entry = entry_of(&fixture.mint_with(&Mint {
        serve: "bound",
        ceiling: fixture.reads_only_ceiling(),
        ..Mint::unbound("orch-bound-reads")
    }));
    let upstream = read_record(&entry)["resolved"]["upstream"]["args"].clone();
    let args: Vec<&str> = upstream
        .as_array()
        .expect("upstream args")
        .iter()
        .map(|a| a.as_str().expect("string arg"))
        .collect();
    let serve = args.iter().position(|a| *a == "serve").expect("serve");
    let pin = head_pin();
    assert_eq!(
        args[serve..],
        [
            "serve",
            "--artifact-id",
            ARTIFACT,
            "--branch",
            BRANCH,
            "--version-pin",
            pin.as_str()
        ],
        "{args:?}"
    );
}

/// A branch holding nothing would mint a session that answers every read with nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_pin_on_a_branch_holding_nothing_is_refused() {
    let fixture = Fixture::new().await;
    let out = fixture.mint_with(&Mint {
        branch: "nope",
        ..Mint::unbound("orch-nope")
    });
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "an empty branch must be refused");
    assert!(out.stdout.is_empty(), "no entry printed on refusal");
    assert!(
        stderr.contains("@nope holds nothing"),
        "the refusal names the empty branch: {stderr}"
    );
}

/// A ceiling name nothing declares is refused by name, and nothing is minted.
#[tokio::test(flavor = "multi_thread")]
async fn an_undeclared_ceiling_name_is_refused() {
    let fixture = Fixture::new().await;
    let out = fixture.mint_with(&Mint {
        ceiling: "orchestrator.toml".to_owned(),
        ..Mint::unbound("orch-undeclared")
    });
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "an undeclared ceiling must refuse");
    assert!(out.stdout.is_empty(), "no entry printed on refusal");
    assert!(
        stderr.contains("orchestrator.toml") && stderr.contains("hylla settings list"),
        "the refusal names the ceiling and where to look: {stderr}"
    );
    entry_of(&fixture.mint("orch-undeclared"));
}

/// The concept ceiling keeps one PAIR-shaped tool. Its record pins the artifact and branch and
/// FORBIDS both snapshot args, so the record itself proves the agent cannot name a snapshot;
/// the bound serve's argv carries the one it runs at.
#[tokio::test(flavor = "multi_thread")]
async fn a_pair_tool_record_forbids_every_snapshot_arg() {
    let fixture = Fixture::new().await;
    let entry = entry_of(&fixture.mint_with(&Mint {
        serve: "bound",
        ceiling: PAIR_CEILING.to_owned(),
        ..Mint::unbound("concept-pair")
    }));
    let record = read_record(&entry);
    let tools = record["resolved"]["policy"]["tools"]
        .as_object()
        .expect("tools");
    let kept: Vec<&str> = tools
        .iter()
        .filter(|(_, t)| t["presence"] == "keep")
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(kept, [PAIR_TOOL]);
    let args = &tools[PAIR_TOOL]["args"];
    assert_eq!(args["artifact_id"]["pin"], ARTIFACT, "{args}");
    assert_eq!(args["branch"]["pin"], BRANCH, "{args}");
    assert_eq!(args["version_pin"], "forbid", "{args}");
    assert_eq!(args["version_range"], "forbid", "{args}");
    let upstream = record["resolved"]["upstream"]["args"].to_string();
    assert!(
        upstream.contains("--version-pin") && upstream.contains(&head_pin()),
        "the bound serve carries the snapshot: {upstream}"
    );
}

/// The entry is redirected into `.mcp.json`, so it carries the NAME for the harness to
/// expand and the value reaches neither it nor the persisted record.
#[tokio::test(flavor = "multi_thread")]
async fn an_upstream_env_value_is_never_written() {
    const NAME: &str = "KC_POLICY_UPSTREAM_TOKEN";
    const VALUE: &str = "kc-secret-value-5f1e";
    let fixture = Fixture::new().await;
    let out = fixture.mint_with(&Mint {
        env: vec![(NAME, VALUE)],
        ..Mint::unbound("orch-env")
    });
    let entry = entry_of(&out);
    assert_eq!(
        entry["env"],
        json!({
            NAME: format!("${{{NAME}}}"),
            "HYLLA_DATA_DIR": fixture.data_dir().to_str().expect("utf8"),
        }),
        "{entry}"
    );
    assert!(
        !String::from_utf8_lossy(&out.stdout).contains(VALUE),
        "the value reached stdout"
    );
    let record = std::fs::read_to_string(record_path(&entry)).expect("record");
    assert!(!record.contains(VALUE), "the value reached mint.json");
}

/// One gate session over the minted entry, driven in lock-step.
struct Proxied {
    child: std::process::Child,
    stdin: Option<std::process::ChildStdin>,
    stdout: BufReader<std::process::ChildStdout>,
    next_id: i64,
    /// The empty directory that is the session's whole `PATH`.
    _no_path: tempfile::TempDir,
}

impl Drop for Proxied {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let _ = self.child.wait();
    }
}

impl Proxied {
    /// Launches `entry` with an EMPTY `PATH`, so nothing named `lagom` can resolve: whatever
    /// gates the session is the program the entry names.
    fn start(entry: &Value) -> Self {
        let args: Vec<&str> = entry["args"]
            .as_array()
            .expect("args")
            .iter()
            .map(|a| a.as_str().expect("string arg"))
            .collect();
        let no_path = tempfile::tempdir().expect("an empty PATH dir");
        // The entry's environment, as the harness reading it would apply it.
        let declared: Vec<(&str, &str)> = entry["env"]
            .as_object()
            .expect("the entry names the root its session serves")
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str().expect("string value")))
            .collect();
        let program = entry["command"].as_str().expect("command");
        let mut child = settings_rows::command_without_login_shell(program)
            .args(args)
            .envs(declared)
            .env("PATH", no_path.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn the minted entry");
        let stdin = child.stdin.take();
        let stdout = BufReader::new(child.stdout.take().expect("stdout"));
        let mut session = Self {
            child,
            stdin,
            stdout,
            next_id: 1,
            _no_path: no_path,
        };
        session.request(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": CLIENT_NAME, "version": "0.1.0"},
            }),
        );
        session.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        session
    }

    fn send(&mut self, message: &Value) {
        let stdin = self.stdin.as_mut().expect("stdin open");
        writeln!(stdin, "{message}").expect("write");
        stdin.flush().expect("flush");
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let mut line = String::new();
        loop {
            line.clear();
            let read = self.stdout.read_line(&mut line).expect("read");
            assert!(read > 0, "the proxy closed stdout before answering id={id}");
            if let Ok(value) = serde_json::from_str::<Value>(line.trim())
                && value.get("id") == Some(&json!(id))
            {
                return value;
            }
        }
    }

    fn call(&mut self, name: &str, arguments: Value) -> Value {
        self.request("tools/call", json!({"name": name, "arguments": arguments}))
    }
}

fn refusal(response: &Value) -> String {
    response
        .get("error")
        .unwrap_or_else(|| panic!("must be refused: {response}"))
        .to_string()
}

/// The `version_pin` observable, by execution through the gate built into `hylla` and the real
/// `hylla serve`, with no `lagom` on PATH: the pair tool advertises no snapshot argument, a call
/// naming one — any value, `null` included — is refused by the gate by name and never reaches
/// the server, and the same call without it does.
#[tokio::test(flavor = "multi_thread")]
async fn a_pair_tool_call_naming_a_version_pin_is_refused_by_lagom() {
    let fixture = Fixture::new().await;
    let entry = entry_of(&fixture.mint_with(&Mint {
        serve: "bound",
        ceiling: PAIR_CEILING.to_owned(),
        ..Mint::unbound("concept-live")
    }));
    let mut session = Proxied::start(&entry);

    let listed = session.request("tools/list", json!({}));
    let tools = listed["result"]["tools"].as_array().expect("tools");
    assert_eq!(tools.len(), 1, "{listed}");
    assert_eq!(tools[0]["name"], PAIR_TOOL);
    let props = tools[0]["inputSchema"]["properties"]
        .as_object()
        .expect("properties");
    for hidden in ["artifact_id", "branch", "version_pin", "version_range"] {
        assert!(
            !props.contains_key(hidden),
            "{PAIR_TOOL} advertises {hidden}"
        );
    }

    let call = json!({ "edge_version": 1, "concepts": [] });
    for (arg, value) in [
        ("version_pin", json!("snapshot:999000000")),
        ("version_pin", Value::Null),
        ("version_range", json!("..snapshot:999000000")),
    ] {
        let mut arguments = call.clone();
        arguments[arg] = value.clone();
        let response = session.call(PAIR_TOOL, arguments);
        assert_eq!(
            response["error"]["code"], -32001,
            "{arg}={value}: {response}"
        );
        assert!(
            refusal(&response).contains(arg),
            "the refusal names `{arg}`: {response}"
        );
    }
    // Control: the same call without a snapshot argument passes lagom and reaches the server.
    let reached = session.call(PAIR_TOOL, call);
    assert_ne!(
        reached["error"]["code"], -32001,
        "a call with no snapshot arg must pass lagom: {reached}"
    );
    drop(session);

    let audit = hylla_audit::AuditDb::open(
        Utf8PathBuf::from_path_buf(fixture.dir.path().join("state").join("audit.db"))
            .expect("utf8"),
        hylla_test_support::shipped_lock_policy(),
    )
    .await
    .expect("open audit.db");
    let mut calls = Vec::new();
    for agent in [CLIENT_NAME, "lagom"] {
        for run in audit.runs_by_agent(agent, None).await.expect("runs").items {
            calls.extend(
                audit
                    .tool_call_lifecycles(&run.run_id, None)
                    .await
                    .expect("calls")
                    .items,
            );
        }
    }
    let reached: Vec<_> = calls
        .iter()
        .filter(|c| c.record.tool_name == PAIR_TOOL)
        .collect();
    assert_eq!(
        reached.len(),
        1,
        "only the call with no snapshot arg reached the server: {reached:?}"
    );
    let args: Value = serde_json::from_str(&reached[0].record.args_json).expect("args json");
    assert!(args.get("version_pin").is_none(), "{args}");
    assert_eq!(
        args["branch"], BRANCH,
        "the server saw the pinned branch: {args}"
    );
}

/// Over the real `hylla serve`, through the gate: `hylla_graph_nav` and
/// `hylla_query` answer in one call on the pinned branch, and a foreign-branch node never
/// reaches either answer.
#[tokio::test(flavor = "multi_thread")]
async fn the_query_surface_answers_in_one_call_on_the_pinned_branch() {
    let fixture = Fixture::new().await;
    let entry = fixture.minted_entry("orch-query");
    let mut session = Proxied::start(&entry);

    let nav = session.call(
        "hylla_graph_nav",
        json!({"start": node_id(BRANCH, "on_main.rs"), "max_hops": 1, "direction": "both"}),
    );
    assert!(nav.get("error").is_none(), "{nav}");
    let nav = &nav["result"]["structuredContent"];
    assert_eq!(
        nav["nodes"][0]["id"],
        node_id(BRANCH, "on_main.rs"),
        "{nav}"
    );
    assert!(
        nav["edges"].as_array().is_some(),
        "edges ride the same answer: {nav}"
    );
    assert_eq!(nav["truncation"]["depth_limited"], false, "{nav}");

    let query = session.call(
        "hylla_query",
        json!({"keyword": {"text": "on_main.rs"}, "graph": {"direction": "both"}}),
    );
    assert!(query.get("error").is_none(), "{query}");
    let query = &query["result"]["structuredContent"];
    let ids: Vec<&str> = query["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|i| i["id"].as_str().expect("id"))
        .collect();
    let main_id = node_id(BRANCH, "on_main.rs");
    assert_eq!(ids, [main_id.as_str()], "{query}");
    assert!(
        !query.to_string().contains("on_feature"),
        "the foreign branch never reaches the answer: {query}"
    );
    let declared = query["declared"].as_array().expect("declared");
    assert!(
        declared.iter().all(|d| d["source"] == "default"),
        "every weight says it is the shipped default: {query}"
    );
}

/// The proving observable, by execution through the gate built into `hylla` and the real
/// `hylla serve`, with no `lagom` on PATH.
#[tokio::test(flavor = "multi_thread")]
async fn minted_entry_serves_the_board_and_confines_the_session_to_one_branch() {
    let fixture = Fixture::new().await;
    let entry = fixture.minted_entry("orch-live");
    let mut session = Proxied::start(&entry);

    let listed = session.request("tools/list", json!({}));
    let tools = listed["result"]["tools"].as_array().expect("tools");
    let mut names: Vec<&str> = tools
        .iter()
        .map(|t| t["name"].as_str().expect("name"))
        .collect();
    names.sort_unstable();
    assert_eq!(names, KEPT, "the session sees exactly the ceiling");
    for tool in tools {
        let props = tool["inputSchema"]["properties"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        for arg in PINNED_ARGS {
            assert!(
                !props.contains_key(arg),
                "{} still advertises pinned `{arg}`",
                tool["name"]
            );
        }
    }

    let board = session.call("hylla_board_get", json!({"include_threads": true}));
    assert!(board.get("error").is_none(), "{board}");
    let cards = &board["result"]["structuredContent"]["cards"];
    assert_eq!(cards[0]["card_id"], CARD, "{board}");
    assert_eq!(
        cards[0]["comments"][0]["body"], "tests red first",
        "{board}"
    );

    let own = session.call(
        "hylla_node_full",
        json!({"id": node_id(BRANCH, "on_main.rs")}),
    );
    assert!(own.get("error").is_none(), "the pinned branch reads: {own}");

    // Naming the other branch outright is overwritten by the pin, so the foreign node is
    // looked up on `main` and is not there.
    let foreign = session.call(
        "hylla_node_full",
        json!({"id": node_id(FOREIGN_BRANCH, "on_feature.rs"), "branch": FOREIGN_BRANCH}),
    );
    let foreign_refusal = refusal(&foreign);
    assert!(
        foreign_refusal.contains("not found") && foreign_refusal.contains("\\\"main\\\""),
        "a foreign-branch read must resolve on main and miss: {foreign_refusal}"
    );

    for (tool, args) in [
        (
            "hylla_graph_edit",
            json!({"artifact_id": ARTIFACT, "branch": BRANCH}),
        ),
        (
            "hylla_gdd_commit",
            json!({"artifact_id": ARTIFACT, "branch": BRANCH, "message": "m", "repo_path": "/tmp"}),
        ),
        (
            "hylla_card_outcome",
            json!({"card_id": CARD, "agent_id": "orch", "body": "b"}),
        ),
    ] {
        let refused = refusal(&session.call(tool, args));
        assert!(
            refused.contains("rejected by lagom") && refused.contains(tool),
            "{tool} must be refused by the proxy: {refused}"
        );
    }
    drop(session);

    let audit = hylla_audit::AuditDb::open(
        Utf8PathBuf::from_path_buf(fixture.dir.path().join("state").join("audit.db"))
            .expect("utf8"),
        hylla_test_support::shipped_lock_policy(),
    )
    .await
    .expect("open audit.db");
    let mut calls = Vec::new();
    for agent in [CLIENT_NAME, "lagom"] {
        for run in audit.runs_by_agent(agent, None).await.expect("runs").items {
            calls.extend(
                audit
                    .tool_call_lifecycles(&run.run_id, None)
                    .await
                    .expect("calls")
                    .items,
            );
        }
    }
    let rows = |name: &str| {
        calls
            .iter()
            .filter(|c| c.record.tool_name == name)
            .collect::<Vec<_>>()
    };
    assert_eq!(rows("hylla_board_get").len(), 1, "board read audited");
    let node_rows = rows("hylla_node_full");
    assert_eq!(node_rows.len(), 2, "both node reads audited: {node_rows:?}");
    for row in &node_rows {
        let args: Value = serde_json::from_str(&row.record.args_json).expect("args json");
        assert_eq!(
            args["branch"], BRANCH,
            "the server saw the pinned branch: {args}"
        );
    }
    for refused in ["hylla_graph_edit", "hylla_gdd_commit", "hylla_card_outcome"] {
        assert!(
            rows(refused).is_empty(),
            "{refused} never reached the server"
        );
    }
}
