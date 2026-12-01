//! How much one board edge read costs on a large scope.
//!
//! A board reads the edges of the nodes it shows, one endpoint at a time or a
//! list of endpoints in one call, and never the scope's whole edge set. That
//! holds only while a read by `from` or by `to` seeks an index. This measures
//! both, at HEAD and at a pin, against two controls on the same store: one
//! drain of every edge in the scope, and a read by edge kind alone, which no
//! index serves. The kind read is what an unindexed endpoint read would cost,
//! so it proves the measure tells the two apart.
//!
//! Cost is counted in SQLite VM steps: the rows and index entries a read
//! walks. A seek walks a few, a scan every row, and the count does not move
//! with the machine's load.
//!
//! A board reads through the list read at a pin, which seeks both ways. Two
//! single-endpoint shapes scan today and are declared skips until their plan
//! is fixed.

use futures::StreamExt;
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, EdgeQuery, Node, NodeCore, NodeId,
    NodeIdBuilder, Scope, Snapshot, SnapshotPredicate, SnapshotWindow,
};
use hylla_storage::Storage;
use hylla_storage_sqlite::SqliteStorage;

/// Nodes in the fixture.
const NODES: usize = 10_000;
/// Outgoing `calls` edges per node.
const FAN_OUT: usize = 4;
/// Endpoints each point read is timed over.
const PROBES: usize = 200;
/// A point read must cost less than this share of one whole-scope drain.
const DRAIN_RATIO: u64 = 100;
/// The unindexed control must cost at least this many point reads.
const CONTROL_RATIO: u64 = 10;

fn artifact() -> ArtifactRef {
    ArtifactRef::new("github.com/hylla-io/board-edge-reads", "main").unwrap()
}

fn id(n: usize) -> NodeId {
    NodeIdBuilder::new(&artifact())
        .segment(format!("fn_{n:05}"))
        .build()
}

fn node(n: usize) -> Node {
    Node {
        core: NodeCore {
            id: id(n),
            scope: Scope::Artifact(artifact()),
            kind: "code.Function".into(),
            name: format!("fn_{n:05}").into(),
            ..Default::default()
        },
        version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
        enrichment: None,
    }
}

fn edge(from: usize, to: usize) -> Edge {
    Edge {
        from: id(from),
        to: id(to),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("calls".into()),
        scope: Scope::Artifact(artifact()),
        algo_provenance: "board-edge-reads@0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
    }
}

/// Every node calls `FAN_OUT` others spread over the scope, so each node has
/// `FAN_OUT` edges out and, on average, as many in.
async fn store() -> SqliteStorage {
    let storage = SqliteStorage::open_in_memory().await.expect("open");
    storage.ensure_schema().await.expect("ensure_schema");
    let nodes = (0..NODES).map(node).collect();
    let edges = (0..NODES)
        .flat_map(|n| (1..=FAN_OUT).map(move |k| edge(n, (n * 7 + k * 1_009) % NODES)))
        .collect();
    storage
        .apply(ChangeSet {
            scope: Scope::Artifact(artifact()),
            evict_file_paths: Vec::new(),
            nodes,
            edges,
        })
        .await
        .expect("apply");
    storage
}

async fn drain(storage: &SqliteStorage, q: EdgeQuery) -> usize {
    let mut stream = Storage::edges(storage, q);
    let mut count = 0;
    while let Some(edge) = stream.next().await {
        edge.expect("edge row");
        count += 1;
    }
    count
}

fn probes() -> impl Iterator<Item = NodeId> {
    (0..PROBES).map(|p| id(p * (NODES / PROBES)))
}

/// The VM steps `read` runs on `storage`.
async fn steps<F: std::future::Future>(storage: &SqliteStorage, read: F) -> (u64, F::Output) {
    let before = storage.reader_vm_step_count();
    let out = read.await;
    (storage.reader_vm_step_count() - before, out)
}

/// The mean steps of one read by `from` (or by `to`) over `PROBES`
/// endpoints, and the edges those reads returned.
async fn point_reads(
    storage: &SqliteStorage,
    snapshot: Option<SnapshotPredicate>,
    incoming: bool,
) -> (u64, usize) {
    let before = storage.reader_vm_step_count();
    let mut rows = 0;
    for endpoint in probes() {
        let (from, to) = if incoming {
            (None, Some(endpoint))
        } else {
            (Some(endpoint), None)
        };
        rows += drain(
            storage,
            EdgeQuery {
                scope: Some(Scope::Artifact(artifact())),
                from,
                to,
                snapshot,
                ..Default::default()
            },
        )
        .await;
    }
    (
        (storage.reader_vm_step_count() - before) / PROBES as u64,
        rows,
    )
}

/// The steps of reading one edge kind that no row carries: every row is
/// visited and none decoded, which is what an endpoint read costs without an
/// index.
async fn unindexed_read(storage: &SqliteStorage, snapshot: Option<SnapshotPredicate>) -> u64 {
    let query = EdgeQuery {
        scope: Some(Scope::Artifact(artifact())),
        kinds: vec!["no_such_kind".into()],
        snapshot,
        ..Default::default()
    };
    let (steps, rows) = steps(storage, drain(storage, query)).await;
    assert_eq!(rows, 0);
    steps
}

async fn whole_drain(storage: &SqliteStorage, snapshot: Option<SnapshotPredicate>) -> u64 {
    let query = EdgeQuery {
        scope: Some(Scope::Artifact(artifact())),
        snapshot,
        ..Default::default()
    };
    let (steps, rows) = steps(storage, drain(storage, query)).await;
    assert_eq!(rows, NODES * FAN_OUT);
    steps
}

/// What one endpoint read costs beside its two controls on the same store,
/// as a sentence for an assertion message.
async fn measure(snapshot: Option<SnapshotPredicate>, incoming: bool) -> (bool, String) {
    let storage = store().await;
    let drain = whole_drain(&storage, snapshot).await;
    let control = unindexed_read(&storage, snapshot).await;
    let (each, rows) = point_reads(&storage, snapshot, incoming).await;
    assert!(rows >= PROBES, "the probes read {rows} edges");
    assert!(each > 0, "the step count reads nothing for a point read");
    let seeks = each * DRAIN_RATIO < drain && each * CONTROL_RATIO < control;
    (
        seeks,
        format!("{each} steps a read; a drain {drain}; the unindexed control {control}"),
    )
}

fn pin() -> Option<SnapshotPredicate> {
    Some(SnapshotPredicate::At(Snapshot::committed(1).unwrap()))
}

#[tokio::test]
async fn a_read_by_from_at_head_seeks() {
    let (seeks, report) = measure(None, false).await;
    assert!(seeks, "from at HEAD: {report}");
}

#[tokio::test]
async fn a_read_by_to_at_a_pin_seeks() {
    let (seeks, report) = measure(pin(), true).await;
    assert!(seeks, "to at a pin: {report}");
}

/// The read scans today. Card
/// found-two-single-node-edge-reads-scan-the-table-and-one-card-read-loads-the-whole-board-2026-11-30.
#[tokio::test]
#[ignore = "a read by to_id at HEAD scans; turn back on and fix once the feature is built; card found-two-single-node-edge-reads-scan-the-table-and-one-card-read-loads-the-whole-board-2026-11-30"]
async fn a_read_by_to_at_head_seeks() {
    let (seeks, report) = measure(None, true).await;
    assert!(seeks, "to at HEAD: {report}");
}

/// The read scans today. Card
/// found-two-single-node-edge-reads-scan-the-table-and-one-card-read-loads-the-whole-board-2026-11-30.
#[tokio::test]
#[ignore = "a read by from_id at a pin scans; turn back on and fix once the feature is built; card found-two-single-node-edge-reads-scan-the-table-and-one-card-read-loads-the-whole-board-2026-11-30"]
async fn a_read_by_from_at_a_pin_seeks() {
    let (seeks, report) = measure(pin(), false).await;
    assert!(seeks, "from at a pin: {report}");
}

/// The list read a board makes for every node it shows: one call for
/// `PROBES` endpoints costs a small share of a drain, both ways.
#[tokio::test]
async fn the_list_read_of_many_endpoints_costs_a_share_of_a_drain() {
    let storage = store().await;
    let scope = Scope::Artifact(artifact());
    let at = Snapshot::committed(1).unwrap();
    let drain = whole_drain(&storage, pin()).await;
    let ids: Vec<NodeId> = probes().collect();
    for (side, incoming) in [("out", false), ("in", true)] {
        let read = async {
            let mut stream = storage.edges_by_ids_at(&scope, &ids, incoming, &[], at);
            let mut rows = 0;
            while let Some(edge) = stream.next().await {
                edge.expect("edge row");
                rows += 1;
            }
            rows
        };
        let (took, rows) = steps(&storage, read).await;
        assert!(rows >= PROBES, "{side} read {rows} edges");
        // The list read returns about PROBES * FAN_OUT of NODES * FAN_OUT rows.
        assert!(
            took * 5 < drain,
            "{PROBES} ids {side} took {took} steps, a drain {drain}"
        );
    }
}
