//! Disk reclaim + growth tripwire (DL-167).
//!
//! WHY THIS COMMAND EXISTS: Cargo never GCs `target/` (rust-lang/cargo#13136, open) and
//! `cache.auto-clean-frequency` bounds `$CARGO_HOME` only, so `target/` grows without bound —
//! measured 266 GB on 2026-08-08, which filled the volume to 291 MiB and broke `git` mid-commit.
//!
//! WHY GATE DIRS ARE MEASURED BY SIZE, NOT JUST COUNTED: the same class has now recurred twice.
//! DL-167 was `mktemp -d` per gate run → 166 orphan dirs / 91 GB. Its fix — ONE stable REUSED
//! dir — was right, but it converted unbounded COUNT into unbounded SIZE, and nothing watched
//! size: the standing dirs hit ~64 GB by 2026-08-09, found only by a hand-run `du`. Standing
//! dirs are therefore exempt from RECLAIM, never from MEASUREMENT.
//!
//! WHY IT NEVER DELETES A DIRECTORY: that failure was CAUSED by an unattended
//! create-and-forget policy (`mktemp -d` per gate → 166 dirs / 91 GB). Answering an
//! unattended-create bug with an unattended-delete bug trades one silent disk actor for a
//! worse one. `docs/constitution/process.md` §12 requires explicit human approval for deletions, so this module
//! contains no `std::fs::remove_*` call and shells out to no deletion at all: `--execute` runs Cargo's OWN
//! reclaim subcommands, and every non-Cargo reclaim is PRINTED for a human to approve and run.
//!
//! WHY THE TRIPWIRE ONLY WARNS: a measured size value is a review tripwire, never an automatic
//! merge veto (`docs/constitution/quality.md`, DL-111). It exits 0.

use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::size::target_dir;
use crate::{have_cargo_subcommand, run};

/// Bytes per gibibyte — the unit this report is stated in.
const GIB: u64 = 1024 * 1024 * 1024;

/// `target/` total above this warns. Not a cap: a big target dir is stale-artifact
/// accumulation to review, never a broken build.
const TARGET_WARN_GIB: u64 = 50;

/// Gate dirs BEYOND the standing set. Any one-off is `mktemp -d` creeping back — the exact
/// regression that ate 91 GB — so the tolerance is zero.
const MAX_ONEOFF_GATE_DIRS: usize = 0;

/// The STANDING gate target dirs, by name under the declared scratch root: reused every run,
/// never churned, never reclaim candidates. `hylla-gate` = workspace gate; `hylla-gate-tauri` and
/// `hylla-gate-mobile` = `app/` and `mobile/`, which are workspace-excluded and cannot share it.
const STANDING_GATE_DIRS: [&str; 3] = ["hylla-gate", "hylla-gate-tauri", "hylla-gate-mobile"];

/// Per-lane and per-reviewer build dirs share the gate prefix but belong to their lanes, whose
/// owners `cargo clean` them, so they are neither standing nor one-off here.
const LANE_DIR_PREFIXES: [&str; 2] = ["hylla-gate-lane-", "hylla-gate-mut-"];

/// Gate dirs' combined size above this warns. WHY a SIZE tripwire on top of the COUNT one:
/// DL-167 fixed unbounded COUNT by mandating reuse, and thereby traded it for unbounded SIZE —
/// the standing dirs reached ~64 GB by 2026-08-09 and nothing reported it; a human found it with
/// `du`. Cargo GCs a target dir never (rust-lang/cargo#13136, open) and
/// `cache.auto-clean-frequency` bounds `$CARGO_HOME` only, so this report is the sole detector.
const GATE_WARN_GIB: u64 = 40;

/// `target/` children worth reporting separately; the rest of `target/` is not itemized.
const REPORTED_TARGET_DIRS: [&str; 4] = ["debug", "llvm-cov-target", "release", "doc"];

/// Prefix every gate target dir carries under the scratch root; anything else there is not a gate
/// dir.
const GATE_PREFIX: &str = "hylla-gate";

/// Explicit scratch-root override. WHY an env var: the harness derives the root from uid +
/// workspace, and a hardcoded session id would report one session while the accumulation is
/// per-session and cross-session.
const SCRATCH_ROOT_ENV: &str = "XTASK_SCRATCH_ROOT";

/// Scratch entries itemized. Enough to name the offender (a 1.1 GiB tree copy was measured
/// 2026-08-08); the total above them is never truncated.
const SCRATCH_TOP_N: usize = 5;

/// Format bytes as GiB with one decimal.
fn gib(bytes: u64) -> String {
    format!("{:.1} GiB", bytes as f64 / GIB as f64)
}

/// Pure tripwire predicate → the warning text, or `None` when every measure is in range.
/// `gate_bytes` = every gate dir under the scratch root, standing included: standing dirs are
/// exempt from DELETION, never from MEASUREMENT — that exemption is what let them reach 64 GB.
/// Pure + total so the thresholds are unit-tested without allocating disk.
fn tripwire(target_bytes: u64, gate_bytes: u64, oneoff_dirs: usize) -> Option<String> {
    let mut reasons = Vec::new();
    if target_bytes > TARGET_WARN_GIB * GIB {
        reasons.push(format!(
            "target/ is {} (> {TARGET_WARN_GIB} GiB)",
            gib(target_bytes)
        ));
    }
    if gate_bytes > GATE_WARN_GIB * GIB {
        reasons.push(format!(
            "{GATE_PREFIX}* gate dirs total {} (> {GATE_WARN_GIB} GiB); reclaim inside them with \
             `cargo clean`, keeping the dirs themselves",
            gib(gate_bytes)
        ));
    }
    if oneoff_dirs > MAX_ONEOFF_GATE_DIRS {
        reasons.push(format!(
            "{oneoff_dirs} non-standing {GATE_PREFIX}* dirs (> {MAX_ONEOFF_GATE_DIRS}); \
             `mktemp -d` has crept back"
        ));
    }
    if reasons.is_empty() {
        return None;
    }
    Some(format!("DL-167 tripwire: {}", reasons.join("; ")))
}

/// Apparent size of `root`, recursively. Explicit stack (no recursion → no deep-tree
/// stack blowup); symlinks are counted as their own entry and never followed, so a
/// symlink loop cannot hang the walk and no target is double-counted. Unreadable
/// entries contribute 0 rather than aborting the report.
fn dir_size(root: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                stack.push(entry.path());
            } else {
                total += meta.len();
            }
        }
    }
    total
}

/// Whether a scratch-root entry named `name` is a gate dir this report owns: the gate prefix,
/// and not a lane's or a reviewer's build dir. Pure so the classification is unit-tested.
fn is_gate_dir(name: &str) -> bool {
    name.starts_with(GATE_PREFIX) && !LANE_DIR_PREFIXES.iter().any(|p| name.starts_with(p))
}

/// Every gate target dir under the declared scratch root. Sorted so the report is stable run to
/// run.
fn gate_dirs(scratch: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(scratch) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| is_gate_dir(&e.file_name().to_string_lossy()))
        .filter(|e| e.metadata().map(|m| m.is_dir()).unwrap_or(false))
        .map(|e| e.path())
        .collect();
    dirs.sort();
    dirs
}

/// Per-workspace agent scratch root (all sessions), or `None` when it cannot be resolved.
/// WHY report it: builders are permission-blocked from `rm`, so probe crates, tree copies, and
/// orphan target dirs pile up under it unseen. Located via the LIVE session id rather than a
/// baked-in path, so the returned root is the real one for this machine + workspace.
fn scratch_root() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var(SCRATCH_ROOT_ENV) {
        return Some(PathBuf::from(explicit));
    }
    let session = std::env::var("CLAUDE_CODE_SESSION_ID").ok()?;
    let uid_dirs = std::fs::read_dir("/private/tmp").ok()?;
    for uid_dir in uid_dirs.flatten() {
        if !uid_dir.file_name().to_string_lossy().starts_with("claude-") {
            continue;
        }
        let Ok(projects) = std::fs::read_dir(uid_dir.path()) else {
            continue;
        };
        for project in projects.flatten() {
            if project.path().join(&session).is_dir() {
                return Some(project.path());
            }
        }
    }
    None
}

/// The `n` biggest entries, descending, path-tiebroken so the report is stable run to run.
/// Pure + total so top-N selection is unit-tested without allocating disk.
fn largest(mut entries: Vec<(PathBuf, u64)>, n: usize) -> Vec<(PathBuf, u64)> {
    entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    entries.truncate(n);
    entries
}

/// `cargo xtask reclaim`: report sizes (default) or run the Cargo-native reclaims
/// (`--execute`). Deletes nothing in either mode; non-Cargo reclaims are printed for
/// human approval. Missing `cargo-llvm-cov` degrades to a reported SKIP, never a silent
/// no-op.
pub fn reclaim(workspace_root: &Path, execute: bool) -> Result<()> {
    let target = target_dir(workspace_root);
    println!("\ndisk reclaim report (DL-167) — measurement only, nothing is deleted\n");

    let mut target_total = 0u64;
    for name in REPORTED_TARGET_DIRS {
        let path = target.join(name);
        let bytes = dir_size(&path);
        target_total += bytes;
        println!("{:>12}  {}", gib(bytes), path.display());
    }

    // Gate dirs. STANDING ones are sized + reported but NEVER offered for deletion: DL-167
    // ruled they are reused, and churning them re-creates the 166-dir sprawl. An active
    // `CARGO_TARGET_DIR` is itemized above already, so it is not re-sized (double count).
    // An undeclared root is said on one line and the rest of the report still runs: measuring
    // is never worth failing, and a guessed path would measure the wrong disk.
    let measured = match crate::prepush::declared_scratch_root(workspace_root) {
        Some(scratch) => gate_dirs(&scratch),
        None => {
            println!(
                "{:>12}  gate dirs NOT measured: CASCADE_SCRATCH_ROOT declares no marked scratch root",
                "n/a"
            );
            Vec::new()
        }
    };
    let mut oneoff: Vec<&PathBuf> = Vec::new();
    let mut gate_total = 0u64;
    for path in &measured {
        let standing = path
            .file_name()
            .is_some_and(|n| STANDING_GATE_DIRS.iter().any(|s| n == *s));
        if *path == target {
            let tag = if standing { "standing" } else { "one-off" };
            println!(
                "{:>12}  {} ({tag}, live — itemized above)",
                "^",
                path.display()
            );
            continue;
        }
        let bytes = dir_size(path);
        gate_total += bytes;
        let tag = if standing {
            "standing — reuse, never churn"
        } else {
            "one-off — reclaim candidate"
        };
        println!("{:>12}  {} ({tag})", gib(bytes), path.display());
        if !standing {
            oneoff.push(path);
        }
    }
    // The live dir's bytes live in `target_total`; fold them in so the gate tripwire measures
    // every gate dir, never all-but-the-one-currently-largest.
    let gate_measured = gate_total
        + if measured.contains(&target) {
            target_total
        } else {
            0
        };
    // Agent scratch: an unresolved or absent root is NORMAL (fresh session, other harness) —
    // say so honestly on one line and keep going; it is never an error.
    let mut scratch_stale: Vec<PathBuf> = Vec::new();
    let mut scratch_total = 0u64;
    match scratch_root().filter(|r| r.is_dir()) {
        None => println!(
            "{:>12}  agent scratch root absent or unresolved — normal; point \
             {SCRATCH_ROOT_ENV} at it to report it",
            "n/a"
        ),
        Some(root) => {
            let sized: Vec<(PathBuf, u64)> = std::fs::read_dir(&root)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| {
                    let path = e.path();
                    let bytes = match e.metadata() {
                        Ok(m) if m.is_file() => m.len(),
                        _ => dir_size(&path),
                    };
                    (path, bytes)
                })
                .collect();
            scratch_total = sized.iter().map(|(_, b)| b).sum();
            println!(
                "{:>12}  {} (agent scratch, all sessions)",
                gib(scratch_total),
                root.display()
            );
            // The LIVE session's dir is sized + shown but never offered for deletion — same
            // rule as the active gate target dir above: it is in use by this very session.
            let live = std::env::var("CLAUDE_CODE_SESSION_ID").unwrap_or_default();
            for (path, bytes) in largest(sized, SCRATCH_TOP_N) {
                let is_live = path.file_name().is_some_and(|n| n == live.as_str());
                println!(
                    "{:>12}    {}{}",
                    gib(bytes),
                    path.display(),
                    if is_live { "  (live session)" } else { "" }
                );
                if !is_live {
                    scratch_stale.push(path);
                }
            }
        }
    }

    println!(
        "{:>12}  TOTAL",
        gib(target_total + gate_total + scratch_total)
    );

    if let Some(warning) = tripwire(target_total, gate_measured, oneoff.len()) {
        // WARN + exit 0: a measured size is a review tripwire, never a merge veto (DL-111).
        eprintln!("\n\x1b[33m⚠ {warning}\x1b[0m");
    }

    for path in oneoff.iter().copied().chain(scratch_stale.iter()) {
        println!(
            "needs YOUR approval (not run here):  rm -rf {}",
            path.display()
        );
    }

    if !execute {
        println!("\nrun `cargo xtask reclaim --execute` for the Cargo-native reclaims");
        return Ok(());
    }

    if have_cargo_subcommand("llvm-cov") {
        println!("\n$ cargo llvm-cov clean --workspace");
        run("cargo", &["llvm-cov", "clean", "--workspace"])?;
    } else {
        eprintln!(
            "\n\x1b[33m⚠ cargo-llvm-cov not installed — llvm-cov-target reclaim: SKIPPED \
             (install `cargo install cargo-llvm-cov`).\x1b[0m"
        );
    }
    println!("\n$ cargo clean --doc");
    run("cargo", &["clean", "--doc"])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GiB formatting is stable + one-decimal.
    #[test]
    fn gib_formats_one_decimal() {
        assert_eq!(gib(0), "0.0 GiB");
        assert_eq!(gib(GIB), "1.0 GiB");
        assert_eq!(gib(GIB + GIB / 2), "1.5 GiB");
        assert_eq!(gib(266 * GIB), "266.0 GiB");
    }

    /// Every measure in range → no warning.
    #[test]
    fn within_thresholds_is_silent() {
        assert!(
            tripwire(
                TARGET_WARN_GIB * GIB,
                GATE_WARN_GIB * GIB,
                MAX_ONEOFF_GATE_DIRS
            )
            .is_none()
        );
        assert!(tripwire(0, 0, 0).is_none());
    }

    /// Exactly at the target threshold passes; one byte over warns (no silent slack).
    #[test]
    fn target_threshold_is_inclusive_then_warns() {
        assert!(tripwire(TARGET_WARN_GIB * GIB, 0, 0).is_none());
        let warning = tripwire(TARGET_WARN_GIB * GIB + 1, 0, 0).expect("one byte over warns");
        assert!(warning.contains("DL-167"), "{warning}");
        assert!(warning.contains("50.0 GiB"), "{warning}");
    }

    /// Standing dirs are exempt from deletion, NOT from measurement: oversize gate dirs warn on
    /// their own, with zero one-off dirs present. This is the 2026-08-09 recurrence.
    #[test]
    fn oversize_standing_gate_dirs_warn_alone() {
        assert!(tripwire(0, GATE_WARN_GIB * GIB, 0).is_none());
        let warning = tripwire(0, 64 * GIB, 0).expect("64 GiB of gate dirs warns");
        assert!(warning.contains("64.0 GiB"), "{warning}");
        assert!(
            !warning.contains("mktemp -d"),
            "count trip must not fire: {warning}"
        );
    }

    /// A non-standing gate dir is the DL-167 `mktemp -d` regression → warn, at zero tolerance.
    #[test]
    fn oneoff_gate_dir_warns() {
        let warning = tripwire(0, 0, MAX_ONEOFF_GATE_DIRS + 1).expect("a one-off dir warns");
        assert!(warning.contains("mktemp -d"), "{warning}");
    }

    /// Every standing gate dir is recognized, so none is ever offered as a reclaim candidate.
    /// They are NAMES under the declared root, never absolute paths: the root is per host.
    #[test]
    fn standing_gate_dirs_cover_workspace_app_and_mobile() {
        for name in ["hylla-gate", "hylla-gate-tauri", "hylla-gate-mobile"] {
            assert!(STANDING_GATE_DIRS.contains(&name), "{name}");
        }
        for dir in STANDING_GATE_DIRS {
            assert!(!Path::new(dir).is_absolute(), "{dir}");
            assert!(is_gate_dir(dir), "{dir}");
        }
    }

    /// Lane and reviewer build dirs share the prefix but are the sweep's, so they never count as
    /// one-off gate dirs; a `mktemp -d`-style sibling does.
    #[test]
    fn gate_dirs_exclude_lane_and_reviewer_dirs() {
        assert!(is_gate_dir("hylla-gate.x7Qz1"));
        assert!(is_gate_dir("hylla-gate-lanetools-probe"));
        for name in [
            "hylla-gate-lane-attach",
            "hylla-gate-lane-attach-tauri",
            "hylla-gate-mut-unit",
            "hylla-seeds",
            "hylla-lanetest-attach",
            "cas-gate",
        ] {
            assert!(!is_gate_dir(name), "{name}");
        }
    }

    /// The dirs are read from the root handed in, never from a fixed temp dir.
    #[test]
    fn gate_dirs_lists_only_gate_dirs_under_the_given_root() {
        let root = tempfile::tempdir().expect("temp root");
        for name in [
            "hylla-gate",
            "hylla-gate-lane-a",
            "hylla-gate.tmp1",
            "other",
        ] {
            std::fs::create_dir(root.path().join(name)).expect("mkdir");
        }
        std::fs::write(root.path().join("hylla-gate-file"), b"x").expect("file");
        let names: Vec<String> = gate_dirs(root.path())
            .iter()
            .map(|p| p.file_name().expect("named").to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["hylla-gate", "hylla-gate.tmp1"]);
        assert!(gate_dirs(&root.path().join("absent")).is_empty());
    }

    /// Top-N is size-descending, path-tiebroken, and never yields more than `n`. Pure input —
    /// no disk allocated.
    #[test]
    fn largest_is_descending_stable_and_bounded() {
        let entries = vec![
            (PathBuf::from("/s/b"), GIB),
            (PathBuf::from("/s/big"), 4 * GIB),
            (PathBuf::from("/s/a"), GIB),
            (PathBuf::from("/s/zero"), 0),
        ];
        let top = largest(entries.clone(), 3);
        assert_eq!(
            top,
            vec![
                (PathBuf::from("/s/big"), 4 * GIB),
                (PathBuf::from("/s/a"), GIB),
                (PathBuf::from("/s/b"), GIB),
            ]
        );
        assert_eq!(largest(entries, 10).len(), 4, "n > len must not pad");
        assert!(largest(Vec::new(), SCRATCH_TOP_N).is_empty());
    }

    /// All trips are reported together, never one masking the others.
    #[test]
    fn both_trips_reported() {
        let warning = tripwire(266 * GIB, 91 * GIB, 166).expect("all trip");
        assert!(
            warning.contains("266.0 GiB")
                && warning.contains("91.0 GiB")
                && warning.contains("166"),
            "{warning}"
        );
    }
}
