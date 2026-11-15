//! The mutant test-run memory watchdog (`hylla-mutant-watch`).
//!
//! A cargo-mutants test run can run away past every memory guard the machine
//! has (card mac-restart-mutant-memory-2026-11-03). The watchdog wraps each `cargo test`/`cargo nextest run` invocation: it sums
//! the running child's whole descendant tree's `phys_footprint` every 200 ms
//! and kills every process it counted once the sum passes a declared cap.
//!
//! Measurement is FOOTPRINT (`ri_phys_footprint` through `proc_pid_rusage`),
//! not RSS, and the tree is a parent-pid walk (`proc_listchildpids`), not a
//! process group: a child that `setsid`s stays inside the walk and inside the
//! kill. The cap is read from the machine's own cap file
//! `.hylla-mutant-cap.json` at the scratch root (key
//! `mutants_memory_cap_bytes`). A FILE OF ITS OWN, not a key in
//! `.hylla-run-guards.json`: `lanetest.read_guards` refuses a guards file
//! holding any key beyond its four, so a cap declared there would refuse
//! every heavy run on the machine (`.hylla-sim-boot-guard.json` is separate
//! for the same reason). When the file is absent or has no key the ruled
//! default is 4 GiB.
//!
//! Outcome mapping (cargo-mutants 27.1.0, `src/outcome.rs`/`src/process.rs`):
//! a killed test phase maps to `Exit::Signalled`, whose `SummaryOutcome` is
//! `Failure` — not `CaughtMutant`, but also not counted in any bucket, so the
//! lab would exit 0. To be neither caught nor a pass, the watchdog, after a
//! cap kill, stays alive until cargo-mutants' own test timeout reaps it:
//! `Exit::Timeout` maps to `SummaryOutcome::Timeout` and exit code 3, loud
//! every time, and the killed run's scenario log carries the `MEMORY CAP`
//! marker naming the real cause.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::Duration;

/// One sample of the watched tree.
pub const SAMPLE_INTERVAL: Duration = Duration::from_millis(200);

/// The cap when the guards file does not declare one (ruled start: 4 GiB).
pub const DEFAULT_CAP_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// The fixed size of the child-pid buffer, in pids. Generous: a truncation
/// would read as "no children", so the size is never a guess. 4096 direct
/// children of one watched pid is far past any cargo/nextest fan-out.
const MAX_CHILD_PIDS: usize = 4096;

/// The cap file of the scratch root (beside `.hylla-run-guards.json`, a file
/// of its own for the reason in the module head); one declared place to
/// change the cap, changeable without a code edit.
pub const CAP_GUARDS_FILE: &str = ".hylla-mutant-cap.json";

/// The one key the cap file holds.
pub const CAP_KEY: &str = "mutants_memory_cap_bytes";

/// The watchdog stopped a run because the tree crossed the cap (the exit code
/// `lanes.py memory-watch` also uses for a stop over the limit).
pub const EXIT_CAP: i32 = 90;

/// The watchdog refused to watch: nothing was started or the run was stopped
/// and the reason named. Never a pass.
pub const EXIT_REFUSED: i32 = 3;

/// Every line the watchdog prints names this prefix, so a log reader can tell
/// its words from the watched run's own output.
pub const MARKER: &str = "hylla-mutant-watch:";

/// The line a cap kill prints. A scenario log holding it and `cargo mutants`'
/// own `Timeout` outcome together name the cause: a memory cap, not a slow
/// test.
pub const CAP_LINE: &str = "HYLLA MUTANT MEMORY CAP: the watched process tree crossed the declared cap; the whole tree was killed";

/// Why a tree reading failed. The run must stop and name it; an unreadable
/// process is never a reason to keep watching with partial information.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReaderError {
    pub what: &'static str,
    pub errno: i32,
}

impl std::fmt::Display for ReaderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} (errno {})", self.what, self.errno)
    }
}

/// The system face of the watchdog. Production reads the real syscalls; tests
/// script the failures the loop must fail closed on.
pub trait TreeReader {
    /// Live direct children of `pid`. A pid that no longer exists has none.
    fn children(&mut self, pid: u32) -> Result<Vec<u32>, ReaderError>;

    /// `phys_footprint` of `pid`; `None` when the pid is gone.
    fn footprint(&mut self, pid: u32) -> Result<Option<u64>, ReaderError>;
}

/// The real macOS reader: `proc_listchildpids` for the walk,
/// `proc_pid_rusage(RUSAGE_INFO_V2)` for the footprint.
#[derive(Default)]
pub struct RealReader;

impl TreeReader for RealReader {
    fn children(&mut self, pid: u32) -> Result<Vec<u32>, ReaderError> {
        let ppid = c_int_of(pid).ok_or(ReaderError {
            what: "pid does not fit c_int",
            errno: 0,
        })?;
        Ok(list_child_pids(ppid)?.unwrap_or_default())
    }

    fn footprint(&mut self, pid: u32) -> Result<Option<u64>, ReaderError> {
        let p = c_int_of(pid).ok_or(ReaderError {
            what: "pid does not fit c_int",
            errno: 0,
        })?;
        let mut info = std::mem::MaybeUninit::<libc::rusage_info_v2>::zeroed();
        // SAFETY: `info` is a live buffer of exactly the struct this flavor
        // fills, the call takes it typed as `rusage_info_t *`, and it is read
        // only after the call reports success.
        let status = unsafe {
            libc::proc_pid_rusage(
                p,
                libc::RUSAGE_INFO_V2,
                info.as_mut_ptr().cast::<libc::rusage_info_t>(),
            )
        };
        if status == 0 {
            // SAFETY: the call filled the struct.
            let info = unsafe { info.assume_init() };
            return Ok(Some(info.ri_phys_footprint));
        }
        match errno() {
            libc::ESRCH => Ok(None),
            e => Err(ReaderError {
                what: "proc_pid_rusage refused",
                errno: e,
            }),
        }
    }
}

fn c_int_of(pid: u32) -> Option<libc::c_int> {
    libc::c_int::try_from(pid).ok()
}

/// A `kill` operand that names exactly one process number: 2 through
/// `i32::MAX`. It is never 0, never 1, and never negative, so `kill` never
/// reads it as a process group or as every process. Production code makes
/// one only through `signal_target`.
///
/// It is not proof that we own that process, and not proof that the number
/// still names the process we meant: a process can exit and its number can
/// be reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignalTarget(libc::pid_t);

impl SignalTarget {
    pub fn get(self) -> libc::pid_t {
        self.0
    }
}

/// The one checked conversion from a pid in data to a signal operand. `kill`
/// reads 0 as the caller's own process group, -1 and below as every process
/// it may signal or a whole group, and 1 is the system's first process, so
/// only 2 through `i32::MAX` give a target.
pub fn signal_target(pid: u32) -> Option<SignalTarget> {
    let target = libc::pid_t::try_from(pid).ok()?;
    (target >= 2).then_some(SignalTarget(target))
}

/// The one way the watchdog signals. Production sends SIGKILL; tests record.
trait Signaller {
    fn kill(&mut self, target: SignalTarget);
}

/// Sends SIGKILL to one `SignalTarget`. It does not read the result of the
/// `kill` call, so a signal that fails is not reported.
struct RealSignaller;

impl Signaller for RealSignaller {
    fn kill(&mut self, target: SignalTarget) {
        // SAFETY: `kill` is a plain syscall; the operand is one process id of
        // 2 or more, never a group or broadcast value.
        unsafe { libc::kill(target.get(), libc::SIGKILL) };
    }
}

/// Counted pids that are not valid signal targets. Their batch was refused
/// whole: nothing was signalled.
#[derive(Debug, PartialEq, Eq)]
pub struct BadTargets(pub Vec<u32>);

impl std::fmt::Display for BadTargets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the counted tree holds pids that are not valid signal targets ({:?}), so nothing was signalled",
            self.0
        )
    }
}

fn errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// `proc_listchildpids`'s observed contract, which differs from the
/// `libproc.h` comment: with a buffer it returns the NUMBER OF PIDS written,
/// `-1` on error; a buffer smaller than the child list silently truncates
/// (return 0), so a wrong size reads as "no children" — the size below is a
/// fixed generous maximum, never a probe. A null-buffer call sizes ALL
/// processes, so it is never used to size.
fn list_child_pids(ppid: libc::c_int) -> Result<Option<Vec<u32>>, ReaderError> {
    unsafe extern "C" {
        fn proc_listchildpids(
            ppid: libc::c_int,
            buffer: *mut libc::c_void,
            buffersize: libc::c_int,
        ) -> libc::c_int;
    }
    let mut buf = vec![0u32; MAX_CHILD_PIDS];
    // The call takes its buffer size in BYTES; a size in pids would hand it a
    // quarter of the buffer and truncate silently.
    let buf_bytes = buf
        .len()
        .checked_mul(std::mem::size_of::<u32>())
        .and_then(|bytes| libc::c_int::try_from(bytes).ok())
        .ok_or(ReaderError {
            what: "child-pid buffer size does not fit c_int",
            errno: 0,
        })?;
    // SAFETY: the buffer is live and writable, and `buf_bytes` is exactly its
    // length in bytes, so the call never writes past its end.
    let wrote = unsafe { proc_listchildpids(ppid, buf.as_mut_ptr().cast(), buf_bytes) };
    if wrote < 0 {
        return match errno() {
            libc::ESRCH => Ok(None),
            e => Err(ReaderError {
                what: "proc_listchildpids refused",
                errno: e,
            }),
        };
    }
    if wrote == 0 {
        // A live pid with no children — or, unseen by the caller here, a
        // buffer that would have truncated. MAX_CHILD_PIDS makes truncation
        // impossible for a test tree, so a zero is the no-children case.
        return Ok(None);
    }
    buf.truncate(usize::try_from(wrote).unwrap_or(0));
    Ok(Some(buf))
}

/// What one watched run ended as.
#[derive(Debug, PartialEq, Eq)]
pub enum Watched {
    /// The child ran to completion; its exit code.
    Child(i32),
    /// The tree crossed the cap and every counted pid was killed.
    Cap(u64),
    /// A reading failed or a kill was refused; the run stopped and named it.
    Reader(String),
}

/// The cap for this machine: the cap file's declared value, else the ruled
/// default. A cap file that exists but cannot be read or parsed fails
/// closed — it cannot be told from an unset cap, and a silently different cap
/// is worse than a refused run.
pub fn cap_bytes(scratch_root: Option<&Path>) -> Result<u64, String> {
    let Some(root) = scratch_root else {
        return Ok(DEFAULT_CAP_BYTES);
    };
    let file = root.join(CAP_GUARDS_FILE);
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        // No cap file here: nothing is declared, so the ruled default.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(DEFAULT_CAP_BYTES),
        Err(e) => return Err(format!("{} cannot be read: {e}", file.display())),
    };
    let value: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| format!("{} is not readable JSON: {e}", file.display()))?;
    let Some(raw) = value.get(CAP_KEY) else {
        return Ok(DEFAULT_CAP_BYTES);
    };
    let bytes = raw.as_u64().ok_or_else(|| {
        format!(
            "{} sets {} to a value that is not a byte count: {raw}",
            file.display(),
            CAP_KEY
        )
    })?;
    if bytes == 0 {
        return Err(format!(
            "{} sets {} to zero, which watches nothing",
            file.display(),
            CAP_KEY
        ));
    }
    Ok(bytes)
}

/// Walk the descendant tree of `root` (itself included) and sum every live
/// member's footprint. A member that leaves between two readings simply stops
/// counting; a reading that FAILS stops the run.
pub fn sample(reader: &mut dyn TreeReader, root: u32) -> Result<(u64, Vec<u32>), ReaderError> {
    let mut total = 0u64;
    let mut counted = Vec::new();
    let mut queue = vec![root];
    while let Some(pid) = queue.pop() {
        match reader.footprint(pid)? {
            Some(bytes) => total += bytes,
            None => continue,
        }
        counted.push(pid);
        queue.extend(reader.children(pid)?);
    }
    Ok((total, counted))
}

/// Kill every counted pid, or none. The whole list is checked first: one
/// member that is not a valid signal target refuses the batch, because a
/// partial kill would report a contained tree that is not.
fn kill_all(signaller: &mut dyn Signaller, counted: &[u32]) -> Result<(), BadTargets> {
    let mut targets = Vec::with_capacity(counted.len());
    let mut bad = Vec::new();
    for &pid in counted {
        match signal_target(pid) {
            Some(target) => targets.push(target),
            None => bad.push(pid),
        }
    }
    if !bad.is_empty() {
        return Err(BadTargets(bad));
    }
    // A pid that already exited stays dead; every other counted pid dies.
    for target in targets {
        signaller.kill(target);
    }
    Ok(())
}

/// What one sample of the watched tree decided.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    /// Under the cap; the tree's total.
    Below(u64),
    /// Over the cap and every counted pid was signalled; the tree's total.
    Killed(u64),
    /// The run must stop; the reason.
    Stop(String),
}

fn step(reader: &mut dyn TreeReader, signaller: &mut dyn Signaller, root: u32, cap: u64) -> Step {
    match sample(reader, root) {
        Ok((total, counted)) if total > cap => match kill_all(signaller, &counted) {
            Ok(()) => Step::Killed(total),
            Err(bad) => Step::Stop(format!(
                "the tree crossed the cap ({total} bytes, cap {cap} bytes) and was NOT killed: {bad}"
            )),
        },
        Ok((total, _)) => Step::Below(total),
        Err(e) => Step::Stop(e.to_string()),
    }
}

/// Watch `child`'s descendant tree against `cap`, sampling every
/// `SAMPLE_INTERVAL`. The returned outcome is the caller's exit code and
/// report; a `Reader` outcome means the run stopped and named it.
pub fn watch(child: &mut Child, reader: &mut dyn TreeReader, cap: u64) -> Watched {
    let root = child.id();
    let mut signaller = RealSignaller;
    let mut peak = 0u64;
    loop {
        // Completion is checked before each sample, so a child that finishes
        // between samples is never mistaken for a cap kill.
        match child.try_wait() {
            Ok(Some(status)) => {
                report_peak(peak, cap);
                return Watched::Child(status.code().unwrap_or(-1));
            }
            Ok(None) => {}
            Err(e) => return stop_on_failure(child, format!("wait refused: {e}")),
        }
        match step(reader, &mut signaller, root, cap) {
            Step::Below(total) => peak = peak.max(total),
            Step::Killed(total) => {
                peak = peak.max(total);
                // The line follows the kill, so a reader that sees it knows
                // every counted pid has already been signalled.
                eprintln!("{MARKER} {CAP_LINE} (peak {total} bytes, cap {cap} bytes)");
                let _ = child.wait();
                report_peak(peak, cap);
                return Watched::Cap(peak);
            }
            // A refused kill still stops the run through the held child,
            // which std signals only while it is unreaped.
            Step::Stop(why) => return stop_on_failure(child, why),
        }
        std::thread::sleep(SAMPLE_INTERVAL);
    }
}

fn report_peak(peak: u64, cap: u64) {
    eprintln!("{MARKER} peak tree footprint {peak} bytes (cap {cap} bytes)");
}

/// Kill the watched child and report the run as stopped, never completed.
fn stop_on_failure(child: &mut Child, why: String) -> Watched {
    let _ = child.kill();
    let _ = child.wait();
    eprintln!("{MARKER} the run stopped: {why}");
    Watched::Reader(why)
}

/// Spawn the sentinel that stops the tree if this watchdog dies. Its one job
/// is fail-closed containment: a watchdog that dies must not leave a run
/// running unwatched.
pub fn spawn_sentinel(child_pid: u32) -> Result<Child, String> {
    let exe =
        std::env::current_exe().map_err(|e| format!("cannot resolve the watchdog binary: {e}"))?;
    Command::new(exe)
        .args([
            "sentinel",
            "--parent",
            &std::process::id().to_string(),
            "--root",
            &child_pid.to_string(),
        ])
        .spawn()
        .map_err(|e| format!("cannot start the fail-closed sentinel: {e}"))
}

/// Wait for the watchdog `parent` to die, then kill the tree rooted at
/// `root`. It fails closed: a bad pid or a failed walk signals nothing and
/// says why.
pub fn run_sentinel(parent: u32, root: u32) {
    let outcome = sentinel(
        parent,
        root,
        &mut RealReader,
        &mut RealSignaller,
        &mut |parent: SignalTarget| loop {
            std::thread::sleep(SAMPLE_INTERVAL);
            // A dead watchdog orphans this sentinel to launchd, which changes
            // its parent pid — the one liveness check that a zombie cannot
            // fool (a SIGKILLed parent lingers as a zombie until reaped, and
            // `kill(pid, 0)` still succeeds on it).
            // SAFETY: `getppid` takes nothing and cannot fail.
            if unsafe { libc::getppid() } != parent.get() {
                return;
            }
        },
    );
    match outcome {
        Ok(()) => eprintln!(
            "{MARKER} sentinel: the watchdog died; the watched tree rooted at {root} was killed"
        ),
        Err(why) => eprintln!("{MARKER} sentinel: {why}"),
    }
}

/// The sentinel's decision. Both pids are checked before anything else, so
/// a bad one reads no tree, waits for nothing and signals nothing.
/// `await_gone` returns once the watchdog is gone. `Ok` means every counted
/// pid was signalled; `Err` names why nothing was.
fn sentinel(
    parent: u32,
    root: u32,
    reader: &mut dyn TreeReader,
    signaller: &mut dyn Signaller,
    await_gone: &mut dyn FnMut(SignalTarget),
) -> Result<(), String> {
    let Some(parent_target) = signal_target(parent) else {
        return Err(format!(
            "refused: --parent {parent} is not a valid process id; nothing is watched and nothing was signalled"
        ));
    };
    if signal_target(root).is_none() {
        return Err(format!(
            "refused: --root {root} is not a valid process id; nothing is watched and nothing was signalled"
        ));
    }
    await_gone(parent_target);
    let (_, counted) = sample(reader, root).map_err(|e| {
        format!(
            "the watchdog died and the tree walk failed ({e}); the tree rooted at {root} was NOT killed and nothing was signalled"
        )
    })?;
    kill_all(signaller, &counted).map_err(|bad| {
        format!("the watchdog died; the tree rooted at {root} was NOT killed: {bad}")
    })
}

/// The guards file of the declared scratch root, read like `reap.py` and
/// `lanetest.py` read it.
pub fn guards_file_for_this_run() -> Option<PathBuf> {
    let root = std::env::var_os("CASCADE_SCRATCH_ROOT")?;
    let path = PathBuf::from(root);
    if path.is_dir() {
        Some(path)
    } else {
        eprintln!(
            "{MARKER} CASCADE_SCRATCH_ROOT names {path:?}, which is not a dir; using the ruled default cap"
        );
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A stub reader: scripted footprints and scripted child listings,
    /// including the failures the loop must fail closed on.
    struct Stub {
        footprints: HashMap<u32, Result<Option<u64>, ReaderError>>,
        children: HashMap<u32, Result<Vec<u32>, ReaderError>>,
    }

    impl TreeReader for Stub {
        fn children(&mut self, pid: u32) -> Result<Vec<u32>, ReaderError> {
            self.children
                .get(&pid)
                .cloned()
                .unwrap_or_else(|| Ok(Vec::new()))
        }
        fn footprint(&mut self, pid: u32) -> Result<Option<u64>, ReaderError> {
            self.footprints.get(&pid).cloned().unwrap_or(Ok(Some(1)))
        }
    }

    fn cannot_list(_pid: u32) -> ReaderError {
        ReaderError {
            what: "proc_listchildpids refused",
            errno: 5,
        }
    }

    /// FAIL CLOSED: a reading that fails stops the run — the child is killed
    /// and the outcome names the failure, never a completed watch.
    #[test]
    fn a_failed_reading_stops_the_run() {
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("600")
            .spawn()
            .expect("start the watched child");
        let mut reader = Stub {
            footprints: HashMap::new(),
            children: HashMap::from([(child.id(), Err(cannot_list(child.id())))]),
        };
        let outcome = watch(&mut child, &mut reader, u64::MAX);
        let _ = child.wait();
        match outcome {
            Watched::Reader(_) => {}
            Watched::Cap(_) => panic!("a reading failure never reads as a cap kill"),
            Watched::Child(code) => {
                panic!("a reading failure never ends as a completed watch (code {code})")
            }
        }
        assert!(
            !alive_check(child.id()),
            "the stopped run is not left running"
        );
    }

    fn alive_check(pid: u32) -> bool {
        let target = signal_target(pid)
            .unwrap_or_else(|| panic!("pid {pid} is not a valid signal target; nothing probed"));
        // SAFETY: signal 0 is a plain liveness probe of one process id.
        unsafe { libc::kill(target.get(), 0) == 0 }
    }

    /// A pid that leaves between readings stops counting without failing: the
    /// tree is sampled whole, and what left is no longer watched because it
    /// no longer exists.
    #[test]
    fn a_pid_that_leaves_between_readings_does_not_stop_the_run() {
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("600")
            .spawn()
            .expect("start the watched child");
        let mut reader = Stub {
            footprints: HashMap::from([
                (child.id(), Ok(Some(1024))),
                (1, Ok(None)), // a child that left mid-sample
            ]),
            children: HashMap::from([(child.id(), Ok(vec![1]))]),
        };
        let (total, counted) = sample(&mut reader, child.id()).expect("the sample succeeds");
        assert_eq!(counted, vec![child.id()]);
        assert_eq!(total, 1024);
        let _ = child.kill();
        let _ = child.wait();
    }

    /// The real reader walks by parent pid: a shell whose background sleep is
    /// its child is one live tree.
    #[test]
    fn the_real_reader_walks_the_tree_by_parent_pid() {
        let mut sh = std::process::Command::new("/bin/sh")
            .args(["-c", "sleep 600 & wait"])
            .spawn()
            .expect("start the shell");
        // The shell forks its sleep some time after spawn returns, so the walk
        // is retried until the tree is whole or the deadline passes.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let walked = loop {
            match sample(&mut RealReader, sh.id()) {
                Ok((total, counted)) if counted.len() == 2 => break Ok((total, counted)),
                Ok(_) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                other => break other,
            }
        };
        // Cleanup runs before any assertion, and walks the tree once more, so
        // a failed or partial walk still leaves no `sleep 600` behind.
        let mut doomed = walked
            .as_ref()
            .map(|(_, counted)| counted.clone())
            .unwrap_or_default();
        if let Ok((_, now)) = sample(&mut RealReader, sh.id()) {
            doomed.extend(now);
        }
        let killed = kill_all(&mut RealSignaller, &doomed);
        let _ = sh.kill();
        let _ = sh.wait();
        killed.expect("every walked pid is a valid signal target");
        let (total, counted) = walked.expect("the walk succeeds");
        assert!(counted.contains(&sh.id()), "the walk includes the root pid");
        assert_eq!(
            counted.len(),
            2,
            "the walk reaches the shell's child sleep: {counted:?}"
        );
        assert!(total > 0, "the footprint sum is read, not assumed: {total}");
    }

    /// Records every target it is handed; signals nothing.
    #[derive(Default)]
    struct Recorder(Vec<libc::pid_t>);

    impl Signaller for Recorder {
        fn kill(&mut self, target: SignalTarget) {
            self.0.push(target.get());
        }
    }

    /// The one "nothing was signalled" check. The real tests and the control
    /// tests below run this same code.
    fn assert_nothing_signalled(rec: &Recorder, context: &str) {
        assert!(
            rec.0.is_empty(),
            "{context}: nothing was signalled: {:?}",
            rec.0
        );
    }

    /// A reader that must never be asked.
    struct Untouchable;

    impl TreeReader for Untouchable {
        fn children(&mut self, pid: u32) -> Result<Vec<u32>, ReaderError> {
            panic!("the tree was read (children of {pid}) although nothing may be read");
        }
        fn footprint(&mut self, pid: u32) -> Result<Option<u64>, ReaderError> {
            panic!("the tree was read (footprint of {pid}) although nothing may be read");
        }
    }

    const OVERSIZED: u32 = i32::MAX as u32 + 1;

    /// Fake pids for the stub reader; no real process is touched.
    const ROOT: u32 = 4242;
    const KID: u32 = 4343;

    #[test]
    fn signal_target_accepts_only_2_through_i32_max() {
        for pid in [0, 1, OVERSIZED, u32::MAX] {
            assert_eq!(signal_target(pid), None, "pid {pid} is no target");
        }
        assert_eq!(signal_target(2).map(SignalTarget::get), Some(2));
        assert_eq!(
            signal_target(i32::MAX as u32).map(SignalTarget::get),
            Some(i32::MAX)
        );
    }

    #[test]
    fn kill_all_refuses_the_whole_batch_beside_0() {
        let mut rec = Recorder::default();
        let refused = kill_all(&mut rec, &[ROOT, 0, KID]);
        assert_eq!(refused, Err(BadTargets(vec![0])));
        assert_nothing_signalled(&rec, "beside 0");
    }

    #[test]
    fn kill_all_refuses_the_whole_batch_beside_an_oversized_pid() {
        let mut rec = Recorder::default();
        let refused = kill_all(&mut rec, &[ROOT, OVERSIZED]).expect_err("the batch is refused");
        assert_eq!(refused, BadTargets(vec![OVERSIZED]));
        assert!(
            refused.to_string().contains(&OVERSIZED.to_string()),
            "the error names the bad number: {refused}"
        );
        assert_nothing_signalled(&rec, "beside an oversized pid");
    }

    #[test]
    fn kill_all_signals_exactly_the_counted_good_pids() {
        let mut rec = Recorder::default();
        kill_all(&mut rec, &[ROOT, KID, 2]).expect("a good batch is signalled");
        assert_eq!(rec.0, vec![4242, 4343, 2]);
    }

    /// CONTROL ONLY. A deliberately wrong operand policy: a plain cast with a
    /// `-1` fallback, which lets 0, 1 and -1 through. Pure arithmetic.
    fn naive_operand(pid: u32) -> libc::pid_t {
        libc::pid_t::try_from(pid).unwrap_or(-1)
    }

    /// CONTROL ONLY. Hands each naive operand to the recorder, which stores
    /// the number in its Vec. It takes a `Recorder`, not a `Signaller`, so no
    /// real signaller can ever receive these values.
    fn naive_record_all(rec: &mut Recorder, counted: &[u32]) {
        for &pid in counted {
            rec.kill(SignalTarget(naive_operand(pid)));
        }
    }

    /// The control shows the "nothing was signalled" check can fail: with the
    /// naive policy the recorder holds the operand, so the same check panics.
    fn control_with(pid: u32, recorded: libc::pid_t) {
        let mut rec = Recorder::default();
        naive_record_all(&mut rec, &[pid]);
        assert_eq!(
            rec.0,
            vec![recorded],
            "the naive policy passed pid {pid} on"
        );
        assert_nothing_signalled(&rec, &format!("control, pid {pid}"));
    }

    #[test]
    #[should_panic(expected = "nothing was signalled")]
    fn control_the_check_fails_when_an_oversized_pid_becomes_minus_1() {
        control_with(OVERSIZED, -1);
    }

    #[test]
    #[should_panic(expected = "nothing was signalled")]
    fn control_the_check_fails_when_pid_0_passes_through() {
        control_with(0, 0);
    }

    #[test]
    #[should_panic(expected = "nothing was signalled")]
    fn control_the_check_fails_when_pid_1_passes_through() {
        control_with(1, 1);
    }

    fn tree_with_member(member: u32) -> Stub {
        Stub {
            footprints: HashMap::from([(ROOT, Ok(Some(10))), (member, Ok(Some(10)))]),
            children: HashMap::from([(ROOT, Ok(vec![member]))]),
        }
    }

    #[test]
    fn a_cap_crossing_with_a_bad_member_stops_the_run_and_signals_nothing() {
        for bad in [0, 1, OVERSIZED] {
            let mut rec = Recorder::default();
            let decided = step(&mut tree_with_member(bad), &mut rec, ROOT, 5);
            match decided {
                Step::Stop(why) => assert!(
                    why.contains("NOT killed") && why.contains(&bad.to_string()),
                    "the stop names the refused kill and pid {bad}: {why}"
                ),
                other => panic!("member {bad}: a refused kill must stop the run, got {other:?}"),
            }
            assert_nothing_signalled(&rec, &format!("member {bad}"));
        }
    }

    #[test]
    fn a_cap_crossing_with_good_members_kills_every_counted_pid() {
        let mut rec = Recorder::default();
        let decided = step(&mut tree_with_member(KID), &mut rec, ROOT, 5);
        assert_eq!(decided, Step::Killed(20));
        assert_eq!(rec.0, vec![4242, 4343]);
    }

    #[test]
    fn the_sentinel_refuses_a_bad_parent_or_root_before_any_read_wait_or_signal() {
        for (parent, root) in [
            (ROOT, 0),
            (ROOT, 1),
            (ROOT, OVERSIZED),
            (OVERSIZED, ROOT),
            (0, ROOT),
        ] {
            let mut rec = Recorder::default();
            let refused = sentinel(
                parent,
                root,
                &mut Untouchable,
                &mut rec,
                &mut |_: SignalTarget| {
                    panic!("waited for the watchdog although parent {parent} or root {root} is bad")
                },
            )
            .expect_err("a bad pid is refused");
            assert!(
                refused.contains("refused") && refused.contains("nothing was signalled"),
                "parent {parent}, root {root}: {refused}"
            );
            assert_nothing_signalled(&rec, &format!("parent {parent}, root {root}"));
        }
    }

    #[test]
    fn the_sentinel_signals_nothing_when_the_walk_fails_at_once() {
        let mut reader = Stub {
            footprints: HashMap::from([(
                ROOT,
                Err(ReaderError {
                    what: "proc_pid_rusage refused",
                    errno: 1,
                }),
            )]),
            children: HashMap::new(),
        };
        let mut rec = Recorder::default();
        let refused = sentinel(KID, ROOT, &mut reader, &mut rec, &mut |_: SignalTarget| {})
            .expect_err("a failed walk kills nothing");
        assert!(refused.contains("NOT killed"), "{refused}");
        assert_nothing_signalled(&rec, "the walk failed at once");
    }

    #[test]
    fn the_sentinel_signals_nothing_when_the_walk_fails_part_way() {
        // The root and its child are counted before the child's listing fails.
        let mut reader = Stub {
            footprints: HashMap::new(),
            children: HashMap::from([(ROOT, Ok(vec![KID])), (KID, Err(cannot_list(KID)))]),
        };
        let mut rec = Recorder::default();
        let refused = sentinel(2, ROOT, &mut reader, &mut rec, &mut |_: SignalTarget| {})
            .expect_err("a part-way walk kills nothing");
        assert!(refused.contains("NOT killed"), "{refused}");
        assert_nothing_signalled(&rec, "the walk failed part way");
    }

    #[test]
    fn the_sentinel_kills_the_counted_tree_once_the_watchdog_is_gone() {
        let mut waited = None;
        let mut rec = Recorder::default();
        sentinel(
            7,
            ROOT,
            &mut tree_with_member(KID),
            &mut rec,
            &mut |parent: SignalTarget| waited = Some(parent.get()),
        )
        .expect("a whole walk is killed");
        assert_eq!(waited, Some(7), "it waited on the named watchdog");
        assert_eq!(rec.0, vec![4242, 4343]);
    }
}
