//! A SPAWNED AGENT'S SERVER READS THE RUN'S OWN STORE, UNDER THE RUN'S OWN PROMPT PROFILE, AT THE
//! ROUTE'S DECLARED EFFORT.
//!
//! Every spawn starts from a cleared environment, so an unbound `hylla serve` would open the
//! platform default — the developer's real store — while the run reads another. The run's state
//! root is resolved here the production way, from a cascade carrying a scratch `HYLLA_DATA_DIR`,
//! and the oracle is what the AGENT PROCESS was handed: its argv, its environment, and the MCP
//! config file its harness would launch the server from, each copied out by the process itself
//! before the run tree is collected.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};
use time::OffsetDateTime;

use hylla_audit::AuditDb;
use hylla_config::{Cascade, DATA_DIR_VAR, Layer, resolve_data_dirs};
use hylla_harness::{RunDir, ToolDef};
use hylla_runtime::admission::mint_and_record_root;
use hylla_runtime::routes::RouteInputs;
use hylla_runtime::run::{
    RunComposition, SpawnerComposition, admit_run, resolve_spawner, run_admitted,
};
use hylla_runtime::serve_binding::RunServe;
use hylla_runtime::step::render_step_prompts;
use hylla_settings::{
    AgentRouteRow, ApiAuthMode, HarnessProfile as DeclaredProfile,
    OutputMode as DeclaredOutputMode, ProfileName, SettingsDb, SettingsError,
};
use hylla_test_support::warm_up::write_admitted_script;
use hylla_workflow::{
    CancelToken, DEFINITION_SCHEMA_VERSION, EventEmitter, Graph, Inputs, Node, PromptKey,
    RetryPolicy, RunStatus, WorkflowDefinition,
};

const AGENT_TYPE: &str = "enrichment";
const PROFILE: &str = "spawn-serve-binding";
const WORKFLOW_ID: &str = "wf-spawn-serve-binding";
const RUN_ID: &str = "spawn-serve-binding-run";
const ARTIFACT: &str = "github.com/hylla/spawn-serve-binding";
const BRANCH: &str = "main";
const SNAPSHOT: i64 = 3;
/// The gate the host hands the run. The capturing agent never launches it.
const GATE: &str = "/opt/hylla/bin/hylla";
const PROMPT_GROUP: &str = "spawn-serve-binding-prompts";
/// The profile the artifact was ingested under — what every server of the run must be bound to.
const INGESTED_UNDER: &str = "ingested-under-this";
const EFFORT: &str = "low";

fn pin_tools() -> Vec<ToolDef> {
    [
        "hylla_enrichment_context",
        "hylla_submit_summary",
        "hylla_enrichment_ready",
    ]
    .into_iter()
    .map(|name| {
        ToolDef::new(
            name,
            Some("advertised".into()),
            json!({
                "type": "object",
                "properties": {
                    "artifact_id": {"type": "string"},
                    "branch": {"type": "string"},
                    "version_pin": {"type": "string"}
                },
                "required": ["artifact_id", "branch", "version_pin"]
            }),
        )
    })
    .collect()
}

/// `argv[0]` of the declared harness: copies out the MCP config and settings its argv names,
/// its argv, and its own environment, then answers.
fn write_capture_script(dir: &str) -> String {
    let path = format!("{dir}/capture.sh");
    // Started once here, so the spawn's own limit does not pay the OS's check of a new file; that
    // start ends before the script copies or records anything.
    write_admitted_script(
        Path::new(&path),
        &format!(
            "#!/bin/sh\nprev=\nfor a in \"$@\"; do\n  case \"$prev\" in\n    \
             --mcp-config) cp \"$a\" '{dir}/cap-mcp.json' ;;\n    \
             --settings) cp \"$a\" '{dir}/cap-settings.json' ;;\n  esac\n  prev=\"$a\"\ndone\n\
             printf '%s\\n' \"$@\" > '{dir}/cap-argv.txt'\nenv > '{dir}/cap-env.txt'\n\
             echo agent-ran\n"
        ),
    );
    path
}

fn declared_profile(base: &str, argv0: &str) -> DeclaredProfile {
    DeclaredProfile {
        name: PROFILE.to_string(),
        argv: vec![
            argv0.to_string(),
            format!("--model={}", hylla_settings::MODEL_PLACEHOLDER),
        ],
        env: BTreeMap::new(),
        env_names: Vec::new(),
        cwd: None,
        config_dir: RunDir::new(base, "cfg").workspace(),
        mcp_seed: Some(json!({ "mcpServers": {} })),
        output_mode: DeclaredOutputMode::Text,
        timeout_ms: 30_000,
        api_auth_mode: ApiAuthMode::Subscription,
        api_key_env_var: None,
        api_base_url: None,
        updated_at: OffsetDateTime::UNIX_EPOCH,
    }
}

/// Declares a floor vouching the capture script and returns its name.
async fn stub_floor(settings: &SettingsDb, argv0: &str) -> String {
    settings
        .deny_set_set(
            "claude-stub-floor",
            &json!({ "deny": ["Bash"], "argv_allow": [argv0, "--model"] }).to_string(),
        )
        .await
        .expect("declare the stub floor");
    "claude-stub-floor".to_string()
}

fn declared_route(deny_set_ref: String) -> AgentRouteRow {
    AgentRouteRow {
        agent_type: AGENT_TYPE.to_string(),
        kind: "claude".to_string(),
        profile_name: Some(PROFILE.to_string()),
        model: "seed-model".to_string(),
        base_policy_ref: "enrichment".to_string(),
        upstream_command: hylla_settings::HYLLA_PLACEHOLDER.to_string(),
        upstream_args: vec!["serve".to_string()],
        upstream_env_names: Vec::new(),
        updated_at: OffsetDateTime::UNIX_EPOCH,
        deny_set_ref: Some(deny_set_ref),
        effort: Some(EFFORT.to_string()),
        max_turns: None,
    }
}

fn definition() -> WorkflowDefinition {
    WorkflowDefinition {
        id: WORKFLOW_ID.to_string(),
        name: "spawn serve binding".to_string(),
        schema_version: DEFINITION_SCHEMA_VERSION,
        graph: Graph {
            nodes: vec![Node::Agent {
                id: "solo".to_string(),
                agent_type: AGENT_TYPE.to_string(),
                prompt: PromptKey::new(PROMPT_GROUP, AGENT_TYPE, "summarize"),
                inputs: Inputs::new(),
                gate: None,
                for_each: None,
            }],
            edges: Vec::new(),
        },
        subscriptions: Vec::new(),
        hook_kinds: Vec::new(),
        board: None,
    }
}

mod real_program {
    use super::*;

    /// THE ORACLE: the run's own state root reaches the agent's MCP server entry and no other channel
    /// the agent process sees; the ingested profile rides the server's argv; the effort rides the
    /// harness argv.
    #[tokio::test]
    async fn the_agent_server_gets_the_run_root_profile_and_effort() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = tmp.path().to_str().expect("utf8 tempdir").to_string();
        let scratch_root = format!("{base}/scratch-data-root");
        let argv0 = write_capture_script(&base);

        let settings = SettingsDb::open(format!("{base}/settings.db").as_str())
            .await
            .expect("open settings.db");
        let group = ProfileName::parse(PROMPT_GROUP).expect("well-formed group");
        settings.group_create(&group).await.expect("prompt group");
        settings
            .prompt_upsert(&[], &group, AGENT_TYPE, "summarize", "task")
            .await
            .expect("persist the prompt body");
        settings
            .harness_upsert(&declared_profile(&base, &argv0))
            .await
            .expect("persist the harness row");
        settings
            .routes_set(&declared_route(stub_floor(&settings, &argv0).await))
            .await
            .expect("persist the route row");
        settings
            .artifact_prompt_profile_set(
                ARTIFACT,
                BRANCH,
                &ProfileName::parse(INGESTED_UNDER).expect("profile"),
            )
            .await
            .expect("record the ingest's profile");

        // The root a process launched under a scratch HYLLA_DATA_DIR resolves, the production way.
        let mut cascade = Cascade::new();
        cascade.push(Layer::from_pairs(
            [(DATA_DIR_VAR.to_owned(), scratch_root.clone())].into_iter(),
        ));
        let dirs = resolve_data_dirs(&cascade, None).expect("resolve the scratch root");
        let serve = RunServe::resolve(
            &settings,
            &dirs,
            &cascade,
            ARTIFACT,
            BRANCH,
            hylla_runtime::GateProgram::new(GATE).expect("absolute"),
        )
        .await
        .expect("resolve the run's serve binding");
        assert_eq!(serve.data_dir(), scratch_root);

        let audit = AuditDb::open(
            format!("{base}/audit.db").as_str(),
            hylla_test_support::shipped_lock_policy(),
        )
        .await
        .expect("open audit.db");
        let minted =
            mint_and_record_root(&audit, RUN_ID, WORKFLOW_ID, ARTIFACT, BRANCH, SNAPSHOT, 1)
                .await
                .expect("mint the root capability");
        let admitted = admit_run(
            &audit,
            &minted.token,
            definition(),
            ARTIFACT,
            BRANCH,
            SNAPSHOT,
        )
        .await
        .expect("admitted");
        let prompts = render_step_prompts(&settings, admitted.definition())
            .await
            .expect("the declared prompt renders");
        let route_inputs = HashMap::from([(
            AGENT_TYPE.to_string(),
            RouteInputs {
                pin_tools: pin_tools(),
                bind_gdd_identity: false,
                extra_seed_files: Vec::new(),
                driver: None,
            },
        )]);
        let spawner = resolve_spawner(
            &admitted,
            SpawnerComposition {
                settings: settings.clone(),
                prompts,
                audit,
                run_root: format!("{base}/runs"),
                route_inputs,
                spawn_concurrency: 1,
                serve,
                gate: hylla_runtime::GateProgram::new(GATE).expect("absolute"),
            },
        )
        .await
        .expect("the persisted routes resolve");
        let report = run_admitted(
            &admitted,
            RunComposition {
                spawner,
                step_cache_root: PathBuf::from(format!("{base}/cache")),
                step_concurrency: 1,
                emitter: Arc::new(EventEmitter::new(settings.clone(), 64)),
                hook_seed: 0,
                retry: RetryPolicy::none(),
            },
            CancelToken::new(),
        )
        .await
        .expect("assembly must not fail on infra");
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

        let read = |name: &str| {
            std::fs::read_to_string(format!("{base}/{name}"))
                .unwrap_or_else(|e| panic!("the agent did not capture {name}: {e}"))
        };
        let mcp: Value = serde_json::from_str(&read("cap-mcp.json")).expect("mcp config json");
        let server = &mcp["mcpServers"]["hylla"];
        // The host's gate, by the absolute path it handed the run: nothing is looked up on PATH.
        assert_eq!(server["command"], GATE, "{mcp}");
        assert_eq!(server["args"][0], "lagom-gate", "{mcp}");

        // THE ROOT: on the server entry, exactly, as the variable the server's cascade reads.
        let expected_env: serde_json::Map<String, Value> =
            [(DATA_DIR_VAR.to_owned(), Value::String(scratch_root.clone()))]
                .into_iter()
                .collect();
        assert_eq!(
            server["env"],
            Value::Object(expected_env),
            "the agent's server is not pointed at the run's root: {mcp}"
        );

        // …and in no other channel the agent process sees.
        let argv = read("cap-argv.txt");
        let env = read("cap-env.txt");
        let harness_settings = read("cap-settings.json");
        for (channel, text) in [
            ("harness argv", &argv),
            ("harness env", &env),
            ("harness settings", &harness_settings),
        ] {
            assert!(
                !text.contains(&scratch_root) && !text.contains(DATA_DIR_VAR),
                "the run root leaked into the {channel}: {text}"
            );
        }
        let mcp_args: Vec<&str> = server["args"]
            .as_array()
            .expect("server args")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(
            !mcp_args.iter().any(|a| a.contains(&scratch_root)),
            "the root must ride the server env, not its argv: {mcp_args:?}"
        );

        // THE SERVER: the route's `{hylla}` upstream is the host's own binary, so a host with no
        // `hylla` on PATH still starts its agents' server.
        let upstream_at = mcp_args
            .iter()
            .position(|a| *a == "--")
            .unwrap_or_else(|| panic!("the gate names no upstream: {mcp_args:?}"));
        assert_eq!(
            mcp_args[upstream_at + 1..upstream_at + 3],
            [GATE, "serve"],
            "{mcp_args:?}"
        );

        // THE PROFILE: the one the artifact was ingested under, on the server's own argv.
        let at = mcp_args
            .iter()
            .position(|a| *a == "--prompt-profile")
            .unwrap_or_else(|| panic!("no prompt profile bound on the server: {mcp_args:?}"));
        assert_eq!(mcp_args[at + 1], INGESTED_UNDER, "{mcp_args:?}");

        // THE EFFORT: the route's declaration on the harness argv.
        assert!(
            argv.lines().any(|l| l == format!("--effort={EFFORT}")),
            "the declared effort never reached the harness: {argv}"
        );
    }
}

/// The root's name stays reserved: a route cannot name the root variable itself, so the root the
/// run hands over is never one a route chose.
#[tokio::test]
async fn a_route_naming_the_data_dir_variable_is_refused() {
    let settings = SettingsDb::open_in_memory().await.expect("open");
    settings
        .seed_default_harness_profiles()
        .await
        .expect("seed referents");
    let mut route = declared_route("claude-default".to_string());
    route.profile_name = Some("claude".to_string());
    route.upstream_env_names = vec![DATA_DIR_VAR.to_string()];
    let err = settings
        .routes_set(&route)
        .await
        .expect_err("a route must not name the root variable");
    assert!(
        matches!(err, SettingsError::InvalidRouteEnvName { .. }),
        "{err:?}"
    );

    route.upstream_env_names = Vec::new();
    settings.routes_set(&route).await.expect("control");
}
