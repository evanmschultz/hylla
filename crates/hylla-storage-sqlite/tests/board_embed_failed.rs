//! The way back for a failed piece, in both board file formats: the list,
//! a retry someone asks for, and the worker's retry after its wait. Real
//! files on a temp folder.

mod board_embed_support;

use std::num::NonZeroU32;
use std::time::Duration;

use board_embed_support::*;
use hylla_storage_sqlite::{
    BoardEmbedClock, BoardEmbedFailed, BoardEmbedFence, BoardEmbedFenceLost, BoardEmbedRefused,
    BoardEmbedResult, SqliteError, SqliteStorage, WriteContention,
};
use hylla_test_support::board_format::BOARD_FORMATS;
use hylla_test_support::lock::HeldWriteLock;
use rusqlite::Connection;

/// The worker's wait before a failed row is tried again, inside one lease.
const WAIT: i64 = 50;

/// One failed try of `key` at `now_ms`, failed at `max_tries` tries.
async fn fail_at(
    store: &SqliteStorage,
    fence: &BoardEmbedFence,
    now_ms: i64,
    (key, kind, write, content): (&str, &str, i64, &str),
    max_tries: u32,
) -> bool {
    done(
        store
            .board_embed_piece_failed(
                &scope(),
                fence,
                &fixed(now_ms),
                MODEL,
                &failure(key, kind, write, content, "the provider refused", max_tries),
            )
            .await
            .expect("piece"),
    )
}

const A: (&str, &str, i64, &str) = ("a", "work.card", 1, CARD);
const B: (&str, &str, i64, &str) = ("b", "work.comment", 2, TEXT);
const C: (&str, &str, i64, &str) = ("c", "work.comment", 3, TEXT);

fn insert_all(conn: &Connection, rows: &[(&str, &str, i64, &str)]) {
    for (key, kind, write, content) in rows {
        insert(conn, key, kind, *write, content);
    }
}

async fn listed(store: &SqliteStorage) -> Vec<BoardEmbedFailed> {
    store
        .board_embed_failed_page(&scope(), None, 100)
        .await
        .expect("failed page")
}

async fn retry_stale(
    store: &SqliteStorage,
    fence: &BoardEmbedFence,
    clock: &BoardEmbedClock,
    model: &str,
) -> Result<BoardEmbedResult<u64>, SqliteError> {
    store
        .board_embed_retry_stale(&scope(), fence, clock, model, WAIT)
        .await
}

/// `(next_try_ms, last_error)` of `key`'s row.
fn wait_and_error(conn: &Connection, key: &str) -> (Option<i64>, Option<String>) {
    conn.query_row(
        "SELECT next_try_ms, last_error FROM board_embed_queue WHERE node_id = ?1",
        [id(key)],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .expect("row")
}

fn failed(name: &str, write: i64, tries: i64) -> (String, i64, String, i64) {
    (name.to_owned(), write, "failed".to_owned(), tries)
}

#[tokio::test]
async fn a_failed_row_lists_its_reason_tries_and_failed_at() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert_all(&conn, &[A, B, C]);
        let fence = ready(&store, "w").await;
        assert!(fail_at(&store, &fence, NOW + 5, B, 1).await, "control");
        assert!(fail_at(&store, &fence, NOW, A, 1).await, "control");
        assert!(fail_at(&store, &fence, NOW, C, 5).await, "control: waits");

        let all = listed(&store).await;

        let row = |key: &str, write: i64, failed_at_ms: i64| BoardEmbedFailed {
            node_id: node_id(key),
            snapshot_start: at(write),
            tries: 1,
            last_error: Some("the provider refused".to_owned()),
            failed_at_ms,
        };
        assert_eq!(
            all,
            [row("a", 1, NOW), row("b", 2, NOW + 5)],
            "{format:?}: oldest first, the time it failed, no waiting row"
        );
        let first = store
            .board_embed_failed_page(&scope(), None, 1)
            .await
            .expect("first page");
        assert_eq!(first, [row("a", 1, NOW)], "{format:?}");
        let next = store
            .board_embed_failed_page(&scope(), first.last(), 1)
            .await
            .expect("next page");
        assert_eq!(next, [row("b", 2, NOW + 5)], "{format:?}");
        let end = store
            .board_embed_failed_page(&scope(), next.last(), 1)
            .await
            .expect("end");
        assert!(end.is_empty(), "{format:?}");
    }
}

#[tokio::test]
async fn retry_of_named_keys_wakes_only_those_failed_rows() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert_all(&conn, &[A, B, C]);
        let fence = ready(&store, "w").await;
        fail_at(&store, &fence, NOW, A, 1).await;
        fail_at(&store, &fence, NOW, B, 1).await;
        fail_at(&store, &fence, NOW, C, 5).await;
        fail_at(&store, &fence, NOW, C, 5).await;
        assert_eq!(
            queued(&conn),
            [
                failed("a", 1, 1),
                failed("b", 2, 1),
                ("c".into(), 3, "waiting".into(), 2)
            ],
            "control: {format:?}"
        );

        let put_back = store
            .board_embed_retry_failed_keys(
                &scope(),
                &[(node_id("a"), at(1)), (node_id("c"), at(3))],
            )
            .await
            .expect("retry");

        assert_eq!(put_back, 1, "{format:?}: only the failed row");
        assert_eq!(
            queued(&conn),
            [
                waiting("a", 1),
                failed("b", 2, 1),
                ("c".into(), 3, "waiting".into(), 2)
            ],
            "{format:?}"
        );
        assert_eq!(wait_and_error(&conn, "a"), (None, None), "{format:?}");
        assert_eq!(
            wait_and_error(&conn, "c").1.as_deref(),
            Some("the provider refused"),
            "{format:?}: a waiting row keeps its error"
        );
    }
}

#[tokio::test]
async fn a_retried_row_is_paged_and_published_under_a_held_fence() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert_all(&conn, &[A]);
        let fence = ready(&store, "w").await;
        fail_at(&store, &fence, NOW, A, 1).await;
        let page = store
            .board_embed_queue_page(&scope(), NOW, 10)
            .await
            .expect("page");
        assert!(
            page.is_empty(),
            "control: {format:?}: a failed row is not paged"
        );

        store
            .board_embed_retry_failed_keys(&scope(), &[(node_id("a"), at(1))])
            .await
            .expect("retry");
        let page = store
            .board_embed_queue_page(&scope(), NOW, 10)
            .await
            .expect("page");
        assert_eq!(
            page.iter()
                .map(|w| (w.node_id.clone(), w.tries))
                .collect::<Vec<_>>(),
            [(node_id("a"), 0)],
            "{format:?}"
        );
        let published = done(
            store
                .board_embed_publish(
                    &scope(),
                    &fence,
                    &fixed(NOW),
                    MODEL,
                    vec![embedded("a", "work.card", 1, CARD, 0)],
                )
                .await
                .expect("publish"),
        );
        assert_eq!(published.embedded, 1, "{format:?}");
        assert_eq!(queue_rows(&conn), 0, "{format:?}");
        assert_eq!(open_vectors(&conn), [("a".into(), 1)], "{format:?}");
    }
}

#[tokio::test]
async fn a_stale_failed_row_comes_back_with_one_try_left() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert_all(&conn, &[A, B]);
        let fence = ready(&store, "w").await;
        for _ in 0..3 {
            fail_at(&store, &fence, NOW, A, 3).await;
        }
        assert_eq!(
            queued(&conn),
            [failed("a", 1, 3), waiting("b", 2)],
            "control: {format:?}"
        );

        let later = fixed(NOW + WAIT);
        let woken = done(
            retry_stale(&store, &fence, &later, MODEL)
                .await
                .expect("stale"),
        );

        assert_eq!(woken, 1, "{format:?}");
        assert_eq!(
            queued(&conn),
            [("a".into(), 1, "waiting".into(), 2), waiting("b", 2)],
            "{format:?}: one try given back"
        );
        assert_eq!(wait_and_error(&conn, "a").0, None, "{format:?}: due now");
        let page = store
            .board_embed_queue_page(&scope(), NOW + WAIT, 10)
            .await
            .expect("page");
        assert_eq!(page.len(), 2, "{format:?}");

        assert!(fail_at(&store, &fence, NOW + WAIT, A, 3).await);
        assert_eq!(
            queued(&conn),
            [failed("a", 1, 3), waiting("b", 2)],
            "{format:?}: one more failure fails it again"
        );
        assert_eq!(
            listed(&store).await[0].failed_at_ms,
            NOW + WAIT,
            "{format:?}: and it waits again from then"
        );
    }
}

/// Texts that still fail must not wake together, or they would make up a
/// batch of failures, so each call wakes the oldest due row only.
#[tokio::test]
async fn several_stale_failed_rows_wake_one_at_a_time() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert_all(&conn, &[A, B, C]);
        let fence = ready(&store, "w").await;
        assert!(fail_at(&store, &fence, NOW + 2, A, 1).await, "control");
        assert!(fail_at(&store, &fence, NOW, B, 1).await, "control");
        assert!(fail_at(&store, &fence, NOW + 1, C, 1).await, "control");
        let later = fixed(NOW + 2 + WAIT);

        let first = done(
            retry_stale(&store, &fence, &later, MODEL)
                .await
                .expect("stale"),
        );

        assert_eq!(first, 1, "{format:?}");
        assert_eq!(
            queued(&conn),
            [failed("a", 1, 1), waiting("b", 2), failed("c", 3, 1)],
            "{format:?}: only the oldest failure wakes"
        );

        let second = done(
            retry_stale(&store, &fence, &later, MODEL)
                .await
                .expect("stale"),
        );

        assert_eq!(second, 1, "{format:?}");
        assert_eq!(
            queued(&conn),
            [failed("a", 1, 1), waiting("b", 2), waiting("c", 3)],
            "{format:?}: then the next oldest"
        );
    }
}

#[tokio::test]
async fn a_failed_row_before_the_wait_stays_failed() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert_all(&conn, &[A]);
        let fence = ready(&store, "w").await;
        fail_at(&store, &fence, NOW, A, 1).await;
        let before = dump(&conn);

        let early = fixed(NOW + WAIT - 1);
        let woken = done(
            retry_stale(&store, &fence, &early, MODEL)
                .await
                .expect("stale"),
        );

        assert_eq!(woken, 0, "{format:?}");
        assert_eq!(dump(&conn), before, "{format:?}: nothing written");
    }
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

/// Asked on every turn, so with nothing due it must not touch the write
/// lock: a rival's held lock neither delays it nor fails it.
#[tokio::test]
async fn the_stale_check_with_none_due_takes_no_lock() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert_all(&conn, &[A]);
        let fence = ready(&store, "w").await;
        fail_at(&store, &fence, NOW, A, 1).await;
        store
            .configure_write_contention(no_wait())
            .await
            .expect("declare contention");

        let lock = HeldWriteLock::take(&path);
        let nothing = retry_stale(&store, &fence, &fixed(NOW), MODEL).await;
        lock.release();

        assert_eq!(nothing.expect("no lock needed"), Ok(0), "{format:?}");

        // Control: with a row due, the retry writes, so the held lock
        // refuses it.
        let later = fixed(NOW + WAIT);
        let lock = HeldWriteLock::take(&path);
        let due = retry_stale(&store, &fence, &later, MODEL).await;
        lock.release();
        assert!(due.is_err(), "{format:?}: control: {due:?}");
        assert_eq!(
            retry_stale(&store, &fence, &later, MODEL)
                .await
                .expect("stale"),
            Ok(1),
            "{format:?}"
        );
    }
}

#[tokio::test]
async fn the_stale_retry_is_refused_under_another_generation_or_a_lost_fence() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert_all(&conn, &[A]);
        let fence = ready(&store, "w").await;
        fail_at(&store, &fence, NOW, A, 1).await;
        let before = dump(&conn);

        let other = retry_stale(&store, &fence, &fixed(NOW + WAIT), "model-two")
            .await
            .expect("stale");
        let ended = retry_stale(&store, &fence, &fixed(fence.lease_until_ms), MODEL)
            .await
            .expect("stale");

        assert_eq!(other, Err(BoardEmbedRefused::WrongGeneration), "{format:?}");
        assert_eq!(
            ended,
            Err(BoardEmbedRefused::FenceLost(
                BoardEmbedFenceLost::LeaseExpired
            )),
            "{format:?}"
        );
        assert_eq!(dump(&conn), before, "{format:?}: nothing written");
    }
}

/// A retry someone asks for takes no fence, so it can land between the
/// worker's page read and its failure write. Each order ends in a sound
/// row: a waiting row is not retried, a failed row is woken whole, and a
/// failure write on a woken row counts one try, as on any waiting row.
#[tokio::test]
async fn a_retry_by_hand_beside_a_running_turn_is_safe() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert_all(&conn, &[A, B]);
        let fence = ready(&store, "w").await;
        fail_at(&store, &fence, NOW, A, 1).await;
        for _ in 0..4 {
            fail_at(&store, &fence, NOW, B, 5).await;
        }
        let keys = [(node_id("a"), at(1)), (node_id("b"), at(2))];

        // The worker reads its page: only the waiting row.
        let page = store
            .board_embed_queue_page(&scope(), NOW + 1_000, 10)
            .await
            .expect("page");
        assert_eq!(
            page.iter().map(|w| w.node_id.clone()).collect::<Vec<_>>(),
            [node_id("b")],
            "control: {format:?}"
        );
        // The retry lands before the worker's failure write.
        let put_back = store
            .board_embed_retry_failed_keys(&scope(), &keys)
            .await
            .expect("retry");
        assert_eq!(put_back, 1, "{format:?}: the waiting row is not retried");
        assert!(fail_at(&store, &fence, NOW, B, 5).await, "{format:?}");
        assert_eq!(
            queued(&conn),
            [waiting("a", 1), failed("b", 2, 5)],
            "{format:?}: each row as its own last write left it"
        );

        // The other order: the failure write first, then the retry.
        let put_back = store
            .board_embed_retry_failed_keys(&scope(), &keys)
            .await
            .expect("retry");
        assert_eq!(put_back, 1, "{format:?}");
        assert_eq!(
            queued(&conn),
            [waiting("a", 1), waiting("b", 2)],
            "{format:?}"
        );
        // A stale failure write for a row that waits afresh still counts one
        // try on it, as any failed try does, and no more.
        assert!(fail_at(&store, &fence, NOW, B, 5).await, "{format:?}");
        assert_eq!(
            queued(&conn),
            [waiting("a", 1), ("b".into(), 2, "waiting".into(), 1)],
            "{format:?}"
        );
        let published = done(
            store
                .board_embed_publish(
                    &scope(),
                    &fence,
                    &fixed(NOW),
                    MODEL,
                    vec![embedded("a", "work.card", 1, CARD, 0)],
                )
                .await
                .expect("publish"),
        );
        assert_eq!(published.embedded, 1, "{format:?}: the woken row publishes");
    }
}
