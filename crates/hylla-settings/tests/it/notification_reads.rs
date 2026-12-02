use hylla_settings::{NoticeReadSync, SettingsDb, SettingsError};

#[tokio::test]
async fn notification_read_sync_is_a_separate_seeded_editable_declaration() {
    let db = SettingsDb::open_in_memory().await.expect("settings");
    db.seed_default_notices().await.expect("seed notices");
    let row = db
        .setting_get("notices.read_sync")
        .await
        .expect("read preference")
        .expect("fresh settings declare read synchronization");
    assert_eq!(row.value, serde_json::json!({"sync": true}));
    assert_eq!(
        db.notice_read_sync().await.expect("typed preference"),
        Some(NoticeReadSync { sync: true })
    );
    db.notice_read_sync_set(&NoticeReadSync { sync: false })
        .await
        .expect("edit preference");
    db.seed_default_notices().await.expect("reseed notices");
    assert_eq!(
        db.setting_get("notices.read_sync")
            .await
            .expect("read")
            .expect("kept")
            .value,
        serde_json::json!({"sync": false}),
    );
    db.setting_delete("notices.read_sync")
        .await
        .expect("remove preference");
    db.seed_default_notices()
        .await
        .expect("reseed after removal");
    assert!(
        db.setting_get("notices.read_sync")
            .await
            .expect("read removal")
            .is_none()
    );
    assert_eq!(db.notice_read_sync().await.expect("typed absence"), None);
}

#[tokio::test]
async fn the_device_preference_survives_a_real_file_reopen() {
    let dir = tempfile::tempdir().expect("isolated settings root");
    let path = dir.path().join("settings.db");
    let path = path.to_str().expect("UTF-8 settings path");
    {
        let db = SettingsDb::open(path).await.expect("open");
        db.seed_default_notices().await.expect("seed");
        db.notice_read_sync_set(&NoticeReadSync { sync: false })
            .await
            .expect("choose device-local reads");
    }
    let db = SettingsDb::open(path).await.expect("reopen");
    db.seed_default_notices().await.expect("reseed");
    assert_eq!(
        db.notice_read_sync().await.expect("read"),
        Some(NoticeReadSync { sync: false })
    );
}

#[tokio::test]
async fn malformed_read_preferences_are_not_missing_or_completed() {
    let db = SettingsDb::open_in_memory().await.expect("settings");
    for row in [
        serde_json::json!({}),
        serde_json::json!({"sync": "true"}),
        serde_json::json!({"sync": true, "extra": false}),
    ] {
        db.setting_set("notices.read_sync", &row)
            .await
            .expect("raw invalid row");
        assert!(
            matches!(
                db.notice_read_sync().await,
                Err(SettingsError::CorruptRow(_))
            ),
            "{row}"
        );
    }
}
