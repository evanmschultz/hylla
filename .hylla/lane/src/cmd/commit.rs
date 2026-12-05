//! `lane commit`: one commit, with one subject line and nothing else, in the caller's own lane;
//! or, for a session whose declared agent type is orch, the merge commit that finishes a merge `lane sync --keep-conflict` left.

use camino::Utf8Path;

use crate::cmd::few;
use crate::declared::HyllaProgram;
use crate::lane_lock::hold_or_fail;
use crate::lanes::{Here, Repo, lane_relative, owner_of};
use crate::name::SessionName;
use crate::rules::{Cmd, Refusal, authorize};
use crate::subject::check_subject;
use crate::{DEFAULT_BRANCH, Done, Error, REMOTE, Result};

pub struct Args<'a> {
    pub name: &'a str,
    pub subject: &'a str,
    pub paths: &'a [String],
}

/// Makes the commit, or finds the one a lost reply made, and hands back its id.
pub fn run(cwd: &Utf8Path, args: &Args<'_>) -> Result<(Done, String)> {
    let name = SessionName::parse(args.name)?;
    check_subject(args.subject)?;
    let here = Here::find(cwd)?;
    let git = &here.git;
    let branch = git.branch()?.ok_or(Refusal::Detached)?;
    if branch == DEFAULT_BRANCH {
        return Err(Refusal::OnMain.into());
    }
    let repo = Repo::load(&here)?;
    if here.top == repo.main {
        return Err(Refusal::OnMain.into());
    }
    authorize(
        &name,
        Cmd::Commit,
        owner_of(git, &branch)?.as_deref(),
        &HyllaProgram,
    )?;
    let _hold = hold_or_fail(git, &here.top, "commit")?;
    match git.operation()? {
        Some("merge") => {
            return Err(Refusal::MergeInProgress {
                path: here.top.clone(),
            }
            .into());
        }
        Some(op) => {
            return Err(Refusal::Busy {
                path: here.top.clone(),
                op,
            }
            .into());
        }
        None => {}
    }
    let named: Vec<String> = args
        .paths
        .iter()
        .map(|p| lane_relative(&here.top, cwd, p))
        .collect::<std::result::Result<_, _>>()?;

    let staged = git.run_z(&["diff", "--cached", "--no-renames", "--name-only", "-z"])?;
    if !named.is_empty() {
        let foreign: Vec<String> = staged
            .iter()
            .filter(|s| !named.iter().any(|n| covers(n, s)))
            .cloned()
            .collect();
        if !foreign.is_empty() {
            return Err(Refusal::ForeignStaged {
                paths: few(&foreign),
            }
            .into());
        }
    }

    if named.is_empty() {
        let untracked = git.run_z(&["ls-files", "--others", "--exclude-standard", "-z"])?;
        if !untracked.is_empty() {
            return Err(Refusal::Untracked {
                paths: few(&untracked),
            }
            .into());
        }
        git.run(&["add", "--update"])?;
    } else {
        let mut argv = vec!["add", "--"];
        argv.extend(named.iter().map(String::as_str));
        git.run(&argv)?;
    }

    if !git.test(&["diff", "--cached", "--quiet"])? {
        return commit(git, args.subject);
    }
    // Nothing staged: a retry after a lost reply finds its own commit at HEAD. A commit that
    // came in from main is not this lane's own, even with the same subject.
    let base = format!("{REMOTE}/{DEFAULT_BRANCH}");
    if message_of(git, "HEAD")? == format!("{}\n", args.subject)
        && !git.is_ancestor("HEAD", &base)?
    {
        println!("already committed {}", one_line(git)?);
        return Ok((Done::All, git.head()?));
    }
    Err(Refusal::NothingStaged.into())
}

/// Concludes the merge in progress in the lane at `cwd` with git's own merge message, once no
/// path is left unmerged. Hands back the merge commit.
pub fn conclude(cwd: &Utf8Path, name: &str) -> Result<(Done, String)> {
    let name = SessionName::parse(name)?;
    authorize(&name, Cmd::ConcludeMerge, None, &HyllaProgram)?;
    let here = Here::find(cwd)?;
    let git = &here.git;
    let branch = git.branch()?.ok_or(Refusal::Detached)?;
    if branch == DEFAULT_BRANCH {
        return Err(Refusal::OnMain.into());
    }
    let repo = Repo::load(&here)?;
    if here.top == repo.main {
        return Err(Refusal::OnMain.into());
    }
    let _hold = hold_or_fail(git, &here.top, "commit --conclude-merge")?;
    if git.operation()? != Some("merge") {
        return Err(Refusal::NoMerge {
            path: here.top.clone(),
        }
        .into());
    }
    let unmerged = unmerged(git)?;
    if !unmerged.is_empty() {
        return Err(Refusal::Unmerged {
            paths: few(&unmerged),
        }
        .into());
    }
    let before = git.head()?;
    let merged = git
        .run(&["rev-parse", "--verify", "MERGE_HEAD"])?
        .trim()
        .to_owned();
    // Strip drops the commented conflict list git writes into its merge message.
    git.run(&[
        "-c",
        "commit.gpgsign=false",
        "commit",
        "--quiet",
        "--no-edit",
        "--cleanup=strip",
    ])?;
    let after = git.head()?;
    let parents = git.run(&["rev-list", "--parents", "--max-count=1", "HEAD"])?;
    let parents: Vec<&str> = parents.split_whitespace().skip(1).collect();
    if parents != [before.as_str(), merged.as_str()] {
        return Err(Error::Failed(format!(
            "commit {after} is not the merge of {merged} into {before}: a hook or config changed it; leave it, do not amend, and ask your orch"
        )));
    }
    println!("{}", one_line(git)?);
    Ok((Done::All, after))
}

/// The paths git still lists as unmerged, each once.
pub fn unmerged(git: &crate::git::Git) -> Result<Vec<String>> {
    git.run_z(&["diff", "--name-only", "--diff-filter=U", "-z"])
}

/// True when the named path `n` (relative to the lane) is `s` or a folder holding it.
fn covers(n: &str, s: &str) -> bool {
    n == "." || n == s || s.strip_prefix(n).is_some_and(|rest| rest.starts_with('/'))
}

fn commit(git: &crate::git::Git, subject: &str) -> Result<(Done, String)> {
    let before = git.head()?;
    let message = format!("--message={subject}");
    git.run(&[
        "-c",
        "commit.gpgsign=false",
        "commit",
        "--quiet",
        "--no-edit",
        "--cleanup=verbatim",
        &message,
    ])?;
    let after = git.head()?;
    let parents = git.run(&["rev-list", "--parents", "--max-count=1", "HEAD"])?;
    let parents: Vec<&str> = parents.split_whitespace().skip(1).collect();
    let body = message_of(git, "HEAD")?;
    if parents != [before.as_str()] || body != format!("{subject}\n") {
        return Err(Error::Failed(format!(
            "commit {after} is not one subject on top of {before}: a hook or config changed it; leave it, do not amend, and ask your orch"
        )));
    }
    println!("{}", one_line(git)?);
    Ok((Done::All, after))
}

/// The raw message of `rev`: the commit object's text after its header.
fn message_of(git: &crate::git::Git, rev: &str) -> Result<String> {
    let raw = git.run(&["cat-file", "commit", rev])?;
    Ok(raw
        .split_once("\n\n")
        .map(|(_, m)| m.to_owned())
        .unwrap_or_default())
}

fn one_line(git: &crate::git::Git) -> Result<String> {
    Ok(git
        .run(&["log", "-1", "--format=%H %s", "HEAD"])?
        .trim()
        .to_owned())
}

#[cfg(test)]
mod tests {
    use super::covers;

    #[test]
    fn a_named_folder_covers_its_files_only() {
        assert!(covers("src", "src/a.rs"));
        assert!(covers("src/a.rs", "src/a.rs"));
        assert!(covers(".", "x"));
        assert!(!covers("src", "srcx/a.rs"));
        assert!(!covers("src/a.rs", "src/b.rs"));
    }
}
