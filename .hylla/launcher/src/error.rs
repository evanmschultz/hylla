//! Every way the launcher refuses or fails, each naming what it refused.

use std::path::PathBuf;

use camino::Utf8PathBuf;

use crate::constitution::DocumentError;

#[derive(Debug, thiserror::Error)]
pub enum LaunchError {
    #[error("agent name {name:?} is not a plain slug ([a-z0-9][a-z0-9-]*)")]
    BadName { name: String },
    #[error("project {project:?} is not a plain slug ([a-z0-9][a-z0-9-]*)")]
    BadProject { project: String },
    #[error("the agents root {root} cannot be resolved to one absolute folder")]
    BadRoot { root: PathBuf },
    #[error("{path} is not UTF-8; the agent record stores paths as text")]
    NotUtf8 { path: PathBuf },
    #[error(transparent)]
    Document(#[from] DocumentError),
    #[error("role {role:?} is not one the constitution declares ({})", known.join(", "))]
    UnknownRole { role: String, known: Vec<String> },
    #[error("skill {skill:?} is not one the constitution declares")]
    UnknownSkill { skill: String },
    #[error("chosen skills require skills not chosen: {}", missing.iter().map(|(by, want)| format!("{by} requires {want}")).collect::<Vec<_>>().join(", "))]
    MissingRequiredSkills {
        /// Each pair is (chosen skill, required skill not chosen).
        missing: Vec<(String, String)>,
    },
    #[error("the compaction warn count must be at least 1")]
    BadCompactionWarn,
    #[error("the compaction alarm count must be at least 1")]
    BadCompactionAlarm,
    #[error("the compaction alarm count {alarm} must be above the warn count {warn}")]
    CompactionAlarmNotAboveWarn { warn: u32, alarm: u32 },
    #[error("the board server name must not be empty")]
    BadBoardServer,
    #[error("the board post timeout must be at least 1 second")]
    BadBoardTimeout,
    #[error("the skill folder {path} does not exist")]
    SkillDirMissing { path: PathBuf },
    #[error("the skill folder {path} is not a folder")]
    SkillDirNotDir { path: PathBuf },
    #[error("the skill folder {path}'s name is not a plain slug ([a-z0-9][a-z0-9-]*)")]
    BadSkillDirName { path: PathBuf },
    #[error("the skill name {name:?} is taken twice; each skill folder needs its own name")]
    SkillNameTaken { name: String },
    #[error("the skill folder {path} holds no SKILL.md")]
    SkillDirNoSkillMd { path: PathBuf },
    #[error("{path} in a skill folder is not a regular file or folder; only those are copied")]
    SkillDirEntryNotRegular { path: PathBuf },
    #[error("the skill folder {path} is, holds or sits inside the agent home {home}")]
    SkillDirOverlapsHome { path: PathBuf, home: PathBuf },
    #[error("the skill folder {path} now resolves to {now}; make the agent again to change it")]
    SkillDirMoved { path: PathBuf, now: PathBuf },
    #[error("{path} in the agent home is a link; the launcher writes only inside the home")]
    HomeEntryIsLink { path: PathBuf },
    #[error("{rel:?} is not a plain path below the agent home; the launcher writes only inside it")]
    HomePathNotPlain { rel: String },
    #[error("the restart prompt must not be empty or start with '-', which claude reads as a flag")]
    BadRestartPrompt,
    #[error("the agent home {home} already exists")]
    HomeExists { home: PathBuf },
    #[error("no agent home at {home}")]
    NoSuchAgent { home: PathBuf },
    #[error(
        "{path} holds the launcher's files in the agent's home, the old layout the agent could \
         edit; make the agent again"
    )]
    OldLayout { path: PathBuf },
    #[error("the launcher's records {path} already exist; this agent was made before")]
    RecordsExist { path: PathBuf },
    #[error("no launcher records at {path} for this agent; make the agent again")]
    NoRecords { path: PathBuf },
    #[error("{path} {why}; the launcher keeps its records only in folders that are yours alone")]
    RecordsUnsafe { path: PathBuf, why: &'static str },
    #[error("the agent home {home} and the launcher's records {records} overlap")]
    HomeOverlapsRecords { home: PathBuf, records: PathBuf },
    #[error("finding the current user's id with /usr/bin/id: {why}")]
    UserId { why: String },
    #[error("the settings file {path} is not JSON: {source}")]
    SettingsNotJson {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("the settings file {path} is not a JSON object")]
    SettingsNotObject { path: PathBuf },
    #[error("in the settings file {path}, {key} is not {want}")]
    SettingsShape {
        path: PathBuf,
        key: &'static str,
        want: &'static str,
    },
    #[error(
        "{path} is in the agent home; Claude Code would load it, and the agent can write it. \
         The agent's settings live in its records' declared-settings.json; remove this file"
    )]
    HomeHoldsSettings { path: PathBuf },
    #[error(
        "the agent's settings {path} must set {key} to {want}; the launcher starts an agent only \
         inside the sandbox"
    )]
    SandboxOff {
        path: PathBuf,
        key: &'static str,
        want: &'static str,
    },
    #[error(
        "the settings {path} set disableAllHooks; Claude Code would then never run the launcher's \
         compaction hook. Remove it, or set it to false in the agent's declared settings"
    )]
    HooksDisabled { path: PathBuf },
    #[error(
        "the settings {path} set {var} in env; it would move what the launcher checks. Remove it"
    )]
    SettingsEnvRefused { path: PathBuf, var: &'static str },
    #[error(
        "{path} is in the agent home and the launcher did not write it; Claude Code would load \
         it, and a skill, subagent or command can carry hooks. Remove it"
    )]
    HomeHoldsConfig { path: PathBuf },
    #[error(
        "{source_name} lets the agent write {path}, which is, holds or sits inside the launcher's \
         records {records}; the agent could edit what the launcher runs"
    )]
    WriteScopeCoversRecords {
        source_name: String,
        path: PathBuf,
        records: PathBuf,
    },
    #[error("{source_name} names {entry:?}, a path the launcher cannot resolve to check it")]
    WritePathUnresolved { source_name: String, entry: String },
    #[error("permission mode {mode:?} is not one Claude Code takes ({})", known.join(", "))]
    BadPermissionMode {
        mode: String,
        known: &'static [&'static str],
    },
    #[error(
        "permission mode {mode:?} skips the permission checks; the launcher does not start an \
         agent in it"
    )]
    PermissionModeRefused { mode: String },
    #[error(
        "the declared argument {arg:?} uses {flag}, which would widen the agent's authority past \
         the launcher's checks"
    )]
    ArgWidensAuthority { arg: String, flag: &'static str },
    #[error("the MCP config {path} is not JSON: {source}")]
    McpConfigNotJson {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("the MCP config {path} is not a JSON object with an mcpServers object")]
    McpConfigShape { path: PathBuf },
    #[error(
        "the MCP config {path} declares {server:?}; only the board server {board:?} is served, \
         through the lagom gate"
    )]
    McpServerNotGated {
        path: PathBuf,
        server: String,
        board: String,
    },
    #[error(
        "the MCP config {path} gives {server:?} the env {name:?}; only {var} is read from it, \
         and it must be an absolute path"
    )]
    McpServerEnv {
        path: PathBuf,
        server: String,
        name: String,
        var: &'static str,
    },
    #[error(
        "role {role:?} has no lagom ceiling (builder, planner, researcher have one); the launcher \
         does not start it"
    )]
    NoCeiling { role: String },
    #[error(
        "the declared argument {arg:?} uses {flag}, which would let an MCP server past the lagom \
         gate"
    )]
    ArgReachesMcp { arg: String, flag: &'static str },
    #[error(
        "the record in {home} names the agent {recorded:?}, not {name:?}; make the agent again"
    )]
    RecordNameChanged {
        home: PathBuf,
        name: String,
        recorded: String,
    },
    #[error(transparent)]
    Mint(#[from] MintError),
    #[error("the agent home {home} is inside the git repo at {git_dir}; its rules would load")]
    HomeInsideRepo { home: PathBuf, git_dir: PathBuf },
    #[error("running git in {dir}: {source}")]
    GitSpawn {
        dir: PathBuf,
        source: std::io::Error,
    },
    #[error("git in {dir} failed (exit {code:?}): {stderr}")]
    GitFailed {
        dir: PathBuf,
        code: Option<i32>,
        stderr: String,
    },
    #[error("{path} sits above the agent home; Claude Code would load it into the agent")]
    RulesAboveHome { path: PathBuf },
    #[error("the worktree {path} does not exist")]
    WorktreeMissing { path: PathBuf },
    #[error(
        "{name} has no worktree; pass --worktree with one `wt list` shows, or pick one with \
         `hylla-agent pick`"
    )]
    NoWorktree { name: String },
    #[error(
        "the worktree {path} is not one `wt list` shows for {source_repo}; make it with `wt` first"
    )]
    WorktreeNotListed { path: PathBuf, source_repo: PathBuf },
    #[error("running {program} list: {source}")]
    WorktrunkSpawn {
        program: String,
        source: std::io::Error,
    },
    #[error("{program} list failed (exit {code:?}): {stderr}")]
    WorktrunkFailed {
        program: String,
        code: Option<i32>,
        stderr: String,
    },
    #[error("{program} list --format=json gave output the launcher cannot read: {why}")]
    WorktrunkOutput { program: String, why: String },
    #[error(
        "no settings for the role {role}: write {path} (it must turn the sandbox on), or pass \
         --settings"
    )]
    NoRoleSettings { role: String, path: PathBuf },
    #[error("no .hylla/constitutions.json in {dir} or any folder above it; pass --source")]
    NoSource { dir: PathBuf },
    #[error("{path} is refused: {why}")]
    PluginsDefault { path: PathBuf, why: String },
    #[error("{path} is refused: {why}")]
    ProfilesDefault { path: PathBuf, why: String },
    #[error("no profile {profile} in {path}; the known ones are own and {known:?}")]
    UnknownProfile {
        profile: String,
        path: PathBuf,
        known: Vec<String>,
    },
    #[error("the profile {profile}'s config folder {path} does not exist or is not a folder")]
    ProfileFolderMissing { profile: String, path: PathBuf },
    #[error("the plugin folder {path} does not exist or is not a folder")]
    PluginDirMissing { path: PathBuf },
    #[error("the plugin folder {path} now resolves to {now}; record it again")]
    PluginDirMoved { path: PathBuf, now: PathBuf },
    #[error("the plugin folder {path} is, holds or sits inside {other}")]
    PluginDirOverlaps { path: PathBuf, other: PathBuf },
    #[error("the plugin folder {path} has no plain name ([a-z0-9][a-z0-9-]*)")]
    BadPluginDirName { path: PathBuf },
    #[error("two plugin folders are named {name}")]
    PluginNameTaken { name: String },
    #[error("the plugin folder {path} holds no .claude-plugin/plugin.json")]
    PluginDirNoManifest { path: PathBuf },
    #[error("the worktree {path} is not a folder")]
    WorktreeNotDir { path: PathBuf },
    #[error("the worktree carries {path}; Claude Code loads it from an added folder")]
    WorktreeCarriesConfig { path: PathBuf },
    #[error("the worktree {worktree} is, holds or sits inside the agent home {home}")]
    WorktreeOverlapsHome { worktree: PathBuf, home: PathBuf },
    #[error(
        "the worktree {worktree} is, holds or sits inside the launcher's records {records}; the \
         agent could edit what the launcher runs"
    )]
    WorktreeOverlapsRecords { worktree: PathBuf, records: PathBuf },
    #[error("the worktree {path} is already recorded")]
    WorktreeAlreadyRecorded { path: PathBuf },
    #[error("the worktree {path} is not recorded")]
    WorktreeNotRecorded { path: PathBuf },
    #[error("{var} is set; Claude Code would load each worktree's CLAUDE.md. Unset it")]
    AddedDirInstructionsOn { var: &'static str },
    #[error("{path} was changed since the launcher wrote it; nothing was overwritten")]
    GeneratedFileChanged { path: PathBuf },
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path}: {source}")]
    Json {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("starting {program}: {source}")]
    Exec {
        program: String,
        source: std::io::Error,
    },
    #[error("running {program} claim: {source}")]
    BuildClaimSpawn {
        program: String,
        source: std::io::Error,
    },
    #[error("{program} claim {worktree} failed (exit {code:?}): {stderr}")]
    BuildClaimFailed {
        program: String,
        worktree: Utf8PathBuf,
        code: Option<i32>,
        stderr: String,
    },
    #[error(
        "{program} claim printed {stdout:?}, not one line CARGO_TARGET_DIR=<absolute path>; the start is refused"
    )]
    BuildClaimOutput { program: String, stdout: String },
    #[error(
        "the card key {key:?} is empty, starts with '-', or holds whitespace or a control \
         character"
    )]
    BadCardKey { key: String },
    #[error(
        "--card {key} needs a fresh session; a resumed or restarted one already has its first \
         message"
    )]
    CardNeedsFreshStart { key: String },
    #[error(
        "{name} already has a live session (pid {pid}); a second one would take its board name \
         and its run dir. Stop it first, or work it where it runs"
    )]
    LiveSession { name: String, pid: u32 },
    #[error("checking pid {pid} with ps: {why}")]
    Ps { pid: u32, why: String },
    #[error("running {program} to open the session's terminal: {source}")]
    TerminalSpawn {
        program: String,
        source: std::io::Error,
    },
    #[error("{program} could not open the session's terminal (exit {code:?}): {stderr}")]
    TerminalFailed {
        program: String,
        code: Option<i32>,
        stderr: String,
    },
    #[error(
        "{name}'s spawned session wrote no pid to {path} within {secs} s; it may still start, \
         unrecorded. Check the terminal before spawning it again"
    )]
    SpawnNoPid {
        name: String,
        path: PathBuf,
        secs: u64,
    },
    #[error("{path} holds {text:?}, not a process id")]
    BadPid { path: PathBuf, text: String },
    #[error(
        "{name}'s spawned session (pid {pid}) exited before it became claude; read its terminal"
    )]
    SpawnExited { name: String, pid: u32 },
    #[error(
        "{name}'s spawned session (pid {pid}) did not become claude within {secs} s; nothing was \
         recorded"
    )]
    SpawnNoSession { name: String, pid: u32, secs: u64 },
}

/// Every way one board post fails. None of them stops the agent: the hook records it and goes on.
#[derive(Debug, thiserror::Error)]
pub enum BoardError {
    #[error("the board post timeout of {secs} s is too long to keep time for")]
    TimeoutTooLong { secs: u64 },
    #[error(transparent)]
    Mint(#[from] MintError),
    #[error("starting {command}: {source}")]
    Spawn {
        command: String,
        source: std::io::Error,
    },
    #[error("writing to the board server: {source}")]
    Write { source: std::io::Error },
    #[error("no reply from the board server within {secs} s; it was stopped")]
    Timeout { secs: u64 },
    #[error("the board server closed its output before replying")]
    Closed,
    #[error("the board server sent a line that is not JSON-RPC: {line:?}")]
    BadReply { line: String },
    #[error("the board server refused {method}: {error}")]
    Rpc { method: String, error: String },
    #[error("{tool} failed: {text}")]
    Tool { tool: String, text: String },
}

/// Every way minting the gated board server, or removing a run dir, fails.
#[derive(Debug, thiserror::Error)]
pub enum MintError {
    #[error("the hylla program {path} {why}")]
    BadProgram { path: PathBuf, why: &'static str },
    #[error("{path} is not UTF-8; the agent record stores paths as text")]
    NotUtf8 { path: PathBuf },
    #[error("running {program} policy mint: {source}")]
    Spawn {
        program: String,
        source: std::io::Error,
    },
    #[error("{program} policy mint did not finish in time; it was stopped")]
    Timeout { program: String },
    #[error("{program} policy mint refused (exit {code:?}): {stderr}")]
    Refused {
        program: String,
        code: Option<i32>,
        stderr: String,
    },
    #[error("policy mint printed what the launcher cannot serve: {why}. It printed {stdout:?}")]
    Output { why: String, stdout: String },
    #[error("{path} {why}; the launcher removes only a run dir a mint made")]
    NotARunDir { path: PathBuf, why: &'static str },
    #[error(
        "{path} does not serve the board name {channel:?}; the launcher removes only a run dir \
         minted for this agent"
    )]
    NotOwnRunDir { path: PathBuf, channel: String },
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
}

/// Ties an IO error to the path it happened on.
pub(crate) fn io(path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> LaunchError {
    let path = path.into();
    move |source| LaunchError::Io { path, source }
}
