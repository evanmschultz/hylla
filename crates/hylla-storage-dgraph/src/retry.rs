//! Aborted-transaction retry — the generic combinator this crate's write
//! side (`apply`, artifact CRUD) is meant to wrap every DGraph write attempt
//! in, per the acceptance contract's "FRESH txn per attempt" rule.
//!
//! DGraph aborts a transaction at commit time when a concurrent write
//! touched an `@upsert`-indexed predicate this transaction also wrote (see
//! `schema.rs`'s module doc on `hylla.identity`'s `@upsert` index) — surfaced
//! over gRPC as status code `ABORTED` (dgo's `y.ErrAborted`, message
//! "Transaction has been aborted. Please retry."). Because a DGraph
//! transaction cannot be resumed after an abort, the only correct recovery
//! is to run the whole operation again from scratch as a brand-new
//! transaction (no `start_ts` carried over from the failed attempt) — never
//! to retry a mutation against the same, now-dead, transaction state. This
//! module supplies that "retry the whole closure, fresh, every time" policy
//! as a reusable combinator so `apply`/artifact CRUD do not each hand-roll
//! their own retry loop.

use std::future::Future;

use tonic::Code;

use crate::DgraphClientError;

/// Retries `attempt` up to `max_attempts` times, retrying ONLY when the
/// prior call failed with a DGraph-aborted transaction — every other
/// failure (a malformed query, a genuine transport/auth error) is returned
/// immediately rather than masked behind a retry loop, matching the
/// workspace rule that a typed error is branched on by variant, never
/// swallowed.
///
/// `attempt` must issue a fresh RPC call on every invocation (see the
/// module doc's "FRESH txn per attempt" rationale) — this combinator holds
/// no transaction state of its own between calls.
///
/// # Panics
/// Panics if `max_attempts` is `0` — there is no sensible "retry zero times"
/// behavior; a caller that wants "try once, no retry" should pass `1`.
///
/// # Errors
/// Once `max_attempts` attempts have all failed with an aborted
/// transaction, returns the LAST such [`DgraphClientError`] observed (the
/// most recent abort reason). Any non-aborted error is propagated
/// immediately from whichever attempt produced it, without exhausting the
/// remaining budget.
pub async fn retry_on_aborted<F, Fut, T>(
    max_attempts: usize,
    mut attempt: F,
) -> Result<T, DgraphClientError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, DgraphClientError>>,
{
    assert!(max_attempts > 0, "max_attempts must be at least 1");

    let mut last_aborted_err = None;
    for _ in 0..max_attempts {
        match attempt().await {
            Ok(value) => return Ok(value),
            Err(err) if is_aborted(&err) => last_aborted_err = Some(err),
            Err(err) => return Err(err),
        }
    }
    Err(last_aborted_err.expect(
        "loop ran at least once (max_attempts > 0 is asserted above), \
         so an aborted error was always recorded on every non-Ok iteration",
    ))
}

/// True when `err` is DGraph reporting an aborted transaction (gRPC status
/// code `ABORTED`) rather than any other kind of RPC failure.
fn is_aborted(err: &DgraphClientError) -> bool {
    matches!(err, DgraphClientError::Rpc { source, .. } if source.code() == Code::Aborted)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tonic::Status;

    use super::*;

    fn aborted_err() -> DgraphClientError {
        DgraphClientError::Rpc {
            rpc: "Query",
            source: Status::new(Code::Aborted, "Transaction has been aborted. Please retry."),
        }
    }

    fn permission_denied_err() -> DgraphClientError {
        DgraphClientError::Rpc {
            rpc: "Query",
            source: Status::new(Code::PermissionDenied, "nope"),
        }
    }

    #[tokio::test]
    async fn succeeds_immediately_without_retrying_on_first_success() {
        let calls = Arc::new(AtomicUsize::new(0));
        let calls2 = calls.clone();
        let result = retry_on_aborted(3, move || {
            let calls = calls2.clone();
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok::<_, DgraphClientError>(42)
            }
        })
        .await;

        assert_eq!(result.unwrap(), 42);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "a first-try success must not invoke the closure again"
        );
    }

    #[tokio::test]
    async fn retries_on_aborted_and_succeeds_within_budget() {
        let calls = Arc::new(AtomicUsize::new(0));
        let calls2 = calls.clone();
        let result = retry_on_aborted(3, move || {
            let calls = calls2.clone();
            async move {
                let n = calls.fetch_add(1, Ordering::SeqCst);
                if n < 2 { Err(aborted_err()) } else { Ok(n) }
            }
        })
        .await;

        assert_eq!(result.unwrap(), 2, "third attempt (index 2) succeeds");
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn exhausting_the_budget_returns_the_last_aborted_error() {
        let calls = Arc::new(AtomicUsize::new(0));
        let calls2 = calls.clone();
        let result = retry_on_aborted(3, move || {
            let calls = calls2.clone();
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                Err::<i32, _>(aborted_err())
            }
        })
        .await;

        assert!(
            matches!(result, Err(DgraphClientError::Rpc { .. })),
            "expected the last aborted Rpc error, got {result:?}"
        );
        assert_eq!(
            calls.load(Ordering::SeqCst),
            3,
            "exactly max_attempts calls, no more"
        );
    }

    #[tokio::test]
    async fn non_aborted_error_is_not_retried() {
        let calls = Arc::new(AtomicUsize::new(0));
        let calls2 = calls.clone();
        let result = retry_on_aborted(3, move || {
            let calls = calls2.clone();
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                Err::<i32, _>(permission_denied_err())
            }
        })
        .await;

        assert!(result.is_err());
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "a non-aborted error must not be retried"
        );
    }

    #[test]
    fn is_aborted_distinguishes_status_codes() {
        assert!(is_aborted(&aborted_err()));
        assert!(!is_aborted(&permission_denied_err()));
    }

    #[tokio::test]
    #[should_panic(expected = "max_attempts must be at least 1")]
    async fn zero_max_attempts_panics_rather_than_silently_never_trying() {
        let _ = retry_on_aborted(0, || async { Ok::<_, DgraphClientError>(()) }).await;
    }
}
