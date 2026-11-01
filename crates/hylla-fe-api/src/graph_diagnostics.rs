//! Count-only phase evidence for the instrumented desktop test host.

use std::{
    cell::RefCell,
    future::Future,
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

static NEXT_COLLECTION: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy)]
pub struct Context {
    collection_id: u64,
    route: &'static str,
}

pub fn context() -> Context {
    PHASES
        .try_with(|collector| collector.borrow().context)
        .unwrap_or_else(|_| Context {
            collection_id: NEXT_COLLECTION
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
                .expect("diagnostic collection id exhausted"),
            route: "unspecified",
        })
}

use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct Phase {
    pub collection_id: u64,
    pub route: &'static str,
    pub phase: &'static str,
    pub elapsed_us: u128,
    pub nodes: usize,
    pub edges: usize,
    pub name_utf8_bytes: usize,
}

struct Collector {
    context: Context,
    phases: Vec<Phase>,
    sink: Box<dyn Fn(&Phase) + Send>,
}

tokio::task_local! {
    static PHASES: RefCell<Collector>;
}

/// Separate requests must never share a collector, even on the same executor thread.
pub async fn collect<T>(future: impl Future<Output = T>) -> (T, Vec<Phase>) {
    collect_with_sink(future, |phase| {
        eprintln!(
            "{}",
            serde_json::to_string(phase).expect("count-only phase serializes")
        );
    })
    .await
}

pub async fn collect_route<T>(
    route: &'static str,
    future: impl Future<Output = T>,
) -> (T, Vec<Phase>) {
    let mut inherited = context();
    inherited.route = route;
    collect_context(inherited, future).await
}

pub async fn collect_context<T>(
    context: Context,
    future: impl Future<Output = T>,
) -> (T, Vec<Phase>) {
    collect_context_with_sink(context, future, |phase| {
        eprintln!(
            "{}",
            serde_json::to_string(phase).expect("count-only phase serializes")
        );
    })
    .await
}

async fn collect_with_sink<T>(
    future: impl Future<Output = T>,
    sink: impl Fn(&Phase) + Send + 'static,
) -> (T, Vec<Phase>) {
    let context = Context {
        collection_id: NEXT_COLLECTION
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .expect("diagnostic collection id exhausted"),
        route: "unspecified",
    };
    collect_context_with_sink(context, future, sink).await
}

async fn collect_context_with_sink<T>(
    context: Context,
    future: impl Future<Output = T>,
    sink: impl Fn(&Phase) + Send + 'static,
) -> (T, Vec<Phase>) {
    PHASES
        .scope(
            RefCell::new(Collector {
                context,
                phases: Vec::new(),
                sink: Box::new(sink),
            }),
            async {
                let value = future.await;
                let phases =
                    PHASES.with(|collector| std::mem::take(&mut collector.borrow_mut().phases));
                (value, phases)
            },
        )
        .await
}

/// A worker's phases already reached the sink; retain them without duplicate emission.
pub fn append_collected(phases: Vec<Phase>) {
    let _absent_collector = PHASES.try_with(|collector| {
        collector.borrow_mut().phases.extend(phases);
    });
}

pub fn record(
    phase: &'static str,
    started: Instant,
    nodes: usize,
    edges: usize,
    name_utf8_bytes: usize,
) {
    record_elapsed(
        phase,
        started.elapsed().as_micros(),
        nodes,
        edges,
        name_utf8_bytes,
    );
}

pub fn record_elapsed(
    phase: &'static str,
    elapsed_us: u128,
    nodes: usize,
    edges: usize,
    name_utf8_bytes: usize,
) {
    // An ordinary caller in a diagnostic-enabled build need not install a collector.
    let _absent_collector = PHASES.try_with(|collector| {
        let mut collector = collector.borrow_mut();
        let phase = Phase {
            collection_id: collector.context.collection_id,
            route: collector.context.route,
            phase,
            elapsed_us,
            nodes,
            edges,
            name_utf8_bytes,
        };
        (collector.sink)(&phase);
        collector.phases.push(phase);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn immediate_sink_observes_phase_before_future_release() {
        let (observed_tx, observed_rx) = std::sync::mpsc::sync_channel(1);
        let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
        let collection = collect_with_sink(
            async {
                record_elapsed("nodes_begin", 0, 7, 0, 0);
                release_rx.await.expect("release future");
            },
            move |phase| {
                observed_tx
                    .try_send(phase.clone())
                    .expect("immediate phase")
            },
        );
        tokio::pin!(collection);
        assert!(futures::poll!(&mut collection).is_pending());
        let phase = observed_rx.try_recv().expect("sink runs before release");
        assert_eq!(phase.phase, "nodes_begin");
        assert_eq!(phase.nodes, 7);
        release_tx.send(()).expect("future remains waiting");
        let ((), phases) = collection.await;
        assert_eq!(phases.len(), 1);
        assert_eq!(phases[0].phase, phase.phase);
    }

    #[tokio::test]
    async fn collectors_isolate_overlapping_requests() {
        let barrier = tokio::sync::Barrier::new(2);
        let request = |id| {
            let barrier = &barrier;
            collect(async move {
                record("before", Instant::now(), id, 0, 0);
                barrier.wait().await;
                tokio::task::yield_now().await;
                record("after", Instant::now(), id, 0, 0);
                id
            })
        };
        let (first, second) = tokio::join!(request(17), request(29));
        for (id, phases) in [first, second] {
            assert_eq!(phases.len(), 2);
            assert_eq!(phases[0].phase, "before");
            assert_eq!(phases[1].phase, "after");
            assert!(phases.iter().all(|phase| phase.nodes == id));
        }
    }

    #[tokio::test]
    async fn route_and_collection_survive_worker_handoff() {
        let ((), phases) = collect_route("coverage", async {
            record_elapsed("caller", 0, 0, 0, 0);
            let inherited = context();
            let ((), worker) = tokio::spawn(async move {
                collect_context(inherited, async {
                    record_elapsed("worker", 0, 0, 0, 0);
                })
                .await
            })
            .await
            .expect("worker");
            append_collected(worker);
        })
        .await;
        assert_eq!(phases.len(), 2);
        assert!(phases.iter().all(
            |phase| phase.collection_id == phases[0].collection_id && phase.route == "coverage"
        ));
        let ((), next) = collect_route("stats", async {
            record_elapsed("next", 0, 0, 0, 0);
        })
        .await;
        assert!(next[0].collection_id > phases[0].collection_id);
    }

    #[tokio::test]
    async fn collectors_are_request_local_and_absence_is_safe() {
        record("uncollected", Instant::now(), 99, 0, 0);
        let ((_, inner), outer) = collect(async {
            record("outer", Instant::now(), 1, 2, "é".len());
            collect(async {
                record("inner", Instant::now(), 3, 4, 0);
            })
            .await
        })
        .await;
        assert_eq!(outer.len(), 1);
        assert_eq!(inner.len(), 1);
        assert_eq!(outer[0].phase, "outer");
        assert_eq!(outer[0].name_utf8_bytes, 2);
        assert_eq!(inner[0].nodes, 3);
    }
}
