//! The weight cap through the whole service on slots that count four runs: two heavy runs fill
//! the default cap of 12 and a light third waits with the fixed reason, audited once with the
//! weights in its detail, and starts once one of the two ends; a heavy head the cap holds keeps
//! its place, so a light run behind it waits too and the heavy run is never starved; a lock
//! folder the service did not take weighs six; a live count that cannot be read holds; and each
//! admission's audit line names the weight its decision read.

use std::collections::BTreeMap;

use super::admission_tests::Harness;
use super::beside_limit_tests::{FourSlots, audit_of};
use super::operator_job_tests::until;
use super::*;

/// Every lane the tests submit from; one holder has one run at a time.
const LANES: [&str; 5] = ["ada", "bo", "cy", "di", "ed"];

/// A whole-workspace check: weight 6.
const WORKSPACE: &[&str] = &["cargo", "check", "--locked", "--workspace"];
/// One crate's check: weight 2.
const ONE: &[&str] = &["cargo", "check", "--locked", "-p", "xtask"];
/// A format check: weight 1.
const FMT: &[&str] = &["cargo", "fmt", "--all", "--", "--check"];

/// A service on [`FourSlots`] with the default `max_weight` of 12, and a progress line often.
fn harness() -> (Harness, Arc<FourSlots>) {
    let slots = Arc::new(FourSlots::default());
    let mut h = Harness::unstarted(&LANES);
    assert_eq!(h.config.max_weight, weight::DEFAULT_MAX_WEIGHT);
    h.other_slots = Some(Arc::clone(&slots) as Arc<dyn Slots>);
    h.status_every = Duration::from_millis(50);
    h.serve();
    (h, slots)
}

/// The submit of `holder`'s lane under one key, running `argv`.
fn submit(h: &Harness, holder: &str, argv: &[&str]) -> RunId {
    let op = Op::Submit {
        key: "k1".into(),
        checkout: h.lanes[holder].clone(),
        argv: argv.iter().map(|a| a.to_string()).collect(),
        env: BTreeMap::new(),
    };
    match h.client().call(&op).unwrap() {
        Reply::Submitted { id, .. } => id,
        other => panic!("{holder}: not submitted: {other:?}"),
    }
}

/// Waits until `holder`'s session sees `reason` as the queue's hold.
fn held_with(h: &Harness, holder: &str, reason: &str) {
    until(reason, || h.list_as(holder).hold.as_deref() == Some(reason));
}

/// The details of the `held` audit lines with `reason`.
fn held_details(h: &Harness, reason: &str) -> Vec<String> {
    audit_of(h, "held")
        .into_iter()
        .filter(|line| line["reason"] == reason)
        .map(|line| line["detail"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// The `weight` field of run `id`'s `admitted` audit line.
fn admitted_weight(h: &Harness, id: RunId) -> String {
    let line = audit_of(h, "admitted")
        .into_iter()
        .find(|line| line["id"] == id.to_string())
        .unwrap_or_else(|| panic!("run {id} has no admitted line"));
    line["weight"].as_str().unwrap().to_string()
}

#[test]
fn two_heavy_runs_fill_the_cap_and_a_light_third_waits_until_one_ends() {
    let (h, _slots) = harness();
    let a = submit(&h, "ada", WORKSPACE);
    let b = submit(&h, "bo", WORKSPACE);
    assert_eq!(h.wait_starts(2), vec![a, b], "6 beside 6 is the cap of 12");
    assert_eq!(admitted_weight(&h, a), "weight=0/12 run=6");
    assert_eq!(admitted_weight(&h, b), "weight=6/12 run=6");
    let c = submit(&h, "cy", FMT);
    held_with(&h, "cy", WEIGHT_FULL);
    assert_eq!(h.runner.starts(), vec![a, b], "the third waits");
    assert_eq!(
        held_details(&h, WEIGHT_FULL),
        ["weight=12/12 run=1"],
        "audited once, the numbers only in the detail"
    );
    h.runner.finish(a);
    assert_eq!(h.wait_starts(3), vec![a, b, c]);
    assert_eq!(admitted_weight(&h, c), "weight=6/12 run=1");
    for run in [b, c] {
        h.runner.finish(run);
    }
}

#[test]
fn a_heavy_head_held_by_weight_keeps_its_place_and_a_light_run_behind_it_waits() {
    let (h, _slots) = harness();
    let a = submit(&h, "ada", WORKSPACE);
    let b = submit(&h, "bo", ONE);
    assert_eq!(h.wait_starts(2), vec![a, b]);
    let c = submit(&h, "cy", WORKSPACE);
    let d = submit(&h, "di", FMT);
    held_with(&h, "cy", WEIGHT_FULL);
    {
        // Two looks at the head under one hold of the service's lock: the heavy head stays
        // first and nothing starts, though the light run behind it would fit.
        let shared = &h.service.as_ref().unwrap().shared;
        let mut inner = shared.lock();
        for look in 0..2 {
            let head = shared.head_to_read_at(&mut inner, unix_now());
            assert!(matches!(head, Head::Idle), "look {look}");
            assert_eq!(inner.queue.front(), Some(&c), "look {look}");
        }
    }
    assert_eq!(h.runner.starts(), vec![a, b]);
    h.runner.finish(b);
    assert_eq!(
        h.wait_starts(3),
        vec![a, b, c],
        "the heavy head starts first"
    );
    held_with(&h, "di", WEIGHT_FULL);
    assert_eq!(h.runner.starts().len(), 3, "12 and 1 is over the cap");
    h.runner.finish(a);
    assert_eq!(h.wait_starts(4), vec![a, b, c, d]);
    for run in [c, d] {
        h.runner.finish(run);
    }
}

#[test]
fn a_lock_the_service_did_not_take_weighs_six_and_a_count_not_read_holds() {
    let (h, slots) = harness();
    slots.state.lock().unwrap().old_route = 2;
    let a = submit(&h, "ada", FMT);
    held_with(&h, "ada", WEIGHT_FULL);
    assert_eq!(held_details(&h, WEIGHT_FULL), ["weight=12/12 run=1"]);
    assert!(
        h.runner.starts().is_empty(),
        "two foreign locks fill the cap"
    );
    slots.state.lock().unwrap().old_route = 1;
    assert_eq!(h.wait_starts(1), vec![a]);
    let b = submit(&h, "bo", WORKSPACE);
    held_with(&h, "bo", WEIGHT_FULL);
    assert_eq!(h.runner.starts(), vec![a], "6 and 1 and 6 is over the cap");
    {
        let mut state = slots.state.lock().unwrap();
        state.old_route = 0;
        state.unreadable = true;
    }
    // Doubt holds: the count cannot be read, so nothing is admitted.
    held_with(&h, "bo", WEIGHT_UNCOUNTED);
    let uncounted = held_details(&h, WEIGHT_UNCOUNTED);
    assert_eq!(
        uncounted,
        ["the live runs cannot be counted: made-up unreadable lock"]
    );
    assert_eq!(h.runner.starts(), vec![a]);
    slots.state.lock().unwrap().unreadable = false;
    assert_eq!(h.wait_starts(2), vec![a, b]);
    for run in [a, b] {
        h.runner.finish(run);
    }
}
