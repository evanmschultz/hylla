//! WHERE `hylla serve` KEEPS ITS GDD WRITE-AHEAD LOG WHEN NONE IS DECLARED.
//!
//! The log must land under the data dir, never under the dir `serve` was started from: that dir
//! is whatever checkout the server happens to run in. Every other serve test that edits declares
//! its own `gdd.wal_dir`, so only this one reaches the default.
//!
//! The oracle is the filesystem after one real `hylla_graph_edit` create_file over the shipped
//! binary: the edit landed, `<data_dir>/gdd-wal` exists, and the start dir is still empty.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

const ARTIFACT: &str = "github.com/hylla-io/gdd-wal-default";

/// A config naming a data dir and NO `[gdd]` section, so the WAL home is the default.
fn write_config(dir: &Path) -> String {
    let path = dir.join("hylla.toml");
    std::fs::write(
        &path,
        format!(
            "data_dir = {:?}\n\n[storage]\ndb_path = \":memory:\"\n\n{}",
            dir.join("state").to_str().expect("utf8 tempdir"),
            // Serve resolves the declaration; nothing here embeds.
            hylla_test_support::embed_content_declaration("http://127.0.0.1:1/v1"),
        ),
    )
    .expect("write config");
    path.to_str().expect("utf8 config path").to_string()
}

fn run_cli(config: &str, cwd: &Path, args: &[&str]) {
    let out = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args(["--config", config])
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("spawn hylla");
    assert!(
        out.status.success(),
        "hylla {args:?} failed: stderr={:?}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// The `artifact_roots` row an ingest would write: file legs resolve root-relative paths
/// against it, and this test runs no ingest.
fn record_artifact_root(settings: &Path, repo: &Path) {
    assert!(
        settings.exists(),
        "precondition: `trust add` created {settings:?}"
    );
    let settings = camino::Utf8Path::new(settings.to_str().expect("utf8 settings"));
    let root = camino::Utf8PathBuf::from_path_buf(std::fs::canonicalize(repo).expect("repo"))
        .expect("utf8 repo");
    tokio::runtime::Runtime::new()
        .expect("runtime")
        .block_on(async {
            hylla_settings::SettingsDb::open(settings)
                .await
                .expect("open settings.db")
                .artifact_root_set(ARTIFACT, "main", &root)
                .await
                .expect("record artifact root");
        });
}

/// One `hylla serve` session started in `cwd`: handshake, one create_file leg, stdin EOF, then
/// the id=2 response.
fn graph_edit_create(config: &str, cwd: &Path, path: &str, content: &str) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .args(["--config", config, "serve"])
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hylla serve");
    {
        let mut stdin = child.stdin.take().expect("child stdin");
        for message in [
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "gdd-wal-default", "version": "0.1.0"},
            }}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
                "name": "hylla_graph_edit",
                "arguments": {
                    "artifact_id": ARTIFACT,
                    "branch": "main",
                    "leg": "create_file",
                    "path": path,
                    "content": content,
                },
            }}),
        ] {
            writeln!(stdin, "{message}").expect("write to serve");
        }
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

/// With no `gdd.wal_dir` declared, an edit over `serve` keeps its log in `<data_dir>/gdd-wal`,
/// and the dir `serve` was started from stays empty.
#[test]
fn an_undeclared_gdd_wal_lands_under_the_data_dir_not_the_cwd() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let config = write_config(tmp.path());
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&repo).expect("create repo dir");
    let cwd = tempfile::tempdir().expect("cwd tempdir");
    let content = "# Notes\n\nwhere does the log go\n";

    run_cli(
        &config,
        cwd.path(),
        &["trust", "add", repo.to_str().expect("utf8"), "--dir"],
    );
    record_artifact_root(&tmp.path().join("state/settings.db"), &repo);

    let response = graph_edit_create(&config, cwd.path(), "notes.md", content);
    assert!(
        response.get("error").is_none() && response["result"]["isError"] != json!(true),
        "the edit did not land: {response}"
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("notes.md")).expect("the edit wrote the file"),
        content
    );
    assert!(
        tmp.path().join("state/gdd-wal").is_dir(),
        "no write-ahead log under the data dir"
    );
    let left: Vec<_> = std::fs::read_dir(cwd.path())
        .expect("read cwd")
        .map(|entry| entry.expect("entry").file_name())
        .collect();
    assert!(left.is_empty(), "serve wrote into its start dir: {left:?}");
}
