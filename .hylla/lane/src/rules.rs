//! The role table and every refusal's text. Pure: no git, no file system.

use camino::Utf8PathBuf;

use crate::name::SessionName;

/// The commands the role table judges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmd {
    Status,
    Commit,
    Cut,
    Own,
    Sync,
    Release,
    Land,
    Free,
    Prepare,
    /// `commit --conclude-merge`: finishing a merge is orch work, unlike a builder's commit.
    ConcludeMerge,
}

impl Cmd {
    pub fn word(self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Commit => "commit",
            Self::Cut => "cut",
            Self::Own => "own",
            Self::Sync => "sync",
            Self::Release => "release",
            Self::Land => "land",
            Self::Free => "free",
            Self::Prepare => "prepare",
            Self::ConcludeMerge => "commit --conclude-merge",
        }
    }
}

/// Who may run `cmd`. `owner` is the recorded owner of the lane's branch; only `commit` reads it.
///
/// Any orch may run every command on any worktree. Anyone else may read with `status`, and may
/// `commit` only in a lane recorded as theirs.
pub fn decide(name: &SessionName, cmd: Cmd, owner: Option<&str>) -> Result<(), Refusal> {
    if name.is_orch() {
        return Ok(());
    }
    match cmd {
        Cmd::Status => Ok(()),
        Cmd::Commit => match owner {
            Some(o) if o == name.as_str() => Ok(()),
            Some(o) => Err(Refusal::NotYours {
                owner: o.to_owned(),
            }),
            None => Err(Refusal::NoOwner),
        },
        Cmd::Cut
        | Cmd::Own
        | Cmd::Sync
        | Cmd::Release
        | Cmd::Land
        | Cmd::Free
        | Cmd::Prepare
        | Cmd::ConcludeMerge => Err(Refusal::OrchOnly { cmd: cmd.word() }),
    }
}

/// A refusal by a rule. Each text is one sentence that says what to do instead.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("Pass your board session name with --as, like orch2 or astra5c.")]
    BadName,
    #[error("Pass the builder's board session name with --for, like astra5c.")]
    BadBuilder,
    #[error(
        "{0}; write one lowercase conventional subject, like fix(board): the move keeps its rank."
    )]
    BadSubject(&'static str),
    #[error("Pick a branch name of lowercase letters, digits, - and /, not main or HEAD.")]
    BadBranch,
    #[error("Only an orch may run lane {cmd}; ask your orch on the piece's card.")]
    OrchOnly { cmd: &'static str },
    #[error("This lane belongs to {owner}; commit only in your own lane, or ask your orch.")]
    NotYours { owner: String },
    #[error("No owner is recorded for this lane; ask your orch to run lane own.")]
    NoOwner,
    #[error("Commits never go on main or in the main checkout; ask your orch for a branch.")]
    OnMain,
    #[error("This lane has no branch; ask your orch to cut one.")]
    Detached,
    #[error("Run lane inside a worktree of the repository.")]
    NotInWorktree,
    #[error("Nothing to commit; change a file or name the right paths.")]
    NothingStaged,
    #[error("Files you did not name are staged ({paths}); name them too or ask your orch.")]
    ForeignStaged { paths: String },
    #[error("Untracked files are not staged ({paths}); name them to commit them.")]
    Untracked { paths: String },
    #[error(
        "{path} must stay inside this lane, with no parent step (..); name a path in the lane."
    )]
    BadPath { path: String },
    #[error("{path} has uncommitted changes; commit or clear them first.")]
    Dirty { path: Utf8PathBuf },
    #[error("{path} is in the middle of a {op}; finish or abort it first.")]
    Busy { path: Utf8PathBuf, op: &'static str },
    #[error(
        "{path} is in the middle of a merge; an orch finishes it with lane commit --conclude-merge, or aborts it with git merge --abort."
    )]
    MergeInProgress { path: Utf8PathBuf },
    #[error(
        "No merge is in progress in {path}; lane commit --conclude-merge only finishes a merge that lane sync --keep-conflict left."
    )]
    NoMerge { path: Utf8PathBuf },
    #[error(
        "Conflicts are still unresolved in {paths}; resolve each file, stage it with git add, then run lane commit --conclude-merge again."
    )]
    Unmerged { paths: String },
    #[error(
        "Worktrunk hooks are {state}; ask the developer to approve them with wt config approvals add."
    )]
    Unapproved { state: String },
    #[error(
        "lane never releases or reuses the main checkout or the gate checkout; name another lane."
    )]
    GateOrMain,
    #[error("Files are open in {path}; stop what runs there first.")]
    InUse { path: Utf8PathBuf },
    #[error("{branch} already exists and has no lane; pick a new name.")]
    BranchExists { branch: String },
    #[error("{branch} is already cut for {owner}; pick a new name or run lane own.")]
    BranchOwned { branch: String, owner: String },
    #[error("{branch} is already checked out at {path}; name that slot or pick a new name.")]
    BranchElsewhere { branch: String, path: Utf8PathBuf },
    #[error("{path} is not a worktree git lists; name a lane by its absolute path.")]
    NotALane { path: String },
    #[error("{path} holds commits no branch reaches; give them a branch first.")]
    Unreachable { path: Utf8PathBuf },
    #[error(
        "{path} holds commits origin/main lacks, so its build output stays; land them first, then run lane free again."
    )]
    NotLanded { path: Utf8PathBuf },
    #[error(
        "lane never frees the main checkout's or the gate checkout's build output; name another lane."
    )]
    FreeGateOrMain,
    #[error(
        "lane prepare never writes the main checkout's or the gate checkout's build settings, which are kept by hand; name another worktree."
    )]
    PrepareGateOrMain,
    #[error(
        "{path}/.config/wt.toml differs from the main checkout's, so its hooks are not the approved ones; make it match main's, then run lane prepare again."
    )]
    HooksDiffer { path: Utf8PathBuf },
    #[error(
        "{head} has no gate proof ({reason}); prove this exact commit, then run lane land again."
    )]
    NoGateProof { head: String, reason: String },
    #[error(
        "{head} is not docs or rules only ({reason}); land it after a gate round, without --docs-only."
    )]
    NotDocsOnly { head: String, reason: String },
    #[error(
        "{head} is not the install script alone ({reason}); land it by the route its other paths take, without --install-script."
    )]
    NotInstallScript { head: String, reason: String },
    #[error(
        "{head} is not tooling only ({reason}); land it after a gate round, without --tooling."
    )]
    NotTooling { head: String, reason: String },
    #[error(
        "{head} has no passing hosted gate ({reason}); do what it names, then run lane land again."
    )]
    NotHosted { head: String, reason: String },
    #[error(
        "the pushed head {head} is refused by the hosted proof ({reason}); nothing was pushed: do what the reason names, or push the lane's head and judge it with lane land --hosted --push-head."
    )]
    PushedHeadNotHosted { head: String, reason: String },
    #[error(
        "pull request #{number} for the pushed head {head} was closed; nothing was pushed: reopen it on GitHub if it should land, or push the lane's head to a new pull request with lane land --hosted --push-head."
    )]
    PushedHeadClosed { head: String, number: u64 },
    #[error(
        "the pushed head {head} is green but GitHub cannot merge it into main (conflicts); nothing was pushed: the lane's head {local} holds main merged in, and lane land --hosted --push-head pushes it, which starts a new hosted run."
    )]
    PushedHeadConflicts { head: String, local: String },
    #[error(
        "the pushed head {head} is green but GitHub cannot merge it into main (conflicts), and the lane's head {local} does not hold the newest main; nothing was pushed: merge main into the lane (lane sync --as <your name> --lane {lane}), then run lane land --hosted --push-head."
    )]
    PushedHeadConflictsBehindMain {
        head: String,
        local: String,
        lane: String,
    },
    #[error(
        "the lane's head {local} holds commits newer than the pushed head {head}, whose hosted gate {state}; nothing was pushed: lane land --hosted --pushed-head lands the pushed head as it is and leaves the lane's newer commits unpushed, and lane land --hosted --push-head pushes the lane's head, which cancels the pushed head's run."
    )]
    AheadOfPushedHead {
        head: String,
        local: String,
        state: String,
    },
    #[error(
        "the lane's head {head}, pushed as --push-head asked, has no passing hosted gate ({reason}); do what the reason names, then run lane land --hosted again."
    )]
    PushedLaneHeadNotHosted { head: String, reason: String },
    #[error(
        "origin's {branch} holds no commit the lane's head is ahead of, so --pushed-head has nothing to land; run lane land --hosted without it."
    )]
    NoPushedHead { branch: String },
    #[error(
        "{found}; nothing was pushed: after git fetch origin, read origin's commits with git log --oneline {local}..origin/{branch}, then merge them into the lane if they belong or land the lane from a new branch, and never force a push."
    )]
    RemoteDiverged {
        branch: String,
        local: String,
        found: String,
    },
    #[error(
        "Pull request #{number} from this lane's branch targets {base}, not main, and lane land lands only into main; retarget it to main or close it on GitHub, then run lane land again."
    )]
    PrNotMain { number: u64, base: String },
    #[error(
        "Pull request #{number} shows head {shown}; wait until GitHub shows this lane's HEAD, then run lane land again."
    )]
    PrHeadMoved { number: u64, shown: String },
    #[error(
        "Pull request #{number} for this commit was closed; reopen it on GitHub if it should land, then run lane land again."
    )]
    PrClosed { number: u64 },
    #[error(
        "{count} open pull requests come from {branch}; close all but one on GitHub, then run lane land again."
    )]
    PrSeveral { branch: String, count: usize },
    #[error(
        "origin/main moved during the proof, or GitHub shows another tip of main than the one just proven; run lane land again."
    )]
    BaseMoved,
    #[error(
        "main has moved in {moved} since {head}, and gate never ran that with this change; merge main into the lane (lane sync --as <your name> --lane {lane}), then run lane land --hosted --push-head, which pushes the lane's head, and land when gate is green on it."
    )]
    MainMovedInReach {
        head: String,
        moved: String,
        lane: String,
    },
    #[error(
        "main has moved in {moved} since {head}, and gate never ran that with this change; the lane's head {local} holds main, so run lane land --hosted --push-head, which pushes it, and land when gate is green on it."
    )]
    MainMovedLaneHolds {
        head: String,
        moved: String,
        local: String,
    },
    #[error(
        "main has moved in {moved} since {head}, which is xtask or a tool this change changes too; merge main into the lane (lane sync --as <your name> --lane {lane}), run lint and the tool's own tests on the new head, then run lane land --tooling again."
    )]
    MainMovedUnderTool {
        head: String,
        moved: String,
        lane: String,
    },
    #[error(
        "The main checkout {why}; it runs the proof, so put it on main at or behind origin/main with no tracked change and no untracked file under xtask, .hylla/launcher, crates or .cargo, then run lane land again."
    )]
    MainNotReady { why: String },
    #[error(
        "The gate's round runs, and the install script waits for a running round to end; run lane land --install-script again after it."
    )]
    InstallScriptWaits,
    #[error("A batch lands two or more lanes; for one lane, run lane land --hosted in that lane.")]
    BatchOfOne,
    #[error("{lane} cannot go in a batch: {why}; nothing was pushed or opened.")]
    BatchLaneNotReady { lane: String, why: String },
    #[error(
        "pull request #{number} conflicts with {other} in {files}; nothing was pushed or opened: leave one of them out of the batch, or land them one at a time."
    )]
    BatchConflict {
        number: u64,
        other: String,
        files: String,
    },
    #[error(
        "batch pull request #{number} for {numbers} has no passing hosted gate ({reason}); nothing landed; run the failed job again on GitHub if it failed before our code ran, or drop the batch with: {drop}, then land them one at a time to find the one at fault."
    )]
    BatchRed {
        number: u64,
        numbers: String,
        reason: String,
        drop: String,
    },
    #[error(
        "batch pull request #{number} for {numbers} was closed while its branch is still on origin; nothing landed; remove the branch with: {drop}, then run this command again."
    )]
    BatchClosed {
        number: u64,
        numbers: String,
        drop: String,
    },
    #[error(
        "origin's batch branch {branch} does not hold this batch: {why}; nothing landed; remove it with: {drop}, then run this command again."
    )]
    BatchBranchForeign {
        branch: String,
        why: String,
        drop: String,
    },
}

impl Refusal {
    /// The variant's name, as the log names a refusal. One exhaustive match, so a new variant
    /// cannot be missed.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::BadName => "BadName",
            Self::BadBuilder => "BadBuilder",
            Self::BadSubject(_) => "BadSubject",
            Self::BadBranch => "BadBranch",
            Self::OrchOnly { .. } => "OrchOnly",
            Self::NotYours { .. } => "NotYours",
            Self::NoOwner => "NoOwner",
            Self::OnMain => "OnMain",
            Self::Detached => "Detached",
            Self::NotInWorktree => "NotInWorktree",
            Self::NothingStaged => "NothingStaged",
            Self::ForeignStaged { .. } => "ForeignStaged",
            Self::Untracked { .. } => "Untracked",
            Self::BadPath { .. } => "BadPath",
            Self::Dirty { .. } => "Dirty",
            Self::Busy { .. } => "Busy",
            Self::MergeInProgress { .. } => "MergeInProgress",
            Self::NoMerge { .. } => "NoMerge",
            Self::Unmerged { .. } => "Unmerged",
            Self::Unapproved { .. } => "Unapproved",
            Self::GateOrMain => "GateOrMain",
            Self::InUse { .. } => "InUse",
            Self::BranchExists { .. } => "BranchExists",
            Self::BranchOwned { .. } => "BranchOwned",
            Self::BranchElsewhere { .. } => "BranchElsewhere",
            Self::NotALane { .. } => "NotALane",
            Self::Unreachable { .. } => "Unreachable",
            Self::NotLanded { .. } => "NotLanded",
            Self::FreeGateOrMain => "FreeGateOrMain",
            Self::PrepareGateOrMain => "PrepareGateOrMain",
            Self::HooksDiffer { .. } => "HooksDiffer",
            Self::NoGateProof { .. } => "NoGateProof",
            Self::NotDocsOnly { .. } => "NotDocsOnly",
            Self::NotInstallScript { .. } => "NotInstallScript",
            Self::NotTooling { .. } => "NotTooling",
            Self::NotHosted { .. } => "NotHosted",
            Self::PushedHeadNotHosted { .. } => "PushedHeadNotHosted",
            Self::PushedHeadClosed { .. } => "PushedHeadClosed",
            Self::PushedHeadConflicts { .. } => "PushedHeadConflicts",
            Self::PushedHeadConflictsBehindMain { .. } => "PushedHeadConflictsBehindMain",
            Self::AheadOfPushedHead { .. } => "AheadOfPushedHead",
            Self::PushedLaneHeadNotHosted { .. } => "PushedLaneHeadNotHosted",
            Self::NoPushedHead { .. } => "NoPushedHead",
            Self::RemoteDiverged { .. } => "RemoteDiverged",
            Self::PrNotMain { .. } => "PrNotMain",
            Self::PrHeadMoved { .. } => "PrHeadMoved",
            Self::PrClosed { .. } => "PrClosed",
            Self::PrSeveral { .. } => "PrSeveral",
            Self::BaseMoved => "BaseMoved",
            Self::MainMovedInReach { .. } => "MainMovedInReach",
            Self::MainMovedLaneHolds { .. } => "MainMovedLaneHolds",
            Self::MainMovedUnderTool { .. } => "MainMovedUnderTool",
            Self::MainNotReady { .. } => "MainNotReady",
            Self::InstallScriptWaits => "InstallScriptWaits",
            Self::BatchOfOne => "BatchOfOne",
            Self::BatchLaneNotReady { .. } => "BatchLaneNotReady",
            Self::BatchConflict { .. } => "BatchConflict",
            Self::BatchRed { .. } => "BatchRed",
            Self::BatchClosed { .. } => "BatchClosed",
            Self::BatchBranchForeign { .. } => "BatchBranchForeign",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(s: &str) -> SessionName {
        SessionName::parse(s).expect("name")
    }

    const ORCH_ONLY: [Cmd; 8] = [
        Cmd::Cut,
        Cmd::Own,
        Cmd::Sync,
        Cmd::Release,
        Cmd::Land,
        Cmd::Free,
        Cmd::Prepare,
        Cmd::ConcludeMerge,
    ];
    const ALL: [Cmd; 10] = [
        Cmd::Status,
        Cmd::Commit,
        Cmd::Cut,
        Cmd::Own,
        Cmd::Sync,
        Cmd::Release,
        Cmd::Land,
        Cmd::Free,
        Cmd::Prepare,
        Cmd::ConcludeMerge,
    ];

    #[test]
    fn an_orch_may_run_everything_anywhere() {
        for who in ["orch", "orch2", "orch10"] {
            for cmd in ALL {
                for owner in [None, Some(who), Some("astra5c")] {
                    assert_eq!(
                        decide(&n(who), cmd, owner),
                        Ok(()),
                        "{who} {cmd:?} {owner:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn anyone_may_read_status() {
        for owner in [None, Some("astra5c"), Some("other")] {
            assert_eq!(decide(&n("astra5c"), Cmd::Status, owner), Ok(()));
        }
    }

    #[test]
    fn a_builder_commits_only_in_its_own_lane() {
        let me = n("astra5c");
        assert_eq!(decide(&me, Cmd::Commit, Some("astra5c")), Ok(()));
        assert_eq!(
            decide(&me, Cmd::Commit, Some("orch2")),
            Err(Refusal::NotYours {
                owner: "orch2".into()
            })
        );
        assert_eq!(decide(&me, Cmd::Commit, None), Err(Refusal::NoOwner));
    }

    #[test]
    fn a_non_orch_is_refused_every_orch_command() {
        for who in ["astra5c", "orchx", "verifier"] {
            for cmd in ORCH_ONLY {
                for owner in [None, Some(who)] {
                    assert_eq!(
                        decide(&n(who), cmd, owner),
                        Err(Refusal::OrchOnly { cmd: cmd.word() }),
                        "{who} {cmd:?}"
                    );
                }
            }
        }
    }

    fn every_refusal() -> Vec<Refusal> {
        vec![
            Refusal::BadName,
            Refusal::BadBuilder,
            Refusal::BadSubject("x"),
            Refusal::BadBranch,
            Refusal::OrchOnly { cmd: "cut" },
            Refusal::NotYours { owner: "a".into() },
            Refusal::NoOwner,
            Refusal::OnMain,
            Refusal::Detached,
            Refusal::NotInWorktree,
            Refusal::NothingStaged,
            Refusal::ForeignStaged { paths: "a".into() },
            Refusal::Untracked { paths: "a".into() },
            Refusal::BadPath { path: "a".into() },
            Refusal::Dirty { path: "/a".into() },
            Refusal::Busy {
                path: "/a".into(),
                op: "merge",
            },
            Refusal::MergeInProgress { path: "/a".into() },
            Refusal::NoMerge { path: "/a".into() },
            Refusal::Unmerged { paths: "a".into() },
            Refusal::Unapproved { state: "x".into() },
            Refusal::GateOrMain,
            Refusal::InUse { path: "/a".into() },
            Refusal::BranchExists { branch: "a".into() },
            Refusal::BranchOwned {
                branch: "a".into(),
                owner: "b".into(),
            },
            Refusal::BranchElsewhere {
                branch: "a".into(),
                path: "/a".into(),
            },
            Refusal::NotALane { path: "a".into() },
            Refusal::Unreachable { path: "/a".into() },
            Refusal::NotLanded { path: "/a".into() },
            Refusal::FreeGateOrMain,
            Refusal::PrepareGateOrMain,
            Refusal::HooksDiffer { path: "/a".into() },
            Refusal::NoGateProof {
                head: "h".into(),
                reason: "r".into(),
            },
            Refusal::NotDocsOnly {
                head: "h".into(),
                reason: "r".into(),
            },
            Refusal::NotInstallScript {
                head: "h".into(),
                reason: "r".into(),
            },
            Refusal::NotTooling {
                head: "h".into(),
                reason: "r".into(),
            },
            Refusal::NotHosted {
                head: "h".into(),
                reason: "r".into(),
            },
            Refusal::PushedHeadNotHosted {
                head: "h".into(),
                reason: "r".into(),
            },
            Refusal::PushedHeadClosed {
                head: "h".into(),
                number: 1,
            },
            Refusal::PushedHeadConflicts {
                head: "h".into(),
                local: "l".into(),
            },
            Refusal::PushedHeadConflictsBehindMain {
                head: "h".into(),
                local: "l".into(),
                lane: "/a".into(),
            },
            Refusal::AheadOfPushedHead {
                head: "h".into(),
                local: "l".into(),
                state: "passed".into(),
            },
            Refusal::PushedLaneHeadNotHosted {
                head: "h".into(),
                reason: "r".into(),
            },
            Refusal::NoPushedHead { branch: "a".into() },
            Refusal::RemoteDiverged {
                branch: "a".into(),
                local: "l".into(),
                found: "origin's a holds 1 commit the lane's head l lacks".into(),
            },
            Refusal::PrNotMain {
                number: 1,
                base: "b".into(),
            },
            Refusal::PrHeadMoved {
                number: 1,
                shown: "h".into(),
            },
            Refusal::PrClosed { number: 1 },
            Refusal::PrSeveral {
                branch: "a".into(),
                count: 2,
            },
            Refusal::BaseMoved,
            Refusal::MainMovedInReach {
                head: "h".into(),
                moved: "hylla-mcp".into(),
                lane: "/a".into(),
            },
            Refusal::MainMovedLaneHolds {
                head: "h".into(),
                moved: "xtask/".into(),
                local: "l".into(),
            },
            Refusal::MainMovedUnderTool {
                head: "h".into(),
                moved: "xtask/".into(),
                lane: "/a".into(),
            },
            Refusal::MainNotReady { why: "w".into() },
            Refusal::InstallScriptWaits,
            Refusal::BatchOfOne,
            Refusal::BatchLaneNotReady {
                lane: "/a".into(),
                why: "w".into(),
            },
            Refusal::BatchConflict {
                number: 2,
                other: "#1".into(),
                files: "c.txt".into(),
            },
            Refusal::BatchRed {
                number: 3,
                numbers: "#1 #2".into(),
                reason: "r".into(),
                drop: "d".into(),
            },
            Refusal::BatchClosed {
                number: 3,
                numbers: "#1 #2".into(),
                drop: "d".into(),
            },
            Refusal::BatchBranchForeign {
                branch: "batch-0123456ab".into(),
                why: "w".into(),
                drop: "d".into(),
            },
        ]
    }

    #[test]
    fn every_refusal_is_one_sentence() {
        for r in every_refusal() {
            let text = r.to_string();
            assert!(text.ends_with('.'), "{text}");
            assert_eq!(text.matches(". ").count(), 0, "{text}");
            assert!(!text.contains('\n'), "{text}");
        }
    }

    #[test]
    fn each_refusal_kind_is_its_variant_name() {
        let all = every_refusal();
        let mut kinds: Vec<&str> = all.iter().map(Refusal::kind).collect();
        for (r, kind) in all.iter().zip(&kinds) {
            let debug = format!("{r:?}");
            let rest = debug
                .strip_prefix(kind)
                .unwrap_or_else(|| panic!("{debug} {kind}"));
            assert!(
                rest.is_empty() || rest.starts_with(['(', ' ']),
                "{debug} {kind}"
            );
        }
        kinds.sort_unstable();
        kinds.dedup();
        assert_eq!(kinds.len(), all.len(), "a kind is named twice");
    }
}
