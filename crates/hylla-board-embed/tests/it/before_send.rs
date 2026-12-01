//! Policy is read one last time right before each request to the model.

use crate::support;

use hylla_board_embed::{PieceNow, Turn};
use pretty_assertions::assert_eq;
use support::{PiecesRow, Rig, node, settings};

/// Makes a piece private and moves the revision, as a policy change does.
fn make_private(row: &mut PiecesRow, name: &str) {
    row.pieces.insert(
        node(name),
        PieceNow::Held {
            reason: "private column".to_owned(),
        },
    );
    row.revision += 1;
}

fn texts(batches: &[&[&str]]) -> Vec<Vec<String>> {
    batches
        .iter()
        .map(|batch| batch.iter().map(|text| (*text).to_owned()).collect())
        .collect()
}

#[tokio::test]
async fn a_piece_made_private_while_a_later_piece_is_read_never_reaches_the_model() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    let mut fired = false;
    rig.pieces.row().on_read = Some(Box::new(move |read, row| {
        if !fired && *read == node("b") {
            fired = true;
            make_private(row, "a");
        }
    }));

    let turn = rig.worker("w1").turn().await;

    assert_eq!(rig.model.texts(), texts(&[&["b"]]));
    assert_eq!(rig.published(), texts(&[&["b"]]));
    assert_eq!(rig.store.row().defers, vec![(node("a"), 120_000)]);
    assert_eq!(rig.tries(), vec![("a".to_owned(), 0)]);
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
async fn a_piece_made_private_during_the_lease_renewal_before_the_call_never_reaches_the_model() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    // The lease claimed at 1000 ends at 61000. At 58000 a call has no room
    // left inside it, so the lease is renewed right before the call.
    let timer = rig.timer.clone();
    let mut fired = false;
    rig.pieces.row().on_read = Some(Box::new(move |_, _| {
        if !fired {
            fired = true;
            timer.advance(57_000);
        }
    }));
    let pieces = rig.pieces.clone();
    rig.store.row().on_renew = Some(Box::new(move || make_private(&mut pieces.row(), "a")));

    rig.worker("w1").turn().await;

    assert!(
        rig.log.store_calls().iter().any(|call| call == "renew"),
        "{:?}",
        rig.log.store_calls()
    );
    assert_eq!(rig.model.texts(), texts(&[&["b"]]));
    assert_eq!(rig.published(), texts(&[&["b"]]));
}

#[tokio::test]
async fn a_piece_made_private_while_its_batch_is_refused_is_not_sent_again_alone() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    rig.piece("c", 3);
    rig.model.row().bad.insert("b".to_owned());
    let pieces = rig.pieces.clone();
    let mut fired = false;
    rig.model.on_call(move || {
        if !fired {
            fired = true;
            make_private(&mut pieces.row(), "b");
        }
    });

    let turn = rig.worker("w1").turn().await;

    assert_eq!(
        rig.model.texts(),
        texts(&[&["a", "b", "c"], &["a"], &["c"]])
    );
    assert_eq!(rig.published(), texts(&[&["a", "c"]]));
    assert_eq!(rig.store.row().failures, vec![]);
    assert_eq!(rig.store.row().defers, vec![(node("b"), 120_000)]);
    assert!(
        matches!(
            turn,
            Turn::Published {
                embedded: 2,
                held: 1,
                failed: 0,
                ..
            }
        ),
        "{turn:?}"
    );
}

#[tokio::test]
async fn a_piece_made_private_during_an_earlier_single_retry_is_not_sent() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    rig.piece("c", 3);
    rig.model.row().bad.insert("b".to_owned());
    let pieces = rig.pieces.clone();
    let mut calls = 0;
    rig.model.on_call(move || {
        calls += 1;
        if calls == 2 {
            make_private(&mut pieces.row(), "c");
        }
    });

    rig.worker("w1").turn().await;

    // "a" was answered alone, so "b" is charged with no probe.
    assert_eq!(
        rig.model.texts(),
        texts(&[&["a", "b", "c"], &["a"], &["b"]])
    );
    assert_eq!(rig.published(), texts(&[&["a"]]));
    assert_eq!(rig.store.row().failures.len(), 1, "failures");
    assert_eq!(rig.store.row().defers, vec![(node("c"), 120_000)]);
}

#[tokio::test]
async fn a_revision_unreadable_right_before_the_call_sends_nothing() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.pieces.row().on_read = Some(Box::new(|_, row| row.revision_fails = true));

    let turn = rig.worker("w1").turn().await;

    assert_eq!(rig.model.row().calls.len(), 0, "model calls");
    assert_eq!(
        turn,
        Turn::PortError {
            message: "policy revision unreadable".to_owned()
        }
    );
}

#[tokio::test]
async fn a_revision_that_never_settles_sends_nothing_and_the_turn_waits() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.pieces.row().revision_moves = true;

    let turn = rig.worker("w1").turn().await;

    assert_eq!(rig.model.row().calls.len(), 0, "model calls");
    assert_eq!(rig.published(), Vec::<Vec<String>>::new());
    let settings = settings();
    assert_eq!(turn.wait_ms(&settings), settings.idle_wait_ms, "{turn:?}");
    assert_eq!(turn, Turn::PolicyMoving);
}
