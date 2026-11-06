//! Content-free timing context for one native head request.

use std::future::Future;
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);

tokio::task_local! {
    static REQUEST: Request;
}

#[derive(Clone, Copy)]
pub struct Request {
    id: u64,
    started: Instant,
}

impl Request {
    pub fn current() -> Option<Self> {
        REQUEST.try_with(|request| *request).ok()
    }

    pub fn record(self, phase: &'static str, started: Instant) {
        let ended = Instant::now();
        // Diagnostic output must not replace the read's result if stderr closes.
        let _ = writeln!(
            std::io::stderr().lock(),
            "head_timing request={} phase={} elapsed_us={} duration_us={}",
            self.id,
            phase,
            ended.duration_since(self.started).as_micros(),
            ended.duration_since(started).as_micros(),
        );
    }
}

pub async fn native_head<T>(future: impl Future<Output = T>) -> T {
    let request = Request {
        id: NEXT_REQUEST
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .expect("head timing request id exhausted"),
        started: Instant::now(),
    };
    REQUEST
        .scope(request, async {
            request.record("native_entry", request.started);
            let result = future.await;
            request.record("native_return", request.started);
            result
        })
        .await
}
