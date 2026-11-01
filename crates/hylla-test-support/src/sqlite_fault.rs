//! Faults a test needs from `SQLite` itself, so a crate proving how it answers one
//! does not need the driver as a dependency of its own.

use std::path::Path;

/// The driver's failure for a database another connection is holding.
#[must_use]
pub fn busy_driver_error() -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY), None)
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
