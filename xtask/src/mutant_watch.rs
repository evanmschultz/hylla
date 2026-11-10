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
    /// A reading failed; the run stopped and named it.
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

fn kill_all(counted: &[u32]) {
    for &pid in counted {
        // A pid that already exited stays dead; every other counted pid dies.
        // SAFETY: `kill` is a plain syscall over a live pid value.
        unsafe { libc::kill(c_int_of(pid).unwrap_or(-1), libc::SIGKILL) };
    }
}

/// Watch `child`'s descendant tree against `cap`, sampling every
/// `SAMPLE_INTERVAL`. The returned outcome is the caller's exit code and
/// report; a `Reader` outcome means the run stopped and named it.
pub fn watch(child: &mut Child, reader: &mut dyn TreeReader, cap: u64) -> Watched {
    let root = child.id();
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
        match sample(reader, root) {
            Ok((total, counted)) => {
                peak = peak.max(total);
                if total > cap {
                    // The line follows the kill, so a reader that sees it
                    // knows every counted pid has already been signalled.
                    kill_all(&counted);
                    eprintln!("{MARKER} {CAP_LINE} (peak {total} bytes, cap {cap} bytes)");
                    let _ = child.wait();
                    report_peak(peak, cap);
                    return Watched::Cap(peak);
                }
            }
            Err(e) => return stop_on_failure(child, e.to_string()),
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

pub fn run_sentinel(parent: u32, root: u32) {
    let parent_c = c_int_of(parent).unwrap_or(-1);
    loop {
        std::thread::sleep(SAMPLE_INTERVAL);
        // A dead watchdog orphans this sentinel to launchd, which changes its
        // parent pid — the one liveness check that a zombie cannot fool (a
        // SIGKILLed parent lingers as a zombie until reaped, and `kill(pid, 0)`
        // still succeeds on it).
        if unsafe { libc::getppid() } != parent_c {
            let mut reader = RealReader;
            match sample(&mut reader, root) {
                Ok((_, counted)) => {
                    kill_all(&counted);
                    eprintln!(
                        "{MARKER} sentinel: the watchdog died; the watched tree rooted at {root} was killed"
                    );
                }
                Err(e) => {
                    // The walk failed, but a plain kill of the root still
                    // contains the direct child.
                    eprintln!(
                        "{MARKER} sentinel: the watchdog died and the tree walk failed ({e}); the root was killed outright"
                    );
                    unsafe { libc::kill(c_int_of(root).unwrap_or(-1), libc::SIGKILL) };
                }
            }
            return;
        }
    }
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
        // SAFETY: a plain liveness probe.
        unsafe { libc::kill(c_int_of(pid).unwrap_or(-1), 0) == 0 }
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
        kill_all(&doomed);
        let _ = sh.kill();
        let _ = sh.wait();
        let (total, counted) = walked.expect("the walk succeeds");
        assert!(counted.contains(&sh.id()), "the walk includes the root pid");
        assert_eq!(
            counted.len(),
            2,
            "the walk reaches the shell's child sleep: {counted:?}"
        );
        assert!(total > 0, "the footprint sum is read, not assumed: {total}");
    }
}
