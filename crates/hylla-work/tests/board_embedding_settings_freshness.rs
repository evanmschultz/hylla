//! Characterizes the gap after a settings freshness check, not bridge acceptance.
//! Publication needs writer exclusion, not merely a matching detached read.

use camino::Utf8PathBuf;
use hylla_settings::{BOARD_SEARCH_KEY, BoardSearchSettings, SettingsDb};

#[tokio::test]
async fn detached_freshness_checks_do_not_exclude_an_independent_settings_writer() {
    let dir = tempfile::tempdir().expect("isolated settings database");
    let path =
        Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("UTF-8 settings path");
    let publisher = SettingsDb::open(&path).await.expect("publisher handle");
    let writer = SettingsDb::open(&path)
        .await
        .expect("independent writer handle");
    let enabled = BoardSearchSettings {
        embeddings: true,
        embedding_model: Some("embed_board".to_owned()),
        similarity_threshold: Some(0.3),
        keyword_weight: 1.0,
        vector_weight: 1.0,
        search_deadline_ms: Some(250),
        embed_comments: false,
    };
    publisher
        .board_search_set(&enabled)
        .await
        .expect("valid declaration");

    let captured = publisher
        .board_search()
        .await
        .expect("validated read")
        .expect("declared board search");
    let before = publisher
        .setting_get(BOARD_SEARCH_KEY)
        .await
        .expect("capture token")
        .expect("stored declaration");
    let last_check = publisher
        .setting_get(BOARD_SEARCH_KEY)
        .await
        .expect("last token check")
        .expect("stored declaration");
    assert_eq!(
        before, last_check,
        "unchanged control includes the row timestamp"
    );
    assert_eq!(
        captured.embedding().expect("validated embedding choice"),
        Some(("embed_board", 0.3))
    );

    // A rival can commit after the last successful check but before publication.
    // Keeping the publisher handle alive does not reserve settings.db's writer.
    let mut disabled = enabled.clone();
    disabled.embeddings = false;
    writer
        .board_search_set(&disabled)
        .await
        .expect("rival commits after last check");
    assert_eq!(
        publisher
            .board_search()
            .await
            .expect("observe rival commit"),
        Some(disabled)
    );
    assert_eq!(
        captured, enabled,
        "the checked value remains detached and stale"
    );
}
