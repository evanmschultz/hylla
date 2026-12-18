//! `cargo xtask check-mine`: the checks the hosted gate will run on this change, run here first.
//!
//! The change is every path that differs between the merge-base of `--base` (`origin/main` by
//! default) and HEAD, and the working tree: committed, staged and unstaged files, and untracked
//! files git does not ignore, since a builder runs this before it commits. The hosted gate's
//! `changes` job plans it with the gate map; this command calls the same functions
//! ([`gate_map::plan_with`], [`gate_map::job_selection`], [`gate_map::test_packages`],
//! [`gate_map::gate_filterset`]) and takes the single checks out of the jobs' own steps
//! ([`ci_job::job_steps`]), so neither the map nor a job's commands are copied here.
//!
//! Light checks run here: in process, or as a plain command. Every heavy one runs one at a time.
//! Clippy, nextest and a vitest run of folders and named test files go through the run service
//! client, each under a new key. Stand-ins and rustdoc go by route 2, the old two locks
//! ([`How::Locked`]). The service admits no `cargo xtask` command except `ci-job`, and its
//! sealed environment does not carry lint's `RUSTDOCFLAGS`.
//! Each hosted job, or part of one, that this command does not run is one `LEFT` line with the
//! reason. It runs a reached Tauri crate's clippy, as `tauri-suites` words it, and never the Tauri
//! suites' tests, the real-app, WebDriver or browser suites, a whole vitest suite, the macOS job as
//! such, mutation, coverage or a whole-workspace round.

use std::borrow::Borrow;
use std::collections::BTreeSet;
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};

use crate::ci_job::{self, StepView};
use crate::gate_map::{self, Graph, Packages, Plan, Tier, Vitest};
use crate::{dep_hygiene, doc_counts, doc_foundation, licences, no_fonts};
use xtask::heavy_run;

use lane_hold::Guard;

/// The run service client, written out as the rules for heavy runs ask.
pub const HEAVY_CLIENT: &str = "/Volumes/HyllaBuild/heavy-bin/heavy";
/// Where the service keeps each run's output, for a client that names no output line.
const RUNS_DIR: &str = "/Volumes/HyllaBuild/heavy-queue/runs";
const DEFAULT_BASE: &str = "origin/main";
const FOUNDATION: &str = "hylla-foundation";
/// Workspace packages whose tests ask test support to build a stand-in program.
const STAND_IN_CONSUMERS: [&str; 4] = ["hylla-cli", "hylla-core", "hylla-fe-api", "xtask"];
/// The holder name route 2's lock line carries for a check this command runs under the locks.
const LOCK_HOLDER: &str = "check-mine";
/// What a check run by route 2 says in its result line.
const ROUTE_2: &str = "route 2";
/// How many of a command's last output lines its FAIL line shows.
const TAIL_LINES: usize = 20;
/// The FAIL line's name for a run service client that is not there.
const CLIENT_CHECK: &str = "heavy-client";
/// The FAIL line's name for a plan that could not be made under the lock.
const PLAN_CHECK: &str = "plan";
/// The client's exit code for a denial: nothing ran.
const DENIED_EXIT: i32 = 77;
/// The two hosts the dependency scans fetch from; either unreachable means offline.
const ONLINE_PROBES: [&str; 2] = ["https://api.osv.dev/", "https://github.com/"];

/// The words of a cfg predicate, spaces removed, that only a Linux build compiles.
const LINUX_ONLY: [&str; 3] = [
    r#"target_os="linux""#,
    r#"not(target_os="macos")"#,
    r#"not(target_vendor="apple")"#,
];
/// Each Tauri crate's graph and the gate map's tier for its clippy, which `tauri-suites` runs.
const TAURI_CLIPPY: [(Graph, Tier); 2] = [
    (Graph::Desktop, Tier::TauriClippy),
    (Graph::Mobile, Tier::MobileClippy),
];
/// What opens a cfg predicate in Rust source or a manifest's target table.
const CFG_OPENERS: [&str; 3] = ["cfg(", "cfg_attr(", "cfg!("];
/// The app files that set biome's version or its rules: a change to one is checked over the whole
/// app, as the hosted job checks it.
const BIOME_CONFIG: [&str; 4] = [
    "app/biome.json",
    "app/biome.jsonc",
    "app/package.json",
    "app/pnpm-lock.yaml",
];
/// nextest's exit code (`NO_TESTS_RUN`) and its error words when a filter selects no test. The
/// hosted jobs pass `--no-tests=warn`, which the run service refuses, so this run reads them.
const NEXTEST_NO_TESTS_EXIT: i32 = 4;
const NEXTEST_NO_TESTS: &str = "no tests to run";

const USAGE: &str = "usage: cargo xtask check-mine [--base <rev>] [--list] [--only <check>[,<check>...]]... [--fail-fast]";

/// A command and the folder it runs in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cmd {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// Arguments that make `program` print its version: a check whose tool is not installed is a
    /// SKIP, not a FAIL. `None` when a failed start already says so.
    pub probe: Option<Vec<String>>,
}

/// How one check runs.
pub enum How {
    /// In this process: a check a job runs as a task. The label is the job's own.
    Task(String, fn(&Path) -> Result<()>),
    /// Here, as a light command.
    Light(Cmd),
    /// Here, as a light command that reads the network: a SKIP when offline.
    Online(Cmd),
    /// Through the run service: the words after `--`.
    Heavy(Vec<String>),
    /// By route 2, from this process: the words and the env pairs the program gets, run under
    /// the old two locks as `cargo xtask heavy-run --wait` runs it. Used for the stand-in build
    /// (the service admits only `ci-job` under `cargo xtask`) and rustdoc (needs `RUSTDOCFLAGS`).
    Locked(Vec<String>, Vec<(String, String)>),
}

impl How {
    /// Whether it waits for a heavy slot: a builder hears every other verdict first.
    fn is_heavy(&self) -> bool {
        matches!(self, How::Heavy(_) | How::Locked(..))
    }
}

pub struct Check {
    /// What `--only` takes.
    pub name: String,
    pub how: How,
}

/// The checks of one change, and each hosted job or part of one they leave to GitHub.
pub struct Derived {
    /// Why the plan selects every job, when it does.
    pub everything: Option<String>,
    pub checks: Vec<Check>,
    pub left: Vec<(String, String)>,
}

/// `s` in lower case, every run of other characters one `-`.
fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_owned()
}

/// The cargo graph a manifest or its folder names: `workspace` for the root one.
fn graph_name(path: &str) -> String {
    let dir = path
        .strip_suffix("Cargo.toml")
        .unwrap_or(path)
        .trim_end_matches('/');
    if dir.is_empty() || dir == "." {
        "workspace".to_owned()
    } else {
        slug(dir)
    }
}

/// The graph of the `--manifest-path` in `words`, or the root one.
fn manifest_graph<S: AsRef<str>>(words: &[S]) -> String {
    words
        .iter()
        .map(AsRef::as_ref)
        .skip_while(|w| *w != "--manifest-path")
        .nth(1)
        .map_or_else(|| "workspace".to_owned(), graph_name)
}

/// The name of one of the first steps: its kind and its graph.
fn first_step_name(label: &str) -> String {
    let words: Vec<&str> = label.split_whitespace().collect();
    let kind = if words.contains(&"fmt") {
        "fmt"
    } else if words.contains(&"metadata") {
        "locked-read"
    } else {
        return slug(label);
    };
    format!("{kind}-{}", manifest_graph(&words))
}

/// Whether `text` holds a cfg predicate that only a Linux build compiles. A predicate ends at its
/// closing parenthesis, or at a character no predicate holds.
fn linux_only(text: &str) -> bool {
    let flat: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    CFG_OPENERS.iter().any(|opener| {
        flat.match_indices(opener).any(|(i, _)| {
            let mut depth = 1;
            let inner: String = flat[i + opener.len()..]
                .chars()
                .take_while(|c| {
                    match c {
                        '(' => depth += 1,
                        ')' => depth -= 1,
                        _ => {}
                    }
                    depth > 0 && !matches!(c, ']' | ';' | '{' | '}')
                })
                .collect();
            LINUX_ONLY.iter().any(|g| inner.contains(g))
        })
    })
}

fn is_cargo_input(path: &str) -> bool {
    let file = path.rsplit('/').next().unwrap_or(path);
    matches!(file, "Cargo.toml" | "Cargo.lock")
}

/// The workspace packages that own a changed path, by name.
fn owners(pkgs: &Packages, changed: &[String]) -> Vec<String> {
    let names: BTreeSet<String> = changed
        .iter()
        .filter_map(|c| pkgs.owner(c))
        .map(|i| &pkgs.0[i])
        .filter(|p| p.graph == Graph::Workspace)
        .map(|p| p.name.clone())
        .collect();
    names.into_iter().collect()
}

fn dash_p(names: &[String]) -> Vec<String> {
    names
        .iter()
        .flat_map(|n| ["-p".to_owned(), n.clone()])
        .collect()
}

fn words(w: &[&str]) -> Vec<String> {
    w.iter().map(|s| (*s).to_owned()).collect()
}

/// The service's words for a clippy run over `names`, warnings denied as lint's are.
pub fn clippy_argv(names: &[String]) -> Vec<String> {
    let mut a = words(&[
        "cargo",
        "clippy",
        "--locked",
        "--all-targets",
        "--all-features",
    ]);
    a.extend(dash_p(names));
    a.extend(words(&["--", "-D", "warnings"]));
    a
}

/// The service's words for a rustdoc run over `names`, with every feature as lint's whole-workspace
/// rustdoc check builds them.
pub fn rustdoc_argv(names: &[String]) -> Vec<String> {
    let mut a = words(&["cargo"]);
    a.extend(ci_job::packages_doc(names));
    a
}

/// The env lint's rustdoc check runs under, so a run here fails on what fails there.
pub fn rustdoc_env() -> Vec<(String, String)> {
    vec![("RUSTDOCFLAGS".to_owned(), ci_job::RUSTDOC_FLAGS.to_owned())]
}

/// The service's words for one nextest run of `names`, under the gate's own filter, built with
/// every feature as the hosted test archive is.
pub fn nextest_argv(names: &[String]) -> Vec<String> {
    let mut a = words(&["cargo", "nextest", "run", "--locked", "--all-features"]);
    a.extend(dash_p(names));
    a.push("-E".to_owned());
    a.push(gate_map::gate_filterset(names));
    a.push("--no-fail-fast".to_owned());
    a
}

/// The paths, relative to `project`, a run standing for a related run of `files` takes: a test
/// file itself (a walker or a reader the plan names), and the folder of any other file, whose
/// tests stand for the ones that import it; and the files no such path holds: outside the
/// project, or at its top.
fn vitest_folders(project: &str, files: &BTreeSet<String>) -> (Vec<String>, Vec<String>) {
    let prefix = format!("{project}/");
    let mut paths: BTreeSet<String> = BTreeSet::new();
    let mut outside = Vec::new();
    for f in files {
        match f.strip_prefix(&prefix) {
            Some(rest) if rest.contains(".test.") => {
                paths.insert(rest.to_owned());
            }
            Some(rest) => match rest.rsplit_once('/') {
                Some((dir, _)) => {
                    paths.insert(format!("{dir}/"));
                }
                None => outside.push(f.clone()),
            },
            None => outside.push(f.clone()),
        }
    }
    // A path inside a kept folder adds nothing: vitest's filter already matches it.
    let kept: Vec<String> = paths
        .iter()
        .filter(|d| {
            !paths
                .iter()
                .any(|o| o != *d && o.ends_with('/') && d.starts_with(o.as_str()))
        })
        .cloned()
        .collect();
    (kept, outside)
}

/// The checks `p` (the plan of `changed`) asks for, in `root`. `mac` is what the nightly's
/// `mac-crates` job would test, by package name. `read` gives a changed file's text, when it has one.
pub fn derive(
    root: &Path,
    pkgs: &Packages,
    p: &Plan,
    changed: &[String],
    mac: &[String],
    read: &dyn Fn(&str) -> Option<String>,
) -> Derived {
    let selection = gate_map::job_selection(p);
    let on = |job: &str| selection.iter().any(|(j, r)| *j == job && r.is_ok());
    let everything = p.everything.clone();
    let mut checks: Vec<Check> = Vec::new();
    let mut left: Vec<(String, String)> = Vec::new();
    let leave = |left: &mut Vec<(String, String)>, job: &str, why: String| {
        left.push((job.to_owned(), why));
    };
    let mine = owners(pkgs, changed);
    let mut reached: Vec<String> = p.workspace(pkgs).iter().map(|x| x.name.clone()).collect();
    reached.sort();

    // The hosted `quick` job runs these on every pull request; each takes seconds.
    let first = ci_job::job_steps(ci_job::FIRST_STEPS, root);
    let first_labels: BTreeSet<String> = first.iter().map(|(l, _)| l.clone()).collect();
    for (label, view) in first {
        checks.push(step_check(first_step_name(&label), label, view));
    }

    let rust_changed = changed
        .iter()
        .any(|c| c.ends_with(".rs") || is_cargo_input(c));
    let cargo_changed = changed.iter().any(|c| is_cargo_input(c));
    let mut rustdoc: Option<Check> = None;
    if on("lint") {
        for (label, view) in ci_job::job_steps("lint", root) {
            if first_labels.contains(&label) || is_own_doc_check(&label) {
                continue;
            }
            match view {
                StepView::Task(f) => checks.push(Check {
                    name: format!("lint-{}", slug(&label)),
                    how: How::Task(label, f),
                }),
                // The phone suite's team-id test: one vitest file, light enough to run here.
                StepView::Cmd { program, args, cwd }
                    if args.iter().any(|a| a == ci_job::TEAM_ID_TEST) =>
                {
                    checks.push(Check {
                        name: "lint-team-id".to_owned(),
                        how: How::Light(Cmd {
                            program,
                            args,
                            cwd,
                            probe: None,
                        }),
                    });
                }
                StepView::Cmd { .. } => {}
            }
        }
        // Unused dependencies follow the sources; duplicates follow only the manifests and locks.
        if rust_changed {
            for args in dep_hygiene::unused_args() {
                let graph = graph_name(args.last().map_or(".", String::as_str));
                checks.push(cargo_light(
                    root,
                    format!("unused-deps-{graph}"),
                    args,
                    "shear",
                ));
            }
        }
        if cargo_changed {
            for args in dep_hygiene::duplicate_args() {
                let graph = manifest_graph(&args);
                checks.push(cargo_light(
                    root,
                    format!("duplicate-deps-{graph}"),
                    args,
                    "deny",
                ));
            }
        }
        let clippy: &[String] = if everything.is_some() {
            &mine
        } else if gate_map::reaches_workspace_builds(p) {
            &reached
        } else {
            &[]
        };
        if !clippy.is_empty() {
            checks.push(Check {
                name: "clippy".to_owned(),
                how: How::Heavy(clippy_argv(clippy)),
            });
            rustdoc = Some(Check {
                name: "rustdoc".to_owned(),
                how: How::Locked(rustdoc_argv(clippy), rustdoc_env()),
            });
        }
        let mut parts: Vec<&str> = Vec::new();
        // A pull request's lint builds no docs: the hosted gate's docs job builds the reached
        // packages' docs, and main's push run and the nightly build every package's.
        let docs_whole = if clippy.is_empty() {
            "the workspace rustdoc check"
        } else {
            "rustdoc of every other workspace package"
        };
        if let Some(why) = &everything {
            if clippy.is_empty() {
                parts.push("clippy of every workspace package");
            } else {
                parts.push("clippy of every other workspace package");
            }
            leave(
                &mut left,
                "lint",
                format!(
                    "{}: the plan selects every job ({why}). {docs_whole}: the hosted gate's \
                     docs job builds every package's docs",
                    lint_rest(&mut parts, rust_changed, cargo_changed)
                ),
            );
        } else {
            let mut docs = String::new();
            if gate_map::reaches_workspace_builds(p) {
                if clippy.is_empty() {
                    parts.push(
                        "the workspace clippy, which the change reaches through no one package",
                    );
                }
                docs = format!(
                    ". {docs_whole}: main's push run and the nightly, after the merge; a pull \
                     request's docs job builds only the reached packages"
                );
            }
            leave(
                &mut left,
                "lint",
                format!(
                    "{}: lint runs them whole on GitHub{docs}",
                    lint_rest(&mut parts, rust_changed, cargo_changed)
                ),
            );
        }
    }

    if on("test") {
        // The gate's default filter runs no foundation test, so a run of it here finds none.
        let names: Vec<String> = if everything.is_some() {
            mine.iter().filter(|n| *n != FOUNDATION).cloned().collect()
        } else {
            gate_map::test_packages(pkgs, p)
                .split(' ')
                .filter(|n| !n.is_empty() && *n != FOUNDATION && *n != "--workspace")
                .map(str::to_owned)
                .collect()
        };
        if names
            .iter()
            .any(|n| STAND_IN_CONSUMERS.contains(&n.as_str()))
        {
            checks.push(Check {
                name: "stand-ins".to_owned(),
                how: How::Locked(words(&["cargo", "xtask", "stand-ins"]), Vec::new()),
            });
        }
        if !names.is_empty() {
            checks.push(Check {
                name: "tests".to_owned(),
                how: How::Heavy(nextest_argv(&names)),
            });
        }
        if let Some(why) = &everything {
            leave(
                &mut left,
                "test",
                format!(
                    "the tests of every {}workspace package, in six partitions: the plan selects \
                     every job ({why})",
                    if names.is_empty() { "" } else { "other " }
                ),
            );
        }
        let not_here: Vec<&str> = mac
            .iter()
            .map(String::as_str)
            .filter(|m| !names.iter().any(|n| n == m))
            .collect();
        if !not_here.is_empty() {
            leave(
                &mut left,
                "mac-crates",
                format!("the macOS tests of {}", not_here.join(" ")),
            );
        }
    }

    // After the tests: under --fail-fast a rustdoc fault never hides their verdict.
    checks.extend(rustdoc);

    if everything.is_some()
        || on("lint")
        || changed.iter().any(|c| {
            c.starts_with("docs/") || (c.starts_with("crates/") && c.ends_with("/Cargo.toml"))
        })
    {
        // Lint's two document checks, run once under their own names. They read the docs and
        // the crate manifests, so a change of those runs them here even when lint is not selected.
        checks.push(task(
            "doc-counts",
            "cargo xtask doc-counts",
            doc_counts::check,
        ));
        checks.push(task(
            "doc-foundation",
            "cargo xtask doc-foundation",
            doc_foundation::check,
        ));
    }

    if on("frontend-static") {
        checks.push(task(
            "no-font-sources",
            "no font sources or declared font packages",
            no_fonts::check,
        ));
        let biome_whole = changed.iter().any(|c| BIOME_CONFIG.contains(&c.as_str()));
        let app_files: Vec<String> = changed
            .iter()
            .filter(|c| c.starts_with("app/") && !c.starts_with("app/src-tauri/"))
            .filter(|c| root.join(c).is_file())
            .map(|c| c["app/".len()..].to_owned())
            .collect();
        for (_, view) in ci_job::job_steps("frontend-static", root) {
            let StepView::Cmd { program, args, cwd } = view else {
                continue;
            };
            match program.file_name().and_then(|f| f.to_str()) {
                Some("tsc") => {
                    let config = args
                        .iter()
                        .skip_while(|a| *a != "-p")
                        .nth(1)
                        .map_or("tsconfig", |c| c.trim_end_matches(".json"));
                    checks.push(Check {
                        name: format!("typecheck-{}", slug(config)),
                        how: How::Light(Cmd {
                            program,
                            args,
                            cwd,
                            probe: None,
                        }),
                    });
                }
                // A change to biome's version or rules can fail a file no one changed.
                Some("biome") if biome_whole => {
                    let verb = args.first().cloned().unwrap_or_default();
                    checks.push(Check {
                        name: format!("biome-{verb}"),
                        how: How::Light(Cmd {
                            program,
                            args,
                            cwd,
                            probe: None,
                        }),
                    });
                }
                Some("biome") if !app_files.is_empty() => {
                    let verb = args.first().cloned().unwrap_or_default();
                    // The changed files only. A path the config excludes then processes nothing,
                    // which these two flags turn from an error into a pass.
                    let mut a = vec![
                        verb.clone(),
                        "--no-errors-on-unmatched".to_owned(),
                        "--files-ignore-unknown=true".to_owned(),
                    ];
                    a.extend(app_files.iter().cloned());
                    checks.push(Check {
                        name: format!("biome-{verb}"),
                        how: How::Light(Cmd {
                            program,
                            args: a,
                            cwd,
                            probe: None,
                        }),
                    });
                }
                _ => {}
            }
        }
        leave(
            &mut left,
            "frontend-static",
            "the two vite builds and the built-font check: each builds the whole front end"
                .to_owned(),
        );
    }
    if on("frontend-static") {
        checks.push(task("licences", "licence lists current", licences::check));
    }

    if on("frontend-unit") {
        for (project, v) in [("app", &p.app), ("mobile", &p.mobile)] {
            match v {
                Vitest::None => {}
                // A builder runs no whole front-end suite: the hosted gate does.
                Vitest::Full => leave(
                    &mut left,
                    "frontend-unit",
                    match &everything {
                        Some(why) => format!(
                            "the {project} suite whole (`vitest {project} run`): the plan selects \
                             every job ({why})"
                        ),
                        None => format!(
                            "the {project} suite whole (`vitest {project} run`): a builder runs no \
                             whole front-end suite"
                        ),
                    },
                ),
                Vitest::Related(files) => {
                    let (folders, outside) = vitest_folders(project, files);
                    if !folders.is_empty() {
                        let mut a = words(&["vitest", project, "run"]);
                        a.extend(folders);
                        checks.push(Check {
                            name: format!("vitest-{project}"),
                            how: How::Heavy(a),
                        });
                    }
                    let mut why = format!(
                        "{project}: the tests in other folders that import a changed file \
                         (`vitest related`; the run service runs `vitest run` only)"
                    );
                    if !outside.is_empty() {
                        why.push_str(&format!(", and every test of {}", outside.join(" ")));
                    }
                    leave(&mut left, "frontend-unit", why);
                }
            }
        }
        if p.real_programs {
            leave(
                &mut left,
                "frontend-unit",
                format!(
                    "the app's real-programs run: it needs {}=1, which the run service does not \
                     pass",
                    gate_map::REAL_PROGRAMS_ENV
                ),
            );
        }
    }

    if on("deps-security") {
        for (_, view) in ci_job::job_steps("deps-security", root) {
            let StepView::Cmd { program, args, cwd } = view else {
                continue;
            };
            let (name, probe) = if program.as_os_str() == "osv-scanner" {
                ("deps-osv".to_owned(), words(&["--version"]))
            } else {
                (
                    format!("deps-deny-{}", manifest_graph(&args)),
                    words(&["deny", "--version"]),
                )
            };
            checks.push(Check {
                name,
                how: How::Online(Cmd {
                    program,
                    args,
                    cwd,
                    probe: Some(probe),
                }),
            });
        }
    }
    if on("tauri-suites") {
        let mut not_here: Vec<String> = Vec::new();
        for (graph, tier) in TAURI_CLIPPY {
            let Some((_, manifest)) = gate_map::GRAPHS.iter().find(|(g, _)| *g == graph) else {
                continue;
            };
            // The whole gate selected: the crates the changed paths are in, as the workspace
            // clippy above takes only theirs.
            let reached = if everything.is_some() {
                changed
                    .iter()
                    .filter_map(|c| pkgs.owner(c))
                    .any(|i| pkgs.0[i].graph == graph)
            } else {
                p.decisions.iter().any(|(t, r)| *t == tier && r.is_ok())
            };
            if reached {
                let mut argv = words(&["cargo"]);
                argv.extend(words(&ci_job::tauri_clippy_args(manifest)));
                checks.push(Check {
                    name: format!("clippy-{}", graph_name(manifest)),
                    how: How::Heavy(argv),
                });
            } else {
                not_here.push(format!("the clippy of {manifest}"));
            }
        }
        not_here.push("the two Tauri crates' tests, which launch the apps".to_owned());
        not_here.push("the tree-leaks check".to_owned());
        leave(
            &mut left,
            "tauri-suites",
            format!(
                "{}: only the nightly's macOS job runs them (mac-tauri); their rustdoc: only the \
                 nightly's docs job builds it",
                not_here.join(", ")
            ),
        );
    }
    if on("e2e") {
        leave(
            &mut left,
            "e2e",
            "no hosted pull-request job runs it: the nightly does, or `cargo xtask ci-job e2e` here"
                .to_owned(),
        );
    }
    for c in changed {
        let rust = c.ends_with(".rs") || c.rsplit('/').next() == Some("Cargo.toml");
        if rust && read(c).is_some_and(|text| linux_only(&text)) {
            leave(
                &mut left,
                "linux-only",
                format!("code in {c}: this Mac does not compile it"),
            );
        }
    }
    if checks.iter().any(|c| {
        matches!(&c.how, How::Heavy(argv) | How::Locked(argv, _)
            if argv.first().is_some_and(|w| w == "cargo"))
    }) {
        leave(
            &mut left,
            "workspace-features",
            "the whole-workspace feature set: a -p build can resolve a shared dependency's \
             features differently"
                .to_owned(),
        );
    }
    // Light first: a builder hears the cheap verdicts before the queue.
    checks.sort_by_key(|c| c.how.is_heavy());
    Derived {
        everything,
        checks,
        left,
    }
}

/// What lint runs on GitHub that no check above runs: `parts` and the fixed rest.
fn lint_rest(parts: &mut Vec<&str>, rust_changed: bool, cargo_changed: bool) -> String {
    if !rust_changed {
        parts.push("cargo-shear");
    }
    if !cargo_changed {
        parts.push("the duplicate scans");
    }
    parts.join(", ")
}

fn task(name: &str, label: &str, f: fn(&Path) -> Result<()>) -> Check {
    Check {
        name: name.to_owned(),
        how: How::Task(label.to_owned(), f),
    }
}

fn step_check(name: String, label: String, view: StepView) -> Check {
    let how = match view {
        StepView::Task(f) => How::Task(label, f),
        StepView::Cmd { program, args, cwd } => How::Light(Cmd {
            program,
            args,
            cwd,
            probe: None,
        }),
    };
    Check { name, how }
}

/// A cargo subcommand that comes from its own install (`cargo shear`, `cargo deny`).
fn cargo_light(root: &Path, name: String, args: Vec<String>, sub: &str) -> Check {
    Check {
        name,
        how: How::Light(Cmd {
            program: PathBuf::from("cargo"),
            args,
            cwd: root.to_path_buf(),
            probe: Some(words(&[sub, "--version"])),
        }),
    }
}

/// One word as a shell reads it: bare when that is safe, else single-quoted.
fn shell_words<S: AsRef<str>>(w: &[S]) -> String {
    w.iter()
        .map(|w| {
            let w = w.as_ref();
            if !w.is_empty()
                && w.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_./=:@,+".contains(&b))
            {
                w.to_owned()
            } else {
                gate_map::sh_quote(w)
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A run's key: the check's name and the invocation's salt, so no two invocations share one.
pub fn key_for(name: &str, salt: &str) -> String {
    let mut name = slug(name);
    name.truncate(40);
    format!("cm-{name}-{salt}")
}

/// Ten hex characters from HEAD, the clock, the process and a counter: two invocations, or two
/// calls in one process, never get the same one.
pub fn salt(head: &str) -> String {
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    head.hash(&mut h);
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default()
        .hash(&mut h);
    std::process::id().hash(&mut h);
    CALLS.fetch_add(1, Ordering::Relaxed).hash(&mut h);
    format!("{:010x}", h.finish() & 0xff_ffff_ffff)
}

/// The command `check` runs, as a person would type it.
pub fn command_line(root: &Path, check: &Check, key: &str) -> String {
    match &check.how {
        How::Task(label, _) => format!("in xtask: {label}"),
        How::Light(c) | How::Online(c) => {
            let program = c
                .program
                .strip_prefix(root)
                .unwrap_or(&c.program)
                .display()
                .to_string();
            let line = format!("{program} {}", shell_words(&c.args));
            match c.cwd.strip_prefix(root) {
                Ok(rel) if rel.as_os_str().is_empty() => line,
                Ok(rel) => format!("(in {}) {line}", rel.display()),
                Err(_) => format!("(in {}) {line}", c.cwd.display()),
            }
        }
        How::Heavy(argv) => format!(
            "{HEAVY_CLIENT} run --key {key} --checkout {} -- {}",
            root.display(),
            shell_words(argv)
        ),
        How::Locked(argv, env) => {
            let mut line = words(&["cargo", "xtask", "heavy-run", "--holder", LOCK_HOLDER]);
            line.extend(words(&["--wait", "--"]));
            if !env.is_empty() {
                line.push("env".to_owned());
                line.extend(env.iter().map(|(k, v)| format!("{k}={v}")));
            }
            line.extend(argv.iter().cloned());
            format!("{ROUTE_2}: {}", shell_words(&line))
        }
    }
}

/// The process edge: the service client, a light command, the network.
pub trait Edge {
    /// Whether the run service client is there.
    fn client_ready(&self) -> bool;
    /// `argv` through the run service under `key`, for `root`: the client's exit code and its
    /// stderr lines.
    fn heavy(
        &mut self,
        root: &Path,
        key: &str,
        argv: &[String],
    ) -> Result<(Option<i32>, Vec<String>)>;
    /// `argv` with `env` added, in `root`, under one of the lock slots `dirs` (route 2), waiting
    /// for a free one: its exit code and the end of its output.
    fn locked(
        &mut self,
        root: &Path,
        dirs: &[PathBuf],
        env: &[(String, String)],
        argv: &[String],
    ) -> Result<(i32, String)>;
    /// `cmd` here: whether it passed and the end of its output. `Err` when it could not start.
    fn light(&mut self, cmd: &Cmd) -> std::io::Result<(bool, String)>;
    /// An in-process check.
    fn task(&mut self, root: &Path, f: fn(&Path) -> Result<()>) -> Result<()>;
    /// Whether the dependency scans' sources answer.
    fn online(&mut self) -> bool;
    /// A run's output log, when it can be read.
    fn read(&self, path: &Path) -> Option<String>;
}

/// The real edge: processes and files on this Mac.
pub struct Real;

impl Edge for Real {
    fn client_ready(&self) -> bool {
        Path::new(HEAVY_CLIENT).is_file()
    }

    fn heavy(
        &mut self,
        root: &Path,
        key: &str,
        argv: &[String],
    ) -> Result<(Option<i32>, Vec<String>)> {
        let mut child = Command::new(HEAVY_CLIENT)
            .args(["run", "--key", key, "--checkout"])
            .arg(root)
            .arg("--")
            .args(argv)
            .stdin(Stdio::null())
            .stdout(Stdio::inherit())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("starting {HEAVY_CLIENT}"))?;
        let mut lines = Vec::new();
        if let Some(err) = child.stderr.take() {
            for line in BufReader::new(err).lines() {
                let line = line.context("reading the client's stderr")?;
                eprintln!("    {line}");
                lines.push(line);
            }
        }
        let status = child.wait().context("waiting for the client")?;
        Ok((status.code(), lines))
    }

    fn locked(
        &mut self,
        root: &Path,
        dirs: &[PathBuf],
        env: &[(String, String)],
        argv: &[String],
    ) -> Result<(i32, String)> {
        let (reader, writer) = std::io::pipe().context("making the route 2 run's output pipe")?;
        let setup = heavy_run::Setup {
            cwd: Some(root.to_path_buf()),
            env: env.to_vec(),
            output: Some(writer),
        };
        std::thread::scope(|s| {
            let run = s.spawn(move || heavy_run::run_waiting(dirs, LOCK_HOLDER, argv, setup));
            // The pipe is read to its end while the run goes on, so a full pipe never stops it.
            let mut tail: Vec<String> = Vec::new();
            for line in BufReader::new(reader).split(b'\n').map_while(Result::ok) {
                let line = String::from_utf8_lossy(&line).into_owned();
                eprintln!("    {line}");
                tail.push(line);
                if tail.len() > TAIL_LINES {
                    tail.remove(0);
                }
            }
            let code = run
                .join()
                .map_err(|_| anyhow::anyhow!("the route 2 run panicked"))??;
            Ok((code, tail.join("\n")))
        })
    }

    fn light(&mut self, cmd: &Cmd) -> std::io::Result<(bool, String)> {
        let out = Command::new(&cmd.program)
            .args(&cmd.args)
            .current_dir(&cmd.cwd)
            .stdin(Stdio::null())
            .output()?;
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        let lines: Vec<&str> = text.lines().collect();
        let tail = lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n");
        Ok((out.status.success(), tail))
    }

    fn task(&mut self, root: &Path, f: fn(&Path) -> Result<()>) -> Result<()> {
        f(root)
    }

    fn online(&mut self) -> bool {
        ONLINE_PROBES.iter().all(|url| {
            Command::new("curl")
                .args(["-sS", "-m", "5", "-o", "/dev/null", "-I", url])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        })
    }

    fn read(&self, path: &Path) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }
}

/// How the service answered one run.
#[derive(Debug, PartialEq, Eq)]
pub enum ServiceEnd {
    Ended {
        id: String,
        ok: bool,
        exit: i32,
        log: PathBuf,
    },
    /// The service's own line: nothing ran.
    Denied(String),
    /// No end line: why, as the client said it.
    Unknown(String),
}

/// The client's answer, from its stderr lines and exit code. The last `heavy: <id> <state> exit
/// <code>` line is authoritative; `heavy: <id> output <path>` names the run's log.
pub fn parse_service(exit: Option<i32>, lines: &[String]) -> ServiceEnd {
    if let Some(denied) = lines.iter().find(|l| l.starts_with("heavy: denied: ")) {
        return ServiceEnd::Denied(denied.clone());
    }
    let end = lines.iter().rev().find_map(|l| {
        let w: Vec<&str> = l.strip_prefix("heavy: ")?.split_whitespace().collect();
        match w.as_slice() {
            [id, state, "exit", code] if id.starts_with('r') => {
                Some((id.to_string(), *state == "ok", code.parse::<i32>().ok()?))
            }
            _ => None,
        }
    });
    match end {
        Some((id, ok, code)) => {
            let named = format!("heavy: {id} output ");
            let log = lines
                .iter()
                .find_map(|l| l.strip_prefix(named.as_str()))
                .map_or_else(
                    || Path::new(RUNS_DIR).join(&id).join("output.log"),
                    PathBuf::from,
                );
            ServiceEnd::Ended {
                id,
                ok,
                exit: code,
                log,
            }
        }
        None if exit == Some(DENIED_EXIT) => ServiceEnd::Denied(
            lines
                .last()
                .cloned()
                .unwrap_or_else(|| "heavy: denied (no words)".to_owned()),
        ),
        None => ServiceEnd::Unknown(format!(
            "the client ended with {} and no end line{}",
            exit.map_or_else(|| "no exit code".to_owned(), |c| format!("exit {c}")),
            lines
                .iter()
                .rev()
                .find(|l| !l.trim().is_empty())
                .map_or_else(String::new, |l| format!(": {l}"))
        )),
    }
}

/// The first lines of a failed run's log that say what failed.
pub fn failing_lines(log: &str) -> Vec<String> {
    log.lines()
        .filter(|l| {
            let t = l.trim_start();
            t.starts_with("error") || t.starts_with("FAIL") || t.contains("panicked at")
        })
        .take(8)
        .map(|l| l.trim_end().chars().take(200).collect())
        .collect()
}

/// One check's verdict.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Pass(String),
    Fail(String, Vec<String>),
    /// Not checked here: why, and how to get the tool when a local one is missing.
    Skip(String, Option<String>),
    /// The service refused the command: its exact words.
    Refused(String),
}

fn run_one(
    edge: &mut dyn Edge,
    root: &Path,
    check: &Check,
    key: &str,
    online: &mut Option<bool>,
) -> Outcome {
    match &check.how {
        How::Task(_, f) => match edge.task(root, *f) {
            Ok(()) => Outcome::Pass("here".to_owned()),
            Err(e) => Outcome::Fail(
                "here".to_owned(),
                format!("{e:#}")
                    .lines()
                    .take(12)
                    .map(str::to_owned)
                    .collect(),
            ),
        },
        How::Online(_) if !*online.get_or_insert_with(|| edge.online()) => Outcome::Skip(
            format!("offline: {} did not answer", ONLINE_PROBES.join(" or ")),
            None,
        ),
        How::Light(c) | How::Online(c) => {
            if let Some(probe) = &c.probe {
                let asked = Cmd {
                    args: probe.clone(),
                    probe: None,
                    ..c.clone()
                };
                if !edge.light(&asked).is_ok_and(|(ok, _)| ok) {
                    return Outcome::Skip(
                        format!(
                            "`{} {}` fails: the tool is not installed here",
                            c.program.display(),
                            probe.join(" ")
                        ),
                        Some(how_to_get(c)),
                    );
                }
            }
            match edge.light(c) {
                Ok((true, _)) => Outcome::Pass("here".to_owned()),
                Ok((false, tail)) => {
                    Outcome::Fail("here".to_owned(), tail.lines().map(str::to_owned).collect())
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Outcome::Skip(
                    format!("{} is not installed here", c.program.display()),
                    Some(how_to_get(c)),
                ),
                Err(e) => Outcome::Fail(format!("cannot start it: {e}"), Vec::new()),
            }
        }
        How::Locked(argv, env) => match heavy_run::lock_dirs(root) {
            Err(e) => Outcome::Fail(format!("{ROUTE_2}: {e:#}"), Vec::new()),
            Ok(dirs) => match edge.locked(root, &dirs, env, argv) {
                Err(e) => Outcome::Fail(format!("{ROUTE_2}: {e:#}"), Vec::new()),
                Ok((0, _)) => Outcome::Pass(format!("{ROUTE_2}, under the old two locks")),
                Ok((heavy_run::STUCK, _)) => Outcome::Fail(
                    format!(
                        "{ROUTE_2}: the wait for a lock slot gave up (exit {}); the heavy-run \
                         lines above name each way out",
                        heavy_run::STUCK
                    ),
                    Vec::new(),
                ),
                Ok((code, tail)) => Outcome::Fail(
                    format!("{ROUTE_2}: exit {code}"),
                    tail.lines().map(str::to_owned).collect(),
                ),
            },
        },
        How::Heavy(argv) => match edge.heavy(root, key, argv) {
            Err(e) => Outcome::Fail(format!("{e:#}"), Vec::new()),
            Ok((exit, lines)) => match parse_service(exit, &lines) {
                ServiceEnd::Ended { id, ok: true, .. } => Outcome::Pass(id),
                ServiceEnd::Ended { id, exit, log, .. } => {
                    let text = edge.read(&log);
                    let no_tests = exit == NEXTEST_NO_TESTS_EXIT
                        && argv.get(1).is_some_and(|w| w == "nextest")
                        && text
                            .as_deref()
                            .is_some_and(|t| t.contains(NEXTEST_NO_TESTS));
                    if no_tests {
                        Outcome::Pass(format!("{id}: no tests in the reached crates"))
                    } else {
                        let mut detail = vec![format!("log: {}", log.display())];
                        detail.extend(text.as_deref().map(failing_lines).unwrap_or_default());
                        Outcome::Fail(format!("{id} failed exit {exit}"), detail)
                    }
                }
                ServiceEnd::Denied(words) => Outcome::Refused(words),
                ServiceEnd::Unknown(why) => Outcome::Fail(why, Vec::new()),
            },
        },
    }
}

/// How to get the tool `c` needs: the hint of the job tool that probes it the same way.
fn how_to_get(c: &Cmd) -> String {
    let probe: Vec<&str> = c.probe.iter().flatten().map(String::as_str).collect();
    let program = c.program.to_string_lossy();
    ci_job::JOBS
        .iter()
        .flat_map(|j| j.tools.iter())
        .find(|t| match &t.probe {
            ci_job::Probe::Runs(p, a) | ci_job::Probe::Reports(p, a, _) => {
                *p == program && *a == probe.as_slice()
            }
            ci_job::Probe::File(f) => c.program.ends_with(f),
            _ => false,
        })
        .map_or_else(
            || format!("install {}", c.program.display()),
            |t| t.hint.to_owned(),
        )
}

/// Runs `checks` one at a time, writing a line as each ends, then the LEFT lines and the total.
/// The exit code: 0 only when nothing failed or was refused, and no check skipped for a tool
/// missing here: a run that checked nothing is not green. Only the tests run it unguarded.
#[cfg(test)]
pub fn execute(
    edge: &mut dyn Edge,
    root: &Path,
    derived: &Derived,
    salt: &str,
    fail_fast: bool,
    out: &mut dyn Write,
) -> Result<i32> {
    execute_guarded(
        edge,
        &mut lane_hold::Unguarded,
        root,
        |_| Ok((derived, salt.to_owned())),
        fail_fast,
        out,
    )
}

/// The total line; other tools and people read its shape, so it never changes.
fn total(passed: usize, failed: usize, skipped: usize, left: usize) -> String {
    format!(
        "check-mine: {passed} passed, {failed} failed, {skipped} skipped (not checked here), \
         {left} left to GitHub"
    )
}

/// The end of a run that stopped before its first check: the FAIL line `name` with `info`, and
/// the total.
fn stopped(
    out: &mut dyn Write,
    name: &str,
    info: &str,
    passed: usize,
    failed: usize,
) -> Result<i32> {
    let info = info.strip_prefix("check-mine: ").unwrap_or(info);
    writeln!(out, "FAIL {name}  0s  {info}")?;
    writeln!(
        out,
        "check-mine: no check ran, so nothing is counted as left to GitHub below; GitHub's gate \
         makes its own plan"
    )?;
    writeln!(out, "{}", total(passed, failed + 1, 0, 0))?;
    out.flush()?;
    Ok(1)
}

/// A guard's line, as an ordinary PASS or FAIL line counted in the total; `true` for a PASS.
fn guard_line(
    out: &mut dyn Write,
    line: &lane_hold::GuardLine,
    passed: &mut usize,
    failed: &mut usize,
) -> Result<bool> {
    let lane_hold::GuardLine { name, secs, result } = line;
    match result {
        Ok(info) => {
            *passed += 1;
            writeln!(out, "PASS {name}  {secs}s  {info}")?;
        }
        Err(info) => {
            *failed += 1;
            writeln!(out, "FAIL {name}  {secs}s  {info}")?;
        }
    }
    out.flush()?;
    Ok(result.is_ok())
}

/// [`execute`] under `guard`: its first line comes before the plan, and a FAIL there ends the run
/// with no plan made; its last line comes after the last check, before the LEFT lines. `plan`
/// gives the checks and the salt of their keys, writing what it planned to `out`. A plan that
/// fails, or a missing run service client, ends the run before any check with a FAIL line and the
/// total.
pub fn execute_guarded<D: Borrow<Derived>>(
    edge: &mut dyn Edge,
    guard: &mut dyn Guard,
    root: &Path,
    plan: impl FnOnce(&mut dyn Write) -> Result<(D, String)>,
    fail_fast: bool,
    out: &mut dyn Write,
) -> Result<i32> {
    let (mut passed, mut failed, mut skipped) = (0, 0, 0);
    let mut missing: Vec<(String, String)> = Vec::new();
    let mut online: Option<bool> = None;
    if let Some(line) = guard.begin()
        && !guard_line(out, &line, &mut passed, &mut failed)?
    {
        // The plan reads the lane's state, so it is made only under the lock: with none, there is
        // no LEFT line to print and no count of them.
        writeln!(
            out,
            "check-mine: no plan was made, so nothing is counted as left to GitHub below; \
             GitHub's gate makes its own plan"
        )?;
        writeln!(out, "{}", total(passed, failed, skipped, 0))?;
        return Ok(1);
    }
    let (derived, salt) = match plan(&mut *out) {
        Ok(planned) => planned,
        Err(e) => return stopped(out, PLAN_CHECK, &format!("{e:#}"), passed, failed),
    };
    let (derived, salt) = (derived.borrow(), salt.as_str());
    if derived
        .checks
        .iter()
        .any(|c| matches!(c.how, How::Heavy(_)))
        && !edge.client_ready()
    {
        let info = format!("the run service client is not at {HEAVY_CLIENT}; nothing ran");
        return stopped(out, CLIENT_CHECK, &info, passed, failed);
    }
    let mut stand_ins_failed = false;
    for check in &derived.checks {
        if check.name == "tests" && stand_ins_failed {
            skipped += 1;
            writeln!(out, "SKIP tests  0s  the stand-in programs did not build")?;
            continue;
        }
        let key = key_for(&check.name, salt);
        let start = Instant::now();
        let outcome = run_one(edge, root, check, &key, &mut online);
        let secs = start.elapsed().as_secs();
        let name = &check.name;
        if name == "stand-ins" {
            stand_ins_failed = !matches!(outcome, Outcome::Pass(_));
        }
        match &outcome {
            Outcome::Pass(info) => {
                passed += 1;
                writeln!(out, "PASS {name}  {secs}s  {info}")?;
            }
            Outcome::Skip(why, get) => {
                skipped += 1;
                writeln!(out, "SKIP {name}  {secs}s  {why}")?;
                if let Some(get) = get {
                    missing.push((name.clone(), get.clone()));
                }
            }
            Outcome::Fail(info, detail) => {
                failed += 1;
                writeln!(out, "FAIL {name}  {secs}s  {info}")?;
                for d in detail {
                    writeln!(out, "    {d}")?;
                }
            }
            Outcome::Refused(words) => {
                failed += 1;
                writeln!(out, "FAIL {name}  {secs}s  refused: run it by route 2")?;
                writeln!(out, "    {words}")?;
            }
        }
        out.flush()?;
        if fail_fast && matches!(outcome, Outcome::Fail(..) | Outcome::Refused(_)) {
            writeln!(out, "check-mine: --fail-fast: stopped after {name}")?;
            break;
        }
    }
    if let Some(line) = guard.end() {
        guard_line(out, &line, &mut passed, &mut failed)?;
    }
    for (job, why) in &derived.left {
        writeln!(out, "LEFT {job}  0s  left to GitHub: {job}: {why}")?;
    }
    for (name, get) in &missing {
        writeln!(
            out,
            "check-mine: NOT GREEN: {name} checked nothing, its tool is missing here: {get}"
        )?;
    }
    writeln!(
        out,
        "{}",
        total(passed, failed, skipped, derived.left.len())
    )?;
    Ok(if failed == 0 && missing.is_empty() {
        0
    } else {
        1
    })
}

/// `check`'s line in `--list`.
pub fn list_lines(root: &Path, derived: &Derived, salt: &str) -> Vec<String> {
    let mut lines: Vec<String> = derived
        .checks
        .iter()
        .map(|c| {
            format!(
                "CHECK {}  {}",
                c.name,
                command_line(root, c, &key_for(&c.name, salt))
            )
        })
        .collect();
    for (job, why) in &derived.left {
        lines.push(format!("LEFT {job}  0s  left to GitHub: {job}: {why}"));
    }
    lines.push(format!(
        "check-mine: {} check(s), {} left to GitHub; --list ran nothing",
        derived.checks.len(),
        derived.left.len()
    ));
    lines
}

/// Keeps the checks `only` names; an unknown name is an error that lists the known ones.
fn keep_only(derived: &mut Derived, only: &[String]) -> Result<()> {
    if only.is_empty() {
        return Ok(());
    }
    let known: Vec<&str> = derived.checks.iter().map(|c| c.name.as_str()).collect();
    if let Some(bad) = only.iter().find(|o| !known.contains(&o.as_str())) {
        bail!(
            "check-mine: --only {bad}: this change has no such check; it has {}",
            known.join(", ")
        );
    }
    let tests = only.iter().any(|n| n == "tests");
    derived
        .checks
        .retain(|c| only.contains(&c.name) || (tests && c.name == "stand-ins"));
    Ok(())
}

/// What the command line asks for.
#[derive(Debug, PartialEq, Eq)]
struct Opts {
    base: String,
    list: bool,
    fail_fast: bool,
    only: Vec<String>,
}

fn parse(args: &[String]) -> Result<Opts> {
    let mut base = DEFAULT_BASE.to_owned();
    let mut list = false;
    let mut fail_fast = false;
    let mut only: Vec<String> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--base" => {
                base = it
                    .next()
                    .filter(|b| !b.is_empty())
                    .context("check-mine: --base needs a revision")?
                    .clone()
            }
            "--list" => list = true,
            "--fail-fast" => fail_fast = true,
            "--only" => only.extend(
                it.next()
                    .context("check-mine: --only needs a check name")?
                    .split(',')
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
            ),
            other => bail!("check-mine: unexpected argument '{other}'\n{USAGE}"),
        }
    }
    Ok(Opts {
        base,
        list,
        fail_fast,
        only,
    })
}

/// `cargo xtask check-mine`. Returns the exit code.
pub fn run(root: &Path, args: &[String]) -> Result<i32> {
    let Opts {
        base,
        list,
        fail_fast,
        only,
    } = parse(args)?;
    // The cheap refusals come before the lane's lock, so a typo never waits for a held lane.
    check_names(root, &only)?;
    merge_base(root, &base)?;
    let stdout = std::io::stdout();
    if list {
        // --list runs nothing and takes no lock.
        let (derived, salt) = plan(root, &base, &only, &mut stdout.lock())?;
        for line in list_lines(root, &derived, &salt) {
            println!("{line}");
        }
        return Ok(0);
    }
    // The plan runs under the lock, so the plan and every check read one head.
    let mut guard = lane_hold::take(root);
    let mut out = stdout.lock();
    execute_guarded(
        &mut Real,
        &mut guard,
        root,
        |out| plan(root, &base, &only, out),
        fail_fast,
        &mut out,
    )
}

/// The merge-base of HEAD and `base`, or the error that names how to get one.
fn merge_base(root: &Path, base: &str) -> Result<String> {
    ci_job::git(root, &["merge-base", "HEAD", base])?.with_context(|| {
        format!(
            "check-mine: no merge-base between HEAD and {base}: fetch it (git fetch origin) or \
             name another with --base; nothing ran"
        )
    })
}

/// Whether a lint step is one of the two document checks check-mine runs under its own names.
fn is_own_doc_check(label: &str) -> bool {
    [ci_job::DOC_COUNTS, ci_job::DOC_FOUNDATION].contains(&label)
}

/// Every name a check of some change can carry, from the same steps and lists [`derive`] names its
/// checks from. A test holds the two together.
fn every_name(root: &Path) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = [
        "clippy",
        "rustdoc",
        "stand-ins",
        "tests",
        "doc-counts",
        "doc-foundation",
        "no-font-sources",
        "licences",
        "lint-team-id",
        "vitest-app",
        "vitest-mobile",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let mut first = BTreeSet::new();
    for (label, _) in ci_job::job_steps(ci_job::FIRST_STEPS, root) {
        names.insert(first_step_name(&label));
        first.insert(label);
    }
    // Lint's own run of a first step or a doc check is no check of its own, as in derive.
    for (label, view) in ci_job::job_steps("lint", root) {
        if matches!(view, StepView::Task(_)) && !first.contains(&label) && !is_own_doc_check(&label)
        {
            names.insert(format!("lint-{}", slug(&label)));
        }
    }
    for args in dep_hygiene::unused_args() {
        let graph = graph_name(args.last().map_or(".", String::as_str));
        names.insert(format!("unused-deps-{graph}"));
    }
    for args in dep_hygiene::duplicate_args() {
        names.insert(format!("duplicate-deps-{}", manifest_graph(&args)));
    }
    for (_, view) in ci_job::job_steps("frontend-static", root) {
        let StepView::Cmd { program, args, .. } = view else {
            continue;
        };
        match program.file_name().and_then(|f| f.to_str()) {
            Some("tsc") => {
                let config = args
                    .iter()
                    .skip_while(|a| *a != "-p")
                    .nth(1)
                    .map_or("tsconfig", |c| c.trim_end_matches(".json"));
                names.insert(format!("typecheck-{}", slug(config)));
            }
            Some("biome") => {
                names.insert(format!(
                    "biome-{}",
                    args.first().cloned().unwrap_or_default()
                ));
            }
            _ => {}
        }
    }
    for (_, view) in ci_job::job_steps("deps-security", root) {
        let StepView::Cmd { program, args, .. } = view else {
            continue;
        };
        names.insert(if program.as_os_str() == "osv-scanner" {
            "deps-osv".to_owned()
        } else {
            format!("deps-deny-{}", manifest_graph(&args))
        });
    }
    for (graph, _) in TAURI_CLIPPY {
        if let Some((_, manifest)) = gate_map::GRAPHS.iter().find(|(g, _)| *g == graph) {
            names.insert(format!("clippy-{}", graph_name(manifest)));
        }
    }
    names
}

/// Refuses an `--only` name no check ever carries; whether this change has that check is known only
/// from its plan.
fn check_names(root: &Path, only: &[String]) -> Result<()> {
    if only.is_empty() {
        return Ok(());
    }
    let every = every_name(root);
    if let Some(bad) = only.iter().find(|o| !every.contains(o.as_str())) {
        bail!(
            "check-mine: --only {bad}: no check has that name; the names are {}; nothing ran",
            every.into_iter().collect::<Vec<_>>().join(", ")
        );
    }
    Ok(())
}

/// The change since `base`'s merge-base with HEAD, its checks as `--only` keeps them, and the salt
/// of their keys; what it planned goes to `out`.
fn plan(
    root: &Path,
    base: &str,
    only: &[String],
    out: &mut dyn Write,
) -> Result<(Derived, String)> {
    let mb = merge_base(root, base)?;
    let head = ci_job::git(root, &["rev-parse", "HEAD"])?.context("check-mine: no HEAD")?;
    let untracked = gate_map::untracked_paths(root)?;
    let mut set: BTreeSet<String> = gate_map::changed_paths(root, &mb)?.into_iter().collect();
    set.extend(untracked.iter().cloned());
    let changed: Vec<String> = set.into_iter().collect();
    let pkgs = Packages::load(root)?;
    let delta = gate_map::delta_for(root, &mb, &pkgs, &changed);
    let p = gate_map::plan_with(
        &pkgs,
        &changed,
        gate_map::READS,
        &delta,
        None,
        gate_map::Target::Local,
    );
    let mac = match gate_map::mac_rule(root, &pkgs, Some(&mb), &p, &changed) {
        gate_map::MacRule::Changed {
            reached,
            why: Some(_),
        } => reached
            .split(' ')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    };
    let read = |c: &str| std::fs::read_to_string(root.join(c)).ok();
    let mut derived = derive(root, &pkgs, &p, &changed, &mac, &read);
    keep_only(&mut derived, only)?;

    writeln!(
        out,
        "check-mine: {} changed path(s) since {base} (merge-base {}), {} of them untracked",
        changed.len(),
        &mb[..mb.len().min(12)],
        untracked.len()
    )?;
    for (path, what) in &p.routes {
        writeln!(out, "  {path} -> {what}")?;
    }
    if let Some(why) = &derived.everything {
        writeln!(
            out,
            "check-mine: THE WHOLE GATE IS SELECTED ({why}); this Mac runs the checks of the \
             packages the changed paths are in and the cheap statics, and leaves the rest to GitHub"
        )?;
    }
    out.flush()?;
    Ok((derived, salt(&head)))
}

mod lane_hold {
    //! The lane's lock and its head, held still while `check-mine` runs.
    //!
    //! A lane command that changes a lane (a sync's merge after a landing, a commit) takes an exclusive
    //! advisory lock, as `File::try_lock` takes one, on [`LOCK_FILE`] in the lane's own git folder; a
    //! second command waits a bounded time, then gives up and names the holder from the file's one line,
    //! `<command> pid <pid> since <UTC time>`. `check-mine` takes the same lock for its whole run, so no
    //! merge moves the lane's head between two of its checks: the sync waits, then skips this lane. The
    //! lane tool lives in the local tools' own repository (`tools/lane/src/lane_lock.rs`) and xtask
    //! does not depend on it, so the file name, the line's form and the wait are held here too and
    //! must match it.
    //!
    //! The lock ends with the process, on a panic too. Std opens every file close-on-exec, so no child
    //! (the run service client, a route 2 run, git) inherits the descriptor and keeps the lock alive
    //! after `check-mine` is gone.
    //!
    //! The head check is the second line of defence: HEAD, a merge in progress, `git status`'s
    //! tracked and untracked names, what `git diff HEAD` says the uncommitted tracked files hold, and
    //! each untracked file's size and modification time, read at the start and at the end, must
    //! agree, or the result describes no single tree. The untracked files are those the plan counts
    //! as the change (git's standard excludes): a check's output that git ignores is not among them,
    //! and a new one that git does not ignore fails the check with its name, as no path a check
    //! writes by design is named here.
    //!
    //! It lives in this file so that the gate map's rule for `check-mine` reaches it.

    use std::collections::{BTreeMap, BTreeSet};
    use std::fs::{File, OpenOptions, TryLockError};
    use std::io::{Seek as _, SeekFrom, Write as _};
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use anyhow::{Context as _, Result, bail};

    use crate::ci_job;

    /// The lock file, in the lane's git folder (`git rev-parse --absolute-git-dir`).
    pub const LOCK_FILE: &str = "lane.lock";
    /// How long `check-mine` waits for a lane command, as long as a lane command waits for another.
    pub const WAIT_LIMIT: Duration = Duration::from_secs(60);
    /// The pause between two tries.
    pub const WAIT_PAUSE: Duration = Duration::from_secs(2);
    /// Tries in all: one at once, then one after each pause until the limit.
    pub const WAIT_TRIES: u32 = (WAIT_LIMIT.as_secs() / WAIT_PAUSE.as_secs()) as u32 + 1;
    /// The check line for the lock.
    pub const LOCK_CHECK: &str = "lane-lock";
    /// The check line for the head.
    pub const HEAD_CHECK: &str = "head-unmoved";
    /// The check line for a lane whose git folder or head cannot be read.
    pub const GIT_CHECK: &str = "lane-git";
    /// The command this process names in the lock file.
    const ME: &str = "check-mine";

    /// The lock edge: one try at the lane's lock, and what its file says.
    pub trait Lock {
        /// The held lock; it is released when this drops.
        type Hold;
        /// One try: the hold, with `line` written into the file, or `None` while another holds it.
        fn try_hold(&mut self, line: &str) -> std::io::Result<Option<Self::Hold>>;
        /// What the lock file says now.
        fn read(&self) -> String;
    }

    /// The real lock: an flock on the file at this path.
    pub struct FileLock(pub PathBuf);

    impl Lock for FileLock {
        type Hold = File;

        fn try_hold(&mut self, line: &str) -> std::io::Result<Option<File>> {
            // Never truncated before the lock is held: a waiter must not wipe the holder's line.
            let mut file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&self.0)?;
            match file.try_lock() {
                Ok(()) => {}
                Err(TryLockError::WouldBlock) => return Ok(None),
                Err(TryLockError::Error(e)) => return Err(e),
            }
            file.set_len(0)?;
            file.seek(SeekFrom::Start(0))?;
            file.write_all(line.as_bytes())?;
            Ok(Some(file))
        }

        fn read(&self) -> String {
            std::fs::read_to_string(&self.0).unwrap_or_default()
        }
    }

    /// The line this process writes into the lock file: `check-mine pid <pid> since <UTC time>`, so a
    /// waiting lane command names it.
    pub fn holder_line(pid: u32, secs: u64) -> String {
        let (y, m, d) = crate::gate_stamp::civil(secs);
        let rem = secs % 86_400;
        format!(
            "{ME} pid {pid} since {y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z\n",
            rem / 3600,
            rem % 3600 / 60,
            rem % 60
        )
    }

    /// The holder a waiting line and a FAIL line name, from the lock file's `text`.
    pub fn describe(text: &str) -> String {
        match text.lines().next().map(str::trim).filter(|l| !l.is_empty()) {
            Some(line) if line.contains(" pid ") && line.contains(" since ") => line.to_owned(),
            Some(line) => {
                let shown: String = line.chars().take(80).collect();
                format!("its lock file reads {shown:?}")
            }
            None => "its holder has not written its name yet".to_owned(),
        }
    }

    /// Takes `lock`, writing `line`. While another holds it: one line through `say`, then a
    /// `pause` before each new try, at most `tries` tries. `Ok(Err(holder))` when it is still held.
    pub fn hold<L: Lock>(
        lock: &mut L,
        line: &str,
        tries: u32,
        mut pause: impl FnMut(),
        mut say: impl FnMut(&str),
    ) -> std::io::Result<std::result::Result<L::Hold, String>> {
        let mut tried = 1;
        let mut said = false;
        loop {
            if let Some(held) = lock.try_hold(line)? {
                return Ok(Ok(held));
            }
            let holder = describe(&lock.read());
            if !said {
                say(&format!(
                    "check-mine: another command holds this lane's lock ({holder}); waiting up to {} s",
                    WAIT_LIMIT.as_secs()
                ));
                said = true;
            }
            if tried >= tries {
                return Ok(Err(holder));
            }
            tried += 1;
            pause();
        }
    }

    /// What the lane's checkout is at one moment.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct TreeState {
        pub head: String,
        /// Whether a merge is in progress (`MERGE_HEAD` exists).
        pub merging: bool,
        /// `git status`'s entries, tracked and untracked, each `XY path`.
        pub status: Vec<String>,
        /// `git diff HEAD --binary`: what the uncommitted tracked files hold.
        pub diff: Vec<u8>,
        /// Each untracked file's size and modification time in nanoseconds; `None` when it cannot
        /// be read.
        pub untracked: BTreeMap<String, Option<(u64, u128)>>,
    }

    /// The head edge: the checkout's state now.
    pub trait Tree {
        fn state(&mut self) -> Result<TreeState>;
    }

    /// The real checkout, read by git.
    pub struct GitTree(pub PathBuf);

    /// `git`'s whole output, untrimmed. No optional locks: this read must not take the index lock a
    /// lane command may want.
    fn git_bytes(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
        let out = std::process::Command::new("git")
            .arg("--no-optional-locks")
            .args(args)
            .current_dir(root)
            .output()
            .with_context(|| format!("failed to spawn `git {}`", args.join(" ")))?;
        if !out.status.success() {
            bail!(
                "`git {}` failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(out.stdout)
    }

    /// `git status --porcelain=v1 -z`'s entries as `XY path`, a rename's as `XY path <- from`,
    /// each with the bytes of its path.
    pub fn status_entries(z: &[u8]) -> Vec<(String, &[u8])> {
        let mut out = Vec::new();
        let mut it = z.split(|b| *b == 0).filter(|e| !e.is_empty());
        while let Some(e) = it.next() {
            let path = e.get(3..).unwrap_or_default();
            // A rename or a copy carries the path it came from as the next entry.
            let moved = e.iter().take(2).any(|b| matches!(b, b'R' | b'C'));
            match if moved { it.next() } else { None } {
                Some(from) => out.push((format!("{} <- {}", shown(e), shown(from)), path)),
                None => out.push((shown(e), path)),
            }
        }
        out
    }

    /// A name as git gives its bytes: as UTF-8 when it is, else with each byte outside ASCII
    /// escaped, so a name that is not UTF-8 stays one name of its own.
    fn shown(bytes: &[u8]) -> String {
        match std::str::from_utf8(bytes) {
            Ok(s) => s.to_owned(),
            Err(_) => bytes.escape_ascii().to_string(),
        }
    }

    /// The path of a name's bytes, as the file system takes it.
    #[cfg(unix)]
    fn path_of(bytes: &[u8]) -> PathBuf {
        use std::os::unix::ffi::OsStrExt as _;
        PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
    }

    #[cfg(not(unix))]
    fn path_of(bytes: &[u8]) -> PathBuf {
        PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
    }

    impl Tree for GitTree {
        fn state(&mut self) -> Result<TreeState> {
            let root = self.0.as_path();
            let head =
                ci_job::git(root, &["rev-parse", "HEAD"])?.context("git rev-parse HEAD failed")?;
            let merging =
                ci_job::git(root, &["rev-parse", "-q", "--verify", "MERGE_HEAD"])?.is_some();
            let z = git_bytes(
                root,
                &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
            )?;
            let entries = status_entries(&z);
            let diff = git_bytes(
                root,
                &[
                    "diff",
                    "HEAD",
                    "--binary",
                    "--no-color",
                    "--no-ext-diff",
                    // A user's diff.noprefix or diff.mnemonicPrefix would change the header's names.
                    "--src-prefix=a/",
                    "--dst-prefix=b/",
                ],
            )?;
            let untracked = entries
                .iter()
                .filter_map(|(e, path)| Some((e.strip_prefix("?? ")?, *path)))
                .map(|(name, path)| {
                    let seen = std::fs::symlink_metadata(root.join(path_of(path)))
                        .ok()
                        .map(|m| {
                            let at = m
                                .modified()
                                .ok()
                                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                                .map_or(0, |d| d.as_nanos());
                            (m.len(), at)
                        });
                    (name.to_owned(), seen)
                })
                .collect();
            let status = entries.into_iter().map(|(e, _)| e).collect();
            Ok(TreeState {
                head,
                merging,
                status,
                diff,
                untracked,
            })
        }
    }

    /// The path an entry of [`status_entries`] names.
    fn entry_path(entry: &str) -> String {
        let path = entry.get(3..).unwrap_or(entry);
        path.split(" <- ").next().unwrap_or(path).to_owned()
    }

    /// The path a `diff --git a/<path> b/<path>` header names. A path that itself holds " b/" is
    /// found as the header's two equal halves; a rename's header gives its new path.
    fn header_path(line: &[u8]) -> String {
        let line = line.strip_suffix(b"\n").unwrap_or(line);
        let rest = line.strip_prefix(b"diff --git a/").unwrap_or(line);
        let half = rest.len().saturating_sub(3) / 2;
        let path = if rest.len() == 2 * half + 3
            && &rest[half..half + 3] == b" b/"
            && rest[..half] == rest[half + 3..]
        {
            &rest[..half]
        } else {
            rest.windows(3)
                .rposition(|w| w == b" b/")
                .map_or(rest, |i| &rest[i + 3..])
        };
        String::from_utf8_lossy(path).into_owned()
    }

    /// Each file's part of a `git diff`, by the path its header names.
    fn diff_parts(diff: &[u8]) -> BTreeMap<String, &[u8]> {
        let mut parts = BTreeMap::new();
        let mut open: Option<(String, usize)> = None;
        let mut at = 0;
        for line in diff.split_inclusive(|b| *b == b'\n') {
            if line.starts_with(b"diff --git ") {
                if let Some((path, from)) = open.take() {
                    parts.insert(path, &diff[from..at]);
                }
                open = Some((header_path(line), at));
            }
            at += line.len();
        }
        if let Some((path, from)) = open {
            parts.insert(path, &diff[from..]);
        }
        parts
    }

    /// The paths whose state differs between `start` and `end`, in order.
    fn changed_paths(start: &TreeState, end: &TreeState) -> BTreeSet<String> {
        let mut paths = BTreeSet::new();
        let (a, b): (BTreeSet<&String>, BTreeSet<&String>) =
            (start.status.iter().collect(), end.status.iter().collect());
        paths.extend(a.symmetric_difference(&b).map(|e| entry_path(e)));
        let (a, b) = (diff_parts(&start.diff), diff_parts(&end.diff));
        paths.extend(
            a.keys()
                .chain(b.keys())
                .filter(|k| a.get(*k) != b.get(*k))
                .cloned(),
        );
        let (a, b) = (&start.untracked, &end.untracked);
        paths.extend(
            a.keys()
                .chain(b.keys())
                .filter(|k| a.get(*k) != b.get(*k))
                .cloned(),
        );
        if paths.is_empty() && start.diff != end.diff {
            paths.insert("the uncommitted diff".to_owned());
        }
        paths
    }

    /// The PASS or FAIL line of the head check, from the state at the start and at the end.
    pub fn compare(start: &TreeState, end: &TreeState) -> std::result::Result<String, String> {
        const AGAIN: &str = "the result describes no single commit; run it again";
        if start.head != end.head {
            return Err(format!(
                "the lane's head moved during the check: {} to {}: {AGAIN}",
                start.head, end.head
            ));
        }
        let head = &start.head;
        if start.merging != end.merging {
            let what = if end.merging { "began" } else { "ended" };
            return Err(format!(
                "a merge {what} in the lane during the check at {head}: {AGAIN}"
            ));
        }
        let changed = changed_paths(start, end);
        if let Some(first) = changed.first() {
            let more = match changed.len() - 1 {
                0 => String::new(),
                n => format!(", and {n} more"),
            };
            // A check that writes a new file git does not ignore (a test's first snapshot, a
            // command's permission files) fails every run until that file is committed.
            let again = match changed
                .iter()
                .find(|p| end.untracked.contains_key(*p) && !start.untracked.contains_key(*p))
            {
                Some(new) => {
                    format!("if a check wrote the new file {new}, commit it; then run it again")
                }
                None => "run it again".to_owned(),
            };
            return Err(format!(
                "the lane's files changed during the check at {head} ({first}{more}): the result \
                 describes no single tree; {again}"
            ));
        }
        Ok(match start.status.len() {
            0 => format!("{head} at the start and the end, no uncommitted file"),
            n => format!(
                "{head} at the start and the end, {n} uncommitted file(s) ({} untracked) unchanged, \
                 checked as they stand",
                start.untracked.len()
            ),
        })
    }

    /// One line a guard adds to the run: an ordinary PASS (`Ok`) or FAIL (`Err`) line.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct GuardLine {
        pub name: &'static str,
        pub secs: u64,
        pub result: std::result::Result<String, String>,
    }

    /// What holds a run still: a line before the first check, where a FAIL ends the run, and a line
    /// after the last.
    pub trait Guard {
        fn begin(&mut self) -> Option<GuardLine>;
        fn end(&mut self) -> Option<GuardLine>;
    }

    /// No guard: a run that adds no line, as the tests run the checks.
    #[cfg(test)]
    pub struct Unguarded;

    #[cfg(test)]
    impl Guard for Unguarded {
        fn begin(&mut self) -> Option<GuardLine> {
            None
        }
        fn end(&mut self) -> Option<GuardLine> {
            None
        }
    }

    /// The lane's lock, held from [`LaneGuard::take`] until [`Guard::end`] or a drop, and the
    /// state the head check compares against.
    pub struct LaneGuard<H, T> {
        begun: GuardLine,
        start: Option<TreeState>,
        tree: T,
        held: Option<H>,
    }

    impl<H, T: Tree> LaneGuard<H, T> {
        /// A guard whose first line is the FAIL `info` under `name`: nothing runs.
        pub fn failed(tree: T, name: &'static str, secs: u64, info: String) -> Self {
            Self {
                begun: GuardLine {
                    name,
                    secs,
                    result: Err(info),
                },
                start: None,
                tree,
                held: None,
            }
        }

        /// Takes `lock` as [`hold`] does, then reads the tree's state at the start.
        pub fn take<L: Lock<Hold = H>>(
            lock: &mut L,
            mut tree: T,
            line: &str,
            tries: u32,
            pause: impl FnMut(),
            say: impl FnMut(&str),
        ) -> Self {
            let started = Instant::now();
            let got = hold(lock, line, tries, pause, say);
            let secs = started.elapsed().as_secs();
            let held = match got {
                Err(e) => {
                    return Self::failed(
                        tree,
                        LOCK_CHECK,
                        secs,
                        format!("cannot lock the lane: {e}"),
                    );
                }
                Ok(Err(holder)) => {
                    return Self::failed(
                        tree,
                        LOCK_CHECK,
                        secs,
                        format!(
                            "another command holds this lane's lock ({holder}); still held after {} \
                             s: no check ran; run it again when that command ends",
                            WAIT_LIMIT.as_secs()
                        ),
                    );
                }
                Ok(Ok(held)) => held,
            };
            match tree.state() {
                Err(e) => Self::failed(
                    tree,
                    GIT_CHECK,
                    secs,
                    format!("cannot read the lane's head: {e:#}: no check ran"),
                ),
                Ok(start) => Self {
                    begun: GuardLine {
                        name: LOCK_CHECK,
                        secs,
                        result: Ok(format!(
                            "held until check-mine ends; a lane command waits for it (head {})",
                            start.head
                        )),
                    },
                    start: Some(start),
                    tree,
                    held: Some(held),
                },
            }
        }
    }

    impl<H, T: Tree> Guard for LaneGuard<H, T> {
        fn begin(&mut self) -> Option<GuardLine> {
            Some(self.begun.clone())
        }

        fn end(&mut self) -> Option<GuardLine> {
            let start = self.start.take()?;
            let started = Instant::now();
            let result = match self.tree.state() {
                Ok(end) => compare(&start, &end),
                Err(e) => Err(format!("cannot read the lane's head at the end: {e:#}")),
            };
            self.held = None;
            Some(GuardLine {
                name: HEAD_CHECK,
                secs: started.elapsed().as_secs(),
                result,
            })
        }
    }

    /// The real guard for the checkout at `root`: its lane's lock, waited for on the real clock. A
    /// checkout with no git folder is a FAIL line.
    pub fn take(root: &Path) -> LaneGuard<File, GitTree> {
        let tree = GitTree(root.to_path_buf());
        let dir = match ci_job::git(root, &["rev-parse", "--absolute-git-dir"]) {
            Ok(Some(dir)) if !dir.is_empty() => PathBuf::from(dir),
            Ok(_) => {
                return LaneGuard::failed(
                    tree,
                    GIT_CHECK,
                    0,
                    format!(
                        "{} has no git folder (git rev-parse --absolute-git-dir failed): no check ran",
                        root.display()
                    ),
                );
            }
            Err(e) => {
                return LaneGuard::failed(tree, GIT_CHECK, 0, format!("{e:#}: no check ran"));
            }
        };
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        LaneGuard::take(
            &mut FileLock(dir.join(LOCK_FILE)),
            tree,
            &holder_line(std::process::id(), secs),
            WAIT_TRIES,
            || std::thread::sleep(WAIT_PAUSE),
            |line| println!("{line}"),
        )
    }

    #[cfg(test)]
    mod tests {
        use std::cell::{Cell, RefCell};
        use std::rc::Rc;

        use super::*;

        const OTHER: &str = "sync pid 4242 since 2026-12-02T07:09:25Z\n";
        const ME_LINE: &str = "check-mine pid 7 since 2001-09-09T01:46:40Z\n";

        /// A lock another holds for its first `busy` tries; it records what is written and whether the
        /// hold was released.
        struct FakeLock {
            busy: u32,
            tries: u32,
            text: String,
            written: Vec<String>,
            released: Rc<Cell<bool>>,
        }

        impl FakeLock {
            fn busy(busy: u32) -> Self {
                Self {
                    busy,
                    tries: 0,
                    text: OTHER.to_owned(),
                    written: Vec::new(),
                    released: Rc::new(Cell::new(false)),
                }
            }
        }

        struct FakeHold(Rc<Cell<bool>>);

        impl Drop for FakeHold {
            fn drop(&mut self) {
                self.0.set(true);
            }
        }

        impl Lock for FakeLock {
            type Hold = FakeHold;
            fn try_hold(&mut self, line: &str) -> std::io::Result<Option<FakeHold>> {
                self.tries += 1;
                if self.tries <= self.busy {
                    return Ok(None);
                }
                self.written.push(line.to_owned());
                Ok(Some(FakeHold(Rc::clone(&self.released))))
            }
            fn read(&self) -> String {
                self.text.clone()
            }
        }

        /// A checkout that answers its states in order.
        struct FakeTree(Rc<RefCell<Vec<TreeState>>>);

        impl Tree for FakeTree {
            fn state(&mut self) -> Result<TreeState> {
                Ok(self.0.borrow_mut().remove(0))
            }
        }

        fn state(head: &str, merging: bool, dirty: &[&str]) -> TreeState {
            TreeState {
                head: head.to_owned(),
                merging,
                status: dirty.iter().map(|d| (*d).to_owned()).collect(),
                diff: Vec::new(),
                untracked: BTreeMap::new(),
            }
        }

        /// A tracked file's part of a diff, holding `line`.
        fn diff_of(path: &str, line: &str) -> Vec<u8> {
            format!(
                "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n+{line}\n"
            )
            .into_bytes()
        }

        /// `base` with `path` uncommitted, holding `line`.
        fn edited(base: &TreeState, path: &str, line: &str) -> TreeState {
            let mut s = base.clone();
            s.status.push(format!(" M {path}"));
            s.diff.extend(diff_of(path, line));
            s
        }

        /// `base` with the untracked `path` of `size` bytes, written at `at`.
        fn untracked(base: &TreeState, path: &str, size: u64, at: u128) -> TreeState {
            let mut s = base.clone();
            s.status.push(format!("?? {path}"));
            s.untracked.insert(path.to_owned(), Some((size, at)));
            s
        }

        /// A checkout whose state cannot be read.
        struct BrokenTree;

        impl Tree for BrokenTree {
            fn state(&mut self) -> Result<TreeState> {
                bail!("git rev-parse HEAD failed")
            }
        }

        fn tree(states: Vec<TreeState>) -> (FakeTree, Rc<RefCell<Vec<TreeState>>>) {
            let shared = Rc::new(RefCell::new(states));
            (FakeTree(Rc::clone(&shared)), shared)
        }

        #[test]
        fn the_holder_line_has_the_lane_tools_form_and_a_holder_is_named_from_its_line() {
            assert_eq!(holder_line(7, 1_000_000_000), ME_LINE);
            assert_eq!(
                holder_line(1, 0),
                "check-mine pid 1 since 1970-01-01T00:00:00Z\n"
            );
            assert_eq!(
                WAIT_TRIES, 31,
                "one try at once, then one after each 2 s pause for 60 s, as the lane tool waits"
            );
            // (case, text, named)
            let cases = [
                (
                    "a lane command",
                    OTHER,
                    "sync pid 4242 since 2026-12-02T07:09:25Z",
                ),
                ("another check-mine", ME_LINE, ME_LINE.trim_end()),
                ("empty", " \n", "its holder has not written its name yet"),
                ("junk", "junk\n", "its lock file reads \"junk\""),
            ];
            for (case, text, named) in cases {
                assert_eq!(describe(text), named, "{case}");
            }
        }

        #[test]
        fn a_lock_held_by_another_waits_its_bounded_tries_then_fails_naming_the_holder() {
            let mut lock = FakeLock::busy(u32::MAX);
            let (t, states) = tree(vec![state("a1", false, &[])]);
            let paused = Cell::new(0);
            let mut said = Vec::new();
            let mut guard = LaneGuard::take(
                &mut lock,
                t,
                ME_LINE,
                WAIT_TRIES,
                || paused.set(paused.get() + 1),
                |line| said.push(line.to_owned()),
            );
            assert_eq!(lock.tries, WAIT_TRIES);
            assert_eq!(paused.get(), WAIT_TRIES - 1, "a pause before each new try");
            assert_eq!(
                said,
                [
                    "check-mine: another command holds this lane's lock (sync pid 4242 since \
                     2026-12-02T07:09:25Z); waiting up to 60 s"
                ],
                "one line, however long the wait"
            );
            assert!(lock.written.is_empty(), "a waiter never writes");
            assert_eq!(
                guard.begin(),
                Some(GuardLine {
                    name: LOCK_CHECK,
                    secs: 0,
                    result: Err(
                        "another command holds this lane's lock (sync pid 4242 since \
                                 2026-12-02T07:09:25Z); still held after 60 s: no check ran; run it \
                                 again when that command ends"
                            .to_owned()
                    ),
                })
            );
            assert_eq!(
                guard.end(),
                None,
                "no head check after a run that never began"
            );
            assert_eq!(states.borrow().len(), 1, "the head is never read");
        }

        #[test]
        fn a_free_lock_is_taken_written_held_through_the_run_and_released_at_its_end() {
            // (case, busy tries before it frees, pauses)
            for (case, busy, pauses) in [("free at once", 0, 0), ("freed during the wait", 2, 2)] {
                let mut lock = FakeLock::busy(busy);
                let released = Rc::clone(&lock.released);
                let (t, _) = tree(vec![state("a1", false, &[]), state("a1", false, &[])]);
                let paused = Cell::new(0);
                let mut guard = LaneGuard::take(
                    &mut lock,
                    t,
                    ME_LINE,
                    WAIT_TRIES,
                    || paused.set(paused.get() + 1),
                    |_| {},
                );
                assert_eq!(paused.get(), pauses, "{case}");
                assert_eq!(lock.written, [ME_LINE], "{case}: its own line");
                let begun = guard.begin().expect("a lock line");
                assert_eq!(begun.name, LOCK_CHECK, "{case}");
                assert_eq!(
                    begun.result,
                    Ok(
                        "held until check-mine ends; a lane command waits for it (head a1)"
                            .to_owned()
                    ),
                    "{case}"
                );
                assert!(!released.get(), "{case}: held while the checks run");
                let ended = guard.end().expect("a head line");
                assert_eq!(ended.name, HEAD_CHECK, "{case}");
                assert!(ended.result.is_ok(), "{case}: {:?}", ended.result);
                assert!(released.get(), "{case}: released at the end");
            }
        }

        #[test]
        fn a_dropped_guard_releases_the_lock_as_a_panic_or_an_error_drops_it() {
            let mut lock = FakeLock::busy(0);
            let released = Rc::clone(&lock.released);
            let (t, _) = tree(vec![state("a1", false, &[])]);
            let guard = LaneGuard::take(&mut lock, t, ME_LINE, 1, || {}, |_| {});
            assert!(!released.get());
            drop(guard);
            assert!(released.get());
        }

        #[test]
        fn the_head_check_passes_only_when_head_merge_and_every_file_are_as_they_were() {
            let a = "1111111111111111111111111111111111111111";
            let b = "2222222222222222222222222222222222222222";
            let clean = state(a, false, &[]);
            let one = edited(&clean, "xtask/src/check_mine.rs", "one");
            let new_file = untracked(&clean, "xtask/src/new.rs", 10, 5);
            let again = |path: &str| {
                format!(
                    "the lane's files changed during the check at {a} ({path}): the result \
                     describes no single tree; run it again"
                )
            };
            // (case, start, end, the line)
            let cases = [
                (
                    "same head, clean",
                    clean.clone(),
                    clean.clone(),
                    Ok(format!("{a} at the start and the end, no uncommitted file")),
                ),
                (
                    "same head, the same uncommitted work",
                    untracked(&one, "xtask/src/new.rs", 10, 5),
                    untracked(&one, "xtask/src/new.rs", 10, 5),
                    Ok(format!(
                        "{a} at the start and the end, 2 uncommitted file(s) (1 untracked) \
                         unchanged, checked as they stand"
                    )),
                ),
                (
                    "the head moved",
                    clean.clone(),
                    state(b, false, &[]),
                    Err(format!(
                        "the lane's head moved during the check: {a} to {b}: the result describes \
                         no single commit; run it again"
                    )),
                ),
                (
                    "a merge began",
                    clean.clone(),
                    state(a, true, &["UU app/x.ts"]),
                    Err(format!(
                        "a merge began in the lane during the check at {a}: the result describes no \
                         single commit; run it again"
                    )),
                ),
                (
                    "a tracked file became uncommitted",
                    clean.clone(),
                    edited(&clean, "crates/a/src/lib.rs", "x"),
                    Err(again("crates/a/src/lib.rs")),
                ),
                (
                    "a file uncommitted at the start is edited again",
                    one.clone(),
                    edited(&clean, "xtask/src/check_mine.rs", "two"),
                    Err(again("xtask/src/check_mine.rs")),
                ),
                (
                    "an untracked file of the change is edited",
                    new_file.clone(),
                    untracked(&clean, "xtask/src/new.rs", 10, 6),
                    Err(again("xtask/src/new.rs")),
                ),
                (
                    "a new untracked file appears, as a test's snapshot would",
                    clean.clone(),
                    untracked(&clean, "app/src/__snapshots__/x.test.ts.snap", 3, 1),
                    Err(format!(
                        "the lane's files changed during the check at {a} \
                         (app/src/__snapshots__/x.test.ts.snap): the result describes no single \
                         tree; if a check wrote the new file app/src/__snapshots__/x.test.ts.snap, \
                         commit it; then run it again"
                    )),
                ),
                (
                    "two files changed",
                    clean.clone(),
                    untracked(&one, "xtask/src/new.rs", 10, 5),
                    Err(format!(
                        "the lane's files changed during the check at {a} (xtask/src/check_mine.rs, \
                         and 1 more): the result describes no single tree; if a check wrote the new \
                         file xtask/src/new.rs, commit it; then run it again"
                    )),
                ),
            ];
            for (case, start, end, want) in cases {
                assert_eq!(compare(&start, &end), want, "{case}");
            }
        }

        #[test]
        fn a_diff_part_is_named_by_the_path_its_header_names() {
            // (case, the path)
            let cases = [
                ("plain", "crates/a/src/lib.rs"),
                ("a space and b/ inside the name", "x b/y"),
                ("a name that ends as it begins", "a b/a b"),
            ];
            for (case, path) in cases {
                let diff = diff_of(path, "l");
                let parts = diff_parts(&diff);
                assert_eq!(parts.keys().collect::<Vec<_>>(), [path], "{case}");
            }
            let renamed = b"diff --git a/old b/new\nsimilarity index 100%\n";
            assert_eq!(
                diff_parts(renamed).keys().collect::<Vec<_>>(),
                ["new"],
                "a rename"
            );
        }

        #[test]
        fn status_entries_are_read_from_gits_nul_separated_form() {
            // (case, the output, the entries)
            let cases: [(&str, &[u8], Vec<&str>); 4] = [
                ("none", b"", vec![]),
                (
                    "a leading space kept, a space in a name",
                    b" M a\0?? b c\0",
                    vec![" M a", "?? b c"],
                ),
                (
                    "a rename",
                    b"R  new\0old\0 M z\0",
                    vec!["R  new <- old", " M z"],
                ),
                (
                    "a name that is not UTF-8",
                    b"?? a\xffb\0",
                    vec!["?? a\\xffb"],
                ),
            ];
            for (case, z, want) in cases {
                let got = status_entries(z);
                let lines: Vec<&str> = got.iter().map(|(e, _)| e.as_str()).collect();
                assert_eq!(lines, want, "{case}");
                for (e, path) in &got {
                    assert_eq!(entry_path(e), shown(path), "{case}: the path's bytes");
                }
                let paths: Vec<String> = got.iter().map(|(e, _)| entry_path(e)).collect();
                let want_paths: Vec<&str> = want
                    .iter()
                    .map(|e| e[3..].split(" <- ").next().expect("a path"))
                    .collect();
                assert_eq!(paths, want_paths, "{case}");
            }
        }

        /// An untracked file whose name is not UTF-8 is read by its own bytes, so an edit to it is seen.
        #[cfg(unix)]
        #[test]
        fn a_name_that_is_not_utf8_keeps_its_bytes_as_a_path() {
            let (_, path) = status_entries(b"?? a\xffb\0")[0];
            assert_eq!(path_of(path).as_os_str().as_encoded_bytes(), b"a\xffb");
        }

        #[test]
        fn a_lane_whose_head_cannot_be_read_fails_as_lane_git_not_as_its_lock() {
            let mut lock = FakeLock::busy(0);
            let released = Rc::clone(&lock.released);
            let mut guard = LaneGuard::take(&mut lock, BrokenTree, ME_LINE, 1, || {}, |_| {});
            let begun = guard.begin().expect("a first line");
            assert_eq!(begun.name, GIT_CHECK);
            assert_eq!(
                begun.result,
                Err(
                    "cannot read the lane's head: git rev-parse HEAD failed: no check ran"
                        .to_owned()
                )
            );
            assert!(
                released.get(),
                "no lock is kept for a run that never begins"
            );
            // The real checkout with no git folder.
            let tmp = tempfile::tempdir().expect("tmp");
            let begun = take(tmp.path()).begin().expect("a first line");
            assert_eq!(begun.name, GIT_CHECK);
            let words = begun.result.expect_err("a FAIL");
            assert!(words.contains("has no git folder"), "{words}");
        }

        #[test]
        fn a_moved_head_is_the_guards_last_line() {
            let mut lock = FakeLock::busy(0);
            let (t, _) = tree(vec![state("a1", false, &[]), state("b2", false, &[])]);
            let mut guard = LaneGuard::take(&mut lock, t, ME_LINE, 1, || {}, |_| {});
            assert!(guard.begin().expect("begun").result.is_ok());
            assert_eq!(
                guard.end().expect("ended").result,
                Err(
                    "the lane's head moved during the check: a1 to b2: the result describes no \
                     single commit; run it again"
                        .to_owned()
                )
            );
        }

        /// The real flock: a second holder is refused while the first holds, and takes it after.
        #[test]
        fn the_real_lock_refuses_a_second_holder_until_the_first_drops() {
            let tmp = tempfile::tempdir().expect("tmp");
            let path = tmp.path().join(LOCK_FILE);
            let mut first = FileLock(path.clone());
            let mut second = FileLock(path.clone());
            let held = first.try_hold(ME_LINE).expect("io").expect("free");
            assert!(
                second.try_hold(OTHER).expect("io").is_none(),
                "held by the first"
            );
            assert_eq!(
                second.read(),
                ME_LINE,
                "the waiter reads the holder's line, unchanged"
            );
            drop(held);
            let again = second.try_hold(OTHER).expect("io");
            assert!(again.is_some(), "free after the first dropped");
            assert_eq!(second.read(), OTHER);
        }

        /// A child this process starts inherits no descriptor of the held lock, so the lock cannot
        /// outlive this process in a child. The child's own stdin is the control: an inherited
        /// descriptor shows in `/dev/fd`.
        #[cfg(unix)]
        #[test]
        fn a_child_does_not_inherit_the_held_lock() {
            use std::os::fd::AsRawFd as _;
            let tmp = tempfile::tempdir().expect("tmp");
            let held = FileLock(tmp.path().join(LOCK_FILE))
                .try_hold(ME_LINE)
                .expect("io")
                .expect("free");
            let fd = held.as_raw_fd();
            let out = std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg(format!(
                    "test -e /dev/fd/0 || exit 2; test -e /dev/fd/{fd} && exit 3; exit 0"
                ))
                .stdin(std::process::Stdio::piped())
                .status()
                .expect("sh runs");
            assert_eq!(
                out.code(),
                Some(0),
                "2: the probe sees no stdin; 3: fd {fd} was inherited"
            );
        }

        /// The real tree read: an edit to a file already uncommitted, and an edit to an untracked
        /// file, each change the state; a read changes nothing.
        #[test]
        fn the_real_tree_sees_an_edit_to_an_uncommitted_file_and_to_an_untracked_one() {
            let tmp = tempfile::tempdir().expect("tmp");
            let root = tmp.path();
            let git = |args: &[&str]| {
                let ok = std::process::Command::new("git")
                    .args([
                        "-c",
                        "user.name=t",
                        "-c",
                        "user.email=t@t",
                        "-c",
                        "commit.gpgsign=false",
                    ])
                    .args(args)
                    .current_dir(root)
                    .output()
                    .expect("git runs")
                    .status
                    .success();
                assert!(ok, "git {args:?}");
            };
            let put =
                |path: &str, text: &str| std::fs::write(root.join(path), text).expect("write");
            git(&["init", "-q"]);
            put("a.txt", "zero\n");
            git(&["add", "a.txt"]);
            git(&["commit", "-q", "-m", "a"]);
            let mut tree = GitTree(root.to_path_buf());
            put("a.txt", "one\n");
            put("new.txt", "x");
            let start = tree.state().expect("state");
            assert_eq!(start.status, [" M a.txt", "?? new.txt"]);
            assert_eq!(
                compare(&start, &tree.state().expect("state")).map(|_| ()),
                Ok(())
            );
            // (case, path, its new text)
            for (case, path, text) in [
                ("the uncommitted tracked file again", "a.txt", "two\n"),
                ("the untracked file", "new.txt", "xy"),
            ] {
                let before = tree.state().expect("state");
                put(path, text);
                let words = compare(&before, &tree.state().expect("state")).expect_err(case);
                assert!(words.contains(&format!("({path})")), "{case}: {words}");
            }
            // (case, a git setting that changes the prefixes of the diff header's names)
            for (case, key) in [
                ("mnemonic prefixes", "diff.mnemonicPrefix"),
                ("no prefixes", "diff.noprefix"),
            ] {
                git(&["config", key, "true"]);
                let before = tree.state().expect("state");
                put("a.txt", case);
                let words = compare(&before, &tree.state().expect("state")).expect_err(case);
                assert!(words.contains("(a.txt)"), "{case}: {words}");
                git(&["config", "--unset", key]);
            }
        }

        /// The real head read: this checkout's HEAD, as git names it.
        #[test]
        fn the_real_tree_reads_this_checkouts_head() {
            let root = crate::workspace_root().expect("the test binary runs inside the workspace");
            let head = ci_job::git(&root, &["rev-parse", "HEAD"])
                .expect("git")
                .expect("a HEAD");
            let got = GitTree(root).state().expect("state");
            assert_eq!(got.head, head);
            assert_eq!(got.head.len(), 40);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::gate_map::{Package, RootDelta};

    fn root() -> PathBuf {
        crate::workspace_root().expect("the test binary runs inside the workspace")
    }

    fn pkg(name: &str, dir: &str, deps: &[&str]) -> Package {
        Package {
            name: name.to_owned(),
            dir: dir.to_owned(),
            graph: Graph::Workspace,
            lib: true,
            deps: deps.iter().map(|d| (*d).to_owned()).collect(),
        }
    }

    /// A leaf `a`, `b` that depends on it, and xtask.
    fn pkgs() -> Packages {
        Packages(
            vec![
                pkg("a", "crates/a/", &[]),
                pkg("b", "crates/b/", &["crates/a/"]),
                pkg("xtask", "xtask/", &[]),
            ],
            BTreeMap::new(),
            BTreeSet::new(),
        )
    }

    fn strings(w: &[&str]) -> Vec<String> {
        w.iter().map(|s| (*s).to_owned()).collect()
    }

    /// The checks of `changed`; `lock` is what the root lock's change reaches, when it changed.
    fn derived(changed: &[&str], lock: Option<&[&str]>) -> Derived {
        derived_with(&pkgs(), changed, lock, &[], |_| {})
    }

    /// The checks of `changed` over `pkgs`, each of `files` read as its text, after `adjust`
    /// changes the plan.
    fn derived_with(
        pkgs: &Packages,
        changed: &[&str],
        lock: Option<&[&str]>,
        files: &[(&str, &str)],
        adjust: impl FnOnce(&mut Plan),
    ) -> Derived {
        let changed = strings(changed);
        let delta = RootDelta {
            lock: lock.map_or_else(
                || Err("not changed".to_owned()),
                |names| Ok(names.iter().map(|s| (*s).to_owned()).collect()),
            ),
            manifest: Err("not changed".to_owned()),
            native_at_base: None,
        };
        let mut p = gate_map::plan_with(
            pkgs,
            &changed,
            gate_map::READS,
            &delta,
            None,
            gate_map::Target::Local,
        );
        adjust(&mut p);
        let read = |c: &str| {
            files
                .iter()
                .find(|(f, _)| *f == c)
                .map(|(_, t)| (*t).to_owned())
        };
        let d = derive(&root(), pkgs, &p, &changed, &[], &read);
        let every = every_name(&root());
        for c in &d.checks {
            assert!(
                every.contains(&c.name),
                "{}: --only refuses this name before the lock",
                c.name
            );
        }
        d
    }

    #[test]
    fn stand_in_consumers_match_workspace_sources() {
        let root = root();
        let packages = Packages::load(&root).expect("workspace packages");
        // Match the builder identifiers, including imported names, but not their definitions.
        let builders = hylla_test_support::STAND_INS.map(|name| format!("build_{name}"));
        let hits = ci_job::git(
            &root,
            &["grep", "-w", "-E", &builders.join("|"), "--", "*.rs"],
        )
        .expect("search Rust sources")
        .expect("stand-in builders in the workspace");
        let mut callers = BTreeSet::new();
        for line in hits.lines() {
            let (path, source) = line.split_once(':').expect("git grep path and source");
            if source.trim_start().starts_with("//") {
                continue;
            }
            if let Some(index) = packages.owner(path) {
                let pkg = &packages.0[index];
                if pkg.graph == Graph::Workspace && pkg.name != "hylla-test-support" {
                    callers.insert(pkg.name.as_str());
                }
            }
        }
        assert_eq!(
            callers,
            BTreeSet::from(STAND_IN_CONSUMERS),
            "workspace stand-in consumers"
        );
    }

    #[test]
    fn listed_tests_build_stand_ins_first_only_for_reached_consumers() {
        for (package, needs_build) in [
            ("hylla-cli", true),
            ("hylla-core", true),
            ("hylla-fe-api", true),
            ("xtask", true),
            ("unrelated", false),
        ] {
            // A whole-gate change tests only the locally changed package.
            let packages = Packages(
                vec![pkg(package, "crates/example/", &[])],
                BTreeMap::new(),
                BTreeSet::new(),
            );
            let mut plan = derived_with(
                &packages,
                &[
                    ".github/workflows/hosted-gate.yml",
                    "crates/example/src/lib.rs",
                ],
                None,
                &[],
                |_| {},
            );
            keep_only(&mut plan, &strings(&["tests"]))
                .expect("select tests and their prerequisite");
            let lines = list_lines(&root(), &plan, "test");
            let tests = lines
                .iter()
                .position(|l| l.starts_with("CHECK tests "))
                .expect("nextest planned");
            let build = lines
                .iter()
                .position(|l| l.starts_with("CHECK ") && l.ends_with("cargo xtask stand-ins"));
            if needs_build {
                assert!(build.is_some_and(|i| i < tests), "{package}: {lines:?}");
            } else {
                assert_eq!(build, None, "{package}");
            }
        }
    }

    fn heavy_of<'a>(d: &'a Derived, name: &str) -> Option<&'a [String]> {
        d.checks
            .iter()
            .find(|c| c.name == name)
            .and_then(|c| match &c.how {
                How::Heavy(argv) | How::Locked(argv, _) => Some(argv.as_slice()),
                _ => None,
            })
    }

    fn light_of<'a>(d: &'a Derived, name: &str) -> Option<&'a [String]> {
        d.checks
            .iter()
            .find(|c| c.name == name)
            .and_then(|c| match &c.how {
                How::Light(cmd) | How::Online(cmd) => Some(cmd.args.as_slice()),
                _ => None,
            })
    }

    struct Case {
        what: &'static str,
        changed: &'static [&'static str],
        lock: Option<&'static [&'static str]>,
        /// The text of a changed file, when the case reads one.
        files: &'static [(&'static str, &'static str)],
        everything: bool,
        has: &'static [&'static str],
        lacks: &'static [&'static str],
        heavy: &'static [(&'static str, &'static [&'static str])],
        light: &'static [(&'static str, &'static [&'static str])],
        left: &'static [&'static str],
    }

    const QUICK: &[&str] = &[
        "fmt-workspace",
        "fmt-app-src-tauri",
        "fmt-mobile-src-tauri",
        "locked-read-workspace",
        "locked-read-app-src-tauri",
        "locked-read-mobile-src-tauri",
    ];

    const CASES: &[Case] = &[
        Case {
            what: "a leaf crate: its format, its clippy and the tests of it and its dependents",
            changed: &["crates/a/src/lib.rs"],
            lock: None,
            files: &[],
            everything: false,
            has: &[
                "lint-board-open-sites",
                "lint-constitution-check",
                "lint-env-guard",
                "lint-team-id",
                "lint-self-ingest-shape",
                "unused-deps-workspace",
                "doc-counts",
                "doc-foundation",
            ],
            lacks: &[
                "licences",
                "lint-doc-counts",
                "lint-doc-foundation",
                "duplicate-deps-workspace",
                "vitest-app",
                "deps-osv",
            ],
            heavy: &[
                (
                    "clippy",
                    &[
                        "cargo",
                        "clippy",
                        "--locked",
                        "--all-targets",
                        "--all-features",
                        "-p",
                        "a",
                        "-p",
                        "b",
                        "--",
                        "-D",
                        "warnings",
                    ],
                ),
                ("stand-ins", &["cargo", "xtask", "stand-ins"]),
                (
                    "tests",
                    &[
                        "cargo",
                        "nextest",
                        "run",
                        "--locked",
                        "--all-features",
                        "-p",
                        "a",
                        "-p",
                        "b",
                        "-p",
                        "xtask",
                        "-E",
                        "(package(=a) | package(=b) | package(=xtask)) & not group(=timing)",
                        "--no-fail-fast",
                    ],
                ),
                (
                    "rustdoc",
                    &[
                        "cargo",
                        "doc",
                        "--locked",
                        "-p",
                        "a",
                        "-p",
                        "b",
                        "--all-features",
                        "--no-deps",
                    ],
                ),
            ],
            light: &[(
                "lint-team-id",
                &[
                    "run",
                    "--allowOnly=false",
                    "scripts/team-id-not-tracked.test.ts",
                ],
            )],
            left: &["lint", "frontend-unit", "workspace-features"],
        },
        Case {
            what: "a root lock change: the duplicate scans and the scanners, no licence check",
            changed: &["Cargo.lock"],
            lock: Some(&["a"]),
            files: &[],
            everything: false,
            has: &[
                "duplicate-deps-workspace",
                "deps-osv",
                "deps-deny-workspace",
                "doc-counts",
            ],
            lacks: &["licences"],
            heavy: &[
                (
                    "clippy",
                    &[
                        "cargo",
                        "clippy",
                        "--locked",
                        "--all-targets",
                        "--all-features",
                        "-p",
                        "a",
                        "--",
                        "-D",
                        "warnings",
                    ],
                ),
                ("stand-ins", &["cargo", "xtask", "stand-ins"]),
                (
                    "tests",
                    &[
                        "cargo",
                        "nextest",
                        "run",
                        "--locked",
                        "--all-features",
                        "-p",
                        "a",
                        "-p",
                        "xtask",
                        "-E",
                        "(package(=a) | package(=xtask)) & not group(=timing)",
                        "--no-fail-fast",
                    ],
                ),
                (
                    "rustdoc",
                    &[
                        "cargo",
                        "doc",
                        "--locked",
                        "-p",
                        "a",
                        "--all-features",
                        "--no-deps",
                    ],
                ),
            ],
            light: &[],
            left: &["lint", "frontend-unit", "workspace-features"],
        },
        Case {
            what: "docs only: no cargo run, the doc checks",
            changed: &["docs/notes.md"],
            lock: None,
            files: &[],
            everything: false,
            has: &["doc-counts", "doc-foundation"],
            lacks: &[
                "clippy",
                "tests",
                "licences",
                "lint-env-guard",
                "lint-team-id",
                "vitest-mobile",
            ],
            heavy: &[],
            light: &[],
            left: &[],
        },
        Case {
            what: "an app file: the type check, biome on that file, vitest of its folder",
            changed: &["app/src/main.tsx"],
            lock: None,
            files: &[],
            everything: false,
            has: &[
                "typecheck-tsconfig",
                "typecheck-tsconfig-e2e",
                "licences",
                "no-font-sources",
            ],
            lacks: &["clippy", "tests"],
            heavy: &[("vitest-app", &["vitest", "app", "run", "src/"])],
            light: &[
                (
                    "biome-lint",
                    &[
                        "lint",
                        "--no-errors-on-unmatched",
                        "--files-ignore-unknown=true",
                        "src/main.tsx",
                    ],
                ),
                (
                    "biome-format",
                    &[
                        "format",
                        "--no-errors-on-unmatched",
                        "--files-ignore-unknown=true",
                        "src/main.tsx",
                    ],
                ),
                ("typecheck-tsconfig", &["--noEmit", "-p", "tsconfig.json"]),
            ],
            left: &["lint", "frontend-static", "frontend-unit", "e2e"],
        },
        Case {
            what: "an xtask gate file: every job selected, xtask's own lint and tests here",
            changed: &["xtask/src/gate_map.rs"],
            lock: None,
            files: &[],
            everything: true,
            has: &[
                "lint-constitution-check",
                "deps-osv",
                "typecheck-tsconfig",
                "licences",
            ],
            lacks: &["vitest-app", "vitest-mobile", "biome-lint"],
            heavy: &[
                (
                    "clippy",
                    &[
                        "cargo",
                        "clippy",
                        "--locked",
                        "--all-targets",
                        "--all-features",
                        "-p",
                        "xtask",
                        "--",
                        "-D",
                        "warnings",
                    ],
                ),
                ("stand-ins", &["cargo", "xtask", "stand-ins"]),
                (
                    "tests",
                    &[
                        "cargo",
                        "nextest",
                        "run",
                        "--locked",
                        "--all-features",
                        "-p",
                        "xtask",
                        "-E",
                        "(package(=xtask)) & not group(=timing)",
                        "--no-fail-fast",
                    ],
                ),
                (
                    "rustdoc",
                    &[
                        "cargo",
                        "doc",
                        "--locked",
                        "-p",
                        "xtask",
                        "--all-features",
                        "--no-deps",
                    ],
                ),
            ],
            light: &[],
            left: &[
                "lint",
                "test",
                "frontend-static",
                "frontend-unit",
                "tauri-suites",
                "e2e",
                "workspace-features",
            ],
        },
        Case {
            what: "linux-only code in a changed file: left to GitHub, which builds it",
            changed: &["crates/a/src/lib.rs"],
            lock: None,
            files: &[(
                "crates/a/src/lib.rs",
                "#[cfg(target_os = \"linux\")]\nfn only_there() {}\n",
            )],
            everything: false,
            has: &["unused-deps-workspace"],
            lacks: &[],
            heavy: &[
                (
                    "clippy",
                    &[
                        "cargo",
                        "clippy",
                        "--locked",
                        "--all-targets",
                        "--all-features",
                        "-p",
                        "a",
                        "-p",
                        "b",
                        "--",
                        "-D",
                        "warnings",
                    ],
                ),
                ("stand-ins", &["cargo", "xtask", "stand-ins"]),
                (
                    "tests",
                    &[
                        "cargo",
                        "nextest",
                        "run",
                        "--locked",
                        "--all-features",
                        "-p",
                        "a",
                        "-p",
                        "b",
                        "-p",
                        "xtask",
                        "-E",
                        "(package(=a) | package(=b) | package(=xtask)) & not group(=timing)",
                        "--no-fail-fast",
                    ],
                ),
                (
                    "rustdoc",
                    &[
                        "cargo",
                        "doc",
                        "--locked",
                        "-p",
                        "a",
                        "-p",
                        "b",
                        "--all-features",
                        "--no-deps",
                    ],
                ),
            ],
            light: &[],
            left: &["lint", "frontend-unit", "workspace-features", "linux-only"],
        },
        Case {
            what: "biome's config: biome over the whole app, as the hosted job runs it",
            changed: &["app/biome.json"],
            lock: None,
            files: &[],
            everything: false,
            has: &["typecheck-tsconfig"],
            lacks: &[],
            heavy: &[],
            light: &[
                ("biome-lint", &["lint", "."]),
                ("biome-format", &["format", "."]),
            ],
            left: &["lint", "frontend-static", "frontend-unit", "e2e"],
        },
    ];

    #[test]
    fn workspace_format_is_a_local_task_not_a_service_run() {
        let d = derived(&["xtask/src/check_mine.rs"], None);
        let check = d.checks.iter().find(|c| c.name == "fmt-workspace").unwrap();
        assert_eq!(
            command_line(&root(), check, "unused"),
            "in xtask: cargo fmt --all -- --check"
        );
    }

    #[test]
    fn each_change_gets_the_checks_the_hosted_plan_selects() {
        for case in CASES {
            let d = derived_with(&pkgs(), case.changed, case.lock, case.files, |_| {});
            let what = case.what;
            let names: Vec<&str> = d.checks.iter().map(|c| c.name.as_str()).collect();
            assert_eq!(
                d.everything.is_some(),
                case.everything,
                "{what}: {:?}",
                d.everything
            );
            for want in QUICK.iter().chain(case.has) {
                assert!(names.contains(want), "{what}: no {want} in {names:?}");
            }
            for not in case.lacks {
                assert!(!names.contains(not), "{what}: {not} in {names:?}");
            }
            for (name, argv) in case.heavy {
                assert_eq!(
                    heavy_of(&d, name),
                    Some(strings(argv).as_slice()),
                    "{what}: {name}"
                );
            }
            let heavy: Vec<&str> = d
                .checks
                .iter()
                .filter(|c| c.how.is_heavy())
                .map(|c| c.name.as_str())
                .collect();
            let want: Vec<&str> = case.heavy.iter().map(|(n, _)| *n).collect();
            assert_eq!(heavy, want, "{what}: the heavy checks");
            for (name, args) in case.light {
                assert_eq!(
                    light_of(&d, name),
                    Some(strings(args).as_slice()),
                    "{what}: {name}"
                );
            }
            let left: BTreeSet<&str> = d.left.iter().map(|(j, _)| j.as_str()).collect();
            let want: BTreeSet<&str> = case.left.iter().copied().collect();
            assert_eq!(left, want, "{what}: {:?}", d.left);
            // A builder hears the light verdicts before the queue.
            let first_heavy = d.checks.iter().position(|c| c.how.is_heavy());
            if let Some(i) = first_heavy {
                assert!(d.checks[i..].iter().all(|c| c.how.is_heavy()), "{what}");
            }
        }
    }

    /// The fixture and the two Tauri crates: the desktop one depends on `b`.
    fn tauri_pkgs() -> Packages {
        let mut p = pkgs();
        for (name, dir, graph, deps) in [
            (
                "hylla-app",
                "app/src-tauri/",
                Graph::Desktop,
                &["crates/b/"][..],
            ),
            ("hylla-mobile", "mobile/src-tauri/", Graph::Mobile, &[][..]),
        ] {
            p.0.push(Package {
                graph,
                ..pkg(name, dir, deps)
            });
        }
        p
    }

    #[test]
    fn a_change_that_reaches_a_tauri_crate_runs_its_clippy_here() {
        const APP: &str = "clippy-app-src-tauri";
        const MOBILE: &str = "clippy-mobile-src-tauri";
        // What, the changed paths, whether the plan selects every job, the Tauri clippies planned.
        let cases: &[(&str, &[&str], bool, &[&str])] = &[
            (
                "a test file of the desktop crate",
                &["app/src-tauri/tests/x.rs"],
                false,
                &[APP],
            ),
            (
                "a phone source file, which the desktop's shipped-command lock reads",
                &["mobile/src-tauri/src/x.rs"],
                false,
                &[APP, MOBILE],
            ),
            ("a docs file", &["docs/notes.md"], false, &[]),
            (
                "a workspace crate the desktop crate depends on",
                &["crates/a/src/lib.rs"],
                false,
                &[APP],
            ),
            (
                "every job selected: the Tauri crates a changed path is in",
                &["xtask/src/gate_map.rs", "app/src-tauri/src/lib.rs"],
                true,
                &[APP],
            ),
        ];
        let pkgs = tauri_pkgs();
        for (what, changed, everything, want) in cases {
            let d = derived_with(&pkgs, changed, None, &[], |_| {});
            assert_eq!(
                d.everything.is_some(),
                *everything,
                "{what}: {:?}",
                d.everything
            );
            let got: Vec<&str> = d
                .checks
                .iter()
                .map(|c| c.name.as_str())
                .filter(|n| n.starts_with("clippy-"))
                .collect();
            assert_eq!(got, *want, "{what}");
            let tauri_left = d.left.iter().find(|(j, _)| j == "tauri-suites");
            if want.is_empty() {
                assert!(tauri_left.is_none(), "{what}: {:?}", d.left);
                continue;
            }
            let (_, why) = tauri_left.unwrap_or_else(|| panic!("{what}: {:?}", d.left));
            assert!(
                why.contains("the two Tauri crates' tests, which launch the apps"),
                "{what}: {why}"
            );
            for (graph, _) in TAURI_CLIPPY {
                let (_, manifest) = gate_map::GRAPHS.iter().find(|(g, _)| *g == graph).unwrap();
                let name = format!("clippy-{}", graph_name(manifest));
                assert_eq!(
                    why.contains(&format!("the clippy of {manifest}")),
                    !want.contains(&name.as_str()),
                    "{what}: {why}"
                );
            }
        }
    }

    /// The words are the `tauri-suites` job's own, sent through the run service.
    #[test]
    fn a_tauri_clippy_sends_the_jobs_words_through_the_service() {
        let d = derived_with(
            &tauri_pkgs(),
            &["app/src-tauri/tests/x.rs"],
            None,
            &[],
            |_| {},
        );
        assert_eq!(
            heavy_of(&d, "clippy-app-src-tauri"),
            Some(
                strings(&[
                    "cargo",
                    "clippy",
                    "--locked",
                    "--manifest-path",
                    "app/src-tauri/Cargo.toml",
                    "--all-targets",
                    "--",
                    "-D",
                    "warnings",
                ])
                .as_slice()
            )
        );
        assert!(matches!(
            d.checks
                .iter()
                .find(|c| c.name == "clippy-app-src-tauri")
                .map(|c| &c.how),
            Some(How::Heavy(_))
        ));
        let (_, steps) = ci_job::job_steps("tauri-suites", &root())
            .into_iter()
            .find(|(l, _)| l.starts_with("cargo clippy ") && l.contains("app/src-tauri/Cargo.toml"))
            .expect("tauri-suites runs the app crate's clippy");
        let StepView::Cmd { args, .. } = steps else {
            panic!("tauri-suites' clippy is a command");
        };
        assert_eq!(
            heavy_of(&d, "clippy-app-src-tauri").map(|a| &a[1..]),
            Some(args.as_slice())
        );
    }

    /// Every Tauri manifest the jobs build has its clippy tier here.
    #[test]
    fn each_tauri_manifest_has_a_clippy_tier() {
        for (manifest, _) in ci_job::TAURI_MANIFESTS {
            let graph = gate_map::GRAPHS
                .iter()
                .find(|(_, m)| m == manifest)
                .map(|(g, _)| *g);
            assert!(
                graph.is_some_and(|g| TAURI_CLIPPY.iter().any(|(t, _)| *t == g)),
                "{manifest} has no clippy tier in TAURI_CLIPPY"
            );
        }
    }

    #[test]
    fn the_whole_gate_never_becomes_a_workspace_run_here() {
        let d = derived(&["xtask/src/gate_map.rs"], None);
        for c in &d.checks {
            if let How::Heavy(argv) | How::Locked(argv, _) = &c.how {
                assert!(
                    !argv.iter().any(|a| a == "--workspace"),
                    "{}: {argv:?}",
                    c.name
                );
            }
        }
        let (_, why) = d
            .left
            .iter()
            .find(|(j, _)| j == "test")
            .expect("test is left");
        assert!(why.contains("every other workspace package"), "{why}");
    }

    #[test]
    fn rustdoc_runs_on_the_clippy_set_and_lint_leaves_only_the_other_packages_docs() {
        let cases: [(&str, &[&str], &str); 3] = [
            (
                "a leaf crate",
                &["crates/a/src/lib.rs"],
                "rustdoc of every other workspace package: ",
            ),
            (
                "an xtask gate file",
                &["xtask/src/gate_map.rs"],
                "rustdoc of every other workspace package: ",
            ),
            (
                "a root lock change",
                &["Cargo.lock"],
                "rustdoc of every other workspace package: ",
            ),
        ];
        for (what, changed, left_words) in cases {
            let lock: Option<&[&str]> = (changed == ["Cargo.lock"]).then_some(&["a"]);
            let d = derived(changed, lock);
            let packages = |name: &str| -> Vec<String> {
                let argv = heavy_of(&d, name).unwrap_or_else(|| panic!("{what}: no {name}"));
                argv.windows(2)
                    .filter(|w| w[0] == "-p")
                    .map(|w| w[1].clone())
                    .collect()
            };
            assert_eq!(packages("rustdoc"), packages("clippy"), "{what}");
            let (_, why) = d
                .left
                .iter()
                .find(|(j, _)| j == "lint")
                .unwrap_or_else(|| panic!("{what}: lint is not left"));
            assert!(why.contains(left_words), "{what}: {why}");
            assert!(why.contains("docs job builds"), "{what}: {why}");
            assert!(
                !why.contains("the workspace rustdoc check"),
                "{what}: {why}"
            );
        }
        let d = derived(&["docs/notes.md"], None);
        assert!(heavy_of(&d, "rustdoc").is_none(), "docs only: no rustdoc");
    }

    #[test]
    fn heavy_commands_are_written_out_as_the_run_service_takes_them() {
        let d = derived(&["crates/a/src/lib.rs"], None);
        let r = Path::new("/lane");
        let line = |name: &str| {
            let c = d.checks.iter().find(|c| c.name == name).expect(name);
            command_line(r, c, &key_for(name, "s1"))
        };
        assert_eq!(
            line("clippy"),
            "/Volumes/HyllaBuild/heavy-bin/heavy run --key cm-clippy-s1 --checkout /lane -- \
             cargo clippy --locked --all-targets --all-features -p a -p b -- -D warnings"
        );
        assert_eq!(
            line("tests"),
            "/Volumes/HyllaBuild/heavy-bin/heavy run --key cm-tests-s1 --checkout /lane -- \
             cargo nextest run --locked --all-features -p a -p b -p xtask \
             -E '(package(=a) | package(=b) | package(=xtask)) & not group(=timing)' --no-fail-fast"
        );
        assert_eq!(
            line("rustdoc"),
            format!(
                "route 2: cargo xtask heavy-run --holder check-mine --wait -- env \
                 'RUSTDOCFLAGS={}' cargo doc --locked -p a -p b --all-features --no-deps",
                ci_job::RUSTDOC_FLAGS
            )
        );
    }

    #[test]
    fn keys_are_unique_within_a_run_and_between_runs() {
        let d = derived(&["xtask/src/gate_map.rs"], None);
        let (one, two) = (salt("head"), salt("head"));
        assert_ne!(one, two, "two invocations share a salt");
        let keys: BTreeSet<String> = d.checks.iter().map(|c| key_for(&c.name, &one)).collect();
        assert_eq!(keys.len(), d.checks.len(), "two checks share a key");
        for k in &keys {
            assert!(k.len() <= 128, "{k}");
            assert!(
                k.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
                "{k} is not a service key"
            );
            assert!(!keys.contains(&k.replace(&one, &two)), "{k}");
        }
    }

    #[test]
    fn the_client_answer_is_read_from_its_end_line() {
        let s = |l: &[&str]| strings(l);
        let cases: Vec<(&str, Option<i32>, Vec<String>, ServiceEnd)> = vec![
            (
                "ok",
                Some(0),
                s(&[
                    "heavy: r9 still running",
                    "heavy: r9 output /runs/r9/output.log",
                    "heavy: r9 ok exit 0",
                ]),
                ServiceEnd::Ended {
                    id: "r9".into(),
                    ok: true,
                    exit: 0,
                    log: "/runs/r9/output.log".into(),
                },
            ),
            (
                "failed, no output line",
                Some(101),
                s(&["heavy: r3 failed exit 101"]),
                ServiceEnd::Ended {
                    id: "r3".into(),
                    ok: false,
                    exit: 101,
                    log: PathBuf::from(RUNS_DIR).join("r3/output.log"),
                },
            ),
            (
                "denied",
                Some(77),
                s(&["heavy: denied: cargo flag \"--no-tests\" is not allowed"]),
                ServiceEnd::Denied(
                    "heavy: denied: cargo flag \"--no-tests\" is not allowed".into(),
                ),
            ),
            (
                "no service",
                Some(69),
                s(&["heavy: no service at /x/sock"]),
                ServiceEnd::Unknown(
                    "the client ended with exit 69 and no end line: heavy: no service at /x/sock"
                        .into(),
                ),
            ),
        ];
        for (what, exit, lines, want) in cases {
            assert_eq!(parse_service(exit, &lines), want, "{what}");
        }
    }

    /// A hand-written edge: it records each call and answers heavy runs in order.
    #[derive(Default)]
    struct Fake {
        ready: bool,
        online: bool,
        answers: Vec<(Option<i32>, Vec<String>)>,
        /// The route 2 runs' answers, in order: the exit code and the output.
        locked_answers: Vec<(i32, String)>,
        failing: Vec<&'static str>,
        /// Programs that are not installed: starting one fails as not found.
        missing: Vec<&'static str>,
        log: Option<String>,
        calls: Vec<String>,
    }

    impl Edge for Fake {
        fn client_ready(&self) -> bool {
            self.ready
        }
        fn heavy(
            &mut self,
            _: &Path,
            key: &str,
            argv: &[String],
        ) -> Result<(Option<i32>, Vec<String>)> {
            self.calls.push(format!("heavy {key} {}", argv.join(" ")));
            Ok(self.answers.remove(0))
        }
        fn locked(
            &mut self,
            root: &Path,
            dirs: &[PathBuf],
            env: &[(String, String)],
            argv: &[String],
        ) -> Result<(i32, String)> {
            let dirs: Vec<String> = dirs.iter().map(|d| d.display().to_string()).collect();
            let env: String = env.iter().map(|(k, v)| format!("{k}={v} ")).collect();
            self.calls.push(format!(
                "locked {} {} {env}{}",
                root.display(),
                dirs.join(","),
                argv.join(" ")
            ));
            Ok(self.locked_answers.remove(0))
        }
        fn light(&mut self, cmd: &Cmd) -> std::io::Result<(bool, String)> {
            self.calls.push(format!("light {}", cmd.args.join(" ")));
            if self.missing.iter().any(|m| cmd.program == Path::new(m)) {
                return Err(std::io::ErrorKind::NotFound.into());
            }
            let failing = self.failing.iter().any(|f| cmd.args.iter().any(|a| a == f));
            Ok((!failing, "lint error here".to_owned()))
        }
        fn task(&mut self, _: &Path, _: fn(&Path) -> Result<()>) -> Result<()> {
            self.calls.push("task".to_owned());
            Ok(())
        }
        fn online(&mut self) -> bool {
            self.online
        }
        fn read(&self, _: &Path) -> Option<String> {
            self.log.clone()
        }
    }

    fn heavy_check(name: &str, argv: &[&str]) -> Check {
        Check {
            name: name.to_owned(),
            how: How::Heavy(strings(argv)),
        }
    }

    fn online_check(name: &str) -> Check {
        Check {
            name: name.to_owned(),
            how: How::Online(Cmd {
                program: "osv-scanner".into(),
                args: strings(&["scan"]),
                cwd: "/lane".into(),
                probe: None,
            }),
        }
    }

    fn two_runs() -> Derived {
        Derived {
            everything: None,
            checks: vec![
                heavy_check("clippy", &["cargo", "clippy", "--locked"]),
                heavy_check("tests", &["cargo", "nextest", "run", "--locked"]),
            ],
            left: vec![("e2e".to_owned(), "no hosted job".to_owned())],
        }
    }

    fn ran(fake: &mut Fake, d: &Derived, fail_fast: bool) -> (i32, String) {
        let mut out = Vec::new();
        let code = execute(fake, Path::new("/lane"), d, "s1", fail_fast, &mut out).expect("ran");
        (code, String::from_utf8(out).expect("utf-8"))
    }

    /// A guard that gives the lines it is handed.
    struct FakeGuard(Option<lane_hold::GuardLine>, Option<lane_hold::GuardLine>);

    impl Guard for FakeGuard {
        fn begin(&mut self) -> Option<lane_hold::GuardLine> {
            self.0.take()
        }
        fn end(&mut self) -> Option<lane_hold::GuardLine> {
            self.1.take()
        }
    }

    fn guard_line(name: &'static str, result: Result<&str, &str>) -> lane_hold::GuardLine {
        lane_hold::GuardLine {
            name,
            secs: 0,
            result: result.map(str::to_owned).map_err(str::to_owned),
        }
    }

    #[test]
    fn a_held_lane_ends_the_run_before_the_plan_with_one_fail_line_and_the_total() {
        // (case, the run service client is there): a held lane says so, whether or not it is.
        for (case, ready) in [("client there", true), ("client missing", false)] {
            let mut fake = Fake {
                ready,
                ..Fake::default()
            };
            let mut guard = FakeGuard(
                Some(guard_line(
                    lane_hold::LOCK_CHECK,
                    Err("another command holds this lane's lock (sync pid 1 since x); still held"),
                )),
                Some(guard_line(lane_hold::HEAD_CHECK, Ok("never asked"))),
            );
            let planned = std::cell::Cell::new(false);
            let d = two_runs();
            let mut out = Vec::new();
            let code = execute_guarded(
                &mut fake,
                &mut guard,
                Path::new("/lane"),
                |_| {
                    planned.set(true);
                    Ok((&d, "s1".to_owned()))
                },
                false,
                &mut out,
            )
            .expect(case);
            assert_eq!(code, 1, "{case}");
            assert_eq!(
                String::from_utf8(out).expect("utf-8"),
                "FAIL lane-lock  0s  another command holds this lane's lock (sync pid 1 since x); \
                 still held\ncheck-mine: no plan was made, so nothing is counted as left to GitHub \
                 below; GitHub's gate makes its own plan\ncheck-mine: 0 passed, 1 failed, 0 skipped \
                 (not checked here), 0 left to GitHub\n",
                "{case}"
            );
            assert!(!planned.get(), "{case}: no plan without the lock");
            assert!(fake.calls.is_empty(), "{case}: no check ran");
        }
    }

    #[test]
    fn a_stop_after_the_lock_line_is_a_fail_line_and_the_total() {
        let none_ran = "check-mine: no check ran, so nothing is counted as left to GitHub below; \
                        GitHub's gate makes its own plan\ncheck-mine: 1 passed, 1 failed, 0 \
                        skipped (not checked here), 0 left to GitHub\n";
        // (case, the client is there, the plan fails, the lines after the lock's)
        let cases = [
            (
                "a missing client",
                false,
                false,
                format!(
                    "planned\nFAIL {CLIENT_CHECK}  0s  the run service client is not at \
                     {HEAVY_CLIENT}; nothing ran\n{none_ran}"
                ),
            ),
            (
                "a plan that fails",
                true,
                true,
                format!(
                    "FAIL {PLAN_CHECK}  0s  --only biome-check: this change has no such check; it \
                     has clippy\n{none_ran}"
                ),
            ),
        ];
        for (case, ready, plan_fails, want) in cases {
            let mut fake = Fake {
                ready,
                ..Fake::default()
            };
            let mut guard = FakeGuard(
                Some(guard_line(lane_hold::LOCK_CHECK, Ok("held"))),
                Some(guard_line(lane_hold::HEAD_CHECK, Ok("never asked"))),
            );
            let d = two_runs();
            let mut out = Vec::new();
            let code = execute_guarded(
                &mut fake,
                &mut guard,
                Path::new("/lane"),
                |out| {
                    if plan_fails {
                        bail!(
                            "check-mine: --only biome-check: this change has no such check; it \
                             has clippy"
                        );
                    }
                    writeln!(out, "planned")?;
                    Ok((&d, "s1".to_owned()))
                },
                false,
                &mut out,
            )
            .expect(case);
            assert_eq!(code, 1, "{case}");
            assert_eq!(
                String::from_utf8(out).expect("utf-8"),
                format!("PASS lane-lock  0s  held\n{want}"),
                "{case}"
            );
            assert!(fake.calls.is_empty(), "{case}: no check ran");
        }
    }

    /// A lint step the first steps already run never becomes a lint check, so `--only` refuses its
    /// name before the lock.
    #[test]
    fn a_lint_step_that_the_first_steps_run_has_no_name() {
        let root = root();
        let first: BTreeSet<String> = ci_job::job_steps(ci_job::FIRST_STEPS, &root)
            .into_iter()
            .map(|(label, _)| label)
            .collect();
        let every = every_name(&root);
        let mut shared = 0;
        for (label, view) in ci_job::job_steps("lint", &root) {
            if matches!(view, StepView::Task(_)) && first.contains(&label) {
                shared += 1;
                let name = format!("lint-{}", slug(&label));
                assert!(!every.contains(&name), "{name}: no check carries it");
            }
        }
        assert!(shared > 0, "lint runs the first steps, so some are shared");
    }

    /// Lint runs the two document checks, and check-mine runs them once, under their own names.
    #[test]
    fn lint_runs_the_doc_checks_and_check_mine_runs_them_once() {
        let root = root();
        let lint: Vec<String> = ci_job::job_steps("lint", &root)
            .into_iter()
            .filter(|(_, view)| matches!(view, StepView::Task(_)))
            .map(|(label, _)| label)
            .collect();
        let every = every_name(&root);
        // (case, the change)
        let cases: [(&str, &[&str]); 3] = [
            ("lint only", &["crates/a/src/lib.rs"]),
            ("a doc only", &["docs/notes.md"]),
            ("lint and a doc", &["crates/a/src/lib.rs", "docs/notes.md"]),
        ];
        for label in [ci_job::DOC_COUNTS, ci_job::DOC_FOUNDATION] {
            assert!(lint.iter().any(|l| l == label), "lint does not run {label}");
            assert!(
                every.contains(label),
                "{label}: check-mine has no check of it"
            );
            let copy = format!("lint-{}", slug(label));
            assert!(
                !every.contains(&copy),
                "{copy}: check-mine runs {label} twice"
            );
            for (case, changed) in cases {
                let d = derived(changed, None);
                let runs = d
                    .checks
                    .iter()
                    .filter(|c| c.name == label || c.name == copy)
                    .count();
                assert_eq!(runs, 1, "{case}: check-mine runs {label} {runs} times");
            }
        }
    }

    #[test]
    fn the_guards_lines_open_and_close_the_run_and_count_in_the_total() {
        // (case, the head line, exit, the head line's text, passed, failed)
        let cases = [
            (
                "head same",
                Ok("a1 at the start and the end"),
                0,
                "PASS head-unmoved  0s  a1 at the start and the end",
                4,
                0,
            ),
            (
                "head moved",
                Err(
                    "the lane's head moved during the check: a1 to b2: the result describes no single commit; run it again",
                ),
                1,
                "FAIL head-unmoved  0s  the lane's head moved during the check: a1 to b2: the result describes no single commit; run it again",
                3,
                1,
            ),
        ];
        for (case, head, exit, head_text, passed, failed) in cases {
            let mut fake = Fake {
                ready: true,
                answers: vec![
                    (Some(0), strings(&["heavy: r1 ok exit 0"])),
                    (Some(0), strings(&["heavy: r2 ok exit 0"])),
                ],
                ..Fake::default()
            };
            let mut guard = FakeGuard(
                Some(guard_line(lane_hold::LOCK_CHECK, Ok("held"))),
                Some(guard_line(lane_hold::HEAD_CHECK, head)),
            );
            let d = two_runs();
            let mut out = Vec::new();
            let code = execute_guarded(
                &mut fake,
                &mut guard,
                Path::new("/lane"),
                |_| Ok((&d, "s1".to_owned())),
                false,
                &mut out,
            )
            .expect("ran");
            assert_eq!(code, exit, "{case}");
            let want = format!(
                "PASS lane-lock  0s  held\nPASS clippy  0s  r1\nPASS tests  0s  r2\n{head_text}\nLEFT \
                 e2e  0s  left to GitHub: e2e: no hosted job\ncheck-mine: {passed} passed, {failed} \
                 failed, 0 skipped (not checked here), 1 left to GitHub\n"
            );
            assert_eq!(String::from_utf8(out).expect("utf-8"), want, "{case}");
        }
    }

    fn failed_then_ok() -> Vec<(Option<i32>, Vec<String>)> {
        vec![
            (
                Some(101),
                strings(&[
                    "heavy: r7 output /runs/r7/output.log",
                    "heavy: r7 failed exit 101",
                ]),
            ),
            (Some(0), strings(&["heavy: r8 ok exit 0"])),
        ]
    }

    #[test]
    fn a_failed_run_names_its_log_and_the_rest_still_run() {
        let mut fake = Fake {
            ready: true,
            answers: failed_then_ok(),
            log: Some("   Compiling a\nerror: unused variable: `x`\n".to_owned()),
            ..Fake::default()
        };
        let (code, out) = ran(&mut fake, &two_runs(), false);
        assert_eq!(code, 1);
        assert_eq!(
            out,
            "FAIL clippy  0s  r7 failed exit 101\n    log: /runs/r7/output.log\n    error: unused \
             variable: `x`\nPASS tests  0s  r8\nLEFT e2e  0s  left to GitHub: e2e: no hosted \
             job\ncheck-mine: 1 passed, 1 failed, 0 skipped (not checked here), 1 left to GitHub\n"
        );
        assert_eq!(
            fake.calls,
            [
                "heavy cm-clippy-s1 cargo clippy --locked",
                "heavy cm-tests-s1 cargo nextest run --locked"
            ]
        );
    }

    #[test]
    fn fail_fast_stops_at_the_first_failure() {
        let mut fake = Fake {
            ready: true,
            answers: failed_then_ok(),
            ..Fake::default()
        };
        let (code, out) = ran(&mut fake, &two_runs(), true);
        assert_eq!(code, 1);
        assert_eq!(fake.calls.len(), 1, "{:?}", fake.calls);
        assert!(
            out.contains("check-mine: --fail-fast: stopped after clippy"),
            "{out}"
        );
    }

    #[test]
    fn a_denied_run_prints_the_services_words_and_tries_no_other_spelling() {
        let words = "heavy: denied: cargo flag \"--no-tests\" is not allowed";
        let mut fake = Fake {
            ready: true,
            answers: vec![
                (Some(77), strings(&[words])),
                (Some(0), strings(&["heavy: r8 ok exit 0"])),
            ],
            ..Fake::default()
        };
        let (code, out) = ran(&mut fake, &two_runs(), false);
        assert_eq!(code, 1);
        assert!(
            out.starts_with(&format!(
                "FAIL clippy  0s  refused: run it by route 2\n    {words}\nPASS tests"
            )),
            "{out}"
        );
        assert_eq!(fake.calls.len(), 2, "one call per check: {:?}", fake.calls);
    }

    /// The rustdoc check of a change to the leaf crate `a`.
    fn rustdoc_only() -> Derived {
        let d = derived(&["crates/a/src/lib.rs"], None);
        let rustdoc = d
            .checks
            .into_iter()
            .find(|c| c.name == "rustdoc")
            .expect("a leaf crate gets rustdoc");
        Derived {
            everything: None,
            checks: vec![rustdoc],
            left: Vec::new(),
        }
    }

    /// A checkout whose `.hylla/heavy-run.toml` names the checkout itself as the lock root, or
    /// that has none.
    fn checkout(with_lock_root: bool) -> tempfile::TempDir {
        let d = tempfile::tempdir().expect("a temporary checkout");
        if with_lock_root {
            let root = d.path().display().to_string();
            std::fs::create_dir(d.path().join(".hylla")).expect(".hylla");
            std::fs::write(
                d.path().join(heavy_run::ROOT_FILE),
                format!("lock_root = {root:?}\n"),
            )
            .expect("heavy-run.toml");
        }
        d
    }

    fn ran_in(fake: &mut Fake, d: &Derived, root: &Path) -> (i32, String) {
        let mut out = Vec::new();
        let code = execute(fake, root, d, "s1", false, &mut out).expect("ran");
        (code, String::from_utf8(out).expect("utf-8"))
    }

    const RUSTDOC_A_B: &str = "cargo doc --locked -p a -p b --all-features --no-deps";

    #[test]
    fn rustdoc_goes_by_route_2_with_lints_flags_and_clippy_and_tests_by_the_service() {
        let d = derived(&["crates/a/src/lib.rs"], None);
        let how = |name: &str| {
            &d.checks
                .iter()
                .find(|c| c.name == name)
                .unwrap_or_else(|| panic!("no {name}"))
                .how
        };
        match how("rustdoc") {
            How::Locked(argv, env) => {
                assert_eq!(argv.join(" "), RUSTDOC_A_B);
                assert_eq!(
                    env,
                    &[("RUSTDOCFLAGS".to_owned(), ci_job::RUSTDOC_FLAGS.to_owned())]
                );
            }
            _ => panic!("rustdoc is not a route 2 check"),
        }
        for name in ["clippy", "tests"] {
            assert!(
                matches!(how(name), How::Heavy(_)),
                "{name} goes through the run service"
            );
        }
        let names: Vec<&str> = d.checks.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names[names.len() - 2..], ["tests", "rustdoc"], "{names:?}");
    }

    #[test]
    fn a_route_2_run_ends_as_its_line_says() {
        let flags = ci_job::RUSTDOC_FLAGS;
        // (what, a heavy-run.toml, the run's exit code and output, the head of the output)
        let cases: [(&str, bool, (i32, &str), &str); 4] = [
            (
                "a clean doc run",
                true,
                (0, "Documenting a"),
                "PASS rustdoc  0s  route 2, under the old two locks\n",
            ),
            (
                "a doc run that fails",
                true,
                (
                    101,
                    "Documenting a\nerror: unresolved link to `Nope`\nerror: could not document `a`",
                ),
                "FAIL rustdoc  0s  route 2: exit 101\n    Documenting a\n    error: unresolved \
                 link to `Nope`\n    error: could not document `a`\n",
            ),
            (
                "a wait for a slot that gave up",
                true,
                (heavy_run::STUCK, ""),
                "FAIL rustdoc  0s  route 2: the wait for a lock slot gave up (exit 69); the \
                 heavy-run lines above name each way out\n",
            ),
            (
                "no heavy-run.toml",
                false,
                (0, ""),
                "FAIL rustdoc  0s  route 2: heavy-run refuses and runs nothing: ",
            ),
        ];
        for (what, with_lock_root, answer, head) in cases {
            let lane = checkout(with_lock_root);
            let mut fake = Fake {
                ready: true,
                locked_answers: vec![(answer.0, answer.1.to_owned())],
                ..Fake::default()
            };
            let (code, out) = ran_in(&mut fake, &rustdoc_only(), lane.path());
            assert_eq!(
                code,
                i32::from(answer.0 != 0 || !with_lock_root),
                "{what}: {out}"
            );
            assert!(out.starts_with(head), "{what}: {out}");
            if with_lock_root {
                let slots = heavy_run::LOCK_DIRS
                    .map(|n| lane.path().join(n).display().to_string())
                    .join(",");
                assert_eq!(
                    fake.calls,
                    [format!(
                        "locked {} {slots} RUSTDOCFLAGS={flags} {RUSTDOC_A_B}",
                        lane.path().display()
                    )],
                    "{what}"
                );
            } else {
                assert!(
                    out.contains(".hylla/heavy-run.toml is missing"),
                    "{what}: {out}"
                );
                assert!(
                    fake.calls.is_empty(),
                    "{what}: nothing ran: {:?}",
                    fake.calls
                );
            }
        }
    }

    #[test]
    fn failed_stand_ins_skip_dependent_tests() {
        let lane = checkout(true);
        let mut plan = derived(&["xtask/src/gate_map.rs"], None);
        keep_only(&mut plan, &strings(&["tests"])).expect("tests selected");
        let mut fake = Fake {
            ready: true,
            locked_answers: vec![(1, "build failed".to_owned())],
            ..Fake::default()
        };
        let (code, out) = ran_in(&mut fake, &plan, lane.path());
        assert_eq!(code, 1, "{out}");
        assert!(out.contains("FAIL stand-ins"), "{out}");
        assert!(out.contains("SKIP tests"), "{out}");
        assert!(
            out.contains("check-mine: 0 passed, 1 failed, 1 skipped"),
            "{out}"
        );
    }

    #[test]
    fn clippy_and_tests_go_to_the_service_and_rustdoc_to_the_locks_after_them() {
        let lane = checkout(true);
        let d = derived(&["crates/a/src/lib.rs"], None);
        let mut fake = Fake {
            ready: true,
            answers: vec![
                (Some(0), strings(&["heavy: r1 ok exit 0"])),
                (Some(0), strings(&["heavy: r2 ok exit 0"])),
            ],
            locked_answers: vec![(0, String::new()); 2],
            ..Fake::default()
        };
        let (code, out) = ran_in(&mut fake, &d, lane.path());
        assert_eq!(code, 0, "{out}");
        let heavy: Vec<&str> = fake
            .calls
            .iter()
            .filter(|c| !c.starts_with("light") && *c != "task")
            .map(|c| c.split_whitespace().take(2).collect::<Vec<_>>())
            .map(|w| match w[0] {
                "heavy" => w[1],
                _ => w[0],
            })
            .collect();
        assert_eq!(
            heavy,
            ["cm-clippy-s1", "locked", "cm-tests-s1", "locked"],
            "{:?}",
            fake.calls
        );
        assert!(
            out.contains("PASS rustdoc  0s  route 2, under the old two locks\n"),
            "{out}"
        );
    }

    #[test]
    fn edge_conditions_end_as_skips_or_refusals() {
        // No client: nothing runs at all.
        let mut fake = Fake::default();
        let mut out = Vec::new();
        let code = execute(
            &mut fake,
            Path::new("/lane"),
            &two_runs(),
            "s1",
            false,
            &mut out,
        )
        .expect("a FAIL line");
        assert_eq!(code, 1);
        let out = String::from_utf8(out).expect("utf-8");
        assert!(
            out.contains("is not at /Volumes/HyllaBuild/heavy-bin/heavy"),
            "{out}"
        );
        assert!(fake.calls.is_empty());
        // Offline: a network check is a skip, and the run still passes.
        let offline = Derived {
            everything: None,
            checks: vec![online_check("deps-osv")],
            left: Vec::new(),
        };
        let mut fake = Fake::default();
        let (code, out) = ran(&mut fake, &offline, false);
        assert_eq!(code, 0, "{out}");
        assert!(out.starts_with("SKIP deps-osv  0s  offline: "), "{out}");
        assert!(
            out.ends_with(
                "check-mine: 0 passed, 0 failed, 1 skipped (not checked here), 0 left to GitHub\n"
            ),
            "{out}"
        );
        assert!(fake.calls.is_empty());
        // A light command that fails shows the end of its output.
        let mut fake = Fake {
            online: true,
            failing: vec!["scan"],
            ..Fake::default()
        };
        let (code, out) = ran(&mut fake, &offline, false);
        assert_eq!(code, 1);
        assert_eq!(
            out,
            "FAIL deps-osv  0s  here\n    lint error here\ncheck-mine: 0 passed, 1 failed, 0 skipped (not \
             checked here), 0 left to GitHub\n"
        );
    }

    #[test]
    fn a_failed_log_gives_its_first_failing_lines() {
        let log = "   Compiling x\nerror[E0425]: cannot find value\n        FAIL [   0.1s] xtask tests::a\nthread 'a' panicked at src/a.rs:1:1\nok\n";
        assert_eq!(
            failing_lines(log),
            strings(&[
                "error[E0425]: cannot find value",
                "        FAIL [   0.1s] xtask tests::a",
                "thread 'a' panicked at src/a.rs:1:1"
            ])
        );
    }

    #[test]
    fn a_cfg_that_only_linux_compiles_is_found() {
        let cases = [
            (
                "a linux item",
                "#[cfg(target_os = \"linux\")]\nfn f() {}\n",
                true,
            ),
            (
                "not macOS",
                "#[cfg(not(target_os = \"macos\"))]\nmod other;\n",
                true,
            ),
            (
                "not Apple, split over lines",
                "#[cfg(all(\n    unix,\n    not(target_vendor = \"apple\")\n))]\nfn f() {}\n",
                true,
            ),
            (
                "a cfg_attr",
                "#[cfg_attr(target_os = \"linux\", path = \"l.rs\")]\n",
                true,
            ),
            ("a cfg! call", "if cfg!(target_os = \"linux\") {}\n", true),
            (
                "a manifest's target table",
                "[target.'cfg(target_os = \"linux\")'.dependencies]\nx = \"1\"\n",
                true,
            ),
            (
                "a macOS item",
                "#[cfg(target_os = \"macos\")]\nfn f() {}\n",
                false,
            ),
            ("no cfg", "fn f() {}\n", false),
            (
                "the words outside any cfg",
                "let g = r#\"target_os=\"linux\"\"#;\nconst O: [&str; 1] = [\"cfg(\"];\n",
                false,
            ),
        ];
        for (what, text, want) in cases {
            assert_eq!(linux_only(text), want, "{what}");
        }
        // This file names the words only outside a cfg, so a change to it is no linux-only code.
        let own = std::fs::read_to_string(root().join("xtask/src/check_mine.rs")).expect("read");
        assert!(!linux_only(&own));
    }

    #[test]
    fn a_missing_local_tool_skips_says_how_to_get_it_and_is_not_green() {
        let shear = Check {
            name: "unused-deps-workspace".to_owned(),
            how: How::Light(Cmd {
                program: "cargo".into(),
                args: strings(&["shear", "--locked"]),
                cwd: "/lane".into(),
                probe: Some(strings(&["shear", "--version"])),
            }),
        };
        let tsc = Check {
            name: "typecheck-tsconfig".to_owned(),
            how: How::Light(Cmd {
                program: "/lane/app/node_modules/.bin/tsc".into(),
                args: strings(&["--noEmit"]),
                cwd: "/lane/app".into(),
                probe: None,
            }),
        };
        let cases: [(&str, Check, Fake, &str, &str); 2] = [
            (
                "the version probe fails",
                shear,
                Fake {
                    failing: vec!["--version"],
                    ..Fake::default()
                },
                "SKIP unused-deps-workspace  0s  `cargo shear --version` fails: the tool is not \
                 installed here\n",
                "cargo install --locked cargo-shear --version =1.14.1",
            ),
            (
                "the program is not found",
                tsc,
                Fake {
                    missing: vec!["/lane/app/node_modules/.bin/tsc"],
                    ..Fake::default()
                },
                "SKIP typecheck-tsconfig  0s  /lane/app/node_modules/.bin/tsc is not installed \
                 here\n",
                "cd app && pnpm install --frozen-lockfile",
            ),
        ];
        for (what, check, mut fake, skip, get) in cases {
            let name = check.name.clone();
            let d = Derived {
                everything: None,
                checks: vec![check],
                left: Vec::new(),
            };
            let (code, out) = ran(&mut fake, &d, false);
            assert_eq!(code, 1, "{what}: {out}");
            assert!(out.starts_with(skip), "{what}: {out}");
            let not_green = format!(
                "check-mine: NOT GREEN: {name} checked nothing, its tool is missing here: "
            );
            let line = out
                .lines()
                .find(|l| l.starts_with(&not_green))
                .unwrap_or_default();
            assert!(line.contains(get), "{what}: {out}");
            assert!(
                out.ends_with(
                    "check-mine: 0 passed, 0 failed, 1 skipped (not checked here), 0 left to \
                     GitHub\n"
                ),
                "{what}: {out}"
            );
        }
    }

    #[test]
    fn a_selection_with_no_tests_passes_as_github_would() {
        let no_tests = "error: no tests to run\n(hint: use `--no-tests` to customize)\n";
        /// What, the run's words, its exit code, its log, the line it prints.
        type NoTestsCase = (
            &'static str,
            &'static [&'static str],
            i32,
            Option<&'static str>,
            &'static str,
        );
        let cases: [NoTestsCase; 4] = [
            (
                "nextest found no test",
                &["cargo", "nextest", "run", "--locked"],
                4,
                Some(no_tests),
                "PASS tests  0s  r5: no tests in the reached crates\n",
            ),
            (
                "another tool's exit 4",
                &["cargo", "clippy", "--locked"],
                4,
                Some(no_tests),
                "FAIL tests  0s  r5 failed exit 4\n",
            ),
            (
                "exit 4 with other words",
                &["cargo", "nextest", "run", "--locked"],
                4,
                Some("error: something else\n"),
                "FAIL tests  0s  r5 failed exit 4\n",
            ),
            (
                "the log cannot be read",
                &["cargo", "nextest", "run", "--locked"],
                4,
                None,
                "FAIL tests  0s  r5 failed exit 4\n",
            ),
        ];
        for (what, argv, exit, log, want) in cases {
            let mut fake = Fake {
                ready: true,
                answers: vec![(Some(1), vec![format!("heavy: r5 failed exit {exit}")])],
                log: log.map(str::to_owned),
                ..Fake::default()
            };
            let d = Derived {
                everything: None,
                checks: vec![heavy_check("tests", argv)],
                left: Vec::new(),
            };
            let (code, out) = ran(&mut fake, &d, false);
            assert!(out.starts_with(want), "{what}: {out}");
            assert_eq!(code, i32::from(want.starts_with("FAIL")), "{what}: {out}");
        }
    }

    #[test]
    fn the_command_line_is_read_or_refused_with_its_reason() {
        let ok = |base: &str, list: bool, fail_fast: bool, only: &[&str]| Opts {
            base: base.to_owned(),
            list,
            fail_fast,
            only: strings(only),
        };
        let cases: Vec<(&str, &[&str], Result<Opts, &str>)> = vec![
            ("nothing", &[], Ok(ok(DEFAULT_BASE, false, false, &[]))),
            (
                "--list",
                &["--list"],
                Ok(ok(DEFAULT_BASE, true, false, &[])),
            ),
            (
                "--only one",
                &["--only", "clippy"],
                Ok(ok(DEFAULT_BASE, false, false, &["clippy"])),
            ),
            (
                "--only several, by commas and again",
                &[
                    "--only",
                    "clippy,tests",
                    "--only",
                    "licences",
                    "--fail-fast",
                ],
                Ok(ok(
                    DEFAULT_BASE,
                    false,
                    true,
                    &["clippy", "tests", "licences"],
                )),
            ),
            (
                "--base",
                &["--base", "main"],
                Ok(ok("main", false, false, &[])),
            ),
            (
                "--base with nothing",
                &["--base"],
                Err("--base needs a revision"),
            ),
            (
                "--only with nothing",
                &["--only"],
                Err("--only needs a check name"),
            ),
            (
                "an unknown flag",
                &["--fast"],
                Err("unexpected argument '--fast'"),
            ),
        ];
        for (what, args, want) in cases {
            match (parse(&strings(args)), want) {
                (Ok(got), Ok(want)) => assert_eq!(got, want, "{what}"),
                (Err(e), Err(want)) => assert!(e.to_string().contains(want), "{what}: {e}"),
                (got, want) => panic!("{what}: {got:?}, want {want:?}"),
            }
        }
        assert!(
            parse(&strings(&["--fast"]))
                .expect_err("unknown")
                .to_string()
                .ends_with(USAGE)
        );
    }

    #[test]
    fn run_refuses_before_any_check_when_it_cannot_plan_or_select() {
        let root = root();
        let err = run(
            &root,
            &strings(&["--base", "refs/heads/check-mine-no-such-rev"]),
        )
        .expect_err("no merge-base");
        assert!(
            err.to_string().contains(
                "no merge-base between HEAD and refs/heads/check-mine-no-such-rev: fetch it"
            ),
            "{err}"
        );
        assert!(err.to_string().ends_with("nothing ran"), "{err}");
        let err = run(
            &root,
            &strings(&["--base", "HEAD", "--list", "--only", "no-such-check"]),
        )
        .expect_err("unknown check");
        let words = err.to_string();
        assert!(
            words.contains("--only no-such-check: no check has that name; the names are "),
            "{words}"
        );
        assert!(words.contains("fmt-workspace"), "{words}");
        // A name some change has, that this one lacks, is refused from the plan.
        let err = run(
            &root,
            &strings(&["--base", "HEAD", "--list", "--only", "vitest-mobile"]),
        )
        .expect_err("not this change's check");
        let words = err.to_string();
        assert!(
            words.contains("--only vitest-mobile: this change has no such check; it has "),
            "{words}"
        );
        assert_eq!(
            run(&root, &strings(&["--base", "HEAD", "--list"])).expect("lists"),
            0
        );
    }

    /// A typo or a missing merge-base is refused at once in a lane whose lock another holds: the
    /// refusal never waits for the lock.
    #[test]
    fn a_bad_argument_is_refused_before_the_lanes_lock_is_waited_for() {
        let tmp = tempfile::tempdir().expect("tmp");
        let root = tmp.path();
        let ok = Command::new("git")
            .args(["init", "-q"])
            .current_dir(root)
            .status()
            .expect("git runs")
            .success();
        assert!(ok, "git init");
        let lock = root.join(".git").join(lane_hold::LOCK_FILE);
        use lane_hold::Lock as _;
        let _held = lane_hold::FileLock(lock.clone())
            .try_hold("sync pid 1 since x\n")
            .expect("io")
            .expect("free");
        // (case, the arguments, the refusal's words)
        let cases = [
            (
                "a typo in --only",
                vec!["--only", "clipy"],
                "--only clipy: no check has that name",
            ),
            (
                "no merge-base",
                vec!["--base", "refs/heads/check-mine-no-such-rev"],
                "no merge-base between HEAD and refs/heads/check-mine-no-such-rev",
            ),
        ];
        for (case, args, words) in cases {
            let err = run(root, &strings(&args)).expect_err(case);
            assert!(err.to_string().contains(words), "{case}: {err}");
            assert_eq!(
                std::fs::read_to_string(&lock).expect("the lock file"),
                "sync pid 1 since x\n",
                "{case}: the holder's line is untouched"
            );
        }
    }

    #[test]
    fn a_related_file_outside_every_folder_is_left_whole() {
        let d = derived_with(&pkgs(), &["app/src/main.tsx"], None, &[], |p| {
            p.app = Vitest::Related(
                ["app/src/main.tsx", "app/vite.config.ts", "docs/x.ts"]
                    .iter()
                    .map(|s| (*s).to_owned())
                    .collect(),
            );
        });
        assert_eq!(
            heavy_of(&d, "vitest-app"),
            Some(strings(&["vitest", "app", "run", "src/"]).as_slice())
        );
        let why: Vec<&str> = d
            .left
            .iter()
            .filter(|(j, _)| j == "frontend-unit")
            .map(|(_, w)| w.as_str())
            .collect();
        assert!(
            why.iter().any(|w| w.starts_with("app: ")
                && w.ends_with(", and every test of app/vite.config.ts docs/x.ts")),
            "{why:?}"
        );
        let mut files = BTreeSet::new();
        files.insert("app/top.ts".to_owned());
        assert_eq!(
            vitest_folders("app", &files),
            (Vec::new(), strings(&["app/top.ts"]))
        );
    }

    /// A named test file runs alone, not its folder; one inside a folder that runs adds nothing.
    #[test]
    fn a_named_test_file_runs_alone_and_another_file_runs_its_folder() {
        let files: BTreeSet<String> = [
            "app/src/a/x.tsx",
            "app/src/a/y.test.ts",
            "app/src/b/walker.test.ts",
            "app/src/b/c/z.test-support.ts",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        assert_eq!(
            vitest_folders("app", &files),
            (
                strings(&["src/a/", "src/b/c/", "src/b/walker.test.ts"]),
                Vec::new()
            )
        );
        let d = derived(&["app/src/features/kanban/BoardColumns.tsx"], None);
        let run = heavy_of(&d, "vitest-app").expect("a vitest-app run");
        assert!(run.contains(&"src/features/kanban/".to_owned()), "{run:?}");
        assert!(
            run.contains(&"src/styles/hardPx.test.ts".to_owned()),
            "{run:?}"
        );
        assert!(!run.contains(&"src/styles/".to_owned()), "{run:?}");
    }

    #[test]
    fn the_whole_gate_says_what_it_left_and_runs_no_foundation_tests() {
        let mut with_foundation = pkgs();
        with_foundation
            .0
            .push(pkg(FOUNDATION, "crates/hylla-foundation/", &[]));
        /// What, the changed paths, the packages tested here, the start of lint's and test's LEFT.
        type WholeCase = (
            &'static str,
            &'static [&'static str],
            Option<&'static [&'static str]>,
            &'static str,
            &'static str,
        );
        let cases: [WholeCase; 2] = [
            (
                "no package owns the change",
                &["rust-toolchain.toml"],
                None,
                "clippy of every workspace package",
                "the tests of every workspace package",
            ),
            (
                "the foundation and xtask changed",
                &[
                    "xtask/src/gate_map.rs",
                    "crates/hylla-foundation/src/lib.rs",
                ],
                Some(&["xtask"]),
                "clippy of every other workspace package",
                "the tests of every other workspace package",
            ),
        ];
        for (what, changed, tests, lint, test) in cases {
            let d = derived_with(&with_foundation, changed, None, &[], |_| {});
            assert!(d.everything.is_some(), "{what}");
            let left = |job: &str| {
                d.left
                    .iter()
                    .find(|(j, _)| j == job)
                    .map(|(_, w)| w.clone())
                    .unwrap_or_default()
            };
            assert!(left("lint").starts_with(lint), "{what}: {}", left("lint"));
            assert!(left("test").starts_with(test), "{what}: {}", left("test"));
            let names: Option<Vec<String>> = heavy_of(&d, "tests").map(|argv| {
                argv.windows(2)
                    .filter(|w| w[0] == "-p")
                    .map(|w| w[1].clone())
                    .collect()
            });
            assert_eq!(names, tests.map(strings), "{what}");
        }
    }
}
