//! Operator jobs: a job the operator's config declares whole, which a named requester starts by
//! name. The first one is the gate.
//!
//! # The config
//!
//! An operator is a requester bound to no worktree. `[operators.<name>]` names the session and
//! the card its notices go to, and the file issuer makes it a secret file. A lane is known by its
//! own folder instead, and no lane may have an operator's name.
//!
//! `[operator_jobs.<name>]` declares one job whole:
//!
//! ```text
//! [operators.orch]
//! session = "orch-session"
//! card = "orch-card"
//!
//! [operator_jobs.gate]
//! cwd = "/Users/u/repo/lanes/wt-batch3"
//! argv = ["cargo", "xtask", "ci-job", "changed", "--base", "origin/main"]
//! requesters = ["orch"]
//! marker = "/Volumes/FixtureDisk/gate-e2e-running"
//! max_secs = 10800
//! [operator_jobs.gate.env]
//! CASCADE_SCRATCH_ROOT = "/Volumes/FixtureDisk"
//! CARGO_TARGET_DIR = "/Volumes/FixtureDisk/hylla-build-wt-batch3"
//! ```
//!
//! - `cwd`: the absolute folder the job starts in.
//! - `argv`: the program, then its arguments. The program is `cargo`, which means the config's
//!   own `cargo`, or an absolute path.
//! - `env`: fixed values the job's environment gets. `PATH` is never one: it comes from the
//!   config's `path`. Nor is [`JOB_MARKER_ENV`]: it comes from `marker`.
//! - `marker`: optional. A file the job itself writes while it works. Its absence is part of the
//!   job's end. The job's program gets its path in [`JOB_MARKER_ENV`], so the program can check
//!   that the file it writes is the one the service watches.
//! - `marker_wait_secs`: optional, [`DEFAULT_MARKER_WAIT_SECS`] unless set, at most
//!   [`MARKER_WAIT_MAX_SECS`]: how long the service waits for the marker to go once the program
//!   has exited, and how long it waits for output a process of the job holds open to close.
//! - `max_secs`: required, 1 to [`MAX_SECS_MAX`]: how long the program may run before the
//!   service sends its group the one SIGTERM a stop allows (below). Every job holds ordinary
//!   admission while it is live, a strict job always and a beside job while its marker stands,
//!   and the limit of that hold counts from its `max_secs`, so the config refuses a job with none.
//! - `max_wait_secs`: optional, [`DEFAULT_MAX_WAIT_SECS`] unless set, 1 to
//!   [`MAX_WAIT_SECS_MAX`]: how long the job may wait to start before the service gives up on it
//!   (below).
//! - `max_drain_secs`: optional, [`DEFAULT_MAX_DRAIN_SECS`] unless set, 1 to
//!   [`MAX_DRAIN_SECS_MAX`]: how long a strict job may wait in all on live ordinary runs to end
//!   before the service gives up on it (below).
//! - `held_limit_secs`: optional, [`DEFAULT_HELD_LIMIT_SECS`] unless set, 1 to
//!   [`HELD_LIMIT_SECS_MAX`]: how long a kept hold, or a job still live past its `max_secs`,
//!   may hold ordinary admission before that hold lifts by itself (below).
//! - `floor_volume` and `floor_gib`: optional, both or neither. The job waits to start while
//!   the volume that holds `floor_volume` has less than `floor_gib` GiB free, or its free space
//!   cannot be read. With neither set, no free space is checked before the start.
//! - `requesters`: the operators who may start the job.
//! - `beside`: optional, false unless set. A job with `beside = true` lets ordinary runs go on
//!   beside it, and holds new admissions only while its marker stands (below). While it is live
//!   ([`Active::beside_live`]), at most the config's `max_runs_beside_job` runs are admitted
//!   beside it, counted as `max_runs` counts them; a run already live is never stopped. It needs
//!   a `marker`: with none it would never hold an ordinary run, so the config refuses it. The
//!   marker never stops runs already live, and a run admitted just before it appears starts
//!   anyway.
//!
//! Operator jobs exist only under `run_env = "operator"`. A sealed config refuses both tables by
//! name.
//!
//! # A request
//!
//! A request carries the job's name, the requester's name and a key, and nothing else: no folder,
//! no argv, no environment. Only an operator's credential asks; a lane has none. A name outside
//! the job's requesters, another requester's credential, a credential that names no operator and a
//! job that does not exist all get one denial, [`NO_SUCH_JOB`], so no
//! answer tells which jobs or requesters exist. The same key is the same run, as for any submit.
//! A request while a job waits to start, runs, or its hold is kept, or while its marker stands,
//! is refused with [`JOB_BUSY`]; it is never queued.
//!
//! # The wait to start
//!
//! A request the service accepts is recorded queued. For a strict job, from that moment every
//! session's admission is held. A strict job starts on a scheduler tick, and only once no
//! ordinary run is live: none is admitted and not yet ended, none whose end is recorded still
//! holds a slot claim, and no run's start is in flight. Its marker must be gone and its floor, if
//! it declares one, must hold. Until then its requester's list and wait show it queued with
//! [`JOB_WAITS`]. A beside job holds no admission while it waits and does not wait for ordinary
//! runs: only its marker and its floor, and its requester sees [`JOB_WAITS_BESIDE`]. A job that
//! waits leaves the wait only by its start, by the console's `clear-job`, which cancels it with
//! [`JOB_CLEARED`], by an operator's `clear-job` act over the socket, which cancels it with
//! [`JOB_CLEARED_BY_OPERATOR`], by the scheduler's stop, which cancels it as it cancels a queued
//! run, or by one of its two limits. A strict job that waits holds every session, so it may not
//! wait forever on what no run will end: its `max_wait_secs` count only while nothing it waits on
//! is a live ordinary run (one recorded running and not yet ended), as when it waits only on
//! leftover records, a run still starting, its standing marker or its floor. While it waits on a
//! live run, that run drains: nothing new is admitted, the wait limit's clock stands still, every
//! session's hold reads [`drain_hold`] with how many live runs are left, and the console's `held`
//! names them. A hung ordinary run there is ended by the operator's `stop-run`. Once the counted
//! time reaches the wait limit, the scheduler's next look that finds something to wait on and no
//! live run cancels the job with [`JOB_WAITED_TOO_LONG`] and what it waited on, the hold lifts and
//! ordinary admission goes on. Its requester's wait ends with that reason, and the audit's
//! `operator-job-cancelled` line says `max-wait`.
//!
//! A drain holds every session too, so it has its own limit, `max_drain_secs`, counted over all
//! the time the job waited on live runs. Once that time reaches the limit, the scheduler's next
//! look that still finds a live run cancels the job with [`JOB_DRAINED_TOO_LONG`] and how many
//! live runs were left, and the hold lifts. The live runs go on untouched, and ordinary admission
//! goes on beside them. The audit's `operator-job-drain-expired` line names those runs, and its
//! `operator-job-cancelled` line says `max-drain`. The wait limit holds for a beside job too,
//! which never drains.
//! A restart cancels a job that waits as a queued run, so its requester asks again. Nothing starts
//! once the service's stop has begun, and the stop names a start already under way, as it names
//! an ordinary run's. No requester can cancel a job; only an operator's act can.
//!
//! # The start
//!
//! The service starts the job itself, as its own child, in a session of its own, which leads its
//! own process group and has no controlling terminal, with stdin null and the run's output file
//! itself as its stdout and stderr, and the held pipe the command runner gives a run beside it. The
//! service opens the file before the spawn and never reads it, so a stopped service cannot break
//! the job's writes. The file's size is bounded as a run's is (see the module doc of
//! `super::command_runner`): once it passes the bound, the job is stopped (below). The file is
//! made new with mode 0600: that keeps other users out, not other sessions, which all run as this
//! one user. The environment is the operator's own, as `run_env = "operator"` builds it
//! ([`JobEnv::new`]): the [`BASE_ENV`] and [`OPERATOR_ENV`] keys the service has, `PATH` from the
//! config, then the job's fixed values, then [`JOB_MARKER_ENV`] when the job declares a marker.
//! The job never goes through the queue's runner, the program check of `heavy serve`'s runner
//! or the submit check: it takes no measured slot, and neither
//! the gate's marker nor the measured limits hold it, since it is the gate. The service does no
//! git and never changes the job's folder; it only starts the program there.
//!
//! While a strict job waits to start, runs, or its hold is kept past its end (below), every
//! session's admission is held, up to the limit of a hold (below), with [`JOB_RUNS`], or with
//! [`drain_hold`] while the job waits on live runs to end; the audit's `held` line names the
//! job. A request while the job's marker already stands is refused too, as [`JOB_BUSY`] says.
//!
//! # A beside job
//!
//! A job with `beside = true` holds ordinary admission only while its marker stands, with
//! [`JOB_MARKER_HOLDS`], from its request until its hold lifts. That hold stops only new
//! admissions: ordinary runs already live go on, and a run admitted just before the marker appears
//! starts anyway. Otherwise ordinary runs are admitted beside it, and the slots' own checks (load,
//! memory, disk, the gate's marker, the run limit) judge each one as ever; the job's own load is
//! part of what they measure. The job still takes no slot and is not counted in the run limit.
//! Everything else is as for any job: one at a time, a second request refused while it waits, runs
//! or keeps its hold, and a kept hold still needs its evidence or the console's clear before the
//! job can be asked for again; only the marker of that kept hold holds new ordinary runs. A run on
//! a Tauri crate is the one exception: while a job of [`GATE_JOBS`] waits, runs or keeps its hold,
//! up to the limit of a hold, such a run waits with [`TAURI_WAITS_FOR_GATE`]. When its
//! marker is also the config's `gate_marker`, both would hold: the operator job's hold is asked
//! first, so [`JOB_MARKER_HOLDS`] is the text every session sees until the job's limit lifts its
//! hold; then the slots' text is.
//!
//! A beside job's run records at its start that it was started beside. A restart holds a leftover
//! beside only when that record says so and the configured job its folder and argv match is
//! beside now; its marker is the one the kept hold watches. Any other leftover holds strictly, so
//! a config changed between the start and the restart never releases a run that started strict.
//!
//! # The end
//!
//! The job ends when its program is reaped, with the program's own exit code (128 plus the signal
//! for a death by signal). The service then waits up to two seconds for the job's held pipe to
//! reach end of file and for its output file's lock to be free, which together say no process
//! holds what the job inherited (see the module doc of `super::command_runner`), and,
//! when the job declares a marker, reads the marker every [`MARKER_POLL`] for at most
//! `marker_wait_secs`. When the held pipe closed and the marker is gone, the run's record and
//! its audit line say [`ENDED_BY_EXIT_AND_MARKER`], and the hold lifts.
//!
//! Otherwise the run ends with its code, or with none, and the hold stays, recorded on the run,
//! until the evidence [`Held`] names is in, and holds ordinary admission at most until its limit
//! (below):
//!
//! - A marker that still stands: [`MARKER_STANDS`]. The scheduler reads the marker again each
//!   tick.
//! - A held pipe or an output file that a process of the job still holds open: [`OUTPUT_OPEN`].
//!   The job's thread waits on for both to close. Once `marker_wait_secs` more pass, the hold
//!   also waits for the job's process group to read empty, and the console's attested clear is
//!   open. If the held pipe's watch fails instead, the hold waits for the job's process group to
//!   read empty.
//! - A wait that failed, or a panic on the job's thread: [`JOB_END_UNKNOWN`]. The hold waits for
//!   the job's process group to read empty and its marker to go.
//!
//! An operator clears a stale marker by hand: first check that no process of the job remains
//! (the `operator-job-started` audit line names its process group), then remove the marker file.
//! Nothing else clears it.
//!
//! # The limit of a hold
//!
//! A kept hold can wait on evidence that never comes, and a program that ignores its one SIGTERM,
//! or gets none, runs on past its `max_secs`. Each would hold every session, so each has a limit:
//! the job's `held_limit_secs`, or [`DEFAULT_HELD_LIMIT_SECS`] for a kept hold whose job left
//! the config. A kept hold's limit counts from its end on the run's record (`ended_at`), or from
//! its recorded start plus its `max_secs` when that came first, so a job that overran its
//! `max_secs` gets no fresh limit at its end. A live job's limit counts from its start plus its
//! `max_secs`, from the moment the service starts it until its recorded start comes back. When the
//! end could not be written to the record, the limit counts from the moment the service saw the
//! end. Since every job declares a `max_secs`, no hold of an operator job is without a limit: a
//! live job's hold is bounded by its start, its `max_secs` and its `held_limit_secs`, and a kept
//! hold's by its end, or its start plus its `max_secs` when that came first, and its
//! `held_limit_secs`.
//!
//! Once the limit passes, the scheduler's next tick, or the next look at the hold, lifts the hold
//! on ordinary admission and writes one `operator-hold-expired` audit line with what the hold
//! still waited on, whether the program was still live, and what the service reads now. Nothing
//! is signalled and no file is removed. The service still keeps the job: its next request is
//! refused with [`JOB_BUSY`] until its evidence or the console's clear lifts the record, and the
//! console's `held` shows the hold as lifted at its limit. A hold the limit lifted while the
//! program was live stays lifted after the program's end.
//!
//! The limit is measured in unix seconds on the record, so a restart keeps its clock. A run a
//! restart found live has its end recorded at that restart, so its clock starts there at the
//! latest. Whether a hold was lifted is kept in memory only: a restart past the limit lifts it
//! again on the next tick and writes the audit line once more, once per start of the service.
//!
//! The limit lifts only the operator job's own hold. When the job's marker is also the config's
//! `gate_marker`, the slots' own hold on that file still stands while the file does, up to the
//! slots' own limit ([`Config::gate_marker_limit_secs`]).
//!
//! # A stop
//!
//! A job's program gets at most one SIGTERM to the group it leads, from the console's
//! `stop-job`, typed twice, from an operator's `stop-job` act over the socket, or by itself once
//! the job's `max_secs` pass or its output file passes the bound
//! (`super::command_runner::OUTPUT_MAX`).
//! The SIGTERM is sent only while the program is unreaped and the process table still shows it as
//! this service's child, leading its own group, with the start time read at the spawn. The job's
//! thread watches the exit through kqueue and reaps the child only under the same lock a stop
//! takes, so a stop never signals a pid the kernel may have given to another process. When the
//! kqueue watch cannot be set up or fails, the thread polls for the exit under that lock instead,
//! so the stop and `max_secs` still apply. A program whose identity the process table did not
//! show at the spawn gets no stop: its `max_secs` and its output bound are each audited once as
//! a refused stop, and it runs on. A stopped job ends failed, whatever its code, with
//! [`STOPPED_AT_CONSOLE`], [`STOPPED_BY_OPERATOR`], [`STOPPED_AT_MAX_SECS`],
//! [`STOPPED_AT_OUTPUT_BOUND`] or, once an operator's SIGKILL was sent, [`KILLED_BY_OPERATOR`],
//! and its marker and output holds apply as for any end. Once the
//! bound's SIGTERM is sent, the service appends one last line to the output file,
//! `[heavy queue: output passed <N> bytes; the run was stopped]`; the job's processes may still
//! write a little after it. The job's thread reads the file's size every
//! `super::command_runner::OUTPUT_POLL`, so the file can pass the bound by what the job writes
//! between two reads and after the signal. The SIGTERM reaches only the processes still in the
//! group. No requester can stop a job; only the console and an operator's act can.
//!
//! An operator's `stop-job` act also frees a job that ignores its SIGTERM, as `stop-run` frees an
//! ordinary run. Once the program has had its one SIGTERM, from that act or before it, the act
//! arms one SIGKILL to the program's own group, after
//! `super::command_runner::RUN_KILL_GRACE`. The job's thread, which holds the child and alone
//! reaps it, looks for an armed SIGKILL at least once a grace, or once every `EXIT_POLL` when the
//! grace is shorter, so it does not depend on the act's wake. It sends it then, once, and only on
//! the proof the command runner's SIGKILL needs, read again at that moment: the program is not yet reaped and no exit is pending, its pid is above 1
//! and not ours, its group is its own pid and not ours, and the process table still names this
//! service its parent, with the start time read at the spawn. A program reaped by then, or whose
//! exit is pending, gets nothing. One `job-kill` audit line names the proof, or why its checks
//! sent nothing, with the operator's name and reason. The job then ends through its usual end:
//! with [`KILLED_BY_OPERATOR`] once the SIGKILL was sent, whoever sent the SIGTERM, which the
//! end's audit line names; otherwise with the reason of the stop that sent the SIGTERM. An act
//! that finds the SIGTERM already sent still arms the SIGKILL, and its reply says so. The
//! console's `stop-job`, the `max_secs` and the output bound send their one SIGTERM and nothing
//! more. A job a restart left gets none of these, since this service is not its parent. It gets
//! only the attested stop, `stop-job <run id> attest` at the console or the act `stop-job-attest`:
//! one SIGTERM to its recorded group on the operator's word, sent only while its leader's pid still
//! has its recorded start time, and never a SIGKILL. Between that reading and the signal the leader
//! could end and its number go to a new group: a window of one system call, the same as a kill by
//! hand.
//!
//! # A restart
//!
//! A restart cannot see a job's exit or its output. A job's run that a restart finds live, or
//! ended with its hold kept, keeps admission held until one whole listing of its recorded process
//! group reads empty and its marker is gone, or until its limit passes (above). A run found
//! spawning or running, or ended with its hold kept, keeps it even when its operator is no longer
//! in the config, and holds strictly; with its job gone from the config too, no marker is known,
//! so the hold waits on the group alone. The restart writes the hold on the run's record, so the
//! store keeps that record until the hold lifts, and the start's lines name the hold and the
//! console's way out. The listing reads the process table and sends no signal. The program leads
//! that group, so an empty group shows at least that the program ended. A run found admitting
//! started no program, so it is freed. Each run a restart frees is recorded free and never listed
//! again.
//!
//! A run with no recorded process group (its start record failed to write) has no evidence that
//! can come, and a recorded group whose number the kernel gave to new processes never reads
//! empty. The console's `clear-job <run id> attest`, typed twice, lifts such a hold on the
//! operator's word alone, and the audit says so. It refuses while this service's thread for the
//! job lives or the job's marker stands.
//!
//! # What this does not prove
//!
//! The end is the program's exit, its held pipe's end of file, its output's lock and the marker.
//! It is not a process-group proof: a child that leaves the group, closes or replaces all it
//! inherited, stdout and stderr among them, and does not hold the marker is not seen. This keeps
//! honest agents in order. A hostile process of the same user can still do all of this: read any
//! requester's secret file and start a job as that requester; make or remove a marker, so the
//! hold lifts early or stays; write the job's folder or the operator's Cargo home, so the job runs
//! other code; signal or trace the job; replace the socket; or run a build with no queue at all.
//! Nothing here defends against that.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::Deserialize;
use sha2::{Digest, Sha256};

#[cfg(target_os = "macos")]
use super::command_runner;
use super::config::{
    Config, RunEnv, check_assignment, check_path, check_path_with, valid_job_name,
};
#[cfg(target_os = "macos")]
use super::fixture_runner::{Event, Kqueue, ProcInfo, RealSys, Sys};
use super::request::{BASE_ENV, JobEnv, OPERATOR_ENV, Request, valid_holder};
#[cfg(unix)]
use super::store::RunId;

/// The environment variable that carries a job's declared `marker` path to its program, set only
/// when the job declares one. The gate's e2e job compares it with the mark it writes.
pub const JOB_MARKER_ENV: &str = "HEAVY_JOB_MARKER";

/// The one denial of a request for a job that does not exist, by a name outside its requesters,
/// or with another requester's credential.
pub const NO_SUCH_JOB: &str = "no such operator job for this requester";
/// The denial of a request while an operator job waits to start, runs or keeps its hold, or its
/// marker still stands.
pub const JOB_BUSY: &str = "an operator job waits, runs or keeps its hold, or its marker still \
     stands; a second job is never queued";
/// The operator jobs that run the app's test suites: while one waits, runs or keeps its hold, a
/// run on a Tauri crate waits, since its test apps would share ids with the job's.
pub const GATE_JOBS: [&str; 2] = ["gate", "gate-e2e"];
/// What a session's run on a Tauri crate is held with while one of [`GATE_JOBS`] waits, runs or
/// keeps its hold. It names no job, as no answer to a session tells which jobs exist.
pub const TAURI_WAITS_FOR_GATE: &str = "a run on a Tauri crate waits while an operator job runs \
     the app's test suites, since their test apps would share ids";
/// What every session's admission is held with while a strict operator job waits, runs or keeps
/// its hold.
pub const JOB_RUNS: &str = "an operator job runs";
/// What every session's admission is held with while a beside operator job's marker stands. It
/// names no job, as no answer to a session tells which jobs exist; the audit's `held` line does.
pub const JOB_MARKER_HOLDS: &str =
    "an operator job's marker stands; new ordinary runs wait until it goes";
/// What follows [`JOB_RUNS`] in every session's hold while a strict job waits on live ordinary runs
/// to end before it starts; the number of those runs follows it.
pub const JOB_DRAINS: &str =
    "it waits to start while the live runs drain, and nothing new is admitted; live runs left:";

/// What starts every session's hold while a beside operator job is live and the runs beside it
/// already reach the config's `max_runs_beside_job`; [`beside_job_hold`] adds the number.
pub const BESIDE_JOB_RUNS: &str = "an operator job runs: at most";

/// Every session's hold while a beside operator job is live and `cap` runs, the config's
/// `max_runs_beside_job`, already go on beside it. It names no job, as no answer to a session
/// tells which jobs exist; the audit's `held` line does.
pub fn beside_job_hold(cap: u32) -> String {
    let runs = if cap == 1 { "run goes" } else { "runs go" };
    format!("{BESIDE_JOB_RUNS} {cap} ordinary {runs} on beside it")
}

/// Every session's hold while a beside operator job is live and the runs beside it cannot be
/// counted, so none is admitted: [`beside_job_hold`] with why, a reason of its own so its audit
/// line is written even while the limit's own hold stands.
pub fn beside_job_uncounted(cap: u32) -> String {
    format!(
        "{}; the runs beside it cannot be counted",
        beside_job_hold(cap)
    )
}

/// Every session's hold while a strict job waits on `live` live ordinary runs to end. It names no
/// run, as no answer to a session names another session's runs; the console's `held` does.
pub fn drain_hold(live: usize) -> String {
    format!("{JOB_RUNS}; {JOB_DRAINS} {live}")
}

/// What a strict job's requester sees of its job while it waits to start.
pub const JOB_WAITS: &str =
    "the operator job waits to start; the operator's audit log has the detail";
/// What a beside job's requester sees of its job while it waits to start.
pub const JOB_WAITS_BESIDE: &str = "the operator job waits to start, with ordinary runs going on \
     beside it; the operator's audit log has the detail";
/// The end reason of a job cancelled at the service's console before it started.
pub const JOB_CLEARED: &str = "cancelled at the service's console before it started";
/// The end reason of a job cancelled by an operator's `clear-job` act before it started.
pub const JOB_CLEARED_BY_OPERATOR: &str = "cancelled by an operator's act before it started";
/// The head of the end reason of a job that waited to start past its `max_wait_secs`; what it
/// waited on follows after `: `.
pub const JOB_WAITED_TOO_LONG: &str = "the operator job waited to start past its max_wait_secs, so it was cancelled and its hold \
     lifted; it waited on";
/// How long a job may wait to start, unless it sets `max_wait_secs`.
pub const DEFAULT_MAX_WAIT_SECS: u64 = 600;
/// The longest `max_wait_secs` a job may set.
pub const MAX_WAIT_SECS_MAX: u64 = 86_400;
/// The head of the end reason of a strict job that waited on live runs to end past its
/// `max_drain_secs`; how many live runs were left follows after `: `. It names no run, as no
/// answer to a session names another session's runs; the audit does.
pub const JOB_DRAINED_TOO_LONG: &str = "the operator job waited on live runs to end past its \
     max_drain_secs, so it was cancelled and its hold lifted; live runs left";
/// How long a strict job may wait in all on live runs to end, unless it sets `max_drain_secs`.
pub const DEFAULT_MAX_DRAIN_SECS: u64 = 1800;
/// The longest `max_drain_secs` a job may set.
pub const MAX_DRAIN_SECS_MAX: u64 = 86_400;
/// How long a kept hold, or a job live past its `max_secs`, may hold ordinary admission, unless
/// the job sets `held_limit_secs`.
pub const DEFAULT_HELD_LIMIT_SECS: u64 = 3600;
/// The longest `held_limit_secs` a job may set.
pub const HELD_LIMIT_SECS_MAX: u64 = 86_400;
/// The end reason of a job whose program exited and whose marker, if it declares one, is gone.
pub const ENDED_BY_EXIT_AND_MARKER: &str =
    "ended by exit code and marker; not a process-group proof";
/// The end reason of a job whose program exited but whose marker still stood at the bound.
pub const MARKER_STANDS: &str = "ended by exit code; its marker still stands, so admission stays \
     held until it goes; not a process-group proof";
/// The end reason of a job whose program exited but whose held pipe or output file a process still
/// held.
pub const OUTPUT_OPEN: &str = "ended by exit code; its output did not close, so admission stays \
     held until no process of the job holds it; not a process-group proof";
/// The end reason of a job whose program did not start; the audit line keeps why.
pub const JOB_NOT_STARTED: &str = "the job did not start: the operator's audit log has the detail";
/// The end reason of a job whose wait failed, so its end is not known; the audit line keeps why.
pub const JOB_END_UNKNOWN: &str = "the job's end is not known, so admission stays held: the \
     operator's audit log has the detail";
/// How long the service waits for a job's marker to go once its program exited, unless the job
/// sets `marker_wait_secs`.
pub const DEFAULT_MARKER_WAIT_SECS: u64 = 60;
/// The longest `marker_wait_secs` a job may set.
pub const MARKER_WAIT_MAX_SECS: u64 = 3600;
/// How often the marker is read while the service waits for it.
pub const MARKER_POLL: Duration = Duration::from_millis(100);
/// The longest `max_secs` a job may set.
pub const MAX_SECS_MAX: u64 = 86_400;
/// The end reason of a job stopped by `stop-job` at the service's console.
pub const STOPPED_AT_CONSOLE: &str =
    "stopped by one SIGTERM from the service's console; not a process-group proof";
/// The end reason of a job stopped once its `max_secs` passed.
pub const STOPPED_AT_MAX_SECS: &str =
    "stopped by one SIGTERM at its max_secs; not a process-group proof";
/// The end reason of a job stopped by an operator's `stop-job` act over the socket.
pub const STOPPED_BY_OPERATOR: &str =
    "stopped by one SIGTERM from an operator's act; not a process-group proof";
/// The end reason of a job that outlived its one SIGTERM, from whichever stop sent it, and that
/// an operator's `stop-job` act then sent one SIGKILL after the grace. The audit names who sent
/// the SIGTERM.
pub const KILLED_BY_OPERATOR: &str = "stopped by one SIGTERM, then one SIGKILL after the grace \
     from an operator's act; not a process-group proof";
/// The end reason of a job stopped once its output file passed the bound.
pub const STOPPED_AT_OUTPUT_BOUND: &str =
    "stopped by one SIGTERM because its output passed the bound; not a process-group proof";
/// What a hold whose job left the config waits on, as its marker is not known.
const MARKER_UNKNOWN: &str =
    "the operator's attested clear, as the job left the config and its marker is not known";
/// What the audit says a live job's hold waited on when its limit lifted it.
const STILL_LIVE: &str = "its program's end, as it still runs past its max_secs";
/// What a hold with no recorded process group waits on.
const NO_GROUP: &str = "a process group, but none was recorded, so nothing can show the job ended";
/// How the record of a kept hold begins; the job's name and [`HOLD_UNTIL`] follow.
const HOLD_HEAD: &str = "operator job ";
/// What follows the job's name in the record of a kept hold.
const HOLD_UNTIL: &str = "'s admission hold stays until ";
/// How an operator clears a stale marker, as a held record says it.
const CLEAR_MARKER: &str = ". Once no process of the job remains, remove the marker to clear it";
/// The job's program word that means the config's own `cargo`.
const CARGO_WORD: &str = "cargo";

/// One job the operator's config declares whole; see the module doc.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperatorJob {
    pub cwd: PathBuf,
    pub argv: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub marker: Option<PathBuf>,
    #[serde(default = "default_marker_wait_secs")]
    pub marker_wait_secs: u64,
    #[serde(default)]
    pub max_secs: Option<u64>,
    #[serde(default = "default_max_wait_secs")]
    pub max_wait_secs: u64,
    #[serde(default = "default_max_drain_secs")]
    pub max_drain_secs: u64,
    #[serde(default = "default_held_limit_secs")]
    pub held_limit_secs: u64,
    #[serde(default)]
    pub floor_volume: Option<PathBuf>,
    #[serde(default)]
    pub floor_gib: Option<u64>,
    pub requesters: Vec<String>,
    #[serde(default)]
    pub beside: bool,
}

fn default_marker_wait_secs() -> u64 {
    DEFAULT_MARKER_WAIT_SECS
}

fn default_max_wait_secs() -> u64 {
    DEFAULT_MAX_WAIT_SECS
}

fn default_max_drain_secs() -> u64 {
    DEFAULT_MAX_DRAIN_SECS
}

fn default_held_limit_secs() -> u64 {
    DEFAULT_HELD_LIMIT_SECS
}

/// What the service starts for one job: the program, its arguments, its folder and its whole
/// environment, and what its end waits on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: BTreeMap<String, String>,
    pub marker: Option<PathBuf>,
    pub marker_wait: Duration,
    /// How long the program may run before its one SIGTERM.
    pub max_secs: Option<Duration>,
    /// How long after the program's one SIGTERM an operator's stop waits before its one SIGKILL.
    #[cfg(target_os = "macos")]
    pub kill_grace: Duration,
}

impl OperatorJob {
    /// How this job holds ordinary admission. A beside job with no marker, which the config
    /// refuses, is strict, so doubt holds.
    pub fn form(&self) -> Form {
        match (&self.marker, self.beside) {
            (Some(marker), true) => Form::Beside(marker.clone()),
            _ => Form::Strict,
        }
    }

    /// What starts this job for `requester` under `key`, in a service whose own environment is
    /// `service_env`. Only the [`BASE_ENV`] and [`OPERATOR_ENV`] keys are taken from it.
    pub fn prepare(
        &self,
        config: &Config,
        requester: &str,
        key: &str,
        service_env: &[(String, String)],
    ) -> Prepared {
        let (word, args) = match self.argv.split_first() {
            Some((word, args)) => (word.as_str(), args),
            None => ("", &[][..]),
        };
        let program = if word == CARGO_WORD {
            config.cargo.clone()
        } else {
            PathBuf::from(word)
        };
        // The request names the run's owned folders, which an operator run's environment never
        // points at, so they are neither made nor used.
        let request = Request {
            holder: requester.to_string(),
            key: key.to_string(),
            checkout: self.cwd.clone(),
            argv: self.argv.clone(),
            env: BTreeMap::new(),
        };
        // MARK(run-service-runs-are-not-sealed-under-run-env-operator-2026-11-21): the operator's own home, Cargo home and network; nothing is sealed.
        let mut env = JobEnv::new(config, &request, self.cwd.clone(), service_env).env;
        env.extend(self.env.clone());
        if let Some(marker) = &self.marker {
            env.insert(
                JOB_MARKER_ENV.to_string(),
                marker.to_string_lossy().into_owned(),
            );
        }
        Prepared {
            program,
            args: args.to_vec(),
            cwd: self.cwd.clone(),
            env,
            marker: self.marker.clone(),
            marker_wait: Duration::from_secs(self.marker_wait_secs),
            max_secs: self.max_secs.map(Duration::from_secs),
            #[cfg(target_os = "macos")]
            kill_grace: kill_grace(&self.env),
        }
    }
}

/// The grace before an operator's SIGKILL: the command runner's own.
#[cfg(all(target_os = "macos", not(test)))]
fn kill_grace(_env: &BTreeMap<String, String>) -> Duration {
    command_runner::RUN_KILL_GRACE
}

/// The job's env key under which a test sets the grace before an operator's SIGKILL, in
/// milliseconds, so it waits milliseconds.
#[cfg(all(target_os = "macos", test))]
pub(crate) const TEST_KILL_GRACE_MS: &str = "HQ_TEST_KILL_GRACE_MS";

/// The grace before an operator's SIGKILL: the command runner's own, or what the job's
/// [`TEST_KILL_GRACE_MS`] says.
#[cfg(all(target_os = "macos", test))]
fn kill_grace(env: &BTreeMap<String, String>) -> Duration {
    env.get(TEST_KILL_GRACE_MS)
        .and_then(|ms| ms.parse().ok())
        .map_or(command_runner::RUN_KILL_GRACE, Duration::from_millis)
}

/// The service's own environment, only the keys an operator run takes from it, each read by
/// name.
pub fn service_env() -> Vec<(String, String)> {
    BASE_ENV
        .iter()
        .chain(OPERATOR_ENV.iter())
        .filter_map(|key| {
            let value = std::env::var_os(key)?;
            Some((key.to_string(), value.to_string_lossy().into_owned()))
        })
        .collect()
}

/// The digest a same-key request must match: the job's name, the requester and the key, which is
/// all a request carries.
pub fn request_hash(job: &str, requester: &str, key: &str) -> String {
    let canonical = serde_json::json!({ "operator_job": job, "holder": requester, "key": key });
    let bytes = serde_json::to_vec(&canonical).unwrap_or_default();
    Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Whether `marker` still stands. Any answer but "not found" counts as standing, so doubt keeps
/// the hold.
pub fn marker_stands(marker: &Path) -> bool {
    !matches!(fs::symlink_metadata(marker), Err(e) if e.kind() == ErrorKind::NotFound)
}

/// An environment key a job may set: `[A-Z_][A-Z0-9_]*`.
fn valid_env_key(key: &str) -> bool {
    let word = |b: u8| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_';
    key.bytes().all(word) && key.bytes().next().is_some_and(|b| !b.is_ascii_digit())
}

/// Checks the `[operators]` and `[operator_jobs]` tables of `config`. The error says what is
/// wrong.
pub(super) fn validate(config: &Config) -> Result<(), String> {
    if config.run_env == RunEnv::Sealed {
        for (table, empty) in [
            ("operator_jobs", config.operator_jobs.is_empty()),
            ("operators", config.operators.is_empty()),
        ] {
            if !empty {
                return Err(format!(
                    "has `{table}`, which only a service with run_env = \"operator\" runs; a \
                     sealed service refuses it"
                ));
            }
        }
    }
    for (name, assignment) in &config.operators {
        if !valid_holder(name) {
            return Err(format!(
                "has the operator {name:?}, which is not 1 to 64 of [A-Za-z0-9._-] starting with \
                 no '-'"
            ));
        }
        check_assignment(&format!("operators.{name}"), assignment)?;
    }
    let mut seen: BTreeMap<(&Path, &[String]), &str> = BTreeMap::new();
    for (name, job) in &config.operator_jobs {
        if !valid_job_name(name) {
            return Err(format!(
                "has the operator job {name:?}, which is not a job name"
            ));
        }
        let table = format!("operator_jobs.{name}");
        check_path(&format!("{table}.cwd"), &job.cwd)?;
        let Some(program) = job.argv.first() else {
            return Err(format!("has an empty `{table}.argv`"));
        };
        if program != CARGO_WORD {
            // An operator run uses the operator's own Cargo home, so a program may lie in one.
            check_path_with(&format!("{table}.argv"), Path::new(program), |_| None)?;
        }
        if job.argv.iter().any(|arg| arg.contains('\0')) {
            return Err(format!("has `{table}.argv` with a NUL byte"));
        }
        for (key, value) in &job.env {
            if !valid_env_key(key) {
                return Err(format!(
                    "has the key {key:?} in `{table}.env`, which is not [A-Z_][A-Z0-9_]*"
                ));
            }
            if key == "PATH" {
                return Err(format!(
                    "sets PATH in `{table}.env`; a job's PATH is the config's `path`"
                ));
            }
            if key == JOB_MARKER_ENV {
                return Err(format!(
                    "sets {JOB_MARKER_ENV} in `{table}.env`; the service sets it from \
                     `{table}.marker`"
                ));
            }
            if value.contains('\0') {
                return Err(format!("has `{table}.env.{key}` with a NUL byte"));
            }
        }
        if let Some(marker) = &job.marker {
            check_path(&format!("{table}.marker"), marker)?;
        }
        if job.beside && job.marker.is_none() {
            return Err(format!(
                "has `{table}.beside` with no `{table}.marker`: a beside job holds new ordinary \
                 runs only while its marker stands, so with none it would never hold them; name \
                 the marker the job writes while no new run should start, or leave out `beside`"
            ));
        }
        if job.marker_wait_secs > MARKER_WAIT_MAX_SECS {
            return Err(format!(
                "has `{table}.marker_wait_secs` {}, over the {MARKER_WAIT_MAX_SECS} allowed",
                job.marker_wait_secs
            ));
        }
        if let Some(secs) = job.max_secs
            && !(1..=MAX_SECS_MAX).contains(&secs)
        {
            return Err(format!(
                "has `{table}.max_secs` {secs}; it must be 1 to {MAX_SECS_MAX}, and 0 would stop \
                 the job at once"
            ));
        }
        if job.max_secs.is_none() {
            return Err(format!(
                "has no `{table}.max_secs`: every operator job holds ordinary admission while it \
                 is live, a strict job always and a beside job while its marker stands, and the \
                 limit of that hold counts from its `max_secs`, so with none the hold has no \
                 limit; set `{table}.max_secs` to 1 to {MAX_SECS_MAX}"
            ));
        }
        if !(1..=MAX_WAIT_SECS_MAX).contains(&job.max_wait_secs) {
            return Err(format!(
                "has `{table}.max_wait_secs` {}; it must be 1 to {MAX_WAIT_SECS_MAX}",
                job.max_wait_secs
            ));
        }
        if !(1..=MAX_DRAIN_SECS_MAX).contains(&job.max_drain_secs) {
            return Err(format!(
                "has `{table}.max_drain_secs` {}; it must be 1 to {MAX_DRAIN_SECS_MAX}",
                job.max_drain_secs
            ));
        }
        if !(1..=HELD_LIMIT_SECS_MAX).contains(&job.held_limit_secs) {
            return Err(format!(
                "has `{table}.held_limit_secs` {}; it must be 1 to {HELD_LIMIT_SECS_MAX}",
                job.held_limit_secs
            ));
        }
        match (&job.floor_volume, job.floor_gib) {
            (None, None) => {}
            (Some(volume), Some(gib)) => {
                check_path(&format!("{table}.floor_volume"), volume)?;
                if gib == 0 {
                    return Err(format!(
                        "has `{table}.floor_gib` 0, which checks nothing; leave out both \
                         `floor_volume` and `floor_gib` instead"
                    ));
                }
            }
            _ => {
                return Err(format!(
                    "has only one of `{table}.floor_volume` and `{table}.floor_gib`; set both \
                     or neither"
                ));
            }
        }
        if job.requesters.is_empty() {
            return Err(format!(
                "has no `{table}.requesters`; name at least one operator"
            ));
        }
        for (i, requester) in job.requesters.iter().enumerate() {
            if !config.operators.contains_key(requester) {
                return Err(format!(
                    "has {requester:?} in `{table}.requesters`, which is not in [operators]"
                ));
            }
            if job.requesters[..i].contains(requester) {
                return Err(format!("has {requester:?} twice in `{table}.requesters`"));
            }
        }
        if let Some(other) = seen.insert((job.cwd.as_path(), job.argv.as_slice()), name) {
            return Err(format!(
                "gives the operator jobs {other:?} and {name:?} the same cwd and argv; each job \
                 needs its own"
            ));
        }
    }
    Ok(())
}

/// The one operator job the service knows of now, and what its hold waits on.
#[cfg(unix)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Active {
    pub id: RunId,
    pub job: String,
    pub phase: Phase,
    /// How the job holds ordinary admission.
    pub form: Form,
}

/// How an operator job holds ordinary admission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Form {
    /// Every ordinary run waits from the job's request until its hold lifts, and the job starts
    /// only once no ordinary run is live.
    Strict,
    /// Ordinary runs go on beside the job; new ones wait only while this marker stands.
    Beside(PathBuf),
}

impl Form {
    /// The word the audit and the console name this form by.
    pub fn word(&self) -> &'static str {
        match self {
            Self::Strict => "strict",
            Self::Beside(_) => "beside",
        }
    }

    /// What the job's requester sees while it waits to start.
    pub fn waits(&self) -> &'static str {
        match self {
            Self::Strict => JOB_WAITS,
            Self::Beside(_) => JOB_WAITS_BESIDE,
        }
    }

    /// Whether the job holds ordinary admission now, while the service keeps it.
    pub fn holds_admission(&self) -> bool {
        match self {
            Self::Strict => true,
            Self::Beside(marker) => marker_stands(marker),
        }
    }

    /// The form in words, for the console.
    pub fn describe(&self) -> String {
        match self {
            Self::Strict => {
                "strict: every ordinary run waits while the job waits, runs or keeps its hold"
                    .to_string()
            }
            Self::Beside(marker) => {
                let now = if marker_stands(marker) {
                    "it stands now"
                } else {
                    "it is absent now"
                };
                format!(
                    "beside: ordinary runs go on beside it; new ones wait only while its marker \
                     {} stands; {now}",
                    marker.display()
                )
            }
        }
    }
}

/// What an operator job's hold on admission waits on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    /// The job is accepted and recorded queued, and waits to start; `waits` is what it waited on
    /// at the last look, if anything, and `accepted` the moment it was accepted on the monotonic
    /// clock, from which its `max_wait_secs` count, so a step of the wall clock never stretches
    /// the wait.
    Pending {
        waits: Option<String>,
        accepted: Instant,
        /// The live ordinary runs a strict job waited on at the last look: admitted and not yet
        /// ended. While any is, nothing new is admitted, the wait limit does not count and the
        /// drain limit does.
        drains: Vec<RunId>,
        /// The last look, on the monotonic clock.
        looked: Instant,
        /// How much of the time since `accepted` the wait limit did not count: each span from a
        /// look that found a run to drain to the next look. It is the job's whole drain time, which
        /// its `max_drain_secs` bounds.
        paused: Duration,
    },
    /// The job is being started, or its program runs.
    Live {
        /// The unix second its limit counts from: its start plus its `max_secs`. Until the recorded
        /// start comes back, the start is the moment the service started it. Every checked job
        /// declares a `max_secs`, so `None` is only a job the config refuses.
        since: Option<u64>,
        /// Its `held_limit_secs`.
        limit_secs: u64,
        /// The limit has passed, so its hold on ordinary admission is lifted.
        expired: bool,
    },
    /// The program ended, or its end is not known, and the hold waits for the evidence named.
    Held(Held),
}

/// The evidence a kept hold waits for. It lifts only once all of it is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    /// The job's marker, which must be gone.
    pub marker: Option<PathBuf>,
    /// The job left the config, so its marker is not known and no evidence can show it gone;
    /// only the console's attested clear lifts the hold.
    pub marker_unknown: bool,
    /// What the job's process group must show.
    pub group: Group,
    /// A process of the job still holds its output open; end of file clears it.
    pub output_open: bool,
    /// The unix second the hold's limit counts from.
    pub since: u64,
    /// How long the hold may hold ordinary admission: its job's `held_limit_secs`.
    pub limit_secs: u64,
    /// The limit has passed, so the hold on ordinary admission is lifted, while the record stays
    /// held until its evidence or a clear lifts it.
    pub expired: bool,
}

impl Phase {
    /// The unix second this phase's limit counts from and the limit in seconds, while the limit
    /// has not yet lifted its hold. A job that waits to start has limits of its own, so it gives
    /// `None`; so does a live job with no `max_secs`, which the config refuses.
    pub fn limit(&self) -> Option<(u64, u64)> {
        match self {
            Self::Held(held) if !held.expired => Some((held.since, held.limit_secs)),
            Self::Live {
                since: Some(since),
                limit_secs,
                expired: false,
            } => Some((*since, *limit_secs)),
            _ => None,
        }
    }

    /// Whether the limit has lifted this phase's hold on ordinary admission.
    pub fn lifted_at_limit(&self) -> bool {
        matches!(
            self,
            Self::Held(Held { expired: true, .. }) | Self::Live { expired: true, .. }
        )
    }

    /// Marks this phase's hold on ordinary admission lifted at its limit.
    pub fn lift_at_limit(&mut self) {
        match self {
            Self::Held(held) => held.expired = true,
            Self::Live { expired, .. } => *expired = true,
            Self::Pending { .. } => {}
        }
    }

    /// What the hold waited on when its limit lifted it, in words.
    pub fn unproven(&self) -> String {
        match self {
            Self::Held(held) => held.waits_on(),
            Self::Live { .. } => STILL_LIVE.to_string(),
            Self::Pending { .. } => "its start".to_string(),
        }
    }
}

/// What a kept hold needs of the job's process group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    /// Nothing more: the program was reaped.
    Reaped,
    /// One whole listing of the group `pgid` that reads empty.
    Empty(i32),
    /// No group was recorded, so no evidence can come; only the console's attested clear lifts
    /// the hold.
    Unknown,
}

impl Held {
    /// Whether all the evidence is in now. `group_empty` reads one listing of a process group:
    /// whether it is empty, or `None` when it could not be read whole.
    pub fn lifts(&self, group_empty: impl FnOnce(i32) -> Option<bool>) -> bool {
        if self.output_open
            || self.marker_unknown
            || self.marker.as_deref().is_some_and(marker_stands)
        {
            return false;
        }
        match self.group {
            Group::Reaped => true,
            Group::Empty(pgid) => pgid > 1 && group_empty(pgid) == Some(true),
            Group::Unknown => false,
        }
    }

    /// The evidence the hold waits for, in words.
    pub fn waits_on(&self) -> String {
        let mut parts = Vec::new();
        if let Some(marker) = &self.marker {
            parts.push(format!("its marker {} is gone", marker.display()));
        }
        if self.marker_unknown {
            parts.push(MARKER_UNKNOWN.to_string());
        }
        if self.output_open {
            parts.push("its output closes".to_string());
        }
        match self.group {
            Group::Reaped => {}
            Group::Empty(pgid) => parts.push(format!("its process group {pgid} reads empty")),
            Group::Unknown => parts.push(NO_GROUP.to_string()),
        }
        if parts.is_empty() {
            return "nothing more".to_string();
        }
        parts.join(" and ")
    }

    /// The hold as the run's record keeps it, with how an operator clears a stale marker.
    pub fn record_text(&self, job: &str) -> String {
        let mut text = format!("{HOLD_HEAD}{job}{HOLD_UNTIL}{}", self.waits_on());
        if self.marker.is_some() {
            text.push_str(CLEAR_MARKER);
        }
        text
    }

    /// Whether `held`, the kept-hold text of a run's record, is one [`Held::record_text`] wrote,
    /// so the run is an operator job's even when its job and its operator have left the config.
    pub fn is_record_text(held: &str) -> bool {
        held.strip_prefix(HOLD_HEAD)
            .is_some_and(|rest| rest.contains(HOLD_UNTIL))
    }
}

#[cfg(unix)]
impl Active {
    /// Whether this is a beside job that may still run, so the config's `max_runs_beside_job`
    /// bounds the runs admitted beside it: from its start (live) until its program's end is
    /// recorded reaped with its output closed. A kept hold whose process group must still read
    /// empty, as after a restart that found the job live or an end whose output could not be
    /// watched, or whose output a process still holds open, counts as live, since nothing shows
    /// its work ended. A job that waits to start is not live, and a hold its limit lifted bounds
    /// nothing.
    pub fn beside_live(&self) -> bool {
        if !matches!(self.form, Form::Beside(_)) || self.phase.lifted_at_limit() {
            return false;
        }
        match &self.phase {
            Phase::Live { .. } => true,
            Phase::Held(held) => held.group != Group::Reaped || held.output_open,
            Phase::Pending { .. } => false,
        }
    }

    /// What only the operator's audit keeps of this job's hold.
    pub fn detail(&self) -> String {
        let (job, id) = (&self.job, self.id);
        let detail = match &self.phase {
            Phase::Pending { waits: None, .. } => {
                format!("operator job {job} (run {id}) waits to start")
            }
            Phase::Pending {
                waits: Some(waits), ..
            } => {
                format!("operator job {job} (run {id}) waits to start: {waits}")
            }
            Phase::Live { .. } => format!("operator job {job} (run {id}) runs"),
            Phase::Held(held) => match &self.form {
                Form::Strict => format!(
                    "operator job {job} (run {id}) holds admission until {}",
                    held.waits_on()
                ),
                Form::Beside(_) => format!(
                    "operator job {job} (run {id}) keeps its hold until {}",
                    held.waits_on()
                ),
            },
        };
        let detail = if self.phase.lifted_at_limit() {
            format!(
                "{detail}; its hold on ordinary admission lifted at its held_limit_secs, and its \
                 next request stays refused until its evidence or a clear lifts its record"
            )
        } else if let Some((since, secs)) = self.phase.limit() {
            format!(
                "{detail}; its hold on ordinary admission lifts by itself at unix second {}, its \
                 held_limit_secs of {secs}s after {since}",
                since.saturating_add(secs)
            )
        } else {
            detail
        };
        match &self.form {
            Form::Strict => detail,
            Form::Beside(marker) => format!(
                "{detail}; beside: new ordinary runs wait only while its marker {} stands",
                marker.display()
            ),
        }
    }
}

/// Whether, once the job's program was reaped, no process held what it inherited: its held pipe
/// reached end of file and no descriptor of its output file's description was left open (see
/// the module doc of `super::command_runner`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    /// Neither is held any more.
    Closed,
    /// A process of the job still holds one of them; `OutputOpen` waits for it.
    Open,
    /// Its watch failed, so whether a process still holds it is not known.
    Unknown,
}

/// What became of a job's program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobEnd {
    /// It did not start, with why: no child exists. A spawn error from std means the child, if
    /// one was forked, has been reaped.
    NotStarted(String),
    /// It was reaped with `code`. `pgid` is the group it led; `marker_stands` says whether the
    /// marker, when the job declares one, still stood at the bound; `stopped` names who sent its
    /// one SIGTERM, if one was sent; `killed` says an operator's stop sent its one SIGKILL.
    Exited {
        code: i32,
        pgid: Option<i32>,
        marker_stands: bool,
        output: Output,
        stopped: Option<StopBy>,
        killed: bool,
    },
    /// Whether it ended is not known, with why, and the group it leads if it was spawned.
    Unknown { why: String, pgid: Option<i32> },
}

/// The job's held pipe or output file, still held by a process of the job after its program was
/// reaped. That process writes its output straight to the file; this only waits for it to go.
#[cfg(target_os = "macos")]
#[derive(Debug)]
pub struct OutputOpen {
    /// The held pipe's watch and what it hears, while the pipe has not yet reached end of file.
    pipe: Option<(
        std::thread::JoinHandle<()>,
        std::sync::mpsc::Receiver<std::io::Result<()>>,
    )>,
    output: command_runner::HeldOutput,
}

#[cfg(target_os = "macos")]
impl OutputOpen {
    /// Blocks until the held pipe reaches end of file and then the output's lock is free, or until
    /// the pipe's watch stops. True when both came: then no process holds the held pipe or the
    /// output file any more. Once `bound` passes without that, it tells `overdue` once and waits
    /// on. A watch that stops on an error gives false.
    pub fn wait(self, bound: Duration, overdue: impl FnOnce()) -> bool {
        use std::sync::mpsc::RecvTimeoutError;

        let deadline = std::time::Instant::now().checked_add(bound);
        let mut overdue = Some(overdue);
        if let Some((watch, ended)) = self.pipe {
            let ended = match ended.recv_timeout(bound) {
                Err(RecvTimeoutError::Timeout) => {
                    if let Some(overdue) = overdue.take() {
                        overdue();
                    }
                    ended.recv().ok()
                }
                Err(RecvTimeoutError::Disconnected) => None,
                Ok(ended) => Some(ended),
            };
            let _ = watch.join();
            if !matches!(ended, Some(Ok(()))) {
                return false;
            }
        }
        loop {
            if self.output.is_free() {
                return true;
            }
            if deadline.is_some_and(|at| std::time::Instant::now() >= at)
                && let Some(overdue) = overdue.take()
            {
                overdue();
            }
            std::thread::sleep(command_runner::GROUP_POLL);
        }
    }
}

/// How long the processes the job left may take, once the program is reaped, to close what they
/// inherited, before the end says its output is still open.
#[cfg(target_os = "macos")]
pub(crate) const OUTPUT_DRAIN: Duration = Duration::from_secs(2);

/// Who stopped an operator job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopBy {
    /// `stop-job` at the service's console.
    Console,
    /// The job's own `max_secs`.
    MaxSecs,
    /// An operator's `stop-job` act over the socket.
    Operator,
    /// The job's output file passed the bound.
    OutputBound,
}

impl StopBy {
    /// The word the audit names this stop by.
    pub fn word(self) -> &'static str {
        match self {
            Self::Console => "console",
            Self::MaxSecs => "max-secs",
            Self::Operator => "operator",
            Self::OutputBound => "output-bound",
        }
    }

    /// The end reason of a job this stop signalled.
    pub fn reason(self) -> &'static str {
        match self {
            Self::Console => STOPPED_AT_CONSOLE,
            Self::MaxSecs => STOPPED_AT_MAX_SECS,
            Self::Operator => STOPPED_BY_OPERATOR,
            Self::OutputBound => STOPPED_AT_OUTPUT_BOUND,
        }
    }
}

/// What one stop did, and what it read on the way.
#[derive(Debug, Clone, PartialEq)]
pub struct Stop {
    /// `Ok` once the SIGTERM was sent; otherwise why not.
    pub sent: Result<(), String>,
    /// Whether every check held, so the signal was tried.
    pub tried: bool,
    /// What the stop read of the job's program, for the audit.
    pub evidence: serde_json::Value,
}

impl Stop {
    /// A stop refused before anything was read, with why.
    pub fn refused(why: impl Into<String>) -> Self {
        Self {
            sent: Err(why.into()),
            tried: false,
            evidence: serde_json::Value::Null,
        }
    }
}

/// The one SIGKILL an operator's `stop-job` led to, as the job's thread tried it.
#[cfg(target_os = "macos")]
#[derive(Debug, Clone, PartialEq)]
pub struct Kill {
    /// The operator's act that armed it, as its intent audit line names it: its name and its whole
    /// reason among them.
    pub asker: serde_json::Value,
    /// The proof it was sent on, read with the program unreaped, or why its checks sent nothing.
    pub sent: Result<command_runner::KillProof, String>,
}

/// What the job's thread's one try at an armed SIGKILL came to.
#[cfg(target_os = "macos")]
enum KillTry {
    /// It was tried: sent, or refused by its checks.
    Tried(Kill),
    /// The program's exit was pending, so nothing was sent and the thread reaps it now.
    Exited,
}

/// The call that wakes a job's thread through its kqueue: [`Kqueue::cancel`], or a test's
/// stand-in.
#[cfg(target_os = "macos")]
type Wake = fn(&Kqueue) -> std::io::Result<()>;

/// The one stop a job's program may get, and the lock its reap takes. A stop sends one SIGTERM to
/// the group the program leads, only while the program is unreaped and the process table still
/// shows it as this process's child, leading its own group, with the start time read at the
/// spawn. The job's thread reaps the program only under the same lock, so while a stop holds it
/// the pid cannot have been reused. An operator's stop also arms one SIGKILL, which the job's
/// thread sends after the grace on the command runner's proof. A caller that also holds the
/// service's lock takes that one first; the job's thread takes no other lock while it holds this
/// one.
#[cfg(target_os = "macos")]
pub struct JobControl {
    pid: i32,
    /// What the process table showed at the spawn: this process the parent, the pid its group.
    recorded: ProcInfo,
    /// How long after the one SIGTERM an operator's stop waits before the SIGKILL.
    grace: Duration,
    /// The job's own kqueue, so an operator's stop wakes the job's thread for its SIGKILL.
    kq: Arc<Kqueue>,
    /// The call the SIGKILL goes through, the command runner's own.
    send_kill: command_runner::SendKill,
    state: Mutex<ControlState>,
}

/// Where a job's one SIGKILL stands. Arming needs it untried, and the job's thread takes the
/// arm when it tries it ([`JobControl::kill_if_due`]), so an armed SIGKILL is never also tried.
#[cfg(target_os = "macos")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KillState {
    /// No operator's stop armed it.
    Unarmed,
    /// Armed; the job's thread tries it after the grace.
    Armed,
    /// The job's thread tried it and withheld it; it is not tried again.
    Withheld,
    /// The job's thread sent it.
    Sent,
}

#[cfg(target_os = "macos")]
struct ControlState {
    /// The system calls the stops make: the real kernel's, or a test's stand-in.
    sys: Box<dyn Sys + Send>,
    reaped: bool,
    signalled: Option<StopBy>,
    /// When the job's thread tries the SIGKILL, and the operator's act that armed it.
    kill_at: Option<(Instant, serde_json::Value)>,
    /// The job's thread tried the SIGKILL, sent or not, so nothing arms it again.
    kill_tried: bool,
    /// The job's thread sent the SIGKILL.
    killed: bool,
    /// The signal that ended the reaped program; `None` for an exit.
    #[cfg(test)]
    ended_by: Option<i32>,
}

#[cfg(all(target_os = "macos", test))]
impl ControlState {
    /// Keeps the signal that ended the program, once a reap gave its `status`.
    fn note_end(&mut self, status: Option<&std::process::ExitStatus>) {
        use std::os::unix::process::ExitStatusExt;
        if let Some(status) = status {
            self.ended_by = status.signal();
        }
    }
}

#[cfg(target_os = "macos")]
impl JobControl {
    /// The control of the child `pid` just spawned, or `None` when the process table does not
    /// show it as this process's child leading its own group.
    fn proven(pid: i32, kq: &Arc<Kqueue>, grace: Duration) -> Option<Self> {
        let mut sys = RealSys::new(Arc::clone(kq), Arc::default());
        let info = sys.proc_info(pid).ok()?;
        (info.ppid == sys.own_pid() && info.pgid == pid).then(|| Self {
            pid,
            recorded: info,
            grace,
            kq: Arc::clone(kq),
            send_kill: command_runner::REAL_KILL,
            state: Mutex::new(ControlState {
                sys: Box::new(sys),
                reaped: false,
                signalled: None,
                kill_at: None,
                kill_tried: false,
                killed: false,
                #[cfg(test)]
                ended_by: None,
            }),
        })
    }

    /// The program's pid, which is also its group's id.
    pub fn pid(&self) -> i32 {
        self.pid
    }

    /// The program's start time as the process table gave it at the spawn, in microseconds since
    /// the epoch.
    pub fn start(&self) -> u64 {
        self.recorded.start
    }

    /// Who sent the one SIGTERM, if one was sent.
    pub fn signalled(&self) -> Option<StopBy> {
        self.lock().signalled
    }

    /// Whether the program was reaped, after which no stop is offered.
    pub fn reaped(&self) -> bool {
        self.lock().reaped
    }

    /// Whether an operator's stop armed the SIGKILL and the job's thread has not tried it yet.
    #[cfg(test)]
    pub fn kill_armed(&self) -> bool {
        self.lock().kill_at.is_some()
    }

    /// Where the job's one SIGKILL stands, read under one take of this control's lock, so a
    /// SIGKILL the job's thread sends meanwhile never shows as both armed and sent.
    pub fn kill_state(&self) -> KillState {
        let state = self.lock();
        if state.kill_at.is_some() {
            KillState::Armed
        } else if state.killed {
            KillState::Sent
        } else if state.kill_tried {
            KillState::Withheld
        } else {
            KillState::Unarmed
        }
    }

    /// Whether the job's thread sent the SIGKILL an operator's stop armed.
    pub fn killed(&self) -> bool {
        self.lock().killed
    }

    /// The signal that ended the reaped program, `None` for an exit or before the reap, so a
    /// test tells a death by SIGKILL from an exit with code 137.
    #[cfg(test)]
    fn ended_by(&self) -> Option<i32> {
        self.lock().ended_by
    }

    /// Sends the program's group one SIGTERM for `by`, or says why not. It holds this control's
    /// lock through every check and the signal, and takes no other lock.
    pub fn terminate(&self, by: StopBy) -> Stop {
        let mut state = self.lock();
        self.terminate_locked(&mut state, by)
    }

    /// An operator's `stop-job`: the one SIGTERM as [`JobControl::terminate`] sends it, and,
    /// once the program has had its one SIGTERM, from this act or before it, the one SIGKILL armed
    /// for the job's thread after the grace. `asker` is the act's intent, which the SIGKILL's
    /// audit line names. Nothing is armed for a program reaped or one no SIGTERM reached, and
    /// nothing a second time.
    pub fn terminate_for_operator(&self, asker: serde_json::Value) -> Stop {
        self.terminate_for_operator_waking(asker, Kqueue::cancel)
    }

    /// [`JobControl::terminate_for_operator`], with `wake` the call that wakes the job's thread
    /// for an armed SIGKILL. The thread does not need the wake to send it on time
    /// ([`JobControl::kill_look`]).
    fn terminate_for_operator_waking(&self, asker: serde_json::Value, wake: Wake) -> Stop {
        let mut state = self.lock();
        let mut stop = self.terminate_locked(&mut state, StopBy::Operator);
        let arm = !state.reaped
            && state.signalled.is_some()
            && state.kill_at.is_none()
            && !state.kill_tried;
        if arm {
            state.kill_at = Instant::now().checked_add(self.grace).map(|at| (at, asker));
        }
        let armed = state.kill_at.is_some();
        drop(state);
        if let Some(evidence) = stop.evidence.as_object_mut() {
            let after = u64::try_from(self.grace.as_millis()).unwrap_or(u64::MAX);
            evidence.insert("sigkill_armed".into(), serde_json::json!(armed));
            evidence.insert("sigkill_armed_now".into(), serde_json::json!(arm));
            evidence.insert("sigkill_grace_ms".into(), serde_json::json!(after));
        }
        if arm {
            // A wake that fails leaves the SIGKILL to the thread's next timed look, which comes
            // within a grace, or within EXIT_POLL when the grace is shorter.
            let _ = wake(&self.kq);
        }
        stop
    }

    /// [`JobControl::terminate`] under `state`, this control's held lock.
    fn terminate_locked(&self, state: &mut ControlState, by: StopBy) -> Stop {
        let own = state.sys.own_pid();
        let now = state.sys.proc_info(self.pid);
        let kept = state.sys.children_kept();
        // SAFETY: getpgrp takes no arguments.
        let own_group = unsafe { libc::getpgrp() };
        let info = now.as_ref().ok();
        let same =
            |i: &ProcInfo| i.ppid == own && i.pgid == self.pid && i.start == self.recorded.start;
        let proven = info.is_some_and(same);
        let evidence = serde_json::json!({
            "pid": self.pid,
            "pgid": self.pid,
            "recorded_start": self.recorded.start,
            "start_now": info.map(|i| i.start),
            "ppid": info.map(|i| i.ppid),
            "pgid_now": info.map(|i| i.pgid),
            "own_pid": own,
            "reaped": state.reaped,
            "signalled": state.signalled.map(StopBy::word),
            "children_kept": kept.ok(),
        });
        let checked = if state.reaped {
            Err("the job's program was reaped; its group is no longer proven its own".to_string())
        } else if let Some(earlier) = state.signalled {
            Err(format!(
                "one SIGTERM was already sent, by the {}; no second SIGTERM is offered",
                earlier.word()
            ))
        } else if self.pid <= 1 || self.pid == own {
            Err(format!("pid {} is not a child's", self.pid))
        } else if self.pid == own_group {
            Err("its group is the service's own".to_string())
        } else if !proven {
            Err("its identity no longer matches the start record".to_string())
        } else if kept != Ok(true) {
            Err("SIGCHLD is ignored or unreadable, so the kernel may reap the child".to_string())
        } else {
            Ok(())
        };
        let tried = checked.is_ok();
        let sent = checked.and_then(|()| {
            command_runner::terminate_group(self.pid)
                .map_err(|errno| format!("killpg failed (errno {errno}); no signal was sent"))
        });
        if sent.is_ok() {
            state.signalled = Some(by);
        }
        Stop {
            sent,
            tried,
            evidence,
        }
    }

    /// When the job's thread tries the armed SIGKILL, if one is armed.
    fn kill_due(&self) -> Option<Instant> {
        self.lock().kill_at.as_ref().map(|(at, _)| *at)
    }

    /// The longest the job's thread may wait before it looks again for a SIGKILL an operator's
    /// stop may arm while it waits: the grace, or [`EXIT_POLL`] when the grace is shorter. A
    /// SIGKILL armed during a wait is due a grace later, so the thread sees it in time to wait
    /// for its due time, even when the act's wake never reached it. `None` once the SIGKILL was
    /// tried or the program reaped.
    fn kill_look(&self) -> Option<Duration> {
        let state = self.lock();
        (!state.kill_tried && !state.reaped).then_some(self.grace.max(EXIT_POLL))
    }

    /// The job's thread's one try at the armed SIGKILL, once its time has come at `now`; `None`
    /// before then or with none armed. It runs under this control's lock, so no reap runs beside
    /// it, on [`command_runner::kill_proven_child`]'s proof, read through the job's own kqueue.
    fn kill_if_due(&self, now: Instant) -> Option<KillTry> {
        let mut guard = self.lock();
        let state = &mut *guard;
        if state.kill_at.as_ref().is_none_or(|(at, _)| now < *at) {
            return None;
        }
        let (_, asker) = state.kill_at.take()?;
        state.kill_tried = true;
        let sent = if state.reaped {
            Err("the job's program was reaped; its group is no longer proven its own".to_string())
        } else if state.signalled.is_none() {
            Err("no SIGTERM reached the program, so no SIGKILL may follow".to_string())
        } else {
            let sys = state.sys.as_mut();
            match command_runner::kill_proven_child(sys, self.pid, self.recorded, self.send_kill) {
                Ok(proof) => {
                    state.killed = true;
                    Ok(proof)
                }
                Err(command_runner::KillWithheld::Exited) => return Some(KillTry::Exited),
                Err(command_runner::KillWithheld::Refused(why)) => Err(why),
            }
        };
        Some(KillTry::Tried(Kill { asker, sent }))
    }

    /// Reaps `child` under the lock, once its exit was seen, so the wait returns at once and no
    /// stop runs beside it.
    fn reap(&self, child: &mut std::process::Child) -> std::io::Result<std::process::ExitStatus> {
        let mut state = self.lock();
        state.reaped = true;
        let status = child.wait();
        #[cfg(test)]
        state.note_end(status.as_ref().ok());
        status
    }

    /// Reaps `child` under the lock if it has exited, so no stop runs beside the reap. After an
    /// error no stop is offered either, since the child may be gone.
    fn try_reap(
        &self,
        child: &mut std::process::Child,
    ) -> std::io::Result<Option<std::process::ExitStatus>> {
        let mut state = self.lock();
        let reaped = child.try_wait();
        if !matches!(reaped, Ok(None)) {
            state.reaped = true;
        }
        #[cfg(test)]
        state.note_end(reaped.as_ref().ok().and_then(Option::as_ref));
        reaped
    }

    fn lock(&self) -> MutexGuard<'_, ControlState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What the job's thread hears right after the spawn.
#[cfg(target_os = "macos")]
pub struct Spawned {
    /// The program's pid, which is also its group's id.
    pub pid: i32,
    /// The program's start time, when the process table showed it as this process's child.
    pub start: Option<u64>,
    /// The program's one stop, when its identity was proven.
    pub control: Option<Arc<JobControl>>,
}

/// Starts `job`'s program with its output on `output` and owns it to its end on the calling
/// thread. `spawned` hears the program right after the spawn. Then this watches for its exit,
/// sends its one SIGTERM once the job's `max_secs` pass or its output passes `bound`, telling
/// `on_stop` which stop it was and what it did, tries the one SIGKILL an operator's stop armed
/// once its grace passes, telling `on_kill` what it came to, and reaps it. With no exit watch it
/// polls for the exit instead, with the same stops, SIGKILL and reap.
/// It waits up to two seconds for its held pipe's end of file and its output's lock free and,
/// when the job declares a marker, reads it every [`MARKER_POLL`] for at most the job's bound.
/// Output still held open comes back with the end, for the caller to wait on.
#[cfg(target_os = "macos")]
pub fn run_to_end(
    job: &Prepared,
    output: &Path,
    bound: command_runner::OutputBound,
    spawned: impl FnOnce(Spawned),
    mut on_stop: impl FnMut(StopBy, &Stop),
    mut on_kill: impl FnMut(&Kill),
) -> (JobEnd, Option<OutputOpen>) {
    use std::os::unix::process::ExitStatusExt;
    use std::process::Command;
    use std::sync::mpsc::RecvTimeoutError;

    use super::command_runner::Logged;

    let out = match command_runner::open_output(output) {
        Ok(out) => out,
        Err(why) => return (JobEnd::NotStarted(why), None),
    };
    let kq = match Kqueue::new() {
        Ok(kq) => Arc::new(kq),
        Err(e) => {
            let why = format!("cannot make a kqueue: {e}");
            return (JobEnd::NotStarted(why), None);
        }
    };
    let mut command = Command::new(&job.program);
    command
        .args(&job.args)
        .env_clear()
        .envs(&job.env)
        .current_dir(&job.cwd);
    let Logged {
        mut child,
        watch,
        held_end,
        output: held_output,
    } = match command_runner::spawn_logged(command, out, output) {
        Ok(logged) => logged,
        Err(why) => return (JobEnd::NotStarted(why), None),
    };
    let pgid = i32::try_from(child.id()).ok();
    let mut sys = RealSys::new(Arc::clone(&kq), Arc::default());
    // With no watch, as when the program already exited, the exit is polled for.
    let watched = pgid.is_some_and(|pid| sys.watch_exit(pid).is_ok());
    let control = pgid
        .and_then(|pid| JobControl::proven(pid, &kq, job.kill_grace))
        .map(Arc::new);
    if let Some(pid) = pgid {
        spawned(Spawned {
            pid,
            start: control.as_ref().map(|c| c.start()),
            control: control.clone(),
        });
    }
    let mut stops = Stops {
        control: control.as_deref(),
        deadline: job
            .max_secs
            .and_then(|limit| std::time::Instant::now().checked_add(limit)),
        output: OutputWatch::new(&held_output, bound),
        on_stop: &mut on_stop,
        on_kill: &mut on_kill,
    };
    let exited = watched && watch_until_exit(&mut sys, &mut stops);
    let waited = match (stops.control, exited) {
        (Some(control), true) => control.reap(&mut child),
        (None, true) => child.wait(),
        // The watch is not set up or failed, so the exit is polled for.
        (_, false) => poll_until_exit(&mut child, &mut stops),
    };
    let status = match waited {
        Ok(status) => status,
        Err(e) => {
            let why = format!("waiting for the job's program failed: {e}");
            return (JobEnd::Unknown { why, pgid }, None);
        }
    };
    let code = status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0));
    let stopped = control.as_ref().and_then(|c| c.signalled());
    let killed = control.as_ref().is_some_and(|c| c.killed());
    // A process the job left behind may hold the held pipe or the output file open; then the
    // hold waits for it.
    let drained_by = std::time::Instant::now() + OUTPUT_DRAIN;
    let (output, open) = match held_end.recv_timeout(OUTPUT_DRAIN) {
        Ok(Ok(())) => {
            let _ = watch.join();
            if held_output.free_by(drained_by) {
                (Output::Closed, None)
            } else {
                let open = OutputOpen {
                    pipe: None,
                    output: held_output,
                };
                (Output::Open, Some(open))
            }
        }
        Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) => {
            let _ = watch.join();
            (Output::Unknown, None)
        }
        Err(RecvTimeoutError::Timeout) => {
            let open = OutputOpen {
                pipe: Some((watch, held_end)),
                output: held_output,
            };
            (Output::Open, Some(open))
        }
    };
    let marker_stands = job
        .marker
        .as_deref()
        .is_some_and(|marker| !marker_gone_within(marker, job.marker_wait));
    let end = JobEnd::Exited {
        code,
        pgid,
        marker_stands,
        output,
        stopped,
        killed,
    };
    (end, open)
}

/// How often the exit is polled for when the exit watch is not set up or failed.
#[cfg(target_os = "macos")]
const EXIT_POLL: Duration = Duration::from_millis(100);

/// What may stop a job's program while its thread waits for the exit: its `max_secs`, until
/// `deadline` has acted, and its output bound, each once, through `control`, and the SIGKILL an
/// operator's stop arms there.
#[cfg(target_os = "macos")]
struct Stops<'a, F: FnMut(StopBy, &Stop)> {
    control: Option<&'a JobControl>,
    deadline: Option<std::time::Instant>,
    output: OutputWatch<'a>,
    on_stop: &'a mut F,
    /// Hears the one try at an armed SIGKILL.
    on_kill: &'a mut dyn FnMut(&Kill),
}

#[cfg(target_os = "macos")]
impl<F: FnMut(StopBy, &Stop)> Stops<'_, F> {
    /// How long the wait may last before a stop or an armed SIGKILL is due, or the next look for
    /// a SIGKILL an operator's stop may arm; `None` once all have acted.
    fn left(&self) -> Option<Duration> {
        let now = std::time::Instant::now();
        let max_secs = self.deadline.map(|at| at.saturating_duration_since(now));
        let output = self.output.left(now);
        let kill = self
            .control
            .and_then(JobControl::kill_due)
            .map(|at| at.saturating_duration_since(now));
        let look = self.control.and_then(JobControl::kill_look);
        [max_secs, output, kill, look].into_iter().flatten().min()
    }

    /// Takes each act that is due: the SIGKILL an operator's stop armed once its grace passes,
    /// the one SIGTERM `max_secs` allows once `deadline` passes, and the output bound's once the
    /// file passes it. True when the SIGKILL's proof found the program's exit pending: that read
    /// took the exit from the watch, so the caller reaps the program now.
    fn act(&mut self) -> bool {
        let now = std::time::Instant::now();
        if let Some(control) = self.control {
            match control.kill_if_due(now) {
                Some(KillTry::Exited) => return true,
                Some(KillTry::Tried(kill)) => (self.on_kill)(&kill),
                None => {}
            }
        }
        if self.deadline.is_some_and(|at| now >= at) {
            self.deadline = None;
            self.stop(StopBy::MaxSecs);
        }
        // A program that one SIGTERM already reached gets no second.
        if self.output.passed(now)
            && !self.control.is_some_and(|c| c.signalled().is_some())
            && self.stop(StopBy::OutputBound)
        {
            let line = command_runner::bound_line(self.output.bound.max);
            // The job is stopped either way; a line that cannot be written leaves the file.
            let _ = self.output.held.append(&line);
        }
        false
    }

    /// The one SIGTERM through `control` for `by`, or a refused stop when the program's identity
    /// was not proven; `on_stop` hears it. True when the SIGTERM was sent.
    fn stop(&mut self, by: StopBy) -> bool {
        let stop = match self.control {
            Some(control) => control.terminate(by),
            None => Stop::refused("the job's identity was not proven at its start"),
        };
        (self.on_stop)(by, &stop);
        stop.sent.is_ok()
    }
}

/// The job's output file as its thread reads it: when its size is next read, until the bound has
/// acted.
#[cfg(target_os = "macos")]
struct OutputWatch<'a> {
    held: &'a command_runner::HeldOutput,
    bound: command_runner::OutputBound,
    /// `None` once the bound has acted.
    next: Option<std::time::Instant>,
}

#[cfg(target_os = "macos")]
impl<'a> OutputWatch<'a> {
    fn new(held: &'a command_runner::HeldOutput, bound: command_runner::OutputBound) -> Self {
        let next = std::time::Instant::now().checked_add(bound.poll);
        Self { held, bound, next }
    }

    /// How long until the next read, from `now`; `None` once the bound has acted.
    fn left(&self, now: std::time::Instant) -> Option<Duration> {
        self.next.map(|at| at.saturating_duration_since(now))
    }

    /// Whether a read due at `now` finds the file past the bound. True once at most.
    fn passed(&mut self, now: std::time::Instant) -> bool {
        if self.next.is_none_or(|at| now < at) {
            return false;
        }
        self.next = now.checked_add(self.bound.poll);
        let passed = self.held.size().is_some_and(|size| size > self.bound.max);
        if passed {
            self.next = None;
        }
        passed
    }
}

/// Waits on `sys`'s exit watch until the program exits: true then, false when the watch fails.
/// Each act that comes due on the way is taken ([`Stops::act`]). Each wait lasts at most until
/// the next act is due ([`Stops::left`]): the SIGTERM `max_secs` allows, the output bound's next
/// read, an armed SIGKILL's due time, and, until the SIGKILL was tried or the program reaped, the
/// next look for one an operator's stop may arm, a grace or [`EXIT_POLL`], whichever is longer.
/// With none of these left, as once `max_secs` and the output bound have acted and the SIGKILL
/// was tried, or with no control, nothing more can act, and only the exit or a failed watch ends
/// the wait.
#[cfg(target_os = "macos")]
fn watch_until_exit<F: FnMut(StopBy, &Stop)>(sys: &mut RealSys, stops: &mut Stops<'_, F>) -> bool {
    loop {
        match sys.next_event(stops.left()) {
            Ok(Some(Event::Exit)) => return true,
            Ok(Some(Event::Cancel | Event::Eof) | None) => {
                if stops.act() {
                    return true;
                }
            }
            Err(_) => return false,
        }
    }
}

/// Polls every [`EXIT_POLL`] until the program exits and reaps it, under the stops' control's
/// lock when there is one. Each act that comes due on the way is taken ([`Stops::act`]); an exit
/// it finds pending is reaped by the next try.
#[cfg(target_os = "macos")]
fn poll_until_exit<F: FnMut(StopBy, &Stop)>(
    child: &mut std::process::Child,
    stops: &mut Stops<'_, F>,
) -> std::io::Result<std::process::ExitStatus> {
    loop {
        let reaped = match stops.control {
            Some(control) => control.try_reap(child)?,
            None => child.try_wait()?,
        };
        if let Some(status) = reaped {
            return Ok(status);
        }
        let _exit_pending = stops.act();
        std::thread::sleep(EXIT_POLL);
    }
}

/// Whether `marker` is gone now or goes within `bound`, read every [`MARKER_POLL`].
#[cfg(target_os = "macos")]
fn marker_gone_within(marker: &Path, bound: Duration) -> bool {
    let deadline = std::time::Instant::now() + bound;
    loop {
        if !marker_stands(marker) {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(MARKER_POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heavy_queue::config::tests::GOOD;

    const EXAMPLE: &str = r#"
[operators.orch]
session = "orch-session"
card = "orch-card"

[operator_jobs.gate]
cwd = "/Users/u/repo/lanes/wt-batch3"
argv = ["cargo", "xtask", "ci-job", "changed", "--base", "origin/main"]
requesters = ["orch"]
marker = "/Volumes/FixtureDisk/gate-e2e-running"
max_secs = 7200
[operator_jobs.gate.env]
CASCADE_SCRATCH_ROOT = "/Volumes/FixtureDisk"
CARGO_TARGET_DIR = "/Volumes/FixtureDisk/hylla-build-wt-batch3"
"#;

    /// The example's own `max_secs` line.
    const EXAMPLE_MAX_SECS: &str = "max_secs = 7200";

    /// The test config under `run_env = "operator"` with the example's tables.
    fn operator_text() -> String {
        format!("run_env = \"operator\"\n{GOOD}{EXAMPLE}")
    }

    fn with(from: &str, to: &str) -> String {
        let text = operator_text();
        assert!(text.contains(from), "the example lacks {from:?}");
        text.replacen(from, to, 1)
    }

    #[test]
    fn the_example_config_is_accepted() {
        let config = Config::parse(&operator_text()).unwrap();
        assert_eq!(
            config.operators["orch"],
            crate::heavy_queue::config::Assignment {
                session: "orch-session".into(),
                card: "orch-card".into(),
            }
        );
        let gate = &config.operator_jobs["gate"];
        assert_eq!(gate.cwd, PathBuf::from("/Users/u/repo/lanes/wt-batch3"));
        assert_eq!(gate.argv[..3], ["cargo", "xtask", "ci-job"]);
        assert_eq!(gate.requesters, ["orch"]);
        assert_eq!(
            gate.marker.as_deref(),
            Some(Path::new("/Volumes/FixtureDisk/gate-e2e-running"))
        );
        assert_eq!(gate.marker_wait_secs, DEFAULT_MARKER_WAIT_SECS);
        assert_eq!(gate.max_secs, Some(7200));
        assert_eq!(gate.env["CASCADE_SCRATCH_ROOT"], "/Volumes/FixtureDisk");
        assert_eq!(config.assignment("orch"), config.operators["orch"]);
        assert_eq!(config.assignment("wt-ada").card, config.lane_notice_card);
    }

    /// The nightly job is declared as the gate is: in the gate's checkout, under the gate's
    /// environment, started by orch. It runs `ci-job nightly` and, with no marker, holds every
    /// session while it runs.
    #[test]
    fn a_nightly_job_declared_like_the_gate_is_accepted() {
        let nightly = r#"
[operator_jobs.nightly]
cwd = "/Users/u/repo/lanes/wt-batch3"
argv = ["cargo", "xtask", "ci-job", "nightly"]
requesters = ["orch"]
max_secs = 10800
[operator_jobs.nightly.env]
CASCADE_SCRATCH_ROOT = "/Volumes/FixtureDisk"
CARGO_TARGET_DIR = "/Volumes/FixtureDisk/hylla-build-wt-batch3"
"#;
        let config = Config::parse(&format!("{}{nightly}", operator_text())).unwrap();
        let (job, gate) = (
            &config.operator_jobs["nightly"],
            &config.operator_jobs["gate"],
        );
        assert_eq!(job.argv, ["cargo", "xtask", "ci-job", "nightly"]);
        assert_eq!(
            (&job.cwd, &job.env, &job.requesters),
            (&gate.cwd, &gate.env, &gate.requesters)
        );
        assert_eq!(job.form(), Form::Strict);
    }

    #[test]
    fn beside_with_no_marker_is_refused() {
        // The leading newline keeps the top-level `gate_marker` line out of the replacement.
        let job_marker = "\nmarker = \"/Volumes/FixtureDisk/gate-e2e-running\"";
        let text = with(job_marker, "\nbeside = true");
        let err = Config::parse(&text).unwrap_err();
        assert!(
            err.contains("operator_jobs.gate.beside") && err.contains("never hold"),
            "{err}"
        );
        let text = with(job_marker, "\nbeside = false");
        let config = Config::parse(&text);
        assert!(config.is_ok(), "a strict job needs no marker: {config:?}");
    }

    #[test]
    fn a_job_with_no_max_secs_is_refused_whether_strict_or_beside() {
        let no_max = |text: String| {
            assert!(
                text.contains(EXAMPLE_MAX_SECS),
                "the example lacks its max_secs"
            );
            text.replacen(&format!("\n{EXAMPLE_MAX_SECS}"), "", 1)
        };
        let names_it = |err: &str| {
            err.contains("no `operator_jobs.gate.max_secs`") && err.contains("no limit")
        };
        let err = Config::parse(&no_max(operator_text())).unwrap_err();
        assert!(names_it(&err), "a strict job: {err}");
        let line = "requesters = [\"orch\"]\nbeside = false";
        let err = Config::parse(&no_max(with(r#"requesters = ["orch"]"#, line))).unwrap_err();
        assert!(names_it(&err), "beside = false: {err}");
        let line = "requesters = [\"orch\"]\nbeside = true";
        let err = Config::parse(&no_max(with(r#"requesters = ["orch"]"#, line))).unwrap_err();
        assert!(names_it(&err), "a beside job with its marker: {err}");
        // A beside job with no marker is refused for its marker first.
        let job_marker = "\nmarker = \"/Volumes/FixtureDisk/gate-e2e-running\"";
        let err = Config::parse(&no_max(with(job_marker, "\nbeside = true"))).unwrap_err();
        assert!(err.contains("operator_jobs.gate.beside"), "{err}");
    }

    #[test]
    fn beside_false_and_beside_absent_are_the_same_strict_job() {
        let absent = Config::parse(&operator_text()).unwrap();
        let line = "requesters = [\"orch\"]\nbeside = false";
        let off = Config::parse(&with(r#"requesters = ["orch"]"#, line)).unwrap();
        assert_eq!(off.operator_jobs["gate"], absent.operator_jobs["gate"]);
        assert!(!absent.operator_jobs["gate"].beside);
        assert_eq!(absent.operator_jobs["gate"].form(), Form::Strict);
        let line = "requesters = [\"orch\"]\nbeside = true";
        let on = Config::parse(&with(r#"requesters = ["orch"]"#, line)).unwrap();
        let marker = PathBuf::from("/Volumes/FixtureDisk/gate-e2e-running");
        assert_eq!(on.operator_jobs["gate"].form(), Form::Beside(marker));
    }

    #[test]
    fn a_relative_cwd_is_refused() {
        let text = with(
            r#"cwd = "/Users/u/repo/lanes/wt-batch3""#,
            r#"cwd = "lanes/wt-batch3""#,
        );
        let err = Config::parse(&text).unwrap_err();
        assert!(
            err.contains("operator_jobs.gate.cwd") && err.contains("not an absolute path"),
            "{err}"
        );
    }

    #[test]
    fn an_empty_argv_is_refused() {
        let text = with(
            r#"argv = ["cargo", "xtask", "ci-job", "changed", "--base", "origin/main"]"#,
            "argv = []",
        );
        let err = Config::parse(&text).unwrap_err();
        assert!(err.contains("empty `operator_jobs.gate.argv`"), "{err}");
    }

    #[test]
    fn a_relative_program_is_refused_and_an_absolute_one_taken() {
        let text = with(r#"argv = ["cargo", "#, r#"argv = ["bin/cargo", "#);
        let err = Config::parse(&text).unwrap_err();
        assert!(err.contains("not an absolute path"), "{err}");
        let text = with(
            r#"argv = ["cargo", "#,
            r#"argv = ["/Users/u/.cargo/bin/cargo", "#,
        );
        assert!(Config::parse(&text).is_ok());
    }

    #[test]
    fn a_requester_not_in_operators_is_refused() {
        let text = with(r#"requesters = ["orch"]"#, r#"requesters = ["ada"]"#);
        let err = Config::parse(&text).unwrap_err();
        assert!(err.contains("not in [operators]"), "{err}");
    }

    #[test]
    fn the_tables_under_a_sealed_config_are_refused_by_name() {
        let err = Config::parse(&format!("{GOOD}{EXAMPLE}")).unwrap_err();
        assert!(err.contains("`operator_jobs`"), "{err}");
        let only_operators = EXAMPLE.split("[operator_jobs.gate]").next().unwrap();
        let err = Config::parse(&format!("{GOOD}{only_operators}")).unwrap_err();
        assert!(err.contains("`operators`"), "{err}");
    }

    #[test]
    fn an_unknown_key_in_a_job_is_refused() {
        let text = with(
            r#"requesters = ["orch"]"#,
            "requesters = [\"orch\"]\nshell = true",
        );
        let err = Config::parse(&text).unwrap_err();
        assert!(err.contains("shell"), "{err}");
    }

    #[test]
    fn a_job_may_not_set_path_or_a_malformed_key() {
        for (line, says) in [
            ("PATH = \"/bin\"", "sets PATH"),
            ("lower = \"x\"", "not [A-Z_][A-Z0-9_]*"),
            (
                "HEAVY_JOB_MARKER = \"/x\"",
                "sets HEAVY_JOB_MARKER in `operator_jobs.gate.env`; the service sets it from \
                 `operator_jobs.gate.marker`",
            ),
        ] {
            let env = format!("[operator_jobs.gate.env]\n{line}\n");
            let text = with("[operator_jobs.gate.env]\n", &env);
            let err = Config::parse(&text).unwrap_err();
            assert!(err.contains(says), "{line}: {err}");
        }
    }

    #[test]
    fn prepare_gives_the_configured_cargo_the_fixed_values_and_no_other_key() {
        let config = Config::parse(&operator_text()).unwrap();
        let service_env = [
            ("HOME", "/Users/u"),
            ("LANG", "C"),
            ("RUST_LOG", "debug"),
            ("CARGO_TARGET_DIR", "/elsewhere"),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()));
        let gate = &config.operator_jobs["gate"];
        let prepared = gate.prepare(&config, "orch", "k1", &service_env);
        assert_eq!(prepared.program, config.cargo);
        assert_eq!(prepared.args[0], "xtask");
        assert_eq!(prepared.cwd, gate.cwd);
        assert_eq!(prepared.env["PATH"], config.path);
        assert_eq!(prepared.env["HOME"], "/Users/u");
        assert_eq!(
            prepared.env["CARGO_TARGET_DIR"],
            "/Volumes/FixtureDisk/hylla-build-wt-batch3"
        );
        let keys: Vec<&str> = prepared.env.keys().map(String::as_str).collect();
        let want = [
            "CARGO_TARGET_DIR",
            "CASCADE_SCRATCH_ROOT",
            JOB_MARKER_ENV,
            "HOME",
            "LANG",
            "PATH",
        ];
        assert_eq!(keys, want);
        assert_eq!(
            prepared.env[JOB_MARKER_ENV],
            "/Volumes/FixtureDisk/gate-e2e-running"
        );
        assert_eq!(
            prepared.marker_wait,
            Duration::from_secs(DEFAULT_MARKER_WAIT_SECS)
        );
    }

    #[test]
    fn the_request_hash_names_the_job_the_requester_and_the_key() {
        let one = request_hash("gate", "orch", "k1");
        assert_eq!(one, request_hash("gate", "orch", "k1"));
        assert_ne!(one, request_hash("lint", "orch", "k1"));
        assert_ne!(one, request_hash("gate", "ops", "k1"));
        assert_ne!(one, request_hash("gate", "orch", "k2"));
    }

    #[test]
    fn a_kept_hold_lifts_only_once_all_its_evidence_is_in() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("marker");
        fs::write(&marker, "").unwrap();
        let held = Held {
            marker: Some(marker.clone()),
            marker_unknown: false,
            group: Group::Empty(4242),
            output_open: false,
            since: 0,
            limit_secs: DEFAULT_HELD_LIMIT_SECS,
            expired: false,
        };
        assert!(!held.lifts(|_| Some(true)), "the marker stands");
        fs::remove_file(&marker).unwrap();
        assert!(!held.lifts(|_| Some(false)), "the group has a member");
        assert!(!held.lifts(|_| None), "the group could not be read whole");
        assert!(held.lifts(|pgid| Some(pgid == 4242)));
        let open = Held {
            output_open: true,
            ..held.clone()
        };
        assert!(!open.lifts(|_| Some(true)), "the output is open");
        let unknown = Held {
            marker: None,
            marker_unknown: true,
            ..held.clone()
        };
        assert!(!unknown.lifts(|_| Some(true)), "the marker is not known");
        assert!(
            unknown
                .record_text("gate")
                .contains("its marker is not known"),
            "{unknown:?}"
        );
        // A hold its limit lifted still frees its record only on its evidence.
        for (group, lifts) in [
            (Group::Reaped, true),
            (Group::Unknown, false),
            (Group::Empty(1), false),
        ] {
            let held = Held {
                marker: None,
                marker_unknown: false,
                group,
                output_open: false,
                since: 0,
                limit_secs: DEFAULT_HELD_LIMIT_SECS,
                expired: true,
            };
            assert_eq!(held.lifts(|_| Some(true)), lifts, "{group:?}");
        }
        let text = held.record_text("gate");
        assert!(
            text.contains("4242") && text.contains("remove the marker"),
            "{text}"
        );
    }

    #[test]
    fn a_marker_stands_until_it_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("marker");
        assert!(!marker_stands(&marker));
        fs::write(&marker, "").unwrap();
        assert!(marker_stands(&marker));
    }

    #[test]
    fn max_secs_zero_or_over_the_bound_is_refused() {
        for secs in [0, MAX_SECS_MAX + 1] {
            let text = with(EXAMPLE_MAX_SECS, &format!("max_secs = {secs}"));
            let err = Config::parse(&text).unwrap_err();
            assert!(err.contains("operator_jobs.gate.max_secs"), "{secs}: {err}");
        }
        for secs in [1, MAX_SECS_MAX] {
            let text = with(EXAMPLE_MAX_SECS, &format!("max_secs = {secs}"));
            let config = Config::parse(&text).unwrap();
            assert_eq!(config.operator_jobs["gate"].max_secs, Some(secs));
        }
    }

    #[test]
    fn max_wait_secs_defaults_to_600_and_zero_or_over_the_bound_is_refused() {
        let config = Config::parse(&operator_text()).unwrap();
        assert_eq!(
            config.operator_jobs["gate"].max_wait_secs,
            DEFAULT_MAX_WAIT_SECS
        );
        for secs in [0, MAX_WAIT_SECS_MAX + 1] {
            let line = format!("requesters = [\"orch\"]\nmax_wait_secs = {secs}");
            let text = with(r#"requesters = ["orch"]"#, &line);
            let err = Config::parse(&text).unwrap_err();
            assert!(
                err.contains("operator_jobs.gate.max_wait_secs"),
                "{secs}: {err}"
            );
        }
        for secs in [1, MAX_WAIT_SECS_MAX] {
            let line = format!("requesters = [\"orch\"]\nmax_wait_secs = {secs}");
            let config = Config::parse(&with(r#"requesters = ["orch"]"#, &line)).unwrap();
            assert_eq!(config.operator_jobs["gate"].max_wait_secs, secs);
        }
    }

    #[test]
    fn max_drain_secs_defaults_to_1800_and_zero_or_over_the_bound_is_refused() {
        let config = Config::parse(&operator_text()).unwrap();
        assert_eq!(
            config.operator_jobs["gate"].max_drain_secs,
            DEFAULT_MAX_DRAIN_SECS
        );
        assert_eq!(DEFAULT_MAX_DRAIN_SECS, 1800);
        for secs in [0, MAX_DRAIN_SECS_MAX + 1] {
            let line = format!("requesters = [\"orch\"]\nmax_drain_secs = {secs}");
            let text = with(r#"requesters = ["orch"]"#, &line);
            let err = Config::parse(&text).unwrap_err();
            assert!(
                err.contains("operator_jobs.gate.max_drain_secs"),
                "{secs}: {err}"
            );
        }
        for secs in [1, MAX_DRAIN_SECS_MAX] {
            let line = format!("requesters = [\"orch\"]\nmax_drain_secs = {secs}");
            let config = Config::parse(&with(r#"requesters = ["orch"]"#, &line)).unwrap();
            assert_eq!(config.operator_jobs["gate"].max_drain_secs, secs);
        }
    }

    #[test]
    fn held_limit_secs_defaults_to_3600_and_zero_or_over_the_bound_is_refused() {
        let config = Config::parse(&operator_text()).unwrap();
        assert_eq!(
            config.operator_jobs["gate"].held_limit_secs,
            DEFAULT_HELD_LIMIT_SECS
        );
        assert_eq!(DEFAULT_HELD_LIMIT_SECS, 3600);
        for secs in [0, HELD_LIMIT_SECS_MAX + 1] {
            let line = format!("requesters = [\"orch\"]\nheld_limit_secs = {secs}");
            let text = with(r#"requesters = ["orch"]"#, &line);
            let err = Config::parse(&text).unwrap_err();
            assert!(
                err.contains("operator_jobs.gate.held_limit_secs"),
                "{secs}: {err}"
            );
        }
        for secs in [1, HELD_LIMIT_SECS_MAX] {
            let line = format!("requesters = [\"orch\"]\nheld_limit_secs = {secs}");
            let config = Config::parse(&with(r#"requesters = ["orch"]"#, &line)).unwrap();
            assert_eq!(config.operator_jobs["gate"].held_limit_secs, secs);
        }
    }

    #[test]
    fn a_floor_needs_both_its_volume_and_more_than_0_gib() {
        let refused = [
            ("floor_gib = 30", "set both or neither"),
            (
                "floor_volume = \"/Volumes/FixtureDisk\"",
                "set both or neither",
            ),
            (
                "floor_volume = \"/Volumes/FixtureDisk\"\nfloor_gib = 0",
                "checks nothing",
            ),
            (
                "floor_volume = \"relative\"\nfloor_gib = 30",
                "operator_jobs.gate.floor_volume",
            ),
        ];
        for (keys, expected) in refused {
            let line = format!("requesters = [\"orch\"]\n{keys}");
            let err = Config::parse(&with(r#"requesters = ["orch"]"#, &line)).unwrap_err();
            assert!(err.contains(expected), "{keys}: {err}");
        }
        let line =
            "requesters = [\"orch\"]\nfloor_volume = \"/Volumes/FixtureDisk\"\nfloor_gib = 30";
        let config = Config::parse(&with(r#"requesters = ["orch"]"#, line)).unwrap();
        let job = &config.operator_jobs["gate"];
        assert_eq!(
            job.floor_volume.as_deref(),
            Some(Path::new("/Volumes/FixtureDisk"))
        );
        assert_eq!(job.floor_gib, Some(30));
    }

    #[cfg(target_os = "macos")]
    mod run {
        //! Real `sh` children in owned temp folders; every wait is bounded and every test reaps
        //! its child before its folder goes.

        use std::sync::mpsc;
        use std::thread::{self, JoinHandle};
        use std::time::Instant;

        use super::*;
        use crate::heavy_queue::fixture_runner::{Decision, Wait};

        /// The longest any test waits for one thing.
        const PATIENCE: Duration = Duration::from_secs(20);

        fn prepared(dir: &Path, script: &str, max_secs: Option<u64>) -> Prepared {
            Prepared {
                program: PathBuf::from("/bin/sh"),
                args: vec!["-c".into(), script.into()],
                cwd: dir.to_path_buf(),
                env: BTreeMap::from([("PATH".to_string(), "/usr/bin:/bin".to_string())]),
                marker: None,
                marker_wait: Duration::ZERO,
                max_secs: max_secs.map(Duration::from_secs),
                kill_grace: GRACE,
            }
        }

        /// The grace before an operator's SIGKILL in these tests.
        const GRACE: Duration = Duration::from_millis(200);

        /// A job run to its end on a thread of its own, with what it heard on the way.
        struct Running {
            spawned: mpsc::Receiver<Spawned>,
            stops: mpsc::Receiver<(StopBy, Stop)>,
            kills: mpsc::Receiver<Kill>,
            ended: mpsc::Receiver<JobEnd>,
            thread: JoinHandle<()>,
        }

        impl Running {
            fn start(job: Prepared, output: PathBuf) -> Self {
                Self::start_bounded(job, output, command_runner::OutputBound::RUN)
            }

            fn start_bounded(
                job: Prepared,
                output: PathBuf,
                bound: command_runner::OutputBound,
            ) -> Self {
                let (spawned_tx, spawned) = mpsc::channel();
                let (stop_tx, stops) = mpsc::channel();
                let (kill_tx, kills) = mpsc::channel();
                let (end_tx, ended) = mpsc::channel();
                let thread = thread::spawn(move || {
                    let (end, open) = run_to_end(
                        &job,
                        &output,
                        bound,
                        |spawned| spawned_tx.send(spawned).unwrap(),
                        |by, stop| stop_tx.send((by, stop.clone())).unwrap(),
                        |kill| kill_tx.send(kill.clone()).unwrap(),
                    );
                    assert!(open.is_none(), "the output stayed open");
                    end_tx.send(end).unwrap();
                });
                Self {
                    spawned,
                    stops,
                    kills,
                    ended,
                    thread,
                }
            }

            fn spawned(&self) -> Spawned {
                self.spawned.recv_timeout(PATIENCE).unwrap()
            }

            fn end(self) -> JobEnd {
                let end = self.ended.recv_timeout(PATIENCE).unwrap();
                self.thread.join().unwrap();
                end
            }
        }

        #[test]
        fn an_operator_job_leads_a_session_of_its_own() {
            let dir = tempfile::tempdir().unwrap();
            let job = prepared(dir.path(), "sleep 12", None);
            let running = Running::start(job, dir.path().join("out"));
            let spawned = running.spawned();
            let pid = spawned.pid;
            // SAFETY: `getsid` only reads the process table.
            let (session, ours) = unsafe { (libc::getsid(pid), libc::getsid(0)) };
            let control = spawned.control.expect("the job's identity is proven");
            assert_eq!(spawned.start, Some(control.start()));
            control.terminate(StopBy::Console).sent.unwrap();
            assert_eq!(session, pid, "the job leads its session");
            assert_ne!(session, ours, "which is not the test's session");
            let end = running.end();
            let want = JobEnd::Exited {
                code: 128 + libc::SIGTERM,
                pgid: Some(pid),
                marker_stands: false,
                output: Output::Closed,
                stopped: Some(StopBy::Console),
                killed: false,
            };
            assert_eq!(end, want);
        }

        #[test]
        fn a_job_writes_straight_to_its_output_file() {
            let dir = tempfile::tempdir().unwrap();
            let output = dir.path().join("out");
            // It says whether its stdout and stderr are the file itself.
            let script = "if [ -f /dev/fd/1 ] && [ -f /dev/fd/2 ]; then echo direct; fi; \
                          echo err >&2";
            let job = prepared(dir.path(), script, None);
            match Running::start(job, output.clone()).end() {
                JobEnd::Exited { code, output, .. } => {
                    assert_eq!(code, 0);
                    assert_eq!(output, Output::Closed);
                }
                other => panic!("the job's end: {other:?}"),
            }
            assert_eq!(fs::read_to_string(&output).unwrap(), "direct\nerr\n");
        }

        #[test]
        fn an_output_file_that_already_stands_starts_nothing() {
            let dir = tempfile::tempdir().unwrap();
            let output = dir.path().join("out");
            fs::write(&output, "kept").unwrap();
            let job = prepared(dir.path(), "touch ran", None);
            let (end, open) = run_to_end(
                &job,
                &output,
                command_runner::OutputBound::RUN,
                |_| panic!("nothing spawned"),
                |_, _| {},
                |_| panic!("nothing killed"),
            );
            assert!(matches!(end, JobEnd::NotStarted(_)), "{end:?}");
            assert!(open.is_none());
            assert_eq!(fs::read_to_string(&output).unwrap(), "kept");
            assert!(!dir.path().join("ran").exists(), "the job never ran");
        }

        #[test]
        fn a_stop_sends_one_sigterm_and_never_a_second() {
            let dir = tempfile::tempdir().unwrap();
            // The job ignores the SIGTERM, so it is still unreaped when the second stop comes. It
            // makes `ready` once its trap is set, and the stop waits for that.
            let script = "trap '' TERM; : > ready; i=0; while [ ! -e go ] && [ $i -lt 400 ]; do \
                          sleep 0.05; i=$((i+1)); done; exit 0";
            let job = prepared(dir.path(), script, None);
            let running = Running::start(job, dir.path().join("out"));
            let control = running.spawned().control.unwrap();
            let deadline = Instant::now() + PATIENCE;
            while !dir.path().join("ready").exists() {
                assert!(Instant::now() < deadline, "the job never set its trap");
                thread::sleep(Duration::from_millis(20));
            }
            let first = control.terminate(StopBy::Console);
            assert_eq!(first.sent, Ok(()), "{:?}", first.evidence);
            assert_eq!(first.evidence["reaped"], serde_json::json!(false));
            let second = control.terminate(StopBy::Console);
            let why = second.sent.unwrap_err();
            assert!(why.contains("already sent"), "{why}");
            fs::write(dir.path().join("go"), "").unwrap();
            match running.end() {
                JobEnd::Exited { code, stopped, .. } => {
                    assert_eq!(code, 0);
                    assert_eq!(stopped, Some(StopBy::Console));
                }
                other => panic!("the job's end: {other:?}"),
            }
            let late = control.terminate(StopBy::Console).sent.unwrap_err();
            assert!(late.contains("reaped"), "{late}");
            assert!(control.reaped());
        }

        #[test]
        fn a_stop_after_the_reap_is_refused() {
            let dir = tempfile::tempdir().unwrap();
            let job = prepared(dir.path(), "exit 0", None);
            let running = Running::start(job, dir.path().join("out"));
            let control = running.spawned().control;
            let end = running.end();
            assert!(matches!(end, JobEnd::Exited { code: 0, .. }), "{end:?}");
            // An exit before the identity read offers no control at all.
            if let Some(control) = control {
                let why = control.terminate(StopBy::Console).sent.unwrap_err();
                assert!(why.contains("reaped"), "{why}");
                assert_eq!(control.signalled(), None);
            }
        }

        #[test]
        fn max_secs_stops_a_hung_job() {
            let dir = tempfile::tempdir().unwrap();
            let job = prepared(dir.path(), "sleep 30", Some(1));
            let began = Instant::now();
            let running = Running::start(job, dir.path().join("out"));
            let (by, stop) = running.stops.recv_timeout(PATIENCE).unwrap();
            assert_eq!(by, StopBy::MaxSecs);
            assert_eq!(stop.sent, Ok(()), "{:?}", stop.evidence);
            match running.end() {
                JobEnd::Exited { code, stopped, .. } => {
                    assert_eq!(code, 128 + libc::SIGTERM);
                    assert_eq!(stopped, Some(StopBy::MaxSecs));
                }
                other => panic!("the job's end: {other:?}"),
            }
            assert!(began.elapsed() < Duration::from_secs(10));
        }

        #[test]
        fn a_job_whose_output_passes_the_bound_is_stopped_once_and_its_file_says_so() {
            let dir = tempfile::tempdir().unwrap();
            let output = dir.path().join("out");
            let bound = command_runner::OutputBound {
                max: 4096,
                poll: Duration::from_millis(20),
            };
            // 200 lines of 41 bytes pass the bound; the sleep keeps the job alive until its stop.
            let script = "i=0; while [ $i -lt 200 ]; do \
                          echo 0123456789012345678901234567890123456789; i=$((i+1)); done; \
                          exec sleep 20";
            let job = prepared(dir.path(), script, None);
            let running = Running::start_bounded(job, output.clone(), bound);
            let (by, stop) = running.stops.recv_timeout(PATIENCE).unwrap();
            assert_eq!(by, StopBy::OutputBound);
            assert_eq!(stop.sent, Ok(()), "{:?}", stop.evidence);
            match running.end() {
                JobEnd::Exited { code, stopped, .. } => {
                    assert_eq!(code, 128 + libc::SIGTERM);
                    assert_eq!(stopped, Some(StopBy::OutputBound));
                }
                other => panic!("the job's end: {other:?}"),
            }
            // The job may still write after the last line, so only its one copy is asserted.
            let text = fs::read_to_string(&output).unwrap();
            let line = command_runner::bound_line(bound.max);
            assert_eq!(text.matches(&line).count(), 1, "{text:?}");
        }

        /// A job that ignores SIGTERM from before `ready` is made, and exits 0 once `go` comes,
        /// waiting at most twenty seconds.
        const IGNORES_TERM: &str = "trap '' TERM; : > ready; i=0; while [ ! -e go ] && \
                                    [ $i -lt 400 ]; do sleep 0.05; i=$((i+1)); done; exit 0";

        /// Waits until the job in `dir` made its `ready` file.
        fn ready(dir: &Path) {
            let deadline = Instant::now() + PATIENCE;
            while !dir.join("ready").exists() {
                assert!(Instant::now() < deadline, "the job never set its trap");
                thread::sleep(Duration::from_millis(20));
            }
        }

        /// An operator's act as its intent line names it.
        fn asker() -> serde_json::Value {
            serde_json::json!({ "by": "operator:orch", "reason": "the gate hangs" })
        }

        #[test]
        fn an_operators_stop_kills_a_job_that_ignores_its_sigterm_once_after_the_grace() {
            let dir = tempfile::tempdir().unwrap();
            let job = prepared(dir.path(), IGNORES_TERM, None);
            let running = Running::start(job, dir.path().join("out"));
            let control = running
                .spawned()
                .control
                .expect("the job's identity is proven");
            ready(dir.path());
            let asked = Instant::now();
            let stop = control.terminate_for_operator(asker());
            assert_eq!(stop.sent, Ok(()), "{:?}", stop.evidence);
            assert_eq!(stop.evidence["sigkill_armed"], serde_json::json!(true));
            let kill = running.kills.recv_timeout(PATIENCE).unwrap();
            assert!(
                asked.elapsed() >= GRACE,
                "the SIGKILL came before its grace"
            );
            let proof = kill.sent.expect("the SIGKILL was sent");
            let pid = control.pid();
            // SAFETY: getpid takes no arguments.
            let own = unsafe { libc::getpid() };
            assert_eq!((proof.pid, proof.pgid, proof.ppid), (pid, pid, own));
            assert_eq!(proof.recorded_start, control.start());
            assert_eq!(proof.start_now, control.start());
            assert_eq!(kill.asker, asker());
            let end = running.ended.recv_timeout(PATIENCE).unwrap();
            running.thread.join().unwrap();
            match end {
                JobEnd::Exited {
                    code,
                    stopped,
                    killed,
                    ..
                } => {
                    assert_eq!(code, 128 + libc::SIGKILL);
                    assert_eq!(stopped, Some(StopBy::Operator));
                    assert!(killed, "the end says the SIGKILL was sent");
                }
                other => panic!("the job's end: {other:?}"),
            }
            assert_eq!(
                control.ended_by(),
                Some(libc::SIGKILL),
                "it died by the SIGKILL"
            );
            assert!(control.killed());
            assert!(running.kills.try_recv().is_err(), "one SIGKILL at most");
            assert!(control.reaped() && !control.kill_armed());
            let late = control.terminate_for_operator(asker());
            assert!(late.sent.is_err());
            assert_eq!(late.evidence["sigkill_armed"], serde_json::json!(false));
        }

        #[test]
        fn an_operators_stop_of_a_job_that_obeys_its_sigterm_sends_no_sigkill() {
            let dir = tempfile::tempdir().unwrap();
            let mut job = prepared(dir.path(), "sleep 12", None);
            // Long past the SIGTERM's effect, so the reap comes first.
            job.kill_grace = PATIENCE;
            let running = Running::start(job, dir.path().join("out"));
            let control = running
                .spawned()
                .control
                .expect("the job's identity is proven");
            let stop = control.terminate_for_operator(asker());
            assert_eq!(stop.sent, Ok(()), "{:?}", stop.evidence);
            let end = running.ended.recv_timeout(PATIENCE).unwrap();
            running.thread.join().unwrap();
            match end {
                JobEnd::Exited {
                    code,
                    stopped,
                    killed,
                    ..
                } => {
                    assert_eq!(code, 128 + libc::SIGTERM);
                    assert_eq!(stopped, Some(StopBy::Operator));
                    assert!(!killed, "no SIGKILL was sent");
                }
                other => panic!("the job's end: {other:?}"),
            }
            assert!(running.kills.try_recv().is_err(), "no SIGKILL was tried");
        }

        #[test]
        fn an_operators_sigkill_is_not_due_before_its_grace_and_is_sent_once_it_is() {
            let dir = tempfile::tempdir().unwrap();
            let mut job = prepared(dir.path(), IGNORES_TERM, None);
            // Long enough that the job's own thread never reaches it: the test takes it.
            job.kill_grace = PATIENCE;
            let running = Running::start(job, dir.path().join("out"));
            let control = running
                .spawned()
                .control
                .expect("the job's identity is proven");
            ready(dir.path());
            let asked = Instant::now();
            let stop = control.terminate_for_operator(asker());
            assert_eq!(stop.sent, Ok(()), "{:?}", stop.evidence);
            assert_eq!(stop.evidence["sigkill_armed_now"], serde_json::json!(true));
            let due = control.kill_due().expect("the SIGKILL is armed");
            assert!(
                due >= asked + PATIENCE,
                "the SIGKILL is due after its grace"
            );
            let early = due.checked_sub(Duration::from_millis(1)).unwrap();
            assert!(
                control.kill_if_due(early).is_none(),
                "nothing is sent early"
            );
            assert!(control.kill_armed() && !control.killed() && !control.reaped());
            match control.kill_if_due(due) {
                Some(KillTry::Tried(Kill { sent: Ok(_), .. })) => {}
                Some(KillTry::Tried(Kill { sent: Err(why), .. })) => panic!("refused: {why}"),
                Some(KillTry::Exited) => panic!("the program had exited"),
                None => panic!("the SIGKILL was not due at its time"),
            }
            assert!(control.killed() && !control.kill_armed());
            assert!(control.kill_if_due(due).is_none(), "one SIGKILL at most");
            let end = running.ended.recv_timeout(PATIENCE).unwrap();
            running.thread.join().unwrap();
            match end {
                JobEnd::Exited { code, killed, .. } => {
                    assert_eq!(code, 128 + libc::SIGKILL);
                    assert!(killed, "the end says the SIGKILL was sent");
                }
                other => panic!("the job's end: {other:?}"),
            }
            assert_eq!(
                control.ended_by(),
                Some(libc::SIGKILL),
                "it died by the SIGKILL"
            );
            assert!(
                running.kills.try_recv().is_err(),
                "the job's thread tried none"
            );
        }

        #[test]
        fn an_operators_sigkill_is_sent_after_its_grace_when_the_wake_fails() {
            let dir = tempfile::tempdir().unwrap();
            let job = prepared(dir.path(), IGNORES_TERM, None);
            // The output is not read again in the test's time, and no max_secs is set, so only
            // the look for the SIGKILL bounds the thread's wait.
            let bound = command_runner::OutputBound {
                max: u64::MAX,
                poll: PATIENCE * 10,
            };
            let running = Running::start_bounded(job, dir.path().join("out"), bound);
            let control = running
                .spawned()
                .control
                .expect("the job's identity is proven");
            ready(dir.path());
            let asked = Instant::now();
            let stop = control.terminate_for_operator_waking(asker(), |_| {
                Err(std::io::Error::other("the wake failed"))
            });
            assert_eq!(stop.sent, Ok(()), "{:?}", stop.evidence);
            assert_eq!(stop.evidence["sigkill_armed_now"], serde_json::json!(true));
            // The job would end by itself after twenty seconds; the SIGKILL comes long before.
            let kill = running
                .kills
                .recv_timeout(PATIENCE / 2)
                .expect("the SIGKILL came with no wake");
            assert!(
                asked.elapsed() >= GRACE,
                "the SIGKILL came before its grace"
            );
            kill.sent.expect("the SIGKILL was sent");
            assert!(running.kills.try_recv().is_err(), "one SIGKILL at most");
            match running.end() {
                JobEnd::Exited { code, killed, .. } => {
                    assert_eq!(code, 128 + libc::SIGKILL);
                    assert!(killed, "the end says the SIGKILL was sent");
                }
                other => panic!("the job's end: {other:?}"),
            }
            assert_eq!(
                control.ended_by(),
                Some(libc::SIGKILL),
                "it died by the SIGKILL"
            );
        }

        /// A pid no process has: above the highest pid macOS gives.
        const NO_PID: i32 = 0x3fff_fff0;

        /// What the stand-in's process table shows for [`NO_PID`], at the spawn and now: the
        /// stand-in its parent, and its group its own.
        const INFO: ProcInfo = ProcInfo {
            ppid: 100,
            pgid: NO_PID,
            status: 0,
            start: 1,
        };

        /// A stand-in kernel whose table proves [`NO_PID`] the control's unreaped program, so
        /// only the control's own guards stand between an armed SIGKILL and its send. It never
        /// signals and never reaps.
        struct Proving {
            decision: Decision,
            /// One exit is pending in the kqueue.
            exit_pending: bool,
        }

        impl Sys for Proving {
            fn own_pid(&self) -> i32 {
                100
            }

            fn decision(&self) -> &Decision {
                &self.decision
            }

            fn watch_exit(&mut self, _pid: i32) -> Result<(), i32> {
                Ok(())
            }

            fn next_event(&mut self, _timeout: Option<Duration>) -> Result<Option<Event>, i32> {
                let pending = std::mem::take(&mut self.exit_pending);
                Ok(pending.then_some(Event::Exit))
            }

            fn reap(&mut self, _pid: i32) -> Result<Wait, i32> {
                panic!("the control never reaps through its stand-in");
            }

            fn proc_info(&mut self, _pid: i32) -> Result<ProcInfo, i32> {
                Ok(INFO)
            }

            fn group_pids(&mut self, _pgid: i32, _capacity: usize) -> Result<Vec<i32>, i32> {
                Ok(Vec::new())
            }

            fn children_kept(&mut self) -> Result<bool, i32> {
                Ok(true)
            }

            fn terminate(&mut self, _pid: i32) -> Result<(), i32> {
                panic!("the control never signals through terminate");
            }
        }

        /// A control of [`NO_PID`] over the stand-in, whose program had its one SIGTERM from an
        /// operator's act and whose armed SIGKILL is due now. `reaped` says its program was
        /// reaped; `exit_pending` that its exit waits in the kqueue. Its sends go to the counting
        /// stand-in, which sends nothing.
        fn armed(reaped: bool, exit_pending: bool) -> JobControl {
            let sys = Proving {
                decision: Decision::default(),
                exit_pending,
            };
            JobControl {
                pid: NO_PID,
                recorded: INFO,
                grace: Duration::ZERO,
                kq: Arc::new(Kqueue::new().unwrap()),
                send_kill: command_runner::counted_kills::send,
                state: Mutex::new(ControlState {
                    sys: Box::new(sys),
                    reaped,
                    signalled: Some(StopBy::Operator),
                    kill_at: Some((Instant::now(), asker())),
                    kill_tried: false,
                    killed: false,
                    ended_by: None,
                }),
            }
        }

        #[test]
        fn the_kill_state_is_one_read_of_the_arm_the_try_and_the_send() {
            // (name, reaped, exit_pending, the state once the job's thread has tried it)
            use KillState::{Sent, Withheld};
            let cases = [
                ("sent", false, false, Sent),
                ("withheld after the reap", true, false, Withheld),
                ("withheld for a pending exit", false, true, Withheld),
            ];
            for (name, reaped, exit_pending, tried) in cases {
                let control = armed(reaped, exit_pending);
                assert_eq!(control.kill_state(), KillState::Armed, "{name}");
                assert!(control.kill_if_due(Instant::now()).is_some(), "{name}");
                assert_eq!(control.kill_state(), tried, "{name}");
            }
            let control = armed(false, false);
            control.lock().kill_at = None;
            assert_eq!(control.kill_state(), KillState::Unarmed, "never armed");
        }

        #[test]
        fn an_operators_sigkill_due_after_the_reap_is_refused_and_nothing_is_sent() {
            // The table still proves the program, as it would for a pid reused at once: only the
            // reap guard refuses.
            let control = armed(true, false);
            match control.kill_if_due(Instant::now()) {
                Some(KillTry::Tried(Kill { sent: Err(why), .. })) => {
                    assert!(why.contains("was reaped"), "{why}");
                }
                Some(KillTry::Tried(Kill {
                    sent: Ok(proof), ..
                })) => panic!("sent: {proof:?}"),
                Some(KillTry::Exited) => panic!("the stand-in had no exit pending"),
                None => panic!("the SIGKILL was not due at its time"),
            }
            assert!(
                command_runner::counted_kills::sent().is_empty(),
                "nothing was sent"
            );
            assert!(!control.killed() && !control.kill_armed());
            assert!(
                control.kill_if_due(Instant::now()).is_none(),
                "one try at most"
            );
            assert!(command_runner::counted_kills::sent().is_empty());
        }

        #[test]
        fn an_operators_sigkill_with_the_exit_pending_at_the_graces_end_sends_nothing() {
            let control = armed(false, true);
            assert!(
                matches!(control.kill_if_due(Instant::now()), Some(KillTry::Exited)),
                "the pending exit withholds the SIGKILL, and the thread reaps"
            );
            assert!(
                command_runner::counted_kills::sent().is_empty(),
                "nothing was sent"
            );
            assert!(!control.killed() && !control.kill_armed());
        }

        #[test]
        fn an_operators_sigkill_to_an_unreaped_program_is_sent_once_to_its_group() {
            let control = armed(false, false);
            match control.kill_if_due(Instant::now()) {
                Some(KillTry::Tried(Kill {
                    sent: Ok(proof),
                    asker: by,
                })) => {
                    assert_eq!((proof.pid, proof.pgid, proof.ppid), (NO_PID, NO_PID, 100));
                    assert_eq!(by, asker());
                }
                Some(KillTry::Tried(Kill { sent: Err(why), .. })) => panic!("refused: {why}"),
                Some(KillTry::Exited) => panic!("the stand-in had no exit pending"),
                None => panic!("the SIGKILL was not due at its time"),
            }
            assert_eq!(
                command_runner::counted_kills::sent(),
                [NO_PID],
                "one SIGKILL, to the program's group"
            );
            assert!(control.killed() && !control.kill_armed());
            // A second look, and a second operator's act, send nothing more.
            assert!(control.kill_if_due(Instant::now()).is_none());
            let late = control.terminate_for_operator(asker());
            assert!(late.sent.is_err(), "no second SIGTERM");
            assert_eq!(late.evidence["sigkill_armed"], serde_json::json!(false));
            assert!(control.kill_if_due(Instant::now()).is_none());
            assert_eq!(
                command_runner::counted_kills::sent(),
                [NO_PID],
                "still one SIGKILL"
            );
        }

        /// A send the kernel refuses: `killpg` fails, and nothing is sent.
        fn refused_send(_pgid: i32) -> Result<(), i32> {
            Err(libc::EPERM)
        }

        #[test]
        fn an_operators_sigkill_the_send_refuses_leaves_the_end_not_killed() {
            let mut control = armed(false, false);
            control.send_kill = refused_send;
            match control.kill_if_due(Instant::now()) {
                Some(KillTry::Tried(Kill { sent: Err(why), .. })) => {
                    assert!(why.contains("killpg failed"), "{why}");
                }
                Some(KillTry::Tried(Kill {
                    sent: Ok(proof), ..
                })) => panic!("sent: {proof:?}"),
                Some(KillTry::Exited) => panic!("the stand-in had no exit pending"),
                None => panic!("the SIGKILL was not due at its time"),
            }
            assert!(
                !control.killed(),
                "the end says killed only for a SIGKILL sent"
            );
            assert!(!control.kill_armed());
        }

        #[test]
        fn the_max_secs_stop_of_a_job_that_ignores_its_sigterm_arms_no_sigkill() {
            let dir = tempfile::tempdir().unwrap();
            let job = prepared(dir.path(), IGNORES_TERM, Some(1));
            let running = Running::start(job, dir.path().join("out"));
            let control = running
                .spawned()
                .control
                .expect("the job's identity is proven");
            let (by, stop) = running.stops.recv_timeout(PATIENCE).unwrap();
            assert_eq!(by, StopBy::MaxSecs);
            assert_eq!(stop.sent, Ok(()), "{:?}", stop.evidence);
            // Only an operator's stop arms the SIGKILL, so none can come.
            assert!(!control.kill_armed());
            assert!(!control.reaped(), "the job outlived its SIGTERM");
            fs::write(dir.path().join("go"), "").unwrap();
            let end = running.ended.recv_timeout(PATIENCE).unwrap();
            running.thread.join().unwrap();
            match end {
                JobEnd::Exited { code, stopped, .. } => {
                    assert_eq!(code, 0, "it ended by itself");
                    assert_eq!(stopped, Some(StopBy::MaxSecs));
                }
                other => panic!("the job's end: {other:?}"),
            }
            assert!(running.kills.try_recv().is_err(), "no SIGKILL was tried");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_beside_job_is_live_from_its_start_until_its_end_is_reaped() {
        let marker = PathBuf::from("/Volumes/FixtureDisk/gate-e2e-running");
        let held_open = |group: Group, expired: bool, output_open: bool| {
            Phase::Held(Held {
                marker: Some(marker.clone()),
                marker_unknown: false,
                group,
                output_open,
                since: 0,
                limit_secs: DEFAULT_HELD_LIMIT_SECS,
                expired,
            })
        };
        let held = |group: Group, expired: bool| held_open(group, expired, false);
        let live = |expired: bool| Phase::Live {
            since: Some(0),
            limit_secs: DEFAULT_HELD_LIMIT_SECS,
            expired,
        };
        let now = std::time::Instant::now();
        let pending = Phase::Pending {
            waits: None,
            accepted: now,
            drains: Vec::new(),
            looked: now,
            paused: std::time::Duration::ZERO,
        };
        let active = |form: Form, phase: Phase| Active {
            id: RunId(7),
            job: "gate".into(),
            phase,
            form,
        };
        let beside = Form::Beside(marker.clone());
        for (phase, want, what) in [
            (pending, false, "waiting to start"),
            (live(false), true, "live"),
            (live(true), false, "live past its limit"),
            (held(Group::Reaped, false), false, "ended and reaped"),
            (
                held_open(Group::Reaped, false, true),
                true,
                "reaped while a process still holds its output open",
            ),
            (
                held(Group::Empty(42), false),
                true,
                "its group not yet read empty",
            ),
            (held(Group::Unknown, false), true, "no group recorded"),
            (
                held(Group::Empty(42), true),
                false,
                "a kept hold past its limit",
            ),
        ] {
            assert_eq!(
                active(beside.clone(), phase.clone()).beside_live(),
                want,
                "beside, {what}"
            );
            assert!(
                !active(Form::Strict, phase).beside_live(),
                "a strict job is never beside, {what}"
            );
        }
    }

    #[test]
    fn the_beside_hold_names_no_job_and_counts_its_runs() {
        assert_eq!(
            beside_job_hold(2),
            "an operator job runs: at most 2 ordinary runs go on beside it"
        );
        assert_eq!(
            beside_job_hold(1),
            "an operator job runs: at most 1 ordinary run goes on beside it"
        );
        assert!(beside_job_hold(3).starts_with(BESIDE_JOB_RUNS));
        assert_eq!(
            beside_job_uncounted(2),
            "an operator job runs: at most 2 ordinary runs go on beside it; the runs beside it \
             cannot be counted"
        );
    }
}
