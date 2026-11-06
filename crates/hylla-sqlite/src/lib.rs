//! The stock-SQLite connection seam: a database operation is ONE closure, run
//! on the store's one connection, one closure at a time.
//!
//! Every Hylla database opens through it, so the rules below hold for all of
//! them and are tested once, here.
//!
//! 1. A store owns ONE connection inside a fair async mutex. It is that
//!    store's only writer and only reader, so no statement ever runs inside
//!    another task's open transaction.
//! 2. A caller waits for its turn as an async task, never as a parked thread,
//!    and the guard then moves into ONE blocking-pool closure: a store
//!    occupies at most one blocking thread however many callers queue.
//! 3. The closure cannot await, so a transaction cannot span a yield. One that
//!    is still open when the closure returns is rolled back, and a success
//!    reported over it is refused.
//! 4. Dropping a caller before its turn runs nothing. Dropping it after its
//!    turn began lets the closure finish and only then frees the connection,
//!    so cancellation never leaves half an operation behind. Opt-in reads via
//!    [`Conn::with_read`] also skip queued work and interrupt running SQLite
//!    work when cancelled. Their workers retain the connection through cleanup.
//! 5. Between handles and processes SQLite's file lock is the authority. A
//!    new connection waits on it not at all; a store that should wait sets the
//!    wait its host DECLARED, inside an operation, and spends the declared
//!    attempts through [`contention::retry_on_lock`].
//!
//! The seam names no store's error type. An operation fails with its store's
//! own error, and the seam's own faults reach that error through
//! [`From<Fault>`].

pub mod admission;
pub mod contention;
#[cfg(feature = "graph-diagnostics")]
pub mod graph_diagnostics;
pub mod utc;

pub use contention::{InvalidLockPolicy, LockPolicy};

/// A column `DEFAULT` minting a random RFC 4122 v4 UUID as lowercase
/// hyphenated text, evaluated per row, so every insert path, including a raw
/// writer that never names the column, gets one. SQL-side because a table
/// rebuild backfills every copied row through it in the same statement.
///
/// The variant nibble uses `random() & 3` rather than `abs(random()) % 4`:
/// `abs` raises an integer-overflow error on `i64::MIN`, which would fail an
/// insert at random.
#[macro_export]
macro_rules! uuid_v4_default {
    () => {
        "DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || \
         substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (random() & 3), 1) || \
         substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6))))"
    };
}

use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use rusqlite::Connection;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

/// What the seam itself can fail with, apart from the operation's own error.
#[derive(Debug, thiserror::Error)]
pub enum Fault {
    /// SQLite refused something the seam asked for: the open, the lock wait,
    /// or the rollback of a transaction an operation left open.
    #[error(transparent)]
    Driver(#[from] rusqlite::Error),

    /// An operation returned success while its transaction was still open.
    /// The transaction was rolled back, so nothing it wrote is stored: a
    /// caller told "done" over an uncommitted write would lose it at the next
    /// rollback, and the next operation would have run inside it.
    #[error(
        "a database operation returned with its transaction still open; it was rolled back and \
         nothing it wrote is stored"
    )]
    TransactionLeftOpen,

    /// The runtime shut down before the operation's turn on the connection
    /// came, so none of it ran.
    #[error("the runtime shut down before the database operation ran; nothing was read or written")]
    OperationNeverRan,

    /// An opt-in read was cancelled before entry or after its worker cleaned up.
    #[error("the database read was cancelled; no read worker remains active")]
    ReadCancelled,
}

/// Cancellation shared by one opt-in read and its owner.
///
/// Cancellation is permanent. Use a new context for an independent read.
#[derive(Clone, Debug)]
pub struct ReadContext {
    cancelled: tokio::sync::watch::Sender<bool>,
}

impl Default for ReadContext {
    fn default() -> Self {
        Self {
            cancelled: tokio::sync::watch::channel(false).0,
        }
    }
}

impl ReadContext {
    /// Shares the owning logical read's cancellation signal across cursor chunks.
    pub fn from_cancellation_signal(cancelled: tokio::sync::watch::Sender<bool>) -> Self {
        Self { cancelled }
    }

    /// Cancels admission and requests interruption at SQLite progress checkpoints.
    pub fn cancel(&self) {
        self.cancelled.send_replace(true);
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        *self.cancelled.borrow()
    }

    /// Waits for this read's permanent cancellation signal, including prior cancellation.
    pub async fn cancelled(&self) {
        let mut receiver = self.cancelled.subscribe();
        drop(
            receiver
                .wait_for(|cancelled| *cancelled)
                .await
                .expect("the context retains the cancellation sender"),
        );
    }
}

struct CancelReadOnDrop(Option<ReadContext>);

impl Drop for CancelReadOnDrop {
    fn drop(&mut self) {
        if let Some(context) = &self.0 {
            context.cancel();
        }
    }
}

/// One store's connection. Clones share the connection and its turn order.
#[derive(Clone)]
pub struct Conn {
    gate: Arc<Mutex<Connection>>,
    timing: Arc<OperationTiming>,
}

#[derive(Default)]
struct OperationTiming {
    gate_ns: AtomicU64,
    queue_ns: AtomicU64,
    operation_ns: AtomicU64,
    intervals: std::sync::Mutex<Option<Vec<(std::time::Instant, std::time::Instant)>>>,
}

/// Cumulative elapsed nanoseconds at the connection's execution boundaries.
/// Concurrent snapshots are not atomic; clones share the observations.
#[derive(Clone, Copy, Debug, Default)]
pub struct OperationTimingSnapshot {
    pub gate_ns: u64,
    pub queue_ns: u64,
    pub operation_ns: u64,
}

fn elapsed_ns(start: std::time::Instant) -> u64 {
    u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

impl Conn {
    /// Enables operation interval capture, or drains and disables an active capture.
    pub fn observe_operations(
        &self,
        enabled: bool,
    ) -> Vec<(std::time::Instant, std::time::Instant)> {
        let mut intervals = self
            .timing
            .intervals
            .lock()
            .expect("operation observation lock");
        let previous = intervals.take().unwrap_or_default();
        if enabled {
            *intervals = Some(Vec::new());
        }
        previous
    }

    #[must_use]
    pub fn operation_timing(&self) -> OperationTimingSnapshot {
        OperationTimingSnapshot {
            gate_ns: self.timing.gate_ns.load(Ordering::Relaxed),
            queue_ns: self.timing.queue_ns.load(Ordering::Relaxed),
            operation_ns: self.timing.operation_ns.load(Ordering::Relaxed),
        }
    }

    /// Opens the connection `open` builds, on the blocking pool.
    ///
    /// `open` is where a store registers what belongs to the connection rather
    /// than the file, such as a scalar function.
    ///
    /// # Errors
    /// [`Fault::Driver`] if SQLite refuses the open, or
    /// [`Fault::OperationNeverRan`] if the runtime shut down first.
    pub async fn open<F>(open: F) -> Result<Self, Fault>
    where
        F: FnOnce() -> rusqlite::Result<Connection> + Send + 'static,
    {
        let conn = join(tokio::task::spawn_blocking(move || {
            let conn = open()?;
            // The driver gives every new connection a lock wait of its own
            // choosing. A store waits only as long as its host DECLARED, so an
            // undeclared one must not wait at all.
            conn.busy_timeout(Duration::ZERO)?;
            Ok::<_, Fault>(conn)
        }))
        .await?;
        Ok(Self {
            gate: Arc::new(Mutex::new(conn)),
            timing: Arc::new(OperationTiming::default()),
        })
    }

    /// Runs `operation` on the connection once every earlier caller is done.
    ///
    /// A transaction must begin and end inside `operation`.
    ///
    /// # Errors
    /// Whatever `operation` returns; [`Fault::TransactionLeftOpen`] when it
    /// reports success with its transaction still open;
    /// [`Fault::OperationNeverRan`] when the runtime shut down first;
    /// [`Fault::Driver`] when a transaction an earlier operation left open
    /// cannot be ended, in which case `operation` never ran.
    ///
    /// # Panics
    /// Resumes a panic raised inside `operation`.
    pub async fn with_conn<T, E, F>(&self, operation: F) -> Result<T, E>
    where
        F: FnOnce(&mut Connection) -> Result<T, E> + Send + 'static,
        T: Send + 'static,
        E: From<Fault> + Send + 'static,
    {
        self.with_operation(None, |_| false, operation).await
    }

    /// Runs a cancellable read. Dropping its future also requests cancellation.
    ///
    /// The caller must supply read-only work. SQLite checks cancellation between
    /// VM instruction batches; blocking user functions must return on their own.
    /// A polled caller waits for worker exit and transaction cleanup.
    ///
    /// # Errors
    /// The errors from [`Self::with_conn`], plus [`Fault::ReadCancelled`].
    pub async fn with_read<T, E, F>(&self, operation: F) -> Result<T, E>
    where
        F: FnOnce(&mut Connection) -> Result<T, E> + Send + 'static,
        T: Send + 'static,
        E: std::error::Error + From<Fault> + Send + 'static,
    {
        self.with_read_context(ReadContext::default(), operation)
            .await
    }

    /// Like [`Self::with_read`], with an owner's explicit cancellation context.
    ///
    /// # Errors
    /// The errors from [`Self::with_read`].
    pub async fn with_read_context<T, E, F>(
        &self,
        context: ReadContext,
        operation: F,
    ) -> Result<T, E>
    where
        F: FnOnce(&mut Connection) -> Result<T, E> + Send + 'static,
        T: Send + 'static,
        E: std::error::Error + From<Fault> + Send + 'static,
    {
        let mut guard = CancelReadOnDrop(Some(context.clone()));
        let result = self
            .with_operation(Some(context), is_interrupted_error::<E>, operation)
            .await;
        guard.0 = None;
        result
    }

    async fn with_operation<T, E, F>(
        &self,
        context: Option<ReadContext>,
        interrupted_error: fn(&E) -> bool,
        operation: F,
    ) -> Result<T, E>
    where
        F: FnOnce(&mut Connection) -> Result<T, E> + Send + 'static,
        T: Send + 'static,
        E: From<Fault> + Send + 'static,
    {
        #[cfg(feature = "graph-diagnostics")]
        let head_request = graph_diagnostics::Request::current();
        let started = std::time::Instant::now();
        let admission = Arc::clone(&self.gate).lock_owned();
        let mut conn = if let Some(context) = &context {
            tokio::select! {
                biased;
                () = context.cancelled() => return Err(E::from(Fault::ReadCancelled)),
                conn = admission => conn,
            }
        } else {
            admission.await
        };
        self.timing
            .gate_ns
            .fetch_add(elapsed_ns(started), Ordering::Relaxed);
        #[cfg(feature = "graph-diagnostics")]
        if let Some(request) = head_request {
            request.record("connection_gate", started);
        }
        let queued = std::time::Instant::now();
        let timing = Arc::clone(&self.timing);
        join(tokio::task::spawn_blocking(move || {
            #[cfg(feature = "graph-diagnostics")]
            if let Some(request) = head_request {
                request.record("blocking_queue", queued);
            }
            timing
                .queue_ns
                .fetch_add(elapsed_ns(queued), Ordering::Relaxed);
            if context.as_ref().is_some_and(ReadContext::is_cancelled) {
                return Err(E::from(Fault::ReadCancelled));
            }
            end_stray_transaction(&conn)?;
            let started = std::time::Instant::now();
            if context.as_ref().is_some_and(ReadContext::is_cancelled) {
                return Err(E::from(Fault::ReadCancelled));
            }
            let interrupted = Arc::new(AtomicBool::new(false));
            if let Some(context) = &context {
                let context = context.clone();
                let interrupted = Arc::clone(&interrupted);
                // A VM checkpoint cannot target a later operation on this connection.
                conn.progress_handler(
                    1000,
                    Some(move || {
                        let cancelled = context.is_cancelled();
                        if cancelled {
                            interrupted.store(true, Ordering::Relaxed);
                        }
                        cancelled
                    }),
                )
                .map_err(Fault::from)?;
            }
            let outcome = catch_unwind(AssertUnwindSafe(|| operation(&mut conn)));
            // Rollback must not encounter the cancelled read's progress callback.
            let handler_cleanup = if context.is_some() {
                conn.progress_handler(0, None::<fn() -> bool>)
                    .map_err(Fault::from)
            } else {
                Ok(())
            };
            let stray = handler_cleanup.and_then(|()| end_stray_transaction(&conn));
            timing
                .operation_ns
                .fetch_add(elapsed_ns(started), Ordering::Relaxed);
            if let Some(intervals) = timing
                .intervals
                .lock()
                .expect("operation observation lock")
                .as_mut()
            {
                intervals.push((started, std::time::Instant::now()));
            }
            match outcome {
                // An unrelated error or panic stays primary. Entry cleanup refuses
                // reuse if the transaction still cannot be ended.
                Err(panic) => resume_unwind(panic),
                Ok(Err(failure)) => {
                    if interrupted.load(Ordering::Relaxed) && interrupted_error(&failure) {
                        stray?;
                        Err(E::from(Fault::ReadCancelled))
                    } else {
                        Err(failure)
                    }
                }
                Ok(Ok(value)) => {
                    let stray = stray?;
                    if context.as_ref().is_some_and(ReadContext::is_cancelled) {
                        Err(E::from(Fault::ReadCancelled))
                    } else if stray {
                        Err(E::from(Fault::TransactionLeftOpen))
                    } else {
                        Ok(value)
                    }
                }
            }
        }))
        .await
    }
}

/// What a store's tests arrange and inspect it with: the connection itself,
/// held for as long as the guard lives, with no turn taken. A transaction
/// begun through it stays open until the test ends it or an operation takes
/// the next turn.
#[cfg(feature = "raw")]
impl Conn {
    /// Waits for the connection and hands it over.
    pub async fn raw(&self) -> tokio::sync::MutexGuard<'_, Connection> {
        self.gate.lock().await
    }

    /// A store over a connection the test built, in whatever state it left it.
    #[must_use]
    pub fn from_connection(conn: Connection) -> Self {
        Self {
            gate: Arc::new(Mutex::new(conn)),
            timing: Arc::new(OperationTiming::default()),
        }
    }
}

// Read cancellation must not replace an unrelated store failure.
fn is_interrupted_error<E: std::error::Error + 'static>(failure: &E) -> bool {
    let mut source: &(dyn std::error::Error + 'static) = failure;
    loop {
        let driver = source.downcast_ref::<rusqlite::Error>().or_else(|| {
            match source.downcast_ref::<Fault>() {
                Some(Fault::Driver(driver)) => Some(driver),
                _ => None,
            }
        });
        if let Some(driver) = driver {
            return driver.sqlite_error_code() == Some(rusqlite::ErrorCode::OperationInterrupted);
        }
        match source.source() {
            Some(next) => source = next,
            None => return false,
        }
    }
}

/// Rolls back a transaction the connection is still inside, and says whether
/// there was one.
fn end_stray_transaction(conn: &Connection) -> Result<bool, Fault> {
    if conn.is_autocommit() {
        return Ok(false);
    }
    conn.execute_batch("ROLLBACK")?;
    Ok(true)
}

/// Waits for a blocking closure, handing its panic on to the caller.
async fn join<T, E>(task: JoinHandle<Result<T, E>>) -> Result<T, E>
where
    E: From<Fault>,
{
    match task.await {
        Ok(result) => result,
        Err(lost) => match lost.try_into_panic() {
            Ok(panic) => resume_unwind(panic),
            // A blocking closure cannot be stopped once it starts, so the only
            // other way to lose one is the runtime ending before its turn.
            Err(_) => Err(E::from(Fault::OperationNeverRan)),
        },
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::mpsc;

    use tempfile::TempDir;

    use super::*;

    /// A store's error, as the seam sees one: its own failures, and the
    /// seam's faults arriving through `From`.
    #[derive(Debug, thiserror::Error)]
    enum StoreError {
        #[error("{0}")]
        Sqlite(#[from] rusqlite::Error),
        #[error("{0}")]
        Seam(#[from] Fault),
    }

    /// The extended result code SQLite attached to `err`, wherever it rode.
    fn code(err: &StoreError) -> Option<i32> {
        match err {
            StoreError::Sqlite(source) | StoreError::Seam(Fault::Driver(source)) => match source {
                rusqlite::Error::SqliteFailure(code, _)
                | rusqlite::Error::SqlInputError { error: code, .. } => Some(code.extended_code),
                _ => None,
            },
            StoreError::Seam(_) => None,
        }
    }

    /// Long enough that only a broken test reaches it, so a hang fails loudly.
    const TEST_PATIENCE: Duration = Duration::from_secs(60);
    /// How long a caller that must NOT get its turn is watched for.
    const STILL_WAITING: Duration = Duration::from_millis(150);

    async fn open_in_memory() -> Conn {
        Conn::open(Connection::open_in_memory).await.unwrap()
    }

    async fn store_with_table() -> Conn {
        let store = open_in_memory().await;
        store.with_conn(create_table).await.unwrap();
        store
    }

    fn create_table(conn: &mut Connection) -> Result<(), StoreError> {
        conn.execute_batch("CREATE TABLE t (k TEXT PRIMARY KEY)")?;
        Ok(())
    }

    fn insert(conn: &mut Connection, key: &'static str) -> Result<(), StoreError> {
        conn.execute("INSERT INTO t (k) VALUES (?1)", [key])?;
        Ok(())
    }

    fn keys(conn: &mut Connection) -> Result<Vec<String>, StoreError> {
        let mut statement = conn.prepare("SELECT k FROM t ORDER BY k")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    fn text(conn: &mut Connection, sql: &'static str) -> Result<String, StoreError> {
        Ok(conn.query_row(sql, [], |row| row.get::<_, String>(0))?)
    }

    fn integer(conn: &mut Connection, sql: &'static str) -> Result<i64, StoreError> {
        Ok(conn.query_row(sql, [], |row| row.get::<_, i64>(0))?)
    }

    /// Occupies `store`'s connection until the returned sender fires, then
    /// inserts `key`. Resolves once the closure is running.
    async fn hold(
        store: &Conn,
        key: &'static str,
    ) -> (
        tokio::task::JoinHandle<Result<(), StoreError>>,
        mpsc::Sender<()>,
    ) {
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let store = store.clone();
        let holder = tokio::spawn(async move {
            store
                .with_conn(move |conn| {
                    started_tx.send(()).expect("the test awaits the start");
                    release_rx
                        .recv_timeout(TEST_PATIENCE)
                        .expect("the test releases the holder");
                    insert(conn, key)
                })
                .await
        });
        started_rx.await.expect("the holder starts");
        (holder, release_tx)
    }

    /// Every other test in this binary is evidence about stock SQLite only if
    /// the driver reaches stock SQLite, which linking a second engine into the
    /// same binary can silently undo.
    #[tokio::test]
    async fn the_seam_reaches_stock_sqlite_and_no_other_engine() {
        let store = open_in_memory().await;
        let version = store
            .with_conn(|conn| text(conn, "SELECT sqlite_version()"))
            .await
            .unwrap();
        assert_eq!(version, "3.53.2");

        let err = store
            .with_conn(|conn| text(conn, "SELECT libsql_version()"))
            .await
            .unwrap_err();
        assert_eq!(code(&err), Some(1), "{err:?}");
    }

    #[tokio::test]
    async fn opening_changes_no_engine_default_and_waits_on_no_lock() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("store.db");
        let file = Conn::open(move || Connection::open(path)).await.unwrap();
        let memory = open_in_memory().await;

        for store in [&file, &memory] {
            let wait = store
                .with_conn(|conn| integer(conn, "PRAGMA busy_timeout"))
                .await
                .unwrap();
            assert_eq!(wait, 0);
        }
        let observed = file
            .with_conn(|conn| {
                Ok::<_, StoreError>((
                    text(conn, "PRAGMA journal_mode")?,
                    integer(conn, "PRAGMA synchronous")?,
                    integer(conn, "PRAGMA foreign_keys")?,
                ))
            })
            .await
            .unwrap();
        assert_eq!(observed, ("delete".to_string(), 2, 1));
    }

    #[tokio::test]
    async fn a_refused_open_reports_the_drivers_failure() {
        let dir = TempDir::new().unwrap();
        // A directory is not a database file.
        let path = dir.path().to_path_buf();
        let Err(err) = Conn::open(move || Connection::open(path)).await else {
            panic!("a directory opened as a database");
        };
        assert!(matches!(err, Fault::Driver(_)), "{err:?}");
    }

    /// A read-then-write with no transaction loses updates the moment two
    /// closures overlap, so the final count is the oracle for "one at a time".
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_callers_take_turns_and_none_is_lost() {
        const CALLERS: usize = 64;
        let store = open_in_memory().await;
        store
            .with_conn(|conn| {
                conn.execute_batch(
                    "CREATE TABLE counter (v INTEGER NOT NULL); INSERT INTO counter (v) VALUES (0)",
                )?;
                Ok::<_, StoreError>(())
            })
            .await
            .unwrap();
        let inside = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));

        let mut callers = Vec::new();
        for _ in 0..CALLERS {
            let store = store.clone();
            let inside = Arc::clone(&inside);
            let peak = Arc::clone(&peak);
            callers.push(tokio::spawn(async move {
                store
                    .with_conn(move |conn| {
                        let now = inside.fetch_add(1, Ordering::SeqCst) + 1;
                        peak.fetch_max(now, Ordering::SeqCst);
                        let v = integer(conn, "SELECT v FROM counter")?;
                        std::thread::sleep(Duration::from_micros(300));
                        conn.execute("UPDATE counter SET v = ?1", [v + 1])?;
                        inside.fetch_sub(1, Ordering::SeqCst);
                        Ok::<_, StoreError>(())
                    })
                    .await
            }));
        }
        for caller in callers {
            caller.await.unwrap().unwrap();
        }

        assert_eq!(peak.load(Ordering::SeqCst), 1);
        let total = store
            .with_conn(|conn| integer(conn, "SELECT v FROM counter"))
            .await
            .unwrap();
        assert_eq!(total, i64::try_from(CALLERS).unwrap());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn separately_opened_stores_do_not_wait_on_each_other() {
        let first = store_with_table().await;
        let second = store_with_table().await;
        let (holder, release) = hold(&first, "first").await;

        tokio::time::timeout(
            TEST_PATIENCE,
            second.with_conn(|conn| insert(conn, "second")),
        )
        .await
        .expect("the second store ran while the first was held")
        .unwrap();

        release.send(()).unwrap();
        holder.await.unwrap().unwrap();
    }

    /// A one-thread runtime has nowhere else to run its tasks. A ticker that
    /// starts only once the operation is inside can therefore tick only if
    /// the operation left that thread free, and the operation ends only once
    /// it has counted the ticks: no clock decides the verdict.
    #[tokio::test(flavor = "current_thread")]
    async fn a_long_operation_leaves_the_runtime_thread_free_for_other_tasks() {
        const TICKS: usize = 20;
        let store = open_in_memory().await;
        let (inside_tx, inside_rx) = tokio::sync::oneshot::channel();
        let (tick_tx, tick_rx) = mpsc::channel::<()>();
        let ticker = tokio::spawn(async move {
            inside_rx.await.expect("the operation starts");
            // The operation hangs up once it has counted enough.
            while tick_tx.send(()).is_ok() {
                tokio::task::yield_now().await;
            }
        });

        let counted = store
            .with_conn(move |_| {
                inside_tx.send(()).expect("the ticker awaits the start");
                let mut counted = 0;
                while counted < TICKS && tick_rx.recv_timeout(TEST_PATIENCE).is_ok() {
                    counted += 1;
                }
                Ok::<_, StoreError>(counted)
            })
            .await
            .unwrap();

        assert_eq!(
            counted, TICKS,
            "the runtime's only thread could run no other task while the operation was inside"
        );
        ticker.await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_caller_dropped_while_waiting_never_runs() {
        let store = store_with_table().await;
        let (holder, release) = hold(&store, "holder").await;

        let ran = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&ran);
        let queued = store.with_conn(move |conn| {
            flag.store(true, Ordering::SeqCst);
            insert(conn, "dropped")
        });
        assert!(
            tokio::time::timeout(STILL_WAITING, queued).await.is_err(),
            "a second caller ran while the connection was held"
        );

        release.send(()).unwrap();
        holder.await.unwrap().unwrap();
        // Turns are first come, first served: had the dropped caller kept its
        // place, it would have run before this read.
        let stored = store.with_conn(keys).await.unwrap();
        assert_eq!(stored, vec!["holder".to_string()]);
        assert!(!ran.load(Ordering::SeqCst));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_caller_dropped_after_its_turn_began_finishes_and_keeps_the_connection_until_then() {
        let store = store_with_table().await;
        let (holder, release) = hold(&store, "abandoned").await;

        holder.abort();
        assert!(holder.await.unwrap_err().is_cancelled());
        assert!(
            tokio::time::timeout(STILL_WAITING, store.with_conn(keys))
                .await
                .is_err(),
            "the connection was handed on while the abandoned operation still ran"
        );

        release.send(()).unwrap();
        let stored = store.with_conn(keys).await.unwrap();
        assert_eq!(stored, vec!["abandoned".to_string()]);
    }

    #[derive(Clone, Copy)]
    enum QueuedReadCaller {
        Accepted,
        Dropped,
        Aborted,
        DroppedWrite,
    }

    // A dropped future is only a local cancellation signal. These tests do not
    // prove graph-request identity, transport cancellation, or write cancellation.
    fn queued_read_observation(caller: QueuedReadCaller) -> (bool, Option<i64>, i64) {
        use std::future::{Future, poll_fn};
        use std::task::Poll;

        const RESCUE: Duration = Duration::from_secs(5);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .max_blocking_threads(1)
            .enable_time()
            .build()
            .unwrap();
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("queued-read.db");
        runtime.block_on(async move {
            let store = Conn::open(move || Connection::open(path)).await.unwrap();
            store
                .with_conn(|conn| {
                    conn.execute_batch(
                        "CREATE TABLE sample (value INTEGER NOT NULL);
                         INSERT INTO sample VALUES (42)",
                    )?;
                    Ok::<_, StoreError>(())
                })
                .await
                .unwrap();

            // Saturating this pool distinguishes an admitted, queued closure
            // from a future still waiting for the connection's async mutex.
            let (holder_entered_tx, holder_entered_rx) = tokio::sync::oneshot::channel();
            let (holder_release_tx, holder_release_rx) = mpsc::channel();
            let holder = tokio::task::spawn_blocking(move || {
                let entered = holder_entered_tx.send(());
                let released = holder_release_rx.recv_timeout(RESCUE);
                (entered, released)
            });
            let holder_entered = tokio::time::timeout(RESCUE, holder_entered_rx).await;

            let (read_entered_tx, read_entered_rx) = tokio::sync::oneshot::channel();
            let (read_release_tx, read_release_rx) = mpsc::channel();
            let (read_done_tx, read_done_rx) = tokio::sync::oneshot::channel();
            let read_store = store.clone();
            let (polled_tx, polled_rx) = tokio::sync::oneshot::channel();
            let task = tokio::spawn(async move {
                let operation = move |conn: &mut Connection| {
                    read_entered_tx
                        .send(())
                        .expect("entry receiver stays alive");
                    read_release_rx
                        .recv_timeout(RESCUE)
                        .expect("the read has a finite rescue");
                    if matches!(caller, QueuedReadCaller::DroppedWrite) {
                        conn.execute("UPDATE sample SET value = 43", [])?;
                    }
                    let value = integer(conn, "SELECT value FROM sample");
                    read_done_tx
                        .send(value.as_ref().ok().copied())
                        .expect("completion receiver stays alive");
                    value
                };
                let mut read: std::pin::Pin<
                    Box<dyn Future<Output = Result<i64, StoreError>> + Send + '_>,
                > = if matches!(caller, QueuedReadCaller::DroppedWrite) {
                    Box::pin(read_store.with_conn(operation))
                } else {
                    Box::pin(read_store.with_read(operation))
                };
                let pending =
                    poll_fn(|cx| Poll::Ready(matches!(read.as_mut().poll(cx), Poll::Pending)))
                        .await;
                polled_tx.send(pending).expect("the test awaits admission");
                match caller {
                    QueuedReadCaller::Dropped | QueuedReadCaller::DroppedWrite => None,
                    QueuedReadCaller::Accepted | QueuedReadCaller::Aborted => Some(read.await),
                }
            });
            let queued = tokio::time::timeout(RESCUE, polled_rx).await;
            if matches!(caller, QueuedReadCaller::Aborted) {
                task.abort();
            }
            // Wait for the drop or abort before freeing the blocking thread.
            let mut task = task;
            let cancelled_task = if matches!(caller, QueuedReadCaller::Accepted) {
                None
            } else {
                Some(tokio::time::timeout(RESCUE, &mut task).await)
            };

            // Release every synchronous wait before any assertion, including
            // when setup or cancellation is broken.
            let holder_released = holder_release_tx.send(());
            let entered = tokio::time::timeout(RESCUE, read_entered_rx).await;
            let read_released = read_release_tx.send(());
            let done = tokio::time::timeout(RESCUE, read_done_rx).await;
            let holder_finished = tokio::time::timeout(RESCUE, holder).await;
            let accepted_task = if matches!(caller, QueuedReadCaller::Accepted) {
                Some(tokio::time::timeout(RESCUE, &mut task).await)
            } else {
                None
            };
            let control = tokio::time::timeout(
                RESCUE,
                store.with_conn(|conn| integer(conn, "SELECT value FROM sample")),
            )
            .await;

            assert!(matches!(holder_entered, Ok(Ok(()))));
            assert!(matches!(queued, Ok(Ok(true))), "read was not queued");
            assert!(holder_released.is_ok());
            let (announced, released) = holder_finished.unwrap().unwrap();
            assert!(announced.is_ok());
            assert!(released.is_ok());
            match caller {
                QueuedReadCaller::Dropped | QueuedReadCaller::DroppedWrite => {
                    assert!(matches!(cancelled_task, Some(Ok(Ok(None)))));
                }
                QueuedReadCaller::Aborted => {
                    let lost = cancelled_task.unwrap().unwrap().unwrap_err();
                    assert!(lost.is_cancelled());
                }
                QueuedReadCaller::Accepted => {
                    assert!(matches!(accepted_task, Some(Ok(Ok(Some(Ok(42)))))));
                }
            }
            assert!(entered.is_ok(), "read entry observation timed out");
            assert!(done.is_ok(), "read completion observation timed out");
            let entered = entered.unwrap().is_ok();
            if entered {
                assert!(read_released.is_ok());
            }
            (
                entered,
                done.unwrap().ok().flatten(),
                control.unwrap().unwrap(),
            )
        })
    }

    #[test]
    fn queued_read_cancellation_preserves_a_dropped_generic_write() {
        assert_eq!(
            queued_read_observation(QueuedReadCaller::DroppedWrite),
            (true, Some(43), 43),
        );
    }

    #[tokio::test]
    async fn queued_read_cancellation_explicit_context_releases_a_mutex_waiter() {
        use std::future::{Future, poll_fn};
        use std::task::Poll;

        let store = store_with_table().await;
        let held = store.gate.lock().await;
        let context = ReadContext::default();
        let entered = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&entered);
        let mut read = Box::pin(store.with_read_context(context.clone(), move |_| {
            flag.store(true, Ordering::SeqCst);
            Ok::<_, StoreError>(())
        }));
        let pending = poll_fn(|cx| Poll::Ready(read.as_mut().poll(cx).is_pending())).await;
        context.cancel();
        let outcome = tokio::time::timeout(STILL_WAITING, read).await;
        drop(held);

        assert!(pending, "the accepted read must wait for the mutex");
        assert!(matches!(
            outcome,
            Ok(Err(StoreError::Seam(Fault::ReadCancelled)))
        ));
        assert!(!entered.load(Ordering::SeqCst));
        assert!(store.with_conn(keys).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn queued_read_cancellation_rejects_an_already_cancelled_context() {
        let store = open_in_memory().await;
        let context = ReadContext::default();
        context.cancel();
        let entered = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&entered);
        let outcome = store
            .with_read_context(context, move |_| {
                flag.store(true, Ordering::SeqCst);
                Ok::<_, StoreError>(())
            })
            .await;
        assert!(matches!(
            outcome,
            Err(StoreError::Seam(Fault::ReadCancelled))
        ));
        assert!(!entered.load(Ordering::SeqCst));
    }

    #[test]
    fn queued_read_cancellation_accepts_a_normal_on_disk_read() {
        assert_eq!(
            queued_read_observation(QueuedReadCaller::Accepted),
            (true, Some(42), 42),
        );
    }

    #[test]
    fn queued_read_cancellation_dropped_caller_must_not_enter_after_release() {
        let (entered, value, control) = queued_read_observation(QueuedReadCaller::Dropped);
        assert_eq!(control, 42, "the next ordinary read must work");
        assert!(
            !entered,
            "a dropped queued read entered its blocking closure; value={value:?}"
        );
    }

    #[test]
    fn queued_read_cancellation_aborted_caller_must_not_enter_after_release() {
        let (entered, value, control) = queued_read_observation(QueuedReadCaller::Aborted);
        assert_eq!(control, 42, "the next ordinary read must work");
        assert!(
            !entered,
            "an aborted queued read entered its blocking closure; value={value:?}"
        );
    }

    const RUNNING_READ_SQL: &str = "WITH RECURSIVE numbers(n) AS (
             VALUES(1) UNION ALL SELECT n + 1 FROM numbers WHERE n < 1000000
         ) SELECT sum(running_read_checkpoint(n)) FROM numbers";

    async fn running_read_observation(cancel: bool) {
        use std::future::{Future, poll_fn};
        use std::task::Poll;

        const RESCUE: Duration = Duration::from_secs(5);
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("running-read.db");
        let store = Conn::open(move || Connection::open(path)).await.unwrap();
        let interrupt = store.gate.lock().await.get_interrupt_handle();
        let (checkpoint_tx, checkpoint_rx) = tokio::sync::oneshot::channel();
        let (sql_release_tx, sql_release_rx) = mpsc::channel();
        let (sql_done_tx, sql_done_rx) = tokio::sync::oneshot::channel();
        let (exit_release_tx, exit_release_rx) = mpsc::channel();
        let (disarm_tx, disarm_rx) = mpsc::channel();
        let rescued = Arc::new(AtomicBool::new(false));
        let rescue_flag = Arc::clone(&rescued);
        let rescue_sql = sql_release_tx.clone();
        let rescue_exit = exit_release_tx.clone();
        // This thread does not depend on the runtime or its blocking pool.
        // Its interrupt is cleanup only, never evidence of cancellation.
        let rescue = std::thread::spawn(move || {
            if disarm_rx.recv_timeout(RESCUE).is_err() {
                rescue_flag.store(true, Ordering::SeqCst);
                interrupt.interrupt();
                // A completed worker may already have dropped either rescue receiver.
                let _ = rescue_sql.send(());
                let _ = rescue_exit.send(());
            }
        });
        let context = ReadContext::default();
        let mut read = Box::pin(store.with_read_context(context.clone(), move |conn| {
            let checkpoint_tx = std::sync::Mutex::new(Some(checkpoint_tx));
            conn.create_scalar_function(
                "running_read_checkpoint",
                1,
                rusqlite::functions::FunctionFlags::SQLITE_UTF8,
                move |args| {
                    let n = args.get::<i64>(0)?;
                    if n == 1024 {
                        if let Some(entered) =
                            checkpoint_tx.lock().expect("checkpoint sender").take()
                        {
                            // Failed setup can drop the observer before the rescue runs.
                            let _ = entered.send(());
                        }
                        sql_release_rx.recv_timeout(RESCUE * 2).map_err(|err| {
                            rusqlite::Error::UserFunctionError(Box::new(std::io::Error::other(
                                err.to_string(),
                            )))
                        })?;
                    }
                    Ok(n)
                },
            )?;
            conn.execute_batch("BEGIN")?;
            let result = integer(conn, RUNNING_READ_SQL);
            let interrupted = matches!(
                &result,
                Err(StoreError::Sqlite(rusqlite::Error::SqliteFailure(error, _)))
                    if error.code == rusqlite::ErrorCode::OperationInterrupted
            );
            // The finite rescue must still release a worker if its observer timed out.
            let _ = sql_done_tx.send((result.as_ref().ok().copied(), interrupted));
            // Keep the closure alive after SQLite finishes, so an acknowledgement
            // of SQL alone cannot pass for acknowledgement of worker exit.
            let exit = exit_release_rx.recv_timeout(RESCUE * 2);
            if !cancel {
                conn.execute_batch("ROLLBACK")?;
            }
            exit.map_err(|err| {
                StoreError::Sqlite(rusqlite::Error::UserFunctionError(Box::new(
                    std::io::Error::other(err.to_string()),
                )))
            })?;
            result
        }));
        let admitted = poll_fn(|cx| Poll::Ready(read.as_mut().poll(cx).is_pending())).await;
        let checkpoint = tokio::time::timeout(RESCUE, checkpoint_rx).await;
        if cancel {
            context.cancel();
        }
        let pending_in_sql =
            poll_fn(|cx| Poll::Ready(matches!(read.as_mut().poll(cx), Poll::Pending))).await;
        let sql_released = sql_release_tx.send(());
        let sql_done = tokio::time::timeout(RESCUE, sql_done_rx).await;
        // Do not poll a future twice after an early Ready result.
        let pending_at_exit = if pending_in_sql {
            Some(poll_fn(|cx| Poll::Ready(read.as_mut().poll(cx).is_pending())).await)
        } else {
            None
        };
        let exit_released = exit_release_tx.send(());
        let acknowledgement = if pending_at_exit == Some(true) {
            Some(tokio::time::timeout(RESCUE, &mut read).await)
        } else {
            None
        };
        // Inspect the gate itself: with_conn would repair a stray transaction
        // and hide an acknowledgement that arrived before rollback.
        let autocommit = store.gate.try_lock().map(|conn| conn.is_autocommit());
        let replacement =
            tokio::time::timeout(RESCUE, store.with_conn(|conn| integer(conn, "SELECT 42"))).await;
        // An activated rescue has already dropped its disarm receiver.
        let _ = disarm_tx.send(());
        let rescue_finished = rescue.join();

        // All barriers are released before checking even a failed setup.
        assert!(rescue_finished.is_ok(), "rescue thread panicked");
        assert!(
            !rescued.load(Ordering::SeqCst),
            "rescue activated; no SQL proof"
        );
        assert!(admitted, "read never entered its blocking worker");
        assert!(
            matches!(checkpoint, Ok(Ok(()))),
            "SQL checkpoint not reached"
        );
        assert!(sql_released.is_ok());
        assert!(exit_released.is_ok());
        assert!(
            pending_in_sql,
            "cancellation acknowledged while SQL checkpoint was held"
        );
        assert_eq!(
            pending_at_exit,
            Some(true),
            "acknowledged before worker exit"
        );
        assert!(
            matches!(autocommit, Ok(true)),
            "transaction open after acknowledgement"
        );
        assert!(matches!(replacement, Ok(Ok(42))), "replacement read failed");
        if cancel {
            assert!(
                matches!(sql_done, Ok(Ok((None, true)))),
                "running SQL must return actual OperationInterrupted: {sql_done:?}"
            );
            assert!(matches!(
                acknowledgement,
                Some(Ok(Err(StoreError::Seam(Fault::ReadCancelled))))
            ));
        } else {
            assert!(
                matches!(sql_done, Ok(Ok((Some(500000500000), false)))),
                "accepted SQL must finish the complete aggregate: {sql_done:?}"
            );
            assert!(matches!(acknowledgement, Some(Ok(Ok(500000500000)))));
        }
    }

    #[tokio::test]
    async fn running_read_cancellation_accepts_the_same_finite_sql() {
        running_read_observation(false).await;
    }

    #[tokio::test]
    async fn running_read_cancellation_interrupts_sql_and_waits_for_worker_cleanup() {
        running_read_observation(true).await;
    }

    #[tokio::test]
    async fn cancelled_read_preserves_an_unrelated_error_and_removes_its_handler() {
        let store = open_in_memory().await;
        let context = ReadContext::default();
        let cancel = context.clone();
        let failure = store
            .with_read_context(context, move |conn| {
                conn.execute_batch("BEGIN")?;
                cancel.cancel();
                Err::<(), _>(StoreError::Sqlite(rusqlite::Error::InvalidQuery))
            })
            .await
            .unwrap_err();
        assert!(matches!(
            failure,
            StoreError::Sqlite(rusqlite::Error::InvalidQuery)
        ));
        assert!(store.gate.try_lock().unwrap().is_autocommit());
        let value = store
            .with_conn(|conn| {
                integer(
                    conn,
                    "WITH RECURSIVE n(x) AS (
                VALUES(1) UNION ALL SELECT x + 1 FROM n WHERE x < 10000
            ) SELECT sum(x) FROM n",
                )
            })
            .await
            .unwrap();
        assert_eq!(value, 50005000);
    }

    #[tokio::test]
    async fn cancelled_read_reports_a_refused_rollback_instead_of_clean_cancellation() {
        use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};

        let store = open_in_memory().await;
        let context = ReadContext::default();
        let cancel = context.clone();
        let failure = store
            .with_read_context(context, move |conn| {
                conn.execute_batch("BEGIN")?;
                conn.authorizer(Some(|action: AuthContext<'_>| {
                    if matches!(
                        action.action,
                        AuthAction::Transaction {
                            operation: TransactionOperation::Rollback,
                        }
                    ) {
                        Authorization::Deny
                    } else {
                        Authorization::Allow
                    }
                }))?;
                cancel.cancel();
                Ok::<_, StoreError>(())
            })
            .await
            .unwrap_err();
        assert!(matches!(failure, StoreError::Seam(Fault::Driver(_))));
        let conn = store.gate.lock().await;
        assert!(!conn.is_autocommit());
        conn.authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
            .unwrap();
        conn.execute_batch("ROLLBACK").unwrap();
    }

    #[tokio::test]
    async fn success_reported_over_an_open_transaction_is_refused_and_rolled_back() {
        let store = store_with_table().await;
        let err = store
            .with_conn(|conn| {
                conn.execute_batch("BEGIN IMMEDIATE; INSERT INTO t (k) VALUES ('unfinished')")?;
                Ok::<_, StoreError>(())
            })
            .await
            .unwrap_err();
        assert!(
            matches!(err, StoreError::Seam(Fault::TransactionLeftOpen)),
            "{err:?}"
        );

        store.with_conn(|conn| insert(conn, "next")).await.unwrap();
        let stored = store.with_conn(keys).await.unwrap();
        assert_eq!(stored, vec!["next".to_string()]);
    }

    #[tokio::test]
    async fn a_failed_operation_reports_its_own_error_and_leaves_no_transaction() {
        let store = store_with_table().await;
        let err = store
            .with_conn(|conn| {
                conn.execute_batch("BEGIN IMMEDIATE; INSERT INTO t (k) VALUES ('doomed')")?;
                insert(conn, "doomed")
            })
            .await
            .unwrap_err();
        // SQLITE_CONSTRAINT_PRIMARYKEY, from the operation's own statement.
        assert!(matches!(err, StoreError::Sqlite(_)), "{err:?}");
        assert_eq!(code(&err), Some(1555), "{err:?}");

        store.with_conn(|conn| insert(conn, "next")).await.unwrap();
        let stored = store.with_conn(keys).await.unwrap();
        assert_eq!(stored, vec!["next".to_string()]);
    }

    /// Only a rollback that failed hands a connection on inside a transaction,
    /// so the test builds that connection itself.
    #[tokio::test]
    async fn a_transaction_still_open_when_an_operation_begins_is_ended_before_it_runs() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE t (k TEXT PRIMARY KEY);
             BEGIN IMMEDIATE; INSERT INTO t (k) VALUES ('stray')",
        )
        .unwrap();
        let store = Conn {
            gate: Arc::new(Mutex::new(conn)),
            timing: Arc::new(OperationTiming::default()),
        };

        store.with_conn(|conn| insert(conn, "next")).await.unwrap();
        let stored = store.with_conn(keys).await.unwrap();
        assert_eq!(stored, vec!["next".to_string()]);
    }

    /// SQLite refuses every new statement, ROLLBACK included, while an
    /// interrupt is pending, and an interrupt stays pending for as long as a
    /// statement is unfinished. A read that is never finished therefore makes
    /// both the rollback on exit and the one on entry fail.
    #[tokio::test]
    async fn an_operation_is_refused_while_a_stray_transaction_cannot_be_ended() {
        let store = store_with_table().await;
        // SQLITE_INTERRUPT.
        let interrupted = Some(9);

        let stuck = store
            .with_conn(|conn| {
                conn.execute_batch("BEGIN IMMEDIATE; INSERT INTO t (k) VALUES ('stray')")?;
                let mut reading = conn.prepare("SELECT k FROM t")?;
                let mut rows = reading.query([])?;
                rows.next()?.expect("the table holds a row");
                std::mem::forget(rows);
                std::mem::forget(reading);
                conn.get_interrupt_handle().interrupt();
                Ok::<_, StoreError>(())
            })
            .await
            .unwrap_err();
        assert!(
            matches!(stuck, StoreError::Seam(Fault::Driver(_))),
            "{stuck:?}"
        );
        assert_eq!(code(&stuck), interrupted);

        let ran = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&ran);
        let refused = store
            .with_conn(move |_| {
                flag.store(true, Ordering::SeqCst);
                Ok::<_, StoreError>(())
            })
            .await
            .unwrap_err();
        assert!(
            matches!(refused, StoreError::Seam(Fault::Driver(_))),
            "{refused:?}"
        );
        assert_eq!(code(&refused), interrupted);
        assert!(!ran.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn a_committed_transaction_inside_one_operation_is_stored() {
        let store = store_with_table().await;
        store
            .with_conn(|conn| {
                let tx = conn.transaction()?;
                tx.execute("INSERT INTO t (k) VALUES ('kept')", [])?;
                tx.commit()?;
                Ok::<_, StoreError>(())
            })
            .await
            .unwrap();
        let stored = store.with_conn(keys).await.unwrap();
        assert_eq!(stored, vec!["kept".to_string()]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_panicking_operation_unwinds_into_its_caller_and_frees_a_clean_connection() {
        let store = store_with_table().await;
        let caller = {
            let store = store.clone();
            tokio::spawn(async move {
                store
                    .with_conn(|conn| -> Result<(), StoreError> {
                        conn.execute_batch("BEGIN IMMEDIATE; INSERT INTO t (k) VALUES ('doomed')")?;
                        panic!("operation bug");
                    })
                    .await
            })
        };
        let lost = caller.await.unwrap_err();
        assert!(lost.is_panic());
        assert_eq!(
            lost.into_panic().downcast_ref::<&str>(),
            Some(&"operation bug")
        );

        store.with_conn(|conn| insert(conn, "next")).await.unwrap();
        let stored = store.with_conn(keys).await.unwrap();
        assert_eq!(stored, vec!["next".to_string()]);
    }

    /// A runtime's handle outlives the runtime, so a caller can still ask for
    /// an operation after the blocking pool is gone.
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
        assert!(
            matches!(err, StoreError::Seam(Fault::OperationNeverRan)),
            "{err:?}"
        );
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

    /// A rival handle on the same file stands in for another process: a new
    /// connection waits on its lock not at all, and takes the write once the
    /// rival is done.
    #[tokio::test]
    async fn a_rival_holding_the_write_lock_refuses_at_once_and_a_later_try_succeeds() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("shared.db");
        let store = {
            let path = path.clone();
            Conn::open(move || Connection::open(path)).await.unwrap()
        };
        store.with_conn(create_table).await.unwrap();

        let rival = Connection::open(&path).unwrap();
        rival
            .execute_batch("BEGIN IMMEDIATE; INSERT INTO t (k) VALUES ('rival')")
            .unwrap();

        let refused = store
            .with_conn(|conn| insert(conn, "ours"))
            .await
            .unwrap_err();
        // SQLITE_BUSY, from the operation's own statement.
        assert!(matches!(refused, StoreError::Sqlite(_)), "{refused:?}");
        assert_eq!(code(&refused), Some(5));

        rival.execute_batch("COMMIT").unwrap();
        store.with_conn(|conn| insert(conn, "ours")).await.unwrap();
        let stored = store.with_conn(keys).await.unwrap();
        assert_eq!(stored, vec!["ours".to_string(), "rival".to_string()]);
    }
}
