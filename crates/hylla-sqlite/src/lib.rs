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
//!    is still open when the closure returns is rolled back. [`Conn::with_conn`]
//!    refuses success over it; outcome-preserving operations report the cleanup
//!    fault separately so an earlier committed write is not replayed.
//! 4. Dropping a caller before its turn runs nothing. Dropping it after its
//!    turn began lets the closure finish and only then frees the connection,
//!    so cancellation never leaves half an operation behind.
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
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use admission::{AdmissionError, OperationPermit, RootAdmission};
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

    /// The explicit data root refused this operation before SQLite ran.
    #[error(transparent)]
    Admission(#[from] AdmissionError),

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

    /// Without a driver-reported identity, association cannot be checked safely.
    #[error("SQLite did not expose the database file identity")]
    DatabaseIdentityUnavailable,

    /// File association must use a real canonical path, not a guessed filename.
    #[error("could not resolve the SQLite database file identity: {0}")]
    DatabaseIdentityIo(#[source] std::io::Error),
}

/// A token comparable only on the same connection or its clones.
/// External commits and local row writes invalidate separate counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangeToken {
    data_version: i64,
    total_changes: u64,
}

/// Sample inside the caller's connection turn and retry/fencing policy.
/// Keep the observation only after its dependent reads or repairs succeed.
///
/// # Errors
/// Returns the driver's error if the data-version query fails.
pub fn change_token(conn: &Connection) -> rusqlite::Result<ChangeToken> {
    Ok(ChangeToken {
        data_version: conn.pragma_query_value(None, "data_version", |row| row.get(0))?,
        total_changes: conn.total_changes(),
    })
}

/// One store's connection. Clones share the connection and its turn order.
#[derive(Clone)]
pub struct Conn {
    gate: Arc<Mutex<Connection>>,
    timing: Arc<OperationTiming>,
    canonical_file: Option<Arc<std::path::PathBuf>>,
    admission: Option<AdmissionBinding>,
}

#[derive(Clone)]
struct AdmissionBinding {
    root: RootAdmission,
    wait: Duration,
    retry: Duration,
}

impl AdmissionBinding {
    async fn permit(&self, supplied: Option<&OperationPermit>) -> Result<OperationPermit, Fault> {
        Ok(match supplied {
            Some(permit) => self.root.nested(permit)?,
            None => self.root.operation(self.wait, self.retry).await?,
        })
    }
}

/// Admission failures stay separate from existing single-connection faults.
#[derive(Debug, thiserror::Error)]
pub enum PairError<E> {
    #[error("a paired database operation requires two distinct connections")]
    SameConnection,
    #[error(transparent)]
    Operation(E),
}

impl<E: From<Fault>> From<Fault> for PairError<E> {
    fn from(fault: Fault) -> Self {
        Self::Operation(E::from(fault))
    }
}

/// A successful closure and the independent cleanup of its connection.
///
/// Success does not imply a commit: the closure owns that decision. A caller
/// that committed must keep `value` even if cleanup failed, rather than replay
/// a write that is already durable.
#[derive(Debug)]
pub struct ConnOutcome<T> {
    pub value: T,
    pub cleanup: Result<(), Fault>,
}

/// A successful paired closure and the independent cleanup of each connection.
///
/// Success does not imply a commit: the closure owns that decision. A caller
/// that committed must keep `value` even if cleanup failed, rather than replay
/// a write that is already durable. Entries follow the caller's gate order.
#[derive(Debug)]
pub struct PairOutcome<T> {
    pub value: T,
    pub cleanup: [Result<(), Fault>; 2],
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

    /// Opens an unbound compatibility connection on the blocking pool.
    ///
    /// This does not participate in root admission. Use [`Self::open_admitted`]
    /// when a root copy must drain this connection's operations.
    ///
    /// `open` is where a store registers what belongs to the connection rather
    /// than the file, such as a scalar function.
    ///
    /// # Errors
    /// [`Fault::Driver`] if SQLite refuses the open;
    /// [`Fault::DatabaseIdentityUnavailable`] or [`Fault::DatabaseIdentityIo`]
    /// if its file identity cannot be established;
    /// [`Fault::OperationNeverRan`] if the runtime shut down first.
    pub async fn open<F>(open: F) -> Result<Self, Fault>
    where
        F: FnOnce() -> rusqlite::Result<Connection> + Send + 'static,
    {
        Self::open_inner(None, None, open).await
    }

    /// Opens under the declared root and binds later turns to its admission budget.
    ///
    /// The root is explicit because a corpus path may be outside the data root.
    /// A supplied logical-operation token bypasses the turnstile only for that root.
    /// An idle handle retains no operation permit.
    ///
    /// # Errors
    /// [`Fault::Admission`] if admission fails or the supplied token belongs to
    /// another root; otherwise the same failures as [`Self::open`].
    pub async fn open_admitted<F>(
        root: RootAdmission,
        wait: Duration,
        retry: Duration,
        permit: Option<&OperationPermit>,
        open: F,
    ) -> Result<Self, Fault>
    where
        F: FnOnce() -> rusqlite::Result<Connection> + Send + 'static,
    {
        let binding = AdmissionBinding { root, wait, retry };
        let permit = binding.permit(permit).await?;
        Self::open_inner(Some(binding), Some(permit), open).await
    }

    async fn open_inner<F>(
        admission: Option<AdmissionBinding>,
        permit: Option<OperationPermit>,
        open: F,
    ) -> Result<Self, Fault>
    where
        F: FnOnce() -> rusqlite::Result<Connection> + Send + 'static,
    {
        let conn = join(tokio::task::spawn_blocking(move || {
            // Cancellation must not release admission while the opener still runs.
            let _permit = permit;
            let conn = open()?;
            // The driver gives every new connection a lock wait of its own
            // choosing. A store waits only as long as its host DECLARED, so an
            // undeclared one must not wait at all.
            conn.busy_timeout(Duration::ZERO)?;
            let canonical_file = match conn.path() {
                Some("") => None,
                Some(path) => Some(Arc::new(
                    std::fs::canonicalize(path).map_err(Fault::DatabaseIdentityIo)?,
                )),
                None => return Err(Fault::DatabaseIdentityUnavailable),
            };
            Ok::<_, Fault>((conn, canonical_file))
        }))
        .await?;
        Ok(Self {
            gate: Arc::new(Mutex::new(conn.0)),
            timing: Arc::new(OperationTiming::default()),
            canonical_file: conn.1,
            admission,
        })
    }

    /// The real database file recorded at open, absent for memory or temporary stores.
    #[must_use]
    pub fn canonical_file(&self) -> Option<&std::path::Path> {
        self.canonical_file
            .as_deref()
            .map(std::path::PathBuf::as_path)
    }

    /// File-backed handles share a source by canonical path; anonymous stores
    /// share a source only when they share the same connection gate.
    #[must_use]
    pub fn same_source(&self, other: &Self) -> bool {
        match (self.canonical_file(), other.canonical_file()) {
            (Some(left), Some(right)) => left == right,
            (None, None) => Arc::ptr_eq(&self.gate, &other.gate),
            _ => false,
        }
    }

    /// Holds both gates for one synchronous operation, in caller-specified order.
    ///
    /// Every participant must use the same order (for example settings, then
    /// work). This does not make commits to two database files atomic.
    /// Transactions must end inside the closure. Cleanup faults accompany a
    /// successful value so a durable write cannot be mistaken for a refusal.
    ///
    /// # Errors
    /// Refuses a shared gate before waiting. Entry cleanup and runtime faults
    /// prevent execution; otherwise the closure's own error takes precedence.
    ///
    /// # Panics
    /// Resumes the closure's panic after attempting cleanup on both connections.
    pub async fn with_pair<T, E, F>(
        &self,
        second: &Self,
        operation: F,
    ) -> Result<PairOutcome<T>, PairError<E>>
    where
        F: FnOnce(&mut Connection, &mut Connection) -> Result<T, E> + Send + 'static,
        T: Send + 'static,
        E: From<Fault> + Send + 'static,
    {
        if Arc::ptr_eq(&self.gate, &second.gate) {
            return Err(PairError::SameConnection);
        }
        let started = std::time::Instant::now();
        let mut first = Arc::clone(&self.gate).lock_owned().await;
        self.timing
            .gate_ns
            .fetch_add(elapsed_ns(started), Ordering::Relaxed);
        let started = std::time::Instant::now();
        let mut second_conn = Arc::clone(&second.gate).lock_owned().await;
        second
            .timing
            .gate_ns
            .fetch_add(elapsed_ns(started), Ordering::Relaxed);
        let timings = [Arc::clone(&self.timing), Arc::clone(&second.timing)];
        let queued = std::time::Instant::now();
        join(tokio::task::spawn_blocking(move || {
            for timing in &timings {
                timing
                    .queue_ns
                    .fetch_add(elapsed_ns(queued), Ordering::Relaxed);
            }
            // Both checks run even if one fails, so neither connection inherits
            // a transaction merely because the other connection was unusable.
            let first_entry = end_stray_transaction(&first);
            let second_entry = end_stray_transaction(&second_conn);
            first_entry?;
            second_entry?;
            let started = std::time::Instant::now();
            let outcome =
                catch_unwind(AssertUnwindSafe(|| operation(&mut first, &mut second_conn)));
            for timing in &timings {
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
            }
            let cleanup = [pair_cleanup(&first), pair_cleanup(&second_conn)];
            match outcome {
                Err(panic) => resume_unwind(panic),
                Ok(Err(failure)) => Err(PairError::Operation(failure)),
                Ok(Ok(value)) => Ok(PairOutcome { value, cleanup }),
            }
        }))
        .await
    }

    /// Runs one operation, preserving its successful value beside cleanup faults.
    ///
    /// A transaction must begin and end inside `operation`. A cleanup fault
    /// does not undo an earlier commit and must not be treated as a refusal
    /// of that commit. An open transaction is rolled back when possible.
    ///
    /// # Errors
    /// Entry cleanup and runtime faults prevent execution; otherwise the
    /// operation's own error takes precedence over cleanup faults.
    ///
    /// # Panics
    /// Resumes the operation's panic after attempting cleanup.
    pub async fn with_conn_outcome<T, E, F>(&self, operation: F) -> Result<ConnOutcome<T>, E>
    where
        F: FnOnce(&mut Connection) -> Result<T, E> + Send + 'static,
        T: Send + 'static,
        E: From<Fault> + Send + 'static,
    {
        let started = std::time::Instant::now();
        let mut conn = Arc::clone(&self.gate).lock_owned().await;
        self.timing
            .gate_ns
            .fetch_add(elapsed_ns(started), Ordering::Relaxed);
        let queued = std::time::Instant::now();
        let timing = Arc::clone(&self.timing);
        join(tokio::task::spawn_blocking(move || {
            timing
                .queue_ns
                .fetch_add(elapsed_ns(queued), Ordering::Relaxed);
            end_stray_transaction(&conn)?;
            let started = std::time::Instant::now();
            let outcome = catch_unwind(AssertUnwindSafe(|| operation(&mut conn)));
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
            let cleanup = pair_cleanup(&conn);
            match outcome {
                Err(panic) => resume_unwind(panic),
                Ok(Err(failure)) => Err(failure),
                Ok(Ok(value)) => Ok(ConnOutcome { value, cleanup }),
            }
        }))
        .await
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
        let permit = match &self.admission {
            Some(binding) => Some(binding.permit(None).await.map_err(E::from)?),
            None => None,
        };
        self.with_conn_inner(permit, operation).await
    }

    /// Runs nested work with an accepted token, without re-entering admission.
    ///
    /// # Errors
    /// [`Fault::Admission`] with [`AdmissionError::WrongRoot`] if this handle
    /// is unbound or the token belongs to another root; otherwise the same
    /// failures as [`Self::with_conn`].
    ///
    /// # Panics
    /// Resumes a panic raised inside `operation`.
    pub async fn with_conn_admitted<T, E, F>(
        &self,
        permit: &OperationPermit,
        operation: F,
    ) -> Result<T, E>
    where
        F: FnOnce(&mut Connection) -> Result<T, E> + Send + 'static,
        T: Send + 'static,
        E: From<Fault> + Send + 'static,
    {
        let binding = self
            .admission
            .as_ref()
            .ok_or_else(|| E::from(Fault::Admission(AdmissionError::WrongRoot)))?;
        let permit = binding.permit(Some(permit)).await.map_err(E::from)?;
        self.with_conn_inner(Some(permit), operation).await
    }

    async fn with_conn_inner<T, E, F>(
        &self,
        permit: Option<OperationPermit>,
        operation: F,
    ) -> Result<T, E>
    where
        F: FnOnce(&mut Connection) -> Result<T, E> + Send + 'static,
        T: Send + 'static,
        E: From<Fault> + Send + 'static,
    {
        let started = std::time::Instant::now();
        let mut conn = Arc::clone(&self.gate).lock_owned().await;
        self.timing
            .gate_ns
            .fetch_add(elapsed_ns(started), Ordering::Relaxed);
        let queued = std::time::Instant::now();
        let timing = Arc::clone(&self.timing);
        join(tokio::task::spawn_blocking(move || {
            // The blocking owner must cover rollback even if its waiter is dropped.
            let _permit = permit;
            timing
                .queue_ns
                .fetch_add(elapsed_ns(queued), Ordering::Relaxed);
            end_stray_transaction(&conn)?;
            let started = std::time::Instant::now();
            let outcome = catch_unwind(AssertUnwindSafe(|| operation(&mut conn)));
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
            let stray = end_stray_transaction(&conn);
            match outcome {
                // The operation's own panic or failure is the cause to report.
                // A rollback that failed beside it leaves the transaction open;
                // the check on entry retries it, and refuses the next operation
                // if it fails again.
                Err(panic) => resume_unwind(panic),
                Ok(Err(failure)) => Err(failure),
                Ok(Ok(value)) => {
                    if stray? {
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
        let canonical_file = match conn.path() {
            Some("") => None,
            Some(path) => Some(Arc::new(
                std::fs::canonicalize(path).expect("raw fixture database path must resolve"),
            )),
            None => panic!("raw fixture database identity is unavailable"),
        };
        Self {
            gate: Arc::new(Mutex::new(conn)),
            timing: Arc::new(OperationTiming::default()),
            canonical_file,
            admission: None,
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

fn pair_cleanup(conn: &Connection) -> Result<(), Fault> {
    if end_stray_transaction(conn)? {
        Err(Fault::TransactionLeftOpen)
    } else {
        Ok(())
    }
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
mod outcome_tests;

#[cfg(test)]
mod paired_tests;

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::mpsc;

    use tempfile::TempDir;

    use super::*;

    #[tokio::test]
    async fn change_token_detects_external_and_clone_writes() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("tokens.db");
        let first_path = path.clone();
        let first = Conn::open(move || {
            let conn = Connection::open(first_path)?;
            conn.execute_batch("CREATE TABLE values_for_token(value TEXT)")?;
            Ok(conn)
        })
        .await
        .unwrap();
        let second = Conn::open(move || Connection::open(path)).await.unwrap();
        let before = first
            .with_conn(|conn| change_token(conn).map_err(Fault::from))
            .await
            .unwrap();
        assert_eq!(
            before,
            first
                .with_conn(|conn| change_token(conn).map_err(Fault::from))
                .await
                .unwrap()
        );
        second
            .with_conn(|conn| {
                conn.execute("INSERT INTO values_for_token VALUES('external')", [])?;
                Ok::<_, Fault>(())
            })
            .await
            .unwrap();
        let external = first
            .with_conn(|conn| change_token(conn).map_err(Fault::from))
            .await
            .unwrap();
        assert_ne!(before, external);
        let clone = first.clone();
        clone
            .with_conn(|conn| {
                conn.execute("INSERT INTO values_for_token VALUES('local')", [])?;
                Ok::<_, Fault>(())
            })
            .await
            .unwrap();
        let local = first
            .with_conn(|conn| change_token(conn).map_err(Fault::from))
            .await
            .unwrap();
        assert_eq!(external.data_version, local.data_version);
        assert_ne!(external.total_changes, local.total_changes);
        assert_eq!(
            local,
            clone
                .with_conn(|conn| change_token(conn).map_err(Fault::from))
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn database_source_uses_canonical_file_or_shared_memory_gate() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("settings.db");
        let first_path = path.clone();
        let first = Conn::open(move || Connection::open(first_path))
            .await
            .unwrap();
        let second = Conn::open(move || Connection::open(path)).await.unwrap();
        let other_path = dir.path().join("other.db");
        let other = Conn::open(move || Connection::open(other_path))
            .await
            .unwrap();
        assert!(first.same_source(&second));
        assert!(!first.same_source(&other));
        assert_eq!(
            first.canonical_file(),
            Some(
                dir.path()
                    .join("settings.db")
                    .canonicalize()
                    .unwrap()
                    .as_path()
            )
        );

        let memory = Conn::open(Connection::open_in_memory).await.unwrap();
        let distinct = Conn::open(Connection::open_in_memory).await.unwrap();
        assert_eq!(memory.canonical_file(), None);
        assert!(memory.same_source(&memory.clone()));
        assert!(!memory.same_source(&distinct));
        assert!(!memory.same_source(&first));
    }

    /// A store's error, as the seam sees one: its own failures, and the
    /// seam's faults arriving through `From`.
    #[derive(Debug)]
    enum StoreError {
        Sqlite(rusqlite::Error),
        Seam(Fault),
    }

    impl From<rusqlite::Error> for StoreError {
        fn from(source: rusqlite::Error) -> Self {
            Self::Sqlite(source)
        }
    }

    impl From<Fault> for StoreError {
        fn from(fault: Fault) -> Self {
            Self::Seam(fault)
        }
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
        assert_eq!(version, "3.54.1");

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
            canonical_file: None,
            admission: None,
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
