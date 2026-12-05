//! `lane cut`: a new branch from `origin/main` for a builder, in a standing slot or in a new lane
//! that worktrunk makes. Every step reads the state first, so a second run after a lost reply or
//! a failed step picks up where the first one stopped.

use camino::{Utf8Path, Utf8PathBuf};

use crate::cmd::land::only_clean_merges;
use crate::cmd::{refuse_busy, refuse_open, refuse_unreachable};
use crate::declared::HyllaProgram;
use crate::lane_lock::hold_or_fail;
use crate::lanes::{Here, Lane, Repo, canonical, owner_of, set_owner};
use crate::machine::{BUILD_FILE, BUILD_PREFIX};
use crate::name::{BranchName, SessionName};
use crate::rules::{Cmd, Refusal, authorize};
use crate::wt::Wt;
use crate::{DEFAULT_BRANCH, Done, Error, REMOTE, Result};

pub struct Args<'a> {
    pub name: &'a str,
    pub builder: &'a str,
    pub branch: &'a str,
    pub slot: Option<&'a Utf8Path>,
}

pub fn run(cwd: &Utf8Path, args: &Args<'_>) -> Result<Done> {
    let name = SessionName::parse(args.name)?;
    authorize(&name, Cmd::Cut, None, &HyllaProgram)?;
    let builder = SessionName::parse(args.builder).map_err(|_| Refusal::BadBuilder)?;
    let branch = BranchName::parse(args.branch)?;
    let here = Here::find(cwd)?;
    if !here
        .git
        .test(&["check-ref-format", "--branch", branch.as_str()])?
    {
        return Err(Refusal::BadBranch.into());
    }
    let repo = Repo::load(&here)?;
    let main = repo.main_git();
    let b = branch.as_str();
    let base = format!("{REMOTE}/{DEFAULT_BRANCH}");

    if main.branch_exists(b)? {
        if let Some(owner) = owner_of(&main, b)?
            && owner != builder.as_str()
        {
            return Err(Refusal::BranchOwned {
                branch: b.into(),
                owner,
            }
            .into());
        }
        let Some(lane) = repo.lane_of_branch(b) else {
            return Err(Refusal::BranchExists { branch: b.into() }.into());
        };
        if lane.is_main || lane.is_gate {
            return Err(Refusal::GateOrMain.into());
        }
        if let Some(slot) = args.slot
            && canonical(slot) != lane.path
        {
            return Err(Refusal::BranchElsewhere {
                branch: b.into(),
                path: lane.path.clone(),
            }
            .into());
        }
        let path = lane.path.clone();
        if args.slot.is_none() {
            prepare_new_lane(&repo, b, &path)?;
        }
        return finish(&main, b, &builder, &path, "already cut, checked");
    }

    main.fetch(REMOTE)?;
    let path = match args.slot {
        Some(slot) => {
            let lane = repo.lane(slot)?;
            switch_slot(lane, b, &base)?;
            lane.path.clone()
        }
        None => {
            let wt = Wt::at(&repo.main);
            let approvals = wt.approvals()?;
            if !approvals.hooks_may_run() {
                return Err(Refusal::Unapproved {
                    state: approvals.state,
                }
                .into());
            }
            let made = canonical(&wt.switch_create(b, &base)?.path);
            prepare_new_lane(&repo, b, &made)?;
            made
        }
    };
    finish(&main, b, &builder, &path, "cut")
}

/// Starts `branch` at `base` in a standing slot that is clean and loses no commit.
fn switch_slot(lane: &Lane, branch: &str, base: &str) -> Result<()> {
    if lane.is_main || lane.is_gate {
        return Err(Refusal::GateOrMain.into());
    }
    let git = lane.git();
    let _hold = hold_or_fail(&git, &lane.path, "cut --slot")?;
    refuse_busy(&git)?;
    if !git.is_clean(true)? {
        return Err(Refusal::Dirty {
            path: lane.path.clone(),
        }
        .into());
    }
    refuse_unreachable(lane)?;
    // The switch rewrites files under anything still running in the slot.
    refuse_open(lane)?;
    if let Some(old) = &lane.branch {
        // After a landing the lane's head may add merges of main to what landed; those hold no
        // unlanded work. The line only reports: a failed merge-tree check reads as not clean.
        let state = if git.is_ancestor("HEAD", base)? {
            "is in"
        } else if only_clean_merges(&git, "HEAD", base).unwrap_or(false) {
            "adds only clean merges of"
        } else {
            "keeps commits not in"
        };
        println!("old branch {old} {state} {base}");
    }
    git.run(&["switch", "--quiet", "--no-track", "-c", branch, base])?;
    Ok(())
}

/// Checks the new lane's build folder and copies the main checkout's ignored files into it.
fn prepare_new_lane(repo: &Repo, branch: &str, path: &Utf8Path) -> Result<()> {
    let wt = Wt::at(&repo.main);
    if wt.approvals()?.has_hooks() {
        check_build_file(path)?;
    }
    let from = repo
        .lanes
        .iter()
        .find(|l| l.is_main)
        .and_then(|l| l.branch.clone())
        .ok_or_else(|| Error::Failed("the main checkout has no branch".into()))?;
    wt.copy_ignored(&from, branch)?;
    if !repo.main.join(".worktreeinclude").is_file() {
        eprintln!(
            "lane: warning: {} has no .worktreeinclude, so worktrunk copied nothing: the new lane has no node_modules or other ignored files",
            repo.main
        );
    }
    Ok(())
}

/// The folder name the worktrunk hook claims for a worktree: the prefix and the worktree's
/// folder name in lower case.
pub fn build_folder_name(worktree: &Utf8Path) -> Option<String> {
    worktree
        .file_name()
        .map(|n| format!("{BUILD_PREFIX}{}", n.to_ascii_lowercase()))
}

/// The build folder a lane's build file names.
pub fn build_folder(worktree: &Utf8Path) -> Result<Option<Utf8PathBuf>> {
    target_dir_in(&worktree.join(BUILD_FILE))
}

/// The `target-dir` a cargo settings file names; `None` when the file or the key is missing.
pub fn target_dir_in(file: &Utf8Path) -> Result<Option<Utf8PathBuf>> {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(Error::Io {
                what: format!("read {file}"),
                source,
            });
        }
    };
    #[derive(Default, serde::Deserialize)]
    struct Settings {
        #[serde(default)]
        build: Build,
    }
    #[derive(Default, serde::Deserialize)]
    struct Build {
        #[serde(rename = "target-dir")]
        target_dir: Option<Utf8PathBuf>,
    }
    let settings: Settings =
        toml::from_str(&text).map_err(|e| Error::Failed(format!("read {file}: {e}")))?;
    Ok(settings.build.target_dir)
}

pub(crate) fn check_build_file(worktree: &Utf8Path) -> Result<()> {
    let want = build_folder_name(worktree);
    let got = build_folder(worktree)?;
    let got_name = got.as_deref().and_then(Utf8Path::file_name);
    if want.is_none() || got_name != want.as_deref() {
        return Err(Error::Failed(format!(
            "{worktree}/{BUILD_FILE} names {got:?}, not a folder called {want:?}; the pre-start hook did not claim the lane's build folder"
        )));
    }
    Ok(())
}

fn finish(
    main: &crate::git::Git,
    branch: &str,
    builder: &SessionName,
    path: &Utf8Path,
    what: &str,
) -> Result<Done> {
    // A cut branch has no upstream: it lands only through a pull request.
    let merge_key = format!("branch.{branch}.merge");
    if main.test(&["config", "--local", "--get", &merge_key])? {
        main.run(&["branch", "--unset-upstream", branch])?;
    }
    if owner_of(main, branch)?.as_deref() != Some(builder.as_str()) {
        set_owner(main, branch, builder.as_str())?;
    }
    println!("{what} {branch} at {path} for {builder}");
    Ok(Done::All)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_unambiguous_build_target_registers_a_folder() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("cargo-build.toml");
        let file = Utf8Path::from_path(&path).expect("utf8");
        for (text, want) in [
            (
                "[build]\ntarget-dir = '/scratch/one'",
                Ok(Some("/scratch/one")),
            ),
            ("[other]\ntarget-dir = '/scratch/one'", Ok(None)),
            (
                "[build]\ntarget-dir = '/scratch/one'\ntarget-dir = '/scratch/two'",
                Err(()),
            ),
        ] {
            std::fs::write(file, text).expect("fixture");
            let result = target_dir_in(file);
            assert_eq!(
                result
                    .as_ref()
                    .map(|p| p.as_deref().map(Utf8Path::as_str))
                    .map_err(|_| ()),
                want,
                "{text}"
            );
        }
    }

    #[test]
    fn the_build_folder_follows_the_worktree_folder() {
        assert_eq!(
            build_folder_name(Utf8Path::new("/r/lanes/wt-feat-x")).as_deref(),
            Some("hylla-build-wt-feat-x")
        );
        assert_eq!(
            build_folder_name(Utf8Path::new("/r/lanes/wt-Mixed")).as_deref(),
            Some("hylla-build-wt-mixed")
        );
    }
}
