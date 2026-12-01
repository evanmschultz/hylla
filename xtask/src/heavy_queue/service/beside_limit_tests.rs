//! The run limit beside a live beside operator job, through the whole service on slots that count
//! four runs: while the job runs, a third lane run waits with the fixed reason every waiting client
//! hears and starts once one of the two ends or once the job ends; the slots' own count, the plain
//! heavy-run locks among it, is the one the limit reads, and a count that cannot be read holds; a
//! live run is never stopped; with no job, four runs go on; a strict job holds as it always did and
//! sets no such limit; and a config's own value replaces the default.

use std::collections::BTreeMap;

use super::admission_tests::Harness;
use super::operator_job_tests::{ORCH, gated, meta, root, start, until};
use super::*;
use crate::heavy_queue::config::{Assignment, RunEnv};
use crate::heavy_queue::operator_job::{
    DEFAULT_HELD_LIMIT_SECS, DEFAULT_MAX_DRAIN_SECS, DEFAULT_MAX_WAIT_SECS, JOB_RUNS, OperatorJob,
    beside_job_hold,
};

/// Every lane the tests submit from; one holder has one run at a time.
const LANES: [&str; 5] = ["ada", "bo", "cy", "di", "ed"];

/// Slots that are only names, as many as the config's default `max_runs`, whose live count
/// also reads `old_route` plain heavy-run locks, as the measured slots' count does.
#[derive(Default)]
struct FourSlots {
    state: Mutex<FourState>,
}

#[derive(Default)]
struct FourState {
    held: [Option<String>; 4],
    /// Plain heavy-run locks that stand beside the slots.
    old_route: u32,
    /// The live count cannot be read, until a test clears it.
    unreadable: bool,
}

impl FourState {
    fn live(&self) -> u32 {
        let held = self.held.iter().filter(|held| held.is_some()).count();
        u32::try_from(held).unwrap() + self.old_route
    }
}

fn four_slot(i: usize) -> PathBuf {
    PathBuf::from(format!("/fake-four-slot-{i}"))
}

impl Slots for FourSlots {
    fn hold(&self) -> Option<Hold> {
        let state = self.state.lock().unwrap();
        (state.live() >= 4).then(|| Hold::new("all 4 slots busy"))
    }

    fn take(&self, holder: &str) -> std::result::Result<Option<(PathBuf, String)>, TakeError> {
        let mut state = self.state.lock().unwrap();
        if state.live() >= 4 {
            return Ok(None);
        }
        let Some(i) = state.held.iter().position(Option::is_none) else {
            return Ok(None);
        };
        let line = format!("{holder} pid=1");
        state.held[i] = Some(line.clone());
        Ok(Some((four_slot(i), line)))
    }

    fn release(&self, slot: &Path, line: &str) -> std::result::Result<(), String> {
        let mut state = self.state.lock().unwrap();
        let i = (0..4)
            .find(|&i| slot == four_slot(i) && state.held[i].as_deref() == Some(line))
            .ok_or_else(|| format!("no slot holds {line:?}"))?;
        state.held[i] = None;
        Ok(())
    }

    fn holds(&self, slot: &Path, line: &str) -> std::result::Result<bool, String> {
        let state = self.state.lock().unwrap();
        Ok((0..4).any(|i| slot == four_slot(i) && state.held[i].as_deref() == Some(line)))
    }

    fn live(&self) -> Option<std::result::Result<u32, String>> {
        let state = self.state.lock().unwrap();
        Some(if state.unreadable {
            Err("made-up unreadable lock".to_string())
        } else {
            Ok(state.live())
        })
    }
}

/// A service on [`FourSlots`] whose one operator job, the gate, runs [`gated`] with a marker,
/// beside or strict, with the config as `edit` changes it.
fn harness(beside: bool, edit: impl FnOnce(&mut Config)) -> (Harness, Arc<FourSlots>) {
    let slots = Arc::new(FourSlots::default());
    let mut h = Harness::unstarted(&LANES);
    let root = h.config.state_dir.parent().unwrap().to_path_buf();
    h.config.run_env = RunEnv::Operator;
    let assignment = Assignment {
        session: format!("{ORCH}-session"),
        card: format!("card-{ORCH}"),
    };
    h.config.operators.insert(ORCH.into(), assignment);
    let job = OperatorJob {
        cwd: root.join("main"),
        argv: gated(&root),
        env: BTreeMap::new(),
        marker: Some(root.join("job-marker")),
        marker_wait_secs: 1,
        max_secs: Some(600),
        max_wait_secs: DEFAULT_MAX_WAIT_SECS,
        max_drain_secs: DEFAULT_MAX_DRAIN_SECS,
        held_limit_secs: DEFAULT_HELD_LIMIT_SECS,
        floor_volume: None,
        floor_gib: None,
        requesters: vec![ORCH.into()],
        beside,
    };
    h.config.operator_jobs.insert("gate".into(), job);
    edit(&mut h.config);
    h.config = h.config.clone().checked().unwrap();
    h.other_slots = Some(Arc::clone(&slots) as Arc<dyn Slots>);
    // Often, so a wait of one second hears several progress lines.
    h.status_every = Duration::from_millis(50);
    h.serve();
    let credential = h.issue(&format!("{ORCH}-session"), ORCH);
    h.creds
        .insert(ORCH.into(), Requester::Credential(credential));
    (h, slots)
}

/// Starts the gate job and waits until its program runs, with its start recorded.
fn job_runs(h: &Harness) -> RunId {
    let (job, _) = start(h, "round");
    until("the job's start record", || meta(h, job).pgid.is_some());
    job
}

/// Lets the [`gated`] job end and waits for its end.
fn job_ends(h: &Harness, job: RunId) {
    fs::write(root(h).join("go"), "").unwrap();
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(3), .. }
    ));
}

/// The hold `holder`'s session sees now.
fn hold_of(h: &Harness, holder: &str) -> Option<String> {
    h.list_as(holder).hold
}

/// The holds the progress lines of one wait on run `id` by `holder` showed, within one second.
fn wait_holds(h: &Harness, holder: &str, id: RunId) -> Vec<Option<String>> {
    let mut holds = Vec::new();
    h.client()
        .wait(&h.creds[holder], id, Some(1), |progress| {
            if let Reply::Waiting { hold, .. } = progress {
                holds.push(hold.clone());
            }
        })
        .unwrap();
    holds
}

#[test]
fn beside_a_live_job_a_third_run_waits_and_starts_when_one_of_two_ends() {
    let (h, slots) = harness(true, |_| {});
    let job = job_runs(&h);
    let a = h.submit("ada", "k1");
    let b = h.submit("bo", "k1");
    assert_eq!(h.wait_starts(2), vec![a, b]);
    let c = h.submit("cy", "k1");
    let reason = beside_job_hold(2);
    until("the limit's hold", || {
        hold_of(&h, "cy").as_deref() == Some(&reason)
    });
    assert!(
        wait_holds(&h, "cy", c)
            .iter()
            .any(|hold| hold.as_deref() == Some(&reason)),
        "a waiting client hears the reason"
    );
    assert_eq!(h.runner.starts(), vec![a, b], "the third waits");
    assert_eq!(slots.state.lock().unwrap().live(), 2);
    let held: Vec<Value> = audit_of(&h, "held")
        .into_iter()
        .filter(|line| line["reason"] == reason.as_str())
        .collect();
    assert_eq!(held.len(), 1, "audited once: {held:?}");
    let detail = held[0]["detail"].as_str().unwrap();
    assert!(
        detail.contains("live=2/2 max_runs_beside_job=2"),
        "{detail}"
    );
    assert!(detail.contains("operator job gate"), "{detail}");
    h.runner.finish(a);
    assert_eq!(h.wait_starts(3), vec![a, b, c]);
    assert!(!meta(&h, job).state.is_finished(), "the job still runs");
    for run in [b, c] {
        assert!(h.runner.is_live(run), "a live run is never stopped");
    }
    job_ends(&h, job);
    for run in [b, c] {
        h.runner.finish(run);
    }
}

#[test]
fn beside_a_live_job_a_waiting_run_starts_when_the_job_ends() {
    let (h, _slots) = harness(true, |_| {});
    let job = job_runs(&h);
    let a = h.submit("ada", "k1");
    let b = h.submit("bo", "k1");
    assert_eq!(h.wait_starts(2), vec![a, b]);
    let c = h.submit("cy", "k1");
    let d = h.submit("di", "k1");
    until("the limit's hold", || {
        hold_of(&h, "cy").as_deref() == Some(beside_job_hold(2).as_str())
    });
    job_ends(&h, job);
    assert_eq!(
        h.wait_starts(4),
        vec![a, b, c, d],
        "max_runs is the limit again"
    );
    let e = h.submit("ed", "k1");
    until("the slots' own hold", || {
        hold_of(&h, "ed").as_deref() == Some("all 4 slots busy")
    });
    assert_eq!(h.runner.starts().len(), 4);
    for run in [a, b, c, d] {
        h.runner.finish(run);
    }
    assert_eq!(h.wait_starts(5)[4], e);
    h.runner.finish(e);
}

#[test]
fn with_no_job_live_four_runs_go_on() {
    let (h, _slots) = harness(true, |_| {});
    let runs: Vec<RunId> = LANES[..4].iter().map(|lane| h.submit(lane, "k1")).collect();
    assert_eq!(h.wait_starts(4), runs);
    let e = h.submit("ed", "k1");
    until("the slots' own hold", || {
        hold_of(&h, "ed").as_deref() == Some("all 4 slots busy")
    });
    for run in runs {
        h.runner.finish(run);
    }
    assert_eq!(h.wait_starts(5)[4], e);
    h.runner.finish(e);
}

#[test]
fn the_plain_heavy_run_locks_count_and_a_count_not_read_holds() {
    let (h, slots) = harness(true, |_| {});
    slots.state.lock().unwrap().old_route = 1;
    let job = job_runs(&h);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let b = h.submit("bo", "k1");
    let reason = beside_job_hold(2);
    until("the limit's hold", || {
        hold_of(&h, "bo").as_deref() == Some(&reason)
    });
    {
        let mut state = slots.state.lock().unwrap();
        state.old_route = 0;
        state.unreadable = true;
    }
    h.runner.finish(a);
    until("a's end", || !h.runner.is_live(a));
    // Doubt holds: the count cannot be read, so nothing is admitted.
    thread::sleep(Duration::from_millis(300));
    assert_eq!(h.runner.starts(), vec![a]);
    assert_eq!(hold_of(&h, "bo").as_deref(), Some(reason.as_str()));
    slots.state.lock().unwrap().unreadable = false;
    assert_eq!(h.wait_starts(2), vec![a, b]);
    job_ends(&h, job);
    h.runner.finish(b);
}

#[test]
fn a_strict_job_holds_every_run_as_before_and_sets_no_limit() {
    let (h, _slots) = harness(false, |_| {});
    let job = job_runs(&h);
    let a = h.submit("ada", "k1");
    until("the strict job's hold", || {
        hold_of(&h, "ada").as_deref() == Some(JOB_RUNS)
    });
    assert!(h.runner.starts().is_empty());
    job_ends(&h, job);
    let rest: Vec<RunId> = LANES[1..4]
        .iter()
        .map(|lane| h.submit(lane, "k1"))
        .collect();
    let started = h.wait_starts(4);
    assert_eq!(started[0], a);
    assert_eq!(started[1..], rest[..]);
    for run in started {
        h.runner.finish(run);
    }
}

#[test]
fn the_configs_own_value_is_the_limit() {
    let (h, _slots) = harness(true, |config| config.max_runs_beside_job = Some(3));
    let job = job_runs(&h);
    let runs: Vec<RunId> = LANES[..3].iter().map(|lane| h.submit(lane, "k1")).collect();
    assert_eq!(h.wait_starts(3), runs);
    let d = h.submit("di", "k1");
    let reason = beside_job_hold(3);
    until("the limit's hold", || {
        hold_of(&h, "di").as_deref() == Some(&reason)
    });
    h.runner.finish(runs[0]);
    assert_eq!(h.wait_starts(4)[3], d);
    job_ends(&h, job);
    for run in runs[1..].iter().chain([&d]) {
        h.runner.finish(*run);
    }
}

/// Every audit line named `event`.
fn audit_of(h: &Harness, event: &str) -> Vec<Value> {
    let text = fs::read_to_string(h.config.state_dir.join(AUDIT_FILE)).unwrap_or_default();
    text.lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|line| line["event"] == event)
        .collect()
}
