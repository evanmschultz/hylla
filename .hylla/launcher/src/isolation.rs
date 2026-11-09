//! The checks that keep an agent's rules its own. Claude Code loads rules from the folder it
//! starts in, from that folder's repo, and from every folder above it; from a folder added with
//! `--add-dir` it loads skills, commands and agents. Each check refuses one of those leaks before
//! any agent starts, naming the path that would leak.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::error::{LaunchError, io};

/// What Claude Code would load from a folder above the home.
const ABOVE_HOME: [&str; 8] = [
    "CLAUDE.md",
    "CLAUDE.local.md",
    "AGENTS.md",
    ".claude/CLAUDE.md",
    ".claude/AGENTS.md",
    ".claude/skills",
    ".claude/commands",
    ".claude/agents",
];

/// What Claude Code loads from a folder added with `--add-dir`. That folder's CLAUDE.md,
/// AGENTS.md, `.claude/rules`, `.claude/settings.json` and `.mcp.json` do not load, measured
/// against Claude Code itself, so a checkout may carry them.
const IN_WORKTREE: [&str; 3] = [".claude/skills", ".claude/commands", ".claude/agents"];

/// When set, Claude Code loads the CLAUDE.md of every folder added with `--add-dir`, which would
/// hand an agent the rules of the checkout it works in.
pub const ADDED_DIR_INSTRUCTIONS_VAR: &str = "CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD";

/// What the process environment says, read by the caller and passed in as values.
#[derive(Debug, Clone, Default)]
pub struct Environment {
    /// The user's home folder; its `.claude` folder is the user config Claude Code loads by its
    /// own rules, so it is the one place above a home that may carry rules.
    pub user_home: Option<PathBuf>,
    /// Whether `CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD` is set.
    pub added_dir_instructions: bool,
    /// `CLAUDE_CODE_TMPDIR`, under which Claude Code makes the per-user temp folder the sandbox
    /// lets the agent write. None is Claude Code's own default, `/tmp`.
    pub claude_tmp_root: Option<PathBuf>,
    /// `CLAUDE_CONFIG_DIR`, the user config folder Claude Code reads in place of
    /// `<user home>/.claude`. None is that default.
    pub claude_config_dir: Option<PathBuf>,
}

/// Refuses an environment that would load each worktree's CLAUDE.md.
pub fn check_environment(env: &Environment) -> Result<(), LaunchError> {
    if env.added_dir_instructions {
        return Err(LaunchError::AddedDirInstructionsOn {
            var: ADDED_DIR_INSTRUCTIONS_VAR,
        });
    }
    Ok(())
}

/// Refuses `dir` when it is inside a git repo, bare ones included: Claude Code would load the
/// repo's CLAUDE.md, skills, commands, agents and `.mcp.json`. Git itself answers; only its own
/// "not a git repository" refusal reads as outside, and any other failure is an error.
pub fn check_outside_repo(dir: &Path) -> Result<(), LaunchError> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "--absolute-git-dir"])
        // A ceiling or a pinned GIT_DIR in the caller's shell would change git's answer; the check
        // asks where the repo is as Claude Code would find it from this folder.
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_CEILING_DIRECTORIES")
        .env("GIT_DISCOVERY_ACROSS_FILESYSTEM", "1")
        // Git's refusal text is the only "not a repo" answer, so it must be the untranslated one.
        .env("LC_ALL", "C")
        .env("LANGUAGE", "C")
        .output()
        .map_err(|source| LaunchError::GitSpawn {
            dir: dir.to_owned(),
            source,
        })?;
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    match out.status.code() {
        Some(0) => Err(LaunchError::HomeInsideRepo {
            home: dir.to_owned(),
            git_dir: PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()),
        }),
        Some(128) if stderr.contains("not a git repository") => Ok(()),
        code => Err(LaunchError::GitFailed {
            dir: dir.to_owned(),
            code,
            stderr,
        }),
    }
}

/// Refuses rules or skills in any folder strictly above `home`, up to `/`.
///
/// The one exemption is `<user home>/.claude`, the user config folder. Whether its CLAUDE.md
/// still overrides a home's AGENTS.md when `CLAUDE_CONFIG_DIR` points elsewhere is NOT proven.
pub fn check_ancestors(home: &Path, env: &Environment) -> Result<(), LaunchError> {
    // The home's path is canonical, so the user home is compared canonical too. One that cannot
    // be resolved exempts nothing, which only makes the check stricter.
    let user_home = env
        .user_home
        .as_deref()
        .and_then(|h| std::fs::canonicalize(h).ok());
    for dir in home.ancestors().skip(1) {
        let is_user_home = user_home.as_deref() == Some(dir);
        for rel in ABOVE_HOME {
            if is_user_home && rel.starts_with(".claude/") {
                continue;
            }
            let path = dir.join(rel);
            if present(&path)? {
                return Err(LaunchError::RulesAboveHome { path });
            }
        }
    }
    Ok(())
}

/// Refuses a worktree that is not a folder, that carries what loads from an added folder, or
/// that overlaps the home. `worktree` and `home` are canonical.
pub fn check_worktree(worktree: &Path, home: &Path) -> Result<(), LaunchError> {
    let meta = match std::fs::metadata(worktree) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(LaunchError::WorktreeMissing {
                path: worktree.to_owned(),
            });
        }
        Err(e) => return Err(io(worktree)(e)),
    };
    if !meta.is_dir() {
        return Err(LaunchError::WorktreeNotDir {
            path: worktree.to_owned(),
        });
    }
    if worktree.starts_with(home) || home.starts_with(worktree) {
        return Err(LaunchError::WorktreeOverlapsHome {
            worktree: worktree.to_owned(),
            home: home.to_owned(),
        });
    }
    for rel in IN_WORKTREE {
        let path = worktree.join(rel);
        if present(&path)? {
            return Err(LaunchError::WorktreeCarriesConfig { path });
        }
    }
    Ok(())
}

/// Whether anything is at `path`, a dangling link included. A path that cannot be inspected is
/// an error, never "absent".
fn present(path: &Path) -> Result<bool, LaunchError> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        // A parent that is a file, not a folder, holds nothing.
        Err(e) if e.kind() == std::io::ErrorKind::NotADirectory => Ok(false),
        Err(e) => Err(io(path)(e)),
    }
}
