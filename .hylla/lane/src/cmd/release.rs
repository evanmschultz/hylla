//! `lane release`: removes a lane through worktrunk once nothing in it or its build folders is
//! open and nothing in it would be lost.

use camino::Utf8Path;

use crate::cmd::{refuse_busy, refuse_open, refuse_unreachable};
use crate::declared::HyllaProgram;
use crate::lane_lock::hold_or_fail;
use crate::lanes::{Here, Repo, clear_owner, owner_of};
use crate::name::SessionName;
use crate::rules::{Cmd, Refusal, authorize};
use crate::wt::Wt;
use crate::{Done, Result};

pub fn run(cwd: &Utf8Path, name: &str, path: &Utf8Path) -> Result<Done> {
    let name = SessionName::parse(name)?;
    authorize(&name, Cmd::Release, None, &HyllaProgram)?;
    let here = Here::find(cwd)?;
    let repo = Repo::load(&here)?;
    let lane = repo.lane(path)?;
    if lane.is_main || lane.is_gate {
        return Err(Refusal::GateOrMain.into());
    }
    let git = lane.git();
    // Held until the lane is gone, so no other lane command writes in it meanwhile.
    let _hold = hold_or_fail(&git, &lane.path, "release")?;
    refuse_busy(&git)?;
    // Untracked files count: worktrunk removes them with the worktree.
    if !git.is_clean(true)? {
        return Err(Refusal::Dirty {
            path: lane.path.clone(),
        }
        .into());
    }
    refuse_unreachable(lane)?;
    refuse_open(lane)?;
    let wt = Wt::at(&repo.main);
    let approvals = wt.approvals()?;
    if !approvals.hooks_may_run() {
        return Err(Refusal::Unapproved {
            state: approvals.state,
        }
        .into());
    }
    let main = repo.main_git();
    let removed = wt.remove(&lane.path)?;
    for r in &removed {
        println!(
            "removed {} branch {} {}",
            r.path.as_deref().map_or("?", Utf8Path::as_str),
            r.branch.as_deref().unwrap_or("-"),
            r.branch_outcome
        );
        if let Some(b) = r.branch.as_deref()
            && r.branch_outcome == "deleted"
            && !main.branch_exists(b)?
            && owner_of(&main, b)?.is_some()
        {
            clear_owner(&main, b)?;
        }
    }
    Ok(Done::All)
}
