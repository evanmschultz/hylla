//! Hylla gate runner (matklad `xtask` pattern).
//!
//! `cargo xtask ci` is the local aggregate merge gate. Its stages are fmt-check, clippy with
//! denied warnings, tests, the coverage floor, doctests, and the size regression tripwire. It
//! intentionally shells out to the real cargo subcommands. Root hosted CI runs its own lint + nextest workflow
//! and does NOT invoke this aggregate command, so hosted CI-green does not establish local
//! coverage/size results.
//! Missing optional tooling (`cargo-nextest`, `cargo-llvm-cov`) degrades to a *reported SKIP*,
//! never a silent false PASS — per the project rule that a skipped tier must be visible.
//!
//! Subcommands:
//!   ci         env-guard → test-doubles-guard → exact-pins → doc-counts → doc-foundation → fmt --check
//!              → clippy -D warnings
//!              → test+coverage (floor 70%) → doctests → size
//!   fmt        cargo fmt --all
//!   lint       cargo clippy --all-targets --all-features -- -D warnings
//!   test       cargo nextest run (fallback: cargo test)
//!   coverage   cargo llvm-cov ... --fail-under-lines 70
//!   doctests   cargo test --doc --workspace (nextest cannot run doctests)
//!   size       release-build hylla-cli, run the full-CLI size regression tripwire (DL-111)
//!   env-guard  deny std::env::var/vars reads outside hylla-config (INV-010)
//!   test-doubles-guard
//!              deny any non-[dev-dependencies] edge enabling the `test-doubles` feature
//!   exact-pins deny a dependency requirement that admits more than one version, in the
//!              Cargo tree AND the package.json tree
//!   doc-counts HYLLA.md §10's crate table must match the real workspace (DL-203)
//!   doc-foundation
//!              HYLLA/SPEC/plan state DL-348's ingest model and its credit, minus superseded text
//!   owned-pins deny a git dep we own being pinned behind its newest upstream release tag.
//!              NETWORK-BOUND, so it is deliberately not part of `ci`.
//!   foundation run hylla-foundation; fail unless its failures are exactly KNOWN_RED.txt.
//!              Needs the declared language servers on PATH, so it is not part of `ci`.
//!   reclaim    report target/ + gate-dir disk use; `--execute` runs Cargo-native reclaims (DL-167)
//!   bench      --declaration <file> --run-dir <dir>: declared retrieval benchmark into a
//!              fresh run directory (hashes, hardware, commit, raw TREC run, metrics)
//!   ci-job     <job|all|changed|pre-push|release-check|list>: exactly the checks a hosted CI
//!              job runs (ci_job.rs); `changed` runs the jobs whose path filters match the change
//!              set; `pre-push` runs them on a clean checkout of the pushed commit, adding the
//!              Linux jobs in act for Linux-only changes; `release-check` runs every job, Linux
//!              ones in act
//!   install-hooks [--uninstall]
//!              pre-push shim in the effective hooks dir, running .githooks/pre-push (and any
//!              pre-push it displaced) so `git push` runs `ci-job pre-push` first; never sets
//!              core.hooksPath (hooks.rs)
//!   doctor     OK/MISSING per tool the local CI needs; non-zero on a required miss (doctor.rs)
//!   setup      install-hooks, then doctor

mod act;
mod bench;
mod case_guard;
mod ci_job;
mod doc_counts;
mod doc_foundation;
mod doctor;
mod env_guard;
mod exact_pins;
mod foundation;
mod hooks;
mod owned_pins;
mod prepush;
mod reclaim;
mod size;
mod test_doubles_guard;
mod workflow_drift;

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

/// Line-coverage floor enforced by the gate. A hard failure below this.
const COVERAGE_FLOOR: u32 = 70;

fn main() -> Result<()> {
    let task = std::env::args().nth(1);
    match task.as_deref() {
        Some("ci") => ci(),
        Some("fmt") => fmt(),
        Some("lint") => lint(),
        Some("test") => {
            test()?;
            Ok(())
        }
        Some("coverage") => coverage(),
        Some("doctests") => doctests(),
        Some("size") => size::size(&workspace_root()),
        Some("env-guard") => env_guard::check(&workspace_root()),
        Some("test-doubles-guard") => test_doubles_guard::check(&workspace_root()),
        Some("exact-pins") => exact_pins::check(&workspace_root()),
        Some("doc-counts") => doc_counts::check(&workspace_root()),
        Some("doc-foundation") => doc_foundation::check(&workspace_root()),
        Some("owned-pins") => owned_pins::check(&workspace_root()),
        Some("foundation") => foundation::check(
            &workspace_root(),
            &std::env::args().skip(2).collect::<Vec<_>>(),
        ),
        // Report-only unless `--execute`; even then it deletes nothing (see reclaim docs).
        Some("reclaim") => reclaim::reclaim(
            &workspace_root(),
            std::env::args().any(|a| a == "--execute"),
        ),
        Some("bench") => bench::bench(
            &workspace_root(),
            &std::env::args().skip(2).collect::<Vec<_>>(),
        ),
        Some("ci-job") => ci_job::run(
            &workspace_root(),
            &std::env::args().skip(2).collect::<Vec<_>>(),
        ),
        Some("install-hooks") => hooks::run(
            &workspace_root(),
            &std::env::args().skip(2).collect::<Vec<_>>(),
        ),
        Some("doctor") => doctor::run(&workspace_root()),
        Some("setup") => {
            hooks::run(&workspace_root(), &[])?;
            println!();
            doctor::run(&workspace_root())
        }
        other => {
            eprintln!(
                "unknown xtask '{}'.\nusage: cargo xtask \
                 <ci|fmt|lint|test|coverage|doctests|size|env-guard|test-doubles-guard|exact-pins\
                 |doc-counts|doc-foundation|owned-pins|foundation [nextest args]|reclaim [--execute]\
                 |bench --declaration <file> --run-dir <dir>|ci-job <job|all|changed|pre-push|release-check|list>\
                 |install-hooks [--uninstall]|doctor|setup>",
                other.unwrap_or("<none>")
            );
            std::process::exit(2);
        }
    }
}

/// The local aggregate merge gate; root hosted CI does not invoke this command.
fn ci() -> Result<()> {
    step("env-guard", || env_guard::check(&workspace_root()))?;
    step("test-doubles-guard", || {
        test_doubles_guard::check(&workspace_root())
    })?;
    step("exact-pins", || exact_pins::check(&workspace_root()))?;
    step("doc-counts", || doc_counts::check(&workspace_root()))?;
    step(
        "doc-foundation",
        || doc_foundation::check(&workspace_root()),
    )?;
    step("fmt --check", || {
        run("cargo", &["fmt", "--all", "--", "--check"])
    })?;
    step("clippy -D warnings", || {
        run(
            "cargo",
            &[
                "clippy",
                "--all-targets",
                "--all-features",
                "--workspace",
                "--",
                "-D",
                "warnings",
            ],
        )
    })?;
    step("test + coverage", coverage)?;
    step("doctests", doctests)?;
    step("size regression tripwire", || size::size(&workspace_root()))?;
    println!("\n\x1b[32m✔ cargo xtask ci: all gates green\x1b[0m");
    Ok(())
}

fn fmt() -> Result<()> {
    run("cargo", &["fmt", "--all"])
}

fn lint() -> Result<()> {
    run(
        "cargo",
        &[
            "clippy",
            "--all-targets",
            "--all-features",
            "--workspace",
            "--",
            "-D",
            "warnings",
        ],
    )
}

/// Run the test suite. Prefers `cargo-nextest`; degrades to `cargo test` with a loud SKIP
/// notice so a missing runner is never mistaken for a green coverage tier.
fn test() -> Result<bool> {
    if have_cargo_subcommand("nextest") {
        run(
            "cargo",
            &[
                "nextest",
                "run",
                "--workspace",
                "--all-features",
                "--no-fail-fast",
            ],
        )?;
        Ok(true)
    } else {
        eprintln!(
            "\x1b[33m⚠ cargo-nextest not installed — falling back to `cargo test`. \
             Install with `cargo install cargo-nextest` for the real gate.\x1b[0m"
        );
        // `cargo test` does not read nextest's default-filter; the foundation
        // suite's verdict is `cargo xtask foundation`, never a plain pass/fail.
        run(
            "cargo",
            &[
                "test",
                "--workspace",
                "--exclude",
                foundation::PACKAGE,
                "--all-features",
            ],
        )?;
        Ok(false)
    }
}

/// Run doctests. `cargo nextest` cannot execute them, so `compile_fail` seams — which prove an API
/// is unusable from an EXTERNAL crate — are invisible to every other tier of this gate.
fn doctests() -> Result<()> {
    run("cargo", &["test", "--doc", "--workspace"])
}

/// Enforce the line-coverage floor via `cargo-llvm-cov`. If it is not installed, run the
/// tests anyway (so correctness is still gated) and report coverage as SKIPPED.
fn coverage() -> Result<()> {
    if !have_cargo_subcommand("llvm-cov") {
        eprintln!(
            "\x1b[33m⚠ cargo-llvm-cov not installed — running tests WITHOUT the {COVERAGE_FLOOR}% \
             coverage floor. Coverage tier: SKIPPED (install `cargo install cargo-llvm-cov`).\x1b[0m"
        );
        test()?;
        return Ok(());
    }

    let runner = if have_cargo_subcommand("nextest") {
        "nextest"
    } else {
        "test"
    };
    // Collect coverage across the workspace, then enforce the floor on line coverage.
    // Foundation is excluded for both runners: `cargo test` ignores nextest's
    // default-filter, and its designed reds would fail this step either way.
    run(
        "cargo",
        &[
            "llvm-cov",
            "--no-report",
            "--workspace",
            "--exclude",
            foundation::PACKAGE,
            "--all-features",
            runner,
        ],
    )?;
    run(
        "cargo",
        &[
            "llvm-cov",
            "report",
            "--fail-under-lines",
            &COVERAGE_FLOOR.to_string(),
        ],
    )
    .with_context(|| format!("line coverage is below the {COVERAGE_FLOOR}% floor"))?;
    Ok(())
}

/// Print a labeled step banner, run it, and stop the gate on the first failure.
fn step(label: &str, f: impl FnOnce() -> Result<()>) -> Result<()> {
    println!("\n\x1b[1m▶ {label}\x1b[0m");
    f().with_context(|| format!("gate step failed: {label}"))
}

/// Run a command, inheriting stdio, and fail if it exits non-zero.
fn run(program: &str, args: &[&str]) -> Result<()> {
    let status = Command::new(program)
        .args(args)
        .status()
        .with_context(|| format!("failed to spawn `{program} {}`", args.join(" ")))?;
    if !status.success() {
        bail!("`{program} {}` exited with {status}", args.join(" "));
    }
    Ok(())
}

/// Resolves the workspace root: `xtask`'s own `CARGO_MANIFEST_DIR` is
/// `<root>/xtask`, so its parent is the root every gate scans from —
/// stable regardless of the caller's cwd (`cargo xtask` may run from any
/// workspace subdirectory).
fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask/ has a parent workspace root")
        .to_path_buf()
}

/// Probe whether a `cargo <sub>` subcommand is available without running the suite.
fn have_cargo_subcommand(sub: &str) -> bool {
    Command::new("cargo")
        .arg(sub)
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}
