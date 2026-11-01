//! Rust allocation-layout high water, not RSS or SQLite's native heap.
//! A dedicated binary keeps the process-wide allocator out of shipped hosts.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use hylla_fe_api::{FeApi, GraphView, GraphViewQuery, LiveFeApi};
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeIdBuilder, Scope,
    Snapshot, SnapshotWindow,
};
use hylla_storage::Storage;
use hylla_storage_sqlite::SqliteStorage;

struct LayoutBytes {
    locked: AtomicBool,
    live: AtomicUsize,
    baseline: AtomicUsize,
    peak: AtomicUsize,
    recording: AtomicBool,
    valid: AtomicBool,
}

impl LayoutBytes {
    const fn new() -> Self {
        Self {
            locked: AtomicBool::new(false),
            live: AtomicUsize::new(0),
            baseline: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
            recording: AtomicBool::new(false),
            valid: AtomicBool::new(true),
        }
    }

    fn lock(&self) -> Locked<'_> {
        while self
            .locked
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            std::hint::spin_loop();
        }
        Locked(self)
    }

    fn replace_bytes(&self, old: usize, new: usize) {
        let live = self.live.load(Ordering::Relaxed);
        if let Some(next) = live.checked_sub(old).and_then(|n| n.checked_add(new)) {
            self.live.store(next, Ordering::Relaxed);
            if self.recording.load(Ordering::Relaxed) {
                self.peak.fetch_max(next, Ordering::Relaxed);
            }
        } else {
            // Allocator methods cannot unwind. The caller checks this sticky fault outside them.
            self.valid.store(false, Ordering::Relaxed);
        }
    }

    fn begin(&self) {
        let _lock = self.lock();
        if self.recording.load(Ordering::Relaxed) {
            self.valid.store(false, Ordering::Relaxed);
        }
        let live = self.live.load(Ordering::Relaxed);
        self.baseline.store(live, Ordering::Relaxed);
        self.peak.store(live, Ordering::Relaxed);
        self.recording.store(true, Ordering::Relaxed);
    }

    fn end(&self) -> (usize, usize, bool) {
        let _lock = self.lock();
        if !self.recording.load(Ordering::Relaxed) {
            self.valid.store(false, Ordering::Relaxed);
        }
        self.recording.store(false, Ordering::Relaxed);
        (
            self.baseline.load(Ordering::Relaxed),
            self.peak.load(Ordering::Relaxed),
            self.valid.load(Ordering::Relaxed),
        )
    }

    fn current(&self) -> usize {
        let _lock = self.lock();
        self.live.load(Ordering::Relaxed)
    }

    unsafe fn resize(&self, ptr: *mut u8, layout: Layout, size: usize, fail: bool) -> *mut u8 {
        let _lock = self.lock();
        // Failure injection never asks the host to exhaust memory, and preserves the old block.
        let result = if fail {
            std::ptr::null_mut()
        } else {
            // SAFETY: the caller supplies the original live block and a valid new size.
            unsafe { System.realloc(ptr, layout, size) }
        };
        if !result.is_null() {
            self.replace_bytes(layout.size(), size);
        }
        result
    }
}

struct Locked<'a>(&'a LayoutBytes);

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        self.0.locked.store(false, Ordering::Release);
    }
}

// SAFETY: System receives the caller's layouts and pointers unchanged. The spin lock covers
// the System operation and accounting together, so a freed address cannot be reused before
// its subtraction. Only atomics and integer arithmetic run under it: no Rust allocation,
// logging, poisoning mutex, or unwinding. System bypasses this global wrapper.
unsafe impl GlobalAlloc for LayoutBytes {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _lock = self.lock();
        // SAFETY: the GlobalAlloc caller supplies a valid nonzero layout.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            self.replace_bytes(0, layout.size());
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let _lock = self.lock();
        // SAFETY: the GlobalAlloc caller supplies a valid nonzero layout.
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            self.replace_bytes(0, layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let _lock = self.lock();
        // SAFETY: the caller supplies the live block's original layout.
        unsafe { System.dealloc(ptr, layout) };
        self.replace_bytes(layout.size(), 0);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: the GlobalAlloc caller supplies the resize contract; injection is disabled.
        unsafe { self.resize(ptr, layout, size, false) }
    }
}

#[global_allocator]
static ALLOC: LayoutBytes = LayoutBytes::new();
static SERIAL: Mutex<()> = Mutex::new(());

#[test]
fn allocator_self_controls() {
    let _serial = SERIAL.lock().expect("serialized controls");
    self_controls();
}

fn self_controls() {
    // A local instance excludes libtest traffic while exercising the identical wrapper.
    let meter = LayoutBytes::new();
    let layout = |size| Layout::from_size_align(size, 8).expect("control layout");
    // SAFETY: each successful block is freed once with its most recent layout. Null injected
    // failure leaves the prior pointer live; every layout and new size is nonzero and aligned.
    unsafe {
        let first = meter.alloc(layout(64));
        assert!(
            !first.is_null(),
            "allocator infrastructure: first allocation"
        );
        meter.begin();
        let second = meter.alloc_zeroed(layout(96));
        assert!(
            !second.is_null(),
            "allocator infrastructure: second allocation"
        );
        assert_eq!(*second, 0);
        assert_eq!(meter.current(), 160, "two retained allocations");
        meter.dealloc(first, layout(64));
        assert_eq!(meter.current(), 96, "deallocation");
        let grown = meter.realloc(second, layout(96), 256);
        assert!(!grown.is_null(), "allocator infrastructure: growth");
        assert_eq!(meter.current(), 256);
        let failed = meter.resize(grown, layout(256), 512, true);
        assert!(failed.is_null());
        assert_eq!(
            meter.current(),
            256,
            "failed realloc must preserve live bytes"
        );
        let shrunk = meter.realloc(grown, layout(256), 32);
        assert!(!shrunk.is_null(), "allocator infrastructure: shrink");
        assert_eq!(meter.current(), 32);
        assert_eq!(meter.end(), (64, 256, true));
        meter.dealloc(shrunk, layout(32));
        assert_eq!(meter.current(), 0);
        meter.begin();
        assert_eq!(
            meter.end(),
            (0, 0, true),
            "a new window must not retain the old peak"
        );
    }

    let ready = std::sync::Barrier::new(2);
    let release = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            ready.wait();
            // SAFETY: valid layout, success checked, pointer freed once on the same thread.
            unsafe {
                let ptr = meter.alloc(layout(4096));
                assert!(
                    !ptr.is_null(),
                    "allocator infrastructure: worker allocation"
                );
                release.wait();
                ready.wait();
                meter.dealloc(ptr, layout(4096));
            }
        });
        meter.begin();
        ready.wait();
        release.wait();
        assert_eq!(meter.current(), 4096, "worker bytes must be visible");
        assert_eq!(meter.end(), (0, 4096, true));
        ready.wait();
    });
    assert_eq!(meter.current(), 0);

    ALLOC.begin();
    let ordinary = std::hint::black_box(vec![7u8; std::hint::black_box(16 * 1024)]);
    std::hint::black_box(ordinary.as_slice());
    let (baseline, peak, valid) = ALLOC.end();
    drop(std::hint::black_box(ordinary));
    assert!(
        valid && peak >= baseline + 16 * 1024,
        "ordinary retained Vec must pass through the global allocator",
    );

    // Direct calls separately check wrapper accounting, not global dispatch.
    ALLOC.begin();
    // SAFETY: nonzero layouts, successful pointers freed once with matching layouts.
    unsafe {
        let a = ALLOC.alloc(layout(8192));
        let b = ALLOC.alloc(layout(8192));
        assert!(
            !a.is_null() && !b.is_null(),
            "allocator infrastructure: global allocations"
        );
        let (baseline, peak, valid) = ALLOC.end();
        ALLOC.dealloc(a, layout(8192));
        ALLOC.dealloc(b, layout(8192));
        assert!(valid && peak >= baseline + 16384, "global allocator wiring");
    }
}

const NODES: usize = 2048;
const LARGE_BODY: usize = 8 * 1024;
const PROVISIONAL_GROWTH: i128 = 4 * 1024 * 1024;

async fn fixture(body_bytes: usize) -> (LiveFeApi, GraphViewQuery) {
    let storage = Arc::new(SqliteStorage::open_in_memory().await.expect("real SQLite"));
    Storage::ensure_schema(storage.as_ref())
        .await
        .expect("real schema");
    let artifact = ArtifactRef::new("allocation-fixture", "main").expect("literal artifact");
    let scope = Scope::Artifact(artifact.clone());
    let nodes: Vec<_> = (0..NODES)
        .map(|index| {
            let name = format!("function_{index:04}");
            Node {
                core: NodeCore {
                    id: NodeIdBuilder::new(&artifact).segment(&name).build(),
                    scope: scope.clone(),
                    kind: "code.function_item".into(),
                    name: name.into(),
                    content: Some("x".repeat(body_bytes)),
                    ..Default::default()
                },
                version: SnapshotWindow::open(Snapshot::new(1)),
                enrichment: None,
            }
        })
        .collect();
    let edges = nodes
        .windows(2)
        .map(|pair| Edge {
            from: pair[0].core.id.clone(),
            to: pair[1].core.id.clone(),
            edge_family: EdgeFamily::Contains,
            relation_kind: None,
            scope: scope.clone(),
            algo_provenance: "allocation-fixture".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
        })
        .collect();
    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes,
            edges,
        })
        .await
        .expect("accepted real adapter fixture");
    (
        LiveFeApi::new(storage),
        GraphViewQuery {
            scope,
            kinds: Vec::new(),
            include_concept_groups: false,
        },
    )
}

async fn measure(api: &LiveFeApi, query: GraphViewQuery) -> (GraphView, usize) {
    ALLOC.begin();
    let result = api.graph_view(query).await;
    let (baseline, peak, valid) = ALLOC.end();
    assert!(valid, "allocator infrastructure: invalid counter/window");
    (result.expect("real graph projection"), peak - baseline)
}

#[test]
fn graph_projection_does_not_retain_full_content_bodies() {
    let _serial = SERIAL.lock().expect("serialized allocation window");
    // Infrastructure errors must fail before the product oracle runs, even when selected alone.
    self_controls();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("dedicated runtime");
    runtime.block_on(async {
        let (small, small_query) = fixture(1).await;
        let (large, large_query) = fixture(LARGE_BODY).await;
        drop(small.graph_view(small_query.clone()).await.expect("warm small"));
        drop(large.graph_view(large_query.clone()).await.expect("warm large"));
        // Clone request data before either baseline, and keep both APIs alive for both windows.
        let (small_view, small_peak) = measure(&small, small_query).await;
        let (large_view, large_peak) = measure(&large, large_query).await;
        for view in [&small_view, &large_view] {
            assert_eq!(view.nodes.len(), NODES);
            assert_eq!(view.node_total, NODES as u64);
            assert_eq!(view.edges.len(), NODES - 1);
            assert_eq!(view.edge_total, (NODES - 1) as u64);
            assert!(!view.truncated);
            assert!(view.concept_groups.is_empty());
        }
        assert_eq!(
            serde_json::to_value(&small_view).expect("small projection"),
            serde_json::to_value(&large_view).expect("large projection"),
            "only content bodies may differ between fixtures",
        );
        let growth = large_peak as i128 - small_peak as i128;
        eprintln!(
            "Rust-layout peaks: small={small_peak}, large={large_peak}, signed_delta={growth}; \
             payload={} bytes; native SQLite/RSS excluded; provisional_guard={PROVISIONAL_GROWTH}",
            NODES * LARGE_BODY,
        );
        assert!(growth < PROVISIONAL_GROWTH,
            "graph projection retained content-sized Rust allocations: signed growth {growth} bytes \
             for {} body bytes (provisional guard {PROVISIONAL_GROWTH})", NODES * LARGE_BODY);
    });
}
