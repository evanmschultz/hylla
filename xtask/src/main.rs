//! Hylla gate runner (matklad `xtask` pattern).
//!
//! `cargo xtask ci` is the local aggregate merge gate. Its stages are the manifest guards
//! (unused and duplicate dependencies among them), fmt-check, clippy
//! with denied warnings, tests, the
//! coverage floor, doctests, and the size report, which never fails. It
//! intentionally shells out to the real cargo subcommands. Local checks do not establish
//! hosted-platform coverage.
//! Missing optional tooling (`cargo-nextest`, `cargo-llvm-cov`) degrades to a *reported SKIP*,
//! never a silent false PASS — per the project rule that a skipped tier must be visible.
//!
//! Subcommands:
//!
//! ```text
//!   ci         env-guard → board-open-sites → test-doubles-guard → exact-pins → unused-deps
//!              → duplicate-deps → doc-counts → doc-foundation → self-ingest-shape
//!              → fmt --check → clippy -D warnings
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
//!   env-guard  deny std::env::var/vars reads outside hylla-config; every declared env name parses
//!   board-open-sites
//!              every production open of a graph file is in its inventory (board_open_sites.rs)
//!   test-doubles-guard
//!              deny any non-[dev-dependencies] edge enabling the `test-doubles` feature
//!   tree-leaks fail on any `*.profraw` or nested `.hylla/` dir a run left in the source tree
//!   test-apps-left
//!              fail on a test app a test run launched (`app.hylla.test.bg-*` from its copy,
//!              by `lsappinfo list`) that still runs after a 10 s settle and whose lock no
//!              live run holds; reports only, ends nothing; the last check of the
//!              tauri-suites and real-app jobs before tree-leaks (test_apps_left.rs)
//!   exact-pins deny a dependency requirement that admits more than one version, in the
//!              Cargo tree AND the package.json tree
//!   doc-counts the crate table (docs/constitution/crates.md) must match the workspace
//!   doc-foundation
//!              the constitution's detail files and the plan state the ingest model and
//!              its credit, minus superseded text
//!   self-ingest-shape
//!              the tree holds every path hylla-ingest's self-ingest test builds, and no
//!              `.hylla/ingest-ignore` pattern leaves out an app crate's Rust
//!              (self_ingest_shape.rs)
//!   licences  [--check] write the About page's open-source licence lists (Rust + npm) from
//!              cargo metadata and pnpm; `--check` fails when the committed file is stale
//!   owned-pins deny a git dep we own being pinned behind its newest upstream release tag.
//!              NETWORK-BOUND, so it is deliberately not part of `ci`.
//!   foundation run hylla-foundation; fail unless its failures are exactly KNOWN_RED.txt.
//!              Needs the declared language servers on PATH, so it is not part of `ci`.
//!   reclaim    report target/ + gate-dir disk use; `--execute` runs Cargo-native reclaims
//!   ci-job     <job|all|changed|nightly|release-check|list>: local check groups (ci_job.rs);
//!              `changed` runs the groups the gate map selects for the change set, less
//!              `e2e`; `nightly` runs `e2e`, `real-app`, `timing`, `hook-suites` and `docs` on
//!              HEAD whatever changed;
//!              `release-check` runs all per-push groups on this host
//!   doctor     OK/MISSING per tool the local CI needs; non-zero on a required miss (doctor.rs)
//!   object-prune <target-dir> [--profile debug] [--max-age-hours N] [--delete]
//!              report the units in deps/, .fingerprint/ and build/ no build used for 24 hours
//!              (XTASK_OBJECT_MAX_AGE_HOURS); only `--delete` removes them (object_prune.rs)
//!   build-trim <build folder> [--delete]
//!              the two limits on one cargo build folder, under cargo's locks: saved compile
//!              state (XTASK_INCREMENTAL_CAP_GIB, 15; 40 in the gate's checkout) and, per group
//!              of one target's builds, the newest XTASK_OBJECT_KEEP_PER_CRATE (3) units of build
//!              output by write time, with the units those were built on; a dry run unless
//!              `--delete`; every `ci-job` run applies both for real at its end, and all but
//!              the saved-state size limit at its start (build_trim.rs)
//!   build-empty <folder>... [--delete] [--skip-busy] [--main-build]
//!              free whole build folders on the two build volumes, or one top-level folder of
//!              one: a lane's is emptied and keeps its owner marker, a stray one is removed;
//!              refuses the tools', the stable build's and sccache's folders, open files and a
//!              held cargo lock; a dry run unless `--delete`; exit 77 when any is refused;
//!              `--skip-busy` skips a folder a cargo lock or an open file holds; the main
//!              checkout's warm build only with `--main-build` (build_empty.rs)
//!   board-db-report <path>
//!              read-only report on a COPY of work.db: pages, dbstat by table and index, nodes
//!              by kind, edges by relation, embeddings, integrity checks; refuses the app's
//!              data and backups folders (board_db_report.rs)
//!   gate-plan  [--base <rev>] [--path <p>...] [--shell [--heavy <tiers|all>] | --github-output
//!              [--event <e>] [--carry <pull request head> | --since-green [--merged]]]: the one change
//!              map — which gate tiers and ci-job jobs the change set since the merge-base can
//!              affect, every skip named; `--path` asks about named paths instead; `--shell`
//!              prints the assignments the gate recipe evaluates; `--github-output` prints the
//!              job selection as key=value; `--carry` leaves out what an earlier run of the same
//!              pull request passed (gate_map/carry.rs); `--since-green` plans a push to main
//!              from its newest green run (gate_map/push_base.rs), and `--merged` skips the
//!              macOS jobs the merged pull request's run passed on the same files
//!              (gate_map/merged.rs);
//!              `--backend --path <p>...` prints `shared` or `lane`, the prebuilt-binaries answer
//!              (gate_map.rs); `--shell` skips a tier a passing
//!              gate ran on the same clean tree (`--no-stamps` runs it), and `--record` is how
//!              the recipe records such a pass (gate_stamp.rs)
//!   gate-flakes <vitest-app|vitest-mobile|e2e> --run <dir> --keep-in <dir> [-- <vitest args>]
//!              | real-app --run <dir> --keep-in <dir> --filter <set> --junit <path> -- <nextest>
//!              | note --run <dir> | load <label>: one recipe step under the load-flake
//!              rule — failed tests from the tool's reports, each timeout (or its whole serial
//!              group) re-run alone twice, anything else real; `note` prints the verdict's
//!              `(N flakes re-run: ...)`; `load` prints the machine's load (gate_flakes.rs)
//!   gate-run record ... | fix-plan --after <digest> | accept --run <digest>: the schema-3 gate-run
//!              payload; `record` writes one per run, `fix-plan` says what a fix run on top of one
//!              must re-run, `accept` checks a run and its whole chain cover this tree;
//!              `prune [--dry-run]` removes the payloads and stamps no live commit reaches
//!              (gate_run.rs)
//!   constitution <check|seal|install|hook> [--root <dir>]: the contributor constitutions and
//!              skills from .hylla/constitutions.json; `install` writes only on a typed `yes`, and
//!              `hook` loads the role HYLLA_AGENT_TYPE names (XTASK_ROLE only when absent)
//!   gate-proof [--docs-only | --install-script | --tooling | --classify] <commit> | --hosted <host/owner/name>
//!              <commit>: one line on whether the commit may land: a changed-job receipt for its
//!              exact tree on a base it holds, only the paths of the named set changed, or with
//!              `--hosted` a passing `gate` check of the hosted gate's pull request run on the
//!              exact commit; exit 0 lands, 1 does not, 3 the hosted gate has no verdict yet;
//!              `--classify` names the class (docs, install-script, tooling or hosted) of the
//!              commit's changed paths instead (gate_proof.rs)
//!   gate-overlap --main <path>... --branch <path>...: one line on whether what main changed since
//!              a pull request's head meets the pull request's own change where the hosted gate
//!              judges them: `none`, or `overlap` and the crates or parts both reach; `lane land
//!              --hosted` refuses to merge on such an overlap (gate_overlap.rs)
//!   stand-ins  [--manifest-path app/src-tauri/Cargo.toml]: build the stand-in programs
//!              hylla-test-support starts for other crates' tests, with the very cargo build
//!              the first such test would run, so none compiles inside its time limit
//!              (stand_ins.rs)
//!   heavy-run  --holder <name> [--wait] -- <program> [args...] | --status: run one heavy command
//!              under the first free of the builders' two turn locks in the folder
//!              `.hylla/heavy-run.toml` declares; refuses when that file or its `lock_root` is
//!              missing or wrong; among holders that never remove a lock they do not hold,
//!              releases only the lock it took
//!              (heavy_run.rs)
//!   nightly-timer <install [--holder <operator>]|remove|status>: the launchd timer that hands
//!              `heavy run-job nightly` to the run service every other night (nightly_timer.rs)
//!   explain-serve [--port 8765] [--lan] [--root <folder>]: serve the explainer pages of the main
//!              checkout's `.hylla/explain/site` to a browser, with an index of their `meta.json`;
//!              127.0.0.1 alone unless `--lan` (explain_serve.rs)
//!   version-set [--shared <x.y.z|next>] [--phone <x.y.z|next>]: set every place that carries the
//!              shared version, or the phone app's, in place; refuses and writes nothing when the
//!              places disagree or version_bump.rs does not judge the shared edit a bump alone
//!              (version_set.rs)
//! ```

mod advisory_ignores;
mod board_db_report;
mod board_open_sites;
mod build_empty;
mod build_trim;
mod cargo_delta;
mod case_guard;
mod check_mine;
mod ci_job;
mod constitution;
mod coverage;
mod dep_hygiene;
mod doc_counts;
mod doc_foundation;
mod doctor;
mod env_guard;
mod exact_pins;
mod explain_serve;
mod feature_checks;
mod fmt_gate;
mod foundation;
mod gate_checkout;
mod gate_flakes;
mod gate_map;
mod gate_overlap;
mod gate_proof;
mod gate_run;
mod gate_stamp;
mod incremental_cap;
mod job_log;
mod job_times;
#[cfg(target_os = "macos")]
mod lane_cleanup;
mod licences;
#[cfg(test)]
mod module_lines;
mod nightly_timer;
mod no_fonts;
mod object_prune;
mod owned_pins;
mod pinned_python;
mod reclaim;
mod scratch;
mod self_ingest_shape;
mod size;
mod stand_ins;
mod test_apps_left;
mod test_doubles_guard;
#[cfg(test)]
mod test_programs;
mod tree_leaks;
mod ts_imports;
mod version_bump;
mod version_set;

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
        Some("board-open-sites") => board_open_sites::check(&workspace_root()?),
        Some("test-doubles-guard") => test_doubles_guard::check(&workspace_root()?),
        Some("tree-leaks") => tree_leaks::check(&workspace_root()?),
        Some("test-apps-left") => test_apps_left::check("run by hand"),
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
        Some("self-ingest-shape") => self_ingest_shape::check(&workspace_root()?),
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
        Some("ci-job") => ci_job::run(
            &workspace_root()?,
            &std::env::args().skip(2).collect::<Vec<_>>(),
        ),
        Some("doctor") => doctor::run(&workspace_root()?),
        Some("nightly-timer") => nightly_timer::run(
            &workspace_root()?,
            &std::env::args().skip(2).collect::<Vec<_>>(),
        ),
        Some("object-prune") => object_prune::run(&std::env::args().skip(2).collect::<Vec<_>>()),
        #[cfg(target_os = "macos")]
        Some("lane-cleanup") => std::process::exit(lane_cleanup::run(
            &workspace_root()?,
            &std::env::args().skip(2).collect::<Vec<_>>(),
        )?),
        Some("build-trim") => build_trim::run(
            &workspace_root()?,
            &std::env::args().skip(2).collect::<Vec<_>>(),
        ),
        // The verdict is the exit code (77 a refusal), so it leaves through `exit`, not `Result`.
        Some("build-empty") => std::process::exit(build_empty::run(
            &std::env::args().skip(2).collect::<Vec<_>>(),
        )?),
        Some("board-db-report") => {
            board_db_report::run(&std::env::args().skip(2).collect::<Vec<_>>())
        }
        Some("constitution") => constitution::run(
            &std::env::args().skip(2).collect::<Vec<_>>(),
            workspace_root,
        ),
        Some("stand-ins") => stand_ins::run(
            &workspace_root()?,
            &std::env::args().skip(2).collect::<Vec<_>>(),
        ),
        // The verdict is the exit code, so it leaves through `exit`, not `Result`.
        Some("check-mine") => std::process::exit(check_mine::run(
            &workspace_root()?,
            &std::env::args().skip(2).collect::<Vec<_>>(),
        )?),
        Some("gate-plan") => gate_map::run(
            &workspace_root()?,
            &std::env::args().skip(2).collect::<Vec<_>>(),
        ),
        Some("gate-flakes") => gate_flakes::run(
            &workspace_root()?,
            &std::env::args().skip(2).collect::<Vec<_>>(),
        ),
        Some("gate-run") => gate_run::run(
            &workspace_root()?,
            &std::env::args().skip(2).collect::<Vec<_>>(),
        ),
        // The verdict is the exit code, so it leaves through `exit`, not `Result`.
        Some("gate-proof") => std::process::exit(gate_proof::run(
            &workspace_root()?,
            &std::env::args().skip(2).collect::<Vec<_>>(),
        )?),
        Some("gate-overlap") => gate_overlap::run(
            &workspace_root()?,
            &std::env::args().skip(2).collect::<Vec<_>>(),
        ),
        Some("version-set") => version_set::run(
            &workspace_root()?,
            &std::env::args().skip(2).collect::<Vec<_>>(),
        ),
        Some("explain-serve") => explain_serve::run(
            &workspace_root()?,
            &std::env::args().skip(2).collect::<Vec<_>>(),
        ),
        // The run's own exit code is the program's, so it leaves through `exit`, not `Result`.
        Some("heavy-run") => std::process::exit(xtask::heavy_run::run(
            &workspace_root()?,
            &std::env::args().skip(2).collect::<Vec<_>>(),
        )?),
        other => {
            eprintln!(
                "unknown xtask '{}'.\nusage: cargo xtask \
                 <ci|fmt|fmt-manifest <Cargo.toml>|lint|test|coverage|doctests|size|feature-checks|env-guard|board-open-sites|test-doubles-guard|tree-leaks|test-apps-left\
                 |exact-pins|unused-deps|duplicate-deps|doc-counts|doc-foundation\
                 |owned-pins|self-ingest-shape\
                 |licences [--check]|foundation [nextest args]|reclaim [--execute]\
                 |ci-job <job|all|changed|release-check|list>\
                 |doctor|object-prune <target-dir> [--profile debug] [--max-age-hours N] [--delete]\
                 |build-trim <build folder> [--delete]|build-empty <folder>... [--delete] [--skip-busy] [--main-build]\
                 |board-db-report <path>|gate-plan [--base <rev>] [--path <p>...] [--shell [--heavy <tiers|all>] \
                 | --github-output [--event <e>] [--carry <pull request head> | --since-green]] | --backend [--path <p>...]\
                 |gate-flakes <vitest-app|vitest-mobile|e2e|note> --run <dir> [--keep-in <dir>] [-- <args>] \
                 | gate-flakes real-app --run <dir> --keep-in <dir> --filter <set> --junit <path> \
                 -- <nextest command> | gate-flakes load <label>\
                 |gate-run <record --run <dir> --gate <name> --tree <id> --passed <tiers> --failed <tiers> \
                 [--after <digest>] [--heavy <tiers|all>] [--base <rev>] | fix-plan --after <digest> \
                 [--heavy <tiers|all>] [--base <rev>] | accept --run <digest> [--base <rev>] \
                 [--heavy <tiers|all>] [--head <commit>] | prune [--dry-run]>|constitution <check|seal|install|hook> [--root <dir>]\
                 |gate-proof [--docs-only|--install-script|--tooling|--classify] <commit> | gate-proof --hosted <host/owner/name> <commit>\
                 |gate-overlap --main <path>... --branch <path>...\
                 |explain-serve [--port 8765] [--lan] [--root <folder>]\
                 |version-set [--shared <x.y.z|next>] [--phone <x.y.z|next>]\
                 |heavy-run --holder <name> [--wait] -- <program> [args...] | heavy-run --status\
                 |check-mine [--base <rev>] [--list] [--only <check>[,<check>...]]... [--fail-fast]\
                 |nightly-timer <install [--holder <operator>]|remove|status>>",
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
        ("board-open-sites", board_open_sites::check),
        ("test-doubles-guard", test_doubles_guard::check),
        ("exact-pins", exact_pins::check),
        // Every ignore's reason, then cargo-shear over every graph.
        ("unused-deps", dep_hygiene::unused),
        ("duplicate-deps", dep_hygiene::duplicates),
        ("doc-counts", doc_counts::check),
        ("doc-foundation", doc_foundation::check),
        ("self-ingest-shape", self_ingest_shape::check),
        ("constitution check", constitution::check),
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
/// notice so a missing runner is never mistaken for a green coverage tier. nextest runs this
/// checkout's profile ([`gate_checkout::nextest_profile`]).
fn test() -> Result<bool> {
    if have_cargo_subcommand("nextest") {
        let mut args = vec!["nextest", "run"];
        args.extend_from_slice(gate_checkout::nextest_profile(&workspace_root()?));
        args.extend_from_slice(&["--workspace", "--all-features", "--no-fail-fast"]);
        run("cargo", &args)?;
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
    // default-filter, and its designed reds would fail this step either way. nextest takes this
    // checkout's profile by its environment variable: llvm-cov reads `--profile` as cargo's.
    let args = [
        "llvm-cov",
        "--no-report",
        "--workspace",
        "--exclude",
        foundation::PACKAGE,
        "--all-features",
        runner,
    ];
    let mut collect = Command::new("cargo");
    collect.args(args);
    if let Some((key, value)) = gate_checkout::nextest_profile_env(&workspace_root()?) {
        collect.env(key, value);
    }
    let status = collect
        .status()
        .with_context(|| format!("failed to spawn `cargo {}`", args.join(" ")))?;
    if !status.success() {
        bail!("`cargo {}` exited with {status}", args.join(" "));
    }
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
/// and holds the `xtask/` this gate belongs to. `cargo xtask` may run from any subdirectory, so
/// the walk finds the same root from each of them.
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

    /// An unused dependency fails a gate. The step reads manifests and source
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

    /// The size report leaves the push gate but stays in `cargo xtask ci`, the before-a-release
    /// run, as its last step: it never fails, so nothing after it waits on it.
    #[test]
    fn ci_keeps_the_size_report_as_its_last_step() {
        let steps = ci_steps();
        let (label, check) = steps.last().expect("cargo xtask ci has steps");
        assert_eq!(*label, "size report");
        assert!(
            std::ptr::fn_addr_eq(*check, size::size as fn(&Path) -> Result<()>),
            "the last step does not run size::size"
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
    // “The xtask role is supposed to be hylla agent type ... No xtask naming.”
    // The hook's read is allowed, not a writable key or another product setting.
    fn hook_read(file: &std::ffi::OsStr, line: &str) -> bool {
        file == "constitution.rs"
            && line.trim()
                == "let (selector, value) = match std::env::var_os(\"HYLLA_AGENT_TYPE\") {"
    }

    // The real-app job hands its own child commands three test settings of the product: the app
    // binary the real-app tests drive, their screenshot folder, and the policy test's app binary.
    // Only these three constants in ci_job.rs are allowed. xtask reads one of them,
    // HYLLA_REALAPP_SHOT_DIR, so a caller's choice of screenshot folder reaches the suites; the
    // other two it only sets.
    const REAL_APP_CHILD_SETTINGS: [&str; 3] = [
        "const REALAPP_BIN: &str = \"HYLLA_REALAPP_BIN\";",
        "const REALAPP_SHOT_DIR: &str = \"HYLLA_REALAPP_SHOT_DIR\";",
        "const POLICY_APP_BIN: &str = \"HYLLA_POLICY_APP_BIN\";",
    ];

    fn real_app_child_setting(file: &std::ffi::OsStr, line: &str) -> bool {
        file == "ci_job.rs" && REAL_APP_CHILD_SETTINGS.contains(&line.trim())
    }

    #[test]
    fn the_real_app_exception_is_three_constants_in_one_file() {
        let job = std::ffi::OsStr::new("ci_job.rs");
        for line in REAL_APP_CHILD_SETTINGS {
            assert!(real_app_child_setting(job, line));
            assert!(!real_app_child_setting(
                std::ffi::OsStr::new("other.rs"),
                line
            ));
            assert!(!real_app_child_setting(
                job,
                &line.replace("_BIN", "_OTHER").replace("_DIR", "_OTHER")
            ));
        }
        assert!(!real_app_child_setting(
            job,
            "cmd.env(\"HYLLA_REALAPP_BIN\", bin);"
        ));
        assert!(!real_app_child_setting(
            job,
            "const HOME: &str = \"HYLLA_HOME\";"
        ));
    }

    #[test]
    fn the_hook_exception_is_one_read_of_one_key() {
        let read = "let (selector, value) = match std::env::var_os(\"HYLLA_AGENT_TYPE\") {";
        let hook = std::ffi::OsStr::new("constitution.rs");
        assert!(hook_read(hook, read));
        assert!(!hook_read(std::ffi::OsStr::new("other.rs"), read));
        assert!(!hook_read(hook, &read.replace("AGENT_TYPE", "OTHER")));
        assert!(!hook_read(hook, "cmd.env(\"HYLLA_AGENT_TYPE\", role);"));
    }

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
                let file = path.file_name().unwrap();
                if opens_a_literal && !hook_read(file, line) && !real_app_child_setting(file, line)
                {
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
