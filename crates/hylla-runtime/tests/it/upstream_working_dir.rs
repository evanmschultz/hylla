//! A SERVER A RUN STARTS FOR ITSELF RUNS IN ITS OWN RUNDIR, NEVER IN THE RUNNER'S WORKING DIR.
//!
//! The runner's working dir is whatever checkout the run was launched from; a server started there
//! writes into that tree. The oracle is the directory the probed server itself reports, written
//! out by the server before it answers.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::json;
use time::OffsetDateTime;

use hylla_harness::RunDir;
use hylla_runtime::serve_binding::RunServe;
use hylla_runtime::step::probe_route_inputs;
use hylla_settings::{
    AgentRouteRow, ApiAuthMode, HarnessProfile as DeclaredProfile,
    OutputMode as DeclaredOutputMode, SettingsDb,
};
use hylla_test_support::warm_up::write_admitted_script;
use hylla_workflow::{
    DEFINITION_SCHEMA_VERSION, Graph, Inputs, Node, PromptKey, WorkflowDefinition,
};

const AGENT_TYPE: &str = "enrichment";
const PROFILE: &str = "upstream-working-dir";
const GATE: &str = "/opt/hylla/bin/hylla";

/// A server that writes its own working dir to `<dir>/probe-cwd`, then answers the handshake and
/// `tools/list` with no tools.
fn write_recording_server(dir: &Path) -> PathBuf {
    write_server(dir, "")
}

/// [`write_recording_server`], running `before_initialize` before it answers the handshake.
fn write_server(dir: &Path, before_initialize: &str) -> PathBuf {
    let path = dir.join("server.sh");
    // Started once here, so the probe's own limit does not pay the OS's check of a new file; that
    // start ends before the server records its working dir.
    write_admitted_script(
        &path,
        &format!(
            "#!/bin/sh\npwd -P > '{record}'\n\
             while IFS= read -r line; do\n  case \"$line\" in\n    \
             *'\"initialize\"'*) {before_initialize} printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{}}}}' ;;\n    \
             *'\"tools/list\"'*) printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"tools\":[]}}}}' ;;\n  \
             esac\ndone\n",
            record = dir.join("probe-cwd").display()
        ),
    );
    path
}

fn declared_profile(base: &str) -> DeclaredProfile {
    DeclaredProfile {
        name: PROFILE.to_string(),
        argv: vec![
            "/bin/true".to_string(),
            format!("--model={}", hylla_settings::MODEL_PLACEHOLDER),
        ],
        env: BTreeMap::new(),
        env_names: Vec::new(),
        cwd: None,
        config_dir: RunDir::new(base, "cfg").workspace(),
        mcp_seed: Some(json!({ "mcpServers": {} })),
        output_mode: DeclaredOutputMode::Text,
        timeout_ms: 30_000,
        api_auth_mode: ApiAuthMode::Subscription,
        api_key_env_var: None,
        api_base_url: None,
        updated_at: OffsetDateTime::UNIX_EPOCH,
    }
}

fn definition() -> WorkflowDefinition {
    WorkflowDefinition {
        id: "wf-upstream-working-dir".to_string(),
        name: "upstream working dir".to_string(),
        schema_version: DEFINITION_SCHEMA_VERSION,
        graph: Graph {
            nodes: vec![Node::Agent {
                id: "solo".to_string(),
                agent_type: AGENT_TYPE.to_string(),
                prompt: PromptKey::new("upstream-working-dir-prompts", AGENT_TYPE, "summarize"),
                inputs: Inputs::new(),
                gate: None,
                for_each: None,
            }],
            edges: Vec::new(),
        },
        subscriptions: Vec::new(),
        hook_kinds: Vec::new(),
        board: None,
    }
}

mod real_program {
    use super::*;

    /// The probe starts the route's server inside a RunDir under the run root, not in this process's
    /// working dir, and the tree is gone once the probe is done. The driver it hands back carries the
    /// same run root, so the server a drive starts gets its own RunDir too.
    #[tokio::test]
    async fn a_probed_server_runs_in_a_run_dir_under_the_run_root() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = tmp.path().to_str().expect("utf8 tempdir").to_string();
        let server = write_recording_server(tmp.path());
        let settings = declared_settings(&base, &server).await;

        let run_root = format!("{base}/agent-runs");
        let serve = run_serve(&base);
        let inputs = probe_route_inputs(
            &settings,
            &definition(),
            std::time::Duration::from_secs(30),
            &serve,
            &run_root,
        )
        .await
        .expect("the recording server answers the probe");

        let seen = std::fs::read_to_string(tmp.path().join("probe-cwd")).expect("the server ran");
        let seen = PathBuf::from(seen.trim_end());
        let runs = tmp
            .path()
            .canonicalize()
            .expect("canonical base")
            .join("agent-runs/runs");
        assert!(
            seen.starts_with(&runs) && seen.ends_with("workspace"),
            "the probed server ran in {}, not a RunDir under {}",
            seen.display(),
            runs.display()
        );
        let own = std::env::current_dir()
            .expect("cwd")
            .canonicalize()
            .expect("canonical");
        assert_ne!(seen, own, "the probe inherited this process's working dir");
        assert!(
            !seen.exists(),
            "the probe's run dir outlived the probe: {}",
            seen.display()
        );

        let driver = inputs[AGENT_TYPE]
            .driver
            .as_ref()
            .expect("a probed route carries its driver");
        assert_eq!(driver.run_root, run_root);
    }

    /// The probe is a blocking stdio exchange, so it runs off the async runtime: on a one-thread
    /// runtime a ticking task keeps advancing while a slow server is still being probed. Run on the
    /// worker, the probe would stall every task on that worker for as long as the server takes.
    #[tokio::test(flavor = "current_thread")]
    async fn a_slow_probe_leaves_the_runtime_free() {
        const SLOW: std::time::Duration = std::time::Duration::from_millis(1500);
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = tmp.path().to_str().expect("utf8 tempdir").to_string();
        let server = write_server(tmp.path(), "/bin/sleep 1.5;");
        let settings = declared_settings(&base, &server).await;
        let run_root = format!("{base}/agent-runs");
        let serve = run_serve(&base);

        let ticks = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = std::sync::Arc::clone(&ticks);
        let ticker = tokio::spawn(async move {
            for _ in 0..10_000 {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        });
        let started = std::time::Instant::now();
        probe_route_inputs(
            &settings,
            &definition(),
            std::time::Duration::from_secs(30),
            &serve,
            &run_root,
        )
        .await
        .expect("the slow server answers the probe");
        let took = started.elapsed();
        let ticked = ticks.load(std::sync::atomic::Ordering::Relaxed);
        ticker.abort();

        assert!(
            took >= SLOW,
            "the server answered in {took:?}, before its own delay"
        );
        // A free runtime ticks about 150 times while the server sleeps; a blocked one ticks only
        // around the probe's own awaits.
        assert!(
            ticked >= 20,
            "the runtime ticked {ticked} times in a {took:?} probe: the probe held its worker"
        );
    }
}

/// The route `server` serves, declared in a fresh settings.db under `base`.
async fn declared_settings(base: &str, server: &Path) -> SettingsDb {
    let settings = SettingsDb::open(format!("{base}/settings.db").as_str())
        .await
        .expect("open settings.db");
    settings
        .harness_upsert(&declared_profile(base))
        .await
        .expect("persist the harness row");
    settings
        .deny_set_set(
            "upstream-working-dir-floor",
            &json!({ "deny": ["Bash"], "argv_allow": ["/bin/true", "--model"] }).to_string(),
        )
        .await
        .expect("declare the floor");
    settings
        .routes_set(&AgentRouteRow {
            agent_type: AGENT_TYPE.to_string(),
            kind: "claude".to_string(),
            profile_name: Some(PROFILE.to_string()),
            model: "seed-model".to_string(),
            base_policy_ref: "enrichment".to_string(),
            upstream_command: server.to_str().expect("utf8").to_string(),
            upstream_args: Vec::new(),
            upstream_env_names: Vec::new(),
            updated_at: OffsetDateTime::UNIX_EPOCH,
            deny_set_ref: Some("upstream-working-dir-floor".to_string()),
            effort: None,
            max_turns: None,
        })
        .await
        .expect("persist the route row");
    settings
}

fn run_serve(base: &str) -> RunServe {
    RunServe::new(
        format!("{base}/data"),
        None,
        hylla_runtime::GateProgram::new(GATE).expect("absolute"),
    )
}
