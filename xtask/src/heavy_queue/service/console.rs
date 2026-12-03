//! The operator console of a running service: local reconciliation of held slot claims, the stop
//! and the clear of an operator job, and the service's own stop, by drain or by force
//! (`super::quit`).
//!
//! It reads commands from the serving process's own input, and only when that input is a
//! terminal. A redirected or null input turns the console off, with one audit line, so no script or
//! pipe drives it. An operator the config's `[operators]` names reaches the same commands over the
//! socket (`super::operator_act`), through the same functions and the same checks; its reason and
//! its credential stand in for typing the run id again, and its intent line says who asked.
//!
//! `held` says first when every slot is lost, naming the runs that hold them, or, when ended
//! runs claim every slot and the tick frees some of them by itself, which runs it waits for. It
//! lists every ended run whose slot lock is still held: why, its recorded proof, and whether a
//! reconcile may free it; for a run a restart found live, also its recorded pid and
//! group, whether the group lists empty now, whether a process holds its output file now, and
//! which command would free it; for a run kept for `no-eof`, also whether a process holds its
//! output file now and whether its held pipe reads end of file now, and who the runner's one
//! reading found holding its output file at its end (pid and program name), or why it was not
//! read; for a run kept for its group, whether a process holds its output file now. For each of
//! these it says whether a process keeps the run's hold file locked now, and, for a claim that
//! waits on such a process, that the scheduler frees it once that process ends, the hold file's
//! path and the waiting limit. It names each slot lock that is another holder's (a line with
//! another run service's id, or one with no id that names a run number this store never gave
//! out): its folder, the run and
//! holder its line names, its service id when it has one, that it counts as busy only, and its
//! way out if that holder is a run service that no longer runs: `free-lock` below, or its
//! removal by hand at a shell with no console.
//! `reconcile <run id>` asks for the run id again. Typing it confirms the operator's intent; it
//! proves nothing about the run. A reconcile frees the lock of a run that ended under this service
//! only on proof the service recorded when it learned it: the runner was never invoked (the
//! admission failed first), the runner was invoked but its spawn was not attempted (its dispatch
//! check failed), or the runner affirmed the run's end with no work remaining but the release or
//! its record failed. The run's recorded lock line names the exact lock. Only a lock that still
//! carries that line is freed; a lock whose line is already gone is recorded free; a replacement
//! lock is never touched, and no process is ever signalled. Every other held claim of such a run
//! (an unknown claim, an uncertain end, proof that contradicts the record) is refused with its
//! exact reason and changes nothing; for a claim with no proof at all, that reason names the
//! attested form below. A reconcile has no force. A reconcile cut off between freeing the
//! lock and recording it is finished by the next one, which finds the line gone. Every attempt
//! audits its intent, its evidence and its outcome.
//!
//! A run a restart found live keeps its slot, since its child may still work. A reconcile frees it,
//! read at the moment of the command, once the child its record names (pid, process group and start
//! time) is gone: its group lists empty, no process has that pid with that start time, no process
//! holds the run's output file, and no open copy of its hold file holds a lock. A run started with
//! no hold file keeps the output's proof alone. A pid with another start time is another process.
//! The service took a shared lock on the output file's open before the spawn, and the child's
//! stdout carries it into every process that inherits it, so the lock outlives a restart: a process
//! that left the group but keeps that stdout is seen, and the plain form refuses while it lives.
//! The child also inherits a shared lock on the run's hold file on a descriptor above the ones a
//! shell redirects, so a process that left the group and closed its stdout is seen while it keeps
//! that descriptor. A run whose spawn was never recorded, or whose group number the kernel gave to
//! new processes, is freed only by `reconcile <run id> attest`, on the operator's word, audited as
//! attested. That form takes the readings the attested form of an ended run takes below and refuses
//! on the same grounds: while a process has the recorded pid with its recorded start time, while
//! the recorded group lists members whose leader is not a new process, or while either cannot be
//! read. It does not refuse on a held output or hold file, since it exists to pass those probes
//! once the operator checked by hand. A run a restart found admitting started nothing, since only
//! the spawning write comes before a start, so a reconcile frees it on that proof; when its record
//! names no lock line, the slot locks are searched for a line in its holder form, and a search that
//! cannot read every lock refuses. A recorded lock line not in the run's holder form is refused.
//! Nothing is ever signalled.
//!
//! A run that ended with its slot kept because its group still had members (`group-live`),
//! because a cancel left it so (`cancelled`), or both (`cancelled; group-live`), with its pid,
//! group and start time recorded, is freed by a reconcile on its group's proof: its group lists
//! empty, no process has that pid with that start time, no process holds its output file and no
//! open copy of its hold file holds a lock. A run started with no hold file is freed only by
//! `reconcile <run id> attest`, since a process that left its group is not seen then. When
//! its leader's pid has another start time while the group lists members, the kernel gave the
//! group's number to a new process: the plain form refuses and names `reconcile <run id> attest`,
//! which frees it on the operator's word as below. While the leader lives with its start time, or
//! its pid cannot be read, both forms refuse.
//!
//! A run that ended with its slot kept because its output stayed open after its child was reaped
//! (`no-eof`, alone or after `cancelled; `), with its pid, group, start time, slot and lock line
//! recorded, is freed by a reconcile on the proof that was missing at its end: no process has that
//! pid with that start time, its group lists empty, no process holds its output file, which its
//! identity file shows is the child's, no open copy of its hold file holds a lock, and, while this
//! service keeps the read end of the run's held pipe, that pipe reads end of file. The output's
//! lock outlives the run's end as it outlives a restart, so the probe sees a process outside the
//! group that keeps the child's stdout or stderr. A process that closed both but keeps the held
//! pipe is seen by the pipe: the runner hands its read end to this service at the run's end, and
//! the service keeps it while the claim stands. Each reading that fails refuses with the words a
//! run a restart found live gets, and `reconcile <run id> attest` frees it on the operator's word.
//! When this service keeps no read end of that pipe (the run's watch failed at its end, or the
//! service started again since), the hold file stands in for it: every copy of the child's hold
//! descriptor keeps its lock, wherever it went, so its probe sees what the pipe would. A free on
//! the hold file is audited as `held-file-free`. A run started with no hold file then has nothing
//! to stand in: the plain form always refuses and names `reconcile <run id> attest`, which frees it
//! on the operator's word once they checked by hand.
//!
//! The scheduler frees the runs these plain proofs cover on its own, on each tick, through the
//! same check and the same free (`super::leftovers`). `held` says, while it does, whether the
//! tick frees a run or only a command here does.
//!
//! Any other ended run kept with no proof that its work ended (an uncertain end or start, a
//! dropped completion, a failed admission whose take may have left a lock) is never freed by the
//! tick or the plain form: a gone or reused pid, an empty group scan or a matching lock line does
//! not show that its work ended. `reconcile <run id> attest` frees it on the operator's word,
//! audited as attested with the held reason it overrides and the readings taken. The word stands in
//! only for the missing proof: the form refuses while a process has the recorded pid with its
//! recorded start time, or while the recorded group lists members, since a kill by hand comes
//! first. A group whose leader was the run's child, and whose leader's pid now has another start
//! time, is the new process's group: the kernel gives no new process a pid that still numbers a
//! live group, so the run's group ended, and the members listed now are not the run's. A pid that
//! cannot be read, or a group that cannot be read whole, still refuses. It releases only a lock
//! that still carries the run's recorded line. When the record names no line, the slot locks are
//! searched for one in the run's holder form, and none found frees only the record; a lock folder
//! with no holder file stops the search, and the refusal names `free-lock` of that folder, or its
//! removal by hand at a shell; once it is gone the same command frees the record. An operator
//! job's run is not freed here, since `clear-job` owns its hold.
//!
//! An operator job ([`crate::heavy_queue::operator_job`]) holds admission with no slot, so
//! `held` lists it first, with its form, and two commands reach it, each confirmed by typing the
//! run id again and audited in three lines. `stop-job <run id>` sends a job this service runs its
//! one SIGTERM.
//! `clear-job <run id>` lifts a kept hold once its evidence is in. `clear-job <run id> attest`
//! lifts it on the operator's word, for a hold no evidence can lift: a group never recorded, or
//! one whose number the kernel gave to new processes. Both clears refuse while this service's
//! thread for the job lives or the job's marker stands, and neither removes a file or sends a
//! signal. Either form cancels a job that waits to start, since nothing of it started.
//!
//! # A run whose record does not parse
//!
//! A run whose record was gone or could not be read when its end kept its slot is held in memory
//! while this service runs ([`Inner::unparsed_kept`]): its slot, its exact lock line, its child
//! and its held reason. It stays there if its record is repaired by hand, since a record that
//! holds no end the service recorded is not evidence. Both forms of `reconcile <run id>` read
//! that claim with the proofs and the refusals a readable record with the same held reason gets,
//! and free the slot by that exact line. With nothing in memory (after a restart), the plain form
//! refuses, and `reconcile <run id> attest` frees a run the store sets aside on the operator's
//! word: only the slot whose lock line names that run, found by a search of the slot locks. It
//! reads the child and group the run's newest `spawned` audit line under the lock's holder and
//! this store's epoch names, as a readable record's attested form reads its own, and refuses while
//! they live; with no spawn line read, the word stands alone, as for a readable record with no
//! spawn recorded, and the console says so before it asks for the id again and in its answer. A
//! spawn line that names no holder, or another epoch or none, is read the same way, but it cannot
//! be tied to the run, so the console says that too, at both points. It refuses while the audit
//! cannot be read whole for a line that may be the run's, when that line's run ended here with its
//! slot released after it, while the locks cannot be searched whole, when no lock names the run,
//! when more than one does, and when the one lock that names it is held under another holder than
//! the run's owner. Its intent, evidence and outcome lines say the record does not parse, and the
//! record stays set aside: a person repairs or removes it by hand to clear it, with no restart.
//! While this service still runs the run, both forms refuse: its end decides its slot. Every other
//! act on a set-aside run refuses, since its state is unknown.
//!
//! A slot lock whose holder line names a run of this service that has no record, with nothing of
//! it held in memory, is a claim whose record a person removed by hand. `held` and the start line
//! name it, and the claims count it as lost while the line stands. The plain form refuses and names
//! `reconcile <run id> attest`, which frees that lock by its exact line on the operator's word,
//! with the same intent, evidence (its record "is gone") and outcome lines. It refuses while this
//! service still runs the run, while not every lock reads, and when more than one lock names the
//! run, since nothing but that line shows the claim. With no lock naming it, there is no such run.
//! A lock whose line carries another service's id is that service's, whatever its number: the
//! attested form refuses it and says it carries another service's id. A lock whose line carries
//! this service's own id is its own whatever its number, and one with no id is its own only below
//! the counter, as `super::lost_slots` says. A run's recorded lock line is its own take's bytes,
//! so its check asks only for the run's holder form, whatever service id it carries: a run
//! recorded before the service id was replaced keeps its way out.
//!
//! # The attested stop of a run or job a restart left
//!
//! A run or an operator job's run that a restart found spawning or running may still have
//! processes, and this service is not their parent, so `stop-run` and `stop-job` cannot reach
//! them. `stop-run <run id> attest` and `stop-job <run id> attest`, each confirmed by typing the
//! run id again, send its recorded group one SIGTERM on the operator's word. They need a recorded
//! spawn: a pid, the group that pid leads, and its start time. Right before the signal the form
//! reads the start time the recorded pid has now. Only when it equals the recorded one is that
//! process the one the service started, and while it lives its group number cannot be another
//! group's, so the SIGTERM goes to the group at once, with nothing between the reading and the
//! send. A leader that is gone or has another start time leaves no proof that the members listed
//! now are the run's, so nothing is sent: only a check by hand can stop them, and `reconcile <run
//! id> attest` or `clear-job <run id> attest` frees the slot or lifts the hold once they are gone.
//! A reading that fails sends nothing either. A run or job this service still runs is refused
//! with the plain stop's name, since that one has the full proof and the SIGKILL. A queued or
//! ended run, and a record with no spawn, are refused too. The SIGTERM goes once per run while this
//! service runs: the same act again sends nothing, and after another restart it may be sent again.
//! No SIGKILL ever follows from this form, and it frees nothing: the scheduler's tick frees the
//! slot, or lifts the hold, once the group has ended; a playwright, knip or vitest run's slot only
//! `reconcile <run id> attest` frees. Each attempt writes an intent line and a
//! result line with the readings, whether the SIGTERM was sent and why. A run whose record does
//! not parse is refused, as every act but the reconcile above refuses it: its state is unknown.
//!
//! # Freeing a lock folder this service cannot end
//!
//! `free-lock <lock folder name> attest` frees one lock folder on the operator's word, keyed by
//! the folder's name among the names the slots count as busy, never by a run number, which
//! another store may also have given out. It is the way out of a folder no run or claim of this
//! service holds: another run service's lock whose service no longer runs, a line with no id this
//! store does not own, or a folder a take or a free left half made. Its preview shows the folder,
//! the exact bytes of its one file, that file's modified time, its clock as `held` gives it, and
//! every check's reading, then it asks for the folder name again. Typing it confirms the
//! operator's intent; it proves nothing about the holder.
//!
//! It refuses a name the slots do not count, a folder gone, the folder of a live run of this
//! service, and a holder file of a claim it keeps, counted or not, whose `reconcile <run id>` is
//! its way out ([`super::lost_slots`] sorts every standing folder into those classes). A claim's
//! folder with no holder file is freed on the word, since no reconcile frees it and no run of this
//! service works under it: a run starts only once its holder file stands, and a take runs under
//! the service's lock the checks hold. A half-made file's text is classed as a line too, so the
//! preview names the claim it belongs to. A folder whose writer no line names may be another
//! process's take in progress, and the preview says so. It refuses one
//! of heavy-run's own lock folders that heavy-run's rule reads live, and a folder whose line names
//! a process, by its last `pid=` word, that started no later than the file's modified time: the
//! line's writer may still run, while a reused pid starts later. It reads exactly these shapes: the
//! holder file alone; `holder.part` alone, a take cut off after it opened that file;
//! `holder.freeing-<token>` alone, a free cut off midway, by this console's own free too; and an
//! empty folder, a take cut off between making the folder and opening its file. Any other
//! content is refused with a list of what is there. Every pid and time is read on this host only:
//! the service assumes that only this host uses its lock root, and the preview says so.
//!
//! The confirmed free runs every check again under the service's lock, refuses a folder whose
//! bytes, time or folder id changed since the preview, and frees by the folder id the preview
//! read: a holder file through heavy-run's own free, which moves it aside and compares it again,
//! and a half-made folder's file only while it reads the previewed bytes, then the folder only
//! while it is empty. A folder is never renamed aside, so a folder made again in its place is
//! never removed. Each attempt audits its intent, its evidence and its outcome; a preview that
//! refuses audits the same three lines.
//!
//! LIMIT: [`ATTESTED_STOP_LIMIT`].

use std::io::{BufRead, IsTerminal};

use super::lost_slots::FolderClass;
use super::*;
use crate::heavy_queue::command_runner::{Boundary, KeptPipe};
use crate::heavy_queue::fixture_runner as fixture;
use crate::heavy_queue::operator_job::{self, StopBy};
use crate::heavy_queue::store::Mine;

const HELP: &str = "commands: held | reconcile <run id> [attest] | stop-run <run id> attest | \
                    stop-pid <run id> <pid> attest | \
                    stop-job <run id> [attest] | clear-job <run id> [attest] | \
                    free-lock <lock folder name> attest | help | \
                    quit (drain: admit nothing new, let started runs end, then stop) | \
                    quit force (stop every started run now, then stop)";
/// Why a run's slot shows as held when its record gives no reason of its own.
const NOT_RECORDED_FREE: &str = "its lock is not recorded free";
/// The reason the audit gives an attested free of a run with no record that can be read when no
/// spawn line of it reads, so the operator's word stands alone.
const NO_SPAWN_LINE: &str = "no-spawn-line";
/// The reason the audit gives an attested free whose only spawn line names no holder, or names its
/// holder and another epoch or none: its checks passed, but the line cannot be tied to this run.
const UNMATCHED_SPAWN_LINE: &str = "unmatched-spawn-line";
/// What the console says of that case, before it frees and in its answer.
const NO_PROCESS_READ: &str =
    "no spawn line of it can be read, so none of its processes can be checked";
/// What the console says of a free whose reason is [`UNMATCHED_SPAWN_LINE`], before it frees and
/// in its answer: its checks passed, but on a line that may be another run's.
const UNTIED_SPAWN_LINE: &str = "its processes were checked on a spawn line that cannot be tied \
                                 to this run by holder and epoch, so the checks may be of another \
                                 run";
/// The most of an unparsable run id the audit keeps, so one long input line cannot bloat it.
const INPUT_KEPT: usize = 64;
/// Why a plain reconcile of a run a restart found live, or of one kept for `no-eof` or for its
/// group, refuses when its group is gone but its output file is still held.
pub(super) const OUTPUT_HELD: &str = "a process outside the run's group still holds its output \
                                      file, so some of its work may still run";
/// Why a plain reconcile of a run kept for `no-eof` refuses while its held pipe is still open.
pub(super) const PIPE_HELD: &str = "a process outside the run's group still keeps the run's held \
                                    pipe open, so some of its work may still run";
/// Why neither the tick nor a plain reconcile ever frees a run kept for `no-eof` whose held pipe
/// this service keeps no read end of and that was started with no hold file to stand in for it.
pub(super) const PIPE_GONE: &str = "end of file on the run's held pipe can no longer be read by \
                                    this service (its watch failed at the run's end, or the \
                                    service started again since), and the run was started with \
                                    no hold file, so a process that keeps that pipe is not seen";
/// Why neither the tick nor a plain reconcile ever frees a run kept for its group that was started
/// with no hold file.
pub(super) const NO_HOLD_FILE: &str = "the run was started with no hold file, so a process that \
                                       left its group and still runs is not seen";
/// Why a plain reconcile refuses while a process keeps a lock on the run's hold file.
pub(super) const HOLD_HELD: &str = "a process outside the run's group still keeps the run's hold \
                                    file locked, so some of its work may still run; the \
                                    scheduler frees the slot by itself once that process ends";
/// What the audit says of a lock freed on the operator's word.
const ATTESTED: &str =
    "the operator attested that no process of the run remains; this is not evidence";
/// Why a reconcile refuses a recorded lock line that is not in the run's holder form.
const NOT_HOLDER_LINE: &str = "the recorded lock line is not this run's holder line, so it may be \
                               another run's lock; no command here frees it; check the slot locks \
                               by hand";
/// What an attested reconcile of an ended or restart-left run says must come before it while a
/// process of the run may still run.
const KILL_FIRST: &str =
    "the run has ended here, so stop-run no longer reaches it: a kill by hand comes first";
/// Why a reconcile of an ended run whose record names a lock line but no slot refuses.
const LINE_NO_SLOT: &str = "the run's record names a lock line but no slot, so its lock cannot be \
                            told from a replacement; no command here frees it; check the slot \
                            locks by hand";

/// Whether `input` is a terminal. The console reads only a terminal, so a redirected or null
/// input never drives it.
pub fn input_is_terminal(input: &impl IsTerminal) -> bool {
    input.is_terminal()
}

/// Who asks for a command: the operator at this console, an operator's act over the socket, a
/// lane's `stop` of its own run, or the service itself at the config's `leftover_stop_secs`.
#[derive(Clone, Copy)]
pub(super) enum Actor<'a> {
    Console,
    Operator(&'a Asker<'a>),
    /// A lane's agent, by its checkout; its `holder` is the lane's folder name.
    Lane(&'a Asker<'a>),
    /// The scheduler's tick, past `leftover_stop_secs`.
    Tick,
}

/// An operator who acts over the socket, as an intent audit line names it.
pub(super) struct Asker<'a> {
    pub(super) holder: &'a str,
    pub(super) session: &'a str,
    /// The whole reason the operator gave.
    pub(super) reason: &'a str,
    pub(super) peer_uid: u32,
    pub(super) peer_pid: Option<i32>,
}

impl Actor<'_> {
    /// What an audit line's `by` says.
    pub(super) fn by(&self) -> String {
        match self {
            Actor::Console => "console".to_string(),
            Actor::Operator(asker) => format!("operator:{}", asker.holder),
            Actor::Lane(asker) => format!("lane:{}", asker.holder),
            Actor::Tick => "service:leftover_stop_secs".to_string(),
        }
    }

    /// The stop a `stop-job` sends for this actor.
    pub(super) fn stop_by(&self) -> StopBy {
        match self {
            Actor::Console | Actor::Tick => StopBy::Console,
            Actor::Operator(_) | Actor::Lane(_) => StopBy::Operator,
        }
    }

    /// The reason a job that waits to start ends with when this actor clears it.
    pub(super) fn job_cleared(&self) -> &'static str {
        match self {
            Actor::Console | Actor::Tick => operator_job::JOB_CLEARED,
            Actor::Operator(_) | Actor::Lane(_) => operator_job::JOB_CLEARED_BY_OPERATOR,
        }
    }

    /// An intent line's `fields` with who asked: `by`, and for an operator its whole reason, its
    /// session and its peer.
    pub(super) fn intent(&self, fields: Value) -> Value {
        let by = json!({ "by": self.by() });
        let who = match self {
            Actor::Console | Actor::Tick => by,
            Actor::Operator(asker) | Actor::Lane(asker) => with(
                &by,
                json!({
                    "reason": asker.reason,
                    "session": asker.session,
                    "peer_uid": asker.peer_uid,
                    "peer_pid": asker.peer_pid,
                }),
            ),
        };
        with(&fields, who)
    }
}

/// What one reconcile came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Reconciled {
    /// The run's lock is free: released by this reconcile (`freed_now`), or found already
    /// without the run's line; `attested` when on the operator's word; `recorded` when its
    /// record was written free, never for a run with no record that can be read; `unchecked`
    /// when no spawn line of the run could be read, so no process of it was checked; `untied`
    /// when its processes were checked on a spawn line that cannot be tied to the run.
    Released {
        freed_now: bool,
        attested: bool,
        recorded: bool,
        unchecked: bool,
        untied: bool,
    },
    /// The lock was already recorded free; nothing changed.
    AlreadyReleased,
    /// Nothing changed, with why.
    Refused(String),
    /// A step failed part way, with what happened; `released` when the lock was released before
    /// it, so the reconcile changed something. Reconciling the run again is safe.
    Failed { why: String, released: bool },
}

/// A held run's exact lock, as its record names it, with the proof a reconcile rests on, as the
/// audit records it.
pub(super) struct Plan {
    /// The slot and its lock's exact line; `None` when a search found no lock with the run's
    /// line.
    pub(super) lock: Option<(PathBuf, String)>,
    pub(super) evidence: Value,
    /// The proof is the operator's word.
    pub(super) attested: bool,
}

/// Why a free stopped part way, with the reconcile outcome that names it. Freeing the run again
/// is safe.
#[derive(Debug)]
pub(super) struct FreeFailed {
    pub(super) outcome: &'static str,
    pub(super) why: String,
    /// This free released the lock before it stopped, so it changed something.
    pub(super) released: bool,
}

/// What the console says of the attested stop's limit, and the service's start line repeats.
pub(crate) const ATTESTED_STOP_LIMIT: &str = "this service is not the parent of a run or job a \
     restart left, so between the reading of its leader's start time and the SIGTERM the leader \
     could end and the kernel could give its number to a new group; that window is one system call \
     long, the same as a kill by hand, which is the only other way to stop it";

/// What an attested stop reaches: an ordinary run or an operator job's run, each one a restart
/// found live.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Survivor {
    Run,
    Job,
}

impl Survivor {
    /// The first word of its audit lines' names.
    fn what(self) -> &'static str {
        match self {
            Survivor::Run => "run-stop-attest",
            Survivor::Job => "job-stop-attest",
        }
    }

    /// The plain stop of one this service runs.
    fn plain(self) -> &'static str {
        match self {
            Survivor::Run => "stop-run",
            Survivor::Job => "stop-job",
        }
    }

    /// What the tick frees once the group has ended.
    fn kept(self) -> &'static str {
        match self {
            Survivor::Run => "its slot",
            Survivor::Job => "its hold",
        }
    }

    /// The command that frees it on the operator's word once its processes are gone.
    fn frees(self, id: RunId) -> String {
        match self {
            Survivor::Run => format!("reconcile {id} attest frees its slot"),
            Survivor::Job => format!("clear-job {id} attest lifts its hold"),
        }
    }
}

/// What one attested stop came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Attested {
    /// The one SIGTERM was sent now.
    Sent,
    /// It was sent before while this service runs; nothing was sent now.
    Already,
    /// Nothing was sent; the line says why.
    Refused,
}

/// An attested stop's result and the console's line for it.
pub(super) struct AttestedStop {
    pub(super) came_to: Attested,
    pub(super) line: String,
}

/// What one attested stop read and did, for its result line.
struct StopTry {
    came_to: Attested,
    /// `sigterm-sent`, `already-sent`, `kill-failed` or `refused`.
    outcome: &'static str,
    /// The console's line.
    line: String,
    /// Why nothing was sent, or what the SIGTERM was sent on.
    why: String,
    /// The record's spawn and the start time read now.
    readings: Value,
}

/// What the one reading of a leader's start time allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Signal {
    Sent,
    /// The send failed with this errno; nothing was sent.
    SendFailed(i32),
    /// No process has the pid.
    Gone,
    /// The pid has this other start time, so it is another process.
    Other(u64),
    /// The pid could not be read: the errno.
    Unread(i32),
}

/// Sends group `pgid` one SIGTERM through `send` only when `reading`, the start time its
/// leader's pid has now, is `start`. The caller reads it in the argument, so nothing runs between
/// the reading and the send.
fn term_on_reading(
    reading: std::result::Result<Option<u64>, i32>,
    start: u64,
    pgid: i32,
    send: impl FnOnce(i32) -> std::result::Result<(), i32>,
) -> Signal {
    match reading {
        Ok(Some(now)) if now == start => match send(pgid) {
            Ok(()) => Signal::Sent,
            Err(errno) => Signal::SendFailed(errno),
        },
        Ok(Some(now)) => Signal::Other(now),
        Ok(None) => Signal::Gone,
        Err(errno) => Signal::Unread(errno),
    }
}

/// A run's recorded child, with the start time the process table gives its pid now, if any.
#[derive(Clone, Copy)]
struct Child {
    pid: i32,
    pgid: i32,
    start: u64,
    start_now: Option<u64>,
}

impl Service {
    /// [`Shared::console`] of this service.
    #[cfg(test)]
    pub(crate) fn console(
        &self,
        input: impl BufRead,
        output: &mut impl Write,
        terminal: bool,
    ) -> io::Result<()> {
        self.shared.console(input, output, terminal)
    }
}

impl Shared {
    /// The console on `input`, answering on `output`; off when `terminal` says `input` is not a
    /// terminal. It ends at the end of its input; `quit` begins the drain and `quit force`,
    /// confirmed, the force quit ([`super::quit`]), and it reads on after either. A read of the
    /// next command that fails ends it with that error, audited.
    pub(super) fn console(
        &self,
        mut input: impl BufRead,
        output: &mut impl Write,
        terminal: bool,
    ) -> io::Result<()> {
        let shared = self;
        if !terminal {
            shared.audit.write(
                "console-off",
                json!({ "reason": "the service's input is not a terminal" }),
            );
            return Ok(());
        }
        shared.audit.write("console-on", json!({}));
        writeln!(output, "heavy console: {HELP}")?;
        let ended = loop {
            write!(output, "> ")?;
            output.flush()?;
            let line = match protocol::read_line(&mut input) {
                Ok(Some(line)) => line,
                Ok(None) => break "the input ended".to_string(),
                Err(e) => {
                    let reason = format!("reading the input failed: {e}");
                    shared
                        .audit
                        .write("console-off", json!({ "reason": reason }));
                    return Err(e);
                }
            };
            let words: Vec<&str> = line.split_whitespace().collect();
            match words.as_slice() {
                [] => {}
                ["help"] => writeln!(output, "{HELP}")?,
                ["quit" | "exit"] => {
                    if shared.begin_drain("the operator quit") {
                        writeln!(
                            output,
                            "draining for a restart: nothing new is admitted or started, and \
                             every queued run is ended and told"
                        )?;
                    } else {
                        writeln!(output, "{}", shared.quit_line())?;
                    }
                }
                ["quit", "force"] => {
                    // Before the prompt, so nothing is admitted while it waits.
                    shared.begin_drain("the operator's force quit");
                    let Some(preview) = shared.force_preview() else {
                        writeln!(output, "{}", shared.quit_line())?;
                        continue;
                    };
                    writeln!(output, "{preview}")?;
                    write!(
                        output,
                        "the drain has begun: nothing new is admitted or started; type force \
                         again to stop them now, anything else lets them end on their own: "
                    )?;
                    output.flush()?;
                    let again = protocol::read_line(&mut input).ok().flatten();
                    if again.as_deref().map(str::trim) != Some("force") {
                        shared.audit.write("quit-force-unconfirmed", json!({}));
                        writeln!(
                            output,
                            "quit force: not confirmed; the drain goes on as a plain quit"
                        )?;
                        continue;
                    }
                    for line in shared.force_quit() {
                        writeln!(output, "{line}")?;
                    }
                }
                ["held"] => {
                    for line in shared.held_lines() {
                        writeln!(output, "{line}")?;
                    }
                }
                ["reconcile", typed, rest @ ..] if matches!(rest, [] | ["attest"]) => {
                    let attest = !rest.is_empty();
                    let Some(id) = parse_run_id(typed) else {
                        shared.reconcile_unparsable(typed);
                        writeln!(output, "{typed:?} is not a run id")?;
                        continue;
                    };
                    if let Some(alone) = attest.then(|| shared.attest_alone_preview(id)).flatten() {
                        writeln!(output, "{alone}")?;
                    }
                    let word = if attest { " on your word" } else { "" };
                    write!(output, "type {id} again to reconcile it{word}: ")?;
                    output.flush()?;
                    let again = protocol::read_line(&mut input).ok().flatten();
                    if again.as_deref().and_then(parse_run_id) != Some(id) {
                        shared.reconcile_intent(id, false, attest, Actor::Console);
                        shared.reconcile_evidence(
                            id,
                            json!({
                                "evidence": null,
                                "read": "no: the operator did not confirm",
                            }),
                        );
                        shared.reconcile_outcome(id, "not-confirmed", json!({}));
                        writeln!(output, "{id}: not confirmed; nothing changed")?;
                        continue;
                    }
                    let reconciled = shared.reconcile(id, attest);
                    writeln!(output, "{}", describe(id, &reconciled))?;
                }
                [verb @ ("stop-run" | "stop-job"), typed, "attest"] => {
                    let survivor = if *verb == "stop-run" {
                        Survivor::Run
                    } else {
                        Survivor::Job
                    };
                    let what = survivor.what();
                    let Some(id) = parse_run_id(typed) else {
                        shared.job_console_unchanged(what, None, typed, json!({}));
                        writeln!(output, "{typed:?} is not a run id")?;
                        continue;
                    };
                    writeln!(output, "{}", shared.attested_stop_preview(id))?;
                    write!(
                        output,
                        "type {id} again to send its group one SIGTERM on your word: "
                    )?;
                    output.flush()?;
                    let again = protocol::read_line(&mut input).ok().flatten();
                    if again.as_deref().and_then(parse_run_id) != Some(id) {
                        shared.job_console_unchanged(what, Some(id), typed, json!({}));
                        writeln!(output, "{id}: not confirmed; nothing changed")?;
                        continue;
                    }
                    let stopped = shared.stop_survivor_by(id, survivor, Actor::Console);
                    writeln!(output, "{}", stopped.line)?;
                }
                ["stop-job", typed] => {
                    let Some(id) = parse_run_id(typed) else {
                        shared.job_console_unchanged("job-stop", None, typed, json!({}));
                        writeln!(output, "{typed:?} is not a run id")?;
                        continue;
                    };
                    writeln!(output, "{}", shared.stop_preview(id))?;
                    write!(output, "type {id} again to send its group one SIGTERM: ")?;
                    output.flush()?;
                    let again = protocol::read_line(&mut input).ok().flatten();
                    if again.as_deref().and_then(parse_run_id) != Some(id) {
                        shared.job_console_unchanged("job-stop", Some(id), typed, json!({}));
                        writeln!(output, "{id}: not confirmed; nothing changed")?;
                        continue;
                    }
                    let stopped = shared.stop_job_by(id, Actor::Console);
                    writeln!(output, "{}", super::operator::stop_line(id, &stopped))?;
                }
                ["clear-job", typed, rest @ ..] if matches!(rest, [] | ["attest"]) => {
                    let attest = !rest.is_empty();
                    let extra = json!({ "attest": attest });
                    let Some(id) = parse_run_id(typed) else {
                        shared.job_console_unchanged("job-clear", None, typed, extra);
                        writeln!(output, "{typed:?} is not a run id")?;
                        continue;
                    };
                    for line in shared.clear_preview(id, attest) {
                        writeln!(output, "{line}")?;
                    }
                    let word = if attest { " on your word" } else { "" };
                    write!(output, "type {id} again to clear its hold{word}: ")?;
                    output.flush()?;
                    let again = protocol::read_line(&mut input).ok().flatten();
                    if again.as_deref().and_then(parse_run_id) != Some(id) {
                        shared.job_console_unchanged("job-clear", Some(id), typed, extra);
                        writeln!(output, "{id}: not confirmed; nothing changed")?;
                        continue;
                    }
                    let cleared = shared.clear_job_by(id, attest, Actor::Console);
                    writeln!(output, "{}", super::operator::clear_line(id, &cleared))?;
                }
                ["free-lock", typed, "attest"] => {
                    let name = *typed;
                    let preview = match shared.free_lock_preview(name) {
                        Ok(preview) => preview,
                        Err(why) => {
                            let refused = FreeLocked::Refused(why);
                            writeln!(output, "{}", free_lock_line(name, &refused))?;
                            continue;
                        }
                    };
                    for line in &preview.lines {
                        writeln!(output, "{line}")?;
                    }
                    write!(output, "type {name} again to free it on your word: ")?;
                    output.flush()?;
                    let again = protocol::read_line(&mut input).ok().flatten();
                    if again.as_deref().map(str::trim) != Some(name) {
                        shared.free_lock_unconfirmed(name);
                        writeln!(output, "free-lock {name}: not confirmed; nothing changed")?;
                        continue;
                    }
                    let freed = shared.free_lock(name, &preview);
                    writeln!(output, "{}", free_lock_line(name, &freed))?;
                }
                ["stop-pid", typed, pid, "attest"] => {
                    let (Some(id), Ok(pid)) = (parse_run_id(typed), pid.parse::<i32>()) else {
                        writeln!(output, "{typed:?} {pid:?} is not a run id and a pid")?;
                        continue;
                    };
                    let Some(start_us) = shared.shown_start(id, pid) else {
                        writeln!(
                            output,
                            "{id}: pid {pid} is no process the run's view shows now; held names \
                             the run's processes"
                        )?;
                        continue;
                    };
                    write!(
                        output,
                        "type {pid} again to send it one SIGTERM on your word: "
                    )?;
                    output.flush()?;
                    let again = protocol::read_line(&mut input).ok().flatten();
                    if again.as_deref().map(str::trim) != Some(pid.to_string().as_str()) {
                        writeln!(output, "{id}: pid {pid} not confirmed; nothing changed")?;
                        continue;
                    }
                    let named = protocol::PidStart { pid, start_us };
                    let (_, line) = shared.stop_pid_attest(id, named, Actor::Console);
                    writeln!(output, "{line}")?;
                }
                ["free-lock", typed] => writeln!(
                    output,
                    "free-lock frees a lock folder only on your word: type free-lock {typed} attest"
                )?,
                _ => writeln!(output, "unknown command {line:?}; {HELP}")?,
            }
        };
        shared
            .audit
            .write("console-off", json!({ "reason": ended }));
        Ok(())
    }
}

impl Shared {
    /// The scheduler's health, whether every slot is lost or waits, whether the slot claims cannot
    /// be read, the gate and operator lines, each live run's stop the runner could not enforce,
    /// then each ended run whose slot lock is still held, every session's, with why, its proof and
    /// whether a reconcile may free it, and its output's size when no owner reads it and it passed
    /// the bound; each slot lock that names a run with no record, with the command that frees
    /// it; and each slot lock that is another holder's, with its folder and its way out.
    /// Each standing lock folder no run or claim of this service holds gets its clock too: its
    /// line, where its clock started, how long it stood, the waiting limit, whether it is past it,
    /// and its way out.
    pub(super) fn held_lines(&self) -> Vec<String> {
        let mut inner = self.lock();
        let mut lines = vec![match self.scheduler_down() {
            Some(down) => format!("scheduler: {down}"),
            None => "scheduler: running".to_string(),
        }];
        lines.extend(self.all_slots_lost(&mut inner).map(|lost| lost.line()));
        lines.extend(self.slots_wait(&mut inner).map(|wait| wait.line()));
        lines.extend(self.unread_line(&mut inner));
        // A lock folder no run or claim of this service holds, with its clock.
        let clocks = self.other_clock_lines_at(&mut inner, unix_now());
        let no_clocks = clocks.is_empty();
        lines.extend(clocks);
        lines.extend(self.gate_past_limit().map(|past| past.named()));
        lines.extend(self.operator_lines(&inner));
        // A live run keeps its slot while a stop it could not enforce is only tried slowly.
        for &id in inner.unenforced.keys() {
            lines.extend(
                inner
                    .unenforced_text(id)
                    .map(|text| format!("{id} running: {text}")),
            );
        }
        // A whole run keeps its slot while processes of it live on after its main program.
        for &id in inner.settling.keys() {
            lines.extend(self.settling_text(&inner, id, true).map(|text| {
                format!(
                    "{id} running: {text}; an operator's stop-run {id} stops its tracked \
                     processes, and stop-pid {id} <pid> attest one the token alone found"
                )
            }));
        }
        let runs = match inner.store.read_runs() {
            Ok(runs) => runs,
            Err(e) => {
                lines.push(format!("cannot list the runs: {e:#}"));
                return lines;
            }
        };
        // A set-aside record is named, and every readable held run is still shown.
        for bad in &runs.unreadable {
            let path = bad.path.display().to_string();
            lines.push(format!(
                "{} set aside: its record does not parse ({}); it counts as a held slot \
                 while a slot's lock names it; {}; {}",
                bad.id,
                cut_to(&bad.error.replacen(&path, "it", 1), SET_ASIDE_LINE_MAX),
                self.unparsed_way_out(&inner, bad.id),
                clear_record(bad.id, &path)
            ));
        }
        // A lock that names a run with no record, and of which nothing is held in memory.
        let names = super::lost_slots::lock_names(&*self.slots);
        let mine = inner.store.mine();
        let recordless = self.recordless_claims(&inner, &runs, &names);
        for &id in &recordless {
            lines.push(super::lost_slots::recordless_line(&*self.slots, id, mine));
        }
        // A lock another holder took counts as busy only, and nothing here ends it.
        let recorded = super::lost_slots::recorded_lines(&runs);
        let others = super::lost_slots::others_held_lines(&*self.slots, &names, mine, &recorded);
        let no_others = others.is_empty();
        lines.extend(others);
        // A kept claim whose record is gone is held in memory alone.
        let mut gone = 0usize;
        for &id in inner.unparsed_kept.keys() {
            if !runs.ids().any(|known| known == id) {
                gone += 1;
                lines.push(format!(
                    "{id} record gone: its end kept its slot; {}",
                    self.unparsed_way_out(&inner, id)
                ));
            }
        }
        let held: Vec<&Meta> = runs
            .metas
            .iter()
            .filter(|m| {
                m.lock_open() && (m.state.is_finished() || inner.unrecorded.contains_key(&m.id))
            })
            .collect();
        if held.is_empty()
            && runs.unreadable.is_empty()
            && gone == 0
            && recordless.is_empty()
            && no_others
            && no_clocks
        {
            lines.push("no held runs".to_string());
        }
        for meta in held {
            let slot = match &meta.slot {
                Some(slot) => slot.display().to_string(),
                None => "unknown".to_string(),
            };
            let line = match &meta.lock_line {
                Some(line) => format!("{line:?}"),
                None => "unknown".to_string(),
            };
            let (id, holder, state) = (meta.id, &meta.holder, meta.state);
            lines.push(format!(
                "{id} {holder} {state} slot {slot} lock line {line}"
            ));
            let held = meta.held.as_deref().unwrap_or(NOT_RECORDED_FREE);
            lines.push(format!("  held: {held}"));
            if let Some(reading) = inner.end_holders.get(&id) {
                let holders = crate::heavy_queue::command_runner::holders_text(reading);
                lines.push(format!("  output at its end: {holders}"));
            }
            let evidence = match &meta.evidence {
                Some(evidence) => evidence.describe(),
                None => "none recorded".to_string(),
            };
            lines.push(format!("  evidence: {evidence}"));
            let plain = assess(self, &inner, meta, false);
            lines.push(match &plain {
                Ok(_) => "  reconcile: may free its lock".to_string(),
                Err(why) => format!("  reconcile: refused: {why}"),
            });
            if self.frees_leftovers {
                let tick = if super::leftovers::tick_may_free(self, &inner, meta) {
                    "  tick: the scheduler frees it on its own once that proof holds".to_string()
                } else if plain.is_ok() {
                    format!("  tick: never; reconcile {id} frees it on its proof")
                } else {
                    "  tick: never; no plain reconcile frees it now; see reconcile: above"
                        .to_string()
                };
                lines.push(tick);
            }
            let attest_frees = meta.interrupted.is_none()
                && (group_proof_applies(meta) || output_proof_applies(meta))
                && plain.is_err()
                && assess(self, &inner, meta, true).is_ok();
            if (proofless(meta) || attest_frees) && !self.operator_run(&inner, meta) {
                let output = inner.store.output_path(id);
                let probed = output_proof_applies(meta) || group_proof_applies(meta);
                let output_held = probed && self.processes.output_free(&output) != Ok(true);
                let hold = Reading::of(self.processes.hold_free(&output));
                let pipe_gone = output_proof_applies(meta)
                    && !inner.held_pipes.contains_key(&id)
                    && hold == Reading::Absent;
                let hold_held = probed && !matches!(hold, Reading::Free | Reading::Absent);
                lines.push(match assess(self, &inner, meta, true) {
                    Ok(_) if output_held => format!(
                        "  frees it: reconcile {id} attest, on your word, only after you checked \
                         that no process holds the run's output file (lsof on its output.log)"
                    ),
                    Ok(_) if hold_held => format!(
                        "  frees it: reconcile {id} attest, on your word, only after you checked \
                         that no process keeps the run's hold file locked (lsof on {})",
                        crate::heavy_queue::store::hold_path(&output).display()
                    ),
                    Ok(_) if pipe_gone => format!(
                        "  frees it: reconcile {id} attest, on your word, only after you checked \
                         by hand that no process keeps the run's held pipe (lsof on the run's \
                         folder, and the process list)"
                    ),
                    Ok(_) => format!(
                        "  frees it: reconcile {id} attest, on your word, only after you checked \
                         by hand that none of the run's processes remain"
                    ),
                    Err(why) => {
                        format!("  frees it: no command now: reconcile {id} attest refuses: {why}")
                    }
                });
            }
            if meta.interrupted.is_none()
                && (output_proof_applies(meta) || group_proof_applies(meta))
                && !self.operator_run(&inner, meta)
            {
                let output = inner.store.output_path(meta.id);
                lines.push(format!("  output: {}", self.output_reading(&output)));
                if output_proof_applies(meta) {
                    lines.push(format!("  pipe: {}", pipe_reading(&inner, meta.id)));
                }
                lines.push(format!("  hold: {}", self.hold_reading(&output)));
                lines.extend(self.waits_line(&inner, meta));
            }
            if meta.interrupted.is_some() && !self.operator_run(&inner, meta) {
                lines.push(format!("  restart: {}", self.child_reading(meta)));
                if matches!(meta.interrupted, Some(State::Spawning | State::Running)) {
                    let output = inner.store.output_path(meta.id);
                    lines.push(format!("  output: {}", self.output_reading(&output)));
                    lines.push(format!("  hold: {}", self.hold_reading(&output)));
                    lines.extend(self.waits_line(&inner, meta));
                }
                lines.push(format!("  frees it: {}", self.freed_by(&inner, meta)));
            }
            if let Some(over) = inner.over_bound.get(&meta.id) {
                lines.push(self.over_bound_line(&inner, meta.id, over));
            }
        }
        lines
    }

    /// What frees the slot of run `id`, whose record was gone or could not be read: the tick, on
    /// the proof the held reason of the claim this service keeps in memory needs, or the attested
    /// reconcile.
    fn unparsed_way_out(&self, inner: &Inner, id: RunId) -> String {
        let attest = format!(
            "reconcile {id} attest frees the slot a lock names for it, on your word, once you \
             checked by hand that none of its processes remain"
        );
        let Some(kept) = inner.unparsed_kept.get(&id) else {
            return attest;
        };
        let held = cut_to(&kept.held, AUDIT_DETAIL_MAX);
        let meta = kept.meta(id);
        if self.frees_leftovers && super::leftovers::proof_of_claim(self, inner, &meta).is_some() {
            format!(
                "its end kept the slot ({held}); the scheduler frees it on its own once the proof \
                 that reason needs holds; {attest} before then"
            )
        } else {
            format!("its end kept the slot ({held}); {attest}")
        }
    }

    /// The `held` line of run `id`, whose output no owner reads and passed the bound: its size
    /// now, or the size first read past the bound when it cannot be read now.
    fn over_bound_line(&self, inner: &Inner, id: RunId, over: &OverBound) -> String {
        let output = inner.store.output_path(id);
        let size = crate::heavy_queue::command_runner::output_size_at(&output)
            .ok()
            .flatten()
            .unwrap_or(over.size);
        format!(
            "  output size: {size} bytes, past the bound {}; nothing stops it and it can still \
             grow; holder {}'s runs are refused until it is freed",
            self.output_max, over.holder
        )
    }

    /// What the process table says now of the child a run's record names.
    fn child_reading(&self, meta: &Meta) -> String {
        if meta.interrupted == Some(State::Admitting) {
            return "found admitting, so it started nothing".to_string();
        }
        let (Some(pid), Some(pgid), Some(_)) = (meta.child_pid, meta.pgid, meta.child_start_time)
        else {
            return "no spawn was recorded: its pid, group or start time is missing".to_string();
        };
        let listing = match self.processes.group_is_empty(pgid) {
            Some(true) => "lists empty",
            Some(false) => "lists members",
            None => "cannot be read whole",
        };
        format!("recorded pid {pid}, group {pgid}; the group {listing} now")
    }

    /// What the probe of a run's output file at `output` says now.
    fn output_reading(&self, output: &Path) -> String {
        match self.processes.output_free(output) {
            Ok(true) => "no process holds the file now".to_string(),
            Ok(false) => "a process holds the file now".to_string(),
            Err(e) => e,
        }
    }

    /// What the probe of the hold file beside a run's output file at `output` says now.
    fn hold_reading(&self, output: &Path) -> String {
        match Reading::of(self.processes.hold_free(output)) {
            Reading::Free => "no process keeps the run's hold file locked now".to_string(),
            Reading::Held => "a process keeps the run's hold file locked now".to_string(),
            Reading::Absent => "the run was started with no hold file".to_string(),
            Reading::Unread(e) | Reading::Unproven(e) => e,
        }
    }

    /// The `held` line of run `meta`, whose claim waits on a process that keeps its hold file or
    /// output locked, or its held pipe open: the tick frees it once that process ends. It names
    /// the hold file and the waiting limit. `None` for a claim that waits on nothing of the kind,
    /// or while the tick is off.
    fn waits_line(&self, inner: &Inner, meta: &Meta) -> Option<String> {
        if !self.frees_leftovers {
            return None;
        }
        let output = inner.store.output_path(meta.id);
        let kept = kept_of(inner, meta, &output)?;
        let Err(Short::Waits(_)) = rest_of_proof(self, meta.id, kept) else {
            return None;
        };
        Some(format!(
            "  waits: a process keeps the run's hold file or output locked, or its held pipe open; \
             the scheduler frees the slot by itself once that process ends; hold file {}; once \
             the claim has waited the waiting limit of {}s, counted from the run's end or from \
             this service's first sight of it if that is later, it counts as lost for admission, \
             and the tick still frees it once that process ends",
            crate::heavy_queue::store::hold_path(&output).display(),
            self.config.waiting_limit_secs
        ))
    }

    /// The console command that would free run `meta`'s lock now, if one would.
    fn freed_by(&self, inner: &Inner, meta: &Meta) -> String {
        let id = meta.id;
        if assess(self, inner, meta, false).is_ok() {
            format!("reconcile {id}")
        } else if assess(self, inner, meta, true).is_ok() {
            // The plain form refused: the attested one is true only once the operator checked.
            let live = matches!(meta.interrupted, Some(State::Spawning | State::Running));
            let output = inner.store.output_path(id);
            let output_held = live && self.processes.output_free(&output) != Ok(true);
            let hold_held = live
                && !matches!(
                    Reading::of(self.processes.hold_free(&output)),
                    Reading::Free | Reading::Absent
                );
            match (meta.child_pid, meta.pgid, meta.child_start_time) {
                (Some(_), Some(_), Some(_)) if output_held => format!(
                    "reconcile {id} attest, on your word, only after you checked that no process \
                     holds the run's output file (lsof on its output.log)"
                ),
                (Some(_), Some(_), Some(_)) if hold_held => format!(
                    "reconcile {id} attest, on your word, only after you checked that no process \
                     keeps the run's hold file locked (lsof on {})",
                    crate::heavy_queue::store::hold_path(&output).display()
                ),
                (Some(_), Some(pgid), Some(_)) => format!(
                    "reconcile {id} attest, on your word, only after you checked group {pgid} \
                     holds none of the run's processes"
                ),
                _ => format!(
                    "reconcile {id} attest, on your word, only after you checked by hand that \
                     none of the run's processes remain"
                ),
            }
        } else {
            "no command now; see the refusal above".to_string()
        }
    }

    /// Whether `meta` is an operator job's run, whose hold `clear-job` owns: the job that holds
    /// admission, a run of an operator, or a run whose record says it is a job's: its admitting
    /// write marked it a job's, it started beside, or its kept hold is one a job's end or a restart
    /// wrote. The record decides once the operator left the config, so an ordinary claim whose
    /// holder left it stays ordinary.
    pub(super) fn operator_run(&self, inner: &Inner, meta: &Meta) -> bool {
        inner
            .operator
            .as_ref()
            .is_some_and(|active| active.id == meta.id)
            || self.config.operators.contains_key(&meta.holder)
            || meta.job
            || meta.beside
            || meta
                .held
                .as_deref()
                .is_some_and(operator_job::Held::is_record_text)
    }

    /// Frees run `id`'s held lock on its recorded proof, or, when `attest`, on the operator's word
    /// for a run a restart found live or an ended run no recorded proof covers, or says exactly why
    /// not, as the console asks.
    pub(crate) fn reconcile(&self, id: RunId, attest: bool) -> Reconciled {
        self.reconcile_by(id, attest, Actor::Console)
    }

    /// [`Shared::reconcile`] for `actor`, whom its intent line names. Runs under the service's
    /// lock, so no admission or end interleaves with it.
    pub(super) fn reconcile_by(&self, id: RunId, attest: bool, actor: Actor<'_>) -> Reconciled {
        let mut guard = self.lock();
        let inner = &mut *guard;
        self.reconcile_intent(id, true, attest, actor);
        let meta = match inner.store.meta(id) {
            // A record repaired by hand holds no end the service recorded, so the claim decides.
            Ok(Some(_))
                if inner.unparsed_kept.contains_key(&id) && inner.unrecorded.contains_key(&id) =>
            {
                return self.reconcile_unparsed(inner, id, attest, None);
            }
            Ok(Some(meta)) => meta,
            Ok(None) if inner.unparsed_kept.contains_key(&id) => {
                return self.reconcile_unparsed(inner, id, attest, None);
            }
            // A lock that names a run with no record in a line this service owns is a claim whose
            // record went by hand, whatever its number when the line carries this service's id.
            Ok(None)
                if super::lost_slots::lock_names(&*self.slots).naming(id, inner.store.mine())
                    > 0 =>
            {
                return self.reconcile_unparsed(inner, id, attest, None);
            }
            // A number this store never gave out names no claim of this service's.
            Ok(None) if !inner.store.mine().issued(id) => {
                return self.refuse(id, None, self.unissued(inner, id));
            }
            Ok(None) => {
                let why = self
                    .foreign_lock(inner, id)
                    .unwrap_or_else(|| "no such run".to_string());
                return self.refuse(id, None, why);
            }
            Err(e) => return self.reconcile_unparsed(inner, id, attest, Some(&e)),
        };
        if meta.lock_released_at.is_some() {
            self.reconcile_evidence(
                id,
                json!({
                    "evidence": meta.evidence,
                    "lock_released_at": meta.lock_released_at,
                }),
            );
            self.reconcile_outcome(id, "already-released", json!({}));
            return Reconciled::AlreadyReleased;
        }
        let plan = match assess(self, inner, &meta, attest) {
            Ok(plan) => plan,
            Err(why) => return self.refuse(id, Some(&meta), why),
        };
        self.reconcile_evidence(
            id,
            json!({
                "slot": plan.lock.as_ref().map(|(slot, _)| slot.to_string_lossy()),
                "lock_line": plan.lock.as_ref().map(|(_, line)| cut_to(line, AUDIT_DETAIL_MAX)),
                "evidence": plan.evidence,
                "held": meta.held.as_deref().map(|held| cut_to(held, AUDIT_DETAIL_MAX)),
            }),
        );
        let freed_now = match self.free_planned(inner, &meta, &plan) {
            Ok(freed_now) => freed_now,
            Err(failed) => return self.reconcile_failed(id, failed),
        };
        let attested = plan.attested;
        self.reconcile_outcome(
            id,
            "released",
            json!({ "freed_now": freed_now, "attested": attested }),
        );
        Reconciled::Released {
            freed_now,
            attested,
            recorded: true,
            unchecked: false,
            untied: false,
        }
    }

    /// Frees the lock `plan` names for run `meta`, under the service's lock the caller holds: the
    /// lock is released only while it still carries the run's line, so a replacement lock is never
    /// touched; then the run is recorded free, leaves the scheduler's leftovers and its folders
    /// are removed. `Ok` says whether this call released the lock, `false` when its line was
    /// already gone. It writes no audit line of its own, so the console and the scheduler's tick
    /// each audit it their way.
    pub(super) fn free_planned(
        &self,
        inner: &mut Inner,
        meta: &Meta,
        plan: &Plan,
    ) -> std::result::Result<bool, FreeFailed> {
        let id = meta.id;
        let freed_now = self.release_planned(plan)?;
        let recorded = inner.store.mark_released(id, unix_now());
        self.changed.notify_all();
        if let Err(e) = recorded {
            let what = if freed_now {
                "was released"
            } else {
                "no longer carries the run's line"
            };
            return Err(FreeFailed {
                outcome: "release-unrecorded",
                why: format!(
                    "the lock {what}, but recording its release failed: {e:#}; reconcile {id} \
                     again to record it"
                ),
                released: freed_now,
            });
        }
        inner.leftovers.remove(&id);
        inner.leftover_erred.remove(&id);
        inner.held_pipes.remove(&id);
        super::leftovers::unbind(inner, id);
        self.remove_home(meta);
        // A freed claim may end the episode in which every slot was lost.
        self.still_all_lost(inner);
        Ok(freed_now)
    }

    /// Releases the lock `plan` names only while it still carries the run's line, so a
    /// replacement lock is never touched. `Ok` says whether this call released it, `false` when
    /// its line was already gone or no lock was found.
    fn release_planned(&self, plan: &Plan) -> std::result::Result<bool, FreeFailed> {
        let lock = match &plan.lock {
            Some((slot, line)) => {
                panic::catch_unwind(AssertUnwindSafe(|| self.slots.holds(slot, line)))
                    .unwrap_or_else(|_| Err("reading the lock panicked".to_string()))
            }
            // The search found no lock with the run's line.
            None => Ok(false),
        };
        match (lock, &plan.lock) {
            (Ok(true), Some((slot, line))) => {
                let released =
                    panic::catch_unwind(AssertUnwindSafe(|| self.slots.release(slot, line)))
                        .unwrap_or_else(|_| Err("releasing the lock panicked".to_string()));
                if let Err(e) = released {
                    return Err(FreeFailed {
                        outcome: "release-failed",
                        why: format!("releasing the lock failed: {e}; the claim stays held"),
                        released: false,
                    });
                }
                Ok(true)
            }
            // The run's line is gone, so the run holds no lock; whatever the lock carries now is
            // another claim's and stays as it is.
            (Ok(_), _) => Ok(false),
            (Err(e), _) => Err(FreeFailed {
                outcome: "lock-unreadable",
                why: format!("cannot read the lock: {e}; the claim stays held"),
                released: false,
            }),
        }
    }

    /// Frees the lock `plan` names for run `id`, whose record was gone or could not be read, under
    /// the service's lock the caller holds, as [`Shared::free_planned`] frees a readable one. No
    /// record is written, since none can be read: the claim the service held in memory goes, with
    /// the owned folders it names, and a run with no claim in memory keeps its folders beside its
    /// set-aside record. It writes no audit line of its own.
    pub(super) fn free_unparsed(
        &self,
        inner: &mut Inner,
        id: RunId,
        plan: &Plan,
    ) -> std::result::Result<bool, FreeFailed> {
        let freed_now = self.release_planned(plan)?;
        self.changed.notify_all();
        if let Some(kept) = inner.unparsed_kept.remove(&id) {
            self.remove_claim_home(id, &kept.claim);
        }
        inner.leftover_erred.remove(&id);
        inner.held_pipes.remove(&id);
        super::leftovers::unbind(inner, id);
        // A freed claim may end the episode in which every slot was lost.
        self.still_all_lost(inner);
        Ok(freed_now)
    }

    /// Reconciles run `id`, whose record is gone or holds no end the service recorded (`error`
    /// is `None`) or could not be read (`error` says why), under the service's lock the caller
    /// holds. With the claim its end kept in memory ([`Inner::unparsed_kept`]), either form reads,
    /// from that claim, the proofs a readable record with the same held reason needs, and refuses
    /// as that record's would. With none (after a restart, or a record removed by hand), only the
    /// attested form acts, and only on a run the store sets aside or one with no record: it frees
    /// the slot whose lock line names the run, found by a search of the slot locks, on the
    /// operator's word, once the child and group the run's `spawned` audit line under the lock's
    /// holder names are gone, as it frees a readable record ([`attested_by_spawn_line`]). With no
    /// such spawn line read, the word stands alone, and the audit and the answer say so. It refuses
    /// while this service still runs the run, while the audit cannot be read whole for its spawn
    /// line, when that line's run ended here with its slot released, while the locks cannot be
    /// searched whole, when no lock or more than one names the run, and when the lock's holder is
    /// not the set-aside run's owner; for a run with no record, also when this store never gave
    /// out its number. Nothing writes the record: a set-aside one stays set aside.
    fn reconcile_unparsed(
        &self,
        inner: &mut Inner,
        id: RunId,
        attest: bool,
        error: Option<&anyhow::Error>,
    ) -> Reconciled {
        let record = record_word(inner, id);
        let unread = match error {
            Some(e) => set_aside_act(id, e),
            None if record == RECORD_UNRECORDED => {
                format!("run {id}'s record holds no recorded end, so its state is unknown")
            }
            None => format!("run {id}'s record is gone, so its state is unknown"),
        };
        if inner.live.contains(&id) {
            let why = format!("{unread}; this service still runs it, so its end decides its slot");
            return self.refuse(id, None, why);
        }
        let in_memory = inner.unparsed_kept.get(&id).map(|kept| kept.meta(id));
        // The reason the free rests on the operator's word beyond what was read, if any.
        let (plan, reason) = match &in_memory {
            Some(meta) => match assess_claim(self, inner, meta, attest) {
                Ok(plan) => (plan, None),
                Err(why) => return self.refuse(id, Some(meta), why),
            },
            // A set-aside record's words name the attested form; a gone one's do not.
            None if !attest && error.is_none() => {
                let why = format!(
                    "{unread}; only reconcile {id} attest frees the slot a lock names for it, on \
                     your word, once you checked by hand that none of its processes remain"
                );
                return self.refuse(id, None, why);
            }
            None if !attest => return self.refuse(id, None, unread),
            // Its clear-job reads the job held in memory, not the record.
            None if inner
                .operator
                .as_ref()
                .is_some_and(|active| active.id == id) =>
            {
                let why = format!(
                    "{unread}; it is the operator job that holds admission, so clear-job {id} owns \
                     its hold"
                );
                return self.refuse(id, None, why);
            }
            None => match self.set_aside_lock(inner, id).and_then(|(lock, owner)| {
                attested_by_spawn_line(self, inner, id, lock_holder(&lock.1), &lock.0).map(
                    |(evidence, reason)| {
                        let evidence = with(&evidence, json!({ "owner_check": owner }));
                        (lock, evidence, reason)
                    },
                )
            }) {
                Ok((lock, evidence, reason)) => (
                    Plan {
                        lock: Some(lock),
                        evidence,
                        attested: true,
                    },
                    reason,
                ),
                Err(why) => return self.refuse(id, None, format!("{unread}; {why}")),
            },
        };
        self.reconcile_evidence(
            id,
            json!({
                "slot": plan.lock.as_ref().map(|(slot, _)| slot.to_string_lossy()),
                "lock_line": plan.lock.as_ref().map(|(_, line)| cut_to(line, AUDIT_DETAIL_MAX)),
                "evidence": plan.evidence,
                "held": in_memory
                    .as_ref()
                    .and_then(|meta| meta.held.as_deref())
                    .map(|held| cut_to(held, AUDIT_DETAIL_MAX)),
                "record": record,
                "record_error": error.map(|e| cut_to(&format!("{e:#}"), AUDIT_DETAIL_MAX)),
                "in_memory": in_memory.is_some(),
            }),
        );
        let freed_now = match self.free_unparsed(inner, id, &plan) {
            Ok(freed_now) => freed_now,
            Err(failed) => return self.reconcile_failed(id, failed),
        };
        let attested = plan.attested;
        let unchecked = reason == Some(NO_SPAWN_LINE);
        let untied = reason == Some(UNMATCHED_SPAWN_LINE);
        self.reconcile_outcome(
            id,
            "released",
            json!({
                "freed_now": freed_now,
                "attested": attested,
                "record_written": false,
                "reason": reason,
            }),
        );
        Reconciled::Released {
            freed_now,
            attested,
            recorded: false,
            unchecked,
            untied,
        }
    }

    /// The slot lock whose line names set-aside run `id`, or run `id` with no record, with how
    /// the run's owner was checked against the lock's holder (`matched`, `owner-unknown` when
    /// the run's key record names no owner, or `no-record`), or why the attested reconcile of a
    /// run with no claim in memory refuses: the store lists the run with a record that parses,
    /// the slot locks cannot be searched whole, no lock names it, so it holds no slot, more than
    /// one lock names it, so its own cannot be told, or the one lock that names it is held under
    /// another holder than the run's owner, as its key record names it, so that lock is not this
    /// run's ([`Shared::recordless_lock`] for a run with no record).
    fn set_aside_lock(&self, inner: &Inner, id: RunId) -> std::result::Result<AttestLock, String> {
        let owner = match inner.store.read_runs_owned() {
            Ok(runs) => match runs.unreadable.iter().find(|bad| bad.id == id) {
                Some(bad) => bad.owner.as_ref().map(|(holder, _)| holder.clone()),
                None if !runs.ids().any(|known| known == id) => {
                    return self
                        .recordless_lock(inner, id)
                        .map(|lock| (lock, "no-record"));
                }
                None => {
                    return Err(format!(
                        "the store does not list it as set aside now, so nothing shows its \
                         claim; type reconcile {id} attest again"
                    ));
                }
            },
            Err(e) => {
                return Err(format!(
                    "the runs cannot be listed ({e:#}), so nothing shows it is set aside; type \
                     reconcile {id} attest again later"
                ));
            }
        };
        let names = super::lost_slots::lock_names(&*self.slots);
        if let Err(e) = &names.whole {
            return Err(format!(
                "the slot locks cannot be searched for a lock that names it: {e}; type reconcile \
                 {id} attest again once they can be read"
            ));
        }
        let none = "no slot's lock names it now, so it holds no slot and nothing is freed";
        let mine = inner.store.mine();
        let (slot, line) = match names.naming(id, mine) {
            0 => {
                return Err(self
                    .foreign_lock(inner, id)
                    .unwrap_or_else(|| none.to_string()));
            }
            1 => super::lost_slots::slot_naming(&*self.slots, id, mine)
                .ok_or_else(|| none.to_string())?,
            locks => {
                return Err(format!(
                    "{locks} slot locks name it, so its own cannot be told; no command here frees \
                     them; check the slot locks by hand"
                ));
            }
        };
        let Some(owner) = owner else {
            return Ok(((slot, line), "owner-unknown"));
        };
        let holder = lock_holder(&line).unwrap_or("");
        if holder != owner {
            return Err(format!(
                "{} names it under the holder {holder}, but its key record names its owner \
                 {owner}, so that lock is not this run's and nothing is freed; check the slot \
                 locks by hand",
                slot.display()
            ));
        }
        Ok(((slot, line), "matched"))
    }

    /// The one slot lock whose line names run `id`, which has no record, or why the attested
    /// reconcile refuses. Nothing but that line shows the claim, so it refuses unless every lock
    /// reads and exactly one names the run in a line this service owns: a lock that cannot be read
    /// may name it too. A line with this service's id names its own run whatever its number; a
    /// number this store never gave out that no such line names is no claim of its own; a lower
    /// number another service's line with no id names cannot be told from this store's own.
    fn recordless_lock(
        &self,
        inner: &Inner,
        id: RunId,
    ) -> std::result::Result<(PathBuf, String), String> {
        let names = super::lost_slots::lock_names(&*self.slots);
        if let Err(e) = &names.whole {
            return Err(format!(
                "not every slot lock can be read ({e}), so another may name it too; type \
                 reconcile {id} attest again once they can be read"
            ));
        }
        let none = "no slot's lock names it now, so it holds no slot and nothing is freed";
        let mine = inner.store.mine();
        match names.naming(id, mine) {
            0 if !mine.issued(id) => Err(self.unissued(inner, id)),
            0 => Err(self
                .foreign_lock(inner, id)
                .unwrap_or_else(|| none.to_string())),
            1 => super::lost_slots::slot_naming(&*self.slots, id, mine)
                .ok_or_else(|| none.to_string()),
            locks => Err(format!(
                "{locks} slot locks name it, so its own cannot be told; no command here frees \
                 them; check the slot locks by hand"
            )),
        }
    }

    /// Why a reconcile refuses run `id`, a number this store never gave out that no line with
    /// this service's id names. A lock that carries another service's id is named as that
    /// service's first, whatever its number; any other lock that names it is another holder's,
    /// and the words name its folder.
    fn unissued(&self, inner: &Inner, id: RunId) -> String {
        self.foreign_lock(inner, id).unwrap_or_else(|| {
            let mine = inner.store.mine();
            let slot =
                super::lost_slots::other_naming(&*self.slots, id, mine).map(|(slot, _)| slot);
            never_given_out(id, slot.as_deref())
        })
    }

    /// Why the attested reconcile refuses run `id` when no lock this service owns names it but
    /// one names it with another service's id, or `None` when none does.
    fn foreign_lock(&self, inner: &Inner, id: RunId) -> Option<String> {
        let mine = inner.store.mine();
        super::lost_slots::foreign_naming(&*self.slots, id, mine).map(|(slot, service)| {
            super::lost_slots::foreign_lock(&slot, id, service, mine.service)
        })
    }

    fn refuse(&self, id: RunId, meta: Option<&Meta>, why: String) -> Reconciled {
        self.reconcile_evidence(
            id,
            json!({
                "state": meta.map(|m| m.state.as_str()),
                "held": meta
                    .and_then(|m| m.held.as_deref())
                    .map(|held| cut_to(held, AUDIT_DETAIL_MAX)),
                "evidence": meta.and_then(|m| m.evidence.clone()),
            }),
        );
        self.reconcile_outcome(
            id,
            "refused",
            json!({ "reason": cut_to(&why, AUDIT_DETAIL_MAX) }),
        );
        Reconciled::Refused(why)
    }

    /// The first audit line of every reconcile attempt: who asked, in which form, and whether the
    /// retyped id confirmed it; an operator's act is confirmed by its credential and its reason.
    fn reconcile_intent(&self, id: RunId, confirmed: bool, attest: bool, actor: Actor<'_>) {
        let fields = json!({
            "id": id.to_string(),
            "confirmed": confirmed,
            "attest": attest,
        });
        self.audit.write("reconcile-intent", actor.intent(fields));
    }

    /// The second audit line of every reconcile attempt: the recorded proof it read, or why it
    /// read none.
    fn reconcile_evidence(&self, id: RunId, fields: Value) {
        self.audit.write(
            "reconcile-evidence",
            with(&json!({ "id": id.to_string() }), fields),
        );
    }

    /// The intent, evidence and outcome lines of a reconcile whose id does not parse: no run is
    /// read and nothing changes.
    fn reconcile_unparsable(&self, input: &str) {
        let input: String = input.chars().take(INPUT_KEPT).collect();
        self.audit.write(
            "reconcile-intent",
            json!({ "id": null, "input": input, "by": "console", "confirmed": null }),
        );
        self.audit.write(
            "reconcile-evidence",
            json!({
                "id": null,
                "input": input,
                "evidence": null,
                "read": "no: the input is not a run id",
            }),
        );
        self.audit.write(
            "reconcile-outcome",
            json!({ "id": null, "input": input, "outcome": "not-a-run-id" }),
        );
    }

    /// What the console shows before it asks for the run id again for an attested reconcile of
    /// run `id` that would rest on the operator's word beyond what is read: the run has no record
    /// that can be read and no claim in memory, a slot lock names it, and no spawn line of it under
    /// that lock's holder reads, or the only one that reads cannot be tied to it by holder and
    /// epoch ([`attested_by_spawn_line`]). `None` in every other case, as when the reconcile
    /// reads proofs or refuses.
    pub(super) fn attest_alone_preview(&self, id: RunId) -> Option<String> {
        let inner = self.lock();
        let operator = inner
            .operator
            .as_ref()
            .is_some_and(|active| active.id == id);
        if operator
            || inner.live.contains(&id)
            || inner.unparsed_kept.contains_key(&id)
            || matches!(inner.store.meta(id), Ok(Some(_)))
        {
            return None;
        }
        let ((_, line), _) = self.set_aside_lock(&inner, id).ok()?;
        let read = match lock_holder(&line) {
            Some(holder) => self.audit.spawn_of(id, holder, inner.store.epoch()),
            None => SpawnRead::NoneNamed,
        };
        match read {
            SpawnRead::NoneNamed => Some(format!(
                "run {id}: {NO_PROCESS_READ}; the reconcile frees its slot on your word alone"
            )),
            SpawnRead::Unmatched(_) => Some(format!(
                "run {id}: {UNTIED_SPAWN_LINE}; the reconcile frees its slot on your word once \
                 those checks pass"
            )),
            _ => None,
        }
    }

    /// What the console shows before it asks for the run id again for an attested stop: the
    /// recorded spawn the stop would read, and its limit.
    pub(super) fn attested_stop_preview(&self, id: RunId) -> String {
        let inner = self.lock();
        let spawn = match inner.store.meta(id) {
            Ok(Some(meta)) => (meta.child_pid, meta.pgid, meta.child_start_time),
            Ok(None) => return format!("there is no run {id}, so nothing is sent"),
            Err(e) => return set_aside_act(id, &e),
        };
        match spawn {
            (Some(pid), Some(pgid), Some(start)) => format!(
                "run {id}: recorded pid {pid}, group {pgid}, start time {start}; one SIGTERM goes \
                 to the group only if that pid has that start time when it is read; LIMIT: \
                 {ATTESTED_STOP_LIMIT}"
            ),
            _ => format!("run {id}: no spawn of it is recorded, so nothing is sent"),
        }
    }

    /// Sends the recorded group of `survivor` run `id`, which a restart found live, one SIGTERM
    /// on `actor`'s word, or says why not, as the module doc says. The reading and the signal run
    /// under the service's lock, so two stops never both send. Audited in an intent line and a
    /// result line.
    pub(super) fn stop_survivor_by(
        &self,
        id: RunId,
        survivor: Survivor,
        actor: Actor<'_>,
    ) -> AttestedStop {
        let what = survivor.what();
        let intent = json!({ "id": id.to_string(), "confirmed": true });
        self.audit
            .write(&format!("{what}-intent"), actor.intent(intent));
        let mut guard = self.lock();
        let tried = try_attested_stop(self, &mut guard, id, survivor);
        drop(guard);
        let fields = json!({
            "id": id.to_string(),
            "outcome": tried.outcome,
            "sent": tried.came_to == Attested::Sent,
            "why": cut_to(&tried.why, AUDIT_DETAIL_MAX),
        });
        self.audit
            .write(&format!("{what}-outcome"), with(&fields, tried.readings));
        AttestedStop {
            came_to: tried.came_to,
            line: tried.line,
        }
    }

    /// The three audit lines of a `stop-job`, `clear-job` or attested stop (`what` is
    /// `job-stop`, `job-clear`, `run-stop-attest` or `job-stop-attest`) that changed nothing: its
    /// id did not parse (`id` is `None`, `input` what was typed), or the retyped id did not confirm
    /// it. `extra` joins the intent line.
    fn job_console_unchanged(&self, what: &str, id: Option<RunId>, input: &str, extra: Value) {
        let input: String = input.chars().take(INPUT_KEPT).collect();
        let shown = id.map(|id| id.to_string());
        let (read, outcome) = match id {
            Some(_) => ("no: the operator did not confirm", "not-confirmed"),
            None => ("no: the input is not a run id", "not-a-run-id"),
        };
        let confirmed = id.map(|_| false);
        let intent =
            json!({ "id": shown, "input": input, "by": "console", "confirmed": confirmed });
        self.audit
            .write(&format!("{what}-intent"), with(&intent, extra));
        self.audit.write(
            &format!("{what}-evidence"),
            json!({ "id": shown, "input": input, "read": read }),
        );
        self.audit.write(
            &format!("{what}-outcome"),
            json!({ "id": shown, "input": input, "outcome": outcome }),
        );
    }

    fn reconcile_failed(&self, id: RunId, failed: FreeFailed) -> Reconciled {
        let FreeFailed {
            outcome,
            why,
            released,
        } = failed;
        self.reconcile_outcome(
            id,
            outcome,
            json!({ "reason": cut_to(&why, AUDIT_DETAIL_MAX), "released": released }),
        );
        Reconciled::Failed { why, released }
    }

    fn reconcile_outcome(&self, id: RunId, outcome: &str, fields: Value) {
        self.audit.write(
            "reconcile-outcome",
            with(&json!({ "id": id.to_string(), "outcome": outcome }), fields),
        );
    }
}

/// What `free-lock` says of the one host it reads on, in its preview.
const SINGLE_HOST: &str = "every pid and time here is read on this host only, since the service \
                           assumes only this host uses its lock root: a process on another host \
                           that uses this lock is not seen";
/// What the `free-lock` preview adds for a folder that may be the lock of a claim of this
/// service that no search can tie to a folder.
pub(super) const MAYBE_OWN: &str = "it shows no readable line while this service keeps a claim \
                                    that no search ties to a folder, so it may be that claim's \
                                    lock; `held` names that claim, whose reconcile is its way out";

/// What `free-lock` reads of a line whose `pid=` word no process on this machine can have.
const NO_SUCH_PID: &str = "its line names a pid no process on this machine can have";

/// The last `pid=` word of `text` made of digits only, whatever number it is.
fn digits_pid_word(text: &str) -> Option<&str> {
    text.split_whitespace().rev().find_map(|word| {
        word.strip_prefix("pid=")
            .filter(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// What the `free-lock` preview adds for a folder whose writer no line names.
pub(super) const IN_FLIGHT: &str = "no line here names a writer, and another process's take in \
                                    progress looks the same between making the folder and \
                                    writing its line: if one may be running, wait and type the \
                                    command again";

/// What a `free-lock` preview read: the look a confirmed free frees by, and what the console
/// shows before it asks for the folder name again.
pub(super) struct FreeLockPreview {
    pub(super) look: LockLook,
    pub(super) lines: Vec<String>,
}

/// What one confirmed `free-lock` came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum FreeLocked {
    /// The folder is gone, freed on the operator's word.
    Freed(PathBuf),
    /// Nothing changed, with why.
    Refused(String),
    /// A step failed, with what happened and what stays.
    Failed(String),
}

impl Shared {
    /// Every check `free-lock` makes of the lock folder `name` at unix second `now`, under the
    /// service's lock the caller holds, with the look it read and the readings the audit keeps;
    /// or why it refuses. It refuses a name the slots do not count, a folder gone, one that
    /// holds anything but the shapes a take or a free leaves, the folder of a live run of this
    /// service, a holder file of a claim it keeps, one of heavy-run's own folders that heavy-run's
    /// rule reads live, and a folder whose line names a process that may be its writer and still
    /// runs. A claim's folder with no holder file passes, its claim named in the readings.
    fn free_lock_checks(
        &self,
        inner: &Inner,
        name: &str,
        now: u64,
    ) -> std::result::Result<(LockLook, Value), String> {
        let read =
            panic::catch_unwind(AssertUnwindSafe(|| self.slots.look(name))).unwrap_or_else(|_| {
                LockLookRead::Refused("looking at the lock folder panicked".to_string())
            });
        let look = match read {
            LockLookRead::Found(look) => look,
            LockLookRead::NotKnown => {
                return Err(format!(
                    "{name:?} is not one of the lock folders this service's slots count as busy; \
                     `held` names each standing one by its path, and free-lock takes its last \
                     part"
                ));
            }
            LockLookRead::Gone => {
                return Err(format!(
                    "no lock folder {name} stands, so there is nothing to free"
                ));
            }
            LockLookRead::Refused(why) => return Err(why),
        };
        let slot = look.slot.display().to_string();
        let standing = Standing {
            slot: look.slot.clone(),
            holder: match &look.content {
                LockContent::Holder(text) => HolderRead::Line(text.clone()),
                _ => HolderRead::NoHolder,
            },
            modified: look.modified,
            old_route: look.old_route.clone(),
        };
        // A half-made file's text is read as a line too, so a claim its line names is seen.
        let as_line = match &look.content {
            LockContent::Part(text) | LockContent::Freeing { text, .. } => Some(Standing {
                holder: HolderRead::Line(text.clone()),
                ..standing.clone()
            }),
            LockContent::Holder(_) | LockContent::Empty => None,
        };
        // A folder with no holder file holds no run of this service, which starts a run only once
        // its holder file stands and takes a slot only under the lock this check holds; no
        // reconcile frees such a folder, so the operator's word does.
        let half_made = as_line.is_some() || matches!(look.content, LockContent::Empty);
        let mut claim: Option<Option<RunId>> = None;
        let mut maybe_own = false;
        for read in std::iter::once(&standing).chain(as_line.as_ref()) {
            match self.folder_class(inner, read, now)? {
                FolderClass::Live(id) => {
                    return Err(format!(
                        "{slot} is held by {id}, a live run of this service; it frees when that \
                         run ends"
                    ));
                }
                FolderClass::Claim(id) if half_made => claim = Some(claim.flatten().or(id)),
                FolderClass::Claim(Some(id)) => {
                    return Err(format!(
                        "{slot} is held by a claim this service keeps, of run {id}; reconcile {id} \
                         frees it, and `held` names its way out"
                    ));
                }
                FolderClass::Claim(None) => {
                    return Err(format!(
                        "{slot} is held by a claim this service keeps; `held` names that claim \
                         and its way out, a reconcile of its run"
                    ));
                }
                FolderClass::Other { maybe_own: own } => maybe_own |= own,
            }
        }
        let old_route = match &look.old_route {
            Some(OldRouteVerdict::Live) => {
                return Err(format!(
                    "{slot} is one of heavy-run's own lock folders, and heavy-run's rule reads its \
                     holder live: its wrapper, or a member of its program's group, still runs; it \
                     frees when that work ends, and free-lock frees no live lock"
                ));
            }
            Some(OldRouteVerdict::Ended) => json!("ended"),
            Some(OldRouteVerdict::Unproven(why)) => json!(format!("unproven: {why}")),
            None => Value::Null,
        };
        let writer = self.lock_writer(name, &look)?;
        let readings = json!({
            "class": if claim.is_some() { "claim-half-made" } else { "other" },
            "claim_run": claim.flatten().map(|id| id.to_string()),
            "maybe_own": maybe_own && claim.is_none(),
            "old_route": old_route,
            "writer": writer,
        });
        Ok((look, readings))
    }

    /// What `free-lock` reads of the process the line in `look`'s one file names, its last
    /// `pid=` word: the writer of a line a run service or heavy-run took, which never rewrites
    /// it. It refuses while a process with that pid started no later than that file's modified
    /// time, or while that pid cannot be read. A pid's start time reads to the microsecond and the
    /// file's time to the second, so a process that started within the second of the write counts
    /// as its writer; a reused pid starts later than the write.
    fn lock_writer(&self, name: &str, look: &LockLook) -> std::result::Result<Value, String> {
        let Some((file, text)) = look.content.file() else {
            return Ok(json!({
                "pid": null,
                "reading": "the folder holds no file, so no line names a writer",
            }));
        };
        let Some(word) = crate::heavy_run::old_format_pid(text) else {
            // A `pid=` word of digits that no pid can be, such as 0 or one past the u32 range.
            if let Some(word) = digits_pid_word(text) {
                return Ok(json!({ "pid": word, "reading": NO_SUCH_PID }));
            }
            return Ok(json!({ "pid": null, "reading": "its line names no process" }));
        };
        let Ok(pid) = i32::try_from(word) else {
            return Ok(json!({ "pid": word.to_string(), "reading": NO_SUCH_PID }));
        };
        let again = format!("type free-lock {name} attest again");
        match self.processes.start_time(pid) {
            Ok(None) => Ok(json!({
                "pid": pid,
                "reading": "no process has the pid its line names",
            })),
            Ok(Some(start)) => {
                let started = start / 1_000_000;
                match look.modified {
                    Some(modified) if started > modified => Ok(json!({
                        "pid": pid,
                        "start_time": start,
                        "modified": modified,
                        "reading": "the process with the pid its line names started after the \
                                    file was written, so it is another process",
                    })),
                    Some(modified) => Err(format!(
                        "process {pid}, which the line in {file} names, started at unix second \
                         {started}, no later than that file's modified time, unix second \
                         {modified}, so it may be the line's writer and still run; end it by hand \
                         or wait for it to end, then {again}"
                    )),
                    None => Err(format!(
                        "process {pid}, which the line in {file} names, runs, and that file's \
                         modified time cannot be read, so it may be the line's writer; end it by \
                         hand or wait for it to end, then {again}"
                    )),
                }
            }
            Err(errno) => Err(format!(
                "pid {pid} cannot be read (errno {errno}), so the writer of the line in {file} may \
                 still run; {again} later"
            )),
        }
    }

    /// The preview of `free-lock` of the lock folder `name`: every check it makes, then what it
    /// will remove with its exact bytes, the folder's clock as `held` gives it, the readings, and
    /// the one host the readings cover; or why it refuses, audited in three lines.
    pub(super) fn free_lock_preview(
        &self,
        name: &str,
    ) -> std::result::Result<FreeLockPreview, String> {
        let mut inner = self.lock();
        let now = unix_now();
        let (look, readings) = match self.free_lock_checks(&inner, name, now) {
            Ok(read) => read,
            Err(why) => {
                let reason = json!({ "reason": cut_to(&why, AUDIT_DETAIL_MAX) });
                self.free_lock_intent(name, None);
                self.free_lock_evidence(
                    name,
                    with(
                        &json!({ "read": "no: the preview refused" }),
                        reason.clone(),
                    ),
                );
                self.free_lock_outcome(name, "refused", reason);
                return Err(why);
            }
        };
        let clock = self.other_clock_line_of(&mut inner, &look.slot, now);
        let mut lines = vec![format!("free-lock {name}: {}", what_is_in(&look))];
        lines.push(match clock {
            Some(line) => format!("held says: {line}"),
            None => "held gives it no clock now".to_string(),
        });
        let writer = readings["writer"]["reading"].as_str().unwrap_or_default();
        let held_by = if readings["class"] == "claim-half-made" {
            let whose = match readings["claim_run"].as_str() {
                Some(id) => format!("the claim of run {id}"),
                None => "a claim this service keeps".to_string(),
            };
            format!(
                "no live run of this service holds it; it is the lock of {whose}, which no \
                 reconcile frees while no holder file stands, and `held` names that claim's way \
                 out once the folder is gone"
            )
        } else {
            "no live run or claim of this service holds it".to_string()
        };
        lines.push(format!(
            "checks: {held_by}; {}; {writer}",
            old_route_reading(&look)
        ));
        if readings["writer"]["pid"].is_null() {
            lines.push(IN_FLIGHT.to_string());
        }
        if readings["maybe_own"] == true {
            lines.push(MAYBE_OWN.to_string());
        }
        lines.push(format!(
            "free-lock removes {}, on your word that none of its holder's processes remain on any \
             machine; {SINGLE_HOST}",
            removes(&look)
        ));
        Ok(FreeLockPreview { look, lines })
    }

    /// Frees the lock folder `name` that `preview` read, on the operator's word, once they typed
    /// its name again: every check runs again under the service's lock, the folder must still be
    /// the one the preview read with the same bytes, and the free carries the preview's folder id,
    /// so a folder made again in its place is never removed. Audited as intent, evidence and
    /// outcome.
    pub(super) fn free_lock(&self, name: &str, preview: &FreeLockPreview) -> FreeLocked {
        let inner = self.lock();
        let now = unix_now();
        self.free_lock_intent(name, Some(true));
        let (look, readings) = match self.free_lock_checks(&inner, name, now) {
            Ok(read) => read,
            Err(why) => {
                let reason = json!({ "reason": cut_to(&why, AUDIT_DETAIL_MAX) });
                self.free_lock_evidence(
                    name,
                    with(&json!({ "read": "no: a check refused" }), reason.clone()),
                );
                self.free_lock_outcome(name, "refused", reason);
                return FreeLocked::Refused(why);
            }
        };
        let unchanged = look == preview.look;
        self.free_lock_evidence(
            name,
            with(
                &look_fields(&preview.look),
                json!({ "readings": readings, "unchanged_since_preview": unchanged }),
            ),
        );
        let again = format!("type free-lock {name} attest to see it as it is now");
        if !unchanged {
            let why = format!(
                "{} changed since the preview: {}; nothing was removed; {again}",
                look.slot.display(),
                what_is_in(&look)
            );
            let reason = json!({ "reason": cut_to(&why, AUDIT_DETAIL_MAX) });
            self.free_lock_outcome(name, "changed", reason);
            return FreeLocked::Refused(why);
        }
        let freed = panic::catch_unwind(AssertUnwindSafe(|| self.slots.free_looked(&preview.look)))
            .unwrap_or_else(|_| LockFreed::Failed("freeing the lock folder panicked".to_string()));
        drop(inner);
        let slot = preview.look.slot.clone();
        match freed {
            LockFreed::Removed => {
                self.free_lock_outcome(name, "freed", json!({ "slot": slot.to_string_lossy() }));
                self.changed.notify_all();
                FreeLocked::Freed(slot)
            }
            LockFreed::Changed => {
                let why = format!(
                    "{} went or changed between the last check and the free; nothing was \
                     removed; {again}",
                    slot.display()
                );
                let reason = json!({ "reason": cut_to(&why, AUDIT_DETAIL_MAX) });
                self.free_lock_outcome(name, "changed", reason);
                FreeLocked::Refused(why)
            }
            LockFreed::Failed(why) => {
                let reason = json!({ "reason": cut_to(&why, AUDIT_DETAIL_MAX) });
                self.free_lock_outcome(name, "failed", reason);
                FreeLocked::Failed(why)
            }
        }
    }

    /// The three audit lines of a `free-lock` of `name` whose name the operator did not type
    /// again: nothing was read for a free and nothing changed.
    pub(super) fn free_lock_unconfirmed(&self, name: &str) {
        self.free_lock_intent(name, Some(false));
        self.free_lock_evidence(name, json!({ "read": "no: the operator did not confirm" }));
        self.free_lock_outcome(name, "not-confirmed", json!({}));
    }

    /// The first audit line of every `free-lock`: the folder name as typed, and whether the
    /// retyped name confirmed it; none for a preview that refused before it asked.
    fn free_lock_intent(&self, name: &str, confirmed: Option<bool>) {
        let fields = json!({ "folder": typed_kept(name), "confirmed": confirmed });
        self.audit
            .write("free-lock-intent", Actor::Console.intent(fields));
    }

    /// The second audit line: what was read of the folder and every check's reading, or why
    /// nothing was read.
    fn free_lock_evidence(&self, name: &str, fields: Value) {
        self.audit.write(
            "free-lock-evidence",
            with(&json!({ "folder": typed_kept(name) }), fields),
        );
    }

    /// The third audit line: what the `free-lock` came to.
    fn free_lock_outcome(&self, name: &str, outcome: &str, fields: Value) {
        self.audit.write(
            "free-lock-outcome",
            with(
                &json!({ "folder": typed_kept(name), "outcome": outcome }),
                fields,
            ),
        );
    }
}

/// A typed folder name as the audit keeps it, cut to [`INPUT_KEPT`] characters.
fn typed_kept(name: &str) -> String {
    name.chars().take(INPUT_KEPT).collect()
}

/// What `look` found in its folder, with its file's exact bytes and modified time.
fn what_is_in(look: &LockLook) -> String {
    let slot = look.slot.display();
    let time = match look.modified {
        Some(modified) => format!(", modified at unix second {modified}"),
        None => ", whose modified time cannot be read".to_string(),
    };
    match &look.content {
        LockContent::Holder(text) => {
            format!("{slot} holds its holder file alone, whose bytes are {text:?}{time}")
        }
        LockContent::Part(text) => format!(
            "{slot} holds only holder.part, as a take cut off after it opened that file leaves \
             it, whose bytes are {text:?}{time}"
        ),
        LockContent::Freeing { name, text } => format!(
            "{slot} holds only {name}, as a free cut off midway leaves it, whose bytes are \
             {text:?}{time}"
        ),
        LockContent::Empty => format!(
            "{slot} holds nothing, as a take cut off between making the folder and opening its \
             file leaves it"
        ),
    }
}

/// What a free of `look` removes.
fn removes(look: &LockLook) -> String {
    let slot = look.slot.display();
    match look.content.file() {
        Some((file, _)) => format!("{file}, then the folder {slot}"),
        None => format!("the empty folder {slot}"),
    }
}

/// What heavy-run's rule reads of `look`, for the preview's checks.
fn old_route_reading(look: &LockLook) -> String {
    match &look.old_route {
        None => "it is not one of heavy-run's own lock folders".to_string(),
        Some(OldRouteVerdict::Ended) => "heavy-run's rule reads its work ended".to_string(),
        Some(OldRouteVerdict::Unproven(why)) => {
            format!("heavy-run's rule does not read it live: {why}")
        }
        Some(OldRouteVerdict::Live) => "heavy-run's rule reads it live".to_string(),
    }
}

/// The audit's fields for `look`: the folder, its id, its shape, its file and that file's exact
/// bytes, cut to the audit's bound, and its modified time.
fn look_fields(look: &LockLook) -> Value {
    let shape = match &look.content {
        LockContent::Holder(_) => "holder",
        LockContent::Part(_) => "part",
        LockContent::Freeing { .. } => "freeing",
        LockContent::Empty => "empty",
    };
    let (file, bytes) = look.content.file().map_or((None, None), |(file, text)| {
        (Some(file), Some(cut_to(text, AUDIT_DETAIL_MAX)))
    });
    json!({
        "slot": look.slot.to_string_lossy(),
        "folder_id": [look.folder.0, look.folder.1],
        "shape": shape,
        "file": file,
        "bytes": bytes,
        "modified": look.modified,
    })
}

/// The console's line for a `free-lock` of `name` that came to `freed`.
pub(super) fn free_lock_line(name: &str, freed: &FreeLocked) -> String {
    match freed {
        FreeLocked::Freed(slot) => {
            format!("free-lock {name}: freed {} on your word", slot.display())
        }
        FreeLocked::Refused(why) => format!("free-lock {name}: refused, nothing changed: {why}"),
        FreeLocked::Failed(why) => format!("free-lock {name}: {why}"),
    }
}

/// Whether `held`, a held run's recorded reason, is one the group-ended proof covers: its group
/// still had members (`group-live`), a cancel kept it (`cancelled`), or a cancel kept it while its
/// group still had members (`cancelled; group-live`). A cancel that kept it for any other reason
/// is not.
pub(super) fn group_kept(held: Option<&str>) -> bool {
    match held {
        Some(held) if held == fixture::GROUP_LIVE || held == fixture::CANCELLED => true,
        Some(held) => {
            let rest = held.strip_prefix(fixture::CANCELLED);
            rest.and_then(|rest| rest.strip_prefix("; ")) == Some(fixture::GROUP_LIVE)
        }
        None => false,
    }
}

/// Whether `held`, a held run's recorded reason, is one the output's proof covers: its output
/// stayed open after its child was reaped (`no-eof`), alone or after a cancel kept it so
/// (`cancelled; no-eof`).
pub(super) fn output_kept(held: Option<&str>) -> bool {
    match held {
        Some(held) if held == fixture::NO_EOF => true,
        Some(held) => {
            let rest = held.strip_prefix(fixture::CANCELLED);
            rest.and_then(|rest| rest.strip_prefix("; ")) == Some(fixture::NO_EOF)
        }
        None => false,
    }
}

/// Whether run `meta` is one whose processes may leave its group, a `playwright`, `knip` or
/// `vitest` run ([`Boundary::Run`]), whose kept claim no plain proof here covers. Its owner keeps
/// its slot until the whole run reads empty, and no proof here reads the whole run, so once its
/// claim is kept, by a held end or a restart, only the attested reconcile frees it. One kind is
/// left out: a run that ended cancelled, by any stop, with its slot kept for exactly `cancelled`
/// ([`run_wide_settled`]). Its owner proved the whole run empty and its output closed before it
/// ended, and kept the claim only because a cancel never affirms that no work remains, so the
/// group's proof frees it as it frees a cargo run's.
pub(super) fn run_wide_claim(meta: &Meta) -> bool {
    Boundary::of_argv(&meta.argv) == Boundary::Run && !run_wide_settled(meta)
}

/// Whether run `meta` ended cancelled with nothing but the cancel keeping its slot: its owner
/// reports such an end only once its whole run read empty and its output closed. A restart's leftover, an owner that failed and every other held reason carry another
/// text.
fn run_wide_settled(meta: &Meta) -> bool {
    meta.interrupted.is_none() && meta.held.as_deref() == Some(fixture::CANCELLED)
}

/// Why the plain reconcile of run `id`, a [`run_wide_claim`], refuses.
fn run_wide_refusal(id: RunId) -> String {
    format!(
        "it is a playwright, knip or vitest run, whose processes can leave its process group, so \
         no proof read here covers them; {}",
        checked_by_hand(id)
    )
}

/// Whether ended run `meta`'s claim has the group's plain proof to rest on: it was kept for its
/// group, with its child, group, start time, slot and lock line recorded, and no other proof.
/// The runners record a child only once it leads a group of its own, so a recorded group's number
/// is always its leader's pid. A [`run_wide_claim`] never has it.
fn group_proof_applies(meta: &Meta) -> bool {
    !run_wide_claim(meta)
        && meta.evidence.is_none()
        && group_kept(meta.held.as_deref())
        && spawn_recorded(meta.child_pid, meta.pgid, meta.child_start_time)
        && meta.slot.is_some()
        && meta.lock_line.is_some()
}

/// Whether ended run `meta`'s claim has the output's plain proof to rest on: it was kept because
/// its output stayed open, with its child, group, start time, slot and lock line recorded, and no
/// other proof. A [`run_wide_claim`] never has it.
fn output_proof_applies(meta: &Meta) -> bool {
    !run_wide_claim(meta)
        && meta.evidence.is_none()
        && output_kept(meta.held.as_deref())
        && spawn_recorded(meta.child_pid, meta.pgid, meta.child_start_time)
        && meta.slot.is_some()
        && meta.lock_line.is_some()
}

/// Whether `meta` is a run that ended under this service with its slot kept and no recorded proof
/// a plain reconcile reads, so only the attested form frees it.
fn proofless(meta: &Meta) -> bool {
    meta.interrupted.is_none()
        && meta.evidence.is_none()
        && !group_proof_applies(meta)
        && !output_proof_applies(meta)
}

/// The record word of a kept claim's evidence when its record repaired by hand parses again.
const RECORD_UNRECORDED: &str = "parses but holds no end the service recorded";

/// How run `id`'s record reads, for the evidence of a claim the service holds in memory: it does
/// not parse, it is gone, or it parses but holds no end the service recorded.
pub(super) fn record_word(inner: &Inner, id: RunId) -> &'static str {
    match inner.store.meta(id) {
        Ok(Some(_)) => RECORD_UNRECORDED,
        Ok(None) => "is gone",
        Err(_) => "does not parse",
    }
}

/// The exact lock a reconcile may free and the proof it rests on, or why the run's claim must stay
/// held. `attest` asks for the attested form: of a run a restart found live, of an ended run no
/// recorded proof covers, or of one kept for `no-eof` or for its group whose output, hold-file or
/// held-pipe reading refuses.
pub(super) fn assess(
    shared: &Shared,
    inner: &Inner,
    meta: &Meta,
    attest: bool,
) -> std::result::Result<Plan, String> {
    assess_read(shared, inner, meta, attest).map_err(Refused::why)
}

/// [`assess`], with its refusal saying which check refused.
pub(super) fn assess_read(
    shared: &Shared,
    inner: &Inner,
    meta: &Meta,
    attest: bool,
) -> std::result::Result<Plan, Refused> {
    if inner.unrecorded.contains_key(&meta.id) {
        return Err(
            "the service could not record this run's end, so its record is not evidence"
                .to_string()
                .into(),
        );
    }
    assess_claim_read(shared, inner, meta, attest)
}

/// [`assess`] without its check that the service recorded the run's end, for a claim whose
/// record was gone or could not be read at its end: `meta` is what the service holds of it in
/// memory ([`KeptUnparsed::meta`]), so it is evidence where the record on disk is not.
pub(super) fn assess_claim(
    shared: &Shared,
    inner: &Inner,
    meta: &Meta,
    attest: bool,
) -> std::result::Result<Plan, String> {
    assess_claim_read(shared, inner, meta, attest).map_err(Refused::why)
}

/// [`assess_claim`], with its refusal saying which check refused.
pub(super) fn assess_claim_read(
    shared: &Shared,
    inner: &Inner,
    meta: &Meta,
    attest: bool,
) -> std::result::Result<Plan, Refused> {
    if !meta.state.is_finished() {
        return Err(format!(
            "the run is {}, not ended; only an ended run's claim is reconciled",
            meta.state
        )
        .into());
    }
    if let Some(was) = meta.interrupted {
        return assess_restarted(shared, inner, meta, was, attest);
    }
    if attest {
        return Ok(assess_attested(shared, inner, meta)?);
    }
    if meta.evidence.is_none() && run_wide_claim(meta) {
        return Err(run_wide_refusal(meta.id).into());
    }
    let output = inner.store.output_path(meta.id);
    if meta.evidence.is_none()
        && let Some(kept) = kept_of(inner, meta, &output)
        && let (Some(pid), Some(pgid), Some(start)) =
            (meta.child_pid, meta.pgid, meta.child_start_time)
        && let (Some(slot), Some(line)) = (meta.slot.clone(), meta.lock_line.clone())
    {
        // First, since no later reading lifts it.
        if let Some(why) = without_hold_file(shared, meta.id, kept) {
            return Err(Refused::Rest(Short::Attest(why)));
        }
        let start_now = child_start_now(shared, meta)?;
        let child = Child {
            pid,
            pgid,
            start,
            start_now,
        };
        return group_ended(shared, meta, (slot, line), &child, kept);
    }
    let Some(evidence) = meta.evidence.clone() else {
        let way_out = if shared.operator_run(inner, meta) {
            format!(
                "; it is an operator job's run, so clear-job {} owns its hold",
                meta.id
            )
        } else if let Some(why) = attest_bar(meta) {
            format!("; reconcile {} attest refuses too: {why}", meta.id)
        } else {
            format!(
                "; once you checked by hand that none of the run's processes remain, type \
                 reconcile {} attest to free it on your word",
                meta.id
            )
        };
        return Err(format!(
            "no proof is recorded that the runner was never invoked, that its spawn was not \
             attempted or that it completed; the slot is held because: {}{way_out}",
            meta.held.as_deref().unwrap_or(NOT_RECORDED_FREE)
        )
        .into());
    };
    let (Some(slot), Some(line)) = (meta.slot.clone(), meta.lock_line.clone()) else {
        return Err(
            "the run's record names no exact slot and lock line, so its lock cannot be told \
             from a replacement"
                .to_string()
                .into(),
        );
    };
    if evidence.lock_line() != line {
        return Err(format!(
            "contradictory evidence: the proof names lock line {:?}, the run's record {line:?}",
            evidence.lock_line()
        )
        .into());
    }
    match &evidence {
        // A failed admission ends cancelled, with no start or child.
        SlotEvidence::RunnerNotInvoked { .. } => {
            if meta.state != State::Cancelled
                || meta.child_pid.is_some()
                || meta.started_at.is_some()
            {
                return Err(format!(
                    "contradictory evidence: the proof says the runner was never invoked, but \
                     the run is {} with a start or a child recorded",
                    meta.state
                )
                .into());
            }
        }
        // A start whose spawn was not attempted ends failed, with no start, child or exit code.
        SlotEvidence::SpawnNotAttempted { .. } => {
            if meta.state != State::Failed
                || meta.child_pid.is_some()
                || meta.started_at.is_some()
                || meta.code.is_some()
            {
                return Err(format!(
                    "contradictory evidence: the proof says spawn not attempted, but the run is \
                     {} with a start, a child or an exit code recorded",
                    meta.state
                )
                .into());
            }
        }
        SlotEvidence::RunnerCompleted { .. } => {
            if !matches!(meta.state, State::Ok | State::Failed) {
                return Err(format!(
                    "contradictory evidence: the proof says the runner completed, but the run \
                     is {}",
                    meta.state
                )
                .into());
            }
        }
    }
    Ok(Plan {
        lock: Some((slot, line)),
        evidence: json!(evidence),
        attested: false,
    })
}

/// The lock of a run a restart found live, `was`, that a reconcile may free now, or why not.
/// A run found admitting started nothing, since only the spawning write comes before a start, so
/// either form frees it on that proof; when its record names no lock line, the slot locks are
/// searched for a line in its holder form. Otherwise the plain form needs the child its record
/// names gone: its group lists empty, no process has its pid with its start time, no process
/// holds its output file, and no open copy of its hold file holds a lock, unless the run was
/// started with no hold file. The attested form takes the readings of an ended run's attested
/// form and passes only the output and hold probes on the operator's word.
fn assess_restarted(
    shared: &Shared,
    inner: &Inner,
    meta: &Meta,
    was: State,
    attest: bool,
) -> std::result::Result<Plan, Refused> {
    let (id, state) = (meta.id, meta.state);
    if shared.operator_run(inner, meta) {
        return Err(format!(
            "a restart found the run {was} and ended it {state}; no proof of what became of \
             its work survives, and no force-clear exists; it is an operator job's run, so \
             clear-job {id} owns its hold"
        )
        .into());
    }
    // The recorded line is this store's own take's bytes, whatever service id it carries.
    if let Some(line) = &meta.lock_line
        && !id.is_line_of(line, &meta.holder)
    {
        return Err(NOT_HOLDER_LINE.to_string().into());
    }
    if was == State::Admitting {
        return Ok(assess_never_spawned(shared, meta, inner.store.mine())?);
    }
    let (Some(slot), Some(line)) = (meta.slot.clone(), meta.lock_line.clone()) else {
        return Err(format!(
            "a restart found the run {was}, and its record names no exact slot and lock line, \
             so its lock cannot be told from a replacement; no command here frees it; check the \
             slot locks by hand"
        )
        .into());
    };
    if attest {
        let pid_start_now =
            attested_child_gone(shared, meta.id, meta.child_pid.zip(meta.child_start_time))?;
        let group_reused =
            meta.child_pid.is_some() && meta.child_pid == meta.pgid && pid_start_now.is_some();
        let group_empty = attested_group_empty(shared, meta.id, meta.pgid, group_reused)?;
        return Ok(Plan {
            lock: Some((slot, line)),
            evidence: json!({
                "kind": "attested",
                "attested": ATTESTED,
                "interrupted": was.as_str(),
                "child_pid": meta.child_pid,
                "pgid": meta.pgid,
                "child_start_time": meta.child_start_time,
                "group_empty": group_empty,
                "group_reused": group_reused,
                "pid_start_now": pid_start_now,
                "output_free": shared.processes.output_free(&inner.store.output_path(id)).ok(),
                "hold_free": shared.processes.hold_free(&inner.store.output_path(id)).ok(),
            }),
            attested: true,
        });
    }
    if run_wide_claim(meta) {
        return Err(format!("a restart found the run {was}; {}", run_wide_refusal(id)).into());
    }
    let start_now = child_start_now(shared, meta)?;
    let (Some(pid), Some(pgid), Some(start)) = (meta.child_pid, meta.pgid, meta.child_start_time)
    else {
        return Err(format!(
            "a restart found the run {was}, and no spawn of it was recorded (its pid, group or \
             start time is missing), so nothing shows its work ended; find its processes by \
             hand, then type reconcile {id} attest"
        )
        .into());
    };
    let child = Child {
        pid,
        pgid,
        start,
        start_now,
    };
    let output = inner.store.output_path(id);
    let kept = Kept::Restart(was, &output);
    group_ended(shared, meta, (slot, line), &child, kept)
}

/// The lock of ended run `meta`, kept with no recorded proof, that the attested form frees on the
/// operator's word, with the readings it took, or why not. The word stands in only for the
/// missing proof, so a reading that contradicts it refuses: the recorded child still has its pid
/// with its start time, or the recorded group lists members while its leader's pid is gone. A
/// claim kept for its group is freed here once its group's number went to a new process, since
/// then no proof can ever show its group empty, or once its group lists empty while a probe of
/// its output or hold file refuses. Only a lock that carries the run's
/// recorded line is released. When the record names no line, the slot locks are searched for one
/// in the run's holder form, and none found frees only the record. A claim kept for `no-eof` or
/// for its group is freed here past a held, replaced or unproven output or hold file, and past a
/// run started with no hold file, since this form exists to pass those probes once the operator
/// checked by hand; a claim kept for its group whose group lists empty and whose probes read free
/// is left to the plain form.
fn assess_attested(
    shared: &Shared,
    inner: &Inner,
    meta: &Meta,
) -> std::result::Result<Plan, String> {
    let id = meta.id;
    let on_its_proof = || {
        format!(
            "the attest form frees only a claim no recorded proof covers; type reconcile {id} to \
             free this one on its recorded proof"
        )
    };
    if meta.evidence.is_some() {
        return Err(on_its_proof());
    }
    if shared.operator_run(inner, meta) {
        return Err(format!(
            "it is an operator job's run, so clear-job {id} owns its hold"
        ));
    }
    let mine = inner.store.mine();
    if let Some(why) = attest_bar(meta) {
        return Err(why.to_string());
    }
    let pid_start_now =
        attested_child_gone(shared, meta.id, meta.child_pid.zip(meta.child_start_time))?;
    let group_reused =
        meta.child_pid.is_some() && meta.child_pid == meta.pgid && pid_start_now.is_some();
    let group_empty = attested_group_empty(shared, meta.id, meta.pgid, group_reused)?;
    let output = inner.store.output_path(id);
    // The plain form frees a claim kept for its group once its whole proof reads, so the word is
    // taken only where a reading the plain form needs refuses.
    if group_proof_applies(meta)
        && group_empty != Some(false)
        && rest_of_proof(shared, id, Kept::Group(&output)).is_ok()
    {
        return Err(on_its_proof());
    }
    let (lock, searched) = match (&meta.slot, &meta.lock_line) {
        (Some(slot), Some(line)) => (Some((slot.clone(), line.clone())), false),
        _ => match search_own_line(shared, meta, mine) {
            Ok(found) => (found, true),
            Err(e) => return Err(unsearched_refusal(id, &e)),
        },
    };
    let spawned = spawn_recorded(meta.child_pid, meta.pgid, meta.child_start_time);
    let output_free = spawned
        .then(|| shared.processes.output_free(&output).ok())
        .flatten();
    let hold_free = spawned
        .then(|| shared.processes.hold_free(&output).ok())
        .flatten();
    Ok(Plan {
        lock,
        evidence: json!({
            "kind": "attested",
            "attested": ATTESTED,
            "overrode": meta.held.as_deref().map(|held| cut_to(held, AUDIT_DETAIL_MAX)),
            "child_pid": meta.child_pid,
            "pgid": meta.pgid,
            "child_start_time": meta.child_start_time,
            "pid_start_now": pid_start_now,
            "group_empty": group_empty,
            "group_reused": group_reused,
            "output_free": output_free,
            "hold_free": hold_free,
            "searched": searched,
        }),
        attested: true,
    })
}

/// The holder the slot lock's `line` names, when it is a whole holder line in a run service's
/// form. The caller chose the line as this service's own.
fn lock_holder(line: &str) -> Option<&str> {
    super::lost_slots::line_run(line).map(|(_, holder, _)| holder)
}

/// The slot lock an attested reconcile of a run with no claim in memory frees, its slot and exact
/// line, with how the run's owner was checked against the lock's holder.
type AttestLock = ((PathBuf, String), &'static str);

/// The readings the attested form takes of run `id`, which has no record that parses and nothing
/// held in memory, as the evidence of its free and the reason it rests on the word beyond what
/// was read, or why it must refuse. The run's spawn line under `holder`, the holder its slot lock
/// names, as `Audit::spawn_of` reads it, gives its child and group, which are read as a
/// readable record's are ([`attested_child_gone`], [`attested_group_empty`]): it refuses while
/// they live. A line of another holder's run is never read. A line that names no holder, or that
/// names the holder and another epoch or none, is read and refuses while its child lives, but it
/// cannot be tied to this run, so the free names the reason [`UNMATCHED_SPAWN_LINE`].
///
/// It refuses when the audit cannot be read whole for a line that may be the run's, and says to
/// repair that line or move the audit file aside by hand, then attest again. It refuses when the
/// line's run ended here with its slot released after that line, so that line cannot vouch for
/// this lock and whose lock it is cannot be told, and says to remove the lock folder `slot` by
/// hand once no process holds it. When every file reads and no line names the run (it never
/// spawned, or its line was rotated out), nothing more can be checked, so the operator's word
/// stands alone, and the evidence names that case by its reason, [`NO_SPAWN_LINE`].
fn attested_by_spawn_line(
    shared: &Shared,
    inner: &Inner,
    id: RunId,
    holder: Option<&str>,
    slot: &Path,
) -> std::result::Result<(Value, Option<&'static str>), String> {
    let read = match holder {
        Some(holder) => shared.audit.spawn_of(id, holder, inner.store.epoch()),
        None => SpawnRead::NoneNamed,
    };
    let (spawn, spawn_line, reason) = match read {
        SpawnRead::Found(child) => (Some(child), "read", None),
        SpawnRead::Unmatched(child) => (Some(child), "read-unnamed", Some(UNMATCHED_SPAWN_LINE)),
        SpawnRead::NoneNamed => (None, "none read", Some(NO_SPAWN_LINE)),
        SpawnRead::EndedAfter => {
            let holder = holder.unwrap_or("");
            return Err(format!(
                "the audit shows run {id} of {holder} ended here with its slot released after its \
                 newest spawn line, so that line cannot vouch for this lock, and whose lock this \
                 is cannot be told: a later run of the same number may hold it; no command here \
                 frees it; once you checked by hand that no process holds it, remove the lock \
                 folder {} by hand",
                slot.display()
            ));
        }
        SpawnRead::Unreadable(why) => {
            let why = cut_to(&why, AUDIT_DETAIL_MAX);
            return Err(format!(
                "the audit cannot be read whole for its spawn line ({why}), so a check that line \
                 holds may be missed; repair that line or move the audit file aside by hand, then \
                 type reconcile {id} attest again"
            ));
        }
    };
    let (pid_start_now, group_empty, group_reused) = match spawn {
        Some((pid, pgid, start)) => {
            let pid_start_now = attested_child_gone(shared, id, Some((pid, start)))?;
            let group_reused = pid == pgid && pid_start_now.is_some();
            let group_empty = attested_group_empty(shared, id, Some(pgid), group_reused)?;
            (pid_start_now, group_empty, group_reused)
        }
        None => (None, None, false),
    };
    let output_free = spawn.and_then(|_| {
        shared
            .processes
            .output_free(&inner.store.output_path(id))
            .ok()
    });
    let evidence = json!({
        "kind": "attested",
        "attested": ATTESTED,
        "overrode": null,
        "spawn_line": spawn_line,
        "spawn_holder": holder,
        "reason": reason,
        "child_pid": spawn.map(|(pid, ..)| pid),
        "pgid": spawn.map(|(_, pgid, _)| pgid),
        "child_start_time": spawn.map(|(_, _, start)| start),
        "pid_start_now": pid_start_now,
        "group_empty": group_empty,
        "group_reused": group_reused,
        "output_free": output_free,
        "searched": true,
    });
    Ok((evidence, reason))
}

/// The start time the process table gives the pid of run `id`'s recorded child, `child` (its pid
/// and start time), now, or why the attested form must refuse: that pid still has the recorded
/// start time, so the child still runs, or the pid cannot be read. `None` when no child is
/// recorded or its pid is gone.
fn attested_child_gone(
    shared: &Shared,
    id: RunId,
    child: Option<(i32, u64)>,
) -> std::result::Result<Option<u64>, String> {
    match child {
        Some((pid, start)) if pid > 1 => match shared.processes.start_time(pid) {
            Ok(Some(now)) if now == start => Err(format!(
                "the run's child, pid {pid} with its recorded start time, still runs; \
                 {KILL_FIRST}, then type reconcile {id} attest again"
            )),
            Ok(now) => Ok(now),
            Err(errno) => Err(format!(
                "pid {pid} cannot be read (errno {errno}), so the run's child may still run; \
                 type reconcile {id} attest again later"
            )),
        },
        _ => Ok(None),
    }
}

/// Whether run `id`'s recorded group, `pgid`, lists empty now, or why the attested form must
/// refuse: it still lists members, or it cannot be read whole. `None` when no group is recorded.
/// `reused` says the group's leader was the run's child and its pid now has another start time,
/// so the members listed now are of the new process's group, not the run's.
fn attested_group_empty(
    shared: &Shared,
    id: RunId,
    pgid: Option<i32>,
    reused: bool,
) -> std::result::Result<Option<bool>, String> {
    let Some(pgid) = pgid.filter(|pgid| *pgid > 1) else {
        return Ok(None);
    };
    match shared.processes.group_is_empty(pgid) {
        Some(true) => Ok(Some(true)),
        Some(false) if reused => Ok(Some(false)),
        Some(false) => Err(format!(
            "process group {pgid} still lists members, so some of the run's work may still run; \
             {KILL_FIRST}, then type reconcile {id} attest again"
        )),
        None => Err(format!(
            "process group {pgid} cannot be read whole, so some of the run's work may still run; \
             type reconcile {id} attest again later"
        )),
    }
}

/// Why a reconcile of run `id` refuses when this store never gave out its number: no run of this
/// service has it, so a slot lock that names it is another holder's, such as another run
/// service's on the same disk, and that holder frees it. A holder that no longer runs frees
/// nothing, so the lock in `slot`, when a search found one, is named with its way out
/// ([`super::lost_slots::dead_holder_way_out`]).
fn never_given_out(id: RunId, slot: Option<&Path>) -> String {
    let refused = format!(
        "this service never gave out run {id}, so it has no such run; a slot lock that names it \
         is another holder's, such as another run service's on the same disk, and frees when \
         that holder ends, if it still runs"
    );
    match slot {
        Some(slot) => format!(
            "{refused}; reconcile does not free it; {}",
            super::lost_slots::dead_holder_way_out(slot)
        ),
        None => format!("{refused}; no command here frees it"),
    }
}

/// Why the attested form can never free ended run `meta`'s claim, whatever is read later: its
/// recorded lock line is not in its holder form, or the record names a line but no slot. The
/// recorded line is this store's own take's bytes, so any service id it carries is this store's,
/// of now or of before a replaced id ([`RunId::is_line_of`]).
fn attest_bar(meta: &Meta) -> Option<&'static str> {
    match (&meta.slot, &meta.lock_line) {
        (_, Some(line)) if !meta.id.is_line_of(line, &meta.holder) => Some(NOT_HOLDER_LINE),
        (None, Some(_)) => Some(LINE_NO_SLOT),
        _ => None,
    }
}

/// The slot lock whose line is a whole holder line of run `meta` that `mine` owns, found by a
/// search of every slot lock, or none; or why the search could not read every lock. A line with
/// another service's id is never this run's.
fn search_own_line(
    shared: &Shared,
    meta: &Meta,
    mine: Mine,
) -> std::result::Result<Option<(PathBuf, String)>, SearchError> {
    let owns = |line: &str| meta.id.owns_line(line, &meta.holder, mine);
    let panicked = || SearchError::unnamed("searching the slot locks panicked".to_string());
    panic::catch_unwind(AssertUnwindSafe(|| shared.slots.search_line(&owns)))
        .unwrap_or_else(|_| Err(panicked()))
}

/// The attested reconcile's refusal of run `id`, whose record names no lock line, when the slot
/// locks cannot be searched for one: the search's error, and `free-lock` of each folder that
/// error names. With none named, it points to `held` alone, which names each folder that stands and
/// its way out.
fn unsearched_refusal(id: RunId, e: &SearchError) -> String {
    let head = format!(
        "the run's record names no lock line, and the slot locks cannot be searched for one in \
         its holder form: {e}"
    );
    if e.folders.is_empty() {
        return format!(
            "{head}; that error names no lock folder, so read `held` at this service's console, \
             which lists every lock folder that stands and its way out; then type reconcile {id} \
             attest again, or type it again once the locks can be read"
        );
    }
    let tail = format!(
        "at a shell with no console, remove that folder by hand; then type reconcile {id} attest \
         again, which then frees the record; otherwise type it again once the locks can be read"
    );
    let frees: Vec<String> = e
        .folders
        .iter()
        .map(|folder| {
            let name = folder.file_name().map_or_else(
                || folder.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            );
            format!("`free-lock {name} attest`")
        })
        .collect();
    format!(
        "{head}; if a lock folder named there stands with no holder file, once you checked that no \
         run is taking it, {} at this service's console frees it on your word after the checks it \
         can make; {tail}",
        frees.join(" or ")
    )
}

/// The start time the process table gives the pid of run `meta`'s recorded child now, or why a
/// reconcile must refuse: that pid still has the recorded start time, so the child lives, or the
/// pid cannot be read. A pid with another start time is another process.
fn child_start_now(shared: &Shared, meta: &Meta) -> std::result::Result<Option<u64>, String> {
    let id = meta.id;
    match (meta.child_pid, meta.child_start_time) {
        (Some(pid), Some(start)) if pid > 1 => match shared.processes.start_time(pid) {
            Ok(Some(now)) if now == start => Err(format!(
                "the run's child, pid {pid} with its recorded start time, still lives; wait for \
                 it to end, then type reconcile {id} again"
            )),
            Ok(now) => Ok(now),
            Err(errno) => Err(format!(
                "pid {pid} cannot be read (errno {errno}), so the run's child may still live; \
                 type reconcile {id} again later"
            )),
        },
        _ => Ok(None),
    }
}

/// Why a run's slot was kept, as the group's proof reads it. Each kind's output file is at its
/// path, with the run's hold file beside it.
#[derive(Clone, Copy)]
pub(super) enum Kept<'a> {
    /// The run ended with its slot kept for its group.
    Group(&'a Path),
    /// The run ended with its slot kept because its output stayed open (`no-eof`), with the read
    /// end of its held pipe when this service keeps one.
    Output(&'a Path, Option<&'a KeptPipe>),
    /// A restart found the run live in this state.
    Restart(State, &'a Path),
}

impl<'a> Kept<'a> {
    /// The run's output file, with its hold file beside it.
    fn output(self) -> &'a Path {
        match self {
            Kept::Group(output) | Kept::Output(output, _) | Kept::Restart(_, output) => output,
        }
    }

    /// Why no reading can complete this kind's proof for run `id` when the run was started with
    /// no hold file, or `None` when an older proof still stands for it: a run a restart found live
    /// keeps the output's proof alone, and a run kept for `no-eof` whose held pipe this service
    /// keeps keeps the pipe's.
    fn without_hold(self, id: RunId) -> Option<String> {
        match self {
            Kept::Restart(..) | Kept::Output(_, Some(_)) => None,
            Kept::Output(_, None) => Some(format!("{PIPE_GONE}; {}", checked_by_hand(id))),
            Kept::Group(_) => Some(format!("{NO_HOLD_FILE}; {}", checked_by_hand(id))),
        }
    }
}

/// How run `meta`'s claim is kept, as the proof of its child's end reads it, with its output file
/// at `output`: a run a restart found spawning or running, or one that ended with its slot kept
/// for `no-eof` or for its group. `None` for every other claim.
pub(super) fn kept_of<'a>(inner: &'a Inner, meta: &Meta, output: &'a Path) -> Option<Kept<'a>> {
    if run_wide_claim(meta) {
        return None;
    }
    let held = meta.held.as_deref();
    match meta.interrupted {
        Some(was @ (State::Spawning | State::Running)) => Some(Kept::Restart(was, output)),
        Some(_) => None,
        None if output_kept(held) => Some(Kept::Output(output, inner.held_pipes.get(&meta.id))),
        None if group_kept(held) => Some(Kept::Group(output)),
        None => None,
    }
}

/// The attested form's way out for run `id` once the operator checked by hand.
fn checked_by_hand(id: RunId) -> String {
    format!(
        "once you checked by hand (lsof on the run's folder, and the process list) that no process \
         of the run remains, type reconcile {id} attest to free it on your word"
    )
}

/// What one probe of a file the run's child inherited, its output or its hold file, reads now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Reading {
    /// No open copy of it holds a lock.
    Free,
    /// A process keeps a lock on it.
    Held,
    /// The probe failed for a cause a later read may not have, such as too many open files.
    Unread(String),
    /// The file at the path is not shown to be the one the child got: it was replaced, or the
    /// identity file is missing or does not parse. No later reading changes that.
    Unproven(String),
    /// The identity file records no hold file, so the run was started without one.
    Absent,
}

impl Reading {
    /// The reading a probe's answer gives.
    pub(super) fn of(probe: std::result::Result<bool, String>) -> Self {
        use crate::heavy_queue::command_runner::{
            HOLD_ID_ABSENT, HOLD_REPLACED, OUTPUT_ID_MISSING, OUTPUT_ID_UNPARSED, OUTPUT_REPLACED,
        };
        match probe {
            Ok(true) => Self::Free,
            Ok(false) => Self::Held,
            Err(e) if e == HOLD_ID_ABSENT => Self::Absent,
            Err(e)
                if [
                    OUTPUT_REPLACED,
                    OUTPUT_ID_MISSING,
                    OUTPUT_ID_UNPARSED,
                    HOLD_REPLACED,
                ]
                .contains(&e.as_str()) =>
            {
                Self::Unproven(e)
            }
            Err(e) => Self::Unread(e),
        }
    }
}

/// Why the rest of a claim's proof, beside its child and its group, does not hold now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Short {
    /// A process still keeps the run's output or hold file locked, or its held pipe open: the
    /// tick frees the claim by itself once that process ends.
    Waits(String),
    /// A probe failed; the tick reads it again, and a later read may pass.
    Unread(String),
    /// No later reading completes the proof, so only the attested reconcile frees the claim.
    Attest(String),
}

impl Short {
    /// What the console says of it.
    pub(super) fn why(self) -> String {
        match self {
            Short::Waits(why) | Short::Unread(why) | Short::Attest(why) => why,
        }
    }

    /// How far it is from a free: a wait, then a probe to read again, then the operator's word.
    fn rank(&self) -> u8 {
        match self {
            Short::Waits(_) => 0,
            Short::Unread(_) => 1,
            Short::Attest(_) => 2,
        }
    }
}

/// Why a reconcile refuses a run's claim, by the check that refused it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Refused {
    /// The rest of the proof, beside the child and its group, reads short ([`rest_of_proof`]), or
    /// the run was started with no hold file and its kind has no older proof
    /// ([`without_hold_file`]).
    Rest(Short),
    /// Any other refusal: a check before the rest of the proof, the attested path, or a check of
    /// the recorded evidence.
    Other(String),
}

impl Refused {
    /// What the console says of it.
    pub(super) fn why(self) -> String {
        match self {
            Refused::Rest(short) => short.why(),
            Refused::Other(why) => why,
        }
    }
}

impl From<String> for Refused {
    fn from(why: String) -> Self {
        Refused::Other(why)
    }
}

/// What the rest of a claim's proof read, for its evidence.
#[derive(Debug, Clone, Copy)]
pub(super) struct Rest {
    /// The hold probe read free, or `None` for a run started with no hold file whose older proof
    /// stands ([`Kept::without_hold`]).
    hold_free: Option<bool>,
    /// The held pipe read end of file, or `None` when this service keeps no read end of it.
    pipe_eof: Option<bool>,
}

/// What the probe of a file the run's child inherited refuses with, beside the rest of the proof:
/// `what` names the file.
fn refused_by(reading: Reading, what: &str, held: String, id: RunId) -> Option<Short> {
    let wait = format!(
        "wait for it to end, then type reconcile {id} again; if it is none of the run's, check by \
         hand, then type reconcile {id} attest"
    );
    match reading {
        Reading::Free => None,
        Reading::Held => Some(Short::Waits(format!("{held}; {wait}"))),
        Reading::Unread(e) => Some(Short::Unread(format!(
            "{e}, so a process may still hold {what}; type reconcile {id} again later, or check by \
             hand, then type reconcile {id} attest"
        ))),
        Reading::Unproven(e) => Some(Short::Attest(format!(
            "{e}, so a process may still hold {what}; check by hand, then type reconcile {id} \
             attest"
        ))),
        Reading::Absent => Some(Short::Attest(format!(
            "{}; {}",
            crate::heavy_queue::command_runner::HOLD_ID_ABSENT,
            checked_by_hand(id)
        ))),
    }
}

/// The rest of run `id`'s proof that its child's work is gone, beside its pid and its group, read
/// now: no process holds its output file, no open copy of its hold file holds a lock, and, for a
/// run kept for `no-eof` whose held pipe this service keeps, that pipe reads end of file. So
/// where this service keeps the pipe's read end, its end of file is needed beside the hold file;
/// where it keeps none, the hold file stands in for it. A run started with no hold file keeps
/// the older proof its kind has, or none ([`Kept::without_hold`]). Every probe is read, and the
/// refusal is the first of the gravest kind, so a reason no wait lifts is never hidden behind
/// one that does.
pub(super) fn rest_of_proof(
    shared: &Shared,
    id: RunId,
    kept: Kept<'_>,
) -> std::result::Result<Rest, Short> {
    let output = kept.output();
    let mut shorts = Vec::new();
    let read = Reading::of(shared.processes.output_free(output));
    shorts.extend(refused_by(read, "it", OUTPUT_HELD.to_string(), id));
    let pipe_eof = match kept {
        Kept::Output(_, Some(pipe)) => match pipe.at_eof() {
            Ok(eof) => {
                if !eof {
                    shorts.push(Short::Waits(format!(
                        "{PIPE_HELD}; wait for it to end, then type reconcile {id} again; if it \
                         is none of the run's, check by hand, then type reconcile {id} attest"
                    )));
                }
                Some(eof)
            }
            Err(e) => {
                shorts.push(Short::Unread(format!(
                    "the run's held pipe cannot be read ({e}), so a process may still keep it; \
                     type reconcile {id} again later, or check by hand, then type reconcile {id} \
                     attest"
                )));
                None
            }
        },
        Kept::Group(_) | Kept::Output(_, None) | Kept::Restart(..) => None,
    };
    let hold_free = match Reading::of(shared.processes.hold_free(output)) {
        Reading::Absent => {
            shorts.extend(kept.without_hold(id).map(Short::Attest));
            None
        }
        read => {
            let free = read == Reading::Free;
            let path = crate::heavy_queue::store::hold_path(output);
            let held = format!("{HOLD_HELD}: {}", path.display());
            shorts.extend(refused_by(read, "its hold file", held, id));
            Some(free)
        }
    };
    let worst = shorts.into_iter().reduce(|worst, next| {
        if next.rank() > worst.rank() {
            next
        } else {
            worst
        }
    });
    match worst {
        Some(short) => Err(short),
        None => Ok(Rest {
            hold_free,
            pipe_eof,
        }),
    }
}

/// Why no reading can complete run `id`'s proof, read before any other since nothing later lifts
/// it: the run was started with no hold file and its kind `kept` has no older proof
/// ([`Kept::without_hold`]). `None` otherwise, whatever the hold file reads.
pub(super) fn without_hold_file(shared: &Shared, id: RunId, kept: Kept<'_>) -> Option<String> {
    match Reading::of(shared.processes.hold_free(kept.output())) {
        Reading::Absent => kept.without_hold(id),
        _ => None,
    }
}

/// The plain proof that run `meta`'s recorded `child` is gone, read now: no process has its pid
/// with its start time (already read into `child`), its group lists empty, and the rest of the
/// proof holds ([`rest_of_proof`]). `lock` is the run's exact slot and lock line. `kept` says why
/// the slot was kept. A group that lists members names the attested form only once its leader's
/// pid has another start time, since only then are the members not the run's.
fn group_ended(
    shared: &Shared,
    meta: &Meta,
    lock: (PathBuf, String),
    child: &Child,
    kept: Kept<'_>,
) -> std::result::Result<Plan, Refused> {
    let id = meta.id;
    let Child {
        pid,
        pgid,
        start,
        start_now,
    } = *child;
    if pid <= 1 || pgid <= 1 {
        return Err(match kept {
            Kept::Output(..) | Kept::Restart(..) => format!(
                "the recorded pid {pid} or group {pgid} cannot be a run's child; check by hand, \
                 then type reconcile {id} attest"
            ),
            Kept::Group(_) => format!(
                "the recorded pid {pid} or group {pgid} cannot be a run's child; no command here \
                 frees it; check the slot locks by hand"
            ),
        }
        .into());
    }
    match shared.processes.group_is_empty(pgid) {
        Some(true) => {}
        Some(false) => {
            return Err(if start_now.is_some() && pid == pgid {
                format!(
                    "process group {pgid} still lists members, but its leader's pid {pid} now has \
                     another start time, so the kernel gave the group's number to a new process \
                     and the members are not the run's; check them by hand, then type reconcile \
                     {id} attest"
                )
            } else {
                format!(
                    "process group {pgid} still lists members; wait for them to end, then type \
                     reconcile {id} again"
                )
            }
            .into());
        }
        None => {
            return Err(format!(
                "process group {pgid} cannot be read whole; type reconcile {id} again later"
            )
            .into());
        }
    }
    let rest = rest_of_proof(shared, id, kept).map_err(Refused::Rest)?;
    let evidence = match kept {
        Kept::Restart(was, _) => json!({
            "kind": "restart-group-ended",
            "interrupted": was.as_str(),
            "child_pid": pid,
            "pgid": pgid,
            "child_start_time": start,
            "group_empty": true,
            "pid_start_now": start_now,
            "output_free": true,
            "hold_free": rest.hold_free,
        }),
        Kept::Output(_, Some(_)) => json!({
            "kind": "held-output-free",
            "held": meta.held,
            "child_pid": pid,
            "pgid": pgid,
            "child_start_time": start,
            "pid_start_now": start_now,
            "group_empty": true,
            "output_free": true,
            "pipe_eof": rest.pipe_eof,
            "hold_free": rest.hold_free,
        }),
        // The hold file stood in for the held pipe, whose read end this service does not keep.
        Kept::Output(_, None) => json!({
            "kind": "held-file-free",
            "held": meta.held,
            "child_pid": pid,
            "pgid": pgid,
            "child_start_time": start,
            "pid_start_now": start_now,
            "group_empty": true,
            "output_free": true,
            "hold_free": rest.hold_free,
            "pipe_eof": rest.pipe_eof,
        }),
        Kept::Group(_) => json!({
            "kind": "held-group-ended",
            "held": meta.held,
            "child_pid": pid,
            "pgid": pgid,
            "child_start_time": start,
            "group_empty": true,
            "pid_start_now": start_now,
            "output_free": true,
            "hold_free": rest.hold_free,
        }),
    };
    Ok(Plan {
        lock: Some(lock),
        evidence,
        attested: false,
    })
}

/// What a reading of run `id`'s kept held pipe says now.
fn pipe_reading(inner: &Inner, id: RunId) -> String {
    match inner.held_pipes.get(&id).map(KeptPipe::at_eof) {
        None => "this service keeps no read end of the run's held pipe, so its end of file \
                 cannot be read"
            .to_string(),
        Some(Ok(true)) => "the run's held pipe reads end of file now".to_string(),
        Some(Ok(false)) => "a process keeps the run's held pipe open now".to_string(),
        Some(Err(e)) => format!("the run's held pipe cannot be read: {e}"),
    }
}

/// The lock of run `meta`, which a restart found admitting, so it started nothing: the lock
/// its record names, or the one a search of the slot locks finds with a line in its holder form,
/// or none when no lock carries such a line that `mine` owns.
fn assess_never_spawned(
    shared: &Shared,
    meta: &Meta,
    mine: Mine,
) -> std::result::Result<Plan, String> {
    let id = meta.id;
    let (lock, searched) = match (&meta.slot, &meta.lock_line) {
        (Some(slot), Some(line)) => (Some((slot.clone(), line.clone())), false),
        (_, None) => match search_own_line(shared, meta, mine) {
            Ok(found) => (found, true),
            Err(e) => {
                return Err(format!(
                    "a restart found the run admitting before its lock line was recorded, and \
                     the slot locks cannot be searched for its line: {e}; type reconcile {id} \
                     again once they can be read"
                ));
            }
        },
        (None, Some(_)) => {
            return Err(
                "a restart found the run admitting, and its record names a lock line but no \
                 slot; no command here frees it; check the slot locks by hand"
                    .to_string(),
            );
        }
    };
    Ok(Plan {
        lock,
        evidence: json!({
            "kind": "restart-never-spawned",
            "interrupted": State::Admitting.as_str(),
            "searched": searched,
        }),
        attested: false,
    })
}

/// One attested stop of `survivor` run `id` under `inner`, the service's held lock: the checks,
/// then one reading of the recorded leader's start time and, only when it is the recorded one,
/// one SIGTERM to its group through [`Processes::terminate_group`].
fn try_attested_stop(shared: &Shared, inner: &mut Inner, id: RunId, survivor: Survivor) -> StopTry {
    let refused = |why: String, readings: Value| StopTry {
        came_to: Attested::Refused,
        outcome: "refused",
        line: format!("{id}: refused, nothing sent: {why}"),
        why,
        readings,
    };
    let meta = match inner.store.meta(id) {
        Ok(Some(meta)) => meta,
        Ok(None) => return refused(format!("there is no run {id}"), json!({})),
        Err(e) => return refused(set_aside_act(id, &e), json!({})),
    };
    let mut readings = json!({
        "state": meta.state.as_str(),
        "interrupted": meta.interrupted.map(State::as_str),
        "pid": meta.child_pid,
        "pgid": meta.pgid,
        "recorded_start": meta.child_start_time,
        "start_now": null,
        "read_errno": null,
    });
    let (pid, pgid, start) = match survivor_spawn(shared, inner, &meta, survivor) {
        Ok(spawn) => spawn,
        Err(why) => return refused(why, readings),
    };
    if inner.attested_stops.contains(&id) {
        return StopTry {
            came_to: Attested::Already,
            outcome: "already-sent",
            line: format!(
                "{id}: one attested SIGTERM was already sent to group {pgid} while this service \
                 runs; nothing was sent now; after another restart this form may send one again"
            ),
            why: "one attested SIGTERM was already sent while this service runs".to_string(),
            readings,
        };
    }
    let signal = term_on_reading(shared.processes.start_time(pid), start, pgid, |pgid| {
        shared.processes.terminate_group(pgid)
    });
    match signal {
        Signal::Sent | Signal::SendFailed(_) => readings["start_now"] = json!(start),
        Signal::Other(now) => readings["start_now"] = json!(now),
        Signal::Unread(errno) => readings["read_errno"] = json!(errno),
        Signal::Gone => {}
    }
    let none_left = |found: String| {
        format!(
            "{found}, so nothing proves that group {pgid} is still the run's: any members it lists \
             now may be a new process's; only a check by hand can stop them, and {} once they are \
             gone",
            survivor.frees(id)
        )
    };
    // A whole run's claim is never freed by the tick: no proof it reads covers the whole run.
    let freed = if survivor == Survivor::Run && run_wide_claim(&meta) {
        format!(
            "the tick never frees a playwright, knip or vitest run: {} once every process of the \
             run has ended",
            survivor.frees(id)
        )
    } else {
        format!(
            "the tick frees {} once the group has ended",
            survivor.kept()
        )
    };
    match signal {
        Signal::Sent => {
            inner.attested_stops.insert(id);
            StopTry {
                came_to: Attested::Sent,
                outcome: "sigterm-sent",
                line: format!(
                    "{id}: sent group {pgid} one SIGTERM on your word: its leader, pid {pid}, \
                     still had its recorded start time {start}; no SIGKILL follows from this form, \
                     and nothing is freed here: {freed}"
                ),
                why: format!("pid {pid} still had its recorded start time {start}"),
                readings,
            }
        }
        Signal::SendFailed(errno) => StopTry {
            outcome: "kill-failed",
            ..refused(
                format!("killpg failed (errno {errno}); no signal was sent"),
                readings,
            )
        },
        Signal::Gone => refused(
            none_left(format!("its leader, pid {pid}, is gone")),
            readings,
        ),
        Signal::Other(now) => refused(
            none_left(format!(
                "pid {pid} now has start time {now}, not the recorded {start}, so it is another \
                 process"
            )),
            readings,
        ),
        Signal::Unread(errno) => refused(
            format!(
                "pid {pid} cannot be read (errno {errno}), so nothing shows it is still the run's \
                 leader; try again later"
            ),
            readings,
        ),
    }
}

/// The recorded pid, group and start time of `survivor` run `meta` that an attested stop may
/// signal, or why it may not: it is the other kind, this service still runs it, no restart found
/// it live, or its record names no spawn whose pid leads its group.
fn survivor_spawn(
    shared: &Shared,
    inner: &Inner,
    meta: &Meta,
    survivor: Survivor,
) -> std::result::Result<(i32, i32, u64), String> {
    let id = meta.id;
    match (survivor, shared.operator_run(inner, meta)) {
        (Survivor::Run, true) => {
            return Err(format!(
                "run {id} is an operator job's run; stop-job {id} attest reaches one a restart left"
            ));
        }
        (Survivor::Job, false) => {
            return Err(format!(
                "run {id} is not an operator job's run; stop-run {id} attest reaches a run a \
                 restart left"
            ));
        }
        _ => {}
    }
    if inner.unrecorded.contains_key(&id) {
        return Err(format!(
            "this service ran run {id} and could not record its end, so no process of it runs \
             here and no restart left it"
        ));
    }
    let owned = match survivor {
        Survivor::Run => {
            inner.live.contains(&id)
                || (meta.interrupted.is_none()
                    && matches!(
                        meta.state,
                        State::Admitting | State::Spawning | State::Running
                    ))
        }
        Survivor::Job => {
            inner.job_thread == Some(id)
                || inner.job_control.as_ref().is_some_and(|(of, _)| *of == id)
                || inner.operator.as_ref().is_some_and(|active| {
                    active.id == id && matches!(active.phase, operator_job::Phase::Live { .. })
                })
        }
    };
    let plain = survivor.plain();
    if owned {
        return Err(format!(
            "this service runs run {id} itself, so {plain} {id} stops it, with the full proof and \
             its SIGKILL; the attested form is only for one a restart left"
        ));
    }
    let state = meta.state;
    match meta.interrupted {
        Some(State::Spawning | State::Running) => {}
        Some(was) => {
            return Err(format!(
                "a restart found run {id} {was}, so it started nothing; nothing is stopped"
            ));
        }
        None if state == State::Queued => {
            return Err(format!(
                "run {id} is queued, so it has no process; nothing is stopped"
            ));
        }
        None => {
            return Err(format!(
                "run {id} is {state}, and no restart found it live; the attested stop reaches only \
                 a run a restart found spawning or running"
            ));
        }
    }
    let (Some(pid), Some(pgid), Some(start)) = (meta.child_pid, meta.pgid, meta.child_start_time)
    else {
        return Err(format!(
            "no spawn of run {id} was recorded (its pid, group or start time is missing), so \
             nothing ties a process group to it; find its processes by hand"
        ));
    };
    if pid <= 1 || pgid != pid {
        return Err(format!(
            "the record names pid {pid} and group {pgid}, not a group its pid leads, so no reading \
             of the pid proves the group"
        ));
    }
    let own = i32::try_from(std::process::id()).unwrap_or(i32::MAX);
    // SAFETY: getpgrp takes no arguments.
    if pid == own || pgid == unsafe { libc::getpgrp() } {
        return Err(format!("group {pgid} is the service's own"));
    }
    Ok((pid, pgid, start))
}

/// A run id as `r<N>` or `<N>`.
fn parse_run_id(text: &str) -> Option<RunId> {
    let text = text.trim();
    let number = text.strip_prefix('r').unwrap_or(text);
    number.parse().ok().map(RunId)
}

/// The console's line for a reconcile of run `id` that came to `reconciled`.
pub(super) fn describe(id: RunId, reconciled: &Reconciled) -> String {
    match reconciled {
        Reconciled::Released {
            freed_now,
            attested,
            recorded,
            unchecked,
            untied,
        } => {
            let word = if *attested { " on your word" } else { "" };
            let none = "no record was written, since none can be read";
            let mut line = match (*freed_now, *recorded) {
                (true, true) => format!("{id}: released its lock and recorded it free{word}"),
                (false, true) => {
                    format!("{id}: its lock no longer carried the run's line; recorded free{word}")
                }
                (true, false) => format!("{id}: released its lock{word}; {none}"),
                (false, false) => {
                    format!("{id}: its lock no longer carried the run's line{word}; {none}")
                }
            };
            if *unchecked {
                line.push_str("; ");
                line.push_str(NO_PROCESS_READ);
            }
            if *untied {
                line.push_str("; ");
                line.push_str(UNTIED_SPAWN_LINE);
            }
            line
        }
        Reconciled::AlreadyReleased => {
            format!("{id}: already recorded free; nothing changed")
        }
        Reconciled::Refused(why) => format!("{id}: refused, nothing changed: {why}"),
        Reconciled::Failed { why, .. } => format!("{id}: {why}"),
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::os::fd::OwnedFd;

    use super::*;

    #[test]
    fn a_null_or_redirected_input_is_not_a_terminal() {
        let null = File::open("/dev/null").unwrap();
        assert!(!input_is_terminal(&null));
        let file = tempfile::tempfile().unwrap();
        assert!(!input_is_terminal(&file));
        let (one, _other) = UnixStream::pair().unwrap();
        assert!(!input_is_terminal(&OwnedFd::from(one)));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_pseudo_terminal_is_a_terminal() {
        use std::os::fd::FromRawFd;
        use std::ptr;

        let mut size = libc::winsize {
            ws_row: 24,
            ws_col: 80,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let (mut master, mut slave) = (-1, -1);
        // SAFETY: every pointer is to a live local or null, as openpty(3) allows; Apple's openpty
        // takes the settings and size as `*mut` and only reads them.
        let rc = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                ptr::null_mut(),
                ptr::null_mut::<libc::termios>(),
                &mut size,
            )
        };
        assert_eq!(rc, 0, "openpty: {}", io::Error::last_os_error());
        // SAFETY: openpty succeeded, so both are open descriptors owned by nobody else.
        let (master, slave) =
            unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
        assert!(input_is_terminal(&slave));
        drop((master, slave));
    }

    #[test]
    fn a_run_id_reads_with_or_without_its_r() {
        assert_eq!(parse_run_id("r12"), Some(RunId(12)));
        assert_eq!(parse_run_id(" 12 "), Some(RunId(12)));
        assert_eq!(parse_run_id("r"), None);
        assert_eq!(parse_run_id("r1x"), None);
    }

    /// A stand-in for the SIGTERM that must never be reached.
    fn never_sent(pgid: i32) -> std::result::Result<(), i32> {
        panic!("a SIGTERM went to group {pgid}");
    }

    /// A stand-in for the SIGTERM that takes it.
    fn taken(_: i32) -> std::result::Result<(), i32> {
        Ok(())
    }

    /// A stand-in for the SIGTERM that the kernel refuses.
    fn refused_send(_: i32) -> std::result::Result<(), i32> {
        Err(libc::EPERM)
    }

    #[test]
    fn the_attested_sigterm_goes_only_on_a_reading_that_is_the_recorded_start() {
        const START: u64 = 1_800_000_000_000_000;
        assert_eq!(
            term_on_reading(Ok(Some(START)), START, 4242, taken),
            Signal::Sent
        );
        assert_eq!(
            term_on_reading(Ok(Some(START)), START, 4242, refused_send),
            Signal::SendFailed(libc::EPERM)
        );
        // A reading that fails, a gone leader and another start time send nothing.
        assert_eq!(
            term_on_reading(Err(libc::EPERM), START, 4242, never_sent),
            Signal::Unread(libc::EPERM)
        );
        assert_eq!(
            term_on_reading(Ok(None), START, 4242, never_sent),
            Signal::Gone
        );
        assert_eq!(
            term_on_reading(Ok(Some(START + 1)), START, 4242, never_sent),
            Signal::Other(START + 1)
        );
    }
}
