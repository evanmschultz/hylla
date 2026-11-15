//! An audit.db a newer build wrote is refused before anything writes it: its
//! bytes stay the same and no journal file appears. A current file in the
//! rollback journal is still switched to write-ahead.

use std::path::Path;

use camino::Utf8PathBuf;
use hylla_audit::{AuditDb, AuditError, SCHEMA_VERSION};

/// A real audit.db, closed, put back in the rollback journal and stamped
/// `version`.
async fn rollback_audit_file(path: &Utf8PathBuf, version: i64) {
    drop(
        AuditDb::open(path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("make the file"),
    );
    let conn = rusqlite::Connection::open(path.as_std_path()).expect("raw");
    let mode: String = conn
        .query_row("PRAGMA journal_mode = DELETE", (), |row| row.get(0))
        .expect("rollback journal");
    assert_eq!(mode, "delete");
    conn.execute_batch(&format!("PRAGMA user_version = {version}"))
        .expect("stamp");
}

fn journal_mode(path: &Utf8PathBuf) -> String {
    rusqlite::Connection::open(path.as_std_path())
        .expect("raw")
        .query_row("PRAGMA journal_mode", (), |row| row.get(0))
        .expect("journal mode")
}

/// The names in `dir`, sorted.
fn listing(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("read dir")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

/// Catches an open that writes a newer build's file (the journal mode) before
/// it refuses it.
#[tokio::test]
async fn a_newer_audit_file_is_refused_with_its_bytes_and_folder_unchanged() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8");
    let newer = SCHEMA_VERSION + 1;
    rollback_audit_file(&path, newer).await;
    let bytes = std::fs::read(&path).expect("bytes before");
    let names = listing(dir.path());
    assert_eq!(names, vec!["audit.db".to_owned()], "no side file before");

    let refused = AuditDb::open(&path, hylla_test_support::shipped_lock_policy()).await;

    assert!(
        matches!(
            refused,
            Err(AuditError::UnsupportedSchemaVersion { found, supported })
                if found == newer && supported == SCHEMA_VERSION
        ),
        "{:?}",
        refused.err()
    );
    assert!(
        std::fs::read(&path).expect("bytes after") == bytes,
        "the refused file's bytes changed"
    );
    assert_eq!(listing(dir.path()), names, "no -wal, -shm or -journal file");
}

/// Catches a fix that refuses newer files by no longer switching any file to
/// write-ahead.
#[tokio::test]
async fn a_current_audit_file_in_the_rollback_journal_is_switched_to_write_ahead() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8");
    rollback_audit_file(&path, SCHEMA_VERSION).await;
    assert_eq!(journal_mode(&path), "delete");

    drop(
        AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("a current file opens"),
    );

    assert_eq!(journal_mode(&path), "wal");
}
