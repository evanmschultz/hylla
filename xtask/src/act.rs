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
pub const INSTALL_HINT: &str = "brew install act (macOS; other hosts: \
     https://nektos.github.io/act/installation/), plus a running Docker daemon";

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
pub fn preflight_verdict(act_on_path: bool, docker_daemon: bool) -> Result<()> {
    let mut missing = Vec::new();
    if !act_on_path {
        missing.push("`act` is not on PATH");
    }
    if !docker_daemon {
        missing.push("no Docker daemon answers `docker info`");
    }
    if missing.is_empty() {
        return Ok(());
    }
    bail!(
        "STOP: these changes need the Linux CI jobs run in act, and {}. Nothing was skipped \
         silently; nothing passed. Install: {INSTALL_HINT}. Or push with --no-verify and let \
         hosted CI judge it.",
        missing.join(" and ")
    )
}

pub fn preflight() -> Result<()> {
    let act = Command::new("act")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    let docker = Command::new("docker")
        .arg("info")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    preflight_verdict(act, docker)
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
pub fn run_jobs(root: &Path, jobs: &[&Job]) -> Result<()> {
    let mut failed = Vec::new();
    for j in jobs {
        let args = act_args(j.name);
        println!("\n\x1b[1m■ act {}\x1b[0m", args.join(" "));
        let ok = Command::new("act")
            .args(&args)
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
        assert!(preflight_verdict(true, true).is_ok());
        for (act, docker, want) in [
            (false, true, vec!["`act` is not on PATH"]),
            (true, false, vec!["no Docker daemon"]),
            (
                false,
                false,
                vec!["`act` is not on PATH", "no Docker daemon"],
            ),
        ] {
            let e = format!("{:#}", preflight_verdict(act, docker).unwrap_err());
            assert!(e.starts_with("STOP"), "{e}");
            assert!(e.contains("brew install act"), "{e}");
            for w in want {
                assert!(e.contains(w), "{e}");
            }
        }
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
