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
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail};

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
    let text = std::fs::read_to_string(root.join(CARGO_BUILD_CONFIG)).ok()?;
    let config: toml::Table = text.parse().ok()?;
    let dir = config.get("build")?.get("target-dir")?.as_str()?;
    Some(root.join(dir))
}

/// The gate's mark that its end-to-end job runs: the file [`E2E_RUNNING_FILE`], holding this
/// process's id, beside the gate's build folder. Dropping it removes the file, on pass and on
/// failure alike.
#[must_use = "the mark lasts only while the guard lives"]
pub struct E2eRunning {
    path: PathBuf,
}

impl Drop for E2eRunning {
    fn drop(&mut self) {
        if let Some(loud) = remove_mark(&self.path) {
            eprintln!("{loud}");
        }
    }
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
/// elsewhere this touches nothing and returns `Ok(None)`. The run service lets an old mark lapse
/// by its modified time, so the job runs only under a fresh one: an error when the gate names no
/// build folder or the mark cannot be made fresh, and the job must not start.
pub fn e2e_running(root: &Path, target_dir: Option<&Path>) -> Result<Option<E2eRunning>> {
    if !is_gate(root) {
        return Ok(None);
    }
    let Some(path) = target_dir
        .and_then(Path::parent)
        .map(|d| d.join(E2E_RUNNING_FILE))
    else {
        bail!(
            "the gate's checkout {} names no build folder, so its e2e mark has no home, so the \
             e2e job does not start",
            root.display()
        );
    };
    write_fresh(&path, &SYSTEM_CLOCK)?;
    Ok(Some(E2eRunning { path }))
}

/// Makes the mark at `path` new, so its modified time is now, and reads that back by `clock`. A
/// mark this call made but could not prove fresh is removed again.
fn write_fresh(path: &Path, clock: &MarkClock) -> Result<()> {
    let refuse = "so the e2e job does not start";
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => bail!(
            "could not remove the old gate e2e mark {}: {e}, {refuse}",
            path.display()
        ),
    }
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .and_then(|mut f| writeln!(f, "{}", std::process::id()))
        .with_context(|| {
            format!(
                "could not write the gate e2e mark {}, {refuse}",
                path.display()
            )
        })?;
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
        let guard = e2e_running(gate.path(), Some(&build))
            .unwrap()
            .expect("the gate writes its mark");
        assert_eq!(
            std::fs::read_to_string(&mark).unwrap(),
            format!("{}\n", std::process::id())
        );
        drop(guard);
        assert!(!mark.exists(), "the mark is removed with the guard");
    }

    #[test]
    fn a_checkout_beside_the_gate_writes_no_e2e_mark() {
        let lane = checkout(false);
        let (v, build) = volume();
        assert!(e2e_running(lane.path(), Some(&build)).unwrap().is_none());
        assert!(!v.path().join(E2E_RUNNING_FILE).exists());
    }

    /// A gate that names no build folder has no home for its mark, so its job does not start.
    #[test]
    fn the_gate_without_a_build_folder_writes_no_e2e_mark() {
        let gate = checkout(true);
        let err = e2e_running(gate.path(), None)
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
        let err = e2e_running(gate.path(), Some(&build))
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
        let guard = e2e_running(gate.path(), Some(&build))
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
            std::fs::read_to_string(&mark).unwrap(),
            format!("{}\n", std::process::id())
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
        let err = e2e_running(gate.path(), Some(&build))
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
        let text = format!("{:#}", write_fresh(&mark, &stale).unwrap_err());
        assert!(text.contains(&mark.display().to_string()), "{text}");
        assert!(text.contains("not within 5s"), "{text}");
        assert!(!mark.exists(), "an unproved mark is removed");

        let unreadable = MarkClock {
            now: SystemTime::now,
            modified: |_| Err(std::io::Error::other("no time")),
        };
        let text = format!("{:#}", write_fresh(&mark, &unreadable).unwrap_err());
        assert!(text.contains("could not read back"), "{text}");
        assert!(text.contains("no time"), "{text}");
        assert!(!mark.exists());

        write_fresh(&mark, &SYSTEM_CLOCK).unwrap();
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
            write_fresh(&mark, clock).unwrap();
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
            let text = format!("{:#}", write_fresh(&mark, clock).unwrap_err());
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
