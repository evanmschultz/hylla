//! Permission is read last before a request and again before storing.

mod support;

use hylla_board_embed::{PieceNow, Turn};
use pretty_assertions::assert_eq;
use support::{Rig, node};

#[tokio::test]
async fn a_piece_made_private_or_deleted_after_selection_never_reaches_the_model() {
    let rig = Rig::new();
    rig.piece("open", 1);
    rig.piece("private", 2);
    rig.piece("deleted", 3);
    rig.pieces.change(
        "private",
        PieceNow::Held {
            reason: "private column".to_owned(),
        },
    );
    rig.pieces.change("deleted", PieceNow::Gone);

    let turn = rig.worker("w1").turn().await;

    assert_eq!(rig.model.texts(), vec![vec!["open".to_owned()]]);
    assert_eq!(rig.published(), vec![vec!["open".to_owned()]]);
    assert_eq!(
        rig.store.row().defers,
        vec![(node("private"), 120_000), (node("deleted"), 120_000)]
    );
    assert_eq!(rig.store.row().failures, vec![]);
    assert_eq!(
        rig.tries(),
        vec![("private".to_owned(), 0), ("deleted".to_owned(), 0)]
    );
    assert_eq!(
        turn,
        Turn::Published {
            embedded: 1,
            too_long: 0,
            changed: 0,
            not_queued: 0,
            held: 1,
            gone: 1,
            withdrawn: 0,
            failed: 0,
        }
    );
}

#[tokio::test]
async fn a_failed_policy_read_sends_nothing() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    rig.pieces.row().read_fails.insert(node("b"));

    let turn = rig.worker("w1").turn().await;

    assert_eq!(rig.model.row().calls.len(), 0, "model calls");
    assert_eq!(rig.published(), Vec::<Vec<String>>::new());
    assert_eq!(
        turn,
        Turn::PortError {
            message: "policy read failed".to_owned()
        }
    );
}

#[tokio::test]
async fn a_failed_revision_read_before_the_call_sends_nothing() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.pieces.row().revision_fails = true;

    rig.worker("w1").turn().await;

    assert_eq!(rig.model.row().calls.len(), 0, "model calls");
}

#[tokio::test]
async fn a_policy_change_during_the_call_stores_nothing_for_that_piece() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    rig.piece("c", 3);
    let pieces = rig.pieces.clone();
    rig.model.on_call(move || {
        pieces.change(
            "b",
            PieceNow::Held {
                reason: "comments switched off".to_owned(),
            },
        );
    });

    let turn = rig.worker("w1").turn().await;

    assert_eq!(
        rig.model.texts(),
        vec![vec!["a".to_owned(), "b".to_owned(), "c".to_owned()]]
    );
    assert_eq!(rig.published(), vec![vec!["a".to_owned(), "c".to_owned()]]);
    let Turn::Published { withdrawn, .. } = turn else {
        panic!("not published: {turn:?}");
    };
    assert_eq!(withdrawn, 1);
}

#[tokio::test]
async fn a_rewritten_piece_during_the_call_stores_nothing_for_it() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    let pieces = rig.pieces.clone();
    rig.model.on_call(move || {
        pieces.change(
            "b",
            PieceNow::Allowed {
                text: "b, edited".to_owned(),
                fingerprint: support::fingerprint(22),
            },
        );
    });

    rig.worker("w1").turn().await;

    assert_eq!(rig.published(), vec![vec!["a".to_owned()]]);
}

#[tokio::test]
async fn a_failed_revision_read_after_the_call_stores_nothing() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    let pieces = rig.pieces.clone();
    rig.model
        .on_call(move || pieces.row().revision_fails = true);

    let turn = rig.worker("w1").turn().await;

    assert_eq!(rig.model.row().calls.len(), 1, "model calls");
    assert_eq!(rig.published(), Vec::<Vec<String>>::new());
    assert_eq!(
        rig.store.row().queue.len(),
        2,
        "both pieces still wait in the queue"
    );
    assert_eq!(
        turn,
        Turn::PortError {
            message: "policy revision unreadable".to_owned()
        }
    );
    let settings = support::settings();
    assert_eq!(turn.wait_ms(&settings), settings.idle_wait_ms);
}

#[tokio::test]
async fn the_loop_sleeps_between_model_calls_while_the_revision_after_the_call_fails() {
    let rig = Rig::new();
    rig.piece("a", 1);
    let pieces = rig.pieces.clone();
    rig.model
        .on_call(move || pieces.row().revision_fails_once = true);
    let mut worker = rig.worker("w1");
    let mut turns = 0;

    worker
        .run(|_| {
            turns += 1;
            turns < 3
        })
        .await
        .expect("run");

    let calls_and_sleeps: Vec<String> = rig
        .log
        .entries()
        .into_iter()
        .filter(|e| e == "model.embed" || e.starts_with("timer.sleep"))
        .collect();
    assert_eq!(
        calls_and_sleeps,
        vec![
            "model.embed",
            "timer.sleep 10000",
            "model.embed",
            "timer.sleep 10000",
            "model.embed",
        ]
    );
    assert_eq!(rig.published(), Vec::<Vec<String>>::new());
}

#[tokio::test]
async fn pieces_read_as_gone_are_deferred_so_the_pieces_behind_them_are_reached() {
    let rig = Rig::new();
    let gone: Vec<String> = (0..10).map(|n| format!("gone{n}")).collect();
    for (n, name) in (1..).zip(&gone) {
        rig.piece(name, n);
        rig.pieces.change(name, PieceNow::Gone);
    }
    rig.piece("behind1", 101);
    rig.piece("behind2", 102);
    let mut worker = rig.worker("w1");

    let first = worker.turn().await;
    worker.turn().await;
    worker.turn().await;

    assert_eq!(first, Turn::NothingSent { held: 0, gone: 10 });
    assert_eq!(
        rig.published(),
        vec![vec!["behind1".to_owned(), "behind2".to_owned()]]
    );
    let deferred: Vec<_> = gone.iter().map(|name| (node(name), 120_000)).collect();
    assert_eq!(rig.store.row().defers, deferred);
    assert_eq!(rig.store.row().failures, vec![]);
}

#[tokio::test]
async fn a_failed_piece_read_after_a_policy_change_stores_nothing_for_it() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    let pieces = rig.pieces.clone();
    rig.model.on_call(move || {
        let mut row = pieces.row();
        row.revision += 1;
        row.read_fails.insert(node("b"));
    });

    rig.worker("w1").turn().await;

    assert_eq!(rig.published(), vec![vec!["a".to_owned()]]);
}
