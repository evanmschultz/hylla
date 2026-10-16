//! `cargo xtask ci-job <name>`: every hosted CI job's checks as a local entry point.
//!
//! The workflow YAML keeps only runner setup and calls these entry points, so a contributor runs
//! byte-for-byte what GitHub runs before spending runner minutes on it. `workflow_drift` fails the
//! lint job if a workflow job stops calling its entry point or runs checks of its own. The one
//! job that cannot call its entry point says so in its registration ([`Hosted::InlineScript`]).
//!
//! Path filters live here and nowhere else. The pre-push hook evaluates them against the local
//! change set; the workflow's `changes` job evaluates them against the PR by calling
//! `ci-job select`, so neither side holds a second copy of the list.

use std::collections::BTreeSet;
use std::ffi::OsString;
#[cfg(test)]
use std::path::Component;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::{
    COVERAGE_FLOOR, act, action_pins, advisory_ignores, case_guard, dep_hygiene, dependency_guard,
    env_guard, exact_pins, fmt_gate, foundation, licences, prepush, test_doubles_guard, tree_leaks,
    workflow_drift,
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
/// The workflow job that evaluates path filters for a PR. A meta job, not a check.
pub const SELECTOR_JOB: &str = "changes";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Host {
    Any,
    /// Tauri's Apple WebKit targets: the job's `runs-on` is macOS and it cannot run elsewhere.
    MacOs,
}

pub enum Filter {
    Always,
    /// On a PR the job is skipped only when EVERY changed path is on this list. A path nobody
    /// listed runs it: an allowlist of what matters misses files read at run time (measured: an
    /// example config under `docs/` that six Tauri tests read), a denylist of what cannot matter
    /// only costs runner minutes when it is incomplete.
    SkipOnlyIf(&'static [Unaffected]),
}

/// A path shape known not to affect a job.
pub enum Unaffected {
    /// Everything under this directory (ends in `/`).
    Under(&'static str),
    /// Files under this directory (ends in `/`) with this extension.
    UnderWithExt(&'static str, &'static str),
    /// This one root-relative file.
    File(&'static str),
}

impl Unaffected {
    pub fn matches(&self, path: &str) -> bool {
        match self {
            Unaffected::Under(dir) => path.starts_with(dir),
            Unaffected::UnderWithExt(dir, ext) => path.starts_with(dir) && path.ends_with(ext),
            Unaffected::File(f) => path == *f,
        }
    }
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
    pub filter: Filter,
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
    what: "python3 3.14.8",
    probe: Probe::Reports("python3", &["--version"], "Python 3.14.8"),
    hint: "install CPython 3.14.8, the version .github/workflows/ci.yml pins (DL-533), and put \
           it first on PATH as python3",
};

/// What cannot reach the Tauri suites. Each entry is prose or process state that no build
/// compiles and no test reads — `out_of_tree_reads_are_never_on_the_unaffected_list` scans every
/// crate those suites build for manifest-relative and `include*!` reads and fails if one lands
/// here. Deliberately absent: every crate, lockfile, toolchain file, `xtask/` (it defines the
/// job), `docs/examples/` (read by tests), and root prose a test might check (`SECURITY.md`,
/// `README.md`).
pub const TAURI_UNAFFECTED: &[Unaffected] = &[
    // Markdown prose under docs/; `docs/examples/*.toml` and other data stay selected.
    Unaffected::UnderWithExt("docs/", ".md"),
    // Measured evidence and captured transcripts, written after the fact.
    Unaffected::Under("docs/evidence/"),
    // Hooks, skills and settings: nothing a Tauri build or test runs. `.claude/tools/` stays
    // selected: the background launcher runs `focus.py` to park test windows.
    Unaffected::Under(".claude/hooks/"),
    Unaffected::Under(".claude/skills/"),
    Unaffected::File(".claude/settings.json"),
    // The code-graph index, regenerated from the tree.
    Unaffected::Under("graphify-out/"),
    // Governance prose.
    Unaffected::File("HYLLA.md"),
    Unaffected::File("CLAUDE.md"),
    Unaffected::File("SPEC.md"),
    Unaffected::File("CONTRIBUTING.md"),
    // The nightly workflow; ci.yml itself stays selected.
    Unaffected::File(".github/workflows/coverage.yml"),
];
/// The crates the Tauri suites build, each with the `CARGO_TARGET_DIR` suffix that keeps it off
/// the workspace's artifacts. Both are excluded from the workspace, so every `--workspace` tool
/// is blind to them and whatever reaches them has to name them here.
pub const TAURI_MANIFESTS: &[(&str, &str)] = &[
    ("mobile/src-tauri/Cargo.toml", "-mobile"),
    ("app/src-tauri/Cargo.toml", "-tauri"),
];

pub const JOBS: &[Job] = &[
    Job {
        name: "lint",
        workflow: CI_WORKFLOW,
        host: Host::Any,
        hosted: Hosted::EntryPoint,
        per_push: true,
        filter: Filter::Always,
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
        filter: Filter::Always,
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
        name: "frontend-unit",
        workflow: CI_WORKFLOW,
        host: Host::Any,
        hosted: Hosted::EntryPoint,
        per_push: true,
        filter: Filter::Always,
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
        filter: Filter::Always,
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
        name: "test",
        workflow: CI_WORKFLOW,
        host: Host::Any,
        hosted: Hosted::EntryPoint,
        per_push: true,
        filter: Filter::Always,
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
        filter: Filter::SkipOnlyIf(TAURI_UNAFFECTED),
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
    Job {
        name: "coverage",
        workflow: COVERAGE_WORKFLOW,
        host: Host::Any,
        hosted: Hosted::EntryPoint,
        per_push: false,
        filter: Filter::Always,
        tools: &[
            NEXTEST,
            Tool {
                what: "cargo-llvm-cov",
                probe: Probe::Runs("cargo", &["llvm-cov", "--version"]),
                hint: "cargo install --locked cargo-llvm-cov",
            },
        ],
    },
    Job {
        name: dependency_guard::JOB,
        workflow: DEPENDENCY_GUARD_WORKFLOW,
        host: Host::Any,
        hosted: Hosted::InlineScript(dependency_guard::script_problems),
        per_push: false,
        filter: Filter::Always,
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
        filter: Filter::Always,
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

pub fn job(name: &str) -> Option<&'static Job> {
    JOBS.iter().find(|j| j.name == name)
}

enum Action {
    Cmd {
        program: PathBuf,
        args: Vec<String>,
        cwd: PathBuf,
        target_dir: Option<PathBuf>,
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
        },
        independent: false,
    }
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

/// Lint's one whole-workspace build. The local gate runs `lint` without it
/// ([`LINT_NO_CLIPPY`]) and lints only the packages the change reaches (DL-440); hosted CI runs
/// it always.
const WORKSPACE_CLIPPY: &[&str] = &[
    "clippy",
    "--all-targets",
    "--all-features",
    "--workspace",
    "--",
    "-D",
    "warnings",
];

/// `ci-job lint-no-clippy`: every `lint` step but [`WORKSPACE_CLIPPY`].
pub const LINT_NO_CLIPPY: &str = "lint-no-clippy";

fn is_workspace_clippy(s: &Step) -> bool {
    matches!(&s.action, Action::Cmd { program, args, .. }
        if program.as_os_str() == "cargo" && args.iter().map(String::as_str).eq(WORKSPACE_CLIPPY.iter().copied()))
}

/// The lint steps that format, build or run suites, after the manifest-only guards.
fn lint_build_steps(root: &Path) -> Vec<Step> {
    vec![
        // A Task, not a `cargo fmt` command: exit status alone cannot tell a clean tree from a
        // rustfmt that never ran, and both are exit 0 (fmt_gate).
        task("cargo fmt --all -- --check", fmt_gate::check),
        cmd(root, "cargo", WORKSPACE_CLIPPY),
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
const HOOK_GUARD_SUITES: [&str; 11] = [
    ".claude/hooks/fail_closed_test.py",
    ".claude/hooks/app_control_guard_test.py",
    ".claude/hooks/subagent_gate_test.py",
    ".claude/hooks/board_write_guard_test.py",
    ".claude/hooks/lane_mint_guard_test.py",
    ".claude/hooks/rg_replace_guard_test.py",
    ".claude/hooks/tcc_guard_test.py",
    ".claude/hooks/signal_guard_test.py",
    ".githooks/commit_fmt_guard_test.py",
    ".githooks/image_location_guard_test.py",
    ".githooks/image_location_guard_e2e_test.py",
];

fn steps(job: &Job, root: &Path) -> Vec<Step> {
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
        // `vitest run`, never watch mode: watch waits for input and a CI step would hang. Run
        // from each project dir so vitest finds that project's config. `--allowOnly=false`
        // because vitest's default is `!process.env.CI`: unset locally, a stray `.only` narrows the
        // suite to itself and the local verdict disagrees with the hosted one. Independent, so a red
        // project cannot hide another's verdict.
        "frontend-unit" => std::iter::once(task("vitest projects", vitest_projects_check))
            .chain(VITEST_PROJECTS.iter().map(|p| {
                let dir = root.join(p);
                in_dir(
                    cmd(
                        root,
                        dir.join("node_modules/.bin/vitest"),
                        &["run", "--allowOnly=false"],
                    ),
                    dir,
                )
            }))
            .map(independent)
            .collect(),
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
        "test" => vec![
            cmd(
                root,
                "cargo",
                &[
                    "nextest",
                    "run",
                    "--locked",
                    "--all-features",
                    "--workspace",
                    "--no-run",
                ],
            ),
            cmd(
                root,
                "cargo",
                &[
                    "nextest",
                    "run",
                    "--locked",
                    "--all-features",
                    "--workspace",
                    "--exclude",
                    foundation::PACKAGE,
                    "--no-fail-fast",
                ],
            ),
            // Red by design until the founding ingest lands; the verdict is the known-red ratchet.
            task("foundation known-red ratchet", foundation_locked),
            task("tree leaks", tree_leaks::check),
        ],
        // Clippy here and nowhere else: the lint job's clippy is `--workspace`, which cannot see a
        // workspace-excluded manifest, so deleting a Tauri crate's composition call leaves a dead
        // `run()` and a green suite. It rides this job because this job already builds both trees.
        "tauri-suites" => {
            let mut out = Vec::new();
            for (manifest, suffix) in TAURI_MANIFESTS {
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

/// Entry point for `cargo xtask ci-job <args>`.
pub fn run(root: &Path, args: &[String]) -> Result<()> {
    match args.first().map(String::as_str) {
        Some("all") => run_jobs(root, &per_push_jobs(), &[]),
        Some("changed") => changed(root, &args[1..]),
        Some(LINT_NO_CLIPPY) => run_jobs_keeping(
            root,
            &[job("lint").expect("lint is registered")],
            &[],
            &|s| !is_workspace_clippy(s),
        ),
        Some("pre-push") => prepush::run(root),
        Some("act") => act_only(root, &args[1..]),
        Some("release-check") => release_check(root),
        Some("select") => select_for_workflow(root, &args[1..]),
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
         |lint-no-clippy|pre-push|release-check|list|select --event <e> --base <sha>>",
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
    let mut plan: Vec<(&Job, Option<String>)> = jobs.iter().map(|j| (*j, host_skip(j))).collect();
    plan.sort_by_key(|(j, _)| JOBS.iter().position(|k| k.name == j.name));

    let mut missing: Vec<String> = Vec::new();
    let mut probed: BTreeSet<&str> = BTreeSet::new();
    for (j, skip) in &plan {
        if skip.is_some() {
            continue;
        }
        for tool in j.tools {
            if probed.insert(tool.what) && !probe(root, &tool.probe) {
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
        let kept: Vec<Step> = steps(j, root).into_iter().filter(|s| keep(s)).collect();
        let verdict = match run_steps(root, &kept) {
            Ok(()) => Verdict::Pass,
            Err(e) => Verdict::Fail(format!("{e:#}")),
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
    Ok(())
}

fn run_steps(root: &Path, steps: &[Step]) -> Result<()> {
    let mut failed: Vec<&str> = Vec::new();
    for step in steps {
        println!("\n\x1b[1m▶ {}\x1b[0m", step.label);
        if let Err(e) = run_step(root, step) {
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

fn run_step(root: &Path, step: &Step) -> Result<()> {
    match &step.action {
        Action::Task(f) => f(root).with_context(|| format!("step failed: {}", step.label)),
        Action::Cmd {
            program,
            args,
            cwd,
            target_dir,
        } => {
            let mut c = Command::new(program);
            c.args(args).current_dir(cwd);
            if let Some(dir) = target_dir {
                println!("  CARGO_TARGET_DIR={}", dir.display());
                c.env("CARGO_TARGET_DIR", dir);
            }
            let status = c
                .status()
                .with_context(|| format!("failed to spawn `{}`", step.label))?;
            if !status.success() {
                bail!("step failed: `{}` exited with {status}", step.label);
            }
            Ok(())
        }
    }
}

pub(crate) fn probe(root: &Path, p: &Probe) -> bool {
    match p {
        Probe::OnPath(names) => names.iter().any(|n| on_path(n)),
        Probe::Runs(program, args) => Command::new(program)
            .args(*args)
            .current_dir(root)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false),
        Probe::Reports(program, args, prefix) => Command::new(program)
            .args(*args)
            .current_dir(root)
            .stderr(std::process::Stdio::null())
            .output()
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

/// Whether `job` runs for `changed`: `Err` carries why it does not.
pub fn selection(job: &Job, changed: &[String]) -> Result<(), String> {
    match &job.filter {
        Filter::Always => Ok(()),
        Filter::SkipOnlyIf(unaffected) => {
            if changed
                .iter()
                .any(|f| !unaffected.iter().any(|u| u.matches(f)))
            {
                Ok(())
            } else {
                Err("every changed path is on its known-unaffected list".to_owned())
            }
        }
    }
}

/// Every directory `manifests` reach through `path` dependencies, transitively, as
/// root-relative prefixes ending in `/`.
#[cfg(test)]
pub fn path_dep_closure(root: &Path, manifests: &[&str]) -> Result<BTreeSet<String>> {
    use std::collections::VecDeque;
    let workspace_deps = read_toml(&root.join("Cargo.toml"))?
        .get("workspace")
        .and_then(|w| w.get("dependencies"))
        .and_then(|d| d.as_table())
        .cloned()
        .unwrap_or_default();

    let mut seen: BTreeSet<PathBuf> = BTreeSet::new();
    let mut queue: VecDeque<PathBuf> = VecDeque::new();
    for m in manifests {
        let dir = Path::new(m)
            .parent()
            .with_context(|| format!("manifest {m} has no parent directory"))?
            .to_path_buf();
        if seen.insert(dir.clone()) {
            queue.push_back(dir);
        }
    }
    while let Some(dir) = queue.pop_front() {
        let manifest = read_toml(&root.join(&dir).join("Cargo.toml"))?;
        let mut tables: Vec<&toml::Table> = Vec::new();
        collect_dep_tables(&manifest, &mut tables);
        if let Some(targets) = manifest.get("target").and_then(|t| t.as_table()) {
            for cfg in targets.values().filter_map(|v| v.as_table()) {
                collect_dep_tables(cfg, &mut tables);
            }
        }
        for table in tables {
            for (name, spec) in table {
                let rel = if let Some(p) = spec.get("path").and_then(|p| p.as_str()) {
                    Some(dir.join(p))
                } else if spec.get("workspace").and_then(|w| w.as_bool()) == Some(true) {
                    workspace_deps
                        .get(name)
                        .and_then(|d| d.get("path"))
                        .and_then(|p| p.as_str())
                        .map(PathBuf::from)
                } else {
                    None
                };
                if let Some(rel) = rel {
                    let norm = normalize(&rel).with_context(|| {
                        format!(
                            "{}: path dependency {name} leaves the workspace",
                            dir.display()
                        )
                    })?;
                    if seen.insert(norm.clone()) {
                        queue.push_back(norm);
                    }
                }
            }
        }
    }
    Ok(seen
        .into_iter()
        .map(|p| format!("{}/", p.to_string_lossy().replace('\\', "/")))
        .collect())
}

#[cfg(test)]
fn collect_dep_tables<'a>(t: &'a toml::Table, out: &mut Vec<&'a toml::Table>) {
    for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(d) = t.get(key).and_then(|d| d.as_table()) {
            out.push(d);
        }
    }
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
    let base = match explicit_base {
        Some(b) => Some(("--base".to_owned(), b)),
        None => local_base(root)?,
    };
    let Some((label, base)) = base else {
        eprintln!(
            "\x1b[33mci-job changed: no upstream and no origin/main, so no change set can be \
             computed. Running every per-push job{}.\x1b[0m",
            if with_act {
                " and every Linux job in act"
            } else {
                ""
            }
        );
        let runner = if with_act {
            Some(act::preflight()?)
        } else {
            None
        };
        let local = run_jobs(root, &per_push_jobs(), &[]);
        let linux = match runner {
            Some(r) => act::run_jobs(root, r, &act::linux_jobs()),
            None => Ok(()),
        };
        return both(local, linux);
    };
    let files = changed_files(root, &[&base])?;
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
    if files.is_empty() {
        println!(
            "ci-job summary:\n  no changed files; no job selected\nCI_JOB_RESULT: PASS (nothing to run)"
        );
        return Ok(());
    }
    let (run, skip) = partition(&files);
    let local = run_jobs(root, &run, &skip);
    let linux = match runner {
        Some(r) => act::run_jobs(root, r, &act::linux_jobs()),
        None => Ok(()),
    };
    both(local, linux)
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

fn partition(files: &[String]) -> Partition {
    let mut run = Vec::new();
    let mut skip = Vec::new();
    for j in per_push_jobs() {
        match selection(j, files) {
            Ok(()) => run.push(j),
            Err(why) => skip.push((j, why)),
        }
    }
    (run, skip)
}

/// `ci-job select --event <e> --base <sha>`: the hosted `changes` job's decision, as
/// `GITHUB_OUTPUT` lines on stdout. Anything but a pull request selects every job, so a push to
/// main always runs them all.
fn select_for_workflow(root: &Path, args: &[String]) -> Result<()> {
    let mut event = None;
    let mut base = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--event" => event = it.next().cloned(),
            "--base" => base = it.next().cloned(),
            other => bail!("ci-job select: unexpected argument '{other}'"),
        }
    }
    let event = event.context("ci-job select: --event <github.event_name> is required")?;
    let filtered: Vec<&Job> = per_push_jobs()
        .into_iter()
        .filter(|j| matches!(j.filter, Filter::SkipOnlyIf(_)))
        .collect();
    let decisions: Vec<(&Job, bool, String)> = if event != "pull_request" {
        filtered
            .into_iter()
            .map(|j| (j, true, format!("event {event} runs every job")))
            .collect()
    } else {
        let base = base
            .filter(|b| !b.is_empty())
            .context("ci-job select: a pull_request needs --base <base sha>")?;
        let files = changed_files(root, &[&base, "HEAD"])?;
        eprintln!(
            "ci-job select: {} file(s) changed since {base}",
            files.len()
        );
        filtered
            .into_iter()
            .map(|j| match selection(j, &files) {
                Ok(()) => (
                    j,
                    true,
                    "a changed path is not known to be unaffected".to_owned(),
                ),
                Err(why) => (j, false, why),
            })
            .collect()
    };
    for (j, on, why) in decisions {
        eprintln!("ci-job select: {} = {on} ({why})", j.name);
        println!("{}={on}", j.output_key());
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn root() -> PathBuf {
        crate::workspace_root().expect("the test binary runs inside the workspace")
    }

    fn names(_root: &Path, files: &[&str]) -> Vec<&'static str> {
        let files: Vec<String> = files.iter().map(|s| s.to_string()).collect();
        let (run, _) = partition(&files);
        run.into_iter().map(|j| j.name).collect()
    }

    fn tauri(files: &[&str]) -> bool {
        names(&root(), files).contains(&"tauri-suites")
    }

    /// `run`'s selection modes; a job named after one would be unreachable.
    const MODES: [&str; 8] = [
        "all",
        "changed",
        "act",
        LINT_NO_CLIPPY,
        "pre-push",
        "release-check",
        "select",
        "list",
    ];

    /// The local gate's lint drops exactly lint's whole-workspace clippy, which it runs over the
    /// reached packages instead; hosted CI's lint keeps it.
    #[test]
    fn lint_no_clippy_drops_only_the_workspace_clippy() {
        let all = steps(job("lint").unwrap(), &root());
        let dropped: Vec<&String> = all
            .iter()
            .filter(|s| is_workspace_clippy(s))
            .map(|s| &s.label)
            .collect();
        assert_eq!(
            dropped,
            ["cargo clippy --all-targets --all-features --workspace -- -D warnings"],
            "the hosted lint job must keep its one workspace clippy"
        );
        let kept = all.iter().filter(|s| !is_workspace_clippy(s)).count();
        assert_eq!(kept + 1, all.len());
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

    #[test]
    fn a_docs_only_change_selects_every_job_but_tauri_suites() {
        assert_eq!(
            names(&root(), &["docs/HANDOFF.md"]),
            [
                "lint",
                "frontend-static",
                "frontend-unit",
                "deps-security",
                "test"
            ]
        );
    }

    #[test]
    fn a_remote_link_change_selects_tauri_suites() {
        assert_eq!(
            names(&root(), &["crates/hylla-remote-link/src/lib.rs"]),
            [
                "lint",
                "frontend-static",
                "frontend-unit",
                "deps-security",
                "test",
                "tauri-suites"
            ]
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
        for name in ["test", "tauri-suites", "coverage"] {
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
        assert_eq!(s.len(), 1 + VITEST_PROJECTS.len());
        assert!(s.iter().all(|x| x.independent));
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

    #[test]
    fn app_and_mobile_changes_select_tauri_suites() {
        for f in ["app/src/App.tsx", "mobile/src-tauri/src/lib.rs"] {
            assert!(names(&root(), &[f]).contains(&"tauri-suites"), "{f}");
        }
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
            "crates/hylla-foundation/src/lib.rs",
            "Cargo.lock",
            "some/new/dir/file.txt",
            "SECURITY.md",
            "README.md",
            "xtask/src/ci_job.rs",
            ".github/workflows/ci.yml",
            ".github/actions/language-servers/action.yml",
            ".claude/tools/focus.py",
        ] {
            assert!(tauri(&[f]), "{f}");
        }
    }

    #[test]
    fn tauri_suites_is_skipped_only_when_every_path_is_unaffected() {
        let unaffected = [
            "docs/HANDOFF.md",
            "docs/evidence/run.json",
            ".claude/hooks/subagent_gate.py",
            ".claude/settings.json",
            "graphify-out/graph.json",
            "HYLLA.md",
            ".github/workflows/coverage.yml",
        ];
        assert!(!tauri(&unaffected));
        let mut mixed = unaffected.to_vec();
        mixed.push("app/src/lib/remote/rpc-vectors.json");
        assert!(tauri(&mixed));
    }

    #[test]
    fn unaffected_shapes_match_only_their_paths() {
        let md = Unaffected::UnderWithExt("docs/", ".md");
        assert!(md.matches("docs/a/b.md"));
        assert!(!md.matches("docs/a/b.toml"));
        assert!(!md.matches("app/docs/x.md"));
        let dir = Unaffected::Under("docs/evidence/");
        assert!(dir.matches("docs/evidence/x"));
        assert!(!dir.matches("docs/evidence-old/x"));
        let file = Unaffected::File("HYLLA.md");
        assert!(file.matches("HYLLA.md"));
        assert!(!file.matches("crates/x/HYLLA.md"));
        assert!(!file.matches("HYLLA.md.bak"));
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

    fn tauri_manifests() -> Vec<&'static str> {
        TAURI_MANIFESTS.iter().map(|(m, _)| *m).collect()
    }

    fn reads_skipped_by(unaffected: &[Unaffected]) -> Vec<String> {
        let dirs = path_dep_closure(&root(), &tauri_manifests()).unwrap();
        out_of_tree_reads(&root(), &dirs)
            .into_iter()
            .filter(|r| unaffected.iter().any(|u| u.matches(&r.target)))
            .map(|r| format!("{} reads {}", r.at, r.target))
            .collect()
    }

    #[test]
    fn out_of_tree_reads_are_never_on_the_unaffected_list() {
        let dirs = path_dep_closure(&root(), &tauri_manifests()).unwrap();
        let reads = out_of_tree_reads(&root(), &dirs);
        // Positive controls: the scan sees a manifest-relative read and an include.
        for want in [
            "app/tests/e2e/fixtures/embedding-declaration.json",
            "app/src/lib/remote/rpc-vectors.json",
        ] {
            assert!(
                reads.iter().any(|r| r.target == want),
                "scan missed {want}: {reads:#?}"
            );
        }
        let job = job("tauri-suites").unwrap();
        for r in &reads {
            assert!(
                selection(job, std::slice::from_ref(&r.target)).is_ok(),
                "{} reads {}, which tauri-suites' unaffected list would skip",
                r.at,
                r.target
            );
        }
    }

    #[test]
    fn the_read_scan_catches_a_list_that_skips_what_a_test_reads() {
        let hit = reads_skipped_by(&[Unaffected::Under("app/src/lib/remote/")]);
        assert!(
            hit.iter()
                .any(|h| h.ends_with("reads app/src/lib/remote/rpc-vectors.json")),
            "{hit:?}"
        );
        assert!(reads_skipped_by(TAURI_UNAFFECTED).is_empty());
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
    fn closure_reaches_the_link_crate_and_its_shared_deps() {
        let closure = path_dep_closure(&root(), &tauri_manifests()).unwrap();
        for d in [
            "app/src-tauri/",
            "mobile/src-tauri/",
            "crates/hylla-remote-link/",
            "crates/hylla-fe-api/",
            "crates/hylla-model/",
        ] {
            assert!(closure.contains(d), "{d} missing from {closure:?}");
        }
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
