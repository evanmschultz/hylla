use hylla_settings::{Handwriting, SettingsDb, shipped_handwriting};

#[tokio::test]
async fn handwriting_start_state_is_seeded_data_and_keeps_user_edits() {
    let db = SettingsDb::open_in_memory().await.unwrap();
    assert_eq!(db.handwriting().await.unwrap(), None);
    assert_eq!(db.seed_default_handwriting().await.unwrap(), 1);
    assert_eq!(
        shipped_handwriting().unwrap(),
        Handwriting { keep_ink: false }
    );
    assert_eq!(
        db.handwriting().await.unwrap(),
        Some(shipped_handwriting().unwrap())
    );

    let edited = Handwriting { keep_ink: true };
    db.handwriting_set(&edited).await.unwrap();
    assert_eq!(db.seed_default_handwriting().await.unwrap(), 0);
    assert_eq!(db.handwriting().await.unwrap(), Some(edited));
}

#[tokio::test]
async fn malformed_handwriting_is_not_a_default_or_absent_declaration() {
    let db = SettingsDb::open_in_memory().await.unwrap();
    for value in [
        serde_json::json!({}),
        serde_json::json!({ "keep_ink": "false" }),
        serde_json::json!({ "keep_ink": false, "unknown": true }),
    ] {
        db.setting_set("input.handwriting", &value).await.unwrap();
        assert!(db.handwriting().await.is_err(), "accepted {value}");
    }
}
