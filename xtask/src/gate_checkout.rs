//! Whether this checkout is the gate's own, and what its test runners take for it.
//!
//! The gate takes the whole machine; every other run is capped by config, so a run beside the
//! gate leaves it the rest. The one mark is an untracked file, `.hylla/gate-checkout`, made by
//! hand in the gate's fixed checkout. Without it, every nextest and vitest run xtask starts keeps
//! its config's cap, so a builder who runs the gate recipe in its own worktree stays capped.
//! Every call site asks here, so no call site decides alone. While its end-to-end job runs, the
//! gate also holds a file beside its build folder ([`e2e_running`]) so other sessions wait.

use std::ffi::OsStr;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail};
use xtask::heavy_queue::config::DEFAULT_GATE_MARKER_LIMIT_SECS;
use xtask::heavy_queue::operator_job::{HELD_LIMIT_SECS_MAX, JOB_MARKER_ENV, MAX_SECS_MAX};

/// The marker file, relative to the workspace root. `.gitignore` ignores `/.hylla/*`.
pub const MARKER: &str = ".hylla/gate-checkout";

/// The checkout's own cargo build config, relative to the workspace root: the worktrunk hook
/// writes its `[build] target-dir` there, and `.cargo/config.toml` includes it.
const CARGO_BUILD_CONFIG: &str = ".hylla/cargo-build.toml";

/// The file the gate holds beside its build folder while its end-to-end job runs. Other sessions
/// start no heavy run while it exists.
pub const E2E_RUNNING_FILE: &str = "gate-e2e-running";

/// The nextest profile that runs on the whole machine. Each nextest config xtask runs declares
/// it (`.config/nextest.toml`, and the Tauri crates' own); `default` there is capped.
pub const NEXTEST_PROFILE: &str = "gate";

/// The environment variable every vitest config reads for its worker cap (default 4). It is the
/// one knob: vitest gives each project its own config's `maxWorkers` ahead of a `--maxWorkers`
/// flag, so a flag reaches only the root and never a project.
pub const VITEST_WORKERS_ENV: &str = "XTASK_VITEST_WORKERS";

/// The [`VITEST_WORKERS_ENV`] value that takes every core; vitest reads a share as a count.
pub const VITEST_EVERY_CORE: &str = "100%";

const NEXTEST_GATE_ARGS: [&str; 2] = ["--profile", NEXTEST_PROFILE];

/// Whether `root` is the gate's checkout: the marker is a file there.
pub fn is_gate(root: &Path) -> bool {
    root.join(MARKER).is_file()
}

/// The arguments a `cargo nextest run` in `root` takes for its profile: `--profile gate` in the
/// gate's checkout, none elsewhere (the capped `default`).
pub fn nextest_profile(root: &Path) -> &'static [&'static str] {
    if is_gate(root) {
        &NEXTEST_GATE_ARGS
    } else {
        &[]
    }
}

/// The same choice as an environment variable, for a nextest run another tool starts
/// (`cargo llvm-cov ... nextest`), where a `--profile` would be that tool's own cargo profile.
pub fn nextest_profile_env(root: &Path) -> Option<(&'static str, &'static str)> {
    is_gate(root).then_some(("NEXTEST_PROFILE", NEXTEST_PROFILE))
}

/// The environment pair a vitest run in `root` takes for its workers: every core in the gate's
/// checkout, none elsewhere (the config's cap, or the caller's own [`VITEST_WORKERS_ENV`]).
pub fn vitest_workers_env(root: &Path) -> Option<(&'static str, &'static str)> {
    is_gate(root).then_some((VITEST_WORKERS_ENV, VITEST_EVERY_CORE))
}

/// The cargo target dir of the checkout at `root`, as cargo picks it: `env` (the caller's
/// `CARGO_TARGET_DIR`) when set, else the `[build] target-dir` of the checkout's
/// [`CARGO_BUILD_CONFIG`], read against `root` when relative. `None` when neither names one: the
/// fallback `target/` is no build folder of the machine's.
pub fn target_dir(root: &Path, env: Option<&OsStr>) -> Option<PathBuf> {
    if let Some(dir) = env.filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    configured_target(root).map(|dir| root.join(dir))
}

fn configured_target(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(root.join(CARGO_BUILD_CONFIG)).ok()?;
    let config: toml::Table = text.parse().ok()?;
    Some(config.get("build")?.get("target-dir")?.as_str()?.to_owned())
}

pub fn gate_target(root: &Path) -> Option<PathBuf> {
    configured_target(root)
        .filter(|dir| !dir.trim().is_empty())
        .map(|dir| root.join(dir))
}

/// The marker path the run service gave this job in [`JOB_MARKER_ENV`]: the file the service
/// watches. A job started by hand, outside the service, has none.
pub fn job_marker() -> Option<PathBuf> {
    std::env::var_os(JOB_MARKER_ENV)
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
}

/// The lock file beside the gate's build folder that one whole run holds: `ci-job all`,
/// `ci-job changed`, `ci-job release-check`, `ci-job nightly`, or a job of
/// `ci_job::CHECKOUT_JOBS` run by name. Each starts and closes test
/// apps with the same ids or builds in the same folders, so only one runs in the gate's checkout.
/// The file holds its holder's name and stays when the holder ends; only its lock counts.
pub const CHECKOUT_RUN_LOCK: &str = "gate-checkout-run.lock";

/// How long a run waits for another to free the gate's checkout before it fails, naming the
/// holder: half an hour. A holder can run for hours, and a waiting run keeps its own run-service
/// slot while it waits, so past this it ends and asks to be sent again when the holder's run ends.
pub const CHECKOUT_WAIT: Duration = Duration::from_secs(1_800);

/// How long a waiting run sleeps between two tries at the checkout's lock.
const CHECKOUT_RETRY: Duration = Duration::from_secs(5);

/// The gate's checkout, held for one run. Dropping it frees the checkout, on pass and on failure
/// alike, and a killed holder frees it with its process.
#[must_use = "the checkout is held only while the guard lives"]
pub struct CheckoutHeld {
    _file: std::fs::File,
}

/// Holds the gate's checkout at `root` for the run `what`, waiting up to [`CHECKOUT_WAIT`] while
/// another run holds it. Any other checkout holds nothing and returns `Ok(None)`. A gate's
/// checkout with no build folder is an error: its lock has no home.
pub fn hold_checkout(root: &Path, what: &str) -> Result<Option<CheckoutHeld>> {
    if !is_gate(root) {
        return Ok(None);
    }
    let Some(dir) = gate_target(root)
        .as_deref()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
    else {
        bail!(
            "the gate's checkout {} names no build folder in {CARGO_BUILD_CONFIG}, so `{what}` \
             has no lock beside it to hold",
            root.display()
        );
    };
    hold_at(&dir.join(CHECKOUT_RUN_LOCK), what, CHECKOUT_WAIT).map(Some)
}

/// Takes the lock at `path` for `what`, trying again while another holder keeps it, up to `wait`.
/// It says once whom it waits for, and its error names the holder.
fn hold_at(path: &Path, what: &str, wait: Duration) -> Result<CheckoutHeld> {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(path)
        .with_context(|| format!("opening the gate checkout's lock {}", path.display()))?;
    let started = std::time::Instant::now();
    let mut said = false;
    loop {
        match file.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) => {
                let holder = std::fs::read_to_string(path).unwrap_or_default();
                let holder = holder.trim();
                let waited = started.elapsed();
                if waited >= wait {
                    bail!(
                        "`{what}` waited {}s for the gate's checkout, and `{holder}` still holds \
                         it ({}); send the run again when that run ends",
                        wait.as_secs(),
                        path.display()
                    );
                }
                if !said {
                    println!(
                        "{what}: waiting for the gate's checkout, which `{holder}` holds ({})",
                        path.display()
                    );
                    said = true;
                }
                std::thread::sleep(CHECKOUT_RETRY.min(wait - waited));
            }
            Err(std::fs::TryLockError::Error(e)) => {
                return Err(e)
                    .with_context(|| format!("locking the gate checkout's {}", path.display()));
            }
        }
    }
    file.set_len(0)?;
    write!(file, "{what} (process {})", std::process::id())?;
    Ok(CheckoutHeld { _file: file })
}

/// The gate's mark that its end-to-end job runs: the file [`E2E_RUNNING_FILE`], holding its
/// owner line, beside the gate's build folder. Dropping it removes the file, on
/// pass and on failure alike, while the file still holds that line.
#[must_use = "the mark lasts only while the guard lives"]
pub struct E2eRunning {
    path: PathBuf,
    owner: String,
}

impl Drop for E2eRunning {
    fn drop(&mut self) {
        if let Some(loud) = remove_own_mark(&self.path, &self.owner, LOCK_WAIT) {
            eprintln!("{loud}");
        }
    }
}

/// Removes the mark at `path` only while it still holds `owner`: a mark another job wrote since
/// is that job's to remove. The mark's lock, waited for up to `wait`, is held across the read and
/// the removal, so no job writes its mark between them.
fn remove_own_mark(path: &Path, owner: &str, wait: Duration) -> Option<String> {
    let _lock = match lock_mark(path, wait) {
        Ok(lock) => lock,
        Err(e) => {
            return match std::fs::symlink_metadata(path) {
                Err(gone) if gone.kind() == std::io::ErrorKind::NotFound => None,
                _ => Some(unremoved(
                    path,
                    &std::io::Error::other(format!(
                        "its lock {} could not be taken: {e}",
                        lock_path(path).display()
                    )),
                )),
            };
        }
    };
    match std::fs::read_to_string(path) {
        Ok(text) if text == owner => remove_mark(path),
        Ok(_) => None,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => Some(unremoved(path, &e)),
    }
}

/// How many marks and new mark files this process has made, so each owner line and each new
/// file is its own.
static MARKS_WRITTEN: AtomicU64 = AtomicU64::new(0);

/// The field of an owner line that holds the owner's start time.
const START_FIELD: &str = "start=";

/// Who a mark names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Owner {
    pid: i32,
    /// The owner's start time in microseconds since the epoch, as the process table gives it.
    /// `None` for a mark in the older form, a pid and a token only, which a job of an earlier
    /// build writes: such a mark is judged by its pid alone, so a round that build started still
    /// holds its mark.
    start: Option<u64>,
}

/// A new mark's content: this process's id, its start time, then a token no other mark of this
/// process has. The start time keeps a later process that reuses the id apart. Where no process
/// table can be read (only macOS has a reader), the line holds no start time.
fn owner_line() -> Result<String> {
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let n = MARKS_WRITTEN.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    Ok(match own_start_time()? {
        Some(start) => format!("{pid} {START_FIELD}{start} {nanos}-{n}\n"),
        None => format!("{pid} {nanos}-{n}\n"),
    })
}

/// The owner a mark's content names: its first field, a valid process id, and its start time when
/// the second field holds one.
fn parse_owner(text: &str) -> Option<Owner> {
    let mut fields = text.split_whitespace();
    let pid = fields.next()?.parse::<i32>().ok().filter(|pid| *pid > 0)?;
    let start = fields
        .next()
        .and_then(|f| f.strip_prefix(START_FIELD))
        .and_then(|s| s.parse::<u64>().ok());
    Some(Owner { pid, start })
}

/// This process's start time, as a mark names its owner.
#[cfg(target_os = "macos")]
fn own_start_time() -> Result<Option<u64>> {
    let pid = i32::try_from(std::process::id()).context("this process's id is out of range")?;
    match start_time(pid) {
        Ok(Some(start)) => Ok(Some(start)),
        Ok(None) => bail!(
            "the process table has no entry for this process {pid}, so the gate e2e mark cannot \
             name its owner, so the e2e job does not start"
        ),
        Err(errno) => bail!(
            "could not read the start time of this process {pid} (errno {errno}), so the gate e2e \
             mark cannot name its owner, so the e2e job does not start"
        ),
    }
}

/// No process table reader here, so a mark names its owner by pid alone.
#[cfg(not(target_os = "macos"))]
fn own_start_time() -> Result<Option<u64>> {
    Ok(None)
}

/// The start time of process `pid` from `hylla_harness`'s process probe: `Ok(None)` when no
/// process has that pid, the errno of a read that failed otherwise.
#[cfg(target_os = "macos")]
fn start_time(pid: i32) -> std::result::Result<Option<u64>, i32> {
    match hylla_harness::proc_probe::read_proc_info(pid) {
        Ok(info) => Ok(Some(info.start)),
        Err(libc::ESRCH) => Ok(None),
        Err(errno) => Err(errno),
    }
}

/// Whether the owner a mark names still runs, as far as this process can tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Liveness {
    Alive,
    Dead,
    /// The owner's start time could not be read (the errno), so the owner may still run, or a
    /// later process may reuse its pid.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    StartUnread(i32),
}

/// How a mark's owner is judged: [`owner_liveness`] outside tests.
type Judge = fn(Owner) -> Liveness;

/// Whether the owner a mark names still runs. A mark with a start time counts only a process with
/// that pid and that start time, so a reused pid owns nothing. A mark in the older form is judged
/// by its pid alone, where any doubt counts as alive ([`pid_alive`]), so it keeps the bound of
/// [`MARK_LAPSED_AFTER`]; only a job of an earlier build writes that form.
fn owner_liveness(owner: Owner) -> Liveness {
    match owner.start {
        Some(start) => started_at(owner.pid, start),
        None => by_pid(owner.pid),
    }
}

/// Whether process `pid` exists and started at `start`.
#[cfg(target_os = "macos")]
fn started_at(pid: i32, start: u64) -> Liveness {
    by_start(start, start_time(pid))
}

/// The [`Liveness`] of an owner that started at `start`, from `read`, the process table's answer
/// for its pid: a failed read is doubt, never a live owner.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn by_start(start: u64, read: std::result::Result<Option<u64>, i32>) -> Liveness {
    match read {
        Ok(Some(now)) if now == start => Liveness::Alive,
        Ok(_) => Liveness::Dead,
        Err(errno) => Liveness::StartUnread(errno),
    }
}

/// With no process table reader, by pid alone.
#[cfg(not(target_os = "macos"))]
fn started_at(pid: i32, _start: u64) -> Liveness {
    by_pid(pid)
}

/// [`pid_alive`] as a [`Liveness`].
fn by_pid(pid: i32) -> Liveness {
    if pid_alive(pid) {
        Liveness::Alive
    } else {
        Liveness::Dead
    }
}

/// Whether process `pid` exists. Any answer but "no such process" counts as alive, so doubt
/// keeps another job's mark.
#[cfg(target_os = "macos")]
fn pid_alive(pid: i32) -> bool {
    // SAFETY: signal 0 sends nothing; `kill` only checks that the process exists.
    if unsafe { libc::kill(pid, 0) } == 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

/// Whether process `pid` exists, by its `/proc` entry.
#[cfg(not(target_os = "macos"))]
fn pid_alive(pid: i32) -> bool {
    Path::new("/proc").join(pid.to_string()).exists()
}

/// Refuses a mark at `mark` that is not `declared`, the file the run service watches, when the
/// service named one. Each path is compared with its folder resolved, so a linked volume path
/// reads as the same file; neither file needs to exist.
fn check_declared(mark: &Path, declared: Option<&Path>) -> Result<()> {
    let Some(declared) = declared else {
        return Ok(());
    };
    if resolved(mark) == resolved(declared) {
        return Ok(());
    }
    bail!(
        "the gate's e2e mark {} is not the marker the run service watches, {} (from \
         {JOB_MARKER_ENV}), so admission would stay open while the job runs, so the e2e job does \
         not start; make the job's `marker` in the service's config the file beside the gate's \
         build folder",
        mark.display(),
        declared.display()
    )
}

/// `path` with its folder resolved through any links, or as it is when that folder cannot be.
fn resolved(path: &Path) -> PathBuf {
    match (path.parent(), path.file_name()) {
        (Some(dir), Some(name)) => {
            std::fs::canonicalize(dir).map_or_else(|_| path.to_path_buf(), |dir| dir.join(name))
        }
        _ => path.to_path_buf(),
    }
}

/// The lock file beside the mark at `path`. Every writer and remover of the mark holds it across
/// its check and its change, so two e2e jobs never both judge the mark free. The empty file stays:
/// removed, a job still waiting would lock a file the next job no longer opens. The lock binds only
/// builds that take it: a job of a branch built before the lock writes and removes its mark
/// without it, so the lock does not keep such a job and this one apart.
fn lock_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".lock");
    path.with_file_name(name)
}

/// The longest a job waits for the mark's lock. A holder keeps it only across one check and one
/// change, so a longer wait means the holder is stuck.
const LOCK_WAIT: Duration = Duration::from_secs(30);

/// How long a job waits between two tries at the mark's lock.
const LOCK_RETRY: Duration = Duration::from_millis(10);

/// Opens the lock file of the mark at `path` and takes its exclusive advisory lock, which lasts
/// while the returned file stays open. A lock another holder keeps longer than `wait` is an
/// error, so a stuck holder never stops this job for good.
fn lock_mark(path: &Path, wait: Duration) -> std::io::Result<std::fs::File> {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(lock_path(path))?;
    let started = std::time::Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(std::fs::TryLockError::WouldBlock) if started.elapsed() < wait => {
                std::thread::sleep(LOCK_RETRY);
            }
            Err(std::fs::TryLockError::WouldBlock) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!("another holder kept it longer than {}s", wait.as_secs()),
                ));
            }
            Err(std::fs::TryLockError::Error(e)) => return Err(e),
        }
    }
}

/// A new file name beside the mark at `path` that no other write uses: this process's id, its
/// start time where it can be read, the clock's nanoseconds and this process's own count. The
/// start time and the clock keep a later process that reuses the id apart from a writer that was
/// killed before its rename and left its file.
fn new_mark_path(path: &Path) -> PathBuf {
    let n = MARKS_WRITTEN.fetch_add(1, Ordering::Relaxed);
    let start = own_start_time().ok().flatten().unwrap_or(0);
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let mut name = std::ffi::OsString::from(".");
    name.push(path.file_name().unwrap_or_default());
    name.push(format!(".{}-{start}-{nanos}-{n}.new", std::process::id()));
    path.with_file_name(name)
}

/// Creates the new mark file `new`. A file already there has this write's own name, so it is a
/// leftover of no live write: it is removed and the file is made once more.
fn create_new_mark(new: &Path) -> std::io::Result<std::fs::File> {
    let open = || {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(new)
    };
    match open() {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            std::fs::remove_file(new)?;
            open()
        }
        made => made,
    }
}

/// Removes the new mark files beside the mark at `path` that a writer killed before its rename
/// left. The caller holds the mark's lock, and every writer of a name in the form
/// [`new_mark_path`] gives holds it across its write, so each such file is a leftover. A name in
/// the older form, a pid and a count, is a job's of an earlier build, which writes without the
/// lock: it goes only once it is older than [`LOCK_WAIT`] by `clock`. A failure is said loudly.
fn sweep_new_marks(path: &Path, clock: &MarkClock) {
    let (Some(dir), Some(mark)) = (path.parent(), path.file_name().and_then(OsStr::to_str)) else {
        return;
    };
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            eprintln!(
                "error: could not list {} for left gate e2e mark files: {e}",
                dir.display()
            );
            return;
        }
    };
    let prefix = format!(".{mark}.");
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(token) = name
            .to_str()
            .and_then(|n| n.strip_prefix(prefix.as_str()))
            .and_then(|n| n.strip_suffix(".new"))
        else {
            continue;
        };
        let fields: Vec<&str> = token.split('-').collect();
        if !fields
            .iter()
            .all(|f| !f.is_empty() && f.bytes().all(|b| b.is_ascii_digit()))
        {
            continue;
        }
        let file = entry.path();
        let leftover = match fields.len() {
            4 => true,
            2 => mark_age(&file, clock).is_some_and(|age| age > LOCK_WAIT),
            _ => false,
        };
        if leftover
            && let Err(e) = std::fs::remove_file(&file)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!(
                "error: could not remove the left gate e2e mark file {}: {e}; remove it by hand",
                file.display()
            );
        }
    }
}

/// Writes `owner` to a new file beside the mark at `path`, then renames that file over the mark,
/// so the mark is never absent while it is replaced and never holds part of a line.
fn put_in_place(path: &Path, owner: &str, refuse: &str) -> Result<()> {
    put_in_place_as(path, &new_mark_path(path), owner, refuse)
}

/// [`put_in_place`] through the new file `new`. The new file is removed again when either step
/// fails.
fn put_in_place_as(path: &Path, new: &Path, owner: &str, refuse: &str) -> Result<()> {
    let placed = create_new_mark(new)
        .and_then(|mut f| f.write_all(owner.as_bytes()))
        .with_context(|| {
            format!(
                "could not write the gate e2e mark {} as {}, {refuse}",
                path.display(),
                new.display()
            )
        })
        .and_then(|()| {
            std::fs::rename(new, path).with_context(|| {
                format!(
                    "could not put the gate e2e mark {} in place of any old gate e2e mark there, \
                     {refuse}",
                    path.display()
                )
            })
        });
    if placed.is_err()
        && let Err(e) = std::fs::remove_file(new)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        eprintln!(
            "error: could not remove the unused gate e2e mark file {}: {e}; remove it by hand",
            new.display()
        );
    }
    placed
}

/// Removes the mark at `path`. A mark already gone holds nothing, so only another failure gives
/// the loud text to print.
fn remove_mark(path: &Path) -> Option<String> {
    match std::fs::remove_file(path) {
        Ok(()) => None,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => Some(unremoved(path, &e)),
    }
}

/// The loud text for a mark the job could not remove at its end.
fn unremoved(path: &Path, e: &std::io::Error) -> String {
    format!(
        "error: could not remove the gate's e2e mark {}: {e}. The run service holds every \
         session's runs until the mark passes its time limit by its modified time; remove the \
         file by hand to free them sooner.",
        path.display()
    )
}

/// How far from now a fresh mark's modified time may read back.
const FRESH_WITHIN: Duration = Duration::from_secs(5);

/// The age by modified time past which the run service holds nothing on a mark under any config:
/// the longest job limit plus the longest kept hold. A mark this old is replaced even when the pid
/// it names is alive, since that pid may be reused.
const MARK_LAPSED_AFTER: Duration = Duration::from_secs(MAX_SECS_MAX + HELD_LIMIT_SECS_MAX);

/// The age by modified time past which a mark whose owner's start time cannot be read holds
/// nothing. Such an owner may be a later process that reuses the pid, so the mark holds only as
/// long as the run service holds a gate marker by default: a gate round of up to three hours, plus
/// one hour. This is the default limit, not the one the service's config gives
/// (`Config::gate_marker_limit_secs`): this job does not read that config. Under a config whose
/// gate job runs longer, a mark whose owner's start time cannot be read stops holding at this
/// default, and a second e2e job may then take it from a live round.
const START_UNREAD_LAPSED_AFTER: Duration = Duration::from_secs(DEFAULT_GATE_MARKER_LIMIT_SECS);

const _: () = assert!(START_UNREAD_LAPSED_AFTER.as_secs() < MARK_LAPSED_AFTER.as_secs());

/// The clock and the file time the read-back of a fresh mark compares.
struct MarkClock {
    now: fn() -> SystemTime,
    /// The modified time of the file at a path, not following a symbolic link.
    modified: fn(&Path) -> std::io::Result<SystemTime>,
}

/// The system's wall clock and the file's own modified time.
const SYSTEM_CLOCK: MarkClock = MarkClock {
    now: SystemTime::now,
    modified: modified_of,
};

/// The modified time of the file at `path`, not following a symbolic link.
fn modified_of(path: &Path) -> std::io::Result<SystemTime> {
    std::fs::symlink_metadata(path)?.modified()
}

/// Writes the gate's e2e mark for the checkout at `root` with build folder `target_dir`, in the
/// folder that holds that build folder. Only the gate's checkout ([`is_gate`]) writes one;
/// elsewhere, with no `declared` marker, this touches nothing and returns `Ok(None)`. The run
/// service lets an old mark lapse by its modified time, so the job runs only under a fresh one: an
/// error, and the job must not start, when `declared` (the service's marker, [`job_marker`]) is
/// named but no mark can be written (not the gate's checkout), the gate names no build folder,
/// the mark is not `declared` when that is named, or the mark cannot be made fresh.
pub fn e2e_running(
    root: &Path,
    target_dir: Option<&Path>,
    declared: Option<&Path>,
) -> Result<Option<E2eRunning>> {
    if !is_gate(root) {
        let Some(declared) = declared else {
            return Ok(None);
        };
        bail!(
            "the run service declared the marker {} ({JOB_MARKER_ENV}) for this e2e job, but {} \
             is not the gate's checkout (it has no {MARKER}), so the job writes no mark and \
             admission would stay open while it runs, so the e2e job does not start; run the job \
             in the gate's checkout, or take `marker` off the job in the service's config",
            declared.display(),
            root.display()
        );
    }
    let Some(path) = target_dir
        .and_then(Path::parent)
        .map(|d| d.join(E2E_RUNNING_FILE))
    else {
        let declared = declared.map_or_else(String::new, |d| {
            format!(
                " while the run service declared the marker {} ({JOB_MARKER_ENV})",
                d.display()
            )
        });
        bail!(
            "the gate's checkout {} names no build folder in {CARGO_BUILD_CONFIG} ([build] target-dir must be \
             nonblank), so its e2e mark has no home{declared}, \
             so the e2e job does not start",
            root.display()
        );
    };
    check_declared(&path, declared)?;
    let owner = owner_line()?;
    write_fresh(&path, &SYSTEM_CLOCK, &owner)?;
    Ok(Some(E2eRunning { path, owner }))
}

/// The age of the file at `path` by its modified time and `clock`, or `None` when that time
/// cannot be read. A modified time ahead of now reads as age zero, so a hold ends by the skew plus
/// its limit.
fn mark_age(path: &Path, clock: &MarkClock) -> Option<Duration> {
    let modified = (clock.modified)(path).ok()?;
    Some(
        (clock.now)()
            .duration_since(modified)
            .unwrap_or(Duration::ZERO),
    )
}

/// Why the mark at `path` is another e2e job's, or `None` when this job may replace it. `me` is
/// this job's pid. A mark of another owner that `judge` finds alive holds while it is no older
/// than [`MARK_LAPSED_AFTER`], or while its age cannot be read. One whose owner's start time
/// cannot be read holds only while its age can be read and is no older than
/// [`START_UNREAD_LAPSED_AFTER`]: with neither fact readable, nothing would bound the hold.
fn held_by(path: &Path, clock: &MarkClock, me: Option<i32>, judge: Judge) -> Option<String> {
    let held = std::fs::read_to_string(path)
        .ok()
        .as_deref()
        .and_then(parse_owner)?;
    if Some(held.pid) == me {
        return None;
    }
    let age = mark_age(path, clock);
    if age.is_some_and(|age| age > MARK_LAPSED_AFTER) {
        return None;
    }
    match judge(held) {
        Liveness::Dead => None,
        Liveness::Alive => Some(format!(
            "the gate e2e mark {} names process {}, which is alive: another e2e job holds it",
            path.display(),
            held.pid
        )),
        Liveness::StartUnread(errno) => {
            let age = age.filter(|age| *age <= START_UNREAD_LAPSED_AFTER)?;
            let limit = START_UNREAD_LAPSED_AFTER.as_secs() / 60;
            let left = START_UNREAD_LAPSED_AFTER.saturating_sub(age).as_secs() / 60;
            Some(format!(
                "the gate e2e mark {} names process {}, whose start time could not be read \
                 (errno {errno}), so another e2e job may hold it: the mark holds until it is \
                 {limit} min old by its modified time, about {left} min from now",
                path.display(),
                held.pid
            ))
        }
    }
}

/// Makes the mark at `path` new with content `owner`, so its modified time is now, and reads that
/// back by `clock`. `owner` names the process the mark is for. A mark another e2e job holds
/// ([`held_by`]) is not replaced; any other is. New mark files that killed writers left are removed
/// first ([`sweep_new_marks`]). A mark this call made but could not prove fresh is
/// removed again. The mark's lock is held from the owner check to the end, so a second job
/// waits and then judges the mark this one wrote.
fn write_fresh(path: &Path, clock: &MarkClock, owner: &str) -> Result<()> {
    write_fresh_with(path, clock, owner, LOCK_WAIT, &|| {})
}

/// [`write_fresh_judged`] with the process table's [`owner_liveness`].
fn write_fresh_with(
    path: &Path,
    clock: &MarkClock,
    owner: &str,
    wait: Duration,
    between: &dyn Fn(),
) -> Result<()> {
    write_fresh_judged(path, clock, owner, wait, between, owner_liveness)
}

/// [`write_fresh`] with the lock's `wait`, `between`, called after the owner check and before
/// the mark is put in place, where a test sees what the job holds there, and `judge`, which
/// tells whether a mark's owner runs.
fn write_fresh_judged(
    path: &Path,
    clock: &MarkClock,
    owner: &str,
    wait: Duration,
    between: &dyn Fn(),
    judge: Judge,
) -> Result<()> {
    let refuse = "so the e2e job does not start";
    let _lock = lock_mark(path, wait).with_context(|| {
        format!(
            "could not take the lock {} of the gate e2e mark {}, {refuse}",
            lock_path(path).display(),
            path.display()
        )
    })?;
    let me = parse_owner(owner).map(|o| o.pid);
    if let Some(why) = held_by(path, clock, me, judge) {
        bail!("{why}, {refuse}; if no e2e job runs, remove the file by hand");
    }
    between();
    sweep_new_marks(path, clock);
    put_in_place(path, owner, refuse)?;
    let checked = (clock.modified)(path)
        .with_context(|| {
            format!(
                "could not read back the gate e2e mark {}, {refuse}",
                path.display()
            )
        })
        .and_then(|modified| {
            let now = (clock.now)();
            let off = now
                .duration_since(modified)
                .unwrap_or_else(|e| e.duration());
            if off > FRESH_WITHIN {
                bail!(
                    "the gate e2e mark {} reads back a modified time {}s from now, not within \
                     {}s, {refuse}",
                    path.display(),
                    off.as_secs(),
                    FRESH_WITHIN.as_secs()
                );
            }
            Ok(())
        });
    if checked.is_err()
        && let Some(loud) = remove_mark(path)
    {
        eprintln!("{loud}");
    }
    checked
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// One run holds the gate's checkout at a time: a nightly started during a round waits and then
    /// fails naming the round, and a round started during a nightly the same way; once the holder
    /// ends, the other takes it.
    #[test]
    fn a_nightly_and_a_round_never_hold_the_gate_checkout_together() {
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join(CHECKOUT_RUN_LOCK);
        let round = hold_at(&lock, "ci-job changed", Duration::ZERO).unwrap();
        let e = hold_at(&lock, "ci-job nightly", Duration::ZERO)
            .err()
            .expect("the nightly waits while the round runs")
            .to_string();
        assert!(e.contains("`ci-job changed (process "), "{e}");
        assert!(e.contains("send the run again when that run ends"), "{e}");
        assert_eq!(CHECKOUT_WAIT, Duration::from_secs(1_800));
        // A child another test forks keeps a copy of the lock's descriptor until it starts its
        // program, so a freed lock is taken with a short wait, not none.
        let freed = Duration::from_secs(10);
        drop(round);
        let nightly = hold_at(&lock, "ci-job nightly", freed).unwrap();
        let e = hold_at(&lock, "ci-job changed", Duration::from_millis(50))
            .err()
            .expect("the round waits while the nightly runs")
            .to_string();
        assert!(e.contains("`ci-job nightly (process "), "{e}");
        drop(nightly);
        drop(hold_at(&lock, "ci-job changed", freed).unwrap());
    }

    /// Only the gate's checkout holds a lock, beside its build folder; a gate's checkout with no
    /// build folder refuses.
    #[test]
    fn only_the_gates_checkout_is_held_beside_its_build_folder() {
        let lane = checkout(false);
        assert!(
            hold_checkout(lane.path(), "ci-job nightly")
                .unwrap()
                .is_none()
        );
        let gate = checkout(true);
        let e = hold_checkout(gate.path(), "ci-job nightly")
            .err()
            .expect("no build folder, no lock")
            .to_string();
        assert!(e.contains("names no build folder"), "{e}");
        let build = gate.path().join("volume/hylla-build-gate");
        std::fs::write(
            gate.path().join(CARGO_BUILD_CONFIG),
            format!("[build]\ntarget-dir = {:?}\n", build.display().to_string()),
        )
        .unwrap();
        std::fs::create_dir_all(&build).unwrap();
        let held = hold_checkout(gate.path(), "ci-job nightly").unwrap();
        assert!(held.is_some());
        let text =
            std::fs::read_to_string(build.parent().unwrap().join(CHECKOUT_RUN_LOCK)).unwrap();
        assert!(text.starts_with("ci-job nightly (process "), "{text}");
    }

    /// A temporary checkout, marked as the gate's when `gate`.
    pub(crate) fn checkout(gate: bool) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        if gate {
            std::fs::create_dir_all(d.path().join(".hylla")).unwrap();
            std::fs::write(d.path().join(MARKER), "").unwrap();
        }
        d
    }

    #[test]
    fn the_marker_picks_the_gate_profile_and_every_core() {
        let gate = checkout(true);
        assert!(is_gate(gate.path()));
        assert_eq!(nextest_profile(gate.path()), ["--profile", "gate"]);
        assert_eq!(
            nextest_profile_env(gate.path()),
            Some(("NEXTEST_PROFILE", "gate"))
        );
        assert_eq!(
            vitest_workers_env(gate.path()),
            Some(("XTASK_VITEST_WORKERS", "100%"))
        );
    }

    #[test]
    fn without_the_marker_every_run_keeps_its_configs_cap() {
        let lane = checkout(false);
        assert!(!is_gate(lane.path()));
        assert!(nextest_profile(lane.path()).is_empty());
        assert_eq!(nextest_profile_env(lane.path()), None);
        assert_eq!(vitest_workers_env(lane.path()), None);
    }

    /// Only a file marks the checkout: a folder of that name, or a marker in a parent, is no mark.
    #[test]
    fn only_a_marker_file_in_the_root_marks_the_gate() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(MARKER)).unwrap();
        assert!(!is_gate(d.path()));
        let parent = checkout(true);
        let child = parent.path().join("child");
        std::fs::create_dir_all(&child).unwrap();
        assert!(!is_gate(&child));
    }

    /// A temporary volume and the build folder in it; the e2e mark belongs in the volume.
    fn volume() -> (tempfile::TempDir, PathBuf) {
        let v = tempfile::tempdir().unwrap();
        let build = v.path().join("hylla-build-gate");
        std::fs::create_dir_all(&build).unwrap();
        (v, build)
    }

    #[test]
    fn the_gate_holds_its_e2e_mark_beside_its_build_folder_until_drop() {
        let gate = checkout(true);
        let (v, build) = volume();
        let mark = v.path().join(E2E_RUNNING_FILE);
        let guard = e2e_running(gate.path(), Some(&build), None)
            .unwrap()
            .expect("the gate writes its mark");
        assert_eq!(
            parse_owner(&std::fs::read_to_string(&mark).unwrap()).map(|o| o.pid),
            Some(own_pid()),
            "the mark names its owner"
        );
        drop(guard);
        assert!(!mark.exists(), "the mark is removed with the guard");
    }

    #[test]
    fn a_checkout_beside_the_gate_writes_no_e2e_mark() {
        let lane = checkout(false);
        let (v, build) = volume();
        assert!(
            e2e_running(lane.path(), Some(&build), None)
                .unwrap()
                .is_none()
        );
        assert!(!v.path().join(E2E_RUNNING_FILE).exists());
    }

    /// A gate that names no build folder has no home for its mark, so its job does not start.
    #[test]
    fn the_gate_without_a_build_folder_writes_no_e2e_mark() {
        let gate = checkout(true);
        let err = e2e_running(gate.path(), None, None)
            .err()
            .expect("no mark, no job");
        let text = format!("{err:#}");
        assert!(text.contains(&gate.path().display().to_string()), "{text}");
        assert!(text.contains("does not start"), "{text}");
        assert_eq!(
            std::fs::read_dir(gate.path()).unwrap().count(),
            1,
            "only `.hylla` is in the checkout"
        );
        assert!(!gate.path().join(".hylla").join(E2E_RUNNING_FILE).exists());
    }

    /// A mark that cannot be written fails the job before its work, and names the path.
    #[test]
    fn an_e2e_mark_that_cannot_be_written_fails_before_the_work() {
        let gate = checkout(true);
        let v = tempfile::tempdir().unwrap();
        let build = v.path().join("missing").join("hylla-build-gate");
        let err = e2e_running(gate.path(), Some(&build), None)
            .err()
            .expect("no fresh mark, no job");
        let text = format!("{err:#}");
        let mark = v.path().join("missing").join(E2E_RUNNING_FILE);
        assert!(text.contains(&mark.display().to_string()), "{text}");
        assert!(text.contains("does not start"), "{text}");
        assert!(!v.path().join("missing").exists());
    }

    /// An old mark, left by a round that died, is replaced by a fresh one before the work.
    #[test]
    fn an_old_e2e_mark_is_replaced_by_a_fresh_one() {
        let gate = checkout(true);
        let (v, build) = volume();
        let mark = v.path().join(E2E_RUNNING_FILE);
        std::fs::write(&mark, "1\n").unwrap();
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        std::fs::File::options()
            .write(true)
            .open(&mark)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let guard = e2e_running(gate.path(), Some(&build), None)
            .unwrap()
            .expect("the gate writes its mark");
        let modified = std::fs::symlink_metadata(&mark)
            .unwrap()
            .modified()
            .unwrap();
        let off = SystemTime::now()
            .duration_since(modified)
            .unwrap_or_else(|e| e.duration());
        assert!(off <= FRESH_WITHIN, "the mark is fresh: {off:?} from now");
        assert_eq!(
            parse_owner(&std::fs::read_to_string(&mark).unwrap()).map(|o| o.pid),
            Some(own_pid()),
            "the mark names its owner"
        );
        drop(guard);
        assert!(!mark.exists());
    }

    /// A mark in the way that cannot be removed fails the job and is left as it was.
    #[test]
    fn an_old_e2e_mark_that_cannot_be_removed_fails_before_the_work() {
        let gate = checkout(true);
        let (v, build) = volume();
        let mark = v.path().join(E2E_RUNNING_FILE);
        std::fs::create_dir(&mark).unwrap();
        let err = e2e_running(gate.path(), Some(&build), None)
            .err()
            .expect("no fresh mark, no job");
        let text = format!("{err:#}");
        assert!(text.contains(&mark.display().to_string()), "{text}");
        assert!(text.contains("old gate e2e mark"), "{text}");
        assert!(mark.is_dir());
    }

    /// The read-back catches a modified time that is not now, fails, and takes its mark away.
    #[test]
    fn the_read_back_catches_a_stale_modified_time() {
        let (v, _build) = volume();
        let mark = v.path().join(E2E_RUNNING_FILE);
        let stale = MarkClock {
            now: SystemTime::now,
            modified: |_| Ok(SystemTime::UNIX_EPOCH),
        };
        let text = format!(
            "{:#}",
            write_fresh(&mark, &stale, &owner_line().unwrap()).unwrap_err()
        );
        assert!(text.contains(&mark.display().to_string()), "{text}");
        assert!(text.contains("not within 5s"), "{text}");
        assert!(!mark.exists(), "an unproved mark is removed");

        let unreadable = MarkClock {
            now: SystemTime::now,
            modified: |_| Err(std::io::Error::other("no time")),
        };
        let text = format!(
            "{:#}",
            write_fresh(&mark, &unreadable, &owner_line().unwrap()).unwrap_err()
        );
        assert!(text.contains("could not read back"), "{text}");
        assert!(text.contains("no time"), "{text}");
        assert!(!mark.exists());

        write_fresh(&mark, &SYSTEM_CLOCK, &owner_line().unwrap()).unwrap();
        assert!(
            mark.is_file(),
            "the system clock reads its own fresh mark back"
        );
    }

    /// A fixed now for the limit's edges.
    fn fixed_now() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_000)
    }

    /// A modified time up to the limit away from now is fresh, in either direction; one second
    /// past it, either way, is not, and the unproved mark is taken away.
    #[test]
    fn the_read_back_holds_its_limit_in_both_directions() {
        let (v, _build) = volume();
        let mark = v.path().join(E2E_RUNNING_FILE);
        let fresh = [
            MarkClock {
                now: fixed_now,
                modified: |_| Ok(fixed_now() - Duration::from_secs(4)),
            },
            MarkClock {
                now: fixed_now,
                modified: |_| Ok(fixed_now() - Duration::from_secs(5)),
            },
            MarkClock {
                now: fixed_now,
                modified: |_| Ok(fixed_now() + Duration::from_secs(5)),
            },
        ];
        for clock in &fresh {
            write_fresh(&mark, clock, &owner_line().unwrap()).unwrap();
            assert!(mark.is_file());
        }
        let stale = [
            MarkClock {
                now: fixed_now,
                modified: |_| Ok(fixed_now() - Duration::from_secs(6)),
            },
            MarkClock {
                now: fixed_now,
                modified: |_| Ok(fixed_now() + Duration::from_secs(6)),
            },
        ];
        for clock in &stale {
            let text = format!(
                "{:#}",
                write_fresh(&mark, clock, &owner_line().unwrap()).unwrap_err()
            );
            assert!(text.contains("6s from now, not within 5s"), "{text}");
            assert!(!mark.exists(), "an unproved mark is removed");
        }
    }

    /// A mark the job cannot remove at its end is said loudly, with the limit that then bounds it.
    #[test]
    fn a_mark_that_cannot_be_removed_at_the_end_is_said_loudly() {
        let (v, _build) = volume();
        let mark = v.path().join(E2E_RUNNING_FILE);
        let text = unremoved(&mark, &std::io::Error::other("denied"));
        assert!(text.starts_with("error: "), "{text}");
        assert!(text.contains(&mark.display().to_string()), "{text}");
        assert!(text.contains("denied"), "{text}");
        assert!(text.contains("time limit"), "{text}");
        assert_eq!(
            remove_mark(&mark),
            None,
            "a mark already gone holds nothing"
        );
        std::fs::create_dir(&mark).unwrap();
        let loud = remove_mark(&mark).expect("a mark that stays is said");
        assert!(loud.starts_with("error: "), "{loud}");
        assert!(loud.contains(&mark.display().to_string()), "{loud}");
        assert!(mark.is_dir());
    }

    /// This test process's id, as a mark names it.
    fn own_pid() -> i32 {
        i32::try_from(std::process::id()).unwrap()
    }

    /// A mark the run service's marker names, directly or through a linked folder, lets the job
    /// start.
    #[cfg(unix)]
    #[test]
    fn a_declared_marker_that_is_the_mark_lets_the_e2e_job_start() {
        let gate = checkout(true);
        let (v, build) = volume();
        let mark = v.path().join(E2E_RUNNING_FILE);
        let link = tempfile::tempdir().unwrap();
        let linked = link.path().join("volume");
        std::os::unix::fs::symlink(v.path(), &linked).unwrap();
        for declared in [mark.clone(), linked.join(E2E_RUNNING_FILE)] {
            let guard = e2e_running(gate.path(), Some(&build), Some(&declared))
                .unwrap()
                .expect("the gate writes its mark");
            assert!(mark.is_file(), "{}", declared.display());
            drop(guard);
            assert!(!mark.exists());
        }
    }

    /// A mark that is not the run service's marker fails the job before its work, naming both.
    #[test]
    fn a_declared_marker_elsewhere_fails_before_the_work_and_names_both() {
        let gate = checkout(true);
        let (v, build) = volume();
        let mark = v.path().join(E2E_RUNNING_FILE);
        let declared = v.path().join("other").join(E2E_RUNNING_FILE);
        let err = e2e_running(gate.path(), Some(&build), Some(&declared))
            .err()
            .expect("another file, no job");
        let text = format!("{err:#}");
        assert!(text.contains(&mark.display().to_string()), "{text}");
        assert!(text.contains(&declared.display().to_string()), "{text}");
        assert!(text.contains(JOB_MARKER_ENV), "{text}");
        assert!(text.contains("does not start"), "{text}");
        assert!(!mark.exists(), "no mark is written");
    }

    /// A young mark another live process names is another e2e job's: it fails this job and stays.
    /// One past [`MARK_LAPSED_AFTER`], one this process names, or a dead process, or none it can
    /// read, is replaced. These marks are in the older form, with no start time, so each is
    /// judged by its pid alone, as a job of an earlier build wrote it.
    #[cfg(unix)]
    #[test]
    fn only_a_mark_another_live_process_names_is_kept() {
        let (v, _build) = volume();
        let mark = v.path().join(E2E_RUNNING_FILE);
        let parent = std::os::unix::process::parent_id();
        assert!(pid_alive(i32::try_from(parent).unwrap()));
        let live = format!("{parent} other-token\n");
        std::fs::write(&mark, &live).unwrap();
        let err = write_fresh(&mark, &SYSTEM_CLOCK, &owner_line().unwrap()).unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains(&format!("process {parent}")), "{text}");
        assert!(text.contains(&mark.display().to_string()), "{text}");
        assert!(text.contains("does not start"), "{text}");
        assert_eq!(
            std::fs::read_to_string(&mark).unwrap(),
            live,
            "the mark is kept"
        );
        assert!(text.contains("remove the file by hand"), "{text}");

        // The same live owner on a mark past every limit the service holds may be a reused pid.
        std::fs::File::options()
            .write(true)
            .open(&mark)
            .unwrap()
            .set_modified(SystemTime::now() - MARK_LAPSED_AFTER - Duration::from_secs(60))
            .unwrap();
        let owner = owner_line().unwrap();
        write_fresh(&mark, &SYSTEM_CLOCK, &owner).unwrap();
        assert_eq!(
            std::fs::read_to_string(&mark).unwrap(),
            owner,
            "a lapsed mark is replaced"
        );

        assert!(!pid_alive(i32::MAX));
        for left in [
            format!("{} other-token\n", own_pid()),
            format!("{} other-token\n", i32::MAX),
            "not a pid\n".to_string(),
            String::new(),
        ] {
            std::fs::write(&mark, &left).unwrap();
            let owner = owner_line().unwrap();
            write_fresh(&mark, &SYSTEM_CLOCK, &owner).unwrap();
            assert_eq!(std::fs::read_to_string(&mark).unwrap(), owner, "{left:?}");
        }
    }

    /// The guard removes its mark only while the mark is still its own.
    #[test]
    fn the_guard_leaves_a_mark_that_is_no_longer_its_own() {
        let gate = checkout(true);
        let (v, build) = volume();
        let mark = v.path().join(E2E_RUNNING_FILE);
        let guard = e2e_running(gate.path(), Some(&build), None)
            .unwrap()
            .expect("the gate writes its mark");
        let other = format!("{} other-token\n", own_pid());
        std::fs::write(&mark, &other).unwrap();
        drop(guard);
        assert_eq!(std::fs::read_to_string(&mark).unwrap(), other);
        assert_eq!(remove_own_mark(&mark, "not this\n", LOCK_WAIT), None);
        assert!(mark.is_file());
        assert_eq!(remove_own_mark(&mark, &other, LOCK_WAIT), None);
        assert!(!mark.exists());
        assert_eq!(
            remove_own_mark(&mark, &other, LOCK_WAIT),
            None,
            "a mark already gone holds nothing"
        );
    }

    /// Each mark this process writes has its own owner line, naming this process and, where the
    /// process table can be read, its start time. A line in the older form names a pid alone.
    #[test]
    fn each_owner_line_names_this_process_and_is_its_own() {
        let (one, two) = (owner_line().unwrap(), owner_line().unwrap());
        assert_ne!(one, two);
        assert_eq!(
            parse_owner(&one),
            Some(Owner {
                pid: own_pid(),
                start: own_start_time().unwrap(),
            })
        );
        #[cfg(target_os = "macos")]
        assert!(own_start_time().unwrap().is_some(), "{one:?}");
        assert!(one.ends_with('\n'), "{one:?}");
        assert_eq!(
            parse_owner("12 1700000000-3\n"),
            Some(Owner {
                pid: 12,
                start: None,
            })
        );
        assert_eq!(
            parse_owner("12 start=34 1700000000-3\n"),
            Some(Owner {
                pid: 12,
                start: Some(34),
            })
        );
        assert_eq!(parse_owner("0 x"), None);
        assert_eq!(parse_owner("-4 x"), None);
    }

    /// A live process's id and its start time, as an owner line names another job.
    #[cfg(target_os = "macos")]
    fn live_other() -> (i32, u64) {
        let parent = i32::try_from(std::os::unix::process::parent_id()).unwrap();
        let start = start_time(parent).unwrap().expect("the parent runs");
        (parent, start)
    }

    /// A mark that names a live pid with another start time is a dead owner's whose pid was
    /// reused: it is replaced. One that names the live pid and its own start time is kept.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_live_pid_with_another_start_time_owns_no_mark() {
        let (v, _build) = volume();
        let mark = v.path().join(E2E_RUNNING_FILE);
        let (pid, start) = live_other();
        let live = format!("{pid} {START_FIELD}{start} other-token\n");
        std::fs::write(&mark, &live).unwrap();
        let text = format!(
            "{:#}",
            write_fresh(&mark, &SYSTEM_CLOCK, &owner_line().unwrap()).unwrap_err()
        );
        assert!(text.contains(&format!("process {pid}")), "{text}");
        assert_eq!(std::fs::read_to_string(&mark).unwrap(), live, "kept");

        let reused = format!("{pid} {START_FIELD}{} other-token\n", start + 1);
        std::fs::write(&mark, &reused).unwrap();
        let owner = owner_line().unwrap();
        write_fresh(&mark, &SYSTEM_CLOCK, &owner).unwrap();
        assert_eq!(
            std::fs::read_to_string(&mark).unwrap(),
            owner,
            "a reused pid owns nothing"
        );
    }

    /// Two e2e jobs that start at the same instant: exactly one holds the mark and the other
    /// refuses, since the first is alive. Only the mark and its lock file are left beside the
    /// build folder. Which one wins is up to timing; the next test proves the lock itself.
    #[cfg(target_os = "macos")]
    #[test]
    fn two_writers_at_once_leave_one_mark_and_one_refusal() {
        let (v, _build) = volume();
        let mark = v.path().join(E2E_RUNNING_FILE);
        let (pid, start) = live_other();
        let lines = [
            owner_line().unwrap(),
            format!("{pid} {START_FIELD}{start} other-token\n"),
        ];
        let barrier = std::sync::Barrier::new(lines.len());
        let (mark_at, barrier) = (&mark, &barrier);
        let results: Vec<Result<()>> = std::thread::scope(|s| {
            let writers: Vec<_> = lines
                .iter()
                .map(|line| {
                    s.spawn(move || {
                        barrier.wait();
                        write_fresh(mark_at, &SYSTEM_CLOCK, line)
                    })
                })
                .collect();
            writers.into_iter().map(|w| w.join().unwrap()).collect()
        });
        let won: Vec<&String> = results
            .iter()
            .zip(&lines)
            .filter(|(r, _)| r.is_ok())
            .map(|(_, line)| line)
            .collect();
        assert_eq!(won.len(), 1, "{results:?}");
        assert_eq!(&std::fs::read_to_string(&mark).unwrap(), won[0]);
        let lost = results
            .iter()
            .find_map(|r| r.as_ref().err())
            .expect("one writer refuses");
        let text = format!("{lost:#}");
        assert!(text.contains("which is alive"), "{text}");
        let mut left: Vec<_> = std::fs::read_dir(v.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(
            left,
            [
                E2E_RUNNING_FILE.to_string(),
                format!("{E2E_RUNNING_FILE}.lock"),
                "hylla-build-gate".to_string(),
            ]
        );
    }

    /// The mark's lock is held from the owner check until the mark is in place, so no second job
    /// can judge the mark between them.
    #[test]
    fn the_lock_is_held_across_the_owner_check_and_the_rename() {
        let (v, _build) = volume();
        let mark = v.path().join(E2E_RUNNING_FILE);
        let checked = std::cell::Cell::new(false);
        let owner = owner_line().unwrap();
        write_fresh_with(&mark, &SYSTEM_CLOCK, &owner, LOCK_WAIT, &|| {
            let other = std::fs::File::open(lock_path(&mark)).unwrap();
            assert!(
                matches!(other.try_lock(), Err(std::fs::TryLockError::WouldBlock)),
                "the lock is free between the check and the rename"
            );
            checked.set(true);
        })
        .unwrap();
        assert!(checked.get(), "the check ran");
        assert_eq!(std::fs::read_to_string(&mark).unwrap(), owner);
    }

    /// A lock another holder keeps past the wait fails the job before its work and names the
    /// lock, and the guard at its end says loudly that it left its mark.
    #[test]
    fn a_lock_held_past_the_wait_fails_before_the_work() {
        let (v, _build) = volume();
        let mark = v.path().join(E2E_RUNNING_FILE);
        let held = lock_mark(&mark, LOCK_WAIT).unwrap();
        let err = write_fresh_with(
            &mark,
            &SYSTEM_CLOCK,
            &owner_line().unwrap(),
            Duration::ZERO,
            &|| panic!("no owner check without the lock"),
        )
        .unwrap_err();
        let text = format!("{err:#}");
        assert!(
            text.contains(&lock_path(&mark).display().to_string()),
            "{text}"
        );
        assert!(text.contains("longer than 0s"), "{text}");
        assert!(text.contains("does not start"), "{text}");
        assert!(!mark.exists(), "no mark is written");

        let owner = owner_line().unwrap();
        std::fs::write(&mark, &owner).unwrap();
        let loud = remove_own_mark(&mark, &owner, Duration::ZERO).expect("a kept mark is said");
        assert!(
            loud.contains(&lock_path(&mark).display().to_string()),
            "{loud}"
        );
        assert!(mark.is_file(), "the mark stays while the lock is held");
        drop(held);
        // A child that another test forks holds a copy of the dropped lock until its exec closes
        // it, so the removal waits out that copy.
        assert_eq!(
            remove_own_mark(&mark, &owner, Duration::from_secs(10)),
            None
        );
        assert!(!mark.exists());
    }

    /// A marker the run service declared, in a checkout that is not the gate's or a gate with no
    /// build folder, fails the e2e job before its work and names the marker: no mark can be
    /// written there, so admission would stay open beside the job.
    #[test]
    fn a_declared_marker_with_no_mark_to_write_fails_before_the_work() {
        let lane = checkout(false);
        let (v, build) = volume();
        let declared = v.path().join(E2E_RUNNING_FILE);
        let err = e2e_running(lane.path(), Some(&build), Some(&declared))
            .err()
            .expect("a declared marker with no mark, no job");
        let text = format!("{err:#}");
        assert!(text.contains(&declared.display().to_string()), "{text}");
        assert!(text.contains(&lane.path().display().to_string()), "{text}");
        assert!(text.contains(MARKER), "{text}");
        assert!(text.contains(JOB_MARKER_ENV), "{text}");
        assert!(text.contains("does not start"), "{text}");
        assert!(!declared.exists(), "no mark is written");

        let gate = checkout(true);
        let err = e2e_running(gate.path(), None, Some(&declared))
            .err()
            .expect("no build folder, no job");
        let text = format!("{err:#}");
        assert!(text.contains(&declared.display().to_string()), "{text}");
        assert!(text.contains("no build folder"), "{text}");
        assert!(!declared.exists(), "no mark is written");
    }

    /// A file left at a new mark file's name, as by a writer killed before its rename, is removed
    /// and the mark is written through that name.
    #[test]
    fn a_leftover_new_mark_file_is_replaced_and_the_mark_written() {
        let (v, _build) = volume();
        let mark = v.path().join(E2E_RUNNING_FILE);
        let new = new_mark_path(&mark);
        std::fs::write(&new, "left by a killed writer\n").unwrap();
        let owner = owner_line().unwrap();
        put_in_place_as(&mark, &new, &owner, "so the e2e job does not start").unwrap();
        assert_eq!(std::fs::read_to_string(&mark).unwrap(), owner);
        assert!(!new.exists(), "the new file became the mark");
    }

    /// Each new mark file name names this process and its start time, and is its own.
    #[test]
    fn each_new_mark_file_name_names_this_process_and_is_its_own() {
        let mark = Path::new("/vol").join(E2E_RUNNING_FILE);
        let (one, two) = (new_mark_path(&mark), new_mark_path(&mark));
        assert_ne!(one, two);
        let start = own_start_time().unwrap().unwrap_or(0);
        let name = one.file_name().unwrap().to_str().unwrap();
        assert!(
            name.starts_with(&format!(".{E2E_RUNNING_FILE}.{}-{start}-", own_pid())),
            "{name}"
        );
        assert!(name.ends_with(".new"), "{name}");
        assert_eq!(one.parent(), mark.parent());
    }

    /// A now far enough from the epoch for every mark age.
    fn late_now() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(10_000_000)
    }

    /// One second past [`START_UNREAD_LAPSED_AFTER`].
    const PAST_SHORT: Duration = START_UNREAD_LAPSED_AFTER.saturating_add(Duration::from_secs(1));

    /// A judge that cannot read any owner's start time.
    fn start_unread(_: Owner) -> Liveness {
        Liveness::StartUnread(5)
    }

    /// A mark of another owner, as `held_by` reads it.
    fn other_mark() -> (tempfile::TempDir, PathBuf) {
        let (v, _build) = volume();
        let mark = v.path().join(E2E_RUNNING_FILE);
        std::fs::write(&mark, format!("{} {START_FIELD}1 other-token\n", i32::MAX)).unwrap();
        (v, mark)
    }

    /// A young mark whose owner's start time cannot be read holds, and the refusal says why and
    /// when the mark stops holding.
    #[test]
    fn a_young_mark_with_an_unread_start_time_holds_and_says_until_when() {
        let (_v, mark) = other_mark();
        let before = std::fs::read_to_string(&mark).unwrap();
        let young = MarkClock {
            now: late_now,
            modified: |_| Ok(late_now() - Duration::from_secs(3_600)),
        };
        let text = format!(
            "{:#}",
            write_fresh_judged(
                &mark,
                &young,
                &owner_line().unwrap(),
                LOCK_WAIT,
                &|| panic!("a held mark is not replaced"),
                start_unread,
            )
            .unwrap_err()
        );
        assert!(text.contains("start time could not be read"), "{text}");
        assert!(text.contains("errno 5"), "{text}");
        assert!(text.contains("until it is 240 min old"), "{text}");
        assert!(text.contains("about 180 min from now"), "{text}");
        assert!(text.contains("does not start"), "{text}");
        assert_eq!(std::fs::read_to_string(&mark).unwrap(), before, "kept");

        let edge = MarkClock {
            now: late_now,
            modified: |_| Ok(late_now() - START_UNREAD_LAPSED_AFTER),
        };
        assert!(held_by(&mark, &edge, Some(own_pid()), start_unread).is_some());

        let ahead = MarkClock {
            now: late_now,
            modified: |_| Ok(late_now() + Duration::from_secs(60)),
        };
        let text = held_by(&mark, &ahead, Some(own_pid()), start_unread).expect("held");
        assert!(text.contains("about 240 min from now"), "{text}");
    }

    /// A mark whose owner's start time and modified time both cannot be read holds nothing, since
    /// no time would end the hold.
    #[test]
    fn a_mark_with_an_unread_start_time_and_an_unread_age_does_not_hold() {
        let (_v, mark) = other_mark();
        let timeless = MarkClock {
            now: late_now,
            modified: |_| Err(std::io::Error::other("no time")),
        };
        assert_eq!(
            held_by(&mark, &timeless, Some(own_pid()), start_unread),
            None
        );
        let alive: Judge = |_| Liveness::Alive;
        assert!(held_by(&mark, &timeless, Some(own_pid()), alive).is_some());
    }

    /// A failed read of the owner's start time is doubt, never a live owner.
    #[test]
    fn an_owner_is_judged_by_the_process_tables_answer_for_its_start_time() {
        assert_eq!(by_start(7, Ok(Some(7))), Liveness::Alive);
        assert_eq!(by_start(7, Ok(Some(8))), Liveness::Dead);
        assert_eq!(by_start(7, Ok(None)), Liveness::Dead);
        assert_eq!(by_start(7, Err(5)), Liveness::StartUnread(5));
    }

    /// Writing the mark removes the new mark files killed writers left. A young file in the older
    /// name form may be a job of an earlier build still in its write, so it stays until it is
    /// older than the lock wait; a file of another name is never touched.
    #[test]
    fn left_new_mark_files_are_removed_when_the_mark_is_written() {
        let (v, _build) = volume();
        let mark = v.path().join(E2E_RUNNING_FILE);
        let killed = v
            .path()
            .join(format!(".{E2E_RUNNING_FILE}.{}-1-2-3.new", i32::MAX));
        let older = v
            .path()
            .join(format!(".{E2E_RUNNING_FILE}.{}-1.new", i32::MAX));
        let other = v.path().join(format!(".{E2E_RUNNING_FILE}.notes.new"));
        for file in [&killed, &older, &other] {
            std::fs::write(file, "left by a killed writer\n").unwrap();
        }
        write_fresh(&mark, &SYSTEM_CLOCK, &owner_line().unwrap()).unwrap();
        assert!(!killed.exists(), "a leftover in the new form goes");
        assert!(older.exists(), "a young file of an earlier build stays");
        assert!(other.exists());

        let later = MarkClock {
            now: || SystemTime::now() + LOCK_WAIT + Duration::from_secs(1),
            modified: modified_of,
        };
        sweep_new_marks(&mark, &later);
        assert!(!older.exists(), "an old file of an earlier build goes");
        assert!(other.exists());
        assert!(mark.is_file(), "the mark is no leftover");
    }

    /// A mark whose owner's start time cannot be read holds nothing once it is past its short
    /// limit, though the owner's pid has a process.
    #[test]
    fn a_mark_with_an_unread_start_time_past_its_limit_does_not_hold() {
        let (_v, mark) = other_mark();
        let past = MarkClock {
            now: late_now,
            modified: |_| Ok(late_now() - PAST_SHORT),
        };
        assert_eq!(held_by(&mark, &past, Some(own_pid()), start_unread), None);
    }

    /// A mark whose owner runs with its own start time still holds past the short limit, up to
    /// [`MARK_LAPSED_AFTER`], and not one second past it.
    #[test]
    fn a_mark_with_a_matching_start_time_holds_to_the_old_limit() {
        let (_v, mark) = other_mark();
        let alive: Judge = |_| Liveness::Alive;
        for clock in [
            MarkClock {
                now: late_now,
                modified: |_| Ok(late_now() - PAST_SHORT),
            },
            MarkClock {
                now: late_now,
                modified: |_| Ok(late_now() - MARK_LAPSED_AFTER),
            },
        ] {
            let text = held_by(&mark, &clock, Some(own_pid()), alive).expect("held");
            assert!(text.contains("which is alive"), "{text}");
        }
        let lapsed = MarkClock {
            now: late_now,
            modified: |_| Ok(late_now() - MARK_LAPSED_AFTER - Duration::from_secs(1)),
        };
        assert_eq!(held_by(&mark, &lapsed, Some(own_pid()), alive), None);
        assert_eq!(
            held_by(&mark, &lapsed, Some(own_pid()), |_| Liveness::Dead),
            None
        );
    }

    #[test]
    fn the_target_dir_is_the_callers_then_the_checkouts_cargo_config() {
        let d = checkout(true);
        assert_eq!(target_dir(d.path(), None), None);
        std::fs::write(
            d.path().join(CARGO_BUILD_CONFIG),
            "[build]\ntarget-dir = \"/vol/hylla-build-gate\"\njobs = 6\n",
        )
        .unwrap();
        assert_eq!(
            target_dir(d.path(), None),
            Some(PathBuf::from("/vol/hylla-build-gate"))
        );
        assert_eq!(
            target_dir(d.path(), Some(OsStr::new(""))),
            Some(PathBuf::from("/vol/hylla-build-gate")),
            "an empty CARGO_TARGET_DIR names nothing"
        );
        assert_eq!(
            target_dir(d.path(), Some(OsStr::new("/elsewhere/build"))),
            Some(PathBuf::from("/elsewhere/build"))
        );
        std::fs::write(
            d.path().join(CARGO_BUILD_CONFIG),
            "[build]\ntarget-dir = \"build\"\n",
        )
        .unwrap();
        assert_eq!(target_dir(d.path(), None), Some(d.path().join("build")));
    }
}
