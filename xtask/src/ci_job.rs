//! `cargo xtask ci-job <name>`: every hosted CI job's checks as a local entry point.
//!
//! The workflow YAML keeps only runner setup and calls these entry points, so a contributor runs
//! byte-for-byte what GitHub runs before spending runner minutes on it. `workflow_drift` fails the
//! lint job if a workflow job stops calling its entry point or runs checks of its own.
//!
//! Path filters live here and nowhere else. The pre-push hook evaluates them against the local
//! change set; the workflow's `changes` job evaluates them against the PR by calling
//! `ci-job select`, so neither side holds a second copy of the list.

use std::collections::{BTreeSet, VecDeque};
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::{COVERAGE_FLOOR, env_guard, foundation, test_doubles_guard, workflow_drift};

pub const CI_WORKFLOW: &str = ".github/workflows/ci.yml";
pub const COVERAGE_WORKFLOW: &str = ".github/workflows/coverage.yml";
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
    /// On a PR the job runs only when a changed path sits under `roots` or under any crate
    /// `manifests` reach through path dependencies. The closure is derived from the manifests so a
    /// new shared crate joins the filter without anyone editing a list.
    Paths {
        roots: &'static [&'static str],
        manifests: &'static [&'static str],
    },
}

pub enum Probe {
    /// Any one of these executables on PATH.
    OnPath(&'static [&'static str]),
    /// This command exits zero.
    Runs(&'static str, &'static [&'static str]),
    /// A file relative to the workspace root.
    File(&'static str),
    /// An absolute directory the job's scripts require.
    Dir(&'static str),
}

pub struct Tool {
    pub what: &'static str,
    pub probe: Probe,
    pub hint: &'static str,
}

pub struct Job {
    pub name: &'static str,
    pub workflow: &'static str,
    pub host: Host,
    /// Part of `all` and `changed`. Nightly coverage is run by name only: an instrumented build is
    /// a third artifact tree nobody should pay for on every push.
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

pub const TAURI_ROOTS: &[&str] = &[
    "app/",
    "mobile/",
    "crates/hylla-remote-link/",
    "Cargo.toml",
    "rust-toolchain.toml",
    ".cargo/",
    ".config/nextest.toml",
    ".github/workflows/ci.yml",
    "xtask/",
];
pub const TAURI_MANIFESTS: &[&str] = &["app/src-tauri/Cargo.toml", "mobile/src-tauri/Cargo.toml"];

pub const JOBS: &[Job] = &[
    Job {
        name: "lint",
        workflow: CI_WORKFLOW,
        host: Host::Any,
        per_push: true,
        filter: Filter::Always,
        tools: &[
            Tool {
                what: "rustfmt",
                probe: Probe::Runs("cargo", &["fmt", "--version"]),
                hint: "rustup component add rustfmt",
            },
            Tool {
                what: "clippy",
                probe: Probe::Runs("cargo", &["clippy", "--version"]),
                hint: "rustup component add clippy",
            },
            Tool {
                what: "python3",
                probe: Probe::OnPath(&["python3"]),
                hint: "install Python 3 (python.org or your package manager)",
            },
            Tool {
                what: "/private/tmp",
                probe: Probe::Dir("/private/tmp"),
                hint: "sudo mkdir -p /private/tmp && sudo chmod 1777 /private/tmp \
                       (the cascade scratch tests confine themselves under it)",
            },
        ],
    },
    Job {
        name: "frontend-static",
        workflow: CI_WORKFLOW,
        host: Host::Any,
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
        name: "test",
        workflow: CI_WORKFLOW,
        host: Host::Any,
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
            Tool {
                what: "typescript-language-server",
                probe: Probe::OnPath(&["typescript-language-server"]),
                hint: "npm install -g typescript-language-server typescript",
            },
            // typescript-language-server drives tsserver, which the typescript 7.x package no
            // longer ships; without it every foundation ingest times out in `initialize`.
            Tool {
                what: "tsserver",
                probe: Probe::OnPath(&["tsserver"]),
                hint: "npm install -g typescript@6 (the version the test job installs; \
                       typescript 7.x ships no tsserver)",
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
        per_push: true,
        filter: Filter::Paths {
            roots: TAURI_ROOTS,
            manifests: TAURI_MANIFESTS,
        },
        tools: &[NEXTEST],
    },
    Job {
        name: "coverage",
        workflow: COVERAGE_WORKFLOW,
        host: Host::Any,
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
];

pub fn job(name: &str) -> Option<&'static Job> {
    JOBS.iter().find(|j| j.name == name)
}

enum Action {
    Cmd {
        program: &'static str,
        args: Vec<String>,
        cwd: PathBuf,
        target_dir: Option<PathBuf>,
    },
    Task(fn(&Path) -> Result<()>),
}

struct Step {
    label: String,
    action: Action,
}

fn cmd(root: &Path, program: &'static str, args: &[&str]) -> Step {
    Step {
        label: format!("{program} {}", args.join(" ")),
        action: Action::Cmd {
            program,
            args: args.iter().map(|a| a.to_string()).collect(),
            cwd: root.to_path_buf(),
            target_dir: None,
        },
    }
}

fn task(label: &str, f: fn(&Path) -> Result<()>) -> Step {
    Step {
        label: label.to_owned(),
        action: Action::Task(f),
    }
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

fn steps(job: &Job, root: &Path) -> Vec<Step> {
    match job.name {
        "lint" => vec![
            task("workflow drift", workflow_drift::check),
            task("env-guard", env_guard::check),
            task("test-doubles-guard", test_doubles_guard::check),
            cmd(root, "cargo", &["fmt", "--all", "--", "--check"]),
            cmd(
                root,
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
            ),
            // The sweep deletes scratch without asking, so its guards need a test nothing skips.
            cmd(
                root,
                "python3",
                &["-B", ".claude/skills/cascade/reap_test.py"],
            ),
            cmd(
                root,
                "python3",
                &["-B", ".claude/skills/cascade/worktrees_test.py"],
            ),
        ],
        // Binaries run from node_modules/.bin, never through a pnpm script: the script
        // indirection has masked an exit status.
        "frontend-static" => {
            let app = root.join("app");
            vec![
                in_dir(
                    cmd(
                        root,
                        "node_modules/.bin/tsc",
                        &["--noEmit", "-p", "tsconfig.json"],
                    ),
                    app.clone(),
                ),
                in_dir(
                    cmd(
                        root,
                        "node_modules/.bin/tsc",
                        &["--noEmit", "-p", "tsconfig.e2e.json"],
                    ),
                    app.clone(),
                ),
                in_dir(
                    cmd(
                        root,
                        "node_modules/.bin/biome",
                        &["lint", "./src", "./tests"],
                    ),
                    app,
                ),
            ]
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
        ],
        "tauri-suites" => {
            let mut out = Vec::new();
            for (manifest, suffix) in [
                ("mobile/src-tauri/Cargo.toml", "-mobile"),
                ("app/src-tauri/Cargo.toml", "-tauri"),
            ] {
                for tail in [&["--no-run"][..], &["--no-fail-fast"][..]] {
                    let mut args = vec!["nextest", "run", "--locked", "--manifest-path", manifest];
                    args.extend_from_slice(tail);
                    out.push(with_sibling_target(cmd(root, "cargo", &args), suffix));
                }
            }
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
            ]
        }
        other => unreachable!("job {other} is registered without steps"),
    }
}

/// Entry point for `cargo xtask ci-job <args>`.
pub fn run(root: &Path, args: &[String]) -> Result<()> {
    match args.first().map(String::as_str) {
        Some("all") => run_jobs(root, &per_push_jobs(), &[]),
        Some("changed") => changed(root),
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
        "usage: cargo xtask ci-job <{}|all|changed|list|select --event <e> --base <sha>>",
        names.join("|")
    )
}

fn per_push_jobs() -> Vec<&'static Job> {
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
        let verdict = match run_steps(root, &steps(j, root)) {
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
    for step in steps {
        println!("\n\x1b[1m▶ {}\x1b[0m", step.label);
        match &step.action {
            Action::Task(f) => f(root).with_context(|| format!("step failed: {}", step.label))?,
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
            }
        }
    }
    Ok(())
}

fn probe(root: &Path, p: &Probe) -> bool {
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
        Probe::File(rel) => root.join(rel).is_file(),
        Probe::Dir(abs) => Path::new(abs).is_dir(),
    }
}

fn on_path(name: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| is_executable(&dir.join(name)))
}

#[cfg(unix)]
fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata()
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(p: &Path) -> bool {
    p.is_file() || p.with_extension("exe").is_file() || p.with_extension("cmd").is_file()
}

/// Why `job` runs for `changed`, or why it does not.
pub fn selection(job: &Job, changed: &[String], closure: &BTreeSet<String>) -> Result<(), String> {
    match &job.filter {
        Filter::Always => Ok(()),
        Filter::Paths { roots, .. } => {
            let hit = changed.iter().find(|f| {
                roots.iter().any(|r| path_matches(f, r))
                    || closure.iter().any(|r| path_matches(f, r))
            });
            match hit {
                Some(_) => Ok(()),
                None => Err("no changed path under its filter".to_owned()),
            }
        }
    }
}

fn path_matches(file: &str, filter: &str) -> bool {
    if filter.ends_with('/') {
        file.starts_with(filter)
    } else {
        file == filter
    }
}

/// Every directory `manifests` reach through `path` dependencies, transitively, as
/// root-relative prefixes ending in `/`.
pub fn path_dep_closure(root: &Path, manifests: &[&str]) -> Result<BTreeSet<String>> {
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

fn collect_dep_tables<'a>(t: &'a toml::Table, out: &mut Vec<&'a toml::Table>) {
    for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(d) = t.get(key).and_then(|d| d.as_table()) {
            out.push(d);
        }
    }
}

fn read_toml(path: &Path) -> Result<toml::Table> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    text.parse::<toml::Table>()
        .with_context(|| format!("parsing {}", path.display()))
}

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

fn git(root: &Path, args: &[&str]) -> Result<Option<String>> {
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

fn changed_files(root: &Path, args: &[&str]) -> Result<Vec<String>> {
    let mut full = vec!["diff", "--name-only", "--no-renames"];
    full.extend_from_slice(args);
    let out = git(root, &full)?.with_context(|| format!("`git {}` failed", full.join(" ")))?;
    Ok(out
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect())
}

/// The merge-base the pre-push hook compares against: the upstream if one is set, else
/// `origin/main`. `None` when neither resolves.
fn local_base(root: &Path) -> Result<Option<(String, String)>> {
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

/// `ci-job changed`: per-push jobs whose filters match the change set against the merge-base.
/// The working tree is compared, not only commits, because the checks run on the working tree.
fn changed(root: &Path) -> Result<()> {
    let Some((label, base)) = local_base(root)? else {
        eprintln!(
            "\x1b[33mci-job changed: no upstream and no origin/main, so no change set can be \
             computed. Running every per-push job.\x1b[0m"
        );
        return run_jobs(root, &per_push_jobs(), &[]);
    };
    let files = changed_files(root, &[&base])?;
    println!(
        "ci-job changed: {} file(s) differ from merge-base {} ({label})",
        files.len(),
        &base[..base.len().min(12)]
    );
    if files.is_empty() {
        println!(
            "ci-job summary:\n  no changed files; no job selected\nCI_JOB_RESULT: PASS (nothing to run)"
        );
        return Ok(());
    }
    let (run, skip) = partition(root, &files)?;
    run_jobs(root, &run, &skip)
}

type Partition = (Vec<&'static Job>, Vec<(&'static Job, String)>);

fn partition(root: &Path, files: &[String]) -> Result<Partition> {
    let mut run = Vec::new();
    let mut skip = Vec::new();
    for j in per_push_jobs() {
        let closure = match &j.filter {
            Filter::Paths { manifests, .. } => path_dep_closure(root, manifests)?,
            Filter::Always => BTreeSet::new(),
        };
        match selection(j, files, &closure) {
            Ok(()) => run.push(j),
            Err(why) => skip.push((j, why)),
        }
    }
    Ok((run, skip))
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
        .filter(|j| matches!(j.filter, Filter::Paths { .. }))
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
        let mut out = Vec::new();
        for j in filtered {
            let Filter::Paths { manifests, .. } = &j.filter else {
                unreachable!()
            };
            let closure = path_dep_closure(root, manifests)?;
            match selection(j, &files, &closure) {
                Ok(()) => out.push((j, true, "a changed path matches".to_owned())),
                Err(why) => out.push((j, false, why)),
            }
        }
        out
    };
    for (j, on, why) in decisions {
        eprintln!("ci-job select: {} = {on} ({why})", j.name);
        println!("{}={on}", j.output_key());
    }
    Ok(())
}

/// `cargo xtask install-hooks`: point this clone's git at the tracked `.githooks/`.
pub fn install_hooks(root: &Path) -> Result<()> {
    let hook = root.join(".githooks/pre-push");
    if !hook.is_file() {
        bail!("{} is missing", hook.display());
    }
    // Git skips a non-executable hook with only a hint, which would silently disable the check.
    if !is_executable(&hook) {
        bail!(
            "{} is not executable; git would skip it. Run: chmod +x .githooks/pre-push",
            hook.display()
        );
    }
    let status = Command::new("git")
        .args(["config", "--local", "core.hooksPath", ".githooks"])
        .current_dir(root)
        .status()
        .context("failed to spawn git")?;
    if !status.success() {
        bail!("`git config --local core.hooksPath .githooks` exited with {status}");
    }
    println!(
        "core.hooksPath = .githooks (this clone only). `git push` now runs \
         `cargo xtask ci-job changed`; `git push --no-verify` bypasses it, CI does not."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        crate::workspace_root()
    }

    fn names(root: &Path, files: &[&str]) -> Vec<&'static str> {
        let files: Vec<String> = files.iter().map(|s| s.to_string()).collect();
        let (run, _) = partition(root, &files).unwrap();
        run.into_iter().map(|j| j.name).collect()
    }

    /// `run`'s selection modes; a job named after one would be unreachable.
    const MODES: [&str; 4] = ["all", "changed", "select", "list"];

    #[test]
    fn job_names_are_unique_and_never_a_mode() {
        let mut seen = BTreeSet::new();
        for j in JOBS {
            assert!(seen.insert(j.name), "duplicate job {}", j.name);
            assert!(!MODES.contains(&j.name), "job {} shadows a mode", j.name);
            assert!(!steps(j, &root()).is_empty(), "job {} runs nothing", j.name);
        }
    }

    #[test]
    fn a_docs_only_change_selects_every_job_but_tauri_suites() {
        assert_eq!(
            names(&root(), &["docs/HANDOFF.md"]),
            ["lint", "frontend-static", "test"]
        );
    }

    #[test]
    fn a_remote_link_change_selects_tauri_suites() {
        assert_eq!(
            names(&root(), &["crates/hylla-remote-link/src/lib.rs"]),
            ["lint", "frontend-static", "test", "tauri-suites"]
        );
    }

    #[test]
    fn app_and_mobile_changes_select_tauri_suites() {
        for f in ["app/src/App.tsx", "mobile/src-tauri/src/lib.rs"] {
            assert!(names(&root(), &[f]).contains(&"tauri-suites"), "{f}");
        }
    }

    #[test]
    fn a_shared_path_dependency_selects_tauri_suites() {
        // hylla-model reaches app/src-tauri only through its path deps, never through TAURI_ROOTS.
        assert!(!TAURI_ROOTS.iter().any(|r| r.contains("hylla-model")));
        assert!(names(&root(), &["crates/hylla-model/src/lib.rs"]).contains(&"tauri-suites"));
    }

    #[test]
    fn a_crate_outside_the_closure_does_not_select_tauri_suites() {
        let closure = path_dep_closure(&root(), TAURI_MANIFESTS).unwrap();
        assert!(!closure.contains("crates/hylla-foundation/"), "{closure:?}");
        assert!(!names(&root(), &["crates/hylla-foundation/src/lib.rs"]).contains(&"tauri-suites"));
    }

    #[test]
    fn closure_reaches_the_link_crate_and_its_shared_deps() {
        let closure = path_dep_closure(&root(), TAURI_MANIFESTS).unwrap();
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
    fn a_filter_prefix_never_matches_a_longer_sibling() {
        assert!(path_matches("app/x", "app/"));
        assert!(!path_matches("apple/x", "app/"));
        assert!(path_matches("Cargo.toml", "Cargo.toml"));
        assert!(!path_matches("crates/x/Cargo.toml", "Cargo.toml"));
        assert!(!path_matches("Cargo.tomlx", "Cargo.toml"));
    }

    #[test]
    fn nightly_coverage_is_not_per_push() {
        assert!(!per_push_jobs().iter().any(|j| j.name == "coverage"));
        assert!(job("coverage").is_some());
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
