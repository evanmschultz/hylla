//! Integration test: every agent `hylla workflow run` spawns is handed the MCP
//! config of a serve pinned to THAT step's card and THAT spawn's identity.
//!
//! The stub harness copies the generated MCP config and the lagom mint record it
//! refires out of its RunDir before the tree is collected, so the observables are
//! the exact files the agent's gated server was built from.
//! The card key is joined to the card the run projected into `work.db` and the
//! agent id to the identity `audit.db` promoted for that step, so neither half can
//! be satisfied by a value the spawner invented.

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use hylla_audit::AuditDb;
use hylla_config::{Cascade, DataDirs, Layer, STORAGE_WRITE_DEFAULTS_TOML, resolve_data_dirs};
use hylla_runtime::admission::mint_and_record_root;
use hylla_runtime::work_projection::card_key;
use hylla_settings::{AgentRouteRow, ApiAuthMode, OutputMode, ProfileName, SettingsDb};
use hylla_work::{WorkGraph, WorkNodeKind};
use hylla_workflow::{
    DEFINITION_SCHEMA_VERSION, Graph, Inputs, Node, PromptKey, WorkflowDefinition,
};
use serde_json::{Value, json};

const WF_ID: &str = "wf-spawn-card-pin-4d1a";
const ARTIFACT: &str = "github.com/hylla/spawn-card-pin-artifact";
const BRANCH: &str = "operator/spawn-card-pin-branch";
const SNAPSHOT: i64 = 161_803;
const AGENT: &str = "spawn-card-pin-agent";
const PROMPT_GROUP: &str = "spawn-card-pin-group";
const NODE_TYPE: &str = "spawn-card-pin.step";
const ACTION: &str = "generate";
/// Two steps, so a spawner handing every agent one card or one identity is visible.
const STEPS: [&str; 2] = ["first", "second"];
/// The shipped ceiling a workflow step agent runs under.
const CEILING: &str = "workflow-step";
/// Card tools carrying the author as well as the card.
const CARD_WRITE_TOOLS: [&str; 3] = ["hylla_card_comment", "hylla_card_ask", "hylla_card_outcome"];

fn write_script(path: &Path, body: &str) {
    std::fs::write(path, format!("#!/bin/sh\n{body}")).expect("write stub");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod stub");
}

/// A harness copying the MCP config it was handed, and the lagom mint record that
/// config refires, into `record_dir` under one per-process suffix. Builtins only:
/// the harness runs with an emptied environment and no `PATH`. The RunDir layout
/// puts the agent's cwd beside the `claude/` and `lagom/` dirs.
fn recording_harness(dir: &Path, record_dir: &Path) -> PathBuf {
    let path = dir.join("harness.sh");
    let copy = |from: &str, to: &str| {
        format!(
            "while IFS= read -r line || [ -n \"$line\" ]; do printf '%s\\n' \"$line\"; done \
             < {from} > \"{}/{to}-$$.json\"\n",
            record_dir.display()
        )
    };
    write_script(
        &path,
        &format!(
            "{}{}printf 'stub harness done\\n'\n",
            copy("../claude/mcp.json", "mcp"),
            copy("../lagom/mint.json", "mint"),
        ),
    );
    path
}

/// An upstream advertising the enrichment tools with their authority triple plus
/// the card tools in the shape `hylla serve` lists them.
fn stub_upstream(dir: &Path) -> PathBuf {
    let authority = json!({
        "type": "object",
        "properties": {
            "artifact_id": {"type": "string"},
            "branch": {"type": "string"},
            "version_pin": {"type": "string"}
        },
        "required": ["artifact_id", "branch", "version_pin"]
    });
    let mut tools: Vec<Value> = [
        "hylla_enrichment_context",
        "hylla_submit_summary",
        "hylla_enrichment_ready",
        "hylla_search",
        "hylla_node_full",
    ]
    .into_iter()
    .map(|name| json!({"name": name, "inputSchema": authority}))
    .collect();
    tools.push(json!({"name": "hylla_card_get", "inputSchema": {
        "type": "object",
        "properties": {"card_id": {"type": "string"}},
        "required": ["card_id"]
    }}));
    for name in CARD_WRITE_TOOLS {
        tools.push(json!({"name": name, "inputSchema": {
            "type": "object",
            "properties": {
                "card_id": {"type": "string"},
                "agent_id": {"type": "string"},
                "body": {"type": "string"}
            },
            "required": ["card_id", "agent_id", "body"]
        }}));
    }
    tools.push(json!({"name": "hylla_card_ack", "inputSchema": {
        "type": "object",
        "properties": {
            "card_key": {"type": "string"},
            "item_id": {"type": "string"}
        },
        "required": ["card_key", "item_id"]
    }}));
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

async fn declare(dir: &Path, dirs: &DataDirs, record_dir: &Path) {
    std::fs::create_dir_all(dirs.root.path.as_std_path()).expect("create data root");
    let settings = SettingsDb::open(&dirs.settings_db.path)
        .await
        .expect("open settings.db");
    WorkflowDefinition {
        id: WF_ID.to_owned(),
        name: "Spawn Card Pin".to_owned(),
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
            edges: vec![],
        },
    }
    .persist(&settings)
    .await
    .expect("declare the workflow");

    let group = ProfileName::parse(PROMPT_GROUP).expect("group name");
    settings.group_create(&group).await.expect("prompt group");
    settings
        .prompt_upsert(&[], &group, NODE_TYPE, ACTION, "Do the step.\n")
        .await
        .expect("prompt body");

    let harness = recording_harness(dir, record_dir);
    // The route's deny set is the SHIPPED default so this fixture cannot drift from the policy
    // the product actually stamps, with `argv_allow` pointed at the stub this probe runs instead
    // of a real `claude`.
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
    profile.name = "spawn-card-pin-stub".to_owned();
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
            model: "declared-spawn-card-pin-model".to_owned(),
            base_policy_ref: CEILING.to_owned(),
            upstream_command: upstream.to_str().expect("utf8").to_owned(),
            upstream_args: Vec::new(),
            upstream_env_names: Vec::new(),
            updated_at: profile.updated_at,
            deny_set_ref: Some("claude-default-stub".to_owned()),
            effort: None,
        })
        .await
        .expect("declare the route");
}

/// The value following `flag` in `args`, refusing a flag given twice: a second
/// occurrence would leave which value the serve binds to argument-parser order.
fn flag_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    let hits: Vec<usize> = args
        .iter()
        .enumerate()
        .filter(|(_, arg)| *arg == flag)
        .map(|(at, _)| at)
        .collect();
    assert!(hits.len() <= 1, "{flag} given more than once: {args:?}");
    hits.first()
        .and_then(|at| args.get(at + 1))
        .map(String::as_str)
}

fn read_json(path: &Path) -> Value {
    let raw = std::fs::read_to_string(path).expect("read a recorded file");
    serde_json::from_str(&raw).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

/// One spawn as its agent saw it: the single gated server's argv, and the lagom
/// mint record that server refires.
struct RecordedSpawn {
    server_args: Vec<String>,
    mint: Value,
}

/// Every spawn the harness recorded, its MCP config paired with its mint record
/// by the harness process id both copies carry.
fn recorded_spawns(record_dir: &Path) -> Vec<RecordedSpawn> {
    let mut spawns = Vec::new();
    for entry in std::fs::read_dir(record_dir).expect("read the record dir") {
        let path = entry.expect("dir entry").path();
        let name = path.file_name().and_then(|n| n.to_str()).expect("utf8");
        let Some(suffix) = name.strip_prefix("mcp-") else {
            continue;
        };
        let config = read_json(&path);
        let servers = config["mcpServers"]
            .as_object()
            .unwrap_or_else(|| panic!("no mcpServers object: {config}"));
        assert_eq!(servers.len(), 1, "one gated server per agent: {config}");
        let server = servers.values().next().expect("one server");
        let server_args = server["args"]
            .as_array()
            .unwrap_or_else(|| panic!("server carries no args: {server}"))
            .iter()
            .map(|arg| arg.as_str().expect("string arg").to_owned())
            .collect();
        let mint = read_json(&record_dir.join(format!("mint-{suffix}")));
        spawns.push(RecordedSpawn { server_args, mint });
    }
    spawns
}

/// The value the minted policy pins `arg` of `tool` to, or `None` when it pins
/// nothing there.
fn minted_pin<'a>(mint: &'a Value, tool: &str, arg: &str) -> Option<&'a str> {
    mint["resolved"]["policy"]["tools"][tool]["args"][arg]["pin"].as_str()
}

/// The minted upstream argv, which is what the wrapped serve binds.
fn minted_upstream_args(mint: &Value) -> Vec<String> {
    mint["resolved"]["upstream"]["args"]
        .as_array()
        .unwrap_or_else(|| panic!("the mint carries no upstream argv: {mint}"))
        .iter()
        .map(|arg| arg.as_str().expect("string arg").to_owned())
        .collect()
}

/// THE ORACLE. Each spawned agent's minted lagom policy pins every card tool's
/// `card_id` to the key of the card its step projected into `work.db`, and every
/// card write tool's `agent_id` to the identity `audit.db` promoted for that
/// step's run; its MCP config's serve argv and the mint's upstream carry the same
/// pair as `--card-id`/`--agent-id`.
#[tokio::test]
async fn each_spawned_agent_is_pinned_to_its_steps_card_and_its_own_agent_id() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let data_dir = tmp.path().join("data");
    let record_dir = tmp.path().join("records");
    std::fs::create_dir_all(&record_dir).expect("record dir");
    let cascade = cascade(&data_dir);
    let dirs = resolve_data_dirs(&cascade, None).expect("data dirs resolve");
    declare(tmp.path(), &dirs, &record_dir).await;

    let audit = AuditDb::open(&dirs.audit_db().path)
        .await
        .expect("open audit.db");
    let minted = mint_and_record_root(&audit, WF_ID, WF_ID, ARTIFACT, BRANCH, SNAPSHOT, 1)
        .await
        .expect("mint the grant");
    drop(audit);

    let out = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .env("HYLLA_DATA_DIR", &data_dir)
        .args([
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
            "5",
        ])
        .output()
        .expect("spawn hylla");
    assert!(
        out.status.success(),
        "workflow run failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("--json report parses");
    assert_eq!(report["status"], "completed", "{report}");
    let run_id = report["run_id"].as_str().expect("report names the run");

    let promoted: BTreeMap<String, String> = AuditDb::open(&dirs.audit_db().path)
        .await
        .expect("reopen audit.db")
        .runs_by_workflow(WF_ID, None)
        .await
        .expect("promoted runs")
        .items
        .into_iter()
        .map(|run| {
            (
                run.step_key.expect("a step run carries its key"),
                run.agent_id,
            )
        })
        .collect();
    assert_eq!(
        promoted.keys().map(String::as_str).collect::<Vec<_>>(),
        STEPS.to_vec(),
        "one promoted run per step: {promoted:?}"
    );

    let spawns = recorded_spawns(&record_dir);
    assert_eq!(spawns.len(), STEPS.len(), "one recorded spawn per step");
    let pins: BTreeMap<String, String> = spawns
        .iter()
        .map(|spawn| {
            let args = &spawn.server_args;
            let card = flag_value(args, "--card-id")
                .unwrap_or_else(|| panic!("the serve argv carries no --card-id: {args:?}"));
            let agent = flag_value(args, "--agent-id")
                .unwrap_or_else(|| panic!("the serve argv carries no --agent-id: {args:?}"));

            let upstream = minted_upstream_args(&spawn.mint);
            assert_eq!(
                flag_value(&upstream, "--card-id"),
                Some(card),
                "{upstream:?}"
            );
            assert_eq!(
                flag_value(&upstream, "--agent-id"),
                Some(agent),
                "{upstream:?}"
            );

            assert_eq!(
                minted_pin(&spawn.mint, "hylla_card_get", "card_id"),
                Some(card),
                "the minted policy must pin hylla_card_get to this spawn's card: {}",
                spawn.mint
            );
            for tool in CARD_WRITE_TOOLS {
                assert_eq!(
                    minted_pin(&spawn.mint, tool, "card_id"),
                    Some(card),
                    "the minted policy must pin {tool} to this spawn's card: {}",
                    spawn.mint
                );
                assert_eq!(
                    minted_pin(&spawn.mint, tool, "agent_id"),
                    Some(agent),
                    "the minted policy must pin {tool} to this spawn's author: {}",
                    spawn.mint
                );
            }
            (card.to_owned(), agent.to_owned())
        })
        .collect();

    let expected: BTreeMap<String, String> = promoted
        .iter()
        .map(|(step, agent)| (card_key(run_id, step), agent.clone()))
        .collect();
    assert_eq!(
        pins, expected,
        "each agent's serve must be pinned to its own step's card and its own identity"
    );

    let work = WorkGraph::open(&dirs, &cascade)
        .await
        .expect("reopen work.db");
    for card in pins.keys() {
        let id = work.id_for(WorkNodeKind::Card, card).expect("card id");
        let node = work.node(&id).await.expect("the pinned card exists");
        assert_eq!(node.kind, WorkNodeKind::Card, "{card}");
    }
}

/// `hylla workflow run` under `run_id`, with no config file, returning the `--json` report.
async fn run_workflow(dirs: &DataDirs, data_dir: &Path, run_id: &str) -> Value {
    let audit = AuditDb::open(&dirs.audit_db().path)
        .await
        .expect("open audit.db");
    let minted = mint_and_record_root(&audit, run_id, WF_ID, ARTIFACT, BRANCH, SNAPSHOT, 1)
        .await
        .expect("mint the grant");
    drop(audit);
    let out = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .env("HYLLA_DATA_DIR", data_dir)
        .args([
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
            "5",
        ])
        .output()
        .expect("spawn hylla");
    assert!(
        out.status.success(),
        "workflow run failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("--json report parses");
    assert_eq!(report["status"], "completed", "{report}");
    report
}

/// The tool presences every recorded spawn's mint resolved, each as `(tool, presence)`.
fn minted_presences(record_dir: &Path) -> Vec<BTreeMap<String, String>> {
    recorded_spawns(record_dir)
        .iter()
        .map(|spawn| {
            spawn.mint["resolved"]["policy"]["tools"]
                .as_object()
                .expect("the mint carries tools")
                .iter()
                .map(|(tool, rule)| {
                    let presence = rule["presence"].as_str().unwrap_or("default").to_owned();
                    (tool.clone(), presence)
                })
                .collect()
        })
        .collect()
}

/// THE ORACLE for "the ceiling lives in settings.db": the policy lagom refires for a spawned
/// agent is the route's ceiling as settings.db holds it. The first run mints the shipped
/// `workflow-step` ceiling, read from no file; an edit through `hylla settings set` that drops
/// `hylla_card_ask` changes what the next run's agents are minted; `hylla settings reset`
/// brings the shipped ceiling back.
#[tokio::test]
async fn the_minted_ceiling_is_the_settings_row_and_follows_an_edit() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let data_dir = tmp.path().join("data");
    let record_dir = tmp.path().join("records");
    std::fs::create_dir_all(&record_dir).expect("record dir");
    let cascade = cascade(&data_dir);
    let dirs = resolve_data_dirs(&cascade, None).expect("data dirs resolve");
    declare(tmp.path(), &dirs, &record_dir).await;
    let hylla = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_hylla"))
            .env("HYLLA_DATA_DIR", &data_dir)
            .args(args)
            .output()
            .expect("run hylla");
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        out
    };
    let key = format!("lagom.policy.{CEILING}");
    let reset_records = || {
        std::fs::remove_dir_all(&record_dir).expect("clear records");
        std::fs::create_dir_all(&record_dir).expect("record dir");
    };

    run_workflow(&dirs, &data_dir, "run-shipped").await;
    for presences in minted_presences(&record_dir) {
        assert_eq!(
            presences.get("hylla_card_ask").map(String::as_str),
            Some("keep"),
            "the shipped ceiling keeps hylla_card_ask: {presences:?}"
        );
    }

    let shown: Value = serde_json::from_slice(&hylla(&["--json", "settings", "get", &key]).stdout)
        .expect("get report");
    let mut document = shown["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|f| f["key"] == key.as_str())
        .expect("the document field")["value"]
        .clone();
    document["tools"]["hylla_card_ask"]["presence"] = serde_json::json!("drop");
    hylla(&["settings", "set", &key, &document.to_string()]);

    reset_records();
    run_workflow(&dirs, &data_dir, "run-edited").await;
    let edited = minted_presences(&record_dir);
    assert_eq!(edited.len(), STEPS.len(), "one recorded spawn per step");
    for presences in edited {
        assert_eq!(
            presences.get("hylla_card_ask").map(String::as_str),
            Some("drop"),
            "the edited row reached the mint: {presences:?}"
        );
        assert_eq!(
            presences.get("hylla_card_get").map(String::as_str),
            Some("keep"),
            "{presences:?}"
        );
    }

    hylla(&["settings", "reset", &key]);
    reset_records();
    run_workflow(&dirs, &data_dir, "run-reset").await;
    for presences in minted_presences(&record_dir) {
        assert_eq!(
            presences.get("hylla_card_ask").map(String::as_str),
            Some("keep"),
            "reset brings the shipped ceiling back: {presences:?}"
        );
    }
}
