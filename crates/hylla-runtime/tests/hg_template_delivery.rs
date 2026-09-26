//! HG-P2 ORACLE: the task text a spawned process receives IS the body persisted under the
//! declared `(group, node_type, action)` key, in full.
//!
//! The chain is driven end to end through PRODUCTION code — a real on-disk `settings.db`, the real
//! `generation_prompt` resolution, the real `resolve_route_table` lowering, and the real omp
//! adapter, which places the prompt as the final positional argv element. Nothing is re-implemented
//! here, so the equality is an OBSERVATION of what the child would be exec'd with rather than an
//! assertion about a value this test computed.
//!
//! WHY FULL EQUALITY AND NOT CONTAINMENT: a substring check over the delivered text passes while a
//! stale body is still present alongside the new one, which is exactly the defect the group-alone
//! resolution falsifier introduces. The expectation is spelled out as its own literal, sharing no
//! expression with the body that is persisted.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde_json::json;
use time::OffsetDateTime;

use hylla_harness::{HarnessKind, RunDir, SpawnCredentials, adapter_for};
use hylla_runtime::generation_prompt::{
    GenerationPromptError, GenerationPromptKey, with_task_text,
};
use hylla_runtime::routes::{SpawnInputs, resolve_route_table, to_harness_profile};
use hylla_settings::{
    AgentRouteRow, ApiAuthMode, HarnessProfile as DeclaredProfile,
    OutputMode as DeclaredOutputMode, ProfileName, SettingsDb,
};

/// The declared route key, the definition's agent kind, and the settings profile key.
const AGENT_TYPE: &str = "hg-p2-generation";
const PROFILE: &str = "hg-p2-generation";
/// The declared prompt group. A user name, not a reserved one.
const GROUP: &str = "hg-p2-group";

/// The SELECTED key — the one whose body is replaced from A with B.
const SELECTED_NODE_TYPE: &str = "zz.selected.node";
const SELECTED_ACTION: &str = "generate";

/// A SECOND body in the SAME group under a key that sorts FIRST. It exists so that resolving by
/// group name alone still finds body A after the selected key has been replaced with B — without
/// it, the group-alone falsifier would fail on an absent row (a setup death) instead of on the
/// delivered-text assertion.
const DECOY_NODE_TYPE: &str = "aa.decoy.node";
const DECOY_ACTION: &str = "generate";

/// Body A, as PERSISTED. Assembled from parts so the persisted value and the expectation below
/// share no expression.
fn persisted_a() -> String {
    let opening = "Summarize the declared node.";
    let rule = "Return findings and UNKNOWNS.";
    format!("{opening}\n{rule}\n")
}

/// Body B, as PERSISTED — the replacement whose full delivery is the oracle.
fn persisted_b() -> String {
    let opening = "Draft the release note for this change.";
    let rule = "Cite only what the diff shows; never infer intent.";
    let closing = "Stop at one paragraph.";
    format!("{opening}\n{rule}\n{closing}\n")
}

/// The INDEPENDENTLY CONSTRUCTED expectation of B: written out in full as its own literal, not
/// derived from [`persisted_b`] and not read back out of the database.
const EXPECTED_B: &str = "Draft the release note for this change.\n\
                          Cite only what the diff shows; never infer intent.\n\
                          Stop at one paragraph.\n";

/// The same for A, used only as a NEGATIVE control — the delivered text must not be A, and A must
/// differ from B, so the equality below cannot pass for both.
const EXPECTED_A: &str = "Summarize the declared node.\n\
                          Return findings and UNKNOWNS.\n";

fn group() -> ProfileName {
    ProfileName::parse(GROUP).expect("declared group name is well formed")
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

/// The persisted harness declaration. `omp` because its adapter places the prompt as the FINAL
/// POSITIONAL ARGUMENT, which makes the delivered text directly observable on the spawn request.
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
        model: "hg-p2-model".to_string(),
        base_policy_ref: "packaging/lagom/enrichment.toml".to_string(),
        upstream_command: "hylla".to_string(),
        upstream_args: vec!["serve".to_string()],
        upstream_env_names: Vec::new(),
        updated_at: OffsetDateTime::UNIX_EPOCH,
        deny_set_ref: Some(stub_floor(base)),
        effort: None,
    }
}

/// The caller-owned spawn-scoped half. `task_text` is a value NO declaration carries, so if the
/// delivered text ever equals it the resolution never ran.
fn unfilled_inputs() -> SpawnInputs {
    SpawnInputs {
        task_text: "UNFILLED-TASK-TEXT-SENTINEL".to_string(),
        agent_id: "agent-hg-p2".to_string(),
        pin_tools: Vec::new(),
        bind_gdd_identity: false,
        credentials: SpawnCredentials::None,
        extra_seed_files: Vec::new(),
    }
}

/// One open on-disk `settings.db` carrying the group, both template rows, the harness row and the
/// route row.
async fn declared_database(base: &str, settings_path: &str) -> SettingsDb {
    let db = SettingsDb::open(settings_path)
        .await
        .expect("open settings.db");
    db.group_create(&group())
        .await
        .expect("register the declared group");
    db.prompt_upsert(&group(), DECOY_NODE_TYPE, DECOY_ACTION, &persisted_a())
        .await
        .expect("persist the decoy body");
    db.prompt_upsert(
        &group(),
        SELECTED_NODE_TYPE,
        SELECTED_ACTION,
        &persisted_a(),
    )
    .await
    .expect("persist the selected body as A");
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
        .expect("the declared template resolves");

    let mut inputs = HashMap::new();
    inputs.insert(AGENT_TYPE.to_string(), filled);
    let table = resolve_route_table(db, &policy_root(), &inputs)
        .await
        .expect("the persisted route resolves");
    let route = table
        .get(AGENT_TYPE)
        .expect("the declared route key is present");

    let run = RunDir::new(base, format!("hg-p2-{slot}"))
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

/// THE ORACLE. After the SELECTED key's body is replaced from A with B, the task text the spawned
/// process receives equals an independently constructed expectation of B IN FULL.
#[tokio::test]
async fn replacing_the_selected_body_replaces_the_delivered_task_in_full() {
    assert_ne!(
        EXPECTED_A, EXPECTED_B,
        "the two expectations must differ, or the equality below cannot discriminate"
    );

    let dir = tempfile::tempdir().expect("temp dir");
    let base = dir.path().to_str().expect("temp path is utf8").to_owned();
    let settings_path = format!("{base}/settings.db");
    let db = declared_database(&base, &settings_path).await;

    // PRECONDITION: before the replacement the chain delivers A in full. This is what makes the
    // post-replacement assertion evidence about the REPLACEMENT rather than about the wiring.
    let before = delivered_task_text(&db, &base, "before").await;
    assert_eq!(
        before, EXPECTED_A,
        "the delivered task must be the persisted body A in full"
    );

    db.prompt_upsert(
        &group(),
        SELECTED_NODE_TYPE,
        SELECTED_ACTION,
        &persisted_b(),
    )
    .await
    .expect("replace the selected body with B");

    let after = delivered_task_text(&db, &base, "after").await;
    assert_eq!(
        after, EXPECTED_B,
        "the delivered task must be the replaced body B in full, not merely contain it"
    );
    assert_ne!(
        after, EXPECTED_A,
        "a stale body must not survive the replacement"
    );
}

/// An undeclared GROUP is its own refusal — never collapsed into a missing-template report, and
/// never silently borrowing another group's body.
#[tokio::test]
async fn an_undeclared_group_is_a_distinct_typed_refusal() {
    let dir = tempfile::tempdir().expect("temp dir");
    let base = dir.path().to_str().expect("temp path is utf8").to_owned();
    let db = declared_database(&base, &format!("{base}/settings.db")).await;

    let absent = ProfileName::parse("hg-p2-never-created").expect("well formed");
    let err = with_task_text(
        &db,
        &GenerationPromptKey {
            group: absent.clone(),
            node_type: SELECTED_NODE_TYPE.to_string(),
            action: SELECTED_ACTION.to_string(),
        },
        unfilled_inputs(),
    )
    .await
    .expect_err("an undeclared group must refuse");

    match err {
        GenerationPromptError::MissingGroup { group } => assert_eq!(group, absent),
        other => panic!("expected MissingGroup, got {other:?}"),
    }
}

/// A declared group with no body under the key refuses by TEMPLATE — a different variant from the
/// group absence above, so an operator is told which declaration to write.
#[tokio::test]
async fn a_declared_group_missing_the_key_refuses_by_template() {
    let dir = tempfile::tempdir().expect("temp dir");
    let base = dir.path().to_str().expect("temp path is utf8").to_owned();
    let db = declared_database(&base, &format!("{base}/settings.db")).await;

    let err = with_task_text(
        &db,
        &GenerationPromptKey {
            group: group(),
            node_type: SELECTED_NODE_TYPE.to_string(),
            action: "an-action-nobody-declared".to_string(),
        },
        unfilled_inputs(),
    )
    .await
    .expect_err("an undeclared action must refuse");

    match err {
        GenerationPromptError::MissingTemplate {
            group: g,
            node_type,
            action,
        } => {
            assert_eq!(g, group());
            assert_eq!(node_type, SELECTED_NODE_TYPE);
            assert_eq!(action, "an-action-nobody-declared");
        }
        other => panic!("expected MissingTemplate, got {other:?}"),
    }
}
