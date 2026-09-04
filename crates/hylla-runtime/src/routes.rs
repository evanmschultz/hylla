//! Routes: declared agent kind → the harness tuple that runs it.
//!
//! Holds the ONE translation between the two `HarnessProfile` shapes — the persisted v11 row
//! (`hylla_settings`: `name` + one declared `argv`) and the executable tuple
//! (`hylla_harness`: the `prefix`/`cmd`/`headless_cmd`/`args` split, nested `config_seed`/`api`).
//! It lives HERE because `hylla-harness` bans a `hylla-settings` dep by layering ruling (crate
//! docs); this crate is the caller sitting above both (DL-183).
//!
//! TRANSLATION ONLY (HYLLA.md §1): every value comes from the user's declaration. No provider,
//! model, URL, timeout, or output mode is synthesized here; a shape Hylla cannot express is a
//! typed [`RuntimeError`], never a default.

use std::path::Path;

use hylla_harness::{ApiConfig, AuthMode, ConfigSeed, HarnessProfile, OutputMode, Policy};
use hylla_settings::{
    ApiAuthMode, HarnessProfile as DeclaredProfile, OutputMode as DeclaredOutputMode,
};

use crate::RuntimeError;

/// Lowers a persisted harness declaration into the spawnable tuple.
///
/// **argv is LOSSLESS.** `cmd = argv[0]`, `args = argv[1..]`, `prefix`/`headless_cmd` EMPTY, so
/// both reassemblers — `SpawnRequest::from_profile` (`prefix ++ [cmd] ++ headless_cmd ++ args`)
/// and `adapters::base_argv` (`prefix ++ [cmd] ++ headless_cmd`, adapter appends `args`) —
/// reproduce the declared list element-for-element. Never shell-split, never joined-and-resplit:
/// an element with an embedded space stays ONE element (`profile.rs:5-9`). Empty `argv` has no
/// program to exec → [`RuntimeError::EmptyArgv`].
///
/// Field forks, each decided rather than papered over:
/// - `output_mode`: settings tokens are canonical (DL-183). `Json→ClaudeJson`, `Jsonl→CodexJsonl`,
///   `Text→Text`. **RISK:** `parser_for_mode` dispatches the real stdout parser on the harness
///   variant, so a wrong arm here silently selects the wrong parser — hence the named test.
/// - `AuthMode`: harness has a third variant `None`; settings can express only two, so `None` is
///   NEVER synthesized here. An absent declaration is not representable upstream (the column is
///   parsed fail-loud), so there is nothing to coerce.
/// - `base_url`: `Option<String>` → `Option<Url>` makes a stored row fallible at READ →
///   [`RuntimeError::InvalidBaseUrl`], never a panic — and never carrying the rejected value,
///   which may embed credentials.
/// - `key_env_var`: `None` → `""` (harness convention for absent); `validate()` then rejects the
///   `api_key` + empty combination, so absence cannot masquerade as a key.
/// - `mcp_seed`: `None` → `Value::Null`, which the adapters hard-fail as
///   `AdapterError::MissingMcpSeed`. Deliberate: fabricating a seed here would be compiled-in
///   isolation policy.
///
/// `env` is copied (always empty on a read row — values are refused at persist, HYLLA.md §12);
/// the caller re-injects resolved values at spawn. `name` is the settings primary key and has no
/// harness counterpart — routing keeps it.
///
/// # Errors
/// [`RuntimeError::EmptyArgv`], [`RuntimeError::InvalidBaseUrl`], or
/// [`RuntimeError::Profile`] from the harness's own structural `validate()`.
pub fn to_harness_profile(declared: &DeclaredProfile) -> Result<HarnessProfile, RuntimeError> {
    let (cmd, args) = declared
        .argv
        .split_first()
        .ok_or_else(|| RuntimeError::EmptyArgv {
            name: declared.name.clone(),
        })?;
    let base_url = match declared.api_base_url.as_deref() {
        // Typed `url::ParseError` source, and the rejected value is DROPPED: a base URL may embed
        // credentials, so it must never reach an error's Display/Debug (see the variant's doc).
        Some(raw) => Some(raw.parse().map_err(|source| RuntimeError::InvalidBaseUrl {
            name: declared.name.clone(),
            source,
        })?),
        None => None,
    };
    let profile = HarnessProfile {
        prefix: Vec::new(),
        cmd: cmd.clone(),
        headless_cmd: Vec::new(),
        args: args.to_vec(),
        env: declared.env.clone(),
        cwd: declared.cwd.clone(),
        config_seed: ConfigSeed {
            config_dir: declared.config_dir.clone(),
            mcp_seed: declared.mcp_seed.clone().unwrap_or_default(),
        },
        output_mode: match declared.output_mode {
            DeclaredOutputMode::Json => OutputMode::ClaudeJson,
            DeclaredOutputMode::Jsonl => OutputMode::CodexJsonl,
            DeclaredOutputMode::Text => OutputMode::Text,
        },
        timeout_ms: declared.timeout_ms,
        api: ApiConfig {
            auth_mode: match declared.api_auth_mode {
                ApiAuthMode::Subscription => AuthMode::Subscription,
                ApiAuthMode::ApiKey => AuthMode::ApiKey,
            },
            key_env_var: declared.api_key_env_var.clone().unwrap_or_default(),
            base_url,
        },
    };
    profile.validate()?;
    Ok(profile)
}

/// Loads a sealed base [`Policy`] — the capability CEILING an overlay may only narrow — from a
/// `packaging/lagom` projection.
///
/// Routes through `lagom_config::load` because the flat human TOML surface is NOT the core
/// `Policy` shape: a raw `toml::from_str::<Policy>` coerces `default-presence = "drop"` to `Keep`,
/// silently turning a sealed allowlist into an open one. `hylla-harness` stays on `lagom-core` by
/// layering ruling (`gate.rs` boundary note), so the load belongs above it — here.
///
/// A `Keep` default is REFUSED BY NAME, never returned. Parsing alone does not make a document a
/// ceiling: zero bytes, comments only, or a document that simply omits `default-presence` are all
/// valid TOML lowering to passthrough, so a truncated or half-written projection would install an
/// OPEN sandbox as the boundary an overlay may only narrow.
///
/// # Errors
/// [`RuntimeError::Policy`] carrying `lagom_config::ConfigError`, which names the offending PATH;
/// [`RuntimeError::UnsealedBasePolicy`] when the document parses but its default keeps everything.
pub fn load_base_policy(path: impl AsRef<Path>) -> Result<Policy, RuntimeError> {
    let path = path.as_ref();
    let policy = lagom_config::load(path)?;
    // `Presence` is not nameable here (only `Policy` crosses via `hylla-harness`), so the sealed
    // presence is taken from the constructor that defines it.
    if policy.default_presence != Policy::sealed().default_presence {
        return Err(RuntimeError::UnsealedBasePolicy {
            path: path.to_path_buf(),
        });
    }
    Ok(policy)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use hylla_harness::{HarnessProfileError, RunDir, SpawnRequest};
    use pretty_assertions::assert_eq;
    use time::OffsetDateTime;

    use super::*;

    /// One declared row. `argv[2]` carries an EMBEDDED SPACE — the round-trip lock's whole point
    /// (a shell-split or join-and-resplit would return four elements, never three).
    ///
    /// `config_dir` is a `Utf8PathBuf` and `camino` is not a declared dep here; `RunDir::new` is
    /// pure path arithmetic (no I/O, `rundir.rs:72-76`) so it mints one without adding a dep.
    fn declared() -> DeclaredProfile {
        DeclaredProfile {
            name: "claude".to_string(),
            argv: vec![
                "claude".to_string(),
                "-p".to_string(),
                "two words".to_string(),
            ],
            env: BTreeMap::new(),
            cwd: None,
            config_dir: RunDir::new("/tmp/hylla-runtime-routes", "cfg").workspace(),
            mcp_seed: None,
            output_mode: DeclaredOutputMode::Json,
            timeout_ms: 120_000,
            api_auth_mode: ApiAuthMode::Subscription,
            api_key_env_var: None,
            api_base_url: None,
            updated_at: OffsetDateTime::UNIX_EPOCH,
        }
    }

    /// PART 1 oracle (DL-169 class): a base URL may embed credentials, so no rendering of the
    /// error may echo the rejected value. Invalid port forces the parse failure. Mirrors the
    /// assertion style of `hylla-settings/src/harness.rs` `reject_env_values`.
    #[test]
    fn invalid_base_url_error_never_echoes_the_rejected_value() {
        let mut row = declared();
        row.api_base_url = Some("http://user:s3cr3t-value@host:99999/".to_string());

        let err = to_harness_profile(&row).expect_err("invalid port must be rejected");

        let rendered = format!("{err} {err:?} {err:#}");
        // Positive control: the rendering IS non-vacuous (it carries the row key), so the
        // negative below cannot pass merely because nothing was rendered.
        assert!(rendered.contains("claude"), "vacuous rendering: {rendered}");
        assert!(
            !rendered.contains("s3cr3t-value"),
            "error rendering leaked the rejected value: {rendered}"
        );
        match err {
            RuntimeError::InvalidBaseUrl { name, source } => {
                assert_eq!(name, "claude");
                assert_eq!(source, url::ParseError::InvalidPort);
            }
            other => panic!("expected InvalidBaseUrl, got {other:?}"),
        }
    }

    /// PART 2: LOSSLESS argv, proved by driving the REAL reassembler
    /// (`SpawnRequest::from_profile`) against a REAL seeded `RunDir` — re-implementing the concat
    /// here would only prove the same expression can be written twice.
    #[tokio::test]
    async fn argv_round_trips_element_for_element_through_spawn_request() {
        let base = std::env::temp_dir();
        let base = base.to_str().expect("temp dir must be utf8");
        let run_id = format!(
            "hylla-runtime-routes-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock after epoch")
                .as_nanos()
        );
        let dir = RunDir::new(base, run_id)
            .seed()
            .await
            .expect("seed run dir");

        let row = declared();
        let profile = to_harness_profile(&row).expect("declared row lowers");
        let request = SpawnRequest::from_profile(&profile, &dir);

        assert_eq!(request.argv, row.argv);
        assert_eq!(
            request.argv.len(),
            3,
            "embedded space must stay ONE element"
        );
    }

    /// PART 3.1: `output_mode` selects the real stdout parser (`parser_for_mode`), so a wrong arm
    /// silently misparses agent output. All three declared tokens asserted.
    #[test]
    fn output_mode_maps_every_declared_token() {
        for (declared_mode, expected) in [
            (DeclaredOutputMode::Json, OutputMode::ClaudeJson),
            (DeclaredOutputMode::Jsonl, OutputMode::CodexJsonl),
            (DeclaredOutputMode::Text, OutputMode::Text),
        ] {
            let mut row = declared();
            row.output_mode = declared_mode;
            let profile = to_harness_profile(&row).expect("row lowers");
            assert_eq!(profile.output_mode, expected);
        }
    }

    /// PART 3.2: settings expresses only two auth tokens, so `AuthMode::None` is NEVER
    /// synthesized here — it is unreachable from a declaration, not silently defaulted.
    #[test]
    fn auth_mode_maps_both_representable_arms() {
        let mut sub = declared();
        sub.api_auth_mode = ApiAuthMode::Subscription;
        assert_eq!(
            to_harness_profile(&sub).expect("row lowers").api.auth_mode,
            AuthMode::Subscription
        );

        let mut key = declared();
        key.api_auth_mode = ApiAuthMode::ApiKey;
        key.api_key_env_var = Some("ANTHROPIC_API_KEY".to_string());
        assert_eq!(
            to_harness_profile(&key).expect("row lowers").api.auth_mode,
            AuthMode::ApiKey
        );
    }

    /// PART 3.3: absent `key_env_var` lowers to `""`, and `validate()` REJECTS that under
    /// api-key auth — absence can never masquerade as a declared key.
    #[test]
    fn absent_key_env_var_is_empty_and_rejected_under_api_key_auth() {
        let sub = declared();
        assert_eq!(
            to_harness_profile(&sub)
                .expect("row lowers")
                .api
                .key_env_var,
            ""
        );

        let mut key = declared();
        key.api_auth_mode = ApiAuthMode::ApiKey;
        key.api_key_env_var = None;
        match to_harness_profile(&key).expect_err("api_key + empty must fail") {
            RuntimeError::Profile(HarnessProfileError::MissingKeyEnvVar) => {}
            other => panic!("expected MissingKeyEnvVar, got {other:?}"),
        }
    }

    /// PART 3.4: absent `mcp_seed` lowers to JSON `Null`, which the adapters hard-fail as
    /// `AdapterError::MissingMcpSeed`. Fabricating a seed here would be compiled-in isolation
    /// policy (HYLLA.md §1) — the null is the DECLARED absence, surfaced.
    #[test]
    fn absent_mcp_seed_lowers_to_json_null() {
        let profile = to_harness_profile(&declared()).expect("row lowers");
        assert!(profile.config_seed.mcp_seed.is_null());
    }

    /// The shipped sealed projection, resolved from the crate manifest so the test is
    /// cwd-independent (nextest gives no cwd guarantee).
    fn enrichment_toml() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/lagom/enrichment.toml")
    }

    /// THE ORACLE: the sealed ceiling actually reaches the caller. `Drop` is neither the serde
    /// default nor `Policy::default()`/`passthrough()`, so any implementation that parses nothing,
    /// or defaults, reads `Keep` and fails here — the allowlist degrading to open is the whole
    /// hazard the load exists to prevent.
    ///
    /// `Presence` is not nameable in this crate (only `Policy` crosses via `hylla-harness`), so
    /// the two presences are taken from the constructors that define them.
    #[test]
    fn sealed_base_policy_loads_drop_and_keeps_the_five_declared_tools() {
        let drop = Policy::sealed().default_presence;
        let keep = Policy::passthrough().default_presence;
        // Positive control: the two presences are distinct, so the assertions below cannot pass
        // by the constructors collapsing onto one value.
        assert_ne!(drop, keep, "sealed and passthrough presences must differ");

        let policy = load_base_policy(enrichment_toml()).expect("shipped projection loads");

        assert_eq!(policy.default_presence, drop);
        // The ceiling SET, not a subset: a sixth keep tool added to the shipped projection is a
        // WIDENING of the shipped authority boundary, and the per-key lookups below cannot see it.
        assert_eq!(policy.tools.len(), 5, "shipped ceiling changed size");
        for tool in [
            "hylla_enrichment_context",
            "hylla_submit_summary",
            "hylla_enrichment_ready",
            "hylla_search",
            "hylla_node_full",
        ] {
            let declared_tool = policy
                .tools
                .get(tool)
                .unwrap_or_else(|| panic!("{tool} missing from the loaded ceiling"));
            assert_eq!(declared_tool.presence, Some(keep), "{tool}");
        }
    }

    /// THE ORACLE: a projection that PARSES but leaves the default presence at `Keep` is an open
    /// ceiling, and is refused by name. Three shapes reach it — zero bytes, comments only, and a
    /// document declaring a tool but no default — all VALID TOML, all lowering to passthrough, so
    /// a truncated or half-written projection can never become the authority boundary.
    ///
    /// The control arm is the shipped sealed projection, which must still load: a refusal that
    /// fires on everything would pass the negative half vacuously.
    #[test]
    fn an_open_base_projection_is_refused_by_name_never_installed_as_the_ceiling() {
        let sealed = Policy::sealed().default_presence;
        let dir = tempfile::tempdir().expect("temp dir");

        // Control: the shipped projection is still accepted and still sealed.
        let shipped = load_base_policy(enrichment_toml()).expect("shipped projection loads");
        assert_eq!(shipped.default_presence, sealed);

        for (name, body) in [
            ("zero-byte.toml", ""),
            ("comment-only.toml", "# nothing declared here\n"),
            (
                "no-default-presence.toml",
                "[tools.hylla_search]\npresence = \"keep\"\n",
            ),
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, body).expect("write projection");

            let err = load_base_policy(&path).expect_err("an open ceiling must refuse");

            let rendered = format!("{err}");
            assert!(
                rendered.contains(name),
                "refusal omits the path: {rendered}"
            );
            assert!(
                rendered.contains("open") || rendered.contains("unsealed"),
                "refusal does not say the ceiling is open: {rendered}"
            );
            match err {
                RuntimeError::UnsealedBasePolicy { path: named } => assert_eq!(named, path),
                other => panic!("expected UnsealedBasePolicy for {name}, got {other:?}"),
            }
        }
    }

    /// GUARD: an unreadable projection is a typed refusal naming the PATH, never an empty or
    /// default `Policy` — a silently-empty ceiling under `Keep` is an OPEN sandbox.
    #[test]
    fn missing_projection_is_a_typed_refusal_naming_the_path() {
        let missing = Path::new(env!("CARGO_MANIFEST_DIR")).join("packaging/lagom/no-such.toml");

        let err = load_base_policy(&missing).expect_err("absent projection must refuse");

        let rendered = format!("{err}");
        assert!(
            rendered.contains("no-such.toml"),
            "refusal does not name the path: {rendered}"
        );
        match err {
            RuntimeError::Policy(lagom_config::ConfigError::Io { path, .. }) => {
                assert_eq!(path, missing);
            }
            other => panic!("expected Policy(Io), got {other:?}"),
        }
    }
}
