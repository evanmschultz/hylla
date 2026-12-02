//! A `work.db` a newer build wrote is refused before anything writes it: its
//! bytes stay the same and no journal file appears. A current file in the
//! rollback journal is still switched to write-ahead. Real files, both board
//! formats.

use std::path::Path;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_storage::{StorageError, WORK_FORMAT_COMPACT};
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat, prepare_board_file};
use hylla_work::{WorkError, WorkGraph};

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
    cascade
}

/// A real board file in `format`, closed and put back in the rollback
/// journal; restamped `version` when set.
async fn rollback_board_file(path: &Utf8PathBuf, format: BoardFormat, version: Option<i64>) {
    prepare_board_file(path.as_std_path(), format).expect("board file");
    drop(
        WorkGraph::open_at(path, &cascade())
            .await
            .expect("make the file"),
    );
    let conn = rusqlite::Connection::open(path.as_std_path()).expect("raw");
    let mode: String = conn
        .query_row("PRAGMA journal_mode = DELETE", (), |row| row.get(0))
        .expect("rollback journal");
    assert_eq!(mode, "delete", "{format:?}");
    if let Some(version) = version {
        conn.execute_batch(&format!("PRAGMA user_version = {version}"))
            .expect("stamp");
    }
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

/// Catches a board open that writes a newer build's file (the journal mode)
/// before it refuses it.
#[tokio::test]
async fn a_newer_board_file_is_refused_with_its_bytes_and_folder_unchanged() {
    let newer = WORK_FORMAT_COMPACT + 1;
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        rollback_board_file(&path, format, Some(newer)).await;
        let bytes = std::fs::read(&path).expect("bytes before");
        let names = listing(dir.path());
        assert_eq!(
            names,
            vec!["work.db".to_owned()],
            "{format:?}: no side file before"
        );

        let refused = WorkGraph::open_at(&path, &cascade()).await;

        assert!(
            matches!(
                refused,
                Err(WorkError::Storage(StorageError::SchemaTooNew { found, supported }))
                    if found == newer && supported == WORK_FORMAT_COMPACT
            ),
            "{format:?}: {:?}",
            refused.err()
        );
        assert!(
            std::fs::read(&path).expect("bytes after") == bytes,
            "{format:?}: the refused file's bytes changed"
        );
        assert_eq!(
            listing(dir.path()),
            names,
            "{format:?}: no -wal, -shm or -journal file"
        );
    }
}

/// Catches a fix that refuses newer files by no longer switching any board
/// file to write-ahead.
#[tokio::test]
async fn a_current_board_file_in_the_rollback_journal_is_switched_to_write_ahead() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        rollback_board_file(&path, format, None).await;
        assert_eq!(journal_mode(&path), "delete", "{format:?}");

        drop(
            WorkGraph::open_at(&path, &cascade())
                .await
                .unwrap_or_else(|error| panic!("{format:?}: a current file opens: {error:?}")),
        );

        assert_eq!(journal_mode(&path), "wal", "{format:?}");
    }
}
