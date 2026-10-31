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

#[tokio::test]
async fn mixed_search_returns_scores_using_the_declared_leg_weights() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = board(&dir, 1).await;
    let fixture = hylla_test_support::fixture_server::spawn_bag_of_words_embeddings_server(
        8,
        None,
        "providerrefusesthis",
    );
    let db = model_settings().await;
    db.setting_set(
        "providers.loopback",
        &serde_json::json!({
            "base_url": format!("{}/v1", fixture.base_url),
            "auth_mode": "none",
            "timeout_ms": 5000,
            "connect_timeout_ms": 5000
        }),
    )
    .await
    .expect("fixture provider");
    let declared = model_cascade(&db).await;
    let mut setting = db.board_search().await.expect("read").expect("setting");
    hylla_work::ready_board_search(&work, Some(&declared), &setting)
        .await
        .expect("real vector index");
    let keyword = search_board_as_declared(
        &work,
        Some(&db),
        Some(&declared),
        asking(SearchMode::Keyword),
    )
    .await
    .expect("keyword control");
    let vector = search_board_as_declared(
        &work,
        Some(&db),
        Some(&declared),
        asking(SearchMode::Vector),
    )
    .await
    .expect("vector control");
    assert_eq!(keyword.cards.len(), 1);
    assert_eq!(vector.cards.len(), 1);
    assert_eq!(keyword.cards[0].key, "c00");
    assert_eq!(vector.cards[0].key, "c00");
    let range = hylla_config::resolve_weights_config(&declared).expect("range");
    #[allow(clippy::cast_possible_truncation)]
    let keyword_score = f64::from(hylla_search::normalize_relevance(
        keyword.cards[0].score.expect("keyword score") as f32,
        range.relevance_half_saturation.value,
        range.base_scale.value,
    ));
    #[allow(clippy::cast_possible_truncation)]
    let vector_score = f64::from(hylla_search::normalize_cosine(
        vector.cards[0].score.expect("vector score") as f32,
        range.base_scale.value,
    ));
    // Distinct leg scores make ignoring the declared ratio observable.
    assert!((keyword_score - vector_score).abs() > 1e-3);
    for (keyword_weight, vector_weight) in [(0.75, 0.25), (0.25, 0.75)] {
        setting.keyword_weight = keyword_weight;
        setting.vector_weight = vector_weight;
        db.board_search_set(&setting)
            .await
            .expect("declare weights");
        let mixed =
            search_board_as_declared(&work, Some(&db), Some(&declared), asking(SearchMode::Mixed))
                .await
                .expect("mixed search honors the declaration");
        assert_eq!(mixed.cards.len(), 1);
        assert_eq!(mixed.cards[0].key, "c00");
        let expected = (keyword_score * keyword_weight + vector_score * vector_weight)
            / (keyword_weight + vector_weight);
        let actual = mixed.cards[0].score.expect("fused score");
        assert!(
            (actual - expected).abs() < 1e-4,
            "weights {keyword_weight}:{vector_weight}: {actual} vs {expected}"
        );
    }
}

#[tokio::test]
async fn search_at_seq_is_the_real_board_snapshot_write_count() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = board(&dir, 3).await;
    let before = work.head().await.expect("real board snapshot").at();
    let expected = before.band();
    assert!(expected > 1, "multiple board writes must be observable");
    assert!(before.is_committed());
    let found = search_board_as_declared(&work, None, None, asking(SearchMode::Keyword))
        .await
        .expect("keyword search");
    let mut keys: Vec<_> = found.cards.iter().map(|hit| hit.key.as_str()).collect();
    keys.sort_unstable();
    assert_eq!(keys, vec!["c00", "c01", "c02"]);
    assert_eq!(found.at_seq, expected);
    assert_eq!(
        work.head().await.expect("snapshot after search").at(),
        before
    );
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
