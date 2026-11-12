//! Board files in either stored shape, for suites that run over both.
//!
//! A board suite takes its file from [`prepare_board_file`] and opens it the
//! ordinary way. Run once per entry of [`BOARD_FORMATS`] to cover both shapes,
//! or once at [`DEFAULT_BOARD_FORMAT`]; the cutover changes only that default.
//!
//! [`create_compact_at`] is the only maker of a Compact file before the
//! converter: no ordinary open writes the Compact stamp.

use std::path::Path;

pub use hylla_storage::BoardFormat;
use hylla_storage::WORK_FORMAT_COMPACT;

/// The shape a board suite runs at unless it asks for both. Legacy until the
/// cutover, which flips it to [`BoardFormat::Compact`].
pub const DEFAULT_BOARD_FORMAT: BoardFormat = BoardFormat::Legacy;

/// Every shape a board suite can run over.
pub const BOARD_FORMATS: [BoardFormat; 2] = [BoardFormat::Legacy, BoardFormat::Compact];

/// A board-file fixture could not be made.
#[derive(Debug, thiserror::Error)]
pub enum BoardFileError {
    /// The file already exists, so the Compact stamp would land on a file
    /// whose space settings are already fixed.
    #[error("{0} already exists; a Compact board file is made only fresh")]
    Exists(String),
    /// SQLite refused the file or a setting.
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}

/// Makes an empty Compact board file at `path`: incremental auto-vacuum, set
/// before the first table exists as SQLite requires, then the Compact stamp.
/// The board's ordinary open creates every table on it.
///
/// # Errors
/// [`BoardFileError::Exists`] for a path already present; SQLite failure.
pub fn create_compact_at(path: &Path) -> Result<(), BoardFileError> {
    if path.exists() {
        return Err(BoardFileError::Exists(path.display().to_string()));
    }
    let conn = rusqlite::Connection::open(path)?;
    conn.execute_batch(&format!(
        "PRAGMA auto_vacuum = INCREMENTAL; PRAGMA user_version = {WORK_FORMAT_COMPACT};"
    ))?;
    Ok(())
}

/// Readies `path` for a board open in `format`. A Legacy file is made by the
/// open itself, so nothing is written for it; a Compact one is made here.
///
/// # Errors
/// As [`create_compact_at`].
pub fn prepare_board_file(path: &Path, format: BoardFormat) -> Result<(), BoardFileError> {
    match format {
        BoardFormat::Legacy => Ok(()),
        BoardFormat::Compact => create_compact_at(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_compact_file_carries_incremental_vacuum_and_the_compact_stamp() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("work.db");
        create_compact_at(&path).expect("create");
        let conn = rusqlite::Connection::open(&path).expect("reopen");
        let vacuum: i64 = conn
            .query_row("PRAGMA auto_vacuum", [], |row| row.get(0))
            .expect("auto_vacuum");
        let stamp: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("user_version");
        let tables: i64 = conn
            .query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get(0))
            .expect("tables");
        // 2 is INCREMENTAL.
        assert_eq!((vacuum, stamp, tables), (2, WORK_FORMAT_COMPACT, 0));
        assert!(matches!(
            create_compact_at(&path),
            Err(BoardFileError::Exists(_))
        ));
    }

    #[test]
    fn a_legacy_board_file_is_left_to_the_open() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("work.db");
        prepare_board_file(&path, BoardFormat::Legacy).expect("legacy");
        assert!(!path.exists());
        prepare_board_file(&path, BoardFormat::Compact).expect("compact");
        assert!(path.exists());
    }
}
