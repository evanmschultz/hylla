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
            embed_comments: false,
        })
        .await
        .expect("on");
    }
    db
}

mod real_wait {
    use super::*;

    /// A provider slow to answer the query consumes the whole search's declared
    /// budget: the search is refused at its deadline, and the same answer within
    /// a larger budget comes back. The search sends the query alone.
    #[tokio::test]
    async fn declared_search_deadline_bounds_the_query_embed() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::{Duration, Instant};

        use hylla_test_support::fixture_server::{
            EmbeddingsReply, bag_of_words_vector, spawn_embeddings_server,
        };
        use hylla_work::{BoardEmbedder, BoardVectors};

        const CARDS: usize = 6;
        const DIM: usize = 16;
        const DELAY_MS: u64 = 400;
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
                embed_comments: false,
            })
            .await
            .expect("explicit search budget");
            // Counted on arrival: the log is written only after the delayed reply.
            let arrived = Arc::new(AtomicUsize::new(0));
            let arriving = Arc::clone(&arrived);
            let (url, calls) = spawn_embeddings_server(move |call| {
                arriving.fetch_add(1, Ordering::SeqCst);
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
            let embedder = BoardEmbedder::resolve(&declared, "embed_board")
                .expect("production embedding route");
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
                let answer = result.expect("sufficient declared budget accepts a delayed query");
                assert!(answer.cards.is_empty(), "no piece holds a vector yet");
                assert_eq!(answer.filtered.not_embedded_yet, CARDS);
                let log = calls.lock().expect("HTTP request log");
                assert_eq!(log.len(), 1, "the query alone");
                assert_eq!(log[0].inputs, vec!["plover"]);
                assert!(
                    elapsed > Duration::from_millis(DEADLINE_MS),
                    "control must exercise a search longer than the rejected fixture budget"
                );
            } else {
                let error = result.expect_err("search_deadline_ms must bound the whole search, even when the HTTP request succeeds");
                let rendered = error.to_string();
                assert!(rendered.contains("search_deadline_ms"), "{rendered}");
                assert!(rendered.to_lowercase().contains("elapsed"), "{rendered}");
                assert_eq!(
                    arrived.load(Ordering::SeqCst),
                    1,
                    "the deadline case must reach the successful external HTTP boundary"
                );
            }
        }
    }

    /// Comments score by meaning only when `board.search` says so. The shipped
    /// default leaves them out: only the card waits for a vector, and keyword
    /// still finds the comment. With `embed_comments` on, the comment waits too.
    /// Either way the search sends the model its query alone.
    #[tokio::test]
    async fn a_declared_search_counts_comments_only_when_the_setting_turns_them_on() {
        use hylla_test_support::fixture_server::{
            EmbeddingsReply, bag_of_words_vector, spawn_embeddings_server,
        };
        use hylla_work::{
            BoardEmbedder, BoardVectors, MatchField, MatchVia, NewWorkNode, WorkNodeKind,
        };

        const DIM: usize = 16;
        const COMMENT: &str = "albatross migration";
        for embed_comments in [None, Some(false), Some(true)] {
            let dir = tempfile::tempdir().expect("fresh board per setting");
            let work = board(&dir, 1).await;
            let on = work
                .node(&work.id_for(WorkNodeKind::Card, "c00").expect("id"))
                .await
                .expect("card");
            work.create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: "c00-c".to_owned(),
                    author: Author::new("person").expect("author"),
                    body: COMMENT.to_owned(),
                    to: Vec::new(),
                },
                &[(hylla_work::WorkEdgeKind::On, on.id.clone())],
            )
            .await
            .expect("comment");
            let db = SettingsDb::open_in_memory().await.expect("settings");
            let mut row = serde_json::json!({
                "embeddings": true,
                "embedding_model": "embed_board",
                "similarity_threshold": -1.0,
                "keyword_weight": 1.0,
                "vector_weight": 1.0,
                "search_deadline_ms": 30_000
            });
            if let Some(flag) = embed_comments {
                row["embed_comments"] = serde_json::json!(flag);
            }
            db.setting_set(BOARD_SEARCH_KEY, &row)
                .await
                .expect("stored row");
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
                    "[models.embed_board]\nmodel = \"fx/comment-fixture\"\nembedding_dim = {DIM}\n\
                 max_input_tokens = 8192\ntokenizer = \"cl100k_base\"\nmax_batch_tokens = 100000\n\
                 [providers.fx]\nbase_url = \"{url}/v1\"\n\
                 auth_mode = \"none\"\ntimeout_ms = 5000\nconnect_timeout_ms = 5000\n"
                ))
                .expect("loopback model declaration"),
            );
            let embedder = BoardEmbedder::resolve(&declared, "embed_board").expect("model route");
            BoardVectors::open(&work, &declared, embedder, -1.0)
                .await
                .expect("vector index");

            let answer = search_board_as_declared(
                &work,
                Some(&db),
                Some(&declared),
                BoardSearchRequest {
                    query: Some("albatross".to_owned()),
                    ..asking(SearchMode::Mixed)
                },
            )
            .await
            .expect("mixed search");
            let sent: Vec<String> = calls
                .lock()
                .expect("HTTP log")
                .iter()
                .flat_map(|call| call.inputs.clone())
                .collect();
            let on = embed_comments == Some(true);
            assert_eq!(
                answer.filtered.not_embedded_yet,
                if on { 2 } else { 1 },
                "{embed_comments:?}: the card, and the comment only when on"
            );
            assert_eq!(
                sent,
                vec!["albatross"],
                "{embed_comments:?}: the query alone"
            );
            assert!(
                answer.filtered.not_embedded.is_empty(),
                "{:?}",
                answer.filtered
            );
            assert_eq!(answer.cards.len(), 1);
            let reasons: Vec<(MatchVia, MatchField)> = answer.cards[0]
                .reasons
                .iter()
                .map(|r| (r.via, r.field))
                .collect();
            assert!(
                reasons.contains(&(MatchVia::Keyword, MatchField::Comment)),
                "{embed_comments:?}: keyword still finds the comment: {reasons:?}"
            );
            assert!(
                reasons.iter().all(|(via, _)| *via == MatchVia::Keyword),
                "{embed_comments:?}: nothing holds a vector yet: {reasons:?}"
            );
        }
    }

    #[tokio::test]
    async fn mixed_search_does_not_use_a_published_vector_after_only_the_provider_route_changes() {
        use std::{num::NonZeroU32, sync::Arc, time::Duration};

        use hylla_model::{ArtifactRef, Scope};
        use hylla_storage::{EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite};
        use hylla_storage_sqlite::{BoardEmbedClock, SqliteStorage, StoreRole};
        use hylla_test_support::fixture_server::{EmbeddingsReply, GatedEmbeddingsServer};
        use hylla_work::{MatchVia, WorkNodeKind};

        let a = GatedEmbeddingsServer::bind().expect("route A");
        let b = GatedEmbeddingsServer::bind().expect("route B");
        let dir = tempfile::tempdir().expect("isolated board");
        let work = board(&dir, 1).await;
        let db = settings(true).await;
        let mut setting = db.board_search().await.unwrap().unwrap();
        setting.search_deadline_ms = Some(5_000);
        db.board_search_set(&setting).await.expect("search budget");
        let mut host = cascade();
        host.push(Layer::defaults(WEIGHTS_DEFAULTS_TOML).expect("ranking"));
        host.push(Layer::defaults(
        "[models.embed_board]\nmodel = 'fx/plover'\nembedding_dim = 3\nmax_input_tokens = 8192\ntokenizer = 'cl100k_base'\nmax_batch_tokens = 8192\n",
    ).expect("fixed model declaration"));
        let route = |url: &str| {
            serde_json::json!({
                "base_url": format!("{url}/v1"), "auth_mode": "none",
                "timeout_ms": 2000, "connect_timeout_ms": 2000
            })
        };
        db.setting_set("providers.fx", &route(a.base_url()))
            .await
            .expect("declare A");
        let declared = db
            .current_cascade(&host)
            .await
            .expect("current declarations");
        let generation = hylla_config::resolve_board_embedding_identity(&declared, "embed_board")
            .expect("route A identity")
            .declaration_digest();
        let store = SqliteStorage::open_local_as(&dir.path().join("work.db"), StoreRole::Work)
            .await
            .expect("board storage");
        store
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .expect("vector width");
        store.ensure_schema().await.expect("vector schema");
        let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").unwrap());
        let clock: BoardEmbedClock = Arc::new(|| 1000);
        let fence = store
            .board_embed_claim(&scope, "fixture", &clock, 1000)
            .await
            .unwrap()
            .expect("owned lease");
        store
            .board_embed_begin_generation(&scope, &fence, &clock, &generation)
            .await
            .unwrap()
            .expect("begin A");
        let closed = store
            .board_embed_close_page(&scope, &fence, &clock, &generation, 16)
            .await
            .unwrap()
            .expect("close preceding vectors");
        assert!(!closed.more);
        let filled = store
            .board_embed_fill_page(&scope, &fence, &clock, &generation, 16)
            .await
            .unwrap()
            .expect("mark A valid");
        assert!(!filled.more);
        let id = work.id_for(WorkNodeKind::Card, "c00").expect("card id");
        let row = store.get_node(&scope, &id).await.expect("current card");
        let write = EmbeddingWrite {
            node_id: id,
            facet: EmbeddingFacet::Content,
            expected_snapshot_start: row.version.snapshot_start,
            expected_content_fingerprint: row.core.content_fingerprint(),
            outcome: EmbeddingOutcome::Embedded(vec![1.0, 0.0, 0.0]),
        };
        let published = store
            .board_embed_publish(&scope, &fence, &clock, &generation, vec![write])
            .await
            .unwrap()
            .expect("publish A");
        assert_eq!(published.embedded, 1);
        store
            .board_embed_release(&scope, &fence)
            .await
            .expect("release lease");

        let responder = tokio::task::spawn_blocking(move || {
            let call = a.next_call(Duration::from_secs(5)).expect("route A query");
            assert_eq!(call.call().inputs, ["plover"]);
            call.respond(EmbeddingsReply::Vectors(vec![vec![1.0, 0.0, 0.0]]))
                .expect("query vector");
            a
        });
        let search =
            || search_board_as_declared(&work, Some(&db), Some(&host), asking(SearchMode::Mixed));
        let control = search().await.expect("matching route");
        let a = responder.await.expect("owned responder");
        let [card] = control.cards.as_slice() else {
            panic!("expected c00 alone")
        };
        assert_eq!(card.key, "c00");
        assert!(card.reasons.iter().any(|r| r.via == MatchVia::Keyword));
        assert!(card.reasons.iter().any(|r| r.via == MatchVia::Vector));
        assert_eq!(control.filtered.not_embedded_yet, 0);
        assert_eq!((a.requests().len(), b.requests().len()), (1, 0));

        db.setting_set("providers.fx", &route(b.base_url()))
            .await
            .expect("change only the address");
        let result = search().await;
        assert_eq!(
            (a.requests().len(), b.requests().len()),
            (1, 0),
            "neither route receives a new query"
        );
        let changed = result.expect("keyword remains available");
        let [card] = changed.cards.as_slice() else {
            panic!("expected c00 alone")
        };
        assert_eq!(card.key, "c00");
        assert!(!card.reasons.is_empty());
        assert!(card.reasons.iter().all(|r| r.via == MatchVia::Keyword));
        assert_eq!(changed.filtered.not_embedded_yet, 1);
        assert!(changed.filtered.not_embedded.is_empty());
    }
}

#[tokio::test]
async fn invalid_generation_keeps_mixed_keyword_hits_when_the_provider_route_is_unresolved() {
    use std::{num::NonZeroU32, sync::Arc};

    use hylla_ingest::ContentRuntimeError;
    use hylla_model::{ArtifactRef, Scope};
    use hylla_storage_sqlite::{BoardEmbedClock, SqliteStorage, StoreRole};
    use hylla_work::MatchVia;

    let dir = tempfile::tempdir().expect("isolated board");
    let work = board(&dir, 1).await;
    let db = settings(true).await;
    db.setting_set(
        "models.embed_board",
        &serde_json::json!({
            "model": "undeclared/plover", "embedding_dim": 3,
            "max_input_tokens": 8192, "max_batch_tokens": 8192, "tokenizer": "cl100k_base"
        }),
    )
    .await
    .expect("well-formed model row without its provider");
    let mut host = cascade();
    host.push(Layer::defaults(WEIGHTS_DEFAULTS_TOML).expect("ranking"));
    let store = SqliteStorage::open_local_as(&dir.path().join("work.db"), StoreRole::Work)
        .await
        .expect("board storage");
    store
        .configure_embedding_dim(NonZeroU32::new(3).unwrap())
        .expect("vector width");
    store.ensure_schema().await.expect("vector schema");
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").unwrap());
    let clock: BoardEmbedClock = Arc::new(|| 1000);
    let fence = store
        .board_embed_claim(&scope, "fixture", &clock, 1000)
        .await
        .unwrap()
        .expect("owned lease");
    let generation = "fixture-generation";
    store
        .board_embed_begin_generation(&scope, &fence, &clock, generation)
        .await
        .unwrap()
        .expect("begin generation");
    let search =
        || search_board_as_declared(&work, Some(&db), Some(&host), asking(SearchMode::Mixed));
    let pending = search().await;

    // Finish the same generation without repairing the missing provider.
    assert!(
        !store
            .board_embed_close_page(&scope, &fence, &clock, generation, 16)
            .await
            .unwrap()
            .expect("finish close")
            .more
    );
    assert!(
        !store
            .board_embed_fill_page(&scope, &fence, &clock, generation, 16)
            .await
            .unwrap()
            .expect("mark generation valid")
            .more
    );
    store
        .board_embed_release(&scope, &fence)
        .await
        .expect("release lease");
    let error = search()
        .await
        .expect_err("valid vectors require a resolvable route");
    assert!(
        matches!(&error, BoardSearchRefusal::Model(inner)
        if matches!(inner.as_ref(), ContentRuntimeError::ProviderRouteUnresolved { algo, .. } if algo == "embed_board")),
        "{error:?}"
    );

    // A valid generation does not turn a missing width into a missing route.
    host.push(Layer::defaults("[providers.fx]\nbase_url = 'http://127.0.0.1:1/v1'\nauth_mode = 'none'\ntimeout_ms = 2000\nconnect_timeout_ms = 2000").unwrap());
    db.setting_set(
        "models.embed_board",
        &serde_json::json!({
            "model": "fx/plover", "max_input_tokens": 8192,
            "max_batch_tokens": 8192, "tokenizer": "cl100k_base"
        }),
    )
    .await
    .unwrap();
    let missing =
        search_board_as_declared(&work, Some(&db), Some(&host), asking(SearchMode::Mixed))
            .await
            .expect_err("query model needs a declared width");
    assert!(
        matches!(&missing, BoardSearchRefusal::Model(inner)
        if matches!(inner.as_ref(), ContentRuntimeError::MissingEmbeddingDim { algo } if algo == "embed_board")),
        "{missing:?}"
    );

    let answer = pending.expect("invalid vectors must not prevent keyword matches");
    let [card] = answer.cards.as_slice() else {
        panic!("expected c00 alone")
    };
    assert_eq!(card.key, "c00");
    assert!(!card.reasons.is_empty());
    assert!(
        card.reasons
            .iter()
            .all(|reason| reason.via == MatchVia::Keyword)
    );
    assert_eq!(answer.filtered.not_embedded_yet, 1);
    assert!(answer.filtered.not_embedded.is_empty());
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
            assert_eq!(
                answer.matched,
                hylla_work::MatchCount::Exactly(expected_keys.len())
            );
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
/// offers keyword alone, and vector and mixed refuse naming the row.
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
        (hylla_work::MatchCount::Exactly(45), 45, false)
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
        assert_eq!(page.matched, hylla_work::MatchCount::Exactly(45));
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
