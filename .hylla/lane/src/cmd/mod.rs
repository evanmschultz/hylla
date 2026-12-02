//! One module per command. Each checks every rule before its first write.

pub mod commit;
pub mod cut;
pub mod free;
pub mod land;
pub mod own;
pub mod prepare;
pub mod release;
pub mod status;
pub mod sync;

use std::process::Command;

use camino::{Utf8Path, Utf8PathBuf};

use crate::cmd::cut::build_folder;
use crate::git::{drop_redirects, failure};
use crate::lanes::Lane;
use crate::machine::{BUILD_SIBLINGS, LSOF};
use crate::rules::Refusal;
use crate::{Error, Result};

/// Refuses a lane that is in the middle of a merge, cherry-pick, revert, rebase or bisect.
pub fn refuse_busy(lane_git: &crate::git::Git) -> Result<()> {
    if let Some(op) = lane_git.operation()? {
        return Err(Refusal::Busy {
            path: lane_git.dir().to_owned(),
            op,
        }
        .into());
    }
    Ok(())
}

/// Refuses a lane whose HEAD no branch reaches, since moving HEAD away would lose its commits.
pub fn refuse_unreachable(lane: &Lane) -> Result<()> {
    if !lane.git().head_is_reachable()? {
        return Err(Refusal::Unreachable {
            path: lane.path.clone(),
        }
        .into());
    }
    Ok(())
}

/// Refuses a lane where lsof finds a file open in it or in its build folders.
pub fn refuse_open(lane: &Lane) -> Result<()> {
    let mut watched = vec![lane.path.clone()];
    if let Some(folder) = build_folder(&lane.path)? {
        for sibling in BUILD_SIBLINGS {
            watched.push(Utf8PathBuf::from(format!("{folder}{sibling}")));
        }
        watched.push(folder);
    }
    for dir in watched.iter().filter(|d| d.is_dir()) {
        if has_open_files(dir)? {
            return Err(Refusal::InUse { path: dir.clone() }.into());
        }
    }
    Ok(())
}

/// True when lsof finds a file open under `dir`. Exit 0, or any listed file, means open; exit 1
/// with nothing listed means free; anything else is a failure, so a broken lsof never reads as
/// free.
pub(crate) fn has_open_files(dir: &Utf8Path) -> Result<bool> {
    let mut cmd = Command::new(LSOF);
    drop_redirects(&mut cmd);
    let args = ["+D", dir.as_str()];
    let out = cmd.args(args).output().map_err(|source| Error::Spawn {
        program: LSOF.into(),
        source,
    })?;
    match out.status.code() {
        Some(1) if out.stdout.is_empty() => Ok(false),
        Some(0 | 1) => Ok(true),
        _ => Err(failure(LSOF, dir, &args, &out)),
    }
}

/// Joins up to five names for a refusal text, noting how many more there are.
pub fn few(names: &[String]) -> String {
    let shown: Vec<&str> = names.iter().take(5).map(String::as_str).collect();
    let mut text = shown.join(", ");
    if names.len() > 5 {
        text.push_str(&format!(" and {} more", names.len() - 5));
    }
    text
}
