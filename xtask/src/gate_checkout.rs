//! Whether this checkout is the gate's own, and what its test runners take for it (DL-771).
//!
//! The gate takes the whole machine; every other run is capped by config, so a run beside the
//! gate leaves it the rest. The one mark is an untracked file, `.hylla/gate-checkout`, made by
//! hand in the gate's fixed checkout. Without it, every nextest and vitest run xtask starts keeps
//! its config's cap, so a builder who runs the gate recipe in its own worktree stays capped.
//! Every call site asks here, so no call site decides alone. While its end-to-end job runs, the
//! gate also holds a file beside its build folder ([`e2e_running`]) so other sessions wait.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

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
/// failure alike. The mark is advisory, so a failure to write or remove it is a warning only.
#[must_use = "the mark lasts only while the guard lives"]
pub struct E2eRunning {
    path: PathBuf,
}

impl Drop for E2eRunning {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_file(&self.path) {
            eprintln!(
                "warning: could not remove the gate's e2e mark {}: {e}",
                self.path.display()
            );
        }
    }
}

/// Writes the gate's e2e mark for the checkout at `root` with build folder `target_dir`, in the
/// folder that holds that build folder. Only the gate's checkout ([`is_gate`]) with a known
/// build folder writes one; elsewhere this touches nothing and returns `None`. A failed write
/// prints a warning and returns `None`, so the job still runs.
pub fn e2e_running(root: &Path, target_dir: Option<&Path>) -> Option<E2eRunning> {
    if !is_gate(root) {
        return None;
    }
    let path = target_dir?.parent()?.join(E2E_RUNNING_FILE);
    match std::fs::write(&path, format!("{}\n", std::process::id())) {
        Ok(()) => Some(E2eRunning { path }),
        Err(e) => {
            eprintln!(
                "warning: could not write the gate's e2e mark {}: {e}",
                path.display()
            );
            None
        }
    }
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
        let guard = e2e_running(gate.path(), Some(&build)).expect("the gate writes its mark");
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
        assert!(e2e_running(lane.path(), Some(&build)).is_none());
        assert!(!v.path().join(E2E_RUNNING_FILE).exists());
    }

    #[test]
    fn the_gate_without_a_build_folder_writes_no_e2e_mark() {
        let gate = checkout(true);
        assert!(e2e_running(gate.path(), None).is_none());
        assert_eq!(
            std::fs::read_dir(gate.path()).unwrap().count(),
            1,
            "only `.hylla` is in the checkout"
        );
        assert!(!gate.path().join(".hylla").join(E2E_RUNNING_FILE).exists());
    }

    /// The mark is advisory: a folder it cannot be written in gives no guard and no panic.
    #[test]
    fn an_e2e_mark_that_cannot_be_written_is_only_a_warning() {
        let gate = checkout(true);
        let v = tempfile::tempdir().unwrap();
        let build = v.path().join("missing").join("hylla-build-gate");
        assert!(e2e_running(gate.path(), Some(&build)).is_none());
        assert!(!v.path().join("missing").exists());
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
