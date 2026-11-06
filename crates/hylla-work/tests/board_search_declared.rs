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
