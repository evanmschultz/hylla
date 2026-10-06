//! Drives `scripted_enrichment_agent` against a REAL `hylla serve` over a real on-disk corpus and
//! proves the drain landed in the database, not in the agent's own report.
//!
//! Lives in `hylla-cli` because the upstream the agent must talk to is the real binary, and
//! `CARGO_BIN_EXE_hylla` exists only here. The agent itself is built through
//! `hylla_test_support::build_scripted_enrichment_agent`, since cargo never builds a dependency
//! package's binaries.

use std::path::Path;
use std::process::{Command, Stdio};

use hylla_model::{ArtifactRef, NodeId, Scope};
use serde_json::{Value, json};

/// The artifact the drain fixture is ingested under.
const ARTIFACT: &str = "github.com/hylla-io/scripted-agent-drain-fixture";

/// Write a `hylla.toml` naming an on-disk corpus plus a live embeddings declaration, and return it.
fn write_config(dir: &Path, db_path: &Path) -> std::path::PathBuf {
    // Bound in the parent: ingest DIALS this, serve only resolves it.
    let embed_base_url = hylla_test_support::fixture_server::spawn_echo_embeddings_server(
        hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM,
    );
    let config_path = dir.join("hylla.toml");
    std::fs::write(
        &config_path,
        format!(
            // `data_dir` is load-bearing: without it both spawned processes open the REAL user
            // settings.db, which makes this test fail on whatever another lane migrated.
            "data_dir = {:?}\n\n[storage]\ndb_path = {:?}\n{}",
            dir.join("state").to_str().expect("utf8 tmp path"),
            db_path.to_str().expect("utf8 tmp path"),
            hylla_test_support::embed_content_declaration(&format!("{embed_base_url}/v1")),
        ),
    )
    .expect("write config");
    config_path
}

/// Seed the run dir's `.mcp.json` with the ONE upstream the agent is allowed to open: the real
/// `hylla serve` bound to this test's config. Shape matches `hylla_harness::seed_mcp_config`.
fn seed_mcp_config(run_dir: &Path, config_path: &Path) -> std::path::PathBuf {
    let mcp_path = run_dir.join("mcp.json");
    let seed = json!({
        "mcpServers": {
            "hylla": {
                "command": env!("CARGO_BIN_EXE_hylla"),
                "args": ["--config", config_path.to_str().unwrap(), "serve"],
            }
        }
    });
    std::fs::write(&mcp_path, serde_json::to_string_pretty(&seed).unwrap())
        .expect("write mcp config");
    mcp_path
}

/// Ingest a two-level containment fixture: one file containing one function, in a crate so its
/// language server can load it.
///
/// The FUNCTION is ready first; the FILE only becomes ready once its child carries a summary, so
/// this is exactly the chain a single-pass agent leaves half done.
fn ingest_two_level_fixture(dir: &Path, config_path: &Path) {
    let repo_dir = dir.join("repo");
    std::fs::create_dir_all(&repo_dir).expect("create repo dir");
    hylla_test_support::fixtures::write_rust_crate(
        &repo_dir,
        "pub fn scriptedagentdraintarget() -> u32 {\n    7\n}\n",
    );

    // `embeddings`, never the `full` default: this setup MUST leave the nodes
    // unsummarized, because unsummarized nodes are the work the agent under
    // test exists to drain. An enrichment route here would consume the chain
    // before the agent ever saw it.
    let ingest = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args([
            "--config",
            config_path.to_str().unwrap(),
            "ingest",
            "repo",
            repo_dir.to_str().unwrap(),
            "--mode",
            "embeddings",
            "--artifact-id",
            ARTIFACT,
            "--branch",
            "main",
            "--type",
            "code",
            "--prompt-profile",
            "default",
        ])
        .output()
        .expect("run hylla ingest");
    assert!(
        ingest.status.success(),
        "hylla ingest failed: stdout={} stderr={}",
        String::from_utf8_lossy(&ingest.stdout),
        String::from_utf8_lossy(&ingest.stderr)
    );
}

/// Run the agent with the given config path and task, returning its output.
fn run_agent(mcp_config: &Path, task: &Value) -> std::process::Output {
    let agent =
        hylla_test_support::build_scripted_enrichment_agent(Path::new(env!("CARGO_BIN_EXE_hylla")));
    Command::new(agent)
        .args(["--mcp-config", mcp_config.to_str().unwrap()])
        .arg(task.to_string())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("run scripted_enrichment_agent")
}

/// Acceptance 1 + 2: the agent drains a two-level containment chain and every node it was offered
/// carries a persisted summary read back through a FRESH storage handle.
#[test]
fn scripted_agent_drains_a_two_level_chain_into_the_corpus() {
    let workdir = tempfile::tempdir().expect("tempdir");
    let db_path = workdir.path().join("hylla.sqlite3");
    let config_path = write_config(workdir.path(), &db_path);
    ingest_two_level_fixture(workdir.path(), &config_path);

    let mcp_config = seed_mcp_config(workdir.path(), &config_path);
    let output = run_agent(
        &mcp_config,
        &json!({"artifact_id": ARTIFACT, "branch": "main", "version_pin": "@LATEST"}),
    );
    assert!(
        output.status.success(),
        "agent exited non-zero: stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let report: Value = serde_json::from_str(
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .last()
            .expect("agent printed a report"),
    )
    .expect("agent report is JSON");
    let offered: Vec<String> = report["submitted"]
        .as_array()
        .expect("report carries a submitted array")
        .iter()
        .map(|id| id.as_str().expect("node id is a string").to_owned())
        .collect();
    assert!(!offered.is_empty(), "the ready feed offered nothing at all");

    // FRESH handle over the same on-disk corpus: the verdict comes from the database, never from
    // the agent's account of itself.
    let scope = Scope::Artifact(ArtifactRef::new(ARTIFACT, "main").expect("valid artifact ref"));
    let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
    let kinds: Vec<String> = runtime.block_on(async {
        let storage = hylla_storage_sqlite::SqliteStorage::open_local(&db_path)
            .await
            .expect("reopen the corpus");
        let mut kinds = Vec::new();
        for id in &offered {
            // `NodeId` has no public string constructor; its serde form IS the string.
            let node_id: NodeId = serde_json::from_value(json!(id)).expect("node id");
            let node = storage
                .get_node(&scope, &node_id)
                .await
                .unwrap_or_else(|err| panic!("offered node `{id}` is not in the corpus: {err}"));
            let enrichment = node
                .enrichment
                .unwrap_or_else(|| panic!("offered node `{id}` carries NO persisted enrichment"));
            assert_eq!(
                enrichment.summary,
                format!("scripted grounded summary of {id}"),
                "node `{id}` carries someone else's summary"
            );
            kinds.push(node.core.kind.to_string());
        }
        kinds
    });

    // The DRAIN property: a single-pass agent summarizes the leaf and never sees the parent, which
    // only enters the ready feed after that leaf is submitted.
    let lowered: Vec<String> = kinds.iter().map(|kind| kind.to_ascii_lowercase()).collect();
    assert!(
        lowered.iter().any(|kind| kind.contains("function")),
        "no offered node was a function — the leaf level was never summarized: {kinds:?}"
    );
    assert!(
        lowered.iter().any(|kind| kind.contains("file")),
        "no offered node was a file — the frontier was sampled, not drained: {kinds:?}"
    );
}

/// Acceptance 3: a refused wire call exits non-zero naming the method, and submits nothing.
#[test]
fn scripted_agent_fails_loud_on_a_refused_wire_call() {
    let workdir = tempfile::tempdir().expect("tempdir");
    let db_path = workdir.path().join("hylla.sqlite3");
    let config_path = write_config(workdir.path(), &db_path);
    ingest_two_level_fixture(workdir.path(), &config_path);

    let mcp_config = seed_mcp_config(workdir.path(), &config_path);
    // An unresolvable pin. Chosen over an unknown artifact, which is NOT a refusal — that answers
    // with an empty frontier, which is a legitimate completed drain.
    let output = run_agent(
        &mcp_config,
        &json!({
            "artifact_id": ARTIFACT,
            "branch": "main",
            "version_pin": "snapshot:not-a-number",
        }),
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "a refused call must not be reported as a completed drain: stdout={} stderr={stderr}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        stderr.contains("hylla_enrichment_ready"),
        "the refusal did not name the wire method that failed: {stderr}"
    );
    assert!(
        !String::from_utf8_lossy(&output.stdout).contains("submitted"),
        "a refused run printed a drain report"
    );
}

/// Acceptance 4: the run dir's MCP config is the ONLY source of the upstream. Remove it and the
/// agent refuses by name — it never falls back to a compiled program or a PATH lookup of `hylla`.
#[test]
fn scripted_agent_refuses_without_the_run_dir_mcp_config() {
    let workdir = tempfile::tempdir().expect("tempdir");
    let absent = workdir.path().join("mcp.json");
    let output = run_agent(&absent, &json!({"artifact_id": ARTIFACT, "branch": "main"}));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "an absent MCP config must not spawn anything: stderr={stderr}"
    );
    assert!(
        stderr.contains(absent.to_str().unwrap()),
        "the refusal did not name the absent config: {stderr}"
    );
}
