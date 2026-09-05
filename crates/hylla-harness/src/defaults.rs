//! Default [`HarnessProfile`]s for the three ship-with harnesses: claude and
//! codex on subscription, omp on OpenRouter. INV-001 makes these DEFAULTS a
//! user may replace by declaration, never compiled policy.
//!
//! Every fn here returns a profile that already passes [`HarnessProfile::validate`].
//! Path-shaped fields the profile cannot know in isolation — [`ConfigSeed::config_dir`],
//! [`HarnessProfile::cwd`] — are left as caller-fill placeholders: the spawn engine (H4)
//! overwrites them with a [`crate::rundir::SeededRunDir`]'s per-run paths before spawn.
//! `env` is likewise left empty — this crate reads no `std::env` (`hylla-config` is the
//! sole env authority; the caller resolves+injects `env`, per module docs on
//! [`crate::profile`] and [`crate::rundir`]).
//!
//! Model IDs are pinned snapshots verified live against provider docs on 2026-07-12
//! (never assumed from training data — see citations per constant below).

use std::collections::BTreeMap;

use camino::Utf8PathBuf;
use url::Url;

use crate::profile::{ApiConfig, AuthMode, ConfigSeed, HarnessProfile, OutputMode};

/// Claude Sonnet 5 API ID — Anthropic's current speed/intelligence-balanced tier,
/// dateless pinned snapshot (Claude 4.6+ generation ID scheme; still a pinned snapshot,
/// not an evergreen alias). Verified: `platform.claude.com/docs/en/about-claude/models/overview`
/// (fetched 2026-07-12), "Claude API ID" row = `claude-sonnet-5`.
const CLAUDE_DEFAULT_MODEL: &str = "claude-sonnet-5";

/// OpenRouter slug for GLM 5.2 (Z.ai) — the current open-weight quality leader per
/// OpenRouter's own June 2026 open-weight roundup, used here as omp's "good OSS model".
/// Verified: `openrouter.ai/z-ai/glm-5.2` model page (fetched 2026-07-12) +
/// `openrouter.ai/blog/insights/the-open-weight-models-that-matter-june-2026/`.
const OMP_DEFAULT_MODEL: &str = "z-ai/glm-5.2";

/// OpenRouter slug for DeepSeek V4 Flash — an efficiency-optimized MoE model (284B
/// total / 13B activated params) priced well below [`OMP_DEFAULT_MODEL`], used as the
/// mid-tier cheaper ingestion default (DES-185's per-algorithm tiering, whose specific
/// opinion is a BELIEF, not a contract). Verified: `openrouter.ai/deepseek/deepseek-v4-flash` model page (fetched
/// 2026-07-12).
const INGESTION_DEFAULT_MODEL: &str = "deepseek/deepseek-v4-flash";

/// Env var NAME carrying an OpenRouter API key (never the value — [`ApiConfig::key_env_var`]
/// docs). Conventional name OpenRouter's own docs use for OpenAI-compat client setup.
const OPENROUTER_API_KEY_ENV_VAR: &str = "OPENROUTER_API_KEY";

/// OpenRouter's OpenAI-compatible base URL. Verified: `openrouter.ai/docs/api-reference/overview`
/// (fetched 2026-07-12).
fn openrouter_base_url() -> Url {
    Url::parse("https://openrouter.ai/api/v1").expect("static OpenRouter base URL is valid")
}

/// Default `HarnessProfile` for Claude Code, subscription-authenticated.
///
/// **No `base_url` ever** — Claude Code's subscription auth path only speaks to
/// Anthropic's own endpoint; pointing it at OpenRouter is unsupported (SPEC UB4).
///
/// **No `--bare` — deliberate (dev ruling 2026-08-07).** `claude --help`: under `--bare`
/// "Anthropic auth is strictly ANTHROPIC_API_KEY or apiKeyHelper via --settings (OAuth and
/// keychain are never read)". Pairing it with [`AuthMode::Subscription`] + empty
/// `key_env_var` left this default authenticable by NEITHER path. Hylla is a harness of
/// harnesses: subscription/OAuth = the default, and for CONSUMER / USER-DEFINED profiles Hylla
/// never dictates auth mode/cwd/flags — a user wanting `--bare` (hence API-key auth) adds it via
/// the tuple's user-customizable `headless_cmd`/`args` ([`HarnessProfile`] docs). Scoped
/// deliberately: the agents Hylla LAUNCHES ITSELF are constrained (RunDir cwd, pinned MCP seed,
/// tool floor) — this seed is the consumer surface, not that one.
///
/// COST, stated plainly: dropping `--bare` also drops the settings/hooks/skills/plugin/
/// `.mcp.json`/`CLAUDE.md`/`~/.claude` auto-discovery suppression it provided. Replacing that
/// suppression by non-auth-breaking means is a FOLLOW-UP unit, not done here.
///
/// What remains today is config ROUTING, NOT zero-inheritance. The
/// [`crate::rundir::SeededRunDir`] cwd + EXACTLY three path-bearing flags the H4 spawn adapter
/// appends at spawn time — `--settings <path>`, `--mcp-config <path>`, `--strict-mcp-config`
/// (verbatim argv construction: `crates/hylla-harness/src/adapters/claude.rs:94-105`; they carry
/// per-run generated paths, hence absent from this default; NO other flag is appended). Scope of
/// what that buys: `--strict-mcp-config` pins the MCP server set shut, but `claude --help`
/// documents `--settings` as loading ADDITIONAL settings — keys the generated file omits still
/// resolve from user/project scope. Parent context is therefore NOT established as suppressed.
///
/// `--output-format stream-json --verbose` pairs with [`OutputMode::ClaudeJson`] (`--verbose`
/// is required to stream under `-p`, unit W9-B).
pub fn default_claude() -> HarnessProfile {
    HarnessProfile {
        prefix: Vec::new(),
        cmd: "claude".to_string(),
        headless_cmd: vec![
            "-p".to_string(),
            "--output-format".to_string(),
            "stream-json".to_string(),
            // `--output-format stream-json` under `-p` errors without `--verbose`
            // (verified live 2026-07-12) — a harness-fixed flag, so it belongs in
            // the default headless_cmd, not a test-only workaround (unit W9-B).
            "--verbose".to_string(),
        ],
        args: vec!["--model".to_string(), CLAUDE_DEFAULT_MODEL.to_string()],
        env: BTreeMap::new(),
        cwd: None,
        config_seed: ConfigSeed {
            config_dir: Utf8PathBuf::new(),
            mcp_seed: serde_json::json!({ "mcpServers": {} }),
        },
        output_mode: OutputMode::ClaudeJson,
        timeout_ms: 300_000,
        api: ApiConfig {
            auth_mode: AuthMode::Subscription,
            key_env_var: String::new(),
            base_url: None,
        },
    }
}

/// Default `HarnessProfile` for Codex, subscription (ChatGPT-auth) mode.
///
/// `codex exec --json --skip-git-repo-check` pairs with [`OutputMode::CodexJsonl`] (H4 applies
/// the `#15451` `--json`+`--output-schema`+MCP workaround; `--skip-git-repo-check` lets codex
/// launch in the isolated non-repo per-run workspace, unit W9-B). Subscription (ChatGPT) auth
/// is materialized per run by the H4 adapter, which copies a caller-supplied `auth.json` into
/// the isolated `CODEX_HOME` (never an ambient `$HOME` lookup). No `--model` arg: ChatGPT-authenticated
/// Codex sessions auto-track OpenAI's current recommended model rather than needing one
/// pinned (verified via `developers.openai.com/codex/models` + Codex CLI docs, fetched
/// 2026-07-12) — pinning here would silently drift from what "subscription default"
/// actually means for this harness. `--output-schema <path>` (run-specific) is appended
/// by the H4 adapter, like claude's path-bearing flags.
pub fn default_codex() -> HarnessProfile {
    HarnessProfile {
        prefix: Vec::new(),
        cmd: "codex".to_string(),
        headless_cmd: vec![
            "exec".to_string(),
            "--json".to_string(),
            // The isolated per-run `workspace/` is never a git repo, so `codex
            // exec` refuses to launch without this (verified live 2026-07-12) —
            // harness-fixed, moved from a test-only workaround to the default
            // headless_cmd (unit W9-B).
            "--skip-git-repo-check".to_string(),
        ],
        args: Vec::new(),
        env: BTreeMap::new(),
        cwd: None,
        config_seed: ConfigSeed {
            config_dir: Utf8PathBuf::new(),
            mcp_seed: serde_json::json!({ "mcpServers": {} }),
        },
        output_mode: OutputMode::CodexJsonl,
        timeout_ms: 300_000,
        api: ApiConfig {
            auth_mode: AuthMode::Subscription,
            key_env_var: String::new(),
            base_url: None,
        },
    }
}

/// Default `HarnessProfile` for omp (oh-my-pi), OpenRouter-backed with a good OSS model.
///
/// `auth_mode = ApiKey`, `key_env_var` carries only the env-var NAME
/// ([`OPENROUTER_API_KEY_ENV_VAR`]) — never a key value (`ApiConfig::key_env_var` docs).
/// `-p` = one-shot headless mode (`omp -p`; RESEARCH_SYNTHESIS_2026-07-07.md §2 table).
/// `--model` resolves against omp's bundled model catalog (verified:
/// `github.com/can1357/oh-my-pi/blob/main/docs/models.md`, fetched 2026-07-12).
/// `output_mode = Text`: omp's structured NDJSON-RPC (`--mode rpc`) has no dedicated
/// [`OutputMode`] variant yet (H5 scope: an `OmpRpc` parser lands with the omp adapter
/// unit); `Text` is the safe placeholder — whole stdout folds into one terminal
/// `RunEvent::Result`, never silently misparsed as another harness's format.
pub fn default_omp() -> HarnessProfile {
    HarnessProfile {
        prefix: Vec::new(),
        cmd: "omp".to_string(),
        headless_cmd: vec!["-p".to_string()],
        args: vec!["--model".to_string(), OMP_DEFAULT_MODEL.to_string()],
        env: BTreeMap::new(),
        cwd: None,
        config_seed: ConfigSeed {
            config_dir: Utf8PathBuf::new(),
            mcp_seed: serde_json::json!({ "mcpServers": {} }),
        },
        output_mode: OutputMode::Text,
        timeout_ms: 300_000,
        api: ApiConfig {
            auth_mode: AuthMode::ApiKey,
            key_env_var: OPENROUTER_API_KEY_ENV_VAR.to_string(),
            base_url: Some(openrouter_base_url()),
        },
    }
}

/// Default `HarnessProfile` for ingestion workloads — same omp/OpenRouter transport as
/// [`default_omp`], swapped to [`INGESTION_DEFAULT_MODEL`]: a mid-tier model priced well
/// below the general-purpose OSS default, matched to ingestion's higher-volume,
/// lower-per-call-stakes workload (DES-185's per-algorithm tiering, whose specific
/// opinion is a BELIEF, not a contract). A longer `timeout_ms` accommodates larger batch documents than an
/// interactive `default_omp` turn.
pub fn default_ingestion() -> HarnessProfile {
    HarnessProfile {
        args: vec!["--model".to_string(), INGESTION_DEFAULT_MODEL.to_string()],
        timeout_ms: 600_000,
        ..default_omp()
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::profile::AuthMode;

    #[test]
    fn all_defaults_pass_validate() {
        for (name, profile) in [
            ("claude", default_claude()),
            ("codex", default_codex()),
            ("omp", default_omp()),
            ("ingestion", default_ingestion()),
        ] {
            assert_eq!(profile.validate(), Ok(()), "{name} default must validate");
        }
    }

    #[test]
    fn claude_default_headless_cmd_carries_verbose_for_stream_json() {
        // W9-B acceptance #5: --verbose moved from a test-only workaround into the
        // default headless_cmd (required to stream under -p).
        let p = default_claude();
        assert!(p.headless_cmd.contains(&"--verbose".to_string()));
        assert!(p.headless_cmd.contains(&"stream-json".to_string()));
    }

    #[test]
    fn codex_default_headless_cmd_carries_skip_git_repo_check() {
        // W9-B acceptance #5: --skip-git-repo-check moved into the default
        // headless_cmd (the isolated per-run workspace is never a git repo).
        assert!(
            default_codex()
                .headless_cmd
                .contains(&"--skip-git-repo-check".to_string())
        );
    }

    #[test]
    fn no_subscription_default_combines_bare_with_subscription_auth() {
        // AUTH CONTRADICTION GUARD (dev ruling 2026-08-07): `--bare` makes claude read
        // ONLY ANTHROPIC_API_KEY/apiKeyHelper — OAuth+keychain never read. A profile that
        // declares AuthMode::Subscription (and carries no key_env_var) while passing
        // `--bare` can authenticate by NEITHER path. Covers EVERY exposed default so a
        // future one cannot silently reintroduce it.
        for (name, profile) in [
            ("claude", default_claude()),
            ("codex", default_codex()),
            ("omp", default_omp()),
            ("ingestion", default_ingestion()),
        ] {
            if profile.api.auth_mode == AuthMode::Subscription {
                assert!(
                    !profile.headless_cmd.contains(&"--bare".to_string()),
                    "{name} default: --bare disables OAuth, contradicting Subscription auth"
                );
            }
        }
    }

    #[test]
    fn claude_default_carries_no_base_url() {
        assert_eq!(
            default_claude().api.base_url,
            None,
            "SPEC UB4: no claude+OpenRouter"
        );
    }

    #[test]
    fn claude_default_is_subscription_auth() {
        assert_eq!(default_claude().api.auth_mode, AuthMode::Subscription);
    }

    #[test]
    fn codex_default_is_subscription_auth_with_no_base_url() {
        let p = default_codex();
        assert_eq!(p.api.auth_mode, AuthMode::Subscription);
        assert_eq!(p.api.base_url, None);
    }

    #[test]
    fn omp_default_is_api_key_mode_with_name_only_env_var() {
        let p = default_omp();
        assert_eq!(p.api.auth_mode, AuthMode::ApiKey);
        assert_eq!(p.api.key_env_var, OPENROUTER_API_KEY_ENV_VAR);
        // Name only — never a secret value.
        assert!(!p.api.key_env_var.contains("sk-"));
        assert_eq!(p.api.base_url, Some(openrouter_base_url()));
    }

    #[test]
    fn ingestion_default_is_cheaper_than_omp_default_model() {
        let omp = default_omp();
        let ingestion = default_ingestion();
        assert_ne!(
            omp.args, ingestion.args,
            "ingestion must pin a different model"
        );
        assert!(
            ingestion
                .args
                .contains(&INGESTION_DEFAULT_MODEL.to_string())
        );
        // Same transport as omp: OpenRouter, api-key auth, name-only env var.
        assert_eq!(ingestion.api.auth_mode, AuthMode::ApiKey);
        assert_eq!(ingestion.api.key_env_var, OPENROUTER_API_KEY_ENV_VAR);
    }

    #[test]
    fn defaults_carry_no_secret_env_values() {
        for profile in [
            default_claude(),
            default_codex(),
            default_omp(),
            default_ingestion(),
        ] {
            let json = serde_json::to_string(&profile).unwrap();
            assert!(
                !json.contains("sk-"),
                "no API key value literal in a default profile"
            );
        }
    }
}
