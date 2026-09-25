//! The DECLARED builtin-tool deny set reaches the generated harness config (DL-304 item 1).
//!
//! The column, its CRUD and its round-trip were built first and reached nothing: a route could
//! declare a deny set and the spawn would stamp a compiled constant regardless. A test that only
//! round-trips the column proves the mechanism and not the feature, so every oracle here runs the
//! REAL lowering into the REAL adapter and reads the bytes the spawn would seed.
//!
//! The declared sets are chosen so no compiled value can satisfy them: each carries a tool name
//! that appears nowhere in this workspace outside its own asset.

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
fn profile_row() -> DeclaredProfile {
    DeclaredProfile {
        name: PROFILE.to_owned(),
        argv: vec!["deny-set-program".to_owned()],
        env: std::collections::BTreeMap::new(),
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
    db.harness_upsert(&profile_row())
        .await
        .expect("persist the referent profile");
    db.routes_set(row).await.expect("persist the route");
    db.routes_get(&row.agent_type)
        .await
        .expect("read the route")
        .expect("the route exists")
}

async fn seeded_run(dir: &tempfile::TempDir, id: &str) -> SeededRunDir {
    let base = dir.path().join("runs");
    std::fs::create_dir_all(&base).expect("create the run base");
    RunDir::new(base.to_str().expect("utf8"), id)
        .seed()
        .await
        .expect("seed the run dir")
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
        &format!("deny = [\"Bash\", \"{SYNTHETIC_TOOL}\"]\n"),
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
    let read = seeded_route(
        &db,
        &route_row("claude", Some("packaging/lagom/deny/claude-default.toml")),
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
/// `settings` reach the generated file, each against the bytes on disk.
///
/// The shipped VALUES are locked too, because they are the default the developer ruled — a
/// spawned agent gets nothing it was not given: refuse-unless-allowed, no inherited settings
/// file, no skill, no builtin tool, no auto memory, and only the Hylla MCP server allowed.
#[tokio::test]
async fn the_shipped_floor_reaches_the_spawned_argv_and_settings() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = policy_root(&tmp);
    let db = on_disk(&tmp).await;
    let read = seeded_route(
        &db,
        &route_row("claude", Some("packaging/lagom/deny/claude-default.toml")),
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
    let deny = shipped_list(&doc, "deny");

    assert_eq!(
        args,
        [
            "--permission-mode",
            "dontAsk",
            "--setting-sources",
            "",
            "--disable-slash-commands",
            "--tools",
            "",
        ],
        "the shipped launch floor changed"
    );
    assert_eq!(allow, ["mcp__hylla__*"], "the shipped allowlist changed");
    for tool in ["Bash", "Glob", "Grep"] {
        assert!(
            deny.iter().any(|t| t == tool),
            "{tool} not denied: {deny:?}"
        );
    }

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
    assert_eq!(
        argv[at + floor.len()],
        "--settings",
        "the floor must end on a single-valued flag, or a variadic eats the prompt: {argv:?}"
    );
    assert_eq!(argv.last().map(String::as_str), Some("prompt"));

    assert_eq!(
        claude_settings(&prepared)["autoMemoryEnabled"],
        serde_json::json!(false)
    );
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
    let empty = write_deny_asset(&root, "codex-empty.toml", "deny = []\n");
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
