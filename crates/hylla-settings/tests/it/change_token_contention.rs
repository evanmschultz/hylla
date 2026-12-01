use std::num::NonZeroU32;
use std::time::Duration;

use camino::Utf8PathBuf;
use hylla_settings::{OpenLockBudget, SettingsDb};
use rusqlite::{Connection, TransactionBehavior};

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

/// A rival holding `settings.db`'s strongest lock mid-write never holds up a
/// token sample: in the WAL every open sets, the sample answers at once, and
/// the rival's commit invalidates the token like any other. The budget a
/// refused sample spends is proven on a rollback-journal file in the crate's
/// own `change_token_under_a_held_exclusive_lock_exhausts_the_shared_budget`.
#[tokio::test]
async fn change_token_answers_at_once_under_a_held_exclusive_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("UTF-8 path");
    let db = open_without_driver_wait(&path).await;
    let before = db.change_token().await.expect("unlocked token control");

    let mut holder = Connection::open(path.as_std_path()).expect("lock holder");
    holder.busy_timeout(Duration::ZERO).expect("no holder wait");
    let mode: String = holder
        .pragma_query_value(None, "journal_mode", |row| row.get(0))
        .expect("effective journal mode");
    assert_eq!(mode, "wal", "every open leaves settings.db in WAL");
    holder
        .execute_batch("CREATE TABLE change_token_control (value INTEGER NOT NULL)")
        .expect("create the rival's table");
    let between = db
        .change_token()
        .await
        .expect("token after the rival's DDL");
    assert_ne!(between, before, "the rival's first commit is seen");

    let transaction = holder
        .transaction_with_behavior(TransactionBehavior::Exclusive)
        .expect("hold BEGIN EXCLUSIVE across the token sample");
    transaction
        .execute("INSERT INTO change_token_control VALUES (1)", [])
        .expect("the rival writes under its lock");

    // PRAGMA data_version is the subject: it must not be refused.
    let outcome = db.change_token().await;
    assert_eq!(
        outcome.expect("a sample under a held write answers"),
        between,
        "an uncommitted write changes nothing"
    );
    transaction.commit().expect("the rival commits");
    assert_ne!(
        db.change_token().await.expect("token after the commit"),
        between,
        "the rival's commit invalidates the token"
    );
}
