//! The hosted gate's skip of a merged pull request's macOS jobs: on a push to main, a macOS job
//! (`mac crates`, `mac tauri`) does not run again when the merged pull request's own run
//! already passed it on the very same files.
//!
//! `gate-plan --github-output --event push --base <before> --since-green --merged` plans the
//! push as [`super::push_base`] says, then reads the pushed head M and the hosted gate's runs of
//! the pull request it merged. A macOS job the push's plan selects is skipped, and named in the
//! `carried` output as the carry names its jobs ([`super::carry`]), only when all of these hold:
//!
//! - M is a merge of exactly two parents; the pull request's head H is M's second parent.
//! - M's first parent, main before the merge, is an ancestor of H, and M's tree is H's tree.
//!   Main takes no force push (its ruleset), so the base the pull request's run merged H into was
//!   an ancestor of M's first parent and so of H: that run tested H's own tree, which is M's.
//! - The newest completed pull request run of the hosted gate for H is from this repository, as
//!   is every such run, and they agree on the head branch. The workflow runs on pull requests into
//!   main only. GitHub empties a run's `pull_requests` once its pull request is merged; when the
//!   list is not empty, it must hold one pull request into main with head H whose base is M's
//!   first parent.
//! - In that run the job concluded `success` on the first attempt and on the latest, and `gate`
//!   concluded `success` on the latest. A job green only by a rerun runs again.
//! - For `mac crates`, which runs only the plan's packages and hand-over scope: the push's
//!   green base G ([`super::push_base`]) is M's first parent, or the plan of the change from G to M's
//!   first parent selects neither the job nor its hand-over tests. So an earlier merge's macOS work
//!   that no run of main has passed yet is never hidden behind this one. With no green base it
//!   runs. A skipped job leaves to the nightly what that change leaves there (`mac_in_nightly`).
//!   `mac tauri` runs both Tauri crates whole in every run, so the same tree is enough for it.
//!
//! A job the pull request's run did not run (not selected there, or carried) runs as the push's
//! plan says. The workflow passes `--merged` only when the merge changed no file the plan is built
//! from (its Plan step's `plan_code`), so the gate's own code never judges itself. Any doubt runs
//! the job: a failed or partial read, a missing field, runs that disagree.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, bail};

use super::carry::{
    self, Carried, GROUPS, Group, Job, Outcome, carried_line, gh_api, hosted_gate_runs,
    is_ancestor, is_commit_id, jobs_from, main_selects, parse, run_jobs, since_selects,
};
use super::{
    Packages, READS, Target, delta_for, github_output, hosted_mac_paths, mac_rule, plan_with, short,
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

/// One completed pull request run of the hosted gate for the merged head.
#[derive(Clone, Debug)]
pub struct PrRun {
    pub id: u64,
    /// The run and its head both belong to this repository: no fork's run.
    pub own: bool,
    /// The pull request's head branch.
    pub branch: Option<String>,
    pub pulls: Vec<Pull>,
}

/// What the skip reads: git in the checkout of the pushed head, GitHub's runs and jobs, and the
/// plan of a change between two commits.
pub trait Merge {
    /// The pushed head's parents, in order.
    fn parents(&self) -> Result<Vec<String>>;
    /// The tree of `rev`; `HEAD` is the pushed head.
    fn tree(&self, rev: &str) -> Result<String>;
    /// Whether `commit` is an ancestor of `of`, or `of` itself.
    fn ancestor(&self, commit: &str, of: &str) -> Result<bool>;
    /// Every completed pull request run of the hosted gate whose head is `head`.
    fn runs(&self, head: &str) -> Result<Vec<PrRun>>;
    /// The jobs of run `run` on its first attempt.
    fn first_jobs(&self, run: u64) -> Result<Vec<Job>>;
    /// The jobs of run `run` on its latest attempt.
    fn latest_jobs(&self, run: u64) -> Result<Vec<Job>>;
    /// The `--github-output` lines of the change from `from` to `to`, each changed file read in
    /// the pushed head's working tree and at `from`.
    fn gap(&self, from: &str, to: &str) -> Result<Vec<String>>;
}

/// The merged pull request's run that may stand for this push's.
struct Merged {
    /// Main before the merge: M's first parent.
    before: String,
    /// The pull request's head: M's second parent.
    head: String,
    run: u64,
    first: Vec<Job>,
    latest: Vec<Job>,
}

/// The conclusion of job `name` in `jobs`.
fn conclusion<'a>(jobs: &'a [Job], name: &str) -> Option<&'a str> {
    jobs.iter()
        .find(|j| j.name == name)
        .and_then(|j| j.conclusion.as_deref())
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
        return Ok(Err(format!(
            "no completed pull request run for {}",
            short(head)
        )));
    };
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
        first,
        latest,
    }))
}

/// Why mac-crates runs although the merged run passed it, from the change between the push's green
/// base `green` and main before the merge; or the outputs it takes from that change.
fn gap_rule(
    edges: &dyn Merge,
    g: &Group,
    green: Option<&str>,
    before: &str,
) -> Result<BTreeMap<String, String>, String> {
    let Some(green) = green else {
        return Err("no green run of main to plan from".to_owned());
    };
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

/// The push's plan `main`, less each macOS job the merged pull request's run passed on the
/// same files. `green` is the head of the push's green base, `None` when every job runs.
pub fn skip(edges: &dyn Merge, green: Option<&str>, main: &[String]) -> Outcome {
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
        let from_gap = if g.jobs.contains(&MAC_CRATES) {
            match gap_rule(edges, g, green, &merged.before) {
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

/// The completed pull request runs for `head` on one `workflow_runs` page of `repo`
/// (`owner/name`). A page that lists fewer runs than it counts, or a run with no id or no
/// `pull_requests` list, is refused.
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
        .filter(|r| {
            r["event"] == "pull_request" && r["status"] == "completed" && r["head_sha"] == head
        })
        .map(|r| {
            let id = r["id"].as_u64().context("a run has no id")?;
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
                own: r["repository"]["full_name"] == repo
                    && r["head_repository"]["full_name"] == repo,
                branch: r["head_branch"].as_str().map(str::to_owned),
                pulls,
            })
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
                "status=completed".to_owned(),
                format!("head_sha={head}"),
                format!("per_page={RUNS_LISTED}"),
            ],
        )?;
        runs_from(&page, &self.repo, head)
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

    /// Which read fails.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Fails {
        None,
        Parents,
        Tree,
        Ancestor,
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
        /// Each job's conclusion on the first and on the latest attempt.
        jobs: Vec<(&'static str, &'static str, &'static str)>,
        /// The gap plan's lines; `None`: it cannot be measured.
        gap: Option<Vec<String>>,
        fails: Fails,
    }

    fn run(id: u64) -> PrRun {
        PrRun {
            id,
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
            Ok(!self
                .not_ancestors
                .contains(&(commit.to_owned(), of.to_owned())))
        }
        fn runs(&self, head: &str) -> Result<Vec<PrRun>> {
            self.fail(Fails::Runs)?;
            assert_eq!(head, sha(HEAD), "the runs of the second parent are read");
            Ok(self.runs.clone())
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
                "no green base: mac crates runs, mac tauri needs only the same tree",
                d.clone(),
                None,
                mac,
                TAURI,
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
                "no completed run for the head",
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
            let green = green.map(sha);
            let main = out(on);
            let got = skip(&fake, green.as_deref(), &main);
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
        let got = skip(&fake, Some(&sha(OLDER)), &out(&["mac_crates"]));
        for line in ["mac_crates=false", "mac_in_nightly=true"] {
            assert!(
                got.lines.iter().any(|l| l == line),
                "{line}: {:?}",
                got.lines
            );
        }
    }

    /// Only completed pull request runs of the head are read; a partial page, or a run with no id
    /// or no `pull_requests` list, is refused; a run of a fork's head is marked so.
    #[test]
    fn the_runs_page_is_read_strictly() {
        let repo = "o/r";
        let head = sha(HEAD);
        let r = |id: u64, event: &str, status: &str, h: &str, head_repo: &str| {
            serde_json::json!({
                "id": id, "event": event, "status": status, "head_sha": h,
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
        let got: Vec<(u64, bool, usize)> =
            read.iter().map(|r| (r.id, r.own, r.pulls.len())).collect();
        assert_eq!(got, vec![(1, true, 1), (2, false, 1)]);
        assert_eq!(
            read[0].pulls[0].base_sha.as_deref(),
            Some(sha(BEFORE).as_str())
        );
        let partial = serde_json::json!({
            "total_count": 2,
            "workflow_runs": [r(1, "pull_request", "completed", &head, repo)]
        });
        assert!(runs_from(&partial, repo, &head).is_err(), "a partial page");
        for field in ["pull_requests", "id"] {
            let mut run = r(1, "pull_request", "completed", &head, repo);
            run.as_object_mut().unwrap().remove(field);
            assert!(
                runs_from(&page(vec![run]), repo, &head).is_err(),
                "no {field}"
            );
        }
        assert!(runs_from(&serde_json::json!({"message": "Not Found"}), repo, &head).is_err());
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
