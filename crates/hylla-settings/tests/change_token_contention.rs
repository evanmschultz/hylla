use std::num::NonZeroU32;
use std::time::Duration;

use camino::Utf8PathBuf;
use hylla_settings::{OpenLockBudget, SettingsDb, SettingsError};
use rusqlite::{Connection, ErrorCode, TransactionBehavior};

async fn open_without_driver_wait(path: &Utf8PathBuf) -> SettingsDb {
    let budget = OpenLockBudget::new(
        NonZeroU32::new(8).expect("nonzero attempts"),
        Duration::ZERO,
        Duration::ZERO,
    )
    .with_busy_timeout(Duration::ZERO);
    SettingsDb::open_with_lock_budget(path, budget)
        .await
        .expect("open file-backed settings with no driver lock wait")
}

#[tokio::test]
async fn unlocked_change_token_is_stable_and_detects_an_external_commit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("UTF-8 path");
    let db = open_without_driver_wait(&path).await;
    let writer = Connection::open(path.as_std_path()).expect("external writer");
    writer.busy_timeout(Duration::ZERO).expect("no driver wait");
    writer
        .execute_batch("CREATE TABLE change_token_control (value INTEGER NOT NULL)")
        .expect("create external commit control");

    let before = db.change_token().await.expect("unlocked token");
    assert_eq!(
        db.change_token().await.expect("unchanged token"),
        before,
        "sampling without a write must not invalidate the token"
    );
    assert_eq!(
        db.clone().change_token().await.expect("clone token"),
        before,
        "clones sample the same connection"
    );

    writer
        .execute("INSERT INTO change_token_control VALUES (1)", [])
        .expect("commit through an independent connection");
    let after = db
        .change_token()
        .await
        .expect("token after external commit");
    assert_ne!(
        after, before,
        "an external commit must invalidate the token"
    );
    assert_eq!(
        db.change_token().await.expect("stable post-commit token"),
        after,
        "the external commit must not make later samples unstable"
    );
}

#[tokio::test]
async fn change_token_under_a_held_exclusive_lock_exhausts_the_shared_eight_attempt_budget() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("UTF-8 path");
    let db = open_without_driver_wait(&path).await;
    db.change_token().await.expect("unlocked token control");

    let mut holder = Connection::open(path.as_std_path()).expect("lock holder");
    holder.busy_timeout(Duration::ZERO).expect("no holder wait");
    let mode: String = holder
        .pragma_query_value(None, "journal_mode", |row| row.get(0))
        .expect("effective journal mode");
    assert_eq!(
        mode, "delete",
        "this reader-lock probe needs rollback journaling"
    );

    let control = Connection::open(path.as_std_path()).expect("independent reader control");
    control
        .busy_timeout(Duration::ZERO)
        .expect("no control wait");
    control
        .query_row("SELECT count(*) FROM sqlite_schema", [], |row| {
            row.get::<_, i64>(0)
        })
        .expect("control reader succeeds before the lock");

    // A reserved writer still admits reads, so it cannot establish this precondition.
    let transaction = holder
        .transaction_with_behavior(TransactionBehavior::Exclusive)
        .expect("hold BEGIN EXCLUSIVE until the token sample completes");
    let refusal = control
        .query_row("SELECT count(*) FROM sqlite_schema", [], |row| {
            row.get::<_, i64>(0)
        })
        .expect_err("the held exclusive lock must actually refuse another reader");
    assert!(
        matches!(
            &refusal,
            rusqlite::Error::SqliteFailure(code, _)
                if matches!(code.code, ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
        ),
        "the control must fail from lock contention, got {refusal:?}"
    );

    // PRAGMA data_version is the subject, not assumed to behave like the control SELECT.
    let outcome = db.change_token().await;
    transaction.rollback().expect("release exclusive lock");
    db.change_token()
        .await
        .expect("token works after lock release");

    match outcome {
        Err(SettingsError::LockRetryExhausted {
            attempts,
            primary_code,
        }) => {
            assert_eq!(attempts, 8, "the shared statement retry boundary");
            assert!(
                matches!(primary_code, 5 | 6),
                "SQLite lock family: {primary_code}"
            );
        }
        Err(other) => {
            panic!("change_token did not expose typed eight-attempt lock exhaustion; got {other:?}")
        }
        Ok(token) => panic!(
            "CLAIM REFUTED for this setup: PRAGMA data_version succeeded under a proven held \
             exclusive reader lock, so missing read retry is not demonstrated; token={token:?}"
        ),
    }
}
