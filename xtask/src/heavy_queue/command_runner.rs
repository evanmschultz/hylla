//! The production [`Runner`]: it starts each admitted run's own command, exactly as the submit
//! check admitted it, and frees the run's slot only on evidence that the run's work ended.
//!
//! # The start
//!
//! [`Admitted::command`](super::request::Admitted::command) carries the program, its
//! arguments, its working directory and its whole cleared environment. The runner adds stdin
//! null, gives the child the run's output file itself as its stdout and stderr, and spawns the
//! child as the leader of a new session, and so of a new process group, with no controlling
//! terminal. No sandbox profile applies: the job runs as the service's user. A
//! [`Boundary::Run`] run's environment gets one more entry, last, beside what the check admitted:
//! [`RUN_TOKEN_ENV`], a random value of that run alone, which no request may name.
//!
//! The service opens the output file before the spawn, to append, and creates it new with mode
//! 0600 (other users are kept out; every session is this same user, so any session can read it).
//! A file or a symlink that already stands at that path is refused, never used: each run's folder
//! is new, so anything found there is not this run's. The service never reads the child's output,
//! so a stopped or dead service cannot break a write of the child.
//!
//! # The output bound
//!
//! A run's file may hold at most [`OUTPUT_MAX`] bytes. The run's owner thread reads the file's
//! size every [`OUTPUT_POLL`] while it waits for the exit, through a read-only descriptor of the
//! file it opened, so a moved or replaced path cannot hide the size. The file is the child's own
//! stdout, so the service cannot stop only the writing:
//! once the size passes the bound, the owner stops the run. It sends the run's group its one
//! SIGTERM under the checks a cancel uses (below), and once that is sent it appends one last line,
//! `[heavy queue: output passed <N> bytes; the run was stopped]`. The run ends cancelled, with
//! [`OUTPUT_STOPPED`] as its reason, or [`OUTPUT_STOPPED_KILLED`] once it also got its SIGKILL
//! (below), and its slot is freed only on the evidence any cancelled run needs. A run whose
//! identity those checks do not prove gets no signal and runs on; the audit says so once, and
//! names the errno of a `killpg` that failed. A cancel accepted before the bound acts keeps its
//! own end. The bound acts once per run. A try whose checks could not read the process table or
//! the `SIGCHLD` setting sends nothing and is tried again every [`GROUP_POLL`], until one is
//! sent, a check refuses for a cause a later try cannot change, or the run ends; the run limit
//! does the same. A bound or a limit gets [`UNREAD_TRIES`] such tries at that pace, about 30 s: at
//! the cap the run's output gets one line that says it could not be enforced because the process
//! table could not be read, the console's `held` and the requester's `list` say so while the run
//! lives, and the bound or the limit is tried again every [`UNENFORCED_RETRY`] for as long as the
//! run lives, so a table read that clears later still sends the SIGTERM. The audit hears the first
//! try, and a later one only when it has news: it sends, a check refuses, `killpg` fails, it finds
//! the run's SIGTERM sent by another cause, or it reaches the cap, which the audit hears once with
//! its count of tries as the `stop-unenforced` note.
//!
//! The file can still pass the bound by what the child writes between two reads and after the
//! signal, and the child may write after the last line.
//!
//! A run with no owner, one a restart found live or one whose end kept its slot, is never stopped:
//! the service is not its child's parent, so no signal can rest on proof, and its file can still
//! grow. The scheduler's tick reads that file's size instead ([`output_size_at`]). Once it passes
//! the bound, the audit says so once, and the run's holder is refused: a new submit at once, and a
//! run of that holder already queued when it reaches the head. Nothing in the service ends what
//! writes the file; the operator ends it, by hand, and then frees the run with `reconcile` or
//! `reconcile attest`, or the tick frees it on its own proof. The refusal lasts until that free.
//!
//! The store's sweep removes finished outputs past its total once their slot is free; the output of
//! a live run, or of a run whose slot is still held, is never removed. The admission's free-disk
//! floor still guards the disk.
//!
//! # Who still holds the output
//!
//! Two pieces of evidence say that no process still holds what the run's child inherited. The
//! slot is freed only when both do.
//!
//! The held pipe: beside its output, the child holds the write end of a spare pipe, on a
//! descriptor at or above [`HELD_FD_FLOOR`], and what it starts inherits it unless it closes it.
//! Nothing ever writes to that pipe. A watch thread of the service reads its other end until end
//! of file. A pipe nobody writes to cannot fail a write, so the service's stop never reaches the
//! child through it. The pipe is made close-on-exec; the child clears that flag on its own copy
//! between the fork and the exec, and the service closes its copy of the write end right after
//! the spawn, so only the child's side holds it. The floor lies above the single-digit numbers a
//! shell step redirects (`5>/dev/null`, `exec 4>file`), so such a step does not drop it.
//!
//! The output's lock: before the spawn the service takes a shared `flock` on the output file's
//! open description, which the child gets as its stdout and stderr, and then closes its own
//! copies. A BSD lock lasts while any descriptor of that description is open, in any process.
//! Once the held pipe reaches end of file, the service opens the file again and asks for an
//! exclusive lock without waiting ([`HeldOutput::is_free`]). It is granted only when no
//! descriptor of the child's description is left. So a process that closes every descriptor
//! above 2 but keeps its stdout or stderr, as a child of Python's `subprocess` does by default,
//! still keeps the slot held. A path that is gone, or that names another file, counts as held.
//! The output file's device and inode are written beside it before the spawn
//! ([`store::output_id_path`]), so a service that did not start the run can tell the child's
//! file from one put at the path later ([`output_free_at`]). That probe compares the inode alone:
//! the device number may change when the volume is mounted again.
//!
//! The hold file: the pipe has no name, so only the process that keeps its read end can see its
//! end of file. The hold file gives a new process, such as a service started again, a reading of
//! what the pipe sees. Before the spawn the service makes an empty file, [`store::HOLD_FILE`],
//! beside the output, and writes its device and inode after the output's in the same identity
//! file. The child inherits a read-only open of it on a descriptor at or above [`HELD_FD_FLOOR`],
//! under a shared `flock`, as it inherits the held pipe ([`hold_for_child`]); the service closes
//! both of its own descriptors of it after the spawn. A `flock` belongs to the open file, and
//! every copy a dup, a fork or an exec makes shares it. So [`hold_free_at`] is granted an
//! exclusive lock at once only when no open copy of the hold file holds a lock. Its limit: a
//! holder can drop the lock and run on, by `LOCK_UN` or by a failed upgrade to exclusive, which
//! gives up the shared lock first; a pipe's write end cannot be dropped that way. As with the
//! pipe, a process that closes every descriptor it inherited, and an app started through launchd,
//! are unseen. An identity file with two numbers records no hold file, so its run has none.
//! The scheduler's tick and the console's reconcile read the hold file, beside the output's lock
//! and the held pipe (`service::console`). The fixture runner passes its children no hold file: it
//! spawns with `POSIX_SPAWN_CLOEXEC_DEFAULT`, so a fixture job that ever gets one needs
//! `posix_spawn_file_actions_addinherit_np` for it (see `fixture_runner/spawn.rs`).
//!
//! The checks that make nothing outside the runner's own memory run first: the program is an
//! absolute path to an executable regular file, the working directory is a folder, the kqueue can
//! be made, `SIGCHLD` leaves our children to us, and the held pipe can be made. A failure of any
//! of them is a start whose spawn was not attempted ([`StartError::SpawnNotAttempted`]); the
//! run's completion is let go before `start` returns. From the output file on, a failure is
//! uncertain ([`StartError::Uncertain`]), and so is a spawn error from the OS: a file or a
//! thread may exist. Before `start` returns, the child's pid, process group and start time, as
//! the process table gives them, are recorded through [`Completion::spawned`]. The run is live
//! for a cancel before that record, so a cancel never misses a run the store already holds.
//!
//! The spawn goes through [`Admitted::command`](super::request::Admitted::command), which is std's
//! spawn. std leaves a child every descriptor that lacks close-on-exec, and on macOS a new pipe
//! gets close-on-exec only in a second step. So this runner makes each held pipe and spawns each
//! child under one lock for the whole process, and no run of it inherits another run's held pipe.
//! A spawn elsewhere in the process that falls between those two steps can still inherit one.
//! Such a leak can only keep a slot held (`no-eof`); it never frees one early.
//!
//! # The end
//!
//! One owner thread per run waits on the run's kqueue for the child's exit and reaps it with its
//! own `waitpid`. Then, for a [`Boundary::Group`] run, for at most the group bound
//! ([`GROUP_BOUND`] unless [`CommandRunner::with_group_bound`] sets another), it reads the run's
//! process group through `proc_listpgrppids` every [`GROUP_POLL`] and waits for end of file on
//! the held pipe. The slot
//! is freed only when the child was reaped, a listing of its group read empty, and the held pipe
//! reached end of file. A group with a member left at the bound ends the run with its own exit
//! code, but the slot stays held (`group-live`); a held pipe still open at the bound does the
//! same (`no-eof`). A death by signal reports 128 plus the signal, as a shell does. A
//! [`Boundary::Run`] run waits for its whole run instead, with no bound (below).
//!
//! A run that ends `no-eof` while its watch read no error hands a read end of its held pipe to
//! the service ([`KeptPipe`], through [`RunReport::keep_held_pipe`]) before it reports its end. So
//! the scheduler's tick and a reconcile can read that pipe's end of file later, which a process
//! that left the group and closed its stdout and stderr still keeps from them. That read end is a
//! copy the runner made close-on-exec before the spawn, so no child inherits it; each live run
//! holds one, and the service keeps at most one per claim kept for `no-eof`.
//!
//! A run that ends `no-eof` also gets one reading of which processes hold its output file, taken
//! by its owner before it reports the end, with no lock of the service held, through the fixed
//! program `/usr/sbin/lsof` ([`lsof_holders`]) within [`HOLDERS_BOUND`], in a process group of
//! its own, and only while the output path still names the run's own file. The service writes it
//! into the run's `ended` audit line and shows it in the console's `held` list: each holder's pid
//! and its short program name, at most [`HOLDERS_SHOWN`] of them, never its arguments or its
//! environment, which can carry secrets. This process is left out. It reads none only when `lsof`
//! exits 0, or exits 1 with nothing on stdout or stderr; any other end says it was not read, with
//! the first line of `lsof`'s stderr. A process that keeps only the held pipe is not named:
//! the pipe has no path to look up, so the reading says that the held pipe's holders are not read.
//! It is diagnostic only: no decision reads it.
//!
//! # Cancel
//!
//! [`Runner::cancel`] only posts to the run's owner, through the run's decision, as the fixture
//! runner does: a cancel and the run's own completion race on one lock, and the first wins. A
//! cancel of a run its owner already decided cancelled, at the output bound or the run limit, is
//! posted too, so the owner still hears it, and it sets a flag on the run, so an owner that polls
//! for the exit tells it from its own decision. A cancel the decision accepted whose post then
//! failed is still accepted ([`CANCEL_UNWOKEN`]): after the run's one SIGTERM, an owner whose
//! SIGKILL is not armed looks at that flag every [`OUTPUT_POLL`], so it arms the cancel's SIGKILL
//! at its next look. Only the owner signals. It sends one SIGTERM to the
//! run's own process group, and only while every check holds: the leader is not yet reaped and no
//! exit is pending, its pid is above 1 and not ours, its group is its own pid and not ours, and the
//! process table still names us its parent, with the recorded start time and group. Once the
//! leader is reaped, its group is never signalled, so a cancel that comes after the leader's exit
//! still ends the run cancelled and sends the group nothing. A cancel (an operator's `stop-run`, a
//! lane's own `heavy stop`, or the service at `leftover_stop_secs`), the output bound and the run
//! limit are the only causes of a SIGTERM to a run, and a run's group gets one SIGTERM at most. A
//! [`Boundary::Run`] run's stragglers get their own, as "What this proves" says, and one process
//! of such a run that the token alone found gets one on an operator's attested act. A run whose spawn
//! could not be recorded is not signalled, by a cancel or anything else: it runs to its own end and
//! ends held (`spawn-unrecorded`).
//!
//! # The run limit and the one SIGKILL
//!
//! [`CommandRunner::with_run_limit`] sets how long a run may run; `heavy serve` sets it from the
//! config's `max_run_secs`. It is off unless the config sets it: then no run has a time limit, and
//! nothing sends a SIGKILL on its own. At the limit the owner sends the run its one SIGTERM under
//! the checks above, as the output bound does, and the run ends cancelled with [`RUN_LIMITED`] as
//! its reason. A run that already had its SIGTERM, from the bound or a cancel, gets no second one.
//!
//! These are the only places the service sends SIGKILL, one per run or operator job at most:
//! - an accepted cancel, which an operator's `stop-run` or a lane's own `heavy stop` asks for,
//!   whatever the limit says;
//! - the run limit, and only when the config sets one;
//! - an operator job's thread, after an operator's `stop-job`, through [`kill_proven_child`],
//!   audited in one `job-kill` line; a job it kills ends with
//!   [`super::operator_job::KILLED_BY_OPERATOR`] (see the operator job module's "A stop");
//! - a reading of who holds a run's output, to its own `lsof` child's process group and that
//!   child alone, while the child is unreaped, once it outlives [`HOLDERS_BOUND`];
//! - a [`Boundary::Run`] run's straggler, one each, after its own SIGTERM and the grace, for the
//!   first two causes, and for the output bound once the output still grows after the bound
//!   passed after the leader's reap, as "What this proves" says. It goes through
//!   [`Sys::signal_straggler`], not the [`SendKill`] below.
//!
//! The first two each wait [`RUN_KILL_GRACE`] after the run's one SIGTERM, or, for the limit,
//! after it found that SIGTERM already sent. Then the owner thread, which holds the child and alone
//! reaps it, sends one SIGKILL to the run's own group, and only while every check of the SIGTERM
//! holds again at that moment: the leader is not yet reaped and no exit is pending, its pid is
//! above 1 and not ours, its group is its own pid and not ours, and the process table still names
//! us its parent, with the recorded start time and group. So the pid, which is the group's id,
//! cannot have been reused. A run reaped before the grace's end, or whose exit is pending, gets
//! nothing. A run with no owner, one a restart found or one whose end kept its slot, is never
//! killed: the service is not its parent, and a record proves nothing about a pid now. Each SIGKILL
//! the runner sends, or its checks refuse, writes one `run-kill` audit line: the proof it stood on
//! and who asked, the limit or the operator's act. A run killed at its limit ends with
//! [`RUN_LIMIT_KILLED`]. Its slot is freed only on the evidence any cancelled run needs.
//!
//! Every one of these SIGKILLs goes through one call, a [`SendKill`], and only after its checks
//! passed. The service uses [`REAL_KILL`], the real `killpg`; a test puts a stand-in in its
//! place that sends nothing and counts each send.
//!
//! # What this proves, and what it does not
//!
//! Each run is started with one of two boundaries ([`Boundary`]), set at its admission from the
//! request's first word ([`Boundary::of_argv`]).
//!
//! [`Boundary::Group`], a cargo run's: the evidence covers only processes that stay in the run's
//! process group or keep a descriptor of the held pipe or of the run's output open. A background
//! process a script forgot, or a process that left the group but still holds either of them,
//! keeps the slot held. That fits a cargo build, whose processes stay in the group. A cargo run's
//! owner reads nothing more than that; a `cargo xtask ci-job` that starts Node programs keeps
//! this boundary too.
//!
//! [`Boundary::Run`], a `playwright`, `knip` or `vitest` run's: Node programs start children
//! with `detached: true` and stdio not inherited, which leave the group and close all they
//! inherited. The owner also keeps the run's whole set of processes (`run_wide`): while the run
//! lives it reads the tracked set every [`GROUP_POLL`] and adds each child of a member, and once
//! the group and that set read empty it sweeps this user's processes for the run's token
//! ([`RUN_TOKEN_ENV`]), listing them again until a listing shows no change it cannot explain,
//! so a process that forks and exits while it reads leaves its child found. After the reap the
//! sweep for the release waits too until no process holds the output, so the last sweep comes
//! right before the release; meanwhile a sweep for the view alone comes once every
//! `VIEW_SWEEP_EVERY`, so a process with the token that holds the output is named. After the reap the owner waits with no bound: the slot is freed only once the held
//! pipe reached end of file, the output's lock is free, the group lists empty and the whole run
//! reads empty. A reading that fails keeps it waiting. Past [`GROUP_BOUND`] the run's output
//! gets one line that names what still keeps it, and the run goes on counting as running until
//! that ends. Each time what keeps it changes, the owner reports each process with its pid,
//! program, start and how it was found ([`Settling`]), which the lane's `list` and `wait` and the
//! console's `held` show. The owner still reads the output's size every `OUTPUT_POLL` after the
//! reap, and still keeps the run limit: past either, the run ends as the bound or the limit stops
//! it. Past the bound it reads the size on: when the output still grows after that, the
//! stragglers' stop asks for a SIGKILL too, so a writer that ignores its SIGTERM cannot fill the
//! disk. A stop (an accepted cancel, the output bound, the run limit) sends each straggler that a
//! proven parent link ties to the leader its own one SIGTERM, to its pid alone and never its group,
//! and its one SIGKILL after the grace when the stop asks for one, each checked right before the
//! send, a shared daemon's name among the checks; the stragglers are stopped even when the
//! group's own SIGTERM could not be sent, the stop of a straggler goes on after the leader's reap,
//! and a cancel accepted after the reap stops the stragglers too. A process the token alone found
//! holds the slot and no stop signals it: only an operator's attested `stop-pid-attest` sends it
//! one SIGTERM, never a SIGKILL, once the owner read it again ([`RunWide::stop_asked`]). A known
//! shared daemon ([`SHARED_DAEMONS`]) neither holds the slot nor is signalled. A claim of such a
//! run kept past its owner, by a held end or a restart, is freed only by the operator's attested
//! reconcile, since no plain proof the service reads covers the whole run, with one exception: a
//! run that ended cancelled with nothing else keeping its slot (`cancelled` alone) was proven
//! empty by its owner first, so the group's proof frees it.
//!
//! What the whole run still misses: a grandchild orphaned between two reads of the tracked set
//! whose environment was rebuilt without the token, or that runs one of Apple's platform
//! binaries, whose environment the kernel does not show; and an app or a service that launchd
//! starts for the run (`open`, an XPC service), which has launchd for its parent and launchd's
//! environment, so neither the links nor the token reach it. Between the check of a straggler and
//! its signal the straggler can end and its pid be reused: macOS has no descriptor for a process
//! that would close that window. A stop sends nothing to a process the token found, so a cancel
//! cannot end one: its slot is held until it ends or an operator's attested act stops it.
//!
//! It is no defence against a hostile process of the same user either: such a process can leave
//! the group, close the held pipe, drop the output's lock with `flock` on its own stdout, signal
//! the job or trace it. A run whose exit watch or kqueue fails (other than ESRCH) is polled for its
//! exit instead, with a reap that does not wait, every [`GROUP_POLL`]; only that poll reaps, so an
//! accepted cancel, the output bound, the run limit and the SIGKILL still act under the same
//! checks. Its slot stays held.
//!
//! A watch whose held pipe never closes runs on after its run has ended, and is counted
//! ([`CommandRunner::detached_readers`]). It copies no output: the processes that still hold the
//! pipe write straight to the run's output file. If the store has swept that file, the disk it
//! uses comes back only when they close it.

use std::cell::Cell;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::durable;
use super::fixture_runner::{
    Decision, Event, Final, HeldReason, Identity, Kqueue, ProcInfo, RealSys, Report, Sys, Wait,
    Watch, cancelled_reason, check_children_kept,
};
use super::service::{Completion, Runner, StartError, StartRun};
use super::store::{self, RunId};

pub(crate) mod run_wide;

pub(crate) use run_wide::RunProc;
pub use run_wide::{
    Boundary, RUN_TOKEN_ENV, SHARED_DAEMONS, Settling, Straggler, StragglerKind, age_text,
};
use run_wide::{Look, PidAsks, RunWide, Stop};

/// How long an owner waits, after the reap, for the run's process group to empty and its output
/// to close. A cargo build leaves nothing behind, so a group still live this long after its
/// leader is a leftover the slot must not forget. A [`Boundary::Run`] run's owner waits past it
/// and only writes one line into the run's output there.
pub const GROUP_BOUND: Duration = Duration::from_secs(10);
/// How often an owner reads the group while it waits, and how often a [`Boundary::Run`] run's
/// owner reads its tracked set.
pub const GROUP_POLL: Duration = Duration::from_millis(20);
/// The most bytes a run's output file may hold before its owner stops the run.
pub const OUTPUT_MAX: u64 = 256 << 20;
/// How often an owner reads its run's output size while the run lives.
pub const OUTPUT_POLL: Duration = Duration::from_secs(2);
/// The end reason of a run its owner stopped because its output passed [`OUTPUT_MAX`].
pub const OUTPUT_STOPPED: &str =
    "stopped by one SIGTERM because its output passed the bound; it ended cancelled";
/// The end reason of a run its owner stopped at the output bound that outlived that SIGTERM, so
/// its group got one SIGKILL, at the run limit or for an accepted cancel.
pub const OUTPUT_STOPPED_KILLED: &str = "stopped by one SIGTERM because its output passed the \
                                        bound; it outlived it, so its group got one SIGKILL; it \
                                        ended cancelled";
/// How long an owner waits after a run's one SIGTERM before it sends the run's group one SIGKILL,
/// for an accepted cancel or the run limit.
pub const RUN_KILL_GRACE: Duration = Duration::from_secs(30);
/// The end reason of a run its owner stopped at its run limit with its one SIGTERM.
pub const RUN_LIMITED: &str = "stopped by one SIGTERM at its max_run_secs; it ended cancelled";
/// The end reason of a run stopped at its run limit that outlived its SIGTERM by the grace.
pub const RUN_LIMIT_KILLED: &str = "stopped at its max_run_secs; it outlived its SIGTERM, so its \
                                    group got one SIGKILL; it ended cancelled";
/// How many tries of the output bound or the run limit that could not read the process table a
/// run gets, [`GROUP_POLL`] apart: about 30 s. Past them the bound or the limit is tried only
/// every [`UNENFORCED_RETRY`].
const UNREAD_TRIES: u32 = 1500;
/// How often the output bound or the run limit is tried again past [`UNREAD_TRIES`], for as long
/// as the run lives, so a table read that clears later still stops the run.
pub const UNENFORCED_RETRY: Duration = Duration::from_secs(60);
/// How many pids the first group listing holds; a full buffer is read again four times larger.
const SCAN_START: usize = 64;
const SCAN_RETRIES: usize = 3;
/// The start of every reason a start refuses before anything is made.
const NOT_STARTED: &str = "spawn not attempted";
/// The lowest descriptor the held pipe's write end may take: above the single-digit numbers a
/// shell step redirects.
const HELD_FD_FLOOR: i32 = 64;
/// How long a start whose spawn failed waits for its held-pipe watch to see end of file before it
/// counts the watch as detached and returns.
const WATCH_BOUND: Duration = Duration::from_secs(1);

/// Held from a run's held pipe to its spawn, across every runner in the process, so no child of
/// this runner inherits another run's held pipe before close-on-exec is set on it.
pub(super) static SPAWNING: Mutex<()> = Mutex::new(());

/// The most bytes one reading of a [`KeptPipe`] drains before it answers kept, so a writer that
/// never stops cannot hold the caller. A pipe whose writers are gone shows its end of file at a
/// reading that finds at most this many bytes left in it; with more left, each reading drains a
/// little more than this, so a later one shows it.
const KEPT_PIPE_DRAIN: usize = 128 * 1024;

/// How long one reading of who holds a run's output may take; past it the reading stops its
/// `lsof` and says it was not read.
pub const HOLDERS_BOUND: Duration = Duration::from_secs(2);
/// The most holders one reading names; it counts the rest.
pub const HOLDERS_SHOWN: usize = 8;
/// The fixed program a reading of who holds a run's output runs.
const LSOF: &str = "/usr/sbin/lsof";
/// The most bytes a reading takes of `lsof`'s output.
const HOLDERS_OUTPUT_MAX: u64 = 64 * 1024;
/// The most bytes a reading takes of `lsof`'s stderr, for the reason it was not read.
const HOLDERS_ERROR_MAX: u64 = 4 * 1024;
/// The most characters of `lsof`'s first stderr line a reason keeps.
const ERROR_LINE_MAX: usize = 200;
/// The most characters of a holder's program name a reading keeps.
const PROGRAM_MAX: usize = 32;

/// The start of the error [`Runner::cancel`] gives for a cancel the run's decision accepted whose
/// post to the run's owner then failed: the cancel stands, and the owner takes it at its next look.
pub(super) const CANCEL_UNWOKEN: &str =
    "the cancel is accepted, but its wake of the run's owner failed";

/// A run's output bound: the most bytes its file may hold, and how often its owner reads the
/// file's size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputBound {
    pub max: u64,
    pub poll: Duration,
}

impl OutputBound {
    /// [`OUTPUT_MAX`], read every [`OUTPUT_POLL`].
    pub const RUN: Self = Self {
        max: OUTPUT_MAX,
        poll: OUTPUT_POLL,
    };
}

/// The last line the service appends to a run's output once the bound stopped the run.
pub fn bound_line(max: u64) -> String {
    format!("[heavy queue: output passed {max} bytes; the run was stopped]\n")
}

/// The line the service appends to a run's output once `stop` read nothing of the process table
/// for [`UNREAD_TRIES`] tries, naming `pace`, the wait before each later try.
fn unenforced_line(stop: Unenforced, pace: Duration) -> String {
    let what = stop.named();
    let every = pace.as_secs();
    format!(
        "[heavy queue: the {what} could not be enforced because the process table could not be \
         read; the run goes on, and it is tried again every {every}s]\n"
    )
}

/// How the operator's views name `stop` once `tries` tries of it read nothing of the process
/// table: it is not enforced now, and is still tried every [`UNENFORCED_RETRY`]. The service holds
/// no [`Limits`], so the text names the production pace.
pub fn unenforced_text(stop: Unenforced, tries: u32) -> String {
    let (word, every) = (stop.word(), UNENFORCED_RETRY.as_secs());
    format!("{word} not enforced after {tries} unread tries; still tried every {every}s")
}

/// The end reason of a run the output bound stopped: [`OUTPUT_STOPPED_KILLED`] when it got its
/// SIGKILL, [`OUTPUT_STOPPED`] otherwise.
pub fn output_stopped_reason(killed: bool) -> &'static str {
    if killed {
        OUTPUT_STOPPED_KILLED
    } else {
        OUTPUT_STOPPED
    }
}

/// The end reason of a run stopped at its run limit: [`RUN_LIMIT_KILLED`] when it got its
/// SIGKILL, [`RUN_LIMITED`] otherwise.
pub fn run_limited_reason(killed: bool) -> &'static str {
    if killed {
        RUN_LIMIT_KILLED
    } else {
        RUN_LIMITED
    }
}

/// The start of the end reason of a run whose leftovers the service stopped at
/// `leftover_stop_secs` ([`Runner::stop_leftovers`]): the program's own exit stands.
pub const LEFTOVERS_STOPPED: &str = "its program ended by itself with the exit shown; the \
                                     service's leftover_stop_secs stop sent what it left running \
                                     one SIGTERM, and one SIGKILL after the grace";

/// The end reason of a run whose leftovers the service stopped: [`LEFTOVERS_STOPPED`], then the
/// tracked processes that stop reached, at most [`HOLDERS_SHOWN`] of them.
pub fn leftovers_stopped_reason(pids: &[i32]) -> String {
    if pids.is_empty() {
        return format!("{LEFTOVERS_STOPPED}; no tracked process was left by then");
    }
    let shown: Vec<String> = pids
        .iter()
        .take(HOLDERS_SHOWN)
        .map(i32::to_string)
        .collect();
    let more = pids.len().saturating_sub(HOLDERS_SHOWN);
    let more = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    format!("{LEFTOVERS_STOPPED}: pids {}{more}", shown.join(", "))
}

/// Who asked for a run's one SIGKILL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KillCause {
    /// The run limit, which the config's `max_run_secs` sets.
    RunLimit,
    /// An accepted cancel, which only an operator's `stop-run` asks for.
    StopRun,
}

impl KillCause {
    /// The word the `run-kill` audit line names it by.
    pub fn word(self) -> &'static str {
        match self {
            KillCause::RunLimit => "max_run_secs",
            KillCause::StopRun => "stop-run",
        }
    }
}

/// Which of a run's two stops reached its cap of tries because the process table could not be
/// read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unenforced {
    /// The output bound, which the config's output limit sets.
    OutputBound,
    /// The run limit, which the config's `max_run_secs` sets.
    RunLimit,
}

impl Unenforced {
    /// The word the `stop-unenforced` audit line names it by.
    pub fn word(self) -> &'static str {
        match self {
            Unenforced::OutputBound => "output-bound",
            Unenforced::RunLimit => "max_run_secs",
        }
    }

    /// How the line in the run's output names it.
    fn named(self) -> &'static str {
        match self {
            Unenforced::OutputBound => "output bound",
            Unenforced::RunLimit => "run limit (max_run_secs)",
        }
    }
}

/// What a SIGKILL stood on: the run's leader, still unreaped, as the process table showed it just
/// before the signal, beside what the start recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KillProof {
    pub pid: i32,
    /// The group signalled: the leader's own pid, as the start recorded it.
    pub pgid: i32,
    /// The leader's start time as the start recorded it, in microseconds since the epoch.
    pub recorded_start: u64,
    /// The leader's start time as the process table gave it just before the signal.
    pub start_now: u64,
    /// The leader's parent as the process table gave it just before the signal: this process.
    pub ppid: i32,
}

/// What a run's owner reports beyond [`Report`]: what its output bound, its run limit and its
/// SIGKILL did.
pub(crate) trait RunReport: Report {
    /// The run's output passed `bound` at `size` bytes; `signalled` says whether the run's one
    /// SIGTERM was sent for it, and `errno` names a `killpg` that failed. Heard once at the
    /// bound's first try, and once more when a later try sends the SIGTERM.
    fn output_passed(&self, size: u64, bound: u64, signalled: bool, errno: Option<i32>);
    /// Reports the end of a run the output bound stopped: cancelled with `code`, `killed` when it
    /// got its SIGKILL; `held` as [`Report::finish`] has it.
    fn finish_output_stopped(
        self: Box<Self>,
        code: Option<i32>,
        held: Option<HeldReason>,
        killed: bool,
    );
    /// The run reached its `limit`; `signalled` says whether the run's one SIGTERM was sent for
    /// it, `earlier` that another cause had sent it already, and `errno` names a `killpg` that
    /// failed. Heard once at the limit's first try, and once more when a later try sends the
    /// SIGTERM.
    fn run_limit_passed(&self, limit: Duration, signalled: bool, earlier: bool, errno: Option<i32>);
    /// The owner's one try at the run's SIGKILL for `cause`: the proof it was sent on, or why its
    /// checks sent nothing. Heard at most once per run.
    fn killed(&self, cause: KillCause, tried: Result<KillProof, String>);
    /// `stop` read nothing of the process table for `tries` tries, so the run goes on, and the
    /// stop is tried only every [`UNENFORCED_RETRY`] from then on. Heard at most once per stop.
    fn unenforced(&self, stop: Unenforced, tries: u32);
    /// Reports the end of a run the run limit stopped: cancelled with `code`, `killed` when it
    /// got its SIGKILL; `held` as [`Report::finish`] has it.
    fn finish_run_limited(
        self: Box<Self>,
        code: Option<i32>,
        held: Option<HeldReason>,
        killed: bool,
    );
    /// Keeps `pipe`, the read end of the held pipe of a run that ends `no-eof`, beside the run,
    /// so a later reading can see its end of file. Heard at most once per run, before its end.
    fn keep_held_pipe(&self, pipe: KeptPipe);
    /// What still keeps a [`Boundary::Run`] run's slot after its leader's reap, each time that
    /// changes. A report that shows nothing ignores it.
    fn settling(&self, _view: Settling) {}
    /// What one reading found holding the output of a run that ends `no-eof`. Heard at most once
    /// per run, before its end.
    fn holders_read(&self, reading: HoldersRead);
    /// Reports the end of a [`Boundary::Run`] run whose leftovers the service's own stop
    /// reached after its leader's reap ([`Runner::stop_leftovers`]): `end` keeps the
    /// program's own exit, and `pids` are the tracked processes that stop was sent to, so the
    /// run's requester reads why its run took that long.
    fn finish_leftovers_stopped(
        self: Box<Self>,
        end: Final,
        held: Option<HeldReason>,
        pids: &[i32],
    ) {
        let _ = pids;
        self.finish(end, held);
    }
}

impl RunReport for Completion {
    fn output_passed(&self, size: u64, bound: u64, signalled: bool, errno: Option<i32>) {
        Completion::output_passed(self, size, bound, signalled, errno);
    }

    fn finish_output_stopped(
        self: Box<Self>,
        code: Option<i32>,
        held: Option<HeldReason>,
        killed: bool,
    ) {
        (*self).output_stopped_held(code, killed, cancelled_reason(held.map(HeldReason::text)));
    }

    fn run_limit_passed(
        &self,
        limit: Duration,
        signalled: bool,
        earlier: bool,
        errno: Option<i32>,
    ) {
        Completion::run_limit_passed(self, limit, signalled, earlier, errno);
    }

    fn killed(&self, cause: KillCause, tried: Result<KillProof, String>) {
        Completion::killed(self, cause, &tried);
    }

    fn unenforced(&self, stop: Unenforced, tries: u32) {
        Completion::unenforced(self, stop, tries);
    }

    fn keep_held_pipe(&self, pipe: KeptPipe) {
        Completion::keep_held_pipe(self, pipe);
    }

    fn holders_read(&self, reading: HoldersRead) {
        Completion::holders_read(self, reading);
    }

    fn settling(&self, view: Settling) {
        Completion::settling(self, view);
    }

    fn finish_run_limited(
        self: Box<Self>,
        code: Option<i32>,
        held: Option<HeldReason>,
        killed: bool,
    ) {
        (*self).run_limited_held(code, killed, cancelled_reason(held.map(HeldReason::text)));
    }

    fn finish_leftovers_stopped(
        self: Box<Self>,
        end: Final,
        held: Option<HeldReason>,
        pids: &[i32],
    ) {
        let why = leftovers_stopped_reason(pids);
        match end {
            Final::Released(code) => (*self).exited_noted(code, why, None),
            Final::ExitHeld(code, kept) => (*self).exited_noted(code, why, Some(kept.text())),
            end => self.finish(end, held),
        }
    }
}

/// Runs each admitted run's own command; see the module doc.
pub struct CommandRunner {
    group_bound: Duration,
    output_bound: OutputBound,
    /// How long a run may run before its owner stops it; `None` for no limit.
    run_limit: Option<Duration>,
    /// How long after a run's one SIGTERM its owner may send its SIGKILL.
    kill_grace: Duration,
    live: Arc<Mutex<HashMap<RunId, Live>>>,
    owners: Mutex<Vec<JoinHandle<()>>>,
    /// Held-pipe watches left running because their pipe never closed.
    detached: Arc<AtomicUsize>,
    /// Runs that ended without proof that nothing of theirs still runs.
    unproven: Arc<AtomicUsize>,
    signals: Arc<AtomicUsize>,
    kills: Arc<AtomicUsize>,
    /// Reads who holds the output of a run that ends `no-eof`.
    read_holders: ReadHolders,
    /// Each child starts with SIGTERM ignored, so a test's child ignores it from its first moment.
    #[cfg(test)]
    term_ignored: bool,
    /// The signal that ended each reaped run's leader, `None` for an exit, in the order the owners
    /// ended.
    #[cfg(test)]
    ended_by: Arc<Mutex<Vec<Option<i32>>>>,
}

impl Default for CommandRunner {
    fn default() -> Self {
        Self::new()
    }
}

impl CommandRunner {
    /// A runner with the [`GROUP_BOUND`], the [`OUTPUT_MAX`] bound, no run limit and the
    /// [`RUN_KILL_GRACE`].
    pub fn new() -> Self {
        Self {
            group_bound: GROUP_BOUND,
            output_bound: OutputBound::RUN,
            run_limit: None,
            kill_grace: RUN_KILL_GRACE,
            live: Arc::default(),
            owners: Mutex::default(),
            detached: Arc::default(),
            unproven: Arc::default(),
            signals: Arc::default(),
            kills: Arc::default(),
            read_holders: lsof_holders,
            #[cfg(test)]
            term_ignored: false,
            #[cfg(test)]
            ended_by: Arc::default(),
        }
    }

    /// How long each run may run before its owner stops it, as the module doc says; `None`, the
    /// default, sets no limit.
    pub fn with_run_limit(mut self, limit: Option<Duration>) -> Self {
        self.run_limit = limit;
        self
    }

    /// Another grace before a SIGKILL, so a test waits milliseconds.
    #[cfg(test)]
    pub(super) fn with_kill_grace(mut self, grace: Duration) -> Self {
        self.kill_grace = grace;
        self
    }

    /// Another reading of who holds a run's output, so a test gives a reading that fails.
    #[cfg(test)]
    pub(super) fn with_holder_reader(mut self, read: ReadHolders) -> Self {
        self.read_holders = read;
        self
    }

    /// Children that start with SIGTERM ignored, so a test's child never races its own trap.
    #[cfg(test)]
    pub(super) fn with_term_ignored(mut self) -> Self {
        self.term_ignored = true;
        self
    }

    /// The signal that ended each reaped run's leader, `None` for an exit, so a test tells a death
    /// by SIGKILL from an exit with code 137.
    #[cfg(test)]
    pub(super) fn ended_by(&self) -> Vec<Option<i32>> {
        self.ended_by
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// How long each owner waits after the reap for the group to empty and the held pipe to
    /// close.
    pub fn with_group_bound(mut self, bound: Duration) -> Self {
        self.group_bound = bound;
        self
    }

    /// Another output bound, so a test can pass it with little output.
    #[cfg(test)]
    pub(super) fn with_output_bound(mut self, bound: OutputBound) -> Self {
        self.output_bound = bound;
        self
    }

    /// The SIGTERMs the owners have sent, one at most per run, for an accepted cancel, the output
    /// bound or the run limit.
    pub fn signals_sent(&self) -> usize {
        self.signals.load(Ordering::SeqCst)
    }

    /// The SIGKILLs the owners have sent, one at most per run, for an accepted cancel or the run
    /// limit.
    pub fn kills_sent(&self) -> usize {
        self.kills.load(Ordering::SeqCst)
    }

    /// How many runs ended without proof that nothing of theirs still runs, so their slots stay
    /// held.
    pub fn unproven_ends(&self) -> usize {
        self.unproven.load(Ordering::SeqCst)
    }

    /// How many held-pipe watches still run because their pipe never closed.
    pub fn detached_readers(&self) -> usize {
        self.detached.load(Ordering::SeqCst)
    }

    /// Waits up to `limit` for every owner thread to end, then joins each. It signals nothing.
    pub fn join_owners(&self, limit: Duration) -> Result<(), String> {
        let deadline = Instant::now() + limit;
        loop {
            let done = self
                .owners
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .all(JoinHandle::is_finished);
            if done {
                break;
            }
            if Instant::now() >= deadline {
                return Err("an owner thread is still running".into());
            }
            thread::sleep(Duration::from_millis(10));
        }
        let owners: Vec<JoinHandle<()>> = self
            .owners
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
            .collect();
        for owner in owners {
            owner
                .join()
                .map_err(|_| "an owner thread panicked".to_string())?;
        }
        Ok(())
    }

    /// Every error up to the output open affirms no spawn was attempted: none of those steps starts
    /// a process or makes a file, and what they made is dropped on return, `report` with it. Every
    /// later error is uncertain.
    fn launch_as(
        &self,
        run: StartRun,
        report: Box<dyn RunReport>,
        boundary: Boundary,
    ) -> Result<(), StartError> {
        let StartRun {
            id,
            admitted,
            output,
            ..
        } = run;
        check_program(&admitted.program)?;
        check_cwd(&admitted.cwd)?;
        let kq = Arc::new(Kqueue::new().map_err(|e| {
            StartError::SpawnNotAttempted(format!("{NOT_STARTED}: cannot make a kqueue: {e}"))
        })?);
        let decision = Arc::new(Decision::default());
        let stop_run = Arc::new(AtomicBool::new(false));
        let asks = (boundary == Boundary::Run).then(PidAsks::default);
        let leftovers = (boundary == Boundary::Run).then(Arc::<AtomicBool>::default);
        let mut sys = RealSys::new(Arc::clone(&kq), Arc::clone(&decision));
        // Before the spawn, so a kernel that would reap the child for us refuses with nothing
        // started.
        if let Err(e) = check_children_kept(&mut sys) {
            return Err(StartError::SpawnNotAttempted(format!("{NOT_STARTED}: {e}")));
        }
        // From here a folder, a file or a thread may exist, so every failure is uncertain. The
        // output, its identity file and the hold file are made before the spawn lock, so their
        // syncs hold up no other start. std opens them close-on-exec, so no child of another
        // start keeps them past its exec. A child another start forks meanwhile holds a copy
        // until that exec; such a copy takes no lock, so it can only make a probe read held.
        let out = open_output(&output)?;
        let hold = hold_for_child(&output)?;
        let spawning = SPAWNING.lock().unwrap_or_else(PoisonError::into_inner);
        let HeldPipe { read, write } =
            HeldPipe::new().map_err(|e| format!("cannot make the held pipe: {e}"))?;
        // A copy made close-on-exec in one step, which a run that ends `no-eof` hands to the
        // service while the watch keeps its own.
        let held_read = read
            .try_clone()
            .map(OwnedFd::from)
            .map_err(|e| format!("cannot copy the held pipe's read end: {e}"))?;
        let err_out = out
            .try_clone()
            .map_err(|e| format!("cannot copy the output file: {e}"))?;
        let held_output = HeldOutput::lock(&output, &out)
            .map_err(|e| format!("cannot lock the output file: {e}"))?;
        let mut cmd = admitted.command();
        cmd.stdin(Stdio::null()).stdout(out).stderr(err_out);
        // A session of its own: the child leads a new process group, as the group scan needs,
        // and has no controlling terminal, so /dev/tty and the job-control signals of the
        // service's terminal do not reach it.
        own_session(&mut cmd);
        hold_in_child(&mut cmd, write.as_fd());
        hold_in_child(&mut cmd, hold.as_fd());
        // Last, beside what the check admitted: the request can never name this key.
        let token = (boundary == Boundary::Run).then(run_wide::new_token);
        if let Some(token) = &token {
            cmd.env(RUN_TOKEN_ENV, token);
        }
        #[cfg(test)]
        if self.term_ignored {
            ignore_term(&mut cmd);
        }
        let (ended, output_end) = mpsc::channel();
        let reader = spawn_held_watch(read, ended)
            .map_err(|e| format!("cannot start the held-pipe watch: {e}"))?;
        let spawned = cmd.spawn();
        // The command holds our copies of the output file, and its pre-exec steps name the held
        // pipe's write end and the hold file, so it goes first. Once our copies are closed, only
        // the child's remain: the watch sees end of file, and the output's and the hold file's
        // locks are free, once every holder of them is gone.
        drop(cmd);
        drop(write);
        drop(hold);
        drop(spawning);
        // A spawn error stays uncertain: it is the OS's report, not a proof this runner holds, and
        // the output file and the watch already exist.
        let child = match spawned {
            Ok(child) => child,
            Err(e) => {
                // No write end of ours is left, so the watch should reach end of file at once. A
                // copy some other spawn inherited would keep it open, so the wait is bounded.
                match output_end.recv_timeout(WATCH_BOUND) {
                    Ok(_) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                        let _ = reader.join();
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        self.detached.fetch_add(1, Ordering::SeqCst);
                    }
                }
                return Err(StartError::Uncertain(format!("spawn-error: {e}")));
            }
        };
        let Ok(pid) = i32::try_from(child.id()) else {
            return Err(StartError::Uncertain(format!(
                "the child's pid {} is out of range",
                child.id()
            )));
        };
        // The std handle never waits: the owner's raw waitpid alone reaps the child.
        drop(child);
        let watch = sys.watch_exit(pid);
        let own = sys.own_pid();
        let identity = match sys.proc_info(pid) {
            Ok(info) if info.ppid == own && info.pgid == pid => Identity::Proven(info),
            Ok(_) => Identity::Mismatch,
            Err(_) => Identity::Unreadable,
        };
        // Live before the record, so a cancel that follows the record finds the run. A cancel
        // posted now waits on the kqueue until the owner reads it.
        self.live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                id,
                Live {
                    kq: Arc::clone(&kq),
                    decision,
                    stop_run: Arc::clone(&stop_run),
                    asks: asks.clone(),
                    leftovers: leftovers.clone(),
                },
            );
        // A failed record still returns ok: the owner then ends the run held, so no early end
        // reaches the client while the child runs.
        let recorded = match identity {
            Identity::Proven(info) => report.spawned(pid, info.pgid, info.start).is_ok(),
            Identity::Mismatch | Identity::Unreadable => false,
        };
        // A run whose leader is not proven, or whose spawn is not recorded, ends held whatever is
        // read and is never signalled, so it tracks nothing.
        let run_wide = match (&token, identity, asks) {
            (Some(token), Identity::Proven(info), Some(asks)) if recorded => {
                // SAFETY: geteuid and getpgrp take no arguments.
                let (uid, pgrp) = unsafe { (libc::geteuid(), libc::getpgrp()) };
                Some(
                    RunWide::new(pid, info.start, info.pgid, uid, (own, pgrp), token)
                        .with_asks(asks)
                        .with_leftovers(leftovers.unwrap_or_default()),
                )
            }
            _ => None,
        };
        let task = OwnerTask {
            id,
            sys,
            watch: Watch {
                pid,
                identity,
                recorded,
                watch,
            },
            report,
            output_end,
            reader,
            held_read: Some(held_read),
            output: held_output,
            limits: Limits {
                group: self.group_bound,
                output: self.output_bound,
                run: self.run_limit,
                grace: self.kill_grace,
                kill: kill_group_now,
                retry: GROUP_POLL,
                tries: UNREAD_TRIES,
                unenforced_retry: UNENFORCED_RETRY,
            },
            read_holders: self.read_holders,
            run_wide,
            live: Arc::clone(&self.live),
            stop_run,
            detached: Arc::clone(&self.detached),
            unproven: Arc::clone(&self.unproven),
            signals: Arc::clone(&self.signals),
            kills: Arc::clone(&self.kills),
            #[cfg(test)]
            ended_by: Arc::clone(&self.ended_by),
        };
        let task = Arc::new(Mutex::new(Some(task)));
        let take = |task: &Mutex<Option<OwnerTask>>| {
            task.lock().unwrap_or_else(PoisonError::into_inner).take()
        };
        let handed = Arc::clone(&task);
        let thread = thread::Builder::new()
            .name(format!("hq-command-{id}"))
            .spawn(move || {
                if let Some(task) = take(&handed) {
                    task.run();
                }
            });
        match thread {
            Ok(thread) => {
                let mut owners = self.owners.lock().unwrap_or_else(PoisonError::into_inner);
                owners.retain(|owner| !owner.is_finished());
                owners.push(thread);
            }
            // The child is ours either way: with no thread, this one owns it to its end. That
            // blocks the scheduler for the whole run; a known liveness limit, never a false
            // release.
            Err(_) => {
                if let Some(task) = take(&task) {
                    task.run();
                }
            }
        }
        Ok(())
    }
}

impl Runner for CommandRunner {
    /// Starts `run` with the evidence its boundary names for its slot's release
    /// ([`StartRun::boundary`]).
    fn start(&self, run: StartRun, done: Completion) -> Result<(), StartError> {
        let boundary = run.boundary;
        self.launch_as(run, Box::new(done), boundary)
    }

    /// Hands the run's owner an operator's attested ask to stop `pid`, a process of the run the
    /// token alone found, which a view showed with start `start_us`. The owner takes it at its
    /// next look, reads the process again and sends one SIGTERM only when every check holds
    /// ([`RunWide::stop_asked`]); the run's output says what it did.
    fn stop_pid(&self, id: RunId, pid: i32, start_us: u64) -> Result<(), String> {
        let live = self
            .live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&id)
            .cloned()
            .ok_or_else(|| format!("run {id} is not live here"))?;
        let asks = live
            .asks
            .ok_or_else(|| format!("run {id} keeps no whole run, so no process of it is asked"))?;
        asks.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((pid, start_us));
        Ok(())
    }

    /// Hands the run's owner the service's ask to stop what the run left running at
    /// `leftover_stop_secs`. The owner takes it at its next look after its leader's reap: each
    /// tracked process gets one SIGTERM and, after the grace, one SIGKILL, under the same checks as
    /// every other straggler's stop, and the run keeps its program's own exit, with a reason that
    /// names this stop and those pids. The run's decision is left alone, so it does not end
    /// cancelled.
    fn stop_leftovers(&self, id: RunId) -> Result<(), String> {
        let live = self
            .live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&id)
            .cloned()
            .ok_or_else(|| format!("run {id} is not live here"))?;
        let flag = live
            .leftovers
            .ok_or_else(|| format!("run {id} keeps no whole run, so nothing of it is left"))?;
        flag.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// Ok only when the cancel won the run's decision, or found the run already decided
    /// cancelled and posted to its owner, so the run then ends cancelled. An error that starts
    /// with [`CANCEL_UNWOKEN`] ([`is_unwoken_cancel`]) is a cancel accepted all the same whose
    /// post to the owner failed; any other error is a cancel refused: the run is not live here,
    /// its completion already won, or the post that is the cancel itself failed. See
    /// [`accept_cancel`].
    fn cancel(&self, id: RunId) -> Result<(), String> {
        let live = self
            .live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&id)
            .cloned()
            .ok_or_else(|| format!("run {id} is not live here"))?;
        match accept_cancel(&live.decision, &live.stop_run, || live.kq.cancel()) {
            Ok(None) => Ok(()),
            Ok(Some(e)) => Err(unwoken_cancel(id, &e)),
            Err(e) => Err(format!("run {id}: {e}")),
        }
    }
}

/// The error [`Runner::cancel`] gives for run `id`'s accepted cancel whose post to the owner
/// failed with `e`.
pub(super) fn unwoken_cancel(id: RunId, e: &io::Error) -> String {
    format!("{CANCEL_UNWOKEN}: run {id}: {e}")
}

/// Whether `why`, an error of [`Runner::cancel`], is a cancel accepted all the same whose post
/// to the run's owner failed.
pub(super) fn is_unwoken_cancel(why: &str) -> bool {
    why.starts_with(CANCEL_UNWOKEN)
}

/// Puts an operator's cancel to the run's `decision` and, once it is accepted, sets `stop_run`.
/// A run its owner already decided cancelled, at the output bound or the run limit, gets the
/// cancel posted too, so an owner on the kqueue arms the cancel's SIGKILL at once. An owner that
/// polls cannot read the post, so the flag tells it this cancel from its own decision; the flag is
/// set before that second post, so a failed post still leaves the owner its SIGKILL, at its next
/// look ([`Due::wait`]). Ok with that post's error when it failed: the cancel is accepted all the
/// same. An error when the cancel is refused, the post that is the cancel itself among the causes.
fn accept_cancel(
    decision: &Decision,
    stop_run: &AtomicBool,
    post: impl Fn() -> io::Result<()>,
) -> Result<Option<io::Error>, String> {
    let posted = Cell::new(false);
    decision.cancel(|| {
        posted.set(true);
        post()
    })?;
    stop_run.store(true, Ordering::SeqCst);
    if posted.get() {
        return Ok(None);
    }
    Ok(post().err())
}

/// A child started as this runner starts a run, for a caller that owns the child itself: the
/// operator job ([`super::operator_job::run_to_end`]).
pub(super) struct Logged {
    pub(super) child: Child,
    /// Reads the held pipe until end of file; see the module doc.
    pub(super) watch: JoinHandle<()>,
    /// Hears `Ok` once the held pipe reaches end of file, or the watch's read error.
    pub(super) held_end: mpsc::Receiver<io::Result<()>>,
    /// The output's lock; see the module doc.
    pub(super) output: HeldOutput,
}

/// Makes `cmd`'s child lead a new session: a new process group whose id is its pid, with no
/// controlling terminal, so /dev/tty and the job-control signals of the service's terminal do not
/// reach it.
pub(super) fn own_session(cmd: &mut Command) {
    // SAFETY: `setsid` is async-signal-safe and the closure touches nothing else, so it is sound
    // between the fork and the exec.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// Makes `cmd`'s child start with SIGTERM ignored. An ignored signal stays ignored across the
/// exec, and a shell cannot trap a signal ignored on entry.
#[cfg(test)]
fn ignore_term(cmd: &mut Command) {
    // SAFETY: `signal` is async-signal-safe and the closure touches nothing else, so it is sound
    // between the fork and the exec.
    unsafe {
        cmd.pre_exec(|| {
            if libc::signal(libc::SIGTERM, libc::SIG_IGN) == libc::SIG_ERR {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// The spare pipe whose write end only the child keeps, on a descriptor at or above
/// [`HELD_FD_FLOOR`]; nothing writes to it. Both ends are close-on-exec in this process.
struct HeldPipe {
    read: io::PipeReader,
    write: OwnedFd,
}

impl HeldPipe {
    fn new() -> io::Result<Self> {
        let (read, write) = io::pipe()?;
        let made = OwnedFd::from(write);
        // Always moved to the floor: a low number could be one the child's own stdio replaces,
        // or one a shell step in the run redirects.
        // SAFETY: `fcntl` with F_DUPFD_CLOEXEC reads only the descriptor it is given, which
        // `made` owns and keeps open for the call.
        let moved = unsafe { libc::fcntl(made.as_raw_fd(), libc::F_DUPFD_CLOEXEC, HELD_FD_FLOOR) };
        if moved == -1 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `moved` is a new descriptor that nothing else owns.
        let write = unsafe { OwnedFd::from_raw_fd(moved) };
        Ok(Self { read, write })
    }
}

/// Makes `cmd`'s child keep `held`, the held pipe's write end or the hold file, across its exec,
/// at the same descriptor number it has here. That number is open in this process while the
/// spawn runs, so it is never one std uses in the child; the caller drops `cmd` before it closes
/// `held`.
fn hold_in_child(cmd: &mut Command, held: BorrowedFd<'_>) {
    let fd = held.as_raw_fd();
    // SAFETY: `fcntl` is async-signal-safe and the closure touches nothing else, so it is sound
    // between the fork and the exec. It changes only the flags of the child's own copy of `fd`.
    unsafe {
        cmd.pre_exec(move || {
            let flags = libc::fcntl(fd, libc::F_GETFD);
            if flags == -1 || libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// The read end of a run's held pipe that the service keeps after the run ended `no-eof`, so a
/// later reading can see the pipe's end of file: once it reads end of file, no process keeps a
/// write end, wherever it went and whatever it did with its stdout and stderr. Its descriptor is
/// close-on-exec, so no child inherits it, and its reads never wait.
#[derive(Debug)]
pub(crate) struct KeptPipe(File);

impl KeptPipe {
    /// Keeps `read`, a pipe's read end that is close-on-exec, and makes its reads non-blocking.
    /// The flag is on the pipe's open description, which only this process holds. A watch of the
    /// same pipe that still runs is not woken by it; nothing hears that watch any more.
    pub(crate) fn new(read: OwnedFd) -> io::Result<Self> {
        let fd = read.as_raw_fd();
        // SAFETY: `fcntl` with F_GETFL reads only the flags of the descriptor it is given, which
        // `read` owns and keeps open for the call.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags == -1 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `fcntl` with F_SETFL changes only the status flags of the open description of
        // `fd`, which `read` keeps open for the call.
        if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(File::from(read)))
    }

    /// Whether the pipe reads end of file now: true once no process keeps a write end. False
    /// while one does, which a read that would block shows. Bytes some process wrote are read and
    /// dropped, so the answer comes from the read that ends the drain. A drain that passes
    /// [`KEPT_PIPE_DRAIN`] reads as kept, so a writer that never stops cannot hold the caller. An
    /// error the read gave otherwise.
    pub(crate) fn at_eof(&self) -> io::Result<bool> {
        let mut buf = [0u8; 4096];
        let mut drained = 0usize;
        loop {
            match (&self.0).read(&mut buf) {
                Ok(0) => return Ok(true),
                Ok(n) => {
                    drained += n;
                    if drained > KEPT_PIPE_DRAIN {
                        return Ok(false);
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
    }
}

/// One process that held a run's output when its owner ended the run `no-eof`: its pid and its
/// short program name, as `lsof`'s command field gives it, with no control character. Never its
/// arguments or its environment, which can carry secrets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Holder {
    pub(crate) pid: i32,
    pub(crate) program: String,
}

/// What one reading found holding a run's output: at most [`HOLDERS_SHOWN`] holders, and how
/// many more it found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Holders {
    pub(crate) named: Vec<Holder>,
    pub(crate) more: usize,
}

/// One reading of who holds a run's output, or why it was not read.
pub(crate) type HoldersRead = Result<Holders, String>;

/// Reads who holds the output file at a path, leaving out the process with the given pid: this
/// one.
pub(super) type ReadHolders = fn(&Path, i32) -> HoldersRead;

/// What a reading that worked could not see: it looks up the output file by path, and the held
/// pipe has none.
const PIPE_UNREAD: &str = "holders of the held pipe are not read";

/// A reading as the console and a person read it, with what it read:
/// `holders of the output file: pid 4242 (sleep); holders of the held pipe are not read`, the
/// same with `none`, or `holders: not read (<why>)`.
pub(crate) fn holders_text(reading: &HoldersRead) -> String {
    match reading {
        Ok(holders) if holders.named.is_empty() => {
            format!("holders of the output file: none; {PIPE_UNREAD}")
        }
        Ok(holders) => {
            let named: Vec<String> = holders
                .named
                .iter()
                .map(|holder| format!("pid {} ({})", holder.pid, holder.program))
                .collect();
            let more = if holders.more > 0 {
                format!(" and {} more", holders.more)
            } else {
                String::new()
            };
            let named = named.join(", ");
            format!("holders of the output file: {named}{more}; {PIPE_UNREAD}")
        }
        Err(why) => format!("holders: not read ({why})"),
    }
}

/// Reads who holds the output file at `path` through `/usr/sbin/lsof -F pc -- <path>`, leaving
/// out pid `own`, within [`HOLDERS_BOUND`]; see [`Reading`].
pub(super) fn lsof_holders(path: &Path, own: i32) -> HoldersRead {
    lsof_holders_within(path, own, HOLDERS_BOUND)
}

/// [`lsof_holders`] within `bound`.
fn lsof_holders_within(path: &Path, own: i32, bound: Duration) -> HoldersRead {
    if fs::symlink_metadata(path).is_err() {
        return Err("the output path is gone".to_string());
    }
    let mut cmd = Command::new(LSOF);
    cmd.args(["-F", "pc", "--"]).arg(path);
    Reading::start(cmd, bound)?.holders(own)
}

/// The scoped prune's directory probe. After Cargo locks are held the worker excludes only itself.
pub fn scoped_lsof_output(
    path: &Path,
    locked: bool,
    bound: Duration,
) -> Result<std::process::Output, String> {
    let mut cmd = Command::new(LSOF);
    cmd.arg("-t");
    if locked {
        cmd.args(["-a", "-p"])
            .arg(format!("^{}", std::process::id()));
    }
    cmd.arg("+D").arg(path);
    Reading::start(cmd, bound)?.output(u64::MAX, u64::MAX)
}

/// One reading's program, started, with the time it may take. It runs with a cleared
/// environment and stdin null, in a process group of its own that it leads, so what it starts
/// ends with it; this process reads its stdout and its stderr. It reads only the pid and command
/// fields of `-F pc` output.
struct Reading {
    child: Child,
    program: String,
    bound: Duration,
    deadline: Instant,
}

/// What a thread that reads one of a reading's pipes answers: the bytes it read, or why not.
type PipeRead = mpsc::Receiver<io::Result<Vec<u8>>>;

impl Reading {
    /// Starts `cmd`, a reading's program with its arguments, which may take `bound` from now.
    fn start(mut cmd: Command, bound: Duration) -> Result<Self, String> {
        let deadline = Instant::now() + bound;
        let program = cmd.get_program().to_string_lossy().into_owned();
        cmd.env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        let child = {
            // No held pipe of a run being started is inherited.
            let _spawning = SPAWNING.lock().unwrap_or_else(PoisonError::into_inner);
            cmd.spawn()
                .map_err(|e| format!("{program} did not start: {e}"))?
        };
        Ok(Self {
            child,
            program,
            bound,
            deadline,
        })
    }

    /// The holders the program's output names, leaving out pid `own`. Past the bound it kills
    /// the program's group and the program, and says the output was not read. A reading counts
    /// only when the program exits 0, or exits 1 with nothing on stdout or stderr, as `lsof` does
    /// when no process has the file open; any other end says it was not read, with the first line
    /// of its stderr. Output past [`HOLDERS_OUTPUT_MAX`] is not read: its reader stops, so the
    /// program ends by SIGPIPE or at the bound.
    fn holders(self, own: i32) -> HoldersRead {
        let program = self.program.clone();
        let out = self.output(HOLDERS_OUTPUT_MAX, HOLDERS_ERROR_MAX)?;
        match out.status.code() {
            Some(0) => {}
            Some(1) if out.stdout.is_empty() && out.stderr.is_empty() => {}
            Some(code) => {
                let line = first_line(&out.stderr);
                return Err(if line.is_empty() {
                    format!("{program} exit {code}")
                } else {
                    format!("{program} exit {code}: {line}")
                });
            }
            None => return Err(format!("{program} ended with {}", out.status)),
        }
        Ok(parse_holders(&String::from_utf8_lossy(&out.stdout), own))
    }

    fn output(mut self, stdout_max: u64, stderr_max: u64) -> Result<std::process::Output, String> {
        let (Some(stdout), Some(stderr)) = (self.child.stdout.take(), self.child.stderr.take())
        else {
            end_reading(self.child);
            return Err(format!("{} gave no output pipe", self.program));
        };
        let reads =
            read_pipe(stdout, stdout_max).and_then(|out| Ok((out, read_pipe(stderr, stderr_max)?)));
        let (out, err) = match reads {
            Ok(reads) => reads,
            Err(e) => {
                end_reading(self.child);
                return Err(format!("cannot start the reading's thread: {e}"));
            }
        };
        let heard = self
            .answer(&out)
            .and_then(|text| Ok((text, self.answer(&err)?)));
        let (text, errors) = match heard {
            Ok(heard) => heard,
            Err(why) => {
                end_reading(self.child);
                return Err(why);
            }
        };
        let status = loop {
            match self.child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < self.deadline => {
                    thread::sleep(Duration::from_millis(5));
                }
                Ok(None) => {
                    let why = self.late();
                    end_reading(self.child);
                    return Err(why);
                }
                Err(e) => {
                    // The wait failed, so the program is not proven unreaped: its group is not
                    // signalled.
                    reap_reading(self.child);
                    return Err(format!("cannot wait for {}: {e}", self.program));
                }
            }
        };
        Ok(std::process::Output {
            status,
            stdout: text,
            stderr: errors,
        })
    }

    /// What `read` answers by the deadline: the bytes its pipe held, or why it was not read.
    fn answer(&self, read: &PipeRead) -> Result<Vec<u8>, String> {
        match read.recv_timeout(self.deadline.saturating_duration_since(Instant::now())) {
            Ok(Ok(bytes)) => Ok(bytes),
            Ok(Err(e)) => Err(format!("reading {}'s output failed: {e}", self.program)),
            Err(mpsc::RecvTimeoutError::Timeout) => Err(self.late()),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err("the reading's thread ended with no answer".to_string())
            }
        }
    }

    /// Why a reading past its bound was not read.
    fn late(&self) -> String {
        format!("{} took longer than {:?}", self.program, self.bound)
    }
}

/// Reads at most `max` bytes of `pipe`, to its end of file, on a thread of its own, so a reading
/// waits for it only until its deadline.
fn read_pipe(pipe: impl Read + Send + 'static, max: u64) -> io::Result<PipeRead> {
    let (sent, heard) = mpsc::channel();
    thread::Builder::new()
        .name("hq-command-holders".into())
        .spawn(move || {
            let mut bytes = Vec::new();
            let read = pipe.take(max).read_to_end(&mut bytes).map(|_| bytes);
            let _ = sent.send(read);
        })?;
    Ok(heard)
}

/// The first line of `bytes` that is not blank, with only characters that show as themselves, at
/// most [`ERROR_LINE_MAX`] of them, trimmed.
fn first_line(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let line: String = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .chars()
        .filter(|c| printable(*c))
        .take(ERROR_LINE_MAX)
        .collect();
    line.trim().to_string()
}

/// Whether `c` shows as itself: it is no control character, and none of the common format or
/// bidi control characters, which can hide or reorder the text around it.
fn printable(c: char) -> bool {
    !c.is_control()
        && !matches!(
            c,
            '\u{ad}'
                | '\u{600}'..='\u{605}'
                | '\u{61c}'
                | '\u{6dd}'
                | '\u{70f}'
                | '\u{180e}'
                | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{2064}'
                | '\u{2066}'..='\u{206f}'
                | '\u{feff}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{e0001}'
                | '\u{e0020}'..='\u{e007f}'
        )
}

/// The holders `lsof -F pc` output names, each process set as its `p` line and the `c` line
/// after it, leaving out pid `own`; every other line is skipped.
fn parse_holders(out: &str, own: i32) -> Holders {
    let mut found: Vec<Holder> = Vec::new();
    let mut current = false;
    for line in out.lines() {
        if let Some(pid) = line.strip_prefix('p') {
            current = false;
            if let Ok(pid) = pid.parse::<i32>()
                && pid != own
                && !found.iter().any(|holder| holder.pid == pid)
            {
                found.push(Holder {
                    pid,
                    program: String::new(),
                });
                current = true;
            }
        } else if let Some(program) = line.strip_prefix('c')
            && current
            && let Some(holder) = found.last_mut()
        {
            holder.program = program
                .chars()
                .filter(|c| printable(*c))
                .take(PROGRAM_MAX)
                .collect();
        }
    }
    let more = found.len().saturating_sub(HOLDERS_SHOWN);
    found.truncate(HOLDERS_SHOWN);
    Holders { named: found, more }
}

/// Ends a reading's program, which this process spawned as the leader of a group of its own and
/// has not reaped, so its pid, and with it the group's id, is still its own: one SIGKILL to that
/// group, so what the program started cannot keep its pipes open, then [`reap_reading`].
fn end_reading(child: Child) {
    // SAFETY: getpgrp takes no arguments.
    let ours = unsafe { libc::getpgrp() };
    if let Ok(pgid) = i32::try_from(child.id())
        && pgid > 1
        && pgid != ours
    {
        // SAFETY: killpg takes a group id and a signal and no pointers; the group is led by our
        // own unreaped child, so its id cannot have been reused.
        let _ = unsafe { libc::killpg(pgid, libc::SIGKILL) };
    }
    reap_reading(child);
}

/// One SIGKILL to a reading's program alone, which std sends only while it has not reaped it,
/// then its reap. A program the kernel holds is reaped by a thread of its own, so the owner never
/// waits on it.
fn reap_reading(mut child: Child) {
    let _ = child.kill();
    if !matches!(child.try_wait(), Ok(Some(_))) {
        let _ = thread::Builder::new()
            .name("hq-command-holders-reap".into())
            .spawn(move || {
                let _ = child.wait();
            });
    }
}

/// The output's lock: a shared `flock` on the open description of a run's output file, taken
/// before the spawn; see the module doc. It names the file it locked, so a probe of another file
/// at that path says held. It compares the device as well as the inode: it lives in one process,
/// which keeps the file open, so its volume cannot be mounted again under it.
#[derive(Debug)]
pub(super) struct HeldOutput {
    path: PathBuf,
    dev: u64,
    ino: u64,
    /// A read-only open of the same file, a description of its own that holds no lock, so its
    /// size can be read whatever the path names later.
    file: File,
}

impl HeldOutput {
    /// Whether the path still names this file, so a reading by path reads this file's holders. A
    /// symlink there has an inode of its own, so it names another file.
    fn still_named(&self) -> Result<(), String> {
        match fs::symlink_metadata(&self.path) {
            Ok(meta) if meta.dev() == self.dev && meta.ino() == self.ino => Ok(()),
            Ok(_) => Err("the output path names another file".to_string()),
            Err(_) => Err("the output path is gone".to_string()),
        }
    }

    /// Takes the shared lock on `out`, the output file opened at `path` that the child gets as
    /// its stdout and stderr.
    fn lock(path: &Path, out: &File) -> io::Result<Self> {
        let meta = out.metadata()?;
        let file = File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let opened = file.metadata()?;
        if opened.dev() != meta.dev() || opened.ino() != meta.ino() {
            return Err(io::Error::other("the output path names another file"));
        }
        // SAFETY: `flock` reads only the descriptor it is given, which `out` keeps open for the
        // call.
        if unsafe { libc::flock(out.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) } == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            path: path.to_path_buf(),
            dev: meta.dev(),
            ino: meta.ino(),
            file,
        })
    }

    /// Whether no descriptor of the locked description is open in any process: an exclusive lock
    /// on a new open of the same file is granted at once. A path that cannot be opened without
    /// following a symlink, that names no regular file (a FIFO there opens at once and is
    /// refused), or that names another file, says held. The probe gives its own lock back before
    /// it returns ([`exclusive_at_once`]).
    pub(super) fn is_free(&self) -> bool {
        let Ok(file) = open_regular(&self.path, File::options().read(true)) else {
            return false;
        };
        let same = file
            .metadata()
            .is_ok_and(|meta| meta.dev() == self.dev && meta.ino() == self.ino);
        same && matches!(exclusive_at_once(&file), Ok(true))
    }

    /// The locked file's size now, read through this lock's own descriptor of it, so a moved or
    /// replaced path cannot hide it; `None` only when that read fails.
    pub(super) fn size(&self) -> Option<u64> {
        self.file.metadata().ok().map(|meta| meta.len())
    }

    /// Appends `line` to the locked file through a new open that follows no symlink and never
    /// waits (a FIFO put at the path fails at once), only while that open names the same regular
    /// file.
    pub(super) fn append(&self, line: &str) -> io::Result<()> {
        let mut file = open_regular(&self.path, File::options().append(true))?;
        let meta = file.metadata()?;
        if meta.dev() != self.dev || meta.ino() != self.ino {
            return Err(io::Error::other("the output path names another file"));
        }
        file.write_all(line.as_bytes())
    }

    /// Reads [`Self::is_free`] every [`GROUP_POLL`] until it holds or `deadline` passes.
    pub(super) fn free_by(&self, deadline: Instant) -> bool {
        loop {
            if self.is_free() {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            thread::sleep(left.min(GROUP_POLL));
        }
    }
}

/// Opens `path` with `options`, following no symlink and never waiting (a FIFO put at the path
/// opens at once), and only when it names a regular file.
fn open_regular(path: &Path, options: &mut fs::OpenOptions) -> io::Result<File> {
    let file = options
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("the path names no regular file"));
    }
    Ok(file)
}

/// Why the output probe refuses a path that names another file than the run's child got.
pub(super) const OUTPUT_REPLACED: &str =
    "the run's output path names another file than the one its child got";
/// Why the output probe refuses a run whose output has no identity file beside it.
pub(super) const OUTPUT_ID_MISSING: &str = "the run's output identity file is missing, so the file at its path is not shown to be the \
     one its child got";
/// Why the output and hold probes refuse a run whose identity file does not parse.
pub(super) const OUTPUT_ID_UNPARSED: &str =
    "the run's output identity file does not hold a device and an inode";
/// Why the hold probe refuses a run whose identity file records no hold file: no lock of its
/// child can be asked for.
pub(super) const HOLD_ID_ABSENT: &str =
    "the run's output identity file records no hold file, so the run was started without one";
/// Why the hold probe refuses a hold path that names another file than the run's child got.
pub(super) const HOLD_REPLACED: &str =
    "the run's hold path names another file than the one its child got";
/// The widest identity line: four decimal numbers of at most 20 digits, three spaces and a
/// newline. A read takes one byte more, so a longer file fails to parse.
const OUTPUT_ID_MAX: u64 = 4 * 20 + 3 + 1;

/// Whether no process holds a lock on the output file at `path`: an exclusive lock on a new
/// open of it is granted at once. A run's child keeps the shared lock its service took on its
/// stdout for as long as any process holds a descriptor of that open, so the lock outlives a
/// restart of the service. The lock is asked for only once the file at the path has the inode its
/// identity file records ([`store::output_id_path`]): a file put at the path later says nothing of
/// the one the child got. Only the inode is compared. macOS gives a volume its device number when
/// it mounts it, so the number may differ after a reboot or a remount. The run's folder is on one
/// volume, and an inode in use is never given to another file there, so a file with the recorded
/// inode is the child's file, and a reused inode means that file is gone. `Ok(false)` when a lock
/// is held; `Err` when the path is gone, is a symlink or names no regular file, when the identity
/// file is missing, unreadable or names another inode, or when the lock cannot be asked for. A
/// gone file is not free: an unlinked file can still be held. The probe gives its own lock back
/// before it returns ([`exclusive_at_once`]).
pub(super) fn output_free_at(path: &Path) -> Result<bool, String> {
    let file = open_regular(path, File::options().read(true))
        .map_err(|e| format!("cannot open the run's output file: {e}"))?;
    let ino = read_output_id(path)?.ino;
    let meta = file
        .metadata()
        .map_err(|e| format!("cannot read the run's output file: {e}"))?;
    if meta.ino() != ino {
        return Err(OUTPUT_REPLACED.to_string());
    }
    exclusive_at_once(&file)
        .map_err(|e| format!("cannot ask for the lock on the run's output file: {e}"))
}

/// Whether no open copy of the hold file of the run whose output is at `output` holds a lock: an
/// exclusive lock on a new open of [`store::hold_path`] is granted at once. The run's child
/// inherits a shared lock on that file ([`hold_for_child`]), and every copy of its descriptor,
/// wherever it went, keeps the lock, so the reading outlives a restart of the service. As with
/// [`output_free_at`], the lock is asked for only once the file at the path has the inode the
/// identity file records, and only the inode is compared. `Ok(false)` when a lock is held; `Err`
/// when the identity file is missing, unparsed or records no hold file ([`HOLD_ID_ABSENT`]), when
/// the path is gone, is a symlink, names no regular file or names another inode
/// ([`HOLD_REPLACED`]), or when the lock cannot be asked for. The probe gives its own lock back
/// before it returns ([`exclusive_at_once`]).
pub(super) fn hold_free_at(output: &Path) -> Result<bool, String> {
    let file = open_hold(output)?;
    exclusive_at_once(&file)
        .map_err(|e| format!("cannot ask for the lock on the run's hold file: {e}"))
}

/// A read-only open of the hold file beside `output`, through [`open_regular`], only while it has
/// the inode the identity file records. The identity is read first, so a run started without a
/// hold file gets [`HOLD_ID_ABSENT`]. A path that is gone, is a symlink or names no regular file
/// gets [`HOLD_REPLACED`], as another inode does: no later reading of that path can pass.
fn open_hold(output: &Path) -> Result<File, String> {
    let ino = read_output_id(output)?
        .hold_ino
        .ok_or_else(|| HOLD_ID_ABSENT.to_string())?;
    let file =
        open_regular(&store::hold_path(output), File::options().read(true)).map_err(|e| {
            // A path that is gone, is a symlink or names no regular file never reads free again.
            let gone = e.kind() == io::ErrorKind::NotFound
                || e.raw_os_error() == Some(libc::ELOOP)
                || e.raw_os_error().is_none();
            if gone {
                HOLD_REPLACED.to_string()
            } else {
                format!("cannot open the run's hold file: {e}")
            }
        })?;
    let meta = file
        .metadata()
        .map_err(|e| format!("cannot read the run's hold file: {e}"))?;
    if meta.ino() != ino {
        return Err(HOLD_REPLACED.to_string());
    }
    Ok(file)
}

/// The run's hold file for its child: [`open_hold`]'s open moved to a descriptor at or above
/// [`HELD_FD_FLOOR`], close-on-exec here, under a shared `flock` ([`share_within`]). The first
/// open is closed before the return, and so is the moved one on an error. The caller passes the
/// descriptor to the child through [`hold_in_child`] and closes it once the command is dropped
/// after the spawn, so no descriptor of the service holds the lock after it. Only `flock`: an
/// fcntl record lock belongs to a process, and no child inherits it.
fn hold_for_child(output: &Path) -> Result<OwnedFd, String> {
    #[cfg(test)]
    hold_steps::seen(hold_steps::HoldStep::Open);
    let file = open_hold(output)?;
    // SAFETY: `fcntl` with F_DUPFD_CLOEXEC reads only the descriptor it is given, which `file`
    // keeps open for the call.
    let moved = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_DUPFD_CLOEXEC, HELD_FD_FLOOR) };
    if moved == -1 {
        let e = io::Error::last_os_error();
        return Err(format!("cannot move the run's hold file: {e}"));
    }
    // SAFETY: `moved` is a new descriptor that nothing else owns.
    let held = unsafe { OwnedFd::from_raw_fd(moved) };
    drop(file);
    share_within(&held, HOLD_SHARE_BOUND)
        .map_err(|e| format!("cannot lock the run's hold file: {e}"))?;
    Ok(held)
}

/// How long [`hold_for_child`] tries the hold file's shared lock while another holds it. A probe
/// of the hold file ([`hold_free_at`]) holds its exclusive lock only between two calls
/// ([`exclusive_at_once`]), so it is normally gone by the next try. The bound leaves room for a
/// probing thread that the scheduler pauses between those calls, or for another probe that has
/// just taken the lock again. It also keeps a process that holds the lock for good from holding up
/// the start, which then fails as any other failed lock does.
const HOLD_SHARE_BOUND: Duration = Duration::from_millis(50);
/// The pause between two tries of the hold file's shared lock.
const HOLD_SHARE_PAUSE: Duration = Duration::from_millis(1);

/// Takes a shared `flock` on `held` without waiting, tried again every [`HOLD_SHARE_PAUSE`] while
/// another open holds a lock or a signal cut the call, until `bound` has passed since the first
/// refusal. Any other error, or the last try's, comes back.
fn share_within(held: &OwnedFd, bound: Duration) -> io::Result<()> {
    // Counted from the first refusal, so the try after it always comes.
    let mut deadline = None;
    loop {
        #[cfg(test)]
        hold_steps::seen(hold_steps::HoldStep::Share);
        // SAFETY: `flock` reads only the descriptor it is given, which `held` keeps open for the
        // call.
        if unsafe { libc::flock(held.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) } == 0 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        let busy = matches!(e.raw_os_error(), Some(libc::EWOULDBLOCK | libc::EINTR));
        let deadline = *deadline.get_or_insert_with(|| Instant::now() + bound);
        if !busy || Instant::now() >= deadline {
            return Err(e);
        }
        thread::sleep(HOLD_SHARE_PAUSE);
    }
}

/// Whether an exclusive lock on `file` is granted at once, `Ok(false)` when another holds a lock.
/// A granted lock is given back before the return. A lock belongs to the open file, and a child
/// forked meanwhile holds a copy of its descriptor until its exec, so a close alone would leave
/// the lock held through that copy and the next probe would read the file as held. A failed
/// unlock leaves the close to free it.
fn exclusive_at_once(file: &File) -> io::Result<bool> {
    #[cfg(test)]
    forked_copies::keep(file);
    // SAFETY: `flock` reads only the descriptor it is given, which `file` keeps open for the
    // call.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        // SAFETY: as above.
        unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) };
        return Ok(true);
    }
    let e = io::Error::last_os_error();
    if e.raw_os_error() == Some(libc::EWOULDBLOCK) {
        return Ok(false);
    }
    Err(e)
}

/// The size now of the run output file at `path`, read through an open that follows no symlink
/// and never waits, for a run no owner reads. `Ok(None)` when nothing stands at the path: a file
/// unlinked while a process holds it cannot be read, so it is not bounded. `Err` when the path is
/// a symlink or names no regular file, or when the size cannot be read.
pub(super) fn output_size_at(path: &Path) -> Result<Option<u64>, String> {
    let file = match open_regular(path, File::options().read(true)) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot open the run's output file: {e}")),
    };
    file.metadata()
        .map(|meta| Some(meta.len()))
        .map_err(|e| format!("cannot read the size of the run's output file: {e}"))
}

/// What an identity file records: the output file's inode and, for a run started with a hold
/// file, the hold file's inode. The devices are parsed but not kept; [`output_free_at`] says why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OutputId {
    ino: u64,
    hold_ino: Option<u64>,
}

/// Parses one whole identity line: `dev ino\n` for a run started without a hold file, or
/// `dev ino hold_dev hold_ino\n` for one started with it. A line with no newline, with another
/// count of numbers, or with anything that is not a number, is `None`.
fn parse_output_id(text: &str) -> Option<OutputId> {
    let numbers: Vec<u64> = text
        .strip_suffix('\n')?
        .split(' ')
        .map(|word| word.parse().ok())
        .collect::<Option<_>>()?;
    match numbers[..] {
        [_, ino] => Some(OutputId {
            ino,
            hold_ino: None,
        }),
        [_, ino, _, hold_ino] => Some(OutputId {
            ino,
            hold_ino: Some(hold_ino),
        }),
        _ => None,
    }
}

/// What the identity file beside `output` records, read through an open that follows no symlink
/// and never waits, only from a regular file ([`parse_output_id`]).
fn read_output_id(output: &Path) -> Result<OutputId, String> {
    let path = store::output_id_path(output);
    let file = match open_regular(&path, File::options().read(true)) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(OUTPUT_ID_MISSING.to_string()),
        Err(e) => return Err(format!("cannot open the run's output identity file: {e}")),
    };
    let mut text = String::new();
    file.take(OUTPUT_ID_MAX + 1)
        .read_to_string(&mut text)
        .map_err(|e| format!("cannot read the run's output identity file: {e}"))?;
    parse_output_id(&text).ok_or_else(|| OUTPUT_ID_UNPARSED.to_string())
}

/// Writes the device and inode of `out`, the output file just made at `output`, and of `hold`,
/// the hold file just made beside it, to the identity file beside them, made new with mode 0600,
/// and syncs the file and their folder, so a later service reads it whatever happened since. The
/// folder's sync also makes the empty hold file's entry durable.
fn write_output_id(output: &Path, out: &File, hold: &File) -> Result<(), String> {
    let meta = out
        .metadata()
        .map_err(|e| format!("cannot read the output file: {e}"))?;
    let held = hold
        .metadata()
        .map_err(|e| format!("cannot read the hold file: {e}"))?;
    let path = store::output_id_path(output);
    let mut file = File::options()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&path)
        .map_err(|e| format!("cannot make {}: {e}", path.display()))?;
    let line = format!(
        "{} {} {} {}\n",
        meta.dev(),
        meta.ino(),
        held.dev(),
        held.ino()
    );
    file.write_all(line.as_bytes())
        .and_then(|()| durable::sync_file(&file))
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    match output.parent() {
        Some(dir) => store::sync_dir(dir).map_err(|e| format!("{e:#}")),
        None => Ok(()),
    }
}

/// Makes the run's output file at `output` new and opens it to append, with mode 0600 less the
/// umask, after making its folder when it is missing. Anything that already stands at the path, a
/// symlink too, is refused. The hold file ([`store::hold_path`]) is made new beside it the same
/// way, empty, and closed. `Ok` only once the identity file is made new beside them, written and
/// synced, and their folder synced, so the identity stands before any child can get the file. An
/// error after the output file is made leaves that file, and maybe the hold file and the identity
/// file, behind.
pub(super) fn open_output(output: &Path) -> Result<File, String> {
    if let Some(dir) = output.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    }
    let file = File::options()
        .create_new(true)
        .append(true)
        .mode(0o600)
        .open(output)
        .map_err(|e| format!("cannot open {}: {e}", output.display()))?;
    let hold_path = store::hold_path(output);
    let hold = File::options()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&hold_path)
        .map_err(|e| format!("cannot make {}: {e}", hold_path.display()))?;
    write_output_id(output, &file, &hold)?;
    Ok(file)
}

/// Spawns `cmd` with stdin null, in a session of its own (see [`own_session`]), with `out`, the
/// output file opened at `path`, as its stdout and stderr under the output's lock, and the held
/// pipe's write end and the hold file kept ([`hold_for_child`]), as [`CommandRunner`] starts a
/// run. `out` comes from [`open_output`], which made the hold file and the identity beside it.
/// The held pipe and the spawn happen under [`SPAWNING`], so neither this child nor a run of the
/// runner inherits the other's held pipe. The caller reaps the child. An error means no child is
/// left: std reaps a child whose exec failed before it reports the error.
pub(super) fn spawn_logged(mut cmd: Command, out: File, path: &Path) -> Result<Logged, String> {
    let hold = hold_for_child(path)?;
    let spawning = SPAWNING.lock().unwrap_or_else(PoisonError::into_inner);
    let HeldPipe { read, write } = match HeldPipe::new() {
        Ok(held) => held,
        Err(e) => return Err(format!("cannot make the held pipe: {e}")),
    };
    let err_out = out
        .try_clone()
        .map_err(|e| format!("cannot copy the output file: {e}"))?;
    let output =
        HeldOutput::lock(path, &out).map_err(|e| format!("cannot lock the output file: {e}"))?;
    own_session(&mut cmd);
    hold_in_child(&mut cmd, write.as_fd());
    hold_in_child(&mut cmd, hold.as_fd());
    cmd.stdin(Stdio::null()).stdout(out).stderr(err_out);
    let (ended, held_end) = mpsc::channel();
    let watch = spawn_held_watch(read, ended)
        .map_err(|e| format!("cannot start the held-pipe watch: {e}"))?;
    let spawned = cmd.spawn();
    // The command goes before our write end and our hold file, so only the child's copies of
    // the output file, the write end and the hold file remain.
    drop(cmd);
    drop(write);
    drop(hold);
    drop(spawning);
    match spawned {
        Ok(child) => Ok(Logged {
            child,
            watch,
            held_end,
            output,
        }),
        Err(e) => {
            if matches!(
                held_end.recv_timeout(WATCH_BOUND),
                Ok(_) | Err(mpsc::RecvTimeoutError::Disconnected)
            ) {
                let _ = watch.join();
            }
            Err(format!("spawn-error: {e}"))
        }
    }
}

/// Refuses a program that is not an absolute path to an executable regular file, as a start
/// whose spawn was not attempted. It only reads.
fn check_program(program: &Path) -> Result<(), StartError> {
    let refused = |why: String| {
        let program = program.display();
        StartError::SpawnNotAttempted(format!("{NOT_STARTED}: the program {program} {why}"))
    };
    if !program.is_absolute() {
        return Err(refused("is not an absolute path".into()));
    }
    let meta = fs::metadata(program).map_err(|e| refused(format!("cannot be read: {e}")))?;
    if !meta.is_file() || meta.permissions().mode() & 0o111 == 0 {
        return Err(refused("is not an executable file".into()));
    }
    Ok(())
}

/// Refuses a working directory that is not a folder, as a start whose spawn was not attempted.
/// It only reads.
fn check_cwd(cwd: &Path) -> Result<(), StartError> {
    let why = match fs::metadata(cwd) {
        Ok(meta) if meta.is_dir() => return Ok(()),
        Ok(_) => "is not a folder".to_string(),
        Err(e) => format!("cannot be read: {e}"),
    };
    let cwd = cwd.display();
    Err(StartError::SpawnNotAttempted(format!(
        "{NOT_STARTED}: the working directory {cwd} {why}"
    )))
}

/// Reads the held pipe until end of file, which `ended` then hears, or until a read error, which
/// `ended` hears instead. Nothing of ours writes to the pipe; a byte a process wrote anyway is
/// dropped.
fn spawn_held_watch(
    mut pipe: io::PipeReader,
    ended: mpsc::Sender<io::Result<()>>,
) -> io::Result<JoinHandle<()>> {
    thread::Builder::new()
        .name("hq-command-held".into())
        .spawn(move || {
            let mut buf = [0u8; 512];
            loop {
                match pipe.read(&mut buf) {
                    Ok(0) => {
                        let _ = ended.send(Ok(()));
                        return;
                    }
                    Ok(_) => {}
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    // No end of file is claimed, so the run keeps its slot.
                    Err(e) => {
                        let _ = ended.send(Err(e));
                        return;
                    }
                }
            }
        })
}

/// A live run as a cancel reaches it: its owner's kqueue, its decision, and the flag an accepted
/// cancel sets.
#[derive(Clone)]
struct Live {
    kq: Arc<Kqueue>,
    decision: Arc<Decision>,
    stop_run: Arc<AtomicBool>,
    /// A [`Boundary::Run`] run's operator asks to stop a process the token alone found.
    asks: Option<PidAsks>,
    /// A [`Boundary::Run`] run's flag the service sets at `leftover_stop_secs`.
    leftovers: Option<Arc<AtomicBool>>,
}

#[derive(Debug, Default)]
struct Seen {
    exit: bool,
    signals: u32,
    kills: u32,
    /// When the owner sends the run's SIGKILL, and for whom; set once, after the run's SIGTERM.
    kill_at: Option<(Instant, KillCause)>,
    /// The owner tried the run's SIGKILL, sent or not, so it never tries again.
    kill_tried: bool,
    /// The moment right after the run's group got its SIGTERM, and its SIGKILL: a whole run's
    /// member read in the group before it had that signal ([`RunWide::group_signalled`]).
    termed_at: Option<Instant>,
    killed_at: Option<Instant>,
    /// Set once an operator's `stop-run` was accepted ([`Runner::cancel`]), so an owner that
    /// polls, or one whose post of that cancel was lost, tells it from a decision the output bound
    /// or the run limit made itself.
    stop_run: Arc<AtomicBool>,
    /// [`prove_leader`] read a cancel's event while it drained the kqueue, so the owner's wait
    /// loop takes it next, as if it had read the event itself.
    cancel_heard: bool,
}

/// What an owner came to.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Ended {
    end: Final,
    /// Why the run's own evidence keeps the slot, whether or not a cancel won; `None` only for a
    /// run reaped with an empty group and a closed held pipe.
    held: Option<HeldReason>,
    /// The held-pipe watch has stopped, at end of file or on a read error, so it can be joined.
    reader_done: bool,
    /// The held-pipe watch read no error, so the pipe's read end can still show its end of file.
    pipe_readable: bool,
    signals: u32,
    kills: u32,
    /// A [`Boundary::Run`] run's stop sent one of its stragglers a SIGKILL.
    stragglers_killed: bool,
    /// The output bound stopped the run: it sent the run's one SIGTERM, or, after the leader's
    /// reap, decided the run cancelled and stopped its stragglers.
    bounded: bool,
    /// The run limit stopped the run, as the output bound does.
    limited: bool,
    /// After the leader's reap the service's `leftover_stop_secs` stop reached the run: the
    /// tracked processes it was sent to.
    leftovers: Option<Vec<i32>>,
    /// The signal that ended the reaped leader; `None` for an exit or no reap.
    #[cfg(test)]
    signal: Option<i32>,
}

/// How long an owner waits for the group after the reap, its run's output bound, its run limit
/// (`None` for none), the grace before a SIGKILL, the call that sends that SIGKILL, how soon a
/// SIGTERM of the bound or the limit that a later try may still send is tried again, how many
/// tries that read nothing of the process table each of them gets at that pace, and how soon it is
/// tried again past them.
#[derive(Debug, Clone, Copy)]
struct Limits {
    group: Duration,
    output: OutputBound,
    run: Option<Duration>,
    grace: Duration,
    kill: SendKill,
    retry: Duration,
    tries: u32,
    unenforced_retry: Duration,
}

/// What an owner thread takes; held aside so a failed thread spawn can still run it in place.
struct OwnerTask {
    id: RunId,
    sys: RealSys,
    watch: Watch,
    report: Box<dyn RunReport>,
    output_end: mpsc::Receiver<io::Result<()>>,
    reader: JoinHandle<()>,
    /// The runner's own read end of the held pipe, handed to the service at a `no-eof` end.
    held_read: Option<OwnedFd>,
    output: HeldOutput,
    limits: Limits,
    /// Reads who holds the run's output at a `no-eof` end.
    read_holders: ReadHolders,
    /// The whole-run evidence of a [`Boundary::Run`] run whose leader was proven.
    run_wide: Option<RunWide>,
    live: Arc<Mutex<HashMap<RunId, Live>>>,
    /// The run's [`Live::stop_run`].
    stop_run: Arc<AtomicBool>,
    detached: Arc<AtomicUsize>,
    unproven: Arc<AtomicUsize>,
    signals: Arc<AtomicUsize>,
    kills: Arc<AtomicUsize>,
    #[cfg(test)]
    ended_by: Arc<Mutex<Vec<Option<i32>>>>,
}

impl OwnerTask {
    fn run(mut self) {
        let noted = Cell::new(None);
        let report = &self.report;
        let max = self.limits.output.max;
        let limit = self.limits.run.unwrap_or_default();
        let mut heard = |note: Note| tell(&**report, max, limit, &noted, note);
        let caught = panic::catch_unwind(AssertUnwindSafe(|| {
            own_in(
                &mut self.sys,
                &self.watch,
                &self.output_end,
                &self.output,
                self.limits,
                &self.stop_run,
                &mut heard,
                self.run_wide.as_mut(),
            )
        }));
        let ended = match caught {
            Ok(ended) => ended,
            // Still through the decision, so a cancel accepted before the panic ends cancelled.
            Err(_) => Ended {
                end: if self.sys.decision().settle() {
                    Final::Cancelled(noted.get())
                } else {
                    Final::FailedHeld(HeldReason::OwnerFailed)
                },
                held: Some(HeldReason::OwnerFailed),
                reader_done: false,
                pipe_readable: false,
                signals: 0,
                kills: 0,
                stragglers_killed: false,
                bounded: false,
                limited: false,
                leftovers: None,
                #[cfg(test)]
                signal: None,
            },
        };
        #[cfg(test)]
        self.ended_by
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(ended.signal);
        if ended.reader_done || self.reader.is_finished() {
            let _ = self.reader.join();
        } else {
            // The held pipe is still open somewhere, so its watch cannot end; it is counted
            // instead.
            self.detached.fetch_add(1, Ordering::SeqCst);
        }
        if ended.held.is_some() {
            self.unproven.fetch_add(1, Ordering::SeqCst);
        }
        // One bounded reading, before the end, with no lock of the service held.
        if ended.held == Some(HeldReason::NoEof) {
            let reading = self
                .output
                .still_named()
                .and_then(|()| (self.read_holders)(&self.output.path, self.sys.own_pid()));
            self.report.holders_read(reading);
        }
        self.signals
            .fetch_add(ended.signals as usize, Ordering::SeqCst);
        self.kills.fetch_add(ended.kills as usize, Ordering::SeqCst);
        self.live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
        // Before the end, so no reading of the kept claim finds it without its pipe. A read end
        // that cannot be made non-blocking is dropped: only the attested form frees the claim.
        if ended.held == Some(HeldReason::NoEof)
            && ended.pipe_readable
            && let Some(read) = self.held_read.take()
            && let Ok(pipe) = KeptPipe::new(read)
        {
            self.report.keep_held_pipe(pipe);
        }
        let killed = ended.kills > 0 || ended.stragglers_killed;
        match (ended.end, ended.leftovers) {
            (Final::Cancelled(code), _) if ended.bounded => {
                self.report.finish_output_stopped(code, ended.held, killed);
            }
            (Final::Cancelled(code), _) if ended.limited => {
                self.report.finish_run_limited(code, ended.held, killed);
            }
            // A cancel, the bound or the limit that decided the run keeps its own end.
            (end @ (Final::Released(_) | Final::ExitHeld(..)), Some(pids)) => {
                self.report.finish_leftovers_stopped(end, ended.held, &pids);
            }
            (end, _) => self.report.finish(end, ended.held),
        }
    }
}

/// Passes what the owner heard to the run's report: the reap's exit code goes to `noted`, every
/// other note to its report method, with the output bound `max` and the run limit `limit`.
fn tell(report: &dyn RunReport, max: u64, limit: Duration, noted: &Cell<Option<i32>>, note: Note) {
    match note {
        Note::Reaped(code) => noted.set(code),
        Note::OutputPassed(size, signal) => {
            report.output_passed(size, max, signal == Signal::Sent, signal.errno());
        }
        Note::RunLimit { signal, earlier } => {
            report.run_limit_passed(limit, signal == Signal::Sent, earlier, signal.errno());
        }
        Note::Kill(cause, tried) => report.killed(cause, tried.map_err(Signal::withheld)),
        Note::Unenforced(stop, tries) => report.unenforced(stop, tries),
        Note::Settling(view) => report.settling(view),
    }
}

/// What an owner hears besides the end: the reap's exit code, the output bound's act with its
/// size, the run limit's act, and the try at the run's SIGKILL, each at most once per run; each
/// stop that reached its cap of unread tries with that count, at most once per stop; and, for a
/// [`Boundary::Run`] run after its leader's reap, what still keeps its slot, each time that
/// changes.
enum Note {
    Reaped(Option<i32>),
    OutputPassed(u64, Signal),
    RunLimit {
        signal: Signal,
        /// The run already had its one SIGTERM from another cause.
        earlier: bool,
    },
    Kill(KillCause, Result<KillProof, Signal>),
    Unenforced(Unenforced, u32),
    Settling(Settling),
}

impl Note {
    /// Whether a later try of the bound or the limit has news in this: anything but another try
    /// that could not read the process table, or, for the limit, the run's SIGTERM found sent by
    /// another cause since its first try.
    fn told_again(&self) -> bool {
        match self {
            Note::OutputPassed(_, signal)
            | Note::RunLimit {
                signal,
                earlier: false,
            } => *signal != Signal::Unread,
            Note::RunLimit { earlier: true, .. } | Note::Unenforced(..) => true,
            Note::Reaped(_) | Note::Kill(..) | Note::Settling(_) => false,
        }
    }
}

/// `note` as a try of the bound or the limit hears it: all of a first try, and of a later try
/// (`again`) only its news ([`Note::told_again`]), so the audit says each try's news once.
fn heard_by(again: bool, note: &mut dyn FnMut(Note)) -> impl FnMut(Note) {
    move |heard: Note| {
        if !again || heard.told_again() {
            note(heard);
        }
    }
}

/// What one try of the output bound's act or the run limit's act came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    /// It sent the run's one SIGTERM and decided the run cancelled.
    Stopped,
    /// Nothing was sent, by it or before it, and a later try may prove the run: it is tried again.
    Again,
    /// It is over: it stopped nothing, and no later try would change that.
    Over,
}

/// An owner's timed acts: the next read of the output's size (`None` once the bound has acted),
/// the run limit (`None` when there is none or once it has acted), whether each was tried, how
/// many tries of each read nothing of the process table, and what the bound and the limit did. A
/// try that may still send its SIGTERM sets its time again.
#[derive(Debug)]
struct Due {
    next_read: Option<Instant>,
    term_at: Option<Instant>,
    bound_tried: bool,
    limit_tried: bool,
    bound_unread: u32,
    limit_unread: u32,
    bounded: bool,
    limited: bool,
}

impl Due {
    fn new(limits: Limits, from: Instant) -> Self {
        Self {
            next_read: from.checked_add(limits.output.poll),
            term_at: limits.run.and_then(|max| from.checked_add(max)),
            bound_tried: false,
            limit_tried: false,
            bound_unread: 0,
            limit_unread: 0,
            bounded: false,
            limited: false,
        }
    }

    /// How long the owner may wait for an event before its next timed act; `None` blocks. After
    /// the run's SIGTERM, with no SIGKILL armed or tried, it looks again every [`OUTPUT_POLL`], so
    /// an operator's stop whose post to it failed still arms its SIGKILL ([`accept_cancel`]).
    fn wait(&self, seen: &Seen) -> Option<Duration> {
        let kill_at = seen.kill_at.map(|(at, _)| at);
        let look = Instant::now()
            .checked_add(OUTPUT_POLL)
            .filter(|_| seen.signals > 0 && kill_at.is_none() && !seen.kill_tried);
        let next = [self.next_read, self.term_at, kill_at, look]
            .into_iter()
            .flatten()
            .min()?;
        Some(next.saturating_duration_since(Instant::now()))
    }
}

/// Owns one run from its spawn to its end: waits for the exit, reads the output's size every
/// `limits.output.poll`, signals the group with one SIGTERM at most, for an accepted cancel, the
/// output bound or the run limit, and with one SIGKILL at most after the grace, for an accepted
/// cancel or the run limit; reaps, waits for the group to empty and for no process to hold the
/// output, and says how the run ends.
/// `stop_run` is the run's [`Live::stop_run`]. `note` hears the exit code as soon as the reap
/// gives it, so an owner that panics after still reports it, and the bound's act, the limit's act
/// and the SIGKILL's try. This is a [`Boundary::Group`] run's owner.
#[cfg(test)]
fn own(
    sys: &mut dyn Sys,
    w: &Watch,
    output_end: &mpsc::Receiver<io::Result<()>>,
    output: &HeldOutput,
    limits: Limits,
    stop_run: &Arc<AtomicBool>,
    note: &mut dyn FnMut(Note),
) -> Ended {
    own_in(sys, w, output_end, output, limits, stop_run, note, None)
}

/// `own` for either boundary: with `run`, the whole-run evidence of a [`Boundary::Run`] run,
/// the owner also wakes every [`GROUP_POLL`] while the run lives to grow the tracked set and to
/// stop its stragglers, and after the reap it waits for the whole run ([`settle_run`]). With
/// none it does exactly what a cargo run's owner does.
#[allow(clippy::too_many_arguments)]
fn own_in(
    sys: &mut dyn Sys,
    w: &Watch,
    output_end: &mpsc::Receiver<io::Result<()>>,
    output: &HeldOutput,
    limits: Limits,
    stop_run: &Arc<AtomicBool>,
    note: &mut dyn FnMut(Note),
    mut run: Option<&mut RunWide>,
) -> Ended {
    let mut seen = Seen {
        stop_run: Arc::clone(stop_run),
        ..Seen::default()
    };
    let mut uncertain = false;
    match w.watch {
        Ok(()) => {}
        Err(libc::ESRCH) => seen.exit = true,
        Err(_) => uncertain = true,
    }
    let mut due = Due::new(limits, Instant::now());
    while !seen.exit && !uncertain {
        let event = if std::mem::take(&mut seen.cancel_heard) {
            Ok(Some(Event::Cancel))
        } else {
            let wait = due.wait(&seen);
            // A whole-run scan needs a look every poll; a cargo run's wait stays as it is.
            let wait = if run.is_some() {
                Some(wait.map_or(GROUP_POLL, |left| left.min(GROUP_POLL)))
            } else {
                wait
            };
            sys.next_event(wait)
        };
        if event.is_ok()
            && !matches!(event, Ok(Some(Event::Exit)))
            && let Some(run) = run.as_deref_mut()
        {
            let _ = run.scan(sys, false);
        }
        let signals_before = (seen.signals, seen.kills);
        match event {
            Ok(Some(Event::Exit)) => seen.exit = true,
            // Signalled only for a cancel the decision accepted, never for the event alone.
            Ok(Some(Event::Cancel)) => {
                if sys.decision().cancelled() {
                    signal_for_cancel(sys, w, &mut seen, limits.grace);
                }
            }
            Ok(Some(Event::Eof) | None) => {}
            Err(_) => uncertain = true,
        }
        if !seen.exit && !uncertain {
            act_when_due(sys, w, &mut seen, output, limits, &mut due, note);
            if let Some(run) = run.as_deref_mut() {
                watch_run(
                    sys,
                    run,
                    &seen,
                    &due,
                    output,
                    limits,
                    signals_before != (seen.signals, seen.kills),
                );
            }
        }
    }
    // A wait the kqueue cannot tell polls for the exit, so the bound, the limit and a cancel
    // still act.
    let waited = if uncertain {
        poll_exit(
            sys,
            w,
            &mut seen,
            output,
            limits,
            &mut due,
            note,
            run.as_deref_mut(),
        )
    } else {
        sys.reap(w.pid)
    };
    // From here on nothing is signalled: once reaped, the pid may be reused.
    let code = waited.ok().and_then(exit_code);
    note(Note::Reaped(code));
    let pgid = match w.identity {
        Identity::Proven(info) if waited.is_ok() => Some(info.pgid),
        Identity::Proven(_) | Identity::Mismatch | Identity::Unreadable => None,
    };
    let settled = match (run, pgid) {
        (Some(run), Some(pgid)) => {
            let at = Watched {
                seen: &seen,
                due: &due,
            };
            settle_run(sys, pgid, output_end, output, limits, run, at, &mut *note)
        }
        _ => settle(sys, pgid, output_end, output, limits.group),
    };
    let completed = completion(
        w,
        waited.is_ok(),
        code,
        uncertain,
        settled.eof,
        settled.group_empty,
    );
    // Taken after all the evidence, so a cancel accepted at any moment before decides the end.
    let end = if sys.decision().settle() {
        Final::Cancelled(code)
    } else {
        completed.clone()
    };
    Ended {
        end,
        held: completed.held(),
        reader_done: settled.reader_done,
        pipe_readable: settled.readable,
        signals: seen.signals,
        kills: seen.kills,
        stragglers_killed: settled.stragglers_killed,
        bounded: due.bounded || settled.bounded,
        limited: due.limited || settled.limited,
        leftovers: settled.leftovers,
        #[cfg(test)]
        signal: match waited {
            Ok(Wait::NotExited { signal, .. }) => signal,
            Ok(Wait::Exited(_)) | Err(_) => None,
        },
    }
}

/// Waits for the exit when the kqueue cannot tell it: a reap that does not wait, every
/// [`GROUP_POLL`], the one SIGTERM for a cancel the decision accepted, and the timed acts of
/// `due` on their schedule. A decision the bound or the limit made itself is not a cancel's; an
/// operator's `stop-run` accepted after it is ([`Seen::stop_run`]), and gets its SIGKILL armed.
/// Only this poll reaps, so the pid stays the run's while a signal's checks run, and once it has
/// reaped, or its reap failed, the run counts as exited, so nothing after it signals. The reap's
/// result.
#[allow(clippy::too_many_arguments)]
fn poll_exit(
    sys: &mut dyn Sys,
    w: &Watch,
    seen: &mut Seen,
    output: &HeldOutput,
    limits: Limits,
    due: &mut Due,
    note: &mut dyn FnMut(Note),
    mut run: Option<&mut RunWide>,
) -> Result<Wait, i32> {
    let mut cancel_tried = false;
    loop {
        if let Some(reaped) = sys.try_reap(w.pid).transpose() {
            seen.exit = true;
            return reaped;
        }
        if let Some(run) = run.as_deref_mut() {
            let _ = run.scan(sys, false);
        }
        let signals_before = (seen.signals, seen.kills);
        let operator = seen.stop_run.load(Ordering::SeqCst);
        if !cancel_tried
            && (operator || (!due.bounded && !due.limited))
            && sys.decision().cancelled()
        {
            cancel_tried = true;
            signal_for_cancel(sys, w, seen, limits.grace);
        }
        act_when_due(sys, w, seen, output, limits, due, note);
        if let Some(run) = run.as_deref_mut() {
            watch_run(
                sys,
                run,
                seen,
                due,
                output,
                limits,
                signals_before != (seen.signals, seen.kills),
            );
        }
        thread::sleep(GROUP_POLL);
    }
}

/// The owner of a [`Boundary::Run`] scans before signalling so it can track children while their
/// leader lives. After a group signal, `watch_run` scans again to check which children are still
/// in the group. Once the run is stopping, each straggler gets its own SIGTERM, and its SIGKILL after the grace when a
/// SIGKILL of the run is armed or was tried, an operator's stop was accepted, or the run limit
/// passed. A run is being stopped once its group had its SIGTERM, a cancel was accepted, or the
/// output bound or the run limit acted, so its stragglers are stopped even when the group's
/// SIGTERM could not be sent. An operator's attested asks are taken here too. A reading that fails
/// here only waits for the next look: the release reads again.
fn watch_run(
    sys: &mut dyn Sys,
    run: &mut RunWide,
    seen: &Seen,
    due: &Due,
    output: &HeldOutput,
    limits: Limits,
    group_just_signalled: bool,
) {
    // The pre-signal scan keeps ancestry; the post-signal scan checks which members left the group.
    if group_just_signalled {
        let _ = run.scan(sys, false);
    }
    run.group_signalled(seen.termed_at, seen.killed_at);
    let now = Instant::now();
    let limit = due.limited || due.limit_tried;
    let stop = Stop {
        active: seen.signals > 0 || sys.decision().cancelled() || due.bound_tried || limit,
        kill: seen.kill_at.is_some()
            || seen.kill_tried
            || seen.stop_run.load(Ordering::SeqCst)
            || limit,
        grace: limits.grace,
    };
    let mut say = |line: String| {
        let _ = output.append(&line);
    };
    run.stop(sys, stop, now, &mut say);
    run.stop_asked(sys, &mut say);
}

/// Takes each of the owner's timed acts that is due, in order: the output's size read against the
/// bound, the run limit, and the SIGKILL after the grace. A try of the bound or the limit that may
/// still send its SIGTERM is due again `limits.retry` later, and past `limits.tries` tries that
/// read nothing of the process table `limits.unenforced_retry` later, until the run ends
/// ([`try_again`]). After the run's SIGTERM, an operator's stop accepted since arms its SIGKILL
/// here too, so one whose post to this owner failed is not lost. It is called only before the reap.
fn act_when_due(
    sys: &mut dyn Sys,
    w: &Watch,
    seen: &mut Seen,
    output: &HeldOutput,
    limits: Limits,
    due: &mut Due,
    note: &mut dyn FnMut(Note),
) {
    let now = Instant::now();
    if due.next_read.is_some_and(|at| now >= at) {
        due.next_read = now.checked_add(limits.output.poll);
        if let Some(size) = output.size()
            && size > limits.output.max
        {
            let act = {
                let mut heard = heard_by(due.bound_tried, note);
                stop_at_output_bound(sys, w, seen, output, limits, size, &mut heard)
            };
            due.bound_tried = true;
            due.bounded |= act == Act::Stopped;
            due.next_read = if act == Act::Again {
                let unread = &mut due.bound_unread;
                now.checked_add(try_again(
                    unread,
                    limits,
                    output,
                    Unenforced::OutputBound,
                    note,
                ))
            } else {
                None
            };
        }
    }
    if !seen.exit && due.term_at.is_some_and(|at| now >= at) {
        let act = {
            let mut heard = heard_by(due.limit_tried, note);
            stop_at_run_limit(sys, w, seen, limits.grace, &mut heard)
        };
        due.limit_tried = true;
        due.limited |= act == Act::Stopped;
        due.term_at = if act == Act::Again {
            let unread = &mut due.limit_unread;
            now.checked_add(try_again(
                unread,
                limits,
                output,
                Unenforced::RunLimit,
                note,
            ))
        } else {
            None
        };
    }
    if seen.signals > 0 && !seen.exit && seen.stop_run.load(Ordering::SeqCst) {
        arm_kill(seen, KillCause::StopRun, limits.grace);
    }
    if let Some((at, cause)) = seen.kill_at
        && !seen.exit
        && now >= at
    {
        seen.kill_at = None;
        seen.kill_tried = true;
        match kill_group(sys, w, seen, limits.kill) {
            // The run ended by itself in the grace: nothing was sent, and nothing is said.
            Err(Signal::Exited) => {}
            tried => note(Note::Kill(cause, tried)),
        }
    }
}

/// Counts one more try of `stop` that read nothing of the process table, in `unread`, and says
/// how soon the next try is due: `limits.retry` below `limits.tries` such tries,
/// `limits.unenforced_retry` from the cap on, for as long as the run lives. At the cap it appends
/// [`unenforced_line`] to the run's output and `note` hears [`Note::Unenforced`], once each.
fn try_again(
    unread: &mut u32,
    limits: Limits,
    output: &HeldOutput,
    stop: Unenforced,
    note: &mut dyn FnMut(Note),
) -> Duration {
    *unread = unread.saturating_add(1);
    match (*unread).cmp(&limits.tries) {
        std::cmp::Ordering::Less => limits.retry,
        std::cmp::Ordering::Equal => {
            // The run goes on either way; a line that cannot be written leaves the file.
            let _ = output.append(&unenforced_line(stop, limits.unenforced_retry));
            note(Note::Unenforced(stop, *unread));
            limits.unenforced_retry
        }
        std::cmp::Ordering::Greater => limits.unenforced_retry,
    }
}

/// One try of the output bound's act, once the file's `size` passed `limits.output.max`: the
/// run's one SIGTERM under the checks a cancel uses, and only for a recorded run; then the run is
/// decided cancelled and its file gets the last line. A run the checks do not prove gets nothing
/// and runs on. A cancel accepted first keeps its own end, and the SIGTERM sent here is that
/// cancel's, so its SIGKILL is armed. `note` hears the act, unless a cancel won or the run had
/// already exited. [`Act::Again`] when the checks could not read the run now, so a later try may
/// send it.
fn stop_at_output_bound(
    sys: &mut dyn Sys,
    w: &Watch,
    seen: &mut Seen,
    output: &HeldOutput,
    limits: Limits,
    size: u64,
    note: &mut dyn FnMut(Note),
) -> Act {
    if seen.signals > 0 {
        return Act::Over;
    }
    if sys.decision().cancelled() {
        signal_for_cancel(sys, w, seen, limits.grace);
        return Act::Over;
    }
    let signal = if w.recorded {
        signal_group(sys, w, seen)
    } else {
        Signal::Refused
    };
    match signal {
        // The run ended by itself: there is nothing to stop.
        Signal::Exited => return Act::Over,
        Signal::Sent => {
            // A cancel accepted since the check above keeps its own end.
            if !sys.decision().cancel_if_open() {
                arm_kill(seen, KillCause::StopRun, limits.grace);
                return Act::Over;
            }
            // The run is stopped either way; a line that cannot be written leaves the file.
            let _ = output.append(&bound_line(limits.output.max));
        }
        Signal::Refused | Signal::Unread | Signal::KillFailed(_) => {}
    }
    note(Note::OutputPassed(size, signal));
    act_of(signal)
}

/// What a try of the bound or the limit came to, from the SIGTERM it tried when nothing had
/// signalled the run before.
fn act_of(signal: Signal) -> Act {
    match signal {
        Signal::Sent => Act::Stopped,
        Signal::Unread => Act::Again,
        Signal::Exited | Signal::Refused | Signal::KillFailed(_) => Act::Over,
    }
}

/// One try of the run limit's act: the run's one SIGTERM under the checks a cancel uses, and only
/// for a recorded run; then the run is decided cancelled and its SIGKILL armed after `grace`. A
/// run that already had its SIGTERM, from the output bound or a cancel, gets no second one, but its
/// SIGKILL is armed now if nothing armed it. A run the checks do not prove gets nothing and runs on. A
/// cancel accepted first keeps its own end, and the SIGTERM sent here is that cancel's. `note`
/// hears the act, unless a cancel won or the run had already exited. [`Act::Again`] when the
/// checks could not read the run now, so a later try may send it.
fn stop_at_run_limit(
    sys: &mut dyn Sys,
    w: &Watch,
    seen: &mut Seen,
    grace: Duration,
    note: &mut dyn FnMut(Note),
) -> Act {
    if seen.signals > 0 {
        arm_kill(seen, KillCause::RunLimit, grace);
        note(Note::RunLimit {
            signal: Signal::Refused,
            earlier: true,
        });
        return Act::Over;
    }
    if sys.decision().cancelled() {
        signal_for_cancel(sys, w, seen, grace);
        return Act::Over;
    }
    let signal = if w.recorded {
        signal_group(sys, w, seen)
    } else {
        Signal::Refused
    };
    match signal {
        Signal::Exited => return Act::Over,
        Signal::Sent => {
            if !sys.decision().cancel_if_open() {
                arm_kill(seen, KillCause::StopRun, grace);
                return Act::Over;
            }
            arm_kill(seen, KillCause::RunLimit, grace);
        }
        Signal::Refused | Signal::Unread | Signal::KillFailed(_) => {}
    }
    note(Note::RunLimit {
        signal,
        earlier: false,
    });
    act_of(signal)
}

/// An accepted cancel's act: the run's one SIGTERM under its checks, and its SIGKILL armed after
/// `grace` once that SIGTERM was sent, by this cancel or, earlier, by the output bound or the run
/// limit. A cancel never needs the run limit for its SIGKILL.
fn signal_for_cancel(sys: &mut dyn Sys, w: &Watch, seen: &mut Seen, grace: Duration) {
    let signal = signal_group(sys, w, seen);
    if signal == Signal::Sent || (signal == Signal::Refused && seen.signals > 0) {
        arm_kill(seen, KillCause::StopRun, grace);
    }
}

/// Sets the run's SIGKILL for `cause` at `grace` from now, unless one is set or was sent.
fn arm_kill(seen: &mut Seen, cause: KillCause, grace: Duration) {
    if seen.kill_at.is_some() || seen.kill_tried || seen.exit {
        return;
    }
    seen.kill_at = Instant::now().checked_add(grace).map(|at| (at, cause));
}

/// The exit code a reap gives: the program's own, or 128 plus the signal that killed it, as a
/// shell reports it; `None` for any other status.
fn exit_code(wait: Wait) -> Option<i32> {
    match wait {
        Wait::Exited(code) => Some(code),
        Wait::NotExited {
            signal: Some(signal),
            ..
        } => Some(128 + signal),
        Wait::NotExited { signal: None, .. } => None,
    }
}

/// What [`settle`] found when it returned.
struct Settled {
    /// No process holds the output: the held pipe reached end of file and the output's lock is
    /// free.
    eof: bool,
    /// The held-pipe watch has stopped, at end of file or on a read error.
    reader_done: bool,
    /// The last listing of the group read empty.
    group_empty: bool,
    /// The held-pipe watch read no error.
    readable: bool,
    /// After the leader's reap, the output passed its bound and that decided the run cancelled.
    bounded: bool,
    /// After the leader's reap, the run limit passed and that decided the run cancelled.
    limited: bool,
    /// A straggler got a SIGKILL.
    stragglers_killed: bool,
    /// The service's `leftover_stop_secs` stop reached the run after the reap: the tracked
    /// processes it was sent to.
    leftovers: Option<Vec<i32>>,
}

/// Waits up to `bound` for no process to hold the output: the held pipe's end of file, then the
/// output's lock free. When `pgid` is known it also waits for a listing of the group that reads
/// empty, reading the group every [`GROUP_POLL`]. It sends no signal.
fn settle(
    sys: &mut dyn Sys,
    pgid: Option<i32>,
    output_end: &mpsc::Receiver<io::Result<()>>,
    output: &HeldOutput,
    bound: Duration,
) -> Settled {
    let deadline = Instant::now() + bound;
    let mut closed = false;
    let mut reading = true;
    loop {
        if reading && !closed {
            let left = deadline.saturating_duration_since(Instant::now());
            match output_end.recv_timeout(left.min(GROUP_POLL)) {
                Ok(Ok(_)) => closed = true,
                Ok(Err(_)) | Err(mpsc::RecvTimeoutError::Disconnected) => reading = false,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        let eof = closed && output.is_free();
        let empty = pgid.is_some_and(|pgid| group_empty(sys, pgid) == Some(true));
        if eof && (empty || pgid.is_none()) {
            return Settled {
                eof,
                reader_done: true,
                group_empty: empty,
                readable: reading,
                bounded: false,
                limited: false,
                stragglers_killed: false,
                leftovers: None,
            };
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Settled {
                eof,
                reader_done: closed || !reading,
                group_empty: empty,
                readable: reading,
                bounded: false,
                limited: false,
                stragglers_killed: false,
                leftovers: None,
            };
        }
        if closed || !reading {
            thread::sleep(left.min(GROUP_POLL));
        }
    }
}

/// What a [`Boundary::Run`] run's owner knew of its stop at the reap: the run's signals and
/// SIGKILL, and its timed acts.
struct Watched<'a> {
    seen: &'a Seen,
    due: &'a Due,
}

/// [`settle`] for a [`Boundary::Run`] run whose reaped leader led group `pgid`: it returns only
/// once the held pipe reached end of file, the output's lock is free, the group lists empty, and
/// the whole run reads empty ([`RunWide::look`]), so its `group_empty` is the whole run's. A
/// held pipe whose watch failed cannot show its end of file again, so once the rest reads empty
/// it returns with no end of file, and the run ends held (`no-eof`). A reading that fails keeps
/// it waiting: unsure means held. It has no bound: at `limits.group` the run's output gets one
/// line that says what still keeps the slot, and the slot stays held until that ends. The token
/// is swept only once the group lists empty and no process holds the output, so the last sweep
/// comes right before the release.
///
/// The run's stragglers are stopped here too: once the run had its SIGTERM, a cancel was
/// accepted, the output bound or the run limit acted, or either passes here, each straggler gets
/// its one SIGTERM, and its SIGKILL after `limits.grace` when an operator's stop or the run limit
/// asked for one. The output's size is still read every `limits.output.poll`: a straggler that
/// writes past the bound stops the run as the bound does before the reap, and a run limit that
/// passes here does the same; when that decides the run cancelled, `note` hears the act and the
/// run ends with the bound's or the limit's reason. An operator's attested asks are taken here
/// too. `note` hears what still keeps the slot each time that changes ([`Note::Settling`]).
///
/// The service's `leftover_stop_secs` stop ([`Runner::stop_leftovers`]) stops the
/// stragglers the same way, with a SIGKILL after the grace, and leaves the run's decision alone:
/// the tracked processes it reached first are returned, so the run keeps its program's own exit
/// and its reason names them.
#[allow(clippy::too_many_arguments)]
fn settle_run(
    sys: &mut dyn Sys,
    pgid: i32,
    output_end: &mpsc::Receiver<io::Result<()>>,
    output: &HeldOutput,
    limits: Limits,
    run: &mut RunWide,
    at: Watched<'_>,
    note: &mut dyn FnMut(Note),
) -> Settled {
    let reaped_at = unix_secs();
    let tell_at = Instant::now().checked_add(limits.group);
    let mut told = false;
    let mut closed = false;
    let mut reading = true;
    let mut next_read = Some(Instant::now());
    let (mut bound_passed, mut bounded) = (false, false);
    // The output's size when the bound passed here, and whether it grew past that since.
    let (mut bound_size, mut bound_grows): (Option<u64>, bool) = (None, false);
    let (mut limit_heard, mut limited) = (false, false);
    let mut shown: Option<Settling> = None;
    let mut leftovers: Option<Vec<i32>> = None;
    loop {
        if reading && !closed {
            match output_end.try_recv() {
                Ok(Ok(())) => closed = true,
                Ok(Err(_)) | Err(mpsc::TryRecvError::Disconnected) => reading = false,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let now = Instant::now();
        let eof = closed && output.is_free();
        let output_done = eof || !reading;
        let group = group_empty(sys, pgid);
        let look = run.look(sys, group == Some(true) && output_done, now);
        // The group's signals sent before the reap, noted here too when no look came between.
        run.group_signalled(at.seen.termed_at, at.seen.killed_at);
        if group == Some(true) && look == Look::Empty && output_done {
            return Settled {
                eof,
                reader_done: true,
                group_empty: true,
                readable: reading,
                bounded,
                limited,
                stragglers_killed: run.kills > 0,
                leftovers,
            };
        }
        let decided_before = at.seen.signals > 0 || at.due.bounded || at.due.limited;
        if !bound_grows && next_read.is_some_and(|due| now >= due) {
            next_read = now.checked_add(limits.output.poll);
            let size = output.size();
            if let (Some(at), Some(size)) = (bound_size, size)
                && size > at
            {
                bound_grows = true;
            }
            if let Some(size) = size
                && !bound_passed
                && size > limits.output.max
            {
                bound_passed = true;
                if !decided_before && sys.decision().cancel_if_open() {
                    bounded = true;
                    // The run is stopped either way; a line that cannot be written leaves the file.
                    let _ = output.append(&bound_line(limits.output.max));
                    note(Note::OutputPassed(size, Signal::Exited));
                }
            }
        }
        let limit_passed = at.due.term_at.is_some_and(|due| now >= due);
        if limit_passed && !limit_heard && !at.due.limited {
            limit_heard = true;
            if bounded {
                note(Note::RunLimit {
                    signal: Signal::Refused,
                    earlier: true,
                });
            } else if !decided_before && sys.decision().cancel_if_open() {
                limited = true;
                note(Note::RunLimit {
                    signal: Signal::Exited,
                    earlier: false,
                });
            }
        }
        let limit = limit_passed || at.due.limited || at.due.limit_tried;
        if leftovers.is_none() && run.leftovers_asked() {
            leftovers = Some(
                run.kept()
                    .iter()
                    .filter(|s| s.kind == StragglerKind::Tracked)
                    .map(|s| s.pid)
                    .collect(),
            );
        }
        let stop = Stop {
            active: at.seen.signals > 0
                || sys.decision().cancelled()
                || at.due.bound_tried
                || bound_passed
                || limit
                || leftovers.is_some(),
            kill: at.seen.stop_run.load(Ordering::SeqCst)
                || at.seen.kill_at.is_some()
                || at.seen.kill_tried
                || limit
                || bound_grows
                || leftovers.is_some(),
            grace: limits.grace,
        };
        let mut say = |line: String| {
            let _ = output.append(&line);
        };
        run.stop(sys, stop, now, &mut say);
        run.stop_asked(sys, &mut say);
        let view = Settling {
            reaped_at,
            stragglers: run.kept(),
            group_empty: group,
            output_open: !output_done,
            unread: match &look {
                Look::Unread(why) => Some(why.clone()),
                Look::Empty | Look::Live(_) => None,
            },
        };
        if shown.as_ref() != Some(&view) {
            shown = Some(view.clone());
            note(Note::Settling(view));
        }
        if !told && tell_at.is_some_and(|due| now >= due) {
            told = true;
            let _ = output.append(&run_kept_line(group, &look, (reading, closed, eof)));
        }
        if bound_passed && !bound_grows {
            // Read after this owner's own lines, so only another writer's bytes count as growth.
            bound_size = output.size().or(bound_size);
        }
        if reading && !closed {
            match output_end.recv_timeout(GROUP_POLL) {
                Ok(Ok(())) => closed = true,
                Ok(Err(_)) | Err(mpsc::RecvTimeoutError::Disconnected) => reading = false,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        } else {
            thread::sleep(GROUP_POLL);
        }
    }
}

/// This moment in unix seconds; 0 on a clock set before 1970.
fn unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// The line a [`Boundary::Run`] run's output gets once its leader is reaped and the group bound
/// passed while something still keeps its slot: what that is, as the last look read it.
/// `output` is whether the held pipe's watch reads, whether it reached end of file, and whether
/// the output's lock was free.
fn run_kept_line(group: Option<bool>, look: &Look, output: (bool, bool, bool)) -> String {
    let (reading, closed, eof) = output;
    let mut why = Vec::new();
    match group {
        Some(true) => {}
        Some(false) => why.push("its process group still lists members".to_string()),
        None => why.push("its process group cannot be read whole".to_string()),
    }
    match look {
        Look::Empty => {}
        Look::Live(pids) => {
            let shown: Vec<String> = pids
                .iter()
                .take(HOLDERS_SHOWN)
                .map(i32::to_string)
                .collect();
            let more = pids.len().saturating_sub(HOLDERS_SHOWN);
            let more = if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            };
            why.push(format!(
                "its processes {}{more} still run",
                shown.join(", ")
            ));
        }
        Look::Unread(reason) => why.push(format!("its processes cannot be read ({reason})")),
    }
    if !reading {
        why.push("its held pipe cannot be read".to_string());
    } else if !closed {
        why.push("a process still holds its held pipe".to_string());
    } else if !eof {
        why.push("a process still holds its output open".to_string());
    }
    format!(
        "[heavy queue: the run's leader ended, but its slot stays held: {}; it is freed once \
         they end]\n",
        why.join("; ")
    )
}

/// Whether one whole listing of the process group `pgid` reads empty, `None` when none could
/// be read whole, for an operator job's kept hold ([`super::operator_job::Held`]). It reads only.
pub(super) fn group_is_empty(pgid: i32) -> Option<bool> {
    let kq = Kqueue::new().ok()?;
    let mut sys = RealSys::new(Arc::new(kq), Arc::default());
    group_empty(&mut sys, pgid)
}

/// Each member of the process group `pgid` in one whole listing, with what the process table
/// says of it, or `None` when no listing could be read whole. It reads only, for the console's
/// clear of an operator job.
pub(super) fn group_members(pgid: i32) -> Option<Vec<(i32, Result<ProcInfo, i32>)>> {
    let kq = Kqueue::new().ok()?;
    let mut sys = RealSys::new(Arc::new(kq), Arc::default());
    let pids = group_listing(&mut sys, pgid)?;
    let members = pids.into_iter().map(|pid| (pid, sys.proc_info(pid)));
    Some(members.collect())
}

/// Whether one listing of group `pgid` read whole is empty; `None` when no listing could be read
/// whole. It reads only.
fn group_empty(sys: &mut dyn Sys, pgid: i32) -> Option<bool> {
    group_listing(sys, pgid).map(|pids| pids.is_empty())
}

/// One listing of group `pgid` read whole; `None` when none could be. It reads only.
fn group_listing(sys: &mut dyn Sys, pgid: i32) -> Option<Vec<i32>> {
    let mut capacity = SCAN_START;
    for _ in 0..=SCAN_RETRIES {
        match sys.group_pids(pgid, capacity) {
            Ok(pids) if pids.len() >= capacity => capacity = capacity.saturating_mul(4),
            Ok(pids) => return Some(pids),
            Err(_) => return None,
        }
    }
    None
}

/// The end the run's own evidence gives, with no cancel accepted.
fn completion(
    w: &Watch,
    reaped: bool,
    code: Option<i32>,
    uncertain: bool,
    eof: bool,
    group_empty: bool,
) -> Final {
    if !reaped {
        Final::FailedHeld(HeldReason::NotOurChild)
    } else if w.identity == Identity::Mismatch {
        match code {
            Some(code) => Final::ExitHeld(code, HeldReason::NotOurChild),
            None => Final::FailedHeld(HeldReason::NotOurChild),
        }
    } else if !w.recorded {
        Final::FailedHeld(HeldReason::SpawnUnrecorded)
    } else if let Some(code) = code {
        if uncertain {
            Final::ExitHeld(code, HeldReason::WatchUncertain)
        } else if !group_empty {
            Final::ExitHeld(code, HeldReason::GroupLive)
        } else if !eof {
            Final::ExitHeld(code, HeldReason::NoEof)
        } else {
            Final::Released(code)
        }
    } else {
        Final::FailedHeld(HeldReason::NotExited)
    }
}

/// What one try to send the run's SIGTERM, or its SIGKILL, came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Signal {
    Sent,
    /// The run's exit was already pending, so nothing was sent.
    Exited,
    /// A check did not hold, or the run already had that signal: nothing was sent.
    Refused,
    /// The process table or the `SIGCHLD` setting could not be read now, for a cause other than a
    /// pid the table no longer has: nothing was sent, and a later try may prove the run.
    Unread,
    /// `killpg` failed with this errno: nothing was sent.
    KillFailed(i32),
}

impl Signal {
    /// The errno of a `killpg` that failed.
    fn errno(self) -> Option<i32> {
        match self {
            Signal::KillFailed(e) => Some(e),
            Signal::Sent | Signal::Exited | Signal::Refused | Signal::Unread => None,
        }
    }

    /// Why a signal that was not sent was withheld, as the audit says it.
    fn withheld(self) -> String {
        match self {
            Signal::Sent => "it was sent".to_string(),
            Signal::Exited => "the run's exit was pending".to_string(),
            Signal::Refused => {
                "a check did not hold: the run is not proven to be this service's own unreaped \
                 child, or it already had this signal"
                    .to_string()
            }
            Signal::Unread => "the process table could not be read now, so the run is not proven \
                               to be this service's own unreaped child"
                .to_string(),
            Signal::KillFailed(e) => format!("killpg failed with errno {e}"),
        }
    }
}

/// The proof a signal to the run's group stands on, read now: the start recorded the run, as a
/// spawn whose record failed is never signalled; the leader is unreaped and no exit is pending,
/// so its pid, and with it the group id, cannot have been reused; its pid is above 1
/// and not ours; its group is its own pid and not ours; and the process table still names us its
/// parent, with the recorded start time and group. Only the run's owner, which alone reaps the
/// child and has not yet, calls it. A cancel's event read in its drain is kept in
/// [`Seen::cancel_heard`]. `Err` says why nothing may be sent.
fn prove_leader(sys: &mut dyn Sys, w: &Watch, seen: &mut Seen) -> Result<KillProof, Signal> {
    if seen.exit {
        return Err(Signal::Exited);
    }
    let Identity::Proven(recorded) = w.identity else {
        return Err(Signal::Refused);
    };
    if !w.recorded {
        return Err(Signal::Refused);
    }
    loop {
        match sys.next_event(Some(Duration::ZERO)) {
            Ok(Some(Event::Exit)) => {
                seen.exit = true;
                return Err(Signal::Exited);
            }
            // A cancel is kept for the owner's wait loop: a SIGTERM refused here leaves it the
            // cancel's own try.
            Ok(Some(Event::Cancel)) => seen.cancel_heard = true,
            Ok(Some(Event::Eof)) => {}
            // A kqueue that cannot say leaves the reap as the proof: only this owner reaps, and it
            // has not yet, so the pid is still the run's.
            Ok(None) | Err(_) => break,
        }
    }
    let own = sys.own_pid();
    if w.pid <= 1 || w.pid == own || recorded.pgid != w.pid {
        return Err(Signal::Refused);
    }
    // SAFETY: getpgrp takes no arguments.
    if recorded.pgid == unsafe { libc::getpgrp() } {
        return Err(Signal::Refused);
    }
    let now = match sys.proc_info(w.pid) {
        Ok(now) if now.ppid == own && now.start == recorded.start && now.pgid == recorded.pgid => {
            now
        }
        // ESRCH says the table no longer has the leader, which no later read changes.
        Err(e) if e != libc::ESRCH => return Err(Signal::Unread),
        _ => return Err(Signal::Refused),
    };
    match sys.children_kept() {
        Ok(true) => {}
        Ok(false) => return Err(Signal::Refused),
        Err(_) => return Err(Signal::Unread),
    }
    Ok(KillProof {
        pid: w.pid,
        pgid: recorded.pgid,
        recorded_start: recorded.start,
        start_now: now.start,
        ppid: now.ppid,
    })
}

/// Sends the run's process group its one SIGTERM, only while every check of [`prove_leader`]
/// holds. Only a kill that was sent counts as the run's one SIGTERM.
fn signal_group(sys: &mut dyn Sys, w: &Watch, seen: &mut Seen) -> Signal {
    if seen.signals > 0 {
        return Signal::Refused;
    }
    let proof = match prove_leader(sys, w, seen) {
        Ok(proof) => proof,
        Err(signal) => return signal,
    };
    // A refused kill sends nothing; a cancelled run still ends cancelled, its slot held.
    match terminate_group(proof.pgid) {
        Ok(()) => {
            seen.signals += 1;
            seen.termed_at = Some(Instant::now());
            Signal::Sent
        }
        Err(e) => Signal::KillFailed(e),
    }
}

/// Sends the run's process group its one SIGKILL through `send`: only after its one SIGTERM, only
/// once, and only while every check of [`prove_leader`] holds again now. The proof it was sent
/// on.
fn kill_group(
    sys: &mut dyn Sys,
    w: &Watch,
    seen: &mut Seen,
    send: SendKill,
) -> Result<KillProof, Signal> {
    if seen.signals != 1 || seen.kills > 0 {
        return Err(Signal::Refused);
    }
    let proof = prove_leader(sys, w, seen)?;
    send(proof.pgid).map_err(Signal::KillFailed)?;
    seen.kills += 1;
    seen.killed_at = Some(Instant::now());
    Ok(proof)
}

/// Why [`kill_proven_child`] sent nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum KillWithheld {
    /// The child's exit was pending, and the read took it from the caller's exit watch: the
    /// caller reaps the child now.
    Exited,
    /// A check of [`prove_leader`] did not hold, or `killpg` failed: why, as the audit says it.
    Refused(String),
}

/// [`kill_group`] for an owner outside this runner: the one SIGKILL to the group of its child
/// `pid`, after the child's one SIGTERM, on the same proof read now through `sys`, the owner's
/// own exit watch, sent through `send`. `recorded` is what the process table showed at the
/// spawn. Only an owner that alone reaps the child, and has not yet, calls it. The proof it was
/// sent on.
pub(super) fn kill_proven_child(
    sys: &mut dyn Sys,
    pid: i32,
    recorded: ProcInfo,
    send: SendKill,
) -> Result<KillProof, KillWithheld> {
    let w = Watch {
        pid,
        identity: Identity::Proven(recorded),
        recorded: true,
        watch: Ok(()),
    };
    let mut seen = Seen {
        signals: 1,
        ..Seen::default()
    };
    kill_group(sys, &w, &mut seen, send).map_err(|signal| match signal {
        Signal::Exited => KillWithheld::Exited,
        other => KillWithheld::Refused(other.withheld()),
    })
}

/// `killpg(pgid, SIGTERM)`.
pub(super) fn terminate_group(pgid: i32) -> Result<(), i32> {
    // SAFETY: killpg takes a group id and a signal and no pointers; the caller proved the group is
    // the run's own and not ours.
    if unsafe { libc::killpg(pgid, libc::SIGTERM) } == 0 {
        Ok(())
    } else {
        Err(errno())
    }
}

/// The one call every SIGKILL of the service goes through: one SIGKILL to the process group
/// `pgid`, sent only after [`kill_group`]'s checks passed. An error is the errno, and then nothing
/// was sent. A test puts a stand-in in its place to count the sends.
pub(super) type SendKill = fn(i32) -> Result<(), i32>;

/// The [`SendKill`] the service uses: the real `killpg`. It is the only way another module
/// reaches it, and only as the seam's value, so no caller sends the signal past the checks.
pub(super) const REAL_KILL: SendKill = kill_group_now;

/// `killpg(pgid, SIGKILL)`.
fn kill_group_now(pgid: i32) -> Result<(), i32> {
    // SAFETY: killpg takes a group id and a signal and no pointers; the caller proved, with the
    // leader unreaped, that the group is the run's own and not ours.
    if unsafe { libc::killpg(pgid, libc::SIGKILL) } == 0 {
        Ok(())
    } else {
        Err(errno())
    }
}

fn errno() -> i32 {
    io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

/// A [`SendKill`] stand-in that sends nothing: it notes each group a SIGKILL was sent to, on the
/// calling thread, and says it was sent. A test that calls a kill on its own thread reads every
/// send there, and no other test's.
#[cfg(test)]
pub(super) mod counted_kills {
    use std::cell::RefCell;

    thread_local! {
        static SENT: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) };
    }

    /// Notes one SIGKILL to `pgid` on this thread, and sends nothing.
    pub(in crate::heavy_queue) fn send(pgid: i32) -> Result<(), i32> {
        SENT.with(|sent| sent.borrow_mut().push(pgid));
        Ok(())
    }

    /// The groups this thread's sends went to, in order.
    pub(in crate::heavy_queue) fn sent() -> Vec<i32> {
        SENT.with(|sent| sent.borrow().clone())
    }
}

/// A test's look into [`hold_for_child`] on its own thread: once armed, a hook hears each step
/// just before it is taken, so the test can replace the hold file or lock it at that moment.
#[cfg(test)]
mod hold_steps {
    use std::cell::RefCell;

    /// The step of [`super::hold_for_child`] that comes next.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) enum HoldStep {
        /// The open of the hold file and the check of its inode.
        Open,
        /// One try of the shared lock.
        Share,
    }

    type Hook = Box<dyn FnMut(HoldStep)>;

    thread_local! {
        static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
    }

    /// Disarms this thread's hook when dropped, so a test that fails leaves none armed.
    pub(super) struct Armed;

    impl Drop for Armed {
        fn drop(&mut self) {
            HOOK.with_borrow_mut(|hook| *hook = None);
        }
    }

    /// Arms `hook` on this thread until the returned guard is dropped.
    pub(super) fn arm(hook: impl FnMut(HoldStep) + 'static) -> Armed {
        HOOK.with_borrow_mut(|armed| *armed = Some(Box::new(hook)));
        Armed
    }

    /// Tells this thread's hook, if one is armed, that `step` comes next.
    pub(super) fn seen(step: HoldStep) {
        HOOK.with_borrow_mut(|hook| {
            if let Some(hook) = hook {
                hook(step);
            }
        });
    }
}

/// A stand-in for a child forked during a probe: once a test arms it on its thread, each probe
/// there leaves a duplicate of its descriptor open past its return. A duplicate shares the open
/// file, as a forked copy does until its exec.
#[cfg(test)]
mod forked_copies {
    use std::cell::RefCell;
    use std::fs::File;

    thread_local! {
        static KEPT: RefCell<Option<Vec<File>>> = const { RefCell::new(None) };
    }

    /// Makes each probe on this thread keep a duplicate of its descriptor from now on.
    pub(super) fn arm() {
        KEPT.with_borrow_mut(|kept| *kept = Some(Vec::new()));
    }

    /// Keeps a duplicate of `file` when this thread is armed.
    pub(super) fn keep(file: &File) {
        KEPT.with_borrow_mut(|kept| {
            if let Some(kept) = kept {
                kept.push(file.try_clone().expect("a probe's descriptor duplicates"));
            }
        });
    }

    /// How many duplicates this thread keeps open.
    pub(super) fn kept() -> usize {
        KEPT.with_borrow(|kept| kept.as_ref().map_or(0, Vec::len))
    }

    /// Closes every duplicate this thread keeps and stops keeping them.
    pub(super) fn release() {
        KEPT.with_borrow_mut(|kept| *kept = None);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    //! Real harmless children (`/bin/sh -c`) in owned temp folders, reported to a stand-in for the
    //! service's completion. Every wait is bounded, and every test waits for its owners and its
    //! children before its folder goes.

    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use tempfile::TempDir;

    use super::*;
    use crate::heavy_queue::request::{Admitted, JobsCap, RunHome};

    /// The longest any test waits for one thing.
    const PATIENCE: Duration = Duration::from_secs(20);
    const ID: RunId = RunId(1);
    const SH: &str = "/bin/sh";

    /// [`output_free_at`] read again while it says held, for up to 10 s, and its last reading. A
    /// child that another test forks holds a copy of every open descriptor until its exec closes
    /// it, so a lock on the output that a run or a test took and never gave back can read held for
    /// a moment after its holder dropped. Only a held reading is tried again.
    pub(crate) fn output_free_once_copies_close(path: &Path) -> Result<bool, String> {
        let patience = Instant::now() + Duration::from_secs(10);
        loop {
            match output_free_at(path) {
                Ok(false) if Instant::now() < patience => thread::sleep(Duration::from_millis(5)),
                reading => return reading,
            }
        }
    }

    /// `probe` of the run whose output is at `output`, read again while it says held, within
    /// [`PATIENCE`], and its last reading: for a holder a test just signalled to end, and for the
    /// copies [`output_free_once_copies_close`] names.
    fn free_within(
        probe: fn(&Path) -> Result<bool, String>,
        output: &Path,
    ) -> Result<bool, String> {
        let patience = Instant::now() + PATIENCE;
        loop {
            match probe(output) {
                Ok(false) if Instant::now() < patience => thread::sleep(Duration::from_millis(5)),
                reading => return reading,
            }
        }
    }

    /// Whether any descriptor of this process names the file at `path`: a check no other test's
    /// fork can change.
    fn this_process_has_open(path: &Path) -> bool {
        let meta = fs::metadata(path).unwrap();
        // SAFETY: `getdtablesize` only reads this process's descriptor limit.
        let top = unsafe { libc::getdtablesize() };
        (0..top).any(|fd| {
            let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
            // SAFETY: `fstat` only reads `fd` and, on success, fills the whole `stat`.
            if unsafe { libc::fstat(fd, stat.as_mut_ptr()) } != 0 {
                return false;
            }
            // SAFETY: `fstat` returned 0, so `stat` is filled.
            let stat = unsafe { stat.assume_init() };
            u64::try_from(stat.st_dev).ok() == Some(meta.dev()) && stat.st_ino == meta.ino()
        })
    }

    type Heard = (Final, Option<HeldReason>);
    type Record = Arc<Mutex<Option<(i32, i32, u64)>>>;
    /// What a run's output bound did: each pass heard, as its size and whether it signalled, and
    /// whether the run ended as stopped by the bound.
    type Bounded = Arc<Mutex<(Vec<(u64, bool)>, bool)>>;
    /// What the held pipe's watch tells an owner.
    type HeldEnd = mpsc::Receiver<io::Result<()>>;
    type Notes = Arc<Mutex<Noted>>;
    /// The held pipe's read end a run handed over at its end, if it did.
    type Kept = Arc<Mutex<Option<KeptPipe>>>;

    /// What a run's run limit and SIGKILL did, as its completion heard it.
    #[derive(Debug, Default)]
    struct Noted {
        /// Each act of the limit: whether it signalled, and whether the run had its SIGTERM
        /// already.
        limits: Vec<(bool, bool)>,
        /// Each try at the SIGKILL.
        kills: Vec<(KillCause, Result<KillProof, String>)>,
        /// Each stop that reached its cap of unread tries, with that count.
        unenforced: Vec<(Unenforced, u32)>,
        /// The end reason of a run the limit stopped, as the service would record it.
        limited_end: Option<&'static str>,
        /// The end reason of a run the output bound stopped, as the service would record it.
        stopped_end: Option<&'static str>,
        /// Each reading of who held the output at a `no-eof` end.
        holders: Vec<HoldersRead>,
        /// Each view of what kept a whole run's slot after its leader's reap.
        settling: Vec<Settling>,
    }

    /// Stands in for the service's [`Completion`]: it keeps the spawn record and what the output
    /// bound, the run limit and the SIGKILL did, and sends the end.
    struct Probe {
        spawned: Record,
        refuse: bool,
        ended: mpsc::Sender<Heard>,
        bounded: Bounded,
        notes: Notes,
        pipe: Kept,
    }

    impl Report for Probe {
        fn spawned(&self, pid: i32, pgid: i32, start_time: u64) -> Result<(), String> {
            if self.refuse {
                return Err("the record was refused".into());
            }
            *self.spawned.lock().unwrap() = Some((pid, pgid, start_time));
            Ok(())
        }

        fn finish(self: Box<Self>, end: Final, held: Option<HeldReason>) {
            let _ = self.ended.send((end, held));
        }
    }

    impl RunReport for Probe {
        fn output_passed(&self, size: u64, _bound: u64, signalled: bool, _errno: Option<i32>) {
            self.bounded.lock().unwrap().0.push((size, signalled));
        }

        fn finish_output_stopped(
            self: Box<Self>,
            code: Option<i32>,
            held: Option<HeldReason>,
            killed: bool,
        ) {
            self.notes.lock().unwrap().stopped_end = Some(output_stopped_reason(killed));
            self.bounded.lock().unwrap().1 = true;
            let _ = self.ended.send((Final::Cancelled(code), held));
        }

        fn run_limit_passed(
            &self,
            _limit: Duration,
            signalled: bool,
            earlier: bool,
            _errno: Option<i32>,
        ) {
            self.notes.lock().unwrap().limits.push((signalled, earlier));
        }

        fn killed(&self, cause: KillCause, tried: Result<KillProof, String>) {
            self.notes.lock().unwrap().kills.push((cause, tried));
        }

        fn unenforced(&self, stop: Unenforced, tries: u32) {
            self.notes.lock().unwrap().unenforced.push((stop, tries));
        }

        fn finish_run_limited(
            self: Box<Self>,
            code: Option<i32>,
            held: Option<HeldReason>,
            killed: bool,
        ) {
            self.notes.lock().unwrap().limited_end = Some(run_limited_reason(killed));
            let _ = self.ended.send((Final::Cancelled(code), held));
        }

        fn keep_held_pipe(&self, pipe: KeptPipe) {
            let mut kept = self.pipe.lock().unwrap();
            assert!(kept.is_none(), "a run hands its pipe over once");
            *kept = Some(pipe);
        }

        fn holders_read(&self, reading: HoldersRead) {
            self.notes.lock().unwrap().holders.push(reading);
        }

        fn settling(&self, view: Settling) {
            self.notes.lock().unwrap().settling.push(view);
        }
    }

    /// What a test reads of one started run.
    struct Started {
        result: Result<(), StartError>,
        spawned: Record,
        ended: mpsc::Receiver<Heard>,
        output: PathBuf,
        bounded: Bounded,
        notes: Notes,
        pipe: Kept,
    }

    impl Started {
        fn end(&self) -> Heard {
            self.ended
                .recv_timeout(PATIENCE)
                .expect("the run never reported its end")
        }

        fn pgid(&self) -> i32 {
            let record = *self.spawned.lock().unwrap();
            record.expect("no spawn was recorded").1
        }

        fn output(&self) -> String {
            fs::read_to_string(&self.output).unwrap()
        }
    }

    fn admitted(dir: &Path, program: PathBuf, args: &[&str]) -> Admitted {
        Admitted {
            program,
            args: args.iter().map(|a| a.to_string()).collect(),
            cwd: dir.to_path_buf(),
            env: BTreeMap::from([("PATH".to_string(), "/bin:/usr/bin".to_string())]),
            home: RunHome::of(dir, "fable2", "k"),
            jobs: JobsCap {
                jobs: 1,
                from: PathBuf::from(".cargo/config.toml"),
            },
            tauri: false,
            build_volume: dir.to_path_buf(),
        }
    }

    fn start_program(
        runner: &CommandRunner,
        dir: &TempDir,
        program: PathBuf,
        args: &[&str],
        refuse: bool,
    ) -> Started {
        start_program_as(runner, dir, program, args, refuse, Boundary::Group)
    }

    fn start_program_as(
        runner: &CommandRunner,
        dir: &TempDir,
        program: PathBuf,
        args: &[&str],
        refuse: bool,
        boundary: Boundary,
    ) -> Started {
        let output = dir.path().join("run").join("output.log");
        let run = StartRun {
            id: ID,
            holder: "fable2".into(),
            admitted: admitted(dir.path(), program, args),
            output: output.clone(),
            slot: dir.path().join("slot"),
            boundary,
        };
        let spawned = Record::default();
        let bounded = Bounded::default();
        let notes = Notes::default();
        let pipe = Kept::default();
        let (tx, ended) = mpsc::channel();
        let probe = Probe {
            spawned: Arc::clone(&spawned),
            refuse,
            ended: tx,
            bounded: Arc::clone(&bounded),
            notes: Arc::clone(&notes),
            pipe: Arc::clone(&pipe),
        };
        let result = runner.launch_as(run, Box::new(probe), boundary);
        Started {
            result,
            spawned,
            ended,
            output,
            bounded,
            notes,
            pipe,
        }
    }

    fn start(runner: &CommandRunner, dir: &TempDir, script: &str) -> Started {
        start_program(runner, dir, PathBuf::from(SH), &["-c", script], false)
    }

    /// Whether a listing of group `pgid` reads empty now.
    fn group_is_empty(pgid: i32) -> bool {
        let mut sys = RealSys::new(Arc::new(Kqueue::new().unwrap()), Arc::default());
        group_empty(&mut sys, pgid) == Some(true)
    }

    /// Waits, within [`PATIENCE`] and with no signal, for group `pgid` to empty, so no child of
    /// a test outlives it.
    fn wait_group_empty(pgid: i32) {
        let deadline = Instant::now() + PATIENCE;
        while !group_is_empty(pgid) {
            assert!(Instant::now() < deadline, "group {pgid} never emptied");
            thread::sleep(Duration::from_millis(50));
        }
    }

    /// Joins the runner's owners and waits for the run's group to empty.
    fn finish(runner: &CommandRunner, started: &Started) {
        runner.join_owners(PATIENCE).unwrap();
        let record = *started.spawned.lock().unwrap();
        if let Some((_, pgid, _)) = record {
            wait_group_empty(pgid);
        }
    }

    #[test]
    fn a_passing_command_ends_released_with_its_output_in_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let runner = CommandRunner::new();
        let started = start(&runner, &dir, "echo out; echo err >&2");
        started.result.as_ref().unwrap();
        let (pid, pgid, _) = started.spawned.lock().unwrap().unwrap();
        assert_eq!(pid, pgid, "the child leads a group of its own");
        assert_eq!(started.end(), (Final::Released(0), None));
        let output = started.output();
        assert!(output.contains("out\n"), "{output:?}");
        assert!(output.contains("err\n"), "{output:?}");
        finish(&runner, &started);
        assert_eq!(runner.unproven_ends(), 0);
        assert_eq!(runner.detached_readers(), 0);
        assert_eq!(runner.signals_sent(), 0);
    }

    #[test]
    fn the_child_leads_a_session_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let runner = CommandRunner::new();
        // Long enough to outlive any load: the cancel below ends it, so the child is alive and
        // unreaped while its session is read.
        let started = start(&runner, &dir, "sleep 12");
        started.result.as_ref().unwrap();
        let (pid, pgid, _) = started.spawned.lock().unwrap().unwrap();
        // SAFETY: `getsid` only reads the process table.
        let (session, ours) = unsafe { (libc::getsid(pid), libc::getsid(0)) };
        runner.cancel(ID).unwrap();
        assert_eq!(session, pid, "the child leads its session");
        assert_eq!(pgid, pid, "and its group");
        assert_ne!(session, ours, "which is not the runner's session");
        let (end, _) = started.end();
        assert_eq!(end, Final::Cancelled(Some(128 + libc::SIGTERM)));
        finish(&runner, &started);
    }

    #[test]
    fn a_run_reports_the_open_files_limit_it_got() {
        use crate::heavy_queue::serve::{OpenFiles, OpenFilesOps, raise_open_files};
        let before = (OpenFilesOps::SYSTEM.get)().unwrap();
        let kernel = (OpenFilesOps::SYSTEM.kernel_max)().unwrap();
        // One above the soft limit where the hard limit and the kernel leave room, so the raise
        // acts; never below the soft limit, so nothing is lowered. Raising this process's own soft
        // limit is harmless to the other tests in it: each may only open more descriptors, and a
        // test that reads the limit uses it only as the end of a scan of descriptors
        // (`this_process_has_open`, or a child's loop that closes each one), which a higher
        // limit only lengthens.
        let declared = before
            .soft
            .saturating_add(1)
            .min(before.hard)
            .min(kernel)
            .max(before.soft);
        let got = raise_open_files(declared, OpenFilesOps::SYSTEM).unwrap();
        let after = (OpenFilesOps::SYSTEM.get)().unwrap();
        assert_eq!(after.hard, before.hard, "the hard limit is kept");
        match got {
            OpenFiles::Raised { from, to } => {
                assert_eq!((from, to, after.soft), (before.soft, declared, declared));
            }
            OpenFiles::Found {
                soft,
                declared: asked,
            } => {
                // Found only where no raise was possible: the soft limit already stood at it.
                assert_eq!(
                    declared, before.soft,
                    "a raise was possible, yet none was made"
                );
                assert_eq!(
                    (soft, asked, after.soft),
                    (before.soft, declared, before.soft)
                );
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let runner = CommandRunner::new();
        let started = start(&runner, &dir, "ulimit -n");
        started.result.as_ref().unwrap();
        assert_eq!(started.end(), (Final::Released(0), None));
        let reported = started.output();
        finish(&runner, &started);
        let expected = if after.soft == libc::RLIM_INFINITY {
            "unlimited".to_string()
        } else {
            after.soft.to_string()
        };
        assert_eq!(reported.trim(), expected, "the run's own soft limit");
    }

    #[test]
    fn spawn_logged_gives_the_child_a_session_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let mut cmd = Command::new(SH);
        cmd.args(["-c", "sleep 12"])
            .env_clear()
            .env("PATH", "/usr/bin:/bin");
        let path = dir.path().join("out");
        let out = open_output(&path).unwrap();
        let Logged {
            mut child, watch, ..
        } = spawn_logged(cmd, out, &path).unwrap();
        let service_copy = this_process_has_open(&store::hold_path(&path));
        let pid = i32::try_from(child.id()).unwrap();
        // SAFETY: `getsid` and `getpgid` only read the process table.
        let (session, pgid, ours) =
            unsafe { (libc::getsid(pid), libc::getpgid(pid), libc::getsid(0)) };
        let held = hold_free_at(&path);
        terminate_group(pid).unwrap();
        child.wait().unwrap();
        watch.join().unwrap();
        assert_eq!(session, pid, "the child leads its session");
        assert_eq!(pgid, pid, "and its group");
        assert_ne!(session, ours, "which is not the test's session");
        assert!(
            !service_copy,
            "the service closed its descriptors of the hold file"
        );
        assert_eq!(held, Ok(false), "the child holds the hold file's lock");
        assert_eq!(
            free_within(hold_free_at, &path),
            Ok(true),
            "and nothing holds it once the child is gone"
        );
    }

    #[test]
    fn a_new_output_file_is_owner_only() {
        // This guards the mode only under a umask that lets group or other bits through.
        let dir = tempfile::tempdir().unwrap();
        let runner = CommandRunner::new();
        let started = start(&runner, &dir, "exit 0");
        started.result.as_ref().unwrap();
        assert_eq!(started.end(), (Final::Released(0), None));
        let mode = fs::metadata(&started.output).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "{mode:o}");
        finish(&runner, &started);
    }

    #[test]
    fn a_failing_command_gives_its_code() {
        let dir = tempfile::tempdir().unwrap();
        let runner = CommandRunner::new();
        let started = start(&runner, &dir, "exit 3");
        started.result.as_ref().unwrap();
        assert_eq!(started.end(), (Final::Released(3), None));
        finish(&runner, &started);
    }

    #[test]
    fn a_background_process_keeps_the_end_unproven_until_the_group_empties() {
        let dir = tempfile::tempdir().unwrap();
        // Wider than the sleep by far, so a loaded machine still sees the group empty in time.
        let bound = Duration::from_secs(15);
        let runner = CommandRunner::new().with_group_bound(bound);
        let began = Instant::now();
        let started = start(&runner, &dir, "sleep 3 & exit 4");
        started.result.as_ref().unwrap();
        thread::sleep(Duration::from_millis(500));
        assert!(
            matches!(started.ended.try_recv(), Err(mpsc::TryRecvError::Empty)),
            "no end is reported while the group has a member"
        );
        assert!(
            !group_is_empty(started.pgid()),
            "the sleep is still in the group"
        );
        assert_eq!(started.end(), (Final::Released(4), None));
        assert!(
            began.elapsed() >= Duration::from_millis(2500),
            "the end came only once the sleep had ended"
        );
        assert!(group_is_empty(started.pgid()));
        finish(&runner, &started);
        assert_eq!(runner.unproven_ends(), 0);
    }

    #[test]
    fn a_group_live_at_the_bound_ends_with_its_code_and_keeps_the_slot() {
        let dir = tempfile::tempdir().unwrap();
        let bound = Duration::from_millis(300);
        let runner = CommandRunner::new().with_group_bound(bound);
        let started = start(&runner, &dir, "sleep 3 & exit 5");
        started.result.as_ref().unwrap();
        assert_eq!(
            started.end(),
            (
                Final::ExitHeld(5, HeldReason::GroupLive),
                Some(HeldReason::GroupLive)
            )
        );
        assert_eq!(
            runner.signals_sent(),
            0,
            "a live group is waited for, never signalled"
        );
        finish(&runner, &started);
        assert_eq!(runner.unproven_ends(), 1);
    }

    #[test]
    fn a_program_that_cannot_start_is_spawn_not_attempted() {
        let dir = tempfile::tempdir().unwrap();
        let runner = CommandRunner::new();
        let missing = dir.path().join("missing");
        let started = start_program(&runner, &dir, missing, &[], false);
        assert!(
            matches!(started.result, Err(StartError::SpawnNotAttempted(_))),
            "{:?}",
            started.result
        );
        assert!(started.spawned.lock().unwrap().is_none());
        assert!(!started.output.exists(), "nothing was made");
        assert!(
            matches!(
                started.ended.try_recv(),
                Err(mpsc::TryRecvError::Disconnected)
            ),
            "the completion was let go with no end"
        );
        runner.join_owners(PATIENCE).unwrap();
    }

    #[test]
    fn a_relative_program_is_spawn_not_attempted() {
        let dir = tempfile::tempdir().unwrap();
        let runner = CommandRunner::new();
        let relative = PathBuf::from("sh");
        let started = start_program(&runner, &dir, relative, &["-c", "exit 0"], false);
        assert!(
            matches!(started.result, Err(StartError::SpawnNotAttempted(_))),
            "{:?}",
            started.result
        );
        assert!(!started.output.exists());
    }

    #[test]
    fn an_output_file_or_symlink_that_already_stands_is_never_used() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("run").join("output.log");
        fs::create_dir_all(output.parent().unwrap()).unwrap();
        let target = dir.path().join("elsewhere");
        let stands: [&dyn Fn(); 2] = [&|| fs::write(&output, "kept").unwrap(), &|| {
            std::os::unix::fs::symlink(&target, &output).unwrap()
        }];
        for make in stands {
            make();
            let runner = CommandRunner::new();
            let started = start(&runner, &dir, "echo written");
            assert!(
                matches!(started.result, Err(StartError::Uncertain(_))),
                "{:?}",
                started.result
            );
            assert!(started.spawned.lock().unwrap().is_none(), "nothing ran");
            runner.join_owners(PATIENCE).unwrap();
            assert!(!target.exists(), "the symlink was not followed");
            if fs::symlink_metadata(&output).unwrap().is_file() {
                assert_eq!(fs::read_to_string(&output).unwrap(), "kept");
            }
            fs::remove_file(&output).unwrap();
        }
    }

    #[test]
    fn a_child_writes_straight_to_its_file_and_lives_on_once_its_runner_value_is_gone() {
        // The runner has no Drop of its own, so its owner thread and watch run on after the drop.
        // What fails without the change is the `direct` check: the child's stdout and stderr are
        // the file itself. A stop of the whole service is the restart integration test's.
        let dir = tempfile::tempdir().unwrap();
        let runner = CommandRunner::new();
        // It says whether its stdout and stderr are the file itself, then writes a line every
        // 50 ms, for at most 20 seconds; the test ends it long before.
        let script = "if [ -f /dev/fd/1 ] && [ -f /dev/fd/2 ]; then echo direct; fi; i=0; \
                      while [ $i -lt 400 ]; do echo tick $i; sleep 0.05; i=$((i+1)); done";
        let started = start(&runner, &dir, script);
        started.result.as_ref().unwrap();
        let (pid, pgid, _) = started.spawned.lock().unwrap().unwrap();
        let len = || fs::metadata(&started.output).map_or(0, |meta| meta.len());
        let deadline = Instant::now() + PATIENCE;
        while !started.output().contains("tick 1\n") {
            assert!(Instant::now() < deadline, "the child never wrote");
            thread::sleep(Duration::from_millis(20));
        }
        let output = started.output();
        assert!(output.starts_with("direct\n"), "{output:?}");
        drop(runner);
        let before = len();
        let deadline = Instant::now() + PATIENCE;
        while len() <= before {
            assert!(Instant::now() < deadline, "the output stopped growing");
            thread::sleep(Duration::from_millis(20));
        }
        // SAFETY: `kill` with signal 0 sends nothing; the child is unreaped, so its pid is its own.
        assert_eq!(unsafe { libc::kill(pid, 0) }, 0, "the child is alive");
        terminate_group(pgid).unwrap();
        assert_eq!(started.end(), (Final::Released(128 + libc::SIGTERM), None));
        wait_group_empty(pgid);
    }

    #[test]
    fn a_process_that_leaves_the_group_but_keeps_its_descriptors_holds_the_slot() {
        let dir = tempfile::tempdir().unwrap();
        let ready = dir.path().join("ready");
        let pid_file = dir.path().join("pid");
        // The grandchild leads a session of its own, so it leaves the run's group, and keeps every
        // descriptor it inherited. The child waits until the grandchild has left, then exits.
        let script = format!(
            "/usr/bin/perl -MPOSIX -e 'setsid() or die; open(my $f, \">\", $ARGV[0]) or die; \
             close $f; sleep 30' '{ready}' & echo $! > '{pid}'; i=0; \
             while [ ! -e '{ready}' ] && [ $i -lt 400 ]; do sleep 0.05; i=$((i+1)); done; exit 0",
            ready = ready.display(),
            pid = pid_file.display(),
        );
        let helper = LeftHelper::new(pid_file.clone());
        let bound = Duration::from_millis(500);
        let runner = CommandRunner::new().with_group_bound(bound);
        let started = start(&runner, &dir, &script);
        started.result.as_ref().unwrap();
        let ended = started.end();
        let left = helper.pid();
        // SAFETY: `getpgid` only reads the process table.
        let left_group = unsafe { libc::getpgid(left) };
        drop(helper);
        assert_eq!(left_group, left, "the grandchild leads a group of its own");
        assert_eq!(
            ended,
            (
                Final::ExitHeld(0, HeldReason::NoEof),
                Some(HeldReason::NoEof)
            )
        );
        runner.join_owners(PATIENCE).unwrap();
        assert_eq!(runner.unproven_ends(), 1);
        assert_eq!(runner.detached_readers(), 1, "its watch runs on");
        wait_group_empty(started.pgid());
        wait_group_empty(left);
    }

    #[test]
    fn a_process_that_leaves_the_group_and_keeps_only_its_stdio_holds_the_slot() {
        let dir = tempfile::tempdir().unwrap();
        let ready = dir.path().join("ready");
        let pid_file = dir.path().join("pid");
        // The grandchild leads a session of its own and closes every descriptor above 2, the held
        // pipe among them, as a child of a spawner that closes those does. Its stdout and stderr
        // are still the run's output. The child waits until the grandchild has closed them.
        let script = format!(
            "/usr/bin/perl -MPOSIX -e 'setsid() or die; POSIX::close($_) for 3..1023; \
             open(my $f, \">\", $ARGV[0]) or die; close $f; sleep 30' '{ready}' & \
             echo $! > '{pid}'; i=0; \
             while [ ! -e '{ready}' ] && [ $i -lt 400 ]; do sleep 0.05; i=$((i+1)); done; exit 0",
            ready = ready.display(),
            pid = pid_file.display(),
        );
        let helper = LeftHelper::new(pid_file.clone());
        let bound = Duration::from_millis(500);
        let runner = CommandRunner::new().with_group_bound(bound);
        let started = start(&runner, &dir, &script);
        started.result.as_ref().unwrap();
        let ended = started.end();
        let left = helper.pid();
        // SAFETY: `getpgid` only reads the process table.
        let left_group = unsafe { libc::getpgid(left) };
        drop(helper);
        assert_eq!(left_group, left, "the grandchild leads a group of its own");
        assert_eq!(
            ended,
            (
                Final::ExitHeld(0, HeldReason::NoEof),
                Some(HeldReason::NoEof)
            )
        );
        runner.join_owners(PATIENCE).unwrap();
        assert_eq!(runner.unproven_ends(), 1);
        assert_eq!(runner.detached_readers(), 0, "the held pipe closed");
        wait_group_empty(started.pgid());
        wait_group_empty(left);
    }

    /// A process that left a run's group, whose pid the run's script writes to `pid_file`, ended
    /// with one SIGTERM to its own group when dropped, whatever the test does. A test makes it
    /// before the run starts, so a panic at any later step still ends the helper once its pid is
    /// written. A panic before the script writes the pid leaves the helper to its own 30 s end. It
    /// is not this process's child, so its parent reaps it.
    struct LeftHelper {
        pid_file: PathBuf,
    }

    impl LeftHelper {
        fn new(pid_file: PathBuf) -> Self {
            Self { pid_file }
        }

        /// The helper's pid, which the run's script wrote before its end.
        fn pid(&self) -> i32 {
            self.written()
                .expect("the run's script wrote the helper's pid")
        }

        /// The pid in the pid file, once one is written whole.
        fn written(&self) -> Option<i32> {
            fs::read_to_string(&self.pid_file).ok()?.trim().parse().ok()
        }
    }

    impl Drop for LeftHelper {
        fn drop(&mut self) {
            // A helper already gone may have its pid reused: nothing is sent then.
            if let Some(pid) = self.written()
                && !gone_or_zombie(pid)
            {
                let _ = terminate_group(pid);
            }
        }
    }

    /// A run's script whose helper leads a session of its own, so it leaves the run's group, and
    /// notes `ready` once it has; the child waits for that, then exits. With `keeps_output` the
    /// helper becomes `/bin/sleep 30`, keeping its stdout and stderr, the run's output, and the
    /// held pipe it inherited; without it, its stdout and stderr go to /dev/null and it keeps only
    /// the held pipe. Its pid goes to `pid_file`.
    fn helper_script(ready: &Path, pid_file: &Path, keeps_output: bool) -> String {
        let (then, stdio) = if keeps_output {
            ("exec \"/bin/sleep\", \"30\" or die", "")
        } else {
            ("sleep 30", " >/dev/null 2>&1")
        };
        format!(
            "/usr/bin/perl -MPOSIX -e 'setsid() or die; open(my $f, \">\", $ARGV[0]) or die; \
             close $f; {then}' '{ready}'{stdio} & echo $! > '{pid}'; i=0; \
             while [ ! -e '{ready}' ] && [ $i -lt 400 ]; do sleep 0.05; i=$((i+1)); done; exit 0",
            ready = ready.display(),
            pid = pid_file.display(),
        )
    }

    /// The key whose value, a path, makes this test binary play the child that leaves its run
    /// ([`leaving_child_role`]). This binary is no Apple platform binary, so the kernel shows its
    /// environment, the run's token among it, as it shows Node's.
    const LEAVING_CHILD: &str = "HQ_TEST_LEAVING_CHILD_READY";
    /// The key whose value is how long [`leaving_child_role`] lives, in milliseconds; 1500 unset.
    const LEAVING_CHILD_MS: &str = "HQ_TEST_LEAVING_CHILD_MS";

    /// Run alone, a test that passes. Run by a test's script with [`LEAVING_CHILD`] set, the child
    /// that leaves its run: it leads a session of its own, closes every descriptor above 2, points
    /// its stdout and stderr at /dev/null, notes the ready file the key names, lives as long as
    /// [`LEAVING_CHILD_MS`] says and exits, so neither the group, the held pipe nor the output sees it.
    #[test]
    fn leaving_child_role() {
        let Some(ready) = std::env::var_os(LEAVING_CHILD) else {
            return;
        };
        // SAFETY: setsid takes no arguments; close and dup2 take descriptor numbers only, and this
        // process holds nothing it reads again past them.
        unsafe {
            libc::setsid();
            for fd in 3..1024 {
                libc::close(fd);
            }
        }
        let null = File::options().write(true).open("/dev/null").unwrap();
        // SAFETY: as above; `null` is a live descriptor.
        unsafe {
            libc::dup2(null.as_raw_fd(), 1);
            libc::dup2(null.as_raw_fd(), 2);
        }
        drop(null);
        let ready = PathBuf::from(ready);
        File::create(&ready).unwrap();
        let life = std::env::var(LEAVING_CHILD_MS)
            .ok()
            .and_then(|ms| ms.parse().ok())
            .unwrap_or(1500);
        thread::sleep(Duration::from_millis(life));
        File::create(ready.with_extension("expired")).unwrap();
        std::process::exit(0);
    }

    /// The shell words that start [`leaving_child_role`] in the background for `life_ms`, its pid
    /// to `pid_file`. With `clear_env` it starts with no environment but its own keys, so the
    /// run's token is not in it and only the tracked set can find it.
    fn leaving_child_start(ready: &Path, pid_file: &Path, clear_env: bool, life_ms: u64) -> String {
        let exe = std::env::current_exe().unwrap();
        let env = if clear_env { "/usr/bin/env -i " } else { "" };
        format!(
            "{env}{LEAVING_CHILD}='{ready}' {LEAVING_CHILD_MS}={life_ms} '{exe}' --exact \
             heavy_queue::command_runner::tests::leaving_child_role --nocapture \
             --test-threads=1 >/dev/null 2>&1 & echo $! > '{pid}'; ",
            ready = ready.display(),
            exe = exe.display(),
            pid = pid_file.display(),
        )
    }

    /// Shell words that wait, at most 20 s, for `ready` to exist.
    fn wait_ready(ready: &Path) -> String {
        format!(
            "i=0; while [ ! -e '{ready}' ] && [ $i -lt 400 ]; do sleep 0.05; i=$((i+1)); done; ",
            ready = ready.display()
        )
    }

    /// A run's script that starts [`leaving_child_role`] in the background, its pid to
    /// `pid_file`. With `wait` the script waits for `ready` and lives 0.2 s more, so the child is
    /// tracked while its parent lives; without it the script exits at once, so the child may lose
    /// its parent before any read and only the token finds it. `clear_env` is as
    /// [`leaving_child_start`] has it.
    fn leaving_child_script(ready: &Path, pid_file: &Path, wait: bool, clear_env: bool) -> String {
        let then = if wait {
            format!("{}sleep 0.2; ", wait_ready(ready))
        } else {
            String::new()
        };
        format!(
            "{}{then}exit 0",
            leaving_child_start(ready, pid_file, clear_env, 1500)
        )
    }

    /// Whether `pid` is gone from the table, or a zombie.
    fn gone_or_zombie(pid: i32) -> bool {
        matches!(
            run_wide::run_proc(pid),
            Err(libc::ESRCH) | Ok(RunProc { zombie: true, .. })
        )
    }

    #[test]
    fn a_whole_run_keeps_its_slot_while_a_child_that_left_its_session_lives() {
        // With its environment cleared, the child is found by the tracked set alone.
        for (wait, clear_env) in [(true, false), (false, false), (true, true)] {
            let dir = tempfile::tempdir().unwrap();
            let ready = dir.path().join("ready");
            let pid_file = dir.path().join("pid");
            let helper = LeftHelper::new(pid_file.clone());
            let runner = CommandRunner::new().with_group_bound(Duration::from_millis(100));
            let script = leaving_child_script(&ready, &pid_file, wait, clear_env);
            let begun = Instant::now();
            let started = start_program_as(
                &runner,
                &dir,
                PathBuf::from(SH),
                &["-c", &script],
                false,
                Boundary::Run,
            );
            started.result.as_ref().unwrap();
            let end = started.end();
            let took = begun.elapsed();
            let child = helper.pid();
            assert_eq!(
                end,
                (Final::Released(0), None),
                "wait {wait} clear {clear_env}"
            );
            assert!(
                gone_or_zombie(child),
                "wait {wait} clear {clear_env}: the run ended before its child"
            );
            assert!(
                took >= Duration::from_millis(1400),
                "wait {wait} clear {clear_env}: it ended after {took:?}"
            );
            let output = started.output();
            assert_eq!(
                output.matches("slot stays held").count(),
                1,
                "wait {wait} clear {clear_env}: {output}"
            );
            runner.join_owners(PATIENCE).unwrap();
            assert_eq!(runner.unproven_ends(), 0, "wait {wait} clear {clear_env}");
            drop(helper);
        }
    }

    #[test]
    fn a_whole_runs_view_names_its_tracked_child_after_the_reap_and_a_cancel_then_ends_it() {
        let dir = tempfile::tempdir().unwrap();
        let ready = dir.path().join("ready");
        let pid_file = dir.path().join("pid");
        let helper = LeftHelper::new(pid_file.clone());
        let runner = CommandRunner::new();
        // Tracked while its parent waits for it, then left alone for 30 s.
        let script = format!(
            "{}{}sleep 0.2; exit 0",
            leaving_child_start(&ready, &pid_file, false, 30_000),
            wait_ready(&ready)
        );
        let begun = Instant::now();
        let started = start_program_as(
            &runner,
            &dir,
            PathBuf::from(SH),
            &["-c", &script],
            false,
            Boundary::Run,
        );
        started.result.as_ref().unwrap();
        let deadline = Instant::now() + PATIENCE;
        let child = loop {
            let found = started
                .notes
                .lock()
                .unwrap()
                .settling
                .iter()
                .flat_map(|view| &view.stragglers)
                .find(|s| s.kind == StragglerKind::Tracked)
                .map(|s| s.pid);
            if let Some(pid) = found {
                break pid;
            }
            assert!(Instant::now() < deadline, "no view named a tracked child");
            thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(child, helper.pid());
        runner.cancel(ID).unwrap();
        let (end, held) = started.end();
        assert_eq!((end, held), (Final::Cancelled(Some(0)), None));
        assert!(gone_or_zombie(child), "the cancel ended the child");
        assert!(
            begun.elapsed() < Duration::from_secs(20),
            "it did not live out its 30 s"
        );
        let output = started.output();
        assert!(
            output.contains(&format!("sent SIGTERM to pid {child}")),
            "{output}"
        );
        runner.join_owners(PATIENCE).unwrap();
        drop(helper);
    }

    #[test]
    fn a_group_run_frees_its_slot_while_such_a_child_still_runs() {
        let dir = tempfile::tempdir().unwrap();
        let ready = dir.path().join("ready");
        let pid_file = dir.path().join("pid");
        let helper = LeftHelper::new(pid_file.clone());
        let runner = CommandRunner::new().with_group_bound(Duration::from_millis(100));
        let started = start(
            &runner,
            &dir,
            &leaving_child_script(&ready, &pid_file, true, false),
        );
        started.result.as_ref().unwrap();
        let end = started.end();
        let child = helper.pid();
        let lives = !gone_or_zombie(child);
        drop(helper);
        assert_eq!(end, (Final::Released(0), None));
        assert!(lives, "the child the group cannot see still ran at the end");
        runner.join_owners(PATIENCE).unwrap();
        wait_group_empty(child);
    }

    #[test]
    fn a_cancel_ends_a_whole_runs_child_that_left_its_session_and_spares_a_bystander() {
        let dir = tempfile::tempdir().unwrap();
        let ready = dir.path().join("ready");
        let pid_file = dir.path().join("pid");
        let helper = LeftHelper::new(pid_file.clone());
        let control = dir.path().join("control");
        let mut shell = std::process::Command::new(SH);
        shell.arg("-c").arg(format!(
            "{}wait $!",
            leaving_child_start(&control, &dir.path().join("control-pid"), false, 0)
        ));
        let mut child = {
            let _spawning = SPAWNING.lock().unwrap_or_else(PoisonError::into_inner);
            shell.spawn().unwrap()
        };
        assert!(child.wait().unwrap().success());
        assert!(
            control.with_extension("expired").is_file(),
            "natural exit was not recorded"
        );
        // A process of this user that the run did not start, in a group of its own.
        let mut bystander = std::process::Command::new("/bin/sleep");
        std::os::unix::process::CommandExt::process_group(bystander.arg("30"), 0);
        let mut bystander = {
            let _spawning = SPAWNING.lock().unwrap_or_else(PoisonError::into_inner);
            Sleeper(bystander.spawn().unwrap())
        };
        let runner = CommandRunner::new();
        let script = format!(
            "{}wait",
            leaving_child_start(&ready, &pid_file, false, 30_000)
        );
        let started = start_program_as(
            &runner,
            &dir,
            PathBuf::from(SH),
            &["-c", &script],
            false,
            Boundary::Run,
        );
        started.result.as_ref().unwrap();
        let deadline = Instant::now() + PATIENCE;
        while !ready.exists() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(ready.exists(), "the detached child did not report ready");
        let child = helper.pid();
        runner.cancel(ID).unwrap();
        let (end, _) = started.end();
        let bystander_lived = bystander.0.try_wait().unwrap().is_none();
        assert_eq!(end, Final::Cancelled(Some(128 + libc::SIGTERM)));
        assert!(gone_or_zombie(child), "the cancel ended the child");
        assert!(
            !ready.with_extension("expired").try_exists().unwrap(),
            "child ended naturally"
        );
        assert!(bystander_lived, "a process the run did not start is spared");
        let output = started.output();
        assert!(
            output.contains(&format!("sent SIGTERM to pid {child}")),
            "{output}"
        );
        runner.join_owners(PATIENCE).unwrap();
        drop(helper);
    }

    /// Starts `helper_script` on `runner` and waits for its end: the run, its end, and its
    /// helper, ended when dropped.
    fn run_with_a_helper(
        runner: &CommandRunner,
        dir: &TempDir,
        keeps_output: bool,
    ) -> (Started, Heard, LeftHelper) {
        let ready = dir.path().join("ready");
        let pid_file = dir.path().join("pid");
        let helper = LeftHelper::new(pid_file.clone());
        let script = helper_script(&ready, &pid_file, keeps_output);
        let started = start(runner, dir, &script);
        started.result.as_ref().unwrap();
        let ended = started.end();
        // Fails here, not later, when the script never wrote the helper's pid.
        helper.pid();
        (started, ended, helper)
    }

    #[test]
    fn a_helper_that_left_the_group_and_keeps_only_the_held_pipe_is_seen_by_the_kept_pipe() {
        let dir = tempfile::tempdir().unwrap();
        let bound = Duration::from_millis(500);
        // The reading is asserted on, so its program gets the test's patience, not two seconds.
        let runner = CommandRunner::new()
            .with_group_bound(bound)
            .with_holder_reader(|path, own| lsof_holders_within(path, own, PATIENCE));
        let (started, ended, helper) = run_with_a_helper(&runner, &dir, false);
        let left = helper.pid();
        // SAFETY: `getpgid` only reads the process table.
        let left_group = unsafe { libc::getpgid(left) };
        assert_eq!(left_group, left, "the helper leads a group of its own");
        assert_eq!(
            ended,
            (
                Final::ExitHeld(0, HeldReason::NoEof),
                Some(HeldReason::NoEof)
            )
        );
        // A child that another test forks holds a copy of this process's descriptor of the
        // output until its exec closes it, and carries this program's name until then. The
        // reading may name such a copy; it names no other program. The copy is shown gone below.
        let own = std::env::current_exe().unwrap();
        let own = own.file_name().unwrap().to_string_lossy().into_owned();
        let readings = started.notes.lock().unwrap().holders.clone();
        let [Ok(reading)] = readings.as_slice() else {
            panic!("one reading that worked: {readings:?}");
        };
        let others: Vec<&Holder> = reading
            .named
            .iter()
            .filter(|holder| holder.program.is_empty() || !own.starts_with(&holder.program))
            .collect();
        assert!(
            others.is_empty() && reading.more == 0,
            "no other program holds the output: {reading:?}"
        );
        assert_eq!(
            output_free_once_copies_close(&started.output),
            Ok(true),
            "the output's probe alone reads free"
        );
        // Free proves only that no descriptor of the locked open is left. A copy of another open
        // of the file, this process's lockless read or a probe's, holds no lock, so the probe
        // cannot see it. The runner's own reader, read again until it names nobody, shows every
        // holder the first reading excused by name is gone.
        let own_pid = i32::try_from(std::process::id()).unwrap();
        let patience = Instant::now() + PATIENCE;
        loop {
            match lsof_holders(&started.output, own_pid) {
                Ok(holders) if holders.named.is_empty() && holders.more == 0 => break,
                reading => assert!(
                    Instant::now() < patience,
                    "a holder of the output stays: {reading:?}"
                ),
            }
            thread::sleep(Duration::from_millis(5));
        }
        let pipe = started
            .pipe
            .lock()
            .unwrap()
            .take()
            .expect("the run handed its held pipe's read end over");
        assert!(!pipe.at_eof().unwrap(), "the helper keeps the held pipe");

        drop(helper);
        let deadline = Instant::now() + PATIENCE;
        while !pipe.at_eof().unwrap() {
            assert!(
                Instant::now() < deadline,
                "the held pipe never read end of file"
            );
            thread::sleep(Duration::from_millis(50));
        }
        runner.join_owners(PATIENCE).unwrap();
        wait_group_empty(started.pgid());
        wait_group_empty(left);
    }

    #[test]
    fn a_run_kept_for_no_eof_names_the_pid_and_program_of_a_helper_that_holds_its_output() {
        let dir = tempfile::tempdir().unwrap();
        // The real lsof, with a bound no load on this machine reaches.
        let runner = CommandRunner::new()
            .with_group_bound(Duration::from_millis(500))
            .with_holder_reader(|path, own| lsof_holders_within(path, own, PATIENCE));
        let (started, ended, helper) = run_with_a_helper(&runner, &dir, true);
        let left = helper.pid();
        assert_eq!(
            ended,
            (
                Final::ExitHeld(0, HeldReason::NoEof),
                Some(HeldReason::NoEof)
            )
        );
        let holders = started.notes.lock().unwrap().holders.clone();
        let named = vec![Holder {
            pid: left,
            program: "sleep".to_string(),
        }];
        assert_eq!(
            holders,
            [Ok::<_, String>(Holders { named, more: 0 })],
            "the helper's pid and program name, and not this process"
        );
        assert_eq!(
            holders_text(&holders[0]),
            format!(
                "holders of the output file: pid {left} (sleep); holders of the held pipe are not \
                 read"
            ),
            "no argument of it"
        );
        drop(helper);
        runner.join_owners(PATIENCE).unwrap();
        wait_group_empty(started.pgid());
        wait_group_empty(left);
    }

    #[test]
    fn a_holders_reading_that_fails_or_times_out_says_not_read_and_the_end_is_unchanged() {
        fn timed_out(_: &Path, _: i32) -> HoldersRead {
            Err(format!("{LSOF} took longer than 2s"))
        }
        let dir = tempfile::tempdir().unwrap();
        let runner = CommandRunner::new()
            .with_group_bound(Duration::from_millis(500))
            .with_holder_reader(timed_out);
        let (started, ended, helper) = run_with_a_helper(&runner, &dir, false);
        let left = helper.pid();
        assert_eq!(
            ended,
            (
                Final::ExitHeld(0, HeldReason::NoEof),
                Some(HeldReason::NoEof)
            )
        );
        assert!(
            started.pipe.lock().unwrap().is_some(),
            "the held pipe is still handed over"
        );
        let holders = started.notes.lock().unwrap().holders.clone();
        assert_eq!(holders.len(), 1, "one reading: {holders:?}");
        assert_eq!(
            holders_text(&holders[0]),
            "holders: not read (/usr/sbin/lsof took longer than 2s)"
        );
        drop(helper);
        runner.join_owners(PATIENCE).unwrap();
        wait_group_empty(started.pgid());
        wait_group_empty(left);
    }

    #[test]
    fn a_holders_reading_keeps_pid_and_program_leaves_this_process_out_and_counts_past_eight() {
        let mut out = String::from("p100\ncservice\nf3\n");
        for pid in 200..210 {
            out.push_str(&format!("p{pid}\ncsleep\nf1\n"));
        }
        // A pid that does not parse takes no command line of its own or of the one before.
        out.push_str("pnone\ncghost\np300\nc\u{1b}[1mred\n");
        let holders = parse_holders(&out, 100);
        assert_eq!(holders.named.len(), HOLDERS_SHOWN);
        let sleep = |pid| Holder {
            pid,
            program: "sleep".to_string(),
        };
        assert_eq!(holders.named, (200..208).map(sleep).collect::<Vec<_>>());
        assert_eq!(holders.more, 3, "two more sleeps and pid 300");
        let red = parse_holders("p300\nc\u{1b}[1mred\n", 100);
        assert_eq!(
            red.named[0].program, "[1mred",
            "no control character is kept"
        );
        let hidden = parse_holders("p300\nc\u{202e}ev\u{200b}il\u{feff}\u{2066}\u{ad}\n", 100);
        assert_eq!(
            hidden.named[0].program, "evil",
            "no format or bidi control character is kept"
        );
        assert_eq!(
            parse_holders("p300\ncsleep-\u{e9}\n", 100).named[0].program,
            "sleep-\u{e9}",
            "a printable character outside ASCII is kept"
        );
        assert_eq!(parse_holders("", 100), Holders::default());
        assert_eq!(
            holders_text(&Ok(Holders::default())),
            "holders of the output file: none; holders of the held pipe are not read"
        );
        let one_more = Holders {
            named: vec![sleep(7)],
            more: 1,
        };
        assert_eq!(
            holders_text(&Ok(one_more)),
            "holders of the output file: pid 7 (sleep) and 1 more; holders of the held pipe are \
             not read"
        );
    }

    /// Waits, within [`PATIENCE`], until no process has `pid`, so a reaped child is told from a
    /// zombie: `kill` with signal 0 finds a zombie, and only its reap removes it.
    fn wait_pid_gone(pid: i32) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            // SAFETY: `kill` with signal 0 sends nothing.
            let found = unsafe { libc::kill(pid, 0) } == 0 || errno() != libc::ESRCH;
            if !found {
                return;
            }
            assert!(Instant::now() < deadline, "pid {pid} was never reaped");
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// One reading by `/bin/sh -c <script>` as the program, within [`PATIENCE`].
    fn read_by(script: &str) -> HoldersRead {
        let mut cmd = Command::new(SH);
        cmd.args(["-c", script]);
        Reading::start(cmd, PATIENCE)?.holders(1)
    }

    #[test]
    fn a_holders_reading_past_its_bound_kills_its_programs_group_and_reaps_it_in_time() {
        const BOUND: Duration = Duration::from_millis(100);
        // The program alone, a program whose own child keeps its pipes open, and a program that
        // closes its pipes and lives on.
        let programs: [(&str, &[&str], usize); 3] = [
            ("/bin/sleep", &["30"], 1),
            (SH, &["-c", "/bin/sleep 30 & wait"], 2),
            // Its pipes close at once, so the reading waits for its exit until the deadline.
            (SH, &["-c", "exec >/dev/null 2>&1; exec /bin/sleep 30"], 1),
        ];
        for (program, args, members) in programs {
            let mut cmd = Command::new(program);
            cmd.args(args);
            let reading = Reading::start(cmd, BOUND).unwrap();
            let pid = i32::try_from(reading.child.id()).unwrap();
            // Every process of the program is started before the reading waits, so the kill is
            // what ends them; the deadline may pass meanwhile, and the reading still ends it.
            let deadline = Instant::now() + PATIENCE;
            while group_members(pid).is_none_or(|found| found.len() < members) {
                assert!(
                    Instant::now() < deadline,
                    "{program} never started all of it"
                );
                thread::sleep(Duration::from_millis(20));
            }
            let asked = Instant::now();
            let read = reading.holders(1);
            assert!(
                asked.elapsed() < Duration::from_secs(5),
                "{program}: the reading returned at its bound, not at the program's end"
            );
            assert_eq!(read, Err(format!("{program} took longer than 100ms")));
            assert_eq!(
                holders_text(&read),
                format!("holders: not read ({program} took longer than 100ms)")
            );
            // The sleep lasts 30 s, past this wait: only the group's SIGKILL empties it this soon.
            wait_group_empty(pid);
            wait_pid_gone(pid);
        }
    }

    #[test]
    fn a_holders_reading_says_none_only_on_exit_0_or_on_a_silent_exit_1() {
        let sleep = |pid| Holder {
            pid,
            program: "sleep".to_string(),
        };
        let found = |named| Ok::<_, String>(Holders { named, more: 0 });
        assert_eq!(read_by("exit 0"), found(Vec::new()));
        assert_eq!(
            read_by("exit 1"),
            found(Vec::new()),
            "lsof's exit 1 for no holder"
        );
        assert_eq!(read_by("printf 'p42\\ncsleep\\n'"), found(vec![sleep(42)]));
        assert_eq!(
            read_by("printf 'p42\\ncsleep\\n'; echo 'a warning' >&2"),
            found(vec![sleep(42)]),
            "exit 0 reads its output whatever stderr says"
        );
        assert_eq!(
            read_by("echo 'lsof: status error on /x' >&2; echo more >&2; exit 1"),
            Err(format!("{SH} exit 1: lsof: status error on /x")),
            "the first stderr line"
        );
        assert_eq!(
            read_by("printf 'p42\\ncsleep\\n'; exit 1"),
            Err(format!("{SH} exit 1")),
            "exit 1 with output is not a reading of none"
        );
        assert_eq!(read_by("exit 2"), Err(format!("{SH} exit 2")));
        assert_eq!(
            read_by("printf ' bad\\033[1m\\342\\200\\256x \\nsecond\\n' >&2; exit 3"),
            Err(format!("{SH} exit 3: bad[1mx")),
            "no control, format or bidi character is kept"
        );
        let long = "x".repeat(ERROR_LINE_MAX + 50);
        assert_eq!(
            read_by(&format!("echo {long} >&2; exit 4")),
            Err(format!("{SH} exit 4: {}", &long[..ERROR_LINE_MAX])),
            "the line is bounded"
        );
        let killed = read_by("kill -9 $$");
        assert!(
            killed
                .as_ref()
                .is_err_and(|why| why.starts_with(&format!("{SH} ended with signal: 9"))),
            "a death by signal is not read: {killed:?}"
        );
    }

    #[test]
    fn a_run_whose_held_pipe_closed_hands_no_pipe_over() {
        let dir = tempfile::tempdir().unwrap();
        let runner = CommandRunner::new();
        let started = start(&runner, &dir, "exit 0");
        started.result.as_ref().unwrap();
        assert_eq!(started.end(), (Final::Released(0), None));
        finish(&runner, &started);
        assert!(
            started.pipe.lock().unwrap().is_none(),
            "a released run keeps no pipe"
        );
        assert!(
            started.notes.lock().unwrap().holders.is_empty(),
            "a released run takes no reading"
        );
    }

    #[test]
    fn cancel_ends_a_long_sleep_and_reports_it() {
        let dir = tempfile::tempdir().unwrap();
        let runner = CommandRunner::new();
        let began = Instant::now();
        let started = start(&runner, &dir, "sleep 12");
        started.result.as_ref().unwrap();
        runner.cancel(ID).unwrap();
        let (end, _) = started.end();
        assert_eq!(end, Final::Cancelled(Some(128 + libc::SIGTERM)));
        assert!(
            began.elapsed() < Duration::from_secs(8),
            "the sleep did not run out"
        );
        assert_eq!(runner.signals_sent(), 1);
        assert!(runner.cancel(ID).is_err(), "an ended run is not live");
        finish(&runner, &started);
    }

    #[test]
    fn a_spawn_whose_record_is_refused_runs_to_its_end_unsignalled_and_held() {
        let dir = tempfile::tempdir().unwrap();
        let runner = CommandRunner::new();
        let began = Instant::now();
        let script = ["-c", "sleep 1"];
        let started = start_program(&runner, &dir, PathBuf::from(SH), &script, true);
        started.result.as_ref().unwrap();
        assert_eq!(
            started.end(),
            (
                Final::FailedHeld(HeldReason::SpawnUnrecorded),
                Some(HeldReason::SpawnUnrecorded)
            )
        );
        assert!(
            began.elapsed() >= Duration::from_millis(900),
            "the child ran to its own end"
        );
        assert_eq!(
            runner.signals_sent(),
            0,
            "an unrecorded run is never signalled"
        );
        runner.join_owners(PATIENCE).unwrap();
        assert_eq!(runner.unproven_ends(), 1);
    }

    /// A small bound, read often, so a test passes it with a few kilobytes.
    const SMALL: OutputBound = OutputBound {
        max: 4096,
        poll: Duration::from_millis(20),
    };

    #[test]
    fn a_run_whose_output_passes_the_bound_is_stopped_once_and_its_file_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let runner = CommandRunner::new().with_output_bound(SMALL);
        // 200 lines of 41 bytes pass the bound; the sleep keeps the run alive until its stop.
        let script = "i=0; while [ $i -lt 200 ]; do echo 0123456789012345678901234567890123456789; \
                      i=$((i+1)); done; exec sleep 20";
        let started = start(&runner, &dir, script);
        started.result.as_ref().unwrap();
        let (end, _) = started.end();
        assert_eq!(end, Final::Cancelled(Some(128 + libc::SIGTERM)));
        let (passes, stopped) = started.bounded.lock().unwrap().clone();
        assert!(stopped, "the end is the bound's stop");
        assert_eq!(passes.len(), 1, "the bound acts once: {passes:?}");
        assert!(passes[0].0 > SMALL.max && passes[0].1, "{passes:?}");
        // The child may still write after the last line, so only its one copy is asserted.
        let text = started.output();
        assert_eq!(text.matches(&bound_line(SMALL.max)).count(), 1, "{text:?}");
        finish(&runner, &started);
        assert_eq!(runner.signals_sent(), 1);
    }

    #[test]
    fn a_run_under_the_bound_is_never_signalled() {
        let dir = tempfile::tempdir().unwrap();
        let runner = CommandRunner::new().with_output_bound(SMALL);
        let started = start(&runner, &dir, "echo small; sleep 1");
        started.result.as_ref().unwrap();
        assert_eq!(started.end(), (Final::Released(0), None));
        assert_eq!(*started.bounded.lock().unwrap(), (Vec::new(), false));
        assert_eq!(started.output(), "small\n");
        finish(&runner, &started);
        assert_eq!(runner.signals_sent(), 0);
    }

    /// When dropped, also on a failed assertion, joins the runner's owners and waits within
    /// [`PATIENCE`] for the run's group to empty, so no child outlives its test. It signals
    /// nothing: each child of these tests ends by itself within [`PATIENCE`].
    struct Reaped<'a> {
        runner: &'a CommandRunner,
        started: &'a Started,
    }

    impl Drop for Reaped<'_> {
        fn drop(&mut self) {
            let _ = self.runner.join_owners(PATIENCE);
            let record = *self
                .started
                .spawned
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some((_, pgid, _)) = record {
                let deadline = Instant::now() + PATIENCE;
                while !group_is_empty(pgid) && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(50));
                }
            }
        }
    }

    /// A script that ignores SIGTERM, as does the sleep it becomes; it ends by itself well within
    /// [`PATIENCE`]. Under [`CommandRunner::with_term_ignored`] it ignores SIGTERM from its start,
    /// so no limit can come before its trap.
    const IGNORES_TERM: &str = "trap '' TERM; exec /bin/sleep 15";
    const LIMIT: Duration = Duration::from_secs(1);
    const GRACE: Duration = Duration::from_millis(300);

    /// The one SIGKILL the run's completion heard was for `cause`, and was sent on a proof of the
    /// run's own unreaped leader: its pid and group as recorded, this process its parent, and its
    /// start time unchanged since the spawn.
    fn assert_killed(started: &Started, cause: KillCause) {
        let record = *started.spawned.lock().unwrap();
        let (_, pgid, start) = record.expect("no spawn was recorded");
        let notes = started.notes.lock().unwrap();
        assert_eq!(notes.kills.len(), 1, "{notes:?}");
        let (heard, tried) = &notes.kills[0];
        assert_eq!(*heard, cause);
        let proof = tried.as_ref().expect("the SIGKILL was sent");
        assert_eq!((proof.pid, proof.pgid), (pgid, pgid));
        assert_eq!(proof.ppid, i32::try_from(std::process::id()).unwrap());
        assert_eq!((proof.recorded_start, proof.start_now), (start, start));
    }

    #[test]
    fn a_run_that_ignores_sigterm_at_its_run_limit_is_killed_after_the_grace() {
        let dir = tempfile::tempdir().unwrap();
        let runner = CommandRunner::new()
            .with_run_limit(Some(LIMIT))
            .with_kill_grace(GRACE)
            .with_term_ignored();
        let began = Instant::now();
        let started = start(&runner, &dir, IGNORES_TERM);
        let reaped = Reaped {
            runner: &runner,
            started: &started,
        };
        started.result.as_ref().unwrap();
        let (end, held) = started.end();
        assert_eq!(end, Final::Cancelled(Some(128 + libc::SIGKILL)));
        assert_eq!(
            runner.ended_by(),
            [Some(libc::SIGKILL)],
            "it died by the SIGKILL"
        );
        assert_eq!(held, None, "the run's own evidence proved its group empty");
        assert!(
            began.elapsed() >= LIMIT + GRACE,
            "the SIGKILL waited out the grace"
        );
        {
            let notes = started.notes.lock().unwrap();
            assert_eq!(notes.limited_end, Some(RUN_LIMIT_KILLED));
            assert_eq!(
                notes.limits,
                [(true, false)],
                "the limit sent the one SIGTERM"
            );
        }
        assert_killed(&started, KillCause::RunLimit);
        drop(reaped);
        assert!(group_is_empty(started.pgid()));
        assert_eq!((runner.signals_sent(), runner.kills_sent()), (1, 1));
    }

    #[test]
    fn a_run_that_stops_at_its_sigterm_gets_no_sigkill() {
        let dir = tempfile::tempdir().unwrap();
        let runner = CommandRunner::new()
            .with_run_limit(Some(Duration::from_millis(200)))
            .with_kill_grace(GRACE);
        let started = start(&runner, &dir, "exec /bin/sleep 15");
        let reaped = Reaped {
            runner: &runner,
            started: &started,
        };
        started.result.as_ref().unwrap();
        let (end, _) = started.end();
        assert_eq!(end, Final::Cancelled(Some(128 + libc::SIGTERM)));
        {
            let notes = started.notes.lock().unwrap();
            assert_eq!(notes.limited_end, Some(RUN_LIMITED));
            assert_eq!(notes.limits, [(true, false)]);
            assert!(notes.kills.is_empty(), "{notes:?}");
        }
        drop(reaped);
        assert_eq!((runner.signals_sent(), runner.kills_sent()), (1, 0));
    }

    #[test]
    fn with_no_run_limit_no_signal_is_ever_sent() {
        let dir = tempfile::tempdir().unwrap();
        // The grace alone sets no limit, so a child that ignores SIGTERM runs past any grace to
        // its own end.
        let runner = CommandRunner::new()
            .with_kill_grace(Duration::from_millis(50))
            .with_term_ignored();
        let began = Instant::now();
        let started = start(&runner, &dir, "trap '' TERM; exec /bin/sleep 1");
        let reaped = Reaped {
            runner: &runner,
            started: &started,
        };
        started.result.as_ref().unwrap();
        assert_eq!(started.end(), (Final::Released(0), None));
        assert!(
            began.elapsed() >= Duration::from_millis(900),
            "the run went on to its own end"
        );
        {
            let notes = started.notes.lock().unwrap();
            assert!(
                notes.limits.is_empty() && notes.kills.is_empty(),
                "{notes:?}"
            );
            assert_eq!(notes.limited_end, None);
        }
        drop(reaped);
        assert_eq!((runner.signals_sent(), runner.kills_sent()), (0, 0));
    }

    #[test]
    fn a_child_reaped_before_the_graces_end_gets_no_sigkill() {
        let dir = tempfile::tempdir().unwrap();
        // The child ignores its SIGTERM at the limit and ends by itself two seconds later, long
        // before the grace runs out.
        let grace = Duration::from_secs(10);
        let runner = CommandRunner::new()
            .with_run_limit(Some(LIMIT))
            .with_kill_grace(grace)
            .with_term_ignored();
        let began = Instant::now();
        let started = start(&runner, &dir, "trap '' TERM; /bin/sleep 3; exit 0");
        let reaped = Reaped {
            runner: &runner,
            started: &started,
        };
        started.result.as_ref().unwrap();
        let (end, _) = started.end();
        assert_eq!(end, Final::Cancelled(Some(0)), "it exited by itself");
        assert!(began.elapsed() < LIMIT + grace, "the grace never ran out");
        {
            let notes = started.notes.lock().unwrap();
            assert_eq!(notes.limited_end, Some(RUN_LIMITED));
            assert_eq!(notes.limits, [(true, false)]);
            assert!(notes.kills.is_empty(), "{notes:?}");
        }
        drop(reaped);
        assert_eq!((runner.signals_sent(), runner.kills_sent()), (1, 0));
    }

    #[test]
    fn an_accepted_cancel_of_a_run_that_ignores_sigterm_is_killed_after_the_grace_with_no_run_limit()
     {
        let dir = tempfile::tempdir().unwrap();
        let ready = dir.path().join("ready");
        // It says when its trap is set, so the cancel comes after it.
        let script = format!(
            "trap '' TERM; : > '{}'; exec /bin/sleep 15",
            ready.display()
        );
        let runner = CommandRunner::new().with_kill_grace(GRACE);
        let started = start(&runner, &dir, &script);
        let reaped = Reaped {
            runner: &runner,
            started: &started,
        };
        started.result.as_ref().unwrap();
        let deadline = Instant::now() + PATIENCE;
        while !ready.exists() {
            assert!(Instant::now() < deadline, "the trap was never set");
            thread::sleep(Duration::from_millis(20));
        }
        let cancelled = Instant::now();
        runner.cancel(ID).unwrap();
        let (end, _) = started.end();
        assert_eq!(end, Final::Cancelled(Some(128 + libc::SIGKILL)));
        assert_eq!(
            runner.ended_by(),
            [Some(libc::SIGKILL)],
            "it died by the SIGKILL"
        );
        assert!(
            cancelled.elapsed() >= GRACE,
            "the SIGKILL waited out the grace"
        );
        assert_killed(&started, KillCause::StopRun);
        {
            let notes = started.notes.lock().unwrap();
            assert!(notes.limits.is_empty(), "{notes:?}");
            assert_eq!(notes.limited_end, None, "a cancel keeps its own end");
        }
        drop(reaped);
        assert!(group_is_empty(started.pgid()));
        assert_eq!((runner.signals_sent(), runner.kills_sent()), (1, 1));
    }

    #[test]
    fn a_run_that_ignores_the_output_bounds_sigterm_is_killed_only_once_a_run_limit_is_set() {
        // It sets its trap before it writes, so the bound's SIGTERM always finds it set.
        let script = |sleep: u32| {
            format!(
                "trap '' TERM; i=0; while [ $i -lt 200 ]; do \
                 echo 0123456789012345678901234567890123456789; i=$((i+1)); done; \
                 exec /bin/sleep {sleep}"
            )
        };
        // With a limit, the limit finds the bound's SIGTERM sent, so it sends no second one and
        // arms the SIGKILL. The limit leaves the bound time to act first.
        let dir = tempfile::tempdir().unwrap();
        let runner = CommandRunner::new()
            .with_output_bound(SMALL)
            .with_run_limit(Some(Duration::from_secs(3)))
            .with_kill_grace(GRACE);
        let started = start(&runner, &dir, &script(15));
        let reaped = Reaped {
            runner: &runner,
            started: &started,
        };
        started.result.as_ref().unwrap();
        let (end, _) = started.end();
        assert_eq!(end, Final::Cancelled(Some(128 + libc::SIGKILL)));
        assert_eq!(
            runner.ended_by(),
            [Some(libc::SIGKILL)],
            "it died by the SIGKILL"
        );
        assert!(
            started.bounded.lock().unwrap().1,
            "the end is the bound's stop"
        );
        {
            let notes = started.notes.lock().unwrap();
            assert_eq!(notes.limits, [(false, true)]);
            assert_eq!(notes.stopped_end, Some(OUTPUT_STOPPED_KILLED));
        }
        assert_killed(&started, KillCause::RunLimit);
        drop(reaped);
        assert_eq!((runner.signals_sent(), runner.kills_sent()), (1, 1));

        // With none, the run outlives the bound's SIGTERM and ends by itself.
        let dir = tempfile::tempdir().unwrap();
        let runner = CommandRunner::new()
            .with_output_bound(SMALL)
            .with_kill_grace(GRACE);
        let started = start(&runner, &dir, &script(2));
        let reaped = Reaped {
            runner: &runner,
            started: &started,
        };
        started.result.as_ref().unwrap();
        let (end, _) = started.end();
        assert_eq!(end, Final::Cancelled(Some(0)));
        assert!(started.bounded.lock().unwrap().1);
        {
            let notes = started.notes.lock().unwrap();
            assert!(
                notes.limits.is_empty() && notes.kills.is_empty(),
                "{notes:?}"
            );
            assert_eq!(notes.stopped_end, Some(OUTPUT_STOPPED));
        }
        drop(reaped);
        assert_eq!((runner.signals_sent(), runner.kills_sent()), (1, 0));
    }

    /// A pid no process has: above the highest pid macOS gives.
    const NO_PID: i32 = 0x3fff_fff0;

    use super::run_wide::tests::{LEADER, leader_alone, proc};

    #[test]
    fn after_the_reap_a_whole_run_waits_past_the_group_bound_for_its_straggler_then_is_released() {
        let dir = tempfile::tempdir().unwrap();
        let (path, output, output_end) = held_file(&dir, 0);
        let (mut table, mut run) = leader_alone();
        table.procs.insert(1001, proc(LEADER, 1001, 11));
        run.scan(&mut table, false);
        // The leader was reaped and launchd took its child, which ends after a few more reads.
        table.procs.remove(&LEADER);
        table.procs.insert(1001, proc(1, 1001, 11));
        table.reads_left.insert(1001, 5);
        let limits = Limits {
            group: Duration::ZERO,
            ..KILL_ONLY
        };
        let (seen, due) = (Seen::default(), kill_due_only());
        let at = Watched {
            seen: &seen,
            due: &due,
        };
        let settled = settle_run(
            &mut table,
            LEADER,
            &output_end,
            &output,
            limits,
            &mut run,
            at,
            &mut |_| {},
        );
        assert!(settled.eof && settled.group_empty && settled.reader_done && settled.readable);
        assert!(!table.procs.contains_key(&1001), "it ended first");
        assert!(
            table.sent.is_empty(),
            "no stop, no signal: {:?}",
            table.sent
        );
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches("slot stays held").count(), 1, "{text}");
        assert!(text.contains("its processes 1001 still run"), "{text}");
    }

    #[test]
    fn after_the_reap_a_whole_runs_view_is_heard_each_time_it_changes() {
        let dir = tempfile::tempdir().unwrap();
        let (_path, output, _) = held_file(&dir, 0);
        let (mut table, mut run) = leader_alone();
        table.procs.insert(1001, proc(LEADER, 1001, 11));
        table.procs.insert(1002, proc(LEADER, 1002, 12));
        run.scan(&mut table, false);
        table.procs.remove(&LEADER);
        table.reads_left.insert(1001, 3);
        table.reads_left.insert(1002, 9);
        let (end, output_end) = mpsc::channel();
        table.eof_on_listing = Some(end);
        let (seen, due) = (Seen::default(), kill_due_only());
        let at = Watched {
            seen: &seen,
            due: &due,
        };
        let mut views = Vec::new();
        let settled = settle_run(
            &mut table,
            LEADER,
            &output_end,
            &output,
            KILL_ONLY,
            &mut run,
            at,
            &mut |note| {
                if let Note::Settling(view) = note {
                    views.push(view);
                }
            },
        );
        assert!(settled.group_empty && !settled.bounded && !settled.limited);
        let tracked = |pid, start_us| run_wide::Straggler {
            pid,
            program: None,
            start_us,
            kind: StragglerKind::Tracked,
        };
        let reaped_at = views.first().expect("a settling notification").reaped_at;
        let view = |output_open, stragglers| run_wide::Settling {
            reaped_at,
            stragglers,
            group_empty: Some(true),
            output_open,
            unread: None,
        };
        assert_eq!(
            views,
            [
                view(true, vec![tracked(1001, 11), tracked(1002, 12)]),
                view(false, vec![tracked(1001, 11), tracked(1002, 12)]),
                view(false, vec![tracked(1002, 12)]),
            ],
            "once per change"
        );
    }

    #[test]
    fn a_run_limit_that_passes_after_the_reap_stops_the_stragglers_and_ends_the_run_as_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let (_path, output, output_end) = held_file(&dir, 0);
        let (mut table, mut run) = leader_alone();
        table.procs.insert(1001, proc(LEADER, 1001, 11));
        run.scan(&mut table, false);
        table.procs.remove(&LEADER);
        table.reads_left.insert(1001, 8);
        let seen = Seen::default();
        let mut due = kill_due_only();
        due.term_at = Some(Instant::now());
        let limits = Limits {
            grace: Duration::ZERO,
            ..KILL_ONLY
        };
        let at = Watched {
            seen: &seen,
            due: &due,
        };
        let mut heard = Vec::new();
        let settled = settle_run(
            &mut table,
            LEADER,
            &output_end,
            &output,
            limits,
            &mut run,
            at,
            &mut |note| {
                if let Note::RunLimit { signal, earlier } = note {
                    heard.push((signal, earlier));
                }
            },
        );
        assert!(settled.limited && settled.stragglers_killed && !settled.bounded);
        assert_eq!(heard, [(Signal::Exited, false)], "heard once");
        assert_eq!(table.sent, [(1001, libc::SIGTERM), (1001, libc::SIGKILL)]);
        assert!(table.decision.cancelled(), "the limit decided the run");
    }

    #[test]
    fn output_past_the_bound_after_the_reap_stops_the_stragglers_and_ends_the_run_as_the_bound() {
        let dir = tempfile::tempdir().unwrap();
        let (path, output, output_end) = held_file(&dir, 100);
        let (mut table, mut run) = leader_alone();
        table.procs.insert(1001, proc(LEADER, 1001, 11));
        run.scan(&mut table, false);
        table.procs.remove(&LEADER);
        table.reads_left.insert(1001, 8);
        let (seen, due) = (Seen::default(), kill_due_only());
        let limits = Limits {
            output: OutputBound {
                max: 10,
                poll: Duration::ZERO,
            },
            grace: Duration::ZERO,
            ..KILL_ONLY
        };
        let at = Watched {
            seen: &seen,
            due: &due,
        };
        let mut sizes = Vec::new();
        let settled = settle_run(
            &mut table,
            LEADER,
            &output_end,
            &output,
            limits,
            &mut run,
            at,
            &mut |note| {
                if let Note::OutputPassed(size, _) = note {
                    sizes.push(size);
                }
            },
        );
        assert!(settled.bounded && !settled.limited && !settled.stragglers_killed);
        assert_eq!(sizes.len(), 1, "heard once: {sizes:?}");
        assert_eq!(
            table.sent,
            [(1001, libc::SIGTERM)],
            "the bound alone asks no SIGKILL"
        );
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches(&bound_line(10)).count(), 1, "{text}");
    }

    #[test]
    fn output_that_still_grows_after_the_bound_passed_after_the_reap_arms_the_stragglers_sigkill() {
        let dir = tempfile::tempdir().unwrap();
        let (path, output, output_end) = held_file(&dir, 100);
        let (mut table, mut run) = leader_alone();
        table.procs.insert(1001, proc(LEADER, 1001, 11));
        run.scan(&mut table, false);
        table.procs.remove(&LEADER);
        table.reads_left.insert(1001, 12);
        let (seen, due) = (Seen::default(), kill_due_only());
        let limits = Limits {
            output: OutputBound {
                max: 10,
                poll: Duration::ZERO,
            },
            grace: Duration::ZERO,
            ..KILL_ONLY
        };
        let at = Watched {
            seen: &seen,
            due: &due,
        };
        // A straggler that ignores its SIGTERM and writes on.
        let stop_writing = Arc::new(AtomicBool::new(false));
        let writer = {
            let (path, stop_writing) = (path.clone(), Arc::clone(&stop_writing));
            thread::spawn(move || {
                let mut file = fs::OpenOptions::new().append(true).open(path).unwrap();
                while !stop_writing.load(Ordering::SeqCst) {
                    file.write_all(b"more\n").unwrap();
                    thread::sleep(Duration::from_millis(2));
                }
            })
        };
        let settled = settle_run(
            &mut table,
            LEADER,
            &output_end,
            &output,
            limits,
            &mut run,
            at,
            &mut |_| {},
        );
        stop_writing.store(true, Ordering::SeqCst);
        writer.join().unwrap();
        assert!(settled.bounded && settled.stragglers_killed);
        assert_eq!(table.sent, [(1001, libc::SIGTERM), (1001, libc::SIGKILL)]);
    }

    #[test]
    fn a_cancel_before_the_first_scan_keeps_the_detached_child_when_the_leader_exits() {
        let dir = tempfile::tempdir().unwrap();
        let (_, output, output_end) = held_file(&dir, 0);
        let (mut table, mut run) = leader_alone();
        table.procs.insert(1001, proc(LEADER, 1001, 11));
        table.procs.insert(1002, proc(1, 1002, 12));
        table.reads_left.insert(1001, 8);
        table.events.extend([Event::Cancel, Event::Exit]);
        table.decision.cancel(|| Ok(())).unwrap();
        let watch = Watch {
            pid: LEADER,
            identity: Identity::Proven(ProcInfo {
                pgid: LEADER,
                start: 10,
                ..INFO
            }),
            recorded: true,
            watch: Ok(()),
        };
        let ended = own_in(
            &mut table,
            &watch,
            &output_end,
            &output,
            KILL_ONLY,
            &Arc::new(AtomicBool::new(true)),
            &mut |_| {},
            Some(&mut run),
        );
        assert_eq!(ended.end, Final::Cancelled(Some(0)));
        assert_eq!(table.sent, [(1001, libc::SIGTERM)]);
    }

    #[test]
    fn a_group_sigterm_reaches_the_stayer_but_the_child_that_left_needs_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let (_, output, _output_end) = held_file(&dir, 0);
        let (mut table, mut run) = leader_alone();
        table.procs.insert(1001, proc(LEADER, LEADER, 11));
        table.procs.insert(1002, proc(LEADER, LEADER, 12));
        run.scan(&mut table, false);
        table.procs.insert(1001, proc(LEADER, 1001, 11));
        let seen = Seen {
            signals: 1,
            termed_at: Some(Instant::now()),
            ..Seen::default()
        };
        watch_run(
            &mut table,
            &mut run,
            &seen,
            &kill_due_only(),
            &output,
            KILL_ONLY,
            true,
        );
        assert_eq!(table.sent, [(1001, libc::SIGTERM)]);
    }

    #[test]
    fn a_cancel_whose_group_sigterm_was_not_sent_still_stops_the_stragglers_before_the_reap() {
        let dir = tempfile::tempdir().unwrap();
        let (_path, output, _output_end) = held_file(&dir, 0);
        let (mut table, mut run) = leader_alone();
        table.procs.insert(1001, proc(LEADER, 1001, 11));
        let (seen, due) = (Seen::default(), kill_due_only());
        let limits = Limits {
            grace: Duration::from_secs(3600),
            ..KILL_ONLY
        };
        run.scan(&mut table, false);
        watch_run(&mut table, &mut run, &seen, &due, &output, limits, false);
        assert!(table.sent.is_empty(), "no stop, no signal");
        // The cancel was accepted, but the leader could not be read, so its group got nothing.
        table.decision.cancel(|| Ok(())).unwrap();
        assert_eq!(seen.signals, 0);
        run.scan(&mut table, false);
        watch_run(&mut table, &mut run, &seen, &due, &output, limits, false);
        assert_eq!(table.sent, [(1001, libc::SIGTERM)]);
    }

    #[test]
    fn a_cancel_after_the_reap_sends_a_straggler_one_sigterm_and_one_sigkill_and_the_group_none() {
        let dir = tempfile::tempdir().unwrap();
        let (_path, output, output_end) = held_file(&dir, 0);
        let (mut table, mut run) = leader_alone();
        table.procs.insert(1001, proc(LEADER, 1001, 11));
        run.scan(&mut table, false);
        table.procs.remove(&LEADER);
        table.procs.insert(1001, proc(1, 1001, 11));
        table.reads_left.insert(1001, 8);
        table.decision.cancel(|| Ok(())).unwrap();
        let seen = Seen {
            stop_run: Arc::new(AtomicBool::new(true)),
            ..Seen::default()
        };
        let due = kill_due_only();
        let limits = Limits {
            group: Duration::from_secs(3600),
            grace: Duration::ZERO,
            ..KILL_ONLY
        };
        let at = Watched {
            seen: &seen,
            due: &due,
        };
        let settled = settle_run(
            &mut table,
            LEADER,
            &output_end,
            &output,
            limits,
            &mut run,
            at,
            &mut |_| {},
        );
        assert!(settled.group_empty);
        assert_eq!(table.sent, [(1001, libc::SIGTERM), (1001, libc::SIGKILL)]);
        assert!(
            counted_kills::sent().is_empty(),
            "the reaped leader's group gets nothing"
        );
    }

    #[test]
    fn the_services_leftover_stop_after_the_reap_stops_a_straggler_and_leaves_the_decision_open() {
        let dir = tempfile::tempdir().unwrap();
        let (_path, output, output_end) = held_file(&dir, 0);
        let (mut table, run) = leader_alone();
        let flag = Arc::new(AtomicBool::new(false));
        let mut run = run.with_leftovers(Arc::clone(&flag));
        table.procs.insert(1001, proc(LEADER, 1001, 11));
        run.scan(&mut table, false);
        table.procs.remove(&LEADER);
        table.procs.insert(1001, proc(1, 1001, 11));
        table.reads_left.insert(1001, 8);
        // Asked as the service asks it, once the leader was reaped.
        flag.store(true, Ordering::SeqCst);
        let (seen, due) = (Seen::default(), kill_due_only());
        let limits = Limits {
            group: Duration::from_secs(3600),
            grace: Duration::ZERO,
            ..KILL_ONLY
        };
        let at = Watched {
            seen: &seen,
            due: &due,
        };
        let settled = settle_run(
            &mut table,
            LEADER,
            &output_end,
            &output,
            limits,
            &mut run,
            at,
            &mut |_| {},
        );
        assert!(settled.group_empty && settled.stragglers_killed);
        assert!(!settled.bounded && !settled.limited);
        assert_eq!(settled.leftovers, Some(vec![1001]), "the pids it reached");
        assert_eq!(table.sent, [(1001, libc::SIGTERM), (1001, libc::SIGKILL)]);
        assert!(
            !table.decision.cancelled(),
            "the run is not cancelled, so its program's exit stands"
        );
        assert!(
            counted_kills::sent().is_empty(),
            "the reaped leader's group gets nothing"
        );
    }

    #[test]
    fn the_leftover_stops_reason_names_the_stop_and_at_most_the_shown_pids() {
        let none = leftovers_stopped_reason(&[]);
        assert!(none.starts_with(LEFTOVERS_STOPPED) && none.contains("no tracked process"));
        let two = leftovers_stopped_reason(&[11, 12]);
        assert_eq!(two, format!("{LEFTOVERS_STOPPED}: pids 11, 12"));
        let many: Vec<i32> = (1..=10).collect();
        let cut = leftovers_stopped_reason(&many);
        assert!(
            cut.ends_with("pids 1, 2, 3, 4, 5, 6, 7, 8 and 2 more"),
            "{cut}"
        );
    }

    /// A stand-in kernel for one owner: its events come in order, and it counts its timed waits.
    /// Its process table gives `first_table` at its first read when set, then `table` for every
    /// pid (none by default), its child runs for `running` reaps that do not wait, and it never
    /// signals: the owner's SIGTERM goes to `killpg`, which reaches only the group the test names
    /// ([`NO_PID`] unless the test owns a real child), and its SIGKILL to the stand-in the test
    /// gives it. With `operator` set, a cancel's event is read only after an operator's stop-run
    /// was accepted on the decision, as [`accept_cancel`] posts it.
    struct Kernel {
        events: Vec<Option<Event>>,
        decision: Decision,
        timed_waits: usize,
        first_table: Option<Result<ProcInfo, i32>>,
        table: Result<ProcInfo, i32>,
        running: usize,
        operator: bool,
        /// Reads a whole-run scan takes; a cargo run's owner takes none.
        scans: usize,
    }

    impl Kernel {
        fn new(events: &[Option<Event>]) -> Self {
            Self {
                events: events.iter().rev().copied().collect(),
                decision: Decision::default(),
                timed_waits: 0,
                first_table: None,
                table: Err(libc::ESRCH),
                running: 0,
                operator: false,
                scans: 0,
            }
        }
    }

    impl Sys for Kernel {
        fn own_pid(&self) -> i32 {
            100
        }

        fn decision(&self) -> &Decision {
            &self.decision
        }

        fn watch_exit(&mut self, _pid: i32) -> Result<(), i32> {
            Ok(())
        }

        fn next_event(&mut self, timeout: Option<Duration>) -> Result<Option<Event>, i32> {
            if timeout.is_some() {
                self.timed_waits += 1;
            }
            // A script that ran out fails the wait, so no test blocks.
            let event = self.events.pop().ok_or(libc::EIO)?;
            if self.operator && event == Some(Event::Cancel) {
                self.decision.cancel(|| Ok(())).unwrap();
            }
            Ok(event)
        }

        fn reap(&mut self, _pid: i32) -> Result<Wait, i32> {
            Ok(Wait::Exited(0))
        }

        fn try_reap(&mut self, _pid: i32) -> Result<Option<Wait>, i32> {
            if self.running == 0 {
                return Ok(Some(Wait::Exited(0)));
            }
            self.running -= 1;
            Ok(None)
        }

        fn proc_info(&mut self, _pid: i32) -> Result<ProcInfo, i32> {
            self.first_table.take().unwrap_or(self.table)
        }

        fn group_pids(&mut self, _pgid: i32, _capacity: usize) -> Result<Vec<i32>, i32> {
            Ok(Vec::new())
        }

        fn children_kept(&mut self) -> Result<bool, i32> {
            Ok(true)
        }

        fn terminate(&mut self, _pid: i32) -> Result<(), i32> {
            panic!("the command runner's owner never signals through terminate");
        }

        fn child_pids(&mut self, _ppid: i32, _capacity: usize) -> Result<Vec<i32>, i32> {
            self.scans += 1;
            Ok(Vec::new())
        }

        fn uid_pids(&mut self, _uid: u32, _capacity: usize) -> Result<Vec<i32>, i32> {
            self.scans += 1;
            Ok(Vec::new())
        }

        fn run_proc(&mut self, _pid: i32) -> Result<RunProc, i32> {
            self.scans += 1;
            Err(libc::ESRCH)
        }

        fn has_env(&mut self, _pid: i32, _entry: &str) -> Result<bool, i32> {
            self.scans += 1;
            Ok(false)
        }

        fn signal_straggler(&mut self, _pid: i32, _signal: i32) -> Result<(), i32> {
            panic!("a cargo run's owner never signals a straggler");
        }
    }

    /// An output file of `len` bytes under its lock, with no descriptor of it left open, and the
    /// held pipe's end of file already heard.
    fn held_file(dir: &TempDir, len: usize) -> (PathBuf, HeldOutput, HeldEnd) {
        let path = dir.path().join("output.log");
        let mut file = open_output(&path).unwrap();
        file.write_all(&vec![b'x'; len]).unwrap();
        let held = HeldOutput::lock(&path, &file).unwrap();
        drop(file);
        let (tx, rx) = mpsc::channel();
        tx.send(Ok(())).unwrap();
        (path, held, rx)
    }

    /// Owns a stand-in run whose output is checked at every wait.
    fn own_fake(
        sys: &mut Kernel,
        w: &Watch,
        output: &HeldOutput,
        output_end: &HeldEnd,
        max: u64,
    ) -> (Ended, Vec<(u64, bool)>) {
        let limits = Limits {
            group: Duration::from_secs(5),
            output: OutputBound {
                max,
                poll: Duration::ZERO,
            },
            run: None,
            grace: RUN_KILL_GRACE,
            kill: counted_kills::send,
            retry: GROUP_POLL,
            tries: UNREAD_TRIES,
            unenforced_retry: UNENFORCED_RETRY,
        };
        let mut heard = Vec::new();
        let mut hear = |note: Note| {
            if let Note::OutputPassed(size, signal) = note {
                heard.push((size, signal == Signal::Sent));
            }
        };
        let stop_run = Arc::default();
        let ended = own(sys, w, output_end, output, limits, &stop_run, &mut hear);
        (ended, heard)
    }

    #[test]
    fn a_run_whose_identity_was_not_proven_is_not_signalled_and_runs_on() {
        let dir = tempfile::tempdir().unwrap();
        let (path, output, output_end) = held_file(&dir, 100);
        let mut sys = Kernel::new(&[None, None, Some(Event::Exit)]);
        let w = Watch {
            pid: NO_PID,
            identity: Identity::Unreadable,
            recorded: false,
            watch: Ok(()),
        };
        let (ended, heard) = own_fake(&mut sys, &w, &output, &output_end, 10);
        assert_eq!(heard, [(100, false)], "the audit hears it once");
        assert_eq!(ended.signals, 0);
        assert!(!ended.bounded);
        assert_eq!(
            ended.end,
            Final::FailedHeld(HeldReason::SpawnUnrecorded),
            "it ran to its own end"
        );
        assert_eq!(sys.timed_waits, 1, "once the bound acted, the wait blocks");
        assert_eq!(fs::read(&path).unwrap(), [b'x'; 100], "no line was added");
    }

    /// The record of a run the process table proved at its start.
    const INFO: ProcInfo = ProcInfo {
        ppid: 100,
        pgid: NO_PID,
        status: 0,
        start: 1,
    };

    /// Owns a recorded stand-in run over the bound whose signal checks do not hold: `identity` as
    /// the start read it and `table` as the process table reads now. Nothing is signalled, the
    /// audit hears it once, and the file gets no line.
    fn assert_bound_refused(identity: Identity, table: Result<ProcInfo, i32>) -> Ended {
        let dir = tempfile::tempdir().unwrap();
        let (path, output, output_end) = held_file(&dir, 100);
        let mut sys = Kernel::new(&[None, None, Some(Event::Exit)]);
        sys.table = table;
        let w = Watch {
            pid: NO_PID,
            identity,
            recorded: true,
            watch: Ok(()),
        };
        let (ended, heard) = own_fake(&mut sys, &w, &output, &output_end, 10);
        assert_eq!(heard, [(100, false)], "the audit hears it once");
        assert_eq!(ended.signals, 0);
        assert!(!ended.bounded);
        assert_eq!(fs::read(&path).unwrap(), [b'x'; 100], "no line was added");
        ended
    }

    #[test]
    fn a_cargo_runs_owner_reads_nothing_beyond_its_group_and_waits_as_before() {
        let dir = tempfile::tempdir().unwrap();
        let (_path, output, output_end) = held_file(&dir, 100);
        let mut sys = Kernel::new(&[None, None, Some(Event::Exit)]);
        let w = Watch {
            pid: NO_PID,
            identity: Identity::Proven(INFO),
            recorded: true,
            watch: Ok(()),
        };
        let (ended, _) = own_fake(&mut sys, &w, &output, &output_end, u64::MAX);
        assert_eq!(ended.end, Final::Released(0));
        assert_eq!(sys.scans, 0, "no whole-run read");
        assert_eq!(sys.timed_waits, 3, "every wait is the output's, as before");
    }

    #[test]
    fn a_whole_runs_owner_reads_its_tracked_set_while_the_leader_lives() {
        let dir = tempfile::tempdir().unwrap();
        let (_path, output, output_end) = held_file(&dir, 100);
        let mut sys = Kernel::new(&[None, None, Some(Event::Exit)]);
        let w = Watch {
            pid: NO_PID,
            identity: Identity::Proven(INFO),
            recorded: true,
            watch: Ok(()),
        };
        let mut run = RunWide::new(NO_PID, INFO.start, NO_PID, 1, (100, 100), "t");
        let limits = Limits {
            output: OutputBound {
                max: u64::MAX,
                poll: Duration::from_secs(3600),
            },
            ..KILL_ONLY
        };
        let stop_run = Arc::default();
        // The stand-in's group listing reads empty and its table has no process, so the whole
        // run reads empty once its token sweep reads nothing.
        let ended = own_in(
            &mut sys,
            &w,
            &output_end,
            &output,
            limits,
            &stop_run,
            &mut |_| {},
            Some(&mut run),
        );
        assert_eq!(ended.end, Final::Released(0));
        assert!(sys.scans >= 2, "{} reads", sys.scans);
        assert_eq!(sys.timed_waits, 3, "each wait is capped at the poll");
    }

    #[test]
    fn a_recorded_run_the_table_no_longer_shows_is_not_signalled() {
        let ended = assert_bound_refused(Identity::Proven(INFO), Err(libc::ESRCH));
        assert_eq!(
            ended.end,
            Final::Released(0),
            "it ended on its own evidence"
        );
    }

    #[test]
    fn a_recorded_run_whose_start_time_changed_is_not_signalled() {
        let now = ProcInfo { start: 2, ..INFO };
        let ended = assert_bound_refused(Identity::Proven(INFO), Ok(now));
        assert_eq!(
            ended.end,
            Final::Released(0),
            "it ended on its own evidence"
        );
    }

    #[test]
    fn a_recorded_run_whose_identity_mismatched_is_not_signalled() {
        let ended = assert_bound_refused(Identity::Mismatch, Ok(INFO));
        assert_eq!(ended.end, Final::ExitHeld(0, HeldReason::NotOurChild));
    }

    #[test]
    fn a_cancel_accepted_before_the_bound_keeps_its_own_end() {
        let dir = tempfile::tempdir().unwrap();
        let (_, output, output_end) = held_file(&dir, 100);
        let mut sys = Kernel::new(&[None, None, Some(Event::Exit)]);
        sys.decision.cancel(|| Ok(())).unwrap();
        let w = Watch {
            pid: NO_PID,
            identity: Identity::Proven(INFO),
            recorded: true,
            watch: Ok(()),
        };
        let (ended, heard) = own_fake(&mut sys, &w, &output, &output_end, 10);
        assert!(heard.is_empty(), "the bound did not act: {heard:?}");
        assert!(!ended.bounded);
        assert_eq!(ended.end, Final::Cancelled(Some(0)));
    }

    #[test]
    fn a_run_whose_kqueue_fails_is_polled_for_its_exit_and_its_output_still_read() {
        let dir = tempfile::tempdir().unwrap();
        let (path, output, output_end) = held_file(&dir, 100);
        // No event is scripted, so the first wait fails as a broken kqueue does.
        let mut sys = Kernel::new(&[]);
        sys.running = 2;
        let w = Watch {
            pid: NO_PID,
            identity: Identity::Proven(INFO),
            recorded: true,
            watch: Ok(()),
        };
        let (ended, heard) = own_fake(&mut sys, &w, &output, &output_end, 10);
        assert_eq!(
            heard,
            [(100, false)],
            "the poll read the size and tried the stop"
        );
        assert_eq!(
            ended.signals, 0,
            "the stand-in table proves nothing, so nothing was sent"
        );
        assert_eq!(
            sys.running, 0,
            "the exit came from the reaps that do not wait"
        );
        assert_eq!(ended.end, Final::ExitHeld(0, HeldReason::WatchUncertain));
        assert_eq!(fs::read(&path).unwrap(), [b'x'; 100], "no line was added");
    }

    #[test]
    fn a_stand_in_run_under_the_bound_is_read_at_every_wait_and_never_signalled() {
        let dir = tempfile::tempdir().unwrap();
        let (_, output, output_end) = held_file(&dir, 100);
        let mut sys = Kernel::new(&[None, None, None, Some(Event::Exit)]);
        let info = ProcInfo {
            ppid: 100,
            pgid: NO_PID,
            status: 0,
            start: 1,
        };
        let w = Watch {
            pid: NO_PID,
            identity: Identity::Proven(info),
            recorded: true,
            watch: Ok(()),
        };
        let (ended, heard) = own_fake(&mut sys, &w, &output, &output_end, 100);
        assert!(heard.is_empty(), "{heard:?}");
        assert_eq!(ended.signals, 0);
        assert_eq!(ended.end, Final::Released(0));
        assert_eq!(sys.timed_waits, 4, "every wait was timed for the next read");
    }

    #[test]
    fn the_sigkill_is_never_tried_with_an_exit_pending_before_the_sigterm_or_twice() {
        let w = Watch {
            pid: NO_PID,
            identity: Identity::Proven(INFO),
            recorded: true,
            watch: Ok(()),
        };
        // An exit pending in the kqueue wins over a table that still proves the run.
        let mut sys = Kernel::new(&[Some(Event::Exit)]);
        sys.table = Ok(INFO);
        let mut seen = Seen {
            signals: 1,
            ..Seen::default()
        };
        assert_eq!(
            kill_group(&mut sys, &w, &mut seen, counted_kills::send),
            Err(Signal::Exited)
        );
        assert!(seen.exit);
        assert_eq!(
            kill_group(&mut sys, &w, &mut seen, counted_kills::send),
            Err(Signal::Exited)
        );
        assert_eq!(seen.kills, 0);
        // Before the run's one SIGTERM, or after its one SIGKILL, nothing is tried.
        for (signals, kills) in [(0, 0), (1, 1)] {
            let mut sys = Kernel::new(&[]);
            sys.table = Ok(INFO);
            let mut seen = Seen {
                signals,
                kills,
                ..Seen::default()
            };
            assert_eq!(
                kill_group(&mut sys, &w, &mut seen, counted_kills::send),
                Err(Signal::Refused)
            );
            assert_eq!(seen.kills, kills);
        }
        // A leader whose start time changed is not the run's.
        let mut sys = Kernel::new(&[None]);
        sys.table = Ok(ProcInfo { start: 2, ..INFO });
        let mut seen = Seen {
            signals: 1,
            ..Seen::default()
        };
        assert_eq!(
            kill_group(&mut sys, &w, &mut seen, counted_kills::send),
            Err(Signal::Refused)
        );
        assert_eq!(seen.kills, 0);
        assert!(counted_kills::sent().is_empty(), "nothing was sent");
    }

    /// A proven stand-in run that had its one SIGTERM.
    const PROVEN: Watch = Watch {
        pid: NO_PID,
        identity: Identity::Proven(INFO),
        recorded: true,
        watch: Ok(()),
    };

    /// Limits under which only an armed SIGKILL acts: no output read, no run limit, and the
    /// counting stand-in for the send.
    const KILL_ONLY: Limits = Limits {
        group: Duration::from_secs(5),
        output: OutputBound {
            max: u64::MAX,
            poll: Duration::ZERO,
        },
        run: None,
        grace: RUN_KILL_GRACE,
        kill: counted_kills::send,
        retry: GROUP_POLL,
        tries: UNREAD_TRIES,
        unenforced_retry: UNENFORCED_RETRY,
    };

    /// An owner's timed acts with only the armed SIGKILL left.
    fn kill_due_only() -> Due {
        Due {
            next_read: None,
            term_at: None,
            bound_tried: false,
            limit_tried: false,
            bound_unread: 0,
            limit_unread: 0,
            bounded: false,
            limited: false,
        }
    }

    /// The owner's look at its armed SIGKILL once the grace is over: what `note` heard of it.
    fn look_at_the_kill(
        sys: &mut Kernel,
        seen: &mut Seen,
        output: &HeldOutput,
    ) -> Vec<(KillCause, Result<KillProof, Signal>)> {
        let mut heard = Vec::new();
        let mut hear = |note: Note| {
            if let Note::Kill(cause, tried) = note {
                heard.push((cause, tried));
            }
        };
        let mut due = kill_due_only();
        act_when_due(sys, &PROVEN, seen, output, KILL_ONLY, &mut due, &mut hear);
        heard
    }

    #[test]
    fn a_leader_reaped_before_the_graces_end_gets_no_sigkill_and_nothing_is_sent() {
        // The owner saw the exit, as it does just before the reap, and the table still proves the
        // leader, as it would for a pid reused at once.
        let mut sys = Kernel::new(&[]);
        sys.table = Ok(INFO);
        let mut seen = Seen {
            exit: true,
            signals: 1,
            ..Seen::default()
        };
        assert_eq!(
            kill_group(&mut sys, &PROVEN, &mut seen, counted_kills::send),
            Err(Signal::Exited)
        );
        assert_eq!(seen.kills, 0);
        assert!(counted_kills::sent().is_empty(), "nothing was sent");
        // The same through the call an operator job's thread makes, with the exit pending.
        let mut sys = Kernel::new(&[Some(Event::Exit)]);
        sys.table = Ok(INFO);
        assert_eq!(
            kill_proven_child(&mut sys, NO_PID, INFO, counted_kills::send),
            Err(KillWithheld::Exited)
        );
        assert!(counted_kills::sent().is_empty(), "nothing was sent");
    }

    #[test]
    fn an_exit_pending_when_the_grace_ends_withholds_the_armed_sigkill_and_sends_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (_, output, _) = held_file(&dir, 0);
        // The exit came during the grace; the table still proves the leader.
        let mut sys = Kernel::new(&[Some(Event::Exit)]);
        sys.table = Ok(INFO);
        let mut seen = Seen {
            signals: 1,
            kill_at: Some((Instant::now(), KillCause::RunLimit)),
            ..Seen::default()
        };
        let heard = look_at_the_kill(&mut sys, &mut seen, &output);
        assert!(
            heard.is_empty(),
            "an exit is not a refusal to report: {heard:?}"
        );
        assert!(seen.exit, "the look found the exit");
        assert!(seen.kill_tried && seen.kill_at.is_none(), "{seen:?}");
        assert_eq!(seen.kills, 0);
        assert!(counted_kills::sent().is_empty(), "nothing was sent");
    }

    #[test]
    fn an_unreaped_leader_past_its_grace_gets_exactly_one_sigkill_to_its_group_and_no_second() {
        let dir = tempfile::tempdir().unwrap();
        let (_, output, _) = held_file(&dir, 0);
        // No exit is pending, and the table proves the leader: the checks hold.
        let mut sys = Kernel::new(&[None]);
        sys.table = Ok(INFO);
        let mut seen = Seen {
            signals: 1,
            kill_at: Some((Instant::now(), KillCause::RunLimit)),
            ..Seen::default()
        };
        let heard = look_at_the_kill(&mut sys, &mut seen, &output);
        assert_eq!(heard.len(), 1, "{heard:?}");
        let (cause, tried) = &heard[0];
        assert_eq!(*cause, KillCause::RunLimit);
        let proof = tried.as_ref().expect("the SIGKILL was sent");
        assert_eq!((proof.pid, proof.pgid, proof.ppid), (NO_PID, NO_PID, 100));
        assert_eq!(
            counted_kills::sent(),
            [NO_PID],
            "one SIGKILL, to the run's group"
        );
        assert_eq!(seen.kills, 1);
        // A second look, a second try and a new arming send nothing more.
        let again = look_at_the_kill(&mut sys, &mut seen, &output);
        assert!(again.is_empty(), "{again:?}");
        assert_eq!(
            kill_group(&mut sys, &PROVEN, &mut seen, counted_kills::send),
            Err(Signal::Refused)
        );
        arm_kill(&mut seen, KillCause::StopRun, Duration::ZERO);
        assert!(
            seen.kill_at.is_none(),
            "a tried SIGKILL is never armed again"
        );
        assert_eq!(counted_kills::sent(), [NO_PID], "still one SIGKILL");
    }

    #[test]
    fn a_poll_never_takes_the_bounds_own_decision_for_a_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let (_, output, _) = held_file(&dir, 100);
        let w = Watch {
            pid: NO_PID,
            identity: Identity::Proven(INFO),
            recorded: true,
            watch: Ok(()),
        };
        // The kqueue fails, and the run lives for one poll after the bound's SIGTERM decided it
        // cancelled.
        let mut sys = Kernel::new(&[]);
        sys.running = 1;
        assert!(sys.decision.cancel_if_open());
        let mut seen = Seen {
            signals: 1,
            ..Seen::default()
        };
        let limits = Limits {
            group: Duration::from_secs(5),
            output: OutputBound {
                max: 10,
                poll: Duration::ZERO,
            },
            run: None,
            grace: RUN_KILL_GRACE,
            kill: counted_kills::send,
            retry: GROUP_POLL,
            tries: UNREAD_TRIES,
            unenforced_retry: UNENFORCED_RETRY,
        };
        let mut due = Due {
            bounded: true,
            ..kill_due_only()
        };
        let mut hear = |_: Note| {};
        let waited = poll_exit(
            &mut sys, &w, &mut seen, &output, limits, &mut due, &mut hear, None,
        );
        assert_eq!(waited, Ok(Wait::Exited(0)));
        assert!(seen.kill_at.is_none(), "no SIGKILL was armed: {seen:?}");
        assert!(!seen.kill_tried);
        assert_eq!(seen.signals, 1);
    }

    /// What an owner's `note` heard of its SIGKILL: each try, with its cause.
    type HeardKills = Vec<(KillCause, Result<KillProof, Signal>)>;

    /// The SIGKILL a refusing kernel would give: `killpg` fails, and nothing is sent.
    fn refused_send(_pgid: i32) -> Result<(), i32> {
        Err(libc::EPERM)
    }

    /// Polls a proven stand-in run that lives for `running` reaps after the output bound's
    /// SIGTERM decided it cancelled, with the kqueue failed, and `stop_run` set when an operator's
    /// stop-run was accepted after that. The SIGKILL waits `grace`. What the poll left in `seen`
    /// and what `note` heard of the SIGKILL.
    fn poll_after_the_bound(stop_run: bool, grace: Duration, running: usize) -> (Seen, HeardKills) {
        let dir = tempfile::tempdir().unwrap();
        let (_, output, _) = held_file(&dir, 100);
        let mut sys = Kernel::new(&[]);
        sys.running = running;
        sys.table = Ok(INFO);
        assert!(sys.decision.cancel_if_open(), "the bound decided the run");
        let mut seen = Seen {
            signals: 1,
            stop_run: Arc::new(AtomicBool::new(stop_run)),
            ..Seen::default()
        };
        let limits = Limits { grace, ..KILL_ONLY };
        let mut due = Due {
            bounded: true,
            ..kill_due_only()
        };
        let mut heard = Vec::new();
        let mut hear = |note: Note| {
            if let Note::Kill(cause, tried) = note {
                heard.push((cause, tried));
            }
        };
        let waited = poll_exit(
            &mut sys, &PROVEN, &mut seen, &output, limits, &mut due, &mut hear, None,
        );
        assert_eq!(waited, Ok(Wait::Exited(0)));
        assert_eq!(seen.signals, 1, "no second SIGTERM");
        assert!(seen.exit, "the reap counts as the exit");
        (seen, heard)
    }

    #[test]
    fn a_poll_arms_and_sends_the_sigkill_of_an_operators_stop_after_the_bounds_sigterm_once() {
        // The run lives for two polls: the SIGKILL is due at the first, and never sent twice.
        let (seen, heard) = poll_after_the_bound(true, Duration::ZERO, 2);
        assert_eq!(heard.len(), 1, "{heard:?}");
        let (cause, tried) = &heard[0];
        assert_eq!(*cause, KillCause::StopRun, "the operator's SIGKILL");
        let proof = tried.as_ref().expect("the SIGKILL was sent");
        assert_eq!((proof.pid, proof.pgid, proof.ppid), (NO_PID, NO_PID, 100));
        assert_eq!(
            counted_kills::sent(),
            [NO_PID],
            "one SIGKILL, to the run's group"
        );
        assert_eq!(seen.kills, 1);
        assert!(seen.kill_tried && seen.kill_at.is_none(), "{seen:?}");
    }

    #[test]
    fn an_operators_stop_whose_post_fails_after_the_bound_still_gets_its_sigkill_on_the_poll() {
        let failing = || Err(io::Error::from_raw_os_error(libc::EBADF));
        // An open run: the post is the cancel itself, so its failure refuses the cancel.
        let open = Decision::default();
        let flag = AtomicBool::new(false);
        let refused = accept_cancel(&open, &flag, failing).unwrap_err();
        assert!(refused.contains("cannot post the cancel"), "{refused}");
        assert!(!open.cancelled() && !flag.load(Ordering::SeqCst));
        // A run the bound already decided: the cancel is accepted before the post fails.
        let bounded = Decision::default();
        assert!(bounded.cancel_if_open());
        let posts = Cell::new(0);
        let counted = || {
            posts.set(posts.get() + 1);
            failing()
        };
        let woke = accept_cancel(&bounded, &flag, counted).expect("the cancel is accepted");
        let failed = woke.expect("its post to the owner failed");
        assert_eq!(failed.raw_os_error(), Some(libc::EBADF));
        let why = unwoken_cancel(ID, &failed);
        assert!(
            is_unwoken_cancel(&why),
            "an accepted cancel's error says so: {why}"
        );
        assert_eq!(posts.get(), 1, "one post, after the bound's decision");
        assert!(flag.load(Ordering::SeqCst), "set though the post failed");
        let (seen, heard) = poll_after_the_bound(flag.load(Ordering::SeqCst), Duration::ZERO, 2);
        assert_eq!(heard.len(), 1, "{heard:?}");
        assert_eq!(heard[0].0, KillCause::StopRun);
        assert!(heard[0].1.is_ok(), "{heard:?}");
        assert_eq!(seen.kills, 1);
    }

    #[test]
    fn an_operators_stop_whose_post_failed_after_the_bound_is_armed_at_the_kqueue_owners_next_look()
    {
        let dir = tempfile::tempdir().unwrap();
        let (_, output, _) = held_file(&dir, 0);
        let mut sys = Kernel::new(&[]);
        assert_eq!(
            kill_due_only().wait(&Seen::default()),
            None,
            "before any SIGTERM, with nothing due, the wait blocks"
        );
        // After the bound's SIGTERM, with no SIGKILL armed, the owner on the kqueue still looks.
        let mut seen = Seen {
            signals: 1,
            ..Seen::default()
        };
        let wait = kill_due_only().wait(&seen).expect("the wait is timed");
        assert!(wait <= OUTPUT_POLL, "{wait:?}");
        assert!(look_at_the_kill(&mut sys, &mut seen, &output).is_empty());
        assert!(seen.kill_at.is_none(), "no stop, nothing armed: {seen:?}");
        // The stop is accepted and its post to this owner is lost: the next look arms its SIGKILL.
        seen.stop_run.store(true, Ordering::SeqCst);
        let asked = Instant::now();
        let heard = look_at_the_kill(&mut sys, &mut seen, &output);
        assert!(
            heard.is_empty(),
            "nothing is due before the grace: {heard:?}"
        );
        let (at, cause) = seen.kill_at.expect("the operator's SIGKILL is armed");
        assert_eq!(cause, KillCause::StopRun, "the operator's SIGKILL");
        assert!(at >= asked + RUN_KILL_GRACE, "it is due after its grace");
        assert!(counted_kills::sent().is_empty(), "nothing was sent");
    }

    /// A real child of its own session that a SIGTERM may reach; killed and reaped when dropped,
    /// also on a failed assertion, unless the test reaped it first.
    struct Sleeper(Child);

    impl Drop for Sleeper {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// Owns a proven run over the output bound, or past its run limit when `by_limit`, whose one
    /// SIGTERM the process table refuses at its first read. A cancel's event is in the kqueue when
    /// that SIGTERM's checks drain it, and `operator` says whether an operator's stop-run was
    /// accepted with it. The run is a real `sleep` in a session of its own, so a SIGTERM that is
    /// sent reaches it; its SIGKILL goes to the counting stand-in after no grace. What the owner
    /// came to, what `note` heard of the SIGKILL, and the signal that ended the child.
    fn own_with_a_cancel_in_the_drain(
        by_limit: bool,
        operator: bool,
    ) -> (Ended, HeardKills, Option<i32>) {
        use std::os::unix::process::ExitStatusExt;

        let dir = tempfile::tempdir().unwrap();
        let (_, output, output_end) = held_file(&dir, 100);
        let mut cmd = Command::new("/bin/sleep");
        cmd.arg("60")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        own_session(&mut cmd);
        let mut child = {
            // No held pipe of another test's run is inherited.
            let _spawning = SPAWNING.lock().unwrap_or_else(PoisonError::into_inner);
            Sleeper(cmd.spawn().unwrap())
        };
        let pid = i32::try_from(child.0.id()).unwrap();
        let info = ProcInfo { pgid: pid, ..INFO };
        let w = Watch {
            pid,
            identity: Identity::Proven(info),
            recorded: true,
            watch: Ok(()),
        };
        let mut sys = Kernel::new(&[
            None,
            Some(Event::Cancel),
            None,
            None,
            None,
            Some(Event::Exit),
        ]);
        sys.operator = operator;
        sys.first_table = Some(Err(libc::ESRCH));
        sys.table = Ok(info);
        let limits = Limits {
            output: OutputBound {
                max: if by_limit { u64::MAX } else { 10 },
                poll: Duration::ZERO,
            },
            run: by_limit.then_some(Duration::ZERO),
            grace: Duration::ZERO,
            ..KILL_ONLY
        };
        let mut heard = Vec::new();
        let mut hear = |note: Note| {
            if let Note::Kill(cause, tried) = note {
                heard.push((cause, tried));
            }
        };
        let stop_run = Arc::new(AtomicBool::new(operator));
        let ended = own(
            &mut sys,
            &w,
            &output_end,
            &output,
            limits,
            &stop_run,
            &mut hear,
        );
        if ended.signals == 0 {
            let _ = child.0.kill();
        }
        let status = child.0.wait().unwrap();
        (ended, heard, status.signal())
    }

    #[test]
    fn an_operators_stop_read_while_a_refused_sigterm_drains_the_kqueue_gets_its_sigkill_once() {
        for by_limit in [false, true] {
            let (ended, heard, signal) = own_with_a_cancel_in_the_drain(by_limit, true);
            assert_eq!(ended.end, Final::Cancelled(Some(0)), "by_limit {by_limit}");
            assert_eq!(ended.signals, 1, "the cancel's own SIGTERM: {ended:?}");
            assert_eq!(signal, Some(libc::SIGTERM), "it reached the child");
            assert!(!ended.bounded && !ended.limited, "{ended:?}");
            assert_eq!(heard.len(), 1, "{heard:?}");
            let (cause, tried) = &heard[0];
            assert_eq!(*cause, KillCause::StopRun, "the operator's SIGKILL");
            assert!(tried.is_ok(), "{heard:?}");
            assert_eq!(ended.kills, 1);
        }
        let pids = counted_kills::sent();
        assert_eq!(pids.len(), 2, "one SIGKILL per run: {pids:?}");
    }

    #[test]
    fn a_cancels_event_read_in_the_drain_with_no_operators_stop_arms_nothing() {
        for by_limit in [false, true] {
            let (ended, heard, signal) = own_with_a_cancel_in_the_drain(by_limit, false);
            assert_eq!(ended.end, Final::Released(0), "by_limit {by_limit}");
            assert_eq!(ended.signals, 0, "{ended:?}");
            assert_eq!(
                signal,
                Some(libc::SIGKILL),
                "only the test's own kill reached it"
            );
            assert!(heard.is_empty(), "{heard:?}");
            assert_eq!(ended.kills, 0);
        }
        assert!(counted_kills::sent().is_empty(), "nothing was sent");
    }

    /// A real `/bin/sleep` in a session of its own, so a SIGTERM that is sent reaches it, and the
    /// record a start would make of it.
    fn sleeper() -> (Sleeper, Watch) {
        let mut cmd = Command::new("/bin/sleep");
        cmd.arg("60")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        own_session(&mut cmd);
        let child = {
            // No held pipe of another test's run is inherited.
            let _spawning = SPAWNING.lock().unwrap_or_else(PoisonError::into_inner);
            Sleeper(cmd.spawn().unwrap())
        };
        let pid = i32::try_from(child.0.id()).unwrap();
        let w = Watch {
            pid,
            identity: Identity::Proven(ProcInfo { pgid: pid, ..INFO }),
            recorded: true,
            watch: Ok(()),
        };
        (child, w)
    }

    /// Limits under which a try of the bound or the limit that may still send is due again at
    /// once.
    const RETRY_NOW: Limits = Limits {
        retry: Duration::ZERO,
        ..KILL_ONLY
    };

    /// Takes the owner's due acts `times` times for the run `w`, over a stand-in kernel whose
    /// first table read fails with `first` and whose later reads prove `w`'s record. What that
    /// left in `seen`, and the signal of each act of the bound or the limit that `note` heard.
    fn act_after_a_failed_read(
        w: &Watch,
        first: i32,
        limits: Limits,
        due: &mut Due,
        output: &HeldOutput,
        times: usize,
    ) -> (Seen, Vec<Signal>) {
        let mut sys = Kernel::new(&[]);
        sys.first_table = Some(Err(first));
        if let Identity::Proven(info) = w.identity {
            sys.table = Ok(info);
        }
        let mut seen = Seen::default();
        let mut heard = Vec::new();
        {
            let mut hear = |note: Note| match note {
                Note::OutputPassed(_, signal) | Note::RunLimit { signal, .. } => heard.push(signal),
                Note::Reaped(_) | Note::Kill(..) | Note::Unenforced(..) | Note::Settling(_) => {}
            };
            for _ in 0..times {
                act_when_due(&mut sys, w, &mut seen, output, limits, due, &mut hear);
            }
        }
        (seen, heard)
    }

    #[test]
    fn a_bounds_sigterm_whose_table_read_failed_is_sent_on_the_retry_once() {
        use std::os::unix::process::ExitStatusExt;

        let dir = tempfile::tempdir().unwrap();
        let (path, output, _) = held_file(&dir, 100);
        let (mut child, w) = sleeper();
        let limits = Limits {
            output: OutputBound {
                max: 10,
                poll: Duration::ZERO,
            },
            ..RETRY_NOW
        };
        let mut due = Due {
            next_read: Some(Instant::now()),
            ..kill_due_only()
        };
        let (seen, heard) = act_after_a_failed_read(&w, libc::EIO, limits, &mut due, &output, 3);
        assert_eq!(
            heard,
            [Signal::Unread, Signal::Sent],
            "the first try, then the retry that sent it, and nothing after"
        );
        assert_eq!(seen.signals, 1, "one SIGTERM");
        assert!(due.bounded && due.next_read.is_none(), "{due:?}");
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            text.ends_with(&bound_line(10)),
            "the bound line is the last"
        );
        assert_eq!(
            text.matches(bound_line(10).as_str()).count(),
            1,
            "the line once"
        );
        assert_eq!(child.0.wait().unwrap().signal(), Some(libc::SIGTERM));
    }

    #[test]
    fn a_run_limits_sigterm_whose_table_read_failed_is_sent_on_the_retry_once() {
        use std::os::unix::process::ExitStatusExt;

        let dir = tempfile::tempdir().unwrap();
        let (_, output, _) = held_file(&dir, 0);
        let (mut child, w) = sleeper();
        let limits = Limits {
            run: Some(Duration::ZERO),
            ..RETRY_NOW
        };
        let mut due = Due {
            term_at: Some(Instant::now()),
            ..kill_due_only()
        };
        let (seen, heard) = act_after_a_failed_read(&w, libc::EIO, limits, &mut due, &output, 3);
        assert_eq!(
            heard,
            [Signal::Unread, Signal::Sent],
            "the first try, then the retry that sent it, and nothing after"
        );
        assert_eq!(seen.signals, 1, "one SIGTERM");
        assert!(due.limited && due.term_at.is_none(), "{due:?}");
        let (_, cause) = seen.kill_at.expect("the limit's SIGKILL is armed");
        assert_eq!(cause, KillCause::RunLimit);
        assert_eq!(child.0.wait().unwrap().signal(), Some(libc::SIGTERM));
        assert!(counted_kills::sent().is_empty(), "no SIGKILL was sent");
    }

    #[test]
    fn a_sigterm_refused_because_the_table_no_longer_has_the_leader_is_not_tried_again() {
        for by_limit in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let (_, output, _) = held_file(&dir, 100);
            let limits = Limits {
                output: OutputBound {
                    max: if by_limit { u64::MAX } else { 10 },
                    poll: Duration::ZERO,
                },
                run: by_limit.then_some(Duration::ZERO),
                ..RETRY_NOW
            };
            let now = Instant::now();
            let mut due = Due {
                next_read: (!by_limit).then_some(now),
                term_at: by_limit.then_some(now),
                ..kill_due_only()
            };
            // A retry would reach killpg for a group no process has, and be heard.
            let (seen, heard) =
                act_after_a_failed_read(&PROVEN, libc::ESRCH, limits, &mut due, &output, 3);
            assert_eq!(heard, [Signal::Refused], "by_limit {by_limit}: one try");
            assert_eq!(seen.signals, 0);
            assert!(due.next_read.is_none() && due.term_at.is_none(), "{due:?}");
            assert!(!due.bounded && !due.limited, "{due:?}");
        }
    }

    #[test]
    fn a_table_read_that_never_clears_slows_the_retries_at_the_cap_with_one_line_and_no_signal() {
        assert_eq!(
            GROUP_POLL * UNREAD_TRIES,
            Duration::from_secs(30),
            "the cap is reached in about 30 s in production"
        );
        assert_eq!(
            UNENFORCED_RETRY,
            Duration::from_secs(60),
            "tried every minute past the cap"
        );
        const CAP: u32 = 3;
        const SLOW: Duration = Duration::from_secs(3600);
        for by_limit in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let (path, output, _) = held_file(&dir, 100);
            let limits = Limits {
                output: OutputBound {
                    max: if by_limit { u64::MAX } else { 10 },
                    poll: Duration::ZERO,
                },
                run: by_limit.then_some(Duration::ZERO),
                tries: CAP,
                // So slow that no try past the cap is due again within the test.
                unenforced_retry: SLOW,
                ..RETRY_NOW
            };
            let now = Instant::now();
            let mut due = Due {
                next_read: (!by_limit).then_some(now),
                term_at: by_limit.then_some(now),
                ..kill_due_only()
            };
            // Every table read fails with an error a later read could clear, and none does.
            let mut sys = Kernel::new(&[]);
            sys.table = Err(libc::EIO);
            let mut seen = Seen::default();
            let mut heard = Vec::new();
            // The cap goes to the report as the owner sends it, so the test reads what it heard.
            let notes = Notes::default();
            let (ended, _) = mpsc::channel();
            let probe = Probe {
                spawned: Record::default(),
                refuse: false,
                ended,
                bounded: Bounded::default(),
                notes: Arc::clone(&notes),
                pipe: Kept::default(),
            };
            let noted = Cell::new(None);
            {
                let mut hear = |note: Note| match note {
                    Note::OutputPassed(_, signal) | Note::RunLimit { signal, .. } => {
                        heard.push(signal);
                    }
                    note @ Note::Unenforced(..) => {
                        tell(&probe, limits.output.max, Duration::ZERO, &noted, note);
                    }
                    Note::Reaped(_) | Note::Kill(..) | Note::Settling(_) => {}
                };
                for _ in 0..CAP * 2 {
                    act_when_due(
                        &mut sys, &PROVEN, &mut seen, &output, limits, &mut due, &mut hear,
                    );
                }
            }
            assert_eq!(
                heard,
                [Signal::Unread],
                "by_limit {by_limit}: the audit hears the first"
            );
            let unread = if by_limit {
                due.limit_unread
            } else {
                due.bound_unread
            };
            assert_eq!(
                unread, CAP,
                "by_limit {by_limit}: tried up to the cap, then not again before the slow pace"
            );
            let next = if by_limit { due.term_at } else { due.next_read };
            assert!(
                next.is_some_and(|at| at >= now + SLOW),
                "by_limit {by_limit}: still due, at the slow pace: {due:?}"
            );
            assert!(!due.bounded && !due.limited, "{due:?}");
            assert_eq!(seen.signals, 0, "no SIGTERM");
            assert!(seen.kill_at.is_none() && !seen.kill_tried, "{seen:?}");
            assert!(counted_kills::sent().is_empty(), "no SIGKILL");
            let stop = if by_limit {
                Unenforced::RunLimit
            } else {
                Unenforced::OutputBound
            };
            assert_eq!(
                notes.lock().unwrap().unenforced,
                [(stop, CAP)],
                "by_limit {by_limit}: the report hears the cap once, with its tries"
            );
            let line = unenforced_line(stop, limits.unenforced_retry);
            assert!(line.contains(if by_limit {
                "the run limit (max_run_secs) could not"
            } else {
                "the output bound could not"
            }));
            let text = fs::read_to_string(&path).unwrap();
            assert!(
                text.ends_with(&line),
                "by_limit {by_limit}: the line is the last"
            );
            assert_eq!(text.matches(line.as_str()).count(), 1, "the line once");
            assert!(!text.contains(&bound_line(10)), "nothing was stopped");
        }
    }

    #[test]
    fn a_table_read_that_clears_past_the_cap_still_sends_the_sigterm_on_a_slow_try() {
        use std::os::unix::process::ExitStatusExt;

        const CAP: u32 = 3;
        for by_limit in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let (path, output, _) = held_file(&dir, 100);
            let (mut child, w) = sleeper();
            let limits = Limits {
                output: OutputBound {
                    max: if by_limit { u64::MAX } else { 10 },
                    poll: Duration::ZERO,
                },
                run: by_limit.then_some(Duration::ZERO),
                tries: CAP,
                // Past the cap each try is due again at once, so the test chooses when it comes.
                unenforced_retry: Duration::ZERO,
                ..RETRY_NOW
            };
            let now = Instant::now();
            let mut due = Due {
                next_read: (!by_limit).then_some(now),
                term_at: by_limit.then_some(now),
                ..kill_due_only()
            };
            let mut sys = Kernel::new(&[]);
            sys.table = Err(libc::EIO);
            let mut seen = Seen::default();
            let bounded = Bounded::default();
            let notes = Notes::default();
            let (ended, _) = mpsc::channel();
            let probe = Probe {
                spawned: Record::default(),
                refuse: false,
                ended,
                bounded: Arc::clone(&bounded),
                notes: Arc::clone(&notes),
                pipe: Kept::default(),
            };
            let noted = Cell::new(None);
            {
                let max = limits.output.max;
                let mut hear = |note: Note| tell(&probe, max, Duration::ZERO, &noted, note);
                // Every read fails up to the cap and two tries past it.
                for _ in 0..CAP + 2 {
                    act_when_due(
                        &mut sys, &w, &mut seen, &output, limits, &mut due, &mut hear,
                    );
                }
                assert_eq!(
                    seen.signals, 0,
                    "by_limit {by_limit}: nothing sent while unread"
                );
                let unread = if by_limit {
                    due.limit_unread
                } else {
                    due.bound_unread
                };
                assert_eq!(unread, CAP + 2, "by_limit {by_limit}: tried past the cap");
                let next = if by_limit { due.term_at } else { due.next_read };
                assert!(next.is_some(), "by_limit {by_limit}: still due: {due:?}");
                // Then the table reads again, and the next slow try proves the leader.
                if let Identity::Proven(info) = w.identity {
                    sys.table = Ok(info);
                }
                for _ in 0..2 {
                    act_when_due(
                        &mut sys, &w, &mut seen, &output, limits, &mut due, &mut hear,
                    );
                }
            }
            assert_eq!(seen.signals, 1, "by_limit {by_limit}: one SIGTERM");
            assert_eq!(child.0.wait().unwrap().signal(), Some(libc::SIGTERM));
            let stop = if by_limit {
                Unenforced::RunLimit
            } else {
                Unenforced::OutputBound
            };
            let heard = notes.lock().unwrap();
            assert_eq!(
                heard.unenforced,
                [(stop, CAP)],
                "by_limit {by_limit}: the report hears the cap once"
            );
            if by_limit {
                assert!(due.limited && due.term_at.is_none(), "{due:?}");
                assert!(
                    matches!(seen.kill_at, Some((_, KillCause::RunLimit))),
                    "the late send arms the limit's SIGKILL: {:?}",
                    seen.kill_at
                );
                assert!(!seen.kill_tried, "no SIGKILL was tried within the grace");
                assert_eq!(
                    heard.limits,
                    [(false, false), (true, false)],
                    "the first unread try, then the send, once each"
                );
            } else {
                assert!(due.bounded && due.next_read.is_none(), "{due:?}");
                // The send reads the size again, and by then the output holds the cap's line.
                let heard_bound = bounded.lock().unwrap().0.clone();
                assert_eq!(
                    heard_bound.len(),
                    2,
                    "one unread try, one send: {heard_bound:?}"
                );
                assert_eq!(heard_bound[0], (100, false), "the first unread try");
                assert!(
                    heard_bound[1].0 > 100 && heard_bound[1].1,
                    "the send: {heard_bound:?}"
                );
            }
            let text = fs::read_to_string(&path).unwrap();
            let line = unenforced_line(stop, limits.unenforced_retry);
            let once = text.matches(line.as_str()).count();
            assert_eq!(once, 1, "by_limit {by_limit}: the line once");
            assert!(counted_kills::sent().is_empty(), "no SIGKILL was sent");
        }
    }

    #[test]
    fn a_retry_that_a_check_refuses_or_whose_killpg_fails_is_heard_after_its_unread_try() {
        let changed = ProcInfo { start: 2, ..INFO };
        // A start time that changed fails a check; the proven record reaches killpg for a group
        // no process has.
        let tables = [
            (Ok::<_, i32>(changed), Signal::Refused),
            (Ok(INFO), Signal::KillFailed(libc::ESRCH)),
        ];
        for by_limit in [false, true] {
            for (table, news) in tables {
                let dir = tempfile::tempdir().unwrap();
                let (_, output, _) = held_file(&dir, 100);
                let limits = Limits {
                    output: OutputBound {
                        max: if by_limit { u64::MAX } else { 10 },
                        poll: Duration::ZERO,
                    },
                    run: by_limit.then_some(Duration::ZERO),
                    ..RETRY_NOW
                };
                let now = Instant::now();
                let mut due = Due {
                    next_read: (!by_limit).then_some(now),
                    term_at: by_limit.then_some(now),
                    ..kill_due_only()
                };
                let mut sys = Kernel::new(&[]);
                sys.first_table = Some(Err(libc::EIO));
                sys.table = table;
                let mut seen = Seen::default();
                let mut heard = Vec::new();
                {
                    let mut hear = |note: Note| match note {
                        Note::OutputPassed(_, signal) | Note::RunLimit { signal, .. } => {
                            heard.push(signal);
                        }
                        Note::Reaped(_)
                        | Note::Kill(..)
                        | Note::Unenforced(..)
                        | Note::Settling(_) => {}
                    };
                    for _ in 0..3 {
                        act_when_due(
                            &mut sys, &PROVEN, &mut seen, &output, limits, &mut due, &mut hear,
                        );
                    }
                }
                assert_eq!(
                    heard,
                    [Signal::Unread, news],
                    "by_limit {by_limit}: the first try, then the retry's news, once"
                );
                assert_eq!(seen.signals, 0, "no SIGTERM");
                assert!(due.next_read.is_none() && due.term_at.is_none(), "{due:?}");
                assert!(!due.bounded && !due.limited, "{due:?}");
            }
        }
    }

    #[test]
    fn a_limit_retry_that_finds_the_bounds_sigterm_sent_since_its_first_try_is_heard() {
        use std::os::unix::process::ExitStatusExt;

        let dir = tempfile::tempdir().unwrap();
        let (_, output, _) = held_file(&dir, 100);
        let (mut child, w) = sleeper();
        let limits = Limits {
            output: OutputBound {
                max: 10,
                poll: Duration::ZERO,
            },
            run: Some(Duration::ZERO),
            ..RETRY_NOW
        };
        // The limit is due first, and its table read fails; the bound is due from the next look.
        let mut due = Due {
            term_at: Some(Instant::now()),
            ..kill_due_only()
        };
        let mut sys = Kernel::new(&[]);
        sys.first_table = Some(Err(libc::EIO));
        if let Identity::Proven(info) = w.identity {
            sys.table = Ok(info);
        }
        let mut seen = Seen::default();
        let mut heard = Vec::new();
        {
            let mut hear = |note: Note| match note {
                Note::OutputPassed(_, signal) => heard.push(("bound", signal, false)),
                Note::RunLimit { signal, earlier } => heard.push(("limit", signal, earlier)),
                Note::Reaped(_) | Note::Kill(..) | Note::Unenforced(..) | Note::Settling(_) => {}
            };
            act_when_due(
                &mut sys, &w, &mut seen, &output, limits, &mut due, &mut hear,
            );
            due.next_read = Some(Instant::now());
            for _ in 0..2 {
                act_when_due(
                    &mut sys, &w, &mut seen, &output, limits, &mut due, &mut hear,
                );
            }
        }
        assert_eq!(
            heard,
            [
                ("limit", Signal::Unread, false),
                ("bound", Signal::Sent, false),
                ("limit", Signal::Refused, true),
            ],
            "the limit's retry says the run had its SIGTERM from the bound"
        );
        assert_eq!(seen.signals, 1, "one SIGTERM");
        assert!(due.bounded && !due.limited, "{due:?}");
        assert!(due.next_read.is_none() && due.term_at.is_none(), "{due:?}");
        let (_, cause) = seen.kill_at.expect("the limit's SIGKILL is armed");
        assert_eq!(cause, KillCause::RunLimit);
        assert_eq!(child.0.wait().unwrap().signal(), Some(libc::SIGTERM));
        assert!(counted_kills::sent().is_empty(), "no SIGKILL was sent");
    }

    #[test]
    fn a_poll_arms_an_operators_sigkill_after_the_bounds_sigterm_only_for_after_its_grace() {
        let asked = Instant::now();
        let (seen, heard) = poll_after_the_bound(true, RUN_KILL_GRACE, 1);
        let (at, cause) = seen.kill_at.expect("the SIGKILL is armed");
        assert_eq!(cause, KillCause::StopRun);
        assert!(at >= asked + RUN_KILL_GRACE, "it is due after its grace");
        assert!(heard.is_empty(), "nothing is tried before then: {heard:?}");
        assert!(counted_kills::sent().is_empty(), "nothing was sent");
    }

    #[test]
    fn a_poll_with_no_operators_stop_after_the_bounds_sigterm_never_sends_a_sigkill() {
        let (seen, heard) = poll_after_the_bound(false, Duration::ZERO, 2);
        assert!(heard.is_empty(), "{heard:?}");
        assert!(seen.kill_at.is_none() && !seen.kill_tried, "{seen:?}");
        assert_eq!(seen.kills, 0);
        assert!(counted_kills::sent().is_empty(), "nothing was sent");
    }

    #[test]
    fn a_leader_the_poll_reaped_gets_no_sigkill_when_its_grace_ends() {
        let dir = tempfile::tempdir().unwrap();
        let (_, output, _) = held_file(&dir, 0);
        // The wait returns at the first poll; the table still proves the leader, as it would for
        // a pid reused at once, and the armed SIGKILL is due.
        let mut sys = Kernel::new(&[]);
        sys.table = Ok(INFO);
        let mut seen = Seen {
            signals: 1,
            kill_at: Some((Instant::now(), KillCause::StopRun)),
            ..Seen::default()
        };
        let mut due = kill_due_only();
        let mut notes = 0;
        let mut hear = |_: Note| notes += 1;
        let waited = poll_exit(
            &mut sys, &PROVEN, &mut seen, &output, KILL_ONLY, &mut due, &mut hear, None,
        );
        assert_eq!(waited, Ok(Wait::Exited(0)));
        assert_eq!(notes, 0, "nothing is heard after the reap");
        assert!(seen.exit, "the reap counts as the exit");
        // The grace ends after the reap: a look and a try send nothing.
        let heard = look_at_the_kill(&mut sys, &mut seen, &output);
        assert!(heard.is_empty(), "{heard:?}");
        assert_eq!(
            kill_group(&mut sys, &PROVEN, &mut seen, counted_kills::send),
            Err(Signal::Exited)
        );
        assert_eq!(seen.kills, 0);
        assert!(counted_kills::sent().is_empty(), "nothing was sent");
    }

    #[test]
    fn a_spawn_whose_record_failed_gets_no_sigterm_or_sigkill_from_a_cancel() {
        let unrecorded = Watch {
            recorded: false,
            ..PROVEN
        };
        // The control: the same run recorded passes every check and reaches killpg, which fails
        // for a group no process has.
        let mut sys = Kernel::new(&[None]);
        sys.table = Ok(INFO);
        let mut seen = Seen::default();
        assert!(matches!(
            signal_group(&mut sys, &PROVEN, &mut seen),
            Signal::KillFailed(_)
        ));
        // Unrecorded, the cancel's SIGTERM is refused before killpg, and nothing is armed.
        let mut sys = Kernel::new(&[None]);
        sys.table = Ok(INFO);
        assert!(sys.decision.cancel(|| Ok(())).is_ok());
        let mut seen = Seen::default();
        assert_eq!(
            signal_group(&mut sys, &unrecorded, &mut seen),
            Signal::Refused
        );
        signal_for_cancel(&mut sys, &unrecorded, &mut seen, Duration::ZERO);
        assert_eq!(seen.signals, 0);
        assert!(seen.kill_at.is_none(), "{seen:?}");
        // Nor does a SIGKILL go, even with a SIGTERM counted.
        let mut seen = Seen {
            signals: 1,
            ..Seen::default()
        };
        assert_eq!(
            kill_group(&mut sys, &unrecorded, &mut seen, counted_kills::send),
            Err(Signal::Refused)
        );
        assert_eq!(seen.kills, 0);
        assert!(counted_kills::sent().is_empty(), "nothing was sent");
    }

    #[test]
    fn a_sigkill_the_send_refuses_is_not_counted_as_sent() {
        let mut sys = Kernel::new(&[None]);
        sys.table = Ok(INFO);
        let mut seen = Seen {
            signals: 1,
            ..Seen::default()
        };
        assert_eq!(
            kill_group(&mut sys, &PROVEN, &mut seen, refused_send),
            Err(Signal::KillFailed(libc::EPERM))
        );
        assert_eq!(seen.kills, 0, "the end says killed only for a SIGKILL sent");
    }

    #[test]
    fn a_spawn_the_os_refuses_is_uncertain_and_its_watch_is_joined() {
        let dir = tempfile::tempdir().unwrap();
        let runner = CommandRunner::new();
        // An executable script whose interpreter does not exist, so the exec itself fails.
        let program = dir.path().join("no-interpreter");
        let missing = dir.path().join("missing-interpreter");
        fs::write(&program, format!("#!{}\n", missing.display())).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let started = start_program(&runner, &dir, program, &[], false);
        assert!(
            matches!(started.result, Err(StartError::Uncertain(_))),
            "{:?}",
            started.result
        );
        assert!(started.spawned.lock().unwrap().is_none());
        assert!(started.output.exists(), "the output file was made");
        assert_eq!(
            runner.detached_readers(),
            0,
            "the watch ended and was joined"
        );
        runner.join_owners(PATIENCE).unwrap();
    }

    #[test]
    fn the_output_identity_with_real_syncs_flushes_the_file_and_its_folder() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("output.log");
        let _real = durable::real_syncs();
        let before = durable::counts();
        drop(open_output(&output).unwrap());
        assert_eq!(
            durable::since(before),
            durable::Counts {
                real_files: 1,
                real_dirs: 1,
                ..durable::Counts::default()
            }
        );
        assert!(store::output_id_path(&output).is_file());
        assert!(store::hold_path(&output).is_file());
    }

    #[test]
    fn the_output_probe_counts_a_symlink_a_fifo_a_gone_file_and_a_held_file_as_not_free() {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;

        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("output.log");
        drop(open_output(&output).unwrap());
        assert_eq!(
            output_free_at(&output),
            Ok(true),
            "a closed regular file is free"
        );

        let held = File::open(&output).unwrap();
        // A child that another test forks holds a copy of every open descriptor until its exec
        // closes it, so the shared lock is tried until no such copy holds a lock on the file.
        let patience = Instant::now() + Duration::from_secs(10);
        // SAFETY: `flock` reads only the descriptor it is given, which `held` keeps open.
        let shared = || unsafe { libc::flock(held.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) };
        let mut locked = shared();
        while locked != 0 && Instant::now() < patience {
            thread::sleep(Duration::from_millis(5));
            locked = shared();
        }
        assert_eq!(
            locked, 0,
            "the shared lock is taken once no copy holds the file"
        );
        assert_eq!(
            output_free_at(&output),
            Ok(false),
            "a held file is not free"
        );
        drop(held);
        assert_eq!(
            output_free_once_copies_close(&output),
            Ok(true),
            "its lock went with its descriptor"
        );

        let link = dir.path().join("link.log");
        std::os::unix::fs::symlink(&output, &link).unwrap();
        assert!(output_free_at(&link).is_err(), "a symlink is not followed");

        let fifo = dir.path().join("fifo.log");
        let name = CString::new(fifo.as_os_str().as_bytes()).unwrap();
        // SAFETY: `name` is a valid C string that lives for the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        // On a thread, so a probe that blocked on the FIFO fails here instead of hanging the test.
        let (sent, got) = mpsc::channel();
        thread::spawn(move || {
            let _ = sent.send(output_free_at(&fifo));
        });
        let probed = got
            .recv_timeout(PATIENCE)
            .expect("the probe blocked on a FIFO");
        assert!(
            probed
                .as_ref()
                .is_err_and(|e| e.contains("no regular file")),
            "a FIFO opens at once and is refused: {probed:?}"
        );

        let gone = dir.path().join("gone.log");
        assert!(
            output_free_at(&gone).is_err(),
            "a gone file is not proven free"
        );
    }

    #[test]
    fn an_output_probe_gives_its_lock_back_while_a_duplicate_stays_open() {
        let dir = tempfile::tempdir().unwrap();
        let (output, held, _end) = held_file(&dir, 0);
        // A child that another test forked may still hold a copy of the ended run's lock.
        assert_eq!(output_free_once_copies_close(&output), Ok(true));
        // Each probe's descriptor stays open past its return, as in a child forked during it.
        forked_copies::arm();
        assert_eq!(output_free_at(&output), Ok(true), "a closed file is free");
        assert_eq!(
            forked_copies::kept(),
            1,
            "the output probe left its copy open"
        );
        let second = File::open(&output).unwrap();
        assert!(
            second.try_lock().is_ok(),
            "a second open takes the lock at once"
        );
        second.unlock().unwrap();
        drop(second);
        assert_eq!(
            output_free_at(&output),
            Ok(true),
            "a second probe reads it free"
        );
        assert!(held.is_free(), "and so does the held output's probe");
        assert_eq!(
            forked_copies::kept(),
            3,
            "the held output's probe left its copy open"
        );
        assert!(
            held.is_free(),
            "and so does its next probe, with every copy still open"
        );
        forked_copies::release();
    }

    #[test]
    fn the_output_identity_is_written_before_the_spawn_and_names_the_output_file() {
        let dir = tempfile::tempdir().unwrap();
        let runner = CommandRunner::new();
        let id_path = store::output_id_path(&dir.path().join("run").join("output.log"));
        // The child prints the identity file, so it stood whole before the child ran.
        let started = start(&runner, &dir, &format!("cat '{}'", id_path.display()));
        started.result.as_ref().unwrap();
        started.end();
        runner.join_owners(PATIENCE).unwrap();
        let out = fs::metadata(&started.output).unwrap();
        let hold = fs::symlink_metadata(store::hold_path(&started.output)).unwrap();
        assert!(hold.is_file());
        assert_eq!(hold.permissions().mode() & 0o777, 0o600, "owner only");
        let recorded = format!(
            "{} {} {} {}\n",
            out.dev(),
            out.ino(),
            hold.dev(),
            hold.ino()
        );
        assert!(
            started.output().contains(&recorded),
            "the child read the identity: {}",
            started.output()
        );
        assert_eq!(fs::read_to_string(&id_path).unwrap(), recorded);
        let id = fs::symlink_metadata(&id_path).unwrap();
        assert!(id.is_file());
        assert_eq!(id.permissions().mode() & 0o777, 0o600, "owner only");
        assert_eq!(output_free_once_copies_close(&started.output), Ok(true));
    }

    #[test]
    fn the_output_probe_refuses_a_replaced_file_and_a_missing_or_damaged_identity() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("output.log");
        drop(open_output(&output).unwrap());
        // A process still holds the child's file, under the lock, after the path names a new one.
        // Kept open, the old file keeps its inode, so the new one has another.
        let old = File::open(&output).unwrap();
        // SAFETY: `flock` reads only the descriptor it is given, which `old` keeps open.
        assert_eq!(
            unsafe { libc::flock(old.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) },
            0
        );
        fs::remove_file(&output).unwrap();
        fs::write(&output, "").unwrap();
        assert_eq!(
            output_free_at(&output),
            Err(OUTPUT_REPLACED.to_string()),
            "the new file says nothing of the held one"
        );
        drop(old);
        assert_eq!(
            output_free_at(&output),
            Err(OUTPUT_REPLACED.to_string()),
            "never free on a guess"
        );

        let id_path = store::output_id_path(&output);
        fs::remove_file(&id_path).unwrap();
        assert_eq!(output_free_at(&output), Err(OUTPUT_ID_MISSING.to_string()));
        fs::write(&id_path, "not numbers\n").unwrap();
        assert!(
            output_free_at(&output).is_err_and(|e| e.contains("does not hold a device")),
            "a damaged identity is not free"
        );
    }

    #[test]
    fn the_output_probe_compares_the_recorded_inode_alone() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("output.log");
        drop(open_output(&output).unwrap());
        let meta = fs::metadata(&output).unwrap();
        let id_path = store::output_id_path(&output);
        // The volume was mounted again under another device number; the file is the child's.
        fs::write(&id_path, format!("{} {}\n", meta.dev() ^ 1, meta.ino())).unwrap();
        assert_eq!(
            output_free_at(&output),
            Ok(true),
            "another device, the same inode"
        );
        fs::write(&id_path, format!("{} {}\n", meta.dev(), meta.ino() ^ 1)).unwrap();
        assert_eq!(
            output_free_at(&output),
            Err(OUTPUT_REPLACED.to_string()),
            "another inode is another file"
        );
    }

    #[test]
    fn is_free_on_a_fifo_at_the_output_path_says_held_at_once() {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;

        let dir = tempfile::tempdir().unwrap();
        let (path, held, _end) = held_file(&dir, 0);
        fs::remove_file(&path).unwrap();
        let name = CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: `name` is a valid C string that lives for the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        // On a thread, so an open that blocked on the FIFO fails here instead of hanging the test.
        let (sent, got) = mpsc::channel();
        thread::spawn(move || {
            let _ = sent.send(held.is_free());
        });
        let free = got
            .recv_timeout(PATIENCE)
            .expect("is_free blocked on a FIFO");
        assert!(!free, "a FIFO at the path is not the locked file");
    }

    #[test]
    fn a_helper_that_left_the_group_and_keeps_only_descriptors_above_2_holds_the_hold_file() {
        let dir = tempfile::tempdir().unwrap();
        let runner = CommandRunner::new().with_group_bound(Duration::from_millis(500));
        let (started, ended, helper) = run_with_a_helper(&runner, &dir, false);
        let left = helper.pid();
        assert_eq!(
            ended,
            (
                Final::ExitHeld(0, HeldReason::NoEof),
                Some(HeldReason::NoEof)
            )
        );
        // The runner lives on, and the service's side keeps no descriptor of the hold file.
        assert_eq!(
            hold_free_at(&started.output),
            Ok(false),
            "the helper keeps the hold file's lock"
        );
        assert_eq!(
            output_free_once_copies_close(&started.output),
            Ok(true),
            "the output's probe alone reads free"
        );
        drop(helper);
        assert_eq!(
            free_within(hold_free_at, &started.output),
            Ok(true),
            "no copy holds a lock once the helper is gone"
        );
        runner.join_owners(PATIENCE).unwrap();
        wait_group_empty(started.pgid());
        wait_group_empty(left);
    }

    #[test]
    fn a_helper_that_keeps_its_output_holds_both_the_hold_file_and_the_output() {
        let dir = tempfile::tempdir().unwrap();
        let runner = CommandRunner::new().with_group_bound(Duration::from_millis(500));
        let (started, ended, helper) = run_with_a_helper(&runner, &dir, true);
        let left = helper.pid();
        assert_eq!(
            ended,
            (
                Final::ExitHeld(0, HeldReason::NoEof),
                Some(HeldReason::NoEof)
            )
        );
        assert_eq!(hold_free_at(&started.output), Ok(false), "the hold is held");
        assert_eq!(
            output_free_at(&started.output),
            Ok(false),
            "and so is the output"
        );
        drop(helper);
        assert_eq!(free_within(hold_free_at, &started.output), Ok(true));
        assert_eq!(free_within(output_free_at, &started.output), Ok(true));
        runner.join_owners(PATIENCE).unwrap();
        wait_group_empty(started.pgid());
        wait_group_empty(left);
    }

    #[test]
    fn a_descendant_that_closes_every_descriptor_above_2_frees_the_hold_and_keeps_the_output() {
        let dir = tempfile::tempdir().unwrap();
        let ready = dir.path().join("ready");
        let pid_file = dir.path().join("pid");
        // The grandchild leads a session of its own and closes every descriptor above 2, up to its
        // limit, the hold file and the held pipe among them. Its stdout and stderr are still the
        // run's output.
        let script = format!(
            "/usr/bin/perl -MPOSIX -e 'setsid() or die; \
             POSIX::close($_) for 3..(POSIX::sysconf(POSIX::_SC_OPEN_MAX) - 1); \
             open(my $f, \">\", $ARGV[0]) or die; close $f; sleep 30' '{ready}' & \
             echo $! > '{pid}'; i=0; \
             while [ ! -e '{ready}' ] && [ $i -lt 400 ]; do sleep 0.05; i=$((i+1)); done; exit 0",
            ready = ready.display(),
            pid = pid_file.display(),
        );
        let helper = LeftHelper::new(pid_file.clone());
        let runner = CommandRunner::new().with_group_bound(Duration::from_millis(500));
        let started = start(&runner, &dir, &script);
        started.result.as_ref().unwrap();
        let ended = started.end();
        let left = helper.pid();
        assert_eq!(
            ended,
            (
                Final::ExitHeld(0, HeldReason::NoEof),
                Some(HeldReason::NoEof)
            )
        );
        assert_eq!(
            free_within(hold_free_at, &started.output),
            Ok(true),
            "no copy of the hold file is left"
        );
        assert_eq!(
            output_free_at(&started.output),
            Ok(false),
            "the grandchild keeps the output as its stdout"
        );
        drop(helper);
        assert_eq!(free_within(output_free_at, &started.output), Ok(true));
        runner.join_owners(PATIENCE).unwrap();
        wait_group_empty(started.pgid());
        wait_group_empty(left);
    }

    #[test]
    fn a_run_with_no_helper_leaves_its_hold_file_free_while_the_runner_lives() {
        let dir = tempfile::tempdir().unwrap();
        let runner = CommandRunner::new();
        let started = start(&runner, &dir, "exit 0");
        started.result.as_ref().unwrap();
        assert!(
            !this_process_has_open(&store::hold_path(&started.output)),
            "the service closed its descriptors of the hold file at the spawn"
        );
        assert_eq!(started.end(), (Final::Released(0), None));
        // Only a child that another test forks can hold a copy for a moment, until its exec.
        assert_eq!(
            free_within(hold_free_at, &started.output),
            Ok(true),
            "the service keeps no descriptor of the hold file"
        );
        finish(&runner, &started);
    }

    #[test]
    fn the_hold_probe_refuses_a_replaced_file_a_symlink_a_fifo_a_gone_file_and_a_bad_identity() {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;

        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("output.log");
        drop(open_output(&output).unwrap());
        let hold = store::hold_path(&output);
        let id_path = store::output_id_path(&output);
        assert_eq!(
            free_within(hold_free_at, &output),
            Ok(true),
            "a closed hold file is free"
        );

        // Kept open, the old file keeps its inode, so the new one has another.
        let old = File::open(&hold).unwrap();
        fs::remove_file(&hold).unwrap();
        fs::write(&hold, "").unwrap();
        assert_eq!(hold_free_at(&output), Err(HOLD_REPLACED.to_string()));
        drop(old);

        fs::remove_file(&hold).unwrap();
        let target = dir.path().join("target");
        fs::write(&target, "").unwrap();
        std::os::unix::fs::symlink(&target, &hold).unwrap();
        assert_eq!(
            hold_free_at(&output),
            Err(HOLD_REPLACED.to_string()),
            "a symlink is not followed"
        );

        fs::remove_file(&hold).unwrap();
        let name = CString::new(hold.as_os_str().as_bytes()).unwrap();
        // SAFETY: `name` is a valid C string that lives for the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        // On a thread, so a probe that blocked on the FIFO fails here instead of hanging the test.
        let (sent, got) = mpsc::channel();
        let fifo_output = output.clone();
        thread::spawn(move || {
            let _ = sent.send(hold_free_at(&fifo_output));
        });
        let probed = got
            .recv_timeout(PATIENCE)
            .expect("the probe blocked on a FIFO");
        assert_eq!(
            probed,
            Err(HOLD_REPLACED.to_string()),
            "a FIFO opens at once and is refused"
        );

        fs::remove_file(&hold).unwrap();
        assert_eq!(
            hold_free_at(&output),
            Err(HOLD_REPLACED.to_string()),
            "a gone file is not proven free"
        );

        let line = fs::read_to_string(&id_path).unwrap();
        let numbers: Vec<&str> = line.trim_end().split(' ').collect();
        assert_eq!(numbers.len(), 4, "{line:?}");
        let three = format!("{} {} {}\n", numbers[0], numbers[1], numbers[2]);
        for damaged in [line.trim_end(), three.as_str(), "junk\n"] {
            fs::write(&id_path, damaged).unwrap();
            let probed = hold_free_at(&output);
            assert!(
                probed
                    .as_ref()
                    .is_err_and(|e| e.contains("does not hold a device")),
                "a cut or damaged identity {damaged:?} is refused: {probed:?}"
            );
        }
        fs::write(&id_path, format!("{} {}\n", numbers[0], numbers[1])).unwrap();
        assert_eq!(hold_free_at(&output), Err(HOLD_ID_ABSENT.to_string()));
        fs::remove_file(&id_path).unwrap();
        assert_eq!(hold_free_at(&output), Err(OUTPUT_ID_MISSING.to_string()));
    }

    #[test]
    fn the_identity_file_reads_both_forms_and_an_old_one_still_serves_the_output_probe() {
        assert_eq!(
            parse_output_id("1 2\n"),
            Some(OutputId {
                ino: 2,
                hold_ino: None
            })
        );
        assert_eq!(
            parse_output_id("1 2 3 4\n"),
            Some(OutputId {
                ino: 2,
                hold_ino: Some(4)
            })
        );
        for damaged in [
            "",
            "\n",
            "1 2",
            "1 2 3 4",
            "1 2 3\n",
            "1 2 3 4 5\n",
            "1 x\n",
            "1  2\n",
            "1 2\n\n",
        ] {
            assert_eq!(parse_output_id(damaged), None, "{damaged:?}");
        }

        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("output.log");
        drop(open_output(&output).unwrap());
        let out = fs::metadata(&output).unwrap();
        let hold = fs::metadata(store::hold_path(&output)).unwrap();
        assert_eq!(
            read_output_id(&output),
            Ok(OutputId {
                ino: out.ino(),
                hold_ino: Some(hold.ino())
            }),
            "the written identity names both files"
        );

        // The widest line four numbers can make is read whole.
        let id_path = store::output_id_path(&output);
        let widest = format!("{m} {m} {m} {m}\n", m = u64::MAX);
        assert_eq!(u64::try_from(widest.len()).unwrap(), OUTPUT_ID_MAX);
        fs::write(&id_path, &widest).unwrap();
        assert_eq!(
            read_output_id(&output),
            Ok(OutputId {
                ino: u64::MAX,
                hold_ino: Some(u64::MAX)
            })
        );
        fs::write(&id_path, format!("{widest}x")).unwrap();
        assert!(
            read_output_id(&output)
                .unwrap_err()
                .contains("does not hold a device"),
            "a byte past the widest line is refused"
        );

        // An identity with two numbers records no hold file.
        fs::write(&id_path, format!("{} {}\n", out.dev(), out.ino())).unwrap();
        assert_eq!(
            read_output_id(&output),
            Ok(OutputId {
                ino: out.ino(),
                hold_ino: None
            })
        );
        assert_eq!(
            output_free_at(&output),
            Ok(true),
            "an old identity still serves"
        );
    }

    #[test]
    fn a_hold_probe_gives_its_lock_back_while_a_duplicate_stays_open() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("output.log");
        drop(open_output(&output).unwrap());
        assert_eq!(free_within(hold_free_at, &output), Ok(true));
        // Each probe's descriptor stays open past its return, as in a child forked during it.
        forked_copies::arm();
        assert_eq!(hold_free_at(&output), Ok(true), "a closed file is free");
        assert_eq!(forked_copies::kept(), 1, "the probe left its copy open");
        let second = File::open(store::hold_path(&output)).unwrap();
        assert!(
            second.try_lock().is_ok(),
            "a second open takes the lock at once"
        );
        second.unlock().unwrap();
        drop(second);
        assert_eq!(
            hold_free_at(&output),
            Ok(true),
            "a second probe reads it free, with the first copy still open"
        );
        assert_eq!(forked_copies::kept(), 2);
        forked_copies::release();
    }

    /// A thread that holds an exclusive lock on the file at its path from when it is told until it
    /// is told again, and answers each, as a probe of the hold file in another thread does.
    struct ProbeHolder {
        tell: mpsc::Sender<Option<bool>>,
        heard: mpsc::Receiver<()>,
        thread: Option<JoinHandle<()>>,
    }

    impl ProbeHolder {
        fn new(path: PathBuf) -> Self {
            let (tell, told) = mpsc::channel::<Option<bool>>();
            let (answer, heard) = mpsc::channel();
            let thread = thread::spawn(move || {
                let mut held: Option<File> = None;
                while let Ok(Some(lock)) = told.recv() {
                    if lock {
                        let file = File::open(&path).unwrap();
                        let fd = file.as_raw_fd();
                        // SAFETY: `flock` reads only the descriptor it is given, which `file`
                        // keeps open for the call.
                        let locked = unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) };
                        assert_eq!(locked, 0, "the probe's lock is granted");
                        held = Some(file);
                    } else if let Some(file) = held.take() {
                        // Given back before the close, so a copy another test's fork made cannot
                        // keep it.
                        // SAFETY: as above.
                        unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) };
                    }
                    if answer.send(()).is_err() {
                        break;
                    }
                }
            });
            Self {
                tell,
                heard,
                thread: Some(thread),
            }
        }

        fn say(&self, lock: bool) {
            self.tell.send(Some(lock)).unwrap();
            self.heard
                .recv_timeout(PATIENCE)
                .expect("the probe's thread answers");
        }

        /// Takes the exclusive lock, once the thread says it holds it.
        fn lock(&self) {
            self.say(true);
        }

        /// Gives the lock back and closes the file, once the thread says it did.
        fn unlock(&self) {
            self.say(false);
        }
    }

    impl Drop for ProbeHolder {
        fn drop(&mut self) {
            let _ = self.tell.send(None);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    /// Arms a hook that counts the tries of the hold file's shared lock and calls `on_try` with
    /// each try's number, from 1, just before it.
    fn count_share_tries(
        mut on_try: impl FnMut(u32) + 'static,
    ) -> (hold_steps::Armed, std::rc::Rc<Cell<u32>>) {
        let tries = std::rc::Rc::new(Cell::new(0));
        let counted = std::rc::Rc::clone(&tries);
        let armed = hold_steps::arm(move |step| {
            if step == hold_steps::HoldStep::Share {
                counted.set(counted.get() + 1);
                on_try(counted.get());
            }
        });
        (armed, tries)
    }

    /// Puts a new empty file at `path` in one rename, so it gets an inode of its own while the
    /// old one is still allocated.
    fn replace_file(path: &Path) {
        let new = path.with_extension("new");
        fs::write(&new, "").unwrap();
        fs::rename(&new, path).unwrap();
    }

    /// Asserts that `started` failed uncertain with a reason `check` accepts, recorded no spawn,
    /// ran nothing and left no descriptor of its output or its hold file open.
    fn assert_uncertain_and_closed(dir: &TempDir, started: &Started, check: impl Fn(&str) -> bool) {
        match &started.result {
            Err(StartError::Uncertain(why)) => assert!(check(why), "{why}"),
            other => panic!("not an uncertain start: {other:?}"),
        }
        assert!(
            started.spawned.lock().unwrap().is_none(),
            "no spawn was recorded"
        );
        assert!(!dir.path().join("ran").exists(), "the command never ran");
        assert!(
            !this_process_has_open(&store::hold_path(&started.output)),
            "no descriptor of the hold file is left"
        );
        assert!(
            !this_process_has_open(&started.output),
            "nor of the output file"
        );
    }

    #[test]
    fn a_probe_that_holds_the_hold_file_for_a_moment_does_not_fail_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let hold = store::hold_path(&dir.path().join("run").join("output.log"));
        let holder = std::rc::Rc::new(ProbeHolder::new(hold));
        let probe = std::rc::Rc::clone(&holder);
        // A probe holds its lock at the first try and has given it back by the second.
        let (armed, tries) = count_share_tries(move |tried| match tried {
            1 => probe.lock(),
            2 => probe.unlock(),
            _ => {}
        });
        let runner = CommandRunner::new();
        let started = start(&runner, &dir, "exit 0");
        drop(armed);
        drop(holder);
        started.result.as_ref().unwrap();
        assert_eq!(
            tries.get(),
            2,
            "the first try found the probe's lock, and the second took the shared lock"
        );
        assert_eq!(started.end(), (Final::Released(0), None));
        finish(&runner, &started);
    }

    #[test]
    fn a_hold_file_locked_past_the_bound_fails_the_start_and_leaves_no_descriptor() {
        let dir = tempfile::tempdir().unwrap();
        let hold = store::hold_path(&dir.path().join("run").join("output.log"));
        let holder = std::rc::Rc::new(ProbeHolder::new(hold));
        let probe = std::rc::Rc::clone(&holder);
        // A working bound ends the tries within about bound / pause of the first refusal.
        let most = 2 + (HOLD_SHARE_BOUND.as_millis() / HOLD_SHARE_PAUSE.as_millis()) as u32;
        let (armed, tries) = count_share_tries(move |tried| {
            if tried == 1 {
                probe.lock();
            }
            assert!(tried <= most, "the tries outlived the bound");
        });
        let runner = CommandRunner::new();
        let started = start(&runner, &dir, "touch ran");
        drop(armed);
        holder.unlock();
        drop(holder);
        assert!(tries.get() > 1, "the lock was tried again within the bound");
        assert_uncertain_and_closed(&dir, &started, |why| {
            why.starts_with("cannot lock the run's hold file: ")
        });
        runner.join_owners(PATIENCE).unwrap();
    }

    #[test]
    fn a_start_whose_hold_file_already_stands_is_uncertain_and_spawns_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let hold = store::hold_path(&dir.path().join("run").join("output.log"));
        fs::create_dir_all(hold.parent().unwrap()).unwrap();
        fs::write(&hold, "").unwrap();
        let runner = CommandRunner::new();
        let started = start(&runner, &dir, "touch ran");
        let named = hold.display().to_string();
        assert_uncertain_and_closed(&dir, &started, |why| {
            why.starts_with("cannot make ") && why.contains(&named)
        });
        runner.join_owners(PATIENCE).unwrap();
    }

    #[test]
    fn a_start_whose_hold_file_is_replaced_before_the_hold_step_is_uncertain_and_spawns_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let hold = store::hold_path(&dir.path().join("run").join("output.log"));
        let replaced = hold.clone();
        let armed = hold_steps::arm(move |step| {
            if step == hold_steps::HoldStep::Open {
                replace_file(&replaced);
            }
        });
        let runner = CommandRunner::new();
        let started = start(&runner, &dir, "touch ran");
        drop(armed);
        assert_uncertain_and_closed(&dir, &started, |why| why == HOLD_REPLACED);
        runner.join_owners(PATIENCE).unwrap();
    }

    /// An operator job of `script` in `dir`, as the operator job's own tests make one.
    fn job(dir: &Path, script: &str) -> crate::heavy_queue::operator_job::Prepared {
        crate::heavy_queue::operator_job::Prepared {
            program: PathBuf::from(SH),
            args: vec!["-c".into(), script.into()],
            cwd: dir.to_path_buf(),
            env: BTreeMap::from([("PATH".to_string(), "/usr/bin:/bin".to_string())]),
            marker: None,
            marker_wait: Duration::ZERO,
            max_secs: None,
            kill_grace: Duration::from_millis(200),
        }
    }

    /// Runs `job` with its output at `output` to its end, and asserts that it did not start, for a
    /// reason `check` accepts, heard no spawn, ran nothing and left no descriptor of its output or
    /// its hold file open.
    fn assert_job_not_started(dir: &TempDir, output: &Path, check: impl Fn(&str) -> bool) {
        use crate::heavy_queue::operator_job::{JobEnd, run_to_end};
        let job = job(dir.path(), "touch ran");
        let heard = Cell::new(false);
        let (end, open) = run_to_end(
            &job,
            output,
            OutputBound::RUN,
            |_| heard.set(true),
            |_, _| {},
            |_| panic!("nothing killed"),
        );
        match &end {
            JobEnd::NotStarted(why) => assert!(check(why), "{why}"),
            other => panic!("not a job that did not start: {other:?}"),
        }
        assert!(open.is_none());
        assert!(!heard.get(), "no spawn was heard");
        assert!(!dir.path().join("ran").exists(), "the job never ran");
        assert!(
            !this_process_has_open(&store::hold_path(output)),
            "no descriptor of the hold file is left"
        );
        assert!(!this_process_has_open(output), "nor of the output file");
    }

    #[test]
    fn an_operator_job_whose_hold_file_already_stands_does_not_start() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("job").join("output.log");
        let hold = store::hold_path(&output);
        fs::create_dir_all(hold.parent().unwrap()).unwrap();
        fs::write(&hold, "").unwrap();
        let named = hold.display().to_string();
        assert_job_not_started(&dir, &output, |why| {
            why.starts_with("cannot make ") && why.contains(&named)
        });
    }

    #[test]
    fn an_operator_job_whose_hold_file_is_replaced_before_the_hold_step_does_not_start() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("job").join("output.log");
        let replaced = store::hold_path(&output);
        let _armed = hold_steps::arm(move |step| {
            if step == hold_steps::HoldStep::Open {
                replace_file(&replaced);
            }
        });
        assert_job_not_started(&dir, &output, |why| why == HOLD_REPLACED);
    }
}
