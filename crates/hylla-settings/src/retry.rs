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

use std::{future::Future, time::Duration};

use libsql::{Connection, Transaction, TransactionBehavior};

use crate::SettingsError;

/// Attempt ceiling for one atomic autocommit statement.
///
/// The figure is HYLLA.md §9's storage-boundary clause — "a bounded
/// eight-execution budget, then fails loud" — not a number chosen here; §9 reads
/// as the FE section, so the clause is named rather than left to the heading.
///
/// Bounded so a genuinely stuck lock stays a LOUD failure; an unbounded loop
/// would convert a visible error into a hang.
pub(crate) const LOCK_RETRY_MAX_ATTEMPTS: u32 = 8;

/// True only for SQLite's busy/locked family.
///
/// Primary code masked out of the extended code; a NEGATIVE code is a libsql
/// internal marker rather than an SQLite result, so it is never retryable.
/// Everything else — constraint, corruption, misuse — must surface unretried.
pub(crate) fn is_retryable_lock(error: &libsql::Error) -> bool {
    matches!(
        error,
        libsql::Error::SqliteFailure(code, _)
            if *code >= 0 && matches!(*code & 0xff, 5 | 6)
    )
}

/// Yields first so a same-runtime lock holder can make progress, then sleeps a
/// capped exponential delay — a pure spin would starve the very writer we wait on.
async fn cooperative_lock_backoff(retry_number: u32) {
    tokio::task::yield_now().await;
    let delay_ms = 1_u64 << retry_number.saturating_sub(1).min(4);
    tokio::time::sleep(Duration::from_millis(delay_ms)).await;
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
/// transaction whole. Under `IMMEDIATE` the write lock is held from here on, so
/// no rival WRITER can make those statements busy — but that closes one axis
/// only: a READER holding `SHARED` still refuses the `RESERVED`-to-`EXCLUSIVE`
/// upgrade `COMMIT` needs under `journal_mode=delete`, so a budget a statement
/// inside the transaction carries is NOT inert. `commit_migration_tx` spends
/// exactly that one, driven to exhaustion by
/// `a_step_commit_exhausts_the_shared_budget_under_a_held_reader` (both
/// `migrate.rs`). A `DEFERRED` begin leaves the first write contending and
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
        match run().await {
            Ok(answer) => return Ok(answer),
            Err(error) if is_retryable_lock(&error) && attempt < LOCK_RETRY_MAX_ATTEMPTS => {
                on_retry(attempt).await;
                cooperative_lock_backoff(attempt).await;
            }
            Err(error) if is_retryable_lock(&error) => {
                let libsql::Error::SqliteFailure(code, _) = error else {
                    unreachable!("is_retryable_lock admits only SqliteFailure")
                };
                return Err(SettingsError::LockRetryExhausted {
                    attempts: attempt,
                    primary_code: code & 0xff,
                });
            }
            Err(error) => return Err(SettingsError::Backend(error)),
        }
    }
    unreachable!("the bounded lock-retry loop always returns")
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::Arc;
    use std::time::Duration;

    use camino::Utf8PathBuf;
    use serde_json::json;
    use tokio::sync::Barrier;

    use super::{LOCK_RETRY_MAX_ATTEMPTS, is_retryable_lock};
    use crate::{SettingsDb, SettingsError};

    /// Two INDEPENDENT file-backed handles on one `settings.db` — the
    /// second-process shape, since a shared `Connection` would serialize instead
    /// of contending. The `TempDir` is returned because dropping it unlinks the
    /// file both handles are open on.
    async fn open_contending_pair() -> (tempfile::TempDir, SettingsDb, SettingsDb) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let holder = SettingsDb::open(&path).await.expect("open holder");
        let contender = SettingsDb::open(&path).await.expect("open contender");
        (dir, holder, contender)
    }

    /// Commits the holder's transaction, tolerating the reader the CONTENDER
    /// itself becomes between its retries: in rollback-journal mode a commit
    /// upgrades to EXCLUSIVE and is refused while any shared lock is held, so a
    /// single `COMMIT` here would fail on the retrying path it exists to
    /// exercise. Bounded and far shorter than the contender's own budget.
    async fn release_write_lock(holder: &SettingsDb) {
        for _ in 0..30 {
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

    /// Runs `contend` against a write lock the `holder` really holds, released
    /// INSIDE the retry budget.
    ///
    /// The contending task signals immediately before its statement, so it meets
    /// a lock that is still held rather than hoping two writes overlap; the hold
    /// is then shorter than [`LOCK_RETRY_MAX_ATTEMPTS`]' cumulative backoff, so
    /// only a retrying path survives it. Every wait is bounded, so a bare path
    /// FAILS instead of hanging — a hang is an unfinished run, not a refutation.
    async fn race_a_real_second_connection_lock<Contend, ContendFuture, Outcome>(
        holder: &SettingsDb,
        contender: SettingsDb,
        contend: Contend,
    ) -> Outcome
    where
        Contend: FnOnce(SettingsDb) -> ContendFuture + Send + 'static,
        ContendFuture: Future<Output = Outcome> + Send,
        Outcome: Send + 'static,
    {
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

        let at_write = Arc::new(Barrier::new(2));
        let task_at_write = Arc::clone(&at_write);
        let task = tokio::spawn(async move {
            task_at_write.wait().await;
            contend(contender).await
        });
        at_write.wait().await;
        tokio::time::sleep(Duration::from_millis(5)).await;
        release_write_lock(holder).await;

        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("the contended write must not hang")
            .expect("join contender")
    }

    /// A contended `trust_set` lands a durable row instead of surfacing the
    /// locked-database error as a caller-visible failure.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn trust_set_survives_a_real_second_connection_lock() {
        let (_dir, holder, contender) = open_contending_pair().await;
        race_a_real_second_connection_lock(&holder, contender, |db| async move {
            db.trust_set(
                "/tmp/contended-trust",
                crate::TrustKind::Dir,
                crate::TrustDecision::Trusted,
            )
            .await
        })
        .await
        .expect("the contended trust_set must succeed once the holder commits");

        assert_eq!(
            holder
                .trust_check("/tmp/contended-trust")
                .await
                .expect("read back"),
            crate::TrustDecision::Trusted
        );
    }

    /// A contended `event_append` lands a durable row; the workflow event log is
    /// append-only, so a dropped lock error is a lost event.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn event_append_survives_a_real_second_connection_lock() {
        let (_dir, holder, contender) = open_contending_pair().await;
        race_a_real_second_connection_lock(&holder, contender, |db| async move {
            db.event_append(&crate::EventRow {
                id: "e1".into(),
                ts_ms: 1,
                scope: "run".into(),
                run_id: Some("r".into()),
                workflow: Some("wf".into()),
                step_key: None,
                name: "run_started".into(),
                payload: serde_json::Value::Null,
            })
            .await
        })
        .await
        .expect("the contended event_append must succeed once the holder commits");

        let log = holder
            .events_after(None, None, None)
            .await
            .expect("read back");
        assert_eq!(log.items.len(), 1);
    }

    /// A contended `skills_set` lands a durable row.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn skills_set_survives_a_real_second_connection_lock() {
        let (_dir, holder, contender) = open_contending_pair().await;
        race_a_real_second_connection_lock(&holder, contender, |db| async move {
            db.skills_set("onboarding", "# body").await
        })
        .await
        .expect("the contended skills_set must succeed once the holder commits");

        assert!(
            holder
                .skills_get("onboarding")
                .await
                .expect("read back")
                .is_some()
        );
    }

    /// `harness_delete` reaches the executor through a helper shared with the
    /// upsert path, so call-site inspection was its only guarantee; this makes it
    /// an observable.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn harness_delete_survives_a_real_second_connection_lock() {
        let (_dir, holder, contender) = open_contending_pair().await;
        holder
            .seed_default_harness_profiles()
            .await
            .expect("seed rows to delete");

        let removed = race_a_real_second_connection_lock(&holder, contender, |db| async move {
            db.harness_delete("claude").await
        })
        .await
        .expect("the contended harness_delete must succeed once the holder commits");

        assert!(removed);
        assert!(
            holder
                .harness_get("claude")
                .await
                .expect("read back")
                .is_none()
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

    /// A REAL lock that clears inside the budget yields the TOFU bind — the arm a
    /// retry that classified correctly but never recovered would still fail.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn trust_acquire_first_write_binds_once_a_real_lock_clears() {
        let (_dir, holder, contender) = open_contending_pair().await;
        holder
            .trust_set(
                "/tmp/clearing-acquire",
                crate::TrustKind::Dir,
                crate::TrustDecision::Trusted,
            )
            .await
            .expect("seed the trusted root");

        let acquired = race_a_real_second_connection_lock(&holder, contender, |db| async move {
            db.trust_acquire_first_write("/tmp/clearing-acquire", "art")
                .await
        })
        .await
        .expect("the contended acquire must succeed once the holder commits");

        assert!(acquired.first, "the winner takes the TOFU bind");
        assert_eq!(
            holder
                .trust_binding("/tmp/clearing-acquire")
                .await
                .expect("read back"),
            crate::TrustBinding::Trusted {
                root: "/tmp/clearing-acquire".into(),
                bound_artifact: Some("art".into()),
            }
        );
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
                Box::pin(async move { db.prompt_upsert("fn", "summarize", "body").await })
            }),
            ("prompt_delete", |db| {
                Box::pin(async move { db.prompt_delete("fn", "summarize").await.map(|_| ()) })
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

    /// Takes SQLite's RESERVED write lock and never releases it, so every
    /// attempt in the budget meets a real rival writer.
    async fn hold_write_lock_forever(holder: &SettingsDb) {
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
                Err(SettingsError::Backend(libsql::Error::SqliteFailure(19, _)))
            ),
            "a constraint failure must surface as Backend"
        );
        assert_eq!(calls.get(), 1, "a non-lock error must not be retried");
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
