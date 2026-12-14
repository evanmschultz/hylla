//! The base a push to main is planned from: the head of the newest push run of the hosted gate on
//! main that passed, among those whose head is an ancestor of the pushed head.
//!
//! `gate-plan --github-output --event push --base <before> --since-green` plans the change from
//! that head to the pushed head with the gate map, as a pull request is planned from its base, so a
//! push run runs only the jobs that change reaches. The base is the last green run, not `before`:
//! a newer push to main can replace a waiting run of an older one, and a red run proves nothing for
//! the jobs it failed, so the change since the last green run is what no run on main has passed
//! yet. A red or cancelled run does not move the base.
//!
//! A run is green when its own `gate` job concluded `success` on the run's first attempt. The
//! run's conclusion alone is not enough: a run whose every job was skipped (the repository private)
//! concludes `success` too, on a tree nothing tested. A pass on a later attempt is a rerun, and
//! the landing names every rerun, so it is never a base, as the carry never takes one.
//!
//! Why a green run is enough: it passed every job its own change reached, and each job it left out
//! had passed on its own base, back to a run that ran every job. So every job passed on a green
//! run's tree, and a job the change since does not reach reads only files that are the same as
//! there. What the map leaves to the nightly (`mac_in_nightly`) stays there. Two kinds of job
//! judge more than the files ([`DAY_BOUND`]): lint fails an advisory ignore whose date has come
//! ([`gate_stamp::DATED`]), and the dependency scans judge advisories that change with the world.
//! When the base run started on an earlier UTC day than today, or either day cannot be read, they
//! run whatever the change reaches.
//!
//! Any doubt runs every job: a `before` that names no commit or is no ancestor of the pushed head
//! (GitHub's all-zero id, a force push), a failed API read, no green ancestor run among the newest
//! [`RUNS_READ`] completed push runs, or a change since the base that cannot be measured.

use std::path::Path;

use anyhow::{Context, Result};

use super::carry::{
    Job, hosted_gate_runs, is_ancestor, is_commit_id, run_jobs, utc_day, utc_today,
};
use super::short;
use crate::gate_stamp;

/// The most completed push runs of main the walk reads, newest first.
pub const RUNS_READ: usize = 20;

/// The fan-in job whose pass makes a run green, as the jobs API names it.
const GATE_JOB: &str = "gate";

/// The dependency scans' job: its verdict follows the advisories of the day.
const DEPS_SECURITY: &str = "deps-security";

/// The jobs a push runs whatever its change reaches when its base run started on an earlier UTC
/// day: the dated jobs ([`gate_stamp::DATED`]) and the dependency scans.
pub fn day_bound() -> impl Iterator<Item = &'static str> {
    gate_stamp::DATED.iter().copied().chain([DEPS_SECURITY])
}

/// One completed push run of the hosted gate on main.
#[derive(Clone, Debug)]
pub struct MainRun {
    pub id: u64,
    /// The pushed commit the run judged.
    pub head: String,
    /// The run concluded `success`. Its `gate` job is read before it counts as green.
    pub success: bool,
    /// The run's attempt; `None` when the page does not give it.
    pub attempt: Option<u64>,
    /// The UTC date its latest attempt started, as days since 1970-01-01; `None` when the page
    /// does not give it in GitHub's form.
    pub started_day: Option<i64>,
}

/// What the base choice reads: GitHub's runs and jobs, git, and the clock.
pub trait MainRuns {
    /// The completed push runs of the hosted gate on main.
    fn runs(&self) -> Result<Vec<MainRun>>;
    /// The latest attempt's jobs of one run.
    fn jobs(&self, run: u64) -> Result<Vec<Job>>;
    /// Whether `commit` is an ancestor of the pushed head, or the pushed head itself.
    fn ancestor(&self, commit: &str) -> Result<bool>;
    /// Today's UTC date, as days since 1970-01-01.
    fn today(&self) -> Result<i64>;
}

/// Where a push run's plan starts.
#[derive(Debug, PartialEq, Eq)]
pub enum Base {
    /// The head of the newest green push run, an ancestor of the pushed head. `day_bound` says
    /// why the [`day_bound`] jobs run whatever the change reaches; `None` when the run started
    /// today.
    Green {
        head: String,
        run: u64,
        day_bound: Option<String>,
    },
    /// Every job runs, for this reason.
    Every(String),
}

/// The base of a push whose `before` resolved to `before` (`None` when it names no commit).
pub fn base(edges: &dyn MainRuns, before: Option<&str>) -> Base {
    walk(edges, before).unwrap_or_else(|e| Base::Every(format!("{e:#}")))
}

fn walk(edges: &dyn MainRuns, before: Option<&str>) -> Result<Base> {
    let Some(before) = before.filter(|b| !b.is_empty()) else {
        return Ok(Base::Every("the push names no commit before it".to_owned()));
    };
    if !edges.ancestor(before)? {
        return Ok(Base::Every(format!(
            "main's commit before the push, {}, is no ancestor of it: a force push",
            short(before)
        )));
    }
    let mut runs = edges.runs()?;
    runs.sort_by_key(|r| std::cmp::Reverse(r.id));
    for run in runs.iter().take(RUNS_READ) {
        if !run.success || run.attempt != Some(1) || !edges.ancestor(&run.head)? {
            continue;
        }
        if !gate_passed(&edges.jobs(run.id)?) {
            continue;
        }
        let day_bound = match (edges.today(), run.started_day) {
            (Ok(t), Some(d)) if t == d => None,
            (Err(e), _) => Some(format!("today's UTC date cannot be read: {e:#}")),
            (Ok(_), Some(_)) => Some(format!("run {} started on an earlier UTC day", run.id)),
            (Ok(_), None) => Some(format!("run {} has no readable start time", run.id)),
        };
        return Ok(Base::Green {
            head: run.head.clone(),
            run: run.id,
            day_bound,
        });
    }
    Ok(Base::Every(format!(
        "no green push run of main whose head is an ancestor among the newest {RUNS_READ}"
    )))
}

/// Whether the run's own `gate` job concluded `success`.
fn gate_passed(jobs: &[Job]) -> bool {
    jobs.iter()
        .any(|j| j.name == GATE_JOB && j.conclusion.as_deref() == Some("success"))
}

/// `lines`, `gate-plan --github-output` lines, with each [`day_bound`] job selected.
pub fn select_day_bound(lines: Vec<String>) -> Vec<String> {
    lines
        .into_iter()
        .map(|line| match line.split_once('=') {
            Some((key, _)) if day_bound().any(|j| j.replace('-', "_") == key) => {
                format!("{key}=true")
            }
            _ => line,
        })
        .collect()
}

/// The completed push runs of main on one `workflow_runs` page. A run with another event, branch
/// or status, or with no id or no full head commit id, is left out.
fn runs_from(page: &serde_json::Value) -> Result<Vec<MainRun>> {
    let list = page["workflow_runs"]
        .as_array()
        .context("the runs page has no workflow_runs list")?;
    Ok(list
        .iter()
        .filter(|r| {
            r["event"] == "push" && r["status"] == "completed" && r["head_branch"] == "main"
        })
        .filter_map(|r| {
            let head = r["head_sha"].as_str().filter(|h| is_commit_id(h))?;
            Some(MainRun {
                id: r["id"].as_u64()?,
                head: head.to_owned(),
                success: r["conclusion"] == "success",
                attempt: r["run_attempt"].as_u64(),
                started_day: r["run_started_at"].as_str().and_then(utc_day),
            })
        })
        .collect())
}

/// The real edges: `gh api` with the job's token, git in the checkout of the pushed head, and the
/// system clock.
pub struct GitHub<'a> {
    pub root: &'a Path,
    /// `owner/name`.
    pub repo: String,
}

impl MainRuns for GitHub<'_> {
    fn runs(&self) -> Result<Vec<MainRun>> {
        let page = hosted_gate_runs(
            &self.repo,
            &[
                "event=push".to_owned(),
                "branch=main".to_owned(),
                "status=completed".to_owned(),
                format!("per_page={RUNS_READ}"),
            ],
        )?;
        runs_from(&page)
    }

    fn jobs(&self, run: u64) -> Result<Vec<Job>> {
        run_jobs(&self.repo, run)
    }

    fn ancestor(&self, commit: &str) -> Result<bool> {
        is_ancestor(self.root, commit, "HEAD")
    }

    fn today(&self) -> Result<i64> {
        utc_today()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use anyhow::bail;

    use super::*;

    const NIGHTLY_WORKFLOW: &str = ".github/workflows/nightly.yml";
    const MAC_CACHE_WORKFLOW: &str = ".github/workflows/mac-cache.yml";

    /// A commit id made of one number.
    fn sha(n: u64) -> String {
        format!("{n:040x}")
    }

    /// Today in the fakes, as days since 1970-01-01.
    const TODAY: i64 = 20_000;

    /// A run on its first attempt, started today.
    fn run(id: u64, head: u64, conclusion: &str) -> MainRun {
        MainRun {
            id,
            head: sha(head),
            success: conclusion == "success",
            attempt: Some(1),
            started_day: Some(TODAY),
        }
    }

    #[derive(Default)]
    struct Fake {
        runs: Vec<MainRun>,
        runs_fail: bool,
        /// Each run's `gate` conclusion where it is not `success`; `None`: no gate job.
        gate: BTreeMap<u64, Option<&'static str>>,
        jobs_fail: bool,
        not_ancestors: BTreeSet<String>,
        ancestor_fails: bool,
        clock_fails: bool,
    }

    impl MainRuns for Fake {
        fn runs(&self) -> Result<Vec<MainRun>> {
            if self.runs_fail {
                bail!("gh api failed: HTTP 502");
            }
            Ok(self.runs.clone())
        }
        fn jobs(&self, run: u64) -> Result<Vec<Job>> {
            if self.jobs_fail {
                bail!("gh api failed for run {run}");
            }
            let job = |name: &str, conclusion: Option<&str>| Job {
                name: name.to_owned(),
                conclusion: conclusion.map(str::to_owned),
                steps: Vec::new(),
            };
            let mut jobs = vec![job("changes", Some("success"))];
            match self.gate.get(&run) {
                None => jobs.push(job(GATE_JOB, Some("success"))),
                Some(Some(c)) => jobs.push(job(GATE_JOB, Some(c))),
                Some(None) => {}
            }
            Ok(jobs)
        }
        fn ancestor(&self, commit: &str) -> Result<bool> {
            if self.ancestor_fails {
                bail!("git merge-base --is-ancestor failed");
            }
            Ok(!self.not_ancestors.contains(commit))
        }
        fn today(&self) -> Result<i64> {
            if self.clock_fails {
                bail!("no clock");
            }
            Ok(TODAY)
        }
    }

    fn runs(list: Vec<MainRun>) -> Fake {
        Fake {
            runs: list,
            ..Fake::default()
        }
    }

    /// A base: its run, its head, and whether the day-bound jobs run whatever the change reaches.
    type Want = Option<(u64, u64, bool)>;

    /// (case, fake, `before`, the green base, or `None` for every job)
    type Case<'a> = (&'a str, Fake, Option<&'a str>, Want);

    /// The base is the newest green ancestor run: its `gate` passed on its first attempt. A red,
    /// cancelled, rerun or all-skipped run does not move it; any doubt runs every job; a base run
    /// that did not start today runs the day-bound jobs.
    #[test]
    fn a_push_is_planned_from_the_newest_green_run_of_main() {
        let before = sha(100);
        let b = Some(before.as_str());
        let twenty_red: Vec<MainRun> = (2..=21).map(|i| run(i, i, "failure")).collect();
        let nineteen_red_then_green: Vec<MainRun> = (3..=21)
            .map(|i| run(i, i, "failure"))
            .chain([run(2, 2, "success"), run(1, 1, "success")])
            .collect();
        let started = |day: Option<i64>| MainRun {
            started_day: day,
            ..run(7, 7, "success")
        };
        let attempt = |a: Option<u64>| MainRun {
            attempt: a,
            ..run(8, 8, "success")
        };
        let cases: Vec<Case> = vec![
            ("no earlier run", Fake::default(), b, None),
            (
                "an earlier green run: plan since it",
                runs(vec![run(7, 7, "success")]),
                b,
                Some((7, 7, false)),
            ),
            (
                "the newest is red: the base stays on the older green run",
                runs(vec![run(8, 8, "failure"), run(7, 7, "success")]),
                b,
                Some((7, 7, false)),
            ),
            (
                "the newest was cancelled: the older green run",
                runs(vec![run(8, 8, "cancelled"), run(7, 7, "success")]),
                b,
                Some((7, 7, false)),
            ),
            (
                "the listing's order does not matter: the newest id wins",
                runs(vec![run(5, 5, "success"), run(9, 9, "success")]),
                b,
                Some((9, 9, false)),
            ),
            (
                "a green run whose head is no ancestor is passed over",
                Fake {
                    not_ancestors: BTreeSet::from([sha(8)]),
                    ..runs(vec![run(8, 8, "success"), run(7, 7, "success")])
                },
                b,
                Some((7, 7, false)),
            ),
            (
                "a run green on its second attempt is a rerun: passed over",
                runs(vec![attempt(Some(2)), run(7, 7, "success")]),
                b,
                Some((7, 7, false)),
            ),
            (
                "a run whose attempt is not given is passed over",
                runs(vec![attempt(None), run(7, 7, "success")]),
                b,
                Some((7, 7, false)),
            ),
            (
                "a success whose gate was skipped (every job skipped) is passed over",
                Fake {
                    gate: BTreeMap::from([(8, Some("skipped"))]),
                    ..runs(vec![run(8, 8, "success"), run(7, 7, "success")])
                },
                b,
                Some((7, 7, false)),
            ),
            (
                "a success with no gate job is passed over",
                Fake {
                    gate: BTreeMap::from([(8, None)]),
                    ..runs(vec![run(8, 8, "success"), run(7, 7, "success")])
                },
                b,
                Some((7, 7, false)),
            ),
            (
                "no run whose gate passed",
                Fake {
                    gate: BTreeMap::from([(7, Some("failure"))]),
                    ..runs(vec![run(7, 7, "success")])
                },
                b,
                None,
            ),
            (
                "the jobs read fails",
                Fake {
                    jobs_fail: true,
                    ..runs(vec![run(7, 7, "success")])
                },
                b,
                None,
            ),
            (
                "the base run started today: the day-bound jobs follow the change",
                runs(vec![started(Some(TODAY))]),
                b,
                Some((7, 7, false)),
            ),
            (
                "the base run started on an earlier UTC day: the day-bound jobs run",
                runs(vec![started(Some(TODAY - 1))]),
                b,
                Some((7, 7, true)),
            ),
            (
                "the base run's start is missing or unreadable: the day-bound jobs run",
                runs(vec![started(None)]),
                b,
                Some((7, 7, true)),
            ),
            (
                "today cannot be read: the day-bound jobs run",
                Fake {
                    clock_fails: true,
                    ..runs(vec![run(7, 7, "success")])
                },
                b,
                Some((7, 7, true)),
            ),
            (
                "only red and cancelled runs",
                runs(vec![run(8, 8, "failure"), run(7, 7, "cancelled")]),
                b,
                None,
            ),
            (
                "before is GitHub's all-zero id, which resolves to nothing",
                runs(vec![run(7, 7, "success")]),
                None,
                None,
            ),
            (
                "before is no ancestor: a force push",
                Fake {
                    not_ancestors: BTreeSet::from([before.clone()]),
                    ..runs(vec![run(7, 7, "success")])
                },
                b,
                None,
            ),
            (
                "the runs read fails",
                Fake {
                    runs_fail: true,
                    ..runs(vec![run(7, 7, "success")])
                },
                b,
                None,
            ),
            (
                "the ancestor check fails",
                Fake {
                    ancestor_fails: true,
                    ..runs(vec![run(7, 7, "success")])
                },
                b,
                None,
            ),
            (
                "the green run is past the newest RUNS_READ",
                runs(
                    twenty_red
                        .into_iter()
                        .chain([run(1, 1, "success")])
                        .collect(),
                ),
                b,
                None,
            ),
            (
                "the green run is the last of the newest RUNS_READ",
                runs(nineteen_red_then_green),
                b,
                Some((2, 2, false)),
            ),
        ];
        assert_eq!(RUNS_READ, 20, "the bound cases count on twenty runs");
        for (name, fake, before, want) in cases {
            let got = base(&fake, before);
            match want {
                Some((run, head, bound)) => match &got {
                    Base::Green {
                        head: h,
                        run: r,
                        day_bound,
                    } => {
                        assert_eq!((*r, h.as_str()), (run, sha(head).as_str()), "{name}");
                        assert_eq!(day_bound.is_some(), bound, "{name}: {day_bound:?}");
                    }
                    Base::Every(why) => panic!("{name}: every job: {why}"),
                },
                None => assert!(matches!(got, Base::Every(_)), "{name}: {got:?}"),
            }
        }
    }

    /// A base run of an earlier day selects lint and the dependency scans, and nothing else.
    #[test]
    fn an_earlier_days_base_selects_the_day_bound_jobs_only() {
        let lines: Vec<String> = [
            "lint=false",
            "test=false",
            "tauri_suites=false",
            "frontend_static=false",
            "frontend_unit=true",
            "e2e=false",
            "deps_security=false",
            "test_packages=",
            "mac_crates=false",
            "mac_packages=",
            "mac_in_nightly=false",
        ]
        .map(str::to_owned)
        .to_vec();
        let got = select_day_bound(lines.clone());
        let flipped: Vec<(&str, &str)> = lines
            .iter()
            .zip(&got)
            .filter(|(a, b)| a != b)
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        assert_eq!(
            flipped,
            vec![
                ("lint=false", "lint=true"),
                ("deps_security=false", "deps_security=true")
            ]
        );
        // The names are the map's own: a renamed job would select nothing here.
        let day_bound: Vec<&str> = day_bound().collect();
        assert_eq!(day_bound, ["lint", "deps-security"]);
        assert!(super::super::TIER_JOBS.iter().any(|(j, _)| *j == "lint"));
        assert!(
            super::super::PATH_JOBS
                .iter()
                .any(|j| j.job == DEPS_SECURITY)
        );
    }

    /// Only completed push runs of main with an id and a full head commit id are read, with their
    /// attempt and the UTC day they started.
    #[test]
    fn the_runs_page_is_read_strictly() {
        let page = serde_json::json!({"workflow_runs": [
            {"id": 1, "head_sha": sha(1), "event": "push", "status": "completed", "head_branch": "main", "conclusion": "success", "run_attempt": 1, "run_started_at": "2026-12-01T23:59:59Z"},
            {"id": 2, "head_sha": sha(2), "event": "push", "status": "completed", "head_branch": "main", "conclusion": "failure", "run_attempt": 2, "run_started_at": "2026-12-01 23:59:59"},
            {"id": 3, "head_sha": sha(3), "event": "push", "status": "completed", "head_branch": "main", "conclusion": "cancelled"},
            {"id": 4, "head_sha": sha(4), "event": "pull_request", "status": "completed", "head_branch": "main", "conclusion": "success"},
            {"id": 5, "head_sha": sha(5), "event": "push", "status": "completed", "head_branch": "other", "conclusion": "success"},
            {"id": 6, "head_sha": sha(6), "event": "push", "status": "in_progress", "head_branch": "main", "conclusion": null},
            {"id": 7, "head_sha": "abc", "event": "push", "status": "completed", "head_branch": "main", "conclusion": "success"},
            {"head_sha": sha(8), "event": "push", "status": "completed", "head_branch": "main", "conclusion": "success"},
            {"id": 9, "head_sha": sha(9), "event": "workflow_dispatch", "status": "completed", "head_branch": "main", "conclusion": "success"}
        ]});
        let read: Vec<(u64, bool, Option<u64>, Option<i64>)> = runs_from(&page)
            .unwrap()
            .iter()
            .map(|r| (r.id, r.success, r.attempt, r.started_day))
            .collect();
        let dec1 = utc_day("2026-12-01T00:00:00Z").unwrap();
        assert_eq!(
            read,
            vec![
                (1, true, Some(1), Some(dec1)),
                (2, false, Some(2), None),
                (3, false, None, None)
            ]
        );
        assert!(runs_from(&serde_json::json!({"message": "Not Found"})).is_err());
    }

    /// The workflow plans a push from the newest green run and says so. Only a pull request's
    /// newer run cancels its older one: a push run of main runs to its end, since main's runs take
    /// longer than the time between merges, and GitHub replaces a waiting push run with the newer
    /// one, which plans from the last green run. A run by hand keeps its own group.
    #[test]
    fn the_hosted_gate_plans_pushes_from_green_and_cancels_only_pull_requests() {
        let root = crate::workspace_root().unwrap();
        let yml = std::fs::read_to_string(root.join(super::super::HOSTED_GATE_WORKFLOW)).unwrap();
        for line in [
            "group: hosted-gate-${{ github.event.pull_request.number || format('{0}-{1}', github.ref, github.event_name) }}",
            "cancel-in-progress: ${{ github.event_name == 'pull_request' }}",
            "cargo xtask gate-plan --github-output --event \"$EVENT\" --base \"$BEFORE_SHA\" --since-green",
            "push_base: ${{ steps.plan.outputs.push_base }}",
            "PUSH_BASE: ${{ needs.changes.outputs.push_base }}",
            "actions: read",
            "GH_TOKEN: ${{ github.token }}",
        ] {
            assert!(yml.contains(line), "hosted-gate.yml lacks: {line}");
        }
        let cancels: Vec<&str> = yml
            .lines()
            .filter(|l| l.trim_start().starts_with("cancel-in-progress:"))
            .collect();
        assert_eq!(cancels.len(), 1, "one concurrency rule: {cancels:?}");
    }

    /// A pull request that changes the plan's own code or the workflow does not let that code
    /// judge itself: before the plan's outputs are written, plain git reads the changed paths, and
    /// any of those paths, or a git error, runs the plan of every job with nothing carried and
    /// checks that each selection is `true`. xtask files no hosted command runs, and test code, are
    /// not in the list (`hosted_reach::the_plan_guard_names_every_reached_file`).
    #[test]
    fn a_pull_request_that_changes_the_plans_own_code_runs_every_job() {
        let root = crate::workspace_root().unwrap();
        let yml = std::fs::read_to_string(root.join(super::super::HOSTED_GATE_WORKFLOW)).unwrap();
        let start = yml
            .find("            - name: Plan\n")
            .expect("the changes job's Plan step");
        let step = &yml[start..];
        let step = &step[..step[1..]
            .find("\n            - name: ")
            .map_or(step.len(), |i| i + 1)];
        let at = |text: &str| {
            step.find(text)
                .unwrap_or_else(|| panic!("the Plan step lacks: {text}"))
        };
        let pattern: String = step
            .lines()
            .filter_map(|l| {
                let l = l.trim();
                l.strip_prefix("plan_code='")
                    .or_else(|| l.strip_prefix("plan_code+='"))
                    .and_then(|rest| rest.strip_suffix('\''))
            })
            .collect();
        let read = at(
            "if mb=\"$(git merge-base \"$BASE_SHA\" HEAD)\" && changed=\"$(git diff --name-only --no-renames \"$mb\" HEAD)\"; then",
        );
        let unread = at("own=\"the pull request's changed paths, which git cannot read\"");
        let every = at(
            "cargo xtask gate-plan --github-output --event workflow_dispatch > \"$RUNNER_TEMP/plan\"",
        );
        let check = at(
            "for job in lint test tauri_suites frontend_static frontend_unit deps_security mac_crates; do",
        );
        let carry = at("--carry \"$HEAD_SHA\"");
        let written = at("cat \"$RUNNER_TEMP/plan\" >> \"$GITHUB_OUTPUT\"");
        assert!(at("plan_code='") < read && read < unread && unread < every);
        assert!(every < check && check < carry && carry < written);
        let guards = &step[step[check..].find("done\n").unwrap() + check + 5
            ..at("if [[ \"$(grep '^frontend_selection='")];
        let dir = tempfile::tempdir().unwrap();
        for (archive, filter, docs, accept) in [
            ("--workspace", "not group(=timing)", "--workspace", true),
            ("xtask", "not group(=timing)", "--workspace", false),
            ("--workspace", "package(=xtask)", "--workspace", false),
            (
                "--workspace\narchive_packages=xtask",
                "not group(=timing)",
                "--workspace",
                false,
            ),
            (
                "--workspace",
                "not group(=timing)\ntest_filter=package(=xtask)",
                "--workspace",
                false,
            ),
            (
                "--workspace",
                "not group(=timing)",
                "--workspace\ntest_packages=xtask",
                false,
            ),
        ] {
            let plan =
                format!("archive_packages={archive}\ntest_filter={filter}\ntest_packages={docs}\n");
            std::fs::write(dir.path().join("plan"), &plan).unwrap();
            let output = std::process::Command::new("bash")
                .args(["-eu", "-c", guards])
                .env("RUNNER_TEMP", dir.path())
                .output()
                .unwrap();
            assert_eq!(output.status.success(), accept, "{plan}");
        }
        let re = |path: &str| grep_finds(&pattern, path);
        for path in [
            ".github/workflows/hosted-gate.yml",
            ".cargo/config.toml",
            "xtask/Cargo.toml",
            "xtask/src/main.rs",
            "xtask/src/lib.rs",
            "xtask/src/gate_map.rs",
            "xtask/src/gate_map/carry.rs",
            "xtask/src/gate_map/merged.rs",
            "xtask/src/gate_stamp.rs",
            "xtask/src/ci_job.rs",
            "xtask/src/ci_job/reruns.rs",
            "xtask/src/cargo_delta.rs",
            "xtask/src/ts_imports.rs",
        ] {
            assert!(re(path), "{path} is the plan's own code");
        }
        for path in [
            "xtask/src/check_mine.rs",
            "xtask/src/heavy_run.rs",
            "xtask/src/heavy_queue/request.rs",
            "xtask/src/gate_map/hosted_reach.rs",
            "xtask/tests/it/main.rs",
            "xtask/src/gate_map_notes.md",
            "Cargo.lock",
            "docs/constitution/gate.md",
        ] {
            assert!(!re(path), "{path} is not the plan's own code");
        }
    }

    /// Whether `grep -E` finds `pattern` in `path`, as the step's grep does.
    fn grep_finds(pattern: &str, path: &str) -> bool {
        use std::io::Write;
        let mut child = std::process::Command::new("grep")
            .args(["-E", "-q", pattern])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .expect("grep runs");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(format!("{path}\n").as_bytes())
            .unwrap();
        child.wait().unwrap().success()
    }

    /// A job saves its build cache, and records the commit it was built on, only when its own
    /// build or test step passed: a half build recorded as built on its commit makes "Source
    /// times" give old times to sources the run never rebuilt, and cargo then tests stale code.
    /// For the same reason a saving job builds the same set in every run: the hosted mac-crates
    /// job tests only the packages a change reaches, so it never saves or records; mac-cache.yml's
    /// job, which only builds, and the nightly's, which also tests, build every package and write
    /// that cache. The nightly's saves key on its build-only step and run after a red test too
    /// (`!cancelled()`): a red test leaves a whole build, and pull requests build from it. Its
    /// mac-tauri saves the same way; the hosted push run saves it only when it runs the suites,
    /// which a merge whose pull request's run passed them on the same files skips
    /// (`super::merged`).
    #[test]
    fn a_build_cache_is_saved_only_when_its_jobs_main_step_passed() {
        let root = crate::workspace_root().unwrap();
        // Each saving job, its main step's id, and, when its save runs after a red later step,
        // that step's id and the ids of the steps whose failure holds the save.
        type Saver = (
            &'static str,
            &'static str,
            Option<(&'static str, &'static [&'static str])>,
        );
        let cases: &[(&str, &[Saver])] = &[
            (
                super::super::HOSTED_GATE_WORKFLOW,
                &[
                    ("changes", "plan", None),
                    ("lint", "lint", None),
                    ("docs", "rustdoc", None),
                    ("rust-build", "build", None),
                    ("mac-tauri", "suites", None),
                ],
            ),
            (
                NIGHTLY_WORKFLOW,
                &[
                    ("mac-crates", "build", Some(("tests", &["trim"]))),
                    ("mac-tauri", "build", Some(("suites", &["drop", "trim"]))),
                ],
            ),
            (MAC_CACHE_WORKFLOW, &[("mac-crates", "build", None)]),
        ];
        for (workflow, expected) in cases {
            let yml = std::fs::read_to_string(root.join(workflow)).unwrap();
            let (_, jobs) = yml
                .split_once("\njobs:\n")
                .unwrap_or_else(|| panic!("{workflow} has a jobs: block"));
            let mut saving = Vec::new();
            let mut job = "";
            let mut steps: Vec<Vec<&str>> = Vec::new();
            let mut blocks = Vec::new();
            for line in jobs.lines() {
                if line.starts_with("    ") && !line.starts_with("     ") && line.ends_with(':') {
                    blocks.push((job, std::mem::take(&mut steps)));
                    job = line.trim().trim_end_matches(':');
                } else if line.trim_start().starts_with("- name: ") {
                    steps.push(vec![line]);
                } else if let Some(step) = steps.last_mut() {
                    step.push(line);
                }
            }
            blocks.push((job, steps));
            for (job, steps) in &blocks {
                let has = |step: &Vec<&str>, text: &str| step.iter().any(|l| l.contains(text));
                if !steps.iter().any(|s| has(s, "uses: actions/cache/save@")) {
                    assert!(
                        !steps.iter().any(|s| has(s, "> target/.ci-cache-marker")),
                        "{workflow}: job {job} records a built commit and saves no cache"
                    );
                    continue;
                }
                saving.push(*job);
                let Some((_, id, after_red)) = expected.iter().find(|(j, _, _)| j == job) else {
                    panic!("{workflow}: job {job} saves a cache and names no main step here");
                };
                assert!(
                    steps.iter().any(|s| has(s, &format!("id: {id}"))),
                    "{workflow}: job {job} has no step with id {id}"
                );
                if let Some((_, before_save)) = after_red {
                    let main = steps.iter().find(|s| has(s, &format!("id: {id}"))).unwrap();
                    let nextest: Vec<&&str> = main
                        .iter()
                        .filter(|l| l.contains("cargo nextest run"))
                        .collect();
                    assert!(
                        !nextest.is_empty() && nextest.iter().all(|l| l.contains("--no-run")),
                        "{workflow}: job {job}'s step {id} must only build, so its success says \
                         nothing of the tests: {nextest:?}"
                    );
                    for before in *before_save {
                        assert!(
                            steps.iter().any(|s| has(s, &format!("id: {before}"))),
                            "{workflow}: job {job} has no step with id {before}"
                        );
                    }
                }
                let (status, unfailed) = match after_red {
                    Some((_, before_save)) => (
                        "!cancelled() && ",
                        before_save
                            .iter()
                            .map(|s| format!("steps.{s}.outcome != 'failure' && "))
                            .collect::<String>(),
                    ),
                    None => ("", String::new()),
                };
                for step in steps {
                    // Downloads do not record any crate as built. Only target/ and its
                    // commit marker need the whole-workspace guard.
                    let build_state = step.iter().any(|line| line.trim() == "target/")
                        || has(step, "> target/.ci-cache-marker");
                    let scope = if *job == "rust-build" && build_state {
                        "steps.build.outputs.workspace == 'true' && "
                    } else {
                        ""
                    };
                    let id = if *job == "docs" && has(step, "uses: actions/cache/save@") {
                        "prepare_docs"
                    } else {
                        id
                    };
                    let guard = format!(
                        "if: ${{{{ {status}steps.{id}.outcome == 'success' && {unfailed}{scope}env.SAVE_CACHE == 'true' }}}}"
                    );
                    if has(step, "uses: actions/cache/save@")
                        || has(step, "> target/.ci-cache-marker")
                    {
                        assert!(
                            has(step, &guard),
                            "{workflow}: job {job}, step {:?}, lacks: {guard}",
                            step[0].trim()
                        );
                        if let Some((tests, _)) = after_red {
                            assert!(
                                !has(step, &format!("steps.{tests}.")),
                                "{workflow}: job {job}, step {:?}, waits on the tests' outcome",
                                step[0].trim()
                            );
                        }
                    }
                }
            }
            let named: Vec<&str> = expected.iter().map(|(j, _, _)| *j).collect();
            assert_eq!(
                saving, named,
                "{workflow}: the jobs that save a build cache"
            );
        }
    }

    /// The steps of `job` in `yml`, each as its lines from its `- name:` line on.
    fn job_steps<'a>(yml: &'a str, job: &str) -> Vec<Vec<&'a str>> {
        let (_, rest) = yml
            .split_once(&format!("\n    {job}:\n"))
            .unwrap_or_else(|| panic!("no job {job}"));
        let mut steps: Vec<Vec<&str>> = Vec::new();
        for line in rest.lines() {
            if line.starts_with("    ") && !line.starts_with("     ") && line.ends_with(':') {
                break;
            }
            if line.trim_start().starts_with("- name: ") {
                steps.push(vec![line]);
            } else if let Some(step) = steps.last_mut() {
                step.push(line);
            }
        }
        steps
    }

    /// When the nightly `mac-tauri` job's suites did not pass, it drops, before the save, what
    /// they build at run time and its Build step does not, so no half-run build is recorded as
    /// built on the commit: the pty daemon tests' `protocol-test` folder. The step runs after a red
    /// suite only, and removes exactly that folder.
    #[test]
    fn the_nightly_mac_tauri_job_drops_what_its_suites_build_before_a_save() {
        let root = crate::workspace_root().unwrap();
        let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap();
        assert!(
            read("app/src-tauri/src/modules/pty/daemon.rs")
                .contains("target.join(\"protocol-test\")"),
            "the pty daemon tests build somewhere else than protocol-test"
        );
        let nightly = read(NIGHTLY_WORKFLOW);
        let steps = job_steps(&nightly, "mac-tauri");
        let drops: Vec<&Vec<&str>> = steps
            .iter()
            .filter(|s| s.iter().any(|l| l.trim() == "id: drop"))
            .collect();
        assert_eq!(drops.len(), 1, "mac-tauri: one drop step");
        let lines: Vec<&str> = drops[0].iter().map(|l| l.trim()).collect();
        let guard = "if: ${{ !cancelled() && steps.build.outcome == 'success' && \
                     steps.suites.outcome != 'success' && env.SAVE_CACHE == 'true' }}";
        assert!(lines.contains(&guard), "mac-tauri: {lines:?} lacks {guard}");
        let run = "run: rm -rf app/src-tauri/target/protocol-test";
        assert!(lines.contains(&run), "mac-tauri: {lines:?} lacks {run}");
        let at = |id: &str| {
            steps
                .iter()
                .position(|s| s.iter().any(|l| l.trim() == format!("id: {id}")))
                .unwrap_or_else(|| panic!("mac-tauri: no step {id}"))
        };
        let save = steps
            .iter()
            .position(|s| s.iter().any(|l| l.contains("uses: actions/cache/save@")))
            .unwrap();
        assert!(
            at("suites") < at("drop") && at("drop") < save,
            "mac-tauri: the drop runs after the suites and before the save"
        );
    }

    /// Each stand-in program is a found binary (`src/bin/<name>.rs`) of exactly one package under
    /// `crates/`, and that package keeps integration tests of its own (`tests/it/main.rs`) with
    /// neither `autobins = false` nor `autotests = false` in its manifest. Cargo builds a
    /// package's binaries only for that package's own integration tests, so this is why the hosted
    /// gate's nextest archive holds each stand-in, which a partition under `TEST_PROGRAMS_PREBUILT`
    /// takes from it as it is.
    #[test]
    fn every_stand_in_is_a_binary_of_one_package_whose_own_tests_put_it_in_the_archive() {
        let root = crate::workspace_root().unwrap();
        let crates: Vec<std::path::PathBuf> = std::fs::read_dir(root.join("crates"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.join("Cargo.toml").is_file())
            .collect();
        for name in hylla_test_support::STAND_INS {
            let holders: Vec<&std::path::PathBuf> = crates
                .iter()
                .filter(|p| p.join(format!("src/bin/{name}.rs")).is_file())
                .collect();
            assert_eq!(
                holders.len(),
                1,
                "stand-in {name}: {holders:?} hold src/bin/{name}.rs; exactly one package must, \
                 or the hosted archive holds no single program by that name"
            );
            let package = holders[0].strip_prefix(&root).unwrap().display();
            assert!(
                holders[0].join("tests/it/main.rs").is_file(),
                "stand-in {name}: {package} has no tests/it/main.rs, so cargo builds none of its \
                 binaries for the hosted archive and a partition finds no {name}"
            );
            let manifest = std::fs::read_to_string(holders[0].join("Cargo.toml")).unwrap();
            let flat: String = manifest.chars().filter(|c| !c.is_whitespace()).collect();
            for key in ["autobins", "autotests"] {
                assert!(
                    !flat.contains(&format!("{key}=false")),
                    "stand-in {name}: {package}/Cargo.toml sets {key} = false, so cargo does not \
                     find its binaries or its tests by their folders and the hosted archive \
                     lacks {name}"
                );
            }
        }
    }

    /// Both `mac-crates` jobs build the stand-in programs their tests start before the tests run,
    /// with `cargo xtask stand-ins` (xtask/src/stand_ins.rs): the hosted one in a step before its
    /// Tests step, so no test compiles one inside its time limit, and the nightly one in its Build
    /// step, after the test programs, so the cache it saves holds them. The nightly job needs no
    /// drop step: a red test leaves no build its Build step did not make.
    #[test]
    fn both_mac_crates_jobs_build_the_stand_ins_before_the_tests() {
        let root = crate::workspace_root().unwrap();
        let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap();
        let runs_stand_ins = |s: &Vec<&str>| {
            s.iter()
                .any(|l| l.trim().trim_start_matches("run: ") == "cargo xtask stand-ins")
        };
        let has_id = |s: &Vec<&str>, id: &str| s.iter().any(|l| l.trim() == format!("id: {id}"));

        let hosted = read(super::super::HOSTED_GATE_WORKFLOW);
        let steps = job_steps(&hosted, "mac-crates");
        let stand_ins = steps
            .iter()
            .position(runs_stand_ins)
            .expect("hosted mac-crates: a step runs cargo xtask stand-ins");
        let tests = steps
            .iter()
            .position(|s| has_id(s, "tests"))
            .expect("hosted mac-crates: a Tests step");
        assert!(
            stand_ins < tests,
            "hosted mac-crates: the stand-ins are built before the tests"
        );

        let nightly = read(NIGHTLY_WORKFLOW);
        let steps = job_steps(&nightly, "mac-crates");
        assert!(
            !steps.iter().any(|s| has_id(s, "drop")),
            "nightly mac-crates: no drop step"
        );
        let build = steps
            .iter()
            .find(|s| has_id(s, "build"))
            .expect("nightly mac-crates: a Build step");
        let at = |want: &dyn Fn(&str) -> bool| {
            build
                .iter()
                .position(|l| want(l.trim()))
                .unwrap_or_else(|| {
                    panic!("nightly mac-crates: its Build step lacks a line: {build:?}")
                })
        };
        let tests_built = at(&|l| {
            l.starts_with("cargo nextest run --locked --all-features") && l.ends_with("--no-run")
        });
        let stand_ins_built = at(&|l| l == "cargo xtask stand-ins");
        assert!(
            build
                .iter()
                .any(|l| l.contains("PACKAGES: ${{ steps.plan.outputs.mac_packages }}"))
                && tests_built < stand_ins_built,
            "nightly mac-crates: the Build step builds the plan's macOS packages' tests, then the \
             stand-ins: {build:?}"
        );
    }

    /// A nightly job that saves a hosted job's build cache restores it as that job does, and
    /// saves it as that job does where that job saves: the same paths, the same key and fallback
    /// keys, so the pull request's restore finds it, and the same "Source times" step, so the
    /// commit it records means the same thing. Comment lines and a save's `if:` aside, the steps
    /// match line for line.
    #[test]
    fn a_nightly_job_saves_its_hosted_jobs_cache_as_that_job_does() {
        let root = crate::workspace_root().unwrap();
        let read = |w: &str| std::fs::read_to_string(root.join(w)).unwrap();
        let (hosted, nightly) = (
            read(super::super::HOSTED_GATE_WORKFLOW),
            read(NIGHTLY_WORKFLOW),
        );
        // The hosted mac-crates job restores and never saves (THE BUILD CACHE).
        let restore = ["Restore the build cache", "Source times"];
        let both = [
            "Restore the build cache",
            "Source times",
            "Save the build cache",
        ];
        for (job, shared) in [("mac-crates", &restore[..]), ("mac-tauri", &both[..])] {
            for step in shared {
                let lines = |yml: &str, workflow: &str| -> Vec<String> {
                    let (_, rest) = yml
                        .split_once(&format!("\n    {job}:\n"))
                        .unwrap_or_else(|| panic!("{workflow} has no job {job}"));
                    let end = rest
                        .match_indices("\n    ")
                        .map(|(at, _)| at)
                        .find(|at| !rest[at + 5..].starts_with([' ', '#']))
                        .unwrap_or(rest.len());
                    let (_, body) = rest[..end]
                        .split_once(&format!("- name: {step}\n"))
                        .unwrap_or_else(|| panic!("{workflow}'s {job} has no step {step:?}"));
                    body.split("\n            - name: ")
                        .next()
                        .unwrap()
                        .lines()
                        .map(str::trim)
                        .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("if: "))
                        .map(str::to_owned)
                        .collect()
                };
                assert_eq!(
                    lines(&nightly, NIGHTLY_WORKFLOW),
                    lines(&hosted, super::super::HOSTED_GATE_WORKFLOW),
                    "{job}'s step {step:?} differs between the nightly and the hosted gate"
                );
            }
        }
    }

    /// mac-cache.yml saves the hosted mac-crates job's cache after a push to main as the nightly's
    /// mac-crates job saves it: the same restore, "Source times", build, trim, record and save,
    /// line for line (comment lines and `if:` aside), over every macOS package. It runs with the
    /// hosted gate's cargo settings, since a different one rebuilds every unit a pull request
    /// restores.
    #[test]
    fn the_push_saver_of_the_mac_crates_cache_builds_and_saves_as_the_nightly_does() {
        let root = crate::workspace_root().unwrap();
        let read = |w: &str| std::fs::read_to_string(root.join(w)).unwrap();
        let (hosted, nightly, push) = (
            read(super::super::HOSTED_GATE_WORKFLOW),
            read(NIGHTLY_WORKFLOW),
            read(MAC_CACHE_WORKFLOW),
        );
        let body = |yml: &str, workflow: &str, name: &str| -> Vec<String> {
            let steps = job_steps(yml, "mac-crates");
            let step = steps
                .iter()
                .find(|s| s[0].trim() == format!("- name: {name}"))
                .unwrap_or_else(|| panic!("{workflow}'s mac-crates has no step {name:?}"));
            step[1..]
                .iter()
                .map(|l| l.trim())
                .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("if: "))
                .map(str::to_owned)
                .collect()
        };
        for name in [
            "Restore the build cache",
            "Source times",
            "Build",
            "Trim before the save",
            "Record the built commit",
            "Save the build cache",
        ] {
            assert_eq!(
                body(&push, MAC_CACHE_WORKFLOW, name),
                body(&nightly, NIGHTLY_WORKFLOW, name),
                "step {name:?} differs between mac-cache.yml and the nightly"
            );
        }
        assert!(
            body(&push, MAC_CACHE_WORKFLOW, "Plan").contains(
                &"cargo xtask gate-plan --github-output --event workflow_dispatch > \"$RUNNER_TEMP/plan\""
                    .to_owned()
            ),
            "mac-cache.yml plans every macOS package, as a run by hand does"
        );
        let cargo_env = |yml: &str| -> Vec<String> {
            let (_, rest) = yml.split_once("\nenv:\n").expect("a workflow env block");
            let (block, _) = rest.split_once("\njobs:\n").expect("a jobs block");
            block
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("SAVE_CACHE:"))
                .map(str::to_owned)
                .collect()
        };
        assert_eq!(
            cargo_env(&push),
            cargo_env(&hosted),
            "mac-cache.yml's env differs from the hosted gate's"
        );
    }
}
