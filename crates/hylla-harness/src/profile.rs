//! Harness profile — the tuple config (INV-204) that fully
//! describes ONE external headless harness (claude / codex / omp / any).
//!
//! Load-bearing design IP:
//! - **`prefix` is prepended to argv VERBATIM** — never split, quoted,
//!   shell-expanded, or otherwise preprocessed. It exists so a run can be
//!   wrapped (`nice`, `taskset`, a sandbox launcher) without the runner
//!   understanding the wrapper. The spawn engine (H4) joins
//!   `prefix ++ [cmd] ++ headless_cmd ++ args` as literal argv elements.
//! - **Secrets never persist.** [`ApiConfig`] holds only the key's env-var NAME.
//!   The resolved key VALUE rides in [`HarnessProfile::env`], which is
//!   `#[serde(skip)]` — a SPAWN-TIME map the caller injects that is NEVER
//!   serialized, so a profile persisted to `settings.db` carries no `env` map
//!   and cannot leak a credential (guard-tested here + in `settings_boundary`).
//!   The caller re-injects the resolved `env` after loading a stored profile.
//!   `config_seed.mcp_seed` DOES persist verbatim (user-authored MCP template)
//!   — it must reference any secret by env-var name, never embed a value.
//! - The profile reads NO `std::env` itself — `hylla-config` is the sole env
//!   authority; the caller injects the resolved `env` map.

use std::collections::BTreeMap;
use std::fmt;

use camino::Utf8PathBuf;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;
use url::Url;

/// The structured-output mechanism a harness emits, selecting which parser
/// (H5) normalizes its stdout into [`crate::outcome::RunEvent`]s.
///
/// A strict, exhaustive enum: an unknown `output_mode` string is rejected at
/// the serde boundary (fail-loud at parse), never silently coerced to a
/// default. Wire form is `snake_case`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputMode {
    /// Claude Code `--output-format stream-json`: newline-delimited JSON
    /// objects, one event per line.
    ClaudeJson,
    /// Codex JSONL event stream (with the `#15451` `--json`+`--output-schema`
    /// + MCP workaround applied upstream by the codex adapter, H4).
    CodexJsonl,
    /// Unstructured plaintext — the whole stdout is one terminal
    /// `RunEvent::Result`; no per-event parsing.
    Text,
}

/// Authentication mode for a harness's underlying model provider.
///
/// Orthogonal to [`ApiConfig::key_env_var`]: `Subscription` uses the harness's
/// own OAuth/subscription session (claude keychain/OAuth; omp profile),
/// `ApiKey` requires a named env var carrying the key, `None` = no auth
/// (local/offline provider). Wire form is `snake_case`
/// (`subscription` / `api_key` / `none`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMode {
    /// Provider authenticated via the harness's own subscription session.
    Subscription,
    /// Provider authenticated via an API key read from the named env var.
    ApiKey,
    /// No authentication (e.g. a local Ollama-backed provider).
    None,
}

/// Provider API config for a harness — the `api{}` leg of the tuple.
///
/// Holds ONLY the env-var NAME of any credential ([`Self::key_env_var`]); the
/// key value is never stored here, so a serialized [`HarnessProfile`] cannot
/// carry a secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiConfig {
    /// How the provider authenticates.
    pub auth_mode: AuthMode,
    /// NAME of the env var carrying the API key (value stays in env/keychain).
    /// Empty is only valid when `auth_mode != ApiKey` (enforced by
    /// [`HarnessProfile::validate`]).
    pub key_env_var: String,
    /// Override provider base URL (openai-compat endpoint); `None` = harness
    /// default.
    pub base_url: Option<Url>,
}

/// Isolated-profile seed — the `config_dir + mcp_seed` leg of the tuple.
///
/// The runner materializes a CLEAN per-run config directory at
/// [`Self::config_dir`] and writes [`Self::mcp_seed`] into it BEFORE first run,
/// so a spawned harness sees zero parent MCP servers (defeats omp's
/// `~/.claude`+`~/.codex` auto-inherit; INV-200's falsifier is a spawned run
/// seeing any parent MCP server).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigSeed {
    /// Isolated config-dir path seeded per run (codex `CODEX_HOME`, claude
    /// `--settings` dir, omp `OMP_PROFILE`). Injected by the caller — the
    /// profile does not resolve it from env.
    pub config_dir: Utf8PathBuf,
    /// MCP-server config JSON written into `config_dir` to seed the isolated
    /// profile's own lagom-based MCP servers. `Value` (not a path) so the seed
    /// travels IN the profile and is written atomically at spawn. Persists
    /// verbatim — keep it credential-free (reference any secret by env-var name,
    /// never embed a value).
    pub mcp_seed: Value,
}

/// The complete per-harness tuple config (INV-204) — one row in
/// `settings.db`, fully user-customizable and FE-editable.
///
/// Field set:
/// `prefix | cmd | headless_cmd | args | env{} | cwd | config_dir+mcp_seed |
/// output_mode | timeout_ms | api{auth_mode, key_env_var, base_url}`.
///
/// Serde round-trip is byte-stable (`serde_json` `preserve_order` makes
/// re-serialization deterministic). `env` is `#[serde(skip)]` — a spawn-time
/// map that never persists (credential hygiene), so it is absent from the wire
/// form and empty on a freshly-deserialized profile.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HarnessProfile {
    /// argv PREFIX prepended VERBATIM (wrappers: `nice`, sandbox launcher).
    /// Never split/quoted/expanded — literal argv elements.
    pub prefix: Vec<String>,
    /// The harness executable (argv\[0\] after `prefix`), e.g. `claude`, `codex`.
    pub cmd: String,
    /// Headless-mode subcommand/flags fixed for this harness (e.g.
    /// `["-p", "--output-format", "stream-json", "--verbose"]` for claude);
    /// appended after `cmd`, before `args`.
    pub headless_cmd: Vec<String>,
    /// Per-invocation extra args (user-customizable) appended last.
    pub args: Vec<String>,
    /// Resolved SPAWN-TIME environment for the child (may carry the API-key
    /// VALUE the caller pulled from env/keychain). `#[serde(skip)]`: NEVER
    /// serialized — a persisted profile holds no `env`, so no secret can leak
    /// into `settings.db` (INV-205: a declared env VALUE is refused, never
    /// stored). The caller re-injects
    /// it at spawn; empty on a freshly-deserialized profile. Manual
    /// [`fmt::Debug`] prints the KEYS only — values are redacted, so a log line
    /// or panic backtrace cannot disclose the resolved key.
    #[serde(skip)]
    pub env: BTreeMap<String, String>,
    /// Working directory for the spawned process. `None` ⇒ the SEEDED RunDir
    /// workspace — never the runner's cwd: every SPAWN PATH resolves it that way
    /// (`adapters/mod.rs` `resolve_cwd`, used by claude/codex;
    /// `spawn.rs:208` same `unwrap_or_else(|| dir.workspace())`). `Some(p)`
    /// overrides, EXCEPT omp, which accepts only `p == workspace` and otherwise
    /// fails loud `OmpCwdEscapesRunTree` (`adapters/omp.rs:117-121`) because omp
    /// auto-discovers config FROM cwd.
    pub cwd: Option<Utf8PathBuf>,
    /// Clean isolated-profile seed (config dir + MCP config).
    pub config_seed: ConfigSeed,
    /// Which parser normalizes this harness's stdout.
    pub output_mode: OutputMode,
    /// Hard wall-clock budget in milliseconds; `0` is rejected by
    /// [`Self::validate`] (a run must have a positive deadline — no silent
    /// "unbounded").
    pub timeout_ms: u64,
    /// Provider API config.
    pub api: ApiConfig,
}

/// Renders an env map as sorted KEYS with every value redacted.
///
/// Values are the credential-bearing half; keys are the declaration and stay
/// visible so the map is still debuggable. `BTreeMap` iteration supplies the
/// deterministic order.
pub(crate) struct RedactedEnv<'a>(pub(crate) &'a BTreeMap<String, String>);

impl fmt::Debug for RedactedEnv<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map()
            .entries(self.0.keys().map(|k| (k, "<redacted>")))
            .finish()
    }
}

impl fmt::Debug for HarnessProfile {
    /// Every field renders as derived EXCEPT [`Self::env`], whose values are
    /// redacted — the resolved API-key value rides there and `Debug` is an
    /// output surface (tracing, panic backtraces).
    ///
    /// Scope is `Debug` only: this says nothing about any other rendering of
    /// `env`, which callers own.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HarnessProfile")
            .field("prefix", &self.prefix)
            .field("cmd", &self.cmd)
            .field("headless_cmd", &self.headless_cmd)
            .field("args", &self.args)
            .field("env", &RedactedEnv(&self.env))
            .field("cwd", &self.cwd)
            .field("config_seed", &self.config_seed)
            .field("output_mode", &self.output_mode)
            .field("timeout_ms", &self.timeout_ms)
            .field("api", &self.api)
            .finish()
    }
}

/// Validation failures for a [`HarnessProfile`].
///
/// Typed variants (never string-matched) per the workspace error policy;
/// callers branch on the variant. Structural well-formedness of enum-valued
/// fields (e.g. an unknown `output_mode`) is caught earlier, at the serde
/// deserialization boundary, so it has no variant here.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum HarnessProfileError {
    /// `cmd` is empty — there is no executable to spawn.
    #[error("harness profile cmd must not be empty")]
    EmptyCmd,
    /// `timeout_ms` is `0` — a run must carry a positive deadline; unbounded
    /// is never implied silently (SPEC §1.1.22 NO SILENT CAPS).
    #[error("harness profile timeout_ms must be greater than zero")]
    ZeroTimeout,
    /// `auth_mode == ApiKey` but `key_env_var` is empty — the key's env-var
    /// name is mandatory in api-key mode.
    #[error("api auth_mode=api_key requires a non-empty key_env_var")]
    MissingKeyEnvVar,
}

impl HarnessProfile {
    /// Structural self-validation. Rejects an empty [`Self::cmd`], a zero
    /// [`Self::timeout_ms`], and an `api_key` auth mode with no
    /// [`ApiConfig::key_env_var`]. Does NOT preprocess any field (prefix stays
    /// verbatim). An unknown `output_mode` cannot reach here — serde rejects it
    /// at parse.
    pub fn validate(&self) -> Result<(), HarnessProfileError> {
        if self.cmd.is_empty() {
            return Err(HarnessProfileError::EmptyCmd);
        }
        if self.timeout_ms == 0 {
            return Err(HarnessProfileError::ZeroTimeout);
        }
        if matches!(self.api.auth_mode, AuthMode::ApiKey) && self.api.key_env_var.is_empty() {
            return Err(HarnessProfileError::MissingKeyEnvVar);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn profile() -> HarnessProfile {
        let mut env = BTreeMap::new();
        env.insert("PATH".to_string(), "/usr/bin".to_string());
        env.insert("HYLLA_RUN".to_string(), "1".to_string());
        HarnessProfile {
            prefix: vec!["nice".to_string(), "-n".to_string(), "10".to_string()],
            cmd: "claude".to_string(),
            headless_cmd: vec!["--bare".to_string(), "-p".to_string()],
            args: vec!["--model".to_string(), "sonnet".to_string()],
            env,
            cwd: Some(Utf8PathBuf::from("/work/run")),
            config_seed: ConfigSeed {
                config_dir: Utf8PathBuf::from("/tmp/run-42/config"),
                mcp_seed: serde_json::json!({ "mcpServers": { "hylla": { "command": "lagom" } } }),
            },
            output_mode: OutputMode::ClaudeJson,
            timeout_ms: 120_000,
            api: ApiConfig {
                auth_mode: AuthMode::ApiKey,
                key_env_var: "ANTHROPIC_API_KEY".to_string(),
                base_url: Some(Url::parse("https://api.anthropic.com").unwrap()),
            },
        }
    }

    #[test]
    fn serde_round_trip_is_byte_stable_and_env_is_not_persisted() {
        let p = profile();
        assert!(
            !p.env.is_empty(),
            "fixture carries a resolved spawn-time env"
        );
        let json = serde_json::to_string(&p).unwrap();
        // env is #[serde(skip)] — the resolved (secret-bearing) map never persists.
        assert!(
            !json.contains("\"env\"") && !json.contains("HYLLA_RUN"),
            "env must not appear in the persisted form: {json}"
        );
        let back: HarnessProfile = serde_json::from_str(&json).unwrap();
        assert!(
            back.env.is_empty(),
            "env comes back empty — caller re-injects at spawn"
        );
        // Every OTHER field round-trips exactly (env dropped by design).
        let mut expected = p.clone();
        expected.env = BTreeMap::new();
        assert_eq!(back, expected);
        // Re-serialize the decoded value: BTreeMap + preserve_order ⇒ identical bytes.
        let json2 = serde_json::to_string(&back).unwrap();
        assert_eq!(json, json2);
    }

    /// A value no accidental fixture or environment could produce, so a hit in
    /// rendered output is the credential and nothing else.
    const SYNTHETIC_SECRET: &str = "zzsynthetic-secret-4f1c9ae2-never-a-real-key";

    #[test]
    fn debug_redacts_env_values_and_keeps_keys_visible() {
        let mut p = profile();
        p.env.insert(
            "ANTHROPIC_API_KEY".to_string(),
            SYNTHETIC_SECRET.to_string(),
        );

        for rendered in [format!("{p:?}"), format!("{p:#?}")] {
            assert!(
                !rendered.contains(SYNTHETIC_SECRET),
                "env VALUE leaked through Debug: {rendered}"
            );
            assert!(
                !rendered.contains("/usr/bin") && !rendered.contains("\"1\""),
                "non-secret env values leak too — redaction must not be key-selective: {rendered}"
            );
            // Keys stay visible, deterministically ordered (BTreeMap order).
            let anth = rendered.find("ANTHROPIC_API_KEY").expect("key visible");
            let hylla = rendered.find("HYLLA_RUN").expect("key visible");
            let path = rendered.find("PATH").expect("key visible");
            assert!(anth < hylla && hylla < path, "keys sorted: {rendered}");
            // Every other field still renders.
            for field in [
                "prefix",
                "cmd",
                "headless_cmd",
                "args",
                "cwd",
                "config_seed",
                "output_mode",
                "timeout_ms",
                "api",
                "claude",
                "sonnet",
                "120000",
            ] {
                assert!(rendered.contains(field), "{field} missing from: {rendered}");
            }
        }
    }

    #[test]
    fn output_mode_serializes_snake_case() {
        assert_eq!(
            serde_json::to_string(&OutputMode::ClaudeJson).unwrap(),
            "\"claude_json\""
        );
        assert_eq!(
            serde_json::to_string(&OutputMode::CodexJsonl).unwrap(),
            "\"codex_jsonl\""
        );
        assert_eq!(
            serde_json::to_string(&OutputMode::Text).unwrap(),
            "\"text\""
        );
    }

    #[test]
    fn auth_mode_serializes_snake_case() {
        assert_eq!(
            serde_json::to_string(&AuthMode::Subscription).unwrap(),
            "\"subscription\""
        );
        assert_eq!(
            serde_json::to_string(&AuthMode::ApiKey).unwrap(),
            "\"api_key\""
        );
        assert_eq!(serde_json::to_string(&AuthMode::None).unwrap(), "\"none\"");
    }

    #[test]
    fn unknown_output_mode_rejected_at_parse() {
        let mut v = serde_json::to_value(profile()).unwrap();
        v["output_mode"] = serde_json::json!("gemini_proto");
        let err = serde_json::from_value::<HarnessProfile>(v).unwrap_err();
        assert!(
            err.to_string().contains("unknown variant"),
            "expected unknown-variant serde error, got: {err}"
        );
    }

    #[test]
    fn validate_rejects_empty_cmd() {
        let mut p = profile();
        p.cmd = String::new();
        assert_eq!(p.validate(), Err(HarnessProfileError::EmptyCmd));
    }

    #[test]
    fn validate_rejects_zero_timeout() {
        let mut p = profile();
        p.timeout_ms = 0;
        assert_eq!(p.validate(), Err(HarnessProfileError::ZeroTimeout));
    }

    #[test]
    fn validate_rejects_api_key_mode_without_env_var() {
        let mut p = profile();
        p.api.auth_mode = AuthMode::ApiKey;
        p.api.key_env_var = String::new();
        assert_eq!(p.validate(), Err(HarnessProfileError::MissingKeyEnvVar));
    }

    #[test]
    fn validate_accepts_subscription_without_env_var() {
        let mut p = profile();
        p.api.auth_mode = AuthMode::Subscription;
        p.api.key_env_var = String::new();
        assert_eq!(p.validate(), Ok(()));
    }

    #[test]
    fn validate_accepts_well_formed_profile() {
        assert_eq!(profile().validate(), Ok(()));
    }

    /// The serialized profile carries the key's env-var NAME, never a value —
    /// even when the resolved secret is present in the spawn-time `env` map
    /// (F1 guard: `env` is `#[serde(skip)]`).
    #[test]
    fn serialized_profile_holds_no_secret_value() {
        // A real key value injected into the resolved spawn-time env — exactly
        // the value an adapter/caller resolves before spawn.
        const SECRET: &str = "sk-ant-super-secret-value";
        let mut p = profile();
        p.env
            .insert("ANTHROPIC_API_KEY".to_string(), SECRET.to_string());
        let json = serde_json::to_string(&p).unwrap();
        assert!(
            json.contains("ANTHROPIC_API_KEY"),
            "env-var name must persist (via api.key_env_var)"
        );
        assert!(
            !json.contains(SECRET),
            "no secret value may appear in a serialized profile"
        );
    }
}
