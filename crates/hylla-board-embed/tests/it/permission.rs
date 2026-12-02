//! Permission is read last before a request and again before storing.

use crate::support;

use hylla_board_embed::{PieceNow, Turn};
use pretty_assertions::assert_eq;
use support::{Rig, node, settings};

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
    assert_eq!(rig.store.row().defers, vec![(node("private"), 120_000)]);
    assert_eq!(rig.store.row().gone, vec![node("deleted")]);
    assert_eq!(rig.store.row().failures, vec![]);
    assert_eq!(rig.tries(), vec![("private".to_owned(), 0)]);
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
async fn pieces_read_as_gone_lose_their_queue_rows() {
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
    let second = worker.turn().await;
    let third = worker.turn().await;

    assert_eq!(first, Turn::NothingSent { held: 0, gone: 10 });
    assert!(
        matches!(second, Turn::Published { embedded: 2, .. }),
        "{second:?}"
    );
    assert_eq!(third, Turn::Idle { wait_ms: 10_000 });
    assert_eq!(
        rig.published(),
        vec![vec!["behind1".to_owned(), "behind2".to_owned()]]
    );
    let removed: Vec<_> = gone.iter().map(|name| node(name)).collect();
    assert_eq!(rig.store.row().gone, removed);
    assert_eq!(rig.store.row().queue.len(), 0, "no gone row is left");
    assert_eq!(rig.store.row().defers, vec![]);
    assert_eq!(rig.store.row().failures, vec![]);
}

#[tokio::test]
async fn a_page_sets_its_pieces_aside_in_one_store_call() {
    let rig = Rig::new();
    for (n, name) in (1..).zip(["a", "b", "c"]) {
        rig.piece(name, n);
        rig.pieces.change(
            name,
            PieceNow::Held {
                reason: "private column".to_owned(),
            },
        );
    }

    let turn = rig.worker("w1").turn().await;

    assert_eq!(turn, Turn::NothingSent { held: 3, gone: 0 });
    let calls = rig.log.store_calls();
    assert_eq!(
        calls.iter().filter(|call| *call == "set_aside").count(),
        1,
        "{calls:?}"
    );
    assert_eq!(
        rig.store.row().defers,
        vec![
            (node("a"), 120_000),
            (node("b"), 120_000),
            (node("c"), 120_000)
        ]
    );
}

#[tokio::test]
async fn a_page_with_nothing_to_set_aside_makes_no_set_aside_call() {
    let rig = Rig::new();
    rig.piece("a", 1);

    rig.worker("w1").turn().await;

    assert_eq!(rig.published(), vec![vec!["a".to_owned()]]);
    let calls = rig.log.store_calls();
    assert!(!calls.iter().any(|call| call == "set_aside"), "{calls:?}");
}

fn parked() -> PieceNow {
    PieceNow::Parked {
        reason: "comments are not embedded".to_owned(),
    }
}

fn piece_reads(rig: &Rig) -> usize {
    rig.log
        .entries()
        .iter()
        .filter(|entry| *entry == "pieces.read")
        .count()
}

#[tokio::test]
async fn a_parked_piece_is_not_read_again_until_the_switch_turns_on() {
    let rig = Rig::new();
    rig.piece("c", 1);
    rig.pieces.change("c", parked());
    rig.pieces.row().parked_lifted = false;
    let mut worker = rig.worker("w1");

    let first = worker.turn().await;
    rig.timer.advance(10 * settings().held_wait_ms);
    let mut later = Vec::new();
    for _ in 0..3 {
        later.push(worker.turn().await);
    }

    assert_eq!(first, Turn::NothingSent { held: 1, gone: 0 });
    assert_eq!(piece_reads(&rig), 1, "read once: {later:?}");
    assert!(
        later
            .iter()
            .all(|turn| !matches!(turn, Turn::NothingSent { .. } | Turn::Published { .. })),
        "{later:?}"
    );
    assert_eq!(later.last(), Some(&Turn::Idle { wait_ms: 10_000 }));
    assert_eq!(rig.store.row().parked, vec![node("c")]);
    assert_eq!(rig.store.row().defers, vec![]);
    let calls = rig.log.store_calls();
    assert!(!calls.iter().any(|call| call == "unpark"), "{calls:?}");

    rig.pieces.row().parked_lifted = true;
    rig.pieces.change(
        "c",
        PieceNow::Allowed {
            text: "c".to_owned(),
            fingerprint: support::fingerprint(1),
        },
    );
    let woken = worker.turn().await;

    assert_eq!(rig.store.row().unparks, 1);
    assert!(
        matches!(woken, Turn::Published { embedded: 1, .. }),
        "{woken:?}"
    );
    assert_eq!(rig.published(), vec![vec!["c".to_owned()]]);
}

#[tokio::test]
async fn a_piece_parked_right_before_the_send_is_parked_and_not_sent() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    rig.pieces.row().parked_lifted = false;
    let mut fired = false;
    rig.pieces.row().on_read = Some(Box::new(move |read, row| {
        if !fired && *read == node("b") {
            fired = true;
            row.pieces.insert(node("a"), parked());
            row.revision += 1;
        }
    }));

    let turn = rig.worker("w1").turn().await;

    assert_eq!(rig.model.texts(), vec![vec!["b".to_owned()]]);
    assert_eq!(rig.published(), vec![vec!["b".to_owned()]]);
    assert_eq!(rig.store.row().parked, vec![node("a")]);
    assert_eq!(rig.store.row().defers, vec![]);
    let a = rig.store.row().queue[0].clone();
    assert_eq!((a.node_id, a.next_try_ms), (node("a"), support::PARKED));
    assert!(
        matches!(
            turn,
            Turn::Published {
                embedded: 1,
                held: 1,
                ..
            }
        ),
        "{turn:?}"
    );
}

#[tokio::test]
async fn with_the_switch_on_and_nothing_parked_a_turn_wakes_nothing() {
    let rig = Rig::new();
    let mut worker = rig.worker("w1");

    assert_eq!(worker.turn().await, Turn::Idle { wait_ms: 10_000 });
    assert_eq!(worker.turn().await, Turn::Idle { wait_ms: 10_000 });

    assert_eq!(rig.store.row().unparks, 0, "no write");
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
