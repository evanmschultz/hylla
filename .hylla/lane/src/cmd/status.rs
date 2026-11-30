//! `lane status`: each lane, its branch, its owner and whether it is clean. Reads only.

use camino::Utf8Path;

use crate::lanes::{Here, Repo, owners};
use crate::{Done, Result};

pub fn run(cwd: &Utf8Path) -> Result<Done> {
    let here = Here::find(cwd)?;
    let repo = Repo::load(&here)?;
    let mut owners = owners(&repo.main_git())?;
    for lane in &repo.lanes {
        let branch = lane.branch.as_deref().unwrap_or("(detached)");
        let owner = lane
            .branch
            .as_deref()
            .and_then(|b| owners.remove(b))
            .unwrap_or_else(|| "-".into());
        let state = if lane.clean { "clean" } else { "dirty" };
        let mut role = String::new();
        if lane.is_main {
            role.push_str(" main");
        }
        if lane.is_gate {
            role.push_str(" gate");
        }
        println!("{}  {branch}  {owner}  {state}{role}", lane.path);
    }
    for (branch, owner) in owners {
        println!("owner record with no lane: {branch}  {owner}");
    }
    Ok(Done::All)
}
