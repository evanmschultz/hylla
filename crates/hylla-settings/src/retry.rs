//! The `settings.db` write boundary's ONE busy/locked retry contract.
//!
//! Lives here, not beside any single repo, because writes in this crate race
//! the same file: SQLite admits one writer, so an independent handle — another
//! process, another `SettingsDb` — can hold the write lock while our autocommit
//! statement runs. Two rival retry policies over one database would be worse
//! than none, so the bound, the classifier, the backoff and the executor are
//! defined exactly once and imported by the write modules that use them.
//!
//! The exported shapes differ only in what the statement answers and in WHERE
//! it waits. A statement on its own turn (an affected-rows execute, a
//! row-returning query) waits between attempts as a task, with the connection
//! free for the handle's other callers. A statement inside a transaction (its
//! BEGIN, its COMMIT, a write between them) cannot leave its turn, so it waits
//! on the turn's own thread. Both run [`after_refusal`], the one place the
//! budget is decided. The begin belongs here because an `IMMEDIATE`
//! acquisition takes the write lock and therefore CONTENDS exactly as a write
//! does — acquiring outside the budget would report a busy file as a server
//! fault.
//!
//! Nothing here can make a module import it. The table in `budgeted_writes`
//! below is the set this test DRIVES, not the set the executor covers — a
//! budgeted fn may be absent from it, and a bare-execute fn is invisible to it,
//! so a missing row is a reviewer's job, never a failing one.

use std::{future::Future, num::NonZeroU32, time::Duration};

use hylla_config::{ConfigError, StorageWriteContention, storage_write::MAX_ATTEMPTS_KEY};

use crate::SettingsError;
use crate::db::{self, Row, Rows, Transaction, TransactionBehavior};
use crate::error::SqliteCode;

/// Attempt ceiling for one atomic autocommit statement.
///
/// The figure is the storage-boundary rule — "a bounded
/// eight-execution budget, then fails loud" — not a number chosen here.
///
/// Bounded so a genuinely stuck lock stays a LOUD failure; an unbounded loop
/// would convert a visible error into a hang.
pub(crate) const LOCK_RETRY_MAX_ATTEMPTS: u32 = 8;

/// True only for SQLite's busy/locked family, read off the PRIMARY code so every
/// extended form (`SQLITE_BUSY_SNAPSHOT`, `SQLITE_LOCKED_SHAREDCACHE`, …)
/// classifies with its family. Everything else — constraint, corruption,
/// misuse, a failure carrying no code — must surface unretried.
fn is_busy_or_locked(code: Option<SqliteCode>) -> bool {
    code.is_some_and(|code| matches!(code.primary, 5 | 6))
}

/// [`is_busy_or_locked`] over a raw driver error, for tests that hold a real
/// lock through the driver directly.
#[cfg(test)]
pub(crate) fn is_retryable_lock(error: &db::Error) -> bool {
    is_busy_or_locked(SqliteCode::of(error))
}

/// Capped exponential delay after `retry_number`.
///
/// Separated from the sleep so a test can derive the budget's total wall time
/// from the SAME expression the executor waits on: a test re-deriving it by
/// hand is a second copy of the policy, and the two drift the moment either
/// moves.
fn backoff_delay_ms(retry_number: u32) -> u64 {
    1_u64 << retry_number.saturating_sub(1).min(4)
}

/// THE BUDGET: what a statement refused on `attempt` does next. `Ok` is the
/// wait before a fresh attempt; `Err` is what the caller is told instead.
///
/// Only a rival's lock is retried. Every other failure is deterministic, so a
/// retry repeats it. Admission faults retain their typed source; driver faults
/// surface as [`SettingsError::Backend`].
///
/// A failure cannot arrive carrying a non-error code (`SQLITE_OK`,
/// `SQLITE_ROW`, `SQLITE_DONE`): the driver builds a failed call's error from
/// the code that call returned, and no other statement can run on the
/// connection between the call and its error, because a turn runs alone. So no
/// class of "unknown, try again" exists here; one built by hand is
/// deterministic like any other. Executed, not assumed:
/// `a_writer_refused_beside_same_handle_readers_always_names_the_lock`.
///
/// Exhaustion is [`SettingsError::LockRetryExhausted`], not the raw driver
/// error: a caller — and every transport above it — must be able to tell an
/// exhausted contention budget from a server fault, and `Backend` is the
/// variant reserved for the latter.
fn after_refusal(attempt: u32, error: db::Error) -> Result<Duration, SettingsError> {
    let code = SqliteCode::of(&error);
    let Some(code) = code.filter(|code| is_busy_or_locked(Some(*code))) else {
        return Err(SettingsError::from_fault(error));
    };
    if attempt >= LOCK_RETRY_MAX_ATTEMPTS {
        return Err(SettingsError::LockRetryExhausted {
            attempts: attempt,
            primary_code: code.primary,
        });
    }
    Ok(Duration::from_millis(backoff_delay_ms(attempt)))
}

/// Runs `execute` until it succeeds, fails unretryably, or exhausts
/// [`LOCK_RETRY_MAX_ATTEMPTS`]; `on_retry` observes each retry decision.
///
/// `execute` MUST be one atomic statement: this re-runs it whole, so a
/// multi-statement caller would replay partial work.
pub(crate) async fn execute_with_lock_retry<Execute, ExecuteFuture, OnRetry, RetryFuture>(
    execute: Execute,
    on_retry: OnRetry,
) -> Result<u64, SettingsError>
where
    Execute: FnMut() -> ExecuteFuture,
    ExecuteFuture: Future<Output = Result<u64, db::Error>>,
    OnRetry: FnMut(u32) -> RetryFuture,
    RetryFuture: Future<Output = ()>,
{
    run_with_lock_retry(execute, on_retry).await
}

/// [`execute_with_lock_retry`]'s row-RETURNING shape, for a statement issued
/// through `query` — an `UPDATE ... RETURNING` writes and therefore contends,
/// but answers rows rather than an affected count, which the `u64` shape cannot
/// carry. Same cap, same classifier, same exhaustion variant: a caller must not
/// have to know which shape a write used to tell contention from a fault.
///
/// EVERY STEP is inside the budget: a query on its own turn is stepped to its
/// end before its rows leave the turn, so a refusal at any step — the first,
/// or the commit an autocommit write makes on its last — fails the attempt
/// whole, with no row handed out, and the fresh attempt replays nothing a
/// caller already took.
///
/// One row is the whole answer: every PRODUCTION caller issues a statement keyed
/// on a primary key, so a second row cannot exist to be dropped here.
///
/// No `budgeted_writes` row drives this shape, so that table says nothing about
/// what happens here under contention — and an argument about which caller can
/// reach a held lock goes stale the moment a caller is added. Execution settles
/// it instead, from tests that ENTER this executor:
/// `query_first_row_lock_retry_exhausts_the_cap_on_a_real_returning_update`
/// contends a real held lock to exhaustion, and
/// `query_first_row_lock_retry_returns_the_row_once_a_real_lock_clears` gets the
/// row back when that lock clears inside the budget.
///
/// `trust_acquire_first_write_exhausts_the_shared_cap_under_a_held_lock` is not
/// evidence for this shape. The cap is SHARED, so under a held lock the caller's
/// FIRST budgeted statement exhausts it and propagates; control never reaches
/// this executor.
pub(crate) async fn query_first_row_with_lock_retry<Query, QueryFuture, OnRetry, RetryFuture>(
    query: Query,
    on_retry: OnRetry,
) -> Result<Option<Row>, SettingsError>
where
    Query: FnMut() -> QueryFuture,
    QueryFuture: Future<Output = Result<Rows, db::Error>>,
    OnRetry: FnMut(u32) -> RetryFuture,
    RetryFuture: Future<Output = ()>,
{
    query_first_row_with_lock_retry_observed(query, on_retry, None).await
}

/// Row-returning retry with an explicit handle-owned counter.
pub(crate) async fn query_first_row_with_lock_retry_observed<
    Query,
    QueryFuture,
    OnRetry,
    RetryFuture,
>(
    mut query: Query,
    on_retry: OnRetry,
    counters: Option<&hylla_sqlite::contention::RetryCounters>,
) -> Result<Option<Row>, SettingsError>
where
    Query: FnMut() -> QueryFuture,
    QueryFuture: Future<Output = Result<Rows, db::Error>>,
    OnRetry: FnMut(u32) -> RetryFuture,
    RetryFuture: Future<Output = ()>,
{
    run_with_lock_retry_observed(
        || {
            let issued = query();
            async move { Ok(issued.await?.next()) }
        },
        on_retry,
        counters,
    )
    .await
}

/// The shape for a write whose caller decides by HOW MANY rows it changed: the
/// statement carries `RETURNING`, and the answer is the rows it returned.
///
/// The count [`execute_with_lock_retry`] answers is the CONNECTION's change
/// counter, which still holds an earlier write's count after a statement that
/// is not an INSERT, UPDATE or DELETE. The rows a statement returns are its
/// own.
pub(crate) async fn count_returned_with_lock_retry<Query, QueryFuture, OnRetry, RetryFuture>(
    query: Query,
    on_retry: OnRetry,
) -> Result<u64, SettingsError>
where
    Query: FnMut() -> QueryFuture,
    QueryFuture: Future<Output = Result<Rows, db::Error>>,
    OnRetry: FnMut(u32) -> RetryFuture,
    RetryFuture: Future<Output = ()>,
{
    count_returned_with_lock_retry_observed(query, on_retry, None).await
}

/// Count-returning retry with an explicit handle-owned counter.
pub(crate) async fn count_returned_with_lock_retry_observed<
    Query,
    QueryFuture,
    OnRetry,
    RetryFuture,
>(
    mut query: Query,
    on_retry: OnRetry,
    counters: Option<&hylla_sqlite::contention::RetryCounters>,
) -> Result<u64, SettingsError>
where
    Query: FnMut() -> QueryFuture,
    QueryFuture: Future<Output = Result<Rows, db::Error>>,
    OnRetry: FnMut(u32) -> RetryFuture,
    RetryFuture: Future<Output = ()>,
{
    run_with_lock_retry_observed(
        || {
            let issued = query();
            async move { Ok(issued.await?.len() as u64) }
        },
        on_retry,
        counters,
    )
    .await
}

/// The LIST shape: answers every row the statement produced, for a read whose
/// answer is more rows than the single-row shape can carry.
///
/// A READ can contend too. `settings.db` runs in WAL, where a writer never
/// refuses a reader, but a rival in exclusive locking mode, WAL recovery, the
/// last connection's close and a file still on the rollback journal (a rival's
/// `EXCLUSIVE`) all refuse readers with the same busy/locked family a writer
/// meets, so a list that skipped this budget would report a lock that clears as
/// [`SettingsError::Backend`] — the variant reserved for server faults, which a
/// transport above answers as a fault rather than as contention.
pub(crate) async fn query_rows_with_lock_retry<Query, QueryFuture, OnRetry, RetryFuture>(
    query: Query,
    on_retry: OnRetry,
) -> Result<Rows, SettingsError>
where
    Query: FnMut() -> QueryFuture,
    QueryFuture: Future<Output = Result<Rows, db::Error>>,
    OnRetry: FnMut(u32) -> RetryFuture,
    RetryFuture: Future<Output = ()>,
{
    run_with_lock_retry(query, on_retry).await
}

/// The ONE retry loop for a statement on its own turn, generic over what the
/// statement answers.
///
/// Generic rather than duplicated per shape: two copies would be two policies
/// the moment one is edited, and the cap, the classifier and the exhaustion
/// variant are the contract — not the return type.
///
/// Yields before it sleeps, so a same-runtime lock holder can make progress: a
/// pure spin would starve the very writer this waits on.
async fn run_with_lock_retry<Answer, Run, RunFuture, OnRetry, RetryFuture>(
    run: Run,
    on_retry: OnRetry,
) -> Result<Answer, SettingsError>
where
    Run: FnMut() -> RunFuture,
    RunFuture: Future<Output = Result<Answer, db::Error>>,
    OnRetry: FnMut(u32) -> RetryFuture,
    RetryFuture: Future<Output = ()>,
{
    run_with_lock_retry_observed(run, on_retry, None).await
}

/// Explicit observation of this statement's retries, not SQLite busy-handler waits.
/// The caller must pass a handle-owned counter; no process-wide sample is kept.
pub(crate) async fn run_with_lock_retry_observed<Answer, Run, RunFuture, OnRetry, RetryFuture>(
    mut run: Run,
    mut on_retry: OnRetry,
    counters: Option<&hylla_sqlite::contention::RetryCounters>,
) -> Result<Answer, SettingsError>
where
    Run: FnMut() -> RunFuture,
    RunFuture: Future<Output = Result<Answer, db::Error>>,
    OnRetry: FnMut(u32) -> RetryFuture,
    RetryFuture: Future<Output = ()>,
{
    use hylla_sqlite::contention::{Refusal, Stopped};

    for attempt in 1..=LOCK_RETRY_MAX_ATTEMPTS {
        if attempt > 1
            && let Some(counters) = counters
        {
            counters.record_retry(Refusal::Lock);
        }
        let error = match run().await {
            Ok(answer) => return Ok(answer),
            Err(error) => error,
        };
        let wait = match after_refusal(attempt, error) {
            Ok(wait) => wait,
            Err(error) => {
                if let Some(counters) = counters {
                    let stopped = match &error {
                        SettingsError::LockRetryExhausted { attempts, .. } => Stopped::Exhausted {
                            attempts: *attempts,
                            last: &error,
                        },
                        _ => Stopped::Final(&error),
                    };
                    counters.record_stop(&stopped);
                }
                return Err(error);
            }
        };
        on_retry(attempt).await;
        tokio::task::yield_now().await;
        tokio::time::sleep(wait).await;
    }
    unreachable!("the last attempt's refusal is always an error")
}

/// [`run_with_lock_retry`] for a statement INSIDE a turn: the same budget,
/// waited out on the turn's own thread, because an operation that must not be
/// interleaved cannot leave its turn to wait as a task.
///
/// `run` MUST be one atomic statement, as for [`execute_with_lock_retry`]. The
/// connection stays this operation's for the whole wait, so the handle's other
/// callers queue behind it. They would meet the same rival's lock.
pub(crate) fn run_in_turn_with_lock_retry<Answer, Run, OnRetry>(
    mut run: Run,
    mut on_retry: OnRetry,
) -> Result<Answer, SettingsError>
where
    Run: FnMut() -> rusqlite::Result<Answer>,
    OnRetry: FnMut(u32),
{
    for attempt in 1..=LOCK_RETRY_MAX_ATTEMPTS {
        let error = match run() {
            Ok(answer) => return Ok(answer),
            Err(error) => error,
        };
        let wait = after_refusal(attempt, db::Error::from(error))?;
        on_retry(attempt);
        std::thread::sleep(wait);
    }
    unreachable!("the last attempt's refusal is always an error")
}

/// The BEGIN shape: an acquisition, not a statement, answering the open
/// transaction. Called inside a turn, which the transaction must also end in.
///
/// `IMMEDIATE` takes the write lock at `BEGIN`, so a rival writer refuses the
/// acquisition itself with the same busy/locked family every write here meets.
/// Acquiring outside the budget would make a contended migration open
/// indistinguishable from a corrupt file, because the raw driver error arrives
/// as [`SettingsError::Backend`] — the variant reserved for server faults.
///
/// Re-running is safe in a way a multi-statement caller is not: a refused BEGIN
/// opens nothing, so a retry replays no partial work. Statements inside the
/// returned transaction stay the caller's — this executor cannot replay a
/// transaction whole. `RESERVED` closes the WRITE axis only: any OTHER
/// connection holding `SHARED` — a reader, or a writer on its way to `RESERVED`,
/// which takes `SHARED` first — refuses the `RESERVED`-to-`EXCLUSIVE` upgrade
/// `COMMIT` needs under the rollback journal, and a page-cache spill can need
/// that upgrade SOONER than the commit. A migration step on a file not yet in
/// WAL runs under that journal, because WAL is set only once every step has
/// committed; in WAL no reader refuses a commit. So a budget a statement inside the
/// transaction carries is NOT inert there: [`commit_with_lock_retry`] spends it,
/// driven to exhaustion by
/// `a_step_commit_exhausts_the_shared_budget_under_a_held_reader`, and so does
/// `migrate.rs`'s `record_dropped_env_names` marker upsert, whose spill path
/// no test drives. A `DEFERRED` begin leaves the first write contending and
/// owing its own — a caller duty no type or test enforces, and no caller passes
/// `DEFERRED` today.
///
/// The connection is borrowed shared, so the driver cannot refuse a second
/// transaction at compile time. It cannot be opened at run time either: a turn
/// runs alone, and SQLite refuses a `BEGIN` inside a transaction.
pub(crate) fn begin_with_lock_retry<OnRetry>(
    conn: &rusqlite::Connection,
    behavior: TransactionBehavior,
    on_retry: OnRetry,
) -> Result<Transaction<'_>, SettingsError>
where
    OnRetry: FnMut(u32),
{
    run_in_turn_with_lock_retry(|| Transaction::new_unchecked(conn, behavior), on_retry)
}

/// The COMMIT shape, through the SAME budget [`begin_with_lock_retry`]
/// acquires under.
///
/// The driver's own `commit` CONSUMES the handle, so a refused commit would
/// leave nothing to retry. Issuing `COMMIT` as a statement on the
/// transaction's own connection keeps the handle, and one policy.
///
/// RE-RUNNING IS SOUND, without the idempotence argument a replayed write would
/// owe: SQLite leaves the transaction ACTIVE when `COMMIT` is refused busy, so
/// an attempt applies all of the transaction or none of it. An engine that
/// rolled back instead would leave the next attempt with no transaction to
/// commit, failing OUTSIDE the busy family — loud, never a silent
/// double-commit.
///
/// RELEASING THE HANDLE AFTERWARDS IS NOT A ROLLBACK: the driver's transaction
/// drop is a no-op once the connection is back in autocommit, which a
/// successful `COMMIT` restores. On the failing path the handle drops with the
/// transaction still open and the driver rolls it back.
pub(crate) fn commit_with_lock_retry(tx: Transaction<'_>) -> Result<(), SettingsError> {
    commit_observed(tx, |_| ())
}

/// [`commit_with_lock_retry`] with each retry decision made observable, so a
/// test can order a rival's release against the budget.
fn commit_observed<OnRetry>(tx: Transaction<'_>, on_retry: OnRetry) -> Result<(), SettingsError>
where
    OnRetry: FnMut(u32),
{
    run_in_turn_with_lock_retry(|| tx.execute_batch("COMMIT"), on_retry)
}

/// The DECLARED budget a whole `settings.db` open spends on a rival's lock.
///
/// Separate from [`LOCK_RETRY_MAX_ATTEMPTS`] because an open is not one
/// statement: it is a pragma preamble, a version read and every pending
/// migration step, and the whole sequence is re-run fresh. The per-statement cap
/// still binds each attempt; this bounds how many attempts a process opening a
/// file another process is writing gets before it fails loud. Every number comes
/// from the operator's `storage.write.*` declaration — the same policy `work.db`
/// and the corpus answer to, because the same rival processes hold all three.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenLockBudget {
    max_attempts: NonZeroU32,
    base_backoff: Duration,
    max_backoff: Duration,
    busy_timeout: Duration,
}

impl OpenLockBudget {
    /// Sleep before attempt `n + 1` is `base_backoff * 2^(n - 1)`, never above
    /// `max_backoff`. No in-statement lock wait until
    /// [`with_busy_timeout`](Self::with_busy_timeout) declares one.
    #[must_use]
    pub fn new(max_attempts: NonZeroU32, base_backoff: Duration, max_backoff: Duration) -> Self {
        Self {
            max_attempts,
            base_backoff,
            max_backoff,
            busy_timeout: Duration::ZERO,
        }
    }

    /// SQLite's own wait on a rival's lock, set on the handle's connection so
    /// every statement it runs after the open, seeding included, waits rather
    /// than refusing at once.
    #[must_use]
    pub fn with_busy_timeout(self, busy_timeout: Duration) -> Self {
        Self {
            busy_timeout,
            ..self
        }
    }

    /// The in-statement lock wait; zero waits not at all.
    #[must_use]
    pub fn busy_timeout(&self) -> Duration {
        self.busy_timeout
    }

    /// The budget the resolved `storage.write.*` declaration names.
    ///
    /// # Errors
    /// [`ConfigError::InvalidCap`] naming `storage.write.max_attempts` for zero
    /// attempts — reachable only through a hand-built value, since the resolver
    /// already refuses it; a zero-attempt open would fail without ever trying.
    pub fn from_declared(declared: &StorageWriteContention) -> Result<Self, ConfigError> {
        let max_attempts = NonZeroU32::new(declared.max_attempts.value).ok_or_else(|| {
            ConfigError::InvalidCap {
                key: MAX_ATTEMPTS_KEY.to_owned(),
                value: i64::from(declared.max_attempts.value),
            }
        })?;
        Ok(Self::new(
            max_attempts,
            Duration::from_millis(declared.base_backoff_ms.value),
            Duration::from_millis(declared.max_backoff_ms.value),
        )
        .with_busy_timeout(Duration::from_millis(u64::from(
            declared.busy_timeout_ms.value,
        ))))
    }

    /// Attempts, the first included.
    #[must_use]
    pub fn max_attempts(&self) -> NonZeroU32 {
        self.max_attempts
    }

    pub(crate) fn publication_policy(&self) -> hylla_sqlite::LockPolicy {
        hylla_sqlite::LockPolicy::new(
            self.busy_timeout,
            self.max_attempts,
            self.base_backoff,
            self.max_backoff,
        )
        .expect("validated settings lock budget")
    }

    fn backoff_after(&self, attempt: u32) -> Duration {
        hylla_sqlite::contention::backoff_after(self.base_backoff, self.max_backoff, attempt)
    }
}

/// The shared lock policy the `storage.write.*` declaration in `cascade`
/// names: the one bound every Hylla database a second process may hold
/// waits under — the corpus, `work.db`, `settings.db` and `audit.db`.
///
/// # Errors
/// The resolver's keyed [`ConfigError`] for a missing or out-of-range value.
pub fn declared_lock_policy(
    cascade: &hylla_config::Cascade,
) -> Result<hylla_sqlite::LockPolicy, ConfigError> {
    let declared = hylla_config::resolve_storage_write_contention(cascade)?;
    hylla_sqlite::LockPolicy::from_millis(
        declared.busy_timeout_ms.value,
        declared.max_attempts.value,
        declared.base_backoff_ms.value,
        declared.max_backoff_ms.value,
    )
    // The resolver already refuses every value the policy would.
    .map_err(|_| ConfigError::InvalidCap {
        key: MAX_ATTEMPTS_KEY.to_owned(),
        value: i64::from(declared.max_attempts.value),
    })
}

/// The busy/locked primary code behind an open failure, or `None` for anything
/// a fresh attempt cannot clear.
///
/// Two shapes carry contention out of an open: a raw refusal from a statement
/// outside the per-statement cap (the pragma preamble and version read), and
/// the per-statement cap itself exhausted inside a migration step.
pub(crate) fn open_lock_code(error: &SettingsError) -> Option<i32> {
    match error {
        SettingsError::Backend(backend) => backend
            .code()
            .filter(|code| is_busy_or_locked(Some(*code)))
            .map(|code| code.primary),
        SettingsError::LockRetryExhausted { primary_code, .. } => Some(*primary_code),
        _ => None,
    }
}

/// The clock an open's budget is paced by: the one edge of
/// [`open_with_lock_budget`] that is time. A test hands the open a clock it
/// moves by hand, so where each try falls is given, not raced.
pub(crate) trait OpenClock {
    /// Time on this clock since it was made.
    fn now(&self) -> Duration;

    /// Waits `wait` on this clock.
    fn sleep(&self, wait: Duration) -> impl Future<Output = ()> + Send;
}

/// The production clock: wall time since the open began, and the runtime's
/// timer.
pub(crate) struct WallClock(std::time::Instant);

impl WallClock {
    pub(crate) fn start() -> Self {
        Self(std::time::Instant::now())
    }
}

impl OpenClock for WallClock {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }

    fn sleep(&self, wait: Duration) -> impl Future<Output = ()> + Send {
        tokio::time::sleep(wait)
    }
}

/// Runs `open` fresh until it succeeds, fails on anything but contention, or
/// spends `budget`.
///
/// Each attempt is handed the pause that follows it, to spend as SQLite's own
/// lock wait. SQLite retries a refused lock at short intervals (a few
/// milliseconds at first, never more than 100); one refusal
/// per pause does not, and a writer that commits back to back — each commit
/// holding the file while it syncs to disk — refuses every one of eight widely
/// spaced tries (measured on Linux, where that sync is slow). What an attempt
/// leaves of its pause is still slept here, and the awaits between attempts
/// still let a same-task holder release.
///
/// SQLite's wait applies to each STATEMENT, and an attempt runs several — the
/// pragmas, the version read, each migration step — so one attempt can block
/// its thread, not just its task, for more than its pause. The budget bounds
/// the attempts and the pauses between them; it is not a bound on wall time.
///
/// Re-running an open whole is sound: every migration step commits with its own
/// version stamp or rolls back, so a refused attempt leaves the file at a step
/// boundary the next attempt resumes from.
pub(crate) async fn open_with_lock_budget<T, Open, OpenFuture>(
    budget: &OpenLockBudget,
    open: Open,
) -> Result<T, SettingsError>
where
    Open: FnMut(Duration) -> OpenFuture,
    OpenFuture: Future<Output = Result<T, SettingsError>>,
{
    open_with_lock_budget_on(&WallClock::start(), budget, open).await
}

/// [`open_with_lock_budget`] paced by `clock`.
pub(crate) async fn open_with_lock_budget_on<T, Open, OpenFuture>(
    clock: &impl OpenClock,
    budget: &OpenLockBudget,
    mut open: Open,
) -> Result<T, SettingsError>
where
    Open: FnMut(Duration) -> OpenFuture,
    OpenFuture: Future<Output = Result<T, SettingsError>>,
{
    open_while_progressing(clock, budget, |pause| {
        let result = open(pause);
        async move { result.await.map_err(|err| (err, None)) }
    })
    .await
}

/// Renew the budget only for a strictly newer, committed migration step. A lock that
/// prevents reading the version is not evidence of progress.
pub(crate) async fn open_while_progressing<T, F, Fut>(
    clock: &impl OpenClock,
    budget: &OpenLockBudget,
    mut open: F,
) -> Result<T, SettingsError>
where
    F: FnMut(Duration) -> Fut,
    Fut: Future<Output = Result<T, (SettingsError, Option<i64>)>>,
{
    let mut highest = None;
    let mut waited = Duration::ZERO;
    let cap = budget.max_attempts.get();
    let mut attempt = 1;
    loop {
        let pause = if attempt == cap {
            Duration::ZERO
        } else {
            budget.backoff_after(attempt)
        };
        let started = clock.now();
        let (error, version) = match open(pause).await {
            Ok(opened) => return Ok(opened),
            Err(error) => error,
        };
        let Some(primary_code) = open_lock_code(&error) else {
            return Err(error);
        };
        if let Some(v) = version.filter(|v| (0..=crate::migrate::SCHEMA_VERSION).contains(v)) {
            if highest.is_some_and(|prior| v > prior) {
                attempt = 1;
                waited = Duration::ZERO;
            }
            highest = Some(highest.map_or(v, |prior: i64| prior.max(v)));
        }
        if attempt == cap {
            return Err(SettingsError::OpenLockContended {
                attempts: attempt,
                waited_ms: u64::try_from(waited.as_millis()).unwrap_or(u64::MAX),
                primary_code,
            });
        }
        let pause = budget.backoff_after(attempt);
        clock
            .sleep(pause.saturating_sub(clock.now().saturating_sub(started)))
            .await;
        // A sleep already due may not suspend at all.
        tokio::task::yield_now().await;
        waited = waited.saturating_add(pause);
        attempt += 1;
    }
}

/// The shared second-connection contention rig.
///
/// Lives beside the executor rather than in each write module because every
/// repo contends the SAME file under the SAME budget: a per-module copy would
/// be a per-module timing policy, and the release bound below has to track this
/// module's constants to stay correct at all.
#[cfg(test)]
pub(crate) mod contention {
    use std::time::Duration;

    use camino::Utf8PathBuf;

    use super::{LOCK_RETRY_MAX_ATTEMPTS, backoff_delay_ms, is_retryable_lock};
    use crate::SettingsDb;

    /// Two INDEPENDENT file-backed handles on one `settings.db` — the
    /// second-process shape, since a shared connection would serialize instead
    /// of contending. The `TempDir` is returned because dropping it unlinks the
    /// file both handles are open on.
    ///
    /// The holder's lock is taken and released through its connection's raw
    /// statements, which take no turn: a rival process keeps its transaction
    /// open across everything the contender does, and a turn would end it.
    pub(crate) async fn open_contending_pair() -> (tempfile::TempDir, SettingsDb, SettingsDb) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let holder = SettingsDb::open(&path).await.expect("open holder");
        let contender = SettingsDb::open(&path).await.expect("open contender");
        (dir, holder, contender)
    }

    /// [`open_contending_pair`] whose contender is a WAL handle with NO
    /// reader, so its reads and writes share one connection, the shape a
    /// test of one connection's error codes needs.
    pub(crate) async fn open_unsplit_contending_pair() -> (tempfile::TempDir, SettingsDb, SettingsDb)
    {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let holder = SettingsDb::open(&path).await.expect("open holder");
        let conn = crate::db::Connection::open(path.as_std_path())
            .await
            .expect("open contender");
        crate::migrate::migrate(&conn).await.expect("migrate");
        conn.with_conn(crate::migrate::enable_wal)
            .await
            .expect("WAL");
        let contender = SettingsDb::over(conn);
        assert!(!contender.conn().has_reader(), "the contender is unsplit");
        (dir, holder, contender)
    }

    /// [`open_contending_pair`] on a file left in the ROLLBACK journal: both
    /// handles are migrated but never put in WAL, the journal a file not yet in
    /// WAL migrates under.
    ///
    /// The instrument for a REFUSED READ and a REFUSED COMMIT. In the WAL every
    /// production open sets, a writer never refuses a reader and a reader never
    /// refuses a commit; the read and commit budgets still exist for the cases
    /// that refuse there too (a rival in exclusive locking mode, WAL recovery,
    /// the last connection's close) and for a migration on a rollback-journal
    /// file. None of those can be held open on two live handles, so this file
    /// is how a test makes the same busy/locked refusal real.
    pub(crate) async fn open_rollback_journal_pair() -> (tempfile::TempDir, SettingsDb, SettingsDb)
    {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("settings.db");
        let mut handles = Vec::new();
        for _ in 0..2 {
            let conn = crate::db::Connection::open(&path).await.expect("open");
            crate::migrate::migrate(&conn).await.expect("migrate");
            let mode: String = conn
                .with_conn(|conn| {
                    conn.query_row("PRAGMA journal_mode", (), |row| row.get(0))
                        .map_err(|e| crate::SettingsError::CorruptRow(e.to_string()))
                })
                .await
                .expect("journal mode");
            assert_eq!(mode, "delete", "the instrument needs the rollback journal");
            handles.push(SettingsDb::over(conn));
        }
        let contender = handles.pop().expect("contender");
        let holder = handles.pop().expect("holder");
        (dir, holder, contender)
    }

    /// Takes SQLite's RESERVED write lock and never releases it, so every
    /// attempt in the budget meets a real rival writer.
    pub(crate) async fn hold_write_lock_forever(holder: &SettingsDb) {
        holder
            .conn()
            .raw_execute_batch("BEGIN IMMEDIATE")
            .await
            .expect("begin");
        holder
            .conn()
            .raw_execute("DELETE FROM trusted_paths WHERE path = '/nobody'", ())
            .await
            .expect("take the reserved write lock");
    }

    /// Takes SQLite's EXCLUSIVE lock and never releases it, so a contending
    /// READ meets a real refusal. Only on [`open_rollback_journal_pair`]: in
    /// WAL an EXCLUSIVE transaction is a plain write and readers go on.
    ///
    /// [`hold_write_lock_forever`]'s `RESERVED` is the wrong instrument for a
    /// reader: a reserved writer still admits `SHARED`, so a read would simply
    /// SUCCEED and any retry test over it would pass without ever meeting a
    /// lock.
    pub(crate) async fn hold_exclusive_lock_forever(holder: &SettingsDb) {
        holder
            .conn()
            .raw_execute_batch("BEGIN EXCLUSIVE")
            .await
            .expect("take the exclusive lock");
    }

    /// Total wall time a contender spends sleeping across a full budget.
    ///
    /// DERIVED from [`LOCK_RETRY_MAX_ATTEMPTS`] and [`backoff_delay_ms`], never
    /// written down: [`release_write_lock`] must finish INSIDE this window, and
    /// a hand-picked figure silently inverts that ordering the moment either
    /// constant moves — no compile error, just four intermittent tests.
    fn contender_backoff_budget_ms() -> u64 {
        (1..LOCK_RETRY_MAX_ATTEMPTS).map(backoff_delay_ms).sum()
    }

    /// Commits the holder's transaction, tolerating the reader the CONTENDER
    /// itself becomes between its retries: under the rollback journal a commit
    /// upgrades to EXCLUSIVE and is refused while any shared lock is held, so a
    /// single `COMMIT` here would fail on the retrying path it exists to
    /// exercise.
    ///
    /// One attempt per millisecond over HALF the contender's budget, so the
    /// holder is always the first of the two to give up — see
    /// [`contender_backoff_budget_ms`] for why that is computed rather than
    /// chosen.
    pub(crate) async fn release_write_lock(holder: &SettingsDb) {
        let attempts = (contender_backoff_budget_ms() / 2).max(1);
        for _ in 0..attempts {
            match holder.conn().raw_execute_batch("COMMIT").await {
                Ok(_) => return,
                Err(error) if is_retryable_lock(&error) => {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
                Err(error) => panic!("release the write lock: {error}"),
            }
        }
        panic!("the holder never got a window to commit");
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::Pin;
    use std::time::Duration;

    use camino::Utf8PathBuf;
    use serde_json::json;

    use super::contention::{
        hold_write_lock_forever, open_contending_pair, open_rollback_journal_pair,
        open_unsplit_contending_pair, release_write_lock,
    };
    use super::{LOCK_RETRY_MAX_ATTEMPTS, OpenClock};
    use crate::{SettingsDb, SettingsError};

    /// The cap is RULED, not tuned: the storage-boundary rule binds the settings-DB write
    /// boundary to "a bounded eight-execution budget, then fails loud", so a
    /// different figure is a different contract with the operator.
    ///
    /// Spelled as a LITERAL because every other assertion in this crate compares
    /// an observed attempt count against the constant itself and therefore tracks
    /// it wherever it moves — the whole suite stays green on a changed budget.
    #[test]
    fn lock_retry_cap_is_the_ruled_eight() {
        assert_eq!(LOCK_RETRY_MAX_ATTEMPTS, 8);
    }

    /// One contended write, erased so rows of different repos share a table.
    type ContendedWrite =
        fn(SettingsDb) -> Pin<Box<dyn Future<Output = Result<(), SettingsError>> + Send>>;

    /// The write fns this test drives, DECLARED here.
    ///
    /// This list is written down, NOT derived from the source: the table cannot
    /// discover a write fn that skipped the budget, so a bare-`execute` path is
    /// a MISSING ROW a reviewer must spot, never a failing one. A budgeted fn
    /// may be absent from the table — absence says nothing about whether it
    /// reaches [`super::execute_with_lock_retry`].
    ///
    /// The v11 profile rebuild (`migrate::collapse_profiles_to_argv`) is a
    /// contention surface — `BEGIN IMMEDIATE` takes the write lock, so a rival
    /// writer fails it — yet it can never be a row here and is DECLARED outside
    /// the budget: the executor re-runs its argument WHOLE, and a transaction is
    /// not one re-runnable statement, so a budget there would replay part-applied
    /// DDL. Its busy stays loud, and an operator quiesces a schema rebuild.
    ///
    /// Its BEGIN is the exception, and it is a BUDGETED ACQUISITION: a refused
    /// `BEGIN IMMEDIATE` opens nothing, so retrying it replays no work, and it
    /// therefore goes through [`super::begin_with_lock_retry`]. It can never be
    /// a row here either — the rows take an already-open `SettingsDb`, and this
    /// acquisition happens on a raw connection inside migration. Its evidence is
    /// `begin_lock_retry_exhausts_the_cap_under_a_held_lock`.
    fn budgeted_writes() -> Vec<(&'static str, ContendedWrite)> {
        vec![
            ("setting_set", |db| {
                Box::pin(async move { db.setting_set("k", &json!(1)).await })
            }),
            ("setting_delete", |db| {
                Box::pin(async move { db.setting_delete("k").await.map(|_| ()) })
            }),
            ("prompt_upsert", |db| {
                Box::pin(async move {
                    db.prompt_upsert(&[], &crate::DEFAULT_PROFILE, "fn", "summarize", "body")
                        .await
                })
            }),
            ("prompt_delete", |db| {
                Box::pin(async move {
                    db.prompt_delete(&crate::DEFAULT_PROFILE, "fn", "summarize")
                        .await
                        .map(|_| ())
                })
            }),
            ("workflow_upsert", |db| {
                Box::pin(async move { db.workflow_upsert("w", "W", 1, &json!({})).await })
            }),
            ("workflow_delete", |db| {
                Box::pin(async move { db.workflow_delete("w").await.map(|_| ()) })
            }),
            ("lsp_set", |db| {
                Box::pin(async move {
                    db.lsp_set(&crate::LspServer {
                        language: "rust".into(),
                        command: "rust-analyzer".into(),
                        args: vec![],
                        root_markers: None,
                        install_hint: None,
                    })
                    .await
                })
            }),
            ("lsp_remove", |db| {
                Box::pin(async move { db.lsp_remove("rust").await.map(|_| ()) })
            }),
            ("trust_set", |db| {
                Box::pin(async move {
                    db.trust_set(
                        "/tmp/contended",
                        crate::TrustKind::Dir,
                        crate::TrustDecision::Trusted,
                    )
                    .await
                })
            }),
            ("skills_set", |db| {
                Box::pin(async move { db.skills_set("onboarding", "# body").await })
            }),
            ("event_append", |db| {
                Box::pin(async move {
                    db.event_append(&crate::EventRow {
                        id: "e1".into(),
                        ts_ms: 1,
                        scope: "run".into(),
                        run_id: None,
                        workflow: None,
                        step_key: None,
                        name: "run_started".into(),
                        payload: serde_json::Value::Null,
                        caused_by: None,
                    })
                    .await
                })
            }),
            ("harness_delete", |db| {
                Box::pin(async move { db.harness_delete("claude").await.map(|_| ()) })
            }),
            ("gdd_session_bind_or_check", |db| {
                Box::pin(async move {
                    db.gdd_session_bind_or_check("art", "main", 1, Some("sess"), None)
                        .await
                        .map(|_| ())
                })
            }),
            ("gdd_session_clear", |db| {
                Box::pin(async move { db.gdd_session_clear("art", "main", 1).await.map(|_| ()) })
            }),
            ("gdd_session_clear_generation", |db| {
                Box::pin(async move {
                    db.gdd_session_clear_generation("art", "main", 1, 0)
                        .await
                        .map(|_| ())
                })
            }),
        ]
    }

    /// A current-schema `settings.db`, in the WAL every open sets, plus a RAW
    /// second connection in exclusive locking mode holding a write: the one
    /// rival a WAL file's open still meets, because it refuses every other
    /// connection's read. A plain writer would not do: a current file's open
    /// only reads, and in WAL a writer admits readers.
    async fn current_file_with_exclusive_holder()
    -> (tempfile::TempDir, Utf8PathBuf, crate::db::Connection) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        drop(
            SettingsDb::open(&path)
                .await
                .expect("migrate the file current"),
        );
        // Read on a probe that closes at once: the holder's first access to
        // the file must come after its locking mode is set.
        let mode: String = rusqlite::Connection::open(path.as_std_path())
            .expect("probe open")
            .query_row("PRAGMA journal_mode", (), |row| row.get(0))
            .expect("journal mode");
        assert_eq!(mode, "wal", "the file as every open leaves it");
        let holder = crate::db::Connection::open(path.as_std_path())
            .await
            .expect("open holder");
        take_exclusive_locking_mode(&holder).await;
        a_plain_read_is_refused(&path);
        (dir, path, holder)
    }

    /// Exclusive locking mode set BEFORE the connection first touches the WAL
    /// file, then a write transaction. Set that early, SQLite uses no shared
    /// wal-index and the connection holds the database file's lock alone, so
    /// every other connection's read is refused busy; the mode cannot go back
    /// to NORMAL while the file is in WAL, so only closing the connection lets
    /// the lock go. Set after a first access, the connection has already
    /// joined the shared wal-index and SQLite's documents promise no such
    /// exclusion. Taken only while no other connection is open, because every
    /// connection attached to a WAL file keeps a shared lock on it.
    async fn take_exclusive_locking_mode(holder: &crate::db::Connection) {
        holder
            .raw_query("PRAGMA locking_mode=EXCLUSIVE", ())
            .await
            .expect("exclusive locking mode");
        holder
            .raw_execute_batch("BEGIN EXCLUSIVE")
            .await
            .expect("take the exclusive lock");
    }

    /// The CONTROL for every contended-open test: a plain read on a fresh
    /// connection, with no lock wait of its own, is refused busy or locked
    /// while the hold is up. Without it an open that "waited out" the hold
    /// could have met no lock at all.
    fn a_plain_read_is_refused(path: &Utf8PathBuf) {
        let control = rusqlite::Connection::open(path.as_std_path()).expect("control open");
        control
            .busy_timeout(Duration::ZERO)
            .expect("no control wait");
        let refusal = control
            .query_row("SELECT count(*) FROM sqlite_schema", [], |row| {
                row.get::<_, i64>(0)
            })
            .expect_err("the hold must refuse a plain read on another connection");
        assert!(
            matches!(
                &refusal,
                rusqlite::Error::SqliteFailure(code, _)
                    if matches!(
                        code.code,
                        rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
                    )
            ),
            "the control must fail from lock contention, got {refusal:?}"
        );
    }

    fn budget(attempts: u32, base_ms: u64, max_ms: u64) -> super::OpenLockBudget {
        super::OpenLockBudget::new(
            std::num::NonZeroU32::new(attempts).expect("nonzero"),
            Duration::from_millis(base_ms),
            Duration::from_millis(max_ms),
        )
    }

    /// A plain driver connection in exclusive locking mode holding a write on
    /// a current WAL file: the rival [`current_file_with_exclusive_holder`]
    /// makes, but dropping this one closes the file at once, on the dropping
    /// thread, so the lock is gone before the drop returns.
    fn take_exclusive_hold(path: &Utf8PathBuf) -> rusqlite::Connection {
        let conn = rusqlite::Connection::open(path.as_std_path()).expect("holder open");
        conn.busy_timeout(Duration::ZERO).expect("no holder wait");
        conn.query_row("PRAGMA locking_mode=EXCLUSIVE", (), |row| {
            row.get::<_, String>(0)
        })
        .expect("exclusive locking mode");
        conn.execute_batch("BEGIN EXCLUSIVE")
            .expect("take the exclusive lock");
        conn
    }

    /// The wall clock, with every sleep the budget asks of it written down.
    struct RecordingClock {
        wall: super::WallClock,
        sleeps: std::sync::Mutex<Vec<Duration>>,
        /// A rival freed by the first sleep, so the lock is gone between the
        /// first try and the second.
        rival: std::sync::Mutex<Option<rusqlite::Connection>>,
    }

    impl RecordingClock {
        fn new(rival: Option<rusqlite::Connection>) -> Self {
            Self {
                wall: super::WallClock::start(),
                sleeps: std::sync::Mutex::new(Vec::new()),
                rival: std::sync::Mutex::new(rival),
            }
        }

        fn sleeps(&self) -> Vec<Duration> {
            self.sleeps.lock().expect("sleeps").clone()
        }
    }

    impl OpenClock for RecordingClock {
        fn now(&self) -> Duration {
            self.wall.now()
        }

        fn sleep(&self, wait: Duration) -> impl Future<Output = ()> + Send {
            self.sleeps.lock().expect("sleeps").push(wait);
            drop(self.rival.lock().expect("rival").take());
            tokio::time::sleep(wait)
        }
    }

    /// A clock moved only by hand: what an attempt waits and what the budget
    /// sleeps both move it, so where each try falls is exact.
    #[derive(Default)]
    struct HandClock(std::cell::Cell<Duration>);

    impl HandClock {
        fn advance(&self, by: Duration) {
            self.0.set(self.0.get() + by);
        }
    }

    impl OpenClock for HandClock {
        fn now(&self) -> Duration {
            self.0.get()
        }

        fn sleep(&self, wait: Duration) -> impl Future<Output = ()> + Send {
            self.advance(wait);
            std::future::ready(())
        }
    }

    /// A rival writer on a [`HandClock`] that holds the file at all times but
    /// one gap. An attempt waits for the lock as SQLite's busy wait does, for
    /// at most the wait it is given: it takes the gap when the gap opens
    /// inside that wait; otherwise the whole wait passes and it is refused
    /// busy.
    struct GapRival<'a> {
        clock: &'a HandClock,
        gap: std::ops::Range<Duration>,
        tries: std::cell::RefCell<Vec<u64>>,
    }

    impl<'a> GapRival<'a> {
        fn new(clock: &'a HandClock, gap: std::ops::Range<Duration>) -> Self {
            Self {
                clock,
                gap,
                tries: std::cell::RefCell::new(Vec::new()),
            }
        }

        /// Answers the time the lock was taken at.
        fn attempt(&self, wait: Duration) -> Result<Duration, SettingsError> {
            let at = self.clock.now();
            self.tries.borrow_mut().push(millis(at));
            if self.gap.contains(&at) {
                return Ok(at);
            }
            if self.gap.start > at && self.gap.start - at <= wait {
                self.clock.advance(self.gap.start - at);
                return Ok(self.gap.start);
            }
            self.clock.advance(wait);
            Err(SettingsError::from_fault(locked()))
        }

        fn tries(&self) -> Vec<u64> {
            self.tries.borrow().clone()
        }
    }

    fn millis(at: Duration) -> u64 {
        u64::try_from(at.as_millis()).expect("a short test time")
    }

    /// A writer that holds the file almost all the time, as a serve making many
    /// edits does when each commit waits on a slow disk sync, still leaves
    /// gaps. An open must take one that falls inside its budget, not only one
    /// that happens to line up with a try.
    ///
    /// Budget pauses of 10, 20, 40, 80, 160, 320 and 500 ms put its tries at
    /// 0, 10, 30, 70, 150, 310, 630 and 1130 ms. The only gap is 380 to 460
    /// ms, between two tries and wide of both. The control tries without
    /// waiting and misses it; the open, which hands each attempt its pause,
    /// takes it inside the sixth attempt's wait.
    #[tokio::test]
    async fn an_open_takes_a_gap_that_falls_between_its_tries() {
        let gap = Duration::from_millis(380)..Duration::from_millis(460);

        let clock = HandClock::default();
        let rival = GapRival::new(&clock, gap.clone());
        let control = super::open_with_lock_budget_on(&clock, &budget(8, 10, 500), |_| {
            std::future::ready(rival.attempt(Duration::ZERO))
        })
        .await;
        assert_eq!(rival.tries(), [0, 10, 30, 70, 150, 310, 630, 1130]);
        assert!(
            matches!(
                control,
                Err(SettingsError::OpenLockContended {
                    attempts: 8,
                    waited_ms: 1130,
                    primary_code: 5,
                })
            ),
            "the control must miss the gap, got {control:?}"
        );

        let clock = HandClock::default();
        let rival = GapRival::new(&clock, gap);
        let opened = super::open_with_lock_budget_on(&clock, &budget(8, 10, 500), |pause| {
            std::future::ready(rival.attempt(pause))
        })
        .await
        .expect("an open whose only gap falls between two of its tries");
        assert_eq!(millis(opened), 380, "taken as the gap opened");
        assert_eq!(rival.tries(), [0, 10, 30, 70, 150, 310]);
    }

    /// Contention alone is retried: a failure a fresh open cannot clear —
    /// here a file newer than this build — surfaces on the FIRST attempt.
    #[tokio::test]
    async fn open_budget_never_retries_a_non_lock_failure() {
        let calls = std::cell::Cell::new(0_u32);
        let outcome = super::open_with_lock_budget(&budget(5, 0, 0), |_| {
            calls.set(calls.get() + 1);
            std::future::ready(Err::<(), _>(SettingsError::UnsupportedSchemaVersion {
                found: 999,
                supported: crate::SCHEMA_VERSION,
            }))
        })
        .await;
        assert!(
            matches!(outcome, Err(SettingsError::UnsupportedSchemaVersion { .. })),
            "got {outcome:?}"
        );
        assert_eq!(calls.get(), 1);
    }

    /// A driver failure carrying `code`, as SQLite's own refusal arrives.
    fn failure(code: i32) -> crate::db::Error {
        crate::db::Error::Driver(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(code),
            None,
        ))
    }

    /// SQLite's busy code, the retryable family's representative.
    fn locked() -> crate::db::Error {
        failure(5)
    }

    /// A constraint violation — the caller's own fault, never contention.
    fn constraint() -> crate::db::Error {
        failure(19)
    }

    /// A non-lock failure is the caller's, so it surfaces UNRETRIED as `Backend`:
    /// retrying a constraint violation burns the budget on an outcome that cannot
    /// change, and hides the real fault behind an exhaustion report.
    #[tokio::test]
    async fn query_lock_retry_passes_a_non_lock_error_through_as_backend_at_once() {
        let calls = std::cell::Cell::new(0_u32);
        let outcome = super::query_first_row_with_lock_retry(
            || {
                calls.set(calls.get() + 1);
                std::future::ready(Err::<crate::db::Rows, _>(constraint()))
            },
            |_| std::future::ready(()),
        )
        .await;

        assert!(
            matches!(
                outcome,
                Err(SettingsError::Backend(ref backend))
                    if backend.code().map(|code| code.primary) == Some(19)
            ),
            "a constraint failure must surface as Backend"
        );
        assert_eq!(calls.get(), 1, "a non-lock error must not be retried");
    }

    /// What the budget says after a first refusal carrying `error`: `true` to
    /// try again, `false` to report it.
    fn retried(error: crate::db::Error) -> bool {
        super::after_refusal(1, error).is_ok()
    }

    /// Only the busy/locked family is retried. A failure built by hand to carry
    /// a non-error code (`SQLITE_OK`, `SQLITE_ROW`, `SQLITE_DONE`) is reported
    /// like any other: the driver cannot produce one, so nothing stands behind
    /// it for a fresh attempt to find.
    #[test]
    fn only_the_lock_families_are_retried() {
        for code in [5, 6, 261, 262, 517] {
            assert!(retried(failure(code)), "{code}");
        }
        // -251 masks to primary 5: only the sign keeps a value that is not an
        // SQLite result from reading as a lock.
        for code in [0, 100, 101, 1, 11, 19, 787, -1, -256, -251] {
            assert!(!retried(failure(code)), "{code}");
        }
        assert!(!retried(crate::db::Error::Driver(
            rusqlite::Error::QueryReturnedNoRows
        )));
        assert!(!retried(crate::db::Error::TransactionLeftOpen));
        assert!(!retried(crate::db::Error::OperationNeverRan));
    }

    /// A failure carrying a non-error code is passed through as `Backend` on
    /// the first attempt: a retry would spend the budget on an outcome nothing
    /// says can change.
    #[tokio::test]
    async fn a_failure_carrying_a_non_error_code_is_reported_at_once() {
        for code in [0, 100, 101] {
            let calls = std::cell::Cell::new(0_u32);
            let outcome = super::execute_with_lock_retry(
                || {
                    calls.set(calls.get() + 1);
                    std::future::ready(Err::<u64, _>(failure(code)))
                },
                |_| std::future::ready(()),
            )
            .await;
            assert!(
                matches!(
                    outcome,
                    Err(SettingsError::Backend(ref backend))
                        if backend.code().map(|code| code.primary) == Some(code)
                ),
                "code {code}: got {outcome:?}"
            );
            assert_eq!(calls.get(), 1, "code {code}");
        }
    }

    /// The classifiers read the pair, so the split itself is the contract the
    /// driver seam must honour: the family is the low byte, the extended code
    /// is kept whole, and a value that is not an SQLite result is no code.
    #[test]
    fn a_driver_code_splits_into_its_primary_family_and_extended_kind() {
        for (extended, primary) in [(5, 5), (261, 5), (517, 5), (262, 6), (1555, 19), (2067, 19)] {
            assert_eq!(
                super::SqliteCode::of(&failure(extended)),
                Some(super::SqliteCode { primary, extended }),
                "{extended}"
            );
        }
        for marker in [-1, -250, -256] {
            assert_eq!(super::SqliteCode::of(&failure(marker)), None, "{marker}");
        }
        // A statement SQLite refuses to compile carries its code too.
        let uncompilable = crate::db::Error::Driver(rusqlite::Error::SqlInputError {
            error: rusqlite::ffi::Error::new(1),
            msg: String::new(),
            sql: String::new(),
            offset: 0,
        });
        assert_eq!(
            super::SqliteCode::of(&uncompilable),
            Some(super::SqliteCode {
                primary: 1,
                extended: 1
            })
        );
        assert_eq!(
            super::SqliteCode::of(&crate::db::Error::Driver(
                rusqlite::Error::QueryReturnedNoRows
            )),
            None
        );
    }

    /// One write whose answer is how many rows it changed: sets up a row keyed
    /// on the tag, then answers `(changed the row that exists, changed a row
    /// that does not)`.
    type CountedWrite =
        fn(
            SettingsDb,
            String,
        ) -> Pin<Box<dyn Future<Output = Result<(bool, bool), SettingsError>> + Send>>;

    /// The writes that decide by their own row count and whose setup is one
    /// plain statement, so it can run inside the race beside them.
    fn counted_writes() -> Vec<(&'static str, CountedWrite)> {
        vec![
            ("setting_create", |db, tag| {
                Box::pin(async move {
                    let hit = db.setting_create(&tag, &json!(1)).await?;
                    let miss = db.setting_create(&tag, &json!(2)).await?;
                    Ok((hit, miss))
                })
            }),
            ("setting_delete", |db, tag| {
                Box::pin(async move {
                    db.setting_set(&tag, &json!(1)).await?;
                    let hit = db.setting_delete(&tag).await?;
                    let miss = db.setting_delete(&tag).await?;
                    Ok((hit, miss))
                })
            }),
            ("workflow_insert_if_absent", |db, tag| {
                Box::pin(async move {
                    let hit = db
                        .workflow_insert_if_absent(&tag, "W", 1, &json!({}))
                        .await?;
                    let miss = db
                        .workflow_insert_if_absent(&tag, "W", 1, &json!({}))
                        .await?;
                    Ok((hit, miss))
                })
            }),
            ("workflow_delete", |db, tag| {
                Box::pin(async move {
                    db.workflow_upsert(&tag, "W", 1, &json!({})).await?;
                    let hit = db.workflow_delete(&tag).await?;
                    let miss = db.workflow_delete(&tag).await?;
                    Ok((hit, miss))
                })
            }),
            ("composite_delete", |db, tag| {
                Box::pin(async move {
                    db.composite_upsert(&tag, &json!({})).await?;
                    let hit = db.composite_delete(&tag).await?;
                    let miss = db.composite_delete(&tag).await?;
                    Ok((hit, miss))
                })
            }),
            ("vocab_column_set_needs_human", |db, tag| {
                Box::pin(async move {
                    db.vocab_column_declare(&tag, 1).await?;
                    let hit = db.vocab_column_set_needs_human(&tag, true).await?;
                    let miss = db
                        .vocab_column_set_needs_human(&format!("{tag}-absent"), true)
                        .await?;
                    Ok((hit, miss))
                })
            }),
            ("vocab_column_set_label", |db, tag| {
                Box::pin(async move {
                    db.vocab_column_declare(&tag, 1).await?;
                    let hit = db.vocab_column_set_label(&tag, Some("Label")).await?;
                    let miss = db
                        .vocab_column_set_label(&format!("{tag}-absent"), Some("Label"))
                        .await?;
                    Ok((hit, miss))
                })
            }),
            ("vocab_event_retire", |db, tag| {
                Box::pin(async move {
                    db.vocab_event_declare(&tag, "run", None).await?;
                    let hit = db.vocab_event_retire(&tag).await?;
                    let miss = db.vocab_event_retire(&tag).await?;
                    Ok((hit, miss))
                })
            }),
            ("lsp_remove", |db, tag| {
                Box::pin(async move {
                    db.lsp_set(&crate::LspServer {
                        language: tag.clone(),
                        command: "server".into(),
                        args: vec![],
                        root_markers: None,
                        install_hint: None,
                    })
                    .await?;
                    let hit = db.lsp_remove(&tag).await?;
                    let miss = db.lsp_remove(&tag).await?;
                    Ok((hit, miss))
                })
            }),
            ("unit_rule_remove", |db, tag| {
                Box::pin(async move {
                    db.unit_rule_set("rust", &tag, hylla_model::UnitClass::Unit)
                        .await?;
                    let hit = db.unit_rule_remove("rust", &tag).await?;
                    let miss = db.unit_rule_remove("rust", &tag).await?;
                    Ok((hit, miss))
                })
            }),
            ("trust_request_clear", |db, tag| {
                Box::pin(async move {
                    let path = format!("/tmp/counted/{tag}");
                    db.trust_request_record(path.as_str(), crate::TrustKind::Dir)
                        .await?;
                    let hit = db.trust_request_clear(path.as_str()).await?;
                    let miss = db.trust_request_clear(path.as_str()).await?;
                    Ok((hit, miss))
                })
            }),
        ]
    }

    type BoxError = Box<dyn std::error::Error + Send + Sync>;
    type Answer<T> = Pin<Box<dyn Future<Output = Result<T, BoxError>> + Send>>;

    /// A counted write whose row is put in place by `prepare`, and `run`
    /// answers `(changed the prepared row, changed a row that does not exist)`.
    ///
    /// Several of these setups open a transaction. Each is one operation on
    /// the handle, so they run inside the race beside every other caller.
    struct PreparedWrite {
        name: &'static str,
        prepare: fn(SettingsDb, String) -> Answer<()>,
        run: fn(SettingsDb, String) -> Answer<(bool, bool)>,
    }

    fn profile_name(raw: &str) -> Result<crate::ProfileName, BoxError> {
        Ok(crate::ProfileName::parse(raw)?)
    }

    fn description(raw: &str) -> Result<crate::Description, BoxError> {
        Ok(crate::Description::parse(raw)?)
    }

    /// The counted writes whose setup is more than one plain statement; every
    /// one reads its own RETURNING rows, like those in [`counted_writes`].
    fn prepared_writes() -> Vec<PreparedWrite> {
        vec![
            PreparedWrite {
                name: "artifact_type_default_prompt_clear",
                prepare: |db, tag| {
                    Box::pin(async move {
                        let name = profile_name(&tag)?;
                        let split = hylla_model::TypeSplit {
                            splitter: hylla_model::Splitter::Lines,
                            max_chars: std::num::NonZeroUsize::MIN,
                        };
                        db.artifact_type_create(&name, &description("t")?, &["x".into()], split)
                            .await?;
                        db.group_create(&name).await?;
                        db.prompt_group_types_set(&name, std::slice::from_ref(&name))
                            .await?;
                        db.artifact_type_default_prompt_set(&name, &name).await?;
                        Ok::<(), BoxError>(())
                    })
                },
                run: |db, tag| {
                    Box::pin(async move {
                        let name = profile_name(&tag)?;
                        let hit = db.artifact_type_default_prompt_clear(&name).await?;
                        let miss = db.artifact_type_default_prompt_clear(&name).await?;
                        Ok::<_, BoxError>((hit, miss))
                    })
                },
            },
            PreparedWrite {
                name: "gate_settle",
                prepare: |db, tag| {
                    Box::pin(async move {
                        for event in ["waiting", "settled"] {
                            db.event_append(&crate::EventRow {
                                id: format!("{tag}-{event}"),
                                ts_ms: 1,
                                scope: "gate".into(),
                                run_id: Some(tag.clone()),
                                workflow: None,
                                step_key: Some("ask".into()),
                                name: "human_gate_waiting".into(),
                                payload: json!({}),
                                caused_by: None,
                            })
                            .await?;
                        }
                        db.gate_open(&crate::GateOpen {
                            run_id: tag.clone(),
                            step_key: "ask".into(),
                            workflow_id: "wf".into(),
                            recipient: "dev".into(),
                            timeout_ms: 1000,
                            deadline_ms: 5000,
                            on_expiry: json!("fail"),
                            waiting_event: format!("{tag}-waiting"),
                        })
                        .await?;
                        Ok::<(), BoxError>(())
                    })
                },
                run: |db, tag| {
                    Box::pin(async move {
                        let settled = format!("{tag}-settled");
                        let status = crate::GateStatus::Answered;
                        let hit = db
                            .gate_settle(&tag, "ask", status, Some(&json!("y")), &settled)
                            .await?;
                        let status = crate::GateStatus::Expired;
                        let miss = db.gate_settle(&tag, "ask", status, None, &settled).await?;
                        Ok::<_, BoxError>((hit, miss))
                    })
                },
            },
            PreparedWrite {
                name: "harness_delete",
                prepare: |db, tag| {
                    Box::pin(async move {
                        db.harness_upsert(&crate::HarnessProfile {
                            name: tag,
                            argv: vec!["x".into()],
                            env: std::collections::BTreeMap::new(),
                            env_names: vec![],
                            cwd: None,
                            config_dir: Utf8PathBuf::from("cfg"),
                            mcp_seed: None,
                            output_mode: crate::OutputMode::Jsonl,
                            timeout_ms: 1000,
                            api_auth_mode: crate::ApiAuthMode::ApiKey,
                            api_key_env_var: None,
                            api_base_url: None,
                            updated_at: time::OffsetDateTime::UNIX_EPOCH,
                        })
                        .await?;
                        Ok::<(), BoxError>(())
                    })
                },
                run: |db, tag| {
                    Box::pin(async move {
                        let hit = db.harness_delete(&tag).await?;
                        let miss = db.harness_delete(&tag).await?;
                        Ok::<_, BoxError>((hit, miss))
                    })
                },
            },
            PreparedWrite {
                name: "prompt_delete",
                prepare: |db, tag| {
                    Box::pin(async move {
                        let group = profile_name(&tag)?;
                        db.group_create(&group).await?;
                        db.prompt_upsert(&[], &group, "code.fn", "summarize", "b")
                            .await?;
                        Ok::<(), BoxError>(())
                    })
                },
                run: |db, tag| {
                    Box::pin(async move {
                        let group = profile_name(&tag)?;
                        let hit = db.prompt_delete(&group, "code.fn", "summarize").await?;
                        let miss = db.prompt_delete(&group, "code.fn", "summarize").await?;
                        Ok::<_, BoxError>((hit, miss))
                    })
                },
            },
            PreparedWrite {
                name: "group_create",
                prepare: |_, _| Box::pin(async { Ok::<(), BoxError>(()) }),
                run: |db, tag| {
                    Box::pin(async move {
                        let name = profile_name(&tag)?;
                        let answered = |outcome| match outcome {
                            Ok(()) => Ok(true),
                            Err(crate::GroupCreateError::AlreadyExists { .. }) => Ok(false),
                            Err(other) => Err(BoxError::from(other)),
                        };
                        let hit = answered(db.group_create(&name).await)?;
                        let miss = answered(db.group_create(&name).await)?;
                        Ok::<_, BoxError>((hit, miss))
                    })
                },
            },
            PreparedWrite {
                name: "group_set_description",
                prepare: |db, tag| {
                    Box::pin(async move {
                        db.group_create_described(
                            &[],
                            &profile_name(&tag)?,
                            &description("before")?,
                        )
                        .await?;
                        Ok::<(), BoxError>(())
                    })
                },
                run: |db, tag| {
                    Box::pin(async move {
                        let after = description("after")?;
                        let answered = |outcome| match outcome {
                            Ok(()) => Ok(true),
                            Err(crate::PromptGroupError::NotFound { .. }) => Ok(false),
                            Err(other) => Err(BoxError::from(other)),
                        };
                        let hit =
                            answered(db.group_set_description(&profile_name(&tag)?, &after).await)?;
                        let absent = profile_name(&format!("{tag}-absent"))?;
                        let miss = answered(db.group_set_description(&absent, &after).await)?;
                        Ok::<_, BoxError>((hit, miss))
                    })
                },
            },
            PreparedWrite {
                name: "profile_delete",
                prepare: |db, tag| {
                    Box::pin(async move {
                        let part = profile_name(&format!("{tag}-part"))?;
                        db.group_create_described(&[], &part, &description("part")?)
                            .await?;
                        db.profile_create(&[], &profile_name(&tag)?, &description("p")?, &[part])
                            .await?;
                        Ok::<(), BoxError>(())
                    })
                },
                run: |db, tag| {
                    Box::pin(async move {
                        let name = profile_name(&tag)?;
                        let hit = db.profile_delete(&name).await?;
                        let miss = db.profile_delete(&name).await?;
                        Ok::<_, BoxError>((hit, miss))
                    })
                },
            },
            PreparedWrite {
                name: "routes_delete",
                prepare: |db, tag| {
                    Box::pin(async move {
                        let shipped = match db.routes_get("enrichment").await? {
                            Some(route) => route,
                            None => {
                                db.seed_default_agent_routes().await?;
                                db.routes_get("enrichment")
                                    .await?
                                    .ok_or("the shipped enrichment route was not seeded")?
                            }
                        };
                        db.routes_set(&crate::AgentRouteRow {
                            agent_type: tag,
                            ..shipped
                        })
                        .await?;
                        Ok::<(), BoxError>(())
                    })
                },
                run: |db, tag| {
                    Box::pin(async move {
                        let hit = db.routes_delete(&tag).await?;
                        let miss = db.routes_delete(&tag).await?;
                        Ok::<_, BoxError>((hit, miss))
                    })
                },
            },
            PreparedWrite {
                name: "unit_language_set_container",
                prepare: |db, tag| {
                    Box::pin(async move {
                        db.unit_language_set_requires_server(&tag, false).await?;
                        Ok::<(), BoxError>(())
                    })
                },
                run: |db, tag| {
                    Box::pin(async move {
                        let container = hylla_model::LanguageContainer::new(
                            "crate",
                            hylla_model::ContainerScope::Directory,
                        )?;
                        let hit = db
                            .unit_language_set_container(&tag, Some(&container))
                            .await?;
                        let miss = db
                            .unit_language_set_container(&format!("{tag}-absent"), Some(&container))
                            .await?;
                        Ok::<_, BoxError>((hit, miss))
                    })
                },
            },
        ]
    }

    /// Every counted write, one at a time on a fresh store, answers `true` on
    /// the row it prepared and `false` on a row that does not exist. The
    /// deterministic half of the race below: a write that reads the wrong
    /// count, or none, fails here on every run.
    #[tokio::test]
    async fn every_counted_write_answers_its_own_hit_and_miss() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        type HitMiss = Result<(bool, bool), String>;
        let mut answers: Vec<(&str, HitMiss)> = Vec::new();
        for (name, write) in counted_writes() {
            let answer = write(db.clone(), format!("solo-{name}")).await;
            answers.push((name, answer.map_err(|e| e.to_string())));
        }
        for write in prepared_writes() {
            let tag = format!("solo-{}", write.name);
            (write.prepare)(db.clone(), tag.clone())
                .await
                .unwrap_or_else(|e| panic!("{}: prepare: {e}", write.name));
            let answer = (write.run)(db.clone(), tag).await;
            answers.push((write.name, answer.map_err(|e| e.to_string())));
        }
        assert_eq!(answers.len(), 20, "every converted site is driven");
        let wrong: Vec<_> = answers
            .iter()
            .filter(|(_, answer)| *answer != Ok((true, false)))
            .collect();
        assert!(
            wrong.is_empty(),
            "(hit, miss) must be (true, false): {wrong:#?}"
        );
    }

    /// One handle serving many callers at once, as an MCP server does: a write
    /// that changed its row reads as done and one that changed nothing reads as
    /// nothing, whatever the other callers' statements changed meanwhile. Every
    /// setup runs inside the race too, the ones that open a transaction
    /// included.
    ///
    /// A race, so a net rather than a proof.
    /// [`every_counted_write_answers_its_own_hit_and_miss`] is the proof for
    /// the counts, and the `*_setup_runs_from_concurrent_callers_of_one_handle`
    /// tests drive each transaction-opening setup on its own.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn one_handle_shared_by_concurrent_callers_counts_each_write_as_its_own() {
        const TASKS: usize = 4;
        const ROUNDS: usize = 400;
        let db = SettingsDb::open_in_memory().await.expect("open");
        let tag = |task: usize, round: usize, name: &str| format!("t{task}-r{round}-{name}");
        let mut tasks = Vec::new();
        for task in 0..TASKS {
            let db = db.clone();
            tasks.push(tokio::spawn(async move {
                let mut wrong = Vec::new();
                for round in 0..ROUNDS {
                    let mut answers = Vec::new();
                    for (name, write) in counted_writes() {
                        let tag = tag(task, round, name);
                        let answer = write(db.clone(), tag.clone())
                            .await
                            .unwrap_or_else(|e| panic!("{tag}: {e}"));
                        answers.push((tag, answer));
                    }
                    for write in prepared_writes() {
                        let tag = tag(task, round, write.name);
                        (write.prepare)(db.clone(), tag.clone())
                            .await
                            .unwrap_or_else(|e| panic!("{tag}: prepare: {e}"));
                        let answer = (write.run)(db.clone(), tag.clone())
                            .await
                            .unwrap_or_else(|e| panic!("{tag}: {e}"));
                        answers.push((tag, answer));
                    }
                    for (tag, (hit, miss)) in answers {
                        if !hit || miss {
                            wrong.push(format!("{tag}: hit={hit} miss={miss}"));
                        }
                    }
                }
                wrong
            }));
        }
        let mut wrong = Vec::new();
        for task in tasks {
            wrong.extend(task.await.expect("join"));
        }
        assert!(wrong.is_empty(), "misreported writes: {wrong:#?}");
    }

    /// THE HAZARD, on this engine: a connection holds one transaction, so a
    /// second `BEGIN` on it before the first ends is refused. Two callers of
    /// one handle each opening a transaction that outlives a statement would
    /// meet exactly this. The raw statements here take no turn, which is the
    /// only way left to build that state.
    #[tokio::test]
    async fn a_second_transaction_on_one_connection_is_refused_by_the_engine() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.conn()
            .raw_execute_batch("BEGIN IMMEDIATE")
            .await
            .expect("the first transaction opens");
        let refused = db
            .conn()
            .raw_execute_batch("BEGIN IMMEDIATE")
            .await
            .expect_err("a transaction within a transaction");
        assert_eq!(
            super::SqliteCode::of(&refused),
            Some(super::SqliteCode {
                primary: 1,
                extended: 1
            }),
            "{refused}"
        );
        db.conn()
            .raw_execute_batch("ROLLBACK")
            .await
            .expect("end the first");
    }

    /// A transaction a caller tries to hold open across two operations does
    /// not survive the first: the operation is refused, nothing it wrote is
    /// stored, and the handle's next caller finds no transaction to collide
    /// with.
    #[tokio::test]
    async fn a_transaction_cannot_outlive_the_operation_that_opened_it() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let left_open = db
            .conn()
            .execute_batch(
                "BEGIN IMMEDIATE;
                 INSERT INTO settings (key, value, updated_at) VALUES ('held', '1', 't')",
            )
            .await
            .expect_err("an operation may not return inside its transaction");
        assert!(
            matches!(left_open, crate::db::Error::TransactionLeftOpen),
            "{left_open:?}"
        );
        assert_eq!(db.setting_get("held").await.expect("read"), None);

        let group = crate::ProfileName::parse("after").expect("name");
        db.group_create(&group).await.expect("component");
        db.prompt_upsert(&[], &group, "code.fn", "summarize", "b")
            .await
            .expect("the next caller's transaction opens on a clean connection");
    }

    /// Runs the named setup from many callers of ONE handle at once, then
    /// checks every row it prepared answers its counted write.
    ///
    /// Each setup opens at least one transaction. Were any transaction to
    /// outlive its operation, two callers would meet on the connection and one
    /// would be refused: the setup would fail here, on some round.
    async fn setup_runs_from_concurrent_callers_of_one_handle(name: &'static str) {
        const CALLERS: usize = 8;
        const ROUNDS: usize = 40;
        let db = SettingsDb::open_in_memory().await.expect("open");
        let setup = || {
            prepared_writes()
                .into_iter()
                .find(|write| write.name == name)
                .unwrap_or_else(|| panic!("no setup named {name}"))
        };
        let start = std::sync::Arc::new(tokio::sync::Barrier::new(CALLERS));
        let mut callers = Vec::new();
        for caller in 0..CALLERS {
            let (db, start) = (db.clone(), std::sync::Arc::clone(&start));
            let setup = setup();
            callers.push(tokio::spawn(async move {
                start.wait().await;
                for round in 0..ROUNDS {
                    let tag = format!("c{caller}-r{round}");
                    (setup.prepare)(db.clone(), tag.clone())
                        .await
                        .unwrap_or_else(|e| panic!("{name} {tag}: setup: {e}"));
                }
            }));
        }
        for caller in callers {
            caller.await.expect("a caller's setup was refused");
        }

        let setup = setup();
        for caller in 0..CALLERS {
            for round in 0..ROUNDS {
                let tag = format!("c{caller}-r{round}");
                let answer = (setup.run)(db.clone(), tag.clone())
                    .await
                    .unwrap_or_else(|e| panic!("{name} {tag}: {e}"));
                assert_eq!(answer, (true, false), "{name} {tag}");
            }
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_prompt_upsert_setup_runs_from_concurrent_callers_of_one_handle() {
        setup_runs_from_concurrent_callers_of_one_handle("prompt_delete").await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_artifact_type_setup_runs_from_concurrent_callers_of_one_handle() {
        setup_runs_from_concurrent_callers_of_one_handle("artifact_type_default_prompt_clear")
            .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_described_group_setup_runs_from_concurrent_callers_of_one_handle() {
        setup_runs_from_concurrent_callers_of_one_handle("group_set_description").await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_profile_setup_runs_from_concurrent_callers_of_one_handle() {
        setup_runs_from_concurrent_callers_of_one_handle("profile_delete").await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_route_seed_setup_runs_from_concurrent_callers_of_one_handle() {
        setup_runs_from_concurrent_callers_of_one_handle("routes_delete").await;
    }

    /// Puts the row the claim UPDATE re-stamps in place BEFORE the lock is taken,
    /// so the contended statement is the production one — an UPDATE that MATCHES,
    /// not a no-op whose contention could be argued away.
    async fn seed_bound_session(holder: &SettingsDb) {
        holder
            .conn()
            .execute(
                "INSERT INTO gdd_sessions
                     (artifact_id, branch, band, session_id, shadow_id, bound_at, generation)
                 VALUES ('art', 'main', 1, 'sess', NULL, '2026-01-01T00:00:00Z', 1)",
                (),
            )
            .await
            .expect("seed the session pin");
    }

    /// `gdd_session_bind_or_check`'s claim statement: a WRITE that answers ROWS,
    /// so its busy is delivered at the first step rather than by `query` itself.
    const CLAIM_GENERATION_SQL: &str = "UPDATE gdd_sessions
            SET generation = 2
          WHERE artifact_id = 'art' AND branch = 'main' AND band = 1
        RETURNING generation";

    mod real_wait {
        use super::*;

        #[tokio::test]
        async fn observed_statement_retry_counts_real_lock_and_uncontended_zero() {
            use hylla_sqlite::contention::{RetryCounters, RetrySnapshot};

            let (_dir, holder, contender) = open_contending_pair().await;
            hold_write_lock_forever(&holder).await;
            let counts = RetryCounters::default();
            let shared = counts.clone();
            let mut calls = 0;
            super::super::run_with_lock_retry_observed(
                || {
                    calls += 1;
                    contender
                        .conn()
                        .raw_execute("DELETE FROM trusted_paths WHERE path = '/nobody'", ())
                },
                |_| async { release_write_lock(&holder).await },
                Some(&counts),
            )
            .await
            .expect("released lock permits the real write");
            assert_eq!(calls, 2);
            assert_eq!(
                shared.snapshot(),
                RetrySnapshot {
                    lock_retries: 1,
                    ..RetrySnapshot::default()
                }
            );
            let before = counts.snapshot();
            super::super::run_with_lock_retry_observed(
                || {
                    contender
                        .conn()
                        .raw_execute("DELETE FROM trusted_paths WHERE path = '/nobody'", ())
                },
                |_| std::future::ready(()),
                Some(&counts),
            )
            .await
            .expect("normal write");
            assert_eq!(counts.snapshot(), before);
            assert_eq!(
                RetryCounters::default().snapshot(),
                RetrySnapshot::default()
            );
        }

        #[tokio::test]
        async fn observed_statement_retry_exhaustion_and_final_are_distinct() {
            use hylla_sqlite::contention::{RetryCounters, RetrySnapshot};

            let (_dir, holder, contender) = open_contending_pair().await;
            hold_write_lock_forever(&holder).await;
            let counts = RetryCounters::default();
            let result = super::super::run_with_lock_retry_observed(
                || {
                    contender
                        .conn()
                        .raw_execute("DELETE FROM trusted_paths WHERE path = '/nobody'", ())
                },
                |_| std::future::ready(()),
                Some(&counts),
            )
            .await;
            assert!(matches!(
                result,
                Err(SettingsError::LockRetryExhausted {
                    attempts: LOCK_RETRY_MAX_ATTEMPTS,
                    ..
                })
            ));
            assert_eq!(
                counts.snapshot(),
                RetrySnapshot {
                    lock_retries: u64::from(LOCK_RETRY_MAX_ATTEMPTS - 1),
                    exhausted: 1,
                    ..RetrySnapshot::default()
                }
            );
            let counts = RetryCounters::default();
            let result = super::super::run_with_lock_retry_observed(
                || std::future::ready(Err::<(), _>(constraint())),
                |_| std::future::ready(()),
                Some(&counts),
            )
            .await;
            assert!(matches!(result, Err(SettingsError::Backend(_))));
            assert_eq!(
                counts.snapshot(),
                RetrySnapshot {
                    final_failures: 1,
                    ..RetrySnapshot::default()
                }
            );
        }

        /// `trust_acquire_first_write` runs its statements inside its OWN classify
        /// loop, so a rival writer meets the FIRST of them; contention the caller did
        /// not cause must still reach it as the typed exhausted budget.
        ///
        /// `Backend` here is the variant reserved for server faults, so a transport
        /// above could not answer 503 for a lock that clears; `TrustReserveLost`
        /// would be worse still — the classify loop reporting a rival binding for
        /// what was only a busy file.
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn trust_acquire_first_write_exhausts_the_shared_cap_under_a_held_lock() {
            let (_dir, holder, contender) = open_contending_pair().await;
            holder
                .trust_set(
                    "/tmp/contended-acquire",
                    crate::TrustKind::Dir,
                    crate::TrustDecision::Trusted,
                )
                .await
                .expect("seed the trusted root");
            hold_write_lock_forever(&holder).await;

            let outcome = tokio::time::timeout(
                Duration::from_secs(5),
                contender.trust_acquire_first_write("/tmp/contended-acquire", "art"),
            )
            .await
            .expect("the contended acquire must not hang");

            match outcome {
                Err(SettingsError::LockRetryExhausted {
                    attempts,
                    primary_code,
                }) => {
                    assert_eq!(attempts, LOCK_RETRY_MAX_ATTEMPTS);
                    assert!(
                        matches!(primary_code, 5 | 6),
                        "exhaustion must report the busy/locked family, got {primary_code}"
                    );
                }
                Err(other) => panic!("expected LockRetryExhausted, got {other:?}"),
                Ok(acquired) => {
                    panic!("expected LockRetryExhausted, got {acquired:?} out of a locked database")
                }
            }
        }

        /// Contention the caller did not cause must reach every write path as the
        /// typed exhausted budget, never [`SettingsError::Backend`]: a transport
        /// above cannot answer 503 for a variant reserved for server faults.
        ///
        /// Each row gets its own file and its own lock holder; the wait is bounded,
        /// so a path with no budget FAILS on the variant instead of hanging.
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn every_budgeted_write_exhausts_the_shared_cap_under_a_held_lock() {
            for (name, write) in budgeted_writes() {
                let (_dir, holder, contender) = open_contending_pair().await;
                hold_write_lock_forever(&holder).await;

                let outcome = tokio::time::timeout(Duration::from_secs(5), write(contender))
                    .await
                    .unwrap_or_else(|_| panic!("{name}: the contended write must not hang"));

                match outcome {
                    Err(SettingsError::LockRetryExhausted { attempts, .. }) => assert_eq!(
                        attempts, LOCK_RETRY_MAX_ATTEMPTS,
                        "{name}: exhaustion must report the shared cap"
                    ),
                    other => panic!("{name}: expected LockRetryExhausted, got {other:?}"),
                }
            }
        }

        /// The v10 env harvest's settings upsert is a production write no
        /// `budgeted_writes` row can reach: the table's rows take an already-open
        /// handle, and this statement runs INSIDE `SettingsDb::open` on a v9 file.
        ///
        /// A rival process holding the write lock across that open must still get the
        /// typed exhausted budget. Every other settings write is downstream of an
        /// open, so `Backend` here would make a contended startup indistinguishable
        /// from a corrupt file — and the caller would fail the whole process over a
        /// lock that clears.
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn migration_env_harvest_exhausts_the_cap_under_a_held_lock() {
            let dir = tempfile::tempdir().expect("tempdir");
            let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
            crate::migrate::seed_v9_file_with_env(&path)
                .await
                .expect("seed a real v9 file");

            // A RAW handle, never `SettingsDb::open`: opening would migrate the very
            // file the contender must still find at v9.
            let holder = crate::db::Connection::open(path.as_std_path())
                .await
                .expect("open holder");
            holder
                .raw_execute_batch("BEGIN IMMEDIATE")
                .await
                .expect("begin");
            holder
                .raw_execute("DELETE FROM trusted_paths WHERE path = '/nobody'", ())
                .await
                .expect("take the reserved write lock");

            let outcome = tokio::time::timeout(Duration::from_secs(5), SettingsDb::open(&path))
                .await
                .expect("the contended open must not hang");

            match outcome {
                Err(SettingsError::LockRetryExhausted {
                    attempts,
                    primary_code,
                }) => {
                    assert_eq!(attempts, LOCK_RETRY_MAX_ATTEMPTS);
                    assert!(
                        matches!(primary_code, 5 | 6),
                        "exhaustion must report the busy/locked family, got {primary_code}"
                    );
                }
                Err(other) => panic!("expected LockRetryExhausted, got {other:?}"),
                Ok(_) => {
                    panic!("expected LockRetryExhausted, got a migrated db out of a locked file")
                }
            }
        }

        /// A second process opening a `settings.db` another holds mid-write must
        /// WAIT for the lock inside its declared budget, not die at open — the CLI,
        /// the desktop app and the MCP server all share the file. The handle is
        /// USED afterwards.
        ///
        /// The rival is freed by the budget's first sleep, so the gap falls
        /// between the first try and the second on every schedule. One sleep
        /// proves the lock was met: a try is refused before every sleep.
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn open_waits_out_a_held_lock_released_inside_the_declared_budget() {
            let dir = tempfile::tempdir().expect("tempdir");
            let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
            drop(
                SettingsDb::open(&path)
                    .await
                    .expect("migrate the file current"),
            );
            let rival = take_exclusive_hold(&path);
            a_plain_read_is_refused(&path);
            let clock = RecordingClock::new(Some(rival));

            let db = SettingsDb::open_with_lock_budget_on(&path, budget(8, 5, 25), &clock)
                .await
                .expect("a lock released inside the budget must open");

            assert_eq!(
                clock.sleeps().len(),
                1,
                "refused once, then opened in the gap the first sleep made"
            );
            db.setting_set("k", &json!(1))
                .await
                .expect("the opened handle writes");
        }

        /// The same held lock NEVER released: the open fails loud with the typed
        /// variant naming the lock family and the declared budget it spent, never
        /// `Backend` — which reads as a corrupt file — and never a hang.
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn open_fails_loud_naming_the_lock_and_budget_when_the_lock_outlasts_it() {
            let (_dir, path, _holder) = current_file_with_exclusive_holder().await;

            let outcome = tokio::time::timeout(
                Duration::from_secs(10),
                SettingsDb::open_with_lock_budget(&path, budget(3, 5, 10)),
            )
            .await
            .expect("the contended open must not hang");

            let error = match outcome {
                Err(error) => error,
                Ok(_) => panic!("expected OpenLockContended, got an open db out of a locked file"),
            };
            match &error {
                SettingsError::OpenLockContended {
                    attempts,
                    waited_ms,
                    primary_code,
                } => {
                    assert_eq!(*attempts, 3, "the declared attempt count");
                    assert_eq!(*waited_ms, 5 + 10, "the declared backoff actually slept");
                    assert!(
                        matches!(primary_code, 5 | 6),
                        "busy/locked, got {primary_code}"
                    );
                }
                other => panic!("expected OpenLockContended, got {other:?}"),
            }
            let shown = error.to_string();
            for needle in ["locked", "storage.write", "3 attempts", "15 ms"] {
                assert!(shown.contains(needle), "{needle:?} missing from {shown:?}");
            }
        }

        /// A declared in-statement wait must not stretch the OPEN: SQLite's wait
        /// blocks the thread, so it would cost `max_attempts` times itself before
        /// the typed refusal. The refusal spends the declared sleeps only.
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn a_declared_busy_timeout_does_not_stretch_the_open_budget() {
            let (_dir, path, _holder) = current_file_with_exclusive_holder().await;
            let started = std::time::Instant::now();

            let outcome = SettingsDb::open_with_lock_budget(
                &path,
                budget(3, 5, 10).with_busy_timeout(Duration::from_secs(10)),
            )
            .await;

            assert!(
                started.elapsed() < Duration::from_secs(5),
                "the open waited on SQLite's busy timeout: {:?}",
                started.elapsed()
            );
            assert!(
                matches!(
                    outcome,
                    Err(SettingsError::OpenLockContended {
                        attempts: 3,
                        waited_ms: 15,
                        ..
                    })
                ),
                "expected OpenLockContended after the declared budget, got {:?}",
                outcome.err()
            );
        }

        /// The real edge under a gap that falls between two tries: SQLite waits,
        /// inside one attempt, the whole pause the budget hands it, so the attempt
        /// leaves nothing of that pause for the budget to sleep.
        ///
        /// Holds on any schedule: load only lengthens the attempt. An open that
        /// did not hand its pause to SQLite would be refused at once and sleep the
        /// whole pause afterwards.
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn an_open_attempt_spends_its_pause_waiting_inside_sqlite() {
            let (_dir, path, _holder) = current_file_with_exclusive_holder().await;
            let clock = RecordingClock::new(None);

            let outcome =
                SettingsDb::open_with_lock_budget_on(&path, budget(2, 200, 200), &clock).await;

            assert!(
                matches!(
                    outcome,
                    Err(SettingsError::OpenLockContended {
                        attempts: 2,
                        waited_ms: 200,
                        ..
                    })
                ),
                "expected OpenLockContended, got {:?}",
                outcome.err()
            );
            assert_eq!(
                clock.sleeps(),
                vec![Duration::ZERO],
                "the first attempt must spend its 200 ms pause waiting inside SQLite"
            );
        }

        /// The row-returning shape exhausts the SAME budget as the affected-rows one
        /// and reports the SAME typed variant: a caller cannot answer 503 for a
        /// contention it cannot distinguish from a server fault, and the two shapes
        /// answering differently would make the transport's mapping shape-dependent.
        #[tokio::test]
        async fn query_lock_retry_exhausts_the_shared_cap_with_the_typed_variant() {
            let calls = std::cell::Cell::new(0_u32);
            let outcome = super::super::query_first_row_with_lock_retry(
                || {
                    calls.set(calls.get() + 1);
                    std::future::ready(Err::<crate::db::Rows, _>(locked()))
                },
                |_| std::future::ready(()),
            )
            .await;

            match outcome {
                Err(SettingsError::LockRetryExhausted {
                    attempts,
                    primary_code,
                }) => {
                    assert_eq!(attempts, LOCK_RETRY_MAX_ATTEMPTS);
                    assert_eq!(primary_code, 5);
                }
                other => panic!("expected LockRetryExhausted, got {other:?}"),
            }
            assert_eq!(calls.get(), LOCK_RETRY_MAX_ATTEMPTS);
        }

        /// THE PROOF that no failure arrives carrying a non-error code. One handle
        /// serves readers and writers at once while a rival connection holds the
        /// write lock: every writer is refused, and the readers keep running
        /// statements on the same connection throughout. A driver that read a
        /// failed call's code from the connection afterwards would hand a writer
        /// the code a reader's statement left there (`SQLITE_OK`, `SQLITE_ROW` or
        /// `SQLITE_DONE`), and that failure would surface here as `Backend`. Each
        /// refusal instead names the lock, on every round.
        #[tokio::test(flavor = "multi_thread", worker_threads = 8)]
        async fn a_writer_refused_beside_same_handle_readers_always_names_the_lock() {
            const ROUNDS: usize = 12;
            const WRITERS: usize = 8;
            const READERS: usize = 8;
            // Unsplit: the readers must run on the writers' own connection.
            let (_dir, holder, shared) = open_unsplit_contending_pair().await;
            shared.setting_set("probe", &json!(1)).await.expect("seed");
            hold_write_lock_forever(&holder).await;

            let mut refusals = 0_usize;
            let mut unexpected = Vec::new();
            for round in 0..ROUNDS {
                let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                let mut readers = Vec::new();
                for _ in 0..READERS {
                    let db = shared.clone();
                    let stop = std::sync::Arc::clone(&stop);
                    readers.push(tokio::spawn(async move {
                        let mut read = 0_usize;
                        while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                            // A reserved writer still admits readers, so these
                            // succeed and leave their own codes on the connection.
                            db.setting_get("probe").await.expect("read");
                            db.setting_list(None).await.expect("list");
                            read += 1;
                            tokio::task::yield_now().await;
                        }
                        read
                    }));
                }
                let mut writers = Vec::new();
                for writer in 0..WRITERS {
                    let db = shared.clone();
                    writers.push(tokio::spawn(async move {
                        db.setting_set(&format!("w{writer}"), &json!(writer)).await
                    }));
                }
                for writer in writers {
                    match writer.await.expect("writer task") {
                        Err(SettingsError::LockRetryExhausted {
                            attempts,
                            primary_code: 5,
                        }) if attempts == LOCK_RETRY_MAX_ATTEMPTS => refusals += 1,
                        other => unexpected.push(format!("round {round}: {other:?}")),
                    }
                }
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
                for reader in readers {
                    assert!(
                        reader.await.expect("reader task") > 0,
                        "round {round}: a reader ran no statement beside the writers"
                    );
                }
            }
            assert!(unexpected.is_empty(), "{unexpected:#?}");
            assert_eq!(refusals, ROUNDS * WRITERS);
        }

        /// A row-returning write meets contention when it is STEPPED, and its steps
        /// are inside the budget.
        ///
        /// A shape that handed back unstepped rows would resolve `Ok` on attempt one
        /// and leak the lock as `Backend` — the variant reserved for server faults,
        /// which no transport above can answer 503 for.
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn query_first_row_lock_retry_exhausts_the_cap_on_a_real_returning_update() {
            let (_dir, holder, contender) = open_contending_pair().await;
            seed_bound_session(&holder).await;
            hold_write_lock_forever(&holder).await;

            let outcome = tokio::time::timeout(
                Duration::from_secs(5),
                super::super::query_first_row_with_lock_retry(
                    || contender.conn().query(CLAIM_GENERATION_SQL, ()),
                    |_| std::future::ready(()),
                ),
            )
            .await
            .expect("the contended row-returning write must not hang");

            match outcome {
                Err(SettingsError::LockRetryExhausted {
                    attempts,
                    primary_code,
                }) => {
                    assert_eq!(attempts, LOCK_RETRY_MAX_ATTEMPTS);
                    assert!(
                        matches!(primary_code, 5 | 6),
                        "exhaustion must report the busy/locked family, got {primary_code}"
                    );
                }
                Err(other) => panic!("expected LockRetryExhausted, got {other:?}"),
                Ok(_) => panic!("expected LockRetryExhausted, got a row out of a locked database"),
            }
        }

        /// A REAL lock that clears INSIDE the budget yields the row the caller acts
        /// on — the whole point of the budget, and the arm a retry that classified
        /// correctly but never recovered would still fail.
        ///
        /// The holder commits from `on_retry`, so the release is ordered by the
        /// budget itself rather than by a sleep two tasks might reorder. The returned
        /// value is read, because a shape handing back an unstepped cursor would
        /// satisfy an `is_some` check while carrying nothing.
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn query_first_row_lock_retry_returns_the_row_once_a_real_lock_clears() {
            let (_dir, holder, contender) = open_contending_pair().await;
            seed_bound_session(&holder).await;
            hold_write_lock_forever(&holder).await;

            let retries = std::cell::Cell::new(0_u32);
            let row = tokio::time::timeout(
                Duration::from_secs(5),
                super::super::query_first_row_with_lock_retry(
                    || contender.conn().query(CLAIM_GENERATION_SQL, ()),
                    |attempt| {
                        retries.set(attempt);
                        let holder = &holder;
                        async move {
                            if attempt == 2 {
                                release_write_lock(holder).await;
                            }
                        }
                    },
                ),
            )
            .await
            .expect("the contended row-returning write must not hang")
            .expect("a lock clearing inside the budget must succeed")
            .expect("the matching RETURNING update must yield its row");

            assert!(retries.get() >= 2, "the lock must really have been met");
            assert_eq!(
                row.get::<i64>(0).expect("generation"),
                2,
                "the row must carry the value the claim wrote"
            );
        }

        /// An `IMMEDIATE` BEGIN takes the write lock, so a rival holder refuses the
        /// ACQUISITION — and that refusal must arrive as the typed exhausted budget,
        /// never [`SettingsError::Backend`]: every migration step opens one, so a
        /// contended startup would otherwise read as a corrupt file.
        ///
        /// Asserted twice on ONE property: through the shape, and through
        /// `migrate::begin_migration_tx`, the production route. The shape alone
        /// cannot say the migration USES it.
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn begin_lock_retry_exhausts_the_cap_under_a_held_lock() {
            for route in ["shape", "begin_migration_tx"] {
                let (_dir, holder, contender) = open_contending_pair().await;
                hold_write_lock_forever(&holder).await;

                // The transaction a begin answers ends with its turn, so the turn
                // reports only whether one opened.
                let acquire = contender.conn().with_conn(move |conn| {
                    match route {
                        "shape" => super::super::begin_with_lock_retry(
                            conn,
                            crate::db::TransactionBehavior::Immediate,
                            |_| (),
                        ),
                        _ => crate::migrate::begin_migration_tx(conn),
                    }
                    .map(|_opened| ())
                });
                let outcome = tokio::time::timeout(Duration::from_secs(5), acquire)
                    .await
                    .unwrap_or_else(|_| panic!("{route}: the contended begin must not hang"));

                match outcome {
                    Err(SettingsError::LockRetryExhausted {
                        attempts,
                        primary_code,
                    }) => {
                        assert_eq!(attempts, LOCK_RETRY_MAX_ATTEMPTS, "{route}: the shared cap");
                        assert!(
                            matches!(primary_code, 5 | 6),
                            "{route}: exhaustion must report the busy/locked family, got {primary_code}"
                        );
                    }
                    Err(other) => panic!("{route}: expected LockRetryExhausted, got {other:?}"),
                    Ok(_) => {
                        panic!("{route}: expected LockRetryExhausted, got an open transaction")
                    }
                }
            }
        }

        /// A REAL lock clearing INSIDE the budget yields the open transaction — the
        /// arm a classifier that never recovered would still fail. The transaction is
        /// USED, because an acquisition that answers a handle holding no lock would
        /// satisfy an `is_ok` check while carrying nothing.
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn begin_lock_retry_opens_the_transaction_once_a_real_lock_clears() {
            let (_dir, holder, contender) = open_contending_pair().await;
            hold_write_lock_forever(&holder).await;

            let retries = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
            let observed = std::sync::Arc::clone(&retries);
            let rival = holder.clone();
            tokio::time::timeout(
                Duration::from_secs(5),
                contender.conn().with_conn(move |conn| {
                    let tx = super::super::begin_with_lock_retry(
                        conn,
                        crate::db::TransactionBehavior::Immediate,
                        |attempt| {
                            observed.store(attempt, std::sync::atomic::Ordering::SeqCst);
                            if attempt == 2 {
                                // The begin waits on this turn's own thread, so the
                                // rival is released from it.
                                tokio::runtime::Handle::current()
                                    .block_on(release_write_lock(&rival));
                            }
                        },
                    )?;
                    tx.execute(
                        "INSERT INTO trusted_paths (path, kind, decision, decided_at)
                         VALUES ('/tmp/begun', 'dir', 'trusted', '2026-01-01T00:00:00Z')",
                        (),
                    )
                    .expect("the returned transaction must hold a usable write lock");
                    super::super::commit_with_lock_retry(tx)
                }),
            )
            .await
            .expect("the contended begin must not hang")
            .expect("a lock clearing inside the budget must open the transaction");

            assert!(
                retries.load(std::sync::atomic::Ordering::SeqCst) >= 2,
                "the lock must really have been met"
            );
            assert_eq!(
                holder.trust_check("/tmp/begun").await.expect("read back"),
                crate::TrustDecision::Trusted
            );
        }

        /// A COMMIT is a contended acquisition too: under the rollback journal (a
        /// file not yet in WAL, until its migrations have committed) it
        /// upgrades to EXCLUSIVE, which a reader holding SHARED refuses. A reader
        /// that leaves INSIDE the budget lets the same transaction commit, and the
        /// row it wrote is then stored.
        ///
        /// The reader is released from the retry observer, so the observed attempt
        /// is the oracle: a stored row alone is satisfied by a commit that never
        /// met the reader.
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn a_commit_refused_by_a_reader_lands_once_the_reader_leaves() {
            let (dir, _holder, contender) = open_rollback_journal_pair().await;
            let reader =
                rusqlite::Connection::open(dir.path().join("settings.db")).expect("reader");
            // A deferred transaction takes SHARED at its first read and keeps it
            // until the transaction ends.
            reader.execute_batch("BEGIN").expect("open the read");
            let tables: i64 = reader
                .query_row("SELECT count(name) FROM sqlite_master", (), |row| {
                    row.get(0)
                })
                .expect("read inside the transaction");
            assert!(tables > 0, "the read touched the file, so SHARED is held");

            let retries = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
            let observed = std::sync::Arc::clone(&retries);
            tokio::time::timeout(
                Duration::from_secs(5),
                contender.conn().with_conn(move |conn| {
                    let tx = super::super::begin_with_lock_retry(
                        conn,
                        crate::db::TransactionBehavior::Immediate,
                        |_| (),
                    )?;
                    tx.execute(
                        "INSERT INTO trusted_paths (path, kind, decision, decided_at)
                         VALUES ('/tmp/committed', 'dir', 'trusted', '2026-01-01T00:00:00Z')",
                        (),
                    )
                    .expect("RESERVED coexists with the reader, so the write lands");
                    super::super::commit_observed(tx, |attempt| {
                        observed.store(attempt, std::sync::atomic::Ordering::SeqCst);
                        if attempt == 2 {
                            reader.execute_batch("ROLLBACK").expect("end the read");
                        }
                    })
                }),
            )
            .await
            .expect("the contended commit must not hang")
            .expect("a reader leaving inside the budget must let the commit land");

            assert!(
                retries.load(std::sync::atomic::Ordering::SeqCst) >= 2,
                "the commit must really have met the reader"
            );
            assert_eq!(
                contender
                    .trust_check("/tmp/committed")
                    .await
                    .expect("read back"),
                crate::TrustDecision::Trusted
            );
        }

        /// The same reader never leaving: the commit spends the whole budget, the
        /// refusal is the typed exhaustion, and the transaction is rolled back, so
        /// nothing it wrote is stored.
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn a_commit_under_a_reader_that_stays_exhausts_the_cap_and_stores_nothing() {
            let (dir, _holder, contender) = open_rollback_journal_pair().await;
            let reader =
                rusqlite::Connection::open(dir.path().join("settings.db")).expect("reader");
            reader.execute_batch("BEGIN").expect("open the read");
            let tables: i64 = reader
                .query_row("SELECT count(name) FROM sqlite_master", (), |row| {
                    row.get(0)
                })
                .expect("read inside the transaction");
            assert!(tables > 0, "the read touched the file, so SHARED is held");

            let outcome = tokio::time::timeout(
                Duration::from_secs(5),
                contender.conn().with_conn(|conn| {
                    let tx = super::super::begin_with_lock_retry(
                        conn,
                        crate::db::TransactionBehavior::Immediate,
                        |_| (),
                    )?;
                    tx.execute(
                        "INSERT INTO trusted_paths (path, kind, decision, decided_at)
                         VALUES ('/tmp/refused', 'dir', 'trusted', '2026-01-01T00:00:00Z')",
                        (),
                    )
                    .expect("RESERVED coexists with the reader, so the write lands");
                    super::super::commit_with_lock_retry(tx)
                }),
            )
            .await
            .expect("the contended commit must not hang");

            assert!(
                matches!(
                    outcome,
                    Err(SettingsError::LockRetryExhausted {
                        attempts: LOCK_RETRY_MAX_ATTEMPTS,
                        primary_code: 5 | 6,
                    })
                ),
                "{outcome:?}"
            );
            reader.execute_batch("ROLLBACK").expect("end the read");
            assert_eq!(
                contender
                    .trust_check("/tmp/refused")
                    .await
                    .expect("read back"),
                crate::TrustDecision::Unknown,
                "a commit that never landed stored its row"
            );
        }
    }
}
