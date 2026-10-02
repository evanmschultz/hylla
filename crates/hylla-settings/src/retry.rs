//! The `settings.db` write boundary's ONE busy/locked retry contract.
//!
//! Lives here, not beside any single repo, because writes in this crate race
//! the same file: SQLite admits one writer, so an independent handle — another
//! process, another `SettingsDb` — can hold the write lock while our autocommit
//! statement runs. Two rival retry policies over one database would be worse
//! than none, so the bound, the classifier, the backoff and the executor are
//! defined exactly once and imported by the write modules that use them.
//!
//! THREE exported shapes over that one core, differing only in what the
//! statement answers: an affected-rows execute, a row-returning query, and a
//! transaction BEGIN. The begin belongs here because an `IMMEDIATE` acquisition
//! takes the write lock and therefore CONTENDS exactly as a write does —
//! acquiring outside the budget would report a busy file as a server fault.
//!
//! Nothing here can make a module import it. The table in `budgeted_writes`
//! below is the set this test DRIVES, not the set the executor covers — a
//! budgeted fn may be absent from it, and a bare-execute fn is invisible to it,
//! so a missing row is a reviewer's job, never a failing one.

use std::{future::Future, num::NonZeroU32, time::Duration};

use hylla_config::{ConfigError, StorageWriteContention, storage_write::MAX_ATTEMPTS_KEY};
use libsql::{Connection, Transaction, TransactionBehavior};

use crate::error::SqliteCode;
use crate::{BackendError, SettingsError};

/// Attempt ceiling for one atomic autocommit statement.
///
/// The figure is HYLLA.md §9's storage-boundary clause — "a bounded
/// eight-execution budget, then fails loud" — not a number chosen here; §9 reads
/// as the FE section, so the clause is named rather than left to the heading.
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
pub(crate) fn is_retryable_lock(error: &libsql::Error) -> bool {
    is_busy_or_locked(SqliteCode::of(error))
}

/// What a failed attempt says about whether a fresh attempt can clear it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Failure {
    /// [`is_busy_or_locked`]: a rival holds the lock.
    Lock,
    /// A non-error code (`SQLITE_OK`, `SQLITE_ROW`, `SQLITE_DONE`) standing in
    /// for a failed step's real one.
    ///
    /// libsql builds a failed step's error from the connection's LATEST code,
    /// read after the step returns, so a statement another task runs on the
    /// same connection in between overwrites it — usually the very reader whose
    /// shared lock refused the write. The real failure is unknown; only a fresh
    /// attempt can learn it, so it spends the same budget a lock does.
    LostCode,
    /// Deterministic: a retry repeats it.
    Other,
}

fn classify(code: Option<SqliteCode>) -> Failure {
    if is_busy_or_locked(code) {
        return Failure::Lock;
    }
    match code.map(|code| code.primary) {
        Some(0 | 100 | 101) => Failure::LostCode,
        _ => Failure::Other,
    }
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

/// Yields first so a same-runtime lock holder can make progress, then sleeps a
/// capped exponential delay — a pure spin would starve the very writer we wait on.
async fn cooperative_lock_backoff(retry_number: u32) {
    tokio::task::yield_now().await;
    tokio::time::sleep(Duration::from_millis(backoff_delay_ms(retry_number))).await;
}

/// Runs `execute` until it succeeds, fails unretryably, or exhausts
/// [`LOCK_RETRY_MAX_ATTEMPTS`]; `on_retry` observes each retry decision.
///
/// `execute` MUST be one atomic statement: this re-runs it whole, so a
/// multi-statement caller would replay partial work.
///
/// Exhaustion is [`SettingsError::LockRetryExhausted`], not the raw driver
/// error: a caller — and every transport above it — must be able to tell an
/// exhausted contention budget from a server fault, and `Backend` is the
/// variant reserved for the latter.
pub(crate) async fn execute_with_lock_retry<Execute, ExecuteFuture, OnRetry, RetryFuture>(
    execute: Execute,
    on_retry: OnRetry,
) -> Result<u64, SettingsError>
where
    Execute: FnMut() -> ExecuteFuture,
    ExecuteFuture: Future<Output = Result<u64, libsql::Error>>,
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
/// The FIRST STEP is inside the budget and later steps are not, which is why
/// this returns the first row rather than the cursor. libsql's local `query`
/// steps the statement and STASHES the outcome, replaying it from the first
/// `next`, so a contended write reports its busy THERE — hand back an unstepped
/// cursor and the budget can never see the only error this statement has.
/// Retrying a later step would be worse than useless: it would replay a
/// statement whose earlier rows the caller already consumed.
///
/// One row is the whole answer: every PRODUCTION caller issues a statement keyed
/// on a primary key, so a second row cannot exist for the cursor to carry.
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
    mut query: Query,
    on_retry: OnRetry,
) -> Result<Option<libsql::Row>, SettingsError>
where
    Query: FnMut() -> QueryFuture,
    QueryFuture: Future<Output = Result<libsql::Rows, libsql::Error>>,
    OnRetry: FnMut(u32) -> RetryFuture,
    RetryFuture: Future<Output = ()>,
{
    run_with_lock_retry(
        || {
            let issued = query();
            async move {
                let mut rows = issued.await?;
                rows.next().await
            }
        },
        on_retry,
    )
    .await
}

/// The shape for a write whose caller decides by HOW MANY rows it changed: the
/// statement carries `RETURNING`, and the answer is the rows it returned.
///
/// The count [`execute_with_lock_retry`] answers is the CONNECTION's, read after
/// the statement: the handle is one connection shared across tasks, so a
/// statement another task finishes in between replaces it, and a write that
/// applied can read as one that matched nothing. The rows a statement returns
/// are its own.
///
/// Stepped to the end inside the budget, because an autocommit write commits on
/// its last step: a busy commit there rolls the write back and is retried like
/// any refusal, where a cursor dropped early would commit on reset and lose
/// that refusal unseen.
pub(crate) async fn count_returned_with_lock_retry<Query, QueryFuture, OnRetry, RetryFuture>(
    mut query: Query,
    on_retry: OnRetry,
) -> Result<u64, SettingsError>
where
    Query: FnMut() -> QueryFuture,
    QueryFuture: Future<Output = Result<libsql::Rows, libsql::Error>>,
    OnRetry: FnMut(u32) -> RetryFuture,
    RetryFuture: Future<Output = ()>,
{
    run_with_lock_retry(
        || {
            let issued = query();
            async move {
                let mut rows = issued.await?;
                let mut returned = 0;
                while rows.next().await?.is_some() {
                    returned += 1;
                }
                Ok(returned)
            }
        },
        on_retry,
    )
    .await
}

/// The DRAINING shape: answers the live cursor ALONGSIDE its first row, for a
/// list read whose answer is more rows than any single-row shape can carry.
///
/// A READ contends too. Under the shipped `journal_mode=delete` a rival holding
/// `EXCLUSIVE` refuses readers with the same busy/locked family a writer meets,
/// so a list that skipped this budget would report a lock that clears as
/// [`SettingsError::Backend`] — the variant reserved for server faults, which a
/// transport above answers as a fault rather than as contention.
///
/// The first step is INSIDE the budget for the reason
/// [`query_first_row_with_lock_retry`] gives: libsql stashes it and replays it
/// from the first `next`, so an unstepped cursor hides the only error the
/// statement has. The cursor comes back stepped-once so the caller continues on
/// the SAME statement — later steps are deliberately outside the budget,
/// because re-running the statement would replay rows the caller already took.
pub(crate) async fn query_cursor_with_lock_retry<Query, QueryFuture, OnRetry, RetryFuture>(
    mut query: Query,
    on_retry: OnRetry,
) -> Result<(libsql::Rows, Option<libsql::Row>), SettingsError>
where
    Query: FnMut() -> QueryFuture,
    QueryFuture: Future<Output = Result<libsql::Rows, libsql::Error>>,
    OnRetry: FnMut(u32) -> RetryFuture,
    RetryFuture: Future<Output = ()>,
{
    run_with_lock_retry(
        || {
            let issued = query();
            async move {
                let mut rows = issued.await?;
                let first = rows.next().await?;
                Ok((rows, first))
            }
        },
        on_retry,
    )
    .await
}

/// The BEGIN shape: an acquisition, not a statement, answering the open
/// [`libsql::Transaction`].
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
/// `COMMIT` needs under `journal_mode=delete`, and a page-cache spill can need
/// that upgrade SOONER than the commit. So a budget a statement inside the
/// transaction carries is NOT inert. TWO statements spend it in `migrate.rs`:
/// `commit_migration_tx`, driven to exhaustion by
/// `a_step_commit_exhausts_the_shared_budget_under_a_held_reader`, and
/// `record_dropped_env_names`' marker upsert, whose spill path no test drives.
/// A `DEFERRED` begin leaves the first write contending and
/// owing its own — a caller duty no type or test enforces, and no caller passes
/// `DEFERRED` today.
pub(crate) async fn begin_with_lock_retry<OnRetry, RetryFuture>(
    conn: &Connection,
    behavior: TransactionBehavior,
    on_retry: OnRetry,
) -> Result<Transaction, SettingsError>
where
    OnRetry: FnMut(u32) -> RetryFuture,
    RetryFuture: Future<Output = ()>,
{
    run_with_lock_retry(
        || conn.transaction_with_behavior(respell(&behavior)),
        on_retry,
    )
    .await
}

/// `TransactionBehavior` is neither `Copy` nor `Clone` and the executor re-runs
/// its argument, so each attempt needs its own value. Exhaustive by choice: a
/// new driver variant must fail to COMPILE rather than be silently remapped.
fn respell(behavior: &TransactionBehavior) -> TransactionBehavior {
    match behavior {
        TransactionBehavior::Deferred => TransactionBehavior::Deferred,
        TransactionBehavior::Immediate => TransactionBehavior::Immediate,
        TransactionBehavior::Exclusive => TransactionBehavior::Exclusive,
        TransactionBehavior::ReadOnly => TransactionBehavior::ReadOnly,
    }
}

/// The ONE retry loop, generic over what the statement answers.
///
/// Generic rather than duplicated per shape: two copies would be two policies
/// the moment one is edited, and the cap, the classifier and the exhaustion
/// variant are the contract — not the return type.
async fn run_with_lock_retry<Answer, Run, RunFuture, OnRetry, RetryFuture>(
    mut run: Run,
    mut on_retry: OnRetry,
) -> Result<Answer, SettingsError>
where
    Run: FnMut() -> RunFuture,
    RunFuture: Future<Output = Result<Answer, libsql::Error>>,
    OnRetry: FnMut(u32) -> RetryFuture,
    RetryFuture: Future<Output = ()>,
{
    for attempt in 1..=LOCK_RETRY_MAX_ATTEMPTS {
        let error = match run().await {
            Ok(answer) => return Ok(answer),
            Err(error) => error,
        };
        let code = SqliteCode::of(&error);
        match classify(code) {
            Failure::Other => return Err(SettingsError::Backend(BackendError::new(error))),
            Failure::Lock | Failure::LostCode if attempt < LOCK_RETRY_MAX_ATTEMPTS => {
                on_retry(attempt).await;
                cooperative_lock_backoff(attempt).await;
            }
            // Unknown failure at exhaustion: never reported as contention.
            Failure::LostCode => return Err(SettingsError::Backend(BackendError::new(error))),
            Failure::Lock => {
                let Some(code) = code else {
                    unreachable!("is_busy_or_locked admits only a failure carrying a code")
                };
                return Err(SettingsError::LockRetryExhausted {
                    attempts: attempt,
                    primary_code: code.primary,
                });
            }
        }
    }
    unreachable!("the bounded lock-retry loop always returns")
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

    fn backoff_after(&self, attempt: u32) -> Duration {
        let doublings = attempt.saturating_sub(1).min(31);
        self.base_backoff
            .checked_mul(1_u32 << doublings)
            .map_or(self.max_backoff, |d| d.min(self.max_backoff))
    }
}

/// The busy/locked primary code behind an open failure, or `None` for anything
/// a fresh attempt cannot clear.
///
/// Two shapes carry contention out of an open: a raw refusal from a statement
/// outside the per-statement cap (the pragma preamble and version read), and
/// the per-statement cap itself exhausted inside a migration step.
fn open_lock_code(error: &SettingsError) -> Option<i32> {
    match error {
        SettingsError::Backend(backend) => backend
            .code()
            .filter(|code| is_busy_or_locked(Some(*code)))
            .map(|code| code.primary),
        SettingsError::LockRetryExhausted { primary_code, .. } => Some(*primary_code),
        _ => None,
    }
}

/// Runs `open` fresh until it succeeds, fails on anything but contention, or
/// spends `budget`.
///
/// Each attempt is handed the pause that follows it, to spend as SQLite's own
/// lock wait. SQLite retries a refused lock every few milliseconds; one refusal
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
    mut open: Open,
) -> Result<T, SettingsError>
where
    Open: FnMut(Duration) -> OpenFuture,
    OpenFuture: Future<Output = Result<T, SettingsError>>,
{
    let mut waited = Duration::ZERO;
    let cap = budget.max_attempts.get();
    for attempt in 1..=cap {
        let pause = if attempt == cap {
            Duration::ZERO
        } else {
            budget.backoff_after(attempt)
        };
        let started = std::time::Instant::now();
        let error = match open(pause).await {
            Ok(opened) => return Ok(opened),
            Err(error) => error,
        };
        let Some(primary_code) = open_lock_code(&error) else {
            return Err(error);
        };
        if attempt == cap {
            return Err(SettingsError::OpenLockContended {
                attempts: attempt,
                waited_ms: u64::try_from(waited.as_millis()).unwrap_or(u64::MAX),
                primary_code,
            });
        }
        tokio::time::sleep(pause.saturating_sub(started.elapsed())).await;
        // A sleep already due may not suspend at all.
        tokio::task::yield_now().await;
        waited = waited.saturating_add(pause);
    }
    unreachable!("NonZeroU32 guarantees at least one attempt, and the last one returns")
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
    /// second-process shape, since a shared `Connection` would serialize instead
    /// of contending. The `TempDir` is returned because dropping it unlinks the
    /// file both handles are open on.
    pub(crate) async fn open_contending_pair() -> (tempfile::TempDir, SettingsDb, SettingsDb) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let holder = SettingsDb::open(&path).await.expect("open holder");
        let contender = SettingsDb::open(&path).await.expect("open contender");
        (dir, holder, contender)
    }

    /// Takes SQLite's RESERVED write lock and never releases it, so every
    /// attempt in the budget meets a real rival writer.
    pub(crate) async fn hold_write_lock_forever(holder: &SettingsDb) {
        holder
            .conn()
            .execute_batch("BEGIN IMMEDIATE")
            .await
            .expect("begin");
        holder
            .conn()
            .execute("DELETE FROM trusted_paths WHERE path = '/nobody'", ())
            .await
            .expect("take the reserved write lock");
    }

    /// Takes SQLite's EXCLUSIVE lock and never releases it, so a contending
    /// READ meets a real refusal.
    ///
    /// [`hold_write_lock_forever`]'s `RESERVED` is the wrong instrument for a
    /// reader: under `journal_mode=delete` a reserved writer still admits
    /// `SHARED`, so a read would simply SUCCEED and any retry test over it would
    /// pass without ever meeting a lock.
    pub(crate) async fn hold_exclusive_lock_forever(holder: &SettingsDb) {
        holder
            .conn()
            .execute_batch("BEGIN EXCLUSIVE")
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
    /// itself becomes between its retries: in rollback-journal mode a commit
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
            match holder.conn().execute_batch("COMMIT").await {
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

    use super::LOCK_RETRY_MAX_ATTEMPTS;
    use super::contention::{hold_write_lock_forever, open_contending_pair, release_write_lock};
    use crate::{SettingsDb, SettingsError};

    /// The cap is RULED, not tuned: HYLLA.md §9 binds the settings-DB write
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
        let holder = libsql::Builder::new_local(path.as_std_path())
            .build()
            .await
            .expect("build holder")
            .connect()
            .expect("connect holder");
        holder
            .execute_batch("BEGIN IMMEDIATE")
            .await
            .expect("begin");
        holder
            .execute("DELETE FROM trusted_paths WHERE path = '/nobody'", ())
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
            Ok(_) => panic!("expected LockRetryExhausted, got a migrated db out of a locked file"),
        }
    }

    /// A current-schema `settings.db` plus a RAW second connection holding its
    /// EXCLUSIVE lock — a write transaction in its commit phase, the state a
    /// rival process is in when an open's version read is refused. `RESERVED`
    /// would not do: a current file's open only reads, and a reserved writer
    /// still admits readers.
    async fn current_file_with_exclusive_holder()
    -> (tempfile::TempDir, Utf8PathBuf, libsql::Connection) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        drop(
            SettingsDb::open(&path)
                .await
                .expect("migrate the file current"),
        );
        let holder = libsql::Builder::new_local(path.as_std_path())
            .build()
            .await
            .expect("build holder")
            .connect()
            .expect("connect holder");
        holder
            .execute_batch("BEGIN EXCLUSIVE")
            .await
            .expect("take the exclusive lock");
        (dir, path, holder)
    }

    fn budget(attempts: u32, base_ms: u64, max_ms: u64) -> super::OpenLockBudget {
        super::OpenLockBudget::new(
            std::num::NonZeroU32::new(attempts).expect("nonzero"),
            Duration::from_millis(base_ms),
            Duration::from_millis(max_ms),
        )
    }

    /// A second process opening a `settings.db` another holds mid-write must
    /// WAIT for the lock inside its declared budget, not die at open — the CLI,
    /// the desktop app and the MCP server all share the file. The handle is
    /// USED afterwards, and the elapsed time proves the lock was really met.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn open_waits_out_a_held_lock_released_inside_the_declared_budget() {
        let (_dir, path, holder) = current_file_with_exclusive_holder().await;
        let hold = Duration::from_millis(200);
        let started = std::time::Instant::now();

        let (opened, released) = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(
                SettingsDb::open_with_lock_budget(&path, budget(40, 5, 25)),
                async {
                    tokio::time::sleep(hold).await;
                    holder.execute_batch("COMMIT").await
                }
            )
        })
        .await
        .expect("the contended open must not hang");
        released.expect("release the exclusive lock");
        let db = opened.expect("a lock released inside the budget must open");

        assert!(
            started.elapsed() >= hold,
            "the open finished before the lock was released, so it never met it"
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

    /// A writer that holds the file almost all the time, as a serve making many
    /// edits does when each commit waits on a slow disk sync, still leaves
    /// gaps. An open must take one that falls inside its budget, not only one
    /// that happens to line up with a try.
    ///
    /// Budget pauses of 10, 20, 40, 80, 160, 320 and 500 ms put its tries near
    /// 0, 10, 30, 70, 150, 310, 630 and 1130 ms. The only gap here is 380 to
    /// 460 ms, between two tries and wide of both.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_open_takes_a_gap_that_falls_between_its_tries() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        drop(
            SettingsDb::open(&path)
                .await
                .expect("migrate the file current"),
        );
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let (held, holding) = std::sync::mpsc::channel();
        let writer = {
            let (path, stop) = (path.clone(), stop.clone());
            std::thread::spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .build()
                    .expect("runtime");
                rt.block_on(async {
                    let conn = libsql::Builder::new_local(path.as_std_path())
                        .build()
                        .await
                        .expect("build writer")
                        .connect()
                        .expect("connect writer");
                    conn.execute_batch("BEGIN EXCLUSIVE")
                        .await
                        .expect("take the lock");
                    let from = std::time::Instant::now();
                    held.send(()).expect("report the hold");
                    std::thread::sleep(
                        (from + Duration::from_millis(380))
                            .saturating_duration_since(std::time::Instant::now()),
                    );
                    conn.execute_batch("COMMIT").await.expect("open the gap");
                    std::thread::sleep(Duration::from_millis(80));
                    // Refused only while the open is reading, which ends it.
                    while !stop.load(Ordering::SeqCst)
                        && conn.execute_batch("BEGIN EXCLUSIVE").await.is_err()
                    {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    while !stop.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    // Nothing is held when the open ended inside the gap.
                    let _ = conn.execute_batch("COMMIT").await;
                });
            })
        };
        holding
            .recv_timeout(Duration::from_secs(10))
            .expect("the writer took the lock");

        let opened = SettingsDb::open_with_lock_budget(&path, budget(8, 10, 500)).await;
        stop.store(true, Ordering::SeqCst);
        writer.join().expect("writer thread");
        opened.expect("an open whose only gap falls between two of its tries");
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

    /// SQLite's busy code, the retryable family's representative.
    fn locked() -> libsql::Error {
        libsql::Error::SqliteFailure(5, "database is locked".into())
    }

    /// A constraint violation — the caller's own fault, never contention.
    fn constraint() -> libsql::Error {
        libsql::Error::SqliteFailure(19, "constraint failed".into())
    }

    /// The row-returning shape exhausts the SAME budget as the affected-rows one
    /// and reports the SAME typed variant: a caller cannot answer 503 for a
    /// contention it cannot distinguish from a server fault, and the two shapes
    /// answering differently would make the transport's mapping shape-dependent.
    #[tokio::test]
    async fn query_lock_retry_exhausts_the_shared_cap_with_the_typed_variant() {
        let calls = std::cell::Cell::new(0_u32);
        let outcome = super::query_first_row_with_lock_retry(
            || {
                calls.set(calls.get() + 1);
                std::future::ready(Err::<libsql::Rows, _>(locked()))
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

    /// A non-lock failure is the caller's, so it surfaces UNRETRIED as `Backend`:
    /// retrying a constraint violation burns the budget on an outcome that cannot
    /// change, and hides the real fault behind an exhaustion report.
    #[tokio::test]
    async fn query_lock_retry_passes_a_non_lock_error_through_as_backend_at_once() {
        let calls = std::cell::Cell::new(0_u32);
        let outcome = super::query_first_row_with_lock_retry(
            || {
                calls.set(calls.get() + 1);
                std::future::ready(Err::<libsql::Rows, _>(constraint()))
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

    fn lost(code: i32) -> libsql::Error {
        libsql::Error::SqliteFailure(code, "not an error".into())
    }

    /// A lost code is retried, so the fresh attempt reports what really
    /// happened — here the write succeeding once the rival is gone.
    #[tokio::test]
    async fn a_lost_code_retries_so_the_next_attempt_reports_the_real_outcome() {
        for code in [0, 100, 101] {
            let calls = std::cell::Cell::new(0_u32);
            let affected = super::execute_with_lock_retry(
                || {
                    calls.set(calls.get() + 1);
                    std::future::ready(if calls.get() == 1 {
                        Err(lost(code))
                    } else {
                        Ok(1)
                    })
                },
                |_| std::future::ready(()),
            )
            .await
            .unwrap_or_else(|e| panic!("code {code}: lost code must be retried, got {e:?}"));
            assert_eq!(affected, 1, "code {code}");
            assert_eq!(calls.get(), 2, "code {code}: exactly one retry");
        }
    }

    /// Still lost when the budget runs out: the failure is unknown, so it is
    /// returned raw — calling it contention would hide a real fault behind a
    /// lock nobody showed was there.
    #[tokio::test]
    async fn a_code_still_lost_at_exhaustion_is_returned_raw_never_called_contention() {
        let calls = std::cell::Cell::new(0_u32);
        let outcome = super::execute_with_lock_retry(
            || {
                calls.set(calls.get() + 1);
                std::future::ready(Err::<u64, _>(lost(101)))
            },
            |_| std::future::ready(()),
        )
        .await;
        assert!(
            matches!(
                outcome,
                Err(SettingsError::Backend(ref backend))
                    if backend.code().map(|code| code.primary) == Some(101)
            ),
            "got {outcome:?}"
        );
        assert_eq!(
            calls.get(),
            LOCK_RETRY_MAX_ATTEMPTS,
            "bounded by the budget"
        );
    }

    /// A genuine failure hidden behind a lost code surfaces on the retry,
    /// unretried from there.
    #[tokio::test]
    async fn a_genuine_failure_behind_a_lost_code_surfaces_on_the_retry() {
        let calls = std::cell::Cell::new(0_u32);
        let outcome = super::execute_with_lock_retry(
            || {
                calls.set(calls.get() + 1);
                std::future::ready(Err::<u64, _>(if calls.get() == 1 {
                    lost(0)
                } else {
                    constraint()
                }))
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
            "got {outcome:?}"
        );
        assert_eq!(calls.get(), 2);
    }

    fn classify_driver(error: &libsql::Error) -> super::Failure {
        super::classify(super::SqliteCode::of(error))
    }

    #[test]
    fn lock_families_lost_codes_and_deterministic_failures_classify_apart() {
        for code in [5, 6, 261, 262, 517] {
            assert_eq!(classify_driver(&lost(code)), super::Failure::Lock, "{code}");
        }
        for code in [0, 100, 101] {
            assert_eq!(
                classify_driver(&lost(code)),
                super::Failure::LostCode,
                "{code}"
            );
        }
        // -256 masks to primary 0: only the sign keeps it from reading as a
        // lost code, so it pins that a negative marker carries no code at all.
        for code in [1, 11, 19, 787, -1, -256, -251] {
            assert_eq!(
                classify_driver(&lost(code)),
                super::Failure::Other,
                "{code}"
            );
        }
        assert_eq!(
            classify_driver(&libsql::Error::Misuse("x".into())),
            super::Failure::Other
        );
    }

    /// The classifiers read the pair, so the split itself is the contract the
    /// driver seam must honour: the family is the low byte, the extended code
    /// is kept whole, and a driver-internal negative marker is no code.
    #[test]
    fn a_driver_code_splits_into_its_primary_family_and_extended_kind() {
        for (extended, primary) in [(5, 5), (261, 5), (517, 5), (262, 6), (1555, 19), (2067, 19)] {
            assert_eq!(
                super::SqliteCode::of(&lost(extended)),
                Some(super::SqliteCode { primary, extended }),
                "{extended}"
            );
        }
        for marker in [-1, -250, -256] {
            assert_eq!(super::SqliteCode::of(&lost(marker)), None, "{marker}");
        }
        assert_eq!(
            super::SqliteCode::of(&libsql::Error::Misuse("x".into())),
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
    /// Prepared outside the race because these setups open transactions, and
    /// two transactions begun on one shared connection collide ("cannot start
    /// a transaction within a transaction") — a separate defect, not the one
    /// this list guards.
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

    /// The counted writes whose setup cannot share the race; every one reads
    /// its own RETURNING rows, like those in [`counted_writes`].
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
    /// nothing, whatever the other callers' statements changed meanwhile. The
    /// connection's own count is replaced by any statement another task
    /// finishes in between, so a write deciding by it misreports under exactly
    /// this load.
    ///
    /// A race, so a net rather than a proof: a write reverted to the
    /// connection's count fails only on the runs where another task's
    /// statement lands between its step and the count.
    /// [`every_counted_write_answers_its_own_hit_and_miss`] is the proof.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn one_handle_shared_by_concurrent_callers_counts_each_write_as_its_own() {
        const TASKS: usize = 4;
        const ROUNDS: usize = 400;
        let db = SettingsDb::open_in_memory().await.expect("open");
        let tag = |task: usize, round: usize, name: &str| format!("t{task}-r{round}-{name}");
        for task in 0..TASKS {
            for round in 0..ROUNDS {
                for write in prepared_writes() {
                    let tag = tag(task, round, write.name);
                    (write.prepare)(db.clone(), tag.clone())
                        .await
                        .unwrap_or_else(|e| panic!("{tag}: prepare: {e}"));
                }
            }
        }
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

    /// A row-returning write meets contention at its FIRST STEP, and that step is
    /// inside the budget.
    ///
    /// libsql's local `query` steps the statement and STASHES the outcome, so the
    /// busy is replayed by the first `next`. A shape that hands back unstepped
    /// rows therefore resolves `Ok` on attempt one and leaks the lock as
    /// `Backend` — the variant reserved for server faults, which no transport
    /// above can answer 503 for.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn query_first_row_lock_retry_exhausts_the_cap_on_a_real_returning_update() {
        let (_dir, holder, contender) = open_contending_pair().await;
        seed_bound_session(&holder).await;
        hold_write_lock_forever(&holder).await;

        let outcome = tokio::time::timeout(
            Duration::from_secs(5),
            super::query_first_row_with_lock_retry(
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
            super::query_first_row_with_lock_retry(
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

            let acquire = async {
                match route {
                    "shape" => {
                        super::begin_with_lock_retry(
                            contender.conn(),
                            libsql::TransactionBehavior::Immediate,
                            |_| std::future::ready(()),
                        )
                        .await
                    }
                    _ => crate::migrate::begin_migration_tx(contender.conn()).await,
                }
            };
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
                Ok(_) => panic!("{route}: expected LockRetryExhausted, got an open transaction"),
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

        let retries = std::cell::Cell::new(0_u32);
        let tx = tokio::time::timeout(
            Duration::from_secs(5),
            super::begin_with_lock_retry(
                contender.conn(),
                libsql::TransactionBehavior::Immediate,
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
        .expect("the contended begin must not hang")
        .expect("a lock clearing inside the budget must open the transaction");

        assert!(retries.get() >= 2, "the lock must really have been met");
        tx.execute(
            "INSERT INTO trusted_paths (path, kind, decision, decided_at)
             VALUES ('/tmp/begun', 'dir', 'trusted', '2026-01-01T00:00:00Z')",
            (),
        )
        .await
        .expect("the returned transaction must hold a usable write lock");
        tx.commit().await.expect("commit");

        assert_eq!(
            holder.trust_check("/tmp/begun").await.expect("read back"),
            crate::TrustDecision::Trusted
        );
    }
}
