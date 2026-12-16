//! The corpus store's connections: the shared seam ([`hylla_sqlite::Conn`])
//! plus what only a corpus owes.
//!
//! 1. One operation at a time on one connection, a transaction that cannot
//!    span a yield, and cancellation that leaves no half operation: the
//!    shared seam's rules, proven in its own crate.
//! 2. Every connection registers the vector distance function.
//! 3. Between handles and processes SQLite's file lock is the authority. A
//!    store waits on it only as long as its declared [`WriteContention`]
//!    says: every operation runs through [`crate::contention`]'s retry, which
//!    turns a lock that outlives the declaration into the typed contention
//!    errors naming the database.
//! 4. A file store that declared its contention reads on a second,
//!    query-only connection. A write waiting out a rival's lock holds the
//!    write connection for the whole declared wait, and under the rollback
//!    journal a reader may proceed while another connection holds the write
//!    lock, so a read must never queue behind that wait. The two connections
//!    meet each other only through the file lock, which is why an undeclared
//!    store, which may not wait on a lock at all, keeps every read on its one
//!    connection: there its own read and write could refuse each other.
//! 5. A read is one deferred transaction, so all its statements see one
//!    committed state even though the store's own writer runs beside it.

use std::path::Path;
use std::sync::{Arc, OnceLock};

use hylla_sqlite::Fault;
use hylla_sqlite::contention::{RetryCounters, RetrySnapshot};
use rusqlite::Connection;

use crate::contention::with_lock_retry;
use crate::{BackendError, SqliteCode, SqliteError, WriteContention};

/// What an in-memory store names itself in a contention error.
const IN_MEMORY: &str = ":memory:";

/// Bytes of the file SQLite may map; a file larger than this maps its first
/// part and reads the rest as before.
const MMAP_BYTES: i64 = 1 << 30;

/// Private page cache per connection, in KiB. It grows only as pages are read.
/// The writer takes more while an ingest applies, up to an eighth of the
/// machine's memory: [`crate::writer_cache`].
pub(crate) const CACHE_KIB: i64 = 64 * 1024;

/// Bytes a log file keeps once SQLite resets it. Without a limit the write-ahead
/// log stays as large as the largest write ever made.
const JOURNAL_SIZE_LIMIT_BYTES: i64 = 64 * 1024 * 1024;

/// Sets the log size limit. It is per connection and touches no page, so it
/// keeps the open from reading or locking the file.
fn limit_journal(conn: &Connection) -> rusqlite::Result<()> {
    conn.pragma_update_and_check(
        None,
        "journal_size_limit",
        JOURNAL_SIZE_LIMIT_BYTES,
        |row| row.get::<_, i64>(0),
    )?;
    Ok(())
}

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
            Fault::Admission(source) => Self::Backend(BackendError {
                code: None,
                source: Box::new(source),
            }),
            Fault::TransactionLeftOpen => Self::TransactionLeftOpen,
            Fault::OperationNeverRan => Self::OperationNeverRan,
        }
    }
}

/// One store's connections. Clones share the connections, their turn orders
/// and the declared contention policy.
#[derive(Clone)]
pub(crate) struct Conn {
    /// The only connection that writes.
    seam: hylla_sqlite::Conn,
    /// A query-only connection to the same file, which reads take once the
    /// store declared its contention. `None` for an in-memory store, whose
    /// database a second connection could not see.
    reader: Option<FileReader>,
    /// The file this store opened, or [`IN_MEMORY`], for contention errors.
    database: Arc<str>,
    /// The DECLARED policy, shared by every clone because the busy timeout it
    /// sets lives on the shared connections. Unset = no wait and no retry.
    contention: Arc<OnceLock<WriteContention>>,
    /// Set once the reader waits as declared; until then reads stay on the
    /// write connection.
    reads_apart: Arc<OnceLock<()>>,
    /// Whole-operation retry observations shared by this handle's clones.
    retry_counters: RetryCounters,
    /// VM steps the counted read statements ran, shared by this handle's clones.
    read_steps: ReadSteps,
    /// The apply's cache when one is set in place of this machine's, as a
    /// test sets it; `None` reads this machine's at the first apply.
    apply_cache_kib: Option<Option<i64>>,
}

#[derive(Clone)]
struct FileReader {
    seam: hylla_sqlite::Conn,
    heads: Arc<std::sync::Mutex<crate::reads::ScopedHeads>>,
}

/// The VM steps of the read statements that report them: what a read cost
/// SQLite, edges, indexes and full-text matches included, not only the rows it
/// returned. Clones share the count; it saturates.
#[derive(Clone, Default)]
pub(crate) struct ReadSteps(Arc<std::sync::atomic::AtomicU64>);

impl ReadSteps {
    /// Adds the steps `statement` has run since it was prepared or reset.
    pub(crate) fn add(&self, statement: &rusqlite::Statement<'_>) {
        let steps =
            u64::try_from(statement.get_status(rusqlite::StatementStatus::VmStep)).unwrap_or(0);
        let _ = self.0.try_update(
            std::sync::atomic::Ordering::Relaxed,
            std::sync::atomic::Ordering::Relaxed,
            |count| Some(count.saturating_add(steps)),
        );
    }

    pub(crate) fn count(&self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Conn {
    /// Opens a database that lives only as long as this handle and its clones.
    ///
    /// # Errors
    /// [`SqliteError::Backend`] if SQLite refuses the open.
    pub(crate) async fn open_in_memory() -> Result<Self, SqliteError> {
        let seam = open_seam(Connection::open_in_memory).await?;
        Ok(Self::over(IN_MEMORY.into(), seam, None))
    }

    /// Opens (creating if absent) a database file. Nothing in the file is
    /// read or locked until the first operation.
    ///
    /// # Errors
    /// [`SqliteError::MemoryNameIsNoFile`] for `:memory:`, whose write and
    /// read connections would each get their own empty database;
    /// [`SqliteError::Backend`] if SQLite refuses the open.
    pub(crate) async fn open_local(path: impl AsRef<Path>) -> Result<Self, SqliteError> {
        if path.as_ref() == Path::new(IN_MEMORY) {
            return Err(SqliteError::MemoryNameIsNoFile);
        }
        let path = path.as_ref().to_path_buf();
        let database = path.display().to_string().into();
        let write_path = path.clone();
        let seam = open_seam(move || {
            let conn = Connection::open(write_path)?;
            limit_journal(&conn)?;
            Ok(conn)
        })
        .await?;
        let reader = open_seam(move || {
            let conn = Connection::open(path)?;
            // Refused by SQLite itself, so no read routed here can write.
            conn.pragma_update(None, "query_only", true)?;
            limit_journal(&conn)?;
            Ok(conn)
        })
        .await?;
        Ok(Self::over(database, seam, Some(reader)))
    }

    pub(crate) async fn open_read_only(path: impl AsRef<Path>) -> Result<Self, SqliteError> {
        let path = path.as_ref().to_path_buf();
        let database = path.display().to_string().into();
        let seam = open_seam(move || {
            Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        })
        .await?;
        Ok(Self::over(database, seam, None))
    }

    fn over(
        database: Arc<str>,
        seam: hylla_sqlite::Conn,
        reader: Option<hylla_sqlite::Conn>,
    ) -> Self {
        Self {
            seam,
            reader: reader.map(|seam| FileReader {
                seam,
                heads: Arc::default(),
            }),
            database,
            contention: Arc::new(OnceLock::new()),
            reads_apart: Arc::new(OnceLock::new()),
            retry_counters: RetryCounters::default(),
            read_steps: ReadSteps::default(),
            apply_cache_kib: None,
        }
    }

    /// The writer's cache, in KiB, while an ingest applies its result;
    /// `None` keeps the size in force. The machine's memory is read at the
    /// first call, so a process that never applies never reads it.
    pub(crate) fn apply_cache_kib(&self) -> Option<i64> {
        self.apply_cache_kib
            .unwrap_or_else(crate::writer_cache::apply_cache_kib_here)
    }

    /// Sets the apply's cache, so a test sees the raise this machine may not
    /// make.
    #[cfg(test)]
    pub(crate) fn set_apply_cache_kib(&mut self, kib: Option<i64>) {
        self.apply_cache_kib = Some(kib);
    }

    /// The count every counted read statement adds its VM steps to.
    pub(crate) fn read_steps(&self) -> ReadSteps {
        self.read_steps.clone()
    }

    pub(crate) fn publication_seam(&self) -> &hylla_sqlite::Conn {
        &self.seam
    }

    /// Paired publication must retain settings exclusion in one blocking turn.
    /// Only acquisition may retry: replaying the body could hide a committed publication.
    /// The file's stamp is read again under the write lock, as
    /// [`begin_checked_write`](crate::schema::begin_checked_write) reads it, so
    /// a file a newer build stamped since the open takes no write.
    ///
    /// # Errors
    /// Contention errors as [`with_conn`](Self::with_conn);
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp in
    /// `role`, and [`SqliteError::NotBuiltForLean`] for a Lean file, with the
    /// transaction left for the pair's clean-up to roll back.
    pub(crate) fn begin_publication(
        &self,
        conn: &Connection,
        role: crate::StoreRole,
    ) -> Result<(), SqliteError> {
        crate::contention::begin_immediate(
            conn,
            self.contention.get().map(WriteContention::policy),
            &self.database,
            Some(&self.retry_counters),
        )?;
        crate::schema::refuse_lean(
            crate::schema::read_board_format(conn, role)?,
            "a board publication",
        )?;
        Ok(())
    }

    /// The connection reads take: the query-only one once a wait is
    /// declared, so its own reads and writes can meet on the file lock only
    /// when they may wait for each other; otherwise the write connection.
    fn read_seam(&self) -> &hylla_sqlite::Conn {
        self.active_reader()
            .map_or(&self.seam, |reader| &reader.seam)
    }

    fn active_reader(&self) -> Option<&FileReader> {
        self.reads_apart.get()?;
        self.reader.as_ref()
    }

    /// Once active, the query-only reader remains the read seam for this handle.
    pub(crate) fn scoped_heads(&self) -> Option<Arc<std::sync::Mutex<crate::reads::ScopedHeads>>> {
        self.active_reader().map(|reader| Arc::clone(&reader.heads))
    }

    /// A file-change token from the persistent reader. The writer cannot see
    /// its own commits through `data_version`, so an unsplit store has no token.
    pub(crate) async fn data_version(&self) -> Result<Option<i64>, SqliteError> {
        let Some(reader) = self.active_reader() else {
            return Ok(None);
        };
        Self::run_on(
            &reader.seam,
            self.contention.get(),
            &self.database,
            &self.retry_counters,
            |conn| {
                Ok(Some(conn.pragma_query_value(
                    None,
                    "data_version",
                    |row| row.get(0),
                )?))
            },
        )
        .await
    }

    /// Runs `operation` on the connection once every earlier caller is done,
    /// again on fresh state while a rival's lock refuses it, within the
    /// declared [`WriteContention`].
    ///
    /// `operation` MUST be safe to run again whole: one transaction, which a
    /// refusal rolls back, one read, or statements that converge when
    /// repeated. A transaction must begin and end inside it. Between attempts
    /// the connection is free for the handle's other callers.
    ///
    /// # Errors
    /// Whatever `operation` returns; [`SqliteError::WriteContention`] when a
    /// lock outlives the declared attempts, or
    /// [`SqliteError::WriteContentionUndeclared`] when the store declared none;
    /// [`SqliteError::TransactionLeftOpen`] when it reports success with its
    /// transaction still open; [`SqliteError::OperationNeverRan`] when the
    /// runtime shut down first.
    ///
    /// # Panics
    /// Resumes a panic raised inside `operation`.
    pub(crate) async fn with_conn<T, F>(&self, operation: F) -> Result<T, SqliteError>
    where
        F: Fn(&mut Connection) -> Result<T, SqliteError> + Send + Sync + 'static,
        T: Send + 'static,
    {
        Self::run_on(
            &self.seam,
            self.contention.get(),
            &self.database,
            &self.retry_counters,
            operation,
        )
        .await
    }

    /// [`with_conn`](Self::with_conn) for an operation that only reads: it
    /// never waits behind this store's writes, only behind its other reads,
    /// and under the declared [`WriteContention`] like any operation. The
    /// connection refuses a write.
    ///
    /// Every statement of `operation` sees ONE committed state. It runs inside
    /// a deferred transaction, so the shared lock its first statement takes is
    /// held until the last one ends, and under the rollback journal no write,
    /// this store's own included, can commit in between: the writer waits for
    /// the read, as declared, then lands. `operation` must not open a
    /// transaction of its own.
    ///
    /// # Errors
    /// As [`with_conn`](Self::with_conn).
    ///
    /// # Panics
    /// Resumes a panic raised inside `operation`.
    pub(crate) async fn with_read<T, F>(&self, operation: F) -> Result<T, SqliteError>
    where
        F: Fn(&mut Connection) -> Result<T, SqliteError> + Send + Sync + 'static,
        T: Send + 'static,
    {
        let policy = self.contention.get();
        let snapshot = move |conn: &mut Connection| {
            conn.execute_batch("BEGIN DEFERRED")?;
            // A failure leaves the transaction open; the seam rolls it back.
            let value = operation(conn)?;
            conn.execute_batch("COMMIT")?;
            Ok(value)
        };
        Self::run_on(
            self.read_seam(),
            policy,
            &self.database,
            &self.retry_counters,
            snapshot,
        )
        .await
    }

    async fn run_on<T, F>(
        seam: &hylla_sqlite::Conn,
        policy: Option<&WriteContention>,
        database: &str,
        counters: &RetryCounters,
        operation: F,
    ) -> Result<T, SqliteError>
    where
        F: Fn(&mut Connection) -> Result<T, SqliteError> + Send + Sync + 'static,
        T: Send + 'static,
    {
        let operation = Arc::new(operation);
        with_lock_retry(policy, database, Some(counters), || {
            let operation = Arc::clone(&operation);
            seam.with_conn(move |conn| operation(conn))
        })
        .await
    }

    pub(crate) fn observe_reads(
        &self,
        enabled: bool,
    ) -> Vec<(std::time::Instant, std::time::Instant)> {
        self.read_seam().observe_operations(enabled)
    }

    pub(crate) fn read_timing(&self) -> hylla_sqlite::OperationTimingSnapshot {
        self.read_seam().operation_timing()
    }

    pub(crate) fn write_timing(&self) -> hylla_sqlite::OperationTimingSnapshot {
        self.seam.operation_timing()
    }

    /// Cumulative observations at this handle's read and write retry boundaries.
    pub(crate) fn lock_retry_snapshot(&self) -> RetrySnapshot {
        self.retry_counters.snapshot()
    }

    /// The declared policy, or `None` when undeclared.
    pub(crate) fn contention(&self) -> Option<WriteContention> {
        self.contention.get().copied()
    }

    /// Puts the file in write-ahead-log mode, under the declared policy, then
    /// [`map_pages`](Self::map_pages).
    ///
    /// # Errors
    /// As [`switch_to_write_ahead_log`](Self::switch_to_write_ahead_log) and
    /// [`map_pages`](Self::map_pages).
    #[cfg(test)]
    pub(crate) async fn use_write_ahead_log(&self) -> Result<(), SqliteError> {
        self.switch_to_write_ahead_log().await?;
        self.map_pages().await
    }

    /// Puts the file in write-ahead-log mode, under the declared policy.
    ///
    /// The mode lives in the file, so every connection and process that opens
    /// it afterwards shares it. A reader then never blocks a writer, and a
    /// writer never blocks a reader: one long read cannot stall every other
    /// process sharing the file.
    ///
    /// # Errors
    /// [`SqliteError::WriteAheadLogRefused`] naming the mode SQLite kept, for
    /// a database that cannot take the mode (an in-memory one); contention
    /// errors as [`with_conn`](Self::with_conn).
    pub(crate) async fn switch_to_write_ahead_log(&self) -> Result<(), SqliteError> {
        // The switch changes the file, so it is an upgrade behind the one
        // door: a file already in the mode is found so by a read and left
        // as it is.
        let database = self.database.to_string();
        self.with_conn(move |conn| {
            hylla_sqlite::upgrade::guarded(&*conn, journal_mode_probe, |conn, (), leave| {
                switch_to_write_ahead(conn, &database, leave)
            })
        })
        .await
    }

    /// The file's journal mode as SQLite reports it, lowercase.
    ///
    /// # Errors
    /// As [`with_conn`](Self::with_conn).
    pub(crate) async fn journal_mode(&self) -> Result<String, SqliteError> {
        let mode: String = self
            .with_conn(|conn| Ok(conn.query_row("PRAGMA journal_mode", (), |row| row.get(0))?))
            .await?;
        Ok(mode.to_ascii_lowercase())
    }

    /// The file this handle opened, or `:memory:`.
    pub(crate) fn database(&self) -> &str {
        &self.database
    }

    /// Maps the file and widens the page cache on the writer and the reader,
    /// so large reads stop going back to disk. Run only on a file in
    /// write-ahead-log mode, under the declared policy.
    ///
    /// # Errors
    /// Contention errors as [`with_conn`](Self::with_conn).
    pub(crate) async fn map_pages(&self) -> Result<(), SqliteError> {
        // A board file runs to hundreds of MiB while SQLite's default page
        // cache is about 2 MiB, so every whole-graph read went back to disk
        // through pread. Mapping lets reads come from the OS page cache and a
        // larger private cache keeps hot pages across reads. Both are per
        // connection, so the reader takes them too. They wait for the log
        // mode: run at open, the pragmas load the schema early, and a reader
        // under the rollback journal then misses a rival's lock.
        let map = |conn: &mut Connection| {
            conn.execute_batch(&format!(
                "PRAGMA mmap_size = {MMAP_BYTES}; PRAGMA cache_size = -{CACHE_KIB}"
            ))?;
            Ok(())
        };
        self.with_conn(map).await?;
        if let Some(reader) = &self.reader {
            Self::run_on(
                &reader.seam,
                self.contention.get(),
                &self.database,
                &self.retry_counters,
                map,
            )
            .await?;
        }
        Ok(())
    }

    /// Latches the DECLARED policy and sets the connection's lock wait from
    /// it. The same policy again is idempotent.
    ///
    /// # Errors
    /// [`SqliteError::WriteContentionReconfigured`] for a different policy;
    /// [`SqliteError::Backend`] if SQLite refuses the wait.
    pub(crate) async fn declare_contention(
        &self,
        policy: WriteContention,
    ) -> Result<(), SqliteError> {
        let latched = *self.contention.get_or_init(|| policy);
        if latched != policy {
            return Err(SqliteError::WriteContentionReconfigured {
                existing: latched,
                requested: policy,
            });
        }
        let wait = policy.busy_timeout();
        // Setting the wait takes no lock, so it needs no retry.
        self.seam
            .with_conn(move |conn| Ok::<_, SqliteError>(conn.busy_timeout(wait)?))
            .await?;
        if let Some(reader) = &self.reader {
            reader
                .seam
                .with_conn(move |conn| Ok::<_, SqliteError>(conn.busy_timeout(wait)?))
                .await?;
            // Reads move only once the reader waits as declared.
            let _already = self.reads_apart.set(());
        }
        Ok(())
    }
}

/// Opens one connection `open` builds, with what every corpus connection
/// registers.
async fn open_seam<F>(open: F) -> Result<hylla_sqlite::Conn, SqliteError>
where
    F: FnOnce() -> rusqlite::Result<Connection> + Send + 'static,
{
    Ok(hylla_sqlite::Conn::open(move || {
        let conn = open()?;
        // A function belongs to the connection, not the file, so every
        // connection that may run a vector search registers it.
        crate::distance::register(&conn)?;
        conn.set_prepared_statement_cache_capacity(crate::apply::APPLY_STATEMENTS);
        Ok(conn)
    })
    .await?)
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

/// Runs a write whose statement ends in `RETURNING node_id` and returns the
/// identity of every row it wrote, one per row, so a caller can count them
/// and act on exactly those rows.
///
/// # Errors
/// [`SqliteError::Backend`] if SQLite refuses the statement;
/// [`SqliteError::CorruptRow`] if a returned `node_id` is unparseable.
pub(crate) fn returned_node_ids<P: rusqlite::Params>(
    conn: &Connection,
    sql: &str,
    params: P,
) -> Result<Vec<hylla_model::NodeId>, SqliteError> {
    let mut stmt = conn.prepare(sql)?;
    debug_assert!(
        stmt.column_count() == 1,
        "an identity-returning write must end in RETURNING node_id: {sql}"
    );
    let mut rows = stmt.query(params)?;
    let mut ids = Vec::new();
    while let Some(row) = rows.next()? {
        ids.push(crate::reads::parse_node_id(&row.get::<_, String>(0)?)?);
    }
    Ok(ids)
}

/// What this crate's tests arrange and inspect a store with: single raw
/// statements on the store's own connection, each waiting for the connection
/// like any operation. They run on the calling thread, so their parameters may
/// borrow from the test.
#[cfg(test)]
impl Conn {
    /// One turn and no retry, for a test whose operation holds a one-shot
    /// handshake and so cannot run twice.
    pub(crate) async fn with_conn_once<T, F>(&self, operation: F) -> Result<T, SqliteError>
    where
        F: FnOnce(&mut Connection) -> Result<T, SqliteError> + Send + 'static,
        T: Send + 'static,
    {
        self.seam.with_conn(operation).await
    }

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

    /// The connection itself, for a test that inspects what it holds rather
    /// than what it stores, such as its statement cache.
    pub(crate) async fn connection(&self) -> tokio::sync::MutexGuard<'_, Connection> {
        self.seam.raw().await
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

/// Whether the file's journal mode is still to be switched to write-ahead.
fn journal_mode_probe(conn: &Connection) -> Result<hylla_sqlite::upgrade::Probe<()>, SqliteError> {
    let mode: String = conn.query_row("PRAGMA journal_mode", (), |row| row.get(0))?;
    Ok(if mode.eq_ignore_ascii_case("wal") {
        hylla_sqlite::upgrade::Probe::Current
    } else {
        hylla_sqlite::upgrade::Probe::Due(())
    })
}

/// Puts the file in write-ahead mode. It changes the file, so it takes the
/// leave only [`hylla_sqlite::upgrade::guarded`] makes.
fn switch_to_write_ahead(
    conn: &Connection,
    database: &str,
    _leave: &hylla_sqlite::upgrade::UpgradeLeave,
) -> Result<(), SqliteError> {
    let kept: String = conn.query_row("PRAGMA journal_mode = WAL", (), |row| row.get(0))?;
    if !kept.eq_ignore_ascii_case("wal") {
        return Err(SqliteError::WriteAheadLogRefused {
            database: database.to_owned(),
            kept,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    use tempfile::TempDir;

    use super::*;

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
            | SqliteError::WriteContentionUndeclared { source, .. } => source.code(),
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
        assert_eq!(version, "3.54.1");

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
        store.declare_contention(policy).await.unwrap();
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

    const BUSY: Option<SqliteCode> = Some(SqliteCode {
        primary: 5,
        extended: 5,
    });

    /// A file-backed store with table `t`, plus a rival connection on the same
    /// file holding its write lock, standing in for another process.
    async fn store_and_rival_holding_the_write_lock() -> (TempDir, Conn, Connection) {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("shared.db");
        let store = Conn::open_local(&path).await.unwrap();
        store.with_conn(create_table).await.unwrap();
        let rival = Connection::open(&path).unwrap();
        rival
            .execute_batch("BEGIN IMMEDIATE; INSERT INTO t (k) VALUES ('rival')")
            .unwrap();
        (dir, store, rival)
    }

    #[tokio::test]
    async fn retry_snapshots_count_whole_operations_share_clones_and_isolate_opens() {
        let (dir, store, rival) = store_and_rival_holding_the_write_lock().await;
        let independent = Conn::open_local(dir.path().join("shared.db"))
            .await
            .unwrap();
        let clone = store.clone();
        store
            .declare_contention(WriteContention::from_millis(0, 3, 0, 0).unwrap())
            .await
            .unwrap();
        assert_eq!(store.lock_retry_snapshot(), RetrySnapshot::default());
        let err = clone
            .with_conn(|conn| insert(conn, "ours"))
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            SqliteError::WriteContention { attempts: 3, .. }
        ));
        let writes = RetrySnapshot {
            lock_retries: 2,
            exhausted: 1,
            ..RetrySnapshot::default()
        };
        assert_eq!(store.lock_retry_snapshot(), writes);
        assert_eq!(clone.lock_retry_snapshot(), writes);
        assert_eq!(independent.lock_retry_snapshot(), RetrySnapshot::default());

        rival.execute_batch("ROLLBACK; BEGIN EXCLUSIVE").unwrap();
        let err = clone.with_read(keys).await.unwrap_err();
        assert!(matches!(
            err,
            SqliteError::WriteContention { attempts: 3, .. }
        ));
        let both = RetrySnapshot {
            lock_retries: 4,
            exhausted: 2,
            ..RetrySnapshot::default()
        };
        assert_eq!(store.lock_retry_snapshot(), both);
        rival.execute_batch("ROLLBACK").unwrap();
        clone
            .with_conn(|conn| insert(conn, "normal"))
            .await
            .unwrap();
        assert_eq!(
            clone.with_read(keys).await.unwrap(),
            vec!["normal".to_owned()]
        );
        assert_eq!(store.lock_retry_snapshot(), both);
        independent.with_read(keys).await.unwrap();
        assert_eq!(independent.lock_retry_snapshot(), RetrySnapshot::default());
    }

    /// Both settings are per connection, so the reader that serves every
    /// read once a wait is declared must carry them, not only the writer.
    #[tokio::test]
    async fn the_writer_and_the_reader_both_map_the_file_and_widen_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let store = Conn::open_local(dir.path().join("tuned.db")).await.unwrap();
        store.use_write_ahead_log().await.unwrap();
        store
            .declare_contention(WriteContention::from_millis(0, 3, 0, 0).unwrap())
            .await
            .unwrap();
        fn tuning(conn: &mut Connection) -> Result<(i64, i64), SqliteError> {
            let mapped = conn.pragma_query_value(None, "mmap_size", |row| row.get(0))?;
            let cache = conn.pragma_query_value(None, "cache_size", |row| row.get(0))?;
            Ok((mapped, cache))
        }
        let want = (MMAP_BYTES, -CACHE_KIB);
        assert_eq!(store.with_conn(tuning).await.unwrap(), want);
        assert!(
            store.reads_apart.get().is_some(),
            "reads must use the reader"
        );
        assert_eq!(store.with_read(tuning).await.unwrap(), want);
    }

    /// Every file connection limits its log, whatever the file's journal mode:
    /// one still in the rollback journal (an open whose switch a rival's lock
    /// put off) and one in write-ahead-log mode.
    #[tokio::test]
    async fn every_file_connection_limits_its_log() {
        fn limit(conn: &mut Connection) -> Result<i64, SqliteError> {
            Ok(conn.pragma_query_value(None, "journal_size_limit", |row| row.get(0))?)
        }
        let dir = tempfile::tempdir().unwrap();
        let rollback = Conn::open_local(dir.path().join("rollback.db"))
            .await
            .unwrap();
        let logged = Conn::open_local(dir.path().join("logged.db"))
            .await
            .unwrap();
        logged.use_write_ahead_log().await.unwrap();
        for store in [&rollback, &logged] {
            store
                .declare_contention(WriteContention::from_millis(0, 3, 0, 0).unwrap())
                .await
                .unwrap();
            assert_eq!(store.with_conn(limit).await.unwrap(), 64 * 1024 * 1024);
            assert!(
                store.reads_apart.get().is_some(),
                "reads must use the reader"
            );
            assert_eq!(store.with_read(limit).await.unwrap(), 64 * 1024 * 1024);
        }
    }

    /// A write larger than the limit grows the log past it; once a checkpoint has
    /// copied the log back, the next commit cuts the file down to the limit.
    #[tokio::test]
    async fn the_log_returns_to_its_limit_after_a_checkpoint() {
        const LIMIT: u64 = 64 * 1024 * 1024;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("work.db");
        let log = dir.path().join("work.db-wal");
        let store = Conn::open_local(&path).await.unwrap();
        store.use_write_ahead_log().await.unwrap();
        store
            .with_conn(|conn| {
                let tx = conn.transaction()?;
                tx.execute_batch("CREATE TABLE IF NOT EXISTS bulk (body BLOB)")?;
                for _ in 0..80 {
                    tx.execute("INSERT INTO bulk VALUES (zeroblob(1048576))", ())?;
                }
                tx.commit()?;
                Ok(())
            })
            .await
            .unwrap();
        let grown = std::fs::metadata(&log).unwrap().len();
        assert!(grown > LIMIT, "setup: the log grew past the limit: {grown}");
        store
            .with_conn(|conn| {
                let (busy, _, _): (i64, i64, i64) =
                    conn.query_row("PRAGMA wal_checkpoint(PASSIVE)", (), |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                    })?;
                assert_eq!(busy, 0, "the checkpoint completed");
                conn.execute("INSERT INTO bulk VALUES (zeroblob(16))", ())?;
                Ok(())
            })
            .await
            .unwrap();
        let kept = std::fs::metadata(&log).unwrap().len();
        assert!(kept <= LIMIT, "the log kept {kept} bytes, over {LIMIT}");
    }

    /// An insert that counts how many times it ran.
    fn counted_insert(
        tries: &Arc<AtomicU32>,
    ) -> impl Fn(&mut Connection) -> Result<(), SqliteError> + Send + Sync + 'static {
        let tries = Arc::clone(tries);
        move |conn| {
            tries.fetch_add(1, Ordering::SeqCst);
            insert(conn, "ours")
        }
    }

    #[tokio::test]
    async fn an_undeclared_store_refuses_a_rivals_lock_at_once_naming_the_file() {
        let (dir, store, _rival) = store_and_rival_holding_the_write_lock().await;
        let tries = Arc::new(AtomicU32::new(0));
        let err = store.with_conn(counted_insert(&tries)).await.unwrap_err();
        let SqliteError::WriteContentionUndeclared { ref database, .. } = err else {
            panic!("expected the undeclared refusal, got {err:?}");
        };
        assert_eq!(
            database.as_str(),
            dir.path().join("shared.db").display().to_string()
        );
        assert_eq!(code(&err), BUSY);
        assert_eq!(tries.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn publication_and_normal_turn_share_declared_contention_values() {
        let (_dir, store, _rival) = store_and_rival_holding_the_write_lock().await;
        let policy = WriteContention::from_millis(7, 3, 2, 5).unwrap();
        store.declare_contention(policy).await.unwrap();
        let before = store.lock_retry_snapshot();
        let normal = store
            .with_conn(|conn| {
                let timeout: u32 =
                    conn.pragma_query_value(None, "busy_timeout", |row| row.get(0))?;
                assert_eq!(timeout, 7);
                conn.execute_batch("BEGIN IMMEDIATE")?;
                Ok(())
            })
            .await
            .unwrap_err();
        let middle = store.lock_retry_snapshot();
        let owned = store.clone();
        let paired = store
            .seam
            .with_conn(move |conn| {
                let result = owned.begin_publication(conn, crate::StoreRole::Work);
                let timeout: u32 =
                    conn.pragma_query_value(None, "busy_timeout", |row| row.get(0))?;
                assert_eq!(timeout, 7);
                result
            })
            .await
            .unwrap_err();
        let after = store.lock_retry_snapshot();
        assert!(matches!(
            normal,
            SqliteError::WriteContention { attempts: 3, .. }
        ));
        assert!(matches!(
            paired,
            SqliteError::WriteContention { attempts: 3, .. }
        ));
        assert_eq!(store.contention(), Some(policy));
        assert_eq!(middle.lock_retries - before.lock_retries, 2);
        assert_eq!(after.lock_retries - middle.lock_retries, 2);
    }

    /// The publication turn reads the stamp under its lock, as every other
    /// write does, and refuses one this build does not know, and a Lean one,
    /// which has no publication yet.
    #[tokio::test]
    async fn a_publication_turn_refuses_a_stamp_this_build_does_not_know_or_lean() {
        let newer = hylla_storage::WORK_FORMAT_LEAN + 1;
        type Refused = fn(&SqliteError) -> bool;
        let cases: [(&str, i64, Refused); 2] = [
            ("newer", newer, |refused| {
                matches!(refused, SqliteError::SchemaTooNew { found, supported }
                    if *found == hylla_storage::WORK_FORMAT_LEAN + 1
                        && *supported == hylla_storage::WORK_FORMAT_LEAN)
            }),
            ("lean", hylla_storage::WORK_FORMAT_LEAN, |refused| {
                matches!(refused, SqliteError::NotBuiltForLean { .. })
            }),
        ];
        for (name, stamp, expected) in cases {
            let store = Conn::open_in_memory().await.unwrap();
            let owned = store.clone();
            let refused = store
                .seam
                .with_conn(move |conn| {
                    conn.pragma_update(None, "user_version", stamp)?;
                    let result = owned.begin_publication(conn, crate::StoreRole::Work);
                    if !conn.is_autocommit() {
                        conn.execute_batch("ROLLBACK")?;
                    }
                    result
                })
                .await
                .unwrap_err();
            assert!(expected(&refused), "{name}: {refused:?}");
        }
    }

    /// The declared bound, spent: every attempt refused, then the typed
    /// failure naming the file and the attempts, never the raw driver error.
    #[tokio::test]
    async fn a_lock_held_past_the_declared_attempts_fails_loud_naming_the_file() {
        let (dir, store, _rival) = store_and_rival_holding_the_write_lock().await;
        store
            .declare_contention(WriteContention::from_millis(0, 3, 1, 4).unwrap())
            .await
            .unwrap();
        let tries = Arc::new(AtomicU32::new(0));
        let err = store.with_conn(counted_insert(&tries)).await.unwrap_err();
        let SqliteError::WriteContention {
            ref database,
            attempts,
            ..
        } = err
        else {
            panic!("expected declared contention exhaustion, got {err:?}");
        };
        assert_eq!(attempts, 3);
        assert_eq!(tries.load(Ordering::SeqCst), 3);
        assert_eq!(
            database.as_str(),
            dir.path().join("shared.db").display().to_string()
        );
        assert!(err.to_string().contains("shared.db"), "{err}");
        assert_eq!(code(&err), BUSY);
    }

    /// The attempts alone, with SQLite's own wait at zero, outlast a lock the
    /// rival lets go partway through: the write waits, then lands.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_write_waits_out_a_rivals_lock_across_attempts_then_lands() {
        let (_dir, store, rival) = store_and_rival_holding_the_write_lock().await;
        store
            .declare_contention(WriteContention::from_millis(0, 50, 5, 20).unwrap())
            .await
            .unwrap();
        let tries = Arc::new(AtomicU32::new(0));
        let releaser = {
            let tries = Arc::clone(&tries);
            std::thread::spawn(move || {
                let started = std::time::Instant::now();
                while tries.load(Ordering::SeqCst) < 3 {
                    assert!(started.elapsed() < TEST_PATIENCE, "the store never retried");
                    std::thread::sleep(Duration::from_millis(1));
                }
                rival.execute_batch("COMMIT").unwrap();
            })
        };
        store.with_conn(counted_insert(&tries)).await.unwrap();
        releaser.join().unwrap();
        assert!(tries.load(Ordering::SeqCst) >= 3);
        let stored = store.with_conn(keys).await.unwrap();
        assert_eq!(stored, vec!["ours".to_string(), "rival".to_string()]);
    }

    /// SQLite's own wait, declared, covers a lock the rival lets go inside it:
    /// the first attempt waits and lands.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_declared_busy_wait_waits_out_a_rivals_lock_inside_one_attempt() {
        let (_dir, store, rival) = store_and_rival_holding_the_write_lock().await;
        store
            .declare_contention(WriteContention::from_millis(30_000, 1, 0, 0).unwrap())
            .await
            .unwrap();
        let tries = Arc::new(AtomicU32::new(0));
        let releaser = {
            let tries = Arc::clone(&tries);
            std::thread::spawn(move || {
                let started = std::time::Instant::now();
                while tries.load(Ordering::SeqCst) < 1 {
                    assert!(started.elapsed() < TEST_PATIENCE, "the store never tried");
                    std::thread::sleep(Duration::from_millis(1));
                }
                // The attempt is inside SQLite's wait by now, or soon is.
                std::thread::sleep(Duration::from_millis(50));
                rival.execute_batch("COMMIT").unwrap();
            })
        };
        store.with_conn(counted_insert(&tries)).await.unwrap();
        releaser.join().unwrap();
        assert_eq!(tries.load(Ordering::SeqCst), 1);
        assert_eq!(store.lock_retry_snapshot(), RetrySnapshot::default());
    }

    /// The race behind both writers losing: under the rollback journal (this
    /// test's file, and a corpus file whose switch a rival's lock put off) a
    /// writer's COMMIT needs every reader gone, and a rival reading at that
    /// moment refuses it. The busy handler covers that wait when declared.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_commit_refused_by_a_rival_reader_is_retried_whole_and_lands() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("shared.db");
        let store = Conn::open_local(&path).await.unwrap();
        store.with_conn(create_table).await.unwrap();
        store.with_conn(|conn| insert(conn, "seed")).await.unwrap();
        store
            .declare_contention(WriteContention::from_millis(0, 50, 5, 20).unwrap())
            .await
            .unwrap();

        // The rival holds a SHARED lock: a read statement stepped once and
        // left open.
        let (reading_tx, reading_rx) = std::sync::mpsc::channel::<()>();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let reader = std::thread::spawn(move || {
            let rival = Connection::open(&path).unwrap();
            let mut stmt = rival.prepare("SELECT k FROM t").unwrap();
            let mut rows = stmt.query([]).unwrap();
            rows.next().unwrap().expect("a row");
            reading_tx.send(()).unwrap();
            release_rx.recv_timeout(TEST_PATIENCE).unwrap();
        });
        reading_rx.recv_timeout(TEST_PATIENCE).unwrap();

        let tries = Arc::new(AtomicU32::new(0));
        let writer = {
            let store = store.clone();
            let tries = Arc::clone(&tries);
            tokio::spawn(async move {
                store
                    .with_conn(move |conn| {
                        tries.fetch_add(1, Ordering::SeqCst);
                        let tx = conn
                            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                        tx.execute("INSERT INTO t (k) VALUES ('ours')", [])?;
                        tx.commit()?;
                        Ok(())
                    })
                    .await
            })
        };
        let started = std::time::Instant::now();
        while tries.load(Ordering::SeqCst) < 2 {
            assert!(
                started.elapsed() < TEST_PATIENCE,
                "the commit was never retried"
            );
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        release_tx.send(()).unwrap();
        reader.join().unwrap();
        writer.await.unwrap().unwrap();
        let stored = store.with_conn(keys).await.unwrap();
        assert_eq!(stored, vec!["ours".to_string(), "seed".to_string()]);
    }

    /// Within this budget a read answers at once; a read queued behind the
    /// write's declared wait takes the whole wait.
    const READ_AT_ONCE: Duration = Duration::from_millis(200);

    /// The wait the write in the queued-write test sits in, far above
    /// [`READ_AT_ONCE`], so a read queued behind it cannot pass by luck.
    const HELD_WAIT_MS: u32 = 5_000;

    /// A read never queues behind its own store's write waiting out a rival's
    /// lock: under the rollback journal a reader proceeds while another
    /// connection holds the write lock, and the read has a connection of its
    /// own, so it answers at once and sees only committed rows.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_read_answers_at_once_while_the_stores_own_write_waits_on_a_rivals_lock() {
        let (_dir, store, rival) = store_and_rival_holding_the_write_lock().await;
        store
            .declare_contention(WriteContention::from_millis(HELD_WAIT_MS, 2, 0, 0).unwrap())
            .await
            .unwrap();
        let tries = Arc::new(AtomicU32::new(0));
        let writer = {
            let store = store.clone();
            let insert = counted_insert(&tries);
            tokio::spawn(async move { store.with_conn(insert).await })
        };
        let started = std::time::Instant::now();
        while tries.load(Ordering::SeqCst) < 1 {
            assert!(started.elapsed() < TEST_PATIENCE, "the write never ran");
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        // The write is inside SQLite's declared wait by now.
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!writer.is_finished(), "the write must still be waiting");

        let asked = std::time::Instant::now();
        let stored = tokio::time::timeout(TEST_PATIENCE, store.with_read(keys))
            .await
            .expect("the read returned")
            .unwrap();
        let took = asked.elapsed();
        assert!(
            took < READ_AT_ONCE,
            "a read waited {took:?} behind the store's own queued write"
        );
        assert_eq!(
            stored,
            Vec::<String>::new(),
            "the rival's row is uncommitted"
        );
        assert!(!writer.is_finished(), "the read did not wait the write out");

        rival.execute_batch("COMMIT").unwrap();
        writer.await.unwrap().unwrap();
        let stored = store.with_read(keys).await.unwrap();
        assert_eq!(stored, vec!["ours".to_string(), "rival".to_string()]);
    }

    /// How long the read in the one-state test holds its transaction open
    /// after its first count: ample for the store's own write to commit if
    /// nothing held it off.
    const READ_HELD_OPEN: Duration = Duration::from_millis(300);

    /// A read's statements see one committed state: the store's own write,
    /// asked for between the read's two counts, waits for the read and lands
    /// after it, so both counts agree.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_read_sees_one_committed_state_while_the_stores_own_write_waits_for_it() {
        let dir = TempDir::new().unwrap();
        let store = Conn::open_local(dir.path().join("store.db")).await.unwrap();
        store.with_conn(create_table).await.unwrap();
        store.with_conn(|conn| insert(conn, "seed")).await.unwrap();
        store
            .declare_contention(WriteContention::from_millis(HELD_WAIT_MS, 2, 0, 0).unwrap())
            .await
            .unwrap();

        let (counted_tx, counted_rx) = tokio::sync::oneshot::channel::<()>();
        let counted_tx = std::sync::Mutex::new(Some(counted_tx));
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = std::sync::Mutex::new(release_rx);
        let reader = {
            let store = store.clone();
            tokio::spawn(async move {
                store
                    .with_read(move |conn| {
                        let first = integer(conn, "SELECT count(k) FROM t")?;
                        if let Some(tx) = counted_tx.lock().unwrap().take() {
                            tx.send(()).expect("the test awaits the first count");
                        }
                        release_rx
                            .lock()
                            .unwrap()
                            .recv_timeout(TEST_PATIENCE)
                            .expect("the test releases the read");
                        let second = integer(conn, "SELECT count(k) FROM t")?;
                        Ok((first, second))
                    })
                    .await
            })
        };
        counted_rx.await.expect("the read counted once");

        let tries = Arc::new(AtomicU32::new(0));
        let writer = {
            let store = store.clone();
            let insert = counted_insert(&tries);
            tokio::spawn(async move { store.with_conn(insert).await })
        };
        tokio::time::sleep(READ_HELD_OPEN).await;
        let writer_waited = !writer.is_finished();
        release_tx.send(()).unwrap();

        let (first, second) = reader.await.unwrap().unwrap();
        assert_eq!(
            first, second,
            "the store's own write landed between one read's statements"
        );
        assert!(tries.load(Ordering::SeqCst) >= 1, "the write was asked for");
        assert!(writer_waited, "the write did not wait for the open read");
        writer.await.unwrap().unwrap();
        let after = store
            .with_read(|conn| integer(conn, "SELECT count(k) FROM t"))
            .await
            .unwrap();
        assert_eq!(after, first + 1, "the write landed after the read");
    }

    /// The read connection is query-only once reads take it, and only then:
    /// an undeclared or in-memory store reads on its one connection.
    #[tokio::test]
    async fn reads_take_the_query_only_connection_only_once_a_wait_is_declared() {
        let query_only = |conn: &mut Connection| integer(conn, "PRAGMA query_only");
        let dir = TempDir::new().unwrap();
        let file = Conn::open_local(dir.path().join("store.db")).await.unwrap();
        file.with_conn(create_table).await.unwrap();
        assert_eq!(file.with_read(query_only).await.unwrap(), 0);
        let policy = WriteContention::from_millis(10, 2, 0, 0).unwrap();
        file.declare_contention(policy).await.unwrap();
        assert_eq!(file.with_read(query_only).await.unwrap(), 1);
        assert_eq!(file.with_conn(query_only).await.unwrap(), 0);
        let wait = file
            .with_read(|conn| integer(conn, "PRAGMA busy_timeout"))
            .await
            .unwrap();
        assert_eq!(wait, 10, "the reader waits as declared");

        let err = file
            .with_read(|conn| insert(conn, "refused"))
            .await
            .unwrap_err();
        assert_eq!(
            code(&err),
            Some(SqliteCode {
                primary: 8,
                extended: 8
            }),
            "{err:?}"
        );
        assert_eq!(file.with_read(keys).await.unwrap(), Vec::<String>::new());

        let memory = Conn::open_in_memory().await.unwrap();
        memory.declare_contention(policy).await.unwrap();
        assert_eq!(memory.with_read(query_only).await.unwrap(), 0);
    }

    /// A read meets a lock too: a rival holding the file exclusively stops a
    /// reader, which spends the declared attempts and then fails with the
    /// typed contention error naming the file.
    #[tokio::test]
    async fn a_read_held_off_past_the_declared_attempts_fails_loud_naming_the_file() {
        let (dir, store, rival) = store_and_rival_holding_the_write_lock().await;
        rival.execute_batch("ROLLBACK; BEGIN EXCLUSIVE").unwrap();
        store
            .declare_contention(WriteContention::from_millis(0, 3, 1, 4).unwrap())
            .await
            .unwrap();
        let tries = Arc::new(AtomicU32::new(0));
        let counted = Arc::clone(&tries);
        let err = store
            .with_read(move |conn| {
                counted.fetch_add(1, Ordering::SeqCst);
                keys(conn)
            })
            .await
            .unwrap_err();
        let SqliteError::WriteContention {
            ref database,
            attempts,
            ..
        } = err
        else {
            panic!("expected declared contention exhaustion, got {err:?}");
        };
        assert_eq!(attempts, 3);
        assert_eq!(tries.load(Ordering::SeqCst), 3);
        assert_eq!(
            database.as_str(),
            dir.path().join("shared.db").display().to_string()
        );
    }

    /// `SQLITE_LOCKED` needs no rival: a statement still reading a table
    /// refuses that table's removal on the same connection.
    #[tokio::test]
    async fn a_table_locked_by_an_open_read_reports_the_locked_family() {
        let store = store_with_table().await;
        store.with_conn(|conn| insert(conn, "row")).await.unwrap();

        let err = store
            .with_conn(|conn| {
                let mut reading = conn.prepare("SELECT k FROM t")?;
                let mut rows = reading.query([])?;
                rows.next()?.expect("the table holds a row");
                conn.execute_batch("DROP TABLE t")?;
                Ok(())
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
