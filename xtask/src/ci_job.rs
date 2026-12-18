//! `cargo xtask ci-job <name>`: local check groups.
//!
//! `ci-job changed` uses the gate map to select complete check groups for the working tree.
//! A merge receipt requires every selected group to pass on the exact tree and resolved base.
//! Local runs do not establish hosted-platform coverage.

use std::collections::BTreeSet;
#[cfg(test)]
use std::path::Component;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use xtask::tauri_crates::sibling_target_dir;

use crate::gate_flakes::RERUNS;
use crate::gate_stamp::Rerun;
use crate::{
    COVERAGE_FLOOR, advisory_ignores, build_trim, case_guard, dep_hygiene, env_guard, exact_pins,
    fmt_gate, foundation, gate_checkout, gate_map, job_log, job_times, licences, pinned_python,
    stand_ins, test_apps_left, test_doubles_guard, tree_leaks,
};

#[cfg(test)]
mod cache_setup_tests;
mod reruns;

/// Every lockfile we ship, scanned by `deps-security`. A lockfile missing here is never scanned,
/// so `every_shipped_lockfile_is_scanned` fails when a tracked one is absent.
pub const SCANNED_LOCKFILES: &[&str] = &[
    "Cargo.lock",
    "app/src-tauri/Cargo.lock",
    "mobile/src-tauri/Cargo.lock",
    "app/pnpm-lock.yaml",
    "mobile/pnpm-lock.yaml",
];
/// The Cargo graphs behind the Cargo lockfiles above, for cargo-deny.
pub const DENY_MANIFESTS: &[&str] = &[
    "Cargo.toml",
    "app/src-tauri/Cargo.toml",
    "mobile/src-tauri/Cargo.toml",
];
/// The vitest projects `frontend-unit` runs.
pub const VITEST_PROJECTS: &[&str] = &["app", "mobile"];
/// The packages the `test` job runs, as [`gate_map::test_packages`] names them: names
/// separated by spaces, or `--workspace`. Unset or empty runs the whole workspace, so a missing
/// selection never narrows a run.
pub const TEST_PACKAGES_ENV: &str = "XTASK_CI_TEST_PACKAGES";
/// The phone's team-id test, the one vitest file lint runs.
pub(crate) const TEAM_ID_TEST: &str = "scripts/team-id-not-tracked.test.ts";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Host {
    Any,
    /// Tauri's Apple WebKit targets: the job's `runs-on` is macOS and it cannot run elsewhere.
    MacOs,
}

pub enum Probe {
    /// Any one of these executables on PATH.
    OnPath(&'static [&'static str]),
    /// This command exits zero.
    Runs(&'static str, &'static [&'static str]),
    /// This command exits zero and its trimmed stdout starts with the prefix.
    Reports(&'static str, &'static [&'static str], &'static str),
    /// A file relative to the workspace root.
    File(&'static str),
    /// The CPython of [`PYTHON_PIN`], as [`pinned_python`] finds it.
    PinnedPython,
}

pub struct Tool {
    pub what: &'static str,
    pub probe: Probe,
    pub hint: &'static str,
}

pub struct Job {
    pub name: &'static str,
    pub host: Host,
    /// Part of `all` and `release-check`, and of `changed` unless [`OFF_ROUND_JOBS`] names it.
    /// Coverage is by name only because instrumentation needs a separate artifact tree.
    pub per_push: bool,
    pub tools: &'static [Tool],
}

const NEXTEST: Tool = Tool {
    what: "cargo-nextest",
    probe: Probe::Runs("cargo", &["nextest", "--version"]),
    hint: "cargo install --locked cargo-nextest",
};

/// Reports, not Runs: the shim exits 0 with empty stdout when the binary behind it dies on load,
/// so only a printed version distinguishes present from unrunnable.
const CLIPPY: Tool = Tool {
    what: "clippy",
    probe: Probe::Reports("cargo", &["clippy", "--version"], "clippy "),
    hint: "rustup component add clippy, and put rustup's bin dir ahead of any Homebrew rust \
           on PATH",
};

const CARGO_DENY: Tool = Tool {
    what: "cargo-deny",
    probe: Probe::Runs("cargo", &["deny", "--version"]),
    hint: "install cargo-deny 0.20.2: \
           cargo install --locked cargo-deny@0.20.2",
};

/// Reports, not Runs: a different cargo-shear version can find different things, so a local run
/// with one judges something other than CI does.
const CARGO_SHEAR: Tool = Tool {
    what: "cargo-shear",
    probe: Probe::Reports("cargo", &["shear", "--version"], "Version: 1.14.1"),
    hint: "install cargo-shear 1.14.1: \
           cargo install --locked cargo-shear --version =1.14.1",
};

/// The one CPython version the retained guard suites run under, for reproducible local checks.
/// xtask finds that interpreter itself ([`pinned_python`]); nothing has to put it first on PATH.
/// [`PYTHON_PIN`] as a literal, so the tool's words below are built from the same one place.
macro_rules! python_pin {
    () => {
        "3.14.11"
    };
}

pub const PYTHON_PIN: &str = python_pin!();

pub const PYTHON: Tool = Tool {
    what: concat!("CPython ", python_pin!()),
    probe: Probe::PinnedPython,
    hint: concat!(
        "install CPython ",
        python_pin!(),
        " (the python.org installer, or Homebrew's python@ formula of that minor version when it is at ",
        python_pin!(),
        "); xtask looks for it on PATH and then in the installers' own places"
    ),
};

const NODE: Tool = Tool {
    what: "node",
    probe: Probe::OnPath(&["node"]),
    hint: "install the Node version app/package.json's engines declare",
};

const MOBILE_VITEST: Tool = Tool {
    what: "mobile/node_modules/.bin/vitest",
    probe: Probe::File("mobile/node_modules/.bin/vitest"),
    hint: "cd mobile && pnpm install --frozen-lockfile",
};

pub use xtask::tauri_crates::TAURI_MANIFESTS;

/// Each [`TAURI_MANIFESTS`] entry's formatting check, in the same order, behind the rustfmt proof.
/// A task takes only the root, so each manifest needs its own; the length is the manifests' own,
/// so adding a manifest without its check does not compile.
const TAURI_FMT: [fn(&Path) -> Result<()>; TAURI_MANIFESTS.len()] = [
    |root| fmt_gate::check_manifest(root, TAURI_MANIFESTS[0].0),
    |root| fmt_gate::check_manifest(root, TAURI_MANIFESTS[1].0),
];

/// Clippy's words for a workspace-excluded Tauri manifest, warnings denied. `tauri-suites` runs
/// them, and `cargo xtask check-mine` sends the same words through the run service.
pub(crate) fn tauri_clippy_args(manifest: &str) -> [&str; 8] {
    [
        "clippy",
        "--locked",
        "--manifest-path",
        manifest,
        "--all-targets",
        "--",
        "-D",
        "warnings",
    ]
}

/// The label of a workspace-excluded manifest's formatting check.
fn manifest_fmt_label(manifest: &str) -> String {
    format!("cargo fmt --manifest-path {manifest} -- --check")
}

/// Every cargo workspace's manifest, each with its own lock file: the root, then each
/// [`TAURI_MANIFESTS`] entry in its order. The length is the Tauri manifests' own plus the root,
/// so adding a manifest without its entry here does not compile.
const WORKSPACE_MANIFESTS: [&str; 1 + TAURI_MANIFESTS.len()] =
    ["Cargo.toml", TAURI_MANIFESTS[0].0, TAURI_MANIFESTS[1].0];

/// Each [`WORKSPACE_MANIFESTS`] entry's locked read, in the same order. A task takes only the
/// root, so each manifest needs its own.
const LOCKED_READS: [fn(&Path) -> Result<()>; WORKSPACE_MANIFESTS.len()] = [
    |root| locked_read(root, WORKSPACE_MANIFESTS[0]),
    |root| locked_read(root, WORKSPACE_MANIFESTS[1]),
    |root| locked_read(root, WORKSPACE_MANIFESTS[2]),
];

/// `cargo metadata`'s arguments for a locked read of `manifest`'s lock file. The read resolves the
/// whole graph, so it needs each package's manifest: without `--offline` cargo fetches a missing
/// one, and `--locked` still fails a lock file that is out of step.
fn locked_read_args(manifest: &str) -> [&str; 6] {
    [
        "metadata",
        "--locked",
        "--format-version",
        "1",
        "--manifest-path",
        manifest,
    ]
}

/// Reads `manifest`'s lock file the way every `--locked` build will, its JSON discarded: a lock
/// file out of step with its manifest fails here in seconds, not in the first job that builds.
fn locked_read(root: &Path, manifest: &str) -> Result<()> {
    let args = locked_read_args(manifest);
    let status = Command::new("cargo")
        .args(args)
        .current_dir(root)
        .stdout(std::process::Stdio::null())
        .status()
        .with_context(|| format!("failed to spawn `cargo {}`", args.join(" ")))?;
    if !status.success() {
        bail!("`cargo {}` exited with {status}", args.join(" "));
    }
    Ok(())
}

/// The name the first steps carry in a run's summary and gate log.
pub(crate) const FIRST_STEPS: &str = "format-and-locks";

/// The formatting check and the locked read of every cargo workspace. Each takes seconds and
/// nothing that builds is worth starting while one is red, so `lint` runs them first and every
/// multi-job run runs them before its first job ([`run_jobs_reusing_with`]). The formatting
/// checks are tasks behind the rustfmt proof (fmt_gate). Each is independent, so a red format
/// check does not hide a red lock read; any red one still ends the run before a job starts.
fn first_steps() -> Vec<Step> {
    let fmt = std::iter::once(task("cargo fmt --all -- --check", fmt_gate::check)).chain(
        TAURI_MANIFESTS
            .iter()
            .zip(TAURI_FMT)
            .map(|((manifest, _), f)| task(&manifest_fmt_label(manifest), f)),
    );
    let reads = WORKSPACE_MANIFESTS
        .iter()
        .zip(LOCKED_READS)
        .map(|(manifest, f)| {
            task(
                &format!("cargo {}", locked_read_args(manifest).join(" ")),
                f,
            )
        });
    fmt.chain(reads).map(independent).collect()
}

/// What both e2e jobs run on. The ingest that seeds the devserver is language-server first, so
/// the seed needs rust-analyzer.
const E2E_TOOLS: &[Tool] = &[
    Tool {
        what: "node",
        probe: Probe::OnPath(&["node"]),
        hint: "install the Node version app/package.json's engines declare",
    },
    // The config's webServer starts Vite through `pnpm dev`.
    Tool {
        what: "pnpm",
        probe: Probe::OnPath(&["pnpm"]),
        hint: "corepack enable (app/package.json's packageManager pins the version)",
    },
    Tool {
        what: "app/node_modules/.bin/playwright",
        probe: Probe::File("app/node_modules/.bin/playwright"),
        hint: "cd app && pnpm install --frozen-lockfile, then \
               node_modules/.bin/playwright install chromium webkit",
    },
    Tool {
        what: "app/node_modules/.bin/tsc",
        probe: Probe::File("app/node_modules/.bin/tsc"),
        hint: "cd app && pnpm install --frozen-lockfile",
    },
    Tool {
        what: "rust-analyzer",
        probe: Probe::Runs("rust-analyzer", &["--version"]),
        hint: "rustup component add rust-analyzer",
    },
];

/// Every job, in the order a multi-job run runs them. `deps-security` is first: it is cheap, and an
/// advisory published today can fail it on a tree that passed yesterday.
pub const JOBS: &[Job] = &[
    // `per_push: true` blocks a push while an advisory is open, which is the tier working. An open
    // advisory is answered by the dependency bump, never by demoting the tier that found it.
    Job {
        name: "deps-security",
        host: Host::Any,
        per_push: true,
        tools: &[
            Tool {
                what: "osv-scanner",
                probe: Probe::Runs("osv-scanner", &["--version"]),
                hint: "install osv-scanner 2.6.0: brew install osv-scanner, or \
                       https://github.com/google/osv-scanner/releases",
            },
            CARGO_DENY,
        ],
    },
    Job {
        name: "lint",
        host: Host::Any,
        per_push: true,
        tools: &[
            // Reports, not Runs: the shim exits 0 with empty stdout when the binary behind it
            // dies on load, so only a printed version distinguishes present from unrunnable.
            Tool {
                what: "rustfmt",
                probe: Probe::Reports("cargo", &["fmt", "--version"], "rustfmt "),
                hint: "rustup component add rustfmt, and put rustup's bin dir ahead of any \
                       Homebrew rust on PATH",
            },
            CLIPPY,
            CARGO_DENY,
            CARGO_SHEAR,
            PYTHON,
            NODE,
            MOBILE_VITEST,
        ],
    },
    Job {
        name: "frontend-static",
        host: Host::Any,
        per_push: true,
        tools: &[
            Tool {
                what: "node",
                probe: Probe::OnPath(&["node"]),
                hint: "install the Node version app/package.json's engines declare",
            },
            Tool {
                what: "pnpm",
                probe: Probe::OnPath(&["pnpm"]),
                hint: "corepack enable (app/package.json's packageManager pins the version)",
            },
            Tool {
                what: "app/node_modules/.bin/tsc",
                probe: Probe::File("app/node_modules/.bin/tsc"),
                hint: "cd app && pnpm install --frozen-lockfile",
            },
            Tool {
                what: "app/node_modules/.bin/biome",
                probe: Probe::File("app/node_modules/.bin/biome"),
                hint: "cd app && pnpm install --frozen-lockfile",
            },
        ],
    },
    Job {
        name: FRONTEND_UNIT,
        host: Host::Any,
        per_push: true,
        tools: &[
            NODE,
            Tool {
                what: "app/node_modules/.bin/vitest",
                probe: Probe::File("app/node_modules/.bin/vitest"),
                hint: "cd app && pnpm install --frozen-lockfile",
            },
            MOBILE_VITEST,
        ],
    },
    Job {
        name: TEST,
        host: Host::Any,
        per_push: true,
        tools: &[
            NEXTEST,
            Tool {
                what: "rust-analyzer",
                probe: Probe::Runs("rust-analyzer", &["--version"]),
                hint: "rustup component add rust-analyzer",
            },
            Tool {
                what: "gopls",
                probe: Probe::OnPath(&["gopls"]),
                hint: "go install golang.org/x/tools/gopls@latest",
            },
            // The seeded TS/JS server is `tsc --lsp --stdio`, which only TypeScript 7 serves; an
            // older `tsc` first on PATH starts, rejects `--lsp`, and every ingest fails.
            Tool {
                what: "TypeScript 7 (`tsc --version` reporting Version 7.x)",
                probe: Probe::Reports("tsc", &["--version"], "Version 7."),
                hint: "npm install -g typescript@7, and put it ahead of any older tsc on PATH",
            },
            Tool {
                what: "a Python language server",
                probe: Probe::OnPath(&["basedpyright-langserver", "pyright-langserver"]),
                hint: "uv tool install basedpyright (or: npm install -g pyright)",
            },
        ],
    },
    Job {
        name: "tauri-suites",
        host: Host::MacOs,
        per_push: true,
        // Node and app's vitest: `app/src-tauri/src/modules/remote/link_contract.rs` runs the
        // phone's TypeScript link client against the real desktop it serves, and
        // `mobile/src-tauri/src/markup_contract.rs` its markup client against the real phone
        // commands; no other job has both.
        tools: &[
            CLIPPY,
            NEXTEST,
            Tool {
                what: "node",
                probe: Probe::OnPath(&["node"]),
                hint: "install the Node version app/package.json's engines declare",
            },
            Tool {
                what: "app/node_modules/.bin/vitest",
                probe: Probe::File("app/node_modules/.bin/vitest"),
                hint: "cd app && pnpm install --frozen-lockfile",
            },
        ],
    },
    // The browser tier against the real devserver, which `app/playwright.config.ts`
    // builds, seeds with `fixtures/e2e-seed` through the real ingest and starts. A pull request
    // runs one WebKit project; the whole matrix is `e2e-full`, below.
    Job {
        name: E2E,
        host: Host::Any,
        per_push: true,
        tools: E2E_TOOLS,
    },
    // By name, and each night in the hosted nightly's `browser` job, in shards there: the whole
    // matrix under the load-flake rule (`gate-flakes e2e`). The local gate's `GATE_HEAVY=e2e`
    // runs the same step.
    Job {
        name: E2E_FULL,
        host: Host::Any,
        per_push: false,
        tools: E2E_TOOLS,
    },
    Job {
        name: "coverage",
        host: Host::Any,
        per_push: false,
        tools: &[
            NEXTEST,
            Tool {
                what: "cargo-llvm-cov",
                probe: Probe::Runs("cargo", &["llvm-cov", "--version"]),
                hint: "cargo install --locked cargo-llvm-cov",
            },
        ],
    },
    // By name only, and each night in `ci-job nightly`: the whole real-app tier, whatever changed.
    // The gate recipe runs it when its map selects the tier.
    Job {
        name: REAL_APP,
        host: Host::MacOs,
        per_push: false,
        tools: &[
            NEXTEST,
            NODE,
            Tool {
                what: "app/node_modules/.bin/tsc",
                probe: Probe::File("app/node_modules/.bin/tsc"),
                hint: "cd app && pnpm install --frozen-lockfile",
            },
            Tool {
                what: "app/node_modules/.bin/vite",
                probe: Probe::File("app/node_modules/.bin/vite"),
                hint: "cd app && pnpm install --frozen-lockfile",
            },
        ],
    },
    // By name only, and each night in `ci-job nightly`: the timing group, which every gate round
    // leaves out (`gate_map::OFF_GATE_GROUP`).
    Job {
        name: TIMING,
        host: Host::Any,
        per_push: false,
        tools: &[NEXTEST],
    },
    // By name only, and each night in `ci-job nightly`: every hook suite. A merge run's lint runs
    // them only when a file under `.claude/` or the selection code changed.
    Job {
        name: HOOK_SUITES,
        host: Host::Any,
        per_push: false,
        tools: &[PYTHON],
    },
    // By name only, and each night in `ci-job nightly`: lint's whole-workspace rustdoc check,
    // which a gate round's lint leaves out, and each Tauri crate's, which no merge check runs. A
    // plain `ci-job lint` still runs the first.
    Job {
        name: DOCS,
        host: Host::Any,
        per_push: false,
        tools: &[],
    },
    // By name, and in `ci-job changed` for a change that only moves the shared version: one
    // build of the workspace and of each app, and no test.
    Job {
        name: BUILD,
        host: Host::MacOs,
        per_push: false,
        tools: &[],
    },
    // By name only: it only builds; no hosted job runs it.
    Job {
        name: CACHE_WARM,
        host: Host::Any,
        per_push: false,
        tools: &[NEXTEST],
    },
];

/// The build-only job on main.
pub const CACHE_WARM: &str = "cache-warm";
/// The job that builds the workspace and each app once and runs nothing.
pub const BUILD: &str = "build";
/// The root workspace's build in [`BUILD`]: the feature set the test job builds.
const WORKSPACE_BUILD: [&str; 4] = ["build", "--locked", "--workspace", "--all-features"];
/// The whole real-app tier: [`gate_map::REAL_APP_FILTER`], whatever changed.
pub const REAL_APP: &str = "real-app";
/// The root workspace's `timing` test group, the board cost and speed tests and the `hylla`
/// program's three measures, which every gate round leaves out. The `deadline` group runs in it.
pub const TIMING: &str = gate_map::OFF_GATE_GROUP;
/// The job that runs every hook suite, by name and in the nightly.
pub const HOOK_SUITES: &str = "hook-suites";
/// The job that runs lint's whole-workspace rustdoc check ([`workspace_doc`]) and each Tauri
/// crate's ([`tauri_doc_steps`]), by name and in the nightly. A gate round's lint leaves the
/// first out ([`Mapped::gate_round`]), and `tauri-suites` runs neither.
pub const DOCS: &str = "docs";
/// The mode that runs [`NIGHTLY_JOBS`] on the checkout's head.
const NIGHTLY: &str = "nightly";
/// What `ci-job nightly` runs, every job whatever the others' verdicts: the whole real-app tier,
/// the timing group, every hook suite, the rustdoc check of the workspace and of each Tauri crate,
/// and [`OFF_ROUND_JOBS`], which no gate round runs in full. The rustdoc check there finds a doc
/// link that only the merge of two branches broke.
/// In [`JOBS`] order, the order a run takes them in.
const NIGHTLY_JOBS: [&str; 5] = [E2E, REAL_APP, TIMING, HOOK_SUITES, DOCS];
/// The per-push jobs `changed` never runs, whatever the map selects: the browser suite. It runs by
/// name and in `ci-job nightly`, its whole matrix runs in the hosted nightly as [`E2E_FULL`], and
/// a red one is a card, never a held merge. `all` and `release-check` still run it.
pub const OFF_ROUND_JOBS: [&str; 1] = [E2E];
/// Why `changed` leaves out each of [`OFF_ROUND_JOBS`].
const OFF_ROUND_WHY: &str =
    "no gate round runs it: it runs by name and in `ci-job nightly`, and a red one holds no merge";
/// The jobs that start and close test apps or seed big boards in the gate's checkout. Run by name
/// there, each holds the checkout ([`gate_checkout::hold_checkout`]), as `all`, `changed`,
/// `release-check` and `nightly` do for their whole run, so no two of them meet on one app id or one build folder.
const CHECKOUT_JOBS: [&str; 6] = [REAL_APP, TIMING, E2E, E2E_FULL, "tauri-suites", DOCS];
/// The product test settings the real-app job sets on its own child commands, and no other job
/// sets: the app binary the suites drive, their screenshot folder (also read as the caller's
/// choice), and the app binary the policy proof serves the board gate from. A setting under the
/// product's prefix in xtask's own environment would reach every test it starts, so only these
/// three lines name one (`env_namespace_tests` in `xtask/src/main.rs`).
const REALAPP_BIN: &str = "HYLLA_REALAPP_BIN";
const REALAPP_SHOT_DIR: &str = "HYLLA_REALAPP_SHOT_DIR";
const POLICY_APP_BIN: &str = "HYLLA_POLICY_APP_BIN";
/// The per-push browser job: one WebKit project.
pub const E2E: &str = "e2e";
/// The whole browser matrix, by name and in the hosted nightly.
pub const E2E_FULL: &str = "e2e-full";
/// The one Playwright project a pull request runs. An exact name, never a wildcard: Playwright
/// refuses an exact name no project carries ("Project(s) … not found"), while a wildcard runs
/// whatever names match it, so a project renamed into or out of the pattern changes what a pull
/// request runs with no error. [`e2e_project_problems`] holds it to `app/playwright.config.ts`.
pub const E2E_PR_PROJECT: &str = "webkit-1280x800";

/// The Playwright configs `pnpm test:e2e` runs, in order. The full job runs every project of
/// each config. A pull request narrows only the main config to [`E2E_PR_PROJECT`] and runs the
/// warm-entry controls whole, because they guard setup rather than a browser viewport.
pub const E2E_CONFIGS: [&str; 5] = [
    "playwright.config.ts",
    "playwright.quiet.config.ts",
    "playwright.stale.config.ts",
    E2E_SETUP_CONFIGS[0],
    E2E_SETUP_CONFIGS[1],
];

/// Setup probes run whole on every e2e gate, without browser-project or file filters.
pub(crate) const E2E_SETUP_CONFIGS: [&str; 2] = [
    "tests/fixtures/vite-warm-entry/controls.config.ts",
    "tests/fixtures/vite-warm-entry/expiry.config.ts",
];

/// The configs retry a failed test once when `CI` is set, and Playwright exits 0 when the retry
/// passes, so a hosted run would turn a flake silently green. With this flag the run still names
/// the test "flaky" and exits 1 (measured on 1.61.1: exit 0 without it, 1 with it). A flake is
/// named, carded and fixed, never passed. The retry stays: it is what tells a flake from
/// a test that fails every time.
const E2E_FAIL_ON_FLAKY: &str = "--fail-on-flaky-tests";

#[cfg(test)]
const E2E_SHARDS: u32 = 1;

/// The hosted nightly's `browser` shards (nightly.yml's matrix, which a test holds to this).
#[cfg(test)]
const E2E_FULL_SHARDS: u32 = 6;

/// What an e2e run covers: a pull request's one project, or the whole matrix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum E2eScope {
    PullRequest,
    Full,
}

/// The one shard a hosted e2e job runs, as `<index>/<total>` (Playwright's `--shard` form).
/// Unset or empty runs every test unsharded, which is what a local `ci-job e2e` and the local
/// gate's `GATE_HEAVY=e2e` want: there the run has no job time limit to fit.
pub const E2E_SHARD_ENV: &str = "XTASK_CI_E2E_SHARD";

/// The shard [`E2E_SHARD_ENV`]'s value names: `Ok(None)` runs unsharded.
fn e2e_shard(value: Option<&str>) -> std::result::Result<Option<(u32, u32)>, String> {
    shard_value(E2E_SHARD_ENV, value)
}

/// The shard a sharded job's variable `var` names: `Ok(None)` runs unsharded. A value that is not
/// `<index>/<total>` with `1 <= index <= total` is an error, never the whole run: a typo running
/// every test on every shard would blow each shard's time limit and say nothing about why.
pub(crate) fn shard_value(
    var: &str,
    value: Option<&str>,
) -> std::result::Result<Option<(u32, u32)>, String> {
    let Some(v) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    let bad = || format!("{var}={v:?} is not `<index>/<total>` with 1 <= index <= total");
    let (i, n) = v.split_once('/').ok_or_else(bad)?;
    let (i, n): (u32, u32) = (i.parse().map_err(|_| bad())?, n.parse().map_err(|_| bad())?);
    if i == 0 || i > n {
        return Err(bad());
    }
    Ok(Some((i, n)))
}

/// The step a malformed [`E2E_SHARD_ENV`] runs instead of the matrix: it fails, naming the value.
fn e2e_shard_refused(_: &Path) -> Result<()> {
    match e2e_shard(std::env::var(E2E_SHARD_ENV).ok().as_deref()) {
        Err(why) => bail!("{why}"),
        Ok(_) => bail!("{E2E_SHARD_ENV} changed while the job ran"),
    }
}

/// The test job's entry point.
pub const TEST: &str = "test";

#[cfg(test)]
const TEST_SHARDS: u32 = 3;

/// The one shard a hosted test job runs, as `<index>/<total>`; nextest gets it as
/// `--partition hash:<index>/<total>`. Unset or empty runs every test in one job: a local
/// `ci-job test` as one unsharded run, `ci-job changed` as [`gate_map::TEST_PARTITIONS`] runs.
pub const TEST_SHARD_ENV: &str = "XTASK_CI_TEST_SHARD";

/// Which hashed partitions of the selected tests one test job runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TestRuns {
    /// One run of every selected test.
    Whole,
    /// The one partition `<index>/<total>` a hosted shard runs.
    Shard(u32, u32),
    /// Every partition of this many, one run after another. nextest's run ceiling
    /// (`global-timeout`) is per run, so each partition has the whole of it.
    Every(u32),
}

/// The step a malformed [`TEST_SHARD_ENV`] runs instead of the tests.
fn test_shard_refused(_: &Path) -> Result<()> {
    match shard_value(
        TEST_SHARD_ENV,
        std::env::var(TEST_SHARD_ENV).ok().as_deref(),
    ) {
        Err(why) => bail!("{why}"),
        Ok(_) => bail!("{TEST_SHARD_ENV} changed while the job ran"),
    }
}

/// The test job's steps from its two variables' values: a malformed shard runs only the refusal.
/// With no shard, `split` (`ci-job changed`'s [`gate_map::TEST_PARTITIONS`]) runs every partition
/// of that many in this one job; `None` runs the tests as one run.
fn test_job_steps(
    root: &Path,
    packages: Option<&str>,
    shard: Option<&str>,
    split: Option<u32>,
) -> Vec<Step> {
    let runs = match (shard_value(TEST_SHARD_ENV, shard), split) {
        (Ok(Some((i, n))), _) => TestRuns::Shard(i, n),
        (Ok(None), Some(n)) => TestRuns::Every(n),
        (Ok(None), None) => TestRuns::Whole,
        (Err(_), _) => return vec![task("test shard", test_shard_refused)],
    };
    test_steps(root, test_scope(packages), runs)
}

/// The frontend unit job's entry point.
pub const FRONTEND_UNIT: &str = "frontend-unit";

#[cfg(test)]
const FRONTEND_UNIT_SHARDS: u32 = 3;

/// The one shard a hosted frontend unit job runs, as `<index>/<total>` (vitest's `--shard` form).
/// Unset or empty runs every suite unsharded, as a local `ci-job frontend-unit` and the gate want.
pub const FRONTEND_UNIT_SHARD_ENV: &str = "XTASK_CI_FRONTEND_UNIT_SHARD";

const FRONTEND_SELECTION_ENV: &str = "XTASK_CI_FRONTEND_SELECTION";

fn hosted_frontend_selection() -> Result<Option<gate_map::FrontendSelection>> {
    match std::env::var(FRONTEND_SELECTION_ENV) {
        Ok(value) => Ok(Some(parse_hosted_frontend_selection(&value)?)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn parse_hosted_frontend_selection(value: &str) -> Result<gate_map::FrontendSelection> {
    use gate_map::Vitest;
    let selection: gate_map::FrontendSelection =
        serde_json::from_str(value).with_context(|| format!("invalid {FRONTEND_SELECTION_ENV}"))?;
    if selection.app == Vitest::None && selection.mobile == Vitest::None && !selection.real_programs
    {
        bail!("{FRONTEND_SELECTION_ENV} selects no tests for the enabled job");
    }
    for project in [&selection.app, &selection.mobile] {
        if let Vitest::Related(files) = project
            && (files.is_empty() || files.iter().any(String::is_empty))
        {
            bail!("{FRONTEND_SELECTION_ENV} has an empty related selection");
        }
    }
    if selection.app == Vitest::Full && !selection.real_programs {
        bail!("{FRONTEND_SELECTION_ENV} omits real-programs from the whole app suite");
    }
    Ok(selection)
}

fn frontend_selection_refused(_: &Path) -> Result<()> {
    hosted_frontend_selection()?;
    bail!("{FRONTEND_SELECTION_ENV} changed while the job ran")
}

/// The vitest project whose spec files every shard splits. The rest run whole, on the first shard.
const FRONTEND_UNIT_SPLIT_PROJECT: &str = "app";

/// The step a malformed [`FRONTEND_UNIT_SHARD_ENV`] runs instead of the suites.
fn frontend_unit_shard_refused(_: &Path) -> Result<()> {
    match shard_value(
        FRONTEND_UNIT_SHARD_ENV,
        std::env::var(FRONTEND_UNIT_SHARD_ENV).ok().as_deref(),
    ) {
        Err(why) => bail!("{why}"),
        Ok(_) => bail!("{FRONTEND_UNIT_SHARD_ENV} changed while the job ran"),
    }
}

/// The frontend unit job's steps for `shard`; `None` runs every suite whole. With `mapped`, each
/// project runs what the gate map decided for it: nothing, `vitest related` over the changed
/// files (on the first shard alone, as an unsplit project), or the whole suite.
///
/// `vitest run`, never watch mode: watch waits for input and a CI step would hang. Run from each
/// project dir so vitest finds that project's config. `--allowOnly=false` because vitest's default
/// is `!process.env.CI`: unset locally, a stray `.only` narrows the suite to itself and the local
/// verdict disagrees with the hosted one. Independent, so a red project cannot hide another's
/// verdict. vitest refuses a shard count above the file count, so a shard can never run nothing.
/// The gate's checkout takes every core; any other keeps the config's cap
/// ([`gate_checkout::vitest_workers_env`]).
///
/// The app's real-programs run ([`gate_map::REAL_PROGRAMS_PROJECT`]) comes last, on the first
/// shard, when the map selects it or nothing narrows the job: its specs start real programs, so
/// they run alone, on the one worker their project sets, never beside the unit run's workers. A
/// test of it that times out is rerun alone like any other.
fn frontend_unit_steps(
    root: &Path,
    shard: Option<(u32, u32)>,
    mapped: Option<&gate_map::FrontendSelection>,
) -> Vec<Step> {
    let first = shard.is_none_or(|(i, _)| i == 1);
    let vitest = VITEST_PROJECTS.iter().filter_map(|p| {
        let split = *p == FRONTEND_UNIT_SPLIT_PROJECT;
        let args = match mapped.and_then(|m| m.vitest(p)) {
            Some(gate_map::Vitest::None) => return None,
            Some(gate_map::Vitest::Related(_)) if !first => return None,
            Some(gate_map::Vitest::Related(files)) => gate_map::vitest_related_args(root, files),
            Some(gate_map::Vitest::Full) | None => {
                let mut args = vec!["run".to_owned(), "--allowOnly=false".to_owned()];
                match shard {
                    Some((i, n)) if split => args.push(format!("--shard={i}/{n}")),
                    Some(_) if !first => return None,
                    _ => {}
                }
                args
            }
        };
        let dir = root.join(p);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let mut step = cmd(root, dir.join("node_modules/.bin/vitest"), &args);
        if let Some((key, value)) = gate_checkout::vitest_workers_env(root) {
            step = with_env(step, key, value);
        }
        Some(reported(in_dir(step, dir), reruns::Reported::Vitest))
    });
    let real_programs = (first && mapped.is_none_or(|m| m.real_programs)).then(|| {
        let app = root.join("app");
        let args = gate_map::vitest_real_programs_args();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let step = cmd(root, app.join("node_modules/.bin/vitest"), &args);
        let step = with_env(step, gate_map::REAL_PROGRAMS_ENV, "1");
        reported(in_dir(step, app), reruns::Reported::Vitest)
    });
    std::iter::once(task("vitest projects", vitest_projects_check))
        .chain(vitest)
        .chain(real_programs)
        .map(independent)
        .collect()
}

/// The script the e2e jobs mirror without the pnpm indirection.
const E2E_SCRIPT: &str = "test:e2e";
/// Where the Playwright config lists the binaries it builds before any server starts.
const E2E_BINS: &str = "app/tests/e2e-bins.ts";

/// The type-check's arguments, then each `playwright test` call's config and its other arguments.
pub(crate) type E2eScript = (Vec<String>, Vec<(String, Vec<String>)>);

/// What `pnpm test:e2e` runs in `root`'s app, read from the script itself, so a step that runs the
/// binaries directly runs exactly the script's type-check and configs.
pub(crate) fn e2e_script(root: &Path) -> Result<E2eScript> {
    let path = root.join("app/package.json");
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let doc: serde_json::Value =
        serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    let script = doc["scripts"][E2E_SCRIPT]
        .as_str()
        .with_context(|| format!("{}: no `{E2E_SCRIPT}` script", path.display()))?;
    e2e_script_plan(script)
        .map_err(|why| anyhow::anyhow!("{}: `{E2E_SCRIPT}`: {why}", path.display()))
}

/// What `pnpm test:e2e` runs, read from its script: the type-check's arguments, then each
/// `playwright test` call's config in order (no `-c` is Playwright's default config) and any
/// other argument it passes. A shape this cannot read is an error, never an empty list.
fn e2e_script_plan(script: &str) -> std::result::Result<E2eScript, String> {
    let mut tsc = None;
    let mut runs = Vec::new();
    for part in script.split(['&', ';', '{', '}']) {
        let words: Vec<&str> = part.split_whitespace().collect();
        match words.as_slice() {
            ["tsc", rest @ ..] => tsc = Some(rest.iter().map(|w| (*w).to_owned()).collect()),
            ["playwright", "test", rest @ ..] => {
                let mut config = "playwright.config.ts".to_owned();
                let mut other = Vec::new();
                let mut it = rest.iter();
                while let Some(w) = it.next() {
                    match *w {
                        "-c" | "--config" => {
                            config = it.next().ok_or("`-c` with no config")?.to_string()
                        }
                        w => other.push(w.to_owned()),
                    }
                }
                runs.push((config, other));
            }
            [first, ..] if first.contains("playwright") || first.contains("tsc") => {
                return Err(format!("a call this cannot read: {}", part.trim()));
            }
            _ => {}
        }
    }
    let tsc = tsc.ok_or("no type-check in the script")?;
    if runs.is_empty() {
        return Err("no `playwright test` in the script".to_owned());
    }
    Ok((tsc, runs))
}

/// Where the e2e job's `steps` differ from `script`: the type-check, then the configs in order,
/// with no run narrowed.
fn e2e_script_problems(script: &str, steps: &[Step]) -> Vec<String> {
    let (tsc, runs) = match e2e_script_plan(script) {
        Ok(p) => p,
        Err(why) => return vec![format!("app/package.json `{E2E_SCRIPT}`: {why}")],
    };
    let mut out = Vec::new();
    let configs: Vec<&str> = runs.iter().map(|(c, _)| c.as_str()).collect();
    if configs != E2E_CONFIGS {
        out.push(format!(
            "app/package.json `{E2E_SCRIPT}` runs the configs {configs:?}; the hosted e2e job \
             runs {E2E_CONFIGS:?} (E2E_CONFIGS in xtask/src/ci_job.rs)"
        ));
    }
    for (config, other) in &runs {
        if !other.is_empty() {
            out.push(format!(
                "app/package.json `{E2E_SCRIPT}` narrows {config} with {other:?}; the hosted e2e \
                 job runs it whole"
            ));
        }
    }
    let want = format!("tsc {}", tsc.join(" "));
    if !steps.first().is_some_and(|s| s.label.ends_with(&want)) {
        out.push(format!(
            "app/package.json `{E2E_SCRIPT}` type-checks with `{want}`; the hosted e2e job's \
             first step is {:?}",
            steps.first().map(|s| &s.label)
        ));
    }
    out
}

/// Every `buildArgs: [...]` list in `src`, its quoted strings in order.
fn ts_build_args(src: &str) -> Vec<Vec<String>> {
    src.split("buildArgs: [")
        .skip(1)
        .map(|rest| {
            let list = rest.split(']').next().unwrap_or_default();
            list.split('"')
                .skip(1)
                .step_by(2)
                .map(str::to_owned)
                .collect()
        })
        .collect()
}

/// Where [`E2E_BINARY_BUILDS`] differs from the builds `src` (app/tests/e2e-bins.ts) declares,
/// or a pinned binary has no build list this reads.
fn e2e_bins_problems(src: &str) -> Vec<String> {
    let ts = ts_build_args(src);
    let ours: Vec<Vec<String>> = E2E_BINARY_BUILDS
        .iter()
        .map(|a| a.iter().map(|s| (*s).to_owned()).collect())
        .collect();
    let mut out = Vec::new();
    if ts != ours {
        out.push(format!(
            "{E2E_BINS} builds {ts:?}; the cache-warm job builds {ours:?} (E2E_BINARY_BUILDS in \
             xtask/src/ci_job.rs), so the e2e job's builds are not warm"
        ));
    }
    let pinned = src
        .split_once("export const PINNED_BINARIES")
        .and_then(|(_, s)| s.split_once("= ["))
        .and_then(|(_, s)| s.split("];").next());
    match pinned {
        None => out.push(format!(
            "{E2E_BINS}: no `export const PINNED_BINARIES ... = [ ... ];` list to read"
        )),
        Some(list) => {
            let names: Vec<&str> = list
                .split(',')
                .map(str::trim)
                .filter(|w| !w.is_empty())
                .collect();
            if names.len() != ts.len() {
                out.push(format!(
                    "{E2E_BINS}: PINNED_BINARIES names {names:?}, and {} buildArgs lists were read",
                    ts.len()
                ));
            }
        }
    }
    out
}

/// The e2e jobs and the warm build against what the app declares: the full job against
/// `pnpm test:e2e`'s script, the pull request's project against the Playwright config, and the
/// warm build against the config's builds. In `ci-job lint`, because a change to
/// any of these files is front end, which runs no xtask test.
pub fn e2e_parity_problems(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let script = std::fs::read_to_string(root.join("app/package.json"))
        .map_err(|e| e.to_string())
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).map_err(|e| e.to_string()))
        .and_then(|v| {
            v["scripts"][E2E_SCRIPT]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("no `{E2E_SCRIPT}` script"))
        });
    match script {
        Ok(s) => out.extend(e2e_script_problems(
            &s,
            &e2e_steps(root, None, E2eScope::Full),
        )),
        Err(why) => out.push(format!("app/package.json: {why}")),
    }
    match std::fs::read_to_string(root.join(PLAYWRIGHT_CONFIG)) {
        Ok(src) => out.extend(e2e_project_problems(&src)),
        Err(e) => out.push(format!("{PLAYWRIGHT_CONFIG}: {e}")),
    }
    match std::fs::read_to_string(root.join(E2E_BINS)) {
        Ok(src) => out.extend(e2e_bins_problems(&src)),
        Err(e) => out.push(format!("{E2E_BINS}: {e}")),
    }
    out.extend(e2e_config_problems(root));
    out
}

/// What the e2e job's configs, as the tree at `root` holds them, no longer match: a config the
/// job runs that is gone, a warm-entry config that no longer finds its own probe and setup, and
/// a narrowed spec name or project the configs no longer declare.
fn e2e_config_problems(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let read = |f: &str| std::fs::read_to_string(root.join("app").join(f));
    for config in E2E_CONFIGS {
        if !root.join("app").join(config).is_file() {
            out.push(format!("app/{config}: the e2e job runs it, and it is gone"));
        }
    }
    for config in E2E_SETUP_CONFIGS {
        let Ok(source) = read(config) else {
            // A config that is gone is named once, by the loop above.
            if root.join("app").join(config).is_file() {
                out.push(format!(
                    "app/{config}: the e2e job runs it, and it cannot be read"
                ));
            }
            continue;
        };
        let path = root.join("app").join(config);
        let stem = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(".config.ts"))
            .unwrap_or_default();
        let dir = path.parent().unwrap_or(root);
        for want in [
            "testDir: \".\"".to_owned(),
            format!("testMatch: \"{stem}.probe.ts\""),
            format!("globalSetup: \"./{stem}.setup.ts\""),
        ] {
            if !source.contains(&want) {
                out.push(format!("app/{config} no longer holds {want}"));
            }
        }
        for own in [format!("{stem}.probe.ts"), format!("{stem}.setup.ts")] {
            if !dir.join(&own).is_file() {
                out.push(format!("app/{config}: its {own} is gone"));
            }
        }
    }
    match read("playwright.config.ts") {
        Ok(main) => {
            let quiet =
                format!("export const QUIET_BOARD_SPECS = /{E2E_QUIET_SPEC}\\.spec\\.ts$/;");
            if !main.contains(&quiet) {
                out.push(format!("app/playwright.config.ts no longer holds {quiet}"));
            }
            if !chromium_projects(&main)
                .iter()
                .any(|p| p == E2E_NARROW_SIDE_PROJECT)
            {
                out.push(format!(
                    "app/playwright.config.ts declares no Chromium project {E2E_NARROW_SIDE_PROJECT}"
                ));
            }
        }
        Err(e) => out.push(format!("app/playwright.config.ts: {e}")),
    }
    for (f, want) in [
        (
            "playwright.stale.config.ts",
            format!("testMatch: /{E2E_STALE_SPEC}\\.spec\\.ts$/,"),
        ),
        (
            "playwright.stale.config.ts",
            "projects: CHROMIUM_VIEWPORTS.map(".to_owned(),
        ),
        (
            "playwright.quiet.config.ts",
            "projects: CHROMIUM_VIEWPORTS.map(".to_owned(),
        ),
    ] {
        match read(f) {
            Ok(src) if src.contains(&want) => {}
            Ok(_) => out.push(format!("app/{f} no longer holds {want}")),
            Err(e) => out.push(format!("app/{f}: {e}")),
        }
    }
    out
}

/// The main Playwright config, whose projects the pull request's one is read against.
const PLAYWRIGHT_CONFIG: &str = "app/playwright.config.ts";

/// How the config names its WebKit projects, one per `[width, height]` in the list before it.
const WEBKIT_TEMPLATE: &str = "name: `webkit-${width}x${height}`";

/// The WebKit project names `src` builds: one per `[width, height]` pair in the list mapped onto
/// [`WEBKIT_TEMPLATE`], or why they cannot be read.
fn webkit_projects(src: &str) -> std::result::Result<Vec<String>, String> {
    let at = src
        .find(WEBKIT_TEMPLATE)
        .ok_or_else(|| format!("no `{WEBKIT_TEMPLATE}` project template"))?;
    let list = src[..at]
        .rsplit_once("...[")
        .map(|(_, list)| list)
        .filter(|l| l.contains("].map(([width, height])"))
        .ok_or("no `...[[w, h], ...].map(([width, height])` list before the template")?;
    let mut names = Vec::new();
    for pair in list.split('[').skip(1) {
        let Some(inner) = pair.split(']').next() else {
            continue;
        };
        let nums: Vec<&str> = inner.split(',').map(str::trim).collect();
        if let [w, h] = nums.as_slice()
            && w.bytes().all(|b| b.is_ascii_digit())
            && h.bytes().all(|b| b.is_ascii_digit())
            && !w.is_empty()
            && !h.is_empty()
        {
            names.push(format!("webkit-{w}x{h}"));
        }
    }
    let body = &src[at..];
    let body = &body[..body.find("}))").unwrap_or(body.len())];
    if !body.contains("devices[\"Desktop Safari\"]") {
        return Err("the `webkit-` projects do not use `devices[\"Desktop Safari\"]`".to_owned());
    }
    Ok(names)
}

/// The names in `src`'s `CHROMIUM_VIEWPORTS` list.
fn chromium_projects(src: &str) -> Vec<String> {
    src.split_once("CHROMIUM_VIEWPORTS = [")
        .and_then(|(_, rest)| rest.split("];").next())
        .map(|list| {
            list.split("name: \"")
                .skip(1)
                .filter_map(|s| s.split('"').next())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// Where [`E2E_PR_PROJECT`] is not exactly one WebKit project of `src` (app/playwright.config.ts):
/// a name no WebKit project carries runs something else or nothing, and a Chromium project of the
/// same name would run Chromium on the pull request too.
pub fn e2e_project_problems(src: &str) -> Vec<String> {
    let mut out = Vec::new();
    match webkit_projects(src) {
        Err(why) => out.push(format!(
            "{PLAYWRIGHT_CONFIG}: {why}, so the pull request's project {E2E_PR_PROJECT} cannot \
             be read as WebKit"
        )),
        Ok(names) if !names.iter().any(|n| n == E2E_PR_PROJECT) => out.push(format!(
            "{PLAYWRIGHT_CONFIG}: the WebKit projects are {names:?}; the pull request runs \
             {E2E_PR_PROJECT} (E2E_PR_PROJECT in xtask/src/ci_job.rs)"
        )),
        Ok(_) => {}
    }
    if chromium_projects(src).iter().any(|n| n == E2E_PR_PROJECT) {
        out.push(format!(
            "{PLAYWRIGHT_CONFIG}: a Chromium project is named {E2E_PR_PROJECT}, so the pull \
             request would run Chromium too"
        ));
    }
    out
}

/// xtask's own build as `cargo xtask` makes it (`.cargo/config.toml`'s alias), so the warm
/// cache holds the dependencies every `changes` job builds before it can ask the map.
const XTASK_BUILD: [&str; 4] = ["build", "--locked", "--package", "xtask"];

/// The hosted `test` job's build: one argument list shared by the cache-warm job, so the
/// artifacts a merge into main caches are the ones a pull request's test build reuses.
const TEST_BUILD: [&str; 6] = [
    "nextest",
    "run",
    "--locked",
    "--all-features",
    "--workspace",
    "--no-run",
];

/// The foundation ratchet's build when the test job builds nothing before it, as
/// [`foundation_locked`] makes it ([`foundation::BUILD_ARGS`] and its `--locked`), and no run:
/// its `-p` with `--all-features` resolves another feature set than [`TEST_BUILD`], so only this
/// build warms its units. After [`TEST_BUILD`] the ratchet reuses that build.
const FOUNDATION_BUILD: [&str; 7] = [
    foundation::BUILD_ARGS[0],
    foundation::BUILD_ARGS[1],
    foundation::BUILD_ARGS[2],
    foundation::BUILD_ARGS[3],
    foundation::BUILD_ARGS[4],
    "--locked",
    "--no-run",
];

/// The three binaries the e2e job's Playwright config builds before any server starts, with its
/// arguments (`PINNED_BINARIES` in app/tests/e2e-bins.ts): `-p` with features resolves features
/// for that package alone, so the workspace test build's units do not cover them, and only a
/// build with these same arguments warms what the e2e job reuses.
const E2E_BINARY_BUILDS: [&[&str]; 3] = [
    &[
        "build",
        "-p",
        "hylla-fe-api",
        "--features",
        "devserver",
        "--bin",
        "devserver",
    ],
    &["build", "-p", "hylla-workflow", "--example", "kanban_demo"],
    &["build", "-p", "hylla-cli", "--bin", "hylla"],
];

/// The package names the test job runs, from [`TEST_PACKAGES_ENV`]'s value: `None` runs the
/// whole workspace. Only a list of names narrows; anything else is the whole workspace.
fn test_scope(value: Option<&str>) -> Option<Vec<String>> {
    let v = value
        .map(str::trim)
        .filter(|v| !v.is_empty() && *v != "--workspace")?;
    Some(v.split_whitespace().map(str::to_owned).collect())
}

pub fn job(name: &str) -> Option<&'static Job> {
    JOBS.iter().find(|j| j.name == name)
}

enum Action {
    Cmd {
        program: PathBuf,
        args: Vec<String>,
        cwd: PathBuf,
        target_dir: Option<PathBuf>,
        /// Set on the child alone, so a step's tool flags never leak into the next step.
        env: Vec<(&'static str, String)>,
        /// Run by the CPython of [`PYTHON_PIN`] in place of `program`, with that interpreter's
        /// folder first on the child's PATH ([`pinned_python`]).
        pinned_python: bool,
    },
    Task(fn(&Path) -> Result<()>),
}

struct Step {
    label: String,
    action: Action,
    /// Whether the steps after it still run when it fails. A step that only reports on state
    /// another step cannot change hides the rest of the job by stopping it.
    independent: bool,
    /// Whether it still runs after a step that stops the job has failed: a check of what the
    /// steps before it left behind, which a failed test can leave too.
    always: bool,
    /// The report a failed run of it is read from, so a test that only timed out is rerun
    /// alone ([`reruns`]). `None` judges it by its exit code alone.
    report: Option<reruns::Reported>,
}

fn cmd(root: &Path, program: impl Into<PathBuf>, args: &[&str]) -> Step {
    let program = program.into();
    Step {
        label: format!("{} {}", program.display(), args.join(" ")),
        action: Action::Cmd {
            program,
            args: args.iter().map(|a| a.to_string()).collect(),
            cwd: root.to_path_buf(),
            target_dir: None,
            env: Vec::new(),
            pinned_python: false,
        },
        independent: false,
        always: false,
        report: None,
    }
}

/// `step` run by the pinned CPython in place of the first `python3` on PATH. Its label keeps the
/// word it was written with, so a log reads as the command does.
fn with_pinned_python(mut step: Step) -> Step {
    if let Action::Cmd { pinned_python, .. } = &mut step.action {
        *pinned_python = true;
    }
    step
}

/// `nextest run`, then the checkout's profile ([`gate_checkout::nextest_profile`]: the gate's
/// whole-machine profile in its checkout, the capped `default` elsewhere), then `rest`. Every step
/// that runs tests builds its arguments here; a `--no-run` build needs no profile.
fn nextest_run<'a>(root: &Path, rest: &[&'a str]) -> Vec<&'a str> {
    let mut args = vec!["nextest", "run"];
    args.extend_from_slice(gate_checkout::nextest_profile(root));
    args.extend_from_slice(rest);
    args
}

/// `step` with `key=value` in its child's environment, shown in its label so a log says what ran.
fn with_env(mut step: Step, key: &'static str, value: impl Into<String>) -> Step {
    if let Action::Cmd { env, .. } = &mut step.action {
        let value = value.into();
        step.label = format!("{key}=\"{value}\" {}", step.label);
        env.push((key, value));
    }
    step
}

fn e2e_parity(root: &Path) -> Result<()> {
    let mut problems = e2e_parity_problems(root);
    problems.extend(crate::gate_flakes::vitest_pin_problems(root));
    if !problems.is_empty() {
        bail!("e2e parity:\n{}", problems.join("\n"));
    }
    Ok(())
}

/// The label of lint's front-end scans step.
pub(crate) const FRONT_END_SCANS: &str = "front-end scans";

/// The labels of lint's two document checks. check-mine runs both under its own names, so it
/// leaves lint's copies out.
pub(crate) const DOC_COUNTS: &str = "doc-counts";
pub(crate) const DOC_FOUNDATION: &str = "doc-foundation";

/// The gate map's front-end scans hold their controls on the tree
/// ([`crate::ts_imports::tree_problems`]), and its app-test tables hold the app tests' folder
/// walks and path reads ([`gate_map::app_test_problems`]). xtask's tests read the same tree, and
/// they do not run for a front-end change; this step does.
fn front_end_scans(root: &Path) -> Result<()> {
    let mut problems = crate::ts_imports::tree_problems(root);
    problems.extend(gate_map::app_test_problems(root));
    if !problems.is_empty() {
        bail!("{FRONT_END_SCANS}:\n{}", problems.join("\n"));
    }
    Ok(())
}

fn task(label: &str, f: fn(&Path) -> Result<()>) -> Step {
    Step {
        label: label.to_owned(),
        action: Action::Task(f),
        independent: false,
        always: false,
        report: None,
    }
}

fn independent(mut step: Step) -> Step {
    step.independent = true;
    step
}

/// The check that no test app outlived the job's tests: it runs after a failed test too, and a red
/// result of its own stops nothing after it.
fn test_apps_left_step() -> Step {
    let mut step = independent(task("test apps left", test_apps_left::step));
    step.always = true;
    step
}

/// `step`, its failed run read from the report `kind` writes.
fn reported(mut step: Step, kind: reruns::Reported) -> Step {
    step.report = Some(kind);
    step
}

fn in_dir(mut step: Step, cwd: PathBuf) -> Step {
    if let Action::Cmd { cwd: c, .. } = &mut step.action {
        *c = cwd;
    }
    step
}

/// The Tauri crates are separate workspaces. A declared `CARGO_TARGET_DIR` gets a per-crate
/// sibling so they never share a lock or artifact set with the workspace; undeclared, each uses
/// its own `target/`, which is what hosted CI caches.
fn with_sibling_target(mut step: Step, suffix: &str) -> Step {
    if let (Action::Cmd { target_dir, .. }, Some(base)) =
        (&mut step.action, std::env::var_os("CARGO_TARGET_DIR"))
    {
        *target_dir = Some(sibling_target_dir(base, suffix));
    }
    step
}

/// The build folders a ci-job run trims: the checkout's own, and with a
/// declared `CARGO_TARGET_DIR` each Tauri crate's sibling. Undeclared, the Tauri crates build in
/// their own `target/`, which is no build folder of the machine's.
fn capped_target_dirs(root: &Path) -> Vec<PathBuf> {
    let env = std::env::var_os("CARGO_TARGET_DIR").filter(|d| !d.is_empty());
    let Some(base) = gate_checkout::target_dir(root, env.as_deref()) else {
        return Vec::new();
    };
    let mut out = vec![base];
    if let Some(declared) = env {
        out.extend(
            TAURI_MANIFESTS
                .iter()
                .map(|(_, suffix)| sibling_target_dir(declared.clone(), suffix)),
        );
    }
    out
}

/// The ratchet with its own build of the foundation alone, for a test job that builds nothing
/// before it.
fn foundation_locked(root: &Path) -> Result<()> {
    let checked = foundation::check(root, &["--locked".to_owned()]);
    // Its nextest run writes the JUnit report too, and nobody reads it here.
    reruns::remove_nextest_junit(root);
    checked
}

/// The ratchet after [`TEST_BUILD`]: the same packages and features
/// ([`foundation::WORKSPACE_ARGS`]), so it compiles nothing that build did not. Built alone
/// (`-p hylla-foundation`), its workspace dependencies resolve fewer features and build again.
fn foundation_in_workspace(root: &Path) -> Result<()> {
    let checked = foundation::check_in_workspace(root, &["--locked".to_owned()]);
    reruns::remove_nextest_junit(root);
    checked
}

fn bans_files(root: &Path) -> Result<()> {
    dep_hygiene::bans_files_check(root)
}

/// Lint's whole-workspace clippy. The local gate runs `lint` without it ([`LINT_NO_CLIPPY`])
/// and runs the same clippy as its own `clippy` tier only when the change reaches a workspace
/// package; `ci-job lint` run by name keeps it.
fn workspace_clippy() -> Vec<&'static str> {
    vec![
        "clippy",
        "--locked",
        "--all-targets",
        "--all-features",
        "--workspace",
        "--",
        "-D",
        "warnings",
    ]
}

/// The rustdoc check: every intra-doc link resolves, private ones included, since these docs are
/// written for whoever maintains the code. Linking a private item is allowed: rustdoc still warns
/// on it under `--document-private-items`, and the link is checked all the same. The local gate's
/// recipe (`docs/constitution/gate.md`) states the same flags, and a test holds the two together.
pub(crate) const RUSTDOC_FLAGS: &str =
    "-D warnings --document-private-items -A rustdoc::private_intra_doc_links";

/// Lint's whole-workspace rustdoc check, run under [`RUSTDOC_FLAGS`] with every feature, as its
/// clippy is: a link behind a feature or `cfg` breaks only in the build that turns it on.
fn workspace_doc() -> Vec<&'static str> {
    vec![
        "doc",
        "--locked",
        "--workspace",
        "--all-features",
        "--no-deps",
    ]
}

/// `ci-job lint-no-clippy`: every `lint` step but its two whole-workspace builds,
/// [`workspace_clippy`] and [`workspace_doc`]. The local gate runs each over the reached packages
/// instead, in its `clippy` and `doctests` tiers.
pub const LINT_NO_CLIPPY: &str = "lint-no-clippy";

/// `ci-job lint-no-doc`: every `lint` step but [`workspace_doc`]. On pull requests and main
/// pushes, the hosted `docs` job runs [`RUSTDOC_PACKAGES`] for reached packages or the whole
/// workspace, respectively.
pub const LINT_NO_DOC: &str = "lint-no-doc";

/// Whether `s` runs `cargo` with exactly `args`.
fn runs_cargo(s: &Step, cargo_args: &[&str]) -> bool {
    matches!(&s.action, Action::Cmd { program, args, .. }
        if program.as_os_str() == "cargo"
            && args.iter().map(String::as_str).eq(cargo_args.iter().copied()))
}

fn is_workspace_build(s: &Step) -> bool {
    [workspace_clippy(), workspace_doc()]
        .iter()
        .any(|build| runs_cargo(s, build))
}

fn is_workspace_doc(s: &Step) -> bool {
    runs_cargo(s, &workspace_doc())
}

/// `ci-job rustdoc-packages <package>...`: the rustdoc check of the named packages, as
/// [`workspace_doc`] builds them, under [`RUSTDOC_FLAGS`]. `--workspace` alone builds every
/// workspace package; no package builds nothing. A pull request's hosted `docs` job passes the
/// gate map's `test_packages`, the packages the change reaches.
pub const RUSTDOC_PACKAGES: &str = "rustdoc-packages";

/// `cargo doc`'s arguments for the rustdoc check of `names`: [`workspace_doc`] narrowed to them.
/// `check-mine` builds its rustdoc run from them too.
pub(crate) fn packages_doc(names: &[String]) -> Vec<String> {
    let mut args = vec!["doc".to_owned(), "--locked".to_owned()];
    args.extend(names.iter().flat_map(|n| ["-p".to_owned(), n.clone()]));
    args.extend(["--all-features".to_owned(), "--no-deps".to_owned()]);
    args
}

/// Accept a leading `--timings` for the hosted report. The selection is either `--workspace`
/// or package names, never arbitrary Cargo flags.
fn rustdoc_packages_steps(root: &Path, packages: &[String]) -> Result<Vec<Step>> {
    let timed = packages.first().is_some_and(|p| p == "--timings");
    let names = if timed { &packages[1..] } else { packages };
    let mut args = match names {
        [] => return Ok(Vec::new()),
        [all] if all == "--workspace" => workspace_doc().into_iter().map(str::to_owned).collect(),
        names => {
            if let Some(flag) = names.iter().find(|n| n.starts_with('-')) {
                bail!(
                    "ci-job {RUSTDOC_PACKAGES}: '{flag}' is not a package name; \
                     `--workspace` stands alone"
                );
            }
            packages_doc(names)
        }
    };
    if timed {
        args.push("--timings".to_owned());
    }
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    Ok(vec![with_env(
        cmd(root, "cargo", &args),
        "RUSTDOCFLAGS",
        RUSTDOC_FLAGS,
    )])
}

/// Runs [`RUSTDOC_PACKAGES`] over `packages`. With no package it says so and passes.
fn rustdoc_packages(root: &Path, packages: &[String]) -> Result<()> {
    let steps = rustdoc_packages_steps(root, packages)?;
    if steps.is_empty() {
        println!("{RUSTDOC_PACKAGES}: no package was reached, so no rustdoc runs");
        return Ok(());
    }
    run_steps_with(
        root,
        RUSTDOC_PACKAGES,
        &steps,
        None,
        &mut CommandRunner {
            status: &mut Command::status,
            output: &mut Command::output,
        },
        &mut Vec::new(),
        &mut Vec::new(),
    )
}

/// The lint steps that build or run suites, after the manifest-only guards.
fn lint_build_steps(root: &Path) -> Vec<Step> {
    vec![
        cmd(root, "cargo", &workspace_clippy()),
        workspace_doc_step(root),
    ]
    .into_iter()
    // A retained refusal needs a reached suite to prove it still fires.
    .chain(hook_suite_steps(root))
    .collect()
}

/// [`workspace_doc`] under [`RUSTDOC_FLAGS`]: a step of `lint` and the first step of the
/// [`DOCS`] job.
fn workspace_doc_step(root: &Path) -> Step {
    with_env(
        cmd(root, "cargo", &workspace_doc()),
        "RUSTDOCFLAGS",
        RUSTDOC_FLAGS,
    )
}

/// The rustdoc check of each workspace-excluded Tauri crate, which [`workspace_doc`] cannot see,
/// under the same flags, each in its sibling build folder: the rest of the [`DOCS`] job. Those
/// crates build only on macOS, so another host gets one step that says this run does not cover
/// them.
fn tauri_doc_steps(root: &Path) -> Vec<Step> {
    if std::env::consts::OS != "macos" {
        return vec![task("Tauri crates' rustdoc", tauri_docs_need_macos)];
    }
    TAURI_MANIFESTS
        .iter()
        .map(|(manifest, suffix)| {
            let doc = &["doc", "--locked", "--manifest-path", manifest, "--no-deps"][..];
            with_sibling_target(
                with_env(cmd(root, "cargo", doc), "RUSTDOCFLAGS", RUSTDOC_FLAGS),
                suffix,
            )
        })
        .collect()
}

/// The [`tauri_doc_steps`] stand-in on a host that cannot build the Tauri crates.
fn tauri_docs_need_macos(_: &Path) -> Result<()> {
    println!(
        "docs: the Tauri crates' rustdoc needs macOS; this host is {}. This run does not cover it",
        std::env::consts::OS
    );
    Ok(())
}

/// Why a gate round's lint leaves [`workspace_doc_step`] out: the summary's NOT SELECTED reason.
const DOCS_OFF_ROUND: &str = "not in a gate round; a builder's lint and the nightly run build them";

/// Every hook suite: the secret guard's, then each of [`HOOK_GUARD_SUITES`]. Lint runs them when
/// a merge run's change reaches their inputs ([`hook_suites_inputs_changed`]); the
/// [`HOOK_SUITES`] job runs them all, each night.
fn hook_suite_steps(root: &Path) -> Vec<Step> {
    std::iter::once(secret_guard_suite(root))
        .chain(
            HOOK_GUARD_SUITES
                .iter()
                .map(|suite| hook_guard_suite(root, suite)),
        )
        .collect()
}

fn hook_guard_suite(root: &Path, suite: &str) -> Step {
    with_pinned_python(cmd(root, "python3", &["-B", suite]))
}

/// The secret guard's suite, the one hook suite a merge run leaves out when none of
/// [`SECRET_GUARD_INPUTS`] changed.
fn secret_guard_suite(root: &Path) -> Step {
    with_pinned_python(cmd(root, "python3", &["-B", SECRET_GUARD_SUITE]))
}

const SECRET_GUARD_SUITE: &str = ".claude/hooks/secret_guard_test.py";

/// Every path whose change can change what [`SECRET_GUARD_SUITE`] finds: the suite, the guard and
/// the parser it imports, which read nothing but the event on their input
/// (`.claude/hooks/secret_guard_inputs_test.py`, run by every lint that reaches a hook input,
/// holds that); the code that
/// decides the skip and holds [`PYTHON_PIN`]; the gate map, which lists the changed paths the skip
/// reads; and the code that finds the pinned interpreter.
const SECRET_GUARD_INPUTS: [&str; 6] = [
    SECRET_GUARD_SUITE,
    ".claude/hooks/secret_guard.py",
    ".claude/hooks/shell_words.py",
    "xtask/src/ci_job.rs",
    "xtask/src/gate_map.rs",
    "xtask/src/pinned_python.rs",
];

/// Whether `plan` can change what [`SECRET_GUARD_SUITE`] finds: a path of
/// [`SECRET_GUARD_INPUTS`] changed, or the plan runs everything.
fn secret_guard_inputs_changed(plan: &gate_map::Plan) -> bool {
    plan.everything.is_some()
        || plan
            .routes
            .iter()
            .any(|(path, _)| SECRET_GUARD_INPUTS.contains(&path.as_str()))
}

/// The path every hook suite reads: the hook files, and the settings file the wiring suites read.
const HOOK_SUITE_DIR: &str = ".claude/";

/// The code that decides which suites lint runs, holds [`PYTHON_PIN`] and finds the pinned
/// interpreter: a change to the judge runs the judged.
const HOOK_SUITE_CODE: [&str; 3] = [
    "xtask/src/ci_job.rs",
    "xtask/src/gate_map.rs",
    "xtask/src/pinned_python.rs",
];

/// Whether `plan` can change what a hook suite finds: a path under [`HOOK_SUITE_DIR`] or one of
/// [`HOOK_SUITE_CODE`] changed, or the plan runs everything. A hook suite reads only that
/// directory (the settings file and the hooks), and the nightly runs every one regardless.
fn hook_suites_inputs_changed(plan: &gate_map::Plan) -> bool {
    plan.everything.is_some()
        || plan.routes.iter().any(|(path, _)| {
            path.starts_with(HOOK_SUITE_DIR) || HOOK_SUITE_CODE.contains(&path.as_str())
        })
}

/// The steps of `job` a merge run leaves out, each label with why; the summary names each one
/// NOT SELECTED. A run with no selection leaves out none.
fn steps_not_selected(job: &Job, mapped: Option<&Mapped>) -> Vec<(String, String)> {
    let Some(m) = mapped.filter(|_| job.name == "lint") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // With no workspace build reached, the step is already gone and its line already printed.
    if m.gate_round && m.workspace_builds {
        out.push((
            workspace_doc_step(Path::new("/")).label,
            DOCS_OFF_ROUND.to_owned(),
        ));
    }
    if !m.secret_guard_inputs {
        out.push((
            secret_guard_suite(Path::new("/")).label,
            format!(
                "none of its inputs changed: {}",
                SECRET_GUARD_INPUTS.join(", ")
            ),
        ));
    }
    if !m.hook_suites_inputs {
        let why = format!(
            "no path under {HOOK_SUITE_DIR} and none of {} changed",
            HOOK_SUITE_CODE.join(", ")
        );
        out.extend(
            HOOK_GUARD_SUITES
                .iter()
                .map(|suite| (hook_guard_suite(Path::new("/"), suite).label, why.clone())),
        );
    }
    out
}

/// Each step the planned `jobs` leave out, named `<job>: <step>`, with why.
fn not_selected_step_lines<'a>(
    jobs: impl IntoIterator<Item = &'a Job>,
    mapped: Option<&Mapped>,
) -> Vec<(String, String)> {
    jobs.into_iter()
        .flat_map(|j| {
            steps_not_selected(j, mapped)
                .into_iter()
                .map(move |(label, why)| (format!("{}: {label}", j.name), why))
        })
        .collect()
}

/// Each retained guard needs its refusal checked.
const HOOK_GUARD_SUITES: [&str; 5] = [
    ".claude/hooks/fail_closed_test.py",
    // What lets a merge run leave the secret guard's suite out; it runs in every lint that reaches a hook input.
    ".claude/hooks/secret_guard_inputs_test.py",
    ".claude/hooks/app_control_guard_test.py",
    ".claude/hooks/signal_guard_test.py",
    // A parser defect affects every guard that imports it.
    ".claude/hooks/shell_words_test.py",
];

fn steps(job: &Job, root: &Path) -> Vec<Step> {
    steps_with_packages(job, root, None)
}

/// Only identical external commands qualify; internal tasks need their own proof.
pub(crate) fn frontend_static_commands() -> serde_json::Value {
    let root = Path::new("/");
    let commands: Vec<_> = steps(job("frontend-static").expect("registered job"), root)
        .into_iter()
        .filter_map(|step| match step.action {
            Action::Cmd {
                program,
                args,
                cwd,
                target_dir,
                env,
                pinned_python: _,
            } => Some(serde_json::json!({
                "program": program, "args": args, "cwd": cwd,
                "target_dir": target_dir, "env": env,
            })),
            Action::Task(_) => None,
        })
        .collect();
    serde_json::json!(commands)
}

/// One step of a job as another command reads it ([`job_steps`]).
pub(crate) enum StepView {
    /// A check xtask runs in its own process.
    Task(fn(&Path) -> Result<()>),
    /// A program, its arguments and the folder it runs in.
    Cmd {
        program: PathBuf,
        args: Vec<String>,
        cwd: PathBuf,
    },
}

/// Each step of the job `name` in `root`, with its label, as a plain run of that job has them;
/// [`FIRST_STEPS`] names the first steps. Empty for a name no job has. `cargo xtask check-mine`
/// picks single checks out of these, so it runs the same ones the jobs do.
pub(crate) fn job_steps(name: &str, root: &Path) -> Vec<(String, StepView)> {
    let steps = if name == FIRST_STEPS {
        first_steps()
    } else {
        job(name).map(|j| steps(j, root)).unwrap_or_default()
    };
    steps
        .into_iter()
        .map(|s| {
            let view = match s.action {
                Action::Task(f) => StepView::Task(f),
                Action::Cmd {
                    program, args, cwd, ..
                } => StepView::Cmd { program, args, cwd },
            };
            (s.label, view)
        })
        .collect()
}

/// What the gate map narrows a merge run to: the test job's packages, the e2e job's specs, each
/// vitest project's share of the frontend unit job, and whether lint runs its workspace builds.
struct Mapped<'a> {
    packages: &'a str,
    e2e: &'a gate_map::E2eSpecs,
    frontend: gate_map::FrontendSelection,
    /// [`gate_map::reaches_workspace_builds`]: false drops [`workspace_clippy`] and
    /// [`workspace_doc`] from `lint`, as [`LINT_NO_CLIPPY`] does.
    workspace_builds: bool,
    /// [`secret_guard_inputs_changed`]: false drops [`SECRET_GUARD_SUITE`] from `lint`
    /// ([`steps_not_selected`]).
    secret_guard_inputs: bool,
    /// [`hook_suites_inputs_changed`]: false drops every [`HOOK_GUARD_SUITES`] suite from `lint`
    /// ([`steps_not_selected`]).
    hook_suites_inputs: bool,
    /// Whether the run is a gate round: `changed` in the gate's checkout
    /// ([`changed_selection`]). True drops [`workspace_doc_step`] from `lint`
    /// ([`steps_not_selected`]); a builder's plain `ci-job lint`, `all`, `release-check` and
    /// the nightly's [`DOCS`] job still build the docs. It is part of every job's ledger key
    /// ([`mark_lint_docs`]), not only lint's.
    gate_round: bool,
}

impl gate_map::FrontendSelection {
    /// What the map decided for vitest project `project`; `None` for a project it does not
    /// decide, which runs whole.
    fn vitest(&self, project: &str) -> Option<&gate_map::Vitest> {
        [
            (gate_map::Project::App, &self.app),
            (gate_map::Project::Mobile, &self.mobile),
        ]
        .into_iter()
        .find(|(p, _)| p.dir() == project)
        .map(|(_, v)| v)
    }
}

/// The selection `ci-job changed` runs `plan` with.
fn mapped<'a>(packages: &'a str, plan: &'a gate_map::Plan) -> Mapped<'a> {
    Mapped {
        packages,
        e2e: &plan.e2e,
        frontend: plan.into(),
        workspace_builds: gate_map::reaches_workspace_builds(plan),
        secret_guard_inputs: secret_guard_inputs_changed(plan),
        hook_suites_inputs: hook_suites_inputs_changed(plan),
        gate_round: false,
    }
}

/// The selection `ci-job changed` runs `plan` with in `root`: [`mapped`], a gate round in the
/// gate's checkout ([`gate_checkout::is_gate`]).
fn changed_selection<'a>(root: &Path, packages: &'a str, plan: &'a gate_map::Plan) -> Mapped<'a> {
    Mapped {
        gate_round: gate_checkout::is_gate(root),
        ..mapped(packages, plan)
    }
}

/// Puts into `scope` whether `lint` builds the workspace docs under `selection`. Only the ledger's
/// scope takes it ([`ledger_scope`]), and it becomes part of every job's key there, so a round's
/// lint pass, which leaves the docs out, never stands for a lane's full one, nor the reverse.
fn mark_lint_docs(scope: &mut serde_json::Value, selection: &Mapped) {
    scope["lint_workspace_doc"] = serde_json::json!(!selection.gate_round);
}

/// The scope that keys the job ledger: the recipe's `scope` with [`mark_lint_docs`] applied. The
/// recipe's own scope never holds the key, so a recipe stamp stays reusable.
fn ledger_scope_of(scope: &serde_json::Value, selection: &Mapped) -> serde_json::Value {
    let mut keyed = scope.clone();
    mark_lint_docs(&mut keyed, selection);
    keyed
}

/// A merge run takes its selection from the gate map, never the caller's environment.
fn steps_with_packages(job: &Job, root: &Path, mapped: Option<&Mapped>) -> Vec<Step> {
    let mapped_packages = mapped.map(|m| m.packages);
    match job.name {
        "lint" => {
            let mut out = first_steps();
            out.extend([
                // Independent, and ahead of the parity check, which stops the job when it is red:
                // neither hides the other's finding.
                independent(task(FRONT_END_SCANS, front_end_scans)),
                task("e2e parity", e2e_parity),
                // With the advisory ignores: `deps-security` is the tier an ignore silences, and an
                // ignore no date governs is the one nobody re-reads.
                task("advisory ignores", advisory_ignores::check),
                task("case collisions", case_guard::check),
                in_dir(
                    cmd(
                        root,
                        root.join("mobile/node_modules/.bin/vitest"),
                        &["run", "--allowOnly=false", TEAM_ID_TEST],
                    ),
                    root.join("mobile"),
                ),
                task("env-guard", env_guard::check),
                task("board open sites", crate::board_open_sites::check),
                task("test-doubles-guard", test_doubles_guard::check),
                // Every change that is not prose selects this job, so it sees a
                // package.json-only change, and the FE half of the rule is unguarded anywhere else.
                task("exact-pins", exact_pins::check),
                // The gate map sends a constitution edit here, not to the test tiers, so its digest
                // and budget are checked wherever it can change.
                task("constitution check", crate::constitution::check),
                task("self-ingest shape", crate::self_ingest_shape::check),
                // A pull request that breaks a document's crate table or founding clauses turns
                // red here; the gate map sends an edit of those documents to this job.
                task(DOC_COUNTS, crate::doc_counts::check),
                task(DOC_FOUNDATION, crate::doc_foundation::check),
            ]);
            // Unused and duplicate dependencies, every graph. Independent: each reads
            // manifests and source alone, so a red one must not hide the others or the build
            // checks after it.
            out.push(independent(task("bans files", bans_files)));
            out.push(independent(task(
                "unused-dep ignore reasons",
                dep_hygiene::ignore_reasons_check,
            )));
            for args in dep_hygiene::unused_args()
                .into_iter()
                .chain(dep_hygiene::duplicate_args())
            {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                out.push(independent(cmd(root, "cargo", &args)));
            }
            out.extend(lint_build_steps(root));
            // Every guard above reads the whole tree, so only the two workspace builds narrow.
            if mapped.is_some_and(|m| !m.workspace_builds) {
                println!(
                    "lint: no changed path reaches a workspace build, so its workspace clippy \
                     and rustdoc check do not run"
                );
                out.retain(|s| !is_workspace_build(s));
            }
            let left_out = steps_not_selected(job, mapped);
            for (label, why) in &left_out {
                println!("lint: {label} is not selected: {why}");
            }
            out.retain(|s| !left_out.iter().any(|(label, _)| *label == s.label));
            out
        }
        // Binaries run from node_modules/.bin, never through a pnpm script: the script
        // indirection has masked an exit status. Absolute, because a relative program path is
        // resolved against xtask's cwd or the child's depending on the platform.
        "frontend-static" => {
            let app = root.join("app");
            let bin = app.join("node_modules/.bin");
            vec![
                task(
                    "no font sources or declared font packages",
                    crate::no_fonts::check,
                ),
                in_dir(cmd(root, bin.join("vite"), &["build"]), app.clone()),
                in_dir(
                    cmd(root, bin.join("vite"), &["build", "--mode", "mobile"]),
                    app.clone(),
                ),
                task("no shipped font assets", crate::no_fonts::built),
                in_dir(
                    cmd(root, bin.join("tsc"), &["--noEmit", "-p", "tsconfig.json"]),
                    app.clone(),
                ),
                in_dir(
                    cmd(
                        root,
                        bin.join("tsc"),
                        &["--noEmit", "-p", "tsconfig.e2e.json"],
                    ),
                    app.clone(),
                ),
                // `.`, not a path list: a CLI path is INTERSECTED with
                // `files.includes` in `app/biome.json`, never additive, so a
                // list can only narrow — and a path the config excludes makes
                // biome exit 1 on "No files were processed". `.` is the only
                // spelling that means "whatever the config admits", so a file
                // added to `includes` is checked rather than silently skipped.
                // Match `lint` and `format:check` in `app/package.json` byte
                // for byte.
                in_dir(cmd(root, bin.join("biome"), &["lint", "."]), app.clone()),
                in_dir(cmd(root, bin.join("biome"), &["format", "."]), app),
                // Here because this job is Always and has pnpm and node_modules: a lockfile bump
                // that leaves the About page's licence lists behind fails the push.
                task("licence lists current", licences::check),
            ]
        }
        FRONTEND_UNIT => match shard_value(
            FRONTEND_UNIT_SHARD_ENV,
            std::env::var(FRONTEND_UNIT_SHARD_ENV).ok().as_deref(),
        ) {
            Ok(shard) => match mapped {
                Some(m) => frontend_unit_steps(root, shard, Some(&m.frontend)),
                None => match hosted_frontend_selection() {
                    Ok(selection) => frontend_unit_steps(root, shard, selection.as_ref()),
                    Err(_) => vec![task("frontend selection", frontend_selection_refused)],
                },
            },
            Err(_) => vec![task("frontend unit shard", frontend_unit_shard_refused)],
        },
        // `--all-vulns` so nothing is filtered as unimportant: any finding, a MAL- malicious-package
        // entry included, is red until fixed or ignored with a dated reason in osv-scanner.toml.
        // An explicit `--config` applies that one file to every lockfile; without it osv-scanner
        // reads a config only from each lockfile's own directory.
        "deps-security" => {
            let mut osv = vec![
                "scan",
                "source",
                "--config",
                "osv-scanner.toml",
                "--all-vulns",
            ];
            for l in SCANNED_LOCKFILES {
                osv.extend_from_slice(&["--lockfile", l]);
            }
            let mut out = vec![cmd(root, "osv-scanner", &osv)];
            // `--locked`, `--manifest-path` and `--config` are cargo-deny's own options, so they
            // precede `check`; after it they parse as the WHICH positional and the run dies on usage.
            // Bans are named out: duplicates are judged per graph by `lint` (dep_hygiene), and
            // deny.toml carries no `[bans]`, whose defaults would warn on every duplicate here.
            for m in DENY_MANIFESTS {
                out.push(cmd(
                    root,
                    "cargo",
                    &[
                        "deny",
                        "--locked",
                        "--manifest-path",
                        m,
                        "--config",
                        "deny.toml",
                        "check",
                        "advisories",
                        "licenses",
                        "sources",
                    ],
                ));
            }
            // Each scanner judges the same lockfiles on a different axis, and one open advisory
            // would otherwise hide the licence, bans and sources verdicts behind it.
            out.into_iter().map(independent).collect()
        }
        // Build and run are separate steps so a log localizes a build-phase death from a hang.
        TEST => test_job_steps(
            root,
            mapped_packages.or(std::env::var(TEST_PACKAGES_ENV).ok().as_deref()),
            std::env::var(TEST_SHARD_ENV).ok().as_deref(),
            // A mapped run is `ci-job changed`: one job runs every selected test, split so
            // each nextest run stays far inside its 20 m ceiling.
            mapped.map(|_| gate_map::TEST_PARTITIONS),
        ),
        CACHE_WARM => [&TEST_BUILD[..], &FOUNDATION_BUILD[..], &XTASK_BUILD[..]]
            .into_iter()
            .chain(E2E_BINARY_BUILDS)
            .map(|args| cmd(root, "cargo", args))
            .collect(),
        E2E | E2E_FULL => match e2e_shard(std::env::var(E2E_SHARD_ENV).ok().as_deref()) {
            Ok(shard) if job.name == E2E => match mapped {
                Some(m) => {
                    let (steps, notes) = e2e_mapped_steps(root, shard, m.e2e);
                    for n in notes {
                        println!("{n}");
                    }
                    steps
                }
                None => e2e_steps(root, shard, E2eScope::PullRequest),
            },
            Ok(shard) => e2e_full_steps(root, shard, &RealAppPlaces::from_env(root)),
            Err(_) => vec![task("e2e shard", e2e_shard_refused)],
        },
        // Clippy here and nowhere else: the lint job's is `--workspace`, which cannot see a
        // workspace-excluded manifest, so deleting a Tauri crate's composition call leaves a dead
        // `run()` and a green suite. It rides this job because this job already builds both
        // trees. Formatting is also in the first steps ([`first_steps`]); the rustdoc check of
        // these crates is in the nightly's [`DOCS`] job ([`tauri_doc_steps`]).
        "tauri-suites" => {
            // The pty daemon tests build `hylla-sessions` from the root workspace with
            // `--frozen`, so the root lock's crates must already be here; the Tauri manifests
            // fetch only their own.
            let mut out = vec![cmd(
                root,
                "cargo",
                &["fetch", "--locked", "--manifest-path", "Cargo.toml"],
            )];
            // A run alone needs its own formatting checks; a multi-job run has already passed
            // them in its first steps and drops them here.
            for ((manifest, suffix), fmt) in TAURI_MANIFESTS.iter().zip(TAURI_FMT) {
                out.push(task(&manifest_fmt_label(manifest), fmt));
                out.push(with_sibling_target(
                    cmd(root, "cargo", &tauri_clippy_args(manifest)),
                    suffix,
                ));
                let build = [
                    "nextest",
                    "run",
                    "--locked",
                    "--manifest-path",
                    manifest,
                    "--no-run",
                ];
                out.push(with_sibling_target(cmd(root, "cargo", &build), suffix));
                // The app's tests start a stand-in that cargo builds at their first ask; it is
                // built here, out of every test's time limit (`stand_ins`).
                if *manifest == stand_ins::APP_MANIFEST {
                    out.push(task(stand_ins::APP_LABEL, stand_ins::app));
                }
                let run = nextest_run(
                    root,
                    &["--locked", "--manifest-path", manifest, "--no-fail-fast"],
                );
                out.push(with_sibling_target(cmd(root, "cargo", &run), suffix));
            }
            out.push(test_apps_left_step());
            out.push(task("tree leaks", tree_leaks::check));
            out
        }
        REAL_APP => real_app_steps(root, &RealAppPlaces::from_env(root)),
        // Each app in its own sibling folder, as tauri-suites builds it.
        BUILD => std::iter::once(cmd(root, "cargo", &WORKSPACE_BUILD))
            .chain(TAURI_MANIFESTS.iter().map(|(manifest, suffix)| {
                with_sibling_target(
                    cmd(
                        root,
                        "cargo",
                        &["build", "--locked", "--manifest-path", manifest],
                    ),
                    suffix,
                )
            }))
            .collect(),
        TIMING => timing_steps(root),
        HOOK_SUITES => hook_suite_steps(root),
        DOCS => std::iter::once(workspace_doc_step(root))
            .chain(tauri_doc_steps(root))
            .collect(),
        "coverage" => {
            let floor = COVERAGE_FLOOR.to_string();
            // One step by tool constraint: llvm-cov rejects `--no-report` with `--no-run`. Its
            // nextest takes the checkout's profile by environment: llvm-cov reads `--profile` as
            // cargo's own.
            let mut collect = cmd(
                root,
                "cargo",
                &[
                    "llvm-cov",
                    "--no-report",
                    "--locked",
                    "--all-features",
                    "--workspace",
                    "nextest",
                    "--no-fail-fast",
                ],
            );
            if let Some((key, value)) = gate_checkout::nextest_profile_env(root) {
                collect = with_env(collect, key, value);
            }
            vec![
                collect,
                cmd(
                    root,
                    "cargo",
                    &["llvm-cov", "report", "--lcov", "--output-path", "lcov.info"],
                ),
                cmd(
                    root,
                    "cargo",
                    &["llvm-cov", "report", "--fail-under-lines", &floor],
                ),
                // Instrumented binaries are the ones that write .profraw where they run.
                task("tree leaks", tree_leaks::check),
            ]
        }
        other => unreachable!("job {other} is registered without steps"),
    }
}

/// `pnpm test:e2e` without the script indirection, which has masked an exit status: the e2e
/// type-check, then the runs `scope` names, each whole or `shard`'s part of it (`None`: all of
/// it). [`E2eScope::Full`] runs each config's whole matrix, every run always, as the script's do,
/// so one red run cannot hide another run's verdict; [`E2eScope::PullRequest`] runs the main
/// config's [`E2E_PR_PROJECT`] and the viewport-independent warm-entry controls.
///
/// Browser configs are sharded by themselves. Setup probes stay unsharded so each gate checks
/// their discovery and expiry. A shard a small browser config's tests do not reach runs none and
/// passes: Playwright raises "No tests found" only for an unsharded run (1.64.1's runner skips
/// it whenever `config.shard` is set). So a total of one passes no `--shard` at all, keeping that
/// refusal armed for the one-shard pull request run.
fn e2e_steps(root: &Path, shard: Option<(u32, u32)>, scope: E2eScope) -> Vec<Step> {
    let app = root.join("app");
    let bin = app.join("node_modules/.bin");
    let shard = shard
        .filter(|(_, n)| *n > 1)
        .map(|(i, n)| format!("--shard={i}/{n}"));
    let project = format!("--project={E2E_PR_PROJECT}");
    let mut out = vec![in_dir(
        cmd(
            root,
            bin.join("tsc"),
            &["--noEmit", "-p", "tsconfig.e2e.json"],
        ),
        app.clone(),
    )];
    for config in E2E_CONFIGS {
        let setup = E2E_SETUP_CONFIGS.contains(&config);
        if scope == E2eScope::PullRequest && config != E2E_CONFIGS[0] && !setup {
            continue;
        }
        let mut args = vec!["test", "-c", config, E2E_FAIL_ON_FLAKY];
        if !setup {
            if scope == E2eScope::PullRequest {
                args.push(project.as_str());
            }
            args.extend(shard.as_deref());
        }
        out.push(independent(in_dir(
            cmd(root, bin.join("playwright"), &args),
            app.clone(),
        )));
    }
    out.push(task("tree leaks", tree_leaks::check));
    out
}

/// The spec the quiet config runs alone (`QUIET_BOARD_SPECS` in app/playwright.config.ts).
const E2E_QUIET_SPEC: &str = "board-poll";
/// The spec the stale config runs its one case of (its `testMatch`).
const E2E_STALE_SPEC: &str = "board-send";
/// The Chromium desktop project, the viewport of the size [`E2E_PR_PROJECT`] runs in WebKit. A
/// narrowed main line runs it beside WebKit, since the WebKit `testMatch` admits only some specs;
/// the quiet and stale configs, which hold no WebKit project, run on it alone.
const E2E_NARROW_SIDE_PROJECT: &str = "desktop-1280x800";

/// A Playwright file filter for exactly `path` (relative to `app/`). Playwright reads each bare
/// argument as a regular expression tested against the test file's full path, so the dots are
/// escaped and the match is held to the path's end and to a directory boundary.
fn e2e_file_filter(path: &str) -> String {
    let mut out = String::from("/");
    for c in path.chars() {
        if r"\.^$|?*+()[]{}".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('$');
    out
}

/// The e2e job's steps for a merge run the gate map narrowed, and the lines it prints before the
/// job: [`gate_map::E2eSpecs::Specs`] runs those specs alone; anything else is
/// [`E2eScope::PullRequest`]'s whole run. The main line runs every listed spec on both
/// desktop-width projects, and each project keeps only the files its own `testMatch` admits: a
/// run of nothing would pass a spec unseen, and Playwright's "No tests found" refusal stays armed
/// for the union.
fn e2e_mapped_steps(
    root: &Path,
    shard: Option<(u32, u32)>,
    specs: &gate_map::E2eSpecs,
) -> (Vec<Step>, Vec<String>) {
    let whole = |why: String| (e2e_steps(root, shard, E2eScope::PullRequest), vec![why]);
    let gate_map::E2eSpecs::Specs(list) = specs else {
        return whole("e2e: whole tier".to_owned());
    };
    let mut notes = Vec::new();
    let mut present: Vec<&str> = Vec::new();
    for path in list {
        match path.strip_prefix("app/") {
            Some(rel) if gate_map::plain_spec_path(path) && root.join(path).is_file() => {
                present.push(rel);
            }
            Some(_) if gate_map::plain_spec_path(path) => notes.push(format!(
                "e2e: {path} is not on disk (deleted or renamed); nothing to run for it"
            )),
            _ => return whole(format!("e2e: whole tier: {path} is no plain app path")),
        }
    }
    let stem = |rel: &str| -> String {
        rel.rsplit('/')
            .next()
            .unwrap_or(rel)
            .trim_end_matches(".spec.ts")
            .to_owned()
    };
    let listed = |name: &str| present.iter().any(|rel| stem(rel) == name);
    // The main config ignores the quiet spec on every project, so it runs only in its own config.
    let main: Vec<String> = present
        .iter()
        .filter(|rel| stem(rel) != E2E_QUIET_SPEC)
        .map(|rel| e2e_file_filter(rel))
        .collect();
    let narrowed: Vec<String> = present.iter().map(|r| format!("app/{r}")).collect();
    notes.insert(
        0,
        if narrowed.is_empty() {
            "e2e: narrowed to no spec on disk".to_owned()
        } else {
            format!("e2e: narrowed to {}", narrowed.join(" "))
        },
    );

    let app = root.join("app");
    let bin = app.join("node_modules/.bin");
    let shard = shard
        .filter(|(_, n)| *n > 1)
        .map(|(i, n)| format!("--shard={i}/{n}"));
    let run = |config: &str, projects: &[&str], filters: &[String]| -> Step {
        let projects: Vec<String> = projects.iter().map(|p| format!("--project={p}")).collect();
        let mut args = vec!["test", "-c", config, E2E_FAIL_ON_FLAKY];
        args.extend(projects.iter().map(String::as_str));
        args.extend(shard.as_deref());
        args.extend(filters.iter().map(String::as_str));
        independent(in_dir(
            cmd(root, bin.join("playwright"), &args),
            app.clone(),
        ))
    };
    let mut out = vec![in_dir(
        cmd(
            root,
            bin.join("tsc"),
            &["--noEmit", "-p", "tsconfig.e2e.json"],
        ),
        app.clone(),
    )];
    if !main.is_empty() {
        out.push(run(
            E2E_CONFIGS[0],
            &[E2E_PR_PROJECT, E2E_NARROW_SIDE_PROJECT],
            &main,
        ));
    }
    for (config, name) in [
        (E2E_CONFIGS[1], E2E_QUIET_SPEC),
        (E2E_CONFIGS[2], E2E_STALE_SPEC),
    ] {
        if listed(name) {
            let filter = e2e_file_filter(&format!("tests/e2e/{name}.spec.ts"));
            out.push(run(config, &[E2E_NARROW_SIDE_PROJECT], &[filter]));
        }
    }
    for config in E2E_SETUP_CONFIGS {
        let args = ["test", "-c", config, E2E_FAIL_ON_FLAKY];
        out.push(independent(in_dir(
            cmd(root, bin.join("playwright"), &args),
            app.clone(),
        )));
    }
    out.push(task("tree leaks", tree_leaks::check));
    (out, notes)
}

/// The test job's steps for `scope` (`None`: the whole workspace). A narrowed scope builds the
/// whole workspace and runs its packages alone, a package without tests being a warning rather
/// than a failure, and the foundation ratchet only when the scope names its package. The ratchet
/// runs inside that build when there is one ([`foundation_in_workspace`]).
///
/// `runs` names the hashed partitions of the selected tests this job runs. nextest assigns each
/// test to one bucket by a hash of its binary id and name, after the filters, so the partitions
/// of one total together run every selected test exactly once. Each hosted shard builds the whole
/// workspace, as the cache-warm job does, so each restores the same cached units; a job that runs
/// every partition builds once. The foundation ratchet is no nextest partition, so it runs whole,
/// once: of the hosted shards, on the first only.
///
/// The partitions of [`TestRuns::Every`] are independent steps: each runs tests no other runs, so
/// a red one must not hide the reds of those after it.
fn test_steps(root: &Path, scope: Option<Vec<String>>, runs: TestRuns) -> Vec<Step> {
    let partitions: Vec<Option<String>> = match runs {
        TestRuns::Whole => vec![None],
        TestRuns::Shard(i, n) => vec![Some(format!("hash:{i}/{n}"))],
        TestRuns::Every(n) => (1..=n).map(|i| Some(format!("hash:{i}/{n}"))).collect(),
    };
    let every = matches!(runs, TestRuns::Every(_));
    let nextest_runs = |args: &[&str]| -> Vec<Step> {
        partitions
            .iter()
            .map(|partition| {
                let mut a = args.to_vec();
                if let Some(p) = partition {
                    a.extend_from_slice(&["--partition", p.as_str()]);
                }
                let step = reported(cmd(root, "cargo", &a), reruns::Reported::Nextest);
                if every { independent(step) } else { step }
            })
            .collect()
    };
    let first = match runs {
        TestRuns::Shard(i, _) => i == 1,
        TestRuns::Whole | TestRuns::Every(_) => true,
    };
    let mut out = Vec::new();
    let (packages, foundation_runs): (Vec<String>, bool) = match &scope {
        None => (Vec::new(), true),
        Some(names) => (
            names
                .iter()
                .filter(|n| *n != foundation::PACKAGE)
                .cloned()
                .collect(),
            names.iter().any(|n| n == foundation::PACKAGE),
        ),
    };
    // Every run leaves out the timing group (`gate_map::OFF_GATE_GROUP`); `ci-job timing` runs it
    // by name.
    if scope.is_none() {
        let filter = gate_map::gate_filterset::<&str>(&[]);
        out.push(cmd(root, "cargo", &TEST_BUILD));
        // The stand-ins some tests start, out of every test's time limit (`stand_ins`).
        out.push(task(stand_ins::WORKSPACE_LABEL, stand_ins::workspace));
        out.extend(nextest_runs(&nextest_run(
            root,
            &[
                "--locked",
                "--all-features",
                "--workspace",
                "--exclude",
                foundation::PACKAGE,
                "-E",
                &filter,
                "--no-fail-fast",
            ],
        )));
    } else if gate_map::package_filterset(&packages).is_some() {
        // The build is the whole workspace's, as the cache-warm job makes it, so a pull request
        // reuses main's cached units; the filterset runs only the selected packages. A small
        // selection can leave a partition no test, which `--no-tests=warn` already allows.
        let filter = gate_map::gate_filterset(&packages);
        out.push(cmd(root, "cargo", &TEST_BUILD));
        // The stand-ins some tests start, out of every test's time limit (`stand_ins`).
        out.push(task(stand_ins::WORKSPACE_LABEL, stand_ins::workspace));
        out.extend(nextest_runs(&nextest_run(
            root,
            &[
                "--locked",
                "--all-features",
                "--workspace",
                "-E",
                &filter,
                "--no-tests=warn",
                "--no-fail-fast",
            ],
        )));
    }
    if foundation_runs && first {
        // Red by design until the founding ingest lands; the verdict is the known-red ratchet.
        // After the workspace build it reuses that build; with none, it builds the foundation
        // alone, which is less.
        let built = !out.is_empty();
        out.push(task(
            "foundation known-red ratchet",
            if built {
                foundation_in_workspace
            } else {
                foundation_locked
            },
        ));
    }
    out.push(task("tree leaks", tree_leaks::check));
    out
}

/// The timing job: the one group every other test run leaves out, by name. The build is the test
/// job's own. nextest's own refusal of a filter that selects no test stays armed, so a group whose
/// members are gone fails the job.
fn timing_steps(root: &Path) -> Vec<Step> {
    let group = format!("group(={})", gate_map::OFF_GATE_GROUP);
    vec![
        cmd(root, "cargo", &TEST_BUILD),
        reported(
            cmd(
                root,
                "cargo",
                &nextest_run(
                    root,
                    &[
                        "--locked",
                        "--all-features",
                        "--workspace",
                        "-E",
                        &group,
                        "--no-fail-fast",
                    ],
                ),
            ),
            reruns::Reported::Nextest,
        ),
        task("tree leaks", tree_leaks::check),
    ]
}

/// Where the real-app and e2e-full jobs build, keep what a failed run left, and write their load
/// flakes.
#[derive(Clone, Debug, Default)]
struct RealAppPlaces {
    /// The workspace's build folder. The Tauri crate builds in its `-tauri` sibling.
    target: Option<PathBuf>,
    /// `CASCADE_SCRATCH_ROOT`: where `gate-flakes` keeps a failed run's evidence.
    scratch: Option<PathBuf>,
    /// [`REALAPP_SHOT_DIR`], the screenshot folder, when the caller names one.
    shots: Option<PathBuf>,
    /// `GATE_FLAKES`, a gate round's own load-flake ledger, when the recipe names one.
    flakes: Option<PathBuf>,
}

impl RealAppPlaces {
    fn from_env(root: &Path) -> Self {
        let var = |key: &str| {
            std::env::var_os(key)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        Self {
            target: gate_checkout::target_dir(
                root,
                std::env::var_os("CARGO_TARGET_DIR").as_deref(),
            ),
            scratch: var("CASCADE_SCRATCH_ROOT"),
            shots: var(REALAPP_SHOT_DIR),
            flakes: var("GATE_FLAKES"),
        }
    }
}

/// How many of its own flake ledgers, `<build folder>/gate-flakes/<job>-<secs>-<pid>`, the
/// real-app job and the e2e-full job each keep when no gate round names one. Each run starts by
/// removing its job's older ones.
const KEEP_REAL_APP_LEDGERS: usize = 10;

/// The start time and process of a folder name `job` gives its own flake ledger,
/// `<job>-<secs>-<pid>`, or `None` for any other name.
fn own_ledger_name(job: &str, name: &str) -> Option<(u64, u32)> {
    let (secs, pid) = name.strip_prefix(job)?.strip_prefix('-')?.split_once('-')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !(digits(secs) && digits(pid)) {
        return None;
    }
    Some((secs.parse().ok()?, pid.parse().ok()?))
}

/// Removes all but the newest `keep` of `job`'s own ledger folders directly in `dir`. Only a
/// folder whose name has that exact shape goes; a missing `dir` holds none.
fn prune_own_ledgers(dir: &Path, job: &str, keep: usize) -> Result<()> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", dir.display())),
    };
    let mut ledgers: Vec<((u64, u32), PathBuf)> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| Some((own_ledger_name(job, e.file_name().to_str()?)?, e.path())))
        .collect();
    ledgers.sort();
    let extra = ledgers.len().saturating_sub(keep);
    for (_, old) in &ledgers[..extra] {
        std::fs::remove_dir_all(old).with_context(|| format!("removing {}", old.display()))?;
    }
    Ok(())
}

/// A new flake ledger folder of `job`'s own in `target`'s `gate-flakes`, after its older ones
/// past [`KEEP_REAL_APP_LEDGERS`] are removed.
fn new_own_ledger(target: &Path, job: &str) -> PathBuf {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let ledgers = target.join("gate-flakes");
    if let Err(e) = prune_own_ledgers(&ledgers, job, KEEP_REAL_APP_LEDGERS) {
        eprintln!("warning: ci-job {job}: old flake ledgers stay: {e:#}");
    }
    ledgers.join(format!("{job}-{secs}-{}", std::process::id()))
}

/// The step the e2e-full job runs when it has no scratch root, or neither a gate round's ledger
/// nor a build folder to put its own in: it fails.
fn e2e_full_refused(_: &Path) -> Result<()> {
    bail!(
        "ci-job {E2E_FULL} needs CASCADE_SCRATCH_ROOT, where gate-flakes keeps a timed-out test's \
         evidence, and GATE_FLAKES or a build folder (CARGO_TARGET_DIR, or the checkout's \
         .hylla/cargo-build.toml) for its flake ledger"
    )
}

/// The whole browser matrix, or `shard`'s part of it (`<index>/<total>`, from
/// [`E2E_SHARD_ENV`]), through `gate-flakes e2e`, which runs what `pnpm test:e2e` runs: the type
/// check, then each config. Playwright's own retry is off there. A test that timed out is run
/// again alone twice and counts only when both pass; any other failure is never run again. Each
/// browser config runs only the shard's part; the setup probes run whole on every shard. The
/// cases each red run names are in `<ledger>/e2e/reds.tsv` (`gate_flakes::REDS`). With no ledger
/// of a gate round's, the job writes its own and prints its note; then the leak check.
fn e2e_full_steps(root: &Path, shard: Option<(u32, u32)>, places: &RealAppPlaces) -> Vec<Step> {
    // A refusal stops the job before the leak check, which still ends its list.
    let refused = || {
        vec![
            task("e2e-full places", e2e_full_refused),
            task("tree leaks", tree_leaks::check),
        ]
    };
    let Some(scratch) = &places.scratch else {
        return refused();
    };
    let (flakes, own_ledger) = match (&places.flakes, &places.target) {
        (Some(flakes), _) => (flakes.clone(), false),
        (None, Some(target)) => (new_own_ledger(target, E2E_FULL), true),
        (None, None) => return refused(),
    };
    let flakes = flakes.to_string_lossy().into_owned();
    let scratch = scratch.to_string_lossy().into_owned();
    let shard = shard
        .filter(|(_, n)| *n > 1)
        .map(|(i, n)| format!("{i}/{n}"));
    let xtask = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("xtask"));
    let mut args = vec![
        "gate-flakes",
        "e2e",
        "--run",
        &flakes,
        "--keep-in",
        &scratch,
    ];
    if let Some(shard) = &shard {
        args.extend(["--shard", shard.as_str()]);
    }
    let mut out = vec![independent(cmd(root, &xtask, &args))];
    if own_ledger {
        out.push(independent(cmd(
            root,
            &xtask,
            &["gate-flakes", "note", "--run", &flakes],
        )));
    }
    out.push(task("tree leaks", tree_leaks::check));
    out
}

/// The step the real-app job runs when it has no build folder or no scratch root: it fails.
fn real_app_refused(_: &Path) -> Result<()> {
    bail!(
        "ci-job {REAL_APP} needs a build folder (CARGO_TARGET_DIR, or the checkout's \
         .hylla/cargo-build.toml) and CASCADE_SCRATCH_ROOT, where gate-flakes keeps a failed \
         run's evidence"
    )
}

/// The real-app tier, whole: [`gate_map::REAL_APP_FILTER`] whatever changed, no plan narrows it.
/// The screenshot folder first; then the front end, which the app binary embeds (`tsc` and
/// `vite build`, what `pnpm build` runs, from `app/node_modules/.bin`); then the WebDriver build's
/// suites through `gate-flakes real-app`, which re-runs only a test that timed out; then the
/// Tauri lib's unit tests under the same features, from the same build; then the app host's
/// board-gate proof; then the leak check. The Tauri crate builds in the build folder's `-tauri`
/// sibling. The suites, the unit tests and the proof are independent, so a red one hides no other
/// verdict. With no ledger of a gate round's, the job writes its own and prints its note.
fn real_app_steps(root: &Path, places: &RealAppPlaces) -> Vec<Step> {
    let (Some(target), Some(scratch)) = (&places.target, &places.scratch) else {
        return vec![task("real-app places", real_app_refused)];
    };
    let tauri = sibling_target_dir(target.clone().into_os_string(), "-tauri");
    let app_bin = tauri.join("debug/hylla-app").to_string_lossy().into_owned();
    let shots = places.shots.clone().unwrap_or_else(|| {
        scratch
            .join("hylla-evidence-exit-failure")
            .join(target.file_name().unwrap_or_default())
    });
    let shots = shots.to_string_lossy().into_owned();
    let own_ledger = places.flakes.is_none();
    let flakes = places
        .flakes
        .clone()
        .unwrap_or_else(|| new_own_ledger(target, REAL_APP));
    let flakes = flakes.to_string_lossy().into_owned();
    let scratch = scratch.to_string_lossy().into_owned();
    let xtask = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("xtask"));
    let app = root.join("app");
    let bin = app.join("node_modules/.bin");
    let mut suites = cmd(
        root,
        &xtask,
        &[
            "gate-flakes",
            "real-app",
            "--run",
            &flakes,
            "--keep-in",
            &scratch,
            "--filter",
            gate_map::REAL_APP_FILTER,
            "--junit",
            "app/src-tauri/target/nextest/gate-flakes/junit.xml",
            "--",
            "cargo",
            "nextest",
            "run",
            "--manifest-path",
            "app/src-tauri/Cargo.toml",
            "--features",
            "wdio,tauri/custom-protocol",
            "--run-ignored",
            "only",
            "--no-fail-fast",
        ],
    );
    suites = with_env(suites, REALAPP_SHOT_DIR, shots.clone());
    suites = with_env(suites, REALAPP_BIN, app_bin.clone());
    // The lib's own unit tests under the same features: no pull request's job builds them, and
    // the suites' run has already built their program in the same folder.
    let mut units = cmd(
        root,
        "cargo",
        &nextest_run(
            root,
            &[
                "--locked",
                "--manifest-path",
                "app/src-tauri/Cargo.toml",
                "--features",
                "wdio,tauri/custom-protocol",
                "--lib",
                "--no-fail-fast",
            ],
        ),
    );
    let mut policy = with_env(
        cmd(
            root,
            "cargo",
            &nextest_run(
                root,
                &[
                    "--locked",
                    "-p",
                    "hylla-cli",
                    "--test",
                    "policy_mint_board",
                    "--run-ignored",
                    "only",
                    "-E",
                    "test(=the_app_host_serves_the_board_gate_and_channel)",
                    "--no-fail-fast",
                ],
            ),
        ),
        POLICY_APP_BIN,
        app_bin,
    );
    for (step, dir) in [
        (&mut suites, tauri.clone()),
        (&mut units, tauri),
        (&mut policy, target.clone()),
    ] {
        if let Action::Cmd { target_dir, .. } = &mut step.action {
            *target_dir = Some(dir);
        }
    }
    let mut out = vec![
        cmd(root, "mkdir", &["-p", &shots]),
        in_dir(cmd(root, bin.join("tsc"), &[]), app.clone()),
        in_dir(cmd(root, bin.join("vite"), &["build"]), app),
        independent(suites),
        independent(units),
        independent(policy),
    ];
    if own_ledger {
        out.push(independent(cmd(
            root,
            &xtask,
            &["gate-flakes", "note", "--run", &flakes],
        )));
    }
    out.push(test_apps_left_step());
    out.push(task("tree leaks", tree_leaks::check));
    out
}

/// Check the outer command, including groups that can select an app job indirectly.
/// A generic CI environment alone does not identify a GitHub runner.
pub fn admit(
    task: &str,
    job: &str,
    ci: bool,
    github_actions: bool,
) -> Result<(), (i32, &'static str)> {
    let launches_app = matches!(
        (task, job),
        (
            "ci-job",
            "tauri-suites" | REAL_APP | NIGHTLY | "all" | "changed" | "release-check"
        ) | ("gate-flakes", REAL_APP)
    );
    if launches_app && !(ci && github_actions) {
        return Err((77, xtask::tauri_crates::NIGHTLY_ONLY));
    }
    Ok(())
}

/// Entry point for `cargo xtask ci-job <args>`.
pub fn run(root: &Path, args: &[String]) -> Result<()> {
    // Cargo never trims its saved compile state or its old build output. Every run that builds
    // trims at its start, and again at its end so what the run added is bounded before the next
    // run; the saved-state size limit waits for the end (`build_trim::Limits::at`).
    let builds = !matches!(args.first().map(String::as_str), None | Some("list"));
    let gate = gate_checkout::is_gate(root);
    let trim = |phase| build_trim::apply(&capped_target_dirs(root), gate, phase);
    // Held around the trims too, so no run trims a build folder another run builds in.
    let _held = match checkout_holder(args) {
        Some(what) => gate_checkout::hold_checkout(root, &what)?,
        None => None,
    };
    trimmed_around(builds, trim, || dispatch(root, args))
}

/// The name a run holds the gate's checkout under ([`gate_checkout::hold_checkout`]), or `None`
/// for a run that holds nothing: `all`, `changed`, `release-check` and `nightly`, which run
/// jobs of [`CHECKOUT_JOBS`] in this process, and a job of [`CHECKOUT_JOBS`] run by name.
fn checkout_holder(args: &[String]) -> Option<String> {
    let first = args.first()?.as_str();
    (["all", "changed", "release-check", NIGHTLY].contains(&first)
        || CHECKOUT_JOBS.contains(&first))
    .then(|| format!("ci-job {first}"))
}

/// Runs `body`, calling `trim` before and after it when `on`, on a pass and on a failure alike.
/// The trim after it is given the moment `body` started, so it keeps what the run wrote. A panic
/// in `trim` becomes one warning line and never changes `body`'s result.
fn trimmed_around<T>(on: bool, trim: impl Fn(build_trim::Phase), body: impl FnOnce() -> T) -> T {
    let trim_quietly = |phase| {
        let trimmed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| trim(phase)));
        if trimmed.is_err() {
            eprintln!("warning: build trim: the trim failed; the run's result stands");
        }
    };
    if on {
        trim_quietly(build_trim::Phase::Start);
    }
    let since = std::time::SystemTime::now();
    let out = body();
    if on {
        trim_quietly(build_trim::Phase::End { since });
    }
    out
}

/// The run `args`'s first word names.
fn dispatch(root: &Path, args: &[String]) -> Result<()> {
    match args.first().map(String::as_str) {
        Some("all") => run_jobs(
            root,
            "all",
            &first_steps(),
            &per_push_jobs(),
            &[],
            keep_going_flag("all", &args[1..])?,
        ),
        Some("changed") => changed(root, &args[1..]),
        // One job, so no first steps before it: lint's own first steps are the same ones.
        Some(LINT_NO_CLIPPY) => run_jobs_keeping(
            root,
            LINT_NO_CLIPPY,
            &[],
            &[job("lint").expect("lint is registered")],
            &[],
            &|s| !is_workspace_build(s),
            false,
        ),
        Some(LINT_NO_DOC) => run_jobs_keeping(
            root,
            LINT_NO_DOC,
            &[],
            &[job("lint").expect("lint is registered")],
            &[],
            &|s| !is_workspace_doc(s),
            false,
        ),
        Some(RUSTDOC_PACKAGES) => rustdoc_packages(root, &args[1..]),
        Some("release-check") => release_check(root, keep_going_flag("release-check", &args[1..])?),
        Some(NIGHTLY) => nightly(root, &args[1..]),
        Some("list") => {
            for j in JOBS {
                println!(
                    "{:<16} {:?}{}",
                    j.name,
                    j.host,
                    if !j.per_push {
                        "  (by name only)"
                    } else if OFF_ROUND_JOBS.contains(&j.name) {
                        "  (not in changed)"
                    } else {
                        ""
                    }
                );
            }
            Ok(())
        }
        Some(name) => match job(name) {
            // One job by name runs only its own steps; lint's begin with the first steps.
            Some(j) => run_jobs(root, j.name, &[], &[j], &[], false),
            None => bail!("unknown ci-job '{name}'.\n{}", usage()),
        },
        None => bail!("{}", usage()),
    }
}

fn usage() -> String {
    let names: Vec<_> = JOBS.iter().map(|j| j.name).collect();
    format!(
        "usage: cargo xtask ci-job <{}|all [{KEEP_GOING}]\
         |changed [--base <rev>] [{KEEP_GOING}] [{NO_REUSE}]|{LINT_NO_CLIPPY}|{LINT_NO_DOC}\
         |{RUSTDOC_PACKAGES} [--workspace | <package>...]|release-check [{KEEP_GOING}]|{NIGHTLY}|list>",
        names.join("|")
    )
}

/// Runs every job of a multi-job run past a failed one, so one run reports every red, except past
/// a failed [`QUICK_JOBS`] job. Without it the run stops at the first failed job. A gate round
/// ignores it ([`round_keeps_going`]).
const KEEP_GOING: &str = "--keep-going";

/// The quick checks, first in [`JOBS`] order. They come before anything that tests the product,
/// and a red one means the commit cannot land, so a red one ends the run, [`KEEP_GOING`] too:
/// the rest of the run would be wasted.
const QUICK_JOBS: [&str; 3] = ["deps-security", "lint", "frontend-static"];

/// Whether `args`, the arguments after `mode`, ask for [`KEEP_GOING`]; anything else is refused.
fn keep_going_flag(mode: &str, args: &[String]) -> Result<bool> {
    match args {
        [] => Ok(false),
        [a] if a.as_str() == KEEP_GOING => Ok(true),
        [other, ..] => bail!("ci-job {mode}: unexpected argument '{other}'"),
    }
}

pub(crate) fn per_push_jobs() -> Vec<&'static Job> {
    JOBS.iter().filter(|j| j.per_push).collect()
}

fn host_skip(job: &Job) -> Option<String> {
    match job.host {
        Host::MacOs if std::env::consts::OS != "macos" => Some(format!(
            "needs macOS (Tauri's Apple WebKit targets); this host is {}. \
             This local run does not cover it",
            std::env::consts::OS
        )),
        _ => None,
    }
}

enum Verdict {
    Pass,
    /// Not run: a recorded PASS on this exact tree, base and fingerprint, or a tier stamp that
    /// covered every step, named by the run that passed it.
    Reused(String),
    Fail(String),
    Skip(String),
    NotSelected(String),
    /// Selected, but an earlier job failed and the run stopped before this one.
    NotRun(String),
}

/// Proof that a job really ran and PASSED in this run. Only this module can make one, and only
/// [`job_verdicts_recording`] does, so no other code can write a per-job pass record.
pub(crate) struct RealPass(());

/// Runs `jobs` in [`JOBS`] order: prerequisites for every runnable job first, then each job's
/// steps, a job stopping at its first failed step as a hosted job does. The run stops at the first
/// failed job and names the rest NOT RUN; `keep_going` runs the rest past a red so one run reports
/// every red, except past a red [`QUICK_JOBS`] job.
/// The summary's `CI_JOB_RESULT` token is the verdict.
/// `mode` names the run in the gate log ([`job_log`]). `first` runs before every job
/// ([`run_jobs_reusing_with`]).
fn run_jobs(
    root: &Path,
    mode: &str,
    first: &[Step],
    jobs: &[&'static Job],
    not_selected: &[(&'static Job, String)],
    keep_going: bool,
) -> Result<()> {
    run_jobs_keeping(root, mode, first, jobs, not_selected, &|_| true, keep_going)
}

/// [`run_jobs`], running only the job steps `keep` admits.
fn run_jobs_keeping(
    root: &Path,
    mode: &str,
    first: &[Step],
    jobs: &[&'static Job],
    not_selected: &[(&'static Job, String)],
    keep: &dyn Fn(&Step) -> bool,
    keep_going: bool,
) -> Result<()> {
    run_jobs_results(
        root,
        mode,
        first,
        jobs,
        not_selected,
        keep,
        None,
        keep_going,
    )
    .map(|_| ())
}

/// Keeps process substitution outside planning, internal checks and completion evidence.
struct CommandRunner<'a> {
    status: &'a mut dyn FnMut(&mut Command) -> std::io::Result<std::process::ExitStatus>,
    output: &'a mut dyn FnMut(&mut Command) -> std::io::Result<std::process::Output>,
}

/// Runs the jobs with real commands, each job's line going to the gate log as run `mode`.
#[allow(clippy::too_many_arguments)]
fn run_jobs_results(
    root: &Path,
    mode: &str,
    first: &[Step],
    jobs: &[&'static Job],
    not_selected: &[(&'static Job, String)],
    keep: &dyn Fn(&Step) -> bool,
    mapped: Option<&Mapped>,
    keep_going: bool,
) -> Result<Vec<(String, Verdict)>> {
    let round = job_log::Round::open(root, mode);
    run_jobs_reusing_with(
        root,
        first,
        jobs,
        not_selected,
        keep,
        mapped,
        &mut CommandRunner {
            status: &mut Command::status,
            output: &mut Command::output,
        },
        None,
        None,
        keep_going,
        round.as_ref(),
    )
}

/// A recipe pass covers only explicitly equal commands, never a job's internal checks.
struct RecipeReuse {
    scope: serde_json::Value,
    producer: serde_json::Value,
    stamp: Option<crate::gate_stamp::Stamp>,
    reused: Vec<serde_json::Value>,
}

impl RecipeReuse {
    fn load(root: &Path, mut scope: serde_json::Value) -> Result<Self> {
        let producer = crate::gate_stamp::recipe_producer(root)?;
        scope["recipe_producer"] = producer.clone();
        let tree = producer["identity"]["tree"]
            .as_str()
            .context("no recipe tree")?;
        let stamp = crate::gate_stamp::load(root, tree)?;
        Ok(Self {
            scope,
            producer,
            stamp,
            reused: Vec::new(),
        })
    }

    fn covers(&mut self, root: &Path, job: &str, step: &Step) -> bool {
        // The recipe invokes this exact external group. No equivalence is declared for
        // rustdoc, feature variants, related vitest, internal tasks or browser steps.
        if job != "frontend-static" {
            return false;
        }
        // A step the pinned CPython runs names no program the recipe could compare.
        let Action::Cmd {
            program,
            args,
            cwd,
            target_dir,
            env,
            pinned_python: false,
        } = &step.action
        else {
            return false;
        };
        let relative = |path: &Path| path.strip_prefix(root).ok().map(|p| Path::new("/").join(p));
        let (Some(program), Some(cwd)) = (relative(program), relative(cwd)) else {
            return false;
        };
        let command = serde_json::json!({
            "program": program, "args": args, "cwd": cwd,
            "target_dir": target_dir, "env": env,
        });
        if !frontend_static_commands()
            .as_array()
            .is_some_and(|commands| commands.contains(&command))
        {
            return false;
        }
        let Some(stamp) = &self.stamp else {
            return false;
        };
        let Some(pass) = crate::gate_stamp::qualified_pass(
            stamp,
            "frontend-static",
            &self.scope,
            &self.producer,
        ) else {
            return false;
        };
        println!(
            "  REUSE {} from {} ({})",
            step.label,
            pass.gate,
            stamp.path.display()
        );
        self.reused.push(serde_json::json!({
            "job": job, "tier": "frontend-static", "command": command,
            "stamp": stamp.path, "tree": stamp.tree,
            "source_pass": {"head": pass.head, "gate": pass.gate, "tiers": pass.tiers,
                "scope": pass.scope, "flakes": pass.flakes},
        }));
        true
    }
}

/// Runs `first`, then `jobs`, and prints the summary. A red first step ends the run there,
/// `keep_going` or not: every planned job is NOT RUN, so nothing that builds starts. A job step
/// with a first step's label already passed in this run and does not run again.
#[allow(clippy::too_many_arguments)]
fn run_jobs_reusing_with(
    root: &Path,
    first: &[Step],
    jobs: &[&'static Job],
    not_selected: &[(&'static Job, String)],
    keep: &dyn Fn(&Step) -> bool,
    mapped: Option<&Mapped>,
    runner: &mut CommandRunner<'_>,
    reuse: Option<&mut RecipeReuse>,
    ledger: Option<&mut crate::gate_stamp::JobLedger>,
    keep_going: impl Into<PastRed>,
    log: Option<&job_log::Round>,
) -> Result<Vec<(String, Verdict)>> {
    let run = run_jobs_summarised(
        root,
        first,
        jobs,
        not_selected,
        keep,
        mapped,
        runner,
        reuse,
        ledger,
        keep_going,
        log,
    )?;
    report(&run.results, &run.left_out, &run.reruns, &run.times)?;
    Ok(run
        .results
        .into_iter()
        .map(|(name, verdict)| (name.to_owned(), verdict))
        .collect())
}

/// What a run's summary is made of ([`summary_lines`]).
struct RunSummary {
    results: Vec<(&'static str, Verdict)>,
    left_out: Vec<(String, String)>,
    reruns: JobReruns,
    times: job_times::Times,
}

/// [`run_jobs_reusing_with`] up to its summary, which it returns unprinted.
#[allow(clippy::too_many_arguments)]
fn run_jobs_summarised(
    root: &Path,
    first: &[Step],
    jobs: &[&'static Job],
    not_selected: &[(&'static Job, String)],
    keep: &dyn Fn(&Step) -> bool,
    mapped: Option<&Mapped>,
    runner: &mut CommandRunner<'_>,
    mut reuse: Option<&mut RecipeReuse>,
    ledger: Option<&mut crate::gate_stamp::JobLedger>,
    keep_going: impl Into<PastRed>,
    log: Option<&job_log::Round>,
) -> Result<RunSummary> {
    let past = keep_going.into();
    // The run service's marker is read once, here; the e2e job's step runner judges it.
    let job_marker = gate_checkout::job_marker();
    let mut plan: Vec<(&'static Job, Option<String>)> =
        jobs.iter().map(|j| (*j, host_skip(j))).collect();
    plan.sort_by_key(|(j, _)| JOBS.iter().position(|k| k.name == j.name));

    let mut missing: Vec<String> = Vec::new();
    // Each job that needs a missing tool, with the tools it lacks.
    let mut unready: std::collections::BTreeMap<&str, Vec<&str>> = Default::default();
    let mut probed: BTreeSet<&str> = BTreeSet::new();
    for (j, skip) in &plan {
        if skip.is_some() {
            continue;
        }
        for tool in j.tools {
            if probed.insert(tool.what) && !probe_with(root, &tool.probe, runner) {
                let users: Vec<_> = plan
                    .iter()
                    .filter(|(k, s)| s.is_none() && k.tools.iter().any(|t| t.what == tool.what))
                    .map(|(k, _)| k.name)
                    .collect();
                for user in &users {
                    unready.entry(user).or_default().push(tool.what);
                }
                missing.push(format!(
                    "  missing {} (needed by {})\n      install: {}",
                    tool.what,
                    users.join(", "),
                    tool.hint
                ));
            }
        }
    }
    if !missing.is_empty() && past == PastRed::EveryJob {
        eprintln!(
            "\x1b[31mci-job: prerequisites missing; the jobs that need them fail, the rest \
             run:\x1b[0m"
        );
        for m in &missing {
            eprintln!("{m}");
        }
    } else if !missing.is_empty() {
        eprintln!("\x1b[31mci-job: prerequisites missing; nothing was run:\x1b[0m");
        for m in &missing {
            eprintln!("{m}");
        }
        println!("CI_JOB_RESULT: FAIL (prerequisites)");
        bail!("{} ci-job prerequisite(s) missing", missing.len());
    }

    let started = std::time::Instant::now();
    let (mut job_took, mut step_took) = (Vec::new(), Vec::new());
    let mut logged: BTreeSet<&'static str> = BTreeSet::new();
    let mut first_verdict = None;
    if !first.is_empty() {
        println!("\n\x1b[1m■ ci-job {FIRST_STEPS}\x1b[0m");
        let start = std::time::Instant::now();
        let ran = run_steps_with(
            root,
            FIRST_STEPS,
            first,
            None,
            runner,
            &mut step_took,
            &mut Vec::new(),
        );
        let took = start.elapsed();
        job_took.push((FIRST_STEPS, took));
        let verdict = match ran {
            Ok(()) => Verdict::Pass,
            Err(e) => Verdict::Fail(format!("{e:#}")),
        };
        if let Some(log) = log {
            log_job(log, FIRST_STEPS, &verdict, Some(took), std::iter::empty());
            logged.insert(FIRST_STEPS);
        }
        first_verdict = Some(verdict);
    }
    let first_red = matches!(first_verdict, Some(Verdict::Fail(_)));
    let left_out = not_selected_step_lines(plan.iter().map(|(j, _)| *j), mapped);
    let mut run_one = |j: &'static Job, mine: &mut Vec<Rerun>| {
        println!("\n\x1b[1m■ ci-job {}\x1b[0m", j.name);
        if let Some(tools) = unready.get(j.name) {
            return Verdict::Fail(format!("prerequisites missing: {}", tools.join(", ")));
        }
        let kept: Vec<Step> = match mapped {
            Some(m) => steps_with_packages(j, root, Some(m)),
            None => steps(j, root),
        }
        .into_iter()
        .filter(|s| keep(s) && !first.iter().any(|f| f.label == s.label))
        .collect();
        if kept.is_empty() {
            return Verdict::Fail(
                "no admitted steps; empty filtering cannot prove a job".to_owned(),
            );
        }
        let uncovered: Vec<_> = kept
            .into_iter()
            .filter(|step| {
                !reuse
                    .as_deref_mut()
                    .is_some_and(|r| r.covers(root, j.name, step))
            })
            .collect();
        // The tests the tier-stamp runs this job leans on reran, named as this job's own.
        let mut leaned: BTreeSet<String> = BTreeSet::new();
        for step in reuse.as_deref().into_iter().flat_map(|r| &r.reused) {
            if step["job"] != j.name {
                continue;
            }
            match crate::gate_stamp::stamp_reruns(&step["source_pass"]) {
                Ok(flakes) => {
                    for r in flakes {
                        if leaned.insert(r.test.clone()) {
                            mine.push(r);
                        }
                    }
                }
                Err(e) => return Verdict::Fail(format!("{e:#}")),
            }
        }
        // This run executed nothing, so it is not this run's pass: it names the tier-stamp run
        // and the ledger records nothing for it.
        if uncovered.is_empty()
            && let Some(step) = reuse.as_deref().and_then(|r| r.reused.last())
        {
            let source = &step["source_pass"];
            let head = source["head"].as_str().unwrap_or("");
            return Verdict::Reused(format!(
                "every step passed in gate {} at {} ({})",
                source["gate"].as_str().unwrap_or("?"),
                &head[..head.len().min(12)],
                step["stamp"].as_str().unwrap_or("?")
            ));
        }
        let (target, marker) = e2e_inputs(
            j.name,
            root,
            std::env::var_os("CARGO_TARGET_DIR").as_deref(),
            job_marker.as_deref(),
        );
        run_job_steps(
            root,
            j.name,
            target.as_deref(),
            marker,
            &uncovered,
            &mut *runner,
            &mut step_took,
            mine,
        )
    };
    let (mut results, reruns) = if first_red {
        let why = format!("{FIRST_STEPS} failed first; nothing runs after it, {KEEP_GOING} too");
        let not_run = plan
            .iter()
            .map(|(j, _)| (j.name, Verdict::NotRun(why.clone())));
        (not_run.collect(), Vec::new())
    } else {
        job_verdicts_recording(plan, past, ledger, |j| {
            let start = std::time::Instant::now();
            let mut mine = Vec::new();
            let verdict = run_one(j, &mut mine);
            let took = start.elapsed();
            job_took.push((j.name, took));
            // Written the moment the job ends, so a run killed later keeps this job's line.
            if let Some(log) = log {
                log_job(log, j.name, &verdict, Some(took), mine.iter());
                logged.insert(j.name);
            }
            (verdict, mine)
        })
    };
    if let Some(verdict) = first_verdict {
        results.insert(0, (FIRST_STEPS, verdict));
    }
    for (j, why) in not_selected {
        results.push((j.name, Verdict::NotSelected(why.clone())));
    }
    // Reused, skipped, not-run and not-selected jobs ran nothing here, so they have no time.
    if let Some(log) = log {
        for (name, verdict) in results.iter().filter(|(n, _)| !logged.contains(n)) {
            let theirs = reruns.iter().filter(|(j, _)| j == name).map(|(_, r)| r);
            log_job(log, name, verdict, None, theirs);
        }
    }
    let times = job_times::Times {
        jobs: job_took,
        steps: step_took,
        total: started.elapsed(),
    };
    Ok(RunSummary {
        results,
        left_out,
        reruns,
        times,
    })
}

/// Appends job `name`'s line to the gate log. The verdict is only read.
fn log_job<'a>(
    log: &job_log::Round,
    name: &str,
    verdict: &Verdict,
    took: Option<std::time::Duration>,
    reruns: impl Iterator<Item = &'a Rerun>,
) {
    let (result, pass, why) = match verdict {
        Verdict::Pass => ("pass", true, None),
        Verdict::Reused(w) => ("reused", true, Some(w.as_str())),
        Verdict::Fail(w) => ("fail", false, Some(w.as_str())),
        Verdict::Skip(w) => ("skip", false, Some(w.as_str())),
        Verdict::NotSelected(w) => ("not-selected", false, Some(w.as_str())),
        Verdict::NotRun(w) => ("not-run", false, Some(w.as_str())),
    };
    log.job(&job_log::JobLine {
        job: name,
        result,
        pass,
        secs: took.map(|d| d.as_secs_f64()),
        rerun_tests: reruns.map(|r| r.test.clone()).collect(),
        why,
    });
}

/// The build folder and the run service's marker job `name` takes: only the e2e job holds a mark
/// beside the build folder, so only it looks one up and gets `job_marker`; every other job gets
/// neither.
fn e2e_inputs<'a>(
    name: &str,
    root: &Path,
    cargo_target_dir: Option<&std::ffi::OsStr>,
    job_marker: Option<&'a Path>,
) -> (Option<PathBuf>, Option<&'a Path>) {
    if name == E2E {
        (
            if gate_checkout::is_gate(root) {
                gate_checkout::gate_target(root)
            } else {
                gate_checkout::target_dir(root, cargo_target_dir)
            },
            job_marker,
        )
    } else {
        (None, None)
    }
}

/// Runs the steps of job `name` that this run executes. The e2e job holds the gate's e2e mark
/// ([`gate_checkout::e2e_running`], beside build folder `target_dir`) for exactly that span, on
/// pass and on failure alike, so other sessions start no heavy run while it runs. The e2e job
/// fails before its first step when `job_marker` (the run service's marker) is named but no mark
/// can be written, when its mark has no home, is not `job_marker` when that is named, or cannot
/// be made fresh. Each step's time goes into `took`, and each test a step passed only by its
/// reruns into `reruns`.
#[allow(clippy::too_many_arguments)]
fn run_job_steps(
    root: &Path,
    name: &str,
    target_dir: Option<&Path>,
    job_marker: Option<&Path>,
    steps: &[Step],
    runner: &mut CommandRunner<'_>,
    took: &mut Vec<job_times::StepTime>,
    reruns: &mut Vec<Rerun>,
) -> Verdict {
    let e2e_running_guard = if name == E2E {
        match gate_checkout::e2e_running(root, target_dir, job_marker) {
            Ok(mark) => mark,
            Err(e) => return Verdict::Fail(format!("{e:#}")),
        }
    } else {
        None
    };
    let child_target = e2e_running_guard.as_ref().and(target_dir);
    match run_steps_with(root, name, steps, child_target, runner, took, reruns) {
        Ok(()) => Verdict::Pass,
        Err(e) => Verdict::Fail(format!("{e:#}")),
    }
}

/// Each planned job's verdict, in plan order: a host skip is SKIP and `run` judges the rest.
/// After the first failed job every later one is NOT RUN, unless `keep_going`; after a failed
/// [`QUICK_JOBS`] job every later one is NOT RUN, `keep_going` too. Only a real FAIL ends the run:
/// a skipped or reused quick job ends nothing.
fn job_verdicts(
    plan: Vec<(&'static Job, Option<String>)>,
    keep_going: impl Into<PastRed>,
    mut run: impl FnMut(&'static Job) -> Verdict,
) -> Vec<(&'static str, Verdict)> {
    let past = keep_going.into();
    let mut results = Vec::new();
    let mut first_failed: Option<&'static str> = None;
    let mut quick_failed: Option<&'static str> = None;
    for (j, skip) in plan {
        if let Some(failed) = quick_failed {
            results.push((
                j.name,
                Verdict::NotRun(format!(
                    "{failed} failed, and it is a quick check: nothing runs after it, \
                     {KEEP_GOING} too"
                )),
            ));
            continue;
        }
        if let Some(failed) = first_failed.filter(|_| !past.keeps_going()) {
            results.push((j.name, Verdict::NotRun(stopped_after(failed, past))));
            continue;
        }
        let verdict = match skip {
            Some(why) => {
                println!("\n\x1b[33m■ ci-job {}: SKIP — {why}\x1b[0m", j.name);
                Verdict::Skip(why)
            }
            None => run(j),
        };
        if matches!(verdict, Verdict::Fail(_)) {
            first_failed.get_or_insert(j.name);
            if past.keeps_going() && QUICK_JOBS.contains(&j.name) {
                quick_failed = Some(j.name);
            }
        }
        results.push((j.name, verdict));
    }
    results
}

/// Why a job is NOT RUN after the run stopped at job `failed`, its first red one. Where
/// [`KEEP_GOING`] works, it says so.
fn stopped_after(failed: &str, past: PastRed) -> String {
    if past == PastRed::RoundStop {
        format!("{failed} failed first; a gate round stops at its first red job")
    } else {
        format!("{failed} failed first; {KEEP_GOING} runs it")
    }
}

/// What a multi-job run does after a red job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PastRed {
    /// It stops; [`KEEP_GOING`] would run past the red.
    Stop,
    /// A gate round: it stops, and [`KEEP_GOING`] is ignored ([`round_keeps_going`]).
    RoundStop,
    /// [`KEEP_GOING`]: it runs past a red job, but not past a red first step or quick job.
    KeepGoing,
    /// The nightly: it runs every job, whatever the others' verdicts, and a missing tool fails
    /// only the jobs that need it.
    EveryJob,
}

impl PastRed {
    fn keeps_going(self) -> bool {
        matches!(self, PastRed::KeepGoing | PastRed::EveryJob)
    }
}

impl From<bool> for PastRed {
    fn from(keep_going: bool) -> Self {
        if keep_going {
            PastRed::KeepGoing
        } else {
            PastRed::Stop
        }
    }
}

/// Each test a job passed only by its reruns, with the job.
type JobReruns = Vec<(&'static str, Rerun)>;

/// [`job_verdicts`] with the per-job ledger: a job it holds a pass for on this exact key is
/// REUSED, not run, and a job that really PASSES is recorded at once, with the tests it passed
/// only by their reruns, so a later red loses nothing. A failed, skipped or not-run job records
/// nothing. `run` gives each job's verdict and those tests. Every such test comes back with its
/// job, a reused pass's own among them, so the summary and its token name each one.
fn job_verdicts_recording(
    plan: Vec<(&'static Job, Option<String>)>,
    keep_going: impl Into<PastRed>,
    mut ledger: Option<&mut crate::gate_stamp::JobLedger>,
    mut run: impl FnMut(&'static Job) -> (Verdict, Vec<Rerun>),
) -> (Vec<(&'static str, Verdict)>, JobReruns) {
    let mut named: JobReruns = Vec::new();
    let results = job_verdicts(plan, keep_going, |j| {
        let Some(ledger) = ledger.as_deref_mut() else {
            let (verdict, reruns) = run(j);
            named.extend(reruns.into_iter().map(|r| (j.name, r)));
            return verdict;
        };
        if let Some(pass) = ledger.reuse(j.name) {
            let mut from = format!(
                "passed by run {} at {} on this tree",
                pass.run,
                crate::gate_stamp::utc(pass.at)
            );
            if !pass.reruns.is_empty() {
                let tests: Vec<&str> = pass.reruns.iter().map(|r| r.test.as_str()).collect();
                from.push_str(&format!(
                    ", with {} RERUN PASS x{RERUNS}: {}",
                    tests.len(),
                    tests.join(", ")
                ));
            }
            println!("\n\x1b[1m■ ci-job {}: REUSED — {from}\x1b[0m", j.name);
            named.extend(pass.reruns.iter().map(|r| (j.name, r.clone())));
            return Verdict::Reused(from);
        }
        let (verdict, reruns) = run(j);
        if matches!(verdict, Verdict::Pass)
            && let Err(e) = ledger.record(j.name, RealPass(()), &reruns)
        {
            eprintln!("job-pass: {} passed but is not recorded: {e:#}", j.name);
        }
        named.extend(reruns.into_iter().map(|r| (j.name, r)));
        verdict
    });
    (results, named)
}

/// Prints the summary, its wall times and its `CI_JOB_RESULT` token; any failed job is an error.
fn report(
    results: &[(&str, Verdict)],
    left_out: &[(String, String)],
    reruns: &[(&str, Rerun)],
    times: &job_times::Times,
) -> Result<()> {
    println!("\nci-job summary:");
    for line in summary_lines(results, left_out, reruns, times) {
        println!("{line}");
    }
    let count = |f: fn(&Verdict) -> bool| results.iter().filter(|(_, v)| f(v)).count();
    let failed = count(|v| matches!(v, Verdict::Fail(_)));
    let not_run = count(|v| matches!(v, Verdict::NotRun(_)));
    if failed > 0 {
        bail!("{failed} ci-job(s) failed");
    }
    if not_run > 0 {
        bail!("{not_run} ci-job(s) not run");
    }
    Ok(())
}

/// The summary's lines: each job's, each step a selection left out ([`steps_not_selected`]),
/// each test a job passed only by its reruns, the wall times, then the `CI_JOB_RESULT` token. A
/// pass that leaned on a rerun says so in its token.
fn summary_lines(
    results: &[(&str, Verdict)],
    left_out: &[(String, String)],
    reruns: &[(&str, Rerun)],
    times: &job_times::Times,
) -> Vec<String> {
    let count = |f: fn(&Verdict) -> bool| results.iter().filter(|(_, v)| f(v)).count();
    let failed = count(|v| matches!(v, Verdict::Fail(_)));
    let skipped = count(|v| matches!(v, Verdict::Skip(_)));
    let not_run = count(|v| matches!(v, Verdict::NotRun(_)));
    let mut out: Vec<String> = results
        .iter()
        .map(|(name, v)| summary_line(name, v, times))
        .collect();
    out.extend(
        left_out
            .iter()
            .map(|(name, why)| job_times::job_line("NOT SELECTED", "", name, Some(why))),
    );
    out.extend(
        reruns
            .iter()
            .map(|(job, r)| format!("  RERUN PASS x{RERUNS}: {} ({job})", r.test)),
    );
    out.extend(times.tail());
    let rerun_note = format!("{} RERUN PASS x{RERUNS}, named above", reruns.len());
    out.push(match (failed, not_run, skipped, reruns.len()) {
        (0, 0, 0, 0) => "CI_JOB_RESULT: PASS".to_owned(),
        (0, 0, 0, _) => format!("CI_JOB_RESULT: PASS ({rerun_note})"),
        (0, 0, s, 0) => {
            format!("CI_JOB_RESULT: PASS ({s} SKIPPED — named above; not a pass for those)")
        }
        (0, 0, s, _) => format!(
            "CI_JOB_RESULT: PASS ({s} SKIPPED — named above; not a pass for those; {rerun_note})"
        ),
        // Only a failed job stops a run, so this is unreachable; it stays loud, never a pass.
        (0, n, _, _) => format!("CI_JOB_RESULT: FAIL ({n} NOT RUN)"),
        (f, 0, _, _) => format!("CI_JOB_RESULT: FAIL ({f} failed)"),
        (f, n, _, _) => format!("CI_JOB_RESULT: FAIL ({f} failed, {n} NOT RUN)"),
    });
    out
}

/// A job's summary line: a job that ran shows its time, a reused one `reused`, the rest none.
fn summary_line(name: &str, v: &Verdict, times: &job_times::Times) -> String {
    let took = || times.job(name).map(job_times::duration).unwrap_or_default();
    let (word, time, why) = match v {
        Verdict::Pass => ("PASS", took(), None),
        Verdict::Reused(from) => ("REUSED", "reused".to_owned(), Some(from.as_str())),
        Verdict::Fail(e) => ("FAIL", took(), Some(e.lines().next().unwrap_or(""))),
        Verdict::Skip(why) => ("SKIP", String::new(), Some(why.as_str())),
        Verdict::NotSelected(why) => ("NOT SELECTED", String::new(), Some(why.as_str())),
        Verdict::NotRun(why) => ("NOT RUN", String::new(), Some(why.as_str())),
    };
    job_times::job_line(word, &time, name, why)
}

#[cfg(test)]
fn run_steps(root: &Path, steps: &[Step]) -> Result<()> {
    run_steps_with(
        root,
        "test",
        steps,
        None,
        &mut CommandRunner {
            status: &mut Command::status,
            output: &mut Command::output,
        },
        &mut Vec::new(),
        &mut Vec::new(),
    )
}

/// Runs `steps` one after another. Each test a step passed only by its reruns goes into
/// `reruns`, whatever the later steps do.
fn run_steps_with(
    root: &Path,
    job: &str,
    steps: &[Step],
    child_target: Option<&Path>,
    runner: &mut CommandRunner<'_>,
    took: &mut Vec<job_times::StepTime>,
    reruns: &mut Vec<Rerun>,
) -> Result<()> {
    let mut failed: Vec<&str> = Vec::new();
    let mut stopped = false;
    for step in steps {
        if stopped && !step.always {
            continue;
        }
        println!("\n\x1b[1m▶ {}\x1b[0m", step.label);
        let ran = job_times::timed(took, job, &step.label, || {
            run_step(root, step, child_target, runner)
        });
        match ran {
            Ok(passed) => reruns.extend(passed),
            Err(e) => {
                eprintln!("\x1b[31m{e:#}\x1b[0m");
                failed.push(&step.label);
                if !step.independent {
                    stopped = true;
                }
            }
        }
    }
    match failed.len() {
        0 => Ok(()),
        n => bail!("{n} step(s) failed: {}", failed.join("; ")),
    }
}

/// Runs one step. A step with no build folder of its own builds in `child_target`, and so do
/// its test list and its reruns. A failed reported step passes only when every test that failed
/// in it timed out and then passed alone twice ([`reruns`]); those tests come back, for the
/// summary and the receipt to name.
fn run_step(
    root: &Path,
    step: &Step,
    child_target: Option<&Path>,
    runner: &mut CommandRunner<'_>,
) -> Result<Vec<Rerun>> {
    let args = match &step.action {
        Action::Task(f) => {
            return f(root)
                .map(|()| Vec::new())
                .with_context(|| format!("step failed: {}", step.label));
        }
        Action::Cmd { args, .. } => args,
    };
    if let Some(dir) = reruns::target_dir(step, child_target) {
        println!("  CARGO_TARGET_DIR={}", dir.display());
    }
    let mut c = reruns::command(step, args, child_target)?;
    let reports = match step.report {
        Some(kind) => {
            let r = reruns::Reports::open(root, kind).with_context(|| {
                format!("step failed: `{}`: no place for its report", step.label)
            })?;
            r.prepare(&mut c, "first")?;
            Some((kind, r))
        }
        None => None,
    };
    let status =
        (runner.status)(&mut c).with_context(|| format!("failed to spawn `{}`", step.label))?;
    if status.success() {
        return Ok(Vec::new());
    }
    let failed = format!("step failed: `{}` exited with {status}", step.label);
    let Some((kind, reports)) = &reports else {
        bail!("{failed}");
    };
    match reruns::settle_timeouts(root, step, child_target, *kind, status, reports, runner) {
        Ok(passed) => {
            for r in &passed {
                println!("RERUN PASS x{RERUNS}: {}", r.test);
            }
            Ok(passed)
        }
        Err(why) => bail!("{failed}\n  {}", why.join("\n  ")),
    }
}

fn probe_with(root: &Path, p: &Probe, runner: &mut CommandRunner<'_>) -> bool {
    match p {
        Probe::OnPath(names) => names.iter().any(|n| on_path(n)),
        Probe::Runs(program, args) => (runner.status)(
            Command::new(program)
                .args(*args)
                .current_dir(root)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null()),
        )
        .map(|s| s.success())
        .unwrap_or(false),
        Probe::Reports(program, args, prefix) => (runner.output)(
            Command::new(program)
                .args(*args)
                .current_dir(root)
                .stderr(std::process::Stdio::null()),
        )
        .is_ok_and(|o| {
            o.status.success()
                && String::from_utf8_lossy(&o.stdout)
                    .trim()
                    .starts_with(prefix)
        }),
        Probe::File(rel) => root.join(rel).is_file(),
        // Asked through the runner, in the folder the lint steps run in.
        Probe::PinnedPython => {
            let path = std::env::var_os("PATH");
            pinned_python::find(
                PYTHON_PIN,
                path.as_deref(),
                &pinned_python::known_places(PYTHON_PIN),
                &mut |candidate| {
                    pinned_python::ask_with(candidate, root, PYTHON_PIN, &mut *runner.output)
                },
            )
            .is_ok()
        }
    }
}

pub(crate) fn on_path(name: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| is_executable(&dir.join(name)))
}

#[cfg(unix)]
pub(crate) fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata()
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
pub(crate) fn is_executable(p: &Path) -> bool {
    p.is_file() || p.with_extension("exe").is_file() || p.with_extension("cmd").is_file()
}

/// The directories holding a vitest project, read from the tracked `files`.
///
/// A project is a dir with a `vitest.config.*` or `vitest.workspace.*`, or a `package.json` or
/// `vite.config.*` naming vitest at all: `mobile/` has no config file and runs on vitest's defaults.
/// The text test over-reads on purpose — a dir wrongly read as a project is a loud refusal, a dir
/// missed is a suite no gate runs. `docs/` and `fixtures/` are frozen captures, never run.
fn vitest_projects_in(
    files: &[&str],
    read: &dyn Fn(&str) -> Result<String>,
) -> Result<BTreeSet<String>> {
    let mut out = BTreeSet::new();
    for f in files {
        if f.starts_with("docs/") || f.starts_with("fixtures/") {
            continue;
        }
        let (dir, name) = f.rsplit_once('/').unwrap_or((".", f));
        let project = if name.starts_with("vitest.config.") || name.starts_with("vitest.workspace.")
        {
            true
        } else if name == "package.json" || name.starts_with("vite.config.") {
            read(f)?.contains("vitest")
        } else {
            false
        };
        if project {
            out.insert(dir.to_owned());
        }
    }
    Ok(out)
}

/// `VITEST_PROJECTS` against the projects the tree holds, both ways.
fn vitest_projects_problems(found: &BTreeSet<String>) -> Vec<String> {
    let listed: BTreeSet<String> = VITEST_PROJECTS.iter().map(|p| (*p).to_owned()).collect();
    let mut out: Vec<String> = found
        .difference(&listed)
        .map(|d| {
            format!(
                "{d}/ holds a vitest project that VITEST_PROJECTS in xtask/src/ci_job.rs does not \
                 name, so no gate runs its suite"
            )
        })
        .collect();
    out.extend(listed.difference(found).map(|d| {
        format!("VITEST_PROJECTS names {d}/, which holds no vitest project in the tracked tree")
    }));
    out
}

/// What is wrong with `VITEST_PROJECTS` against the tracked tree; empty when nothing is.
pub(crate) fn vitest_projects_problems_in(root: &Path) -> Result<Vec<String>> {
    let tracked = git(root, &["ls-files"])?
        .context("`git ls-files` failed, so the vitest projects in the tree cannot be listed")?;
    let files: Vec<&str> = tracked.lines().collect();
    let found = vitest_projects_in(&files, &|f| {
        std::fs::read_to_string(root.join(f)).with_context(|| format!("reading {f}"))
    })?;
    Ok(vitest_projects_problems(&found))
}

fn vitest_projects_check(root: &Path) -> Result<()> {
    let problems = vitest_projects_problems_in(root)?;
    if problems.is_empty() {
        println!("vitest projects: {}", VITEST_PROJECTS.join(", "));
        return Ok(());
    }
    for p in &problems {
        eprintln!("  {p}");
    }
    bail!("{} vitest project problem(s), listed above", problems.len())
}

#[cfg(test)]
fn read_toml(path: &Path) -> Result<toml::Table> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    text.parse::<toml::Table>()
        .with_context(|| format!("parsing {}", path.display()))
}

#[cfg(test)]
fn normalize(p: &Path) -> Result<PathBuf> {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    bail!("{} escapes the workspace root", p.display());
                }
            }
            Component::Normal(s) => out.push(s),
            Component::RootDir | Component::Prefix(_) => {
                bail!("{} is absolute", p.display())
            }
        }
    }
    Ok(out)
}

pub(crate) fn git(root: &Path, args: &[&str]) -> Result<Option<String>> {
    let out = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .with_context(|| format!("failed to spawn `git {}`", args.join(" ")))?;
    Ok(out
        .status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned()))
}

pub(crate) fn changed_files(root: &Path, args: &[&str]) -> Result<Vec<String>> {
    let mut full = vec!["diff", "--name-only", "--no-renames"];
    full.extend_from_slice(args);
    let out = git(root, &full)?.with_context(|| format!("`git {}` failed", full.join(" ")))?;
    Ok(out
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect())
}

/// The merge-base a local run compares against: the upstream if one is set, else
/// `origin/main`. `None` when neither resolves.
pub(crate) fn local_base(root: &Path) -> Result<Option<(String, String)>> {
    for (label, rev) in [
        ("@{upstream}", "@{upstream}"),
        ("origin/main", "origin/main"),
    ] {
        if git(root, &["rev-parse", "--verify", "--quiet", rev])?.is_some()
            && let Some(base) = git(root, &["merge-base", "HEAD", rev])?
        {
            return Ok(Some((label.to_owned(), base)));
        }
    }
    Ok(None)
}

/// Runs every selected job of `changed`, a recorded pass on the same tree included.
const NO_REUSE: &str = "--no-reuse";

/// `ci-job changed`'s arguments.
#[derive(Debug, Default, PartialEq, Eq)]
struct ChangedArgs {
    base: Option<String>,
    keep_going: bool,
    no_reuse: bool,
}

fn changed_args(args: &[String]) -> Result<ChangedArgs> {
    let mut out = ChangedArgs::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            KEEP_GOING => out.keep_going = true,
            NO_REUSE => out.no_reuse = true,
            "--base" => {
                out.base = Some(
                    it.next()
                        .filter(|b| !b.is_empty())
                        .context("ci-job changed: --base needs a revision")?
                        .clone(),
                )
            }
            other => bail!("ci-job changed: unexpected argument '{other}'"),
        }
    }
    Ok(out)
}

/// Select full local check groups against the resolved base, including working-tree changes.
/// A job with a recorded PASS on this exact clean tree, base and fingerprint is reused, not run,
/// unless [`NO_REUSE`]; each job that passes here is recorded as it passes. When origin/main is
/// past HEAD's merge-base by docs or rules alone, the base is that merge-base
/// ([`crate::gate_stamp::pin_tested_base`]).
fn changed(root: &Path, args: &[String]) -> Result<()> {
    let ChangedArgs {
        base: explicit_base,
        keep_going,
        no_reuse,
    } = changed_args(args)?;
    let keep_going = round_keeps_going(root, keep_going);
    refuse_merge_narrowing(|key| std::env::var_os(key).is_some())?;
    let observed = crate::gate_stamp::completion_identity(root)?;
    let requested = explicit_base.as_deref().unwrap_or("origin/main");
    let resolved = git(
        root,
        &["rev-parse", "--verify", &format!("{requested}^{{commit}}")],
    )?
    .context("ci-job changed: cannot resolve base")?;
    if observed["base"].as_str() != Some(resolved.as_str()) {
        bail!("ci-job changed: merge proof requires the resolved origin/main base");
    }
    let before = crate::gate_stamp::pin_tested_base(root, observed)?;
    let (label, base) = ("--base", resolved);
    let pkgs = gate_map::Packages::load(root)?;
    let (_, files, mut plan) =
        gate_map::plan_since(root, &pkgs, Some(&base), gate_map::Target::Local)?;
    println!(
        "ci-job changed: {} file(s) differ from {} ({label})",
        files.len(),
        &base[..base.len().min(12)]
    );
    let merge_base = git(root, &["merge-base", "HEAD", &base])?.context("no merge base")?;
    let bump = version_bump_of(root, &merge_base, &files);
    if bump.is_some() {
        plan = gate_map::plan(&pkgs, &version_readers(root)?);
    }
    let (run, skip) = match &bump {
        Some(b) => version_only_partition(b, &plan),
        None => partition(&plan),
    };
    let packages = gate_map::test_packages(&pkgs, &plan);
    if run.iter().any(|j| j.name == TEST) && packages.is_empty() {
        bail!("ci-job changed: selected test job has no mapped packages");
    }
    let selection = changed_selection(root, &packages, &plan);
    let mut scope = gate_map::stamp_scope(&pkgs, &plan, &merge_base);
    scope["backend_base"] = before["base"].clone();
    if let Some(b) = &bump {
        scope["version_only"] = serde_json::json!({"from": b.from, "to": b.to});
    }
    let mut reuse = RecipeReuse::load(root, scope)?;
    if crate::gate_stamp::moved_since(root, &before, &reuse.producer["identity"])?.is_some() {
        bail!("ci-job changed: identity moved before execution");
    }
    let mut ledger = crate::gate_stamp::job_ledger(
        root,
        &before,
        &ledger_scope_of(&reuse.scope, &selection),
        !no_reuse,
    )?;
    if no_reuse {
        println!("ci-job changed: {NO_REUSE}: every selected job runs");
    }
    let round = job_log::Round::open(root, "changed");
    let results = run_jobs_reusing_with(
        root,
        &first_steps(),
        &run,
        &skip,
        &|_| true,
        Some(&selection),
        &mut CommandRunner {
            status: &mut Command::status,
            output: &mut Command::output,
        },
        Some(&mut reuse),
        Some(&mut ledger),
        keep_going,
        round.as_ref(),
    )?;
    let jobs: Vec<_> = run.iter().map(|j| j.name).collect();
    let path = complete_changed_reusing(root, &before, &reuse, Some(&ledger), &jobs, &results)?;
    println!("changed-job receipt: {}", path.display());
    Ok(())
}

/// The bump `files`, changed since `base`, make when they move the shared version and nothing
/// else ([`crate::version_bump`]); `None` selects as for any change. It says which, when the
/// root manifest is among them.
fn version_bump_of(root: &Path, base: &str, files: &[String]) -> Option<crate::version_bump::Bump> {
    if !files.iter().any(|f| f == "Cargo.toml") {
        return None;
    }
    match crate::version_bump::prove_since(root, base, files) {
        Ok(b) => {
            println!(
                "ci-job changed: the change only moves the shared version from {} to {}: \
                 {FIRST_STEPS}, deps-security, {BUILD} and the tests of the packages that \
                 compile the version in run",
                b.from, b.to
            );
            Some(b)
        }
        Err(why) => {
            println!("ci-job changed: not a version bump alone: {why}");
            None
        }
    }
}

/// What a change that only moves the shared version runs: `deps-security` and [`BUILD`], after
/// the first steps every `changed` run takes, and [`TEST`] when `readers`, the gate map's plan
/// of [`version_readers`], selects it. Every other per-push job is NOT SELECTED, naming the bump.
/// The ruling: such a change runs the format and lock checks, the dependency scans and one build
/// of the workspace and the apps, and no clippy or doc. The tests stay for the code that compiles
/// the version in: a bump changes the provenance stored on edges, and with it the first ingest's
/// writes and an ingest checkpoint's digest, and the version a server or a tool reports.
fn version_only_partition(bump: &crate::version_bump::Bump, readers: &gate_map::Plan) -> Partition {
    let why = format!(
        "the change only moves the shared version from {} to {}",
        bump.from, bump.to
    );
    let mut run = Vec::new();
    let mut skip = Vec::new();
    let tests = partition(readers).0.iter().any(|j| j.name == TEST);
    for j in per_push_jobs() {
        if j.name == "deps-security" || (j.name == TEST && tests) {
            run.push(j);
        } else {
            skip.push((j, why.clone()));
        }
    }
    run.push(job(BUILD).expect("the build job is registered"));
    (run, skip)
}

/// Whether a clap derive attribute requests the package version rather than an explicit value.
fn clap_version(code: &[&str]) -> bool {
    for (i, opening) in code.windows(4).enumerate() {
        if !matches!(opening, ["#", "[", "command" | "clap", "("]) {
            continue;
        }
        let mut depth = 0usize;
        let mut start = i + 4;
        for (j, &token) in code.iter().enumerate().skip(start) {
            match token {
                "," | ")" if depth == 0 => {
                    if code[start..j] == ["version"] {
                        return true;
                    }
                    if token == ")" {
                        break;
                    }
                    start = j + 1;
                }
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
    }
    false
}

/// The tracked Rust files whose packages a version bump still tests ([`version_only_partition`]).
/// xtask does not read it, and as a path of the gate itself it would select everything.
pub(crate) fn version_readers(root: &Path) -> Result<Vec<String>> {
    let out = Command::new("git")
        .args([
            "grep",
            "-l",
            "-z",
            "-F",
            "-e",
            "CARGO_PKG_VERSION",
            "-e",
            "version",
            "--",
            "*.rs",
            ":(exclude)xtask/",
        ])
        .current_dir(root)
        .output()
        .context("spawning git grep for the version's readers")?;
    match out.status.code() {
        Some(0) => {
            let mut readers = Vec::new();
            for path in std::str::from_utf8(&out.stdout)?.split_terminator('\0') {
                let text = std::fs::read_to_string(root.join(path))
                    .with_context(|| format!("read {path}"))?;
                if !text.contains("CARGO_PKG_VERSION")
                    && !text.contains("crate_version")
                    && !text.contains("command")
                    && !text.contains("clap")
                {
                    continue;
                }
                let code = crate::env_guard::rust_code_with_literal(&text, "\"CARGO_PKG_VERSION\"");
                let tokens = crate::env_guard::tokens(&code);
                if tokens.windows(6).any(|w| {
                    matches!(
                        w,
                        [
                            "env" | "option_env",
                            "!",
                            "(" | "[" | "{",
                            "\"",
                            "CARGO_PKG_VERSION",
                            "\""
                        ]
                    )
                }) || tokens
                    .windows(3)
                    .any(|w| matches!(w, ["crate_version", "!", "(" | "[" | "{"]))
                    || clap_version(&tokens)
                {
                    readers.push(path.to_owned());
                }
            }
            Ok(readers)
        }
        Some(1) => Ok(Vec::new()),
        _ => bail!(
            "git grep for the version's readers failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ),
    }
}

/// Whether `changed` in `root` runs past a red job when `asked` ([`KEEP_GOING`]). A gate round
/// never does: it stops at its first red job, because every job after a red one only adds time to
/// a round that cannot land. A test that only timed out is no red here: its step reruns it alone
/// twice first, and the job passes when both reruns pass ([`reruns`]). Outside the gate's
/// checkout the flag still reports every red in one run.
fn round_keeps_going(root: &Path, asked: bool) -> PastRed {
    if !gate_checkout::is_gate(root) {
        return asked.into();
    }
    if asked {
        println!(
            "ci-job changed: {KEEP_GOING} is ignored in the gate's checkout: a gate round stops \
             at its first red job"
        );
    }
    PastRed::RoundStop
}

/// The receipt needs every selected job PASSED or REUSED, and, with a ledger, the run that
/// passed each one on this tree, which it names.
fn complete_changed_reusing(
    root: &Path,
    before: &serde_json::Value,
    reuse: &RecipeReuse,
    ledger: Option<&crate::gate_stamp::JobLedger>,
    jobs: &[&str],
    results: &[(String, Verdict)],
) -> Result<PathBuf> {
    require_selected_passes(jobs, results)?;
    let passed_by = match ledger {
        Some(l) => l.passed_by(jobs, &reuse.reused)?,
        None => Vec::new(),
    };
    crate::gate_stamp::record_changed_reusing(
        root,
        before,
        &reuse.scope,
        jobs,
        &reuse.reused,
        &passed_by,
        &receipt_reruns(&passed_by),
    )
}

/// Every test the receipt's jobs passed only by their reruns, named with its job, from the run
/// that passed each job ([`crate::gate_stamp::JobLedger::passed_by`]).
fn receipt_reruns(passed_by: &[serde_json::Value]) -> Vec<serde_json::Value> {
    passed_by
        .iter()
        .flat_map(|p| {
            p["reruns"].as_array().into_iter().flatten().map(|r| {
                serde_json::json!({
                    "job": p["job"], "suite": r["suite"], "test": r["test"], "passes": r["passes"],
                })
            })
        })
        .collect()
}

#[cfg(test)]
fn complete_changed(
    root: &Path,
    before: &serde_json::Value,
    scope: &serde_json::Value,
    jobs: &[&str],
    results: &[(String, Verdict)],
) -> Result<PathBuf> {
    require_selected_passes(jobs, results)?;
    crate::gate_stamp::record_changed(root, before, scope, jobs)
}

fn refuse_merge_narrowing(present: impl Fn(&str) -> bool) -> Result<()> {
    for key in [
        TEST_SHARD_ENV,
        E2E_SHARD_ENV,
        FRONTEND_UNIT_SHARD_ENV,
        FRONTEND_SELECTION_ENV,
        TEST_PACKAGES_ENV,
    ] {
        if present(key) {
            bail!("ci-job changed: merge proof refuses environment override {key} (even empty)");
        }
    }
    Ok(())
}

fn require_selected_passes(jobs: &[&str], results: &[(String, Verdict)]) -> Result<()> {
    for name in jobs {
        if !results.iter().any(|(job, verdict)| {
            job.as_str() == *name && matches!(verdict, Verdict::Pass | Verdict::Reused(_))
        }) {
            bail!("ci-job changed: selected job {name} did not PASS; no completion receipt");
        }
    }
    Ok(())
}

/// [`NIGHTLY_JOBS`] on the checkout as it stands, every one whatever the others' verdicts; it
/// switches no branch, and `run` holds the gate's checkout for the whole run
/// ([`checkout_holder`]). It names exactly what it tests ([`nightly_head`]), and its
/// `NIGHTLY_RESULT` token is the verdict, printed on every end, so a reader of the run's output
/// never finds none. On a clean tree with an `origin/main`, each job's pass is recorded against
/// the tree and that base ([`crate::gate_stamp::JobLedger`]), and a later run on the same pair
/// reuses it.
fn nightly(root: &Path, args: &[String]) -> Result<()> {
    let failed = |e: anyhow::Error| {
        println!("ci-job {NIGHTLY}: {e:#}");
        println!("NIGHTLY_RESULT: FAIL");
        e
    };
    if let Some(other) = args.first() {
        return Err(failed(anyhow::anyhow!(
            "ci-job {NIGHTLY}: unexpected argument '{other}'"
        )));
    }
    println!("{}", nightly_head(root).map_err(failed)?);
    let mut ledger = match nightly_ledger(root) {
        Ok(ledger) => Some(ledger),
        Err(why) => {
            println!("ci-job {NIGHTLY}: no pass is recorded or reused: {why:#}");
            None
        }
    };
    let result = run_nightly_jobs(
        root,
        &|_| true,
        &mut CommandRunner {
            status: &mut Command::status,
            output: &mut Command::output,
        },
        ledger.as_mut(),
    );
    println!(
        "NIGHTLY_RESULT: {}",
        if result.is_ok() { "PASS" } else { "FAIL" }
    );
    result.map(|_| ())
}

/// The nightly's own pass ledger. With none, a run reuses and records nothing and still runs
/// every job, so any failure here leaves the run without one rather than ending it.
fn nightly_ledger(root: &Path) -> Result<crate::gate_stamp::JobLedger> {
    let before = crate::gate_stamp::completion_identity(root)?;
    let scope = serde_json::json!({
        "mode": NIGHTLY,
        "recipe_producer": crate::gate_stamp::recipe_producer(root)?,
    });
    crate::gate_stamp::job_ledger(root, &before, &scope, true)
}

/// Runs every job of [`NIGHTLY_JOBS`], each whatever the verdict of the one before. A missing
/// tool fails only the jobs that need it ([`PastRed::EveryJob`]): a night without the pinned
/// CPython still runs `real-app` and `timing`.
fn run_nightly_jobs(
    root: &Path,
    keep: &dyn Fn(&Step) -> bool,
    runner: &mut CommandRunner<'_>,
    ledger: Option<&mut crate::gate_stamp::JobLedger>,
) -> Result<Vec<(String, Verdict)>> {
    let jobs: Vec<&'static Job> = NIGHTLY_JOBS
        .iter()
        .map(|name| job(name).expect("a nightly job is registered"))
        .collect();
    let round = job_log::Round::open(root, NIGHTLY);
    run_jobs_reusing_with(
        root,
        &[],
        &jobs,
        &[],
        keep,
        None,
        runner,
        None,
        ledger,
        PastRed::EveryJob,
        round.as_ref(),
    )
}

/// The line that names exactly what a nightly run tests: the commit, the branch or `detached`,
/// whether the tree is clean, and how many files differ from `origin/main` (`git diff
/// --name-only origin/main HEAD`), `unknown` when `origin/main` cannot be read. The checkout is
/// the gate's, which holds batch branches too, and the nightly tests it as it stands.
fn nightly_head(root: &Path) -> Result<String> {
    let head = git(root, &["rev-parse", "HEAD"])?.context("ci-job nightly: no HEAD")?;
    let branch = git(root, &["symbolic-ref", "--quiet", "--short", "HEAD"])?
        .unwrap_or_else(|| "detached".to_owned());
    let status = git(root, &["status", "--porcelain"])?
        .context("ci-job nightly: `git status --porcelain` failed")?;
    let tree = if status.is_empty() { "clean" } else { "dirty" };
    let differ = git(root, &["diff", "--name-only", "origin/main", "HEAD"])?.map_or_else(
        || "unknown".to_owned(),
        |names| names.lines().filter(|l| !l.is_empty()).count().to_string(),
    );
    Ok(format!(
        "NIGHTLY_HEAD: {head}; branch: {branch}; tree: {tree}; files differing from origin/main: \
         {differ}"
    ))
}

/// Every per-push check on the local host; no hosted-platform proof is implied.
fn release_check(root: &Path, keep_going: bool) -> Result<()> {
    let result = run_jobs(
        root,
        "release-check",
        &first_steps(),
        &per_push_jobs(),
        &[],
        keep_going,
    );
    println!(
        "RELEASE_CHECK_RESULT: {}",
        if result.is_ok() { "PASS" } else { "FAIL" }
    );
    result
}

type Partition = (Vec<&'static Job>, Vec<(&'static Job, String)>);

/// The per-push jobs the gate map's plan runs, and the rest with why. A per-push job the map does
/// not select ([`gate_map::NOT_MAPPED`]) always runs; one of [`OFF_ROUND_JOBS`] never does.
fn partition(plan: &gate_map::Plan) -> Partition {
    let hosted = gate_map::job_selection(plan);
    let mut run = Vec::new();
    let mut skip = Vec::new();
    for j in per_push_jobs() {
        if OFF_ROUND_JOBS.contains(&j.name) {
            skip.push((j, OFF_ROUND_WHY.to_owned()));
            continue;
        }
        match hosted.iter().find(|(name, _)| *name == j.name) {
            Some((_, Err(why))) => skip.push((j, why.clone())),
            _ => run.push(j),
        }
    }
    (run, skip)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn app_launch_jobs_are_nightly_only() {
        for (task, job) in [
            ("ci-job", "tauri-suites"),
            ("ci-job", "real-app"),
            ("ci-job", "nightly"),
            ("ci-job", "all"),
            ("ci-job", "changed"),
            ("ci-job", "release-check"),
            ("gate-flakes", "real-app"),
        ] {
            for (ci, github) in [(false, false), (true, false), (false, true)] {
                assert_eq!(
                    admit(task, job, ci, github),
                    Err((77, "App tests run only in the nightly on GitHub.")),
                    "{task} {job}"
                );
            }
            assert_eq!(admit(task, job, true, true), Ok(()));
        }
        for job in ["list", "lint", "build", "e2e", "e2e-full", "test"] {
            assert_eq!(admit("ci-job", job, false, false), Ok(()));
        }
        assert_eq!(admit("gate-flakes", "note", false, false), Ok(()));
    }

    #[test]
    fn app_launch_script_is_not_a_local_entry_point() {
        let package: serde_json::Value =
            serde_json::from_str(include_str!("../../app/package.json")).unwrap();
        let scripts = package["scripts"].as_object().unwrap();
        assert!(!scripts.contains_key("test:real-app"));
        assert!(scripts.contains_key("test:e2e"));
    }

    fn root() -> PathBuf {
        crate::workspace_root().expect("the test binary runs inside the workspace")
    }

    /// A temp repository on `main` that holds what the frontend-static probes look for.
    #[cfg(unix)]
    fn log_fixture() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .args(args)
                .current_dir(root)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_AUTHOR_NAME", "test")
                .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
                .env("GIT_COMMITTER_NAME", "test")
                .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
                .output()
                .unwrap();
            assert!(output.status.success(), "{args:?}: {output:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        for project in ["app", "mobile"] {
            std::fs::create_dir_all(root.join(project)).unwrap();
            std::fs::write(root.join(project).join("package.json"), "{}").unwrap();
        }
        let bin = root.join("app/node_modules/.bin");
        std::fs::create_dir_all(&bin).unwrap();
        for name in ["tsc", "biome"] {
            std::fs::write(bin.join(name), "external command boundary\n").unwrap();
        }
        std::fs::write(root.join(".gitignore"), "app/node_modules/\n/.hylla/\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "fixture"]);
        d
    }

    /// Every gate log line under `root`, parsed.
    #[cfg(unix)]
    fn gate_log_lines(root: &Path) -> Vec<serde_json::Value> {
        let Ok(read) = std::fs::read_dir(root.join(job_log::LOG_DIR)) else {
            return Vec::new();
        };
        let mut files: Vec<_> = read.map(|e| e.unwrap().path()).collect();
        files.sort();
        files
            .iter()
            .flat_map(|f| {
                std::fs::read_to_string(f)
                    .unwrap()
                    .lines()
                    .map(|l| serde_json::from_str(l).unwrap())
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    #[cfg(unix)]
    #[test]
    fn a_run_appends_one_line_per_job() {
        use std::os::unix::process::ExitStatusExt as _;
        let d = log_fixture();
        let root = d.path();
        let round = job_log::Round::open(root, "changed").expect("a temp root is logged");
        let mut status = |_: &mut Command| Ok(std::process::ExitStatus::from_raw(0));
        let mut output = |_: &mut Command| panic!("no output probe");
        let lint = job("lint").unwrap();
        let result = run_jobs_reusing_with(
            root,
            &[],
            &[job("frontend-static").unwrap()],
            &[(lint, "not in the plan".to_owned())],
            &|_| false,
            None,
            &mut CommandRunner {
                status: &mut status,
                output: &mut output,
            },
            None,
            None,
            false,
            Some(&round),
        );
        assert!(result.is_err(), "a job with no admitted step fails");
        let lines = gate_log_lines(root);
        assert_eq!(lines.len(), 2, "{lines:?}");
        let (ran, unselected) = (&lines[0], &lines[1]);
        assert_eq!(ran["job"], "frontend-static");
        assert_eq!(ran["result"], "fail");
        assert_eq!(ran["pass"], false);
        assert!(ran["secs"].is_number(), "{ran}");
        assert!(
            ran["why"]
                .as_str()
                .unwrap()
                .starts_with("no admitted steps"),
            "{ran}"
        );
        assert_eq!(unselected["job"], "lint");
        assert_eq!(unselected["result"], "not-selected");
        assert_eq!(unselected["secs"], serde_json::Value::Null);
        assert_eq!(unselected["why"], "not in the plan");
        for line in &lines {
            assert_eq!(line["round"], lines[0]["round"]);
            assert_eq!(line["mode"], "changed");
            assert_eq!(line["clean"], true);
            assert_eq!(line["rerun"], false);
            let head = line["head"].as_str().unwrap();
            assert!(line["round"].as_str().unwrap().starts_with(head), "{line}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_unwritable_log_keeps_the_verdict() {
        let d = log_fixture();
        let root = d.path();
        std::fs::create_dir_all(root.join(".hylla/logs")).unwrap();
        std::fs::write(root.join(job_log::LOG_DIR), "a plain file\n").unwrap();
        let round = job_log::Round::open(root, "all").expect("a temp root is logged");
        let lint = job("lint").unwrap();
        let mut status = |_: &mut Command| panic!("nothing runs");
        let mut output = |_: &mut Command| panic!("nothing runs");
        let results = run_jobs_reusing_with(
            root,
            &[],
            &[],
            &[(lint, "not in the plan".to_owned())],
            &|_| true,
            None,
            &mut CommandRunner {
                status: &mut status,
                output: &mut output,
            },
            None,
            None,
            false,
            Some(&round),
        )
        .expect("a not-selected job is no failure");
        assert_eq!(results.len(), 1);
        assert!(
            matches!(&results[0], (name, Verdict::NotSelected(why)) if name == "lint" && why == "not in the plan")
        );
        assert_eq!(
            std::fs::read_to_string(root.join(job_log::LOG_DIR)).unwrap(),
            "a plain file\n"
        );
    }

    #[test]
    fn the_trim_runs_before_and_after_a_passing_and_a_failing_run() {
        use std::cell::RefCell;
        let log = RefCell::new(Vec::new());
        let since = std::cell::Cell::new(Vec::new());
        let trim = |phase: build_trim::Phase| {
            log.borrow_mut().push("trim");
            let mut seen = since.take();
            seen.push(phase);
            since.set(seen);
        };
        let before = std::time::SystemTime::now();
        let pass: Result<()> = trimmed_around(true, trim, || {
            log.borrow_mut().push("body");
            Ok(())
        });
        assert!(pass.is_ok());
        assert_eq!(*log.borrow(), ["trim", "body", "trim"]);
        // The trim at the start keeps by rank alone and leaves the saved-state size limit to the
        // end; the one at the end keeps what the run wrote.
        let seen = since.take();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0], build_trim::Phase::Start);
        assert!(matches!(seen[1], build_trim::Phase::End { since } if since >= before));
        log.borrow_mut().clear();
        let fail: Result<()> = trimmed_around(true, trim, || {
            log.borrow_mut().push("body");
            bail!("red")
        });
        assert_eq!(fail.unwrap_err().to_string(), "red");
        assert_eq!(*log.borrow(), ["trim", "body", "trim"]);
    }

    #[test]
    fn a_failing_trim_never_changes_the_result_and_off_means_no_trim() {
        fn broken_trim(calls: &std::cell::Cell<u32>) {
            calls.set(calls.get() + 1);
            panic!("trim broke");
        }
        let calls = std::cell::Cell::new(0);
        let panics = |_| broken_trim(&calls);
        assert_eq!(trimmed_around(true, panics, || 7), 7);
        assert_eq!(calls.get(), 2);
        assert_eq!(trimmed_around(false, panics, || 8), 8);
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn completion_requires_actual_pass_for_every_selected_job() {
        assert!(require_selected_passes(&["test"], &[("test".into(), Verdict::Pass)]).is_ok());
        for verdict in [
            Verdict::Skip("host".into()),
            Verdict::Fail("PASS".into()),
            Verdict::NotSelected("map".into()),
            Verdict::NotRun("lint failed first".into()),
        ] {
            assert_eq!(
                require_selected_passes(&["test"], &[("test".into(), verdict)])
                    .unwrap_err()
                    .to_string(),
                "ci-job changed: selected job test did not PASS; no completion receipt"
            );
        }
        assert_eq!(
            require_selected_passes(&["test"], &[])
                .unwrap_err()
                .to_string(),
            "ci-job changed: selected job test did not PASS; no completion receipt"
        );
        let jobs = ["test", "lint"];
        assert!(
            require_selected_passes(
                &jobs,
                &[
                    ("test".into(), Verdict::Pass),
                    ("lint".into(), Verdict::Pass),
                ]
            )
            .is_ok()
        );
        for second in [
            Some(Verdict::Fail("PASS".into())),
            Some(Verdict::Skip("host".into())),
            Some(Verdict::NotSelected("map".into())),
            Some(Verdict::NotRun("test failed first".into())),
            None,
        ] {
            let mut results = vec![("test".into(), Verdict::Pass)];
            if let Some(verdict) = second {
                results.push(("lint".into(), verdict));
            }
            assert_eq!(
                require_selected_passes(&jobs, &results)
                    .unwrap_err()
                    .to_string(),
                "ci-job changed: selected job lint did not PASS; no completion receipt"
            );
        }
        for key in [
            TEST_SHARD_ENV,
            E2E_SHARD_ENV,
            FRONTEND_UNIT_SHARD_ENV,
            FRONTEND_SELECTION_ENV,
            TEST_PACKAGES_ENV,
        ] {
            assert_eq!(
                refuse_merge_narrowing(|present| present == key)
                    .unwrap_err()
                    .to_string(),
                format!(
                    "ci-job changed: merge proof refuses environment override {key} (even empty)"
                )
            );
        }
        assert!(refuse_merge_narrowing(|_| false).is_ok());
    }

    fn word(v: &Verdict) -> &'static str {
        match v {
            Verdict::Pass => "PASS",
            Verdict::Reused(_) => "REUSED",
            Verdict::Fail(_) => "FAIL",
            Verdict::Skip(_) => "SKIP",
            Verdict::NotSelected(_) => "NOT SELECTED",
            Verdict::NotRun(_) => "NOT RUN",
        }
    }

    /// The first failed job stops the run: every later job is NOT RUN, never PASS or SKIP, the
    /// verdict is a failure and no selected job counts as passed. `--keep-going` runs them all
    /// past a red job that is not a quick check.
    #[test]
    fn a_failed_job_stops_the_run_unless_keep_going() {
        let names = ["deps-security", TEST, E2E, "tauri-suites"];
        let plan = || -> Vec<(&'static Job, Option<String>)> {
            names
                .iter()
                .map(|n| {
                    let skip = (*n == "tauri-suites").then(|| "needs macOS".to_owned());
                    (job(n).unwrap(), skip)
                })
                .collect()
        };
        let judge = |j: &'static Job| match j.name {
            TEST => Verdict::Fail("a red test".into()),
            _ => Verdict::Pass,
        };

        let mut ran = Vec::new();
        let stopped = job_verdicts(plan(), false, |j| {
            ran.push(j.name);
            judge(j)
        });
        assert_eq!(ran, ["deps-security", TEST]);
        let got: Vec<_> = stopped.iter().map(|(n, v)| (*n, word(v))).collect();
        assert_eq!(
            got,
            [
                ("deps-security", "PASS"),
                (TEST, "FAIL"),
                (E2E, "NOT RUN"),
                ("tauri-suites", "NOT RUN"),
            ]
        );
        let Verdict::NotRun(why) = &stopped[2].1 else {
            panic!("e2e was not marked NOT RUN");
        };
        assert_eq!(why, "test failed first; --keep-going runs it");
        assert_eq!(
            report(&stopped, &[], &[], &Default::default())
                .unwrap_err()
                .to_string(),
            "1 ci-job(s) failed"
        );
        let owned: Vec<(String, Verdict)> = stopped
            .into_iter()
            .map(|(n, v)| (n.to_owned(), v))
            .collect();
        assert_eq!(
            require_selected_passes(&names[2..], &owned)
                .unwrap_err()
                .to_string(),
            "ci-job changed: selected job e2e did not PASS; no completion receipt"
        );

        let mut ran = Vec::new();
        let kept = job_verdicts(plan(), true, |j| {
            ran.push(j.name);
            judge(j)
        });
        assert_eq!(ran, ["deps-security", TEST, E2E]);
        let got: Vec<_> = kept.iter().map(|(n, v)| (*n, word(v))).collect();
        assert_eq!(
            got,
            [
                ("deps-security", "PASS"),
                (TEST, "FAIL"),
                (E2E, "PASS"),
                ("tauri-suites", "SKIP"),
            ]
        );
        let times = Default::default();
        assert_eq!(
            report(&kept, &[], &[], &times).unwrap_err().to_string(),
            "1 ci-job(s) failed"
        );

        // A run with no failure is unchanged: every job runs and the run passes.
        let mut ran = Vec::new();
        let clean = job_verdicts(plan(), false, |j| {
            ran.push(j.name);
            Verdict::Pass
        });
        assert_eq!(ran, ["deps-security", TEST, E2E]);
        assert!(clean.iter().all(|(_, v)| !matches!(v, Verdict::NotRun(_))));
        assert!(report(&clean, &[], &[], &times).is_ok());
    }

    /// A red quick check ends the run, `--keep-going` too: every later job is NOT RUN and says
    /// why. Without `--keep-going` the run stops there as at any red, with the usual reason.
    #[test]
    fn a_red_quick_job_ends_the_run_even_under_keep_going() {
        let names = ["deps-security", "lint", "frontend-static", TEST];
        for quick in QUICK_JOBS {
            let plan = || -> Vec<(&'static Job, Option<String>)> {
                names.iter().map(|n| (job(n).unwrap(), None)).collect()
            };
            let judge = |j: &'static Job| {
                if j.name == quick {
                    Verdict::Fail("red".into())
                } else {
                    Verdict::Pass
                }
            };
            let at = names.iter().position(|n| *n == quick).unwrap();
            for keep_going in [true, false] {
                let mut ran = Vec::new();
                let got = job_verdicts(plan(), keep_going, |j| {
                    ran.push(j.name);
                    judge(j)
                });
                assert_eq!(ran, names[..=at], "{quick}, keep_going {keep_going}");
                assert_eq!(word(&got[at].1), "FAIL");
                let why = if keep_going {
                    format!(
                        "{quick} failed, and it is a quick check: nothing runs after it, \
                         --keep-going too"
                    )
                } else {
                    stopped_after(quick, PastRed::Stop)
                };
                for (n, v) in &got[at + 1..] {
                    let Verdict::NotRun(w) = v else {
                        panic!("{n} ran after red {quick}, keep_going {keep_going}");
                    };
                    assert_eq!(*w, why);
                }
            }
        }
    }

    /// Only a real FAIL of a quick check ends the run: a host-skipped quick job ends nothing.
    #[test]
    fn a_skipped_quick_job_ends_nothing_under_keep_going() {
        let plan = vec![
            (job("lint").unwrap(), Some("needs macOS".to_owned())),
            (job(TEST).unwrap(), None),
        ];
        let mut ran = Vec::new();
        let got = job_verdicts(plan, true, |j| {
            ran.push(j.name);
            Verdict::Fail("red".into())
        });
        assert_eq!(ran, [TEST]);
        assert_eq!(
            got.iter().map(|(n, v)| (*n, word(v))).collect::<Vec<_>>(),
            [("lint", "SKIP"), (TEST, "FAIL")]
        );
    }

    /// Every quick check is a job, and the quick checks come first in [`JOBS`] order, so a red
    /// one ends the run before any job that tests the product starts.
    #[test]
    fn the_quick_jobs_are_jobs_and_come_first() {
        for n in QUICK_JOBS {
            assert!(job(n).is_some(), "{n} is no job");
        }
        let first: Vec<&str> = JOBS[..QUICK_JOBS.len()].iter().map(|j| j.name).collect();
        assert_eq!(first, QUICK_JOBS);
    }

    /// Each summary line starts with its verdict word; a job that ran shows its time, a reused
    /// job `reused`, and a job not selected keeps its reason with no time.
    #[test]
    fn summary_lines_show_a_ran_jobs_time_or_why_it_did_not_run() {
        let times = job_times::Times {
            jobs: vec![(TEST, std::time::Duration::from_secs(724))],
            ..Default::default()
        };
        let line = |name, v| summary_line(name, &v, &times);
        assert_eq!(
            line(TEST, Verdict::Pass),
            format!("  PASS           12m 04s  {TEST}")
        );
        assert_eq!(
            line("lint", Verdict::Reused("run 3".into())),
            "  REUSED          reused  lint — run 3"
        );
        assert_eq!(
            line("e2e", Verdict::NotSelected("no app change".into())),
            "  NOT SELECTED            e2e — no app change"
        );
    }

    /// A pass that leaned on a rerun names each such test under its job, and its token says so;
    /// with no rerun the lines are exactly today's, and a red run keeps its red token.
    #[test]
    fn a_pass_by_rerun_is_named_in_the_summary_and_its_token() {
        let times = job_times::Times::default();
        let results = [(TEST, Verdict::Pass), ("lint", Verdict::Pass)];
        let mut today: Vec<String> = results
            .iter()
            .map(|(n, v)| summary_line(n, v, &times))
            .collect();
        today.extend(times.tail());
        today.push("CI_JOB_RESULT: PASS".to_owned());
        assert_eq!(summary_lines(&results, &[], &[], &times), today);
        let rerun = Rerun {
            suite: "nextest".to_owned(),
            test: "hylla-ingest::reingest_parity slow".to_owned(),
        };
        let lines = summary_lines(&results, &[], &[(TEST, rerun.clone())], &times);
        assert!(
            lines
                .contains(&"  RERUN PASS x2: hylla-ingest::reingest_parity slow (test)".to_owned()),
            "{lines:?}"
        );
        assert_eq!(
            lines.last().unwrap(),
            "CI_JOB_RESULT: PASS (1 RERUN PASS x2, named above)"
        );
        let red = [(TEST, Verdict::Fail("x".into()))];
        assert_eq!(
            summary_lines(&red, &[], &[("lint", rerun)], &times)
                .last()
                .unwrap(),
            "CI_JOB_RESULT: FAIL (1 failed)"
        );
    }

    /// A job passed only by a rerun is recorded with that test. A later run that reuses the pass
    /// names it in its REUSED line, and the receipt names it under its job; a job with no rerun
    /// names none.
    #[test]
    fn a_reused_pass_still_names_the_tests_it_passed_only_by_their_reruns() {
        let d = tempfile::tempdir().unwrap();
        let rerun = Rerun {
            suite: "nextest".to_owned(),
            test: "hylla-ingest::reingest_parity slow".to_owned(),
        };
        let mut first = ledger(d.path(), ('a', 'b', "t"), true, false);
        first
            .record(TEST, RealPass(()), std::slice::from_ref(&rerun))
            .unwrap()
            .unwrap();
        first.record("lint", RealPass(()), &[]).unwrap().unwrap();
        let by = first.passed_by(&[TEST, "lint"], &[]).unwrap();
        let named = serde_json::json!({
            "job": TEST, "suite": "nextest", "test": rerun.test, "passes": 2,
        });
        assert_eq!(by[1]["reruns"], serde_json::json!([]));
        assert_eq!(receipt_reruns(&by), std::slice::from_ref(&named));
        let mut second = ledger(d.path(), ('a', 'b', "t"), true, false);
        let (verdicts, reruns) = job_verdicts_recording(
            vec![(job(TEST).unwrap(), None)],
            false,
            Some(&mut second),
            |j| panic!("{} ran, and its pass is recorded", j.name),
        );
        assert_eq!(reruns, [(TEST, rerun.clone())]);
        let lines = summary_lines(&verdicts, &[], &reruns, &job_times::Times::default());
        assert!(
            lines.contains(&format!("  RERUN PASS x2: {} ({TEST})", rerun.test)),
            "{lines:?}"
        );
        assert_eq!(
            lines.last().unwrap(),
            "CI_JOB_RESULT: PASS (1 RERUN PASS x2, named above)"
        );
        let Verdict::Reused(from) = &verdicts[0].1 else {
            panic!("{} was not reused", TEST);
        };
        assert!(
            from.ends_with(", with 1 RERUN PASS x2: hylla-ingest::reingest_parity slow"),
            "{from}"
        );
        assert_eq!(
            receipt_reruns(&second.passed_by(&[TEST], &[]).unwrap()),
            [named]
        );
    }

    /// A job that passed by a rerun comes back with that test under its name, and the ledger
    /// records it with the pass; with no ledger it still comes back. A failed job records nothing.
    #[test]
    fn a_job_passed_by_a_rerun_is_named_and_recorded_with_it() {
        let d = tempfile::tempdir().unwrap();
        let rerun = Rerun {
            suite: "nextest".to_owned(),
            test: "hylla-ingest::reingest_parity slow".to_owned(),
        };
        let plan = || vec![(job("lint").unwrap(), None), (job(TEST).unwrap(), None)];
        let run = |j: &'static Job| match j.name {
            TEST => (Verdict::Pass, vec![rerun.clone()]),
            _ => (Verdict::Pass, Vec::new()),
        };
        let mut first = ledger(d.path(), ('a', 'b', "t"), true, false);
        let (_, named) = job_verdicts_recording(plan(), false, Some(&mut first), run);
        assert_eq!(named, [(TEST, rerun.clone())]);
        let mut second = ledger(d.path(), ('a', 'b', "t"), true, false);
        assert_eq!(
            second.reuse(TEST).unwrap().reruns,
            std::slice::from_ref(&rerun)
        );
        assert!(second.reuse("lint").unwrap().reruns.is_empty());
        let (_, named) = job_verdicts_recording(plan(), false, None, run);
        assert_eq!(named, [(TEST, rerun.clone())]);
        let mut red = ledger(d.path(), ('c', 'b', "t"), true, false);
        let (_, named) = job_verdicts_recording(plan(), true, Some(&mut red), |j| match j.name {
            TEST => (Verdict::Fail("x".into()), vec![rerun.clone()]),
            _ => (Verdict::Pass, Vec::new()),
        });
        assert_eq!(
            named,
            [(TEST, rerun)],
            "a red job still names what it reran"
        );
        assert!(!recorded(d.path(), 'c', 'b').contains(&TEST.to_owned()));
    }

    /// Only the gate's profile writes the JUnit report a rerun reads, so a plain run leaves no
    /// report file in a checkout. Outside the gate's checkout a failed step finds no report and
    /// fails as it did before.
    #[test]
    fn only_the_gate_profile_writes_the_junit_report_a_rerun_reads() {
        let config = read_toml(&root().join(".config/nextest.toml")).unwrap();
        let profiles = config["profile"].as_table().unwrap();
        assert_eq!(
            profiles["gate"]["junit"]["path"].as_str(),
            Some("junit.xml")
        );
        for (name, p) in profiles.iter().filter(|(n, _)| *n != "gate") {
            assert!(
                p.get("junit").is_none(),
                "{name} declares its own JUnit report"
            );
        }
        for gate in [true, false] {
            let checkout = gate_checkout::tests::checkout(gate);
            let profile = if gate { "gate" } else { "default" };
            assert_eq!(
                reruns::nextest_junit(checkout.path()),
                checkout
                    .path()
                    .join(format!("target/nextest/{profile}/junit.xml"))
            );
        }
    }

    /// A ledger in `dir` keyed by a tree and base of one repeated hex digit each. `moved` makes
    /// the checkout read as changed since the run began.
    fn ledger(
        dir: &Path,
        (tree, base, toolchain): (char, char, &str),
        reuse: bool,
        moved: bool,
    ) -> crate::gate_stamp::JobLedger {
        let key = crate::gate_stamp::JobKey {
            tree: tree.to_string().repeat(40),
            base: base.to_string().repeat(40),
            fingerprint: serde_json::json!({"toolchain": toolchain}),
        };
        let still: crate::gate_stamp::Still = if moved {
            Box::new(|| -> std::result::Result<(), String> { Err("the checkout moved".to_owned()) })
        } else {
            Box::new(|| -> std::result::Result<(), String> { Ok(()) })
        };
        crate::gate_stamp::JobLedger::open(dir, key, &"e".repeat(40), reuse, still).unwrap()
    }

    /// The jobs the ledger file for `tree` and `base` records, in order.
    fn recorded(dir: &Path, tree: char, base: char) -> Vec<String> {
        let path = dir.join(format!(
            "{}-{}{}",
            tree.to_string().repeat(40),
            base.to_string().repeat(40),
            crate::gate_stamp::JOBS_SUFFIX
        ));
        let Ok(text) = std::fs::read_to_string(path) else {
            return Vec::new();
        };
        let doc: serde_json::Value = serde_json::from_str(&text).unwrap();
        doc["passes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["job"].as_str().unwrap().to_owned())
            .collect()
    }

    /// Drives the recording job loop with a fake runner: every job passes but those in `red`, and
    /// `tauri-suites` is a host skip. Returns the jobs that ran and each verdict.
    fn run_recording(
        ledger: &mut crate::gate_stamp::JobLedger,
        names: &[&str],
        keep_going: impl Into<PastRed>,
        red: &[&str],
    ) -> (Vec<&'static str>, Vec<(&'static str, Verdict)>) {
        let plan = names
            .iter()
            .map(|n| {
                let skip = (*n == "tauri-suites").then(|| "needs macOS".to_owned());
                (job(n).unwrap(), skip)
            })
            .collect();
        let mut ran = Vec::new();
        let (verdicts, _) = job_verdicts_recording(plan, keep_going, Some(ledger), |j| {
            ran.push(j.name);
            let verdict = if red.contains(&j.name) {
                Verdict::Fail("red".into())
            } else {
                Verdict::Pass
            };
            (verdict, Vec::new())
        });
        (ran, verdicts)
    }

    fn words(verdicts: &[(&'static str, Verdict)]) -> Vec<(&'static str, &'static str)> {
        verdicts.iter().map(|(n, v)| (*n, word(v))).collect()
    }

    /// A real PASS is recorded as it happens; a later run on the same tree, base and fingerprint
    /// runs none of those jobs and names the run that passed each. The advisory scan always runs.
    #[test]
    fn a_passed_job_is_recorded_at_once_and_reused_on_the_same_key() {
        let d = tempfile::tempdir().unwrap();
        let jobs = ["deps-security", "lint", TEST];
        let mut first = ledger(d.path(), ('a', 'b', "t"), true, false);
        let (ran, got) = run_recording(&mut first, &jobs, false, &[]);
        assert_eq!(ran, jobs);
        assert_eq!(
            words(&got),
            [("deps-security", "PASS"), ("lint", "PASS"), (TEST, "PASS")]
        );
        assert_eq!(recorded(d.path(), 'a', 'b'), jobs);
        let first_run = first.credited()[1].0.run.clone();

        let mut second = ledger(d.path(), ('a', 'b', "t"), true, false);
        let (ran, got) = run_recording(&mut second, &jobs, false, &[]);
        assert_eq!(ran, ["deps-security"]);
        assert_eq!(
            words(&got),
            [
                ("deps-security", "PASS"),
                ("lint", "REUSED"),
                (TEST, "REUSED")
            ]
        );
        let Verdict::Reused(from) = &got[1].1 else {
            panic!("lint was not reused");
        };
        assert!(from.contains(&first_run) && from.contains("UTC"), "{from}");
        assert!(
            report(&got, &[], &[], &Default::default()).is_ok(),
            "a reused job is a pass"
        );
        let reused: Vec<_> = second
            .credited()
            .iter()
            .filter(|(_, r)| *r)
            .map(|(p, _)| (p.job.as_str(), p.run.as_str()))
            .collect();
        assert_eq!(
            reused,
            [("lint", first_run.as_str()), (TEST, first_run.as_str())]
        );
        let owned: Vec<(String, Verdict)> =
            got.into_iter().map(|(n, v)| (n.to_owned(), v)).collect();
        assert!(require_selected_passes(&jobs, &owned).is_ok());
    }

    /// A failed, skipped or NOT RUN job records nothing and runs again next time; with
    /// `--keep-going` every pass after a red is still recorded.
    #[test]
    fn only_a_real_pass_is_recorded_and_keep_going_records_past_a_red() {
        let d = tempfile::tempdir().unwrap();
        let key = ('a', 'b', "t");
        let jobs = ["lint", TEST, "tauri-suites", E2E];
        let mut l = ledger(d.path(), key, true, false);
        let (ran, got) = run_recording(&mut l, &jobs, false, &[TEST]);
        assert_eq!(ran, ["lint", TEST]);
        assert_eq!(
            words(&got),
            [
                ("lint", "PASS"),
                (TEST, "FAIL"),
                ("tauri-suites", "NOT RUN"),
                (E2E, "NOT RUN"),
            ]
        );
        assert_eq!(recorded(d.path(), 'a', 'b'), ["lint"]);

        let mut l = ledger(d.path(), key, true, false);
        let (ran, got) = run_recording(&mut l, &jobs, true, &[TEST]);
        assert_eq!(ran, [TEST, E2E]);
        assert_eq!(
            words(&got),
            [
                ("lint", "REUSED"),
                (TEST, "FAIL"),
                ("tauri-suites", "SKIP"),
                (E2E, "PASS"),
            ]
        );
        assert_eq!(recorded(d.path(), 'a', 'b'), ["lint", E2E]);

        let mut l = ledger(d.path(), key, true, false);
        let (ran, _) = run_recording(&mut l, &jobs, true, &[]);
        assert_eq!(ran, [TEST], "only the job that failed runs again");
        assert_eq!(recorded(d.path(), 'a', 'b'), ["lint", E2E, TEST]);
    }

    /// A quick check reused from the ledger ends nothing under `--keep-going`, though it would be
    /// red if it ran: only a real FAIL ends the run.
    #[test]
    fn a_reused_quick_job_ends_nothing_under_keep_going() {
        let d = tempfile::tempdir().unwrap();
        let key = ('a', 'b', "t");
        let jobs = ["lint", TEST];
        run_recording(
            &mut ledger(d.path(), key, true, false),
            &jobs,
            false,
            &[TEST],
        );
        assert_eq!(recorded(d.path(), 'a', 'b'), ["lint"]);

        let mut l = ledger(d.path(), key, true, false);
        let (ran, got) = run_recording(&mut l, &jobs, true, &["lint", TEST]);
        assert_eq!(ran, [TEST]);
        assert_eq!(words(&got), [("lint", "REUSED"), (TEST, "FAIL")]);
    }

    /// A gate round stops at its first red job, `--keep-going` asked or not; outside the gate's
    /// checkout the flag still runs past a red.
    #[test]
    fn a_gate_round_never_keeps_going() {
        let gate = gate_checkout::tests::checkout(true);
        let lane = gate_checkout::tests::checkout(false);
        assert_eq!(round_keeps_going(gate.path(), true), PastRed::RoundStop);
        assert_eq!(round_keeps_going(gate.path(), false), PastRed::RoundStop);
        assert_eq!(round_keeps_going(lane.path(), true), PastRed::KeepGoing);
        assert_eq!(round_keeps_going(lane.path(), false), PastRed::Stop);
    }

    /// The per-push jobs of a gate round, in [`JOBS`] order.
    const ROUND: [&str; 7] = [
        "deps-security",
        "lint",
        "frontend-static",
        FRONTEND_UNIT,
        TEST,
        "tauri-suites",
        E2E,
    ];

    /// An assertion red in frontend-unit ends a gate round that asked for `--keep-going`: no job
    /// after it runs, each is NOT RUN and says why, and the round fails with no receipt. The passes
    /// before the red are recorded, so a rerun on the same tree reuses them and starts again at
    /// frontend-unit (deps-security always runs). A fix changes the tree, so the run after a fix
    /// runs every selected job again.
    #[test]
    fn an_assertion_red_in_frontend_unit_ends_a_gate_round_and_keeps_the_passes_before_it() {
        let gate = gate_checkout::tests::checkout(true);
        let keep_going = round_keeps_going(gate.path(), true);
        let d = tempfile::tempdir().unwrap();
        let key = ('a', 'b', "t");
        let mut l = ledger(d.path(), key, true, false);
        let (ran, got) = run_recording(&mut l, &ROUND, keep_going, &[FRONTEND_UNIT]);
        assert_eq!(ran, ROUND[..4]);
        assert_eq!(
            words(&got),
            [
                ("deps-security", "PASS"),
                ("lint", "PASS"),
                ("frontend-static", "PASS"),
                (FRONTEND_UNIT, "FAIL"),
                (TEST, "NOT RUN"),
                ("tauri-suites", "NOT RUN"),
                (E2E, "NOT RUN"),
            ]
        );
        for (n, v) in &got[4..] {
            let Verdict::NotRun(why) = v else {
                panic!("{n} is not NOT RUN");
            };
            assert_eq!(
                *why,
                stopped_after(FRONTEND_UNIT, PastRed::RoundStop),
                "{n}"
            );
            assert_eq!(
                *why,
                "frontend-unit failed first; a gate round stops at its first red job"
            );
        }
        assert_eq!(
            report(&got, &[], &[], &Default::default())
                .unwrap_err()
                .to_string(),
            "1 ci-job(s) failed"
        );
        let owned: Vec<(String, Verdict)> =
            got.into_iter().map(|(n, v)| (n.to_owned(), v)).collect();
        assert!(require_selected_passes(&ROUND, &owned).is_err());
        assert_eq!(
            recorded(d.path(), 'a', 'b'),
            ["deps-security", "lint", "frontend-static"]
        );

        let mut l = ledger(d.path(), key, true, false);
        let (ran, got) = run_recording(&mut l, &ROUND, keep_going, &[]);
        assert_eq!(ran, ["deps-security", FRONTEND_UNIT, TEST, E2E]);
        assert_eq!(
            words(&got),
            [
                ("deps-security", "PASS"),
                ("lint", "REUSED"),
                ("frontend-static", "REUSED"),
                (FRONTEND_UNIT, "PASS"),
                (TEST, "PASS"),
                ("tauri-suites", "SKIP"),
                (E2E, "PASS"),
            ]
        );
    }

    /// Another tree, base or fingerprint is another key and reuses nothing; `--no-reuse` runs
    /// every job on the same key and still records what passes.
    #[test]
    fn a_new_key_reuses_nothing_and_no_reuse_runs_every_job() {
        let d = tempfile::tempdir().unwrap();
        let jobs = ["lint", TEST];
        run_recording(
            &mut ledger(d.path(), ('a', 'b', "t"), true, false),
            &jobs,
            false,
            &[],
        );
        assert_eq!(recorded(d.path(), 'a', 'b'), jobs);

        let mut forced = ledger(d.path(), ('a', 'b', "t"), false, false);
        let (ran, got) = run_recording(&mut forced, &jobs, false, &[]);
        assert_eq!(ran, jobs, "--no-reuse reused a job");
        assert_eq!(words(&got), [("lint", "PASS"), (TEST, "PASS")]);
        assert_eq!(recorded(d.path(), 'a', 'b').len(), 4);

        for key in [
            ('c', 'b', "t"),
            ('a', 'c', "t"),
            ('a', 'b', "other toolchain"),
        ] {
            let mut l = ledger(d.path(), key, true, false);
            let (ran, _) = run_recording(&mut l, &jobs, false, &[]);
            assert_eq!(ran, jobs, "{key:?} reused another key's pass");
        }
    }

    /// A run whose checkout moved after it began records nothing: its jobs read bytes no tree
    /// id names.
    #[test]
    fn a_moved_checkout_records_nothing() {
        let d = tempfile::tempdir().unwrap();
        let mut l = ledger(d.path(), ('a', 'b', "t"), true, true);
        let (ran, got) = run_recording(&mut l, &["lint", TEST], false, &[]);
        assert_eq!(ran, ["lint", TEST]);
        assert_eq!(words(&got), [("lint", "PASS"), (TEST, "PASS")]);
        assert!(recorded(d.path(), 'a', 'b').is_empty());
        let mut next = ledger(d.path(), ('a', 'b', "t"), true, false);
        assert!(next.reuse("lint").is_none());
    }

    /// The ledger names, for each job, the run that passed it, and refuses a job no run passed.
    #[test]
    fn the_ledger_names_the_run_that_passed_each_job() {
        let d = tempfile::tempdir().unwrap();
        let mut first = ledger(d.path(), ('a', 'b', "t"), true, false);
        run_recording(&mut first, &["lint"], false, &[]);
        let mut second = ledger(d.path(), ('a', 'b', "t"), true, false);
        run_recording(&mut second, &["lint", TEST], false, &[]);
        let by = second.passed_by(&["lint", TEST], &[]).unwrap();
        assert_eq!(by[0]["job"], "lint");
        assert_eq!(by[0]["reused"], true);
        assert_eq!(by[0]["run"], first.credited()[0].0.run.as_str());
        assert_eq!(by[1]["job"], TEST);
        assert_eq!(by[1]["reused"], false);
        assert_eq!(by[1]["run"], second.credited()[1].0.run.as_str());
        assert_ne!(by[0]["run"], by[1]["run"]);
        let e = second
            .passed_by(&["lint", E2E], &[])
            .unwrap_err()
            .to_string();
        assert!(e.contains("no run passed e2e"), "{e}");
    }

    /// `lint` checks each advisory ignore's expiry against today, so its pass holds only on the
    /// UTC day its run started; a job that reads no date keeps its pass the next day.
    #[test]
    fn a_lint_pass_is_not_reused_on_a_later_day() {
        let d = tempfile::tempdir().unwrap();
        let jobs = ["lint", TEST];
        run_recording(
            &mut ledger(d.path(), ('a', 'b', "t"), true, false),
            &jobs,
            false,
            &[],
        );
        let mut tomorrow = ledger(d.path(), ('a', 'b', "t"), true, false);
        tomorrow.started_later(86_400);
        let (ran, got) = run_recording(&mut tomorrow, &jobs, false, &[]);
        assert_eq!(ran, ["lint"]);
        assert_eq!(words(&got), [("lint", "PASS"), (TEST, "REUSED")]);
    }

    /// A job record that does not parse stops nothing: every job runs, and the first pass
    /// written replaces the record, so the next run reuses it.
    #[test]
    fn a_malformed_job_record_runs_every_job_and_the_next_pass_replaces_it() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join(format!(
            "{}-{}{}",
            "a".repeat(40),
            "b".repeat(40),
            crate::gate_stamp::JOBS_SUFFIX
        ));
        std::fs::write(&path, "{not json").unwrap();
        let jobs = ["lint", TEST];
        let (ran, _) = run_recording(
            &mut ledger(d.path(), ('a', 'b', "t"), true, false),
            &jobs,
            false,
            &[],
        );
        assert_eq!(ran, jobs);
        assert_eq!(recorded(d.path(), 'a', 'b'), jobs);
        let (ran, _) = run_recording(
            &mut ledger(d.path(), ('a', 'b', "t"), true, false),
            &jobs,
            false,
            &[],
        );
        assert!(ran.is_empty(), "{ran:?}");
    }

    /// A pass recorded without a required real Pdfium is not reused once it is required: the
    /// variable is part of the job fingerprint.
    #[test]
    fn a_pass_without_required_pdfium_is_not_reused_once_it_is_required() {
        let d = tempfile::tempdir().unwrap();
        let pkgs = gate_map::Packages(Vec::new(), Default::default(), Default::default());
        let plan = gate_map::plan(&pkgs, &[]);
        let open = |required: Option<&str>| {
            let var = |key: &str| {
                if key == "PDFIUM_TEST_REQUIRED" {
                    required.map(str::to_owned)
                } else {
                    None
                }
            };
            let mut scope = gate_map::stamp_scope_with(&pkgs, &plan, "m", &var);
            scope["recipe_producer"] = serde_json::json!({"toolchain": {"rustc": "fixture"}});
            let key = crate::gate_stamp::JobKey {
                tree: "a".repeat(40),
                base: "b".repeat(40),
                fingerprint: crate::gate_stamp::job_fingerprint(&scope).unwrap(),
            };
            let still: crate::gate_stamp::Still =
                Box::new(|| -> std::result::Result<(), String> { Ok(()) });
            crate::gate_stamp::JobLedger::open(d.path(), key, &"e".repeat(40), true, still).unwrap()
        };
        let (ran, _) = run_recording(&mut open(None), &[TEST], false, &[]);
        assert_eq!(ran, [TEST]);
        let (ran, _) = run_recording(&mut open(None), &[TEST], false, &[]);
        assert!(
            ran.is_empty(),
            "the control: the same environment reuses the pass"
        );
        let (ran, _) = run_recording(&mut open(Some("1")), &[TEST], false, &[]);
        assert_eq!(
            ran,
            [TEST],
            "a pass without PDFIUM_TEST_REQUIRED was reused"
        );
    }

    /// On a real checkout: a pass records only while the checkout is the clean one the run began
    /// on; a commit with the same tree keeps the passes and one that changes a byte voids them;
    /// the receipt lists each job's run and refuses a PASS the ledger never saw.
    #[test]
    fn job_passes_bind_the_clean_tree_and_the_receipt_names_their_runs() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .args(args)
                .current_dir(root)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_AUTHOR_NAME", "test")
                .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
                .env("GIT_COMMITTER_NAME", "test")
                .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
                .output()
                .unwrap();
            assert!(output.status.success(), "{args:?}: {output:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(root.join("a.txt"), "one").unwrap();
        git(&["add", "a.txt"]);
        git(&["commit", "-qm", "one"]);
        git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        let before = crate::gate_stamp::completion_identity(root).unwrap();
        let scope = serde_json::json!({
            "merge_base": before["base"],
            "recipe_producer": {"identity": before, "toolchain": {"rustc": "fixture"}},
        });
        let open = |identity: &serde_json::Value| {
            crate::gate_stamp::job_ledger(root, identity, &scope, true).unwrap()
        };

        let mut l = open(&before);
        let path = l
            .record("lint", RealPass(()), &[])
            .unwrap()
            .expect("a clean pass");
        assert_eq!(
            path.file_name().unwrap().to_string_lossy(),
            format!(
                "{}-{}{}",
                before["tree"].as_str().unwrap(),
                before["base"].as_str().unwrap(),
                crate::gate_stamp::JOBS_SUFFIX
            )
        );
        std::fs::write(root.join("a.txt"), "dirty").unwrap();
        assert_eq!(l.record(TEST, RealPass(()), &[]).unwrap(), None);
        git(&["checkout", "--", "a.txt"]);
        let mut again = open(&before);
        assert!(again.reuse("lint").is_some());
        assert!(again.reuse(TEST).is_none(), "a dirty pass was recorded");
        again.record(TEST, RealPass(()), &[]).unwrap().unwrap();

        let reuse = RecipeReuse {
            scope: serde_json::json!({"merge_base": before["base"]}),
            producer: serde_json::Value::Null,
            stamp: None,
            reused: Vec::new(),
        };
        let results = vec![
            ("lint".to_owned(), Verdict::Reused("an earlier run".into())),
            (TEST.to_owned(), Verdict::Pass),
        ];
        let receipt = complete_changed_reusing(
            root,
            &before,
            &reuse,
            Some(&again),
            &["lint", TEST],
            &results,
        )
        .unwrap();
        let doc: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&receipt).unwrap()).unwrap();
        assert_eq!(doc["passed_by"][0]["job"], "lint");
        assert_eq!(doc["passed_by"][0]["reused"], true);
        assert_eq!(doc["passed_by"][0]["run"], l.credited()[0].0.run.as_str());
        assert_eq!(doc["passed_by"][1]["job"], TEST);
        assert_eq!(doc["passed_by"][1]["reused"], false);
        std::fs::remove_file(&receipt).unwrap();
        let claimed = vec![
            ("lint".to_owned(), Verdict::Pass),
            (TEST.to_owned(), Verdict::Pass),
            (E2E.to_owned(), Verdict::Pass),
        ];
        assert!(
            complete_changed_reusing(
                root,
                &before,
                &reuse,
                Some(&again),
                &["lint", TEST, E2E],
                &claimed
            )
            .is_err(),
            "a PASS the ledger never saw wrote a receipt"
        );
        assert!(!receipt.exists());

        git(&["commit", "-q", "--allow-empty", "-m", "merge-like"]);
        let same_tree = crate::gate_stamp::completion_identity(root).unwrap();
        assert_ne!(same_tree["head"], before["head"]);
        assert!(open(&same_tree).reuse("lint").is_some());
        std::fs::write(root.join("a.txt"), "two").unwrap();
        git(&["commit", "-qam", "two"]);
        let moved = crate::gate_stamp::completion_identity(root).unwrap();
        assert!(open(&moved).reuse("lint").is_none());
    }

    #[test]
    fn changed_takes_no_reuse_keep_going_and_a_base() {
        let args = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(changed_args(&[]).unwrap(), ChangedArgs::default());
        assert_eq!(
            changed_args(&args(&["--base", "origin/main", NO_REUSE, KEEP_GOING])).unwrap(),
            ChangedArgs {
                base: Some("origin/main".to_owned()),
                keep_going: true,
                no_reuse: true,
            }
        );
        assert!(changed_args(&args(&["--reuse"])).is_err());
        assert!(changed_args(&args(&["--base"])).is_err());
        assert!(usage().contains("changed [--base <rev>] [--keep-going] [--no-reuse]"));
    }

    /// The security scan runs first; the rest keep their order.
    #[test]
    fn deps_security_runs_before_every_other_job() {
        let order: Vec<_> = per_push_jobs().iter().map(|j| j.name).collect();
        assert_eq!(
            order,
            [
                "deps-security",
                "lint",
                "frontend-static",
                FRONTEND_UNIT,
                TEST,
                "tauri-suites",
                E2E,
            ]
        );
    }

    #[test]
    fn keep_going_is_the_only_flag_the_multi_job_modes_take() {
        let args = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert!(!keep_going_flag("all", &[]).unwrap());
        assert!(keep_going_flag("all", &args(&["--keep-going"])).unwrap());
        assert_eq!(
            keep_going_flag("release-check", &args(&["--keep"]))
                .unwrap_err()
                .to_string(),
            "ci-job release-check: unexpected argument '--keep'"
        );
        assert!(keep_going_flag("all", &args(&["--keep-going", "--keep-going"])).is_err());
        assert!(usage().contains("changed [--base <rev>] [--keep-going]"));
    }

    #[test]
    fn completion_publication_requires_pass_and_unchanged_identity() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .args(args)
                .current_dir(root)
                .env("GIT_AUTHOR_NAME", "test")
                .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
                .env("GIT_COMMITTER_NAME", "test")
                .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
                .output()
                .unwrap();
            assert!(output.status.success(), "{args:?}: {output:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(root.join("a.txt"), "one").unwrap();
        git(&["add", "a.txt"]);
        git(&["commit", "-qm", "one"]);
        git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        let before = crate::gate_stamp::completion_identity(root).unwrap();
        let scope = serde_json::json!({"environment": {}, "backend_base": before["base"]});
        let pass = || vec![(TEST.to_owned(), Verdict::Pass)];
        let path = complete_changed(root, &before, &scope, &[TEST], &pass()).unwrap();
        let doc: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(doc["command"], "ci-job changed");
        assert_eq!(doc["scope"], scope);
        assert_eq!(doc["jobs"], serde_json::json!([TEST]));
        std::fs::remove_file(&path).unwrap();
        for verdict in [
            Verdict::Skip("host".into()),
            Verdict::Fail("step".into()),
            Verdict::NotSelected("map".into()),
            Verdict::NotRun("lint failed first".into()),
        ] {
            assert_eq!(
                complete_changed(
                    root,
                    &before,
                    &scope,
                    &[TEST],
                    &[(TEST.to_owned(), verdict)]
                )
                .unwrap_err()
                .to_string(),
                "ci-job changed: selected job test did not PASS; no completion receipt"
            );
            assert!(!path.exists());
        }
        assert_eq!(
            complete_changed(root, &before, &scope, &[TEST], &[])
                .unwrap_err()
                .to_string(),
            "ci-job changed: selected job test did not PASS; no completion receipt"
        );
        assert!(!path.exists());
        let jobs = [TEST, "lint"];
        let passes = vec![
            (TEST.to_owned(), Verdict::Pass),
            ("lint".into(), Verdict::Pass),
        ];
        let two_job_path = complete_changed(root, &before, &scope, &jobs, &passes).unwrap();
        assert_eq!(two_job_path, path);
        let doc: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&two_job_path).unwrap()).unwrap();
        assert_eq!(doc["jobs"], serde_json::json!(jobs));
        std::fs::remove_file(&two_job_path).unwrap();
        for second in [
            Some(Verdict::Fail("PASS".into())),
            Some(Verdict::Skip("host".into())),
            Some(Verdict::NotSelected("map".into())),
            Some(Verdict::NotRun("test failed first".into())),
            None,
        ] {
            let mut results = vec![(TEST.to_owned(), Verdict::Pass)];
            if let Some(verdict) = second {
                results.push(("lint".into(), verdict));
            }
            assert_eq!(
                complete_changed(root, &before, &scope, &jobs, &results)
                    .unwrap_err()
                    .to_string(),
                "ci-job changed: selected job lint did not PASS; no completion receipt"
            );
            assert!(!two_job_path.exists());
        }
        std::fs::write(root.join("stray"), "untracked").unwrap();
        assert_eq!(
            complete_changed(root, &before, &scope, &[TEST], &pass())
                .unwrap_err()
                .to_string(),
            "the checkout differs from HEAD in 1 path(s), first `?? stray`"
        );
        std::fs::remove_file(root.join("stray")).unwrap();
        std::fs::write(root.join("a.txt"), "dirty").unwrap();
        assert_eq!(
            complete_changed(root, &before, &scope, &[TEST], &pass())
                .unwrap_err()
                .to_string(),
            "the checkout differs from HEAD in 1 path(s), first `M a.txt`"
        );
        git(&["commit", "-qam", "two"]);
        assert_eq!(
            complete_changed(root, &before, &scope, &[TEST], &pass())
                .unwrap_err()
                .to_string(),
            format!("changed-job receipt: {}", crate::gate_stamp::MOVED)
        );
        let moved = crate::gate_stamp::completion_identity(root).unwrap();
        git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        assert_eq!(
            complete_changed(root, &moved, &scope, &[TEST], &pass())
                .unwrap_err()
                .to_string(),
            format!("changed-job receipt: {}", crate::gate_stamp::MOVED)
        );
        assert!(!path.exists());
    }

    /// A repository whose origin/main is its first commit, with a branch `batch` one code commit
    /// past it checked out; returns the base and the branch's head.
    pub(crate) fn batch_repo() -> (tempfile::TempDir, String, String) {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        repo_git(root, &["init", "-q", "-b", "main"]);
        let base = repo_commit(root, &[("src/lib.rs", "pub fn a() {}\n")]);
        repo_git(root, &["update-ref", "refs/remotes/origin/main", &base]);
        repo_git(root, &["switch", "-q", "-c", "batch"]);
        let head = repo_commit(root, &[("src/lib.rs", "pub fn b() {}\n")]);
        (d, base, head)
    }

    fn repo_git(root: &Path, args: &[&str]) -> String {
        let o = Command::new("git")
            .args(args)
            .current_dir(root)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "test")
            .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
            .env("GIT_COMMITTER_NAME", "test")
            .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
            .output()
            .unwrap();
        assert!(o.status.success(), "{args:?}: {o:?}");
        String::from_utf8(o.stdout).unwrap().trim().to_owned()
    }

    /// Commits `files` on the current branch and returns the commit.
    pub(crate) fn repo_commit(root: &Path, files: &[(&str, &str)]) -> String {
        for (path, text) in files {
            let at = root.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
            repo_git(root, &["add", path]);
        }
        repo_git(root, &["commit", "-qm", files[0].0]);
        repo_git(root, &["rev-parse", "HEAD"])
    }

    /// Lands `files` on main as one commit while `batch` stays checked out, and moves
    /// origin/main to it.
    pub(crate) fn land_on_main(root: &Path, files: &[(&str, &str)]) -> String {
        repo_git(root, &["switch", "-q", "main"]);
        let landed = repo_commit(root, files);
        repo_git(root, &["switch", "-q", "batch"]);
        repo_git(root, &["update-ref", "refs/remotes/origin/main", &landed]);
        landed
    }

    /// A pass for a test of another module that records a job ledger.
    pub(crate) fn real_pass() -> RealPass {
        RealPass(())
    }

    /// The scope a ledger in these tests is keyed by.
    pub(crate) fn ledger_scope() -> serde_json::Value {
        serde_json::json!({"recipe_producer": {"toolchain": {"rustc": "fixture"}}})
    }

    /// A round's lint leaves the docs out, so its pass is keyed apart from a lane's full lint pass
    /// on the same tree and base: neither stands for the other, and each stands for itself.
    #[test]
    fn a_rounds_lint_pass_and_a_lanes_full_one_never_stand_for_each_other() {
        let pkgs = gate_map::Packages::load(&root()).unwrap();
        let (_, _, plan) =
            gate_map::plan_since(&root(), &pkgs, None, gate_map::Target::Local).unwrap();
        let packages = gate_map::test_packages(&pkgs, &plan);
        let scope_in = |checkout: &Path| {
            ledger_scope_of(
                &ledger_scope(),
                &changed_selection(checkout, &packages, &plan),
            )
        };
        let gate = gate_checkout::tests::checkout(true);
        let lane = gate_checkout::tests::checkout(false);
        let (round, full) = (scope_in(gate.path()), scope_in(lane.path()));
        assert_ne!(
            crate::gate_stamp::job_fingerprint(&round).unwrap(),
            crate::gate_stamp::job_fingerprint(&full).unwrap()
        );
        for (recorded, other) in [(&round, &full), (&full, &round)] {
            let (d, _, _) = batch_repo();
            let root = d.path();
            let before = crate::gate_stamp::completion_identity(root).unwrap();
            let open = |scope: &serde_json::Value| {
                crate::gate_stamp::job_ledger(root, &before, scope, true).unwrap()
            };
            assert!(
                open(recorded)
                    .record("lint", RealPass(()), &[])
                    .unwrap()
                    .is_some()
            );
            assert!(
                open(other).reuse("lint").is_none(),
                "{recorded} stood for {other}"
            );
            assert!(
                open(recorded).reuse("lint").is_some(),
                "{recorded} reused nothing"
            );
        }
    }

    /// The docs key reaches the ledger's scope only: the recipe's scope, which `RecipeReuse` keys
    /// its stamp by, is untouched, so a recipe stamp recorded under it is still qualified.
    #[test]
    fn the_docs_key_reaches_the_ledger_scope_and_never_the_recipes() {
        let pkgs = gate_map::Packages::load(&root()).unwrap();
        let (_, _, plan) =
            gate_map::plan_since(&root(), &pkgs, None, gate_map::Target::Local).unwrap();
        let packages = gate_map::test_packages(&pkgs, &plan);
        let recipe = ledger_scope();
        for gate in [true, false] {
            let checkout = gate_checkout::tests::checkout(gate);
            let selection = changed_selection(checkout.path(), &packages, &plan);
            let keyed = ledger_scope_of(&recipe, &selection);
            assert_eq!(keyed["lint_workspace_doc"], serde_json::json!(!gate));
            assert!(recipe.get("lint_workspace_doc").is_none());
            let mut stripped = keyed.clone();
            stripped
                .as_object_mut()
                .unwrap()
                .remove("lint_workspace_doc");
            assert_eq!(stripped, recipe, "the key is the only difference");
        }
    }

    /// Any move of main but docs or rules alone, and any move of HEAD or the tree, records no pass
    /// and writes no receipt; a rerun then tests origin/main itself.
    #[test]
    fn a_move_of_main_by_code_or_of_head_or_tree_voids_the_pass() {
        type Move = fn(&Path);
        let moves: [(&str, Move); 5] = [
            ("one code path", |root| {
                land_on_main(root, &[("src/other.rs", "pub fn c() {}\n")]);
            }),
            ("code and rules in one commit", |root| {
                land_on_main(
                    root,
                    &[
                        ("AGENTS.md", "rules\n"),
                        ("src/other.rs", "pub fn c() {}\n"),
                    ],
                );
            }),
            ("rules, then code", |root| {
                land_on_main(root, &[("AGENTS.md", "rules\n")]);
                land_on_main(root, &[("src/other.rs", "pub fn c() {}\n")]);
            }),
            ("HEAD", |root| {
                repo_commit(root, &[("src/lib.rs", "pub fn d() {}\n")]);
            }),
            ("the tree", |root| {
                std::fs::write(root.join("src/lib.rs"), "pub fn e() {}\n").unwrap();
            }),
        ];
        for (what, moved) in moves {
            let (d, base, _) = batch_repo();
            let root = d.path();
            let before = crate::gate_stamp::completion_identity(root).unwrap();
            let mut ledger =
                crate::gate_stamp::job_ledger(root, &before, &ledger_scope(), true).unwrap();
            moved(root);
            assert_eq!(
                ledger.record("lint", RealPass(()), &[]).unwrap(),
                None,
                "{what}: the pass was recorded"
            );
            assert!(
                crate::gate_stamp::record_changed(root, &before, &serde_json::json!({}), &["lint"])
                    .is_err(),
                "{what}: a receipt was written"
            );
            if let Ok(now) = crate::gate_stamp::completion_identity(root) {
                let rerun = crate::gate_stamp::pin_tested_base(root, now.clone()).unwrap();
                assert_eq!(rerun, now, "{what}: the rerun pinned a base");
                assert!(
                    rerun["base"] != base || rerun["head"] != before["head"],
                    "{what}: nothing moved"
                );
            }
        }
    }

    /// The completion receipt is written only for a clean tree whose selected jobs all PASSED, and
    /// a run after HEAD moves writes one for the new identity.
    #[test]
    fn completion_receipts_are_written_only_for_a_clean_fully_passed_run() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .args(args)
                .current_dir(root)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_AUTHOR_NAME", "test")
                .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
                .env("GIT_COMMITTER_NAME", "test")
                .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
                .output()
                .unwrap();
            assert!(output.status.success(), "{args:?}: {output:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::create_dir(root.join("app")).unwrap();
        std::fs::write(root.join("README.md"), "receipt fixture\n").unwrap();
        git(&["add", "README.md"]);
        git(&["commit", "-qm", "fixture"]);
        git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        std::fs::write(root.join("README.md"), "changed receipt fixture\n").unwrap();
        git(&["commit", "-qam", "changed fixture"]);
        let before = crate::gate_stamp::completion_identity(root).unwrap();
        let pkgs = gate_map::Packages(Vec::new(), Default::default(), Default::default());
        let (_, files, plan) =
            gate_map::plan_since(root, &pkgs, Some("origin/main"), gate_map::Target::Local)
                .unwrap();
        assert_eq!(files, vec!["README.md"]);
        let decisions = gate_map::local_decisions(&plan, &Default::default(), None);
        let (selected, _) = partition(&plan);
        let jobs: Vec<_> = selected.iter().map(|job| job.name).collect();
        assert!(
            !jobs.is_empty(),
            "fixture must exercise selected-job coverage"
        );
        let mut scope = gate_map::stamp_scope(&pkgs, &plan, before["base"].as_str().unwrap());
        scope["backend_base"] = before["base"].clone();
        scope["recipe_producer"] = crate::gate_stamp::recipe_producer(root).unwrap();
        let mut lines = vec![
            format!(
                "GATE_STAMP_SCOPE={}",
                gate_map::sh_quote(&scope.to_string())
            ),
            format!(
                "GATE_SELECTED_JOBS={}",
                gate_map::sh_quote(&serde_json::to_string(&jobs).unwrap())
            ),
        ];
        lines.extend(gate_map::shell(
            root,
            &pkgs,
            &plan,
            &decisions,
            &Ok(before["tree"].as_str().unwrap().to_owned()),
        ));
        assert!(lines.iter().any(|l| l.starts_with("GATE_STAMP_SCOPE=")));
        let recipe = |scope: &serde_json::Value| {
            let tree = crate::gate_stamp::clean_tree(root).unwrap().unwrap();
            let tiers: Vec<_> = decisions
                .iter()
                .filter(|(_, r)| r.is_ok())
                .map(|(tier, _)| tier.name().to_owned())
                .collect();
            crate::gate_stamp::record_scoped(root, &tree, "recipe", &tiers, scope, &[])
                .unwrap()
                .unwrap()
        };
        let passes: Vec<_> = jobs
            .iter()
            .map(|name| ((*name).to_owned(), Verdict::Pass))
            .collect();
        let recipe_path = recipe(&scope);
        assert!(recipe_path.exists());
        let changed_path = complete_changed(root, &before, &scope, &jobs, &passes).unwrap();
        let receipt: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&changed_path).unwrap()).unwrap();
        assert!(receipt.is_object(), "{receipt}");
        let valid_recipe = std::fs::read(&recipe_path).unwrap();
        let mut recipe_doc: serde_json::Value = serde_json::from_slice(&valid_recipe).unwrap();
        assert_eq!(recipe_doc["schema"], 3);
        recipe_doc["schema"] = serde_json::json!(2);
        std::fs::write(&recipe_path, recipe_doc.to_string()).unwrap();
        let legacy = crate::gate_stamp::load(root, before["tree"].as_str().unwrap())
            .unwrap()
            .unwrap();
        for tier in &legacy.passes[0].tiers {
            assert!(crate::gate_stamp::qualified_pass(
                &legacy, tier, &scope, &scope["recipe_producer"],
            ).is_none(), "schema 2 cannot authorize changed reuse");
        }
        for schema in [
            serde_json::Value::Null,
            serde_json::json!(true),
            serde_json::json!("3"),
            serde_json::json!(3.0),
            serde_json::json!(1),
            serde_json::json!(4),
        ] {
            recipe_doc["schema"] = schema.clone();
            std::fs::write(&recipe_path, recipe_doc.to_string()).unwrap();
            assert!(
                crate::gate_stamp::load(root, before["tree"].as_str().unwrap())
                    .unwrap()
                    .is_none(),
                "schema {schema} must not load as a recipe record"
            );
        }
        std::fs::write(&recipe_path, "{not json").unwrap();
        assert!(crate::gate_stamp::load(root, before["tree"].as_str().unwrap()).is_err());
        std::fs::write(&recipe_path, &valid_recipe).unwrap();
        std::fs::remove_file(&changed_path).unwrap();
        let skipped: Vec<_> = jobs
            .iter()
            .map(|name| {
                (
                    (*name).to_owned(),
                    Verdict::Skip("external prerequisite".to_owned()),
                )
            })
            .collect();
        assert_eq!(
            complete_changed(root, &before, &scope, &jobs, &skipped)
                .unwrap_err()
                .to_string(),
            format!(
                "ci-job changed: selected job {} did not PASS; no completion receipt",
                jobs[0]
            )
        );
        assert!(!changed_path.exists());
        std::fs::write(root.join("README.md"), "dirty\n").unwrap();
        assert_eq!(
            complete_changed(root, &before, &scope, &jobs, &passes)
                .unwrap_err()
                .to_string(),
            "the checkout differs from HEAD in 1 path(s), first `M README.md`"
        );
        assert!(!changed_path.exists());
        git(&["checkout", "--", "README.md"]);
        complete_changed(root, &before, &scope, &jobs, &passes).unwrap();
        git(&["commit", "-q", "--allow-empty", "-m", "new head"]);
        assert!(
            crate::gate_stamp::record_scoped(
                root,
                before["tree"].as_str().unwrap(),
                "recipe",
                &[],
                &scope,
                &[],
            )
            .is_err()
        );
        scope["recipe_producer"] = crate::gate_stamp::recipe_producer(root).unwrap();
        recipe(&scope);
        let moved = crate::gate_stamp::completion_identity(root).unwrap();
        complete_changed(root, &moved, &scope, &jobs, &passes).unwrap();
    }

    #[test]
    fn recipe_covered_frontend_static_commands_do_not_dispatch_again() {
        #[cfg(unix)]
        use std::os::unix::process::ExitStatusExt;
        #[cfg(windows)]
        use std::os::windows::process::ExitStatusExt;

        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .args(args)
                .current_dir(root)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_AUTHOR_NAME", "test")
                .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
                .env("GIT_COMMITTER_NAME", "test")
                .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
                .output()
                .unwrap();
            assert!(output.status.success(), "{args:?}: {output:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::create_dir_all(root.join("app/src")).unwrap();
        std::fs::write(root.join("app/src/App.tsx"), "export {};\n").unwrap();
        std::fs::create_dir_all(root.join("mobile")).unwrap();
        for project in ["app", "mobile"] {
            std::fs::write(root.join(project).join("package.json"), "{}").unwrap();
        }
        git(&["add", "."]);
        git(&["commit", "-qm", "fixture"]);
        git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        std::fs::write(root.join("app/src/App.tsx"), "export const app = 1;\n").unwrap();
        git(&["commit", "-qam", "change"]);
        // File probes remain real; only spawning external programs is replaced.
        let bin = root.join("app/node_modules/.bin");
        std::fs::create_dir_all(&bin).unwrap();
        for name in ["tsc", "biome"] {
            std::fs::write(bin.join(name), "external command boundary\n").unwrap();
        }
        git(&["config", "core.excludesFile", "/dev/null"]);
        std::fs::write(root.join(".git/info/exclude"), "app/node_modules/\n").unwrap();
        let before = crate::gate_stamp::completion_identity(root).unwrap();
        let pkgs = gate_map::Packages(Vec::new(), Default::default(), Default::default());
        let (_, files, plan) =
            gate_map::plan_since(root, &pkgs, Some("origin/main"), gate_map::Target::Local)
                .unwrap();
        assert_eq!(files, ["app/src/App.tsx"]);
        let (selected, _) = partition(&plan);
        assert!(selected.iter().any(|j| j.name == "frontend-static"));
        let mut scope = gate_map::stamp_scope(&pkgs, &plan, before["base"].as_str().unwrap());
        scope["backend_base"] = before["base"].clone();
        let producer = crate::gate_stamp::recipe_producer(root).unwrap();
        scope["recipe_producer"] = producer.clone();
        let jobs = [job("frontend-static").unwrap()];
        let expected: Vec<_> = steps(jobs[0], root)
            .into_iter()
            .filter_map(|s| match s.action {
                Action::Cmd { program, args, .. } => Some((program, args)),
                Action::Task(_) => None,
            })
            .collect();
        assert!(!expected.is_empty());
        let execute = |fail_dispatch: bool| {
            let mut reuse = RecipeReuse::load(root, scope.clone()).unwrap();
            let mut dispatched = Vec::new();
            let mut status = |command: &mut Command| {
                let args: Vec<_> = command
                    .get_args()
                    .map(|arg| arg.to_string_lossy().into_owned())
                    .collect();
                if args != ["--version"] {
                    dispatched.push((PathBuf::from(command.get_program()), args));
                    if fail_dispatch {
                        return Err(std::io::Error::other("recipe-covered command dispatched"));
                    }
                }
                Ok(std::process::ExitStatus::from_raw(0))
            };
            let result = run_jobs_reusing_with(
                root,
                &[],
                &jobs,
                &[],
                &|step| matches!(&step.action, Action::Cmd { .. }),
                None,
                &mut CommandRunner {
                    status: &mut status,
                    output: &mut |_| panic!("frontend-static has no output probe"),
                },
                Some(&mut reuse),
                None,
                false,
                None,
            );
            (result, dispatched)
        };
        let (control, dispatched) = execute(false);
        control.expect("without coverage the production command group must pass at the boundary");
        assert_eq!(dispatched, expected);
        let tree = before["tree"].as_str().unwrap();
        crate::gate_stamp::record_scoped(
            root,
            tree,
            "recipe",
            &[gate_map::Tier::FrontendStatic.name().to_owned()],
            &scope,
            &[],
        )
        .unwrap()
        .unwrap();
        let stamp = crate::gate_stamp::load(root, tree).unwrap().unwrap();
        assert!(
            crate::gate_stamp::qualified_pass(&stamp, "frontend-static", &scope, &producer)
                .is_some()
        );
        let mut other_scope = scope.clone();
        other_scope["features"] = serde_json::json!(["different-features"]);
        assert!(
            crate::gate_stamp::qualified_pass(&stamp, "frontend-static", &other_scope, &producer)
                .is_none()
        );
        let mut other_scope = scope.clone();
        other_scope["frontend_static_commands"][0]["args"] =
            serde_json::json!(["different-command"]);
        assert!(
            crate::gate_stamp::qualified_pass(&stamp, "frontend-static", &other_scope, &producer)
                .is_none()
        );
        let mut other_producer = producer.clone();
        other_producer["toolchain"]["node"] = serde_json::json!("different-node");
        assert!(
            crate::gate_stamp::qualified_pass(&stamp, "frontend-static", &scope, &other_producer)
                .is_none()
        );
        // A legacy cache entry remains readable but cannot authorize changed-job reuse.
        let original = std::fs::read(&stamp.path).unwrap();
        let mut legacy: serde_json::Value = serde_json::from_slice(&original).unwrap();
        legacy["schema"] = serde_json::json!(2);
        std::fs::write(&stamp.path, legacy.to_string()).unwrap();
        let legacy = crate::gate_stamp::load(root, tree).unwrap().unwrap();
        assert!(legacy.passed("frontend-static").is_some());
        assert!(
            crate::gate_stamp::qualified_pass(&legacy, "frontend-static", &scope, &producer)
                .is_none()
        );
        let (legacy_control, dispatched) = execute(false);
        legacy_control.expect("unqualified evidence must dispatch the command group");
        assert_eq!(dispatched, expected);
        std::fs::write(&stamp.path, original).unwrap();
        let (covered, dispatched) = execute(true);
        assert!(
            covered.is_ok(),
            "qualified frontend-static commands must not spawn again: {:?}; error: {:?}",
            dispatched,
            covered.err()
        );
        assert!(dispatched.is_empty(), "{dispatched:?}");

        // A job whose every step the stamp covered ran nothing in this run: it is REUSED from
        // the tier-stamp run, the job ledger records nothing, and the receipt names that run.
        let mut reuse = RecipeReuse::load(root, scope.clone()).unwrap();
        let mut ledger = crate::gate_stamp::job_ledger(root, &before, &scope, true).unwrap();
        let mut status = |command: &mut Command| {
            let version = command.get_args().eq([std::ffi::OsStr::new("--version")]);
            if version {
                Ok(std::process::ExitStatus::from_raw(0))
            } else {
                Err(std::io::Error::other("a covered command dispatched"))
            }
        };
        let results = run_jobs_reusing_with(
            root,
            &[],
            &jobs,
            &[],
            &|step| matches!(&step.action, Action::Cmd { .. }),
            None,
            &mut CommandRunner {
                status: &mut status,
                output: &mut |_| panic!("frontend-static has no output probe"),
            },
            Some(&mut reuse),
            Some(&mut ledger),
            false,
            None,
        )
        .unwrap();
        let Verdict::Reused(from) = &results[0].1 else {
            panic!("a fully covered job was {}", word(&results[0].1));
        };
        assert!(from.contains("gate recipe"), "{from}");
        assert!(ledger.credited().is_empty(), "a covered job was recorded");
        assert!(
            crate::gate_stamp::job_ledger(root, &before, &scope, true)
                .unwrap()
                .reuse("frontend-static")
                .is_none()
        );
        let receipt = complete_changed_reusing(
            root,
            &before,
            &reuse,
            Some(&ledger),
            &["frontend-static"],
            &results,
        )
        .unwrap();
        let doc: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&receipt).unwrap()).unwrap();
        assert_eq!(
            doc["passed_by"][0]["tier_stamp"],
            serde_json::json!(stamp.path)
        );
        assert_eq!(doc["passed_by"][0]["gate"], "recipe");
        assert_eq!(doc["passed_by"][0]["reused"], true);
        std::fs::remove_file(&receipt).unwrap();

        // This bounded executor test keeps the real source check as its uncovered work.
        // The production changed caller admits every step, including assets and licences.
        let mut reuse = RecipeReuse::load(root, scope.clone()).unwrap();
        let mut status = |_: &mut Command| Ok(std::process::ExitStatus::from_raw(0));
        let mut output = |_: &mut Command| panic!("no output probe");
        let mut runner = CommandRunner {
            status: &mut status,
            output: &mut output,
        };
        let results = run_jobs_reusing_with(
            root,
            &[],
            &jobs,
            &[],
            &|step| {
                matches!(&step.action, Action::Cmd { .. })
                    || step.label == "no font sources or declared font packages"
            },
            None,
            &mut runner,
            Some(&mut reuse),
            None,
            false,
            None,
        )
        .unwrap();
        assert_eq!(reuse.reused.len(), expected.len());
        let receipt =
            complete_changed_reusing(root, &before, &reuse, None, &["frontend-static"], &results)
                .unwrap();
        let doc: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&receipt).unwrap()).unwrap();
        assert_eq!(doc["reused"], serde_json::json!(reuse.reused));
        assert_eq!(doc["reused"][0]["stamp"], serde_json::json!(stamp.path));
        assert_eq!(doc["reused"][0]["source_pass"]["scope"], scope);
        std::fs::remove_file(&receipt).unwrap();

        // Missing output must still fail the real internal asset check after reuse.
        let failed = run_jobs_reusing_with(
            root,
            &[],
            &jobs,
            &[],
            &|step| step.label != "licence lists current",
            None,
            &mut runner,
            Some(&mut reuse),
            None,
            false,
            None,
        );
        assert!(
            failed.is_err(),
            "internal asset check was credited by command coverage"
        );
        assert!(!receipt.exists());
        assert!(
            run_jobs_reusing_with(
                root,
                &[],
                &jobs,
                &[],
                &|_| false,
                None,
                &mut runner,
                Some(&mut reuse),
                None,
                false,
                None,
            )
            .is_err(),
            "empty filtering passed"
        );

        for field in [
            "features",
            "frontend_static_commands",
            "environment",
            "merge_base",
            "backend_base",
        ] {
            let mut unequal = RecipeReuse::load(root, scope.clone()).unwrap();
            unequal.scope[field] = serde_json::json!("unequal");
            for step in steps(jobs[0], root) {
                assert!(!unequal.covers(root, jobs[0].name, &step), "{field}");
            }
        }
        let command = in_dir(
            cmd(root, bin.join("vite"), &["build", "--unequal"]),
            root.join("app"),
        );
        assert!(!reuse.covers(root, "frontend-static", &command));
        assert!(!reuse.covers(root, FRONTEND_UNIT, &command));
        assert!(!reuse.covers(root, "frontend-static", &task("unclassified", |_| Ok(()))));
        let mut changed_tools = RecipeReuse::load(root, scope.clone()).unwrap();
        changed_tools.scope["recipe_producer"]["toolchain"]["node"] = serde_json::json!("changed");
        assert!(
            complete_changed_reusing(
                root,
                &before,
                &changed_tools,
                None,
                &["frontend-static"],
                &results,
            )
            .is_err()
        );
        assert!(!receipt.exists());
        std::fs::write(root.join("app/src/App.tsx"), "dirty").unwrap();
        assert!(RecipeReuse::load(root, scope).is_err());
        assert!(
            complete_changed_reusing(root, &before, &reuse, None, &["frontend-static"], &results)
                .is_err()
        );
        assert!(!receipt.exists());
    }

    #[test]
    fn changed_packages_reach_production_test_steps_without_environment_mutation() {
        let root = root();
        let pkgs = gate_map::Packages::load(&root).unwrap();
        let test = job(TEST).unwrap();
        for (files, foundation_runs) in [
            (vec![".hylla/launcher/src/lib.rs".to_owned()], false),
            (vec!["xtask/src/ci_job.rs".to_owned()], true),
        ] {
            let plan = gate_map::plan(&pkgs, &files);
            let packages = gate_map::test_packages(&pkgs, &plan);
            assert!(!packages.is_empty());
            let labels: Vec<_> = steps_with_packages(test, &root, Some(&mapped(&packages, &plan)))
                .into_iter()
                .map(|s| s.label)
                .collect();
            assert_eq!(
                labels.iter().any(|s| s == "foundation known-red ratchet"),
                foundation_runs,
                "{packages}: {labels:?}"
            );
            assert!(
                labels
                    .iter()
                    .any(|s| s == &format!("cargo {}", TEST_BUILD.join(" ")))
            );
            if !foundation_runs {
                assert_eq!(packages, "hylla-agent-launch xtask");
                let filter = gate_map::gate_filterset(&["hylla-agent-launch", "xtask"]);
                assert!(labels.iter().any(|s| s.contains(&format!("-E {filter}"))));
                assert!(
                    !labels
                        .iter()
                        .any(|s| s.contains("--exclude hylla-foundation"))
                );
            }
        }
    }

    /// A change that selects everything still runs the foundation's test job and the Tauri suites
    /// in `changed`, and never the browser suite, which the map still selects: it is left to the
    /// nightly, and the skip says so.
    #[test]
    fn changed_selection_keeps_foundation_and_native_jobs_and_leaves_the_browser_job_out() {
        let jobs = names(&["xtask/src/ci_job.rs"]);
        for name in ["test", "tauri-suites"] {
            assert!(jobs.contains(&name), "{name}: {jobs:?}");
        }
        let pkgs = gate_map::Packages::load(&root()).unwrap();
        let plan = gate_map::plan(&pkgs, &["xtask/src/ci_job.rs".to_owned()]);
        let (_, skip) = partition(&plan);
        for name in OFF_ROUND_JOBS {
            assert!(!jobs.contains(&name), "{name}: {jobs:?}");
            assert!(
                gate_map::job_selection(&plan)
                    .iter()
                    .any(|(j, r)| *j == name && r.is_ok()),
                "the map still selects {name}"
            );
            assert!(
                skip.iter()
                    .any(|(j, why)| j.name == name && why == OFF_ROUND_WHY),
                "{name}: {:?}",
                skip.iter()
                    .map(|(j, why)| (j.name, why))
                    .collect::<Vec<_>>()
            );
        }
        for name in OFF_ROUND_JOBS {
            assert!(
                job(name).unwrap().per_push,
                "{name} stays in all and release-check"
            );
            assert!(NIGHTLY_JOBS.contains(&name), "{name} runs each night");
        }
        assert!(
            !NIGHTLY_JOBS.contains(&"tauri-suites"),
            "tauri-suites runs in the round"
        );
    }

    /// The per-push jobs the gate map runs for `files`, with no base to compare a root lock
    /// against.
    fn names(files: &[&str]) -> Vec<&'static str> {
        let pkgs = gate_map::Packages::load(&root()).unwrap();
        let files: Vec<String> = files.iter().map(|s| s.to_string()).collect();
        let (run, _) = partition(&gate_map::plan(&pkgs, &files));
        run.into_iter().map(|j| j.name).collect()
    }

    fn tauri(files: &[&str]) -> bool {
        names(files).contains(&"tauri-suites")
    }

    /// One real front-end change: an app module, its test, a test double and two phone tests.
    const FRONT_END_CHANGE: [&str; 5] = [
        "app/src/lib/boardReader.ts",
        "app/src/lib/boardReader.test.ts",
        "app/src/lib/remote/fakeDesktop.test-support.ts",
        "app/src/mobile/PhoneDesktop.test.tsx",
        "app/src/mobile/boardChangeTerminal.test.tsx",
    ];

    /// The labels of the `lint` steps `ci-job changed` runs for `files`.
    fn changed_lint_labels(pkgs: &gate_map::Packages, files: &[&str]) -> Vec<String> {
        let files: Vec<String> = files.iter().map(|s| s.to_string()).collect();
        let plan = gate_map::plan(pkgs, &files);
        let packages = gate_map::test_packages(pkgs, &plan);
        steps_with_packages(
            job("lint").unwrap(),
            &root(),
            Some(&mapped(&packages, &plan)),
        )
        .into_iter()
        .map(|s| s.label)
        .collect()
    }

    /// The per-push jobs the gate map runs for `files`, against packages loaded once.
    fn selected_jobs(pkgs: &gate_map::Packages, files: &[&str]) -> Vec<&'static str> {
        let files: Vec<String> = files.iter().map(|s| s.to_string()).collect();
        let (run, _) = partition(&gate_map::plan(pkgs, &files));
        run.into_iter().map(|j| j.name).collect()
    }

    /// A front-end change no workspace crate reads runs every lint guard, since each reads the
    /// whole tree, and drops only lint's workspace clippy and rustdoc check and the hook suites,
    /// whose inputs it leaves alone.
    #[test]
    fn changed_lint_drops_only_the_workspace_builds_for_a_front_end_change() {
        let pkgs = gate_map::Packages::load(&root()).unwrap();
        let left_out: Vec<String> = hook_suite_steps(&root())
            .into_iter()
            .map(|s| s.label)
            .collect();
        let want: Vec<String> = steps(job("lint").unwrap(), &root())
            .into_iter()
            .filter(|s| !is_workspace_build(s) && !left_out.contains(&s.label))
            .map(|s| s.label)
            .collect();
        assert_eq!(changed_lint_labels(&pkgs, &FRONT_END_CHANGE), want);
        assert!(selected_jobs(&pkgs, &FRONT_END_CHANGE).contains(&"lint"));
    }

    /// The secret guard's suite as lint runs it, and the lint labels a merge run keeps for
    /// `files`.
    fn secret_guard_selection(files: &[&str]) -> (String, Vec<String>) {
        let pkgs = gate_map::Packages::load(&root()).unwrap();
        (
            secret_guard_suite(&root()).label,
            changed_lint_labels(&pkgs, files),
        )
    }

    /// A merge run whose change touches none of the secret guard's inputs leaves its suite out. A
    /// change that reaches no hook input leaves every hook suite out; a change to another hook
    /// file runs the other suites and still leaves the secret guard's out.
    #[test]
    fn changed_lint_leaves_the_secret_guard_suite_out_when_none_of_its_inputs_changed() {
        let (suite, labels) = secret_guard_selection(&FRONT_END_CHANGE);
        assert_eq!(suite, "python3 -B .claude/hooks/secret_guard_test.py");
        assert!(!labels.contains(&suite), "{labels:?}");
        for other in HOOK_GUARD_SUITES {
            let left = format!("python3 -B {other}");
            assert!(!labels.contains(&left), "{other} still runs: {labels:?}");
        }
        let (_, labels) = secret_guard_selection(&[".claude/hooks/signal_guard.py"]);
        assert!(!labels.contains(&suite), "{labels:?}");
        for other in HOOK_GUARD_SUITES {
            let want = format!("python3 -B {other}");
            assert!(labels.contains(&want), "{other} left out: {labels:?}");
        }
    }

    /// A change under `.claude/` or to the code that selects the suites runs every hook suite, the
    /// tooling change that lands by `ci-job lint` and its own tests among them. A plain
    /// `ci-job lint` has no selection and runs them all.
    #[test]
    fn changed_lint_runs_every_hook_suite_when_a_hook_input_changed() {
        let all: Vec<String> = hook_suite_steps(&root())
            .into_iter()
            .map(|s| s.label)
            .collect();
        assert_eq!(all.len(), 1 + HOOK_GUARD_SUITES.len());
        let pkgs = gate_map::Packages::load(&root()).unwrap();
        for input in [
            ".claude/settings.json",
            ".claude/hooks/app_control_guard.py",
            ".claude/hooks/fail_closed_test.py",
            ".claude/hooks/shell_words.py",
            ".claude/skills/handoff/SKILL.md",
            "xtask/src/ci_job.rs",
            "xtask/src/gate_map.rs",
            "xtask/src/pinned_python.rs",
        ] {
            let labels = changed_lint_labels(&pkgs, &[FRONT_END_CHANGE[0], input]);
            for suite in HOOK_GUARD_SUITES {
                let want = format!("python3 -B {suite}");
                assert!(
                    labels.contains(&want),
                    "{input}: {suite} left out: {labels:?}"
                );
            }
        }
        let lint = steps(job("lint").unwrap(), &root());
        for label in &all {
            assert!(lint.iter().any(|s| s.label == *label), "{label}");
        }
    }

    /// A change to any one input runs the suite: the suite, the guard, the parser, the selection
    /// code with the Python pin, the gate map and the pinned interpreter's finder.
    #[test]
    fn changed_lint_runs_the_secret_guard_suite_when_any_one_input_changed() {
        for input in SECRET_GUARD_INPUTS {
            let (suite, labels) = secret_guard_selection(&[input]);
            assert!(labels.contains(&suite), "{input}: {labels:?}");
            let (_, labels) = secret_guard_selection(&[FRONT_END_CHANGE[0], input]);
            assert!(
                labels.contains(&suite),
                "{input} beside a front-end file: {labels:?}"
            );
        }
    }

    #[test]
    fn docs_fingerprints_count_only_the_child_build() {
        let root = root();
        let label = workspace_doc_step(&root).label;
        let unit = "DEBUG cargo::compiler::fingerprint: fingerprint at: example";
        for (child, expected) in [
            (format!("{unit}\n{unit}"), "Unit observations: 2; fresh: 2;"),
            (String::new(), "Unit observations: 0; fresh: unknown;"),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let summary = temp.path().join("summary");
            let output = Command::new("bash")
                .current_dir(&root)
                .args([".github/cargo-fingerprints.sh", "docs", "printf", "%s\\n"])
                .arg(format!("{unit}\n\x1b[1m▶ {label}\x1b[0m\n{child}"))
                .env("GITHUB_STEP_SUMMARY", &summary)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let report = std::fs::read_to_string(summary).unwrap();
            assert!(report.contains(expected), "expected {expected} in {report}");
        }
    }

    #[test]
    fn fingerprints_print_the_summary_after_build_output_and_keep_the_build_status() {
        let temp = tempfile::tempdir().unwrap();
        let summary = temp.path().join("summary");
        let output = Command::new("bash")
            .current_dir(root())
            .args([
                ".github/cargo-fingerprints.sh",
                "archive",
                "sh",
                "-c",
                "printf 'build output\\n'; exit 37",
            ])
            .env("GITHUB_STEP_SUMMARY", &summary)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(37));
        let report = std::fs::read_to_string(summary).unwrap();
        assert!(report.starts_with("### Why cargo rebuilds (archive)"));
        assert!(report.contains("Build exit: 37;"));
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            format!("build output\n{report}")
        );
    }

    #[test]
    fn docs_print_the_twenty_slowest_timed_units_after_the_fingerprint_report() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("cargo-timings");
        std::fs::create_dir(&folder).unwrap();
        let report = folder.join("cargo-timing-20261214T064648453Z-8b07035c11beda4f.html");
        let mut table = String::from(
            "<table><tr><td>Max concurrency:</td><td>8 (jobs=6 ncpu=12)</td></tr></table>\n<table><tbody>\n",
        );
        for rank in 1..=21 {
            table.push_str(&format!(
                "<tr>\n<td>{rank}.</td>\n<td>unit-{rank} (doc)</td>\n<td>{}.0s</td>\n<td></td>\n</tr>\n",
                22 - rank
            ));
        }
        table.push_str(
            r#"</tbody></table>
const UNIT_DATA = [
  {"name":"one","version":"1","target":"lib","mode":"doc","start":1.25,"duration":4.5},
  {"name":"one","version":"1","target":"bin","mode":"doc","start":2,"duration":1}
];"#,
        );
        std::fs::write(&report, table).unwrap();
        let output = Command::new("bash")
            .current_dir(root())
            .args([".github/cargo-fingerprints.sh", "docs", "sh", "-c"])
            .arg("printf 'Timing report saved to %s\\n' \"$1\"; exit 37")
            .arg("sh")
            .arg(report)
            .env("CARGO_TARGET_DIR", temp.path())
            .env("GITHUB_STEP_SUMMARY", temp.path().join("summary"))
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(37));
        let stdout = String::from_utf8(output.stdout).unwrap();
        let (before, timings) = stdout.split_once("### Slowest Cargo units").unwrap();
        assert!(before.contains("### Why cargo rebuilds"));
        assert!(timings.contains("Peak concurrent units: 8"));
        let units: Vec<_> = timings.lines().filter(|l| l.starts_with("- ")).collect();
        assert_eq!(units.len(), 20);
        assert_eq!(units[0], "- 21.0s: unit-1 (doc)");
        assert_eq!(units[19], "- 2.0s: unit-20 (doc)");
        assert!(timings.lines().any(|line| line
            == r#"DOC_TIMELINE=[["one v1","lib","doc",1.25,5.75],["one v1","bin","doc",2,3]]"#));
    }

    #[test]
    fn archive_logs_only_slow_units_from_its_own_announced_report() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("cargo-timings");
        std::fs::create_dir(&folder).unwrap();
        let report = folder.join("cargo-timing-20261214T064648453Z-8b07035c11beda4f.html");
        std::fs::write(&report, "<tr><td>Max concurrency:</td><td>8 (jobs=6)</td></tr>\n<tr><td>1.</td><td>unit-a</td><td>8.0s</td></tr>\nconst UNIT_DATA = [\n];").unwrap();
        for (build, timed) in [
            (
                "printf 'Timing report saved to %s\\n' \"$1\"; exit 37",
                true,
            ),
            ("exit 37", false),
        ] {
            let output = Command::new("bash")
                .current_dir(root())
                .args([".github/cargo-fingerprints.sh", "archive", "sh", "-c"])
                .args([build, "sh"])
                .arg(&report)
                .env("CARGO_TARGET_DIR", temp.path())
                .env("GITHUB_STEP_SUMMARY", temp.path().join("summary"))
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(37));
            let stdout = String::from_utf8(output.stdout).unwrap();
            assert_eq!(stdout.contains("- 8.0s: unit-a"), timed, "{stdout}");
            assert!(!stdout.contains("Peak concurrent units"));
            assert!(!stdout.contains("DOC_TIMELINE="));
        }
    }

    #[test]
    fn docs_sampler_logs_only_resource_fields_and_keeps_build_status() {
        let proc = tempfile::tempdir().unwrap();
        for (path, value) in [
            ("stat", "cpu 10 0 5 80 5 0 0 0\n"),
            ("loadavg", "1.00 2.00 3.00 1/10 123\n"),
            (
                "meminfo",
                "MemFree: 20 kB\nMemAvailable: 50 kB\nSwapTotal: 100 kB\nSwapFree: 80 kB\n",
            ),
        ] {
            std::fs::write(proc.path().join(path), value).unwrap();
        }
        let pid = proc.path().join("42");
        std::fs::create_dir(&pid).unwrap();
        std::fs::write(
            pid.join("stat"),
            "42 (rustdoc) S 1 1 1 0 0 0 0 0 0 0 100 50 0 0 0 0 1 0 0 0 10\n",
        )
        .unwrap();
        std::fs::write(
            pid.join("cmdline"),
            b"rustdoc\0--crate-name\0example\0private-argument\0",
        )
        .unwrap();
        let output = Command::new("/bin/bash")
            .current_dir(root())
            .arg(".github/sample-docs.sh")
            .arg(proc.path())
            .args(["sh", "-c", "printf 'build output\\n'; exit 37"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(37));
        assert_eq!(output.stdout, b"build output\n");
        let log = String::from_utf8(output.stderr).unwrap();
        assert!(
            log.contains("DOC_SAMPLE") && log.contains("swap_free_kib=80"),
            "{log}"
        );
        assert!(
            log.contains("rustdoc pid=42 crate=example state=S cpu_s=") && log.contains("rss_kib="),
            "{log}"
        );
        assert!(!log.contains("private-argument"));
    }

    #[test]
    fn workflow_python_versions_match_the_pin() {
        let mut declarations = 0;
        for entry in std::fs::read_dir(root().join(".github/workflows")).unwrap() {
            let path = entry.unwrap().path();
            if !matches!(
                path.extension().and_then(|s| s.to_str()),
                Some("yml" | "yaml")
            ) {
                continue;
            }
            for (i, line) in std::fs::read_to_string(&path).unwrap().lines().enumerate() {
                let Some(value) = line.trim_start().strip_prefix("python-version:") else {
                    continue;
                };
                let scalar = value.split_once(" #").map_or(value, |(s, _)| s).trim();
                let version = ['\'', '"']
                    .into_iter()
                    .find_map(|q| scalar.strip_prefix(q)?.strip_suffix(q))
                    .unwrap_or(scalar);
                assert_eq!(
                    version,
                    PYTHON_PIN,
                    "{}:{}: python-version",
                    path.display(),
                    i + 1
                );
                declarations += 1;
            }
        }
        assert!(declarations > 0, "no workflow declares python-version");
    }

    /// The code that decides the skip, and holds the Python pin, is itself an input: a change to
    /// the judge runs the judged.
    #[test]
    fn changed_lint_runs_the_secret_guard_suite_when_the_selection_code_changed() {
        assert!(SECRET_GUARD_INPUTS.contains(&"xtask/src/ci_job.rs"));
        assert!(
            std::fs::read_to_string(root().join("xtask/src/ci_job.rs"))
                .unwrap()
                .contains(&format!("\"{PYTHON_PIN}\"")),
            "the pin moved out of ci_job.rs, so the inputs no longer cover it"
        );
        let (suite, labels) = secret_guard_selection(&["xtask/src/ci_job.rs"]);
        assert!(labels.contains(&suite), "{labels:?}");
    }

    /// A plain `ci-job lint`, release-check and the nightly have no selection, and `changed` with
    /// no base plans everything: each runs the suite.
    #[test]
    fn the_secret_guard_suite_runs_with_no_base() {
        let lint = job("lint").unwrap();
        let suite = secret_guard_suite(&root()).label;
        assert!(steps(lint, &root()).iter().any(|s| s.label == suite));
        assert!(steps_not_selected(lint, None).is_empty());
        let pkgs = gate_map::Packages::load(&root()).unwrap();
        let (_, files, plan) =
            gate_map::plan_since(&root(), &pkgs, None, gate_map::Target::Local).unwrap();
        assert!(files.is_empty());
        let packages = gate_map::test_packages(&pkgs, &plan);
        let selection = mapped(&packages, &plan);
        assert!(selection.secret_guard_inputs);
        assert!(selection.hook_suites_inputs);
        assert!(
            steps_with_packages(lint, &root(), Some(&selection))
                .iter()
                .any(|s| s.label == suite)
        );
    }

    /// A left-out step is named NOT SELECTED with its reason under its job, and the token does
    /// not change.
    #[test]
    fn a_left_out_step_is_named_not_selected_in_the_summary() {
        let pkgs = gate_map::Packages::load(&root()).unwrap();
        let files: Vec<String> = FRONT_END_CHANGE.iter().map(|s| s.to_string()).collect();
        let plan = gate_map::plan(&pkgs, &files);
        let packages = gate_map::test_packages(&pkgs, &plan);
        let selection = mapped(&packages, &plan);
        let jobs = [job("lint").unwrap(), job(TEST).unwrap()];
        let left_out = not_selected_step_lines(jobs, Some(&selection));
        let hook_why = format!(
            "no path under .claude/ and none of {} changed",
            HOOK_SUITE_CODE.join(", ")
        );
        let mut want = vec![(
            "lint: python3 -B .claude/hooks/secret_guard_test.py".to_owned(),
            format!(
                "none of its inputs changed: {}",
                SECRET_GUARD_INPUTS.join(", ")
            ),
        )];
        want.extend(
            HOOK_GUARD_SUITES
                .iter()
                .map(|suite| (format!("lint: python3 -B {suite}"), hook_why.clone())),
        );
        assert_eq!(left_out, want);
        assert!(not_selected_step_lines(jobs, None).is_empty());
        let times = job_times::Times::default();
        let results = [("lint", Verdict::Pass)];
        let lines = summary_lines(&results, &left_out, &[], &times);
        assert_eq!(
            lines[1],
            "  NOT SELECTED            lint: python3 -B .claude/hooks/secret_guard_test.py — \
             none of its inputs changed: .claude/hooks/secret_guard_test.py, \
             .claude/hooks/secret_guard.py, .claude/hooks/shell_words.py, xtask/src/ci_job.rs, \
             xtask/src/gate_map.rs, xtask/src/pinned_python.rs"
        );
        assert_eq!(lines.last().unwrap(), "CI_JOB_RESULT: PASS");
    }

    /// A merge run of a front-end change never sends a hook suite to the runner, and its summary
    /// names each one NOT SELECTED. A merge run of a change to another hook file sends the other
    /// suites and still leaves the secret guard's out: the control that the suites the pinned
    /// CPython runs reach the runner at all, so this needs that interpreter.
    #[cfg(unix)]
    #[test]
    fn a_merge_run_never_sends_the_left_out_hook_suites_and_names_them_in_the_summary() {
        let front_end: Vec<&str> = FRONT_END_CHANGE.to_vec();
        let dispatched = merge_run_dispatches(&front_end);
        for suite in HOOK_GUARD_SUITES.iter().chain([&SECRET_GUARD_SUITE]) {
            assert!(
                !dispatched
                    .sent
                    .iter()
                    .any(|w| w.last().map(String::as_str) == Some(*suite)),
                "{suite} sent: {:?}",
                dispatched.sent
            );
        }
        let want = job_times::job_line(
            "NOT SELECTED",
            "",
            &format!("lint: {}", secret_guard_suite(&root()).label),
            Some(&format!(
                "none of its inputs changed: {}",
                SECRET_GUARD_INPUTS.join(", ")
            )),
        );
        assert!(
            dispatched.summary.contains(&want),
            "{:?}",
            dispatched.summary
        );
        let want = job_times::job_line(
            "NOT SELECTED",
            "",
            &format!("lint: python3 -B {}", HOOK_GUARD_SUITES[0]),
            Some(&format!(
                "no path under .claude/ and none of {} changed",
                HOOK_SUITE_CODE.join(", ")
            )),
        );
        assert!(
            dispatched.summary.contains(&want),
            "{:?}",
            dispatched.summary
        );

        let hook = merge_run_dispatches(&[".claude/hooks/signal_guard.py"]);
        let sent = |suite: &str| {
            hook.sent
                .iter()
                .any(|w| w.last().map(String::as_str) == Some(suite))
        };
        assert!(!sent(SECRET_GUARD_SUITE), "{:?}", hook.sent);
        for suite in HOOK_GUARD_SUITES {
            assert!(sent(suite), "{suite}: {:?}", hook.sent);
        }
    }

    /// What a merge run of `files` sent to the runner, and its summary lines.
    #[cfg(unix)]
    struct MergeRun {
        sent: Vec<Vec<String>>,
        summary: Vec<String>,
    }

    #[cfg(unix)]
    fn merge_run_dispatches(changed: &[&str]) -> MergeRun {
        use std::os::unix::process::ExitStatusExt as _;
        let root = root();
        let pkgs = gate_map::Packages::load(&root).unwrap();
        let files: Vec<String> = changed.iter().map(|s| s.to_string()).collect();
        let plan = gate_map::plan(&pkgs, &files);
        let packages = gate_map::test_packages(&pkgs, &plan);
        let selection = mapped(&packages, &plan);
        let mut dispatched = Vec::new();
        let mut status = |c: &mut Command| {
            dispatched.push(command_words(c));
            Ok(std::process::ExitStatus::from_raw(0))
        };
        // Each probe that reads a report gets the one it looks for; any other is an interpreter
        // asked for its version, which answers the pin.
        let mut output = |c: &mut Command| {
            let words = command_words(c);
            let report = match words.get(1).map(String::as_str) {
                Some("fmt") => "rustfmt 1".to_owned(),
                Some("clippy") => "clippy 1".to_owned(),
                Some("shear") => "Version: 1.14.1".to_owned(),
                _ => format!("{PYTHON_PIN}\n{}", words[0]),
            };
            Ok(std::process::Output {
                status: std::process::ExitStatus::from_raw(0),
                stdout: report.into_bytes(),
                stderr: Vec::new(),
            })
        };
        let run = run_jobs_summarised(
            &root,
            &[],
            &[job("lint").unwrap()],
            &[],
            &|s| matches!(s.action, Action::Cmd { .. }),
            Some(&selection),
            &mut CommandRunner {
                status: &mut status,
                output: &mut output,
            },
            None,
            None,
            false,
            None,
        )
        .unwrap();
        let verdicts: Vec<(&str, &str)> = run.results.iter().map(|(n, v)| (*n, word(v))).collect();
        assert_eq!(verdicts, [("lint", "PASS")]);
        MergeRun {
            sent: dispatched,
            summary: summary_lines(&run.results, &run.left_out, &run.reruns, &run.times),
        }
    }

    /// The hook files the input audit allows are the hook files the skip watches.
    #[test]
    fn the_input_audit_names_the_hook_inputs_the_skip_watches() {
        let audit =
            std::fs::read_to_string(root().join(".claude/hooks/secret_guard_inputs_test.py"))
                .unwrap();
        let line = audit
            .lines()
            .find(|l| l.starts_with("INPUTS = ("))
            .expect("the audit names its INPUTS on one line");
        let named: BTreeSet<&str> = line.split('"').skip(1).step_by(2).collect();
        let watched: BTreeSet<&str> = SECRET_GUARD_INPUTS
            .iter()
            .filter_map(|p| p.strip_prefix(".claude/hooks/"))
            .collect();
        assert_eq!(named, watched);
    }

    /// The desktop crate's link contract runs the `desktop-link` specs under vitest, and
    /// `boardCache.desktop-link.test.ts` imports `boardReader.ts`: that one file holds the change
    /// to `tauri-suites`. The tests and test double beside it reach no Tauri suite.
    #[test]
    fn the_front_end_change_runs_tauri_suites_for_the_file_a_desktop_link_spec_imports() {
        let pkgs = gate_map::Packages::load(&root()).unwrap();
        assert!(selected_jobs(&pkgs, &FRONT_END_CHANGE).contains(&"tauri-suites"));
        assert!(!selected_jobs(&pkgs, &FRONT_END_CHANGE[1..]).contains(&"tauri-suites"));
    }

    /// Lint keeps its workspace builds for any path one of them can see: Rust, a manifest, a
    /// lock, Cargo or toolchain configuration, the gate itself, an unknown path, and every file a
    /// workspace crate compiles in or its tests read.
    #[test]
    fn changed_lint_keeps_the_workspace_builds_wherever_one_can_see_the_change() {
        let pkgs = gate_map::Packages::load(&root()).unwrap();
        let builds: Vec<String> = steps(job("lint").unwrap(), &root())
            .into_iter()
            .filter(is_workspace_build)
            .map(|s| s.label)
            .collect();
        assert_eq!(builds.len(), 2);
        let in_workspace = |dir: &str| {
            pkgs.at(dir)
                .is_some_and(|i| pkgs.0[i].graph == gate_map::Graph::Workspace)
        };
        let mut paths: Vec<&str> = vec![
            "crates/hylla-bench/src/lib.rs",
            "crates/hylla-bench/build.rs",
            "Cargo.toml",
            "Cargo.lock",
            "app/src-tauri/Cargo.toml",
            "app/src-tauri/Cargo.lock",
            "app/src-tauri/build.rs",
            "app/src-tauri/src/lib.rs",
            "mobile/src-tauri/src/lib.rs",
            "xtask/src/ci_job.rs",
            ".cargo/config.toml",
            "rust-toolchain.toml",
            "clippy.toml",
            "no/rule/names/this.txt",
        ];
        let mut read = 0;
        for &(reader, file) in gate_map::READS {
            if in_workspace(reader) {
                paths.push(file);
                read += 1;
            }
        }
        let mut compiled = 0;
        for rule in gate_map::RULES {
            if let gate_map::Pat::File(file) = rule.pat
                && rule
                    .effects
                    .iter()
                    .any(|e| matches!(*e, gate_map::Effect::PackageAt(dir) if in_workspace(dir)))
            {
                paths.push(file);
                compiled += 1;
            }
        }
        // Not vacuous: the tables name workspace readers of front-end files today.
        assert!(
            read >= 5 && compiled >= 2,
            "{read} read, {compiled} compiled"
        );
        for path in paths {
            let labels = changed_lint_labels(&pkgs, &[path]);
            for b in &builds {
                assert!(labels.contains(b), "{path}: lint lost {b}");
            }
            // With a front-end path beside it, a path a build can see still keeps both.
            let labels = changed_lint_labels(&pkgs, &[FRONT_END_CHANGE[1], path]);
            for b in &builds {
                assert!(
                    labels.contains(b),
                    "{path} with a front-end test: lint lost {b}"
                );
            }
        }
    }

    /// Every file a Tauri crate compiles in, reads in its tests, or runs through its vitest
    /// contract project still selects `tauri-suites`.
    #[test]
    fn every_file_a_tauri_crate_reads_still_selects_tauri_suites() {
        let pkgs = gate_map::Packages::load(&root()).unwrap();
        let in_tauri = |dir: &str| {
            pkgs.at(dir)
                .is_some_and(|i| pkgs.0[i].graph != gate_map::Graph::Workspace)
        };
        let mut paths: BTreeSet<&str> = BTreeSet::new();
        for &(reader, file) in gate_map::READS {
            if in_tauri(reader) {
                paths.insert(file);
            }
        }
        for rule in gate_map::RULES {
            if let gate_map::Pat::File(file) = rule.pat
                && rule
                    .effects
                    .iter()
                    .any(|e| matches!(*e, gate_map::Effect::PackageAt(dir) if in_tauri(dir)))
            {
                paths.insert(file);
            }
        }
        paths.extend(pkgs.1.keys().map(String::as_str));
        // Not vacuous: the desktop's compiled-in vectors, a test read and a contract import.
        for want in [
            "app/src/lib/remote/rpc-vectors.json",
            "app/src/lib/appStore.ts",
            "app/src/lib/boardReader.ts",
        ] {
            assert!(paths.contains(want), "{want} not among {paths:#?}");
        }
        for path in paths {
            assert!(
                selected_jobs(&pkgs, &[path]).contains(&"tauri-suites"),
                "{path} no longer selects tauri-suites"
            );
        }
    }

    /// `run`'s selection modes; a job named after one would be unreachable.
    const MODES: [&str; 8] = [
        "all",
        "changed",
        LINT_NO_CLIPPY,
        LINT_NO_DOC,
        RUSTDOC_PACKAGES,
        "release-check",
        NIGHTLY,
        "list",
    ];

    fn test_labels(scope: Option<&str>) -> Vec<String> {
        sharded_test_labels(scope, None)
    }

    fn sharded_test_labels(scope: Option<&str>, shard: Option<(u32, u32)>) -> Vec<String> {
        let runs = shard.map_or(TestRuns::Whole, |(i, n)| TestRuns::Shard(i, n));
        test_steps(&root(), test_scope(scope), runs)
            .into_iter()
            .map(|s| s.label)
            .collect()
    }

    /// The test job's steps as `ci-job changed` runs them for mapped packages `scope`.
    fn changed_test_steps(scope: &str) -> Vec<Step> {
        test_job_steps(&root(), Some(scope), None, Some(gate_map::TEST_PARTITIONS))
    }

    /// `cargo nextest run` and `root`'s profile, as a step's label starts.
    fn nextest_run_label(root: &Path) -> String {
        ["cargo", "nextest", "run"]
            .iter()
            .chain(gate_checkout::nextest_profile(root))
            .copied()
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// How one cargo step reaches nextest: a run with its own arguments, a run inside llvm-cov,
    /// a build that runs nothing, or no nextest at all.
    #[derive(Debug, PartialEq)]
    enum NextestCall {
        Run { profile: Vec<String> },
        UnderLlvmCov { env: Option<String> },
        Build,
        None,
    }

    fn nextest_call(step: &Step) -> NextestCall {
        let Action::Cmd {
            program, args, env, ..
        } = &step.action
        else {
            return NextestCall::None;
        };
        if program.as_os_str() != "cargo" || !args.iter().any(|a| a == "nextest") {
            return NextestCall::None;
        }
        if args.iter().any(|a| a == "--no-run") {
            return NextestCall::Build;
        }
        match args.first().map(String::as_str) {
            Some("nextest") => {
                assert_eq!(args[1], "run", "{}", step.label);
                let profile = args
                    .iter()
                    .position(|a| a == "--profile")
                    .map(|at| args[at..at + 2].to_vec())
                    .unwrap_or_default();
                NextestCall::Run { profile }
            }
            Some("llvm-cov") => NextestCall::UnderLlvmCov {
                env: env
                    .iter()
                    .find(|(k, _)| *k == "NEXTEST_PROFILE")
                    .map(|(_, v)| (*v).to_owned()),
            },
            _ => panic!("a nextest call of an unknown shape: {}", step.label),
        }
    }

    /// Every step of every job that runs nextest takes the checkout's profile: `gate` in the
    /// gate's marked checkout, nothing (the capped `default`) in any other. A new call
    /// site that builds its own arguments fails here in the marked checkout.
    #[test]
    fn every_nextest_run_takes_the_checkouts_profile() {
        for gate in [true, false] {
            let checkout = gate_checkout::tests::checkout(gate);
            let (mut runs, mut covered) = (0, 0);
            // The real-app job's steps follow the caller's places; its unit tests and its proof
            // are checked below on places of the test's own.
            for job in JOBS.iter().filter(|j| j.name != REAL_APP) {
                for step in steps(job, checkout.path()) {
                    match nextest_call(&step) {
                        NextestCall::Run { profile } => {
                            runs += 1;
                            let want: Vec<String> = if gate {
                                vec!["--profile".to_owned(), "gate".to_owned()]
                            } else {
                                Vec::new()
                            };
                            assert_eq!(profile, want, "gate {gate}: {}", step.label);
                            assert!(
                                step.label.starts_with(&nextest_run_label(checkout.path())),
                                "the profile follows `run`: {}",
                                step.label
                            );
                        }
                        NextestCall::UnderLlvmCov { env } => {
                            covered += 1;
                            assert_eq!(
                                env,
                                gate.then(|| "gate".to_owned()),
                                "gate {gate}: {}",
                                step.label
                            );
                        }
                        NextestCall::Build | NextestCall::None => {}
                    }
                }
            }
            // `test` runs one, `timing` one, `tauri-suites` one per Tauri crate; `coverage`
            // runs one under llvm-cov.
            assert_eq!(runs, 2 + TAURI_MANIFESTS.len(), "gate {gate}");
            let places = real_app_test_places(checkout.path());
            let proof: Vec<NextestCall> = real_app_steps(checkout.path(), &places)
                .iter()
                .map(nextest_call)
                .filter(|c| matches!(c, NextestCall::Run { .. }))
                .collect();
            let want: Vec<String> = if gate {
                vec!["--profile".to_owned(), "gate".to_owned()]
            } else {
                Vec::new()
            };
            // The lib's unit tests and the app host's proof; the suites take `gate-flakes`'s own.
            assert_eq!(
                proof,
                [
                    NextestCall::Run {
                        profile: want.clone()
                    },
                    NextestCall::Run { profile: want }
                ],
                "gate {gate}"
            );
            assert_eq!(covered, 1, "gate {gate}");
        }
    }

    /// The gate's checkout runs every vitest project on every core through the environment;
    /// any other keeps the config's cap, whatever the shard. No run passes `--maxWorkers`: a
    /// project's own config outranks it. The real-programs run takes no worker count at all: its
    /// project runs on one worker.
    #[test]
    fn frontend_unit_takes_every_core_only_in_the_gate_checkout() {
        for gate in [true, false] {
            let checkout = gate_checkout::tests::checkout(gate);
            for shard in [None, Some((1, 2)), Some((2, 2))] {
                let mut runs = 0;
                for s in frontend_unit_steps(checkout.path(), shard, None) {
                    let Action::Cmd {
                        program, args, env, ..
                    } = &s.action
                    else {
                        continue;
                    };
                    if !program.ends_with("node_modules/.bin/vitest") {
                        continue;
                    }
                    runs += 1;
                    let workers = env
                        .iter()
                        .find(|(k, _)| *k == gate_checkout::VITEST_WORKERS_ENV)
                        .map(|(k, v)| (*k, v.as_str()));
                    let alone = env.iter().any(|(k, _)| *k == gate_map::REAL_PROGRAMS_ENV);
                    assert_eq!(
                        workers,
                        (gate && !alone).then_some((
                            gate_checkout::VITEST_WORKERS_ENV,
                            gate_checkout::VITEST_EVERY_CORE
                        )),
                        "gate {gate} {shard:?}: {}",
                        s.label
                    );
                    assert!(
                        !args.iter().any(|a| a.contains("maxWorkers")),
                        "gate {gate} {shard:?}: {}",
                        s.label
                    );
                }
                assert!(runs > 0, "gate {gate} {shard:?}");
            }
        }
    }

    /// In the gate's checkout the e2e job holds the gate's e2e mark while its steps run and
    /// drops it on pass and on failure alike; no other job writes one.
    #[test]
    fn only_the_e2e_job_holds_the_gate_e2e_mark_while_its_steps_run() {
        #[cfg(unix)]
        use std::os::unix::process::ExitStatusExt;
        #[cfg(windows)]
        use std::os::windows::process::ExitStatusExt;

        fn red(_: &Path) -> Result<()> {
            bail!("red")
        }
        let gate = gate_checkout::tests::checkout(true);
        let volume = tempfile::tempdir().unwrap();
        let build = volume.path().join("hylla-build-gate");
        let mark = volume.path().join(gate_checkout::E2E_RUNNING_FILE);
        for (name, fails) in [(E2E, false), (E2E, true), ("lint", false)] {
            let mut steps = vec![cmd(gate.path(), "observe", &[])];
            if fails {
                steps.push(task("red", red));
            }
            let mut seen = Vec::new();
            let mut status = |_: &mut Command| {
                seen.push(mark.is_file());
                Ok(std::process::ExitStatus::from_raw(0))
            };
            let mut output = |_: &mut Command| panic!("no output probe");
            let verdict = run_job_steps(
                gate.path(),
                name,
                Some(&build),
                None,
                &steps,
                &mut CommandRunner {
                    status: &mut status,
                    output: &mut output,
                },
                &mut Vec::new(),
                &mut Vec::new(),
            );
            assert_eq!(seen, [name == E2E], "{name} fails {fails}");
            assert_eq!(matches!(verdict, Verdict::Fail(_)), fails, "{name}");
            assert!(
                !mark.exists(),
                "{name} fails {fails}: the mark outlived the job"
            );
        }
    }

    /// In the gate's checkout an e2e mark that cannot be made fails the e2e job before its first
    /// step, and the verdict names the mark's path.
    #[test]
    fn an_e2e_mark_that_cannot_be_made_fails_the_job_before_any_step() {
        let gate = gate_checkout::tests::checkout(true);
        let volume = tempfile::tempdir().unwrap();
        let build = volume.path().join("missing").join("hylla-build-gate");
        let mark = volume
            .path()
            .join("missing")
            .join(gate_checkout::E2E_RUNNING_FILE);
        let steps = vec![cmd(gate.path(), "observe", &[])];
        let mut status = |_: &mut Command| panic!("no step runs without the mark");
        let mut output = |_: &mut Command| panic!("no output probe");
        let verdict = run_job_steps(
            gate.path(),
            E2E,
            Some(&build),
            None,
            &steps,
            &mut CommandRunner {
                status: &mut status,
                output: &mut output,
            },
            &mut Vec::new(),
            &mut Vec::new(),
        );
        let Verdict::Fail(text) = verdict else {
            panic!("the e2e job did not fail");
        };
        assert!(text.contains(&mark.display().to_string()), "{text}");
        assert!(text.contains("does not start"), "{text}");
        assert!(!volume.path().join("missing").exists());
    }

    /// The run service's marker decides whether the e2e job runs: one that is not the gate's
    /// mark fails the job before its first step and names both files; the mark itself lets the
    /// job run under it, and the mark goes with the job.
    #[test]
    fn the_declared_marker_decides_whether_the_e2e_job_runs() {
        #[cfg(unix)]
        use std::os::unix::process::ExitStatusExt;
        #[cfg(windows)]
        use std::os::windows::process::ExitStatusExt;

        let gate = gate_checkout::tests::checkout(true);
        let volume = tempfile::tempdir().unwrap();
        let build = volume.path().join("hylla-build-gate");
        let mark = volume.path().join(gate_checkout::E2E_RUNNING_FILE);
        let elsewhere = volume
            .path()
            .join("other")
            .join(gate_checkout::E2E_RUNNING_FILE);
        let steps = vec![cmd(gate.path(), "observe", &[])];
        for (declared, runs) in [(&elsewhere, false), (&mark, true)] {
            let mut seen = Vec::new();
            let mut status = |_: &mut Command| {
                seen.push(mark.is_file());
                Ok(std::process::ExitStatus::from_raw(0))
            };
            let mut output = |_: &mut Command| panic!("no output probe");
            let verdict = run_job_steps(
                gate.path(),
                E2E,
                Some(&build),
                Some(declared),
                &steps,
                &mut CommandRunner {
                    status: &mut status,
                    output: &mut output,
                },
                &mut Vec::new(),
                &mut Vec::new(),
            );
            if runs {
                assert!(matches!(verdict, Verdict::Pass), "{}", word(&verdict));
                assert_eq!(seen, [true], "the step ran under the mark");
            } else {
                let Verdict::Fail(text) = verdict else {
                    panic!("the e2e job ran under another marker");
                };
                assert!(text.contains(&mark.display().to_string()), "{text}");
                assert!(text.contains(&elsewhere.display().to_string()), "{text}");
                assert!(
                    text.contains(xtask::heavy_queue::operator_job::JOB_MARKER_ENV),
                    "{text}"
                );
                assert!(seen.is_empty(), "no step runs under another marker");
            }
            assert!(!mark.exists(), "the mark outlived the job");
        }
    }

    #[test]
    fn gate_e2e_children_take_the_checkout_target() {
        let gate = gate_checkout::tests::checkout(true);
        let root = gate.path();
        let config = root.join(".hylla/cargo-build.toml");
        let competing = root.join("sibling");
        let expected = root.join("configured");
        let inputs = || e2e_inputs(E2E, root, Some(competing.as_os_str()), None);
        for text in [None, Some("[build]\ntarget-dir = '  '")] {
            if let Some(text) = text {
                std::fs::write(&config, text).unwrap();
            }
            let (target, marker) = inputs();
            let verdict = run_job_steps(
                root,
                E2E,
                target.as_deref(),
                marker,
                &[cmd(root, "observe", &[])],
                &mut CommandRunner {
                    status: &mut |_| panic!("no child without a configured target"),
                    output: &mut |_| panic!("no output probe"),
                },
                &mut Vec::new(),
                &mut Vec::new(),
            );
            assert!(
                matches!(verdict, Verdict::Fail(text) if text.contains("cargo-build.toml") && text.contains("target-dir"))
            );
        }
        std::fs::write(config, "[build]\ntarget-dir = 'configured'").unwrap();
        let other_volume = tempfile::tempdir().unwrap();
        let other_target = other_volume.path().join("build");
        let configured_mark = root.join(gate_checkout::E2E_RUNNING_FILE);
        let other_mark = other_volume.path().join(gate_checkout::E2E_RUNNING_FILE);
        let (target, marker) = e2e_inputs(E2E, root, Some(other_target.as_os_str()), None);
        let mut observed = false;
        let verdict = run_job_steps(
            root,
            E2E,
            target.as_deref(),
            marker,
            &[cmd(root, "observe", &[])],
            &mut CommandRunner {
                status: &mut |_| {
                    assert!(configured_mark.is_file());
                    assert!(!other_mark.exists());
                    observed = true;
                    Ok(std::process::ExitStatus::default())
                },
                output: &mut |_| panic!("no output probe"),
            },
            &mut Vec::new(),
            &mut Vec::new(),
        );
        assert!(matches!(verdict, Verdict::Pass) && observed);
        assert!(!configured_mark.exists());
        let spec = "app/tests/e2e/zoom.spec.ts";
        std::fs::create_dir_all(root.join("app/tests/e2e")).unwrap();
        std::fs::write(root.join(spec), "").unwrap();
        let mapped = gate_map::E2eSpecs::Specs([spec.to_owned()].into());
        for mut steps in [
            e2e_steps(root, None, E2eScope::PullRequest),
            e2e_mapped_steps(root, None, &mapped).0,
        ] {
            steps.retain(|s| matches!(s.action, Action::Cmd { .. }));
            let mut configs = Vec::new();
            let mut status = |c: &mut Command| {
                assert_eq!(
                    c.get_envs()
                        .find(|(key, _)| *key == "CARGO_TARGET_DIR")
                        .and_then(|(_, value)| value),
                    Some(expected.as_os_str())
                );
                if Path::new(c.get_program()).ends_with("playwright") {
                    configs.push(c.get_args().nth(2).unwrap().to_string_lossy().into_owned());
                }
                Ok(std::process::ExitStatus::default())
            };
            let (target, marker) = inputs();
            let verdict = run_job_steps(
                root,
                E2E,
                target.as_deref(),
                marker,
                &steps,
                &mut CommandRunner {
                    status: &mut status,
                    output: &mut |_| panic!("no output probe"),
                },
                &mut Vec::new(),
                &mut Vec::new(),
            );
            assert!(matches!(verdict, Verdict::Pass));
            for config in [E2E_CONFIGS[0], E2E_SETUP_CONFIGS[0], E2E_SETUP_CONFIGS[1]] {
                assert!(configs.iter().any(|seen| seen == config), "{configs:?}");
            }
        }
    }

    /// The marker `run_jobs_reusing_with` read reaches the e2e job with its build folder; no
    /// other job gets either.
    #[test]
    fn only_the_e2e_job_gets_the_marker_and_the_build_folder() {
        let lane = gate_checkout::tests::checkout(false);
        let marker = lane.path().join(gate_checkout::E2E_RUNNING_FILE);
        let build = std::ffi::OsStr::new("/vol/hylla-build-gate");
        assert_eq!(
            e2e_inputs(E2E, lane.path(), Some(build), Some(marker.as_path())),
            (Some(PathBuf::from(build)), Some(marker.as_path()))
        );
        assert_eq!(
            e2e_inputs(E2E, lane.path(), Some(build), None),
            (Some(PathBuf::from(build)), None)
        );
        let other = JOBS.iter().find(|j| j.name != E2E).expect("another job");
        assert_eq!(
            e2e_inputs(other.name, lane.path(), Some(build), Some(marker.as_path())),
            (None, None)
        );
    }

    /// Outside the gate's checkout a marker the run service declared fails the e2e job before
    /// its first step, since no mark would hold admission shut; with none declared the job runs.
    #[test]
    fn a_declared_marker_outside_the_gate_fails_the_e2e_job_before_any_step() {
        #[cfg(unix)]
        use std::os::unix::process::ExitStatusExt;
        #[cfg(windows)]
        use std::os::windows::process::ExitStatusExt;

        let lane = gate_checkout::tests::checkout(false);
        let volume = tempfile::tempdir().unwrap();
        let build = volume.path().join("hylla-build-lane");
        let declared = volume.path().join(gate_checkout::E2E_RUNNING_FILE);
        let steps = vec![cmd(lane.path(), "observe", &[])];
        for (marker, runs) in [(Some(declared.as_path()), false), (None, true)] {
            let mut ran = 0;
            let mut status = |_: &mut Command| {
                ran += 1;
                Ok(std::process::ExitStatus::from_raw(0))
            };
            let mut output = |_: &mut Command| panic!("no output probe");
            let verdict = run_job_steps(
                lane.path(),
                E2E,
                Some(&build),
                marker,
                &steps,
                &mut CommandRunner {
                    status: &mut status,
                    output: &mut output,
                },
                &mut Vec::new(),
                &mut Vec::new(),
            );
            if runs {
                assert!(matches!(verdict, Verdict::Pass), "{}", word(&verdict));
                assert_eq!(ran, 1);
            } else {
                let Verdict::Fail(text) = verdict else {
                    panic!("the e2e job ran with no mark under a declared marker");
                };
                assert!(text.contains(&declared.display().to_string()), "{text}");
                assert!(text.contains("does not start"), "{text}");
                assert_eq!(ran, 0, "no step runs");
            }
            assert!(!declared.exists());
        }
    }

    /// Unset, and not split, the test job is the one unsharded run a local `ci-job test` makes,
    /// word for word.
    #[test]
    fn an_unset_test_shard_runs_the_whole_workspace_unsharded() {
        assert_eq!(shard_value(TEST_SHARD_ENV, None), Ok(None));
        assert_eq!(shard_value(TEST_SHARD_ENV, Some("  ")), Ok(None));
        assert_eq!(
            test_labels(None),
            [
                format!("cargo {}", TEST_BUILD.join(" ")),
                stand_ins::WORKSPACE_LABEL.to_owned(),
                format!(
                    "{} --locked --all-features --workspace --exclude \
                     hylla-foundation -E not group(=timing) --no-fail-fast",
                    nextest_run_label(&root())
                ),
                "foundation known-red ratchet".to_owned(),
                "tree leaks".to_owned(),
            ]
        );
        assert!(!test_labels(None).iter().any(|s| s.contains("--partition")));
        for unset in [None, Some(""), Some(" ")] {
            let l: Vec<String> = test_job_steps(&root(), None, unset, None)
                .into_iter()
                .map(|s| s.label)
                .collect();
            assert_eq!(l, test_labels(None), "{unset:?}");
        }
    }

    /// The ratchet compiles nothing twice: after the test job's workspace build it runs inside it,
    /// with every argument of that build that decides what is built and no package selection of
    /// its own; a test job that builds nothing before it builds the foundation alone.
    #[test]
    fn the_ratchet_reuses_the_test_build() {
        let ratchet = |steps: Vec<Step>| -> fn(&Path) -> Result<()> {
            let step = steps
                .into_iter()
                .find(|s| s.label == "foundation known-red ratchet")
                .expect("the ratchet runs");
            let Action::Task(f) = step.action else {
                panic!("the ratchet is a task");
            };
            f
        };
        let in_workspace = foundation_in_workspace as fn(&Path) -> Result<()>;
        let alone = foundation_locked as fn(&Path) -> Result<()>;
        for scope in ["--workspace", "mapeq hylla-foundation"] {
            let steps = changed_test_steps(scope);
            assert_eq!(steps[0].label, format!("cargo {}", TEST_BUILD.join(" ")));
            assert!(
                std::ptr::fn_addr_eq(ratchet(steps), in_workspace),
                "{scope}"
            );
        }
        assert!(std::ptr::fn_addr_eq(
            ratchet(test_steps(&root(), None, TestRuns::Whole)),
            in_workspace
        ));
        assert!(std::ptr::fn_addr_eq(
            ratchet(changed_test_steps("hylla-foundation")),
            alone
        ));
        let run = foundation::workspace_run_args(&[], &["--locked".to_owned()]);
        for arg in TEST_BUILD.iter().filter(|a| **a != "--no-run") {
            assert!(run.iter().any(|r| r == arg), "{arg} missing from {run:?}");
        }
        for selects in [
            "-p",
            "--package",
            "--exclude",
            "--features",
            "-F",
            "--no-default-features",
        ] {
            assert!(!run.iter().any(|r| r == selects), "{selects} in {run:?}");
        }
    }

    /// `ci-job changed` runs its test job as every partition of [`gate_map::TEST_PARTITIONS`], one
    /// nextest run each, so no run holds every test: one build first, then the run the unsplit
    /// job makes once per partition, then the ratchet and the leak check once. A whole-workspace
    /// scope and a narrowed one split alike, the narrowed one keeping its filter and its
    /// `--no-tests=warn`.
    #[test]
    fn the_changed_test_job_runs_every_partition_once_in_one_job() {
        let n = gate_map::TEST_PARTITIONS;
        assert!(n > 1, "one partition is the unsplit run");
        for (scope, filter) in [
            ("--workspace", None),
            (
                "mapeq hylla-search hylla-foundation",
                Some(
                    "-E (package(=mapeq) | package(=hylla-search)) & not group(=timing) \
                     --no-tests=warn",
                ),
            ),
        ] {
            let unsplit = test_labels(Some(scope));
            let run = unsplit
                .iter()
                .find(|s| s.starts_with("cargo nextest run") && !s.ends_with("--no-run"))
                .expect("the unsplit job runs nextest")
                .clone();
            if let Some(filter) = filter {
                assert!(run.contains(filter), "{run}");
            }
            let steps = changed_test_steps(scope);
            let l: Vec<&str> = steps.iter().map(|s| s.label.as_str()).collect();
            let mut want = vec![
                format!("cargo {}", TEST_BUILD.join(" ")),
                stand_ins::WORKSPACE_LABEL.to_owned(),
            ];
            want.extend((1..=n).map(|i| format!("{run} --partition hash:{i}/{n}")));
            want.push("foundation known-red ratchet".to_owned());
            want.push("tree leaks".to_owned());
            assert_eq!(l, want, "{scope}");
            // A red partition stops nothing after it; a red build stops the job.
            for s in &steps {
                assert_eq!(
                    s.independent,
                    s.label.contains("--partition"),
                    "{scope}: {}",
                    s.label
                );
            }
        }
        // The foundation alone has no nextest run to split.
        let l: Vec<String> = changed_test_steps("hylla-foundation")
            .into_iter()
            .map(|s| s.label)
            .collect();
        assert_eq!(l, ["foundation known-red ratchet", "tree leaks"]);
        // A hosted shard's one partition stops its job when it fails, as an unsplit run does.
        for runs in [TestRuns::Whole, TestRuns::Shard(2, TEST_SHARDS)] {
            assert!(
                test_steps(&root(), None, runs)
                    .iter()
                    .all(|s| !s.independent),
                "{runs:?}"
            );
        }
        // A shard value outranks the split: the job runs that one partition, word for word.
        let shard: Vec<String> = test_job_steps(&root(), None, Some("2/3"), Some(n))
            .into_iter()
            .map(|s| s.label)
            .collect();
        assert_eq!(shard, sharded_test_labels(None, Some((2, 3))));
    }

    /// A failed partition never stops the partitions after it, so one run names every red one.
    #[test]
    fn a_failed_test_partition_does_not_stop_the_later_partitions() {
        let n = gate_map::TEST_PARTITIONS;
        assert!(n > 1, "a partition follows the red one");
        fn red(_: &Path) -> Result<()> {
            bail!("red")
        }
        fn green(_: &Path) -> Result<()> {
            Ok(())
        }
        let first = format!("--partition hash:1/{n}");
        let steps: Vec<Step> = changed_test_steps("--workspace")
            .into_iter()
            .map(|s| Step {
                action: Action::Task(if s.label.ends_with(&first) {
                    red
                } else {
                    green
                }),
                ..s
            })
            .collect();
        let mut took = Vec::new();
        let e = run_steps_with(
            &root(),
            TEST,
            &steps,
            None,
            &mut CommandRunner {
                status: &mut Command::status,
                output: &mut Command::output,
            },
            &mut took,
            &mut Vec::new(),
        )
        .unwrap_err()
        .to_string();
        assert!(e.starts_with("1 step(s) failed: "), "{e}");
        assert!(e.ends_with(&first), "{e}");
        assert_eq!(took.len(), steps.len(), "every step ran");
    }

    /// Each shard builds the whole workspace, then runs its own hashed partition of the run the
    /// unsharded job makes; the foundation ratchet runs once, on the first shard. Together the
    /// shards are the unsharded job, for the whole workspace and for a narrowed scope.
    #[test]
    fn the_test_shards_together_run_every_test_once() {
        assert_eq!(TEST_SHARDS, 3);
        let n = TEST_SHARDS;
        for scope in [None, Some("mapeq hylla-search hylla-foundation")] {
            let unsharded = test_labels(scope);
            let run = unsharded
                .iter()
                .find(|s| s.starts_with("cargo nextest run") && !s.ends_with("--no-run"))
                .expect("the unsharded job runs nextest")
                .clone();
            let mut ratchets = 0;
            for i in 1..=n {
                let l = sharded_test_labels(scope, Some((i, n)));
                assert_eq!(l[0], format!("cargo {}", TEST_BUILD.join(" ")), "{l:?}");
                let want = format!("{run} --partition hash:{i}/{n}");
                assert_eq!(
                    l.iter()
                        .filter(|s| s.contains("--partition"))
                        .collect::<Vec<_>>(),
                    [&want],
                    "shard {i}: {l:?}"
                );
                assert!(!l.contains(&run), "shard {i} runs the whole set: {l:?}");
                let ratchet = l.iter().any(|s| s == "foundation known-red ratchet");
                assert_eq!(ratchet, i == 1, "shard {i}: {l:?}");
                ratchets += usize::from(ratchet);
                assert_eq!(l.last().map(String::as_str), Some("tree leaks"), "{l:?}");
                // Beside the partition, a shard runs exactly the unsharded job's steps.
                let rest: Vec<&String> = l
                    .iter()
                    .filter(|s| !s.contains("--partition") && *s != "foundation known-red ratchet")
                    .collect();
                let want_rest: Vec<&String> = unsharded
                    .iter()
                    .filter(|s| **s != run && *s != "foundation known-red ratchet")
                    .collect();
                assert_eq!(rest, want_rest, "shard {i}");
            }
            assert_eq!(ratchets, 1, "{scope:?}");
        }
        // The foundation alone has no nextest run to partition: its ratchet is on shard 1 only.
        assert_eq!(
            sharded_test_labels(Some("hylla-foundation"), Some((1, n))),
            ["foundation known-red ratchet", "tree leaks"]
        );
        assert_eq!(
            sharded_test_labels(Some("hylla-foundation"), Some((2, n))),
            ["tree leaks"]
        );
    }

    /// A malformed shard value fails the job naming it, never runs the whole set on every shard,
    /// and the job then runs only the refusal.
    #[test]
    fn a_malformed_test_shard_is_refused() {
        assert_eq!(shard_value(TEST_SHARD_ENV, Some(" 3/3 ")), Ok(Some((3, 3))));
        for bad in ["0/3", "4/3", "3", "/3", "a/3", "1/b", "-1/3", "1/3/3"] {
            let e = shard_value(TEST_SHARD_ENV, Some(bad)).unwrap_err();
            assert!(e.starts_with(TEST_SHARD_ENV), "{bad}: {e}");
            assert!(e.contains(&format!("{bad:?}")), "{bad}: {e}");
            let s = test_job_steps(&root(), None, Some(bad), None);
            assert_eq!(s.len(), 1, "{bad}: the job runs only the refusal");
            assert!(
                matches!(s[0].action, Action::Task(f) if std::ptr::fn_addr_eq(
                    f,
                    test_shard_refused as fn(&Path) -> Result<()>
                )),
                "{bad}"
            );
        }
        // The refusal step fails whatever the variable now holds, naming it.
        let e = test_shard_refused(&root()).unwrap_err().to_string();
        assert!(e.contains(TEST_SHARD_ENV), "{e}");
        // A well-formed value runs the tests, the refusal nowhere.
        let good: Vec<String> = test_job_steps(&root(), None, Some("2/3"), None)
            .into_iter()
            .map(|s| s.label)
            .collect();
        assert_eq!(good, sharded_test_labels(None, Some((2, 3))));
    }

    /// The selection narrows the hosted test job to its packages; no selection, an empty one or
    /// `--workspace` runs the whole workspace, so a lost output never narrows a run.
    #[test]
    fn the_test_job_runs_the_selected_packages_or_the_whole_workspace() {
        for whole in [None, Some(""), Some("  "), Some("--workspace")] {
            let l = test_labels(whole);
            assert!(
                l.iter()
                    .any(|s| s.contains("--workspace --exclude hylla-foundation")),
                "{whole:?}: {l:?}"
            );
            assert!(
                l.iter().any(|s| s == "foundation known-red ratchet"),
                "{l:?}"
            );
        }
        let l = test_labels(Some("mapeq hylla-search"));
        assert_eq!(
            l,
            [
                format!("cargo {}", TEST_BUILD.join(" ")),
                stand_ins::WORKSPACE_LABEL.to_owned(),
                format!(
                    "{} --locked --all-features --workspace \
                     -E (package(=mapeq) | package(=hylla-search)) & not group(=timing) \
                     --no-tests=warn --no-fail-fast",
                    nextest_run_label(&root())
                ),
                "tree leaks".to_owned(),
            ],
            "{l:?}"
        );
        assert!(!l.iter().any(|s| s.contains(" -p ")), "{l:?}");
        assert!(!l.iter().any(|s| s.contains("--exclude")), "{l:?}");
        // The foundation named beside another package stays out of the filter and runs its
        // ratchet.
        let l = test_labels(Some("mapeq hylla-foundation"));
        assert!(
            l.iter().any(|s| s.ends_with(
                "-E (package(=mapeq)) & not group(=timing) --no-tests=warn --no-fail-fast"
            )),
            "{l:?}"
        );
        assert!(
            l.iter().any(|s| s == "foundation known-red ratchet"),
            "{l:?}"
        );
        // The foundation alone runs its ratchet and no nextest.
        let l = test_labels(Some("hylla-foundation"));
        assert_eq!(l, ["foundation known-red ratchet", "tree leaks"]);
    }

    /// The cache-warm job builds exactly what the test job builds over the whole workspace and
    /// runs nothing, so a merge into main warms the artifacts a pull request reuses.
    #[test]
    fn the_cache_warm_job_builds_the_test_jobs_artifacts_and_runs_nothing() {
        let warm = labels(CACHE_WARM);
        assert_eq!(warm.len(), 3 + E2E_BINARY_BUILDS.len(), "{warm:?}");
        for (label, args) in warm[3..].iter().zip(E2E_BINARY_BUILDS) {
            assert_eq!(*label, format!("cargo {}", args.join(" ")), "{warm:?}");
        }
        assert!(warm[0].ends_with("--no-run"), "{warm:?}");
        assert!(test_labels(None).contains(&warm[0]), "{warm:?}");
        // The ratchet's build when the test job builds nothing before it: its package and
        // features resolve another feature set than the workspace build, so only a build with its
        // own arguments warms its units.
        assert_eq!(
            warm[1], "cargo nextest run -p hylla-foundation --all-features --locked --no-run",
            "{warm:?}"
        );
        let run = foundation::run_args(&[], &["--locked".to_owned()]);
        assert!(
            run.starts_with(&foundation::BUILD_ARGS.map(str::to_owned)),
            "{run:?}"
        );
        let built: Vec<&str> = warm[1]["cargo ".len()..].split(' ').collect();
        assert_eq!(built.last(), Some(&"--no-run"), "{warm:?}");
        assert!(
            built[..built.len() - 1]
                .iter()
                .all(|a| run.iter().any(|r| r == a)),
            "the warm builds an argument the ratchet's run does not pass: {built:?} vs {run:?}"
        );
        assert_eq!(
            test_labels(Some(foundation::PACKAGE)),
            ["foundation known-red ratchet", "tree leaks"],
            "the ratchet the warm builds for still runs alone in the test job"
        );
        // The `changes` job's build: what the `cargo xtask` alias compiles, and no run.
        assert_eq!(warm[2], "cargo build --locked --package xtask", "{warm:?}");
        let alias = std::fs::read_to_string(root().join(".cargo/config.toml")).unwrap();
        assert!(
            alias.contains("xtask = \"run --quiet --package xtask --\""),
            "the alias moved; the warm build must build what it runs"
        );
        assert!(!per_push_jobs().iter().any(|j| j.name == CACHE_WARM));
    }

    /// The real tree's e2e job agrees with `pnpm test:e2e` and the Playwright config's builds, and
    /// `ci-job lint` asks this on every change that is not prose.
    #[test]
    fn the_e2e_job_and_the_warm_build_agree_with_the_app() {
        assert_eq!(e2e_parity_problems(&root()), Vec::<String>::new());
        let lint = steps(job("lint").unwrap(), &root());
        assert!(
            lint.iter()
                .any(|step| matches!(step.action, Action::Task(check)
            if std::ptr::fn_addr_eq(check, e2e_parity as fn(&Path) -> Result<()>)))
        );
        e2e_parity(&root()).unwrap();
    }

    /// The warm job's e2e builds are the ones the Playwright config runs: a binary added to
    /// `PINNED_BINARIES`, or an argument changed, is a build the warm cache no longer covers.
    #[test]
    fn a_pinned_binary_the_warm_job_does_not_build_is_red() {
        let src = std::fs::read_to_string(root().join("app/tests/e2e-bins.ts")).unwrap();
        assert_eq!(e2e_bins_problems(&src), Vec::<String>::new());
        let changed = src.replacen("\"kanban_demo\"]", "\"kanban_demo\", \"--release\"]", 1);
        assert_ne!(changed, src, "the mutation must apply");
        let p = e2e_bins_problems(&changed);
        assert!(p.iter().any(|m| m.contains("--release")), "{p:?}");
        let added = src.replacen("  HYLLA_CLI,\n];", "  HYLLA_CLI,\n  OTHER,\n];", 1);
        assert_ne!(added, src, "the mutation must apply");
        let p = e2e_bins_problems(&added);
        assert!(p.iter().any(|m| m.contains("PINNED_BINARIES")), "{p:?}");
        assert!(!e2e_bins_problems("nothing here").is_empty());
        let read = ts_build_args("a: { buildArgs: [\n \"build\",\n \"-p\", \"x\",\n ] }");
        assert_eq!(read, [["build", "-p", "x"]]);
    }

    /// The desktop app's release build unwinds on panic, so the session daemon it bundles outlives
    /// a panic in one of its pieces. Its programs refuse to compile when panics abort, but no gate
    /// job builds the app in release, so this test reads the manifest. It checks every profile
    /// there, so a custom profile that inherits `release` is held too. It runs in the `test` job,
    /// which a change to that manifest selects.
    #[test]
    fn the_desktop_release_build_unwinds_on_panic() {
        let path = root().join("app/src-tauri/Cargo.toml");
        let src = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            aborting_profiles(&src),
            Vec::<String>::new(),
            "{}: these profiles set `panic = \"abort\"`, which ends the session daemon and \
             every terminal at the first panic",
            path.display()
        );
        let base = "[profile.release]\nstrip = true\n";
        for (set, want) in [
            ("panic = 'abort'\n", vec!["release"]),
            ("panic   =\t\"abort\"\n", vec!["release"]),
            ("# panic = \"abort\"\n", vec![]),
            ("panic = \"unwind\"\n", vec![]),
        ] {
            assert_eq!(aborting_profiles(&format!("{base}{set}")), want, "{set:?}");
        }
        let custom = "[profile.dist]\ninherits = \"release\"\npanic = \"abort\"\n";
        assert_eq!(aborting_profiles(custom), ["dist"]);
    }

    /// The names of the profiles in the manifest `src` that set `panic = "abort"`.
    fn aborting_profiles(src: &str) -> Vec<String> {
        let doc: toml::Table = src.parse().expect("the manifest parses");
        let Some(profiles) = doc.get("profile").and_then(toml::Value::as_table) else {
            return Vec::new();
        };
        profiles
            .iter()
            .filter(|(_, p)| p.get("panic").and_then(toml::Value::as_str) == Some("abort"))
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// The full e2e job runs every config whole, every project,
    /// with nothing narrowing the matrix, and one red run cannot hide another run.
    #[test]
    fn the_e2e_job_runs_the_whole_matrix_of_every_config() {
        let s = e2e_steps(&root(), None, E2eScope::Full);
        let labels: Vec<&str> = s.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(labels.len(), E2E_CONFIGS.len() + 2, "{labels:?}");
        assert!(
            labels[0].ends_with("node_modules/.bin/tsc --noEmit -p tsconfig.e2e.json"),
            "{labels:?}"
        );
        for config in E2E_CONFIGS {
            let step = s
                .iter()
                .find(|s| {
                    s.label.ends_with(&format!(
                        "playwright test -c {config} --fail-on-flaky-tests"
                    ))
                })
                .unwrap_or_else(|| panic!("no run of {config} that fails on a flake: {labels:?}"));
            assert!(step.independent, "{config} stops the job when it fails");
        }
        for l in &labels {
            for narrowing in ["--project", "--grep", "--shard", "--last-failed", "--only"] {
                assert!(!l.contains(narrowing), "{l} narrows the matrix");
            }
        }
        // Every config exists, and the main one still runs every viewport project.
        for config in E2E_CONFIGS {
            assert!(root().join("app").join(config).is_file(), "{config}");
        }
    }

    #[test]
    fn warm_entry_configs_discover_their_own_probes_without_browser_filters() {
        for config in E2E_SETUP_CONFIGS {
            let path = root().join("app").join(config);
            let source = std::fs::read_to_string(&path).unwrap();
            let name = path.file_name().unwrap().to_str().unwrap();
            let stem = name.strip_suffix(".config.ts").unwrap();
            let dir = path.parent().unwrap();
            assert!(source.contains("testDir: \".\""), "{config}");
            assert!(
                source.contains(&format!("testMatch: \"{stem}.probe.ts\"")),
                "{config}"
            );
            assert!(
                source.contains(&format!("globalSetup: \"./{stem}.setup.ts\"")),
                "{config}"
            );
            assert!(dir.join(format!("{stem}.probe.ts")).is_file());
            assert!(dir.join(format!("{stem}.setup.ts")).is_file());
            for scope in [E2eScope::PullRequest, E2eScope::Full] {
                let steps = e2e_steps(&root(), None, scope);
                let runs: Vec<_> = steps
                    .iter()
                    .filter(|step| step.label.contains(config))
                    .collect();
                assert_eq!(runs.len(), 1, "{scope:?}: {config}");
                let Action::Cmd { args, .. } = &runs[0].action else {
                    panic!("{config} is not a command");
                };
                assert_eq!(args, &["test", "-c", config, E2E_FAIL_ON_FLAKY]);
            }
        }
    }

    /// A hosted shard of the full matrix runs `gate-flakes e2e` with its shard, which runs that
    /// part of each browser config under the load-flake rule; one shard of one runs whole, with no
    /// `--shard`. Nothing narrows the matrix. A malformed shard value is refused, never read as
    /// "run everything".
    #[test]
    fn an_e2e_shard_runs_its_part_of_every_config_and_nothing_narrower() {
        let checkout = tempfile::tempdir().unwrap();
        let tmp = checkout.path();
        let places = real_app_test_places(tmp);
        let keep = format!("--keep-in {}", tmp.join("volume").display());
        for shard in (1..=E2E_FULL_SHARDS)
            .map(|i| Some((i, E2E_FULL_SHARDS)))
            .chain([None, Some((1, 1))])
        {
            let s = e2e_full_steps(tmp, shard, &places);
            let labels: Vec<&str> = s.iter().map(|s| s.label.as_str()).collect();
            let judged: Vec<&Step> = s
                .iter()
                .filter(|s| s.label.contains(" gate-flakes e2e --run "))
                .collect();
            assert_eq!(judged.len(), 1, "{shard:?}: {labels:?}");
            let want = match shard {
                Some((i, n)) if n > 1 => format!("{keep} --shard {i}/{n}"),
                _ => keep.clone(),
            };
            assert!(judged[0].label.ends_with(&want), "{}", judged[0].label);
            assert!(judged[0].independent, "{shard:?}: the suite stops the job");
            for l in &labels {
                for narrowing in ["--project", "--grep", "--last-failed", "--only"] {
                    assert!(!l.contains(narrowing), "{l} narrows the matrix");
                }
                assert!(l.matches("--shard").count() <= 1, "{l}");
            }
            assert!(
                labels
                    .iter()
                    .any(|l| l.contains(" gate-flakes note --run ")),
                "{labels:?}"
            );
            assert_eq!(labels.last(), Some(&"tree leaks"));
        }
        // A gate round's own ledger: the job writes into it and leaves the note to the round.
        let round = RealAppPlaces {
            flakes: Some(tmp.join("round-flakes")),
            target: None,
            ..places.clone()
        };
        let l: Vec<String> = e2e_full_steps(tmp, None, &round)
            .into_iter()
            .map(|s| s.label)
            .collect();
        assert!(
            l.iter()
                .any(|l| l.contains(&format!("--run {} ", tmp.join("round-flakes").display()))),
            "{l:?}"
        );
        assert!(!l.iter().any(|l| l.contains(" gate-flakes note ")), "{l:?}");
        // No scratch root, or no ledger and no build folder: the refusal runs, and nothing after it.
        for bad in [
            RealAppPlaces {
                scratch: None,
                ..places.clone()
            },
            RealAppPlaces {
                target: None,
                ..places
            },
        ] {
            let s = e2e_full_steps(tmp, None, &bad);
            assert_eq!(s.len(), 2, "{bad:?}");
            assert!(
                !s[0].independent,
                "{bad:?}: the refusal lets a step run after it"
            );
            assert!(
                matches!(s[0].action, Action::Task(f) if std::ptr::fn_addr_eq(
                    f,
                    e2e_full_refused as fn(&Path) -> Result<()>
                )),
                "{bad:?}"
            );
        }
        let error = e2e_shard_refused(&root()).unwrap_err().to_string();
        assert!(error.contains(E2E_SHARD_ENV), "{error}");
        assert_eq!(e2e_shard(None), Ok(None));
        assert_eq!(e2e_shard(Some("")), Ok(None));
        assert_eq!(e2e_shard(Some(" 2/4 ")), Ok(Some((2, 4))));
        for bad in ["0/4", "5/4", "4", "a/4", "1/b", "1/0", "-1/4", "1/4/2"] {
            assert!(e2e_shard(Some(bad)).is_err(), "{bad} was accepted");
        }
    }

    /// A lost config status would let the local gate pass a failed browser run.
    #[test]
    fn the_e2e_script_returns_failure_for_each_failed_config() {
        let text = std::fs::read_to_string(root().join("app/package.json")).unwrap();
        let pkg: serde_json::Value = serde_json::from_str(&text).unwrap();
        let script = pkg["scripts"]["test:e2e"].as_str().unwrap();
        for failed in 0..=E2E_CONFIGS.len() {
            let probe = format!(
                "calls=0; tsc() {{ return 0; }}; playwright() {{ calls=$((calls + 1)); test \"$calls\" -ne {failed}; }}; {script}; result=$?; test \"$calls\" -eq {} || exit 99; exit \"$result\"",
                E2E_CONFIGS.len()
            );
            let status = std::process::Command::new("sh")
                .args(["-c", &probe])
                .status()
                .expect("run the package script's exit logic");
            assert_ne!(status.code(), Some(99), "not every config ran: {failed}");
            assert_eq!(status.success(), failed == 0, "failed config {failed}");
        }
    }

    #[test]
    fn every_e2e_config_failure_is_reported_after_the_remaining_configs_run() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static RAN: AtomicUsize = AtomicUsize::new(0);
        fn counted(_: &Path) -> Result<()> {
            RAN.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        fn red(_: &Path) -> Result<()> {
            RAN.fetch_add(1, Ordering::SeqCst);
            bail!("config failed")
        }

        for scope in [E2eScope::PullRequest, E2eScope::Full] {
            let count = e2e_steps(&root(), None, scope).len() - 2;
            for failed in 0..count {
                let mut steps = e2e_steps(&root(), None, scope);
                steps.remove(0);
                steps.pop();
                for (index, step) in steps.iter_mut().enumerate() {
                    step.action = Action::Task(if index == failed { red } else { counted });
                }
                RAN.store(0, Ordering::SeqCst);
                let error = run_steps(&root(), &steps).unwrap_err();
                assert_eq!(RAN.load(Ordering::SeqCst), count, "{scope:?}/{failed}");
                assert!(format!("{error:#}").contains(&steps[failed].label));
            }
        }
    }

    /// The full e2e job is `pnpm test:e2e` run by xtask, so the two must name
    /// the same configs in the same order, with nothing narrowing the script's runs either: a
    /// config added to the script and not to [`E2E_CONFIGS`] would run locally and never on CI.
    #[test]
    fn the_e2e_job_runs_exactly_the_configs_pnpm_test_e2e_runs() {
        let text = std::fs::read_to_string(root().join("app/package.json")).unwrap();
        let pkg: serde_json::Value = serde_json::from_str(&text).unwrap();
        let script = pkg["scripts"]["test:e2e"]
            .as_str()
            .expect("app/package.json has a test:e2e script")
            .to_owned();
        let s = e2e_steps(&root(), None, E2eScope::Full);
        assert_eq!(e2e_script_problems(&script, &s), Vec::<String>::new());
        // Each drift is named: a config the job lacks, a reordering, a narrowed run, another
        // type-check.
        for (from, to, want) in [
            (
                "playwright test -c playwright.stale.config.ts;",
                "",
                "playwright.stale.config.ts",
            ),
            (
                "playwright test -c playwright.quiet.config.ts",
                "playwright test -c playwright.quiet.config.ts; playwright test -c x.config.ts",
                "x.config.ts",
            ),
            (
                "{ playwright test;",
                "{ playwright test --project=desktop;",
                "--project=desktop",
            ),
            (
                "tsconfig.e2e.json",
                "tsconfig.other.json",
                "tsconfig.other.json",
            ),
        ] {
            let mutated = script.replacen(from, to, 1);
            assert_ne!(mutated, script, "{from}: the mutation must apply");
            let p = e2e_script_problems(&mutated, &s);
            assert!(p.iter().any(|m| m.contains(want)), "{from}: {p:?}");
        }
        for config in E2E_SETUP_CONFIGS {
            let call = format!("playwright test -c {config};");
            let missing = script.replacen(&call, "", 1);
            assert_ne!(missing, script, "{config}: removal must apply");
            assert!(
                e2e_script_problems(&missing, &s)
                    .iter()
                    .any(|p| p.contains(config)),
                "missing setup config {config} was accepted"
            );
        }
        // The reader itself: a third config, a reordering, a default config and a narrowed run
        // each read as what they are.
        let read = |s: &str| e2e_script_plan(s).unwrap().1;
        let third = format!("{script}; playwright test -c playwright.extra.config.ts --project=x");
        assert_eq!(
            read(&third).last().unwrap(),
            &(
                "playwright.extra.config.ts".to_owned(),
                vec!["--project=x".to_owned()]
            )
        );
        assert_eq!(read(&third).len(), E2E_CONFIGS.len() + 1);
        let swapped = "tsc -p e && { playwright test -c b.ts; playwright test; }";
        let order: Vec<String> = read(swapped).into_iter().map(|(c, _)| c).collect();
        assert_eq!(order, ["b.ts", "playwright.config.ts"]);
        assert!(e2e_script_plan("tsc -p e && npx playwright test").is_err());
        assert!(e2e_script_plan("tsc -p e").is_err());
    }

    /// The other projects of app/playwright.config.ts, none of which a pull request may run.
    const NOT_ON_A_PULL_REQUEST: [&str; 5] = [
        "mobile-375x667",
        "tablet-768x1024",
        "desktop-1280x800",
        "webkit-375x667",
        "webkit-768x1024",
    ];

    /// A pull request narrows the browser run, never the setup probes. Unsharded setup runs keep
    /// Playwright's empty-discovery refusal armed. Quiet and stale stay in the full matrix.
    #[test]
    fn a_pull_request_runs_only_webkit_1280x800() {
        assert_eq!(E2E_SHARDS, 1, "a pull request's e2e run is one shard");
        let want = "playwright test -c playwright.config.ts --fail-on-flaky-tests \
                    --project=webkit-1280x800";
        for shard in [None, Some((1, E2E_SHARDS))] {
            let s = e2e_steps(&root(), shard, E2eScope::PullRequest);
            let labels: Vec<&str> = s.iter().map(|s| s.label.as_str()).collect();
            assert_eq!(labels.len(), 5, "{shard:?}: {labels:?}");
            assert!(
                labels[0].ends_with("tsc --noEmit -p tsconfig.e2e.json"),
                "{labels:?}"
            );
            assert!(labels[1].ends_with(want), "{shard:?}: {labels:?}");
            for (index, config) in E2E_SETUP_CONFIGS.iter().enumerate() {
                assert!(labels[index + 2].ends_with(&format!(
                    "playwright test -c {config} --fail-on-flaky-tests"
                )));
                assert!(s[index + 2].independent);
            }
            assert_eq!(labels[4], "tree leaks");
            for l in &labels {
                for config in &E2E_CONFIGS[1..3] {
                    assert!(!l.contains(config), "{l} runs {config}");
                }
                assert!(
                    !l.contains('*'),
                    "{l}: a wildcard runs whatever names match it"
                );
                for other in NOT_ON_A_PULL_REQUEST {
                    assert!(!l.contains(other), "{l} runs {other}");
                }
                for narrowing in ["--grep", "--shard", "--last-failed", "--only"] {
                    assert!(!l.contains(narrowing), "{l}");
                }
            }
        }
        // `ci-job e2e` itself, with no shard variable, is the pull request's run.
        let unsharded: Vec<String> = e2e_steps(&root(), None, E2eScope::PullRequest)
            .into_iter()
            .map(|s| s.label)
            .collect();
        assert_eq!(labels(E2E), unsharded);
    }

    /// The pull request's project name is read against app/playwright.config.ts: a WebKit project
    /// of that size must exist under the `webkit-` template, with WebKit's device, and no Chromium
    /// project may carry the name. Each mutation below is red, and red through the lint's parity
    /// check, not only through this function.
    #[test]
    fn the_pull_request_project_is_held_to_the_playwright_config() {
        let src = std::fs::read_to_string(root().join("app/playwright.config.ts")).unwrap();
        assert_eq!(e2e_project_problems(&src), Vec::<String>::new());
        for (from, to) in [
            (
                "name: `webkit-${width}x${height}`",
                "name: `safari-${width}x${height}`",
            ),
            ("[1280, 800],", "[1280, 720],"),
            (
                "{ name: \"desktop-1280x800\"",
                "{ name: \"webkit-1280x800\"",
            ),
            ("devices[\"Desktop Safari\"]", "devices[\"Desktop Chrome\"]"),
        ] {
            let mutated = src.replacen(from, to, 1);
            assert_ne!(mutated, src, "{from}: the mutation must apply");
            assert!(
                !e2e_project_problems(&mutated).is_empty(),
                "{from} -> {to} passed"
            );
            let d = tempfile::tempdir().unwrap();
            for f in ["app/package.json", "app/tests/e2e-bins.ts"] {
                let to = d.path().join(f);
                std::fs::create_dir_all(to.parent().unwrap()).unwrap();
                std::fs::copy(root().join(f), to).unwrap();
            }
            std::fs::write(d.path().join("app/playwright.config.ts"), &mutated).unwrap();
            let p = e2e_parity_problems(d.path());
            assert!(
                p.iter().any(|m| m.contains(E2E_PR_PROJECT)),
                "{from}: {p:?}"
            );
        }
        assert!(!e2e_project_problems("").is_empty());
    }

    const LEDGER: &str = gate_map::E2E_LEDGER_SPEC;
    const PR_MAIN: &str = "playwright test -c playwright.config.ts --fail-on-flaky-tests \
                           --project=webkit-1280x800";
    const LEDGER_FILTER: &str = r"/tests/e2e/settled-summary\.spec\.ts$";
    const ZOOM_FILTER: &str = r"/tests/e2e/zoom\.spec\.ts$";

    /// The narrowed main line: the pull request's, on both desktop projects, with `filters`.
    fn narrow_main(filters: &[&str]) -> String {
        let filters = filters.join(" ");
        format!("{PR_MAIN} --project=desktop-1280x800 {filters}")
    }

    fn narrowed(paths: &[&str]) -> (Vec<String>, Vec<String>) {
        let specs = gate_map::E2eSpecs::Specs(paths.iter().map(|p| (*p).to_owned()).collect());
        let (steps, notes) = e2e_mapped_steps(&root(), None, &specs);
        let labels = steps.into_iter().map(|s| s.label).collect();
        (labels, notes)
    }

    /// The warm-entry setup probes guard setup, not a spec, so a narrowed run keeps them whole.
    fn assert_setup_whole(labels: &[String]) {
        let n = labels.len();
        assert_eq!(labels[n - 1], "tree leaks", "{labels:?}");
        for (i, config) in E2E_SETUP_CONFIGS.iter().enumerate() {
            let want = format!("playwright test -c {config} --fail-on-flaky-tests");
            assert!(labels[n - 3 + i].ends_with(&want), "{labels:?}");
        }
        assert!(
            labels[0].ends_with("tsc --noEmit -p tsconfig.e2e.json"),
            "{labels:?}"
        );
    }

    /// Each desktop project keeps only the listed files its own `testMatch` admits, so the ledger
    /// spec, which no WebKit project matches, still runs on the Chromium one.
    #[test]
    fn a_narrowed_pull_request_runs_the_listed_specs_on_both_desktop_projects() {
        assert_eq!(e2e_file_filter("tests/e2e/zoom.spec.ts"), ZOOM_FILTER);
        let (labels, notes) = narrowed(&["app/tests/e2e/zoom.spec.ts", LEDGER]);
        assert_eq!(labels.len(), 5, "{labels:?}");
        assert!(
            labels[1].ends_with(&narrow_main(&[LEDGER_FILTER, ZOOM_FILTER])),
            "{labels:?}"
        );
        assert!(labels[1].contains(LEDGER_FILTER), "{labels:?}");
        assert_setup_whole(&labels);
        let want = format!("e2e: narrowed to {LEDGER} app/tests/e2e/zoom.spec.ts");
        assert_eq!(notes, [want]);
    }

    /// The main config ignores the quiet spec, so it runs only in its own config.
    #[test]
    fn a_narrowed_quiet_spec_runs_the_quiet_config() {
        let (labels, _) = narrowed(&["app/tests/e2e/board-poll.spec.ts", LEDGER]);
        assert_eq!(labels.len(), 6, "{labels:?}");
        assert!(
            labels[1].ends_with(&narrow_main(&[LEDGER_FILTER])),
            "{labels:?}"
        );
        assert!(
            labels[2].ends_with(
                "playwright test -c playwright.quiet.config.ts --fail-on-flaky-tests \
                 --project=desktop-1280x800 /tests/e2e/board-poll\\.spec\\.ts$"
            ),
            "{labels:?}"
        );
        assert!(!labels[1].contains("board-poll"), "{labels:?}");
        assert_setup_whole(&labels);
    }

    /// board-send's other cases run on the main line's Chromium project; its stale case runs in
    /// the stale config.
    #[test]
    fn a_narrowed_stale_spec_runs_the_stale_config() {
        let send = "app/tests/e2e/board-send.spec.ts";
        let (labels, _) = narrowed(&[send, LEDGER, "app/tests/e2e/zoom.spec.ts"]);
        assert_eq!(labels.len(), 6, "{labels:?}");
        let send_filter = r"/tests/e2e/board-send\.spec\.ts$";
        assert!(
            labels[1].ends_with(&narrow_main(&[send_filter, LEDGER_FILTER, ZOOM_FILTER])),
            "{labels:?}"
        );
        assert!(
            labels[2].ends_with(
                "playwright test -c playwright.stale.config.ts --fail-on-flaky-tests \
                 --project=desktop-1280x800 /tests/e2e/board-send\\.spec\\.ts$"
            ),
            "{labels:?}"
        );
        assert_setup_whole(&labels);
    }

    #[test]
    fn a_narrowed_spec_not_on_disk_is_dropped_and_named() {
        let gone = "app/tests/e2e/gone-away.spec.ts";
        let (labels, notes) = narrowed(&[gone, "app/tests/e2e/zoom.spec.ts"]);
        assert!(
            !labels.iter().any(|l| l.contains("gone-away")),
            "{labels:?}"
        );
        assert!(
            labels[1].ends_with(&narrow_main(&[ZOOM_FILTER])),
            "{labels:?}"
        );
        assert!(
            notes.contains(&format!(
                "e2e: {gone} is not on disk (deleted or renamed); nothing to run for it"
            )),
            "{notes:?}"
        );
    }

    /// A whole plan, or none, runs exactly today's pull request steps.
    #[test]
    fn a_whole_e2e_plan_keeps_the_pull_request_run() {
        let today: Vec<String> = e2e_steps(&root(), None, E2eScope::PullRequest)
            .into_iter()
            .map(|s| s.label)
            .collect();
        assert!(today[1].ends_with(PR_MAIN), "{today:?}");
        for specs in [gate_map::E2eSpecs::Full, gate_map::E2eSpecs::None] {
            let (steps, notes) = e2e_mapped_steps(&root(), None, &specs);
            let labels: Vec<String> = steps.into_iter().map(|s| s.label).collect();
            assert_eq!(labels, today, "{specs:?}");
            assert_eq!(notes, ["e2e: whole tier"], "{specs:?}");
        }
    }

    /// The spec names held here are the configs' own: the quiet spec, the stale spec, and the
    /// Chromium project the narrowed lines run on.
    #[test]
    fn the_narrowed_spec_names_are_held_to_the_playwright_configs() {
        assert_eq!(e2e_config_problems(&root()), Vec::<String>::new());
        // Each anchor, changed in a copy of the configs, is named; lint's parity check asks this.
        let configs = [
            "playwright.config.ts",
            "playwright.stale.config.ts",
            "playwright.quiet.config.ts",
        ];
        for (file, from) in [
            ("playwright.config.ts", "export const QUIET_BOARD_SPECS"),
            ("playwright.config.ts", E2E_NARROW_SIDE_PROJECT),
            ("playwright.stale.config.ts", "testMatch: /"),
            ("playwright.quiet.config.ts", "CHROMIUM_VIEWPORTS.map("),
        ] {
            let d = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(d.path().join("app")).unwrap();
            for c in configs {
                let src = std::fs::read_to_string(root().join("app").join(c)).unwrap();
                let src = if c == file {
                    src.replace(from, "renamed")
                } else {
                    src
                };
                std::fs::write(d.path().join("app").join(c), src).unwrap();
            }
            let p = e2e_config_problems(d.path());
            assert!(p.iter().any(|m| m.contains(file)), "{file}: {from}: {p:?}");
        }
    }

    /// The front-end scans hold on the real tree, and `ci-job lint` asks them on every change that
    /// is not prose: xtask's own tests, which read the same tree, do not run for a front-end change.
    #[test]
    fn the_front_end_scans_hold_and_lint_asks_them() {
        front_end_scans(&root()).unwrap();
        let lint = steps(job("lint").unwrap(), &root());
        let at = lint.iter().position(|step| {
            matches!(step.action, Action::Task(check)
            if std::ptr::fn_addr_eq(check, front_end_scans as fn(&Path) -> Result<()>))
        });
        let at = at.expect("lint asks the front-end scans");
        assert_eq!(lint[at].label, FRONT_END_SCANS);
        // No red step before the scans stops the job ahead of them.
        for step in &lint[..=at] {
            assert!(
                step.independent,
                "{} stops lint before the scans",
                step.label
            );
        }
    }

    /// `ci-job changed` hands the plan's e2e specs to the e2e job: a spec-only change narrows it,
    /// a shared path runs it whole.
    #[test]
    fn changed_passes_the_plans_e2e_specs_to_the_e2e_job() {
        let root = root();
        let pkgs = gate_map::Packages::load(&root).unwrap();
        let e2e = job(E2E).unwrap();
        let run = |file: &str| -> Vec<String> {
            let plan = gate_map::plan(&pkgs, &[file.to_owned()]);
            let packages = gate_map::test_packages(&pkgs, &plan);
            steps_with_packages(e2e, &root, Some(&mapped(&packages, &plan)))
                .into_iter()
                .map(|s| s.label)
                .collect()
        };
        let narrow = run("app/tests/e2e/zoom.spec.ts");
        let main = narrow_main(&[LEDGER_FILTER, ZOOM_FILTER]);
        assert!(narrow.iter().any(|l| l.ends_with(&main)), "{narrow:?}");
        assert_eq!(run("app/tests/e2e/backend.ts"), labels(E2E));
    }

    /// The whole matrix still has a home: `e2e-full`, registered to its own
    /// workflow, off the push path, running exactly what `pnpm test:e2e` runs, split six ways.
    #[test]
    fn e2e_full_is_registered_off_the_push_path() {
        let j = job(E2E_FULL).expect("e2e-full is registered");
        assert!(!j.per_push, "the full matrix never runs per push");
        assert!(j.host == Host::Any);
        let tools = |j: &Job| j.tools.iter().map(|t| t.what).collect::<Vec<_>>();
        assert_eq!(tools(j), tools(job(E2E).unwrap()));
        assert_eq!(E2E_FULL_SHARDS, 6);
    }

    /// The hosted nightly's `browser` job runs `ci-job e2e-full` in [`E2E_FULL_SHARDS`] shards,
    /// none of which stops another, on binaries built once by `browser-build` with the very
    /// arguments the Playwright config builds them with ([`E2E_BINARY_BUILDS`]), locked. Both run
    /// on macOS, where the product runs, and the shards take at most two of GitHub's five macOS
    /// runners. It holds no merge: the hosted gate names neither job.
    #[test]
    fn the_hosted_nightly_runs_the_whole_browser_matrix_in_shards() {
        let read = |w: &str| std::fs::read_to_string(root().join(w)).unwrap();
        let nightly = read(".github/workflows/nightly.yml");
        let job = |name: &str| -> String {
            let (_, rest) = nightly
                .split_once(&format!("\n    {name}:\n"))
                .unwrap_or_else(|| panic!("the nightly has a {name} job"));
            let end = rest
                .match_indices("\n    ")
                .map(|(at, _)| at)
                .find(|at| !rest[at + 5..].starts_with([' ', '#']))
                .unwrap_or(rest.len());
            rest[..end].to_owned()
        };
        let guard = "if: github.event.repository.private == false && \
                     github.event.repository.visibility == 'public'";
        let build = job("browser-build");
        let browser = job("browser");
        for (name, j) in [("browser-build", &build), ("browser", &browser)] {
            assert!(j.contains(guard), "{name} lacks the public-only guard");
            assert!(j.contains("runs-on: macos-26\n"), "{name}");
            assert!(j.contains("timeout-minutes: "), "{name}");
        }
        let (_, step) = build
            .split_once("- name: Build the binaries\n")
            .expect("browser-build has a Build the binaries step");
        let step = step.split("\n            - name: ").next().unwrap();
        let built: Vec<&str> = step
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("cargo "))
            .collect();
        let want: Vec<String> = E2E_BINARY_BUILDS
            .iter()
            .map(|args| format!("cargo {} --locked", args.join(" ")))
            .collect();
        assert_eq!(built, want, "the nightly's browser binaries");
        let shards: Vec<String> = (1..=E2E_FULL_SHARDS).map(|i| i.to_string()).collect();
        for want in [
            "needs: browser-build\n".to_owned(),
            "fail-fast: false\n".to_owned(),
            "max-parallel: 2\n".to_owned(),
            format!("shard: [{}]\n", shards.join(", ")),
            format!("{E2E_SHARD_ENV}: ${{{{ matrix.shard }}}}/{E2E_FULL_SHARDS}\n"),
            format!("run: cargo xtask ci-job {E2E_FULL}\n"),
            "if-no-files-found: ".to_owned(),
            "GITHUB_STEP_SUMMARY".to_owned(),
        ] {
            assert!(browser.contains(&want), "the browser job lacks {want:?}");
        }
        assert_eq!(
            browser.matches("cargo xtask ci-job ").count(),
            1,
            "the browser job runs one ci-job"
        );
        // A hung suite ends below the job's own limit: a job past its limit reads as cancelled
        // and skips the summary and the evidence upload.
        let minutes = |text: &str| -> u32 {
            text.split_once("timeout-minutes: ")
                .and_then(|(_, r)| r.lines().next())
                .and_then(|n| n.trim().parse().ok())
                .expect("a timeout-minutes")
        };
        let (head, suite) = browser
            .split_once("- name: Browser suite\n")
            .expect("the browser job has a Browser suite step");
        let suite = suite.split("\n            - name: ").next().unwrap();
        assert!(
            minutes(suite) < minutes(head),
            "the Browser suite step's own limit"
        );
        let gate = read(".github/workflows/hosted-gate.yml");
        for name in ["browser-build:", "browser:", "ci-job e2e-full"] {
            assert!(!gate.contains(name), "the hosted gate names {name}");
        }
        // Each restores the hosted mac-crates job's cache as that job does, and saves none.
        let step = |job: &str, yml: &str, name: &str| -> Vec<String> {
            let (_, rest) = yml
                .split_once(&format!("\n    {job}:\n"))
                .unwrap_or_else(|| panic!("no job {job}"));
            let (_, body) = rest
                .split_once(&format!("- name: {name}\n"))
                .unwrap_or_else(|| panic!("{job} has no step {name:?}"));
            body.split("\n            - name: ")
                .next()
                .unwrap()
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(str::to_owned)
                .collect()
        };
        for job in ["browser-build", "browser"] {
            for name in ["Restore the build cache", "Source times"] {
                assert_eq!(
                    step(job, &nightly, name),
                    step("mac-crates", &gate, name),
                    "{job}: {name}"
                );
            }
        }
        assert!(!build.contains("actions/cache/save@"));
        assert!(!browser.contains("actions/cache/save@"));
    }

    /// The local gate's lint drops exactly lint's whole-workspace clippy and rustdoc check, which
    /// it runs over the reached packages instead; `ci-job lint` keeps both.
    #[test]
    fn lint_no_clippy_drops_only_the_workspace_clippy_and_doc() {
        let all = steps(job("lint").unwrap(), &root());
        let dropped: Vec<&String> = all
            .iter()
            .filter(|s| is_workspace_build(s))
            .map(|s| &s.label)
            .collect();
        assert_eq!(
            dropped,
            [
                format!("cargo {}", workspace_clippy().join(" ")),
                format!(
                    "RUSTDOCFLAGS=\"{RUSTDOC_FLAGS}\" cargo {}",
                    workspace_doc().join(" ")
                ),
            ]
            .iter()
            .collect::<Vec<_>>(),
            "ci-job lint must keep its workspace clippy and its workspace rustdoc check"
        );
        let kept = all.iter().filter(|s| !is_workspace_build(s)).count();
        assert_eq!(kept + 2, all.len());
        assert!(
            all.iter().any(|s| s.label == "cargo fmt --all -- --check"),
            "fmt stays in lint-no-clippy"
        );
    }

    /// A pull request's hosted lint drops only lint's whole-workspace rustdoc check, which its
    /// `docs` job runs over the reached packages instead; the workspace clippy stays.
    #[test]
    fn lint_no_doc_drops_only_the_workspace_doc() {
        let all = steps(job("lint").unwrap(), &root());
        let dropped: Vec<&String> = all
            .iter()
            .filter(|s| is_workspace_doc(s))
            .map(|s| &s.label)
            .collect();
        assert_eq!(
            dropped,
            [&workspace_doc_step(&root()).label],
            "lint-no-doc drops the workspace rustdoc check alone"
        );
        let clippy = format!("cargo {}", workspace_clippy().join(" "));
        assert!(
            all.iter()
                .any(|s| s.label == clippy && !is_workspace_doc(s)),
            "the workspace clippy stays in lint-no-doc"
        );
    }

    /// `ci-job rustdoc-packages`: no package runs nothing, `--workspace` runs lint's workspace
    /// step, names run one `cargo doc` over them with lint's flags, and any other flag is refused.
    #[test]
    fn rustdoc_packages_runs_the_doc_check_of_the_named_packages() {
        let owned = |w: &[&str]| -> Vec<String> { w.iter().map(|s| (*s).to_owned()).collect() };
        let doc_env = vec![("RUSTDOCFLAGS", RUSTDOC_FLAGS.to_owned())];
        // (case, arguments, the one step's cargo arguments, or None for no step)
        type Case<'a> = (&'a str, &'a [&'a str], Option<&'a [&'a str]>);
        let cases: &[Case] = &[
            ("no package", &[], None),
            ("timings without packages", &["--timings"], None),
            (
                "timed single package",
                &["--timings", "xtask"],
                Some(&[
                    "doc",
                    "--locked",
                    "-p",
                    "xtask",
                    "--all-features",
                    "--no-deps",
                    "--timings",
                ]),
            ),
            (
                "timed workspace",
                &["--timings", "--workspace"],
                Some(&[
                    "doc",
                    "--locked",
                    "--workspace",
                    "--all-features",
                    "--no-deps",
                    "--timings",
                ]),
            ),
            (
                "every package",
                &["--workspace"],
                Some(&[
                    "doc",
                    "--locked",
                    "--workspace",
                    "--all-features",
                    "--no-deps",
                ]),
            ),
            (
                "two packages",
                &["hylla-core", "xtask"],
                Some(&[
                    "doc",
                    "--locked",
                    "-p",
                    "hylla-core",
                    "-p",
                    "xtask",
                    "--all-features",
                    "--no-deps",
                ]),
            ),
        ];
        for (case, packages, want) in cases {
            let got = rustdoc_packages_steps(&root(), &owned(packages))
                .unwrap_or_else(|e| panic!("{case}: {e:#}"));
            match want {
                None => assert!(got.is_empty(), "{case}: runs a step"),
                Some(want) => {
                    assert_eq!(got.len(), 1, "{case}: one step");
                    let Action::Cmd {
                        program, args, env, ..
                    } = &got[0].action
                    else {
                        panic!("{case}: not a command");
                    };
                    assert_eq!(program.as_os_str(), "cargo", "{case}");
                    assert_eq!(args, &owned(want), "{case}");
                    assert_eq!(env, &doc_env, "{case}");
                }
            }
        }
        for refused in [
            &["--workspace", "xtask"][..],
            &["xtask", "--all-targets"][..],
        ] {
            assert!(
                rustdoc_packages_steps(&root(), &owned(refused)).is_err(),
                "{refused:?} is refused"
            );
        }
        assert_eq!(
            rustdoc_packages_steps(&root(), &owned(&["--workspace"])).unwrap()[0].label,
            workspace_doc_step(&root()).label,
            "--workspace runs lint's own step"
        );
    }

    /// The gate map sends a constitution edit to lint, not the test tiers, so lint must validate the
    /// document; in every lint variant, since the local gate runs `lint-no-clippy` and a pull
    /// request's hosted lint runs `lint-no-doc`, which drops less.
    #[test]
    fn lint_validates_the_constitution_document() {
        let all = steps(job("lint").unwrap(), &root());
        let check = all
            .iter()
            .find(|s| s.label == "constitution check")
            .expect("lint has no constitution check step");
        assert!(
            matches!(check.action, Action::Task(f) if std::ptr::fn_addr_eq(
                f,
                crate::constitution::check as fn(&Path) -> Result<()>
            )),
            "the constitution check step does not run constitution::check"
        );
        assert!(
            !is_workspace_build(check) && !is_workspace_doc(check),
            "lint-no-clippy and lint-no-doc must keep the constitution check"
        );
    }

    #[test]
    fn job_names_are_unique_and_never_a_mode() {
        let mut seen = BTreeSet::new();
        for j in JOBS {
            assert!(seen.insert(j.name), "duplicate job {}", j.name);
            assert!(!MODES.contains(&j.name), "job {} shadows a mode", j.name);
            assert!(!steps(j, &root()).is_empty(), "job {} runs nothing", j.name);
        }
    }

    /// A biome tier deleted or narrowed reports green forever after, so the
    /// argument is locked, not just the step's existence.
    #[test]
    fn frontend_static_checks_the_whole_configured_scope() {
        let job = JOBS.iter().find(|j| j.name == "frontend-static").unwrap();
        let labels: Vec<String> = steps(job, &root()).into_iter().map(|s| s.label).collect();
        assert!(
            labels.iter().any(|l| l.ends_with("biome format .")),
            "frontend-static no longer formats the config scope: {labels:?}"
        );
        assert!(
            labels.iter().any(|l| l.ends_with("biome lint .")),
            "frontend-static no longer lints the config scope: {labels:?}"
        );
    }

    #[test]
    fn frontend_static_checks_font_sources_and_both_fresh_builds() {
        let steps = steps(job("frontend-static").unwrap(), &root());
        let source = steps.iter().position(|step| matches!(step.action, Action::Task(f) if std::ptr::fn_addr_eq(f, crate::no_fonts::check as fn(&Path) -> Result<()>))).expect("missing source/package font guard");
        let built = steps.iter().position(|step| matches!(step.action, Action::Task(f) if std::ptr::fn_addr_eq(f, crate::no_fonts::built as fn(&Path) -> Result<()>))).expect("missing build asset font guard");
        let between: Vec<_> = steps[source + 1..built]
            .iter()
            .map(|s| s.label.as_str())
            .collect();
        assert!(
            between.iter().any(|s| s.ends_with("vite build")),
            "{between:?}"
        );
        assert!(
            between
                .iter()
                .any(|s| s.ends_with("vite build --mode mobile")),
            "{between:?}"
        );
    }

    /// A licence list no gate checks drifts from the lockfiles on the first bump.
    #[test]
    fn frontend_static_checks_the_licence_lists_are_current() {
        let steps = steps(job("frontend-static").unwrap(), &root());
        let step = steps
            .iter()
            .find(|s| s.label == "licence lists current")
            .expect("frontend-static has no licence lists step");
        // A label is only a name; the step must run the check itself.
        let Action::Task(f) = step.action else {
            panic!("the licence lists step is not a task");
        };
        assert!(
            std::ptr::fn_addr_eq(f, licences::check as fn(&Path) -> Result<()>),
            "the licence lists step does not run licences::check"
        );
    }

    /// A docs-only change runs no job at all; the security scans run
    /// daily, whatever changed.
    #[test]
    fn a_docs_only_change_selects_no_job() {
        assert_eq!(names(&["docs/HANDOFF.md"]), Vec::<&str>::new());
        assert!(names(&["app/pnpm-lock.yaml"]).contains(&"deps-security"));
    }

    /// A source change reaches no manifest or lockfile, so the security scans stay off.
    #[test]
    fn a_remote_link_change_selects_its_jobs_and_tauri_suites() {
        assert_eq!(
            names(&["crates/hylla-remote-link/src/lib.rs"]),
            ["lint", "frontend-unit", "test", "tauri-suites"]
        );
    }

    fn labels(job: &str) -> Vec<String> {
        steps(self::job(job).unwrap(), &root())
            .into_iter()
            .map(|s| s.label)
            .collect()
    }

    /// Places of the test's own for the real-app job, inside `root`.
    fn real_app_test_places(root: &Path) -> RealAppPlaces {
        RealAppPlaces {
            target: Some(root.join("volume/hylla-build-gate")),
            scratch: Some(root.join("volume")),
            shots: None,
            flakes: None,
        }
    }

    /// Every nextest run a gate round's test job makes leaves the timing group out: the whole
    /// workspace, a hosted shard, the partitions `ci-job changed` runs, and a mapped scope.
    #[test]
    fn a_gate_test_run_leaves_the_timing_group_out() {
        let off = format!("not group(={})", gate_map::OFF_GATE_GROUP);
        let mut runs = 0;
        for steps in [
            test_steps(&root(), None, TestRuns::Whole),
            test_steps(&root(), None, TestRuns::Shard(2, TEST_SHARDS)),
            test_steps(&root(), None, TestRuns::Every(gate_map::TEST_PARTITIONS)),
            changed_test_steps("mapeq hylla-search"),
            changed_test_steps("--workspace"),
        ] {
            for s in steps {
                if matches!(nextest_call(&s), NextestCall::Run { .. }) {
                    runs += 1;
                    assert!(s.label.contains(&off), "{}", s.label);
                }
            }
        }
        assert!(runs >= 4, "{runs} runs");
    }

    /// The timing job runs that one group by name, the build the test job makes first and the
    /// leak check last. It is never part of a push, and it keeps nextest's refusal of a filter that
    /// selects nothing.
    #[test]
    fn the_timing_job_runs_only_that_group_by_name() {
        let j = job(TIMING).expect("the timing job is registered");
        assert!(!j.per_push);
        let s = steps(j, &root());
        assert_eq!(s[0].label, format!("cargo {}", TEST_BUILD.join(" ")));
        let runs: Vec<&Step> = s
            .iter()
            .filter(|s| matches!(nextest_call(s), NextestCall::Run { .. }))
            .collect();
        assert_eq!(
            runs.len(),
            1,
            "{:?}",
            s.iter().map(|s| &s.label).collect::<Vec<_>>()
        );
        let Action::Cmd { args, .. } = &runs[0].action else {
            panic!("the run is a command");
        };
        let at = args.iter().position(|a| a == "-E").expect("a filterset");
        assert_eq!(
            args[at + 1],
            format!("group(={})", gate_map::OFF_GATE_GROUP)
        );
        assert!(
            !args.iter().any(|a| a.starts_with("--no-tests")),
            "{args:?}"
        );
        assert_eq!(runs[0].report, Some(reruns::Reported::Nextest));
        assert!(!per_push_jobs().iter().any(|j| j.name == TIMING));
    }

    /// The hook-suites job runs every hook suite, by name only, each through the pinned Python,
    /// and every suite on disk is one of them.
    #[test]
    fn the_hook_suites_job_runs_every_hook_suite_by_name() {
        let j = job(HOOK_SUITES).expect("the hook-suites job is registered");
        assert!(!j.per_push);
        assert!(!per_push_jobs().iter().any(|j| j.name == HOOK_SUITES));
        let s = steps(j, &root());
        assert_eq!(s.len(), 1 + HOOK_GUARD_SUITES.len());
        assert!(s.iter().all(|s| matches!(
            s.action,
            Action::Cmd {
                pinned_python: true,
                ..
            }
        )));
        let labels: Vec<String> = s.into_iter().map(|s| s.label).collect();
        for entry in std::fs::read_dir(root().join(".claude/hooks")).unwrap() {
            let name = entry.unwrap().file_name();
            let name = name.to_string_lossy();
            if name.ends_with("_test.py") {
                let want = format!("python3 -B .claude/hooks/{name}");
                assert!(labels.contains(&want), "hook-suites does not run {name}");
            }
        }
    }

    /// `nightly` is a mode, not a job: it runs the real-app, timing, hook-suites and docs jobs,
    /// each by name only, and the jobs no round runs, and the usage names it.
    #[test]
    fn nightly_is_a_mode_that_runs_the_real_app_timing_hook_suites_and_docs_jobs_by_name() {
        assert!(MODES.contains(&NIGHTLY));
        assert!(job(NIGHTLY).is_none());
        assert_eq!(NIGHTLY_JOBS, [E2E, REAL_APP, TIMING, HOOK_SUITES, DOCS]);
        for name in NIGHTLY_JOBS {
            let j = job(name).unwrap_or_else(|| panic!("{name} is registered"));
            assert!(
                !j.per_push || OFF_ROUND_JOBS.contains(&name),
                "{name} runs by name only or in no round"
            );
            // The hook suites start no app and seed no board, so they need no hold of their
            // own; the docs build holds the checkout's build folder.
            assert_eq!(
                CHECKOUT_JOBS.contains(&name),
                name != HOOK_SUITES,
                "{name} holds the gate's checkout"
            );
        }
        assert!(usage().contains(&format!("|{NIGHTLY}|")), "{}", usage());
        assert_eq!(job(REAL_APP).unwrap().host, Host::MacOs);
    }

    /// The runs that hold the gate's checkout: `all`, `changed`, `release-check`, `nightly` and
    /// each job of `CHECKOUT_JOBS` by name. Every other run holds nothing.
    #[test]
    fn only_the_runs_that_share_test_apps_or_build_folders_hold_the_gates_checkout() {
        let holder = |words: &[&str]| {
            checkout_holder(&words.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>())
        };
        for name in [
            "all",
            "changed",
            "release-check",
            NIGHTLY,
            REAL_APP,
            TIMING,
            E2E,
            E2E_FULL,
            "tauri-suites",
            DOCS,
        ] {
            assert_eq!(
                holder(&[name, KEEP_GOING]),
                Some(format!("ci-job {name}")),
                "{name}"
            );
        }
        for other in [&["lint"][..], &["test"], &["list"], &["pre-push"], &[]] {
            assert_eq!(holder(other), None, "{other:?}");
        }
    }

    /// The run service's config refuses exactly the runs that hold the gate's checkout, so no
    /// lane runs one through the heavy queue beside a gate round.
    #[test]
    fn the_heavy_queue_config_refuses_every_checkout_job() {
        let refused = xtask::heavy_queue::config::EXCLUDED_CI_JOBS;
        let names = JOBS
            .iter()
            .map(|job| job.name)
            .chain(["all", "changed", "release-check"]);
        for name in names.chain([NIGHTLY]).chain(CHECKOUT_JOBS).chain(refused) {
            let holds = checkout_holder(&[name.to_string()]).is_some();
            assert_eq!(
                refused.contains(&name),
                holds,
                "{name}: refused {refused:?}"
            );
        }
    }

    /// A red real-app job does not stop the nightly: the timing job still runs its group after it.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_red_real_app_job_still_lets_the_nightly_run_the_timing_job() {
        use std::os::unix::process::ExitStatusExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let bin = root.join("app/node_modules/.bin");
        std::fs::create_dir_all(&bin).unwrap();
        // The real-app job's tools, and the browser suite's.
        for tool in ["tsc", "vite", "playwright"] {
            std::fs::write(bin.join(tool), "").unwrap();
        }
        let mut ran: Vec<(bool, String)> = Vec::new();
        let mut status = |command: &mut Command| {
            let line = std::iter::once(command.get_program())
                .chain(command.get_args())
                .map(|a| a.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join(" ");
            // Every command of the real-app job fails; the timing job's pass.
            let real_app = [
                "mkdir",
                "tsc",
                "vite",
                "gate-flakes",
                "wdio",
                "policy_mint_board",
            ]
            .iter()
            .any(|word| line.contains(word));
            ran.push((real_app, line));
            Ok(std::process::ExitStatus::from_raw(if real_app {
                256
            } else {
                0
            }))
        };
        let result = run_nightly_jobs(
            root,
            &|s| matches!(s.action, Action::Cmd { .. }) || s.label == "real-app places",
            &mut CommandRunner {
                status: &mut status,
                // The hook-suites job asks an interpreter for its version: the pinned one.
                output: &mut |c| {
                    use std::os::unix::process::ExitStatusExt as _;
                    let words = command_words(c);
                    Ok(std::process::Output {
                        status: std::process::ExitStatus::from_raw(0),
                        stdout: format!("{PYTHON_PIN}\n{}", words[0]).into_bytes(),
                        stderr: Vec::new(),
                    })
                },
            },
            None,
        );
        assert!(result.is_err(), "a red real-app job is a red nightly");
        let group = format!("-E group(={TIMING})");
        let timing = ran
            .iter()
            .position(|(_, line)| line.contains(&group))
            .unwrap_or_else(|| panic!("the timing job never ran its group: {ran:?}"));
        assert!(
            // The jobs before it are the browser suite, which the red `tsc` ends, and the
            // real-app job, with each job's tool probes.
            ran[..timing].iter().all(|(real_app, line)| *real_app
                || line.ends_with(" --version")
                || line.contains("--no-run")),
            "{ran:?}"
        );
    }

    /// A missing pinned CPython fails only the nightly's hook-suites job: the real-app and timing
    /// jobs still run, no hook suite runs, and the night is red.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_missing_pinned_python_fails_only_the_nightlys_hook_suites() {
        use std::os::unix::process::ExitStatusExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let bin = root.join("app/node_modules/.bin");
        std::fs::create_dir_all(&bin).unwrap();
        // The real-app job's tools, and the browser suite's.
        for tool in ["tsc", "vite", "playwright"] {
            std::fs::write(bin.join(tool), "").unwrap();
        }
        let ran = std::cell::RefCell::new(Vec::<String>::new());
        let mut status = |command: &mut Command| {
            ran.borrow_mut().push(command_words(command).join(" "));
            Ok(std::process::ExitStatus::from_raw(0))
        };
        // Every interpreter reports another version than the pin: none is the pinned one.
        let mut output = |_: &mut Command| {
            Ok(std::process::Output {
                status: std::process::ExitStatus::from_raw(0),
                stdout: b"Python 3.0.0\n".to_vec(),
                stderr: Vec::new(),
            })
        };
        let keep = |s: &Step| matches!(s.action, Action::Cmd { .. });
        let result = run_nightly_jobs(
            root,
            &keep,
            &mut CommandRunner {
                status: &mut status,
                output: &mut output,
            },
            None,
        );
        assert!(result.is_err(), "a night without its pinned CPython is red");
        let group = format!("-E group(={TIMING})");
        assert!(
            ran.borrow().iter().any(|line| line.contains(&group)),
            "the timing job never ran its group: {:?}",
            ran.borrow()
        );
        assert!(
            !ran.borrow().iter().any(|line| line.contains("_test.py")),
            "a hook suite ran without its interpreter: {:?}",
            ran.borrow()
        );
        let jobs: Vec<&'static Job> = NIGHTLY_JOBS.iter().map(|n| job(n).unwrap()).collect();
        let run = run_jobs_summarised(
            root,
            &[],
            &jobs,
            &[],
            &keep,
            None,
            &mut CommandRunner {
                status: &mut status,
                output: &mut output,
            },
            None,
            None,
            PastRed::EveryJob,
            None,
        )
        .unwrap();
        let missing =
            |v: &Verdict| matches!(v, Verdict::Fail(w) if w.starts_with("prerequisites missing"));
        for (name, verdict) in &run.results {
            assert_eq!(
                missing(verdict),
                *name == HOOK_SUITES,
                "{name}: {}",
                word(verdict)
            );
        }
        assert_eq!(
            run.results.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
            NIGHTLY_JOBS
        );
    }

    /// A red docs build fails only the nightly's docs job: the timing job and the hook suites
    /// before it still run and pass, every job has a verdict, and the night is red.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_red_docs_build_fails_only_the_nightlys_docs_job() {
        use std::os::unix::process::ExitStatusExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let bin = root.join("app/node_modules/.bin");
        std::fs::create_dir_all(&bin).unwrap();
        // The real-app job's tools, and the browser suite's.
        for tool in ["tsc", "vite", "playwright"] {
            std::fs::write(bin.join(tool), "").unwrap();
        }
        let mut status = |command: &mut Command| {
            let red = command_words(command).get(1).map(String::as_str) == Some("doc");
            Ok(std::process::ExitStatus::from_raw(if red {
                256
            } else {
                0
            }))
        };
        // The hook-suites job asks an interpreter for its version: the pinned one.
        let mut output = |c: &mut Command| {
            let words = command_words(c);
            Ok(std::process::Output {
                status: std::process::ExitStatus::from_raw(0),
                stdout: format!("{PYTHON_PIN}\n{}", words[0]).into_bytes(),
                stderr: Vec::new(),
            })
        };
        let keep = |s: &Step| matches!(s.action, Action::Cmd { .. });
        let jobs: Vec<&'static Job> = NIGHTLY_JOBS.iter().map(|n| job(n).unwrap()).collect();
        let run = run_jobs_summarised(
            root,
            &[],
            &jobs,
            &[],
            &keep,
            None,
            &mut CommandRunner {
                status: &mut status,
                output: &mut output,
            },
            None,
            None,
            PastRed::EveryJob,
            None,
        )
        .unwrap();
        assert_eq!(
            run.results.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
            NIGHTLY_JOBS
        );
        for (name, verdict) in &run.results {
            match *name {
                DOCS => assert!(matches!(verdict, Verdict::Fail(_)), "{}", word(verdict)),
                TIMING | HOOK_SUITES => {
                    assert!(
                        matches!(verdict, Verdict::Pass),
                        "{name}: {}",
                        word(verdict)
                    );
                }
                _ => {}
            }
        }
    }

    /// The docs job is lint's whole-workspace rustdoc check, under the same flags, then the Tauri
    /// crates' ([`tauri_doc_steps`]), by name only. A plain `ci-job lint` has no selection and
    /// keeps the workspace step in any checkout, and `all` and `release-check` run lint the same
    /// way, so each still builds the workspace docs.
    #[test]
    fn a_plain_lint_all_and_release_check_keep_the_docs_and_the_docs_job_adds_the_tauri_crates() {
        let lint = job("lint").unwrap();
        let doc = workspace_doc_step(&root()).label;
        assert_eq!(
            doc,
            format!(
                "RUSTDOCFLAGS=\"{RUSTDOC_FLAGS}\" cargo {}",
                workspace_doc().join(" ")
            )
        );
        assert!(steps(lint, &root()).iter().any(|s| s.label == doc));
        assert!(steps_not_selected(lint, None).is_empty());
        assert!(per_push_jobs().iter().any(|j| j.name == "lint"));
        let docs = job(DOCS).expect("the docs job is registered");
        assert!(!docs.per_push, "the docs job runs by name only");
        let labels: Vec<String> = steps(docs, &root()).into_iter().map(|s| s.label).collect();
        let tauri: Vec<String> = tauri_doc_steps(&root())
            .into_iter()
            .map(|s| s.label)
            .collect();
        assert_eq!(labels, [vec![doc], tauri].concat());
    }

    /// A gate round, `changed` in the gate's checkout, leaves only the workspace rustdoc check out
    /// of lint and names it NOT SELECTED with why. `changed` in a lane keeps it. A lane that wrongly
    /// holds the gate's marker is a round to `changed`, and then the step is named too, never
    /// silently gone.
    #[test]
    fn a_gate_round_leaves_only_the_workspace_docs_out_of_lint_and_names_them() {
        let pkgs = gate_map::Packages::load(&root()).unwrap();
        let (_, _, plan) =
            gate_map::plan_since(&root(), &pkgs, None, gate_map::Target::Local).unwrap();
        let packages = gate_map::test_packages(&pkgs, &plan);
        let gate = gate_checkout::tests::checkout(true);
        let lane = gate_checkout::tests::checkout(false);
        let lint = job("lint").unwrap();
        let doc = workspace_doc_step(&root()).label;
        let labels = |m: &Mapped| -> Vec<String> {
            steps_with_packages(lint, &root(), Some(m))
                .into_iter()
                .map(|s| s.label)
                .collect()
        };
        let in_lane = changed_selection(lane.path(), &packages, &plan);
        assert!(!in_lane.gate_round);
        assert!(
            in_lane.workspace_builds,
            "the whole plan reaches the workspace builds"
        );
        let full = labels(&in_lane);
        assert!(full.contains(&doc), "{full:?}");
        assert!(not_selected_step_lines([lint], Some(&in_lane)).is_empty());

        let round = changed_selection(gate.path(), &packages, &plan);
        assert!(round.gate_round);
        let want: Vec<String> = full.iter().filter(|l| **l != doc).cloned().collect();
        assert_eq!(labels(&round), want);
        assert_eq!(
            not_selected_step_lines([lint], Some(&round)),
            [(format!("lint: {doc}"), DOCS_OFF_ROUND.to_owned())]
        );
        assert!(
            !not_selected_step_lines([job(TEST).unwrap()], Some(&round))
                .iter()
                .any(|(label, _)| label.contains("doc"))
        );
    }

    /// The map's note on `hook-suites` names every input that makes `lint` run the suites.
    #[test]
    fn the_maps_hook_suites_note_names_every_input() {
        let (_, when) = gate_map::NOT_MAPPED
            .iter()
            .find(|(job, _)| *job == HOOK_SUITES)
            .expect("hook-suites has a place in the map");
        for input in std::iter::once(HOOK_SUITE_DIR).chain(HOOK_SUITE_CODE) {
            assert!(when.contains(&format!("`{input}`")), "{input}: {when}");
        }
        assert!(when.contains("runs everything"), "{when}");
    }

    /// A bump alone runs deps-security, the tests of the packages that compile the version in,
    /// and the build job, after the first steps; every other per-push job is NOT SELECTED and names
    /// the bump. The build job builds the workspace and each app once, locked, and runs no test.
    /// With no reader of the version, no test runs.
    #[test]
    fn a_version_bump_alone_runs_the_scans_the_version_readers_tests_and_one_build() {
        let bump = crate::version_bump::Bump {
            from: "0.0.14".to_owned(),
            to: "0.0.15".to_owned(),
        };
        let root = root();
        let readers = version_readers(&root).unwrap();
        for known in [
            "crates/hylla-checks/src/sarif_ingest.rs",
            "crates/hylla-deps/src/join.rs",
            "crates/hylla-deps/src/nav.rs",
            "crates/hylla-mcp/src/lib.rs",
            "crates/hylla-cli/src/cmd/mod.rs",
            "crates/hylla-cli/tests/it/serve_server_info.rs",
        ] {
            assert!(readers.iter().any(|r| r == known), "{known}: {readers:?}");
        }
        assert!(
            !readers.iter().any(|r| r.starts_with("xtask/")),
            "{readers:?}"
        );
        let pkgs = gate_map::Packages::load(&root).unwrap();
        let plan = gate_map::plan(&pkgs, &readers);
        let packages = gate_map::test_packages(&pkgs, &plan);
        for name in ["hylla-checks", "hylla-deps", "hylla-mcp", "hylla-cli"] {
            assert!(packages.split(' ').any(|p| p == name), "{name}: {packages}");
        }
        let (run, skip) = version_only_partition(&bump, &plan);
        assert_eq!(
            run.iter().map(|j| j.name).collect::<Vec<_>>(),
            ["deps-security", TEST, BUILD]
        );
        let skipped: Vec<&str> = skip.iter().map(|(j, _)| j.name).collect();
        let rest: Vec<&str> = per_push_jobs()
            .iter()
            .map(|j| j.name)
            .filter(|n| *n != "deps-security" && *n != TEST)
            .collect();
        assert_eq!(skipped, rest);
        let (run, _) = version_only_partition(&bump, &gate_map::plan(&pkgs, &[]));
        assert_eq!(
            run.iter().map(|j| j.name).collect::<Vec<_>>(),
            ["deps-security", BUILD]
        );
        for (_, why) in &skip {
            assert_eq!(
                why,
                "the change only moves the shared version from 0.0.14 to 0.0.15"
            );
        }
        let labels = labels(BUILD);
        let mut want = vec!["cargo build --locked --workspace --all-features".to_owned()];
        want.extend(
            TAURI_MANIFESTS
                .iter()
                .map(|(m, _)| format!("cargo build --locked --manifest-path {m}")),
        );
        assert_eq!(labels, want);
        assert!(
            !labels
                .iter()
                .any(|l| l.contains("nextest") || l.contains("clippy"))
        );
    }

    #[test]
    fn version_selection_counts_macro_calls_not_comments() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        repo_git(root, &["init", "-q"]);
        for (path, source) in [
            ("macro.rs", "const V: &str = clap::crate_version!();"),
            (
                "comment.rs",
                "const N: usize = 1; // env!(\"CARGO_PKG_VERSION\")\n/* /* nested */ clap::crate_version!() */",
            ),
            (
                "explicit.rs",
                "#[command(version = \"custom\")] struct Cli;",
            ),
            (
                "literal.rs",
                "const HELP: &str = r#\"#[command(version)] clap::crate_version!()\"#;",
            ),
        ] {
            std::fs::write(root.join(path), source).unwrap();
            repo_git(root, &["add", path]);
        }
        assert_eq!(version_readers(root).unwrap(), ["macro.rs"]);
    }

    /// The real-app job keeps the newest ten of its own flake ledgers and removes only folders of
    /// that exact name shape, directly in `gate-flakes`.
    #[test]
    fn the_real_app_job_keeps_its_newest_ten_own_ledgers() {
        let dir = tempfile::tempdir().unwrap();
        let flakes = dir.path().join("gate-flakes");
        for n in 0..12u64 {
            std::fs::create_dir_all(flakes.join(format!("{REAL_APP}-{}-7", 1_000 + n))).unwrap();
        }
        let others = [
            "real-app-x-1",
            "real-app-5",
            "real-app-1-2-3",
            "round",
            "real-app--1",
        ];
        for name in others {
            std::fs::create_dir_all(flakes.join(name)).unwrap();
        }
        std::fs::write(flakes.join("real-app-1-1"), "a file").unwrap();
        std::fs::create_dir_all(flakes.join("round/real-app-1-1")).unwrap();
        prune_own_ledgers(&flakes, REAL_APP, KEEP_REAL_APP_LEDGERS).unwrap();
        for n in 0..12u64 {
            assert_eq!(
                flakes.join(format!("{REAL_APP}-{}-7", 1_000 + n)).is_dir(),
                n >= 2,
                "{n}"
            );
        }
        for name in others {
            assert!(flakes.join(name).is_dir(), "{name}");
        }
        assert!(flakes.join("real-app-1-1").is_file());
        assert!(flakes.join("round/real-app-1-1").is_dir());
        assert_eq!(own_ledger_name(REAL_APP, "real-app-17-42"), Some((17, 42)));
        assert_eq!(own_ledger_name(E2E_FULL, "e2e-full-17-42"), Some((17, 42)));
        assert_eq!(own_ledger_name(E2E_FULL, "real-app-17-42"), None);
        prune_own_ledgers(&dir.path().join("none"), REAL_APP, 1).unwrap();
    }

    /// The real-app job runs the whole real-app filter through `gate-flakes`, whatever changed: its
    /// steps take no plan. The front end is built first from `app/node_modules/.bin`, the Tauri
    /// crate builds in the build folder's `-tauri` sibling, the lib's unit tests run after the
    /// suites under the same features and in the same folder, the app host's proof runs beside
    /// them, and the leak check is last.
    #[test]
    fn the_real_app_job_runs_the_whole_filter_whatever_changed() {
        let checkout = tempfile::tempdir().unwrap();
        let root = checkout.path();
        let places = real_app_test_places(root);
        let target = places.target.clone().unwrap();
        let tauri = sibling_target_dir(target.clone().into_os_string(), "-tauri");
        let s = real_app_steps(root, &places);
        let labels: Vec<&str> = s.iter().map(|s| s.label.as_str()).collect();
        let shots = root.join("volume/hylla-evidence-exit-failure/hylla-build-gate");
        assert_eq!(
            labels[0],
            format!("mkdir -p {}", shots.display()),
            "{labels:?}"
        );
        let bin = root.join("app/node_modules/.bin");
        assert_eq!(
            labels[1],
            format!("{} ", bin.join("tsc").display()),
            "{labels:?}"
        );
        assert_eq!(
            labels[2],
            format!("{} build", bin.join("vite").display()),
            "{labels:?}"
        );
        let suites: Vec<&Step> = s
            .iter()
            .filter(|s| s.label.contains(" gate-flakes real-app "))
            .collect();
        assert_eq!(suites.len(), 1, "{labels:?}");
        let suite = suites[0];
        assert!(
            suite
                .label
                .contains(&format!("--filter {} ", gate_map::REAL_APP_FILTER)),
            "{}",
            suite.label
        );
        assert!(
            suite
                .label
                .contains(&format!("--keep-in {} ", root.join("volume").display()))
        );
        assert!(
            suite
                .label
                .contains("--features wdio,tauri/custom-protocol --run-ignored only")
        );
        let Action::Cmd {
            target_dir, env, ..
        } = &suite.action
        else {
            panic!("the suites run a command");
        };
        assert_eq!(target_dir.as_deref(), Some(tauri.as_path()));
        let app_bin = tauri.join("debug/hylla-app").to_string_lossy().into_owned();
        assert!(env.contains(&(REALAPP_BIN, app_bin.clone())), "{env:?}");
        assert!(
            env.contains(&(REALAPP_SHOT_DIR, shots.to_string_lossy().into_owned())),
            "{env:?}"
        );
        let policy: Vec<&Step> = s
            .iter()
            .filter(|s| {
                s.label
                    .contains("--test policy_mint_board --run-ignored only")
            })
            .collect();
        assert_eq!(policy.len(), 1, "{labels:?}");
        assert!(
            policy[0]
                .label
                .contains("test(=the_app_host_serves_the_board_gate_and_channel)")
        );
        let Action::Cmd {
            target_dir, env, ..
        } = &policy[0].action
        else {
            panic!("the proof runs a command");
        };
        assert_eq!(target_dir.as_deref(), Some(target.as_path()));
        assert!(env.contains(&(POLICY_APP_BIN, app_bin)), "{env:?}");
        assert!(suite.independent && policy[0].independent);
        let units: Vec<(usize, &Step)> = s
            .iter()
            .enumerate()
            .filter(|(_, s)| s.label.contains(" --lib "))
            .collect();
        assert_eq!(units.len(), 1, "{labels:?}");
        let (at, unit) = units[0];
        assert!(
            unit.label.contains(
                "--manifest-path app/src-tauri/Cargo.toml --features wdio,tauri/custom-protocol \
                 --lib --no-fail-fast"
            ),
            "{}",
            unit.label
        );
        assert!(!unit.label.contains("--run-ignored"), "{}", unit.label);
        assert!(unit.independent);
        assert!(at > labels.iter().position(|l| *l == suite.label).unwrap());
        let Action::Cmd { target_dir, .. } = &unit.action else {
            panic!("the unit tests run a command");
        };
        assert_eq!(target_dir.as_deref(), Some(tauri.as_path()));
        assert!(
            labels
                .iter()
                .any(|l| l.contains(" gate-flakes note --run ")),
            "{labels:?}"
        );
        assert_eq!(labels.last(), Some(&"tree leaks"));
        // A gate round's own ledger: the job writes into it and leaves the note to the round.
        let round = RealAppPlaces {
            flakes: Some(root.join("round-flakes")),
            ..places
        };
        let l: Vec<String> = real_app_steps(root, &round)
            .into_iter()
            .map(|s| s.label)
            .collect();
        assert!(
            l.iter()
                .any(|l| l.contains(&format!("--run {} ", root.join("round-flakes").display())))
        );
        assert!(!l.iter().any(|l| l.contains(" gate-flakes note ")), "{l:?}");
    }

    /// Without a build folder or a scratch root the real-app job runs only its refusal, which
    /// names both.
    #[test]
    fn the_real_app_job_refuses_without_its_places() {
        let root = root();
        for places in [
            RealAppPlaces::default(),
            RealAppPlaces {
                scratch: None,
                ..real_app_test_places(&root)
            },
            RealAppPlaces {
                target: None,
                ..real_app_test_places(&root)
            },
        ] {
            let s = real_app_steps(&root, &places);
            assert_eq!(s.len(), 1, "{places:?}");
            assert!(
                matches!(s[0].action, Action::Task(f) if std::ptr::fn_addr_eq(
                    f,
                    real_app_refused as fn(&Path) -> Result<()>
                ))
            );
        }
        let e = real_app_refused(&root).unwrap_err().to_string();
        assert!(
            e.contains("CARGO_TARGET_DIR") && e.contains("CASCADE_SCRATCH_ROOT"),
            "{e}"
        );
    }

    /// The nightly names exactly what it tests: the commit, the branch or detached, a clean or
    /// dirty tree, and how many files differ from `origin/main`, unknown with none. Outside a
    /// repository it fails.
    #[test]
    fn the_nightly_names_exactly_what_it_tested() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .args(args)
                .current_dir(root)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@t")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@t")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        };
        let line = |head: &str, branch: &str, tree: &str, differ: &str| {
            format!(
                "NIGHTLY_HEAD: {head}; branch: {branch}; tree: {tree}; files differing from \
                 origin/main: {differ}"
            )
        };
        assert!(nightly_head(root).is_err(), "no repository, no head");
        git(&["init", "-q"]);
        git(&["commit", "-q", "--allow-empty", "-m", "one"]);
        let one = git(&["rev-parse", "HEAD"]);
        let branch = git(&["symbolic-ref", "--short", "HEAD"]);
        assert_eq!(
            nightly_head(root).unwrap(),
            line(&one, &branch, "clean", "unknown")
        );
        git(&["update-ref", "refs/remotes/origin/main", &one]);
        assert_eq!(
            nightly_head(root).unwrap(),
            line(&one, &branch, "clean", "0")
        );
        std::fs::write(root.join("a.txt"), "a").unwrap();
        std::fs::write(root.join("b.txt"), "b").unwrap();
        assert_eq!(
            nightly_head(root).unwrap(),
            line(&one, &branch, "dirty", "0")
        );
        git(&["add", "a.txt", "b.txt"]);
        git(&["commit", "-q", "-m", "two"]);
        let two = git(&["rev-parse", "HEAD"]);
        assert_eq!(
            nightly_head(root).unwrap(),
            line(&two, &branch, "clean", "2")
        );
        git(&["checkout", "-q", "--detach"]);
        assert_eq!(
            nightly_head(root).unwrap(),
            line(&two, "detached", "clean", "2")
        );
    }

    /// Every job that runs a suite ends with the leak check, so a suite that wrote into the tree
    /// turns its job red. Checked by behaviour, so a step swapped for another function is as red
    /// as one deleted.
    #[test]
    fn every_suite_job_ends_with_the_tree_leak_check() {
        for name in ["test", "tauri-suites", "coverage", E2E, E2E_FULL, TIMING] {
            let s = steps(job(name).unwrap(), &root());
            let last = s.last().unwrap_or_else(|| panic!("{name} runs nothing"));
            assert_eq!(
                last.label, "tree leaks",
                "{name} does not end with the leak check"
            );
            let Action::Task(check) = &last.action else {
                panic!("{name}: the last step is not a task");
            };
            assert!(
                tree_leaks::behaves_as_the_leak_check(*check),
                "{name}: the tree leaks step does not run the leak check"
            );
        }
    }

    /// Each job that launches test apps checks, after its tests and before the leak check, that
    /// none of them still runs; the check runs after a failed test too and stops nothing.
    #[test]
    fn every_job_that_launches_test_apps_ends_with_the_test_apps_check() {
        let d = tempfile::tempdir().unwrap();
        let places = real_app_test_places(d.path());
        for (name, s) in [
            ("tauri-suites", steps(job("tauri-suites").unwrap(), &root())),
            (REAL_APP, real_app_steps(&root(), &places)),
        ] {
            let n = s.len();
            assert!(n >= 2, "{name} runs too little");
            let check = &s[n - 2];
            assert_eq!(check.label, "test apps left", "{name}");
            assert!(check.always && check.independent, "{name}");
            assert!(
                matches!(check.action, Action::Task(f) if std::ptr::fn_addr_eq(
                    f,
                    test_apps_left::step as fn(&Path) -> Result<()>
                )),
                "{name}: the step runs another function"
            );
            assert!(
                s[..n - 2].iter().all(|s| !s.always),
                "{name}: only the test apps check runs after a failed step"
            );
        }
    }

    /// A failed step that stops the job still lets the test apps check run, and the job's error
    /// names both; the steps between them do not run.
    #[test]
    fn the_test_apps_check_runs_after_a_failed_test_and_both_are_named() {
        fn red(_: &Path) -> Result<()> {
            bail!("a test failed")
        }
        fn left(_: &Path) -> Result<()> {
            bail!("an app was left")
        }
        fn skipped(_: &Path) -> Result<()> {
            panic!("a step after a stopping failure ran")
        }
        let mut check = independent(task("test apps left", left));
        check.always = true;
        let steps = [task("suite", red), task("between", skipped), check];
        let e = format!("{:#}", run_steps(&root(), &steps).unwrap_err());
        assert!(e.contains("2 step(s) failed: suite; test apps left"), "{e}");
    }

    #[test]
    fn lint_keeps_native_build_checks_with_retained_guard_suites() {
        let steps = lint_build_steps(&root());
        assert_eq!(steps.len(), 3 + HOOK_GUARD_SUITES.len());
        assert_eq!(
            steps[0].label,
            format!("cargo {}", workspace_clippy().join(" "))
        );
        assert_eq!(
            steps[1].label,
            format!(
                "RUSTDOCFLAGS=\"{RUSTDOC_FLAGS}\" cargo {}",
                workspace_doc().join(" ")
            )
        );
    }

    /// Lint's workspace clippy and rustdoc check build the whole workspace, leave no package out,
    /// and count as workspace builds; the rustdoc step runs exactly [`workspace_doc`].
    #[test]
    fn lint_workspace_builds_cover_the_whole_workspace() {
        for (name, args) in [("clippy", workspace_clippy()), ("doc", workspace_doc())] {
            let cargo_args: Vec<&str> = args.iter().copied().take_while(|a| *a != "--").collect();
            assert!(cargo_args.contains(&"--workspace"), "{name}: {args:?}");
            assert!(!args.contains(&"--exclude"), "{name}: {args:?}");
            assert!(
                is_workspace_build(&cmd(&root(), "cargo", &args)),
                "{name}: not seen as a workspace build"
            );
        }
        let doc = workspace_doc_step(&root());
        let Action::Cmd { args, .. } = &doc.action else {
            panic!("the workspace rustdoc step is not a command");
        };
        assert!(args.iter().map(String::as_str).eq(workspace_doc()));
    }

    /// The nightly's `docs` job, which runs lint's rustdoc check by hand, runs [`workspace_doc`]
    /// under [`RUSTDOC_FLAGS`].
    #[test]
    fn the_nightly_docs_run_lints_workspace_rustdoc_check() {
        let nightly =
            std::fs::read_to_string(root().join(".github/workflows/nightly.yml")).unwrap();
        let (_, docs) = nightly
            .split_once("\n    docs:\n")
            .expect("the nightly has a docs job");
        let (_, step) = docs
            .split_once("- name: Docs\n")
            .expect("its docs job has a Docs step");
        let step = step.split("\n            - name: ").next().unwrap();
        let lines: Vec<&str> = step.lines().map(str::trim).collect();
        assert!(
            lines.contains(&format!("run: cargo {}", workspace_doc().join(" ")).as_str()),
            "{lines:?}"
        );
        assert!(
            lines.contains(&format!("RUSTDOCFLAGS: {RUSTDOC_FLAGS}").as_str()),
            "{lines:?}"
        );
    }

    /// Every cargo workspace's formatting and lock file are checked before anything else lint
    /// runs: the root's formatting by `--all`, each workspace-excluded crate's by its manifest, and
    /// each lock file by a locked read of its manifest. All six run, and a red one fails lint.
    #[test]
    fn lint_checks_every_workspaces_format_and_lock_file_first() {
        let read = "cargo metadata --locked --format-version 1 --manifest-path";
        let first = first_steps();
        let labels: Vec<&str> = first.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "cargo fmt --all -- --check".to_owned(),
                manifest_fmt_label("mobile/src-tauri/Cargo.toml"),
                manifest_fmt_label("app/src-tauri/Cargo.toml"),
                format!("{read} Cargo.toml"),
                format!("{read} mobile/src-tauri/Cargo.toml"),
                format!("{read} app/src-tauri/Cargo.toml"),
            ]
        );
        for m in workspace_excluded() {
            assert!(
                labels.contains(&manifest_fmt_label(&m).as_str()),
                "{m}: {labels:?}"
            );
            assert!(
                labels.contains(&format!("{read} {m}").as_str()),
                "{m}: {labels:?}"
            );
        }
        let lint = steps(job("lint").unwrap(), &root());
        let lint_first: Vec<&str> = lint
            .iter()
            .map(|s| s.label.as_str())
            .take(first.len())
            .collect();
        assert_eq!(lint_first, labels);
        for step in &lint[..first.len()] {
            assert!(
                matches!(step.action, Action::Task(_)),
                "{}: a check behind its own proof",
                step.label
            );
            assert!(
                step.independent,
                "{}: a red one must not hide the others",
                step.label
            );
        }
        let Action::Task(check) = &lint[0].action else {
            unreachable!("checked above");
        };
        assert!(std::ptr::fn_addr_eq(
            *check,
            fmt_gate::check as fn(&Path) -> Result<()>
        ));
    }

    /// The program and arguments a fake runner was handed.
    #[cfg(unix)]
    fn command_words(c: &Command) -> Vec<String> {
        std::iter::once(c.get_program())
            .chain(c.get_args())
            .map(|w| w.to_string_lossy().into_owned())
            .collect()
    }

    /// The words of a first step that runs nothing real: a fake runner judges it by them.
    #[cfg(unix)]
    const FIRST_STAND_IN: [&str; 4] = ["cargo", "fmt", "--check", "stand-in"];

    #[cfg(unix)]
    fn first_stand_in(root: &Path) -> Step {
        cmd(root, FIRST_STAND_IN[0], &FIRST_STAND_IN[1..])
    }

    /// The first steps run before every planned job, whatever the plan holds: two jobs, or one
    /// late job selected in a multi-job run (a single job by name gets no first steps). A job step
    /// a first step already ran does not run again.
    #[cfg(unix)]
    #[test]
    fn the_first_steps_run_before_every_job_of_a_multi_job_run_even_when_one_late_job_is_selected()
    {
        use std::os::unix::process::ExitStatusExt as _;
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let stand_in: Vec<String> = FIRST_STAND_IN.iter().map(|w| (*w).to_owned()).collect();
        let test_build: Vec<String> = std::iter::once("cargo")
            .chain(TEST_BUILD)
            .map(str::to_owned)
            .collect();
        for plan in [vec!["deps-security", CACHE_WARM], vec![CACHE_WARM]] {
            let jobs: Vec<&'static Job> = plan.iter().map(|n| job(n).unwrap()).collect();
            let first = [first_stand_in(root), cmd(root, "cargo", &TEST_BUILD)];
            let mut dispatched = Vec::new();
            let mut status = |c: &mut Command| {
                let words = command_words(c);
                if words.last().map(String::as_str) != Some("--version") {
                    dispatched.push(words);
                }
                Ok(std::process::ExitStatus::from_raw(0))
            };
            let results = run_jobs_reusing_with(
                root,
                &first,
                &jobs,
                &[],
                &|s| matches!(s.action, Action::Cmd { .. }),
                None,
                &mut CommandRunner {
                    status: &mut status,
                    output: &mut |_| panic!("no output probe"),
                },
                None,
                None,
                false,
                None,
            )
            .unwrap();
            assert_eq!(dispatched[0], stand_in, "{plan:?}: {dispatched:?}");
            assert_eq!(dispatched[1], test_build, "{plan:?}: {dispatched:?}");
            assert_eq!(
                dispatched.iter().filter(|w| **w == test_build).count(),
                1,
                "{plan:?}: a first step ran twice: {dispatched:?}"
            );
            let got: Vec<(&str, &str)> =
                results.iter().map(|(n, v)| (n.as_str(), word(v))).collect();
            let mut want = vec![(FIRST_STEPS, "PASS")];
            want.extend(plan.iter().map(|n| (*n, "PASS")));
            assert_eq!(got, want);
        }
    }

    /// What [`run_with_red`] returns: the run's result, and every command it dispatched.
    #[cfg(unix)]
    type RedRun = (Result<Vec<(String, Verdict)>>, Vec<Vec<String>>);

    /// The fake runner of the tests below: it runs `jobs` (`deps-security` and `cache-warm` when
    /// `None`), `red` exits 1, every other command passes, and each command but a tool's
    /// version probe is recorded.
    #[cfg(unix)]
    fn run_with_red(
        root: &Path,
        jobs: Option<&[&'static Job]>,
        red: &dyn Fn(&[String]) -> bool,
        keep_going: bool,
    ) -> RedRun {
        use std::os::unix::process::ExitStatusExt as _;
        let round = job_log::Round::open(root, "changed").expect("a temp root is logged");
        let both = [job("deps-security").unwrap(), job(CACHE_WARM).unwrap()];
        let jobs = jobs.unwrap_or(&both);
        let mut dispatched = Vec::new();
        let mut status = |c: &mut Command| {
            let words = command_words(c);
            if words.last().map(String::as_str) == Some("--version") {
                return Ok(std::process::ExitStatus::from_raw(0));
            }
            let code = if red(words.as_slice()) { 1 << 8 } else { 0 };
            dispatched.push(words);
            Ok(std::process::ExitStatus::from_raw(code))
        };
        let result = run_jobs_reusing_with(
            root,
            &[first_stand_in(root)],
            jobs,
            &[],
            &|s| matches!(s.action, Action::Cmd { .. }),
            None,
            &mut CommandRunner {
                status: &mut status,
                output: &mut |_| panic!("no output probe"),
            },
            None,
            None,
            keep_going,
            Some(&round),
        );
        (result, dispatched)
    }

    /// Each gate log line's job and result word.
    #[cfg(unix)]
    fn logged_results(root: &Path) -> Vec<(String, String)> {
        gate_log_lines(root)
            .iter()
            .map(|l| {
                let field = |k: &str| l[k].as_str().unwrap().to_owned();
                (field("job"), field("result"))
            })
            .collect()
    }

    /// A red first step ends the run at once, `--keep-going` included: no job starts, every
    /// planned job is NOT RUN, and the run fails. Every first step runs, a red one included.
    #[cfg(unix)]
    #[test]
    fn a_red_first_step_ends_the_run_even_under_keep_going() {
        let d = log_fixture();
        let (result, dispatched) =
            run_with_red(d.path(), None, &|w| w.iter().any(|a| a == "stand-in"), true);
        let Err(e) = result else {
            panic!("a red first step passed the run");
        };
        assert_eq!(e.to_string(), "1 ci-job(s) failed");
        assert_eq!(
            dispatched.len(),
            1,
            "only the first step ran: {dispatched:?}"
        );
        let s = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(
            logged_results(d.path()),
            [
                s(FIRST_STEPS, "fail"),
                s("deps-security", "not-run"),
                s(CACHE_WARM, "not-run"),
            ]
        );
        let why = gate_log_lines(d.path())[1]["why"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(
            why.starts_with(FIRST_STEPS) && why.contains(KEEP_GOING),
            "{why}"
        );
    }

    /// A red first step does not hide the first steps after it: all six run, and every job is
    /// NOT RUN.
    #[cfg(unix)]
    #[test]
    fn a_red_first_step_does_not_hide_the_next_one_and_still_ends_the_run() {
        let d = log_fixture();
        use std::sync::atomic::{AtomicUsize, Ordering};
        static FIRST_RAN: AtomicUsize = AtomicUsize::new(0);
        assert_eq!(first_steps().len(), 6);
        let ran = std::cell::RefCell::new(0usize);
        let jobs = [job("deps-security").unwrap(), job(CACHE_WARM).unwrap()];
        let count: fn(&Path) -> Result<()> = |_| {
            FIRST_RAN.fetch_add(1, Ordering::SeqCst);
            Ok(())
        };
        let red: fn(&Path) -> Result<()> = |_| {
            FIRST_RAN.fetch_add(1, Ordering::SeqCst);
            bail!("red")
        };
        let stands: Vec<Step> = (0..6)
            .map(|i| {
                independent(task(
                    &format!("first {i}"),
                    if i == 0 { red } else { count },
                ))
            })
            .collect();
        let round = job_log::Round::open(d.path(), "changed").expect("a temp root is logged");
        let mut status = |c: &mut Command| -> std::io::Result<std::process::ExitStatus> {
            use std::os::unix::process::ExitStatusExt as _;
            if command_words(c).last().map(String::as_str) == Some("--version") {
                return Ok(std::process::ExitStatus::from_raw(0));
            }
            *ran.borrow_mut() += 1;
            panic!("no job may run after a red first step")
        };
        let result = run_jobs_reusing_with(
            d.path(),
            &stands,
            &jobs,
            &[],
            &|s| matches!(s.action, Action::Cmd { .. }),
            None,
            &mut CommandRunner {
                status: &mut status,
                output: &mut |_| panic!("no output probe"),
            },
            None,
            None,
            true,
            Some(&round),
        );
        assert!(result.is_err());
        assert_eq!(
            FIRST_RAN.load(Ordering::SeqCst),
            6,
            "all six first steps ran"
        );
        assert_eq!(*ran.borrow(), 0);
        let s = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(
            logged_results(d.path()),
            [
                s(FIRST_STEPS, "fail"),
                s("deps-security", "not-run"),
                s(CACHE_WARM, "not-run"),
            ]
        );
    }

    /// The control: past green first steps, a red job that is not a quick check still lets the
    /// jobs after it run under `--keep-going`. The timing job's first command, the test build, is
    /// red once; the cache-warm job after it runs the same command green and passes.
    #[cfg(unix)]
    #[test]
    fn a_red_job_after_green_first_steps_still_lets_the_next_job_run_under_keep_going() {
        let d = log_fixture();
        let test_build: Vec<String> = std::iter::once("cargo")
            .chain(TEST_BUILD)
            .map(str::to_owned)
            .collect();
        let red_once = std::cell::Cell::new(true);
        let (result, dispatched) = run_with_red(
            d.path(),
            Some(&[job(TIMING).unwrap(), job(CACHE_WARM).unwrap()][..]),
            &|w| w == test_build.as_slice() && red_once.replace(false),
            true,
        );
        let Err(e) = result else {
            panic!("a red job passed the run");
        };
        assert_eq!(e.to_string(), "1 ci-job(s) failed");
        let warm = steps(job(CACHE_WARM).unwrap(), d.path()).len();
        assert!(dispatched.len() > warm + 1, "{dispatched:?}");
        let s = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(
            logged_results(d.path()),
            [
                s(FIRST_STEPS, "pass"),
                s(TIMING, "fail"),
                s(CACHE_WARM, "pass")
            ]
        );
    }

    /// Past green first steps, a red quick check ends the run under `--keep-going`: no command
    /// of the job after it runs, the gate log shows it NOT RUN, and its reason names the quick
    /// check.
    #[cfg(unix)]
    #[test]
    fn a_red_quick_job_ends_the_run_under_keep_going_and_the_gate_log_shows_it() {
        let d = log_fixture();
        let (result, dispatched) = run_with_red(
            d.path(),
            None,
            &|w| w.first().is_some_and(|p| p == "osv-scanner"),
            true,
        );
        let Err(e) = result else {
            panic!("a red job passed the run");
        };
        assert_eq!(e.to_string(), "1 ci-job(s) failed");
        let test_build: Vec<String> = std::iter::once("cargo")
            .chain(TEST_BUILD)
            .map(str::to_owned)
            .collect();
        assert!(!dispatched.contains(&test_build), "{dispatched:?}");
        let s = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(
            logged_results(d.path()),
            [
                s(FIRST_STEPS, "pass"),
                s("deps-security", "fail"),
                s(CACHE_WARM, "not-run"),
            ]
        );
        assert_eq!(
            gate_log_lines(d.path())[2]["why"].as_str().unwrap(),
            "deps-security failed, and it is a quick check: nothing runs after it, \
             --keep-going too"
        );
    }

    #[test]
    fn lint_runs_every_guard_suite() {
        let l = labels("lint");
        for suite in [
            ".claude/hooks/secret_guard_test.py",
            ".claude/hooks/fail_closed_test.py",
            ".claude/hooks/app_control_guard_test.py",
            ".claude/hooks/signal_guard_test.py",
            ".claude/hooks/shell_words_test.py",
            ".claude/hooks/secret_guard_inputs_test.py",
        ] {
            let want = format!("python3 -B {suite}");
            assert!(l.contains(&want), "lint no longer runs {suite}: {l:?}");
        }
    }

    /// An unlisted guard suite leaves its refusal untested.
    #[test]
    fn lint_runs_every_hook_suite_on_disk() {
        let l = labels("lint");
        // Empty or unreadable directories must not pass as fully covered.
        for (rel, at_least) in [(".claude/hooks", 5)] {
            let dir = root().join(rel);
            let mut seen = 0;
            for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("read {rel}: {e}")) {
                let name = entry.expect("dir entry").file_name();
                let name = name.to_string_lossy();
                if !name.ends_with("_test.py") {
                    continue;
                }
                seen += 1;
                let want = format!("python3 -B {rel}/{name}");
                assert!(l.contains(&want), "lint does not run {rel}/{name}: {l:?}");
            }
            assert!(
                seen >= at_least,
                "found only {seen} hook suites in {}",
                dir.display()
            );
        }
    }

    /// Every vitest run's words; the gate's worker count is in its environment.
    fn vitest_run_words() -> String {
        "vitest run --allowOnly=false".to_owned()
    }

    /// Watch mode never exits, and a project missing from the list is a suite no gate runs.
    #[test]
    fn frontend_unit_runs_every_vitest_project_once_and_exits() {
        let l = labels("frontend-unit");
        let words = vitest_run_words();
        for p in ["app", "mobile"] {
            let want = format!("{p}/node_modules/.bin/{words}");
            assert_eq!(
                l.iter().filter(|s| s.ends_with(&want)).count(),
                1,
                "{want}: {l:?}"
            );
        }
        // The app's real-programs run, once, alone in its project.
        let alone = format!(
            "{}=\"1\" {}",
            gate_map::REAL_PROGRAMS_ENV,
            root().join("app/node_modules/.bin/vitest").display()
        );
        let want = format!(
            "{alone} {}",
            gate_map::vitest_real_programs_args().join(" ")
        );
        assert_eq!(l.iter().filter(|s| **s == want).count(), 1, "{want}: {l:?}");
        // Every vitest invocation, not the three named above.
        let runs: Vec<&String> = l.iter().filter(|s| s.contains("/vitest ")).collect();
        assert_eq!(runs.len(), VITEST_PROJECTS.len() + 1, "{l:?}");
        assert!(runs.iter().all(|s| s.contains(&words)), "{l:?}");
    }

    /// Each vitest project's one config, its whitespace collapsed so a reformat changes nothing.
    fn vitest_config(project: &str) -> String {
        let configs: Vec<String> = ["vitest.config.ts", "vite.config.ts"]
            .iter()
            .filter_map(|f| std::fs::read_to_string(root().join(project).join(f)).ok())
            .filter(|text| text.contains("vitest/config"))
            .collect();
        assert_eq!(configs.len(), 1, "{project}/ has one vitest config");
        configs[0].split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// Every vitest project caps a run outside the gate from its own config, and takes its count
    /// from `gate_checkout::VITEST_WORKERS_ENV`, the gate's one way past the cap.
    #[test]
    fn every_vitest_project_caps_its_workers_outside_the_gate() {
        let cap = format!(
            "maxWorkers: process.env.{} ??",
            gate_checkout::VITEST_WORKERS_ENV
        );
        for p in VITEST_PROJECTS {
            let text = vitest_config(p);
            let Some((_, rest)) = text.split_once(&cap) else {
                panic!("{p}/'s vitest config lacks `{cap}`");
            };
            // The fallback, up to the property's end: 4 for every run but Stryker's.
            let fallback = rest.split(',').next().unwrap_or_default();
            assert!(
                fallback.trim_end_matches(')').ends_with('4'),
                "{p}'s fallback is not 4: {fallback}"
            );
        }
    }

    /// The projects that pair with one real peer run their files one at a time by their own rule:
    /// a worker count cannot do it, since each one changes with the gate's environment.
    #[test]
    fn the_real_peer_vitest_projects_run_their_files_one_at_a_time() {
        let text = vitest_config("app");
        for name in ["desktop-link", "phone-markup"] {
            let at = format!("name: \"{name}\",");
            let Some((_, rest)) = text.split_once(&at) else {
                panic!("app's vitest config has no `{name}` project");
            };
            let project = rest.split('}').next().unwrap_or_default();
            assert!(
                project.contains("fileParallelism: false,"),
                "`{name}` lacks `fileParallelism: false`: {project}"
            );
        }
    }

    /// A red app suite must not hide mobile's verdict: the same reasoning `deps-security` uses.
    #[test]
    fn every_frontend_unit_step_runs_whatever_a_sibling_reports() {
        let s = steps(job("frontend-unit").unwrap(), &root());
        // The project check, each project, then the app's real-programs run.
        assert_eq!(s.len(), 1 + VITEST_PROJECTS.len() + 1);
        assert!(s.iter().all(|x| x.independent));
    }

    /// The frontend unit steps `ci-job changed` runs for `plan`.
    fn changed_unit_steps(plan: &gate_map::Plan) -> Vec<Step> {
        let pkgs = gate_map::Packages::load(&root()).unwrap();
        let packages = gate_map::test_packages(&pkgs, plan);
        steps_with_packages(
            job(FRONTEND_UNIT).unwrap(),
            &root(),
            Some(&mapped(&packages, plan)),
        )
    }

    /// Each vitest run among `steps`: its project dir and its arguments.
    fn vitest_runs(steps: &[Step]) -> Vec<(PathBuf, Vec<String>)> {
        steps
            .iter()
            .filter_map(|s| match &s.action {
                Action::Cmd {
                    program, args, cwd, ..
                } if program.ends_with("node_modules/.bin/vitest") => {
                    Some((cwd.clone(), args.clone()))
                }
                _ => None,
            })
            .collect()
    }

    /// A Rust change's plan, with its vitest decisions set to `app` and `mobile`. As the map
    /// does, the whole app suite holds the real-programs run.
    fn plan_with_vitest(app: gate_map::Vitest, mobile: gate_map::Vitest) -> gate_map::Plan {
        let pkgs = gate_map::Packages::load(&root()).unwrap();
        let mut plan = gate_map::plan(&pkgs, &[".hylla/launcher/src/lib.rs".to_owned()]);
        plan.real_programs = app == gate_map::Vitest::Full;
        plan.app = app;
        plan.mobile = mobile;
        plan
    }

    /// The real-programs run's directory, arguments and environment.
    fn real_programs_run(root: &Path) -> (PathBuf, Vec<String>) {
        (root.join("app"), gate_map::vitest_real_programs_args())
    }

    #[test]
    fn hosted_frontend_env_dispatches_the_unit_job() {
        const CASE: &str = "XTASK_TEST_FRONTEND_ENV_CASE";
        if let Ok(case) = std::env::var(CASE) {
            let root = root();
            let scheduled = steps(job(FRONTEND_UNIT).unwrap(), &root);
            match case.as_str() {
                "absent" | "sharded" => {
                    let shard = (case == "sharded").then_some((2, 3));
                    assert_eq!(
                        vitest_runs(&scheduled),
                        vitest_runs(&frontend_unit_steps(&root, shard, None))
                    );
                }
                // A mobile-only plan has work, but its second shard has no suite.
                "mapped-shard" => {
                    assert_eq!(scheduled.len(), 1);
                    assert_eq!(scheduled[0].label, "vitest projects");
                }
                "mobile" => assert_eq!(
                    vitest_runs(&scheduled),
                    [(
                        root.join("mobile"),
                        vec!["run".to_owned(), "--allowOnly=false".to_owned()]
                    )]
                ),
                "invalid" => {
                    assert_eq!(scheduled.len(), 1);
                    let Action::Task(refuse) = scheduled[0].action else {
                        panic!("expected a refusal")
                    };
                    assert!(
                        refuse(&root)
                            .unwrap_err()
                            .to_string()
                            .contains(FRONTEND_SELECTION_ENV)
                    );
                }
                _ => panic!("unknown case {case}"),
            }
            return;
        }
        // Each child reads its own real environment; parallel jobs keep theirs untouched.
        let test = concat!(
            module_path!(),
            "::hosted_frontend_env_dispatches_the_unit_job"
        );
        let (_, name) = test.split_once("::").unwrap();
        for (case, value) in [
            ("absent", None),
            ("sharded", None),
            (
                "mapped-shard",
                Some(r#"{"app":"none","mobile":"full","real_programs":false}"#),
            ),
            (
                "mobile",
                Some(r#"{"app":"none","mobile":"full","real_programs":false}"#),
            ),
            ("invalid", Some("{")),
            (
                "invalid",
                Some(r#"{"app":"none","mobile":"none","real_programs":false}"#),
            ),
            (
                "invalid",
                Some(r#"{"app":{"related":[]},"mobile":"full","real_programs":false}"#),
            ),
            (
                "invalid",
                Some(r#"{"app":"none","mobile":{"related":[""]},"real_programs":false}"#),
            ),
            (
                "invalid",
                Some(r#"{"app":"full","mobile":"none","real_programs":false}"#),
            ),
        ] {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child
                .args(["--exact", name])
                .env(CASE, case)
                .env_remove(FRONTEND_UNIT_SHARD_ENV)
                .env_remove(FRONTEND_SELECTION_ENV);
            if matches!(case, "sharded" | "mapped-shard") {
                child.env(FRONTEND_UNIT_SHARD_ENV, "2/3");
            }
            if let Some(value) = value {
                child.env(FRONTEND_SELECTION_ENV, value);
            }
            let result = child.output().unwrap();
            let stdout = String::from_utf8_lossy(&result.stdout);
            assert!(
                result.status.success() && stdout.contains("1 passed"),
                "{case}: {stdout} {}",
                String::from_utf8_lossy(&result.stderr)
            );
        }
    }

    #[test]
    fn hosted_frontend_selection_reaches_the_vitest_commands() {
        use gate_map::Vitest;
        let root = root();
        let pkgs = gate_map::Packages::load(&root).unwrap();
        let related = "app/src/a '$(x)=\n.ts";
        let upper = "app/src/features/kanban/ArchivedLane.tsx";
        let lower = "app/src/features/kanban/archivedLane.ts";
        for path in [
            upper,
            "app/tests/serve-folder.ts",
            "app/tests/serve-folder.test.ts",
            ".claude/settings.json",
            related,
            "mobile/package.json",
            "app/package.json",
            "package.json",
            "app/tests/page-server.mjs",
            "app/pnpm-lock.yaml",
        ] {
            let mut changed = vec![path.to_owned()];
            if path == upper {
                changed.push(lower.to_owned());
            }
            let plan = gate_map::plan_with(
                &pkgs,
                &changed,
                gate_map::READS,
                &gate_map::RootDelta::unknown("no base"),
                None,
                gate_map::Target::Hosted,
            );
            let lines =
                gate_map::github_output(&root, &pkgs, &plan, &gate_map::MacRule::Every).unwrap();
            let json = lines
                .iter()
                .find_map(|line| line.strip_prefix("frontend_selection="))
                .unwrap();
            assert_eq!(json.lines().count(), 1);
            let selection = parse_hosted_frontend_selection(json).unwrap();
            let runs = vitest_runs(&frontend_unit_steps(&root, None, Some(&selection)));
            let mapped = gate_map::FrontendSelection::from(&plan);
            for shard in [None, Some((2, 3))] {
                assert_eq!(
                    vitest_runs(&frontend_unit_steps(&root, shard, Some(&selection))),
                    vitest_runs(&frontend_unit_steps(&root, shard, Some(&mapped))),
                    "{path} {shard:?}"
                );
            }
            match path {
                p if p == upper || p == "app/tests/serve-folder.test.ts" => {
                    let (dir, args) = &runs[0];
                    assert_eq!(dir, &root.join("app"));
                    assert_eq!(args[0], "related");
                    assert!(args.contains(&root.join(path).display().to_string()));
                    let reader = root
                        .join("app/src/moduleCase.test.ts")
                        .display()
                        .to_string();
                    assert_eq!(args.contains(&reader), p == upper);
                    if p == upper {
                        assert!(args.contains(&root.join(lower).display().to_string()));
                    }
                }
                "app/tests/serve-folder.ts" => {
                    for project in ["app", "mobile"] {
                        assert!(runs.contains(&(
                            root.join(project),
                            vec!["run".into(), "--allowOnly=false".into()]
                        )));
                    }
                    assert!(runs.contains(&real_programs_run(&root)));
                }
                ".claude/settings.json" => {
                    assert_eq!(runs.len(), 1);
                    assert_eq!(runs[0].0, root.join("mobile"));
                }
                p if p == related => {
                    assert!(runs[0].1.contains(&root.join(p).display().to_string()));
                }
                "mobile/package.json" => {
                    let reader = root.join("app/src/packageManager.test.ts");
                    assert!(runs.contains(&(
                        root.join("app"),
                        vec![
                            "related".into(),
                            "--run".into(),
                            "--allowOnly=false".into(),
                            "--passWithNoTests".into(),
                            reader.display().to_string(),
                        ],
                    )));
                    assert!(runs.contains(&(
                        root.join("mobile"),
                        vec!["run".into(), "--allowOnly=false".into()]
                    )));
                }
                "app/tests/page-server.mjs" => assert!(runs.contains(&real_programs_run(&root))),
                _ => {
                    assert_eq!(selection.app, Vitest::Full);
                    assert!(selection.real_programs);
                }
            }
        }
    }

    #[test]
    fn hosted_unit_accepts_widened_app_and_real_programs_only_plans() {
        use gate_map::Vitest;
        let root = root();
        let pkgs = gate_map::Packages::load(&root).unwrap();
        let files = (0..2048)
            .map(|i| format!("app/src/feature-{i}.ts"))
            .collect();
        let whole = (
            root.join("app"),
            vec!["run".into(), "--allowOnly=false".into()],
        );
        for (app, real_programs, expected) in [
            (
                Vitest::Related(files),
                false,
                vec![whole, real_programs_run(&root)],
            ),
            (Vitest::None, true, vec![real_programs_run(&root)]),
        ] {
            let mut plan = plan_with_vitest(app, Vitest::None);
            plan.real_programs = real_programs;
            let lines =
                gate_map::github_output(&root, &pkgs, &plan, &gate_map::MacRule::Every).unwrap();
            let json = lines
                .iter()
                .find_map(|s| s.strip_prefix("frontend_selection="))
                .unwrap();
            let selection = parse_hosted_frontend_selection(json).unwrap();
            assert_eq!(
                vitest_runs(&frontend_unit_steps(&root, None, Some(&selection))),
                expected
            );
        }
    }

    /// A plan the map gave the real-programs run alone runs it alone, after no app suite, with
    /// its variable and no worker count; a related plan without it runs no such step.
    #[test]
    fn changed_frontend_unit_runs_the_real_programs_run_only_when_the_plan_does() {
        let root = root();
        let mut plan = plan_with_vitest(gate_map::Vitest::None, gate_map::Vitest::None);
        plan.real_programs = true;
        let steps = changed_unit_steps(&plan);
        assert_eq!(vitest_runs(&steps), [real_programs_run(&root)]);
        let Action::Cmd { env, .. } = &steps.last().unwrap().action else {
            panic!("the last step runs no command");
        };
        assert_eq!(env, &[(gate_map::REAL_PROGRAMS_ENV, "1".to_owned())]);
        assert_eq!(steps.last().unwrap().report, Some(reruns::Reported::Vitest));

        let files: BTreeSet<String> = ["app/src/App.tsx".to_owned()].into();
        let related = plan_with_vitest(gate_map::Vitest::Related(files), gate_map::Vitest::None);
        assert!(
            !changed_unit_steps(&related)
                .iter()
                .any(|s| s.label.contains(gate_map::REAL_PROGRAMS_ENV))
        );
    }

    /// `ci-job changed` runs a project the map leaves out not at all, and the other whole.
    #[test]
    fn changed_frontend_unit_skips_a_project_the_plan_does_not_run() {
        let plan = plan_with_vitest(gate_map::Vitest::None, gate_map::Vitest::Full);
        let runs = vitest_runs(&changed_unit_steps(&plan));
        let whole = ["run", "--allowOnly=false"].map(str::to_owned).to_vec();
        assert_eq!(runs, [(root().join("mobile"), whole)]);
    }

    /// `ci-job changed` runs a related plan as the gate recipe does: `vitest related` over exactly
    /// the plan's files, absolute, with the checkout's worker environment.
    #[test]
    fn changed_frontend_unit_runs_the_plans_related_files_alone() {
        let root = root();
        let files: BTreeSet<String> = ["app/src/App.tsx", "app/src/main.tsx"]
            .map(str::to_owned)
            .into();
        let plan = plan_with_vitest(gate_map::Vitest::Related(files), gate_map::Vitest::None);
        let steps = changed_unit_steps(&plan);
        let mut want: Vec<String> = "related --run --allowOnly=false --passWithNoTests"
            .split(' ')
            .map(str::to_owned)
            .collect();
        for f in ["app/src/App.tsx", "app/src/main.tsx"] {
            want.push(root.join(f).to_string_lossy().into_owned());
        }
        assert_eq!(vitest_runs(&steps), [(root.join("app"), want)]);
        let env: Vec<_> = gate_checkout::vitest_workers_env(&root)
            .into_iter()
            .map(|(k, v)| (k, v.to_owned()))
            .collect();
        for s in &steps {
            if let Action::Cmd {
                program, env: e, ..
            } = &s.action
                && program.ends_with("node_modules/.bin/vitest")
            {
                assert_eq!(e, &env, "{}", s.label);
            }
        }
        assert!(steps.iter().all(|s| s.independent));
    }

    /// A plan that runs neither project leaves the job its project check and no vitest run, and
    /// the map never selects the job for it: a prose-only change is such a plan.
    #[test]
    fn changed_frontend_unit_runs_no_vitest_when_the_plan_runs_neither_project() {
        let plan = plan_with_vitest(gate_map::Vitest::None, gate_map::Vitest::None);
        let labels: Vec<String> = changed_unit_steps(&plan)
            .into_iter()
            .map(|s| s.label)
            .collect();
        assert_eq!(labels, ["vitest projects"]);
        let pkgs = gate_map::Packages::load(&root()).unwrap();
        let prose = gate_map::plan(&pkgs, &["docs/HANDOFF.md".to_owned()]);
        assert_eq!(
            (&prose.app, &prose.mobile),
            (&gate_map::Vitest::None, &gate_map::Vitest::None)
        );
        let (run, _) = partition(&prose);
        assert!(run.iter().all(|j| j.name != FRONTEND_UNIT));
    }

    /// The plain job runs both suites whole, and so does a changed plan that runs both whole.
    #[test]
    fn plain_frontend_unit_and_a_whole_plan_run_both_suites_whole() {
        let root = root();
        let whole = ["run", "--allowOnly=false"].map(str::to_owned).to_vec();
        let both: Vec<(PathBuf, Vec<String>)> = VITEST_PROJECTS
            .iter()
            .map(|p| (root.join(p), whole.clone()))
            .chain([real_programs_run(&root)])
            .collect();
        let plain = steps(job(FRONTEND_UNIT).unwrap(), &root);
        assert_eq!(vitest_runs(&plain), both);
        let full = plan_with_vitest(gate_map::Vitest::Full, gate_map::Vitest::Full);
        let changed: Vec<String> = changed_unit_steps(&full)
            .into_iter()
            .map(|s| s.label)
            .collect();
        let plain: Vec<String> = plain.into_iter().map(|s| s.label).collect();
        assert_eq!(changed, plain);
    }

    /// Across the shards, app's vitest runs once per shard with that shard's slice, and every
    /// other suite runs exactly once, on the first shard. Together they are the unsharded job.
    #[test]
    fn the_frontend_unit_shards_together_run_every_suite_once() {
        assert_eq!(FRONTEND_UNIT_SHARDS, 3);
        let unsharded: Vec<String> = frontend_unit_steps(&root(), None, None)
            .into_iter()
            .map(|s| s.label)
            .collect();
        assert_eq!(labels(FRONTEND_UNIT), unsharded, "unset runs unsharded");
        let n = FRONTEND_UNIT_SHARDS;
        let mut every: Vec<String> = Vec::new();
        for i in 1..=n {
            let s = frontend_unit_steps(&root(), Some((i, n)), None);
            assert!(s.iter().all(|x| x.independent), "shard {i}");
            let l: Vec<String> = s.into_iter().map(|s| s.label).collect();
            assert_eq!(l[0], "vitest projects", "shard {i}: {l:?}");
            let app = format!(
                "app/node_modules/.bin/{} --shard={i}/{n}",
                vitest_run_words()
            );
            assert_eq!(
                l.iter().filter(|s| s.ends_with(&app)).count(),
                1,
                "shard {i}: {l:?}"
            );
            let runs = l.iter().filter(|s| s.contains("/vitest ")).count();
            // The first shard runs every project and the real-programs run.
            let want = if i == 1 { VITEST_PROJECTS.len() + 1 } else { 1 };
            assert_eq!(runs, want, "shard {i}: {l:?}");
            every.extend(l.into_iter().skip(1));
        }
        // Beside app's slices, the shards run exactly the unsharded job's other steps.
        let unsplit = |l: &[String]| -> Vec<String> {
            l.iter()
                .filter(|s| {
                    !s.contains("app/node_modules/.bin/vitest ")
                        || s.contains(gate_map::REAL_PROGRAMS_ENV)
                })
                .cloned()
                .collect()
        };
        assert_eq!(unsplit(&every), unsplit(&unsharded[1..]));
        assert_eq!(every.len() - unsplit(&every).len(), n as usize);
    }

    /// A malformed shard value fails the job naming it, never runs every suite on every shard.
    #[test]
    fn a_malformed_frontend_unit_shard_is_refused() {
        let var = FRONTEND_UNIT_SHARD_ENV;
        let error = frontend_unit_shard_refused(&root())
            .unwrap_err()
            .to_string();
        assert!(error.contains(var), "{error}");
        assert_eq!(shard_value(var, None), Ok(None));
        assert_eq!(shard_value(var, Some(" 2/3 ")), Ok(Some((2, 3))));
        for bad in ["0/3", "4/3", "1", "a/3", "1/b"] {
            let e = shard_value(var, Some(bad)).unwrap_err();
            assert!(e.starts_with(var), "{bad}: {e}");
        }
    }

    #[test]
    fn the_real_tree_holds_exactly_the_listed_vitest_projects() {
        vitest_projects_check(&root()).unwrap();
    }

    /// Each marker shape alone makes a project, and the list is held to the tree both ways.
    #[test]
    fn a_vitest_project_the_list_does_not_name_is_red() {
        let text = |f: &str| -> Result<String> {
            Ok(match f {
                "app/vite.config.ts" => "import { configDefaults } from \"vitest/config\";",
                "mobile/package.json" | "web/package.json" => {
                    "{\"devDependencies\":{\"vitest\":\"4.1.11\"}}"
                }
                "docs/evidence/x/package.json" => "{\"devDependencies\":{\"vitest\":\"1.0.0\"}}",
                _ => "{}",
            }
            .to_owned())
        };
        let found = |files: &[&str]| vitest_projects_in(files, &text).unwrap();
        let real = [
            "app/vite.config.ts",
            "mobile/package.json",
            "docs/evidence/x/package.json",
        ];
        assert!(vitest_projects_problems(&found(&real)).is_empty());
        for extra in [
            "web/package.json",
            "site/vitest.config.mts",
            "lib/vitest.workspace.ts",
        ] {
            let mut files = real.to_vec();
            files.push(extra);
            let p = vitest_projects_problems(&found(&files));
            let dir = extra.split('/').next().unwrap();
            assert!(
                p.iter()
                    .any(|m| m.starts_with(&format!("{dir}/ holds a vitest project"))),
                "{extra}: {p:?}"
            );
        }
        // A package.json that never names vitest is no project.
        let mut files = real.to_vec();
        files.push("other/package.json");
        assert!(vitest_projects_problems(&found(&files)).is_empty());
        // A listed project the tree no longer holds is red too.
        let p = vitest_projects_problems(&found(&["app/vite.config.ts"]));
        assert!(p.iter().any(|m| m.contains("names mobile/")), "{p:?}");
    }

    /// Root `Cargo.toml`'s `workspace.exclude`, as manifest paths.
    fn workspace_excluded() -> Vec<String> {
        read_toml(&root().join("Cargo.toml")).unwrap()["workspace"]["exclude"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| format!("{}/Cargo.toml", v.as_str().unwrap()))
            .collect()
    }

    /// Which of `manifests` no label in `l` lints with warnings denied.
    fn unlinted(l: &[String], manifests: &[String]) -> Vec<String> {
        manifests
            .iter()
            .filter(|m| {
                !l.iter().any(|s| {
                    s.starts_with("cargo clippy ")
                        && s.contains(&format!("--manifest-path {m} "))
                        && s.ends_with("-- -D warnings")
                })
            })
            .cloned()
            .collect()
    }

    /// `--workspace` cannot reach a workspace-excluded manifest, so a Tauri crate reduced to a
    /// dead `run()` lints clean everywhere else and its suite stays green.
    #[test]
    fn every_workspace_excluded_manifest_is_linted_by_name() {
        let excluded = workspace_excluded();
        assert!(!excluded.is_empty());
        for m in &excluded {
            assert!(
                TAURI_MANIFESTS.iter().any(|(t, _)| t == m),
                "{m} is excluded from the workspace and named by no job: {TAURI_MANIFESTS:?}"
            );
        }
        let l = labels("tauri-suites");
        assert_eq!(unlinted(&l, &excluded), Vec::<String>::new(), "{l:?}");
    }

    /// `cargo fmt --all` stops at the workspace, so each Tauri crate's formatting is checked by
    /// name, behind the rustfmt proof, before its clippy.
    #[test]
    fn every_workspace_excluded_manifest_is_format_checked_before_its_clippy() {
        let l = labels("tauri-suites");
        for m in workspace_excluded() {
            let fmt = format!("cargo fmt --manifest-path {m} -- --check");
            let at = l
                .iter()
                .position(|s| *s == fmt)
                .unwrap_or_else(|| panic!("tauri-suites never runs `{fmt}`: {l:?}"));
            let clippy = l
                .iter()
                .position(|s| s.starts_with("cargo clippy ") && s.contains(&m))
                .expect("every manifest is linted");
            assert!(at < clippy, "`{fmt}` runs after its clippy: {l:?}");
        }
    }

    /// The workspace rustdoc check is as blind to the Tauri crates as its clippy, so each one is
    /// documented by name under the same flags, in the nightly's docs job; `tauri-suites`, a
    /// merge check, builds no docs. Another host than macOS gets the one step that says so.
    #[test]
    fn every_workspace_excluded_manifest_is_documented_by_name_in_the_docs_job() {
        let docs = labels(DOCS);
        if std::env::consts::OS == "macos" {
            for m in workspace_excluded() {
                let wants = format!(
                    "RUSTDOCFLAGS=\"{RUSTDOC_FLAGS}\" cargo doc --locked --manifest-path {m} \
                     --no-deps"
                );
                assert!(docs.contains(&wants), "docs never runs `{wants}`: {docs:?}");
            }
        } else {
            assert_eq!(docs[1..], ["Tauri crates' rustdoc"], "{docs:?}");
        }
        let suites = labels("tauri-suites");
        assert!(
            !suites.iter().any(|s| s.contains("cargo doc ")),
            "tauri-suites builds docs: {suites:?}"
        );
    }

    /// The pty daemon tests build `hylla-sessions` from the root workspace with `--frozen`, so
    /// they resolve the ROOT lock; the Tauri manifests fetch only their own. A runner whose
    /// registry holds just the app lock's crates fails them on a version the two locks disagree
    /// on, so the root lock is fetched before any suite runs.
    #[test]
    fn tauri_suites_fetch_the_root_lock_before_the_suites_run() {
        let l = labels("tauri-suites");
        let fetch = l
            .iter()
            .position(|s| s == "cargo fetch --locked --manifest-path Cargo.toml")
            .unwrap_or_else(|| panic!("tauri-suites never fetches the root lock: {l:?}"));
        let first_suite = l
            .iter()
            .position(|s| s.starts_with("cargo nextest "))
            .expect("tauri-suites runs nextest");
        assert!(
            fetch < first_suite,
            "the root fetch runs after a suite: {l:?}"
        );
    }

    /// The hosted night checks workspace examples and reports the shipped CLI's size. Neither
    /// command belongs in the hosted pull-request run.
    #[test]
    fn hosted_nightly_runs_workspace_examples_and_reports_cli_size() {
        let workflows = root().join(".github/workflows");
        let nightly = std::fs::read_to_string(workflows.join("nightly.yml")).unwrap();
        let gate = std::fs::read_to_string(workflows.join("hosted-gate.yml")).unwrap();
        let triggers = nightly
            .split_once("\non:\n")
            .unwrap()
            .1
            .split("\npermissions:")
            .next()
            .unwrap();
        let events: std::collections::BTreeSet<_> = triggers
            .lines()
            .filter_map(|line| line.strip_prefix("    "))
            .filter(|line| !line.starts_with([' ', '#']) && !line.is_empty())
            .collect();
        assert_eq!(events, ["schedule:", "workflow_dispatch:"].into());
        for (command, expected) in [
            ("cargo xtask doctests", "run: cargo xtask doctests"),
            (
                "cargo xtask size",
                "run: cargo xtask size >> \"$GITHUB_STEP_SUMMARY\"",
            ),
        ] {
            let step = nightly
                .split("\n            - name: ")
                .find(|step| step.lines().any(|line| line.trim() == expected))
                .unwrap_or_else(|| panic!("nightly: {expected}"));
            assert!(
                step.lines().any(|line| line.trim()
                    == "if: ${{ !cancelled() && steps.rust.outcome == 'success' }}"),
                "{command} must still run after an unrelated docs failure"
            );
            assert!(
                !gate
                    .lines()
                    .filter(|line| !line.trim_start().starts_with('#'))
                    .any(|line| line.contains(command)),
                "pull request: {command}"
            );
        }
    }

    /// The nightly's `mac-tauri` builds what `tauri-suites` builds in a step of its own and saves
    /// the build cache when that step passed, so its commands are this job's own, in its order:
    /// the root lock's fetch, each manifest's clippy and its test programs, and the stand-ins the
    /// app's tests start. Another flag there
    /// would build something the suites rebuild and the pull request's job never reads.
    #[test]
    fn the_nightly_tauri_build_step_builds_what_tauri_suites_builds() {
        let yml = std::fs::read_to_string(root().join(".github/workflows/nightly.yml")).unwrap();
        let (_, job) = yml
            .split_once("\n    mac-tauri:\n")
            .expect("the nightly has a mac-tauri job");
        let (_, step) = job
            .split_once("- name: Build\n")
            .expect("its mac-tauri job has a Build step");
        let step = step.split("\n            - name: ").next().unwrap();
        let built: Vec<&str> = step
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("cargo "))
            .collect();
        let builds: Vec<String> = labels("tauri-suites")
            .into_iter()
            .filter(|l| {
                l.starts_with("cargo fetch ")
                    || l.starts_with("cargo clippy ")
                    || (l.starts_with("cargo nextest ") && l.contains(" --no-run"))
                    || l.starts_with(stand_ins::WORKSPACE_LABEL)
            })
            .collect();
        assert!(builds.len() > 1, "{builds:?}");
        assert_eq!(built, builds, "the nightly's Tauri build step");
    }

    /// The control on the check above: it reads its input, so dropping one manifest's step names
    /// that manifest rather than passing.
    #[test]
    fn the_lint_scan_catches_a_job_that_skips_one_manifest() {
        let excluded = workspace_excluded();
        let dropped = &excluded[0];
        let kept: Vec<String> = labels("tauri-suites")
            .into_iter()
            .filter(|s| !(s.starts_with("cargo clippy ") && s.contains(dropped)))
            .collect();
        assert_eq!(unlinted(&kept, &excluded), vec![dropped.clone()]);
    }

    #[test]
    fn deps_security_scans_every_lockfile_and_every_cargo_graph() {
        let l = labels("deps-security");
        let osv = l.iter().find(|s| s.starts_with("osv-scanner ")).unwrap();
        assert!(osv.contains("--all-vulns"), "{osv}");
        assert!(osv.contains("--config osv-scanner.toml"), "{osv}");
        for lock in SCANNED_LOCKFILES {
            assert!(osv.contains(&format!("--lockfile {lock}")), "{lock}: {osv}");
        }
        // Order, not just presence: cargo-deny reads `--config` only before the subcommand, and
        // after it the run dies on usage rather than on a finding.
        for m in DENY_MANIFESTS {
            assert!(
                l.iter().any(|s| s.contains(&format!(
                    "deny --locked --manifest-path {m} --config deny.toml check advisories licenses \
                     sources"
                ))),
                "{m}: {l:?}"
            );
        }
    }

    /// Whether a cargo argument list asserts the lock file: `--locked` or `--frozen` among cargo's
    /// or the subcommand's own options, never after `--`, where it is the tool's argument.
    fn runs_locked(args: &[String]) -> bool {
        args.iter()
            .take_while(|a| *a != "--")
            .any(|a| a == "--locked" || a == "--frozen")
    }

    /// A cargo call free to resolve the graph may rewrite the Cargo.lock a lane committed, and
    /// the job then judges a graph nobody checked in. Covers every cargo step of the three jobs a
    /// lane runs before its ready call, and the argument lists `cargo xtask unused-deps` and
    /// `cargo xtask duplicate-deps` spawn in process, which `lint` also runs.
    #[test]
    fn every_cargo_call_of_a_lane_job_runs_locked() {
        let mut unlocked = Vec::new();
        for name in ["lint", "frontend-static", "tauri-suites"] {
            for s in steps(job(name).unwrap(), &root()) {
                if let Action::Cmd { program, args, .. } = &s.action
                    && program.as_os_str() == "cargo"
                    && !runs_locked(args)
                {
                    unlocked.push(format!("{name}: {}", s.label));
                }
            }
        }
        for args in dep_hygiene::unused_args()
            .into_iter()
            .chain(dep_hygiene::duplicate_args())
        {
            if !runs_locked(&args) {
                unlocked.push(format!("dep hygiene: cargo {}", args.join(" ")));
            }
        }
        assert!(
            unlocked.is_empty(),
            "cargo calls without --locked: {unlocked:#?}"
        );
        let tool = ["clippy", "--", "--locked"].map(str::to_owned);
        assert!(
            !runs_locked(&tool),
            "a flag after `--` is the tool's, not cargo's"
        );
    }

    /// A dropped graph is a set of unused or duplicated crates no gate sees. The checks
    /// read manifests and source only, so they run before the build steps and do not stop them.
    #[test]
    fn lint_checks_unused_and_duplicate_deps_and_ignore_reasons_in_every_graph() {
        let s = steps(job("lint").unwrap(), &root());
        let l: Vec<&str> = s.iter().map(|x| x.label.as_str()).collect();
        let build = l
            .iter()
            .position(|x| x.starts_with("cargo clippy"))
            .unwrap();
        for m in DENY_MANIFESTS {
            let deny = format!(
                "cargo deny --locked --manifest-path {m} --config {} check bans",
                dep_hygiene::bans_file(m)
            );
            let dir = m.strip_suffix("Cargo.toml").unwrap().trim_end_matches('/');
            let dir = if dir.is_empty() { "." } else { dir };
            let shear = format!("cargo shear --locked --deny-warnings {dir}");
            // The deny label goes on with its stale-skip codes; the shear label is whole.
            for (want, exact) in [(deny, false), (shear, true)] {
                let at = l.iter().position(|x| {
                    if exact {
                        *x == want
                    } else {
                        x.starts_with(&want)
                    }
                });
                assert!(at.is_some_and(|i| i < build), "{want}: {l:?}");
                assert!(s[at.unwrap()].independent, "{want}");
            }
        }
        for label in ["bans files", "unused-dep ignore reasons"] {
            let at = l.iter().position(|x| *x == label);
            assert!(at.is_some_and(|i| i < build), "{label}: {l:?}");
            assert!(s[at.unwrap()].independent, "{label}");
        }
        let tools: Vec<&str> = job("lint").unwrap().tools.iter().map(|t| t.what).collect();
        assert!(tools.contains(&"cargo-deny"), "{tools:?}");
        assert!(tools.contains(&"cargo-shear"), "{tools:?}");
    }

    #[test]
    fn the_cargo_shear_install_hint_matches_the_required_version() {
        let Probe::Reports(_, _, want) = CARGO_SHEAR.probe else {
            panic!("cargo-shear's probe must read the version");
        };
        let version = want.strip_prefix("Version: ").unwrap();
        let install = format!("cargo install --locked cargo-shear --version ={version}");
        assert!(CARGO_SHEAR.hint.contains(&install), "{}", CARGO_SHEAR.hint);
    }

    #[test]
    fn only_retained_guard_suites_require_the_pinned_python_interpreter() {
        assert!(matches!(PYTHON.probe, Probe::PinnedPython));
        assert!(PYTHON.what.contains(PYTHON_PIN), "{}", PYTHON.what);
        assert!(PYTHON.hint.contains(PYTHON_PIN), "{}", PYTHON.hint);
        let python_jobs: Vec<_> = JOBS
            .iter()
            .filter(|job| {
                job.tools.iter().any(|tool| match tool.probe {
                    Probe::OnPath(names) => names.contains(&"python3"),
                    Probe::Runs(program, _) | Probe::Reports(program, _, _) => program == "python3",
                    Probe::File(_) => false,
                    Probe::PinnedPython => true,
                })
            })
            .map(|job| job.name)
            .collect();
        assert_eq!(python_jobs, ["lint", HOOK_SUITES]);
        for name in ["lint", HOOK_SUITES] {
            assert!(
                job(name).unwrap().tools.iter().any(|tool| {
                    tool.what == PYTHON.what && matches!(tool.probe, Probe::PinnedPython)
                }),
                "{name}"
            );
        }
        // Every Python step of lint is run by the pinned interpreter, and no other step is.
        let pinned: Vec<String> = steps(job("lint").unwrap(), &root())
            .into_iter()
            .filter(|s| {
                matches!(
                    s.action,
                    Action::Cmd {
                        pinned_python: true,
                        ..
                    }
                )
            })
            .map(|s| s.label)
            .collect();
        assert_eq!(pinned.len(), 1 + HOOK_GUARD_SUITES.len(), "{pinned:?}");
        assert!(
            pinned.iter().all(|l| l.starts_with("python3 -B ")),
            "{pinned:?}"
        );
        assert!(job(TEST).unwrap().tools.iter().any(|tool| {
            matches!(tool.probe, Probe::OnPath(names)
                if names == ["basedpyright-langserver", "pyright-langserver"])
        }));
    }

    /// osv-scanner judges vulnerabilities; cargo-deny judges yanked crates, licences and sources.
    /// One open advisory must not decide whether the licence allowlist is ever applied.
    #[test]
    fn every_deps_security_scanner_runs_whatever_a_sibling_reports() {
        let s = steps(job("deps-security").unwrap(), &root());
        assert_eq!(
            s.len(),
            1 + DENY_MANIFESTS.len(),
            "{:?}",
            labels("deps-security")
        );
        assert!(s.iter().all(|x| x.independent));
        // Build then run: a second nextest over a tree that did not compile is pure cost.
        assert!(
            steps(job("test").unwrap(), &root())
                .iter()
                .all(|x| !x.independent)
        );
    }

    #[test]
    fn a_failing_independent_step_does_not_hide_the_steps_after_it() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static RAN: AtomicUsize = AtomicUsize::new(0);
        fn red(_: &Path) -> Result<()> {
            bail!("red")
        }
        fn counted(_: &Path) -> Result<()> {
            RAN.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        RAN.store(0, Ordering::SeqCst);
        run_steps(&root(), &[task("a", red), task("b", counted)]).unwrap_err();
        assert_eq!(RAN.load(Ordering::SeqCst), 0);

        RAN.store(0, Ordering::SeqCst);
        let e = run_steps(&root(), &[independent(task("a", red)), task("b", counted)]).unwrap_err();
        assert_eq!(RAN.load(Ordering::SeqCst), 1);
        assert!(format!("{e:#}").contains("1 step(s) failed: a"), "{e:#}");
    }

    /// A lockfile nobody listed is a dependency tree nobody scans. Evidence and test fixtures are
    /// frozen captures, never shipped.
    #[test]
    fn every_shipped_lockfile_is_scanned() {
        let tracked = git(&root(), &["ls-files"]).unwrap().unwrap();
        let shipped: Vec<&str> = tracked
            .lines()
            .filter(|f| f.ends_with("Cargo.lock") || f.ends_with("pnpm-lock.yaml"))
            .filter(|f| !f.starts_with("docs/") && !f.starts_with("fixtures/"))
            .collect();
        assert!(!shipped.is_empty(), "git ls-files found no lockfile");
        for f in &shipped {
            assert!(
                SCANNED_LOCKFILES.contains(f),
                "{f} is shipped but never scanned"
            );
        }
        for f in SCANNED_LOCKFILES {
            assert!(shipped.contains(f), "{f} is scanned but not tracked");
        }
        for m in DENY_MANIFESTS {
            let lock = m.replace("Cargo.toml", "Cargo.lock");
            assert!(SCANNED_LOCKFILES.contains(&lock.as_str()), "{m}");
        }
    }

    /// A front-end file the desktop's or the phone's contract specs import runs the Tauri suite
    /// that runs those specs; one they do not import runs neither.
    #[test]
    fn app_and_mobile_changes_select_tauri_suites() {
        for f in [
            "app/src/lib/remote/rpcFrames.ts",
            "app/src/features/kanban/markup/phoneMarkupContract.test-support.ts",
            "mobile/src-tauri/src/lib.rs",
        ] {
            assert!(names(&[f]).contains(&"tauri-suites"), "{f}");
        }
        assert!(!tauri(&["app/src/App.tsx"]));
    }

    #[test]
    fn a_shared_path_dependency_selects_tauri_suites() {
        assert!(tauri(&["crates/hylla-model/src/lib.rs"]));
    }

    #[test]
    fn a_file_the_tauri_crate_compiles_in_selects_tauri_suites() {
        assert!(tauri(&["app/src/lib/remote/rpc-vectors.json"]));
    }

    #[test]
    fn any_path_nobody_listed_selects_tauri_suites() {
        for f in [
            // With no base to compare it against, the root lock reaches everything.
            "Cargo.lock",
            "rust-toolchain.toml",
            "some/new/dir/file.txt",
            "NEW_ROOT_FILE.md",
            "xtask/src/ci_job.rs",
            ".github/workflows/ci.yml",
            ".github/actions/language-servers/action.yml",
        ] {
            assert!(tauri(&[f]), "{f}");
        }
    }

    #[test]
    fn tauri_suites_is_skipped_when_nothing_reaches_either_tauri_crate() {
        let unrelated = [
            "docs/HANDOFF.md",
            "docs/evidence/run.json",
            ".claude/hooks/signal_guard.py",
            ".claude/settings.json",
            "graphify-out/graph.json",
            "CLAUDE.md",
            "SECURITY.md",
            ".gitignore",
            ".hylla/launcher/src/main.rs",
            "app/src/App.tsx",
        ];
        assert!(!tauri(&unrelated));
        let mut mixed = unrelated.to_vec();
        mixed.push("app/src/lib/remote/rpc-vectors.json");
        assert!(tauri(&mixed));
    }

    /// A read a Tauri-built crate performs outside its own directory, found in source.
    #[derive(Debug)]
    pub(crate) struct OutOfTreeRead {
        pub(crate) at: String,
        pub(crate) target: String,
        /// Through `include_str!` and kin, so the bytes are part of the build.
        pub(crate) compiled: bool,
        /// False for a path from `CARGO_MANIFEST_DIR` the scan cannot follow: a `.join(` on the
        /// result of a call around it. Its `target` is the part read before that call.
        pub(crate) resolved: bool,
    }

    /// String literal contents in `src`, in order. Skips char literals like `'"'`; enough for
    /// the literal paths the scan resolves, and the positive controls below prove it finds them.
    pub(crate) fn string_literals(src: &str) -> Vec<(usize, String)> {
        let b = src.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'"' && !(i > 0 && b[i - 1] == b'\'' && b.get(i + 1) == Some(&b'\'')) {
                let start = i + 1;
                let mut j = start;
                while j < b.len() && b[j] != b'"' {
                    j += if b[j] == b'\\' { 2 } else { 1 };
                }
                out.push((i, src[start..j.min(b.len())].to_owned()));
                i = j + 1;
            } else {
                i += 1;
            }
        }
        out
    }

    fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            let name = e.file_name();
            if p.is_dir() {
                if !["target", "node_modules", "gen", ".git"].contains(&name.to_str().unwrap_or(""))
                {
                    rs_files(&p, out);
                }
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }

    /// What encloses an `env!("CARGO_MANIFEST_DIR")`, from the source just before its `env!(`:
    /// whether it is a `concat!`'s first argument, and how many `Path::new(` or `PathBuf::from(`
    /// calls wrap that. Their brackets, and only theirs, close before the path's first `.join(`.
    fn manifest_dir_wrappers(before_env: &str) -> (bool, usize) {
        let mut s = before_env.trim_end();
        let in_concat = match s.strip_suffix("concat!(") {
            Some(rest) => {
                s = rest.trim_end();
                true
            }
            None => false,
        };
        let mut wrappers = 0;
        while let Some(rest) = ["Path::new(", "PathBuf::from("]
            .iter()
            .find_map(|w| s.strip_suffix(w))
        {
            wrappers += 1;
            s = rest.trim_end();
        }
        (in_concat, wrappers)
    }

    /// The calls that test a string's text against their literal argument and read no file.
    const TEXT_TESTS: [&str; 9] = [
        ".starts_with(",
        ".ends_with(",
        ".strip_prefix(",
        ".strip_suffix(",
        ".contains(",
        ".find(",
        ".rfind(",
        ".trim_start_matches(",
        ".trim_end_matches(",
    ];

    /// Whether the literal `lit`, whose opening quote is at `pos` in `src`, is only tested as
    /// text: the argument of a [`TEXT_TESTS`] call, a side of `==` or `!=`, or a match pattern
    /// (followed by `=>` or `|`). The scan reads the tokens beside the literal only, so a text
    /// test that binds the literal to a name first is still taken for a read.
    fn tested_as_text(src: &str, pos: usize, lit: &str) -> bool {
        let before = src[..pos].trim_end();
        let after = src.get(pos + lit.len() + 2..).unwrap_or("").trim_start();
        TEXT_TESTS.iter().any(|c| before.ends_with(c))
            || ["==", "!="]
                .iter()
                .any(|op| before.ends_with(op) || after.starts_with(op))
            || after.starts_with("=>")
            || (after.starts_with('|') && !after.starts_with("||"))
    }

    /// Reads that leave their crate: `include_str!`/`include_bytes!`/`include!` literals resolved
    /// against the file, `env!("CARGO_MANIFEST_DIR")` joined with the literals of its `.join(`
    /// chain or its `concat!`, and any other `../` literal resolved against the crate (a test's cwd)
    /// unless it is only [tested as text](tested_as_text).
    /// A `.join(` on a call around that path comes back unresolved, never as a guessed target.
    pub(crate) fn out_of_tree_reads(
        root: &Path,
        crate_dirs: &BTreeSet<String>,
    ) -> Vec<OutOfTreeRead> {
        let mut out = Vec::new();
        for dir in crate_dirs {
            let crate_rel = Path::new(dir.trim_end_matches('/'));
            let mut files = Vec::new();
            rs_files(&root.join(crate_rel), &mut files);
            for file in files {
                let src = std::fs::read_to_string(&file).unwrap();
                let file_rel = file.strip_prefix(root).unwrap();
                let file_dir = file_rel.parent().unwrap();
                let lits = string_literals(&src);
                let line_of = |pos: usize| src[..pos].matches('\n').count() + 1;
                let mut consumed = BTreeSet::new();
                let mut candidates: Vec<(usize, PathBuf, bool)> = Vec::new();
                let mut unresolved: Vec<(usize, PathBuf)> = Vec::new();
                for (k, (pos, lit)) in lits.iter().enumerate() {
                    let before = &src[..*pos];
                    let t = before.trim_end();
                    if ["include_str!(", "include_bytes!(", "include!("]
                        .iter()
                        .any(|m| t.ends_with(m))
                    {
                        consumed.insert(k);
                        candidates.push((*pos, file_dir.join(lit), true));
                    } else if lit == "CARGO_MANIFEST_DIR" && t.ends_with("env!(") {
                        consumed.insert(k);
                        let (mut in_concat, wrappers) =
                            manifest_dir_wrappers(t.strip_suffix("env!(").unwrap_or(t));
                        // Closed before the first `.join(` only: the `concat!`'s and its wrappers'.
                        let mut outer = usize::from(in_concat) + wrappers;
                        // A `concat!` joins its pieces as text, with no separator.
                        let mut text = crate_rel.to_string_lossy().into_owned();
                        let mut joined = crate_rel.to_path_buf();
                        let mut end = pos + lit.len() + 2;
                        // The brackets that close before the next piece: `env!`'s first, then a
                        // `.join(`'s own.
                        let mut open = 1;
                        let mut resolved = true;
                        for (m, (p2, seg)) in lits.iter().enumerate().skip(k + 1) {
                            let gap: String = src[end..*p2]
                                .chars()
                                .filter(|c| !c.is_whitespace())
                                .collect();
                            let rest = gap.trim_start_matches(')');
                            let closes = gap.len() - rest.len();
                            if in_concat && rest == "," && closes == open {
                                text.push_str(seg);
                                open = 0;
                            } else if rest == ".join(" {
                                // Another bracket closed first: the join is on the result of a
                                // call around the path, which the scan cannot follow.
                                if closes != open + outer {
                                    consumed.insert(m);
                                    resolved = false;
                                    break;
                                }
                                if in_concat {
                                    joined = PathBuf::from(&text);
                                    in_concat = false;
                                }
                                joined.push(seg.trim_start_matches('/'));
                                (open, outer) = (1, 0);
                            } else {
                                break;
                            }
                            consumed.insert(m);
                            end = p2 + seg.len() + 2;
                        }
                        if in_concat {
                            joined = PathBuf::from(&text);
                        }
                        if resolved {
                            candidates.push((*pos, joined, false));
                        } else {
                            unresolved.push((*pos, joined));
                        }
                    }
                }
                for (k, (pos, lit)) in lits.iter().enumerate() {
                    if !consumed.contains(&k)
                        && lit.starts_with("../")
                        && !tested_as_text(&src, *pos, lit)
                    {
                        candidates.push((*pos, crate_rel.join(lit), false));
                    }
                }
                for (pos, path, compiled) in candidates {
                    let Ok(norm) = normalize(&path) else {
                        continue;
                    };
                    if !norm.starts_with(crate_rel) {
                        out.push(OutOfTreeRead {
                            at: format!("{}:{}", file_rel.display(), line_of(pos)),
                            target: norm.to_string_lossy().replace('\\', "/"),
                            compiled,
                            resolved: true,
                        });
                    }
                }
                for (pos, path) in unresolved {
                    out.push(OutOfTreeRead {
                        at: format!("{}:{}", file_rel.display(), line_of(pos)),
                        target: path.to_string_lossy().replace('\\', "/"),
                        compiled: false,
                        resolved: false,
                    });
                }
            }
        }
        out
    }

    /// Every tracked file the Tauri crates themselves read outside their own directories selects
    /// tauri-suites through the one map. An untracked target is a path a test builds at run time.
    #[test]
    fn every_out_of_tree_read_of_a_tauri_crate_selects_tauri_suites() {
        let tracked = git(&root(), &["ls-files"]).unwrap().unwrap();
        let tracked: BTreeSet<&str> = tracked.lines().collect();
        let dirs: BTreeSet<String> = TAURI_MANIFESTS
            .iter()
            .map(|(m, _)| m.trim_end_matches("Cargo.toml").to_owned())
            .collect();
        let reads = out_of_tree_reads(&root(), &dirs);
        let unresolved: Vec<&OutOfTreeRead> = reads.iter().filter(|r| !r.resolved).collect();
        assert!(
            unresolved.is_empty(),
            "paths from CARGO_MANIFEST_DIR the scan cannot follow: {unresolved:#?}"
        );
        // Positive control: the scan sees an include the desktop compiles in.
        assert!(
            reads
                .iter()
                .any(|r| r.target == "app/src/lib/remote/rpc-vectors.json"),
            "scan missed the RPC vectors: {reads:#?}"
        );
        for r in &reads {
            if !tracked.contains(r.target.as_str()) {
                continue;
            }
            assert!(
                tauri(&[r.target.as_str()]),
                "{} reads {}, and a change to it does not run tauri-suites",
                r.at,
                r.target
            );
        }
    }

    /// A path built from `CARGO_MANIFEST_DIR` takes the literals of its `.join(` chain and no
    /// others: a tail expression with no `;` ends where the chain ends, never at the next `;`.
    #[test]
    fn a_manifest_dir_path_takes_only_its_join_chain() {
        let cases: &[(&str, &str, &[&str])] = &[
            (
                "a tail expression, then a statement that names a folder",
                "fn root() -> PathBuf {\n    Path::new(env!(\"CARGO_MANIFEST_DIR\"))\n        .join(\"../..\")\n        .canonicalize()\n        .expect(\"repository root\")\n}\nfn f() { g(\"crates\"); }\n",
                &[""],
            ),
            (
                "one statement",
                "let p = Path::new(env!(\"CARGO_MANIFEST_DIR\")).join(\"../b/seed.json\");",
                &["crates/b/seed.json"],
            ),
            (
                "a chain a variable ends",
                "let p = Path::new(env!(\"CARGO_MANIFEST_DIR\")).join(\"../b\").join(name).join(\"x.json\");",
                &["crates/b"],
            ),
            (
                "a message after the path",
                "read(Path::new(env!(\"CARGO_MANIFEST_DIR\")).join(\"../b/x.json\")).expect(\"the x\");",
                &["crates/b/x.json"],
            ),
            (
                "a concat! of the crate's folder, then a join",
                "let p = Path::new(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/../b\")).join(\"x.json\");",
                &["crates/b/x.json"],
            ),
            (
                "an argument after a concat! path",
                "open(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/../b\"), \"../changed\");",
                &["crates/b", "crates/changed"],
            ),
            (
                "a concat! joins its pieces with no folder between",
                "let p = concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/../b/x\", \".json\");",
                &["crates/b/x.json"],
            ),
            (
                "a PathBuf::from of the crate's folder, then a join",
                "let p = PathBuf::from(env!(\"CARGO_MANIFEST_DIR\")).join(\"../b\").join(\"x.json\");",
                &["crates/b/x.json"],
            ),
            (
                "a join on the result of a call around the path",
                "let p = wrap(Path::new(env!(\"CARGO_MANIFEST_DIR\"))).join(\"../b/x.json\");",
                &["unresolved crates/a"],
            ),
            (
                "an argument after the crate's own folder",
                "open(Path::new(env!(\"CARGO_MANIFEST_DIR\")), \"../changed\");",
                &["crates/changed"],
            ),
        ];
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("crates/a/src")).unwrap();
        let dirs = BTreeSet::from(["crates/a/".to_owned()]);
        for (name, src, want) in cases {
            std::fs::write(tmp.path().join("crates/a/src/lib.rs"), src).unwrap();
            let got: Vec<String> = out_of_tree_reads(tmp.path(), &dirs)
                .into_iter()
                .map(|r| {
                    if r.resolved {
                        r.target
                    } else {
                        format!("unresolved {}", r.target)
                    }
                })
                .collect();
            assert_eq!(got, *want, "{name}");
        }
    }

    /// A `../` literal that is only tested as text (an argument of `starts_with` and kin, a side
    /// of `==` or `!=`, a match pattern) is no read; a `../` literal handed to a read beside it
    /// still is.
    #[test]
    fn a_relative_literal_tested_as_text_is_no_read() {
        let cases: &[(&str, &str, &[&str])] = &[
            (
                "a starts_with in a match guard",
                "match f { \"script\" if s == \"..\" || s.starts_with(\"../\") => {} _ => {} }",
                &[],
            ),
            (
                "the other text tests",
                "let a = s.ends_with(\"../b\") || m.contains(\"../b\") || s.strip_prefix(\"../b\").is_some();",
                &[],
            ),
            (
                "either side of == and !=",
                "if p == \"../b/x.json\" || \"../b\" != p {}",
                &[],
            ),
            (
                "a match pattern",
                "let n = match p { \"../b\" | \"../c\" => 1, _ => 0 };",
                &[],
            ),
            (
                "a text test beside a read",
                "if s.starts_with(\"../\") { std::fs::read(\"../b/x.json\").unwrap(); }",
                &["crates/b/x.json"],
            ),
            (
                "a read through std::fs",
                "let s = std::fs::read_to_string(\"../b/x.json\");",
                &["crates/b/x.json"],
            ),
            (
                "a File::open",
                "let f = File::open(\"../b/x.json\");",
                &["crates/b/x.json"],
            ),
            (
                "a folder walk",
                "let d = std::fs::read_dir(\"../b\");",
                &["crates/b"],
            ),
            (
                "a Path the source joins and reads",
                "let p = Path::new(\"../b\").join(\"x.json\");",
                &["crates/b"],
            ),
            (
                "an include_str!",
                "const X: &str = include_str!(\"../../b/x.json\");",
                &["crates/b/x.json"],
            ),
        ];
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tmp.path().join("crates/a/src")).unwrap();
        let dirs = BTreeSet::from(["crates/a/".to_owned()]);
        for (name, src, want) in cases {
            std::fs::write(tmp.path().join("crates/a/src/lib.rs"), src).unwrap();
            let got: Vec<String> = out_of_tree_reads(tmp.path(), &dirs)
                .into_iter()
                .map(|r| r.target)
                .collect();
            assert_eq!(got, *want, "{name}");
        }
    }

    #[test]
    fn string_literals_skip_char_quotes_and_keep_escapes() {
        let lits: Vec<String> = string_literals(r#"let c = '"'; let s = "a\"b"; f("../x");"#)
            .into_iter()
            .map(|(_, s)| s)
            .collect();
        assert_eq!(lits, [r#"a\"b"#, "../x"]);
    }

    #[test]
    fn nightly_coverage_is_not_per_push() {
        assert!(!per_push_jobs().iter().any(|j| j.name == "coverage"));
        assert!(job("coverage").is_some());
    }

    #[test]
    fn deleted_automation_jobs_are_not_registered() {
        for name in ["dependency-guard", "upstream-advisories"] {
            assert!(job(name).is_none(), "obsolete job {name}");
        }
    }

    #[test]
    fn normalize_refuses_escape() {
        assert_eq!(
            normalize(Path::new("app/src-tauri/../../crates/x")).unwrap(),
            PathBuf::from("crates/x")
        );
        assert!(normalize(Path::new("../outside")).is_err());
    }
}
