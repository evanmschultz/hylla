//! `hylla ingest` over code whose declared language server cannot run reaches
//! the user as the real `hylla` binary renders it: a non-zero exit, the server
//! and its install hint verbatim on stderr, and under `--json` a typed error
//! object on stdout a script branches on without parsing prose.

use std::path::Path;
use std::process::{Command, Output};

use hylla_settings::{LspServer, SettingsDb};

const ABSENT_SERVER: &str = "hylla-cli-absent-language-server";
const INSTALL_HINT: &str = "cargo install hylla-cli-absent-language-server";
const ARTIFACT_ID: &str = "github.com/hylla-io/missing-server-fixture";

fn hylla(data_dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hylla"))
        .env("HOME", data_dir.with_file_name("home"))
        .env("HYLLA_DATA_DIR", data_dir)
        .args(args)
        .output()
        .expect("spawn hylla")
}

/// A data dir whose settings.db declares rust's server as an absent command,
/// plus a one-file Rust repo to ingest.
async fn world(root: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let data_dir = root.join("state");
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).expect("repo dir");
    std::fs::write(repo.join("lib.rs"), "pub fn f() -> u32 {\n    1\n}\n").expect("write source");
    // Seed first, so the declaration below overrides the shipped row rather
    // than being shadowed by it.
    let seeded = hylla(&data_dir, &["--json", "lsp", "list"]);
    assert!(
        seeded.status.success(),
        "setup: `hylla lsp list` failed: {}",
        String::from_utf8_lossy(&seeded.stderr)
    );
    let path = camino::Utf8PathBuf::from_path_buf(data_dir.join("settings.db"))
        .expect("utf8 settings path");
    SettingsDb::open(&path)
        .await
        .expect("setup: open settings.db")
        .lsp_set(&LspServer {
            language: "rust".to_owned(),
            command: ABSENT_SERVER.to_owned(),
            args: vec![],
            root_markers: None,
            install_hint: Some(INSTALL_HINT.to_owned()),
        })
        .await
        .expect("setup: declare an absent rust server");
    (data_dir, repo)
}

fn ingest_args(repo: &str, json: bool) -> Vec<&str> {
    let mut args = Vec::new();
    if json {
        args.push("--json");
    }
    args.extend([
        "ingest",
        "repo",
        repo,
        "--mode",
        "structural",
        "--artifact-id",
        ARTIFACT_ID,
        "--branch",
        "main",
        "--type",
        "code",
        "--prompt-profile",
        "default",
    ]);
    args
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_server_prints_hint_on_stderr_and_exits_non_zero() {
    let root = tempfile::tempdir().expect("tempdir");
    let (data_dir, repo) = world(root.path()).await;
    let out = hylla(&data_dir, &ingest_args(repo.to_str().expect("utf8"), false));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "ingest succeeded: stderr={stderr}");
    assert!(
        stderr.contains(ABSENT_SERVER) && stderr.contains(INSTALL_HINT),
        "stderr does not carry the server and its install hint verbatim: {stderr}"
    );
    assert!(
        out.stdout.is_empty(),
        "a failed human-mode ingest wrote to stdout: {}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_server_json_is_a_typed_error_object() {
    let root = tempfile::tempdir().expect("tempdir");
    let (data_dir, repo) = world(root.path()).await;
    let out = hylla(&data_dir, &ingest_args(repo.to_str().expect("utf8"), true));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "ingest succeeded: stderr={stderr}");
    assert!(
        stderr.contains(INSTALL_HINT),
        "--json must not move the refusal off stderr: {stderr}"
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "stdout is not one JSON document ({e}): {}",
            String::from_utf8_lossy(&out.stdout)
        )
    });
    assert_eq!(report["kind"], "Error", "{report}");
    let error = &report["error"];
    assert_eq!(error["type"], "language_server_missing", "{report}");
    assert_eq!(error["language"], "rust", "{report}");
    let expected = error["expected"].as_array().expect("expected[]");
    assert_eq!(expected.len(), 1, "{report}");
    assert_eq!(expected[0]["command"], ABSENT_SERVER, "{report}");
    assert_eq!(expected[0]["install_hint"], INSTALL_HINT, "{report}");
    assert!(
        report["message"]
            .as_str()
            .is_some_and(|m| m.contains(INSTALL_HINT)),
        "{report}"
    );
}
