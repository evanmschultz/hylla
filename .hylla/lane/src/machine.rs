//! Facts about this Mac's set-up. The tool ships as a template, so each lives here once.

use std::time::Duration;

/// Marker file, in a worktree, that makes it the gate's checkout.
pub const GATE_MARKER: &str = ".hylla/gate-checkout";

/// Folder name of the gate's one fixed checkout.
pub const GATE_FOLDER: &str = "wt-batch3";

/// The gate's volume, which holds the two files below.
pub const GATE_VOLUME: &str = "/Volumes/HyllaGate";

/// Variable that names another folder to read the two gate files from, as PATH names where the
/// programs below are found. The tests set it to a folder of their own, so they never read this
/// Mac's real gate. A value that is not an absolute path to an existing folder counts as a round
/// that runs, so a mistake never merges into the gate's checkout or lands the install script.
pub const GATE_VOLUME_VAR: &str = "LANE_GATE_VOLUME";

/// Variable, for tests only, that names how many milliseconds each step of a hosted wait really
/// sleeps in place of its 30 s, so a test of a wait runs in no time. Under it the wait's budget
/// counts steps, not real time: each step spends 30 s of it, so a short step never makes a wait
/// look more often. Unset, or not a whole number, the step sleeps 30 s on the real clock.
pub const TEST_POLL_VAR: &str = "LANE_TEST_POLL_MS";

/// The step [`TEST_POLL_VAR`] names, when its value is a whole number of milliseconds: a hosted
/// wait's step, the looks of a trim and a sync's pause for a held lock, so a test of each takes no
/// time.
pub fn test_step() -> Option<Duration> {
    step_of(std::env::var(TEST_POLL_VAR).ok().as_deref())
}

/// The step `value`, a value of [`TEST_POLL_VAR`], names: whole milliseconds, else `None`.
pub fn step_of(value: Option<&str>) -> Option<Duration> {
    value?.trim().parse().ok().map(Duration::from_millis)
}

/// Variable, for tests only, that names the wall clock's Unix seconds when a run starts, so a
/// test controls how old a hosted gate job reads. Under it that clock moves only by the hosted
/// wait's spent budget. Unset, or not a whole number, the real clock is read.
pub const TEST_NOW_VAR: &str = "LANE_TEST_NOW";

/// The Unix seconds [`TEST_NOW_VAR`] names, when its value is a whole number.
pub fn test_now() -> Option<u64> {
    std::env::var(TEST_NOW_VAR).ok()?.trim().parse().ok()
}

/// File, in the gate's volume, the gate writes while its round's end-to-end job runs, and only
/// then.
pub const GATE_RUNNING: &str = "gate-e2e-running";

/// Lock file, in the gate's volume beside the gate's build folder, whose advisory lock one whole
/// gate round (or nightly) holds from its start to its end. The file stays after its holder ends;
/// only a live lock counts. It must agree with xtask's `gate_checkout::CHECKOUT_RUN_LOCK` and
/// `gate_checkout::hold_checkout`.
pub const GATE_CHECKOUT_LOCK: &str = "gate-checkout-run.lock";

/// A gate marker younger than this, in seconds, means a round runs: the gate job's 10800 s plus
/// 3600 s.
pub const GATE_FRESH_SECS: u64 = 14_400;

/// File the worktrunk pre-start hook writes, naming the lane's build folder.
pub const BUILD_FILE: &str = ".hylla/cargo-build.toml";

/// File `lane prepare` writes beside `BUILD_FILE`, naming the Tauri crate's own build folder;
/// `app/src-tauri/.cargo/config.toml` includes it.
pub const TAURI_FILE: &str = ".hylla/cargo-tauri.toml";

/// Worktrunk's project settings, which hold the hooks.
pub const HOOK_FILE: &str = ".config/wt.toml";

/// The pre-start hook key that claims a lane's build folder and writes `BUILD_FILE`, as
/// `wt hook` names one hook of one source.
pub const BUILD_HOOK: [&str; 2] = ["pre-start", "project:hylla-build"];

/// Name prefix of every lane build folder; the rest is the worktree's folder name, lower case.
pub const BUILD_PREFIX: &str = "hylla-build-";

/// Siblings cargo makes beside a build folder for the two Tauri crates.
pub const BUILD_SIBLINGS: [&str; 2] = ["-tauri", "-mobile"];

/// The two volumes that hold lane build folders, each directly inside.
pub const BUILD_VOLUMES: [&str; 2] = ["/Volumes/HyllaBuild", "/Volumes/HyllaGate"];

/// Variable that names one folder to look for build folders in, in place of both volumes, as
/// `GATE_VOLUME_VAR` does for the gate's files. The tests set it to a folder of their own, so
/// they never free a real build folder. A value that is not an absolute path to an existing
/// folder frees nothing.
pub const BUILD_VOLUME_VAR: &str = "LANE_BUILD_VOLUME";

/// The main checkout's build folder, which no lane frees.
pub const MAIN_BUILD: &str = "hylla-build-main";

/// Name prefix of the stable app's build folders, which no lane frees.
pub const STABLE_PREFIX: &str = "hylla-stable-";

/// Cargo's lock files in a profile folder. It must agree with xtask's
/// `object_prune::LOCK_FILES`.
pub const CARGO_LOCKS: [&str; 3] = [".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"];

/// lsof, named by full path so PATH cannot swap it.
pub const LSOF: &str = "/usr/sbin/lsof";

/// The worktrunk program; found on PATH, as the developer installed it.
pub const WT: &str = "wt";

/// The git program; found on PATH, as the developer installed it.
pub const GIT: &str = "git";

/// The GitHub CLI; found on PATH, as the developer installed it.
pub const GH: &str = "gh";

/// Cargo, which runs the main checkout's xtask for `lane land`'s proof; found on PATH.
pub const CARGO: &str = "cargo";

/// The hylla program, which reads the declared agent type of a board name; found on PATH.
pub const HYLLA: &str = "hylla";

/// How long the hylla program may take to print the list of who runs now before it is stopped
/// and the command refuses.
pub const HYLLA_WAIT: Duration = Duration::from_secs(10);

/// Variable, for tests only, that names in milliseconds the bound to use in place of
/// [`HYLLA_WAIT`], so a test of a hylla program that never answers takes no time. Unset, or not a
/// whole number, the bound is `HYLLA_WAIT`.
pub const TEST_HYLLA_WAIT_VAR: &str = "LANE_TEST_HYLLA_WAIT_MS";

/// The bound the read of the hylla program waits for.
pub fn hylla_wait() -> Duration {
    step_of(std::env::var(TEST_HYLLA_WAIT_VAR).ok().as_deref()).unwrap_or(HYLLA_WAIT)
}

/// Name prefix of the hylla program's own variables, which the tool removes before it runs it.
pub const HYLLA_VAR_PREFIX: &str = "HYLLA_";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_whole_number_of_milliseconds_shortens_a_wait_step() {
        for (value, want) in [
            (None, None),
            (Some("0"), Some(Duration::ZERO)),
            (Some("5"), Some(Duration::from_millis(5))),
            (Some(" 7 "), Some(Duration::from_millis(7))),
            (Some(""), None),
            (Some("-1"), None),
            (Some("1.5"), None),
            (Some("30s"), None),
        ] {
            assert_eq!(step_of(value), want, "{value:?}");
        }
    }
}
