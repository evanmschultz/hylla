//! Per-harness isolation adapters (unit H4) — the `claude` / `codex` / `omp`
//! implementations of the [`HarnessAdapter`] seam (three impls ⇒ a real port,
//! not ceremony; workspace trait-as-port rule).
//!
//! ## What an adapter does
//!
//! [`HarnessAdapter::prepare`] turns a [`HarnessProfile`] (the 10-field tuple,
//! SPEC §14.1) plus a [`SeededRunDir`] (proof the per-run isolated tree exists,
//! unit H2) plus the prompt into a [`PreparedSpawn`]: the exact
//! [`SpawnRequest`] the H3 spawn engine executes, PLUS the credential-free
//! generated config files ([`SeedFile`]) the caller must write into the seeded
//! run dir BEFORE spawning. `prepare` is **pure + synchronous**: it performs NO
//! I/O (the trait stays `dyn`-compatible so the runner can hold a
//! `Box<dyn HarnessAdapter>`), and it emits config *contents* rather than
//! writing them, so argv/env/config are unit-testable and snapshot-able without
//! a live process. The engine owns the actual write (real files, no mocks).
//!
//! The default profiles (unit H7, [`crate::defaults`]) carry the harness-fixed
//! flags in `headless_cmd` (`--bare -p --output-format stream-json` for claude,
//! `exec --json` for codex, `-p` for omp). The adapter appends ONLY the flags it
//! must generate at spawn time — the ones that need a per-run [`SeededRunDir`]
//! path or an isolation env var the default cannot know.
//!
//! ## Isolation contract (SPEC §14.1, tillsyn HANDOFF decision 7)
//!
//! Each harness runs HEADLESS in the seeded per-run dir with ZERO parent-config
//! inheritance. The adapter owns the harness-specific isolation primitive:
//! - **claude** `--bare -p` skips ALL auto-discovery (`~/.claude`, hooks,
//!   skills, plugins, memory, CLAUDE.md, keychain/OAuth); the adapter appends
//!   `--settings <gen> --mcp-config <gen> --strict-mcp-config`; auth via the
//!   `ANTHROPIC_API_KEY` value the caller resolved into `profile.env`.
//! - **codex** `CODEX_HOME=<rundir>/codex-home` + a generated `config.toml`
//!   (`codex exec`); MCP servers land as `[mcp_servers.*]` TOML.
//! - **omp** `OMP_PROFILE`=fresh isolated-profile name + `PI_CODING_AGENT_DIR`
//!   redirected into the rundir, seeded BEFORE first run so omp's `~/.claude`
//!   +`~/.codex` dir auto-inherit finds only Hylla's clean seed.
//!
//! ## Credential hygiene
//!
//! No [`SeedFile`] ever embeds a secret VALUE — generated configs reference the
//! provider via the harness's own env auth (`ANTHROPIC_API_KEY`, `CODEX_HOME`
//! auth, omp profile), whose value rides in [`SpawnRequest::env`] (from the
//! caller-resolved `profile.env`), never in a written file. Snapshot tests
//! assert no key value appears in any `seed_files` content.

pub mod claude;
pub mod codex;
pub mod omp;

use camino::Utf8PathBuf;
use thiserror::Error;

use crate::profile::HarnessProfile;
use crate::rundir::SeededRunDir;
use crate::spawn::SpawnRequest;

pub use claude::ClaudeAdapter;
pub use codex::CodexAdapter;
pub use omp::OmpAdapter;

/// Which concrete harness an adapter drives. Selected by the caller (H8/runner),
/// NOT inferred from [`crate::profile::OutputMode`] — output format and harness
/// identity are orthogonal (omp emits plaintext today yet is its own harness).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HarnessKind {
    /// Claude Code (`claude --bare -p`).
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
    /// (SPEC §14.1).
    #[error("omp config_dir is empty: refusing to spawn without a seeded isolated profile")]
    OmpUnseeded,
    /// omp's `profile.cwd` points outside the seeded run tree. omp auto-inherits
    /// `.mcp.json`/`.claude`/`.codex` FROM its cwd, so the cwd is load-bearing for
    /// isolation: it MUST be the seeded run workspace where Hylla controls the
    /// clean seed. An external cwd would put the seed outside the run tree
    /// (clobbering the user's real `.mcp.json`) AND let omp inherit that dir's
    /// parent config — the exact escape this lane prevents. Hard fail (SPEC §14.1).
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
}

/// One external headless harness: turn a validated profile + seeded run dir +
/// prompt into a spawn plan. Object-safe (`dyn HarnessAdapter`) — three impls
/// ([`ClaudeAdapter`], [`CodexAdapter`], [`OmpAdapter`]) make this a real port.
pub trait HarnessAdapter {
    /// Which harness this adapter drives.
    fn kind(&self) -> HarnessKind;

    /// Build the [`PreparedSpawn`]. Pure + synchronous — no I/O; generated
    /// configs are returned as [`SeedFile`]s for the caller to write. Hard-fails
    /// ([`AdapterError`]) rather than emit a run whose isolation/output contract
    /// is unmet (missing seed, codex schema⊕MCP conflict, omp unseeded).
    ///
    /// `run` is a [`SeededRunDir`] by type-state: the isolated tree provably
    /// exists (unit H2), so the spawn request can never reference an unseeded
    /// dir. `profile` is assumed already [`HarnessProfile::validate`]d by the
    /// caller.
    fn prepare(
        &self,
        profile: &HarnessProfile,
        run: &SeededRunDir,
        prompt: &str,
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
    use serde_json::{Map, Value};

    use super::AdapterError;
    use crate::profile::HarnessProfile;
    use crate::rundir::SeededRunDir;
    use crate::spawn::SpawnRequest;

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
