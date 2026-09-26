//! Integration test: the L2 LSP gate over `hylla_graph_edit` is REFUSING a
//! Java write only because the registry declares no Java server, and `hylla
//! lsp add` — the shipped operator door — is what LIFTS it. Java ships a seeded
//! declaration, so the test REMOVES that row first to reach the undeclared half.
//!
//! IT ALSO LOCKS THE BAR: the server it declares is `jdtls`, which need not be
//! installed for this test to pass. The gate reads the registry ROW, never a
//! spawn — unlike ingest's detect, which proves runnability by spawning.
//!
//! In-process assertion is impossible: the GDD tool surface is `pub(crate)` to
//! `hylla-mcp`, and rmcp's `RequestContext`/`Peer<RoleServer>` cannot be
//! constructed outside rmcp. So the gate's two directions are only observable
//! through the real binary over MCP stdio, the harness shape
//! `serve_settings_wired.rs` establishes.
//!
//! Two serve sessions differ in EXACTLY one fact — whether `hylla lsp add java`
//! has run against the shared `settings.db`. Trust is granted before either, so
//! the post-trust gate is the only thing left that can move.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

/// Writes the serve/CLI config both processes share: one `data_dir` (hence one
/// `settings.db` for `trust`/`lsp` and the served trust gate), an in-memory
/// corpus, and a declared GDD WAL home.
fn write_config(dir: &Path) -> String {
    let path = dir.join("hylla.toml");
    std::fs::write(
        &path,
        format!(
            "data_dir = {:?}\n\n[storage]\ndb_path = \":memory:\"\n\n[gdd]\nwal_dir = {:?}\n\n{}",
            dir.join("state").to_str().expect("utf8 tempdir"),
            dir.join("gdd-wal").to_str().expect("utf8 tempdir"),
            // Serve RESOLVES the declaration; only an ingest would dial it.
            hylla_test_support::embed_content_declaration("http://127.0.0.1:1/v1"),
        ),
    )
    .expect("write config");
    path.to_str().expect("utf8 config path").to_string()
}

/// Runs the SHIPPED `hylla` binary and fails loud on a non-zero exit — the
/// operator path, never a direct settings write.
fn run_cli(config: &str, args: &[&str]) {
    let out = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args(["--config", config])
        .args(args)
        .output()
        .expect("spawn hylla");
    assert!(
        out.status.success(),
        "hylla {args:?} failed: status={:?} stdout={:?} stderr={:?}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Writes the `artifact_roots` row an ingest would, into the settings.db the
/// served gate reads. The settings file must already exist, so a wrong path
/// fails here rather than silently creating a store serve never opens.
fn record_artifact_root(settings: &Path, artifact: &str, repo: &Path) {
    assert!(
        settings.exists(),
        "precondition: `trust add` created {settings:?}"
    );
    let settings = camino::Utf8Path::new(settings.to_str().expect("utf8 settings"));
    let root = std::fs::canonicalize(repo).expect("canonicalize repo");
    let root = camino::Utf8PathBuf::from_path_buf(root).expect("utf8 repo");
    tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(async {
            hylla_settings::SettingsDb::open(settings)
                .await
                .expect("open settings.db")
                .artifact_root_set(artifact, "main", &root)
                .await
                .expect("record artifact root");
        });
}

/// Drives one unbound `hylla serve` stdio session: handshake, one `tools/call
/// hylla_graph_edit` create_file leg on `path`, stdin EOF, then the id=2
/// response.
fn graph_edit_create(config: &str, artifact: &str, path: &str, content: &str) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args(["--config", config, "serve"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hylla serve");
    {
        let mut stdin = child.stdin.take().expect("child stdin");
        let init = json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "lsp-gate-lifts-test", "version": "0.1.0"},
            },
        });
        writeln!(stdin, "{init}").expect("write initialize");
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
        )
        .expect("write initialized");
        let call = json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {
                "name": "hylla_graph_edit",
                "arguments": {
                    "artifact_id": artifact,
                    "branch": "main",
                    "leg": "create_file",
                    "path": path,
                    "content": content,
                },
            },
        });
        writeln!(stdin, "{call}").expect("write tools/call");
        stdin.flush().expect("flush stdin");
    }
    let output = child
        .wait_with_output()
        .expect("wait for serve exit on EOF");
    let stdout = String::from_utf8(output.stdout).expect("stdout utf8");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    stdout
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v.get("id") == Some(&json!(2)))
        .unwrap_or_else(|| panic!("no id=2 response; stdout={stdout:?} stderr={stderr:?}"))
}

/// Both directions of the gate, over real serve sessions: a `.java`
/// create_file refuses with the typed `lsp-unavailable` tag while no Java
/// server is declared, and the SAME call succeeds once `hylla lsp add java`
/// has registered one. Nothing else about the two calls differs.
#[test]
fn hylla_lsp_add_lifts_the_code_language_gdd_gate() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let config = write_config(tmp.path());
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&repo).expect("create repo dir");
    let repo_str = repo.to_str().expect("utf8 repo").to_string();
    let target = repo.join("GateProbe.java");
    let target_str = "GateProbe.java";
    let artifact = "github.com/hylla/lsp-gate-probe";
    let content = "class GateProbe {}\n";

    // The gate under test sits AFTER the trust gate, so trust must already pass
    // in BOTH sessions or the refusal would be the wrong one.
    run_cli(&config, &["trust", "add", &repo_str, "--dir"]);
    // File legs take root-relative paths and resolve them against the checkout
    // ingest records; this test runs no ingest, so it writes that one row.
    record_artifact_root(&tmp.path().join("state/settings.db"), artifact, &repo);
    // Java ships a declaration, so the undeclared half of the gate only exists
    // once that row is gone.
    run_cli(&config, &["lsp", "remove", "java"]);

    let refused = graph_edit_create(&config, artifact, target_str, content);
    let tag = refused
        .pointer("/error/data/hylla_error")
        .unwrap_or_else(|| panic!("refusal carries no machine tag: {refused}"));
    assert_eq!(
        tag,
        &json!("lsp-unavailable"),
        "expected the typed wire tag, got {refused}"
    );
    assert!(
        !target.exists(),
        "a refused code write must touch no disk: {target_str}"
    );

    run_cli(
        &config,
        &[
            "lsp",
            "add",
            "java",
            "--command",
            "jdtls",
            "--arg=-data",
            "--root-marker",
            "pom.xml",
        ],
    );

    let landed = graph_edit_create(&config, artifact, target_str, content);
    assert!(
        landed.get("error").is_none(),
        "gate did not lift after `hylla lsp add java`: {landed}"
    );
    let result = landed
        .get("result")
        .unwrap_or_else(|| panic!("id=2 success response missing `result`: {landed}"));
    assert_eq!(
        result.pointer("/structuredContent/path"),
        Some(&json!(target_str)),
        "expected the landed create_file path in the result: {result}"
    );
    assert_eq!(
        std::fs::read_to_string(&target).expect("created file readable"),
        content,
        "the lifted write must land the declared bytes"
    );
}
