//! A session cancels its own queued run, over the admission tests' harness: the run ends
//! cancelled with its fixed reason and one ended notice, the runs behind it move up and the next
//! admissions skip it, and the same cancel again answers the same end. Another session's cancel
//! gets the denial of a run that does not exist, and a run that is running or has ended is
//! refused with one fixed text and goes on. The operator job tests show that a requester cannot
//! cancel its operator job.

use super::admission_tests::Harness;
use super::*;

/// What every slot check reads while the tests keep runs queued.
const BUSY: &str = "all 2 slots busy";

/// `who`'s cancel of run `id`, naming `who` as the holder.
fn cancel(h: &Harness, who: &str, id: RunId) -> Reply {
    let op = Op::Cancel {
        credential: h.creds[who].clone(),
        holder: who.into(),
        id,
    };
    h.client().call(&op).unwrap()
}

/// The queue, in order, as the service keeps it now.
fn queue(h: &Harness) -> Vec<RunId> {
    let service = h.service.as_ref().unwrap();
    service.shared.lock().queue.iter().copied().collect()
}

/// Sets or clears the hold every slot check reads.
fn hold_slots(h: &Harness, hold: Option<&str>) {
    h.slots.state.lock().unwrap().hold = hold.map(str::to_string);
}

/// The denial of a cancel of run `id`, which is not queued.
fn not_queued(id: RunId) -> Reply {
    Reply::Denied {
        reason: format!("run {id} is not queued; only a queued run can be cancelled"),
    }
}

#[test]
fn the_submitter_cancels_its_queued_run_and_the_runs_behind_it_move_up() {
    let h = Harness::start(&["ada", "bo", "cy"]);
    hold_slots(&h, Some(BUSY));
    let a = h.submit("ada", "k1");
    let b = h.submit("bo", "k1");
    let c = h.submit("cy", "k1");
    assert_eq!(queue(&h), [a, b, c]);
    let ended = cancel(&h, "ada", a);
    assert_eq!(
        ended,
        Reply::End {
            id: a,
            state: State::Cancelled,
            code: None,
            reason: Some(CANCELLED_QUEUED.into()),
            held: None,
        }
    );
    assert_eq!(queue(&h), [b, c]);
    let view = h.list_as("cy");
    assert_eq!(
        view.queued.iter().map(|row| row.id).collect::<Vec<_>>(),
        [c]
    );
    assert_eq!(view.others.queued, 1, "{view:?}");
    assert_eq!(cancel(&h, "ada", a), ended, "the same cancel again");
    assert_eq!(h.wait("ada", a), ended);
    assert_eq!(h.ended_notices("ada", a), 1);
    assert_eq!(h.audit_events("cancel-queued", a), 1);
    assert_eq!(h.audit_events("cancel-repeated", a), 1);
    let record = h.service.as_ref().unwrap().shared.lock().store.meta(a);
    let record = record.unwrap().unwrap();
    assert_eq!((record.slot, record.lock_line), (None, None));

    hold_slots(&h, None);
    assert_eq!(
        h.wait_starts(2),
        vec![b, c],
        "the next admissions skip the cancelled run"
    );
    assert_eq!(h.slots.state.lock().unwrap().takes.len(), 2);
    h.runner.finish(b);
    h.runner.finish(c);
    // Its holder may queue a new run at once.
    let again = h.submit("ada", "k2");
    assert_eq!(h.wait_starts(3), vec![b, c, again]);
    h.runner.finish(again);
}

#[test]
fn another_sessions_cancel_is_refused_as_a_run_that_does_not_exist() {
    let h = Harness::start(&["ada", "bo"]);
    hold_slots(&h, Some(BUSY));
    let a = h.submit("ada", "k1");
    let none = Reply::Denied {
        reason: NO_SUCH_RUN.into(),
    };
    assert_eq!(cancel(&h, "bo", a), none);
    assert_eq!(cancel(&h, "bo", RunId(999)), none);
    // A holder the credential does not name is refused before any run is looked at.
    let op = Op::Cancel {
        credential: h.creds["bo"].clone(),
        holder: "ada".into(),
        id: a,
    };
    assert!(matches!(
        h.client().call(&op).unwrap(),
        Reply::Denied { .. }
    ));
    assert_eq!(queue(&h), [a]);
    hold_slots(&h, None);
    assert_eq!(h.wait_starts(1), vec![a]);
    h.runner.finish(a);
}

#[test]
fn a_running_or_ended_run_is_refused_and_goes_on() {
    let h = Harness::start(&["ada"]);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    assert_eq!(cancel(&h, "ada", a), not_queued(a));
    assert_eq!(cancel(&h, "ada", a), not_queued(a), "the same cancel again");
    assert!(h.runner.is_live(a), "the run goes on");
    h.runner.finish(a);
    assert!(matches!(
        h.wait("ada", a),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
    assert_eq!(cancel(&h, "ada", a), not_queued(a));
    assert_eq!(h.audit_events("cancel-queued", a), 0);
}
