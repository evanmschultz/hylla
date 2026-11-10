//! `revise` on one card is decided inside the storage write: of two handles
//! moving the same card from the same version, exactly one lands and the other
//! gets the typed drift error, and every landed move is exactly one closed
//! window followed by one open one.

use std::sync::Arc;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_work::{Author, NewWorkNode, WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind};
use tokio::sync::Barrier;

/// Rounds of racing moves; each round starts from the previous winner, so a
/// stale winner or a double-land in any round breaks the history chain.
const ROUNDS: usize = 6;

async fn open(path: &Utf8PathBuf) -> Arc<WorkGraph> {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped definition"));
    Arc::new(
        WorkGraph::open_at(path, &cascade)
            .await
            .expect("open work graph"),
    )
}

/// A run's step card, which holds its column in its body: the card `revise`
/// moves. A card sits in a column or belongs to a run, so its run comes first.
async fn run_card(work: &WorkGraph, step: &str, author: Author, column: &str) -> WorkNode {
    let run = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Run,
                key: format!("run-{step}"),
                author: author.clone(),
                body: "wf".to_owned(),
                to: Vec::new(),
            },
            &[],
        )
        .await
        .expect("create run");
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Card,
            key: format!("run-{step}:{step}"),
            author,
            body: column.to_owned(),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::StepOf, run.id)],
    )
    .await
    .expect("create card")
}

/// Movers per round, alternating between the two handles; more than two so the
/// pre-write read of several movers lands before any write, which is the window
/// only the storage gate can close.
const MOVERS: usize = 16;

/// `MOVERS` moves of `from` at once, mover `i` through `handles[i % 2]` to a
/// column only it writes.
async fn race(
    handles: &[Arc<WorkGraph>; 2],
    from: &WorkNode,
    round: usize,
) -> Vec<(String, Result<WorkNode, WorkError>)> {
    let barrier = Arc::new(Barrier::new(MOVERS));
    let mut tasks = Vec::new();
    for i in 0..MOVERS {
        let work = Arc::clone(&handles[i % handles.len()]);
        let barrier = Arc::clone(&barrier);
        let from = from.clone();
        tasks.push(tokio::spawn(async move {
            let column = format!("round-{round}-handle-{i}");
            barrier.wait().await;
            let moved = work
                .revise(
                    &from,
                    Author::new(format!("mover-{i}")).expect("author"),
                    column.clone(),
                )
                .await;
            (column, moved)
        }));
    }
    let mut out = Vec::new();
    for task in tasks {
        out.push(task.await.expect("mover task"));
    }
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_handles_moving_one_card_yield_one_winner_and_typed_drift() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(tmp.path().join("work.db")).expect("utf8 path");
    let handles = [open(&path).await, open(&path).await];

    let mut current = run_card(
        &handles[0],
        "contested",
        Author::new("creator").expect("author"),
        "backlog",
    )
    .await;
    let mut expected_columns = vec!["backlog".to_owned()];

    for round in 0..ROUNDS {
        let mut winners = Vec::new();
        for (column, moved) in race(&handles, &current, round).await {
            match moved {
                Ok(node) => winners.push((column, node)),
                Err(WorkError::Drift { id, expected, .. }) => {
                    assert_eq!(id, current.id, "drift names the contested card");
                    assert_eq!(expected, current.uuid, "drift names the stale version");
                }
                Err(other) => panic!("round {round}: loser must get Drift, got {other:?}"),
            }
        }
        assert_eq!(
            winners.len(),
            1,
            "round {round}: exactly one move may land, got {winners:?}"
        );
        let (column, winner) = winners.pop().expect("one winner");
        assert_eq!(winner.body, column);
        assert_ne!(winner.uuid, current.uuid, "a move mints a new version");

        let head = handles[1].node(&current.id).await.expect("HEAD");
        assert_eq!(head, winner, "HEAD is the winner's version");
        expected_columns.push(column);
        current = winner;
    }

    let history = handles[0].history(&current.id).await.expect("history");
    let columns: Vec<&str> = history.iter().map(|v| v.node.body.as_str()).collect();
    assert_eq!(
        columns, expected_columns,
        "one version per landed move, in order"
    );
    for pair in history.windows(2) {
        assert_eq!(
            pair[0].window.version_end,
            Some(pair[1].window.version_start),
            "each move closes the old window exactly where the new one opens"
        );
    }
    assert_eq!(
        history.iter().filter(|v| v.window.is_open()).count(),
        1,
        "exactly one open window"
    );
    assert!(history.last().expect("non-empty").window.is_open());
}

/// A move from a version that is no longer current is refused before any
/// write, and leaves history untouched.
#[tokio::test]
async fn move_from_a_stale_version_is_typed_drift_and_writes_nothing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(tmp.path().join("work.db")).expect("utf8 path");
    let work = open(&path).await;
    let author = Author::new("mover").expect("author");
    let v0 = run_card(&work, "stale", author.clone(), "ready").await;
    work.revise(&v0, author.clone(), "running")
        .await
        .expect("first move");

    let err = work
        .revise(&v0, author, "done")
        .await
        .expect_err("stale version must drift");
    assert!(
        matches!(&err, WorkError::Drift { id, expected, .. } if *id == v0.id && *expected == v0.uuid),
        "{err:?}"
    );
    let history = work.history(&v0.id).await.expect("history");
    assert_eq!(history.len(), 2, "the refused move wrote nothing");
    let head = work.node(&v0.id).await.expect("HEAD");
    assert_eq!(head.body, "running");
    assert_eq!(
        work.nodes_of(WorkNodeKind::Card)
            .await
            .expect("cards at HEAD"),
        vec![head],
        "HEAD holds one card, not one per version"
    );
}
