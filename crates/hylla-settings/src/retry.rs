//! The `settings.db` write boundary's ONE busy/locked retry contract.
//!
//! Lives here, not beside any single repo, because every write path in this
//! crate races the same file: SQLite admits one writer, so an independent
//! handle — another process, another `SettingsDb` — can hold the write lock
//! while our autocommit statement runs. Two rival retry policies over one
//! database would be worse than none, so the bound, the classifier, the
//! backoff and the executor are defined exactly once and imported.

use std::{future::Future, time::Duration};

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
pub(crate) async fn execute_with_lock_retry<Execute, ExecuteFuture, OnRetry, RetryFuture>(
    mut execute: Execute,
    mut on_retry: OnRetry,
) -> Result<u64, libsql::Error>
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
            Err(error) => return Err(error),
        }
    }
    unreachable!("the bounded lock-retry loop always returns")
}
