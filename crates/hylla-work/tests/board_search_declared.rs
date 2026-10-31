//! The one board search every surface calls, under the declared `board.search`
//! setting: what it offers, what it refuses and how, over a real `work.db` and
//! a real `settings.db`. The MCP tool, the devserver route and the Tauri
//! command each call this function; their own tests prove the wiring.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_settings::{BOARD_SEARCH_KEY, BoardSearchSettings, SettingsDb};
use hylla_work::{
    Author, BoardSearchRefusal, BoardSearchRequest, DeclaredColumns, NewCard, SearchMode,
    WorkGraph, search_board_as_declared,
};

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade
}

async fn board(dir: &tempfile::TempDir, cards: usize) -> WorkGraph {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    let work = WorkGraph::open_at(&path, &cascade()).await.expect("open");
    let columns = DeclaredColumns::new(["backlog"]).expect("columns");
    for i in 0..cards {
        work.create_card(
            NewCard {
                key: format!("c{i:02}"),
                author: Author::new("person").expect("author"),
                title: "plover".to_owned(),
                column: "backlog".to_owned(),
                body: "count them".to_owned(),
                to: Vec::new(),
            },
            &columns,
        )
        .await
        .expect("card");
    }
    work
}

async fn settings(embeddings_on: bool) -> SettingsDb {
    let db = SettingsDb::open_in_memory().await.expect("settings");
    db.seed_default_board_search().await.expect("seed");
    if embeddings_on {
        db.board_search_set(&BoardSearchSettings {
            embeddings: true,
            embedding_model: Some("embed_board".to_owned()),
            similarity_threshold: Some(0.3),
            keyword_weight: 1.0,
            vector_weight: 1.0,
        })
        .await
        .expect("on");
    }
    db
}

fn asking(mode: SearchMode) -> BoardSearchRequest {
    BoardSearchRequest {
        query: Some("plover".to_owned()),
        mode: Some(mode),
        ..BoardSearchRequest::default()
    }
}

/// Off, or no settings.db at all: keyword alone is offered, and vector and
/// mixed are refused by a typed refusal naming the mode and the setting.
#[tokio::test]
async fn with_embeddings_off_keyword_alone_is_offered_and_the_rest_refused_naming_the_setting() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = board(&dir, 1).await;
    let shipped = settings(false).await;
    for db in [Some(&shipped), None] {
        let found =
            search_board_as_declared(&work, db, Some(&cascade()), asking(SearchMode::Keyword))
                .await
                .expect("keyword");
        assert_eq!(found.modes, vec![SearchMode::Keyword]);
        assert_eq!(found.cards.len(), 1);
        for mode in [SearchMode::Vector, SearchMode::Mixed] {
            // With words and without: an unfiltered board must never pass for
            // a search by meaning.
            for query in [Some("plover".to_owned()), None] {
                let err = search_board_as_declared(
                    &work,
                    db,
                    Some(&cascade()),
                    BoardSearchRequest {
                        query: query.clone(),
                        ..asking(mode)
                    },
                )
                .await
                .expect_err("refused");
                assert!(
                    matches!(err, BoardSearchRefusal::EmbeddingsOff { mode: m } if m == mode),
                    "{query:?}: {err:?}"
                );
                assert!(err.is_caller_error());
                let said = err.to_string();
                assert!(
                    said.contains(BOARD_SEARCH_KEY) && said.contains(mode.as_str()),
                    "{said}"
                );
            }
        }
        // Control: keyword with no words lists the board.
        let listed = search_board_as_declared(
            &work,
            db,
            Some(&cascade()),
            BoardSearchRequest {
                query: None,
                ..asking(SearchMode::Keyword)
            },
        )
        .await
        .expect("keyword lists");
        assert_eq!(listed.cards.len(), 1);
    }
}

/// On, but this host was started without model declarations: keyword alone is
/// offered, and a vector search says the host is missing them, not that
/// embeddings are off.
#[tokio::test]
async fn embeddings_on_without_model_declarations_offers_keyword_and_says_why() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = board(&dir, 1).await;
    let db = settings(true).await;
    let found = search_board_as_declared(&work, Some(&db), None, asking(SearchMode::Keyword))
        .await
        .expect("keyword");
    assert_eq!(found.modes, vec![SearchMode::Keyword]);
    for mode in [SearchMode::Vector, SearchMode::Mixed] {
        let err = search_board_as_declared(&work, Some(&db), None, asking(mode))
            .await
            .expect_err("refused");
        assert!(matches!(err, BoardSearchRefusal::ModelsNotWired), "{err:?}");
        assert!(!err.is_caller_error());
    }
}

async fn model_settings() -> SettingsDb {
    let db = settings(true).await;
    db.setting_set(
        "models.embed_board",
        &serde_json::json!({
            "model": "loopback/fixture-embed",
            "embedding_dim": 8,
            "max_input_tokens": 8192,
            "tokenizer": "cl100k_base"
        }),
    )
    .await
    .expect("model row");
    db.setting_set(
        "providers.loopback",
        &serde_json::json!({
            "base_url": "http://127.0.0.1:1/v1",
            "auth_mode": "none",
            "timeout_ms": 100,
            "connect_timeout_ms": 100
        }),
    )
    .await
    .expect("provider row");
    db
}

async fn model_cascade(db: &SettingsDb) -> Cascade {
    let mut declared = cascade();
    declared.push(Layer::defaults(hylla_config::EMBED_BATCH_DEFAULTS_TOML).expect("batch"));
    declared.push(Layer::defaults(hylla_config::WEIGHTS_DEFAULTS_TOML).expect("weights"));
    let (layer, _) = db
        .declared_layer_leaving_out_unreadable()
        .await
        .expect("host settings layer");
    declared.push(layer);
    declared
}

#[tokio::test]
async fn a_declared_embedding_model_offers_meaning_without_calling_a_provider() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = board(&dir, 1).await;
    let db = model_settings().await;
    let declared = model_cascade(&db).await;
    let setting = db.board_search().await.expect("read").expect("setting");
    assert_eq!(
        hylla_work::offered_modes(Some(&setting), Some(&declared)),
        SearchMode::ALL.to_vec()
    );
    let found = search_board_as_declared(
        &work,
        Some(&db),
        Some(&declared),
        asking(SearchMode::Keyword),
    )
    .await
    .expect("keyword");
    assert_eq!(found.cards.len(), 1);
    assert_eq!(found.modes, SearchMode::ALL.to_vec());
    let err = search_board_as_declared(
        &work,
        Some(&db),
        Some(&declared),
        asking(SearchMode::Vector),
    )
    .await
    .expect_err("index not made; no provider request");
    assert!(
        matches!(err, BoardSearchRefusal::GettingReady { .. }),
        "{err:?}"
    );
    assert_eq!(work.vector_index_width().await.expect("index"), None);
}

async fn assert_unusable_model_offers_keyword(db: &SettingsDb) {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = board(&dir, 1).await;
    let declared = model_cascade(db).await;
    for mode in [SearchMode::Vector, SearchMode::Mixed] {
        for query in [Some("plover".to_owned()), None] {
            let err = search_board_as_declared(
                &work,
                Some(db),
                Some(&declared),
                BoardSearchRequest {
                    query,
                    ..asking(mode)
                },
            )
            .await
            .expect_err("unusable model");
            assert!(matches!(err, BoardSearchRefusal::Model(_)), "{err:?}");
        }
    }
    for query in [Some("plover".to_owned()), None] {
        let found = search_board_as_declared(
            &work,
            Some(db),
            Some(&declared),
            BoardSearchRequest {
                query,
                ..asking(SearchMode::Keyword)
            },
        )
        .await
        .expect("keyword needs no model");
        assert_eq!(found.cards.len(), 1);
        assert_eq!(found.modes, vec![SearchMode::Keyword]);
    }
    let setting = db.board_search().await.expect("read").expect("setting");
    assert_eq!(
        hylla_work::offered_modes(Some(&setting), Some(&declared)),
        vec![SearchMode::Keyword]
    );
    assert_eq!(work.vector_index_width().await.expect("index"), None);
}

#[tokio::test]
async fn a_missing_embedding_model_offers_keyword_only() {
    assert_unusable_model_offers_keyword(&settings(true).await).await;
}

#[tokio::test]
async fn a_removed_embedding_model_offers_keyword_only() {
    let db = model_settings().await;
    let before = model_cascade(&db).await;
    let setting = db.board_search().await.expect("read").expect("setting");
    assert_eq!(
        hylla_work::offered_modes(Some(&setting), Some(&before)),
        SearchMode::ALL.to_vec()
    );
    assert!(
        db.setting_delete("models.embed_board")
            .await
            .expect("remove")
    );
    assert_unusable_model_offers_keyword(&db).await;
}

#[tokio::test]
async fn a_malformed_embedding_model_offers_keyword_only() {
    let db = model_settings().await;
    db.setting_set(
        "models.embed_board",
        &serde_json::json!({
            "model": "loopback/fixture-embed",
            "embedding_dim": "eight",
            "max_input_tokens": 8192,
            "tokenizer": "cl100k_base"
        }),
    )
    .await
    .expect("malformed model row");
    assert_unusable_model_offers_keyword(&db).await;
}

/// A `board.search` row that cannot be read: keyword search reads past it and
/// offers keyword alone, and vector and mixed refuse naming the row (DL-627).
#[tokio::test]
async fn an_unreadable_setting_row_leaves_keyword_search_and_refuses_the_rest_naming_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = board(&dir, 1).await;
    let db = settings(false).await;
    db.setting_set(BOARD_SEARCH_KEY, &serde_json::json!({"embeddings": "yes"}))
        .await
        .expect("put a row no settings surface would write");
    let found = search_board_as_declared(
        &work,
        Some(&db),
        Some(&cascade()),
        asking(SearchMode::Keyword),
    )
    .await
    .expect("keyword search reads past the row");
    assert_eq!(found.modes, vec![SearchMode::Keyword]);
    assert_eq!(found.cards.len(), 1);
    for mode in [SearchMode::Vector, SearchMode::Mixed] {
        let err = search_board_as_declared(&work, Some(&db), Some(&cascade()), asking(mode))
            .await
            .expect_err("refused");
        assert!(
            matches!(&err, BoardSearchRefusal::Settings(e)
                if matches!(**e, hylla_settings::SettingsError::UnreadableBoardSearch { .. })),
            "{err:?}"
        );
        assert!(err.to_string().contains(BOARD_SEARCH_KEY), "{err}");
        assert!(
            err.is_caller_error(),
            "the declaration's to fix, never a host fault"
        );
    }
}

/// Through the one function every surface calls: 45 matches page 20 at a
/// time, every page names the whole count and where the next starts, and a
/// zero limit is refused rather than read as "none".
#[tokio::test]
async fn the_shared_search_pages_past_twenty_and_reports_every_cut() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = board(&dir, 45).await;
    let db = settings(false).await;
    let all = search_board_as_declared(&work, Some(&db), None, asking(SearchMode::Keyword))
        .await
        .expect("all");
    assert_eq!(
        (all.matched, all.cards.len(), all.truncated),
        (45, 45, false)
    );

    let mut req = BoardSearchRequest {
        limit: Some(20),
        ..asking(SearchMode::Keyword)
    };
    let mut sizes = Vec::new();
    loop {
        let page = search_board_as_declared(&work, Some(&db), None, req.clone())
            .await
            .expect("page");
        assert_eq!(page.matched, 45);
        assert_eq!(page.truncated, page.next_cursor.is_some());
        sizes.push(page.cards.len());
        match page.next_cursor {
            Some(next) => req.cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(sizes, vec![20, 20, 5]);

    let zero = search_board_as_declared(
        &work,
        Some(&db),
        None,
        BoardSearchRequest {
            limit: Some(0),
            ..asking(SearchMode::Keyword)
        },
    )
    .await
    .expect_err("zero limit");
    assert!(matches!(zero, BoardSearchRefusal::ZeroLimit), "{zero:?}");
}
