use std::{num::NonZeroU32, sync::Arc};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WEIGHTS_DEFAULTS_TOML};
use hylla_settings::{BoardSearchSettings, SettingsDb};
use hylla_storage::{EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite};
use hylla_storage_sqlite::{BoardEmbedClock, SqliteStorage, StoreRole};
use hylla_test_support::fixture_server::{EmbeddingsReply, GatedEmbeddingsServer};

use crate::{
    Author, BoardSearchRequest, DeclaredColumns, MatchVia, NewCard, SearchMode, WorkGraph,
    WorkNodeKind, search_board_as_declared,
};

#[derive(Clone, Copy)]
enum AfterScan {
    Unchanged,
    ReplaceGeneration,
    InvalidateVectors,
    DuringQuery { whole: bool, replace: bool },
    WidthChange { whole: bool },
    InvalidWidthInCurrentGeneration,
}

mod real_wait {
    use super::*;

    #[tokio::test]
    async fn matching_generation_does_not_hide_a_scan_error() {
        check_scan(AfterScan::InvalidWidthInCurrentGeneration).await;
    }

    #[tokio::test]
    async fn narrow_changed_width_preserves_keyword_results() {
        check_scan(AfterScan::WidthChange { whole: false }).await;
    }

    #[tokio::test]
    async fn whole_changed_width_preserves_keyword_results() {
        check_scan(AfterScan::WidthChange { whole: true }).await;
    }

    #[tokio::test]
    async fn narrow_discards_b_scan_after_a_returns() {
        check_scan(AfterScan::DuringQuery {
            whole: false,
            replace: true,
        })
        .await;
    }

    #[tokio::test]
    async fn whole_discards_b_scan_after_a_returns() {
        check_scan(AfterScan::DuringQuery {
            whole: true,
            replace: true,
        })
        .await;
    }

    #[tokio::test]
    async fn narrow_accepts_a_scan() {
        check_scan(AfterScan::DuringQuery {
            whole: false,
            replace: false,
        })
        .await;
    }

    #[tokio::test]
    async fn whole_accepts_a_scan() {
        check_scan(AfterScan::DuringQuery {
            whole: true,
            replace: false,
        })
        .await;
    }

    #[tokio::test]
    async fn mixed_search_keeps_valid_same_generation_scan() {
        check_scan(AfterScan::Unchanged).await;
    }

    #[tokio::test]
    async fn mixed_search_drops_valid_scan_from_another_generation() {
        check_scan(AfterScan::ReplaceGeneration).await;
    }

    #[tokio::test]
    async fn mixed_search_drops_invalid_scan_from_same_generation() {
        check_scan(AfterScan::InvalidateVectors).await;
    }
}

async fn transition(
    store: &SqliteStorage,
    scope: &hylla_model::Scope,
    fence: &hylla_storage_sqlite::BoardEmbedFence,
    clock: &BoardEmbedClock,
    generation: &str,
) {
    store
        .board_embed_begin_generation(scope, fence, clock, generation)
        .await
        .unwrap()
        .unwrap();
    assert!(
        !store
            .board_embed_close_page(scope, fence, clock, generation, 16)
            .await
            .unwrap()
            .unwrap()
            .more
    );
    assert!(
        !store
            .board_embed_fill_page(scope, fence, clock, generation, 16)
            .await
            .unwrap()
            .unwrap()
            .more
    );
}

async fn check_scan(change: AfterScan) {
    let dir = tempfile::tempdir().unwrap();
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).unwrap();
    let server = GatedEmbeddingsServer::bind().expect("owned query fixture");
    let url = server.base_url();
    let mut host = Cascade::new();
    host.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).unwrap());
    host.push(Layer::defaults(WEIGHTS_DEFAULTS_TOML).unwrap());
    host.push(Layer::defaults(&format!(
        "[models.embed_board]\nmodel = 'fx/plover'\nembedding_dim = 3\nmax_input_tokens = 8192\ntokenizer = 'cl100k_base'\nmax_batch_tokens = 8192\n\
         [providers.fx]\nbase_url = '{url}/v1'\nauth_mode = 'none'\ntimeout_ms = 2000\nconnect_timeout_ms = 2000\n"
    )).unwrap());
    let db = SettingsDb::open_in_memory().await.unwrap();
    db.board_search_set(&BoardSearchSettings {
        embeddings: true,
        embedding_model: Some("embed_board".into()),
        similarity_threshold: Some(0.5),
        keyword_weight: 1.0,
        vector_weight: 1.0,
        search_deadline_ms: Some(30_000),
        embed_comments: false,
    })
    .await
    .unwrap();
    let mut work = WorkGraph::open_at(&path, &host).await.unwrap();
    let columns = DeclaredColumns::new(["backlog"]).unwrap();
    for (key, title) in [
        ("near", "plover"),
        ("far", "weather"),
        ("refused", "clouds"),
        ("waiting", "sun"),
    ] {
        work.create_card(
            NewCard {
                key: key.into(),
                author: Author::new("person").unwrap(),
                title: title.into(),
                column: "backlog".into(),
                body: "a field note".into(),
                to: vec![],
            },
            &columns,
        )
        .await
        .unwrap();
    }
    let store = SqliteStorage::open_local_as(path.as_std_path(), StoreRole::Work)
        .await
        .unwrap();
    store
        .configure_embedding_dim(NonZeroU32::new(3).unwrap())
        .unwrap();
    store.ensure_schema().await.unwrap();
    let scope = work.scope.clone();
    let generation =
        crate::embed::generation(&db.current_cascade(&host).await.unwrap(), "embed_board").unwrap();
    let clock: BoardEmbedClock = Arc::new(|| 1000);
    let lease = store
        .board_embed_claim(&scope, "fixture", &clock, 1000)
        .await
        .unwrap()
        .unwrap();
    store
        .board_embed_begin_generation(&scope, &lease, &clock, &generation)
        .await
        .unwrap()
        .unwrap();
    let request = || BoardSearchRequest {
        query: Some("plover".into()),
        mode: Some(SearchMode::Mixed),
        ..Default::default()
    };
    // Capture the public mixed score with no vectors before installing the scan pause.
    let pending = search_board_as_declared(&work, Some(&db), Some(&host), request())
        .await
        .unwrap();
    assert_eq!(pending.filtered.not_embedded_yet, 4);
    assert!(
        !store
            .board_embed_close_page(&scope, &lease, &clock, &generation, 16)
            .await
            .unwrap()
            .unwrap()
            .more
    );
    assert!(
        !store
            .board_embed_fill_page(&scope, &lease, &clock, &generation, 16)
            .await
            .unwrap()
            .unwrap()
            .more
    );
    let mut writes = Vec::new();
    for (key, outcome) in [
        ("near", EmbeddingOutcome::Embedded(vec![1., 0., 0.])),
        ("far", EmbeddingOutcome::Embedded(vec![0., 1., 0.])),
        ("refused", EmbeddingOutcome::RejectedOverCap),
    ] {
        let id = work.id_for(WorkNodeKind::Card, key).unwrap();
        let row = store.get_node(&scope, &id).await.unwrap();
        writes.push(EmbeddingWrite {
            node_id: id,
            facet: EmbeddingFacet::Content,
            expected_snapshot_start: row.version.snapshot_start,
            expected_content_fingerprint: row.core.content_fingerprint(),
            outcome,
        });
    }
    let published = store
        .board_embed_publish(&scope, &lease, &clock, &generation, writes)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((published.embedded, published.too_long), (2, 1));
    work.after_vector_scan = Some(super::ScanPause::default());
    if matches!(
        change,
        AfterScan::DuringQuery { .. }
            | AfterScan::WidthChange { .. }
            | AfterScan::InvalidWidthInCurrentGeneration
    ) {
        let same_generation_error = matches!(change, AfterScan::InvalidWidthInCurrentGeneration);
        let changed_width =
            matches!(change, AfterScan::WidthChange { .. }) || same_generation_error;
        let (whole, replace) = match change {
            AfterScan::DuringQuery { whole, replace } => (whole, replace),
            AfterScan::WidthChange { whole } => (whole, true),
            AfterScan::InvalidWidthInCurrentGeneration => (false, true),
            _ => unreachable!(),
        };
        let run = async {
            let cascade = db.current_cascade(&host).await.unwrap();
            let vectors = crate::BoardVectors::reading(
                &work,
                &cascade,
                crate::BoardEmbedder::resolve(&cascade, "embed_board").unwrap(),
                0.5,
            )
            .await
            .unwrap()
            .embedding_comments(false);
            let range = hylla_config::resolve_weights_config(&cascade).unwrap();
            let req = super::BoardSearch {
                query: Some(super::BoardQuery::Mixed {
                    text: "plover".into(),
                    weights: super::MixedWeights {
                        keyword: super::UnitWeight::new(1.).unwrap(),
                        vector: super::UnitWeight::new(1.).unwrap(),
                        base_scale: range.base_scale.value,
                        relevance_half_saturation: range.relevance_half_saturation.value,
                    },
                }),
                ..Default::default()
            };
            let searching = async {
                if whole {
                    work.search_board_whole_read_by_meaning(&req, Some(&vectors), Some(&db))
                        .await
                } else {
                    work.search_board_deciding(&req, Some(&vectors), Some(&db))
                        .await
                }
            };
            tokio::pin!(searching);
            let reader = tokio::task::spawn_blocking(move || {
                let call = server
                    .next_call(std::time::Duration::from_secs(30))
                    .expect("query from A");
                (server, call)
            });
            let (server, call) = tokio::select! {
                held = reader => held.unwrap(),
                result = &mut searching => panic!("search ended before query: {result:?}"),
            };
            assert_eq!(call.call().inputs, ["plover"]);
            let marker = work.id_for(WorkNodeKind::Card, "far").unwrap();
            if replace {
                let stored_generation = if same_generation_error {
                    generation.as_str()
                } else {
                    "B"
                };
                if same_generation_error {
                    transition(&store, &scope, &lease, &clock, "B").await;
                }
                transition(&store, &scope, &lease, &clock, stored_generation).await;
                let replacement;
                let publisher = if changed_width {
                    // Rebuild only this owned fixture's vector table with B's width.
                    let conn = rusqlite::Connection::open(path.as_std_path()).unwrap();
                    conn.execute_batch("DROP TABLE node_embeddings").unwrap();
                    drop(conn);
                    replacement = SqliteStorage::open_local_as(path.as_std_path(), StoreRole::Work)
                        .await
                        .unwrap();
                    replacement
                        .configure_embedding_dim(NonZeroU32::new(2).unwrap())
                        .unwrap();
                    replacement.ensure_schema().await.unwrap();
                    &replacement
                } else {
                    &store
                };
                let row = publisher.get_node(&scope, &marker).await.unwrap();
                let published = publisher
                    .board_embed_publish(
                        &scope,
                        &lease,
                        &clock,
                        stored_generation,
                        vec![EmbeddingWrite {
                            node_id: marker.clone(),
                            facet: EmbeddingFacet::Content,
                            expected_snapshot_start: row.version.snapshot_start,
                            expected_content_fingerprint: row.core.content_fingerprint(),
                            outcome: EmbeddingOutcome::Embedded(if changed_width {
                                vec![4., 3.]
                            } else {
                                vec![4., 3., 0.]
                            }),
                        }],
                    )
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(published.embedded, 1);
            }
            call.respond(EmbeddingsReply::Vectors(vec![vec![1., 0., 0.]]))
                .unwrap();
            if same_generation_error {
                let error = searching
                    .await
                    .expect_err("matching generation must surface scan failure");
                assert!(matches!(error, crate::WorkError::Storage(_)), "{error:?}");
                return;
            }
            let pause = work.after_vector_scan.as_ref().unwrap();
            tokio::select! {
                () = pause.scanned.notified() => {},
                result = &mut searching => panic!("search ended before scan: {result:?}"),
            }
            let hits = pause.hits.get().expect("actual scan hits");
            if replace {
                assert!(hits.is_empty(), "the published B marker must not be scored");
                if !changed_width {
                    transition(&store, &scope, &lease, &clock, &generation).await;
                }
            } else {
                assert_eq!(hits.len(), 2);
            }
            let state = store.board_embed_state(&scope, clock()).await.unwrap();
            assert_eq!(
                (state.generation.as_deref(), state.vectors_valid),
                (
                    Some(if changed_width {
                        "B"
                    } else {
                        generation.as_str()
                    }),
                    true
                )
            );
            pause.resume.notify_one();
            let page = searching.await.unwrap();
            assert_eq!(page.matched, crate::MatchCount::Exactly(1));
            let [card] = page.cards.as_slice() else {
                panic!("expected one keyword card: {:?}", page.cards)
            };
            assert_eq!(card.key, "near");
            assert!(card.reasons.iter().any(|r| r.via == MatchVia::Keyword));
            if replace {
                let [baseline] = pending.cards.as_slice() else {
                    panic!("expected one pending keyword match")
                };
                assert!(baseline.score.is_some());
                assert_eq!(card.score, baseline.score);
                assert_eq!(card.reasons, baseline.reasons);
                assert_eq!(page.report.not_embedded_yet, 4);
                assert!(page.report.not_embedded.is_empty());
                assert_eq!(page.report.below_threshold, 0);
            } else {
                assert!(card.reasons.iter().any(|r| r.via == MatchVia::Vector));
                assert_eq!(page.report.not_embedded_yet, 1);
                assert_eq!(
                    page.report.not_embedded,
                    [work.id_for(WorkNodeKind::Card, "refused").unwrap()]
                );
                assert_eq!(page.report.below_threshold, 1);
            }
            assert_eq!(server.requests().len(), 1);
        };
        tokio::time::timeout(std::time::Duration::from_secs(30), run)
            .await
            .expect("query and scan barriers");
        store.board_embed_release(&scope, &lease).await.unwrap();
        return;
    }
    let searching = search_board_as_declared(&work, Some(&db), Some(&host), request());
    let pause = work.after_vector_scan.as_ref().unwrap();
    let responder = tokio::task::spawn_blocking(move || {
        let query = server
            .next_call(std::time::Duration::from_secs(30))
            .expect("query");
        assert_eq!(query.call().inputs, ["plover"]);
        query
            .respond(EmbeddingsReply::Vectors(vec![vec![1.0, 0.0, 0.0]]))
            .unwrap();
        server
    });
    tokio::pin!(searching);
    tokio::select! {
        () = pause.scanned.notified() => {},
        result = &mut searching => panic!("search ended before the scan pause: {result:?}"),
    }
    let before = store.board_embed_state(&scope, clock()).await.unwrap();
    let original = generation.as_str();
    assert_eq!(
        (before.generation.as_deref(), before.vectors_valid),
        (Some(original), true)
    );
    let (expected, valid) = match change {
        AfterScan::DuringQuery { .. }
        | AfterScan::WidthChange { .. }
        | AfterScan::InvalidWidthInCurrentGeneration => unreachable!(),
        AfterScan::Unchanged => (original, true),
        AfterScan::ReplaceGeneration => ("replacement", true),
        AfterScan::InvalidateVectors => (original, false),
    };
    if !matches!(change, AfterScan::Unchanged) {
        // The worker changes both guards together and resets refusal state. This single-scope
        // fixture changes only the guard under test, leaving every scanned row intact.
        let conn = rusqlite::Connection::open(path.as_std_path()).unwrap();
        assert_eq!(
            conn.execute(
                "UPDATE board_embed_state SET generation = ?1, vectors_valid = ?2
             WHERE generation = ?3 AND vectors_valid = 1",
                rusqlite::params![expected, valid, original],
            )
            .unwrap(),
            1
        );
    }
    let after = store.board_embed_state(&scope, clock()).await.unwrap();
    assert_eq!(
        (after.generation.as_deref(), after.vectors_valid),
        (Some(expected), valid)
    );
    pause.resume.notify_one();
    let answer = searching.await.unwrap();
    let [card] = answer.cards.as_slice() else {
        panic!("expected only the plover card: {:?}", answer.cards)
    };
    assert_eq!(card.key, "near");
    assert!(card.reasons.iter().any(|r| r.via == MatchVia::Keyword));
    if matches!(change, AfterScan::Unchanged) {
        assert!(card.reasons.iter().any(|r| r.via == MatchVia::Vector));
        assert_eq!(answer.filtered.not_embedded_yet, 1);
        assert_eq!(
            answer.filtered.not_embedded,
            [work.id_for(WorkNodeKind::Card, "refused").unwrap()]
        );
        assert_eq!(answer.filtered.below_threshold, 1);
    } else {
        assert!(card.reasons.iter().all(|r| r.via == MatchVia::Keyword));
        assert_eq!(answer.filtered.not_embedded_yet, 4);
        assert!(answer.filtered.not_embedded.is_empty());
        assert_eq!(answer.filtered.below_threshold, 0);
        let [baseline] = pending.cards.as_slice() else {
            panic!("expected one pending keyword hit")
        };
        assert_eq!(baseline.key, card.key);
        assert!(baseline.score.is_some());
        assert_eq!(card.score, baseline.score);
    }
    assert_eq!(responder.await.unwrap().requests().len(), 1);
    store.board_embed_release(&scope, &lease).await.unwrap();
}
