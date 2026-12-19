//! The fixture runner's owner, scan and profile through a stand-in kernel, and its dispatch check
//! over fake files in owned temp folders: no process starts.

use std::collections::{HashMap, VecDeque};

use super::*;

const PID: i32 = 4242;
const OWN: i32 = 100;
const START: u64 = 1_800_000_000_000_000;
const SRUN: u32 = 2;
/// Long enough that no descheduled test thread reaches it: the stand-in kernel answers a timed wait
/// at once, so no test ever waits this long.
const BOUND: Duration = Duration::from_secs(3600);

fn info(status: u32) -> ProcInfo {
    ProcInfo {
        ppid: OWN,
        pgid: PID,
        status,
        start: START,
    }
}

/// One answer of the group listing.
enum Group {
    Pids(Vec<i32>),
    /// As many pids as the buffer holds.
    Full,
    Fails(i32),
}

/// A scripted kernel: events come in order, and every syscall is logged. A cancel in the script
/// was accepted before the owner started, as a queued event is; `cancel_at` posts one at a named
/// moment instead, as [`Runner::cancel`] would.
struct Fake {
    events: VecDeque<Option<Event>>,
    decision: Arc<Decision>,
    /// Moments at which a cancel is posted, each once: `exit-event` (queued right behind the
    /// exit), `reap`, `eof-wait` and `scan`.
    cancel_at: Vec<&'static str>,
    /// What each posted cancel was answered.
    cancels: Vec<Result<(), String>>,
    /// Events that arrive right after a kill, before anything else.
    after_kill: Vec<Event>,
    /// Each pid's answers; the last one repeats.
    infos: HashMap<i32, VecDeque<Result<ProcInfo, i32>>>,
    groups: VecDeque<Group>,
    capacities: Vec<usize>,
    reap: Result<Wait, i32>,
    /// What adding the exit watch answers.
    watch: Result<(), i32>,
    kept: Result<bool, i32>,
    kills: Vec<i32>,
    log: Vec<&'static str>,
    blocking_waits: usize,
    panic_on_event: bool,
    /// The first wait after the reap panics, as an owner that fails while it gathers evidence.
    panic_after_reap: bool,
}

impl Fake {
    fn new(events: &[Option<Event>]) -> Self {
        let decision = Arc::new(Decision::default());
        if events.contains(&Some(Event::Cancel)) {
            decision.cancel(|| Ok(())).unwrap();
        }
        Self {
            events: events.iter().copied().collect(),
            decision,
            cancel_at: Vec::new(),
            cancels: Vec::new(),
            after_kill: Vec::new(),
            infos: HashMap::from([(PID, VecDeque::from([Ok(info(SRUN))]))]),
            groups: VecDeque::new(),
            capacities: Vec::new(),
            reap: Ok(Wait::Exited(0)),
            watch: Ok(()),
            kept: Ok(true),
            kills: Vec::new(),
            log: Vec::new(),
            blocking_waits: 0,
            panic_on_event: false,
            panic_after_reap: false,
        }
    }

    fn infos(mut self, pid: i32, answers: &[Result<ProcInfo, i32>]) -> Self {
        self.infos.insert(pid, answers.iter().copied().collect());
        self
    }

    fn groups(mut self, groups: Vec<Group>) -> Self {
        self.groups = groups.into();
        self
    }

    fn cancel_at(mut self, moments: &[&'static str]) -> Self {
        self.cancel_at = moments.to_vec();
        self
    }

    /// Posts a cancel if `moment` is due: through the decision, its event queued next.
    fn cancel_if_at(&mut self, moment: &'static str) {
        let Some(at) = self.cancel_at.iter().position(|m| *m == moment) else {
            return;
        };
        self.cancel_at.remove(at);
        let decision = Arc::clone(&self.decision);
        let events = &mut self.events;
        let answer = decision.cancel(|| {
            events.push_front(Some(Event::Cancel));
            Ok(())
        });
        self.cancels.push(answer);
    }
}

impl Sys for Fake {
    fn own_pid(&self) -> i32 {
        OWN
    }

    fn decision(&self) -> &Decision {
        &self.decision
    }

    fn watch_exit(&mut self, _pid: i32) -> Result<(), i32> {
        self.watch
    }

    fn next_event(&mut self, timeout: Option<Duration>) -> Result<Option<Event>, i32> {
        assert!(!self.panic_on_event, "the stand-in kernel fails the owner");
        assert!(
            !(self.panic_after_reap && self.log.contains(&"reap")),
            "the stand-in kernel fails the owner after the reap"
        );
        if timeout.is_none() {
            self.blocking_waits += 1;
        }
        if timeout.is_some() && self.log.contains(&"reap") {
            self.cancel_if_at("eof-wait");
        }
        let next = self.events.pop_front();
        if next == Some(Some(Event::Exit)) {
            self.log.push("exit-event");
            self.cancel_if_at("exit-event");
        }
        match next {
            Some(event) => Ok(event),
            // A script that ran out never blocks a test.
            None if timeout.is_none() => Err(libc::EIO),
            None => Ok(None),
        }
    }

    fn reap(&mut self, _pid: i32) -> Result<Wait, i32> {
        self.log.push("reap");
        self.cancel_if_at("reap");
        self.reap
    }

    fn proc_info(&mut self, pid: i32) -> Result<ProcInfo, i32> {
        let Some(answers) = self.infos.get_mut(&pid) else {
            return Err(libc::ESRCH);
        };
        if answers.len() > 1 {
            answers.pop_front().unwrap()
        } else {
            answers.front().copied().unwrap_or(Err(libc::ESRCH))
        }
    }

    fn group_pids(&mut self, _pgid: i32, capacity: usize) -> Result<Vec<i32>, i32> {
        self.capacities.push(capacity);
        self.cancel_if_at("scan");
        match self.groups.pop_front() {
            None => Ok(Vec::new()),
            Some(Group::Pids(pids)) => Ok(pids),
            Some(Group::Full) => Ok(vec![77; capacity]),
            Some(Group::Fails(errno)) => Err(errno),
        }
    }

    fn children_kept(&mut self) -> Result<bool, i32> {
        self.kept
    }

    fn terminate(&mut self, pid: i32) -> Result<(), i32> {
        assert!(
            !self.log.contains(&"reap"),
            "a signal after the reap could reach a reused pid"
        );
        self.log.push("kill");
        self.kills.push(pid);
        for event in self.after_kill.drain(..).rev() {
            self.events.push_front(Some(event));
        }
        Ok(())
    }
}

fn watch(recorded: bool) -> Watch {
    Watch {
        pid: PID,
        identity: Identity::Proven(info(SRUN)),
        recorded,
        watch: Ok(()),
    }
}

const EXIT: Option<Event> = Some(Event::Exit);
const EOF: Option<Event> = Some(Event::Eof);
const CANCEL: Option<Event> = Some(Event::Cancel);
const NONE: Option<Event> = None;
/// A reap of a child that SIGTERM ended: its raw wait status is the signal number alone.
const TERMINATED: Wait = Wait::NotExited {
    signal: Some(libc::SIGTERM),
    raw: libc::SIGTERM,
};

#[test]
fn a_clean_run_is_released_after_a_blocking_wait_that_follows_note_exit() {
    let mut sys = Fake::new(&[EXIT, EOF]);
    let owned = own(&mut sys, &watch(true), BOUND);
    assert_eq!(owned.end, Final::Released(0));
    assert_eq!(owned.held, None);
    assert!(owned.quiet);
    assert!(owned.eof);
    assert_eq!(sys.log, ["exit-event", "reap"]);
    assert_eq!(sys.blocking_waits, 1);
    assert!(sys.kills.is_empty());
}

#[test]
fn any_exit_code_is_released_once_the_evidence_holds() {
    let mut sys = Fake::new(&[EXIT, EOF]);
    sys.reap = Ok(Wait::Exited(101));
    assert_eq!(own(&mut sys, &watch(true), BOUND).end, Final::Released(101));
}

#[test]
fn a_watch_refused_with_esrch_goes_straight_to_the_reap() {
    let mut sys = Fake::new(&[EOF]);
    let w = Watch {
        watch: Err(libc::ESRCH),
        ..watch(true)
    };
    assert_eq!(own(&mut sys, &w, BOUND).end, Final::Released(0));
    assert_eq!(sys.blocking_waits, 0);
    assert_eq!(sys.log, ["reap"]);
}

#[test]
fn any_other_watch_error_keeps_the_claim() {
    let mut sys = Fake::new(&[EOF]);
    let w = Watch {
        watch: Err(libc::EACCES),
        ..watch(true)
    };
    assert_eq!(
        own(&mut sys, &w, BOUND).end,
        Final::ExitHeld(0, HeldReason::WatchUncertain)
    );
    assert_eq!(sys.blocking_waits, 0);
}

#[test]
fn no_eof_keeps_the_claim() {
    let mut sys = Fake::new(&[EXIT]);
    let owned = own(&mut sys, &watch(true), BOUND);
    assert_eq!(owned.end, Final::ExitHeld(0, HeldReason::NoEof));
    assert!(!owned.eof);
    assert!(!owned.quiet, "an open pipe may mean a child still runs");
}

#[test]
fn a_signal_exit_keeps_the_claim() {
    let mut sys = Fake::new(&[EXIT, EOF]);
    sys.reap = Ok(TERMINATED);
    assert_eq!(
        own(&mut sys, &watch(true), BOUND).end,
        Final::FailedHeld(HeldReason::NotExited)
    );
}

#[test]
fn a_child_that_is_not_ours_keeps_the_claim() {
    let mut sys = Fake::new(&[EXIT, EOF]);
    sys.reap = Err(libc::ECHILD);
    assert_eq!(
        own(&mut sys, &watch(true), BOUND).end,
        Final::FailedHeld(HeldReason::NotOurChild)
    );

    // A parent or group that is not ours at the spawn: never signalled, never released.
    let w = Watch {
        identity: Identity::Mismatch,
        recorded: false,
        ..watch(true)
    };
    let mut sys = Fake::new(&[EXIT, EOF]);
    assert_eq!(
        own(&mut sys, &w, BOUND).end,
        Final::ExitHeld(0, HeldReason::NotOurChild)
    );
    assert!(sys.kills.is_empty(), "{:?}", sys.kills);

    // An accepted cancel of such a run ends cancelled, still unsignalled, with the code kept.
    let mut sys = Fake::new(&[CANCEL, NONE, EXIT, EOF]);
    assert_eq!(own(&mut sys, &w, BOUND).end, Final::Cancelled(Some(0)));
    assert!(sys.kills.is_empty(), "{:?}", sys.kills);
}

#[test]
fn a_zombie_group_is_released() {
    let mut sys = Fake::new(&[EXIT, EOF])
        .groups(vec![Group::Pids(vec![77])])
        .infos(77, &[Ok(info(libc::SZOMB))]);
    assert_eq!(own(&mut sys, &watch(true), BOUND).end, Final::Released(0));
}

#[test]
fn a_group_member_that_is_not_a_zombie_keeps_the_claim() {
    let mut sys = Fake::new(&[EXIT, EOF])
        .groups(vec![Group::Pids(vec![77])])
        .infos(77, &[Ok(info(SRUN))]);
    assert_eq!(
        own(&mut sys, &watch(true), BOUND).end,
        Final::ExitHeld(0, HeldReason::GroupLive)
    );
}

#[test]
fn a_failed_group_read_keeps_the_claim() {
    let mut sys = Fake::new(&[EXIT, EOF]).groups(vec![Group::Fails(libc::EPERM)]);
    assert_eq!(
        own(&mut sys, &watch(true), BOUND).end,
        Final::ExitHeld(0, HeldReason::GroupLive)
    );

    let mut sys = Fake::new(&[EXIT, EOF])
        .groups(vec![Group::Pids(vec![77])])
        .infos(77, &[Err(libc::EPERM)]);
    assert_eq!(
        own(&mut sys, &watch(true), BOUND).end,
        Final::ExitHeld(0, HeldReason::GroupLive)
    );
}

#[test]
fn a_full_scan_buffer_grows_and_retries_and_a_still_full_one_keeps_the_claim() {
    let mut sys = Fake::new(&[EXIT, EOF]).groups(vec![Group::Full, Group::Pids(Vec::new())]);
    assert_eq!(own(&mut sys, &watch(true), BOUND).end, Final::Released(0));
    assert_eq!(sys.capacities, [SCAN_START, SCAN_START * 4]);

    let full = (0..=SCAN_RETRIES).map(|_| Group::Full).collect();
    let mut sys = Fake::new(&[EXIT, EOF]).groups(full);
    assert_eq!(
        own(&mut sys, &watch(true), BOUND).end,
        Final::ExitHeld(0, HeldReason::GroupLive)
    );
    assert_eq!(
        sys.capacities,
        [SCAN_START, SCAN_START * 4, SCAN_START * 16, SCAN_START * 64]
    );
}

#[test]
fn a_member_gone_before_its_read_is_rescanned_a_bounded_number_of_times() {
    let mut sys = Fake::new(&[EXIT, EOF])
        .groups(vec![Group::Pids(vec![77]), Group::Pids(Vec::new())])
        .infos(77, &[Err(libc::ESRCH)]);
    assert_eq!(own(&mut sys, &watch(true), BOUND).end, Final::Released(0));
    assert_eq!(sys.capacities.len(), 2);

    let always = (0..=ESRCH_RESCANS).map(|_| Group::Pids(vec![77])).collect();
    let mut sys = Fake::new(&[EXIT, EOF])
        .groups(always)
        .infos(77, &[Err(libc::ESRCH)]);
    assert_eq!(
        own(&mut sys, &watch(true), BOUND).end,
        Final::ExitHeld(0, HeldReason::GroupLive)
    );
    assert_eq!(sys.capacities.len(), ESRCH_RESCANS + 1);
}

#[test]
fn a_cancel_sends_the_leader_one_sigterm_and_ends_cancelled_with_the_claim_kept() {
    let mut sys = Fake::new(&[CANCEL, NONE, CANCEL, EXIT, EOF]);
    sys.reap = Ok(TERMINATED);
    let owned = own(&mut sys, &watch(true), BOUND);
    assert_eq!(owned.end, Final::Cancelled(None));
    assert_eq!(sys.kills, [PID]);
    assert_eq!(owned.signals, 1);
}

#[test]
fn an_accepted_cancel_is_cancelled_even_on_exit_0_with_the_code_kept() {
    let mut sys = Fake::new(&[CANCEL, NONE, EXIT, EOF]);
    assert_eq!(
        own(&mut sys, &watch(true), BOUND).end,
        Final::Cancelled(Some(0))
    );
}

#[test]
fn a_winning_cancel_still_names_the_runs_own_held_reason() {
    // Clean evidence: the cancelled end names only the cancel, and the run is quiet.
    let mut sys = Fake::new(&[CANCEL, NONE, EXIT, EOF]);
    let owned = own(&mut sys, &watch(true), BOUND);
    assert_eq!(owned.end, Final::Cancelled(Some(0)));
    assert_eq!(owned.held, None);
    assert!(owned.quiet);
    assert_eq!(
        cancelled_reason(owned.held.map(HeldReason::text)),
        CANCELLED
    );

    // A failed reap: the leader may still run unreaped.
    let mut sys = Fake::new(&[CANCEL, NONE, EXIT, EOF]);
    sys.reap = Err(libc::ECHILD);
    let owned = own(&mut sys, &watch(true), BOUND);
    assert_eq!(owned.end, Final::Cancelled(None));
    assert_eq!(owned.held, Some(HeldReason::NotOurChild));
    assert!(!owned.quiet);
    assert_eq!(
        cancelled_reason(owned.held.map(HeldReason::text)),
        format!("{CANCELLED}; {NOT_OUR_CHILD}")
    );

    // A live group member, found by the scan the cancel does not skip.
    let mut sys = Fake::new(&[CANCEL, NONE, EXIT, EOF])
        .groups(vec![Group::Pids(vec![77])])
        .infos(77, &[Ok(info(SRUN))]);
    let owned = own(&mut sys, &watch(true), BOUND);
    assert_eq!(owned.end, Final::Cancelled(Some(0)));
    assert_eq!(owned.held, Some(HeldReason::GroupLive));
    assert!(!owned.quiet);
    assert_eq!(sys.capacities, [SCAN_START], "the group was scanned once");
}

#[test]
fn a_cancel_event_the_decision_never_accepted_signals_nothing() {
    let mut sys = Fake::new(&[CANCEL, NONE, EXIT, EOF]);
    // A fresh decision: the event in the script was never accepted by it.
    sys.decision = Arc::new(Decision::default());
    let owned = own(&mut sys, &watch(true), BOUND);
    assert!(sys.kills.is_empty(), "{:?}", sys.kills);
    assert_eq!(owned.signals, 0);
    assert_eq!(owned.end, Final::Released(0), "completion won the decision");
}

#[test]
fn a_cancel_after_the_exit_event_sends_nothing() {
    let mut sys = Fake::new(&[EXIT, CANCEL, EOF]);
    assert_eq!(
        own(&mut sys, &watch(true), BOUND).end,
        Final::Cancelled(Some(0))
    );
    assert!(sys.kills.is_empty(), "{:?}", sys.kills);
}

#[test]
fn a_cancel_after_the_exit_event_sends_nothing_when_eof_came_first() {
    // The cancel sits behind the exit and the end of file came first, so its event is never read.
    let mut sys = Fake::new(&[EOF, EXIT, CANCEL]);
    let owned = own(&mut sys, &watch(true), BOUND);
    assert_eq!(owned.end, Final::Cancelled(Some(0)));
    assert_eq!(sys.events, [CANCEL], "the cancel's event was never read");
    assert!(sys.kills.is_empty(), "{:?}", sys.kills);
}

#[test]
fn eof_before_the_exit_with_a_cancel_posted_behind_the_exit_ends_cancelled() {
    let mut sys = Fake::new(&[EOF, EXIT]).cancel_at(&["exit-event"]);
    let owned = own(&mut sys, &watch(true), BOUND);
    assert_eq!(sys.cancels, [Ok(())], "the cancel won");
    assert_eq!(owned.end, Final::Cancelled(Some(0)));
    assert_eq!(sys.events, [CANCEL], "the cancel's event was never read");
    assert!(sys.kills.is_empty(), "{:?}", sys.kills);
}

#[test]
fn a_cancel_during_the_reap_the_eof_wait_or_the_scan_wins_and_ends_cancelled() {
    for (moment, script) in [
        ("reap", [EXIT, EOF]),
        ("reap", [EOF, EXIT]),
        ("eof-wait", [EXIT, EOF]),
        ("scan", [EXIT, EOF]),
        ("scan", [EOF, EXIT]),
    ] {
        let mut sys = Fake::new(&script).cancel_at(&[moment]);
        let owned = own(&mut sys, &watch(true), BOUND);
        assert!(
            sys.cancel_at.is_empty(),
            "{moment} {script:?}: never reached"
        );
        assert_eq!(sys.cancels, [Ok(())], "{moment} {script:?}");
        assert_eq!(owned.end, Final::Cancelled(Some(0)), "{moment} {script:?}");
        assert!(sys.kills.is_empty(), "{moment} {script:?}: {:?}", sys.kills);
    }
}

#[test]
fn a_cancel_after_completion_won_is_refused_and_the_end_stands() {
    let mut sys = Fake::new(&[EXIT, EOF]);
    let owned = own(&mut sys, &watch(true), BOUND);
    assert_eq!(owned.end, Final::Released(0));
    let refused = sys
        .decision
        .cancel(|| panic!("a refused cancel posts nothing"));
    assert!(
        refused
            .as_ref()
            .is_err_and(|e| e.contains("already finished")),
        "{refused:?}"
    );
    assert!(!sys.decision.cancelled());
    assert!(
        !sys.decision.settle(),
        "completion still holds the decision"
    );

    // A held end is decided the same way: the cancel cannot turn it into a cancelled one.
    let mut sys = Fake::new(&[EXIT]);
    assert_eq!(
        own(&mut sys, &watch(true), BOUND).end,
        Final::ExitHeld(0, HeldReason::NoEof)
    );
    assert!(sys.decision.cancel(|| Ok(())).is_err());
}

#[test]
fn a_cancel_whose_post_fails_is_refused_and_leaves_the_run_to_complete() {
    let decision = Decision::default();
    let refused = decision.cancel(|| Err(io::Error::from_raw_os_error(libc::EBADF)));
    assert!(
        refused.as_ref().is_err_and(|e| e.contains("cannot post")),
        "{refused:?}"
    );
    assert!(!decision.cancelled());
    assert!(!decision.settle(), "completion wins the decision");
}

#[test]
fn a_second_cancel_of_a_cancelled_run_is_accepted_and_posts_nothing() {
    let decision = Decision::default();
    let mut posts = 0;
    assert_eq!(
        decision.cancel(|| {
            posts += 1;
            Ok(())
        }),
        Ok(())
    );
    assert_eq!(
        decision.cancel(|| {
            posts += 1;
            Ok(())
        }),
        Ok(())
    );
    assert_eq!(posts, 1);
    assert!(decision.settle(), "the cancel holds the decision");
}

#[test]
fn an_owner_that_panics_after_an_accepted_cancel_ends_cancelled() {
    let mut sys = Fake::new(&[CANCEL, EXIT, EOF]);
    sys.panic_on_event = true;
    let owned = own_guarded(&mut sys, &watch(true), BOUND);
    assert_eq!(owned.end, Final::Cancelled(None));
    assert!(sys.kills.is_empty());
}

#[test]
fn an_owner_that_panics_after_the_reap_with_a_cancel_accepted_keeps_the_exit_code() {
    let mut sys = Fake::new(&[EXIT]).cancel_at(&["reap"]);
    sys.reap = Ok(Wait::Exited(3));
    sys.panic_after_reap = true;
    let owned = own_guarded(&mut sys, &watch(true), BOUND);
    assert_eq!(sys.cancels, [Ok(())], "the cancel won");
    assert_eq!(owned.end, Final::Cancelled(Some(3)));
    assert_eq!(owned.held, Some(HeldReason::OwnerFailed));
    assert!(!owned.quiet);
    assert!(sys.kills.is_empty(), "{:?}", sys.kills);
}

#[test]
fn a_drain_that_finds_the_exit_sends_nothing() {
    let mut sys = Fake::new(&[CANCEL, EXIT, EOF]);
    assert_eq!(
        own(&mut sys, &watch(true), BOUND).end,
        Final::Cancelled(Some(0))
    );
    assert!(sys.kills.is_empty(), "{:?}", sys.kills);
}

#[test]
fn note_exit_between_the_drain_and_the_kill_means_one_signal_to_our_own_zombie() {
    let mut sys = Fake::new(&[CANCEL, NONE]);
    sys.after_kill = vec![Event::Exit, Event::Eof];
    let owned = own(&mut sys, &watch(true), BOUND);
    assert_eq!(sys.kills, [PID], "at most one signal");
    assert_eq!(sys.log, ["kill", "exit-event", "reap"]);
    assert_eq!(owned.end, Final::Cancelled(Some(0)), "the claim is kept");
}

#[test]
fn a_start_time_mismatch_sends_no_signal() {
    let other = ProcInfo {
        start: START + 1,
        ..info(SRUN)
    };
    let mut sys = Fake::new(&[CANCEL, NONE, EXIT, EOF]).infos(PID, &[Ok(other)]);
    assert_eq!(
        own(&mut sys, &watch(true), BOUND).end,
        Final::Cancelled(Some(0))
    );
    assert!(sys.kills.is_empty(), "{:?}", sys.kills);
}

#[test]
fn another_parent_or_group_at_the_cancel_sends_no_signal() {
    for now in [
        ProcInfo {
            ppid: 1,
            ..info(SRUN)
        },
        ProcInfo {
            pgid: PID + 1,
            ..info(SRUN)
        },
    ] {
        let mut sys = Fake::new(&[CANCEL, NONE, EXIT, EOF]).infos(PID, &[Ok(now)]);
        own(&mut sys, &watch(true), BOUND);
        assert!(sys.kills.is_empty(), "{now:?}: {:?}", sys.kills);
    }
}

#[test]
fn sigchld_ignored_or_nocldwait_refuses_the_start_and_any_signal() {
    let mut sys = Fake::new(&[]);
    sys.kept = Ok(false);
    assert!(check_children_kept(&mut sys).is_err());
    sys.kept = Err(libc::EINVAL);
    assert!(check_children_kept(&mut sys).is_err());
    sys.kept = Ok(true);
    assert!(check_children_kept(&mut sys).is_ok());

    let mut sys = Fake::new(&[CANCEL, NONE, EXIT, EOF]);
    sys.kept = Ok(false);
    own(&mut sys, &watch(true), BOUND);
    assert!(sys.kills.is_empty(), "{:?}", sys.kills);
}

#[test]
fn a_pid_of_1_or_our_own_is_never_signalled() {
    for pid in [1, OWN] {
        let mut sys = Fake::new(&[CANCEL, NONE, EXIT, EOF]).infos(pid, &[Ok(info(SRUN))]);
        let w = Watch { pid, ..watch(true) };
        own(&mut sys, &w, BOUND);
        assert!(sys.kills.is_empty(), "{pid}: {:?}", sys.kills);
    }
}

#[test]
fn a_failed_spawn_record_sends_one_sigterm_reaps_and_keeps_the_claim() {
    let mut sys = Fake::new(&[NONE, EXIT, EOF]);
    sys.reap = Ok(TERMINATED);
    let owned = own(&mut sys, &watch(false), BOUND);
    assert_eq!(owned.end, Final::FailedHeld(HeldReason::SpawnUnrecorded));
    assert_eq!(sys.kills, [PID]);
    assert_eq!(sys.log, ["kill", "exit-event", "reap"]);

    // Exit 0 after the record failed is still held.
    let mut sys = Fake::new(&[NONE, EXIT, EOF]);
    assert_eq!(
        own(&mut sys, &watch(false), BOUND).end,
        Final::FailedHeld(HeldReason::SpawnUnrecorded)
    );

    // An identity the table would not give is never signalled.
    let mut sys = Fake::new(&[EXIT, EOF]);
    let w = Watch {
        identity: Identity::Unreadable,
        ..watch(false)
    };
    assert_eq!(
        own(&mut sys, &w, BOUND).end,
        Final::FailedHeld(HeldReason::SpawnUnrecorded)
    );
    assert!(sys.kills.is_empty(), "{:?}", sys.kills);
}

#[test]
fn an_owner_that_panics_keeps_the_claim() {
    let mut sys = Fake::new(&[EXIT, EOF]);
    sys.panic_on_event = true;
    let owned = own_guarded(&mut sys, &watch(true), BOUND);
    assert_eq!(owned.end, Final::FailedHeld(HeldReason::OwnerFailed));
    assert_eq!(owned.held, Some(HeldReason::OwnerFailed));
    assert!(!owned.quiet);
    assert!(!owned.eof);
    assert!(sys.kills.is_empty());
}

#[test]
fn a_cancel_is_a_message_on_the_runs_kqueue_and_signals_nothing() {
    let kq = Arc::new(Kqueue::new().unwrap());
    let mut sys = RealSys::new(Arc::clone(&kq), Arc::default());
    assert_eq!(sys.next_event(Some(Duration::ZERO)), Ok(None));
    kq.cancel().unwrap();
    assert_eq!(
        sys.next_event(Some(Duration::from_secs(5))),
        Ok(Some(Event::Cancel))
    );
    kq.eof().unwrap();
    assert_eq!(
        sys.next_event(Some(Duration::from_secs(5))),
        Ok(Some(Event::Eof))
    );
    assert_eq!(sys.next_event(Some(Duration::ZERO)), Ok(None));
}

fn inputs() -> ProfileInputs {
    ProfileInputs {
        root: PathBuf::from("/tmp/hq/root"),
        pkg: PathBuf::from("/tmp/hq/root/pkg"),
        run: PathBuf::from("/tmp/hq/root/a/run"),
        tc: PathBuf::from("/opt/tc/1.99.0-aarch64-apple-darwin"),
    }
}

#[test]
fn the_profile_denies_by_default_first_imports_dyld_support_and_allows_no_network() {
    let text = inputs().render().unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[..3],
        [
            "(version 1)",
            "(deny default)",
            "(import \"dyld-support.sb\")"
        ]
    );
    assert!(text.contains("(deny network*)"));
    for absent in [
        "(allow network",
        "string-append",
        "bsd.sb",
        "system.sb",
        "sysctl-name-prefix",
        "mach-lookup",
        "/tmp/hq",
        "/opt/tc",
    ] {
        assert!(!text.contains(absent), "{absent:?} in\n{text}");
    }
}

#[test]
fn the_config_denies_come_after_every_allow() {
    let text = inputs().render().unwrap();
    let deny = text
        .find("(deny file-read* file-test-existence file-write*")
        .unwrap();
    let last_allow = text.rfind("(allow ").unwrap();
    assert!(last_allow < deny, "{text}");
    let params = inputs().params().unwrap();
    for (name, _) in params.iter().filter(|(name, _)| name.starts_with("CFG")) {
        let at = text.find(&format!("(param \"{name}\")")).unwrap();
        assert!(at > deny, "{name} is outside the deny");
    }
}

#[test]
fn every_cargo_config_in_run_its_ancestors_and_cargo_home_is_a_denied_parameter() {
    let params = inputs().params().unwrap();
    let denied: Vec<&Path> = params
        .iter()
        .filter(|(name, _)| name.starts_with("CFG"))
        .map(|(_, path)| path.as_path())
        .collect();
    for dir in [
        "/tmp/hq/root/a/run",
        "/tmp/hq/root/a",
        "/tmp/hq/root",
        "/tmp/hq",
        "/tmp",
        "/",
    ] {
        for name in ["config.toml", "config"] {
            let file = Path::new(dir).join(".cargo").join(name);
            assert!(
                denied.contains(&file.as_path()),
                "{} is not denied",
                file.display()
            );
        }
    }
    for name in ["config.toml", "config"] {
        let file = Path::new("/tmp/hq/root/a/run/cargo-home").join(name);
        assert!(
            denied.contains(&file.as_path()),
            "{} is not denied",
            file.display()
        );
    }
}

#[test]
fn every_parameter_is_separate_absolute_non_empty_and_named_once() {
    let params = inputs().params().unwrap();
    let mut names: Vec<&str> = params.iter().map(|(name, _)| name.as_str()).collect();
    for (name, path) in &params {
        assert!(check_path(path).is_ok(), "{name}: {}", path.display());
    }
    let ancestors: Vec<&Path> = params
        .iter()
        .filter(|(name, _)| name.starts_with("ANC"))
        .map(|(_, path)| path.as_path())
        .collect();
    for dir in ["/", "/tmp/hq/root", "/tmp/hq/root/a", "/opt/tc"] {
        assert!(
            ancestors.contains(&Path::new(dir)),
            "{dir} has no metadata grant"
        );
    }
    assert!(!ancestors.contains(&Path::new("/tmp/hq/root/a/run")));
    let count = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), count, "a parameter name repeats");
    let text = inputs().render().unwrap();
    for name in [
        "TC_CARGO",
        "TC_RUSTC",
        "TC",
        "PKG",
        "RUN",
        "PKG_TARGET",
        "RUN_TMP",
        "CARGO_HOME",
    ] {
        assert!(text.contains(&format!("(param \"{name}\")")), "{name}");
    }
}

#[test]
fn every_sysctl_name_is_listed_by_name() {
    let text = inputs().render().unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for name in SYSCTL_NAMES {
        assert!(!name.contains('*') && !name.ends_with('.'), "{name}");
        assert!(seen.insert(name), "{name} repeats");
        assert!(
            text.contains(&format!("(sysctl-name \"{name}\")")),
            "{name}"
        );
    }
}

#[test]
fn a_path_outside_the_charset_or_not_absolute_is_refused() {
    for bad in [
        "",
        "relative/x",
        "/tmp/a b",
        "/tmp/../x",
        "/tmp/a\"b",
        "/tmp/(x)",
        "/tmp/a;b",
    ] {
        assert!(check_path(Path::new(bad)).is_err(), "{bad:?}");
    }
    assert!(check_path(Path::new("/tmp/a-b_c.d/E9")).is_ok());
    let bad = ProfileInputs {
        root: PathBuf::from("/tmp/hq root"),
        ..inputs()
    };
    assert!(bad.params().is_err());
    assert!(bad.render().is_err());
}

#[test]
fn an_unpinned_toolchain_or_a_proxy_is_refused() {
    let good_rustc =
        "rustc 1.100.1 (20ddd0171 2026-11-25)\nrelease: 1.100.1\nhost: aarch64-apple-darwin\n";
    let good_cargo = "cargo 1.100.1 (3acc79c0c 2026-11-05)\n";
    assert!(check_versions(good_rustc, good_cargo).is_ok());
    assert!(check_versions("release: 1.100.0\n", good_cargo).is_err());
    assert!(check_versions(good_rustc, "cargo 1.100.0 (x)\n").is_err());
    assert!(check_versions(good_rustc, "cargo 1.100.10\n").is_err());

    let tc = Path::new("/opt/tc");
    let cargo = tc.join("bin").join("cargo");
    assert!(check_tool_path(tc, &cargo, &cargo, true).is_ok());
    let proxy = Path::new("/opt/rustup/bin/rustup");
    assert!(check_tool_path(tc, &cargo, proxy, true).is_err());
    assert!(check_tool_path(tc, &cargo, &tc.join("lib").join("cargo"), true).is_err());
    assert!(check_tool_path(tc, &cargo, &cargo, false).is_err());
}

#[test]
fn a_run_folder_outside_the_root_or_inside_its_pkg_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    for run in [
        PathBuf::from("/elsewhere/run"),
        root.clone(),
        root.join("pkg").join("run"),
    ] {
        assert!(Layout::create(&root, &run).is_err(), "{}", run.display());
    }
    assert!(!root.join("outside").exists(), "nothing was made");
}

/// A fake fixture in an owned temp folder, with one owned level between `ROOT` and `RUN`: fake
/// binaries whose digests stand as the reviewed ones, and a package with its digests recorded. No
/// toolchain runs. The check also reads the real folders above the temp folder, so those must hold
/// no Cargo config: a `TMPDIR` inside a checkout fails every check with a `cargo-config` error.
struct FakeInputs {
    _tmp: tempfile::TempDir,
    layout: Layout,
    toolchain: Toolchain,
    package: PackageDigests,
}

impl FakeInputs {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let layout = Layout {
            root: root.clone(),
            pkg: root.join("pkg"),
            run: root.join("a").join("run"),
        };
        fs::create_dir_all(layout.cargo_home()).unwrap();
        fs::create_dir_all(layout.pkg.join("src").join("inner")).unwrap();
        let tc = root.join("tc");
        fs::create_dir_all(tc.join("bin")).unwrap();
        fs::write(tc.join("bin").join("rustc"), "fake rustc").unwrap();
        fs::write(tc.join("bin").join("cargo"), "fake cargo").unwrap();
        let toolchain = Toolchain {
            rustc_sha256: sha256_file(&tc.join("bin").join("rustc")).unwrap(),
            cargo_sha256: sha256_file(&tc.join("bin").join("cargo")).unwrap(),
            tc,
        };
        fs::write(layout.manifest(), "[package]\n").unwrap();
        fs::write(layout.pkg.join("Cargo.lock"), "version = 4\n").unwrap();
        fs::write(layout.pkg.join("src").join("lib.rs"), "pub mod inner;\n").unwrap();
        fs::write(layout.pkg.join("src").join("inner").join("mod.rs"), "").unwrap();
        let package = PackageDigests::read(&layout.pkg).unwrap();
        Self {
            _tmp: tmp,
            layout,
            toolchain,
            package,
        }
    }

    fn check(&self) -> Result<(), String> {
        check_inputs(&self.layout, &self.toolchain, &self.package)
    }

    /// The check refuses, naming `check` and `path`.
    fn refused(&self, check: &str, path: &Path) {
        let err = self.check().unwrap_err();
        assert!(
            err.contains(&format!("dispatch check {check}:"))
                && err.contains(&path.display().to_string()),
            "{err}"
        );
    }
}

fn plant(file: &Path) {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, "[build]\n").unwrap();
}

#[test]
fn unchanged_inputs_pass_the_dispatch_check() {
    let fake = FakeInputs::new();
    assert_eq!(fake.check(), Ok(()));
    let files: Vec<&PathBuf> = fake.package.files.keys().collect();
    assert_eq!(files.len(), 4, "{files:?}");
}

#[test]
fn a_cargo_config_in_run_is_refused_at_dispatch() {
    for name in ["config.toml", "config"] {
        let fake = FakeInputs::new();
        let file = fake.layout.run.join(".cargo").join(name);
        plant(&file);
        fake.refused(CHECK_CARGO_CONFIG, &file);
    }
}

#[test]
fn a_cargo_config_in_an_ancestor_of_run_is_refused_at_dispatch() {
    let fake = FakeInputs::new();
    let between = fake.layout.root.join("a");
    assert!(fake.layout.run.starts_with(&between) && between != fake.layout.run);
    let file = between.join(".cargo").join("config.toml");
    plant(&file);
    fake.refused(CHECK_CARGO_CONFIG, &file);
}

#[test]
fn a_dangling_link_as_a_cargo_config_is_refused_at_dispatch() {
    let fake = FakeInputs::new();
    let file = fake.layout.run.join(".cargo").join("config.toml");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let target = fake.layout.root.join("nothing-here");
    std::os::unix::fs::symlink(&target, &file).unwrap();
    assert!(!file.exists(), "the link dangles");
    fake.refused(CHECK_CARGO_CONFIG, &file);
}

#[test]
fn a_config_in_cargo_home_is_refused_at_dispatch() {
    for name in ["config.toml", "config"] {
        let fake = FakeInputs::new();
        let file = fake.layout.cargo_home().join(name);
        plant(&file);
        fake.refused(CHECK_CARGO_CONFIG, &file);
    }
}

#[test]
fn a_job_with_no_recorded_package_digests_is_refused_at_dispatch() {
    let fake = FakeInputs::new();
    let job = FixtureJob {
        layout: fake.layout.clone(),
        toolchain: fake.toolchain.clone(),
        package: None,
    };
    let err = job.check_dispatch(JOBS_MAX).unwrap_err();
    assert!(
        err.contains(&format!("dispatch check {CHECK_PACKAGE}:"))
            && err.contains(&fake.layout.pkg.display().to_string()),
        "{err}"
    );
}

fn os(args: &[&str]) -> Vec<OsString> {
    args.iter().map(OsString::from).collect()
}

#[test]
fn the_jobs_cap_is_read_from_the_jobs_own_invocation() {
    let fake = FakeInputs::new();
    let job = FixtureJob {
        layout: fake.layout.clone(),
        toolchain: fake.toolchain.clone(),
        package: Some(fake.package.clone()),
    };
    assert_eq!(job.jobs(), Ok(1), "the reviewed job compiles with -j 1");
    assert_eq!(job.check_dispatch(1), Ok(()));
    assert_eq!(job.check_dispatch(JOBS_MAX), Ok(()));
    let env = fixture_env(&fake.layout, Some(&fake.toolchain.tc));
    let base = ["build", "--frozen", "--config", "net.offline=true"];
    for (extra, why) in [
        (&[] as &[&str], "0 times"),
        (&["-j", "7"], "above the cap"),
        (&["-j", "64"], "above the cap"),
        (&["-j", "0"], "0 is no cap"),
        (&["--jobs", "default"], "every core"),
        (&["-j", "1", "--jobs", "2"], "2 times"),
        (&["-j", "1", "--config", "build.jobs=6"], "2 times"),
    ] {
        let mut args = base.to_vec();
        args.extend_from_slice(extra);
        let err = invocation_jobs(&os(&args), &env).unwrap_err();
        assert!(err.contains(why), "{args:?}: {err}");
    }
    let mut args = base.to_vec();
    args.extend(["-j", "4"]);
    assert_eq!(invocation_jobs(&os(&args), &env), Ok(4));
    let mut with_jobs = env.clone();
    with_jobs.push((JOBS_ENV, "1".into()));
    let err = invocation_jobs(&os(&args), &with_jobs).unwrap_err();
    assert!(err.contains(JOBS_ENV), "{err}");
}

#[test]
fn a_job_above_the_admitted_cap_is_refused_at_dispatch() {
    let fake = FakeInputs::new();
    let job = FixtureJob {
        layout: fake.layout.clone(),
        toolchain: fake.toolchain.clone(),
        package: Some(fake.package.clone()),
    };
    let err = job.check_dispatch(0).unwrap_err();
    assert!(
        err.contains(&format!("dispatch check {CHECK_JOBS}:")) && err.contains("above the 0"),
        "{err}"
    );
}

#[test]
fn a_build_script_or_a_linked_src_folder_is_refused_at_dispatch() {
    let fake = FakeInputs::new();
    let build = fake.layout.pkg.join("build.rs");
    fs::write(&build, "fn main() {}\n").unwrap();
    fake.refused(CHECK_PACKAGE, &build);

    let fake = FakeInputs::new();
    let src = fake.layout.pkg.join("src");
    let moved = fake.layout.root.join("real-src");
    fs::rename(&src, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &src).unwrap();
    fake.refused(CHECK_PACKAGE, &src);
}

/// The error names `tool`, its reviewed digest and the digest its bytes give now.
fn names_both_digests(err: &str, tool: &Path, reviewed: &str) {
    let found = sha256_file(tool).unwrap();
    assert_ne!(found, reviewed);
    assert!(
        err.contains(&tool.display().to_string())
            && err.contains(&format!("expected SHA-256 {reviewed}"))
            && err.contains(&format!("found {found}")),
        "{err}"
    );
}

fn select(toolchain: &mut Toolchain, tool: Tool) -> (PathBuf, &mut String) {
    match tool {
        Tool::Rustc => (toolchain.rustc(), &mut toolchain.rustc_sha256),
        Tool::Cargo => (toolchain.cargo(), &mut toolchain.cargo_sha256),
    }
}

/// The reviewed digests `toolchain` carries, as the config would give them.
fn reviewed_of(toolchain: &Toolchain) -> ReviewedDigests {
    ReviewedDigests {
        rustc: toolchain.rustc_sha256.clone(),
        cargo: toolchain.cargo_sha256.clone(),
    }
}

/// Through [`Toolchain::from_sysroot`], the part of [`Toolchain::pin`] after the sysroot probe,
/// on the fake sysroot, so no binary runs.
#[test]
fn a_binary_that_differs_from_its_reviewed_digest_is_refused_at_the_pin() {
    for tool in [Tool::Rustc, Tool::Cargo] {
        let fake = FakeInputs::new();
        let tc = fake.toolchain.tc.clone();
        let reviewed = reviewed_of(&fake.toolchain);
        assert_eq!(
            Toolchain::from_sysroot(&tc, &reviewed),
            Ok(fake.toolchain.clone())
        );

        // Bytes changed after the review.
        let mut toolchain = fake.toolchain.clone();
        let (path, digest) = select(&mut toolchain, tool);
        let digest = digest.clone();
        fs::write(&path, "another binary").unwrap();
        let err = Toolchain::from_sysroot(&tc, &reviewed).unwrap_err();
        names_both_digests(&err, &path, &digest);

        // A reviewed digest that these bytes never had.
        let fake = FakeInputs::new();
        let tc = fake.toolchain.tc.clone();
        let mut toolchain = fake.toolchain.clone();
        let (path, digest) = select(&mut toolchain, tool);
        *digest = "0".repeat(64);
        let err = Toolchain::from_sysroot(&tc, &reviewed_of(&toolchain)).unwrap_err();
        names_both_digests(&err, &path, &"0".repeat(64));
    }
}

/// A toolchain in a Cargo or rustup home is refused before any of its binaries runs.
#[test]
fn a_toolchain_in_a_cargo_or_rustup_home_is_refused_at_the_pin() {
    let fake = FakeInputs::new();
    let reviewed = reviewed_of(&fake.toolchain);
    let err = Toolchain::pin(
        Path::new("/opt/u/.cargo/bin/rustc"),
        &reviewed,
        &fake.layout,
    )
    .unwrap_err();
    assert!(err.contains("in a .cargo folder"), "{err}");
    // A link outside any home that resolves into one is refused once made canonical.
    let proxy = fake.layout.root.join(".cargo").join("bin").join("rustc");
    fs::create_dir_all(proxy.parent().unwrap()).unwrap();
    fs::copy(fake.toolchain.rustc(), &proxy).unwrap();
    let link = fake.layout.root.join("rustc-link");
    std::os::unix::fs::symlink(&proxy, &link).unwrap();
    let err = Toolchain::pin(&link, &reviewed, &fake.layout).unwrap_err();
    assert!(err.contains("in a .cargo folder"), "{err}");
    let moved = fake.layout.root.join(".rustup").join("tc");
    fs::create_dir_all(moved.parent().unwrap()).unwrap();
    fs::rename(&fake.toolchain.tc, &moved).unwrap();
    let err = Toolchain::from_sysroot(&moved, &reviewed).unwrap_err();
    assert!(err.contains("in a .rustup folder"), "{err}");
}

#[test]
fn a_binary_that_differs_from_its_reviewed_digest_is_refused_at_dispatch() {
    for tool in [Tool::Rustc, Tool::Cargo] {
        let mut fake = FakeInputs::new();
        let (path, reviewed) = select(&mut fake.toolchain, tool);
        let reviewed = reviewed.clone();
        fs::write(&path, "another binary").unwrap();
        fake.refused(CHECK_TOOLCHAIN, &path);
        names_both_digests(&fake.check().unwrap_err(), &path, &reviewed);

        let mut fake = FakeInputs::new();
        let (path, reviewed) = select(&mut fake.toolchain, tool);
        *reviewed = "0".repeat(64);
        fake.refused(CHECK_TOOLCHAIN, &path);
        names_both_digests(&fake.check().unwrap_err(), &path, &"0".repeat(64));
    }
}

#[test]
fn a_binary_that_is_no_longer_a_regular_file_is_refused_at_dispatch() {
    let fake = FakeInputs::new();
    let rustc = fake.toolchain.rustc();
    let moved = fake.layout.root.join("real-rustc");
    fs::rename(&rustc, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &rustc).unwrap();
    fake.refused(CHECK_TOOLCHAIN, &rustc);
}

#[test]
fn a_changed_package_file_is_refused_at_dispatch() {
    let fake = FakeInputs::new();
    let lock = fake.layout.pkg.join("Cargo.lock");
    fs::write(&lock, "version = 3\n").unwrap();
    fake.refused(CHECK_PACKAGE, &lock);

    let fake = FakeInputs::new();
    let inner = fake.layout.pkg.join("src").join("inner").join("mod.rs");
    fs::write(&inner, "pub fn two() {}\n").unwrap();
    fake.refused(CHECK_PACKAGE, &inner);
}

#[test]
fn an_added_or_removed_src_file_is_refused_at_dispatch() {
    let fake = FakeInputs::new();
    let added = fake.layout.pkg.join("src").join("extra.rs");
    fs::write(&added, "").unwrap();
    fake.refused(CHECK_PACKAGE, &added);

    let fake = FakeInputs::new();
    let removed = fake.layout.pkg.join("src").join("inner").join("mod.rs");
    fs::remove_file(&removed).unwrap();
    fake.refused(CHECK_PACKAGE, &removed);
}

#[test]
fn a_job_without_fixture_rustc_in_its_config_is_never_made() {
    let config = Config::parse(crate::heavy_queue::config::tests::GOOD).unwrap();
    assert_eq!(config.fixture_rustc, None);
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let err = FixtureJob::from_config(&config, &root, &root.join("run")).unwrap_err();
    assert!(err.contains("fixture_rustc"), "{err}");
    assert!(!root.join("pkg").exists(), "nothing was made");
}

/// The parsed config with the three fixture keys set, each line present only when given.
fn fixture_config(
    rustc: Option<&Path>,
    rustc_sha: Option<&str>,
    cargo_sha: Option<&str>,
) -> Config {
    let mut text = String::new();
    if let Some(rustc) = rustc {
        text.push_str(&format!("fixture_rustc = \"{}\"\n", rustc.display()));
    }
    if let Some(digest) = rustc_sha {
        text.push_str(&format!("fixture_rustc_sha256 = \"{digest}\"\n"));
    }
    if let Some(digest) = cargo_sha {
        text.push_str(&format!("fixture_cargo_sha256 = \"{digest}\"\n"));
    }
    text.push_str(crate::heavy_queue::config::tests::GOOD);
    Config::parse(&text).unwrap()
}

#[test]
fn a_job_without_a_reviewed_digest_in_its_config_is_never_made() {
    let fake = FakeInputs::new();
    let rustc = fake.toolchain.rustc();
    let (rs, cs) = (
        fake.toolchain.rustc_sha256.as_str(),
        fake.toolchain.cargo_sha256.as_str(),
    );
    for (config, key) in [
        (
            fixture_config(Some(rustc.as_path()), None, Some(cs)),
            "fixture_rustc_sha256",
        ),
        (
            fixture_config(Some(rustc.as_path()), Some(rs), None),
            "fixture_cargo_sha256",
        ),
        (
            fixture_config(Some(rustc.as_path()), None, None),
            "fixture_rustc_sha256",
        ),
        (fixture_config(None, Some(rs), Some(cs)), "fixture_rustc"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let err = FixtureJob::from_config(&config, &root, &root.join("run")).unwrap_err();
        assert!(err.contains(&format!("`{key}`")), "{key}: {err}");
        assert!(!root.join("pkg").exists(), "{key}: something was made");
    }

    // A digest that bypassed the parse is still refused, naming its key.
    let mut config = fixture_config(Some(rustc.as_path()), Some(rs), Some(cs));
    config.fixture_cargo_sha256 = Some(cs.to_uppercase());
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let err = FixtureJob::from_config(&config, &root, &root.join("run")).unwrap_err();
    assert!(
        err.contains("`fixture_cargo_sha256`") && err.contains("64 lowercase hex"),
        "{err}"
    );
    assert!(!root.join("pkg").exists(), "something was made");
}

#[test]
fn a_configured_rustc_that_differs_from_its_reviewed_digest_is_refused_before_anything_is_made() {
    // The fake rustc is never run: the digest check comes first.
    let fake = FakeInputs::new();
    let rustc = fake.toolchain.rustc();
    let wrong = "0".repeat(64);
    let config = fixture_config(
        Some(rustc.as_path()),
        Some(&wrong),
        Some(&fake.toolchain.cargo_sha256),
    );
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let err = FixtureJob::from_config(&config, &root, &root.join("run")).unwrap_err();
    names_both_digests(&err, &rustc, &wrong);
    assert!(!root.join("pkg").exists(), "something was made");
    assert!(!root.join("run").exists(), "something was made");
}

/// The pid, group and start time a bounded child's uncertain end must name.
fn names_the_child(err: &str) {
    assert!(err.contains("uncertain"), "{err}");
    assert!(err.contains(&format!("pid {PID}")), "{err}");
    assert!(err.contains(&format!("pgid {PID}")), "{err}");
    assert!(err.contains(&format!("start time {START}")), "{err}");
}

#[test]
fn a_bounded_child_that_exits_reaped_with_a_clean_group_ends_clean() {
    let mut sys = Fake::new(&[EXIT]);
    sys.reap = Ok(Wait::Exited(101));
    let (code, identity) = bounded_end(&mut sys, PID, "probe", BOUND).unwrap();
    assert_eq!(code, 101);
    assert_eq!(identity, info(SRUN));
    assert_eq!(sys.log, ["exit-event", "reap"]);
    assert_eq!(sys.capacities, [SCAN_START]);
    assert_eq!(sys.blocking_waits, 0);
    assert!(sys.kills.is_empty());
}

#[test]
fn a_bounded_child_past_its_limit_is_uncertain_unsignalled_and_unreaped() {
    let mut sys = Fake::new(&[]);
    let err = bounded_end(&mut sys, PID, "probe", BOUND).unwrap_err();
    names_the_child(&err);
    assert!(err.contains("did not exit"), "{err}");
    assert!(sys.kills.is_empty(), "a timeout sent a signal");
    assert!(!sys.log.contains(&"reap"), "a timeout reaped");
    assert!(sys.capacities.is_empty(), "a timeout scanned the group");
    assert_eq!(sys.blocking_waits, 0);
}

#[test]
fn a_bounded_child_whose_group_still_runs_is_uncertain() {
    let mut sys = Fake::new(&[EXIT])
        .groups(vec![Group::Pids(vec![77])])
        .infos(77, &[Ok(info(SRUN))]);
    let err = bounded_end(&mut sys, PID, "probe", BOUND).unwrap_err();
    names_the_child(&err);
    assert!(
        err.contains("its process group was not proven clean"),
        "{err}"
    );
    assert_eq!(sys.log, ["exit-event", "reap"]);
    assert_eq!(sys.capacities, [SCAN_START], "the group was not scanned");
    assert!(sys.kills.is_empty());
}

#[test]
fn a_bounded_child_gone_before_its_watch_counts_as_exited_and_is_reaped() {
    let mut sys = Fake::new(&[]);
    sys.watch = Err(libc::ESRCH);
    let (code, identity) = bounded_end(&mut sys, PID, "probe", BOUND).unwrap();
    assert_eq!(code, 0);
    assert_eq!(identity, info(SRUN));
    assert_eq!(sys.log, ["reap"]);
    assert_eq!(sys.capacities, [SCAN_START]);
    assert!(sys.kills.is_empty());
}

#[test]
fn a_bounded_child_whose_exit_cannot_be_watched_is_uncertain_and_unreaped() {
    let mut sys = Fake::new(&[EXIT]);
    sys.watch = Err(libc::EBADF);
    let err = bounded_end(&mut sys, PID, "probe", BOUND).unwrap_err();
    names_the_child(&err);
    assert!(err.contains("could not be watched"), "{err}");
    assert!(!sys.log.contains(&"reap"), "an unwatched child was reaped");
    assert!(
        sys.capacities.is_empty(),
        "an unwatched child's group was scanned"
    );
    assert!(sys.kills.is_empty());
}

#[test]
fn only_a_bounded_childs_uncertain_end_reads_as_uncertain() {
    let err = bounded_end(&mut Fake::new(&[]), PID, "probe", BOUND).unwrap_err();
    assert!(
        is_uncertain(&format!("the fixture cannot be prepared: {err}")),
        "{err}"
    );
    assert!(!is_uncertain(
        "cargo generate-lockfile failed with exit code 101: no"
    ));
    assert!(!is_uncertain(WATCH_UNCERTAIN));
}

#[test]
fn a_bounded_child_of_unproven_identity_is_uncertain_and_never_scanned() {
    let mut sys = Fake::new(&[EXIT]).infos(
        PID,
        &[Ok(ProcInfo {
            ppid: OWN + 1,
            ..info(SRUN)
        })],
    );
    let err = bounded_end(&mut sys, PID, "probe", BOUND).unwrap_err();
    assert!(err.contains("uncertain"), "{err}");
    assert!(err.contains("pgid unproven"), "{err}");
    assert!(sys.capacities.is_empty(), "an unproven group was scanned");
    assert!(sys.kills.is_empty());
}

#[test]
fn a_bounded_child_reaped_without_an_exit_is_uncertain() {
    let mut sys = Fake::new(&[EXIT]);
    sys.reap = Ok(TERMINATED);
    let err = bounded_end(&mut sys, PID, "probe", BOUND).unwrap_err();
    names_the_child(&err);
    assert!(sys.capacities.is_empty());
}

/// A child log that keeps every record it is given, and refuses each one when `fails`.
#[derive(Default)]
struct KeptLog {
    starts: Mutex<Vec<ChildStart>>,
    reaps: Mutex<Vec<ChildReap>>,
    fails: bool,
}

impl ChildLog for KeptLog {
    fn started(&self, child: &ChildStart) -> Result<(), String> {
        self.starts.lock().unwrap().push(child.clone());
        if self.fails {
            return Err("the disk is full".into());
        }
        Ok(())
    }

    fn reaped(&self, reap: &ChildReap) -> Result<(), String> {
        self.reaps.lock().unwrap().push(reap.clone());
        if self.fails {
            return Err("the disk is full".into());
        }
        Ok(())
    }
}

/// The start a proven bounded child's record gives.
fn proven_start() -> ChildStart {
    ChildStart {
        what: "probe".into(),
        pid: PID,
        pgid: Some(PID),
        start_time: Some(START),
    }
}

#[test]
fn a_logged_bounded_child_records_its_start_and_its_reap_with_the_exit_and_an_empty_group() {
    let log = KeptLog::default();
    let mut sys = Fake::new(&[EXIT]);
    sys.reap = Ok(Wait::Exited(3));
    let (code, _) = bounded_end_logged(&mut sys, PID, "probe", BOUND, Some(&log)).unwrap();
    assert_eq!(code, 3);
    assert_eq!(*log.starts.lock().unwrap(), [proven_start()]);
    assert_eq!(
        *log.reaps.lock().unwrap(),
        [ChildReap {
            child: proven_start(),
            exit: Some(3),
            signal: None,
            raw_status: None,
            group_empty: Some(true),
        }]
    );
    assert_eq!(
        sys.capacities,
        [SCAN_START],
        "one group read after the reap"
    );
    assert!(sys.kills.is_empty());
}

#[test]
fn a_logged_bounded_child_whose_records_fail_is_uncertain_though_it_exited_clean() {
    let log = KeptLog {
        fails: true,
        ..KeptLog::default()
    };
    let mut sys = Fake::new(&[EXIT]);
    let err = bounded_end_logged(&mut sys, PID, "probe", BOUND, Some(&log)).unwrap_err();
    names_the_child(&err);
    assert!(err.contains("could not be persisted"), "{err}");
    assert!(is_uncertain(&err), "{err}");
    assert_eq!(log.starts.lock().unwrap().len(), 1);
    assert_eq!(
        log.reaps.lock().unwrap().len(),
        1,
        "the reap is still offered"
    );
}

#[test]
fn a_logged_bounded_child_past_its_limit_has_a_start_and_no_reap() {
    let log = KeptLog::default();
    let mut sys = Fake::new(&[]);
    let err = bounded_end_logged(&mut sys, PID, "probe", BOUND, Some(&log)).unwrap_err();
    names_the_child(&err);
    assert_eq!(*log.starts.lock().unwrap(), [proven_start()]);
    assert!(
        log.reaps.lock().unwrap().is_empty(),
        "an unreaped child has no reap record"
    );
}

#[test]
fn a_logged_reap_reads_a_leftover_zombie_as_a_group_not_empty() {
    let log = KeptLog::default();
    let mut sys = Fake::new(&[EXIT])
        .groups(vec![Group::Pids(vec![77])])
        .infos(77, &[Ok(info(libc::SZOMB))]);
    let err = bounded_end_logged(&mut sys, PID, "probe", BOUND, Some(&log)).unwrap_err();
    names_the_child(&err);
    assert!(is_uncertain(&err), "{err}");
    assert!(err.contains("not read empty"), "{err}");
    let reaps = log.reaps.lock().unwrap();
    assert_eq!(reaps.len(), 1);
    assert_eq!(reaps[0].group_empty, Some(false), "{reaps:?}");
    // Control: with no log the same zombies-only group is a clean scan.
    let mut sys = Fake::new(&[EXIT])
        .groups(vec![Group::Pids(vec![77])])
        .infos(77, &[Ok(info(libc::SZOMB))]);
    assert_eq!(bounded_end(&mut sys, PID, "probe", BOUND).unwrap().0, 0);
}

#[test]
fn a_logged_reap_that_was_not_an_exit_records_its_signal_and_raw_status_and_is_uncertain() {
    let log = KeptLog::default();
    let mut sys = Fake::new(&[EXIT]);
    sys.reap = Ok(TERMINATED);
    let err = bounded_end_logged(&mut sys, PID, "probe", BOUND, Some(&log)).unwrap_err();
    names_the_child(&err);
    assert!(err.contains(&format!("signal {}", libc::SIGTERM)), "{err}");
    assert!(
        err.contains(&format!("raw wait status {}", libc::SIGTERM)),
        "{err}"
    );
    let reaps = log.reaps.lock().unwrap();
    assert_eq!(
        *reaps,
        [ChildReap {
            child: proven_start(),
            exit: None,
            signal: Some(libc::SIGTERM),
            raw_status: Some(libc::SIGTERM),
            group_empty: Some(true),
        }]
    );
}

#[test]
fn a_logged_run_is_released_only_when_its_group_was_read_empty_after_the_reap() {
    let zombie = || {
        Fake::new(&[EXIT, EOF])
            .groups(vec![Group::Pids(vec![77])])
            .infos(77, &[Ok(info(libc::SZOMB))])
    };
    let owned = own_logged(&mut zombie(), &watch(true), BOUND);
    assert_eq!(owned.end, Final::ExitHeld(0, HeldReason::GroupLive));
    assert_eq!(owned.held, Some(HeldReason::GroupLive));
    assert_eq!(owned.group_empty, Some(false));
    assert!(!owned.quiet, "a held group is not proof that nothing runs");
    // A guard, not proof of the logged rule: a full listing is not clean with or without a log.
    let full = (0..=SCAN_RETRIES).map(|_| Group::Full).collect();
    let mut sys = Fake::new(&[EXIT, EOF]).groups(full);
    let owned = own_logged(&mut sys, &watch(true), BOUND);
    assert_eq!(owned.end, Final::ExitHeld(0, HeldReason::GroupLive));
    assert_eq!(owned.group_empty, None);
    // Controls: an empty group releases a logged run, and with no log the zombies-only group
    // still releases, as it does today.
    let owned = own_logged(&mut Fake::new(&[EXIT, EOF]), &watch(true), BOUND);
    assert_eq!(owned.end, Final::Released(0));
    assert_eq!(owned.group_empty, Some(true));
    assert_eq!(
        own(&mut zombie(), &watch(true), BOUND).end,
        Final::Released(0)
    );
}

#[test]
fn a_logged_run_whose_child_record_failed_is_held_and_never_released() {
    assert_eq!(
        unlogged_end(Final::Released(0), None, true),
        (
            Final::ExitHeld(0, HeldReason::ChildUnlogged),
            Some(HeldReason::ChildUnlogged)
        )
    );
    let held = Final::ExitHeld(3, HeldReason::GroupLive);
    assert_eq!(
        unlogged_end(held.clone(), Some(HeldReason::GroupLive), true),
        (held, Some(HeldReason::GroupLive))
    );
    assert_eq!(
        unlogged_end(Final::Cancelled(Some(0)), Some(HeldReason::NoEof), true),
        (Final::Cancelled(Some(0)), Some(HeldReason::NoEof))
    );
    // Control: a run whose records were all persisted keeps its release.
    assert_eq!(
        unlogged_end(Final::Released(0), None, false),
        (Final::Released(0), None)
    );
}

#[test]
fn a_winning_cancel_over_a_run_kept_for_a_reason_beyond_its_group_records_the_compound() {
    // Each run ends with a cancel accepted before its exit; its own evidence keeps the claim.
    let no_eof = || Fake::new(&[CANCEL, NONE, EXIT, NONE]);
    let not_reaped = || {
        let mut sys = Fake::new(&[CANCEL, NONE, EXIT, EOF]);
        sys.reap = Err(libc::ECHILD);
        sys
    };
    let unwatched = Watch {
        watch: Err(libc::EBADF),
        ..watch(true)
    };
    let mismatch = Watch {
        identity: Identity::Mismatch,
        ..watch(true)
    };
    let cases: [(HeldReason, Fake, Watch); 5] = [
        (HeldReason::NoEof, no_eof(), watch(true)),
        (HeldReason::NotOurChild, not_reaped(), watch(true)),
        (
            HeldReason::NotOurChild,
            Fake::new(&[CANCEL, NONE, EXIT, EOF]),
            mismatch,
        ),
        (
            HeldReason::WatchUncertain,
            Fake::new(&[CANCEL, EXIT, EOF]),
            unwatched,
        ),
        (
            HeldReason::SpawnUnrecorded,
            Fake::new(&[CANCEL, NONE, EXIT, EOF]),
            watch(false),
        ),
    ];
    for (reason, mut sys, w) in cases {
        let owned = own(&mut sys, &w, BOUND);
        assert!(
            matches!(owned.end, Final::Cancelled(_)),
            "{reason:?}: {:?}",
            owned.end
        );
        assert_eq!(owned.held, Some(reason));
        let (end, held) = unlogged_end(owned.end.clone(), owned.held, true);
        assert_eq!((&end, held), (&owned.end, Some(reason)), "{reason:?}");
        assert_eq!(
            cancelled_reason(held.map(HeldReason::text)),
            format!("{CANCELLED}; {}", reason.text())
        );
    }

    // A logged run whose child record was not saved: the cancel keeps `child-unlogged`.
    let owned = own_logged(
        &mut Fake::new(&[CANCEL, NONE, EXIT, EOF]),
        &watch(true),
        BOUND,
    );
    assert_eq!(owned.end, Final::Cancelled(Some(0)));
    assert_eq!(owned.held, None);
    let (end, held) = unlogged_end(owned.end, owned.held, true);
    assert_eq!(end, Final::Cancelled(Some(0)));
    assert_eq!(held, Some(HeldReason::ChildUnlogged));
    assert_eq!(
        cancelled_reason(held.map(HeldReason::text)),
        format!("{CANCELLED}; {CHILD_UNLOGGED}")
    );
}

#[test]
fn every_held_reason_is_in_all_once_with_its_own_text() {
    // The texts records already carry, so an older record still reads.
    let texts = [
        NOT_EXITED,
        NOT_OUR_CHILD,
        NO_EOF,
        GROUP_LIVE,
        CHILD_UNLOGGED,
        WATCH_UNCERTAIN,
        SPAWN_UNRECORDED,
        CANCELLED,
        OWNER_FAILED,
    ];
    let all: Vec<&str> = HeldReason::ALL.iter().map(|reason| reason.text()).collect();
    assert_eq!(all, texts);
    for (place, reason) in HeldReason::ALL.iter().enumerate() {
        assert_eq!(reason.index(), place, "{reason:?}");
        assert_eq!(
            cancelled_reason(Some(reason.text())),
            format!("{CANCELLED}; {}", reason.text())
        );
    }
    let distinct: BTreeSet<&str> = all.iter().copied().collect();
    assert_eq!(distinct.len(), HeldReason::COUNT);
}

#[test]
fn a_held_end_built_from_a_reason_records_that_reasons_text() {
    for reason in HeldReason::ALL {
        assert_eq!(HeldReason::from_text(reason.text()), Some(reason));
        assert_eq!(Final::ExitHeld(7, reason).held(), Some(reason));
        assert_eq!(Final::FailedHeld(reason).held(), Some(reason));
    }
    assert_eq!(
        Final::Cancelled(Some(0)).held(),
        Some(HeldReason::Cancelled)
    );
    assert_eq!(Final::Released(0).held(), None);
    // Controls: a compound or an unknown text is no reason.
    assert_eq!(HeldReason::from_text("made-up"), None);
    assert_eq!(
        HeldReason::from_text(&format!("{CANCELLED}; {NO_EOF}")),
        None
    );
    assert_eq!(HeldReason::from_text(""), None);
}

#[test]
fn every_held_reason_keeps_the_text_older_records_carry() {
    // Written out, so a changed constant cannot hide a changed record text.
    let written = [
        (HeldReason::NotExited, "not-exited"),
        (HeldReason::NotOurChild, "not-our-child"),
        (HeldReason::NoEof, "no-eof"),
        (HeldReason::GroupLive, "group-live"),
        (HeldReason::ChildUnlogged, "child-unlogged"),
        (HeldReason::WatchUncertain, "watch-uncertain"),
        (HeldReason::SpawnUnrecorded, "spawn-unrecorded"),
        (HeldReason::Cancelled, "cancelled"),
        (HeldReason::OwnerFailed, "owner-failed"),
    ];
    assert_eq!(written.len(), HeldReason::COUNT);
    assert_eq!(written.map(|(reason, _)| reason), HeldReason::ALL);
    for (reason, text) in written {
        assert_eq!(reason.text(), text, "{reason:?}");
        assert_eq!(HeldReason::from_text(text), Some(reason));
        assert_eq!(cancelled_reason(Some(text)), format!("cancelled; {text}"));
    }
    assert_eq!(cancelled_reason(None), "cancelled");
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "is no HeldReason")]
fn a_cancel_after_a_text_that_is_no_reason_stops_a_debug_build() {
    let _ = cancelled_reason(Some("made-up"));
}

#[test]
fn a_winning_cancel_over_a_clean_or_group_kept_end_records_what_it_did() {
    // A clean end with its records saved: plain `cancelled`.
    let owned = own_logged(
        &mut Fake::new(&[CANCEL, NONE, EXIT, EOF]),
        &watch(true),
        BOUND,
    );
    let (end, held) = unlogged_end(owned.end, owned.held, false);
    assert_eq!(end, Final::Cancelled(Some(0)));
    assert_eq!(held, None);
    assert_eq!(cancelled_reason(held.map(HeldReason::text)), CANCELLED);

    // The group still live: `cancelled; group-live`, whether or not the child record was saved.
    for unlogged in [false, true] {
        let mut sys = Fake::new(&[CANCEL, NONE, EXIT, EOF])
            .groups(vec![Group::Pids(vec![77])])
            .infos(77, &[Ok(info(SRUN))]);
        let owned = own_logged(&mut sys, &watch(true), BOUND);
        let (end, held) = unlogged_end(owned.end, owned.held, unlogged);
        assert_eq!(end, Final::Cancelled(Some(0)), "unlogged {unlogged}");
        assert_eq!(held, Some(HeldReason::GroupLive), "unlogged {unlogged}");
        assert_eq!(
            cancelled_reason(held.map(HeldReason::text)),
            format!("{CANCELLED}; {GROUP_LIVE}")
        );
    }
}

#[test]
fn a_logged_reap_with_no_whole_group_listing_reads_the_group_as_unknown_and_is_uncertain() {
    let log = KeptLog::default();
    let full = (0..=SCAN_RETRIES).map(|_| Group::Full).collect();
    let mut sys = Fake::new(&[EXIT]).groups(full);
    let err = bounded_end_logged(&mut sys, PID, "probe", BOUND, Some(&log)).unwrap_err();
    assert!(err.contains("not proven clean"), "{err}");
    let reaps = log.reaps.lock().unwrap();
    assert_eq!(reaps.len(), 1);
    assert_eq!(reaps[0].group_empty, None, "{reaps:?}");
}

#[test]
fn an_owner_gives_the_reap_result_and_the_group_read_its_reap_record_is_built_from() {
    let mut sys = Fake::new(&[EXIT, EOF]);
    let owned = own_guarded(&mut sys, &watch(true), BOUND);
    assert!(
        matches!(owned.wait, Some(Ok(Wait::Exited(0)))),
        "{:?}",
        owned.end
    );
    assert_eq!(owned.group_empty, Some(true));

    let mut sys = Fake::new(&[EXIT, EOF]);
    sys.panic_on_event = true;
    let owned = own_guarded(&mut sys, &watch(true), BOUND);
    assert!(owned.wait.is_none(), "a failed owner gives no reap result");
    assert_eq!(owned.group_empty, None);
}
