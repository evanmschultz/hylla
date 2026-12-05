//! `lane land`: lands the lane's HEAD on main through a pull request, once the main checkout's
//! xtask says the commit carries its proof. With `--hosted` the proof is the hosted gate's check on
//! the pull request, so the push and the pull request come before it and the proof waits on GitHub.
//!
//! The commit H is read once and every later step names it by hash: the push, the pull
//! request's head, `gh pr merge --match-head-commit`, and the check that the merge commit's second
//! parent is H. With `--hosted`, H is origin's branch tip rather than the lane's HEAD when HEAD
//! adds only clean merges of origin/main to it, so a sync after another landing never restarts
//! the hosted run. If that tip's proof refuses, or its pull request was closed, nothing is pushed
//! and the landing refuses, so the tip's hosted run stands; only `--push-head` pushes the lane's
//! HEAD then and judges it. When HEAD holds real commits over that tip and the tip's open pull
//! request has a run that passes or has no verdict yet, nothing is pushed either: `--pushed-head`
//! lands the tip and leaves the newer commits unpushed in the lane, `--push-head` pushes HEAD and
//! cancels the tip's run, and with neither the landing refuses; any open pull request of the
//! branch counts, whatever head GitHub shows on it yet, and a closed one for the tip refuses as
//! above. A tip whose run was refused, or whose run's first attempt, in flight, has a job other
//! than `gate` that concluded `failure` or `timed_out`, is worth nothing, so HEAD is pushed in its
//! place with no flag; a re-run in flight, and jobs that cannot be read, refuse as before. Every wait of one run shares the one `--wait` budget, counted from its first wait; the looks again
//! for a head this run just pushed (at most 4 x 30 s) spend none of it. The proof
//! is asked again right before the merge. A local proof judges H on origin/main, so origin/main
//! is read before and after it, and a base that moved in between, or one GitHub shows other than
//! it, refuses; a merge that then sits on another base fails. The hosted proof judges H alone, so
//! right before the merge a main that gained commits since H which meet H's own change refuses: a
//! crate H's change reaches, as the main checkout's `cargo xtask gate-overlap` says, or anything
//! under `xtask/` or `.github/`; `--tooling` refuses on a main that moved under xtask or a tool
//! the change changes too (module `meet`). Each step reads the state first and skips a write already done, so a second run
//! after a lost reply repeats none; a lane head that adds only clean merges of origin/main holds
//! nothing to land and pushes nothing. An open pull request from the branch into another base
//! refuses before any push. It never deletes a branch, never forces a push, and never
//! passes `--admin` or `--auto`; module `batch` lands several lanes on one hosted run, and
//! removes only the batch branch it made itself. Every gh call names origin's repository with `--repo`, so gh
//! never picks another remote.

use std::cell::{Cell, OnceCell};
use std::io::Write as _;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use camino::{Utf8Path, Utf8PathBuf};
use serde::Deserialize;

use crate::cmd::refuse_busy;
use crate::cmd::sync::{Outcome, done_of, sync_lanes};
use crate::declared::HyllaProgram;
use crate::git::{Git, drop_redirects, failure};
use crate::lanes::{Here, Repo, gate_round_runs, main_checkout};
use crate::log::secs_of_rfc3339;
use crate::machine::{CARGO, GH, test_now, test_step};
use crate::name::SessionName;
use crate::rules::{Cmd, Refusal, authorize};
use crate::{DEFAULT_BRANCH, Done, Error, REMOTE, Result};

mod batch;
mod meet;

pub use batch::run as run_batch;

/// The pull request fields every gh read asks for.
pub const PR_FIELDS: &str =
    "number,state,headRefOid,baseRefName,baseRefOid,isCrossRepository,mergeCommit";

/// Which proof the commit must carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// A changed-job receipt from a gate round on the exact commit.
    Gate,
    /// Only docs or rules paths changed, which AGENTS.md lands with no gate round.
    DocsOnly,
    /// Only the install script and its test file changed, which AGENTS.md lands with no gate
    /// round once its own tests ran and a verifier read it.
    InstallScript,
    /// Only tooling paths, or tooling and docs or rules paths, changed, which AGENTS.md lands
    /// with no gate round once lint and the tool's own tests pass on the exact commit.
    Tooling,
    /// The hosted gate's `gate` check passed on the pull request's exact head commit.
    Hosted,
}

impl Mode {
    /// The flag `lane land` and gate-proof both take for this mode; none for a gate receipt.
    pub fn flag(self) -> Option<&'static str> {
        match self {
            Self::Gate => None,
            Self::DocsOnly => Some("--docs-only"),
            Self::InstallScript => Some("--install-script"),
            Self::Tooling => Some("--tooling"),
            Self::Hosted => Some("--hosted"),
        }
    }

    /// The verdict words of gate-proof's line: the one that lets the commit land, and the one
    /// that refuses it.
    fn verdicts(self) -> (&'static str, &'static str) {
        match self {
            Self::Gate => ("landable", "missing"),
            Self::DocsOnly => ("docs-only", "not-docs-only"),
            Self::InstallScript => ("install-script", "not-install-script"),
            Self::Tooling => ("tooling", "not-tooling"),
            Self::Hosted => ("hosted", "not-hosted"),
        }
    }

    /// Whether a landing in this mode merges with no verdict of the hosted gate, so the hosted
    /// run GitHub started for its pull request proves nothing once it is merged.
    fn leaves_a_dead_run(self) -> bool {
        matches!(self, Self::DocsOnly | Self::InstallScript | Self::Tooling)
    }
}

/// How long `--hosted` waits for the hosted gate's verdict; `None` does not wait.
pub type Wait = Option<Duration>;

/// What `--wait` waits at most, unless `--wait-minutes` says otherwise.
pub const DEFAULT_WAIT_MINUTES: u64 = 120;

/// How often `--wait` asks for the verdict again.
const POLL: Duration = Duration::from_secs(30);

/// gate-proof's exit while the hosted gate has no verdict yet.
const PROOF_PENDING: i32 = 3;

/// gh's `mergeable` for a pull request that conflicts with its base.
const CONFLICTING: &str = "CONFLICTING";

/// How many looks in a row a wait takes that end with no verdict at all before it gives up. Such
/// a look says nothing about the gate: something that rebuilt or replaced xtask in the main
/// checkout can end it by a signal, and GitHub or the network can fail one read of it.
const DEAD_LOOKS: u32 = 3;

/// How many more looks, one [`POLL`] apart, a run that has just pushed takes before it refuses a
/// pull request that still shows another head: GitHub shows a new head some seconds after the
/// push, and four more looks wait about two minutes for it.
const HEAD_LOOKS: u32 = 4;

/// How many pending looks in a row, one [`POLL`] apart (about 10 minutes), a wait finds no pull
/// request run of the hosted gate for H before it reads the pull request's `mergeable` once and
/// prints the likely cause and the way out.
const NO_RUN_LOOKS: u32 = 20;

/// How often, at most, a wait lists the hosted gate run's unfinished jobs, so a person watching
/// sees what it waits for (GitHub's Mac runners may leave a job queued for hours).
const LIST_EVERY: Duration = Duration::from_secs(600);

/// The end of gate-proof's pending state when GitHub has made no pull request run of the hosted
/// gate for H. It must agree with xtask's `gate_proof::read_hosted`.
const NO_RUN: &str = "pull request run for this commit yet";

/// What a landing made or found, for the log.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Landed {
    pub merge: Option<String>,
    pub pr: Option<u64>,
}

/// One pull request as gh reads it.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pr {
    pub number: u64,
    pub state: String,
    pub head_ref_oid: String,
    pub base_ref_name: String,
    pub base_ref_oid: String,
    pub is_cross_repository: bool,
    pub merge_commit: Option<Oid>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Oid {
    pub oid: String,
}

/// Which head `--hosted` lands when origin's tip of the branch differs from the lane's HEAD;
/// the flags matter only in the hosted mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pick {
    /// Pushes nothing over a pushed head whose run may still land, and refuses instead.
    #[default]
    Plain,
    /// `--push-head`: pushes the lane's HEAD and judges it in place of a pushed head that was
    /// refused, closed, or is behind real commits of the lane. A pushed head that passes and is
    /// behind only clean merges of main still lands with nothing pushed.
    PushHead,
    /// `--pushed-head`: lands origin's tip of the branch as it is and pushes nothing, also when
    /// the lane holds newer commits; they stay in the lane, unlanded.
    PushedHead,
}

/// Runs `lane land`.
pub fn run(
    cwd: &Utf8Path,
    name: &str,
    mode: Mode,
    wait: Wait,
    pick: Pick,
    keep_build: bool,
) -> Result<(Done, Landed)> {
    // One budget for every wait of this run, so a second judged head never waits anew; its clock
    // starts at the first wait, so the reads before it spend none of it.
    let clock = WaitClock::from_env();
    let push_head = pick == Pick::PushHead;
    let name = SessionName::parse(name)?;
    authorize(&name, Cmd::Land, None, &HyllaProgram)?;
    let here = Here::find(cwd)?;
    let git = &here.git;
    let branch = git.branch()?.ok_or(Refusal::Detached)?;
    if branch == DEFAULT_BRANCH {
        return Err(Refusal::OnMain.into());
    }
    let main = main_checkout(git)?;
    if here.top == main {
        return Err(Refusal::OnMain.into());
    }
    refuse_busy(git)?;
    if !git.is_clean(true)? {
        return Err(Refusal::Dirty {
            path: here.top.clone(),
        }
        .into());
    }
    let local = git.head()?;
    let main_git = Git::at(&main);
    let base = format!("{REMOTE}/{DEFAULT_BRANCH}");
    let url = git.run(&["config", "--get", &format!("remote.{REMOTE}.url")])?;
    let repo = github_repo(url.trim()).ok_or_else(|| {
        Error::Failed(format!(
            "origin's URL {} names no GitHub repository as host/owner/name",
            url.trim()
        ))
    })?;
    let gh = Gh {
        dir: &here.top,
        repo: &repo,
        again: wait.is_some().then_some(&clock),
    };

    main_git.fetch(REMOTE)?;
    // Origin's tip of the branch, read once, and that tip when the lane's HEAD is strictly ahead
    // of it.
    let remote = if mode == Mode::Hosted {
        remote_tip(git, &branch)?
    } else {
        None
    };
    let under = tip_under(git, remote.as_deref(), &local)?;
    let pushed = match &under {
        Some(r) if only_merges_over(git, r, &local, &base)? => Some(r.clone()),
        _ => None,
    };
    // The lane's HEAD holds real commits over origin's tip.
    let ahead = if pushed.is_none() {
        under.clone()
    } else {
        None
    };
    if let Some(r) = &pushed {
        println!(
            "judging the pushed head {r}, not the lane's head {local}: every commit between them is a merge of {base} that git redoes to the same tree, so nothing is pushed"
        );
    }
    let picked = match (&pushed, &ahead) {
        (Some(r), _) => Some(r.clone()),
        (None, Some(r)) if pick == Pick::PushedHead => {
            println!(
                "judging the pushed head {r}, not the lane's head {local}, as --pushed-head asks; the lane's newer commits stay unpushed"
            );
            Some(r.clone())
        }
        _ => None,
    };
    if pick == Pick::PushedHead && picked.is_none() {
        match remote.as_deref() {
            Some(r) if r == local => {}
            // tip_under found it unknown here or not below HEAD: a push would refuse the same way.
            Some(r) => return Err(diverged(git, &branch, r, &local)?.into()),
            None => return Err(Refusal::NoPushedHead { branch }.into()),
        }
    }
    // Where the lane's HEAD stands once `landed` has landed; read only after the head that lands
    // is known, since --push-head may land HEAD in place of the head picked first.
    let kept = |landed: &str| Kept::of(landed, &local, pushed.is_some());
    // A lane head that origin/main holds is what landed, whichever head was picked first, so no
    // line calls its commits unlanded.
    let head = if git.is_ancestor(&local, &base)? {
        local.clone()
    } else {
        picked.clone().unwrap_or_else(|| local.clone())
    };
    if git.is_ancestor(&head, &base)? {
        let (done, landed) = already_landed(&gh, &branch, &head)?;
        // A run whose reply was lost may have ended before the work after the merge; it is
        // repeated, and finds done what was done.
        let done = match &landed.merge {
            Some(merge) => {
                cancel_dead_runs(&gh, mode, &branch, &head);
                free_landed(
                    &here,
                    &main,
                    keep_build,
                    &branch,
                    kept(&head),
                    after_merge(&here, &main, merge, &head, kept(&head)),
                )
            }
            None => done,
        };
        return Ok((done, landed));
    }
    // A lane head that adds only clean merges of origin/main holds nothing main lacks: a push
    // would open an empty pull request, as after a landing whose reply was lost and whose
    // branch GitHub deleted on the merge.
    if head == local && only_clean_merges(git, &local, &base)? {
        return Ok(match landed_under(&gh, git, &branch, &local, &base)? {
            Some((landed_head, landed)) => {
                cancel_dead_runs(&gh, mode, &branch, &landed_head);
                let merge = landed.merge.clone().unwrap_or_default();
                let kept = Kept::CleanMerges(&local);
                let done = after_merge(&here, &main, &merge, &landed_head, kept);
                (
                    free_landed(&here, &main, keep_build, &branch, kept, done),
                    landed,
                )
            }
            None => (Done::All, Landed::default()),
        });
    }
    main_ready(&main_git, &base)?;
    // The hosted gate runs on the pull request, so its proof can only be read after step 4.
    if mode != Mode::Hosted {
        prove(&main, mode, &head, &repo)?;
    }
    let open = |head: &str| open_pr(git, &gh, &branch, head, mode, &clock);
    let at = Judge {
        main: &main,
        repo: &repo,
        clock: &clock,
        gh: &gh,
        name: name.as_str(),
        lane: &here.top,
    };
    let judge = |pr: &Pr, head: &str| judge_open(pr, head, mode, wait, &at);
    // Where origin/main moved since `head` and that meets the head's own change, on the hosted
    // and tooling routes; `say` prints a line when main moved but meets nothing.
    let meets = |head: &str, say: bool| -> Result<Option<String>> {
        if !matches!(mode, Mode::Hosted | Mode::Tooling) {
            return Ok(None);
        }
        let Some(sides) = meet::sides(git, head, &base)? else {
            return Ok(None);
        };
        let found = if mode == Mode::Hosted {
            meet::hosted(&main, &sides)?
        } else {
            meet::tooling(&sides)
        };
        if found.is_none() && say {
            let apart = if mode == Mode::Hosted {
                "in nothing this change reaches"
            } else {
                "not under xtask or a tool this change changes"
            };
            println!(
                "main moved {} commit(s) since {head}, but {apart}; landing it",
                sides.commits
            );
        }
        Ok(found.map(|moved| one_sentence(&moved)))
    };
    // The refusal for a head main moved past where they meet, with the way out from this lane.
    let main_moved = |head: &str, moved: String| -> Result<Refusal> {
        let (head, lane) = (head.to_owned(), here.top.to_string());
        Ok(if mode == Mode::Tooling {
            Refusal::MainMovedUnderTool { head, moved, lane }
        } else if head != local && git.is_ancestor(&base, &local)? {
            Refusal::MainMovedLaneHolds {
                head,
                moved,
                local: local.clone(),
            }
        } else {
            Refusal::MainMovedInReach { head, moved, lane }
        })
    };
    // A head pushed by --push-head that the proof refuses says so in its refusal.
    let judge_pushed = |pr: &Pr, head: &str| {
        judge(pr, head).map_err(|e| match e {
            Error::Refused(Refusal::NotHosted { head, reason }) => {
                Refusal::PushedLaneHeadNotHosted { head, reason }.into()
            }
            other => other,
        })
    };
    let (head, (number, pr)) = match picked {
        Some(r) => 'picked: {
            // Where main moved since R that R's change meets, asked once whatever R's gate says:
            // the map is a cargo run.
            let r_moved: OnceCell<Option<String>> = OnceCell::new();
            let moved_r = || -> Result<Option<String>> {
                if let Some(moved) = r_moved.get() {
                    return Ok(moved.clone());
                }
                let moved = meets(&r, false)?;
                Ok(r_moved.get_or_init(|| moved).clone())
            };
            // Main moved where R's change reaches and the lane's head holds that main: R's run
            // can never land, whatever it ends with, and only the lane's head can.
            let stale = || -> Result<Option<(String, Refusal)>> {
                let Some(moved) = moved_r()? else {
                    return Ok(None);
                };
                let refusal = main_moved(&r, moved.clone())?;
                Ok(matches!(refusal, Refusal::MainMovedLaneHolds { .. })
                    .then_some((moved, refusal)))
            };
            let unfinished = |moved: &str| {
                format!(
                    "the pushed head {r}'s hosted run is not finished, but main has moved in {moved} since it, so its verdict could not land"
                )
            };
            // R with no verdict yet: --push-head pushes the lane's head when R is stale; without
            // it the exit 75 says so.
            let no_verdict = |e: Error| -> Result<(String, Refusal)> {
                let Some((moved, refusal)) = stale()? else {
                    return Err(e);
                };
                if push_head {
                    return Ok((unfinished(&moved), refusal));
                }
                let more = |state: String| {
                    format!(
                        "{state}; main has already moved in {moved} since it, so its verdict could not land, and lane land --hosted --push-head pushes the lane's merged head {local} now"
                    )
                };
                Err(match e {
                    Error::Pending { head, state } => Error::Pending {
                        head,
                        state: more(state),
                    },
                    Error::WaitedOut { head, state } => Error::WaitedOut {
                        head,
                        state: more(state),
                    },
                    other => other,
                })
            };
            // A push would start a new hosted run and cancel the pushed head's, or would open a
            // new pull request beside one a person closed: only --push-head does either.
            let (why, refusal) = match open(&r) {
                Ok((number, pr)) => {
                    let behind = pushed.is_some() && pr.state == "OPEN";
                    // A wait would spend its budget on a run that cannot land: with --push-head
                    // over a stale R, one look first, and no wait when R has no verdict yet.
                    let early = if push_head && wait.is_some() && mode == Mode::Hosted && behind {
                        match stale()? {
                            Some((moved, refusal))
                                if matches!(
                                    prove(&main, mode, &r, &repo),
                                    Err(Error::Pending { .. })
                                ) =>
                            {
                                Some((unfinished(&moved), refusal))
                            }
                            _ => None,
                        }
                    } else {
                        None
                    };
                    match early {
                        Some(found) => found,
                        None => match judge(&pr, &r) {
                            // A green pushed head under clean merges of main that GitHub cannot merge:
                            // the lane's head holds main merged in, and only --push-head sends it up.
                            // GitHub's UNKNOWN, while it still computes, merges as before.
                            Ok(())
                                if pushed.is_some()
                                    && pr.state == "OPEN"
                                    && gh.mergeable(number)? == CONFLICTING =>
                            {
                                let refusal = conflicts(git, &base, &r, &local, &here.top)?;
                                if matches!(refusal, Refusal::PushedHeadConflictsBehindMain { .. })
                                {
                                    return Err(refusal.into());
                                }
                                (
                                    format!(
                                        "the pushed head {r} is green but GitHub cannot merge it into main (conflicts)"
                                    ),
                                    refusal,
                                )
                            }
                            // A green pushed head under clean merges of main that lacks a change of main
                            // its own change meets: the lane's head holds main merged in, and only
                            // --push-head sends it up.
                            Ok(()) => match behind.then(moved_r).transpose()?.flatten() {
                                None => break 'picked (r, (number, pr)),
                                Some(moved) => {
                                    let refusal = main_moved(&r, moved.clone())?;
                                    if !matches!(refusal, Refusal::MainMovedLaneHolds { .. }) {
                                        return Err(refusal.into());
                                    }
                                    (
                                        format!(
                                            "the pushed head {r} is green, but main has moved in {moved} since it"
                                        ),
                                        refusal,
                                    )
                                }
                            },
                            Err(Error::Refused(Refusal::NotHosted { reason, .. })) => (
                                format!(
                                    "the pushed head {r} has no passing hosted gate ({reason})"
                                ),
                                Refusal::PushedHeadNotHosted {
                                    head: r.clone(),
                                    reason,
                                },
                            ),
                            Err(e @ (Error::Pending { .. } | Error::WaitedOut { .. }))
                                if behind =>
                            {
                                no_verdict(e)?
                            }
                            Err(e) => return Err(e),
                        },
                    }
                }
                Err(Error::Refused(Refusal::PrClosed { number })) => (
                    format!("pull request #{number} for the pushed head {r} was closed"),
                    Refusal::PushedHeadClosed {
                        head: r.clone(),
                        number,
                    },
                ),
                Err(e) => return Err(e),
            };
            if !push_head {
                return Err(refusal.into());
            }
            println!("{why}; pushing the lane's head {local}, as --push-head asks");
            let opened = open(&local)?;
            judge_pushed(&opened.1, &local)?;
            (local.clone(), opened)
        }
        None => {
            if let Some(r) = &ahead {
                if push_head {
                    println!(
                        "pushing the lane's head {local} over the pushed head {r}, as --push-head asks; the push cancels the pushed head's hosted run"
                    );
                } else {
                    let any_open = match gh.branch_prs(&branch, r)? {
                        BranchPrs::Open => true,
                        BranchPrs::ClosedFor(number) => {
                            // A push would open a new pull request beside the one a person
                            // closed: only --push-head does that.
                            return Err(Refusal::PushedHeadClosed {
                                head: r.clone(),
                                number,
                            }
                            .into());
                        }
                        BranchPrs::None => false,
                    };
                    // A run that passes or has no verdict yet may still land the pushed head, and
                    // a push would cancel it; a refused run, or one that a failed job already
                    // makes red, is worth nothing, so the lane's head goes up in its place. Any
                    // open pull request of the branch counts, since GitHub may still show an
                    // older head on it right after a push.
                    let state = if any_open {
                        let proof = prove(&main, mode, r, &repo);
                        match over_pushed_head(r, &local, proof, |run| gh.jobs(run))? {
                            Over::Refuse(state) => Some(state),
                            Over::Push(line) => {
                                println!("{line}");
                                None
                            }
                        }
                    } else {
                        None
                    };
                    if let Some(state) = state {
                        return Err(Refusal::AheadOfPushedHead {
                            head: r.clone(),
                            local: local.clone(),
                            state,
                        }
                        .into());
                    }
                }
            }
            let opened = open(&local)?;
            if push_head && ahead.is_some() {
                judge_pushed(&opened.1, &local)?;
            } else {
                judge(&opened.1, &local)?;
            }
            (local.clone(), opened)
        }
    };
    let proven = match pr.state.as_str() {
        "MERGED" => None,
        "CLOSED" => return Err(Refusal::PrClosed { number }.into()),
        _ => {
            // The base may have moved since the first proof: ask again on today's origin/main.
            main_git.fetch(REMOTE)?;
            main_ready(&main_git, &base)?;
            // A local proof judges H on the origin/main gate-proof reads in its own process, and
            // another session's fetch may move it meanwhile: the base it judged is the one read
            // before it, and only while the one read after it is the same. The hosted proof
            // judges H alone; where main moved since H is asked after it.
            let proven = (mode != Mode::Hosted)
                .then(|| tip(git, &base))
                .transpose()?;
            prove(&main, mode, &head, &repo)?;
            if let Some(p) = &proven
                && tip(git, &base)? != *p
            {
                return Err(Refusal::BaseMoved.into());
            }
            // Read after the proof, so the base GitHub shows is compared with the one just proven.
            let pr = gh.view(number)?;
            check_open(&pr, &head)?;
            if let Some(p) = &proven
                && pr.base_ref_oid != *p
            {
                return Err(Refusal::BaseMoved.into());
            }
            // A green gate judged H alone: a change main gained since H that meets H's never ran
            // with it.
            if let Some(moved) = meets(&head, true)? {
                return Err(main_moved(&head, moved)?.into());
            }
            let merged = gh.run(&[
                "pr",
                "merge",
                &number.to_string(),
                "--merge",
                &format!("--match-head-commit={head}"),
            ]);
            // GitHub may still compute mergeability (UNKNOWN) when it is read before the merge, so
            // a conflict can show only here: the pushed head refuses as one read CONFLICTING does.
            if let Err(Error::Command { detail, .. }) = &merged
                && pushed.as_deref() == Some(head.as_str())
                && detail.to_lowercase().contains("merge conflicts")
            {
                return Err(conflicts(git, &base, &head, &local, &here.top)?.into());
            }
            merged?;
            proven
        }
    };

    let merge = verify(&gh, &main_git, git, number, &head, &base, proven.as_deref())?;
    println!("landed {head} as {merge} (#{number})");
    cancel_dead_runs(&gh, mode, &branch, &head);
    let done = after_merge(&here, &main, &merge, &head, kept(&head));
    let done = free_landed(&here, &main, keep_build, &branch, kept(&head), done);
    Ok((
        done,
        Landed {
            merge: Some(merge),
            pr: Some(number),
        },
    ))
}

/// The refusal for a green pushed head `r` that GitHub cannot merge into main. A lane head
/// without the newest main would conflict as well: pushing it would only start a run that cannot
/// land, so that refusal asks for a sync first.
fn conflicts(git: &Git, base: &str, r: &str, local: &str, lane: &Utf8Path) -> Result<Refusal> {
    let (head, local) = (r.to_owned(), local.to_owned());
    Ok(if git.is_ancestor(base, &local)? {
        Refusal::PushedHeadConflicts { head, local }
    } else {
        Refusal::PushedHeadConflictsBehindMain {
            head,
            local,
            lane: lane.to_string(),
        }
    })
}

/// Pushes H, opens or reuses its pull request and reads it. After a push of this run, a pull
/// request that still shows the old head is looked at again, as [`await_head`] says.
fn open_pr(
    git: &Git,
    gh: &Gh<'_>,
    branch: &str,
    head: &str,
    mode: Mode,
    clock: &WaitClock,
) -> Result<(u64, Pr)> {
    let subject = git
        .run(&["log", "-1", "--format=%s", head])?
        .trim()
        .to_owned();
    // A push moves the head of every open pull request from the branch, one into another base
    // too: that one refuses first.
    gh.ours(branch)?;
    let pushed = push(git, branch, head)?;
    await_head(
        pushed,
        || {
            let number = pull_request(gh, branch, head, &subject, mode)?;
            let pr = gh.view(number)?;
            // check_open gives another base or another repository before another head, so only
            // the head, which a wait can heal, is looked at again.
            if pr.state == "OPEN" {
                check_open(&pr, head)?;
            }
            Ok((number, pr))
        },
        |step| clock.pause(step),
    )
}

/// Runs `look`, which reads the pull request. When this run has just `pushed`, a look that finds
/// the pull request still showing another head is taken again, [`HEAD_LOOKS`] more times, one
/// [`POLL`] apart; without a push of this run that refusal stands at once. Every other refusal
/// (closed, another base, another repository, several pull requests) stands at once too. Its
/// sleeps are [`WaitClock::pause`]s: at most `HEAD_LOOKS` x `POLL`, outside the `--wait` budget.
fn await_head<T>(
    pushed: bool,
    mut look: impl FnMut() -> Result<T>,
    mut sleep: impl FnMut(Duration),
) -> Result<T> {
    let mut left = if pushed { HEAD_LOOKS } else { 0 };
    loop {
        match look() {
            Err(Error::Refused(Refusal::PrHeadMoved { number, shown })) if left > 0 => {
                left -= 1;
                println!(
                    "pull request #{number} still shows head {shown} after this run's push; looking again in {} s",
                    POLL.as_secs()
                );
                sleep(POLL);
            }
            other => return other,
        }
    }
}

/// What judging an open pull request needs beside the pull request and its head.
struct Judge<'a> {
    main: &'a Utf8Path,
    repo: &'a str,
    clock: &'a WaitClock,
    gh: &'a Gh<'a>,
    /// The caller's name and the lane, which a hint's `lane sync` names.
    name: &'a str,
    lane: &'a Utf8Path,
}

/// While the pull request is open, checks that it targets main and shows H, and in the hosted
/// mode waits for H's hosted proof as `wait` says. A wait that finds no pull request run for H
/// [`NO_RUN_LOOKS`] looks in a row prints one hint and goes on; without a wait, a pending proof
/// with no run gains the hint when the pull request conflicts with main.
fn judge_open(pr: &Pr, head: &str, mode: Mode, wait: Wait, at: &Judge<'_>) -> Result<()> {
    if pr.state != "MERGED" && pr.state != "CLOSED" {
        check_open(pr, head)?;
        if mode == Mode::Hosted {
            let hint = Hint {
                number: pr.number,
                name: at.name,
                lane: at.lane,
            };
            // The hint's read is taken once, never again on an error: a failed read prints
            // nothing and the wait goes on.
            let once = Gh {
                again: None,
                ..*at.gh
            };
            let mergeable = || once.mergeable(pr.number);
            // The run's jobs are read once each time, never again on an error: a failed read
            // lists nothing and the wait goes on.
            let unfinished = |state: &str| {
                let read = once.jobs(run_of(state)?).ok()?;
                unfinished_jobs(&read.jobs, at.clock.unix_now())
            };
            let mut watch = NoRun::default();
            await_hosted(
                head,
                wait,
                || {
                    let got = prove(at.main, mode, head, at.repo);
                    if let Err(Error::Pending { state, .. }) = &got
                        && wait.is_some()
                        && let Some(m) = watch.look(state, mergeable)
                    {
                        println!("{}", hint.line(head, &m));
                    }
                    got
                },
                unfinished,
                |step| at.clock.sleep(step),
                || at.clock.waited(),
            )
            .map_err(|e| match wait {
                Some(_) => e,
                None => hint.on_pending(e, mergeable),
            })?;
        }
    }
    Ok(())
}

/// The looks of one wait that found no pull request run for H.
#[derive(Debug, Default)]
struct NoRun {
    /// Pending looks in a row whose state says no run exists.
    looks: u32,
    /// Whether this wait read the pull request's `mergeable` already.
    read: bool,
}

impl NoRun {
    /// Counts one pending look with `state`. On the [`NO_RUN_LOOKS`]-th look in a row with no run,
    /// once in a wait, gives what `read` says of the pull request's `mergeable`; nothing on every
    /// other look, and nothing when that read fails.
    fn look(&mut self, state: &str, read: impl FnOnce() -> Result<String>) -> Option<String> {
        if !state.contains(NO_RUN) {
            self.looks = 0;
            return None;
        }
        self.looks += 1;
        if self.read || self.looks < NO_RUN_LOOKS {
            return None;
        }
        self.read = true;
        read().ok()
    }
}

/// The words of the hint about a pull request with no run of the hosted gate.
struct Hint<'a> {
    number: u64,
    name: &'a str,
    lane: &'a Utf8Path,
}

impl Hint<'_> {
    /// Why GitHub makes no run for a pull request that conflicts with main, and the way out.
    fn conflicts(&self) -> String {
        format!(
            "pull request #{} conflicts with main, and GitHub makes no run for a pull request that conflicts with its base: merge main into the lane with lane sync --as {} --lane {}, then run lane land --hosted --push-head",
            self.number, self.name, self.lane
        )
    }

    /// The one line a wait prints after [`NO_RUN_LOOKS`] looks with no run, by what GitHub says
    /// of the pull request's `mergeable`.
    fn line(&self, head: &str, mergeable: &str) -> String {
        let minutes = (POLL * NO_RUN_LOOKS).as_secs() / 60;
        let n = self.number;
        if mergeable == CONFLICTING {
            format!(
                "hosted gate: no pull request run for {head} after {minutes} min; {}; this wait goes on",
                self.conflicts()
            )
        } else {
            format!(
                "hosted gate: GitHub has made no pull request run for {head} after {minutes} min, and pull request #{n} reads {mergeable}, not conflicting; GitHub may have lost the event: close and reopen pull request #{n}, or push a new head, so that it makes one; this wait goes on"
            )
        }
    }

    /// A pending proof with no run, without a wait, gains [`Hint::conflicts`] when one read of
    /// `mergeable` says the pull request conflicts; every other error, and a failed read, stand
    /// as they are.
    fn on_pending(&self, e: Error, read: impl FnOnce() -> Result<String>) -> Error {
        match e {
            Error::Pending { head, state }
                if state.contains(NO_RUN) && read().is_ok_and(|m| m == CONFLICTING) =>
            {
                Error::Pending {
                    head,
                    state: format!("{state}; {}", self.conflicts()),
                }
            }
            other => other,
        }
    }
}

/// The clock and the sleep of every wait of one run. On the real clock by default. Under
/// [`crate::machine::TEST_POLL_VAR`] a step sleeps what the key names and spends the whole step of the budget,
/// so the budget counts steps, never real time: a short step cannot make a wait look more often.
struct WaitClock {
    test: Option<Duration>,
    /// The wall clock's Unix seconds at the start under [`crate::machine::TEST_NOW_VAR`].
    test_now: Option<u64>,
    start: OnceCell<Instant>,
    stepped: Cell<Duration>,
    /// Real time paused after the budget's clock started, which the budget does not count.
    paused: Cell<Duration>,
}

impl WaitClock {
    fn from_env() -> Self {
        Self {
            test_now: test_now(),
            ..Self::new(test_step())
        }
    }

    fn new(test: Option<Duration>) -> Self {
        Self {
            test,
            test_now: None,
            start: OnceCell::new(),
            stepped: Cell::new(Duration::ZERO),
            paused: Cell::new(Duration::ZERO),
        }
    }

    /// Sleeps one wait step of `step`.
    fn sleep(&self, step: Duration) {
        match self.test {
            Some(real) => {
                self.stepped.set(self.stepped.get() + step);
                std::thread::sleep(real);
            }
            None => std::thread::sleep(step),
        }
    }

    /// Sleeps one look step of `step` outside every wait for the hosted gate. It spends none of
    /// the `--wait` budget: on the real clock, a pause after the first wait is taken back out.
    fn pause(&self, step: Duration) {
        let real = self.test.unwrap_or(step);
        std::thread::sleep(real);
        if self.test.is_none() && self.start.get().is_some() {
            self.paused.set(self.paused.get() + real);
        }
    }

    /// What this run's waits have spent of the budget.
    fn waited(&self) -> Duration {
        match self.test {
            Some(_) => self.stepped.get(),
            None => waited(&self.start, Instant::now()).saturating_sub(self.paused.get()),
        }
    }

    /// The wall clock's Unix seconds, which a job's age is read against. Under
    /// [`crate::machine::TEST_NOW_VAR`] it is that start plus what the waits have spent.
    fn unix_now(&self) -> u64 {
        match self.test_now {
            Some(start) => start + self.waited().as_secs(),
            None => std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
        }
    }
}

/// One job of a hosted gate run, as `gh run view --json=jobs` reads it.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Job {
    name: String,
    status: String,
    /// How a completed job ended (`success`, `failure`, `timed_out`, `cancelled`, ...); gh gives
    /// `""` while it runs.
    #[serde(default)]
    conclusion: Option<String>,
    /// When GitHub started the job; for a job still queued, when GitHub queued it.
    #[serde(default)]
    started_at: Option<String>,
}

/// One read of a hosted gate run, as `gh run view --json=attempt,jobs` gives it.
#[derive(Debug, Clone, Deserialize)]
struct RunJobs {
    /// The run's attempt the jobs belong to: 1 for its first, more for a re-run; `None` when gh
    /// names none.
    #[serde(default)]
    attempt: Option<u64>,
    jobs: Vec<Job>,
}

/// The run id in the URL a pending state ends with (`run https://<host>/<owner>/<repo>/actions/runs/<id>`);
/// `None` when the state names no run.
fn run_of(state: &str) -> Option<&str> {
    let (_, rest) = state.rsplit_once("/actions/runs/")?;
    let id = rest.split(|c: char| !c.is_ascii_digit()).next()?;
    (!id.is_empty()).then_some(id)
}

/// The jobs of a run that have not finished, each with its state and how long it has been in it
/// by `now`, as `mac tauri queued 113 min with no runner; mac crates in progress 12 min`;
/// `None` when every job has finished. A job with no readable time is named without an age.
fn unfinished_jobs(jobs: &[Job], now: u64) -> Option<String> {
    let words: Vec<String> = jobs
        .iter()
        .filter(|j| j.status != "completed")
        .map(|j| {
            let age = j
                .started_at
                .as_deref()
                .and_then(secs_of_rfc3339)
                .map_or_else(String::new, |at| {
                    format!(" {} min", now.saturating_sub(at) / 60)
                });
            let name = &j.name;
            match j.status.as_str() {
                "queued" => format!("{name} queued{age} with no runner"),
                other => format!("{name} {}{age}", other.replace('_', " ")),
            }
        })
        .collect();
    (!words.is_empty()).then(|| words.join("; "))
}

/// The hosted gate's workflow file, as `gh run list --workflow` names it.
const HOSTED_WORKFLOW: &str = "hosted-gate.yml";

/// One run of the hosted gate, as `gh run list --json=databaseId,status,headSha,headBranch,event`
/// reads it.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    database_id: u64,
    status: String,
    head_sha: String,
    head_branch: String,
    event: String,
}

/// The ids of the pull request runs of `head` from `branch` among `runs` that have not completed.
/// A run of another commit, branch or event is never one of them, whatever gh's filter let
/// through: another branch's open pull request with the same head still needs its run as proof.
fn live_runs(runs: &[Run], branch: &str, head: &str) -> Vec<u64> {
    runs.iter()
        .filter(|r| {
            r.head_sha == head
                && r.head_branch == branch
                && r.event == "pull_request"
                && r.status != "completed"
        })
        .map(|r| r.database_id)
        .collect()
}

/// After a merge of `head` that a mode with no hosted verdict made or found, cancels each hosted
/// gate run of `head`'s pull request from `branch` that has not completed, one line each: it only
/// holds GitHub's runners. A completed run is never asked to cancel, so a second run does no harm.
/// A failed read or cancel prints why and changes nothing else: the merge is done, and a run left
/// alone ends by itself. `--hosted` never comes here, since its run is the proof.
fn cancel_dead_runs(gh: &Gh<'_>, mode: Mode, branch: &str, head: &str) {
    if mode.leaves_a_dead_run() {
        cancel_live_runs(gh, branch, head);
    }
}

/// Cancels each hosted gate run of `head`'s pull request from `branch` that has not completed, as
/// [`cancel_dead_runs`] says, whatever the mode: a batch merge lands each lane's head while that
/// lane's own run may still go on.
fn cancel_live_runs(gh: &Gh<'_>, branch: &str, head: &str) {
    let why = |e: Error| {
        let text = e.to_string();
        one_sentence(text.lines().next().unwrap_or_default())
    };
    let runs = match gh.runs(head) {
        Ok(runs) => runs,
        Err(e) => {
            println!(
                "hosted gate: the runs of {head} could not be read, so none was cancelled: {}",
                why(e)
            );
            return;
        }
    };
    for id in live_runs(&runs, branch, head) {
        let id = id.to_string();
        match gh.run(&["run", "cancel", &id]) {
            Ok(_) => println!(
                "hosted gate: cancelled run {id} of {head}: its pull request is merged, so the run proves nothing more"
            ),
            Err(e) => println!(
                "hosted gate: run {id} of {head} not cancelled: {}; it runs on and proves nothing",
                why(e)
            ),
        }
    }
}

/// The name of the hosted gate's fan-in job, whose verdict is the check `gate`.
const GATE_JOB: &str = "gate";

/// What `--hosted` with neither flag does over the pushed head R that the lane's head holds real
/// commits over.
#[derive(Debug, PartialEq, Eq)]
enum Over {
    /// R's run may still land and a push would cancel it: nothing is pushed, and the refusal
    /// names this state of R's hosted gate.
    Refuse(String),
    /// R's run cannot land: this line is printed and the lane's head is pushed.
    Push(String),
}

/// What happens over the pushed head `r` that `local` holds real commits over, by `proof`, R's
/// hosted proof, and `jobs`, one read of the jobs of the run a pending state names. A pending first
/// attempt with a job that already failed can only end red: the gate job fails every needed job
/// whose result is `failure`, selected or not, and a timed-out job's result is `failure` too. A
/// later attempt is a re-run, which our rules allow after a timeout; GitHub may still list the
/// earlier attempt's failed job for a moment, and a push would cancel the re-run, so it refuses.
fn over_pushed_head(
    r: &str,
    local: &str,
    proof: Result<()>,
    jobs: impl FnOnce(&str) -> Result<RunJobs>,
) -> Result<Over> {
    match proof {
        Ok(()) => Ok(Over::Refuse("passed".to_owned())),
        Err(Error::Pending { state, .. }) => {
            let pending = |more: &str| Over::Refuse(format!("has no verdict yet ({state}{more})"));
            let Some(run) = run_of(&state) else {
                return Ok(pending(""));
            };
            Ok(match jobs(run) {
                Ok(read) => match (failed_jobs(&read.jobs), read.attempt) {
                    (None, _) => pending(""),
                    (Some(failed), Some(1)) => Over::Push(format!(
                        "the pushed head {r}'s hosted run can only end red: {failed}; pushing the lane's head {local}, which holds newer commits, and its push replaces that run"
                    )),
                    (Some(_), Some(n)) => pending(&format!(
                        "; its run is on attempt {n}, a re-run that a push would cancel"
                    )),
                    (Some(_), None) => pending(
                        "; its run names no attempt, so a re-run that a push would cancel cannot be ruled out",
                    ),
                },
                Err(e) => {
                    let why = e.to_string();
                    let why = one_sentence(why.lines().next().unwrap_or_default());
                    pending(&format!("; its run's jobs could not be read: {why}"))
                }
            })
        }
        Err(Error::Refused(Refusal::NotHosted { reason, .. })) => Ok(Over::Push(format!(
            "the pushed head {r} has no passing hosted gate ({reason}); pushing the lane's head {local}, which holds newer commits"
        ))),
        Err(e) => Err(e),
    }
}

/// The jobs other than the gate job itself that completed with `failure` or `timed_out`, as
/// `job lint concluded failure, job mac crates concluded timed_out`; `None` when there are none. A
/// cancelled, skipped or neutral job does not count.
fn failed_jobs(jobs: &[Job]) -> Option<String> {
    let words: Vec<String> = jobs
        .iter()
        .filter(|j| j.name != GATE_JOB && j.status == "completed")
        .filter_map(|j| {
            let c = j.conclusion.as_deref()?;
            matches!(c, "failure" | "timed_out").then(|| format!("job {} concluded {c}", j.name))
        })
        .collect();
    (!words.is_empty()).then(|| words.join(", "))
}

/// `remote`, origin's tip of the branch, when it is a commit this repository holds and
/// `local` is strictly ahead of it; else `None`.
fn tip_under(git: &Git, remote: Option<&str>, local: &str) -> Result<Option<String>> {
    let Some(remote) = remote else {
        return Ok(None);
    };
    if remote == local
        || !git.test(&["cat-file", "-e", &format!("{remote}^{{commit}}")])?
        || !git.is_ancestor(remote, local)?
    {
        return Ok(None);
    }
    Ok(Some(remote.to_owned()))
}

/// True when `local` adds only clean merges of `base` to `remote`, its ancestor, as `lane sync`
/// makes them. Each commit on `local`'s first-parent chain down to `remote` must be a merge of
/// two parents whose second parent `base` holds, and `git merge-tree --write-tree` of its two
/// parents must give a clean merge with the commit's own tree, so a merge that kept a
/// hand-resolved conflict or a hand-made change does not count. Last, no commit that is not a
/// merge may be reachable from `local` but from neither `remote` nor `base`.
fn only_merges_over(git: &Git, remote: &str, local: &str, base: &str) -> Result<bool> {
    let chain = git.run(&[
        "rev-list",
        "--first-parent",
        "--parents",
        &format!("{remote}..{local}"),
    ])?;
    let mut bottom = None;
    for line in chain.lines() {
        let parts: Vec<&str> = line.split(' ').collect();
        let [commit, first, second] = parts[..] else {
            return Ok(false);
        };
        if !git.is_ancestor(second, base)? || !redone_alike(git, commit, first, second)? {
            return Ok(false);
        }
        bottom = Some(first);
    }
    if bottom != Some(remote) {
        return Ok(false);
    }
    let own = git.run(&["rev-list", "--no-merges", local, "--not", remote, base])?;
    Ok(own.trim().is_empty())
}

/// True when git merges `first` and `second` with no conflict into `commit`'s tree.
fn redone_alike(git: &Git, commit: &str, first: &str, second: &str) -> Result<bool> {
    let args = ["merge-tree", "--write-tree", "--no-messages", first, second];
    let out = git.output(&args)?;
    match out.status.code() {
        Some(0) => {}
        Some(1) => return Ok(false),
        _ => return Err(failure(crate::machine::GIT, git.dir(), &args, &out)),
    }
    let redone = String::from_utf8_lossy(&out.stdout);
    let tree = git.run(&["rev-parse", "--verify", &format!("{commit}^{{tree}}")])?;
    Ok(redone.lines().next().map(str::trim) == Some(tree.trim()))
}

/// True when every commit `rev` reaches that `base` does not is a two-parent merge that git
/// redoes with no conflict to the same tree: then `rev` holds no work `base` lacks. A merge
/// with a hand-resolved conflict or a hand-made change, and any commit that is not a merge,
/// make it false.
pub(crate) fn only_clean_merges(git: &Git, rev: &str, base: &str) -> Result<bool> {
    let own = git.run(&["rev-list", "--no-merges", rev, "--not", base])?;
    if !own.trim().is_empty() {
        return Ok(false);
    }
    let merges = git.run(&["rev-list", "--merges", "--parents", rev, "--not", base])?;
    for line in merges.lines() {
        let parts: Vec<&str> = line.split(' ').collect();
        let [commit, first, second] = parts[..] else {
            return Ok(false);
        };
        if !redone_alike(git, commit, first, second)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Where the lane's HEAD stands after its landing; the lane is never moved by it.
#[derive(Debug, Clone, Copy)]
enum Kept<'a> {
    /// At the commit that landed.
    Landed,
    /// At this head, which adds only clean merges of origin/main to the commit that landed.
    CleanMerges(&'a str),
    /// At this head, which holds commits newer than the one that landed: `--pushed-head` left them
    /// unpushed, and the lane's branch keeps them.
    Unlanded(&'a str),
}

impl<'a> Kept<'a> {
    /// Where HEAD `local` stands once `landed` landed; `clean` when HEAD adds only clean merges
    /// of origin/main to the head picked first.
    fn of(landed: &str, local: &'a str, clean: bool) -> Self {
        if landed == local {
            Self::Landed
        } else if clean {
            Self::CleanMerges(local)
        } else {
            Self::Unlanded(local)
        }
    }
}

/// The rules document; a landing that changes it is followed by the rules install.
pub const RULES_DOCUMENT: &str = ".hylla/constitutions.json";

/// The work after a merge that landed: every other lane synced as `lane sync --all` does, the
/// gate's checkout skipped while its round runs, then, when
/// the merge changed the rules document, the rules install in the main checkout and in each lane
/// the sync merged into. A failure here never undoes the landing: it prints what is left to do
/// and the landing ends `Partial`. `landed` is H and `kept` says where the lane's HEAD stands.
fn after_merge(here: &Here, main: &Utf8Path, merge: &str, landed: &str, kept: Kept<'_>) -> Done {
    let top = here.top.as_path();
    after_merges(here, main, merge, &[top], &[(top, landed, kept)])
}

/// [`after_merge`] for a merge that landed several lanes: the lanes in `left_out` are not synced,
/// and each of `kept` (a lane, the head it landed and where its HEAD stands) gets its line.
fn after_merges(
    here: &Here,
    main: &Utf8Path,
    merge: &str,
    left_out: &[&Utf8Path],
    kept: &[(&Utf8Path, &str, Kept<'_>)],
) -> Done {
    // The lanes that landed are left out and keep their HEAD, so a second run picks the same H
    // and finds its pull request by head.
    let synced = Repo::load(here).and_then(|repo| {
        let lanes: Vec<_> = repo
            .lanes
            .iter()
            .filter(|l| !left_out.contains(&l.path.as_path()))
            .collect();
        sync_lanes(&repo, &lanes, false)
    });
    let outcomes = match synced {
        Ok(o) => o,
        Err(e) => {
            println!("sync not run: {e}; run lane sync --as <your name> --all");
            return Done::Partial;
        }
    };
    for (top, landed, kept) in kept {
        let at = match kept {
            Kept::Landed => "kept at the commit that landed".to_owned(),
            Kept::CleanMerges(head) => format!(
                "kept at its head {head}, which adds only clean merges of origin/main to the commit that landed"
            ),
            Kept::Unlanded(head) => format!(
                "kept at its head {head}, which holds commits newer than {landed} that are not landed and not pushed"
            ),
        };
        // lane cut --slot refuses the gate's checkout, so only another lane gets that advice.
        if crate::lanes::is_gate(top) {
            println!("{top} {at}");
        } else {
            println!("{top} {at}; lane cut --slot starts its next branch");
        }
    }
    let mut done = done_of(&outcomes);
    let rules = Git::at(main).run(&[
        "diff",
        "--name-only",
        &format!("{merge}^1"),
        merge,
        "--",
        RULES_DOCUMENT,
    ]);
    match rules {
        Ok(text) if text.trim().is_empty() => return done,
        Ok(_) => {}
        Err(e) => {
            println!(
                "rules install not run: could not read whether {merge} changed {RULES_DOCUMENT}: {e}"
            );
            return Done::Partial;
        }
    }
    let main_current = outcomes
        .iter()
        .any(|(p, o)| p == main && matches!(o, Outcome::Merged | Outcome::Current));
    let mut targets: Vec<Utf8PathBuf> = vec![main.to_owned()];
    targets.extend(
        outcomes
            .iter()
            .filter(|(p, o)| p != main && matches!(o, Outcome::Merged))
            .map(|(p, _)| p.clone()),
    );
    for target in &targets {
        if !main_current {
            println!(
                "{target} rules not installed: the main checkout is not on {merge}, so its xtask is not main's; once it is, run: {}",
                install_line(main, target)
            );
            done = Done::Partial;
            continue;
        }
        match install(main, target) {
            Ok(Installed::Done(summary)) => println!("{target} rules installed: {summary}"),
            Ok(Installed::Declined(changed)) => {
                println!(
                    "{target} rules not installed: it names generated files a person changed since the last install ({}), so it was answered no; read its list, then run: {}",
                    changed.join(", "),
                    ask_line(main, target)
                );
                done = Done::Partial;
            }
            Err(e) => {
                println!(
                    "{target} rules not installed: {e}; run: {}",
                    install_line(main, target)
                );
                done = Done::Partial;
            }
        }
    }
    for (path, outcome) in &outcomes {
        if !matches!(outcome, Outcome::Merged | Outcome::Current) && path != main {
            println!("{}", not_installed(main, path, outcome));
            done = Done::Partial;
        }
    }
    done
}

/// The line for a lane other than main that the sync after a landing left without the rules. A
/// lane that merged but whose index or files do not match, or could not be checked against, its
/// new head gets no `lane sync` advice: a later sync finds it current and never names it again.
fn not_installed(main: &Utf8Path, path: &Utf8Path, outcome: &Outcome) -> String {
    let install = install_line(main, path);
    match outcome {
        Outcome::Mismatch(_) => format!(
            "{path} rules not installed: it merged, but its index or files do not match its new head; an orch must look before any commit there, and once the lane matches its head, run: {install}"
        ),
        Outcome::Unchecked(_) => format!(
            "{path} rules not installed: it merged, but whether its index and files match its new head could not be checked; an orch must look before any commit there, and once the lane matches its head, run: {install}"
        ),
        _ => format!("{path} rules not installed: not synced; after lane sync, run: {install}"),
    }
}

/// The last step after a merge: frees the build output of the lane that landed, as
/// [`crate::free::after_land`] does, unless `--keep-build` asks to keep it, the lane holds
/// commits that did not land, or it is the gate's checkout. It never changes `done`.
fn free_landed(
    here: &Here,
    main: &Utf8Path,
    keep_build: bool,
    branch: &str,
    kept: Kept<'_>,
    done: Done,
) -> Done {
    let why = if keep_build {
        Some("as --keep-build asks")
    } else if matches!(kept, Kept::Unlanded(_)) {
        Some("since the lane holds commits that did not land")
    } else if crate::lanes::is_gate(&here.top) {
        Some("since the gate's checkout keeps its build folders")
    } else {
        None
    };
    if let Some(why) = why {
        println!("build output: left, {why}");
        return done;
    }
    let prepare = || -> Result<_> {
        let hold = crate::lane_lock::hold_or_fail(&here.git, &here.top, "land cleanup")?;
        if here.git.branch()?.as_deref() != Some(branch) || !here.git.is_clean(true)? {
            return Err(Error::Failed("the landed lane changed".into()));
        }
        let base = format!("{REMOTE}/{DEFAULT_BRANCH}");
        if !here.git.is_ancestor("HEAD", &base)? && !only_clean_merges(&here.git, "HEAD", &base)? {
            return Err(Error::Failed(
                "the lane holds work that did not land".into(),
            ));
        }
        let scope = crate::free::Scope::read(&here.git, &here.top).map_err(Error::Failed)?;
        Ok((hold, scope))
    };
    match prepare() {
        Ok((hold, scope)) => crate::free::after_land(
            &crate::free::RealEdge {
                main,
                worker: Some((&hold, &scope)),
            },
            Ok(scope.clone()),
            None,
            done,
        ),
        Err(e) => {
            println!("build output: nothing freed: {e}");
            done
        }
    }
}

/// The install's argv for cargo in the main checkout, so main's own xtask writes `root`'s rules.
fn install_args(root: &Utf8Path) -> Vec<&str> {
    vec![
        "run",
        "--locked",
        "--quiet",
        "--package",
        "xtask",
        "--",
        "constitution",
        "install",
        "--root",
        root.as_str(),
    ]
}

/// The install as a shell line orch can paste.
fn install_line(main: &Utf8Path, root: &Utf8Path) -> String {
    format!(
        "cd {main} && printf 'yes\\n' | {CARGO} {}",
        install_args(root).join(" ")
    )
}

/// The install as a shell line that leaves its question to orch.
fn ask_line(main: &Utf8Path, root: &Utf8Path) -> String {
    format!("cd {main} && {CARGO} {}", install_args(root).join(" "))
}

/// How a rules install ended.
enum Installed {
    /// It wrote; its last line.
    Done(String),
    /// Answered no, because its list named these generated files a person changed.
    Declined(Vec<String>),
}

/// The line the install prints before its question for a generated file a person changed.
const CHANGED_MARK: &str = "changed since the last install: ";

/// Runs the rules install for `root` from the main checkout. It reads the install's list up to
/// its question and answers `yes` only when the list names no generated file a person changed.
fn install(main: &Utf8Path, root: &Utf8Path) -> Result<Installed> {
    use std::io::BufRead as _;
    let args = install_args(root);
    let mut child = proof_command(main, &args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|source| Error::Spawn {
            program: CARGO.into(),
            source,
        })?;
    // Stderr is drained beside the list, so a full pipe never stops the install before its question.
    let err_reader = child.stderr.take().map(|mut e| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = std::io::Read::read_to_end(&mut e, &mut buf);
            buf
        })
    });
    let mut stdout = std::io::BufReader::new(
        child
            .stdout
            .take()
            .ok_or_else(|| Error::Failed("the rules install gave no output pipe".into()))?,
    );
    let mut text = String::new();
    let mut changed = Vec::new();
    loop {
        let mut line = String::new();
        let read = stdout.read_line(&mut line).map_err(|source| Error::Io {
            what: "read the rules install's list".into(),
            source,
        })?;
        if read == 0 {
            break;
        }
        text.push_str(&line);
        if let Some((_, rest)) = line.split_once(CHANGED_MARK) {
            changed.push(rest.trim().to_owned());
        }
        if line.trim() == "Type yes to write them:" {
            break;
        }
    }
    if let Some(mut stdin) = child.stdin.take() {
        let answer: &[u8] = if changed.is_empty() {
            b"yes\n"
        } else {
            b"no\n"
        };
        // An install that ends before it reads its answer closes the pipe; its exit says why.
        let _ = stdin.write_all(answer);
    }
    let _ = std::io::Read::read_to_string(&mut stdout, &mut text);
    let status = child.wait().map_err(|source| Error::Io {
        what: "wait for the rules install".into(),
        source,
    })?;
    if !changed.is_empty() {
        return Ok(Installed::Declined(changed));
    }
    let stderr = err_reader.and_then(|h| h.join().ok()).unwrap_or_default();
    if !status.success() {
        let out = std::process::Output {
            status,
            stdout: text.into_bytes(),
            stderr,
        };
        return Err(failure(CARGO, main, &args, &out));
    }
    Ok(Installed::Done(
        text.lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("no output")
            .trim()
            .to_owned(),
    ))
}

/// The full commit id `rev` names now.
fn tip(git: &Git, rev: &str) -> Result<String> {
    let id = git.run(&["rev-parse", "--verify", &format!("{rev}^{{commit}}")])?;
    Ok(id.trim().to_owned())
}

/// H is already in origin/main: name its merged pull request when exactly one has H as head.
fn already_landed(gh: &Gh<'_>, branch: &str, head: &str) -> Result<(Done, Landed)> {
    let merged: Vec<Pr> = gh
        .list(branch, "merged")?
        .into_iter()
        .filter(|p| {
            !p.is_cross_repository && p.base_ref_name == DEFAULT_BRANCH && p.head_ref_oid == head
        })
        .collect();
    if let [pr] = merged.as_slice()
        && let Some(m) = &pr.merge_commit
    {
        println!("already landed {head} as {} (#{})", m.oid, pr.number);
        return Ok((
            Done::All,
            Landed {
                merge: Some(m.oid.clone()),
                pr: Some(pr.number),
            },
        ));
    }
    println!("already in origin/main: {head}");
    Ok((Done::All, Landed::default()))
}

/// The lane's head `local` adds only clean merges of origin/main: names the newest merged pull
/// request of the branch whose head both `local` and origin/main hold, with that head, or says
/// that nothing is left to land.
fn landed_under(
    gh: &Gh<'_>,
    git: &Git,
    branch: &str,
    local: &str,
    base: &str,
) -> Result<Option<(String, Landed)>> {
    let mut found = None;
    for pr in gh.list(branch, "merged")? {
        if pr.is_cross_repository || pr.base_ref_name != DEFAULT_BRANCH {
            continue;
        }
        let Some(m) = &pr.merge_commit else { continue };
        let h = &pr.head_ref_oid;
        let held = git.test(&["cat-file", "-e", &format!("{h}^{{commit}}")])?
            && git.is_ancestor(h, local)?
            && git.is_ancestor(h, base)?;
        let newer = found
            .as_ref()
            .is_none_or(|(_, number, _): &(String, u64, String)| pr.number > *number);
        if held && newer {
            found = Some((h.clone(), pr.number, m.oid.clone()));
        }
    }
    let Some((head, number, merge)) = found else {
        println!(
            "already in origin/main: the lane's head {local} adds only clean merges of origin/main, so nothing is left to land"
        );
        return Ok(None);
    };
    println!(
        "already landed {head} as {merge} (#{number}); the lane's head {local} adds only clean merges of origin/main to it"
    );
    Ok(Some((
        head,
        Landed {
            merge: Some(merge),
            pr: Some(number),
        },
    )))
}

/// The main checkout runs the proof, so its xtask must be main's: on `main`, at or behind
/// origin/main, with no change to a tracked file and no untracked file where xtask builds from.
/// An untracked file elsewhere, like a root `pnpm-lock.yaml`, does not reach xtask's build.
fn main_ready(main_git: &Git, base: &str) -> Result<()> {
    let not_ready = |why: String| -> Error { Refusal::MainNotReady { why }.into() };
    match main_git.branch()? {
        Some(b) if b == DEFAULT_BRANCH => {}
        other => {
            return Err(not_ready(format!(
                "is on {}, not {DEFAULT_BRANCH}",
                other.as_deref().unwrap_or("a detached HEAD")
            )));
        }
    }
    if !main_git.is_ancestor("HEAD", base)? {
        return Err(not_ready(format!("holds commits {base} does not")));
    }
    let tracked = main_git.run(&["status", "--porcelain", "--untracked-files=no"])?;
    let untracked = main_git.run(&[
        "status",
        "--porcelain",
        "--untracked-files=all",
        "--",
        "xtask",
        ".hylla/launcher",
        "crates",
        ".cargo",
    ])?;
    if let Some(line) = tracked.lines().chain(untracked.lines()).next() {
        return Err(not_ready(format!(
            "has uncommitted changes ({})",
            line.trim()
        )));
    }
    Ok(())
}

/// `host/owner/name` from an https, ssh or scp-style git URL; `None` for anything else.
pub fn github_repo(url: &str) -> Option<String> {
    let rest = if let Some(r) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("ssh://"))
    {
        let r = r.split_once('@').map_or(r, |(_, after)| after);
        r.to_owned()
    } else {
        let (user_host, path) = url.split_once(':')?;
        let (_, host) = user_host.split_once('@')?;
        format!("{host}/{path}")
    };
    let rest = rest.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let parts: Vec<&str> = rest.split('/').collect();
    let ok = parts.len() == 3
        && parts.iter().all(|p| {
            !p.is_empty()
                && !p.starts_with('-')
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        });
    ok.then(|| parts.join("/"))
}

/// How long this run has waited by `now`; the first call starts its clock.
fn waited(clock: &OnceCell<Instant>, now: Instant) -> Duration {
    now.saturating_duration_since(*clock.get_or_init(|| now))
}

/// The line a wait starts with: how often it looks and how much of the run's budget is left.
fn wait_line(head: &str, left: Duration) -> String {
    let minutes = left.as_secs().div_ceil(60);
    if minutes == 0 {
        format!(
            "waiting for the hosted gate on {head}: one look now, as this run's --wait budget is spent"
        )
    } else {
        format!(
            "waiting for the hosted gate on {head}: one look every {} s, at most {minutes} min",
            POLL.as_secs()
        )
    }
}

/// The state of a wait that ran out: what this run waited in all, what `--wait` allows, and the
/// run's `jobs` that have not finished, when one read of them named any.
fn out_of_wait(waited: Duration, limit: Duration, state: &str, jobs: Option<&str>) -> String {
    let secs = waited.as_secs();
    let spent = if secs < 60 {
        format!("{secs} s")
    } else {
        format!("{} min", secs / 60)
    };
    let jobs = jobs.map_or_else(String::new, |j| format!("; still waiting at GitHub: {j}"));
    format!(
        "still after {spent} of waiting in this run, of the {} min --wait allows: {state}{jobs}",
        limit.as_secs() / 60
    )
}

/// Asks for the hosted proof until it is no longer pending. Without a wait, a pending verdict
/// ends the landing at once; with one, it asks every `POLL` until the wait is spent, printing
/// each new state. A look with no verdict at all is looked at again in the same budget, one line
/// each time, and the [`DEAD_LOOKS`]-th in a row ends the wait with a sentence that names its error.
/// While pending, at most every [`LIST_EVERY`] of the wait, the state's line also names what
/// `unfinished` gives for it, the run's jobs that have not finished; a wait that runs out names
/// them too and ends as [`Error::WaitedOut`]. `unfinished` is asked only under a wait.
fn await_hosted(
    head: &str,
    wait: Wait,
    mut prove: impl FnMut() -> Result<()>,
    mut unfinished: impl FnMut(&str) -> Option<String>,
    mut sleep: impl FnMut(Duration),
    mut elapsed: impl FnMut() -> Duration,
) -> Result<()> {
    let Some(limit) = wait else {
        return prove();
    };
    println!("{}", wait_line(head, limit.saturating_sub(elapsed())));
    let mut list_at = elapsed() + LIST_EVERY;
    let mut last = String::new();
    let mut dead = 0;
    loop {
        match prove() {
            Err(Error::NoVerdict(why)) => {
                dead += 1;
                if dead >= DEAD_LOOKS {
                    return Err(Error::NoVerdict(format!(
                        "hosted gate: no verdict from {DEAD_LOOKS} looks in a row, so the wait ends; the last error: {why}"
                    )));
                }
                if elapsed() + POLL > limit {
                    return Err(Error::NoVerdict(why));
                }
                println!(
                    "hosted gate: no verdict from look {dead} of {DEAD_LOOKS} in a row ({}); looking again in {} s",
                    why.lines().next().unwrap_or_default(),
                    POLL.as_secs()
                );
                last.clear();
                sleep(POLL);
            }
            Err(Error::Pending { state, .. }) => {
                dead = 0;
                let spent = elapsed();
                if spent + POLL > limit {
                    let jobs = unfinished(&state);
                    return Err(Error::WaitedOut {
                        head: head.to_owned(),
                        state: out_of_wait(spent, limit, &state, jobs.as_deref()),
                    });
                }
                let jobs = if spent >= list_at {
                    list_at = spent + LIST_EVERY;
                    unfinished(&state)
                } else {
                    None
                };
                if state != last || jobs.is_some() {
                    match &jobs {
                        Some(j) => println!("hosted gate: {state}; still waiting at GitHub: {j}"),
                        None => println!("hosted gate: {state}"),
                    }
                    last = state;
                }
                sleep(POLL);
            }
            other => return other,
        }
    }
}

/// Runs the main checkout's xtask on H; anything but its landable line stops the landing.
fn prove(main: &Utf8Path, mode: Mode, head: &str, repo: &str) -> Result<()> {
    waits_for_round(mode, gate_round_runs)?;
    let mut args = vec![
        "run",
        "--locked",
        "--quiet",
        "--package",
        "xtask",
        "--",
        "gate-proof",
    ];
    if let Some(flag) = mode.flag() {
        args.push(flag);
    }
    if mode == Mode::Hosted {
        args.push(repo);
    }
    args.push(head);
    let out = proof_command(main, &args)
        .output()
        .map_err(|source| Error::Spawn {
            program: CARGO.into(),
            source,
        })?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let blank = stdout.lines().all(|l| l.trim().is_empty());
    read_proof(mode, head, out.status.code(), &stdout).map_err(|e| match e {
        Error::Failed(why) => {
            let detail = failure(CARGO, main, &args, &out);
            let why = format!("{why}; {detail}");
            if no_verdict(out.status.code(), blank, &why) {
                Error::NoVerdict(why)
            } else {
                Error::Failed(why)
            }
        }
        other => other,
    })
}

/// True when a failed look gave no verdict on the gate: its cargo was killed by a signal; it
/// printed no line and exited other than 1; or it printed no line and exited 1, xtask's exit for
/// an error, on a failure [`github_unreachable`] reads in its text. Any other exit 1, such as
/// GitHub's 404, is a real failure.
fn no_verdict(code: Option<i32>, blank: bool, text: &str) -> bool {
    match code {
        None => true,
        Some(1) => blank && github_unreachable(text),
        Some(_) => blank,
    }
}

/// True when the text shows a GitHub server error (HTTP 500, 502, 503 or 504) or a network
/// error from gh: such a read says nothing about the gate.
fn github_unreachable(text: &str) -> bool {
    const NETWORK: [&str; 6] = [
        "error connecting to",
        "dial tcp",
        "i/o timeout",
        "connection reset",
        "tls handshake timeout",
        "unexpected eof",
    ];
    let text = text.to_lowercase();
    // gh words a server error `HTTP 502` on a REST read and `non-200 OK status code: 502 Bad
    // Gateway` on a GraphQL read, which `gh pr list` and `gh pr view` make.
    let server = ["500", "502", "503", "504"].iter().any(|code| {
        [format!("http {code}"), format!("status code: {code}")]
            .iter()
            .any(|word| {
                text.match_indices(word.as_str())
                    .any(|(at, m)| !text[at + m.len()..].starts_with(|c: char| c.is_ascii_digit()))
            })
    });
    server || NETWORK.iter().any(|n| text.contains(n))
}

/// Runs `read`, one gh read of pull requests under `--wait`, again [`POLL`] later when gh
/// failed on a GitHub server or network error ([`github_unreachable`]), as a look of the wait does,
/// printing one line each time; the [`DEAD_LOOKS`]-th such failure in a row stands. Any other
/// failure (401, 403, 404, a parse error) stands at once.
fn read_again(
    mut read: impl FnMut() -> Result<String>,
    mut sleep: impl FnMut(Duration),
) -> Result<String> {
    let mut failed = 0;
    loop {
        match read() {
            Err(Error::Command {
                program,
                args,
                detail,
                ..
            }) if github_unreachable(&detail) && failed + 1 < DEAD_LOOKS => {
                failed += 1;
                println!(
                    "{program} {args}: no answer from read {failed} of {DEAD_LOOKS} in a row ({detail}); reading again in {} s",
                    POLL.as_secs()
                );
                sleep(POLL);
            }
            other => return other,
        }
    }
}

/// AGENTS.md: the install script alone waits for a running gate round to end. `round_runs` is
/// asked only in that mode.
fn waits_for_round(mode: Mode, round_runs: impl FnOnce() -> bool) -> Result<()> {
    if mode == Mode::InstallScript && round_runs() {
        return Err(Refusal::InstallScriptWaits.into());
    }
    Ok(())
}

/// Variables that would make the proof's cargo build somewhere else, or with other flags or
/// another compiler, than a plain cargo in the main checkout.
const PROOF_ENV_DROPPED: [&str; 6] = [
    "CARGO_TARGET_DIR",
    "CARGO_BUILD_TARGET_DIR",
    "RUSTFLAGS",
    "CARGO_ENCODED_RUSTFLAGS",
    "RUSTC_WRAPPER",
    "RUSTC",
];

/// The proof's cargo call in the main checkout, without the caller's redirects.
pub(crate) fn proof_command(main: &Utf8Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(CARGO);
    drop_redirects(&mut cmd);
    for var in PROOF_ENV_DROPPED {
        cmd.env_remove(var);
    }
    cmd.current_dir(main.as_std_path()).args(args);
    cmd
}

/// Reads gate-proof's verdict. Only its exit 0 with exactly one landable line for this H lets
/// the landing go on; its exit 1 with one line for this H is a refusal; in the hosted mode its
/// exit 3 with one pending line for this H is `Error::Pending`; anything else fails.
pub fn read_proof(mode: Mode, head: &str, code: Option<i32>, stdout: &str) -> Result<()> {
    let lines: Vec<&str> = stdout.lines().filter(|l| !l.trim().is_empty()).collect();
    let bad = || {
        Error::Failed(format!(
            "gate-proof gave exit {} and {} line(s), not one verdict for {head}",
            code.map_or_else(|| "signal".into(), |c| c.to_string()),
            lines.len()
        ))
    };
    let [line] = lines.as_slice() else {
        return Err(bad());
    };
    let (yes, no) = mode.verdicts();
    let refuse = |reason: &str| -> Error {
        let reason = one_sentence(reason);
        let head = head.to_owned();
        match mode {
            Mode::Gate => Refusal::NoGateProof { head, reason }.into(),
            Mode::DocsOnly => Refusal::NotDocsOnly { head, reason }.into(),
            Mode::InstallScript => Refusal::NotInstallScript { head, reason }.into(),
            Mode::Tooling => Refusal::NotTooling { head, reason }.into(),
            Mode::Hosted => Refusal::NotHosted { head, reason }.into(),
        }
    };
    match code {
        Some(0) => {
            let rest = line
                .strip_prefix(&format!("gate-proof: {yes} {head} "))
                .ok_or_else(bad)?;
            if mode == Mode::Hosted {
                if rest
                    .strip_prefix("run ")
                    .is_none_or(|url| url.trim().is_empty())
                {
                    return Err(bad());
                }
            } else if mode != Mode::Gate {
                let count = rest
                    .strip_suffix(" path(s)")
                    .and_then(|n| n.parse::<u64>().ok())
                    .ok_or_else(bad)?;
                if count == 0 {
                    return Err(refuse("no path differs from origin/main"));
                }
            }
            Ok(())
        }
        Some(1) => {
            let reason = line
                .strip_prefix(&format!("gate-proof: {no} {head}: "))
                .ok_or_else(bad)?;
            Err(refuse(reason))
        }
        Some(PROOF_PENDING) if mode == Mode::Hosted => {
            let state = line
                .strip_prefix(&format!("gate-proof: hosted-pending {head}: "))
                .ok_or_else(bad)?;
            Err(Error::Pending {
                head: head.to_owned(),
                state: one_sentence(state),
            })
        }
        _ => Err(bad()),
    }
}

/// A reason as a part of one refusal sentence.
fn one_sentence(reason: &str) -> String {
    reason.trim().trim_end_matches('.').replace(". ", "; ")
}

/// Pushes H to origin's branch unless origin already holds it, and says whether it pushed. A
/// remote branch with commits H does not hold refuses: the push is never forced.
fn push(git: &Git, branch: &str, head: &str) -> Result<bool> {
    let remote = remote_tip(git, branch)?;
    match remote.as_deref() {
        Some(r) if r == head => return Ok(false),
        None => {}
        Some(r) => {
            let known = git.test(&["cat-file", "-e", &format!("{r}^{{commit}}")])?;
            if !known || !git.is_ancestor(r, head)? {
                return Err(diverged(git, branch, r, head)?.into());
            }
        }
    }
    git.run(&[
        "push",
        "--porcelain",
        REMOTE,
        &format!("{head}:refs/heads/{branch}"),
    ])?;
    match remote_tip(git, branch)? {
        Some(r) if r == head => Ok(true),
        other => Err(Error::Failed(format!(
            "after the push origin's {branch} is {}, not {head}",
            other.as_deref().unwrap_or("absent")
        ))),
    }
}

/// The refusal for origin's branch at `remote` that `local` does not hold: how many commits each
/// side holds that the other lacks, or that origin's tip was never fetched here.
fn diverged(git: &Git, branch: &str, remote: &str, local: &str) -> Result<Refusal> {
    let known = git.test(&["cat-file", "-e", &format!("{remote}^{{commit}}")])?;
    let found = if known {
        let count = |range: String| -> Result<String> {
            let n: u64 = git
                .run(&["rev-list", "--count", &range])?
                .trim()
                .parse()
                .map_err(|_| Error::Parse {
                    what: format!("git rev-list --count {range}"),
                    detail: "not a number".into(),
                })?;
            Ok(match n {
                0 => "no commit".to_owned(),
                1 => "1 commit".to_owned(),
                n => format!("{n} commits"),
            })
        };
        let theirs = count(format!("{local}..{remote}"))?;
        let ours = count(format!("{remote}..{local}"))?;
        format!(
            "origin's {branch} holds {theirs} the lane's head {local} lacks, and the lane's head holds {ours} origin's {branch} lacks"
        )
    } else {
        format!(
            "origin's {branch} is at {remote}, a commit this repository has not fetched, so it holds commits the lane's head {local} lacks"
        )
    };
    Ok(Refusal::RemoteDiverged {
        branch: branch.to_owned(),
        local: local.to_owned(),
        found,
    })
}

/// The commit origin's branch points at, read from origin itself.
fn remote_tip(git: &Git, branch: &str) -> Result<Option<String>> {
    let full = format!("refs/heads/{branch}");
    let text = git.run(&["ls-remote", "--heads", REMOTE, &full])?;
    Ok(text.lines().find_map(|l| {
        let (id, name) = l.split_once('\t')?;
        (name == full).then(|| id.to_owned())
    }))
}

/// The number of the pull request that lands H: a merged or open one whose head is H, or a new
/// one. One closed for H refuses, and so does an open one that shows another head.
fn pull_request(gh: &Gh<'_>, branch: &str, head: &str, subject: &str, mode: Mode) -> Result<u64> {
    let ours = gh.ours(branch)?;
    let for_head = |state: &str| -> Vec<&Pr> {
        ours.iter()
            .filter(|p| p.head_ref_oid == head && p.state == state)
            .collect()
    };
    if let [pr] = for_head("MERGED").as_slice() {
        return Ok(pr.number);
    }
    match for_head("OPEN").as_slice() {
        [pr] => return Ok(pr.number),
        [] => {}
        several => {
            return Err(Refusal::PrSeveral {
                branch: branch.to_owned(),
                count: several.len(),
            }
            .into());
        }
    }
    if let Some(pr) = for_head("CLOSED").first() {
        return Err(Refusal::PrClosed { number: pr.number }.into());
    }
    if let Some(pr) = ours.iter().find(|p| p.state == "OPEN") {
        return Err(Refusal::PrHeadMoved {
            number: pr.number,
            shown: pr.head_ref_oid.clone(),
        }
        .into());
    }
    let body = match mode {
        Mode::Gate => format!("Lands {head}: its gate receipt was checked by lane land."),
        Mode::DocsOnly => {
            format!("Lands {head}: docs or rules only, with no gate round, checked by lane land.")
        }
        Mode::InstallScript => format!(
            "Lands {head}: the install script alone, with no gate round; lane land checked only that every changed path is the install script or its test file. Its own tests and a verifier's read are the lander's duty, named on the card."
        ),
        Mode::Tooling => format!(
            "Lands {head}: tooling, or tooling and docs, with no gate round; lane land checked only that every changed path is a tooling or docs path. Lint and the tool's own tests on this commit are the lander's duty, named on the card."
        ),
        Mode::Hosted => format!(
            "Lands {head}: the hosted gate's gate check on this exact commit, checked by lane land before the merge."
        ),
    };
    gh.run(&[
        "pr",
        "create",
        &format!("--base={DEFAULT_BRANCH}"),
        &format!("--head={branch}"),
        &format!("--title={subject}"),
        &format!("--body={body}"),
    ])?;
    let made: Vec<Pr> = gh
        .list(branch, "all")?
        .into_iter()
        .filter(|p| !p.is_cross_repository && p.head_ref_oid == head && p.state == "OPEN")
        .collect();
    match made.as_slice() {
        [pr] => Ok(pr.number),
        _ => Err(Error::Failed(format!(
            "gh pr create ran, but {} open pull request(s) from {branch} show head {head}",
            made.len()
        ))),
    }
}

fn check_open(pr: &Pr, head: &str) -> Result<()> {
    if pr.is_cross_repository || pr.base_ref_name != DEFAULT_BRANCH {
        return Err(Refusal::PrNotMain {
            number: pr.number,
            base: pr.base_ref_name.clone(),
        }
        .into());
    }
    if pr.head_ref_oid != head {
        return Err(Refusal::PrHeadMoved {
            number: pr.number,
            shown: pr.head_ref_oid.clone(),
        }
        .into());
    }
    Ok(())
}

/// Checks that the pull request merged H and that origin/main holds a merge commit M whose
/// second parent is H and, when this run merged it on a local proof, whose first parent is the
/// base it proved;
/// returns M. A merge left armed to land later is turned off, since it would land unproven.
fn verify(
    gh: &Gh<'_>,
    main_git: &Git,
    git: &Git,
    number: u64,
    head: &str,
    base: &str,
    proven: Option<&str>,
) -> Result<String> {
    let pr = gh.view(number)?;
    let merge = match (&pr.state[..], &pr.merge_commit) {
        ("MERGED", Some(m)) if pr.head_ref_oid == head => m.oid.clone(),
        _ => {
            let n = number.to_string();
            let auto = gh.run(&["pr", "view", &n, "--json=autoMergeRequest"])?;
            let armed: serde_json::Value =
                serde_json::from_str(&auto).map_err(|e| Error::Parse {
                    what: format!("gh pr view {n} --json=autoMergeRequest"),
                    detail: e.to_string(),
                })?;
            if !armed["autoMergeRequest"].is_null() {
                gh.run(&["pr", "merge", &n, "--disable-auto"])?;
                return Err(Error::Failed(format!(
                    "gh pr merge left pull request #{number} queued to auto-merge instead of merging it; lane turned auto-merge off, so nothing lands unproven"
                )));
            }
            return Err(Error::Failed(format!(
                "pull request #{number} reads {} with head {} after the merge, not MERGED with head {head}",
                pr.state, pr.head_ref_oid
            )));
        }
    };
    main_git.fetch(REMOTE)?;
    if !git.is_ancestor(head, base)? || !git.is_ancestor(&merge, base)? {
        return Err(Error::Failed(format!(
            "{base} does not hold {head} and the merge {merge} after pull request #{number}"
        )));
    }
    let second = git.run(&["rev-parse", "--verify", &format!("{merge}^2")])?;
    if second.trim() != head {
        return Err(Error::Failed(format!(
            "the merge {merge} of pull request #{number} has second parent {}, not {head}",
            second.trim()
        )));
    }
    if let Some(proven) = proven {
        let first = git.run(&["rev-parse", "--verify", &format!("{merge}^1")])?;
        if first.trim() != proven {
            return Err(Error::Failed(format!(
                "the merge {merge} of pull request #{number} sits on {}, not the proven base {proven}; main moved during the merge, so this landing has no gate on its base",
                first.trim()
            )));
        }
    }
    Ok(merge)
}

/// What the pull requests of the lane's branch say about a pushed head the lane is ahead of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BranchPrs {
    /// An open one exists, so the pushed head's run may still be what lands.
    Open,
    /// None is open, and this closed one shows the pushed head.
    ClosedFor(u64),
    /// Neither.
    None,
}

/// gh in the lane on origin's repository; never a prompt and never an update check.
struct Gh<'a> {
    dir: &'a Utf8Path,
    repo: &'a str,
    /// Under `--wait`, the clock whose pauses space the reads of pull requests that
    /// [`read_again`] takes again; `None` reads once.
    again: Option<&'a WaitClock>,
}

impl Gh<'_> {
    fn run(&self, args: &[&str]) -> Result<String> {
        let repo = format!("--repo={}", self.repo);
        let mut all = args.to_vec();
        all.push(&repo);
        let args = &all[..];
        let mut cmd = Command::new(GH);
        drop_redirects(&mut cmd);
        let out = cmd
            .current_dir(self.dir.as_std_path())
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .env("GH_SPINNER_DISABLED", "1")
            .env("NO_COLOR", "1")
            .args(args)
            .output()
            .map_err(|source| Error::Spawn {
                program: GH.into(),
                source,
            })?;
        if !out.status.success() {
            return Err(failure(GH, self.dir, args, &out));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// A read of pull requests: under `--wait` taken again as [`read_again`] says.
    fn read(&self, args: &[&str]) -> Result<String> {
        match self.again {
            Some(clock) => read_again(|| self.run(args), |step| clock.pause(step)),
            None => self.run(args),
        }
    }

    /// What pull requests from `branch` in this repository say about the pushed head `head`:
    /// any open one, whatever head GitHub shows on it yet, comes first.
    fn branch_prs(&self, branch: &str, head: &str) -> Result<BranchPrs> {
        let ours = self.ours(branch)?;
        if ours.iter().any(|p| p.state == "OPEN") {
            return Ok(BranchPrs::Open);
        }
        Ok(ours
            .iter()
            .find(|p| p.state == "CLOSED" && p.head_ref_oid == head)
            .map_or(BranchPrs::None, |p| BranchPrs::ClosedFor(p.number)))
    }

    /// The pull requests from `branch` in this repository into main. An open one into another
    /// base refuses: lane land lands only into main, and a push would move that one's head too.
    /// A merged or closed one into another base is not main's and is left out.
    fn ours(&self, branch: &str) -> Result<Vec<Pr>> {
        let ours: Vec<Pr> = self
            .list(branch, "all")?
            .into_iter()
            .filter(|p| !p.is_cross_repository)
            .collect();
        if let Some(p) = ours
            .iter()
            .find(|p| p.state == "OPEN" && p.base_ref_name != DEFAULT_BRANCH)
        {
            return Err(Refusal::PrNotMain {
                number: p.number,
                base: p.base_ref_name.clone(),
            }
            .into());
        }
        Ok(ours
            .into_iter()
            .filter(|p| p.base_ref_name == DEFAULT_BRANCH)
            .collect())
    }

    fn list(&self, branch: &str, state: &str) -> Result<Vec<Pr>> {
        let args = [
            "pr",
            "list",
            &format!("--head={branch}"),
            &format!("--state={state}"),
            "--limit=200",
            &format!("--json={PR_FIELDS}"),
        ];
        let text = self.read(&args)?;
        serde_json::from_str(&text).map_err(|e| Error::Parse {
            what: "gh pr list".into(),
            detail: e.to_string(),
        })
    }

    /// GitHub's word on whether pull request `number` merges into its base: `MERGEABLE`,
    /// [`CONFLICTING`], or `UNKNOWN` while it still computes.
    fn mergeable(&self, number: u64) -> Result<String> {
        #[derive(Deserialize)]
        struct Mergeable {
            mergeable: String,
        }
        let n = number.to_string();
        let text = self.read(&["pr", "view", &n, "--json=mergeable"])?;
        serde_json::from_str::<Mergeable>(&text)
            .map(|m| m.mergeable)
            .map_err(|e| Error::Parse {
                what: format!("gh pr view {n} --json=mergeable"),
                detail: e.to_string(),
            })
    }

    /// The attempt and jobs of the hosted gate's run `run`, read once: a failed read is never read
    /// again.
    fn jobs(&self, run: &str) -> Result<RunJobs> {
        let text = self.run(&["run", "view", run, "--json=attempt,jobs"])?;
        serde_json::from_str(&text).map_err(|e| Error::Parse {
            what: format!("gh run view {run} --json=attempt,jobs"),
            detail: e.to_string(),
        })
    }

    /// The pull request runs of the hosted gate for `head`, read once.
    fn runs(&self, head: &str) -> Result<Vec<Run>> {
        let text = self.run(&[
            "run",
            "list",
            &format!("--workflow={HOSTED_WORKFLOW}"),
            "--event=pull_request",
            &format!("--commit={head}"),
            "--limit=100",
            "--json=databaseId,status,headSha,headBranch,event",
        ])?;
        serde_json::from_str(&text).map_err(|e| Error::Parse {
            what: "gh run list".into(),
            detail: e.to_string(),
        })
    }

    fn view(&self, number: u64) -> Result<Pr> {
        let n = number.to_string();
        let text = self.read(&["pr", "view", &n, &format!("--json={PR_FIELDS}")])?;
        serde_json::from_str(&text).map_err(|e| Error::Parse {
            what: format!("gh pr view {n}"),
            detail: e.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EXIT_PENDING, EXIT_REFUSED};

    const H: &str = "1111111111111111111111111111111111111111";

    fn landable(mode: Mode, code: i32, out: &str) -> Result<()> {
        read_proof(mode, H, Some(code), out)
    }

    #[test]
    fn only_the_install_script_waits_for_a_running_round() {
        assert!(matches!(
            waits_for_round(Mode::InstallScript, || true),
            Err(Error::Refused(Refusal::InstallScriptWaits))
        ));
        assert!(waits_for_round(Mode::InstallScript, || false).is_ok());
        for mode in [Mode::Gate, Mode::DocsOnly, Mode::Tooling, Mode::Hosted] {
            assert!(
                waits_for_round(mode, || panic!("{mode:?} asks no round")).is_ok(),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn the_proof_builds_without_the_callers_target_flags_or_compiler() {
        let cmd = proof_command(Utf8Path::new("/m"), &["run"]);
        let removed: Vec<String> = cmd
            .get_envs()
            .filter(|(_, v)| v.is_none())
            .map(|(k, _)| k.to_string_lossy().into_owned())
            .collect();
        for var in [
            "CARGO_TARGET_DIR",
            "CARGO_BUILD_TARGET_DIR",
            "RUSTFLAGS",
            "CARGO_ENCODED_RUSTFLAGS",
            "RUSTC_WRAPPER",
            "RUSTC",
        ] {
            assert!(removed.iter().any(|r| r == var), "{var}: {removed:?}");
        }
    }

    #[test]
    fn origin_urls_name_host_owner_and_repository() {
        for (url, want) in [
            ("https://github.com/o/r.git", Some("github.com/o/r")),
            ("https://github.com/o/r", Some("github.com/o/r")),
            ("https://x@github.com/o/r.git/", Some("github.com/o/r")),
            ("git@github.com:o/r.git", Some("github.com/o/r")),
            ("ssh://git@github.com/o/r.git", Some("github.com/o/r")),
            ("/tmp/origin.git", None),
            ("https://github.com/o", None),
            ("https://github.com/o/r/x", None),
            ("https://github.com/-o/r", None),
            ("https://github.com/o/r b", None),
        ] {
            assert_eq!(github_repo(url).as_deref(), want, "{url}");
        }
    }

    #[test]
    fn only_one_landable_line_for_this_commit_lets_it_land() {
        let ok = format!("gate-proof: landable {H} receipt /r base /b\n");
        assert!(landable(Mode::Gate, 0, &ok).is_ok());
        let docs = format!("gate-proof: docs-only {H} 3 path(s)\n");
        assert!(landable(Mode::DocsOnly, 0, &docs).is_ok());
        let script = format!("gate-proof: install-script {H} 2 path(s)\n");
        assert!(landable(Mode::InstallScript, 0, &script).is_ok());
        let tooling = format!("gate-proof: tooling {H} 4 path(s)\n");
        assert!(landable(Mode::Tooling, 0, &tooling).is_ok());
        for (mode, code, out) in [
            (Mode::Gate, 0, String::new()),
            (Mode::Gate, 0, format!("{ok}{ok}")),
            (Mode::Gate, 0, ok.replace(H, &"2".repeat(40))),
            (Mode::Gate, 0, docs.clone()),
            (Mode::DocsOnly, 0, ok.clone()),
            (Mode::DocsOnly, 0, script.clone()),
            (Mode::InstallScript, 0, docs.clone()),
            (Mode::InstallScript, 0, tooling.clone()),
            (Mode::Tooling, 0, script.clone()),
            (Mode::Tooling, 0, docs.clone()),
            (Mode::Gate, 0, tooling.clone()),
            (Mode::Tooling, 0, format!("{tooling}{tooling}")),
            (Mode::InstallScript, 2, script.clone()),
            (Mode::Gate, 2, ok.clone()),
            (Mode::Gate, 1, ok.clone()),
            (
                Mode::DocsOnly,
                0,
                format!("gate-proof: docs-only {H} many path(s)"),
            ),
            (
                Mode::Tooling,
                0,
                format!("gate-proof: tooling {H} many path(s)"),
            ),
        ] {
            let got = landable(mode, code, &out);
            assert!(
                matches!(got, Err(Error::Failed(_))),
                "{mode:?} {code} {out:?}: {got:?}"
            );
        }
    }

    #[test]
    fn a_verdict_against_the_commit_is_a_refusal_in_one_sentence() {
        let got = landable(
            Mode::Gate,
            1,
            &format!("gate-proof: missing {H}: no receipt. Run it."),
        );
        let Err(Error::Refused(r)) = got else {
            panic!("{got:?}")
        };
        assert_eq!(r.kind(), "NoGateProof");
        let text = r.to_string();
        assert!(text.contains("no receipt; Run it"), "{text}");
        assert_eq!(text.matches(". ").count(), 0, "{text}");

        let got = landable(
            Mode::DocsOnly,
            0,
            &format!("gate-proof: docs-only {H} 0 path(s)"),
        );
        assert!(
            matches!(got, Err(Error::Refused(Refusal::NotDocsOnly { .. }))),
            "{got:?}"
        );
        let got = landable(
            Mode::DocsOnly,
            1,
            &format!("gate-proof: not-docs-only {H}: src/a.rs: not a docs or rules path"),
        );
        assert!(
            matches!(got, Err(Error::Refused(Refusal::NotDocsOnly { .. }))),
            "{got:?}"
        );

        for (mode, no, kind) in [
            (
                Mode::InstallScript,
                "not-install-script",
                "NotInstallScript",
            ),
            (Mode::Tooling, "not-tooling", "NotTooling"),
        ] {
            let got = landable(
                mode,
                1,
                &format!("gate-proof: {no} {H}: src/a.rs: app code. Land it with a round."),
            );
            let Err(Error::Refused(r)) = got else {
                panic!("{mode:?}: {got:?}")
            };
            assert_eq!(r.kind(), kind);
            let text = r.to_string();
            assert!(
                text.contains("src/a.rs: app code; Land it with a round"),
                "{text}"
            );
            assert_eq!(text.matches(". ").count(), 0, "{text}");
            let (yes, _) = mode.verdicts();
            let got = landable(mode, 0, &format!("gate-proof: {yes} {H} 0 path(s)"));
            assert!(
                matches!(got, Err(Error::Refused(ref r)) if r.kind() == kind),
                "{mode:?}: {got:?}"
            );
        }
    }

    #[test]
    fn the_hosted_proof_lands_only_on_its_line_and_is_pending_only_on_exit_3() {
        let url = "https://github.com/o/r/actions/runs/7";
        assert!(
            landable(
                Mode::Hosted,
                0,
                &format!("gate-proof: hosted {H} run {url}\n")
            )
            .is_ok()
        );
        for (code, out) in [
            (0, format!("gate-proof: hosted {H} run ")),
            (0, format!("gate-proof: hosted {H} 3 path(s)")),
            (0, format!("gate-proof: landable {H} receipt /r base /b")),
            (
                0,
                format!("gate-proof: hosted {} run {url}", "2".repeat(40)),
            ),
            (3, format!("gate-proof: hosted {H} run {url}")),
            (
                2,
                format!("gate-proof: hosted-pending {H}: the gate check is queued"),
            ),
        ] {
            let got = landable(Mode::Hosted, code, &out);
            assert!(
                matches!(got, Err(Error::Failed(_))),
                "{code} {out:?}: {got:?}"
            );
        }
        let got = landable(
            Mode::Hosted,
            1,
            &format!(
                "gate-proof: not-hosted {H}: the gate check concluded failure; failed jobs: lint; run {url}"
            ),
        );
        let Err(Error::Refused(r)) = got else {
            panic!("{got:?}")
        };
        assert_eq!(r.kind(), "NotHosted");
        assert!(
            r.to_string()
                .contains(&format!("failed jobs: lint; run {url}")),
            "{r}"
        );
        let got = landable(
            Mode::Hosted,
            3,
            &format!("gate-proof: hosted-pending {H}: the gate check is in_progress; run {url}"),
        );
        let Err(e @ Error::Pending { .. }) = got else {
            panic!("{got:?}")
        };
        assert_eq!(e.exit_code(), crate::EXIT_PENDING);
        assert!(
            e.to_string().contains("the gate check is in_progress"),
            "{e}"
        );
        // Exit 3 is a pending verdict only in the hosted mode.
        let got = landable(Mode::Gate, 3, &format!("gate-proof: hosted-pending {H}: x"));
        assert!(matches!(got, Err(Error::Failed(_))), "{got:?}");
    }

    fn pending(state: &str) -> Result<()> {
        Err(Error::Pending {
            head: H.into(),
            state: state.into(),
        })
    }

    #[test]
    fn without_a_wait_a_pending_hosted_proof_ends_the_landing_at_once() {
        let mut asked = 0;
        let got = await_hosted(
            H,
            None,
            || {
                asked += 1;
                pending("queued")
            },
            |_| None,
            |_| panic!("no sleep without --wait"),
            || Duration::ZERO,
        );
        assert!(
            matches!(got, Err(Error::Pending { ref state, .. }) if state == "queued"),
            "{got:?}"
        );
        assert_eq!(asked, 1);
    }

    #[test]
    fn a_wait_asks_every_30_s_until_a_verdict() {
        let slept = std::cell::Cell::new(Duration::ZERO);
        let mut answers = vec![Ok(()), pending("in_progress"), pending("queued")];
        let got = await_hosted(
            H,
            Some(Duration::from_secs(600)),
            || answers.pop().expect("asked too often"),
            |_| None,
            |d| slept.set(slept.get() + d),
            || slept.get(),
        );
        assert!(got.is_ok(), "{got:?}");
        assert!(answers.is_empty());
        assert_eq!(slept.get(), Duration::from_secs(60));

        let mut refusals = vec![
            Err(Refusal::NotHosted {
                head: H.into(),
                reason: "failed".into(),
            }
            .into()),
            pending("queued"),
        ];
        let got = await_hosted(
            H,
            Some(Duration::from_secs(600)),
            || refusals.pop().expect("asked too often"),
            |_| None,
            |d| slept.set(slept.get() + d),
            || slept.get(),
        );
        assert!(
            matches!(got, Err(Error::Refused(Refusal::NotHosted { .. }))),
            "{got:?}"
        );
    }

    #[test]
    fn a_second_wait_of_one_run_gets_only_what_the_first_left() {
        // One clock for both waits, as one landing gives every wait it makes.
        let slept = std::cell::Cell::new(Duration::ZERO);
        let limit = Some(Duration::from_secs(600));
        let mut first = vec![Err(Refusal::NotHosted {
            head: H.into(),
            reason: "failed".into(),
        }
        .into())];
        first.extend((0..10).map(|_| pending("in_progress")));
        let got = await_hosted(
            H,
            limit,
            || first.pop().expect("asked too often"),
            |_| None,
            |d| slept.set(slept.get() + d),
            || slept.get(),
        );
        assert!(matches!(got, Err(Error::Refused(_))), "{got:?}");
        assert_eq!(slept.get(), Duration::from_secs(300));
        let mut asked = 0;
        let got = await_hosted(
            H,
            limit,
            || {
                asked += 1;
                pending("queued")
            },
            |_| None,
            |d| slept.set(slept.get() + d),
            || slept.get(),
        );
        assert!(matches!(got, Err(Error::WaitedOut { .. })), "{got:?}");
        assert_eq!(asked, 11);
        assert!(slept.get() <= Duration::from_secs(600), "{:?}", slept.get());
    }

    #[test]
    fn under_the_test_step_the_budget_counts_steps_not_real_time() {
        // A step that sleeps no time still spends 30 s of the budget, so a never-ending pending
        // ends after the budget's steps: the first look, then one look after each step.
        for steps in [1u32, 4, 240] {
            let clock = WaitClock::new(Some(Duration::ZERO));
            let mut asked = 0;
            let got = await_hosted(
                H,
                Some(POLL * steps),
                || {
                    asked += 1;
                    pending("in_progress")
                },
                |_| None,
                |step| clock.sleep(step),
                || clock.waited(),
            );
            assert!(
                matches!(got, Err(Error::WaitedOut { .. })),
                "{steps}: {got:?}"
            );
            assert_eq!(asked, steps + 1, "{steps}");
            assert_eq!(clock.waited(), POLL * steps, "{steps}");
        }
    }

    #[test]
    fn the_wait_clock_starts_at_the_first_wait_of_the_run() {
        let clock = OnceCell::new();
        let start = Instant::now();
        // Reads before the first wait spend nothing: the first look starts the clock.
        let later = start + Duration::from_secs(400);
        assert_eq!(waited(&clock, later), Duration::ZERO);
        assert_eq!(
            waited(&clock, later + Duration::from_secs(90)),
            Duration::from_secs(90)
        );
    }

    #[test]
    fn the_wait_words_name_what_is_left_and_what_was_waited() {
        for (left, want) in [
            (0, "one look now, as this run's --wait budget is spent"),
            (1, "one look every 30 s, at most 1 min"),
            (60, "one look every 30 s, at most 1 min"),
            (61, "one look every 30 s, at most 2 min"),
        ] {
            let line = wait_line(H, Duration::from_secs(left));
            assert!(line.ends_with(want), "{left}: {line}");
        }
        for (waited, limit, want) in [
            (
                0,
                600,
                "still after 0 s of waiting in this run, of the 10 min --wait allows: q",
            ),
            (
                45,
                60,
                "still after 45 s of waiting in this run, of the 1 min --wait allows: q",
            ),
            (
                330,
                600,
                "still after 5 min of waiting in this run, of the 10 min --wait allows: q",
            ),
        ] {
            let got = out_of_wait(
                Duration::from_secs(waited),
                Duration::from_secs(limit),
                "q",
                None,
            );
            assert_eq!(got, want, "{waited} {limit}");
        }
    }

    fn dead() -> Result<()> {
        Err(Error::NoVerdict(format!(
            "gate-proof gave exit signal and 0 line(s), not one verdict for {H}"
        )))
    }

    #[test]
    fn a_wait_looks_again_after_a_look_with_no_verdict_and_gives_up_after_three_in_a_row() {
        let green = || -> Result<()> { Ok(()) };
        let refused = || -> Result<()> {
            Err(Refusal::NotHosted {
                head: H.into(),
                reason: "failed".into(),
            }
            .into())
        };
        // Each case: the looks' answers in order, what the wait ends with, and how many 30 s
        // sleeps it took.
        type Answer = fn() -> Result<()>;
        let cases: [(&str, Vec<Answer>, &str, u32); 6] = [
            ("dead then green lands", vec![dead, green], "ok", 1),
            (
                "three dead in a row fail",
                vec![dead, dead, dead],
                "no verdict",
                2,
            ),
            (
                "a pending look resets the count",
                vec![dead, dead, || pending("queued"), dead, dead, green],
                "ok",
                5,
            ),
            (
                "a refusal after a dead look stands",
                vec![dead, refused],
                "refused",
                1,
            ),
            ("a verdict is never overridden", vec![green, dead], "ok", 0),
            (
                "dead, dead, refused",
                vec![dead, dead, refused],
                "refused",
                2,
            ),
        ];
        for (name, answers, want, sleeps) in cases {
            let slept = std::cell::Cell::new(Duration::ZERO);
            let mut next = answers.into_iter();
            let got = await_hosted(
                H,
                Some(Duration::from_secs(600)),
                || next.next().expect("asked too often")(),
                |_| None,
                |d| slept.set(slept.get() + d),
                || slept.get(),
            );
            let end = match &got {
                Ok(()) => "ok",
                Err(Error::NoVerdict(_)) => "no verdict",
                Err(Error::Refused(_)) => "refused",
                Err(_) => "other",
            };
            assert_eq!(end, want, "{name}: {got:?}");
            assert_eq!(slept.get(), POLL * sleeps, "{name}");
        }
    }

    #[test]
    fn a_look_with_no_verdict_ends_the_landing_without_a_wait_or_once_the_budget_is_spent() {
        let mut asked = 0;
        let got = await_hosted(
            H,
            None,
            || {
                asked += 1;
                dead()
            },
            |_| None,
            |_| panic!("no sleep without --wait"),
            || Duration::ZERO,
        );
        assert!(matches!(got, Err(Error::NoVerdict(_))), "{got:?}");
        assert_eq!(asked, 1);
        let got = await_hosted(
            H,
            Some(Duration::from_secs(60)),
            dead,
            |_| None,
            |_| panic!("no sleep past the budget"),
            || Duration::from_secs(45),
        );
        assert!(matches!(got, Err(Error::NoVerdict(_))), "{got:?}");
    }

    /// The exact line of the look that ended a wait on pull request 425.
    fn bad_gateway() -> Result<()> {
        Err(Error::NoVerdict(format!(
            "gate-proof gave exit 1 and 0 line(s), not one verdict for {H}; cargo -C /m run --locked --quiet --package xtask -- gate-proof --hosted o/r {H} failed (exit 1): Error: gate-proof: gh api repos/o/r/commits/{H}/check-runs?per_page=100 failed: gh: Server Error (HTTP 502)"
        )))
    }

    const NO_RUN_STATE: &str =
        "no .github/workflows/hosted-gate.yml pull request run for this commit yet";

    fn lane_hint() -> Hint<'static> {
        Hint {
            number: 458,
            name: "orch5",
            lane: Utf8Path::new("/l/wt-x"),
        }
    }

    #[test]
    fn a_wait_prints_one_hint_after_ten_minutes_of_looks_with_no_run() {
        let conflict = "pull request #458 conflicts with main, and GitHub makes no run for a pull request that conflicts with its base: merge main into the lane with lane sync --as orch5 --lane /l/wt-x, then run lane land --hosted --push-head";
        let lost = "GitHub may have lost the event: close and reopen pull request #458, or push a new head, so that it makes one";
        // Each case: the pending states of the looks in order ("none" has no run, "queued" names
        // a run), what the one read of mergeable gives, and the words of the one line printed,
        // if any.
        let none = |n: usize| vec!["none"; n];
        type Case<'a> = (&'a str, Vec<&'a str>, Result<&'a str>, Option<&'a str>);
        let cases: [Case; 7] = [
            ("19 looks", none(19), Ok(CONFLICTING), None),
            (
                "20 looks, conflicting",
                none(20),
                Ok(CONFLICTING),
                Some(conflict),
            ),
            ("40 looks, mergeable", none(40), Ok("MERGEABLE"), Some(lost)),
            ("20 looks, unknown", none(20), Ok("UNKNOWN"), Some(lost)),
            (
                "the read fails",
                none(25),
                Err(Error::Failed("gh: Server Error (HTTP 502)".into())),
                None,
            ),
            (
                "a run between resets the count",
                [none(10), vec!["queued"], none(19)].concat(),
                Ok(CONFLICTING),
                None,
            ),
            (
                "a run that goes away counts anew",
                [none(10), vec!["queued"], none(20)].concat(),
                Ok(CONFLICTING),
                Some(conflict),
            ),
        ];
        for (name, looks, answer, want) in cases {
            let hint = lane_hint();
            let mut watch = NoRun::default();
            let reads = Cell::new(0);
            let mut lines = Vec::new();
            for state in looks {
                let state = if state == "none" { NO_RUN_STATE } else { state };
                let read = || {
                    reads.set(reads.get() + 1);
                    match &answer {
                        Ok(m) => Ok((*m).to_owned()),
                        Err(e) => Err(Error::Failed(e.to_string())),
                    }
                };
                if let Some(m) = watch.look(state, read) {
                    lines.push(hint.line(H, &m));
                }
            }
            let reached = want.is_some() || answer.is_err();
            assert_eq!(reads.get(), u32::from(reached), "{name}: one read at most");
            match want {
                None => assert!(lines.is_empty(), "{name}: {lines:?}"),
                Some(words) => {
                    assert_eq!(lines.len(), 1, "{name}: {lines:?}");
                    assert!(lines[0].contains(words), "{name}: {}", lines[0]);
                    assert!(
                        lines[0].starts_with("hosted gate: ")
                            && lines[0].contains(&format!("{H} after 10 min"))
                            && lines[0].ends_with("; this wait goes on"),
                        "{name}: {}",
                        lines[0]
                    );
                }
            }
        }
    }

    #[test]
    fn without_a_wait_a_pending_proof_with_no_run_names_a_conflict_only() {
        // Each case: the pending state, what the read of mergeable gives, and whether the state
        // gains the conflict's way out.
        let cases: [(&str, &str, Result<&str>, bool); 5] = [
            ("conflicting", NO_RUN_STATE, Ok(CONFLICTING), true),
            ("mergeable", NO_RUN_STATE, Ok("MERGEABLE"), false),
            ("unknown", NO_RUN_STATE, Ok("UNKNOWN"), false),
            (
                "the read fails",
                NO_RUN_STATE,
                Err(Error::Failed("x".into())),
                false,
            ),
            (
                "a run exists",
                "the gate check is queued",
                Ok(CONFLICTING),
                false,
            ),
        ];
        for (name, state, answer, gains) in cases {
            let reads = Cell::new(0);
            let got = lane_hint().on_pending(
                Error::Pending {
                    head: H.into(),
                    state: state.into(),
                },
                || {
                    reads.set(reads.get() + 1);
                    match &answer {
                        Ok(m) => Ok((*m).to_owned()),
                        Err(e) => Err(Error::Failed(e.to_string())),
                    }
                },
            );
            let Error::Pending { state: got, .. } = got else {
                panic!("{name}: {got:?}");
            };
            let want = if gains {
                format!("{state}; {}", lane_hint().conflicts())
            } else {
                state.to_owned()
            };
            assert_eq!(got, want, "{name}");
            assert_eq!(reads.get(), u32::from(state == NO_RUN_STATE), "{name}");
        }
        let other = lane_hint().on_pending(Error::Failed("x".into()), || panic!("no read"));
        assert!(matches!(other, Error::Failed(_)), "{other:?}");
    }

    fn gh_failed(detail: &str) -> Error {
        Error::Command {
            program: "gh".into(),
            args: "-C /l pr list --head=b".into(),
            code: "1".into(),
            detail: detail.into(),
        }
    }

    #[test]
    fn under_a_wait_a_pull_request_read_is_taken_again_after_a_server_or_network_error() {
        let bad = "non-200 OK status code: 502 Bad Gateway body: \"\"";
        let reset = "read: connection reset by peer";
        let missing = "HTTP 404: Not Found (https://api.github.com/graphql)";
        // Each case: gh's failures in order before a good read, what the read ends with, and how
        // many 30 s sleeps it took.
        let cases: [(&str, Vec<&str>, &str, u32); 6] = [
            ("at once", vec![], "ok", 0),
            ("one 502", vec![bad], "ok", 1),
            ("two in a row", vec![bad, reset], "ok", 2),
            ("three in a row", vec![bad, bad, bad], "failed", 2),
            ("a 404 stands", vec![missing], "failed", 0),
            ("a 404 after a 502", vec![bad, missing], "failed", 1),
        ];
        for (name, failures, want, sleeps) in cases {
            let slept = Cell::new(Duration::ZERO);
            let mut next = failures.into_iter();
            let got = read_again(
                || match next.next() {
                    Some(detail) => Err(gh_failed(detail)),
                    None => Ok("[]".to_owned()),
                },
                |d| slept.set(slept.get() + d),
            );
            let end = match &got {
                Ok(_) => "ok",
                Err(Error::Command { .. }) => "failed",
                Err(_) => "other",
            };
            assert_eq!(end, want, "{name}: {got:?}");
            assert_eq!(slept.get(), POLL * sleeps, "{name}");
        }
        let parse = read_again(
            || {
                Err(Error::Parse {
                    what: "gh pr list".into(),
                    detail: "eof".into(),
                })
            },
            |_| panic!("no sleep"),
        );
        assert!(matches!(parse, Err(Error::Parse { .. })), "{parse:?}");
    }

    #[test]
    fn a_github_server_or_network_error_is_no_verdict_and_any_other_failure_stands() {
        let line_502 = bad_gateway().unwrap_err().to_string();
        let gh = |tail: &str| format!("gate-proof: gh api repos/o/r/pulls failed: {tail}");
        for (name, text, want) in [
            ("the 502 of pull request 425", line_502, true),
            ("500", gh("gh: Internal Server Error (HTTP 500)"), true),
            ("503", gh("gh: Service Unavailable (HTTP 503)"), true),
            ("504", gh("gh: Gateway Timeout (HTTP 504)"), true),
            (
                "no connection",
                gh("error connecting to api.github.com"),
                true,
            ),
            (
                "dial",
                gh(
                    "Get \"https://api.github.com/x\": dial tcp: lookup api.github.com: no such host",
                ),
                true,
            ),
            (
                "timeout",
                gh("read tcp 10.0.0.2:5->1.2.3.4:443: i/o timeout"),
                true,
            ),
            ("reset", gh("read: connection reset by peer"), true),
            (
                "tls",
                gh("Post \"https://api.github.com/graphql\": net/http: TLS handshake timeout"),
                true,
            ),
            (
                "eof",
                gh("Get \"https://api.github.com/x\": unexpected EOF"),
                true,
            ),
            (
                "a GraphQL 502",
                "non-200 OK status code: 502 Bad Gateway body: \"\"".into(),
                true,
            ),
            (
                "a GraphQL 401",
                "non-200 OK status code: 401 Unauthorized body: \"\"".into(),
                false,
            ),
            ("404", gh("gh: Not Found (HTTP 404)"), false),
            ("401", gh("gh: Bad credentials (HTTP 401)"), false),
            (
                "403",
                gh("gh: Resource not accessible by integration (HTTP 403)"),
                false,
            ),
            ("422", gh("gh: Validation Failed (HTTP 422)"), false),
            ("5021 is no 502", gh("gh: odd (HTTP 5021)"), false),
            (
                "a git failure",
                "gate-proof: git diff a..b failed: bad revision".into(),
                false,
            ),
            ("nothing", String::new(), false),
        ] {
            assert_eq!(github_unreachable(&text), want, "{name}: {text}");
        }
    }

    #[test]
    fn a_look_has_no_verdict_by_a_signal_a_blank_exit_or_a_blank_exit_1_that_github_failed() {
        let server = "failed: gh: Server Error (HTTP 502)";
        let missing = "failed: gh: Not Found (HTTP 404)";
        for (code, blank, text, want) in [
            (None, false, missing, true),
            (None, true, missing, true),
            (Some(0), true, missing, true),
            (Some(101), true, missing, true),
            (Some(1), true, server, true),
            (Some(1), true, missing, false),
            (Some(1), false, server, false),
            (Some(0), false, server, false),
            (Some(3), false, server, false),
        ] {
            assert_eq!(
                no_verdict(code, blank, text),
                want,
                "{code:?} blank {blank}: {text}"
            );
        }
    }

    #[test]
    fn a_wait_lands_on_a_green_look_after_a_502_and_ends_after_three_502s_in_a_row() {
        let green = || -> Result<()> { Ok(()) };
        type Answer = fn() -> Result<()>;
        for (name, answers, sleeps) in [
            ("502 then green", vec![bad_gateway as Answer, green], 1),
            ("three 502s", vec![bad_gateway, bad_gateway, bad_gateway], 2),
        ] {
            let slept = std::cell::Cell::new(Duration::ZERO);
            let mut next = answers.into_iter();
            let got = await_hosted(
                H,
                Some(Duration::from_secs(600)),
                || next.next().expect("asked too often")(),
                |_| None,
                |d| slept.set(slept.get() + d),
                || slept.get(),
            );
            assert_eq!(slept.get(), POLL * sleeps, "{name}");
            match name {
                "502 then green" => assert!(got.is_ok(), "{name}: {got:?}"),
                _ => {
                    let Err(Error::NoVerdict(why)) = got else {
                        panic!("{name}: {got:?}")
                    };
                    assert!(
                        why.starts_with(
                            "hosted gate: no verdict from 3 looks in a row, so the wait ends; the last error: gate-proof gave exit 1"
                        ) && why.ends_with("gh: Server Error (HTTP 502)"),
                        "{name}: {why}"
                    );
                }
            }
        }
    }

    fn moved() -> Result<&'static str> {
        Err(Refusal::PrHeadMoved {
            number: 437,
            shown: "e".repeat(40),
        }
        .into())
    }

    #[test]
    fn only_after_its_own_push_a_run_looks_again_for_the_pull_requests_head() {
        // (case, pushed by this run, looks that show another head before the right one, the looks
        // taken, lands)
        let cases = [
            ("no push: refuses at once", false, 1, 1, false),
            ("no push: the right head lands", false, 0, 1, true),
            ("pushed: shown after one sleep", true, 1, 2, true),
            (
                "pushed: shown on the last look",
                true,
                HEAD_LOOKS,
                HEAD_LOOKS + 1,
                true,
            ),
            ("pushed: never shown", true, 99, HEAD_LOOKS + 1, false),
        ];
        for (case, pushed, stale, want_looks, lands) in cases {
            let looks = Cell::new(0);
            let slept = Cell::new(Duration::ZERO);
            let got = await_head(
                pushed,
                || {
                    looks.set(looks.get() + 1);
                    if looks.get() <= stale {
                        moved()
                    } else {
                        Ok("pr")
                    }
                },
                |step| slept.set(slept.get() + step),
            );
            assert_eq!(looks.get(), want_looks, "{case}");
            assert_eq!(slept.get(), POLL * (want_looks - 1), "{case}");
            if lands {
                assert_eq!(got.expect(case), "pr", "{case}");
            } else {
                assert!(
                    matches!(
                        got,
                        Err(Error::Refused(Refusal::PrHeadMoved { number: 437, .. }))
                    ),
                    "{case}"
                );
            }
        }
        // About two minutes of looking, never more.
        assert_eq!(POLL * HEAD_LOOKS, Duration::from_secs(120));
    }

    #[test]
    fn a_look_for_the_head_ends_at_once_on_any_other_refusal() {
        // (case, the refusal, its name)
        let cases = [
            ("closed", Refusal::PrClosed { number: 1 }, "PrClosed"),
            (
                "another base",
                Refusal::PrNotMain {
                    number: 1,
                    base: "dev".to_owned(),
                },
                "PrNotMain",
            ),
            (
                "several",
                Refusal::PrSeveral {
                    branch: "b".to_owned(),
                    count: 2,
                },
                "PrSeveral",
            ),
        ];
        for (case, refusal, name) in cases {
            let looks = Cell::new(0);
            let got: Result<()> = await_head(
                true,
                || {
                    looks.set(looks.get() + 1);
                    Err(refusal.clone().into())
                },
                |_| panic!("{case}: no sleep for another refusal"),
            );
            match got {
                Err(Error::Refused(r)) => assert_eq!(r.kind(), name, "{case}"),
                other => panic!("{case}: {other:?}"),
            }
            assert_eq!(looks.get(), 1, "{case}");
        }
    }

    #[test]
    fn a_pull_request_into_another_base_or_repository_refuses_as_that_before_its_head() {
        let base = Pr {
            number: 7,
            state: "OPEN".to_owned(),
            head_ref_oid: "e".repeat(40),
            base_ref_name: DEFAULT_BRANCH.to_owned(),
            base_ref_oid: String::new(),
            is_cross_repository: false,
            merge_commit: None,
        };
        // (case, the pull request, the refusal's name)
        let cases = [
            (
                "another base and another head",
                Pr {
                    base_ref_name: "dev".to_owned(),
                    ..base.clone()
                },
                "PrNotMain",
            ),
            (
                "another repository and another head",
                Pr {
                    is_cross_repository: true,
                    ..base.clone()
                },
                "PrNotMain",
            ),
            ("only another head", base.clone(), "PrHeadMoved"),
        ];
        for (case, pr, name) in cases {
            match check_open(&pr, H) {
                Err(Error::Refused(r)) => assert_eq!(r.kind(), name, "{case}"),
                other => panic!("{case}: {other:?}"),
            }
        }
    }

    #[test]
    fn a_look_for_the_head_spends_none_of_the_wait_budget() {
        // Under the test step the budget counts steps: a pause is no step.
        let clock = WaitClock::new(Some(Duration::ZERO));
        for _ in 0..HEAD_LOOKS {
            clock.pause(POLL);
        }
        assert_eq!(clock.waited(), Duration::ZERO);
        clock.sleep(POLL);
        assert_eq!(clock.waited(), POLL);
        // On the real clock a pause after the first wait is taken back out of the budget.
        let step = Duration::from_millis(5);
        let real = WaitClock::new(None);
        real.pause(step);
        assert_eq!(
            real.paused.get(),
            Duration::ZERO,
            "no clock yet: nothing to take out"
        );
        let before = Instant::now();
        let _ = real.waited();
        real.pause(step);
        assert_eq!(real.paused.get(), step);
        assert!(real.waited() + step <= before.elapsed());
    }

    #[test]
    fn a_wait_that_runs_out_is_pending_and_names_its_limit() {
        let slept = std::cell::Cell::new(Duration::ZERO);
        let mut asked = 0;
        let got = await_hosted(
            H,
            Some(Duration::from_secs(120 * 60)),
            || {
                asked += 1;
                pending("in_progress")
            },
            |_| None,
            |d| slept.set(slept.get() + d),
            || slept.get(),
        );
        let Err(Error::WaitedOut { state, .. }) = got else {
            panic!("{got:?}")
        };
        assert!(state.contains("120 min"), "{state}");
        assert_eq!(asked, 241);
        assert!(slept.get() <= Duration::from_secs(120 * 60));
    }

    #[test]
    fn a_wait_names_the_unfinished_jobs_every_10_minutes_and_when_it_runs_out() {
        // Each case: what each read of the jobs gives (None: the read failed), when the gate
        // turns green (None: never), the budget spent at each read, and how the wait ends.
        for (name, jobs, green_at, reads, end) in [
            (
                "runs out",
                Some("mac tauri queued 113 min with no runner"),
                None,
                vec![600, 1200, 1800],
                "still after 30 min of waiting in this run, of the 30 min --wait allows: in_progress; still waiting at GitHub: mac tauri queued 113 min with no runner",
            ),
            (
                "every read fails",
                None,
                None,
                vec![600, 1200, 1800],
                "still after 30 min of waiting in this run, of the 30 min --wait allows: in_progress",
            ),
            (
                "finishes in 5 min",
                Some("x queued 1 min with no runner"),
                Some(300),
                vec![],
                "landed",
            ),
            (
                "finishes in 15 min",
                Some("x queued 1 min with no runner"),
                Some(900),
                vec![600],
                "landed",
            ),
        ] {
            let slept = std::cell::Cell::new(Duration::ZERO);
            let mut read_at = Vec::new();
            let got = await_hosted(
                H,
                Some(Duration::from_secs(30 * 60)),
                || match green_at {
                    Some(at) if slept.get().as_secs() >= at => Ok(()),
                    _ => pending("in_progress"),
                },
                |state| {
                    assert_eq!(state, "in_progress", "{name}");
                    read_at.push(slept.get().as_secs());
                    jobs.map(str::to_owned)
                },
                |d| slept.set(slept.get() + d),
                || slept.get(),
            );
            assert_eq!(read_at, reads, "{name}");
            let got = match got {
                Ok(()) => "landed".to_owned(),
                Err(Error::WaitedOut { state, .. }) => state,
                Err(e) => panic!("{name}: {e:?}"),
            };
            assert_eq!(got, end, "{name}");
        }
    }

    #[test]
    fn a_lane_ahead_of_its_pushed_head_pushes_only_over_a_run_that_cannot_end_green() {
        const R: &str = "2222222222222222222222222222222222222222";
        const L: &str = "3333333333333333333333333333333333333333";
        const RUN: &str = "https://github.com/o/r/actions/runs/7";
        let pending = |state: &str| -> Result<()> {
            Err(Error::Pending {
                head: R.into(),
                state: state.into(),
            })
        };
        let running = format!(
            "the hosted gate's run is in_progress and its gate check has not started; run {RUN}"
        );
        let job = |name: &str, status: &str, conclusion: Option<&str>| Job {
            name: name.into(),
            status: status.into(),
            conclusion: conclusion.map(str::to_owned),
            started_at: None,
        };
        let green = || job("lint", "completed", Some("success"));
        let mac = || job("mac crates", "in_progress", None);
        let first = |jobs: Vec<Job>| {
            Ok(RunJobs {
                attempt: Some(1),
                jobs,
            })
        };
        // A re-run in flight, as gate-proof words it: GitHub still lists the earlier attempt's
        // failed job.
        let rerun = format!(
            "a run for this commit is still in flight (the hosted gate's run is in_progress), so its last gate check, failure, is not its verdict yet; run {RUN}"
        );
        // A failed gh read, as `Gh::run` gives it: the last lines of gh's stderr, here one.
        let unreadable = || Error::Command {
            program: "gh".into(),
            args: "-C /l run view 7 --json=attempt,jobs --repo=github.com/o/r".into(),
            code: "1".into(),
            detail: "gh: Server Error (HTTP 502)".into(),
        };
        // Each case: its name, R's proof, what the one read of the jobs gives (`None`: no read is
        // expected), whether the lane's head is pushed, the exit the landing ends with (a push
        // goes on as a first push does: no verdict yet for the new head, 75), and its words.
        type Case = (
            &'static str,
            Result<()>,
            Option<Result<RunJobs>>,
            bool,
            u8,
            String,
        );
        let cases: Vec<Case> = vec![
            (
                "no run yet",
                pending(".github/workflows/hosted-gate.yml pull request run for this commit yet"),
                None,
                false,
                EXIT_REFUSED,
                "has no verdict yet (.github/workflows/hosted-gate.yml pull request run for this commit yet)".into(),
            ),
            (
                "run in progress, every finished job green",
                pending(&running),
                Some(first(vec![green(), job("rust tests 1/6", "completed", Some("success")), mac()])),
                false,
                EXIT_REFUSED,
                format!("has no verdict yet ({running})"),
            ),
            (
                "run in progress, a needed job failed",
                pending(&running),
                Some(first(vec![green(), job("rust tests 2/6", "completed", Some("failure")), mac()])),
                true,
                EXIT_PENDING,
                format!("the pushed head {R}'s hosted run can only end red: job rust tests 2/6 concluded failure; pushing the lane's head {L}, which holds newer commits, and its push replaces that run"),
            ),
            (
                "run in progress, a job timed out",
                pending(&running),
                Some(first(vec![job("lint", "completed", Some("timed_out")), mac()])),
                true,
                EXIT_PENDING,
                "job lint concluded timed_out;".into(),
            ),
            (
                "run in progress, a job cancelled only",
                pending(&running),
                Some(first(vec![green(), job("frontend", "completed", Some("cancelled")), job("quick", "completed", Some("skipped")), job("x", "completed", Some("neutral")), mac()])),
                false,
                EXIT_REFUSED,
                format!("has no verdict yet ({running})"),
            ),
            (
                "run in progress, only the gate job itself failed",
                pending(&running),
                Some(first(vec![green(), job("gate", "completed", Some("failure"))])),
                false,
                EXIT_REFUSED,
                format!("has no verdict yet ({running})"),
            ),
            (
                "run in progress, its jobs unreadable",
                pending(&running),
                Some(Err(unreadable())),
                false,
                EXIT_REFUSED,
                format!("has no verdict yet ({running}; its run's jobs could not be read: gh -C /l run view 7 --json=attempt,jobs --repo=github.com/o/r failed (exit 1): gh: Server Error (HTTP 502))"),
            ),
            (
                "re-run in flight, the earlier attempt's failed job still listed",
                pending(&rerun),
                Some(Ok(RunJobs { attempt: Some(2), jobs: vec![green(), job("rust tests 2/6", "completed", Some("failure")), mac()] })),
                false,
                EXIT_REFUSED,
                format!("has no verdict yet ({rerun}; its run is on attempt 2, a re-run that a push would cancel)"),
            ),
            (
                "run in progress, a needed job failed, no attempt named",
                pending(&running),
                Some(Ok(RunJobs { attempt: None, jobs: vec![job("lint", "completed", Some("failure")), mac()] })),
                false,
                EXIT_REFUSED,
                format!("has no verdict yet ({running}; its run names no attempt, so a re-run that a push would cancel cannot be ruled out)"),
            ),
            (
                "run completed red",
                Err(Refusal::NotHosted { head: R.into(), reason: "the gate check concluded failure; failed jobs: lint".into() }.into()),
                None,
                true,
                EXIT_PENDING,
                format!("the pushed head {R} has no passing hosted gate (the gate check concluded failure; failed jobs: lint); pushing the lane's head {L}, which holds newer commits"),
            ),
            (
                "run passed",
                Ok(()),
                None,
                false,
                EXIT_REFUSED,
                "passed".into(),
            ),
        ];
        for (name, proof, mut jobs, pushes, exit, words) in cases {
            let expects_read = jobs.is_some();
            let reads = Cell::new(0);
            let got = over_pushed_head(R, L, proof, |run| {
                reads.set(reads.get() + 1);
                assert_eq!(run, "7", "{name}");
                jobs.take()
                    .unwrap_or_else(|| panic!("{name}: no read expected"))
            })
            .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(reads.get(), u32::from(expects_read), "{name}");
            // The error the landing ends with: a refusal, or no verdict yet for the pushed head.
            let (pushed, end, text) = match got {
                Over::Refuse(state) => {
                    let text = state.clone();
                    let end: Error = Refusal::AheadOfPushedHead {
                        head: R.into(),
                        local: L.into(),
                        state,
                    }
                    .into();
                    (false, end, text)
                }
                Over::Push(line) => (
                    true,
                    Error::Pending {
                        head: L.into(),
                        state: "no run yet".into(),
                    },
                    line,
                ),
            };
            assert_eq!(pushed, pushes, "{name}: {text}");
            assert_eq!(end.exit_code(), exit, "{name}");
            if pushes {
                assert!(text.contains(&words), "{name}: {text}");
            } else {
                assert_eq!(text, words, "{name}");
            }
        }
    }

    #[test]
    fn the_job_words_name_each_unfinished_job_with_its_state_and_minutes() {
        // 2026-12-02T20:31:05Z.
        let now = 1_796_243_465;
        let job = |name: &str, status: &str, started_at: Option<&str>| Job {
            name: name.into(),
            status: status.into(),
            conclusion: None,
            started_at: started_at.map(str::to_owned),
        };
        // Each case: the jobs, and the words.
        for (jobs, want) in [
            (
                vec![
                    job("lint", "completed", Some("2026-12-02T18:00:00Z")),
                    job("mac tauri", "queued", Some("2026-12-02T18:38:00Z")),
                    job("mac crates", "in_progress", Some("2026-12-02T20:19:00Z")),
                ],
                Some("mac tauri queued 113 min with no runner; mac crates in progress 12 min"),
            ),
            (
                vec![job("deploy", "waiting", Some("2026-12-02T20:30:59Z"))],
                Some("deploy waiting 0 min"),
            ),
            (
                vec![
                    job("a", "queued", None),
                    job("b", "in_progress", Some("0001-01-01T00:00:00Z")),
                    job("c", "queued", Some("2026-12-02T21:00:00Z")),
                ],
                Some("a queued with no runner; b in progress; c queued 0 min with no runner"),
            ),
            (vec![job("lint", "completed", None)], None),
            (vec![], None),
        ] {
            assert_eq!(unfinished_jobs(&jobs, now).as_deref(), want, "{want:?}");
        }
    }

    /// [`failed_jobs`] reads any failed job other than `gate` as a red run; that holds only while
    /// `gate` needs every other job and none of them may fail without failing the run.
    #[test]
    fn the_hosted_gate_job_needs_every_other_job_and_none_may_fail_quietly() {
        let path = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.github/workflows/hosted-gate.yml");
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let body = text
            .split_once("\njobs:\n")
            .unwrap_or_else(|| panic!("{path}: no top-level `jobs:` key"))
            .1;
        // Each job is a key at four spaces; a job's own keys sit at eight.
        let mut jobs: Vec<(&str, Vec<&str>)> = Vec::new();
        for line in body.lines() {
            if let Some(key) = line.strip_prefix("    ").and_then(|l| l.strip_suffix(':'))
                && !key.starts_with([' ', '#'])
            {
                jobs.push((key, Vec::new()));
            } else if line.starts_with("        ") && !line.starts_with("         ") {
                let (_, own) = jobs
                    .last_mut()
                    .unwrap_or_else(|| panic!("{path}: a job key's line before any job: {line}"));
                own.push(line.trim());
            } else if !line.is_empty()
                && !line.starts_with("    ")
                && !line.trim_start().starts_with('#')
            {
                panic!(
                    "{path}: a line outside the jobs ends the list in a way this test does not read: {line}"
                );
            }
        }
        let names: Vec<&str> = jobs.iter().map(|(name, _)| *name).collect();
        assert!(
            names.len() > 1 && names.contains(&GATE_JOB),
            "{path}: jobs {names:?}"
        );
        for (name, own) in &jobs {
            assert!(
                !own.iter().any(|k| k.starts_with("continue-on-error:")),
                "{path}: job {name} has a job-level continue-on-error, so its failure does not fail the run"
            );
        }
        let (_, gate) = jobs
            .iter()
            .find(|(name, _)| *name == GATE_JOB)
            .expect("gate job");
        let needs = gate
            .iter()
            .find_map(|k| k.strip_prefix("needs: ["))
            .and_then(|k| k.strip_suffix(']'))
            .unwrap_or_else(|| panic!("{path}: the gate job's `needs:` is not one `[a, b]` line"));
        let mut needs: Vec<&str> = needs.split(',').map(str::trim).collect();
        needs.sort_unstable();
        let mut others: Vec<&str> = names.into_iter().filter(|n| *n != GATE_JOB).collect();
        others.sort_unstable();
        assert_eq!(
            needs, others,
            "{path}: the gate job must need every other job"
        );
    }

    #[test]
    fn only_a_run_url_in_the_state_names_a_run_to_read() {
        for (state, want) in [
            (
                "the gate check is queued; run https://github.com/o/r/actions/runs/123",
                Some("123"),
            ),
            (
                "the hosted gate's run is queued and its gate check has not started; run https://github.com/o/r/actions/runs/9/attempts/2",
                Some("9"),
            ),
            (
                "no .github/workflows/hosted-gate.yml pull request run for this commit yet",
                None,
            ),
            ("the gate check is queued; run (no url)", None),
            ("run https://github.com/o/r/actions/runs/", None),
        ] {
            assert_eq!(run_of(state), want, "{state}");
        }
    }
}
