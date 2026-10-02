//! The corpus store's connection: the shared seam ([`hylla_sqlite::Conn`])
//! plus the two things only a corpus owes.
//!
//! 1. One operation at a time on one connection, a transaction that cannot
//!    span a yield, and cancellation that leaves no half operation: the
//!    shared seam's rules, proven in its own crate.
//! 2. Every connection registers the vector distance function, and a corpus
//!    the replaced engine wrote is migrated before its first operation.
//! 3. Between handles and processes SQLite's file lock is the authority. A
//!    store waits on it only as long as its declared [`WriteContention`]
//!    says, and a refusal carries SQLite's own result code, which
//!    [`crate::contention`] turns into the typed contention errors.

use std::path::Path;

use hylla_sqlite::Fault;
use rusqlite::Connection;

use crate::legacy_corpus::LegacyGate;
use crate::{BackendError, SqliteCode, SqliteError, WriteContention};

impl SqliteCode {
    /// The code SQLite attached to `error`, if any.
    ///
    /// A statement SQLite refuses to compile arrives as its own driver variant,
    /// which the driver's code accessors skip, so both are read here.
    pub(crate) fn of(error: &rusqlite::Error) -> Option<Self> {
        match error {
            rusqlite::Error::SqliteFailure(code, _)
            | rusqlite::Error::SqlInputError { error: code, .. } => {
                Self::from_extended(code.extended_code)
            }
            _ => None,
        }
    }
}

/// Every `?` on a stock-driver result seals the driver's error here.
impl From<rusqlite::Error> for SqliteError {
    fn from(source: rusqlite::Error) -> Self {
        Self::Backend(BackendError {
            code: SqliteCode::of(&source),
            source: Box::new(source),
        })
    }
}

/// The shared seam's own faults, as this store's errors.
impl From<Fault> for SqliteError {
    fn from(fault: Fault) -> Self {
        match fault {
            Fault::Driver(source) => Self::from(source),
            Fault::TransactionLeftOpen => Self::TransactionLeftOpen,
            Fault::OperationNeverRan => Self::OperationNeverRan,
        }
    }
}

/// One store's connection. Clones share the connection and its turn order.
#[derive(Clone)]
pub(crate) struct Conn {
    seam: hylla_sqlite::Conn,
    /// What stands before this connection's first operation.
    legacy: LegacyGate,
}

impl Conn {
    /// Opens a database that lives only as long as this handle and its clones.
    ///
    /// # Errors
    /// [`SqliteError::Backend`] if SQLite refuses the open.
    pub(crate) async fn open_in_memory() -> Result<Self, SqliteError> {
        Self::open(Connection::open_in_memory, LegacyGate::open()).await
    }

    /// Opens (creating if absent) a database file. Nothing in the file is
    /// read or locked until the first operation.
    ///
    /// # Errors
    /// [`SqliteError::Backend`] if SQLite refuses the open.
    pub(crate) async fn open_local(path: impl AsRef<Path>) -> Result<Self, SqliteError> {
        let path = path.as_ref().to_path_buf();
        let legacy = LegacyGate::before_first_operation(&path);
        Self::open(move || Connection::open(path), legacy).await
    }

    async fn open<F>(open: F, legacy: LegacyGate) -> Result<Self, SqliteError>
    where
        F: FnOnce() -> rusqlite::Result<Connection> + Send + 'static,
    {
        let seam = hylla_sqlite::Conn::open(move || {
            let conn = open()?;
            // A function belongs to the connection, not the file, so every
            // connection that may run a vector search registers it.
            crate::distance::register(&conn)?;
            Ok(conn)
        })
        .await?;
        Ok(Self { seam, legacy })
    }

    /// Runs `operation` on the connection once every earlier caller is done.
    ///
    /// A transaction must begin and end inside `operation`.
    ///
    /// # Errors
    /// Whatever `operation` returns; [`SqliteError::TransactionLeftOpen`] when
    /// it reports success with its transaction still open;
    /// [`SqliteError::OperationNeverRan`] when the runtime shut down first;
    /// [`SqliteError::LegacyCorpus`] when the file is a corpus of the replaced
    /// engine that could not be migrated, in which case `operation` never ran.
    ///
    /// # Panics
    /// Resumes a panic raised inside `operation`.
    pub(crate) async fn with_conn<T, F>(&self, operation: F) -> Result<T, SqliteError>
    where
        F: FnOnce(&mut Connection) -> Result<T, SqliteError> + Send + 'static,
        T: Send + 'static,
    {
        let legacy = self.legacy.clone();
        self.seam
            .with_conn(move |conn| {
                legacy.pass(conn)?;
                operation(conn)
            })
            .await
    }

    /// Sets the connection's lock wait from the DECLARED policy.
    ///
    /// # Errors
    /// [`SqliteError::Backend`] if SQLite refuses the wait.
    pub(crate) async fn declare_lock_wait(
        &self,
        policy: &WriteContention,
    ) -> Result<(), SqliteError> {
        let wait = policy.busy_timeout();
        // Not through the legacy gate: the gate reads the file, and a host
        // declares its wait precisely so that the first read of the file
        // waits as declared.
        self.seam
            .with_conn(move |conn| Ok(conn.busy_timeout(wait)?))
            .await
    }
}

/// Runs a write whose statement ends in `RETURNING` and counts the rows it
/// wrote.
///
/// A caller that branches on how many rows a write touched must count the rows
/// the statement itself returned. SQLite's change counter belongs to the
/// connection, not the statement: it still holds an earlier write's count
/// after a statement that is not an INSERT, UPDATE or DELETE.
///
/// # Errors
/// [`SqliteError::Backend`] if SQLite refuses the statement.
pub(crate) fn returned_rows<P: rusqlite::Params>(
    conn: &Connection,
    sql: &str,
    params: P,
) -> Result<u64, SqliteError> {
    let mut stmt = conn.prepare(sql)?;
    debug_assert!(
        stmt.column_count() > 0,
        "a counted write must end in RETURNING, or it counts nothing: {sql}"
    );
    let mut rows = stmt.query(params)?;
    let mut count = 0_u64;
    while rows.next()?.is_some() {
        count += 1;
    }
    Ok(count)
}

/// What this crate's tests arrange and inspect a store with: single raw
/// statements on the store's own connection, each waiting for the connection
/// like any operation. They run on the calling thread, so their parameters may
/// borrow from the test.
#[cfg(test)]
impl Conn {
    /// Runs one statement that returns no rows.
    pub(crate) async fn execute<P: rusqlite::Params>(
        &self,
        sql: &str,
        params: P,
    ) -> Result<(), SqliteError> {
        let conn = self.seam.raw().await;
        conn.execute(sql, params)?;
        Ok(())
    }

    /// Runs one write ending in `RETURNING` and counts the rows it wrote.
    pub(crate) async fn execute_returning<P: rusqlite::Params>(
        &self,
        sql: &str,
        params: P,
    ) -> Result<u64, SqliteError> {
        let conn = self.seam.raw().await;
        returned_rows(&conn, sql, params)
    }

    /// Runs every statement in `sql`.
    pub(crate) async fn execute_batch(&self, sql: &str) -> Result<(), SqliteError> {
        let conn = self.seam.raw().await;
        Ok(conn.execute_batch(sql)?)
    }

    /// Runs one statement and hands back every row it produced.
    pub(crate) async fn query<P: rusqlite::Params>(
        &self,
        sql: &str,
        params: P,
    ) -> Result<RawRows, SqliteError> {
        let conn = self.seam.raw().await;
        raw_rows(&conn, sql, params)
    }
}

/// Every row `sql` produces on `conn`, detached from the statement.
#[cfg(test)]
pub(crate) fn raw_rows<P: rusqlite::Params>(
    conn: &Connection,
    sql: &str,
    params: P,
) -> Result<RawRows, SqliteError> {
    let mut stmt = conn.prepare(sql)?;
    let columns = stmt.column_count();
    let mut rows = stmt.query(params)?;
    let mut fetched = std::collections::VecDeque::new();
    while let Some(row) = rows.next()? {
        let values = (0..columns)
            .map(|index| row.get::<_, rusqlite::types::Value>(index))
            .collect::<Result<Vec<_>, _>>()?;
        fetched.push_back(RawRow { values });
    }
    Ok(RawRows { columns, fetched })
}

/// The rows one test statement produced, oldest first.
#[cfg(test)]
pub(crate) struct RawRows {
    columns: usize,
    fetched: std::collections::VecDeque<RawRow>,
}

#[cfg(test)]
impl RawRows {
    /// The next row, or `None` once every row has been taken. Async so a test
    /// drains a statement the way it drains a stream.
    pub(crate) async fn next(&mut self) -> Result<Option<RawRow>, SqliteError> {
        Ok(self.fetched.pop_front())
    }

    /// How many columns the statement projects.
    pub(crate) fn column_count(&self) -> usize {
        self.columns
    }
}

/// One row of a test statement, detached from the statement that produced it.
#[cfg(test)]
#[derive(Debug)]
pub(crate) struct RawRow {
    values: Vec<rusqlite::types::Value>,
}

#[cfg(test)]
impl RawRow {
    /// Column `index` as `T`.
    ///
    /// # Errors
    /// [`SqliteError::Backend`] when the row has no such column or the stored
    /// value is not a `T`.
    pub(crate) fn get<T: rusqlite::types::FromSql>(&self, index: usize) -> Result<T, SqliteError> {
        let value = self
            .values
            .get(index)
            .ok_or(rusqlite::Error::InvalidColumnIndex(index))?;
        T::column_result(rusqlite::types::ValueRef::from(value)).map_err(|source| {
            SqliteError::from(rusqlite::Error::FromSqlConversionFailure(
                index,
                value.data_type(),
                Box::new(source),
            ))
        })
    }

    /// Column `index` exactly as stored.
    ///
    /// # Errors
    /// [`SqliteError::Backend`] when the row has no such column.
    pub(crate) fn get_value(&self, index: usize) -> Result<rusqlite::types::Value, SqliteError> {
        Ok(self
            .values
            .get(index)
            .ok_or(rusqlite::Error::InvalidColumnIndex(index))?
            .clone())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    use tempfile::TempDir;

    use super::*;
    use crate::contention::with_lock_retry;

    /// Long enough that only a broken test reaches it, so a hang fails loudly.
    const TEST_PATIENCE: Duration = Duration::from_secs(60);

    async fn store_with_table() -> Conn {
        let store = Conn::open_in_memory().await.unwrap();
        store.with_conn(create_table).await.unwrap();
        store
    }

    fn create_table(conn: &mut Connection) -> Result<(), SqliteError> {
        conn.execute_batch("CREATE TABLE t (k TEXT PRIMARY KEY)")?;
        Ok(())
    }

    fn insert(conn: &mut Connection, key: &'static str) -> Result<(), SqliteError> {
        conn.execute("INSERT INTO t (k) VALUES (?1)", [key])?;
        Ok(())
    }

    fn keys(conn: &mut Connection) -> Result<Vec<String>, SqliteError> {
        let mut statement = conn.prepare("SELECT k FROM t ORDER BY k")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    fn text(conn: &mut Connection, sql: &'static str) -> Result<String, SqliteError> {
        Ok(conn.query_row(sql, [], |row| row.get::<_, String>(0))?)
    }

    fn integer(conn: &mut Connection, sql: &'static str) -> Result<i64, SqliteError> {
        Ok(conn.query_row(sql, [], |row| row.get::<_, i64>(0))?)
    }

    fn code(err: &SqliteError) -> Option<SqliteCode> {
        match err {
            SqliteError::Backend(source)
            | SqliteError::WriteContention { source, .. }
            | SqliteError::WriteContentionUndeclared { source } => source.code(),
            _ => None,
        }
    }

    /// Every other test in this binary is evidence about stock SQLite only if
    /// the driver reaches stock SQLite, which linking a second engine into the
    /// same binary can silently undo.
    #[tokio::test]
    async fn the_seam_reaches_stock_sqlite_and_no_other_engine() {
        let store = Conn::open_in_memory().await.unwrap();
        let version = store
            .with_conn(|conn| text(conn, "SELECT sqlite_version()"))
            .await
            .unwrap();
        assert_eq!(version, "3.53.2");

        let err = store
            .with_conn(|conn| text(conn, "SELECT libsql_version()"))
            .await
            .unwrap_err();
        assert_eq!(
            code(&err),
            Some(SqliteCode {
                primary: 1,
                extended: 1
            }),
            "{err:?}"
        );
    }

    /// A function belongs to the connection, so a store that opened without
    /// registering it would fail its first vector search.
    #[tokio::test]
    async fn every_opened_connection_knows_the_distance_function() {
        let dir = TempDir::new().unwrap();
        let file = Conn::open_local(dir.path().join("store.db")).await.unwrap();
        let memory = Conn::open_in_memory().await.unwrap();

        for store in [&file, &memory] {
            let known = store
                .with_conn(|conn| {
                    integer(
                        conn,
                        "SELECT count(name) FROM pragma_function_list
                          WHERE name = 'hylla_vec_cos_distance'",
                    )
                })
                .await
                .unwrap();
            assert!(known >= 1, "{known}");
        }
    }

    #[tokio::test]
    async fn a_declared_wait_is_the_wait_the_connection_uses() {
        let store = Conn::open_in_memory().await.unwrap();
        let policy = WriteContention::from_millis(1234, 2, 0, 0).unwrap();
        store.declare_lock_wait(&policy).await.unwrap();
        let wait = store
            .with_conn(|conn| integer(conn, "PRAGMA busy_timeout"))
            .await
            .unwrap();
        assert_eq!(wait, 1234);
    }

    #[test]
    fn a_stock_failure_splits_into_its_family_and_kind_and_other_errors_have_no_code() {
        for (extended, primary) in [(5, 5), (261, 5), (517, 5), (262, 6), (1555, 19), (2067, 19)] {
            let err = rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(extended), None);
            assert_eq!(
                SqliteCode::of(&err),
                Some(SqliteCode { primary, extended }),
                "{extended}"
            );
        }
        let uncompilable = rusqlite::Error::SqlInputError {
            error: rusqlite::ffi::Error::new(1),
            msg: String::new(),
            sql: String::new(),
            offset: 0,
        };
        assert_eq!(
            SqliteCode::of(&uncompilable),
            Some(SqliteCode {
                primary: 1,
                extended: 1
            })
        );
        assert_eq!(SqliteCode::of(&rusqlite::Error::QueryReturnedNoRows), None);
    }

    /// The seam's fault for a success reported over an open transaction
    /// reaches a caller as this store's own variant.
    #[tokio::test]
    async fn success_reported_over_an_open_transaction_is_refused_and_rolled_back() {
        let store = store_with_table().await;
        let err = store
            .with_conn(|conn| {
                conn.execute_batch("BEGIN IMMEDIATE; INSERT INTO t (k) VALUES ('unfinished')")?;
                Ok(())
            })
            .await
            .unwrap_err();
        assert!(matches!(err, SqliteError::TransactionLeftOpen), "{err:?}");

        store.with_conn(|conn| insert(conn, "next")).await.unwrap();
        let stored = store.with_conn(keys).await.unwrap();
        assert_eq!(stored, vec!["next".to_string()]);
    }

    /// SQLite refuses every new statement, ROLLBACK included, while an
    /// interrupt is pending, and an interrupt stays pending for as long as a
    /// statement is unfinished. A read that is never finished therefore makes
    /// both the rollback on exit and the one on entry fail, and the seam's
    /// driver fault reaches a caller as this store's backend error, code kept.
    #[tokio::test]
    async fn an_operation_is_refused_while_a_stray_transaction_cannot_be_ended() {
        let store = store_with_table().await;
        let interrupted = Some(SqliteCode {
            primary: 9,
            extended: 9,
        });

        let stuck = store
            .with_conn(|conn| {
                conn.execute_batch("BEGIN IMMEDIATE; INSERT INTO t (k) VALUES ('stray')")?;
                let mut reading = conn.prepare("SELECT k FROM t")?;
                let mut rows = reading.query([])?;
                rows.next()?.expect("the table holds a row");
                std::mem::forget(rows);
                std::mem::forget(reading);
                conn.get_interrupt_handle().interrupt();
                Ok(())
            })
            .await
            .unwrap_err();
        assert!(matches!(stuck, SqliteError::Backend(_)), "{stuck:?}");
        assert_eq!(code(&stuck), interrupted);

        let ran = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&ran);
        let refused = store
            .with_conn(move |_| {
                flag.store(true, Ordering::SeqCst);
                Ok(())
            })
            .await
            .unwrap_err();
        assert!(matches!(refused, SqliteError::Backend(_)), "{refused:?}");
        assert_eq!(code(&refused), interrupted);
        assert!(!ran.load(Ordering::SeqCst));
    }

    /// A runtime's handle outlives the runtime, so a caller can still ask for
    /// an operation after the blocking pool is gone, and the seam's fault for
    /// it reaches that caller as this store's own variant.
    #[test]
    fn an_operation_asked_for_after_its_runtime_ended_reports_it_never_ran() {
        let ended = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .build()
            .unwrap();
        let store = ended.block_on(store_with_table());
        let handle = ended.handle().clone();
        ended.shutdown_background();

        let ran = Arc::new(AtomicBool::new(false));
        let (outcome_tx, outcome_rx) = mpsc::channel();
        {
            let store = store.clone();
            let flag = Arc::clone(&ran);
            // An ended runtime has no timer to bound the call with, so a
            // thread carries it and the wait for that thread is bounded.
            std::thread::spawn(move || {
                let outcome = handle.block_on(store.with_conn(move |conn| {
                    flag.store(true, Ordering::SeqCst);
                    insert(conn, "never")
                }));
                outcome_tx
                    .send(outcome)
                    .expect("the test awaits the outcome");
            });
        }
        let err = outcome_rx
            .recv_timeout(TEST_PATIENCE)
            .expect("the call returned")
            .unwrap_err();
        assert!(matches!(err, SqliteError::OperationNeverRan), "{err:?}");
        assert!(!ran.load(Ordering::SeqCst));

        let live = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let stored = live
            .block_on(async { tokio::time::timeout(TEST_PATIENCE, store.with_conn(keys)).await })
            .expect("the lost operation left the connection free")
            .unwrap();
        assert_eq!(stored, Vec::<String>::new());
    }

    /// A rival handle on the same file stands in for another process.
    #[tokio::test]
    async fn a_rival_holding_the_write_lock_yields_typed_contention_and_a_later_try_succeeds() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("shared.db");
        let store = Conn::open_local(&path).await.unwrap();
        store.with_conn(create_table).await.unwrap();

        let rival = Connection::open(&path).unwrap();
        rival
            .execute_batch("BEGIN IMMEDIATE; INSERT INTO t (k) VALUES ('rival')")
            .unwrap();
        let busy = Some(SqliteCode {
            primary: 5,
            extended: 5,
        });

        let raw = store
            .with_conn(|conn| insert(conn, "ours"))
            .await
            .unwrap_err();
        assert!(matches!(raw, SqliteError::Backend(_)), "{raw:?}");
        assert_eq!(code(&raw), busy);

        let undeclared = with_lock_retry(None, || store.with_conn(|conn| insert(conn, "ours")))
            .await
            .unwrap_err();
        assert!(
            matches!(undeclared, SqliteError::WriteContentionUndeclared { .. }),
            "{undeclared:?}"
        );
        assert_eq!(code(&undeclared), busy);

        let policy = WriteContention::from_millis(0, 3, 0, 0).unwrap();
        let tries = AtomicU32::new(0);
        let exhausted = with_lock_retry(Some(&policy), || {
            tries.fetch_add(1, Ordering::SeqCst);
            store.with_conn(|conn| insert(conn, "ours"))
        })
        .await
        .unwrap_err();
        assert!(
            matches!(exhausted, SqliteError::WriteContention { attempts: 3, .. }),
            "{exhausted:?}"
        );
        assert_eq!(tries.load(Ordering::SeqCst), 3);
        assert_eq!(code(&exhausted), busy);

        rival.execute_batch("COMMIT").unwrap();
        with_lock_retry(Some(&policy), || {
            store.with_conn(|conn| insert(conn, "ours"))
        })
        .await
        .unwrap();
        let stored = store.with_conn(keys).await.unwrap();
        assert_eq!(stored, vec!["ours".to_string(), "rival".to_string()]);
    }

    /// `SQLITE_LOCKED` needs no rival: a statement still reading a table
    /// refuses that table's removal on the same connection.
    #[tokio::test]
    async fn a_table_locked_by_an_open_read_reports_the_locked_family() {
        let store = store_with_table().await;
        store.with_conn(|conn| insert(conn, "row")).await.unwrap();

        let err = with_lock_retry(None, || {
            store.with_conn(|conn| {
                let mut reading = conn.prepare("SELECT k FROM t")?;
                let mut rows = reading.query([])?;
                rows.next()?.expect("the table holds a row");
                conn.execute_batch("DROP TABLE t")?;
                Ok(())
            })
        })
        .await
        .unwrap_err();
        assert!(
            matches!(err, SqliteError::WriteContentionUndeclared { .. }),
            "{err:?}"
        );
        assert_eq!(
            code(&err),
            Some(SqliteCode {
                primary: 6,
                extended: 6
            })
        );
    }
}
