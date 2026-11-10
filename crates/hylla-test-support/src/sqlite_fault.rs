//! Faults a test needs from `SQLite` itself, so a crate proving how it answers one
//! does not need the driver as a dependency of its own.

use std::path::Path;

/// The driver's failure for a database another connection is holding.
#[must_use]
pub fn busy_driver_error() -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY), None)
}

/// Empties a database file's write-ahead log, so a checkpoint a fixture's bulk write left
/// owed does not land on the next write and count against it.
///
/// # Panics
/// If the file does not open or another connection blocks the checkpoint.
pub fn truncate_wal(path: &Path) {
    let blocked: i64 = rusqlite::Connection::open(path)
        .expect("open the database file")
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))
        .expect("the checkpoint");
    assert_eq!(blocked, 0, "the checkpoint must complete");
}

/// Reports the committed WAL and checkpointed frame counts after a measured interval.
///
/// # Panics
/// If the owned fixture cannot be opened or its checkpoint state cannot be read.
pub fn checkpoint_status(path: &Path) -> (i64, i64, i64) {
    rusqlite::Connection::open(path)
        .expect("open owned fixture for checkpoint status")
        .query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .expect("fixture checkpoint status")
}

/// Runs one statement on a database file from a connection of its own, as damage
/// the store's own writes would never make. The rows it changed.
///
/// # Panics
/// If the file does not open or the statement fails: a test's fixture is wrong.
#[must_use]
pub fn damage_with(path: &Path, statement: &str) -> usize {
    rusqlite::Connection::open(path)
        .expect("open the database file")
        .execute(statement, [])
        .expect("the damaging statement")
}
