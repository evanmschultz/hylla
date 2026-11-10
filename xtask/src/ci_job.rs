//! `cargo xtask ci-job <name>`: every hosted CI job's checks as a local entry point.
//!
//! The workflow YAML keeps only runner setup and calls these entry points, so a contributor runs
//! byte-for-byte what GitHub runs before spending runner minutes on it. `workflow_drift` fails the
//! lint job if a workflow job stops calling its entry point or runs checks of its own. The one
//! job that cannot call its entry point says so in its registration ([`Hosted::InlineScript`]).
//!
//! Which jobs a change runs is the gate map's answer (`gate_map::HOSTED`, DL-676 item 1): the
//! workflow's `changes` job asks `cargo xtask gate-plan --github-output`, and `ci-job changed` asks
//! the same map locally, so no second list exists.

use std::collections::BTreeSet;
use std::ffi::OsString;
#[cfg(test)]
use std::path::Component;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::{
    COVERAGE_FLOOR, act, action_pins, advisory_ignores, case_guard, dep_hygiene, dependency_guard,
    env_guard, exact_pins, fmt_gate, foundation, gate_map, licences, prepush, test_doubles_guard,
    tree_leaks, workflow_drift,
};

pub const CI_WORKFLOW: &str = ".github/workflows/ci.yml";
pub const COVERAGE_WORKFLOW: &str = ".github/workflows/coverage.yml";
pub const SECURITY_WORKFLOW: &str = ".github/workflows/security.yml";
pub const DEPENDENCY_GUARD_WORKFLOW: &str = ".github/workflows/dependency-guard.yml";
/// The one workflow that publishes rather than checks: it owes no `ci-job` entry point, and it is
/// the only one whose token may hold a write scope.
pub const RELEASE_WORKFLOW: &str = ".github/workflows/release.yml";
/// Opens an issue when a scheduled run fails. It checks out and runs no repository code, so it
/// owes no entry point, and its token writes issues and nothing else.
pub const SCHEDULED_FAILURE_WORKFLOW: &str = ".github/workflows/scheduled-failure.yml";
/// The weekly read of upstream repository advisories that no advisory database holds.
pub const UPSTREAM_ADVISORIES_WORKFLOW: &str = ".github/workflows/upstream-advisories.yml";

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
/// The build-only job a merge into main runs to warm the shared cache (DL-676 item 7).
pub const CACHE_WARM_WORKFLOW: &str = ".github/workflows/cache-warm.yml";
/// The workflow job that asks the gate map which jobs a pull request runs. A meta job, not a
/// check.
pub const SELECTOR_JOB: &str = "changes";
/// The workflow job that rolls every job's result into one required check, so a job the map
/// skipped never blocks a merge and a failed or cancelled one always does (DL-676 item 6).
pub const ROLLUP_JOB: &str = "ci-result";
/// The roll-up's one script: every result of `needs` must be success or skipped. A failed
/// `changes` job is among them, so a selector that failed fails the roll-up.
pub const ROLLUP_SCRIPT: &str = "echo \"results: $RESULTS\"\n\
     for r in $RESULTS; do\n  \
     case \"$r\" in success|skipped) ;; *) echo \"a job ended $r\"; exit 1 ;; esac\n\
     done";
/// The env line feeding [`ROLLUP_SCRIPT`].
pub const ROLLUP_RESULTS: &str = "RESULTS: ${{ join(needs.*.result, ' ') }}";
/// The packages the hosted `test` job runs, as `gate-plan --github-output` writes them: names
/// separated by spaces, or `--workspace`. Unset or empty runs the whole workspace, so a missing
/// selection never narrows a run.
pub const TEST_PACKAGES_ENV: &str = "XTASK_CI_TEST_PACKAGES";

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
}

pub struct Tool {
    pub what: &'static str,
    pub probe: Probe,
    pub hint: &'static str,
}

/// How the hosted job reaches the checks its entry point runs.
#[derive(Clone, Copy)]
pub enum Hosted {
    /// Runner setup, then one `cargo xtask ci-job <name>` step.
    EntryPoint,
    /// One inline script and nothing else. For a job that judges a pull request and so must never
    /// run code from it: calling the entry point takes a checkout and a build of that branch. The
    /// function returns what is wrong with the script, which is how `workflow_drift` holds it to
    /// the rule the entry point runs.
    InlineScript(fn(&str) -> Vec<String>),
}

pub struct Job {
    pub name: &'static str,
    pub workflow: &'static str,
    pub host: Host,
    pub hosted: Hosted,
    /// Part of `all` and `changed`. Nightly coverage is run by name only: an instrumented build is
    /// a third artifact tree nobody should pay for on every push. The dependency guard is too: it
    /// judges a pull request, a local run stands as the maintainer and cannot go red, and act has
    /// no pull request to ask the API about.
    pub per_push: bool,
    pub tools: &'static [Tool],
}

impl Job {
    /// The `GITHUB_OUTPUT` key: expressions cannot dereference a hyphenated output with `.`.
    pub fn output_key(&self) -> String {
        self.name.replace('-', "_")
    }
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
    hint: "install cargo-deny 0.20.2 (the version the workflows pin): \
           cargo install --locked cargo-deny@0.20.2",
};

/// Reports, not Runs: a different cargo-shear version can find different things, so a local run
/// with one judges something other than CI does.
const CARGO_SHEAR: Tool = Tool {
    what: "cargo-shear",
    probe: Probe::Reports("cargo", &["shear", "--version"], "Version: 1.14.0"),
    hint: "install cargo-shear 1.14.0 (the version .github/workflows/ci.yml pins): \
           cargo install --locked cargo-shear --version =1.14.0",
};

/// The dev tooling's Python, pinned exactly (DL-533 item 1): the version every `python-version:`
/// in ci.yml installs. Reports, not OnPath: a suite green under another interpreter proves
/// nothing about CI's.
pub const PYTHON: Tool = Tool {
    what: "python3 3.14.10",
    probe: Probe::Reports("python3", &["--version"], "Python 3.14.10"),
    hint: "install CPython 3.14.10, the version .github/workflows/ci.yml pins (DL-533), and put \
           it first on PATH as python3",
};

/// The crates the Tauri suites build, each with the `CARGO_TARGET_DIR` suffix that keeps it off
/// the workspace's artifacts. Both are excluded from the workspace, so every `--workspace` tool
/// is blind to them and whatever reaches them has to name them here.
pub const TAURI_MANIFESTS: &[(&str, &str)] = &[
    ("mobile/src-tauri/Cargo.toml", "-mobile"),
    ("app/src-tauri/Cargo.toml", "-tauri"),
];

/// Each [`TAURI_MANIFESTS`] entry's formatting check, in the same order, behind the rustfmt proof.
/// A task takes only the root, so each manifest needs its own; the length is the manifests' own,
/// so adding a manifest without its check does not compile.
const TAURI_FMT: [fn(&Path) -> Result<()>; TAURI_MANIFESTS.len()] = [
    |root| fmt_gate::check_manifest(root, TAURI_MANIFESTS[0].0),
    |root| fmt_gate::check_manifest(root, TAURI_MANIFESTS[1].0),
];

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

pub const JOBS: &[Job] = &[
    Job {
        name: "lint",
        workflow: CI_WORKFLOW,
        host: Host::Any,
        hosted: Hosted::EntryPoint,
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
        ],
    },
    Job {
        name: "frontend-static",
        workflow: CI_WORKFLOW,
        host: Host::Any,
        hosted: Hosted::EntryPoint,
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
        workflow: CI_WORKFLOW,
        host: Host::Any,
        hosted: Hosted::EntryPoint,
        per_push: true,
        tools: &[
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
            Tool {
                what: "mobile/node_modules/.bin/vitest",
                probe: Probe::File("mobile/node_modules/.bin/vitest"),
                hint: "cd mobile && pnpm install --frozen-lockfile",
            },
            Tool {
                what: "python3",
                probe: Probe::OnPath(&["python3"]),
                hint: "install Python 3; the lanes declare and pair suites run on it",
            },
        ],
    },
    // `per_push: true` blocks a push while an advisory is open, which is the tier working. An open
    // advisory is answered by the dependency bump, never by demoting the tier that found it.
    Job {
        name: "deps-security",
        workflow: SECURITY_WORKFLOW,
        host: Host::Any,
        hosted: Hosted::EntryPoint,
        per_push: true,
        tools: &[
            Tool {
                what: "osv-scanner",
                probe: Probe::Runs("osv-scanner", &["--version"]),
                hint: "install osv-scanner 2.6.0 (the version .github/workflows/security.yml \
                       pins): brew install osv-scanner, or \
                       https://github.com/google/osv-scanner/releases",
            },
            CARGO_DENY,
        ],
    },
    Job {
        name: TEST,
        workflow: CI_WORKFLOW,
        host: Host::Any,
        hosted: Hosted::EntryPoint,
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
                hint: "npm install -g typescript@7 (the version .github/actions/language-servers \
                       installs), and put it ahead of any older tsc on PATH",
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
        workflow: CI_WORKFLOW,
        host: Host::MacOs,
        hosted: Hosted::EntryPoint,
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
    // The browser tier (DL-676 item 3) against the real devserver, which `app/playwright.config.ts`
    // builds, seeds with `fixtures/e2e-seed` through the real ingest and starts. A pull request
    // runs one WebKit project (DL-716 item 3); the whole matrix is `e2e-full`, below.
    Job {
        name: E2E,
        workflow: CI_WORKFLOW,
        host: Host::Any,
        hosted: Hosted::EntryPoint,
        per_push: true,
        tools: E2E_TOOLS,
    },
    // By name only: every other night (DL-741), on dispatch, and called by the release before it
    // publishes. A local run of the whole matrix is `GATE_HEAVY=e2e` (`pnpm test:e2e`), once per
    // batch (DL-683).
    Job {
        name: E2E_FULL,
        workflow: E2E_FULL_WORKFLOW,
        host: Host::Any,
        hosted: Hosted::EntryPoint,
        per_push: false,
        tools: E2E_TOOLS,
    },
    Job {
        name: "coverage",
        workflow: COVERAGE_WORKFLOW,
        host: Host::Any,
        hosted: Hosted::EntryPoint,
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
    // By name only: a merge into main runs it, and a local run would only build.
    Job {
        name: CACHE_WARM,
        workflow: CACHE_WARM_WORKFLOW,
        host: Host::Any,
        hosted: Hosted::EntryPoint,
        per_push: false,
        tools: &[NEXTEST],
    },
    Job {
        name: dependency_guard::JOB,
        workflow: DEPENDENCY_GUARD_WORKFLOW,
        host: Host::Any,
        hosted: Hosted::InlineScript(dependency_guard::script_problems),
        per_push: false,
        tools: &[],
    },
    // By name only: it reads GitHub's API, and an advisory published upstream is answered by the
    // dependency bump on its own schedule, not by blocking an unrelated push.
    Job {
        name: UPSTREAM_ADVISORIES,
        workflow: UPSTREAM_ADVISORIES_WORKFLOW,
        host: Host::Any,
        hosted: Hosted::EntryPoint,
        per_push: false,
        tools: &[
            PYTHON,
            Tool {
                what: "gh",
                probe: Probe::Runs("gh", &["--version"]),
                hint: "install the GitHub CLI and sign in (gh auth login), or set GH_TOKEN",
            },
        ],
    },
];

/// The job that reads upstream repository advisories.
pub const UPSTREAM_ADVISORIES: &str = "upstream-advisories";
/// The build-only job on main.
pub const CACHE_WARM: &str = "cache-warm";
/// The hosted browser tier on a pull request: one WebKit project (DL-716 item 3).
pub const E2E: &str = "e2e";
/// The whole browser matrix: every other night (DL-741), on dispatch, and before a release
/// publishes (DL-716 item 3).
pub const E2E_FULL: &str = "e2e-full";
pub const E2E_FULL_WORKFLOW: &str = ".github/workflows/e2e-full.yml";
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
const E2E_SETUP_CONFIGS: [&str; 2] = [
    "tests/fixtures/vite-warm-entry/controls.config.ts",
    "tests/fixtures/vite-warm-entry/expiry.config.ts",
];

/// The configs retry a failed test once when `CI` is set, and Playwright exits 0 when the retry
/// passes, so a hosted run would turn a flake silently green. With this flag the run still names
/// the test "flaky" and exits 1 (measured on 1.61.1: exit 0 without it, 1 with it). A flake is
/// named, carded and fixed, never passed (DL-600). The retry stays: it is what tells a flake from
/// a test that fails every time.
const E2E_FAIL_ON_FLAKY: &str = "--fail-on-flaky-tests";

/// How many hosted jobs a pull request's e2e run is split across. One: `webkit-1280x800` measured
/// about 20 minutes of test time against about 10.5 minutes of fixed setup per shard, so a second
/// shard would add a setup's runner-minutes and not shorten the pull request, whose test job
/// already takes longer. `workflow_drift` holds ci.yml's shard list and each shard's
/// [`E2E_SHARD_ENV`] to this number.
pub const E2E_SHARDS: u32 = 1;

/// How many hosted jobs the whole matrix ([`E2E_FULL`]) is split across. One 2-core runner cannot
/// finish it inside a job's time limit; each shard is its own runner, and together they still run
/// every test of every config. `workflow_drift` holds e2e-full.yml's shard list to this number.
pub const E2E_FULL_SHARDS: u32 = 6;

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
fn shard_value(var: &str, value: Option<&str>) -> std::result::Result<Option<(u32, u32)>, String> {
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

/// How many hosted jobs the test tier's run is split across. Unsplit, the workspace's nextest run
/// on a 4-core hosted runner passed `.config/nextest.toml`'s 20-minute global timeout: 7122 of
/// 8552 tests ran in 1200 s, so the whole run needs about 1440 s. Three shards put each near
/// 480 s, well inside the timeout; a shard that nears it takes another shard, never a larger
/// timeout. `workflow_drift` holds ci.yml's shard list and each shard's [`TEST_SHARD_ENV`] to
/// this number.
pub const TEST_SHARDS: u32 = 3;

/// The one shard a hosted test job runs, as `<index>/<total>`; nextest gets it as
/// `--partition hash:<index>/<total>`. Unset or empty runs every test unsharded, as a local
/// `ci-job test` and the gate want.
pub const TEST_SHARD_ENV: &str = "XTASK_CI_TEST_SHARD";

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
fn test_job_steps(root: &Path, packages: Option<&str>, shard: Option<&str>) -> Vec<Step> {
    match shard_value(TEST_SHARD_ENV, shard) {
        Ok(shard) => test_steps(root, test_scope(packages), shard),
        Err(_) => vec![task("test shard", test_shard_refused)],
    }
}

/// The frontend unit job's entry point.
pub const FRONTEND_UNIT: &str = "frontend-unit";

/// How many hosted jobs the frontend unit tier is split across. Unsplit, app's vitest alone ran
/// past the job's 35-minute limit on a 4-core hosted runner, so mobile's suite and the lanes suites
/// never started. Each shard runs a third of app's spec files (vitest splits by file); the first
/// also runs mobile's suite and the lanes suites. `workflow_drift` holds ci.yml's shard list and
/// each shard's [`FRONTEND_UNIT_SHARD_ENV`] to this number.
pub const FRONTEND_UNIT_SHARDS: u32 = 3;

/// The one shard a hosted frontend unit job runs, as `<index>/<total>` (vitest's `--shard` form).
/// Unset or empty runs every suite unsharded, as a local `ci-job frontend-unit` and the gate want.
pub const FRONTEND_UNIT_SHARD_ENV: &str = "XTASK_CI_FRONTEND_UNIT_SHARD";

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

/// The frontend unit job's steps for `shard`; `None` runs every suite whole.
///
/// `vitest run`, never watch mode: watch waits for input and a CI step would hang. Run from each
/// project dir so vitest finds that project's config. `--allowOnly=false` because vitest's default
/// is `!process.env.CI`: unset locally, a stray `.only` narrows the suite to itself and the local
/// verdict disagrees with the hosted one. Independent, so a red project cannot hide another's
/// verdict. vitest refuses a shard count above the file count, so a shard can never run nothing.
fn frontend_unit_steps(root: &Path, shard: Option<(u32, u32)>) -> Vec<Step> {
    let first = shard.is_none_or(|(i, _)| i == 1);
    let vitest = VITEST_PROJECTS.iter().filter_map(|p| {
        let split = *p == FRONTEND_UNIT_SPLIT_PROJECT;
        let mut args = vec!["run".to_owned(), "--allowOnly=false".to_owned()];
        match shard {
            Some((i, n)) if split => args.push(format!("--shard={i}/{n}")),
            Some(_) if !first => return None,
            _ => {}
        }
        let dir = root.join(p);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        Some(in_dir(
            cmd(root, dir.join("node_modules/.bin/vitest"), &args),
            dir,
        ))
    });
    std::iter::once(task("vitest projects", vitest_projects_check))
        .chain(vitest)
        .chain(first.then(|| task("lanes declare and pair suites", lanes_suites_check)))
        .map(independent)
        .collect()
}

/// The script the hosted e2e job mirrors without the pnpm indirection.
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

/// The hosted e2e jobs and the warm build against what the app declares: the full job against
/// `pnpm test:e2e`'s script, the pull request's project against the Playwright config, and the
/// warm build against the config's builds. In `ci-job lint` (workflow drift), because a change to
/// any of these files is front end, which runs no xtask test locally or on the pull request
/// (DL-440).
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

/// The foundation ratchet's build, as the test job's `foundation_locked` run makes it
/// ([`foundation::BUILD_ARGS`] and its `--locked`), and no run: its `-p` with `--all-features`
/// resolves another feature set than [`TEST_BUILD`], so only this build warms its units.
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
        env: Vec<(&'static str, &'static str)>,
    },
    Task(fn(&Path) -> Result<()>),
}

struct Step {
    label: String,
    action: Action,
    /// Whether the steps after it still run when it fails. A step that only reports on state
    /// another step cannot change hides the rest of the job by stopping it.
    independent: bool,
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
        },
        independent: false,
    }
}

/// `step` with `key=value` in its child's environment, shown in its label so a log says what ran.
fn with_env(mut step: Step, key: &'static str, value: &'static str) -> Step {
    if let Action::Cmd { env, .. } = &mut step.action {
        env.push((key, value));
        step.label = format!("{key}=\"{value}\" {}", step.label);
    }
    step
}

fn task(label: &str, f: fn(&Path) -> Result<()>) -> Step {
    Step {
        label: label.to_owned(),
        action: Action::Task(f),
        independent: false,
    }
}

fn independent(mut step: Step) -> Step {
    step.independent = true;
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
        let mut dir: OsString = base;
        dir.push(suffix);
        *target_dir = Some(PathBuf::from(dir));
    }
    step
}

fn foundation_locked(root: &Path) -> Result<()> {
    foundation::check(root, &["--locked".to_owned()])
}

fn bans_files(root: &Path) -> Result<()> {
    dep_hygiene::bans_files_check(root)
}

/// Lint's whole-workspace clippy. The local gate runs `lint` without it
/// ([`LINT_NO_CLIPPY`]) and runs the same clippy as its own `clippy` tier only when the change
/// reaches a workspace package (DL-440); hosted CI runs it always.
const WORKSPACE_CLIPPY: &[&str] = &[
    "clippy",
    "--all-targets",
    "--all-features",
    "--workspace",
    "--",
    "-D",
    "warnings",
];

/// The rustdoc check: every intra-doc link resolves, private ones included, since these docs are
/// written for whoever maintains the code. Linking a private item is allowed: rustdoc still warns
/// on it under `--document-private-items`, and the link is checked all the same. The local gate's
/// recipe (`docs/constitution/gate.md`) states the same flags, and a test holds the two together.
pub(crate) const RUSTDOC_FLAGS: &str =
    "-D warnings --document-private-items -A rustdoc::private_intra_doc_links";

/// Lint's whole-workspace rustdoc check, run under [`RUSTDOC_FLAGS`] with every feature, as its
/// clippy is: a link behind a feature or `cfg` breaks only in the build that turns it on.
const WORKSPACE_DOC: &[&str] = &[
    "doc",
    "--locked",
    "--workspace",
    "--all-features",
    "--no-deps",
];

/// `ci-job lint-no-clippy`: every `lint` step but its two whole-workspace builds,
/// [`WORKSPACE_CLIPPY`] and [`WORKSPACE_DOC`]. The local gate runs each over the reached packages
/// instead, in its `clippy` and `doctests` tiers.
pub const LINT_NO_CLIPPY: &str = "lint-no-clippy";

fn is_workspace_build(s: &Step) -> bool {
    matches!(&s.action, Action::Cmd { program, args, .. }
        if program.as_os_str() == "cargo"
            && [WORKSPACE_CLIPPY, WORKSPACE_DOC]
                .iter()
                .any(|build| args.iter().map(String::as_str).eq(build.iter().copied())))
}

/// The lint steps that format, build or run suites, after the manifest-only guards.
fn lint_build_steps(root: &Path) -> Vec<Step> {
    vec![
        // A Task, not a `cargo fmt` command: exit status alone cannot tell a clean tree from a
        // rustfmt that never ran, and both are exit 0 (fmt_gate).
        task("cargo fmt --all -- --check", fmt_gate::check),
        cmd(root, "cargo", WORKSPACE_CLIPPY),
        with_env(
            cmd(root, "cargo", WORKSPACE_DOC),
            "RUSTDOCFLAGS",
            RUSTDOC_FLAGS,
        ),
        // The `.claude/tools` suites are not here: they drive this Mac's lanes and devices, so
        // the local gate runs them (`cargo xtask tool-suites`, DL-533 item 5).
        // The hook that keeps cargo builds on the scratch volume; a refusal nothing runs is
        // a refusal that has quietly stopped firing.
        cmd(
            root,
            "python3",
            &["-B", ".claude/hooks/cargo_target_guard_test.py"],
        ),
        // The hook that keeps API keys out of commands and process listings.
        cmd(
            root,
            "python3",
            &["-B", ".claude/hooks/secret_guard_test.py"],
        ),
    ]
    .into_iter()
    .chain(
        HOOK_GUARD_SUITES
            .iter()
            .map(|suite| cmd(root, "python3", &["-B", suite])),
    )
    .collect()
}

/// The remaining guards' suites: each refusal is one no other gate re-checks. The first proves a
/// crashing PreToolUse guard denies, since Claude Code runs a call whose hook exits 1. The
/// `.githooks/` suites drive the commit hook through real `git commit`s.
const HOOK_GUARD_SUITES: [&str; 15] = [
    ".claude/hooks/fail_closed_test.py",
    ".claude/hooks/app_control_guard_test.py",
    ".claude/hooks/subagent_gate_test.py",
    ".claude/hooks/board_write_guard_test.py",
    ".claude/hooks/lane_mint_guard_test.py",
    ".claude/hooks/queue_guard_regression_test.py",
    ".claude/hooks/queue_guard_test.py",
    ".claude/hooks/rg_replace_guard_test.py",
    ".claude/hooks/interpreter_heredoc_guard_test.py",
    ".claude/hooks/tcc_guard_test.py",
    ".claude/hooks/signal_guard_test.py",
    // The shared shell reader itself: one parser eight hooks import, so a
    // defect here is a defect in eight hooks at once.
    ".claude/hooks/shell_words_test.py",
    ".githooks/commit_fmt_guard_test.py",
    ".githooks/image_location_guard_test.py",
    ".githooks/image_location_guard_e2e_test.py",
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
            } => Some(serde_json::json!({
                "program": program, "args": args, "cwd": cwd,
                "target_dir": target_dir, "env": env,
            })),
            Action::Task(_) => None,
        })
        .collect();
    serde_json::json!(commands)
}

/// A merge run takes its package selection from the gate map, never the caller's environment.
fn steps_with_packages(job: &Job, root: &Path, mapped_packages: Option<&str>) -> Vec<Step> {
    match job.name {
        "lint" => {
            let mut out = vec![
                task("workflow drift", workflow_drift::check),
                task("action pins", action_pins::check),
                // With the advisory ignores: `deps-security` is the tier an ignore silences, and an
                // ignore no date governs is the one nobody re-reads.
                task("advisory ignores", advisory_ignores::check),
                task("case collisions", case_guard::check),
                task("env-guard", env_guard::check),
                task("test-doubles-guard", test_doubles_guard::check),
                // Here rather than only in `cargo xtask ci`: this job's filter is
                // Always, so it is the one tier that sees a package.json-only
                // change, and the FE half of the rule is unguarded anywhere else.
                task("exact-pins", exact_pins::check),
            ];
            // Unused and duplicate dependencies (DL-401), every graph. Independent: each reads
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
            Ok(shard) => frontend_unit_steps(root, shard),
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
            // `--config` and `--manifest-path` are cargo-deny's own options, so both precede
            // `check`; after it they parse as the WHICH positional and the run dies on usage.
            // Bans are named out: duplicates are judged per graph by `lint` (dep_hygiene), and
            // deny.toml carries no `[bans]`, whose defaults would warn on every duplicate here.
            for m in DENY_MANIFESTS {
                out.push(cmd(
                    root,
                    "cargo",
                    &[
                        "deny",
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
        ),
        CACHE_WARM => [&TEST_BUILD[..], &FOUNDATION_BUILD[..], &XTASK_BUILD[..]]
            .into_iter()
            .chain(E2E_BINARY_BUILDS)
            .map(|args| cmd(root, "cargo", args))
            .collect(),
        E2E | E2E_FULL => match e2e_shard(std::env::var(E2E_SHARD_ENV).ok().as_deref()) {
            Ok(shard) if job.name == E2E => e2e_steps(root, shard, E2eScope::PullRequest),
            Ok(shard) => e2e_steps(root, shard, E2eScope::Full),
            Err(_) => vec![task("e2e shard", e2e_shard_refused)],
        },
        // fmt, clippy and the rustdoc check here and nowhere else: the lint job's are `--workspace`,
        // which cannot see a workspace-excluded manifest, so deleting a Tauri crate's composition
        // call leaves a dead `run()` and a green suite. They ride this job because this job
        // already builds both trees.
        "tauri-suites" => {
            // The pty daemon tests build `hylla-sessions` from the root workspace with
            // `--frozen`, so the root lock's crates must already be here; the Tauri manifests
            // fetch only their own.
            let mut out = vec![cmd(
                root,
                "cargo",
                &["fetch", "--locked", "--manifest-path", "Cargo.toml"],
            )];
            for ((manifest, suffix), fmt) in TAURI_MANIFESTS.iter().zip(TAURI_FMT) {
                let fmt = task(
                    &format!("cargo fmt --manifest-path {manifest} -- --check"),
                    fmt,
                );
                out.push(fmt);
                let lint = &[
                    "clippy",
                    "--locked",
                    "--manifest-path",
                    manifest,
                    "--all-targets",
                    "--",
                    "-D",
                    "warnings",
                ][..];
                out.push(with_sibling_target(cmd(root, "cargo", lint), suffix));
                let doc = &["doc", "--locked", "--manifest-path", manifest, "--no-deps"][..];
                out.push(with_sibling_target(
                    with_env(cmd(root, "cargo", doc), "RUSTDOCFLAGS", RUSTDOC_FLAGS),
                    suffix,
                ));
                for tail in [&["--no-run"][..], &["--no-fail-fast"][..]] {
                    let mut args = vec!["nextest", "run", "--locked", "--manifest-path", manifest];
                    args.extend_from_slice(tail);
                    out.push(with_sibling_target(cmd(root, "cargo", &args), suffix));
                }
            }
            out.push(task("tree leaks", tree_leaks::check));
            out
        }
        "coverage" => {
            let floor = COVERAGE_FLOOR.to_string();
            vec![
                // One step by tool constraint: llvm-cov rejects `--no-report` with `--no-run`.
                cmd(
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
                ),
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
        dependency_guard::JOB => vec![task("dependency guard", dependency_guard::check)],
        // The declared repositories live in `.github/upstream-advisories.toml`, not here.
        UPSTREAM_ADVISORIES => vec![cmd(
            root,
            "python3",
            &["-B", ".claude/tools/upstream_advisories.py", "check"],
        )],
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

/// The test job's steps for `scope` (`None`: the whole workspace). A narrowed scope builds the
/// whole workspace and runs its packages alone, a package without tests being a warning rather
/// than a failure, and the foundation ratchet only when the scope names its package.
///
/// `shard` (`None`: unsharded) runs that hashed partition of the selected tests. nextest assigns
/// each test to one bucket by a hash of its binary id and name, after the filters, so the shards
/// together run every selected test exactly once. Each shard builds the whole workspace, as the
/// cache-warm job does, so each restores the same cached units. The foundation ratchet is no
/// nextest partition, so it runs whole on the first shard only.
fn test_steps(root: &Path, scope: Option<Vec<String>>, shard: Option<(u32, u32)>) -> Vec<Step> {
    let partition = shard.map(|(i, n)| format!("hash:{i}/{n}"));
    let partitioned = |args: &[&str]| -> Vec<String> {
        let mut a: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
        if let Some(p) = &partition {
            a.push("--partition".to_owned());
            a.push(p.clone());
        }
        a
    };
    let run = |args: Vec<String>| {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        cmd(root, "cargo", &args)
    };
    let first = shard.is_none_or(|(i, _)| i == 1);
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
    if scope.is_none() {
        out.push(cmd(root, "cargo", &TEST_BUILD));
        out.push(run(partitioned(&[
            "nextest",
            "run",
            "--locked",
            "--all-features",
            "--workspace",
            "--exclude",
            foundation::PACKAGE,
            "--no-fail-fast",
        ])));
    } else if let Some(filter) = gate_map::package_filterset(&packages) {
        // The build is the whole workspace's, as the cache-warm job makes it, so a pull request
        // reuses main's cached units; the filterset runs only the selected packages. A small
        // selection can leave a shard no test, which `--no-tests=warn` already allows.
        out.push(cmd(root, "cargo", &TEST_BUILD));
        out.push(run(partitioned(&[
            "nextest",
            "run",
            "--locked",
            "--all-features",
            "--workspace",
            "-E",
            &filter,
            "--no-tests=warn",
            "--no-fail-fast",
        ])));
    }
    if foundation_runs && first {
        // Red by design until the founding ingest lands; the verdict is the known-red ratchet.
        out.push(task("foundation known-red ratchet", foundation_locked));
    }
    out.push(task("tree leaks", tree_leaks::check));
    out
}

/// Entry point for `cargo xtask ci-job <args>`.
pub fn run(root: &Path, args: &[String]) -> Result<()> {
    match args.first().map(String::as_str) {
        Some("all") => run_jobs(root, &per_push_jobs(), &[]),
        Some("changed") => changed(root, &args[1..]),
        Some(LINT_NO_CLIPPY) => run_jobs_keeping(
            root,
            &[job("lint").expect("lint is registered")],
            &[],
            &|s| !is_workspace_build(s),
        ),
        Some("pre-push") => prepush::run(root),
        Some("act") => act_only(root, &args[1..]),
        Some("release-check") => release_check(root),
        Some("list") => {
            for j in JOBS {
                println!(
                    "{:<16} {}{}",
                    j.name,
                    j.workflow,
                    if j.per_push { "" } else { "  (by name only)" }
                );
            }
            Ok(())
        }
        Some(name) => match job(name) {
            Some(j) => run_jobs(root, &[j], &[]),
            None => bail!("unknown ci-job '{name}'.\n{}", usage()),
        },
        None => bail!("{}", usage()),
    }
}

fn usage() -> String {
    let names: Vec<_> = JOBS.iter().map(|j| j.name).collect();
    format!(
        "usage: cargo xtask ci-job <{}|all|changed [--base <rev>] [--with-act]|act [<job>...]\
         |lint-no-clippy|pre-push|release-check|list>",
        names.join("|")
    )
}

pub(crate) fn per_push_jobs() -> Vec<&'static Job> {
    JOBS.iter().filter(|j| j.per_push).collect()
}

fn host_skip(job: &Job) -> Option<String> {
    match job.host {
        Host::MacOs if std::env::consts::OS != "macos" => Some(format!(
            "needs macOS (Tauri's Apple WebKit targets); this host is {}. \
             Hosted CI still runs it",
            std::env::consts::OS
        )),
        _ => None,
    }
}

enum Verdict {
    Pass,
    Fail(String),
    Skip(String),
    NotSelected(String),
}

/// Runs `jobs` in order: prerequisites for every runnable job first, then each job's steps, a
/// job stopping at its first failed step as a hosted job does. Jobs continue past a failed job so
/// one run reports every red, and the summary's `CI_JOB_RESULT` token is the verdict.
fn run_jobs(
    root: &Path,
    jobs: &[&'static Job],
    not_selected: &[(&'static Job, String)],
) -> Result<()> {
    run_jobs_keeping(root, jobs, not_selected, &|_| true)
}

/// [`run_jobs`], running only the steps `keep` admits.
fn run_jobs_keeping(
    root: &Path,
    jobs: &[&'static Job],
    not_selected: &[(&'static Job, String)],
    keep: &dyn Fn(&Step) -> bool,
) -> Result<()> {
    run_jobs_results(root, jobs, not_selected, keep, None).map(|_| ())
}

/// Keeps process substitution outside planning, internal checks and completion evidence.
struct CommandRunner<'a> {
    status: &'a mut dyn FnMut(&mut Command) -> std::io::Result<std::process::ExitStatus>,
    output: &'a mut dyn FnMut(&mut Command) -> std::io::Result<std::process::Output>,
}

fn run_jobs_results(
    root: &Path,
    jobs: &[&'static Job],
    not_selected: &[(&'static Job, String)],
    keep: &dyn Fn(&Step) -> bool,
    mapped_packages: Option<&str>,
) -> Result<Vec<(String, Verdict)>> {
    run_jobs_results_with(
        root,
        jobs,
        not_selected,
        keep,
        mapped_packages,
        &mut CommandRunner {
            status: &mut Command::status,
            output: &mut Command::output,
        },
    )
}

fn run_jobs_results_with(
    root: &Path,
    jobs: &[&'static Job],
    not_selected: &[(&'static Job, String)],
    keep: &dyn Fn(&Step) -> bool,
    mapped_packages: Option<&str>,
    runner: &mut CommandRunner<'_>,
) -> Result<Vec<(String, Verdict)>> {
    run_jobs_reusing_with(
        root,
        jobs,
        not_selected,
        keep,
        mapped_packages,
        runner,
        None,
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
        let Action::Cmd {
            program,
            args,
            cwd,
            target_dir,
            env,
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

fn run_jobs_reusing_with(
    root: &Path,
    jobs: &[&'static Job],
    not_selected: &[(&'static Job, String)],
    keep: &dyn Fn(&Step) -> bool,
    mapped_packages: Option<&str>,
    runner: &mut CommandRunner<'_>,
    mut reuse: Option<&mut RecipeReuse>,
) -> Result<Vec<(String, Verdict)>> {
    let mut plan: Vec<(&Job, Option<String>)> = jobs.iter().map(|j| (*j, host_skip(j))).collect();
    plan.sort_by_key(|(j, _)| JOBS.iter().position(|k| k.name == j.name));

    let mut missing: Vec<String> = Vec::new();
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
                missing.push(format!(
                    "  missing {} (needed by {})\n      install: {}",
                    tool.what,
                    users.join(", "),
                    tool.hint
                ));
            }
        }
    }
    if !missing.is_empty() {
        eprintln!("\x1b[31mci-job: prerequisites missing; nothing was run:\x1b[0m");
        for m in &missing {
            eprintln!("{m}");
        }
        println!("CI_JOB_RESULT: FAIL (prerequisites)");
        bail!("{} ci-job prerequisite(s) missing", missing.len());
    }

    let mut results: Vec<(&str, Verdict)> = Vec::new();
    for (j, skip) in plan {
        if let Some(why) = skip {
            println!("\n\x1b[33m■ ci-job {}: SKIP — {why}\x1b[0m", j.name);
            results.push((j.name, Verdict::Skip(why)));
            continue;
        }
        println!("\n\x1b[1m■ ci-job {}\x1b[0m", j.name);
        let kept: Vec<Step> = match mapped_packages {
            Some(packages) => steps_with_packages(j, root, Some(packages)),
            None => steps(j, root),
        }
        .into_iter()
        .filter(|s| keep(s))
        .collect();
        let verdict = if kept.is_empty() {
            Verdict::Fail("no admitted steps; empty filtering cannot prove a job".to_owned())
        } else {
            let uncovered: Vec<_> = kept
                .into_iter()
                .filter(|step| {
                    !reuse
                        .as_deref_mut()
                        .is_some_and(|r| r.covers(root, j.name, step))
                })
                .collect();
            match run_steps_with(root, &uncovered, runner) {
                Ok(()) => Verdict::Pass,
                Err(e) => Verdict::Fail(format!("{e:#}")),
            }
        };
        results.push((j.name, verdict));
    }
    for (j, why) in not_selected {
        results.push((j.name, Verdict::NotSelected(why.clone())));
    }

    println!("\nci-job summary:");
    let mut failed = 0;
    for (name, v) in &results {
        match v {
            Verdict::Pass => println!("  PASS          {name}"),
            Verdict::Fail(e) => {
                failed += 1;
                println!(
                    "  FAIL          {name} — {}",
                    e.lines().next().unwrap_or("")
                );
            }
            Verdict::Skip(why) => println!("  SKIP          {name} — {why}"),
            Verdict::NotSelected(why) => println!("  NOT SELECTED  {name} — {why}"),
        }
    }
    let skipped = results
        .iter()
        .filter(|(_, v)| matches!(v, Verdict::Skip(_)))
        .count();
    if failed > 0 {
        println!("CI_JOB_RESULT: FAIL ({failed} failed)");
        bail!("{failed} ci-job(s) failed");
    }
    if skipped > 0 {
        println!("CI_JOB_RESULT: PASS ({skipped} SKIPPED — named above; not a pass for those)");
    } else {
        println!("CI_JOB_RESULT: PASS");
    }
    Ok(results
        .into_iter()
        .map(|(name, verdict)| (name.to_owned(), verdict))
        .collect())
}

#[cfg(test)]
fn run_steps(root: &Path, steps: &[Step]) -> Result<()> {
    run_steps_with(
        root,
        steps,
        &mut CommandRunner {
            status: &mut Command::status,
            output: &mut Command::output,
        },
    )
}

fn run_steps_with(root: &Path, steps: &[Step], runner: &mut CommandRunner<'_>) -> Result<()> {
    let mut failed: Vec<&str> = Vec::new();
    for step in steps {
        println!("\n\x1b[1m▶ {}\x1b[0m", step.label);
        if let Err(e) = run_step(root, step, runner) {
            eprintln!("\x1b[31m{e:#}\x1b[0m");
            failed.push(&step.label);
            if !step.independent {
                break;
            }
        }
    }
    match failed.len() {
        0 => Ok(()),
        n => bail!("{n} step(s) failed: {}", failed.join("; ")),
    }
}

fn run_step(root: &Path, step: &Step, runner: &mut CommandRunner<'_>) -> Result<()> {
    match &step.action {
        Action::Task(f) => f(root).with_context(|| format!("step failed: {}", step.label)),
        Action::Cmd {
            program,
            args,
            cwd,
            target_dir,
            env,
        } => {
            let mut c = Command::new(program);
            c.args(args).current_dir(cwd).envs(env.iter().copied());
            if let Some(dir) = target_dir {
                println!("  CARGO_TARGET_DIR={}", dir.display());
                c.env("CARGO_TARGET_DIR", dir);
            }
            let status = (runner.status)(&mut c)
                .with_context(|| format!("failed to spawn `{}`", step.label))?;
            if !status.success() {
                bail!("step failed: `{}` exited with {status}", step.label);
            }
            Ok(())
        }
    }
}

pub(crate) fn probe(root: &Path, p: &Probe) -> bool {
    probe_with(
        root,
        p,
        &mut CommandRunner {
            status: &mut Command::status,
            output: &mut Command::output,
        },
    )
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

/// The `.claude/tools` suites hosted CI runs after vitest. They drive `lanes.py declare` and
/// `pair` against stand-in device tools; `tool-suites`, which also runs their real tier, is local
/// only (DL-533 item 5), so without this step no hosted job would run them.
const LANES_SUITES: [&str; 2] = [
    ".claude/tools/lanes_declare_test.py",
    ".claude/tools/lanes_pair_test.py",
];

/// The one SKIP these suites may print here: the real-desktop tier builds under this Mac's
/// scratch root, which this step withholds.
const REAL_DESKTOP_SKIP: &str = "SKIP the real-desktop tier (";

/// What the suites never see here: a value that would lead them to a real root or build, or
/// require the real tier this step withholds.
const LANES_SUITES_UNSET: [&str; 3] = [
    "CASCADE_SCRATCH_ROOT",
    "CARGO_TARGET_DIR",
    crate::tool_suites::REQUIRE_VAR,
];

/// What is wrong with one run of `suite`: it failed, it never said every case passed, or it
/// skipped anything but the real-desktop tier. Empty when it passed.
fn lanes_suite_problems(suite: &str, succeeded: bool, out: &str) -> Vec<String> {
    let stem = Path::new(suite)
        .file_stem()
        .map(|s| s.to_string_lossy().trim_end_matches("_test").to_owned())
        .unwrap_or_default();
    let mut problems = Vec::new();
    if !succeeded {
        problems.push(format!("{suite} failed"));
    }
    let summary = out.lines().map(str::trim).any(|l| {
        l.strip_prefix(&format!("{stem}: "))
            .and_then(|rest| rest.strip_suffix(" case(s), 0 failure(s)"))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    });
    if !summary {
        problems.push(format!(
            "{suite} never said `{stem}: N case(s), 0 failure(s)`"
        ));
    }
    for line in out.lines() {
        if line.contains("SKIP") && !line.starts_with(REAL_DESKTOP_SKIP) {
            problems.push(format!("{suite} skipped: {}", line.trim()));
        }
    }
    problems
}

/// `python3 -B <suite>` in `root`, without [`LANES_SUITES_UNSET`].
fn lanes_suite_command(root: &Path, suite: &str) -> Command {
    let mut command = Command::new("python3");
    command.arg("-B").arg(suite).current_dir(root);
    for key in LANES_SUITES_UNSET {
        command.env_remove(key);
    }
    command
}

fn lanes_suites_check(root: &Path) -> Result<()> {
    let mut problems = Vec::new();
    for suite in LANES_SUITES {
        println!("\n▶ python3 -B {suite}");
        let started = std::time::Instant::now();
        let run = lanes_suite_command(root, suite)
            .output()
            .with_context(|| format!("failed to spawn python3 for {suite}"))?;
        let out = format!(
            "{}{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
        print!("{out}");
        println!("{suite}: {:.1} s", started.elapsed().as_secs_f64());
        problems.extend(lanes_suite_problems(suite, run.status.success(), &out));
    }
    if problems.is_empty() {
        return Ok(());
    }
    for p in &problems {
        eprintln!("  {p}");
    }
    bail!("{} lanes suite problem(s), listed above", problems.len())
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

/// `ci-job changed [--base <rev>] [--with-act]`: per-push jobs whose filters match the change
/// set against `<rev>` (default: the upstream or `origin/main` merge-base). The working tree is
/// compared, not only commits, because the checks run on the working tree. `--with-act` also
/// runs the Linux jobs in act when [`act::reasons`] finds a Linux-only change; the pre-push hook
/// passes it.
fn changed(root: &Path, args: &[String]) -> Result<()> {
    let mut explicit_base = None;
    let mut with_act = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--base" => {
                explicit_base = Some(
                    it.next()
                        .filter(|b| !b.is_empty())
                        .context("ci-job changed: --base needs a revision")?
                        .clone(),
                )
            }
            "--with-act" => with_act = true,
            other => bail!("ci-job changed: unexpected argument '{other}'"),
        }
    }
    refuse_merge_narrowing(|key| std::env::var_os(key).is_some())?;
    let before = crate::gate_stamp::completion_identity(root)?;
    let requested = explicit_base.as_deref().unwrap_or("origin/main");
    let resolved = git(
        root,
        &["rev-parse", "--verify", &format!("{requested}^{{commit}}")],
    )?
    .context("ci-job changed: cannot resolve base")?;
    if before["base"].as_str() != Some(resolved.as_str()) {
        bail!("ci-job changed: merge proof requires the resolved origin/main base");
    }
    let (label, base) = ("--base", resolved);
    let pkgs = gate_map::Packages::load(root)?;
    let (_, files, plan) = gate_map::plan_since(root, &pkgs, Some(&base))?;
    println!(
        "ci-job changed: {} file(s) differ from {} ({label})",
        files.len(),
        &base[..base.len().min(12)]
    );
    let why_act = if with_act {
        act::reasons(&files, |f| std::fs::read_to_string(root.join(f)).ok())
    } else {
        Vec::new()
    };
    let runner = if why_act.is_empty() {
        None
    } else {
        println!("ci-job changed: the Linux jobs also run in act, because:");
        for r in &why_act {
            println!("  {r}");
        }
        Some(act::preflight()?)
    };
    let (run, skip) = partition(&plan);
    let packages = gate_map::test_packages(&pkgs, &plan);
    if run.iter().any(|j| j.name == TEST) && packages.is_empty() {
        bail!("ci-job changed: selected test job has no mapped packages");
    }
    let merge_base = git(root, &["merge-base", "HEAD", &base])?.context("no merge base")?;
    let mut scope = gate_map::stamp_scope(&pkgs, &plan, &merge_base);
    scope["backend_base"] = before["base"].clone();
    let mut reuse = RecipeReuse::load(root, scope)?;
    if reuse.producer["identity"] != before {
        bail!("ci-job changed: identity moved before execution");
    }
    let results = run_jobs_reusing_with(
        root,
        &run,
        &skip,
        &|_| true,
        Some(&packages),
        &mut CommandRunner {
            status: &mut Command::status,
            output: &mut Command::output,
        },
        Some(&mut reuse),
    )?;
    require_selected_passes(&run.iter().map(|j| j.name).collect::<Vec<_>>(), &results)?;
    if let Some(r) = runner {
        act::run_jobs(root, r, &act::linux_jobs())?;
    }
    let jobs: Vec<_> = run.iter().map(|j| j.name).collect();
    let path = complete_changed_reusing(root, &before, &reuse, &jobs, &results)?;
    println!("changed-job receipt: {}", path.display());
    Ok(())
}

fn complete_changed_reusing(
    root: &Path,
    before: &serde_json::Value,
    reuse: &RecipeReuse,
    jobs: &[&str],
    results: &[(String, Verdict)],
) -> Result<PathBuf> {
    require_selected_passes(jobs, results)?;
    crate::gate_stamp::record_changed_reusing(root, before, &reuse.scope, jobs, &reuse.reused)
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
        if !results
            .iter()
            .any(|(job, verdict)| job.as_str() == *name && matches!(verdict, Verdict::Pass))
        {
            bail!("ci-job changed: selected job {name} did not PASS; no completion receipt");
        }
    }
    Ok(())
}

/// Both halves always run, so one invocation reports every red; either failing fails the whole.
fn both(local: Result<()>, linux: Result<()>) -> Result<()> {
    match (local, linux) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(e), Ok(())) | (Ok(()), Err(e)) => Err(e),
        (Err(l), Err(a)) => bail!("{l:#}; {a:#}"),
    }
}

/// `ci-job act [<job>...]`: the named Linux jobs in act alone, default all of them. The Linux
/// half of `changed --with-act` without its local half, so one job's container behaviour can be
/// exercised on its own.
fn act_only(root: &Path, names: &[String]) -> Result<()> {
    let linux = act::linux_jobs();
    let jobs: Vec<&'static Job> = if names.is_empty() {
        linux
    } else {
        names
            .iter()
            .map(|n| {
                linux
                    .iter()
                    .copied()
                    .find(|j| j.name == *n)
                    .with_context(|| {
                        let have: Vec<_> = linux.iter().map(|j| j.name).collect();
                        format!(
                            "ci-job act: '{n}' is not a Linux job; have {}",
                            have.join(", ")
                        )
                    })
            })
            .collect::<Result<_>>()?
    };
    act::run_jobs(root, act::preflight()?, &jobs)
}

/// `ci-job release-check`: every per-push job locally AND every Linux job in act. A host
/// without act or Docker fails before anything runs: a release check that skipped Linux is not one.
fn release_check(root: &Path) -> Result<()> {
    let runner = act::preflight().context("release-check runs every Linux job in act")?;
    let local = run_jobs(root, &per_push_jobs(), &[]);
    let linux = act::run_jobs(root, runner, &act::linux_jobs());
    let result = both(local, linux);
    println!(
        "RELEASE_CHECK_RESULT: {}",
        if result.is_ok() { "PASS" } else { "FAIL" }
    );
    result
}

type Partition = (Vec<&'static Job>, Vec<(&'static Job, String)>);

/// The per-push jobs the gate map's plan runs, and the rest with why. A per-push job the map does
/// not select ([`gate_map::NOT_MAPPED`]) always runs, as it does on a pull request.
fn partition(plan: &gate_map::Plan) -> Partition {
    let hosted = gate_map::hosted_selection(plan);
    let mut run = Vec::new();
    let mut skip = Vec::new();
    for j in per_push_jobs() {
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

    fn root() -> PathBuf {
        crate::workspace_root().expect("the test binary runs inside the workspace")
    }

    #[test]
    fn completion_requires_actual_pass_for_every_selected_job() {
        assert!(require_selected_passes(&["test"], &[("test".into(), Verdict::Pass)]).is_ok());
        for verdict in [
            Verdict::Skip("host".into()),
            Verdict::Fail("PASS".into()),
            Verdict::NotSelected("map".into()),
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
            "changed-job receipt: HEAD, tree or origin/main moved during the run"
        );
        let moved = crate::gate_stamp::completion_identity(root).unwrap();
        git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        assert_eq!(
            complete_changed(root, &moved, &scope, &[TEST], &pass())
                .unwrap_err()
                .to_string(),
            "changed-job receipt: HEAD, tree or origin/main moved during the run"
        );
        assert!(!path.exists());
    }

    #[test]
    fn published_receipts_round_trip_through_python_land_validation() {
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
        std::fs::write(root.join("README.md"), "receipt fixture\n").unwrap();
        git(&["add", "README.md"]);
        git(&["commit", "-qm", "fixture"]);
        git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        std::fs::write(root.join("README.md"), "changed receipt fixture\n").unwrap();
        git(&["commit", "-qam", "changed fixture"]);
        let before = crate::gate_stamp::completion_identity(root).unwrap();
        let pkgs = gate_map::Packages(Vec::new(), Default::default());
        let (_, files, plan) = gate_map::plan_since(root, &pkgs, Some("origin/main")).unwrap();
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
        let publish_plan = |scope: &serde_json::Value| {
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
            let plan_path = d.path().join(".git/consumer-plan");
            std::fs::write(&plan_path, lines.join("\n")).unwrap();
        };
        publish_plan(&scope);
        let plan_path = d.path().join(".git/consumer-plan");
        let tools = self::root().join(".claude/tools");
        let consume = |expected: &str| {
            let out = Command::new("python3")
                .arg("-B")
                .arg(tools.join("land_receipt_consumer_test.py"))
                .arg(&tools)
                .arg(root)
                .arg(&plan_path)
                .arg(expected)
                .current_dir(root)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap();
            assert!(out.status.success(), "{expected}: {out:?}");
            print!("{}", String::from_utf8_lossy(&out.stdout));
        };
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
        consume("no readable ci-job changed completion receipt");
        let changed_path = complete_changed(root, &before, &scope, &jobs, &passes).unwrap();
        consume("accept");
        let valid_recipe = std::fs::read(&recipe_path).unwrap();
        let mut recipe_doc: serde_json::Value = serde_json::from_slice(&valid_recipe).unwrap();
        assert_eq!(recipe_doc["schema"], 3);
        recipe_doc["schema"] = serde_json::json!(2);
        std::fs::write(&recipe_path, recipe_doc.to_string()).unwrap();
        consume("accept");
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
            recipe_doc["schema"] = schema;
            std::fs::write(&recipe_path, recipe_doc.to_string()).unwrap();
            consume("is not a record of tree");
        }
        std::fs::write(&recipe_path, "{not json").unwrap();
        consume("cannot be read");
        std::fs::write(&recipe_path, &valid_recipe).unwrap();
        consume("accept");
        let valid_receipt = std::fs::read(&changed_path).unwrap();
        for (field, value, reason) in [
            (
                "head",
                serde_json::json!("f".repeat(40)),
                "ci-job changed receipt has wrong head",
            ),
            (
                "base",
                serde_json::json!("f".repeat(40)),
                "ci-job changed receipt has wrong base",
            ),
            (
                "jobs",
                serde_json::json!([]),
                "ci-job changed receipt has wrong jobs",
            ),
        ] {
            let mut receipt: serde_json::Value = serde_json::from_slice(&valid_receipt).unwrap();
            receipt[field] = value;
            std::fs::write(&changed_path, serde_json::to_vec(&receipt).unwrap()).unwrap();
            consume(reason);
            std::fs::write(&changed_path, &valid_receipt).unwrap();
            consume("accept");
        }
        let mut narrowed: serde_json::Value = serde_json::from_slice(&valid_receipt).unwrap();
        narrowed["scope"]["environment"][TEST_SHARD_ENV] = serde_json::json!("");
        std::fs::write(&changed_path, serde_json::to_vec(&narrowed).unwrap()).unwrap();
        consume("ci-job changed receipt has a narrowing override");
        std::fs::write(&changed_path, &valid_receipt).unwrap();
        consume("accept");
        std::fs::remove_file(&recipe_path).unwrap();
        consume("no gate PASS is recorded");
        recipe(&scope);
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
        consume("no readable ci-job changed completion receipt");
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
        publish_plan(&scope);
        recipe(&scope);
        consume("no readable ci-job changed completion receipt");
        let moved = crate::gate_stamp::completion_identity(root).unwrap();
        complete_changed(root, &moved, &scope, &jobs, &passes).unwrap();
        consume("accept");
        git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        consume("the gate plan base no longer equals origin/main");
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
        let pkgs = gate_map::Packages(Vec::new(), Default::default());
        let (_, files, plan) = gate_map::plan_since(root, &pkgs, Some("origin/main")).unwrap();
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
                &jobs,
                &[],
                &|step| matches!(&step.action, Action::Cmd { .. }),
                None,
                &mut CommandRunner {
                    status: &mut status,
                    output: &mut |_| panic!("frontend-static has no output probe"),
                },
                Some(&mut reuse),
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
            &jobs,
            &[],
            &|step| {
                matches!(&step.action, Action::Cmd { .. })
                    || step.label == "no font sources or declared font packages"
            },
            None,
            &mut runner,
            Some(&mut reuse),
        )
        .unwrap();
        assert_eq!(reuse.reused.len(), expected.len());
        let receipt =
            complete_changed_reusing(root, &before, &reuse, &["frontend-static"], &results)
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
            &jobs,
            &[],
            &|step| step.label != "licence lists current",
            None,
            &mut runner,
            Some(&mut reuse),
        );
        assert!(
            failed.is_err(),
            "internal asset check was credited by command coverage"
        );
        assert!(!receipt.exists());
        assert!(
            run_jobs_reusing_with(
                root,
                &jobs,
                &[],
                &|_| false,
                None,
                &mut runner,
                Some(&mut reuse),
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
                &["frontend-static"],
                &results,
            )
            .is_err()
        );
        assert!(!receipt.exists());
        std::fs::write(root.join("app/src/App.tsx"), "dirty").unwrap();
        assert!(RecipeReuse::load(root, scope).is_err());
        assert!(
            complete_changed_reusing(root, &before, &reuse, &["frontend-static"], &results,)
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
            (vec!["crates/hylla-bench/src/lib.rs".to_owned()], false),
            (vec!["xtask/src/ci_job.rs".to_owned()], true),
        ] {
            let plan = gate_map::plan(&pkgs, &files);
            let packages = gate_map::test_packages(&pkgs, &plan);
            assert!(!packages.is_empty());
            let labels: Vec<_> = steps_with_packages(test, &root, Some(&packages))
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
                assert_eq!(packages, "hylla-bench xtask");
                let filter = gate_map::package_filterset(&["hylla-bench", "xtask"]).unwrap();
                assert!(labels.iter().any(|s| s.contains(&format!("-E {filter}"))));
                assert!(
                    !labels
                        .iter()
                        .any(|s| s.contains("--exclude hylla-foundation"))
                );
            }
        }
    }

    #[test]
    fn changed_selection_keeps_foundation_native_and_browser_jobs() {
        let jobs = names(&["xtask/src/ci_job.rs"]);
        for name in ["test", "tauri-suites", "e2e"] {
            assert!(jobs.contains(&name), "{name}: {jobs:?}");
        }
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

    /// `run`'s selection modes; a job named after one would be unreachable.
    const MODES: [&str; 7] = [
        "all",
        "changed",
        "act",
        LINT_NO_CLIPPY,
        "pre-push",
        "release-check",
        "list",
    ];

    fn test_labels(scope: Option<&str>) -> Vec<String> {
        sharded_test_labels(scope, None)
    }

    fn sharded_test_labels(scope: Option<&str>, shard: Option<(u32, u32)>) -> Vec<String> {
        test_steps(&root(), test_scope(scope), shard)
            .into_iter()
            .map(|s| s.label)
            .collect()
    }

    /// Unset, the test job is the unsharded run a local `ci-job test` and the gate make, word
    /// for word.
    #[test]
    fn an_unset_test_shard_runs_the_whole_workspace_unsharded() {
        assert_eq!(shard_value(TEST_SHARD_ENV, None), Ok(None));
        assert_eq!(shard_value(TEST_SHARD_ENV, Some("  ")), Ok(None));
        assert_eq!(
            test_labels(None),
            [
                format!("cargo {}", TEST_BUILD.join(" ")),
                "cargo nextest run --locked --all-features --workspace --exclude \
                 hylla-foundation --no-fail-fast"
                    .to_owned(),
                "foundation known-red ratchet".to_owned(),
                "tree leaks".to_owned(),
            ]
        );
        assert!(!test_labels(None).iter().any(|s| s.contains("--partition")));
        for unset in [None, Some(""), Some(" ")] {
            let l: Vec<String> = test_job_steps(&root(), None, unset)
                .into_iter()
                .map(|s| s.label)
                .collect();
            assert_eq!(l, test_labels(None), "{unset:?}");
        }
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
            let s = test_job_steps(&root(), None, Some(bad));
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
        let good: Vec<String> = test_job_steps(&root(), None, Some("2/3"))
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
                "cargo nextest run --locked --all-features --workspace \
                 -E package(=mapeq) | package(=hylla-search) --no-tests=warn --no-fail-fast"
                    .to_owned(),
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
            l.iter()
                .any(|s| s.ends_with("-E package(=mapeq) --no-tests=warn --no-fail-fast")),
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
        // The foundation ratchet's build: its package and features resolve another feature set
        // than the workspace build, so only a build with its own arguments warms its units.
        assert_eq!(
            warm[1], "cargo nextest run -p hylla-foundation --all-features --locked --no-run",
            "{warm:?}"
        );
        let run = foundation::run_args(&["--locked".to_owned()]);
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
        assert!(
            test_labels(None).contains(&"foundation known-red ratchet".to_owned()),
            "the ratchet the warm builds for still runs in the test job"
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
        let lint = std::fs::read_to_string(root().join("xtask/src/workflow_drift.rs")).unwrap();
        assert!(lint.contains("ci_job::e2e_parity_problems(root)"));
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

    /// DL-676 item 3, DL-716 item 3: the full e2e job runs every config whole, every project,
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

    /// A hosted shard of the full matrix runs its part of each browser config and whole setup
    /// probes, each still independent and failing on a flake; the shards' browser parts are
    /// 1..=total of one total. A malformed shard value is refused, never read as "run everything".
    #[test]
    fn an_e2e_shard_runs_its_part_of_every_config_and_nothing_narrower() {
        for i in 1..=E2E_FULL_SHARDS {
            let s = e2e_steps(&root(), Some((i, E2E_FULL_SHARDS)), E2eScope::Full);
            let labels: Vec<&str> = s.iter().map(|s| s.label.as_str()).collect();
            assert!(labels[0].ends_with("tsc --noEmit -p tsconfig.e2e.json"));
            for config in E2E_CONFIGS {
                let want = if E2E_SETUP_CONFIGS.contains(&config) {
                    format!("playwright test -c {config} --fail-on-flaky-tests")
                } else {
                    format!(
                        "playwright test -c {config} --fail-on-flaky-tests \
                         --shard={i}/{E2E_FULL_SHARDS}"
                    )
                };
                let step = s
                    .iter()
                    .find(|s| s.label.ends_with(&want))
                    .unwrap_or_else(|| panic!("shard {i}: no `{want}` in {labels:?}"));
                assert!(step.independent, "shard {i}: {config} stops the job");
            }
            for l in &labels {
                for narrowing in ["--project", "--grep", "--last-failed", "--only"] {
                    assert!(!l.contains(narrowing), "{l} narrows the matrix");
                }
                assert!(l.matches("--shard").count() <= 1, "{l}");
            }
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

    /// The full e2e job is `pnpm test:e2e` run by xtask (DL-676 item 3), so the two must name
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

    /// The whole matrix still has a home (DL-716 item 3): `e2e-full`, registered to its own
    /// workflow, off the push path, running exactly what `pnpm test:e2e` runs, split six ways.
    #[test]
    fn e2e_full_is_registered_off_the_push_path() {
        let j = job(E2E_FULL).expect("e2e-full is registered");
        assert_eq!(j.workflow, E2E_FULL_WORKFLOW);
        assert!(!j.per_push, "the full matrix never runs per push");
        assert!(j.host == Host::Any);
        let tools = |j: &Job| j.tools.iter().map(|t| t.what).collect::<Vec<_>>();
        assert_eq!(tools(j), tools(job(E2E).unwrap()));
        let whole: Vec<String> = e2e_steps(&root(), None, E2eScope::Full)
            .into_iter()
            .map(|s| s.label)
            .collect();
        assert_eq!(labels(E2E_FULL), whole);
        assert_eq!(E2E_FULL_SHARDS, 6);
    }

    /// The local gate's lint drops exactly lint's whole-workspace clippy and rustdoc check, which
    /// it runs over the reached packages instead; hosted CI's lint keeps both.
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
                "cargo clippy --all-targets --all-features --workspace -- -D warnings".to_owned(),
                format!(
                    "RUSTDOCFLAGS=\"{RUSTDOC_FLAGS}\" cargo doc --locked --workspace \
                     --all-features --no-deps"
                ),
            ]
            .iter()
            .collect::<Vec<_>>(),
            "the hosted lint job must keep its workspace clippy and its workspace rustdoc check"
        );
        let kept = all.iter().filter(|s| !is_workspace_build(s)).count();
        assert_eq!(kept + 2, all.len());
        assert!(
            all.iter().any(|s| s.label == "cargo fmt --all -- --check"),
            "fmt stays in lint-no-clippy"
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

    /// DL-440, DL-675 item 2: a docs-only change runs no job at all; the security scans run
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

    /// Every job that runs a suite ends with the leak check, so a suite that wrote into the tree
    /// turns its job red. Checked by behaviour, so a step swapped for another function is as red
    /// as one deleted.
    #[test]
    fn every_suite_job_ends_with_the_tree_leak_check() {
        for name in ["test", "tauri-suites", "coverage", E2E, E2E_FULL] {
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

    /// A hook suite dropped from `lint` is a set of refusals no gate runs; a tools suite in it is
    /// one hosted CI runs against a Mac it is not (DL-533 item 5).
    #[test]
    fn lint_runs_every_guard_suite() {
        let l = labels("lint");
        assert!(
            !l.iter().any(|s| s.contains(".claude/tools/")),
            "lint runs a .claude/tools suite; the local gate owns those: {l:?}"
        );
        for suite in [
            ".claude/hooks/cargo_target_guard_test.py",
            ".claude/hooks/secret_guard_test.py",
            ".claude/hooks/fail_closed_test.py",
            ".claude/hooks/app_control_guard_test.py",
            ".claude/hooks/subagent_gate_test.py",
            ".claude/hooks/board_write_guard_test.py",
            ".claude/hooks/lane_mint_guard_test.py",
            ".claude/hooks/rg_replace_guard_test.py",
            ".claude/hooks/interpreter_heredoc_guard_test.py",
            ".claude/hooks/tcc_guard_test.py",
            ".claude/hooks/signal_guard_test.py",
            ".githooks/commit_fmt_guard_test.py",
            ".githooks/image_location_guard_test.py",
            ".githooks/image_location_guard_e2e_test.py",
        ] {
            let want = format!("python3 -B {suite}");
            assert!(l.contains(&want), "lint no longer runs {suite}: {l:?}");
        }
    }

    /// A hook suite added beside the others is one no gate runs until someone lists it, so each
    /// directory is the list: every one runs in `lint`.
    #[test]
    fn lint_runs_every_hook_suite_on_disk() {
        let l = labels("lint");
        // Positive control per directory: an empty or unreadable one must not pass as "all
        // listed".
        for (rel, at_least) in [(".claude/hooks", 7), (".githooks", 3)] {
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

    /// Watch mode never exits, and a project missing from the list is a suite no gate runs.
    #[test]
    fn frontend_unit_runs_every_vitest_project_once_and_exits() {
        let l = labels("frontend-unit");
        for p in ["app", "mobile"] {
            let want = format!("{p}/node_modules/.bin/vitest run --allowOnly=false");
            assert_eq!(
                l.iter().filter(|s| s.ends_with(&want)).count(),
                1,
                "{want}: {l:?}"
            );
        }
        // Every vitest invocation, not the two named above.
        let runs: Vec<&String> = l.iter().filter(|s| s.contains("/vitest ")).collect();
        assert_eq!(runs.len(), VITEST_PROJECTS.len(), "{l:?}");
        assert!(
            runs.iter().all(|s| s.contains("--allowOnly=false")),
            "{l:?}"
        );
    }

    /// A red app suite must not hide mobile's verdict: the same reasoning `deps-security` uses.
    #[test]
    fn every_frontend_unit_step_runs_whatever_a_sibling_reports() {
        let s = steps(job("frontend-unit").unwrap(), &root());
        assert_eq!(s.len(), 2 + VITEST_PROJECTS.len());
        assert!(s.iter().all(|x| x.independent));
    }

    /// Hosted CI runs the lanes declare and pair suites once, after vitest, as their own step.
    #[test]
    fn frontend_unit_runs_the_lanes_suites_after_vitest() {
        let l = labels("frontend-unit");
        let at = |want: &str| l.iter().position(|s| s == want);
        let suites = at("lanes declare and pair suites").expect("the lanes suites step");
        assert_eq!(suites, l.len() - 1, "{l:?}");
        assert!(
            l.iter().filter(|s| s.contains("/vitest ")).count() == VITEST_PROJECTS.len(),
            "{l:?}"
        );
        assert_eq!(
            LANES_SUITES,
            [
                ".claude/tools/lanes_declare_test.py",
                ".claude/tools/lanes_pair_test.py"
            ]
        );
        for suite in LANES_SUITES {
            assert!(root().join(suite).is_file(), "{suite}");
        }
        assert!(LANES_SUITES_UNSET.contains(&crate::tool_suites::REQUIRE_VAR));
    }

    /// Across the shards, app's vitest runs once per shard with that shard's slice, and every
    /// other suite runs exactly once, on the first shard. Together they are the unsharded job.
    #[test]
    fn the_frontend_unit_shards_together_run_every_suite_once() {
        assert_eq!(FRONTEND_UNIT_SHARDS, 3);
        let unsharded: Vec<String> = frontend_unit_steps(&root(), None)
            .into_iter()
            .map(|s| s.label)
            .collect();
        assert_eq!(labels(FRONTEND_UNIT), unsharded, "unset runs unsharded");
        let n = FRONTEND_UNIT_SHARDS;
        let mut every: Vec<String> = Vec::new();
        for i in 1..=n {
            let s = frontend_unit_steps(&root(), Some((i, n)));
            assert!(s.iter().all(|x| x.independent), "shard {i}");
            let l: Vec<String> = s.into_iter().map(|s| s.label).collect();
            assert_eq!(l[0], "vitest projects", "shard {i}: {l:?}");
            let app = format!("app/node_modules/.bin/vitest run --allowOnly=false --shard={i}/{n}");
            assert_eq!(
                l.iter().filter(|s| s.ends_with(&app)).count(),
                1,
                "shard {i}: {l:?}"
            );
            let runs = l.iter().filter(|s| s.contains("/vitest ")).count();
            let want = if i == 1 { VITEST_PROJECTS.len() } else { 1 };
            assert_eq!(runs, want, "shard {i}: {l:?}");
            assert_eq!(
                l.iter().any(|s| s == "lanes declare and pair suites"),
                i == 1,
                "shard {i}: {l:?}"
            );
            every.extend(l.into_iter().skip(1));
        }
        // Beside app's slices, the shards run exactly the unsharded job's other steps.
        let unsplit = |l: &[String]| -> Vec<String> {
            l.iter()
                .filter(|s| !s.contains("app/node_modules/.bin/vitest "))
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

    /// Each suite runs without the scratch root, the build dir, or the gate's demand for its real
    /// tier, so it never reaches this Mac's real root.
    #[test]
    fn a_lanes_suite_never_sees_a_real_root_or_the_real_tier_demand() {
        let command = lanes_suite_command(Path::new("/r"), PAIR);
        let removed: BTreeSet<String> = command
            .get_envs()
            .filter(|(_, v)| v.is_none())
            .map(|(k, _)| k.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            removed,
            BTreeSet::from([
                "CASCADE_SCRATCH_ROOT".to_owned(),
                "CARGO_TARGET_DIR".to_owned(),
                "XTASK_TOOL_SUITES_REQUIRE_REAL".to_owned(),
            ])
        );
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args, ["-B", PAIR]);
        assert_eq!(command.get_current_dir(), Some(Path::new("/r")));
    }

    const PAIR: &str = ".claude/tools/lanes_pair_test.py";

    #[test]
    fn a_lanes_suite_that_passed_every_case_is_clean() {
        let out = "ok one\nSKIP the real-desktop tier (every real case): no root\nlanes_pair: 12 case(s), 0 failure(s)\n";
        assert_eq!(lanes_suite_problems(PAIR, true, out), Vec::<String>::new());
    }

    #[test]
    fn a_lanes_suite_that_skipped_anything_else_is_red() {
        let out = "SKIP the shared tier (every real shared-build case): stale\nlanes_pair: 12 case(s), 0 failure(s)\n";
        let p = lanes_suite_problems(PAIR, true, out);
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].contains("skipped: SKIP the shared tier"), "{p:?}");
    }

    #[test]
    fn a_lanes_suite_that_failed_or_never_summed_up_is_red() {
        let failed = lanes_suite_problems(PAIR, false, "lanes_pair: 12 case(s), 0 failure(s)\n");
        assert_eq!(failed, [format!("{PAIR} failed")]);
        for out in [
            "lanes_pair: 12 case(s), 1 failure(s)\n",
            "lanes_declare: 12 case(s), 0 failure(s)\n",
            "lanes_pair:  case(s), 0 failure(s)\n",
            "",
        ] {
            let p = lanes_suite_problems(PAIR, true, out);
            assert_eq!(p.len(), 1, "{out:?}: {p:?}");
            assert!(p[0].contains("never said"), "{out:?}: {p:?}");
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
    /// documented by name under the same flags, in the job that already builds it.
    #[test]
    fn every_workspace_excluded_manifest_is_documented_by_name() {
        let l = labels("tauri-suites");
        for m in workspace_excluded() {
            let wants = format!(
                "RUSTDOCFLAGS=\"{RUSTDOC_FLAGS}\" cargo doc --locked --manifest-path {m} --no-deps"
            );
            assert!(
                l.contains(&wants),
                "tauri-suites never runs `{wants}`: {l:?}"
            );
        }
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
                    "deny --manifest-path {m} --config deny.toml check advisories licenses sources"
                ))),
                "{m}: {l:?}"
            );
        }
    }

    /// DL-401: a dropped graph is a set of unused or duplicated crates no gate sees. The checks
    /// read manifests and source only, so they run before the build steps and do not stop them.
    #[test]
    fn lint_checks_unused_and_duplicate_deps_and_ignore_reasons_in_every_graph() {
        let s = steps(job("lint").unwrap(), &root());
        let l: Vec<&str> = s.iter().map(|x| x.label.as_str()).collect();
        let fmt = l.iter().position(|x| x.starts_with("cargo fmt")).unwrap();
        for m in DENY_MANIFESTS {
            let deny = format!(
                "cargo deny --manifest-path {m} --config {} check bans",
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
                assert!(at.is_some_and(|i| i < fmt), "{want}: {l:?}");
                assert!(s[at.unwrap()].independent, "{want}");
            }
        }
        for label in ["bans files", "unused-dep ignore reasons"] {
            let at = l.iter().position(|x| *x == label);
            assert!(at.is_some_and(|i| i < fmt), "{label}: {l:?}");
            assert!(s[at.unwrap()].independent, "{label}");
        }
        let tools: Vec<&str> = job("lint").unwrap().tools.iter().map(|t| t.what).collect();
        assert!(tools.contains(&"cargo-deny"), "{tools:?}");
        assert!(tools.contains(&"cargo-shear"), "{tools:?}");
    }

    /// The local probe and the hosted install name one version, so a local run judges what CI
    /// judges.
    #[test]
    fn the_cargo_shear_pin_matches_the_hosted_install() {
        let Probe::Reports(_, _, want) = CARGO_SHEAR.probe else {
            panic!("cargo-shear's probe must read the version");
        };
        let version = want.strip_prefix("Version: ").unwrap();
        let yaml = std::fs::read_to_string(root().join(CI_WORKFLOW)).unwrap();
        let install = format!("cargo install --locked cargo-shear --version ={version}");
        assert!(
            yaml.contains(&install),
            "{CI_WORKFLOW} does not run `{install}`"
        );
        assert!(CARGO_SHEAR.hint.contains(&install), "{}", CARGO_SHEAR.hint);
    }

    /// The local probe and every hosted install name one Python, so a hook suite green here is
    /// green under CI's interpreter.
    #[test]
    fn the_python_pin_matches_every_hosted_install() {
        let Probe::Reports("python3", _, want) = PYTHON.probe else {
            panic!("the Python probe must read python3's version");
        };
        let version = want.strip_prefix("Python ").unwrap();
        assert!(PYTHON.hint.contains(version), "{}", PYTHON.hint);
        let yaml = std::fs::read_to_string(root().join(CI_WORKFLOW)).unwrap();
        let installs: Vec<&str> = yaml
            .lines()
            .filter_map(|l| l.trim().strip_prefix("python-version:"))
            .map(|v| v.trim().trim_matches(['"', '\'']))
            .collect();
        assert!(!installs.is_empty(), "{CI_WORKFLOW} installs no Python");
        assert!(
            installs.iter().all(|v| *v == version),
            "{CI_WORKFLOW} installs {installs:?}; the probe pins {version}"
        );
        let lint: Vec<&str> = job("lint").unwrap().tools.iter().map(|t| t.what).collect();
        assert!(lint.contains(&PYTHON.what), "{lint:?}");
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
            "SECURITY.md",
            "xtask/src/ci_job.rs",
            ".github/workflows/ci.yml",
            ".github/actions/language-servers/action.yml",
            ".claude/tools/focus.py",
        ] {
            assert!(tauri(&[f]), "{f}");
        }
    }

    #[test]
    fn tauri_suites_is_skipped_when_nothing_reaches_either_tauri_crate() {
        let unrelated = [
            "docs/HANDOFF.md",
            "docs/evidence/run.json",
            ".claude/hooks/subagent_gate.py",
            ".claude/settings.json",
            "graphify-out/graph.json",
            "HYLLA.md",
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

    /// Reads that leave their crate: `include_str!`/`include_bytes!`/`include!` literals resolved
    /// against the file, `env!("CARGO_MANIFEST_DIR")` joined with the statement's literals, and
    /// any other `../` literal resolved against the crate (a test's cwd).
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
                        let stmt_end = src[*pos..].find(';').map_or(src.len(), |e| pos + e);
                        let mut joined = crate_rel.to_path_buf();
                        for (m, (p2, seg)) in lits.iter().enumerate().skip(k + 1) {
                            if *p2 >= stmt_end {
                                break;
                            }
                            consumed.insert(m);
                            joined.push(seg.trim_start_matches('/'));
                        }
                        candidates.push((*pos, joined, false));
                    }
                }
                for (k, (pos, lit)) in lits.iter().enumerate() {
                    if !consumed.contains(&k) && lit.starts_with("../") {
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
                        });
                    }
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

    /// It judges a pull request, and locally there is none: whoever runs it stands as the
    /// maintainer and it cannot go red. In act it would ask the API about a pull request that
    /// does not exist.
    #[test]
    fn the_dependency_guard_runs_by_name_only_and_never_in_act() {
        let j = job("dependency-guard").expect("the dependency guard has an entry point");
        assert_eq!(j.workflow, DEPENDENCY_GUARD_WORKFLOW);
        assert!(!per_push_jobs().iter().any(|k| k.name == j.name));
        assert!(!act::linux_jobs().iter().any(|k| k.name == j.name));
        let s = steps(j, &root());
        assert_eq!(s.len(), 1);
        let Action::Task(f) = s[0].action else {
            panic!("the dependency guard step is not a task");
        };
        assert!(std::ptr::fn_addr_eq(
            f,
            dependency_guard::check as fn(&Path) -> Result<()>
        ));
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
