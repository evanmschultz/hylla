//! Declared lock contention policy for the corpus and `work.db`: the shared
//! [`hylla_sqlite::LockPolicy`], under this store's error type.
//!
//! Storage compiles NO number here. The caller resolves the policy from its
//! own declaration (`hylla_config`'s `storage.write.*` keys) and hands it in;
//! an unconfigured store neither
//! waits nor retries, and reports a rival's lock as
//! [`SqliteError::WriteContentionUndeclared`], naming the absent declaration
//! rather than inventing a bound.

use std::future::Future;
use std::num::NonZeroU32;
use std::time::Duration;

use hylla_sqlite::LockPolicy;
use hylla_sqlite::contention::{Refusal, RetryCounters, Stopped, retry_on_lock_observed};

use crate::SqliteError;

/// A validated contention declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteContention(LockPolicy);

impl WriteContention {
    /// Builds a policy; see [`LockPolicy::new`].
    ///
    /// # Errors
    /// [`SqliteError::InvalidWriteContention`] for anything
    /// [`LockPolicy::new`] refuses.
    pub fn new(
        busy_timeout: Duration,
        max_attempts: NonZeroU32,
        base_backoff: Duration,
        max_backoff: Duration,
    ) -> Result<Self, SqliteError> {
        LockPolicy::new(busy_timeout, max_attempts, base_backoff, max_backoff)
            .map(Self)
            .map_err(invalid)
    }

    /// [`new`](Self::new) over the millisecond integers a host's declaration
    /// resolves to.
    ///
    /// # Errors
    /// Everything [`new`](Self::new) refuses, plus
    /// [`SqliteError::InvalidWriteContention`] for zero attempts.
    pub fn from_millis(
        busy_timeout_ms: u32,
        max_attempts: u32,
        base_backoff_ms: u64,
        max_backoff_ms: u64,
    ) -> Result<Self, SqliteError> {
        LockPolicy::from_millis(
            busy_timeout_ms,
            max_attempts,
            base_backoff_ms,
            max_backoff_ms,
        )
        .map(Self)
        .map_err(invalid)
    }

    /// SQLite in-statement lock wait.
    #[must_use]
    pub fn busy_timeout(&self) -> Duration {
        self.0.busy_timeout()
    }

    /// Fresh-transaction attempts, the first included.
    #[must_use]
    pub fn max_attempts(&self) -> NonZeroU32 {
        self.0.max_attempts()
    }

    /// Sleep before the second attempt.
    #[must_use]
    pub fn base_backoff(&self) -> Duration {
        self.0.base_backoff()
    }

    /// Ceiling on any single sleep.
    #[must_use]
    pub fn max_backoff(&self) -> Duration {
        self.0.max_backoff()
    }

    /// The shared policy this declaration is.
    #[must_use]
    pub fn policy(&self) -> LockPolicy {
        self.0
    }
}

impl From<LockPolicy> for WriteContention {
    fn from(policy: LockPolicy) -> Self {
        Self(policy)
    }
}

fn invalid(refused: hylla_sqlite::InvalidLockPolicy) -> SqliteError {
    SqliteError::InvalidWriteContention {
        detail: refused.detail,
    }
}

/// Reads the PRIMARY result code so extended forms (`SQLITE_BUSY_SNAPSHOT`,
/// `SQLITE_BUSY_TIMEOUT`, `SQLITE_LOCKED_SHAREDCACHE`, …) classify with their
/// family. A non-error code (`SQLITE_OK`, `SQLITE_ROW`, `SQLITE_DONE`) standing
/// in for a failed step's real one names no failure at all, so only a fresh
/// attempt can learn it.
/// Whether [`with_lock_retry`] would try `err` again: a held lock or a lost
/// result code, never a fault in the data.
pub(crate) fn retries(err: &SqliteError) -> bool {
    !matches!(classify(err), Refusal::Final)
}

fn classify(err: &SqliteError) -> Refusal {
    match err {
        SqliteError::Backend(source) => match source.code().map(|code| code.primary) {
            Some(5 | 6) => Refusal::Lock,
            Some(0 | 100 | 101) => Refusal::Unknown,
            _ => Refusal::Final,
        },
        _ => Refusal::Final,
    }
}

/// Shared by a store and its clones. The policy is still read per operation.
#[cfg(not(test))]
#[derive(Clone, Default)]
pub(crate) struct RetryContext {
    pub(crate) counters: RetryCounters,
}

#[cfg(test)]
#[derive(Clone, Default)]
pub(crate) struct RetryContext {
    pub(crate) counters: RetryCounters,
    pub(crate) backoff: std::sync::Arc<std::sync::OnceLock<FakeBackoff>>,
}

/// Runs `attempt` on fresh state until it succeeds, fails deterministically,
/// or lock contention outlives `policy`.
///
/// Exhaustion on a lock is [`SqliteError::WriteContention`] naming `database`,
/// never the raw backend error, so a caller can tell "a rival held the lock"
/// from "the write is wrong". A lost code is retried like a lock, but one that
/// is still lost when the attempts run out, or that meets no declared policy,
/// returns as the raw backend error: calling an unknown failure contention
/// would hide a real fault behind a lock the store cannot show was there.
pub(crate) async fn with_lock_retry<T, F, Fut>(
    policy: Option<&WriteContention>,
    database: &str,
    context: Option<&RetryContext>,
    attempt: F,
) -> Result<T, SqliteError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, SqliteError>>,
{
    let lock_backend = |err: SqliteError| match err {
        SqliteError::Backend(source) => source,
        other => unreachable!("only a backend failure classifies as a lock: {other:?}"),
    };
    let policy = policy.map(|p| &p.0);
    let counters = context.map(|ctx| &ctx.counters);
    #[cfg(not(test))]
    let result = retry_on_lock_observed(policy, counters, classify, attempt).await;
    #[cfg(test)]
    let result = match context.and_then(|ctx| ctx.backoff.get()) {
        Some(wait) => {
            hylla_sqlite::contention::retry_with_backoff(policy, counters, classify, attempt, wait)
                .await
        }
        None => retry_on_lock_observed(policy, counters, classify, attempt).await,
    };
    match result {
        Ok(value) => Ok(value),
        Err(Stopped::Final(err)) => Err(err),
        Err(Stopped::Exhausted { attempts, last }) => Err(SqliteError::WriteContention {
            database: database.to_owned(),
            attempts,
            source: lock_backend(last),
        }),
        Err(Stopped::Undeclared(last)) => Err(SqliteError::WriteContentionUndeclared {
            database: database.to_owned(),
            source: lock_backend(last),
        }),
    }
}

/// Synchronous acquisition for a paired turn that already owns both connections.
pub(crate) fn begin_immediate(
    conn: &rusqlite::Connection,
    policy: Option<LockPolicy>,
    database: &str,
    counters: Option<&RetryCounters>,
) -> Result<(), SqliteError> {
    conn.busy_timeout(policy.map_or(Duration::ZERO, |p| p.busy_timeout()))?;
    let attempts = policy.map_or(1, |p| p.max_attempts().get());
    for attempt in 1..=attempts {
        let error = match conn.execute_batch("BEGIN IMMEDIATE") {
            Ok(()) => return Ok(()),
            Err(error) => SqliteError::from(error),
        };
        let refusal = classify(&error);
        if refusal == Refusal::Final {
            return Err(error);
        }
        if attempt == attempts || policy.is_none() {
            let stopped = match policy {
                Some(_) => Stopped::Exhausted {
                    attempts: attempt,
                    last: error,
                },
                None => Stopped::Undeclared(error),
            };
            if let Some(counters) = counters {
                counters.record_stop(&stopped);
            }
            return Err(match stopped {
                Stopped::Exhausted {
                    attempts,
                    last: SqliteError::Backend(source),
                } if refusal == Refusal::Lock => SqliteError::WriteContention {
                    database: database.into(),
                    attempts,
                    source,
                },
                Stopped::Undeclared(SqliteError::Backend(source)) if refusal == Refusal::Lock => {
                    SqliteError::WriteContentionUndeclared {
                        database: database.into(),
                        source,
                    }
                }
                Stopped::Exhausted { last, .. }
                | Stopped::Undeclared(last)
                | Stopped::Final(last) => last,
            });
        }
        if let Some(policy) = policy {
            std::thread::sleep(hylla_sqlite::contention::backoff_after(
                policy.base_backoff(),
                policy.max_backoff(),
                attempt,
            ));
        }
        if let Some(counters) = counters {
            counters.record_retry(refusal);
        }
    }
    unreachable!("a nonzero acquisition budget returns on its final attempt")
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct FakeBackoff {
    delays: std::sync::Mutex<Vec<Duration>>,
    rival: std::sync::Mutex<Option<(Duration, rusqlite::Connection)>>,
}

#[cfg(test)]
impl FakeBackoff {
    pub(crate) fn delays(&self) -> Vec<Duration> {
        self.delays.lock().unwrap().clone()
    }

    pub(crate) fn release_at(&self, at: Duration, rival: rusqlite::Connection) {
        *self.rival.lock().unwrap() = Some((at, rival));
    }
}

#[cfg(test)]
impl hylla_sqlite::contention::Backoff for FakeBackoff {
    async fn wait(&self, delay: Duration) {
        let mut delays = self.delays.lock().unwrap();
        delays.push(delay);
        let elapsed: Duration = delays.iter().sum();
        let mut rival = self.rival.lock().unwrap();
        if let Some((_, conn)) = rival.take_if(|(at, _)| elapsed >= *at) {
            conn.execute_batch("COMMIT").unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(base_ms: u64, max_ms: u64) -> WriteContention {
        WriteContention::new(
            Duration::from_millis(0),
            NonZeroU32::new(4).unwrap(),
            Duration::from_millis(base_ms),
            Duration::from_millis(max_ms),
        )
        .unwrap()
    }

    fn driver_failure(code: i32) -> rusqlite::Error {
        rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(code), None)
    }

    fn failure(code: i32) -> SqliteError {
        SqliteError::from(driver_failure(code))
    }

    fn drift() -> SqliteError {
        SqliteError::CasDrift {
            id: hylla_model::NodeIdBuilder::new(&hylla_model::corpus_concept_namespace())
                .segment("x")
                .build(),
            cause: hylla_storage::CasDriftCause::AnchorDrift,
            detail: String::new(),
        }
    }

    #[test]
    fn lock_families_lost_codes_and_deterministic_failures_classify_apart() {
        for code in [5, 6, 261, 517, 773, 262] {
            assert_eq!(classify(&failure(code)), Refusal::Lock, "code {code}");
        }
        for code in [0, 100, 101] {
            assert_eq!(classify(&failure(code)), Refusal::Unknown, "code {code}");
        }
        // -251 masks to primary 5 and -256 to 0: only the sign keeps a
        // driver-internal marker from reading as a lock or a lost code.
        for code in [1, 11, 19, 787, 2067, -1, -251, -256] {
            assert_eq!(classify(&failure(code)), Refusal::Final, "code {code}");
        }
        assert_eq!(classify(&drift()), Refusal::Final);
    }

    /// The classifiers read the pair, so the split is the contract the driver
    /// seam must honour.
    #[test]
    fn a_driver_code_splits_into_its_primary_family_and_extended_kind() {
        use crate::SqliteCode;
        for (extended, primary) in [(5, 5), (261, 5), (517, 5), (262, 6), (1555, 19), (2067, 19)] {
            assert_eq!(
                SqliteCode::of(&driver_failure(extended)),
                Some(SqliteCode { primary, extended }),
                "{extended}"
            );
        }
        for marker in [-1, -251, -256] {
            assert_eq!(SqliteCode::of(&driver_failure(marker)), None, "{marker}");
        }
        assert_eq!(SqliteCode::of(&rusqlite::Error::InvalidQuery), None);
    }

    /// The observed ordering: the loser's attempt fails with a code a
    /// same-connection reader overwrote, and the fresh attempt then sees the
    /// winner's row.
    #[tokio::test]
    async fn a_lost_code_retries_so_the_next_attempt_reports_the_real_outcome() {
        for lost in [0, 100, 101] {
            let p = policy(0, 0);
            let mut calls = 0_u32;
            let err = with_lock_retry::<(), _, _>(Some(&p), "x.db", None, || {
                calls += 1;
                let first = calls == 1;
                async move { Err(if first { failure(lost) } else { drift() }) }
            })
            .await
            .unwrap_err();
            assert_eq!(calls, 2, "code {lost}");
            assert!(
                matches!(err, SqliteError::CasDrift { .. }),
                "code {lost}: {err:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_code_still_lost_at_exhaustion_is_returned_raw_never_called_contention() {
        let p = policy(0, 0);
        let mut calls = 0_u32;
        let err = with_lock_retry::<(), _, _>(Some(&p), "x.db", None, || {
            calls += 1;
            async { Err(failure(100)) }
        })
        .await
        .unwrap_err();
        assert_eq!(calls, 4);
        assert!(
            matches!(err, SqliteError::Backend(ref e) if e.code().map(|code| code.primary) == Some(100)),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn a_lost_code_on_an_undeclared_store_is_returned_raw_after_one_attempt() {
        let mut calls = 0_u32;
        let err = with_lock_retry::<(), _, _>(None, "x.db", None, || {
            calls += 1;
            async { Err(failure(101)) }
        })
        .await
        .unwrap_err();
        assert_eq!(calls, 1);
        assert!(
            matches!(err, SqliteError::Backend(ref e) if e.code().map(|code| code.primary) == Some(101)),
            "{err:?}"
        );
    }

    /// A genuine failure the retry uncovers surfaces as itself.
    #[tokio::test]
    async fn a_genuine_failure_behind_a_lost_code_surfaces_on_the_retry() {
        let p = policy(0, 0);
        let mut calls = 0_u32;
        let err = with_lock_retry::<(), _, _>(Some(&p), "x.db", None, || {
            calls += 1;
            let first = calls == 1;
            async move { Err(failure(if first { 100 } else { 19 })) }
        })
        .await
        .unwrap_err();
        assert_eq!(calls, 2);
        assert!(
            matches!(err, SqliteError::Backend(ref e) if e.code().map(|code| code.primary) == Some(19)),
            "{err:?}"
        );
    }

    #[test]
    fn a_busy_timeout_beyond_sqlite_int_is_refused_not_truncated() {
        let err = WriteContention::new(
            Duration::from_millis(u64::from(u32::MAX)),
            NonZeroU32::new(1).unwrap(),
            Duration::ZERO,
            Duration::ZERO,
        )
        .unwrap_err();
        assert!(matches!(err, SqliteError::InvalidWriteContention { .. }));
    }

    #[tokio::test]
    async fn exhaustion_reports_the_declared_attempt_count_and_the_database() {
        let p = policy(0, 0);
        let mut calls = 0_u32;
        let err = with_lock_retry::<(), _, _>(Some(&p), "/data/hylla.db", None, || {
            calls += 1;
            async { Err(failure(5)) }
        })
        .await
        .unwrap_err();
        assert_eq!(calls, 4);
        assert!(
            matches!(
                err,
                SqliteError::WriteContention { attempts: 4, ref database, .. }
                    if database == "/data/hylla.db"
            ),
            "{err:?}"
        );
        assert!(err.to_string().contains("/data/hylla.db"), "{err}");
    }

    #[tokio::test]
    async fn an_undeclared_policy_makes_one_attempt_and_names_the_missing_declaration() {
        let mut calls = 0_u32;
        let err = with_lock_retry::<(), _, _>(None, "/data/work.db", None, || {
            calls += 1;
            async { Err(failure(5)) }
        })
        .await
        .unwrap_err();
        assert_eq!(calls, 1);
        assert!(
            matches!(
                err,
                SqliteError::WriteContentionUndeclared { ref database, .. }
                    if database == "/data/work.db"
            ),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn a_deterministic_failure_returns_at_once() {
        let p = policy(0, 0);
        let mut calls = 0_u32;
        let err = with_lock_retry::<(), _, _>(Some(&p), "x.db", None, || {
            calls += 1;
            async { Err(failure(19)) }
        })
        .await
        .unwrap_err();
        assert_eq!(calls, 1);
        assert!(matches!(err, SqliteError::Backend(_)));
    }
}
