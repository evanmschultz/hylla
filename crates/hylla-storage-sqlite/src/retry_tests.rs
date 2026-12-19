//! Create-missing under contention, without real backoff sleeps.
use crate::{SqliteError, SqliteStorage, WriteContention};
use hylla_model::{ChangeSet, Scope};
use std::num::NonZeroU32;
use std::time::Duration;
#[path = "../tests/it/initialize_support.rs"]
mod initialize_support;
use initialize_support::*;

#[tokio::test]
async fn contention_outliving_the_declared_budget_is_a_typed_exhaustion_never_raw_busy() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("initialize-exhausted.db");
    let storage = SqliteStorage::open_local(&path).await.expect("open_local");
    storage.ensure_schema().await.expect("ensure schema");
    storage
        .configure_write_contention(
            WriteContention::new(
                Duration::ZERO,
                NonZeroU32::new(3).expect("attempts"),
                Duration::from_millis(1),
                Duration::from_millis(4),
            )
            .expect("valid policy"),
        )
        .await
        .expect("configure contention");

    let clock = storage.conn.fake_backoff();
    let holder = hold_write_lock(&path);

    let id = concept_id("never-created");
    let cs = ChangeSet {
        scope: Scope::Corpus,
        evict_file_paths: Vec::new(),
        nodes: vec![concept("never-created", "grounded content")],
        edges: Vec::new(),
    };
    let err = storage
        .apply_cas(cs, create_missing(&id))
        .await
        .expect_err("the lock is never released inside the budget");
    assert!(
        matches!(err, SqliteError::WriteContention { attempts: 3, ref database, .. } if database == &path.display().to_string()),
        "typed exhaustion naming the declared attempt count, got {err:?}"
    );

    assert_eq!(clock.delays(), [1, 2].map(Duration::from_millis));
    assert_eq!(storage.lock_retry_snapshot().lock_retries, 2);
    release(&holder);
    assert_eq!(node_rows(&path, &id).await, 0, "nothing landed");
}

#[tokio::test]
async fn the_declared_backoff_doubles_before_the_rival_releases() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("initialize-backoff.db");
    let storage = SqliteStorage::open_local(&path).await.expect("open_local");
    storage.ensure_schema().await.expect("ensure schema");
    let base = Duration::from_millis(200);
    let ceiling = Duration::from_millis(400);
    storage
        .configure_write_contention(
            WriteContention::new(
                Duration::ZERO,
                NonZeroU32::new(3).expect("attempts"),
                base,
                ceiling,
            )
            .expect("valid policy"),
        )
        .await
        .expect("configure contention");

    let holder = hold_write_lock(&path);
    let clock = storage.conn.fake_backoff();
    clock.release_at(Duration::from_millis(600), holder);
    let id = concept_id("created-after-backoff");
    let cs = ChangeSet {
        scope: Scope::Corpus,
        evict_file_paths: Vec::new(),
        nodes: vec![concept("created-after-backoff", "grounded content")],
        edges: Vec::new(),
    };
    storage
        .apply_cas(cs, create_missing(&id))
        .await
        .expect("the backoff outlasts the rival's hold");
    assert_eq!(clock.delays(), [200, 400].map(Duration::from_millis));
    assert_eq!(storage.lock_retry_snapshot().lock_retries, 2);
    assert_eq!(node_rows(&path, &id).await, 1);
}
