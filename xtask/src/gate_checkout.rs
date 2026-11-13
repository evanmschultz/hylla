//! Whether this checkout is the gate's own, and what its test runners take for it (DL-771).
//!
//! The gate takes the whole machine; every other run is capped by config, so a run beside the
//! gate leaves it the rest. The one mark is an untracked file, `.hylla/gate-checkout`, made by
//! hand in the gate's fixed checkout. Without it, every nextest and vitest run xtask starts keeps
//! its config's cap, so a builder who runs the gate recipe in its own worktree stays capped.
//! Every call site asks here, so no call site decides alone.

use std::path::Path;

/// The marker file, relative to the workspace root. `.gitignore` ignores `/.hylla/*`.
pub const MARKER: &str = ".hylla/gate-checkout";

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
}
