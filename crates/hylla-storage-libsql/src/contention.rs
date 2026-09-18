//! Declared write-lock contention policy: how long one statement waits on a
//! rival connection's lock, and how many fresh-transaction attempts a guarded
//! write makes before reporting the contention.
//!
//! Storage compiles NO number here. The caller resolves the policy from its
//! own declaration (`hylla_config`'s `storage.write.*` keys) and hands it in;
//! this crate never depends on `hylla-config`. An unconfigured store neither
//! waits nor retries, and reports a rival's lock as
//! [`LibsqlError::WriteContentionUndeclared`], naming the absent declaration
//! rather than inventing a bound.

use std::future::Future;
use std::num::NonZeroU32;
use std::time::Duration;

use crate::LibsqlError;

/// A validated contention declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteContention {
    busy_timeout: Duration,
    max_attempts: NonZeroU32,
    base_backoff: Duration,
    max_backoff: Duration,
}

impl WriteContention {
    /// Builds a policy.
    ///
    /// `busy_timeout` bounds SQLite's own in-statement wait on a rival lock;
    /// `max_attempts` counts fresh transactions including the first; the sleep
    /// before attempt `n + 1` is `base_backoff * 2^(n - 1)`, never above
    /// `max_backoff`.
    ///
    /// # Errors
    /// [`LibsqlError::InvalidWriteContention`] when `base_backoff` exceeds
    /// `max_backoff` (no sleep could honour both), or when `busy_timeout` does
    /// not fit SQLite's `int` millisecond parameter, which would otherwise be
    /// silently truncated.
    pub fn new(
        busy_timeout: Duration,
        max_attempts: NonZeroU32,
        base_backoff: Duration,
        max_backoff: Duration,
    ) -> Result<Self, LibsqlError> {
        if base_backoff > max_backoff {
            return Err(LibsqlError::InvalidWriteContention {
                detail: format!(
                    "base_backoff {base_backoff:?} exceeds max_backoff {max_backoff:?}"
                ),
            });
        }
        if i32::try_from(busy_timeout.as_millis()).is_err() {
            return Err(LibsqlError::InvalidWriteContention {
                detail: format!(
                    "busy_timeout {busy_timeout:?} exceeds SQLite's i32 millisecond range"
                ),
            });
        }
        Ok(Self {
            busy_timeout,
            max_attempts,
            base_backoff,
            max_backoff,
        })
    }

    /// [`new`](Self::new) over the millisecond integers a host's declaration
    /// resolves to.
    ///
    /// # Errors
    /// Everything [`new`](Self::new) refuses, plus
    /// [`LibsqlError::InvalidWriteContention`] for zero attempts.
    pub fn from_millis(
        busy_timeout_ms: u32,
        max_attempts: u32,
        base_backoff_ms: u64,
        max_backoff_ms: u64,
    ) -> Result<Self, LibsqlError> {
        let max_attempts =
            NonZeroU32::new(max_attempts).ok_or_else(|| LibsqlError::InvalidWriteContention {
                detail: "max_attempts must be at least 1".to_string(),
            })?;
        Self::new(
            Duration::from_millis(u64::from(busy_timeout_ms)),
            max_attempts,
            Duration::from_millis(base_backoff_ms),
            Duration::from_millis(max_backoff_ms),
        )
    }

    /// SQLite in-statement lock wait.
    #[must_use]
    pub fn busy_timeout(&self) -> Duration {
        self.busy_timeout
    }

    /// Fresh-transaction attempts, the first included.
    #[must_use]
    pub fn max_attempts(&self) -> NonZeroU32 {
        self.max_attempts
    }

    /// Sleep before the second attempt.
    #[must_use]
    pub fn base_backoff(&self) -> Duration {
        self.base_backoff
    }

    /// Ceiling on any single sleep.
    #[must_use]
    pub fn max_backoff(&self) -> Duration {
        self.max_backoff
    }

    /// Sleep after failed attempt `attempt` (1-based).
    fn backoff_after(&self, attempt: u32) -> Duration {
        let doublings = attempt.saturating_sub(1).min(31);
        self.base_backoff
            .checked_mul(1_u32 << doublings)
            .map_or(self.max_backoff, |d| d.min(self.max_backoff))
    }
}

/// `true` when a fresh transaction can plausibly clear the failure.
///
/// Masks to the PRIMARY result code so extended forms (`SQLITE_BUSY_SNAPSHOT`,
/// `SQLITE_BUSY_TIMEOUT`, `SQLITE_LOCKED_SHAREDCACHE`, …) classify with their
/// family. Code 0 is included because libsql reads the connection's CURRENT
/// error code after a failed step rather than the step's own return, so a lock
/// failure can surface as `0 "not an error"`; bounded by the declared attempts,
/// retrying one is cheap, while leaking it is an untyped lost race.
pub(crate) fn is_retryable_lock(err: &LibsqlError) -> bool {
    matches!(
        err,
        LibsqlError::Backend(libsql::Error::SqliteFailure(code, _))
            if *code == 0 || matches!(*code & 0xff, 5 | 6)
    )
}

/// Runs `attempt` on fresh state until it succeeds, fails deterministically,
/// or lock contention outlives `policy`.
///
/// Exhaustion is [`LibsqlError::WriteContention`], never the raw backend
/// error, so a caller can tell "a rival held the lock" from "the write is
/// wrong".
pub(crate) async fn with_lock_retry<T, F, Fut>(
    policy: Option<&WriteContention>,
    mut attempt: F,
) -> Result<T, LibsqlError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, LibsqlError>>,
{
    let mut made: u32 = 0;
    loop {
        made += 1;
        match attempt().await {
            Ok(value) => return Ok(value),
            Err(err) if is_retryable_lock(&err) => {
                let LibsqlError::Backend(source) = err else {
                    unreachable!("is_retryable_lock matches Backend only")
                };
                let Some(policy) = policy else {
                    return Err(LibsqlError::WriteContentionUndeclared { source });
                };
                if made >= policy.max_attempts.get() {
                    return Err(LibsqlError::WriteContention {
                        attempts: made,
                        source,
                    });
                }
                tokio::time::sleep(policy.backoff_after(made)).await;
            }
            Err(err) => return Err(err),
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

    fn failure(code: i32) -> LibsqlError {
        LibsqlError::Backend(libsql::Error::SqliteFailure(code, "x".into()))
    }

    #[test]
    fn backoff_doubles_from_base_and_stops_at_the_ceiling() {
        let p = policy(10, 35);
        assert_eq!(p.backoff_after(1), Duration::from_millis(10));
        assert_eq!(p.backoff_after(2), Duration::from_millis(20));
        assert_eq!(p.backoff_after(3), Duration::from_millis(35));
        assert_eq!(p.backoff_after(40), Duration::from_millis(35));
    }

    #[test]
    fn lock_families_and_lost_codes_retry_while_other_failures_do_not() {
        for code in [0, 5, 6, 261, 517, 773, 262] {
            assert!(is_retryable_lock(&failure(code)), "code {code}");
        }
        for code in [1, 11, 19, 787, 2067] {
            assert!(!is_retryable_lock(&failure(code)), "code {code}");
        }
        assert!(!is_retryable_lock(&LibsqlError::CasDrift {
            id: hylla_model::NodeIdBuilder::new(&hylla_model::corpus_concept_namespace())
                .segment("x")
                .build(),
            detail: String::new(),
        }));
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
        assert!(matches!(err, LibsqlError::InvalidWriteContention { .. }));
    }

    #[tokio::test]
    async fn exhaustion_reports_the_declared_attempt_count() {
        let p = policy(0, 0);
        let mut calls = 0_u32;
        let err = with_lock_retry::<(), _, _>(Some(&p), || {
            calls += 1;
            async { Err(failure(5)) }
        })
        .await
        .unwrap_err();
        assert_eq!(calls, 4);
        assert!(matches!(
            err,
            LibsqlError::WriteContention { attempts: 4, .. }
        ));
    }

    #[tokio::test]
    async fn an_undeclared_policy_makes_one_attempt_and_names_the_missing_declaration() {
        let mut calls = 0_u32;
        let err = with_lock_retry::<(), _, _>(None, || {
            calls += 1;
            async { Err(failure(5)) }
        })
        .await
        .unwrap_err();
        assert_eq!(calls, 1);
        assert!(matches!(err, LibsqlError::WriteContentionUndeclared { .. }));
    }

    #[tokio::test]
    async fn a_deterministic_failure_returns_at_once() {
        let p = policy(0, 0);
        let mut calls = 0_u32;
        let err = with_lock_retry::<(), _, _>(Some(&p), || {
            calls += 1;
            async { Err(failure(19)) }
        })
        .await
        .unwrap_err();
        assert_eq!(calls, 1);
        assert!(matches!(err, LibsqlError::Backend(_)));
    }
}
