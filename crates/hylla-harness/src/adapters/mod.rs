//! Per-harness isolation adapters (unit H4) — the `claude` / `codex` / `omp`
//! implementations of the [`HarnessAdapter`] seam (three impls ⇒ a real port,
//! not ceremony; workspace trait-as-port rule).
//!
//! ## What an adapter does
//!
//! [`HarnessAdapter::prepare`] turns a [`HarnessProfile`] (INV-204's declared
//! tuple) plus a [`SeededRunDir`] (proof the per-run isolated tree exists)
//! plus the prompt into a [`PreparedSpawn`]: the exact
//! [`SpawnRequest`] the H3 spawn engine executes, PLUS the credential-free
//! generated config files ([`SeedFile`]) the caller must write into the seeded
//! run dir BEFORE spawning. `prepare` is **pure + synchronous**: it performs NO
//! I/O (the trait stays `dyn`-compatible so the runner can hold a
//! `Box<dyn HarnessAdapter>`), and it emits config *contents* rather than
//! writing them, so argv/env/config are unit-testable and snapshot-able without
//! a live process. The engine owns the actual write (real files, no mocks).
//!
//! The default profiles (unit H7, [`crate::defaults`]) carry the harness-fixed
//! flags in `headless_cmd` (`-p --output-format stream-json --verbose` for
//! claude, `exec --json --skip-git-repo-check` for codex, `-p` for omp — the last
//! two moved from test-only workarounds in unit W9-B). The adapter appends ONLY the flags it
//! must generate at spawn time — the ones that need a per-run [`SeededRunDir`]
//! path or an isolation env var the default cannot know.
//!
//! ## Isolation contract (INV-200)
//!
//! Each harness runs HEADLESS in the seeded per-run dir. ZERO parent-config
//! inheritance is the TARGET; how far each adapter gets is stated per harness.
//! The adapter owns the harness-specific isolation primitive:
//! - **claude** the adapter appends the route's DECLARED floor (launch flags and
//!   `--allowed-tools`, from the asset `deny_set_ref` names), then `--settings
//!   <gen> --mcp-config <gen> --strict-mcp-config` (`adapters/claude.rs`). The
//!   shipped floor switches off user/project settings, hooks, skills, CLAUDE.md,
//!   auto memory and every builtin tool, and refuses any tool it does not allow;
//!   a route declaring a thinner floor gets exactly that. `--bare` stays out: it
//!   forces API-key auth. Auth: Subscription = claude's own OAuth session;
//!   ApiKey = the `ANTHROPIC_API_KEY` value the caller resolved into
//!   `profile.env`.
//! - **codex** `CODEX_HOME=<rundir>/codex-home` + a generated `config.toml`
//!   (`codex exec`); MCP servers land as `[mcp_servers.*]` TOML.
//! - **omp** `OMP_PROFILE`=fresh isolated-profile name + `PI_CODING_AGENT_DIR`
//!   redirected into the rundir, seeded BEFORE first run so omp's `~/.claude`
//!   +`~/.codex` dir auto-inherit finds only Hylla's clean seed.
//!
//! ## Credential hygiene
//!
//! No [`SeedFile`] embeds an AUTH credential — generated configs reference the
//! provider via the harness's own env auth (`ANTHROPIC_API_KEY`, `CODEX_HOME`
//! auth, omp profile), whose value rides in [`SpawnRequest::env`] (from the
//! caller-resolved `profile.env`), never in a written file. Snapshot tests
//! assert no key value appears in any `seed_files` content.
//!
//! SCOPE, because the wider claim would be false: the caller's `mcp_seed` IS
//! rendered into a `SeedFile`, env tables included — codex maps them to
//! `[mcp_servers.*.env]`, claude and omp serialize the seed object verbatim. So
//! a VALUE declared in a seed env table reaches disk, and no adapter can detect
//! it: `prepare` is pure and cannot tell a variable name from a pasted secret.
//! The refusal belongs to the persistence boundary that owns the declaration —
//! `hylla-settings`' `reject_env_values`, which ranges over every env-bearing
//! persisted field — so no STORED profile can reach an adapter carrying one.
//!
//! A subscription auth token (codex `auth.json`) rides a DISTINCT channel —
//! [`PreparedSpawn::sensitive_copies`], a [`SensitiveCopy`] the caller
//! materializes with an owner-only (0600) filesystem copy — so it never transits
//! an inline `SeedFile` `String`. The [`SpawnCredentials`] input to
//! [`HarnessAdapter::prepare_with_credentials`] is NON-serialized and its
//! auth-source path is redacted in Debug (unit W9-B; see [`crate::seed`]).

pub mod claude;
pub mod codex;
pub mod omp;

use camino::Utf8PathBuf;
use thiserror::Error;

use crate::deny::BuiltinDenySet;
use crate::profile::HarnessProfile;
use crate::rundir::SeededRunDir;
use crate::seed::{SensitiveCopy, SpawnCredentials};
use crate::spawn::SpawnRequest;

pub use claude::ClaudeAdapter;
pub use codex::CodexAdapter;
pub use omp::OmpAdapter;

/// Which concrete harness an adapter drives. Selected by the caller (H8/runner),
/// NOT inferred from [`crate::profile::OutputMode`] — output format and harness
/// identity are orthogonal (omp emits plaintext today yet is its own harness).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HarnessKind {
    /// Claude Code (`claude -p`).
    Claude,
    /// OpenAI Codex CLI (`codex exec`).
    Codex,
    /// omp / oh-my-pi (`omp -p --profile`).
    Omp,
}

/// A generated config file the caller must write into the seeded run dir BEFORE
/// launching the harness. Contents are always credential-free (secrets ride the
/// env, never a file).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedFile {
    /// Absolute target path inside the seeded run tree.
    pub path: Utf8PathBuf,
    /// UTF-8 file contents (JSON / TOML), credential-free.
    pub contents: String,
}

/// The output of [`HarnessAdapter::prepare`]: the H3-engine [`SpawnRequest`]
/// (full argv incl. positional prompt + isolation env + cwd + deadline +
/// transcript sink) plus the [`SeedFile`]s to materialize first.
///
/// Two-step by construction: the caller writes every `seed_files` entry, THEN
/// hands `request` to [`crate::spawn::SpawnEngine::run`]. The write is deferred
/// to the caller (not done in `prepare`) so `prepare` stays pure and the config
/// contents are snapshot-testable without touching disk.
///
/// Buildable only from a [`SeededRunDir`] (via `prepare`), so the seed-before-
/// spawn type-state guarantee carries through: the transcript path and every
/// per-run config path originate from the seeded run's own accessors.
#[derive(Debug, Clone)]
pub struct PreparedSpawn {
    /// The spawn-engine request (argv includes the positional prompt; the engine
    /// spawns with a null stdin, so the prompt is passed on argv, never piped).
    pub request: SpawnRequest,
    /// Credential-free config files to write before spawn.
    pub seed_files: Vec<SeedFile>,
    /// Credential-BEARING copies to materialize before spawn — a DISTINCT channel
    /// from [`Self::seed_files`] so a subscription token never rides an inline
    /// `String` (unit W9-B). Empty for api-key / no-auth spawns; carries the
    /// isolated `CODEX_HOME/auth.json` copy for codex subscription mode. The
    /// caller runs [`SensitiveCopy::materialize`] (0600 FS→FS copy) for each entry
    /// BEFORE handing `request` to the spawn engine.
    pub sensitive_copies: Vec<SensitiveCopy>,
}

/// Adapter preparation failures — typed variants (never string-matched) per the
/// workspace error policy. Every variant is a fail-loud refusal to spawn a run
/// whose isolation or output contract cannot be guaranteed.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum AdapterError {
    /// [`crate::profile::ConfigSeed::mcp_seed`] is JSON `null` — the clean
    /// MCP-server seed is ABSENT, so zero-parent-inheritance cannot be
    /// guaranteed. A run is aborted rather than risk inheriting parent servers.
    /// An explicit empty seed (`{}` / `{"mcpServers":{}}`) is valid — that IS
    /// the isolated "no servers" case; only `null` is missing.
    #[error(
        "mcp_seed is null: refusing to spawn without a clean MCP seed (isolation not guaranteed)"
    )]
    MissingMcpSeed,
    /// omp's isolated-profile seed is absent — [`crate::profile::ConfigSeed::config_dir`]
    /// is empty, so the caller never finalized the profile for a run and omp
    /// would fall back to auto-inheriting `~/.claude`+`~/.codex`. Hard fail
    /// (INV-200).
    #[error("omp config_dir is empty: refusing to spawn without a seeded isolated profile")]
    OmpUnseeded,
    /// omp's `profile.cwd` points outside the seeded run tree. omp auto-inherits
    /// `.mcp.json`/`.claude`/`.codex` FROM its cwd, so the cwd is load-bearing for
    /// isolation: it MUST be the seeded run workspace where Hylla controls the
    /// clean seed. An external cwd would put the seed outside the run tree
    /// (clobbering the user's real `.mcp.json`) AND let omp inherit that dir's
    /// parent config — the exact escape this lane prevents. Hard fail (INV-200).
    #[error(
        "omp cwd escapes the run tree: cwd must be the seeded run workspace (isolation not guaranteed)"
    )]
    OmpCwdEscapesRunTree,
    /// `mcp_seed` is not the expected `{"mcpServers": { <name>: {…} }}` object
    /// shape, so it cannot be rendered into this harness's config format.
    #[error("mcp_seed is malformed: expected an object with an optional mcpServers map")]
    MalformedMcpSeed,
    /// codex bug #15451: `--json` + `--output-schema` produce broken output when
    /// MCP servers are active. The profile requested a structured output schema
    /// (via `--output-schema` in `args`) while `mcp_seed` carries ≥1 server —
    /// an unsatisfiable combination surfaced as a typed error instead of a
    /// silently-corrupt run. Drop the schema or the MCP servers.
    /// Ref: <https://github.com/openai/codex/issues/15451> (open vs
    /// codex-cli 0.144.1 — verify before relaxing).
    #[error("codex #15451: --output-schema is incompatible with active MCP servers; drop one")]
    CodexSchemaWithMcp,
    /// `auth_mode == ApiKey` but the resolved key VALUE is absent from
    /// `profile.env` under `api.key_env_var` — the caller never injected the
    /// spawn-time secret, so the run cannot authenticate. Carries the env-var
    /// NAME only (never the value), fail-loud rather than spawn unauthenticated
    /// (SPEC §12 credential hygiene). Unit W9-B.
    #[error("api-key auth requires the resolved value of env var {env_var} in profile.env")]
    MissingApiKeyValue {
        /// The env-var NAME whose resolved value was expected (never a value).
        env_var: String,
    },
    /// `auth_mode == Subscription` on a harness that copies an `auth.json`
    /// (codex) but no [`SpawnCredentials::Subscription`] source was supplied —
    /// there is nothing to copy into the isolated `CODEX_HOME`, so the run would
    /// fall back to ambient parent auth (the exact escape isolation forbids).
    /// Unit W9-B.
    #[error(
        "subscription auth requires an explicit auth.json source (SpawnCredentials::Subscription)"
    )]
    MissingAuthSource,
    /// The supplied [`SpawnCredentials`] variant contradicts the profile's
    /// `api.auth_mode` (e.g. api-key mode handed a subscription source, or
    /// subscription mode handed [`SpawnCredentials::ApiKey`]). Fail-loud rather
    /// than silently pick one — the two auth models never mix. Unit W9-B.
    #[error("spawn credentials do not match the profile auth_mode")]
    AuthModeMismatch,
    /// A non-empty [`BuiltinDenySet`] was declared for a harness whose config
    /// exposes no per-tool deny surface at all (codex: the shipped mitigation is
    /// an OS sandbox plus whole-feature switches, not a tool-name list).
    ///
    /// DL-197: where a declaration cannot be honoured, Hylla FAILS LOUD rather
    /// than pretend it was. Accepting the list and stamping nothing would hand
    /// back a tool policy nobody enforces.
    #[error(
        "harness {kind:?} has no per-tool deny surface; declared deny set {declared:?} cannot be honoured"
    )]
    DenySetUnsupported {
        /// The harness the declaration targeted.
        kind: HarnessKind,
        /// The tool names that could not be denied.
        declared: Vec<String>,
    },
    /// The declared floor sets a field beyond `deny` — an allowlist, launch flags
    /// or generated-settings keys — for a harness whose adapter has no surface to
    /// honour it. Those fields are written in one harness's vocabulary, so
    /// passing them to another would run the agent under a floor nobody applied.
    #[error("harness {kind:?} cannot honour the declared floor field `{field}`")]
    FloorFieldUnsupported {
        /// The harness the declaration targeted.
        kind: HarnessKind,
        /// The first unsupported field, by its asset key.
        field: &'static str,
    },
    /// A declared generated-settings key collides with one the adapter writes
    /// itself. Refused rather than resolved by precedence, so neither side
    /// silently overrides the other.
    #[error("declared settings key `{key}` collides with a key the {kind:?} adapter generates")]
    FloorSettingsCollision {
        /// The harness the declaration targeted.
        kind: HarnessKind,
        /// The colliding key.
        key: String,
    },
}

/// One external headless harness: turn a validated profile + seeded run dir +
/// prompt into a spawn plan. Object-safe (`dyn HarnessAdapter`) — three impls
/// ([`ClaudeAdapter`], [`CodexAdapter`], [`OmpAdapter`]) make this a real port.
pub trait HarnessAdapter {
    /// Which harness this adapter drives.
    fn kind(&self) -> HarnessKind;

    /// Credential-free convenience: prepare with no spawn credentials
    /// ([`SpawnCredentials::None`]). Back-compat entry for api-key-in-`env`
    /// spawns that need no `auth.json` copy; delegates to
    /// [`prepare_with_credentials`](Self::prepare_with_credentials). A
    /// subscription-mode profile that requires an `auth.json` source fails loud
    /// here ([`AdapterError::MissingAuthSource`]).
    fn prepare(
        &self,
        profile: &HarnessProfile,
        run: &SeededRunDir,
        prompt: &str,
        deny: &BuiltinDenySet,
    ) -> Result<PreparedSpawn, AdapterError> {
        self.prepare_with_credentials(profile, run, prompt, deny, &SpawnCredentials::None)
    }

    /// Build the [`PreparedSpawn`]. Pure + synchronous — no I/O; generated
    /// configs are returned as [`SeedFile`]s and credential copies as
    /// [`SensitiveCopy`]s for the caller to materialize. Hard-fails
    /// ([`AdapterError`]) rather than emit a run whose isolation/output/auth
    /// contract is unmet (missing seed, codex schema⊕MCP conflict, omp unseeded,
    /// absent api-key value, missing subscription source, auth-mode mismatch).
    ///
    /// `credentials` is a NON-serialized spawn-time input (unit W9-B): a
    /// subscription source is turned into a [`SensitiveCopy`]; an api-key spawn is
    /// verified to carry its resolved value in `profile.env`. `run` is a
    /// [`SeededRunDir`] by type-state (unit H2). `profile` is assumed already
    /// [`HarnessProfile::validate`]d by the caller.
    ///
    /// `deny` is the route's DECLARED builtin-tool deny set (DL-304 item 1),
    /// stamped into the generated config VERBATIM. No adapter may substitute,
    /// widen or narrow it: a compiled deny value a user cannot override is the
    /// HYLLA.md §1 violation this argument exists to remove. An adapter with no
    /// per-tool deny surface refuses a non-empty set
    /// ([`AdapterError::DenySetUnsupported`]) rather than drop it silently, and
    /// one that cannot honour the floor's other fields refuses them
    /// ([`AdapterError::FloorFieldUnsupported`]).
    fn prepare_with_credentials(
        &self,
        profile: &HarnessProfile,
        run: &SeededRunDir,
        prompt: &str,
        deny: &BuiltinDenySet,
        credentials: &SpawnCredentials,
    ) -> Result<PreparedSpawn, AdapterError>;
}

/// Construct the adapter for `kind` as a boxed trait object (the runner holds
/// `Box<dyn HarnessAdapter>` selected per profile).
pub fn adapter_for(kind: HarnessKind) -> Box<dyn HarnessAdapter> {
    match kind {
        HarnessKind::Claude => Box::new(ClaudeAdapter),
        HarnessKind::Codex => Box::new(CodexAdapter),
        HarnessKind::Omp => Box::new(OmpAdapter),
    }
}

/// Shared helpers for the three adapters (crate-internal).
pub(crate) mod support {
    use camino::Utf8PathBuf;
    use serde_json::{Map, Value};

    use super::AdapterError;
    use crate::profile::{AuthMode, HarnessProfile};
    use crate::rundir::SeededRunDir;
    use crate::seed::{SensitiveCopy, SpawnCredentials};
    use crate::spawn::SpawnRequest;

    /// Reconcile the profile's declared `api.auth_mode` with the spawn-time
    /// [`SpawnCredentials`] and produce the credential-copy instructions
    /// (unit W9-B). Shared by all three adapters so the auth policy lives in ONE
    /// place; fail-loud typed on any mismatch — never spawn an under- or
    /// mis-authenticated run.
    ///
    /// - `auth_json_dest = Some(dest)` ⇒ this harness copies a subscription
    ///   `auth.json` into its isolated home (codex → `CODEX_HOME/auth.json`);
    ///   `None` ⇒ the harness authenticates subscription differently and needs no
    ///   copy (claude → its own OAuth session, omp isolated profile).
    /// - **ApiKey**: the resolved key VALUE must already sit in `profile.env`
    ///   under `key_env_var`; a subscription source here is a mismatch.
    /// - **Subscription**: a source yields one [`SensitiveCopy`] when the harness
    ///   copies auth (else none); absence is a hard fail for auth-copying
    ///   harnesses; an api-key credential here is a mismatch.
    /// - **None**: no credentials required; a Subscription/ApiKey credential
    ///   supplied against a `None`-auth profile is a mismatch (fail loud, never
    ///   silently discarded).
    pub(crate) fn resolve_auth(
        profile: &HarnessProfile,
        credentials: &SpawnCredentials,
        auth_json_dest: Option<Utf8PathBuf>,
    ) -> Result<Vec<SensitiveCopy>, AdapterError> {
        match (profile.api.auth_mode, credentials) {
            (AuthMode::ApiKey, SpawnCredentials::Subscription { .. }) => {
                Err(AdapterError::AuthModeMismatch)
            }
            (AuthMode::ApiKey, _) => {
                require_api_key(profile)?;
                Ok(Vec::new())
            }
            (AuthMode::Subscription, SpawnCredentials::ApiKey) => {
                Err(AdapterError::AuthModeMismatch)
            }
            (AuthMode::Subscription, SpawnCredentials::Subscription { auth_source }) => {
                Ok(match auth_json_dest {
                    Some(dest) => vec![SensitiveCopy::new(auth_source.clone(), dest)],
                    None => Vec::new(),
                })
            }
            (AuthMode::Subscription, SpawnCredentials::None) => match auth_json_dest {
                // An auth-copying harness (codex) has nothing to copy → fail loud.
                Some(_) => Err(AdapterError::MissingAuthSource),
                None => Ok(Vec::new()),
            },
            (AuthMode::None, SpawnCredentials::None) => Ok(Vec::new()),
            // A `None`-auth profile handed a Subscription/ApiKey credential is a
            // caller bug — silently discarding supplied credentials would mask
            // it. Fail loud rather than accept-and-drop.
            (AuthMode::None, SpawnCredentials::Subscription { .. } | SpawnCredentials::ApiKey) => {
                Err(AdapterError::AuthModeMismatch)
            }
        }
    }

    /// api-key presence check: the resolved key VALUE must be present + non-empty
    /// in `profile.env` under `api.key_env_var`. The error carries the NAME only.
    fn require_api_key(profile: &HarnessProfile) -> Result<(), AdapterError> {
        match profile.env.get(&profile.api.key_env_var) {
            Some(v) if !v.is_empty() => Ok(()),
            _ => Err(AdapterError::MissingApiKeyValue {
                env_var: profile.api.key_env_var.clone(),
            }),
        }
    }

    /// Resolved cwd: explicit `profile.cwd` wins, else the seeded workspace.
    pub(crate) fn resolve_cwd(profile: &HarnessProfile, run: &SeededRunDir) -> camino::Utf8PathBuf {
        profile.cwd.clone().unwrap_or_else(|| run.workspace())
    }

    /// Base argv shared by every adapter: `prefix ++ [cmd] ++ headless_cmd`.
    /// The adapter appends its isolation flags + user `args` + positional prompt.
    pub(crate) fn base_argv(profile: &HarnessProfile) -> Vec<String> {
        let mut argv = profile.prefix.clone();
        argv.push(profile.cmd.clone());
        argv.extend(profile.headless_cmd.iter().cloned());
        argv
    }

    /// Assemble the [`SpawnRequest`] from the adapter-built `argv` + `env` and
    /// the seeded run's transcript sink + the profile's deadline/cwd.
    pub(crate) fn spawn_request(
        argv: Vec<String>,
        env: std::collections::BTreeMap<String, String>,
        cwd: camino::Utf8PathBuf,
        profile: &HarnessProfile,
        run: &SeededRunDir,
    ) -> SpawnRequest {
        SpawnRequest {
            argv,
            env,
            cwd,
            timeout_ms: profile.timeout_ms,
            transcript: run.transcript(),
        }
    }

    /// Extract the `mcpServers` map from a `mcp_seed`, enforcing the isolation
    /// invariant: `null` ⇒ [`AdapterError::MissingMcpSeed`] (hard fail); an
    /// object with no `mcpServers` key OR an explicit empty map ⇒ `Ok(empty)`
    /// (the valid "zero parent servers" isolated case); any other shape ⇒
    /// [`AdapterError::MalformedMcpSeed`].
    pub(crate) fn mcp_servers(seed: &Value) -> Result<Map<String, Value>, AdapterError> {
        match seed {
            Value::Null => Err(AdapterError::MissingMcpSeed),
            Value::Object(obj) => match obj.get("mcpServers") {
                None => Ok(Map::new()),
                Some(Value::Object(servers)) => Ok(servers.clone()),
                Some(_) => Err(AdapterError::MalformedMcpSeed),
            },
            _ => Err(AdapterError::MalformedMcpSeed),
        }
    }
}
