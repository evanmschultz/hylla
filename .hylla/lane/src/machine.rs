//! Facts about this Mac's set-up. The tool ships as a template, so each lives here once.

/// Marker file, in a worktree, that makes it the gate's checkout.
pub const GATE_MARKER: &str = ".hylla/gate-checkout";

/// Folder name of the gate's one fixed checkout.
pub const GATE_FOLDER: &str = "wt-batch3";

/// File the gate writes while its round runs.
pub const GATE_RUNNING: &str = "/Volumes/HyllaGate/gate-e2e-running";

/// A gate marker younger than this, in seconds, means a round runs: the gate job's 10800 s plus
/// 3600 s.
pub const GATE_FRESH_SECS: u64 = 14_400;

/// File the worktrunk pre-start hook writes, naming the lane's build folder.
pub const BUILD_FILE: &str = ".hylla/cargo-build.toml";

/// Name prefix of every lane build folder; the rest is the worktree's folder name, lower case.
pub const BUILD_PREFIX: &str = "hylla-build-";

/// Siblings cargo makes beside a build folder for the two Tauri crates.
pub const BUILD_SIBLINGS: [&str; 2] = ["-tauri", "-mobile"];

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
