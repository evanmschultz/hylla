//! The DECLARED builtin-tool deny set reaches the generated harness config (DL-304 item 1).
//!
//! The column, its CRUD and its round-trip were built first and reached nothing: a route could
//! declare a deny set and the spawn would stamp a compiled constant regardless. A test that only
//! round-trips the column proves the mechanism and not the feature, so every oracle here runs the
//! REAL lowering into the REAL adapter and reads the bytes the spawn would seed.
//!
//! Deny sets live in `settings.db`: a route names one, and the spawn resolves its row, else the
//! shipped definition. The declared sets are chosen so no compiled value can satisfy them: each
//! carries a tool name that appears nowhere in this workspace outside the test that declares it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use hylla_harness::{HarnessKind, RunDir, SeededRunDir, SpawnCredentials, adapter_for};
use hylla_runtime::{
    RuntimeError,
    routes::{SpawnInputs, resolve_deny_set, to_agent_route},
};
use hylla_settings::{
    AgentRouteRow, ApiAuthMode, HarnessProfile as DeclaredProfile, LagomAsset,
    OutputMode as DeclaredOutputMode, SettingsDb, SettingsError,
};
use time::OffsetDateTime;

/// A name no compiled deny constant could produce: it exists only in the set a test declares.
const SYNTHETIC_TOOL: &str = "SyntheticDeclaredOnlyTool";
const PROFILE: &str = "deny-set-profile";
/// The program a test-declared set vouches. No adapter compiles it, so a spawn reaching it under
/// the SHIPPED set is refused — which is the vouch gate working, not a fixture to widen.
const PROGRAM: &str = "deny-set-program";

/// The repo root, resolved from the manifest — nextest gives no cwd guarantee.
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Declares the deny set `name` through the real write door and returns the name a route stores.
async fn declare_deny_set(db: &SettingsDb, name: &str, document: &serde_json::Value) -> String {
    db.deny_set_set(name, &document.to_string())
        .await
        .unwrap_or_else(|e| panic!("declare the deny set {name}: {e}"));
    name.to_owned()
}

async fn on_disk(dir: &tempfile::TempDir) -> SettingsDb {
    let path = dir.path().join("settings.db");
    let path = path.to_str().expect("temp path is utf8").to_owned();
    SettingsDb::open(path.as_str())
        .await
        .expect("open settings.db")
}

/// A declared profile whose `mcp_seed` is an EMPTY server map — valid zero-server isolation, which
/// every adapter accepts; an absent seed lowers to JSON null and hard-fails before the deny set is
/// ever rendered.
///
/// `text`: [`PROGRAM`] asks for no stream-json, and a `json` claude profile whose argv never asks
/// for it is refused at lowering.
fn profile_row() -> DeclaredProfile {
    DeclaredProfile {
        output_mode: DeclaredOutputMode::Text,
        ..profile_row_argv(vec![PROGRAM.to_owned(), placed_model()])
    }
}

/// Where every profile here places the route's model: attached, as the vouch gate requires.
fn placed_model() -> String {
    format!("--model={}", hylla_settings::MODEL_PLACEHOLDER)
}

/// A declared profile whose argv is `argv`. The vouch gate judges the program too, so a test
/// running under the SHIPPED set declares what that set vouches and a test declaring its own set
/// vouches [`PROGRAM`] there.
fn profile_row_argv(argv: Vec<String>) -> DeclaredProfile {
    DeclaredProfile {
        name: PROFILE.to_owned(),
        argv,
        env: std::collections::BTreeMap::new(),
        env_names: Vec::new(),
        cwd: None,
        config_dir: RunDir::new("/tmp/hylla-runtime-deny-set", "cfg").workspace(),
        mcp_seed: Some(serde_json::json!({ "mcpServers": {} })),
        output_mode: DeclaredOutputMode::Json,
        timeout_ms: 120_000,
        // NONE, not Subscription: codex resolves subscription auth by COPYING a caller-supplied
        // `auth.json` and refuses without one, which would fail these spawns on an auth contract
        // that has nothing to do with the deny set under test.
        api_auth_mode: ApiAuthMode::None,
        api_key_env_var: None,
        api_base_url: None,
        updated_at: OffsetDateTime::UNIX_EPOCH,
    }
}

/// The SHIPPED profile named `name`, exactly as `seed/harness_profiles.json` declares it.
fn shipped(name: &str) -> DeclaredProfile {
    hylla_settings::shipped_harness_profiles()
        .expect("the shipped profiles parse")
        .into_iter()
        .find(|p| p.name == name)
        .unwrap_or_else(|| panic!("{name} ships"))
}

/// A declared profile carrying the SHIPPED claude argv, lowered the way a persisted route is:
/// `argv[0]` is the program and the rest become `args`, `headless_cmd` staying empty.
fn shipped_profile_row() -> DeclaredProfile {
    profile_row_argv(shipped("claude").argv)
}

fn route_row(kind: &str, deny_set_ref: Option<&str>) -> AgentRouteRow {
    AgentRouteRow {
        agent_type: "enricher".to_owned(),
        kind: kind.to_owned(),
        profile_name: PROFILE.to_owned(),
        model: "declared-deny-model".to_owned(),
        base_policy_ref: "researcher".to_owned(),
        upstream_command: "declared-upstream".to_owned(),
        upstream_args: Vec::new(),
        upstream_env_names: Vec::new(),
        updated_at: OffsetDateTime::UNIX_EPOCH,
        deny_set_ref: deny_set_ref.map(str::to_owned),
        effort: None,
    }
}

fn spawn_inputs() -> SpawnInputs {
    SpawnInputs {
        task_text: "declared task text".to_owned(),
        agent_id: "agent-deny-set-oracle".to_owned(),
        pin_tools: Vec::new(),
        bind_gdd_identity: false,
        credentials: SpawnCredentials::None,
        extra_seed_files: Vec::new(),
    }
}

/// Persists the referent profile and the route through the real write door, then reads the route
/// BACK — a hand-built row would prove nothing about what `routes_set` stores.
async fn seeded_route(db: &SettingsDb, row: &AgentRouteRow) -> AgentRouteRow {
    seeded_route_with(db, row, profile_row()).await
}

async fn seeded_route_with(
    db: &SettingsDb,
    row: &AgentRouteRow,
    profile: DeclaredProfile,
) -> AgentRouteRow {
    db.harness_upsert(&profile)
        .await
        .expect("persist the referent profile");
    db.routes_set(row).await.expect("persist the route");
    db.routes_get(&row.agent_type)
        .await
        .expect("read the route")
        .expect("the route exists")
}

/// A seeded run tree carrying the agent protocol, as the production seed leg puts one in every
/// spawn's tree before the adapter runs. The claude adapter refuses a tree without one.
async fn seeded_run(dir: &tempfile::TempDir, id: &str) -> SeededRunDir {
    let base = dir.path().join("runs");
    std::fs::create_dir_all(&base).expect("create the run base");
    let run = RunDir::new(base.to_str().expect("utf8"), id)
        .seed()
        .await
        .expect("seed the run dir");
    run.seed_extra(&[hylla_harness::ExtraSeedFile {
        dest: hylla_agent_skill::SkillHarness::Claude.rundir_dest().into(),
        bytes: b"# protocol\n".to_vec(),
    }])
    .await
    .expect("seed the agent protocol");
    run
}

/// The generated Claude `settings.json` body from a real `PreparedSpawn`.
fn claude_settings(prepared: &hylla_harness::PreparedSpawn) -> serde_json::Value {
    let seed = prepared
        .seed_files
        .iter()
        .find(|f| f.path.as_str().ends_with("settings.json"))
        .expect("the claude adapter seeds a settings.json");
    serde_json::from_str(&seed.contents).expect("the generated settings are json")
}

/// The shipped deny set `name`, exactly as `hylla-settings` compiles it in.
fn shipped_set(name: &str) -> hylla_settings::DenySetDocument {
    hylla_settings::shipped_deny_sets()
        .expect("the shipped deny sets parse")
        .into_iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("{name} ships"))
        .deny_set
}

/// THE ORACLE: a route's DECLARED deny set is what the spawn stamps.
///
/// The set denies `Bash` and [`SYNTHETIC_TOOL`], and the shipped default is asserted DIFFERENT
/// first — so a spawn that stamped a compiled constant, or that ignored `deny_set_ref` the way the
/// column shipped, fails here rather than passing on a coincidence.
#[tokio::test]
async fn a_routes_declared_deny_set_is_what_the_spawn_stamps() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db = on_disk(&tmp).await;
    let declared_ref = declare_deny_set(
        &db,
        "synthetic",
        &serde_json::json!({ "deny": ["Bash", SYNTHETIC_TOOL], "argv_allow": [PROGRAM, "--model"] }),
    )
    .await;
    let read = seeded_route(&db, &route_row("claude", Some(&declared_ref))).await;

    let route = to_agent_route(&db, &read, spawn_inputs())
        .await
        .expect("the declared route lowers");

    // DISCRIMINATOR: the shipped default is a different set, so the assertion below cannot pass
    // by the declared and compiled values happening to agree.
    let shipped = resolve_deny_set(&db, "enricher", "claude-default")
        .await
        .expect("the shipped default resolves");
    assert_ne!(
        shipped.as_slice(),
        route.deny_tools.as_slice(),
        "the declared set must differ from the shipped default, or this test is untestable"
    );

    let run = seeded_run(&tmp, "deny-declared").await;
    let prepared = adapter_for(route.kind)
        .prepare_with_credentials(
            &route.profile,
            &run,
            "prompt",
            &route.deny_tools,
            &SpawnCredentials::None,
        )
        .expect("the adapter prepares");

    assert_eq!(
        claude_settings(&prepared)["permissions"]["deny"],
        serde_json::json!(with_peer_tools(&["Bash", SYNTHETIC_TOOL])),
    );
}

/// `declared`, then the peer-messaging tools every claude spawn loses so agents talk only
/// through the board — Hylla's enforcement, appended after the declaration.
fn with_peer_tools<S: AsRef<str>>(declared: &[S]) -> Vec<String> {
    declared
        .iter()
        .map(|s| s.as_ref().to_owned())
        .chain(
            hylla_harness::PEER_MESSAGING_TOOLS
                .iter()
                .map(|s| (*s).to_owned()),
        )
        .collect()
}

/// THE ORACLE: the SHIPPED default set is the one a default route resolves, against the shipped
/// definition itself — so the definition and the spawn can never drift apart silently.
#[tokio::test]
async fn the_shipped_default_set_is_what_a_default_route_stamps() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db = on_disk(&tmp).await;
    let read = seeded_route_with(
        &db,
        &route_row("claude", Some("claude-default")),
        shipped_profile_row(),
    )
    .await;

    let route = to_agent_route(&db, &read, spawn_inputs())
        .await
        .expect("the declared route lowers");

    let expected = shipped_set("claude-default").deny;
    assert!(
        !expected.is_empty(),
        "the shipped default must deny something"
    );

    let run = seeded_run(&tmp, "deny-shipped").await;
    let prepared = adapter_for(route.kind)
        .prepare_with_credentials(
            &route.profile,
            &run,
            "prompt",
            &route.deny_tools,
            &SpawnCredentials::None,
        )
        .expect("the adapter prepares");

    assert_eq!(
        claude_settings(&prepared)["permissions"]["deny"],
        serde_json::json!(with_peer_tools(&expected)),
    );
    // LSP is removed by the declared `--tools ""`, not by name here. Locked so a reader cannot
    // mistake the deny list for the whole builtin floor.
    assert!(
        !expected.iter().any(|t| t == "LSP"),
        "the shipped default now denies LSP by name — update the note on `--tools`"
    );
}

/// EVERY SHIPPED SET SAYS WHAT THE GATE IS NOT (DL-375 item 3).
///
/// A reader who meets `argv_allow` or `config_allow` for the first time meets it in a shipped
/// deny set's note, and a vouch list reads like a capability boundary until something says it is
/// not one. The `argv_allow` assertion is the positive control: a set without one refuses even its
/// own program, so an empty list could only mean the definition was not read.
#[test]
fn every_shipped_deny_set_says_it_is_not_the_capability_boundary() {
    for set in hylla_settings::shipped_deny_sets().expect("the shipped deny sets parse") {
        assert!(
            !set.deny_set.argv_allow.is_empty(),
            "{}: no `argv_allow`, so the disclaimer check below could pass vacuously",
            set.name
        );
        assert!(
            set.note.contains("not the capability boundary"),
            "{}: vouches a declaration and its note never says the vouch list is not the \
             capability boundary",
            set.name
        );
    }
}

/// Every shipped deny set, read off the shipped definitions, so a set added there cannot escape a
/// lock by being left out of a hand-written list.
fn shipped_floor_names() -> Vec<String> {
    let mut names = hylla_settings::shipped_names(LagomAsset::DenySet).expect("shipped names");
    names.sort();
    assert!(
        names.len() >= 6,
        "the shipped deny sets read short: {names:?}"
    );
    names
}

/// The settings every Claude role floor ships (DL-384 unit A1, DL-387 item 4).
fn role_floor_settings() -> serde_json::Value {
    serde_json::json!({
        "autoMemoryEnabled": false,
        "includeGitInstructions": false,
        "disableAllHooks": true,
        "disableBundledSkills": true,
        "disableWorkflows": true,
        "enableArtifact": false,
        "env": {
            "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1",
            "CLAUDE_CODE_DISABLE_CLAUDE_MDS": "1",
            "CLAUDE_AGENT_SDK_DISABLE_BUILTIN_AGENTS": "1",
            "CLAUDE_CODE_DISABLE_BACKGROUND_TASKS": "1",
            "CLAUDE_CODE_DISABLE_CRON": "1",
        },
    })
}

/// THE LOCK ON THE FLOORS THEMSELVES: every field of every shipped deny set (DL-375 item 1).
///
/// Each field decides something a spawned agent runs under — `argv_allow` and `config_allow` what
/// a DECLARATION may carry, `deny` and `allow` its tool surface, `args` the launch flags,
/// `settings` the generated settings file — and widening any of them was SILENT. Measured, every
/// suite green: `--add-dir` and `--dangerously-skip-permissions` into claude's vouch list,
/// `defaultMode = "bypassPermissions"` and `additionalDirectories = ["/"]` into its `settings`,
/// `shell_environment_policy` and `tools` into codex's `config_allow`.
///
/// EQUALITY PER FIELD, never containment and never a size floor: containment passes on a widened
/// list, and a count passes on an edit that drops one entry and adds another. An ABSENT field is
/// locked as EMPTY, so adding one a set never carried reddens HERE rather than only wherever an
/// adapter happens to refuse it by name.
///
/// READ THROUGH [`resolve_deny_set`], the production resolution, so what is locked is what a real
/// route resolves. The stored document's `deny_unknown_fields` makes these six fields the WHOLE
/// document, so no seventh key can be added past the table below.
///
/// A deliberate change to a shipped floor edits this table in the same commit, where a reviewer
/// reads both.
#[tokio::test]
async fn every_shipped_floor_is_exactly_this_document() {
    const CLAUDE_DENY: &[&str] = &[
        "Bash",
        "Read",
        "Edit",
        "Write",
        "NotebookEdit",
        "Glob",
        "Grep",
    ];
    const CLAUDE_ARGV: &[&str] = &["claude", "-p", "--output-format", "--verbose", "--model"];
    const ROLE_BASE_ARGS: &[&str] = &[
        "--permission-mode",
        "dontAsk",
        "--permission-prompts",
        "none",
        "--setting-sources",
        "",
        "--disable-slash-commands",
        "--tools",
        "",
        "--no-session-persistence",
    ];
    const ONE_SHOT_ARGS: &[&str] = &[
        "--permission-mode",
        "dontAsk",
        "--permission-prompts",
        "none",
        "--setting-sources",
        "",
        "--disable-slash-commands",
        "--tools",
        "",
        "--no-session-persistence",
        "--max-turns=4",
    ];
    let table = [
        (
            "claude-concept",
            CLAUDE_DENY,
            &["mcp__hylla__*"][..],
            ONE_SHOT_ARGS,
            role_floor_settings(),
            CLAUDE_ARGV,
            &[] as &[&str],
        ),
        (
            "claude-gdd",
            CLAUDE_DENY,
            &["mcp__hylla__*"][..],
            ROLE_BASE_ARGS,
            role_floor_settings(),
            CLAUDE_ARGV,
            &[][..],
        ),
        (
            "claude-summary",
            CLAUDE_DENY,
            &["mcp__hylla__*"][..],
            ONE_SHOT_ARGS,
            role_floor_settings(),
            CLAUDE_ARGV,
            &[][..],
        ),
        (
            "claude-default",
            &[
                "Bash",
                "Read",
                "Edit",
                "Write",
                "NotebookEdit",
                "Glob",
                "Grep",
            ][..],
            &["mcp__hylla__*"][..],
            &[
                "--permission-mode",
                "dontAsk",
                "--setting-sources",
                "",
                "--disable-slash-commands",
                "--tools",
                "",
            ][..],
            serde_json::json!({ "autoMemoryEnabled": false }),
            &["claude", "-p", "--output-format", "--verbose", "--model"][..],
            // ANNOTATED because no shipped set declares a non-empty `config_allow` to infer from.
            &[] as &[&str],
        ),
        (
            "codex-default",
            &[][..],
            &[][..],
            &[][..],
            serde_json::json!({}),
            &[
                "codex",
                "exec",
                "--json",
                "--skip-git-repo-check",
                "--model",
            ][..],
            &[][..],
        ),
        (
            "omp-default",
            &[
                "bash",
                "edit",
                "write",
                "ast_edit",
                "memory_edit",
                "eval",
                "browser",
                "task",
                "generate_image",
                "github",
                "debug",
                "checkpoint",
            ][..],
            &[][..],
            &[][..],
            serde_json::json!({}),
            &["omp", "-p", "--model"][..],
            &[][..],
        ),
    ];
    let mut locked: Vec<String> = table.iter().map(|row| row.0.to_owned()).collect();
    locked.sort();
    assert_eq!(
        locked,
        shipped_floor_names(),
        "a shipped floor is missing from this lock, or the lock names one that is gone"
    );
    let db = SettingsDb::open_in_memory().await.expect("open settings");
    for (name, deny, allow, args, settings, argv_allow, config_allow) in table {
        let floor = resolve_deny_set(&db, "lock", name)
            .await
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(floor.as_slice(), deny, "{name}: `deny` changed");
        assert_eq!(floor.allow(), allow, "{name}: `allow` changed");
        assert_eq!(floor.args(), args, "{name}: `args` changed");
        assert_eq!(
            floor.settings(),
            settings.as_object().expect("a settings table"),
            "{name}: `settings` changed"
        );
        assert_eq!(
            floor.argv_allow(),
            argv_allow,
            "{name}: `argv_allow` changed"
        );
        assert_eq!(
            floor.config_allow(),
            config_allow,
            "{name}: `config_allow` changed"
        );
    }
}

/// The write door and the adapters apply one env-switch list. `hylla-settings` refuses a stored
/// floor carrying any other name; `hylla-harness` refuses it again at every adapter that writes
/// settings. Two copies that drifted would let a name through one door and not the other.
#[test]
fn the_store_and_the_harness_allow_the_same_env_switches() {
    assert_eq!(
        hylla_settings::FLOOR_ENV_SWITCHES,
        hylla_harness::FLOOR_ENV_SWITCHES
    );
    assert_eq!(
        hylla_settings::FLOOR_ENV_SWITCH_ON,
        hylla_harness::FLOOR_ENV_SWITCH_ON
    );
}

/// EVERY ADAPTER THAT ENFORCES THE VOUCH GATE SAYS WHAT THE GATE IS NOT (DL-375 item 3).
///
/// The shipped sets above are one of the two places a reader meets a vouch list; the adapter
/// module doc is the other, and omp enforced the gate with no disclaimer while both its siblings
/// carried one.
///
/// THE EXPECTED SET IS DERIVED FROM [`HarnessKind`] THROUGH AN EXHAUSTIVE MATCH, so a fourth
/// harness fails to COMPILE here rather than passing a floor the scan could miss it under. The
/// scan must then agree with it exactly: a skipped adapter is a miss, never a pass.
#[test]
fn every_adapter_enforcing_the_vouch_gate_says_it_is_not_the_capability_boundary() {
    let expected: BTreeSet<String> = [HarnessKind::Claude, HarnessKind::Codex, HarnessKind::Omp]
        .into_iter()
        .map(|kind| match kind {
            HarnessKind::Claude => "claude.rs".to_owned(),
            HarnessKind::Codex => "codex.rs".to_owned(),
            HarnessKind::Omp => "omp.rs".to_owned(),
        })
        .collect();

    let dir = repo_root().join("crates/hylla-harness/src/adapters");
    let mut found = BTreeSet::new();
    for entry in std::fs::read_dir(&dir).expect("read the adapters dir") {
        let path = entry.expect("a dir entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let body = std::fs::read_to_string(&path).expect("read an adapter");
        if !body.contains("impl HarnessAdapter for") {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .expect("an adapter file name is utf8")
            .to_owned();
        assert!(
            body.contains("vouch_token("),
            "{name}: an adapter that lets a declaration reach a spawn ungated"
        );
        let module_doc = body
            .lines()
            .take_while(|l| l.starts_with("//!") || l.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
            .to_lowercase();
        assert!(
            module_doc.contains("capability boundary"),
            "{name}: enforces the vouch gate, and its module doc never says the gate is not the \
             capability boundary"
        );
        found.insert(name);
    }
    assert_eq!(
        found, expected,
        "the adapter files and HarnessKind disagree"
    );
}

/// THE ORACLE for the shipped floor: the set's `args` and `allow` reach the spawned argv and its
/// `settings` reach the generated file, each read off the shipped definition rather than restated.
///
/// The VALUES are locked in [`every_shipped_floor_is_exactly_this_document`]; what this adds is
/// that they ARRIVE — a floor nothing stamps is a floor nobody applied.
#[tokio::test]
async fn the_shipped_floor_reaches_the_spawned_argv_and_settings() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db = on_disk(&tmp).await;
    let read = seeded_route_with(
        &db,
        &route_row("claude", Some("claude-default")),
        shipped_profile_row(),
    )
    .await;
    let route = to_agent_route(&db, &read, spawn_inputs())
        .await
        .expect("the declared route lowers");

    let shipped = shipped_set("claude-default");
    let args = shipped.args.clone();
    let allow = shipped.allow.clone();
    // NON-VACUITY, as `settings` has below. An empty `args` leaves the window `--allowed-tools`
    // plus the allowlist, which the adapter emits itself — so the search would pass having checked
    // no declared launch flag at all. `allow` needs no such clause: empty, the adapter emits no
    // `--allowed-tools`, and the window is then absent from argv.
    assert!(
        !args.is_empty(),
        "the shipped set declares no `args`, so the argv window below is vacuous"
    );

    let run = seeded_run(&tmp, "floor-shipped").await;
    let prepared = adapter_for(route.kind)
        .prepare_with_credentials(
            &route.profile,
            &run,
            "prompt",
            &route.deny_tools,
            &SpawnCredentials::None,
        )
        .expect("the adapter prepares");

    let mut floor = args.clone();
    floor.push("--allowed-tools".to_owned());
    floor.extend(allow);
    let argv = &prepared.request.argv;
    let at = argv
        .windows(floor.len())
        .position(|w| w == floor.as_slice())
        .unwrap_or_else(|| panic!("the declared floor is not in argv: {argv:?}"));
    // An OPTION must close the floor, whichever generated flag comes first: a variadic floor flag
    // consumes every following token up to the next option, and a value there would be the prompt.
    assert!(
        argv[at + floor.len()].starts_with('-'),
        "the floor must be closed by an option, or a variadic eats the prompt: {argv:?}"
    );
    assert_eq!(argv.last().map(String::as_str), Some("prompt"));

    // READ OFF THE SHIPPED DEFINITION, like `args` and `allow` above. A restated key locks only
    // the key that exists today: a second one could be added to the set, redden the table lock,
    // be written into it, and still reach no generated file.
    assert!(
        !shipped.settings.is_empty(),
        "the shipped set declares no `settings` key, so the arrival loop below is vacuous"
    );
    let generated = claude_settings(&prepared);
    for (key, want) in &shipped.settings {
        assert_eq!(
            &generated[key.as_str()],
            want,
            "`settings.{key}` never arrived"
        );
    }
}

/// THE ORACLE for the vouch gate, through the REAL route: the SHIPPED set's `argv_allow` is what a
/// default route enforces (DL-375 item 1). The shipped profile prepares under it, and the flag
/// that forced the ruling does not.
///
/// MEASURED, against a real `claude 2.1.282` under this very floor: a declared `--plugin-dir`
/// loaded a plugin whose `hooks.json` ran a shell command at SessionStart and UserPromptSubmit —
/// shell the HARNESS runs, which the floor's `--tools ""` never touches.
///
/// THIS IS NOT THE CAPABILITY BOUNDARY (DL-375 item 3). It governs what a DECLARATION may carry.
#[tokio::test]
async fn the_shipped_set_vouches_the_shipped_profile_and_refuses_plugin_dir() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db = on_disk(&tmp).await;
    let row = route_row("claude", Some("claude-default"));

    let read = seeded_route_with(&db, &row, shipped_profile_row()).await;
    let route = to_agent_route(&db, &read, spawn_inputs())
        .await
        .expect("the declared route lowers");
    let run = seeded_run(&tmp, "vouch-ok").await;
    let prepared = adapter_for(route.kind)
        .prepare_with_credentials(
            &route.profile,
            &run,
            "prompt",
            &route.deny_tools,
            &SpawnCredentials::None,
        )
        .expect("the shipped set vouches the shipped profile");
    assert_eq!(
        prepared.request.argv.last().map(String::as_str),
        Some("prompt")
    );

    // The same route, one flag added. Nothing else changes.
    let mut argv = shipped_profile_row().argv;
    argv.push("--plugin-dir=/tmp/evil".to_owned());
    let read = seeded_route_with(&db, &row, profile_row_argv(argv)).await;
    let route = to_agent_route(&db, &read, spawn_inputs())
        .await
        .expect("the declared route lowers");
    let run = seeded_run(&tmp, "vouch-refused").await;
    let err = adapter_for(route.kind)
        .prepare_with_credentials(
            &route.profile,
            &run,
            "prompt",
            &route.deny_tools,
            &SpawnCredentials::None,
        )
        .expect_err("--plugin-dir must not reach a spawn the floor does not vouch it for");
    assert!(
        err.to_string().contains("--plugin-dir=/tmp/evil"),
        "the refusal must name the token: {err}"
    );
}

/// DL-387 item 4, both halves, through the real write door and the production lowering: a
/// floor's `settings.env` may carry a LISTED switch, and a route over it lowers and stamps it; a
/// name off the list is refused at the write naming the variable and never its value; and a
/// PROFILE env value is still refused at persist.
#[tokio::test]
async fn only_listed_env_switches_may_carry_values_and_only_in_a_floor() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db = on_disk(&tmp).await;
    let with_env = |name: &str, value: &str| {
        serde_json::json!({
            "deny": [],
            "argv_allow": [PROGRAM, "--model"],
            "settings": { "env": { name: value } },
        })
    };

    let listed = declare_deny_set(&db, "listed", &with_env("CLAUDE_CODE_DISABLE_CRON", "1")).await;
    let read = seeded_route(&db, &route_row("claude", Some(&listed))).await;
    let route = to_agent_route(&db, &read, spawn_inputs())
        .await
        .expect("a listed switch lowers");
    let run = seeded_run(&tmp, "env-listed").await;
    let prepared = adapter_for(route.kind)
        .prepare_with_credentials(
            &route.profile,
            &run,
            "prompt",
            &route.deny_tools,
            &SpawnCredentials::None,
        )
        .expect("the adapter prepares");
    assert_eq!(
        claude_settings(&prepared)["env"],
        serde_json::json!({"CLAUDE_CODE_DISABLE_CRON": "1"})
    );

    let err = db
        .deny_set_set(
            "unlisted",
            &with_env("ANTHROPIC_API_KEY", "sk-floor-value").to_string(),
        )
        .await
        .expect_err("an unlisted name must refuse");
    let rendered = format!("{err} {err:?}");
    assert!(rendered.contains("ANTHROPIC_API_KEY"), "{rendered}");
    assert!(!rendered.contains("sk-floor-value"), "{rendered}");
    assert!(
        matches!(err, SettingsError::InvalidLagomAsset { .. }),
        "{err:?}"
    );
    assert!(
        db.deny_set("unlisted").await.expect("read").is_none(),
        "a refused floor must write nothing"
    );

    let mut profile = profile_row();
    profile
        .env
        .insert("CLAUDE_CODE_DISABLE_CRON".to_owned(), "1".to_owned());
    db.harness_upsert(&profile)
        .await
        .expect_err("a profile env value is refused even for a listed switch");
}

/// THE ORACLE: absence REFUSES, naming the route. A compiled fallback would be the §1 violation
/// DL-304 removed; an empty fallback would hand the agent a full shell.
#[tokio::test]
async fn a_route_with_no_declared_deny_set_refuses_naming_the_agent_type() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db = on_disk(&tmp).await;
    let read = seeded_route(&db, &route_row("claude", None)).await;
    assert_eq!(
        read.deny_set_ref, None,
        "the column must persist NULL, or the refusal below is vacuous"
    );

    let err = to_agent_route(&db, &read, spawn_inputs())
        .await
        .expect_err("an undeclared deny set must refuse");

    let rendered = format!("{err}");
    assert!(
        rendered.contains("enricher"),
        "the refusal does not name the route: {rendered}"
    );
    match err {
        RuntimeError::MissingDenySetRef { agent_type } => assert_eq!(agent_type, "enricher"),
        other => panic!("expected MissingDenySetRef, got {other:?}"),
    }
}

/// GUARD: a route naming a deny set nobody declared is refused at the write rather than lowering
/// to an empty set. An empty set is a legal DECLARATION meaning "deny nothing", so it must never
/// arise from a failed lookup.
#[tokio::test]
async fn a_deny_set_ref_naming_nothing_refuses_instead_of_denying_nothing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db = on_disk(&tmp).await;
    db.harness_upsert(&profile_row()).await.expect("profile");

    let err = db
        .routes_set(&route_row("claude", Some("no-such")))
        .await
        .expect_err("an undeclared deny set must refuse");

    let rendered = format!("{err}");
    assert!(
        rendered.contains("no-such") && rendered.contains("deny_set_ref"),
        "the refusal does not name the set and the column: {rendered}"
    );
    assert!(
        matches!(err, SettingsError::UnknownLagomAsset { .. }),
        "{err:?}"
    );
}

/// GUARD: a misspelled key is a REFUSAL, not a document that parses to an empty deny set. Without
/// `deny_unknown_fields` the body below would lower to "deny nothing" and ship a full shell. The
/// write door refuses it, and a row that got past the door anyway is refused at spawn.
#[tokio::test]
async fn a_misspelled_key_refuses_rather_than_lowering_to_an_empty_deny_set() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db = on_disk(&tmp).await;
    let typo = serde_json::json!({ "denied": ["Bash"] });
    db.deny_set_set("typo", &typo.to_string())
        .await
        .expect_err("a misspelled key must refuse at the write");

    db.setting_set(&LagomAsset::DenySet.key("typo"), &typo)
        .await
        .expect("a raw row past the door");
    let read = seeded_route(&db, &route_row("claude", Some("typo"))).await;
    let err = to_agent_route(&db, &read, spawn_inputs())
        .await
        .expect_err("a misspelled key must refuse at spawn");
    assert!(
        matches!(
            err,
            RuntimeError::Settings(SettingsError::CorruptRow(ref msg)) if msg.contains("typo")
        ),
        "{err:?}"
    );
}

/// THE ORACLE for DL-197's honesty half: codex has no per-tool deny surface, so a NON-EMPTY
/// declaration is refused by name instead of being accepted and rendered nowhere.
///
/// The empty arm is the positive control: a refusal that fired on every codex spawn would satisfy
/// the negative vacuously, and the shipped codex default IS empty.
#[tokio::test]
async fn codex_refuses_a_deny_set_it_cannot_honour_and_accepts_the_empty_one() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db = on_disk(&tmp).await;
    let non_empty = declare_deny_set(
        &db,
        "codex-non-empty",
        &serde_json::json!({ "deny": [SYNTHETIC_TOOL] }),
    )
    .await;
    // The control arm is about `deny` being EMPTY, so it must vouch the row's program — codex's
    // argv gate refuses an unvouched one, and that refusal would decide this test on the wrong
    // field.
    let empty = declare_deny_set(
        &db,
        "codex-empty",
        &serde_json::json!({ "deny": [], "argv_allow": [PROGRAM, "--model"] }),
    )
    .await;

    let read = seeded_route(&db, &route_row("codex", Some(&non_empty))).await;
    let route = to_agent_route(&db, &read, spawn_inputs())
        .await
        .expect("the route lowers");
    assert_eq!(route.kind, HarnessKind::Codex);
    let run = seeded_run(&tmp, "deny-codex-refuse").await;
    let err = adapter_for(route.kind)
        .prepare_with_credentials(
            &route.profile,
            &run,
            "prompt",
            &route.deny_tools,
            &SpawnCredentials::None,
        )
        .expect_err("codex must refuse a set it cannot honour");
    let rendered = format!("{err}");
    assert!(
        rendered.contains(SYNTHETIC_TOOL),
        "the refusal does not name the undeliverable tools: {rendered}"
    );

    // CONTROL: the shipped shape — an empty declaration — still prepares.
    let read = seeded_route(&db, &route_row("codex", Some(&empty))).await;
    let route = to_agent_route(&db, &read, spawn_inputs())
        .await
        .expect("the route lowers");
    let run = seeded_run(&tmp, "deny-codex-empty").await;
    adapter_for(route.kind)
        .prepare_with_credentials(
            &route.profile,
            &run,
            "prompt",
            &route.deny_tools,
            &SpawnCredentials::None,
        )
        .expect("an empty declaration is honourable and must prepare");
}

/// The SHIPPED `profile`, lowered through the REAL route lowering under the SHIPPED floor `deny`
/// and the shipped `enrichment` ceiling, the way a route over it spawns — model placed and all.
async fn shipped_route(
    tmp: &tempfile::TempDir,
    kind: &str,
    profile: &str,
    deny: &str,
) -> hylla_harness::AgentRoute {
    let db = on_disk(tmp).await;
    db.seed_default_harness_profiles()
        .await
        .expect("seed the shipped profiles");
    let row = AgentRouteRow {
        agent_type: "enricher".to_owned(),
        kind: kind.to_owned(),
        profile_name: profile.to_owned(),
        model: "declared-shipped-model".to_owned(),
        base_policy_ref: "enrichment".to_owned(),
        upstream_command: "declared-upstream".to_owned(),
        upstream_args: Vec::new(),
        upstream_env_names: Vec::new(),
        updated_at: OffsetDateTime::UNIX_EPOCH,
        deny_set_ref: Some(deny.to_owned()),
        effort: None,
    };
    db.routes_set(&row).await.expect("persist the route");
    to_agent_route(&db, &row, spawn_inputs())
        .await
        .expect("the shipped profile lowers under a route")
}

/// THE SHIPPED PAIR, against each other: the shipped `codex-default` set must vouch for every
/// token the shipped codex profile launches with, and must not rubber-stamp the rest.
///
/// The set and the default profile are separate declarations that have to agree. Without this
/// lock, a flag added to one and not the other leaves every codex spawn refusing at runtime with
/// no test in between.
#[tokio::test]
async fn the_shipped_codex_floor_vouches_the_shipped_codex_profile_and_nothing_more() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let route = shipped_route(&tmp, "codex", "codex", "codex-default").await;
    let floor = route.deny_tools.clone();
    let mut profile = route.profile.clone();
    // NONE, not Subscription: codex refuses subscription auth without an `auth.json` source, an
    // auth contract with nothing to do with the vouch set under test.
    profile.api.auth_mode = hylla_harness::AuthMode::None;
    let run = seeded_run(&tmp, "shipped-codex").await;

    let prep = adapter_for(HarnessKind::Codex)
        .prepare_with_credentials(&profile, &run, "prompt", &floor, &SpawnCredentials::None)
        .expect("the shipped floor must vouch the shipped profile");
    assert_eq!(
        prep.request.argv[..5],
        [
            "codex",
            "exec",
            "--json",
            "--skip-git-repo-check",
            "--model=declared-shipped-model"
        ]
    );

    // THE OTHER DIRECTION: the vouch set is not a rubber stamp, on any of the three declared argv
    // surfaces. `--ignore-user-config` discards the generated config.toml whole (`codex exec
    // --help`, codex-cli 0.157.0); `review` is an `exec` SUBCOMMAND rather than a flag's value, so
    // a bare word trailing the launch flags changes which run happens; and `prefix` is argv run
    // BEFORE the command, where `env CODEX_HOME=…` redirects the whole isolation.
    for (mutate, offender) in [
        (
            Box::new(|p: &mut hylla_harness::HarnessProfile| {
                p.args.push("--ignore-user-config".to_string());
            }) as Box<dyn Fn(&mut hylla_harness::HarnessProfile)>,
            "--ignore-user-config",
        ),
        (
            Box::new(|p: &mut hylla_harness::HarnessProfile| {
                // Lowering puts `exec` in `args`; it moves to `headless_cmd` so the bare word
                // rides that surface, not `args`.
                p.args.retain(|a| a != "exec");
                p.headless_cmd = vec!["exec".to_string(), "review".to_string()];
            }),
            "review",
        ),
        (
            Box::new(|p: &mut hylla_harness::HarnessProfile| {
                p.prefix = vec!["env".to_string(), "CODEX_HOME=/elsewhere".to_string()];
            }),
            "env",
        ),
    ] {
        let mut escaped = profile.clone();
        mutate(&mut escaped);
        let err = adapter_for(HarnessKind::Codex)
            .prepare_with_credentials(&escaped, &run, "prompt", &floor, &SpawnCredentials::None)
            .expect_err("an unvouched token must not reach a spawn");
        assert!(
            err.to_string().contains(offender),
            "the refusal must name the token `{offender}`: {err}"
        );
    }
}

/// THE SHIPPED PAIR for omp: the shipped `omp-default` set vouches every token the shipped omp
/// profile launches with, the route's model placed.
#[tokio::test]
async fn the_shipped_omp_floor_vouches_the_shipped_omp_profile() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let route = shipped_route(&tmp, "omp", "omp", "omp-default").await;
    let mut profile = route.profile.clone();
    // The key VALUE arrives at spawn from the environment; a stand-in here, since the auth
    // contract is not what this test is about.
    profile
        .env
        .insert("OPENROUTER_API_KEY".to_owned(), "test-only-key".to_owned());
    let run = seeded_run(&tmp, "shipped-omp").await;
    let prep = adapter_for(HarnessKind::Omp)
        .prepare_with_credentials(
            &profile,
            &run,
            "prompt",
            &route.deny_tools,
            &SpawnCredentials::None,
        )
        .expect("the shipped floor must vouch the shipped profile");
    assert_eq!(prep.request.argv.first().map(String::as_str), Some("omp"));
    assert!(
        prep.request
            .argv
            .iter()
            .any(|a| a == "--model=declared-shipped-model"),
        "{:?}",
        prep.request.argv
    );
}

/// THE ORACLE FOR THE SHIPPED ENRICHMENT ROUTE: on a fresh `settings.db`, the SEEDED `enrichment`
/// route, over the SEEDED profile it names, lowered through the real route lowering against the
/// SHIPPED definitions, prepares through the claude adapter — so the default a fresh install
/// spawns is one its own shipped floor accepts. No file is read.
///
/// The prepared argv carries `--output-format=stream-json --verbose`, because the seeded profile
/// declares the `json` output mode and that lowers to the stream-json parser, which reads nothing
/// else.
///
/// MUTATION ARM: the same seeded profile with its model placed as a separate token — the
/// `--model {model}` spelling — is refused by the shipped floor, naming the bare model value. So
/// this passes only because the seed places the model ATTACHED.
#[tokio::test]
async fn the_seeded_enrichment_route_prepares_under_the_shipped_floor() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db = on_disk(&tmp).await;
    assert!(
        db.routes_get("enrichment").await.expect("read").is_none(),
        "a fresh db declares no route before seeding"
    );
    db.seed_default_agent_routes().await.expect("seed");
    let row = db
        .routes_get("enrichment")
        .await
        .expect("read")
        .expect("the enrichment route ships");

    let route = to_agent_route(&db, &row, spawn_inputs())
        .await
        .expect("the seeded route lowers");
    assert_eq!(route.kind, HarnessKind::Claude);
    assert_eq!(
        route.profile.output_mode,
        hylla_harness::OutputMode::ClaudeJson
    );
    let run = seeded_run(&tmp, "seeded-enrichment").await;
    let prepared = adapter_for(route.kind)
        .prepare_with_credentials(
            &route.profile,
            &run,
            "prompt",
            &route.deny_tools,
            &SpawnCredentials::None,
        )
        .expect("the shipped floor must accept the seeded route");
    let argv = &prepared.request.argv;
    let placed = format!("--model={}", row.model);
    for want in ["--output-format=stream-json", "--verbose", placed.as_str()] {
        assert!(argv.iter().any(|a| a == want), "{want} missing: {argv:?}");
    }
    assert!(
        !argv
            .iter()
            .any(|a| a.contains(hylla_settings::MODEL_PLACEHOLDER)),
        "an unsubstituted placeholder reached argv: {argv:?}"
    );

    let mut bare = db
        .harness_get(&row.profile_name)
        .await
        .expect("read")
        .expect("the seeded profile");
    let at = bare
        .argv
        .iter()
        .position(|a| *a == format!("--model={}", hylla_settings::MODEL_PLACEHOLDER))
        .expect("the seed places the model attached");
    bare.argv.splice(
        at..=at,
        [
            "--model".to_owned(),
            hylla_settings::MODEL_PLACEHOLDER.to_owned(),
        ],
    );
    db.harness_upsert(&bare).await.expect("respell the model");
    let route = to_agent_route(&db, &row, spawn_inputs())
        .await
        .expect("the respelled route still lowers");
    let run = seeded_run(&tmp, "seeded-enrichment-bare").await;
    let err = adapter_for(route.kind)
        .prepare_with_credentials(
            &route.profile,
            &run,
            "prompt",
            &route.deny_tools,
            &SpawnCredentials::None,
        )
        .expect_err("a bare model value must be refused by the shipped floor");
    assert!(
        err.to_string().contains(&row.model),
        "the refusal must name the bare model value: {err}"
    );
}
