//! The timer port: the worker's only source of time.

use async_trait::async_trait;

#[async_trait]
pub trait Timer: Send + Sync {
    /// Milliseconds on the same clock the store reads.
    fn now_ms(&self) -> i64;

    /// Milliseconds since the timer was made, on a clock that never goes
    /// back. For measuring durations only: it is not the store's clock, and
    /// a wall clock that steps back does not move it.
    fn elapsed_ms(&self) -> i64;

    async fn sleep(&self, ms: i64);
}
