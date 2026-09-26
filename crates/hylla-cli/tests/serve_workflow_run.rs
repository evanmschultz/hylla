//! Integration test: the orchestrator drives a DECLARED workflow over MCP and resumes it from a
//! SECOND `hylla serve` process.
//!
//! Two binaries, one data dir: the first suspends the run at its declared gate and exits; the
//! second, holding none of the first's memory, answers the gate. Everything the resume needs has to
//! come off disk, so a continuation kept in process memory fails here.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use common::{ServeIo, response_ceiling, send_line};
use hylla_audit::AuditDb;
use hylla_config::{Cascade, DataDirs, Layer, STORAGE_WRITE_DEFAULTS_TOML, resolve_data_dirs};
use hylla_runtime::admission::mint_and_record_root;
use hylla_settings::{AgentRouteRow, ApiAuthMode, OutputMode, ProfileName, SettingsDb};
use hylla_work::{WorkGraph, WorkNodeKind};
use hylla_workflow::{
    DEFINITION_SCHEMA_VERSION, Edge, EventEmitter, Gate, GateExpiry, Graph, Inputs, Node,
    PromptKey, Selector, WorkflowDefinition,
};
use serde_json::{Value, json};

const WF_ID: &str = "wf-serve-run-9d41";
const RUN_ID: &str = "run-serve-9d41";
const ARTIFACT: &str = "github.com/hylla/serve-run-artifact";
const BRANCH: &str = "operator/serve-run-branch";
const SNAPSHOT: i64 = 577_215;
const HOOK_SEED: u64 = 23;
const AGENT: &str = "serve-run-agent";
const PROMPT_GROUP: &str = "serve-run-group";
const NODE_TYPE: &str = "serve-run.step";
const ACTION: &str = "generate";
const GATED: &str = "draft";
const AFTER: &str = "publish";
const ANSWER: &str = "approved by the orchestrator";

fn write_script(path: &Path, body: &str) {
    std::fs::write(path, format!("#!/bin/sh\n{body}")).expect("write stub");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod stub");
}

/// Answers `initialize` and `tools/list` with the sealed enrichment ceiling's tools.
fn stub_upstream(dir: &Path) -> PathBuf {
    let tools: Vec<Value> = [
        "hylla_enrichment_context",
        "hylla_submit_summary",
        "hylla_enrichment_ready",
        "hylla_search",
        "hylla_node_full",
    ]
    .into_iter()
    .map(|name| {
        json!({
            "name": name,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "artifact_id": {"type": "string"},
                    "branch": {"type": "string"},
                    "version_pin": {"type": "string"}
                },
                "required": ["artifact_id", "branch", "version_pin"]
            }
        })
    })
    .collect();
    let initialize = json!({"jsonrpc": "2.0", "id": 1, "result": {
        "protocolVersion": "2025-11-25", "capabilities": {},
        "serverInfo": {"name": "stub", "version": "0.0.0"}}});
    let listing = json!({"jsonrpc": "2.0", "id": 2, "result": {"tools": tools}});
    let path = dir.join("upstream.sh");
    write_script(
        &path,
        &format!(
            "while IFS= read -r line; do\n\
             case \"$line\" in\n\
             *'\"method\":\"initialize\"'*) printf '%s\\n' '{initialize}' ;;\n\
             *'\"method\":\"tools/list\"'*) printf '%s\\n' '{listing}' ;;\n\
             esac\n\
             done\n"
        ),
    );
    path
}

fn cascade(data_dir: &Path) -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped definition"));
    cascade.push(Layer::from_pairs(std::iter::once((
        "HYLLA_DATA_DIR".to_owned(),
        data_dir.to_str().expect("utf8 tempdir").to_owned(),
    ))));
    cascade
}

/// A two-step definition whose FIRST step is gated and whose second consumes the answer.
fn definition() -> WorkflowDefinition {
    let step = |id: &str, inputs: Inputs, gate: Option<Gate>| Node::Agent {
        id: id.to_owned(),
        agent_type: AGENT.to_owned(),
        prompt: PromptKey::new(PROMPT_GROUP, NODE_TYPE, ACTION),
        inputs,
        gate,
        for_each: None,
    };
    let mut after_inputs = Inputs::new();
    after_inputs.insert(
        "reply".to_owned(),
        Selector {
            step: GATED.to_owned(),
            field: Some("answer".to_owned()),
        },
    );
    WorkflowDefinition {
        id: WF_ID.to_owned(),
        name: "Serve Run".to_owned(),
        schema_version: DEFINITION_SCHEMA_VERSION,
        subscriptions: Vec::new(),
        hook_kinds: Vec::new(),
        graph: Graph {
            nodes: vec![
                step(
                    GATED,
                    Inputs::new(),
                    Some(Gate {
                        recipient: Some("orchestrator".to_owned()),
                        timeout_ms: Some(3_600_000),
                        on_expiry: Some(GateExpiry::Fail),
                    }),
                ),
                step(AFTER, after_inputs, None),
            ],
            edges: vec![Edge {
                from: GATED.to_owned(),
                to: AFTER.to_owned(),
            }],
        },
    }
}

/// Declares the definition, its prompt, a stub route, and the policy root; returns the file the
/// stub harness appends one line to per spawn.
async fn declare(dir: &Path, dirs: &DataDirs) -> PathBuf {
    std::fs::create_dir_all(dirs.root.path.as_std_path()).expect("create data root");
    let settings = SettingsDb::open(&dirs.settings_db.path)
        .await
        .expect("open settings.db");
    definition()
        .persist(&settings)
        .await
        .expect("declare the workflow");

    let group = ProfileName::parse(PROMPT_GROUP).expect("group name");
    settings.group_create(&group).await.expect("prompt group");
    settings
        .prompt_upsert(&group, NODE_TYPE, ACTION, "Do the step.\n")
        .await
        .expect("prompt body");

    let policies = dir.join("policies");
    std::fs::create_dir_all(&policies).expect("policy root");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/lagom/enrichment.toml"),
        policies.join("enrichment.toml"),
    )
    .expect("copy the sealed ceiling");
    let spawns = dir.join("spawns.log");
    let harness = dir.join("harness.sh");
    write_script(
        &harness,
        &format!(
            "printf 'spawn\\n' >> {:?}\nprintf 'stub harness done\\n'\n",
            spawns.to_str().expect("utf8")
        ),
    );
    // The route's deny-set asset resolves under the same root. The SHIPPED default is taken so
    // this fixture cannot drift from the policy the product actually stamps, with `argv_allow`
    // pointed at the stub this probe runs instead of a real `claude`.
    hylla_test_support::vouching_the_stub(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../packaging/lagom/deny/claude-default.toml"),
        &policies.join("claude-default.toml"),
        harness.to_str().expect("utf8"),
    );
    let upstream = stub_upstream(dir);
    settings
        .seed_default_harness_profiles()
        .await
        .expect("seed shipped profiles");
    let mut profile = settings
        .harness_get("claude")
        .await
        .expect("read shipped profile")
        .expect("the claude default ships");
    profile.name = "serve-run-stub".to_owned();
    profile.argv = vec![
        harness.to_str().expect("utf8").to_owned(),
        format!("--model={}", hylla_settings::MODEL_PLACEHOLDER),
    ];
    profile.output_mode = OutputMode::Text;
    profile.mcp_seed = Some(json!({"mcpServers": {}}));
    profile.api_auth_mode = ApiAuthMode::Subscription;
    profile.api_key_env_var = None;
    profile.api_base_url = None;
    profile.timeout_ms = 30_000;
    settings
        .harness_upsert(&profile)
        .await
        .expect("stub profile");
    settings
        .routes_set(&AgentRouteRow {
            agent_type: AGENT.to_owned(),
            kind: "claude".to_owned(),
            profile_name: profile.name.clone(),
            model: "declared-serve-run-model".to_owned(),
            base_policy_ref: "enrichment.toml".to_owned(),
            upstream_command: upstream.to_str().expect("utf8").to_owned(),
            upstream_args: Vec::new(),
            upstream_env_names: Vec::new(),
            updated_at: profile.updated_at,
            deny_set_ref: Some("claude-default.toml".to_owned()),
            effort: None,
        })
        .await
        .expect("declare the route");
    spawns
}

fn spawn_count(spawns: &Path) -> usize {
    std::fs::read_to_string(spawns)
        .map(|log| log.lines().count())
        .unwrap_or(0)
}

fn spawn_serve(config: &Path, data_dir: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_hylla"))
        .env("HYLLA_DATA_DIR", data_dir)
        .args(["--config", config.to_str().expect("utf8"), "serve"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hylla serve")
}

/// Drives ONE tool call through a fresh `hylla serve`, then closes stdin and waits it out, so the
/// next process starts with nothing the first held.
fn one_call(config: &Path, data_dir: &Path, name: &str, arguments: Value) -> Value {
    let mut child = spawn_serve(config, data_dir);
    let io = ServeIo::attach(&mut child);
    let mut stdin = child.stdin.take().expect("child stdin");
    send_line(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "serve-workflow-run-test", "version": "0.1.0"},
            },
        }),
    );
    let init = io.recv_response(&mut child, response_ceiling());
    assert!(init.get("error").is_none(), "initialize failed: {init}");
    send_line(
        &mut stdin,
        &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    );
    send_line(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {"name": name, "arguments": arguments},
        }),
    );
    let response = io.recv_response(&mut child, response_ceiling());
    drop(stdin);
    child.wait().expect("hylla serve exits on stdin EOF");
    io.join();
    response
}

fn structured(response: &Value) -> &Value {
    assert!(
        response.get("error").is_none(),
        "tool call must succeed: {response}"
    );
    &response["result"]["structuredContent"]
}

#[tokio::test(flavor = "multi_thread")]
async fn workflow_suspends_at_its_gate_and_a_second_serve_resumes_it_from_disk() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let data_dir = tmp.path().join("data");
    let cascade = cascade(&data_dir);
    let dirs = resolve_data_dirs(&cascade, None).expect("data dirs resolve");
    let spawns = declare(tmp.path(), &dirs).await;

    let audit = AuditDb::open(&dirs.audit_db().path)
        .await
        .expect("open audit.db");
    let minted = mint_and_record_root(&audit, RUN_ID, WF_ID, ARTIFACT, BRANCH, SNAPSHOT, 1)
        .await
        .expect("mint the grant");
    drop(audit);

    let config = tmp.path().join("hylla.toml");
    std::fs::write(
        &config,
        format!(
            // The corpus stays under the root: a workflow run refuses an overridden one.
            "[lagom]\npolicy_root = {:?}\n\n{}",
            tmp.path().join("policies").to_str().expect("utf8"),
            // No call here embeds; the declaration only lets serve start.
            hylla_test_support::embed_content_declaration("http://127.0.0.1:1/v1"),
        ),
    )
    .expect("write config");

    let ran = one_call(
        &config,
        &data_dir,
        "hylla_workflow_run",
        json!({
            "workflow_id": WF_ID,
            "artifact_id": ARTIFACT,
            "branch": BRANCH,
            "snapshot": SNAPSHOT,
            "capability": minted.token,
            "hook_seed": HOOK_SEED,
        }),
    );
    let ran = structured(&ran);
    assert_eq!(ran["run_id"], RUN_ID, "{ran}");
    assert_eq!(ran["status"], "suspended", "{ran}");
    assert_eq!(ran["suspended"]["step_key"], GATED, "{ran}");
    assert_eq!(
        spawn_count(&spawns),
        1,
        "only the gated step ran before the gate"
    );

    let resumed = one_call(
        &config,
        &data_dir,
        "hylla_workflow_resume",
        json!({
            "run_id": RUN_ID,
            "gate": GATED,
            "answer": ANSWER,
            "capability": minted.token,
            "hook_seed": HOOK_SEED,
        }),
    );
    let resumed = structured(&resumed);
    assert_eq!(resumed["run_id"], RUN_ID, "{resumed}");
    assert_eq!(resumed["status"], "completed", "{resumed}");
    assert!(resumed["suspended"].is_null(), "{resumed}");
    assert_eq!(
        spawn_count(&spawns),
        2,
        "the resume spawned exactly the step after the gate"
    );

    let settings = SettingsDb::open(&dirs.settings_db.path)
        .await
        .expect("reopen settings.db");
    let log = EventEmitter::new(settings, 16)
        .events_after(None, Some(RUN_ID), None)
        .await
        .expect("read the run's event log");
    assert!(!log.truncated, "the run's log was drained");
    let started = |step: &str| {
        log.items
            .iter()
            .filter(|e| e.name.wire() == "step_started" && e.step_key.as_deref() == Some(step))
            .collect::<Vec<_>>()
    };
    assert_eq!(started(GATED).len(), 1, "the gated step never re-ran");
    let after = started(AFTER);
    assert_eq!(after.len(), 1, "the step after the gate ran once");
    let answers: Vec<_> = log
        .items
        .iter()
        .filter(|e| e.name.wire() == "human_gate_resumed")
        .collect();
    assert_eq!(answers.len(), 1, "one answer event: {answers:?}");
    assert_eq!(answers[0].payload["answer"], ANSWER);
    assert_eq!(
        after[0].caused_by.as_ref(),
        Some(&answers[0].id),
        "the step after the gate names the answer as its cause"
    );

    let work = WorkGraph::open(&dirs, &cascade)
        .await
        .expect("reopen work.db");
    assert_eq!(
        work.nodes_of(WorkNodeKind::Run)
            .await
            .expect("run nodes")
            .len(),
        1,
        "the resume projected onto the run the first process opened"
    );
    let cards = work.nodes_of(WorkNodeKind::Card).await.expect("card nodes");
    assert_eq!(cards.len(), 2, "one card per step: {cards:?}");
    assert!(
        cards.iter().all(|card| card.body == "done"),
        "both cards end done: {cards:?}"
    );

    let audit = AuditDb::open(&dirs.audit_db().path)
        .await
        .expect("reopen audit.db");
    let runs = audit
        .runs_by_agent("serve-workflow-run-test", None)
        .await
        .expect("serve runs");
    assert_eq!(
        runs.items.len(),
        2,
        "one live run per serve: {:?}",
        runs.items
    );
    for run in &runs.items {
        let calls = audit
            .tool_call_lifecycles(&run.run_id, None)
            .await
            .expect("tool calls");
        assert_eq!(calls.items.len(), 1, "one audited call per serve");
        let args = &calls.items[0].record.args_json;
        assert!(args.contains(RUN_ID) || args.contains(WF_ID), "{args}");
        assert!(
            !args.contains(&minted.token),
            "the capability reached audit.db: {args}"
        );
    }
}
