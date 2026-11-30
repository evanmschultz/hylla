//! A lane's recorded owner, read from git at the moment a notice of the lane's run is written.
//!
//! The `lane` tool records a branch's owner as the git config variable
//! `branch.<branch>.hyllaowner` of the repository, which every worktree shares. A folder's branch
//! changes, so each read takes the branch the folder has now and then that branch's owner, and
//! nothing is kept between reads. The read runs `git` twice in the folder, with no `GIT_DIR` or
//! `GIT_WORK_TREE` from the service's environment and no search above the folder itself.

use std::path::Path;
use std::process::{Command, Stdio};

use super::request::valid_holder;

/// The `lane` tool's key under `branch.<branch>`.
const OWNER_KEY: &str = "hyllaowner";

/// The owner recorded for the branch `checkout` has now. `None` when the folder has a detached
/// head or is no git checkout, when no owner is recorded, when the recorded name is no valid
/// session name, or when git fails.
pub fn owner(checkout: &Path) -> Option<String> {
    let head = git(checkout, &["symbolic-ref", "--quiet", "HEAD"])?;
    let branch = head.strip_prefix("refs/heads/")?;
    let var = format!("branch.{branch}.{OWNER_KEY}");
    let owner = git(checkout, &["config", "--local", "--get", &var])?;
    valid_holder(&owner).then_some(owner)
}

/// What `git -C checkout args` prints, its last newline cut, when it exits 0.
fn git(checkout: &Path, args: &[&str]) -> Option<String> {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(checkout)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    if let Some(parent) = checkout.parent() {
        command.env("GIT_CEILING_DIRECTORIES", parent);
    }
    let out = command.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    Some(text.strip_suffix('\n').unwrap_or(&text).to_owned())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Runs `git -C dir args` with no global or system config, and fails the test if git does.
    pub(crate) fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?} in {}: {out:?}",
            dir.display()
        );
    }

    /// Makes `dir` a git checkout whose head is branch `branch`, which has no commit yet.
    pub(crate) fn checkout_on(dir: &Path, branch: &str) {
        std::fs::create_dir_all(dir).unwrap();
        git(dir, &["init", "--quiet", "--initial-branch", branch]);
    }

    /// Moves the head of the checkout in `dir` to branch `branch`, as a switch does.
    pub(crate) fn switch_to(dir: &Path, branch: &str) {
        git(
            dir,
            &["symbolic-ref", "HEAD", &format!("refs/heads/{branch}")],
        );
    }

    /// Records `owner` as the owner of `branch`, as `lane own` does.
    pub(crate) fn own(dir: &Path, branch: &str, owner: &str) {
        let var = format!("branch.{branch}.{OWNER_KEY}");
        git(dir, &["config", "--local", &var, owner]);
    }

    #[test]
    fn the_owner_is_that_of_the_branch_the_folder_has_at_each_read() {
        let tmp = tempfile::tempdir().unwrap();
        let lane = tmp.path().join("wt-ada");
        checkout_on(&lane, "piece-1");
        assert_eq!(owner(&lane), None, "no owner is recorded yet");
        own(&lane, "piece-1", "builder-1");
        own(&lane, "piece-2", "builder-2");
        assert_eq!(owner(&lane).as_deref(), Some("builder-1"));
        switch_to(&lane, "piece-2");
        assert_eq!(owner(&lane).as_deref(), Some("builder-2"));
    }

    #[test]
    fn a_detached_head_a_bad_name_or_no_checkout_has_no_owner() {
        let tmp = tempfile::tempdir().unwrap();
        let lane = tmp.path().join("wt-ada");
        checkout_on(&lane, "piece-1");
        own(&lane, "piece-1", "not a name");
        assert_eq!(owner(&lane), None, "a name with spaces is no session name");
        own(&lane, "piece-1", "builder-1");
        git(
            &lane,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                "one",
            ],
        );
        git(&lane, &["switch", "--quiet", "--detach"]);
        assert_eq!(owner(&lane), None, "a detached head names no branch");
        let plain = tmp.path().join("wt-bo");
        std::fs::create_dir_all(&plain).unwrap();
        assert_eq!(owner(&plain), None, "a folder that is no checkout");
        assert_eq!(
            owner(&tmp.path().join("gone")),
            None,
            "a folder that is gone"
        );
    }
}
