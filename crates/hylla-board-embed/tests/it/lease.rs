//! The lease, the declaration, the phases of a model change, and the
//! model call's place among the store calls.

use crate::support;

use hylla_board_embed::{Declared, PROBE_TEXT, Phase, Prepared, Refused, Settings, Turn};
use pretty_assertions::assert_eq;
use support::{Rig, assert_calls_end_inside_the_lease, settings};

/// Answers only the second slot before the worker's deterministic timer fires.
struct InterruptedBatch(Option<support::FakeStore>);

#[async_trait::async_trait]
impl hylla_board_embed::Model for InterruptedBatch {
    async fn prepare(&self, _: &str) -> Result<Prepared, hylla_board_embed::PortError> {
        Ok(Prepared::Ready)
    }

    async fn embed(
        &self,
        _: &str,
        _: Vec<String>,
        _: i64,
        _: &dyn hylla_board_embed::Admission,
    ) -> Result<Vec<hylla_board_embed::TextResult>, hylla_board_embed::ModelFailure> {
        panic!("the worker must retain the output slots")
    }

    async fn embed_into(
        &self,
        _: &str,
        texts: Vec<String>,
        _: i64,
        permission: &dyn hylla_board_embed::Admission,
        slots: &mut [Option<hylla_board_embed::TextResult>],
    ) -> Result<(), hylla_board_embed::ModelFailure> {
        assert!(permission.admit().await && permission.dispatch());
        assert_eq!(texts, ["a", "b"]);
        slots[1] = Some(hylla_board_embed::TextResult::Vector(vec![1.0]));
        if let Some(store) = &self.0 {
            let mut row = store.row();
            row.owner = Some("w2".into());
            row.epoch += 1;
        }
        std::future::pending().await
    }
}

async fn interrupted_turn(rig: &Rig, takeover: bool) -> Turn {
    rig.piece("a", 1);
    rig.piece("b", 2);
    hylla_board_embed::Worker::new(
        rig.store.clone(),
        rig.pieces.clone(),
        InterruptedBatch(takeover.then(|| rig.store.clone())),
        rig.timer.clone(),
        settings(),
        "w1",
    )
    .turn()
    .await
}

#[tokio::test]
async fn failed_admission_reads_and_policy_denial_send_nothing_for_distinct_reasons() {
    use hylla_board_embed::PortError;

    for (store, policy, expected) in [
        (
            Some(PortError::new("lease unreadable")),
            None,
            Turn::PortError {
                message: "lease unreadable".into(),
            },
        ),
        (
            None,
            Some(Err(PortError::new("policy unreadable"))),
            Turn::PortError {
                message: "policy unreadable".into(),
            },
        ),
        (None, Some(Ok(false)), Turn::PolicyMoving),
    ] {
        let rig = Rig::new();
        rig.piece("a", 1);
        rig.store.row().admission_error = store;
        rig.pieces.row().admission = policy;
        assert_eq!(rig.worker("w1").turn().await, expected);
        assert!(rig.model.texts().is_empty());
        assert!(rig.published().is_empty());
        assert_eq!(rig.tries(), vec![("a".to_owned(), 0)]);
    }
}

#[tokio::test]
async fn worker_timeout_publishes_only_the_completed_slot() {
    let rig = Rig::new();
    assert!(matches!(
        interrupted_turn(&rig, false).await,
        Turn::PortError { .. }
    ));
    assert_eq!(rig.published(), vec![vec!["b".to_owned()]]);
    assert_eq!(rig.tries(), vec![("a".to_owned(), 0)]);
}

#[tokio::test]
async fn lease_takeover_before_timeout_rejects_the_completed_slot() {
    let rig = Rig::new();
    assert_eq!(interrupted_turn(&rig, true).await, Turn::FenceLost);
    assert!(rig.published().is_empty());
    assert_eq!(rig.tries(), vec![("a".to_owned(), 0), ("b".to_owned(), 0)]);
}

/// Scripts transport attempts at the external model boundary. The initial
/// batch needs three attempts, the probe one, and the first singleton one.
struct SplitThenRecover;

#[async_trait::async_trait]
impl hylla_board_embed::Model for SplitThenRecover {
    async fn prepare(&self, _: &str) -> Result<Prepared, hylla_board_embed::PortError> {
        Ok(Prepared::Ready)
    }

    async fn embed(
        &self,
        _: &str,
        texts: Vec<String>,
        _: i64,
        permission: &dyn hylla_board_embed::Admission,
    ) -> Result<Vec<hylla_board_embed::TextResult>, hylla_board_embed::ModelFailure> {
        use hylla_board_embed::{ModelFailure, TextResult};
        // A locally cancelled attempt passes policy but never dispatches.
        if !permission.admit().await {
            return Err(ModelFailure::NotSent);
        }
        for _ in 0..if texts.len() == 2 { 3 } else { 1 } {
            if !permission.admit().await || !permission.dispatch() {
                return Err(ModelFailure::NotSent);
            }
        }
        if texts.len() == 2 {
            return Err(ModelFailure::ProviderWide {
                reason: "unavailable".into(),
            });
        }
        Ok(vec![TextResult::Vector(vec![1.0])])
    }
}

#[tokio::test]
async fn split_probe_and_singletons_share_one_allowance_until_next_turn() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    let mut worker = hylla_board_embed::Worker::new(
        rig.store.clone(),
        rig.pieces.clone(),
        SplitThenRecover,
        rig.timer.clone(),
        settings(),
        "w1",
    );
    assert_eq!(worker.turn().await, Turn::RequestLimit);
    assert_eq!(rig.published(), vec![vec!["a".to_owned()]]);
    assert_eq!(rig.tries(), vec![("b".to_owned(), 0)]);
    assert!(matches!(
        worker.turn().await,
        Turn::Published {
            embedded: 1,
            failed: 0,
            ..
        }
    ));
    assert!(rig.tries().is_empty());
}

struct SplitWithCompletedSlot;

#[async_trait::async_trait]
impl hylla_board_embed::Model for SplitWithCompletedSlot {
    async fn prepare(&self, _: &str) -> Result<Prepared, hylla_board_embed::PortError> {
        Ok(Prepared::Ready)
    }

    async fn embed(
        &self,
        _: &str,
        _: Vec<String>,
        _: i64,
        _: &dyn hylla_board_embed::Admission,
    ) -> Result<Vec<hylla_board_embed::TextResult>, hylla_board_embed::ModelFailure> {
        unreachable!("worker uses caller-owned slots")
    }

    async fn embed_into(
        &self,
        _: &str,
        _: Vec<String>,
        _: i64,
        permission: &dyn hylla_board_embed::Admission,
        slots: &mut [Option<hylla_board_embed::TextResult>],
    ) -> Result<(), hylla_board_embed::ModelFailure> {
        for _ in 0..5 {
            assert!(permission.admit().await && permission.dispatch());
        }
        slots[1] = Some(hylla_board_embed::TextResult::Vector(vec![1.0]));
        assert!(!permission.admit().await);
        Err(hylla_board_embed::ModelFailure::NotSent)
    }
}

#[tokio::test]
async fn exhausted_sub_batch_publishes_only_completed_slots() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    let turn = hylla_board_embed::Worker::new(
        rig.store.clone(),
        rig.pieces.clone(),
        SplitWithCompletedSlot,
        rig.timer.clone(),
        settings(),
        "w1",
    )
    .turn()
    .await;
    assert_eq!(turn, Turn::RequestLimit);
    assert_eq!(rig.published(), vec![vec!["b".to_owned()]]);
    assert_eq!(rig.tries(), vec![("a".to_owned(), 0)]);
}

fn timeouts(rig: &Rig) -> Vec<i64> {
    rig.model.row().calls.iter().map(|(_, t)| *t).collect()
}

/// Every request the fake model saw carried exactly the request timeout.
fn assert_full_timeouts(rig: &Rig) {
    let full = settings().request_timeout_ms;
    let calls = rig.model.row().calls.clone();
    for (texts, timeout_ms) in &calls {
        assert_eq!(*timeout_ms, full, "{texts:?} in {calls:?}");
    }
}

/// Steps the wall clock forward by `ms` inside the first renewal only,
/// after the store has set the lease's new end.
fn step_forward_in_first_renewal(rig: &Rig, ms: i64) {
    let timer = rig.timer.clone();
    let mut done = false;
    rig.store.row().on_renew = Some(Box::new(move || {
        if !std::mem::replace(&mut done, true) {
            timer.step_forward(ms);
        }
    }));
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

/// The store calls so far: none means no claim and no write.
fn no_store_calls(rig: &Rig, when: &str) {
    assert_eq!(rig.log.store_calls(), Vec::<String>::new(), "{when}");
}

#[tokio::test]
async fn without_a_key_the_worker_claims_nothing() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.model.row().prepared = Prepared::NoKey;
    let mut worker = rig.worker("w1");

    assert_eq!(worker.turn().await, Turn::NoKey { wait_ms: 300_000 });
    no_store_calls(&rig, "the first turn");
    assert_eq!(worker.fence(), None);
    rig.timer.advance(299_999);
    assert_eq!(worker.turn().await, Turn::NoKey { wait_ms: 1 });
    assert_eq!(
        rig.model.row().prepares.len(),
        1,
        "prepares inside the wait"
    );

    rig.timer.advance(1);
    assert_eq!(worker.turn().await, Turn::NoKey { wait_ms: 300_000 });

    assert_eq!(
        rig.model.row().prepares.len(),
        2,
        "looks again after the wait"
    );
    no_store_calls(&rig, "every turn");
    assert!(rig.store.row().claims.is_empty(), "claims");
    assert_eq!(rig.model.row().calls.len(), 0, "model calls");
    assert_eq!(rig.published(), Vec::<Vec<String>>::new());
}

#[tokio::test]
async fn a_model_that_cannot_be_readied_claims_nothing() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.model.row().prepare_fails = Some("a broken provider declaration".to_owned());
    let settings = settings();
    let mut worker = rig.worker("w1");
    let unusable = Turn::Unusable {
        reason: "a broken provider declaration".to_owned(),
    };

    assert_eq!(worker.turn().await, unusable);
    for _ in 0..5 {
        rig.timer.advance(settings.idle_wait_ms);
        assert_eq!(worker.turn().await, unusable, "the same cause");
    }
    assert_eq!(
        rig.model.row().prepares.len(),
        1,
        "prepares inside the wait"
    );
    no_store_calls(&rig, "inside the wait");

    rig.timer.advance(settings.no_key_wait_ms);
    assert_eq!(worker.turn().await, unusable, "after the wait");

    assert_eq!(
        rig.model.row().prepares.len(),
        2,
        "looks again after the wait"
    );
    no_store_calls(&rig, "every turn");
    assert_eq!(worker.fence(), None);
    assert_eq!(rig.model.row().calls.len(), 0, "model calls");
}

#[tokio::test]
async fn with_a_key_the_first_turn_claims_and_embeds() {
    let rig = Rig::new();
    rig.piece("a", 1);
    let mut worker = rig.worker("w1");

    let turn = worker.turn().await;

    assert!(
        matches!(turn, Turn::Published { embedded: 1, .. }),
        "{turn:?}"
    );
    assert_eq!(rig.store.row().claims, vec!["w1".to_owned()], "claims");
    assert_eq!(
        rig.log.store_calls().first().map(String::as_str),
        Some("claim")
    );
    let entries = rig.log.entries();
    let prepare = entries
        .iter()
        .position(|e| e.starts_with("model.prepare"))
        .expect("prepare");
    let claim = entries
        .iter()
        .position(|e| e == "store.claim(")
        .expect("claim");
    assert!(prepare < claim, "{entries:?}");
    assert_eq!(rig.model.row().calls.len(), 1, "model calls");
}

#[tokio::test]
async fn a_key_set_after_the_wait_claims_and_embeds() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.model.row().prepared = Prepared::NoKey;
    let mut worker = rig.worker("w1");
    assert_eq!(worker.turn().await, Turn::NoKey { wait_ms: 300_000 });

    rig.timer.advance(300_000);
    rig.model.row().prepared = Prepared::Ready;
    let turn = worker.turn().await;

    assert!(
        matches!(turn, Turn::Published { embedded: 1, .. }),
        "{turn:?}"
    );
    assert_eq!(rig.store.row().claims.len(), 1, "claims");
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

/// A host stops the worker by dropping its turn. A claim the store wrote,
/// whose answer never reached the worker, is still this worker's lease: the
/// stop gives it up, so the next worker need not wait the lease out.
#[tokio::test]
async fn a_stop_while_the_claim_is_unanswered_gives_the_written_lease_up() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.store.row().claim_unanswered = true;
    let mut worker = rig.worker("w1");
    {
        let turn = worker.turn();
        tokio::pin!(turn);
        let written = async {
            while rig.store.row().owner.is_none() {
                tokio::task::yield_now().await;
            }
        };
        tokio::select! {
            biased;
            turn = &mut turn => panic!("the claim never answers: {turn:?}"),
            () = written => {}
        }
    }
    assert_eq!(
        rig.store.row().owner.as_deref(),
        Some("w1"),
        "control: the store wrote the claim"
    );
    assert_eq!(
        worker.fence(),
        None,
        "control: no answer reached the worker"
    );

    worker.stop().await.expect("stop");

    assert_eq!(rig.store.row().owner, None, "the stop gave the lease up");
    rig.store.row().claim_unanswered = false;
    let next = rig.worker("w2").turn().await;
    assert!(
        matches!(next, Turn::Published { embedded: 1, .. }),
        "{next:?}"
    );
}

/// A host stops the worker by dropping its turn. A turn dropped while the
/// store has not yet answered its release keeps the fence, so the stop
/// after it still gives the lease up.
#[tokio::test]
async fn a_stop_after_a_turn_dropped_in_its_release_gives_the_lease_up() {
    let rig = Rig::new();
    let mut worker = rig.worker("w1");
    assert_eq!(worker.turn().await, Turn::Idle { wait_ms: 10_000 });
    rig.pieces.row().declared = Ok(Declared::Off);
    rig.store.row().release_stalls = true;
    {
        let turn = worker.turn();
        tokio::pin!(turn);
        let stalled = async {
            while rig.store.row().release_stalls {
                tokio::task::yield_now().await;
            }
        };
        tokio::select! {
            biased;
            turn = &mut turn => panic!("the release never answers: {turn:?}"),
            () = stalled => {}
        }
    }
    assert_eq!(
        rig.store.row().owner.as_deref(),
        Some("w1"),
        "control: the dropped release never reached the store"
    );

    worker.stop().await.expect("stop");

    assert_eq!(rig.store.row().owner, None, "the stop gave the lease up");
    assert_eq!(rig.store.row().releases, 1, "releases");
    assert_eq!(worker.fence(), None);
}

/// A stop after a stop that gave the lease up releases nothing, even once
/// another worker holds the lease.
#[tokio::test]
async fn a_second_stop_releases_nothing() {
    let rig = Rig::new();
    let mut worker = rig.worker("w1");
    assert_eq!(worker.turn().await, Turn::Idle { wait_ms: 10_000 });
    worker.stop().await.expect("first stop");
    assert_eq!(
        rig.store.row().releases,
        1,
        "control: the first stop released"
    );
    assert_eq!(
        rig.worker("w2").turn().await,
        Turn::Idle { wait_ms: 10_000 },
        "control: the next worker claims"
    );

    worker.stop().await.expect("second stop");

    assert_eq!(
        rig.store.row().owner.as_deref(),
        Some("w2"),
        "the lease stays w2's"
    );
    assert_eq!(rig.store.row().releases, 1, "releases");
}

/// A host that drops a turn while its claim is unanswered and then runs
/// another turn: that claim's lease is live, so the new claim is refused.
/// The refusal answers no claim with a fence, so a later stop still gives
/// the written lease up.
#[tokio::test]
async fn a_refused_claim_after_a_dropped_one_leaves_the_stop_to_give_the_lease_up() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.store.row().claim_unanswered = true;
    let mut worker = rig.worker("w1");
    {
        let turn = worker.turn();
        tokio::pin!(turn);
        let written = async {
            while rig.store.row().owner.is_none() {
                tokio::task::yield_now().await;
            }
        };
        tokio::select! {
            biased;
            turn = &mut turn => panic!("the claim never answers: {turn:?}"),
            () = written => {}
        }
    }
    rig.store.row().claim_unanswered = false;

    let refused = worker.turn().await;

    assert!(
        matches!(&refused, Turn::NoLease { owner: Some(owner), .. } if owner == "w1"),
        "control: the dropped claim's lease refuses the next: {refused:?}"
    );
    assert_eq!(worker.fence(), None, "control: no fence came back");
    worker.stop().await.expect("stop");
    assert_eq!(rig.store.row().owner, None, "the stop gave the lease up");
}

/// A claim a live lease refused, whose state read then fails, is a port
/// failure and no answer about who holds the lease.
#[tokio::test]
async fn a_failed_state_read_after_a_refused_claim_is_a_port_error_not_no_lease() {
    let rig = Rig::new();
    rig.piece("a", 1);
    {
        let mut row = rig.store.row();
        row.owner = Some("w2".to_owned());
        row.lease_until_ms = i64::MAX;
        row.state_fails = true;
    }
    let mut worker = rig.worker("w1");

    let turn = worker.turn().await;

    assert!(
        matches!(&turn, Turn::PortError { message } if message.contains("state unreadable")),
        "{turn:?}"
    );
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
async fn room_just_below_the_timeout_sends_nothing_and_the_next_round_renews_and_sends_in_full() {
    let rig = Rig::new();
    rig.piece("a", 1);
    // The check ends at 26001: 61000 - 26001 - 5000 = 29999 are left, one
    // below the 30000 timeout.
    slow_revision_reads(&rig, 25_001, |read| read == 2);

    let turn = rig.worker("w1").turn().await;

    assert_eq!(timeouts(&rig), vec![30_000]);
    assert_full_timeouts(&rig);
    assert_calls_end_inside_the_lease(&rig);
    let entries = rig.log.entries();
    let renew = after(&entries, "store.renew(", 0);
    let revision = after(&entries, "pieces.revision", renew);
    after(&entries, "model.embed", revision);
    assert_eq!(renews(&rig), 1, "renews");
    assert!(
        matches!(turn, Turn::Published { embedded: 1, .. }),
        "{turn:?}"
    );
}

#[tokio::test]
async fn room_exactly_the_timeout_sends_with_the_full_timeout() {
    let rig = Rig::new();
    rig.piece("a", 1);
    // The check ends at 26000: 61000 - 26000 - 5000 = 30000 are left.
    slow_revision_reads(&rig, 25_000, |read| read == 2);

    let turn = rig.worker("w1").turn().await;

    assert_eq!(timeouts(&rig), vec![30_000]);
    assert_full_timeouts(&rig);
    assert_calls_end_inside_the_lease(&rig);
    assert_eq!(renews(&rig), 0, "renews");
    assert!(
        matches!(turn, Turn::Published { embedded: 1, .. }),
        "{turn:?}"
    );
}

#[tokio::test]
async fn room_above_the_timeout_sends_with_the_full_timeout_and_no_renewal() {
    let rig = Rig::new();
    rig.piece("a", 1);
    // The check ends at 25000: 61000 - 25000 - 5000 = 31000 are left.
    slow_revision_reads(&rig, 24_000, |read| read == 2);

    let turn = rig.worker("w1").turn().await;

    assert_eq!(timeouts(&rig), vec![30_000]);
    assert_full_timeouts(&rig);
    assert_eq!(renews(&rig), 0, "renews");
    assert!(
        matches!(turn, Turn::Published { embedded: 1, .. }),
        "{turn:?}"
    );
}

#[tokio::test]
async fn a_policy_check_slow_in_both_rounds_sends_nothing_and_charges_no_piece() {
    let rig = Rig::new();
    rig.piece("a", 1);
    // Each check before the call leaves 29000, below the 30000 timeout:
    // 61000 - 27000 - 5000, then, after the renewal at 27000,
    // 87000 - 53000 - 5000.
    slow_revision_reads(&rig, 26_000, |read| read >= 2);

    let turn = rig.worker("w1").turn().await;

    assert_eq!(turn, Turn::NoRoom);
    assert_eq!(rig.model.row().calls.len(), 0, "model calls");
    assert_eq!(renews(&rig), 1, "renews");
    assert_eq!(rig.tries(), vec![("a".to_owned(), 0)]);
    assert!(rig.store.row().failures.is_empty(), "no piece charged");
    assert_eq!(rig.published(), Vec::<Vec<String>>::new());
}

#[tokio::test]
async fn a_wall_clock_step_forward_after_the_renewal_sends_nothing_with_a_shortened_timeout() {
    let rig = Rig::new();
    let mut worker = rig.worker("w1");
    assert_eq!(worker.turn().await, Turn::Idle { wait_ms: 10_000 });
    rig.piece("a", 1);
    // At 36000 the lease that ends at 61000 leaves 20000, so the call
    // renews first. The store sets the end to 96000, then the wall clock
    // steps to 62000: 96000 - 62000 - 5000 = 29000 are left.
    rig.timer.advance(35_000);
    step_forward_in_first_renewal(&rig, 26_000);

    let turn = worker.turn().await;

    assert_eq!(timeouts(&rig), vec![30_000]);
    assert_full_timeouts(&rig);
    assert_calls_end_inside_the_lease(&rig);
    assert_eq!(renews(&rig), 2, "renews");
    assert!(
        matches!(turn, Turn::Published { embedded: 1, .. }),
        "{turn:?}"
    );
}

#[tokio::test]
async fn answers_of_the_turn_survive_a_later_send_that_ends_with_no_room() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    rig.model.row().bad.insert("b".to_owned());
    let model = rig.model.clone();
    let timer = rig.timer.clone();
    let store = rig.store.clone();
    let mut delayed_lease_end = None;
    rig.pieces.row().on_revision = Some(Box::new(move |_| {
        let lease_end = store.row().lease_until_ms;
        if delayed_lease_end != Some(lease_end)
            && model
                .texts()
                .last()
                .is_some_and(|texts| texts.as_slice() == ["a"])
        {
            timer.advance(26_000);
            delayed_lease_end = Some(lease_end);
        }
    }));

    let turn = rig.worker("w1").turn().await;

    assert_eq!(turn, Turn::NoRoom);
    assert_eq!(
        rig.model.texts(),
        vec![vec!["a".to_owned(), "b".to_owned()], vec!["a".to_owned()]]
    );
    assert_full_timeouts(&rig);
    assert_eq!(rig.published(), vec![vec!["a".to_owned()]]);
    assert_eq!(rig.tries(), vec![("b".to_owned(), 0)]);
    assert!(rig.store.row().failures.is_empty(), "no piece charged");
}

#[tokio::test]
async fn a_probe_is_never_sent_with_less_than_the_full_timeout() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    rig.model.row().wide.insert("a".to_owned());
    // The batch takes until 31000 and fails provider-wide, so the probe
    // comes next. Its lease leaves 25000 and is renewed to 91000; the wall
    // clock then steps to 57000, which leaves 29000.
    let timer = rig.timer.clone();
    let mut first = true;
    rig.model.on_call(move || {
        if std::mem::take(&mut first) {
            timer.advance(30_000);
        }
    });
    step_forward_in_first_renewal(&rig, 26_000);

    let turn = rig.worker("w1").turn().await;

    let probe = PROBE_TEXT.to_owned();
    assert_eq!(
        rig.model.texts(),
        vec![
            vec!["a".to_owned(), "b".to_owned()],
            vec![probe],
            vec!["a".to_owned()],
            vec!["b".to_owned()],
        ]
    );
    assert_full_timeouts(&rig);
    assert_calls_end_inside_the_lease(&rig);
    assert_eq!(renews(&rig), 2, "renews");
    assert!(
        matches!(turn, Turn::Published { embedded: 1, .. }),
        "{turn:?}"
    );
}

#[tokio::test]
async fn a_lease_too_short_for_the_request_timeout_ends_the_turn_as_a_setting_fault() {
    let rig = Rig::new();
    rig.piece("a", 1);
    let short = Settings {
        lease_ms: 30_000,
        ..settings()
    };

    let turn = rig.worker_with("w1", short).turn().await;

    let Turn::PortError { message } = turn else {
        panic!("{turn:?}");
    };
    for name in ["lease_ms", "lease_margin_ms", "request_timeout_ms"] {
        assert!(message.contains(name), "{message}");
    }
    assert_eq!(rig.model.row().calls.len(), 0, "model calls");
    assert_eq!(renews(&rig), 1, "renews");
    assert_eq!(rig.tries(), vec![("a".to_owned(), 0)]);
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
async fn a_single_retry_whose_check_used_the_room_up_is_sent_in_full_after_a_renewal() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.piece("b", 2);
    rig.model.row().bad.insert("b".to_owned());
    let model = rig.model.clone();
    let timer = rig.timer.clone();
    let mut delayed = false;
    rig.pieces.row().on_revision = Some(Box::new(move |_| {
        if !delayed
            && model
                .texts()
                .last()
                .is_some_and(|texts| texts.as_slice() == ["a", "b"])
        {
            timer.advance(56_000);
            delayed = true;
        }
    }));

    rig.worker("w1").turn().await;

    assert_calls_end_inside_the_lease(&rig);
    assert_full_timeouts(&rig);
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
