//! The operator console's reconcile, driven through its input seam as a terminal would drive it:
//! a held slot of each recoverable kind (a runner never invoked, a runner that completed but whose
//! release failed) is freed and admits the next job; an uncertain end stays held and the refusal
//! says why; a reconcile cut off between freeing the lock and recording it is finished by the next
//! one with no second release; a release whose record failed is recorded by a later reconcile that
//! leaves a replacement lock on the slot untouched; an unparsable run id is audited and changes
//! nothing; an input that is not a terminal turns the console off; and a read that fails at a
//! terminal ends the console with that error.
//!
//! An ended run kept with no proof is refused by the plain form, which names the attested form,
//! and is freed by the attested form on the operator's word, audited with the held reason it
//! overrode: once its recorded child and group are gone, with no spawn recorded, or, for a claim
//! that names no lock line, by a search that finds none. The attested form refuses while the
//! recorded child or group still runs, and while a lock folder with no holder file stands, naming
//! that folder; once a person removed it, the same command frees the record.
//!
//! A run kept for `no-eof`, with the read end of its held pipe kept, is refused by the plain form
//! while its child lives, while its group lists a member, or while a process outside its group
//! holds its output file, and freed by the plain form on its output's and its pipe's proof once
//! that process ends; with no identity file beside its output, the plain form refuses and the
//! attested form frees it.
//!
//! A run kept for its group whose group number a new process took is refused by the plain form,
//! which names the attested form, and is freed by the attested form on the operator's word. While
//! its leader lives, or its leader is gone but its group lists members, the attested form refuses;
//! once its group lists empty, it sends the operator back to the plain form.
//!
//! A claim with no slot stays ordinary when its holder left the config, and the attested form
//! frees it. An operator job's kept record is refused by both forms, which name `clear-job`; a
//! job's run found admitting after its operator left the config started nothing and is freed by
//! a search of the slot locks.

use std::io::Cursor;

use super::admission_tests::{Harness, OutputProbe, closed_pipe, heard_of, held_ids, kept_pipes};
use super::console::OUTPUT_HELD;
use super::leftover_tick_tests::{OutputHolder, child_lives};
use super::lock_slots_tests::{refuse_remove_dir, start_with, write_half_then_fail};
use super::operator_job_tests::{exits_3, harness, job_run_left_in};
use super::*;
use crate::heavy_queue::command_runner::{KeptPipe, OUTPUT_ID_MISSING};
use crate::heavy_queue::fixture_runner as fixture;
use crate::heavy_queue::lock_slots::GateClock;
use crate::heavy_queue::operator_job::{DEFAULT_HELD_LIMIT_SECS, Group, Held, request_hash};
use crate::heavy_queue::store::{FailWrite, WriteStep};
use crate::heavy_run::{HOLDER_FILE, LOCK_DIRS, LockOps};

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
    // A reconcile has no force.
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
fn quit_at_a_terminal_drains_and_the_console_reads_on_to_its_inputs_end() {
    let h = Harness::start(&["ada"]);
    let lines = "quit\nheld\n";
    let (read, out) = stopped_at(&h, lines, true);
    assert_eq!(
        read,
        u64::try_from(lines.len()).unwrap(),
        "the console read on after quit"
    );
    assert!(out.contains("scheduler:"), "held ran after quit: {out}");
    let off = events(&h, "console-off");
    assert_eq!(off.len(), 1, "{off:?}");
    assert_eq!(off[0]["reason"], "the input ended", "{off:?}");
    let drained = events(&h, "quit-drain");
    assert_eq!(drained.len(), 1, "{drained:?}");
    assert_eq!(drained[0]["reason"], "the operator quit", "{drained:?}");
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

/// The child the runner records for ada's run, in its own process group.
const PID: i32 = 4242;
const PGID: i32 = 4242;
const START: u64 = 1_800_000_000_000_000;

/// `reconcile <id> attest` at the console, confirmed by typing the id again.
fn attest(h: &Harness, id: RunId) -> String {
    console(h, &format!("reconcile {id} attest\n{id}\n"))
}

/// The last `event` line of run `id`.
fn last_of(h: &Harness, event: &str, id: RunId) -> Value {
    events(h, event)
        .into_iter()
        .rfind(|line| line["id"] == id.to_string())
        .unwrap_or_else(|| panic!("no {event} line of {id}"))
}

/// Ada's run started in slot 0 with its child recorded, slot 1 carries another claim, and the run
/// ended under the live service with its slot kept for `why`. Returns the run and its lock line.
fn ended_held(h: &Harness, why: &str) -> (RunId, String) {
    ended_held_keeping(h, why, None)
}

/// [`ended_held`], with `pipe` kept as the read end of the run's held pipe before its end, as the
/// command runner hands it over for a run it ends kept for `no-eof`.
fn ended_held_keeping(h: &Harness, why: &str, pipe: Option<KeptPipe>) -> (RunId, String) {
    *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    h.slots.state.lock().unwrap().whole_lines = true;
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let line = take_line(h, 0);
    h.slots.state.lock().unwrap().held[1] = Some(OTHER.into());
    if let Some(pipe) = pipe {
        h.runner.keep_pipe(a, pipe);
    }
    h.runner.finish_held(a, why);
    assert!(matches!(h.wait("ada", a), Reply::End { .. }));
    let recorded = meta(h, a);
    assert_eq!(recorded.held.as_deref(), Some(why), "{recorded:?}");
    assert!(recorded.evidence.is_none(), "{recorded:?}");
    (a, line)
}

/// The plain reconcile of run `id`, kept with no proof, refuses and names the attested form.
fn plain_names_attest(h: &Harness, id: RunId) {
    let out = reconcile(h, id);
    assert!(out.contains("refused, nothing changed"), "{out}");
    assert!(out.contains("no proof is recorded"), "{out}");
    assert!(
        out.contains(&format!(
            "type reconcile {id} attest to free it on your word"
        )),
        "{out}"
    );
}

#[test]
fn an_ended_run_kept_with_no_proof_is_freed_on_the_operators_word_once_its_child_is_gone() {
    let h = Harness::start(&["ada", "bo"]);
    let (a, a_line) = ended_held(&h, fixture::WATCH_UNCERTAIN);
    let b = h.submit("bo", "k1");
    assert_eq!(h.runner.starts(), vec![a], "both slots are claimed");

    plain_names_attest(&h, a);
    let held = console(&h, "held\n");
    assert!(
        held.contains(&format!("frees it: reconcile {a} attest, on your word")),
        "{held}"
    );
    assert!(h.slots.state.lock().unwrap().releases.is_empty());

    let out = attest(&h, a);
    assert!(
        out.contains(&format!(
            "{a}: released its lock and recorded it free on your word"
        )),
        "{out}"
    );
    assert_eq!(
        h.wait_starts(2),
        vec![a, b],
        "the freed slot admits the next"
    );
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.releases, vec![a_line]);
        assert_eq!(slots.held[1].as_deref(), Some(OTHER), "another claim stays");
    }
    assert!(meta(&h, a).lock_released_at.is_some());
    assert_eq!(outcomes(&h, a), vec!["refused", "released"]);
    assert_eq!(last_of(&h, "reconcile-intent", a)["attest"], true);
    let outcome = last_of(&h, "reconcile-outcome", a);
    assert_eq!(outcome["attested"], true, "{outcome}");
    let evidence = &last_of(&h, "reconcile-evidence", a)["evidence"];
    assert_eq!(evidence["kind"], "attested", "{evidence}");
    assert_eq!(evidence["overrode"], fixture::WATCH_UNCERTAIN, "{evidence}");
    assert_eq!(evidence["child_pid"], PID, "{evidence}");
    assert_eq!(evidence["group_empty"], true, "{evidence}");
    assert!(evidence["pid_start_now"].is_null(), "{evidence}");
    h.runner.finish(b);
}

#[test]
fn a_plain_reconcile_of_a_run_held_as_no_eof_refuses_while_its_output_is_held_and_frees_after() {
    let h = Harness::start(&["ada", "bo"]);
    h.processes.state.lock().unwrap().outputs = OutputProbe::Real;
    let (a, a_line) = ended_held_keeping(&h, fixture::NO_EOF, Some(closed_pipe()));
    // The child still lives.
    child_lives(&h);
    let out = reconcile(&h, a);
    assert!(out.contains("refused, nothing changed"), "{out}");
    assert!(out.contains("still lives"), "{out}");
    // The child is gone, but its group still lists a member.
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.starts.clear();
        procs.groups.insert(PGID, vec![PID + 1]);
    }
    let out = reconcile(&h, a);
    assert!(
        out.contains(&format!("process group {PGID} still lists members")),
        "{out}"
    );
    h.processes.state.lock().unwrap().groups.clear();
    // The child is gone and its group lists empty; a process that left the group holds the output.
    let output = h
        .service
        .as_ref()
        .unwrap()
        .shared
        .lock()
        .store
        .output_path(a);
    let holder = OutputHolder::start(&output);
    let out = reconcile(&h, a);
    assert!(out.contains("refused, nothing changed"), "{out}");
    assert!(out.contains(OUTPUT_HELD), "{out}");
    assert!(
        out.contains(&format!("then type reconcile {a} attest")),
        "{out}"
    );
    assert!(h.slots.state.lock().unwrap().releases.is_empty());
    assert!(meta(&h, a).lock_released_at.is_none());

    drop(holder);
    let out = reconcile(&h, a);
    assert!(
        out.contains(&format!("{a}: released its lock and recorded it free")),
        "{out}"
    );
    assert_eq!(h.slots.state.lock().unwrap().releases, vec![a_line]);
    assert!(meta(&h, a).lock_released_at.is_some());
    assert_eq!(
        outcomes(&h, a),
        vec!["refused", "refused", "refused", "released"]
    );
    let outcome = last_of(&h, "reconcile-outcome", a);
    assert_eq!(outcome["attested"], false, "{outcome}");
    let evidence = &last_of(&h, "reconcile-evidence", a)["evidence"];
    assert_eq!(evidence["kind"], "held-output-free", "{evidence}");
    assert_eq!(evidence["held"], fixture::NO_EOF, "{evidence}");
    assert_eq!(evidence["child_pid"], PID, "{evidence}");
    assert!(evidence["pid_start_now"].is_null(), "{evidence}");
    assert_eq!(evidence["group_empty"], true, "{evidence}");
    assert_eq!(evidence["output_free"], true, "{evidence}");
    assert_eq!(evidence["pipe_eof"], true, "{evidence}");
}

#[test]
fn a_run_held_as_no_eof_with_no_identity_file_is_refused_by_the_plain_form_and_attest_frees() {
    let h = Harness::start(&["ada", "bo"]);
    h.processes.state.lock().unwrap().outputs = OutputProbe::Real;
    let (a, a_line) = ended_held_keeping(&h, fixture::NO_EOF, Some(closed_pipe()));
    // The child and its group are gone; no identity file stands beside the output.
    let output = h
        .service
        .as_ref()
        .unwrap()
        .shared
        .lock()
        .store
        .output_path(a);
    fs::write(&output, "").unwrap();
    let _ = fs::remove_file(crate::heavy_queue::store::output_id_path(&output));
    let out = reconcile(&h, a);
    assert!(out.contains("refused, nothing changed"), "{out}");
    assert!(out.contains(OUTPUT_ID_MISSING), "{out}");
    assert!(h.slots.state.lock().unwrap().releases.is_empty());

    let out = attest(&h, a);
    assert!(
        out.contains(&format!("{a}: released its lock and recorded it free")),
        "{out}"
    );
    assert_eq!(h.slots.state.lock().unwrap().releases, vec![a_line]);
    assert_eq!(outcomes(&h, a), vec!["refused", "released"]);
    let evidence = &last_of(&h, "reconcile-evidence", a)["evidence"];
    assert_eq!(evidence["kind"], "attested", "{evidence}");
    assert_eq!(evidence["overrode"], fixture::NO_EOF, "{evidence}");
    assert!(
        kept_pipes(&h).is_empty(),
        "the attested free drops the kept pipe"
    );
}

#[test]
fn an_end_that_keeps_no_no_eof_claim_drops_the_pipe_it_was_handed() {
    let h = Harness::start(&["ada", "bo"]);
    let (a, _) = ended_held_keeping(&h, fixture::GROUP_LIVE, Some(closed_pipe()));
    assert!(
        kept_pipes(&h).is_empty(),
        "{a}: a group-live end keeps no pipe"
    );
}

#[test]
fn an_attested_reconcile_refuses_while_the_ended_runs_child_or_group_still_runs() {
    let h = Harness::start(&["ada", "bo"]);
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.groups.insert(PGID, vec![PID]);
        procs.starts.insert(PID, START);
    }
    let (a, a_line) = ended_held(&h, fixture::NOT_EXITED);

    let out = attest(&h, a);
    assert!(out.contains("refused, nothing changed"), "{out}");
    assert!(
        out.contains(&format!(
            "pid {PID} with its recorded start time, still runs"
        )),
        "{out}"
    );
    assert!(out.contains("a kill by hand comes first"), "{out}");

    // The child is gone, but its group still lists a member.
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.starts.clear();
        procs.groups.insert(PGID, vec![PID + 1]);
    }
    let out = attest(&h, a);
    assert!(
        out.contains(&format!("process group {PGID} still lists members")),
        "{out}"
    );
    assert!(out.contains("a kill by hand comes first"), "{out}");
    // A group that cannot be read whole refuses too.
    h.processes.state.lock().unwrap().unreadable.push(PGID);
    let out = attest(&h, a);
    assert!(
        out.contains(&format!("process group {PGID} cannot be read whole")),
        "{out}"
    );
    h.processes.state.lock().unwrap().unreadable.clear();
    let held = console(&h, "held\n");
    assert!(
        held.contains(&format!(
            "frees it: no command now: reconcile {a} attest refuses: process group {PGID}"
        )),
        "{held}"
    );
    {
        let slots = h.slots.state.lock().unwrap();
        assert!(slots.releases.is_empty(), "{:?}", slots.releases);
        assert_eq!(slots.held[0].as_deref(), Some(a_line.as_str()));
    }
    assert!(meta(&h, a).lock_released_at.is_none());
    assert_eq!(outcomes(&h, a), vec!["refused", "refused", "refused"]);
}

#[test]
fn an_ended_run_whose_spawn_was_never_recorded_is_freed_on_the_operators_word() {
    let h = Harness::start(&["ada", "bo"]);
    h.slots.state.lock().unwrap().whole_lines = true;
    h.runner
        .fail_next_start(StartError::Uncertain("the spawn may have run".into()));
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    assert!(matches!(h.wait("ada", a), Reply::End { .. }));
    let a_line = take_line(&h, 0);
    let recorded = meta(&h, a);
    assert!(recorded.child_pid.is_none(), "{recorded:?}");
    assert!(
        recorded.held.is_some() && recorded.lock_open(),
        "{recorded:?}"
    );

    plain_names_attest(&h, a);
    let out = attest(&h, a);
    assert!(
        out.contains(&format!(
            "{a}: released its lock and recorded it free on your word"
        )),
        "{out}"
    );
    assert_eq!(h.slots.state.lock().unwrap().releases, vec![a_line]);
    let evidence = &last_of(&h, "reconcile-evidence", a)["evidence"];
    assert_eq!(
        evidence["overrode"],
        recorded.held.unwrap().as_str(),
        "{evidence}"
    );
    assert!(evidence["child_pid"].is_null(), "{evidence}");
    assert!(evidence["group_empty"].is_null(), "{evidence}");
    assert_eq!(evidence["searched"], false, "{evidence}");
}

#[test]
fn an_ended_claim_with_no_lock_line_is_recorded_free_on_the_operators_word_when_no_lock_has_it() {
    let h = Harness::start(&["ada", "bo"]);
    h.slots.state.lock().unwrap().panic_take_once = true;
    let a = h.submit("ada", "k1");
    assert!(matches!(h.wait("ada", a), Reply::End { .. }));
    let recorded = meta(&h, a);
    assert!(
        recorded.slot.is_none() && recorded.lock_line.is_none() && recorded.lock_open(),
        "{recorded:?}"
    );

    plain_names_attest(&h, a);
    // Another run's lock is not the run's, so the search passes it by.
    h.slots.state.lock().unwrap().held[1] = Some(OTHER.into());
    let out = attest(&h, a);
    assert!(
        out.contains(&format!(
            "{a}: its lock no longer carried the run's line; recorded free on your word"
        )),
        "{out}"
    );
    assert!(meta(&h, a).lock_released_at.is_some());
    {
        let slots = h.slots.state.lock().unwrap();
        assert!(slots.releases.is_empty(), "{:?}", slots.releases);
        assert_eq!(slots.held[1].as_deref(), Some(OTHER), "another claim stays");
    }
    let evidence = &last_of(&h, "reconcile-evidence", a)["evidence"];
    assert_eq!(evidence["searched"], true, "{evidence}");
    assert_eq!(outcomes(&h, a), vec!["refused", "released"]);
}

#[test]
fn an_ended_claim_with_no_lock_line_releases_the_lock_the_search_finds_in_its_holder_form() {
    let h = Harness::start(&["ada", "bo"]);
    h.slots.state.lock().unwrap().panic_take_once = true;
    let a = h.submit("ada", "k1");
    assert!(matches!(h.wait("ada", a), Reply::End { .. }));
    let recorded = meta(&h, a);
    assert!(
        recorded.slot.is_none() && recorded.lock_line.is_none() && recorded.lock_open(),
        "{recorded:?}"
    );
    let own = format!("{} pid=1 token=0000000000000001\n", a.lock_holder("ada"));
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.held[0] = Some(own.clone());
        slots.held[1] = Some(OTHER.into());
    }

    let out = attest(&h, a);
    assert!(
        out.contains(&format!(
            "{a}: released its lock and recorded it free on your word"
        )),
        "{out}"
    );
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.releases, vec![own]);
        assert_eq!(slots.held[1].as_deref(), Some(OTHER), "another claim stays");
    }
    assert!(meta(&h, a).lock_released_at.is_some());
    assert_eq!(last_of(&h, "reconcile-outcome", a)["freed_now"], true);
    let evidence = &last_of(&h, "reconcile-evidence", a)["evidence"];
    assert_eq!(evidence["searched"], true, "{evidence}");
}

#[test]
fn an_ended_run_whose_group_number_a_new_process_took_is_freed_on_the_operators_word() {
    let h = Harness::start(&["ada", "bo"]);
    let (a, a_line) = ended_held(&h, fixture::NOT_EXITED);
    // The leader's pid now has another start time, and its group number lists that process.
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.starts.insert(PID, START + 1);
        procs.groups.insert(PGID, vec![PID]);
    }

    let out = attest(&h, a);
    assert!(
        out.contains(&format!(
            "{a}: released its lock and recorded it free on your word"
        )),
        "{out}"
    );
    assert_eq!(h.slots.state.lock().unwrap().releases, vec![a_line]);
    let evidence = &last_of(&h, "reconcile-evidence", a)["evidence"];
    assert_eq!(evidence["group_reused"], true, "{evidence}");
    assert_eq!(evidence["group_empty"], false, "{evidence}");
    assert_eq!(evidence["pid_start_now"], START + 1, "{evidence}");
}

/// The process table: group `PGID` lists `members`, and the leader's pid has `start`, or is gone.
fn table(h: &Harness, members: Vec<i32>, start: Option<u64>) {
    let mut procs = h.processes.state.lock().unwrap();
    procs.groups.insert(PGID, members);
    procs.starts.clear();
    if let Some(start) = start {
        procs.starts.insert(PID, start);
    }
}

#[test]
fn a_run_kept_for_its_group_whose_number_a_new_process_took_is_freed_on_the_operators_word() {
    let h = Harness::start(&["ada", "bo"]);
    // The leader's pid now has another start time, and its group number lists that process.
    table(&h, vec![PID], Some(START + 1));
    let (a, a_line) = ended_held(&h, fixture::GROUP_LIVE);

    let out = reconcile(&h, a);
    assert!(out.contains("refused, nothing changed"), "{out}");
    assert!(
        out.contains("the kernel gave the group's number to a new process"),
        "{out}"
    );
    assert!(
        out.contains(&format!("then type reconcile {a} attest")),
        "{out}"
    );
    let held = console(&h, "held\n");
    assert!(
        held.contains(&format!("frees it: reconcile {a} attest, on your word")),
        "{held}"
    );
    assert!(h.slots.state.lock().unwrap().releases.is_empty());

    let out = attest(&h, a);
    assert!(
        out.contains(&format!(
            "{a}: released its lock and recorded it free on your word"
        )),
        "{out}"
    );
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.releases, vec![a_line]);
        assert_eq!(slots.held[1].as_deref(), Some(OTHER), "another claim stays");
    }
    assert!(meta(&h, a).lock_released_at.is_some());
    assert_eq!(outcomes(&h, a), vec!["refused", "released"]);
    let outcome = last_of(&h, "reconcile-outcome", a);
    assert_eq!(outcome["attested"], true, "{outcome}");
    let evidence = &last_of(&h, "reconcile-evidence", a)["evidence"];
    assert_eq!(evidence["kind"], "attested", "{evidence}");
    assert_eq!(evidence["overrode"], fixture::GROUP_LIVE, "{evidence}");
    assert_eq!(evidence["group_reused"], true, "{evidence}");
    assert_eq!(evidence["group_empty"], false, "{evidence}");
    assert_eq!(evidence["pid_start_now"], START + 1, "{evidence}");
}

#[test]
fn a_run_kept_for_its_group_is_not_freed_on_the_operators_word_while_its_own_processes_may_run() {
    let h = Harness::start(&["ada", "bo"]);
    // The leader itself still runs with its recorded start time.
    table(&h, vec![PID], Some(START));
    let (a, a_line) = ended_held(&h, fixture::GROUP_LIVE);
    let out = attest(&h, a);
    assert!(out.contains("refused, nothing changed"), "{out}");
    assert!(
        out.contains(&format!(
            "pid {PID} with its recorded start time, still runs"
        )),
        "{out}"
    );
    assert!(out.contains("a kill by hand comes first"), "{out}");

    // The leader's pid is gone while its group lists members, which may be the run's own.
    table(&h, vec![PID + 1], None);
    let out = reconcile(&h, a);
    assert!(out.contains("refused, nothing changed"), "{out}");
    assert!(!out.contains(&format!("reconcile {a} attest")), "{out}");
    let out = attest(&h, a);
    assert!(
        out.contains(&format!("process group {PGID} still lists members")),
        "{out}"
    );
    assert!(out.contains("a kill by hand comes first"), "{out}");

    // A group that cannot be read whole refuses too.
    h.processes.state.lock().unwrap().unreadable.push(PGID);
    let out = attest(&h, a);
    assert!(
        out.contains(&format!("process group {PGID} cannot be read whole")),
        "{out}"
    );
    {
        let slots = h.slots.state.lock().unwrap();
        assert!(slots.releases.is_empty(), "{:?}", slots.releases);
        assert_eq!(slots.held[0].as_deref(), Some(a_line.as_str()));
    }
    assert!(meta(&h, a).lock_released_at.is_none());

    // Once the group lists empty its proof holds, so the attested form sends back to the plain.
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.unreadable.clear();
        procs.groups.clear();
    }
    let out = attest(&h, a);
    assert!(
        out.contains(&format!(
            "type reconcile {a} to free this one on its recorded proof"
        )),
        "{out}"
    );
    assert!(meta(&h, a).lock_released_at.is_none());
    assert_eq!(
        outcomes(&h, a),
        vec!["refused", "refused", "refused", "refused", "refused"]
    );
    let out = reconcile(&h, a);
    assert!(
        out.contains(&format!("{a}: released its lock and recorded it free")),
        "{out}"
    );
    assert_eq!(h.slots.state.lock().unwrap().releases, vec![a_line]);
}

#[test]
fn a_plain_refusal_says_the_attested_form_refuses_too_when_the_line_is_not_the_runs() {
    let h = Harness::start(&["ada", "bo"]);
    *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    // The fake's short line is not in a holder form.
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    h.runner.finish_held(a, fixture::WATCH_UNCERTAIN);
    assert!(matches!(h.wait("ada", a), Reply::End { .. }));

    let out = reconcile(&h, a);
    assert!(out.contains("no proof is recorded"), "{out}");
    assert!(
        out.contains(&format!(
            "reconcile {a} attest refuses too: the recorded lock line is not"
        )),
        "{out}"
    );
    assert!(!out.contains("to free it on your word"), "{out}");
    assert!(h.slots.state.lock().unwrap().releases.is_empty());
}

#[test]
fn a_lock_folder_with_no_holder_file_stops_the_attested_reconcile_until_a_person_removes_it() {
    // Every take fails part way and its cleanup cannot remove the folder it made.
    let ops = LockOps {
        write: write_half_then_fail,
        remove_dir: refuse_remove_dir,
        ..LockOps::SYSTEM
    };
    let (h, locks) = start_with(&["ada", "bo"], ops, GateClock::SYSTEM);
    let folder = locks.join(LOCK_DIRS[0]);
    let a = h.submit("ada", "k1");
    assert!(matches!(
        h.wait("ada", a),
        Reply::End {
            state: State::Cancelled,
            ..
        }
    ));
    let recorded = meta(&h, a);
    assert_eq!(recorded.slot.as_ref(), Some(&folder), "{recorded:?}");
    assert!(recorded.lock_line.is_none(), "{recorded:?}");
    assert!(folder.is_dir() && !folder.join(HOLDER_FILE).exists());

    plain_names_attest(&h, a);
    let out = attest(&h, a);
    assert!(out.contains("refused, nothing changed"), "{out}");
    assert!(
        out.contains(&format!(
            "the lock folder {} stands with no holder file",
            folder.display()
        )),
        "{out}"
    );
    assert!(out.contains("remove that folder by hand"), "{out}");
    assert!(
        out.contains(&format!(
            "type reconcile {a} attest again, which then frees the record"
        )),
        "{out}"
    );
    assert!(folder.is_dir(), "nothing here removes the folder");
    assert!(meta(&h, a).lock_released_at.is_none());

    // A person removes the folder; the same command then frees the record.
    fs::remove_dir(&folder).unwrap();
    let out = attest(&h, a);
    assert!(
        out.contains(&format!(
            "{a}: its lock no longer carried the run's line; recorded free on your word"
        )),
        "{out}"
    );
    assert!(meta(&h, a).lock_released_at.is_some());
    assert_eq!(outcomes(&h, a), vec!["refused", "refused", "released"]);
}

#[test]
fn an_ordinary_claim_with_no_slot_whose_holder_left_the_config_is_freed_on_the_operators_word() {
    let mut h = Harness::start(&["ada", "bo"]);
    h.slots.state.lock().unwrap().panic_take_once = true;
    let a = h.submit("ada", "k1");
    assert!(matches!(h.wait("ada", a), Reply::End { .. }));
    let recorded = meta(&h, a);
    assert!(
        recorded.slot.is_none() && recorded.lock_line.is_none() && recorded.lock_open(),
        "{recorded:?}"
    );
    h.config.holders.remove("ada");
    h.restart();

    // The record names no job, so the claim stays an ordinary one and the plain form names the
    // attested form.
    plain_names_attest(&h, a);
    let held = console(&h, "held\n");
    assert!(
        held.contains(&format!("frees it: reconcile {a} attest, on your word")),
        "{held}"
    );
    let out = attest(&h, a);
    assert!(
        out.contains(&format!(
            "{a}: its lock no longer carried the run's line; recorded free on your word"
        )),
        "{out}"
    );
    assert!(meta(&h, a).lock_released_at.is_some());
    assert!(h.slots.state.lock().unwrap().releases.is_empty());
    let evidence = &last_of(&h, "reconcile-evidence", a)["evidence"];
    assert_eq!(evidence["searched"], true, "{evidence}");
    assert_eq!(outcomes(&h, a), vec!["refused", "released"]);
}

#[test]
fn an_operator_jobs_kept_record_is_sent_to_clear_job_by_both_forms() {
    let h = Harness::start(&["ada", "bo"]);
    // A job's end as the service writes it, of a requester that is neither a holder nor an
    // operator here, and of no job the service keeps now: only its record says it is a job's.
    let kept = Held {
        marker: None,
        marker_unknown: true,
        group: Group::Reaped,
        output_open: false,
        since: 0,
        limit_secs: DEFAULT_HELD_LIMIT_SECS,
        expired: false,
    }
    .record_text("gate");
    let spec = RunSpec {
        holder: "orch".into(),
        key: "k1".into(),
        session: "orch-session".into(),
        grant: None,
        request_hash: request_hash("gate", "orch", "k1"),
        checkout: "/repo/main".into(),
        argv: vec!["/bin/gate".into()],
        env_keys: Vec::new(),
    };
    let job = {
        let mut inner = h.service.as_ref().unwrap().shared.lock();
        let now = unix_now();
        let Ok(Submitted::New(id)) = inner.store.submit(&spec, now) else {
            panic!("the run was not submitted");
        };
        for state in [State::Admitting, State::Spawning, State::Running] {
            inner
                .store
                .set_state(id, state, Change::default(), now)
                .unwrap();
        }
        let end = Change {
            code: Some(3),
            held: Some(kept.clone()),
            ..Change::default()
        };
        inner.store.set_state(id, State::Failed, end, now).unwrap();
        id
    };
    let recorded = meta(&h, job);
    assert!(
        recorded.slot.is_none() && recorded.lock_line.is_none() && recorded.lock_open(),
        "{recorded:?}"
    );

    let out = reconcile(&h, job);
    assert!(out.contains("refused, nothing changed"), "{out}");
    assert!(!out.contains("to free it on your word"), "{out}");
    assert!(
        out.contains(&format!("clear-job {job} owns its hold")),
        "{out}"
    );
    let out = attest(&h, job);
    assert!(out.contains("refused, nothing changed"), "{out}");
    assert!(
        out.contains(&format!("clear-job {job} owns its hold")),
        "{out}"
    );
    let held = console(&h, "held\n");
    assert!(
        !held.contains(&format!("frees it: reconcile {job} attest")),
        "{held}"
    );
    assert!(meta(&h, job).lock_released_at.is_none());
    assert_eq!(meta(&h, job).held.as_deref(), Some(kept.as_str()));
    assert_eq!(outcomes(&h, job), vec!["refused", "refused"]);
}

#[test]
fn a_job_run_found_admitting_whose_operator_left_the_config_is_freed_by_a_search() {
    let mut h = harness(exits_3, false);
    let job = job_run_left_in(&h, &[State::Admitting], false);
    h.config.operators.clear();
    h.config.operator_jobs.clear();
    h.restart();
    // Nothing on its record names a job, and it started nothing, so it is freed as any run found
    // admitting is: no lock carries a line of it, and the search frees only the record.
    assert!(events(&h, "operator-job-leftover").is_empty());
    let recorded = meta(&h, job);
    assert_eq!(recorded.interrupted, Some(State::Admitting), "{recorded:?}");
    assert!(recorded.lock_released_at.is_none(), "{recorded:?}");
    let out = reconcile(&h, job);
    assert!(
        out.contains(&format!(
            "{job}: its lock no longer carried the run's line; recorded free"
        )),
        "{out}"
    );
    assert!(meta(&h, job).lock_released_at.is_some());
    assert!(h.slots.state.lock().unwrap().releases.is_empty());
    let evidence = &last_of(&h, "reconcile-evidence", job)["evidence"];
    assert_eq!(evidence["kind"], "restart-never-spawned", "{evidence}");
    assert_eq!(evidence["searched"], true, "{evidence}");
    assert_eq!(outcomes(&h, job), vec!["released"]);
}
