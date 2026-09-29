//! Which languages need a language server is itself a declaration: removing a
//! code language's server row refuses its ingest, never ingests it without
//! edges, while a language declared as needing none ingests with no server.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const ARTIFACT_ID: &str = "github.com/hylla-io/requires-server-fixture";

/// Every code language the shipped declarations give a server.
const SEEDED_SERVER_LANGUAGES: [&str; 10] = [
    "c",
    "cpp",
    "csharp",
    "go",
    "java",
    "javascript",
    "python",
    "rust",
    "tsx",
    "typescript",
];

fn hylla(data_dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hylla"))
        .env("HOME", data_dir.with_file_name("home"))
        .env("HYLLA_DATA_DIR", data_dir)
        .args(args)
        .output()
        .expect("spawn hylla")
}

fn ok(out: &Output, what: &str) {
    assert!(
        out.status.success(),
        "setup: `{what}` failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A seeded data dir with `languages`' server rows removed, plus a repo
/// holding `files`.
fn world(root: &Path, files: &[(&str, &str)], removed: &[&str]) -> (PathBuf, PathBuf) {
    let data_dir = root.join("state");
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).expect("repo dir");
    for (name, body) in files {
        std::fs::write(repo.join(name), body).expect("write fixture file");
    }
    ok(&hylla(&data_dir, &["lsp", "list"]), "hylla lsp list");
    for language in removed {
        ok(
            &hylla(&data_dir, &["lsp", "remove", language]),
            &format!("hylla lsp remove {language}"),
        );
    }
    (data_dir, repo)
}

/// `hylla ingest repo --mode embeddings` against a fixture embedding server,
/// so a refusal can only come from server detection, never a missing
/// embedding declaration.
fn ingest(data_dir: &Path, repo: &Path, json: bool) -> Output {
    let embed_base_url = format!(
        "{}/v1",
        hylla_test_support::fixture_server::spawn_echo_embeddings_server(
            hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM
        )
    );
    let dim = hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM.to_string();
    let cap = hylla_test_support::fixtures::FIXTURE_MAX_INPUT_TOKENS.to_string();
    let mut command = Command::new(env!("CARGO_BIN_EXE_hylla"));
    command
        .current_dir(repo)
        .env("HOME", data_dir.with_file_name("home"))
        .env("HYLLA_DATA_DIR", data_dir)
        .env(
            "HYLLA_MODELS__EMBED_CONTENT__MODEL",
            "fixture/text-embedding-fixture",
        )
        .env("HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM", &dim)
        .env("HYLLA_MODELS__EMBED_CONTENT__MAX_INPUT_TOKENS", &cap)
        .env("HYLLA_MODELS__EMBED_CONTENT__MARGIN", "0")
        .env("HYLLA_MODELS__EMBED_CONTENT__TOKENIZER", "cl100k_base")
        .env("HYLLA_MODELS__EMBED_CONTENT__FALLBACK_POLICY", "split")
        .env("HYLLA_PROVIDERS__FIXTURE__BASE_URL", &embed_base_url)
        .env("HYLLA_PROVIDERS__FIXTURE__AUTH_MODE", "none")
        .env("HYLLA_PROVIDERS__FIXTURE__TIMEOUT_MS", "30000")
        .env("HYLLA_PROVIDERS__FIXTURE__CONNECT_TIMEOUT_MS", "5000");
    if json {
        command.arg("--json");
    }
    command
        .args([
            "ingest",
            "repo",
            repo.to_str().expect("utf8 repo"),
            "--mode",
            "embeddings",
            "--artifact-id",
            ARTIFACT_ID,
            "--branch",
            "main",
            "--type",
            "code",
            "--prompt-profile",
            "default",
        ])
        .output()
        .expect("spawn hylla")
}

/// Asserts the ingest refused `language` with the typed missing-server error,
/// naming the language and how to declare its server, having tried none.
fn assert_refused_with_no_server_declared(out: &Output, language: &str) {
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "{language} ingested with no {language} server declared: stderr={stderr}"
    );
    assert!(
        stderr.contains(&format!("`{language}`"))
            && stderr.contains(&format!("hylla lsp add {language}")),
        "refusal must name {language} and how to declare its server: {stderr}"
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "stdout is not one JSON document ({e}): {}",
            String::from_utf8_lossy(&out.stdout)
        )
    });
    let error = &report["error"];
    assert_eq!(error["type"], "language_server_missing", "{report}");
    assert_eq!(error["language"], language, "{report}");
    assert_eq!(
        error["expected"].as_array().map(Vec::len),
        Some(0),
        "no server is declared, so none was tried: {report}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn removed_rust_server_row_refuses_rust_ingest_naming_rust_and_lsp_add() {
    let root = tempfile::tempdir().expect("tempdir");
    let (data_dir, repo) = world(
        root.path(),
        &[("lib.rs", "pub fn f() -> u32 {\n    1\n}\n")],
        &["rust"],
    );
    assert_refused_with_no_server_declared(&ingest(&data_dir, &repo, true), "rust");
}

/// No Ruby server answers call hierarchy (ruby-lsp advertises no
/// `callHierarchyProvider` and answers `prepareCallHierarchy` with
/// method-not-found), so none ships: a Ruby file refuses with the typed
/// missing-server error before any server starts, rather than ingesting with
/// no `calls` edges or sending the user to install a server that cannot serve.
#[tokio::test(flavor = "multi_thread")]
async fn ruby_ships_no_server_so_its_ingest_refuses_naming_lsp_add() {
    let root = tempfile::tempdir().expect("tempdir");
    let (data_dir, repo) = world(
        root.path(),
        &[("lib.rb", "def area(side)\n  side * side\nend\n")],
        &[],
    );
    assert_refused_with_no_server_declared(&ingest(&data_dir, &repo, true), "ruby");
}

#[tokio::test(flavor = "multi_thread")]
async fn markdown_only_repo_ingests_with_no_server_declared() {
    let root = tempfile::tempdir().expect("tempdir");
    let (data_dir, repo) = world(
        root.path(),
        &[("README.md", "# Title\n\nSome prose.\n")],
        &SEEDED_SERVER_LANGUAGES,
    );
    let listed = hylla(&data_dir, &["--json", "lsp", "list"]);
    ok(&listed, "hylla lsp list");
    let listing: serde_json::Value = serde_json::from_slice(&listed.stdout).expect("lsp list json");
    assert_eq!(
        listing["entries"].as_array().map(Vec::len),
        Some(0),
        "precondition: every server row removed: {listing}"
    );
    let out = ingest(&data_dir, &repo, false);
    assert!(
        out.status.success(),
        "markdown needs no server yet its ingest failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
