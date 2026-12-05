//! `lane free`: frees the build output of a lane whose branch landed, as `lane land` does after
//! its merge, for a lane an orch names by hand.

use camino::Utf8Path;

use crate::cmd::land::only_clean_merges;
use crate::declared::HyllaProgram;
use crate::free::{POLICY, RealEdge, Scope, free_lane};
use crate::lane_lock::hold_or_fail;
use crate::lanes::{Here, Repo};
use crate::name::SessionName;
use crate::rules::{Cmd, Refusal, authorize};
use crate::{DEFAULT_BRANCH, Done, REMOTE, Result};

pub fn run(cwd: &Utf8Path, name: &str, path: &Utf8Path) -> Result<Done> {
    let name = SessionName::parse(name)?;
    authorize(&name, Cmd::Free, None, &HyllaProgram)?;
    let here = Here::find(cwd)?;
    let repo = Repo::load(&here)?;
    let lane = repo.lane(path)?;
    if lane.is_main || lane.is_gate {
        return Err(Refusal::FreeGateOrMain.into());
    }
    let git = lane.git();
    let _hold = hold_or_fail(&git, &lane.path, "free")?;
    // Untracked files count, as for lane release: what is not committed has not landed.
    if !git.is_clean(true)? {
        return Err(Refusal::Dirty {
            path: lane.path.clone(),
        }
        .into());
    }
    repo.main_git().fetch(REMOTE)?;
    let base = format!("{REMOTE}/{DEFAULT_BRANCH}");
    // A head that adds only clean merges of main to what landed holds no work main lacks.
    if !git.is_ancestor("HEAD", &base)? && !only_clean_merges(&git, "HEAD", &base)? {
        return Err(Refusal::NotLanded {
            path: lane.path.clone(),
        }
        .into());
    }
    let scope = match Scope::read(&repo.main_git(), &lane.path) {
        Ok(scope) => scope,
        Err(e) => {
            println!("build output: nothing freed: {e}");
            return Ok(Done::Partial);
        }
    };
    let lines = free_lane(
        &RealEdge {
            main: &repo.main,
            worker: Some((&_hold, &scope)),
        },
        POLICY,
        &scope,
    );
    let mut done = Done::All;
    for line in lines {
        println!("{}", line.text);
        if line.left {
            done = Done::Partial;
        }
    }
    Ok(done)
}
