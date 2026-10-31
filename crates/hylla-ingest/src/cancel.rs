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

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// A cheap, clonable one-way cancellation latch shared across ingest workers.
///
/// Every clone observes the same underlying flag; [`Self::cancel`] flips it
/// permanently (there is no "un-cancel"). Cloning is an `Arc` bump.
///
/// The embedding stage waits on provider answers, not between units, so it
/// also needs to be woken: the token wakes every waiter when it fires.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<Latch>);

#[derive(Debug, Default)]
struct Latch {
    fired: AtomicBool,
    waiters: tokio::sync::Notify,
}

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
        self.0.fired.store(true, Ordering::Release);
        self.0.waiters.notify_waiters();
    }

    /// Whether cancellation has been requested on this token (or any clone).
    pub fn is_cancelled(&self) -> bool {
        self.0.fired.load(Ordering::Acquire)
    }
}

impl hylla_llm::CancelSignal for CancelToken {
    fn is_cancelled(&self) -> bool {
        CancelToken::is_cancelled(self)
    }

    fn cancelled(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            loop {
                // Registered before the flag is read, so a cancel between the
                // read and the wait still wakes this one.
                let notified = self.0.waiters.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if self.is_cancelled() {
                    return;
                }
                notified.await;
            }
        })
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

    /// A waiter is woken by a cancel from a clone, and one that starts after
    /// the cancel returns at once.
    #[tokio::test]
    async fn a_waiter_wakes_on_cancel_and_a_late_waiter_returns_at_once() {
        use hylla_llm::CancelSignal;
        let token = CancelToken::new();
        let firer = token.clone();
        let waiter = tokio::spawn(async move {
            CancelSignal::cancelled(&token).await;
        });
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        firer.cancel();
        tokio::time::timeout(std::time::Duration::from_secs(5), waiter)
            .await
            .expect("woken")
            .expect("joined");
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            CancelSignal::cancelled(&firer),
        )
        .await
        .expect("a late waiter returns at once");
    }
}
