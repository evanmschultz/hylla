//! Bootstrap admission must precede reading settings declarations.

use std::time::Duration;

use camino::Utf8PathBuf;
use hylla_cli::cmd::common::{HostEnv, build_cascade, build_cascade_with_settings};
use hylla_config::{Provenance, resolve_data_dirs, resolve_root_admission};
use hylla_settings::SettingsDb;
use hylla_sqlite::admission::{AdmissionError, RootAdmission};
use serde_json::json;

async fn fixture(broken_row: bool) -> (tempfile::TempDir, HostEnv, Utf8PathBuf) {
    let owned = tempfile::tempdir().unwrap();
    let root = Utf8PathBuf::from_path_buf(owned.path().to_owned()).unwrap();
    let env = HostEnv::from_pairs([
        ("HYLLA_DATA_DIR", root.as_str()),
        ("HYLLA_STORAGE__ADMISSION__WAIT_MS", "0"),
        ("HYLLA_STORAGE__ADMISSION__RETRY_MS", "1"),
    ]);
    let dirs = resolve_data_dirs(&build_cascade(&env).unwrap(), None).unwrap();
    assert_eq!(dirs.root.path, root);
    let path = dirs.settings_db.path;
    let db = SettingsDb::open(&path).await.unwrap();
    db.setting_set(
        "storage.write",
        &json!({
            "busy_timeout_ms": 0,
            "max_attempts": 3,
            "base_backoff_ms": 1,
            "max_backoff_ms": 2,
        }),
    )
    .await
    .unwrap();
    if broken_row {
        db.setting_set(
            "models.embed_content",
            &json!({
                "model": "openai/x", "embeddingdim": 8,
            }),
        )
        .await
        .unwrap();
    }
    drop(db);
    (owned, env, path)
}

#[tokio::test]
async fn bootstrap_refuses_exclusive_copy_before_reading_existing_settings() {
    let (owned, env, path) = fixture(false).await;
    let before = std::fs::read(&path).unwrap();
    let admission = RootAdmission::open(owned.path()).unwrap();
    let copy = admission
        .exclusive_copy(Duration::ZERO, Duration::from_millis(1))
        .await
        .unwrap();
    assert!(matches!(
        admission
            .operation(Duration::ZERO, Duration::from_millis(1))
            .await,
        Err(AdmissionError::Busy)
    ));

    let result = build_cascade_with_settings(&env).await;
    assert_eq!(
        std::fs::read(&path).unwrap(),
        before,
        "refusal cannot mutate settings.db"
    );
    drop(copy);
    let accepted = build_cascade_with_settings(&env).await.unwrap();
    let attempts = accepted
        .resolve::<u32>("storage.write.max_attempts")
        .unwrap();
    assert_eq!(attempts.value, 3);
    assert_eq!(
        attempts.provenance,
        Provenance::Settings("storage.write".into())
    );

    let error = result
        .expect_err("an exclusive copy must refuse bootstrap before settings layers are read");
    assert!(
        error.chain().any(|cause| matches!(
            cause.downcast_ref::<AdmissionError>(),
            Some(AdmissionError::Busy)
        )),
        "expected typed admission Busy, got {error:#}"
    );
    assert!(format!("{error:#}").contains("root is busy"), "{error:#}");
}

#[tokio::test]
async fn bootstrap_busy_precedes_a_broken_settings_layer_then_release_reads_it() {
    let (owned, env, path) = fixture(true).await;
    let before = std::fs::read(&path).unwrap();
    let admission = RootAdmission::open(owned.path()).unwrap();
    let copy = admission
        .exclusive_copy(Duration::ZERO, Duration::from_millis(1))
        .await
        .unwrap();
    let blocked = build_cascade_with_settings(&env).await;
    assert_eq!(std::fs::read(&path).unwrap(), before);
    drop(copy);
    let released = build_cascade_with_settings(&env)
        .await
        .expect_err("the accepted control must reach the broken settings row");
    assert!(
        format!("{released:#}").contains("models.embed_content"),
        "{released:#}"
    );
    let error = blocked.expect_err("copy admission must precede row validation");
    assert!(
        error.chain().any(|cause| matches!(
            cause.downcast_ref::<AdmissionError>(),
            Some(AdmissionError::Busy)
        )),
        "row parsing must not win over admission: {error:#}"
    );
}

#[test]
fn bootstrap_loads_shipped_admission_and_consumes_environment_overrides() {
    let owned = tempfile::tempdir().unwrap();
    let root = Utf8PathBuf::from_path_buf(owned.path().to_owned()).unwrap();
    let defaults = build_cascade(&HostEnv::with_data_dir(&root)).unwrap();
    let shipped = resolve_root_admission(&defaults).expect("shipped admission declaration");
    assert_eq!(shipped.wait_ms.value, 5000);
    assert_eq!(shipped.retry_ms.value, 50);
    assert_eq!(shipped.wait_ms.provenance, Provenance::Default);
    assert_eq!(shipped.retry_ms.provenance, Provenance::Default);

    let env = HostEnv::from_pairs([
        ("HYLLA_DATA_DIR", root.as_str()),
        ("HYLLA_STORAGE__ADMISSION__WAIT_MS", "23"),
        ("HYLLA_STORAGE__ADMISSION__RETRY_MS", "7"),
    ]);
    let overridden = resolve_root_admission(&build_cascade(&env).unwrap()).unwrap();
    assert_eq!(overridden.wait_ms.value, 23);
    assert_eq!(overridden.retry_ms.value, 7);
    assert_eq!(
        overridden.wait_ms.provenance,
        Provenance::Env("HYLLA_STORAGE__ADMISSION__WAIT_MS".into())
    );
    assert_eq!(
        overridden.retry_ms.provenance,
        Provenance::Env("HYLLA_STORAGE__ADMISSION__RETRY_MS".into())
    );
}
