//! The weight cap through the whole service on slots that count four runs: two heavy runs fill
//! the default cap of 12 and a lighter one-crate build waits with the fixed reason, audited once with the
//! weights in its detail, and starts once one of the two ends; a heavy head the cap holds keeps
//! its place, so a lighter build behind it waits too and the heavy run is never starved; a lock
//! folder the service did not take weighs six, but holds by weight only while a run of ours lives;
//! a live count that cannot be read holds; and each admission's audit line names the weight its
//! decision read.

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

#[test]
fn light_slots_bypass_heavy_and_floor_but_not_the_holder_or_their_own_cap() {
    for scarce in [false, true] {
        let h = measured(scarce);
        let a = submit(&h, "ada", WORKSPACE);
        let mut started = Vec::new();
        if !scarce {
            started.push(a);
            assert_eq!(h.wait_starts(1), started);
        }
        let b = submit(&h, "bo", WORKSPACE);
        let behind = submit_key(&h, "bo", "fmt", FMT);
        let c = submit(&h, "cy", FMT);
        let d = submit(&h, "di", FMT);
        started.extend([c, d]);
        assert_eq!(h.wait_starts(started.len()), started);
        let e = submit(&h, "ed", FMT);
        assert_eq!(h.list_as("ed").queued[0].id, e);
        h.runner.finish(c);
        started.push(e);
        assert_eq!(h.wait_starts(started.len()), started);
        if !scarce {
            h.runner.finish(a);
            started.push(b);
            assert_eq!(h.wait_starts(started.len()), started);
            h.runner.finish(b);
        }
        h.runner.finish(d);
        h.runner.finish(e);
        if !scarce {
            started.push(behind);
            assert_eq!(h.wait_starts(started.len()), started);
            h.runner.finish(behind);
        }
    }
}

#[test]
fn light_slots_kept_after_an_uncertain_end_do_not_lose_builder_capacity() {
    let h = measured(false);
    let a = submit(&h, "ada", FMT);
    assert_eq!(h.wait_starts(1), vec![a]);
    h.runner.finish_held(a, "no proof");
    assert!(matches!(h.wait("ada", a), Reply::End { held: Some(_), .. }));
    let b = submit(&h, "bo", WORKSPACE);
    assert_eq!(h.wait_starts(2), vec![a, b]);
    h.runner.finish(b);
}

#[test]
fn light_slots_both_lost_refuse_light_only_until_recovery() {
    let h = measured(false);
    let a = submit(&h, "ada", FMT);
    let b = submit(&h, "bo", FMT);
    assert_eq!(h.wait_starts(2), vec![a, b]);
    let waiting = submit(&h, "ed", FMT);
    for id in [a, b] {
        h.runner.finish_held(id, "no proof");
    }
    assert!(
        matches!(h.wait("ed", waiting), Reply::End { state: State::Cancelled, reason: Some(reason), .. } if reason.contains("light slots"))
    );
    let op = Op::Submit {
        key: "fmt".into(),
        checkout: h.lanes["cy"].clone(),
        argv: FMT.iter().map(|s| s.to_string()).collect(),
        env: BTreeMap::new(),
    };
    let reply = h.client().call(&op).unwrap();
    assert!(
        matches!(&reply, Reply::Denied {reason} if reason.contains("light slots")),
        "{reply:?}"
    );
    let c = submit(&h, "cy", WORKSPACE);
    assert_eq!(h.wait_starts(3), vec![a, b, c]);
    h.runner.finish(c);
}

fn measured(scarce: bool) -> Harness {
    use super::lock_slots_tests::{mounted, plenty};
    use crate::heavy_queue::lock_slots::Probe;
    use crate::heavy_queue::measured_slots::{Limits, MeasuredSlots, tests::Fake};

    Harness::start_with_slots(&LANES, |root, config| {
        let locks = root.join("locks");
        std::fs::create_dir(&locks).unwrap();
        Arc::new(
            MeasuredSlots::new(config, locks, Limits::new(1, 4.0).unwrap())
                .with_readings(Fake::calm())
                .with_probe(Probe {
                    device: mounted,
                    free_bytes: if scarce { |_| Ok(0) } else { plenty },
                })
                .with_settle(Duration::ZERO),
        )
    })
}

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
    submit_key(h, holder, "k1", argv)
}

fn submit_key(h: &Harness, holder: &str, key: &str, argv: &[&str]) -> RunId {
    let op = Op::Submit {
        key: key.into(),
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
    let c = submit(&h, "cy", ONE);
    held_with(&h, "cy", WEIGHT_FULL);
    assert_eq!(h.runner.starts(), vec![a, b], "the third waits");
    assert_eq!(
        held_details(&h, WEIGHT_FULL),
        ["weight=12/12 run=2"],
        "audited once, the numbers only in the detail"
    );
    h.runner.finish(a);
    assert_eq!(h.wait_starts(3), vec![a, b, c]);
    assert_eq!(admitted_weight(&h, c), "weight=6/12 run=2");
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
    let d = submit(&h, "di", ONE);
    held_with(&h, "cy", WEIGHT_FULL);
    {
        // Two looks at the head under one hold of the service's lock: the heavy head stays
        // first and nothing starts, though the smaller build behind it would fit.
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
    assert_eq!(h.runner.starts().len(), 3, "12 and 2 is over the cap");
    h.runner.finish(a);
    assert_eq!(h.wait_starts(4), vec![a, b, c, d]);
    for run in [c, d] {
        h.runner.finish(run);
    }
}

#[test]
fn foreign_locks_hold_by_weight_only_while_a_run_of_ours_lives() {
    let (h, slots) = harness();
    slots.state.lock().unwrap().old_route = 2;
    // Two foreign locks fill the cap, but no end of ours would lift that hold: the run starts.
    let a = submit(&h, "ada", ONE);
    assert_eq!(h.wait_starts(1), vec![a], "nothing of ours lives");
    assert_eq!(admitted_weight(&h, a), "weight=12/12 run=2");
    let b = submit(&h, "bo", ONE);
    held_with(&h, "bo", WEIGHT_FULL);
    assert_eq!(held_details(&h, WEIGHT_FULL), ["weight=14/12 run=2"]);
    assert_eq!(
        h.runner.starts(),
        vec![a],
        "ours lives, so the foreign locks count"
    );
    h.runner.finish(a);
    assert_eq!(h.wait_starts(2), vec![a, b], "the hold ends with our run");
    {
        let mut state = slots.state.lock().unwrap();
        state.old_route = 0;
        state.unreadable = true;
    }
    // Doubt holds while a run of ours lives: the count cannot be read, so nothing is admitted.
    let c = submit(&h, "cy", WORKSPACE);
    held_with(&h, "cy", WEIGHT_UNCOUNTED);
    let uncounted = held_details(&h, WEIGHT_UNCOUNTED);
    assert_eq!(
        uncounted,
        ["the live runs cannot be counted: made-up unreadable lock"]
    );
    assert_eq!(h.runner.starts(), vec![a, b]);
    slots.state.lock().unwrap().unreadable = false;
    assert_eq!(h.wait_starts(3), vec![a, b, c]);
    for run in [b, c] {
        h.runner.finish(run);
    }
}
