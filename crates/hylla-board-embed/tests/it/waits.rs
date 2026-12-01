//! How long the loop waits after a turn, so the paid model is never called
//! again at once without progress.

use crate::support;

use hylla_board_embed::{PieceNow, Turn};
use pretty_assertions::assert_eq;
use support::{Rig, fingerprint, settings};

fn published(embedded: u64, too_long: u64) -> Turn {
    Turn::Published {
        embedded,
        too_long,
        changed: 0,
        not_queued: 0,
        held: 0,
        gone: 0,
        withdrawn: 2,
        failed: 0,
    }
}

#[test]
fn a_published_turn_that_stored_nothing_waits_like_an_idle_one() {
    let settings = settings();
    assert_eq!(published(0, 0).wait_ms(&settings), settings.idle_wait_ms);
}

#[test]
fn a_published_turn_that_stored_something_goes_on_at_once() {
    let settings = settings();
    assert_eq!(published(1, 0).wait_ms(&settings), 0);
    assert_eq!(published(0, 1).wait_ms(&settings), 0);
}

#[test]
fn a_lost_fence_waits_like_an_idle_turn() {
    let settings = settings();
    assert_eq!(Turn::FenceLost.wait_ms(&settings), settings.idle_wait_ms);
}

#[tokio::test]
async fn the_loop_sleeps_between_model_calls_while_every_answer_is_withdrawn() {
    let rig = Rig::new();
    rig.piece("a", 1);
    let pieces = rig.pieces.clone();
    let mut edits = 1;
    rig.model.on_call(move || {
        edits += 1;
        pieces.change(
            "a",
            PieceNow::Allowed {
                text: format!("a, edit {edits}"),
                fingerprint: fingerprint(edits),
            },
        );
    });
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
