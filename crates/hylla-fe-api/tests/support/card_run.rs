//! A declared two-step workflow suspended at its gated first step, with a question on that step's
//! card: the state a developer's answer resumes. Shared by the runner suite and the devserver's
//! HTTP suite so both answer the same run shape.

// Each test crate that includes this module uses a different subset of it.
#![allow(dead_code)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use hylla_audit::AuditDb;
use hylla_config::{
    Cascade, DataDirs, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORKFLOW_RUN_DEFAULTS_TOML,
    resolve_data_dirs,
};
use hylla_fe_api::card_answer::CardAnswerRunner;
use hylla_runtime::admission::mint_and_record_root;
use hylla_runtime::run::{DeclaredRunHost, run_declared};
use hylla_runtime::work_projection::card_key;
use hylla_settings::{AgentRouteRow, ApiAuthMode, OutputMode, ProfileName, SettingsDb};
use hylla_work::{Author, NewWorkNode, WorkEdgeKind, WorkGraph, WorkNodeKind};
use hylla_workflow::{
    DEFINITION_SCHEMA_VERSION, Edge, Gate, GateExpiry, Graph, Inputs, Node, PromptKey, RunStatus,
    Selector, WorkflowDefinition,
};
use serde_json::{Value, json};
use tempfile::TempDir;

pub const WF_ID: &str = "wf-card-answer-7a2d";
pub const RUN_ID: &str = "run-card-answer-7a2d";
pub const ARTIFACT: &str = "github.com/hylla/card-answer-artifact";
pub const BRANCH: &str = "operator/card-answer-branch";
pub const SNAPSHOT: i64 = 715_003;
pub const HOOK_SEED: u64 = 0xCA_2D;
pub const AGENT: &str = "card-answer-agent";
const PROMPT_GROUP: &str = "card-answer-group";
const NODE_TYPE: &str = "card-answer.step";
const ACTION: &str = "generate";
pub const GATED: &str = "draft";
pub const AFTER: &str = "publish";
pub const DEVELOPER: &str = "developer";
pub const ANSWER: &str = "ship it, the developer says";
pub const HOUR_MS: u64 = 3_600_000;

fn write_script(path: &Path, body: &str) {
    std::fs::write(path, format!("#!/bin/sh\n{body}")).expect("write stub");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod stub");
}

/// Answers `initialize` and `tools/list` with the sealed enrichment ceiling's tools.
///
/// Kept because the real upstream is the `hylla` binary, which `hylla-cli` builds on top of this
/// crate, so this crate's tests cannot build it. `hylla-cli`'s `card_answer_resumes_run` drives
/// this same fixture with [`Upstream::Hylla`], the real binary, through the same answer and resume.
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

/// Two steps: the first gated, the second consuming the gate's answer.
fn definition(gate_timeout_ms: u64) -> WorkflowDefinition {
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
        name: "Card Answer".to_owned(),
        schema_version: DEFINITION_SCHEMA_VERSION,
        subscriptions: Vec::new(),
        hook_kinds: Vec::new(),
        graph: Graph {
            nodes: vec![
                step(
                    GATED,
                    Inputs::new(),
                    Some(Gate {
                        recipient: Some(DEVELOPER.to_owned()),
                        timeout_ms: Some(gate_timeout_ms),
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

/// Every declaration a run resolves, with the data dir under `root`.
pub fn cascade(root: &Path) -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped definition"));
    cascade.push(Layer::defaults(WORKFLOW_RUN_DEFAULTS_TOML).expect("shipped definition"));
    cascade.push(Layer::from_pairs(std::iter::once((
        "HYLLA_DATA_DIR".to_owned(),
        data_dir(root).to_str().expect("utf8 tempdir").to_owned(),
    ))));
    cascade
}

/// The gate every seeded MCP entry names over [`Upstream::Stub`]. The stub harness never launches
/// it, so no binary need exist at the path.
pub fn gate() -> hylla_fe_api::GateProgram {
    hylla_fe_api::GateProgram::new("/opt/hylla/bin/hylla").expect("absolute")
}

/// The declared data dir under a fixture root.
pub fn data_dir(root: &Path) -> PathBuf {
    root.join("data")
}

/// The MCP server a run's agent reaches through its gate.
pub enum Upstream {
    /// [`stub_upstream`], for a crate that cannot build the `hylla` binary.
    Stub,
    /// The real `hylla serve`: the route names the host's own binary, which is this path.
    Hylla(PathBuf),
}

pub struct Fixture {
    pub tmp: TempDir,
    pub dirs: DataDirs,
    /// The host's own Hylla binary: the gate program, and the upstream [`Upstream::Hylla`] runs.
    pub program: hylla_fe_api::GateProgram,
}

impl Fixture {
    pub async fn declare(gate_timeout_ms: u64) -> Self {
        Self::declare_over(gate_timeout_ms, Upstream::Stub).await
    }

    pub async fn declare_over(gate_timeout_ms: u64, upstream: Upstream) -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dirs = resolve_data_dirs(&cascade(tmp.path()), None).expect("data dirs resolve");
        assert!(
            dirs.root.path.as_std_path().starts_with(tmp.path()),
            "the test resolved a data dir outside its tempdir: {}",
            dirs.root.path
        );
        std::fs::create_dir_all(dirs.root.path.as_std_path()).expect("create data root");

        let settings = SettingsDb::open(&dirs.settings_db.path)
            .await
            .expect("open settings.db");
        definition(gate_timeout_ms)
            .persist(&settings)
            .await
            .expect("declare the workflow");
        let group = ProfileName::parse(PROMPT_GROUP).expect("group name");
        settings.group_create(&group).await.expect("prompt group");
        settings
            .prompt_upsert(&[], &group, NODE_TYPE, ACTION, "Do the step.\n")
            .await
            .expect("prompt body");

        let harness = tmp.path().join("harness.sh");
        write_script(&harness, "printf 'stub harness done\\n'\n");
        // The route's deny set is the SHIPPED default so this fixture cannot drift from the policy
        // the product actually stamps, with `argv_allow` pointed at the stub this probe runs
        // instead of a real `claude`.
        let shipped = settings
            .deny_set("claude-default")
            .await
            .expect("read the shipped floor")
            .expect("the claude floor ships")
            .deny_set;
        settings
            .deny_set_set(
                "claude-default-stub",
                &hylla_test_support::vouching_the_stub(
                    &serde_json::to_value(&shipped).expect("floor serializes"),
                    harness.to_str().expect("utf8"),
                )
                .to_string(),
            )
            .await
            .expect("declare the stub floor");

        let (program, upstream_command, upstream_args) = match upstream {
            Upstream::Stub => (
                gate(),
                stub_upstream(tmp.path()).to_str().expect("utf8").to_owned(),
                Vec::new(),
            ),
            Upstream::Hylla(binary) => {
                // The real serve refuses to start without the embedding route, so one is
                // declared; nothing here dials it.
                for (key, row) in hylla_test_support::embed_content_rows("http://127.0.0.1:1/v1") {
                    let row: Value = serde_json::from_str(&row).expect("fixture row json");
                    settings
                        .setting_set(key, &row)
                        .await
                        .expect("declare the embedding route");
                }
                (
                    hylla_fe_api::GateProgram::new(binary.to_str().expect("utf8"))
                        .expect("absolute"),
                    hylla_settings::HYLLA_PLACEHOLDER.to_owned(),
                    vec!["serve".to_owned()],
                )
            }
        };
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed shipped profiles");
        let mut profile = settings
            .harness_get("claude")
            .await
            .expect("read shipped profile")
            .expect("the claude default ships");
        profile.name = "card-answer-stub".to_owned();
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
                model: "declared-card-answer-model".to_owned(),
                base_policy_ref: "enrichment".to_owned(),
                upstream_command,
                upstream_args,
                upstream_env_names: Vec::new(),
                updated_at: profile.updated_at,
                deny_set_ref: Some("claude-default-stub".to_owned()),
                effort: None,
            })
            .await
            .expect("declare the route");
        Self { tmp, dirs, program }
    }

    pub async fn settings(&self) -> SettingsDb {
        SettingsDb::open(&self.dirs.settings_db.path)
            .await
            .expect("open settings.db")
    }

    pub async fn audit(&self) -> AuditDb {
        AuditDb::open(&self.dirs.audit_db().path)
            .await
            .expect("open audit.db")
    }

    pub async fn work(&self) -> WorkGraph {
        WorkGraph::open(&self.dirs, &cascade(self.tmp.path()))
            .await
            .expect("open work.db")
    }

    /// The desktop's runner: the host's own stores, the developer as answerer.
    pub async fn runner(&self) -> CardAnswerRunner {
        // A fresh emitter must not mint into the millisecond the previous one last used.
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        let cascade = cascade(self.tmp.path());
        CardAnswerRunner::open(
            self.settings().await,
            self.audit().await,
            resolve_data_dirs(&cascade, None).expect("data dirs resolve"),
            cascade,
            Author::new(DEVELOPER).expect("author"),
            self.program.clone(),
        )
        .await
        .expect("the runner opens the host's stores")
    }
}

/// Drives run `run_id` to its gate and returns `(card id, question id)` for a question the agent
/// raised on the gated step's card.
pub async fn suspended_with_question(fixture: &Fixture, run_id: &str) -> (String, String) {
    let audit = fixture.audit().await;
    let minted = mint_and_record_root(&audit, run_id, WF_ID, ARTIFACT, BRANCH, SNAPSHOT, 1)
        .await
        .expect("mint the grant");
    drop(audit);
    let cascade = cascade(fixture.tmp.path());
    let host = DeclaredRunHost::new(
        fixture.settings().await,
        fixture.audit().await,
        resolve_data_dirs(&cascade, None).expect("data dirs resolve"),
        cascade,
        Author::new("card-answer-runner").expect("author"),
        fixture.program.clone(),
    );
    let report = run_declared(
        &host,
        &minted.token,
        WF_ID,
        ARTIFACT,
        BRANCH,
        SNAPSHOT,
        HOOK_SEED,
    )
    .await
    .expect("the first drive runs");
    assert_eq!(report.status, RunStatus::Suspended, "{:?}", report.error);
    drop(host);

    let work = fixture.work().await;
    let card = work
        .id_for(WorkNodeKind::Card, &card_key(run_id, GATED))
        .expect("card id");
    assert_eq!(
        work.node(&card)
            .await
            .expect("the drive projected the card")
            .kind,
        WorkNodeKind::Card
    );
    let question = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: format!("q-{run_id}"),
                author: Author::new(AGENT).expect("author"),
                body: "may I publish?".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, card.clone())],
        )
        .await
        .expect("the agent asks on the card");
    (card.as_str().to_owned(), question.id.as_str().to_owned())
}

/// Lands an answer on the gate waiting at `run_id`'s gated step exactly as a racing answerer
/// that won the write but has not yet resumed the run would leave it.
pub async fn racing_answer_landed(fixture: &Fixture, run_id: &str, question_id: &str) {
    let gate = fixture
        .settings()
        .await
        .gate_get(run_id, GATED)
        .await
        .expect("read the gate")
        .expect("the run waits at its gate");
    let question = hylla_fe_api::parse_node_id(question_id).expect("question id");
    fixture
        .work()
        .await
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Answer,
                key: gate.uuid,
                author: Author::new(DEVELOPER).expect("author"),
                body: "the racer's answer".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::Answers, question)],
        )
        .await
        .expect("the racer's answer lands");
}
