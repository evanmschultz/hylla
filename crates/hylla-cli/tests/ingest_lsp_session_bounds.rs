//! The language-server session bounds `hylla ingest` observes are the ones
//! declared in settings.db: a tiny declared `initialize_timeout_ms` is the
//! bound that fires against a server that never answers, not a compiled one.

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use hylla_settings::{
    LspCandidate, LspDeclaration, LspSessionBounds, SettingsDb, shipped_lsp_session_bounds,
};

const DECLARED_INITIALIZE_MS: u64 = 50;

async fn declare(data_dir: &Path) {
    std::fs::create_dir_all(data_dir).expect("data dir");
    let path = camino::Utf8PathBuf::from_path_buf(data_dir.join("settings.db"))
        .expect("utf8 settings path");
    let db = SettingsDb::open(&path).await.expect("open settings.db");
    db.seed_default_ingest_declarations().await.expect("seed");
    let shipped = shipped_lsp_session_bounds().expect("shipped bounds");
    assert!(
        shipped.initialize_timeout_ms > 10 * DECLARED_INITIALIZE_MS,
        "precondition: the shipped bound must differ measurably from the declared one"
    );
    db.lsp_session_bounds_set(&LspSessionBounds {
        initialize_timeout_ms: DECLARED_INITIALIZE_MS,
        shutdown_timeout_ms: 100,
        exit_deadline_ms: 100,
        ..shipped
    })
    .await
    .expect("declare bounds");
    // Declared to hold requests: a row saying nothing about readiness is
    // refused before any server starts, and the bound under test never fires.
    db.lsp_declare(
        &LspDeclaration::new(
            "rust",
            vec![LspCandidate {
                holds_requests_until_loaded: true,
                ..LspCandidate::new("sleep", vec!["3600".into()])
            }],
            None,
        )
        .expect("valid declaration"),
    )
    .await
    .expect("declare never-ready rust server");
}

#[tokio::test(flavor = "multi_thread")]
async fn declared_initialize_timeout_is_the_bound_that_fires() {
    let root = tempfile::tempdir().expect("tempdir");
    let data_dir = root.path().join("state");
    let repo = root.path().join("repo");
    std::fs::create_dir_all(&repo).expect("repo dir");
    std::fs::write(repo.join("lib.rs"), "pub fn f() -> u32 {\n    7\n}\n").expect("write source");
    declare(&data_dir).await;
    let embed_base_url = format!(
        "{}/v1",
        hylla_test_support::fixture_server::spawn_echo_embeddings_server(
            hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM
        )
    );

    let started = Instant::now();
    let out = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .current_dir(&repo)
        .env("HOME", root.path().join("home"))
        .env("HYLLA_DATA_DIR", &data_dir)
        .env(
            "HYLLA_MODELS__EMBED_CONTENT__MODEL",
            "fixture/text-embedding-fixture",
        )
        .env(
            "HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM",
            hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM.to_string(),
        )
        .env(
            "HYLLA_MODELS__EMBED_CONTENT__MAX_INPUT_TOKENS",
            hylla_test_support::fixtures::FIXTURE_MAX_INPUT_TOKENS.to_string(),
        )
        .env("HYLLA_MODELS__EMBED_CONTENT__MARGIN", "0")
        .env("HYLLA_MODELS__EMBED_CONTENT__TOKENIZER", "cl100k_base")
        .env("HYLLA_MODELS__EMBED_CONTENT__FALLBACK_POLICY", "split")
        .env("HYLLA_PROVIDERS__FIXTURE__BASE_URL", &embed_base_url)
        .env("HYLLA_PROVIDERS__FIXTURE__AUTH_MODE", "none")
        .env("HYLLA_PROVIDERS__FIXTURE__TIMEOUT_MS", "30000")
        .env("HYLLA_PROVIDERS__FIXTURE__CONNECT_TIMEOUT_MS", "5000")
        .args([
            "ingest",
            "repo",
            repo.to_str().expect("utf8 repo"),
            "--mode",
            "embeddings",
            "--artifact-id",
            "github.com/hylla-io/session-bounds-fixture",
            "--branch",
            "main",
            "--type",
            "code",
            "--prompt-profile",
            "default",
        ])
        .output()
        .expect("spawn hylla");
    let elapsed = started.elapsed();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "ingest succeeded: {stderr}");
    for needle in [
        "`sleep`",
        "initialize_timeout_ms = 50",
        "no response after 50ms",
    ] {
        assert!(stderr.contains(needle), "missing {needle:?} in: {stderr}");
    }
    assert!(
        elapsed < Duration::from_secs(15),
        "a 50 ms declared bound took {elapsed:?}; a compiled default fired instead"
    );
}
