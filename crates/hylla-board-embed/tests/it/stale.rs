//! A failed piece gets one more try by itself after `failed_retry_wait_ms`,
//! on a turn that finds nothing else due.

use crate::support;

use hylla_board_embed::{PROBE_TEXT, Refused, Timer, Turn};
use pretty_assertions::assert_eq;
use support::{FakeWorker, QueueRow, Rig, RowState, name_of, node, settings};

fn day() -> i64 {
    settings().failed_retry_wait_ms
}

/// Marks piece `name` failed at `failed_at_ms`, at the try limit.
fn failed_at(rig: &Rig, name: &str, failed_at_ms: i64) {
    let mut row = rig.store.row();
    let queued: &mut QueueRow = row
        .queue
        .iter_mut()
        .find(|q| q.node_id == node(name))
        .expect("queued");
    queued.state = RowState::Failed;
    queued.tries = settings().max_tries;
    queued.next_try_ms = failed_at_ms;
}

fn state_and_tries(rig: &Rig, name: &str) -> (RowState, u32) {
    let row = rig.store.row();
    let queued = row
        .queue
        .iter()
        .find(|q| q.node_id == node(name))
        .expect("queued");
    (queued.state, queued.tries)
}

/// One turn, past the claim a lease that ran out during a long wait asks
/// for.
async fn turn(worker: &mut FakeWorker) -> Turn {
    match worker.turn().await {
        Turn::FenceLost => worker.turn().await,
        turn => turn,
    }
}

#[tokio::test]
async fn a_turn_wakes_stale_failed_pieces_after_the_wait() {
    let rig = Rig::new();
    rig.piece("a", 1);
    failed_at(&rig, "a", rig.timer.now_ms());
    let mut worker = rig.worker("w1");

    let early = turn(&mut worker).await;
    rig.timer.advance(day() - 1);
    let still = turn(&mut worker).await;

    assert_eq!(early, Turn::Idle { wait_ms: 10_000 });
    assert_eq!(still, Turn::Idle { wait_ms: 10_000 });
    assert_eq!(rig.store.row().stale_retries, Vec::<i64>::new());
    assert_eq!(state_and_tries(&rig, "a"), (RowState::Failed, 5));

    rig.timer.advance(1);
    let woken = turn(&mut worker).await;

    assert!(
        matches!(woken, Turn::Published { embedded: 1, .. }),
        "{woken:?}"
    );
    assert_eq!(rig.store.row().stale_retries, vec![day()]);
    assert_eq!(rig.published(), vec![vec!["a".to_owned()]]);
}

#[tokio::test]
async fn a_lost_fence_on_the_stale_wake_ends_the_turn() {
    let rig = Rig::new();
    rig.piece("a", 1);
    let mut worker = rig.worker("w1");
    assert_eq!(
        worker.turn().await,
        Turn::Published {
            embedded: 1,
            too_long: 0,
            changed: 0,
            not_queued: 0,
            held: 0,
            gone: 0,
            withdrawn: 0,
            failed: 0,
        }
    );
    rig.piece("b", 2);
    failed_at(&rig, "b", rig.timer.now_ms() - day());
    // Another worker claims the board under a newer epoch.
    rig.store.row().epoch += 1;
    rig.log.clear();

    let lost = worker.turn().await;

    assert_eq!(lost, Turn::FenceLost);
    assert_eq!(worker.fence(), None, "the next turn claims anew");
    assert_eq!(state_and_tries(&rig, "b"), (RowState::Failed, 5));
    let calls = rig.log.store_calls();
    assert_eq!(
        calls.last().map(String::as_str),
        Some("retry_stale"),
        "{calls:?}"
    );
    assert_eq!(rig.model.row().calls.len(), 1, "nothing more was sent");
}

#[tokio::test]
async fn the_daily_retry_costs_one_try_and_fails_again_after_one_failure() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.model.row().bad.insert("a".to_owned());
    failed_at(&rig, "a", rig.timer.now_ms());
    let mut worker = rig.worker("w1");
    rig.timer.advance(day());

    let retried = turn(&mut worker).await;

    assert!(
        matches!(retried, Turn::Published { failed: 1, .. }),
        "{retried:?}"
    );
    assert_eq!(state_and_tries(&rig, "a"), (RowState::Failed, 5));
    assert_eq!(
        rig.model.texts(),
        vec![vec!["a".to_owned()], vec![PROBE_TEXT.to_owned()]],
        "one request for the piece, and the probe"
    );
    let failed_again = rig.timer.now_ms();
    assert_eq!(rig.store.row().failed_at, vec![failed_again]);

    rig.timer.advance(day() - 1);
    let waits = turn(&mut worker).await;

    assert_eq!(waits, Turn::Idle { wait_ms: 10_000 });
    assert_eq!(rig.store.row().stale_retries, vec![day()]);
    assert_eq!(
        rig.model.row().calls.len(),
        2,
        "nothing sent before the wait"
    );

    rig.timer.advance(1);
    let next_day = turn(&mut worker).await;

    assert!(
        matches!(next_day, Turn::Published { failed: 1, .. }),
        "{next_day:?}"
    );
    assert_eq!(rig.store.row().stale_retries, vec![day(), day()]);
    assert_eq!(state_and_tries(&rig, "a"), (RowState::Failed, 5));
}

/// Bad texts due on the same day wake one a turn, each only when nothing
/// else is due, so none shares a batch: each is charged once and failed
/// again, the provider is never paused, and a fresh piece goes first.
#[tokio::test]
async fn three_bad_texts_due_together_never_pause_the_provider() {
    let rig = Rig::new();
    let start = rig.timer.now_ms();
    for (offset, name) in ["a", "b", "c"].into_iter().enumerate() {
        rig.piece(name, offset as u64 + 1);
        rig.model.row().bad.insert(name.to_owned());
        failed_at(&rig, name, start + offset as i64);
    }
    let mut worker = rig.worker("w1");
    rig.timer.advance(day() + 2);

    let first = turn(&mut worker).await;
    rig.piece("f", 9);
    let fresh = turn(&mut worker).await;
    let second = turn(&mut worker).await;
    let third = turn(&mut worker).await;
    let after = turn(&mut worker).await;

    let failed_alone = |turn: &Turn| {
        matches!(
            turn,
            Turn::Published {
                embedded: 0,
                failed: 1,
                ..
            }
        )
    };
    assert!(failed_alone(&first), "{first:?}");
    assert!(
        matches!(
            fresh,
            Turn::Published {
                embedded: 1,
                failed: 0,
                ..
            }
        ),
        "the fresh piece goes first and wakes nothing: {fresh:?}"
    );
    assert!(failed_alone(&second), "{second:?}");
    assert!(failed_alone(&third), "{third:?}");
    assert_eq!(after, Turn::Idle { wait_ms: 10_000 });
    assert_eq!(rig.store.row().stale_retries.len(), 3, "one wake a turn");
    let probe = || vec![PROBE_TEXT.to_owned()];
    let one = |name: &str| vec![name.to_owned()];
    assert_eq!(
        rig.model.texts(),
        vec![
            one("a"),
            probe(),
            one("f"),
            one("b"),
            probe(),
            one("c"),
            probe()
        ],
        "each woken bad text costs two requests: its own, alone, and the probe"
    );
    assert_eq!(
        rig.store.row().provider_failed,
        Vec::<(String, i64)>::new(),
        "never paused"
    );
    let charged: Vec<String> = rig
        .store
        .row()
        .failures
        .iter()
        .map(|failure| name_of(&failure.node_id))
        .collect();
    assert_eq!(charged, ["a", "b", "c"], "each charged once, oldest first");
    for name in ["a", "b", "c"] {
        assert_eq!(state_and_tries(&rig, name), (RowState::Failed, 5), "{name}");
    }
    assert_eq!(rig.published().concat(), ["f"]);
}

#[tokio::test]
async fn a_stale_piece_is_woken_only_when_nothing_is_due() {
    let rig = Rig::new();
    rig.piece("s", 1);
    failed_at(&rig, "s", rig.timer.now_ms() - day());
    rig.piece("f", 2);
    let mut worker = rig.worker("w1");

    let fresh = turn(&mut worker).await;

    assert!(
        matches!(fresh, Turn::Published { embedded: 1, .. }),
        "{fresh:?}"
    );
    assert_eq!(rig.published(), vec![vec!["f".to_owned()]]);
    assert_eq!(rig.store.row().stale_retries, Vec::<i64>::new());
    assert_eq!(state_and_tries(&rig, "s"), (RowState::Failed, 5));

    let woken = turn(&mut worker).await;

    assert!(
        matches!(woken, Turn::Published { embedded: 1, .. }),
        "the woken piece is sent in the turn that woke it: {woken:?}"
    );
    assert_eq!(rig.store.row().stale_retries, vec![day()]);
    assert_eq!(
        rig.published(),
        vec![vec!["f".to_owned()], vec!["s".to_owned()]]
    );
    assert_eq!(
        rig.model.texts(),
        vec![vec!["f".to_owned()], vec!["s".to_owned()]],
        "the woken piece went alone"
    );
}

/// A block that makes every turn end before it sends, with a fresh piece
/// due: the turn reached the page, so the old order would have woken a
/// stale row each time.
async fn ends_early_many_times(block: impl Fn(&Rig), ended: impl Fn(&Turn) -> bool) {
    let rig = Rig::new();
    for name in ["s1", "s2", "s3"] {
        rig.piece(name, 1);
        failed_at(&rig, name, rig.timer.now_ms() - day());
    }
    rig.piece("f", 2);
    let mut worker = rig.worker("w1");

    for _ in 0..6 {
        block(&rig);
        let turn = worker.turn().await;
        assert!(ended(&turn), "{turn:?}");
    }

    assert_eq!(rig.store.row().stale_retries, Vec::<i64>::new());
    for name in ["s1", "s2", "s3"] {
        assert_eq!(state_and_tries(&rig, name), (RowState::Failed, 5), "{name}");
    }
    assert!(rig.store.row().failures.is_empty(), "no piece charged");
}

#[tokio::test]
async fn turns_that_end_early_wake_nothing() {
    ends_early_many_times(
        |rig| rig.pieces.row().revision_fails = true,
        |turn| matches!(turn, Turn::PortError { .. }),
    )
    .await;
    ends_early_many_times(
        |rig| {
            // Each policy check leaves 29000 after a renewal, below the
            // 30000 timeout, so no request fits.
            let timer = rig.timer.clone();
            rig.pieces.row().on_revision = Some(Box::new(move |_| timer.advance(26_000)));
        },
        |turn| *turn == Turn::NoRoom,
    )
    .await;
    ends_early_many_times(
        |rig| rig.store.row().refuse_publish = Some(Refused::WrongPhase),
        |turn| *turn == Turn::Refused(Refused::WrongPhase),
    )
    .await;
}
