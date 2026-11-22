//! The operator console's reconcile, driven through its input seam as a terminal would drive it:
//! a held slot of each recoverable kind (a runner never invoked, a runner that completed but whose
//! release failed) is freed and admits the next job; an uncertain end stays held and the refusal
//! says why; a reconcile cut off between freeing the lock and recording it is finished by the next
//! one with no second release; a release whose record failed is recorded by a later reconcile that
//! leaves a replacement lock on the slot untouched; an unparsable run id is audited and changes
//! nothing; an input that is not a terminal turns the console off; and a read that fails at a
//! terminal ends the console with that error.

use std::io::Cursor;

use super::admission_tests::{Harness, heard_of, held_ids};
use super::*;
use crate::heavy_queue::store::{FailWrite, WriteStep};

/// A claim of another run in the second slot, so the next job can only take the reconciled one.
pub(super) const OTHER: &str = "other run=r99 pid=1";
/// What the store's planted write failure says, the cause of a failed admission.
const CAUSE: &str = "test write failure";

/// What the console wrote for `lines`, fed to it as a terminal's input.
pub(super) fn console(h: &Harness, lines: &str) -> String {
    console_on(h, lines, true)
}

fn console_on(h: &Harness, lines: &str, terminal: bool) -> String {
    let mut out = Vec::new();
    h.service
        .as_ref()
        .unwrap()
        .console(Cursor::new(lines.as_bytes().to_vec()), &mut out, terminal)
        .unwrap();
    String::from_utf8(out).unwrap()
}

/// Where the input stood when the service was told to stop, with what the console wrote.
fn stopped_at(h: &Harness, lines: &str, terminal: bool) -> (u64, String) {
    let mut input = Cursor::new(lines.as_bytes().to_vec());
    let mut out = Vec::new();
    h.service
        .as_ref()
        .unwrap()
        .until_stopped(&mut input, &mut out, terminal)
        .unwrap();
    (input.position(), String::from_utf8(out).unwrap())
}

/// A reconcile of `id`, confirmed by typing the id again.
pub(super) fn reconcile(h: &Harness, id: RunId) -> String {
    console(h, &format!("reconcile {id}\n{id}\n"))
}

pub(super) fn events(h: &Harness, event: &str) -> Vec<Value> {
    let text = fs::read_to_string(h.config.state_dir.join(AUDIT_FILE)).unwrap_or_default();
    text.lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|line| line["event"] == event)
        .collect()
}

/// The outcome of each reconcile of `id`, in order.
pub(super) fn outcomes(h: &Harness, id: RunId) -> Vec<String> {
    events(h, "reconcile-outcome")
        .into_iter()
        .filter(|line| line["id"] == id.to_string())
        .map(|line| line["outcome"].as_str().unwrap().to_string())
        .collect()
}

pub(super) fn meta(h: &Harness, id: RunId) -> Meta {
    let service = h.service.as_ref().unwrap();
    service.shared.lock().store.meta(id).unwrap().unwrap()
}

pub(super) fn take_line(h: &Harness, n: usize) -> String {
    h.slots.state.lock().unwrap().takes[n].1.clone()
}

/// Ada's run started in slot 0, then ended with its work affirmed gone while its release failed;
/// slot 1 carries another claim. Returns the run and its lock line.
fn completed_but_unreleased(h: &Harness) -> (RunId, String) {
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let line = take_line(h, 0);
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.fail_release_once = true;
        slots.held[1] = Some(OTHER.into());
    }
    h.runner.finish(a);
    assert!(
        matches!(
            h.wait("ada", a),
            Reply::End {
                state: State::Ok,
                ..
            }
        ),
        "the run ends ok for its client"
    );
    assert_eq!(
        held_ids(&h.list()),
        vec![a],
        "the failed release keeps the claim"
    );
    match meta(h, a).evidence {
        Some(SlotEvidence::RunnerCompleted { lock_line, .. }) => assert_eq!(lock_line, line),
        other => panic!("no completion proof was recorded: {other:?}"),
    }
    (a, line)
}

#[test]
fn a_slot_whose_runner_was_never_invoked_is_reconciled_and_admits_the_next_job() {
    let h = Harness::start(&["ada", "bo"]);
    // The admission fails after the slot was taken, before the runner is called.
    h.fail_next_write(FailWrite {
        into: State::Spawning,
        lock_line: false,
        step: WriteStep::Meta,
    });
    let a = h.submit("ada", "k1");
    assert!(matches!(
        h.wait("ada", a),
        Reply::End {
            state: State::Cancelled,
            ..
        }
    ));
    let a_line = take_line(&h, 0);
    match meta(&h, a).evidence {
        // The operator's proof keeps the admission's own cause; no requester view reads it.
        Some(SlotEvidence::RunnerNotInvoked { lock_line, why, .. }) => {
            assert_eq!(lock_line, a_line);
            assert!(why.contains(CAUSE), "{why}");
        }
        other => panic!("no proof that the runner was never invoked: {other:?}"),
    }
    h.slots.state.lock().unwrap().held[1] = Some(OTHER.into());
    let b = h.submit("bo", "k1");
    assert!(h.runner.starts().is_empty(), "both slots are claimed");

    for shown in heard_of(&h, "ada", a) {
        assert!(!shown.contains(CAUSE), "{shown}");
    }

    let held = console(&h, "held\n");
    assert!(held.contains("the runner was never invoked"), "{held}");
    assert!(held.contains(CAUSE), "{held}");
    assert!(held.contains("reconcile: may free its lock"), "{held}");

    // Another id typed at the confirmation changes nothing.
    let unconfirmed = console(&h, &format!("reconcile {a}\nr999\n"));
    assert!(
        unconfirmed.contains("not confirmed; nothing changed"),
        "{unconfirmed}"
    );
    assert!(h.slots.state.lock().unwrap().releases.is_empty());

    let out = reconcile(&h, a);
    assert!(
        out.contains(&format!("{a}: released its lock and recorded it free")),
        "{out}"
    );
    assert_eq!(
        h.wait_starts(1),
        vec![b],
        "the freed slot admits the next job"
    );
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.releases, vec![a_line.clone()]);
        assert_eq!(
            slots.held[1].as_deref(),
            Some(OTHER),
            "another claim is untouched"
        );
    }
    assert!(held_ids(&h.list()).is_empty());
    // The unconfirmed attempt is audited in full too.
    assert_eq!(h.audit_events("reconcile-intent", a), 2);
    assert_eq!(h.audit_events("reconcile-evidence", a), 2);
    assert_eq!(outcomes(&h, a), vec!["not-confirmed", "released"]);

    h.runner.finish(b);
    assert!(matches!(
        h.wait("bo", b),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
}

#[test]
fn a_slot_whose_runner_completed_but_whose_release_failed_is_reconciled_and_admits_the_next_job() {
    let h = Harness::start(&["ada", "bo"]);
    let (a, a_line) = completed_but_unreleased(&h);
    let b = h.submit("bo", "k1");
    assert_eq!(h.runner.starts(), vec![a], "both slots are claimed");

    let out = reconcile(&h, a);
    assert!(
        out.contains(&format!("{a}: released its lock and recorded it free")),
        "{out}"
    );
    assert_eq!(
        h.wait_starts(2),
        vec![a, b],
        "the freed slot admits the next job"
    );
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.releases, vec![a_line.clone()]);
        assert_eq!(slots.held[1].as_deref(), Some(OTHER));
    }
    assert!(held_ids(&h.list()).is_empty());
    assert_eq!(outcomes(&h, a), vec!["released"]);
    h.runner.finish(b);
}

#[test]
fn an_uncertain_end_stays_held_and_the_refusal_says_why() {
    let h = Harness::start(&["ada"]);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let a_line = take_line(&h, 0);
    h.runner
        .finish_held(a, "the run's process group may still be alive");
    assert!(matches!(h.wait("ada", a), Reply::End { .. }));

    let out = reconcile(&h, a);
    assert!(out.contains("refused, nothing changed"), "{out}");
    assert!(out.contains("no proof is recorded"), "{out}");
    assert!(
        out.contains("the run's process group may still be alive"),
        "{out}"
    );
    let held = console(&h, "held\n");
    assert!(held.contains("evidence: none recorded"), "{held}");
    assert!(held.contains("reconcile: refused: no proof"), "{held}");
    // There is no force.
    let forced = console(&h, &format!("reconcile {a} --force\n{a}\n"));
    assert!(forced.contains("unknown command"), "{forced}");

    let slots = h.slots.state.lock().unwrap();
    assert!(slots.releases.is_empty(), "{:?}", slots.releases);
    assert_eq!(slots.held[0].as_deref(), Some(a_line.as_str()));
    drop(slots);
    assert_eq!(held_ids(&h.list()), vec![a]);
    assert!(meta(&h, a).lock_released_at.is_none());
    assert_eq!(h.audit_events("reconcile-intent", a), 1);
    assert_eq!(h.audit_events("reconcile-evidence", a), 1);
    assert_eq!(outcomes(&h, a), vec!["refused"]);
}

#[test]
fn a_reconcile_cut_off_before_its_record_is_finished_on_retry_without_a_second_release() {
    let mut h = Harness::start(&["ada", "bo"]);
    let (a, a_line) = completed_but_unreleased(&h);

    h.fail_next_mark_released();
    let first = reconcile(&h, a);
    assert!(
        first.contains("was released, but recording its release failed"),
        "{first}"
    );
    assert!(first.contains(&format!("reconcile {a} again")), "{first}");
    assert_eq!(h.slots.state.lock().unwrap().releases, vec![a_line.clone()]);
    assert_eq!(
        held_ids(&h.list()),
        vec![a],
        "the claim stays until its release is recorded"
    );

    // The proof is durable: a restart in between changes nothing about the retry.
    h.restart();
    let second = reconcile(&h, a);
    assert!(
        second.contains("no longer carried the run's line; recorded free"),
        "{second}"
    );
    let third = reconcile(&h, a);
    assert!(third.contains("already recorded free"), "{third}");

    let slots = h.slots.state.lock().unwrap();
    assert_eq!(slots.releases, vec![a_line], "released once");
    assert_eq!(slots.held[1].as_deref(), Some(OTHER));
    drop(slots);
    assert!(held_ids(&h.list()).is_empty());
    assert_eq!(
        outcomes(&h, a),
        vec!["release-unrecorded", "released", "already-released"]
    );
}

#[test]
fn an_input_that_is_not_a_terminal_turns_the_console_off() {
    let h = Harness::start(&["ada"]);
    h.fail_next_write(FailWrite {
        into: State::Spawning,
        lock_line: false,
        step: WriteStep::Meta,
    });
    let a = h.submit("ada", "k1");
    assert!(matches!(h.wait("ada", a), Reply::End { .. }));

    let out = console_on(&h, &format!("reconcile {a}\n{a}\n"), false);
    assert!(out.is_empty(), "{out}");
    let off = events(&h, "console-off");
    assert_eq!(off.len(), 1, "{off:?}");
    assert!(
        off[0]["reason"]
            .as_str()
            .is_some_and(|why| why.contains("not a terminal")),
        "{off:?}"
    );
    assert!(events(&h, "console-on").is_empty());
    assert_eq!(h.audit_events("reconcile-intent", a), 0);
    assert!(h.slots.state.lock().unwrap().releases.is_empty());
    assert_eq!(held_ids(&h.list()), vec![a]);
}

#[test]
fn a_release_whose_record_failed_is_recorded_on_retry_and_a_replacement_lock_is_untouched() {
    /// Another run's claim, placed on the slot the run freed.
    const REPLACEMENT: &str = "bo run=r98 pid=2";
    let h = Harness::start(&["ada", "bo"]);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let a_line = take_line(&h, 0);
    h.slots.state.lock().unwrap().held[1] = Some(OTHER.into());
    // The runner affirms the end and the lock is released, but recording the release fails.
    h.fail_next_mark_released();
    h.runner.finish(a);
    assert!(matches!(
        h.wait("ada", a),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
    {
        let mut slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.releases, vec![a_line.clone()]);
        assert!(slots.held[0].is_none(), "{:?}", slots.held);
        slots.held[0] = Some(REPLACEMENT.into());
    }
    assert_eq!(
        held_ids(&h.list()),
        vec![a],
        "the claim stays until its release is recorded"
    );
    let recorded = meta(&h, a);
    assert!(recorded.lock_released_at.is_none());
    match recorded.evidence {
        Some(SlotEvidence::RunnerCompleted { lock_line, .. }) => assert_eq!(lock_line, a_line),
        other => panic!("no completion proof was recorded: {other:?}"),
    }

    let out = reconcile(&h, a);
    assert!(
        out.contains(&format!(
            "{a}: its lock no longer carried the run's line; recorded free"
        )),
        "{out}"
    );
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(
            slots.held[0].as_deref(),
            Some(REPLACEMENT),
            "the replacement lock is untouched"
        );
        assert_eq!(slots.held[1].as_deref(), Some(OTHER));
        assert_eq!(slots.releases, vec![a_line.clone()], "released once");
    }
    assert!(meta(&h, a).lock_released_at.is_some());
    assert!(held_ids(&h.list()).is_empty());

    assert_eq!(h.audit_events("reconcile-intent", a), 1);
    let evidence: Vec<Value> = events(&h, "reconcile-evidence")
        .into_iter()
        .filter(|line| line["id"] == a.to_string())
        .collect();
    assert_eq!(evidence.len(), 1, "{evidence:?}");
    assert_eq!(evidence[0]["lock_line"], a_line.as_str(), "{evidence:?}");
    let outcome: Vec<Value> = events(&h, "reconcile-outcome")
        .into_iter()
        .filter(|line| line["id"] == a.to_string())
        .collect();
    assert_eq!(outcome.len(), 1, "{outcome:?}");
    assert_eq!(outcome[0]["outcome"], "released", "{outcome:?}");
    assert_eq!(outcome[0]["freed_now"], false, "{outcome:?}");
}

/// An input whose every read fails, as a terminal that went away can.
struct FailingInput;

impl Read for FailingInput {
    fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other("the terminal went away"))
    }
}

#[test]
fn a_read_error_at_a_terminal_ends_the_console_with_that_error() {
    let h = Harness::start(&["ada"]);
    let mut out = Vec::new();
    let service = h.service.as_ref().unwrap();
    let ended = service.until_stopped(BufReader::new(FailingInput), &mut out, true);
    let e = ended.expect_err("a read error is an error");
    assert!(e.to_string().contains("the terminal went away"), "{e}");
    let off = events(&h, "console-off");
    assert_eq!(off.len(), 1, "{off:?}");
    assert!(
        off[0]["reason"]
            .as_str()
            .is_some_and(|why| why.starts_with("reading the input failed")),
        "{off:?}"
    );
}

#[test]
fn quit_at_a_terminal_stops_the_service_with_no_further_read() {
    let h = Harness::start(&["ada"]);
    let (read, out) = stopped_at(&h, "quit\nheld\n", true);
    assert_eq!(read, 5, "nothing after quit was read");
    assert!(!out.contains("scheduler:"), "held never ran: {out}");
    let off = events(&h, "console-off");
    assert_eq!(off.len(), 1, "{off:?}");
    assert_eq!(off[0]["reason"], "the operator quit", "{off:?}");
}

#[test]
fn an_input_that_is_not_a_terminal_stops_the_service_only_at_its_end() {
    let h = Harness::start(&["ada"]);
    let lines = "quit\nheld\n";
    let (read, out) = stopped_at(&h, lines, false);
    assert_eq!(
        read,
        u64::try_from(lines.len()).unwrap(),
        "the input was read to its end"
    );
    assert!(out.is_empty(), "no console ran: {out}");
    assert!(events(&h, "console-on").is_empty());
}

#[test]
fn an_unparsable_run_id_is_audited_and_changes_nothing() {
    let h = Harness::start(&["ada"]);
    h.fail_next_write(FailWrite {
        into: State::Spawning,
        lock_line: false,
        step: WriteStep::Meta,
    });
    let a = h.submit("ada", "k1");
    assert!(matches!(h.wait("ada", a), Reply::End { .. }));

    let out = console(&h, "reconcile bogus\n");
    assert!(out.contains("\"bogus\" is not a run id"), "{out}");
    for event in [
        "reconcile-intent",
        "reconcile-evidence",
        "reconcile-outcome",
    ] {
        let lines = events(&h, event);
        assert_eq!(lines.len(), 1, "{event}: {lines:?}");
        assert!(lines[0]["id"].is_null(), "{event}: {lines:?}");
        assert_eq!(lines[0]["input"], "bogus", "{event}: {lines:?}");
    }
    assert_eq!(
        events(&h, "reconcile-outcome")[0]["outcome"],
        "not-a-run-id"
    );
    // No confirmation was asked, so the intent records none.
    assert!(events(&h, "reconcile-intent")[0]["confirmed"].is_null());

    // A long input is kept only to its first 64 characters.
    let long = "x".repeat(200);
    console(&h, &format!("reconcile {long}\n"));
    for event in [
        "reconcile-intent",
        "reconcile-evidence",
        "reconcile-outcome",
    ] {
        let lines = events(&h, event);
        assert_eq!(lines.len(), 2, "{event}: {lines:?}");
        assert_eq!(lines[1]["input"], "x".repeat(64), "{event}: {lines:?}");
    }
    assert!(h.slots.state.lock().unwrap().releases.is_empty());
    assert_eq!(held_ids(&h.list()), vec![a]);
}
