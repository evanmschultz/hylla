//! A desktop-only install needs nothing else on the machine (DL-399 item 1): an agent the app
//! spawns reaches Hylla's tools through the app binary alone — its lagom gate AND the MCP server
//! behind it — with no `hylla` and no `lagom` anywhere on `PATH`.
//!
//! Driven through the app's own start seam ([`WorkflowStarter`]) with the app binary as the host's
//! program, exactly as `hylla.rs` wires it. The one stand-in is the agent: `scripted_node_agent`
//! is launched as `claude` would be, opens its `.mcp.json` entry, lists the tools and calls one.
//! The verdict comes from what the SERVER wrote into `audit.db`, never the agent's own account.
//!
//! The control is the same run over a route naming bare `hylla`: with `PATH` scrubbed it must
//! refuse, which is what shows the placeholder, not a stray install, carried the passing run.

use std::path::{Path, PathBuf};

use hylla_config::{resolve_data_dirs, Cascade, Layer};
use hylla_fe_api::workflow_start::{WorkflowStartError, WorkflowStarter};
use hylla_fe_api::{AuditDb, Author, GateProgram, WorkflowStartRequest};
use hylla_settings::{AgentRouteRow, ProfileName, SettingsDb, HYLLA_PLACEHOLDER};
use hylla_workflow::{
    Graph, Inputs, Node, PromptKey, WorkflowDefinition, DEFINITION_SCHEMA_VERSION,
};
use serde_json::{json, Value};

const APP: &str = env!("CARGO_BIN_EXE_hylla-app");
const ARTIFACT: &str = "github.com/hylla-io/app-serve-fixture";
const BRANCH: &str = "main";
/// An empty corpus's head: the server pins `@LATEST` to it, so a write bound past it is refused.
const SNAPSHOT: i64 = 0;
const WORKFLOW: &str = "app-serve-probe";
const ROLE: &str = "concept";
const GROUP: &str = "app-serve-proof";

const ISOLATED_CASE: &str = "HYLLA_APP_SERVE_ISOLATED_CASE";

fn in_isolated_process(case: &str) -> bool {
    if std::env::var(ISOLATED_CASE).as_deref() == Ok(case) {
        return true;
    }
    let before = ["PATH", "HOME", "HYLLA_DATA_DIR"].map(std::env::var_os);
    let output = std::process::Command::new(std::env::current_exe().expect("test executable"))
        .args(["--exact", case, "--nocapture", "--test-threads=1"])
        .env(ISOLATED_CASE, case)
        .output()
        .expect("run isolated app-serve case");
    assert_eq!(
        before,
        ["PATH", "HOME", "HYLLA_DATA_DIR"].map(std::env::var_os),
        "the parent test process environment changed"
    );
    assert!(
        output.status.success(),
        "isolated case {case} failed: {}\nstdout: {}\nstderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("1 passed; 0 failed"),
        "child did not execute its exact case: {stdout}"
    );
    false
}

struct Sandbox {
    _dir: tempfile::TempDir,
    state: PathBuf,
    records: PathBuf,
    empty_path: PathBuf,
    agent: PathBuf,
}

impl Sandbox {
    /// Builds the agent while the real `PATH` still reaches cargo, then scrubs this process's
    /// environment: every spawn below inherits only what it declares from here.
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let state = dir.path().join("state");
        let records = dir.path().join("records");
        let empty_path = dir.path().join("empty-path");
        let home = dir.path().join("home");
        for d in [&state, &records, &empty_path, &home] {
            std::fs::create_dir_all(d).expect("create a sandbox dir");
        }
        let agent = hylla_test_support::build_scripted_node_agent(Path::new(APP));
        assert!(
            std::env::var_os(ISOLATED_CASE).is_some(),
            "sandbox requires an isolated child"
        );
        // SAFETY: the child selects exactly one test and has not started its runtime or workers.
        unsafe {
            std::env::set_var("PATH", &empty_path);
            std::env::set_var("HOME", &home);
            std::env::remove_var("HYLLA_DATA_DIR");
        }
        Self {
            _dir: dir,
            state,
            records,
            empty_path,
            agent,
        }
    }

    fn at(&self, name: &str) -> String {
        self.state.join(name).to_str().expect("utf8").to_owned()
    }

    /// The host cascade `hylla.rs` builds, rooted in the sandbox.
    fn cascade(&self) -> Cascade {
        let mut cascade = Cascade::new();
        for layer in [
            hylla_config::WEIGHTS_DEFAULTS_TOML,
            hylla_config::EMBED_BATCH_DEFAULTS_TOML,
            hylla_config::STORAGE_WRITE_DEFAULTS_TOML,
            hylla_config::WORKFLOW_RUN_DEFAULTS_TOML,
            hylla_config::SPLIT_DEFAULTS_TOML,
        ] {
            cascade.push(Layer::defaults(layer).expect("shipped defaults"));
        }
        cascade.push(
            Layer::defaults(&format!(
                "data_dir = {:?}\n",
                self.state.to_str().expect("utf8")
            ))
            .expect("data_dir layer"),
        );
        cascade
    }

    /// One concept-role agent under the SHIPPED concept ceiling and floor, routed through the
    /// SHIPPED enrichment route's upstream declaration.
    async fn declare(&self, settings: &SettingsDb) {
        settings
            .seed_default_agent_routes()
            .await
            .expect("seed the shipped routes");
        hylla_workflow::seed_shipped_defaults(settings)
            .await
            .expect("seed the shipped defaults");
        // The server refuses to start without a declared embedding route; never dialled here.
        for (key, row) in hylla_test_support::embed_content_rows("http://127.0.0.1:1/v1") {
            let row: Value = serde_json::from_str(&row).expect("fixture row json");
            settings
                .setting_set(key, &row)
                .await
                .expect("declare the embedding route");
        }
        let floor = settings
            .deny_set("claude-concept")
            .await
            .expect("read the shipped floor")
            .expect("the floor ships")
            .deny_set;
        settings
            .deny_set_set(
                "claude-concept",
                &hylla_test_support::vouching_the_stub(
                    &serde_json::to_value(&floor).expect("floor serializes"),
                    self.agent.to_str().expect("utf8"),
                )
                .to_string(),
            )
            .await
            .expect("vouch the agent on the floor");
        let mut profile = settings
            .harness_get("claude")
            .await
            .expect("read the profile")
            .expect("the claude profile ships");
        profile.argv[0] = self.agent.to_str().expect("utf8").to_owned();
        settings
            .harness_upsert(&profile)
            .await
            .expect("launch the agent in place of claude");

        let group = ProfileName::parse(GROUP).expect("group");
        settings.group_create(&group).await.expect("prompt group");
        settings
            .prompt_upsert(
                &[],
                &group,
                ROLE,
                "probe",
                &format!(
                    "role: {ROLE}\nrecord_dir: {}\nother_nodes: fixture::not_a_node\n",
                    self.records.to_str().expect("utf8")
                ),
            )
            .await
            .expect("declare the probe prompt");
        WorkflowDefinition {
            id: WORKFLOW.to_owned(),
            name: "app serve probe".to_owned(),
            schema_version: DEFINITION_SCHEMA_VERSION,
            subscriptions: Vec::new(),
            hook_kinds: Vec::new(),
            board: None,
            graph: Graph {
                nodes: vec![Node::Agent {
                    id: ROLE.to_owned(),
                    agent_type: ROLE.to_owned(),
                    prompt: PromptKey::new(GROUP, ROLE, "probe"),
                    inputs: Inputs::new(),
                    gate: None,
                    for_each: None,
                }],
                edges: Vec::new(),
            },
        }
        .persist(settings)
        .await
        .expect("declare the probe workflow");
    }

    /// The shipped route's upstream on a concept route, `upstream_command` replaced by `command`.
    async fn route(&self, settings: &SettingsDb, command: &str) {
        self.route_with(settings, command, None).await;
    }

    /// As [`Self::route`], `upstream_args` replaced by `args` when given.
    async fn route_with(&self, settings: &SettingsDb, command: &str, args: Option<&[&str]>) {
        let shipped = settings
            .routes_get("enrichment")
            .await
            .expect("read the shipped route")
            .expect("the enrichment route ships");
        let upstream_args = args.map_or_else(
            || shipped.upstream_args.clone(),
            |args| args.iter().map(|a| (*a).to_owned()).collect(),
        );
        settings
            .routes_set(&AgentRouteRow {
                agent_type: ROLE.to_owned(),
                base_policy_ref: "concept".to_owned(),
                deny_set_ref: Some("claude-concept".to_owned()),
                effort: None,
                upstream_command: command.to_owned(),
                upstream_args,
                ..shipped
            })
            .await
            .expect("declare the concept route");
    }

    async fn start(
        &self,
        starter: &WorkflowStarter,
        audit: &AuditDb,
        run_id: &str,
    ) -> Result<hylla_fe_api::WorkflowStartOutcome, WorkflowStartError> {
        let capability = hylla_runtime::admission::mint_and_record_root(
            audit, run_id, WORKFLOW, ARTIFACT, BRANCH, SNAPSHOT, 7,
        )
        .await
        .expect("mint")
        .token;
        starter
            .start(WorkflowStartRequest {
                workflow_id: WORKFLOW.to_owned(),
                artifact_id: ARTIFACT.to_owned(),
                branch: BRANCH.to_owned(),
                snapshot: SNAPSHOT,
                capability,
                hook_seed: 7,
            })
            .await
    }

    fn records(&self) -> Vec<Value> {
        std::fs::read_dir(&self.records)
            .expect("read records")
            .map(|entry| entry.expect("entry").path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .map(|path| {
                serde_json::from_str(&std::fs::read_to_string(path).expect("read")).expect("json")
            })
            .collect()
    }

    fn server_logs(&self) -> String {
        std::fs::read_dir(&self.records)
            .expect("read records")
            .map(|entry| entry.expect("entry").path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "log"))
            .map(|path| std::fs::read_to_string(path).unwrap_or_default())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Every `tool` call a server Hylla started for `workflow` recorded, as the server received it.
async fn server_calls(audit: &AuditDb, workflow: &str, tool: &str) -> Vec<Value> {
    let mut agents: Vec<String> = audit
        .runs_by_workflow(workflow, None)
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

fn refused(answer: &Value) -> bool {
    answer.get("error").is_some() || answer["result"]["isError"] == json!(true)
}

#[test]
fn an_agent_the_app_spawns_reaches_hylla_tools_through_the_app_binary_alone() {
    if !in_isolated_process(
        "an_agent_the_app_spawns_reaches_hylla_tools_through_the_app_binary_alone",
    ) {
        return;
    }
    let s = Sandbox::new();
    // The app's first run is paid here, not inside the start's upstream probe. Started as `hylla`
    // it is the CLI, so `--version` exits at once and opens no window.
    hylla_test_support::warm_up(Path::new(APP), Some(hylla_cli::host::COMMAND_NAME));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    runtime.block_on(async {
        assert!(
            std::fs::read_dir(&s.empty_path)
                .expect("PATH dir")
                .next()
                .is_none(),
            "PATH must hold nothing, so no `hylla` or `lagom` can be found on it"
        );
        let settings = SettingsDb::open(s.at("settings.db").as_str())
            .await
            .expect("open settings.db");
        s.declare(&settings).await;
        let shipped = settings
            .routes_get("enrichment")
            .await
            .expect("read")
            .expect("ships");
        assert_eq!(
            shipped.upstream_command, HYLLA_PLACEHOLDER,
            "the shipped route must name the host's own binary"
        );

        let cascade = s.cascade();
        let dirs = resolve_data_dirs(&cascade, None).expect("resolve the sandbox root");
        let audit = AuditDb::open(
            s.at("audit.db").as_str(),
            hylla_test_support::shipped_lock_policy(),
        )
        .await
        .expect("open audit.db");
        let starter = WorkflowStarter::new(
            settings.clone(),
            audit.clone(),
            dirs,
            cascade,
            Author::new("developer").expect("author"),
            GateProgram::new(APP).expect("absolute"),
        );

        // CONTROL: a route naming bare `hylla` finds nothing to start.
        s.route(&settings, "hylla").await;
        let err = s
            .start(&starter, &audit, "run-bare-hylla")
            .await
            .expect_err("a bare `hylla` upstream must not start with PATH scrubbed");
        assert!(
            format!("{err:#}").contains(HYLLA_PLACEHOLDER),
            "the refusal must name the fix: {err:#}"
        );
        assert!(s.records().is_empty(), "an agent ran under the control");

        // THE CLAIM: the shipped `{hylla}` upstream is the app binary itself.
        s.route(&settings, HYLLA_PLACEHOLDER).await;
        let outcome = s
            .start(&starter, &audit, "run-app-serve")
            .await
            .unwrap_or_else(|e| panic!("start refused: {e:#}\nserver: {}", s.server_logs()));
        assert_eq!(
            outcome.status,
            "completed",
            "{outcome:?}\nrecords: {:#?}\nserver: {}",
            s.records(),
            s.server_logs()
        );

        let records = s.records();
        let concept = records
            .iter()
            .find(|r| r["role"] == json!(ROLE))
            .unwrap_or_else(|| panic!("no concept record: {records:#?}"));
        // The listing came through the app's gate from the app's server: the ceiling's one tool.
        let names: Vec<&str> = concept["tools"]
            .as_array()
            .expect("a tools list")
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert_eq!(names, ["hylla_submit_concepts"], "{concept}");
        assert!(
            !refused(&concept["concept_band"]),
            "the concept write was refused: {}",
            concept["concept_band"]
        );
        // The agent ran with the scrubbed PATH, so neither the gate nor the server was looked up.
        let path_line = format!("PATH={}", s.empty_path.to_str().expect("utf8"));
        assert!(
            concept["env"]
                .as_array()
                .expect("env")
                .iter()
                .any(|v| v == &json!(path_line)),
            "{}",
            concept["env"]
        );

        // The server itself recorded the call: the app binary served it.
        let reached = server_calls(&audit, WORKFLOW, "hylla_submit_concepts").await;
        assert_eq!(
            reached.len(),
            1,
            "exactly one concept write reached the server: {reached:?}"
        );
        assert_eq!(
            reached[0]["edge_version"],
            json!(hylla_model::Snapshot::new(SNAPSHOT).band()),
            "{}",
            reached[0]
        );
    });
}

/// The app answers only `serve` in first place as a server; any other argv opens its window. So a
/// `{hylla}` route whose args start elsewhere is refused by name before ANY process is started.
///
/// The host program here is a stub that marks when it is executed, never the app: a regression
/// then shows as a mark, not as a second app window. The control runs the same stub through a
/// route that does start with `serve`, proving the mark is what an execution leaves.
#[test]
fn a_host_route_not_starting_with_serve_is_refused_before_anything_starts() {
    if !in_isolated_process(
        "a_host_route_not_starting_with_serve_is_refused_before_anything_starts",
    ) {
        return;
    }
    let s = Sandbox::new();
    let root = s.records.parent().expect("sandbox root").to_path_buf();
    let marker = root.join("host-executed");
    let host = root.join("host-stub.sh");
    std::fs::write(
        &host,
        format!(
            "#!/bin/sh\n: > {:?}\nexit 1\n",
            marker.to_str().expect("utf8")
        ),
    )
    .expect("write the host stub");
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&host, std::fs::Permissions::from_mode(0o755))
            .expect("make the host stub executable");
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    runtime.block_on(async {
        let settings = SettingsDb::open(s.at("settings.db").as_str())
            .await
            .expect("open settings.db");
        s.declare(&settings).await;
        let cascade = s.cascade();
        let dirs = resolve_data_dirs(&cascade, None).expect("resolve the sandbox root");
        let audit = AuditDb::open(
            s.at("audit.db").as_str(),
            hylla_test_support::shipped_lock_policy(),
        )
        .await
        .expect("open audit.db");
        let starter = WorkflowStarter::new(
            settings.clone(),
            audit.clone(),
            dirs,
            cascade,
            Author::new("developer").expect("author"),
            GateProgram::new(host.to_str().expect("utf8")).expect("absolute"),
        );

        for (run, args) in [
            ("run-flag-first", &["--json", "serve"][..]),
            ("run-no-args", &[][..]),
        ] {
            s.route_with(&settings, HYLLA_PLACEHOLDER, Some(args)).await;
            let err = s
                .start(&starter, &audit, run)
                .await
                .expect_err("a host route not starting with `serve` must refuse");
            let text = format!("{err:#}");
            assert!(!marker.exists(), "{args:?}: the host was executed: {text}");
            assert!(
                text.contains(ROLE) && text.contains("starts with `serve`"),
                "{args:?}: the refusal must name the route and the fix: {text}"
            );
            assert!(s.records().is_empty(), "{args:?}: an agent ran");
        }

        // CONTROL: the same host through a serving route IS executed (and, being a stub, fails).
        s.route_with(&settings, HYLLA_PLACEHOLDER, Some(&["serve"]))
            .await;
        s.start(&starter, &audit, "run-serve-first")
            .await
            .expect_err("the stub serves nothing");
        assert!(marker.exists(), "the control never executed the host");
    });
}
