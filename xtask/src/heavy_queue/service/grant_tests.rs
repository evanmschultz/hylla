//! A queued run's grant, asked about just before the run would take a slot. A grant refused
//! between submit and start ends the run through the dispatch recheck's refusal: no slot is
//! taken, the run never starts, its ended notice is made, its requester hears a fixed reason, one
//! audit line keeps the check's own reason, and another session's queued run still starts. A grant
//! that holds starts its run once, asked with the service's lock let go. A check that panics ends
//! the run as a refusal does. A principal bound to no grant is never asked about.

use std::sync::Weak;

use super::admission_tests::{Harness, audit_lines};
use super::*;
use crate::heavy_queue::identity::{GrantRef, Refused};

/// The fake check's reason for a refused grant.
const WHY: &str = "assignment a-ada was given to another session";

/// Refuses the grants of the assignments a test names and holds every other, recording each ask
/// and, once a test names the service, whether the service's lock was free at that ask. It never
/// blocks: it only tries the lock, for a second at most, so a regression fails and never hangs.
#[derive(Default)]
struct FakeGrants {
    refused: Mutex<HashSet<String>>,
    panics: Mutex<HashSet<String>>,
    asked: Mutex<Vec<(String, GrantRef)>>,
    service: Mutex<Weak<Shared>>,
    lock_free: Mutex<Vec<bool>>,
}

impl FakeGrants {
    /// Refuses the grant of `assignment_id` from now on.
    fn refuse(&self, assignment_id: &str) {
        self.refused
            .lock()
            .unwrap()
            .insert(assignment_id.to_string());
    }

    /// Panics when asked about the grant of `assignment_id` from now on.
    fn panic_on(&self, assignment_id: &str) {
        self.panics
            .lock()
            .unwrap()
            .insert(assignment_id.to_string());
    }

    /// Records from now on whether `h`'s service lock is free at each ask.
    fn watch_lock(&self, h: &Harness) {
        let shared = &h.service.as_ref().unwrap().shared;
        *self.service.lock().unwrap() = Arc::downgrade(shared);
    }

    /// Whether the service's lock was free at each ask made since [`Self::watch_lock`].
    fn lock_free(&self) -> Vec<bool> {
        self.lock_free.lock().unwrap().clone()
    }

    /// Every ask so far: the session asked for and its grant, in order.
    fn asked(&self) -> Vec<(String, GrantRef)> {
        self.asked.lock().unwrap().clone()
    }
}

impl GrantCheck for FakeGrants {
    fn holds(&self, session_id: &str, grant: &GrantRef) -> std::result::Result<(), Refused> {
        self.asked
            .lock()
            .unwrap()
            .push((session_id.to_string(), grant.clone()));
        let service = self.service.lock().unwrap().upgrade();
        if let Some(shared) = service {
            // Another thread may hold the lock for a moment; a check asked under the lock never
            // sees it free.
            let deadline = Instant::now() + Duration::from_secs(1);
            let mut free = shared.inner.try_lock().is_ok();
            while !free && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(1));
                free = shared.inner.try_lock().is_ok();
            }
            self.lock_free.lock().unwrap().push(free);
        }
        if self.panics.lock().unwrap().contains(&grant.assignment_id) {
            panic!("the fake grant check panicked");
        }
        if self.refused.lock().unwrap().contains(&grant.assignment_id) {
            return Err(Refused(WHY.into()));
        }
        Ok(())
    }
}

/// The grant `holder`'s credential is bound to when a test binds one.
fn grant_of(holder: &str) -> GrantRef {
    GrantRef {
        assignment_id: format!("a-{holder}"),
        assignee: format!("{holder}-requester"),
        generation: 1,
        job: "check".into(),
    }
}

/// The harness with `grants` as its grant check, each credential bound to its holder's grant
/// when `granted`, and to none otherwise.
fn start(holders: &[&str], grants: &Arc<FakeGrants>, granted: bool) -> Harness {
    let check = Arc::clone(grants) as Arc<dyn GrantCheck>;
    Harness::start_with_grants(holders, check, |holder| granted.then(|| grant_of(holder)))
}

#[test]
fn a_grant_refused_between_submit_and_start_ends_the_run_at_dispatch_with_no_slot_taken() {
    let grants = Arc::new(FakeGrants::default());
    let h = start(&["ada", "bo"], &grants, true);
    // Both slots busy, so neither run is read before the refusal.
    h.slots.state.lock().unwrap().held = [Some("other".into()), Some("other".into())];
    let a = h.submit("ada", "k1");
    let b = h.submit("bo", "k1");
    grants.refuse("a-ada");
    h.slots.state.lock().unwrap().held = [None, None];
    let reason = match h.wait("ada", a) {
        Reply::End {
            id,
            state: State::Cancelled,
            code: None,
            reason: Some(reason),
            held: None,
        } if id == a => reason,
        other => panic!("the run whose grant was refused was not ended: {other:?}"),
    };
    assert_eq!(reason, format!("{DISPATCH_REFUSED}: {GRANT_NOT_HELD}"));
    assert!(
        !reason.contains(WHY),
        "the requester hears a fixed text: {reason}"
    );

    // The other session's run still starts, and the refused run took no slot.
    assert_eq!(h.wait_starts(1), vec![b]);
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.takes.len(), 1, "{:?}", slots.takes);
        assert!(
            slots.takes[0].1.starts_with(&format!("bo run={b} ")),
            "{:?}",
            slots.takes
        );
        assert!(slots.releases.is_empty(), "{:?}", slots.releases);
    }
    let ada_asks: Vec<_> = grants
        .asked()
        .into_iter()
        .filter(|(_, grant)| grant.assignment_id == "a-ada")
        .collect();
    assert_eq!(
        ada_asks,
        vec![("ada-requester".to_string(), grant_of("ada"))]
    );

    assert_eq!(h.audit_events("dispatch-refused", a), 1);
    assert_eq!(h.audit_events("admitted", a), 0);
    assert_eq!(h.audit_events("admission-failed", a), 0);
    assert_eq!(h.audit_events("ended", a), 1);
    let refused = audit_lines(&h, "dispatch-refused");
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(refused[0]["id"], a.to_string());
    assert_eq!(refused[0]["reason"], reason.as_str());
    assert_eq!(refused[0]["detail"], WHY);
    let audit = fs::read_to_string(h.config.state_dir.join(AUDIT_FILE)).unwrap();
    assert_eq!(
        audit.lines().filter(|line| line.contains(WHY)).count(),
        1,
        "only the dispatch-refused line keeps the check's reason: {audit}"
    );
    assert_eq!(
        h.ended_notices("ada", a),
        1,
        "one notice for the refused run"
    );

    h.runner.finish(b);
    assert!(matches!(
        h.wait("bo", b),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
    assert_eq!(h.runner.starts(), vec![b]);
}

#[test]
fn a_grant_check_that_panics_ends_the_run_at_dispatch_with_no_slot_taken() {
    let grants = Arc::new(FakeGrants::default());
    let h = start(&["ada", "bo"], &grants, true);
    // Both slots busy, so neither run is read before the check is set to panic.
    h.slots.state.lock().unwrap().held = [Some("other".into()), Some("other".into())];
    let a = h.submit("ada", "k1");
    let b = h.submit("bo", "k1");
    grants.panic_on("a-ada");
    h.slots.state.lock().unwrap().held = [None, None];
    let reason = match h.wait("ada", a) {
        Reply::End {
            id,
            state: State::Cancelled,
            code: None,
            reason: Some(reason),
            held: None,
        } if id == a => reason,
        other => panic!("the run whose grant check panicked was not ended: {other:?}"),
    };
    assert_eq!(reason, format!("{DISPATCH_REFUSED}: {GRANT_NOT_HELD}"));

    assert_eq!(h.wait_starts(1), vec![b]);
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.takes.len(), 1, "{:?}", slots.takes);
        assert!(
            slots.takes[0].1.starts_with(&format!("bo run={b} ")),
            "{:?}",
            slots.takes
        );
    }
    let refused = audit_lines(&h, "dispatch-refused");
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(refused[0]["id"], a.to_string());
    assert_eq!(refused[0]["detail"], "the grant check panicked");
    assert_eq!(h.audit_events("admitted", a), 0);

    h.runner.finish(b);
    assert!(matches!(
        h.wait("bo", b),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
    assert_eq!(h.runner.starts(), vec![b]);
}

#[test]
fn a_grant_that_holds_starts_its_run_once() {
    let grants = Arc::new(FakeGrants::default());
    let h = start(&["ada"], &grants, true);
    grants.watch_lock(&h);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    assert_eq!(
        grants.asked(),
        vec![("ada-requester".to_string(), grant_of("ada"))]
    );
    assert_eq!(
        grants.lock_free(),
        vec![true],
        "the check is asked with the service's lock let go"
    );
    h.runner.finish(a);
    assert!(matches!(
        h.wait("ada", a),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
    assert_eq!(h.runner.starts(), vec![a]);
    assert_eq!(h.slots.state.lock().unwrap().takes.len(), 1);
    assert_eq!(h.audit_events("dispatch-refused", a), 0);
}

#[test]
fn a_principal_bound_to_no_grant_is_not_asked_about() {
    let grants = Arc::new(FakeGrants::default());
    let h = start(&["ada"], &grants, false);
    // Asked about ada's grant, the check would refuse it.
    grants.refuse("a-ada");
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    h.runner.finish(a);
    assert!(matches!(
        h.wait("ada", a),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
    assert!(grants.asked().is_empty(), "{:?}", grants.asked());
    assert_eq!(h.audit_events("dispatch-refused", a), 0);
}
