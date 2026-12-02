//! The hosted gate's carry: on a pull request, a job that passed on an earlier head of the same
//! pull request does not run again when nothing it reads changed since.
//!
//! `gate-plan --github-output --event pull_request --base <base> --carry <head>` plans the change
//! against main (the main plan), then reads the hosted gate's completed pull request runs of the
//! branch on GitHub, newest first, and keeps only those whose head is an ancestor of `<head>`. For
//! each carry group ([`GROUPS`]: hosted jobs that pass or fail together) it walks back over at most
//! [`RUNS_READ`] of them. A run where every job of the group concluded `success` gives the group
//! its base. A run where one of them failed ends the walk with none. A run where the group was
//! skipped, missing, or cancelled together with its run says nothing about it, so the walk goes
//! on: that is how a job carried over one head is carried again over the next.
//!
//! A group with a base is carried when the main plan selects it and the plan of the change since
//! the base ([`Edges::since`]) does not. Its selection outputs become `false`, so its jobs are
//! skipped, and the `carried` output names each of its jobs with the base and the run. A group the
//! change since its base reaches runs with the main plan's values, its whole pull request scope.
//!
//! Why the change since the base is enough: the base run judged the group on its scope then; a
//! path that widens today's scope differs from main either in that run's tree, where it widened
//! that run's scope too, or since, where it reaches the group now. A path the map cannot place, a
//! workflow file or xtask selects every job ([`super::RULES`]), so a change to the gate itself
//! carries nothing. `quick` is never carried: its dependency scans judge advisories that change
//! with the world, not with the files, and the job takes about a minute.
//!
//! Any doubt carries nothing it touches, and the group runs as the main plan says: no run, a
//! failed or partial API read, a base that is not an ancestor (a force push), a change since the
//! base that cannot be measured.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

use super::{
    HOSTED_GATE_WORKFLOW, Packages, READS, changed_paths, delta_for, github_output, mac_rule,
    plan_with, short,
};
use crate::ci_job;

/// Hosted jobs that are carried together, read off the workflow.
pub struct Group {
    /// The job ids, as the gate job's `needs` names them.
    pub jobs: &'static [&'static str],
    /// The jobs' names as GitHub lists a run's jobs: one per matrix entry.
    pub names: &'static [&'static str],
    /// The `gate-plan` outputs that select the group; any one `true` selects it.
    pub keys: &'static [&'static str],
    /// Outputs a carried group takes from the plan of the change since its base.
    pub from_since: &'static [&'static str],
}

/// Every carried group. `rust-build` and `lsp-tools` make what the six partitions need, so the
/// three are one group, carried only when all eight jobs passed. `changes`, `quick` and `gate`
/// are never carried.
pub const GROUPS: &[Group] = &[
    Group {
        jobs: &["lint"],
        names: &["lint"],
        keys: &["lint"],
        from_since: &[],
    },
    Group {
        jobs: &["rust-build", "lsp-tools", "rust-tests"],
        names: &[
            "rust build",
            "lsp tools",
            "rust tests 1/6",
            "rust tests 2/6",
            "rust tests 3/6",
            "rust tests 4/6",
            "rust tests 5/6",
            "rust tests 6/6",
        ],
        keys: &["test"],
        from_since: &[],
    },
    Group {
        jobs: &["frontend"],
        names: &["frontend"],
        keys: &["frontend_static", "frontend_unit"],
        from_since: &[],
    },
    // A carried macOS job leaves to the nightly what the change since its base leaves there.
    Group {
        jobs: &["mac-crates"],
        names: &["mac crates"],
        keys: &["mac_crates"],
        from_since: &["mac_in_nightly"],
    },
    Group {
        jobs: &["mac-tauri"],
        names: &["mac tauri"],
        keys: &["tauri_suites"],
        from_since: &[],
    },
];

/// The most earlier runs, ancestors only, a walk reads.
pub const RUNS_READ: usize = 10;

/// The runs one API read lists; a branch with more completed runs than this is walked from the
/// newest of them.
const RUNS_LISTED: u32 = 30;

/// One completed pull request run of the hosted gate.
#[derive(Clone, Debug)]
pub struct Run {
    pub id: u64,
    /// The pull request's head commit the run was for.
    pub head: String,
    /// The whole run was cancelled, as a newer push cancels its older run.
    pub cancelled: bool,
}

/// What the carry reads beyond the main plan: GitHub's runs and jobs, and git.
pub trait Edges {
    /// The completed pull request runs of the hosted gate on the pull request's branch.
    fn runs(&self) -> Result<Vec<Run>>;
    /// The latest attempt's jobs of one run: each job's name and conclusion.
    fn jobs(&self, run: u64) -> Result<Vec<(String, Option<String>)>>;
    /// Whether `commit` is an ancestor of the pull request's head, or its own head.
    fn ancestor(&self, commit: &str) -> Result<bool>;
    /// The `--github-output` lines of the change from `commit` to the tree under test.
    fn since(&self, commit: &str) -> Result<Vec<String>>;
}

/// One carried job: not selected in this run, green on `head` in run `run`.
#[derive(Debug, PartialEq, Eq)]
pub struct Carried {
    pub job: &'static str,
    pub head: String,
    pub run: u64,
}

/// The carry's result: the output lines, the carried jobs among them, and why each group ran.
pub struct Outcome {
    pub lines: Vec<String>,
    pub carried: Vec<Carried>,
    pub notes: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Green,
    Red,
    Unjudged,
}

/// The group's verdict in one run.
fn verdict(g: &Group, run: &Run, jobs: &[(String, Option<String>)]) -> Verdict {
    let mut green = true;
    for name in g.names {
        match jobs
            .iter()
            .find(|(n, _)| n == name)
            .and_then(|(_, c)| c.as_deref())
        {
            Some("success") => {}
            None | Some("skipped") => green = false,
            Some("cancelled") if run.cancelled => green = false,
            Some(_) => return Verdict::Red,
        }
    }
    if green {
        Verdict::Green
    } else {
        Verdict::Unjudged
    }
}

/// Each group's base, in [`GROUPS`] order: the newest ancestor run where it passed, unless a
/// newer one failed it.
fn bases(edges: &dyn Edges) -> Result<Vec<Option<(String, u64)>>> {
    let mut runs = edges.runs()?;
    runs.sort_by_key(|r| std::cmp::Reverse(r.id));
    let mut found: Vec<Option<Option<(String, u64)>>> = vec![None; GROUPS.len()];
    let mut read = 0;
    for run in runs {
        if read == RUNS_READ || found.iter().all(Option::is_some) {
            break;
        }
        if !edges.ancestor(&run.head)? {
            continue;
        }
        read += 1;
        let jobs = edges.jobs(run.id)?;
        for (slot, g) in found.iter_mut().zip(GROUPS) {
            if slot.is_some() {
                continue;
            }
            match verdict(g, &run, &jobs) {
                Verdict::Green => *slot = Some(Some((run.head.clone(), run.id))),
                Verdict::Red => *slot = Some(None),
                Verdict::Unjudged => {}
            }
        }
    }
    Ok(found.into_iter().map(Option::flatten).collect())
}

fn parse(lines: &[String]) -> BTreeMap<String, String> {
    lines
        .iter()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
}

/// The main plan selects the group: one of its outputs is `true`.
fn main_selects(g: &Group, out: &BTreeMap<String, String>) -> bool {
    g.keys
        .iter()
        .any(|k| out.get(*k).is_some_and(|v| v == "true"))
}

/// The change since a base reaches the group: one of its outputs is not `false`, a missing one
/// included.
fn since_selects(g: &Group, out: &BTreeMap<String, String>) -> bool {
    g.keys
        .iter()
        .any(|k| out.get(*k).is_none_or(|v| v != "false"))
}

/// The `carried` output line: `<job>:<head>:<run>` for each carried job, space-separated.
fn carried_line(carried: &[Carried]) -> String {
    let items: Vec<String> = carried
        .iter()
        .map(|c| format!("{}:{}:{}", c.job, c.head, c.run))
        .collect();
    format!("carried={}", items.join(" "))
}

/// The main plan's lines, less what an earlier run of this pull request already passed.
pub fn carry(edges: &dyn Edges, main: &[String]) -> Outcome {
    let as_today = |why: String| Outcome {
        lines: main.iter().cloned().chain([carried_line(&[])]).collect(),
        carried: Vec::new(),
        notes: vec![format!(
            "carry: nothing carried, every job as the main plan says: {why}"
        )],
    };
    let bases = match bases(edges) {
        Ok(b) => b,
        Err(e) => return as_today(format!("{e:#}")),
    };
    let main_out = parse(main);
    let mut since: BTreeMap<&str, Result<BTreeMap<String, String>, String>> = BTreeMap::new();
    let mut set: BTreeMap<String, String> = BTreeMap::new();
    let mut carried = Vec::new();
    let mut notes = Vec::new();
    for (g, base) in GROUPS.iter().zip(&bases) {
        let jobs = g.jobs.join(", ");
        if !main_selects(g, &main_out) {
            continue;
        }
        let Some((head, run)) = base else {
            notes.push(format!(
                "carry: {jobs}: runs: no earlier run of this pull request passed it, or a newer one failed it"
            ));
            continue;
        };
        let delta = since.entry(head.as_str()).or_insert_with(|| {
            edges
                .since(head)
                .map(|l| parse(&l))
                .map_err(|e| format!("{e:#}"))
        });
        match delta {
            Err(why) => notes.push(format!(
                "carry: {jobs}: runs: the change since {} cannot be measured: {why}",
                short(head)
            )),
            Ok(d) if since_selects(g, d) => notes.push(format!(
                "carry: {jobs}: runs: the change since {}, green in run {run}, reaches it",
                short(head)
            )),
            Ok(d) => {
                for k in g.keys {
                    set.insert((*k).to_owned(), "false".to_owned());
                }
                for k in g.from_since {
                    let v = d.get(*k).cloned().unwrap_or_else(|| "false".to_owned());
                    set.insert((*k).to_owned(), v);
                }
                notes.push(format!(
                    "carry: {jobs}: carried: green on {} in run {run}, and the change since does not reach it",
                    short(head)
                ));
                carried.extend(g.jobs.iter().map(|job| Carried {
                    job,
                    head: head.clone(),
                    run: *run,
                }));
            }
        }
    }
    let mut lines: Vec<String> = main
        .iter()
        .map(|l| match l.split_once('=') {
            Some((k, _)) if set.contains_key(k) => format!("{k}={}", set[k]),
            _ => l.clone(),
        })
        .collect();
    lines.push(carried_line(&carried));
    Outcome {
        lines,
        carried,
        notes,
    }
}

/// A full commit id: forty lowercase hex digits.
pub(super) fn is_commit_id(s: &str) -> bool {
    s.len() == 40
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The completed pull request runs of one `workflow_runs` page. A run with another event, or with
/// no id or no full head commit id, is left out.
fn runs_from(page: &serde_json::Value) -> Result<Vec<Run>> {
    let list = page["workflow_runs"]
        .as_array()
        .context("the runs page has no workflow_runs list")?;
    Ok(list
        .iter()
        .filter(|r| r["event"] == "pull_request" && r["status"] == "completed")
        .filter_map(|r| {
            let head = r["head_sha"].as_str().filter(|h| is_commit_id(h))?;
            Some(Run {
                id: r["id"].as_u64()?,
                head: head.to_owned(),
                cancelled: r["conclusion"] == "cancelled",
            })
        })
        .collect())
}

/// One run's jobs from its `jobs` page; a page that holds fewer jobs than the run has is refused.
fn jobs_from(page: &serde_json::Value) -> Result<Vec<(String, Option<String>)>> {
    let list = page["jobs"]
        .as_array()
        .context("the jobs page has no jobs list")?;
    if page["total_count"].as_u64() != Some(list.len() as u64) {
        bail!(
            "the jobs page lists {} of {} jobs",
            list.len(),
            page["total_count"]
        );
    }
    list.iter()
        .map(|j| {
            let name = j["name"].as_str().context("a job has no name")?;
            Ok((name.to_owned(), j["conclusion"].as_str().map(str::to_owned)))
        })
        .collect()
}

/// The real edges: `gh api` with the job's token, and git in the checkout.
pub struct GitHub<'a> {
    pub root: &'a Path,
    pub pkgs: &'a Packages,
    /// `owner/name`.
    pub repo: String,
    /// The pull request's head branch.
    pub branch: String,
    /// The pull request's head commit.
    pub head: String,
    /// The commit main stands on in the tree under test.
    pub base: String,
}

/// One `gh api` GET with the job's token.
pub(super) fn gh_api(endpoint: &str, fields: &[String]) -> Result<serde_json::Value> {
    let mut cmd = Command::new("gh");
    cmd.args(["api", "-X", "GET", endpoint]);
    for f in fields {
        cmd.args(["-f", f]);
    }
    let out = cmd
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("NO_COLOR", "1")
        .output()
        .context("spawning gh api")?;
    if !out.status.success() {
        bail!(
            "gh api {endpoint} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    serde_json::from_slice(&out.stdout).with_context(|| format!("gh api {endpoint}"))
}

/// One page of the hosted gate's runs in `repo` (`owner/name`), filtered by `fields`.
pub(super) fn hosted_gate_runs(repo: &str, fields: &[String]) -> Result<serde_json::Value> {
    let file = HOSTED_GATE_WORKFLOW
        .rsplit('/')
        .next()
        .unwrap_or(HOSTED_GATE_WORKFLOW);
    gh_api(
        &format!("repos/{repo}/actions/workflows/{file}/runs"),
        fields,
    )
}

fn git_ok(root: &Path, args: &[&str]) -> Result<Option<bool>> {
    let status = Command::new("git")
        .args(args)
        .current_dir(root)
        .status()
        .with_context(|| format!("failed to spawn `git {}`", args.join(" ")))?;
    Ok(match status.code() {
        Some(0) => Some(true),
        Some(1) => Some(false),
        _ => None,
    })
}

/// Whether `commit`, a full commit id, is an ancestor of `of` in `root`, or `of` itself. The
/// checkout holds the whole history of the tree under test, so a commit that is not here is no
/// ancestor of it.
pub(super) fn is_ancestor(root: &Path, commit: &str, of: &str) -> Result<bool> {
    if !is_commit_id(commit) {
        return Ok(false);
    }
    let spec = format!("{commit}^{{commit}}");
    if git_ok(root, &["cat-file", "-e", &spec])? != Some(true) {
        return Ok(false);
    }
    git_ok(root, &["merge-base", "--is-ancestor", commit, of])?
        .with_context(|| format!("git merge-base --is-ancestor {commit} {of} failed"))
}

impl Edges for GitHub<'_> {
    fn runs(&self) -> Result<Vec<Run>> {
        let page = hosted_gate_runs(
            &self.repo,
            &[
                "event=pull_request".to_owned(),
                "status=completed".to_owned(),
                format!("branch={}", self.branch),
                format!("per_page={RUNS_LISTED}"),
            ],
        )?;
        runs_from(&page)
    }

    fn jobs(&self, run: u64) -> Result<Vec<(String, Option<String>)>> {
        let page = gh_api(
            &format!("repos/{}/actions/runs/{run}/jobs", self.repo),
            &["filter=latest".to_owned(), "per_page=100".to_owned()],
        )?;
        jobs_from(&page)
    }

    fn ancestor(&self, commit: &str) -> Result<bool> {
        is_ancestor(self.root, commit, &self.head)
    }

    /// The tree under test is the pull request merged into main. The earlier run's tree was the
    /// earlier head merged into main as main stood then, which no ref keeps. Every path a main
    /// commit touched since the earlier head's merge-base with main must show in the difference
    /// from the earlier head; one that does not means main changed it and changed it back, and
    /// the earlier run's tree there is not known.
    fn since(&self, commit: &str) -> Result<Vec<String>> {
        let changed = changed_paths(self.root, commit)?;
        let mb = ci_job::git(self.root, &["merge-base", commit, &self.base])?
            .with_context(|| format!("no merge-base between {commit} and {}", self.base))?;
        let range = format!("{mb}..{}", self.base);
        let touched = ci_job::git(
            self.root,
            &["log", "--format=", "--name-only", "--no-renames", &range],
        )?
        .with_context(|| format!("git log {range} failed"))?;
        let shown: BTreeSet<&str> = changed.iter().map(String::as_str).collect();
        if let Some(hidden) = touched
            .lines()
            .find(|p| !p.is_empty() && !shown.contains(p))
        {
            bail!(
                "main changed {hidden} since {} and changed it back",
                short(commit)
            );
        }
        let delta = delta_for(self.root, commit, self.pkgs, &changed);
        let p = plan_with(self.pkgs, &changed, READS, &delta, None);
        let rule = mac_rule(self.root, self.pkgs, Some(commit), &p, &changed);
        Ok(github_output(self.pkgs, &p, &rule))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{MacRule, plan};
    use super::*;

    /// A commit id made of one number.
    fn sha(n: u64) -> String {
        format!("{n:040x}")
    }

    fn run(id: u64, head: u64) -> Run {
        Run {
            id,
            head: sha(head),
            cancelled: false,
        }
    }

    /// The boolean outputs a case checks.
    const KEYS: [&str; 8] = [
        "lint",
        "test",
        "tauri_suites",
        "frontend_static",
        "frontend_unit",
        "deps_security",
        "mac_crates",
        "mac_in_nightly",
    ];

    /// Every job a main plan of a wide change selects.
    const ALL: &[&str] = &[
        "lint",
        "test",
        "tauri_suites",
        "frontend_static",
        "frontend_unit",
        "deps_security",
        "mac_crates",
    ];

    /// `--github-output` lines, in `github_output`'s order, with the named outputs `true`.
    fn out(on: &[&str]) -> Vec<String> {
        let b = |k: &str| on.contains(&k);
        let mut lines: Vec<String> = [
            "lint",
            "test",
            "tauri_suites",
            "frontend_static",
            "frontend_unit",
            "e2e",
            "deps_security",
        ]
        .iter()
        .map(|k| format!("{k}={}", b(k)))
        .collect();
        let tested = if b("test") { "hylla-core xtask" } else { "" };
        lines.push(format!("test_packages={tested}"));
        lines.push(format!("mac_crates={}", b("mac_crates")));
        let mac = if b("mac_crates") || b("mac_in_nightly") {
            "hylla-core"
        } else {
            ""
        };
        lines.push(format!("mac_packages={mac}"));
        lines.push(format!("mac_in_nightly={}", b("mac_in_nightly")));
        lines
    }

    /// The lines the real map gives for a change to `paths`.
    fn real(pkgs: &Packages, paths: &[&str]) -> Vec<String> {
        let paths: Vec<String> = paths.iter().map(|p| (*p).to_owned()).collect();
        github_output(pkgs, &plan(pkgs, &paths), &MacRule::Every)
    }

    /// Every job of a run with `conclusion`, but the named ones with theirs.
    fn jobs(conclusion: &str, except: &[(&str, &str)]) -> Vec<(String, Option<String>)> {
        GROUPS
            .iter()
            .flat_map(|g| g.names.iter().copied())
            .chain(["changes", "quick", "gate"])
            .map(|n| {
                let c = except
                    .iter()
                    .find(|(name, _)| *name == n)
                    .map_or(conclusion, |(_, c)| *c);
                (n.to_owned(), Some(c.to_owned()))
            })
            .collect()
    }

    #[derive(Default)]
    struct Fake {
        runs: Vec<Run>,
        runs_fail: bool,
        jobs: BTreeMap<u64, Vec<(String, Option<String>)>>,
        not_ancestors: BTreeSet<String>,
        since: BTreeMap<String, Result<Vec<String>, String>>,
    }

    impl Edges for Fake {
        fn runs(&self) -> Result<Vec<Run>> {
            if self.runs_fail {
                bail!("gh api failed: HTTP 502");
            }
            Ok(self.runs.clone())
        }
        fn jobs(&self, run: u64) -> Result<Vec<(String, Option<String>)>> {
            self.jobs
                .get(&run)
                .cloned()
                .with_context(|| format!("gh api failed for run {run}"))
        }
        fn ancestor(&self, commit: &str) -> Result<bool> {
            Ok(!self.not_ancestors.contains(commit))
        }
        fn since(&self, commit: &str) -> Result<Vec<String>> {
            match self.since.get(commit) {
                Some(Ok(lines)) => Ok(lines.clone()),
                Some(Err(why)) => bail!("{why}"),
                None => bail!("no plan since {commit}"),
            }
        }
    }

    /// One earlier run at `head`, its jobs, and the change since it.
    fn one(head: u64, run_jobs: Vec<(String, Option<String>)>, since: Vec<String>) -> Fake {
        Fake {
            runs: vec![run(1, head)],
            jobs: BTreeMap::from([(1, run_jobs)]),
            since: BTreeMap::from([(sha(head), Ok(since))]),
            ..Fake::default()
        }
    }

    const NOT_TESTS: &[&str] = &["lint", "frontend", "mac-crates", "mac-tauri"];
    const TESTS: &[&str] = &["rust-build", "lsp-tools", "rust-tests"];
    const EVERY: &[&str] = &[
        "lint",
        "rust-build",
        "lsp-tools",
        "rust-tests",
        "frontend",
        "mac-crates",
        "mac-tauri",
    ];

    struct Case {
        name: &'static str,
        fake: Fake,
        main: Vec<String>,
        /// The carried jobs, each with the commit it was green on.
        carried: Vec<(&'static str, u64)>,
        /// The outputs of [`KEYS`] that end `true`.
        on: Vec<&'static str>,
    }

    fn at(jobs: &[&'static str], head: u64) -> Vec<(&'static str, u64)> {
        jobs.iter().map(|j| (*j, head)).collect()
    }

    fn but(all: &[&'static str], left: &[&str]) -> Vec<&'static str> {
        all.iter().copied().filter(|k| !left.contains(k)).collect()
    }

    #[test]
    fn the_carry_runs_only_what_changed_since_a_green_earlier_run() {
        let pkgs = Packages::load(&crate::workspace_root().unwrap()).unwrap();
        let mut runs_10_skipped: Vec<Run> = (2..=11).map(|i| run(i, i)).collect();
        runs_10_skipped.push(run(1, 1));
        let mut jobs_10_skipped: BTreeMap<u64, _> = (2..=11)
            .map(|i| (i, jobs("success", &[("lint", "skipped")])))
            .collect();
        jobs_10_skipped.insert(1, jobs("success", &[]));
        let cases = vec![
            Case {
                name: "no earlier run",
                fake: Fake::default(),
                main: out(ALL),
                carried: vec![],
                on: ALL.to_vec(),
            },
            Case {
                name: "earlier all green, the fix reaches one job",
                fake: one(
                    1,
                    jobs("success", &[]),
                    out(&["frontend_unit", "deps_security"]),
                ),
                main: out(ALL),
                carried: at(&but(EVERY, &["frontend"]), 1),
                on: vec!["frontend_static", "frontend_unit", "deps_security"],
            },
            Case {
                name: "a job red earlier runs again",
                fake: one(1, jobs("success", &[("lint", "failure")]), out(&[])),
                main: out(ALL),
                carried: at(&but(EVERY, &["lint"]), 1),
                on: vec!["lint", "deps_security"],
            },
            Case {
                name: "a job skipped earlier was never judged",
                fake: one(1, jobs("success", &[("lint", "skipped")]), out(&[])),
                main: out(ALL),
                carried: at(&but(EVERY, &["lint"]), 1),
                on: vec!["lint", "deps_security"],
            },
            Case {
                name: "a job carried over one head is carried again over the next",
                fake: Fake {
                    runs: vec![run(1, 1), run(2, 2)],
                    jobs: BTreeMap::from([
                        (1, jobs("success", &[])),
                        (2, jobs("success", &[("lint", "skipped")])),
                    ]),
                    since: BTreeMap::from([(sha(1), Ok(out(&[]))), (sha(2), Ok(out(&[])))]),
                    ..Fake::default()
                },
                main: out(ALL),
                carried: [at(&["lint"], 1), at(&but(EVERY, &["lint"]), 2)].concat(),
                on: vec!["deps_security"],
            },
            Case {
                name: "a newer red outranks an older green",
                fake: Fake {
                    runs: vec![run(2, 2), run(1, 1)],
                    jobs: BTreeMap::from([
                        (1, jobs("success", &[])),
                        (2, jobs("success", &[("lint", "failure")])),
                    ]),
                    since: BTreeMap::from([(sha(2), Ok(out(&[])))]),
                    ..Fake::default()
                },
                main: out(ALL),
                carried: at(&but(EVERY, &["lint"]), 2),
                on: vec!["lint", "deps_security"],
            },
            Case {
                name: "a partial matrix: one red partition runs the whole test group",
                fake: one(
                    1,
                    jobs("success", &[("rust tests 3/6", "failure")]),
                    out(&[]),
                ),
                main: out(ALL),
                carried: at(NOT_TESTS, 1),
                on: vec!["test", "deps_security"],
            },
            Case {
                name: "a partial matrix: a partition missing from the run says nothing",
                fake: one(
                    1,
                    jobs("success", &[])
                        .into_iter()
                        .filter(|(n, _)| n != "rust tests 6/6")
                        .collect(),
                    out(&[]),
                ),
                main: out(ALL),
                carried: at(NOT_TESTS, 1),
                on: vec!["test", "deps_security"],
            },
            Case {
                name: "a partition cancelled with its run says nothing, an older green holds",
                fake: Fake {
                    runs: vec![
                        Run {
                            cancelled: true,
                            ..run(2, 2)
                        },
                        run(1, 1),
                    ],
                    jobs: BTreeMap::from([
                        (1, jobs("success", &[])),
                        (2, jobs("success", &[("rust tests 4/6", "cancelled")])),
                    ]),
                    since: BTreeMap::from([(sha(1), Ok(out(&[]))), (sha(2), Ok(out(&[])))]),
                    ..Fake::default()
                },
                main: out(ALL),
                carried: [
                    at(&["lint"], 2),
                    at(TESTS, 1),
                    at(&["frontend", "mac-crates", "mac-tauri"], 2),
                ]
                .concat(),
                on: vec!["deps_security"],
            },
            Case {
                name: "a partition cancelled in a run that went on (a time-out) is red",
                fake: one(
                    1,
                    jobs("success", &[("rust tests 2/6", "cancelled")]),
                    out(&[]),
                ),
                main: out(ALL),
                carried: at(NOT_TESTS, 1),
                on: vec!["test", "deps_security"],
            },
            Case {
                name: "main merged in between reaches a carried job",
                fake: one(1, jobs("success", &[]), out(&["test", "mac_crates"])),
                main: out(ALL),
                carried: at(&["lint", "frontend", "mac-tauri"], 1),
                on: vec!["test", "mac_crates", "deps_security"],
            },
            Case {
                name: "a force push: the earlier head is no ancestor",
                fake: Fake {
                    not_ancestors: BTreeSet::from([sha(1)]),
                    ..one(1, jobs("success", &[]), out(&[]))
                },
                main: out(ALL),
                carried: vec![],
                on: ALL.to_vec(),
            },
            Case {
                name: "a gate file changed since: xtask",
                fake: one(
                    1,
                    jobs("success", &[]),
                    real(&pkgs, &["xtask/src/gate_map.rs"]),
                ),
                main: out(ALL),
                carried: vec![],
                on: ALL.to_vec(),
            },
            Case {
                name: "a gate file changed since: the workflow",
                fake: one(
                    1,
                    jobs("success", &[]),
                    real(&pkgs, &[HOSTED_GATE_WORKFLOW]),
                ),
                main: out(ALL),
                carried: vec![],
                on: ALL.to_vec(),
            },
            Case {
                name: "a path the map cannot place changed since",
                fake: one(1, jobs("success", &[]), real(&pkgs, &["some/new/file"])),
                main: out(ALL),
                carried: vec![],
                on: ALL.to_vec(),
            },
            Case {
                name: "a docs change since, read by the real map, carries every job",
                fake: one(1, jobs("success", &[]), real(&pkgs, &["docs/notes.md"])),
                main: out(ALL),
                carried: at(EVERY, 1),
                on: vec!["deps_security"],
            },
            Case {
                name: "the runs read fails",
                fake: Fake {
                    runs_fail: true,
                    ..one(1, jobs("success", &[]), out(&[]))
                },
                main: out(ALL),
                carried: vec![],
                on: ALL.to_vec(),
            },
            Case {
                name: "a jobs read fails",
                fake: Fake {
                    jobs: BTreeMap::new(),
                    ..one(1, jobs("success", &[]), out(&[]))
                },
                main: out(ALL),
                carried: vec![],
                on: ALL.to_vec(),
            },
            Case {
                name: "the change since cannot be measured: main changed a file and back",
                fake: Fake {
                    since: BTreeMap::from([(
                        sha(1),
                        Err("main changed a and changed it back".to_owned()),
                    )]),
                    ..one(1, jobs("success", &[]), out(&[]))
                },
                main: out(ALL),
                carried: vec![],
                on: ALL.to_vec(),
            },
            Case {
                name: "a job the main plan leaves out is neither run nor carried",
                fake: one(1, jobs("success", &[]), out(&["test"])),
                main: out(&["lint", "deps_security"]),
                carried: at(&["lint"], 1),
                on: vec!["deps_security"],
            },
            Case {
                name: "the walk reads at most RUNS_READ ancestor runs",
                fake: Fake {
                    runs: runs_10_skipped,
                    jobs: jobs_10_skipped,
                    since: BTreeMap::from([(sha(11), Ok(out(&[])))]),
                    ..Fake::default()
                },
                main: out(ALL),
                carried: at(&but(EVERY, &["lint"]), 11),
                on: vec!["lint", "deps_security"],
            },
            Case {
                name: "a carried macOS job leaves to the nightly what the change since leaves there",
                fake: one(1, jobs("success", &[]), out(&["mac_in_nightly"])),
                main: out(ALL),
                carried: at(EVERY, 1),
                on: vec!["deps_security", "mac_in_nightly"],
            },
        ];
        assert_eq!(RUNS_READ, 10, "the walk case counts on ten runs");
        for case in cases {
            let o = carry(&case.fake, &case.main);
            let mut got: Vec<(&str, String)> =
                o.carried.iter().map(|c| (c.job, c.head.clone())).collect();
            let mut want: Vec<(&str, String)> =
                case.carried.iter().map(|(j, h)| (*j, sha(*h))).collect();
            got.sort();
            want.sort();
            assert_eq!(got, want, "{}: carried; notes {:?}", case.name, o.notes);
            let lines = parse(&o.lines);
            for k in KEYS {
                assert_eq!(
                    lines[k] == "true",
                    case.on.contains(&k),
                    "{}: {k}; notes {:?}",
                    case.name,
                    o.notes
                );
            }
            let main = parse(&case.main);
            for k in ["test_packages", "mac_packages", "e2e"] {
                assert_eq!(lines[k], main[k], "{}: {k} is the main plan's", case.name);
            }
            assert_eq!(
                o.lines.last(),
                Some(&carried_line(&o.carried)),
                "{}: the carried line closes the output",
                case.name
            );
            assert_eq!(o.lines.len(), case.main.len() + 1, "{}", case.name);
        }
    }

    /// The carried line is what the gate job splits: `<job>:<commit>:<run>`, space-separated.
    #[test]
    fn the_carried_line_names_each_job_its_commit_and_its_run() {
        let c = vec![
            Carried {
                job: "lint",
                head: sha(1),
                run: 7,
            },
            Carried {
                job: "mac-tauri",
                head: sha(2),
                run: 9,
            },
        ];
        assert_eq!(
            carried_line(&c),
            format!("carried=lint:{}:7 mac-tauri:{}:9", sha(1), sha(2))
        );
        assert_eq!(carried_line(&[]), "carried=");
    }

    /// Only completed pull request runs with an id and a full head commit id are read; a jobs page
    /// that lists fewer jobs than the run has is refused, so a partial read never reads as green.
    #[test]
    fn the_api_pages_are_read_strictly() {
        let page = serde_json::json!({"workflow_runs": [
            {"id": 3, "head_sha": sha(3), "event": "pull_request", "status": "completed", "conclusion": "cancelled"},
            {"id": 4, "head_sha": sha(4), "event": "push", "status": "completed", "conclusion": "success"},
            {"id": 5, "head_sha": "abc", "event": "pull_request", "status": "completed", "conclusion": "success"},
            {"id": 6, "head_sha": sha(6), "event": "pull_request", "status": "in_progress", "conclusion": null},
            {"head_sha": sha(7), "event": "pull_request", "status": "completed", "conclusion": "success"},
            {"id": 8, "head_sha": sha(8), "event": "pull_request", "status": "completed", "conclusion": "failure"}
        ]});
        let read: Vec<(u64, bool)> = runs_from(&page)
            .unwrap()
            .iter()
            .map(|r| (r.id, r.cancelled))
            .collect();
        assert_eq!(read, vec![(3, true), (8, false)]);
        assert!(runs_from(&serde_json::json!({"message": "Not Found"})).is_err());
        let whole = serde_json::json!({"total_count": 2, "jobs": [
            {"name": "lint", "conclusion": "success"},
            {"name": "gate", "conclusion": null}
        ]});
        assert_eq!(
            jobs_from(&whole).unwrap(),
            vec![
                ("lint".to_owned(), Some("success".to_owned())),
                ("gate".to_owned(), None)
            ]
        );
        let partial = serde_json::json!({"total_count": 3, "jobs": [
            {"name": "lint", "conclusion": "success"}
        ]});
        assert!(jobs_from(&partial).is_err());
        assert!(is_commit_id(&sha(1)));
        assert!(!is_commit_id("HEAD"));
        assert!(!is_commit_id(&"A".repeat(40)));
    }

    /// Each top-level job of the workflow by id, with its lines up to the next job.
    fn job_blocks(yml: &str) -> BTreeMap<String, String> {
        let jobs = &yml[yml.find("\njobs:\n").expect("the workflow has jobs")..];
        let mut blocks: BTreeMap<String, String> = BTreeMap::new();
        let mut current: Option<String> = None;
        for line in jobs.lines() {
            let header = line
                .strip_prefix("    ")
                .and_then(|l| l.strip_suffix(':'))
                .filter(|l| !l.is_empty() && !l.starts_with(' ') && !l.starts_with('#'));
            if let Some(id) = header {
                current = Some(id.to_owned());
                blocks.insert(id.to_owned(), String::new());
            } else if let Some(block) = current.as_ref().and_then(|id| blocks.get_mut(id)) {
                block.push_str(line);
                block.push('\n');
            }
        }
        blocks
    }

    /// The job ids one job's `needs:` names.
    fn needs(block: &str) -> BTreeSet<String> {
        block
            .lines()
            .find_map(|l| l.trim().strip_prefix("needs:"))
            .map(|n| {
                n.trim()
                    .trim_start_matches('[')
                    .trim_end_matches(']')
                    .split(',')
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The groups are the workflow's own jobs and names; a group needs nothing outside itself but
    /// `changes`; every other job is one of the three never carried; and the workflow passes
    /// `--carry` with the read it needs and prints what was carried.
    #[test]
    fn the_groups_match_the_hosted_gate_workflow() {
        let root = crate::workspace_root().unwrap();
        let yml = std::fs::read_to_string(root.join(HOSTED_GATE_WORKFLOW)).unwrap();
        let blocks = job_blocks(&yml);
        let never = ["changes", "quick", "gate"];
        let gate_needs = needs(&blocks["gate"]);
        let mut grouped: BTreeSet<&str> = BTreeSet::new();
        for g in GROUPS {
            for job in g.jobs {
                assert!(grouped.insert(job), "{job} is in two groups");
                let block = blocks.get(*job).unwrap_or_else(|| panic!("no job {job}"));
                for n in needs(block) {
                    assert!(
                        n == "changes" || g.jobs.contains(&n.as_str()),
                        "{job} needs {n}, outside its carry group"
                    );
                }
                assert!(gate_needs.contains(*job), "gate does not need {job}");
            }
            for key in g.keys.iter().chain(g.from_since) {
                let line = format!("{key}: ${{{{ steps.plan.outputs.{key} }}}}");
                assert!(
                    blocks["changes"].contains(&line),
                    "changes does not output {key}"
                );
            }
            for name in g.names {
                let found = if name.starts_with("rust tests ") {
                    blocks["rust-tests"].contains("name: rust tests ${{ matrix.partition }}/6")
                } else {
                    let line = format!("name: {name}\n");
                    g.jobs.iter().any(|j| blocks[*j].contains(&line))
                };
                assert!(found, "no job is named {name}");
            }
        }
        assert!(blocks["rust-tests"].contains("partition: [1, 2, 3, 4, 5, 6]"));
        for (id, block) in &blocks {
            assert!(
                grouped.contains(id.as_str()) != never.contains(&id.as_str()),
                "{id} must be in exactly one carry group or one of {never:?}"
            );
            for n in needs(block) {
                assert!(blocks.contains_key(&n), "{id} needs {n}, no such job");
            }
        }
        let changes = &blocks["changes"];
        assert!(
            changes.contains("actions: read"),
            "changes cannot read earlier runs"
        );
        assert!(changes.contains("carried: ${{ steps.plan.outputs.carried }}"));
        assert!(changes.contains("--carry \"$HEAD_SHA\""));
        assert!(changes.contains("GH_TOKEN: ${{ github.token }}"));
        let gate = &blocks["gate"];
        assert!(gate.contains("CARRIED: ${{ needs.changes.outputs.carried }}"));
        assert!(gate.contains("GITHUB_STEP_SUMMARY"));
    }
}
