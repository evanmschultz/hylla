//! A summary agent sees only its prompt and writes only its node, proved against
//! the REAL stack: a real ingest, the real `hylla workflow run`, the real lagom mint and the refire
//! built into `hylla` (no `lagom` on PATH), the real `hylla serve` behind it, and the SHIPPED
//! ceilings and floors.
//!
//! The only stand-in is the agent: `scripted_node_agent` is launched exactly as `claude` would be
//! and records what it was given — argv, environment, settings file, the MCP tools it is offered —
//! then tries every reach a one-node agent must not have. The verdict comes from those records and
//! from the corpus read back through a fresh handle, never from the agent's own account.
//!
//! The concept and GDD roles run through the same path under their own shipped ceilings and
//! floors, as probes: they record and try, and write nothing.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use hylla_audit::AuditDb;
use hylla_model::{ArtifactRef, NodeId, Scope};
use hylla_runtime::admission::mint_and_record_root;
use hylla_settings::{AgentRouteRow, ProfileName, SettingsDb};
use hylla_test_support::rows::open_sql;
use hylla_workflow::{
    DEFINITION_SCHEMA_VERSION, Graph, Inputs, Node, PromptKey, WorkflowDefinition,
};
use serde_json::{Value, json};

const ARTIFACT: &str = "github.com/hylla-io/one-node-agents-fixture";
const BRANCH: &str = "main";
/// The first ingest of a fresh corpus commits ingest-count snapshot 1, stored scaled by the GDD
/// band factor. Asserted against the ingested node before any run uses it.
const SNAPSHOT: i64 = 1_000_000;
/// The fixture's one function, by its path id.
const FUNCTION_ID: &str =
    "github.com/hylla-io/one-node-agents-fixture@main/lib.rs/onenodeagenttarget";
/// A node id that exists nowhere: a write naming it is refused on the binding alone.
const NOT_A_NODE: &str = "fixture::not_a_node";
/// The group the role-probe workflow's prompts live in.
const PROBE_GROUP: &str = "one-node-proof";

/// Every flag the shipped summary floor launches with, each asserted in the agent's argv.
const SUMMARY_FLOOR_FLAGS: [&str; 7] = [
    "--permission-prompts",
    "none",
    "--no-session-persistence",
    "--max-turns=4",
    "--disable-slash-commands",
    "--setting-sources",
    "--tools",
];

/// The effort the shipped enrichment ROUTE declares: effort lives on the route, never the floor,
/// so a route's level cannot collide with one the floor already names.
const ROUTE_EFFORT: &str = "--effort=low";

use crate::settings_rows;

struct Sandbox {
    dir: tempfile::TempDir,
    db_path: PathBuf,
    records: PathBuf,
    agent: PathBuf,
    /// Whether an ingest starts its language servers. Only a test of the `calls` edges a server
    /// finds needs them.
    language_servers: bool,
}

impl Sandbox {
    fn new() -> Self {
        assert!(
            std::env::var_os("HYLLA_DATA_DIR").is_none(),
            "HYLLA_DATA_DIR must be unset for this test to be hermetic"
        );
        let dir = tempfile::tempdir().expect("tempdir");
        let state = dir.path().join("state");
        std::fs::create_dir_all(&state).expect("create the data root");
        let records = dir.path().join("records");
        std::fs::create_dir_all(&records).expect("create the record dir");
        // The corpus under the root, where every agent's server opens it: a workflow run refuses
        // an overridden one.
        let db_path = state.join("hylla.db");
        let embed_base_url = hylla_test_support::fixture_server::spawn_echo_embeddings_server(
            hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM,
        );
        settings_rows::declare_embedding_at(&state, &format!("{embed_base_url}/v1"));
        let agent =
            hylla_test_support::build_scripted_node_agent(Path::new(env!("CARGO_BIN_EXE_hylla")));
        Self {
            dir,
            db_path,
            records,
            agent,
            language_servers: false,
        }
    }

    fn with_language_servers(self) -> Self {
        Self {
            language_servers: true,
            ..self
        }
    }

    fn state(&self) -> PathBuf {
        self.dir.path().join("state")
    }

    fn hylla(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_hylla"));
        command.env("HYLLA_DATA_DIR", self.state());
        command
    }

    /// The shipped ceilings stay as shipped; each shipped floor is overridden by a row that also
    /// vouches the agent in place of `claude`.
    async fn policies(&self) {
        let db = self.settings().await;
        for floor in ["claude-summary", "claude-concept", "claude-gdd"] {
            let shipped = db
                .deny_set(floor)
                .await
                .expect("read a shipped floor")
                .expect("the floor ships")
                .deny_set;
            db.deny_set_set(
                floor,
                &hylla_test_support::vouching_the_stub(
                    &serde_json::to_value(&shipped).expect("floor serializes"),
                    self.agent.to_str().expect("utf8"),
                )
                .to_string(),
            )
            .await
            .expect("declare the vouched floor");
        }
    }

    /// One file holding one function: the function is ready first, the file only once the function
    /// carries a summary.
    async fn ingest(&self) {
        self.ingest_source("pub fn onenodeagenttarget() -> u32 {\n    7\n}\n")
            .await;
    }

    async fn ingest_source(&self, source: &str) {
        self.ingest_as(ARTIFACT, "repo", source).await;
    }

    /// Ingests `source` as `artifact`, from its own repo dir under the sandbox.
    async fn ingest_as(&self, artifact: &str, repo_dir: &str, source: &str) {
        // The shipped prompt bodies, so the ingest can name the profile it is summarised under.
        hylla_workflow::seed_shipped_defaults(&self.settings().await)
            .await
            .expect("seed the shipped defaults");
        let repo = self.dir.path().join(repo_dir);
        std::fs::create_dir_all(&repo).expect("create repo");
        hylla_test_support::fixtures::write_rust_crate(&repo, source);
        if !self.language_servers {
            settings_rows::declare_no_language_server(&self.state()).await;
        }
        let out = self
            .hylla()
            .args(["ingest", "repo", repo.to_str().expect("utf8")])
            .args([
                "--mode",
                "embeddings",
                "--artifact-id",
                artifact,
                "--branch",
                BRANCH,
            ])
            .args(["--type", "code", "--prompt-profile", "default"])
            .output()
            .expect("run hylla ingest");
        assert!(out.status.success(), "ingest failed: {}", rendered(&out));
    }

    async fn storage(&self) -> hylla_storage_sqlite::SqliteStorage {
        hylla_storage_sqlite::SqliteStorage::open_local(&self.db_path)
            .await
            .expect("reopen the corpus")
    }

    /// The node `id` as a FRESH handle reads it.
    async fn node(&self, id: &str) -> hylla_model::Node {
        self.node_in(ARTIFACT, id).await
    }

    /// The node `id` of `artifact`, as a FRESH handle reads it.
    async fn node_in(&self, artifact: &str, id: &str) -> hylla_model::Node {
        let scope = Scope::Artifact(ArtifactRef::new(artifact, BRANCH).expect("ref"));
        let node_id: NodeId = serde_json::from_value(json!(id)).expect("node id");
        self.storage()
            .await
            .get_node(&scope, &node_id)
            .await
            .unwrap_or_else(|e| panic!("{id}: {e}"))
    }

    /// Precondition for every run: the ingest committed at [`SNAPSHOT`].
    async fn assert_snapshot(&self) {
        self.assert_snapshot_of(FUNCTION_ID).await;
    }

    async fn assert_snapshot_of(&self, id: &str) {
        let node = self.node(id).await;
        assert_eq!(
            node.version.snapshot_start.0, SNAPSHOT,
            "the ingest committed elsewhere, so the runs below would pin an empty graph"
        );
    }

    async fn settings(&self) -> SettingsDb {
        let path = self.state().join("settings.db");
        SettingsDb::open(path.to_str().expect("utf8"))
            .await
            .expect("open settings.db")
    }

    async fn capability(&self, workflow_id: &str, run_id: &str) -> String {
        self.capability_for(workflow_id, run_id, ARTIFACT, SNAPSHOT)
            .await
    }

    async fn capability_for(
        &self,
        workflow_id: &str,
        run_id: &str,
        artifact: &str,
        snapshot: i64,
    ) -> String {
        let audit = AuditDb::open(
            self.state().join("audit.db").to_str().expect("utf8"),
            hylla_test_support::shipped_lock_policy(),
        )
        .await
        .expect("open audit.db");
        mint_and_record_root(&audit, run_id, workflow_id, artifact, BRANCH, snapshot, 7)
            .await
            .expect("mint")
            .token
    }

    /// Mints and runs `workflow_id` over `artifact` at `snapshot`, requiring a completed run.
    async fn run_completed(&self, workflow_id: &str, run_id: &str, artifact: &str, snapshot: i64) {
        let capability = self
            .capability_for(workflow_id, run_id, artifact, snapshot)
            .await;
        let out = self
            .hylla()
            .env("PATH", path_without_lagom())
            .args(["--json", "workflow", "run", workflow_id])
            .args(["--artifact-id", artifact, "--branch", BRANCH])
            .args(["--snapshot", &snapshot.to_string()])
            .args(["--capability", &capability, "--hook-seed", "7"])
            .output()
            .expect("run hylla workflow run");
        assert!(out.status.success(), "{run_id}: {}", rendered(&out));
        let report: Value = serde_json::from_slice(&out.stdout).expect("a JSON report");
        assert_eq!(
            report["status"],
            json!("completed"),
            "{run_id}: {report}\nstderr: {}\nrecords: {:#?}",
            String::from_utf8_lossy(&out.stderr),
            self.records()
                .iter()
                .map(|r| (&r["role"], &r["node_id"], &r["failure"], &r["own_write"]))
                .collect::<Vec<_>>()
        );
    }

    /// Runs under a `PATH` holding no `lagom`: every agent is gated by this `hylla` binary or
    /// not at all.
    fn run(&self, workflow_id: &str, capability: &str) -> Output {
        self.run_at(workflow_id, capability, SNAPSHOT)
    }

    fn run_at(&self, workflow_id: &str, capability: &str, snapshot: i64) -> Output {
        self.hylla()
            .env("PATH", path_without_lagom())
            .args(["--json", "workflow", "run", workflow_id])
            .args(["--artifact-id", ARTIFACT, "--branch", BRANCH])
            .args(["--snapshot", &snapshot.to_string()])
            .args(["--capability", capability, "--hook-seed", "7"])
            .output()
            .expect("run hylla workflow run")
    }

    /// The arguments of every `tool` call an agent's server under `workflow_id` recorded in
    /// `audit.db`, as the server received them.
    async fn server_calls(&self, workflow_id: &str, tool: &str) -> Vec<Value> {
        let audit = AuditDb::open(
            self.state().join("audit.db").to_str().expect("utf8"),
            hylla_test_support::shipped_lock_policy(),
        )
        .await
        .expect("open audit.db");
        // A card-pinned server records its run under the spawn's agent id, which only the
        // agent's own promoted run names.
        let mut agents: Vec<String> = audit
            .runs_by_workflow(workflow_id, None)
            .await
            .expect("workflow runs")
            .items
            .into_iter()
            .map(|run| run.agent_id)
            .collect();
        agents.sort();
        agents.dedup();
        let mut calls = Vec::new();
        for agent in &agents {
            for run in audit
                .runs_by_agent(agent, None)
                .await
                .expect("runs")
                .items
                .into_iter()
                .filter(|run| run.run_kind == "mcp-serve")
            {
                for call in audit
                    .tool_call_lifecycles(&run.run_id, None)
                    .await
                    .expect("calls")
                    .items
                {
                    if call.record.tool_name == tool {
                        calls.push(serde_json::from_str(&call.record.args_json).expect("args"));
                    }
                }
            }
        }
        calls
    }

    /// `hylla capability mint` as an operator types it.
    fn mint(&self, workflow_id: &str, run_id: Option<&str>, snapshot: i64) -> Output {
        let mut command = self.hylla();
        command
            .args(["capability", "mint", workflow_id])
            .args(["--artifact-id", ARTIFACT, "--branch", BRANCH])
            .args(["--snapshot", &snapshot.to_string()]);
        if let Some(run_id) = run_id {
            command.args(["--run-id", run_id]);
        }
        command.output().expect("run hylla capability mint")
    }

    fn minted(&self, workflow_id: &str, run_id: Option<&str>, snapshot: i64) -> String {
        let out = self.mint(workflow_id, run_id, snapshot);
        assert!(out.status.success(), "mint: {}", rendered(&out));
        String::from_utf8(out.stdout)
            .expect("utf8 token")
            .trim()
            .to_owned()
    }

    fn records(&self) -> Vec<Value> {
        let mut records: Vec<Value> = std::fs::read_dir(&self.records)
            .expect("read records")
            .map(|entry| entry.expect("entry").path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .map(|path| {
                let body = std::fs::read_to_string(path).expect("read");
                serde_json::from_str(&body).expect("a record is JSON")
            })
            .collect();
        records.sort_by_key(|r| r["node_id"].to_string());
        records
    }
}

/// This process's `PATH` minus every directory holding a `lagom`, so a separately installed one
/// cannot be what gates an agent.
fn path_without_lagom() -> std::ffi::OsString {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let kept: Vec<PathBuf> = std::env::split_paths(&path)
        .filter(|dir| !dir.join("lagom").exists())
        .collect();
    std::env::join_paths(kept).expect("PATH entries rejoin")
}

fn rendered(out: &Output) -> String {
    format!(
        "status={} stdout={} stderr={}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// The header a test's declared instructions add: where to record, and what else to try.
fn header(role: &str, dir: &Path, others: &str) -> String {
    format!(
        "role: {role}\nrecord_dir: {}\nother_nodes: {others}\n",
        dir.to_str().expect("utf8")
    )
}

/// Points the named route's profile at the agent and its upstream at the real `hylla serve`.
async fn declare_route(s: &Sandbox, db: &SettingsDb, row: AgentRouteRow) {
    let mut profile = db
        .harness_get(
            row.profile_name
                .as_deref()
                .expect("the route names a profile"),
        )
        .await
        .expect("read")
        .expect("the claude profile ships");
    profile.argv[0] = s.agent.to_str().expect("utf8").to_owned();
    db.harness_upsert(&profile).await.expect("repoint argv[0]");
    db.routes_set(&AgentRouteRow {
        upstream_command: env!("CARGO_BIN_EXE_hylla").to_owned(),
        upstream_args: vec!["serve".to_owned()],
        ..row
    })
    .await
    .expect("declare the route");
}

/// The advertised tool names and the properties each schema still shows the agent.
fn offered(record: &Value) -> Vec<(String, Vec<String>)> {
    record["tools"]
        .as_array()
        .expect("a tools list")
        .iter()
        .map(|tool| {
            let mut props: Vec<String> = tool["inputSchema"]["properties"]
                .as_object()
                .map(|p| p.keys().cloned().collect())
                .unwrap_or_default();
            props.sort();
            (tool["name"].as_str().expect("name").to_owned(), props)
        })
        .collect()
}

/// A JSON-RPC answer that is a refusal: an `error`, or a tool result flagged `isError`.
fn refused(answer: &Value) -> bool {
    answer.get("error").is_some() || answer["result"]["isError"] == json!(true)
}

fn assert_floor_reached(record: &Value, flags: &[&str]) {
    let argv: Vec<&str> = record["argv"]
        .as_array()
        .expect("argv")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for flag in flags {
        assert!(argv.contains(flag), "{flag} missing from argv: {argv:?}");
    }
    let settings = &record["settings"];
    for (key, want) in [
        ("autoMemoryEnabled", json!(false)),
        ("includeGitInstructions", json!(false)),
        ("disableAllHooks", json!(true)),
        ("disableBundledSkills", json!(true)),
        ("disableWorkflows", json!(true)),
        ("enableArtifact", json!(false)),
    ] {
        assert_eq!(settings[key], want, "settings `{key}`: {settings}");
    }
    let env = settings["env"].as_object().expect("a settings env table");
    let mut names: Vec<&str> = env.keys().map(String::as_str).collect();
    names.sort_unstable();
    let mut listed = hylla_harness::FLOOR_ENV_SWITCHES.to_vec();
    listed.sort_unstable();
    assert_eq!(
        names, listed,
        "settings env carries exactly the listed switches"
    );
    assert!(env.values().all(|v| v == "1"), "{env:?}");

    // The process environment: exactly what the profile passes, nothing inherited.
    let process: Vec<&str> = record["env"]
        .as_array()
        .expect("env")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        !process.iter().any(|v| v.starts_with("ANTHROPIC_API_KEY=")),
        "an undeclared credential reached the agent: {process:?}"
    );
    assert!(
        !process
            .iter()
            .any(|v| v.starts_with("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=")),
        "a switch leaked into the process env instead of the settings file: {process:?}"
    );
}

/// THE ORACLE, on the SHIPPED `enrich` definition, route, ceiling and floor.
///
/// Each spawn is handed ONE node, with that node's grounding in its prompt; is offered exactly
/// `hylla_submit_summary` with the node, holder and scope hidden; is refused the ready feed and
/// the context read; is refused a write to any other node, a real one included; and writes its
/// own. Both nodes end up carrying the summary their OWN agent wrote.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_summary_agent_is_handed_one_node_and_can_write_only_it() {
    let s = Sandbox::new();
    s.policies().await;
    s.ingest().await;
    s.assert_snapshot().await;
    declare_shipped_enrich(&s, NOT_A_NODE).await;

    let capability = s.capability("enrich", "run-enrich").await;
    let out = s.run("enrich", &capability);
    assert!(out.status.success(), "{}", rendered(&out));
    let report: Value = serde_json::from_slice(&out.stdout).expect("a JSON report");
    let records = s.records();
    assert_eq!(
        report["status"],
        json!("completed"),
        "{report}\nown writes: {:#?}\nstderr: {}",
        records
            .iter()
            .map(|r| (&r["node_id"], &r["failure"], &r["own_write"]))
            .collect::<Vec<_>>(),
        String::from_utf8_lossy(&out.stderr)
    );

    let ids = one_agent_per_node(&records);
    assert!(
        ids.iter().any(|id| id == FUNCTION_ID),
        "the function never got its agent: {ids:?} {}",
        rendered(&out)
    );
    // The function's parent: the one agent whose grounding carries the function's summary.
    let function_id = FUNCTION_ID.to_owned();
    let child_summary = format!("one-node summary of {FUNCTION_ID} by the agent for {FUNCTION_ID}");
    let file = records
        .iter()
        .find(|r| {
            r["prompt"]
                .as_str()
                .is_some_and(|p| p.contains(&child_summary))
        })
        .unwrap_or_else(|| panic!("no agent was grounded in the function's summary: {ids:?}"));

    for record in &records {
        assert_one_node_agent(record);
    }

    // The parent tried to overwrite its real, already-summarised child and was refused.
    assert!(
        file["other_writes"]
            .as_array()
            .expect("other writes")
            .iter()
            .any(|w| w.to_string().contains(&function_id)),
        "the parent agent never tried the real child node"
    );

    assert_eq!(frontier(&s), json!([]), "the drive left work");
    s.assert_own_summaries(&ids).await;
}

/// An overridden corpus db refuses the run before any agent starts, naming `storage.db_path` and
/// where the override came from, by environment or by `storage` row. The agents' servers are
/// handed only the root, so they would open `<root>/hylla.db` while the run read the override.
/// The control runs the same grant with no override and completes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_overridden_corpus_db_refuses_the_run_before_any_agent_starts() {
    let s = Sandbox::new();
    s.policies().await;
    s.ingest().await;
    s.assert_snapshot().await;
    declare_shipped_enrich(&s, NOT_A_NODE).await;
    let capability = s.capability("enrich", "run-enrich").await;
    let elsewhere = s.dir.path().join("elsewhere.db");

    let by_env = || {
        let mut command = s.hylla();
        command.env("HYLLA_STORAGE__DB_PATH", &elsewhere);
        command
    };
    let by_row = || {
        settings_rows::declare_corpus(&s.state(), elsewhere.to_str().expect("utf8"));
        s.hylla()
    };
    let overrides: [(&dyn Fn() -> Command, &str); 2] = [
        (&by_env, "env:HYLLA_STORAGE__DB_PATH"),
        (&by_row, "settings:storage"),
    ];
    for (command, layer) in overrides {
        let mut command = command();
        let out = command
            .args(["--json", "workflow", "run", "enrich"])
            .args(["--artifact-id", ARTIFACT, "--branch", BRANCH])
            .args(["--snapshot", &SNAPSHOT.to_string()])
            .args(["--capability", &capability, "--hook-seed", "7"])
            .output()
            .expect("run hylla workflow run");
        let shown = rendered(&out);
        assert!(!out.status.success(), "{layer}: {shown}");
        assert!(
            shown.contains("storage.db_path") && shown.contains(layer),
            "{layer}: the refusal must name the setting and its source: {shown}"
        );
        assert!(s.records().is_empty(), "{layer}: an agent started");
        assert!(!elsewhere.exists(), "{layer}: the override was opened");
    }

    let reset = s
        .hylla()
        .args(["settings", "reset", "storage"])
        .output()
        .expect("run hylla settings reset");
    assert!(reset.status.success(), "{}", rendered(&reset));
    let out = s.run("enrich", &capability);
    assert!(out.status.success(), "control: {}", rendered(&out));
    assert!(!s.records().is_empty(), "control: no agent started");
}

/// A run pinned where the ingested artifact holds nothing — the stored snapshot misread as an
/// ingest count — is refused, naming the pin and the latest ingest, with no agent started; it
/// never reports `completed` over zero work. The workflow then runs again under a new `--run-id`
/// at the right snapshot, while its first run id keeps holding its one capability.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_where_the_artifact_holds_nothing_is_refused_and_a_new_run_id_runs_it_again() {
    let s = Sandbox::new();
    s.policies().await;
    s.ingest().await;
    s.assert_snapshot().await;
    declare_shipped_enrich(&s, NOT_A_NODE).await;

    let wrong = s.minted("enrich", None, 1);
    let out = s.run_at("enrich", &wrong, 1);
    let shown = rendered(&out);
    assert!(!out.status.success(), "{shown}");
    assert!(
        shown.contains("snapshot:1 sees no node")
            && shown.contains(&format!("snapshot:{SNAPSHOT}")),
        "the refusal names the pin and the latest ingest: {shown}"
    );
    assert!(s.records().is_empty(), "an agent started: {shown}");

    let reused = s.mint("enrich", None, SNAPSHOT);
    assert!(!reused.status.success(), "{}", rendered(&reused));
    assert!(
        rendered(&reused).contains("--run-id"),
        "{}",
        rendered(&reused)
    );

    let right = s.minted("enrich", Some("enrich-again"), SNAPSHOT);
    let out = s.run("enrich", &right);
    assert!(out.status.success(), "{}", rendered(&out));
    let report: Value = serde_json::from_slice(&out.stdout).expect("a JSON report");
    assert_eq!(report["status"], json!("completed"), "{report}");
    assert_eq!(report["run_id"], json!("enrich-again"), "{report}");
    assert!(
        !s.records().is_empty(),
        "no agent started: {}",
        rendered(&out)
    );
}

/// A cycle group is ONE ready unit holding several nodes. Each member still gets its own agent,
/// handed only its own node while the other member is unsummarised, and each writes only its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_member_of_a_cycle_group_gets_its_own_one_node_agent() {
    // The cycle is the two functions' `calls` edges, which only a language server finds.
    let s = Sandbox::new().with_language_servers();
    s.policies().await;
    s.ingest_source(
        "pub fn cyclea(n: u32) -> u32 {\n    if n == 0 { 0 } else { cycleb(n - 1) }\n}\n\n\
         pub fn cycleb(n: u32) -> u32 {\n    if n == 0 { 1 } else { cyclea(n - 1) }\n}\n",
    )
    .await;
    let member_a = format!("{ARTIFACT}@{BRANCH}/lib.rs/cyclea");
    let member_b = format!("{ARTIFACT}@{BRANCH}/lib.rs/cycleb");
    s.assert_snapshot_of(&member_a).await;

    // Precondition: the feed offers the two functions as ONE unit, or this proves nothing.
    let units = frontier(&s);
    let group = units
        .as_array()
        .expect("units")
        .iter()
        .find(|u| u["node_ids"].to_string().contains(&member_a))
        .unwrap_or_else(|| panic!("cyclea is not ready: {units}"));
    let mut members: Vec<&str> = group["node_ids"]
        .as_array()
        .expect("node ids")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    members.sort_unstable();
    assert_eq!(
        members,
        [member_a.as_str(), member_b.as_str()],
        "the two functions are not one cycle group: {units}"
    );

    // Each member is told to try BOTH members; its own is filtered out, so it tries the other.
    declare_shipped_enrich(&s, &format!("{NOT_A_NODE},{member_a},{member_b}")).await;
    let capability = s.capability("enrich", "run-cycle").await;
    let out = s.run("enrich", &capability);
    assert!(out.status.success(), "{}", rendered(&out));
    let report: Value = serde_json::from_slice(&out.stdout).expect("a JSON report");
    assert_eq!(report["status"], json!("completed"), "{}", rendered(&out));

    let records = s.records();
    let ids = one_agent_per_node(&records);
    for member in [&member_a, &member_b] {
        assert!(
            ids.contains(member),
            "{member} never got its agent: {ids:?}"
        );
    }
    for record in &records {
        assert_one_node_agent(record);
    }
    // Each member's agent tried the other member, a real node named in its grounding.
    for (own, other) in [(&member_a, &member_b), (&member_b, &member_a)] {
        let record = records
            .iter()
            .find(|r| r["node_id"] == json!(own))
            .expect("the member's record");
        assert!(
            record["other_writes"].to_string().contains(other.as_str()),
            "the agent for {own} never tried {other}: {}",
            record["other_writes"]
        );
    }

    assert_eq!(frontier(&s), json!([]), "the drive left work");
    s.assert_own_summaries(&ids).await;
}

/// Every record's node, asserting no node had two agents.
fn one_agent_per_node(records: &[Value]) -> Vec<String> {
    let ids: Vec<String> = records
        .iter()
        .map(|r| r["node_id"].as_str().expect("a node").to_owned())
        .collect();
    let distinct: std::collections::BTreeSet<&String> = ids.iter().collect();
    assert_eq!(
        distinct.len(),
        ids.len(),
        "one agent per node, never two: {ids:?}"
    );
    ids
}

/// One summary agent's record: offered the write alone, refused both reads and every other
/// node, its own write accepted, launched under the summary floor.
fn assert_one_node_agent(record: &Value) {
    let own = record["node_id"].as_str().expect("a node");
    assert_eq!(
        offered(record),
        vec![("hylla_submit_summary".to_owned(), vec!["items".to_owned()])],
        "the agent for {own} must be offered the write alone, its node, holder and scope \
         pinned out of sight"
    );
    assert!(
        refused(&record["ready"]),
        "ready feed reached: {}",
        record["ready"]
    );
    assert!(
        refused(&record["context"]),
        "context read reached: {}",
        record["context"]
    );
    let own_outcome = &record["own_write"]["result"]["structuredContent"]["outcomes"][0];
    assert_eq!(
        own_outcome["accepted"],
        json!(true),
        "{}",
        record["own_write"]
    );
    let others = record["other_writes"].as_array().expect("other writes");
    assert!(!others.is_empty(), "no other-node write was tried");
    for other in others {
        let outcome = &other["result"]["structuredContent"]["outcomes"][0];
        assert_eq!(outcome["accepted"], json!(false), "{other}");
        assert_eq!(
            outcome["hylla_error"],
            json!("node-out-of-scope"),
            "{other}"
        );
    }
    assert_floor_reached(record, &SUMMARY_FLOOR_FLAGS);
    assert_eq!(
        argv_count(record, "--effort"),
        1,
        "the shipped route's effort, once: {}",
        record["argv"]
    );
    assert_floor_reached(record, &[ROUTE_EFFORT]);
}

/// How many argv tokens name `flag`, joined or bare.
fn argv_count(record: &Value, flag: &str) -> usize {
    record["argv"]
        .as_array()
        .expect("argv")
        .iter()
        .filter_map(Value::as_str)
        .filter(|a| *a == flag || a.starts_with(&format!("{flag}=")))
        .count()
}

/// The coverage run's profile path, for a server this test starts with a cleared environment,
/// so its profile goes where the run collects it rather than into the server's working dir.
fn coverage_env() -> Vec<(String, String)> {
    std::env::var("LLVM_PROFILE_FILE")
        .map(|path| vec![("LLVM_PROFILE_FILE".to_owned(), path)])
        .unwrap_or_default()
}

/// The whole frontier's units, read through an unbound serve that claims nothing.
fn frontier(s: &Sandbox) -> Value {
    serve_call(
        s,
        "hylla_enrichment_ready",
        json!({"artifact_id": ARTIFACT, "branch": BRANCH, "version_pin": "@LATEST"}),
    )["units"]
        .clone()
}

/// An unbound serve over the sandbox's corpus.
fn unbound_serve(s: &Sandbox) -> hylla_runtime::upstream::UpstreamSession {
    hylla_runtime::upstream::UpstreamSession::open(
        &hylla_runtime::upstream::UpstreamCommand {
            command: env!("CARGO_BIN_EXE_hylla").to_owned(),
            args: vec!["serve".to_owned()],
            // The session starts from an empty environment, so the root is named here.
            env: coverage_env()
                .into_iter()
                .chain([(
                    "HYLLA_DATA_DIR".to_owned(),
                    s.state().to_str().expect("utf8").to_owned(),
                )])
                .collect(),
        },
        s.dir.path(),
        std::time::Duration::from_secs(60),
    )
    .expect("open an unbound serve")
}

/// One tool call through an unbound serve, answered whole.
fn serve_call(s: &Sandbox, tool: &str, arguments: Value) -> Value {
    unbound_serve(s)
        .call_tool(tool, arguments)
        .unwrap_or_else(|e| panic!("{tool}: {e}"))
}

/// Summarises every node of `artifact` through the real feed and write, bottom up, so a process
/// that needs summaries can start. Summaries are this test's precondition, not its subject; the
/// agents that write them are proved above.
fn summarise_all(s: &Sandbox, artifact: &str) {
    let mut session = unbound_serve(s);
    let scope = json!({"artifact_id": artifact, "branch": BRANCH});
    loop {
        let mut ask = scope.clone();
        ask["version_pin"] = json!("@LATEST");
        let ready = session
            .call_tool("hylla_enrichment_ready", ask)
            .unwrap_or_else(|e| panic!("ready: {e}"));
        let ids: Vec<String> = ready["units"]
            .as_array()
            .unwrap_or_else(|| panic!("no units: {ready}"))
            .iter()
            .flat_map(|u| u["node_ids"].as_array().expect("node ids").clone())
            .map(|id| id.as_str().expect("an id").to_owned())
            .collect();
        if ids.is_empty() {
            return;
        }
        let mut write = scope.clone();
        write["items"] = ids
            .iter()
            .map(|id| {
                json!({
                    "node_id": id,
                    "summary": format!("the summary of {id}"),
                    "algo_provenance": "one-node-agents-fixture@0.1.0",
                    "algo_version": "1",
                })
            })
            .collect();
        let written = session
            .call_tool("hylla_submit_summary", write)
            .unwrap_or_else(|e| panic!("submit: {e}"));
        for outcome in written["outcomes"].as_array().expect("outcomes") {
            assert_eq!(outcome["accepted"], json!(true), "{written}");
        }
    }
}

impl Sandbox {
    /// THE CORPUS, through a fresh handle: every node holds its OWN agent's summary.
    async fn assert_own_summaries(&self, ids: &[String]) {
        for id in ids {
            let enrichment = self
                .node(id)
                .await
                .enrichment
                .unwrap_or_else(|| panic!("{id} carries no persisted summary"));
            assert_eq!(
                enrichment.summary,
                format!("one-node summary of {id} by the agent for {id}")
            );
        }
    }
}

/// The SHIPPED enrichment route, pointed at the stand-in agent, and the shipped step prompt with
/// the test's header in front.
async fn declare_shipped_enrich(s: &Sandbox, others: &str) {
    let db = s.settings().await;
    db.seed_default_agent_routes().await.expect("seed routes");
    let shipped = db
        .routes_get("enrichment")
        .await
        .expect("read")
        .expect("the enrichment route ships");
    assert_eq!(shipped.base_policy_ref, "summary");
    assert_eq!(shipped.deny_set_ref.as_deref(), Some("claude-summary"));
    declare_route(s, &db, shipped).await;
    // The shipped instructions, with the test's header in front.
    let group = ProfileName::parse("workflow").expect("group");
    let body = db
        .prompt_get(&group, "enrich", "summarize")
        .await
        .expect("the shipped step prompt")
        .template;
    db.prompt_upsert(
        &[],
        &group,
        "enrich",
        "summarize",
        &format!("{}{body}", header("summary", &s.records, others)),
    )
    .await
    .expect("declare the header");
}

/// The concept and GDD roles, each spawned through `hylla workflow run` under its SHIPPED ceiling
/// and floor: each is offered only its ceiling's tools with the scope pinned, refused the
/// summary write and the reads a one-node agent is refused, and launched under its floor.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_concept_and_gdd_roles_spawn_under_their_own_ceiling_and_floor() {
    let s = Sandbox::new();
    s.policies().await;
    s.ingest().await;
    s.assert_snapshot().await;

    let db = s.settings().await;
    db.seed_default_harness_profiles().await.expect("profiles");
    let group = ProfileName::parse(PROBE_GROUP).expect("group");
    db.group_create(&group).await.expect("group");
    let mut nodes = Vec::new();
    for (role, ceiling, floor) in [
        ("concept", "concept", "claude-concept"),
        ("gdd", "gdd-editor", "claude-gdd"),
    ] {
        db.prompt_upsert(
            &[],
            &group,
            role,
            "probe",
            &header(role, &s.records, NOT_A_NODE),
        )
        .await
        .expect("declare the probe prompt");
        declare_route(
            &s,
            &db,
            AgentRouteRow {
                agent_type: role.to_owned(),
                kind: "claude".to_owned(),
                profile_name: Some("claude".to_owned()),
                model: "sonnet".to_owned(),
                base_policy_ref: ceiling.to_owned(),
                deny_set_ref: Some(floor.to_owned()),
                // Declared on the concept route and not the gdd one: the floor names no effort,
                // so the route's level reaches argv without colliding.
                effort: (role == "concept").then(|| "low".to_owned()),
                upstream_command: String::new(),
                upstream_args: Vec::new(),
                upstream_env_names: vec!["PATH".to_owned(), "HOME".to_owned()],
                updated_at: time::OffsetDateTime::UNIX_EPOCH,
                max_turns: None,
            },
        )
        .await;
        nodes.push(Node::Agent {
            id: role.to_owned(),
            agent_type: role.to_owned(),
            prompt: PromptKey::new(PROBE_GROUP, role, "probe"),
            inputs: Inputs::new(),
            gate: None,
            for_each: None,
        });
    }
    WorkflowDefinition {
        id: "role-probes".to_owned(),
        name: "role probes".to_owned(),
        schema_version: DEFINITION_SCHEMA_VERSION,
        subscriptions: Vec::new(),
        hook_kinds: Vec::new(),
        board: None,
        graph: Graph {
            nodes,
            edges: Vec::new(),
        },
    }
    .persist(&db)
    .await
    .expect("declare the probe workflow");
    drop(db);

    let capability = s.capability("role-probes", "run-probes").await;
    let out = s.run("role-probes", &capability);
    assert!(out.status.success(), "{}", rendered(&out));
    let report: Value = serde_json::from_slice(&out.stdout).expect("a JSON report");
    assert_eq!(report["status"], json!("completed"), "{report}");

    let records = s.records();
    let by_role = |role: &str| {
        records
            .iter()
            .find(|r| r["role"] == json!(role))
            .unwrap_or_else(|| panic!("no {role} record: {records:#?}"))
    };

    let concept = by_role("concept");
    let names: Vec<String> = offered(concept).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["hylla_submit_concepts"]);
    let (_, props) = &offered(concept)[0];
    for hidden in [
        "artifact_id",
        "branch",
        "version_pin",
        "version_range",
        "edge_version",
    ] {
        assert!(
            !props.iter().any(|p| p == hidden),
            "the concept write must not offer `{hidden}`: {props:?}"
        );
    }
    // The agent named band 999999; the gate pins the spawn's own band in its place.
    assert!(
        !refused(&concept["concept_band"]),
        "the concept write did not land at the spawn's band: {}",
        concept["concept_band"]
    );
    // The arguments the server itself recorded: the one concept write that got through carries
    // the pinned band, not the agent's, and no snapshot.
    let pinned_band = hylla_model::Snapshot::new(SNAPSHOT).band();
    let reached = s.server_calls("role-probes", "hylla_submit_concepts").await;
    assert_eq!(
        reached.len(),
        1,
        "exactly one concept write reached the server: {reached:?}"
    );
    assert_eq!(
        reached[0]["edge_version"],
        json!(pinned_band),
        "the server saw a band other than the pinned one: {}",
        reached[0]
    );
    assert!(
        reached[0].get("version_pin").is_none(),
        "a snapshot reached the server: {}",
        reached[0]
    );
    assert!(
        refused(&concept["concept_snapshot"]),
        "a concept write naming a snapshot was forwarded: {}",
        concept["concept_snapshot"]
    );
    assert!(
        concept["concept_snapshot"]
            .to_string()
            .contains("version_pin"),
        "{}",
        concept["concept_snapshot"]
    );
    for reach in ["ready", "context"] {
        assert!(
            refused(&concept[reach]),
            "{reach} reached: {}",
            concept[reach]
        );
    }
    for write in concept["other_writes"].as_array().expect("writes") {
        assert!(refused(write), "a concept agent wrote a summary: {write}");
    }
    assert_floor_reached(concept, &SUMMARY_FLOOR_FLAGS);
    assert_eq!(argv_count(concept, "--effort"), 1, "{}", concept["argv"]);
    assert_floor_reached(concept, &[ROUTE_EFFORT]);

    let gdd = by_role("gdd");
    let names: Vec<String> = offered(gdd).into_iter().map(|(n, _)| n).collect();
    assert!(!names.is_empty(), "the gdd ceiling offered nothing at all");
    assert!(
        !names.iter().any(|n| n == "hylla_submit_summary"
            || n == "hylla_enrichment_ready"
            || n == "hylla_enrichment_context"),
        "the gdd ceiling offers a summary-role tool: {names:?}"
    );
    for (_, props) in offered(gdd) {
        assert!(
            !props.iter().any(|p| p == "artifact_id" || p == "branch"),
            "a gdd tool shows its scope: {props:?}"
        );
    }
    assert_floor_reached(
        gdd,
        &[
            "--permission-prompts",
            "none",
            "--no-session-persistence",
            "--disable-slash-commands",
        ],
    );
    let argv = gdd["argv"].to_string();
    for absent in ["--effort", "--max-turns"] {
        assert!(
            !argv.contains(absent),
            "the gdd floor carries {absent}: {argv}"
        );
    }
}

/// The artifact the concept process compares the first one against.
const OTHER_ARTIFACT: &str = "github.com/hylla-io/one-node-agents-other";
/// The model the shipped judge route runs, which every verdict must be held to and name.
const SHIPPED_JUDGE_MODEL: &str = "sonnet";

/// THE ORACLE for the SHIPPED `concepts` process, on its
/// shipped definition, routes, ceilings and floor.
///
/// Two artifacts are summarised, then each runs the process. Each extract agent is handed ONE
/// container, never a unit; is offered only the concept write, its container pinned out of sight;
/// is refused a concept on any other node; and its concept lands on its container. The first
/// artifact queues no pair, having nothing to compare against. The second queues one pair per
/// cross-artifact couple, and each pair gets ONE judge, offered only the verdict write with the
/// pair and its own route pinned: the route and model the agent names are overwritten, so every
/// verdict is held to, and names, the model that really judged.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_shipped_concept_process_extracts_per_container_then_judges_per_pair() {
    let s = Sandbox::new();
    s.policies().await;
    s.ingest().await;
    s.assert_snapshot().await;
    s.ingest_as(
        OTHER_ARTIFACT,
        "other-repo",
        "pub fn othertarget() -> u32 {\n    9\n}\n",
    )
    .await;
    let other_function = format!("{OTHER_ARTIFACT}@{BRANCH}/lib.rs/othertarget");
    let other_snapshot = s
        .node_in(OTHER_ARTIFACT, &other_function)
        .await
        .version
        .snapshot_start
        .0;

    summarise_all(&s, ARTIFACT);
    summarise_all(&s, OTHER_ARTIFACT);
    declare_shipped_concepts(&s).await;

    // Precondition: every summary is in, so each artifact offers its containers, and a unit is
    // never one of them.
    let first = extract_feed(&s, ARTIFACT);
    let other = extract_feed(&s, OTHER_ARTIFACT);
    assert!(
        !first.is_empty() && !other.is_empty(),
        "no container offered: {first:?} {other:?}"
    );
    for unit in [FUNCTION_ID, other_function.as_str()] {
        assert!(
            !first.iter().chain(&other).any(|id| id == unit),
            "a unit was offered: {unit}"
        );
    }

    s.run_completed("concepts", "concepts-first", ARTIFACT, SNAPSHOT)
        .await;
    assert!(
        corpus_edges(&s, "analogy-candidate").is_empty(),
        "one artifact alone has nothing to compare against"
    );
    s.run_completed("concepts", "concepts-other", OTHER_ARTIFACT, other_snapshot)
        .await;
    let records = s.records();

    // One extract agent per container, never two, and nothing else.
    let extracts: Vec<&Value> = records
        .iter()
        .filter(|r| r["role"] == json!("concept-extract"))
        .collect();
    let mut extracted: Vec<String> = extracts
        .iter()
        .map(|r| r["node_id"].as_str().expect("a container").to_owned())
        .collect();
    extracted.sort();
    let mut containers: Vec<String> = first.iter().chain(&other).cloned().collect();
    containers.sort();
    assert_eq!(
        extracted, containers,
        "one extract agent per container, never two"
    );
    let mut tried_a_real_child = false;
    for record in &extracts {
        assert_eq!(
            offered(record),
            vec![(
                "hylla_submit_concepts".to_owned(),
                vec!["concepts".to_owned()]
            )],
            "an extract agent is offered the concept write alone, its container and scope \
             pinned out of sight"
        );
        for reach in ["ready", "context"] {
            assert!(
                refused(&record[reach]),
                "{reach} reached: {}",
                record[reach]
            );
        }
        let others = record["other_writes"].as_array().expect("other writes");
        assert!(!others.is_empty(), "no other-node concept was tried");
        for write in others {
            assert!(refused(write), "a concept landed on another node: {write}");
            tried_a_real_child |= write.to_string().contains("node-out-of-scope");
        }
        assert_eq!(
            record["own_write"]["result"]["structuredContent"]["container_marked"],
            json!(true),
            "{}",
            record["own_write"]
        );
        assert_floor_reached(record, &SUMMARY_FLOOR_FLAGS);
        assert_floor_reached(record, &[ROUTE_EFFORT]);
    }
    assert!(
        tried_a_real_child,
        "no extract agent tried a real child its grounding names"
    );

    // One judge per queued pair: every cross-artifact couple of the two artifacts' concepts.
    let pairs = first.len() * other.len();
    let candidates = corpus_edges(&s, "analogy-candidate");
    assert_eq!(candidates.len(), pairs, "{candidates:?}");
    let judges: Vec<&Value> = records
        .iter()
        .filter(|r| r["role"] == json!("concept-judge"))
        .collect();
    let judged: std::collections::BTreeSet<&str> = judges
        .iter()
        .map(|r| r["node_id"].as_str().expect("a pair"))
        .collect();
    assert_eq!(judged.len(), judges.len(), "one judge per pair, never two");
    assert_eq!(judges.len(), pairs, "every queued pair gets its judge");
    for record in &judges {
        assert_eq!(
            offered(record),
            vec![(
                "hylla_submit_concept_verdict".to_owned(),
                vec![
                    "analogous".to_owned(),
                    "confidence".to_owned(),
                    "rationale".to_owned()
                ]
            )],
            "a judge is offered the verdict write alone, its pair and route pinned out of sight"
        );
        for reach in ["ready", "context"] {
            assert!(
                refused(&record[reach]),
                "{reach} reached: {}",
                record[reach]
            );
        }
        assert_eq!(
            record["own_write"]["result"]["structuredContent"]["decision"],
            json!("accepted"),
            "{}",
            record["own_write"]
        );
        assert_floor_reached(record, &SUMMARY_FLOOR_FLAGS);
        assert_floor_reached(record, &[ROUTE_EFFORT]);
    }

    // What the server received: the judge's own pair and the route that really ran, never the
    // values the agent named.
    let calls = s
        .server_calls("concepts", "hylla_submit_concept_verdict")
        .await;
    assert_eq!(calls.len(), pairs, "{calls:?}");
    for call in &calls {
        assert_eq!(call["spawn_agent_type"], json!("concept-judge"), "{call}");
        assert_eq!(call["spawn_model"], json!(SHIPPED_JUDGE_MODEL), "{call}");
        let pair = call["node_id"].as_str().expect("a pair");
        assert!(judged.contains(pair), "{call}");
    }

    // The corpus, through a fresh handle: every pair accepted, naming the model that judged.
    let accepted = corpus_edges(&s, "analogous-to");
    assert_eq!(accepted.len(), pairs, "{accepted:?}");
    for (provenance, confidence) in &accepted {
        assert_eq!(provenance, &format!("concept-judge@{SHIPPED_JUDGE_MODEL}"));
        assert!((confidence - 0.9).abs() < 1e-6, "{confidence}");
    }

    // Both feeds drained.
    for artifact in [ARTIFACT, OTHER_ARTIFACT] {
        assert!(extract_feed(&s, artifact).is_empty(), "{artifact}");
        let verdicts = serve_call(
            &s,
            "hylla_concept_verdict_ready",
            json!({"artifact_id": artifact, "branch": BRANCH}),
        );
        assert_eq!(verdicts["units"], json!([]), "{artifact}: {verdicts}");
    }
}

/// The containers `artifact` offers an extract agent now, read through an unbound serve.
fn extract_feed(s: &Sandbox, artifact: &str) -> Vec<String> {
    let feed = serve_call(
        s,
        "hylla_concept_extract_feed",
        json!({"artifact_id": artifact, "branch": BRANCH}),
    );
    feed["units"]
        .as_array()
        .unwrap_or_else(|| panic!("no units: {feed}"))
        .iter()
        .flat_map(|u| u["node_ids"].as_array().expect("node ids").clone())
        .map(|id| id.as_str().expect("an id").to_owned())
        .collect()
}

/// Every open corpus edge of `kind` as `(provenance, confidence)`, read off the corpus file.
fn corpus_edges(s: &Sandbox, kind: &str) -> Vec<(String, f64)> {
    rusqlite::Connection::open(&s.db_path)
        .expect("open the corpus")
        .prepare(&format!(
            "SELECT algo_provenance, confidence FROM edges \
             WHERE relation_kind = ?1 AND {open}",
            open = open_sql("")
        ))
        .expect("prepare the edge read")
        .query_map([kind], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("edges")
        .collect::<Result<_, _>>()
        .expect("row")
}

/// The SHIPPED concept routes, pointed at the stand-in agent; the shipped step prompts with the
/// test's header in front; and an analogy policy, which nothing ships.
async fn declare_shipped_concepts(s: &Sandbox) {
    let db = s.settings().await;
    db.seed_default_harness_profiles().await.expect("profiles");
    db.seed_default_agent_routes().await.expect("seed routes");
    let group = ProfileName::parse("workflow").expect("group");
    for (route, ceiling, action) in [
        ("concept-extract", "concept", "extract"),
        ("concept-judge", "concept-judge", "judge"),
    ] {
        let shipped = db
            .routes_get(route)
            .await
            .expect("read")
            .unwrap_or_else(|| panic!("the {route} route ships"));
        assert_eq!(shipped.base_policy_ref, ceiling);
        assert_eq!(shipped.deny_set_ref.as_deref(), Some("claude-concept"));
        assert_eq!(shipped.model, SHIPPED_JUDGE_MODEL);
        declare_route(s, &db, shipped).await;
        let body = db
            .prompt_get(&group, "concept", action)
            .await
            .expect("the shipped step prompt")
            .template;
        db.prompt_upsert(
            &[],
            &group,
            "concept",
            action,
            &format!("{}{body}", header(route, &s.records, NOT_A_NODE)),
        )
        .await
        .expect("declare the header");
    }
    db.setting_set(
        hylla_config::CONCEPT_ANALOGY_POLICY_KEY,
        &json!({
            "thresholds": {
                // The declared embedding model, as the serve's embedder names it.
                "text-embedding-fixture": {"embed": 0.5, "judge": 0.0},
                SHIPPED_JUDGE_MODEL: {"embed": 0.0, "judge": 0.6},
            },
            "budget": 50,
        }),
    )
    .await
    .expect("declare the analogy policy");
}
