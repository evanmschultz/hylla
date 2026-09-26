//! `hylla ingest` skips by the `ingest.skip` row in settings.db over the shipped
//! definition, names every skipped file on both outputs, and refuses a row
//! whose literal can never match before any corpus exists.

use std::path::Path;
use std::process::{Command, Output};

use hylla_settings::SettingsDb;
use serde_json::json;

fn ingest(data_dir: &Path, repo: &Path, json: bool) -> Output {
    let embed_base_url = format!(
        "{}/v1",
        hylla_test_support::fixture_server::spawn_echo_embeddings_server(
            hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM
        )
    );
    let dim = hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM.to_string();
    let cap = hylla_test_support::fixtures::FIXTURE_MAX_INPUT_TOKENS.to_string();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hylla"));
    cmd.current_dir(repo)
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
        cmd.arg("--json");
    }
    cmd.args([
        "ingest",
        "repo",
        repo.to_str().expect("utf8 repo"),
        "--mode",
        "embeddings",
        "--artifact-id",
        "github.com/hylla-io/skip-row-fixture",
        "--branch",
        "main",
    ])
    .output()
    .expect("spawn hylla")
}

async fn declare(data_dir: &Path, row: serde_json::Value) {
    std::fs::create_dir_all(data_dir).expect("data dir");
    let path = camino::Utf8PathBuf::from_path_buf(data_dir.join("settings.db"))
        .expect("utf8 settings path");
    let db = SettingsDb::open(&path).await.expect("open settings.db");
    db.setting_set(hylla_config::SKIP_LIST_ROW, &row)
        .await
        .expect("write the skip-list row");
}

fn repo(root: &Path) -> std::path::PathBuf {
    let repo = root.join("repo");
    std::fs::create_dir_all(repo.join("node_modules")).expect("repo dirs");
    std::fs::write(repo.join("keep.txt"), "kept\n").expect("keep");
    std::fs::write(repo.join("drop.txt"), "dropped\n").expect("drop");
    std::fs::write(repo.join("node_modules/x.txt"), "vendored\n").expect("vendored");
    repo
}

#[tokio::test(flavor = "multi_thread")]
async fn a_settings_row_overrides_its_list_and_both_outputs_name_the_skips() {
    let root = tempfile::tempdir().expect("tempdir");
    let data_dir = root.path().join("state");
    let repo = repo(root.path());
    declare(&data_dir, json!({"filenames": ["drop.txt"]})).await;

    let out = ingest(&data_dir, &repo, true);
    assert!(
        out.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json stdout");
    let skip = &report["skip_list"];
    assert_eq!(
        skip["declared"]["filenames"],
        json!({"literals": ["drop.txt"], "provenance": "settings:ingest.skip"}),
        "{skip}"
    );
    assert_eq!(
        skip["declared"]["dirs"]["provenance"], "built-in default",
        "{skip}"
    );
    let mut skipped: Vec<(String, String)> = skip["skipped"]
        .as_array()
        .expect("skipped")
        .iter()
        .map(|s| {
            (
                s["path"].as_str().expect("path").to_owned(),
                s["rule"]["literal"].as_str().expect("literal").to_owned(),
            )
        })
        .collect();
    skipped.sort();
    assert_eq!(
        skipped,
        vec![
            ("drop.txt".to_owned(), "drop.txt".to_owned()),
            ("node_modules/x.txt".to_owned(), "node_modules".to_owned()),
        ]
    );

    let human = ingest(&data_dir, &repo, false);
    assert!(human.status.success());
    let line = String::from_utf8_lossy(&human.stdout);
    assert!(
        line.contains("skip list kept 2 file(s) out: file drop.txt (1), dir node_modules (1)")
            || line
                .contains("skip list kept 2 file(s) out: dir node_modules (1), file drop.txt (1)"),
        "{line}"
    );
    assert!(
        line.contains("skip list changed: filenames from settings:ingest.skip"),
        "{line}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_row_that_can_never_match_refuses_before_the_corpus_exists() {
    let root = tempfile::tempdir().expect("tempdir");
    let data_dir = root.path().join("state");
    let repo = repo(root.path());
    declare(&data_dir, json!({"extensions": [".png"]})).await;

    let out = ingest(&data_dir, &repo, true);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{stderr}");
    assert!(stderr.contains("can never match"), "{stderr}");
    assert!(
        !data_dir.join("hylla.db").exists(),
        "a refused declaration wrote a corpus"
    );
}
