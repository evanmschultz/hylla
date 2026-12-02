//! How the worker handles a provider that is down, one that says to come
//! back later, a refused text, and a text too long for the model.

use crate::support;

use hylla_board_embed::{PROBE_TEXT, PieceFailure, Timer, Turn};
use pretty_assertions::assert_eq;
use support::{FakeWorker, Rig, RowState, fingerprint, name_of, node, settings};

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
    assert_eq!(
        rig.model.row().calls.len(),
        18,
        "the batch and one probe per pause"
    );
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

    // Real pieces were answered alone in the turn, so "b" is charged with
    // its own piece delay and no probe is sent.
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
            snapshot_start: hylla_model::Snapshot::new(1),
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

    assert_eq!(
        rig.model.texts(),
        strings(&[&["a"], &[PROBE_TEXT]]),
        "the piece, then the probe"
    );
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
    assert_eq!(
        rig.model.texts(),
        strings(&[&["a"], &[PROBE_TEXT]]),
        "the probe hangs too"
    );
    assert_eq!(
        rig.timer.now_ms(),
        61_000,
        "the clock moved by two timeouts"
    );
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
    // A piece that fails alone is a suspect, not probed at once: "b" is
    // sent alone too, then two failures with no real answer end the loop.
    assert_eq!(
        rig.model.texts(),
        strings(&[&["a", "b"], &["a"], &["b"], &[PROBE_TEXT]])
    );
    assert_eq!(
        rig.timer.now_ms(),
        91_000,
        "the clock moved by the timeouts of the two pieces and the probe"
    );
    assert_eq!(rig.store.row().provider_failed.len(), 1, "provider_failed");
    assert_eq!(rig.store.row().failures, vec![]);
    assert_eq!(rig.published(), Vec::<Vec<String>>::new());
}

/// Makes every call whose batch holds "a" hang.
fn a_hangs(rig: &Rig) {
    let model = rig.model.clone();
    rig.model.on_call(move || {
        let mut row = model.row();
        row.hangs = row
            .calls
            .last()
            .is_some_and(|(texts, _)| texts.iter().any(|text| text == "a"));
    });
}

fn strings(batches: &[&[&str]]) -> Vec<Vec<String>> {
    batches
        .iter()
        .map(|batch| batch.iter().map(|text| (*text).to_owned()).collect())
        .collect()
}

#[tokio::test]
async fn a_batch_that_times_out_is_sent_one_piece_at_a_time_and_only_the_slow_piece_counts_a_try() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    rig.piece("c", 3);
    a_hangs(&rig);

    let turn = rig.worker("w1").turn().await;

    // "b" and "c" were answered alone, so "a" is charged with no probe.
    assert_eq!(
        rig.model.texts(),
        strings(&[&["a", "b", "c"], &["a"], &["b"], &["c"]])
    );
    assert_eq!(
        rig.store.row().failures,
        vec![PieceFailure {
            node_id: node("a"),
            snapshot_start: hylla_model::Snapshot::new(1),
            fingerprint: fingerprint(1),
            error: "the model did not answer in 30000 ms".to_owned(),
            retry_in_ms: 1_000,
            max_tries: 5,
        }]
    );
    assert_eq!(rig.published(), strings(&[&["b", "c"]]));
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
async fn a_piece_that_always_times_out_is_marked_failed_after_max_tries_and_the_rest_is_embedded() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    a_hangs(&rig);
    let mut worker = rig.worker("w1");

    // Alone in the queue, "a" is charged on the probe alone, and each such
    // charge waits the largest delay, so this takes more turns than the
    // piece delays would.
    until_failed(&rig, &mut worker, "a", 100).await;

    let a = rig.store.row().queue[0].clone();
    assert_eq!((a.state, a.tries), (RowState::Failed, 5));
    assert_eq!(rig.published(), strings(&[&["b"]]));
}

/// Runs turns, sleeping what each asks, until piece `name` is failed.
async fn until_failed(rig: &Rig, worker: &mut FakeWorker, name: &str, most: u32) -> u32 {
    run_until(rig, worker, most, |rig| {
        state_of(rig, name) == Some(RowState::Failed)
    })
    .await
}

/// Runs turns, sleeping what each asks, until `done`. A turn that found
/// its lease ended is run again at once and not counted. Returns the turns
/// counted.
async fn run_until(
    rig: &Rig,
    worker: &mut FakeWorker,
    most: u32,
    done: impl Fn(&Rig) -> bool,
) -> u32 {
    let mut turns = 0;
    while !done(rig) {
        assert!(turns < most, "not done in {most} turns");
        let turn = worker.turn().await;
        if turn == Turn::FenceLost {
            continue;
        }
        turns += 1;
        rig.timer.advance(turn.wait_ms(&settings()));
    }
    turns
}

fn state_of(rig: &Rig, name: &str) -> Option<RowState> {
    rig.store
        .row()
        .queue
        .iter()
        .find(|row| row.node_id == node(name))
        .map(|row| row.state)
}

#[tokio::test]
async fn every_text_refused_with_the_probe_refused_too_pauses_and_counts_no_tries() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    rig.piece("c", 3);
    for text in ["a", "b", "c", PROBE_TEXT] {
        rig.model.row().bad.insert(text.to_owned());
    }

    let turn = rig.worker("w1").turn().await;

    assert_eq!(
        turn,
        Turn::Paused {
            reason: "the provider refused this text".to_owned(),
            wait_ms: 1_000
        }
    );
    // Two pieces fail alone with no real answer, so "c" is not sent alone,
    // and the probe follows.
    assert_eq!(
        rig.model.texts(),
        strings(&[&["a", "b", "c"], &["a"], &["b"], &[PROBE_TEXT]])
    );
    assert_eq!(rig.store.row().failures, vec![]);
    assert_eq!(
        rig.tries(),
        vec![
            ("a".to_owned(), 0),
            ("b".to_owned(), 0),
            ("c".to_owned(), 0)
        ]
    );
}

#[tokio::test]
async fn a_text_that_makes_the_provider_fail_is_charged_and_the_rest_is_embedded() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    rig.piece("c", 3);
    rig.model.row().wide.insert("b".to_owned());
    let mut worker = rig.worker("w1");

    let first = worker.turn().await;

    // The probe after the provider-wide batch is answered; "a" and "c" are
    // answered alone, so "b" is charged with no second probe.
    assert_eq!(
        rig.model.texts(),
        strings(&[&["a", "b", "c"], &[PROBE_TEXT], &["a"], &["b"], &["c"]])
    );
    assert!(
        matches!(
            first,
            Turn::Published {
                embedded: 2,
                failed: 1,
                ..
            }
        ),
        "{first:?}"
    );
    rig.timer.advance(first.wait_ms(&settings()));
    // Alone in the queue, each later charge of "b" waits the largest delay.
    until_failed(&rig, &mut worker, "b", 100).await;

    let b = rig.store.row().queue[0].clone();
    assert_eq!(
        (b.node_id, b.state, b.tries),
        (node("b"), RowState::Failed, 5)
    );
    assert_eq!(rig.published(), strings(&[&["a", "c"]]));
    assert_eq!(rig.store.row().provider_failed, vec![], "never paused");
}

#[tokio::test]
async fn a_provider_that_is_down_pauses_and_counts_no_try() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    rig.model.row().down = Some("service down".to_owned());

    let turn = rig.worker("w1").turn().await;

    assert_eq!(
        turn,
        Turn::Paused {
            reason: "service down".to_owned(),
            wait_ms: 1_000
        }
    );
    assert_eq!(rig.store.row().provider_failed.len(), 1, "provider_failed");
    assert_eq!(rig.store.row().failures, vec![]);
    assert_eq!(rig.tries(), vec![("a".to_owned(), 0), ("b".to_owned(), 0)]);
    assert_eq!(rig.published(), Vec::<Vec<String>>::new());
}

/// The pause a provider that says to come back later ends in.
fn told_later() -> Turn {
    Turn::Paused {
        reason: "the provider asked to come back later (status 429)".to_owned(),
        wait_ms: 1_000,
    }
}

#[tokio::test]
async fn a_batch_told_to_come_back_later_pauses_with_no_probe_and_no_try() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    rig.model.row().later.insert("a".to_owned());

    let turn = rig.worker("w1").turn().await;

    assert_eq!(turn, told_later());
    assert_eq!(rig.model.texts(), strings(&[&["a", "b"]]), "no probe");
    assert_eq!(rig.store.row().provider_failed.len(), 1, "provider_failed");
    assert_eq!(rig.store.row().failures, vec![]);
    assert_eq!(rig.tries(), vec![("a".to_owned(), 0), ("b".to_owned(), 0)]);
    assert_eq!(rig.published(), Vec::<Vec<String>>::new());
}

#[tokio::test]
async fn a_piece_told_to_come_back_later_after_a_wide_failure_pauses_with_no_try() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    rig.model.row().wide.insert("a".to_owned());
    let model = rig.model.clone();
    rig.model.on_call(move || {
        let mut row = model.row();
        if row.calls.len() == 3 {
            row.later.insert("a".to_owned());
        }
    });

    let turn = rig.worker("w1").turn().await;

    assert_eq!(turn, told_later());
    assert_eq!(
        rig.model.texts(),
        strings(&[&["a", "b"], &[PROBE_TEXT], &["a"]]),
        "the probe was answered, and no second probe follows the later"
    );
    assert_eq!(rig.store.row().provider_failed.len(), 1, "provider_failed");
    assert_eq!(rig.store.row().failures, vec![]);
    assert_eq!(rig.tries(), vec![("a".to_owned(), 0), ("b".to_owned(), 0)]);
}

/// After real answers, a piece that fails alone is charged, so the pause
/// that keeps answers already paid for comes from a provider that says to
/// come back later.
#[tokio::test]
async fn answers_paid_for_before_the_provider_says_later_are_stored() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    rig.piece("c", 3);
    rig.model.row().bad.insert("c".to_owned());
    let model = rig.model.clone();
    rig.model.on_call(move || {
        let mut row = model.row();
        if row.calls.len() == 4 {
            row.later.insert("c".to_owned());
        }
    });
    let mut worker = rig.worker("w1");

    let turn = worker.turn().await;

    assert_eq!(turn, told_later());
    assert_eq!(
        rig.model.texts(),
        strings(&[&["a", "b", "c"], &["a"], &["b"], &["c"]])
    );
    assert_eq!(rig.published(), strings(&[&["a", "b"]]));
    assert_eq!(rig.store.row().failures, vec![]);
    assert_eq!(rig.tries(), vec![("c".to_owned(), 0)]);

    {
        let mut row = rig.model.row();
        row.later.clear();
        row.bad.clear();
    }
    rig.timer.advance(turn.wait_ms(&settings()));
    let next = worker.turn().await;

    assert!(
        matches!(next, Turn::Published { embedded: 1, .. }),
        "{next:?}"
    );
    assert_eq!(rig.model.texts().last(), Some(&strings(&[&["c"]])[0]));
    assert_eq!(rig.published(), strings(&[&["a", "b"], &["c"]]));
}

#[tokio::test]
async fn a_failure_that_passes_by_itself_costs_one_try_and_the_piece_is_embedded() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.model.row().bad.insert("a".to_owned());
    let model = rig.model.clone();
    rig.model.on_call(move || {
        let mut row = model.row();
        if row.calls.len() >= 2 {
            row.bad.clear();
        }
    });
    let mut worker = rig.worker("w1");

    worker.turn().await;

    assert_eq!(rig.model.texts(), strings(&[&["a"], &[PROBE_TEXT]]));
    assert_eq!(rig.tries(), vec![("a".to_owned(), 1)]);
    let retry_in_ms = rig.store.row().failures[0].retry_in_ms;
    assert_eq!(
        retry_in_ms,
        settings().max_delay_ms,
        "a charge on the probe alone waits the largest delay"
    );

    rig.timer.advance(retry_in_ms - 1);
    assert_eq!(worker.turn().await, Turn::Idle { wait_ms: 10_000 });
    assert_eq!(rig.model.row().calls.len(), 2, "not sent before its wait");

    rig.timer.advance(1);
    let turn = worker.turn().await;

    assert!(
        matches!(turn, Turn::Published { embedded: 1, .. }),
        "{turn:?}"
    );
    assert_eq!(rig.published(), strings(&[&["a"]]));
    assert!(rig.store.row().queue.is_empty(), "nothing is left waiting");
    assert_eq!(rig.store.row().failures.len(), 1, "one try counted");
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

/// The pause reason when the probe is answered and board text is not.
const PROBE_ONLY: &str = "the provider answers the probe but not board text";

/// Makes every call that holds board text hang; the probe is answered.
fn only_the_probe_answers(rig: &Rig) {
    let model = rig.model.clone();
    rig.model.on_call(move || {
        let mut row = model.row();
        row.hangs = row
            .calls
            .last()
            .is_some_and(|(texts, _)| texts.iter().any(|text| text != PROBE_TEXT));
    });
}

/// Queues each name as a piece, in order.
fn pieces(rig: &Rig, names: &[&str]) {
    for (n, name) in (1..).zip(names) {
        rig.piece(name, n);
    }
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

/// How many tries are charged to `name`, and the store's times of them.
fn charges(rig: &Rig, name: &str) -> Vec<i64> {
    let row = rig.store.row();
    row.failures
        .iter()
        .zip(&row.failed_at)
        .filter(|(failure, _)| failure.node_id == node(name))
        .map(|(_, at)| *at)
        .collect()
}

fn delays(rig: &Rig) -> Vec<i64> {
    let row = rig.store.row();
    row.provider_failed
        .iter()
        .map(|(_, delay)| *delay)
        .collect()
}

/// Whether the probe text was ever sent.
fn probed(rig: &Rig) -> bool {
    let probe = names(&[PROBE_TEXT]);
    rig.model.texts().contains(&probe)
}

#[tokio::test]
async fn a_slow_provider_that_answers_only_the_probe_charges_one_piece_and_pauses() {
    let rig = Rig::new();
    pieces(&rig, &["a", "b", "c", "d"]);
    only_the_probe_answers(&rig);

    let turn = rig.worker("w1").turn().await;

    assert_eq!(
        turn,
        Turn::Paused {
            reason: PROBE_ONLY.to_owned(),
            wait_ms: settings().first_delay_ms
        }
    );
    assert_eq!(
        rig.model.texts(),
        strings(&[&["a", "b", "c", "d"], &["a"], &["b"], &[PROBE_TEXT]]),
        "two pieces alone, then the early stop and the probe"
    );
    assert_eq!(
        rig.tries(),
        vec![
            ("a".to_owned(), 1),
            ("b".to_owned(), 0),
            ("c".to_owned(), 0),
            ("d".to_owned(), 0)
        ]
    );
    let failure = rig.store.row().failures[0].clone();
    assert_eq!(failure.retry_in_ms, settings().max_delay_ms);
    assert_eq!(failure.error, "the model did not answer in 30000 ms");
    assert_eq!(rig.published(), Vec::<Vec<String>>::new());
}

#[tokio::test]
async fn five_such_turns_fail_no_piece() {
    let rig = Rig::new();
    pieces(&rig, &["a", "b", "c", "d", "e", "f"]);
    only_the_probe_answers(&rig);
    let mut worker = rig.worker("w1");
    let max_tries = settings().max_tries;
    assert_eq!(max_tries, 5);

    for _ in 0..5 {
        let wait = next_pause(&mut worker).await;
        rig.timer.advance(wait);
    }

    let failed: Vec<String> = rig
        .tries()
        .into_iter()
        .filter(|(name, _)| state_of(&rig, name) != Some(RowState::Waiting))
        .map(|(name, _)| name)
        .collect();
    assert_eq!(failed, Vec::<String>::new(), "no piece failed");
    assert!(
        rig.tries().iter().all(|(_, tries)| *tries < max_tries),
        "{:?}",
        rig.tries()
    );
    assert_eq!(rig.store.row().failures.len(), 5, "one charge a turn");
    let first = settings().first_delay_ms;
    assert_eq!(
        delays(&rig),
        vec![first, first * 2, first * 4, first * 8, first * 16],
        "each pause in a row waits longer"
    );
    assert!(
        rig.store
            .row()
            .provider_failed
            .iter()
            .all(|(reason, _)| reason == PROBE_ONLY)
    );
}

#[tokio::test]
async fn a_bad_text_among_good_ones_is_charged_without_a_probe() {
    let rig = Rig::new();
    pieces(&rig, &["a", "b", "c"]);
    rig.model.row().bad.insert("b".to_owned());

    let turn = rig.worker("w1").turn().await;

    assert_eq!(
        rig.model.texts(),
        strings(&[&["a", "b", "c"], &["a"], &["b"], &["c"]])
    );
    assert!(!probed(&rig), "no probe");
    assert_eq!(
        rig.tries(),
        vec![("b".to_owned(), 1)],
        "a and c left the queue"
    );
    assert_eq!(rig.published(), strings(&[&["a", "c"]]));
    assert_eq!(
        rig.store.row().failures[0].retry_in_ms,
        settings().first_delay_ms,
        "the piece delay"
    );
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
async fn one_bad_text_alone_in_the_queue_is_charged_after_the_probe_and_does_not_pause() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.model.row().bad.insert("a".to_owned());

    let turn = rig.worker("w1").turn().await;

    assert_eq!(rig.model.texts(), strings(&[&["a"], &[PROBE_TEXT]]));
    assert_eq!(rig.tries(), vec![("a".to_owned(), 1)]);
    assert_eq!(
        rig.store.row().failures[0].retry_in_ms,
        settings().max_delay_ms
    );
    assert!(
        matches!(
            turn,
            Turn::Published {
                embedded: 0,
                failed: 1,
                ..
            }
        ),
        "{turn:?}"
    );
    assert_eq!(rig.store.row().provider_failed, vec![], "no pause");
}

#[tokio::test]
async fn two_bad_texts_first_in_a_batch_do_not_stall_the_queue() {
    let rig = Rig::new();
    pieces(&rig, &["a", "b", "c", "d"]);
    for text in ["a", "b"] {
        rig.model.row().bad.insert(text.to_owned());
    }
    let mut worker = rig.worker("w1");

    let first = worker.turn().await;

    assert_eq!(
        first,
        Turn::Paused {
            reason: PROBE_ONLY.to_owned(),
            wait_ms: settings().first_delay_ms
        }
    );
    assert_eq!(
        rig.model.texts(),
        strings(&[&["a", "b", "c", "d"], &["a"], &["b"], &[PROBE_TEXT]])
    );
    assert_eq!(
        rig.tries()[..2].to_vec(),
        vec![("a".to_owned(), 1), ("b".to_owned(), 0)]
    );

    rig.timer.advance(first.wait_ms(&settings()));
    run_until(&rig, &mut worker, 200, |rig| {
        state_of(rig, "a") == Some(RowState::Failed) && state_of(rig, "b") == Some(RowState::Failed)
    })
    .await;

    let max_tries = settings().max_tries;
    assert_eq!(
        rig.tries(),
        vec![("a".to_owned(), max_tries), ("b".to_owned(), max_tries)]
    );
    let published: Vec<String> = rig.published().concat();
    assert_eq!(published, names(&["c", "d"]));
}

#[tokio::test]
async fn a_piece_charged_on_the_probe_alone_fails_only_after_max_tries_and_the_largest_delays() {
    let rig = Rig::new();
    rig.piece("x", 1);
    rig.model.row().bad.insert("x".to_owned());
    let mut worker = rig.worker("w1");
    let max_tries = settings().max_tries;
    let largest = settings().max_delay_ms;

    let mut after_each_charge = Vec::new();
    for _ in 0..200 {
        if state_of(&rig, "x") == Some(RowState::Failed) {
            break;
        }
        let before = charges(&rig, "x").len();
        let turn = worker.turn().await;
        assert!(!matches!(turn, Turn::Paused { .. }), "{turn:?}");
        if charges(&rig, "x").len() > before {
            after_each_charge.push(state_of(&rig, "x").expect("queued"));
        }
        if turn != Turn::FenceLost {
            rig.timer.advance(turn.wait_ms(&settings()));
        }
    }

    let mut states = vec![RowState::Waiting; max_tries as usize - 1];
    states.push(RowState::Failed);
    assert_eq!(after_each_charge, states, "waiting until the last charge");
    let at = charges(&rig, "x");
    assert_eq!(at.len(), max_tries as usize);
    for pair in at.windows(2) {
        assert!(pair[1] - pair[0] >= largest, "{at:?}");
    }
    assert!(at[at.len() - 1] - at[0] >= i64::from(max_tries - 1) * largest);
    let row = rig.store.row();
    assert!(
        row.failures
            .iter()
            .all(|failure| failure.error == "the provider refused this text"),
        "the stored reason is the class text"
    );
}

#[tokio::test]
async fn six_pieces_charged_on_the_probe_alone_each_need_max_tries_of_their_own() {
    let rig = Rig::new();
    let all = ["p1", "p2", "p3", "p4", "p5", "p6"];
    pieces(&rig, &all);
    for name in all {
        rig.model.row().bad.insert(name.to_owned());
    }
    // A backoff that starts at its cap: every pause and every charge on the
    // probe alone waits the same largest delay, so the count is plain.
    let largest = settings().max_delay_ms;
    let mut flat = settings();
    flat.first_delay_ms = largest;
    let max_tries = flat.max_tries;
    let mut worker = rig.worker_with("w1", flat);
    let start = rig.timer.now_ms();

    let turns = run_until(&rig, &mut worker, 200, |rig| {
        state_of(rig, "p1") == Some(RowState::Failed)
    })
    .await;

    // Each turn charges p1, the first piece due, then pauses for the
    // largest delay, the same wait as p1's next try: so p1 fails at turn
    // `max_tries`, `max_tries - 1` largest delays after the start, and no
    // other piece has a try yet.
    assert_eq!(turns, max_tries);
    assert_eq!(
        rig.timer.now_ms() - start,
        i64::from(max_tries) * largest,
        "the last turn's pause is slept too"
    );
    let at = charges(&rig, "p1");
    assert_eq!(at.len(), max_tries as usize);
    assert_eq!(at[at.len() - 1] - at[0], i64::from(max_tries - 1) * largest);
    assert_eq!(
        rig.store.row().failures.len(),
        max_tries as usize,
        "one charge a turn"
    );
    assert_eq!(
        rig.model.row().calls.len(),
        4 * max_tries as usize,
        "each turn: the batch, two pieces alone, the probe"
    );

    run_until(&rig, &mut worker, 1_000, |rig| {
        all.iter()
            .all(|name| state_of(rig, name) == Some(RowState::Failed))
    })
    .await;

    for name in all {
        let at = charges(&rig, name);
        assert_eq!(at.len(), max_tries as usize, "{name}");
        assert!(
            at[at.len() - 1] - at[0] >= i64::from(max_tries - 1) * largest,
            "{name}: {at:?}"
        );
    }
    assert_eq!(rig.published(), Vec::<Vec<String>>::new());
}

#[tokio::test]
async fn a_piece_that_fails_beside_a_real_answer_each_turn_fails_at_exactly_max_tries() {
    let rig = Rig::new();
    rig.piece("x", 1);
    rig.model.row().bad.insert("x".to_owned());
    let mut worker = rig.worker("w1");
    let max_tries = settings().max_tries;

    for tries in 0..max_tries {
        assert_eq!(state_of(&rig, "x"), Some(RowState::Waiting));
        assert_eq!(rig.tries()[0], ("x".to_owned(), tries));
        let good = format!("g{tries}");
        rig.piece(&good, u64::from(tries) + 2);

        let turn = worker.turn().await;

        assert!(
            matches!(
                turn,
                Turn::Published {
                    embedded: 1,
                    failed: 1,
                    ..
                }
            ),
            "{turn:?}"
        );
        let retry_in_ms = rig
            .store
            .row()
            .failures
            .last()
            .expect("a charge")
            .retry_in_ms;
        rig.timer.advance(retry_in_ms);
    }

    assert_eq!(state_of(&rig, "x"), Some(RowState::Failed));
    assert_eq!(rig.tries(), vec![("x".to_owned(), max_tries)]);
    let first = settings().first_delay_ms;
    let waits: Vec<i64> = rig
        .store
        .row()
        .failures
        .iter()
        .map(|failure| failure.retry_in_ms)
        .collect();
    assert_eq!(
        waits,
        vec![first, first * 2, first * 4, first * 8, first * 16],
        "the piece delays"
    );
    assert!(!probed(&rig), "no probe");
    assert_eq!(
        rig.published().concat(),
        names(&["g0", "g1", "g2", "g3", "g4"])
    );
}

/// Makes each named piece use the whole request timeout.
fn slow(rig: &Rig, names: &[&str]) {
    let mut row = rig.model.row();
    for name in names {
        row.slow.insert((*name).to_owned());
    }
}

/// How many slow pieces go alone after one answered at once, before the
/// time cap of three request timeouts. The phase starts as the fast piece
/// is sent; the slow ones start 0, 1, 2 and 3 timeouts into it, none past
/// the cap, and the next would start 4 timeouts in, past it.
const SLOW_BEFORE_THE_CAP: usize = 4;

/// Eight pieces; "a" is answered at once alone, the rest each use the
/// whole timeout.
fn one_fast_then_slow(rig: &Rig) {
    pieces(rig, &["a", "b", "c", "d", "e", "f", "g", "h"]);
    slow(rig, &["b", "c", "d", "e", "f", "g", "h"]);
}

/// What the first turn of [`one_fast_then_slow`] must have done.
fn assert_capped_first_turn(rig: &Rig, turn: &Turn) {
    let mut sent = vec![names(&["a", "b", "c", "d", "e", "f", "g", "h"])];
    let alone = ["a", "b", "c", "d", "e"];
    assert_eq!(alone.len(), 1 + SLOW_BEFORE_THE_CAP);
    sent.extend(alone.iter().map(|name| names(&[*name])));
    assert_eq!(rig.model.texts(), sent, "no probe, and f, g, h not sent");
    assert_eq!(rig.published(), strings(&[&["a"]]));
    assert_eq!(rig.store.row().provider_failed, vec![], "not paused");
    let first = settings().first_delay_ms;
    let waits: Vec<(String, i64)> = rig
        .store
        .row()
        .failures
        .iter()
        .map(|failure| (name_of(&failure.node_id), failure.retry_in_ms))
        .collect();
    assert_eq!(
        waits,
        ["b", "c", "d", "e"].map(|name| (name.to_owned(), first)),
        "the piece delay"
    );
    assert_eq!(
        rig.tries(),
        vec![
            ("b".to_owned(), 1),
            ("c".to_owned(), 1),
            ("d".to_owned(), 1),
            ("e".to_owned(), 1),
            ("f".to_owned(), 0),
            ("g".to_owned(), 0),
            ("h".to_owned(), 0)
        ]
    );
    assert!(
        matches!(
            turn,
            Turn::Published {
                embedded: 1,
                failed: 4,
                ..
            }
        ),
        "{turn:?}"
    );
}

#[tokio::test]
async fn a_turn_stops_sending_pieces_alone_after_three_timeouts_of_time() {
    let rig = Rig::new();
    one_fast_then_slow(&rig);
    let mut worker = rig.worker("w1");

    let turn = worker.turn().await;

    assert_capped_first_turn(&rig, &turn);
    assert_eq!(turn.wait_ms(&settings()), 0, "the next turn comes at once");
    let before = rig.model.row().calls.len();
    worker.turn().await;
    assert_eq!(
        rig.model.texts()[before],
        names(&["f", "g", "h"]),
        "the next turn goes on with the rest"
    );
}

#[tokio::test]
async fn a_wall_clock_step_back_does_not_extend_the_budget() {
    let rig = Rig::new();
    one_fast_then_slow(&rig);
    let model = rig.model.clone();
    let timer = rig.timer.clone();
    rig.model.on_call(move || {
        if model.row().calls.len() == 3 {
            timer.step_back(60_000);
        }
    });
    let start = rig.timer.now_ms();

    let turn = rig.worker("w1").turn().await;

    assert_capped_first_turn(&rig, &turn);
    let phase = 4 * settings().request_timeout_ms;
    assert_eq!(
        rig.timer.now_ms() - start,
        settings().request_timeout_ms + phase - 60_000,
        "the wall time was stepped back during the phase"
    );
}

#[tokio::test]
async fn the_time_cap_with_no_real_answer_keeps_the_early_stop_after_two() {
    let rig = Rig::new();
    let all = ["a", "b", "c", "d", "e", "f", "g", "h"];
    pieces(&rig, &all);
    slow(&rig, &all);

    let turn = rig.worker("w1").turn().await;

    assert_eq!(
        rig.model.texts(),
        strings(&[&all, &["a"], &["b"], &[PROBE_TEXT]]),
        "two pieces alone, inside the cap, then the early stop and the probe"
    );
    assert_eq!(
        turn,
        Turn::Paused {
            reason: PROBE_ONLY.to_owned(),
            wait_ms: settings().first_delay_ms
        }
    );
    let tries: Vec<u32> = rig.tries().into_iter().map(|(_, tries)| tries).collect();
    assert_eq!(tries, vec![1, 0, 0, 0, 0, 0, 0, 0]);
}

#[tokio::test]
async fn slow_real_answers_use_up_the_budget_too() {
    let rig = Rig::new();
    let all = ["a", "b", "c", "d", "e", "f", "g", "h"];
    pieces(&rig, &all);
    let takes = settings().request_timeout_ms - 1;
    for name in all {
        rig.model
            .row()
            .answers_after_ms
            .insert(name.to_owned(), takes);
    }
    let model = rig.model.clone();
    rig.model.on_call(move || {
        let mut row = model.row();
        row.hangs = row.calls.last().is_some_and(|(texts, _)| texts.len() > 1);
    });

    let turn = rig.worker("w1").turn().await;

    // The cap is three request timeouts. Piece k alone starts k answers
    // into the phase, so pieces start while k * takes is within the cap:
    // 90_000 / 29_999 + 1 = 4 of them.
    let budget = 3 * settings().request_timeout_ms;
    let alone = usize::try_from(budget / takes + 1).expect("a small count");
    assert_eq!(alone, 4);
    let mut sent = vec![names(&all)];
    sent.extend(all[..alone].iter().map(|name| names(&[*name])));
    assert_eq!(rig.model.texts(), sent, "no probe, and e to h not sent");
    assert_eq!(rig.published(), vec![names(&all[..alone])]);
    assert_eq!(rig.store.row().failures, vec![], "nothing charged");
    assert_eq!(rig.store.row().provider_failed, vec![], "not paused");
    let untried: Vec<(String, u32)> = all[alone..]
        .iter()
        .map(|name| ((*name).to_owned(), 0))
        .collect();
    assert_eq!(rig.tries(), untried, "e to h waiting, untried");
    assert!(
        matches!(
            turn,
            Turn::Published {
                embedded: 4,
                failed: 0,
                ..
            }
        ),
        "{turn:?}"
    );
}

/// Runs turns, sleeping what each asks, until `name` is published. After
/// each turn, checks that every piece it charged was sent alone in it. A
/// turn that found its lease ended is run again and not counted. Returns
/// the turns counted.
async fn turns_until_published(rig: &Rig, worker: &mut FakeWorker, name: &str, most: u32) -> u32 {
    let mut turns = 0;
    while !rig.published().concat().contains(&name.to_owned()) {
        assert!(turns < most, "{name} not published in {most} turns");
        let calls = rig.model.row().calls.len();
        let charged = rig.store.row().failures.len();
        let turn = worker.turn().await;
        let sent = rig.model.texts().split_off(calls);
        for failure in &rig.store.row().failures[charged..] {
            let piece = vec![name_of(&failure.node_id)];
            assert!(sent.contains(&piece), "{piece:?} charged, not sent alone");
        }
        if turn == Turn::FenceLost {
            continue;
        }
        turns += 1;
        rig.timer.advance(turn.wait_ms(&settings()));
    }
    turns
}

#[tokio::test]
async fn repeated_capped_turns_reach_a_good_piece_behind_slow_ones() {
    let rig = Rig::new();
    pieces(&rig, &["g0", "s1", "s2", "s3", "s4", "s5", "z"]);
    slow(&rig, &["s1", "s2", "s3", "s4", "s5"]);
    let mut worker = rig.worker("w1");

    let turns = turns_until_published(&rig, &mut worker, "z", 10).await;

    // Turn one: "g0" is answered, so the early stop is off, and the cap
    // lets s1 to s4 go alone; s5 and "z" wait untried. Turn two: s1 to s4
    // wait their piece delay, so the batch is s5 and "z"; s5 times out
    // alone and "z" is answered.
    assert_eq!(turns, 2);
    assert_eq!(rig.published(), strings(&[&["g0"], &["z"]]));
}

#[tokio::test]
async fn repeated_turns_on_the_probe_path_reach_a_good_piece_behind_slow_ones() {
    let rig = Rig::new();
    let slow_ones = ["s1", "s2", "s3", "s4", "s5"];
    pieces(&rig, &["s1", "s2", "s3", "s4", "s5", "z"]);
    slow(&rig, &slow_ones);
    let mut worker = rig.worker("w1");
    // Until "z" is published, every page holds "z" and a slow piece before
    // it, and every such turn charges a slow piece one try. A slow piece
    // takes at most `max_tries` tries, so "z" is published within this.
    let most = slow_ones.len() as u32 * settings().max_tries + 1;

    turns_until_published(&rig, &mut worker, "z", most).await;

    assert_eq!(rig.published().concat(), names(&["z"]));
}

#[tokio::test]
async fn a_too_long_answer_is_not_evidence_that_the_provider_served_text() {
    let rig = Rig::new();
    pieces(&rig, &["long", "x"]);
    rig.model.row().too_long.insert("long".to_owned());
    rig.model.row().bad.insert("x".to_owned());

    let turn = rig.worker("w1").turn().await;

    assert_eq!(
        rig.model.texts(),
        strings(&[&["long", "x"], &["long"], &["x"], &[PROBE_TEXT]]),
        "a text too long is no real answer, so the probe is sent"
    );
    assert_eq!(
        rig.store.row().failures[0].retry_in_ms,
        settings().max_delay_ms,
        "charged on the probe alone: the largest delay, not the piece delay"
    );
    assert_eq!(
        rig.tries(),
        vec![("long".to_owned(), 0), ("x".to_owned(), 1)]
    );
    assert_eq!(state_of(&rig, "long"), Some(RowState::TooLong));
    assert!(
        matches!(
            turn,
            Turn::Published {
                too_long: 1,
                failed: 1,
                ..
            }
        ),
        "{turn:?}"
    );
}
