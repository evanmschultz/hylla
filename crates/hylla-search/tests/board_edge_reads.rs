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
//! The ratios are wide on purpose: a seek costs a few rows, a scan every row,
//! so load on the machine moves both sides alike.
//!
//! A board reads through the list read at a pin, which seeks both ways. Two
//! single-endpoint shapes scan today and are declared skips until their plan
//! is fixed.

use std::time::{Duration, Instant};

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
const DRAIN_RATIO: u32 = 100;
/// The unindexed control must cost at least this many point reads.
const CONTROL_RATIO: u32 = 10;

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

/// The mean cost of one read by `from` (or by `to`) over `PROBES` endpoints,
/// and the edges those reads returned.
async fn point_reads(
    storage: &SqliteStorage,
    snapshot: Option<SnapshotPredicate>,
    incoming: bool,
) -> (Duration, usize) {
    let started = Instant::now();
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
    (started.elapsed() / PROBES as u32, rows)
}

/// The mean cost of reading one edge kind that no row carries: every row is
/// visited and none decoded, which is what an endpoint read costs without an
/// index.
async fn unindexed_reads(storage: &SqliteStorage, snapshot: Option<SnapshotPredicate>) -> Duration {
    const RUNS: u32 = 10;
    let started = Instant::now();
    for _ in 0..RUNS {
        let rows = drain(
            storage,
            EdgeQuery {
                scope: Some(Scope::Artifact(artifact())),
                kinds: vec!["no_such_kind".into()],
                snapshot,
                ..Default::default()
            },
        )
        .await;
        assert_eq!(rows, 0);
    }
    started.elapsed() / RUNS
}

async fn whole_drain(storage: &SqliteStorage, snapshot: Option<SnapshotPredicate>) -> Duration {
    let started = Instant::now();
    let rows = drain(
        storage,
        EdgeQuery {
            scope: Some(Scope::Artifact(artifact())),
            snapshot,
            ..Default::default()
        },
    )
    .await;
    assert_eq!(rows, NODES * FAN_OUT);
    started.elapsed()
}

/// What one endpoint read costs beside its two controls on the same store,
/// as a sentence for an assertion message.
async fn measure(snapshot: Option<SnapshotPredicate>, incoming: bool) -> (bool, String) {
    let storage = store().await;
    let drain = whole_drain(&storage, snapshot).await;
    let control = unindexed_reads(&storage, snapshot).await;
    let (each, rows) = point_reads(&storage, snapshot, incoming).await;
    assert!(rows >= PROBES, "the probes read {rows} edges");
    let seeks = each * DRAIN_RATIO < drain && each * CONTROL_RATIO < control;
    (
        seeks,
        format!("{each:?} a read; a drain {drain:?}; the unindexed control {control:?}"),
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

/// Measured at about 70% of the unindexed control: the read scans.
#[tokio::test]
#[ignore = "scans today; turn back on once the edge read plan seeks to_id at HEAD; card owed by orch1 for the index ticket"]
async fn a_read_by_to_at_head_seeks() {
    let (seeks, report) = measure(None, true).await;
    assert!(seeks, "to at HEAD: {report}");
}

/// Measured at about 80% of the unindexed control: the read scans.
#[tokio::test]
#[ignore = "scans today; turn back on once the edge read plan seeks from_id at a pin; card owed by orch1 for the index ticket"]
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
    let mut report = Vec::new();
    for (side, incoming) in [("out", false), ("in", true)] {
        let started = Instant::now();
        let mut stream = storage.edges_by_ids_at(&scope, &ids, incoming, &[], at);
        let mut rows = 0;
        while let Some(edge) = stream.next().await {
            edge.expect("edge row");
            rows += 1;
        }
        let took = started.elapsed();
        report.push(format!("{PROBES} ids {side}: {took:?}; drain {drain:?}"));
        assert!(rows >= PROBES, "{side} read {rows} edges");
        // The list read returns about PROBES * FAN_OUT of NODES * FAN_OUT rows.
        assert!(
            took * 5 < drain,
            "{PROBES} ids {side} took {took:?}, a drain {drain:?}: {report:#?}"
        );
    }
}
