//! Hylla gate runner (matklad `xtask` pattern).
//!
//! `cargo xtask ci` is the local aggregate merge gate. Its stages are the manifest guards
//! (unused and duplicate dependencies among them), fmt-check, clippy
//! with denied warnings, tests, the
//! coverage floor, doctests, and the size report, which never fails. It
//! intentionally shells out to the real cargo subcommands. Root hosted CI runs its own lint + nextest workflow
//! and does NOT invoke this aggregate command, so hosted CI-green does not establish local
//! coverage/size results.
//! Missing optional tooling (`cargo-nextest`, `cargo-llvm-cov`) degrades to a *reported SKIP*,
//! never a silent false PASS — per the project rule that a skipped tier must be visible.
//!
//! Subcommands:
//!
//! ```text
//!   ci         env-guard → test-doubles-guard → exact-pins → unused-deps → duplicate-deps
//!              → doc-counts → doc-foundation → tool-suites → fmt --check → clippy -D warnings
//!              → test+coverage (floor 70%) → doctests → tree-leaks → size (report only)
//!   fmt        cargo fmt --all
//!   fmt-manifest <Cargo.toml>
//!              cargo fmt --check on one manifest the workspace excludes, behind the rustfmt proof
//!   lint       cargo clippy --all-targets --all-features -- -D warnings
//!   test       cargo nextest run (fallback: cargo test)
//!   coverage   cargo llvm-cov ... then a JSON report judged against the 70% floor; a refused
//!              profile is named as a merge failure, never as a shortfall (coverage.rs)
//!   doctests   cargo test --doc --workspace (nextest cannot run doctests)
//!   size       release-build hylla-cli; REPORT its size and the biggest growth by crate, never fail
//!   feature-checks
//!              cargo check hylla-fe-api with each declared feature alone, and none
//!   unused-deps
//!              cargo-shear over every Cargo graph: a declared but unused dependency fails
//!              unless ignored with a reason in that manifest's cargo-shear metadata
//!   duplicate-deps
//!              cargo-deny bans per graph: two versions of one crate fail unless listed with a reason
//!   env-guard  deny std::env::var/vars reads outside hylla-config (INV-010)
//!   test-doubles-guard
//!              deny any non-[dev-dependencies] edge enabling the `test-doubles` feature
//!   tree-leaks fail on any `*.profraw` or nested `.hylla/` dir a run left in the source tree
//!   exact-pins deny a dependency requirement that admits more than one version, in the
//!              Cargo tree AND the package.json tree
//!   doc-counts the §10 crate table (docs/constitution/crates.md) must match the workspace (DL-203)
//!   doc-foundation
//!              HYLLA/SPEC/plan state DL-348's ingest model and its credit, minus superseded text
//!   tool-suites
//!              every .claude/tools/*_test.py under the pinned python3; local only, hosted CI
//!              runs the hook suites in `ci-job lint` instead (tool_suites.rs, DL-533 item 5)
//!   licences  [--check] write the About page's open-source licence lists (Rust + npm) from
//!              cargo metadata and pnpm; `--check` fails when the committed file is stale
//!   owned-pins deny a git dep we own being pinned behind its newest upstream release tag.
//!              NETWORK-BOUND, so it is deliberately not part of `ci`.
//!   foundation run hylla-foundation; fail unless its failures are exactly KNOWN_RED.txt.
//!              Needs the declared language servers on PATH, so it is not part of `ci`.
//!   reclaim    report target/ + gate-dir disk use; `--execute` runs Cargo-native reclaims (DL-167)
//!   bench      --declaration <file> --run-dir <dir>: declared retrieval benchmark into a
//!              fresh run directory (hashes, hardware, commit, raw TREC run, metrics)
//!   ci-job     <job|all|changed|pre-push|release-check|list>: exactly the checks a hosted CI
//!              job runs (ci_job.rs); `changed` runs the jobs the gate map selects for the change
//!              set; `pre-push` runs them on a clean checkout of the pushed commit, adding the
//!              Linux jobs in act for Linux-only changes; `release-check` runs every job, Linux
//!              ones in act
//!   doctor     OK/MISSING per tool the local CI needs; non-zero on a required miss (doctor.rs)
//!   gate-plan  [--base <rev>] [--path <p>...] [--shell [--heavy <tiers|all>] | --github-output
//!              [--event <e>]]: the one change map (DL-440, DL-676) — which gate tiers and hosted
//!              CI jobs the change set since the merge-base can affect, every skip named;
//!              `--path` asks about named paths instead; `--shell` prints the assignments the
//!              §2.1 recipe evaluates; `--github-output` prints the `changes` job's outputs;
//!              `--backend --path <p>...` prints `shared` or `lane`, the prebuilt-binaries answer
//!              `lanes.py gate-backend` asks for (gate_map.rs); `--shell` skips a tier a passing
//!              gate ran on the same clean tree (`--no-stamps` runs it), and `--record` is how
//!              the recipe records such a pass (gate_stamp.rs, DL-676 item 4)
//!   gate-flakes <vitest-app|vitest-mobile|e2e> --run <dir> --keep-in <dir> [-- <vitest args>]
//!              | real-app --run <dir> --keep-in <dir> --filter <set> --junit <path> -- <nextest>
//!              | note --run <dir> | load <label>: one recipe step under DL-600's load-flake
//!              rule — failed tests from the tool's reports, each timeout (or its whole serial
//!              group) re-run alone twice, anything else real; `note` prints the verdict's
//!              `(N flakes re-run: ...)`; `load` prints the machine's load (gate_flakes.rs)
//!   gate-run record ... | fix-plan --after <digest> | accept --run <digest>: the schema-3 gate-run
//!              payload; `record` writes one per run, `fix-plan` says what a fix run on top of one
//!              must re-run, `accept` checks a run and its whole chain cover this tree;
//!              `prune [--dry-run]` removes the payloads and stamps no live commit reaches
//!              (gate_run.rs)
//!   constitution <check|seal|install|hook> [--root <dir>]: the contributor constitutions and
//!              skills from constitutions/hylla.json; `install` writes only on a typed `yes`, and
//!              `hook` is the SessionStart hook that loads the role XTASK_ROLE names (constitution.rs)
//!   perf-terminals --job <job> --out <result.json> [--spec <spec.json>] [--counts <n,n,...>]
//!              launch the job's lane app in the background, open the declared terminal counts
//!              with a declared workload plus idle controls, record CPU, RSS, wakeups, frames,
//!              IPC and render counters (each unreadable one with its reason), release the app
//!              and write one JSON result. Run it through `lanes.py run <job> --` (perf_terminals)
//! ```

mod act;
mod action_pins;
mod advisory_ignores;
mod bench;
mod board_prepared;
mod cargo_delta;
mod case_guard;
mod ci_job;
mod constitution;
mod coverage;
mod dep_hygiene;
mod dependency_guard;
mod doc_counts;
mod doc_foundation;
mod doctor;
mod env_guard;
mod exact_pins;
mod feature_checks;
mod fmt_gate;
mod foundation;
mod gate_flakes;
mod gate_map;
mod gate_run;
mod gate_stamp;
mod licences;
mod no_fonts;
mod owned_pins;
mod perf_terminals;
mod prepush;
mod reclaim;
mod size;
mod test_doubles_guard;
mod tool_suites;
mod tree_leaks;
mod ts_imports;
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
        Some("board-prepared") => board_prepared::cli(
            &workspace_root()?,
            &std::env::args().skip(2).collect::<Vec<_>>(),
        ),
        Some("fmt") => fmt(),
        Some("fmt-manifest") => {
            let args: Vec<String> = std::env::args().skip(2).collect();
            match args.as_slice() {
                [manifest] => fmt_gate::check_manifest(&workspace_root()?, manifest),
                _ => bail!(
                    "cargo xtask fmt-manifest takes one manifest path, not {args:?}\n\
                     usage: cargo xtask fmt-manifest <Cargo.toml>"
                ),
            }
        }
        Some("lint") => lint(),
        Some("test") => {
            test()?;
            Ok(())
        }
        Some("coverage") => coverage(),
        Some("doctests") => doctests(),
        Some("size") => size::size(&workspace_root()?),
        Some("feature-checks") => feature_checks::check(&workspace_root()?),
        Some("env-guard") => env_guard::check(&workspace_root()?),
        Some("test-doubles-guard") => test_doubles_guard::check(&workspace_root()?),
        Some("tree-leaks") => tree_leaks::check(&workspace_root()?),
        Some("exact-pins") => exact_pins::check(&workspace_root()?),
        Some("no-fonts") => {
            let args: Vec<String> = std::env::args().skip(2).collect();
            match args.as_slice() {
                [] => no_fonts::check(&workspace_root()?),
                [flag] if flag == "--built" => no_fonts::built(&workspace_root()?),
                _ => anyhow::bail!("usage: cargo xtask no-fonts [--built]"),
            }
        }
        Some("unused-deps") => dep_hygiene::unused(&workspace_root()?),
        Some("duplicate-deps") => dep_hygiene::duplicates(&workspace_root()?),
        Some("doc-counts") => doc_counts::check(&workspace_root()?),
        Some("doc-foundation") => doc_foundation::check(&workspace_root()?),
        Some("tool-suites") => tool_suites::cli(
            &workspace_root()?,
            &std::env::args().skip(2).collect::<Vec<_>>(),
        ),
        Some("owned-pins") => owned_pins::check(&workspace_root()?),
        Some("licences") => {
            let args: Vec<String> = std::env::args().skip(2).collect();
            match args.as_slice() {
                [] => licences::generate(&workspace_root()?),
                [flag] if flag == "--check" => licences::check(&workspace_root()?),
                _ => anyhow::bail!(
                    "cargo xtask licences takes only --check, not {args:?}\n\
                     usage: cargo xtask licences [--check]"
                ),
            }
        }
        Some("foundation") => foundation::check(
            &workspace_root()?,
            &std::env::args().skip(2).collect::<Vec<_>>(),
        ),
        // Report-only unless `--execute`; even then it deletes nothing (see reclaim docs).
        Some("reclaim") => reclaim::reclaim(
            &workspace_root()?,
            std::env::args().any(|a| a == "--execute"),
        ),
        Some("bench") => bench::bench(
            &workspace_root()?,
            &std::env::args().skip(2).collect::<Vec<_>>(),
        ),
        Some("ci-job") => ci_job::run(
            &workspace_root()?,
            &std::env::args().skip(2).collect::<Vec<_>>(),
        ),
        Some("doctor") => doctor::run(&workspace_root()?),
        Some("constitution") => constitution::run(
            &std::env::args().skip(2).collect::<Vec<_>>(),
            workspace_root,
        ),
        Some("gate-plan") => gate_map::run(
            &workspace_root()?,
            &std::env::args().skip(2).collect::<Vec<_>>(),
        ),
        Some("gate-flakes") => gate_flakes::run(
            &workspace_root()?,
            &std::env::args().skip(2).collect::<Vec<_>>(),
        ),
        Some("perf-terminals") => perf_terminals::run(
            &workspace_root()?,
            &std::env::args().skip(2).collect::<Vec<_>>(),
        ),
        Some("gate-run") => gate_run::run(
            &workspace_root()?,
            &std::env::args().skip(2).collect::<Vec<_>>(),
        ),
        other => {
            eprintln!(
                "unknown xtask '{}'.\nusage: cargo xtask \
                 <ci|fmt|fmt-manifest <Cargo.toml>|lint|test|coverage|doctests|size|feature-checks|env-guard|test-doubles-guard|tree-leaks\
                 |exact-pins|unused-deps|duplicate-deps|doc-counts|doc-foundation\
                 |tool-suites [--run <dir> --keep-in <dir>]|owned-pins\
                 |licences [--check]|foundation [nextest args]|reclaim [--execute]\
                 |bench --declaration <file> --run-dir <dir>|ci-job <job|all|changed|pre-push|release-check|list>\
                 |doctor|gate-plan [--base <rev>] [--path <p>...] [--shell [--heavy <tiers|all>] \
                 | --github-output [--event <e>]] | --backend [--path <p>...]\
                 |gate-flakes <vitest-app|vitest-mobile|e2e|note> --run <dir> [--keep-in <dir>] [-- <args>] \
                 | gate-flakes real-app --run <dir> --keep-in <dir> --filter <set> --junit <path> \
                 -- <nextest command> | gate-flakes load <label>\
                 |gate-run <record --run <dir> --gate <name> --tree <id> --passed <tiers> --failed <tiers> \
                 [--after <digest>] [--heavy <tiers|all>] [--base <rev>] | fix-plan --after <digest> \
                 [--heavy <tiers|all>] [--base <rev>] | accept --run <digest> [--base <rev>] \
                 [--heavy <tiers|all>] [--head <commit>] | prune [--dry-run]>|constitution <check|seal|install|hook> [--root <dir>]\
                 |perf-terminals --job <job> --out <result.json> [--spec <spec.json>] [--counts <n,n>]>",
                other.unwrap_or("<none>")
            );
            std::process::exit(2);
        }
    }
}

/// One `cargo xtask ci` step: its banner label, and the check it runs against the workspace root.
type CiStep = (&'static str, fn(&Path) -> Result<()>);

/// The local aggregate merge gate's steps, in the order they run. A list rather than a sequence
/// of calls, so a test can see which checks the gate holds and where.
fn ci_steps() -> Vec<CiStep> {
    vec![
        ("env-guard", env_guard::check),
        ("test-doubles-guard", test_doubles_guard::check),
        ("exact-pins", exact_pins::check),
        // Every ignore's reason, then cargo-shear over every graph (DL-401 item 2).
        ("unused-deps", dep_hygiene::unused),
        ("duplicate-deps", dep_hygiene::duplicates),
        ("doc-counts", doc_counts::check),
        ("doc-foundation", doc_foundation::check),
        ("constitution check", constitution::check),
        ("tool-suites", tool_suites::check),
        ("fmt --check", fmt_gate::check),
        ("clippy -D warnings", |_| {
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
        }),
        ("test + coverage", |_| coverage()),
        ("doctests", |_| doctests()),
        // After every suite, since any of them could have written into the tree.
        ("tree-leaks", tree_leaks::check),
        ("size report", size::size),
    ]
}

/// The local aggregate merge gate; root hosted CI does not invoke this command.
fn ci() -> Result<()> {
    let root = workspace_root()?;
    for (label, check) in ci_steps() {
        step(label, || check(&root))?;
    }
    println!("\n\x1b[32m✔ cargo xtask ci: all gates green\x1b[0m");
    Ok(())
}

fn fmt() -> Result<()> {
    fmt_gate::format(&workspace_root()?)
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
    let args = ["llvm-cov", "report", "--json", "--summary-only"];
    let out = Command::new("cargo")
        .args(args)
        .output()
        .with_context(|| format!("failed to spawn `cargo {}`", args.join(" ")))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    eprint!("{stderr}");
    let percent = coverage::judge(
        out.status.success(),
        &out.status.to_string(),
        &stdout,
        &stderr,
        COVERAGE_FLOOR,
    )?;
    println!("line coverage {percent:.2}% (floor {COVERAGE_FLOOR}%)");
    Ok(())
}

/// Print a labeled step banner, run it, and stop the gate on the first failure.
fn step(label: &str, f: impl FnOnce() -> Result<()>) -> Result<()> {
    println!("\n\x1b[1m▶ {label}\x1b[0m");
    f().with_context(|| format!("gate step failed: {label}"))
}

/// Run a command, inheriting stdio, and fail if it exits non-zero.
fn run(program: &str, args: &[&str]) -> Result<()> {
    if board_prepared::required(program, args) {
        let root = workspace_root()?;
        let mut consumer = Command::new(program);
        consumer.args(args).current_dir(&root);
        return board_prepared::run(
            &root,
            "base,tenfold",
            board_prepared::PREPARE_SECONDS,
            &mut consumer,
        );
    }
    let status = Command::new(program)
        .args(args)
        .status()
        .with_context(|| format!("failed to spawn `{program} {}`", args.join(" ")))?;
    if !status.success() {
        bail!("`{program} {}` exited with {status}", args.join(" "));
    }
    Ok(())
}

#[cfg(test)]
fn test_package_dir() -> &'static str {
    static ROOT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| {
        let root = std::env::var("CARGO_MANIFEST_DIR")
            .expect("test runner must supply CARGO_MANIFEST_DIR");
        assert!(
            Path::new(&root).is_absolute(),
            "CARGO_MANIFEST_DIR must be absolute"
        );
        root
    })
}

/// A gate grades its runtime checkout, not the tree that built its executable.
fn workspace_root() -> Result<PathBuf> {
    let cwd = std::env::current_dir().context("reading the current directory")?;
    workspace_root_from(&cwd)
}

/// The nearest ancestor of `start` (itself included) whose `Cargo.toml` declares `[workspace]`
/// and holds the `xtask/` this gate belongs to. `git` runs a pre-push hook from the root of the
/// pushing working tree, and `cargo xtask` may run from any subdirectory, so the walk is what
/// makes both land on the same root.
///
/// It stops at the repository, so a tree carrying no workspace of its own is never answered with
/// an unrelated one above it. An absent manifest is an ordinary negative; one that exists and
/// cannot be read or parsed stops the walk LOUDLY, because continuing would either scan the wrong
/// tree or report a missing root, and neither names the real cause.
fn workspace_root_from(start: &Path) -> Result<PathBuf> {
    for dir in start.ancestors() {
        let manifest = dir.join("Cargo.toml");
        match std::fs::read_to_string(&manifest) {
            Ok(text) => {
                let doc = text
                    .parse::<toml::Table>()
                    .with_context(|| format!("parsing {}", manifest.display()))?;
                if doc.contains_key("workspace") && dir.join("xtask/Cargo.toml").is_file() {
                    return Ok(dir.to_path_buf());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("reading {}", manifest.display())),
        }
        if dir.join(".git").exists() {
            break;
        }
    }
    bail!(
        "no workspace root at or above {} (the walk stops at the repository): no directory holds \
         a Cargo.toml with [workspace] alongside an xtask/",
        start.display()
    )
}

/// Probe whether a `cargo <sub>` subcommand is available without running the suite.
///
/// The version must be PRINTED, not merely exited-zero: a cargo shim whose real binary dies on
/// load reports success with empty stdout, and treating that as present hands the gate a tool that
/// cannot run.
pub(crate) fn have_cargo_subcommand(sub: &str) -> bool {
    Command::new("cargo")
        .arg(sub)
        .arg("--version")
        .stderr(std::process::Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success() && !String::from_utf8_lossy(&o.stdout).trim().is_empty())
}

#[cfg(test)]
mod ci_tests {
    use super::*;

    /// The leak check runs after every suite, since any of them could write into the tree, and it
    /// is the real check: a step swapped for another function is as red as one deleted.
    #[test]
    fn ci_runs_the_tree_leak_check_after_every_suite() {
        let steps = ci_steps();
        let at = |label: &str| {
            steps
                .iter()
                .position(|(l, _)| *l == label)
                .unwrap_or_else(|| panic!("cargo xtask ci has no {label:?} step"))
        };
        let leaks = at("tree-leaks");
        for suite in ["test + coverage", "doctests"] {
            assert!(at(suite) < leaks, "tree-leaks runs before {suite}");
        }
        assert!(
            tree_leaks::behaves_as_the_leak_check(steps[leaks].1),
            "the tree-leaks step does not run the leak check"
        );
    }

    /// DL-533 item 5: the `.claude/tools` suites run in the local gate, and it is the real step.
    #[test]
    fn ci_runs_the_tool_suites() {
        let steps = ci_steps();
        let (_, check) = steps
            .iter()
            .find(|(l, _)| *l == "tool-suites")
            .expect("cargo xtask ci has no tool-suites step");
        assert!(
            std::ptr::fn_addr_eq(*check, tool_suites::check as fn(&Path) -> Result<()>),
            "the tool-suites step does not run tool_suites::check"
        );
    }

    /// DL-401 item 2: an unused dependency fails a gate. The step reads manifests and source
    /// only, so it runs with the other manifest guards, before anything builds.
    #[test]
    fn ci_runs_the_unused_dependency_check_before_the_build() {
        let steps = ci_steps();
        let at = |label: &str| steps.iter().position(|(l, _)| *l == label);
        let unused = at("unused-deps").expect("cargo xtask ci has no unused-deps step");
        assert!(unused < at("clippy -D warnings").unwrap());
        assert!(
            at("unused-dep ignore reasons").is_none(),
            "the reasons check runs inside unused-deps; a second copy runs it twice"
        );
    }

    /// The constitution document is validated, digest and budget included, on every gate run. It
    /// reads files only, so it runs with the doc checks, before anything builds.
    #[test]
    fn ci_runs_the_constitution_check_before_the_build() {
        let steps = ci_steps();
        let at = |label: &str| steps.iter().position(|(l, _)| *l == label);
        let step = at("constitution check").expect("cargo xtask ci has no constitution check step");
        assert!(
            std::ptr::fn_addr_eq(
                steps[step].1,
                constitution::check as fn(&Path) -> Result<()>
            ),
            "the constitution check step does not run constitution::check"
        );
        assert!(step < at("clippy -D warnings").unwrap());
    }
}

#[cfg(test)]
mod env_namespace_tests {
    /// The product reads every `HYLLA_`-prefixed variable as configuration, and suites that pin
    /// a declared route refuse to run while one is set. A tooling knob under that prefix, set
    /// for a push, is inherited by every test the push spawns and fails them. Ranging over the
    /// sources keeps a new knob out of the prefix too.
    #[test]
    fn no_xtask_source_names_a_variable_in_the_product_namespace() {
        // Built from parts so this file does not contain the literal it hunts.
        let needle = format!("\"{}_", "HYLLA");
        let src = std::path::Path::new(crate::test_package_dir()).join("src");
        let mut read = 0;
        let mut found = Vec::new();
        for entry in std::fs::read_dir(&src).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            read += 1;
            let text = std::fs::read_to_string(&path).unwrap();
            for (n, line) in text.lines().enumerate() {
                // An escaped quote is fixture source text inside a string, not a name xtask reads.
                let opens_a_literal = line
                    .match_indices(&needle)
                    .any(|(at, _)| !line[..at].ends_with('\\'));
                if opens_a_literal {
                    found.push(format!("{}:{}: {}", path.display(), n + 1, line.trim()));
                }
            }
        }
        assert!(
            read > 10,
            "read only {read} sources under {}",
            src.display()
        );
        assert!(
            found.is_empty(),
            "name these XTASK_…:\n{}",
            found.join("\n")
        );
    }
}

#[cfg(test)]
mod root_tests {
    use super::*;

    /// `<dir>/Cargo.toml` with `[workspace]`, plus the `xtask/` that marks it as ours.
    fn workspace(dir: &Path) {
        std::fs::create_dir_all(dir.join("xtask")).unwrap();
        std::fs::write(
            dir.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/*\", \"xtask\"]\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("xtask/Cargo.toml"),
            "[package]\nname = \"xtask\"\n",
        )
        .unwrap();
    }

    /// A tree that did not build this binary still resolves to itself.
    #[test]
    fn the_root_is_the_tree_the_gate_runs_in_never_the_one_it_was_built_in() {
        let d = tempfile::tempdir().unwrap();
        let elsewhere = d.path().join("some-other-checkout");
        let deep = elsewhere.join("crates/hylla-model/src");
        std::fs::create_dir_all(&deep).unwrap();
        workspace(&elsewhere);

        let found = workspace_root_from(&deep).unwrap();
        assert_eq!(found, elsewhere, "the walk stopped somewhere else");
        assert_ne!(
            found,
            Path::new(crate::test_package_dir()).parent().unwrap(),
            "the root came from the build, not the run"
        );
    }

    /// A member manifest carries no `[workspace]`, so the walk passes through it.
    #[test]
    fn a_member_directory_is_never_mistaken_for_the_root() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("ws");
        let member = root.join("crates/hylla-model");
        std::fs::create_dir_all(&member).unwrap();
        workspace(&root);
        std::fs::write(
            member.join("Cargo.toml"),
            "[package]\nname = \"hylla-model\"\n",
        )
        .unwrap();
        assert_eq!(workspace_root_from(&member).unwrap(), root);
    }

    /// An excluded shell declares its own `[workspace]`; without the `xtask/` marker the walk
    /// would stop there and every gate would scan the wrong tree.
    #[test]
    fn an_excluded_shell_with_its_own_workspace_is_walked_past() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("ws");
        let shell = root.join("app/src-tauri");
        std::fs::create_dir_all(&shell).unwrap();
        workspace(&root);
        std::fs::write(
            shell.join("Cargo.toml"),
            "[workspace]\n\n[package]\nname = \"hylla-app\"\n",
        )
        .unwrap();
        assert_eq!(workspace_root_from(&shell).unwrap(), root);
    }

    #[test]
    fn a_tree_with_no_workspace_above_it_fails_loud_naming_the_directory() {
        let d = tempfile::tempdir().unwrap();
        let start = d.path().join("nowhere");
        std::fs::create_dir_all(&start).unwrap();
        std::fs::write(d.path().join(".git"), "gitdir: elsewhere\n").unwrap();
        let err = format!("{:#}", workspace_root_from(&start).unwrap_err());
        assert!(err.contains(&start.display().to_string()), "{err}");
    }

    /// A repository with no workspace of its own must not be answered with the workspace of
    /// whatever happens to sit above it on disk.
    #[test]
    fn the_walk_stops_at_the_repository_and_never_reaches_a_workspace_above_it() {
        let d = tempfile::tempdir().unwrap();
        workspace(d.path());
        let inner = d.path().join("vendored-repo");
        std::fs::create_dir_all(inner.join("src")).unwrap();
        std::fs::write(inner.join(".git"), "gitdir: elsewhere\n").unwrap();
        let err = format!("{:#}", workspace_root_from(&inner.join("src")).unwrap_err());
        assert!(
            err.contains(&inner.join("src").display().to_string()),
            "{err}"
        );
    }

    /// Reporting "no workspace root" over a manifest that is merely unparseable would name a
    /// cause that is not the real one.
    #[test]
    fn an_unparseable_manifest_is_reported_rather_than_walked_past() {
        let d = tempfile::tempdir().unwrap();
        let start = d.path().join("ws");
        std::fs::create_dir_all(&start).unwrap();
        std::fs::write(start.join("Cargo.toml"), "[workspace\n").unwrap();
        let err = format!("{:#}", workspace_root_from(&start).unwrap_err());
        assert!(err.contains("parsing"), "{err}");
        assert!(
            err.contains(&start.join("Cargo.toml").display().to_string()),
            "{err}"
        );
        assert!(!err.contains("no workspace root"), "{err}");
    }

    /// The same applies to a manifest that cannot be READ; only its absence is an ordinary
    /// negative.
    #[test]
    fn an_unreadable_manifest_is_reported_rather_than_walked_past() {
        let d = tempfile::tempdir().unwrap();
        let start = d.path().join("ws");
        std::fs::create_dir_all(start.join("Cargo.toml")).unwrap();
        let err = format!("{:#}", workspace_root_from(&start).unwrap_err());
        assert!(err.contains("reading"), "{err}");
        assert!(!err.contains("no workspace root"), "{err}");
    }
}
