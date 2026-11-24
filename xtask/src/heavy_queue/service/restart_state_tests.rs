//! One table of every state this service's own code can leave at a restart, each built through
//! the seams the single-case tests use, then the service restarted, then three things asserted:
//! that no session's ordinary admission is held past a limit this code names (driven through the
//! seams to one second before the limit and to the limit, or shown open at once, or refused at
//! once instead of waiting); what frees the slot or the hold; and that the start line, the held
//! list or the list's hold names it. [`Left`] lists the states; [`walk`], [`Left::next`] and
//! [`Left::index`] match every variant with no wildcard, and the test checks that the walk meets
//! each index once, so a new state does not pass until it is walked.
//!
//! The table is tied to production in these places. [`rows_of`] matches every store [`State`]
//! with no wildcard, so a new store state does not compile until it names rows; which rows it
//! names is a list kept by hand, and the test checks only that each is walked. Each kept end's
//! walk asserts that the record holds [`KeptFor::held`], the text production writes. [`kept_rows`]
//! maps every runner held reason ([`HeldReason`]) to its row alone and its row after
//! `cancelled; ` with no wildcard, so a new held reason does not compile without its rows, and two
//! tests check those rows' texts against [`HeldReason::text`] and that no other row is left.
//! Tied by hand: the three fixed held texts the service writes, `START_FAILED`, `DROPPED` and
//! `RELEASE_FAILED` in `service.rs` ([`SERVICE_HELD`]); the uncertain start it writes with a
//! doubt after `; ` ([`SERVICE_DOUBTED`]: one row walks the doubt of a kept completion; the doubts
//! of a recorded child, a reported spawn, an unrecorded lock line, missing meta and a failed read
//! are not walked); and the held texts it builds with a run's id (an admission that failed after
//! its take, a take that panicked, a stop while admitting), which are listed here, not in
//! production.
//!
//! What frees each state, and what bounds ordinary admission meanwhile:
//!
//! - A run found queued is cancelled by the restart and keeps nothing: admission is open at once.
//! - A run found admitting, with its slot and lock line recorded or with neither, started
//!   nothing: the tick frees it, after a search of the slot locks when no line is recorded.
//! - A run found spawning or running with its child recorded keeps its slot while the child or
//!   its group lives, and the tick frees it once both are gone. With no child recorded, or with
//!   its group number now given to other processes, only `reconcile <run> attest` frees it.
//! - A run whose output a process outside its group holds is kept until that process ends, then
//!   the tick frees it; it counts as waiting meanwhile, and as lost for admission past the
//!   waiting limit. A run whose output passed the bound refuses its holder's runs at once, and
//!   the refusal lifts with its claim.
//! - A run that ended with its slot kept for its group (`group-live`, `cancelled`, a stop at the
//!   output bound or at `max_run_secs`) is freed by the tick once its group empties and its output
//!   and hold file read free. A run that ended with its slot kept because its output stayed open
//!   (`no-eof`, alone or after `cancelled; `) lost its held pipe's read end with the service that
//!   ran it; its hold file stands in for the pipe, so the tick frees it once its group empties and
//!   its output and hold file read free. A release that failed is freed by a plain reconcile. Every
//!   other kept reason the runners and the service write has no recorded proof: a plain reconcile
//!   refuses and names `reconcile <run> attest`, which refuses while the recorded child or its
//!   group lives, and frees the run's exact lock line once both are gone, or at once when no spawn
//!   was recorded. A cancel whose own evidence kept the claim records `cancelled; <reason>`, and is
//!   freed as that reason is; a cancel that won over a logged run whose child record was not saved
//!   records `cancelled; child-unlogged`, so the tick never frees it on its group alone. A run kept
//!   for its group whose group number a new process took is never freed by the tick; a plain
//!   reconcile refuses and names the attested form, which frees it. A start whose spawn was not
//!   attempted, whose release then failed, keeps that proof, and a plain reconcile frees it on it;
//!   the tick does not. A start whose runner said spawn not attempted while a doubt stands records
//!   `start failed: ...; <doubt>`, is an uncertain start with no spawn recorded, and only
//!   `reconcile <run> attest` frees it.
//! - A run the scheduler's stop cancels while it is admitting keeps a claim that names no slot,
//!   after its take: the start line and `held` name it, and `reconcile <run> attest` finds its
//!   line by a search of the slot locks and frees it. Its slot is held meanwhile; the other admits.
//! - A run kept for its group whose holder has left the config is freed as any such run is. A
//!   claim that names no slot whose holder has left the config stays an ordinary claim, since its
//!   record names no job: `held` names it, the tick does not free it, a plain reconcile refuses
//!   and names `reconcile <run> attest`, which finds its line by a search of the slot locks and
//!   frees it; the other slot admits meanwhile.
//! - A release that worked but whose record failed leaves its record open on a free lock: no tick
//!   frees it, and a plain reconcile records it free. An admission that failed after its take
//!   keeps its slot with the proof that the runner was never called, and a plain reconcile frees
//!   it on that proof. A take that panicked keeps a claim with no slot named: the start line and
//!   `held` name it, and `reconcile <run> attest` records it free once a search of the slot locks
//!   finds no line of the run. The walk's take took nothing, so both slots admit.
//! - A live run whose record stops parsing before it ends is set aside by the restart. A clean end
//!   freed its slot on the runner's word, so no lock names the record: both slots admit at once,
//!   and the record counts as lost only within [`Config::waiting_limit_secs`] from its first
//!   sighting. A kept end kept its slot, which its holder line names, so the record counts as lost
//!   while that line stands: the other slot admits at once, and once it is lost too every submit
//!   is refused. The restart keeps nothing of the claim in memory, so the start line and `held`
//!   name `reconcile <run> attest`, which frees the slot the lock names on the operator's word;
//!   the record then counts only within the waiting limit, and the hand repair clears it with no
//!   restart.
//! - A set-aside record a person removed by hand, as its start line allows, leaves its lock naming
//!   a run with no record. The restart's start line and `held` name the slot and `reconcile <run>
//!   attest`; the claims count it as lost while the line stands, so once the other slot is lost
//!   too every submit is refused at once; a plain reconcile refuses and names the attested form,
//!   which releases the lock by its exact line, audited, and the slot admits at once.
//! - Every such claim keeps one slot, so the other slot admits at once. A claim the tick frees by
//!   itself once its run's processes end is waiting; every other one, and one whose group number
//!   went to new processes, is lost. A waiting claim counts as lost for admission once
//!   [`Config::waiting_limit_secs`] has passed since the end its record names; nothing is freed
//!   then, and the tick still frees it once its proof holds. When every slot is lost each submit
//!   is refused with [`ALL_SLOTS_LOST`] at once: nothing waits without end. When waiting and lost
//!   claims take every slot together, a submit queues and the hold names the wait
//!   (`lost_slots_tests`).
//! - On the production lock folders: a take cut off before its holder file was renamed into place
//!   leaves a folder with only [`HOLDER_TEMP`], which no search can name, so the tick refuses the
//!   admitting run's free and audits it once; the folder's removal by hand lets the tick free it. A
//!   take whose cleanup failed keeps its folder and its claim: `reconcile <run> attest` refuses
//!   while the folder stands, naming it and its removal by hand, and frees the record once it is
//!   gone; the folder's removal also lets its slot admit.
//! - The gate's marker holds admission until [`Config::gate_marker_limit_secs`] from its modified
//!   time, when the service starts with it standing too; a marker already past it admits at once
//!   and is audited once. A marker whose age cannot be read, or whose modified time is in the
//!   future, holds until the limit from when this service first saw it so, then admits and is
//!   audited once. That first sighting lives in the running service, so a restart counts again
//!   from its own: each start bounds the hold by one limit.
//! - An operator job found queued is cancelled by the restart and holds nothing. One found
//!   admitting started nothing and is freed by the restart itself, also once its operator left
//!   the config, since its admitting write marks its record a job's. A kept hold, of a job found
//!   live or of one that ended with its hold kept, lifts ordinary admission at its
//!   `held_limit_secs` on the unix-second clock its record names, strict or beside; its evidence
//!   (an empty group, a removed marker) or the attested `clear-job` frees its record.
//!
//! - The service id file: its first write cut off after its temp file and before its rename leaves
//!   no id file, and no lock carries the id the temp file held, since no take comes before the
//!   open that writes it; the next start makes a new id, renames it into place, and admits at
//!   once, its lines carrying that id. A stop after the write and before any take leaves the id,
//!   which the next start reads back. An id file lost, or one that cannot be read (with a stale
//!   temp file beside it), while a lock with that id stands for a run a crash left running, gets
//!   a new id; a file that cannot be read is named on the start line and in the audit. The run's
//!   record names its lock line, so its claim stays its own and the tick frees it by those exact
//!   bytes. A lock with the old id that no record names reads as another service's: it counts as
//!   busy only, so the other slot admits at once, and `held` names its folder, the old id and its
//!   removal by hand; once a person removed that folder, its slot admits at once.
//! - Another holder's lock, on slots that list their folders: other run services' locks in every
//!   slot count as busy only within [`Config::waiting_limit_secs`] from the earlier of their holder
//!   files' time and this start's first sighting, so a submit queues, and at the limit every submit
//!   and queued head is refused with [`OTHERS_PAST_LIMIT`]; locks already past it refuse at once.
//!   A lock whose age cannot be told, and another service's take cut off before its holder file,
//!   count from this start's first sighting, and a restart counts again from its own. `held` names
//!   each one's clock and its removal by hand, which admits at once. A run cut off admitting whose
//!   own lock carries a line with no id is its claim's, never another holder's lock, however old
//!   its file is, and the tick frees it by that line. A restart-left waiting claim beside another
//!   service's lock past the limit queues a submit until the claim's own waiting limit, then the
//!   two refuse together; the tick frees the claim once its child is gone.
//! - On the production lock folders: this service's `free-lock` cut off midway by a crash, after
//!   heavy-run's free moved the holder file aside, leaves only `holder.freeing-<token>` in the
//!   folder. The next start names no run for it; `held` gives it a clock from this start's first
//!   sighting, since it shows no holder file, and names `free-lock` as its way out; a submit
//!   queues behind it within the limit; `free-lock` finishes the free, and the queued run starts.
//! - A lock with this service's id that names a run more than [`PASS_MAX`] above the counter, as
//!   any process of this user can write, moves no counter: the start line names it, a take never
//!   gives out its number, the other slot admits at once, and `reconcile <run> attest` frees it.
//! - The hold file, read for a claim kept for `no-eof`, for `cancelled; no-eof`, for its group,
//!   and for a run found running ([`Left::Hold`], [`hold_walk`]): each hold reading (free, held,
//!   not the child's file, and an identity file of two numbers, which an older program wrote with
//!   no hold file) crossed with the output's (free, held). A process that keeps either file locked
//!   keeps the claim waiting until the waiting limit, then lost for admission only, and the tick
//!   frees it once that process ends. A hold file not shown to be the child's is lost at once and
//!   only `reconcile <run> attest` frees it; so is a claim kept for `no-eof` or for its group
//!   whose run has no hold file, while a run found running with no hold file keeps the output's
//!   proof alone. A hold file made with no identity file beside it, by a start cut off inside the
//!   making of its output, is a spawn never recorded, freed only on the operator's word. A lost
//!   service id file changes nothing of a hold file's proof.
//!
//! States this code cannot leave, so they have no variant:
//!
//! - An admitting record with its lock line but no slot: one write records both.
//! - An operator job's kept hold with its output open: a restart cannot see the output, so it
//!   rebuilds the hold with `output_open` false, waiting on the job's group, where the output's
//!   holder is. The job held with its group unproven is that same hold. [`Job::HeldOutputOpen`]
//!   asserts the change.
//! - An operator job whose job left the config holds strictly whatever form it started in; its
//!   beside walk asserts the strict hold.
//! - An end the store could not record lives in memory only; a restart reads the record as it is,
//!   which is one of the states above.

use std::any::Any;
use std::sync::atomic::AtomicU64;

use super::admission_tests::{Harness, HoldProbe, OutputProbe, slot_path};
use super::console::{OUTPUT_HELD, group_kept, output_kept};
use super::leftover_tick_tests::{
    OutputHolder, PGID, PID, START, child_lives, grow_output, lost_run, output_of, tick,
};
use super::lock_slots_tests::{
    mounted, plenty, refuse_remove_dir, start_with, wait_for_hold, write_half_then_fail,
};
use super::lost_slots::OTHERS_PAST_LIMIT;
use super::lost_slots_tests::{
    denied, lost_at, record_path, spoil_record, unreadable_end_lines, wait_at,
};
use super::operator_job_tests::{
    ORCH, accepted, active, exits_3, gated, harness_job, hold_at, job_holds, job_run_left_in,
    job_run_marked_in, job_waits, kept as kept_hold, leaves_its_marker, leaves_its_output_open,
    restarted_while_it_runs, root, start as start_job, thread_ended, until,
};
use super::reconcile_tests::{OTHER, console, events, meta, reconcile};
use super::restart_reconcile_tests::{AT_LOCK_LINE, cut_off_admitting};
use super::*;
use crate::heavy_queue::command_runner::{HOLD_ID_ABSENT, HOLD_REPLACED, OUTPUT_ID_MISSING};
use crate::heavy_queue::fixture_runner::{self as fixture, HeldReason};
use crate::heavy_queue::lock_slots::{
    GATE_ON, GATE_PAST_LIMIT, GATE_PAST_LIMIT_EVENT, GateClock, LockSlots, Probe,
};
use crate::heavy_queue::operator_job::{
    DEFAULT_HELD_LIMIT_SECS, Group, JOB_MARKER_HOLDS, JOB_RUNS, OperatorJob,
};
use crate::heavy_queue::store::{
    FailWrite, PASS_MAX, RESTARTED, SERVICE_ID_FILE, ServiceId, WriteStep,
};
use crate::heavy_run::{self, HOLDER_FILE, HOLDER_TEMP, LOCK_DIRS, LockOps};

/// Every state this service's code can leave at a restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    /// An ordinary run that waited in the queue.
    Queued,
    /// A run cut off admitting after its slot and lock line were recorded.
    AdmittingWithLine,
    /// A run cut off admitting after its take, before its slot and lock line were recorded.
    AdmittingNoLine,
    /// A run cut off spawning after its child was recorded.
    SpawningRecorded,
    /// A run cut off spawning before any child was recorded.
    SpawningUnrecorded,
    /// A running run whose child still lives.
    RunningChildAlive,
    /// A running run whose child and group are gone.
    RunningChildGone,
    /// A running run whose child is gone and whose group number now names other processes.
    RunningGroupReused,
    /// A running run whose child is gone while a process outside its group holds its output.
    OutputHeldOutside,
    /// A running run whose output, which no owner reads now, is past the bound.
    OutputPastBound,
    /// A run that ended with its slot kept, for this reason.
    EndedKept(KeptFor),
    /// Restart-left claims with no spawn recorded in every slot.
    AllSlotsLost,
    /// On the production lock folders, a run cut off admitting whose folder holds only the take's
    /// temporary file.
    AdmittingTmpOnlyFolder,
    /// On the production lock folders, a failed take whose cleanup left its folder.
    AdmissionLeftFolder,
    /// The gate's marker, younger than its limit.
    GateMarkerYoung,
    /// The gate's marker, already past its limit.
    GateMarkerPastLimit,
    /// A run whose release worked but whose record of it failed, so its record stays open.
    ReleaseUnrecorded,
    /// A run whose admission failed after its slot was taken.
    AdmissionFailedTaken,
    /// A run whose slot take panicked, so its record names no slot.
    TakePanicked,
    /// The gate's marker, whose age cannot be read.
    GateMarkerUnreadable,
    /// The gate's marker, with a modified time in the future.
    GateMarkerInFuture,
    /// A run that ended with its slot kept for its group, whose group number a new process took.
    EndedKeptGroupReused,
    /// A run the scheduler's stop cancelled while it was admitting, after its take.
    SchedulerStoppedAdmitting,
    /// A run whose spawn was not attempted, whose release then failed.
    ReleaseFailedNotSpawned,
    /// A run kept for its group, whose holder has since left the config.
    HolderLeftConfig,
    /// A claim that names no slot, whose holder has since left the config.
    HolderLeftConfigSlotless,
    /// A live run whose record stopped parsing, which then ended with its slot kept.
    SetAsideKept,
    /// A live run whose record stopped parsing, which then ended cleanly, its slot freed.
    SetAsideReleased,
    /// A slot lock that names a run whose record a person removed by hand.
    RecordGone,
    /// The service id file's first write cut off after its temp file and before its rename.
    ServiceIdTemp,
    /// The service id file written, the service stopped before any take.
    ServiceIdNoTake,
    /// The service id file lost while a lock with that id stands for a run left running.
    ServiceIdLost,
    /// The service id file unreadable, beside a stale temp file, while a lock with that id stands
    /// for a run left running.
    ServiceIdUnreadable,
    /// Other run services' locks in every slot, within the waiting limit.
    OtherWithinLimit,
    /// Other run services' locks in every slot, past the waiting limit.
    OtherPastLimit,
    /// Other run services' locks in every slot whose age cannot be told.
    OtherAgeUntold,
    /// Another run service's take cut off before its holder file, beside its lock past the limit.
    OtherHalfTake,
    /// A run cut off admitting before its line was recorded, whose own lock carries no id.
    AdmittingOwnNoIdLine,
    /// A restart-left waiting claim beside another run service's lock past the limit.
    OtherPastLimitBesideWaiting,
    /// On the production lock folders, this service's `free-lock` of another run service's lock
    /// cut off midway, leaving only the holder file it moved aside.
    FreeLockCutOff,
    /// A lock with this service's id naming a run far above the counter, as any process of this
    /// user can write one.
    OwnIdFarAbove,
    /// An operator job's run, started strict or beside.
    Job(Job, JobForm),
    /// A claim whose free reads the hold file, with how its hold file and its output read.
    Hold(HoldClaim, HoldRow, OutputRow),
    /// A run cut off spawning inside the making of its output: its hold file stands, with no
    /// identity file beside it.
    SpawningHoldNoId,
    /// The service id file lost while a lock with that id stands for a run left running, whose
    /// hold file stands.
    ServiceIdLostHoldFile,
}

/// Why an ended run kept its slot: each held reason the runners and the service record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeptFor {
    GroupLive,
    Cancelled,
    CancelledGroupLive,
    /// Stopped at the output bound while its group still had a member.
    OutputStopped,
    /// Stopped at its `max_run_secs` while its group still had a member.
    RunLimited,
    NoEof,
    NotExited,
    NotOurChild,
    ChildUnlogged,
    WatchUncertain,
    SpawnUnrecorded,
    OwnerFailed,
    /// An uncertain start.
    StartFailed,
    /// A runner that let go of the run without an end.
    Dropped,
    /// A release that failed after the runner affirmed the run's work gone.
    ReleaseFailed,
    /// An accepted cancel whose own evidence kept the claim: each runner reason after
    /// `cancelled; `.
    CancelledNoEof,
    CancelledNotExited,
    CancelledNotOurChild,
    CancelledWatchUncertain,
    CancelledSpawnUnrecorded,
    CancelledOwnerFailed,
    /// A cancel that won over a logged run whose child record was not saved.
    CancelledChildUnlogged,
    /// A start whose runner said spawn not attempted but kept its completion: an uncertain start
    /// that carries its doubt after `; `.
    StartFailedDoubt,
}

/// An operator job's run as a restart finds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Job {
    /// Accepted, waiting to start.
    Pending,
    /// Cut off admitting.
    Admitting,
    /// Cut off admitting, its operator since gone from the config.
    AdmittingOperatorLeft,
    /// Running, its process group recorded.
    LiveGroupRecorded,
    /// Spawning, with no process group recorded.
    LiveGroupUnrecorded,
    /// Running past its `max_secs`.
    LivePastMaxSecs,
    /// Ended with its marker standing.
    HeldMarker,
    /// Ended with a process of its group holding its output open.
    HeldOutputOpen,
    /// Ended with its marker standing, and its job since gone from the config.
    HeldJobGone,
}

/// The form the operator job is declared with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JobForm {
    Strict,
    Beside,
}

/// A claim whose free after a restart reads the run's hold file beside its output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HoldClaim {
    /// Ended with its slot kept for `no-eof`.
    NoEof,
    /// Ended with its slot kept for `cancelled; no-eof`.
    CancelledNoEof,
    /// Ended with its slot kept for its group (`group-live`).
    GroupLive,
    /// Found running by the restart.
    Running,
}

/// How the run's hold file reads after the restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HoldRow {
    /// No open copy holds a lock.
    Free,
    /// A process outside the run's group keeps it locked.
    Held,
    /// The file at its path is not the one the child got.
    Unproven,
    /// The identity file has two numbers: an older program started the run with no hold file.
    OldId,
}

/// How the run's output file reads after the restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputRow {
    /// No process holds it.
    Free,
    /// A process outside the run's group holds it.
    Held,
}

impl Left {
    const FIRST: Self = Self::Queued;
    /// The index of the first kept end.
    const KEPT: usize = 10;
    /// The index of the first state after the kept ends.
    const AFTER_KEPT: usize = Self::KEPT + KeptFor::COUNT;
    /// The index of the first operator job state.
    const JOBS: usize = Self::AFTER_KEPT + 30;
    /// The index of the first state the hold probe reads.
    const HOLDS: usize = Self::JOBS + 2 * Job::COUNT;
    /// How many states the table lists.
    const COUNT: usize = Self::HOLDS + HoldClaim::COUNT * HoldRow::COUNT * OutputRow::COUNT + 2;

    /// This state's place in the table, which the walk meets in order.
    const fn index(self) -> usize {
        match self {
            Self::Queued => 0,
            Self::AdmittingWithLine => 1,
            Self::AdmittingNoLine => 2,
            Self::SpawningRecorded => 3,
            Self::SpawningUnrecorded => 4,
            Self::RunningChildAlive => 5,
            Self::RunningChildGone => 6,
            Self::RunningGroupReused => 7,
            Self::OutputHeldOutside => 8,
            Self::OutputPastBound => 9,
            Self::EndedKept(why) => Self::KEPT + why.index(),
            Self::ReleaseUnrecorded => Self::AFTER_KEPT,
            Self::AdmissionFailedTaken => Self::AFTER_KEPT + 1,
            Self::TakePanicked => Self::AFTER_KEPT + 2,
            Self::AllSlotsLost => Self::AFTER_KEPT + 3,
            Self::AdmittingTmpOnlyFolder => Self::AFTER_KEPT + 4,
            Self::AdmissionLeftFolder => Self::AFTER_KEPT + 5,
            Self::GateMarkerYoung => Self::AFTER_KEPT + 6,
            Self::GateMarkerPastLimit => Self::AFTER_KEPT + 7,
            Self::GateMarkerUnreadable => Self::AFTER_KEPT + 8,
            Self::GateMarkerInFuture => Self::AFTER_KEPT + 9,
            Self::EndedKeptGroupReused => Self::AFTER_KEPT + 10,
            Self::SchedulerStoppedAdmitting => Self::AFTER_KEPT + 11,
            Self::ReleaseFailedNotSpawned => Self::AFTER_KEPT + 12,
            Self::HolderLeftConfig => Self::AFTER_KEPT + 13,
            Self::HolderLeftConfigSlotless => Self::AFTER_KEPT + 14,
            Self::SetAsideKept => Self::AFTER_KEPT + 15,
            Self::SetAsideReleased => Self::AFTER_KEPT + 16,
            Self::RecordGone => Self::AFTER_KEPT + 17,
            Self::ServiceIdTemp => Self::AFTER_KEPT + 18,
            Self::ServiceIdNoTake => Self::AFTER_KEPT + 19,
            Self::ServiceIdLost => Self::AFTER_KEPT + 20,
            Self::ServiceIdUnreadable => Self::AFTER_KEPT + 21,
            Self::OtherWithinLimit => Self::AFTER_KEPT + 22,
            Self::OtherPastLimit => Self::AFTER_KEPT + 23,
            Self::OtherAgeUntold => Self::AFTER_KEPT + 24,
            Self::OtherHalfTake => Self::AFTER_KEPT + 25,
            Self::AdmittingOwnNoIdLine => Self::AFTER_KEPT + 26,
            Self::OtherPastLimitBesideWaiting => Self::AFTER_KEPT + 27,
            Self::FreeLockCutOff => Self::AFTER_KEPT + 28,
            Self::OwnIdFarAbove => Self::AFTER_KEPT + 29,
            Self::Job(job, form) => {
                let form = match form {
                    JobForm::Strict => 0,
                    JobForm::Beside => 1,
                };
                Self::JOBS + 2 * job.index() + form
            }
            Self::Hold(claim, hold, output) => {
                let rows = HoldRow::COUNT * OutputRow::COUNT;
                Self::HOLDS
                    + claim.index() * rows
                    + hold.index() * OutputRow::COUNT
                    + output.index()
            }
            Self::SpawningHoldNoId => Self::COUNT - 2,
            Self::ServiceIdLostHoldFile => Self::COUNT - 1,
        }
    }

    /// The state after this one in the table, or `None` after the last.
    const fn next(self) -> Option<Self> {
        Some(match self {
            Self::Queued => Self::AdmittingWithLine,
            Self::AdmittingWithLine => Self::AdmittingNoLine,
            Self::AdmittingNoLine => Self::SpawningRecorded,
            Self::SpawningRecorded => Self::SpawningUnrecorded,
            Self::SpawningUnrecorded => Self::RunningChildAlive,
            Self::RunningChildAlive => Self::RunningChildGone,
            Self::RunningChildGone => Self::RunningGroupReused,
            Self::RunningGroupReused => Self::OutputHeldOutside,
            Self::OutputHeldOutside => Self::OutputPastBound,
            Self::OutputPastBound => Self::EndedKept(KeptFor::GroupLive),
            Self::EndedKept(why) => match why.next() {
                Some(why) => Self::EndedKept(why),
                None => Self::ReleaseUnrecorded,
            },
            Self::ReleaseUnrecorded => Self::AdmissionFailedTaken,
            Self::AdmissionFailedTaken => Self::TakePanicked,
            Self::TakePanicked => Self::AllSlotsLost,
            Self::AllSlotsLost => Self::AdmittingTmpOnlyFolder,
            Self::AdmittingTmpOnlyFolder => Self::AdmissionLeftFolder,
            Self::AdmissionLeftFolder => Self::GateMarkerYoung,
            Self::GateMarkerYoung => Self::GateMarkerPastLimit,
            Self::GateMarkerPastLimit => Self::GateMarkerUnreadable,
            Self::GateMarkerUnreadable => Self::GateMarkerInFuture,
            Self::GateMarkerInFuture => Self::EndedKeptGroupReused,
            Self::EndedKeptGroupReused => Self::SchedulerStoppedAdmitting,
            Self::SchedulerStoppedAdmitting => Self::ReleaseFailedNotSpawned,
            Self::ReleaseFailedNotSpawned => Self::HolderLeftConfig,
            Self::HolderLeftConfig => Self::HolderLeftConfigSlotless,
            Self::HolderLeftConfigSlotless => Self::SetAsideKept,
            Self::SetAsideKept => Self::SetAsideReleased,
            Self::SetAsideReleased => Self::RecordGone,
            Self::RecordGone => Self::ServiceIdTemp,
            Self::ServiceIdTemp => Self::ServiceIdNoTake,
            Self::ServiceIdNoTake => Self::ServiceIdLost,
            Self::ServiceIdLost => Self::ServiceIdUnreadable,
            Self::ServiceIdUnreadable => Self::OtherWithinLimit,
            Self::OtherWithinLimit => Self::OtherPastLimit,
            Self::OtherPastLimit => Self::OtherAgeUntold,
            Self::OtherAgeUntold => Self::OtherHalfTake,
            Self::OtherHalfTake => Self::AdmittingOwnNoIdLine,
            Self::AdmittingOwnNoIdLine => Self::OtherPastLimitBesideWaiting,
            Self::OtherPastLimitBesideWaiting => Self::FreeLockCutOff,
            Self::FreeLockCutOff => Self::OwnIdFarAbove,
            Self::OwnIdFarAbove => Self::Job(Job::Pending, JobForm::Strict),
            Self::Job(job, JobForm::Strict) => Self::Job(job, JobForm::Beside),
            Self::Job(job, JobForm::Beside) => match job.next() {
                Some(job) => Self::Job(job, JobForm::Strict),
                None => Self::Hold(HoldClaim::NoEof, HoldRow::Free, OutputRow::Free),
            },
            Self::Hold(claim, hold, OutputRow::Free) => Self::Hold(claim, hold, OutputRow::Held),
            Self::Hold(claim, hold, OutputRow::Held) => match (hold.next(), claim.next()) {
                (Some(hold), _) => Self::Hold(claim, hold, OutputRow::Free),
                (None, Some(claim)) => Self::Hold(claim, HoldRow::Free, OutputRow::Free),
                (None, None) => Self::SpawningHoldNoId,
            },
            Self::SpawningHoldNoId => Self::ServiceIdLostHoldFile,
            Self::ServiceIdLostHoldFile => return None,
        })
    }
}

impl HoldClaim {
    const COUNT: usize = 4;

    const fn index(self) -> usize {
        match self {
            Self::NoEof => 0,
            Self::CancelledNoEof => 1,
            Self::GroupLive => 2,
            Self::Running => 3,
        }
    }

    const fn next(self) -> Option<Self> {
        match self {
            Self::NoEof => Some(Self::CancelledNoEof),
            Self::CancelledNoEof => Some(Self::GroupLive),
            Self::GroupLive => Some(Self::Running),
            Self::Running => None,
        }
    }

    /// The kept reason of an ended claim, or `None` for a run the restart found running.
    const fn kept_for(self) -> Option<KeptFor> {
        match self {
            Self::NoEof => Some(KeptFor::NoEof),
            Self::CancelledNoEof => Some(KeptFor::CancelledNoEof),
            Self::GroupLive => Some(KeptFor::GroupLive),
            Self::Running => None,
        }
    }

    /// Whether the tick frees the claim once its group empties and whatever keeps its files
    /// locked ends, with its hold file reading `hold`. A run found running and started with no
    /// hold file keeps the output's proof alone.
    const fn tick_frees(self, hold: HoldRow) -> bool {
        match self.kept_for() {
            Some(why) => why.tick_frees(hold),
            None => match hold {
                HoldRow::Free | HoldRow::Held | HoldRow::OldId => true,
                HoldRow::Unproven => false,
            },
        }
    }

    /// The evidence kind of the tick's free.
    const fn freed_as(self) -> &'static str {
        match self {
            Self::NoEof | Self::CancelledNoEof => "held-file-free",
            Self::GroupLive => "held-group-ended",
            Self::Running => "restart-group-ended",
        }
    }
}

impl HoldRow {
    const COUNT: usize = 4;

    const fn index(self) -> usize {
        match self {
            Self::Free => 0,
            Self::Held => 1,
            Self::Unproven => 2,
            Self::OldId => 3,
        }
    }

    const fn next(self) -> Option<Self> {
        match self {
            Self::Free => Some(Self::Held),
            Self::Held => Some(Self::Unproven),
            Self::Unproven => Some(Self::OldId),
            Self::OldId => None,
        }
    }

    /// Whether a later reading can show the hold file free: it can be read, held or not.
    const fn read(self) -> bool {
        match self {
            Self::Free | Self::Held => true,
            Self::Unproven | Self::OldId => false,
        }
    }

    /// The stand-in table's answer for this row.
    fn probe(self) -> HoldProbe {
        match self {
            Self::Free => HoldProbe::Free,
            Self::Held => HoldProbe::Held,
            Self::Unproven => HoldProbe::Fails(HOLD_REPLACED.to_string()),
            Self::OldId => HoldProbe::Fails(HOLD_ID_ABSENT.to_string()),
        }
    }
}

impl OutputRow {
    const COUNT: usize = 2;

    const fn index(self) -> usize {
        match self {
            Self::Free => 0,
            Self::Held => 1,
        }
    }

    /// The stand-in table's answer for this row.
    const fn probe(self) -> OutputProbe {
        match self {
            Self::Free => OutputProbe::Free,
            Self::Held => OutputProbe::Held,
        }
    }
}

impl KeptFor {
    const COUNT: usize = 23;

    const fn index(self) -> usize {
        match self {
            Self::GroupLive => 0,
            Self::Cancelled => 1,
            Self::CancelledGroupLive => 2,
            Self::OutputStopped => 3,
            Self::RunLimited => 4,
            Self::NoEof => 5,
            Self::NotExited => 6,
            Self::NotOurChild => 7,
            Self::ChildUnlogged => 8,
            Self::WatchUncertain => 9,
            Self::SpawnUnrecorded => 10,
            Self::OwnerFailed => 11,
            Self::StartFailed => 12,
            Self::Dropped => 13,
            Self::ReleaseFailed => 14,
            Self::CancelledNoEof => 15,
            Self::CancelledNotExited => 16,
            Self::CancelledNotOurChild => 17,
            Self::CancelledWatchUncertain => 18,
            Self::CancelledSpawnUnrecorded => 19,
            Self::CancelledOwnerFailed => 20,
            Self::CancelledChildUnlogged => 21,
            Self::StartFailedDoubt => 22,
        }
    }

    const fn next(self) -> Option<Self> {
        match self {
            Self::GroupLive => Some(Self::Cancelled),
            Self::Cancelled => Some(Self::CancelledGroupLive),
            Self::CancelledGroupLive => Some(Self::OutputStopped),
            Self::OutputStopped => Some(Self::RunLimited),
            Self::RunLimited => Some(Self::NoEof),
            Self::NoEof => Some(Self::NotExited),
            Self::NotExited => Some(Self::NotOurChild),
            Self::NotOurChild => Some(Self::ChildUnlogged),
            Self::ChildUnlogged => Some(Self::WatchUncertain),
            Self::WatchUncertain => Some(Self::SpawnUnrecorded),
            Self::SpawnUnrecorded => Some(Self::OwnerFailed),
            Self::OwnerFailed => Some(Self::StartFailed),
            Self::StartFailed => Some(Self::Dropped),
            Self::Dropped => Some(Self::ReleaseFailed),
            Self::ReleaseFailed => Some(Self::CancelledNoEof),
            Self::CancelledNoEof => Some(Self::CancelledNotExited),
            Self::CancelledNotExited => Some(Self::CancelledNotOurChild),
            Self::CancelledNotOurChild => Some(Self::CancelledWatchUncertain),
            Self::CancelledWatchUncertain => Some(Self::CancelledSpawnUnrecorded),
            Self::CancelledSpawnUnrecorded => Some(Self::CancelledOwnerFailed),
            Self::CancelledOwnerFailed => Some(Self::CancelledChildUnlogged),
            Self::CancelledChildUnlogged => Some(Self::StartFailedDoubt),
            Self::StartFailedDoubt => None,
        }
    }

    /// Every kept reason, in the table's order.
    fn all() -> impl Iterator<Item = Self> {
        std::iter::successors(Some(Self::GroupLive), |why| why.next())
    }

    /// The held text the runner or the service records for this reason, as production writes it.
    fn held(self) -> String {
        let after_cancel = |reason: &str| fixture::cancelled_reason(Some(reason));
        match self {
            Self::GroupLive => fixture::GROUP_LIVE.to_string(),
            // The bound's stop and the run limit's stop record a cancel's held text.
            Self::Cancelled | Self::OutputStopped | Self::RunLimited => {
                fixture::cancelled_reason(None)
            }
            Self::CancelledGroupLive => after_cancel(fixture::GROUP_LIVE),
            Self::NoEof => fixture::NO_EOF.to_string(),
            Self::NotExited => fixture::NOT_EXITED.to_string(),
            Self::NotOurChild => fixture::NOT_OUR_CHILD.to_string(),
            Self::ChildUnlogged => fixture::CHILD_UNLOGGED.to_string(),
            Self::WatchUncertain => fixture::WATCH_UNCERTAIN.to_string(),
            Self::SpawnUnrecorded => fixture::SPAWN_UNRECORDED.to_string(),
            Self::OwnerFailed => fixture::OWNER_FAILED.to_string(),
            Self::StartFailed => START_FAILED.to_string(),
            Self::Dropped => DROPPED.to_string(),
            Self::ReleaseFailed => RELEASE_FAILED.to_string(),
            Self::CancelledNoEof => after_cancel(fixture::NO_EOF),
            Self::CancelledNotExited => after_cancel(fixture::NOT_EXITED),
            Self::CancelledNotOurChild => after_cancel(fixture::NOT_OUR_CHILD),
            Self::CancelledWatchUncertain => after_cancel(fixture::WATCH_UNCERTAIN),
            Self::CancelledSpawnUnrecorded => after_cancel(fixture::SPAWN_UNRECORDED),
            Self::CancelledOwnerFailed => after_cancel(fixture::OWNER_FAILED),
            Self::CancelledChildUnlogged => after_cancel(fixture::CHILD_UNLOGGED),
            Self::StartFailedDoubt => format!(
                "{START_FAILED}; the runner said spawn not attempted but kept its completion, so \
                 its start is uncertain"
            ),
        }
    }

    /// Whether the tick frees the kept slot once the run's group empties and whatever keeps its
    /// hold file locked ends, with the hold file reading `hold` after the restart. A run kept for
    /// its group or for `no-eof` is among them while its hold file can be read; a run kept for
    /// `no-eof` lost its held pipe's read end with the service that ran it, and the hold file
    /// stands in for it. One started with no hold file, or whose hold file is not shown to be its
    /// child's, is not.
    const fn tick_frees(self, hold: HoldRow) -> bool {
        match self {
            Self::GroupLive
            | Self::Cancelled
            | Self::CancelledGroupLive
            | Self::OutputStopped
            | Self::RunLimited
            | Self::NoEof
            | Self::CancelledNoEof => hold.read(),
            Self::NotExited
            | Self::NotOurChild
            | Self::ChildUnlogged
            | Self::WatchUncertain
            | Self::SpawnUnrecorded
            | Self::OwnerFailed
            | Self::StartFailed
            | Self::Dropped
            | Self::ReleaseFailed
            | Self::CancelledNotExited
            | Self::CancelledNotOurChild
            | Self::CancelledWatchUncertain
            | Self::CancelledSpawnUnrecorded
            | Self::CancelledOwnerFailed
            | Self::CancelledChildUnlogged
            | Self::StartFailedDoubt => false,
        }
    }

    /// Whether only the attested form frees the kept slot, with the hold file reading `hold` after
    /// the restart: no recorded proof covers it, or, for a run kept for its group or for `no-eof`,
    /// no reading of its hold file can complete its proof.
    const fn attest_frees(self, hold: HoldRow) -> bool {
        match self {
            Self::GroupLive
            | Self::Cancelled
            | Self::CancelledGroupLive
            | Self::OutputStopped
            | Self::RunLimited
            | Self::NoEof
            | Self::CancelledNoEof => !hold.read(),
            Self::NotExited
            | Self::NotOurChild
            | Self::ChildUnlogged
            | Self::WatchUncertain
            | Self::SpawnUnrecorded
            | Self::OwnerFailed
            | Self::StartFailed
            | Self::Dropped
            | Self::CancelledNotExited
            | Self::CancelledNotOurChild
            | Self::CancelledWatchUncertain
            | Self::CancelledSpawnUnrecorded
            | Self::CancelledOwnerFailed
            | Self::CancelledChildUnlogged
            | Self::StartFailedDoubt => true,
            Self::ReleaseFailed => false,
        }
    }

    /// Whether the runner records this reason for a run kept because its output stayed open.
    const fn kept_for_output(self) -> bool {
        matches!(self, Self::NoEof | Self::CancelledNoEof)
    }
}

impl Job {
    const COUNT: usize = 9;

    const fn index(self) -> usize {
        match self {
            Self::Pending => 0,
            Self::Admitting => 1,
            Self::AdmittingOperatorLeft => 2,
            Self::LiveGroupRecorded => 3,
            Self::LiveGroupUnrecorded => 4,
            Self::LivePastMaxSecs => 5,
            Self::HeldMarker => 6,
            Self::HeldOutputOpen => 7,
            Self::HeldJobGone => 8,
        }
    }

    const fn next(self) -> Option<Self> {
        match self {
            Self::Pending => Some(Self::Admitting),
            Self::Admitting => Some(Self::AdmittingOperatorLeft),
            Self::AdmittingOperatorLeft => Some(Self::LiveGroupRecorded),
            Self::LiveGroupRecorded => Some(Self::LiveGroupUnrecorded),
            Self::LiveGroupUnrecorded => Some(Self::LivePastMaxSecs),
            Self::LivePastMaxSecs => Some(Self::HeldMarker),
            Self::HeldMarker => Some(Self::HeldOutputOpen),
            Self::HeldOutputOpen => Some(Self::HeldJobGone),
            Self::HeldJobGone => None,
        }
    }
}

/// The families the walk is split into, one test each, so that no single test walks the whole
/// table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    /// A run a restart found before its end.
    Runs,
    /// A run that ended and kept its slot.
    Kept,
    /// A slot, a lock folder or the gate's marker that no live record explains.
    Slots,
    /// An end, a release or a holder the restart finds half recorded.
    Ends,
    /// An operator job.
    Jobs,
    /// A claim whose free reads the hold file.
    Holds,
}

impl Left {
    /// The family whose test walks this state. The match has no wildcard, so a new state does not
    /// compile until a family walks it.
    const fn family(self) -> Family {
        match self {
            Self::Queued
            | Self::AdmittingWithLine
            | Self::AdmittingNoLine
            | Self::SpawningRecorded
            | Self::SpawningUnrecorded
            | Self::RunningChildAlive
            | Self::RunningChildGone
            | Self::RunningGroupReused
            | Self::OutputHeldOutside
            | Self::OutputPastBound
            | Self::SpawningHoldNoId => Family::Runs,
            Self::EndedKept(_) => Family::Kept,
            Self::ReleaseUnrecorded
            | Self::AdmissionFailedTaken
            | Self::TakePanicked
            | Self::AllSlotsLost
            | Self::AdmittingTmpOnlyFolder
            | Self::AdmissionLeftFolder
            | Self::GateMarkerYoung
            | Self::GateMarkerPastLimit
            | Self::GateMarkerUnreadable
            | Self::GateMarkerInFuture
            | Self::RecordGone
            | Self::ServiceIdTemp
            | Self::ServiceIdNoTake
            | Self::ServiceIdLost
            | Self::ServiceIdUnreadable
            | Self::OtherWithinLimit
            | Self::OtherPastLimit
            | Self::OtherAgeUntold
            | Self::OtherHalfTake
            | Self::AdmittingOwnNoIdLine
            | Self::OtherPastLimitBesideWaiting
            | Self::FreeLockCutOff
            | Self::OwnIdFarAbove
            | Self::ServiceIdLostHoldFile => Family::Slots,
            Self::EndedKeptGroupReused
            | Self::SchedulerStoppedAdmitting
            | Self::ReleaseFailedNotSpawned
            | Self::HolderLeftConfig
            | Self::HolderLeftConfigSlotless
            | Self::SetAsideKept
            | Self::SetAsideReleased => Family::Ends,
            Self::Job(..) => Family::Jobs,
            Self::Hold(..) => Family::Holds,
        }
    }
}

/// Walks every state of one family, in the table's order, and names the state that fails.
fn walk_family(family: Family) {
    let mut walked = 0;
    let mut next = Some(Left::FIRST);
    while let Some(state) = next {
        if state.family() == family {
            if let Err(cause) = panic::catch_unwind(AssertUnwindSafe(|| walk(state))) {
                panic!("state {state:?}: {}", said(&*cause));
            }
            walked += 1;
        }
        next = state.next();
    }
    assert!(walked > 0, "{family:?} walks no state");
}

/// The table itself: every state once, each in its place. The family tests walk them, and
/// [`Left::family`] gives every state a family.
#[test]
fn the_table_lists_every_state_a_restart_can_leave_once_and_in_its_place() {
    let mut listed = 0;
    let mut next = Some(Left::FIRST);
    while let Some(state) = next {
        assert_eq!(state.index(), listed, "{state:?} is out of its place");
        listed += 1;
        next = state.next();
    }
    assert_eq!(listed, Left::COUNT, "the table missed a state");
}

#[test]
fn every_state_of_a_run_a_restart_found_before_its_end_is_walked_and_bounded_or_named() {
    walk_family(Family::Runs);
}

#[test]
fn every_state_of_a_run_that_ended_and_kept_its_slot_is_walked_and_bounded_or_named() {
    walk_family(Family::Kept);
}

#[test]
fn every_state_of_a_slot_no_live_record_explains_is_walked_and_bounded_or_named() {
    walk_family(Family::Slots);
}

#[test]
fn every_state_of_a_half_recorded_end_or_holder_is_walked_and_bounded_or_named() {
    walk_family(Family::Ends);
}

#[test]
fn every_state_of_an_operator_job_a_restart_can_leave_is_walked_and_bounded_or_named() {
    walk_family(Family::Jobs);
}

#[test]
fn every_state_the_hold_probe_reads_after_a_restart_is_walked_and_bounded_or_named() {
    walk_family(Family::Holds);
}

/// The rows of each held reason the runners write: the reason alone, and `cancelled; <reason>`
/// where a winning cancel keeps the run's own reason. The match has no wildcard, so a new
/// [`HeldReason`] does not compile until its rows are named. A cancel's own reason never follows
/// `cancelled; `, so it has no compound row.
const fn kept_rows(reason: HeldReason) -> (KeptFor, Option<KeptFor>) {
    match reason {
        HeldReason::NotExited => (KeptFor::NotExited, Some(KeptFor::CancelledNotExited)),
        HeldReason::NotOurChild => (KeptFor::NotOurChild, Some(KeptFor::CancelledNotOurChild)),
        HeldReason::NoEof => (KeptFor::NoEof, Some(KeptFor::CancelledNoEof)),
        HeldReason::GroupLive => (KeptFor::GroupLive, Some(KeptFor::CancelledGroupLive)),
        HeldReason::ChildUnlogged => (
            KeptFor::ChildUnlogged,
            Some(KeptFor::CancelledChildUnlogged),
        ),
        HeldReason::WatchUncertain => (
            KeptFor::WatchUncertain,
            Some(KeptFor::CancelledWatchUncertain),
        ),
        HeldReason::SpawnUnrecorded => (
            KeptFor::SpawnUnrecorded,
            Some(KeptFor::CancelledSpawnUnrecorded),
        ),
        HeldReason::Cancelled => (KeptFor::Cancelled, None),
        HeldReason::OwnerFailed => (KeptFor::OwnerFailed, Some(KeptFor::CancelledOwnerFailed)),
    }
}

/// The held texts the service itself records as a fixed reason: `START_FAILED`, `DROPPED` and
/// `RELEASE_FAILED` in `service.rs`, listed here by hand.
const SERVICE_HELD: [&str; 3] = [START_FAILED, DROPPED, RELEASE_FAILED];
/// The service's fixed held texts it also writes followed by `; <doubt>`: one row walks one of its
/// doubts, the others are tied by hand.
const SERVICE_DOUBTED: [&str; 1] = [START_FAILED];

#[test]
fn every_held_reason_the_runners_and_the_service_record_has_a_kept_row() {
    for reason in HeldReason::ALL {
        let (alone, after_cancel) = kept_rows(reason);
        assert_eq!(alone.held(), reason.text(), "{reason:?}");
        if let Some(row) = after_cancel {
            assert_eq!(
                row.held(),
                fixture::cancelled_reason(Some(reason.text())),
                "{reason:?}"
            );
        }
    }
    let rows: Vec<String> = KeptFor::all().map(KeptFor::held).collect();
    for reason in SERVICE_HELD {
        assert!(rows.iter().any(|row| row == reason), "{reason} has no row");
    }
    for reason in SERVICE_DOUBTED {
        let doubted = format!("{reason}; ");
        assert!(
            rows.iter().any(|row| row.starts_with(&doubted)),
            "{reason} with a doubt has no row"
        );
    }
}

#[test]
fn the_kept_rows_map_each_held_reason_once_and_name_no_other() {
    let rows: BTreeSet<String> = KeptFor::all().map(KeptFor::held).collect();
    let mut named: BTreeSet<String> = SERVICE_HELD.iter().map(ToString::to_string).collect();
    for reason in HeldReason::ALL {
        let (alone, after_cancel) = kept_rows(reason);
        assert!(named.insert(alone.held()), "{reason:?} shares its row");
        if let Some(row) = after_cancel {
            assert!(
                named.insert(row.held()),
                "{reason:?} shares its compound row"
            );
        }
    }
    let doubted = |row: &str| {
        SERVICE_DOUBTED
            .iter()
            .any(|reason| row.starts_with(&format!("{reason}; ")))
    };
    let unnamed: Vec<&String> = rows
        .iter()
        .filter(|row| !named.contains(*row) && !doubted(row.as_str()))
        .collect();
    assert!(unnamed.is_empty(), "rows no held reason names: {unnamed:?}");
    let missing: Vec<&String> = named.difference(&rows).collect();
    assert!(missing.is_empty(), "held reasons with no row: {missing:?}");
    assert_eq!(rows.len() - named.len(), SERVICE_DOUBTED.len(), "{rows:?}");
}

/// The rows that build a run whose record a restart finds in `state`. The match has no wildcard,
/// so a new store state does not compile until it names rows, but which rows is a list kept by
/// hand: the test checks only that each named row is walked, not that its walk leaves `state`.
fn rows_of(state: State) -> &'static [Left] {
    match state {
        State::Queued => &[Left::Queued],
        State::Admitting => &[
            Left::AdmittingWithLine,
            Left::AdmittingNoLine,
            Left::AdmittingTmpOnlyFolder,
            Left::AdmittingOwnNoIdLine,
        ],
        State::Spawning => &[
            Left::SpawningRecorded,
            Left::SpawningUnrecorded,
            Left::SpawningHoldNoId,
        ],
        State::Running => &[
            Left::RunningChildAlive,
            Left::RunningChildGone,
            Left::RunningGroupReused,
            Left::OutputHeldOutside,
            Left::OutputPastBound,
            Left::ServiceIdLostHoldFile,
        ],
        State::Ok => &[
            Left::EndedKept(KeptFor::GroupLive),
            Left::Hold(HoldClaim::NoEof, HoldRow::Free, OutputRow::Free),
            Left::Hold(HoldClaim::GroupLive, HoldRow::Held, OutputRow::Free),
            Left::ReleaseUnrecorded,
            Left::EndedKeptGroupReused,
            Left::HolderLeftConfig,
        ],
        State::Failed => &[
            Left::EndedKept(KeptFor::StartFailed),
            Left::EndedKept(KeptFor::StartFailedDoubt),
            Left::EndedKept(KeptFor::Dropped),
            Left::ReleaseFailedNotSpawned,
        ],
        State::Cancelled => &[
            Left::EndedKept(KeptFor::Cancelled),
            Left::Hold(HoldClaim::CancelledNoEof, HoldRow::OldId, OutputRow::Free),
            Left::AdmissionFailedTaken,
            Left::TakePanicked,
            Left::SchedulerStoppedAdmitting,
            Left::HolderLeftConfigSlotless,
        ],
        // The second restart of a walk that crashed first finds the run lost.
        State::Lost => &[
            Left::Hold(HoldClaim::Running, HoldRow::Held, OutputRow::Held),
            Left::SpawningRecorded,
            Left::SpawningUnrecorded,
            Left::RunningChildAlive,
            Left::AllSlotsLost,
            Left::OtherPastLimitBesideWaiting,
        ],
    }
}

/// Every state a record that parses can hold. A record that does not parse is set aside and has
/// no state: the rows of a live run's end that found it so are walked here
/// ([`Left::SetAsideKept`], [`Left::SetAsideReleased`]), and `lost_slots_tests` walks the rest.
/// A record removed by hand has no state either: [`Left::RecordGone`] walks the lock it leaves.
#[test]
fn every_store_state_a_restart_can_find_has_walked_rows() {
    let walked: Vec<Left> =
        std::iter::successors(Some(Left::FIRST), |state| state.next()).collect();
    for state in State::ALL {
        let rows = rows_of(state);
        assert!(!rows.is_empty(), "{state:?}: {rows:?}");
        for row in rows {
            assert!(walked.contains(row), "{state:?}: {row:?} is not walked");
        }
    }
}

/// What a caught panic said.
fn said(cause: &(dyn Any + Send)) -> String {
    match cause.downcast_ref::<String>() {
        Some(text) => text.clone(),
        None => cause
            .downcast_ref::<&str>()
            .map_or_else(String::new, |text| (*text).to_string()),
    }
}

/// Builds `state`, restarts the service, and asserts its bound, its free and its name.
fn walk(state: Left) {
    match state {
        Left::Queued => queued(),
        Left::AdmittingWithLine => admitting(true),
        Left::AdmittingNoLine => admitting(false),
        Left::SpawningRecorded => spawning(true),
        Left::SpawningUnrecorded => spawning(false),
        Left::RunningChildAlive => running_child_alive(),
        Left::RunningChildGone => running_child_gone(),
        Left::RunningGroupReused => running_group_reused(),
        Left::OutputHeldOutside => output_held_outside(),
        Left::OutputPastBound => output_past_bound(),
        Left::EndedKept(why) => ended_kept(why),
        Left::ReleaseUnrecorded => release_unrecorded(),
        Left::AdmissionFailedTaken => admission_failed_taken(),
        Left::TakePanicked => take_panicked(),
        Left::AllSlotsLost => all_slots_lost(),
        Left::AdmittingTmpOnlyFolder => admitting_tmp_only_folder(),
        Left::AdmissionLeftFolder => admission_left_folder(),
        Left::GateMarkerYoung => gate_marker(false),
        Left::GateMarkerPastLimit => gate_marker(true),
        Left::GateMarkerUnreadable => gate_marker_untold(false),
        Left::GateMarkerInFuture => gate_marker_untold(true),
        Left::EndedKeptGroupReused => ended_kept_group_reused(),
        Left::SchedulerStoppedAdmitting => scheduler_stopped_admitting(),
        Left::ReleaseFailedNotSpawned => release_failed_not_spawned(),
        Left::HolderLeftConfig => holder_left_the_config(),
        Left::HolderLeftConfigSlotless => holder_left_the_config_slotless(),
        Left::SetAsideKept => set_aside(false),
        Left::SetAsideReleased => set_aside(true),
        Left::RecordGone => record_gone(),
        Left::ServiceIdTemp => service_id_temp_left(),
        Left::ServiceIdNoTake => service_id_no_take(),
        Left::ServiceIdLost => service_id_gone(false),
        Left::ServiceIdUnreadable => service_id_gone(true),
        Left::OtherWithinLimit => other_lock_within_limit(),
        Left::OtherPastLimit => other_lock_past_limit(),
        Left::OtherAgeUntold => other_lock_age_untold(),
        Left::OtherHalfTake => other_half_take(),
        Left::AdmittingOwnNoIdLine => admitting_own_no_id_line(),
        Left::OtherPastLimitBesideWaiting => other_past_limit_beside_waiting(),
        Left::FreeLockCutOff => free_lock_cut_off(),
        Left::OwnIdFarAbove => own_id_far_above(),
        Left::Job(job, form) => job_walk(job, form),
        Left::Hold(claim, hold, output) => hold_walk(claim, hold, output),
        Left::SpawningHoldNoId => spawning_hold_no_id(),
        Left::ServiceIdLostHoldFile => service_id_lost_hold_file(),
    }
}

/// What a start line adds when the scheduler frees the run on its own.
const BY_ITSELF: &str = "the scheduler also frees it on its own on that proof";
/// The bound of an output no owner reads in the walk past it.
const BOUND: u64 = 1024;

/// The admission tests' harness with its two slots counted, so lost claims in every slot refuse.
fn ordinary() -> Harness {
    let mut h = Harness::unstarted(&["ada", "bo", "cy"]);
    h.slots.state.lock().unwrap().counted = true;
    h.serve();
    h
}

/// The restart each walk asserts after: a plain one, with the scheduler's own free on from it.
fn restart_ticking(h: &mut Harness) {
    h.leftover_tick = true;
    h.restart();
}

/// The start line that names ordinary run `id`.
fn start_line(h: &Harness, id: RunId) -> String {
    let lines = h.service.as_ref().unwrap().leftover_lines();
    let named = format!("{id} (");
    lines
        .iter()
        .find(|line| line.contains(&named))
        .cloned()
        .unwrap_or_else(|| panic!("no start line names {id}: {lines:?}"))
}

/// No start line names run `id`.
fn no_start_line(h: &Harness, id: RunId) {
    let lines = h.service.as_ref().unwrap().leftover_lines();
    let named = format!("{id} ");
    assert!(lines.iter().all(|line| !line.contains(&named)), "{lines:?}");
}

/// `held` at the console names run `id`.
fn named_in_held(h: &Harness, id: RunId) {
    let shown = console(h, "held\n");
    assert!(shown.contains(&id.to_string()), "{shown}");
}

/// `holder`'s run under `key` starts with no wait on any limit; returns it.
fn admitted_at_once(h: &Harness, holder: &str, key: &str) -> RunId {
    let before = h.runner.starts().len();
    let id = h.submit(holder, key);
    let starts = h.wait_starts(before + 1);
    assert_eq!(starts.last(), Some(&id), "{holder} {key}: {starts:?}");
    id
}

/// The scheduler's tick frees run `id`'s claim, audited as its own act.
fn freed_by_the_tick(h: &Harness, id: RunId) {
    until("the tick's free", || meta(h, id).lock_released_at.is_some());
    let freed = events(h, "leftover-freed");
    assert!(
        freed
            .iter()
            .any(|line| line["id"] == id.to_string() && line["by"] == "scheduler"),
        "{freed:?}"
    );
}

/// Ticks free nothing of run `id`.
fn never_by_the_tick(h: &Harness, id: RunId) {
    for _ in 0..3 {
        tick(h);
    }
    assert!(meta(h, id).lock_released_at.is_none());
    let freed = events(h, "leftover-freed");
    assert!(
        freed.iter().all(|line| line["id"] != id.to_string()),
        "{freed:?}"
    );
}

/// The `leftover-check-failed` lines of run `id`.
fn check_failures(h: &Harness, id: RunId) -> Vec<Value> {
    events(h, "leftover-check-failed")
        .into_iter()
        .filter(|line| line["id"] == id.to_string())
        .collect()
}

/// `reconcile <id> attest` at the console, confirmed.
fn attest(h: &Harness, id: RunId) -> String {
    console(h, &format!("reconcile {id} attest\n{id}\n"))
}

/// The process table shows ada's child and its group gone.
fn child_gone(h: &Harness) {
    let mut procs = h.processes.state.lock().unwrap();
    procs.groups.clear();
    procs.starts.clear();
}

fn free_second_slot(h: &Harness) {
    h.slots.state.lock().unwrap().held[1] = None;
}

fn queued() {
    let mut h = ordinary();
    h.slots.state.lock().unwrap().held = [Some(OTHER.into()), Some(OTHER.into())];
    let a = h.submit("ada", "k1");
    assert_eq!(meta(&h, a).state, State::Queued);
    h.restart_after_crash();
    restart_ticking(&mut h);
    let recorded = meta(&h, a);
    assert_eq!(recorded.state, State::Cancelled);
    assert_eq!(recorded.reason.as_deref(), Some(RESTARTED));
    assert!(!recorded.lock_open(), "{recorded:?}");
    no_start_line(&h, a);
    free_second_slot(&h);
    let b = admitted_at_once(&h, "bo", "k1");
    h.runner.finish(b);
}

fn admitting(with_line: bool) {
    let mut h = ordinary();
    let at = if with_line {
        FailWrite {
            into: State::Spawning,
            lock_line: false,
            step: WriteStep::Meta,
        }
    } else {
        AT_LOCK_LINE
    };
    let (a, line) = cut_off_admitting(&mut h, at);
    assert_eq!(meta(&h, a).lock_line.is_some(), with_line);
    restart_ticking(&mut h);
    let started = start_line(&h, a);
    let named = if with_line {
        "so it started nothing, and keeps slot /fake-slot-0"
    } else {
        "may keep a slot its record does not name"
    };
    assert!(
        started.contains(named) && started.contains(BY_ITSELF),
        "{started}"
    );
    free_second_slot(&h);
    let b = admitted_at_once(&h, "bo", "k1");
    freed_by_the_tick(&h, a);
    assert!(
        h.slots.state.lock().unwrap().releases.contains(&line),
        "the tick released the run's own line"
    );
    h.runner.finish(b);
}

fn spawning(recorded: bool) {
    let mut h = ordinary();
    h.slots.state.lock().unwrap().whole_lines = true;
    if recorded {
        child_lives(&h);
        *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    }
    // The start's running write fails, so the record stays spawning.
    h.fail_next_write(FailWrite {
        into: State::Running,
        lock_line: false,
        step: WriteStep::Meta,
    });
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    h.restart_after_crash();
    restart_ticking(&mut h);
    let left = meta(&h, a);
    assert_eq!(left.state, State::Lost);
    assert_eq!(left.interrupted, Some(State::Spawning), "{left:?}");
    assert_eq!(left.child_pid.is_some(), recorded, "{left:?}");
    let started = start_line(&h, a);
    free_second_slot(&h);
    let b = admitted_at_once(&h, "bo", "k1");
    never_by_the_tick(&h, a);
    if recorded {
        assert!(
            started.contains("keeps slot /fake-slot-0")
                && started.contains("once its group has ended")
                && started.contains(BY_ITSELF),
            "{started}"
        );
        child_gone(&h);
        freed_by_the_tick(&h, a);
    } else {
        assert!(
            started.contains(&format!(
                "no spawn was recorded, so only reconcile {a} attest at the console frees it"
            )),
            "{started}"
        );
        let out = attest(&h, a);
        assert!(out.contains("recorded it free on your word"), "{out}");
    }
    h.runner.finish(b);
}

fn running_child_alive() {
    let mut h = ordinary();
    child_lives(&h);
    let (a, line) = lost_run(&mut h, |_| {});
    restart_ticking(&mut h);
    let started = start_line(&h, a);
    assert!(
        started.contains("keeps slot /fake-slot-0") && started.contains(BY_ITSELF),
        "{started}"
    );
    named_in_held(&h, a);
    free_second_slot(&h);
    let b = admitted_at_once(&h, "bo", "k1");
    never_by_the_tick(&h, a);
    child_gone(&h);
    freed_by_the_tick(&h, a);
    assert!(h.slots.state.lock().unwrap().releases.contains(&line));
    h.runner.finish(b);
}

fn running_child_gone() {
    let mut h = ordinary();
    let (a, _) = lost_run(&mut h, |_| {});
    restart_ticking(&mut h);
    let started = start_line(&h, a);
    assert!(started.contains(BY_ITSELF), "{started}");
    free_second_slot(&h);
    let b = admitted_at_once(&h, "bo", "k1");
    freed_by_the_tick(&h, a);
    h.runner.finish(b);
}

fn running_group_reused() {
    let mut h = ordinary();
    child_lives(&h);
    let (a, _) = lost_run(&mut h, |_| {});
    restart_ticking(&mut h);
    // The pid and the group number now name other processes.
    h.processes
        .state
        .lock()
        .unwrap()
        .starts
        .insert(PID, START + 1);
    start_line(&h, a);
    named_in_held(&h, a);
    free_second_slot(&h);
    let b = admitted_at_once(&h, "bo", "k1");
    never_by_the_tick(&h, a);
    let out = reconcile(&h, a);
    assert!(
        out.contains("refused, nothing changed")
            && out.contains("the kernel gave the group's number to a new process"),
        "{out}"
    );
    // The members are the new process's, so the attested form passes the group's reading.
    let out = attest(&h, a);
    assert!(out.contains("recorded it free on your word"), "{out}");
    assert!(meta(&h, a).lock_released_at.is_some());
    h.runner.finish(b);
}

fn output_held_outside() {
    let mut h = ordinary();
    child_lives(&h);
    let (a, _) = lost_run(&mut h, |_| {});
    restart_ticking(&mut h);
    h.processes.state.lock().unwrap().outputs = OutputProbe::Real;
    let output = h
        .service
        .as_ref()
        .unwrap()
        .shared
        .lock()
        .store
        .output_path(a);
    let holder = OutputHolder::start(&output);
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.groups.clear();
        procs.starts.insert(PID, START + 1);
    }
    start_line(&h, a);
    free_second_slot(&h);
    let b = admitted_at_once(&h, "bo", "k1");
    never_by_the_tick(&h, a);
    let failed = check_failures(&h, a);
    assert_eq!(failed.len(), 1, "audited once: {failed:?}");
    let error = failed[0]["error"].as_str().unwrap_or_default();
    assert!(error.contains(OUTPUT_HELD), "{error}");
    // A held output keeps the claim waiting, not lost: the tick frees it once its holder ends.
    let shown = console(&h, "held\n");
    assert!(
        shown.contains("  output: a process holds the file now")
            && shown.contains("  waits: a process keeps the run's hold file or output locked"),
        "{shown}"
    );
    drop(holder);
    freed_by_the_tick(&h, a);
    h.runner.finish(b);
}

fn output_past_bound() {
    let mut h = ordinary();
    h.output_max = BOUND;
    child_lives(&h);
    let (a, _) = lost_run(&mut h, |h| {
        grow_output(h, h.runner.starts()[0], 2 * BOUND as usize);
    });
    restart_ticking(&mut h);
    let started = start_line(&h, a);
    assert!(
        started.contains("its output is past the bound"),
        "{started}"
    );
    // Its holder is refused at once, never kept waiting.
    assert_eq!(denied(&h, "ada", "k2"), OVER_BOUND);
    free_second_slot(&h);
    let b = admitted_at_once(&h, "bo", "k1");
    never_by_the_tick(&h, a);
    child_gone(&h);
    freed_by_the_tick(&h, a);
    h.runner.finish(b);
    let next = admitted_at_once(&h, "ada", "k3");
    h.runner.finish(next);
}

/// Ada's run, with its child recorded unless its start fails, ends under a live service with its
/// slot kept for `why`. Returns the run.
fn end_kept(h: &Harness, why: KeptFor) -> RunId {
    if why == KeptFor::StartFailed {
        h.runner
            .fail_next_start(StartError::Uncertain("the spawn may have run".into()));
    } else if why == KeptFor::StartFailedDoubt {
        h.runner
            .fail_next_start_keeping(StartError::SpawnNotAttempted("made-up refusal".into()));
    } else {
        *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    }
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let held = |reason: &str| h.runner.finish_held(a, reason);
    match why {
        KeptFor::GroupLive => held(fixture::GROUP_LIVE),
        KeptFor::Cancelled => h.runner.finish_cancelled(a, Some(0)),
        KeptFor::CancelledGroupLive => h
            .runner
            .finish_cancelled_held(a, &fixture::cancelled_reason(Some(fixture::GROUP_LIVE))),
        KeptFor::OutputStopped => h.runner.finish_output_stopped(a),
        KeptFor::RunLimited => h.runner.finish_run_limited(a, true),
        KeptFor::NoEof => held(fixture::NO_EOF),
        KeptFor::NotExited => held(fixture::NOT_EXITED),
        KeptFor::NotOurChild => held(fixture::NOT_OUR_CHILD),
        KeptFor::ChildUnlogged => held(fixture::CHILD_UNLOGGED),
        KeptFor::WatchUncertain => held(fixture::WATCH_UNCERTAIN),
        KeptFor::SpawnUnrecorded => held(fixture::SPAWN_UNRECORDED),
        KeptFor::OwnerFailed => held(fixture::OWNER_FAILED),
        KeptFor::StartFailed | KeptFor::StartFailedDoubt => {}
        KeptFor::Dropped => h.runner.drop_live(a),
        KeptFor::ReleaseFailed => {
            h.slots.state.lock().unwrap().fail_release_once = true;
            h.runner.finish(a);
        }
        KeptFor::CancelledNoEof
        | KeptFor::CancelledNotExited
        | KeptFor::CancelledNotOurChild
        | KeptFor::CancelledWatchUncertain
        | KeptFor::CancelledSpawnUnrecorded
        | KeptFor::CancelledOwnerFailed
        | KeptFor::CancelledChildUnlogged => h.runner.finish_cancelled_held(a, &why.held()),
    }
    let end = h.wait("ada", a);
    assert!(matches!(end, Reply::End { .. }), "{end:?}");
    if why == KeptFor::StartFailedDoubt {
        // The kept completion's late end finds the run ended and frees nothing.
        h.runner.finish(a);
    }
    a
}

fn ended_kept(why: KeptFor) {
    let mut h = ordinary();
    // The stand-in table reads every hold file free unless a row says otherwise.
    let hold = HoldRow::Free;
    if why.attest_frees(hold) {
        // The attested form frees only a lock line in the run's holder form, as a take writes it.
        h.slots.state.lock().unwrap().whole_lines = true;
    }
    // A process is left in the run's group; the child itself is gone.
    h.processes
        .state
        .lock()
        .unwrap()
        .groups
        .insert(PGID, vec![PID + 1]);
    let a = end_kept(&h, why);
    let recorded = meta(&h, a);
    assert_eq!(recorded.held, Some(why.held()), "{recorded:?}");
    let held = recorded.held.as_deref();
    assert_eq!(group_kept(held) || output_kept(held), why.tick_frees(hold));
    assert_eq!(output_kept(held), why.kept_for_output());
    restart_ticking(&mut h);
    let started = start_line(&h, a);
    assert!(
        started.contains("and keeps slot /fake-slot-0; held at the console says why"),
        "{started}"
    );
    named_in_held(&h, a);
    let b = admitted_at_once(&h, "bo", "k1");
    never_by_the_tick(&h, a);
    if why.tick_frees(hold) {
        h.processes.state.lock().unwrap().groups.clear();
        freed_by_the_tick(&h, a);
    } else if why == KeptFor::ReleaseFailed {
        let out = reconcile(&h, a);
        assert!(
            out.contains(&format!("{a}: released its lock and recorded it free")),
            "{out}"
        );
    } else if why.attest_frees(hold) {
        attested_once_the_run_is_gone(&h, a, why);
    } else {
        panic!("{why:?}: no free is walked");
    }
    h.runner.finish(b);
}

/// Ended run `id`, kept for `why`, which only the attested form frees (no recorded proof covers
/// it): a plain reconcile refuses and names the attested form. Where a spawn is recorded, the
/// attested form refuses while the run's group lists a member and while its child lives. Once
/// both are gone, or at once when no spawn is recorded, it frees the run's exact lock line, and
/// its slot admits.
fn attested_once_the_run_is_gone(h: &Harness, id: RunId, why: KeptFor) {
    let out = reconcile(h, id);
    assert!(
        out.contains("refused, nothing changed")
            && out.contains(&format!(
                "type reconcile {id} attest to free it on your word"
            )),
        "{out}"
    );
    let recorded = meta(h, id);
    let spawned = recorded.child_pid.is_some();
    let spawn_expected = !matches!(why, KeptFor::StartFailed | KeptFor::StartFailedDoubt);
    assert_eq!(spawned, spawn_expected, "{recorded:?}");
    if spawned {
        let out = attest(h, id);
        assert!(
            out.contains(&format!(
                "{id}: refused, nothing changed: process group {PGID} still lists members"
            )),
            "{out}"
        );
        child_lives(h);
        let out = attest(h, id);
        assert!(
            out.contains(&format!(
                "{id}: refused, nothing changed: the run's child, pid {PID} with its recorded \
                 start time, still runs"
            )),
            "{out}"
        );
        child_gone(h);
    }
    // With the group empty and the child gone, the tick still frees nothing of a kept row.
    child_gone(h);
    never_by_the_tick(h, id);
    assert!(meta(h, id).lock_released_at.is_none());
    let line = h.slots.state.lock().unwrap().held[0]
        .clone()
        .expect("the run's slot is held");
    let out = attest(h, id);
    assert!(
        out.contains(&format!(
            "{id}: released its lock and recorded it free on your word"
        )),
        "{out}"
    );
    assert!(meta(h, id).lock_released_at.is_some());
    assert!(
        h.slots.state.lock().unwrap().releases.contains(&line),
        "the attested free released the run's own line"
    );
    let c = admitted_at_once(h, "cy", "k1");
    h.runner.finish(c);
}

/// The stand-in table reads every hold file as `hold` and every output file as `output`.
fn probes_read(h: &Harness, hold: HoldProbe, output: OutputProbe) {
    let mut procs = h.processes.state.lock().unwrap();
    procs.holds = hold;
    procs.outputs = output;
}

/// The `leftover-freed` line of run `id`.
fn freed_line(h: &Harness, id: RunId) -> Value {
    events(h, "leftover-freed")
        .into_iter()
        .find(|line| line["id"] == id.to_string())
        .unwrap_or_else(|| panic!("no leftover-freed line of {id}"))
}

/// Two claims of `claim`, ada's and bo's, one in each slot, each with its child recorded, built
/// through the seams the single-case tests use; then the service starts again, the hold and
/// output probes read `hold` and `output`, and every recorded child and group is gone.
///
/// A hold file that can be read frees by the tick, and so does a run found running whose
/// identity file records no hold file, which keeps the output's proof alone. While a process
/// keeps the hold file or the output locked, both claims wait: they count waiting at one second
/// before the waiting limit and lost for admission at it, `held` names the wait, the hold file
/// and the limit, and the tick frees both once that process ends, its evidence naming the hold
/// probe's reading. A hold file not shown to be the child's, and a claim kept for `no-eof` or for
/// its group whose run was started with no hold file, is lost at once: every submit is refused,
/// the tick never frees it, the first audits its failed check once, a plain reconcile names the
/// attested form, and the attested form frees it.
fn hold_walk(claim: HoldClaim, hold: HoldRow, output: OutputRow) {
    let mut h = ordinary();
    h.slots.state.lock().unwrap().whole_lines = true;
    *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    match claim.kept_for() {
        // A process is left in each run's group; the child itself is gone.
        Some(_) => {
            h.processes
                .state
                .lock()
                .unwrap()
                .groups
                .insert(PGID, vec![PID + 1]);
        }
        None => child_lives(&h),
    }
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let b = h.submit("bo", "k1");
    assert_eq!(h.wait_starts(2), vec![a, b]);
    match claim.kept_for() {
        Some(why) => {
            for (holder, id) in [("ada", a), ("bo", b)] {
                if why == KeptFor::CancelledNoEof {
                    h.runner.finish_cancelled_held(id, &why.held());
                } else {
                    h.runner.finish_held(id, &why.held());
                }
                assert!(matches!(h.wait(holder, id), Reply::End { .. }));
                assert_eq!(meta(&h, id).held, Some(why.held()));
            }
        }
        None => h.restart_after_crash(),
    }
    restart_ticking(&mut h);
    let hold_path = crate::heavy_queue::store::hold_path(&output_of(&h, a));
    probes_read(&h, hold.probe(), output.probe());
    start_line(&h, a);
    named_in_held(&h, a);
    never_by_the_tick(&h, a);
    child_gone(&h);

    if !claim.tick_frees(hold) {
        assert_eq!(denied(&h, "cy", "k1"), ALL_SLOTS_LOST);
        never_by_the_tick(&h, a);
        let failed = check_failures(&h, a);
        let audited = usize::from(hold == HoldRow::Unproven);
        assert_eq!(failed.len(), audited, "audited once at most: {failed:?}");
        let out = reconcile(&h, a);
        assert!(
            out.contains("refused, nothing changed")
                && out.contains(&format!("reconcile {a} attest")),
            "{out}"
        );
        let out = attest(&h, a);
        assert!(out.contains("recorded it free on your word"), "{out}");
        let c = admitted_at_once(&h, "cy", "k2");
        h.runner.finish(c);
        return;
    }

    if hold == HoldRow::Held || output == OutputRow::Held {
        never_by_the_tick(&h, a);
        let limit = h.config.waiting_limit_secs;
        let end = |id| meta(&h, id).ended_at.expect("an end is recorded");
        let since = end(a).min(end(b));
        let wait = wait_at(&h, since + limit - 1).expect("both wait within the limit");
        assert_eq!(wait.waiting, vec![a, b]);
        assert!(wait.lost.is_empty(), "{wait:?}");
        let shown = console(&h, "held\n");
        assert!(
            shown.contains("  waits: a process keeps the run's hold file or output locked")
                && shown.contains(&hold_path.display().to_string())
                && shown.contains(&format!("waiting limit of {limit}s")),
            "{shown}"
        );
        // Each run's limit counts from its own end, and the two ends can fall in two seconds.
        let last = end(a).max(end(b));
        let at_limit = lost_at(&h, last + limit).expect("both are lost at the limit");
        assert_eq!(at_limit.past_limit, vec![a, b]);
        // Whatever kept the files locked ends. A hold file that was not held reads as before.
        let after = if hold == HoldRow::Held {
            HoldRow::Free
        } else {
            hold
        };
        probes_read(&h, after.probe(), OutputRow::Free.probe());
    }
    freed_by_the_tick(&h, a);
    freed_by_the_tick(&h, b);
    let freed = freed_line(&h, a);
    assert_eq!(freed["kind"], claim.freed_as(), "{freed}");
    let hold_free = if hold == HoldRow::OldId {
        Value::Null
    } else {
        json!(true)
    };
    assert_eq!(freed["evidence"]["hold_free"], hold_free, "{freed}");
    assert_eq!(freed["evidence"]["output_free"], true, "{freed}");
    if claim.kept_for().is_some_and(KeptFor::kept_for_output) {
        assert!(freed["evidence"]["pipe_eof"].is_null(), "{freed}");
    }
    let c = admitted_at_once(&h, "cy", "k1");
    h.runner.finish(c);
}

/// Ada's run cut off spawning inside the making of its output: its hold file stands, its identity
/// file was never written, and no child was recorded. The probes read the real files: `held`
/// names the missing identity file as the hold file's reading, the tick never frees the run, and
/// the attested reconcile frees it; the other slot admits at once.
fn spawning_hold_no_id() {
    let mut h = ordinary();
    h.slots.state.lock().unwrap().whole_lines = true;
    // The start's running write fails, so the record stays spawning.
    h.fail_next_write(FailWrite {
        into: State::Running,
        lock_line: false,
        step: WriteStep::Meta,
    });
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let output = output_of(&h, a);
    fs::create_dir_all(output.parent().unwrap()).unwrap();
    fs::write(crate::heavy_queue::store::hold_path(&output), "").unwrap();
    h.restart_after_crash();
    restart_ticking(&mut h);
    probes_read(&h, HoldProbe::Real, OutputProbe::Real);
    let left = meta(&h, a);
    assert_eq!(left.interrupted, Some(State::Spawning), "{left:?}");
    assert!(left.child_pid.is_none(), "{left:?}");
    let started = start_line(&h, a);
    assert!(
        started.contains(&format!(
            "no spawn was recorded, so only reconcile {a} attest at the console frees it"
        )),
        "{started}"
    );
    let shown = console(&h, "held\n");
    assert!(
        shown.contains(&format!("  hold: {OUTPUT_ID_MISSING}")),
        "{shown}"
    );
    free_second_slot(&h);
    let b = admitted_at_once(&h, "bo", "k1");
    never_by_the_tick(&h, a);
    let out = attest(&h, a);
    assert!(out.contains("recorded it free on your word"), "{out}");
    h.runner.finish(b);
}

/// Ada's run left running by a crash, its output and hold file made as a start makes them, and
/// the service id file lost at the crash. The new id changes nothing of the run's own proof: its
/// hold file is found by the run's folder and checked by inode, so the tick frees it once its
/// child is gone, by its exact lock line, with the hold probe's reading in its evidence.
fn service_id_lost_hold_file() {
    let mut h = ordinary();
    child_lives(&h);
    let file = service_id_file(&h);
    let (a, line) = lost_run(&mut h, |h| {
        let id = h.runner.starts()[0];
        drop(crate::heavy_queue::command_runner::open_output(&output_of(h, id)).unwrap());
        fs::remove_file(&file).unwrap();
    });
    restart_ticking(&mut h);
    probes_read(&h, HoldProbe::Real, OutputProbe::Real);
    let shown = console(&h, "held\n");
    assert!(
        shown.contains("  hold: no process keeps the run's hold file locked now"),
        "{shown}"
    );
    free_second_slot(&h);
    let b = admitted_at_once(&h, "bo", "k1");
    never_by_the_tick(&h, a);
    child_gone(&h);
    freed_by_the_tick(&h, a);
    let freed = freed_line(&h, a);
    assert_eq!(freed["kind"], "restart-group-ended", "{freed}");
    assert_eq!(freed["evidence"]["hold_free"], true, "{freed}");
    assert_eq!(
        h.slots.state.lock().unwrap().releases.last(),
        Some(&line),
        "by its exact bytes"
    );
    h.runner.finish(b);
}

fn all_slots_lost() {
    let mut h = ordinary();
    h.slots.state.lock().unwrap().whole_lines = true;
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let b = h.submit("bo", "k1");
    assert_eq!(h.wait_starts(2), vec![a, b]);
    h.restart_after_crash();
    restart_ticking(&mut h);
    start_line(&h, a);
    start_line(&h, b);
    // Nothing waits without end: every submit is refused at once.
    assert_eq!(denied(&h, "cy", "k1"), ALL_SLOTS_LOST);
    assert_eq!(h.list_as("cy").hold.as_deref(), Some(ALL_SLOTS_LOST));
    let held = h.service.as_ref().unwrap().shared.held_lines();
    assert!(
        held.iter().any(|line| line.contains("all 2 slots are lost")
            && line.contains(&a.to_string())
            && line.contains(&b.to_string())),
        "{held:?}"
    );
    never_by_the_tick(&h, a);
    never_by_the_tick(&h, b);
    let out = attest(&h, a);
    assert!(out.contains("recorded it free on your word"), "{out}");
    let c = admitted_at_once(&h, "cy", "k2");
    h.runner.finish(c);
}

/// Ada's run ends, its lock released, but the record of that release fails.
fn release_unrecorded() {
    let mut h = ordinary();
    h.slots.state.lock().unwrap().whole_lines = true;
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    h.fail_next_mark_released();
    h.runner.finish(a);
    let end = h.wait("ada", a);
    assert!(matches!(end, Reply::End { .. }), "{end:?}");
    assert!(meta(&h, a).lock_open(), "the record keeps the claim");
    restart_ticking(&mut h);
    let started = start_line(&h, a);
    assert!(
        started.contains("and keeps slot /fake-slot-0; held at the console says why"),
        "{started}"
    );
    named_in_held(&h, a);
    // Its lock is free, so its slot admits at once.
    let b = admitted_at_once(&h, "bo", "k1");
    never_by_the_tick(&h, a);
    let out = reconcile(&h, a);
    assert!(
        out.contains(&format!(
            "{a}: its lock no longer carried the run's line; recorded free"
        )),
        "{out}"
    );
    assert!(meta(&h, a).lock_released_at.is_some());
    h.runner.finish(b);
}

/// Ada's admission fails at its spawning write, after its slot was taken.
fn admission_failed_taken() {
    let mut h = ordinary();
    h.slots.state.lock().unwrap().whole_lines = true;
    h.fail_next_write(FailWrite {
        into: State::Spawning,
        lock_line: false,
        step: WriteStep::Meta,
    });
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
    assert!(h.runner.starts().is_empty(), "it never started");
    let recorded = meta(&h, a);
    assert!(
        recorded.held.is_some() && recorded.lock_open(),
        "{recorded:?}"
    );
    restart_ticking(&mut h);
    let started = start_line(&h, a);
    assert!(
        started.contains("and keeps slot /fake-slot-0; held at the console says why"),
        "{started}"
    );
    named_in_held(&h, a);
    let b = admitted_at_once(&h, "bo", "k1");
    never_by_the_tick(&h, a);
    let out = reconcile(&h, a);
    assert!(
        out.contains(&format!("{a}: released its lock and recorded it free")),
        "{out}"
    );
    h.runner.finish(b);
}

/// Ada's slot take panics, so its record keeps a claim that names no slot.
fn take_panicked() {
    let mut h = ordinary();
    h.slots.state.lock().unwrap().panic_take_once = true;
    let a = h.submit("ada", "k1");
    let end = h.wait("ada", a);
    assert!(matches!(end, Reply::End { .. }), "{end:?}");
    let recorded = meta(&h, a);
    assert!(
        recorded.slot.is_none() && recorded.held.is_some() && recorded.lock_open(),
        "{recorded:?}"
    );
    let held = recorded.held.clone().unwrap();
    restart_ticking(&mut h);
    let started = start_line(&h, a);
    assert!(
        started.starts_with(&format!(
            "heavy: {a} (ada) ended cancelled and keeps a claim whose slot is not known (slot \
             unknown): "
        )) && started.contains(&held)
            && started.ends_with("; held at the console says why"),
        "{started}"
    );
    named_in_held(&h, a);
    // The take took nothing, so no slot reads lost and both admit at once.
    let b = admitted_at_once(&h, "bo", "k1");
    let c = admitted_at_once(&h, "cy", "k1");
    never_by_the_tick(&h, a);
    let out = reconcile(&h, a);
    assert!(
        out.contains("refused, nothing changed")
            && out.contains(&format!(
                "type reconcile {a} attest to free it on your word"
            )),
        "{out}"
    );
    // No slot lock carries a line of the run, so the attested form frees the record alone.
    let out = attest(&h, a);
    assert!(
        out.contains(&format!(
            "{a}: its lock no longer carried the run's line; recorded free on your word"
        )),
        "{out}"
    );
    assert!(meta(&h, a).lock_released_at.is_some());
    let evidence = events(&h, "reconcile-evidence")
        .into_iter()
        .rfind(|line| line["id"] == a.to_string())
        .unwrap_or_else(|| panic!("no reconcile-evidence line of {a}"));
    assert_eq!(evidence["evidence"]["searched"], true, "{evidence}");
    h.runner.finish(b);
    h.runner.finish(c);
}

/// Ada's run ended with its slot kept for its group, and after the restart its leader's pid has
/// another start time while its group number lists that new process.
fn ended_kept_group_reused() {
    let mut h = ordinary();
    // The attested form frees only a lock line in the run's holder form, as a take writes it.
    h.slots.state.lock().unwrap().whole_lines = true;
    h.processes
        .state
        .lock()
        .unwrap()
        .groups
        .insert(PGID, vec![PID + 1]);
    let a = end_kept(&h, KeptFor::GroupLive);
    restart_ticking(&mut h);
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.groups.insert(PGID, vec![PID]);
        procs.starts.insert(PID, START + 1);
    }
    let started = start_line(&h, a);
    assert!(
        started.contains("and keeps slot /fake-slot-0; held at the console says why"),
        "{started}"
    );
    let shown = console(&h, "held\n");
    assert!(
        shown.contains(&format!("frees it: reconcile {a} attest, on your word")),
        "{shown}"
    );
    let b = admitted_at_once(&h, "bo", "k1");
    never_by_the_tick(&h, a);
    let out = reconcile(&h, a);
    assert!(
        out.contains("refused, nothing changed")
            && out.contains("the kernel gave the group's number to a new process")
            && out.contains(&format!("then type reconcile {a} attest")),
        "{out}"
    );
    let line = h.slots.state.lock().unwrap().held[0]
        .clone()
        .expect("the run's slot is held");
    let out = attest(&h, a);
    assert!(
        out.contains(&format!(
            "{a}: released its lock and recorded it free on your word"
        )),
        "{out}"
    );
    assert!(h.slots.state.lock().unwrap().releases.contains(&line));
    let c = admitted_at_once(&h, "cy", "k1");
    h.runner.finish(b);
    h.runner.finish(c);
}

/// Ada's run takes slot 0, then the write of its slot and lock line panics on the scheduler's
/// thread, so the scheduler stops with the run at the head and admitting, and the stop ends it
/// cancelled with its claim kept and no slot named. Slot 1 carries another claim. Returns the run
/// and its lock line.
fn stopped_while_admitting(h: &Harness) -> (RunId, String) {
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.whole_lines = true;
        slots.held = [Some(OTHER.into()), Some(OTHER.into())];
    }
    let a = h.submit("ada", "k1");
    h.panic_next_write(AT_LOCK_LINE);
    h.slots.state.lock().unwrap().held[0] = None;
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
    let recorded = meta(h, a);
    let stopped = format!("the scheduler stopped while {a} was admitting");
    assert!(
        recorded
            .held
            .as_deref()
            .is_some_and(|held| held.starts_with(&stopped))
            && recorded.slot.is_none()
            && recorded.lock_line.is_none()
            && recorded.lock_open(),
        "{recorded:?}"
    );
    assert!(h.runner.starts().is_empty(), "it never started");
    let line = h.slots.state.lock().unwrap().held[0]
        .clone()
        .expect("the take took slot 0");
    (a, line)
}

fn scheduler_stopped_admitting() {
    let mut h = ordinary();
    let (a, line) = stopped_while_admitting(&h);
    let held = meta(&h, a).held.unwrap_or_default();
    restart_ticking(&mut h);
    let started = start_line(&h, a);
    assert!(
        started.starts_with(&format!(
            "heavy: {a} (ada) ended cancelled and keeps a claim whose slot is not known (slot \
             unknown): "
        )) && started.contains(&held),
        "{started}"
    );
    named_in_held(&h, a);
    // Its lock holds slot 0, so only slot 1 admits.
    free_second_slot(&h);
    let b = admitted_at_once(&h, "bo", "k1");
    never_by_the_tick(&h, a);
    let out = reconcile(&h, a);
    assert!(
        out.contains("refused, nothing changed")
            && out.contains(&format!(
                "type reconcile {a} attest to free it on your word"
            )),
        "{out}"
    );
    // The attested form finds the run's own line by a search of the slot locks and frees it.
    let out = attest(&h, a);
    assert!(
        out.contains(&format!(
            "{a}: released its lock and recorded it free on your word"
        )),
        "{out}"
    );
    assert!(meta(&h, a).lock_released_at.is_some());
    assert!(h.slots.state.lock().unwrap().releases.contains(&line));
    let c = admitted_at_once(&h, "cy", "k1");
    h.runner.finish(b);
    h.runner.finish(c);
}

/// Ada's start says its spawn was not attempted, and the release of its slot then fails.
fn release_failed_not_spawned() {
    let mut h = ordinary();
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.whole_lines = true;
        slots.fail_release_once = true;
    }
    h.runner
        .fail_next_start(StartError::SpawnNotAttempted("made-up refusal".into()));
    let a = h.submit("ada", "k1");
    let end = h.wait("ada", a);
    assert!(
        matches!(
            end,
            Reply::End {
                state: State::Failed,
                ..
            }
        ),
        "{end:?}"
    );
    let recorded = meta(&h, a);
    assert!(
        matches!(
            recorded.evidence,
            Some(SlotEvidence::SpawnNotAttempted { .. })
        ) && recorded.held.as_deref() == Some(RELEASE_FAILED)
            && recorded.child_pid.is_none()
            && recorded.lock_open(),
        "{recorded:?}"
    );
    restart_ticking(&mut h);
    let started = start_line(&h, a);
    assert!(
        started.contains("and keeps slot /fake-slot-0; held at the console says why"),
        "{started}"
    );
    named_in_held(&h, a);
    let b = admitted_at_once(&h, "bo", "k1");
    never_by_the_tick(&h, a);
    let out = reconcile(&h, a);
    assert!(
        out.contains(&format!("{a}: released its lock and recorded it free")),
        "{out}"
    );
    assert!(meta(&h, a).lock_released_at.is_some());
    let c = admitted_at_once(&h, "cy", "k1");
    h.runner.finish(b);
    h.runner.finish(c);
}

/// Ada's run ends with its slot kept for its group, and ada leaves the config before the restart.
fn holder_left_the_config() {
    let mut h = ordinary();
    h.processes
        .state
        .lock()
        .unwrap()
        .groups
        .insert(PGID, vec![PID + 1]);
    let a = end_kept(&h, KeptFor::GroupLive);
    h.config.holders.remove("ada");
    restart_ticking(&mut h);
    let started = start_line(&h, a);
    assert!(
        started.contains("and keeps slot /fake-slot-0; held at the console says why"),
        "{started}"
    );
    named_in_held(&h, a);
    let b = admitted_at_once(&h, "bo", "k1");
    never_by_the_tick(&h, a);
    h.processes.state.lock().unwrap().groups.clear();
    freed_by_the_tick(&h, a);
    let c = admitted_at_once(&h, "cy", "k1");
    h.runner.finish(b);
    h.runner.finish(c);
}

/// The claim [`stopped_while_admitting`] leaves, with no slot named, after ada left the config.
/// Its record names no job, so it stays an ordinary claim: a plain reconcile refuses and names the
/// attested form, which finds the run's line by a search of the slot locks and frees it.
fn holder_left_the_config_slotless() {
    let mut h = ordinary();
    let (a, line) = stopped_while_admitting(&h);
    h.config.holders.remove("ada");
    restart_ticking(&mut h);
    named_in_held(&h, a);
    free_second_slot(&h);
    let b = admitted_at_once(&h, "bo", "k1");
    never_by_the_tick(&h, a);
    let out = reconcile(&h, a);
    assert!(
        out.contains("refused, nothing changed")
            && out.contains(&format!(
                "type reconcile {a} attest to free it on your word"
            )),
        "{out}"
    );
    let out = attest(&h, a);
    assert!(
        out.contains(&format!(
            "{a}: released its lock and recorded it free on your word"
        )),
        "{out}"
    );
    assert!(meta(&h, a).lock_released_at.is_some());
    assert!(h.slots.state.lock().unwrap().releases.contains(&line));
    let c = admitted_at_once(&h, "cy", "k1");
    h.runner.finish(b);
    h.runner.finish(c);
}

/// Ada's live run, whose record stops parsing before it ends cleanly when `clean`, or kept for
/// its group otherwise. A clean end frees its slot on the runner's word, so after the restart no
/// lock names the set-aside record: both slots admit at once and it counts only within the
/// waiting limit. A kept end keeps its slot, which a holder line names, so it counts while that
/// line stands: the other slot admits at once, and once that slot is lost too every submit is
/// refused at once. The start line and `held` name `reconcile <run> attest`, which frees the
/// slot the lock names; the record then counts only within the waiting limit, so a run is
/// admitted past it.
fn set_aside(clean: bool) {
    let mut h = ordinary();
    h.slots.state.lock().unwrap().whole_lines = true;
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let line = h.slots.state.lock().unwrap().held[0].clone().unwrap();
    spoil_record(&h, a);
    if clean {
        h.runner.finish(a);
    } else {
        h.runner.finish_held(a, fixture::GROUP_LIVE);
    }
    let told = unreadable_end_lines(&h, a);
    let left = if clean { "released" } else { "kept" };
    assert!(told.len() == 1 && told[0]["slot"] == left, "{told:?}");
    restart_ticking(&mut h);
    let started = start_line(&h, a);
    assert!(
        started.contains("its record does not parse")
            && started.contains("counts as a held slot while a slot's lock names it")
            && started.contains(&format!(
                "by hand, with no restart; once it is removed, a slot lock that still names {a} \
                 is freed only by reconcile {a} attest"
            )),
        "{started}"
    );
    named_in_held(&h, a);
    let held = h.slots.state.lock().unwrap().held[0].clone();
    let limit = h.config.waiting_limit_secs;
    let shared = &h.service.as_ref().unwrap().shared;
    let t0 = unix_now();
    shared.lock().claims_seen.insert(a, t0);
    let may_hold = |now| {
        let inner = shared.lock();
        shared.set_aside_may_hold(&inner, &[a], now)
    };
    if clean {
        assert_eq!(held, None, "{held:?}");
        assert_eq!(may_hold(t0 + limit - 1), vec![a]);
        assert_eq!(may_hold(t0 + limit), Vec::<RunId>::new());
        let b = admitted_at_once(&h, "bo", "k1");
        let c = admitted_at_once(&h, "cy", "k1");
        h.runner.finish(b);
        h.runner.finish(c);
    } else {
        assert_eq!(held, Some(line.clone()), "the kept slot stays held");
        assert_eq!(may_hold(t0 + 10 * limit), vec![a]);
        let b = admitted_at_once(&h, "bo", "k1");
        // Kept for no-eof with no held pipe, bo's claim is lost outright too.
        h.runner.finish_held(b, fixture::NO_EOF);
        assert_eq!(denied(&h, "cy", "k1"), ALL_SLOTS_LOST);
        assert!(
            started.contains(&format!(
                "reconcile {a} attest at the console frees the slot"
            )),
            "{started}"
        );
        // The way out: the attested reconcile frees the slot its lock names.
        let out = console(&h, &format!("reconcile {a} attest\n{a}\n"));
        assert!(
            out.contains(&format!(
                "{a}: released its lock on your word; no record was written, since none can be read"
            )),
            "{out}"
        );
        assert_eq!(h.slots.state.lock().unwrap().held[0], None);
        assert!(h.slots.state.lock().unwrap().releases.contains(&line));
        assert_eq!(
            may_hold(t0 + limit - 1),
            vec![a],
            "within the limit it still counts"
        );
        assert_eq!(may_hold(t0 + limit), Vec::<RunId>::new());
        shared.lock().claims_seen.insert(a, unix_now() - limit);
        let c = admitted_at_once(&h, "cy", "k2");
        h.runner.finish(c);
    }
}

/// Ada's run, kept for its group while its record stopped parsing, whose set-aside record a person
/// then removes by hand, as its start line allows. Its lock still names the run, and no record
/// does. The start line and `held` name the slot and `reconcile <run> attest`, and the tick frees
/// nothing. The claims count it as lost while the line stands, so once the other slot is lost too
/// every submit, and a run queued before then, is refused at once, at and past the waiting limit
/// too. The plain reconcile refuses and names the attested form, which
/// releases the lock by its exact line with its three audit lines, and a run is admitted at once.
fn record_gone() {
    let mut h = ordinary();
    h.slots.state.lock().unwrap().whole_lines = true;
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let line = h.slots.state.lock().unwrap().held[0].clone().unwrap();
    spoil_record(&h, a);
    h.runner.finish_held(a, fixture::GROUP_LIVE);
    restart_ticking(&mut h);
    let set_aside = start_line(&h, a);
    let removal = format!("once it is removed, a slot lock that still names {a} is freed only by");
    assert!(set_aside.contains(&removal), "{set_aside}");
    fs::remove_file(record_path(&h, a)).unwrap();
    restart_ticking(&mut h);

    let started = start_line(&h, a);
    let named = format!(
        "{} is held by a line naming {a} (ada), which has no record: reconcile {a} attest frees it",
        slot_path(0).display()
    );
    assert!(
        started.starts_with("heavy: ") && started.contains(&named),
        "{started}"
    );
    let shown = console(&h, "held\n");
    assert!(shown.contains(&named), "{shown}");
    for _ in 0..3 {
        tick(&h);
    }
    let held = h.slots.state.lock().unwrap().held[0].clone();
    assert_eq!(
        held.as_deref(),
        Some(line.as_str()),
        "the tick frees nothing"
    );

    // It counts as lost while its line stands: with the other slot lost too, every submit is
    // refused at once.
    let b = admitted_at_once(&h, "bo", "k1");
    // A run queued while both slots are busy ends once the last one is lost, with no new submit.
    let queued = h.submit("cy", "k3");
    // Kept for no-eof with no held pipe, bo's claim is lost outright too.
    h.runner.finish_held(b, fixture::NO_EOF);
    until("the queued run's end", || {
        events(&h, "dispatch-refused")
            .iter()
            .any(|row| row["id"] == queued.to_string() && row["reason"] == ALL_SLOTS_LOST)
    });
    assert_eq!(denied(&h, "cy", "k1"), ALL_SLOTS_LOST);
    // No limit ends the count: it counts for as long as its line stands.
    let limit = h.config.waiting_limit_secs;
    let refused_at = |now: u64| {
        let shared = &h.service.as_ref().unwrap().shared;
        let mut inner = shared.lock();
        shared.slots_refusal_at(&mut inner, now)
    };
    for now in [unix_now() + limit.saturating_sub(1), unix_now() + limit] {
        assert_eq!(
            refused_at(now),
            Some(ALL_SLOTS_LOST),
            "at unix second {now}"
        );
    }
    let lost = events(&h, "all-slots-lost");
    assert!(
        lost.iter()
            .any(|episode| episode["ids"] == json!([a.to_string(), b.to_string()])),
        "{lost:?}"
    );

    // The plain form refuses and names the attested one.
    let out = reconcile(&h, a);
    assert!(
        out.contains("refused, nothing changed")
            && out.contains(&format!("only reconcile {a} attest frees the slot")),
        "{out}"
    );
    let held = h.slots.state.lock().unwrap().held[0].clone();
    assert_eq!(
        held.as_deref(),
        Some(line.as_str()),
        "the plain form frees nothing"
    );

    // The attested form releases the lock by its exact line, audited in three lines.
    let out = attest(&h, a);
    assert!(
        out.contains(&format!(
            "{a}: released its lock on your word; no record was written, since none can be read"
        )),
        "{out}"
    );
    assert_eq!(h.slots.state.lock().unwrap().held[0], None);
    assert!(h.slots.state.lock().unwrap().releases.contains(&line));
    let of_a = |event: &str| -> Vec<Value> {
        events(&h, event)
            .into_iter()
            .filter(|row| row["id"] == a.to_string())
            .collect()
    };
    let intent = of_a("reconcile-intent");
    assert_eq!(
        intent.last().map(|row| row["attest"].clone()),
        Some(json!(true))
    );
    let evidence = of_a("reconcile-evidence");
    let evidence = evidence.last().expect("an evidence line");
    assert_eq!(evidence["record"], "is gone", "{evidence}");
    assert_eq!(evidence["lock_line"], line.as_str(), "{evidence}");
    let outcome = of_a("reconcile-outcome");
    let outcome = outcome.last().expect("an outcome line");
    assert_eq!(outcome["outcome"], "released", "{outcome}");
    assert_eq!(outcome["attested"], true, "{outcome}");

    // The freed slot admits at once.
    let c = admitted_at_once(&h, "cy", "k2");
    h.runner.finish(c);
}

/// The service id the running service's store keeps.
fn service_id(h: &Harness) -> ServiceId {
    h.service.as_ref().unwrap().shared.lock().store.service_id()
}

/// The service id file in the harness's state folder.
fn service_id_file(h: &Harness) -> PathBuf {
    h.config.state_dir.join("state").join(SERVICE_ID_FILE)
}

/// Whether a start line says the service id file was replaced.
fn names_a_replaced_id(h: &Harness) -> bool {
    let lines = h.service.as_ref().unwrap().leftover_lines();
    lines
        .iter()
        .any(|line| line.contains("the service id file could not be read"))
}

/// The service id file's first write cut off after its temp file and before its rename: the
/// stopped service's id file is removed and a temp file with some id stands beside it, as the
/// cut-off write leaves them. No lock carries an id then, since no take comes before the open
/// that writes it. The start makes a new id, renames it into place, names no replacement, and
/// admits at once with a line that carries it.
fn service_id_temp_left() {
    let mut h = ordinary();
    h.service.take().unwrap().stop();
    let file = service_id_file(&h);
    fs::remove_file(&file).unwrap();
    let temp = file.with_file_name(format!("{SERVICE_ID_FILE}.tmp"));
    fs::write(&temp, b"0a1b2c3d\n").unwrap();
    h.serve();
    let id = service_id(&h);
    assert_eq!(fs::read_to_string(&file).unwrap(), format!("{id}\n"));
    assert!(!temp.exists(), "the write renamed its temp file into place");
    assert!(!names_a_replaced_id(&h), "a missing file is no replacement");
    let a = admitted_at_once(&h, "ada", "k1");
    let line = h.slots.state.lock().unwrap().held[0].clone().unwrap();
    assert!(
        line.starts_with(&format!("ada run={a} svc={id} ")),
        "{line:?}"
    );
    h.runner.finish(a);
}

/// The service id file written, and the service stopped before any take: the next start reads the
/// same id back, names nothing, admits at once, and its take's line carries that id.
fn service_id_no_take() {
    let mut h = ordinary();
    let id = service_id(&h);
    h.restart();
    assert_eq!(service_id(&h), id, "the id is read back, not made again");
    assert_eq!(
        fs::read_to_string(service_id_file(&h)).unwrap(),
        format!("{id}\n")
    );
    assert!(!names_a_replaced_id(&h));
    let a = admitted_at_once(&h, "ada", "k1");
    let line = h.slots.state.lock().unwrap().held[0].clone().unwrap();
    assert!(
        line.starts_with(&format!("ada run={a} svc={id} ")),
        "{line:?}"
    );
    h.runner.finish(a);
}

/// Ada's run left running by a crash, its child gone, its lock line carrying this service's id;
/// at the crash the id file is lost, or, when `unreadable`, holds bytes that cannot be read beside
/// a stale temp file, as a cut-off replacement leaves them. The start makes a new id and renames
/// it into place; a file that cannot be read is named on the start line and in the audit, and a
/// lost one is not, since a missing file is what a new folder has. The run's record names its lock
/// line, its own take's bytes whatever id they carry, so `held` names the run and never calls its
/// lock another holder's, and once its child is gone the scheduler's tick frees it by those exact
/// bytes. A standing lock
/// with the old id that no record names reads as another service's: `held` names its folder, the
/// old id and its removal by hand, the attested reconcile refuses it, and it counts as busy only,
/// so the other slot admits at once. Once a person removed that folder, its slot admits at once.
fn service_id_gone(unreadable: bool) {
    let mut h = ordinary();
    child_lives(&h);
    let file = service_id_file(&h);
    let temp = file.with_file_name(format!("{SERVICE_ID_FILE}.tmp"));
    let mut old = None;
    let (a, line) = lost_run(&mut h, |h| {
        old = Some(service_id(h));
        if unreadable {
            fs::write(&file, b"\xff\xfe\n").unwrap();
            fs::write(&temp, b"0a1b2c3d\n").unwrap();
        } else {
            fs::remove_file(&file).unwrap();
        }
    });
    let old = old.unwrap();
    assert!(
        line.starts_with(&format!("ada run={a} svc={old} ")),
        "{line:?}"
    );
    let new = service_id(&h);
    assert_ne!(new, old, "a new id is made");
    assert_eq!(fs::read_to_string(&file).unwrap(), format!("{new}\n"));
    assert!(!temp.exists(), "the write renamed its temp file into place");
    let replaced: Vec<String> = h
        .service
        .as_ref()
        .unwrap()
        .leftover_lines()
        .iter()
        .filter(|line| line.contains("the service id file could not be read"))
        .cloned()
        .collect();
    if unreadable {
        assert_eq!(replaced.len(), 1, "{replaced:?}");
        assert!(
            replaced[0].contains(&format!("so this service made a new id, svc={new}"))
                && replaced[0].contains(
                    "a slot lock whose line carries the old id and that no record of this \
                     service names now reads as another service's"
                )
                && replaced[0].contains(
                    "`held` names its folder and its way out, `free-lock` at the console or its \
                     removal by hand"
                )
                && replaced[0]
                    .contains("a run whose record names its lock line keeps its own way out"),
            "{replaced:?}"
        );
        assert_eq!(events(&h, "service-id-replaced").len(), 1);
    } else {
        assert!(replaced.is_empty(), "{replaced:?}");
        assert!(events(&h, "service-id-replaced").is_empty());
    }

    // The run's own claim: named in `held`, never as another holder's, and freed by the tick.
    restart_ticking(&mut h);
    assert_eq!(service_id(&h), new, "the new id is read back");
    let shown = console(&h, "held\n");
    assert!(
        shown.contains(&a.to_string()) && !shown.contains("another holder's lock"),
        "{shown}"
    );
    free_second_slot(&h);
    let b = admitted_at_once(&h, "bo", "k1");
    child_gone(&h);
    freed_by_the_tick(&h, a);
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.held[0], None);
        assert_eq!(slots.releases.last(), Some(&line), "by its exact bytes");
    }

    // A lock with the old id that no record names is another service's.
    let stray = RunId(b.0 + 100);
    let stray_line = format!("cy run={stray} svc={old} pid=1 token=0000000000000001\n");
    h.slots.state.lock().unwrap().held[0] = Some(stray_line.clone());
    let slot = slot_path(0);
    let shown = console(&h, "held\n");
    assert!(
        shown.contains(&format!(
            "{} is another holder's lock: its line names {stray} (cy), with another run service's \
             id (svc={old}); it counts as a busy slot only",
            slot.display()
        )) && shown.contains(&format!(
            "remove the lock folder {} by hand",
            slot.display()
        )),
        "{shown}"
    );
    let out = attest(&h, stray);
    assert!(
        out.contains(&format!("{stray}: refused, nothing changed")),
        "{out}"
    );
    assert_eq!(
        h.slots.state.lock().unwrap().held[0].as_deref(),
        Some(stray_line.as_str()),
        "nothing here frees the old id's lock"
    );
    // Busy only: the other slot admits at once.
    h.runner.finish(b);
    let c = admitted_at_once(&h, "cy", "k1");

    // The way out: a person removes the lock folder by hand, and its slot admits at once.
    h.slots.state.lock().unwrap().held[0] = None;
    let d = admitted_at_once(&h, "ada", "k2");
    let shown = console(&h, "held\n");
    assert!(!shown.contains("another holder's lock"), "{shown}");
    h.runner.finish(c);
    h.runner.finish(d);
}

/// Another run service's whole lock line for run `n` of cy, as its take writes it.
fn other_service_line(n: u64) -> String {
    format!(
        "{} svc=0a1b2c3d pid=1 token=0000000000000001\n",
        RunId(n).lock_holder("cy")
    )
}

/// The ordinary harness with its slots listing their standing folders.
fn listing() -> Harness {
    let h = ordinary();
    h.slots.state.lock().unwrap().listed = true;
    h
}

/// The refusal every submit and queued head reads at unix second `now`.
fn refusal_at(h: &Harness, now: u64) -> Option<&'static str> {
    let shared = &h.service.as_ref().unwrap().shared;
    let mut inner = shared.lock();
    shared.slots_refusal_at(&mut inner, now)
}

/// The first sighting the service keeps of the folder of slot `i` with `line`, or no line.
fn other_first_seen(h: &Harness, i: usize, line: Option<&str>) -> u64 {
    let inner = h.service.as_ref().unwrap().shared.lock();
    let key = (slot_path(i), line.map(str::to_string));
    *inner.others_seen.get(&key).expect("a first sighting")
}

/// The line `held` at the console gives the clock of the folder of slot `i`, if any.
fn clock_named(h: &Harness, i: usize) -> Option<String> {
    let named = format!("{} stands ", slot_path(i).display());
    let shown = console(h, "held\n");
    shown
        .lines()
        .find(|line| line.contains(&named))
        .map(str::to_string)
}

/// Other run services' locks in both slots, their holder files modified now, found by a restart:
/// they count as busy only, so a submit queues; driven to a second before the limit from that
/// time and to it, the refusal comes at the limit; `held` names each one's clock; once a person
/// removes one by hand, the queued run starts.
fn other_lock_within_limit() {
    let mut h = listing();
    let made = unix_now();
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.held = [Some(other_service_line(900)), Some(other_service_line(901))];
        slots.modified = [Some(made); 2];
    }
    restart_ticking(&mut h);
    let limit = h.config.waiting_limit_secs;
    let a = h.submit("ada", "k1");
    assert_eq!(meta(&h, a).state, State::Queued);
    assert_eq!(refusal_at(&h, made + limit - 1), None);
    assert_eq!(refusal_at(&h, made + limit), Some(OTHERS_PAST_LIMIT));
    let shown = clock_named(&h, 0).expect("held names the lock's clock");
    assert!(
        shown.contains("within the limit")
            && shown.contains("from its holder file's modified time"),
        "{shown}"
    );
    h.slots.state.lock().unwrap().held[0] = None;
    until("the queued run's start", || h.runner.starts().contains(&a));
    h.runner.finish(a);
}

/// Other run services' locks in both slots, past the waiting limit by their holder files' time
/// when the restart finds them: every submit is refused at once with the fixed text, `held` names
/// each one past the limit, and once a person removes one by hand a submit is admitted at once.
fn other_lock_past_limit() {
    let mut h = listing();
    let limit = h.config.waiting_limit_secs;
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.held = [Some(other_service_line(900)), Some(other_service_line(901))];
        slots.modified = [Some(unix_now() - limit); 2];
    }
    restart_ticking(&mut h);
    assert_eq!(denied(&h, "ada", "k1"), OTHERS_PAST_LIMIT);
    let shown = clock_named(&h, 1).expect("held names the lock's clock");
    assert!(
        shown.contains("past the limit, so it counts as lost for admission"),
        "{shown}"
    );
    h.slots.state.lock().unwrap().held[0] = None;
    let a = admitted_at_once(&h, "ada", "k2");
    h.runner.finish(a);
}

/// Other run services' locks in both slots whose age cannot be told: each counts from this
/// start's first sighting, to a second before the limit and to it, and `held` says so; a restart
/// counts again from its own first look; their removal by hand admits at once.
fn other_lock_age_untold() {
    let mut h = listing();
    let lines = [other_service_line(900), other_service_line(901)];
    h.slots.state.lock().unwrap().held = lines.clone().map(Some);
    restart_ticking(&mut h);
    let limit = h.config.waiting_limit_secs;
    let now = unix_now();
    assert_eq!(refusal_at(&h, now), None, "the first sighting");
    let first = other_first_seen(&h, 0, Some(&lines[0]));
    assert!(first <= now);
    assert_eq!(refusal_at(&h, first + limit - 1), None);
    assert_eq!(refusal_at(&h, first + limit), Some(OTHERS_PAST_LIMIT));
    let shown = clock_named(&h, 0).expect("held names the lock's clock");
    assert!(
        shown.contains("from this service's first sighting of it"),
        "{shown}"
    );
    h.restart();
    let again = unix_now();
    assert_eq!(refusal_at(&h, again), None);
    let first = other_first_seen(&h, 0, Some(&lines[0]));
    assert!(first >= now, "a restart counts from its own first look");
    assert_eq!(refusal_at(&h, first + limit - 1), None);
    h.slots.state.lock().unwrap().held = [None, None];
    let a = admitted_at_once(&h, "ada", "k1");
    h.runner.finish(a);
}

/// Another run service's take cut off before its holder file, its folder standing in slot 1 with
/// none, beside another service's lock already past the limit in slot 0: the half take counts
/// from this start's first sighting, so the refusal comes one limit after it and not before;
/// `held` names it; its removal by hand admits at once.
fn other_half_take() {
    let mut h = listing();
    let limit = h.config.waiting_limit_secs;
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.held[0] = Some(other_service_line(900));
        slots.modified[0] = Some(unix_now() - limit);
        slots.extra = vec![Standing {
            slot: slot_path(1),
            holder: HolderRead::NoHolder,
            modified: None,
            old_route: None,
        }];
        slots.hold = Some("all 2 slots busy".into());
    }
    restart_ticking(&mut h);
    let now = unix_now();
    assert_eq!(
        refusal_at(&h, now),
        None,
        "the half take is within the limit"
    );
    let first = other_first_seen(&h, 1, None);
    assert!(first <= now);
    assert_eq!(refusal_at(&h, first + limit - 1), None);
    assert_eq!(refusal_at(&h, first + limit), Some(OTHERS_PAST_LIMIT));
    let shown = clock_named(&h, 1).expect("held names the half take's clock");
    assert!(shown.contains("with no holder file"), "{shown}");
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.extra.clear();
        slots.hold = None;
    }
    let a = admitted_at_once(&h, "ada", "k1");
    h.runner.finish(a);
}

/// A run cut off admitting before its line was recorded, whose own lock carries a line with no
/// id, written before lines carried one, its holder file far past the limit: the line is its
/// claim's, never another holder's, so with the tick off its lost claim and a fresh other lock
/// refuse nothing, and `held` gives that folder no clock; the tick frees it by that line.
fn admitting_own_no_id_line() {
    let mut h = ordinary();
    let (a, _) = cut_off_admitting(&mut h, AT_LOCK_LINE);
    assert!(meta(&h, a).lock_line.is_none());
    let own = format!("{} pid=1 token=0000000000000001\n", a.lock_holder("ada"));
    let now = unix_now();
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.listed = true;
        slots.held = [Some(own.clone()), Some(other_service_line(901))];
        slots.modified = [Some(0), Some(now)];
    }
    assert_eq!(
        refusal_at(&h, now),
        None,
        "its own line is not past any limit, so one lost claim of two refuses nothing"
    );
    assert_eq!(
        clock_named(&h, 0),
        None,
        "its own line is never another holder's"
    );
    assert!(clock_named(&h, 1).is_some());
    restart_ticking(&mut h);
    freed_by_the_tick(&h, a);
    assert!(h.slots.state.lock().unwrap().releases.contains(&own));
}

/// A run a restart found running with its child alive, a waiting claim, beside another run
/// service's lock past the limit by its holder file's time: the waiting claim keeps the other
/// slot, so a submit queues; driven to a second before the claim's own waiting limit and to it,
/// the two fill both slots at the limit and refuse; `held` names the lock's clock; once the
/// child is gone the tick frees the run's slot and the queued run starts.
fn other_past_limit_beside_waiting() {
    let mut h = ordinary();
    child_lives(&h);
    let other = other_service_line(901);
    let (a, _) = lost_run(&mut h, |h| {
        let mut slots = h.slots.state.lock().unwrap();
        slots.listed = true;
        slots.held[1] = Some(other.clone());
        slots.modified[1] = Some(0);
    });
    restart_ticking(&mut h);
    let limit = h.config.waiting_limit_secs;
    let ended = meta(&h, a).ended_at.expect("the restart wrote the end");
    let b = h.submit("bo", "k1");
    assert_eq!(meta(&h, b).state, State::Queued);
    assert_eq!(refusal_at(&h, ended + limit - 1), None);
    assert_eq!(refusal_at(&h, ended + limit), Some(OTHERS_PAST_LIMIT));
    let shown = clock_named(&h, 1).expect("held names the lock's clock");
    assert!(
        shown.contains("past the limit") && shown.contains("from its holder file's modified time"),
        "{shown}"
    );
    child_gone(&h);
    freed_by_the_tick(&h, a);
    until("the queued run's start", || h.runner.starts().contains(&b));
    h.runner.finish(b);
}

/// A lock with this service's id naming run `u64::MAX`, the end of the counter: the restart keeps
/// the counter and names the lock on its start line; the tick frees nothing; the other slot
/// admits at once with a number of its own; the attested reconcile frees the lock, and its slot
/// admits at once.
fn own_id_far_above() {
    let mut h = ordinary();
    h.slots.state.lock().unwrap().whole_lines = true;
    let before = h
        .service
        .as_ref()
        .unwrap()
        .shared
        .lock()
        .store
        .issued_below();
    let x = RunId(u64::MAX);
    let line = format!(
        "{} pid=1 token=0000000000000001\n",
        x.service_lock_holder("ada", service_id(&h))
    );
    h.slots.state.lock().unwrap().held[0] = Some(line.clone());
    restart_ticking(&mut h);
    let issued_below = h
        .service
        .as_ref()
        .unwrap()
        .shared
        .lock()
        .store
        .issued_below();
    assert_eq!(issued_below, before, "the counter stays");
    let started = start_line(&h, x);
    assert!(
        started.contains(&format!(
            "which has no record: reconcile {x} attest frees it"
        )),
        "{started}"
    );
    let far = format!("more than {PASS_MAX} above the counter {before}");
    let lines = h.service.as_ref().unwrap().leftover_lines().to_vec();
    assert!(lines.iter().any(|l| l.contains(&far)), "{lines:?}");
    named_in_held(&h, x);
    for _ in 0..3 {
        tick(&h);
    }
    let held = h.slots.state.lock().unwrap().held[0].clone();
    assert_eq!(
        held.as_deref(),
        Some(line.as_str()),
        "the tick frees nothing"
    );
    let b = admitted_at_once(&h, "bo", "k1");
    assert_eq!(
        b,
        RunId(before),
        "the next run takes the counter's own number"
    );
    let out = attest(&h, x);
    assert!(
        out.contains(&format!("{x}: released its lock on your word")),
        "{out}"
    );
    assert_eq!(h.slots.state.lock().unwrap().held[0], None);
    let c = admitted_at_once(&h, "cy", "k1");
    h.runner.finish(b);
    h.runner.finish(c);
}

/// Takes on the production lock folders fail while set, leaving their folder.
static FAIL_TAKES: AtomicBool = AtomicBool::new(false);
/// The unix second the gate marker's clock reads now.
static NOW: AtomicU64 = AtomicU64::new(0);
/// The unix second the gate marker's clock reads as the marker's modified time.
static MODIFIED: AtomicU64 = AtomicU64::new(0);
/// The gate marker's modified time cannot be read while set.
static MODIFIED_UNREADABLE: AtomicBool = AtomicBool::new(false);

fn write_or_fail(path: &Path, text: &[u8]) -> io::Result<()> {
    if FAIL_TAKES.load(Ordering::SeqCst) {
        write_half_then_fail(path, text)
    } else {
        (LockOps::SYSTEM.write)(path, text)
    }
}

fn remove_dir_or_fail(dir: &Path) -> io::Result<()> {
    if FAIL_TAKES.load(Ordering::SeqCst) {
        refuse_remove_dir(dir)
    } else {
        (LockOps::SYSTEM.remove_dir)(dir)
    }
}

fn gate_now() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(NOW.load(Ordering::SeqCst))
}

fn gate_modified(_: &Path) -> io::Result<SystemTime> {
    if MODIFIED_UNREADABLE.load(Ordering::SeqCst) {
        return Err(io::Error::other("made-up stat failure"));
    }
    Ok(UNIX_EPOCH + Duration::from_secs(MODIFIED.load(Ordering::SeqCst)))
}

/// A service on the production lock folders, whose takes fail while [`FAIL_TAKES`] is set and
/// whose gate marker's age reads [`NOW`] and [`MODIFIED`], unreadable while
/// [`MODIFIED_UNREADABLE`] is set; with its lock folders in take order.
fn real_slots() -> (Harness, Vec<PathBuf>) {
    let (h, locks) = start_with(&["ada", "bo", "cy"], walk_ops(), walk_clock());
    let dirs = LOCK_DIRS.iter().map(|name| locks.join(name)).collect();
    (h, dirs)
}

/// The lock operations of [`real_slots`].
fn walk_ops() -> LockOps {
    LockOps {
        write: write_or_fail,
        remove_dir: remove_dir_or_fail,
        ..LockOps::SYSTEM
    }
}

/// The gate clock of [`real_slots`].
fn walk_clock() -> GateClock {
    GateClock {
        now: gate_now,
        modified: gate_modified,
    }
}

/// Restarts the service on new production slots over the same `locks` root, as a new process
/// builds them, so nothing the old slots kept in memory survives.
fn restart_on_new_slots(h: &mut Harness, locks: &Path) {
    let slots = LockSlots::new(&h.config, locks.to_path_buf())
        .with_probe(Probe {
            free_bytes: plenty,
            device: mounted,
        })
        .with_lock_ops(walk_ops())
        .with_gate_clock(walk_clock());
    h.other_slots = Some(Arc::new(slots) as Arc<dyn Slots>);
    h.restart();
}

fn admitting_tmp_only_folder() {
    let (mut h, dirs) = real_slots();
    h.panic_next_write(AT_LOCK_LINE);
    h.fail_next_write(FailWrite {
        into: State::Cancelled,
        lock_line: false,
        step: WriteStep::Meta,
    });
    let a = h.submit("ada", "k1");
    let end = h.wait("ada", a);
    assert!(matches!(end, Reply::End { .. }), "{end:?}");
    assert_eq!(meta(&h, a).state, State::Admitting);
    assert!(dirs[0].join(HOLDER_FILE).is_file());
    h.restart_after_crash();
    // As a take cut off before its rename leaves it: the line is in the temporary file only.
    fs::remove_file(dirs[0].join(HOLDER_FILE)).unwrap();
    fs::write(dirs[0].join(HOLDER_TEMP), "ada").unwrap();
    restart_ticking(&mut h);
    let started = start_line(&h, a);
    assert!(
        started.contains("may keep a slot its record does not name"),
        "{started}"
    );
    named_in_held(&h, a);
    let b = admitted_at_once(&h, "bo", "k1");
    assert!(
        dirs[1].join(HOLDER_FILE).is_file(),
        "bo takes the other slot"
    );
    never_by_the_tick(&h, a);
    let failed = check_failures(&h, a);
    assert_eq!(failed.len(), 1, "audited once: {failed:?}");
    let error = failed[0]["error"].as_str().unwrap_or_default();
    assert!(error.contains("stands with no holder file"), "{error}");
    let out = reconcile(&h, a);
    assert!(out.contains("refused, nothing changed"), "{out}");
    // No reconcile frees a folder with no holder file, so the attested free-lock does; the tick
    // then frees the claim.
    let name = dirs[0].file_name().unwrap().to_string_lossy().into_owned();
    let out = console(&h, &format!("free-lock {name} attest\n{name}\n"));
    assert!(
        out.contains("holds only holder.part") && out.contains(&format!("free-lock {name}: freed")),
        "{out}"
    );
    assert!(!dirs[0].exists(), "free-lock removed the folder");
    freed_by_the_tick(&h, a);
    h.runner.finish(b);
}

/// This service's `free-lock` of another run service's dead lock in slot 0, cut off by a crash
/// after heavy-run's free moved its holder file aside, beside another service's lock in slot 1:
/// the next start names no run for it; `held` gives the folder, which shows no holder file, a
/// clock and its way out; a submit queues behind both within the limit; `free-lock` at the
/// console finishes the free, its preview naming the file moved aside and its exact bytes; and the
/// queued run starts in the freed slot.
fn free_lock_cut_off() {
    let (mut h, dirs) = real_slots();
    let line = |n: u64| {
        format!(
            "{} svc=0a1b2c3d pid=99999999 token=00000000000000ab\n",
            RunId(900 + n).lock_holder("cy")
        )
    };
    let aside = "holder.freeing-00000000000000cd";
    fs::create_dir(&dirs[0]).unwrap();
    fs::write(dirs[0].join(aside), line(0)).unwrap();
    fs::create_dir(&dirs[1]).unwrap();
    fs::write(dirs[1].join(HOLDER_FILE), line(1)).unwrap();
    restart_ticking(&mut h);
    let name = dirs[0].file_name().unwrap().to_string_lossy().into_owned();
    let started = h.service.as_ref().unwrap().leftover_lines().to_vec();
    assert!(
        !started.iter().any(|line| line.contains(&name)),
        "{started:?}"
    );
    let shown = console(&h, "held\n");
    let stands = format!("{} stands with no holder file", dirs[0].display());
    let clock = shown
        .lines()
        .find(|line| line.starts_with(&stands))
        .unwrap_or_else(|| panic!("held names the folder's clock: {shown}"));
    assert!(
        clock.contains(&format!(
            "`free-lock {name} attest` at this service's console"
        )) && clock.contains("remove the lock folder"),
        "{clock}"
    );
    let a = h.submit("ada", "k1");
    assert_eq!(meta(&h, a).state, State::Queued);
    let out = console(&h, &format!("free-lock {name} attest\n{name}\n"));
    assert!(
        out.contains(&format!("holds only {aside}, as a free cut off midway"))
            && out.contains(&format!("whose bytes are {:?}", line(0)))
            && out.contains(&format!("free-lock {name}: freed")),
        "{out}"
    );
    until("the queued run's start", || h.runner.starts().contains(&a));
    assert!(
        dirs[0].join(HOLDER_FILE).is_file(),
        "the queued run takes the freed slot"
    );
    h.runner.finish(a);
    fs::remove_file(dirs[1].join(HOLDER_FILE)).unwrap();
    fs::remove_dir(&dirs[1]).unwrap();
}

fn admission_left_folder() {
    let (mut h, dirs) = real_slots();
    FAIL_TAKES.store(true, Ordering::SeqCst);
    let a = h.submit("ada", "k1");
    let end = h.wait("ada", a);
    FAIL_TAKES.store(false, Ordering::SeqCst);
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
    let recorded = meta(&h, a);
    assert_eq!(recorded.slot.as_ref(), Some(&dirs[0]), "{recorded:?}");
    assert!(recorded.lock_line.is_none(), "{recorded:?}");
    assert!(dirs[0].is_dir(), "the folder stays");
    restart_ticking(&mut h);
    let started = start_line(&h, a);
    assert!(
        started.contains(&format!(
            "and keeps slot {}; held at the console says why",
            dirs[0].display()
        )),
        "{started}"
    );
    named_in_held(&h, a);
    let b = admitted_at_once(&h, "bo", "k1");
    never_by_the_tick(&h, a);
    let out = reconcile(&h, a);
    assert!(out.contains("refused, nothing changed"), "{out}");
    // While the folder stands, the attested form names it, `free-lock` of it first, and its
    // removal by hand at a shell.
    let name = dirs[0].file_name().unwrap().to_string_lossy().into_owned();
    let out = attest(&h, a);
    let stands = format!(
        "the lock folder {} stands with no holder file",
        dirs[0].display()
    );
    let free_lock = format!(
        "`free-lock {name} attest` at this service's console frees it on your word after the \
         checks it can make; at a shell with no console, remove that folder by hand"
    );
    assert!(
        out.contains("refused, nothing changed")
            && out.contains(&stands)
            && out.contains(&free_lock),
        "{out}"
    );
    assert!(meta(&h, a).lock_released_at.is_none());
    // The attested free-lock removes the empty folder of that claim, which no reconcile frees.
    let out = console(&h, &format!("free-lock {name} attest\n{name}\n"));
    assert!(
        out.contains("holds nothing")
            && out.contains(&format!("it is the lock of the claim of run {a}"))
            && out.contains(&format!("free-lock {name}: freed")),
        "{out}"
    );
    assert!(!dirs[0].exists(), "free-lock removed the folder");
    let out = attest(&h, a);
    assert!(
        out.contains(&format!(
            "{a}: its lock no longer carried the run's line; recorded free on your word"
        )),
        "{out}"
    );
    assert!(meta(&h, a).lock_released_at.is_some());
    let c = admitted_at_once(&h, "cy", "k1");
    h.runner.finish(b);
    h.runner.finish(c);
}

fn gate_marker(past: bool) {
    /// The marker's modified time, in unix seconds.
    const MADE: u64 = 1_000_000;
    let (mut h, _) = real_slots();
    let marker = h.config.gate_marker.clone();
    let limit = h.config.gate_marker_limit_secs();
    MODIFIED.store(MADE, Ordering::SeqCst);
    let now = if past { MADE + limit } else { MADE + limit - 1 };
    NOW.store(now, Ordering::SeqCst);
    fs::write(&marker, "").unwrap();
    h.restart();
    if past {
        let a = admitted_at_once(&h, "ada", "k1");
        until("the audit line", || {
            events(&h, GATE_PAST_LIMIT_EVENT).len() == 1
        });
        until("the list's note", || {
            h.list().hold.as_deref() == Some(GATE_PAST_LIMIT)
        });
        h.runner.finish(a);
    } else {
        let a = h.submit("ada", "k1");
        wait_for_hold(&h, GATE_ON);
        assert!(h.runner.starts().is_empty(), "one second before the limit");
        NOW.store(MADE + limit, Ordering::SeqCst);
        assert_eq!(h.wait_starts(1), vec![a], "lifted at the limit");
        h.runner.finish(a);
    }
    assert!(marker.exists(), "the marker stays");
}

/// Waits until every session's list shows a hold whose text has `part`.
fn hold_reads(h: &Harness, part: &str) {
    until(part, || {
        h.list()
            .hold
            .as_deref()
            .is_some_and(|hold| hold.contains(part))
    });
}

/// The gate marker stands with an age that cannot be told: unreadable, or, when `future`, with a
/// modified time far ahead. One service first sees it so and holds admission to one second before
/// the limit from then. A restart on new slots counts from its own first sighting, so it still
/// holds at the first count's limit; it holds to one second before the limit from the restart's
/// sighting, lifts at it, and audits the lift once.
fn gate_marker_untold(future: bool) {
    /// When the first service first sees the marker, in unix seconds.
    const SEEN: u64 = 3_000_000;
    let (mut h, locks) = start_with(&["ada", "bo", "cy"], walk_ops(), walk_clock());
    let marker = h.config.gate_marker.clone();
    let limit = h.config.gate_marker_limit_secs();
    let (part, clock) = if future {
        MODIFIED.store(SEEN + 10 * limit, Ordering::SeqCst);
        (
            "modified time in the future",
            "first-seen-modified-in-future",
        )
    } else {
        MODIFIED_UNREADABLE.store(true, Ordering::SeqCst);
        ("its age cannot be read", "first-seen-age-unreadable")
    };
    NOW.store(SEEN, Ordering::SeqCst);
    fs::write(&marker, "").unwrap();
    hold_reads(&h, part);
    NOW.store(SEEN + limit - 1, Ordering::SeqCst);
    hold_reads(&h, part);
    let seen = SEEN + limit - 1;
    restart_on_new_slots(&mut h, &locks);
    let a = h.submit("ada", "k1");
    hold_reads(&h, part);
    NOW.store(SEEN + limit, Ordering::SeqCst);
    hold_reads(&h, part);
    NOW.store(seen + limit - 1, Ordering::SeqCst);
    hold_reads(&h, part);
    assert!(
        h.runner.starts().is_empty(),
        "one second before the limit from the restart's first sighting"
    );
    NOW.store(seen + limit, Ordering::SeqCst);
    assert_eq!(h.wait_starts(1), vec![a], "lifted at the limit");
    until("the list's note", || {
        h.list().hold.as_deref() == Some(GATE_PAST_LIMIT)
    });
    until("the audit line", || {
        !events(&h, GATE_PAST_LIMIT_EVENT).is_empty()
    });
    let past = events(&h, GATE_PAST_LIMIT_EVENT);
    assert!(
        past.len() == 1 && past[0]["clock"] == clock && past[0]["since"] == seen,
        "{past:?}"
    );
    MODIFIED_UNREADABLE.store(false, Ordering::SeqCst);
    h.runner.finish(a);
    assert!(marker.exists(), "the marker stays");
}

fn job_walk(job: Job, form: JobForm) {
    match job {
        Job::Pending => job_pending(form),
        Job::Admitting => job_admitting(form),
        Job::AdmittingOperatorLeft => job_admitting_operator_left(form),
        Job::LiveGroupRecorded => job_live_group_recorded(form),
        Job::LiveGroupUnrecorded => job_live_group_unrecorded(form),
        Job::LivePastMaxSecs => job_live_past_max_secs(form),
        Job::HeldMarker => job_held_marker(form),
        Job::HeldOutputOpen => job_held_output_open(form),
        Job::HeldJobGone => job_held_job_gone(form),
    }
}

/// The operator job tests' harness with its job running `argv`, with its marker, in `form`, as
/// `edit` changes it further.
fn job_harness(
    argv: impl FnOnce(&Path) -> Vec<String>,
    form: JobForm,
    edit: impl FnOnce(&Path, &mut OperatorJob),
) -> Harness {
    harness_job(argv, true, |root, job| {
        job.beside = form == JobForm::Beside;
        job.held_limit_secs = JOB_HELD_LIMIT_SECS;
        edit(root, job);
    })
}

/// The walks' `held_limit_secs`, unlike [`DEFAULT_HELD_LIMIT_SECS`], so a hold that reads it
/// shows which one it took.
const JOB_HELD_LIMIT_SECS: u64 = 1800;

/// The kept hold a restart left for job `id`: the start line names it with its way out, the audit
/// line and the hold have its form, its limit is `limit_secs` from a start no earlier than
/// `since_from` and no later than now, and its limit on ordinary admission is driven on the
/// unix-second seam: as held as its form holds one second before the limit, lifted at it. An
/// ordinary run then starts at once; returns it.
fn kept_hold_bounded(
    h: &Harness,
    id: RunId,
    beside: bool,
    marker_stands: bool,
    limit_secs: u64,
    since_from: u64,
) -> RunId {
    let lines = h.service.as_ref().unwrap().leftover_lines();
    let line = lines
        .iter()
        .find(|line| line.contains("a restart kept an operator job's hold"))
        .unwrap_or_else(|| panic!("no start line names the kept hold: {lines:?}"));
    let way = if marker_stands {
        "remove its marker".to_string()
    } else {
        format!("clear-job {id} attest")
    };
    assert!(line.contains(&way), "{line}");
    let word = if beside { "beside" } else { "strict" };
    let leftover = events(h, "operator-job-leftover");
    assert!(
        leftover.iter().any(|entry| entry["id"] == id.to_string()
            && entry["held"] == true
            && entry["form"] == word),
        "{leftover:?}"
    );
    assert_eq!(active(h).unwrap().form.word(), word);
    let held = kept_hold(h);
    assert_eq!(held.limit_secs, limit_secs, "{held:?}");
    assert!(
        since_from <= held.since && held.since <= unix_now(),
        "{since_from}: {held:?}"
    );
    let limit = held.since + held.limit_secs;
    let before = match (beside, marker_stands) {
        (false, _) => Some(JOB_RUNS),
        (true, true) => Some(JOB_MARKER_HOLDS),
        (true, false) => None,
    };
    assert_eq!(hold_at(h, limit - 1).as_deref(), before);
    assert_eq!(hold_at(h, limit), None);
    admitted_at_once(h, "ada", "k1")
}

fn job_pending(form: JobForm) {
    let beside = form == JobForm::Beside;
    // A strict job waits on a live run; a beside one on a floor that never holds.
    let mut h = job_harness(exits_3, form, |root, job| {
        if beside {
            job.floor_volume = Some(root.to_path_buf());
            job.floor_gib = Some(u64::MAX);
        }
    });
    if !beside {
        let run = h.submit("ada", "k1");
        assert_eq!(h.wait_starts(1), vec![run]);
    }
    let job = accepted(&h, "k1");
    assert!(job_waits(&h));
    h.restart_after_crash();
    assert!(!job_holds(&h));
    let recorded = meta(&h, job);
    assert_eq!(recorded.state, State::Cancelled);
    assert_eq!(recorded.reason.as_deref(), Some(RESTARTED));
    assert!(!recorded.lock_open(), "{recorded:?}");
    assert!(events(&h, "operator-job-leftover").is_empty());
    let b = admitted_at_once(&h, "bo", "k1");
    h.runner.finish(b);
}

fn job_admitting(form: JobForm) {
    let mut h = job_harness(exits_3, form, |_, _| {});
    let job = job_run_marked_in(&h, ORCH, &[State::Admitting], form == JobForm::Beside);
    h.restart();
    // It started no program, so the restart itself frees it.
    assert!(!job_holds(&h));
    assert!(meta(&h, job).lock_released_at.is_some());
    let leftover = events(&h, "operator-job-leftover");
    assert!(
        leftover.iter().any(|line| line["id"] == job.to_string()
            && line["freed"] == true
            && line["held"] == false),
        "{leftover:?}"
    );
    let lines = h.service.as_ref().unwrap().leftover_lines();
    assert!(lines.is_empty(), "{lines:?}");
    let b = admitted_at_once(&h, "bo", "k1");
    h.runner.finish(b);
}

/// The job's run left admitting, as the service writes it, and its operator gone before the
/// restart. Its record marks it a job's, so the restart frees it as it frees one whose operator
/// stayed, and no strict job waits on it.
fn job_admitting_operator_left(form: JobForm) {
    let mut h = job_harness(exits_3, form, |_, _| {});
    let job = job_run_marked_in(&h, ORCH, &[State::Admitting], form == JobForm::Beside);
    h.config.operators.remove(ORCH);
    h.restart();
    assert!(!job_holds(&h));
    let recorded = meta(&h, job);
    assert!(recorded.job, "{recorded:?}");
    assert!(recorded.lock_released_at.is_some(), "{recorded:?}");
    let leftover = events(&h, "operator-job-leftover");
    assert!(
        leftover.iter().any(|line| line["id"] == job.to_string()
            && line["freed"] == true
            && line["held"] == false
            && line["operator_listed"] == false),
        "{leftover:?}"
    );
    no_start_line(&h, job);
    let b = admitted_at_once(&h, "bo", "k1");
    h.runner.finish(b);
}

fn job_live_group_recorded(form: JobForm) {
    let mut h = job_harness(gated, form, |_, _| {});
    let made = unix_now();
    let job = restarted_while_it_runs(&mut h);
    let pgid = meta(&h, job).pgid.unwrap();
    assert_eq!(kept_hold(&h).group, Group::Empty(pgid));
    let beside = form == JobForm::Beside;
    let run = kept_hold_bounded(&h, job, beside, false, JOB_HELD_LIMIT_SECS, made);
    // Its group's end frees it by itself.
    fs::write(root(&h).join("go"), "").unwrap();
    until("the hold's lift", || !job_holds(&h));
    assert!(meta(&h, job).lock_released_at.is_some());
    h.runner.finish(run);
}

fn job_live_group_unrecorded(form: JobForm) {
    let mut h = job_harness(exits_3, form, |_, _| {});
    let made = unix_now();
    let beside = form == JobForm::Beside;
    // As the service writes it: the spawning write marks a beside job's start.
    let job = job_run_left_in(&h, &[State::Admitting, State::Spawning], beside);
    h.restart();
    until("the job's hold", || job_holds(&h));
    assert_eq!(kept_hold(&h).group, Group::Unknown);
    let run = kept_hold_bounded(&h, job, beside, false, JOB_HELD_LIMIT_SECS, made);
    let out = console(&h, &format!("clear-job {job} attest\n{job}\n"));
    assert!(out.contains("cleared on your word"), "{out}");
    assert!(!job_holds(&h));
    h.runner.finish(run);
}

fn job_live_past_max_secs(form: JobForm) {
    const MAX_SECS: u64 = 600;
    let mut h = job_harness(gated, form, |_, job| job.max_secs = Some(MAX_SECS));
    let (job, _) = start_job(&h, "k1");
    until("the job's start record", || {
        let recorded = meta(&h, job);
        recorded.pgid.is_some() && recorded.started_at.is_some()
    });
    // Its record says it started long enough ago to be past its max_secs now.
    let started = unix_now() - MAX_SECS - 100;
    let mut record = meta(&h, job);
    record.started_at = Some(started);
    let service = h.service.as_ref().unwrap();
    service.shared.lock().store.plant_meta(&record).unwrap();
    h.restart();
    until("the job's hold", || job_holds(&h));
    assert_eq!(kept_hold(&h).since, started + MAX_SECS);
    let beside = form == JobForm::Beside;
    let since = started + MAX_SECS;
    let run = kept_hold_bounded(&h, job, beside, false, JOB_HELD_LIMIT_SECS, since);
    fs::write(root(&h).join("go"), "").unwrap();
    until("the hold's lift", || !job_holds(&h));
    h.runner.finish(run);
}

/// Starts the job and waits for its end, which keeps its hold.
fn job_ended_held(h: &Harness) -> RunId {
    let (job, _) = start_job(h, "k1");
    let end = h.wait(ORCH, job);
    assert!(matches!(end, Reply::End { .. }), "{end:?}");
    assert!(meta(h, job).held.is_some(), "the job's end keeps its hold");
    job
}

fn job_held_marker(form: JobForm) {
    let mut h = job_harness(leaves_its_marker, form, |_, _| {});
    let made = unix_now();
    let job = job_ended_held(&h);
    thread_ended(&h);
    let marker = root(&h).join("job-marker");
    h.restart();
    let beside = form == JobForm::Beside;
    let run = kept_hold_bounded(&h, job, beside, true, JOB_HELD_LIMIT_SECS, made);
    // The marker's removal frees it by itself.
    fs::remove_file(&marker).unwrap();
    until("the hold's lift", || !job_holds(&h));
    assert!(meta(&h, job).lock_released_at.is_some());
    h.runner.finish(run);
}

fn job_held_output_open(form: JobForm) {
    let mut h = job_harness(leaves_its_output_open, form, |_, _| {});
    let made = unix_now();
    let job = job_ended_held(&h);
    h.restart();
    let held = kept_hold(&h);
    assert!(!held.output_open, "{held:?}");
    assert!(matches!(held.group, Group::Empty(_)), "{held:?}");
    let beside = form == JobForm::Beside;
    let run = kept_hold_bounded(&h, job, beside, false, JOB_HELD_LIMIT_SECS, made);
    // The output's holder is in the job's group, so its end frees the hold by itself.
    fs::write(root(&h).join("go"), "").unwrap();
    until("the hold's lift", || !job_holds(&h));
    assert!(meta(&h, job).lock_released_at.is_some());
    h.runner.finish(run);
}

fn job_held_job_gone(form: JobForm) {
    let mut h = job_harness(leaves_its_marker, form, |_, _| {});
    let made = unix_now();
    let job = job_ended_held(&h);
    thread_ended(&h);
    h.config.operator_jobs.clear();
    h.restart();
    let held = kept_hold(&h);
    assert!(held.marker_unknown, "{held:?}");
    // With its job gone, the default limit holds, and it holds strictly in either form.
    let run = kept_hold_bounded(&h, job, false, false, DEFAULT_HELD_LIMIT_SECS, made);
    let out = console(&h, &format!("clear-job {job} attest\n{job}\n"));
    assert!(out.contains("cleared on your word"), "{out}");
    assert!(!job_holds(&h));
    h.runner.finish(run);
}

#[test]
fn reconcile_attest_of_a_job_held_past_its_end_whose_record_does_not_parse_is_left_to_clear_job() {
    for form in [JobForm::Strict, JobForm::Beside] {
        let h = job_harness(leaves_its_marker, form, |_, _| {});
        let job = job_ended_held(&h);
        thread_ended(&h);
        assert!(job_holds(&h), "{form:?}: its marker keeps the hold");
        let path = record_path(&h, job);
        let good = fs::read(&path).unwrap();
        spoil_record(&h, job);

        // Its record does not parse and no claim of it is in memory, but the job held in memory
        // names it: its clear-job owns that hold, so the attested reconcile frees nothing.
        let out = console(&h, &format!("reconcile {job} attest\n{job}\n"));
        assert!(
            out.contains(&format!("{job}: refused, nothing changed: "))
                && out.contains(&format!(
                    "; it is the operator job that holds admission, so clear-job {job} owns its \
                     hold"
                )),
            "{form:?}: {out}"
        );
        assert!(
            h.slots.state.lock().unwrap().releases.is_empty(),
            "{form:?}: nothing is released"
        );
        let outcomes: Vec<Value> = events(&h, "reconcile-outcome")
            .into_iter()
            .filter(|row| row["id"] == job.to_string())
            .map(|row| row["outcome"].clone())
            .collect();
        assert_eq!(outcomes, [json!("refused")], "{form:?}");
        assert!(job_holds(&h), "{form:?}: the hold still stands");
        assert_eq!(
            active(&h).map(|active| active.id),
            Some(job),
            "{form:?}: the job held in memory is the same"
        );

        // Its record put back, the marker's removal frees the hold by itself.
        fs::write(&path, good).unwrap();
        fs::remove_file(root(&h).join("job-marker")).unwrap();
        until("the hold's lift", || !job_holds(&h));
        assert!(meta(&h, job).lock_released_at.is_some(), "{form:?}");
    }
}

#[test]
fn a_lock_folder_with_only_the_takes_temporary_file_is_found_by_the_real_find_in_as_unknown() {
    let h = Harness::unstarted(&["ada"]);
    let locks = root(&h).join("locks");
    fs::create_dir(&locks).unwrap();
    let slots = LockSlots::new(&h.config, locks).with_probe(Probe {
        free_bytes: plenty,
        device: mounted,
    });
    let dirs = slots.dirs();
    fs::create_dir(&dirs[0]).unwrap();
    fs::write(dirs[0].join(HOLDER_TEMP), "ada").unwrap();
    let owns = |line: &str| heavy_run::is_holder_line_of(line, "ada run=r1");
    // No lock carries the line, and one folder cannot be told: an admitting run whose lock went
    // by hand is refused its free while that folder stands.
    let err = slots.find_in(&dirs, &owns).unwrap_err();
    let unknown = format!(
        "the lock folder {} stands with no holder file",
        dirs[0].display()
    );
    assert!(err.contains(&unknown), "{err}");
    // A line in a later folder is still found.
    let line = "ada run=r1 pid=1 token=0000000000000001\n";
    fs::create_dir(&dirs[1]).unwrap();
    fs::write(dirs[1].join(HOLDER_FILE), line).unwrap();
    assert_eq!(
        slots.find_in(&dirs, &owns).unwrap(),
        Some((dirs[1].clone(), line.to_string()))
    );
}
