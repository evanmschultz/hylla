//! The one board search every surface calls, under the declared `board.search`
//! setting: what it offers, what it refuses and how, over a real `work.db` and
//! a real `settings.db`. The MCP tool, the devserver route and the Tauri
//! command each call this function; their own tests prove the wiring.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WEIGHTS_DEFAULTS_TOML};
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
            search_deadline_ms: Some(250),
        })
        .await
        .expect("on");
    }
    db
}

#[tokio::test]
async fn a_kind_filter_without_settings_names_the_unwired_host() {
    let dir = tempfile::tempdir().expect("tempdir");
    let work = board(&dir, 1).await;
    for kinds in [vec!["skill".to_owned()], vec![]] {
        let error = search_board_as_declared(
            &work,
            None,
            None,
            BoardSearchRequest {
                kinds: Some(kinds),
                ..asking(SearchMode::Keyword)
            },
        )
        .await
        .expect_err("no settings");
        assert!(matches!(error, BoardSearchRefusal::SettingsNotWired));
        assert!(
            error.to_string().contains("settings database is not wired"),
            "{error}"
        );
        assert!(
            !error.is_caller_error(),
            "host wiring is not the caller's fault"
        );
    }
}

/// Successful provider calls still consume the whole search's declared budget.
#[tokio::test]
async fn declared_search_deadline_bounds_successful_embedding_batches() {
    use std::time::{Duration, Instant};

    use hylla_test_support::fixture_server::{
        EmbeddingsReply, bag_of_words_vector, spawn_embeddings_server,
    };
    use hylla_work::{BoardEmbedder, BoardVectors};

    const CARDS: usize = 6;
    const DIM: usize = 16;
    const DELAY_MS: u64 = 60;
    const REQUEST_TIMEOUT_MS: u64 = 2_000;
    const DEADLINE_MS: u64 = 250;
    const CONTROL_MS: u64 = 5_000;

    // Separate cold databases prevent the accepted control from warming the guard case.
    for budget_ms in [CONTROL_MS, DEADLINE_MS] {
        let dir = tempfile::tempdir().expect("fresh deadline database");
        let work = board(&dir, 0).await;
        let columns = DeclaredColumns::new(["backlog"]).expect("columns");
        for i in 0..CARDS {
            work.create_card(
                NewCard {
                    key: format!("deadline-{i}"),
                    author: Author::new("person").expect("author"),
                    title: format!("plover {i}"),
                    column: "backlog".to_owned(),
                    body: format!("deadline fixture body {i}"),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("distinct fixture card");
        }
        let db = SettingsDb::open_in_memory()
            .await
            .expect("real settings database");
        db.board_search_set(&BoardSearchSettings {
            embeddings: true,
            embedding_model: Some("embed_board".to_owned()),
            similarity_threshold: Some(-1.0),
            keyword_weight: 1.0,
            vector_weight: 1.0,
            search_deadline_ms: Some(budget_ms),
        })
        .await
        .expect("explicit search budget");
        let (url, calls) = spawn_embeddings_server(|call| {
            std::thread::sleep(Duration::from_millis(DELAY_MS));
            EmbeddingsReply::Vectors(
                call.inputs
                    .iter()
                    .map(|text| bag_of_words_vector(text, DIM))
                    .collect(),
            )
        });
        let mut declared = cascade();
        declared.push(
            Layer::defaults(&format!(
                "[models.embed_board]\nmodel = \"fx/deadline-fixture\"\nembedding_dim = {DIM}\n\
             max_input_tokens = 8192\ntokenizer = \"cl100k_base\"\nmax_batch_tokens = 100000\n\
             max_batch_items = 1\n[providers.fx]\nbase_url = \"{url}/v1\"\n\
             auth_mode = \"none\"\ntimeout_ms = {REQUEST_TIMEOUT_MS}\n\
             connect_timeout_ms = {REQUEST_TIMEOUT_MS}\n"
            ))
            .expect("loopback embedding declaration"),
        );
        let embedder =
            BoardEmbedder::resolve(&declared, "embed_board").expect("production embedding route");
        let _vectors = BoardVectors::open(&work, &declared, embedder, -1.0)
            .await
            .expect("initialize empty vector index");

        // No outer timeout: only the production entry can enforce this declaration.
        let started = Instant::now();
        let result = search_board_as_declared(
            &work,
            Some(&db),
            Some(&declared),
            asking(SearchMode::Vector),
        )
        .await;
        let elapsed = started.elapsed();
        eprintln!("declared search deadline: budget_ms={budget_ms} elapsed={elapsed:?}");
        if budget_ms == CONTROL_MS {
            let answer =
                result.expect("sufficient declared budget accepts delayed successful batches");
            assert_eq!(answer.cards.len(), CARDS);
            assert_eq!(answer.matched, CARDS);
            assert!(!answer.truncated);
            let log = calls.lock().expect("HTTP request log");
            assert_eq!(log.len(), CARDS + 1, "one query and six one-item batches");
            assert!(log.iter().all(|call| call.inputs.len() == 1));
            assert_eq!(log[0].inputs, vec!["plover"]);
            assert!(
                elapsed > Duration::from_millis(DEADLINE_MS),
                "control must exercise a search longer than the rejected fixture budget"
            );
        } else {
            let error = result.expect_err("search_deadline_ms must bound the whole search, even when every HTTP request succeeds");
            let rendered = error.to_string();
            assert!(rendered.contains("search_deadline_ms"), "{rendered}");
            assert!(rendered.to_lowercase().contains("elapsed"), "{rendered}");
            assert!(
                !calls.lock().expect("HTTP request log").is_empty(),
                "the deadline case must reach the successful external HTTP boundary"
            );
        }
    }
}

async fn cold_published_search(mode: SearchMode) {
    use hylla_test_support::fixture_server::{
        EmbeddingsReply, bag_of_words_vector, spawn_embeddings_server,
    };
    use hylla_work::{BoardEmbedder, BoardVectors};

    const DIM: usize = 16;
    let dir = tempfile::tempdir().expect("fresh unpublished-coverage database per mode");
    let work = board(&dir, 1).await;
    let db = settings(true).await;
    let (url, calls) = spawn_embeddings_server(|call| {
        EmbeddingsReply::Vectors(
            call.inputs
                .iter()
                .map(|text| bag_of_words_vector(text, DIM))
                .collect(),
        )
    });
    let mut declared = cascade();
    declared.push(Layer::defaults(WEIGHTS_DEFAULTS_TOML).expect("ranking declaration"));
    declared.push(
        Layer::defaults(&format!(
            "[models.embed_board]\nmodel = \"fx/published-only-fixture\"\nembedding_dim = {DIM}\n\
         max_input_tokens = 8192\ntokenizer = \"cl100k_base\"\nmax_batch_tokens = 100000\n\
         max_batch_items = 1\n[providers.fx]\nbase_url = \"{url}/v1\"\n\
         auth_mode = \"none\"\ntimeout_ms = 2000\nconnect_timeout_ms = 2000\n"
        ))
        .expect("loopback model declaration"),
    );
    let embedder =
        BoardEmbedder::resolve(&declared, "embed_board").expect("production model route");
    // An existing empty index distinguishes missing coverage from missing schema.
    let _vectors = BoardVectors::open(&work, &declared, embedder, 0.3)
        .await
        .expect("empty vector index");
    assert!(
        calls.lock().expect("HTTP log").is_empty(),
        "setup embeds nothing"
    );

    if mode == SearchMode::Keyword {
        for (query, expected_keys) in [("plover", vec!["c00"]), ("absentterm", Vec::<&str>::new())]
        {
            let answer = search_board_as_declared(
                &work,
                Some(&db),
                Some(&declared),
                BoardSearchRequest {
                    query: Some(query.to_owned()),
                    ..asking(mode)
                },
            )
            .await
            .expect("keyword works while vector coverage is pending");
            assert_eq!(
                answer
                    .cards
                    .iter()
                    .map(|hit| hit.key.as_str())
                    .collect::<Vec<_>>(),
                expected_keys,
                "exact keyword membership for {query}"
            );
            assert_eq!(answer.matched, expected_keys.len());
            assert!(!answer.truncated);
            assert!(
                calls.lock().expect("HTTP log").is_empty(),
                "keyword must make no model calls for {query}"
            );
        }
    } else {
        let result =
            search_board_as_declared(&work, Some(&db), Some(&declared), asking(mode)).await;
        assert!(
            calls.lock().expect("HTTP log").is_empty(),
            "{mode:?}: missing published coverage must refuse before query or catch-up HTTP; result={result:?}"
        );
        let error: BoardSearchRefusal = result.expect_err(
            "missing published coverage must return pending, never catch up inside search",
        );
        let rendered = error.to_string().to_lowercase();
        assert!(
            rendered.contains("catch-up") && rendered.contains("pending"),
            "{mode:?}: refusal must render catch-up pending: {rendered}"
        );
    }
}

#[tokio::test]
async fn cold_keyword_search_has_exact_membership_without_http() {
    cold_published_search(SearchMode::Keyword).await;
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

#[tokio::test]
async fn malformed_model_and_provider_rows_are_named_and_repair_without_restart() {
    use hylla_config::ConfigError;
    use hylla_ingest::ContentRuntimeError;
    use hylla_settings::SettingsError;
    use hylla_work::{
        declare_board_search, declare_board_search_unready, ready_declared_board_search,
    };

    let dir = tempfile::tempdir().expect("isolated board");
    let work = board(&dir, 1).await;
    let db = settings(true).await;
    let model = serde_json::json!({
        "model": "fx/fixture", "embedding_dim": 16,
        "max_input_tokens": 8192, "max_batch_tokens": 8192, "tokenizer": "cl100k_base"
    });
    let provider = serde_json::json!({
        "base_url": "http://127.0.0.1:1/v1", "auth_mode": "none",
        "timeout_ms": 1000, "connect_timeout_ms": 1000
    });
    for (key, value) in [("models.embed_board", &model), ("providers.fx", &provider)] {
        db.setting_set(key, value).await.expect("valid stored row");
    }
    let mut host = cascade();
    host.push(Layer::defaults(WEIGHTS_DEFAULTS_TOML).expect("ranking declaration"));
    let host = db
        .current_cascade(&host)
        .await
        .expect("startup declarations");
    let declared = db.board_search().await.unwrap().unwrap();

    for (key, repaired) in [("models.embed_board", &model), ("providers.fx", &provider)] {
        for broken in [false, true, false] {
            let malformed = serde_json::json!({"unexpected_field": true});
            db.setting_set(key, if broken { &malformed } else { repaired })
                .await
                .expect("independent stored row change");
            let reason = if broken {
                let SettingsError::UnreadableDeclaration { source } = db
                    .current_cascade(&host)
                    .await
                    .expect_err("strict refresh refuses")
                else {
                    panic!("expected a typed declaration error");
                };
                let ConfigError::InvalidSettingsRow {
                    key: actual,
                    detail,
                } = *source
                else {
                    panic!("expected a typed row error");
                };
                assert_eq!(actual, key);
                Some(detail)
            } else {
                None
            };
            for mode in [SearchMode::Vector, SearchMode::Mixed] {
                let error = search_board_as_declared(&work, Some(&db), Some(&host), asking(mode))
                    .await
                    .expect_err("no vector index is made by a search");
                if let Some(reason) = &reason {
                    assert_unreadable_model(error, key, reason);
                } else {
                    assert!(
                        matches!(error, BoardSearchRefusal::GettingReady { mode: m } if m == mode),
                        "{error:?}"
                    );
                }
            }
            if let Some(reason) = &reason {
                for error in [
                    declare_board_search(&work, &db, Some(&host), declared.clone())
                        .await
                        .expect_err("declaration refuses broken row"),
                    declare_board_search_unready(&db, Some(&host), declared.clone())
                        .await
                        .expect_err("unready declaration refuses broken row"),
                    ready_declared_board_search(&work, &db, Some(&host))
                        .await
                        .expect_err("readiness refuses broken row"),
                ] {
                    assert_unreadable_model(error, key, reason);
                }
                assert_eq!(db.board_search().await.unwrap(), Some(declared.clone()));
                assert!(work.vector_index_width().await.unwrap().is_none());
            }
            let found = search_board_as_declared(
                &work,
                Some(&db),
                Some(&host),
                asking(SearchMode::Keyword),
            )
            .await
            .expect("keyword ignores embedding declarations");
            assert_eq!(
                found
                    .cards
                    .iter()
                    .map(|hit| hit.key.as_str())
                    .collect::<Vec<_>>(),
                vec!["c00"]
            );
        }
    }

    fn assert_unreadable_model(error: BoardSearchRefusal, key: &str, reason: &str) {
        assert!(error.is_caller_error());
        let BoardSearchRefusal::Model(inner) = error else {
            panic!("expected a model refusal, got {error:?}");
        };
        assert!(
            matches!(*inner, ContentRuntimeError::DeclarationRowUnreadable { key: actual, reason: detail }
            if actual == key && detail == reason)
        );
    }
}

#[test]
fn unrelated_settings_errors_keep_their_typed_classification() {
    use hylla_config::ConfigError;
    use hylla_settings::SettingsError;

    let refusal = BoardSearchRefusal::from(SettingsError::CorruptRow("broken storage".into()));
    let BoardSearchRefusal::Settings(inner) = refusal else {
        panic!("storage errors remain settings failures");
    };
    assert!(matches!(*inner, SettingsError::CorruptRow(reason) if reason == "broken storage"));
    let refusal = BoardSearchRefusal::from(SettingsError::UnreadableDeclaration {
        source: Box::new(ConfigError::MissingKey("models.embed_board.model".into())),
    });
    let BoardSearchRefusal::Settings(inner) = refusal else {
        panic!("only malformed model/provider rows become model refusals");
    };
    let SettingsError::UnreadableDeclaration { source } = *inner else {
        panic!("the settings error must be preserved");
    };
    assert!(matches!(*source, ConfigError::MissingKey(key) if key == "models.embed_board.model"));
}

#[tokio::test]
async fn unrelated_malformed_component_remains_a_settings_failure() {
    let dir = tempfile::tempdir().expect("isolated board");
    let work = board(&dir, 1).await;
    let db = settings(true).await;
    db.setting_set("storage", &serde_json::json!({"unexpected_field": true}))
        .await
        .expect("malformed component row");
    let host = cascade();
    for mode in [SearchMode::Vector, SearchMode::Mixed] {
        let error = search_board_as_declared(&work, Some(&db), Some(&host), asking(mode))
            .await
            .expect_err("component must not be treated as a model failure");
        let BoardSearchRefusal::Settings(inner) = error else {
            panic!("expected a settings refusal, got {error:?}");
        };
        let hylla_settings::SettingsError::UnreadableDeclaration { source } = *inner else {
            panic!("expected an unreadable declaration");
        };
        assert!(
            matches!(*source, hylla_config::ConfigError::InvalidSettingsRow { key, .. }
            if key == "storage")
        );
    }
    let found =
        search_board_as_declared(&work, Some(&db), Some(&host), asking(SearchMode::Keyword))
            .await
            .expect("keyword does not refresh model declarations");
    assert_eq!(found.cards.len(), 1);
    assert_eq!(found.cards[0].key, "c00");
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
