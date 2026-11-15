//! The timer port: the worker's only source of time.

use async_trait::async_trait;

#[async_trait]
pub trait Timer: Send + Sync {
    /// Milliseconds on the same clock the store reads.
    fn now_ms(&self) -> i64;

    async fn sleep(&self, ms: i64);
}
