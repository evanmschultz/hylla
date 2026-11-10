//! `create` on one id is decided inside the storage write, so racing callers
//! get exactly one winner whether they share a handle or open the file
//! separately, as two processes would.

use std::sync::Arc;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_work::{Author, NewWorkNode, WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind};
use tokio::sync::Barrier;

const RACERS: usize = 16;

/// The run whose step cards the racers create.
const RUN: &str = "run";

async fn open(path: &Utf8PathBuf) -> Arc<WorkGraph> {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped definition"));
    Arc::new(
        WorkGraph::open_at(path, &cascade)
            .await
            .expect("open work graph"),
    )
}

/// Releases `RACERS` creates of one `(Card, key)` at once, racer `i` going
/// through `handles[i % handles.len()]` with a body only it writes.
async fn race(handles: &[Arc<WorkGraph>], key: &str) -> Vec<(String, Result<WorkNode, WorkError>)> {
    let barrier = Arc::new(Barrier::new(RACERS));
    let mut tasks = Vec::with_capacity(RACERS);
    for i in 0..RACERS {
        let work = Arc::clone(&handles[i % handles.len()]);
        let barrier = Arc::clone(&barrier);
        let key = format!("{RUN}:{key}");
        let run = handles[0].id_for(WorkNodeKind::Run, RUN).expect("run id");
        tasks.push(tokio::spawn(async move {
            let body = format!("racer {i} body");
            barrier.wait().await;
            let result = work
                .create(
                    NewWorkNode {
                        kind: WorkNodeKind::Card,
                        key,
                        author: Author::new(format!("racer-{i}")).expect("author"),
                        body: body.clone(),
                        to: Vec::new(),
                    },
                    // A card sits in a column or belongs to a run.
                    &[(WorkEdgeKind::StepOf, run)],
                )
                .await;
            (body, result)
        }));
    }
    let mut out = Vec::with_capacity(RACERS);
    for task in tasks {
        out.push(task.await.expect("racer task"));
    }
    out
}

async fn assert_one_winner(handles: &[Arc<WorkGraph>], key: &str, reader: &WorkGraph) {
    let results = race(handles, key).await;
    let expected_id = reader
        .id_for(WorkNodeKind::Card, &format!("{RUN}:{key}"))
        .expect("id");

    let mut winners = Vec::new();
    for (body, result) in results {
        match result {
            Ok(node) => winners.push((body, node)),
            Err(WorkError::AlreadyExists { id }) => assert_eq!(id, expected_id),
            Err(other) => panic!("{key}: loser must get AlreadyExists, got {other:?}"),
        }
    }
    assert_eq!(
        winners.len(),
        1,
        "exactly one create of {key} may succeed, got {}",
        winners.len()
    );
    let (winner_body, winner) = winners.pop().expect("one winner");

    let stored = reader.node(&expected_id).await.expect("read stored node");
    assert_eq!(stored.body, winner_body, "stored body must be the winner's");
    assert_eq!(stored.uuid, winner.uuid, "stored uuid must be the winner's");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn racing_creates_of_one_id_yield_one_winner_and_typed_already_exists() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(tmp.path().join("work.db")).expect("utf8 path");

    let shared = open(&path).await;
    shared
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Run,
                key: RUN.to_owned(),
                author: Author::new("runner").expect("author"),
                body: "wf".to_owned(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("run");
    assert_one_winner(std::slice::from_ref(&shared), "shared-handle", &shared).await;

    let separate = [open(&path).await, open(&path).await];
    assert_one_winner(&separate, "separate-handles", &shared).await;
}
