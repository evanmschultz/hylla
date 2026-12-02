//! The file's guard on board vectors, at the adapter, in both board file
//! formats: in a scope the worker has claimed, only its publish stores an
//! open content vector of board text. Real files on a temp folder; the
//! writes the guard refuses go through the store's plain vector write and
//! through raw SQL.

mod board_embed_support;

use std::num::NonZeroU32;

use board_embed_support::*;
use hylla_storage::{EmbeddingApplyReport, EmbeddingFacet, EmbeddingWrite, Storage, VectorIndex};
use hylla_storage_sqlite::{SqliteStorage, StoreRole};
use hylla_test_support::board_format::BOARD_FORMATS;
use rusqlite::Connection;

const REFUSAL: &str =
    "board vectors are written only by the embedding worker; restart this program";
const CODE: &str = "a function of no board text";

/// The plain vector write an older program runs from inside a search.
async fn plain(
    store: &SqliteStorage,
    writes: Vec<EmbeddingWrite>,
) -> Result<EmbeddingApplyReport, hylla_storage::StorageError> {
    VectorIndex::apply_embedding_outcomes(store, &scope(), writes).await
}

fn assert_refused(error: &dyn std::fmt::Debug, what: &str) {
    let shown = format!("{error:?}");
    assert!(shown.contains(REFUSAL), "{what}: {shown}");
}

/// A raw insert of an open content vector of `key` at `write`.
fn raw_vector(conn: &Connection, key: &str, write: i64) -> rusqlite::Result<usize> {
    conn.execute(
        "INSERT INTO node_embeddings
             (scope_kind, artifact_id, branch, node_id, facet, embedding, snapshot_start)
         VALUES ('artifact', 'hylla.work', 'main', ?1, 'content', zeroblob(?2), ?3)",
        rusqlite::params![id(key), (DIM * 4) as i64, at(write).value()],
    )
}

fn guard_triggers(conn: &Connection) -> i64 {
    conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type = 'trigger' AND name LIKE 'board_embed_guard_%'",
        [],
        |row| row.get(0),
    )
    .expect("count")
}

fn pass_rows(conn: &Connection) -> i64 {
    conn.query_row("SELECT count(*) FROM board_embed_pass", [], |row| {
        row.get(0)
    })
    .expect("count")
}

async fn publish_one(
    store: &SqliteStorage,
    fence: &hylla_storage_sqlite::BoardEmbedFence,
    model: &str,
    writes: Vec<EmbeddingWrite>,
) -> u64 {
    done(
        store
            .board_embed_publish(&scope(), fence, &fixed(NOW), model, writes)
            .await
            .expect("publish"),
    )
    .embedded
}

#[tokio::test]
async fn a_vector_written_without_the_fence_is_refused() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        ready(&store, "w").await;
        assert_eq!(queued(&conn), [waiting("a", 1)], "control: {format:?}");
        let before = dump(&conn);
        let refused = plain(&store, vec![embedded("a", "work.card", 1, CARD, 0)])
            .await
            .expect_err("an unfenced board vector");
        assert_refused(&refused, &format!("{format:?}"));
        assert!(open_vectors(&conn).is_empty(), "{format:?}: no vector");
        assert_eq!(dump(&conn), before, "{format:?}: nothing written");
        assert_eq!(queued(&conn), [waiting("a", 1)], "{format:?}: still waits");
    }
}

#[tokio::test]
async fn a_raw_insert_of_a_board_vector_is_refused() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        ready(&store, "w").await;
        let refused = raw_vector(&conn, "a", 1).expect_err("a raw board vector");
        assert_refused(&refused, &format!("{format:?}"));
        assert!(open_vectors(&conn).is_empty(), "{format:?}");
    }
}

#[tokio::test]
async fn the_worker_publish_writes_and_leaves_no_pass() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        let fence = ready(&store, "w").await;
        let published = publish_one(
            &store,
            &fence,
            MODEL,
            vec![embedded("a", "work.card", 1, CARD, 0)],
        )
        .await;
        assert_eq!(published, 1, "{format:?}");
        assert_eq!(open_vectors(&conn), [("a".into(), 1)], "{format:?}");
        assert_eq!(pass_rows(&conn), 0, "{format:?}: no pass is left");
        let before = dump(&conn);
        let refused = plain(&store, vec![embedded("a", "work.card", 1, CARD, 1)])
            .await
            .expect_err("a rewrite of the worker's vector");
        assert_refused(&refused, &format!("{format:?}"));
        assert_eq!(
            dump(&conn),
            before,
            "{format:?}: the vector is the worker's"
        );
    }
}

#[tokio::test]
async fn an_unfenced_write_during_a_model_change_leaves_no_old_vector() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        insert(&conn, "b", "work.comment", 2, TEXT);
        let fence = ready(&store, "w").await;
        let drained = publish_one(
            &store,
            &fence,
            MODEL,
            vec![
                embedded("a", "work.card", 1, CARD, 0),
                embedded("b", "work.comment", 2, TEXT, 1),
            ],
        )
        .await;
        assert_eq!((drained, queue_rows(&conn)), (2, 0), "control: {format:?}");
        let (s, clock) = (scope(), fixed(NOW));
        done(
            store
                .board_embed_begin_generation(&s, &fence, &clock, "model-two")
                .await
                .expect("begin"),
        );
        while done(
            store
                .board_embed_close_page(&s, &fence, &clock, "model-two", 100)
                .await
                .expect("close"),
        )
        .more
        {}
        assert_eq!(phase_and_cursor(&conn).0, "filling", "control: {format:?}");
        let refused = plain(&store, vec![embedded("b", "work.comment", 2, TEXT, 2)])
            .await
            .expect_err("an old model's vector");
        assert_refused(&refused, &format!("{format:?}"));
        while done(
            store
                .board_embed_fill_page(&s, &fence, &clock, "model-two", 100)
                .await
                .expect("fill"),
        )
        .more
        {}
        assert!(open_vectors(&conn).is_empty(), "{format:?}");
        assert_eq!(
            queued(&conn),
            [waiting("a", 1), waiting("b", 2)],
            "{format:?}: both wait for the new model"
        );
    }
}

#[tokio::test]
async fn an_unfenced_write_on_a_held_piece_is_refused() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        let fence = ready(&store, "w").await;
        let held = done(
            store
                .board_embed_defer(
                    &scope(),
                    &fence,
                    &fixed(NOW),
                    MODEL,
                    &node_id("a"),
                    at(1),
                    10_000,
                )
                .await
                .expect("defer"),
        );
        assert!(held, "control: {format:?}");
        let before = dump(&conn);
        let refused = plain(&store, vec![embedded("a", "work.card", 1, CARD, 0)])
            .await
            .expect_err("a vector of a held piece");
        assert_refused(&refused, &format!("{format:?}"));
        assert_eq!(dump(&conn), before, "{format:?}: nothing written");
    }
}

#[tokio::test]
async fn a_scope_no_worker_claimed_takes_plain_writes() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        let claims: i64 = conn
            .query_row("SELECT count(*) FROM board_embed_state", [], |row| {
                row.get(0)
            })
            .expect("count");
        assert_eq!(claims, 0, "control: {format:?}");
        assert_eq!(guard_triggers(&conn), 2, "control: {format:?}: guarded");
        let report = plain(&store, vec![embedded("a", "work.card", 1, CARD, 0)])
            .await
            .expect("a plain write in an unclaimed scope");
        assert_eq!(report.embedded, 1, "{format:?}");
        assert_eq!(open_vectors(&conn), [("a".into(), 1)], "{format:?}");
    }
}

#[tokio::test]
async fn code_vectors_in_a_claimed_scope_are_not_guarded() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "code", "code.Function", 1, CODE);
        ready(&store, "w").await;
        let report = plain(&store, vec![embedded("code", "code.Function", 1, CODE, 0)])
            .await
            .expect("a code vector");
        assert_eq!(report.embedded, 1, "{format:?}");
        assert_eq!(open_vectors(&conn), [("code".into(), 1)], "{format:?}");
    }
}

#[tokio::test]
async fn a_summary_vector_in_a_claimed_scope_is_not_guarded() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        ready(&store, "w").await;
        summarize(&conn, "a");
        let mut summary = embedded("a", "work.card", 1, CARD, 0);
        summary.facet = EmbeddingFacet::Summary;
        let report = plain(&store, vec![summary])
            .await
            .expect("a summary vector");
        assert_eq!(report.embedded, 1, "{format:?}");
    }
}

#[tokio::test]
async fn the_guard_comes_back_after_its_triggers_are_dropped() {
    const DROP: &str = "DROP TRIGGER board_embed_guard_ai; DROP TRIGGER board_embed_guard_au;";
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        insert(&conn, "b", "work.comment", 2, TEXT);
        insert(&conn, "c", "work.question", 3, TEXT);
        let fence = ready(&store, "w").await;
        conn.execute_batch(DROP).expect("drop");
        raw_vector(&conn, "b", 2).expect("control: unguarded");
        let published = publish_one(
            &store,
            &fence,
            MODEL,
            vec![embedded("a", "work.card", 1, CARD, 0)],
        )
        .await;
        assert_eq!(published, 1, "{format:?}");
        assert_eq!(
            guard_triggers(&conn),
            2,
            "{format:?}: the publish remade it"
        );
        let refused = raw_vector(&conn, "c", 3).expect_err("guarded again");
        assert_refused(&refused, &format!("{format:?}"));

        conn.execute_batch(DROP).expect("drop again");
        let reopened = open(&path).await;
        assert_eq!(guard_triggers(&conn), 2, "{format:?}: the open remade it");
        drop(reopened);
        let refused = raw_vector(&conn, "c", 3).expect_err("guarded after an open");
        assert_refused(&refused, &format!("{format:?}"));
    }
}

/// A vector table of the shape before facets: rebuilt by the open, which
/// drops its triggers with it.
const PRE_FACET_TABLE: &str = "DROP TABLE node_embeddings;
CREATE TABLE node_embeddings (
    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    node_id TEXT NOT NULL,
    embedding BLOB NOT NULL CHECK (typeof(embedding) = 'blob' AND length(embedding) = 4 * 3),
    snapshot_start INTEGER NOT NULL,
    snapshot_end INTEGER,
    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, snapshot_start)
);";

#[tokio::test]
async fn the_guard_comes_back_after_a_table_rebuild() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        ready(&store, "w").await;
        drop(store);
        conn.execute_batch(PRE_FACET_TABLE).expect("an older table");
        assert_eq!(guard_triggers(&conn), 0, "control: {format:?}");
        // The schema open alone, which rebuilds the table to its facet key.
        let reopened = SqliteStorage::open_local_as(&path, StoreRole::Work)
            .await
            .expect("open");
        reopened
            .configure_embedding_dim(NonZeroU32::new(DIM as u32).expect("dim"))
            .expect("width");
        Storage::ensure_schema(&reopened).await.expect("schema");
        let facets: i64 = conn
            .query_row(
                "SELECT count(*) FROM pragma_table_info('node_embeddings') WHERE name = 'facet'",
                [],
                |row| row.get(0),
            )
            .expect("facet");
        assert_eq!(facets, 1, "control: {format:?}: rebuilt");
        assert_eq!(guard_triggers(&conn), 2, "{format:?}");
        let refused = raw_vector(&conn, "a", 1).expect_err("guarded after the rebuild");
        assert_refused(&refused, &format!("{format:?}"));
    }
}

#[tokio::test]
async fn a_reopened_window_of_a_board_vector_is_refused() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        let fence = ready(&store, "w").await;
        publish_one(
            &store,
            &fence,
            MODEL,
            vec![embedded("a", "work.card", 1, CARD, 0)],
        )
        .await;
        conn.execute(
            "UPDATE node_embeddings SET snapshot_end = ?1 WHERE node_id = ?2",
            rusqlite::params![at(2).value(), id("a")],
        )
        .expect("a close is not guarded");
        assert!(open_vectors(&conn).is_empty(), "control: {format:?}");
        // The shape of the ingest checkpoint's undo.
        let refused = conn
            .execute(
                "UPDATE node_embeddings SET snapshot_end = NULL
                 WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                   AND snapshot_end = ?3",
                rusqlite::params!["hylla.work", "main", at(2).value()],
            )
            .expect_err("a reopen");
        assert_refused(&refused, &format!("{format:?}"));
        assert_eq!(
            vectors(&conn),
            [("a".into(), 1, 2)],
            "{format:?}: still closed"
        );
    }
}

/// A publish of the queued card `key` under a fresh claim at `now_ms`.
async fn publish_under_a_new_claim(store: &SqliteStorage, key: &str, write: i64, now_ms: i64) {
    let fence = claim(store, "w", now_ms).await;
    let published = done(
        store
            .board_embed_publish(
                &scope(),
                &fence,
                &fixed(now_ms),
                MODEL,
                vec![embedded(key, "work.card", write, CARD, 0)],
            )
            .await
            .expect("publish"),
    )
    .embedded;
    assert_eq!(published, 1, "{key}: the worker's publish still works");
    assert!(
        store
            .board_embed_release(&scope(), &fence)
            .await
            .expect("release"),
        "{key}"
    );
}

/// A scope the worker manages stays guarded once its state row exists,
/// whether its lease is released, has run out, or no worker runs at all.
#[tokio::test]
async fn a_claimed_scope_stays_guarded_after_release_expiry_and_reopen() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        for (key, write) in [("a", 1), ("b", 2), ("c", 3), ("d", 4)] {
            insert(&conn, key, "work.card", write, CARD);
        }
        let fence = ready(&store, "w").await;
        let published = publish_one(
            &store,
            &fence,
            MODEL,
            vec![embedded("a", "work.card", 1, CARD, 0)],
        )
        .await;
        assert_eq!(published, 1, "control: {format:?}");

        // (a) The lease is given up.
        assert!(
            store
                .board_embed_release(&scope(), &fence)
                .await
                .expect("release"),
            "control: {format:?}"
        );
        let state = store.board_embed_state(&scope(), NOW).await.expect("state");
        assert!(!state.lease_live, "control: {format:?}: released");
        let refused = plain(&store, vec![embedded("b", "work.card", 2, CARD, 1)])
            .await
            .expect_err("a plain write after a release");
        assert_refused(&refused, &format!("{format:?} released"));
        publish_under_a_new_claim(&store, "b", 2, NOW).await;

        // (b) A lease runs out by the clock, with no release.
        let later = NOW + 10 * LEASE;
        let lapsed = claim(&store, "w", later).await;
        let after = later + LEASE + 1;
        assert!(lapsed.lease_until_ms < after, "control: {format:?}");
        let state = store
            .board_embed_state(&scope(), after)
            .await
            .expect("state");
        assert!(!state.lease_live, "control: {format:?}: run out");
        let refused = plain(&store, vec![embedded("c", "work.card", 3, CARD, 2)])
            .await
            .expect_err("a plain write after the lease ran out");
        assert_refused(&refused, &format!("{format:?} run out"));
        publish_under_a_new_claim(&store, "c", 3, after).await;

        // (c) The file opened again, with no worker at all.
        drop(store);
        let reopened = open(&path).await;
        let refused = plain(&reopened, vec![embedded("d", "work.card", 4, CARD, 0)])
            .await
            .expect_err("a plain write with no worker");
        assert_refused(&refused, &format!("{format:?} reopened"));
        let refused = raw_vector(&conn, "d", 4).expect_err("a raw write with no worker");
        assert_refused(&refused, &format!("{format:?} reopened, raw"));
        publish_under_a_new_claim(&reopened, "d", 4, after + 10 * LEASE).await;
        assert_eq!(
            open_vectors(&conn),
            [
                ("a".into(), 1),
                ("b".into(), 2),
                ("c".into(), 3),
                ("d".into(), 4)
            ],
            "{format:?}: only the worker's vectors"
        );
    }
}

/// The plan of each trigger's condition, its row read by rowid in place of
/// `NEW` and `OLD`. No statistics are stored, as on a person's file.
fn condition_plan(conn: &Connection, trigger: &str) -> Vec<String> {
    let sql: String = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'trigger' AND name = ?1",
            [trigger],
            |row| row.get(0),
        )
        .expect("trigger");
    let start = sql.find(" WHEN ").expect("a condition") + " WHEN ".len();
    let end = sql.find(" BEGIN").expect("a body");
    let condition = sql[start..end].replace("NEW.", "e.").replace("OLD.", "e.");
    let mut stmt = conn
        .prepare(&format!(
            "EXPLAIN QUERY PLAN SELECT 1 FROM node_embeddings e WHERE e.rowid = 1 AND ({condition})"
        ))
        .expect("plan");
    stmt.query_map([], |row| row.get(3))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("plan rows")
}

#[tokio::test]
async fn the_guard_lookups_use_an_index() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        ready(&store, "w").await;
        for trigger in ["board_embed_guard_ai", "board_embed_guard_au"] {
            let plan = condition_plan(&conn, trigger);
            println!("GUARD-PLAN {format:?} {trigger} {plan:?}");
            for table in ["p", "s", "n"] {
                assert!(
                    plan.iter()
                        .any(|line| line.starts_with(&format!("SEARCH {table} "))),
                    "{format:?} {trigger}: {table} is sought: {plan:?}"
                );
            }
            assert!(
                !plan.iter().any(|line| line.starts_with("SCAN")),
                "{format:?} {trigger}: no scan: {plan:?}"
            );
        }
    }
}
