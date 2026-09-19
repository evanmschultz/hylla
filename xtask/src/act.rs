//! Linux CI jobs run locally in act (nektos/act), for changes a macOS run cannot vouch for.
//!
//! A macOS host runs the Linux jobs' checks natively, which covers portable code but not a
//! workflow edit, a composite action, or a `target_os = "linux"` arm. Those need the job itself,
//! in a Linux container. When act or Docker is absent the run STOPS: skipping would report a
//! macOS pass for a change only Linux can judge.

use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Result, bail};

use crate::ci_job::{CI_WORKFLOW, Host, JOBS, Job};

/// Hosted runners are x86_64; on Apple silicon act would otherwise pick an arm64 image and test a
/// different architecture than CI.
pub const CONTAINER_ARCH: &str = "linux/amd64";
/// act's default `ubuntu-latest` image is a bare Node image without sudo or the runner toolset
/// the workflows' setup steps assume; naming this one also skips act's interactive first-run
/// image prompt, which would hang a hook.
pub const UBUNTU_IMAGE: &str = "ubuntu-latest=catthehacker/ubuntu:act-latest";
pub const INSTALL_HINT: &str = "either `brew install act` (standalone; other hosts: \
     https://nektos.github.io/act/installation/) or `gh extension install nektos/gh-act` \
     (GitHub CLI extension), plus a running Docker daemon";

/// Which act binary runs the jobs. Both take the same arguments; the extension only prefixes
/// them with `act`, so a host with either is equally able to judge a Linux change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Runner {
    Standalone,
    GhExtension,
}

impl Runner {
    /// Program plus the argv prefix that precedes act's own arguments.
    pub fn program(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Runner::Standalone => ("act", &[]),
            Runner::GhExtension => ("gh", &["act"]),
        }
    }

    pub fn command(self, args: &[String]) -> Command {
        let (prog, prefix) = self.program();
        let mut c = Command::new(prog);
        c.args(prefix).args(args);
        c
    }

    pub fn label(self) -> &'static str {
        match self {
            Runner::Standalone => "act",
            Runner::GhExtension => "gh act",
        }
    }
}

/// Standalone first: it is what the docs and hosted-runner parity notes name, and it needs no
/// GitHub CLI to be present.
pub fn select_runner(standalone: bool, gh_extension: bool) -> Option<Runner> {
    if standalone {
        Some(Runner::Standalone)
    } else if gh_extension {
        Some(Runner::GhExtension)
    } else {
        None
    }
}

/// The per-push jobs that run on a Linux hosted runner.
pub fn linux_jobs() -> Vec<&'static Job> {
    JOBS.iter()
        .filter(|j| j.per_push && j.workflow == CI_WORKFLOW && j.host == Host::Any)
        .collect()
}

/// Why `files` need the Linux jobs in act; empty when they do not. `read` returns a changed
/// file's content, `None` for a deleted or unreadable one (its path still counts).
pub fn reasons(files: &[String], read: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let mut out = Vec::new();
    for f in files {
        if f.starts_with(".github/") {
            out.push(format!(
                "{f}: a workflow or action — only a runner executes it"
            ));
        } else if f.split('/').any(|c| c == "linux") {
            out.push(format!("{f}: under a `linux` directory"));
        } else if read(f).is_some_and(|c| c.contains("target_os = \"linux\"")) {
            out.push(format!("{f}: carries a `target_os = \"linux\"` arm"));
        }
    }
    out
}

/// What is missing for an act run, as one message naming each gap. Pure so the refusal is
/// testable on a host that has both.
pub fn preflight_verdict(runner: Option<Runner>, docker_daemon: bool) -> Result<Runner> {
    let mut missing = Vec::new();
    if runner.is_none() {
        missing.push("neither `act` on PATH nor the `gh act` extension answers `--version`");
    }
    if !docker_daemon {
        missing.push("no Docker daemon answers `docker info`");
    }
    match runner {
        Some(r) if missing.is_empty() => Ok(r),
        _ => bail!(
            "STOP: these changes need the Linux CI jobs run in act, and {}. Nothing was skipped \
             silently; nothing passed. Install: {INSTALL_HINT}. Or push with --no-verify and let \
             hosted CI judge it.",
            missing.join(" and ")
        ),
    }
}

pub(crate) fn answers(prog: &str, args: &[&str]) -> bool {
    Command::new(prog)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

pub fn preflight() -> Result<Runner> {
    let standalone = answers("act", &["--version"]);
    let gh_extension = !standalone && answers("gh", &["act", "--version"]);
    preflight_verdict(
        select_runner(standalone, gh_extension),
        answers("docker", &["info"]),
    )
}

pub fn act_args(job: &str) -> Vec<String> {
    [
        "push",
        "-j",
        job,
        "-W",
        CI_WORKFLOW,
        "--container-architecture",
        CONTAINER_ARCH,
        "-P",
        UBUNTU_IMAGE,
    ]
    .map(str::to_owned)
    .to_vec()
}

/// Runs each job in act, continuing past a failure so one run reports every red.
pub fn run_jobs(root: &Path, runner: Runner, jobs: &[&Job]) -> Result<()> {
    let mut failed = Vec::new();
    for j in jobs {
        let args = act_args(j.name);
        println!("\n\x1b[1m■ {} {}\x1b[0m", runner.label(), args.join(" "));
        let ok = runner
            .command(&args)
            .current_dir(root)
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            failed.push(j.name);
        }
    }
    println!("\nact summary:");
    for j in jobs {
        let verdict = if failed.contains(&j.name) {
            "FAIL"
        } else {
            "PASS"
        };
        println!("  {verdict:<6}{} (Linux, act)", j.name);
    }
    if failed.is_empty() {
        println!("ACT_RESULT: PASS");
        Ok(())
    } else {
        println!("ACT_RESULT: FAIL ({} failed)", failed.len());
        bail!("act: {} failed", failed.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(f: &[&str]) -> Vec<String> {
        f.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_linux_jobs_are_lint_frontend_static_and_test() {
        let names: Vec<_> = linux_jobs().iter().map(|j| j.name).collect();
        assert_eq!(names, ["lint", "frontend-static", "test"]);
        assert!(crate::ci_job::job("tauri-suites").is_some_and(|j| j.host == Host::MacOs));
    }

    #[test]
    fn workflow_and_action_changes_need_act() {
        let r = reasons(
            &files(&[
                ".github/workflows/ci.yml",
                ".github/actions/language-servers/action.yml",
            ]),
            |_| None,
        );
        assert_eq!(r.len(), 2, "{r:?}");
    }

    #[test]
    fn a_linux_directory_needs_act() {
        let r = reasons(&files(&["crates/x/src/linux/mod.rs", "linux/a"]), |_| None);
        assert_eq!(r.len(), 2, "{r:?}");
        assert!(reasons(&files(&["crates/linuxish/a.rs"]), |_| None).is_empty());
    }

    #[test]
    fn a_linux_cfg_arm_needs_act_and_other_content_does_not() {
        let src = |f: &str| {
            Some(match f {
                "a.rs" => "#[cfg(target_os = \"linux\")]\nfn f() {}".to_owned(),
                _ => "#[cfg(unix)]\nfn g() {}".to_owned(),
            })
        };
        assert_eq!(reasons(&files(&["a.rs"]), src).len(), 1);
        assert!(reasons(&files(&["b.rs"]), src).is_empty());
    }

    #[test]
    fn portable_changes_do_not_need_act() {
        assert!(
            reasons(
                &files(&["docs/HANDOFF.md", "crates/hylla-model/src/lib.rs"]),
                |_| Some("fn x() {}".to_owned())
            )
            .is_empty()
        );
    }

    #[test]
    fn a_missing_act_or_docker_stops_and_names_each_gap() {
        let some = Some(Runner::Standalone);
        assert_eq!(preflight_verdict(some, true).unwrap(), Runner::Standalone);
        let no_act = "neither `act` on PATH nor the `gh act` extension";
        for (runner, docker, want) in [
            (None, true, vec![no_act]),
            (some, false, vec!["no Docker daemon"]),
            (None, false, vec![no_act, "no Docker daemon"]),
        ] {
            let e = format!("{:#}", preflight_verdict(runner, docker).unwrap_err());
            assert!(e.starts_with("STOP"), "{e}");
            assert!(e.contains("brew install act"), "{e}");
            assert!(e.contains("gh extension install nektos/gh-act"), "{e}");
            for w in want {
                assert!(e.contains(w), "{e}");
            }
        }
    }

    #[test]
    fn a_standalone_act_wins_over_the_gh_extension() {
        assert_eq!(select_runner(true, true), Some(Runner::Standalone));
        assert_eq!(select_runner(true, false), Some(Runner::Standalone));
    }

    #[test]
    fn only_the_gh_extension_selects_gh_act() {
        let r = select_runner(false, true);
        assert_eq!(r, Some(Runner::GhExtension));
        assert_eq!(preflight_verdict(r, true).unwrap(), Runner::GhExtension);
    }

    #[test]
    fn neither_act_nor_the_extension_stops_naming_both_installs() {
        let r = select_runner(false, false);
        assert_eq!(r, None);
        let e = format!("{:#}", preflight_verdict(r, true).unwrap_err());
        assert!(e.starts_with("STOP"), "{e}");
        assert!(e.contains("brew install act"), "{e}");
        assert!(e.contains("gh extension install nektos/gh-act"), "{e}");
    }

    #[test]
    fn both_runners_pass_act_the_identical_arguments() {
        let args = act_args("lint");
        let argv = |r: Runner| {
            let c = r.command(&args);
            let a: Vec<String> = c
                .get_args()
                .map(|s| s.to_string_lossy().into_owned())
                .collect();
            (c.get_program().to_string_lossy().into_owned(), a)
        };
        let (p, a) = argv(Runner::Standalone);
        assert_eq!((p.as_str(), &a), ("act", &args));
        let (p, a) = argv(Runner::GhExtension);
        assert_eq!(p, "gh");
        assert_eq!(a[0], "act");
        assert_eq!(&a[1..], &args[..]);
    }

    #[test]
    fn act_runs_the_named_job_as_an_amd64_ubuntu_container() {
        let a = act_args("lint");
        let at = |flag: &str| a[a.iter().position(|x| x == flag).unwrap() + 1].clone();
        assert_eq!(at("-j"), "lint");
        assert_eq!(at("-W"), CI_WORKFLOW);
        assert_eq!(at("--container-architecture"), "linux/amd64");
        assert!(at("-P").starts_with("ubuntu-latest="));
    }
}
