//! Characterizes the unbound API only; it does not infer authority from a path.

use std::time::Duration;

use camino::Utf8PathBuf;
use hylla_settings::{SCHEMA_VERSION, SettingsDb};
use hylla_sqlite::admission::{AdmissionError, RootAdmission};
use serde_json::json;

#[tokio::test]
async fn unbound_settings_open_is_not_evidence_of_explicit_root_admission() {
    let root = tempfile::tempdir().unwrap();
    let unrelated = tempfile::tempdir().unwrap();
    let admission = RootAdmission::open(root.path()).unwrap();
    let copy = admission
        .exclusive_copy(Duration::ZERO, Duration::ZERO)
        .await
        .unwrap();
    assert!(matches!(
        admission.operation(Duration::ZERO, Duration::ZERO).await,
        Err(AdmissionError::Busy)
    ));

    // No API argument associates either database with `admission`.
    for parent in [&root, &unrelated] {
        let target = Utf8PathBuf::from_path_buf(parent.path().join("settings.db")).unwrap();
        let db = SettingsDb::open(&target).await.unwrap();
        db.setting_set("unbound-control", &json!("written"))
            .await
            .unwrap();
        assert_eq!(
            db.setting_get("unbound-control")
                .await
                .unwrap()
                .unwrap()
                .value,
            json!("written")
        );
        let inspect = rusqlite::Connection::open_with_flags(
            target.as_std_path(),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let version: i64 = inspect
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
    }
    drop(copy);
    drop(
        admission
            .operation(Duration::ZERO, Duration::ZERO)
            .await
            .unwrap(),
    );
}
