//! Disk reclaim + growth tripwire (DL-167).
//!
//! WHY THIS COMMAND EXISTS: Cargo never GCs `target/` (rust-lang/cargo#13136, open) and
//! `cache.auto-clean-frequency` bounds `$CARGO_HOME` only, so `target/` grows without bound —
//! measured 266 GB on 2026-08-08, which filled the volume to 291 MiB and broke `git` mid-commit.
//!
//! WHY IT NEVER DELETES A DIRECTORY: that failure was CAUSED by an unattended
//! create-and-forget policy (`mktemp -d` per gate → 166 dirs / 91 GB). Answering an
//! unattended-create bug with an unattended-delete bug trades one silent disk actor for a
//! worse one. HYLLA.md §12 requires explicit human approval for deletions, so this module
//! contains no `std::fs::remove_*` call and shells out to no deletion at all: `--execute` runs Cargo's OWN
//! reclaim subcommands, and every non-Cargo reclaim is PRINTED for a human to approve and run.
//!
//! WHY THE TRIPWIRE ONLY WARNS: a measured size value is a review tripwire, never an automatic
//! merge veto (HYLLA.md §3 / DL-111). It exits 0.

use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::size::target_dir;
use crate::{have_cargo_subcommand, run};

/// Bytes per gibibyte — the unit this report is stated in.
const GIB: u64 = 1024 * 1024 * 1024;

/// `target/` total above this warns. Not a cap: a big target dir is stale-artifact
/// accumulation to review, never a broken build.
const TARGET_WARN_GIB: u64 = 50;

/// DL-167 ruled `GATE_TARGET` = ONE stable reused `/private/tmp/hylla-gate`. Two or more
/// means `mktemp -d` crept back — the exact regression that ate 91 GB.
const MAX_TMP_GATE_DIRS: usize = 1;

/// `target/` children worth reporting separately; the rest of `target/` is not itemized.
const REPORTED_TARGET_DIRS: [&str; 4] = ["debug", "llvm-cov-target", "release", "doc"];

/// Prefix DL-167 pins gate target dirs to; anything else under `/private/tmp` is not ours.
const TMP_GATE_PREFIX: &str = "hylla-";

/// Format bytes as GiB with one decimal.
fn gib(bytes: u64) -> String {
    format!("{:.1} GiB", bytes as f64 / GIB as f64)
}

/// Pure tripwire predicate → the warning text, or `None` when both measures are in range.
/// Pure + total so the thresholds are unit-tested without allocating disk.
fn tripwire(target_bytes: u64, tmp_dirs: usize) -> Option<String> {
    let mut reasons = Vec::new();
    if target_bytes > TARGET_WARN_GIB * GIB {
        reasons.push(format!(
            "target/ is {} (> {TARGET_WARN_GIB} GiB)",
            gib(target_bytes)
        ));
    }
    if tmp_dirs > MAX_TMP_GATE_DIRS {
        reasons.push(format!(
            "{tmp_dirs} /private/tmp/{TMP_GATE_PREFIX}* dirs (> {MAX_TMP_GATE_DIRS}); `mktemp -d` \
             has crept back"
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

/// Every gate target dir on disk. Sorted so the report is stable run to run.
fn tmp_gate_dirs() -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir("/private/tmp") else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(TMP_GATE_PREFIX))
        .filter(|e| e.metadata().map(|m| m.is_dir()).unwrap_or(false))
        .map(|e| e.path())
        .collect();
    dirs.sort();
    dirs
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

    // An active `CARGO_TARGET_DIR` under /private/tmp is already itemized above: it is
    // still COUNTED for the DL-167 one-dir rule, but never re-sized (double count) and
    // never offered for deletion (it is the dir this run is using).
    let tmp_dirs = tmp_gate_dirs();
    let stale: Vec<&PathBuf> = tmp_dirs.iter().filter(|p| **p != target).collect();
    let mut tmp_total = 0u64;
    for path in &stale {
        let bytes = dir_size(path);
        tmp_total += bytes;
        println!("{:>12}  {}", gib(bytes), path.display());
    }
    println!("{:>12}  TOTAL", gib(target_total + tmp_total));

    if let Some(warning) = tripwire(target_total, tmp_dirs.len()) {
        // WARN + exit 0: a measured size is a review tripwire, never a merge veto (DL-111).
        eprintln!("\n\x1b[33m⚠ {warning}\x1b[0m");
    }

    for path in &stale {
        println!(
            "needs YOUR approval (not run here, HYLLA.md §12):  rm -rf {}",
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

    /// Both measures in range → no warning.
    #[test]
    fn within_thresholds_is_silent() {
        assert!(tripwire(TARGET_WARN_GIB * GIB, MAX_TMP_GATE_DIRS).is_none());
        assert!(tripwire(0, 0).is_none());
    }

    /// Exactly at the target threshold passes; one byte over warns (no silent slack).
    #[test]
    fn target_threshold_is_inclusive_then_warns() {
        assert!(tripwire(TARGET_WARN_GIB * GIB, 0).is_none());
        let warning = tripwire(TARGET_WARN_GIB * GIB + 1, 0).expect("one byte over warns");
        assert!(warning.contains("DL-167"), "{warning}");
        assert!(warning.contains("50.0 GiB"), "{warning}");
    }

    /// A second gate dir is the DL-167 `mktemp -d` regression → warn.
    #[test]
    fn two_tmp_gate_dirs_warn() {
        assert!(tripwire(0, MAX_TMP_GATE_DIRS).is_none());
        let warning = tripwire(0, MAX_TMP_GATE_DIRS + 1).expect("two dirs warn");
        assert!(warning.contains("mktemp -d"), "{warning}");
    }

    /// Both trips are reported together, never one masking the other.
    #[test]
    fn both_trips_reported() {
        let warning = tripwire(266 * GIB, 166).expect("both trip");
        assert!(
            warning.contains("266.0 GiB") && warning.contains("166"),
            "{warning}"
        );
    }
}
