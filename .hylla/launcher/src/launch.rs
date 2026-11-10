//! The claude command line for an agent, and the hand-over to it.

use camino::{Utf8Path, Utf8PathBuf};

use crate::error::LaunchError;
use crate::record::{AgentRecord, MCP_FILE, PLUGINS_DIR, SETTINGS_FILE};

/// The program run when none is declared.
pub const DEFAULT_PROGRAM: &str = "claude";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// A fresh session.
    Start,
    /// The home's most recent session, which is this agent's: each agent has its own home.
    Resume,
    /// A fresh session opened with the record's restart prompt.
    Restart,
}

/// A prepared agent: the folder it runs in, the argv it runs, its recorded worktrees in order, and
/// the variables set on top of this process's environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub home: Utf8PathBuf,
    pub argv: Vec<String>,
    pub worktrees: Vec<Utf8PathBuf>,
    pub env: Vec<(String, String)>,
}

/// The variable `hylla-build claim` prints, and the one cargo reads.
pub const TARGET_DIR_VAR: &str = "CARGO_TARGET_DIR";

/// The variable naming Claude Code's user config folder; each agent gets its own, so nothing of
/// the caller's personal config reaches it.
pub const CONFIG_DIR_VAR: &str = "CLAUDE_CONFIG_DIR";

/// The build-folder tool run when none is declared.
pub const DEFAULT_BUILD_CLAIM: &str = "hylla-build";

/// Gives the agent's first worktree its own scratch build folder: runs `<program> claim
/// <worktree>` and sets `CARGO_TARGET_DIR` to the one folder it reports. Cargo takes one target
/// folder per process, so later worktrees get none; they are returned so the caller can say so.
///
/// The output is read as data, never handed to a shell: exactly one line, `CARGO_TARGET_DIR=`
/// followed by an absolute path. Anything else, or a failed run, refuses the start.
pub fn claim_build_dir(
    launch: &mut Launch,
    program: &str,
) -> Result<Vec<Utf8PathBuf>, LaunchError> {
    let Some((first, rest)) = launch.worktrees.split_first() else {
        return Ok(Vec::new());
    };
    let out = std::process::Command::new(program)
        .arg("claim")
        .arg(first)
        .output()
        .map_err(|source| LaunchError::BuildClaimSpawn {
            program: program.to_owned(),
            source,
        })?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if !out.status.success() {
        return Err(LaunchError::BuildClaimFailed {
            program: program.to_owned(),
            worktree: first.clone(),
            code: out.status.code(),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        });
    }
    let folder = parse_claim(&stdout).ok_or_else(|| LaunchError::BuildClaimOutput {
        program: program.to_owned(),
        stdout: stdout.clone(),
    })?;
    let rest = rest.to_vec();
    launch.env.push((TARGET_DIR_VAR.to_owned(), folder));
    Ok(rest)
}

/// The folder in claim's one line `CARGO_TARGET_DIR=<absolute path>`, or None for any other
/// output: an empty value, a relative path, a second line or another variable.
pub fn parse_claim(stdout: &str) -> Option<String> {
    let line = stdout.strip_suffix('\n').unwrap_or(stdout);
    if line.contains('\n') {
        return None;
    }
    let folder = line.strip_prefix(TARGET_DIR_VAR)?.strip_prefix('=')?;
    Utf8Path::new(folder)
        .is_absolute()
        .then(|| folder.to_owned())
}

/// Claude flags a declared argument may not use: a second MCP config, which the strict flag
/// admits; the strict flag itself; and inline agents, whose servers the strict flag does not
/// filter. Each would reach the agent with a server the gate never narrowed.
const MCP_FLAGS: [&str; 3] = ["--mcp-config", "--strict-mcp-config", "--agents"];

/// Claude flags a declared argument may not use because each would undo a launcher check: a
/// second settings layer or other setting sources, which the sandbox and write-scope checks
/// never read; a mode other than the record's; a folder added past the records check; and allow
/// rules, since an `Edit` allow rule widens what the sandbox lets the agent write.
const AUTHORITY_FLAGS: [&str; 10] = [
    // A plugin's hooks run outside the sandbox; plugins come only from the launcher's own copy.
    "--plugin-dir",
    "--plugin-url",
    "--settings",
    "--setting-sources",
    "--permission-mode",
    "--dangerously-skip-permissions",
    "--allow-dangerously-skip-permissions",
    "--add-dir",
    "--allowedTools",
    "--allowed-tools",
];

/// Refuses a declared argument that uses one of [`MCP_FLAGS`] or [`AUTHORITY_FLAGS`], alone or
/// as `<flag>=<value>`. Any token is judged, since claude may read it as a flag whatever comes
/// before it.
pub fn check_args(args: &[String]) -> Result<(), LaunchError> {
    let uses = |arg: &str, flag: &str| {
        arg.strip_prefix(flag)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('='))
    };
    for arg in args {
        if let Some(flag) = MCP_FLAGS.into_iter().find(|flag| uses(arg, flag)) {
            return Err(LaunchError::ArgReachesMcp {
                arg: arg.clone(),
                flag,
            });
        }
        if let Some(flag) = AUTHORITY_FLAGS.into_iter().find(|flag| uses(arg, flag)) {
            return Err(LaunchError::ArgWidensAuthority {
                arg: arg.clone(),
                flag,
            });
        }
    }
    Ok(())
}

/// The argv, one token per value: the program, the agent's name, its model, one `--add-dir` per
/// worktree in record order, one `--plugin-dir` per plugin copied into the agent's config folder
/// `config`, the merged settings, the record's permission mode, the minted MCP config alone,
/// both files from the agent's records outside its home, the declared extra arguments, then
/// `--continue`, or `--` and the restart prompt.
pub fn argv(
    record: &AgentRecord,
    records: &Utf8Path,
    config: &Utf8Path,
    mode: Mode,
    program: &str,
) -> Vec<String> {
    let mut argv = vec![program.to_owned(), format!("--name={}", record.name)];
    if let Some(model) = &record.model {
        argv.push(format!("--model={model}"));
    }
    for wt in &record.worktrees {
        argv.push(format!("--add-dir={wt}"));
    }
    // A named profile brings its own plugins; the copies load only with the agent's own folder.
    let own_plugins = if record.profile.is_none() {
        &record.plugin_dirs[..]
    } else {
        &[]
    };
    for dir in own_plugins {
        if let Some(name) = dir.file_name() {
            argv.push(format!(
                "--plugin-dir={}",
                config.join(PLUGINS_DIR).join(name)
            ));
        }
    }
    argv.push(format!("--settings={}", records.join(SETTINGS_FILE)));
    argv.push(format!("--permission-mode={}", record.permission_mode));
    argv.push(format!("--mcp-config={}", records.join(MCP_FILE)));
    argv.push("--strict-mcp-config".to_owned());
    argv.extend(record.args.iter().cloned());
    match mode {
        Mode::Start => {}
        Mode::Resume => argv.push("--continue".to_owned()),
        // `--` closes option parsing, so a variadic flag among the declared args (the channels
        // flag is one) can never take the prompt as its value.
        Mode::Restart => {
            argv.push("--".to_owned());
            argv.push(record.restart_prompt.clone());
        }
    }
    argv
}

/// Changes one start's argv without touching the record: `model` replaces the recorded model,
/// and `args` go after the recorded ones, before `--continue` or the restart prompt. The extra
/// arguments pass the same check as recorded ones.
pub fn override_start(
    launch: &mut Launch,
    model: Option<&str>,
    args: &[String],
) -> Result<(), LaunchError> {
    check_args(args)?;
    if let Some(model) = model {
        let token = format!("--model={model}");
        match launch.argv.iter().position(|a| a.starts_with("--model=")) {
            Some(at) => launch.argv[at] = token,
            // Right after the name, where `argv` puts a recorded model.
            None => launch.argv.insert(2.min(launch.argv.len()), token),
        }
    }
    let tail = launch
        .argv
        .iter()
        .position(|a| a == "--continue" || a == "--")
        .unwrap_or(launch.argv.len());
    for (i, arg) in args.iter().enumerate() {
        launch.argv.insert(tail + i, arg.clone());
    }
    Ok(())
}

/// The first message of a fresh session started on a card: the agent reads its work from the
/// board's queue, not from this prompt.
pub fn card_prompt(key: &str) -> String {
    format!("Work card {key}: call hylla_board_next")
}

/// Ends a fresh start's argv with `--` and [`card_prompt`]. Refuses a key that is empty or holds
/// whitespace or a control character, and an argv that already resumes or carries a prompt: a
/// card is given only to a fresh session.
pub fn with_card(argv: &mut Vec<String>, key: &str) -> Result<(), LaunchError> {
    if key.is_empty()
        || key.starts_with('-')
        || key.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(LaunchError::BadCardKey {
            key: key.to_owned(),
        });
    }
    if argv.iter().any(|a| a == "--continue" || a == "--") {
        return Err(LaunchError::CardNeedsFreshStart {
            key: key.to_owned(),
        });
    }
    argv.push("--".to_owned());
    argv.push(card_prompt(key));
    Ok(())
}

/// Replaces this process with the agent, in its home, with this process's environment plus the
/// launch's own variables, so the agent's keys reach it as they reach this process. Returns only
/// when the hand-over failed.
#[cfg(unix)]
pub fn exec(launch: &Launch) -> LaunchError {
    use std::os::unix::process::CommandExt;

    let (program, args) = launch
        .argv
        .split_first()
        .expect("argv always holds the program");
    let source = std::process::Command::new(program)
        .args(args)
        .envs(launch.env.iter().map(|(k, v)| (k, v)))
        .current_dir(&launch.home)
        .exec();
    LaunchError::Exec {
        program: program.clone(),
        source,
    }
}
