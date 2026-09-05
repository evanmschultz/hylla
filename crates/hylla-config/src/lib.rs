//! Layered, fail-loud configuration for Hylla — the ONLY crate that reads
//! `std::env` or config files.
//!
//! Every other crate that needs a configuration value goes through a
//! [`Cascade`] built here, never `std::env::var`/`std::fs::read` directly.
//! Centralizing the read means:
//!
//! - Precedence is uniform everywhere: built-in defaults < a TOML file <
//!   the process environment (most-specific-wins), and every resolved
//!   value keeps [`Provenance`] recording which layer set it.
//! - A required key that is missing from every layer is a typed
//!   [`ConfigError::MissingKey`], never a silently-assumed default — Hylla
//!   fails loud rather than running with a guessed value.
//! - Per-model analogy thresholds ([`ThresholdTable`]) are read from one
//!   place, so nobody accidentally hardcodes a universal constant
//!   (§1.1.25 PER-MODEL THRESHOLDS is a hard product invariant: different
//!   embedding/judge models have different score distributions).

pub mod batch_budget;
pub mod cascade;
pub mod data_dir;
pub mod git_identity;
pub mod ingest;
pub mod layered;
pub mod layers;
pub mod log_directive;
pub mod models;
pub mod pdf_gate;
pub mod prompts;
pub mod provenance;
pub mod providers;
pub mod thresholds;
pub mod weights;

pub use batch_budget::{EMBED_BATCH_DEFAULTS_TOML, resolve_max_batch_tokens};
pub use cascade::Cascade;
pub use data_dir::{DataDirs, HYLLA_APP_ID, PathProvenance, ResolvedPath, resolve_data_dirs};
pub use git_identity::{COMMIT_EMAIL_KEY, COMMIT_NAME_KEY, GitIdentity, resolve_git_identity};
pub use ingest::{INGEST_DEFAULTS_TOML, resolve_file_root_kinds};
pub use layered::resolve_layered;
pub use layers::{Layer, PinnedLeaf};
pub use log_directive::{RUST_LOG, resolve_log_directive};
pub use models::{
    AlgoModelSetting, FallbackPolicy, ModelEntry, ReasoningEffort, resolve_algo_model,
};
pub use pdf_gate::{PDF_GATE_DEFAULTS_TOML, PdfGateCaps, resolve_pdf_gate_caps};
pub use prompts::{
    NodeType, PROMPT_TAXONOMY_DEFAULTS_TOML, RequiredPrompt, resolve_declared_node_types,
    resolve_node_type,
};
pub use provenance::{Provenance, Resolved};
pub use providers::{
    EnvVarName, ProviderAuthMode, ProviderBaseUrl, ProviderConfig, ProviderModelRoute, ProviderRef,
    ResolvedProviderModel, WireModel, resolve_provider, resolve_provider_model,
    resolve_secret_from_env, split_provider_model,
};
pub use thresholds::{ModelThresholds, ThresholdTable};
pub use weights::{WEIGHTS_DEFAULTS_TOML, WeightsConfig, resolve_weights_config};

use std::path::PathBuf;

use camino::Utf8PathBuf;
use thiserror::Error;

/// Every way config resolution can fail.
///
/// All variants are typed and loud on purpose — callers branch on the
/// variant, never on a formatted message, and none of them represent a
/// silently-assumed default.
#[derive(Debug, Error)]
pub enum ConfigError {
    /// A required dotted key was not present in any layer of the cascade.
    #[error("required config key `{0}` was not set in any layer (no silent default)")]
    MissingKey(String),

    /// A per-model threshold lookup found no entry for the given model id.
    #[error(
        "no thresholds configured for model `{0}` (per-model thresholds are required, \
         there is no universal fallback)"
    )]
    MissingModelThresholds(String),

    /// A config file could not be read from disk.
    #[error("failed to read config file {path}")]
    ReadFile {
        path: Utf8PathBuf,
        #[source]
        source: std::io::Error,
    },

    /// A config file (or the built-in defaults string) was not valid TOML.
    #[error("failed to parse TOML in {path}")]
    ParseToml {
        path: Utf8PathBuf,
        #[source]
        source: toml::de::Error,
    },

    /// A resolved raw TOML value could not be deserialized into the type
    /// the caller requested.
    #[error("failed to deserialize config key `{key}` into the requested type")]
    Deserialize {
        key: String,
        #[source]
        source: toml::de::Error,
    },

    /// No explicit `data_dir` / fed base was given and the platform exposes
    /// no user data directory ([`dirs::data_dir`] returned `None`) — there
    /// is no safe location to guess, so this fails loud.
    #[error(
        "no platform data directory available; set HYLLA_DATA_DIR or feed a base dir \
         (no silent default)"
    )]
    NoPlatformDataDir,

    /// The platform data directory contained non-UTF-8 bytes; Hylla paths
    /// are UTF-8 (`camino`) end to end, so this is a loud error rather than
    /// a lossy conversion.
    #[error("platform data directory path is not valid UTF-8: {path:?}")]
    NonUtf8Path { path: PathBuf },

    /// A fed base directory had no final path component (e.g. a bare root),
    /// so no usable data-dir leaf could be derived.
    #[error("fed base directory `{0}` has no final path component")]
    EmptyFedBase(Utf8PathBuf),

    /// A path-valued cascade key resolved to an empty or whitespace-only
    /// string. Accepting it verbatim would resurrect cwd-relative writes
    /// (`data_dir`) or open a private anonymous temp db (`storage.db_path`)
    /// under FALSE provenance — a silent zero-persistence footgun, so it
    /// fails loud instead of being used.
    #[error("config key `{key}` resolved to an empty/whitespace-only path (no silent default)")]
    EmptyPathValue { key: String },

    /// A PDF-gate cap resolved to a non-positive integer. Caps are ALWAYS ON
    /// (SPEC §1.1.22 NO SILENT CAPS): there is no `0 = unlimited` semantics,
    /// so a zero/negative value is a loud typed error naming the exact cap
    /// and the offending value rather than a silently-disabled ceiling.
    #[error(
        "PDF-gate cap `{key}` must be a positive integer (caps are always on; \
         got {value}, there is no `0 = unlimited`)"
    )]
    InvalidCap { key: String, value: i64 },

    /// A declared inventory list resolved to an EMPTY array. An empty
    /// inventory matches nothing, so every consumer reads it as "no entries
    /// apply" — indistinguishable from an absent limit (§1.1.22 NO SILENT
    /// CAPS). Disabling an inventory must be an explicit code change, never a
    /// stray empty list in a config file.
    #[error(
        "config key `{key}` resolved to an empty list; an empty inventory silently \
         matches nothing (no `[] = disabled`)"
    )]
    EmptyInventory { key: String },

    /// A weighted-graph tuning parameter (blend weight, UCB coefficient, or
    /// activation decay half-life/floor) resolved to a value outside its
    /// valid domain — e.g. a negative half-life, a floor outside
    /// `[0.0, 1.0]`, a NaN/±∞. These keys are GLOBAL (DL-33 OQ7), so this is
    /// a corpus-wide misconfiguration, never a per-model one. Fail-loud:
    /// never silently clamped or default-coerced (§1.1.22). `domain` is the
    /// single-sourced valid-range string from the offending key's check.
    #[error(
        "weights config key `{key}` = {value} is outside its valid domain ({domain}); \
         no silent clamp"
    )]
    WeightOutOfDomain {
        key: String,
        value: f64,
        domain: &'static str,
    },

    /// The git commit identity was PARTIALLY configured — exactly one of
    /// `gdd.commit_name` / `gdd.commit_email` was set. The GDD-commit signature
    /// needs BOTH halves; a lone half would leave `commit_as` to guess the
    /// other, which is exactly the ambient-gitconfig read the isolation model
    /// forbids (HYLLA.md §14.1). Fail loud: set both or neither.
    #[error(
        "git commit identity is partially configured: `{present}` is set but `{missing}` is not \
         (both name and email are required together; no silent default)"
    )]
    PartialGitIdentity { present: String, missing: String },

    /// A git commit identity key was present but resolved to an empty/
    /// whitespace-only value. An empty name/email produces a garbage commit, so
    /// this is a loud typed error naming the offending key rather than a silent
    /// blank signature — unset BOTH keys to serve without a commit identity.
    #[error(
        "git commit identity key `{key}` resolved to an empty/whitespace-only value \
         (no silent default; unset both identity keys to serve without one)"
    )]
    EmptyIdentityValue { key: String },

    /// A `models.<algo_id>` entry is a BARE SCALAR — the pre-DL-41 shape. The
    /// value is now a TABLE (`.model`/`.reasoning_effort`/…, SPEC §7.7). A bare
    /// scalar is REJECTED rather than silently reinterpreted as `.model` so a
    /// stale config surfaces as a loud migrate-to-table error (§1.1.22 no silent
    /// coercion), naming the exact algorithm and keypath to fix.
    #[error(
        "config key `{keypath}` for algorithm `{algo_id}` is a bare scalar; the \
         `models.<algo_id>` value is now a table (set `{keypath}.model` etc.); no silent coercion"
    )]
    BareScalarModel { algo_id: String, keypath: String },

    /// A `models.<algo_id>.model` key was present but resolved to an empty/
    /// whitespace-only identifier. There is NO bundled algorithm-model default
    /// (§7.7), so a blank model is a loud typed error naming the algorithm, never
    /// a silently-guessed model.
    #[error(
        "model identifier `{keypath}` for algorithm `{algo_id}` resolved to an \
         empty/whitespace-only value (no bundled default; no silent coercion)"
    )]
    EmptyModelId { algo_id: String, keypath: String },

    /// A `models.<algo_id>.reasoning_effort` value is outside the normalized
    /// domain `low|medium|high|xhigh` (SPEC §7.7). Fail loud with the offending
    /// value rather than coercing to a default tier — the domain is closed and
    /// per-algo. Provider-CAPABILITY mismatch is a separate adapter-time check.
    #[error(
        "reasoning effort `{value}` for algorithm `{algo_id}` is not one of \
         low|medium|high|xhigh (no silent default)"
    )]
    UnsupportedEffort { algo_id: String, value: String },

    /// A `models.<algo_id>.max_input_tokens` cap resolved to a non-positive
    /// integer. Embedding caps are ALWAYS ON (§1.1.22): there is no
    /// `0 = unlimited`, so a zero/negative value is a loud typed error naming
    /// the algorithm and value.
    #[error(
        "embedding cap `models.{algo_id}.max_input_tokens` must be a positive integer \
         (caps are always on; got {value}, there is no `0 = unlimited`)"
    )]
    InvalidModelCap { algo_id: String, value: i64 },

    /// A `models.<algo_id>.embedding_dim` resolved OUTSIDE `1..=u32::MAX`.
    /// The vector index width is a hard, fixed dimensionality wired straight into
    /// the storage adapter as a [`NonZeroU32`](core::num::NonZeroU32)
    /// (`configure_embedding_dim`, `F32_BLOB(n)`), so a value ≤ 0 OR > `u32::MAX`
    /// is UNREPRESENTABLE downstream — accepting it would validate + persist +
    /// resolve a width that then panics/fails at `configure_embedding_dim` (S5).
    /// Rejected LOUD at the config boundary (both `validate` and
    /// `resolve_algo_model`), naming the algorithm, value, and the exact bound,
    /// rather than a silently-coerced/truncated default (§1.1.22 NO SILENT CAPS —
    /// the dim is a fixed parameter, never guessed or wrapped).
    #[error(
        "embedding dimension `models.{algo_id}.embedding_dim` must be in `1..=4294967295` \
         (u32 vector-index width; got {value}, no `0 = unset` and no value above u32::MAX)"
    )]
    InvalidEmbeddingDim { algo_id: String, value: i64 },

    /// An algorithm that MUST embed has no `models.<algo_id>.embedding_dim`
    /// configured. The field is syntactically optional at the cascade layer (a
    /// non-embedding algo has no vector width), so absence resolves to `None`;
    /// but wiring the storage vector index (SPEC §6.3.2.5, plan E4a) needs a
    /// concrete dimension, and a `None` silently read as some default width is
    /// exactly the guessed-parameter footgun the dim-as-parameter ruling
    /// (DL-88/89) forbids. Fail loud HERE via
    /// [`ModelEntry::require_embedding_dim`] rather than punting a
    /// wrong-width-index footgun downstream.
    #[error(
        "embedding algorithm `{algo_id}` has no `models.{algo_id}.embedding_dim` configured; \
         the vector index width is a required fixed parameter (no silent default width)"
    )]
    MissingEmbeddingDim { algo_id: String },

    /// A `models.<algo_id>.margin` safety buffer resolved to a NEGATIVE integer.
    /// The margin is subtracted from `max_input_tokens` to form the effective
    /// pre-flight cap (SPEC §6.3.2; plan Em1 "effective_cap = cap − configurable
    /// margin"); it is optional (absent = 0, no buffer) but a present value must
    /// be ≥ 0. A value ≥ the cap is NOT rejected here — that is a live-config
    /// choice the guard reports loud at embed time (every input `TooLong`), not
    /// a parse-time defect.
    #[error(
        "embedding margin `models.{algo_id}.margin` must be a non-negative integer \
         (got {value}; absent = no buffer)"
    )]
    InvalidModelMargin { algo_id: String, value: i64 },

    /// A `models.<algo_id>.fallback_policy` value is outside the domain
    /// `resummarize|split|reject` (SPEC §6.3.2 phase matrix). Fail loud rather
    /// than coercing; phase-VALIDITY (`resummarize` invalid for content) is the
    /// consuming phase's separate check.
    #[error(
        "fallback policy `{value}` for algorithm `{algo_id}` is not one of \
         resummarize|split|reject (no silent default)"
    )]
    UnsupportedFallbackPolicy { algo_id: String, value: String },

    /// An algorithm that MUST embed (its output is fed to the embedder) has no
    /// `models.<algo_id>.max_input_tokens` cap configured. The field is
    /// syntactically optional at the cascade layer (a non-embedding algo has no
    /// cap), so absence resolves to `None`; but the embedding pre-flight guard
    /// (SPEC §6.3.2) requires one, and a `None` treated as "no ceiling" is
    /// exactly the SILENT CAP §1.1.22 forbids. Fail loud HERE via
    /// [`ModelEntry::require_max_input_tokens`] rather than punting an
    /// uncapped-embedding footgun downstream.
    #[error(
        "embedding algorithm `{algo_id}` has no `models.{algo_id}.max_input_tokens` cap \
         configured; embedding caps are mandatory (§1.1.22 NO SILENT CAPS; there is no \
         uncapped-embedding mode)"
    )]
    MissingEmbeddingCap { algo_id: String },

    /// A `models.<algo_id>` write DTO ([`models::AlgoModelSetting`]) carried an
    /// algorithm id OUTSIDE the canonical keypath charset (lowercase ascii
    /// `[a-z0-9_]`, no `__`, non-empty). Such an id does NOT survive the
    /// env-layer projection round-trip: `to_layer_pairs` uppercases the id and
    /// the cascade reader lowercases + splits on `__`, so an UPPERCASE char or
    /// an embedded `__` flattens to a DIFFERENT keypath than
    /// [`models::resolve_algo_model`] reads — silently misrouting the setting
    /// (written to `models.foo__bar.*`, read from `models.foo.bar.*`; or
    /// written to `models.foo.*`, read from `models.Foo.*`). Rejected LOUD at
    /// the write boundary rather than persisted to a divergent key (§1.1.22 no
    /// silent misroute). `reason` names the specific charset violation.
    #[error(
        "algorithm id `{algo_id}` is not a canonical key segment ({reason}); \
         expected non-empty lowercase [a-z0-9_] with no `__` (no silent misroute)"
    )]
    InvalidAlgoId {
        algo_id: String,
        reason: &'static str,
    },

    /// A provider name cannot safely address one `[providers.<provider>]`
    /// table or survive the env nesting projection as one canonical segment.
    #[error(
        "provider id is not a canonical key segment ({reason}); \
         expected non-empty lowercase [a-z0-9_] with no `__` or trailing `_`"
    )]
    InvalidProviderId { reason: &'static str },

    /// A model setting is not a valid `<provider>/<wire-model>` route.
    #[error("provider-prefixed model is invalid: {reason}")]
    InvalidProviderModel { reason: &'static str },

    /// A provider base URL is not an absolute HTTP(S) endpoint shape.
    ///
    /// The rejected URL is deliberately omitted: malformed input may contain
    /// userinfo credentials, which must not leak through error `Debug`/`Display`.
    #[error("provider `{provider}` base_url is invalid: {reason}")]
    InvalidProviderBaseUrl {
        provider: String,
        reason: &'static str,
    },

    /// `auth_mode` is outside the closed `none|api_key` domain.
    #[error(
        "provider `{provider}` auth_mode is not one of none|api_key \
         (no silent auth default)"
    )]
    UnsupportedProviderAuthMode { provider: String },

    /// Authless providers must not name an unused secret source.
    #[error(
        "provider `{provider}` uses auth_mode `none` but sets key_env_var; \
         remove the key name rather than silently ignoring it"
    )]
    ProviderKeyEnvForbidden { provider: String },

    /// API-key providers require a secret-source name for the later adapter
    /// boundary; the value itself is deliberately not resolved here.
    #[error(
        "provider `{provider}` uses auth_mode `api_key` but has no key_env_var \
         (the environment-variable name is required)"
    )]
    ProviderKeyEnvRequired { provider: String },

    /// API-key environment-variable names use a canonical uppercase domain so
    /// later adapter construction cannot ambiguously reinterpret them.
    ///
    /// The rejected value is deliberately omitted: an operator may have pasted
    /// the secret value instead of its environment-variable name, and neither
    /// typed-error storage nor `Debug`/`Display` may retain it. `reason` is a
    /// closed value-free discriminant for that same reason.
    #[error("provider `{provider}` key_env_var {reason}")]
    InvalidProviderKeyEnvVar {
        provider: String,
        /// The single rule that fired, so the refusal is diagnosable without
        /// reciting every rule at an operator who broke one.
        reason: providers::EnvVarNameRefusal,
    },

    /// A declared required prompt entry named no expected registry key. An
    /// entry that resolves to something UNSTATED is indistinguishable from one
    /// mapped wrongly, so a coverage gate reading it back could only prove the
    /// pair reaches SOME registered template — never the right one. Loud here,
    /// naming the pair, rather than silently resolved.
    #[error(
        "required prompt entry for semantic kind `{kind}` action `{action}` declares no \
         expected registry key (an unstated expectation is ungradable)"
    )]
    MissingExpectedPromptKey { kind: String, action: String },

    /// One raw node kind was declared twice under `{key}`. The later entry would
    /// silently shadow the earlier, and neither is more specific than the other
    /// — an operator cannot see which one is live, so it fails loud instead.
    #[error("config key `{key}` declares raw node kind `{raw}` more than once (no silent shadow)")]
    DuplicateNodeType { key: String, raw: String },

    /// A DECLARED secret variable resolved to nothing usable at call time.
    ///
    /// Only the NAME is stored: the variable may hold a live credential, and a
    /// blank/absent read is equally undiagnosable from its value. Unset and
    /// not-unicode collapse here deliberately — both mean "export it".
    #[error(
        "environment variable `{var}` is unset or blank; export the secret it names \
         (its value is never logged, stored, or placed in an error)"
    )]
    SecretEnvVarUnset { var: String },

    /// A DECLARED non-secret environment variable held bytes that are not
    /// UTF-8.
    ///
    /// Only the NAME is rendered. The bytes are unprintable by definition and
    /// an operator who mistyped one variable may have pasted another, so a
    /// lossy echo would risk leaking a value that has no business in an error.
    /// Loud rather than read as unset: a PRESENT declaration that reads as
    /// absent hands the caller a silent default the operator never asked for.
    #[error(
        "environment variable `{var}` is set to bytes that are not valid UTF-8; \
         fix the declaration (its value is never rendered here)"
    )]
    NonUtf8EnvVar { var: String },
}

/// The ONE lock every env-touching test in this crate takes — readers as well
/// as writers, since a read concurrent with `set_var` is the race.
///
/// `std::env::set_var`/`remove_var` mutate process-global state shared by
/// every test in this lib binary, and a module-local mutex cannot exclude a
/// sibling module's test that locks a DIFFERENT static — so the lock has to
/// live above all of them for the exclusion to be real.
#[cfg(test)]
pub(crate) static ENV_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Takes [`ENV_MUTEX`], ignoring poisoning: every mutation goes through
/// [`RestoreVar`], so a panicking env test still leaves the environment as it
/// found it and a poisoned lock carries no corruption worth failing every
/// later test over.
#[cfg(test)]
pub(crate) fn lock_env() -> std::sync::MutexGuard<'static, ()> {
    ENV_MUTEX.lock().unwrap_or_else(|e| e.into_inner())
}

/// The ONLY place this crate mutates the process environment: one variable's
/// prior declaration, put back on drop so a panicking test cannot leak a
/// value into whichever test runs next.
///
/// `OsString`, not `String`: an ambient non-UTF-8 value must survive a test
/// that reads one deliberately as an error.
///
/// Callers hold [`lock_env`] for the guard's whole lifetime — that is the
/// caller-supplied synchronization edition 2024 makes `set_var`/`remove_var`
/// `unsafe` to demand, and it is what the SAFETY comments below rest on.
#[cfg(test)]
pub(crate) struct RestoreVar {
    key: &'static str,
    prior: Option<std::ffi::OsString>,
}

#[cfg(test)]
impl RestoreVar {
    /// Records the current declaration without changing it.
    pub(crate) fn capture(key: &'static str) -> Self {
        Self {
            key,
            prior: std::env::var_os(key),
        }
    }

    /// Captures, then sets — the shape a test wants when it declares a value.
    pub(crate) fn set(key: &'static str, value: impl AsRef<std::ffi::OsStr>) -> Self {
        let guard = Self::capture(key);
        guard.overwrite(value);
        guard
    }

    /// Captures, then unsets — for a test whose subject is absence.
    pub(crate) fn unset(key: &'static str) -> Self {
        let guard = Self::capture(key);
        guard.clear();
        guard
    }

    /// Re-declares while the guard lives, for a test walking several values of
    /// one variable; the capture from construction still governs restoration.
    pub(crate) fn overwrite(&self, value: impl AsRef<std::ffi::OsStr>) {
        // SAFETY: the caller holds `lock_env`, so this crate has no concurrent
        // env access; see the type docs.
        unsafe { std::env::set_var(self.key, value) };
    }

    /// Unsets while the guard lives; restoration is still from construction.
    pub(crate) fn clear(&self) {
        // SAFETY: as in `overwrite`.
        unsafe { std::env::remove_var(self.key) };
    }
}

#[cfg(test)]
impl Drop for RestoreVar {
    fn drop(&mut self) {
        // SAFETY: as in `RestoreVar::overwrite`.
        unsafe {
            match self.prior.take() {
                Some(prior) => std::env::set_var(self.key, prior),
                None => std::env::remove_var(self.key),
            }
        }
    }
}

#[cfg(test)]
mod error_render_tests {
    use super::*;

    /// A name refused for LENGTH used to be told its character class was wrong, so
    /// the ceiling must reach the operator — and it must come FROM the constant, or
    /// raising `MAX_LEN` silently starts quoting a number that no longer applies.
    #[test]
    fn length_refusal_names_the_derived_ceiling_and_never_the_rejected_name() {
        let name = "A".repeat(providers::EnvVarName::MAX_LEN + 32);
        let err = providers::EnvVarName::parse("claude_code", name.clone())
            .expect_err("a name past the ceiling is refused");

        for rendered in [
            format!("{err}"),
            format!("{err:#}"),
            format!("{err:?}"),
            format!("{err:#?}"),
        ] {
            assert!(
                rendered.contains("claude_code"),
                "the declaration must be named: {rendered}"
            );
            assert!(
                !rendered.contains(&name),
                "the rejected string may be the secret: {rendered}"
            );
        }

        let display = format!("{err}");
        assert!(
            display.contains(&providers::EnvVarName::MAX_LEN.to_string()),
            "the ceiling must be readable: {display}"
        );
        assert!(
            display.contains("bytes"),
            "the ceiling must read as a length, not a bare number: {display}"
        );
    }
}

/// Locks the two claims the `unsafe` env blocks rest on, over this crate's own
/// sources: nothing but [`RestoreVar`] mutates the environment, and no test
/// SPELLED one of [`ENV_CALLS`] touches it without [`lock_env`] appearing in
/// code between the enclosing `fn` header and the call.
///
/// A convention cannot be checked by the tests that follow it — a new test
/// reading `env::var` unlocked is exactly the case a passing suite would not
/// notice, which is why the oracle reads the bytes instead.
///
/// The claim is bounded by what a line scan can see, and the exclusions are
/// stated so nobody reads more into a green run: an aliased import
/// (`use std::env::var as v`), a call split across lines, a lock taken then
/// released (`let _ = lock_env()`, `drop(_guard)`) or taken in an inner scope,
/// the fn-NAME exemption for the guard's own methods in `lib.rs`, the
/// non-recursive walk (a future `src/sub/` is unscanned), and `tests/`, which
/// is outside the walk entirely.
///
/// The lock these tests police binds only under `cargo test --lib`: nextest
/// runs one process per test, so a mutation there cannot race a sibling and
/// [`ENV_MUTEX`] excludes nothing. The single-process shape is the one that
/// exercises it.
#[cfg(test)]
mod env_lock_scan_tests {
    /// Every process-environment call shape, as spelled in this crate — the
    /// guard's own constructors included, since they read and write it just as
    /// directly and carry the same lock precondition, and this crate's own
    /// production readers, which read the whole environ with no `env::` text
    /// at the call site and would otherwise be invisible to the scan.
    const ENV_CALLS: [&str; 13] = [
        "env::var(",
        "env::var_os(",
        "env::vars(",
        "env::vars_os(",
        "env::set_var(",
        "env::remove_var(",
        "RestoreVar::capture(",
        "RestoreVar::set(",
        "RestoreVar::unset(",
        "Layer::from_env(",
        "Cascade::standard(",
        "resolve_log_directive(",
        "resolve_secret_from_env(",
    ];

    /// [`super::RestoreVar`] methods that touch the environment ON BEHALF of a
    /// caller already holding the lock. Nothing else may skip it.
    const GUARD_FNS: [&str; 4] = ["capture", "overwrite", "clear", "drop"];

    struct Site {
        file: String,
        line: usize,
        call: &'static str,
        enclosing: String,
        /// `lock_env()` appears between the enclosing `fn` header and the call.
        locked: bool,
        /// At or after the file's first `#[cfg(test)]`, i.e. test-only code.
        in_test_region: bool,
    }

    impl Site {
        fn mutates(&self) -> bool {
            self.call.contains("set_var") || self.call.contains("remove_var")
        }

        fn is_guard_internal(&self) -> bool {
            self.file == "lib.rs" && GUARD_FNS.contains(&self.enclosing.as_str())
        }

        /// A failure must be navigable to the offending line, not merely counted.
        fn describe(&self) -> String {
            format!(
                "{}:{} {} in fn {}",
                self.file, self.line, self.call, self.enclosing
            )
        }
    }

    fn describe_all(sites: &[&Site]) -> Vec<String> {
        sites.iter().map(|s| s.describe()).collect()
    }

    /// An env call in code, not in a comment and not quoted — `providers.rs`
    /// keeps these very spellings as string literals for its own scanner.
    fn code_env_call(line: &str) -> Option<&'static str> {
        if line.trim_start().starts_with("//") {
            return None;
        }
        ENV_CALLS.iter().copied().find(|marker| {
            line.match_indices(marker)
                .any(|(at, _)| !matches!(line[..at].chars().next_back(), Some('"' | '`')))
        })
    }

    /// A `lock_env()` inside a comment holds nothing, so the lock search drops
    /// the same lines [`code_env_call`] does — otherwise prose about the lock
    /// marks an unlocked site locked.
    fn code_lock_mention(line: &str) -> bool {
        !line.trim_start().starts_with("//") && line.contains("lock_env()")
    }

    fn fn_name(header: &str) -> String {
        header
            .split_once("fn ")
            .map(|(_, rest)| {
                rest.split(['(', '<', ' '])
                    .next()
                    .unwrap_or_default()
                    .to_owned()
            })
            .unwrap_or_default()
    }

    fn scan_file(path: &std::path::Path, sites: &mut Vec<Site>) {
        let src = std::fs::read_to_string(path).expect("crate source is readable");
        let lines: Vec<&str> = src.lines().collect();
        let test_start = lines
            .iter()
            .position(|l| l.trim_start().starts_with("#[cfg(test)]"));
        let file = path
            .file_name()
            .expect("source file has a name")
            .to_string_lossy()
            .into_owned();

        for (i, line) in lines.iter().enumerate() {
            let Some(call) = code_env_call(line) else {
                continue;
            };
            let header = (0..=i)
                .rev()
                .find(|&j| {
                    let t = lines[j].trim_start();
                    !t.starts_with("//")
                        && (t.starts_with("fn ")
                            || ["pub", "unsafe", "async", "const", "extern"]
                                .iter()
                                .any(|kw| t.starts_with(kw) && t.contains(" fn ")))
                })
                .unwrap_or_else(|| panic!("{file}:{} has no enclosing fn", i + 1));
            sites.push(Site {
                file: file.clone(),
                line: i + 1,
                call,
                enclosing: fn_name(lines[header]),
                locked: lines[header..=i].iter().copied().any(code_lock_mention),
                in_test_region: test_start.is_some_and(|start| i >= start),
            });
        }
    }

    fn scan_crate() -> Vec<Site> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut sites = Vec::new();
        let mut files = 0usize;
        for entry in std::fs::read_dir(&dir).expect("src is readable") {
            let path = entry.expect("entry is readable").path();
            if path.extension().is_some_and(|e| e == "rs") {
                files += 1;
                scan_file(&path, &mut sites);
            }
        }
        // A walk that found nothing would pass every assertion below.
        assert!(files >= 16, "src shrank unexpectedly: {files} files");
        assert!(
            sites.len() >= 8,
            "the scan found almost nothing: {} sites",
            sites.len()
        );
        sites
    }

    #[test]
    fn no_env_call_in_test_code_runs_without_the_crate_env_lock() {
        let sites = scan_crate();
        let unlocked: Vec<&Site> = sites
            .iter()
            .filter(|s| s.in_test_region && !s.locked && !s.is_guard_internal())
            .collect();
        assert!(
            unlocked.is_empty(),
            "env access in test code outside `lock_env`: {:#?}",
            describe_all(&unlocked)
        );
    }

    #[test]
    fn the_restore_guard_is_the_only_env_mutator_in_this_crate() {
        let sites = scan_crate();
        let mutators: Vec<&Site> = sites.iter().filter(|s| s.mutates()).collect();
        let rendered = describe_all(&mutators);
        assert!(
            mutators.iter().all(|s| s.is_guard_internal()),
            "env mutation outside `RestoreVar`: {rendered:#?}"
        );
        // `overwrite`, `clear`, and both arms of `drop` — a fifth is a new
        // mutation path, and one fewer is a guard that stopped restoring.
        assert_eq!(mutators.len(), 4, "{rendered:#?}");
    }
}
