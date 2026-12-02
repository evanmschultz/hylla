//! `hylla ingest` over TypeScript on a fresh `HYLLA_DATA_DIR` reaches the
//! shipped TypeScript declaration, `tsc --lsp --stdio`, and completes the
//! language-server handshake against the real `tsc` on PATH: ingest refuses
//! whenever a required server is missing or never answers `initialize`, so a
//! successful run is the proof the session became ready.

use std::path::Path;
use std::process::Command;

use hylla_settings::SettingsDb;

fn write(repo: &Path, rel: &str, body: &str) {
    std::fs::write(repo.join(rel), body).expect("write fixture file");
}

#[tokio::test(flavor = "multi_thread")]
async fn typescript_ingest_readies_the_shipped_tsc_server() {
    let version = Command::new("tsc")
        .arg("--version")
        .output()
        .unwrap_or_else(|e| {
            panic!(
                "precondition: `tsc` not runnable from PATH ({e}); install TypeScript 7: \
                 `npm install -g typescript@7.0.2`"
            )
        });
    let version = String::from_utf8_lossy(&version.stdout);
    assert!(
        version.trim_start().starts_with("Version 7."),
        "precondition: `tsc` on PATH must be TypeScript 7, which serves `--lsp`; got {version:?}; \
         install it: `npm install -g typescript@7.0.2`"
    );

    let root = tempfile::tempdir().expect("tempdir");
    let data_dir = root.path().join("state");
    let repo = root.path().join("repo");
    std::fs::create_dir_all(&repo).expect("repo dir");
    write(
        &repo,
        "tsconfig.json",
        "{\"compilerOptions\":{\"strict\":true,\"target\":\"es2022\",\"module\":\"nodenext\"}}\n",
    );
    write(
        &repo,
        "geometry.ts",
        "export function squareArea(side: number): number {\n    return side * side;\n}\n",
    );
    write(
        &repo,
        "report.ts",
        "import { squareArea } from \"./geometry.js\";\n\nexport function report(side: number): string {\n    return `area ${squareArea(side)}`;\n}\n",
    );
    let embed_base_url = format!(
        "{}/v1",
        hylla_test_support::fixture_server::spawn_echo_embeddings_server(
            hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM
        )
    );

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
            "--json",
            "ingest",
            "repo",
            repo.to_str().expect("utf8 repo"),
            "--mode",
            "embeddings",
            "--artifact-id",
            "github.com/hylla-io/tsc-lsp-fixture",
            "--branch",
            "main",
            "--type",
            "code",
            "--prompt-profile",
            "default",
        ])
        .output()
        .expect("spawn hylla");
    assert!(
        out.status.success(),
        "TypeScript ingest refused: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    let path = camino::Utf8PathBuf::from_path_buf(data_dir.join("settings.db"))
        .expect("utf8 settings path");
    let db = SettingsDb::open(&path).await.expect("open settings.db");
    let server = db.lsp_get("typescript").await.expect("typescript declared");
    assert_eq!(
        (server.command.as_str(), server.args.as_slice()),
        ("tsc", &["--lsp".to_owned(), "--stdio".to_owned()][..]),
        "the ingest ran against a declaration other than the shipped `tsc --lsp --stdio`"
    );
}
