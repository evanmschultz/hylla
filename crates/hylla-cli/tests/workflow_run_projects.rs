//! Integration test: `hylla workflow run` on the REAL binary projects its run into
//! `work.db` — one run node, one card per step linked `step_of`, each card's
//! column history the declared vocabulary's moves.
//!
//! The binary runs with `HYLLA_DATA_DIR` pointed at a tempdir, so every db it
//! resolves lands there; `work.db` is read back through a fresh handle after the
//! process exits, so nothing here is satisfied by a handler's return value.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use hylla_audit::AuditDb;
use hylla_config::{Cascade, DataDirs, Layer, STORAGE_WRITE_DEFAULTS_TOML, resolve_data_dirs};
use hylla_runtime::admission::mint_and_record_root;
use hylla_settings::{AgentRouteRow, ApiAuthMode, OutputMode, ProfileName, SettingsDb};
use hylla_work::{WorkEdgeKind, WorkGraph, WorkNodeKind};
use hylla_workflow::{
    DEFINITION_SCHEMA_VERSION, Edge, Graph, Inputs, Node, PromptKey, WorkflowDefinition,
};

const WF_ID: &str = "wf-run-projects-7c3e";
const ARTIFACT: &str = "github.com/hylla/run-projects-artifact";
const BRANCH: &str = "operator/run-projects-branch";
const SNAPSHOT: i64 = 314_159;
const AGENT: &str = "run-projects-agent";
const PROMPT_GROUP: &str = "run-projects-group";
const NODE_TYPE: &str = "run-projects.step";
const ACTION: &str = "generate";
const STEPS: [&str; 2] = ["first", "second"];

fn write_script(path: &Path, body: &str) {
    std::fs::write(path, format!("#!/bin/sh\n{body}")).expect("write stub");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod stub");
}

/// An upstream answering `initialize` and `tools/list` with the sealed
/// enrichment ceiling's tools, so the run's probe yields real pin definitions.
fn stub_upstream(dir: &Path) -> PathBuf {
    let tools: Vec<serde_json::Value> = [
        "hylla_enrichment_context",
        "hylla_submit_summary",
        "hylla_enrichment_ready",
        "hylla_search",
        "hylla_node_full",
    ]
    .into_iter()
    .map(|name| {
        serde_json::json!({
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
    let initialize = serde_json::json!({"jsonrpc": "2.0", "id": 1, "result": {
        "protocolVersion": "2025-11-25", "capabilities": {},
        "serverInfo": {"name": "stub", "version": "0.0.0"}}});
    let listing = serde_json::json!({"jsonrpc": "2.0", "id": 2, "result": {"tools": tools}});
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

/// The cascade the spawned binary resolves its data dirs from, minus the
/// shipped layers it adds itself.
fn cascade(data_dir: &Path) -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped definition"));
    cascade.push(Layer::from_pairs(std::iter::once((
        "HYLLA_DATA_DIR".to_owned(),
        data_dir.to_str().expect("utf8 tempdir").to_owned(),
    ))));
    cascade
}

async fn declare(dir: &Path, dirs: &DataDirs) {
    std::fs::create_dir_all(dirs.root.path.as_std_path()).expect("create data root");
    let settings = SettingsDb::open(&dirs.settings_db.path)
        .await
        .expect("open settings.db");
    WorkflowDefinition {
        id: WF_ID.to_owned(),
        name: "Run Projects".to_owned(),
        schema_version: DEFINITION_SCHEMA_VERSION,
        subscriptions: Vec::new(),
        hook_kinds: Vec::new(),
        graph: Graph {
            nodes: STEPS
                .iter()
                .map(|id| Node::Agent {
                    id: (*id).to_owned(),
                    agent_type: AGENT.to_owned(),
                    prompt: PromptKey::new(PROMPT_GROUP, NODE_TYPE, ACTION),
                    inputs: Inputs::new(),
                    gate: None,
                    for_each: None,
                })
                .collect(),
            edges: vec![Edge {
                from: STEPS[0].to_owned(),
                to: STEPS[1].to_owned(),
            }],
        },
    }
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
    let harness = dir.join("harness.sh");
    write_script(&harness, "printf 'stub harness done\\n'\n");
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
    profile.name = "run-projects-stub".to_owned();
    profile.argv = vec![
        harness.to_str().expect("utf8").to_owned(),
        format!("--model={}", hylla_settings::MODEL_PLACEHOLDER),
    ];
    profile.output_mode = OutputMode::Text;
    profile.mcp_seed = Some(serde_json::json!({"mcpServers": {}}));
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
            model: "declared-run-projects-model".to_owned(),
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
}

#[tokio::test]
async fn workflow_run_projects_one_run_node_and_its_cards_into_work_db() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let data_dir = tmp.path().join("data");
    let cascade = cascade(&data_dir);
    let dirs = resolve_data_dirs(&cascade, None).expect("data dirs resolve");
    declare(tmp.path(), &dirs).await;

    let audit = AuditDb::open(&dirs.audit_db().path)
        .await
        .expect("open audit.db");
    let minted = mint_and_record_root(&audit, WF_ID, WF_ID, ARTIFACT, BRANCH, SNAPSHOT, 1)
        .await
        .expect("mint the grant");
    drop(audit);

    // Only the policy root is pinned by file; the data dir comes from the
    // environment variable under test.
    let config = tmp.path().join("hylla.toml");
    std::fs::write(
        &config,
        format!(
            "[lagom]\npolicy_root = {:?}\n",
            tmp.path().join("policies").to_str().expect("utf8")
        ),
    )
    .expect("write config");

    let out = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .env("HYLLA_DATA_DIR", &data_dir)
        .args([
            "--config",
            config.to_str().expect("utf8"),
            "--json",
            "workflow",
            "run",
            WF_ID,
            "--artifact-id",
            ARTIFACT,
            "--branch",
            BRANCH,
            "--snapshot",
            &SNAPSHOT.to_string(),
            "--capability",
            &minted.token,
            "--hook-seed",
            "11",
        ])
        .output()
        .expect("spawn hylla");
    assert!(
        out.status.success(),
        "workflow run failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("--json report parses");
    assert_eq!(report["status"], "completed", "{report}");

    let work = WorkGraph::open(&dirs, &cascade)
        .await
        .expect("reopen work.db");
    let runs = work.nodes_of(WorkNodeKind::Run).await.expect("run nodes");
    assert_eq!(runs.len(), 1, "exactly one run node: {runs:?}");
    let run = &runs[0];
    let cards = work.nodes_of(WorkNodeKind::Card).await.expect("card nodes");
    assert_eq!(cards.len(), STEPS.len(), "one card per step: {cards:?}");
    for card in &cards {
        let edges = work.edges_from(&card.id).await.expect("card edges");
        assert!(
            edges
                .iter()
                .any(|e| e.kind == WorkEdgeKind::StepOf && e.to == run.id),
            "card {} must be step_of the run: {edges:?}",
            card.id
        );
        let columns: Vec<String> = work
            .history(&card.id)
            .await
            .expect("card history")
            .into_iter()
            .map(|v| v.node.body)
            .collect();
        assert_eq!(columns, ["ready", "running", "done"], "card {}", card.id);
    }
}
