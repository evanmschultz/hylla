//! The lease, the declaration, the phases of a model change, and the
//! model call's place among the store calls.

mod support;

use hylla_board_embed::{Declared, Phase, Prepared, Refused, Turn};
use pretty_assertions::assert_eq;
use support::{Rig, assert_calls_end_inside_the_lease, settings};

fn timeouts(rig: &Rig) -> Vec<i64> {
    rig.model.row().calls.iter().map(|(_, t)| *t).collect()
}

fn renews(rig: &Rig) -> usize {
    rig.log
        .store_calls()
        .iter()
        .filter(|call| *call == "renew")
        .count()
}

/// The index of the first log entry `name` at or after `from`.
fn after(entries: &[String], name: &str, from: usize) -> usize {
    entries
        .iter()
        .skip(from)
        .position(|entry| entry == name)
        .map(|i| i + from)
        .unwrap_or_else(|| panic!("no {name} at or after {from}: {entries:?}"))
}

/// Moves the clock by `ms` inside each revision read whose number, from 1,
/// `when` accepts, as a slow policy read does. Read 1 comes before the
/// page is read; read 2 is the policy check right before the first call.
fn slow_revision_reads(rig: &Rig, ms: i64, when: impl Fn(u32) -> bool + Send + 'static) {
    let timer = rig.timer.clone();
    let mut reads = 0;
    rig.pieces.row().on_revision = Some(Box::new(move |_| {
        reads += 1;
        if when(reads) {
            timer.advance(ms);
        }
    }));
}

#[tokio::test]
async fn prepare_runs_once_per_claim_and_not_per_batch() {
    let rig = Rig::new();
    for n in 0..25 {
        rig.piece(&format!("p{n:02}"), n);
    }
    let mut worker = rig.worker("w1");

    for _ in 0..3 {
        worker.turn().await;
    }

    assert_eq!(rig.model.row().calls.len(), 3, "model calls");
    assert_eq!(
        rig.model.row().prepares,
        vec![support::GENERATION.to_owned()],
        "prepares"
    );
}

#[tokio::test]
async fn no_key_gives_the_lease_up_and_waits_before_claiming_again() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.model.row().prepared = Prepared::NoKey;
    let mut worker = rig.worker("w1");

    assert_eq!(worker.turn().await, Turn::NoKey { wait_ms: 300_000 });
    assert_eq!(rig.store.row().owner, None, "lease released");
    rig.timer.advance(299_999);
    assert_eq!(worker.turn().await, Turn::NoKey { wait_ms: 1 });
    assert_eq!(rig.store.row().claims.len(), 1, "claims inside the wait");

    rig.timer.advance(1);
    rig.model.row().prepared = Prepared::Ready;
    let turn = worker.turn().await;

    assert_eq!(rig.store.row().claims.len(), 2, "claims after the wait");
    assert!(
        matches!(turn, Turn::Published { embedded: 1, .. }),
        "{turn:?}"
    );
    assert_eq!(rig.model.row().calls.len(), 1, "model calls");
}

#[tokio::test]
async fn board_embedding_off_keeps_no_lease_and_calls_no_model() {
    let rig = Rig::new();
    let mut worker = rig.worker("w1");
    assert_eq!(worker.turn().await, Turn::Idle { wait_ms: 10_000 });
    rig.piece("a", 1);
    rig.pieces.row().declared = Ok(Declared::Off);

    assert_eq!(worker.turn().await, Turn::Off);
    assert_eq!(worker.turn().await, Turn::Off);

    assert_eq!(rig.store.row().owner, None, "lease released");
    assert_eq!(rig.store.row().claims.len(), 1, "claims");
    assert_eq!(worker.fence(), None);
    assert_eq!(rig.model.row().calls.len(), 0, "model calls");
}

#[tokio::test]
async fn a_declared_width_that_differs_stops_with_the_reason_and_calls_no_model() {
    let rig = Rig::new();
    let mut worker = rig.worker("w1");
    assert_eq!(worker.turn().await, Turn::Idle { wait_ms: 10_000 });
    rig.piece("a", 1);
    let reason = "the model gives 1536 numbers; the store holds 768".to_owned();
    rig.pieces.row().declared = Ok(Declared::WidthDiffers {
        reason: reason.clone(),
    });

    assert_eq!(worker.turn().await, Turn::Stopped { reason });

    assert_eq!(rig.store.row().owner, None, "lease released");
    assert_eq!(rig.model.row().calls.len(), 0, "model calls");
}

#[tokio::test]
async fn a_failed_declaration_read_does_nothing_else() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.pieces.row().declared = Err("settings unreadable".to_owned());

    let turn = rig.worker("w1").turn().await;

    assert_eq!(
        turn,
        Turn::PortError {
            message: "settings unreadable".to_owned()
        }
    );
    assert_eq!(rig.log.store_calls(), Vec::<String>::new());
    assert_eq!(rig.model.row().calls.len(), 0, "model calls");
}

#[tokio::test]
async fn while_closing_the_worker_only_closes_then_fills_then_drains() {
    let rig = Rig::new();
    rig.piece("a", 1);
    {
        let mut row = rig.store.row();
        row.phase = Phase::Closing;
        row.vectors_valid = false;
        row.close_pages = 2;
    }
    let mut worker = rig.worker("w1");

    assert_eq!(worker.turn().await, Turn::Closed { more: true });
    assert_eq!(worker.turn().await, Turn::Closed { more: false });
    assert_eq!(rig.model.row().calls.len(), 0, "model calls while closing");
    assert_eq!(rig.published(), Vec::<Vec<String>>::new());

    let turn = worker.turn().await;

    assert!(
        matches!(turn, Turn::Published { embedded: 1, .. }),
        "{turn:?}"
    );
    let calls = rig.log.store_calls();
    let fill = calls.iter().position(|c| c == "fill_page").expect("fill");
    let publish = calls.iter().position(|c| c == "publish").expect("publish");
    assert!(fill < publish, "{calls:?}");
    assert_eq!(
        calls.iter().filter(|c| *c == "close_page").count(),
        2,
        "{calls:?}"
    );
}

#[tokio::test]
async fn a_new_declared_generation_begins_before_anything_is_published() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.store.row().generation = Some("gen-0".to_owned());
    let mut worker = rig.worker("w1");

    let turns = [worker.turn().await, worker.turn().await];

    assert_eq!(turns[0], Turn::Closed { more: false });
    assert!(
        matches!(turns[1], Turn::Published { embedded: 1, .. }),
        "{turns:?}"
    );
    let calls = rig.log.store_calls();
    let begin = calls
        .iter()
        .position(|c| c == "begin_generation")
        .expect("begin");
    let publish = calls.iter().position(|c| c == "publish").expect("publish");
    assert!(begin < publish, "{calls:?}");
    assert_eq!(
        rig.store.row().generation.as_deref(),
        Some(support::GENERATION)
    );
}

#[tokio::test]
async fn a_fence_lost_at_publish_stores_nothing_and_the_next_turn_claims_anew() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.store.row().refuse_publish = Some(Refused::FenceLost);
    let mut worker = rig.worker("w1");

    assert_eq!(worker.turn().await, Turn::FenceLost);
    assert_eq!(worker.fence(), None);
    assert_eq!(rig.published(), Vec::<Vec<String>>::new());
    assert_eq!(rig.store.row().queue.len(), 1, "the piece still waits");

    rig.timer.advance(61_000);
    let turn = worker.turn().await;

    assert_eq!(rig.store.row().claims.len(), 2, "claims");
    assert_eq!(worker.fence().map(|f| f.epoch), Some(2));
    assert!(
        matches!(turn, Turn::Published { embedded: 1, .. }),
        "{turn:?}"
    );
}

#[tokio::test]
async fn the_model_timeout_ends_inside_the_lease_and_a_lease_near_its_end_is_renewed_first() {
    let rig = Rig::new();
    let mut worker = rig.worker("w1");
    assert_eq!(worker.turn().await, Turn::Idle { wait_ms: 10_000 });
    rig.piece("a", 1);
    rig.piece("b", 2);
    rig.model.row().bad.insert("a".to_owned());
    rig.log.clear();
    rig.model.row().takes_ms = 21_000;
    // The lease claimed at 1000 ends at 61000; at 36000 25000 are left,
    // more than the renew point, so the turn starts without renewing. Less
    // the margin, that leaves less than the request timeout, so the lease
    // is renewed before the first call.
    rig.timer.advance(35_000);

    worker.turn().await;

    assert_calls_end_inside_the_lease(&rig);
    // The batch, then each piece alone; "b" is answered, so no probe.
    assert_eq!(timeouts(&rig), vec![30_000; 3]);
    let entries = rig.log.entries();
    let renew = entries
        .iter()
        .position(|e| e == "store.renew(")
        .expect("renew");
    let embed = after(&entries, "model.embed", 0);
    assert!(renew < embed, "{entries:?}");
}

#[tokio::test]
async fn the_model_is_never_called_while_a_store_call_is_open() {
    let rig = Rig::new();
    for n in 0..6 {
        rig.piece(&format!("p{n}"), n);
    }
    rig.model.row().bad.insert("p2".to_owned());
    rig.pieces.change(
        "p4",
        hylla_board_embed::PieceNow::Held {
            reason: "private".to_owned(),
        },
    );
    {
        let mut row = rig.store.row();
        row.provider_failure = Some("timeout".to_owned());
        row.provider_next_probe_ms = Some(0);
    }
    let mut worker = rig.worker("w1");
    worker.turn().await;
    worker.turn().await;

    let entries = rig.log.entries();
    assert!(entries.iter().any(|e| e == "model.embed"), "{entries:?}");
    let mut open = 0_i32;
    for entry in &entries {
        if entry.starts_with("store.") && entry.ends_with('(') {
            open += 1;
        } else if entry.starts_with("store.") && entry.ends_with(')') {
            open -= 1;
        } else if entry == "model.embed" {
            assert_eq!(
                open, 0,
                "a store call was open at a model call: {entries:?}"
            );
        }
    }
}

#[tokio::test]
async fn the_loop_sleeps_on_the_timer_and_gives_the_lease_up_when_told_to_stop() {
    let rig = Rig::new();
    let mut worker = rig.worker("w1");
    let mut turns = 0;

    worker
        .run(|_| {
            turns += 1;
            turns < 3
        })
        .await
        .expect("run");

    let sleeps: Vec<String> = rig
        .log
        .entries()
        .into_iter()
        .filter(|e| e.starts_with("timer.sleep"))
        .collect();
    assert_eq!(sleeps, vec!["timer.sleep 10000", "timer.sleep 10000"]);
    assert_eq!(rig.store.row().releases, 1, "releases");
    assert_eq!(worker.fence(), None);
}

#[tokio::test]
async fn a_policy_check_that_reaches_the_margin_renews_and_checks_policy_again_before_the_call() {
    let rig = Rig::new();
    rig.piece("a", 1);
    // The lease claimed at 1000 ends at 61000. The policy check before the
    // call ends at 57000, inside the 5000 margin but before the end.
    slow_revision_reads(&rig, 56_000, |read| read == 2);

    let turn = rig.worker("w1").turn().await;

    assert_calls_end_inside_the_lease(&rig);
    let entries = rig.log.entries();
    let renew = after(&entries, "store.renew(", 0);
    let revision = after(&entries, "pieces.revision", renew);
    after(&entries, "model.embed", revision);
    assert_eq!(rig.model.row().calls.len(), 1, "model calls");
    assert_eq!(renews(&rig), 1, "renews");
    assert!(
        matches!(turn, Turn::Published { embedded: 1, .. }),
        "{turn:?}"
    );
}

#[tokio::test]
async fn a_policy_check_that_runs_past_the_lease_end_sends_nothing_on_the_dead_lease() {
    let rig = Rig::new();
    rig.piece("a", 1);
    // The policy check ends at 62000; the lease ended at 61000.
    slow_revision_reads(&rig, 61_000, |read| read == 2);

    let turn = rig.worker("w1").turn().await;

    assert_eq!(rig.model.row().calls.len(), 0, "model calls");
    assert_eq!(turn, Turn::FenceLost);
    assert_eq!(renews(&rig), 1, "renews");
    assert_eq!(rig.published(), Vec::<Vec<String>>::new());
}

#[tokio::test]
async fn a_slow_policy_check_that_leaves_room_cuts_the_timeout_to_the_room_left_now() {
    let rig = Rig::new();
    rig.piece("a", 1);
    // Before the check, at 1000, the call could have had the full 30000.
    // The check ends at 41000: 61000 - 41000 - 5000 = 15000 are left.
    slow_revision_reads(&rig, 40_000, |read| read == 2);

    let turn = rig.worker("w1").turn().await;

    assert_eq!(timeouts(&rig), vec![15_000]);
    assert_calls_end_inside_the_lease(&rig);
    assert_eq!(renews(&rig), 0, "renews");
    assert!(
        matches!(turn, Turn::Published { embedded: 1, .. }),
        "{turn:?}"
    );
}

#[tokio::test]
async fn a_policy_check_that_uses_up_every_renewed_lease_sends_nothing_and_the_turn_waits() {
    let rig = Rig::new();
    rig.piece("a", 1);
    // Every policy check before the call leaves less than the margin.
    slow_revision_reads(&rig, 56_000, |read| read >= 2);

    let turn = rig.worker("w1").turn().await;

    assert_eq!(rig.model.row().calls.len(), 0, "model calls");
    assert_eq!(turn, Turn::NoRoom);
    let settings = settings();
    assert_eq!(turn.wait_ms(&settings), settings.idle_wait_ms);
    assert_eq!(renews(&rig), 1, "renews");
    let revisions = rig
        .log
        .entries()
        .iter()
        .filter(|entry| *entry == "pieces.revision")
        .count();
    assert_eq!(revisions, 3, "one read before the page, two policy checks");
}

#[tokio::test]
async fn a_piece_retried_after_a_timed_out_batch_gets_the_full_request_timeout() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    let model = rig.model.clone();
    rig.model.on_call(move || {
        let mut row = model.row();
        row.hangs = row
            .calls
            .last()
            .is_some_and(|(texts, _)| texts.iter().any(|text| text == "a"));
    });

    rig.worker("w1").turn().await;

    assert_calls_end_inside_the_lease(&rig);
    let full = settings().request_timeout_ms;
    let calls: Vec<(Vec<String>, i64)> = rig.model.row().calls.clone();
    assert!(calls.len() >= 2, "{calls:?}");
    for (texts, timeout_ms) in &calls {
        assert_eq!(*timeout_ms, full, "{texts:?} in {calls:?}");
    }
}

#[tokio::test]
async fn a_single_retry_after_a_refused_batch_gets_no_more_time_than_the_lease_has_left() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    rig.model.row().bad.insert("b".to_owned());
    // Read 3 is the policy check before the retry of "a" alone; it ends at
    // 57000, inside the margin of the lease that ends at 61000.
    slow_revision_reads(&rig, 56_000, |read| read == 3);

    rig.worker("w1").turn().await;

    assert_calls_end_inside_the_lease(&rig);
    // "a" was answered alone, so "b" is charged with no probe.
    assert_eq!(
        rig.model.texts(),
        vec![
            vec!["a".to_owned(), "b".to_owned()],
            vec!["a".to_owned()],
            vec!["b".to_owned()],
        ]
    );
    assert_eq!(renews(&rig), 1, "renews");
    assert_eq!(rig.published(), vec![vec!["a".to_owned()]]);
}
