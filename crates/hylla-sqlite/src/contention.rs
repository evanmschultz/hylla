//! The ONE lock-contention policy every Hylla database shares, and the ONE
//! loop that spends it.
//!
//! SQLite admits one writer per file, and the CLI, the desktop app, `hylla
//! serve` and a devserver all hold the same four files. Meeting a rival's lock
//! is ordinary, so a store waits it out, within a bound the host DECLARED
//! (`storage.write.*`), and then fails loud. This crate compiles no number: the
//! host resolves the declaration and hands the policy in.
//!
//! Two waits make up the bound. SQLite's own busy wait covers one statement;
//! the attempts cover what that wait cannot. SQLite returns BUSY without
//! asking the busy handler when waiting could deadlock, as when a read
//! transaction tries to become a writer while another connection holds the
//! write lock; the only cure is to re-run the whole operation on fresh state.

use std::future::Future;
use std::num::NonZeroU32;
use std::time::Duration;

/// A [`LockPolicy`] declaration that describes no coherent policy.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid lock contention declaration: {detail}")]
pub struct InvalidLockPolicy {
    /// Which rule the declaration broke.
    pub detail: String,
}

/// A validated lock-contention declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LockPolicy {
    busy_timeout: Duration,
    max_attempts: NonZeroU32,
    base_backoff: Duration,
    max_backoff: Duration,
}

impl LockPolicy {
    /// Builds a policy.
    ///
    /// `busy_timeout` bounds SQLite's own in-statement wait on a rival lock;
    /// `max_attempts` counts whole attempts including the first; the sleep
    /// after failed attempt `n` is `base_backoff * 2^(n - 1)`, never above
    /// `max_backoff`.
    ///
    /// # Errors
    /// [`InvalidLockPolicy`] when `base_backoff` exceeds `max_backoff` (no
    /// sleep could honour both), or when `busy_timeout` does not fit SQLite's
    /// `int` millisecond parameter, which would otherwise be silently
    /// truncated.
    pub fn new(
        busy_timeout: Duration,
        max_attempts: NonZeroU32,
        base_backoff: Duration,
        max_backoff: Duration,
    ) -> Result<Self, InvalidLockPolicy> {
        if base_backoff > max_backoff {
            return Err(InvalidLockPolicy {
                detail: format!(
                    "base_backoff {base_backoff:?} exceeds max_backoff {max_backoff:?}"
                ),
            });
        }
        if i32::try_from(busy_timeout.as_millis()).is_err() {
            return Err(InvalidLockPolicy {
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
    /// Everything [`new`](Self::new) refuses, plus [`InvalidLockPolicy`] for
    /// zero attempts.
    pub fn from_millis(
        busy_timeout_ms: u32,
        max_attempts: u32,
        base_backoff_ms: u64,
        max_backoff_ms: u64,
    ) -> Result<Self, InvalidLockPolicy> {
        let max_attempts = NonZeroU32::new(max_attempts).ok_or_else(|| InvalidLockPolicy {
            detail: "max_attempts must be at least 1".to_string(),
        })?;
        Self::new(
            Duration::from_millis(u64::from(busy_timeout_ms)),
            max_attempts,
            Duration::from_millis(base_backoff_ms),
            Duration::from_millis(max_backoff_ms),
        )
    }

    /// SQLite's in-statement lock wait.
    #[must_use]
    pub fn busy_timeout(&self) -> Duration {
        self.busy_timeout
    }

    /// Whole attempts, the first included.
    #[must_use]
    pub fn max_attempts(&self) -> NonZeroU32 {
        self.max_attempts
    }

    /// Sleep after the first failed attempt.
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
    #[must_use]
    pub fn backoff_after(&self, attempt: u32) -> Duration {
        backoff_after(self.base_backoff, self.max_backoff, attempt)
    }
}

/// The ONE backoff curve: the sleep after failed attempt `attempt` (1-based)
/// is `base * 2^(attempt - 1)`, never above `max`.
#[must_use]
pub fn backoff_after(base: Duration, max: Duration, attempt: u32) -> Duration {
    let doublings = attempt.saturating_sub(1).min(31);
    base.checked_mul(1_u32 << doublings)
        .map_or(max, |d| d.min(max))
}

/// True for SQLite's busy/locked family, read off the PRIMARY code so every
/// extended form (`SQLITE_BUSY_SNAPSHOT`, `SQLITE_LOCKED_SHAREDCACHE`, …)
/// classifies with its family. A failure carrying no code is never a lock.
#[must_use]
pub fn is_lock_refusal(error: &rusqlite::Error) -> bool {
    lock_code(error).is_some()
}

/// The primary busy/locked code (5 or 6) behind `error`, or `None` for
/// anything else.
#[must_use]
pub fn lock_code(error: &rusqlite::Error) -> Option<i32> {
    match error {
        rusqlite::Error::SqliteFailure(code, _)
        | rusqlite::Error::SqlInputError { error: code, .. }
            if code.extended_code >= 0 =>
        {
            let primary = code.extended_code & 0xff;
            matches!(primary, 5 | 6).then_some(primary)
        }
        _ => None,
    }
}

/// What a failed attempt says about whether a fresh attempt can clear it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// A rival holds the lock.
    Lock,
    /// The failure names no real failure, so only a fresh attempt can learn
    /// it. Retried like a lock, but never reported as one.
    Unknown,
    /// Deterministic: a fresh attempt repeats it.
    Final,
}

/// Why [`retry_on_lock`] stopped without a success.
#[derive(Debug)]
pub enum Stopped<E> {
    /// A failure a retry cannot clear, returned as the attempt reported it.
    Final(E),
    /// A rival's lock outlived every declared attempt.
    Exhausted {
        /// Attempts made: the declared `max_attempts`.
        attempts: u32,
        /// The last attempt's refusal.
        last: E,
    },
    /// A rival's lock met a store with no declared policy, so it made one
    /// attempt and did not wait.
    Undeclared(E),
}

/// Runs `attempt` until it succeeds, fails deterministically, or lock
/// contention outlives `policy`.
///
/// `attempt` MUST be safe to run again whole: one transaction, one read, or
/// statements that converge when repeated. Each attempt runs on fresh state,
/// and the task sleeps between attempts, so the connection is free for the
/// handle's other callers meanwhile.
///
/// An [`Refusal::Unknown`] failure still unknown when the attempts run out, or
/// met with no declared policy, is [`Stopped::Final`]: calling an unknown
/// failure contention would hide a real fault behind a lock nobody saw.
///
/// # Errors
/// [`Stopped`], saying which way the attempts ended.
pub async fn retry_on_lock<T, E, F, Fut, C>(
    policy: Option<&LockPolicy>,
    classify: C,
    mut attempt: F,
) -> Result<T, Stopped<E>>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, E>>,
    C: Fn(&E) -> Refusal,
{
    let mut made: u32 = 0;
    loop {
        made += 1;
        let err = match attempt().await {
            Ok(value) => return Ok(value),
            Err(err) => err,
        };
        let refusal = classify(&err);
        if refusal == Refusal::Final {
            return Err(Stopped::Final(err));
        }
        if let Some(policy) = policy
            && made < policy.max_attempts.get()
        {
            tokio::time::sleep(policy.backoff_after(made)).await;
            // A sleep already due may not suspend at all, and a holder on
            // this runtime must get a turn to release.
            tokio::task::yield_now().await;
            continue;
        }
        return Err(match (refusal, policy) {
            (Refusal::Unknown, _) => Stopped::Final(err),
            (_, None) => Stopped::Undeclared(err),
            (_, Some(_)) => Stopped::Exhausted {
                attempts: made,
                last: err,
            },
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(attempts: u32, base_ms: u64, max_ms: u64) -> LockPolicy {
        LockPolicy::from_millis(0, attempts, base_ms, max_ms).unwrap()
    }

    fn driver(code: i32) -> rusqlite::Error {
        rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(code), None)
    }

    fn classify(code: &i32) -> Refusal {
        match code {
            5 | 6 => Refusal::Lock,
            0 => Refusal::Unknown,
            _ => Refusal::Final,
        }
    }

    #[test]
    fn backoff_doubles_from_base_and_stops_at_the_ceiling() {
        let p = policy(4, 10, 35);
        assert_eq!(p.backoff_after(1), Duration::from_millis(10));
        assert_eq!(p.backoff_after(2), Duration::from_millis(20));
        assert_eq!(p.backoff_after(3), Duration::from_millis(35));
        assert_eq!(p.backoff_after(40), Duration::from_millis(35));
    }

    #[test]
    fn an_incoherent_declaration_is_refused() {
        assert!(LockPolicy::from_millis(0, 0, 0, 0).is_err());
        assert!(LockPolicy::from_millis(0, 1, 10, 5).is_err());
        assert!(
            LockPolicy::new(
                Duration::from_millis(u64::from(u32::MAX)),
                NonZeroU32::new(1).unwrap(),
                Duration::ZERO,
                Duration::ZERO,
            )
            .is_err()
        );
    }

    #[test]
    fn only_the_busy_and_locked_families_are_lock_refusals() {
        for code in [5, 6, 261, 517, 773, 262] {
            assert!(is_lock_refusal(&driver(code)), "{code}");
        }
        assert_eq!(lock_code(&driver(261)), Some(5));
        assert_eq!(lock_code(&driver(262)), Some(6));
        // -251 masks to 5: only the sign keeps a driver-internal marker from
        // reading as a lock.
        for code in [0, 1, 19, 101, 2067, -1, -251] {
            assert!(!is_lock_refusal(&driver(code)), "{code}");
        }
        assert!(!is_lock_refusal(&rusqlite::Error::QueryReturnedNoRows));
    }

    #[tokio::test]
    async fn a_lock_is_retried_until_it_clears() {
        let p = policy(4, 0, 0);
        let mut calls = 0;
        let out = retry_on_lock(Some(&p), classify, || {
            calls += 1;
            let n = calls;
            async move { if n < 3 { Err(5) } else { Ok(n) } }
        })
        .await
        .unwrap();
        assert_eq!(out, 3);
    }

    #[tokio::test]
    async fn exhaustion_reports_the_declared_attempt_count() {
        let p = policy(4, 0, 0);
        let mut calls = 0;
        let err = retry_on_lock::<(), _, _, _, _>(Some(&p), classify, || {
            calls += 1;
            async { Err(5) }
        })
        .await
        .unwrap_err();
        assert_eq!(calls, 4);
        assert!(
            matches!(
                err,
                Stopped::Exhausted {
                    attempts: 4,
                    last: 5
                }
            ),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn an_undeclared_policy_makes_one_attempt() {
        let mut calls = 0;
        let err = retry_on_lock::<(), _, _, _, _>(None, classify, || {
            calls += 1;
            async { Err(6) }
        })
        .await
        .unwrap_err();
        assert_eq!(calls, 1);
        assert!(matches!(err, Stopped::Undeclared(6)), "{err:?}");
    }

    #[tokio::test]
    async fn a_deterministic_failure_returns_at_once() {
        let p = policy(4, 0, 0);
        let mut calls = 0;
        let err = retry_on_lock::<(), _, _, _, _>(Some(&p), classify, || {
            calls += 1;
            async { Err(19) }
        })
        .await
        .unwrap_err();
        assert_eq!(calls, 1);
        assert!(matches!(err, Stopped::Final(19)), "{err:?}");
    }

    #[tokio::test]
    async fn an_unknown_failure_is_retried_but_never_called_contention() {
        let p = policy(3, 0, 0);
        let mut calls = 0;
        let err = retry_on_lock::<(), _, _, _, _>(Some(&p), classify, || {
            calls += 1;
            async { Err(0) }
        })
        .await
        .unwrap_err();
        assert_eq!(calls, 3);
        assert!(matches!(err, Stopped::Final(0)), "{err:?}");

        let mut calls = 0;
        let err = retry_on_lock::<(), _, _, _, _>(None, classify, || {
            calls += 1;
            async { Err(0) }
        })
        .await
        .unwrap_err();
        assert_eq!(calls, 1);
        assert!(matches!(err, Stopped::Final(0)), "{err:?}");
    }
}
