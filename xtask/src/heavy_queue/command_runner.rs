//! The production [`Runner`]: it starts each admitted run's own command, exactly as the submit
//! check admitted it, and frees the run's slot only on evidence that the run's work ended.
//!
//! # The start
//!
//! [`Admitted::command`](super::request::Admitted::command) carries the program, its
//! arguments, its working directory and its whole cleared environment. The runner adds stdin
//! null and stdout and stderr on one pipe, and spawns the child as the leader of a new session,
//! and so of a new process group, with no controlling terminal. A reader thread appends that pipe
//! to the run's output file, created mode 0600 (other users are kept out; every session is this
//! same user, so any session can read it), and keeps at most the runner's output cap
//! ([`OUTPUT_MAX`] unless [`CommandRunner::with_output_max`] sets another): past it, the file
//! gets one [`OUTPUT_CUT`] line, and the rest is read and dropped, so the child never blocks on a
//! full pipe. No sandbox profile applies: the job runs as the service's user.
//!
//! The checks that make nothing outside the runner's own memory run first: the program is an
//! absolute path to an executable regular file, the working directory is a folder, the kqueue can
//! be made, `SIGCHLD` leaves our children to us, and the pipe can be made. A failure of any of them
//! is a start whose spawn was not attempted ([`StartError::SpawnNotAttempted`]); the run's
//! completion is let go before `start` returns. From the output file on, a failure is uncertain
//! ([`StartError::Uncertain`]), and so is a spawn error from the OS: a file or a thread may exist.
//! Before `start` returns, the child's pid, process group and start time, as the process table
//! gives them, are recorded through [`Completion::spawned`]. The run is live for a cancel before
//! that record, so a cancel never misses a run the store already holds.
//!
//! The spawn goes through [`Admitted::command`](super::request::Admitted::command), which is std's
//! spawn. std leaves a child every descriptor that lacks close-on-exec, and on macOS a new pipe
//! gets close-on-exec only in a second step. So this runner makes each pipe and spawns each child
//! under one lock for the whole process, and no run of it inherits another run's pipe. A spawn
//! elsewhere in the process that falls between those two steps can still inherit a pipe. Such a
//! leak can only keep a slot held (`no-eof`); it never frees one early.
//!
//! # The end
//!
//! One owner thread per run waits on the run's kqueue for the child's exit and reaps it with its
//! own `waitpid`. Then, for at most the group bound ([`GROUP_BOUND`] unless
//! [`CommandRunner::with_group_bound`] sets another), it reads the run's process group through
//! `proc_listpgrppids` every [`GROUP_POLL`] and waits for end of file on the output pipe. The slot
//! is freed only when the child was reaped, a listing of its group read empty, and the output
//! reached end of file. A group with a member left at the bound ends the run with its own exit
//! code, but the slot stays held (`group-live`); an output still open at the bound does the same
//! (`no-eof`). A death by signal reports 128 plus the signal, as a shell does.
//!
//! # Cancel
//!
//! [`Runner::cancel`] only posts to the run's owner, through the run's decision, as the fixture
//! runner does: a cancel and the run's own completion race on one lock, and the first wins. Only
//! the owner signals. It sends one SIGTERM to the run's own process group, and only while every
//! check holds: the leader is not yet reaped and no exit is pending, its pid is above 1 and not
//! ours, its group is its own pid and not ours, and the process table still names us its parent,
//! with the recorded start time and group. Once the leader is reaped, nothing is signalled, so a
//! cancel that comes after the leader's exit still ends the run cancelled, its slot held, and
//! sends nothing. Cancel is the only signal this runner sends. A run whose spawn could not be
//! recorded is not signalled: it runs to its own end and ends held (`spawn-unrecorded`).
//! [`StartRun`] carries no time limit, so the runner keeps none.
//!
//! # What this proves, and what it does not
//!
//! The evidence covers only processes that stay in the run's process group or keep its output
//! pipe open. A background process a script forgot, or a child that still holds the output, keeps
//! the slot held. That fits a cargo build, whose processes stay in the group.
//!
//! Honest tools can leave the group and close the output, and then nothing here sees them, so the
//! slot is freed while they still run. Known cases: a Node program that starts children with
//! `detached: true` (Playwright starts its browsers and its web server that way), coreutils
//! `timeout`, a shell with job control on (`set -m`), a daemon that calls `setsid` and closes its
//! output, and an app opened through launchd (`open`), which launchd starts outside the group.
//! A run of such a tool is released on evidence that does not cover all its work. Each run leads
//! a session of its own, but nothing scans that session: the scan is still the process group.
//! Whether such runs keep their slot, or are scanned and released by their session, is a ruling
//! still owed.
//!
//! It is no defence against a hostile process of the same user either: such a process can leave
//! the group, close its output, signal the job or trace it. A run whose exit watch or kqueue fails
//! (other than ESRCH) blocks its owner in `waitpid`, so a cancel cannot signal it; the slot stays
//! held either way.
//!
//! An output reader whose pipe never closes runs on after its run has ended, and is counted
//! ([`CommandRunner::detached_readers`]). It keeps appending, up to the cap, to the run's output
//! file; if the store has swept that file, the disk it uses comes back only when the pipe closes.

use std::cell::Cell;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::fixture_runner::{
    CANCELLED, Decision, Event, Final, GROUP_LIVE, Identity, Kqueue, NO_EOF, NOT_EXITED,
    NOT_OUR_CHILD, OWNER_FAILED, ProcInfo, RealSys, Report, SPAWN_UNRECORDED, Sys, WATCH_UNCERTAIN,
    Wait, Watch, check_children_kept,
};
use super::service::{Completion, Runner, StartError, StartRun};
use super::store::RunId;

/// How long an owner waits, after the reap, for the run's process group to empty and its output
/// to close. A cargo build leaves nothing behind, so a group still live this long after its
/// leader is a leftover the slot must not forget.
pub const GROUP_BOUND: Duration = Duration::from_secs(10);
/// How often an owner reads the group while it waits.
pub const GROUP_POLL: Duration = Duration::from_millis(20);
/// The most bytes of one run's output its file keeps. The store sweeps finished outputs past its
/// own total; this cap keeps one loud run from filling that total alone.
pub const OUTPUT_MAX: u64 = 256 * 1024 * 1024;
/// The line written once, after the kept bytes, when a run's output passes the cap.
pub const OUTPUT_CUT: &str =
    "\n[heavy queue: output cut at the cap; the rest was read and dropped]\n";
/// How many pids the first group listing holds; a full buffer is read again four times larger.
const SCAN_START: usize = 64;
const SCAN_RETRIES: usize = 3;
/// The start of every reason a start refuses before anything is made.
const NOT_STARTED: &str = "spawn not attempted";
/// How long a start whose spawn failed waits for its output reader to see end of file before it
/// counts the reader as detached and returns.
const READER_BOUND: Duration = Duration::from_secs(1);

/// Held from a run's pipe to its spawn, across every runner in the process, so no child of this
/// runner inherits another run's pipe before close-on-exec is set on it.
static SPAWNING: Mutex<()> = Mutex::new(());

/// Runs each admitted run's own command; see the module doc.
pub struct CommandRunner {
    group_bound: Duration,
    output_max: u64,
    live: Arc<Mutex<HashMap<RunId, Live>>>,
    owners: Mutex<Vec<JoinHandle<()>>>,
    /// Output readers left running because their pipe never closed.
    detached: Arc<AtomicUsize>,
    /// Runs that ended without proof that nothing of theirs still runs.
    unproven: Arc<AtomicUsize>,
    signals: Arc<AtomicUsize>,
}

impl Default for CommandRunner {
    fn default() -> Self {
        Self::new()
    }
}

impl CommandRunner {
    /// A runner with the [`GROUP_BOUND`] and the [`OUTPUT_MAX`] cap.
    pub fn new() -> Self {
        Self {
            group_bound: GROUP_BOUND,
            output_max: OUTPUT_MAX,
            live: Arc::default(),
            owners: Mutex::default(),
            detached: Arc::default(),
            unproven: Arc::default(),
            signals: Arc::default(),
        }
    }

    /// How long each owner waits after the reap for the group to empty and the output to close.
    pub fn with_group_bound(mut self, bound: Duration) -> Self {
        self.group_bound = bound;
        self
    }

    /// The most bytes of one run's output its file keeps.
    pub fn with_output_max(mut self, max: u64) -> Self {
        self.output_max = max;
        self
    }

    /// The SIGTERMs the owners have sent, one at most per accepted cancel.
    pub fn signals_sent(&self) -> usize {
        self.signals.load(Ordering::SeqCst)
    }

    /// How many runs ended without proof that nothing of theirs still runs, so their slots stay
    /// held.
    pub fn unproven_ends(&self) -> usize {
        self.unproven.load(Ordering::SeqCst)
    }

    /// How many output readers still run because their pipe never closed.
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

    /// Every error up to the pipe affirms no spawn was attempted: none of those steps starts a
    /// process or makes a file, and what they made is dropped on return, `report` with it. Every
    /// later error is uncertain.
    fn launch(&self, run: StartRun, report: Box<dyn Report>) -> Result<(), StartError> {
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
        let mut sys = RealSys::new(Arc::clone(&kq), Arc::clone(&decision));
        // Before the spawn, so a kernel that would reap the child for us refuses with nothing
        // started.
        if let Err(e) = check_children_kept(&mut sys) {
            return Err(StartError::SpawnNotAttempted(format!("{NOT_STARTED}: {e}")));
        }
        let spawning = SPAWNING.lock().unwrap_or_else(PoisonError::into_inner);
        let (pipe, writer) = io::pipe().map_err(|e| {
            StartError::SpawnNotAttempted(format!("{NOT_STARTED}: cannot make a pipe: {e}"))
        })?;
        let err_writer = writer.try_clone().map_err(|e| {
            StartError::SpawnNotAttempted(format!("{NOT_STARTED}: cannot copy the pipe: {e}"))
        })?;
        let mut cmd = admitted.command();
        cmd.stdin(Stdio::null()).stdout(writer).stderr(err_writer);
        // A session of its own: the child leads a new process group, as the group scan needs,
        // and has no controlling terminal, so /dev/tty and the job-control signals of the
        // service's terminal do not reach it.
        own_session(&mut cmd);
        // From here a folder, a file or a thread may exist, so every failure is uncertain.
        if let Some(dir) = output.parent() {
            fs::create_dir_all(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
        }
        let out = File::options()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&output)
            .map_err(|e| format!("cannot open {}: {e}", output.display()))?;
        let (ended, output_end) = mpsc::channel();
        // Started before the child, so a full pipe never blocks it.
        let reader = spawn_reader(pipe, out, self.output_max, ended)
            .map_err(|e| format!("cannot start the output reader: {e}"))?;
        let spawned = cmd.spawn();
        // The command holds our copies of the pipe's write end. Dropped here, only the child's
        // remain, so the reader sees end of file once the child's side closes.
        drop(cmd);
        drop(spawning);
        // A spawn error stays uncertain: it is the OS's report, not a proof this runner holds, and
        // the output file and the reader already exist.
        let child = match spawned {
            Ok(child) => child,
            Err(e) => {
                // No write end of ours is left, so the reader should reach end of file at once. A
                // copy some other spawn inherited would keep it open, so the wait is bounded.
                match output_end.recv_timeout(READER_BOUND) {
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
                },
            );
        // A failed record still returns ok: the owner then ends the run held, so no early end
        // reaches the client while the child runs.
        let recorded = match identity {
            Identity::Proven(info) => report.spawned(pid, info.pgid, info.start).is_ok(),
            Identity::Mismatch | Identity::Unreadable => false,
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
            group_bound: self.group_bound,
            live: Arc::clone(&self.live),
            detached: Arc::clone(&self.detached),
            unproven: Arc::clone(&self.unproven),
            signals: Arc::clone(&self.signals),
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
    fn start(&self, run: StartRun, done: Completion) -> Result<(), StartError> {
        self.launch(run, Box::new(done))
    }

    /// Ok only when the cancel won the run's decision, so the run then ends cancelled; an error
    /// when the run is not live here, its completion already won, or the post failed.
    fn cancel(&self, id: RunId) -> Result<(), String> {
        let live = self
            .live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&id)
            .cloned()
            .ok_or_else(|| format!("run {id} is not live here"))?;
        live.decision
            .cancel(|| live.kq.cancel())
            .map_err(|e| format!("run {id}: {e}"))
    }
}

/// A child started as this runner starts a run, for a caller that owns the child itself: the
/// operator job ([`super::operator_job::run_to_end`]).
pub(super) struct Logged {
    pub(super) child: Child,
    /// Appends the child's merged output to its file, up to the cap.
    pub(super) reader: JoinHandle<()>,
    /// Hears the bytes kept once the output reaches end of file, or the reader's read error.
    pub(super) output_end: mpsc::Receiver<io::Result<u64>>,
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

/// Spawns `cmd` with stdin null, in a session of its own (see [`own_session`]), and its stdout
/// and stderr on one pipe whose reader appends to `out`, keeping at most `max` bytes, as
/// [`CommandRunner`] starts a run. The pipe and the spawn happen under [`SPAWNING`], so neither
/// this child nor a run of the runner inherits the other's pipe. The caller reaps the child. An
/// error means no child is left: std reaps a child whose exec failed before it reports the error.
pub(super) fn spawn_logged(mut cmd: Command, out: File, max: u64) -> Result<Logged, String> {
    let spawning = SPAWNING.lock().unwrap_or_else(PoisonError::into_inner);
    let (pipe, writer) = io::pipe().map_err(|e| format!("cannot make a pipe: {e}"))?;
    let err_writer = writer
        .try_clone()
        .map_err(|e| format!("cannot copy the pipe: {e}"))?;
    own_session(&mut cmd);
    cmd.stdin(Stdio::null()).stdout(writer).stderr(err_writer);
    let (ended, output_end) = mpsc::channel();
    let reader = spawn_reader(pipe, out, max, ended)
        .map_err(|e| format!("cannot start the output reader: {e}"))?;
    let spawned = cmd.spawn();
    // Our copies of the pipe's write end go with the command, so only the child's remain.
    drop(cmd);
    drop(spawning);
    match spawned {
        Ok(child) => Ok(Logged {
            child,
            reader,
            output_end,
        }),
        Err(e) => {
            if matches!(
                output_end.recv_timeout(READER_BOUND),
                Ok(_) | Err(mpsc::RecvTimeoutError::Disconnected)
            ) {
                let _ = reader.join();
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

/// Appends the merged output to `out`, keeping at most `max` bytes and then one [`OUTPUT_CUT`]
/// line, and reads on to end of file, so the child never blocks on a full pipe. `ended` hears the
/// bytes kept once end of file comes, or the read error that stopped the reader.
fn spawn_reader(
    mut pipe: io::PipeReader,
    mut out: File,
    max: u64,
    ended: mpsc::Sender<io::Result<u64>>,
) -> io::Result<JoinHandle<()>> {
    thread::Builder::new()
        .name("hq-command-output".into())
        .spawn(move || {
            let mut buf = [0u8; 16 * 1024];
            let mut kept: u64 = 0;
            let mut writing = true;
            loop {
                match pipe.read(&mut buf) {
                    Ok(0) => {
                        let _ = ended.send(Ok(kept));
                        return;
                    }
                    Ok(n) => {
                        if !writing {
                            continue;
                        }
                        let room = max.saturating_sub(kept);
                        let take = usize::try_from(room).map_or(n, |room| n.min(room));
                        // A failed write stops the copy, never the draining.
                        writing = out.write_all(&buf[..take]).is_ok();
                        kept = kept.saturating_add(u64::try_from(take).unwrap_or(u64::MAX));
                        if writing && take < n {
                            writing = false;
                            let _ = out.write_all(OUTPUT_CUT.as_bytes());
                        }
                    }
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

/// A live run as a cancel reaches it: its owner's kqueue and its decision.
#[derive(Clone)]
struct Live {
    kq: Arc<Kqueue>,
    decision: Arc<Decision>,
}

#[derive(Debug, Default)]
struct Seen {
    exit: bool,
    signals: u32,
}

/// What an owner came to.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Ended {
    end: Final,
    /// Why the run's own evidence keeps the slot, whether or not a cancel won; `None` only for a
    /// run reaped with an empty group and a closed output.
    held: Option<&'static str>,
    /// The output reader has stopped, at end of file or on a read error, so it can be joined.
    reader_done: bool,
    signals: u32,
}

/// What an owner thread takes; held aside so a failed thread spawn can still run it in place.
struct OwnerTask {
    id: RunId,
    sys: RealSys,
    watch: Watch,
    report: Box<dyn Report>,
    output_end: mpsc::Receiver<io::Result<u64>>,
    reader: JoinHandle<()>,
    group_bound: Duration,
    live: Arc<Mutex<HashMap<RunId, Live>>>,
    detached: Arc<AtomicUsize>,
    unproven: Arc<AtomicUsize>,
    signals: Arc<AtomicUsize>,
}

impl OwnerTask {
    fn run(mut self) {
        let noted = Cell::new(None);
        let caught = panic::catch_unwind(AssertUnwindSafe(|| {
            own(
                &mut self.sys,
                &self.watch,
                &self.output_end,
                self.group_bound,
                &noted,
            )
        }));
        let ended = match caught {
            Ok(ended) => ended,
            // Still through the decision, so a cancel accepted before the panic ends cancelled.
            Err(_) => Ended {
                end: if self.sys.decision().settle() {
                    Final::Cancelled(noted.get())
                } else {
                    Final::FailedHeld(OWNER_FAILED)
                },
                held: Some(OWNER_FAILED),
                reader_done: false,
                signals: 0,
            },
        };
        if ended.reader_done || self.reader.is_finished() {
            let _ = self.reader.join();
        } else {
            // The pipe is still open somewhere, so its reader cannot end; it is counted instead.
            self.detached.fetch_add(1, Ordering::SeqCst);
        }
        if ended.held.is_some() {
            self.unproven.fetch_add(1, Ordering::SeqCst);
        }
        self.signals
            .fetch_add(ended.signals as usize, Ordering::SeqCst);
        self.live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
        self.report.finish(ended.end, ended.held);
    }
}

/// Owns one run from its spawn to its end: waits for the exit, signals the group at most once
/// and only for an accepted cancel, reaps, waits for the group to empty and the output to close,
/// and says how the run ends.
/// `noted` gets the exit code as soon as the reap gives it, so an owner that panics after still
/// reports it.
fn own(
    sys: &mut dyn Sys,
    w: &Watch,
    output_end: &mpsc::Receiver<io::Result<u64>>,
    group_bound: Duration,
    noted: &Cell<Option<i32>>,
) -> Ended {
    let mut seen = Seen::default();
    let mut uncertain = false;
    match w.watch {
        Ok(()) => {}
        Err(libc::ESRCH) => seen.exit = true,
        Err(_) => uncertain = true,
    }
    while !seen.exit && !uncertain {
        match sys.next_event(None) {
            Ok(Some(Event::Exit)) => seen.exit = true,
            // Signalled only for a cancel the decision accepted, never for the event alone.
            Ok(Some(Event::Cancel)) => {
                if sys.decision().cancelled() {
                    signal_group(sys, w, &mut seen);
                }
            }
            Ok(Some(Event::Eof) | None) => {}
            Err(_) => uncertain = true,
        }
    }
    // From here on nothing is signalled: once reaped, the pid may be reused.
    let waited = sys.reap(w.pid);
    let code = waited.ok().and_then(exit_code);
    noted.set(code);
    let pgid = match w.identity {
        Identity::Proven(info) if waited.is_ok() => Some(info.pgid),
        Identity::Proven(_) | Identity::Mismatch | Identity::Unreadable => None,
    };
    let (eof, reader_done, group_empty) = settle(sys, pgid, output_end, group_bound);
    let completed = completion(w, waited.is_ok(), code, uncertain, eof, group_empty);
    // Taken after all the evidence, so a cancel accepted at any moment before decides the end.
    let end = if sys.decision().settle() {
        Final::Cancelled(code)
    } else {
        completed.clone()
    };
    Ended {
        end,
        held: held_reason(&completed),
        reader_done,
        signals: seen.signals,
    }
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

/// Waits up to `bound` for the output's end of file and, when `pgid` is known, for a listing of
/// the group that reads empty, reading the group every [`GROUP_POLL`]. Whether end of file came,
/// whether the reader has stopped, and whether the last listing read empty. It reads only and
/// sends no signal.
fn settle(
    sys: &mut dyn Sys,
    pgid: Option<i32>,
    output_end: &mpsc::Receiver<io::Result<u64>>,
    bound: Duration,
) -> (bool, bool, bool) {
    let deadline = Instant::now() + bound;
    let mut eof = false;
    let mut reading = true;
    loop {
        if reading && !eof {
            let left = deadline.saturating_duration_since(Instant::now());
            match output_end.recv_timeout(left.min(GROUP_POLL)) {
                Ok(Ok(_)) => eof = true,
                Ok(Err(_)) | Err(mpsc::RecvTimeoutError::Disconnected) => reading = false,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        let empty = pgid.is_some_and(|pgid| group_empty(sys, pgid) == Some(true));
        if eof && (empty || pgid.is_none()) {
            return (eof, true, empty);
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return (eof, eof || !reading, empty);
        }
        if eof || !reading {
            thread::sleep(left.min(GROUP_POLL));
        }
    }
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
        Final::FailedHeld(NOT_OUR_CHILD)
    } else if w.identity == Identity::Mismatch {
        match code {
            Some(code) => Final::ExitHeld(code, NOT_OUR_CHILD),
            None => Final::FailedHeld(NOT_OUR_CHILD),
        }
    } else if !w.recorded {
        Final::FailedHeld(SPAWN_UNRECORDED)
    } else if let Some(code) = code {
        if uncertain {
            Final::ExitHeld(code, WATCH_UNCERTAIN)
        } else if !group_empty {
            Final::ExitHeld(code, GROUP_LIVE)
        } else if !eof {
            Final::ExitHeld(code, NO_EOF)
        } else {
            Final::Released(code)
        }
    } else {
        Final::FailedHeld(NOT_EXITED)
    }
}

/// The reason `end` keeps the slot, or `None` for a release.
fn held_reason(end: &Final) -> Option<&'static str> {
    match end {
        Final::Released(_) => None,
        Final::ExitHeld(_, reason) | Final::FailedHeld(reason) => Some(*reason),
        Final::Cancelled(_) => Some(CANCELLED),
    }
}

/// Sends the run's process group its one SIGTERM, only while every check holds: the leader is
/// unreaped and no exit is pending, so its pid, and with it the group id, cannot have been reused.
fn signal_group(sys: &mut dyn Sys, w: &Watch, seen: &mut Seen) {
    if seen.signals > 0 || seen.exit {
        return;
    }
    let Identity::Proven(recorded) = w.identity else {
        return;
    };
    loop {
        match sys.next_event(Some(Duration::ZERO)) {
            Ok(Some(Event::Exit)) => {
                seen.exit = true;
                return;
            }
            Ok(Some(Event::Cancel | Event::Eof)) => {}
            Ok(None) => break,
            Err(_) => return,
        }
    }
    let own = sys.own_pid();
    if w.pid <= 1 || w.pid == own || recorded.pgid != w.pid {
        return;
    }
    // SAFETY: getpgrp takes no arguments.
    if recorded.pgid == unsafe { libc::getpgrp() } {
        return;
    }
    match sys.proc_info(w.pid) {
        Ok(now) if now.ppid == own && now.start == recorded.start && now.pgid == recorded.pgid => {}
        _ => return,
    }
    if !matches!(sys.children_kept(), Ok(true)) {
        return;
    }
    seen.signals += 1;
    // A refused kill sends nothing; the run still ends cancelled, its slot held.
    let _ = terminate_group(recorded.pgid);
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

fn errno() -> i32 {
    io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

#[cfg(test)]
mod tests {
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

    type Heard = (Final, Option<&'static str>);
    type Record = Arc<Mutex<Option<(i32, i32, u64)>>>;

    /// Stands in for the service's [`Completion`]: it keeps the spawn record and sends the end.
    struct Probe {
        spawned: Record,
        refuse: bool,
        ended: mpsc::Sender<Heard>,
    }

    impl Report for Probe {
        fn spawned(&self, pid: i32, pgid: i32, start_time: u64) -> Result<(), String> {
            if self.refuse {
                return Err("the record was refused".into());
            }
            *self.spawned.lock().unwrap() = Some((pid, pgid, start_time));
            Ok(())
        }

        fn finish(self: Box<Self>, end: Final, held: Option<&'static str>) {
            let _ = self.ended.send((end, held));
        }
    }

    /// What a test reads of one started run.
    struct Started {
        result: Result<(), StartError>,
        spawned: Record,
        ended: mpsc::Receiver<Heard>,
        output: PathBuf,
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
        }
    }

    fn start_program(
        runner: &CommandRunner,
        dir: &TempDir,
        program: PathBuf,
        args: &[&str],
        refuse: bool,
    ) -> Started {
        let output = dir.path().join("run").join("output.log");
        let run = StartRun {
            id: ID,
            holder: "fable2".into(),
            admitted: admitted(dir.path(), program, args),
            output: output.clone(),
            slot: dir.path().join("slot"),
        };
        let spawned = Record::default();
        let (tx, ended) = mpsc::channel();
        let probe = Probe {
            spawned: Arc::clone(&spawned),
            refuse,
            ended: tx,
        };
        let result = runner.launch(run, Box::new(probe));
        Started {
            result,
            spawned,
            ended,
            output,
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
    fn spawn_logged_gives_the_child_a_session_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let out = File::create(dir.path().join("out")).unwrap();
        let mut cmd = Command::new(SH);
        cmd.args(["-c", "sleep 12"])
            .env_clear()
            .env("PATH", "/usr/bin:/bin");
        let Logged {
            mut child,
            reader,
            output_end: _,
        } = spawn_logged(cmd, out, OUTPUT_MAX).unwrap();
        let pid = i32::try_from(child.id()).unwrap();
        // SAFETY: `getsid` and `getpgid` only read the process table.
        let (session, pgid, ours) =
            unsafe { (libc::getsid(pid), libc::getpgid(pid), libc::getsid(0)) };
        terminate_group(pid).unwrap();
        child.wait().unwrap();
        reader.join().unwrap();
        assert_eq!(session, pid, "the child leads its session");
        assert_eq!(pgid, pid, "and its group");
        assert_ne!(session, ours, "which is not the test's session");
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
            (Final::ExitHeld(5, GROUP_LIVE), Some(GROUP_LIVE))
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
    fn output_over_the_cap_is_cut_and_the_rest_drained() {
        let dir = tempfile::tempdir().unwrap();
        let runner = CommandRunner::new().with_output_max(10);
        let started = start(&runner, &dir, "printf 0123456789abcdef; printf more");
        started.result.as_ref().unwrap();
        assert_eq!(started.end(), (Final::Released(0), None));
        assert_eq!(started.output(), format!("0123456789{OUTPUT_CUT}"));
        finish(&runner, &started);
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
            (Final::FailedHeld(SPAWN_UNRECORDED), Some(SPAWN_UNRECORDED))
        );
        assert!(
            began.elapsed() >= Duration::from_millis(900),
            "the child ran to its own end"
        );
        assert_eq!(runner.signals_sent(), 0, "only a cancel signals");
        runner.join_owners(PATIENCE).unwrap();
        assert_eq!(runner.unproven_ends(), 1);
    }

    #[test]
    fn a_spawn_the_os_refuses_is_uncertain_and_its_reader_is_joined() {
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
            "the reader ended and was joined"
        );
        runner.join_owners(PATIENCE).unwrap();
    }
}
