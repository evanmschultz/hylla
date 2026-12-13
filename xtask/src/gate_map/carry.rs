//! The hosted gate's carry: on a pull request, a job that passed on an earlier head of the same
//! pull request does not run again when nothing it reads changed since.
//!
//! `gate-plan --github-output --event pull_request --base <base> --carry <head>` plans the change
//! against main (the main plan), then reads the hosted gate's completed pull request runs of the
//! branch on GitHub, newest first, and keeps only those whose head is an ancestor of `<head>`. For
//! each carry group ([`GROUPS`]: hosted jobs that pass or fail together, or one half of a job whose
//! steps the plan selects one by one) it walks back over at most [`RUNS_READ`] of them. A run where
//! every job of the group, and its step when it has one, concluded `success` gives the group its
//! base. A run where one of them failed ends the walk with none. A run where the group was skipped,
//! missing, or cancelled together with its run says nothing about it, so the walk goes on: that is
//! how a job carried over one head is carried again over the next.
//!
//! A pass gives no base, and ends the walk, in two more cases. A run on a later attempt than its
//! first: the job may be green only on a rerun, and the landing names every rerun, so a carry
//! never hides one. A group with a job whose verdict depends on the UTC date
//! ([`gate_stamp::DATED`]: lint fails an advisory ignore whose `ignoreUntil` has come), when the
//! run did not start on today's UTC date or its start cannot be read.
//!
//! A group with a base is carried when the main plan selects it and the plan of the change since
//! the base ([`Edges::since`]) does not. Its selection outputs become `false`, so its jobs or its
//! step are skipped, and the `carried` output names each of its jobs, or its half, with the base and
//! the run. A group the change since its base reaches runs with the main plan's values, its whole
//! pull request scope.
//!
//! Why the change since the base is enough: the base run judged the group on its scope then; a
//! path that widens today's scope differs from main either in that run's tree, where it widened
//! that run's scope too, or since, where it reaches the group now. A path the map cannot place, a
//! workflow file or xtask selects every job ([`super::RULES`]), so a change to the gate itself
//! carries nothing. The packages the test partitions and mac-crates ran in the base run
//! (`test_packages`, `mac_packages`), and whether mac-crates ran the session hand-over's tests
//! (`mac_handover`), are not read back: that run's merged tree is kept by no ref,
//! so its plan cannot be made again. The carry relies on the argument above for them: a package in
//! today's scope and not in that run's was reached by a path that changed since, and the change
//! since then selects its group. A hand-over file changed since the base need not hold macOS
//! code, so mac-crates also reads `mac_handover` from the change since ([`Group::since_keys`]):
//! true there, the job runs with the main plan's values, its hand-over tests included. `quick`
//! is never carried: its dependency scans judge advisories that change with the world, not with
//! the files, and the job takes about a minute. Nor is `docs`: it reads `test_packages`, which a
//! carry never changes, so it runs whenever the main plan reaches a package and its verdict needs
//! no earlier run.
//!
//! Any doubt carries nothing it touches, and the group runs as the main plan says: no run, a
//! failed or partial API read, a base that is not an ancestor (a force push), a tree under test
//! that is not the pull request's head merged into main, a change since the base that cannot be
//! measured.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

use super::{
    HOSTED_GATE_WORKFLOW, Packages, READS, Target, changed_paths, delta_for, github_output,
    hosted_mac_paths, mac_rule, plan_with, short,
};
use crate::{ci_job, gate_stamp};

/// Hosted jobs that are carried together, read off the workflow.
pub struct Group {
    /// The job ids, as the gate job's `needs` names them.
    pub jobs: &'static [&'static str],
    /// The jobs' names as GitHub lists a run's jobs, but the matrix job of [`Group::parts`].
    pub names: &'static [&'static str],
    /// For a matrix job split into hashed parts, named `<this> <k>/<n>`: the plan picks `n` for
    /// each run, so the group needs every part of that run's split, `1/n` to `n/n`.
    pub parts: Option<&'static str>,
    /// The `gate-plan` outputs that select the group; any one `true` selects it.
    pub keys: &'static [&'static str],
    /// More outputs that, `true` in the plan of the change since the base, stop the carry; the
    /// main plan's selection does not read them.
    pub since_keys: &'static [&'static str],
    /// Outputs a carried group takes from the plan of the change since its base.
    pub from_since: &'static [&'static str],
    /// For one half of a job whose steps the plan selects one by one: the step's name, which
    /// must have concluded `success` in the base run, and the name the `carried` line gives it.
    pub step: Option<(&'static str, &'static str)>,
}

/// Every carried group. `rust-build` and `lsp-tools` make what the test parts need, so the
/// three are one group, carried only when both and every part passed. `frontend` runs its static step
/// and its unit step by two outputs, so each step is a group of its own: a green job may have
/// run only one of them. `changes`, `quick`, `docs` and `gate` are never carried.
pub const GROUPS: &[Group] = &[
    Group {
        jobs: &["lint"],
        names: &["lint"],
        parts: None,
        keys: &["lint"],
        since_keys: &[],
        from_since: &[],
        step: None,
    },
    Group {
        jobs: &["rust-build", "lsp-tools", "rust-tests"],
        names: &["rust build", "lsp tools"],
        parts: Some("rust tests"),
        keys: &["test"],
        since_keys: &[],
        from_since: &[],
        step: None,
    },
    Group {
        jobs: &["frontend"],
        names: &["frontend"],
        parts: None,
        keys: &["frontend_static"],
        since_keys: &[],
        from_since: &[],
        step: Some(("Frontend static", "frontend-static")),
    },
    Group {
        jobs: &["frontend"],
        names: &["frontend"],
        parts: None,
        keys: &["frontend_unit"],
        since_keys: &[],
        from_since: &[],
        step: Some(("Frontend unit", "frontend-unit")),
    },
    // A carried macOS job leaves to the nightly what the change since its base leaves there.
    Group {
        jobs: &["mac-crates"],
        names: &["mac crates"],
        parts: None,
        keys: &["mac_crates"],
        // A base run may have left the hand-over's tests out.
        since_keys: &["mac_handover"],
        from_since: &["mac_in_nightly"],
        step: None,
    },
    Group {
        jobs: &["mac-tauri"],
        names: &["mac tauri"],
        parts: None,
        keys: &["tauri_suites"],
        since_keys: &[],
        from_since: &[],
        step: None,
    },
];

impl Group {
    /// The names the `carried` line and the notes give the group.
    fn carried_as(&self) -> Vec<&'static str> {
        match self.step {
            Some((_, half)) => vec![half],
            None => self.jobs.to_vec(),
        }
    }

    /// One of its jobs is judged on the date as well as the tree.
    fn dated(&self) -> bool {
        self.jobs.iter().any(|j| gate_stamp::DATED.contains(j))
    }
}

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
    /// The run's attempt; `None` when the page does not give it.
    pub attempt: Option<u64>,
    /// The UTC date its latest attempt started, as days since 1970-01-01; `None` when the page
    /// does not give it in GitHub's `YYYY-MM-DDTHH:MM:SSZ` form.
    pub started_day: Option<i64>,
}

/// One job of a run, as the jobs API lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub name: String,
    pub conclusion: Option<String>,
    /// Each step's name and conclusion; a step its `if:` left out concludes `skipped`.
    pub steps: Vec<(String, Option<String>)>,
}

/// What the carry reads beyond the main plan: GitHub's runs and jobs, git, and the clock.
pub trait Edges {
    /// The completed pull request runs of the hosted gate on the pull request's branch.
    fn runs(&self) -> Result<Vec<Run>>;
    /// The latest attempt's jobs of one run.
    fn jobs(&self, run: u64) -> Result<Vec<Job>>;
    /// Whether `commit` is an ancestor of the pull request's head, or its own head.
    fn ancestor(&self, commit: &str) -> Result<bool>;
    /// The `--github-output` lines of the change from `commit` to the tree under test.
    fn since(&self, commit: &str) -> Result<Vec<String>>;
    /// Today's UTC date, as days since 1970-01-01.
    fn today(&self) -> Result<i64>;
}

/// One carried job, or half of one: not selected in this run, green on `head` in run `run`.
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

/// The conclusion of the job `name` in one run, or of its `step` when the group judges one, as
/// a verdict: a job that did not pass is judged on itself before its step is read.
fn judge(conclusion: Option<&str>, cancelled: bool) -> Verdict {
    match conclusion {
        Some("success") => Verdict::Green,
        None | Some("skipped") => Verdict::Unjudged,
        Some("cancelled") if cancelled => Verdict::Unjudged,
        Some(_) => Verdict::Red,
    }
}

/// The group's verdict in one run, from its jobs and its step.
fn verdict(g: &Group, run: &Run, jobs: &[Job]) -> Verdict {
    let mut green = true;
    for name in g.names {
        let job = jobs.iter().find(|j| j.name == *name);
        let mut v = judge(job.and_then(|j| j.conclusion.as_deref()), run.cancelled);
        if let (Verdict::Green, Some((step, _)), Some(job)) = (&v, g.step, job) {
            let c = job
                .steps
                .iter()
                .find(|(n, _)| n == step)
                .and_then(|(_, c)| c.as_deref());
            v = judge(c, run.cancelled);
        }
        match v {
            Verdict::Green => {}
            Verdict::Unjudged => green = false,
            Verdict::Red => return Verdict::Red,
        }
    }
    if let Some(prefix) = g.parts {
        match parts_verdict(prefix, run, jobs) {
            Verdict::Green => {}
            Verdict::Unjudged => green = false,
            Verdict::Red => return Verdict::Red,
        }
    }
    if green {
        Verdict::Green
    } else {
        Verdict::Unjudged
    }
}

/// The verdict of the matrix job named `<prefix> <k>/<n>` in one run: red when any part is red,
/// green only when every part of one split, `1/n` to `n/n`, passed.
fn parts_verdict(prefix: &str, run: &Run, jobs: &[Job]) -> Verdict {
    let mut seen: BTreeSet<(u32, u32)> = BTreeSet::new();
    let mut green = true;
    for job in jobs {
        let Some(rest) = job
            .name
            .strip_prefix(prefix)
            .and_then(|r| r.strip_prefix(' '))
        else {
            continue;
        };
        match judge(job.conclusion.as_deref(), run.cancelled) {
            Verdict::Green => {}
            Verdict::Unjudged => green = false,
            Verdict::Red => return Verdict::Red,
        }
        let part = rest
            .split_once('/')
            .and_then(|(k, n)| Some((k.parse().ok()?, n.parse().ok()?)));
        match part {
            Some(part) => {
                seen.insert(part);
            }
            None => green = false,
        }
    }
    let whole = seen
        .first()
        .is_some_and(|&(_, n)| seen.iter().copied().eq((1..=n).map(|k| (k, n))));
    if green && whole {
        Verdict::Green
    } else {
        Verdict::Unjudged
    }
}

/// Each group's base, in [`GROUPS`] order: the newest ancestor run where it passed, on the first
/// attempt and, for a dated group, on today's UTC date, unless a newer run failed it. Without
/// one, why.
fn bases(edges: &dyn Edges) -> Result<Vec<Result<(String, u64), String>>> {
    let mut runs = edges.runs()?;
    runs.sort_by_key(|r| std::cmp::Reverse(r.id));
    let today = edges.today().map_err(|e| format!("{e:#}"));
    let mut found: Vec<Option<Result<(String, u64), String>>> = vec![None; GROUPS.len()];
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
                Verdict::Green if run.attempt != Some(1) => {
                    *slot = Some(Err(format!(
                        "run {} passed it on attempt {}, not its first; a rerun is never carried",
                        run.id,
                        run.attempt
                            .map_or_else(|| "unknown".to_owned(), |a| a.to_string())
                    )));
                }
                Verdict::Green if g.dated() => {
                    *slot = Some(match (&today, run.started_day) {
                        (Ok(t), Some(d)) if *t == d => Ok((run.head.clone(), run.id)),
                        (Err(why), _) => Err(format!(
                            "its verdict depends on the date, and today's cannot be read: {why}"
                        )),
                        (Ok(_), Some(_)) => Err(format!(
                            "its verdict depends on the date, and run {} started on an earlier UTC day",
                            run.id
                        )),
                        (Ok(_), None) => Err(format!(
                            "its verdict depends on the date, and run {} has no readable start time",
                            run.id
                        )),
                    });
                }
                Verdict::Green => *slot = Some(Ok((run.head.clone(), run.id))),
                Verdict::Red => *slot = Some(Err(format!("run {} failed it", run.id))),
                Verdict::Unjudged => {}
            }
        }
    }
    Ok(found
        .into_iter()
        .map(|f| {
            f.unwrap_or_else(|| Err("no earlier run of this pull request passed it".to_owned()))
        })
        .collect())
}

pub(super) fn parse(lines: &[String]) -> BTreeMap<String, String> {
    lines
        .iter()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
}

/// The main plan selects the group: one of its outputs is `true`.
pub(super) fn main_selects(g: &Group, out: &BTreeMap<String, String>) -> bool {
    g.keys
        .iter()
        .any(|k| out.get(*k).is_some_and(|v| v == "true"))
}

/// The change since a base reaches the group: one of its outputs, or of its `since_keys`, is not
/// `false`, a missing one included.
pub(super) fn since_selects(g: &Group, out: &BTreeMap<String, String>) -> bool {
    g.keys
        .iter()
        .chain(g.since_keys)
        .any(|k| out.get(*k).is_none_or(|v| v != "false"))
}

/// The `carried` output line: `<job>:<head>:<run>` for each carried job, space-separated.
pub(super) fn carried_line(carried: &[Carried]) -> String {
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
        let jobs = g.carried_as().join(", ");
        if !main_selects(g, &main_out) {
            continue;
        }
        let (head, run) = match base {
            Ok(b) => b,
            Err(why) => {
                notes.push(format!("carry: {jobs}: runs: {why}"));
                continue;
            }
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
                carried.extend(g.carried_as().into_iter().map(|job| Carried {
                    job,
                    head: head.clone(),
                    run: *run,
                }));
            }
        }
    }
    let mut lines = with_values(main, &set);
    lines.push(carried_line(&carried));
    Outcome {
        lines,
        carried,
        notes,
    }
}

/// `main`'s lines with each output `set` names given its value there.
pub(super) fn with_values(main: &[String], set: &BTreeMap<String, String>) -> Vec<String> {
    main.iter()
        .map(|l| match l.split_once('=') {
            Some((k, _)) if set.contains_key(k) => format!("{k}={}", set[k]),
            _ => l.clone(),
        })
        .collect()
}

/// A full commit id: forty lowercase hex digits.
pub(super) fn is_commit_id(s: &str) -> bool {
    s.len() == 40
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The UTC date of a GitHub time stamp, `YYYY-MM-DDTHH:MM:SSZ`, as days since 1970-01-01; `None`
/// for any other form or a date that does not exist.
pub(super) fn utc_day(stamp: &str) -> Option<i64> {
    let shaped = stamp.len() == 20
        && stamp.bytes().enumerate().all(|(i, c)| match i {
            4 | 7 => c == b'-',
            10 => c == b'T',
            13 | 16 => c == b':',
            19 => c == b'Z',
            _ => c.is_ascii_digit(),
        });
    if !shaped {
        return None;
    }
    let y: i64 = stamp[0..4].parse().ok()?;
    let m: u32 = stamp[5..7].parse().ok()?;
    let d: u32 = stamp[8..10].parse().ok()?;
    let day = crate::gate_stamp::days_from_civil(y, m, d);
    let secs = u64::try_from(day).ok()?.checked_mul(86_400)?;
    (gate_stamp::civil(secs) == (y, i64::from(m), i64::from(d))).then_some(day)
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
                attempt: r["run_attempt"].as_u64(),
                started_day: r["run_started_at"].as_str().and_then(utc_day),
            })
        })
        .collect())
}

/// One run's jobs from its `jobs` page; a page that holds fewer jobs than the run has is refused.
pub(super) fn jobs_from(page: &serde_json::Value) -> Result<Vec<Job>> {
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
            let steps = j["steps"]
                .as_array()
                .map(|s| {
                    s.iter()
                        .filter_map(|s| {
                            let n = s["name"].as_str()?;
                            Some((n.to_owned(), s["conclusion"].as_str().map(str::to_owned)))
                        })
                        .collect()
                })
                .unwrap_or_default();
            Ok(Job {
                name: name.to_owned(),
                conclusion: j["conclusion"].as_str().map(str::to_owned),
                steps,
            })
        })
        .collect()
}

/// The real edges: `gh api` with the job's token, git in the checkout, and the system clock.
pub struct GitHub<'a> {
    pub root: &'a Path,
    pub pkgs: &'a Packages,
    /// `owner/name`.
    pub repo: String,
    /// The pull request's head branch.
    pub branch: String,
    /// The pull request's head commit.
    pub head: String,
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

/// The paths that differ between `commit`, an earlier head of the pull request, and the tree under
/// test, HEAD: the pull request's head `pr_head` merged into main.
///
/// The earlier run's tree was `commit` merged into main as main stood then, which no ref keeps.
/// Main stood then on its first-parent chain from HEAD's first parent back to its merge-base with
/// `commit`. Every path a commit of that chain changed, each against its first parent as main
/// took it, a merge's own resolution included, must show in the difference from `commit`; one
/// that does not means main changed it and changed it back, and the earlier run's tree there is
/// not known. A HEAD that is not `pr_head` merged into one first parent is not measured.
pub(super) fn changed_since(root: &Path, commit: &str, pr_head: &str) -> Result<Vec<String>> {
    let parents = ci_job::git(root, &["rev-list", "--parents", "-n", "1", "HEAD"])?
        .context("git rev-list --parents HEAD failed")?;
    let main_end = match parents.split_whitespace().collect::<Vec<_>>()[..] {
        [_, first, second] if second == pr_head => first.to_owned(),
        _ => bail!(
            "HEAD is not the pull request's head {} merged into main",
            short(pr_head)
        ),
    };
    let changed = changed_paths(root, commit)?;
    let mb = ci_job::git(root, &["merge-base", commit, &main_end])?
        .with_context(|| format!("no merge-base between {commit} and {main_end}"))?;
    let range = format!("{mb}..{main_end}");
    let touched = ci_job::git(
        root,
        &[
            "log",
            "--first-parent",
            "--diff-merges=first-parent",
            "--format=",
            "--name-only",
            "--no-renames",
            &range,
        ],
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
    Ok(changed)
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

    fn jobs(&self, run: u64) -> Result<Vec<Job>> {
        run_jobs(&self.repo, run)
    }

    fn ancestor(&self, commit: &str) -> Result<bool> {
        is_ancestor(self.root, commit, &self.head)
    }

    fn since(&self, commit: &str) -> Result<Vec<String>> {
        let changed = changed_since(self.root, commit, &self.head)?;
        let delta = delta_for(self.root, commit, self.pkgs, &changed);
        let p = plan_with(self.pkgs, &changed, READS, &delta, None, Target::Hosted);
        let rule = mac_rule(
            self.root,
            self.pkgs,
            Some(commit),
            &p,
            &hosted_mac_paths(&changed),
        );
        github_output(self.root, self.pkgs, &p, &rule)
    }

    fn today(&self) -> Result<i64> {
        utc_today()
    }
}

/// The latest attempt's jobs of run `run` in `repo` (`owner/name`), read whole.
pub(super) fn run_jobs(repo: &str, run: u64) -> Result<Vec<Job>> {
    let page = gh_api(
        &format!("repos/{repo}/actions/runs/{run}/jobs"),
        &["filter=latest".to_owned(), "per_page=100".to_owned()],
    )?;
    jobs_from(&page)
}

/// Today's UTC date by the system clock, as days since 1970-01-01.
pub(super) fn utc_today() -> Result<i64> {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .context("the system clock is before the epoch")?
        .as_secs();
    i64::try_from(secs / 86_400).context("the clock is past any date")
}

#[cfg(test)]
mod tests {
    use super::super::plan;
    use super::*;

    /// A commit id made of one number.
    fn sha(n: u64) -> String {
        format!("{n:040x}")
    }

    /// The UTC day the fake clock reads.
    const TODAY: i64 = 20_000;

    /// A run on its first attempt, started today.
    fn run(id: u64, head: u64) -> Run {
        Run {
            id,
            head: sha(head),
            cancelled: false,
            attempt: Some(1),
            started_day: Some(TODAY),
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
        let selection = super::super::hosted_tests(tested, b("test")).unwrap();
        lines.push(format!("test_parts={}", selection.parts));
        lines.push(format!("archive_packages={}", selection.archive));
        lines.push(format!("test_filter={}", selection.filter));
        lines.push(format!("test_packages={tested}"));
        lines.push(format!("mac_crates={}", b("mac_crates")));
        let mac = if b("mac_crates") || b("mac_in_nightly") {
            "hylla-core"
        } else {
            ""
        };
        lines.push(format!("mac_packages={mac}"));
        lines.push(format!("mac_in_nightly={}", b("mac_in_nightly")));
        lines.push(format!("mac_handover={}", b("mac_handover")));
        lines
    }

    /// The lines the real map gives for a change to `paths` under the local plan, with the macOS
    /// rule over those paths, read in the working tree. `GitHub`'s `since` plans the hosted way;
    /// the two agree for every path that is not a local tool.
    fn real(pkgs: &Packages, paths: &[&str]) -> Vec<String> {
        let paths: Vec<String> = paths.iter().map(|p| (*p).to_owned()).collect();
        let root = crate::workspace_root().expect("the test binary runs inside the workspace");
        let p = plan(pkgs, &paths);
        let rule = mac_rule(&root, pkgs, None, &p, &paths);
        github_output(&root, pkgs, &p, &rule).unwrap()
    }

    /// Every job of a run with `conclusion`, but the named ones with theirs. A job split into
    /// parts runs as six. A job whose steps a group judges has those steps, each `success`.
    fn jobs(conclusion: &str, except: &[(&str, &str)]) -> Vec<Job> {
        let names: BTreeSet<String> = GROUPS
            .iter()
            .flat_map(|g| g.names.iter().map(|n| (*n).to_owned()))
            .chain(GROUPS.iter().filter_map(|g| g.parts).flat_map(|p| {
                let n = super::super::HOSTED_TEST_PARTS;
                (1..=n).map(move |k| format!("{p} {k}/{n}"))
            }))
            .chain(["changes", "quick", "gate"].map(str::to_owned))
            .collect();
        names
            .into_iter()
            .map(|n| {
                let c = except
                    .iter()
                    .find(|(name, _)| *name == n)
                    .map_or(conclusion, |(_, c)| *c);
                let steps = GROUPS
                    .iter()
                    .filter(|g| g.names.contains(&n.as_str()))
                    .filter_map(|g| g.step)
                    .map(|(s, _)| (s.to_owned(), Some("success".to_owned())))
                    .collect();
                Job {
                    name: n,
                    conclusion: Some(c.to_owned()),
                    steps,
                }
            })
            .collect()
    }

    /// `run_jobs` with the test parts split as one part, concluded `conclusion`.
    fn one_part(run_jobs: Vec<Job>, conclusion: &str) -> Vec<Job> {
        let mut out: Vec<Job> = run_jobs
            .into_iter()
            .filter(|j| !j.name.starts_with("rust tests "))
            .collect();
        out.push(Job {
            name: "rust tests 1/1".to_owned(),
            conclusion: Some(conclusion.to_owned()),
            steps: vec![],
        });
        out
    }

    /// `run_jobs` with the step `step` of every job concluded `conclusion`.
    fn with_step(mut run_jobs: Vec<Job>, step: &str, conclusion: &str) -> Vec<Job> {
        for j in &mut run_jobs {
            for (n, c) in &mut j.steps {
                if n == step {
                    *c = Some(conclusion.to_owned());
                }
            }
        }
        run_jobs
    }

    #[derive(Default)]
    struct Fake {
        runs: Vec<Run>,
        runs_fail: bool,
        jobs: BTreeMap<u64, Vec<Job>>,
        not_ancestors: BTreeSet<String>,
        since: BTreeMap<String, Result<Vec<String>, String>>,
        clock_fails: bool,
    }

    impl Edges for Fake {
        fn runs(&self) -> Result<Vec<Run>> {
            if self.runs_fail {
                bail!("gh api failed: HTTP 502");
            }
            Ok(self.runs.clone())
        }
        fn jobs(&self, run: u64) -> Result<Vec<Job>> {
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
        fn today(&self) -> Result<i64> {
            if self.clock_fails {
                bail!("no clock");
            }
            Ok(TODAY)
        }
    }

    /// One earlier run at `head`, its jobs, and the change since it.
    fn one(head: u64, run_jobs: Vec<Job>, since: Vec<String>) -> Fake {
        Fake {
            runs: vec![run(1, head)],
            jobs: BTreeMap::from([(1, run_jobs)]),
            since: BTreeMap::from([(sha(head), Ok(since))]),
            ..Fake::default()
        }
    }

    const NOT_TESTS: &[&str] = &[
        "lint",
        "frontend-static",
        "frontend-unit",
        "mac-crates",
        "mac-tauri",
    ];
    const TESTS: &[&str] = &["rust-build", "lsp-tools", "rust-tests"];
    const EVERY: &[&str] = &[
        "lint",
        "rust-build",
        "lsp-tools",
        "rust-tests",
        "frontend-static",
        "frontend-unit",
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
                carried: at(&but(EVERY, &["frontend-unit"]), 1),
                on: vec!["frontend_unit", "deps_security"],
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
                        .filter(|j| j.name != "rust tests 6/6")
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
                    at(
                        &[
                            "frontend-static",
                            "frontend-unit",
                            "mac-crates",
                            "mac-tauri",
                        ],
                        2,
                    ),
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
                name: "a run split in one part carries the test group as six do",
                fake: one(1, one_part(jobs("success", &[]), "success"), out(&[])),
                main: out(ALL),
                carried: at(EVERY, 1),
                on: vec!["deps_security"],
            },
            Case {
                name: "a red part of a one-part split runs the whole test group",
                fake: one(1, one_part(jobs("success", &[]), "failure"), out(&[])),
                main: out(ALL),
                carried: at(NOT_TESTS, 1),
                on: vec!["test", "deps_security"],
            },
            Case {
                name: "parts of two splits are no whole split",
                fake: one(
                    1,
                    jobs("success", &[])
                        .into_iter()
                        .filter(|j| j.name != "rust tests 6/6")
                        .chain(one_part(vec![], "success"))
                        .collect(),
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
                carried: at(
                    &["lint", "frontend-static", "frontend-unit", "mac-tauri"],
                    1,
                ),
                on: vec!["test", "mac_crates", "deps_security"],
            },
            Case {
                name: "a hand-over file with no macOS code changed since a run that left the hand-over's tests out",
                fake: one(1, jobs("success", &[]), out(&["mac_handover"])),
                main: out(&[ALL, &["mac_handover"]].concat()),
                carried: at(&but(EVERY, &["mac-crates"]), 1),
                on: vec!["mac_crates", "deps_security"],
            },
            Case {
                name: "neither macOS code nor a hand-over file changed since: mac-crates is carried",
                fake: one(1, jobs("success", &[]), out(&[])),
                main: out(&[ALL, &["mac_handover"]].concat()),
                carried: at(EVERY, 1),
                on: vec!["deps_security"],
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
            Case {
                name: "a dated job green today is carried",
                fake: one(1, jobs("success", &[]), out(&[])),
                main: out(ALL),
                carried: at(EVERY, 1),
                on: vec!["deps_security"],
            },
            Case {
                name: "a dated job green on an earlier UTC day runs again",
                fake: Fake {
                    runs: vec![Run {
                        started_day: Some(TODAY - 1),
                        ..run(1, 1)
                    }],
                    ..one(1, jobs("success", &[]), out(&[]))
                },
                main: out(ALL),
                carried: at(&but(EVERY, &["lint"]), 1),
                on: vec!["lint", "deps_security"],
            },
            Case {
                name: "a dated job whose run has no readable start time runs again",
                fake: Fake {
                    runs: vec![Run {
                        started_day: None,
                        ..run(1, 1)
                    }],
                    ..one(1, jobs("success", &[]), out(&[]))
                },
                main: out(ALL),
                carried: at(&but(EVERY, &["lint"]), 1),
                on: vec!["lint", "deps_security"],
            },
            Case {
                name: "the clock cannot be read: a dated job runs again",
                fake: Fake {
                    clock_fails: true,
                    ..one(1, jobs("success", &[]), out(&[]))
                },
                main: out(ALL),
                carried: at(&but(EVERY, &["lint"]), 1),
                on: vec!["lint", "deps_security"],
            },
            Case {
                name: "a pass on a rerun attempt is never carried",
                fake: Fake {
                    runs: vec![Run {
                        attempt: Some(2),
                        ..run(1, 1)
                    }],
                    ..one(1, jobs("success", &[]), out(&[]))
                },
                main: out(ALL),
                carried: vec![],
                on: ALL.to_vec(),
            },
            Case {
                name: "a run whose attempt the page does not give is never carried",
                fake: Fake {
                    runs: vec![Run {
                        attempt: None,
                        ..run(1, 1)
                    }],
                    ..one(1, jobs("success", &[]), out(&[]))
                },
                main: out(ALL),
                carried: vec![],
                on: ALL.to_vec(),
            },
            Case {
                name: "a pass on a rerun attempt ends the walk: an older first attempt is not read",
                fake: Fake {
                    runs: vec![
                        Run {
                            attempt: Some(2),
                            ..run(2, 2)
                        },
                        run(1, 1),
                    ],
                    jobs: BTreeMap::from([(1, jobs("success", &[])), (2, jobs("success", &[]))]),
                    since: BTreeMap::from([(sha(1), Ok(out(&[]))), (sha(2), Ok(out(&[])))]),
                    ..Fake::default()
                },
                main: out(ALL),
                carried: vec![],
                on: ALL.to_vec(),
            },
            Case {
                name: "frontend: a green job that ran only its static step carries only that half",
                fake: one(
                    1,
                    with_step(jobs("success", &[]), "Frontend unit", "skipped"),
                    out(&[]),
                ),
                main: out(ALL),
                carried: at(&but(EVERY, &["frontend-unit"]), 1),
                on: vec!["frontend_unit", "deps_security"],
            },
            Case {
                name: "frontend: a failed job carries neither half, its passed step included",
                fake: one(
                    1,
                    with_step(
                        jobs("success", &[("frontend", "failure")]),
                        "Frontend unit",
                        "failure",
                    ),
                    out(&[]),
                ),
                main: out(ALL),
                carried: at(&but(EVERY, &["frontend-static", "frontend-unit"]), 1),
                on: vec!["frontend_static", "frontend_unit", "deps_security"],
            },
            Case {
                name: "frontend: a half skipped in a newer run is carried from the older run that ran it",
                fake: Fake {
                    runs: vec![run(2, 2), run(1, 1)],
                    jobs: BTreeMap::from([
                        (1, jobs("success", &[])),
                        (
                            2,
                            with_step(jobs("success", &[]), "Frontend static", "skipped"),
                        ),
                    ]),
                    since: BTreeMap::from([(sha(1), Ok(out(&[]))), (sha(2), Ok(out(&[])))]),
                    ..Fake::default()
                },
                main: out(ALL),
                carried: [
                    at(&["frontend-static"], 1),
                    at(&but(EVERY, &["frontend-static"]), 2),
                ]
                .concat(),
                on: vec!["deps_security"],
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
            for k in [
                "test_parts",
                "test_packages",
                "archive_packages",
                "test_filter",
                "mac_packages",
                "e2e",
            ] {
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

    /// Only completed pull request runs with an id and a full head commit id are read, with their
    /// attempt and the UTC day they started when the page gives them in GitHub's form; a jobs page
    /// that lists fewer jobs than the run has is refused, so a partial read never reads as green.
    #[test]
    fn the_api_pages_are_read_strictly() {
        let page = serde_json::json!({"workflow_runs": [
            {"id": 3, "head_sha": sha(3), "event": "pull_request", "status": "completed", "conclusion": "cancelled",
             "run_attempt": 1, "run_started_at": "2026-12-01T23:59:59Z"},
            {"id": 4, "head_sha": sha(4), "event": "push", "status": "completed", "conclusion": "success"},
            {"id": 5, "head_sha": "abc", "event": "pull_request", "status": "completed", "conclusion": "success"},
            {"id": 6, "head_sha": sha(6), "event": "pull_request", "status": "in_progress", "conclusion": null},
            {"head_sha": sha(7), "event": "pull_request", "status": "completed", "conclusion": "success"},
            {"id": 8, "head_sha": sha(8), "event": "pull_request", "status": "completed", "conclusion": "failure",
             "run_attempt": 2, "run_started_at": "2026-12-01 23:59:59"},
            {"id": 9, "head_sha": sha(9), "event": "pull_request", "status": "completed", "conclusion": "success"}
        ]});
        let dec1 = crate::gate_stamp::days_from_civil(2026, 12, 1);
        let read: Vec<(u64, bool, Option<u64>, Option<i64>)> = runs_from(&page)
            .unwrap()
            .iter()
            .map(|r| (r.id, r.cancelled, r.attempt, r.started_day))
            .collect();
        assert_eq!(
            read,
            vec![
                (3, true, Some(1), Some(dec1)),
                (8, false, Some(2), None),
                (9, false, None, None)
            ]
        );
        assert!(runs_from(&serde_json::json!({"message": "Not Found"})).is_err());
        for (stamp, want) in [
            ("2026-12-01T00:00:00Z", Some(dec1)),
            ("2026-11-30T23:59:59Z", Some(dec1 - 1)),
            ("2026-12-01T00:00:00+00:00", None),
            ("2026-02-30T00:00:00Z", None),
            ("2026-13-01T00:00:00Z", None),
            ("", None),
        ] {
            assert_eq!(utc_day(stamp), want, "{stamp:?}");
        }
        let whole = serde_json::json!({"total_count": 2, "jobs": [
            {"name": "frontend", "conclusion": "success", "steps": [
                {"name": "Frontend static", "conclusion": "success"},
                {"name": "Frontend unit", "conclusion": "skipped"}
            ]},
            {"name": "gate", "conclusion": null}
        ]});
        assert_eq!(
            jobs_from(&whole).unwrap(),
            vec![
                Job {
                    name: "frontend".to_owned(),
                    conclusion: Some("success".to_owned()),
                    steps: vec![
                        ("Frontend static".to_owned(), Some("success".to_owned())),
                        ("Frontend unit".to_owned(), Some("skipped".to_owned())),
                    ],
                },
                Job {
                    name: "gate".to_owned(),
                    conclusion: None,
                    steps: vec![],
                },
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
    /// `changes`; every other job is one of the four never carried; a job is in two groups only
    /// as two steps, each run by its group's one output; and the workflow passes `--carry` with
    /// the read it needs and prints what was carried.
    ///
    /// A green carried job ran every step its selection asked for: in a carried job, the plan's
    /// outputs are read only by the job's own `if:`, by the `if:` of a step a group judges, and as
    /// the package scope the module's doc names. A new read fails here until the carry judges it.
    #[test]
    fn the_groups_match_the_hosted_gate_workflow() {
        let root = crate::workspace_root().unwrap();
        let yml = std::fs::read_to_string(root.join(HOSTED_GATE_WORKFLOW)).unwrap();
        let blocks = job_blocks(&yml);
        let never = ["changes", "quick", "docs", "gate"];
        let gate_needs = needs(&blocks["gate"]);
        let mut grouped: BTreeMap<&str, Vec<&Group>> = BTreeMap::new();
        for g in GROUPS {
            for job in g.jobs {
                grouped.entry(job).or_default().push(g);
                let block = blocks.get(*job).unwrap_or_else(|| panic!("no job {job}"));
                for n in needs(block) {
                    assert!(
                        n == "changes" || g.jobs.contains(&n.as_str()),
                        "{job} needs {n}, outside its carry group"
                    );
                }
                assert!(gate_needs.contains(*job), "gate does not need {job}");
            }
            for key in g.keys.iter().chain(g.since_keys).chain(g.from_since) {
                let line = format!("{key}: ${{{{ steps.plan.outputs.{key} }}}}");
                assert!(
                    blocks["changes"].contains(&line),
                    "changes does not output {key}"
                );
            }
            for key in g.since_keys {
                let line = format!("HANDOVER: ${{{{ needs.changes.outputs.{key} }}}}");
                assert!(
                    g.jobs.iter().any(|j| blocks[*j].contains(&line)),
                    "no job of the group reads {key}, which its carry judges"
                );
            }
            for name in g.names {
                let line = format!("name: {name}\n");
                assert!(
                    g.jobs.iter().any(|j| blocks[*j].contains(&line)),
                    "no job is named {name}"
                );
            }
            if let Some(prefix) = g.parts {
                let line = format!(
                    "name: {prefix} ${{{{ matrix.partition }}}}/${{{{ strategy.job-total }}}}\n"
                );
                assert!(
                    g.jobs.iter().any(|j| blocks[*j].contains(&line)),
                    "no matrix job is named {prefix} <k>/<n>"
                );
            }
            if let Some((step, _)) = g.step {
                assert_eq!(g.keys.len(), 1, "{step}: a step is run by one output");
                assert_eq!(g.jobs.len(), 1, "{step}: a step is in one job");
                let want = if step == "Frontend unit" {
                    "steps.unit.outcome == 'success' && fromJSON(needs.changes.outputs.frontend_selection).app == 'full' && fromJSON(needs.changes.outputs.frontend_selection).mobile == 'full' && fromJSON(needs.changes.outputs.frontend_selection).real_programs".to_owned()
                } else {
                    format!("needs.changes.outputs.{} == 'true'", g.keys[0])
                };
                let block = &blocks[g.jobs[0]];
                let at = block
                    .find(&format!("- name: {step}\n"))
                    .unwrap_or_else(|| panic!("no step {step}"));
                let gate_line = block[at..].lines().nth(1).unwrap_or_default();
                if step == "Frontend unit" {
                    assert_eq!(gate_line.trim(), format!("if: ${{{{ {want} }}}}"));
                }
                assert!(
                    gate_line.trim().starts_with("if:") && gate_line.contains(&want),
                    "{step}: its `if:` does not read {want}: {gate_line}"
                );
            }
        }
        let carried_as: Vec<&str> = GROUPS.iter().flat_map(Group::carried_as).collect();
        let unique: BTreeSet<&str> = carried_as.iter().copied().collect();
        assert_eq!(unique.len(), carried_as.len(), "two groups carry one name");
        for (job, groups) in &grouped {
            assert!(
                groups.len() == 1 || groups.iter().all(|g| g.step.is_some()),
                "{job} is in two groups, not as two steps"
            );
        }
        // The package scope the carry leaves to the change since (the module's doc).
        let scope = [
            "PACKAGES: ${{ needs.changes.outputs.mac_packages }}",
            // Only the expression of the hand-over's left-out tests: `HANDOVER`, judged below,
            // decides whether the step applies it.
            "HANDOVER_FILTER: ${{ needs.changes.outputs.mac_handover_filter }}",
            // How many parts split the selected tests; every part's verdict counts.
            "partition: ${{ fromJSON(needs.changes.outputs.test_parts) }}",
        ];
        for (job, groups) in &grouped {
            let judged: Vec<&str> = groups
                .iter()
                .filter_map(|g| g.step)
                .map(|(s, _)| s)
                .collect();
            // A value of the plan a group's `since_keys` judges, read by its job's Tests step.
            let since_judged: Vec<String> = groups
                .iter()
                .flat_map(|g| g.since_keys)
                .map(|k| format!("HANDOVER: ${{{{ needs.changes.outputs.{k} }}}}"))
                .collect();
            let mut step = "";
            for line in blocks[*job].lines() {
                let trimmed = line.trim();
                if let Some(name) = trimmed.strip_prefix("- name: ") {
                    step = name;
                }
                if !line.contains("needs.changes.outputs.") {
                    continue;
                }
                let job_if = line.starts_with("        if:") && !line.starts_with("         ");
                let step_if = trimmed.starts_with("if:") && judged.contains(&step);
                let since = step == "Tests" && since_judged.iter().any(|l| l == trimmed);
                let unit = *job == "frontend"
                    && step == "Run selected frontend tests"
                    && matches!(
                        trimmed,
                        "if: ${{ !cancelled() && needs.changes.outputs.frontend_unit == 'true' }}"
                            | "XTASK_CI_FRONTEND_SELECTION: ${{ needs.changes.outputs.frontend_selection }}"
                    );
                let linux_scope = match (*job, step) {
                    ("rust-build", "Build the test archive") => {
                        matches!(
                            trimmed,
                            "PACKAGES: ${{ needs.changes.outputs.archive_packages }}"
                                | "TEST_PACKAGES: ${{ needs.changes.outputs.test_packages }}"
                        )
                    }
                    ("rust-tests", name) if name.starts_with("Tests, partition ") => {
                        trimmed == "FILTER: ${{ needs.changes.outputs.test_filter }}"
                    }
                    _ => false,
                };
                assert!(
                    job_if || step_if || since || unit || linux_scope || scope.contains(&trimmed),
                    "{job}: step {step:?} reads the plan where the carry does not judge it: {trimmed}"
                );
            }
        }
        assert!(
            blocks["rust-tests"]
                .contains("partition: ${{ fromJSON(needs.changes.outputs.test_parts) }}")
        );
        assert!(blocks["changes"].contains("test_parts: ${{ steps.plan.outputs.test_parts }}"));
        assert!(
            blocks["rust-tests"].contains(r#"--partition "hash:$PARTITION/$PARTS""#),
            "the Tests step splits by the matrix's own size"
        );
        for (id, block) in &blocks {
            assert!(
                grouped.contains_key(id.as_str()) != never.contains(&id.as_str()),
                "{id} must be in exactly one carry group or one of {never:?}"
            );
            for n in needs(block) {
                assert!(blocks.contains_key(&n), "{id} needs {n}, no such job");
            }
        }
        let changes = &blocks["changes"];
        assert!(
            changes.contains("frontend_selection: ${{ steps.plan.outputs.frontend_selection }}")
        );
        let own_guard = changes
            .split_once("if [ -n \"$own\" ]; then")
            .unwrap()
            .1
            .split_once("elif [ \"$EVENT\" = pull_request ]; then")
            .unwrap()
            .0;
        assert!(own_guard.contains(concat!(
            "if [[ \"$(grep '^frontend_selection=' \"$RUNNER_TEMP/plan\")\" != ",
            "'frontend_selection={\"app\":\"full\",\"mobile\":\"full\",\"real_programs\":true}' ]]; then\n",
            "                          echo \"::error::the full plan must run both frontend suites and real-programs\"\n",
            "                          exit 1"
        )));
        let unit_step = blocks["frontend"]
            .split("- name: Run selected frontend tests\n")
            .nth(1)
            .unwrap()
            .split("- name:")
            .next()
            .unwrap();
        for line in [
            "id: unit",
            "if: ${{ !cancelled() && needs.changes.outputs.frontend_unit == 'true' }}",
            "XTASK_CI_FRONTEND_SELECTION: ${{ needs.changes.outputs.frontend_selection }}",
            "run: cargo xtask ci-job frontend-unit",
        ] {
            assert!(unit_step.lines().any(|l| l.trim() == line), "{line}");
        }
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

    /// A scratch git repository the test removes when it drops.
    struct Repo(tempfile::TempDir);

    impl Repo {
        fn new() -> Self {
            let r = Repo(tempfile::tempdir().unwrap());
            r.git(&["init", "-q", "-b", "main"]);
            r
        }

        fn path(&self) -> &Path {
            self.0.path()
        }

        fn git(&self, args: &[&str]) -> String {
            let o = Command::new("git")
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .current_dir(self.path())
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@t")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@t")
                .output()
                .unwrap();
            assert!(
                o.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&o.stderr)
            );
            String::from_utf8_lossy(&o.stdout).trim().to_owned()
        }

        /// Writes `text` to `file` and commits every change; the new commit.
        fn commit(&self, file: &str, text: &str) -> String {
            std::fs::write(self.path().join(file), text).unwrap();
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "-m", file]);
            self.git(&["rev-parse", "HEAD"])
        }

        /// Merges a new side branch that adds `side` into main, with `file` set to `text` in
        /// the merge's own resolution only.
        fn merge_resolving(&self, side: &str, file: &str, text: &str) {
            self.git(&["checkout", "-q", "-b", side, "main~1"]);
            self.commit(side, "side\n");
            self.git(&["checkout", "-q", "main"]);
            self.git(&["merge", "-q", "--no-ff", "--no-commit", side]);
            std::fs::write(self.path().join(file), text).unwrap();
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "--no-edit"]);
        }
    }

    /// A pull request: main at a commit with `a`, the head `E` branched from it, then `moves`
    /// on main, and HEAD detached at `E` merged into main, as GitHub's merge ref. The repository
    /// and `E`.
    fn pr_repo(moves: impl Fn(&Repo)) -> (Repo, String) {
        let r = Repo::new();
        r.commit("a", "1\n");
        r.commit("b", "1\n");
        r.git(&["checkout", "-q", "-b", "pr"]);
        let e = r.commit("pr", "1\n");
        r.git(&["checkout", "-q", "main"]);
        moves(&r);
        r.git(&["checkout", "-q", "--detach", "main"]);
        r.git(&["merge", "-q", "--no-ff", "--no-edit", &e]);
        (r, e)
    }

    /// Main's changes since the earlier head must show in the change from it: a path main changed
    /// and changed back, in plain commits or only in merges' resolutions, carries nothing; a plain
    /// forward change is in the change. A HEAD that is not the head merged into main is refused.
    #[test]
    fn the_change_since_refuses_what_main_changed_and_changed_back() {
        let (r, e) = pr_repo(|r| {
            r.commit("a", "2\n");
            r.commit("a", "1\n");
        });
        let err = changed_since(r.path(), &e, &e).unwrap_err().to_string();
        assert!(err.contains("main changed a since"), "{err}");

        let (r, e) = pr_repo(|r| {
            r.merge_resolving("s1", "a", "2\n");
            r.merge_resolving("s2", "a", "1\n");
        });
        let err = changed_since(r.path(), &e, &e).unwrap_err().to_string();
        assert!(
            err.contains("main changed a since"),
            "merge resolutions: {err}"
        );

        let (r, e) = pr_repo(|r| {
            r.commit("a", "2\n");
        });
        assert_eq!(
            changed_since(r.path(), &e, &e).unwrap(),
            vec!["a".to_owned()]
        );

        let other = r.git(&["rev-parse", "main"]);
        let err = changed_since(r.path(), &e, &other).unwrap_err().to_string();
        assert!(err.contains("not the pull request's head"), "{err}");
        r.git(&["checkout", "-q", "--detach", &e]);
        let err = changed_since(r.path(), &e, &e).unwrap_err().to_string();
        assert!(
            err.contains("not the pull request's head"),
            "not a merge: {err}"
        );
    }

    #[test]
    fn is_ancestor_reads_the_checkout() {
        let (r, e) = pr_repo(|r| {
            r.commit("a", "2\n");
        });
        let first = r.git(&["rev-list", "--max-parents=0", "HEAD"]);
        let main = r.git(&["rev-parse", "main"]);
        let unknown = sha(7);
        for (name, commit, of, want) in [
            ("an ancestor", first.as_str(), e.as_str(), true),
            ("its own head", e.as_str(), e.as_str(), true),
            ("not an ancestor", main.as_str(), e.as_str(), false),
            (
                "a commit not in the checkout",
                unknown.as_str(),
                e.as_str(),
                false,
            ),
            ("not a commit id", "HEAD", e.as_str(), false),
        ] {
            assert_eq!(is_ancestor(r.path(), commit, of).unwrap(), want, "{name}");
        }
    }
}
