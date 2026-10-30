//! [`CancelToken`] — the dependency-free cooperative cancellation handle the
//! ingest pipeline threads through its parallel workers (HYLLA.md §8: "every
//! task cancellable via passed token/ctx").
//!
//! A one-way latch over an [`AtomicBool`] behind an [`Arc`] so a caller can
//! hold one clone, hand clones to N `JoinSet` workers, and flip them all at
//! once. Cooperative (workers poll [`CancelToken::is_cancelled`] between files) plus
//! `JoinSet`-drop abort on the pipeline side — no busy-waiting, no extra
//! crate. Not a full `tokio_util::sync::CancellationToken` (no `await`-able
//! `cancelled()` future): ingest work is parse/build bursts punctuated by
//! storage awaits, so a between-unit poll is the right granularity and keeps
//! the crate's dependency set unchanged.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// A cheap, clonable one-way cancellation latch shared across ingest workers.
///
/// Every clone observes the same underlying flag; [`Self::cancel`] flips it
/// permanently (there is no "un-cancel"). Cloning is an `Arc` bump.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    /// A fresh, not-yet-cancelled token.
    pub fn new() -> Self {
        Self::default()
    }

    /// Latches cancellation on for this token and every clone of it. Idempotent.
    pub fn cancel(&self) {
        // `Release` pairs with the `Acquire` load in `is_cancelled` so a
        // worker that observes the flag also observes everything the canceller
        // did before flipping it.
        self.0.store(true, Ordering::Release);
    }

    /// Whether cancellation has been requested on this token (or any clone).
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_token_is_not_cancelled() {
        assert!(!CancelToken::new().is_cancelled());
    }

    #[test]
    fn cancel_is_observed_through_a_clone() {
        let a = CancelToken::new();
        let b = a.clone();
        assert!(!b.is_cancelled());
        a.cancel();
        assert!(b.is_cancelled(), "clones share one underlying latch");
    }
}
