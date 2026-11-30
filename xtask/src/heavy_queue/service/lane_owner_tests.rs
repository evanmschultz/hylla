//! Where a lane's notices go, as its client claims them over the socket: to the owner recorded for
//! the branch the lane's folder has when each notice is written, read afresh every time; with no
//! owner, to each operator's session once.

use super::admission_tests::Harness;
use super::*;
use crate::heavy_queue::config::Assignment;
use crate::heavy_queue::lane_owner::tests::{checkout_on, own, switch_to};

/// The run, kind and session of every notice `holder`'s claim hands out, oldest run first. Each
/// is on the lane notice card.
fn claimed(h: &Harness, holder: &str) -> Vec<(RunId, EventKind, String)> {
    let op = Op::NoticesClaim {
        from: h.creds[holder].clone(),
    };
    match h.client().call(&op).unwrap() {
        Reply::Notices { records } => records
            .into_iter()
            .map(|r| {
                assert_eq!(r.event.card, "lanes-card", "{r:?}");
                (r.event.run, r.event.kind, r.event.session)
            })
            .collect(),
        other => panic!("not notices: {other:?}"),
    }
}

fn to(id: RunId, kind: EventKind, session: &str) -> (RunId, EventKind, String) {
    (id, kind, session.into())
}

/// Starts and ends ada's run `id`.
fn run_to_its_end(h: &Harness, id: RunId) {
    assert_eq!(h.wait_starts(1), vec![id]);
    h.runner.finish(id);
    assert!(matches!(h.wait("ada", id), Reply::End { .. }));
}

#[test]
fn a_lanes_notice_goes_to_the_owner_of_the_branch_its_folder_has() {
    let h = Harness::start(&["ada"]);
    checkout_on(&h.lanes["ada"], "piece-1");
    own(&h.lanes["ada"], "piece-1", "builder-1");
    let id = h.submit("ada", "k1");
    assert_eq!(
        claimed(&h, "ada"),
        [to(id, EventKind::Submitted, "builder-1")]
    );
}

#[test]
fn a_run_after_the_folders_branch_changed_goes_to_the_new_branchs_owner() {
    let h = Harness::start(&["ada"]);
    let lane = &h.lanes["ada"];
    checkout_on(lane, "piece-1");
    own(lane, "piece-1", "builder-1");
    own(lane, "piece-2", "builder-2");
    let first = h.submit("ada", "k1");
    run_to_its_end(&h, first);
    switch_to(lane, "piece-2");
    let second = h.submit("ada", "k2");
    // The first run's notices keep the owner its branch had when they were written.
    assert_eq!(
        claimed(&h, "ada"),
        [
            to(first, EventKind::Submitted, "builder-1"),
            to(first, EventKind::Ended, "builder-1"),
            to(second, EventKind::Submitted, "builder-2"),
        ]
    );
}

#[test]
fn a_lane_with_no_owner_is_noticed_to_each_operators_session_once() {
    let mut h = Harness::start(&["ada", "bo"]);
    for (name, session) in [("orch", "orch-session"), ("orch2", "orch2-session")] {
        let assignment = Assignment {
            session: session.into(),
            card: format!("card-{name}"),
        };
        h.config.operators.insert(name.into(), assignment);
    }
    h.restart();
    // ada's folder is no checkout; bo's is one whose branch has no owner.
    checkout_on(&h.lanes["bo"], "piece-1");
    let plain = h.submit("ada", "k1");
    let unowned = h.submit("bo", "k1");
    let kind = EventKind::Submitted;
    assert_eq!(
        claimed(&h, "ada"),
        [
            to(plain, kind, "orch-session"),
            to(plain, kind, "orch2-session")
        ]
    );
    assert_eq!(
        claimed(&h, "bo"),
        [
            to(unowned, kind, "orch-session"),
            to(unowned, kind, "orch2-session"),
        ]
    );
}
