//! `cargo xtask gate-proof [--docs-only | --install-script | --tooling] <commit>`,
//! `cargo xtask gate-proof --hosted <host/owner/name> <commit>`: whether one commit may land on main,
//! and `cargo xtask gate-proof --classify <commit>`: which of those proofs it needs.
//!
//! The lane tool's `lane land` runs this from the main checkout, so a branch never judges its
//! own proof with its own xtask. The stamps folder and `origin/main` live in git's common folder,
//! so the commit id is all it needs.
//!
//! It prints one line on stdout and nothing else there:
//! - `gate-proof: landable <H> receipt <path> base <B>`, exit 0;
//! - `gate-proof: missing <H>: <reason>`, exit 1;
//! - with `--docs-only`: `gate-proof: docs-only <H> <n> path(s)`, exit 0, or
//!   `gate-proof: not-docs-only <H>: <reason>`, exit 1;
//! - with `--install-script`: `gate-proof: install-script <H> <n> path(s)`, exit 0, or
//!   `gate-proof: not-install-script <H>: <reason>`, exit 1;
//! - with `--tooling`: `gate-proof: tooling <H> <n> path(s)`, exit 0, or
//!   `gate-proof: not-tooling <H>: <reason>`, exit 1;
//! - with `--hosted`: `gate-proof: hosted <H> run <url>`, exit 0,
//!   `gate-proof: not-hosted <H>: <reason>`, exit 1, or, while the hosted gate has no verdict yet
//!   (no run, its fan-in check queued or running, or its run not yet completed), `gate-proof: hosted-pending <H>: <state>`,
//!   exit 3;
//! - with `--classify`: `gate-proof: class <docs|install-script|tooling|hosted> for <H>`, exit 0,
//!   or `gate-proof: no-class <H>: <reason>`, exit 1, as the path modes refuse a commit with no
//!   changed path.
//!
//! `--hosted` asks no receipt: it reads, with `gh`, the check runs GitHub holds for the exact commit
//! and takes only a `gate` check of the hosted gate's own workflow run (`HOSTED_GATE_WORKFLOW`) for that
//! commit that completed with success. A green `gate` on the exact head commit is the whole proof:
//! origin/main may since have moved by any change, code too, and that is no reason to refuse. Main's
//! own run after the merge sees two changes that break together, and GitHub still refuses a merge
//! that conflicts. A commit that changes the hosted gate's workflow lands on its own passing `gate`
//! check like any other.
//!
//! The three path modes ask no receipt: each takes a commit whose every path that differs from
//! origin/main is in its own set, which AGENTS.md lands with no gate round. `--tooling`'s set
//! holds the docs and rules paths of `--docs-only` too, since each lands with no gate round.
//! `--classify` names the narrowest of those three sets that holds every changed path, and
//! `hosted` when none does or any path is under `.github/`.
//!
//! A landing during a gate round moves main, and the round's own receipt then fails the base
//! check here unless that landing changed docs or rules alone and, for rules, the batch changed no
//! rules and not their checker (`gate_stamp::tested_base_holds`). The gate's e2e mark holds no
//! landing: no round runs the e2e job.
//!
//! A git failure is an error with no `gate-proof:` line, so a caller reads it as a failure, never as
//! a verdict. No reason holds ". ", so a caller can put it in one sentence.

use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::gate_map::HOSTED_GATE_WORKFLOW;
use crate::{ci_job, gate_stamp};

const DOCS_ONLY: &str = "--docs-only";
const HOSTED: &str = "--hosted";

/// The `name:` of the fan-in job of [`HOSTED_GATE_WORKFLOW`], which is its check run's name.
const HOSTED_CHECK: &str = "gate";
/// The GitHub App whose check runs a workflow's jobs are.
const ACTIONS_APP: &str = "github-actions";
/// Exit code while the hosted gate has no verdict for the commit yet.
pub const EXIT_PENDING: i32 = 3;
/// A finished check's conclusions that count as a failed job.
const FAILED: [&str; 6] = [
    "failure",
    "cancelled",
    "timed_out",
    "action_required",
    "startup_failure",
    "stale",
];
const INSTALL_SCRIPT: &str = "--install-script";
const TOOLING: &str = "--tooling";
const CLASSIFY: &str = "--classify";
/// Where the hosted gate's workflows live: a change there always takes the hosted gate.
const GITHUB_PREFIX: &str = ".github/";

/// The install script and its own test file: the only paths `--install-script` takes.
const INSTALL_SCRIPT_PATHS: [&str; 2] = [
    "scripts/stable-install.sh",
    "scripts/stable-install.test.sh",
];

/// The folders `--tooling` takes paths under, beside the docs paths `--docs-only` takes: xtask, the
/// Claude Code hooks, the explainer kit under `.hylla/` by name, and `scripts/` (less
/// [`INSTALL_SCRIPT_PATHS`]). Nothing else under `.hylla/` is tooling: its other files feed the app
/// build, the gate or the rules. The agent launcher (`.hylla/launcher/`) is product, not a local
/// tool, so its change takes the gate.
const TOOLING_PREFIXES: [&str; 4] = [
    "xtask/",
    ".claude/hooks/",
    ".hylla/explain-kit/",
    "scripts/",
];

/// Which proof the commit must carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// A changed-job receipt for the exact commit.
    Gate,
    /// Only docs or rules paths differ from origin/main: AGENTS.md says such a change lands
    /// with no gate round.
    DocsOnly,
    /// Only the install script and its test file differ from origin/main: AGENTS.md lands it
    /// with no gate round once its own tests ran and a verifier read it.
    InstallScript,
    /// Only tooling paths, or tooling and docs or rules paths, differ from origin/main: AGENTS.md
    /// lands each of those with no gate round, a tooling change once lint and the tool's own tests
    /// pass on the exact commit.
    Tooling,
    /// No proof: name the class of the commit's changed paths ([`class_of`]).
    Classify,
}

/// The one line printed, and whether it lets the commit land.
#[derive(Debug)]
pub struct Verdict {
    pub landable: bool,
    pub line: String,
}

/// Runs the command; the value is the exit code.
pub fn run(root: &Path, args: &[String]) -> Result<i32> {
    if args.first().is_some_and(|a| a == HOSTED) {
        let (repo, head) = parse_hosted(args)?;
        let (line, code) = hosted(root, &repo, &head)?.line(&head);
        println!("{line}");
        return Ok(code);
    }
    let (mode, head) = parse_args(args)?;
    let v = judge(root, mode, &head)?;
    println!("{}", v.line);
    Ok(if v.landable { 0 } else { 1 })
}

fn parse_args(args: &[String]) -> Result<(Mode, String)> {
    let usage = "usage: cargo xtask gate-proof [--docs-only | --install-script | --tooling | --classify] <full commit id>";
    let (mode, head) = match args {
        [flag, head] if flag == DOCS_ONLY => (Mode::DocsOnly, head),
        [flag, head] if flag == INSTALL_SCRIPT => (Mode::InstallScript, head),
        [flag, head] if flag == TOOLING => (Mode::Tooling, head),
        [flag, head] if flag == CLASSIFY => (Mode::Classify, head),
        [head] => (Mode::Gate, head),
        _ => bail!("gate-proof takes {args:?}\n{usage}"),
    };
    if !is_object_id(head) {
        bail!("gate-proof: '{head}' is not a full lowercase commit id\n{usage}");
    }
    Ok((mode, head.clone()))
}

fn parse_hosted(args: &[String]) -> Result<(String, String)> {
    let usage = "usage: cargo xtask gate-proof --hosted <host/owner/name> <full commit id>";
    let [_, repo, head] = args else {
        bail!("gate-proof takes {args:?}\n{usage}");
    };
    if !is_repo(repo) {
        bail!("gate-proof: '{repo}' is not a GitHub repository as host/owner/name\n{usage}");
    }
    if !is_object_id(head) {
        bail!("gate-proof: '{head}' is not a full lowercase commit id\n{usage}");
    }
    Ok((repo.clone(), head.clone()))
}

/// `host/owner/name`, each part plain enough to sit in a URL path and never read as a flag.
fn is_repo(s: &str) -> bool {
    let parts: Vec<&str> = s.split('/').collect();
    parts.len() == 3
        && parts.iter().all(|p| {
            !p.is_empty()
                && !p.starts_with('-')
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        })
}

fn is_object_id(s: &str) -> bool {
    (s.len() == 40 || s.len() == 64) && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The verdict on `head` in the repository at `root`.
pub(crate) fn judge(root: &Path, mode: Mode, head: &str) -> Result<Verdict> {
    let (yes, no) = match mode {
        Mode::Gate => ("landable", "missing"),
        Mode::DocsOnly => ("docs-only", "not-docs-only"),
        Mode::InstallScript => ("install-script", "not-install-script"),
        Mode::Tooling => ("tooling", "not-tooling"),
        Mode::Classify => ("class", "no-class"),
    };
    let refuse = |why: String| Verdict {
        landable: false,
        line: format!("gate-proof: {no} {head}: {why}"),
    };
    if !crate::gate_map::map_valid() {
        return Ok(refuse("gate map unavailable; run the hosted gate".into()));
    }
    if ci_job::git(
        root,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{head}^{{commit}}"),
        ],
    )?
    .is_none()
    {
        return Ok(refuse(
            "no such commit in this repository; fetch it first".into(),
        ));
    }
    let origin = ci_job::git(root, &["rev-parse", "--verify", "origin/main^{commit}"])?
        .context("gate-proof: origin/main does not resolve")?;
    let outcome = match mode {
        Mode::Gate => gate(root, head, &origin)?,
        Mode::DocsOnly => only(
            root,
            head,
            &origin,
            gate_stamp::receipt_docs_path,
            "a docs or rules path",
        )?,
        Mode::InstallScript => only(
            root,
            head,
            &origin,
            is_install_script_path,
            "the install script or its test file",
        )?,
        Mode::Tooling => only(
            root,
            head,
            &origin,
            is_tooling_or_docs_path,
            "a tooling or docs path",
        )?,
        Mode::Classify => {
            let paths = changed_paths(root, head, &origin)?;
            if paths.is_empty() {
                return Ok(refuse(NO_PATH.into()));
            }
            return Ok(Verdict {
                landable: true,
                line: format!("gate-proof: {yes} {} for {head}", class_of(&paths)),
            });
        }
    };
    Ok(match outcome {
        Ok(rest) => Verdict {
            landable: true,
            line: format!("gate-proof: {yes} {head} {rest}"),
        },
        Err(why) => refuse(why),
    })
}

/// `Ok` holds the rest of a landable line, `Err` the reason it is not.
type Outcome = std::result::Result<String, String>;

fn gate(root: &Path, head: &str, origin: &str) -> Result<Outcome> {
    let path = gate_stamp::dir(root)?.join(format!("{head}.changed.json"));
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Err(format!(
                "no changed-job receipt at {}; run cargo xtask ci-job changed on this exact commit",
                path.display()
            )));
        }
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let doc: serde_json::Value = match serde_json::from_str(&text) {
        Ok(doc) => doc,
        Err(e) => {
            return Ok(Err(format!(
                "the receipt at {} does not parse ({e})",
                path.display()
            )));
        }
    };
    let tree = ci_job::git(root, &["rev-parse", &format!("{head}^{{tree}}")])?
        .context("gate-proof: the commit has no tree")?;
    let fault = gate_stamp::changed_receipt_fault(&doc, head).or_else(|| {
        (doc["tree"] != tree.as_str())
            .then(|| format!("names tree {}, not the commit's {tree}", doc["tree"]))
    });
    if let Some(why) = fault {
        return Ok(Err(format!("the receipt at {} {why}", path.display())));
    }
    let base = doc["base"].as_str().unwrap_or_default();
    if ci_job::git(
        root,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{base}^{{commit}}"),
        ],
    )?
    .is_none()
    {
        return Ok(Err(format!(
            "the tested base {base} is not in this repository"
        )));
    }
    // The merge on GitHub joins origin/main and the head, so its tree is the tested one only
    // when the head already holds the tested base.
    if !is_ancestor(root, base, head)? {
        return Ok(Err(format!(
            "the commit does not hold the tested base {base}; merge origin/main and run the gate again"
        )));
    }
    if !gate_stamp::tested_base_holds(root, base, origin, head)? {
        return Ok(Err(format!(
            "origin/main moved from the tested base {base} to {origin} by more than docs or rules, or by rules beside a change to rules or their checker; merge origin/main and run the gate again"
        )));
    }
    Ok(Ok(format!("receipt {} base {base}", path.display())))
}

/// `Ok` when at least one path differs between `origin` and `head` and `takes` holds for each;
/// else the reason, naming the first path outside the set as not `what`.
fn only(
    root: &Path,
    head: &str,
    origin: &str,
    takes: fn(&str) -> bool,
    what: &str,
) -> Result<Outcome> {
    let paths = changed_paths(root, head, origin)?;
    if paths.is_empty() {
        return Ok(Err(NO_PATH.into()));
    }
    if let Some(bad) = paths.iter().find(|p| !takes(p)) {
        return Ok(Err(format!("{bad}: not {what}")));
    }
    Ok(Ok(format!("{} path(s)", paths.len())))
}

/// The refusal of a commit no path of which differs from origin/main.
const NO_PATH: &str = "no path differs from origin/main";

/// Every path that differs between `origin` and `head`, from their merge base.
fn changed_paths(root: &Path, head: &str, origin: &str) -> Result<Vec<String>> {
    let range = format!("{origin}...{head}");
    let out = Command::new("git")
        .args(["diff", "--name-only", "-z", "--no-renames", &range, "--"])
        .current_dir(root)
        .output()
        .context("spawning git diff")?;
    if !out.status.success() {
        bail!(
            "gate-proof: git diff {range} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let text = String::from_utf8(out.stdout).context("gate-proof: a changed path is not UTF-8")?;
    Ok(text
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect())
}

/// The class of a non-empty set of changed paths: the narrowest path mode that takes each of
/// them, and `hosted` when none does or any path is under [`GITHUB_PREFIX`].
fn class_of(paths: &[String]) -> &'static str {
    let all = |takes: fn(&str) -> bool| paths.iter().all(|p| takes(p));
    if paths.iter().any(|p| p.starts_with(GITHUB_PREFIX)) {
        "hosted"
    } else if all(gate_stamp::receipt_docs_path) {
        "docs"
    } else if all(is_install_script_path) {
        "install-script"
    } else if all(is_tooling_or_docs_path) {
        "tooling"
    } else {
        "hosted"
    }
}

fn is_install_script_path(path: &str) -> bool {
    INSTALL_SCRIPT_PATHS.contains(&path)
}

/// A path under a tooling folder that is not the install script. A prose file there, like a tool's
/// README, is tooling too, so a tool and its own docs land together.
fn is_tooling_path(path: &str) -> bool {
    TOOLING_PREFIXES.iter().any(|p| path.starts_with(p)) && !is_install_script_path(path)
}

/// What `--tooling` takes: a tooling path, or a docs or rules path as `--docs-only` takes it.
/// Each lands with no gate round, so their mix does too. The install script is neither.
fn is_tooling_or_docs_path(path: &str) -> bool {
    is_tooling_path(path) || gate_stamp::receipt_docs_path(path)
}

fn is_ancestor(root: &Path, ancestor: &str, descendant: &str) -> Result<bool> {
    let status = Command::new("git")
        .args(["merge-base", "--is-ancestor", ancestor, descendant])
        .current_dir(root)
        .status()
        .context("spawning git merge-base")?;
    match status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => bail!("gate-proof: git merge-base --is-ancestor {ancestor} {descendant} failed"),
    }
}

/// The hosted gate's verdict on one commit.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Hosted {
    /// The rest of the landable line.
    Landable(String),
    /// Why it may not land.
    Refused(String),
    /// The state while no verdict exists yet.
    Pending(String),
}

impl Hosted {
    /// The one line printed, and the exit code.
    fn line(&self, head: &str) -> (String, i32) {
        match self {
            Self::Landable(rest) => (format!("gate-proof: hosted {head} {rest}"), 0),
            Self::Refused(why) => (format!("gate-proof: not-hosted {head}: {why}"), 1),
            Self::Pending(state) => (
                format!("gate-proof: hosted-pending {head}: {state}"),
                EXIT_PENDING,
            ),
        }
    }
}

/// The hosted verdict on `head`: the local rules first, then GitHub's check runs.
fn hosted(root: &Path, repo: &str, head: &str) -> Result<Hosted> {
    if let Some(why) = hosted_local(root, head)? {
        return Ok(Hosted::Refused(why));
    }
    let (host, path) = repo
        .split_once('/')
        .context("gate-proof: repo has no host")?;
    let runs = gh_pages(
        host,
        &format!(
            "repos/{path}/actions/workflows/{}/runs?head_sha={head}&event=pull_request&per_page=100",
            HOSTED_GATE_WORKFLOW
                .rsplit('/')
                .next()
                .unwrap_or(HOSTED_GATE_WORKFLOW)
        ),
    )?;
    let checks = gh_pages(
        host,
        &format!("repos/{path}/commits/{head}/check-runs?per_page=100"),
    )?;
    read_hosted(head, &runs, &checks)
}

/// The rule `--hosted` checks in git alone: the commit is here.
fn hosted_local(root: &Path, head: &str) -> Result<Option<String>> {
    Ok(ci_job::git(
        root,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{head}^{{commit}}"),
        ],
    )?
    .is_none()
    .then(|| "no such commit in this repository; fetch it first".into()))
}

/// Every page of one GitHub API read, as `gh api --paginate --slurp` gives them.
fn gh_pages(host: &str, endpoint: &str) -> Result<serde_json::Value> {
    let out = Command::new("gh")
        .args([
            "api",
            &format!("--hostname={host}"),
            "--paginate",
            "--slurp",
            endpoint,
        ])
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GH_SPINNER_DISABLED", "1")
        .env("NO_COLOR", "1")
        .output()
        .context("spawning gh api")?;
    if !out.status.success() {
        bail!(
            "gate-proof: gh api {endpoint} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    serde_json::from_slice(&out.stdout).with_context(|| format!("gate-proof: gh api {endpoint}"))
}

/// The items under `key` of every page; one page alone counts as a list of one.
fn items<'a>(pages: &'a serde_json::Value, key: &str) -> Vec<&'a serde_json::Value> {
    let pages: Vec<&serde_json::Value> = match pages.as_array() {
        Some(list) => list.iter().collect(),
        None => vec![pages],
    };
    pages
        .into_iter()
        .filter_map(|p| p[key].as_array())
        .flatten()
        .collect()
}

/// The verdict from the hosted gate's workflow runs (`runs`) and the commit's check runs
/// (`checks`). Only the newest pull request run of `HOSTED_GATE_WORKFLOW` for `head` counts, and of
/// the checks only those GitHub Actions made in that run's check suite for `head`: a check of the
/// same name from another workflow, app or commit is never read.
pub(crate) fn read_hosted(
    head: &str,
    runs: &serde_json::Value,
    checks: &serde_json::Value,
) -> Result<Hosted> {
    let Some(run) = items(runs, "workflow_runs")
        .into_iter()
        .filter(|r| {
            let path = r["path"].as_str().unwrap_or_default();
            (path == HOSTED_GATE_WORKFLOW || path.starts_with(&format!("{HOSTED_GATE_WORKFLOW}@")))
                && r["head_sha"] == head
                && r["event"] == "pull_request"
        })
        .max_by_key(|r| r["id"].as_u64().unwrap_or(0))
    else {
        return Ok(Hosted::Pending(format!(
            "no {HOSTED_GATE_WORKFLOW} pull request run for this commit yet"
        )));
    };
    let suite = run["check_suite_id"]
        .as_u64()
        .context("gate-proof: the hosted gate's run names no check suite")?;
    let url = run["html_url"].as_str().unwrap_or("(no url)");
    let ours: Vec<&serde_json::Value> = items(checks, "check_runs")
        .into_iter()
        .filter(|c| {
            c["app"]["slug"] == ACTIONS_APP
                && c["check_suite"]["id"].as_u64() == Some(suite)
                && c["head_sha"] == head
        })
        .collect();
    // A re-run adds a newer check of the same name to the suite; the newest one counts.
    let newest = |name: &str| {
        ours.iter()
            .filter(|c| c["name"] == name)
            .max_by_key(|c| c["id"].as_u64().unwrap_or(0))
            .copied()
    };
    let Some(gate) = newest(HOSTED_CHECK) else {
        return Ok(if run["status"] == "completed" {
            Hosted::Refused(format!(
                "the hosted gate's run ended {} with no {HOSTED_CHECK} check; run {url}",
                run["conclusion"].as_str().unwrap_or("with no conclusion")
            ))
        } else {
            Hosted::Pending(format!(
                "the hosted gate's run is {} and its {HOSTED_CHECK} check has not started; run {url}",
                run["status"].as_str().unwrap_or("unknown")
            ))
        });
    };
    if gate["status"] != "completed" {
        return Ok(Hosted::Pending(format!(
            "the {HOSTED_CHECK} check is {}; run {url}",
            gate["status"].as_str().unwrap_or("unknown")
        )));
    }
    let conclusion = gate["conclusion"].as_str().unwrap_or("none");
    // A re-run puts the run back in flight before its new attempt makes a new gate check, which
    // waits on every other job, so the newest gate check is then an older attempt's verdict.
    // Check runs name no attempt; the run's own status tells it.
    if run["status"] != "completed" {
        return Ok(Hosted::Pending(format!(
            "a run for this commit is still in flight (the hosted gate's run is {}), so its last {HOSTED_CHECK} check, {conclusion}, is not its verdict yet; run {url}",
            run["status"].as_str().unwrap_or("unknown")
        )));
    }
    match conclusion {
        "success" => Ok(Hosted::Landable(format!("run {url}"))),
        "skipped" => Ok(Hosted::Refused(format!(
            "the {HOSTED_CHECK} check was skipped, so the hosted gate judged nothing (its jobs run only while the repository is public); run {url}"
        ))),
        other => {
            let mut names: Vec<&str> = ours
                .iter()
                .filter_map(|c| c["name"].as_str())
                .filter(|n| *n != HOSTED_CHECK)
                .collect();
            names.sort_unstable();
            names.dedup();
            let failed: Vec<&str> = names
                .into_iter()
                .filter(|n| {
                    newest(n).is_some_and(|c| {
                        FAILED.contains(&c["conclusion"].as_str().unwrap_or_default())
                    })
                })
                .collect();
            let jobs = if failed.is_empty() {
                "none named".to_owned()
            } else {
                failed.join(", ")
            };
            Ok(Hosted::Refused(format!(
                "the {HOSTED_CHECK} check concluded {other}; failed jobs: {jobs}; run {url}"
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ci_job::tests::{batch_repo, land_on_main, ledger_scope, real_pass, repo_commit};
    use crate::gate_checkout;
    use std::path::PathBuf;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) -> String {
        let o = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8(o.stdout).unwrap().trim().to_owned()
    }

    fn commit(root: &Path, file: &str, text: &str) -> String {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        git(root, &["add", file]);
        git(root, &["commit", "-qm", file]);
        git(root, &["rev-parse", "HEAD"])
    }

    /// A repository whose origin/main is its first commit.
    fn repo() -> (tempfile::TempDir, String) {
        let d = tempfile::tempdir().unwrap();
        git(d.path(), &["init", "-q", "-b", "main"]);
        let base = commit(d.path(), "src/lib.rs", "pub fn a() {}\n");
        git(d.path(), &["update-ref", "refs/remotes/origin/main", &base]);
        (d, base)
    }

    fn receipt(root: &Path, head: &str, base: &str) -> serde_json::Value {
        let tree = git(root, &["rev-parse", &format!("{head}^{{tree}}")]);
        serde_json::json!({
            "schema": 1, "command": "ci-job changed", "head": head, "tree": tree,
            "base": base, "scope": {}, "jobs": ["lint", "test"],
            "quiet_before": true, "quiet_after": true,
            "reused": [], "passed_by": [], "reruns": [],
        })
    }

    fn write_receipt(root: &Path, head: &str, doc: &serde_json::Value) -> PathBuf {
        let dir = gate_stamp::dir(root).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{head}.changed.json"));
        std::fs::write(&path, serde_json::to_string(doc).unwrap()).unwrap();
        path
    }

    fn gate(root: &Path, head: &str) -> Verdict {
        judge(root, Mode::Gate, head).unwrap()
    }

    fn docs(root: &Path, head: &str) -> Verdict {
        judge(root, Mode::DocsOnly, head).unwrap()
    }

    /// A branch commit on top of base that changes code.
    fn code_change(root: &Path) -> String {
        git(root, &["switch", "-q", "-c", "feat"]);
        commit(root, "src/lib.rs", "pub fn b() {}\n")
    }

    #[test]
    fn a_receipt_for_the_exact_commit_on_the_current_base_is_landable() {
        let (d, base) = repo();
        let root = d.path();
        let head = code_change(root);
        let path = write_receipt(root, &head, &receipt(root, &head, &base));
        let v = gate(root, &head);
        assert!(v.landable, "{}", v.line);
        assert_eq!(
            v.line,
            format!(
                "gate-proof: landable {head} receipt {} base {base}",
                path.display()
            )
        );
    }

    #[test]
    fn no_receipt_is_missing() {
        let (d, _) = repo();
        let root = d.path();
        let head = code_change(root);
        let v = gate(root, &head);
        assert!(!v.landable);
        assert!(
            v.line.starts_with(&format!("gate-proof: missing {head}: ")),
            "{}",
            v.line
        );
        assert!(v.line.contains("no changed-job receipt"), "{}", v.line);
    }

    #[test]
    fn a_receipt_that_names_another_head_or_tree_is_missing() {
        let (d, base) = repo();
        let root = d.path();
        let head = code_change(root);
        let mut doc = receipt(root, &head, &base);
        doc["tree"] = serde_json::json!("0".repeat(40));
        write_receipt(root, &head, &doc);
        let v = gate(root, &head);
        assert!(!v.landable);
        assert!(v.line.contains("tree"), "{}", v.line);

        let mut doc = receipt(root, &head, &base);
        doc["head"] = serde_json::json!(base);
        write_receipt(root, &head, &doc);
        let v = gate(root, &head);
        assert!(!v.landable);
        assert!(v.line.contains("names head"), "{}", v.line);
    }

    #[test]
    fn a_malformed_receipt_is_missing() {
        let (d, base) = repo();
        let root = d.path();
        let head = code_change(root);
        let dir = gate_stamp::dir(root).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{head}.changed.json")), "{not json").unwrap();
        let v = gate(root, &head);
        assert!(!v.landable);
        assert!(v.line.contains("does not parse"), "{}", v.line);
        for (key, value) in [
            ("schema", serde_json::json!(2)),
            ("command", serde_json::json!("ci-job all")),
            ("jobs", serde_json::json!("lint")),
            ("base", serde_json::json!(null)),
            ("scope", serde_json::json!(null)),
            ("quiet_before", serde_json::json!(false)),
            ("quiet_after", serde_json::json!(false)),
        ] {
            let mut doc = receipt(root, &head, &base);
            doc[key] = value;
            write_receipt(root, &head, &doc);
            let v = gate(root, &head);
            assert!(!v.landable, "{key}: {}", v.line);
            assert!(v.line.contains(key), "{key}: {}", v.line);
        }
    }

    #[test]
    fn a_tested_base_this_repository_lacks_is_missing() {
        let (d, base) = repo();
        let root = d.path();
        let head = code_change(root);
        let absent = "c".repeat(40);
        write_receipt(root, &head, &receipt(root, &head, &absent));
        let v = gate(root, &head);
        assert!(!v.landable);
        assert!(
            v.line.contains(&format!(
                "the tested base {absent} is not in this repository"
            )),
            "{}",
            v.line
        );
        write_receipt(root, &head, &receipt(root, &head, &base));
        assert!(gate(root, &head).landable);
    }

    #[test]
    fn a_head_that_does_not_hold_the_tested_base_is_missing() {
        let (d, base) = repo();
        let root = d.path();
        // The receipt's base moved ahead of the branch: main got code the branch never merged.
        let ahead = commit(root, "src/other.rs", "pub fn c() {}\n");
        git(root, &["update-ref", "refs/remotes/origin/main", &ahead]);
        git(root, &["switch", "-q", "-c", "feat", &base]);
        let head = commit(root, "src/lib.rs", "pub fn b() {}\n");
        write_receipt(root, &head, &receipt(root, &head, &ahead));
        let v = gate(root, &head);
        assert!(!v.landable);
        assert!(
            v.line.contains("does not hold the tested base"),
            "{}",
            v.line
        );
    }

    #[test]
    fn a_base_that_moved_by_code_is_missing_and_by_docs_alone_is_landable() {
        let (d, base) = repo();
        let root = d.path();
        let head = code_change(root);
        write_receipt(root, &head, &receipt(root, &head, &base));
        git(root, &["switch", "-q", "-c", "upstream", &base]);
        let rules = commit(root, "AGENTS.md", "rules\n");
        git(root, &["update-ref", "refs/remotes/origin/main", &rules]);
        let v = gate(root, &head);
        assert!(v.landable, "{}", v.line);
        assert!(v.line.ends_with(&format!("base {base}")), "{}", v.line);

        let code = commit(root, "src/more.rs", "pub fn d() {}\n");
        git(root, &["update-ref", "refs/remotes/origin/main", &code]);
        let v = gate(root, &head);
        assert!(!v.landable);
        assert!(v.line.contains("more than docs or rules"), "{}", v.line);
    }

    /// The gate's e2e mark, fresh or with no build folder to find it by, holds no landing: no
    /// round runs the e2e job.
    #[test]
    fn the_gates_e2e_mark_holds_no_landing() {
        let (d, base) = repo();
        let root = d.path();
        let head = code_change(root);
        write_receipt(root, &head, &receipt(root, &head, &base));
        let lanes = tempfile::tempdir().unwrap();
        let gate_lane = lanes.path().join("wt-gate");
        git(
            root,
            &[
                "worktree",
                "add",
                "-q",
                "--detach",
                gate_lane.to_str().unwrap(),
                &base,
            ],
        );
        std::fs::create_dir_all(gate_lane.join(".hylla")).unwrap();
        std::fs::write(gate_lane.join(gate_checkout::MARKER), "").unwrap();
        let v = gate(root, &head);
        assert!(
            v.landable,
            "a gate checkout with no build folder: {}",
            v.line
        );
        let volume = lanes.path().join("volume");
        std::fs::create_dir_all(volume.join("hylla-build-gate")).unwrap();
        std::fs::write(
            gate_lane.join(".hylla/cargo-build.toml"),
            format!(
                "[build]\ntarget-dir = \"{}\"\n",
                volume.join("hylla-build-gate").display()
            ),
        )
        .unwrap();
        std::fs::write(volume.join(gate_checkout::E2E_RUNNING_FILE), "gate\n").unwrap();
        let v = gate(root, &head);
        assert!(v.landable, "a fresh e2e mark: {}", v.line);
    }

    #[test]
    fn docs_only_takes_the_rules_and_prose_paths_and_nothing_else() {
        let (d, _) = repo();
        let root = d.path();
        git(root, &["switch", "-q", "-c", "rules"]);
        commit(root, "AGENTS.md", "rules\n");
        let head = commit(root, ".claude/skills/build/SKILL.md", "skill\n");
        let v = docs(root, &head);
        assert!(v.landable, "{}", v.line);
        assert_eq!(v.line, format!("gate-proof: docs-only {head} 2 path(s)"));

        let mixed = commit(root, "src/lib.rs", "pub fn e() {}\n");
        let v = docs(root, &mixed);
        assert!(!v.landable);
        assert_eq!(
            v.line,
            format!("gate-proof: not-docs-only {mixed}: src/lib.rs: not a docs or rules path")
        );
    }

    #[test]
    fn docs_only_agrees_with_the_gate_map_on_explainers_but_refuses_mixed_code() {
        use crate::gate_map::{is_prose, rule_for};

        let (d, _) = repo();
        let root = d.path();
        git(root, &["switch", "-q", "-c", "explainer"]);
        for path in [
            ".hylla/explain/site/option-1-learn/meta.json",
            ".hylla/explain/site/option-1-learn/index.html",
        ] {
            assert!(rule_for(path).is_some_and(is_prose), "{path}");
            let head = commit(root, path, "page\n");
            let v = docs(root, &head);
            assert!(v.landable, "{}", v.line);
        }

        let mixed = commit(root, "src/lib.rs", "pub fn e() {}\n");
        let v = docs(root, &mixed);
        assert!(!v.landable);
        assert_eq!(
            v.line,
            format!("gate-proof: not-docs-only {mixed}: src/lib.rs: not a docs or rules path")
        );
    }

    #[test]
    fn zero_changed_paths_is_not_docs_only() {
        let (d, base) = repo();
        let v = docs(d.path(), &base);
        assert!(!v.landable);
        assert!(v.line.contains("no path differs"), "{}", v.line);
    }

    #[test]
    fn the_install_script_is_not_docs_only() {
        let (d, _) = repo();
        let root = d.path();
        git(root, &["switch", "-q", "-c", "install"]);
        let head = commit(root, "scripts/stable-install.sh", "#!/bin/sh\n");
        assert!(!docs(root, &head).landable);
    }

    #[test]
    fn the_install_script_mode_takes_the_script_and_its_test_file_and_nothing_else() {
        let (d, _) = repo();
        let root = d.path();
        git(root, &["switch", "-q", "-c", "install"]);
        commit(root, "scripts/stable-install.sh", "#!/bin/sh\n");
        let head = commit(root, "scripts/stable-install.test.sh", "#!/bin/sh\n");
        let v = judge(root, Mode::InstallScript, &head).unwrap();
        assert!(v.landable, "{}", v.line);
        assert_eq!(
            v.line,
            format!("gate-proof: install-script {head} 2 path(s)")
        );

        let mixed = commit(root, "scripts/sign-stable.sh", "#!/bin/sh\n");
        let v = judge(root, Mode::InstallScript, &mixed).unwrap();
        assert!(!v.landable);
        assert_eq!(
            v.line,
            format!(
                "gate-proof: not-install-script {mixed}: scripts/sign-stable.sh: not the install script or its test file"
            )
        );
    }

    #[test]
    fn the_tooling_mode_takes_tool_and_docs_paths_and_refuses_app_code_and_the_install_script() {
        let (d, _) = repo();
        let root = d.path();
        git(root, &["switch", "-q", "-c", "tooling"]);
        commit(root, "xtask/src/a.rs", "pub fn a() {}\n");
        commit(root, ".claude/hooks/guard.sh", "#!/bin/sh\n");
        commit(root, ".hylla/explain-kit/build.mjs", "export {};\n");
        commit(root, ".hylla/explain-kit/README.md", "kit\n");
        let head = commit(root, "scripts/sign-stable.sh", "#!/bin/sh\n");
        let v = judge(root, Mode::Tooling, &head).unwrap();
        assert!(v.landable, "{}", v.line);
        assert_eq!(v.line, format!("gate-proof: tooling {head} 5 path(s)"));

        for (file, text) in [
            ("src/lib.rs", "pub fn e() {}\n"),
            ("scripts/stable-install.sh", "#!/bin/sh\n"),
            ("scripts/stable-install.test.sh", "#!/bin/sh\n"),
            (".hylla/cargo-build.toml", "[build]\n"),
            (".hylla/cargo-tauri.toml", "[build]\n"),
            (".hylla/gate-checkout", ""),
            (".hylla/heavy-run.toml", "lock_root = \"/x\"\n"),
            (".hylla/explain-kitx/build.mjs", "export {};\n"),
            (".hylla/lane/src/main.rs", "fn main() {}\n"),
            (".hylla/Cargo.toml", "[workspace]\n"),
            (".hylla/launcher/src/main.rs", "fn main() {}\n"),
            ("Cargo.lock", "version = 4\n"),
        ] {
            git(root, &["switch", "-q", "-C", "mixed", &head]);
            let mixed = commit(root, file, text);
            let v = judge(root, Mode::Tooling, &mixed).unwrap();
            assert!(!v.landable, "{file}: {}", v.line);
            assert_eq!(
                v.line,
                format!("gate-proof: not-tooling {mixed}: {file}: not a tooling or docs path")
            );
        }
    }

    #[test]
    fn the_tooling_mode_takes_any_mix_of_tooling_and_docs_paths_and_nothing_else() {
        // Each case: its name, the files it changes, and the path named in the refusal (none
        // when it lands).
        let cases: [(&str, &[&str], Option<&str>); 7] = [
            ("tooling only", &["xtask/src/a.rs"], None),
            ("docs only", &["docs/notes.md"], None),
            (
                "tooling and docs",
                &["xtask/src/a.rs", "docs/notes.md"],
                None,
            ),
            (
                "tooling and AGENTS.md",
                &["xtask/src/a.rs", "AGENTS.md"],
                None,
            ),
            (
                "tooling and the rules file and a skill",
                &[
                    ".hylla/explain-kit/build.mjs",
                    ".hylla/constitutions.json",
                    ".claude/skills/build/SKILL.md",
                ],
                None,
            ),
            (
                "tooling and an app path",
                &["xtask/src/a.rs", "app/src/main.ts"],
                Some("app/src/main.ts"),
            ),
            (
                "docs and the install script",
                &["AGENTS.md", "scripts/stable-install.sh"],
                Some("scripts/stable-install.sh"),
            ),
        ];
        let (d, base) = repo();
        let root = d.path();
        for (name, files, refused) in cases {
            git(root, &["switch", "-q", "-C", "case", &base]);
            let mut head = String::new();
            for file in files {
                head = commit(root, file, "x\n");
            }
            let v = judge(root, Mode::Tooling, &head).unwrap();
            match refused {
                None => {
                    assert!(v.landable, "{name}: {}", v.line);
                    assert_eq!(
                        v.line,
                        format!("gate-proof: tooling {head} {} path(s)", files.len()),
                        "{name}"
                    );
                }
                Some(bad) => {
                    assert!(!v.landable, "{name}: {}", v.line);
                    assert_eq!(
                        v.line,
                        format!(
                            "gate-proof: not-tooling {head}: {bad}: not a tooling or docs path"
                        ),
                        "{name}"
                    );
                }
            }
        }
    }

    #[test]
    fn zero_changed_paths_is_neither_install_script_nor_tooling() {
        let (d, base) = repo();
        for mode in [Mode::InstallScript, Mode::Tooling] {
            let v = judge(d.path(), mode, &base).unwrap();
            assert!(!v.landable, "{mode:?}");
            assert!(v.line.contains("no path differs"), "{}", v.line);
        }
    }

    #[test]
    fn a_tooling_change_is_not_docs_only_and_docs_are_not_the_install_script_but_are_tooling() {
        let (d, _) = repo();
        let root = d.path();
        git(root, &["switch", "-q", "-c", "tool"]);
        let tool = commit(root, "xtask/src/a.rs", "pub fn a() {}\n");
        assert!(!docs(root, &tool).landable);
        assert!(!judge(root, Mode::InstallScript, &tool).unwrap().landable);
        git(root, &["switch", "-q", "-c", "rules", "origin/main"]);
        let rules = commit(root, "AGENTS.md", "rules\n");
        assert!(!judge(root, Mode::InstallScript, &rules).unwrap().landable);
        let v = judge(root, Mode::Tooling, &rules).unwrap();
        assert!(v.landable, "{}", v.line);
    }

    #[test]
    fn arguments_take_one_full_commit_id_and_an_optional_flag() {
        let h = "a".repeat(40);
        assert_eq!(
            parse_args(std::slice::from_ref(&h)).unwrap(),
            (Mode::Gate, h.clone())
        );
        assert_eq!(
            parse_args(&["--docs-only".into(), h.clone()]).unwrap(),
            (Mode::DocsOnly, h.clone())
        );
        assert_eq!(
            parse_args(&["--install-script".into(), h.clone()]).unwrap(),
            (Mode::InstallScript, h.clone())
        );
        assert_eq!(
            parse_args(&["--tooling".into(), h.clone()]).unwrap(),
            (Mode::Tooling, h.clone())
        );
        for bad in [
            vec![],
            vec!["HEAD".to_owned()],
            vec!["abc".to_owned()],
            vec!["A".repeat(40)],
            vec![h.clone(), h.clone()],
            vec!["--docs".to_owned(), h.clone()],
            vec!["--tooling".to_owned(), "--docs-only".to_owned(), h.clone()],
        ] {
            assert!(parse_args(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn an_unknown_commit_is_missing() {
        let (d, _) = repo();
        let h = "b".repeat(40);
        let v = gate(d.path(), &h);
        assert!(!v.landable);
        assert!(v.line.contains("no such commit"), "{}", v.line);
    }

    #[test]
    fn classify_names_the_narrowest_path_mode_that_takes_every_path() {
        let cases: [(&str, &[&str], &str); 17] = [
            ("AGENTS.md alone", &["AGENTS.md"], "docs"),
            (
                "rules and a skill",
                &[".hylla/constitutions.json", ".claude/skills/build/SKILL.md"],
                "docs",
            ),
            (
                "AGENTS.md and xtask",
                &["AGENTS.md", "xtask/src/x.rs"],
                "tooling",
            ),
            ("xtask alone", &["xtask/src/x.rs"], "tooling"),
            ("the launcher", &[".hylla/launcher/src/main.rs"], "hosted"),
            (
                "the explainer kit",
                &[".hylla/explain-kit/build.mjs"],
                "tooling",
            ),
            (
                "the install script alone",
                &["scripts/stable-install.sh"],
                "install-script",
            ),
            (
                "the install script and its test file",
                &[
                    "scripts/stable-install.sh",
                    "scripts/stable-install.test.sh",
                ],
                "install-script",
            ),
            (
                "the install script and a doc",
                &["scripts/stable-install.sh", "AGENTS.md"],
                "hosted",
            ),
            (
                "the install script and a tool",
                &["scripts/stable-install.sh", "xtask/src/x.rs"],
                "hosted",
            ),
            ("planner data", &[".github/gate-map.json"], "hosted"),
            ("a workflow", &[".github/workflows/x.yml"], "hosted"),
            ("prose under .github", &[".github/README.md"], "hosted"),
            (
                "a workflow and xtask",
                &[".github/workflows/x.yml", "xtask/src/x.rs"],
                "hosted",
            ),
            ("the root lock", &["Cargo.lock"], "hosted"),
            ("core code", &["crates/hylla-core/src/lib.rs"], "hosted"),
            (
                "core code and docs",
                &["crates/hylla-core/src/lib.rs", "AGENTS.md"],
                "hosted",
            ),
        ];
        for (name, paths, class) in cases {
            let paths: Vec<String> = paths.iter().map(|p| (*p).to_owned()).collect();
            assert_eq!(class_of(&paths), class, "{name}");
        }
    }

    #[test]
    fn classify_prints_one_class_line_and_refuses_a_commit_with_no_changed_path() {
        let (d, base) = repo();
        let root = d.path();
        git(root, &["switch", "-q", "-c", "mix"]);
        commit(root, "AGENTS.md", "rules\n");
        let head = commit(root, "xtask/src/x.rs", "pub fn x() {}\n");
        let v = judge(root, Mode::Classify, &head).unwrap();
        assert!(v.landable, "{}", v.line);
        assert_eq!(v.line, format!("gate-proof: class tooling for {head}"));

        let v = judge(root, Mode::Classify, &base).unwrap();
        assert!(!v.landable, "{}", v.line);
        assert_eq!(
            v.line,
            format!("gate-proof: no-class {base}: no path differs from origin/main")
        );
    }

    #[test]
    fn classify_takes_one_full_commit_id() {
        let h = "a".repeat(40);
        assert_eq!(
            parse_args(&["--classify".into(), h.clone()]).unwrap(),
            (Mode::Classify, h.clone())
        );
        for bad in [
            vec!["--classify".to_owned()],
            vec!["--classify".to_owned(), "HEAD".to_owned()],
            vec!["--classify".to_owned(), "--tooling".to_owned(), h.clone()],
        ] {
            assert!(parse_args(&bad).is_err(), "{bad:?}");
        }
    }

    const RUN_URL: &str = "https://github.com/o/r/actions/runs/7";

    fn wf_run(head: &str, status: &str, conclusion: Option<&str>) -> serde_json::Value {
        serde_json::json!({
            "id": 7, "name": "hosted gate", "path": HOSTED_GATE_WORKFLOW, "head_sha": head,
            "event": "pull_request", "status": status, "conclusion": conclusion,
            "check_suite_id": 70, "html_url": RUN_URL,
        })
    }

    fn runs(list: &[serde_json::Value]) -> serde_json::Value {
        serde_json::json!([{ "total_count": list.len(), "workflow_runs": list }])
    }

    fn check(
        id: u64,
        name: &str,
        head: &str,
        status: &str,
        conclusion: Option<&str>,
    ) -> serde_json::Value {
        serde_json::json!({
            "id": id, "name": name, "head_sha": head, "status": status,
            "conclusion": conclusion, "app": { "slug": ACTIONS_APP },
            "check_suite": { "id": 70 },
        })
    }

    fn checks(list: &[serde_json::Value]) -> serde_json::Value {
        serde_json::json!([{ "total_count": list.len(), "check_runs": list }])
    }

    fn verdict(head: &str, r: &[serde_json::Value], c: &[serde_json::Value]) -> Hosted {
        read_hosted(head, &runs(r), &checks(c)).unwrap()
    }

    const HH: &str = "1111111111111111111111111111111111111111";
    const OTHER: &str = "2222222222222222222222222222222222222222";

    #[test]
    fn a_successful_gate_check_of_the_hosted_run_on_the_exact_commit_lands() {
        let v = verdict(
            HH,
            &[wf_run(HH, "completed", Some("success"))],
            &[
                check(1, "lint", HH, "completed", Some("success")),
                check(2, HOSTED_CHECK, HH, "completed", Some("success")),
            ],
        );
        assert_eq!(v, Hosted::Landable(format!("run {RUN_URL}")));
        assert_eq!(
            v.line(HH),
            (format!("gate-proof: hosted {HH} run {RUN_URL}"), 0)
        );
    }

    #[test]
    fn a_success_on_another_commit_never_counts() {
        // The run is for this commit, but its only gate check names another one.
        let v = verdict(
            HH,
            &[wf_run(HH, "completed", Some("success"))],
            &[check(2, HOSTED_CHECK, OTHER, "completed", Some("success"))],
        );
        assert!(
            matches!(v, Hosted::Refused(ref why) if why.contains("no gate check")),
            "{v:?}"
        );
        // Run and check are both for another commit: no run for this one yet.
        let v = verdict(
            HH,
            &[wf_run(OTHER, "completed", Some("success"))],
            &[check(2, HOSTED_CHECK, OTHER, "completed", Some("success"))],
        );
        assert!(matches!(v, Hosted::Pending(_)), "{v:?}");
    }

    #[test]
    fn a_queued_or_running_gate_check_or_none_yet_is_pending() {
        for status in ["queued", "in_progress", "waiting"] {
            let v = verdict(
                HH,
                &[wf_run(HH, "in_progress", None)],
                &[check(2, HOSTED_CHECK, HH, status, None)],
            );
            assert_eq!(
                v,
                Hosted::Pending(format!("the gate check is {status}; run {RUN_URL}"))
            );
            assert_eq!(v.line(HH).1, EXIT_PENDING);
        }
        let v = verdict(
            HH,
            &[wf_run(HH, "in_progress", None)],
            &[check(1, "lint", HH, "in_progress", None)],
        );
        assert!(
            matches!(v, Hosted::Pending(ref s) if s.contains("has not started")),
            "{v:?}"
        );
        let v = verdict(HH, &[], &[]);
        assert!(
            matches!(v, Hosted::Pending(ref s) if s.contains("no .github/workflows/hosted-gate.yml pull request run")),
            "{v:?}"
        );
    }

    #[test]
    fn a_failed_gate_names_each_failed_job_and_the_run() {
        let v = verdict(
            HH,
            &[wf_run(HH, "completed", Some("failure"))],
            &[
                check(1, "lint", HH, "completed", Some("failure")),
                check(3, "rust tests 2/6", HH, "completed", Some("timed_out")),
                check(4, "frontend", HH, "completed", Some("success")),
                check(5, "mac crates", HH, "completed", Some("skipped")),
                // An older attempt that failed, then passed on a re-run: not named.
                check(6, "quick", HH, "completed", Some("failure")),
                check(16, "quick", HH, "completed", Some("success")),
                check(9, HOSTED_CHECK, HH, "completed", Some("failure")),
            ],
        );
        let Hosted::Refused(why) = v else {
            panic!("{v:?}")
        };
        assert_eq!(
            why,
            format!(
                "the gate check concluded failure; failed jobs: lint, rust tests 2/6; run {RUN_URL}"
            )
        );
        assert!(!why.contains(". "), "{why}");
    }

    #[test]
    fn a_missing_gate_check_of_a_finished_run_refuses() {
        let v = verdict(
            HH,
            &[wf_run(HH, "completed", Some("cancelled"))],
            &[check(1, "lint", HH, "completed", Some("cancelled"))],
        );
        assert!(
            matches!(v, Hosted::Refused(ref why) if why.contains("ended cancelled with no gate check")),
            "{v:?}"
        );
    }

    #[test]
    fn a_gate_check_of_another_workflow_or_app_is_never_read() {
        let mut other_app = check(2, HOSTED_CHECK, HH, "completed", Some("success"));
        other_app["app"]["slug"] = serde_json::json!("some-ci");
        let mut other_suite = check(3, HOSTED_CHECK, HH, "completed", Some("success"));
        other_suite["check_suite"]["id"] = serde_json::json!(71);
        let v = verdict(
            HH,
            &[wf_run(HH, "completed", Some("success"))],
            &[other_app.clone(), other_suite.clone()],
        );
        assert!(matches!(v, Hosted::Refused(_)), "{v:?}");
        // A run of another workflow file that has a gate job too is not the hosted gate's run.
        let mut ci = wf_run(HH, "completed", Some("success"));
        ci["path"] = serde_json::json!(".github/workflows/ci.yml");
        let v = verdict(
            HH,
            &[ci],
            &[check(2, HOSTED_CHECK, HH, "completed", Some("success"))],
        );
        assert!(matches!(v, Hosted::Pending(_)), "{v:?}");
        // A push run of the same workflow on the same commit is not the pull request's run.
        let mut push = wf_run(HH, "completed", Some("success"));
        push["event"] = serde_json::json!("push");
        let v = verdict(
            HH,
            &[push],
            &[check(2, HOSTED_CHECK, HH, "completed", Some("success"))],
        );
        assert!(matches!(v, Hosted::Pending(_)), "{v:?}");
    }

    #[test]
    fn a_skipped_or_neutral_gate_check_refuses() {
        let v = verdict(
            HH,
            &[wf_run(HH, "completed", Some("skipped"))],
            &[check(2, HOSTED_CHECK, HH, "completed", Some("skipped"))],
        );
        assert!(
            matches!(v, Hosted::Refused(ref why) if why.contains("was skipped")),
            "{v:?}"
        );
        let v = verdict(
            HH,
            &[wf_run(HH, "completed", Some("neutral"))],
            &[check(2, HOSTED_CHECK, HH, "completed", Some("neutral"))],
        );
        assert!(
            matches!(v, Hosted::Refused(ref why) if why.contains("concluded neutral")),
            "{v:?}"
        );
    }

    #[test]
    fn the_newest_run_and_the_newest_gate_check_count() {
        let mut old = wf_run(HH, "completed", Some("success"));
        old["id"] = serde_json::json!(6);
        old["check_suite_id"] = serde_json::json!(60);
        let mut old_gate = check(1, HOSTED_CHECK, HH, "completed", Some("success"));
        old_gate["check_suite"]["id"] = serde_json::json!(60);
        let v = verdict(
            HH,
            &[old, wf_run(HH, "in_progress", None)],
            &[old_gate, check(2, HOSTED_CHECK, HH, "in_progress", None)],
        );
        assert!(matches!(v, Hosted::Pending(_)), "{v:?}");
        let v = verdict(
            HH,
            &[wf_run(HH, "completed", Some("success"))],
            &[
                check(2, HOSTED_CHECK, HH, "completed", Some("failure")),
                check(8, HOSTED_CHECK, HH, "completed", Some("success")),
            ],
        );
        assert!(matches!(v, Hosted::Landable(_)), "{v:?}");
    }

    #[test]
    fn a_finished_gate_check_counts_only_once_its_run_is_completed() {
        // (gate conclusion, run status, run conclusion, verdict kind)
        for (gate, status, run_end, want) in [
            ("failure", "in_progress", None, "pending"),
            ("failure", "queued", None, "pending"),
            ("cancelled", "in_progress", None, "pending"),
            ("success", "in_progress", None, "pending"),
            ("failure", "completed", Some("failure"), "refused"),
            ("success", "completed", Some("success"), "landable"),
        ] {
            let v = verdict(
                HH,
                &[wf_run(HH, status, run_end)],
                &[check(2, HOSTED_CHECK, HH, "completed", Some(gate))],
            );
            let got = match &v {
                Hosted::Pending(s) => {
                    assert!(
                        s.contains("a run for this commit is still in flight")
                            && s.contains(&format!("is {status}")),
                        "{gate} {status}: {s}"
                    );
                    "pending"
                }
                Hosted::Refused(_) => "refused",
                Hosted::Landable(_) => "landable",
            };
            assert_eq!(got, want, "{gate} {status}: {v:?}");
        }
    }

    #[test]
    fn the_check_runs_of_every_page_are_read() {
        let pages = serde_json::json!([
            { "total_count": 2, "check_runs": [check(1, "lint", HH, "completed", Some("success"))] },
            { "total_count": 2, "check_runs": [check(2, HOSTED_CHECK, HH, "completed", Some("success"))] },
        ]);
        let v = read_hosted(
            HH,
            &runs(&[wf_run(HH, "completed", Some("success"))]),
            &pages,
        )
        .unwrap();
        assert!(matches!(v, Hosted::Landable(_)), "{v:?}");
    }

    #[test]
    fn hosted_arguments_take_a_repository_and_one_full_commit_id() {
        let h = "a".repeat(40);
        let args = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            parse_hosted(&args(&["--hosted", "github.com/o/r", &h])).unwrap(),
            ("github.com/o/r".to_owned(), h.clone())
        );
        for bad in [
            args(&["--hosted", &h]),
            args(&["--hosted", "github.com/o", &h]),
            args(&["--hosted", "github.com/o/-r", &h]),
            args(&["--hosted", "github.com/o/r?x=1", &h]),
            args(&["--hosted", "github.com/o/r", "HEAD"]),
            args(&["--hosted", "github.com/o/r", &h, &h]),
        ] {
            assert!(parse_hosted(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_hosted_route_takes_a_head_whose_base_main_moved_past_by_docs_or_by_code() {
        let (d, base) = repo();
        let root = d.path();
        let head = code_change(root);
        assert_eq!(hosted_local(root, &head).unwrap(), None);
        git(root, &["switch", "-q", "-c", "upstream", &base]);
        let rules = commit(root, "AGENTS.md", "rules\n");
        git(root, &["update-ref", "refs/remotes/origin/main", &rules]);
        assert_eq!(hosted_local(root, &head).unwrap(), None);
        let code = commit(root, "src/more.rs", "pub fn d() {}\n");
        git(root, &["update-ref", "refs/remotes/origin/main", &code]);
        assert_eq!(hosted_local(root, &head).unwrap(), None);
        assert!(
            hosted_local(root, &"b".repeat(40))
                .unwrap()
                .is_some_and(|w| w.contains("no such commit"))
        );
    }

    /// A rules change that lands in main while a round runs keeps the round's passes: each pass is
    /// recorded, the receipt names the tested base, `gate-proof` (what `lane land` asks) lands
    /// it, and a rerun on the same tree tests the same base and reuses the passes.
    #[test]
    fn a_docs_only_move_of_main_keeps_a_rounds_passes_and_its_receipt_lands() {
        let (d, base, head) = batch_repo();
        let root = d.path();
        let start = crate::gate_stamp::completion_identity(root).unwrap();
        let before = crate::gate_stamp::pin_tested_base(root, start.clone()).unwrap();
        assert_eq!(before, start, "nothing moved yet");
        let mut ledger =
            crate::gate_stamp::job_ledger(root, &before, &ledger_scope(), true).unwrap();
        let landed = land_on_main(
            root,
            &[
                ("AGENTS.md", "rules\n"),
                (".hylla/constitutions.json", "{}\n"),
            ],
        );
        assert!(
            ledger.record("lint", real_pass(), &[]).unwrap().is_some(),
            "a docs-only move of main voided the pass"
        );
        let receipt = crate::gate_stamp::record_changed(
            root,
            &before,
            &serde_json::json!({"mode": "t"}),
            &["lint"],
        )
        .unwrap();
        let doc: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&receipt).unwrap()).unwrap();
        assert_eq!(doc["base"], base);
        let verdict = judge(root, Mode::Gate, &head).unwrap();
        assert!(verdict.landable, "{}", verdict.line);

        let rerun = crate::gate_stamp::pin_tested_base(
            root,
            crate::gate_stamp::completion_identity(root).unwrap(),
        )
        .unwrap();
        assert_eq!(
            rerun["base"], base,
            "the rerun tests main {landed}, not the round's base"
        );
        assert_eq!(rerun["tree"], before["tree"]);
        let mut again = crate::gate_stamp::job_ledger(root, &rerun, &ledger_scope(), true).unwrap();
        assert!(again.reuse("lint").is_some(), "the rerun reused nothing");
    }

    /// A rules move of main keeps a round's passes only beside a batch that changes no rules file,
    /// nothing under `.claude/`, `xtask/` or `.hylla/launcher/`, which hold lint's constitution check:
    /// the merge then holds main's rules beside the checker main has. Beside any of those the pass
    /// is void, the receipt does not land and a rerun tests origin/main. A prose move of main keeps
    /// the passes beside them all.
    #[test]
    fn a_rules_move_of_main_beside_a_change_to_rules_or_their_checker_voids_the_pass() {
        for path in [
            "AGENTS.md",
            ".hylla/constitutions.json",
            ".claude/skills/build/SKILL.md",
            ".claude/settings.json",
            "xtask/src/constitution.rs",
            "xtask/src/ci_job.rs",
            ".hylla/launcher/src/constitution.rs",
        ] {
            let (d, base, _) = batch_repo();
            let root = d.path();
            let head = repo_commit(root, &[(path, "batch\n")]);
            let before = crate::gate_stamp::completion_identity(root).unwrap();
            crate::gate_stamp::record_changed(root, &before, &serde_json::json!({}), &["lint"])
                .unwrap();
            let mut ledger =
                crate::gate_stamp::job_ledger(root, &before, &ledger_scope(), true).unwrap();
            land_on_main(root, &[("AGENTS.md", "main rules\n")]);
            assert_eq!(
                ledger.record("lint", real_pass(), &[]).unwrap(),
                None,
                "{path}: the pass was recorded"
            );
            let verdict = judge(root, Mode::Gate, &head).unwrap();
            assert!(!verdict.landable, "{path}: {}", verdict.line);
            assert!(verdict.line.contains("rules beside"), "{}", verdict.line);
            let now = crate::gate_stamp::completion_identity(root).unwrap();
            let rerun = crate::gate_stamp::pin_tested_base(root, now.clone()).unwrap();
            assert_eq!(rerun, now, "{path}: the rerun pinned a base");
            assert_ne!(rerun["base"], base);

            let (d, base, _) = batch_repo();
            let root = d.path();
            repo_commit(root, &[(path, "batch\n")]);
            let before = crate::gate_stamp::completion_identity(root).unwrap();
            let mut ledger =
                crate::gate_stamp::job_ledger(root, &before, &ledger_scope(), true).unwrap();
            land_on_main(root, &[("docs/notes.md", "prose\n")]);
            assert!(
                ledger.record("lint", real_pass(), &[]).unwrap().is_some(),
                "{path}: a prose move of main voided the pass"
            );
            let now = crate::gate_stamp::completion_identity(root).unwrap();
            let rerun = crate::gate_stamp::pin_tested_base(root, now).unwrap();
            assert_eq!(rerun["base"], base, "{path}");
        }
    }
}
