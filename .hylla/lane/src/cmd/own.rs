//! `lane own`: records who owns a lane, for a lane cut before owners were recorded.

use camino::Utf8Path;

use crate::declared::HyllaProgram;
use crate::lanes::{Here, Repo, set_owner};
use crate::name::SessionName;
use crate::rules::{Cmd, Refusal, authorize};
use crate::{Done, Result};

pub fn run(cwd: &Utf8Path, name: &str, builder: &str, path: &Utf8Path) -> Result<Done> {
    let name = SessionName::parse(name)?;
    authorize(&name, Cmd::Own, None, &HyllaProgram)?;
    let builder = SessionName::parse(builder).map_err(|_| Refusal::BadBuilder)?;
    let here = Here::find(cwd)?;
    let repo = Repo::load(&here)?;
    let lane = repo.lane(path)?;
    if lane.is_main {
        return Err(Refusal::OnMain.into());
    }
    if lane.is_gate {
        return Err(Refusal::GateOrMain.into());
    }
    let branch = lane.branch.as_deref().ok_or(Refusal::Detached)?;
    set_owner(&repo.main_git(), branch, builder.as_str())?;
    println!("{branch} at {} is owned by {builder}", lane.path);
    Ok(Done::All)
}
