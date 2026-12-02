//! A fresh install ingests under the shipped `default` prompt profile with no
//! seeding step: no `hylla serve`, no `hylla workflow run`, no
//! config file. The shipped definitions resolve beneath the rows, and resolving
//! them writes none. The language-server pass is declared off: the subject is
//! the prompt profile, not the edges a server finds.

use std::path::Path;
use std::process::Output;

use camino::Utf8PathBuf;
use hylla_settings::{DEFAULT_PROFILE, SettingsDb};

use crate::settings_rows;

use settings_rows::{hylla, settings_set};

const ARTIFACT: &str = "github.com/hylla-io/fresh-install-fixture";

fn ingest(data: &Path, repo: &Path, artifact: &str, profile: &str) -> Output {
    hylla(data)
        .current_dir(data)
        .args([
            "ingest",
            "repo",
            repo.to_str().expect("utf8 repo"),
            "--mode",
            "embeddings",
            "--type",
            "code",
            "--prompt-profile",
            profile,
            "--artifact-id",
            artifact,
            "--branch",
            "main",
        ])
        .output()
        .expect("run hylla ingest")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fresh_install_ingests_under_the_shipped_default_with_no_serve() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path().join("data");
    std::fs::create_dir_all(&data).expect("data dir");
    let base = hylla_test_support::fixture_server::spawn_echo_embeddings_server(
        hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM,
    );
    settings_rows::declare_embedding(&data);
    // Re-declared at a live fixture: this ingest embeds.
    for (key, json) in hylla_test_support::embed_content_rows(&format!("{base}/v1")) {
        settings_set(&data, key, &json);
    }
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).expect("repo dir");
    hylla_test_support::fixtures::write_rust_crate(
        &repo,
        "pub fn freshinstalltarget() -> u32 {\n    7\n}\n",
    );
    // The subject is the prompt profile, not the edges a language server finds.
    settings_rows::declare_no_language_server(&data).await;

    // THE CONTROL first, on the same fresh root: a profile nothing ships is
    // still refused, so the accept below is the shipped layer and not a gate
    // that stopped checking.
    let control = ingest(&data, &repo, "github.com/hylla-io/control", "not-shipped");
    assert!(
        !control.status.success(),
        "an unshipped profile was accepted"
    );
    let stderr = String::from_utf8_lossy(&control.stderr);
    assert!(stderr.contains("not declared"), "{stderr}");

    let out = ingest(&data, &repo, ARTIFACT, DEFAULT_PROFILE.as_str());
    assert!(
        out.status.success(),
        "a fresh install refused the shipped default: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    let settings =
        SettingsDb::open(&Utf8PathBuf::from_path_buf(data.join("settings.db")).expect("utf8"))
            .await
            .expect("open settings.db");
    assert_eq!(
        settings
            .artifact_prompt_profile_get(ARTIFACT, "main")
            .await
            .expect("read the pin")
            .map(|p| p.as_str().to_owned()),
        Some(DEFAULT_PROFILE.as_str().to_owned()),
        "the ingest did not record the profile it ran under"
    );
    assert!(
        settings
            .group_list(None)
            .await
            .expect("groups")
            .items
            .is_empty(),
        "resolving the shipped default created a component row"
    );
    assert!(
        settings
            .prompt_list(None, None)
            .await
            .expect("bodies")
            .items
            .is_empty(),
        "resolving the shipped default copied bodies into rows"
    );
}
