//! A claim against another owner's live lease takes no write lock: a rival's
//! held lock neither delays it nor fails it. Real files in both board formats,
//! a rival writer on its own connection, a handle that may not wait.

mod board_embed_support;

use std::num::NonZeroU32;
use std::time::Duration;

use board_embed_support::*;
use hylla_storage_sqlite::{RetrySnapshot, WriteContention};
use hylla_test_support::board_format::BOARD_FORMATS;
use hylla_test_support::lock::HeldWriteLock;

/// A policy that neither waits nor retries: a lock the claim meets fails it
/// at once.
fn no_wait() -> WriteContention {
    WriteContention::new(
        Duration::ZERO,
        NonZeroU32::MIN,
        Duration::ZERO,
        Duration::ZERO,
    )
    .expect("no-wait policy")
}

#[tokio::test]
async fn a_claim_against_a_live_lease_takes_no_write_lock() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        store
            .configure_write_contention(no_wait())
            .await
            .expect("declare contention");
        let a = claim(&store, "a", NOW).await;
        let before = dump(&raw(&path));

        let lock = HeldWriteLock::take(&path);
        let live = store
            .board_embed_claim(&scope(), "b", &fixed(NOW + LEASE - 1), LEASE)
            .await;
        let retries = store.lock_retry_snapshot();
        // Control: a claim the ended lease lets through must write, so the
        // held lock refuses it.
        let ended = store
            .board_embed_claim(&scope(), "b", &fixed(NOW + LEASE), LEASE)
            .await;
        lock.release();

        assert_eq!(
            live.expect("a live lease is refused without the lock"),
            None,
            "{format:?}: a's lease is live"
        );
        assert_eq!(
            retries,
            RetrySnapshot::default(),
            "{format:?}: no lock wait"
        );
        assert!(ended.is_err(), "{format:?}: control: {ended:?}");
        assert_eq!(dump(&raw(&path)), before, "{format:?}: nothing written");

        let b = claim(&store, "b", NOW + LEASE).await;
        assert_eq!(
            b.epoch,
            a.epoch + 1,
            "{format:?}: the claim inside the lock"
        );
    }
}
