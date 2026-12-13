//! An open of a board file that is already current takes no write lock: a
//! rival's held lock neither delays it nor fails it. Real files in both board
//! formats, a rival writer on its own connection, a handle that may not wait.

use std::num::NonZeroU32;
use std::path::Path;
use std::time::Duration;

use hylla_storage::{BoardFormat, Storage};
use hylla_storage_sqlite::{RetrySnapshot, SqliteError, SqliteStorage, StoreRole, WriteContention};
use hylla_test_support::board_format::{BOARD_FORMATS, prepare_board_file};
use hylla_test_support::lock::{HeldWriteLock, shipped_lock_policy};

/// A handle that neither waits nor retries: a lock it meets fails at once.
fn no_wait() -> WriteContention {
    WriteContention::new(
        Duration::ZERO,
        NonZeroU32::MIN,
        Duration::ZERO,
        Duration::ZERO,
    )
    .expect("no-wait policy")
}

async fn handle(path: &Path, policy: WriteContention) -> SqliteStorage {
    let store = SqliteStorage::open_local_as(path, StoreRole::Work)
        .await
        .expect("open store");
    store
        .configure_write_contention(policy)
        .await
        .expect("declare contention");
    store
}

/// The width of the vector index a board file holds when it has one.
const VECTOR_WIDTH: NonZeroU32 = NonZeroU32::new(4).expect("non-zero");

/// A board file every step of an open has already made current.
async fn current_board_file(path: &Path, format: BoardFormat) {
    current_board_file_with(path, format, None).await;
}

/// As [`current_board_file`], holding a vector index `vectors` wide when set.
async fn current_board_file_with(path: &Path, format: BoardFormat, vectors: Option<NonZeroU32>) {
    prepare_board_file(path, format).expect("board file");
    let store = handle(path, WriteContention::from(shipped_lock_policy())).await;
    if let Some(width) = vectors {
        store.configure_embedding_dim(width).expect("vector width");
    }
    store.use_write_ahead_log().await.expect("wal");
    Storage::ensure_schema(&store).await.expect("schema");
    store
        .ensure_work_receipt_schema()
        .await
        .expect("work schema");
    if format == BoardFormat::Compact {
        store.ensure_search_schema().await.expect("search schema");
    }
}

/// The steps a program's open of a board file runs, on `store`.
async fn ensure_board_steps(store: &SqliteStorage, format: BoardFormat) -> Result<(), SqliteError> {
    store.use_write_ahead_log().await?;
    store.ensure_schema().await?;
    store.ensure_work_receipt_schema().await?;
    if format == BoardFormat::Compact {
        store.ensure_search_schema().await?;
    }
    Ok(())
}

fn table_present(path: &Path, table: &str) -> bool {
    rusqlite::Connection::open(path)
        .expect("raw")
        .query_row(
            "SELECT count(*) = 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [table],
            |row| row.get(0),
        )
        .expect("sqlite_master")
}

#[tokio::test]
async fn a_current_board_file_is_opened_under_a_held_lock_without_a_lock_retry() {
    for format in BOARD_FORMATS {
        // Without a vector index; with one, opened by a handle that knows its
        // width and by one that does not.
        for (vectors, opener) in [
            (None, None),
            (Some(VECTOR_WIDTH), Some(VECTOR_WIDTH)),
            (Some(VECTOR_WIDTH), None),
        ] {
            let dir = tempfile::tempdir().expect("dir");
            let path = dir.path().join("work.db");
            current_board_file_with(&path, format, vectors).await;

            let lock = HeldWriteLock::take(&path);
            let store = handle(&path, no_wait()).await;
            if let Some(width) = opener {
                store.configure_embedding_dim(width).expect("vector width");
            }
            let result = ensure_board_steps(&store, format).await;
            let retries = store.lock_retry_snapshot();
            lock.release();
            let case = format!("{format:?}, file vectors {vectors:?}, opener {opener:?}");
            assert!(result.is_ok(), "{case}: {result:?}");
            assert_eq!(retries, RetrySnapshot::default(), "{case}");
        }
    }
}

#[tokio::test]
async fn a_current_board_file_is_opened_without_a_lock_retry_when_no_rival_holds_it() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("work.db");
        current_board_file(&path, format).await;

        let store = handle(&path, no_wait()).await;
        ensure_board_steps(&store, format)
            .await
            .unwrap_or_else(|error| panic!("{format:?}: {error:?}"));
        assert_eq!(
            store.lock_retry_snapshot(),
            RetrySnapshot::default(),
            "{format:?}"
        );
    }
}

/// A file that lacks the embedding jobs table takes the lock to make it, so
/// a held lock refuses the no-wait handle; once free, the open makes it.
#[tokio::test]
async fn a_board_file_lacking_the_jobs_table_takes_the_lock_and_gets_the_table() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    current_board_file(&path, BoardFormat::Legacy).await;
    rusqlite::Connection::open(&path)
        .expect("raw")
        .execute_batch("DROP TABLE work_embedding_jobs")
        .expect("drop the jobs table");
    assert!(!table_present(&path, "work_embedding_jobs"));

    let lock = HeldWriteLock::take(&path);
    let store = handle(&path, no_wait()).await;
    let refused = ensure_board_steps(&store, BoardFormat::Legacy).await;
    lock.release();
    assert!(
        matches!(refused, Err(SqliteError::WriteContention { .. })),
        "{refused:?}"
    );
    assert_eq!(store.lock_retry_snapshot().exhausted, 1);
    assert!(!table_present(&path, "work_embedding_jobs"));

    ensure_board_steps(&store, BoardFormat::Legacy)
        .await
        .expect("a free lock makes the table");
    assert!(table_present(&path, "work_embedding_jobs"));
}

fn user_version(path: &Path) -> i64 {
    rusqlite::Connection::open(path)
        .expect("raw")
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("user_version")
}

fn update_trigger(path: &Path) -> Option<String> {
    rusqlite::Connection::open(path)
        .expect("raw")
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'trigger' AND name = 'nodes_fts_au'",
            [],
            |row| row.get(0),
        )
        .ok()
}

/// A current Legacy file changed by `undo`, opened by a no-wait handle: under
/// a held lock the open is refused and changes nothing; once free it makes
/// the file current again.
async fn refused_then_repaired(undo: &str) -> (std::path::PathBuf, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    current_board_file(&path, BoardFormat::Legacy).await;
    rusqlite::Connection::open(&path)
        .expect("raw")
        .execute_batch(undo)
        .expect("undo a step");

    let lock = HeldWriteLock::take(&path);
    let store = handle(&path, no_wait()).await;
    let refused = ensure_board_steps(&store, BoardFormat::Legacy).await;
    lock.release();
    assert!(
        matches!(refused, Err(SqliteError::WriteContention { .. })),
        "{undo}: {refused:?}"
    );
    (path, dir)
}

/// A Legacy file below its schema version is refused as too old while a
/// rival holds the write lock: the refusal only reads, so it never meets the
/// lock, and the stamp is left as it was.
#[tokio::test]
async fn a_board_file_below_its_version_is_refused_without_the_lock() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    current_board_file(&path, BoardFormat::Legacy).await;
    rusqlite::Connection::open(&path)
        .expect("raw")
        .execute_batch("PRAGMA user_version = 1")
        .expect("lower the stamp");

    let lock = HeldWriteLock::take(&path);
    let store = handle(&path, no_wait()).await;
    let refused = ensure_board_steps(&store, BoardFormat::Legacy).await;
    lock.release();
    assert!(
        matches!(refused, Err(SqliteError::SchemaTooOld { found: 1, .. })),
        "{refused:?}"
    );
    assert_eq!(user_version(&path), 1);
}

/// A Legacy file missing its keyword update trigger takes the lock to make it.
#[tokio::test]
async fn a_board_file_lacking_the_search_trigger_takes_the_lock_and_gets_it() {
    let (path, _dir) = refused_then_repaired("DROP TRIGGER nodes_fts_au").await;
    assert_eq!(update_trigger(&path), None);

    let store = handle(&path, no_wait()).await;
    ensure_board_steps(&store, BoardFormat::Legacy)
        .await
        .expect("a free lock makes the trigger");
    assert!(update_trigger(&path).is_some());
}
