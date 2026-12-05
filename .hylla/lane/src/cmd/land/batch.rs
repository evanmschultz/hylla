//! `lane land --hosted --batch`: lands the open pull requests of several lanes on one hosted run.
//!
//! It merges each lane's pushed head, in the order named, into origin/main without a worktree
//! (`git merge-tree --write-tree`, then `git commit-tree` with two parents), pushes the result to a
//! new branch `batch-<9 hex digits>`, and opens one pull request for it.
//! The hosted gate's run on that commit tests the tree main gets while main stays where the batch
//! was built. When main moved since, the main-moved rule of a single landing (module `meet`) is
//! asked of the batch's whole change, from its main M0 to the batch commit: where main's move meets
//! it, the batch is void, and is closed and built again; where it meets nothing, the batch merges
//! as it is; a main that holds nothing the batch lacks meets nothing. Right before the merge it
//! fetches again, and judges main's move again when main moved while it was judged. A batch on a
//! head that moved since is void too. Green, it merges that one pull
//! request with a merge commit, never a squash or a rebase, so every head is reachable from main
//! and GitHub marks each pull request merged; it calls a pull request landed only once GitHub reads
//! it MERGED, and names which proof the merge had: the tested tree, or a main that moved where the
//! batch does not reach. Red, or with no hosted proof, it refuses and leaves the batch pull request and its
//! branch as they are: a job that failed before our code ran may be run again on GitHub, and the
//! same command then judges the same pull request again, also after main moved: it looks for an
//! open batch of these heads on any older main before it builds one. An open batch whose body lists
//! exactly these pull requests but whose branch holds older heads is dropped first. `--drop`
//! removes the batch branch and closes the batch pull request, on any main and on any heads; the
//! batch branch is the one branch the tool deletes, by a plain push of the deletion, never a
//! forced one.
//!
//! The batch branch is named after origin/main and the pull requests and heads merged in, never
//! after the batch commit, whose id depends on the git identity that made it: a second run, by
//! any identity, finds what the first made, and the tool keeps no state file. The batch commits'
//! dates are the newest commit date of main and the heads.

use camino::{Utf8Path, Utf8PathBuf};
use serde::Deserialize;

use super::{
    Gh, HEAD_LOOKS, Kept, Landed, Mode, POLL, Wait, WaitClock, after_merges, await_hosted,
    cancel_live_runs, check_open, free_landed, github_repo, main_ready, meet, one_sentence,
    only_merges_over, prove, push, remote_tip, run_of, tip, tip_under, unfinished_jobs, verify,
};
use crate::cmd::refuse_busy;
use crate::declared::HyllaProgram;
use crate::git::{Git, failure};
use crate::lanes::{Here, Repo, main_checkout};
use crate::machine::GIT;
use crate::name::SessionName;
use crate::rules::{Cmd, Refusal, authorize};
use crate::{DEFAULT_BRANCH, Done, Error, REMOTE, Result};

/// The start of every batch branch's name; the tool removes no other branch.
const PREFIX: &str = "batch-";

/// How many hex digits of the batch's hash name its branch.
const SHORT: usize = 9;

/// How many void batches one run builds again before it stops.
const REBUILDS: u32 = 3;

/// How many times one run judges main's move again, when main moved while it was judged, before
/// it stops.
const REJUDGES: u32 = 3;

/// One lane of the batch, as checked before anything is written.
#[derive(Debug, Clone)]
struct Member {
    lane: Utf8PathBuf,
    branch: String,
    /// The head that lands: the lane's HEAD, or origin's tip of the branch when HEAD adds only
    /// clean merges of origin/main to it.
    head: String,
    local: String,
    /// The lane's pull request into main for `head`.
    number: u64,
}

impl Member {
    fn kept(&self) -> Kept<'_> {
        Kept::of(&self.head, &self.local, self.head != self.local)
    }
}

/// Runs `lane land --hosted --batch <lane>...`, or with `drop` `lane land --hosted --drop --batch
/// <lane>...`.
pub fn run(
    cwd: &Utf8Path,
    name: &str,
    lanes: &[Utf8PathBuf],
    wait: Wait,
    keep_build: bool,
    drop: bool,
) -> Result<(Done, Landed)> {
    let clock = WaitClock::from_env();
    let drop_cmd = format!(
        "lane land --as {name} --hosted --drop --batch {}",
        lanes
            .iter()
            .map(|l| l.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    );
    let name = SessionName::parse(name)?;
    authorize(&name, Cmd::Land, None, &HyllaProgram)?;
    if lanes.len() < 2 {
        return Err(Refusal::BatchOfOne.into());
    }
    let here = Here::find(cwd)?;
    let main = main_checkout(&here.git)?;
    let main_git = Git::at(&main);
    let base = format!("{REMOTE}/{DEFAULT_BRANCH}");
    let url = main_git.run(&["config", "--get", &format!("remote.{REMOTE}.url")])?;
    let repo = github_repo(url.trim()).ok_or_else(|| {
        Error::Failed(format!(
            "origin's URL {} names no GitHub repository as host/owner/name",
            url.trim()
        ))
    })?;
    let gh = Gh {
        dir: &main,
        repo: &repo,
        again: wait.is_some().then_some(&clock),
    };
    let listed = Repo::load(&here)?;
    let mut voided = 0;
    'batch: loop {
        main_git.fetch(REMOTE)?;
        let members = check(&listed, lanes, &gh, &base)?;
        if drop {
            drop_batch(&main_git, &gh, &base, &members)?;
            return Ok((Done::All, Landed::default()));
        }
        let held = members
            .iter()
            .map(|m| main_git.is_ancestor(&m.head, &base))
            .collect::<Result<Vec<bool>>>()?;
        if held.iter().all(|h| *h) {
            return already(
                &here, &main, &main_git, &gh, &clock, &members, &base, keep_build,
            );
        }
        if let Some((m, _)) = members.iter().zip(&held).find(|(_, h)| **h) {
            return Err(not_ready(
                &m.lane,
                format!(
                    "its head {} is already in origin/main while the others are not, so it adds nothing; leave it out",
                    m.head
                ),
            ));
        }
        main_ready(&main_git, &base)?;
        let (branch, m0, f, on_origin) = match existing(&main_git, &gh, &base, &members, &drop_cmd)?
        {
            Some(found) => (found.branch, found.m0, found.tip, true),
            None => {
                let m0 = tip(&main_git, &base)?;
                let branch = branch_of(&main_git, &m0, &members)?;
                let built = build(&main_git, &m0, &members)?;
                let on_origin = remote_tip(&main_git, &branch)?;
                let f = match &on_origin {
                    Some(t) => adopt(&main_git, &branch, t, &built, &m0, &members, &drop_cmd)?,
                    None => built,
                };
                (branch, m0, f, on_origin.is_some())
            }
        };
        let numbers = numbers(&members);
        let (number, merged) = open(
            &main_git, &gh, &branch, &f, on_origin, &m0, &members, &repo, &drop_cmd,
        )?;
        // The origin/main the merge is proven on, and the proof: `None` for the tested tree.
        let (pre, apart) = if merged {
            (m0.clone(), None)
        } else {
            judge(
                &main, &repo, &gh, &clock, wait, number, &f, &numbers, &drop_cmd,
            )?;
            main_git.fetch(REMOTE)?;
            let mut now = tip(&main_git, &base)?;
            let mut rejudged = 0;
            // The move is judged again whenever main moved while it was judged, so the merge
            // goes onto a main that was judged.
            let apart = loop {
                let verdict = match void(&main_git, &gh, &members)? {
                    Some(why) => Err(why),
                    None if now == m0 => Ok(None),
                    None => moved(&main, &main_git, &f, &base, &m0, &now)?,
                };
                let apart = match verdict {
                    Ok(apart) => apart,
                    Err(why) => {
                        println!("batch pull request #{number} is void: {why}");
                        close_and_remove(&gh, &main_git, &[number], &branch, Some(&f));
                        voided += 1;
                        if voided > REBUILDS {
                            return Err(Error::Failed(format!(
                                "{voided} batches in a row went void before they could merge; land them one at a time"
                            )));
                        }
                        println!("building a new batch for {numbers}");
                        continue 'batch;
                    }
                };
                main_git.fetch(REMOTE)?;
                let latest = tip(&main_git, &base)?;
                if latest == now {
                    break apart;
                }
                rejudged += 1;
                if rejudged > REJUDGES {
                    return Err(Error::Failed(format!(
                        "origin/main moved {rejudged} times while batch pull request #{number} was judged; nothing merged, run this same command again"
                    )));
                }
                println!(
                    "origin/main moved from {now} to {latest} after the batch was judged; judging the move again"
                );
                now = latest;
            };
            // A merge whose reply was lost reads MERGED here, and is not made again.
            let pr = gh.view(number)?;
            if pr.state != "MERGED" {
                check_open(&pr, &f)?;
                gh.run(&[
                    "pr",
                    "merge",
                    &number.to_string(),
                    "--merge",
                    &format!("--match-head-commit={f}"),
                ])?;
            }
            (now, apart)
        };
        let merge = verify(&gh, &main_git, &main_git, number, &f, &base, Some(&pre))?;
        match &apart {
            None => {
                let (got, tested) = (tree(&main_git, &merge)?, tree(&main_git, &f)?);
                if got != tested {
                    return Err(Error::Failed(format!(
                        "the merge {merge} of batch pull request #{number} has tree {got}, not the tree {tested} its hosted run tested"
                    )));
                }
                println!("batch pull request #{number} merged as {merge}; proof: the tested tree");
            }
            Some(what) => println!(
                "batch pull request #{number} merged as {merge}; proof: main moved where the batch does not reach: {what}"
            ),
        }
        let done = finish(
            &here,
            &main,
            &main_git,
            &gh,
            &clock,
            &members,
            &merge,
            Some(number),
            keep_build,
            "landed",
        );
        return Ok((
            done,
            Landed {
                merge: Some(merge),
                pr: Some(number),
            },
        ));
    }
}

fn not_ready(lane: &Utf8Path, why: String) -> Error {
    Refusal::BatchLaneNotReady {
        lane: lane.to_string(),
        why,
    }
    .into()
}

/// The pull requests of the batch as its title names them: `#1 #2`.
fn numbers(members: &[Member]) -> String {
    members
        .iter()
        .map(|m| format!("#{}", m.number))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The batch branch of `members` on main `m0`: `batch-` and the first [`SHORT`] hex digits of git's
/// blob id of `main <m0>` and one `<number> <head>` line per member, in order. It names main, the
/// pull requests and their heads, never the batch commit, whose id depends on who made it.
fn branch_of(git: &Git, m0: &str, members: &[Member]) -> Result<String> {
    let mut text = format!("main {m0}\n");
    for m in members {
        text.push_str(&format!("{} {}\n", m.number, m.head));
    }
    let id = git.run_input(&["hash-object", "--stdin"], &text)?;
    let id = id.trim();
    match id.get(..SHORT) {
        Some(short) => Ok(format!("{PREFIX}{short}")),
        None => Err(Error::Failed(format!(
            "git hash-object gave {id}, too short to name a batch branch"
        ))),
    }
}

/// Origin's tip `t` of the batch branch, taken as the batch commit when it is one: down its
/// first-parent line, one two-parent commit per member, last member first, each with that
/// member's head as its second parent, ending at `m0`, and with the tree of `built`, the batch
/// this run built. Anything else refuses, naming the branch and `--drop`.
fn adopt(
    git: &Git,
    branch: &str,
    t: &str,
    built: &str,
    m0: &str,
    members: &[Member],
    drop_cmd: &str,
) -> Result<String> {
    let foreign = |why: String| -> Error {
        Refusal::BatchBranchForeign {
            branch: branch.to_owned(),
            why,
            drop: drop_cmd.to_owned(),
        }
        .into()
    };
    if !git.test(&["cat-file", "-e", &format!("{t}^{{commit}}")])? {
        return Err(foreign(format!("its tip {t} was not fetched")));
    }
    let Some(at) = base_of(git, t, members)? else {
        return Err(foreign(format!(
            "its tip {t} is not the merges of {} at their heads, in order",
            numbers(members)
        )));
    };
    if at != m0 {
        return Err(foreign(format!(
            "its first-parent line ends at {at}, not at origin/main {m0}"
        )));
    }
    let (got, want) = (tree(git, t)?, tree(git, built)?);
    if got != want {
        return Err(foreign(format!(
            "its tip {t} has tree {got}, not the tree {want} the batch gives"
        )));
    }
    Ok(t.to_owned())
}

/// The main a batch commit `t` of `members` was built on: down its first-parent line, one
/// two-parent commit per member, last member first, each with that member's head as its second
/// parent. `None` when `t` is not such a commit.
fn base_of(git: &Git, t: &str, members: &[Member]) -> Result<Option<String>> {
    let mut at = t.to_owned();
    for m in members.iter().rev() {
        let line = git.run(&["rev-list", "--parents", "-n", "1", &at])?;
        let ids: Vec<&str> = line.split_whitespace().collect();
        match ids.as_slice() {
            [_, first, second] if *second == m.head => at = (*first).to_owned(),
            _ => return Ok(None),
        }
    }
    Ok(Some(at))
}

/// One open pull request from a batch branch.
struct OpenBatch {
    number: u64,
    branch: String,
    /// The head commit the pull request shows.
    tip: String,
    /// The pull requests and heads its body lists, when the body is a batch body (see
    /// [`body_text`]).
    lists: Option<Vec<(u64, String)>>,
}

impl OpenBatch {
    /// True when its body lists exactly the pull requests of `members`, in any order.
    fn lists_exactly(&self, members: &[Member]) -> bool {
        let mut want: Vec<u64> = members.iter().map(|m| m.number).collect();
        want.sort_unstable();
        self.lists.as_ref().is_some_and(|got| {
            let mut got: Vec<u64> = got.iter().map(|(n, _)| *n).collect();
            got.sort_unstable();
            got == want
        })
    }

    /// True when its body lists exactly the pull requests of `members`, and not all at the heads
    /// they have now: a batch built on older heads.
    fn on_older_heads(&self, members: &[Member]) -> bool {
        self.lists_exactly(members)
            && self.lists.as_ref().is_some_and(|got| {
                members
                    .iter()
                    .any(|m| !got.iter().any(|(n, h)| *n == m.number && *h == m.head))
            })
    }
}

/// The body of the batch pull request on main `m0` with `items`, each a pull request and the
/// head merged in, in order.
fn body_text(m0: &str, items: &[(u64, &str)]) -> String {
    let numbers = items
        .iter()
        .map(|(n, _)| format!("#{n}"))
        .collect::<Vec<_>>()
        .join(" ");
    let listed = items
        .iter()
        .map(|(n, h)| format!("#{n} at {h}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "Lands {numbers} on one hosted run: origin/main at {m0} with each pull request's head merged in, in this order: {listed}. lane land merges this pull request, with a merge commit, only when the hosted gate's gate check passed on its exact head commit, main is still {m0} and every head is still the one merged in."
    )
}

/// The pull requests and heads a batch body lists, in order: `None` unless `body` is exactly what
/// [`body_text`] writes for some main and heads.
fn body_items(body: &str) -> Option<Vec<(u64, String)>> {
    let rest = body.trim().strip_prefix("Lands ")?;
    let (_, rest) = rest.split_once(" on one hosted run: origin/main at ")?;
    let (m0, rest) =
        rest.split_once(" with each pull request's head merged in, in this order: ")?;
    let (listed, _) = rest.split_once(". lane land merges this pull request")?;
    let mut items: Vec<(u64, &str)> = Vec::new();
    for item in listed.split(", ") {
        let (n, h) = item.strip_prefix('#')?.split_once(" at ")?;
        items.push((n.parse().ok()?, h));
    }
    (body_text(m0, &items) == body.trim())
        .then(|| items.iter().map(|(n, h)| (*n, (*h).to_owned())).collect())
}

/// Every open pull request into main from a `batch-` branch of this repository, on any main.
fn open_batches(gh: &Gh<'_>) -> Result<Vec<OpenBatch>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Listed {
        number: u64,
        head_ref_name: String,
        head_ref_oid: String,
        base_ref_name: String,
        is_cross_repository: bool,
        body: String,
    }
    let text = gh.read(&[
        "pr",
        "list",
        "--state=open",
        &format!("--base={DEFAULT_BRANCH}"),
        "--limit=200",
        "--json=number,headRefName,headRefOid,baseRefName,isCrossRepository,body",
    ])?;
    let listed: Vec<Listed> = serde_json::from_str(&text).map_err(|e| Error::Parse {
        what: "gh pr list".into(),
        detail: e.to_string(),
    })?;
    Ok(listed
        .into_iter()
        .filter(|p| {
            !p.is_cross_repository
                && p.base_ref_name == DEFAULT_BRANCH
                && is_batch_branch(&p.head_ref_name)
        })
        .map(|p| OpenBatch {
            number: p.number,
            branch: p.head_ref_name,
            tip: p.head_ref_oid,
            lists: body_items(&p.body),
        })
        .collect())
}

/// A batch of `members` origin holds.
struct Found {
    branch: String,
    /// Origin's tip of `branch`: the batch commit.
    tip: String,
    /// The main the batch was built on.
    m0: String,
}

/// Origin's batch branch `branch` when it holds the batch of `members`: its tip is fetched, its
/// first-parent line is the merges of the members' heads in order down to a main M0 that
/// origin/main holds, and `branch` is the name this tool gives the batch of `members` on M0.
fn holds(git: &Git, branch: &str, base: &str, members: &[Member]) -> Result<Option<Found>> {
    if !is_batch_branch(branch) {
        return Ok(None);
    }
    let Some(t) = remote_tip(git, branch)? else {
        return Ok(None);
    };
    if !git.test(&["cat-file", "-e", &format!("{t}^{{commit}}")])? {
        return Ok(None);
    }
    let Some(m0) = base_of(git, &t, members)? else {
        return Ok(None);
    };
    if !git.is_ancestor(&m0, base)? || branch_of(git, &m0, members)? != branch {
        return Ok(None);
    }
    Ok(Some(Found {
        branch: branch.to_owned(),
        tip: t,
        m0,
    }))
}

/// The open batch pull request of `members` on this main or an older one, so a run after main
/// moved judges the batch it opened before it builds another: its branch must hold the batch
/// (see [`holds`]) with the tree the members give on its main. Several refuse, naming `--drop`.
/// An open batch whose branch does not hold the batch, and whose body lists exactly these pull
/// requests but not all at their heads now, was built on older heads: it is dropped as `--drop`
/// drops it.
fn existing(
    git: &Git,
    gh: &Gh<'_>,
    base: &str,
    members: &[Member],
    drop_cmd: &str,
) -> Result<Option<Found>> {
    let mut found: Vec<Found> = Vec::new();
    for open in open_batches(gh)? {
        if found.iter().any(|f| f.branch == open.branch) {
            continue;
        }
        if let Some(batch) = holds(git, &open.branch, base, members)? {
            found.push(batch);
        } else if open.on_older_heads(members) {
            println!(
                "batch #{} was built on older heads of {}; dropping it",
                open.number,
                numbers(members)
            );
            close_and_remove(gh, git, &[open.number], &open.branch, Some(&open.tip));
        }
    }
    match found.len() {
        0 => Ok(None),
        1 => {
            let batch = found.remove(0);
            let built = build(git, &batch.m0, members)?;
            adopt(
                git,
                &batch.branch,
                &batch.tip,
                &built,
                &batch.m0,
                members,
                drop_cmd,
            )?;
            Ok(Some(batch))
        }
        n => Err(Error::Failed(format!(
            "{n} open batch pull requests hold {}, from {}; drop them with: {drop_cmd}, then run this command again",
            numbers(members),
            found
                .iter()
                .map(|f| f.branch.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

/// `--drop`: every open batch pull request of `members`, on any main and on any heads, loses its
/// branch, then is closed if it still reads open: one whose branch holds the batch (see [`holds`]),
/// and one whose body lists exactly these pull requests, whose branch goes only while origin holds
/// the head the pull request shows. So does the batch of `members` on origin/main as it is now,
/// also when only its branch is left. With none, it says so. Nothing else changes.
fn drop_batch(git: &Git, gh: &Gh<'_>, base: &str, members: &[Member]) -> Result<()> {
    let mut dropped: Vec<String> = Vec::new();
    for open in open_batches(gh)? {
        if let Some(batch) = holds(git, &open.branch, base, members)? {
            close_and_remove(gh, git, &[open.number], &batch.branch, Some(&batch.tip));
            dropped.push(batch.branch);
        } else if open.lists_exactly(members) {
            close_and_remove(gh, git, &[open.number], &open.branch, Some(&open.tip));
            dropped.push(open.branch);
        }
    }
    let branch = branch_of(git, &tip(git, base)?, members)?;
    if !dropped.contains(&branch) {
        let open: Vec<u64> = gh
            .ours(&branch)?
            .iter()
            .filter(|p| p.state == "OPEN")
            .map(|p| p.number)
            .collect();
        if !open.is_empty() || remote_tip(git, &branch)?.is_some() {
            close_and_remove(gh, git, &open, &branch, None);
            dropped.push(branch.clone());
        }
    }
    if dropped.is_empty() {
        println!(
            "no batch of {} to drop: no open pull request from a batch branch holds them, and origin has no branch {branch}",
            numbers(members)
        );
    }
    Ok(())
}

/// Checks every named lane before anything is written: a lane, not the main checkout, named once,
/// on a branch other than main, not busy, clean with untracked files too, its head pushed (or
/// under clean merges of main only, as a single landing judges it) or already in origin/main, and
/// one pull request into main for that head.
fn check(repo: &Repo, paths: &[Utf8PathBuf], gh: &Gh<'_>, base: &str) -> Result<Vec<Member>> {
    let mut members: Vec<Member> = Vec::new();
    for path in paths {
        let lane = repo.lane(path)?;
        let at = &lane.path;
        if members.iter().any(|m| m.lane == *at) {
            return Err(not_ready(at, "it is named twice".into()));
        }
        if lane.is_main {
            return Err(not_ready(at, "it is the main checkout".into()));
        }
        let git = lane.git();
        let branch = git
            .branch()?
            .ok_or_else(|| not_ready(at, "it has no branch".into()))?;
        if branch == DEFAULT_BRANCH {
            return Err(not_ready(at, "it is on main".into()));
        }
        refuse_busy(&git)?;
        if !git.is_clean(true)? {
            return Err(Refusal::Dirty { path: at.clone() }.into());
        }
        let local = git.head()?;
        let head = if git.is_ancestor(&local, base)? {
            local.clone()
        } else {
            match remote_tip(&git, &branch)? {
                Some(r) if r == local => local.clone(),
                Some(r) => match tip_under(&git, Some(&r), &local)? {
                    Some(under) if only_merges_over(&git, &under, &local, base)? => under,
                    _ => {
                        return Err(not_ready(
                            at,
                            format!(
                                "origin's {branch} is at {r}, which is neither its head {local} nor below it by clean merges of origin/main alone; push its head with lane land --hosted --push-head in that lane, then run the batch again"
                            ),
                        ));
                    }
                },
                None => {
                    return Err(not_ready(
                        at,
                        format!(
                            "origin has no branch {branch}; push it and open its pull request with lane land --hosted in that lane, then run the batch again"
                        ),
                    ));
                }
            }
        };
        let number = pull_of(gh, &branch, &head, at)?;
        members.push(Member {
            lane: at.clone(),
            branch,
            head,
            local,
            number,
        });
    }
    Ok(members)
}

/// The lane's one pull request into main whose head is `head`: an open one, or a merged one.
fn pull_of(gh: &Gh<'_>, branch: &str, head: &str, lane: &Utf8Path) -> Result<u64> {
    let ours = gh.ours(branch)?;
    let held = |state: &str| -> Vec<u64> {
        ours.iter()
            .filter(|p| p.head_ref_oid == head && p.state == state)
            .map(|p| p.number)
            .collect()
    };
    match held("OPEN").as_slice() {
        [n] => return Ok(*n),
        [] => {}
        several => {
            return Err(Refusal::PrSeveral {
                branch: branch.to_owned(),
                count: several.len(),
            }
            .into());
        }
    }
    if let [n] = held("MERGED").as_slice() {
        return Ok(*n);
    }
    if let Some(n) = held("CLOSED").first() {
        return Err(not_ready(
            lane,
            format!(
                "its pull request #{n} for its head {head} was closed; reopen it on GitHub if it should land"
            ),
        ));
    }
    if let Some(p) = ours.iter().find(|p| p.state == "OPEN") {
        return Err(not_ready(
            lane,
            format!(
                "its pull request #{} shows head {}, not its head {head}; wait until GitHub shows it",
                p.number, p.head_ref_oid
            ),
        ));
    }
    Err(not_ready(
        lane,
        format!(
            "it has no pull request for its head {head}; open it with lane land --hosted in that lane, then run the batch again"
        ),
    ))
}

/// What `git merge-tree --write-tree` makes of `ours` and `theirs`: the tree, or the paths
/// that conflict. It writes objects only.
fn merge_tree(
    git: &Git,
    ours: &str,
    theirs: &str,
) -> Result<std::result::Result<String, Vec<String>>> {
    let args = [
        "merge-tree",
        "--write-tree",
        "--name-only",
        "--no-messages",
        "-z",
        ours,
        theirs,
    ];
    let out = git.output(&args)?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut parts = text.split(['\0', '\n']).filter(|s| !s.is_empty());
    match out.status.code() {
        Some(0) => parts.next().map(|t| Ok(t.to_owned())).ok_or_else(|| {
            Error::Failed(format!(
                "git merge-tree of {ours} and {theirs} gave no tree"
            ))
        }),
        Some(1) => {
            let mut paths: Vec<String> = parts.skip(1).map(str::to_owned).collect();
            paths.dedup();
            if paths.is_empty() {
                paths.push("an unnamed path".to_owned());
            }
            Ok(Err(paths))
        }
        _ => Err(failure(GIT, git.dir(), &args, &out)),
    }
}

/// The batch commit: origin/main at `m0` with each member's head merged in, in order, one
/// two-parent commit each. Its dates are the newest commit date of main and the heads, so the same
/// inputs give the same commit. A conflict refuses before anything is pushed.
fn build(git: &Git, m0: &str, members: &[Member]) -> Result<String> {
    let mut args = vec!["show", "-s", "--format=%ct", m0];
    args.extend(members.iter().map(|m| m.head.as_str()));
    let newest = git
        .run(&args)?
        .lines()
        .filter_map(|l| l.trim().parse::<u64>().ok())
        .max()
        .ok_or_else(|| Error::Failed(format!("git show gave no commit date for {m0}")))?;
    let date = format!("{newest} +0000");
    let env = [
        ("GIT_AUTHOR_DATE", date.as_str()),
        ("GIT_COMMITTER_DATE", date.as_str()),
    ];
    let mut at = m0.to_owned();
    for (i, m) in members.iter().enumerate() {
        let tree = match merge_tree(git, &at, &m.head)? {
            Ok(tree) => tree,
            Err(files) => return Err(conflict(git, m0, members, i, &files)?.into()),
        };
        let message = format!(
            "Merge pull request #{} ({}) into the batch",
            m.number, m.head
        );
        let made = git.run_env(
            &[
                "commit-tree",
                "--no-gpg-sign",
                &tree,
                "-p",
                &at,
                "-p",
                &m.head,
                "-m",
                &message,
            ],
            &env,
        )?;
        at = made.trim().to_owned();
    }
    Ok(at)
}

/// The refusal for member `i` that conflicts with the batch before it in `files`: it names main
/// when the head conflicts with main alone, else the first earlier pull request it conflicts with
/// alone, else every earlier one together.
fn conflict(
    git: &Git,
    m0: &str,
    members: &[Member],
    i: usize,
    files: &[String],
) -> Result<Refusal> {
    let me = &members[i];
    let mut other = None;
    if merge_tree(git, m0, &me.head)?.is_err() {
        other = Some("main".to_owned());
    } else {
        for m in &members[..i] {
            if merge_tree(git, &m.head, &me.head)?.is_err() {
                other = Some(format!("#{}", m.number));
                break;
            }
        }
    }
    let other = other.unwrap_or_else(|| format!("{} together", numbers(&members[..i])));
    Ok(Refusal::BatchConflict {
        number: me.number,
        other,
        files: crate::cmd::few(files),
    })
}

/// The batch pull request for `f` on `branch`, and whether it is merged: a merged or open one
/// found, else `f` pushed and a new one opened. A closed one while origin still holds the branch
/// (`on_origin`) refuses, before any push: a person closed it, and `--drop` removes the branch.
/// A closed one whose branch is gone was dropped, and a new one is opened.
#[allow(clippy::too_many_arguments)]
fn open(
    git: &Git,
    gh: &Gh<'_>,
    branch: &str,
    f: &str,
    on_origin: bool,
    m0: &str,
    members: &[Member],
    repo: &str,
    drop_cmd: &str,
) -> Result<(u64, bool)> {
    let numbers = numbers(members);
    let ours = gh.ours(branch)?;
    let for_f = |state: &str| {
        ours.iter()
            .find(|p| p.head_ref_oid == f && p.state == state)
            .map(|p| p.number)
    };
    if let Some(n) = for_f("MERGED") {
        return Ok((n, true));
    }
    if let Some(n) = for_f("OPEN") {
        println!("found batch pull request #{n} for {numbers}: https://{repo}/pull/{n}");
        return Ok((n, false));
    }
    if let Some(number) = for_f("CLOSED").filter(|_| on_origin) {
        return Err(Refusal::BatchClosed {
            number,
            numbers,
            drop: drop_cmd.to_owned(),
        }
        .into());
    }
    if let Some(p) = ours.iter().find(|p| p.state == "OPEN") {
        return Err(Error::Failed(format!(
            "pull request #{} from {branch} shows head {}, not the batch {f}",
            p.number, p.head_ref_oid
        )));
    }
    push(git, branch, f)?;
    let items: Vec<(u64, &str)> = members
        .iter()
        .map(|m| (m.number, m.head.as_str()))
        .collect();
    let body = body_text(m0, &items);
    gh.run(&[
        "pr",
        "create",
        &format!("--base={DEFAULT_BRANCH}"),
        &format!("--head={branch}"),
        &format!("--title=Batch of {numbers}"),
        &format!("--body={body}"),
    ])?;
    let made: Vec<u64> = gh
        .list(branch, "all")?
        .into_iter()
        .filter(|p| !p.is_cross_repository && p.head_ref_oid == f && p.state == "OPEN")
        .map(|p| p.number)
        .collect();
    match made.as_slice() {
        [n] => {
            println!("opened batch pull request #{n} for {numbers}: https://{repo}/pull/{n}");
            Ok((*n, false))
        }
        _ => Err(Error::Failed(format!(
            "gh pr create ran, but {} open pull request(s) from {branch} show head {f}",
            made.len()
        ))),
    }
}

/// Waits for the hosted proof of `f` as a single landing does: green goes on, no verdict yet
/// ends 75, and red or no hosted proof is the batch's refusal, which leaves the batch pull request
/// and its branch as they are, so a job run again on GitHub can still pass on the same commit.
#[allow(clippy::too_many_arguments)]
fn judge(
    main: &Utf8Path,
    repo: &str,
    gh: &Gh<'_>,
    clock: &WaitClock,
    wait: Wait,
    number: u64,
    f: &str,
    numbers: &str,
    drop_cmd: &str,
) -> Result<()> {
    let pr = gh.view(number)?;
    check_open(&pr, f)?;
    // The run's jobs are read once each time, never again on an error.
    let once = Gh { again: None, ..*gh };
    let unfinished = |state: &str| {
        let read = once.jobs(run_of(state)?).ok()?;
        unfinished_jobs(&read.jobs, clock.unix_now())
    };
    let proof = await_hosted(
        f,
        wait,
        || prove(main, Mode::Hosted, f, repo),
        unfinished,
        |step| clock.sleep(step),
        || clock.waited(),
    );
    match proof {
        Ok(()) => Ok(()),
        Err(Error::Refused(Refusal::NotHosted { reason, .. })) => Err(Refusal::BatchRed {
            number,
            numbers: numbers.to_owned(),
            reason,
            drop: drop_cmd.to_owned(),
        }
        .into()),
        Err(e @ (Error::Pending { .. } | Error::WaitedOut { .. })) => {
            println!(
                "batch pull request #{number} for {numbers} has no verdict yet; run this same command again"
            );
            Err(e)
        }
        Err(e) => Err(e),
    }
}

/// Why a green batch can no longer merge, if it cannot: a member's branch or pull request no
/// longer shows the head merged in. Where main moved, [`moved`] judges.
fn void(git: &Git, gh: &Gh<'_>, members: &[Member]) -> Result<Option<String>> {
    for m in members {
        let r = remote_tip(git, &m.branch)?;
        if r.as_deref() != Some(m.head.as_str()) {
            return Ok(Some(format!(
                "origin's {} is at {}, not the head {} merged in",
                m.branch,
                r.as_deref().unwrap_or("nothing"),
                m.head
            )));
        }
        let pr = gh.view(m.number)?;
        if pr.state != "OPEN" || pr.head_ref_oid != m.head {
            return Ok(Some(format!(
                "pull request #{} reads {} with head {}, not open with the head {} merged in",
                m.number, pr.state, pr.head_ref_oid, m.head
            )));
        }
    }
    Ok(None)
}

/// Whether origin/main, moved from `m0` to `now` since the batch was built, meets the batch's
/// whole change, from `m0` to the batch commit `f`, as a single landing asks it of its head (module
/// `meet`): `Err` with where it meets, which makes the batch void, or `Ok` when it meets nothing,
/// with one line of what moved. A main that holds nothing the batch lacks meets nothing and gives
/// `Ok(None)`: the merge gets the tested tree. It asks the gate-overlap map at most once, and not
/// at all when a gate folder moved or a side changed nothing.
fn moved(
    main: &Utf8Path,
    git: &Git,
    f: &str,
    base: &str,
    m0: &str,
    now: &str,
) -> Result<std::result::Result<Option<String>, String>> {
    let Some(sides) = meet::sides(git, f, base)? else {
        return Ok(Ok(None));
    };
    if let Some(at) = meet::hosted(main, &sides)? {
        return Ok(Err(format!(
            "origin/main moved from {m0} to {now} where the batch reaches: {}",
            one_sentence(&at)
        )));
    }
    println!(
        "main moved {} commit(s) since the batch was built, but in nothing this batch reaches; merging it",
        sides.commits
    );
    Ok(Ok(Some(format!(
        "{} commit(s) since {m0}, in {}",
        sides.commits,
        crate::cmd::few(&sides.main)
    ))))
}

/// True for a name this tool gives a batch branch: `batch-` and 9 lowercase hex digits.
fn is_batch_branch(name: &str) -> bool {
    name.strip_prefix(PREFIX).is_some_and(|rest| {
        rest.len() == SHORT && rest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// Removes the batch branch first, since GitHub closes a pull request whose head branch is
/// deleted, then closes each of `numbers` that still reads open. Each step is skipped when it is
/// already done, so a run that ended between the two is finished by the next. Each step prints
/// how it went; a failure is printed, never fatal, since nothing was merged.
fn close_and_remove(gh: &Gh<'_>, git: &Git, numbers: &[u64], branch: &str, f: Option<&str>) {
    remove_branch(git, branch, f);
    let why = |e: Error| one_sentence(e.to_string().lines().next().unwrap_or_default());
    for &number in numbers {
        match gh.view(number) {
            Ok(pr) if pr.state == "OPEN" => match gh.run(&["pr", "close", &number.to_string()]) {
                Ok(_) => println!("closed batch pull request #{number}"),
                Err(e) => println!(
                    "batch pull request #{number} not closed: {}; close it on GitHub",
                    why(e)
                ),
            },
            Ok(_) => {}
            Err(e) => println!(
                "batch pull request #{number} not read, so not closed: {}; close it on GitHub",
                why(e)
            ),
        }
    }
}

/// Removes origin's batch branch `branch` by a plain push of the deletion, while it holds `f`
/// when `f` is given. Any other name, or a branch at another commit than `f`, is left.
fn remove_branch(git: &Git, branch: &str, f: Option<&str>) {
    if !is_batch_branch(branch) {
        return;
    }
    match remote_tip(git, branch) {
        Ok(None) => {}
        Ok(Some(t)) if f.is_none_or(|f| t == f) => {
            let spec = format!(":refs/heads/{branch}");
            match git.run(&["push", "--porcelain", REMOTE, &spec]) {
                Ok(_) => println!("removed the batch branch {branch}"),
                Err(e) => println!(
                    "the batch branch {branch} was not removed: {}; remove it on GitHub",
                    one_sentence(e.to_string().lines().next().unwrap_or_default())
                ),
            }
        }
        Ok(Some(t)) => println!(
            "the batch branch {branch} is left: origin holds {t} there, not the batch {}",
            f.unwrap_or_default()
        ),
        Err(e) => println!(
            "the batch branch {branch} was not read, so not removed: {}",
            one_sentence(e.to_string().lines().next().unwrap_or_default())
        ),
    }
}

/// Reads each member's pull request until GitHub shows it MERGED, at most [`HEAD_LOOKS`] more looks
/// one [`POLL`] apart, outside the `--wait` budget; GitHub may mark a pull request merged through
/// another's merge some time after it. Each is `Ok` once it reads MERGED, else the state last read.
fn read_merged(
    gh: &Gh<'_>,
    clock: &WaitClock,
    members: &[Member],
) -> Vec<std::result::Result<(), String>> {
    let mut states: Vec<std::result::Result<(), String>> =
        vec![Err("unread".to_owned()); members.len()];
    for look in 0..=HEAD_LOOKS {
        for (state, m) in states.iter_mut().zip(members) {
            if state.is_ok() {
                continue;
            }
            *state = match gh.view(m.number) {
                Ok(pr) if pr.state == "MERGED" => Ok(()),
                Ok(pr) => Err(pr.state),
                Err(e) => Err(format!(
                    "nothing readable ({})",
                    one_sentence(e.to_string().lines().next().unwrap_or_default())
                )),
            };
        }
        let left: Vec<String> = states
            .iter()
            .zip(members)
            .filter(|(s, _)| s.is_err())
            .map(|(_, m)| format!("#{}", m.number))
            .collect();
        if left.is_empty() || look == HEAD_LOOKS {
            break;
        }
        println!(
            "GitHub does not show {} merged yet; looking again in {} s",
            left.join(" "),
            POLL.as_secs()
        );
        clock.pause(POLL);
    }
    states
}

/// The work after the batch merge `merge`: the batch branch removed, each member's pull request
/// read until it shows MERGED and only then called landed, the other lanes synced once and the
/// rules installed once as after a single landing, and each landed lane's build output freed. A
/// pull request that never reads MERGED is named and ends the run `Partial`; its lane is left as
/// it is.
#[allow(clippy::too_many_arguments)]
fn finish(
    here: &Here,
    main: &Utf8Path,
    main_git: &Git,
    gh: &Gh<'_>,
    clock: &WaitClock,
    members: &[Member],
    merge: &str,
    batch: Option<u64>,
    keep_build: bool,
    word: &str,
) -> Done {
    // The batch's own main, which is not the merge's first parent when main moved before it.
    if let Ok(f) = main_git
        .run(&["rev-parse", "--verify", &format!("{merge}^2")])
        .map(|s| s.trim().to_owned())
    {
        let branch = base_of(main_git, &f, members)
            .and_then(|m0| m0.map(|m0| branch_of(main_git, &m0, members)).transpose());
        match branch {
            Ok(Some(branch)) => remove_branch(main_git, &branch, Some(&f)),
            Ok(None) => {}
            Err(e) => println!(
                "the batch branch was not named, so not removed: {}",
                one_sentence(e.to_string().lines().next().unwrap_or_default())
            ),
        }
    }
    let by = batch.map_or_else(String::new, |b| format!(" by batch #{b}"));
    let marked = read_merged(gh, clock, members);
    // Each landed lane's own pull request run proves nothing more now.
    for (m, state) in members.iter().zip(&marked) {
        if state.is_ok() {
            cancel_live_runs(gh, &m.branch, &m.head);
        }
    }
    let mut done = Done::All;
    for (m, state) in members.iter().zip(&marked) {
        match state {
            Ok(()) => println!("{word} {} as {merge} (#{}){by}", m.head, m.number),
            Err(state) => {
                println!(
                    "pull request #{} reads {state} although its head {} is in origin/main{by}; GitHub has not marked it merged, so it is not called landed and its lane is left as it is: look at it on GitHub",
                    m.number, m.head
                );
                done = Done::Partial;
            }
        }
    }
    let left_out: Vec<&Utf8Path> = members.iter().map(|m| m.lane.as_path()).collect();
    let landed: Vec<&Member> = members
        .iter()
        .zip(&marked)
        .filter(|(_, s)| s.is_ok())
        .map(|(m, _)| m)
        .collect();
    let kept: Vec<(&Utf8Path, &str, Kept<'_>)> = landed
        .iter()
        .map(|m| (m.lane.as_path(), m.head.as_str(), m.kept()))
        .collect();
    if after_merges(here, main, merge, &left_out, &kept) == Done::Partial {
        done = Done::Partial;
    }
    for m in landed {
        match Here::find(&m.lane) {
            Ok(lane) => done = free_landed(&lane, main, keep_build, &m.branch, m.kept(), done),
            Err(e) => println!("{} build output not freed: {e}", m.lane),
        }
    }
    done
}

/// Every member's head is in origin/main already: a run after a lost reply. Names the merge on
/// main's first-parent line that brought each head, merges nothing, and does the work after it
/// again, once for each such merge.
#[allow(clippy::too_many_arguments)]
fn already(
    here: &Here,
    main: &Utf8Path,
    main_git: &Git,
    gh: &Gh<'_>,
    clock: &WaitClock,
    members: &[Member],
    base: &str,
    keep_build: bool,
) -> Result<(Done, Landed)> {
    let mut groups: Vec<(String, Vec<Member>)> = Vec::new();
    for m in members {
        let Some(merge) = brought_by(main_git, &m.head, base)? else {
            println!("already in origin/main: {}", m.head);
            continue;
        };
        match groups.iter_mut().find(|(g, _)| *g == merge) {
            Some((_, group)) => group.push(m.clone()),
            None => groups.push((merge, vec![m.clone()])),
        }
    }
    let mut done = Done::All;
    let mut landed = Landed::default();
    for (merge, group) in &groups {
        let batch = batch_of(main_git, gh, merge, group);
        let got = finish(
            here,
            main,
            main_git,
            gh,
            clock,
            group,
            merge,
            batch,
            keep_build,
            "already landed",
        );
        if got == Done::Partial {
            done = Done::Partial;
        }
        landed = Landed {
            merge: Some(merge.clone()),
            pr: batch,
        };
    }
    Ok((done, landed))
}

/// The commit on origin/main's first-parent line that brought `head` in; `None` when `head` is that
/// line's own commit.
fn brought_by(git: &Git, head: &str, base: &str) -> Result<Option<String>> {
    let range = format!("{head}..{base}");
    // git's ancestry path does not follow second parents under --first-parent, so the two lists
    // are read apart: the oldest first-parent commit that descends from the head.
    let after = git.run(&["rev-list", "--ancestry-path", &range])?;
    let after: std::collections::HashSet<&str> = after.lines().collect();
    let line = git.run(&["rev-list", "--first-parent", "--reverse", &range])?;
    let Some(merge) = line.lines().find(|c| after.contains(c)).map(str::to_owned) else {
        return Ok(None);
    };
    let before = format!("{merge}^1");
    if !git.is_ancestor(head, &merge)? || git.is_ancestor(head, &before)? {
        return Err(Error::Failed(format!(
            "could not tell which commit of {base} brought {head} in: {merge} does not"
        )));
    }
    Ok(Some(merge))
}

/// The batch pull request whose merge is `merge`, when its second parent is the batch commit of
/// `members` and gh names one merged pull request for it.
fn batch_of(git: &Git, gh: &Gh<'_>, merge: &str, members: &[Member]) -> Option<u64> {
    let f = git
        .run(&["rev-parse", "--verify", &format!("{merge}^2")])
        .ok()?
        .trim()
        .to_owned();
    let m0 = base_of(git, &f, members).ok()??;
    let branch = branch_of(git, &m0, members).ok()?;
    let ours = gh.ours(&branch).ok()?;
    let merged: Vec<u64> = ours
        .iter()
        .filter(|p| p.state == "MERGED" && p.head_ref_oid == f)
        .map(|p| p.number)
        .collect();
    match merged.as_slice() {
        [n] => Some(*n),
        _ => None,
    }
}

/// The tree id of `rev`.
fn tree(git: &Git, rev: &str) -> Result<String> {
    Ok(git
        .run(&["rev-parse", "--verify", &format!("{rev}^{{tree}}")])?
        .trim()
        .to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_name_this_tool_gives_is_a_batch_branch() {
        for (name, want) in [
            ("batch-0123456ab", true),
            ("batch-abcdef012", true),
            ("batch-0123456a", false),
            ("batch-0123456abc", false),
            ("batch-0123456AB", false),
            ("batch-0123456ag", false),
            ("feat-0123456ab", false),
            ("main", false),
            ("batch-", false),
        ] {
            assert_eq!(is_batch_branch(name), want, "{name}");
        }
    }

    #[test]
    fn only_a_body_this_tool_writes_lists_its_pull_requests() {
        let body = body_text("m0", &[(3, "h3"), (1, "h1")]);
        let want = Some(vec![(3, "h3".to_owned()), (1, "h1".to_owned())]);
        for (case, text, want) in [
            ("as written", body.clone(), want.clone()),
            ("with a trailing newline", format!("{body}\n"), want),
            ("with a word added", format!("{body} More."), None),
            ("another number", body.replace("#3 at", "#4 at"), None),
            ("not a batch", "Fixes the build.".to_owned(), None),
            ("empty", String::new(), None),
        ] {
            assert_eq!(body_items(&text), want, "{case}");
        }
    }

    #[test]
    fn the_batch_names_its_pull_requests_in_the_order_given() {
        let member = |number| Member {
            lane: "/l".into(),
            branch: "b".into(),
            head: "h".into(),
            local: "h".into(),
            number,
        };
        assert_eq!(numbers(&[member(12), member(3), member(7)]), "#12 #3 #7");
        assert_eq!(numbers(&[]), "");
    }
}
