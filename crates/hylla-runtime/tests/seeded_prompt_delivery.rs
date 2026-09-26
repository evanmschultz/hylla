//! ORACLE: the summarize/concept bodies Hylla SEEDS are ordinary declared rows — a user edit to a
//! seeded body replaces the task text a spawned process receives, IN FULL.
//!
//! The chain is driven end to end through PRODUCTION code: the real seeding pass, a real on-disk
//! `settings.db`, the real `generation_prompt` resolution, the real `resolve_route_table` lowering,
//! and the real omp adapter, which places the prompt as the final positional argv element.
//!
//! WHY FULL EQUALITY AND NOT CONTAINMENT: a substring check over the delivered text passes while a
//! stale body survives alongside the new one — which is exactly the state a second, compiled
//! registry produces. The expectation is spelled out as its own literal, sharing no expression
//! with the body that is persisted.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde_json::json;
use time::OffsetDateTime;

use hylla_harness::{HarnessKind, RunDir, SpawnCredentials, adapter_for};
use hylla_runtime::generation_prompt::{GenerationPromptKey, with_task_text};
use hylla_runtime::routes::{SpawnInputs, resolve_route_table, to_harness_profile};
use hylla_settings::{
    AgentRouteRow, ApiAuthMode, HarnessProfile as DeclaredProfile,
    OutputMode as DeclaredOutputMode, ProfileName, SettingsDb,
};

const AGENT_TYPE: &str = "seeded-prompt-generation";
const PROFILE: &str = "seeded-prompt-generation";

/// The SELECTED seeded key — a summarize body a user is supposed to own.
const SELECTED_NODE_TYPE: &str = "code.function";
const SELECTED_ACTION: &str = "summarize";

/// The replacement body, as PERSISTED. Assembled from parts so the persisted value and the
/// expectation below share no expression.
fn persisted_edit() -> String {
    let opening = "Your task: state what this function computes, in one sentence.";
    let rule = "Name every side effect or say there are none.";
    format!("{opening}\n{rule}\n")
}

/// The INDEPENDENTLY CONSTRUCTED expectation: written out in full as its own literal, neither
/// derived from [`persisted_edit`] nor read back out of the database.
const EXPECTED_EDIT: &str = "Your task: state what this function computes, in one sentence.\n\
                             Name every side effect or say there are none.\n";

fn group() -> ProfileName {
    ProfileName::parse(hylla_settings::DEFAULT_PROFILE.as_str()).expect("the default group parses")
}

fn selected_key() -> GenerationPromptKey {
    GenerationPromptKey {
        group: group(),
        node_type: SELECTED_NODE_TYPE.to_string(),
        action: SELECTED_ACTION.to_string(),
    }
}

/// Repo root: the directory the persisted `base_policy_ref` is relative to. Resolved from the
/// manifest because nextest gives a test no meaningful cwd.
fn policy_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `omp` because its adapter places the prompt as the FINAL POSITIONAL ARGUMENT, which makes the
/// delivered text directly observable on the spawn request.
fn declared_profile(base: &str) -> DeclaredProfile {
    DeclaredProfile {
        name: PROFILE.to_string(),
        argv: vec![
            "/bin/echo".to_string(),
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

/// A floor vouching the stub program this probe runs instead of a real `omp`, named by absolute
/// path (an absolute `deny_set_ref` replaces the policy root it is joined onto). The SHIPPED asset
/// vouches `omp` and nothing else, so a probe running its own binary declares its own floor.
fn stub_floor(base: &str) -> String {
    let path = format!("{base}/omp-stub-floor.toml");
    std::fs::write(
        &path,
        "deny = [\"bash\"]\nargv_allow = [\"/bin/echo\", \"--model\"]\n",
    )
    .expect("write the stub floor");
    path
}

fn declared_route(base: &str) -> AgentRouteRow {
    AgentRouteRow {
        agent_type: AGENT_TYPE.to_string(),
        kind: "omp".to_string(),
        profile_name: PROFILE.to_string(),
        model: "seeded-prompt-model".to_string(),
        base_policy_ref: "packaging/lagom/enrichment.toml".to_string(),
        upstream_command: "hylla".to_string(),
        upstream_args: vec!["serve".to_string()],
        upstream_env_names: Vec::new(),
        updated_at: OffsetDateTime::UNIX_EPOCH,
        deny_set_ref: Some(stub_floor(base)),
        effort: None,
    }
}

/// `task_text` is a value NO declaration carries, so if the delivered text ever equals it the
/// resolution never ran.
fn unfilled_inputs() -> SpawnInputs {
    SpawnInputs {
        task_text: "UNFILLED-TASK-TEXT-SENTINEL".to_string(),
        agent_id: "agent-seeded-prompt".to_string(),
        pin_tools: Vec::new(),
        bind_gdd_identity: false,
        credentials: SpawnCredentials::None,
        extra_seed_files: Vec::new(),
    }
}

/// One open on-disk `settings.db` carrying the SEEDED rows plus the harness and route rows. The
/// prompt bodies are NOT written here: the seeding pass is what must supply them.
async fn seeded_database(base: &str, settings_path: &str) -> SettingsDb {
    let db = SettingsDb::open(settings_path)
        .await
        .expect("open settings.db");
    hylla_workflow::seed_shipped_defaults(&db)
        .await
        .expect("seed the shipped defaults");
    db.harness_upsert(&declared_profile(base))
        .await
        .expect("persist the declared harness row");
    db.routes_set(&declared_route(base))
        .await
        .expect("persist the declared route row");
    db
}

/// Drives the FULL production chain and returns the task text the child process would be exec'd
/// with — read off the real spawn request's argv, never off the value handed in.
async fn delivered_task_text(db: &SettingsDb, base: &str, slot: &str) -> String {
    let filled = with_task_text(db, &selected_key(), unfilled_inputs())
        .await
        .expect("the seeded template resolves");

    let mut inputs = HashMap::new();
    inputs.insert(AGENT_TYPE.to_string(), filled);
    let table = resolve_route_table(db, &policy_root(), &inputs)
        .await
        .expect("the persisted route resolves");
    let route = table
        .get(AGENT_TYPE)
        .expect("the declared route key is present");

    let run = RunDir::new(base, format!("seeded-prompt-{slot}"))
        .seed()
        .await
        .expect("seed run dir");
    let profile = to_harness_profile(
        &db.harness_get(PROFILE)
            .await
            .expect("read the harness row")
            .expect("the harness row persists"),
    )
    .expect("the declared row lowers");

    let prepared = adapter_for(HarnessKind::Omp)
        .prepare(&profile, &run, &route.task_text, &route.deny_tools)
        .expect("the declared profile prepares a spawn");

    prepared
        .request
        .argv
        .last()
        .expect("omp places the prompt as the final positional argument")
        .clone()
}

/// THE ORACLE. A seeded summarize body is delivered in full; replacing it replaces the delivered
/// task in full, with no stale body surviving beside it.
#[tokio::test]
async fn editing_a_seeded_summarize_body_replaces_the_delivered_task_in_full() {
    let dir = tempfile::tempdir().expect("temp dir");
    let base = dir.path().to_str().expect("temp path is utf8").to_owned();
    let db = seeded_database(&base, &format!("{base}/settings.db")).await;

    // PRECONDITION: seeding supplied the body, and the chain delivers exactly it. This is what
    // makes the post-edit assertion evidence about the EDIT rather than about the wiring.
    let seeded = db
        .prompt_get(&group(), SELECTED_NODE_TYPE, SELECTED_ACTION)
        .await
        .expect("seeding supplies the summarize body as a declared row")
        .template;
    assert!(!seeded.trim().is_empty(), "the seeded body is empty");
    assert_ne!(
        seeded, EXPECTED_EDIT,
        "the seeded body must differ from the edit, or the equality below cannot discriminate"
    );

    let before = delivered_task_text(&db, &base, "before").await;
    assert_eq!(
        before, seeded,
        "the delivered task must be the seeded body in full"
    );

    db.prompt_upsert(
        &group(),
        SELECTED_NODE_TYPE,
        SELECTED_ACTION,
        &persisted_edit(),
    )
    .await
    .expect("replace the seeded body");

    let after = delivered_task_text(&db, &base, "after").await;
    assert_eq!(
        after, EXPECTED_EDIT,
        "the delivered task must be the edited body in full, not merely contain it"
    );
    assert_ne!(
        after, seeded,
        "a stale body must not survive the replacement"
    );
}

/// RANGES over the shipped taxonomy: every `(semantic kind, action)` pair the declaration REQUIRES
/// a template for resolves to a seeded body through the same registry read a run renders from.
///
/// The population is derived from the declaration at run time, so a kind added there is covered
/// with no edit here — and a required key nobody seeds is a loud failure rather than a discovery
/// made at enrichment time.
#[tokio::test]
async fn every_required_taxonomy_key_resolves_to_a_seeded_body() {
    let dir = tempfile::tempdir().expect("temp dir");
    let base = dir.path().to_str().expect("temp path is utf8").to_owned();
    let db = seeded_database(&base, &format!("{base}/settings.db")).await;

    let mut cascade = hylla_config::Cascade::new();
    cascade.push(
        hylla_config::Layer::defaults(hylla_config::prompts::PROMPT_TAXONOMY_DEFAULTS_TOML)
            .expect("the shipped taxonomy parses"),
    );
    let declared = hylla_config::prompts::resolve_declared_node_types(&cascade)
        .expect("the shipped taxonomy resolves")
        .value;

    let mut checked = 0usize;
    for node_type in declared.values() {
        for required in &node_type.required {
            checked += 1;
            let body = db
                .prompt_get(&group(), &required.key, &required.action)
                .await
                .unwrap_or_else(|e| {
                    panic!(
                        "taxonomy requires {:?}/{:?} and seeding supplies no row: {e}",
                        required.key, required.action
                    )
                })
                .template;
            assert!(
                !body.trim().is_empty(),
                "{:?}/{:?} seeded an empty body",
                required.key,
                required.action
            );
        }
    }
    assert!(
        checked > 0,
        "the taxonomy required nothing — this ranged over an empty population"
    );
}
