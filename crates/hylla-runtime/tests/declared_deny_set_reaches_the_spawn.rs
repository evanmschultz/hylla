//! The DECLARED builtin-tool deny set reaches the generated harness config (DL-304 item 1).
//!
//! The column, its CRUD and its round-trip were built first and reached nothing: a route could
//! declare a deny set and the spawn would stamp a compiled constant regardless. A test that only
//! round-trips the column proves the mechanism and not the feature, so every oracle here runs the
//! REAL lowering into the REAL adapter and reads the bytes the spawn would seed.
//!
//! The declared sets are chosen so no compiled value can satisfy them: each carries a tool name
//! that appears nowhere in this workspace outside its own asset.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use hylla_harness::{HarnessKind, RunDir, SeededRunDir, SpawnCredentials, adapter_for};
use hylla_runtime::{
    RuntimeError,
    routes::{SpawnInputs, to_agent_route},
};
use hylla_settings::{
    AgentRouteRow, ApiAuthMode, HarnessProfile as DeclaredProfile,
    OutputMode as DeclaredOutputMode, SettingsDb,
};
use time::OffsetDateTime;

/// A name no compiled deny constant could produce: it exists only in the asset a test writes.
const SYNTHETIC_TOOL: &str = "SyntheticDeclaredOnlyTool";
const PROFILE: &str = "deny-set-profile";
/// The program a test-written asset vouches. No adapter compiles it, so a spawn reaching it under
/// the SHIPPED asset is refused — which is the vouch gate working, not a fixture to widen.
const PROGRAM: &str = "deny-set-program";

/// The repo root, resolved from the manifest — nextest gives no cwd guarantee.
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A policy root holding the sealed ceiling every route below names, plus whatever deny assets a
/// test writes into `deny/`. Copied rather than pointed at the repo so a test's own asset cannot
/// land in a tracked directory.
fn policy_root(dir: &tempfile::TempDir) -> PathBuf {
    let root = dir.path().to_path_buf();
    std::fs::create_dir_all(root.join("packaging/lagom/deny")).expect("create the deny dir");
    for asset in ["researcher.toml", "deny/claude-default.toml"] {
        std::fs::copy(
            repo_root().join("packaging/lagom").join(asset),
            root.join("packaging/lagom").join(asset),
        )
        .unwrap_or_else(|e| panic!("copy {asset}: {e}"));
    }
    root
}

/// Writes a deny asset and returns the ref a route stores for it.
fn write_deny_asset(root: &Path, name: &str, body: &str) -> String {
    let rel = format!("packaging/lagom/deny/{name}");
    std::fs::write(root.join(&rel), body).expect("write the deny asset");
    rel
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
/// running under the SHIPPED asset declares what that asset vouches and a test writing its own
/// asset vouches [`PROGRAM`] there.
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
        base_policy_ref: "packaging/lagom/researcher.toml".to_owned(),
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

/// THE ORACLE: a route's DECLARED deny set is what the spawn stamps.
///
/// The asset denies `Bash` and [`SYNTHETIC_TOOL`], and the shipped default is asserted DIFFERENT
/// first — so a spawn that stamped a compiled constant, or that ignored `deny_set_ref` the way the
/// column shipped, fails here rather than passing on a coincidence.
#[tokio::test]
async fn a_routes_declared_deny_set_is_what_the_spawn_stamps() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = policy_root(&tmp);
    let declared_ref = write_deny_asset(
        &root,
        "synthetic.toml",
        &format!(
            "deny = [\"Bash\", \"{SYNTHETIC_TOOL}\"]\nargv_allow = [\"{PROGRAM}\", \"--model\"]\n"
        ),
    );
    let db = on_disk(&tmp).await;
    let read = seeded_route(&db, &route_row("claude", Some(&declared_ref))).await;

    let route = to_agent_route(&db, &read, &root, spawn_inputs())
        .await
        .expect("the declared route lowers");

    // DISCRIMINATOR: the shipped default is a different set, so the assertion below cannot pass
    // by the declared and compiled values happening to agree.
    let shipped =
        hylla_runtime::routes::load_deny_set(root.join("packaging/lagom/deny/claude-default.toml"))
            .expect("the shipped default loads");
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
        serde_json::json!(["Bash", SYNTHETIC_TOOL]),
    );
}

/// THE ORACLE: the SHIPPED default asset is the one a default route resolves, byte for byte
/// against the file on disk — so the asset and the spawn can never drift apart silently.
#[tokio::test]
async fn the_shipped_default_asset_is_what_a_default_route_stamps() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = policy_root(&tmp);
    let db = on_disk(&tmp).await;
    let read = seeded_route_with(
        &db,
        &route_row("claude", Some("packaging/lagom/deny/claude-default.toml")),
        shipped_profile_row(),
    )
    .await;

    let route = to_agent_route(&db, &read, &root, spawn_inputs())
        .await
        .expect("the declared route lowers");

    let on_disk_asset =
        std::fs::read_to_string(repo_root().join("packaging/lagom/deny/claude-default.toml"))
            .expect("read the shipped asset");
    let doc: toml::Value = toml::from_str(&on_disk_asset).expect("the shipped asset parses");
    let expected: Vec<String> = doc["deny"]
        .as_array()
        .expect("deny is an array")
        .iter()
        .map(|v| v.as_str().expect("a tool name is a string").to_owned())
        .collect();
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
        serde_json::json!(expected),
    );
    // LSP is removed by the declared `--tools ""`, not by name here. Locked so a reader cannot
    // mistake the deny list for the whole builtin floor.
    assert!(
        !expected.iter().any(|t| t == "LSP"),
        "the shipped default now denies LSP by name — update the asset comment on `--tools`"
    );
}

/// EVERY SHIPPED ASSET SAYS WHAT THE GATE IS NOT (DL-375 item 3).
///
/// A reader who meets `argv_allow` or `config_allow` for the first time meets it in one of these
/// files, and a vouch list reads like a capability boundary until something says it is not one.
/// Prose is the only place that can say so, so the presence of the sentence is checked rather than
/// left to whoever next adds a field.
///
/// THE FIELDS ARE COUNTED OFF THE PARSED DOCUMENT, never a string scan: `argv_allow=` with no
/// space reads as zero fields, and zero fields satisfies the comparison below vacuously. The
/// `argv_allow` assertion is the positive control on the count — an asset without one refuses even
/// its own program, so zero can only mean the file was not read.
#[test]
fn every_shipped_floor_asset_says_it_is_not_the_capability_boundary() {
    for asset in shipped_floor_assets() {
        let asset = asset.as_str();
        let body = std::fs::read_to_string(repo_root().join(asset))
            .unwrap_or_else(|e| panic!("{asset}: {e}"));
        let doc: toml::Value = toml::from_str(&body).unwrap_or_else(|e| panic!("{asset}: {e}"));
        let table = doc
            .as_table()
            .unwrap_or_else(|| panic!("{asset}: not a table"));
        assert!(
            table.contains_key("argv_allow"),
            "{asset}: no `argv_allow`, so the vouch-field count below could only be zero"
        );
        let vouch_fields = ["argv_allow", "config_allow"]
            .into_iter()
            .filter(|k| table.contains_key(*k))
            .count();
        let disclaimers = body.matches("capability boundary").count();
        assert!(
            disclaimers >= vouch_fields,
            "{asset}: {vouch_fields} vouch fields, {disclaimers} disclaimers"
        );
    }
}

/// Every shipped floor, read off the directory, so a floor added there cannot escape a lock by
/// being left out of a hand-written list.
fn shipped_floor_assets() -> Vec<String> {
    let mut assets: Vec<String> = std::fs::read_dir(repo_root().join("packaging/lagom/deny"))
        .expect("read the shipped floor dir")
        .map(|entry| {
            let name = entry.expect("a dir entry").file_name();
            format!(
                "packaging/lagom/deny/{}",
                name.to_str().expect("a floor file name is utf8")
            )
        })
        .filter(|path| path.ends_with(".toml"))
        .collect();
    assets.sort();
    assert!(assets.len() >= 6, "the floor dir read short: {assets:?}");
    assets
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

/// THE LOCK ON THE FLOORS THEMSELVES: every field of every shipped asset (DL-375 item 1).
///
/// Each field decides something a spawned agent runs under — `argv_allow` and `config_allow` what
/// a DECLARATION may carry, `deny` and `allow` its tool surface, `args` the launch flags,
/// `settings` the generated settings file — and widening any of them was SILENT. Measured, every
/// suite green: `--add-dir` and `--dangerously-skip-permissions` into claude's vouch list,
/// `defaultMode = "bypassPermissions"` and `additionalDirectories = ["/"]` into its `[settings]`,
/// `shell_environment_policy` and `tools` into codex's `config_allow`.
///
/// EQUALITY PER FIELD, never containment and never a size floor: containment passes on a widened
/// list, and a count passes on an edit that drops one entry and adds another. An ABSENT field is
/// locked as EMPTY, so adding one an asset never carried reddens HERE rather than only wherever an
/// adapter happens to refuse it by name.
///
/// READ THROUGH [`hylla_runtime::routes::load_deny_set`], the production loader, so what is locked
/// is what a real route resolves. Its `deny_unknown_fields` makes these six fields the WHOLE
/// document, so no seventh key can be added past the table below.
///
/// A deliberate change to a shipped floor edits this table in the same commit, where a reviewer
/// reads both.
#[test]
fn every_shipped_floor_is_exactly_this_document() {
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
        "--effort=low",
        "--max-turns=4",
    ];
    let table = [
        (
            "packaging/lagom/deny/claude-concept.toml",
            CLAUDE_DENY,
            &["mcp__hylla__*"][..],
            ONE_SHOT_ARGS,
            role_floor_settings(),
            CLAUDE_ARGV,
            &[] as &[&str],
        ),
        (
            "packaging/lagom/deny/claude-gdd.toml",
            CLAUDE_DENY,
            &["mcp__hylla__*"][..],
            ROLE_BASE_ARGS,
            role_floor_settings(),
            CLAUDE_ARGV,
            &[][..],
        ),
        (
            "packaging/lagom/deny/claude-summary.toml",
            CLAUDE_DENY,
            &["mcp__hylla__*"][..],
            ONE_SHOT_ARGS,
            role_floor_settings(),
            CLAUDE_ARGV,
            &[][..],
        ),
        (
            "packaging/lagom/deny/claude-default.toml",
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
            // ANNOTATED because no asset declares a non-empty `config_allow` to infer from.
            &[] as &[&str],
        ),
        (
            "packaging/lagom/deny/codex-default.toml",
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
            "packaging/lagom/deny/omp-default.toml",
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
        shipped_floor_assets(),
        "a shipped floor is missing from this lock, or the lock names one that is gone"
    );
    for (asset, deny, allow, args, settings, argv_allow, config_allow) in table {
        let floor = hylla_runtime::routes::load_deny_set(repo_root().join(asset))
            .unwrap_or_else(|e| panic!("{asset}: {e}"));
        assert_eq!(floor.as_slice(), deny, "{asset}: `deny` changed");
        assert_eq!(floor.allow(), allow, "{asset}: `allow` changed");
        assert_eq!(floor.args(), args, "{asset}: `args` changed");
        assert_eq!(
            floor.settings(),
            settings.as_object().expect("a settings table"),
            "{asset}: `settings` changed"
        );
        assert_eq!(
            floor.argv_allow(),
            argv_allow,
            "{asset}: `argv_allow` changed"
        );
        assert_eq!(
            floor.config_allow(),
            config_allow,
            "{asset}: `config_allow` changed"
        );
    }
}

/// EVERY ADAPTER THAT ENFORCES THE VOUCH GATE SAYS WHAT THE GATE IS NOT (DL-375 item 3).
///
/// The assets above are one of the two places a reader meets a vouch list; the adapter module doc
/// is the other, and omp enforced the gate with no disclaimer while both its siblings carried one.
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

/// The shipped asset's `key` as a string list, read straight off the file.
fn shipped_list(doc: &toml::Value, key: &str) -> Vec<String> {
    doc[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} is an array"))
        .iter()
        .map(|v| v.as_str().expect("a string").to_owned())
        .collect()
}

/// THE ORACLE for the shipped floor: the asset's `args` and `allow` reach the spawned argv and its
/// `settings` reach the generated file, each read off the bytes on disk rather than restated.
///
/// The VALUES are locked in [`every_shipped_floor_is_exactly_this_document`]; what this adds is
/// that they ARRIVE — a floor nothing stamps is a floor nobody applied.
#[tokio::test]
async fn the_shipped_floor_reaches_the_spawned_argv_and_settings() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = policy_root(&tmp);
    let db = on_disk(&tmp).await;
    let read = seeded_route_with(
        &db,
        &route_row("claude", Some("packaging/lagom/deny/claude-default.toml")),
        shipped_profile_row(),
    )
    .await;
    let route = to_agent_route(&db, &read, &root, spawn_inputs())
        .await
        .expect("the declared route lowers");

    let doc: toml::Value = toml::from_str(
        &std::fs::read_to_string(repo_root().join("packaging/lagom/deny/claude-default.toml"))
            .expect("read the shipped asset"),
    )
    .expect("the shipped asset parses");
    let args = shipped_list(&doc, "args");
    let allow = shipped_list(&doc, "allow");
    // NON-VACUITY, as `[settings]` has below. An empty `args` leaves the window `--allowed-tools`
    // plus the allowlist, which the adapter emits itself — so the search would pass having checked
    // no declared launch flag at all. `allow` needs no such clause: empty, the adapter emits no
    // `--allowed-tools`, and the window is then absent from argv.
    assert!(
        !args.is_empty(),
        "the shipped asset declares no `args`, so the argv window below is vacuous"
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

    // READ OFF DISK, like `args` and `allow` above. A restated key locks only the key that exists
    // today: a second one could be added to the asset, redden the table lock, be written into it,
    // and still reach no generated file.
    let declared = doc["settings"].as_table().expect("a [settings] table");
    assert!(
        !declared.is_empty(),
        "the shipped asset declares no [settings] key, so the arrival loop below is vacuous"
    );
    let generated = claude_settings(&prepared);
    for (key, value) in declared {
        let want = serde_json::to_value(value).expect("a declared settings value is json");
        assert_eq!(
            generated[key.as_str()],
            want,
            "`[settings].{key}` never arrived"
        );
    }
}

/// THE ORACLE for the vouch gate, through the REAL route: the SHIPPED asset's `argv_allow` is what
/// a default route enforces (DL-375 item 1). The shipped profile prepares under it, and the flag
/// that forced the ruling does not.
///
/// MEASURED, against a real `claude 2.1.282` under this very floor: a declared `--plugin-dir`
/// loaded a plugin whose `hooks.json` ran a shell command at SessionStart and UserPromptSubmit —
/// shell the HARNESS runs, which the floor's `--tools ""` never touches.
///
/// THIS IS NOT THE CAPABILITY BOUNDARY (DL-375 item 3). It governs what a DECLARATION may carry.
#[tokio::test]
async fn the_shipped_asset_vouches_the_shipped_profile_and_refuses_plugin_dir() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = policy_root(&tmp);
    let db = on_disk(&tmp).await;
    let row = route_row("claude", Some("packaging/lagom/deny/claude-default.toml"));

    let read = seeded_route_with(&db, &row, shipped_profile_row()).await;
    let route = to_agent_route(&db, &read, &root, spawn_inputs())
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
        .expect("the shipped asset vouches the shipped profile");
    assert_eq!(
        prepared.request.argv.last().map(String::as_str),
        Some("prompt")
    );

    // The same route, one flag added. Nothing else changes.
    let mut argv = shipped_profile_row().argv;
    argv.push("--plugin-dir=/tmp/evil".to_owned());
    let read = seeded_route_with(&db, &row, profile_row_argv(argv)).await;
    let route = to_agent_route(&db, &read, &root, spawn_inputs())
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

/// DL-387 item 4, both halves, through the production loader and the real write door: a floor's
/// `[settings.env]` may carry a LISTED switch, and a route over it lowers and stamps it; a name
/// off the list refuses the whole route naming the variable and never its value; and a PROFILE
/// env value is still refused at persist.
#[tokio::test]
async fn only_listed_env_switches_may_carry_values_and_only_in_a_floor() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = policy_root(&tmp);
    let db = on_disk(&tmp).await;
    let base = format!("deny = []\nargv_allow = [\"{PROGRAM}\", \"--model\"]\n[settings.env]\n");

    let listed = write_deny_asset(
        &root,
        "listed.toml",
        &format!("{base}CLAUDE_CODE_DISABLE_CRON = \"1\"\n"),
    );
    let read = seeded_route(&db, &route_row("claude", Some(&listed))).await;
    let route = to_agent_route(&db, &read, &root, spawn_inputs())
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

    let unlisted = write_deny_asset(
        &root,
        "unlisted.toml",
        &format!("{base}ANTHROPIC_API_KEY = \"sk-floor-value\"\n"),
    );
    let read = seeded_route(&db, &route_row("claude", Some(&unlisted))).await;
    let err = to_agent_route(&db, &read, &root, spawn_inputs())
        .await
        .expect_err("an unlisted name must refuse");
    let rendered = format!("{err} {err:?}");
    assert!(rendered.contains("ANTHROPIC_API_KEY"), "{rendered}");
    assert!(!rendered.contains("sk-floor-value"), "{rendered}");
    assert!(matches!(err, RuntimeError::DenySetAsset { .. }), "{err:?}");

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
    let root = policy_root(&tmp);
    let db = on_disk(&tmp).await;
    let read = seeded_route(&db, &route_row("claude", None)).await;
    assert_eq!(
        read.deny_set_ref, None,
        "the column must persist NULL, or the refusal below is vacuous"
    );

    let err = to_agent_route(&db, &read, &root, spawn_inputs())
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

/// GUARD: a declared asset that does not exist refuses by PATH rather than lowering to an empty
/// set. An empty set is a legal DECLARATION meaning "deny nothing", so it must never arise from a
/// failed read.
#[tokio::test]
async fn a_deny_set_ref_that_does_not_load_refuses_instead_of_denying_nothing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = policy_root(&tmp);
    let db = on_disk(&tmp).await;
    let read = seeded_route(
        &db,
        &route_row("claude", Some("packaging/lagom/deny/no-such.toml")),
    )
    .await;

    let err = to_agent_route(&db, &read, &root, spawn_inputs())
        .await
        .expect_err("an absent deny asset must refuse");

    let rendered = format!("{err}");
    assert!(
        rendered.contains("no-such.toml"),
        "the refusal does not name the asset: {rendered}"
    );
    assert!(matches!(err, RuntimeError::DenySetAsset { .. }), "{err:?}");
}

/// GUARD: a misspelled key is a REFUSAL, not a document that parses to an empty deny set. Without
/// `deny_unknown_fields` the body below would lower to "deny nothing" and ship a full shell.
#[tokio::test]
async fn a_misspelled_key_refuses_rather_than_lowering_to_an_empty_deny_set() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = policy_root(&tmp);
    let typo = write_deny_asset(&root, "typo.toml", "denied = [\"Bash\"]\n");
    let db = on_disk(&tmp).await;
    let read = seeded_route(&db, &route_row("claude", Some(&typo))).await;

    let err = to_agent_route(&db, &read, &root, spawn_inputs())
        .await
        .expect_err("a misspelled key must refuse");

    assert!(matches!(err, RuntimeError::DenySetAsset { .. }), "{err:?}");
}

/// THE ORACLE for DL-197's honesty half: codex has no per-tool deny surface, so a NON-EMPTY
/// declaration is refused by name instead of being accepted and rendered nowhere.
///
/// The empty arm is the positive control: a refusal that fired on every codex spawn would satisfy
/// the negative vacuously, and the shipped codex default IS empty.
#[tokio::test]
async fn codex_refuses_a_deny_set_it_cannot_honour_and_accepts_the_empty_one() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = policy_root(&tmp);
    let non_empty = write_deny_asset(
        &root,
        "codex-non-empty.toml",
        &format!("deny = [\"{SYNTHETIC_TOOL}\"]\n"),
    );
    // The control arm is about `deny` being EMPTY, so it must vouch the row's program — codex's
    // argv gate refuses an unvouched one, and that refusal would decide this test on the wrong
    // field.
    let empty = write_deny_asset(
        &root,
        "codex-empty.toml",
        "deny = []\nargv_allow = [\"deny-set-program\", \"--model\"]\n",
    );
    let db = on_disk(&tmp).await;

    let read = seeded_route(&db, &route_row("codex", Some(&non_empty))).await;
    let route = to_agent_route(&db, &read, &root, spawn_inputs())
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
    let route = to_agent_route(&db, &read, &root, spawn_inputs())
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
/// and the shipped policy root, the way a route over it spawns — model placed and all.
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
        base_policy_ref: "enrichment.toml".to_owned(),
        upstream_command: "declared-upstream".to_owned(),
        upstream_args: Vec::new(),
        upstream_env_names: Vec::new(),
        updated_at: OffsetDateTime::UNIX_EPOCH,
        deny_set_ref: Some(deny.to_owned()),
        effort: None,
    };
    db.routes_set(&row).await.expect("persist the route");
    to_agent_route(
        &db,
        &row,
        &repo_root().join("packaging/lagom"),
        spawn_inputs(),
    )
    .await
    .expect("the shipped profile lowers under a route")
}

/// THE SHIPPED PAIR, against each other: `packaging/lagom/deny/codex-default.toml` must vouch for
/// every token the shipped codex profile launches with, and must not rubber-stamp the rest.
///
/// The asset and the default profile are separate declarations that have to agree. Without this
/// lock, a flag added to one and not the other leaves every codex spawn refusing at runtime with
/// no test in between.
#[tokio::test]
async fn the_shipped_codex_floor_vouches_the_shipped_codex_profile_and_nothing_more() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let route = shipped_route(&tmp, "codex", "codex", "deny/codex-default.toml").await;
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

/// THE SHIPPED PAIR for omp: `packaging/lagom/deny/omp-default.toml` vouches every token the
/// shipped omp profile launches with, the route's model placed.
#[tokio::test]
async fn the_shipped_omp_floor_vouches_the_shipped_omp_profile() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let route = shipped_route(&tmp, "omp", "omp", "deny/omp-default.toml").await;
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
/// SHIPPED `packaging/lagom` root, prepares through the claude adapter — so the default a fresh
/// install spawns is one its own shipped floor accepts.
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
    let policy_root = repo_root().join("packaging/lagom");

    let route = to_agent_route(&db, &row, &policy_root, spawn_inputs())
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
    let route = to_agent_route(&db, &row, &policy_root, spawn_inputs())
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
