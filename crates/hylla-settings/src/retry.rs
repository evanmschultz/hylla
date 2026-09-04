//! The `settings.db` write boundary's ONE busy/locked retry contract.
//!
//! Lives here, not beside any single repo, because every write path in this
//! crate races the same file: SQLite admits one writer, so an independent
//! handle — another process, another `SettingsDb` — can hold the write lock
//! while our autocommit statement runs. Two rival retry policies over one
//! database would be worse than none, so the bound, the classifier, the
//! backoff and the executor are defined exactly once and imported.

use std::{future::Future, time::Duration};

use crate::SettingsError;

/// Attempt ceiling for one atomic autocommit statement (HYLLA.md §9).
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
    mut execute: Execute,
    mut on_retry: OnRetry,
) -> Result<u64, SettingsError>
where
    Execute: FnMut() -> ExecuteFuture,
    ExecuteFuture: Future<Output = Result<u64, libsql::Error>>,
    OnRetry: FnMut(u32) -> RetryFuture,
    RetryFuture: Future<Output = ()>,
{
    for attempt in 1..=LOCK_RETRY_MAX_ATTEMPTS {
        match execute().await {
            Ok(affected) => return Ok(affected),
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
    use std::sync::Arc;
    use std::time::Duration;

    use camino::Utf8PathBuf;
    use tokio::sync::Barrier;

    use super::is_retryable_lock;
    use crate::SettingsDb;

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
}
