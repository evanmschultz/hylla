//! The board embedding worker's fence against time and against itself: a
//! write judges the lease by the clock read after it holds the write lock,
//! and every claim mints a new epoch, so an older task of the same owner
//! can never write again. Real files on a temp folder, in both formats.

use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use crate::board_embed_support::*;
use hylla_storage_sqlite::{
    BoardEmbedFence, BoardEmbedFenceLost, BoardEmbedRefused, BoardEmbedResult, SqliteError,
};
use hylla_test_support::board_format::BOARD_FORMATS;

/// Holds the write lock on a second connection, starts the call, sets the
/// clock to `at_lock` while the call waits, then lets the call through.
async fn through_a_held_lock<T: Send + 'static>(
    path: &Path,
    clock: &AtomicI64,
    at_lock: i64,
    start: impl FnOnce() -> tokio::task::JoinHandle<BoardEmbedResult<T>>,
) -> BoardEmbedResult<T> {
    let holder = raw(path);
    holder
        .execute_batch("BEGIN IMMEDIATE")
        .expect("hold the lock");
    let call = start();
    // Only gives the call the time to reach the lock; nothing is judged by it.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!call.is_finished(), "control: the call waits for the lock");
    clock.store(at_lock, Ordering::SeqCst);
    holder.execute_batch("ROLLBACK").expect("release the lock");
    call.await.expect("call task")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lease_that_ends_while_a_write_waits_for_the_lock_is_refused() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        store
            .configure_write_contention(contention())
            .await
            .expect("contention");
        insert(&raw(&path), "a", "work.card", 1, CARD);
        let fence = ready(&store, "w").await;
        let (ms, clock) = moving(NOW);

        let provider = |store: &hylla_storage_sqlite::SqliteStorage| {
            let (store, fence, clock) = (store.clone(), fence.clone(), clock.clone());
            move || {
                tokio::spawn(async move {
                    store
                        .board_embed_provider_failed(&scope(), &fence, &clock, MODEL, "down", 10)
                        .await
                        .expect("provider")
                })
            }
        };
        let before = dump(&raw(&path));
        let refused = through_a_held_lock(&path, &ms, fence.lease_until_ms, provider(&store)).await;
        assert_eq!(
            refused,
            Err(BoardEmbedRefused::FenceLost(
                BoardEmbedFenceLost::LeaseExpired
            )),
            "{format:?}: provider"
        );
        assert_eq!(dump(&raw(&path)), before, "{format:?}: provider wrote");

        ms.store(NOW, Ordering::SeqCst);
        let publish = {
            let (store, fence, clock) = (store.clone(), fence.clone(), clock.clone());
            move || {
                tokio::spawn(async move {
                    store
                        .board_embed_publish(
                            &scope(),
                            &fence,
                            &clock,
                            MODEL,
                            vec![embedded("a", "work.card", 1, CARD, 0)],
                        )
                        .await
                        .expect("publish")
                })
            }
        };
        let refused = through_a_held_lock(&path, &ms, fence.lease_until_ms, publish).await;
        assert_eq!(
            refused,
            Err(BoardEmbedRefused::FenceLost(
                BoardEmbedFenceLost::LeaseExpired
            )),
            "{format:?}: publish"
        );
        assert_eq!(dump(&raw(&path)), before, "{format:?}: publish wrote");

        // Control: a wait that ends inside the lease writes, at the time
        // read after the wait.
        ms.store(NOW, Ordering::SeqCst);
        let wrote =
            through_a_held_lock(&path, &ms, fence.lease_until_ms - 1, provider(&store)).await;
        assert_eq!(wrote, Ok(()), "control: {format:?}");
        let state = store.board_embed_state(&scope(), NOW).await.expect("state");
        assert_eq!(
            state.provider_next_probe_ms,
            Some(fence.lease_until_ms - 1 + 10),
            "{format:?}: the next try counts from the time after the wait"
        );
    }
}

#[tokio::test]
async fn admission_reads_the_current_fence_without_extending_it() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, _) = board(&dir, format).await;
        let fence = ready(&store, "worker").await;
        let end = fence.lease_until_ms;
        let stale = BoardEmbedFence {
            epoch: fence.epoch - 1,
            ..fence.clone()
        };
        let other = BoardEmbedFence {
            owner: "other".into(),
            ..fence.clone()
        };
        let optimistic = BoardEmbedFence {
            lease_until_ms: i64::MAX,
            ..fence.clone()
        };
        for (candidate, generation, now, minimum, expected) in [
            (&fence, MODEL, end - 6, 5, true),
            (&fence, MODEL, end - 5, 5, true),
            (&optimistic, MODEL, end - 4, 5, false),
            (&other, MODEL, end - 5, 5, false),
            (&stale, MODEL, end - 5, 5, false),
            (&fence, "other-model", end - 5, 5, false),
            (&optimistic, MODEL, end, 0, false),
        ] {
            let admitted = store
                .board_embed_admits(&scope(), candidate, &fixed(now), generation, minimum)
                .await
                .expect("admission read");
            assert_eq!(
                admitted, expected,
                "{format:?}: {candidate:?}, {generation}, {now}, {minimum}"
            );
        }
        assert!(
            store
                .board_embed_claim(&scope(), "next", &fixed(end), LEASE)
                .await
                .expect("claim")
                .is_some()
        );
    }
}

/// The same owner claims again after its lease ended: the task that held the
/// old epoch is refused at every write, with nothing written.
#[tokio::test]
async fn an_old_fence_of_the_same_owner_is_refused_after_it_claims_again() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        {
            let conn = raw(&path);
            insert(&conn, "a", "work.card", 1, CARD);
            insert(&conn, "b", "work.comment", 2, TEXT);
        }
        let old = ready(&store, "a").await;
        let again = claim(&store, "a", old.lease_until_ms).await;
        assert_eq!(again.epoch, old.epoch + 1, "{format:?}: a new epoch");
        let now_ms = old.lease_until_ms;
        let before = dump(&raw(&path));
        let renewed = store
            .board_embed_renew(&scope(), &old, &fixed(now_ms), LEASE)
            .await
            .expect("renew");
        assert_eq!(renewed, None, "{format:?}: renew");
        for (name, refusal) in every_write(&store, &old, now_ms).await {
            assert_eq!(
                refusal,
                Some(BoardEmbedRefused::FenceLost(BoardEmbedFenceLost::OldEpoch)),
                "{format:?}: {name}"
            );
        }
        assert_eq!(dump(&raw(&path)), before, "{format:?}: nothing written");
    }
}

/// After a release the same owner claims again: the old fence cannot release
/// the new lease, nor publish.
#[tokio::test]
async fn an_old_fence_cannot_release_or_publish_after_a_release_and_a_new_claim() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        insert(&raw(&path), "a", "work.card", 1, CARD);
        let old = ready(&store, "a").await;
        assert!(
            store
                .board_embed_release(&scope(), &old)
                .await
                .expect("release"),
            "control: {format:?}"
        );
        let again = claim(&store, "a", NOW).await;
        assert_eq!(again.epoch, old.epoch + 1, "{format:?}");
        let before = dump(&raw(&path));
        assert!(
            !store
                .board_embed_release(&scope(), &old)
                .await
                .expect("release"),
            "{format:?}: the old fence releases nothing"
        );
        let published = store
            .board_embed_publish(
                &scope(),
                &old,
                &fixed(NOW),
                MODEL,
                vec![embedded("a", "work.card", 1, CARD, 0)],
            )
            .await
            .expect("publish");
        assert_eq!(
            published,
            Err(BoardEmbedRefused::FenceLost(BoardEmbedFenceLost::OldEpoch)),
            "{format:?}"
        );
        assert_eq!(dump(&raw(&path)), before, "{format:?}: nothing written");
        let state = store.board_embed_state(&scope(), NOW).await.expect("state");
        assert_eq!(
            (state.owner.as_deref(), state.epoch, state.lease_live),
            (Some("a"), again.epoch, true),
            "{format:?}: the new lease holds"
        );
    }
}

#[tokio::test]
async fn a_retained_writer_cannot_release_a_matching_lease_after_a_newer_stamp() {
    use hylla_storage::WORK_FORMAT_COMPACT;

    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let control = claim(&store, "owner", NOW).await;
        assert!(
            store
                .board_embed_release(&scope(), &control)
                .await
                .expect("release on supported format")
        );
        let fence = claim(&store, "owner", NOW).await;
        let conn = raw(&path);
        let original: i64 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .expect("original stamp");
        let newer = WORK_FORMAT_COMPACT + 1;
        conn.pragma_update(None, "user_version", newer)
            .expect("set newer stamp");
        let release = store.board_embed_release(&scope(), &fence).await;
        assert!(
            matches!(release, Err(SqliteError::SchemaTooNew { found, supported })
                if found == newer && supported == WORK_FORMAT_COMPACT),
            "{format:?}: {release:?}"
        );

        // Restore only the stamp so public reads can inspect the lease.
        conn.pragma_update(None, "user_version", original)
            .expect("restore supported stamp");
        for (now, live) in [
            (fence.lease_until_ms - 1, true),
            (fence.lease_until_ms, false),
        ] {
            let state = store.board_embed_state(&scope(), now).await.expect("state");
            assert_eq!(
                (state.owner.as_deref(), state.epoch, state.lease_live),
                (Some("owner"), fence.epoch, live),
                "{format:?}: lease at {now}"
            );
        }
    }
}

/// The stored epoch is a non-negative integer that never wraps: a claim past
/// its range, a fence past it, and a negative stored value are storage
/// errors that write nothing.
#[tokio::test]
async fn an_epoch_out_of_range_is_a_storage_error_and_never_wraps() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let first = claim(&store, "a", NOW).await;
        raw(&path)
            .execute("UPDATE board_embed_state SET epoch = ?1", [i64::MAX])
            .expect("the last epoch");
        let state = store
            .board_embed_state(&scope(), NOW)
            .await
            .expect("control: the last epoch reads");
        assert_eq!(state.epoch, i64::MAX.unsigned_abs(), "{format:?}");
        let before = dump(&raw(&path));
        let past = store
            .board_embed_claim(&scope(), "b", &fixed(first.lease_until_ms), LEASE)
            .await;
        assert!(
            matches!(past, Err(SqliteError::CorruptRow(_))),
            "{format:?}: {past:?}"
        );
        let too_big = BoardEmbedFence {
            epoch: u64::MAX,
            ..first.clone()
        };
        let release = store.board_embed_release(&scope(), &too_big).await;
        assert!(
            matches!(release, Err(SqliteError::CorruptRow(_))),
            "{format:?}: {release:?}"
        );
        assert_eq!(dump(&raw(&path)), before, "{format:?}: nothing written");

        raw(&path)
            .execute_batch(
                "PRAGMA ignore_check_constraints = ON;
                 UPDATE board_embed_state SET epoch = -1;",
            )
            .expect("a negative epoch");
        let read = store.board_embed_state(&scope(), NOW).await;
        assert!(
            matches!(read, Err(SqliteError::CorruptRow(_))),
            "{format:?}: {read:?}"
        );
        let claimed = store
            .board_embed_claim(&scope(), "b", &fixed(first.lease_until_ms), LEASE)
            .await;
        assert!(
            matches!(claimed, Err(SqliteError::CorruptRow(_))),
            "{format:?}: {claimed:?}"
        );
    }
}
