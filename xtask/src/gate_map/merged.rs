//! The hosted gate's skip of a merged pull request's macOS jobs: on a push to main, a macOS job
//! (`mac crates`, `mac tauri`) does not run again when the merged pull request's own run
//! already passed it on the very same files.
//!
//! `gate-plan --github-output --event push --base <before> --since-green --merged` plans the
//! push as [`super::push_base`] says, then reads the pushed head M and the hosted gate's runs of
//! the pull request it merged. A macOS job the push's plan selects is skipped, and named in the
//! `carried` output as the carry names its jobs ([`super::carry`]), only when all of these hold:
//!
//! - The push has a green base G ([`super::push_base`]), and no path changed from G to M is the
//!   plan's own code: the workflow Plan step's `plan_code`, read from the workflow at M and
//!   parsed here ([`plan_code`]), the one list of those paths. So the gate's own code never
//!   judges a change to itself that no green run of main passed. The Plan step's plain-git guard
//!   refuses `--merged` before any plan code runs when the merge itself (M's first parent to M)
//!   brings such a path. A plan-code change in the earlier merges, G to M's first parent, is caught
//!   here, by plan code that holds that change; its own pull request ran every job, since the pull
//!   request plan's guard runs every job for it.
//! - M is a merge of exactly two parents; the pull request's head H is M's second parent.
//! - M's first parent, main before the merge, is an ancestor of H, and M's tree is H's tree.
//!   Main takes no force push (its ruleset), so the base the pull request's run merged H into was
//!   an ancestor of M's first parent and so of H: that run tested H's own tree, which is M's.
//! - Every pull request run of the hosted gate for H, in every status, is completed, from this
//!   repository, and names the same head branch; the newest by id is also the newest by creation
//!   time. A run still queued or running, a rerun included, runs the job. The workflow runs on
//!   pull requests into main only. GitHub empties a run's `pull_requests` once its pull request
//!   is merged; when the list is not empty, it must hold one pull request into main with head H
//!   whose base is M's first parent.
//! - In the newest run the job concluded `success` on the first attempt and on the latest, and
//!   `gate` concluded `success` on the latest. A job green only by a rerun runs again.
//! - For `mac crates`, which runs only the plan's packages and hand-over scope, two more:
//!   - That run was created strictly after main reached M's first parent: after the creation of
//!     every push run of the hosted gate on main whose head is M's first parent. Every push to main
//!     starts such a run (the workflow's push trigger has no path filter); with none (a push that
//!     skipped its checks), an unreadable time or an equal one, the job runs. Main stayed at its
//!     first parent from then until M, so the run's base was M's first parent, and the pull
//!     request's change, which its run planned, is the change from M's first parent to M.
//!     What remains assumed: GitHub creates a pull request run after the event that starts it, from
//!     main as it stood at that event, with no delay that spans a move of main.
//!   - G is M's first parent, or the plan of the change from G to M's first parent selects neither
//!     the job nor its hand-over tests. So an earlier merge's macOS work that no run of main has
//!     passed yet is never hidden behind this one. A skipped job leaves to the nightly what that
//!     change leaves there (`mac_in_nightly`), and the gate's summary says so of those merges.
//! - `mac tauri` needs neither of those two: it runs both Tauri crates whole in every run, so its
//!   verdict depends only on the tree it tested, and the pull request's run tested M's tree
//!   whatever base it merged into (above).
//!
//! A job the pull request's run did not run (not selected there, or carried) runs as the push's
//! plan says. Any doubt runs the job: a failed or partial read, a missing field, runs that
//! disagree.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, bail};

use super::carry::{
    self, Carried, GROUPS, Group, Job, Outcome, carried_line, gh_api, hosted_gate_runs,
    is_ancestor, is_commit_id, jobs_from, main_selects, parse, run_jobs, since_selects, utc_day,
};
use super::{
    HOSTED_GATE_WORKFLOW, Packages, READS, Target, delta_for, github_output, hosted_mac_paths,
    mac_rule, plan_with, short,
};
use crate::ci_job;

/// The jobs the skip may take, as the fan-in job's `needs` names them.
pub const MAC_JOBS: [&str; 2] = ["mac-crates", "mac-tauri"];

/// The job whose plan reads the change since the green base, and so needs the gap rule.
const MAC_CRATES: &str = "mac-crates";

/// The fan-in job, as the jobs API names it.
const GATE_JOB: &str = "gate";

/// The branch every pull request run of the hosted gate merges into.
const MAIN: &str = "main";

/// The most runs of one head one read lists.
const RUNS_LISTED: u32 = 100;

/// One pull request named in a run's `pull_requests` list.
#[derive(Clone, Debug, Default)]
pub struct Pull {
    pub base_ref: Option<String>,
    pub base_sha: Option<String>,
    pub head_sha: Option<String>,
}

/// One pull request run of the hosted gate for the merged head, in any status.
#[derive(Clone, Debug)]
pub struct PrRun {
    pub id: u64,
    /// The run's status is `completed`.
    pub completed: bool,
    /// When GitHub created the run, in seconds since 1970-01-01 UTC; `None` when the page does
    /// not give it in GitHub's form. A rerun keeps its run's creation time.
    pub created: Option<i64>,
    /// The run and its head both belong to this repository: no fork's run.
    pub own: bool,
    /// The pull request's head branch.
    pub branch: Option<String>,
    pub pulls: Vec<Pull>,
}

/// What the skip reads: git in the checkout of the pushed head, GitHub's runs and jobs, the
/// plan's own code, and the plan of a change between two commits.
pub trait Merge {
    /// The pushed head's parents, in order.
    fn parents(&self) -> Result<Vec<String>>;
    /// The tree of `rev`; `HEAD` is the pushed head.
    fn tree(&self, rev: &str) -> Result<String>;
    /// Whether `commit` is an ancestor of `of`, or `of` itself.
    fn ancestor(&self, commit: &str, of: &str) -> Result<bool>;
    /// Every pull request run of the hosted gate whose head is `head`, in every status.
    fn runs(&self, head: &str) -> Result<Vec<PrRun>>;
    /// The creation times, in seconds since 1970-01-01 UTC, of the hosted gate's push runs on
    /// main whose head is `commit`.
    fn main_reached(&self, commit: &str) -> Result<Vec<i64>>;
    /// The jobs of run `run` on its first attempt.
    fn first_jobs(&self, run: u64) -> Result<Vec<Job>>;
    /// The jobs of run `run` on its latest attempt.
    fn latest_jobs(&self, run: u64) -> Result<Vec<Job>>;
    /// The pieces of the plan's own code ([`plan_code`]) in the pushed head's workflow.
    fn plan_code(&self) -> Result<Vec<String>>;
    /// The `--github-output` lines of the change from `from` to `to`, each changed file read in
    /// the pushed head's working tree and at `from`. A file that differs between `to` and the pushed
    /// head is in the merged pull request's own change, which its run planned, once that run's base
    /// is shown to be `to` (the creation-time rule above); every other file reads the same there.
    fn gap(&self, from: &str, to: &str) -> Result<Vec<String>>;
}

/// The push's green base: its head and the paths changed from it to the pushed head.
#[derive(Clone, Copy)]
pub struct Green<'a> {
    pub head: &'a str,
    pub changed: &'a [String],
}

/// The pieces of the hosted gate's `plan_code` in `workflow`'s text, the paths whose change runs every
/// job and carries nothing: its `plan_code='…'` and `plan_code+='…'` lines joined, the alternation split
/// as plain text, each piece unescaped. A file piece is a whole path; a folder piece ends in `/`.
/// Any other line that sets `plan_code`, and anything else in the pattern, is refused, so the plain-git guard's `grep -E` and [`is_plan_code`]
/// read the same list.
pub fn plan_code(workflow: &str) -> Result<Vec<String>> {
    let mut code = String::new();
    let mut set = false;
    for l in workflow.lines().map(str::trim) {
        if !["plan_code=", "plan_code+=", "plan_code["]
            .iter()
            .any(|a| l.contains(a))
        {
            continue;
        }
        let (first, rest) = match (
            l.strip_prefix("plan_code='"),
            l.strip_prefix("plan_code+='"),
        ) {
            (Some(rest), _) => (true, rest),
            (_, Some(rest)) => (false, rest),
            _ => bail!("plan_code: a line sets it in a form not read here: {l}"),
        };
        let piece = rest
            .strip_suffix('\'')
            .filter(|p| !p.contains('\''))
            .with_context(|| format!("plan_code: a line sets it in a form not read here: {l}"))?;
        if first == set {
            bail!("plan_code: one plan_code='…' must come first, then only plan_code+='…': {l}");
        }
        set = true;
        code.push_str(piece);
    }
    let alternation = code
        .strip_prefix("^(")
        .and_then(|c| c.strip_suffix(')'))
        .with_context(|| format!("plan_code is no ^(…) alternation: {code:?}"))?;
    alternation
        .split('|')
        .map(|piece| {
            let plain = piece.replace("\\.", ".");
            let body = plain.strip_suffix('$').unwrap_or(&plain);
            let shaped = (piece.ends_with('$') || piece.ends_with('/'))
                && !body.is_empty()
                && body
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
                && !piece.replace("\\.", "").contains('.')
                && !(piece.ends_with('$') && body.ends_with('/'));
            if !shaped {
                bail!("plan_code: {piece} is neither a whole file nor a folder");
            }
            Ok(body.to_owned())
        })
        .collect()
}

/// Whether `path` is one of the plan's own code `pieces`, as the anchored pattern matches it.
pub fn is_plan_code(pieces: &[String], path: &str) -> bool {
    pieces.iter().any(|p| {
        if p.ends_with('/') {
            path.starts_with(p.as_str())
        } else {
            path == p
        }
    })
}

/// The merged pull request's run that may stand for this push's.
struct Merged {
    /// Main before the merge: M's first parent.
    before: String,
    /// The pull request's head: M's second parent.
    head: String,
    run: u64,
    /// When GitHub created the run, in seconds since 1970-01-01 UTC.
    created: i64,
    first: Vec<Job>,
    latest: Vec<Job>,
}

/// The conclusion of job `name` in `jobs`.
fn conclusion<'a>(jobs: &'a [Job], name: &str) -> Option<&'a str> {
    jobs.iter()
        .find(|j| j.name == name)
        .and_then(|j| j.conclusion.as_deref())
}

/// A GitHub time stamp, `YYYY-MM-DDTHH:MM:SSZ`, as seconds since 1970-01-01 UTC; `None` for any
/// other form or a time that does not exist.
fn utc_seconds(stamp: &str) -> Option<i64> {
    let day = utc_day(stamp)?;
    let part = |at: std::ops::Range<usize>, below: i64| {
        stamp[at].parse::<i64>().ok().filter(|v| *v < below)
    };
    Some(day * 86_400 + part(11..13, 24)? * 3_600 + part(14..16, 60)? * 60 + part(17..19, 60)?)
}

/// The merged pull request's run for the pushed head, or why there is none to stand for it.
fn merged_run(edges: &dyn Merge) -> Result<Result<Merged, String>> {
    let parents = edges.parents()?;
    let [before, head] = parents.as_slice() else {
        return Ok(Err(format!(
            "the pushed head has {} parents, not a merge of two",
            parents.len()
        )));
    };
    if !is_commit_id(before) || !is_commit_id(head) {
        bail!("the pushed head's parents are no full commit ids: {parents:?}");
    }
    if !edges.ancestor(before, head)? {
        return Ok(Err(format!(
            "main before the merge, {}, is no ancestor of the pull request's head {}: main moved",
            short(before),
            short(head)
        )));
    }
    if edges.tree("HEAD")? != edges.tree(head)? {
        return Ok(Err(format!(
            "the merge's files differ from the pull request's head {}",
            short(head)
        )));
    }
    let runs = edges.runs(head)?;
    let Some(newest) = runs.iter().max_by_key(|r| r.id) else {
        return Ok(Err(format!("no pull request run for {}", short(head))));
    };
    if let Some(r) = runs.iter().find(|r| !r.completed) {
        return Ok(Err(format!(
            "run {} for {} is not completed",
            r.id,
            short(head)
        )));
    }
    if let Some(r) = runs.iter().find(|r| !r.own) {
        return Ok(Err(format!(
            "run {} for {} is not this repository's own",
            r.id,
            short(head)
        )));
    }
    if runs
        .iter()
        .any(|r| r.branch.is_none() || r.branch != newest.branch)
    {
        return Ok(Err(format!(
            "the runs for {} disagree on, or lack, the head branch",
            short(head)
        )));
    }
    let Some(created) = newest.created else {
        return Ok(Err(format!(
            "run {} has no readable creation time",
            newest.id
        )));
    };
    if let Some(r) = runs.iter().find(|r| r.created.is_none_or(|c| c > created)) {
        return Ok(Err(format!(
            "run {} for {} has no readable creation time, or is newer than run {}",
            r.id,
            short(head),
            newest.id
        )));
    }
    match newest.pulls.as_slice() {
        [] => {}
        [p] if p.base_ref.as_deref() == Some(MAIN)
            && p.head_sha.as_deref() == Some(head.as_str())
            && p.base_sha.as_deref() == Some(before.as_str()) => {}
        _ => {
            return Ok(Err(format!(
                "run {} does not name one pull request into main from {} on {}",
                newest.id,
                short(head),
                short(before)
            )));
        }
    }
    let first = edges.first_jobs(newest.id)?;
    let latest = edges.latest_jobs(newest.id)?;
    if conclusion(&latest, GATE_JOB) != Some("success") {
        return Ok(Err(format!(
            "gate did not pass in run {} on its latest attempt",
            newest.id
        )));
    }
    Ok(Ok(Merged {
        before: before.clone(),
        head: head.clone(),
        run: newest.id,
        created,
        first,
        latest,
    }))
}

/// Why mac-crates runs although the merged run passed it, unless that run was created strictly
/// after main reached M's first parent, so its base was that commit.
fn base_rule(edges: &dyn Merge, merged: &Merged) -> Result<(), String> {
    let reached = edges.main_reached(&merged.before).map_err(|e| {
        format!(
            "when main reached {} cannot be read: {e:#}",
            short(&merged.before)
        )
    })?;
    let Some(reached) = reached.into_iter().max() else {
        return Err(format!(
            "no push run of main for {}: when main reached it is unknown",
            short(&merged.before)
        ));
    };
    if merged.created > reached {
        Ok(())
    } else {
        Err(format!(
            "run {} was not created after main reached {}: its base may be older",
            merged.run,
            short(&merged.before)
        ))
    }
}

/// Why mac-crates runs although the merged run passed it, from the change between the push's green
/// base `green` and main before the merge; or the outputs it takes from that change.
fn gap_rule(
    edges: &dyn Merge,
    g: &Group,
    green: &str,
    before: &str,
) -> Result<BTreeMap<String, String>, String> {
    if green == before {
        return Ok(BTreeMap::new());
    }
    match edges.ancestor(green, before) {
        Ok(true) => {}
        Ok(false) => {
            return Err(format!(
                "the green base {} is no ancestor of main before the merge, {}",
                short(green),
                short(before)
            ));
        }
        Err(e) => return Err(format!("{e:#}")),
    }
    let gap = edges.gap(green, before).map(|l| parse(&l)).map_err(|e| {
        format!(
            "the change from {} to {} cannot be measured: {e:#}",
            short(green),
            short(before)
        )
    })?;
    if since_selects(g, &gap) {
        return Err(format!(
            "the earlier merges from {} to {}, which no run of main has passed, reach it",
            short(green),
            short(before)
        ));
    }
    Ok(g.from_since
        .iter()
        .map(|k| {
            let v = gap.get(*k).cloned().unwrap_or_else(|| "false".to_owned());
            ((*k).to_owned(), v)
        })
        .collect())
}

/// The push's green base, or why nothing is skipped: there is none, a path of the plan's own code
/// changed since it, or the plan's own code cannot be read.
fn green_rule<'a>(edges: &dyn Merge, green: Option<Green<'a>>) -> Result<Green<'a>, String> {
    let Some(green) = green else {
        return Err("no green run of main to plan from".to_owned());
    };
    let pieces = edges
        .plan_code()
        .map_err(|e| format!("the plan's own code cannot be read: {e:#}"))?;
    match green.changed.iter().find(|p| is_plan_code(&pieces, p)) {
        Some(path) => Err(format!(
            "{path}, the plan's own code, changed since the green base {}",
            short(green.head)
        )),
        None => Ok(green),
    }
}

/// The push's plan `main`, less each macOS job the merged pull request's run passed on the
/// same files. `green` is the push's green base, `None` when every job runs.
pub fn skip(edges: &dyn Merge, green: Option<Green<'_>>, main: &[String]) -> Outcome {
    let main_out = parse(main);
    let groups: Vec<&Group> = GROUPS
        .iter()
        .filter(|g| g.jobs.iter().any(|j| MAC_JOBS.contains(j)) && main_selects(g, &main_out))
        .collect();
    let as_today = |why: String| Outcome {
        lines: main.iter().cloned().chain([carried_line(&[])]).collect(),
        carried: Vec::new(),
        notes: vec![format!(
            "merged: every macOS job as the push's plan says: {why}"
        )],
    };
    if groups.is_empty() {
        return as_today("the plan selects none".to_owned());
    }
    let green = match green_rule(edges, green) {
        Ok(g) => g,
        Err(why) => return as_today(why),
    };
    let merged = match merged_run(edges) {
        Ok(Ok(m)) => m,
        Ok(Err(why)) => return as_today(why),
        Err(e) => return as_today(format!("{e:#}")),
    };
    let mut set: BTreeMap<String, String> = BTreeMap::new();
    let mut carried = Vec::new();
    let mut notes = Vec::new();
    for g in groups {
        let jobs = g.jobs.join(", ");
        let passed = g.names.iter().all(|n| {
            conclusion(&merged.first, n) == Some("success")
                && conclusion(&merged.latest, n) == Some("success")
        });
        if !passed {
            notes.push(format!(
                "merged: {jobs}: runs: run {} did not pass it on its first and its latest attempt",
                merged.run
            ));
            continue;
        }
        // mac-tauri needs no base rule: it runs both Tauri crates whole, so its verdict is the
        // tested tree's, and that tree is M's whatever base the run merged into.
        let from_gap = if g.jobs.contains(&MAC_CRATES) {
            match base_rule(edges, &merged)
                .and_then(|()| gap_rule(edges, g, green.head, &merged.before))
            {
                Ok(v) => v,
                Err(why) => {
                    notes.push(format!("merged: {jobs}: runs: {why}"));
                    continue;
                }
            }
        } else {
            BTreeMap::new()
        };
        for k in g.keys {
            set.insert((*k).to_owned(), "false".to_owned());
        }
        set.extend(from_gap);
        notes.push(format!(
            "merged: {jobs}: skipped: run {} passed it on {}, the merged pull request's head, whose files are the push's",
            merged.run,
            short(&merged.head)
        ));
        carried.extend(g.jobs.iter().copied().map(|job| Carried {
            job,
            head: merged.head.clone(),
            run: merged.run,
        }));
    }
    let mut lines = carry::with_values(main, &set);
    lines.push(carried_line(&carried));
    Outcome {
        lines,
        carried,
        notes,
    }
}

/// The pull request runs for `head`, in every status, on one `workflow_runs` page of `repo`
/// (`owner/name`). A page that lists fewer runs than it counts, or a run with no id, no status or
/// no `pull_requests` list, is refused.
fn runs_from(page: &serde_json::Value, repo: &str, head: &str) -> Result<Vec<PrRun>> {
    let list = page["workflow_runs"]
        .as_array()
        .context("the runs page has no workflow_runs list")?;
    if page["total_count"].as_u64() != Some(list.len() as u64) {
        bail!(
            "the runs page lists {} of {} runs",
            list.len(),
            page["total_count"]
        );
    }
    list.iter()
        .filter(|r| r["event"] == "pull_request" && r["head_sha"] == head)
        .map(|r| {
            let id = r["id"].as_u64().context("a run has no id")?;
            let status = r["status"]
                .as_str()
                .with_context(|| format!("run {id} has no status"))?;
            let pulls = r["pull_requests"]
                .as_array()
                .with_context(|| format!("run {id} has no pull_requests list"))?
                .iter()
                .map(|p| {
                    let s = |v: &serde_json::Value| v.as_str().map(str::to_owned);
                    Pull {
                        base_ref: s(&p["base"]["ref"]),
                        base_sha: s(&p["base"]["sha"]),
                        head_sha: s(&p["head"]["sha"]),
                    }
                })
                .collect();
            Ok(PrRun {
                id,
                completed: status == "completed",
                created: r["created_at"].as_str().and_then(utc_seconds),
                own: r["repository"]["full_name"] == repo
                    && r["head_repository"]["full_name"] == repo,
                branch: r["head_branch"].as_str().map(str::to_owned),
                pulls,
            })
        })
        .collect()
}

/// The creation times of the push runs on main for `commit` on one `workflow_runs` page of `repo`.
/// A page that lists fewer runs than it counts, or such a run with no readable creation time, is
/// refused; a run of another event, branch, head or repository is left out.
fn reached_from(page: &serde_json::Value, repo: &str, commit: &str) -> Result<Vec<i64>> {
    let list = page["workflow_runs"]
        .as_array()
        .context("the runs page has no workflow_runs list")?;
    if page["total_count"].as_u64() != Some(list.len() as u64) {
        bail!(
            "the runs page lists {} of {} runs",
            list.len(),
            page["total_count"]
        );
    }
    list.iter()
        .filter(|r| {
            r["event"] == "push"
                && r["head_branch"] == MAIN
                && r["head_sha"] == commit
                && r["repository"]["full_name"] == repo
        })
        .map(|r| {
            r["created_at"]
                .as_str()
                .and_then(utc_seconds)
                .with_context(|| format!("push run {} has no readable creation time", r["id"]))
        })
        .collect()
}

/// The real edges: git in the checkout of the pushed head, and `gh api` with the job's token.
pub struct GitHub<'a> {
    pub root: &'a Path,
    pub pkgs: &'a Packages,
    /// `owner/name`.
    pub repo: String,
}

impl Merge for GitHub<'_> {
    fn parents(&self) -> Result<Vec<String>> {
        let line = ci_job::git(self.root, &["rev-list", "--parents", "-n", "1", "HEAD"])?
            .context("git rev-list --parents HEAD failed")?;
        Ok(line.split_whitespace().skip(1).map(str::to_owned).collect())
    }

    fn tree(&self, rev: &str) -> Result<String> {
        let spec = format!("{rev}^{{tree}}");
        ci_job::git(self.root, &["rev-parse", "--verify", "--quiet", &spec])?
            .filter(|t| !t.is_empty())
            .with_context(|| format!("git rev-parse {spec} failed"))
    }

    fn ancestor(&self, commit: &str, of: &str) -> Result<bool> {
        is_ancestor(self.root, commit, of)
    }

    fn runs(&self, head: &str) -> Result<Vec<PrRun>> {
        let page = hosted_gate_runs(
            &self.repo,
            &[
                "event=pull_request".to_owned(),
                format!("head_sha={head}"),
                format!("per_page={RUNS_LISTED}"),
            ],
        )?;
        runs_from(&page, &self.repo, head)
    }

    fn main_reached(&self, commit: &str) -> Result<Vec<i64>> {
        let page = hosted_gate_runs(
            &self.repo,
            &[
                "event=push".to_owned(),
                format!("branch={MAIN}"),
                format!("head_sha={commit}"),
                format!("per_page={RUNS_LISTED}"),
            ],
        )?;
        reached_from(&page, &self.repo, commit)
    }

    fn first_jobs(&self, run: u64) -> Result<Vec<Job>> {
        let page = gh_api(
            &format!("repos/{}/actions/runs/{run}/attempts/1/jobs", self.repo),
            &["per_page=100".to_owned()],
        )?;
        jobs_from(&page)
    }

    fn latest_jobs(&self, run: u64) -> Result<Vec<Job>> {
        run_jobs(&self.repo, run)
    }

    fn plan_code(&self) -> Result<Vec<String>> {
        let path = self.root.join(HOSTED_GATE_WORKFLOW);
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        plan_code(&text)
    }

    fn gap(&self, from: &str, to: &str) -> Result<Vec<String>> {
        let changed = ci_job::changed_files(self.root, &[from, to])?;
        let delta = delta_for(self.root, from, self.pkgs, &changed);
        let p = plan_with(self.pkgs, &changed, READS, &delta, None, Target::Hosted);
        let rule = mac_rule(
            self.root,
            self.pkgs,
            Some(from),
            &p,
            &hosted_mac_paths(&changed),
        );
        Ok(github_output(self.root, self.pkgs, &p, &rule))
    }
}
#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    /// A commit id made of one number.
    fn sha(n: u64) -> String {
        format!("{n:040x}")
    }

    /// Main before the merge, the pull request's head, and an older green base of main.
    const BEFORE: u64 = 1;
    const HEAD: u64 = 2;
    const OLDER: u64 = 3;
    /// The merged pull request's run.
    const RUN: u64 = 70;
    /// When main reached main before the merge, in seconds; every run of the head is created later.
    const REACHED: i64 = 500;

    /// When run `id` was created, in seconds: a newer id, a later time.
    fn created(id: u64) -> i64 {
        1_000 + i64::try_from(id).unwrap()
    }

    /// Which read fails.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Fails {
        None,
        Parents,
        Tree,
        Ancestor,
        /// Only the check that the green base is an ancestor of main before the merge.
        GreenAncestor,
        Runs,
        Jobs,
    }

    #[derive(Clone)]
    struct Fake {
        parents: Vec<String>,
        /// The tree of the pushed head and of the pull request's head.
        trees: (&'static str, &'static str),
        /// (commit, of) pairs that are no ancestry.
        not_ancestors: BTreeSet<(String, String)>,
        runs: Vec<PrRun>,
        /// The creation times of main's push runs of main before the merge; `None`: the read fails.
        reached: Option<Vec<i64>>,
        /// The plan's own code; `None`: it cannot be read.
        plan_code: Option<Vec<String>>,
        /// The paths changed since the push's green base.
        since: Vec<String>,
        /// Each job's conclusion on the first and on the latest attempt.
        jobs: Vec<(&'static str, &'static str, &'static str)>,
        /// The gap plan's lines; `None`: it cannot be measured.
        gap: Option<Vec<String>>,
        fails: Fails,
    }

    fn run(id: u64) -> PrRun {
        PrRun {
            id,
            completed: true,
            created: Some(created(id)),
            own: true,
            branch: Some("a-branch".to_owned()),
            pulls: Vec::new(),
        }
    }

    fn pull(base_ref: &str, base: u64, head: u64) -> Pull {
        Pull {
            base_ref: Some(base_ref.to_owned()),
            base_sha: Some(sha(base)),
            head_sha: Some(sha(head)),
        }
    }

    /// Lines of a plan's output with the named outputs `true`, each output the skip reads.
    fn out(on: &[&str]) -> Vec<String> {
        [
            "lint",
            "test",
            "tauri_suites",
            "mac_crates",
            "mac_in_nightly",
            "mac_handover",
        ]
        .iter()
        .map(|k| format!("{k}={}", on.contains(k)))
        .chain(["mac_packages=hylla-core".to_owned()])
        .collect()
    }

    impl Default for Fake {
        fn default() -> Self {
            Fake {
                parents: vec![sha(BEFORE), sha(HEAD)],
                trees: ("t", "t"),
                not_ancestors: BTreeSet::new(),
                runs: vec![run(RUN), run(RUN - 10)],
                reached: Some(vec![REACHED]),
                plan_code: Some(vec![
                    ".github/".to_owned(),
                    "xtask/src/gate_map.rs".to_owned(),
                ]),
                since: vec!["crates/hylla-core/src/lib.rs".to_owned()],
                jobs: vec![
                    ("mac crates", "success", "success"),
                    ("mac tauri", "success", "success"),
                    ("gate", "success", "success"),
                ],
                gap: Some(out(&[])),
                fails: Fails::None,
            }
        }
    }

    impl Fake {
        fn fail(&self, read: Fails) -> Result<()> {
            if self.fails == read {
                bail!("the read fails");
            }
            Ok(())
        }

        fn job(&self, name: &str, first: &'static str, latest: &'static str) -> Fake {
            let mut f = self.clone();
            for j in &mut f.jobs {
                if j.0 == name {
                    *j = (j.0, first, latest);
                }
            }
            f
        }

        fn jobs_of(&self, run: u64, first: bool) -> Result<Vec<Job>> {
            self.fail(Fails::Jobs)?;
            if run != RUN {
                bail!("the jobs of run {run} are read, not those of the newest run {RUN}");
            }
            Ok(self
                .jobs
                .iter()
                .map(|(name, on_first, on_latest)| Job {
                    name: (*name).to_owned(),
                    conclusion: Some((if first { *on_first } else { *on_latest }).to_owned()),
                    steps: Vec::new(),
                })
                .collect())
        }
    }

    impl Merge for Fake {
        fn parents(&self) -> Result<Vec<String>> {
            self.fail(Fails::Parents)?;
            Ok(self.parents.clone())
        }
        fn tree(&self, rev: &str) -> Result<String> {
            self.fail(Fails::Tree)?;
            Ok(if rev == "HEAD" {
                self.trees.0
            } else {
                self.trees.1
            }
            .to_owned())
        }
        fn ancestor(&self, commit: &str, of: &str) -> Result<bool> {
            self.fail(Fails::Ancestor)?;
            if commit == sha(OLDER) {
                self.fail(Fails::GreenAncestor)?;
            }
            Ok(!self
                .not_ancestors
                .contains(&(commit.to_owned(), of.to_owned())))
        }
        fn runs(&self, head: &str) -> Result<Vec<PrRun>> {
            self.fail(Fails::Runs)?;
            assert_eq!(head, sha(HEAD), "the runs of the second parent are read");
            Ok(self.runs.clone())
        }
        fn main_reached(&self, commit: &str) -> Result<Vec<i64>> {
            assert_eq!(
                commit,
                sha(BEFORE),
                "main reaching its commit before the merge is read"
            );
            self.reached.clone().context("the push runs cannot be read")
        }
        fn plan_code(&self) -> Result<Vec<String>> {
            self.plan_code
                .clone()
                .context("the workflow cannot be read")
        }
        fn first_jobs(&self, run: u64) -> Result<Vec<Job>> {
            self.jobs_of(run, true)
        }
        fn latest_jobs(&self, run: u64) -> Result<Vec<Job>> {
            self.jobs_of(run, false)
        }
        fn gap(&self, from: &str, to: &str) -> Result<Vec<String>> {
            assert_eq!((from, to), (sha(OLDER).as_str(), sha(BEFORE).as_str()));
            self.gap.clone().context("the change cannot be measured")
        }
    }

    const BOTH: &[&str] = &["mac-crates", "mac-tauri"];
    const CRATES: &[&str] = &["mac-crates"];
    const TAURI: &[&str] = &["mac-tauri"];
    const NONE: &[&str] = &[];

    /// (case, fake, the push's green base, the outputs the push's plan selects, the jobs skipped)
    type Case = (
        &'static str,
        Fake,
        Option<u64>,
        &'static [&'static str],
        &'static [&'static str],
    );

    /// A macOS job is skipped only when the merge's files are the pull request head's, that head's
    /// newest run is this repository's and passed the job on its first and its latest attempt with
    /// `gate` green, and, for mac-crates, no earlier merge that no run of main passed reaches it.
    /// Any doubt runs it.
    #[test]
    fn a_push_skips_a_mac_job_only_when_the_merged_run_passed_it_on_the_same_files() {
        let d = Fake::default();
        let mac: &'static [&'static str] = &["mac_crates", "tauri_suites", "lint"];
        let not = |a: u64, b: u64| Fake {
            not_ancestors: BTreeSet::from([(sha(a), sha(b))]),
            ..Fake::default()
        };
        let runs = |runs: Vec<PrRun>| Fake {
            runs,
            ..Fake::default()
        };
        let gap = |on: &[&str]| Fake {
            gap: Some(out(on)),
            ..Fake::default()
        };
        let fails = |fails: Fails| Fake {
            fails,
            ..Fake::default()
        };
        let reached = |times: Vec<i64>| Fake {
            reached: Some(times),
            ..Fake::default()
        };
        let since = |paths: &[&str]| Fake {
            since: paths.iter().map(|p| (*p).to_owned()).collect(),
            ..Fake::default()
        };
        let no_handover_line = Fake {
            gap: Some(
                out(&[])
                    .into_iter()
                    .filter(|l| !l.starts_with("mac_handover="))
                    .collect(),
            ),
            ..Fake::default()
        };
        let with_pulls = |pulls: Vec<Pull>| runs(vec![PrRun { pulls, ..run(RUN) }]);
        let cases: Vec<Case> = vec![
            (
                "same files, the green base is main before the merge",
                d.clone(),
                Some(BEFORE),
                mac,
                BOTH,
            ),
            (
                "an older green base whose change reaches no macOS job",
                d.clone(),
                Some(OLDER),
                mac,
                BOTH,
            ),
            (
                "an earlier merge since the green base selected mac crates: it runs",
                gap(&["mac_crates"]),
                Some(OLDER),
                mac,
                TAURI,
            ),
            (
                "an earlier merge since the green base reached the hand-over tests: mac crates runs",
                gap(&["mac_handover"]),
                Some(OLDER),
                mac,
                TAURI,
            ),
            (
                "the gap plan lacks the hand-over line: mac crates runs",
                no_handover_line,
                Some(OLDER),
                mac,
                TAURI,
            ),
            (
                "the change since the green base cannot be measured: mac crates runs",
                Fake {
                    gap: None,
                    ..Fake::default()
                },
                Some(OLDER),
                mac,
                TAURI,
            ),
            (
                "the green base is no ancestor of main before the merge",
                not(OLDER, BEFORE),
                Some(OLDER),
                mac,
                TAURI,
            ),
            (
                "no green base: nothing is skipped",
                d.clone(),
                None,
                mac,
                NONE,
            ),
            (
                "a file of the plan's own code changed since the green base: nothing is skipped",
                since(&["crates/hylla-core/src/lib.rs", "xtask/src/gate_map.rs"]),
                Some(OLDER),
                mac,
                NONE,
            ),
            (
                "a path under a folder of the plan's own code changed since the green base",
                since(&[".github/workflows/nightly.yml"]),
                Some(BEFORE),
                mac,
                NONE,
            ),
            (
                "paths beside the plan's own code are no part of it",
                since(&[
                    "xtask/src/gate_map/hosted_reach.rs",
                    "xtask/src/gate_map.rs.orig",
                    ".githubx",
                ]),
                Some(OLDER),
                mac,
                BOTH,
            ),
            (
                "the plan's own code cannot be read: nothing is skipped",
                Fake {
                    plan_code: None,
                    ..Fake::default()
                },
                Some(BEFORE),
                mac,
                NONE,
            ),
            (
                "the run was created before main reached its first parent: mac crates runs",
                reached(vec![created(RUN) + 1]),
                Some(BEFORE),
                mac,
                TAURI,
            ),
            (
                "the run was created in the same second main reached its first parent: mac crates runs",
                reached(vec![created(RUN)]),
                Some(BEFORE),
                mac,
                TAURI,
            ),
            (
                "the latest push run of the first parent counts",
                reached(vec![REACHED, created(RUN) + 5]),
                Some(BEFORE),
                mac,
                TAURI,
            ),
            (
                "no push run of main for the first parent: mac crates runs",
                reached(Vec::new()),
                Some(BEFORE),
                mac,
                TAURI,
            ),
            (
                "main's push runs cannot be read: mac crates runs",
                Fake {
                    reached: None,
                    ..Fake::default()
                },
                Some(BEFORE),
                mac,
                TAURI,
            ),
            (
                "the ancestry of the green base cannot be read: mac crates runs",
                fails(Fails::GreenAncestor),
                Some(OLDER),
                mac,
                TAURI,
            ),
            (
                "a newer run of the head is still in progress",
                runs(vec![
                    run(RUN - 10),
                    PrRun {
                        completed: false,
                        ..run(RUN + 1)
                    },
                ]),
                Some(BEFORE),
                mac,
                NONE,
            ),
            (
                "the newest run is being run again",
                runs(vec![
                    PrRun {
                        completed: false,
                        ..run(RUN)
                    },
                    run(RUN - 10),
                ]),
                Some(BEFORE),
                mac,
                NONE,
            ),
            (
                "an older id was created later than the newest",
                runs(vec![
                    run(RUN),
                    PrRun {
                        created: Some(created(RUN) + 1),
                        ..run(RUN - 10)
                    },
                ]),
                Some(BEFORE),
                mac,
                NONE,
            ),
            (
                "the newest run has no readable creation time",
                runs(vec![
                    PrRun {
                        created: None,
                        ..run(RUN)
                    },
                    run(RUN - 10),
                ]),
                Some(BEFORE),
                mac,
                NONE,
            ),
            (
                "an older run has no readable creation time",
                runs(vec![
                    run(RUN),
                    PrRun {
                        created: None,
                        ..run(RUN - 10)
                    },
                ]),
                Some(BEFORE),
                mac,
                NONE,
            ),
            (
                "the plan selects neither job",
                d.clone(),
                Some(BEFORE),
                &["lint"],
                NONE,
            ),
            (
                "the plan selects mac tauri alone",
                d.clone(),
                Some(BEFORE),
                &["tauri_suites"],
                TAURI,
            ),
            (
                "the plan selects mac crates alone",
                d.clone(),
                Some(BEFORE),
                &["mac_crates"],
                CRATES,
            ),
            (
                "the pull request's run did not run mac crates: the push's plan decides",
                d.job("mac crates", "skipped", "skipped"),
                Some(BEFORE),
                mac,
                TAURI,
            ),
            (
                "red on the first attempt, green on a rerun: it runs",
                d.job("mac crates", "failure", "success"),
                Some(BEFORE),
                mac,
                TAURI,
            ),
            (
                "green on the first attempt, red on a later one: it runs",
                d.job("mac tauri", "success", "failure"),
                Some(BEFORE),
                mac,
                CRATES,
            ),
            (
                "a cancelled job runs",
                d.job("mac tauri", "cancelled", "cancelled"),
                Some(BEFORE),
                mac,
                CRATES,
            ),
            (
                "a timed-out job runs",
                d.job("mac crates", "timed_out", "timed_out"),
                Some(BEFORE),
                mac,
                TAURI,
            ),
            (
                "gate did not pass on the latest attempt",
                d.job("gate", "success", "failure"),
                Some(BEFORE),
                mac,
                NONE,
            ),
            (
                "the merge's tree is not the head's",
                Fake {
                    trees: ("t", "u"),
                    ..Fake::default()
                },
                Some(BEFORE),
                mac,
                NONE,
            ),
            (
                "main moved: main before the merge is no ancestor of the head",
                not(BEFORE, HEAD),
                Some(BEFORE),
                mac,
                NONE,
            ),
            (
                "a direct push: one parent",
                Fake {
                    parents: vec![sha(BEFORE)],
                    ..Fake::default()
                },
                Some(BEFORE),
                mac,
                NONE,
            ),
            (
                "an octopus merge: three parents",
                Fake {
                    parents: vec![sha(BEFORE), sha(HEAD), sha(9)],
                    ..Fake::default()
                },
                Some(BEFORE),
                mac,
                NONE,
            ),
            (
                "no run for the head",
                runs(Vec::new()),
                Some(BEFORE),
                mac,
                NONE,
            ),
            (
                "the newest run is read, whatever the listing's order",
                runs(vec![run(RUN - 10), run(RUN), run(RUN - 20)]),
                Some(BEFORE),
                mac,
                BOTH,
            ),
            (
                "a fork's run for the same head",
                runs(vec![
                    run(RUN),
                    PrRun {
                        own: false,
                        ..run(RUN - 10)
                    },
                ]),
                Some(BEFORE),
                mac,
                NONE,
            ),
            (
                "two runs for the head from two branches",
                runs(vec![
                    run(RUN),
                    PrRun {
                        branch: Some("other".to_owned()),
                        ..run(RUN - 10)
                    },
                ]),
                Some(BEFORE),
                mac,
                NONE,
            ),
            (
                "a run with no head branch",
                runs(vec![PrRun {
                    branch: None,
                    ..run(RUN)
                }]),
                Some(BEFORE),
                mac,
                NONE,
            ),
            (
                "the run names the one pull request into main, on main before the merge",
                with_pulls(vec![pull("main", BEFORE, HEAD)]),
                Some(BEFORE),
                mac,
                BOTH,
            ),
            (
                "the run's pull request has another base",
                with_pulls(vec![pull("main", OLDER, HEAD)]),
                Some(BEFORE),
                mac,
                NONE,
            ),
            (
                "the run's pull request is into another branch",
                with_pulls(vec![pull("next", BEFORE, HEAD)]),
                Some(BEFORE),
                mac,
                NONE,
            ),
            (
                "the run's pull request has another head",
                with_pulls(vec![pull("main", BEFORE, 9)]),
                Some(BEFORE),
                mac,
                NONE,
            ),
            (
                "the run names two pull requests",
                with_pulls(vec![pull("main", BEFORE, HEAD), pull("main", BEFORE, HEAD)]),
                Some(BEFORE),
                mac,
                NONE,
            ),
            (
                "the run's pull request lacks its base",
                with_pulls(vec![Pull::default()]),
                Some(BEFORE),
                mac,
                NONE,
            ),
            (
                "the parents read fails",
                fails(Fails::Parents),
                Some(BEFORE),
                mac,
                NONE,
            ),
            (
                "a tree read fails",
                fails(Fails::Tree),
                Some(BEFORE),
                mac,
                NONE,
            ),
            (
                "the ancestor check fails",
                fails(Fails::Ancestor),
                Some(BEFORE),
                mac,
                NONE,
            ),
            (
                "the runs read fails",
                fails(Fails::Runs),
                Some(BEFORE),
                mac,
                NONE,
            ),
            (
                "a jobs read fails",
                fails(Fails::Jobs),
                Some(BEFORE),
                mac,
                NONE,
            ),
        ];
        for (name, fake, green, on, want) in cases {
            let head = green.map(sha);
            let green = head.as_deref().map(|head| Green {
                head,
                changed: &fake.since,
            });
            let main = out(on);
            let got = skip(&fake, green, &main);
            let skipped: Vec<&str> = got.carried.iter().map(|c| c.job).collect();
            assert_eq!(skipped, want, "{name}: {:?}", got.notes);
            for c in &got.carried {
                assert_eq!(
                    (c.head.as_str(), c.run),
                    (sha(HEAD).as_str(), RUN),
                    "{name}"
                );
            }
            let mut expect = main.clone();
            for line in &mut expect {
                let key = line.split_once('=').unwrap().0.to_owned();
                let off = match key.as_str() {
                    "mac_crates" => want.contains(&"mac-crates"),
                    "tauri_suites" => want.contains(&"mac-tauri"),
                    _ => false,
                };
                if off {
                    *line = format!("{key}=false");
                }
            }
            let items: Vec<String> = want
                .iter()
                .map(|j| format!("{j}:{}:{RUN}", sha(HEAD)))
                .collect();
            expect.push(format!("carried={}", items.join(" ")));
            assert_eq!(got.lines, expect, "{name}");
        }
    }

    /// A skipped mac-crates leaves to the nightly what the change since the green base leaves there.
    #[test]
    fn a_skipped_mac_crates_takes_the_nightly_flag_from_the_change_since_the_green_base() {
        let fake = Fake {
            gap: Some(out(&["mac_in_nightly"])),
            ..Fake::default()
        };
        let older = sha(OLDER);
        let green = Green {
            head: &older,
            changed: &fake.since,
        };
        let got = skip(&fake, Some(green), &out(&["mac_crates"]));
        for line in ["mac_crates=false", "mac_in_nightly=true"] {
            assert!(
                got.lines.iter().any(|l| l == line),
                "{line}: {:?}",
                got.lines
            );
        }
    }

    /// The pull request runs of the head are read in every status, with their creation time; a
    /// partial page, or a run with no id, no status or no `pull_requests` list, is refused; a run of a
    /// fork's head is marked so.
    #[test]
    fn the_runs_page_is_read_strictly() {
        let repo = "o/r";
        let head = sha(HEAD);
        let r = |id: u64, event: &str, status: &str, h: &str, head_repo: &str| {
            serde_json::json!({
                "id": id, "event": event, "status": status, "head_sha": h,
                "created_at": "2026-12-03T04:19:11Z",
                "head_branch": "b", "repository": {"full_name": repo},
                "head_repository": {"full_name": head_repo},
                "pull_requests": [{"base": {"ref": "main", "sha": sha(BEFORE)}, "head": {"sha": h}}]
            })
        };
        let page = |runs: Vec<serde_json::Value>| serde_json::json!({"total_count": runs.len(), "workflow_runs": runs});
        let read = runs_from(
            &page(vec![
                r(1, "pull_request", "completed", &head, repo),
                r(2, "pull_request", "completed", &head, "fork/r"),
                r(3, "push", "completed", &head, repo),
                r(4, "pull_request", "in_progress", &head, repo),
                r(5, "pull_request", "completed", &sha(9), repo),
            ]),
            repo,
            &head,
        )
        .unwrap();
        let got: Vec<(u64, bool, bool, usize)> = read
            .iter()
            .map(|r| (r.id, r.completed, r.own, r.pulls.len()))
            .collect();
        assert_eq!(
            got,
            vec![(1, true, true, 1), (2, true, false, 1), (4, false, true, 1)]
        );
        assert_eq!(read[0].created, Some(1_796_271_551), "2026-12-03T04:19:11Z");
        assert_eq!(
            read[0].pulls[0].base_sha.as_deref(),
            Some(sha(BEFORE).as_str())
        );
        let partial = serde_json::json!({
            "total_count": 2,
            "workflow_runs": [r(1, "pull_request", "completed", &head, repo)]
        });
        assert!(runs_from(&partial, repo, &head).is_err(), "a partial page");
        let mut odd = r(1, "pull_request", "completed", &head, repo);
        odd["created_at"] = serde_json::json!("2026-12-03 04:19:11");
        let read = runs_from(&page(vec![odd]), repo, &head).unwrap();
        assert_eq!(read[0].created, None, "a time in another form");
        for field in ["pull_requests", "id", "status"] {
            let mut run = r(1, "pull_request", "completed", &head, repo);
            run.as_object_mut().unwrap().remove(field);
            assert!(
                runs_from(&page(vec![run]), repo, &head).is_err(),
                "no {field}"
            );
        }
        assert!(runs_from(&serde_json::json!({"message": "Not Found"}), repo, &head).is_err());
    }

    /// When main reached a commit is the creation time of each push run of main for it; a partial
    /// page, or such a run with no readable time, is refused; other runs are left out.
    #[test]
    fn main_reaching_a_commit_is_read_strictly() {
        let repo = "o/r";
        let commit = sha(BEFORE);
        let r = |event: &str, branch: &str, h: &str, owner: &str, at: &str| {
            serde_json::json!({
                "id": 1, "event": event, "head_branch": branch, "head_sha": h,
                "repository": {"full_name": owner}, "created_at": at
            })
        };
        let page = |runs: Vec<serde_json::Value>| serde_json::json!({"total_count": runs.len(), "workflow_runs": runs});
        let at = "2026-12-03T04:28:12Z";
        let read = reached_from(
            &page(vec![
                r("push", "main", &commit, repo, at),
                r("push", "main", &commit, repo, "2026-12-03T04:28:13Z"),
                r("workflow_dispatch", "main", &commit, repo, at),
                r("push", "next", &commit, repo, at),
                r("push", "main", &sha(9), repo, at),
                r("push", "main", &commit, "fork/r", at),
            ]),
            repo,
            &commit,
        )
        .unwrap();
        assert_eq!(read, vec![1_796_272_092, 1_796_272_093]);
        for bad in ["2026-12-03T24:28:12Z", "not a time"] {
            let page = page(vec![r("push", "main", &commit, repo, bad)]);
            assert!(reached_from(&page, repo, &commit).is_err(), "{bad}");
        }
        let partial = serde_json::json!({
            "total_count": 2,
            "workflow_runs": [r("push", "main", &commit, repo, at)]
        });
        assert!(
            reached_from(&partial, repo, &commit).is_err(),
            "a partial page"
        );
        assert_eq!(
            reached_from(&page(Vec::new()), repo, &commit).unwrap(),
            Vec::<i64>::new()
        );
    }

    /// The plan's own code is read from the workflow as whole files and folders, as its anchored
    /// pattern matches them; a piece of any other shape is refused.
    #[test]
    fn the_plans_own_code_is_read_from_the_workflow() {
        let root = crate::workspace_root().unwrap();
        let yml = std::fs::read_to_string(root.join(super::super::HOSTED_GATE_WORKFLOW)).unwrap();
        let pieces = plan_code(&yml).unwrap();
        for (path, own) in [
            (".github/workflows/nightly.yml", true),
            (".cargo/config.toml", true),
            ("xtask/src/gate_map/merged.rs", true),
            ("xtask/src/gate_map.rs", true),
            ("xtask/src/gate_map/hosted_reach.rs", false),
            ("xtask/src/gate_map.rs.orig", false),
            ("a/.github/x", false),
            ("crates/hylla-core/src/lib.rs", false),
        ] {
            assert_eq!(is_plan_code(&pieces, path), own, "{path}");
        }
        assert_eq!(
            plan_code("plan_code='^(a/|b\\.rs$'\n  plan_code+='|c\\.rs$)'").unwrap(),
            ["a/", "b.rs", "c.rs"]
        );
        for bad in [
            "plan_code='^(a\\.rs$|b.rs$)'",
            "plan_code='^(a\\.rs)'",
            "plan_code='^(xtask/.*$)'",
            "plan_code='(a\\.rs$)'",
            "plan_code='^(xtask/$)'",
            "plan_code='^(a\\.rs$'\nplan_code+=\"|b\\.rs$)\"",
            "plan_code='^(a\\.rs$'\nplan_code=\"$plan_code|b\\.rs$)\"",
            "plan_code='^(a\\.rs$)'\nplan_code='^(b\\.rs$)'",
            "plan_code+='^(a\\.rs$)'",
            "plan_code='^(a\\.rs$'\nx=1; plan_code+='|b\\.rs$)'",
            "plan_code='^(a\\.rs$'\nplan_code+='|b'\"\\.rs$)\"",
            "no pattern here",
        ] {
            assert!(plan_code(bad).is_err(), "{bad}");
        }
    }

    /// The workflow wires the skip: on a push, plain git reads the merge's changed paths and passes
    /// `--merged` only when none is the plan's own code; the plan's code list names this file;
    /// the macOS jobs run by the outputs the skip writes; the carried line is an output; the verdict
    /// passes a job the plan left out.
    #[test]
    fn the_hosted_gate_wires_the_merged_skip() {
        let root = crate::workspace_root().unwrap();
        let yml = std::fs::read_to_string(root.join(super::super::HOSTED_GATE_WORKFLOW)).unwrap();
        let at = |text: &str| {
            yml.find(text)
                .unwrap_or_else(|| panic!("hosted-gate.yml lacks: {text}"))
        };
        let code = at("|xtask/src/gate_map/merged\\.rs$'");
        let diff = at("if changed=\"$(git diff --name-only --no-renames HEAD^1 HEAD)\"; then");
        let own = at("mine=\"$(grep -E -m 1 \"$plan_code\" <<< \"$changed\" || true)\"");
        let flag = at("merged=(--merged)");
        let call = at(
            "cargo xtask gate-plan --github-output --event \"$EVENT\" --base \"$BEFORE_SHA\" --since-green \"${merged[@]}\"",
        );
        assert!(code < diff && diff < own && own < flag && flag < call);
        for line in [
            "merged=()",
            "carried: ${{ steps.plan.outputs.carried }}",
            "mac_crates: ${{ steps.plan.outputs.mac_crates }}",
            "tauri_suites: ${{ steps.plan.outputs.tauri_suites }}",
            "mac_in_nightly: ${{ steps.plan.outputs.mac_in_nightly }}",
            "&& needs.changes.outputs.mac_crates == 'true' }}",
            "&& needs.changes.outputs.tauri_suites == 'true' }}",
            "elif [ \"$2\" = false ] && [ \"$result\" != success ] && [ \"$result\" != skipped ]; then",
            "check mac-crates \"$(selected \"$MAC\")\"",
            "check mac-tauri \"$(selected \"$TAURI\")\"",
            "case \"$EVENT ${CARRIED:-} \" in",
            "push*\" mac-crates:\"*) echo \"::notice::mac crates did not run: the merged pull request's run passed it on the same files, and the merges before it since the green run of main touch no file with macOS-specific code in the macOS packages they reach. Those run in the nightly. Developer's ruling on card 8ea1e833.\" ;;",
        ] {
            assert!(yml.contains(line), "hosted-gate.yml lacks: {line}");
        }
        // The pull request runs the skip reads are only ever runs of pull requests into main.
        assert!(yml.contains("on:\n    pull_request:\n        branches: [main]\n"));
        for job in MAC_JOBS {
            assert!(
                GROUPS.iter().any(|g| g.jobs == [job]),
                "the carry has a group of {job} alone"
            );
        }
    }
}
