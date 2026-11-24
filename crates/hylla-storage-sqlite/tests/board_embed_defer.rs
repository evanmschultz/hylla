//! The tries the queue's page read gives, and a piece held back without a
//! try counted, in both board file formats. Real files on a temp folder.

mod board_embed_support;

use std::sync::atomic::Ordering;

use std::num::NonZeroU32;
use std::time::Duration;

use board_embed_support::*;
use hylla_storage_sqlite::{
    BOARD_EMBED_PARKED_MS, BoardEmbedClock, BoardEmbedFence, BoardEmbedRefused, BoardEmbedResult,
    BoardEmbedSetAside, BoardEmbedSetAsideCounts, SqliteStorage, WriteContention,
};
use hylla_test_support::board_format::BOARD_FORMATS;
use hylla_test_support::lock::HeldWriteLock;
use rusqlite::Connection;

fn keys(pieces: &[(&str, i64)]) -> Vec<(hylla_model::NodeId, hylla_model::Snapshot)> {
    pieces
        .iter()
        .map(|(key, write)| (node_id(key), at(*write)))
        .collect()
}

/// Sets aside: `held` for `retry_in_ms`, `parked`, and `gone`.
async fn set_aside(
    store: &SqliteStorage,
    fence: &BoardEmbedFence,
    model: &str,
    held: &[(&str, i64)],
    retry_in_ms: i64,
    parked: &[(&str, i64)],
    gone: &[(&str, i64)],
) -> BoardEmbedResult<BoardEmbedSetAsideCounts> {
    let aside = BoardEmbedSetAside {
        held: keys(held),
        retry_in_ms,
        parked: keys(parked),
        gone: keys(gone),
    };
    store
        .board_embed_set_aside(&scope(), fence, &fixed(NOW), model, &aside)
        .await
        .expect("set aside")
}

async fn unpark(
    store: &SqliteStorage,
    fence: &BoardEmbedFence,
) -> Result<BoardEmbedResult<u64>, hylla_storage_sqlite::SqliteError> {
    store
        .board_embed_unpark(&scope(), fence, &fixed(NOW), MODEL)
        .await
}

/// A policy that neither waits nor retries: a lock met fails at once.
fn no_wait() -> WriteContention {
    WriteContention::new(
        Duration::ZERO,
        NonZeroU32::MIN,
        Duration::ZERO,
        Duration::ZERO,
    )
    .expect("no-wait policy")
}

/// Defers the piece of `key` at `write` by `retry_in_ms` under `model`.
async fn defer(
    store: &SqliteStorage,
    fence: &BoardEmbedFence,
    clock: &BoardEmbedClock,
    model: &str,
    key: &str,
    write: i64,
    retry_in_ms: i64,
) -> BoardEmbedResult<bool> {
    store
        .board_embed_defer(
            &scope(),
            fence,
            clock,
            model,
            &node_id(key),
            at(write),
            retry_in_ms,
        )
        .await
        .expect("defer")
}

/// The page due at `now_ms`, as `(node id, tries)` in page order.
async fn page(store: &SqliteStorage, now_ms: i64) -> Vec<(String, u32)> {
    store
        .board_embed_queue_page(&scope(), now_ms, 10)
        .await
        .expect("page")
        .into_iter()
        .map(|piece| (piece.node_id.to_string(), piece.tries))
        .collect()
}

/// The queue row of `key` as `(state, tries, last error, next try)`.
fn row(conn: &Connection, key: &str) -> (String, i64, Option<String>, Option<i64>) {
    conn.query_row(
        "SELECT state, tries, last_error, next_try_ms FROM board_embed_queue WHERE node_id = ?1",
        [id(key)],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )
    .expect("queue row")
}

/// Fails the piece of `key`, a card at write 1, `n` times; due 10 ms on.
async fn fail(store: &SqliteStorage, fence: &BoardEmbedFence, key: &str, n: u32) {
    for i in 1..=n {
        let marked = done(
            store
                .board_embed_piece_failed(
                    &scope(),
                    fence,
                    &fixed(NOW),
                    MODEL,
                    &failure(key, "work.card", 1, CARD, &format!("error {i}"), 5),
                )
                .await
                .expect("piece"),
        );
        assert!(marked, "control: try {i} counted");
    }
}

#[tokio::test]
async fn the_page_read_gives_each_piece_its_tries() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        insert(&conn, "b", "work.card", 1, CARD);
        let fence = ready(&store, "w").await;
        fail(&store, &fence, "a", 2).await;
        assert_eq!(
            page(&store, NOW + 10).await,
            [(id("b"), 0), (id("a"), 2)],
            "{format:?}"
        );
    }
}

#[tokio::test]
async fn a_deferred_piece_is_back_at_its_time_with_no_try_counted() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        let fence = ready(&store, "w").await;
        assert_eq!(page(&store, NOW).await, [(id("a"), 0)], "control");
        let marked = defer(&store, &fence, &fixed(NOW), MODEL, "a", 1, 50).await;
        assert_eq!(marked, Ok(true), "{format:?}");
        assert_eq!(page(&store, NOW + 49).await, [], "{format:?}: held back");
        assert_eq!(
            page(&store, NOW + 50).await,
            [(id("a"), 0)],
            "{format:?}: back at its time"
        );
        assert_eq!(
            row(&conn, "a"),
            ("waiting".into(), 0, None, Some(NOW + 50)),
            "{format:?}"
        );
    }
}

#[tokio::test]
async fn a_defer_after_failures_keeps_the_tries_and_the_last_error() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        let fence = ready(&store, "w").await;
        fail(&store, &fence, "a", 2).await;
        let marked = defer(&store, &fence, &fixed(NOW), MODEL, "a", 1, 500).await;
        assert_eq!(marked, Ok(true), "{format:?}");
        assert_eq!(
            row(&conn, "a"),
            ("waiting".into(), 2, Some("error 2".into()), Some(NOW + 500)),
            "{format:?}"
        );
        assert_eq!(page(&store, NOW + 500).await, [(id("a"), 2)], "{format:?}");
    }
}

#[tokio::test]
async fn a_failed_or_too_long_row_is_not_deferred() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        insert(&conn, "b", "work.comment", 2, TEXT);
        let fence = ready(&store, "w").await;
        let set = |state, key| set_queue_state(&conn, state, key);
        assert_eq!(set("failed", "a") + set("too_long", "b"), 2, "control");
        let before = dump(&conn);
        for (key, write) in [("a", 1), ("b", 2)] {
            let marked = defer(&store, &fence, &fixed(NOW), MODEL, key, write, 50).await;
            assert_eq!(marked, Ok(false), "{format:?}: {key}");
        }
        assert_eq!(dump(&conn), before, "{format:?}: nothing written");
    }
}

#[tokio::test]
async fn a_key_with_no_queue_row_is_not_deferred_and_makes_no_row() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        insert(&conn, "b", "work.card", 2, CARD);
        let fence = ready(&store, "w").await;
        conn.execute(
            "DELETE FROM board_embed_queue WHERE node_id = ?1",
            [id("b")],
        )
        .expect("b's row gone");
        let before = dump(&conn);
        for (key, write) in [("b", 2), ("a", 9), ("nothing", 1)] {
            let marked = defer(&store, &fence, &fixed(NOW), MODEL, key, write, 50).await;
            assert_eq!(marked, Ok(false), "{format:?}: {key} at {write}");
        }
        assert_eq!(dump(&conn), before, "{format:?}: nothing written");
        assert_eq!(queue_rows(&conn), 1, "{format:?}: no row made");
    }
}

/// A late defer of the old model, under a lease that still holds, writes
/// nothing. The lost-fence cases run through `every_write`.
#[tokio::test]
async fn a_defer_of_another_model_is_refused_and_writes_nothing() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        let fence = ready(&store, "w").await;
        let before = dump(&conn);
        let refused = defer(&store, &fence, &fixed(NOW), "model-two", "a", 1, 50).await;
        assert_eq!(
            refused,
            Err(BoardEmbedRefused::WrongGeneration),
            "{format:?}"
        );
        assert_eq!(dump(&conn), before, "{format:?}: nothing written");
    }
}

#[tokio::test]
async fn a_defer_counts_from_the_clock_the_write_reads() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        let fence = ready(&store, "w").await;
        let (ms, clock) = moving(NOW);
        ms.store(NOW + 7, Ordering::SeqCst);
        assert_eq!(
            defer(&store, &fence, &clock, MODEL, "a", 1, 30).await,
            Ok(true)
        );
        assert_eq!(row(&conn, "a").3, Some(NOW + 37), "{format:?}");
        assert_eq!(
            defer(&store, &fence, &clock, MODEL, "a", 1, i64::MAX).await,
            Ok(true)
        );
        assert_eq!(row(&conn, "a").3, Some(i64::MAX), "{format:?}: saturates");
    }
}

#[tokio::test]
async fn a_set_aside_parks_defers_and_deletes_in_one_transaction() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        insert(&conn, "b", "work.comment", 2, TEXT);
        insert(&conn, "c", "work.card", 3, CARD);
        insert(&conn, "d", "work.card", 4, CARD);
        let fence = ready(&store, "w").await;
        let before = dump(&conn);

        let refused = set_aside(
            &store,
            &fence,
            "model-two",
            &[("a", 1)],
            50,
            &[("b", 2)],
            &[("c", 3)],
        )
        .await;
        assert_eq!(
            refused,
            Err(BoardEmbedRefused::WrongGeneration),
            "{format:?}"
        );
        assert_eq!(dump(&conn), before, "{format:?}: a refusal writes nothing");

        let counts = set_aside(
            &store,
            &fence,
            MODEL,
            &[("a", 1)],
            50,
            &[("b", 2)],
            &[("c", 3)],
        )
        .await;

        assert_eq!(
            counts,
            Ok(BoardEmbedSetAsideCounts {
                held: 1,
                parked: 1,
                gone: 1
            }),
            "{format:?}"
        );
        assert_eq!(
            row(&conn, "a"),
            ("waiting".into(), 0, None, Some(NOW + 50)),
            "{format:?}"
        );
        assert_eq!(
            row(&conn, "b"),
            ("waiting".into(), 0, None, Some(BOARD_EMBED_PARKED_MS)),
            "{format:?}"
        );
        assert_eq!(queue_rows(&conn), 3, "{format:?}: c's row is gone");
        assert_eq!(page(&store, NOW).await, [(id("d"), 0)], "{format:?}");
        assert_eq!(
            page(&store, NOW + 50).await,
            [(id("d"), 0), (id("a"), 0)],
            "{format:?}: the parked row is never due"
        );
    }
}

#[tokio::test]
async fn a_set_aside_leaves_rows_that_are_not_waiting() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        insert(&conn, "b", "work.comment", 2, TEXT);
        let fence = ready(&store, "w").await;
        let set = |state, key| set_queue_state(&conn, state, key);
        assert_eq!(set("failed", "a") + set("too_long", "b"), 2, "control");
        let before = dump(&conn);

        let counts = set_aside(&store, &fence, MODEL, &[], 50, &[("a", 1)], &[("b", 2)]).await;

        assert_eq!(
            counts,
            Ok(BoardEmbedSetAsideCounts::default()),
            "{format:?}"
        );
        assert_eq!(dump(&conn), before, "{format:?}: nothing written");
    }
}

#[tokio::test]
async fn unpark_makes_parked_rows_due_and_leaves_timed_rows() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        insert(&conn, "b", "work.comment", 2, TEXT);
        insert(&conn, "c", "work.comment", 3, TEXT);
        let fence = ready(&store, "w").await;
        done(
            set_aside(
                &store,
                &fence,
                MODEL,
                &[("a", 1)],
                50,
                &[("b", 2), ("c", 3)],
                &[],
            )
            .await,
        );
        assert_eq!(page(&store, NOW).await, [], "control: nothing due");

        let woken = unpark(&store, &fence).await.expect("unpark");

        assert_eq!(woken, Ok(2), "{format:?}");
        assert_eq!(row(&conn, "b").3, None, "{format:?}");
        assert_eq!(row(&conn, "c").3, None, "{format:?}");
        assert_eq!(row(&conn, "a").3, Some(NOW + 50), "{format:?}: still timed");
        assert_eq!(
            page(&store, NOW).await,
            [(id("b"), 0), (id("c"), 0)],
            "{format:?}"
        );
        let before = dump(&conn);
        assert_eq!(
            unpark(&store, &fence).await.expect("again"),
            Ok(0),
            "{format:?}"
        );
        assert_eq!(dump(&conn), before, "{format:?}: nothing left to wake");
    }
}

/// Asked on every turn, so with nothing parked it must not touch the write
/// lock: a rival's held lock neither delays it nor fails it.
#[tokio::test]
async fn an_unpark_with_nothing_parked_takes_no_write_lock() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        insert(&conn, "b", "work.comment", 2, TEXT);
        let fence = ready(&store, "w").await;
        done(set_aside(&store, &fence, MODEL, &[("a", 1)], 50, &[], &[]).await);
        store
            .configure_write_contention(no_wait())
            .await
            .expect("declare contention");

        let lock = HeldWriteLock::take(&path);
        let nothing = unpark(&store, &fence).await;
        lock.release();

        assert_eq!(nothing.expect("no lock needed"), Ok(0), "{format:?}");

        // Control: with a row parked, the wake-up writes, so the held lock
        // refuses it.
        done(set_aside(&store, &fence, MODEL, &[], 0, &[("b", 2)], &[]).await);
        let lock = HeldWriteLock::take(&path);
        let parked = unpark(&store, &fence).await;
        lock.release();
        assert!(parked.is_err(), "{format:?}: control: {parked:?}");
        assert_eq!(
            unpark(&store, &fence).await.expect("unpark"),
            Ok(1),
            "{format:?}"
        );
    }
}

#[tokio::test]
async fn an_unpark_of_another_model_is_refused_and_writes_nothing() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "b", "work.comment", 2, TEXT);
        let fence = ready(&store, "w").await;
        done(set_aside(&store, &fence, MODEL, &[], 0, &[("b", 2)], &[]).await);
        let before = dump(&conn);

        let refused = store
            .board_embed_unpark(&scope(), &fence, &fixed(NOW), "model-two")
            .await
            .expect("unpark");

        assert_eq!(
            refused,
            Err(BoardEmbedRefused::WrongGeneration),
            "{format:?}"
        );
        assert_eq!(dump(&conn), before, "{format:?}: nothing written");
    }
}
