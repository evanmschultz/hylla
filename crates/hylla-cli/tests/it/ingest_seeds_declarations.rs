//! `hylla ingest` on a fresh `HYLLA_DATA_DIR` leaves settings.db holding the
//! shipped unit rules and language-server declarations, so the enrichment
//! frontier over that corpus never reads an empty declaration; a second ingest
//! re-seeds without reverting a user's edit.

use std::path::Path;

use hylla_model::{UnitClass, UnitRuleError};
use hylla_settings::SettingsDb;

fn ingest(data_dir: &Path, repo: &Path, embed_base_url: &str) {
    let dim = hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM.to_string();
    let cap = hylla_test_support::fixtures::FIXTURE_MAX_INPUT_TOKENS.to_string();
    let out = crate::settings_rows::command_without_login_shell(env!("CARGO_BIN_EXE_hylla"))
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
        .env("HYLLA_PROVIDERS__FIXTURE__BASE_URL", embed_base_url)
        .env("HYLLA_PROVIDERS__FIXTURE__AUTH_MODE", "none")
        .env("HYLLA_PROVIDERS__FIXTURE__TIMEOUT_MS", "30000")
        .env("HYLLA_PROVIDERS__FIXTURE__CONNECT_TIMEOUT_MS", "5000")
        .args([
            "--json",
            "ingest",
            "repo",
            repo.to_str().expect("utf8 repo"),
            "--mode",
            "embeddings",
            "--artifact-id",
            "github.com/hylla-io/seed-on-ingest-fixture",
            "--type",
            "code",
            "--prompt-profile",
            "default",
            // The graph holds the code alone; gopls still reads `go.mod` from the copy.
            "--ignore",
            "go.mod",
        ])
        .output()
        .expect("spawn hylla");
    assert!(
        out.status.success(),
        "`hylla ingest` failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

async fn open(data_dir: &Path) -> SettingsDb {
    let path = camino::Utf8PathBuf::from_path_buf(data_dir.join("settings.db"))
        .expect("utf8 settings path");
    assert!(path.is_file(), "ingest created no settings.db at {path}");
    SettingsDb::open(&path).await.expect("open settings.db")
}

fn lsp(data_dir: &Path, args: &[&str]) -> serde_json::Value {
    let out = crate::settings_rows::command_without_login_shell(env!("CARGO_BIN_EXE_hylla"))
        .env("HOME", data_dir.with_file_name("home"))
        .env("HYLLA_DATA_DIR", data_dir)
        .args(["--json", "lsp"])
        .args(args)
        .output()
        .expect("spawn hylla");
    assert!(
        out.status.success(),
        "`hylla lsp {args:?}` failed: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("json stdout")
}

/// `hylla lsp remove` on a seeded language survives every later open: the
/// next `hylla lsp list` (which re-seeds) does not bring it back, and the
/// listed servers carry their install hints.
#[test]
fn lsp_remove_survives_the_next_listing() {
    let root = tempfile::tempdir().expect("tempdir");
    let data_dir = root.path().join("state");
    let languages = |listing: &serde_json::Value| -> Vec<String> {
        listing["entries"]
            .as_array()
            .expect("entries")
            .iter()
            .map(|e| e["language"].as_str().expect("language").to_owned())
            .collect()
    };
    let before = lsp(&data_dir, &["list"]);
    assert!(languages(&before).contains(&"rust".to_owned()), "{before}");
    for entry in before["entries"].as_array().expect("entries") {
        assert!(
            entry["install_hint"]
                .as_str()
                .is_some_and(|h| !h.is_empty()),
            "listed entry has no install hint: {entry}"
        );
    }
    assert_eq!(lsp(&data_dir, &["remove", "rust"])["removed"], true);
    let after = lsp(&data_dir, &["list"]);
    assert!(
        !languages(&after).contains(&"rust".to_owned()),
        "a removed server came back on the next open: {after}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn fresh_data_dir_ingest_seeds_rules_and_reseed_keeps_an_edit() {
    let root = tempfile::tempdir().expect("tempdir");
    let data_dir = root.path().join("state");
    let repo = root.path().join("repo");
    std::fs::create_dir_all(&repo).expect("repo dir");
    hylla_test_support::fixtures::write_rust_crate(&repo, "pub fn seeded() -> u32 {\n    7\n}\n");
    std::fs::write(repo.join("go.mod"), "module example.com/seeded\n").expect("write go.mod");
    let embed_base_url = format!(
        "{}/v1",
        hylla_test_support::fixture_server::spawn_echo_embeddings_server(
            hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM
        )
    );

    ingest(&data_dir, &repo, &embed_base_url);
    let db = open(&data_dir).await;
    assert_eq!(
        db.unit_rules("rust")
            .await
            .expect("rust rules")
            .classify("function_item"),
        Ok(UnitClass::Unit)
    );
    assert_eq!(
        db.unit_rules("text")
            .await
            .expect("text rules")
            .classify("line"),
        Ok(UnitClass::GraphOnly)
    );
    db.lsp_get("rust").await.expect("rust server declared");
    assert!(matches!(
        db.unit_rules("text")
            .await
            .expect("text rules")
            .classify("paragraph"),
        Err(UnitRuleError::UndeclaredKind { .. })
    ));

    db.unit_rule_set("text", "line", UnitClass::Unit)
        .await
        .expect("edit");
    drop(db);
    ingest(&data_dir, &repo, &embed_base_url);
    assert_eq!(
        open(&data_dir)
            .await
            .unit_rules("text")
            .await
            .expect("text rules")
            .classify("line"),
        Ok(UnitClass::Unit),
        "re-seed on a second ingest reverted a user's edit"
    );
}
