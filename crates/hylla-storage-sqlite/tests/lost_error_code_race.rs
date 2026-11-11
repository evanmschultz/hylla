//! A lost create race stays typed drift while readers hammer the loser's own
//! store and its rival's.
//!
//! A racer's failure must name what happened to it: a rival's lock, or the
//! winner's committed row. A reader sharing the loser's connection is the
//! pressure that could blur the two, because a failed step's code lives on the
//! connection and another statement run before it is read would replace it
//! with a code no failed step can return. Each store runs one operation at a
//! time on its connection, so no read can land between a step and its code.
//! Readers hammer both handles through every round; the rounds multiply the
//! odds of catching a regression, since each round hits the window only
//! sometimes.

use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use hylla_model::{
    ChangeSet, Node, NodeCore, NodeId, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
    corpus_concept_namespace,
};
use hylla_storage::traits::InitializeContentExpected;
use hylla_storage::{CasExpectation, CasIntent};
use hylla_storage_sqlite::{SqliteError, SqliteStorage, WriteContention};
use tokio::sync::Barrier;

const ROUNDS: usize = 40;
const RACERS: usize = 16;
const READERS_PER_HANDLE: usize = 4;

fn concept_id(segment: &str) -> NodeId {
    NodeIdBuilder::new(&corpus_concept_namespace())
        .segment(segment)
        .build()
}

fn concept(segment: &str, content: &str) -> Node {
    Node {
        core: NodeCore {
            id: concept_id(segment),
            scope: Scope::Corpus,
            kind: "concept.Concept".into(),
            name: segment.into(),
            locator: None,
            content: Some(content.to_string()),
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        axes: hylla_test_support::fixtures::fixture_axes(),
        version: SnapshotWindow::open(Snapshot::committed(1).expect("c1")),
        enrichment: None,
    }
}

fn create_missing(id: &NodeId) -> CasExpectation {
    CasExpectation {
        node_id: id.clone(),
        expected_version_start: Snapshot::committed(1).expect("c1"),
        intent: CasIntent::InitializeContent {
            expected: InitializeContentExpected::Missing,
        },
    }
}

/// Short in-statement wait so attempts fail and retry often, with attempts
/// enough that sixteen racers always clear the lock inside the budget.
fn declared_contention() -> WriteContention {
    WriteContention::new(
        Duration::from_millis(20),
        NonZeroU32::new(64).expect("attempts"),
        Duration::from_millis(1),
        Duration::from_millis(20),
    )
    .expect("valid declared contention policy")
}

async fn racing_handle(path: &std::path::Path) -> SqliteStorage {
    let storage = SqliteStorage::open_local(
        path,
        hylla_model::GraphRole::Corpus,
        Some(declared_contention()),
    )
    .await
    .expect("open_local");
    storage
        .configure_write_contention(declared_contention())
        .await
        .expect("configure contention");
    storage
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_lost_race_is_typed_drift_even_when_a_same_connection_read_overwrites_the_error_code() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("lost-error-code.db");
    let a = racing_handle(&path).await;
    a.ensure_schema().await.expect("ensure schema");
    let b = racing_handle(&path).await;
    let probe = concept_id("reader-probe");
    a.apply(ChangeSet {
        position: hylla_test_support::fixtures::fixture_position(),
        scope: Scope::Corpus,
        evict_file_paths: Vec::new(),
        nodes: vec![concept("reader-probe", "read by every reader")],
        edges: Vec::new(),
    })
    .await
    .expect("seed the node readers fetch");

    let mut unexpected = Vec::new();
    for round in 0..ROUNDS {
        let segment = format!("lost-code-race-{round}");
        let id = concept_id(&segment);

        let stop = Arc::new(AtomicBool::new(false));
        let mut readers = Vec::new();
        for handle in [&a, &b] {
            for _ in 0..READERS_PER_HANDLE {
                let storage = handle.clone();
                let stop = Arc::clone(&stop);
                let probe = probe.clone();
                readers.push(tokio::spawn(async move {
                    while !stop.load(Ordering::Relaxed) {
                        // Row-returning reads hold SHARED across their steps,
                        // which is what a rival handle's writer contends
                        // with; their answers are irrelevant here.
                        let _ = storage.get_node(&Scope::Corpus, &probe).await;
                        let _ = storage.graph_head(None).await;
                        tokio::task::yield_now().await;
                    }
                }));
            }
        }

        let barrier = Arc::new(Barrier::new(RACERS));
        let mut racers = Vec::with_capacity(RACERS);
        for racer in 0..RACERS {
            let storage = if racer % 2 == 0 { a.clone() } else { b.clone() };
            let barrier = Arc::clone(&barrier);
            let id = id.clone();
            let segment = segment.clone();
            racers.push(tokio::spawn(async move {
                let cs = ChangeSet {
                    position: hylla_test_support::fixtures::fixture_position(),
                    scope: Scope::Corpus,
                    evict_file_paths: Vec::new(),
                    nodes: vec![concept(&segment, &format!("racer {racer}"))],
                    edges: Vec::new(),
                };
                barrier.wait().await;
                storage.apply_cas(cs, create_missing(&id)).await
            }));
        }

        let mut winners = 0_usize;
        for racer in racers {
            match racer.await.expect("racer task") {
                Ok(_) => winners += 1,
                Err(SqliteError::CasDrift { .. }) => {}
                Err(other) => unexpected.push(format!("round {round}: {other:?}")),
            }
        }
        stop.store(true, Ordering::Relaxed);
        for reader in readers {
            reader.await.expect("reader task");
        }
        assert_eq!(
            winners, 1,
            "round {round}: exactly one racer creates the node"
        );
    }

    assert!(
        unexpected.is_empty(),
        "every loser must see typed CasDrift, got: {unexpected:#?}"
    );
}
