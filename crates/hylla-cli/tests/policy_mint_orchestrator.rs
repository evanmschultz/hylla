//! `hylla policy mint` over the shipped orchestrator ceiling, driven through the real binary.
//!
//! Two tiers. The first always runs: it mints, then reads the persisted record back and
//! checks what lagom will enforce. The second is the proof by execution: it launches the
//! EXACT `mcpServers` entry the mint printed — the real `lagom` binary over the real
//! `hylla serve` — and watches reads answer, writes and a foreign branch fail to land, and
//! the calls reach `audit.db`. It needs `lagom` on PATH, which hosted CI does not install, so
//! it is gated rather than silently skipped.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_model::{
    ArtifactRef, ChangeSet, Node, NodeCore, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use hylla_work::{Author, NewWorkNode, WorkEdgeKind, WorkGraph, WorkNodeKind};
use serde_json::{Value, json};

const ARTIFACT: &str = "github.com/hylla-io/orchestrator-policy-fixture";
const BRANCH: &str = "main";
const FOREIGN_BRANCH: &str = "feature-x";
const CARD: &str = "kc-card";
const CLIENT_NAME: &str = "orchestrator-policy-test";

/// Every tool the orchestrator ceiling keeps. The corpus reads carry the full authority
/// triple; the board tools and skill list touch no corpus.
const KEPT: [&str; 14] = [
    "hylla_board_get",
    "hylla_card_archive",
    "hylla_card_move",
    "hylla_card_unarchive",
    "hylla_concept_group",
    "hylla_god_nodes",
    "hylla_graph_nav",
    "hylla_graph_stats",
    "hylla_imports_find",
    "hylla_node_full",
    "hylla_search",
    "hylla_shortest_path",
    "hylla_skill_list",
    "hylla_skill_run",
];
const UNPINNED: [&str; 5] = [
    "hylla_board_get",
    "hylla_card_archive",
    "hylla_card_move",
    "hylla_card_unarchive",
    "hylla_skill_list",
];
/// The kept tools only an unbound serve answers.
const ORCHESTRATOR_ONLY: [&str; 4] = [
    "hylla_board_get",
    "hylla_card_archive",
    "hylla_card_move",
    "hylla_card_unarchive",
];
const PINNED_ARGS: [&str; 3] = ["artifact_id", "branch", "version_pin"];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root")
}

fn ceiling() -> PathBuf {
    repo_root().join("packaging/lagom/orchestrator.toml")
}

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
        },
        version: SnapshotWindow::open(Snapshot::committed(1).expect("band 1")),
        enrichment: None,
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
        std::fs::write(
            dir.path().join("hylla.toml"),
            format!(
                "data_dir = {:?}\n\n[storage]\ndb_path = {:?}\n{}",
                dir.path().join("state").to_str().expect("utf8"),
                db.to_str().expect("utf8"),
                // Nothing here embeds; the declaration only lets `serve` start.
                hylla_test_support::embed_content_declaration("http://127.0.0.1:1/v1"),
            ),
        )
        .expect("write config");

        let storage = hylla_storage_libsql::LibsqlStorage::open_local(&db)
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
            },
            &[(WorkEdgeKind::On, card.id)],
        )
        .await
        .expect("comment");
        Self { dir }
    }

    fn config(&self) -> PathBuf {
        self.dir.path().join("hylla.toml")
    }

    fn mint(&self, session: &str) -> std::process::Output {
        self.mint_with(&Mint::unbound(session))
    }

    fn mint_with(&self, mint: &Mint<'_>) -> std::process::Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_hylla"));
        command
            .arg("--config")
            .arg(self.config())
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

    /// A sealed ceiling identical to the orchestrator's minus its orchestrator-only tools.
    fn reads_only_ceiling(&self) -> PathBuf {
        let mut ceiling = std::fs::read_to_string(ceiling()).expect("read the shipped ceiling");
        for tool in ORCHESTRATOR_ONLY {
            let kept = format!("[tools.{tool}]\npresence = \"keep\"");
            assert!(ceiling.contains(&kept), "the shipped ceiling keeps {tool}");
            ceiling = ceiling.replace(&kept, &format!("[tools.{tool}]\npresence = \"drop\""));
        }
        let path = self.dir.path().join("reads-only.toml");
        std::fs::write(&path, ceiling).expect("write ceiling");
        path
    }
}

/// One `hylla policy mint` invocation's variable inputs.
struct Mint<'a> {
    session: &'a str,
    serve: &'a str,
    branch: &'a str,
    ceiling: PathBuf,
    env: Vec<(&'a str, &'a str)>,
}

impl<'a> Mint<'a> {
    fn unbound(session: &'a str) -> Self {
        Self {
            session,
            serve: "unbound",
            branch: BRANCH,
            ceiling: ceiling(),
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
    assert_eq!(args[0], "refire", "{entry}");
    assert_eq!(args[1], "--record", "{entry}");
    PathBuf::from(args[2].as_str().expect("record path"))
}

/// The mint persists a record lagom can refire, pinning the one branch and a concrete
/// snapshot on every kept corpus read, dropping everything else, and serving unbound.
#[tokio::test(flavor = "multi_thread")]
async fn mint_pins_every_kept_read_to_one_branch_and_drops_writes() {
    let fixture = Fixture::new().await;
    let entry = fixture.minted_entry("orch-a");
    assert_eq!(entry["command"], "lagom", "{entry}");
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
        json!({ NAME: format!("${{{NAME}}}") }),
        "{entry}"
    );
    assert!(
        !String::from_utf8_lossy(&out.stdout).contains(VALUE),
        "the value reached stdout"
    );
    let record = std::fs::read_to_string(record_path(&entry)).expect("record");
    assert!(!record.contains(VALUE), "the value reached mint.json");
}

/// One `lagom refire` session over the minted entry, driven in lock-step.
struct Proxied {
    child: std::process::Child,
    stdin: Option<std::process::ChildStdin>,
    stdout: BufReader<std::process::ChildStdout>,
    next_id: i64,
}

impl Drop for Proxied {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let _ = self.child.wait();
    }
}

impl Proxied {
    fn start(entry: &Value) -> Self {
        let args: Vec<&str> = entry["args"]
            .as_array()
            .expect("args")
            .iter()
            .map(|a| a.as_str().expect("string arg"))
            .collect();
        let mut child = Command::new(entry["command"].as_str().expect("command"))
            .args(args)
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

/// The proving observable, by execution through the real `lagom` and the real `hylla`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "spawns the real `lagom` binary; run with HYLLA_TEST_LAGOM=1 and lagom on PATH"]
async fn minted_entry_serves_the_board_and_confines_the_session_to_one_branch() {
    assert_eq!(
        std::env::var("HYLLA_TEST_LAGOM").as_deref(),
        Ok("1"),
        "set HYLLA_TEST_LAGOM=1 to run this tier; an unset gate must not pass"
    );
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

    let board = session.call("hylla_board_get", json!({}));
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
            "hylla_card_comment",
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
    for refused in ["hylla_graph_edit", "hylla_gdd_commit", "hylla_card_comment"] {
        assert!(
            rows(refused).is_empty(),
            "{refused} never reached the server"
        );
    }
}
