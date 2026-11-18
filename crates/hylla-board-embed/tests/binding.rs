//! The model is bound to the turn's generation: every request and every
//! store call of a turn name the same one.

mod support;

use hylla_board_embed::{Declared, Turn};
use pretty_assertions::assert_eq;
use support::{GENERATION, Rig, settings};

const NEW: &str = "gen-2";

fn declare(rig: &Rig, generation: &str) {
    rig.pieces.row().declared = Ok(Declared::Usable {
        generation: generation.to_owned(),
    });
}

fn owned(generations: &[&str]) -> Vec<String> {
    generations.iter().map(|g| (*g).to_owned()).collect()
}

#[tokio::test]
async fn a_model_change_under_a_live_lease_prepares_the_new_generation_before_its_send() {
    let rig = Rig::new();
    rig.piece("a", 1);
    let mut worker = rig.worker("w1");
    let first = worker.turn().await;
    assert!(
        matches!(first, Turn::Published { embedded: 1, .. }),
        "{first:?}"
    );
    rig.piece("b", 2);
    declare(&rig, NEW);

    let turns = [worker.turn().await, worker.turn().await];

    assert_eq!(turns[0], Turn::Closed { more: false });
    assert!(
        matches!(turns[1], Turn::Published { embedded: 1, .. }),
        "{turns:?}"
    );
    assert_eq!(rig.store.row().claims.len(), 1, "one live lease");
    assert_eq!(rig.model.row().prepares, owned(&[GENERATION, NEW]));
    assert_eq!(rig.model.row().generations, owned(&[GENERATION, NEW]));
    assert_eq!(
        rig.store.generations_of("publish"),
        owned(&[GENERATION, NEW])
    );
    let entries = rig.log.entries();
    let prepare = entries
        .iter()
        .position(|e| *e == format!("model.prepare {NEW}"))
        .expect("prepare");
    let send = entries
        .iter()
        .rposition(|e| e == "model.embed")
        .expect("send");
    assert!(prepare < send, "{entries:?}");
}

#[tokio::test]
async fn a_model_bound_elsewhere_at_the_send_stores_nothing_and_the_next_turn_prepares_again() {
    let rig = Rig::new();
    rig.piece("a", 1);
    let model = rig.model.clone();
    let mut fired = false;
    rig.pieces.row().on_read = Some(Box::new(move |_, _| {
        if !fired {
            fired = true;
            model.row().bound = Some(NEW.to_owned());
        }
    }));
    let mut worker = rig.worker("w1");

    let turn = worker.turn().await;

    assert_eq!(turn, Turn::ModelChanged);
    let settings = settings();
    assert_eq!(turn.wait_ms(&settings), settings.idle_wait_ms);
    assert_eq!(rig.model.row().other_model, owned(&[GENERATION]));
    assert_eq!(rig.model.row().calls.len(), 0, "nothing sent");
    assert_eq!(rig.published(), Vec::<Vec<String>>::new());
    let calls = rig.log.store_calls();
    assert!(
        !calls
            .iter()
            .any(|c| c == "piece_failed" || c == "provider_failed"),
        "{calls:?}"
    );
    assert_eq!(rig.store.row().provider_failure, None, "not paused");
    assert_eq!(rig.tries(), vec![("a".to_owned(), 0)]);

    let next = worker.turn().await;

    assert_eq!(rig.model.row().prepares, owned(&[GENERATION, GENERATION]));
    assert!(
        matches!(next, Turn::Published { embedded: 1, .. }),
        "{next:?}"
    );
}

#[tokio::test]
async fn a_model_that_cannot_be_prepared_waits_and_makes_no_claim_meanwhile() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.model.row().prepare_fails = Some("a broken provider declaration".to_owned());
    let settings = settings();
    let mut worker = rig.worker("w1");

    let first = worker.turn().await;

    assert_eq!(
        first,
        Turn::Unusable {
            reason: "a broken provider declaration".to_owned()
        }
    );
    assert_eq!(rig.store.row().owner, None, "lease released");
    for _ in 0..5 {
        rig.timer.advance(settings.idle_wait_ms);
        assert_eq!(worker.turn().await, first, "the same cause");
    }
    assert_eq!(rig.store.row().claims.len(), 1, "claims inside the wait");
    assert_eq!(rig.store.row().releases, 1, "releases inside the wait");
    assert_eq!(
        rig.model.row().prepares.len(),
        1,
        "prepares inside the wait"
    );
    assert_eq!(rig.model.row().calls.len(), 0, "model calls");

    rig.model.row().prepare_fails = None;
    rig.timer.advance(settings.no_key_wait_ms);
    let turn = worker.turn().await;

    assert_eq!(rig.store.row().claims.len(), 2, "claims after the wait");
    assert!(
        matches!(turn, Turn::Published { embedded: 1, .. }),
        "{turn:?}"
    );
}

#[tokio::test]
async fn a_new_declared_model_is_claimed_at_once_after_one_that_could_not_be_prepared() {
    let rig = Rig::new();
    rig.piece("a", 1);
    rig.model.row().prepare_fails = Some("a broken provider declaration".to_owned());
    let mut worker = rig.worker("w1");
    worker.turn().await;
    rig.model.row().prepare_fails = None;
    declare(&rig, NEW);

    let turns = [worker.turn().await, worker.turn().await];

    assert_eq!(rig.store.row().claims.len(), 2, "claims");
    assert_eq!(turns[0], Turn::Closed { more: false });
    assert!(
        matches!(turns[1], Turn::Published { embedded: 1, .. }),
        "{turns:?}"
    );
}

#[tokio::test]
async fn every_turn_sends_and_publishes_under_one_generation_across_model_changes() {
    let rig = Rig::new();
    let mut worker = rig.worker("w1");
    // Before each turn: the generation to declare and the piece to queue.
    let plan = [
        (GENERATION, Some("a")),
        (NEW, Some("b")),
        (NEW, None),
        (GENERATION, Some("c")),
        (GENERATION, None),
    ];

    for (n, (generation, piece)) in (1_u64..).zip(plan) {
        declare(&rig, generation);
        if let Some(name) = piece {
            rig.piece(name, n);
        }
        let embeds_before = rig.model.row().generations.len();
        let publishes_before = rig.store.generations_of("publish").len();

        let turn = worker.turn().await;

        let embeds = rig.model.row().generations[embeds_before..].to_vec();
        let publishes = rig.store.generations_of("publish")[publishes_before..].to_vec();
        assert_eq!(embeds.is_empty(), publishes.is_empty(), "{turn:?}");
        for published in &publishes {
            assert!(
                embeds.iter().all(|sent| sent == published),
                "turn {n}: sent {embeds:?}, published {publishes:?}"
            );
        }
    }

    assert_eq!(
        rig.store.generations_of("publish"),
        owned(&[GENERATION, NEW, GENERATION])
    );
}
