//! How the worker handles a provider that is down, a refused text, and a
//! text too long for the model.

mod support;

use hylla_board_embed::{PieceFailure, Timer, Turn};
use pretty_assertions::assert_eq;
use support::{FakeWorker, Rig, RowState, fingerprint, node};

/// Runs turns until one pauses, skipping the claims a lease that ran out
/// during a long wait asks for.
async fn next_pause(worker: &mut FakeWorker) -> i64 {
    for _ in 0..3 {
        match worker.turn().await {
            Turn::Paused { wait_ms, .. } => return wait_ms,
            Turn::FenceLost => {}
            other => panic!("expected a pause, got {other:?}"),
        }
    }
    panic!("no pause in three turns");
}

#[tokio::test]
async fn a_provider_down_for_many_turns_doubles_its_probe_delay_and_counts_no_tries() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    rig.model.row().down = Some("service down".to_owned());
    let mut worker = rig.worker("w1");

    for _ in 0..9 {
        let wait = next_pause(&mut worker).await;
        rig.timer.advance(wait);
    }

    let delays: Vec<i64> = rig
        .store
        .row()
        .provider_failed
        .iter()
        .map(|(_, delay)| *delay)
        .collect();
    assert_eq!(
        delays,
        vec![
            1_000, 2_000, 4_000, 8_000, 16_000, 32_000, 60_000, 60_000, 60_000
        ]
    );
    assert_eq!(rig.model.row().calls.len(), 9, "one probe per pause");
    assert_eq!(rig.store.row().failures, vec![]);
    assert_eq!(rig.tries(), vec![("a".to_owned(), 0), ("b".to_owned(), 0)]);

    rig.model.row().down = None;
    let mut turn = worker.turn().await;
    if turn == Turn::FenceLost {
        turn = worker.turn().await;
    }

    assert_eq!(rig.store.row().recovered, 1);
    assert_eq!(rig.store.row().provider_failure, None);
    assert_eq!(rig.published(), vec![vec!["a".to_owned(), "b".to_owned()]]);
    assert!(
        matches!(turn, Turn::Published { embedded: 2, .. }),
        "{turn:?}"
    );
}

/// A board whose provider pause, stored by an earlier worker, runs until
/// time 201000.
fn paused_board() -> Rig {
    let rig = Rig::new();
    rig.piece("a", 1);
    {
        let mut row = rig.store.row();
        row.provider_failure = Some("no credit".to_owned());
        row.provider_failures = 3;
        row.provider_next_probe_ms = Some(201_000);
    }
    rig
}

#[tokio::test]
async fn a_restarted_worker_does_not_call_the_model_before_the_stored_probe_time() {
    let rig = paused_board();
    let mut first = rig.worker("before-restart");
    assert_eq!(
        first.turn().await,
        Turn::Paused {
            reason: "no credit".to_owned(),
            wait_ms: 200_000
        }
    );
    first.stop().await.expect("release");
    rig.timer.advance(1_000);

    let mut restarted = rig.worker("after-restart");
    let turn = restarted.turn().await;

    assert_eq!(
        turn,
        Turn::Paused {
            reason: "no credit".to_owned(),
            wait_ms: 199_000
        }
    );
    assert_eq!(rig.model.row().calls.len(), 0, "model calls");
}

#[tokio::test]
async fn a_worker_taking_over_an_ended_lease_does_not_call_the_model_before_the_stored_probe_time()
{
    let rig = paused_board();
    let mut first = rig.worker("crashed");
    first.turn().await;
    drop(first);
    rig.timer.advance(61_000);

    let mut taker = rig.worker("taker");
    let turn = taker.turn().await;

    assert_eq!(
        rig.store.row().claims,
        vec!["crashed".to_owned(), "taker".to_owned()]
    );
    assert_eq!(
        turn,
        Turn::Paused {
            reason: "no credit".to_owned(),
            wait_ms: 139_000
        }
    );
    assert_eq!(rig.model.row().calls.len(), 0, "model calls");
}

#[tokio::test]
async fn a_refused_batch_is_sent_again_one_piece_at_a_time() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    rig.piece("c", 3);
    rig.store.row().queue[1].tries = 2;
    rig.model.row().bad.insert("b".to_owned());

    let turn = rig.worker("w1").turn().await;

    assert_eq!(
        rig.model.texts(),
        vec![
            vec!["a".to_owned(), "b".to_owned(), "c".to_owned()],
            vec!["a".to_owned()],
            vec!["b".to_owned()],
            vec!["c".to_owned()],
        ]
    );
    assert_eq!(
        rig.store.row().failures,
        vec![PieceFailure {
            node_id: node("b"),
            version_start: hylla_model::Snapshot::new(1),
            fingerprint: fingerprint(2),
            error: "the provider refused this text".to_owned(),
            retry_in_ms: 4_000,
            max_tries: 5,
        }]
    );
    assert_eq!(rig.published(), vec![vec!["a".to_owned(), "c".to_owned()]]);
    assert!(
        matches!(
            turn,
            Turn::Published {
                embedded: 2,
                failed: 1,
                ..
            }
        ),
        "{turn:?}"
    );
}

#[tokio::test]
async fn a_refused_batch_of_one_counts_one_try() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.model.row().bad.insert("a".to_owned());

    rig.worker("w1").turn().await;

    assert_eq!(rig.model.row().calls.len(), 1, "model calls");
    assert_eq!(rig.tries(), vec![("a".to_owned(), 1)]);
    assert_eq!(rig.published(), Vec::<Vec<String>>::new());
}

#[tokio::test]
async fn a_provider_failure_during_the_one_by_one_retry_pauses_and_counts_no_tries() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    rig.model.row().bad.insert("a".to_owned());
    let model = rig.model.clone();
    rig.model.on_call(move || {
        let mut row = model.row();
        if row.calls.len() == 2 {
            row.down = Some("key refused".to_owned());
        }
    });

    let turn = rig.worker("w1").turn().await;

    assert_eq!(
        turn,
        Turn::Paused {
            reason: "key refused".to_owned(),
            wait_ms: 1_000
        }
    );
    assert_eq!(rig.store.row().failures, vec![]);
    assert_eq!(rig.published(), Vec::<Vec<String>>::new());
}

/// The pause a call that hangs ends in, under the test settings.
fn timed_out() -> Turn {
    Turn::Paused {
        reason: "the model did not answer in 30000 ms".to_owned(),
        wait_ms: 1_000,
    }
}

#[tokio::test]
async fn a_model_that_never_answers_ends_at_the_timeout_inside_the_lease_and_pauses() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.model.row().hangs = true;
    let mut worker = rig.worker("w1");

    let turn = worker.turn().await;

    assert_eq!(turn, timed_out());
    assert_eq!(rig.timer.now_ms(), 31_000, "the clock moved by the timeout");
    let lease_until = worker.fence().expect("lease").lease_until_ms;
    assert!(
        lease_until > rig.timer.now_ms(),
        "lease ends at {lease_until}"
    );
    assert_eq!(rig.store.row().provider_failed.len(), 1, "provider_failed");
    assert_eq!(rig.store.row().failures, vec![]);
    assert_eq!(rig.tries(), vec![("a".to_owned(), 0)]);
    assert_eq!(rig.published(), Vec::<Vec<String>>::new());
}

#[tokio::test]
async fn a_call_that_hangs_during_the_one_by_one_retry_pauses_and_counts_no_tries() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    rig.model.row().bad.insert("a".to_owned());
    let model = rig.model.clone();
    rig.model.on_call(move || {
        let mut row = model.row();
        if row.calls.len() == 2 {
            row.hangs = true;
        }
    });

    let turn = rig.worker("w1").turn().await;

    assert_eq!(turn, timed_out());
    assert_eq!(
        rig.model.texts(),
        vec![vec!["a".to_owned(), "b".to_owned()], vec!["a".to_owned()]]
    );
    assert_eq!(rig.timer.now_ms(), 31_000, "the clock moved by the timeout");
    assert_eq!(rig.store.row().provider_failed.len(), 1, "provider_failed");
    assert_eq!(rig.store.row().failures, vec![]);
    assert_eq!(rig.published(), Vec::<Vec<String>>::new());
}

#[tokio::test]
async fn a_text_too_long_is_published_as_too_long_and_never_sent_again() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("long", 2);
    rig.model.row().too_long.insert("long".to_owned());
    let mut worker = rig.worker("w1");

    let turn = worker.turn().await;
    let next = worker.turn().await;

    assert_eq!(
        rig.model.texts(),
        vec![vec!["a".to_owned(), "long".to_owned()]]
    );
    assert_eq!(
        rig.published(),
        vec![vec!["a".to_owned(), "long".to_owned()]]
    );
    assert_eq!(rig.store.row().queue[0].state, RowState::TooLong);
    assert_eq!(rig.store.row().failures, vec![]);
    assert!(
        matches!(
            turn,
            Turn::Published {
                embedded: 1,
                too_long: 1,
                ..
            }
        ),
        "{turn:?}"
    );
    assert_eq!(next, Turn::Idle { wait_ms: 10_000 });
}
