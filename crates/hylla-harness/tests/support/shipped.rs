//! The SHIPPED harness profiles, read from the one declaration Hylla seeds them from, so a live
//! test runs what a fresh install runs.
//!
//! `hylla-harness` takes no `hylla-settings` edge, so the seed file is read directly and split the
//! way the runtime's route lowering splits a stored `argv`. That split is a second copy of
//! `hylla_runtime::routes::to_harness_profile`, so `hylla-runtime/tests/it/shipped_lowering_lock.rs`
//! includes this file and fails the moment the two disagree on any shipped profile.

use std::collections::BTreeMap;

use hylla_harness::HarnessProfile;
use hylla_harness::profile::{ApiConfig, AuthMode, ConfigSeed, OutputMode};

const SEED: &str = include_str!("../../../hylla-settings/seed/harness_profiles.json");
const ROUTES: &str = include_str!("../../../hylla-settings/seed/agent_routes.json");

/// The model the shipped route `agent_type` declares.
///
/// # Panics
/// When no shipped route has that key.
#[allow(
    dead_code,
    reason = "each test binary compiles this module; not all read a route"
)]
pub fn seeded_model(agent_type: &str) -> String {
    let routes: Vec<serde_json::Value> = serde_json::from_str(ROUTES).expect("the seed parses");
    routes
        .iter()
        .find(|r| r["agent_type"] == agent_type)
        .and_then(|r| r["model"].as_str())
        .unwrap_or_else(|| panic!("no shipped route {agent_type}"))
        .to_owned()
}

/// The shipped profile `name`, its model placeholder filled with `model`. `env` stays empty: it
/// holds spawn-time values, and the seed declares only the NAMES a spawn passes.
///
/// # Panics
/// On a seed this reader does not understand — the seed changed shape and this reader must follow.
pub fn shipped(name: &str, model: &str) -> HarnessProfile {
    let seeds: Vec<serde_json::Value> = serde_json::from_str(SEED).expect("the seed parses");
    let d = &seeds
        .iter()
        .find(|s| s["name"] == name)
        .unwrap_or_else(|| panic!("{name} ships"))["declaration"];
    let argv: Vec<String> = d["argv"]
        .as_array()
        .expect("argv is an array")
        .iter()
        .map(|a| {
            a.as_str()
                .expect("argv is strings")
                .replace("{model}", model)
        })
        .collect();
    let (cmd, args) = argv.split_first().expect("argv names a program");
    let text = |k: &str| d[k].as_str().map(str::to_owned);
    HarnessProfile {
        prefix: Vec::new(),
        cmd: cmd.clone(),
        headless_cmd: Vec::new(),
        args: args.to_vec(),
        env: BTreeMap::new(),
        cwd: text("cwd").map(Into::into),
        config_seed: ConfigSeed {
            config_dir: text("config_dir").expect("config_dir").into(),
            mcp_seed: d["mcp_seed"].clone(),
        },
        output_mode: match d["output_mode"].as_str() {
            Some("json") => OutputMode::ClaudeJson,
            Some("jsonl") => OutputMode::CodexJsonl,
            Some("text") => OutputMode::Text,
            other => panic!("unknown output_mode {other:?}"),
        },
        timeout_ms: d["timeout_ms"].as_u64().expect("timeout_ms"),
        api: ApiConfig {
            auth_mode: match d["api_auth_mode"].as_str() {
                Some("subscription") => AuthMode::Subscription,
                Some("api_key") => AuthMode::ApiKey,
                Some("none") => AuthMode::None,
                other => panic!("unknown api_auth_mode {other:?}"),
            },
            key_env_var: text("api_key_env_var").unwrap_or_default(),
            base_url: text("api_base_url").map(|u| u.parse().expect("base url")),
        },
    }
}
