//! The board embedding worker's change of model and its publish, at the
//! adapter, in both board file formats. Real files on a temp folder, with
//! vectors written through the store and read raw and through its search.

use std::num::NonZeroU32;

use crate::board_embed_support::*;
use hylla_storage::{EmbeddingFacet, EmbeddingOutcome, VectorIndex};
use hylla_storage_sqlite::{
    BoardEmbedGeneration, BoardEmbedPhase, BoardEmbedPublished, BoardEmbedRefused, SqliteStorage,
};
use hylla_test_support::board_format::BOARD_FORMATS;
use hylla_test_support::rows::open_sql;
use rusqlite::Connection;

const RECEIPT: &str = "a receipt of no board text";

async fn begin(
    store: &SqliteStorage,
    fence: &hylla_storage_sqlite::BoardEmbedFence,
    model: &str,
) -> BoardEmbedGeneration {
    done(
        store
            .board_embed_begin_generation(&scope(), fence, &fixed(NOW), model)
            .await
            .expect("begin"),
    )
}

async fn publish(
    store: &SqliteStorage,
    fence: &hylla_storage_sqlite::BoardEmbedFence,
    model: &str,
    writes: Vec<hylla_storage::EmbeddingWrite>,
) -> Result<BoardEmbedPublished, BoardEmbedRefused> {
    store
        .board_embed_publish(&scope(), fence, &fixed(NOW), model, writes)
        .await
        .expect("publish")
}

fn rejected(conn: &Connection, key: &str) -> i64 {
    conn.query_row(
        &format!(
            "SELECT embedding_rejected FROM nodes WHERE node_id = ?1 AND {open}",
            open = open_sql("")
        ),
        [id(key)],
        |row| row.get(0),
    )
    .expect("flag")
}

/// A file whose vectors were written before any claim: three board vectors,
/// one closed board vector, one too-long mark and one vector of another kind.
async fn seeded(store: &SqliteStorage, conn: &Connection) {
    insert(conn, "a", "work.card", 1, CARD);
    insert(conn, "b", "work.comment", 2, TEXT);
    insert(conn, "c", "work.question", 3, TEXT);
    insert(conn, "long", "work.answer", 4, TEXT);
    insert(conn, "code", "code.Function", 5, RECEIPT);
    VectorIndex::apply_embedding_outcomes(
        store,
        &scope(),
        vec![
            embedded("a", "work.card", 1, CARD, 0),
            embedded("b", "work.comment", 2, TEXT, 1),
            embedded("c", "work.question", 3, TEXT, 2),
            write_for(
                "long",
                "work.answer",
                4,
                TEXT,
                EmbeddingOutcome::RejectedOverCap,
            ),
            embedded("code", "code.Function", 5, RECEIPT, 0),
        ],
    )
    .await
    .expect("seed vectors");
    new_version(conn, "a", "work.card", 6, CARD);
    VectorIndex::apply_embedding_outcomes(
        store,
        &scope(),
        vec![embedded("a", "work.card", 6, CARD, 1)],
    )
    .await
    .expect("a new vector closes the old");
}

#[tokio::test]
async fn a_new_model_closes_board_vectors_in_pages_and_leaves_the_rest() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        seeded(&store, &conn).await;
        assert_eq!(
            vectors(&conn),
            [
                ("a".into(), 1, 6),
                ("a".into(), 6, -1),
                ("b".into(), 2, -1),
                ("c".into(), 3, -1),
                ("code".into(), 5, -1)
            ],
            "control: {format:?}"
        );
        assert_eq!(rejected(&conn, "long"), 1, "control: {format:?}");
        let fence = claim(&store, "w", NOW).await;
        let state = store.board_embed_state(&scope(), NOW).await.expect("state");
        assert!(
            !state.vectors_valid,
            "{format:?}: vectors of no known model"
        );
        assert_eq!(
            begin(&store, &fence, MODEL).await,
            BoardEmbedGeneration::Begun
        );

        let page = |limit| {
            let (store, fence) = (&store, &fence);
            async move { done(close(store, fence, MODEL, limit).await) }
        };
        let first = page(2).await;
        assert_eq!((first.vectors_deleted, first.more), (2, true), "{format:?}");
        assert_eq!(
            open_vectors(&conn).len(),
            2,
            "{format:?}: one board, one code"
        );
        assert_eq!(
            publish(
                &store,
                &fence,
                MODEL,
                vec![embedded("b", "work.comment", 2, TEXT, 0)]
            )
            .await,
            Err(BoardEmbedRefused::WrongPhase(BoardEmbedPhase::Closing)),
            "{format:?}: no publish while closing"
        );
        assert_eq!(
            open_vectors(&conn).len(),
            2,
            "{format:?}: nothing published"
        );
        let second = page(2).await;
        assert_eq!(
            (second.vectors_deleted, second.rejects_cleared),
            (1, 1),
            "{format:?}"
        );
        assert_eq!(phase_and_cursor(&conn).0, "closing", "{format:?}");
        let last = page(2).await;
        assert_eq!(
            (last.vectors_deleted, last.rejects_cleared, last.more),
            (0, 0, false),
            "{format:?}"
        );
        assert_eq!(phase_and_cursor(&conn).0, "filling", "{format:?}");
        assert_eq!(
            vectors(&conn),
            [("a".into(), 1, 6), ("code".into(), 5, -1)],
            "{format:?}: the closed row and the other kind stay"
        );
        assert_eq!(
            rejected(&conn, "long"),
            0,
            "{format:?}: the mark was the old model's"
        );
        assert_eq!(
            close(&store, &fence, MODEL, 2).await,
            Err(BoardEmbedRefused::WrongPhase(BoardEmbedPhase::Filling)),
            "{format:?}"
        );
    }
}

/// Three board rows and one other row the queue never held, as a file made
/// before the queue: the triggers' rows are cleared.
fn unqueued(conn: &Connection) {
    insert(conn, "a", "work.card", 1, CARD);
    insert(conn, "b", "work.comment", 2, TEXT);
    insert(conn, "c", "work.question", 3, TEXT);
    insert(conn, "d", "work.outcome", 4, TEXT);
    insert(conn, "e", "work.answer", 5, TEXT);
    insert(
        conn,
        "file",
        "work.attachment",
        6,
        r#"{"body":"notes.txt"}"#,
    );
    insert(conn, "receipt", "work.receipt", 7, TEXT);
    conn.execute("DELETE FROM board_embed_queue", [])
        .expect("as before the queue");
}

async fn fill(
    store: &SqliteStorage,
    fence: &hylla_storage_sqlite::BoardEmbedFence,
    model: &str,
    limit: u32,
) -> Result<hylla_storage_sqlite::BoardEmbedFillPage, BoardEmbedRefused> {
    store
        .board_embed_fill_page(&scope(), fence, &fixed(NOW), model, limit)
        .await
        .expect("fill")
}

async fn close(
    store: &SqliteStorage,
    fence: &hylla_storage_sqlite::BoardEmbedFence,
    model: &str,
    limit: u32,
) -> Result<hylla_storage_sqlite::BoardEmbedClosePage, BoardEmbedRefused> {
    store
        .board_embed_close_page(&scope(), fence, &fixed(NOW), model, limit)
        .await
        .expect("close")
}

/// Takes a claimed scope to the fill.
async fn to_filling(store: &SqliteStorage, fence: &hylla_storage_sqlite::BoardEmbedFence) {
    begin(store, fence, MODEL).await;
    while done(close(store, fence, MODEL, 100).await).more {}
}

#[tokio::test]
async fn the_fill_queues_each_row_once_in_pages_and_keeps_what_is_queued() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        unqueued(&conn);
        let fence = claim(&store, "w", NOW).await;
        to_filling(&store, &fence).await;
        // One row already queued and failed; one already has a vector.
        conn.execute(
            "INSERT INTO board_embed_queue (scope_kind, artifact_id, branch, node_id, snapshot_start, state, tries)
             VALUES ('artifact', 'hylla.work', 'main', ?1, ?2, 'failed', 5)",
            rusqlite::params![id("b"), at(2).value()],
        )
        .expect("failed row");
        // The worker's own vector of a row queued and published mid-fill.
        conn.execute(
            "INSERT INTO board_embed_queue (scope_kind, artifact_id, branch, node_id, snapshot_start)
             VALUES ('artifact', 'hylla.work', 'main', ?1, ?2)",
            rusqlite::params![id("c"), at(3).value()],
        )
        .expect("c waits");
        let report = done(
            publish(
                &store,
                &fence,
                MODEL,
                vec![embedded("c", "work.question", 3, TEXT, 0)],
            )
            .await,
        );
        assert_eq!(report.embedded, 1, "{format:?}: a vector");
        let mut pages = Vec::new();
        loop {
            let page = done(fill(&store, &fence, MODEL, 3).await);
            let (phase, _, _, valid) = phase_and_cursor(&conn);
            pages.push(page);
            if !page.more {
                assert_eq!((phase.as_str(), valid), ("idle", 1), "{format:?}");
                break;
            }
            assert_eq!((phase.as_str(), valid), ("filling", 0), "{format:?}");
        }
        assert_eq!(
            pages.len(),
            3,
            "{format:?}: seven rows walked three at a time"
        );
        assert_eq!(pages.iter().map(|p| p.queued).sum::<u64>(), 3, "{format:?}");
        assert_eq!(
            queued(&conn),
            [
                waiting("a", 1),
                ("b".into(), 2, "failed".into(), 5),
                waiting("d", 4),
                waiting("e", 5)
            ],
            "{format:?}"
        );
        assert_eq!(
            fill(&store, &fence, MODEL, 3).await,
            Err(BoardEmbedRefused::WrongPhase(BoardEmbedPhase::Idle)),
            "{format:?}"
        );
    }
}

/// The walked part of the fill, as names.
fn walked(conn: &Connection, keys: &[&str]) -> Vec<String> {
    let (_, cursor, _, _) = phase_and_cursor(conn);
    let cursor = cursor.expect("a cursor");
    keys.iter()
        .filter(|key| id(key) <= cursor)
        .map(|key| (*key).to_owned())
        .collect()
}

#[tokio::test]
async fn new_text_behind_the_cursor_is_queued_and_a_restart_resumes_from_it() {
    const KEYS: [&str; 5] = ["a", "b", "c", "d", "e"];
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        unqueued(&conn);
        let fence = claim(&store, "w", NOW).await;
        to_filling(&store, &fence).await;
        // Three rows hold at least one of the five: only two others exist.
        assert!(
            done(fill(&store, &fence, MODEL, 3).await).more,
            "{format:?}"
        );
        let behind = walked(&conn, &KEYS);
        let key = behind.first().expect("control: a row behind the cursor");
        let kind: String = conn
            .query_row("SELECT kind FROM nodes WHERE name = ?1", [key], |row| {
                row.get(0)
            })
            .expect("kind");
        let text = if kind == "work.card" {
            r#"{"title":"new","body":"new text","column":"todo"}"#
        } else {
            r#"{"body":"new text"}"#
        };
        new_version(&conn, key, &kind, 9, text);
        let cursor = phase_and_cursor(&conn);
        drop(store);

        let store = open(&path).await;
        assert_eq!(phase_and_cursor(&conn), cursor, "{format:?}: kept on disk");
        let after = claim(&store, "v", fence.lease_until_ms).await;
        while done(fill(&store, &after, MODEL, 2).await).more {}
        let mut expected: Vec<_> = KEYS
            .iter()
            .filter(|k| **k != key.as_str())
            .map(|k| waiting(k, i64::from(k.as_bytes()[0] - b'a') + 1))
            .collect();
        expected.push(waiting(key, 9));
        expected.sort();
        assert_eq!(queued(&conn), expected, "{format:?}");
        assert_eq!(queue_rows(&conn), 5, "{format:?}: no row twice");
    }
}

#[tokio::test]
async fn a_new_model_during_a_fill_voids_it_and_the_old_model_is_refused() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        unqueued(&conn);
        let fence = claim(&store, "w", NOW).await;
        to_filling(&store, &fence).await;
        done(fill(&store, &fence, MODEL, 2).await);
        conn.execute("UPDATE board_embed_queue SET state = 'too_long'", [])
            .expect("model-bound marks");
        let before = dump(&conn);
        assert_eq!(
            begin(&store, &fence, MODEL).await,
            BoardEmbedGeneration::Unchanged,
            "{format:?}"
        );
        assert_eq!(
            dump(&conn),
            before,
            "{format:?}: the same model changes nothing"
        );
        assert_eq!(
            begin(&store, &fence, "model-two").await,
            BoardEmbedGeneration::Begun,
            "{format:?}"
        );
        assert_eq!(
            phase_and_cursor(&conn),
            ("closing".into(), None, None, 0),
            "{format:?}"
        );
        assert!(
            queued(&conn)
                .iter()
                .all(|(_, _, state, tries)| state == "waiting" && *tries == 0),
            "{format:?}: model-bound marks reset"
        );
        let before = dump(&conn);
        assert_eq!(
            fill(&store, &fence, MODEL, 2).await,
            Err(BoardEmbedRefused::WrongGeneration),
            "{format:?}"
        );
        assert_eq!(
            publish(
                &store,
                &fence,
                MODEL,
                vec![embedded("a", "work.card", 1, CARD, 0)]
            )
            .await,
            Err(BoardEmbedRefused::WrongGeneration),
            "{format:?}"
        );
        assert_eq!(
            close(&store, &fence, MODEL, 2).await,
            Err(BoardEmbedRefused::WrongGeneration),
            "{format:?}"
        );
        assert_eq!(dump(&conn), before, "{format:?}: nothing written");
    }
}

#[tokio::test]
async fn the_fill_refuses_when_a_queue_trigger_is_missing() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        unqueued(&conn);
        let fence = claim(&store, "w", NOW).await;
        to_filling(&store, &fence).await;
        conn.execute_batch("DROP TRIGGER board_embed_queue_au")
            .expect("drop");
        let before = dump(&conn);
        assert_eq!(
            fill(&store, &fence, MODEL, 10).await,
            Err(BoardEmbedRefused::QueueTriggersMissing),
            "{format:?}"
        );
        assert_eq!(dump(&conn), before, "{format:?}: nothing written");
    }
}

#[tokio::test]
async fn a_published_vector_is_found_and_a_too_long_piece_is_marked() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        insert(&conn, "b", "work.comment", 2, TEXT);
        let fence = ready(&store, "w").await;
        let report = done(
            publish(
                &store,
                &fence,
                MODEL,
                vec![
                    embedded("a", "work.card", 1, CARD, 0),
                    write_for(
                        "b",
                        "work.comment",
                        2,
                        TEXT,
                        EmbeddingOutcome::RejectedOverCap,
                    ),
                ],
            )
            .await,
        );
        assert_eq!(
            report,
            BoardEmbedPublished {
                embedded: 1,
                too_long: 1,
                changed: 0,
                not_queued: 0
            },
            "{format:?}"
        );
        assert_eq!(open_vectors(&conn), [("a".into(), 1)], "{format:?}");
        assert_eq!(
            queued(&conn),
            [("b".into(), 2, "too_long".into(), 0)],
            "{format:?}"
        );
        assert_eq!(rejected(&conn, "b"), 1, "{format:?}");
        let hits = VectorIndex::top_k(
            &store,
            &vector(0),
            NonZeroU32::new(5).expect("k"),
            Some(&scope()),
        )
        .await
        .expect("search");
        assert_eq!(
            hits.iter().map(|hit| hit.id.clone()).collect::<Vec<_>>(),
            [node_id("a")],
            "{format:?}"
        );
    }
}

#[tokio::test]
async fn a_stale_or_deleted_piece_is_counted_changed_and_the_rest_publish() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        insert(&conn, "b", "work.comment", 2, TEXT);
        insert(&conn, "c", "work.question", 3, TEXT);
        insert(&conn, "d", "work.outcome", 4, TEXT);
        insert(&conn, "e", "work.answer", 5, TEXT);
        let fence = ready(&store, "w").await;
        // After the page read: a new version of b, c deleted, d rewritten in place.
        new_version(&conn, "b", "work.comment", 6, r#"{"body":"new text"}"#);
        conn.execute("DELETE FROM nodes WHERE name = 'c'", [])
            .expect("delete");
        conn.execute(
            "UPDATE nodes SET content = '{\"body\":\"rewritten\"}' WHERE name = 'd'",
            [],
        )
        .expect("rewrite");
        // A queue row the trigger did not remove, for the stale version.
        conn.execute(
            "INSERT INTO board_embed_queue (scope_kind, artifact_id, branch, node_id, snapshot_start)
             VALUES ('artifact', 'hylla.work', 'main', ?1, ?2)",
            rusqlite::params![id("b"), at(2).value()],
        )
        .expect("a stale row");
        let report = done(
            publish(
                &store,
                &fence,
                MODEL,
                vec![
                    embedded("a", "work.card", 1, CARD, 0),
                    embedded("b", "work.comment", 2, TEXT, 1),
                    embedded("c", "work.question", 3, TEXT, 2),
                    embedded("d", "work.outcome", 4, TEXT, 0),
                    embedded("e", "work.answer", 5, TEXT, 1),
                ],
            )
            .await,
        );
        assert_eq!(
            report,
            BoardEmbedPublished {
                embedded: 2,
                too_long: 0,
                changed: 3,
                not_queued: 0
            },
            "{format:?}"
        );
        assert_eq!(
            open_vectors(&conn),
            [("a".into(), 1), ("e".into(), 5)],
            "{format:?}: nothing under an old version"
        );
        let stale: i64 = conn
            .query_row(
                "SELECT count(*) FROM board_embed_queue WHERE node_id = ?1 AND snapshot_start = ?2",
                rusqlite::params![id("b"), at(2).value()],
                |row| row.get(0),
            )
            .expect("count");
        assert_eq!(stale, 0, "{format:?}: the old version's row is gone");
        assert_eq!(
            queued(&conn),
            [waiting("b", 6), waiting("d", 4)],
            "{format:?}: the new text still waits"
        );
    }
}

/// A batch whose every piece moved on since its read is not an error: it
/// writes no vector and leaves the new text's queue rows as they were.
#[tokio::test]
async fn a_batch_in_which_every_piece_changed_writes_no_vector_and_is_not_an_error() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        insert(&conn, "b", "work.comment", 2, TEXT);
        insert(&conn, "c", "work.question", 3, TEXT);
        let fence = ready(&store, "w").await;
        new_version(&conn, "a", "work.card", 6, CARD);
        new_version(&conn, "b", "work.comment", 7, r#"{"body":"new text"}"#);
        conn.execute(
            "UPDATE nodes SET content = '{\"body\":\"rewritten\"}' WHERE name = 'c'",
            [],
        )
        .expect("rewrite");
        let before = dump(&conn);
        let report = done(
            publish(
                &store,
                &fence,
                MODEL,
                vec![
                    embedded("a", "work.card", 1, CARD, 0),
                    embedded("b", "work.comment", 2, TEXT, 1),
                    embedded("c", "work.question", 3, TEXT, 2),
                ],
            )
            .await,
        );
        assert_eq!(
            report,
            BoardEmbedPublished {
                embedded: 0,
                too_long: 0,
                changed: 3,
                not_queued: 0
            },
            "{format:?}"
        );
        assert!(open_vectors(&conn).is_empty(), "{format:?}: no vector");
        assert_eq!(
            queued(&conn),
            [waiting("a", 6), waiting("b", 7), waiting("c", 3)],
            "{format:?}: the new text waits"
        );
        assert_eq!(dump(&conn), before, "{format:?}: nothing written");
    }
}

/// Pieces deleted between two pages of the close, one row and all and one
/// closed: the close still ends and starts the fill, leaves no open vector
/// of them, and the fill queues neither.
#[tokio::test]
async fn a_piece_deleted_during_the_close_leaves_no_open_vector_and_is_not_queued() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        insert(&conn, "b", "work.comment", 2, TEXT);
        insert(&conn, "c", "work.question", 3, TEXT);
        insert(&conn, "d", "work.outcome", 4, TEXT);
        VectorIndex::apply_embedding_outcomes(
            &store,
            &scope(),
            vec![
                embedded("a", "work.card", 1, CARD, 0),
                embedded("b", "work.comment", 2, TEXT, 1),
                embedded("c", "work.question", 3, TEXT, 2),
                embedded("d", "work.outcome", 4, TEXT, 0),
            ],
        )
        .await
        .expect("seed vectors");
        conn.execute("DELETE FROM board_embed_queue", [])
            .expect("as before the queue");
        let fence = claim(&store, "w", NOW).await;
        begin(&store, &fence, MODEL).await;
        let first = done(close(&store, &fence, MODEL, 1).await);
        assert_eq!((first.vectors_deleted, first.more), (1, true), "{format:?}");
        conn.execute("DELETE FROM nodes WHERE name IN ('b', 'c')", [])
            .expect("delete");
        conn.execute(
            "UPDATE nodes SET snapshot_end = ?1 WHERE name = 'd'",
            [at(5).value()],
        )
        .expect("close d");
        while done(close(&store, &fence, MODEL, 1).await).more {}
        assert_eq!(phase_and_cursor(&conn).0, "filling", "{format:?}");
        assert!(
            open_vectors(&conn).is_empty(),
            "{format:?}: {:?}",
            open_vectors(&conn)
        );
        while done(fill(&store, &fence, MODEL, 2).await).more {}
        assert_eq!(queued(&conn), [waiting("a", 1)], "{format:?}");
        assert_eq!(queue_rows(&conn), 1, "{format:?}: only a is queued");
    }
}

#[tokio::test]
async fn a_batch_for_another_model_writes_nothing() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        let fence = ready(&store, "w").await;
        let before = dump(&conn);
        assert_eq!(
            publish(
                &store,
                &fence,
                "model-two",
                vec![embedded("a", "work.card", 1, CARD, 0)]
            )
            .await,
            Err(BoardEmbedRefused::WrongGeneration),
            "{format:?}"
        );
        assert_eq!(dump(&conn), before, "{format:?}");
    }
}

#[tokio::test]
async fn a_waiting_content_piece_is_published_and_its_queue_row_goes() {
    for format in BOARD_FORMATS {
        let rows = [("a", "work.card", 1, CARD)];
        let writes = vec![embedded("a", "work.card", 1, CARD, 0)];
        let run = published(format, &rows, |_| {}, writes).await;
        assert_eq!(run.report, counts(1, 0, 0), "{format:?}");
        assert_eq!(open_vectors(&run.conn), [("a".into(), 1)], "{format:?}");
        assert_eq!(queue_rows(&run.conn), 0, "{format:?}");
    }
}

#[tokio::test]
async fn a_file_piece_is_not_queued_and_writes_nothing() {
    a_piece_the_queue_never_holds_writes_nothing("work.attachment", FILE).await;
}

#[tokio::test]
async fn a_run_step_piece_is_not_queued_and_writes_nothing() {
    a_piece_the_queue_never_holds_writes_nothing("work.card", STEP).await;
}

#[tokio::test]
async fn a_summary_piece_of_a_waiting_card_writes_nothing_and_the_card_still_waits() {
    for format in BOARD_FORMATS {
        let rows = [("a", "work.card", 1, CARD)];
        let mut summary = embedded("a", "work.card", 1, CARD, 0);
        summary.facet = EmbeddingFacet::Summary;
        let run = published(format, &rows, |conn| summarize(conn, "a"), vec![summary]).await;
        assert_eq!(run.report, counts(0, 0, 1), "{format:?}");
        assert_eq!(dump(&run.conn), run.before, "{format:?}: nothing written");
        assert_eq!(queued(&run.conn), [waiting("a", 1)], "{format:?}");
    }
}

#[tokio::test]
async fn a_too_long_result_for_a_piece_not_queued_makes_no_queue_row() {
    for format in BOARD_FORMATS {
        let rows = [
            ("a", "work.card", 1, CARD),
            ("file", "work.attachment", 2, FILE),
        ];
        let long = EmbeddingOutcome::RejectedOverCap;
        let writes = vec![
            write_for("a", "work.card", 1, CARD, long.clone()),
            write_for("file", "work.attachment", 2, FILE, long),
        ];
        let run = published(format, &rows, unqueue, writes).await;
        assert_eq!(run.report, counts(0, 0, 2), "{format:?}");
        assert_eq!(queue_rows(&run.conn), 0, "{format:?}: no row made");
        assert_eq!(dump(&run.conn), run.before, "{format:?}: nothing written");
    }
}

#[tokio::test]
async fn a_mixed_batch_publishes_the_waiting_pieces_and_drops_the_rest() {
    for format in BOARD_FORMATS {
        let rows = [
            ("a", "work.card", 1, CARD),
            ("b", "work.comment", 2, TEXT),
            ("file", "work.attachment", 3, FILE),
            ("step", "work.card", 4, STEP),
        ];
        let writes = vec![
            embedded("a", "work.card", 1, CARD, 0),
            write_for(
                "b",
                "work.comment",
                2,
                TEXT,
                EmbeddingOutcome::RejectedOverCap,
            ),
            embedded("file", "work.attachment", 3, FILE, 1),
            embedded("step", "work.card", 4, STEP, 2),
        ];
        let run = published(format, &rows, |_| {}, writes).await;
        assert_eq!(run.report, counts(1, 1, 2), "{format:?}");
        assert_eq!(open_vectors(&run.conn), [("a".into(), 1)], "{format:?}");
        assert_eq!(
            queued(&run.conn),
            [("b".into(), 2, "too_long".into(), 0)],
            "{format:?}"
        );
    }
}

#[tokio::test]
async fn a_failed_or_too_long_piece_is_not_waiting_and_writes_nothing() {
    for format in BOARD_FORMATS {
        let rows = [("a", "work.card", 1, CARD), ("b", "work.comment", 2, TEXT)];
        let writes = vec![
            embedded("a", "work.card", 1, CARD, 0),
            embedded("b", "work.comment", 2, TEXT, 1),
        ];
        let settled = |conn: &Connection| {
            let set = |state, key| set_queue_state(conn, state, key);
            assert_eq!(set("failed", "a") + set("too_long", "b"), 2, "control");
        };
        let run = published(format, &rows, settled, writes).await;
        assert_eq!(run.report, counts(0, 0, 2), "{format:?}");
        assert_eq!(dump(&run.conn), run.before, "{format:?}: nothing written");
    }
}
