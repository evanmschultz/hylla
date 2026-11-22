//! A queued run's grant, asked about after the run's facts read and before its slot is taken, so
//! a grant withdrawn during a slow facts read starts nothing. A grant refused
//! between submit and start ends the run through the dispatch recheck's refusal: no slot is
//! taken, the run never starts, its ended notice is made, its requester hears a fixed reason, one
//! audit line keeps the check's own reason, and another session's queued run still starts. A grant
//! that holds starts its run once, asked with the service's lock let go. A check that panics ends
//! the run as a refusal does. A principal bound to no grant is never asked about.
//!
//! A run keeps the grant it was submitted under. A lost reply gets the same run back under the
//! same grant, with one start. A session the assignment was given to cannot see the run, wait on
//! it, or look at, claim or settle its notices, nor can the same session under another
//! assignment. The first session given the assignment back, at a new generation, is refused the
//! old key as a retired grant: nothing is queued or started, one audit line keeps both grants,
//! and the old run, still running, runs on to its end; presenting no grant, it is told only that
//! the key is not its own. A wait whose credential comes to name another grant is denied, and the
//! run runs on. A granted run's notices go to its submitting session on the grant's card, also
//! when a restart's reconcile makes them again.

use std::sync::Weak;

use super::admission_tests::{Harness, audit_lines, result_of};
use super::*;
use crate::heavy_queue::identity::{GrantRef, Refused};
use crate::heavy_queue::outbox::NOTICES_DIR;

/// The fake check's reason for a refused grant.
const WHY: &str = "assignment a-ada was given to another session";
/// How long a test waits for the service before it fails.
const PATIENCE: Duration = Duration::from_secs(10);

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
        card: format!("card-{holder}-grant"),
    }
}

/// The harness with `grants` as its grant check, each credential bound to its holder's grant
/// when `granted`, and to none otherwise.
fn start(holders: &[&str], grants: &Arc<FakeGrants>, granted: bool) -> Harness {
    let check = Arc::clone(grants) as Arc<dyn GrantCheck>;
    Harness::start_with_grants(holders, check, |holder| granted.then(|| grant_of(holder)))
}

#[test]
fn a_grant_withdrawn_during_the_facts_read_starts_nothing() {
    let grants = Arc::new(FakeGrants::default());
    let h = start(&["ada"], &grants, true);
    // Both slots busy, so the head is not read before the gate is armed.
    h.slots.state.lock().unwrap().held = [Some("other".into()), Some("other".into())];
    let a = h.submit("ada", "k1");
    let release = h.gate.arm();
    h.slots.state.lock().unwrap().held = [None, None];
    assert_eq!(h.gate.wait_blocked(1), vec!["ada".to_string()]);
    assert!(
        grants.asked().is_empty(),
        "the grant is asked only after the facts read: {:?}",
        grants.asked()
    );
    grants.refuse("a-ada");
    release.release();
    match h.wait("ada", a) {
        Reply::End {
            id,
            state: State::Cancelled,
            code: None,
            reason: Some(reason),
            held: None,
        } if id == a => assert_eq!(reason, format!("{DISPATCH_REFUSED}: {GRANT_NOT_HELD}")),
        other => panic!("the run whose grant was withdrawn was not ended: {other:?}"),
    }
    assert_eq!(grants.asked().len(), 1, "{:?}", grants.asked());
    assert!(h.slots.state.lock().unwrap().takes.is_empty());
    assert_eq!(h.audit_events("dispatch-refused", a), 1);
    assert_eq!(h.audit_events("admitted", a), 0);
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

/// Whether `reply` is the submit reply of run `id` found again by its key.
fn is_dedup_of(reply: &Reply, id: RunId) -> bool {
    matches!(reply, Reply::Submitted { id: found, dedup: true, .. } if *found == id)
}

/// The epoch of run `id`, from the store.
fn epoch_of(h: &Harness, id: RunId) -> String {
    let service = h.service.as_ref().unwrap();
    let meta = service.shared.lock().store.meta(id).unwrap().unwrap();
    meta.epoch.unwrap()
}

/// The notices reply `op` gets.
fn notices_reply(h: &Harness, op: &Op) -> Vec<Record> {
    match h.client().call(op).unwrap() {
        Reply::Notices { records } => records,
        other => panic!("not a notices reply: {other:?}"),
    }
}

/// The notices `holder`'s credential looks at.
fn owed(h: &Harness, holder: &str) -> Vec<Record> {
    let op = Op::Notices {
        credential: h.creds[holder].clone(),
        holder: holder.into(),
    };
    notices_reply(h, &op)
}

/// The notices `holder`'s credential claims.
fn claim(h: &Harness, holder: &str) -> Vec<Record> {
    let op = Op::NoticesClaim {
        credential: h.creds[holder].clone(),
        holder: holder.into(),
    };
    notices_reply(h, &op)
}

/// Each notice's kind, session and card, in order.
fn addresses(records: &[Record]) -> Vec<(EventKind, String, String)> {
    records
        .iter()
        .map(|r| {
            let event = &r.event;
            (event.kind, event.session.clone(), event.card.clone())
        })
        .collect()
}

/// ada's credential sees nothing of run `id`: its wait, result, list, notices, claim and an ack
/// of the run's submitted notice get what a run that is not its own gets.
fn assert_not_shown(h: &Harness, id: RunId) {
    let no_such_run = Reply::Denied {
        reason: NO_SUCH_RUN.into(),
    };
    assert_eq!(h.wait("ada", id), no_such_run);
    assert_eq!(result_of(h, "ada", id), no_such_run);
    let view = h.list_as("ada");
    let rows = [
        &view.running,
        &view.queued,
        &view.lost,
        &view.held,
        &view.finished,
    ];
    assert!(rows.iter().all(|rows| rows.is_empty()), "{view:?}");
    assert!(owed(h, "ada").is_empty());
    assert!(claim(h, "ada").is_empty());
    let event = EventId::of(&epoch_of(h, id), id, EventKind::Submitted);
    let ack = Op::NoticeAck {
        credential: h.creds["ada"].clone(),
        event: event.clone(),
        holder: "ada".into(),
        item: "entry-1".into(),
    };
    assert_eq!(
        h.client().call(&ack).unwrap(),
        Reply::Denied {
            reason: format!("there is no notice {event} for this session"),
        }
    );
}

#[test]
fn a_lost_reply_gets_the_same_run_back_under_the_same_grant_with_one_start() {
    let grants = Arc::new(FakeGrants::default());
    let h = start(&["ada"], &grants, true);
    // Both slots busy, so the run is still queued when the first submit comes again.
    h.slots.state.lock().unwrap().held = [Some("other".into()), Some("other".into())];
    let a = h.submit("ada", "k1");
    // The first reply was lost, so the client sends the same submit again, before and after the
    // run starts.
    let again = h.client().call(&h.submit_op("ada", "k1")).unwrap();
    assert!(is_dedup_of(&again, a), "{again:?}");
    assert!(h.runner.starts().is_empty(), "{:?}", h.runner.starts());
    h.slots.state.lock().unwrap().held = [None, None];
    assert_eq!(h.wait_starts(1), vec![a]);
    let later = h.client().call(&h.submit_op("ada", "k1")).unwrap();
    assert!(is_dedup_of(&later, a), "{later:?}");
    h.runner.finish(a);
    assert!(matches!(
        h.wait("ada", a),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
    assert_eq!(h.runner.starts(), vec![a]);
    assert_eq!(audit_lines(&h, "submitted").len(), 1);
    assert_eq!(audit_lines(&h, "dedup-hit").len(), 2);
}

#[test]
fn a_session_the_assignment_was_given_to_cannot_see_wait_on_or_claim_the_notices_of_the_run() {
    let grants = Arc::new(FakeGrants::default());
    let mut h = start(&["ada"], &grants, true);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let first = h.creds["ada"].clone();
    // The assignment is given to another session, at the next generation.
    let mut moved = grant_of("ada");
    moved.assignee = "ada-other".into();
    moved.generation = 2;
    let other = h.issue_granted("ada-other", "ada", moved);
    h.creds.insert("ada".into(), other);
    assert_not_shown(&h, a);
    // The same key names a run the new session did not submit, so nothing more starts.
    let reply = h.client().call(&h.submit_op("ada", "k1")).unwrap();
    assert!(
        matches!(&reply, Reply::Denied { reason } if reason.contains("did not submit")),
        "{reply:?}"
    );
    // The same session, presenting a grant of another assignment, sees nothing of it either.
    let mut elsewhere = grant_of("ada");
    elsewhere.assignment_id = "a-other".into();
    let elsewhere = h.issue_granted("ada-requester", "ada", elsewhere);
    h.creds.insert("ada".into(), elsewhere);
    assert_not_shown(&h, a);

    // The run and its notices stay its own session's.
    h.creds.insert("ada".into(), first);
    let notices = owed(&h, "ada");
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(
        matches!(notices[0].delivery, Delivery::Pending { .. }),
        "{notices:?}"
    );
    assert!(h.runner.is_live(a));
    h.runner.finish(a);
    assert!(matches!(
        h.wait("ada", a),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
    assert_eq!(h.runner.starts(), vec![a]);
}

#[test]
fn a_session_given_its_assignment_back_is_refused_the_old_key_and_the_old_run_runs_on() {
    let grants = Arc::new(FakeGrants::default());
    let mut h = start(&["ada"], &grants, true);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let first = h.creds["ada"].clone();
    // The assignment comes back to the first session, at a new generation.
    let mut back = grant_of("ada");
    back.generation = 3;
    let again = h.issue_granted("ada-requester", "ada", back);
    h.creds.insert("ada".into(), again);
    let reply = h.client().call(&h.submit_op("ada", "k1")).unwrap();
    assert_eq!(
        reply,
        Reply::Denied {
            reason: RETIRED_GRANT.into(),
        }
    );
    let denied: Vec<Value> = audit_lines(&h, "denied")
        .into_iter()
        .filter(|line| line["reason"] == RETIRED_GRANT)
        .collect();
    assert_eq!(denied.len(), 1, "{denied:?}");
    let detail = denied[0]["detail"].as_str().unwrap();
    for generation in [r#""generation":1"#, r#""generation":3"#] {
        assert!(detail.contains(generation), "{detail}");
    }
    // Presenting no grant, the same session is told only that the key is not its own.
    let ungranted = h.issue("ada-requester", "ada");
    let back = h.creds.insert("ada".into(), ungranted).unwrap();
    let reply = h.client().call(&h.submit_op("ada", "k1")).unwrap();
    assert!(
        matches!(&reply, Reply::Denied { reason } if reason.contains("did not submit")),
        "{reply:?}"
    );
    h.creds.insert("ada".into(), back);
    // Nothing was queued or started.
    assert_eq!(audit_lines(&h, "submitted").len(), 1);
    assert_eq!(audit_lines(&h, "queued").len(), 1);
    assert_eq!(h.runner.starts(), vec![a]);
    assert_not_shown(&h, a);

    // The retired grant stops nothing: the run goes on to its end, and its result is still not
    // shown to the new generation.
    assert!(h.runner.is_live(a));
    h.runner.finish(a);
    assert_eq!(
        result_of(&h, "ada", a),
        Reply::Denied {
            reason: NO_SUCH_RUN.into(),
        }
    );
    h.creds.insert("ada".into(), first);
    assert!(matches!(
        h.wait("ada", a),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
    assert_eq!(h.runner.starts(), vec![a]);
}

#[test]
fn a_wait_whose_credential_comes_to_name_another_grant_is_denied_and_the_run_runs_on() {
    let grants = Arc::new(FakeGrants::default());
    let h = start(&["ada"], &grants, true);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let credential = h.creds["ada"].clone();
    let waiter = {
        let mut client = h.client();
        let credential = credential.clone();
        thread::spawn(move || {
            client
                .wait(&credential, a, Some(PATIENCE.as_secs()), |_| {})
                .unwrap()
        })
    };
    let deadline = Instant::now() + PATIENCE;
    while h.list().waiters < 1 {
        assert!(Instant::now() < deadline, "the waiter never registered");
        thread::sleep(Duration::from_millis(10));
    }

    // The issuer now binds the waiting credential to the assignment's next generation.
    let mut next = grant_of("ada");
    next.generation = 2;
    h.rebind(&credential, next);
    assert!(h.runner.is_live(a));
    h.runner.finish(a);
    let reason = "the credential now names another grant";
    assert_eq!(
        waiter.join().unwrap(),
        Reply::Denied {
            reason: reason.into(),
        }
    );
    let refused = audit_lines(&h, "identity-refused");
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(refused[0]["reason"], reason);
    assert_eq!(h.runner.starts(), vec![a]);
}

#[test]
fn a_granted_runs_notices_go_to_its_session_on_the_grants_card_also_after_a_restart() {
    let grants = Arc::new(FakeGrants::default());
    let mut h = start(&["ada"], &grants, true);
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
    let card = grant_of("ada").card;
    let to = |kind| (kind, "ada-requester".to_string(), card.clone());
    let expected = vec![to(EventKind::Submitted), to(EventKind::Ended)];
    assert_eq!(addresses(&owed(&h, "ada")), expected);

    // A restart whose reconcile finds the notices missing makes them again, to the same card.
    let notices = h.config.state_dir.join(NOTICES_DIR);
    let file = notices.join(format!("{}-{a}.json", epoch_of(&h, a)));
    h.service.take().unwrap().stop();
    fs::remove_file(&file).unwrap();
    h.serve();
    assert_eq!(addresses(&owed(&h, "ada")), expected);
    assert_eq!(addresses(&claim(&h, "ada")), expected);
    let stored: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    for event in stored["events"].as_array().unwrap() {
        assert_eq!(event["event"]["session"], "ada-requester", "{stored}");
        assert_eq!(event["event"]["card"], card.as_str(), "{stored}");
    }
}
