//! `lane sync`: one fetch, then `origin/main` merged into each lane asked for. A lane that is
//! dirty, busy, detached or the gate's checkout during a round is skipped and named; a conflict is
//! aborted, so the lane is as it was.

use camino::Utf8Path;

use crate::lanes::{Here, Lane, Repo, gate_round_runs};
use crate::name::SessionName;
use crate::rules::{Cmd, decide};
use crate::{DEFAULT_BRANCH, Done, REMOTE, Result};

/// Which lanes to merge into.
pub enum Target<'a> {
    /// The lane the command runs in.
    Here,
    Lane(&'a Utf8Path),
    All,
}

/// What happened in one lane.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Merged,
    Current,
    Skipped(String),
    Aborted(String),
}

pub fn run(cwd: &Utf8Path, name: &str, target: &Target<'_>) -> Result<Done> {
    let name = SessionName::parse(name)?;
    decide(&name, Cmd::Sync, None)?;
    let here = Here::find(cwd)?;
    let repo = Repo::load(&here)?;
    let lanes: Vec<&Lane> = match target {
        Target::Here => vec![repo.lane(&here.top)?],
        Target::Lane(p) => vec![repo.lane(p)?],
        Target::All => repo.lanes.iter().collect(),
    };
    repo.main_git().run(&["fetch", "--quiet", REMOTE])?;
    let base = format!("{REMOTE}/{DEFAULT_BRANCH}");
    let gate_busy = gate_round_runs();
    let mut partial = false;
    for lane in lanes {
        // One lane's error is named and the rest still run.
        let outcome = sync_one(lane, &base, gate_busy)
            .unwrap_or_else(|e| Outcome::Aborted(format!("error: {e}")));
        let text = match &outcome {
            Outcome::Merged => "merged".to_owned(),
            Outcome::Current => "already current".to_owned(),
            Outcome::Skipped(why) => {
                partial = true;
                format!("skipped: {why}")
            }
            Outcome::Aborted(why) => {
                partial = true;
                format!("aborted: {why}")
            }
        };
        println!("{} {}", lane.path, text);
    }
    Ok(if partial { Done::Partial } else { Done::All })
}

fn sync_one(lane: &Lane, base: &str, gate_busy: bool) -> Result<Outcome> {
    let git = lane.git();
    let Some(branch) = lane.branch.as_deref() else {
        return Ok(Outcome::Skipped("no branch".into()));
    };
    if lane.is_gate && gate_busy {
        return Ok(Outcome::Skipped("the gate's round runs".into()));
    }
    if let Some(op) = git.operation()? {
        return Ok(Outcome::Skipped(format!("a {op} is in progress")));
    }
    // Untracked files do not block a merge: git refuses to overwrite one, and an abort keeps them.
    if !git.is_clean(false)? {
        return Ok(Outcome::Skipped("uncommitted changes".into()));
    }
    if git.is_ancestor(base, "HEAD")? {
        return Ok(Outcome::Current);
    }
    if lane.is_main && branch != DEFAULT_BRANCH {
        return Ok(Outcome::Skipped(format!(
            "the main checkout is on {branch}"
        )));
    }
    // Main only ever fast-forwards, in whichever checkout holds it.
    if branch == DEFAULT_BRANCH {
        let out = git.output(&["merge", "--quiet", "--ff-only", "--no-autostash", base])?;
        return Ok(if out.status.success() {
            Outcome::Merged
        } else {
            Outcome::Aborted(first_line(&out))
        });
    }
    let out = git.output(&[
        "-c",
        "commit.gpgsign=false",
        "merge",
        "--quiet",
        "--no-edit",
        "--no-autostash",
        base,
    ])?;
    if out.status.success() {
        return Ok(Outcome::Merged);
    }
    let why = first_line(&out);
    if git.operation()?.is_some() {
        let abort = git.output(&["merge", "--abort"])?;
        if !abort.status.success() {
            return Ok(Outcome::Aborted(format!(
                "conflict, and merge --abort failed, so the lane is left mid-merge; fix it by hand ({why}; {})",
                first_line(&abort)
            )));
        }
        return Ok(Outcome::Aborted(format!("conflict, merge aborted ({why})")));
    }
    Ok(Outcome::Aborted(why))
}

fn first_line(out: &std::process::Output) -> String {
    let err = String::from_utf8_lossy(&out.stderr);
    let text = if err.trim().is_empty() {
        String::from_utf8_lossy(&out.stdout)
    } else {
        err
    };
    text.lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("git merge failed")
        .trim()
        .to_owned()
}
