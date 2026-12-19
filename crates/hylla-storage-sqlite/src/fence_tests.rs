//! A lease is judged after the actual lock wait in both board formats.
use crate::{BoardEmbedFenceLost, BoardEmbedRefused, BoardEmbedResult, SqliteStorage};
use hylla_test_support::board_format::BOARD_FORMATS;
use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};
#[path = "../tests/it/board_embed_support/mod.rs"]
mod board_embed_support;
use board_embed_support::*;

/// Holds the write lock on a second connection, starts the call, sets the
/// clock to `at_lock` while the call waits, then lets the call through.
async fn through_a_held_lock<T: Send + 'static>(
    store: &SqliteStorage,
    path: &Path,
    clock: &AtomicI64,
    at_lock: i64,
    start: impl FnOnce() -> tokio::task::JoinHandle<BoardEmbedResult<T>>,
) -> BoardEmbedResult<T> {
    let holder = raw(path);
    holder
        .execute_batch("BEGIN IMMEDIATE")
        .expect("hold the lock");
    let blocked = store.conn.pause_busy_writer().await;
    let call = start();
    let resume = tokio::time::timeout(crate::conn::TEST_PATIENCE, blocked)
        .await
        .expect("lease write stalled")
        .expect("the lease write met the lock");
    assert!(!call.is_finished(), "control: the call waits for the lock");
    clock.store(at_lock, Ordering::SeqCst);
    holder.execute_batch("ROLLBACK").expect("release the lock");
    resume.send(()).unwrap();
    let result = call.await.expect("call task");
    store.conn.restore_writer_wait().await;
    result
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

        let provider = |store: &SqliteStorage| {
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
        let refused =
            through_a_held_lock(&store, &path, &ms, fence.lease_until_ms, provider(&store)).await;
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
        let refused = through_a_held_lock(&store, &path, &ms, fence.lease_until_ms, publish).await;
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
        let wrote = through_a_held_lock(
            &store,
            &path,
            &ms,
            fence.lease_until_ms - 1,
            provider(&store),
        )
        .await;
        assert_eq!(wrote, Ok(()), "control: {format:?}");
        let state = store.board_embed_state(&scope(), NOW).await.expect("state");
        assert_eq!(
            state.provider_next_probe_ms,
            Some(fence.lease_until_ms - 1 + 10),
            "{format:?}: the next try counts from the time after the wait"
        );
    }
}
