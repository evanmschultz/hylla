//! THE AGENT-PROTOCOL SKILL REACHES A REAL SPAWNED AGENT.
//!
//! The renderer has been tested since it was written and has never been CALLED by production;
//! that is the defect this file exists to close, so a renderer assertion would re-prove the one
//! thing that already worked. The oracle here is the FILE, read from inside the spawned agent's
//! own cwd, by the agent process itself.
//!
//! WHY THE HARNESS COPIES THE FILE OUT: `spawn_one` GCs the run tree on the way out, so nothing
//! survives the run to inspect afterwards. The declared `argv[0]` is therefore a script that
//! copies the seeded body out of its cwd to a path outside the tree. That makes the assertion
//! observational rather than structural — it reads what the AGENT could read, which is the
//! property, where an assertion on `route.extra_seed_files` would pass over a seed leg that
//! wrote the bytes somewhere the harness never looks.
//!
//! An inert change cannot satisfy it: delete the `agent_protocol_seed` push in `step.rs` and the
//! copy finds no file, so the capture is absent.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::json;
use time::OffsetDateTime;

use hylla_audit::AuditDb;
use hylla_harness::{RunDir, ToolDef};
use hylla_runtime::admission::mint_and_record_root;
use hylla_runtime::routes::RouteInputs;
use hylla_runtime::run::{
    RunComposition, SpawnerComposition, admit_run, resolve_spawner, run_admitted,
};
use hylla_runtime::step::render_step_prompts;
use hylla_settings::{
    AgentRouteRow, ApiAuthMode, HarnessProfile as DeclaredProfile,
    OutputMode as DeclaredOutputMode, ProfileName, SettingsDb,
};
use hylla_test_support::warm_up::write_admitted_script;
use hylla_workflow::{
    CancelToken, DEFINITION_SCHEMA_VERSION, EventEmitter, Graph, Inputs, Node, PromptKey,
    RetryPolicy, RunStatus, WorkflowDefinition,
};

const AGENT_TYPE: &str = "enrichment";
const PROFILE: &str = "agent-skill-seeded";
const WORKFLOW_ID: &str = "wf-agent-skill-seeded";
const RUN_ID: &str = "agent-skill-seeded-run";
const NODE_ID: &str = "solo";
const ARTIFACT: &str = "github.com/hylla/agent-skill-seeded";
const BRANCH: &str = "main";
const SNAPSHOT: i64 = 3;
const PROMPT_GROUP: &str = "agent-skill-seeded-prompts";
const PROMPT_BODY: &str = "seeded skill";
const MODEL: &str = "seed-model";
/// The declared harness.
const HARNESS: &str = "claude";

/// Where the spawner seeds the body for this harness, relative to the agent's own cwd.
const SEEDED_AT: &str = ".hylla/agent-protocol.md";

/// The summary the declared upstream advertises for every tool — the string the generated block
/// must carry VERBATIM if it was rendered from the pinned inventory rather than from anything
/// compiled in.
const ADVERTISED: &str = "advertised by this run's declared upstream";

/// The tools the declared upstream advertises, which this run pins against.
const PINNED: [&str; 5] = [
    "hylla_enrichment_context",
    "hylla_submit_summary",
    "hylla_enrichment_ready",
    "hylla_search",
    "hylla_node_full",
];

/// The pinned tools `enrichment.toml` keeps: the only ones the skill may name.
const KEPT: [&str; 3] = [
    "hylla_enrichment_context",
    "hylla_submit_summary",
    "hylla_enrichment_ready",
];

/// A tool inside the sealed ceiling but NOT pinned by this run — the discriminator for
/// spawn-filtering. Its presence in a rendered skill would mean the body came from a compiled
/// list rather than from this spawn's inventory.
const UNPINNED: &str = "hylla_gdd_commit";

fn pin_tools() -> Vec<ToolDef> {
    PINNED
        .into_iter()
        .map(|name| {
            ToolDef::new(
                name,
                Some(ADVERTISED.into()),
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

/// THE OBSERVER. `argv[0]` of the declared harness: a script that copies the seeded body out of
/// its own cwd, records the argv it was launched with, and exits.
///
/// Both halves are needed and neither is the other: the file proves the SEED landed where the
/// agent can read it, and the argv proves the harness was told to LOAD it — a claude spawn reaches
/// the body by flag, so a seeded file nothing points at is a dead channel that a file-only
/// assertion books as a pass.
///
/// The trailing `echo` is the harness's own requirement, not the oracle's: a Text-mode run with
/// no terminal output is refused (DF-5). It is unconditional so a failed `cp` still reaches the
/// file assertion, where the diagnosis is "no skill in cwd" rather than a spawn-shape error.
fn write_capture_script(dir: &str, capture: &str, argv_capture: &str) -> String {
    let path = format!("{dir}/capture.sh");
    // Started once here, so the spawn's own limit does not pay the OS's check of a new file; that
    // start ends before the script copies or records anything.
    write_admitted_script(
        Path::new(&path),
        &format!(
            "#!/bin/sh\ncp {SEEDED_AT} '{capture}'\nprintf '%s\\n' \"$@\" > '{argv_capture}'\n\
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

/// Declares a floor vouching the capture script this probe runs instead of a real `claude`, and
/// returns its name. The SHIPPED floor vouches `claude` and nothing else, so a probe running its
/// own binary declares its own floor rather than widening the shipped one.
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
        kind: HARNESS.to_string(),
        profile_name: Some(PROFILE.to_string()),
        model: MODEL.to_string(),
        base_policy_ref: "enrichment".to_string(),
        upstream_command: "hylla".to_string(),
        upstream_args: vec!["serve".to_string()],
        upstream_env_names: Vec::new(),
        updated_at: OffsetDateTime::UNIX_EPOCH,
        deny_set_ref: Some(deny_set_ref),
        effort: None,
        max_turns: None,
    }
}

fn definition() -> WorkflowDefinition {
    WorkflowDefinition {
        id: WORKFLOW_ID.to_string(),
        name: "agent skill seeded".to_string(),
        schema_version: DEFINITION_SCHEMA_VERSION,
        graph: Graph {
            nodes: vec![Node::Agent {
                id: NODE_ID.to_string(),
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

    /// THE ORACLE: a real run through the production entry point leaves the agent-protocol skill in
    /// the spawned agent's own cwd, generated from the tools THIS run pinned.
    #[tokio::test]
    async fn a_spawned_agent_finds_the_protocol_skill_in_its_own_cwd() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = tmp.path().to_str().expect("utf8 tempdir").to_string();
        let capture = format!("{base}/captured-by-the-agent.md");
        let argv_capture = format!("{base}/captured-argv.txt");
        let argv0 = write_capture_script(&base, &capture, &argv_capture);

        let settings = SettingsDb::open(format!("{base}/settings.db").as_str())
            .await
            .expect("open settings.db");
        let group = ProfileName::parse(PROMPT_GROUP).expect("well-formed group");
        settings.group_create(&group).await.expect("prompt group");
        settings
            .prompt_upsert(&[], &group, AGENT_TYPE, "summarize", PROMPT_BODY)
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
        let audit = AuditDb::open(
            format!("{base}/audit.db").as_str(),
            hylla_test_support::shipped_lock_policy(),
        )
        .await
        .expect("open audit.db");
        let emitter = Arc::new(EventEmitter::new(settings.clone(), 64));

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
        .expect("the minted capability admits its own definition and scope");

        let prompts = render_step_prompts(&settings, admitted.definition())
            .await
            .expect("the declared prompt renders");
        let mut route_inputs = HashMap::new();
        route_inputs.insert(
            AGENT_TYPE.to_string(),
            RouteInputs {
                pin_tools: pin_tools(),
                bind_gdd_identity: false,
                // The route declares NO extra files of its own: the skill must arrive because the
                // spawner seeds it, never because this test handed it over.
                extra_seed_files: Vec::new(),
                driver: None,
            },
        );
        let spawner = resolve_spawner(
            &admitted,
            SpawnerComposition {
                settings: settings.clone(),
                prompts,
                audit,
                run_root: format!("{base}/runs"),
                route_inputs,
                spawn_concurrency: 1,
                serve: hylla_runtime::serve_binding::RunServe::new(
                    format!("{base}/data"),
                    None,
                    hylla_runtime::GateProgram::new("/opt/hylla/bin/hylla").expect("absolute"),
                ),
                gate: hylla_runtime::GateProgram::new("/opt/hylla/bin/hylla").expect("absolute"),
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
                emitter: emitter.clone(),
                hook_seed: 0,
                retry: RetryPolicy::none(),
            },
            CancelToken::new(),
        )
        .await
        .expect("assembly must not fail on infra");
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

        // THE ASSERTION: the bytes the agent process itself read out of its cwd.
        let seeded = std::fs::read_to_string(&capture).unwrap_or_else(|err| {
            panic!(
                "the spawned agent found no {SEEDED_AT} in its own cwd ({err}): the protocol skill \
             never reached the RunDir"
            )
        });

        // …and the harness was actually told to load it. Seeding alone leaves the channel dead.
        let argv: Vec<String> = std::fs::read_to_string(&argv_capture)
            .expect("the spawned agent recorded its argv")
            .lines()
            .map(str::to_owned)
            .collect();
        let at = argv
            .iter()
            .position(|a| a == "--append-system-prompt-file")
            .unwrap_or_else(|| panic!("the spawn was never told to load the protocol: {argv:?}"));
        assert!(
            argv[at + 1].ends_with(&format!("workspace/{SEEDED_AT}")),
            "the load flag points somewhere else: {:?}",
            argv[at + 1]
        );

        assert!(
            seeded.starts_with("# Hylla agent protocol (generated)"),
            "the seeded file is not the rendered protocol skill: {seeded:?}"
        );

        // GENERATED FROM THE PINNED INVENTORY, not from a list compiled in here: every pinned tool the
        // ceiling keeps appears carrying the summary the declared upstream advertised…
        for name in KEPT {
            assert!(
                seeded.contains(&format!("- `{name}` — {ADVERTISED}")),
                "the generated block omits {name} or did not render the advertised summary"
            );
        }
        // …and one the upstream advertises but the ceiling drops is never named to the agent.
        for name in PINNED.iter().filter(|name| !KEPT.contains(name)) {
            assert!(
                !seeded.contains(name),
                "{name} was named to an agent its ceiling keeps it from calling"
            );
        }

        // SPAWN-FILTERED, and this is the discriminating half: a tool this run did not pin appears
        // nowhere, so the body cannot have come from a fixed list.
        assert!(
            !seeded.contains(UNPINNED),
            "{UNPINNED} was named to an agent that cannot call it"
        );

        // STARVED: the skill carries the protocol and the spawn's own tools, not a corpus of prose.
        assert!(
            seeded.len() < 4096,
            "the seeded skill is {} bytes — context bloat in every spawned agent",
            seeded.len()
        );

        eprintln!(
            "AGENT-READ SKILL for {RUN_ID}: {} bytes, {} pinned tools",
            seeded.len(),
            PINNED.len()
        );
    }
}
