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
    hylla_config::push_shipped_defaults(&mut cascade).expect("shipped resource bounds");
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

/// Query embedding consumes the declared search budget; item preparation does not.
#[tokio::test]
async fn declared_search_deadline_bounds_successful_embedding_batches() {
    use std::time::{Duration, Instant};

    use hylla_test_support::fixture_server::{
        EmbeddingsReply, bag_of_words_vector, spawn_embeddings_server,
    };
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
        let (entered, mut entries) = tokio::sync::mpsc::unbounded_channel();
        let (url, calls) = spawn_embeddings_server(move |call| {
            // A cancelled request can enter HTTP without completing its response.
            entered
                .send(call.inputs.clone())
                .expect("HTTP entry receiver");
            if call.inputs.len() == 1 && call.inputs[0] == "plover" {
                std::thread::sleep(Duration::from_millis(DEADLINE_MS + DELAY_MS));
            }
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
        db.setting_set(
            "models.embed_board",
            &serde_json::json!({
                "model": "fx/deadline-fixture", "embedding_dim": DIM,
                "max_input_tokens": 8192, "tokenizer": "cl100k_base",
                "max_batch_tokens": 100000, "max_batch_items": 1,
            }),
        )
        .await
        .expect("accepted model declaration");
        db.setting_set(
            "providers.fx",
            &serde_json::json!({
                "base_url": format!("{url}/v1"), "auth_mode": "none",
                "timeout_ms": REQUEST_TIMEOUT_MS, "connect_timeout_ms": REQUEST_TIMEOUT_MS,
            }),
        )
        .await
        .expect("accepted provider declaration");
        declared.push(db.declared_layer().await.expect("accepted declarations"));
        let work = work
            .with_board_write_embeddings(db.clone(), declared.clone())
            .expect("durable consumer");
        work.prepare_board_embeddings()
            .await
            .expect("publish item coverage");
        work.stop_board_write_embeddings()
            .await
            .expect("join consumer");
        {
            let mut log = calls.lock().expect("HTTP request log");
            assert_eq!(log.len(), CARDS, "six one-item preparation requests");
            assert!(
                log.iter()
                    .all(|call| call.inputs.len() == 1 && call.inputs[0] != "plover")
            );
            log.clear();
        }
        for _ in 0..CARDS {
            let input = entries.try_recv().expect("preparation HTTP entry");
            assert_eq!(input.len(), 1);
            assert_ne!(input[0], "plover");
        }
        assert!(entries.try_recv().is_err(), "no extra preparation HTTP");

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
        assert_eq!(
            entries
                .try_recv()
                .expect("query reached external HTTP boundary"),
            vec!["plover"],
        );
        assert!(entries.try_recv().is_err(), "search sends only its query");
        if budget_ms == CONTROL_MS {
            let answer =
                result.expect("sufficient declared budget accepts delayed successful batches");
            assert_eq!(answer.cards.len(), CARDS);
            assert_eq!(answer.matched, CARDS);
            assert!(!answer.truncated);
            let log = calls.lock().expect("HTTP request log");
            assert_eq!(log.len(), 1, "search embeds only its query");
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
                elapsed >= Duration::from_millis(DEADLINE_MS),
                "deadline refusal must consume the declared search budget"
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

async fn attached_keyword_fixture_with_tokenizer(
    tokenizer_declared: bool,
) -> (
    tempfile::TempDir,
    WorkGraph,
    SettingsDb,
    Cascade,
    std::sync::Arc<std::sync::Mutex<Vec<hylla_test_support::fixture_server::EmbeddingsCall>>>,
) {
    use hylla_test_support::fixture_server::{
        EmbeddingsReply, bag_of_words_vector, spawn_embeddings_server,
    };

    let dir = tempfile::tempdir().expect("fresh work database");
    let work = board(&dir, 1).await;
    let db = settings(true).await;
    let (url, calls) = spawn_embeddings_server(|call| {
        EmbeddingsReply::Vectors(
            call.inputs
                .iter()
                .map(|text| bag_of_words_vector(text, 16))
                .collect(),
        )
    });
    let mut model = serde_json::json!({
        "model": "fx/keyword-availability", "embedding_dim": 16,
        "max_input_tokens": 8192,
        "max_batch_tokens": 100000, "max_batch_items": 1,
    });
    if tokenizer_declared {
        model["tokenizer"] = serde_json::json!("cl100k_base");
    }
    db.setting_set("models.embed_board", &model)
        .await
        .expect("model declaration");
    db.setting_set(
        "providers.fx",
        &serde_json::json!({
            "base_url": format!("{url}/v1"), "auth_mode": "none",
            "timeout_ms": 2000, "connect_timeout_ms": 2000,
        }),
    )
    .await
    .expect("provider declaration");
    let mut declared = cascade();
    declared.push(Layer::defaults(WEIGHTS_DEFAULTS_TOML).expect("ranking declaration"));
    declared.push(db.declared_layer().await.expect("settings declarations"));
    let work = work
        .with_board_write_embeddings(db.clone(), declared.clone())
        .expect("attach production consumer");
    assert!(work.board_write_embeddings_attached());
    // Keep the real attached readiness path without an unrelated background preparation turn.
    work.stop_board_write_embeddings()
        .await
        .expect("quiesce consumer before fault injection");
    (dir, work, db, declared, calls)
}

#[tokio::test]
async fn selected_unreadable_model_refresh_is_typed_and_unrelated_rows_stay_settings_errors() {
    use hylla_config::ConfigError;
    use hylla_ingest::ContentRuntimeError;
    use hylla_settings::SettingsError;

    let dir = tempfile::tempdir().expect("owned databases");
    let work = board(&dir, 1).await;
    let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("UTF-8");
    let db = SettingsDb::open(&path)
        .await
        .expect("real settings adapter");
    let mut setting = hylla_settings::shipped_board_search().expect("shipped setting");
    setting.embeddings = true;
    setting.embedding_model = Some("chosen_after_startup".into());
    setting.similarity_threshold = Some(0.3);
    db.board_search_set(&setting)
        .await
        .expect("current selector");
    let host = cascade();
    db.setting_set(
        "models.chosen_after_startup",
        &serde_json::json!({"model": "fx/valid"}),
    )
    .await
    .expect("seed selected row metadata");
    let raw = rusqlite::Connection::open(&path).expect("owned raw-row boundary");
    raw.execute(
        "UPDATE settings SET value = ?2 WHERE key = ?1",
        rusqlite::params!["models.chosen_after_startup", r#"{"model": []}"#],
    )
    .expect("malformed selected declaration");
    let expected = match db.current_cascade(&host).await.expect_err("strict reader") {
        SettingsError::UnreadableDeclaration { source } => match *source {
            ConfigError::InvalidSettingsRow { key, detail } => (key, detail),
            error => panic!("unexpected parser error: {error}"),
        },
        error => panic!("unexpected settings error: {error}"),
    };
    for mode in [SearchMode::Vector, SearchMode::Mixed] {
        let error = search_board_as_declared(&work, Some(&db), Some(&host), asking(mode))
            .await
            .expect_err("selected malformed model refuses");
        assert!(error.is_caller_error());
        match error {
            BoardSearchRefusal::Model(error) => match *error {
                ContentRuntimeError::DeclarationRowUnreadable { key, reason } => {
                    assert_eq!((key, reason), expected);
                }
                error => panic!("unexpected model error: {error}"),
            },
            error => panic!("unexpected refusal: {error}"),
        }
    }
    let keyword =
        search_board_as_declared(&work, Some(&db), Some(&host), asking(SearchMode::Keyword))
            .await
            .expect("keyword does not need model declarations");
    assert_eq!(keyword.matched, 1);

    // The strict reader's first error cannot establish anything about later rows.
    db.setting_set(
        "models.aaa_unrelated",
        &serde_json::json!({"model": "fx/valid"}),
    )
    .await
    .expect("seed unrelated row metadata");
    raw.execute(
        "UPDATE settings SET value = ?2 WHERE key = ?1",
        rusqlite::params!["models.aaa_unrelated", r#"{"model": false}"#],
    )
    .expect("earlier unrelated malformed declaration");
    for mode in [SearchMode::Vector, SearchMode::Mixed] {
        let error = search_board_as_declared(&work, Some(&db), Some(&host), asking(mode))
            .await
            .expect_err("strict refresh must not use stale declarations");
        assert!(matches!(&error, BoardSearchRefusal::Settings(error)
            if matches!(error.as_ref(), SettingsError::UnreadableDeclaration { source }
                if matches!(source.as_ref(), ConfigError::InvalidSettingsRow { key, .. }
                    if key == "models.aaa_unrelated"))));
    }
}

#[tokio::test]
async fn valid_model_changed_after_startup_is_used_by_meaning_search() {
    use hylla_work::{BoardEmbedder, BoardVectors, WorkError};

    let (_dir, work, db, host, calls) = attached_keyword_fixture_with_tokenizer(true).await;
    BoardVectors::open(
        &work,
        &host,
        BoardEmbedder::resolve(&host, "embed_board").expect("startup model"),
        0.3,
    )
    .await
    .expect("existing 16-wide index");
    db.setting_set(
        "models.embed_board",
        &serde_json::json!({
            "model": "fx/changed-after-startup", "embedding_dim": 8,
            "max_input_tokens": 8192, "tokenizer": "cl100k_base",
            "max_batch_tokens": 100000, "max_batch_items": 1,
        }),
    )
    .await
    .expect("valid changed model");
    for mode in [SearchMode::Vector, SearchMode::Mixed] {
        let error = search_board_as_declared(&work, Some(&db), Some(&host), asking(mode))
            .await
            .expect_err("current width conflicts with existing index");
        assert!(
            matches!(&error, BoardSearchRefusal::Work(error)
                if matches!(error.as_ref(), WorkError::VectorWidthMismatch { index, model }
                    if index.get() == 16 && model.get() == 8)),
            "{error:?}"
        );
    }
    assert!(calls.lock().expect("HTTP calls").is_empty());
}

#[tokio::test]
async fn attached_host_malformed_board_search_keeps_keyword_hits_without_provider_calls() {
    let (_dir, work, db, declared, calls) = attached_keyword_fixture_with_tokenizer(true).await;
    let control = search_board_as_declared(
        &work,
        Some(&db),
        Some(&declared),
        asking(SearchMode::Keyword),
    )
    .await
    .expect("valid declaration control");
    assert_eq!(
        control
            .cards
            .iter()
            .map(|hit| hit.key.as_str())
            .collect::<Vec<_>>(),
        vec!["c00"]
    );
    assert!(calls.lock().expect("HTTP log").is_empty());

    const PRIVATE_MARKER: &str = "malformed-private-provider-payload";
    db.setting_set(
        BOARD_SEARCH_KEY,
        &serde_json::json!({"embeddings": PRIVATE_MARKER}),
    )
    .await
    .expect("malformed row at the actual settings boundary");
    for mode in [SearchMode::Vector, SearchMode::Mixed] {
        let error = search_board_as_declared(&work, Some(&db), Some(&declared), asking(mode))
            .await
            .expect_err("meaning modes must refuse malformed declarations");
        assert!(
            matches!(&error, BoardSearchRefusal::Settings(source)
            if matches!(**source, hylla_settings::SettingsError::UnreadableBoardSearch { .. })),
            "{error:?}"
        );
        assert!(error.to_string().contains(BOARD_SEARCH_KEY), "{error}");
    }
    let result = search_board_as_declared(
        &work,
        Some(&db),
        Some(&declared),
        asking(SearchMode::Keyword),
    )
    .await;
    assert!(
        calls.lock().expect("HTTP log").is_empty(),
        "neither item nor query embedding is allowed"
    );
    let answer =
        result.expect("an attached host must keep keyword search when board.search is malformed");
    assert_eq!(
        answer
            .cards
            .iter()
            .map(|hit| hit.key.as_str())
            .collect::<Vec<_>>(),
        vec!["c00"]
    );
    assert_eq!((answer.matched, answer.truncated), (1, false));
    assert_eq!(answer.modes, vec![SearchMode::Keyword]);
    assert_eq!(
        answer.filtered.not_yet_embedded, None,
        "an unreadable declaration cannot establish a pending count"
    );
    let serialized = serde_json::to_value(&answer.filtered).expect("wire report");
    assert!(
        serialized["not_yet_embedded"].is_null(),
        "unknown is not zero"
    );
    let notice = answer
        .filtered
        .embedding_status
        .expect("safe unavailable-readiness notice");
    let plain = notice.to_lowercase();
    assert!(
        plain.contains("meaning") && plain.contains("keyword"),
        "{notice}"
    );
    assert!(
        plain.contains("unavailable") || plain.contains("failed"),
        "{notice}"
    );
    assert!(
        !notice.contains(PRIVATE_MARKER),
        "raw declaration values must not leak"
    );
    assert!(!notice.contains("http"), "provider details must not leak");
}

#[tokio::test]
async fn attached_host_missing_tokenizer_keeps_saved_keyword_hit_with_unknown_readiness() {
    for tokenizer_declared in [true, false] {
        let (_dir, work, db, declared, calls) =
            attached_keyword_fixture_with_tokenizer(tokenizer_declared).await;
        let identity = db.board_embedding_identity().await;
        if tokenizer_declared {
            identity.expect("valid tokenizer declaration control");
        } else {
            assert!(
                matches!(
                    identity,
                    Err(hylla_settings::BoardEmbeddingPublicationError::MissingTokenizer)
                ),
                "the actual settings identity participant must reject the absent tokenizer"
            );
        }
        let columns = DeclaredColumns::new(["backlog"]).expect("columns");
        work.create_card(
            NewCard {
                key: "saved-with-tokenizer-declaration".to_owned(),
                author: Author::new("person").expect("author"),
                title: "plover tokenizer canary".to_owned(),
                column: "backlog".to_owned(),
                body: "saved even when meaning search cannot be prepared".to_owned(),
                to: Vec::new(),
            },
            &columns,
        )
        .await
        .expect("invalid meaning-search declaration must not undo a save");
        let result = search_board_as_declared(
            &work,
            Some(&db),
            Some(&declared),
            asking(SearchMode::Keyword),
        )
        .await;
        assert!(
            calls.lock().expect("HTTP log").is_empty(),
            "save and keyword readiness must not call the provider"
        );
        let answer = result
            .expect("absent tokenizer must not turn keyword readiness into a storage failure");
        let mut keys = answer
            .cards
            .iter()
            .map(|hit| hit.key.as_str())
            .collect::<Vec<_>>();
        keys.sort_unstable();
        assert_eq!(keys, vec!["c00", "saved-with-tokenizer-declaration"]);
        assert_eq!((answer.matched, answer.truncated), (2, false));
        if tokenizer_declared {
            assert_eq!(
                answer.filtered.not_yet_embedded,
                Some(2),
                "valid declaration establishes pending coverage"
            );
        } else {
            assert_eq!(answer.filtered.not_yet_embedded, None);
            let wire = serde_json::to_value(&answer.filtered).expect("wire report");
            assert!(
                wire["not_yet_embedded"].is_null(),
                "unknown readiness is explicitly null, not zero"
            );
            assert!(
                wire.as_object()
                    .expect("report object")
                    .contains_key("not_yet_embedded")
            );
            let notice = answer
                .filtered
                .embedding_status
                .expect("safe unavailable-readiness notice");
            let plain = notice.to_lowercase();
            assert!(
                plain.contains("meaning") && plain.contains("keyword"),
                "{notice}"
            );
            assert!(
                plain.contains("unavailable") || plain.contains("failed"),
                "{notice}"
            );
            for private in [
                "http",
                "fx/keyword-availability",
                "Storage",
                "MissingTokenizer",
            ] {
                assert!(
                    !notice.contains(private),
                    "raw provider or backend detail must not leak: {notice}"
                );
            }
        }
    }
}

#[tokio::test]
async fn attached_host_missing_tokenizer_refuses_vector_and_mixed_with_typed_declaration_error() {
    let (_control_dir, _control_work, control_db, control_declared, control_calls) =
        attached_keyword_fixture_with_tokenizer(true).await;
    control_db
        .board_embedding_identity()
        .await
        .expect("valid identity control");
    hylla_work::BoardEmbedder::resolve(&control_declared, "embed_board")
        .expect("valid query model control");
    assert!(control_calls.lock().expect("control HTTP log").is_empty());

    let (_dir, work, db, declared, calls) = attached_keyword_fixture_with_tokenizer(false).await;
    for mode in [SearchMode::Vector, SearchMode::Mixed] {
        let error = search_board_as_declared(&work, Some(&db), Some(&declared), asking(mode))
            .await
            .expect_err("meaning search must refuse the absent tokenizer before coverage or HTTP");
        assert!(
            matches!(&error, BoardSearchRefusal::Model(source)
            if matches!(source.as_ref(), hylla_ingest::ContentRuntimeError::MissingTokenizer { algo }
                if algo == "embed_board")),
            "{mode:?}: {error:?}"
        );
        assert!(
            error.to_string().contains("models.embed_board.tokenizer"),
            "{error}"
        );
    }
    assert!(
        calls.lock().expect("HTTP log").is_empty(),
        "neither query nor item embedding is allowed"
    );
}

#[tokio::test]
async fn attached_host_keyword_readiness_store_failure_is_not_silenced() {
    let (dir, work, db, declared, calls) = attached_keyword_fixture_with_tokenizer(true).await;
    let control = search_board_as_declared(
        &work,
        Some(&db),
        Some(&declared),
        asking(SearchMode::Keyword),
    )
    .await
    .expect("healthy store control");
    assert_eq!(control.cards.len(), 1);
    let path = dir.path().join("work.db");
    let store = hylla_storage_sqlite::SqliteStorage::open_local(&path)
        .await
        .expect("real adapter");
    store
        .configure_embedding_dim(std::num::NonZeroU32::new(16).expect("dimension"))
        .expect("declare dimension");
    store
        .ensure_vector_schema()
        .await
        .expect("readiness schema");
    let connection = rusqlite::Connection::open(&path).expect("owned fault connection");
    connection
        .execute_batch(
            "ALTER TABLE work_embedding_coverage RENAME COLUMN result_uuid TO fault_result_uuid",
        )
        .expect("inject a real readiness read failure without removing the board");
    let error = search_board_as_declared(
        &work,
        Some(&db),
        Some(&declared),
        asking(SearchMode::Keyword),
    )
    .await
    .expect_err("work-store failures must remain loud, unlike invalid embedding declarations");
    assert!(matches!(error, BoardSearchRefusal::Work(_)), "{error:?}");
    assert!(
        calls.lock().expect("HTTP log").is_empty(),
        "keyword never calls the provider"
    );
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
