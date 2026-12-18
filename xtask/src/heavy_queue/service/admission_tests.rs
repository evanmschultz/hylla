//! An admission whose store write fails part way, at each side of the lock-line write and of the
//! spawning write, through the store's test-only write seam: the run ends for its client, its
//! slot claim is kept and accounted for across a restart, it never starts, nothing is released
//! twice, the failure is audited once, and another holder's run goes on in the other slot. A
//! write that fails before any slot is taken ends the run with no claim and stalls nothing. An end
//! the store cannot record still reaches its client and frees its holder. A second key from a
//! holder whose run ended ok is queued fresh and runs. A run whose admitted
//! request the service lost ends cancelled, with an audit line and an ended notice. A scheduler
//! thread that panics mid-admission, outside every guarded slot call, ends every waiter, keeps the
//! head's claim and denies later submits. A slot take that panics leaves a claim with no slot,
//! which the next start names once. A run whose jobs cap or environment changes between its
//! submit and its turn is refused at dispatch with no slot taken, with one ended notice. A dispatch
//! read that blocks lets other sessions list and read results, and a head that leaves the queue
//! or a stop that comes while its read blocks starts nothing. A fact the reader cannot read, at
//! submit or at dispatch, reaches the requester as a fixed reason and the audit log in full. On
//! real facts, nothing a requester receives (its submit reply, wait lines, end, result, list rows
//! and notices) names a marker, a path or a slot, and a held slot shows only the fixed capacity
//! text. The reconcile and spawn-not-attempted tests share this harness.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use tempfile::TempDir;

use super::*;
use crate::heavy_queue::command_runner::KeptPipe;
use crate::heavy_queue::config::RunEnv;
use crate::heavy_queue::facts::GitFactsReader;
use crate::heavy_queue::identity::testing::TestIssuer;
use crate::heavy_queue::identity::{GrantRef, Refused};
use crate::heavy_queue::outbox::NOTICES_DIR;
use crate::heavy_queue::owned::tests::once_free;
use crate::heavy_queue::protocol::{CAPACITY_HELD, Client};
use crate::heavy_queue::request::{
    CI_JOB_REFUSED, CUT_MARK, JobEnv, JobsCap, UNREADABLE_ENTRY_MAX, UNREADABLE_FACTS,
    own_build_folder,
};
use crate::heavy_queue::store::{FailWrite, WriteStep};
use crate::tauri_crates::TAURI_MANIFESTS;

const CHECK: &[&str] = &["cargo", "check", "--locked", "-p", "xtask"];
const PATIENCE: Duration = Duration::from_secs(10);
/// The longest a client read may block, past the waits' own [`PATIENCE`], so a stuck service
/// fails a test in seconds.
const READ_LIMIT: Duration = Duration::from_secs(15);
/// How often a wait hears a progress line on the real-facts harness, so a bounded wait of one
/// second hears many.
const STATUS_SHORT: Duration = Duration::from_millis(50);

/// Starts nothing: records each start and keeps its completion until the test ends the run.
#[derive(Default)]
pub(super) struct KeepRunner {
    starts: Mutex<Vec<RunId>>,
    /// Every run each start was handed, in start order.
    pub(super) runs: Mutex<Vec<StartRun>>,
    live: Mutex<HashMap<RunId, Completion>>,
    /// When set, each start records this child (pid, pgid, start time) before it returns.
    pub(super) spawn: Mutex<Option<(i32, i32, u64)>>,
    /// What each start's spawn record returned, in start order.
    pub(super) spawn_results: Mutex<Vec<std::result::Result<(), String>>>,
    /// When set, the next spawn record's meta write fails, armed from inside the start so the
    /// admission's own spawning write is not the one that fails.
    pub(super) fail_spawn_write: Mutex<bool>,
    /// Errors the coming starts return, in order, after any spawn record, each with whether the
    /// start keeps its completion live instead of letting go of it.
    failures: Mutex<VecDeque<(StartError, bool)>>,
    /// When set, a cancel of a live run is accepted, once, and recorded; the test then ends the
    /// run. Unset, a cancel is refused as the default runner refuses it.
    pub(super) cancellable: Mutex<bool>,
    /// Every cancel accepted, in order.
    pub(super) cancels: Mutex<Vec<RunId>>,
    /// Every attested ask to stop one process of a run, in order: the run, the pid and its start.
    pub(super) pid_stops: Mutex<Vec<(RunId, i32, u64)>>,
    /// Every leftover stop the service asked for, in order.
    pub(super) leftover_stops: Mutex<Vec<RunId>>,
}

impl Runner for KeepRunner {
    fn start(&self, run: StartRun, done: Completion) -> std::result::Result<(), StartError> {
        let id = run.id;
        self.runs.lock().unwrap().push(run);
        let spawn = *self.spawn.lock().unwrap();
        if let Some((pid, pgid, start_time)) = spawn {
            if std::mem::take(&mut *self.fail_spawn_write.lock().unwrap()) {
                done.shared.lock().store.fail_next_write(FailWrite {
                    into: State::Spawning,
                    lock_line: false,
                    step: WriteStep::Meta,
                });
            }
            let recorded = done.spawned(pid, pgid, start_time);
            self.spawn_results.lock().unwrap().push(recorded);
        }
        let failure = self.failures.lock().unwrap().pop_front();
        if let Some((failure, keep)) = failure {
            if keep {
                self.live.lock().unwrap().insert(id, done);
            } else {
                drop(done);
            }
            self.starts.lock().unwrap().push(id);
            return Err(failure);
        }
        self.live.lock().unwrap().insert(id, done);
        // Last, so a test that sees the start also sees its spawn record and its live run.
        self.starts.lock().unwrap().push(id);
        Ok(())
    }

    fn cancel(&self, id: RunId) -> std::result::Result<(), String> {
        if !*self.cancellable.lock().unwrap() {
            return Err(format!("this runner cannot cancel run {id}"));
        }
        if !self.is_live(id) {
            return Err(format!("run {id} is not live here"));
        }
        let mut cancels = self.cancels.lock().unwrap();
        if cancels.contains(&id) {
            return Err(format!("run {id}: a cancel already won"));
        }
        cancels.push(id);
        Ok(())
    }

    fn stop_pid(&self, id: RunId, pid: i32, start_us: u64) -> std::result::Result<(), String> {
        if !self.is_live(id) {
            return Err(format!("run {id} is not live here"));
        }
        self.pid_stops.lock().unwrap().push((id, pid, start_us));
        Ok(())
    }

    fn stop_leftovers(&self, id: RunId) -> std::result::Result<(), String> {
        if !self.is_live(id) {
            return Err(format!("run {id} is not live here"));
        }
        self.leftover_stops.lock().unwrap().push(id);
        Ok(())
    }
}

impl KeepRunner {
    pub(super) fn starts(&self) -> Vec<RunId> {
        self.starts.lock().unwrap().clone()
    }

    /// Queues `failure` for a coming start: each start returns the oldest one still queued.
    pub(super) fn fail_next_start(&self, failure: StartError) {
        self.failures.lock().unwrap().push_back((failure, false));
    }

    /// Like [`KeepRunner::fail_next_start`], but the start keeps its completion live.
    pub(super) fn fail_next_start_keeping(&self, failure: StartError) {
        self.failures.lock().unwrap().push_back((failure, true));
    }

    /// Whether run `id` still has a completion the runner kept.
    pub(super) fn is_live(&self, id: RunId) -> bool {
        self.live.lock().unwrap().contains_key(&id)
    }

    fn take(&self, id: RunId) -> Completion {
        let done = self.live.lock().unwrap().remove(&id);
        done.unwrap_or_else(|| panic!("run {id} is not live"))
    }

    /// Ends a live run with exit 0, its work affirmed gone.
    pub(super) fn finish(&self, id: RunId) {
        self.take(id).exited_released(0);
    }

    /// Ends a live run with exit 0, its work not affirmed gone.
    pub(super) fn finish_held(&self, id: RunId, reason: &str) {
        self.take(id).exited_held(0, reason);
    }

    /// Ends a live run whose program exited 0 by itself and whose leftovers the service's stop
    /// reached, `pids` among them, as the command runner reports it: its work affirmed gone.
    pub(super) fn finish_leftovers_stopped(&self, id: RunId, pids: &[i32]) {
        let why = crate::heavy_queue::command_runner::leftovers_stopped_reason(pids);
        self.take(id).exited_noted(0, why, None);
    }

    /// Ends a live run as an accepted cancel whose program exited with `code`.
    pub(super) fn finish_cancelled(&self, id: RunId, code: Option<i32>) {
        self.take(id).cancelled_held(code, "cancelled");
    }

    /// Ends a live run as an accepted cancel that keeps its slot for `reason`, as the runner
    /// records a cancel whose own evidence keeps the claim too.
    pub(super) fn finish_cancelled_held(&self, id: RunId, reason: &str) {
        self.take(id).cancelled_held(Some(0), reason);
    }

    /// Ends a live run as the output bound's stop whose program died of the SIGTERM, as the
    /// command runner reports it.
    pub(super) fn finish_output_stopped(&self, id: RunId) {
        let held = crate::heavy_queue::fixture_runner::cancelled_reason(None);
        self.take(id)
            .output_stopped_held(Some(128 + libc::SIGTERM), false, held);
    }

    /// Ends a live run as the run limit's stop, `killed` when it outlived its SIGTERM and got its
    /// SIGKILL, as the command runner reports it.
    pub(super) fn finish_run_limited(&self, id: RunId, killed: bool) {
        let held = crate::heavy_queue::fixture_runner::cancelled_reason(None);
        let signal = if killed { libc::SIGKILL } else { libc::SIGTERM };
        self.take(id)
            .run_limited_held(Some(128 + signal), killed, held);
    }

    /// Has a live run's completion hear the runner's try at its SIGKILL for `cause`.
    pub(super) fn killed(
        &self,
        id: RunId,
        cause: crate::heavy_queue::command_runner::KillCause,
        tried: &std::result::Result<crate::heavy_queue::command_runner::KillProof, String>,
    ) {
        let live = self.live.lock().unwrap();
        let done = live
            .get(&id)
            .unwrap_or_else(|| panic!("run {id} is not live"));
        done.killed(cause, tried);
    }

    /// Has a live run's completion hear that its output passed `bound` at `size` bytes.
    pub(super) fn output_passed(&self, id: RunId, size: u64, bound: u64, signalled: bool) {
        // Out of the map while the completion takes the service's lock, so no lock is held
        // across it.
        let done = self.take(id);
        done.output_passed(size, bound, signalled, None);
        self.live.lock().unwrap().insert(id, done);
    }

    /// Has a live run's completion hear, through the runner's report trait, that `stop` read
    /// nothing of the process table for `tries` tries.
    pub(super) fn unenforced(
        &self,
        id: RunId,
        stop: crate::heavy_queue::command_runner::Unenforced,
        tries: u32,
    ) {
        // Out of the map while the completion takes the service's lock, so no lock is held
        // across it.
        let done = self.take(id);
        crate::heavy_queue::command_runner::RunReport::unenforced(&done, stop, tries);
        self.live.lock().unwrap().insert(id, done);
    }

    /// Has a live run's completion keep `pipe` as the read end of its held pipe, as the command
    /// runner hands it over before it ends a run kept for `no-eof`. A run ended kept for `no-eof`
    /// with no pipe kept stands for one whose watch failed at its end.
    pub(super) fn keep_pipe(&self, id: RunId, pipe: KeptPipe) {
        // Out of the map while the completion takes the service's lock, so no lock is held
        // across it.
        let done = self.take(id);
        done.keep_held_pipe(pipe);
        self.live.lock().unwrap().insert(id, done);
    }

    /// Has a live run's completion hear what still keeps its slot after its main program ended,
    /// through the runner's report trait.
    pub(super) fn settling(&self, id: RunId, view: crate::heavy_queue::command_runner::Settling) {
        // Out of the map while the completion takes the service's lock, so no lock is held
        // across it.
        let done = self.take(id);
        crate::heavy_queue::command_runner::RunReport::settling(&done, view);
        self.live.lock().unwrap().insert(id, done);
    }

    /// Lets go of a live run's completion with no end reported, as a runner that drops it does.
    pub(super) fn drop_live(&self, id: RunId) {
        drop(self.take(id));
    }

    /// Records a child for a live run after its start returned.
    pub(super) fn spawned_late(&self, id: RunId) -> std::result::Result<(), String> {
        let live = self.live.lock().unwrap();
        let done = live
            .get(&id)
            .unwrap_or_else(|| panic!("run {id} is not live"));
        done.spawned(7, 7, 1)
    }
}

/// The read end of a new pipe whose only write end is already closed, so it reads end of file at
/// once, as a run's held pipe does once nothing keeps it.
/// It is made under the runner's spawn lock, so no run's child inherits its write end before
/// close-on-exec is set on it.
pub(super) fn closed_pipe() -> KeptPipe {
    let spawning = crate::heavy_queue::command_runner::SPAWNING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (read, write) = std::io::pipe().unwrap();
    drop(write);
    drop(spawning);
    KeptPipe::new(OwnedFd::from(read)).unwrap()
}

/// The runs whose held pipe the service keeps a read end of.
pub(super) fn kept_pipes(h: &Harness) -> Vec<RunId> {
    let shared = &h.service.as_ref().unwrap().shared;
    let mut kept: Vec<RunId> = shared.lock().held_pipes.keys().copied().collect();
    kept.sort();
    kept
}

/// Two slots that are only names, with every take and release recorded.
#[derive(Default)]
pub(super) struct TwoSlots {
    pub(super) state: Mutex<SlotState>,
}

#[derive(Default)]
pub(super) struct SlotState {
    pub(super) held: [Option<String>; 2],
    pub(super) takes: Vec<(usize, String)>,
    pub(super) releases: Vec<String>,
    /// The next take finds no free slot, though one is.
    pub(super) none_once: bool,
    /// The next release fails and leaves its lock in place.
    pub(super) fail_release_once: bool,
    /// The next take finds this hold set since the hold check, as a take that rechecks the floor
    /// does, takes nothing, and leaves it as the hold.
    pub(super) hold_at_take: Option<String>,
    /// The hold every hold check reads until a test clears it.
    pub(super) hold: Option<String>,
    /// Takes write a whole holder line in heavy-run's form, as a restart's reconcile checks.
    pub(super) whole_lines: bool,
    /// The slots say their count, 2, so every slot held by a lost claim refuses new runs. Off
    /// unless a test turns it on, so a test of another rule keeps two lost claims queued.
    pub(super) counted: bool,
    /// The next take panics before it takes anything.
    pub(super) panic_take_once: bool,
    /// Every search of the locks fails, as one over a lock that cannot be read, until a test
    /// clears it.
    pub(super) find_fails: bool,
    /// The slots list their standing folders ([`Slots::standing`]): each held slot with its
    /// modified time and heavy-run's verdict, then each of `extra`. Off unless a test turns it on.
    pub(super) listed: bool,
    /// Each held slot's holder file modified time, in unix seconds, as a listing reads it.
    pub(super) modified: [Option<u64>; 2],
    /// What heavy-run's rule reads of each held slot, as a listing gives it.
    pub(super) old_route: [Option<OldRouteVerdict>; 2],
    /// Folders a listing finds standing beside the held slots.
    pub(super) extra: Vec<Standing>,
    /// Every listing fails to read every name and finds no folder, until a test clears it.
    pub(super) list_fails: bool,
    /// Every check of a slot's line fails, as one of a lock folder left with no holder file,
    /// until a test clears it.
    pub(super) holds_fails: bool,
    /// The hold each build volume's own check reads, as a volume under its floor, until a test
    /// clears it; a run on any other volume reads the plain hold. A hold on `disk` holds a run on
    /// every volume, as the real slots read `disk`'s floor first.
    pub(super) volume_holds: BTreeMap<PathBuf, String>,
    /// Each `own_live` a hold check or a take on a volume was given, in order.
    pub(super) own_live_seen: Vec<bool>,
    /// The config's `disk`, which the harness sets as the service starts.
    pub(super) disk: Option<PathBuf>,
}

impl SlotState {
    /// The hold a test set that holds a run on `volume`: `disk`'s first, then the volume's own.
    fn volume_hold(&self, volume: &Path) -> Option<&String> {
        let disk = self
            .disk
            .as_ref()
            .and_then(|disk| self.volume_holds.get(disk));
        disk.or_else(|| self.volume_holds.get(volume))
    }
}

pub(super) fn slot_path(i: usize) -> PathBuf {
    PathBuf::from(format!("/fake-slot-{i}"))
}

impl Slots for TwoSlots {
    fn hold_on(&self, volume: &Path, own_live: bool) -> Option<Hold> {
        let mut state = self.state.lock().unwrap();
        state.own_live_seen.push(own_live);
        let held = state.volume_hold(volume).cloned();
        drop(state);
        held.map(Hold::new).or_else(|| self.hold())
    }

    fn take_on(
        &self,
        holder: &str,
        cap: Option<u32>,
        volume: &Path,
        own_live: bool,
    ) -> std::result::Result<Option<(PathBuf, String)>, TakeError> {
        let mut state = self.state.lock().unwrap();
        state.own_live_seen.push(own_live);
        if state.volume_hold(volume).is_some() {
            return Ok(None);
        }
        drop(state);
        match cap {
            Some(cap) => self.take_within(holder, cap),
            None => self.take(holder),
        }
    }

    /// Both slots held, or the plain hold the slots' own words for every slot busy, whatever
    /// hold a test set on a volume.
    fn every_slot_busy(&self) -> bool {
        let state = self.state.lock().unwrap();
        state.held.iter().all(Option::is_some)
            || state.hold.as_ref().is_some_and(|reason| {
                crate::heavy_queue::lock_slots::is_all_busy(&Hold::new(reason.clone()))
            })
    }

    fn hold(&self) -> Option<Hold> {
        let state = self.state.lock().unwrap();
        if let Some(reason) = &state.hold {
            return Some(Hold::new(reason.clone()));
        }
        state
            .held
            .iter()
            .all(Option::is_some)
            .then(|| Hold::new("all 2 slots busy"))
    }

    fn take(&self, holder: &str) -> std::result::Result<Option<(PathBuf, String)>, TakeError> {
        let mut state = self.state.lock().unwrap();
        if std::mem::take(&mut state.panic_take_once) {
            // Let go of the lock first, so the panic leaves it usable.
            drop(state);
            panic!("made-up take panic");
        }
        if std::mem::take(&mut state.none_once) {
            return Ok(None);
        }
        if let Some(reason) = state.hold_at_take.take() {
            state.hold = Some(reason);
            return Ok(None);
        }
        let Some(i) = state.held.iter().position(Option::is_none) else {
            return Ok(None);
        };
        let line = if state.whole_lines {
            format!("{holder} pid=1 token=0000000000000001\n")
        } else {
            format!("{holder} pid=1")
        };
        state.held[i] = Some(line.clone());
        state.takes.push((i, line.clone()));
        Ok(Some((slot_path(i), line)))
    }

    fn release(&self, slot: &Path, line: &str) -> std::result::Result<(), String> {
        let mut state = self.state.lock().unwrap();
        if std::mem::take(&mut state.fail_release_once) {
            // As the production slots word it: the slot's path and every line found in a lock.
            return Err(format!(
                "left {} in place: its holder file reads {:?}, not the run's line",
                slot.display(),
                state.held
            ));
        }
        let i = state
            .held
            .iter()
            .position(|held| held.as_deref() == Some(line))
            .ok_or_else(|| format!("no slot holds {line:?}"))?;
        if slot != slot_path(i) {
            return Err(format!("{line:?} is in slot {i}, not {}", slot.display()));
        }
        state.held[i] = None;
        state.releases.push(line.to_string());
        Ok(())
    }

    fn holds(&self, slot: &Path, line: &str) -> std::result::Result<bool, String> {
        let state = self.state.lock().unwrap();
        if state.holds_fails {
            return Err(format!(
                "the lock folder {} stands with no holder file",
                slot.display()
            ));
        }
        Ok((0..state.held.len())
            .any(|i| slot == slot_path(i) && state.held[i].as_deref() == Some(line)))
    }

    fn find_line(
        &self,
        owns: &dyn Fn(&str) -> bool,
    ) -> std::result::Result<Option<(PathBuf, String)>, String> {
        let state = self.state.lock().unwrap();
        if state.find_fails {
            return Err("cannot read /fake-slot-0: made-up read error".to_string());
        }
        let found = state.held.iter().enumerate().find_map(|(i, held)| {
            let line = held.as_deref().filter(|line| owns(line))?;
            Some((slot_path(i), line.to_string()))
        });
        Ok(found)
    }

    fn count(&self) -> Option<usize> {
        self.state.lock().unwrap().counted.then_some(2)
    }

    fn standing(&self) -> Option<StandingRead> {
        let state = self.state.lock().unwrap();
        if !state.listed {
            return None;
        }
        if state.list_fails {
            return Some(StandingRead {
                folders: Vec::new(),
                whole: Err("cannot read /fake-slot-0: made-up read error".to_string()),
            });
        }
        let mut folders: Vec<Standing> = state
            .held
            .iter()
            .enumerate()
            .filter_map(|(i, held)| {
                Some(Standing {
                    slot: slot_path(i),
                    holder: HolderRead::Line(held.clone()?),
                    modified: state.modified[i],
                    old_route: state.old_route[i].clone(),
                })
            })
            .collect();
        folders.extend(state.extra.iter().cloned());
        Some(StandingRead {
            folders,
            whole: Ok(()),
        })
    }
}

/// A process table that is only a map: every group not listed reads empty, every pid not listed
/// is gone, a pid in `start_errnos` cannot be read, and a group in `unreadable` cannot be read
/// whole. Output and hold files read as `outputs` and `holds` say. A SIGTERM is noted in `terms`
/// and reaches a real group only when it is in `own`.
#[derive(Default)]
pub(super) struct FakeProcesses {
    pub(super) state: Mutex<ProcState>,
}

#[derive(Default)]
pub(super) struct ProcState {
    /// Each listed group's members.
    pub(super) groups: HashMap<i32, Vec<i32>>,
    /// Each live pid's start time.
    pub(super) starts: HashMap<i32, u64>,
    /// The groups whose listing cannot be read whole.
    pub(super) unreadable: Vec<i32>,
    /// Each pid whose start time cannot be read, with the errno its reading gives.
    pub(super) start_errnos: HashMap<i32, i32>,
    /// Every group a SIGTERM went to, in order.
    pub(super) terms: Vec<i32>,
    /// The groups of the test's own children: only these get a real SIGTERM.
    pub(super) own: Vec<i32>,
    /// How a run's output file reads.
    pub(super) outputs: OutputProbe,
    /// How a run's hold file reads.
    pub(super) holds: HoldProbe,
    /// How many times a hold file was read.
    pub(super) hold_reads: usize,
}

/// How the stand-in table reads a run's output file.
#[derive(Default, Clone, Copy)]
pub(super) enum OutputProbe {
    /// Every output file reads free, so a test that makes no output file keeps its proof.
    #[default]
    Free,
    /// The real probe of the file's lock.
    Real,
    /// Every output file reads held, as while a process outside the run's group keeps it.
    Held,
}

/// How the stand-in table reads a run's hold file.
#[derive(Default, Clone)]
pub(super) enum HoldProbe {
    /// Every hold file reads free, so a test that makes no hold file keeps its proof.
    #[default]
    Free,
    /// Every hold file reads held, as while a process outside the run's group keeps it locked.
    Held,
    /// Every probe fails with this error, as the real probe gives it.
    Fails(String),
    /// The real probe of the file's lock.
    Real,
    /// The next `held` reads give held, and every later one fails with `then`: a hold file
    /// replaced between two reads.
    HeldThenFails { held: usize, then: String },
}

impl Processes for FakeProcesses {
    fn group_is_empty(&self, pgid: i32) -> Option<bool> {
        let state = self.state.lock().unwrap();
        if state.unreadable.contains(&pgid) {
            return None;
        }
        Some(state.groups.get(&pgid).is_none_or(Vec::is_empty))
    }

    fn start_time(&self, pid: i32) -> std::result::Result<Option<u64>, i32> {
        let state = self.state.lock().unwrap();
        match state.start_errnos.get(&pid) {
            Some(&errno) => Err(errno),
            None => Ok(state.starts.get(&pid).copied()),
        }
    }

    fn output_free(&self, path: &Path) -> std::result::Result<bool, String> {
        let outputs = self.state.lock().unwrap().outputs;
        match outputs {
            OutputProbe::Free => Ok(true),
            OutputProbe::Real => crate::heavy_queue::command_runner::output_free_at(path),
            OutputProbe::Held => Ok(false),
        }
    }

    fn hold_free(&self, path: &Path) -> std::result::Result<bool, String> {
        let holds = {
            let mut state = self.state.lock().unwrap();
            state.hold_reads += 1;
            match &mut state.holds {
                HoldProbe::HeldThenFails { held, .. } if *held > 0 => {
                    *held -= 1;
                    HoldProbe::Held
                }
                HoldProbe::HeldThenFails { then, .. } => HoldProbe::Fails(then.clone()),
                holds => holds.clone(),
            }
        };
        match holds {
            HoldProbe::Free => Ok(true),
            HoldProbe::Held => Ok(false),
            HoldProbe::Fails(e) => Err(e),
            HoldProbe::Real => crate::heavy_queue::command_runner::hold_free_at(path),
            HoldProbe::HeldThenFails { .. } => unreachable!("read as held or failed above"),
        }
    }

    fn terminate_group(&self, pgid: i32) -> std::result::Result<(), i32> {
        let mut state = self.state.lock().unwrap();
        state.terms.push(pgid);
        if state.own.contains(&pgid) {
            crate::heavy_queue::command_runner::terminate_group(pgid)
        } else {
            Ok(())
        }
    }
}

/// Blocks the first facts read made after it is armed, until the test lets that read go.
#[derive(Default)]
pub(super) struct ReadGate {
    /// What the next read blocks on, while armed.
    armed: Mutex<Option<mpsc::Receiver<()>>>,
    /// The holder of each request a read blocked on, in order.
    blocked: Mutex<Vec<String>>,
    /// The holder of each request read, armed or not, in order.
    reads: Mutex<Vec<String>>,
}

/// Lets the read an armed [`ReadGate`] blocks go when released or dropped, so a test that fails
/// never leaves the scheduler blocked and the harness can stop.
pub(super) struct Release(mpsc::Sender<()>);

impl Release {
    pub(super) fn release(self) {
        let _ = self.0.send(());
    }
}

impl ReadGate {
    /// The next read blocks until the returned [`Release`] is released or dropped.
    pub(super) fn arm(&self) -> Release {
        let (tx, rx) = mpsc::channel();
        *self.armed.lock().unwrap() = Some(rx);
        Release(tx)
    }

    fn pass(&self, request: &Request) {
        self.reads.lock().unwrap().push(request.holder.clone());
        let armed = self.armed.lock().unwrap().take();
        if let Some(rx) = armed {
            self.blocked.lock().unwrap().push(request.holder.clone());
            // A dropped sender ends the wait too.
            let _ = rx.recv();
        }
    }

    /// How many facts reads of `holder`'s requests were made, submit reads included.
    pub(super) fn reads_of(&self, holder: &str) -> usize {
        self.reads
            .lock()
            .unwrap()
            .iter()
            .filter(|h| *h == holder)
            .count()
    }

    /// The holders of the reads blocked so far, once there are `n`, within a bound.
    pub(super) fn wait_blocked(&self, n: usize) -> Vec<String> {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let blocked = self.blocked.lock().unwrap().clone();
            if blocked.len() >= n {
                return blocked;
            }
            assert!(
                Instant::now() < deadline,
                "{n} blocked reads never came; got {blocked:?}"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Every lane is a worktree with its own build folder, capped at the harness's `jobs`.
struct LaneFacts {
    main: PathBuf,
    worktrees: Vec<PathBuf>,
    jobs: Arc<Mutex<u32>>,
    lang: Arc<Mutex<String>>,
    unreadable: Arc<Mutex<Vec<String>>>,
    gate: Arc<ReadGate>,
}

impl FactsReader for LaneFacts {
    fn read(&self, config: &Config, request: &Request) -> Facts {
        // A lane's identity read asks for no run, so the gate sees only the reads of runs.
        if !request.argv.is_empty() {
            self.gate.pass(request);
        }
        let checkout = request.checkout.canonicalize().ok();
        // The lane's own folder on the first build volume that holds it, else on `disk`.
        let build_folder = checkout.as_ref().and_then(|c| {
            let on = |volume: &Path| own_build_folder(volume, c);
            config
                .build_volumes()
                .iter()
                .filter_map(|volume| on(volume))
                .find(|folder| folder.is_dir())
                .or_else(|| on(&config.disk))
        });
        let build_folder_is_dir = build_folder.as_ref().is_some_and(|b| b.is_dir());
        let mut service_env = vec![("LANG".to_string(), self.lang.lock().unwrap().clone())];
        // An operator run's Cargo home must be known; the stand-in runner starts nothing, so no
        // folder is made there.
        if config.run_env == RunEnv::Operator {
            let home = self.main.join("home").display().to_string();
            service_env.push(("HOME".to_string(), home));
        }
        let job = checkout
            .clone()
            .map(|cwd| JobEnv::new(config, request, cwd, &service_env))
            .ok_or_else(|| "the checkout does not resolve".to_string());
        // The harness's lanes are canonical worktree paths, so each resolves to itself.
        let bound = checkout
            .clone()
            .filter(|c| self.worktrees.contains(c))
            .ok_or_else(|| "is named by no worktree admin folder of this repository".into());
        Facts {
            main_checkout: self.main.clone(),
            checkout,
            worktrees: self.worktrees.clone(),
            gate_marked: false,
            build_folder,
            build_folder_is_dir,
            // Every Tauri crate reads as fit, so a Tauri run's admission turns on the service.
            tauri_crates: TAURI_MANIFESTS.iter().map(|(m, _)| (*m, Ok(()))).collect(),
            config_jobs: Ok(JobsCap {
                jobs: *self.jobs.lock().unwrap(),
                from: PathBuf::from(".hylla/cargo-build.toml"),
            }),
            unreadable: self.unreadable.lock().unwrap().clone(),
            identity_unreadable: false,
            service_env,
            job,
            // No harness run is a playwright run, so its program is never looked for.
            playwright: Err("not read".into()),
            bound,
            holder_unproven: None,
            // The stand-in runner starts nothing, so nothing needs a dependency.
            dependency_inputs: Ok(()),
        }
    }
}

/// The harness's grant check unless a test gives its own. A lane and a credential of
/// [`TestIssuer::issue`] have no grant, so the service never asks it; a grant it is asked about
/// anyway is refused.
struct NoGrants;

impl GrantCheck for NoGrants {
    fn holds(&self, _session_id: &str, _grant: &GrantRef) -> std::result::Result<(), Refused> {
        Err(Refused("the harness binds no grant".into()))
    }
}

// Fields drop in order: the service stops before its temporary folder goes.
pub(super) struct Harness {
    pub(super) service: Option<Service>,
    root: PathBuf,
    pub(super) lanes: BTreeMap<String, PathBuf>,
    pub(super) config: Config,
    pub(super) runner: Arc<KeepRunner>,
    pub(super) slots: Arc<TwoSlots>,
    /// The process table the console reads.
    pub(super) processes: Arc<FakeProcesses>,
    /// The slots the service uses in place of [`TwoSlots`], when a test gives its own.
    pub(super) other_slots: Option<Arc<dyn Slots>>,
    /// The facts reader the service uses in place of [`LaneFacts`], when a test gives its own.
    other_facts: Option<Arc<dyn FactsReader>>,
    issuer: Arc<TestIssuer>,
    /// The grant check the service asks, [`NoGrants`] unless a test gives its own.
    grant_check: Arc<dyn GrantCheck>,
    /// How each holder asks: by its lane's checkout, unless a test gives it a credential.
    pub(super) creds: BTreeMap<String, Requester>,
    /// The jobs cap every lane's facts read, 6 until a test changes it.
    pub(super) jobs: Arc<Mutex<u32>>,
    /// The service's `LANG` every lane's facts read, `C` until a test changes it.
    pub(super) lang: Arc<Mutex<String>>,
    /// What every lane's facts read could not read, nothing until a test sets it.
    pub(super) unreadable: Arc<Mutex<Vec<String>>>,
    /// Blocks a facts read once a test arms it.
    pub(super) gate: Arc<ReadGate>,
    /// How often a waiting client hears a progress line.
    pub(super) status_every: Duration,
    /// Whether the scheduler frees a leftover claim on its own. Off unless a test turns it on
    /// before the service starts, so a test of the console's reconcile drives every free itself.
    pub(super) leftover_tick: bool,
    /// The bound of an output no owner reads, [`command_runner::OUTPUT_MAX`] unless a test makes
    /// it small before the service starts.
    ///
    /// [`command_runner::OUTPUT_MAX`]: crate::heavy_queue::command_runner::OUTPUT_MAX
    pub(super) output_max: u64,
    _tmp: TempDir,
}

impl Harness {
    pub(super) fn start(holders: &[&str]) -> Self {
        let mut h = Self::unstarted(holders);
        h.serve();
        h
    }

    /// Starts the service on the slots `slots` makes from the harness's own folder and config,
    /// in place of [`TwoSlots`].
    pub(super) fn start_with_slots(
        holders: &[&str],
        slots: impl FnOnce(&Path, &Config) -> Arc<dyn Slots>,
    ) -> Self {
        let mut h = Self::unstarted(holders);
        h.other_slots = Some(slots(&h.root, &h.config));
        h.serve();
        h
    }

    /// Starts the service on the facts reader `facts` makes from the harness's own folder and
    /// config, in place of [`LaneFacts`], with a progress line every [`STATUS_SHORT`].
    pub(super) fn start_with_facts(
        holders: &[&str],
        facts: impl FnOnce(&Path, &Config) -> Arc<dyn FactsReader>,
    ) -> Self {
        let mut h = Self::unstarted(holders);
        h.other_facts = Some(facts(&h.root, &h.config));
        h.status_every = STATUS_SHORT;
        h.serve();
        h
    }

    /// Starts the service on the harness's config as `edit` changes it, given the harness's own
    /// folder, and checked as a parsed config is, with a progress line every [`STATUS_SHORT`].
    pub(super) fn start_edited(holders: &[&str], edit: impl FnOnce(&Path, &mut Config)) -> Self {
        Self::start_edited_with_grants(holders, Arc::new(NoGrants), edit)
    }

    /// As [`Harness::start_edited`], with `check` as the service's grant check.
    pub(super) fn start_edited_with_grants(
        holders: &[&str],
        check: Arc<dyn GrantCheck>,
        edit: impl FnOnce(&Path, &mut Config),
    ) -> Self {
        let mut h = Self::unstarted(holders);
        h.grant_check = check;
        edit(&h.root, &mut h.config);
        h.config = h.config.clone().checked().unwrap();
        h.status_every = STATUS_SHORT;
        h.serve();
        h
    }

    /// Starts the service with `check` as its grant check, each holder asking with a credential
    /// bound to the grant `grants` gives for it, or by its lane where it gives none.
    pub(super) fn start_with_grants(
        holders: &[&str],
        check: Arc<dyn GrantCheck>,
        grants: impl Fn(&str) -> Option<GrantRef>,
    ) -> Self {
        let mut h = Self::unstarted(holders);
        h.grant_check = check;
        for holder in holders {
            if let Some(grant) = grants(holder) {
                let session = format!("{holder}-requester");
                let credential = h.issuer.issue_granted(&session, holder, grant).unwrap();
                h.creds
                    .insert(holder.to_string(), Requester::Credential(credential));
            }
        }
        h.serve();
        h
    }

    /// A new credential for `session_id`, assigned `holder`, bound to `grant`.
    pub(super) fn issue_granted(
        &self,
        session_id: &str,
        holder: &str,
        grant: GrantRef,
    ) -> Credential {
        self.issuer
            .issue_granted(session_id, holder, grant)
            .unwrap()
    }

    /// A new credential for `session_id`, assigned `holder`, bound to no grant.
    pub(super) fn issue(&self, session_id: &str, holder: &str) -> Credential {
        self.issuer.issue(session_id, holder).unwrap()
    }

    /// The issuer refuses `credential` from now on.
    pub(super) fn revoke(&self, credential: &Credential) {
        self.issuer.revoke(credential);
    }

    /// The issuer binds `credential` to `grant` from now on.
    pub(super) fn rebind(&self, credential: &Credential, grant: GrantRef) {
        self.issuer.rebind(credential, grant);
    }

    /// `name`'s credential: the one a test gave it, or else a new one bound to no grant, for a
    /// holder that asks by its lane and so has none.
    pub(super) fn credential(&self, name: &str) -> Credential {
        match self.creds.get(name) {
            Some(Requester::Credential(credential)) => credential.clone(),
            _ => self.issue(&format!("{name}-session"), name),
        }
    }

    /// The harness with its folders and config made and no service started, so a test can lay
    /// out a state folder first.
    pub(super) fn unstarted(holders: &[&str]) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let disk = root.join("disk");
        fs::create_dir_all(root.join("main")).unwrap();
        let issuer = Arc::new(TestIssuer::new());
        let mut lanes = BTreeMap::new();
        let mut creds = BTreeMap::new();
        // A lane's folder name is its holder.
        for holder in holders {
            let lane = root.join("lanes").join(holder);
            fs::create_dir_all(&lane).unwrap();
            fs::create_dir_all(disk.join(format!("hylla-build-{holder}"))).unwrap();
            lanes.insert(holder.to_string(), lane.clone());
            creds.insert(holder.to_string(), Requester::Checkout(lane));
        }
        let text = format!(
            "disk = \"{disk}\"\n\
             floor_gib = 25\n\
             gate_marker = \"{root}/gate-e2e-running\"\n\
             state_dir = \"{root}/state\"\n\
             path = \"/opt/homebrew/opt/python@3.14/libexec/bin:/usr/bin:/bin\"\n\
             cargo = \"{root}/no-such-cargo\"\n\
             node_bin = \"{root}/no-such-node-bin\"\n\
             ci_jobs = [\"lint\"]\n\
             lane_notice_card = \"lanes-card\"\n",
            disk = disk.display(),
            root = root.display(),
        );
        let config = Config::parse(&text).unwrap();
        Self {
            service: None,
            root,
            lanes,
            config,
            runner: Arc::new(KeepRunner::default()),
            slots: Arc::new(TwoSlots::default()),
            processes: Arc::new(FakeProcesses::default()),
            other_slots: None,
            other_facts: None,
            issuer,
            grant_check: Arc::new(NoGrants),
            creds,
            jobs: Arc::new(Mutex::new(6)),
            lang: Arc::new(Mutex::new("C".into())),
            unreadable: Arc::new(Mutex::new(Vec::new())),
            gate: Arc::new(ReadGate::default()),
            status_every: protocol::STATUS_EVERY,
            leftover_tick: false,
            output_max: crate::heavy_queue::command_runner::OUTPUT_MAX,
            _tmp: tmp,
        }
    }

    pub(super) fn parts(&self) -> Parts {
        let main = self.root.join("main");
        let mut worktrees: Vec<PathBuf> = self.lanes.values().cloned().collect();
        worktrees.push(main.clone());
        Parts {
            config: self.config.clone(),
            runner: Arc::clone(&self.runner) as Arc<dyn Runner>,
            slots: self
                .other_slots
                .clone()
                .unwrap_or_else(|| Arc::clone(&self.slots) as Arc<dyn Slots>),
            facts: self.other_facts.clone().unwrap_or_else(|| {
                Arc::new(LaneFacts {
                    main,
                    worktrees,
                    jobs: Arc::clone(&self.jobs),
                    lang: Arc::clone(&self.lang),
                    unreadable: Arc::clone(&self.unreadable),
                    gate: Arc::clone(&self.gate),
                }) as Arc<dyn FactsReader>
            }),
            issuer: Arc::clone(&self.issuer) as Arc<dyn Issuer>,
            grant_check: Arc::clone(&self.grant_check),
            peer_uid: None,
            status_every: self.status_every,
        }
    }

    pub(super) fn serve(&mut self) {
        self.slots.state.lock().unwrap().disk = Some(self.config.disk.clone());
        // A stopped service's connection threads may hold its store or its outbox for a moment
        // after the stop.
        let service = once_free("the service never started", || {
            start_reading(
                self.parts(),
                Arc::clone(&self.processes) as Arc<dyn Processes>,
                Tick {
                    frees_leftovers: self.leftover_tick,
                    output_max: self.output_max,
                },
            )
        });
        self.service = Some(service);
    }

    pub(super) fn restart(&mut self) {
        self.service.take().unwrap().stop();
        self.serve();
    }

    /// Restarts as after a crash of the whole process: the runner's live runs go with the
    /// stopped service, and with them their hold on its store.
    pub(super) fn restart_after_crash(&mut self) {
        self.service.take().unwrap().stop();
        self.runner.live.lock().unwrap().clear();
        self.serve();
    }

    /// Fails one chosen write of the running service's store.
    pub(super) fn fail_next_write(&self, at: FailWrite) {
        let service = self.service.as_ref().unwrap();
        service.shared.lock().store.fail_next_write(at);
    }

    /// Panics at one chosen write of the running service's store, on the thread that makes it.
    pub(super) fn panic_next_write(&self, at: FailWrite) {
        let service = self.service.as_ref().unwrap();
        service.shared.lock().store.panic_next_write(at);
    }

    /// Fails the running service's next record of a released lock.
    pub(super) fn fail_next_mark_released(&self) {
        let service = self.service.as_ref().unwrap();
        service.shared.lock().store.fail_next_mark_released();
    }

    pub(super) fn client(&self) -> Client {
        let client = Client::connect(self.service.as_ref().unwrap().socket()).unwrap();
        client.set_read_timeout(Some(READ_LIMIT)).unwrap();
        client
    }

    /// The submit of `holder`'s lane under `key`, as every harness submit sends it.
    pub(super) fn submit_op(&self, holder: &str, key: &str) -> Op {
        Op::Submit {
            key: key.into(),
            checkout: self.lanes[holder].clone(),
            argv: CHECK.iter().map(|a| a.to_string()).collect(),
            env: BTreeMap::new(),
        }
    }

    pub(super) fn submit(&self, holder: &str, key: &str) -> RunId {
        let op = self.submit_op(holder, key);
        match self.client().call(&op).unwrap() {
            Reply::Submitted { id, .. } => id,
            other => panic!("not submitted: {other:?}"),
        }
    }

    /// The run's end, within a bound so a run that never ends fails the test in seconds.
    pub(super) fn wait(&self, holder: &str, id: RunId) -> Reply {
        self.client()
            .wait(&self.creds[holder], id, Some(PATIENCE.as_secs()), |_| {})
            .unwrap()
    }

    pub(super) fn list(&self) -> ListView {
        let op = Op::List {
            from: self.creds.values().next().unwrap().clone(),
        };
        match self.client().call(&op).unwrap() {
            Reply::List { view } => *view,
            other => panic!("list gave {other:?}"),
        }
    }

    /// The queue as `holder`'s session sees it.
    pub(super) fn list_as(&self, holder: &str) -> ListView {
        let op = Op::List {
            from: self.creds[holder].clone(),
        };
        match self.client().call(&op).unwrap() {
            Reply::List { view } => *view,
            other => panic!("{holder}: list gave {other:?}"),
        }
    }

    /// How many ended notices of run `id` its holder's notices hold. A notice addressed to several
    /// sessions counts once: its copies ([`EventId::to`]) are left out.
    pub(super) fn ended_notices(&self, holder: &str, id: RunId) -> usize {
        let op = Op::Notices {
            from: self.creds[holder].clone(),
        };
        match self.client().call(&op).unwrap() {
            Reply::Notices { records } => records
                .iter()
                .filter(|r| r.event.run == id && r.event.kind == EventKind::Ended)
                .filter(|r| !r.event.id.0.contains("/to/"))
                .count(),
            other => panic!("{holder}: notices gave {other:?}"),
        }
    }

    pub(super) fn audit_events(&self, event: &str, id: RunId) -> usize {
        let text = fs::read_to_string(self.config.state_dir.join(AUDIT_FILE)).unwrap_or_default();
        text.lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|line| line["event"] == event && line["id"] == id.to_string())
            .count()
    }

    pub(super) fn wait_starts(&self, n: usize) -> Vec<RunId> {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let starts = self.runner.starts();
            if starts.len() >= n {
                return starts;
            }
            assert!(
                Instant::now() < deadline,
                "{n} starts never came; got {starts:?}"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
}

pub(super) fn held_ids(view: &ListView) -> Vec<RunId> {
    view.held.iter().map(|r| r.id).collect()
}

/// One failure point, then a restart on the same folder.
fn a_partial_write_keeps_one_claim(at: FailWrite) {
    let mut h = Harness::start(&["ada", "bo"]);
    h.fail_next_write(at);
    let a = h.submit("ada", "k1");
    match h.wait("ada", a) {
        // Whether the claim is kept depends on the failure point; the restart below shows it.
        Reply::End {
            id,
            state: State::Cancelled,
            code: None,
            reason: Some(reason),
            held: _,
        } if id == a => {
            assert_eq!(reason, ADMISSION_FAILED, "{at:?}");
            assert_failure_audited(&h, at);
        }
        other => panic!("{at:?}: the failed admission did not end its wait: {other:?}"),
    }
    let a_line = {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.takes.len(), 1, "{at:?}: {:?}", slots.takes);
        assert_eq!(slots.takes[0].0, 0);
        assert!(slots.releases.is_empty(), "{at:?}: {:?}", slots.releases);
        slots.takes[0].1.clone()
    };
    assert!(a_line.starts_with(&format!("ada run={a} ")), "{a_line}");
    assert_eq!(h.audit_events("admission-failed", a), 1, "{at:?}");
    let view = h.list();
    assert_eq!(held_ids(&view), vec![a], "{at:?}: {view:?}");
    assert_eq!(view.held[0].held.as_deref(), Some(CAPACITY_HELD), "{at:?}");
    assert!(
        !serde_json::to_string(&view).unwrap().contains(&a_line),
        "{at:?}: the requester's list names no lock line: {view:?}"
    );
    let a_meta = h
        .service
        .as_ref()
        .unwrap()
        .shared
        .lock()
        .store
        .meta(a)
        .unwrap()
        .unwrap();
    assert!(
        a_meta
            .held
            .as_deref()
            .is_some_and(|why| why.contains("kept")),
        "{at:?}: the operator's record keeps why: {a_meta:?}"
    );
    assert!(
        view.queued.is_empty() && view.running.is_empty(),
        "{view:?}"
    );

    // The failed head left the queue: another holder's run takes the other slot.
    let b = h.submit("bo", "k1");
    assert_eq!(h.wait_starts(1), vec![b], "{at:?}");
    h.runner.finish(b);
    assert!(matches!(
        h.wait("bo", b),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));

    h.restart();
    assert_eq!(
        h.audit_events("leftover", a),
        1,
        "{at:?}: one claim accounted for"
    );
    assert_eq!(
        h.audit_events("admission-failed", a),
        1,
        "{at:?}: audited once"
    );
    assert_eq!(held_ids(&h.list()), vec![a], "{at:?}");

    let b2 = h.submit("bo", "k2");
    assert_eq!(
        h.wait_starts(2),
        vec![b, b2],
        "{at:?}: no second start of {a}"
    );
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(
            slots.takes.iter().map(|(i, _)| *i).collect::<Vec<_>>(),
            vec![0, 1, 1],
            "{at:?}"
        );
        assert_eq!(slots.held[0].as_deref(), Some(a_line.as_str()), "{at:?}");
        assert!(
            !slots.releases.contains(&a_line),
            "{at:?}: {a}'s slot was released: {:?}",
            slots.releases
        );
    }
    h.runner.finish(b2);
    assert!(matches!(
        h.wait("bo", b2),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
    assert_eq!(h.slots.state.lock().unwrap().releases.len(), 2, "{at:?}");
}

#[test]
fn a_failed_meta_write_of_the_lock_line_keeps_one_claim() {
    a_partial_write_keeps_one_claim(FailWrite {
        into: State::Admitting,
        lock_line: true,
        step: WriteStep::Meta,
    });
}

#[test]
fn a_failed_key_write_of_the_lock_line_keeps_one_claim() {
    a_partial_write_keeps_one_claim(FailWrite {
        into: State::Admitting,
        lock_line: true,
        step: WriteStep::KeyRecord,
    });
}

#[test]
fn a_failed_meta_write_of_spawning_keeps_one_claim() {
    a_partial_write_keeps_one_claim(FailWrite {
        into: State::Spawning,
        lock_line: false,
        step: WriteStep::Meta,
    });
}

#[test]
fn a_failed_key_write_of_spawning_keeps_one_claim() {
    a_partial_write_keeps_one_claim(FailWrite {
        into: State::Spawning,
        lock_line: false,
        step: WriteStep::KeyRecord,
    });
}

/// A write that fails before any slot is taken, then a restart on the same folder.
fn a_failed_write_before_a_take_ends_the_run_with_no_claim(at: FailWrite, none_first: bool) {
    let mut h = Harness::start(&["ada", "bo"]);
    h.slots.state.lock().unwrap().none_once = none_first;
    h.fail_next_write(at);
    let a = h.submit("ada", "k1");
    match h.wait("ada", a) {
        Reply::End {
            id,
            state: State::Cancelled,
            code: None,
            reason: Some(reason),
            held: None,
        } if id == a => {
            assert_eq!(reason, ADMISSION_FAILED, "{at:?}");
            assert_failure_audited(&h, at);
        }
        other => panic!("{at:?}: the failed admission did not end its wait: {other:?}"),
    }
    assert!(h.slots.state.lock().unwrap().takes.is_empty(), "{at:?}");
    assert_eq!(h.audit_events("admission-failed", a), 1, "{at:?}");
    let view = h.list();
    assert!(view.held.is_empty(), "{at:?}: no claim is kept: {view:?}");
    assert!(
        view.queued.is_empty() && view.running.is_empty(),
        "{at:?}: {view:?}"
    );

    // Nothing behind the failed head stalls.
    let b = h.submit("bo", "k1");
    assert_eq!(h.wait_starts(1), vec![b], "{at:?}");
    h.runner.finish(b);
    assert!(matches!(
        h.wait("bo", b),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));

    h.restart();
    assert_eq!(
        h.audit_events("leftover", a),
        0,
        "{at:?}: no claim to account for"
    );
    assert_eq!(
        h.audit_events("admission-failed", a),
        1,
        "{at:?}: audited once"
    );
    let a2 = h.submit("ada", "k2");
    assert_eq!(h.wait_starts(2), vec![b, a2], "{at:?}: no start of {a}");
    h.runner.finish(a2);
    assert!(matches!(
        h.wait("ada", a2),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
    let slots = h.slots.state.lock().unwrap();
    assert_eq!(slots.takes.len(), 2, "{at:?}: {:?}", slots.takes);
    assert_eq!(slots.releases.len(), 2, "{at:?}: each take freed once");
    assert!(slots.held.iter().all(Option::is_none), "{at:?}");
}

#[test]
fn a_failed_meta_write_of_admitting_ends_the_run_with_no_claim() {
    a_failed_write_before_a_take_ends_the_run_with_no_claim(
        FailWrite {
            into: State::Admitting,
            lock_line: false,
            step: WriteStep::Meta,
        },
        false,
    );
}

#[test]
fn a_failed_key_write_of_admitting_ends_the_run_with_no_claim() {
    a_failed_write_before_a_take_ends_the_run_with_no_claim(
        FailWrite {
            into: State::Admitting,
            lock_line: false,
            step: WriteStep::KeyRecord,
        },
        false,
    );
}

#[test]
fn a_failed_meta_write_back_to_the_queue_ends_the_run_with_no_claim() {
    a_failed_write_before_a_take_ends_the_run_with_no_claim(
        FailWrite {
            into: State::Queued,
            lock_line: false,
            step: WriteStep::Meta,
        },
        true,
    );
}

#[test]
fn a_failed_key_write_back_to_the_queue_ends_the_run_with_no_claim() {
    a_failed_write_before_a_take_ends_the_run_with_no_claim(
        FailWrite {
            into: State::Queued,
            lock_line: false,
            step: WriteStep::KeyRecord,
        },
        true,
    );
}

#[test]
fn an_admission_whose_failure_cannot_be_recorded_still_ends_and_frees_its_holder() {
    let mut h = Harness::start(&["ada"]);
    h.fail_next_write(FailWrite {
        into: State::Spawning,
        lock_line: false,
        step: WriteStep::Meta,
    });
    // The cancelled record of the failed admission carries its lock line.
    h.fail_next_write(FailWrite {
        into: State::Cancelled,
        lock_line: true,
        step: WriteStep::Meta,
    });
    let a = h.submit("ada", "k1");
    match h.wait("ada", a) {
        Reply::End {
            id,
            state: State::Cancelled,
            code: None,
            reason: Some(reason),
            held: Some(held),
        } if id == a && held == CAPACITY_HELD => {
            assert!(reason.starts_with("admission failed: "), "{reason}");
            assert!(reason.ends_with(END_UNRECORDED), "{reason}");
        }
        other => panic!("the unrecorded end did not end the wait: {other:?}"),
    }
    let a_line = h.slots.state.lock().unwrap().takes[0].1.clone();
    assert_eq!(h.audit_events("admission-failed", a), 1);
    let view = h.list();
    assert_eq!(held_ids(&view), vec![a], "{view:?}");
    assert!(view.running.is_empty(), "{view:?}");

    // The holder is free for its next run, which takes the other slot.
    let a2 = h.submit("ada", "k2");
    assert_eq!(h.wait_starts(1), vec![a2]);
    h.runner.finish(a2);
    assert!(matches!(
        h.wait("ada", a2),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));

    h.restart();
    assert_eq!(h.audit_events("leftover", a), 1, "one claim accounted for");
    assert_eq!(held_ids(&h.list()), vec![a]);
    let slots = h.slots.state.lock().unwrap();
    assert_eq!(slots.held[0].as_deref(), Some(a_line.as_str()));
    assert!(!slots.releases.contains(&a_line), "{:?}", slots.releases);
    assert_eq!(slots.releases.len(), 1);
}

#[test]
fn holder_fifo_lists_predecessors_and_runs_after_failure_without_blocking_others() {
    let h = Harness::start(&["ada", "bo"]);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let b = h.submit("ada", "k2");
    let c = h.submit("ada", "k3");
    let d = h.submit("ada", "k4");
    assert!(matches!(submit_reply(&h, "k4"), Reply::Submitted { id, dedup: true, .. } if id == d));
    assert!(
        matches!(submit_reply(&h, "k5"), Reply::Denied { reason } if reason.contains("3 waiting"))
    );
    let other = h.submit("bo", "k1");
    assert_eq!(h.wait_starts(2), vec![a, other]);
    let rows = h.list_as("ada").queued;
    assert_eq!(rows.len(), 3);
    for (row, (id, prior)) in rows.iter().zip([(b, a), (c, b), (d, c)]) {
        assert_eq!(row.id, id);
        assert_eq!(
            row.reason,
            Some(format!("queued behind run {prior} of this holder"))
        );
    }
    h.runner.take(a).exited_released(1);
    assert_eq!(h.wait_starts(3), vec![a, other, b]);
    h.runner.finish(other);
    h.runner.finish(b);
    assert_eq!(h.wait_starts(4), vec![a, other, b, c]);
    h.runner.finish(c);
    assert_eq!(h.wait_starts(5), vec![a, other, b, c, d]);
    h.runner.finish(d);
    assert!(matches!(
        h.wait("ada", d),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
}

#[test]
fn holder_fifo_does_not_queue_behind_an_unreadable_run() {
    let h = Harness::start(&["ada"]);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let path = h
        .service
        .as_ref()
        .unwrap()
        .shared
        .lock()
        .store
        .run_dir(a)
        .join("meta.json");
    let record = fs::read(&path).unwrap();
    fs::write(&path, b"{").unwrap();
    let reply = submit_reply(&h, "k2");
    fs::write(path, record).unwrap();
    h.runner.finish(a);
    assert!(
        matches!(&reply, Reply::Denied {reason} if reason.contains("record does not parse")),
        "{reply:?}"
    );
}

#[test]
fn holder_fifo_restart_ends_waiters_without_replaying_their_keys() {
    let mut h = Harness::start(&["ada"]);
    h.slots.state.lock().unwrap().hold = Some("occupied".into());
    let a = h.submit("ada", "k1");
    let b = h.submit("ada", "k2");
    let c = h.submit("ada", "k3");
    assert!(
        matches!(submit_reply(&h, "k4"), Reply::Denied { reason } if reason.contains("3 waiting"))
    );
    h.restart_after_crash();
    for (key, id) in [("k1", a), ("k2", b), ("k3", c)] {
        assert_eq!(h.submit("ada", key), id);
        assert!(
            matches!(h.wait("ada", id), Reply::End { state: State::Cancelled, reason: Some(reason), .. } if reason == "service restarted")
        );
    }
    h.slots.state.lock().unwrap().hold = None;
    let fresh = h.submit("ada", "k4");
    assert_eq!(h.wait_starts(1), vec![fresh]);
    h.runner.finish(fresh);
}

#[test]
fn a_second_key_from_the_same_holder_is_queued_and_runs_once_the_first_ended_ok() {
    let h = Harness::start(&["ada"]);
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

    let reply = submit_reply(&h, "k2");
    let Reply::Submitted {
        id: a2,
        dedup: false,
        ..
    } = reply
    else {
        panic!("the second key was not queued fresh: {reply:?}");
    };
    assert_ne!(a2, a);
    assert_eq!(h.wait_starts(2), vec![a, a2]);
    h.runner.finish(a2);
    assert!(matches!(
        h.wait("ada", a2),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
}

#[test]
fn the_slots_hear_whether_a_run_of_the_service_is_live() {
    let h = Harness::start(&["ada", "bo"]);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let first = std::mem::take(&mut h.slots.state.lock().unwrap().own_live_seen);
    assert_eq!(
        first.first(),
        Some(&false),
        "nothing of ours was live: {first:?}"
    );
    let b = h.submit("bo", "k1");
    assert_eq!(h.wait_starts(2), vec![a, b]);
    let second = std::mem::take(&mut h.slots.state.lock().unwrap().own_live_seen);
    assert!(
        !second.is_empty() && second.iter().all(|own| *own),
        "ada's run was live for every check of bo's: {second:?}"
    );
    for run in [a, b] {
        h.runner.finish(run);
    }
}

#[test]
fn a_run_whose_request_the_service_lost_is_cancelled_with_an_ended_notice() {
    let h = Harness::start(&["ada"]);
    // Both slots busy, so the run stays queued while its admitted request goes.
    h.slots.state.lock().unwrap().held = [Some("other".into()), Some("other".into())];
    let a = h.submit("ada", "k1");
    h.service
        .as_ref()
        .unwrap()
        .shared
        .lock()
        .admitted
        .remove(&a)
        .expect("the queued run's request");
    h.slots.state.lock().unwrap().held = [None, None];

    match h.wait("ada", a) {
        Reply::End {
            state: State::Cancelled,
            reason: Some(reason),
            ..
        } => assert_eq!(reason, LOST_START),
        other => panic!("the run was not cancelled: {other:?}"),
    }
    assert_eq!(h.audit_events("ended", a), 1);
    let epoch = crate::heavy_queue::store::read_epoch(&h.config.state_dir).unwrap();
    let ended = EventId::of(&epoch, a, EventKind::Ended);
    let op = Op::Notices {
        from: h.creds["ada"].clone(),
    };
    let records = match h.client().call(&op).unwrap() {
        Reply::Notices { records } => records,
        other => panic!("notices gave {other:?}"),
    };
    assert!(records.iter().any(|r| r.event.id == ended), "{records:?}");
    assert!(h.runner.starts().is_empty());
    assert!(h.slots.state.lock().unwrap().takes.is_empty());
}

#[test]
fn a_scheduler_that_dies_mid_admission_ends_every_waiter_and_keeps_the_heads_claim() {
    let h = Harness::start(&["ada", "bo", "cy"]);
    // Both slots busy, so every run queues before any admission starts.
    h.slots.state.lock().unwrap().held = [Some("other".into()), Some("other".into())];
    let ids: Vec<(&str, RunId)> = ["ada", "bo", "cy"]
        .into_iter()
        .map(|holder| (holder, h.submit(holder, "k1")))
        .collect();
    let waits: Vec<_> = ids
        .iter()
        .map(|&(holder, id)| {
            let mut client = h.client();
            let credential = h.creds[holder].clone();
            thread::spawn(move || {
                client
                    .wait(&credential, id, Some(PATIENCE.as_secs()), |_| {})
                    .unwrap()
            })
        })
        .collect();
    let deadline = Instant::now() + PATIENCE;
    while h.list().waiters < ids.len() {
        assert!(Instant::now() < deadline, "the waiters never registered");
        thread::sleep(Duration::from_millis(10));
    }

    // The head's write of its lock line panics on the scheduler thread, outside every guarded
    // slot call, so only the thread's exit guard sees it.
    h.panic_next_write(FailWrite {
        into: State::Admitting,
        lock_line: true,
        step: WriteStep::Meta,
    });
    h.slots.state.lock().unwrap().held = [None, None];

    let why = format!("{SCHEDULER_DOWN}: the scheduler thread panicked");
    for (wait, &(holder, id)) in waits.into_iter().zip(&ids) {
        match wait.join().unwrap() {
            Reply::End {
                id: ended,
                state: State::Cancelled,
                code: None,
                reason: Some(reason),
                held: _,
            } if ended == id => assert!(reason.starts_with(&why), "{holder}: {reason}"),
            other => panic!("{holder}'s waiter got no terminal outcome: {other:?}"),
        }
    }
    let a = ids[0].1;

    let text = fs::read_to_string(h.config.state_dir.join(AUDIT_FILE)).unwrap();
    let lines: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let stopped: Vec<&Value> = lines
        .iter()
        .filter(|line| line["event"] == "scheduler-stopped")
        .collect();
    assert_eq!(stopped.len(), 1, "{stopped:?}");
    assert_eq!(stopped[0]["reason"], "the scheduler thread panicked");

    // The head was mid-admission with its lock taken: its end is recorded with a held reason, so
    // its claim stays open for a reconcile on proof.
    assert_eq!(h.audit_events("end-unrecorded", a), 0);
    let head = h
        .service
        .as_ref()
        .unwrap()
        .shared
        .lock()
        .store
        .meta(a)
        .unwrap()
        .unwrap();
    assert_eq!(head.state, State::Cancelled);
    assert!(
        head.held
            .as_deref()
            .is_some_and(|held| held.contains("was admitting")),
        "{head:?}"
    );
    assert!(head.lock_released_at.is_none(), "{head:?}");
    assert!(head.lock_open());
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.takes.len(), 1, "{:?}", slots.takes);
        let a_line = slots.takes[0].1.clone();
        assert!(a_line.starts_with(&format!("ada run={a} ")), "{a_line}");
        assert_eq!(slots.held[0].as_deref(), Some(a_line.as_str()));
        assert!(slots.releases.is_empty(), "{:?}", slots.releases);
    }
    let view = h.list();
    assert_eq!(held_ids(&view), vec![a], "{view:?}");
    assert!(
        view.queued.is_empty() && view.running.is_empty(),
        "{view:?}"
    );
    assert_eq!(view.others.queued, 0, "{view:?}");
    assert!(
        view.scheduler
            .as_deref()
            .is_some_and(|down| down.starts_with(&why)),
        "{view:?}"
    );

    // Every queued run, the head too, ends recorded, with its ended notice.
    let epoch = crate::heavy_queue::store::read_epoch(&h.config.state_dir).unwrap();
    for &(holder, id) in &ids {
        assert_eq!(h.audit_events("ended", id), 1, "{holder}");
        let op = Op::Notices {
            from: h.creds[holder].clone(),
        };
        let records = match h.client().call(&op).unwrap() {
            Reply::Notices { records } => records,
            other => panic!("{holder}: notices gave {other:?}"),
        };
        let ended = EventId::of(&epoch, id, EventKind::Ended);
        assert!(
            records.iter().any(|r| r.event.id == ended),
            "{holder}: {records:?}"
        );
    }

    // A same-key resubmit still finds its own run.
    for &(holder, id) in &ids {
        assert_eq!(h.submit(holder, "k1"), id, "{holder}");
    }
    // A new submit is denied: nothing would start it.
    let op = Op::Submit {
        key: "k2".into(),
        checkout: h.lanes["bo"].clone(),
        argv: CHECK.iter().map(|a| a.to_string()).collect(),
        env: BTreeMap::new(),
    };
    match h.client().call(&op).unwrap() {
        Reply::Denied { reason } => assert!(reason.starts_with(&why), "{reason}"),
        other => panic!("a submit after the stop was not denied: {other:?}"),
    }
    assert!(h.runner.starts().is_empty());
}

/// Queues one run while both slots are busy, sets every lane's cap to `jobs`, frees the slots and
/// returns the run's end reason, as [`a_fact_changed_after_submit`] shows it.
fn a_cap_changed_after_submit(jobs: u32) -> (Harness, String) {
    a_fact_changed_after_submit(|h| *h.jobs.lock().unwrap() = jobs)
}

/// Queues one run while both slots are busy, lets `change` change what the facts read, frees the
/// slots and returns the run's end reason, once it is shown that the recheck ended it before its
/// admission: no slot taken or released, no start, no claim kept, audited once.
fn a_fact_changed_after_submit(change: impl FnOnce(&Harness)) -> (Harness, String) {
    let h = Harness::start(&["ada", "bo"]);
    h.slots.state.lock().unwrap().held = [Some("other".into()), Some("other".into())];
    let a = h.submit("ada", "k1");
    change(&h);
    h.slots.state.lock().unwrap().held = [None, None];
    let reason = match h.wait("ada", a) {
        Reply::End {
            id,
            state: State::Cancelled,
            code: None,
            reason: Some(reason),
            held: None,
        } if id == a => reason,
        other => panic!("the changed run was not refused: {other:?}"),
    };
    assert!(reason.starts_with(DISPATCH_REFUSED), "{reason}");
    {
        let slots = h.slots.state.lock().unwrap();
        assert!(
            slots.takes.is_empty(),
            "no slot was taken: {:?}",
            slots.takes
        );
        assert!(slots.releases.is_empty(), "{:?}", slots.releases);
        assert!(slots.held.iter().all(Option::is_none), "{:?}", slots.held);
    }
    assert!(h.runner.starts().is_empty());
    assert_eq!(h.audit_events("dispatch-refused", a), 1);
    assert_eq!(h.audit_events("admission-failed", a), 0);
    assert_eq!(h.audit_events("admitted", a), 0);
    assert_eq!(h.audit_events("ended", a), 1);
    assert_eq!(
        h.ended_notices("ada", a),
        1,
        "one notice for the refused run"
    );
    let view = h.list();
    assert!(view.held.is_empty(), "no claim is kept: {view:?}");
    assert!(
        view.queued.is_empty() && view.running.is_empty(),
        "{view:?}"
    );
    let meta = h
        .service
        .as_ref()
        .unwrap()
        .shared
        .lock()
        .store
        .meta(a)
        .unwrap()
        .unwrap();
    assert!(!meta.lock_open(), "{meta:?}");
    (h, reason)
}

#[test]
fn a_dispatch_refusal_whose_end_cannot_be_recorded_holds_no_capacity_and_shows_as_finished() {
    let h = Harness::start(&["ada", "bo"]);
    h.slots.state.lock().unwrap().held = [Some("other".into()), Some("other".into())];
    let a = h.submit("ada", "k1");
    *h.jobs.lock().unwrap() = 4;
    h.fail_next_write(FailWrite {
        into: State::Cancelled,
        lock_line: false,
        step: WriteStep::Meta,
    });
    h.slots.state.lock().unwrap().held = [None, None];
    match h.wait("ada", a) {
        Reply::End {
            id,
            state: State::Cancelled,
            code: None,
            reason: Some(reason),
            held: None,
        } if id == a => {
            assert!(reason.starts_with(DISPATCH_REFUSED), "{reason}");
            assert!(reason.ends_with(END_UNRECORDED), "{reason}");
        }
        other => panic!("the refused run's unrecorded end was not heard: {other:?}"),
    }
    {
        let slots = h.slots.state.lock().unwrap();
        assert!(slots.takes.is_empty(), "{:?}", slots.takes);
        assert!(slots.releases.is_empty(), "{:?}", slots.releases);
    }
    assert!(h.runner.starts().is_empty());
    assert_eq!(h.audit_events("end-unrecorded", a), 1);

    // No claim is kept, so the run is no held row for anyone: its requester sees the end it heard
    // with the finished runs, and another session counts it there.
    let view = h.list_as("ada");
    assert!(view.held.is_empty(), "{view:?}");
    let finished: Vec<RunId> = view.finished.iter().map(|r| r.id).collect();
    assert_eq!(finished, vec![a], "{view:?}");
    let row = &view.finished[0];
    assert_eq!(row.state, State::Cancelled, "{view:?}");
    assert!(
        row.reason
            .as_deref()
            .is_some_and(|r| r.ends_with(END_UNRECORDED)),
        "{view:?}"
    );
    assert_eq!(row.held, None, "{view:?}");
    let view = h.list_as("bo");
    assert_eq!(view.others.held, 0, "{view:?}");
    assert_eq!(view.others.finished, 1, "{view:?}");
}

#[test]
fn a_scheduler_stop_mid_admission_whose_end_cannot_be_recorded_tells_capacity_is_held() {
    let h = Harness::start(&["ada"]);
    h.slots.state.lock().unwrap().held = [Some("other".into()), Some("other".into())];
    let a = h.submit("ada", "k1");
    // The head's write of its lock line panics on the scheduler thread, and its cancelled end
    // then fails to record.
    h.panic_next_write(FailWrite {
        into: State::Admitting,
        lock_line: true,
        step: WriteStep::Meta,
    });
    h.fail_next_write(FailWrite {
        into: State::Cancelled,
        lock_line: false,
        step: WriteStep::Meta,
    });
    h.slots.state.lock().unwrap().held = [None, None];
    match h.wait("ada", a) {
        Reply::End {
            id,
            state: State::Cancelled,
            code: None,
            reason: Some(reason),
            held: Some(held),
        } if id == a && held == CAPACITY_HELD => {
            assert!(reason.starts_with(SCHEDULER_DOWN), "{reason}");
            assert!(reason.ends_with(END_UNRECORDED), "{reason}");
        }
        other => panic!("the head's unrecorded end did not say capacity is held: {other:?}"),
    }
    assert_eq!(h.audit_events("end-unrecorded", a), 1);
    let head = h
        .service
        .as_ref()
        .unwrap()
        .shared
        .lock()
        .store
        .meta(a)
        .unwrap()
        .unwrap();
    assert_eq!(head.state, State::Admitting, "{head:?}");
    assert!(head.lock_open(), "{head:?}");
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.takes.len(), 1, "{:?}", slots.takes);
        assert!(slots.releases.is_empty(), "{:?}", slots.releases);
    }
    let view = h.list();
    assert_eq!(held_ids(&view), vec![a], "{view:?}");
    assert_eq!(
        view.held[0].held.as_deref(),
        Some(CAPACITY_HELD),
        "{view:?}"
    );
    assert!(view.finished.is_empty(), "{view:?}");
}

#[test]
fn a_cap_raised_past_six_after_submit_is_refused_at_dispatch_with_no_slot_taken() {
    let (h, reason) = a_cap_changed_after_submit(7);
    assert!(
        reason.contains("the jobs value in .hylla/cargo-build.toml is not allowed"),
        "{reason}"
    );
    // The fixed text names only the allowed bounds, 1 and 6.
    assert!(
        !reason.contains('7'),
        "the value is the checkout's config: {reason}"
    );

    // Nothing stalls, and both slots are still there to take.
    *h.jobs.lock().unwrap() = 6;
    let b = h.submit("bo", "k1");
    let a2 = h.submit("ada", "k2");
    assert_eq!(h.wait_starts(2), vec![b, a2]);
    h.runner.finish(b);
    h.runner.finish(a2);
    for (holder, id) in [("bo", b), ("ada", a2)] {
        assert!(matches!(
            h.wait(holder, id),
            Reply::End {
                state: State::Ok,
                ..
            }
        ));
    }
    let slots = h.slots.state.lock().unwrap();
    assert_eq!(slots.takes.len(), 2, "{:?}", slots.takes);
    assert_eq!(slots.releases.len(), 2, "each take freed once");
}

#[test]
fn a_cap_lowered_after_submit_is_refused_at_dispatch_as_a_change() {
    let (h, reason) = a_cap_changed_after_submit(4);
    assert_eq!(
        reason,
        format!(
            "{DISPATCH_REFUSED}: the jobs value in .hylla/cargo-build.toml changed since its \
             submit was checked"
        )
    );
    let refused = audit_lines(&h, "dispatch-refused");
    assert!(
        refused[0]["detail"]
            .as_str()
            .is_some_and(|d| d.contains("the jobs cap is 4") && d.contains("not the 6")),
        "the operator's detail keeps both caps: {refused:?}"
    );

    // A new submit is checked against the cap as it is now, and starts.
    let a2 = h.submit("ada", "k2");
    assert_eq!(h.wait_starts(1), vec![a2]);
    h.runner.finish(a2);
    assert!(matches!(
        h.wait("ada", a2),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
}

#[test]
fn an_environment_changed_after_submit_is_refused_at_dispatch_as_a_change() {
    let (h, reason) =
        a_fact_changed_after_submit(|h| *h.lang.lock().unwrap() = "en_US.UTF-8".into());
    assert_eq!(
        reason,
        format!("{DISPATCH_REFUSED}: what the run would start changed since its submit")
    );

    // A new submit is checked against the facts as they are now, and starts.
    let a2 = h.submit("ada", "k2");
    assert_eq!(h.wait_starts(1), vec![a2]);
    h.runner.finish(a2);
    assert!(matches!(
        h.wait("ada", a2),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
}

/// A path outside every lane, as a reader's entry names the main checkout's git folder.
const OUTSIDE: &str = "/elsewhere/main/.git/worktrees";

/// Every audit line of `event`.
pub(super) fn audit_lines(h: &Harness, event: &str) -> Vec<Value> {
    let text = fs::read_to_string(h.config.state_dir.join(AUDIT_FILE)).unwrap_or_default();
    text.lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|line| line["event"] == event)
        .collect()
}

/// The failed write's own error reached the `admission-failed` audit line, not the run's end.
fn assert_failure_audited(h: &Harness, at: FailWrite) {
    let failed = audit_lines(h, "admission-failed");
    assert!(
        failed.iter().any(|line| line["error"]
            .as_str()
            .is_some_and(|e| e.contains("test write failure"))),
        "{at:?}: {failed:?}"
    );
}

/// A folder name on the path of the main checkout, which lies outside every lane.
const PATH_MARK: &str = "PATHMARK-7f3a";
/// A word a lane's cargo config holds, as an alias name and in its value.
const CONFIG_MARK: &str = "CFGMARK-91c2";
/// The include the tracked checkout config makes.
const INCLUDE: &str = "include = [{ path = \"../.hylla/cargo-build.toml\", optional = true }]\n";

/// The tracked checkout config: the one include, the reviewed alias and an empty `[build]`.
fn tracked_config() -> String {
    format!("{INCLUDE}\n[alias]\nxtask = \"run --quiet --package xtask --\"\n\n[build]\n")
}

/// The tracked checkout config with one more alias, named and valued with [`CONFIG_MARK`].
fn marked_config() -> String {
    format!(
        "{INCLUDE}\n[alias]\nxtask = \"run --quiet --package xtask --\"\n\
         {CONFIG_MARK} = \"build {CONFIG_MARK}\"\n\n[build]\n"
    )
}

/// The main checkout the git-facts harness makes, below a folder named [`PATH_MARK`].
fn marked_main(root: &Path) -> PathBuf {
    root.join(PATH_MARK).join("main")
}

/// Makes `holder`'s lane a linked worktree of a main checkout at [`marked_main`], as git and
/// the worktree hook leave it, and gives the production reader of that main checkout, qualified
/// for the fixture job so a request that passes every other check queues.
fn git_facts(root: &Path, config: &Config, holder: &str) -> Arc<dyn FactsReader> {
    let main = marked_main(root);
    let admin = main.join(".git").join("worktrees").join(holder);
    fs::create_dir_all(&admin).unwrap();
    let lane = root.join("lanes").join(holder);
    fs::write(
        admin.join("gitdir"),
        format!("{}\n", lane.join(".git").display()),
    )
    .unwrap();
    fs::write(admin.join("commondir"), "../..\n").unwrap();
    fs::write(lane.join(".git"), format!("gitdir: {}\n", admin.display())).unwrap();
    fs::create_dir_all(lane.join(".cargo")).unwrap();
    fs::create_dir_all(lane.join(".hylla")).unwrap();
    fs::write(lane.join(".cargo/config.toml"), tracked_config()).unwrap();
    let folder = config.disk.join(format!("hylla-build-{holder}"));
    fs::write(
        lane.join(".hylla/cargo-build.toml"),
        format!("[build]\ntarget-dir = \"{}\"\njobs = 6\n", folder.display()),
    )
    .unwrap();
    let reader = GitFactsReader::new(main)
        .fixture_job_only()
        .with_env(vec![("LANG".into(), "C".into())]);
    Arc::new(reader)
}

/// Makes the main checkout's `rust-toolchain` a folder, which the reader cannot read: an input
/// outside the lane, whose path holds [`PATH_MARK`].
fn break_main_toolchain(h: &Harness) {
    fs::create_dir(marked_main(&h.root).join("rust-toolchain")).unwrap();
}

/// Gives `ada`'s lane a cargo config whose extra alias holds [`CONFIG_MARK`].
fn mark_lane_config(h: &Harness) {
    fs::write(h.lanes["ada"].join(".cargo/config.toml"), marked_config()).unwrap();
}

/// What `ada` hears for a submit of `key`.
fn submit_reply(h: &Harness, key: &str) -> Reply {
    submit_reply_as(h, "ada", key)
}

/// What `holder` hears for a submit of `key` in its own lane.
fn submit_reply_as(h: &Harness, holder: &str, key: &str) -> Reply {
    let op = Op::Submit {
        key: key.into(),
        checkout: h.lanes[holder].clone(),
        argv: CHECK.iter().map(|a| a.to_string()).collect(),
        env: BTreeMap::new(),
    };
    h.client().call(&op).unwrap()
}

/// `shown`, a reply or view as JSON, holds neither marker.
fn assert_unmarked(what: &str, shown: &str) {
    assert!(!shown.contains(PATH_MARK), "{what}: {shown}");
    assert!(!shown.contains(CONFIG_MARK), "{what}: {shown}");
}

/// `value` as the JSON line a requester receives.
fn json(value: &impl serde::Serialize) -> String {
    serde_json::to_string(value).unwrap()
}

/// What the requester received, `shown`, holds neither marker, no path of the harness's own
/// folder (no lane, store, run home or main checkout) and no slot path.
fn assert_told_nothing(h: &Harness, what: &str, shown: &str) {
    assert_unmarked(what, shown);
    assert!(
        !shown.contains(&h.root.display().to_string()),
        "{what}: {shown}"
    );
    assert!(!shown.contains("/fake-slot-"), "{what}: {shown}");
}

/// Every progress line and the last reply a wait on `id` as `holder` hears within `secs`.
fn wait_heard(h: &Harness, holder: &str, id: RunId, secs: u64) -> (Vec<Reply>, Reply) {
    let mut lines = Vec::new();
    let end = h
        .client()
        .wait(&h.creds[holder], id, Some(secs), |line| {
            lines.push(line.clone())
        })
        .unwrap();
    (lines, end)
}

/// `lines` are progress lines of run `id`, at least one of them, and each says only that the
/// slots are busy, or nothing yet before the scheduler's first look.
fn assert_busy_lines(lines: &[Reply], id: RunId) {
    assert!(!lines.is_empty(), "no wait line came within a second");
    for line in lines {
        assert!(
            matches!(line, Reply::Waiting { id: got, hold, .. }
                if *got == id && hold.as_deref().is_none_or(|h| h == "all 2 slots busy")),
            "{line:?}"
        );
    }
    assert!(
        lines
            .iter()
            .any(|l| matches!(l, Reply::Waiting { hold: Some(_), .. })),
        "{lines:?}"
    );
}

/// `holder`'s owed notices, as its own session looks at them.
fn notices_of(h: &Harness, holder: &str) -> Reply {
    let op = Op::Notices {
        from: h.creds[holder].clone(),
    };
    h.client().call(&op).unwrap()
}

/// `holder`'s result of run `id`.
pub(super) fn result_of(h: &Harness, holder: &str, id: RunId) -> Reply {
    let op = Op::RunResult {
        from: h.creds[holder].clone(),
        id,
    };
    h.client().call(&op).unwrap()
}

/// What `holder` hears of its finished run `id`, each as the JSON line it receives: the wait's
/// end, the run's result, its list and its notices.
pub(super) fn heard_of(h: &Harness, holder: &str, id: RunId) -> Vec<String> {
    let end = h.wait(holder, id);
    assert!(matches!(end, Reply::End { .. }), "{end:?}");
    vec![
        json(&end),
        json(&result_of(h, holder, id)),
        json(&h.list_as(holder)),
        json(&notices_of(h, holder)),
    ]
}

/// The notices reply holds an ended notice of run `id`.
fn assert_ended_notice(notices: &Reply, id: RunId) {
    let Reply::Notices { records } = notices else {
        panic!("not a notices reply: {notices:?}");
    };
    assert!(
        records
            .iter()
            .any(|r| r.event.run == id && r.event.kind == EventKind::Ended),
        "no ended notice of {id}: {records:?}"
    );
}

/// Every string field of every audit line is within [`AUDIT_DETAIL_MAX`].
fn assert_audit_bounded(h: &Harness) {
    let text = fs::read_to_string(h.config.state_dir.join(AUDIT_FILE)).unwrap_or_default();
    for line in text.lines() {
        let line: Value = serde_json::from_str(line).unwrap();
        for (key, value) in line.as_object().unwrap() {
            if let Some(text) = value.as_str() {
                assert!(text.len() <= AUDIT_DETAIL_MAX, "{key}: {}", text.len());
            }
        }
    }
}

/// The whole audit log holds no [`CONFIG_MARK`], and [`PATH_MARK`] only in a `detail` field.
/// Returns every `detail` that holds the path marker.
fn audit_marks(h: &Harness) -> Vec<String> {
    let text = fs::read_to_string(h.config.state_dir.join(AUDIT_FILE)).unwrap_or_default();
    assert!(!text.contains(CONFIG_MARK), "{text}");
    let mut details = Vec::new();
    for line in text.lines() {
        let mut line: Value = serde_json::from_str(line).unwrap();
        if let Some(detail) = line.as_object_mut().and_then(|l| l.remove("detail")) {
            let detail = detail.as_str().unwrap_or_default().to_string();
            if detail.contains(PATH_MARK) {
                details.push(detail);
            }
        }
        let rest = line.to_string();
        assert!(!rest.contains(PATH_MARK), "outside a detail: {rest}");
    }
    details
}

#[test]
fn a_submit_on_real_facts_tells_the_requester_no_outside_path_and_no_config_value() {
    let h = Harness::start_with_facts(&["ada"], |root, config| git_facts(root, config, "ada"));
    mark_lane_config(&h);
    let reason = match submit_reply(&h, "k1") {
        Reply::Denied { reason } => reason,
        other => panic!("the marked config was not denied: {other:?}"),
    };
    assert_told_nothing(&h, "the denial", &reason);
    assert!(reason.contains(".cargo/config.toml"), "{reason}");
    assert!(reason.contains("[alias]"), "{reason}");
    let denied = audit_lines(&h, "denied");
    assert_eq!(denied.len(), 1, "{denied:?}");
    assert_eq!(denied[0]["reason"], reason.as_str());
    assert!(audit_marks(&h).is_empty());

    fs::write(h.lanes["ada"].join(".cargo/config.toml"), tracked_config()).unwrap();
    break_main_toolchain(&h);
    match submit_reply(&h, "k2") {
        Reply::Denied { reason } => assert_eq!(reason, UNREADABLE_FACTS),
        other => panic!("the unreadable input was not denied: {other:?}"),
    }
    let denied = audit_lines(&h, "denied");
    assert_eq!(denied.len(), 2, "{denied:?}");
    assert_eq!(denied[1]["reason"], UNREADABLE_FACTS);
    let details = audit_marks(&h);
    assert_eq!(details.len(), 1, "{details:?}");
    assert!(details[0].contains("rust-toolchain"), "{details:?}");
    assert!(h.runner.starts().is_empty());
}

/// Queues `ada`'s run on real facts while both slots are busy, lets `change` change its lane
/// or the main checkout, frees the slots, and shows that nothing `ada` hears of the run holds
/// either marker or a path of the harness's folder: its submit reply, every wait line, its wait's
/// end, its result, its list and its notices, which hold its ended notice. Returns the harness and
/// the run's end reason.
fn refused_at_dispatch_on_real_facts(change: impl FnOnce(&Harness)) -> (Harness, String) {
    let h = Harness::start_with_facts(&["ada"], |root, config| git_facts(root, config, "ada"));
    h.slots.state.lock().unwrap().held = [Some("other".into()), Some("other".into())];
    let submitted = submit_reply(&h, "k1");
    assert_told_nothing(&h, "the submit reply", &json(&submitted));
    let Reply::Submitted { id: a, .. } = submitted else {
        panic!("not submitted: {submitted:?}");
    };
    change(&h);
    // While both slots stay busy, the wait hears why its run has not started.
    let (lines, timed_out) = wait_heard(&h, "ada", a, 1);
    assert!(
        matches!(timed_out, Reply::Timeout { id, .. } if id == a),
        "{timed_out:?}"
    );
    assert_busy_lines(&lines, a);
    for line in &lines {
        assert_told_nothing(&h, "a wait line", &json(line));
    }
    h.slots.state.lock().unwrap().held = [None, None];
    let (lines, end) = wait_heard(&h, "ada", a, PATIENCE.as_secs());
    for line in &lines {
        assert_told_nothing(&h, "a wait line", &json(line));
    }
    assert_told_nothing(&h, "the wait's end", &json(&end));
    let reason = match end {
        Reply::End {
            id,
            state: State::Cancelled,
            reason: Some(reason),
            ..
        } if id == a => reason,
        other => panic!("the changed run was not refused: {other:?}"),
    };
    assert!(reason.starts_with(DISPATCH_REFUSED), "{reason}");
    assert!(h.runner.starts().is_empty());
    assert!(h.slots.state.lock().unwrap().takes.is_empty());
    let result = result_of(&h, "ada", a);
    match &result {
        Reply::RunResult { run } => {
            assert_eq!((run.id, run.state), (a, State::Cancelled), "{result:?}");
            assert_eq!(run.reason.as_deref(), Some(reason.as_str()));
            assert_eq!(run.held, None, "no slot was taken: {result:?}");
        }
        other => panic!("not a result: {other:?}"),
    }
    assert_told_nothing(&h, "the result", &json(&result));
    let view = h.list_as("ada");
    assert_eq!(
        view.finished.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![a],
        "{view:?}"
    );
    assert_told_nothing(&h, "the list", &json(&view));
    assert_eq!(h.ended_notices("ada", a), 1);
    let notices = notices_of(&h, "ada");
    assert_ended_notice(&notices, a);
    assert_told_nothing(&h, "the notices", &json(&notices));
    let refused = audit_lines(&h, "dispatch-refused");
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(refused[0]["reason"], reason.as_str());
    assert_audit_bounded(&h);
    (h, reason)
}

/// Another holder's text, which only a slot's lock may hold.
const LINE_MARK: &str = "LINEMARK-c40d";

#[test]
fn a_held_slot_on_real_facts_tells_each_requester_only_that_capacity_is_held() {
    let h = Harness::start_with_facts(&["ada", "bo"], |root, config| {
        git_facts(root, config, "bo");
        git_facts(root, config, "ada")
    });
    h.slots.state.lock().unwrap().fail_release_once = true;
    let submitted = submit_reply(&h, "k1");
    assert_told_nothing(&h, "ada's submit reply", &json(&submitted));
    let Reply::Submitted { id: a, .. } = submitted else {
        panic!("not submitted: {submitted:?}");
    };
    assert_eq!(h.wait_starts(1), vec![a]);
    // The other slot carries another holder's lock, its line longer than one audit field keeps.
    let other_line = format!("{LINE_MARK} pid=2 {}", "x".repeat(AUDIT_DETAIL_MAX));
    h.slots.state.lock().unwrap().held[1] = Some(other_line);
    h.runner.finish(a);
    let a_line = h.slots.state.lock().unwrap().takes[0].1.clone();
    let (lines, end) = wait_heard(&h, "ada", a, PATIENCE.as_secs());
    assert!(
        matches!(end, Reply::End { id, state: State::Ok, code: Some(0), .. } if id == a),
        "{end:?}"
    );
    let Reply::End { held, .. } = &end else {
        unreachable!()
    };
    assert_eq!(held.as_deref(), Some(CAPACITY_HELD), "{end:?}");
    // Ada hears her own run, never its slot, its lock line or another holder's text.
    let ada_heard = |what: &str, shown: &str| {
        assert_told_nothing(&h, what, shown);
        assert!(!shown.contains(&a_line), "{what}: {shown}");
        assert!(!shown.contains(LINE_MARK), "{what}: {shown}");
        assert!(!shown.contains(RELEASE_FAILED), "{what}: {shown}");
    };
    for line in &lines {
        ada_heard("ada's wait line", &json(line));
    }
    ada_heard("ada's wait end", &json(&end));
    let result = result_of(&h, "ada", a);
    match &result {
        Reply::RunResult { run } => {
            assert_eq!(run.held.as_deref(), Some(CAPACITY_HELD), "{result:?}")
        }
        other => panic!("not a result: {other:?}"),
    }
    ada_heard("ada's result", &json(&result));
    let view = h.list_as("ada");
    assert_eq!(held_ids(&view), vec![a], "{view:?}");
    assert_eq!(view.held[0].held.as_deref(), Some(CAPACITY_HELD));
    ada_heard("ada's list", &json(&view));
    let notices = notices_of(&h, "ada");
    assert_ended_notice(&notices, a);
    ada_heard("ada's notices", &json(&notices));

    // Bo's run waits behind the held slot and the other holder's: its wait lines and list say
    // only that capacity is busy, and count ada's held run without naming it.
    let submitted = submit_reply_as(&h, "bo", "k1");
    assert_told_nothing(&h, "bo's submit reply", &json(&submitted));
    let Reply::Submitted { id: b, .. } = submitted else {
        panic!("not submitted: {submitted:?}");
    };
    let (lines, timed_out) = wait_heard(&h, "bo", b, 1);
    assert!(matches!(timed_out, Reply::Timeout { .. }), "{timed_out:?}");
    assert_busy_lines(&lines, b);
    let bo_heard = |what: &str, shown: &str| {
        ada_heard(what, shown);
        assert!(!shown.contains("ada"), "{what}: {shown}");
        assert!(!shown.contains(&a.to_string()), "{what}: {shown}");
    };
    for line in &lines {
        bo_heard("bo's wait line", &json(line));
    }
    let view = h.list_as("bo");
    assert_eq!(view.others.held, 1, "{view:?}");
    bo_heard("bo's list", &json(&view));

    // The operator's audit keeps the slot, the line and the error, each bounded: the error names
    // the slot and the other holder's text, cut to the bound.
    let failed = audit_lines(&h, "release-failed");
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert_eq!(failed[0]["lock_line"].as_str(), Some(a_line.as_str()));
    assert_eq!(failed[0]["slot"].as_str(), slot_path(0).to_str());
    let error = failed[0]["error"].as_str().unwrap_or_default();
    assert!(
        error.contains("/fake-slot-0") && error.contains(LINE_MARK),
        "{error}"
    );
    assert!(error.ends_with(CUT_MARK), "{error}");
    assert!(error.len() <= AUDIT_DETAIL_MAX, "{}", error.len());
    assert_audit_bounded(&h);

    // The other holder's lock goes, so bo's run starts in that slot and ends.
    h.slots.state.lock().unwrap().held[1] = None;
    assert_eq!(h.wait_starts(2), vec![a, b]);
    h.runner.finish(b);
    let (_, end) = wait_heard(&h, "bo", b, PATIENCE.as_secs());
    assert!(
        matches!(
            end,
            Reply::End {
                state: State::Ok,
                ..
            }
        ),
        "{end:?}"
    );
}

/// A store failure while settling a notice is the service's own: the requester hears the fixed
/// error, and only the audit names the notices folder. A refusal of what the client sent still
/// names only that. Assumes a non-root run: root may list any folder.
#[test]
fn a_notice_report_the_store_cannot_settle_tells_the_requester_no_path() {
    use std::os::unix::fs::PermissionsExt;
    let h = Harness::start(&["ada"]);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    h.runner.finish(a);
    assert!(matches!(h.wait("ada", a), Reply::End { .. }));
    let claimed = h
        .client()
        .call(&Op::NoticesClaim {
            from: h.creds["ada"].clone(),
        })
        .unwrap();
    let Reply::Notices { records } = &claimed else {
        panic!("not a notices reply: {claimed:?}");
    };
    assert!(!records.is_empty(), "{claimed:?}");
    let event = records[0].event.id.clone();
    let ack = |item: &str| Op::NoticeAck {
        from: h.creds["ada"].clone(),
        event: event.clone(),
        item: item.into(),
    };

    let notices = h.config.state_dir.join(NOTICES_DIR);
    fs::set_permissions(&notices, fs::Permissions::from_mode(0o000)).unwrap();
    let reply = h.client().call(&ack("entry-1"));
    fs::set_permissions(&notices, fs::Permissions::from_mode(0o700)).unwrap();
    let reply = reply.unwrap();
    assert_eq!(
        reply,
        Reply::Error {
            message: SERVICE_ERROR.into()
        }
    );
    assert_told_nothing(&h, "the failed ack", &json(&reply));
    let errors = audit_lines(&h, "service-error");
    assert!(
        errors.iter().any(|line| line["op"] == "notice-report"
            && line["error"]
                .as_str()
                .is_some_and(|e| e.contains(&notices.display().to_string()))),
        "{errors:?}"
    );
    assert!(audit_lines(&h, "notice-report-denied").is_empty());

    let unknown = Op::NoticeAck {
        from: h.creds["ada"].clone(),
        event: EventId("made-up".into()),
        item: "entry-1".into(),
    };
    match h.client().call(&unknown).unwrap() {
        Reply::Denied { reason } => {
            assert_eq!(reason, "there is no notice made-up for this session");
            assert_told_nothing(&h, "the refused ack", &reason);
        }
        other => panic!("an unknown notice was not refused: {other:?}"),
    }
    assert_eq!(audit_lines(&h, "notice-report-denied").len(), 1);
    assert_audit_bounded(&h);
}

#[test]
fn a_dispatch_refusal_on_an_unreadable_outside_input_names_its_path_only_in_the_audit_detail() {
    let (h, reason) = refused_at_dispatch_on_real_facts(break_main_toolchain);
    assert_eq!(reason, format!("{DISPATCH_REFUSED}: {UNREADABLE_FACTS}"));
    let details = audit_marks(&h);
    assert_eq!(details.len(), 1, "{details:?}");
    assert!(details[0].contains("rust-toolchain"), "{details:?}");
    let refused = audit_lines(&h, "dispatch-refused");
    assert!(
        refused[0]["detail"]
            .as_str()
            .is_some_and(|d| d.contains(PATH_MARK)),
        "{refused:?}"
    );
}

#[test]
fn a_dispatch_refusal_on_a_changed_lane_config_names_the_file_and_key_not_the_value() {
    let (h, reason) = refused_at_dispatch_on_real_facts(mark_lane_config);
    assert!(reason.contains(".cargo/config.toml"), "{reason}");
    assert!(reason.contains("[alias]"), "{reason}");
    assert!(audit_marks(&h).is_empty());
}

#[test]
fn an_audit_detail_is_cut_to_its_bound_on_a_char_boundary() {
    let h = Harness::start(&["ada"]);
    // Each entry is under its own bound, so only the whole detail's cut acts, and the byte it
    // would cut at falls inside a two-byte character.
    let entry = format!("{OUTSIDE}/{} cannot be read", "é".repeat(400));
    assert!(entry.len() < UNREADABLE_ENTRY_MAX, "{}", entry.len());
    let entries = vec![entry; 8];
    let whole = entries.join("; ");
    let at = AUDIT_DETAIL_MAX - CUT_MARK.len();
    assert!(
        !whole.is_char_boundary(at),
        "the cut must split a character"
    );
    *h.unreadable.lock().unwrap() = entries;
    match submit_reply(&h, "k1") {
        Reply::Denied { reason } => assert_eq!(reason, UNREADABLE_FACTS),
        other => panic!("the submit was not denied: {other:?}"),
    }
    let denied = audit_lines(&h, "denied");
    let detail = denied[0]["detail"].as_str().unwrap();
    assert_eq!(detail, format!("{}{CUT_MARK}", &whole[..at - 1]));
    assert_eq!(detail.len(), AUDIT_DETAIL_MAX - 1);
}

/// A folder named like a lane that git does not list is no lane: its submit of the lane's key gets
/// no run back, and none of its other requests is served. Another lane hears that the lane's run
/// does not exist.
#[test]
fn a_fake_path_named_like_a_lane_gets_no_run_back_and_another_lane_sees_none() {
    let h = Harness::start(&["ada", "bo"]);
    let a = h.submit("ada", "k1");
    // The fake folder holds the run's id, so the check below that the reason names no run must
    // tell the echoed path apart from a leaked id.
    let fake = h.root.join(a.to_string()).join("ada");
    fs::create_dir_all(&fake).unwrap();
    let mut op = h.submit_op("ada", "k1");
    if let Op::Submit { checkout, .. } = &mut op {
        *checkout = fake.clone();
    }
    let reply = h.client().call(&op).unwrap();
    let Reply::Denied { reason } = &reply else {
        panic!("a fake path got {reply:?}");
    };
    // The whole reason is the fixed text and the requester's own path, so it names no run.
    assert_eq!(
        reason,
        &format!(
            "checkout {} is not a canonical worktree path of this repository",
            fake.display()
        )
    );
    let from = Requester::Checkout(fake);
    for op in [
        Op::RunResult {
            from: from.clone(),
            id: a,
        },
        Op::List { from: from.clone() },
        Op::Cancel {
            from: from.clone(),
            id: a,
        },
    ] {
        let reply = h.client().call(&op).unwrap();
        assert!(matches!(reply, Reply::Denied { .. }), "{op:?}: {reply:?}");
    }
    let no_such_run = Reply::Denied {
        reason: NO_SUCH_RUN.into(),
    };
    assert_eq!(result_of(&h, "bo", a), no_such_run);
    let cancel = Op::Cancel {
        from: h.creds["bo"].clone(),
        id: a,
    };
    assert_eq!(h.client().call(&cancel).unwrap(), no_such_run);
    let wait = h.client().wait(&h.creds["bo"], a, Some(1), |_| {}).unwrap();
    assert_eq!(wait, no_such_run);
    let view = h.list_as("bo");
    assert!(
        view.running.is_empty() && view.queued.is_empty(),
        "{view:?}"
    );
    assert_eq!(h.audit_events("dedup-hit", a), 0);
}

/// A lane that sends the same key again gets the same run back, as a dedup hit, keyed by its own
/// checkout; the same key with another argv is denied.
#[test]
fn a_lane_that_sends_its_key_again_gets_the_same_run() {
    let h = Harness::start(&["ada"]);
    let first = h.submit("ada", "k1");
    let again = h.client().call(&h.submit_op("ada", "k1")).unwrap();
    let Reply::Submitted { id, dedup, .. } = again else {
        panic!("the same key got {again:?}");
    };
    assert_eq!((id, dedup), (first, true));
    assert_eq!(h.audit_events("dedup-hit", first), 1);
    let mut changed = h.submit_op("ada", "k1");
    if let Op::Submit { argv, .. } = &mut changed {
        argv.push("--offline".into());
    }
    let reply = h.client().call(&changed).unwrap();
    let Reply::Denied { reason } = &reply else {
        panic!("a changed request under the same key got {reply:?}");
    };
    assert!(
        reason.contains("key reused with a different request"),
        "{reason}"
    );
}

/// A key of quote characters, each of which the reply escapes twice over, is denied with a reason
/// that quotes only its start, so the reply fits a protocol line: echoed whole, the value alone
/// would pass the bound.
#[test]
fn a_huge_value_of_quote_characters_is_denied_within_the_line_bound() {
    use crate::heavy_queue::protocol::MAX_LINE;
    use crate::heavy_queue::request::ECHO_MAX;
    let h = Harness::start(&["ada"]);
    let op = Op::Submit {
        key: "\"".repeat(MAX_LINE / 3),
        checkout: h.lanes["ada"].clone(),
        argv: CHECK.iter().map(|a| a.to_string()).collect(),
        env: BTreeMap::new(),
    };
    let reply = h.client().call(&op).unwrap();
    let Reply::Denied { reason } = &reply else {
        panic!("not denied: {reply:?}");
    };
    assert!(reason.starts_with("key"), "{reason}");
    assert!(reason.contains(CUT_MARK), "{reason}");
    assert!(reason.len() < 4 * ECHO_MAX, "{}", reason.len());
    assert!(json(&reply).len() < MAX_LINE);
    assert!(h.runner.starts().is_empty());
}

#[test]
fn each_unreadable_entry_is_cut_to_its_own_bound_inside_the_detail() {
    let h = Harness::start(&["ada"]);
    // Two cut entries stay under the whole detail's bound, so only the per-entry cut acts.
    let entry = format!("{OUTSIDE}/{} cannot be read", "é".repeat(800));
    *h.unreadable.lock().unwrap() = vec![entry; 2];
    match submit_reply(&h, "k1") {
        Reply::Denied { reason } => assert_eq!(reason, UNREADABLE_FACTS),
        other => panic!("the submit was not denied: {other:?}"),
    }
    let denied = audit_lines(&h, "denied");
    let detail = denied[0]["detail"].as_str().unwrap();
    assert!(detail.len() < AUDIT_DETAIL_MAX, "{}", detail.len());
    let parts: Vec<&str> = detail.split("; ").collect();
    assert_eq!(parts.len(), 2, "{detail}");
    for part in parts {
        assert!(part.len() <= UNREADABLE_ENTRY_MAX, "{}", part.len());
        assert!(part.ends_with(CUT_MARK), "{part}");
    }
}

#[test]
fn a_store_that_cannot_number_a_run_tells_the_requester_no_state_path() {
    let h = Harness::start(&["ada", "bo"]);
    let a = h.submit("ada", "k1");
    let run = h.service.as_ref().unwrap().shared.lock().store.run_dir(a);
    // The store keeps its run counter at `<root>/state/next_id`, beside `<root>/runs`.
    let counter = run
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("state")
        .join("next_id");
    fs::remove_file(&counter).unwrap();
    let op = Op::Submit {
        key: "k1".into(),
        checkout: h.lanes["bo"].clone(),
        argv: CHECK.iter().map(|a| a.to_string()).collect(),
        env: BTreeMap::new(),
    };
    let reply = h.client().call(&op).unwrap();
    let shown = serde_json::to_string(&reply).unwrap();
    assert!(!shown.contains("next_id"), "{shown}");
    match reply {
        Reply::Denied { reason } => assert_eq!(reason, NUMBERING_DENIED),
        other => panic!("the submit was not denied: {other:?}"),
    }
    let denied = audit_lines(&h, "denied");
    assert_eq!(denied.len(), 1, "{denied:?}");
    assert_eq!(denied[0]["reason"], NUMBERING_DENIED);
    assert!(
        denied[0]["detail"]
            .as_str()
            .is_some_and(|d| d.contains("next_id") && d.contains("is missing")),
        "{denied:?}"
    );
}

#[test]
fn a_store_read_that_fails_tells_the_requester_no_state_path() {
    let h = Harness::start(&["ada"]);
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
    let run = h.service.as_ref().unwrap().shared.lock().store.run_dir(a);
    fs::write(run.join("meta.json"), "not json").unwrap();
    let op = Op::RunResult {
        from: h.creds["ada"].clone(),
        id: a,
    };
    assert_eq!(
        h.client().call(&op).unwrap(),
        Reply::Error {
            message: SERVICE_ERROR.into(),
        }
    );
    let errors = audit_lines(&h, "service-error");
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0]["op"], "result");
    assert!(
        errors[0]["error"]
            .as_str()
            .is_some_and(|e| e.contains("meta.json") && e.contains("is not valid")),
        "{errors:?}"
    );
}

#[test]
fn a_submit_whose_facts_cannot_be_read_tells_the_requester_no_path() {
    let h = Harness::start(&["ada"]);
    let entry = format!("{OUTSIDE} cannot be read (permission denied)");
    *h.unreadable.lock().unwrap() = vec![entry.clone()];
    let op = Op::Submit {
        key: "k1".into(),
        checkout: h.lanes["ada"].clone(),
        argv: CHECK.iter().map(|a| a.to_string()).collect(),
        env: BTreeMap::new(),
    };
    match h.client().call(&op).unwrap() {
        Reply::Denied { reason } => assert_eq!(reason, UNREADABLE_FACTS),
        other => panic!("the submit was not denied: {other:?}"),
    }
    let denied = audit_lines(&h, "denied");
    assert_eq!(denied.len(), 1, "{denied:?}");
    assert_eq!(denied[0]["reason"], UNREADABLE_FACTS);
    assert_eq!(denied[0]["detail"], entry.as_str());
    assert!(h.runner.starts().is_empty());
}

#[test]
fn a_dispatch_read_that_cannot_be_read_ends_the_run_telling_no_path() {
    let entry = format!("{OUTSIDE} cannot be read (permission denied)");
    let (h, reason) =
        a_fact_changed_after_submit(|h| *h.unreadable.lock().unwrap() = vec![entry.clone()]);
    assert_eq!(reason, format!("{DISPATCH_REFUSED}: {UNREADABLE_FACTS}"));
    let refused = audit_lines(&h, "dispatch-refused");
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(refused[0]["reason"], reason.as_str());
    assert_eq!(refused[0]["detail"], entry.as_str());
    // The requester's list and notices carry the run's reason alone.
    let view = serde_json::to_string(&h.list_as("ada")).unwrap();
    assert!(!view.contains(OUTSIDE), "{view}");
    let op = Op::Notices {
        from: h.creds["ada"].clone(),
    };
    let notices = h.client().call(&op).unwrap();
    assert!(matches!(notices, Reply::Notices { .. }), "{notices:?}");
    let shown = serde_json::to_string(&notices).unwrap();
    assert!(!shown.contains(OUTSIDE), "{shown}");
}

#[test]
fn a_take_that_finds_a_new_hold_shows_that_hold_not_no_free_slot() {
    let reason = "free space on the build volume is below the service's floor";
    let h = Harness::start(&["ada"]);
    h.slots.state.lock().unwrap().hold_at_take = Some(reason.into());
    let a = h.submit("ada", "k1");
    let deadline = Instant::now() + PATIENCE;
    while h.list().hold.as_deref() != Some(reason) {
        assert!(Instant::now() < deadline, "the hold never read the floor");
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        h.audit_events("held", a),
        1,
        "the floor is the first and only hold the run shows"
    );
    assert!(h.slots.state.lock().unwrap().takes.is_empty());
    assert!(h.runner.starts().is_empty());

    h.slots.state.lock().unwrap().hold = None;
    assert_eq!(h.wait_starts(1), vec![a]);
    h.runner.finish(a);
    assert!(matches!(
        h.wait("ada", a),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
    let slots = h.slots.state.lock().unwrap();
    assert_eq!(slots.releases.len(), 1, "the one take is freed once");
}

#[test]
fn a_build_volume_under_its_floor_holds_only_the_runs_that_build_on_it() {
    let floor = "free space on the build volume is below the service's floor";
    let h = Harness::start_edited(&["ada", "bo"], |root, config| {
        // Bo's lane builds on the second volume, ada's on `disk`.
        let gate = root.join("gate");
        fs::create_dir_all(gate.join("hylla-build-bo")).unwrap();
        fs::remove_dir(config.disk.join("hylla-build-bo")).unwrap();
        config.build_volumes = Some(vec![config.disk.clone(), gate]);
    });
    let gate = h.config.disk.with_file_name("gate");
    h.slots
        .state
        .lock()
        .unwrap()
        .volume_holds
        .insert(gate, floor.into());
    let b = h.submit("bo", "k1");
    let deadline = Instant::now() + PATIENCE;
    while h.list().hold.as_deref() != Some(floor) {
        assert!(Instant::now() < deadline, "bo's volume never held it");
        thread::sleep(Duration::from_millis(10));
    }
    // Ada, queued behind bo, builds on `disk`, which has room, so it goes first.
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    assert_eq!(h.list().hold.as_deref(), Some(floor), "bo still waits");
    assert_eq!(h.runner.starts(), vec![a]);

    h.slots.state.lock().unwrap().volume_holds.clear();
    assert_eq!(h.wait_starts(2), vec![a, b]);
    for (holder, id) in [("ada", a), ("bo", b)] {
        h.runner.finish(id);
        assert!(matches!(
            h.wait(holder, id),
            Reply::End {
                state: State::Ok,
                ..
            }
        ));
    }
}

/// The floor holds of the harness's two build volumes, as the production slots word them.
pub(super) const DISK_FLOOR: &str =
    "free space on the build volume disk is below the service's floor";
pub(super) const GATE_FLOOR: &str =
    "free space on the build volume gate is below the service's floor";

/// Bo's lane builds on a second build volume, `gate`; every other lane on `disk`.
pub(super) fn bo_on_gate(root: &Path, config: &mut Config) {
    let gate = root.join("gate");
    fs::create_dir_all(gate.join("hylla-build-bo")).unwrap();
    fs::remove_dir(config.disk.join("hylla-build-bo")).unwrap();
    config.build_volumes = Some(vec![config.disk.clone(), gate]);
}

/// Sets the hold the slots read on the build volume `volume`, as one under its floor.
pub(super) fn hold_volume(h: &Harness, volume: &Path, reason: &str) {
    h.slots
        .state
        .lock()
        .unwrap()
        .volume_holds
        .insert(volume.to_path_buf(), reason.into());
}

/// The queued runs, head first.
pub(super) fn queue_of(h: &Harness) -> Vec<RunId> {
    let shared = &h.service.as_ref().unwrap().shared;
    shared.lock().queue.iter().copied().collect()
}

/// One look at the queue's head, as the scheduler makes it, and the queue after it.
pub(super) fn head_look(h: &Harness) -> (&'static str, Vec<RunId>) {
    let shared = &h.service.as_ref().unwrap().shared;
    let look = match shared.head_to_read(&mut shared.lock()) {
        Head::Read(_) => "read",
        Head::Idle => "idle",
        Head::Next => "next",
    };
    (look, queue_of(h))
}

/// Waits until `holder`'s run `id` ends ok.
fn ends_ok(h: &Harness, holder: &str, id: RunId) {
    assert!(matches!(
        h.wait(holder, id),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
}

/// Every `held` audit line for run `id` with `reason`.
fn held_lines(h: &Harness, id: RunId, reason: &str) -> usize {
    super::operator_job_tests::audit_lines(h, "held")
        .into_iter()
        .filter(|line| line["id"] == id.to_string() && line["reason"] == reason)
        .count()
}

#[test]
fn a_held_head_is_audited_once_however_many_runs_move_ahead_and_again_when_disk_holds_it() {
    let h = Harness::start_edited(&["ada", "bo"], bo_on_gate);
    let gate = h.config.disk.with_file_name("gate");
    hold_volume(&h, &gate, GATE_FLOOR);
    let b = h.submit("bo", "k1");
    until_hold(&h, GATE_FLOOR);
    // Ada builds on `disk`, which has room, so each of its runs moves ahead of bo's and starts.
    let mut started = Vec::new();
    for key in ["k1", "k2", "k3"] {
        let a = h.submit("ada", key);
        started.push(a);
        assert_eq!(h.wait_starts(started.len()), started);
        h.runner.finish(a);
        ends_ok(&h, "ada", a);
        until_hold(&h, GATE_FLOOR);
    }
    assert_eq!(
        held_lines(&h, b, GATE_FLOOR),
        1,
        "one line for bo's one hold"
    );

    // `disk` goes short too, which holds a run on every volume: bo's head gets a line for that
    // hold, and ada's next run waits behind it.
    hold_volume(&h, &h.config.disk, DISK_FLOOR);
    until_hold(&h, DISK_FLOOR);
    let a = h.submit("ada", "k4");
    assert_eq!(head_look(&h), ("idle", vec![b, a]));
    assert_eq!(held_lines(&h, b, DISK_FLOOR), 1);
    assert_eq!(held_lines(&h, b, GATE_FLOOR), 1);
    h.slots.state.lock().unwrap().volume_holds.clear();
    started.extend([b, a]);
    assert_eq!(h.wait_starts(started.len()), started);
    for (holder, id) in [("bo", b), ("ada", a)] {
        h.runner.finish(id);
        ends_ok(&h, holder, id);
    }
}

/// Waits until the list shows `reason` as the hold.
fn until_hold(h: &Harness, reason: &str) {
    let deadline = Instant::now() + PATIENCE;
    while h.list().hold.as_deref() != Some(reason) {
        assert!(
            Instant::now() < deadline,
            "the hold never read {reason:?}: {:?}",
            h.list().hold
        );
        thread::sleep(Duration::from_millis(10));
    }
}

/// A hold every run shares, beside bo's own volume under its floor.
#[derive(Debug, Clone, Copy)]
enum SharedHold {
    /// The 1-minute load, which the measured slots read for every volume.
    Load,
    /// Both slots taken by other holders' runs.
    EverySlotBusy,
}

#[test]
fn a_run_on_another_volume_stays_put_under_a_hold_every_run_shares() {
    for shared in [SharedHold::Load, SharedHold::EverySlotBusy] {
        let h = Harness::start_edited(&["ada", "bo", "cy", "dee"], bo_on_gate);
        let mut first = Vec::new();
        match shared {
            SharedHold::Load => {
                h.slots.state.lock().unwrap().hold =
                    Some("the 1-minute load is at or over the service's limit".into());
            }
            SharedHold::EverySlotBusy => {
                first = vec![h.submit("cy", "k1"), h.submit("dee", "k1")];
                assert_eq!(h.wait_starts(2), first, "{shared:?}");
            }
        }
        hold_volume(&h, &h.config.disk.with_file_name("gate"), GATE_FLOOR);
        let b = h.submit("bo", "k1");
        until_hold(&h, GATE_FLOOR);
        let a = h.submit("ada", "k1");
        assert_eq!(head_look(&h), ("idle", vec![b, a]), "{shared:?}");
        assert_eq!(h.runner.starts(), first, "{shared:?}: nothing more started");

        // Once the shared hold lifts, ada's run moves ahead of bo's, which its volume still holds.
        match shared {
            SharedHold::Load => h.slots.state.lock().unwrap().hold = None,
            SharedHold::EverySlotBusy => {
                h.runner.finish(first[0]);
                ends_ok(&h, "cy", first[0]);
            }
        }
        let mut started = first.clone();
        started.push(a);
        assert_eq!(h.wait_starts(started.len()), started, "{shared:?}");
        assert_eq!(queue_of(&h), vec![b], "{shared:?}");
        h.slots.state.lock().unwrap().volume_holds.clear();
        if let SharedHold::EverySlotBusy = shared {
            h.runner.finish(first[1]);
            ends_ok(&h, "dee", first[1]);
        }
        started.push(b);
        assert_eq!(h.wait_starts(started.len()), started, "{shared:?}");
        for (holder, id) in [("ada", a), ("bo", b)] {
            h.runner.finish(id);
            ends_ok(&h, holder, id);
        }
    }
}

#[test]
fn with_no_run_queued_the_list_shows_the_hold_of_each_build_volume() {
    let h = Harness::start_edited(&["ada", "bo"], bo_on_gate);
    let gate = h.config.disk.with_file_name("gate");
    assert_eq!(h.list().hold, None);
    hold_volume(&h, &gate, GATE_FLOOR);
    assert_eq!(
        h.list().hold.as_deref(),
        Some(GATE_FLOOR),
        "a volume short alone"
    );
    hold_volume(&h, &h.config.disk, DISK_FLOOR);
    assert_eq!(
        h.list().hold.as_deref(),
        Some(DISK_FLOOR),
        "`disk`'s floor holds a run on every volume, so it is the one hold shown"
    );
    h.slots.state.lock().unwrap().hold =
        Some("the 1-minute load is at or over the service's limit".into());
    h.slots.state.lock().unwrap().volume_holds.clear();
    assert_eq!(
        h.list().hold.as_deref(),
        Some("the 1-minute load is at or over the service's limit"),
        "a hold every volume shares, once"
    );
}

#[test]
fn a_blocked_dispatch_read_lets_another_session_list_and_read_its_result() {
    let h = Harness::start(&["ada", "bo"]);
    // Bo's run ends first, so bo has a finished result to read while ada's read blocks.
    let b = h.submit("bo", "k1");
    assert_eq!(h.wait_starts(1), vec![b]);
    h.runner.finish(b);
    assert!(matches!(
        h.wait("bo", b),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));

    // Both slots busy, so ada's submit read is done before the gate is armed.
    h.slots.state.lock().unwrap().held = [Some("other".into()), Some("other".into())];
    let a = h.submit("ada", "k1");
    let release = h.gate.arm();
    h.slots.state.lock().unwrap().held = [None, None];
    assert_eq!(h.gate.wait_blocked(1), vec!["ada".to_string()]);

    // Each call takes the service's lock; a read made under it would fail the client's bounded
    // read, and the dropped release would let the scheduler go.
    let view = h.list_as("bo");
    assert!(
        view.queued.is_empty() && view.running.is_empty(),
        "{view:?}"
    );
    assert_eq!(
        view.others.queued, 1,
        "ada's head is still queued: {view:?}"
    );
    let op = Op::RunResult {
        from: h.creds["bo"].clone(),
        id: b,
    };
    match h.client().call(&op).unwrap() {
        Reply::RunResult { run } => {
            assert_eq!(run.id, b);
            assert_eq!(run.state, State::Ok);
        }
        other => panic!("bo's result gave {other:?}"),
    }
    assert_eq!(
        h.runner.starts(),
        vec![b],
        "nothing starts while the read blocks"
    );
    assert_eq!(h.slots.state.lock().unwrap().takes.len(), 1);

    release.release();
    assert_eq!(h.wait_starts(2), vec![b, a]);
    h.runner.finish(a);
    assert!(matches!(
        h.wait("ada", a),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
    assert_eq!(
        h.gate.reads_of("ada"),
        2,
        "one submit read and one dispatch read"
    );
    assert_eq!(h.audit_events("dispatch-refused", a), 0);
    assert_eq!(h.audit_events("admitted", a), 1);
}

#[test]
fn a_submit_while_the_heads_read_blocks_reads_the_head_again_and_starts_it_once() {
    let h = Harness::start(&["ada", "bo"]);
    h.slots.state.lock().unwrap().held = [Some("other".into()), Some("other".into())];
    let a = h.submit("ada", "k1");
    let release = h.gate.arm();
    h.slots.state.lock().unwrap().held = [None, None];
    assert_eq!(h.gate.wait_blocked(1), vec!["ada".to_string()]);

    // The head stays ada, but bo's submit changes the queue while ada's read blocks.
    let b = h.submit("bo", "k1");
    release.release();

    assert_eq!(h.wait_starts(2), vec![a, b], "the head starts first, once");
    assert_eq!(
        h.gate.reads_of("ada"),
        3,
        "the stale dispatch read is made again"
    );
    assert_eq!(
        h.gate.reads_of("bo"),
        2,
        "one submit read and one dispatch read"
    );
    assert_eq!(h.audit_events("dispatch-refused", a), 0);
    assert_eq!(h.audit_events("admitted", a), 1);
    assert_eq!(h.slots.state.lock().unwrap().takes.len(), 2);
    for (holder, id) in [("ada", a), ("bo", b)] {
        h.runner.finish(id);
        assert!(matches!(
            h.wait(holder, id),
            Reply::End {
                state: State::Ok,
                ..
            }
        ));
        assert_eq!(h.ended_notices(holder, id), 1);
    }
}

#[test]
fn a_stop_that_comes_while_the_heads_read_blocks_starts_nothing() {
    let mut h = Harness::start(&["ada"]);
    h.slots.state.lock().unwrap().held = [Some("other".into()), Some("other".into())];
    let a = h.submit("ada", "k1");
    let release = h.gate.arm();
    h.slots.state.lock().unwrap().held = [None, None];
    assert_eq!(h.gate.wait_blocked(1), vec!["ada".to_string()]);

    // The stop joins the scheduler, which waits on the read, so it runs on its own thread; the
    // read goes on only once the stop has begun.
    let service = h.service.take().unwrap();
    let shared = Arc::clone(&service.shared);
    let (stopped_tx, stopped) = mpsc::channel();
    let stopper = thread::spawn(move || {
        service.stop();
        let _ = stopped_tx.send(());
    });
    let deadline = Instant::now() + PATIENCE;
    while !shared.stopping.load(std::sync::atomic::Ordering::SeqCst) {
        assert!(Instant::now() < deadline, "the stop never began");
        thread::sleep(Duration::from_millis(10));
    }
    release.release();
    assert!(
        stopped.recv_timeout(PATIENCE).is_ok(),
        "the stop never ended"
    );
    stopper.join().unwrap();

    // The scheduler has ended, so its try at the head is over.
    assert!(h.runner.starts().is_empty(), "{:?}", h.runner.starts());
    let slots = h.slots.state.lock().unwrap();
    assert!(slots.takes.is_empty(), "{:?}", slots.takes);
    assert!(slots.held.iter().all(Option::is_none), "{:?}", slots.held);
    assert_eq!(h.audit_events("admitted", a), 0);
    assert_eq!(h.audit_events("dispatch-refused", a), 0);
    assert_eq!(
        h.gate.reads_of("ada"),
        2,
        "one submit read and one dispatch read"
    );
}

#[test]
fn a_head_cancelled_while_its_read_blocks_starts_nothing_and_the_next_run_starts() {
    let h = Harness::start(&["ada", "bo"]);
    h.slots.state.lock().unwrap().held = [Some("other".into()), Some("other".into())];
    let a = h.submit("ada", "k1");
    let b = h.submit("bo", "k1");
    let release = h.gate.arm();
    h.slots.state.lock().unwrap().held = [None, None];
    assert_eq!(h.gate.wait_blocked(1), vec!["ada".to_string()]);
    // Bounded by the client's read, before the test takes the lock itself.
    assert_eq!(h.list_as("bo").queued.len(), 1);

    // No client op cancels a queued run, so the test ends the head as the service's own cancel
    // does: out of the queue, then ended cancelled.
    {
        let shared = &h.service.as_ref().unwrap().shared;
        let mut inner = shared.lock();
        assert_eq!(inner.pop_head(), Some(a));
        shared.cancel_queued(&mut inner, a, "cancelled", None);
    }
    release.release();

    assert_eq!(h.wait_starts(1), vec![b], "only the next run starts");
    match h.wait("ada", a) {
        Reply::End {
            id,
            state: State::Cancelled,
            code: None,
            reason: Some(reason),
            held: None,
        } if id == a => assert_eq!(reason, "cancelled"),
        other => panic!("the cancelled head did not end cancelled: {other:?}"),
    }
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.takes.len(), 1, "{:?}", slots.takes);
        assert!(
            slots.takes[0].1.starts_with(&format!("bo run={b} ")),
            "{:?}",
            slots.takes
        );
    }
    assert_eq!(h.gate.wait_blocked(1), vec!["ada".to_string()]);
    assert_eq!(
        h.gate.reads_of("ada"),
        2,
        "the stale read is not made again"
    );
    assert_eq!(h.audit_events("dispatch-refused", a), 0);
    assert_eq!(h.audit_events("admission-failed", a), 0);
    assert_eq!(h.audit_events("admitted", a), 0);
    assert_eq!(h.audit_events("ended", a), 1);
    assert_eq!(h.ended_notices("ada", a), 1);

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
fn a_claim_whose_take_panicked_is_named_once_by_the_next_start() {
    let mut h = Harness::start(&["ada", "bo"]);
    h.slots.state.lock().unwrap().panic_take_once = true;
    let a = h.submit("ada", "k1");
    let end = h.wait("ada", a);
    assert!(
        matches!(
            end,
            Reply::End {
                state: State::Cancelled,
                ..
            }
        ),
        "{end:?}"
    );
    let recorded = h
        .service
        .as_ref()
        .unwrap()
        .shared
        .lock()
        .store
        .meta(a)
        .unwrap()
        .unwrap();
    assert!(
        recorded.slot.is_none() && recorded.lock_open(),
        "{recorded:?}"
    );
    let held = recorded.held.clone().expect("the claim keeps a reason");

    h.restart();
    let lines = h.service.as_ref().unwrap().leftover_lines();
    let named = format!("{a} ");
    let naming: Vec<&String> = lines.iter().filter(|line| line.contains(&named)).collect();
    assert_eq!(naming.len(), 1, "{lines:?}");
    let line = naming[0];
    assert!(
        line.starts_with(&format!(
            "heavy: {a} (ada) ended cancelled and keeps a claim whose slot is not known (slot \
             unknown): "
        )),
        "{line}"
    );
    assert!(line.contains(&held), "{line}");
    assert!(
        line.ends_with(&format!(
            "; reconcile {a} attest at the console frees its record once no lock of its own stands; \
             held at the console says why"
        )),
        "{line}"
    );
    let shown = super::reconcile_tests::console(&h, "held\n");
    assert!(
        shown.contains(&format!("{a} ada cancelled slot unknown")),
        "{shown}"
    );
}

/// A lane's `cargo xtask ci-job <name>` under `run_env = "operator"` starts the service's own
/// argv, on the config's cargo, for a name on `ci_jobs`. `all`, a checkout job and a name the
/// list lacks each get the one unlisted text, and nothing starts for them.
#[test]
fn a_listed_ci_job_is_admitted_through_the_service_and_all_or_an_unlisted_name_is_refused() {
    let h = Harness::start_edited(&["ada"], |_, config| config.run_env = RunEnv::Operator);
    let submit = |key: &str, job: &str| {
        let op = Op::Submit {
            key: key.into(),
            checkout: h.lanes["ada"].clone(),
            argv: ["cargo", "xtask", "ci-job", job].map(String::from).to_vec(),
            env: BTreeMap::new(),
        };
        h.client().call(&op).unwrap()
    };
    for (key, job) in [
        ("k1", "all"),
        ("k2", "tauri-suites"),
        ("k3", "frontend-static"),
    ] {
        match submit(key, job) {
            Reply::Denied { reason } => assert_eq!(reason, CI_JOB_REFUSED, "{job}"),
            other => panic!("{job} was not denied: {other:?}"),
        }
    }
    assert!(h.runner.starts().is_empty());
    let id = match submit("k4", "lint") {
        Reply::Submitted { id, .. } => id,
        other => panic!("lint was not submitted: {other:?}"),
    };
    let deadline = Instant::now() + PATIENCE;
    while h.runner.starts() != [id] {
        assert!(Instant::now() < deadline, "starts: {:?}", h.runner.starts());
        thread::sleep(Duration::from_millis(10));
    }
    let runs = h.runner.runs.lock().unwrap();
    let admitted = &runs[0].admitted;
    assert_eq!(admitted.program, h.config.cargo);
    assert_eq!(
        admitted.args,
        [
            "run",
            "--locked",
            "--quiet",
            "--package",
            "xtask",
            "--",
            "ci-job",
            "lint"
        ]
    );
    assert_eq!(admitted.cwd, h.lanes["ada"]);
}
