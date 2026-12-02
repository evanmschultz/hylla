//! The base a push to main is planned from: the head of the newest push run of the hosted gate on
//! main that passed, among those whose head is an ancestor of the pushed head.
//!
//! `gate-plan --github-output --event push --base <before> --since-green` plans the change from
//! that head to the pushed head with the gate map, as a pull request is planned from its base, so a
//! push run runs only the jobs that change reaches. The base is the last green run, not `before`:
//! a newer push to main cancels the run of the older one, and a red run proves nothing for the jobs
//! it failed, so the change since the last green run is what no run on main has passed yet. A red
//! or cancelled run does not move the base.
//!
//! Why a green run is enough: it passed every job its own change reached, and each job it left out
//! had passed on its own base, back to a run that ran every job. So every job passed on a green
//! run's tree, and a job the change since does not reach reads only files that are the same as
//! there. What the map leaves to the nightly (`mac_in_nightly`) stays there.
//!
//! Any doubt runs every job: a `before` that names no commit or is no ancestor of the pushed head
//! (GitHub's all-zero id, a force push), a failed API read, no green ancestor run among the newest
//! [`RUNS_READ`] completed push runs, or a change since the base that cannot be measured.

use std::path::Path;

use anyhow::{Context, Result};

use super::carry::{hosted_gate_runs, is_ancestor, is_commit_id};
use super::short;

/// The most completed push runs of main the walk reads, newest first.
pub const RUNS_READ: usize = 20;

/// One completed push run of the hosted gate on main.
#[derive(Clone, Debug)]
pub struct MainRun {
    pub id: u64,
    /// The pushed commit the run judged.
    pub head: String,
    /// The run concluded `success`: its `gate` passed.
    pub green: bool,
}

/// What the base choice reads: GitHub's runs and git.
pub trait MainRuns {
    /// The completed push runs of the hosted gate on main.
    fn runs(&self) -> Result<Vec<MainRun>>;
    /// Whether `commit` is an ancestor of the pushed head, or the pushed head itself.
    fn ancestor(&self, commit: &str) -> Result<bool>;
}

/// Where a push run's plan starts.
#[derive(Debug, PartialEq, Eq)]
pub enum Base {
    /// The head of the newest green push run, an ancestor of the pushed head.
    Green { head: String, run: u64 },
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
        if run.green && edges.ancestor(&run.head)? {
            return Ok(Base::Green {
                head: run.head.clone(),
                run: run.id,
            });
        }
    }
    Ok(Base::Every(format!(
        "no green push run of main whose head is an ancestor among the newest {RUNS_READ}"
    )))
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
                green: r["conclusion"] == "success",
            })
        })
        .collect())
}

/// The real edges: `gh api` with the job's token, and git in the checkout of the pushed head.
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

    fn ancestor(&self, commit: &str) -> Result<bool> {
        is_ancestor(self.root, commit, "HEAD")
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use anyhow::bail;

    use super::*;

    /// A commit id made of one number.
    fn sha(n: u64) -> String {
        format!("{n:040x}")
    }

    fn run(id: u64, head: u64, conclusion: &str) -> MainRun {
        MainRun {
            id,
            head: sha(head),
            green: conclusion == "success",
        }
    }

    #[derive(Default)]
    struct Fake {
        runs: Vec<MainRun>,
        runs_fail: bool,
        not_ancestors: BTreeSet<String>,
        ancestor_fails: bool,
    }

    impl MainRuns for Fake {
        fn runs(&self) -> Result<Vec<MainRun>> {
            if self.runs_fail {
                bail!("gh api failed: HTTP 502");
            }
            Ok(self.runs.clone())
        }
        fn ancestor(&self, commit: &str) -> Result<bool> {
            if self.ancestor_fails {
                bail!("git merge-base --is-ancestor failed");
            }
            Ok(!self.not_ancestors.contains(commit))
        }
    }

    fn runs(list: Vec<MainRun>) -> Fake {
        Fake {
            runs: list,
            ..Fake::default()
        }
    }

    /// (case, fake, `before`, the green base's run and head, or `None` for every job)
    type Case<'a> = (&'a str, Fake, Option<&'a str>, Option<(u64, u64)>);

    /// The base is the newest green ancestor run; a red or cancelled run does not move it; any
    /// doubt runs every job.
    #[test]
    fn a_push_is_planned_from_the_newest_green_run_of_main() {
        let before = sha(100);
        let b = Some(before.as_str());
        let twenty_red: Vec<MainRun> = (2..=21).map(|i| run(i, i, "failure")).collect();
        let nineteen_red_then_green: Vec<MainRun> = (3..=21)
            .map(|i| run(i, i, "failure"))
            .chain([run(2, 2, "success"), run(1, 1, "success")])
            .collect();
        let cases: Vec<Case> = vec![
            ("no earlier run", Fake::default(), b, None),
            (
                "an earlier green run: plan since it",
                runs(vec![run(7, 7, "success")]),
                b,
                Some((7, 7)),
            ),
            (
                "the newest is red: the base stays on the older green run",
                runs(vec![run(8, 8, "failure"), run(7, 7, "success")]),
                b,
                Some((7, 7)),
            ),
            (
                "the newest was cancelled by a newer push: the older green run",
                runs(vec![run(8, 8, "cancelled"), run(7, 7, "success")]),
                b,
                Some((7, 7)),
            ),
            (
                "the listing's order does not matter: the newest id wins",
                runs(vec![run(5, 5, "success"), run(9, 9, "success")]),
                b,
                Some((9, 9)),
            ),
            (
                "a green run whose head is no ancestor is passed over",
                Fake {
                    not_ancestors: BTreeSet::from([sha(8)]),
                    ..runs(vec![run(8, 8, "success"), run(7, 7, "success")])
                },
                b,
                Some((7, 7)),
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
                Some((2, 2)),
            ),
        ];
        assert_eq!(RUNS_READ, 20, "the bound cases count on twenty runs");
        for (name, fake, before, want) in cases {
            let got = base(&fake, before);
            match want {
                Some((run, head)) => assert_eq!(
                    got,
                    Base::Green {
                        head: sha(head),
                        run
                    },
                    "{name}"
                ),
                None => assert!(matches!(got, Base::Every(_)), "{name}: {got:?}"),
            }
        }
    }

    /// Only completed push runs of main with an id and a full head commit id are read; a run's
    /// conclusion other than `success` is not green.
    #[test]
    fn the_runs_page_is_read_strictly() {
        let page = serde_json::json!({"workflow_runs": [
            {"id": 1, "head_sha": sha(1), "event": "push", "status": "completed", "head_branch": "main", "conclusion": "success"},
            {"id": 2, "head_sha": sha(2), "event": "push", "status": "completed", "head_branch": "main", "conclusion": "failure"},
            {"id": 3, "head_sha": sha(3), "event": "push", "status": "completed", "head_branch": "main", "conclusion": "cancelled"},
            {"id": 4, "head_sha": sha(4), "event": "pull_request", "status": "completed", "head_branch": "main", "conclusion": "success"},
            {"id": 5, "head_sha": sha(5), "event": "push", "status": "completed", "head_branch": "other", "conclusion": "success"},
            {"id": 6, "head_sha": sha(6), "event": "push", "status": "in_progress", "head_branch": "main", "conclusion": null},
            {"id": 7, "head_sha": "abc", "event": "push", "status": "completed", "head_branch": "main", "conclusion": "success"},
            {"head_sha": sha(8), "event": "push", "status": "completed", "head_branch": "main", "conclusion": "success"},
            {"id": 9, "head_sha": sha(9), "event": "workflow_dispatch", "status": "completed", "head_branch": "main", "conclusion": "success"}
        ]});
        let read: Vec<(u64, bool)> = runs_from(&page)
            .unwrap()
            .iter()
            .map(|r| (r.id, r.green))
            .collect();
        assert_eq!(read, vec![(1, true), (2, false), (3, false)]);
        assert!(runs_from(&serde_json::json!({"message": "Not Found"})).is_err());
    }

    /// The workflow plans a push from the newest green run and says so, a newer push to main
    /// cancels the older run, and a run by hand keeps its own group.
    #[test]
    fn the_hosted_gate_plans_and_cancels_pushes_to_main() {
        let root = crate::workspace_root().unwrap();
        let yml = std::fs::read_to_string(root.join(super::super::HOSTED_GATE_WORKFLOW)).unwrap();
        for line in [
            "group: hosted-gate-${{ github.event.pull_request.number || format('{0}-{1}', github.ref, github.event_name) }}",
            "cancel-in-progress: ${{ github.event_name == 'pull_request' || (github.event_name == 'push' && github.ref == 'refs/heads/main') }}",
            "cargo xtask gate-plan --github-output --event \"$EVENT\" --base \"$BEFORE_SHA\" --since-green",
            "push_base: ${{ steps.plan.outputs.push_base }}",
            "PUSH_BASE: ${{ needs.changes.outputs.push_base }}",
            "actions: read",
            "GH_TOKEN: ${{ github.token }}",
        ] {
            assert!(yml.contains(line), "hosted-gate.yml lacks: {line}");
        }
    }
}
