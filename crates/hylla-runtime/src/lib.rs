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

/// Admission: will Hylla accept this declaration, and with what authority.
///
/// Owns the pre-run gate — declared lagom policy loaded via `lagom_config::load` (NEVER raw
/// `toml`, which fail-opens a sealed allowlist), trust check, and refusal when a declared
/// guarantee is unenforceable on the target adapter. Enforces the declaration; states none.
pub mod admission {}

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
pub mod run {}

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
