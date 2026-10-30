//! The lock policy a test opens a database file under: the SHIPPED
//! `storage.write.*` definition, resolved exactly as a host resolves it, so a
//! test's handle waits on a rival the way every real host's handle does and no
//! test carries its own copy of the numbers.

use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, resolve_storage_write_contention};
use hylla_sqlite::LockPolicy;

/// The shipped `storage.write.*` definition as the shared [`LockPolicy`].
///
/// # Panics
/// If the shipped definition does not resolve, which every host would also
/// refuse at launch.
#[must_use]
pub fn shipped_lock_policy() -> LockPolicy {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("the shipped definition"));
    let declared = resolve_storage_write_contention(&cascade).expect("the shipped declaration");
    LockPolicy::from_millis(
        declared.busy_timeout_ms.value,
        declared.max_attempts.value,
        declared.base_backoff_ms.value,
        declared.max_backoff_ms.value,
    )
    .expect("the resolver refuses every value the policy would")
}

/// A rival process's write lock on one database file, held until dropped.
///
/// A real writer on its own connection, so every Hylla handle on the file
/// meets it as it meets another process: a write waits within its declared
/// policy and then fails; reads go on.
pub struct HeldWriteLock {
    conn: rusqlite::Connection,
}

impl HeldWriteLock {
    /// Takes the write lock on `path`.
    ///
    /// # Panics
    /// If the file cannot be opened or the lock is not free within a second.
    #[must_use]
    pub fn take(path: &std::path::Path) -> Self {
        let conn = rusqlite::Connection::open(path)
            .unwrap_or_else(|e| panic!("open {}: {e}", path.display()));
        conn.busy_timeout(std::time::Duration::from_secs(1))
            .expect("busy timeout");
        conn.execute_batch("BEGIN IMMEDIATE")
            .unwrap_or_else(|e| panic!("take the write lock on {}: {e}", path.display()));
        Self { conn }
    }

    /// Lets the lock go.
    pub fn release(self) {
        drop(self);
    }
}

/// A rival process's long read on one database file, held until dropped: the
/// shape of a board server walking the whole board while others write.
pub struct HeldRead {
    conn: rusqlite::Connection,
}

impl HeldRead {
    /// Opens a read transaction on `path` and reads, so its snapshot is held.
    ///
    /// # Panics
    /// If the file cannot be opened or read within a second.
    #[must_use]
    pub fn take(path: &std::path::Path) -> Self {
        let conn = rusqlite::Connection::open(path)
            .unwrap_or_else(|e| panic!("open {}: {e}", path.display()));
        conn.busy_timeout(std::time::Duration::from_secs(1))
            .expect("busy timeout");
        conn.execute_batch("BEGIN DEFERRED")
            .unwrap_or_else(|e| panic!("begin a read on {}: {e}", path.display()));
        let _tables: i64 = conn
            .query_row("SELECT count(*) FROM sqlite_master", (), |row| row.get(0))
            .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        Self { conn }
    }

    /// Ends the read.
    pub fn release(self) {
        drop(self);
    }
}

impl Drop for HeldRead {
    fn drop(&mut self) {
        // A read-only transaction; ending it cannot fail in a way a test
        // could act on.
        let _ = self.conn.execute_batch("COMMIT");
    }
}

impl Drop for HeldWriteLock {
    fn drop(&mut self) {
        // Nothing was written under the lock, so ending it cannot fail in a
        // way a test could act on.
        let _ = self.conn.execute_batch("ROLLBACK");
    }
}
