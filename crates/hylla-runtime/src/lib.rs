//! Wiring layer: DECLARED definitions in `settings.db` → an executable run.
//!
//! # Why a separate crate
//!
//! `hylla-harness` refuses a `hylla-settings` dependency by **layering ruling**, not by compile
//! constraint: `Cargo.toml:3-4` ("no hylla-settings dep — typed serde boundary instead") and
//! `settings_boundary.rs:1-33`. `hylla-settings` carries no `hylla-harness` edge, so that
//! dependency WOULD compile — the ban is architectural. That boundary names a caller "sitting
//! above both" that reads the declaration and injects it downward. This crate is that caller,
//! and it is the only place the four seams (`hylla-settings`, `hylla-harness`,
//! `hylla-workflow`, `hylla-audit`) are permitted to meet.
//!
//! Layering held here: this crate depends on those; none depends back. Compare the one-way
//! edges harness already documents (`hylla-harness/Cargo.toml:22` `lagom-core`, :33
//! `hylla-workflow`).
//!
//! # HARDCODE NOTHING (HYLLA.md §1, supreme)
//!
//! Every module below RESOLVES and ENFORCES a user declaration; none may embed one. No workflow,
//! route, fusion, judge, hook, isolation policy, or failure taxonomy may be compiled in. `judge`
//! and `fusion` are shipped DEFINITIONS composed from the seven `hylla_workflow::def::Node`
//! variants — never primitives, never a match arm here. A missing or malformed declaration is a
//! typed [`RuntimeError`] surfacing the real cause upward; never a default, never a fallback.

pub mod admission;

/// Upstream: the LIVE `tools/list` probe supplying a route's real tool definitions.
///
/// Owns the only production `ToolDef` producer. The in-process MCP registry cannot serve here —
/// it carries no input schema, and a schema-less definition loses its argument pins to a printed
/// gap rather than a refusal.
pub mod upstream;

/// Routes: declared agent kind → the harness tuple that runs it.
///
/// Owns resolution of `hylla_workflow::def::Node::Agent` kinds against `settings.db` harness
/// profiles, producing `hylla_harness::AgentRoute`s. The named D2.5 gap: engine and spawner both
/// exist, nothing maps between them. Unknown kind = fail loud, never a default route.
pub mod routes;

/// Run: compose the resolved pieces and execute.
///
/// Owns assembly of `hylla_workflow::Engine` + `hylla_harness::WorkflowAgentSpawner` + the
/// `hylla_audit` lifecycle into one entry point — the assembly site the engine has never had.
/// Wiring only, so a workflow's shape stays entirely in the user's definition.
pub mod run {
    use hylla_config::providers::{EnvVarName, resolve_secret_from_env};
    use hylla_harness::{AuthMode, HarnessProfile};

    use crate::RuntimeError;

    /// Declaration-site label for a NAME that came from a `settings.db` harness row rather than
    /// the config cascade. Not an env-var name and never resolved — it only tells an operator
    /// WHERE the rejected declaration lives, and it must stay inside the canonical config-key
    /// domain or [`EnvVarName::parse`] replaces it wholesale.
    const DECLARED_BY: &str = "harness_profile";

    /// Injects the DECLARED api-key variable's value into a LOCAL CLONE, at spawn time.
    ///
    /// WHY A CLONE: the value must reach `profile.env` for the adapter's api-key gate and reach
    /// nothing else. A settings-sourced row carries an EMPTY `env` because DL-164 refuses a
    /// declared VALUE at persist; resolving onto a caller-owned clone keeps that refusal intact —
    /// the resolved map is spawn-scoped and no write path can see it.
    ///
    /// WHY HERE: `hylla-harness` may read neither `hylla-settings` (layering ruling) nor the
    /// process environment (`xtask env-guard`), so the caller sitting above both owns the join.
    ///
    /// HARDCODES NOTHING: the variable NAME is whatever `api.key_env_var` declares. A
    /// non-api-key profile is returned unchanged — synthesizing a key for it would invent auth
    /// the user did not declare.
    ///
    /// # Errors
    /// [`RuntimeError::Config`] carrying `InvalidProviderKeyEnvVar` when the declared NAME is
    /// name-shaped-but-refused, or `SecretEnvVarUnset` naming the variable when the environment
    /// holds nothing usable — distinct from the adapter's own absent-value refusal, so the two
    /// absences never collapse.
    pub fn with_resolved_api_key(profile: &HarnessProfile) -> Result<HarnessProfile, RuntimeError> {
        let mut resolved = profile.clone();
        if resolved.api.auth_mode != AuthMode::ApiKey {
            return Ok(resolved);
        }
        let var = EnvVarName::parse(DECLARED_BY, resolved.api.key_env_var.clone())?;
        let value = resolve_secret_from_env(&var)?;
        resolved.env.insert(var.as_str().to_owned(), value);
        Ok(resolved)
    }

    #[cfg(test)]
    mod tests {
        use hylla_harness::{HarnessKind, RunDir, adapter_for};
        use hylla_settings::SettingsDb;
        use serde_json::json;

        /// Synthetic NAME + VALUE. The name is DECLARED by the row, never compiled into
        /// production; the value is shaped so no real credential can be confused for it.
        const VAR: &str = "D25_CRED_TEST_KEY";
        const VALUE: &str = "synthetic-not-a-real-key-d25cred";

        /// A real on-disk `settings.db` row, api-key auth, seeded `mcp_seed` so the omp
        /// isolation gate cannot mask the auth refusal being observed.
        async fn settings_sourced_api_key_profile(
            db: &SettingsDb,
        ) -> hylla_harness::HarnessProfile {
            db.seed_default_harness_profiles()
                .await
                .expect("seed defaults");
            let mut row = db
                .harness_get("omp")
                .await
                .expect("read omp row")
                .expect("omp default ships");
            row.api_key_env_var = Some(VAR.to_string());
            row.mcp_seed = Some(json!({ "mcpServers": {} }));
            db.harness_upsert(&row).await.expect("row carries no value");
            let stored = db
                .harness_get("omp")
                .await
                .expect("re-read omp row")
                .expect("omp row persists");
            assert!(stored.env.is_empty(), "DL-164: settings.db stores no value");
            crate::routes::to_harness_profile(&stored).expect("row lowers")
        }

        async fn seeded_run() -> hylla_harness::SeededRunDir {
            let base = std::env::temp_dir();
            let base = base.to_str().expect("temp dir must be utf8");
            RunDir::new(base, format!("d25-cred-{}", uuid::Uuid::new_v4()))
                .seed()
                .await
                .expect("seed run dir")
        }

        /// REPRODUCTION: the refusal is a NEVER-READ failure, not a missing-secret one — the
        /// variable is SET in this process and the unresolved profile still refuses.
        #[tokio::test]
        async fn unresolved_api_key_profile_refuses_even_with_the_variable_set() {
            // SAFETY: nextest runs each test in its own process, so no other test observes this.
            unsafe { std::env::set_var(VAR, VALUE) };
            let db = SettingsDb::open_in_memory().await.expect("open settings");
            let profile = settings_sourced_api_key_profile(&db).await;
            let run = seeded_run().await;

            let err = adapter_for(HarnessKind::Omp)
                .prepare(&profile, &run, "task")
                .expect_err("unresolved profile cannot authenticate");

            assert!(
                matches!(
                    err,
                    hylla_harness::AdapterError::MissingApiKeyValue { ref env_var } if env_var == VAR
                ),
                "expected MissingApiKeyValue naming {VAR}, got {err:?}"
            );
        }

        /// ORACLE: the same settings-sourced row spawns once the declared variable is resolved,
        /// and the value reaches `profile.env` without ever entering `settings.db` — proved
        /// against the RAW database bytes, not against the read-back row.
        #[tokio::test]
        async fn resolved_api_key_profile_spawns_and_settings_db_holds_no_value() {
            // SAFETY: nextest runs each test in its own process.
            unsafe { std::env::set_var(VAR, VALUE) };
            let dir = tempfile::tempdir().expect("temp dir");
            let path = dir.path().join("settings.db");
            let path = path.to_str().expect("temp path is utf8").to_owned();
            let db = SettingsDb::open(path.as_str())
                .await
                .expect("open settings.db");
            let profile = settings_sourced_api_key_profile(&db).await;
            let run = seeded_run().await;

            let resolved =
                super::with_resolved_api_key(&profile).expect("declared variable resolves");
            let prepared = adapter_for(HarnessKind::Omp)
                .prepare(&resolved, &run, "task")
                .expect("resolved profile spawns");

            assert_eq!(resolved.env.get(VAR).map(String::as_str), Some(VALUE));
            assert!(!prepared.request.argv.is_empty(), "argv is well formed");
            // Renderings of the profile and the spawn request must stay value-free.
            let rendered = format!("{resolved:?} {:?}", prepared.request);
            assert!(rendered.contains(VAR), "vacuous rendering: {rendered}");
            assert!(!rendered.contains(VALUE), "value leaked: {rendered}");

            drop(db);
            let bytes = std::fs::read(&path).expect("read raw settings.db");
            assert!(
                !bytes
                    .windows(VALUE.len())
                    .any(|window| window == VALUE.as_bytes()),
                "resolved value found in raw settings.db bytes"
            );
            assert!(
                bytes
                    .windows(VAR.len())
                    .any(|window| window == VAR.as_bytes()),
                "positive control: the declared NAME must be present on disk"
            );
        }

        /// NEGATIVE CONTROL: an absent variable is a DISTINCT loud failure naming the variable,
        /// never the adapter's own `MissingApiKeyValue` and never a silent proceed.
        #[tokio::test]
        async fn unset_variable_fails_loud_and_distinct_from_the_adapter_refusal() {
            // SAFETY: nextest runs each test in its own process.
            unsafe { std::env::remove_var(VAR) };
            let db = SettingsDb::open_in_memory().await.expect("open settings");
            let profile = settings_sourced_api_key_profile(&db).await;

            let err = super::with_resolved_api_key(&profile)
                .expect_err("an unset declared variable must refuse");

            match err {
                crate::RuntimeError::Config(hylla_config::ConfigError::SecretEnvVarUnset {
                    ref var,
                }) => assert_eq!(var, VAR),
                other => panic!("expected SecretEnvVarUnset naming {VAR}, got {other:?}"),
            }
        }

        /// A subscription profile is returned UNCHANGED: resolution never invents auth the user
        /// did not declare, and never reads an environment the declaration did not name.
        #[tokio::test]
        async fn subscription_profile_is_returned_without_an_injected_env() {
            let db = SettingsDb::open_in_memory().await.expect("open settings");
            db.seed_default_harness_profiles()
                .await
                .expect("seed defaults");
            let row = db
                .harness_get("claude")
                .await
                .expect("read claude row")
                .expect("claude default ships");
            let profile = crate::routes::to_harness_profile(&row).expect("row lowers");

            let resolved =
                super::with_resolved_api_key(&profile).expect("subscription needs no secret");

            assert!(resolved.env.is_empty(), "no env synthesized: {resolved:?}");
        }
    }
}

/// Typed failure of resolving a declaration into a run.
///
/// Transparent-only: each variant carries the ORIGINATING crate's error unchanged so callers
/// branch on the real cause (§8) instead of a re-worded string. Adding a variant that describes
/// a *policy* outcome rather than a *mechanism* failure would breach §1.
#[derive(Debug, thiserror::Error)]
pub enum RuntimeError {
    /// Reading the persisted declaration (workflow def, harness tuple, prompt) failed.
    #[error(transparent)]
    Settings(#[from] hylla_settings::SettingsError),
    /// Spawning a declared agent route through the harness failed.
    #[error(transparent)]
    Spawn(#[from] hylla_harness::WorkflowSpawnError),
    /// Executing the declared DAG failed.
    #[error(transparent)]
    Engine(#[from] hylla_workflow::EngineError),
    /// Recording the run's tool-call lifecycle to `audit.db` failed (§14.5).
    #[error(transparent)]
    Audit(#[from] hylla_audit::AuditError),
    /// Loading the declared lagom MCP policy failed. Never fall back to a raw `toml` parse —
    /// that silently coerces a sealed allowlist to passthrough (DEPENDENCIES.md:193).
    #[error(transparent)]
    Policy(#[from] lagom_config::ConfigError),
    /// A declared harness tuple failed the harness's own structural `validate()`.
    #[error(transparent)]
    Profile(#[from] hylla_harness::HarnessProfileError),
    /// Resolving a DECLARED secret variable NAME through the sole env reader failed — the name
    /// was refused, or the environment holds nothing usable under it. Carries the NAME only.
    #[error(transparent)]
    Config(#[from] hylla_config::ConfigError),
    /// The loaded lagom base projection is an OPEN ceiling: its default presence keeps every tool
    /// it does not name. A zero-byte, comment-only, or default-presence-less document is VALID
    /// TOML that lowers to exactly that, so a truncated or half-written projection would otherwise
    /// install passthrough as the authority boundary an overlay may only narrow — and there is
    /// nothing to narrow. Carries the PATH only; a projection body may pin secrets.
    #[error(
        "lagom base projection {path:?} is unsealed: its default presence leaves the ceiling open"
    )]
    UnsealedBasePolicy {
        /// Projection that was loaded — a path, never its content.
        path: std::path::PathBuf,
    },
    /// A route's declared `kind` names no harness adapter this build ships. Never substituted: an
    /// agent spawned through the wrong harness runs its declaration under a contract it was not
    /// written against. Carries the route key and the vocabulary LABEL — neither is caller content.
    #[error("route {agent_type:?}: no harness adapter for declared kind {kind:?}")]
    UnknownHarnessKind {
        /// `agent_routes` primary key of the offending declaration.
        agent_type: String,
        /// The declared harness label this build has no adapter for.
        kind: String,
    },
    /// A route's `profile_name` resolves to no `harness_profiles` row. The foreign key refuses a
    /// dangling name at WRITE, so this is the read-side guard against a row lowered against a
    /// different database — a substituted profile would spawn the wrong argv under the right key.
    #[error("route {agent_type:?}: harness profile {profile_name:?} is not declared")]
    UnknownProfile {
        /// `agent_routes` primary key of the offending declaration.
        agent_type: String,
        /// The `harness_profiles` key that resolved to nothing — a row key, not user content.
        profile_name: String,
    },
    /// A persisted route has no caller-supplied [`crate::routes::SpawnInputs`]. The six spawn-scoped
    /// fields are deliberately absent from the row, so a route resolved without them could only be
    /// completed by synthesizing prompt text, identity and credentials — compiled-in policy §1
    /// forbids, and a silently half-populated route would spawn an agent under a declaration nobody
    /// wrote. Carries the route key, which is a row key and not caller content.
    #[error("route {agent_type:?}: no spawn inputs supplied for the declared route")]
    MissingSpawnInputs {
        /// `agent_routes` primary key the caller supplied nothing for.
        agent_type: String,
    },
    /// Declared `argv` was empty — no program to exec, so no split can be produced.
    #[error("harness profile {name:?}: declared argv is empty")]
    EmptyArgv {
        /// Settings primary key of the offending declaration.
        name: String,
    },
    /// Declared `api_base_url` is not a URL. The REJECTED VALUE IS NEVER CARRIED: a base URL may
    /// legally embed credentials (`https://user:pass@host`), so echoing it through `Display`/
    /// `Debug` leaks a secret — the DL-169 class D2-α closed by naming VARIABLES, never values.
    /// `url::ParseError` describes the structural fault only, so it is safe as `#[source]`.
    #[error("harness profile {name:?}: api_base_url is not a valid URL")]
    InvalidBaseUrl {
        /// Settings primary key of the offending declaration — a row key, not user content.
        name: String,
        /// `url`'s own typed parse fault; callers branch on it, never on a string.
        #[source]
        source: url::ParseError,
    },
    /// Probing a declared upstream for its live tool definitions failed. Carries the declared
    /// PROGRAM only — never `env`, whose values are secrets (DL-164) — plus the typed stage that
    /// broke, so an operator sees whether the server was missing, silent, or malformed.
    #[error("upstream probe {command:?} failed")]
    UpstreamProbe {
        /// The declared executable that was probed. `argv` is stored as declared and never
        /// content-screened (DL-289), so the program name is safe to render.
        command: String,
        /// The mechanism stage that failed; callers branch on it, never on a message.
        #[source]
        fault: crate::upstream::UpstreamProbeFault,
    },
}

impl RuntimeError {
    /// Attach the declared program to a probe fault.
    fn probe(
        upstream: &hylla_harness::UpstreamCommand,
        fault: crate::upstream::UpstreamProbeFault,
    ) -> Self {
        Self::UpstreamProbe {
            command: upstream.command.clone(),
            fault,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Error must cross task/thread boundaries (engine runs on tokio) and be usable as a source.
    #[test]
    fn runtime_error_is_send_sync_static() {
        fn assert_bounds<E: std::error::Error + Send + Sync + 'static>() {}
        assert_bounds::<RuntimeError>();
    }
}
