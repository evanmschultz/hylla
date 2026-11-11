//! The launcher's own files for an agent: the record, the stamp of what it generated, the
//! compaction count and notice, the agent's settings and the minted MCP config. They live in the
//! agent's records folder, outside its home, because the launcher runs the record's program
//! outside the agent's sandbox and the agent can edit its home.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use camino::Utf8PathBuf;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::error::{LaunchError, io};

/// The folder beside a project's homes that holds every agent's records, one folder per agent.
/// Its name is no slug, so no agent can be named after it.
pub const RECORDS_DIR: &str = ".records";
/// Where the launcher once kept its files inside the home; its presence marks the old layout.
pub const OLD_LAUNCHER_DIR: &str = ".launcher";
/// Each below the agent's records folder.
pub const RECORD_FILE: &str = "agent.json";
pub const STAMP_FILE: &str = "stamp.json";
/// The digest of each plugin file copied into the agent's config folder.
pub const PLUGIN_STAMP_FILE: &str = "plugin-stamp.json";
/// The folder beside a project's homes holding each agent's own Claude Code config folder, the
/// one `CLAUDE_CONFIG_DIR` names, so no personal user config reaches an agent. Its name is no
/// slug, so no agent can be named after it.
pub const CONFIG_DIR: &str = ".claude-config";
/// Below an agent's config folder: the plugins copied in, one folder each, loaded with
/// `--plugin-dir`.
pub const PLUGINS_DIR: &str = "plugins";
pub const STATE_FILE: &str = "state.json";
pub const NOTICE_FILE: &str = "notice.json";
/// The owner's settings as declared at `new`; the owner edits this copy.
pub const DECLARED_SETTINGS_FILE: &str = "declared-settings.json";
/// The declared settings merged with the launcher's layer, rebuilt on every start and passed
/// with `--settings`.
pub const SETTINGS_FILE: &str = "settings.json";
pub const MCP_FILE: &str = "mcp.json";
/// Each below the home.
pub const AGENTS_FILE: &str = "AGENTS.md";
/// The project and local settings Claude Code loads from the folder it starts in. A home never
/// holds them: the agent can write its home, and either would load into its next session.
pub const HOME_SETTINGS_FILES: [&str; 2] = [".claude/settings.json", ".claude/settings.local.json"];

/// Every value Claude Code's `--permission-mode` takes; `manual` is its alias for `default`.
pub const PERMISSION_MODES: &[&str] = &[
    "default",
    "acceptEdits",
    "plan",
    "auto",
    "dontAsk",
    "bypassPermissions",
    "manual",
];
/// The mode the owner's agents run in today, unless `new` declares another.
pub const DEFAULT_PERMISSION_MODE: &str = "auto";

fn default_permission_mode() -> String {
    DEFAULT_PERMISSION_MODE.to_owned()
}

/// The mode of the records folders: the owner's alone.
pub const RECORDS_DIR_MODE: u32 = 0o700;
/// The mode of each records file.
pub const RECORDS_FILE_MODE: u32 = 0o600;
/// The mode a home file is made with, before the umask.
const HOME_FILE_MODE: u32 = 0o666;

/// The compaction count at which the owner is told to plan a drain, unless `new` declares another.
pub const DEFAULT_COMPACTION_WARN: u32 = 2;
/// The compaction count at which the owner is told to drain now, unless `new` declares another.
pub const DEFAULT_COMPACTION_ALARM: u32 = 5;

/// The server in the agent's mcp.json that the compaction hook posts through, unless `new`
/// declares another.
pub const DEFAULT_BOARD_SERVER: &str = "hylla_board";
/// How long one whole board post may take, unless `new` declares another.
pub const DEFAULT_BOARD_TIMEOUT_SECS: u64 = 20;

fn default_board_server() -> String {
    DEFAULT_BOARD_SERVER.to_owned()
}

fn default_board_timeout_secs() -> u64 {
    DEFAULT_BOARD_TIMEOUT_SECS
}

/// The first message a restarted agent gets, unless `new` declares another.
pub fn default_restart_prompt(name: &str) -> String {
    format!(
        "You are {name}. Read your own open HANDOFF card on the board, check it against git and \
         the board, then carry on from it."
    )
}

/// One agent, as declared at `new` and edited by `worktree` and `start`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentRecord {
    pub name: String,
    pub role: String,
    pub project: String,
    /// The checkout whose constitution document builds this agent's rules.
    pub source: Utf8PathBuf,
    pub skills: Vec<String>,
    /// Canonical paths of skill folders copied whole into the home; each folder's name is the
    /// skill's name.
    pub skill_dirs: Vec<Utf8PathBuf>,
    /// Canonical paths of plugin folders, each copied whole into the agent's config folder on
    /// every start and loaded with `--plugin-dir`; each folder's name is the plugin's.
    #[serde(default)]
    pub plugin_dirs: Vec<Utf8PathBuf>,
    /// The Claude Code profile the agent runs with, by its name in the source's
    /// `.hylla/launcher/profiles.json`. None is the agent's own config folder, which holds only
    /// what the launcher copies in; a named profile brings that profile's skills, plugins and
    /// login, and the copied plugins are not loaded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub model: Option<String>,
    /// Extra claude arguments, passed as declared.
    pub args: Vec<String>,
    /// Canonical paths, in the order they are added to the session.
    pub worktrees: Vec<Utf8PathBuf>,
    pub compaction_warn: u32,
    /// Always above `compaction_warn`.
    pub compaction_alarm: u32,
    pub restart_prompt: String,
    /// The name of the one server in the agent's minted mcp.json: the gated board. A record
    /// written before this setting existed takes the seed.
    #[serde(default = "default_board_server")]
    pub board_server: String,
    /// Bounds the whole post, its mint and a hung server included.
    #[serde(default = "default_board_timeout_secs")]
    pub board_timeout_secs: u64,
    /// The absolute path of the `hylla` binary that mints and serves the gated board.
    pub hylla_program: Utf8PathBuf,
    /// The data root the board is minted against, when the declared MCP config names one. None
    /// mints against the program's own default root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hylla_data_dir: Option<Utf8PathBuf>,
    /// Passed as `--permission-mode`, which overrides any `defaultMode` in the settings.
    #[serde(default = "default_permission_mode")]
    pub permission_mode: String,
}

/// The digest of each generated file as last written, keyed by its path in the home.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stamp {
    pub files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub compactions: u32,
    /// The key of the card a post created, kept only once the board took it, so the alarm
    /// comments on that card even when a resumed session carries another session id, and
    /// creates its own card when the warn never reached the board.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card_key: Option<String>,
    /// The run dir the last start minted. The next start removes it, by this path alone, once
    /// its own mint has succeeded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_dir: Option<Utf8PathBuf>,
    /// The process id of the session the last start or spawn ran. It counts as live only while
    /// that process still carries this agent's `--name=` argument, so a reused id is not taken
    /// for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
}

/// The file in an agent's records a spawned session writes its process id to, before it becomes
/// claude.
pub const SPAWN_PID_FILE: &str = "spawn.pid";
/// The script a spawn hands the terminal: it records its pid, enters the home and execs claude.
pub const SPAWN_SCRIPT_FILE: &str = "spawn.sh";

/// How loud one compaction's notice is. Each level fires once, on the compaction that reaches
/// it, so the owner is told once per level and never on every compaction after.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    None,
    /// Plan a drain.
    Warn,
    /// Drain now, then restart.
    Alarm,
}

/// Written when a compaction reaches the warn or the alarm count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Notice {
    pub name: String,
    pub compactions: u32,
    pub level: Level,
    pub post: Post,
}

/// How the notice's board post went. A failed post is kept here and said on stderr, so the owner
/// learns of it without the agent ever stopping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Post {
    /// `hylla_card_create` while no card is on the board, `hylla_card_comment` once one is.
    pub tool: String,
    pub card_key: String,
    pub posted: bool,
    pub error: Option<String>,
    /// Why the run dir the post's mint made could not be removed, when it could not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup_error: Option<String>,
}

pub(crate) fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T, LaunchError> {
    let bytes = std::fs::read(path).map_err(io(path))?;
    serde_json::from_slice(&bytes).map_err(|source| LaunchError::Json {
        path: path.to_owned(),
        source,
    })
}

/// Writes a records file, readable by the owner alone. Every JSON file the launcher writes is a
/// records file.
pub(crate) fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), LaunchError> {
    let mut text = serde_json::to_string_pretty(value).map_err(|source| LaunchError::Json {
        path: path.to_owned(),
        source,
    })?;
    text.push('\n');
    write_with_mode(path, text.as_bytes(), RECORDS_FILE_MODE)
}

/// Writes a records file as the bytes given, readable by the owner alone.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> Result<(), LaunchError> {
    write_with_mode(path, bytes, RECORDS_FILE_MODE)
}

/// Writes a records file the owner alone may read and run.
pub(crate) fn write_owner_script(path: &Path, bytes: &[u8]) -> Result<(), LaunchError> {
    write_with_mode(path, bytes, RECORDS_SCRIPT_MODE)
}

/// The mode of the spawn script in the records.
const RECORDS_SCRIPT_MODE: u32 = 0o700;

/// Writes a file in the home.
pub(crate) fn write_file(path: &Path, bytes: &[u8]) -> Result<(), LaunchError> {
    write_with_mode(path, bytes, HOME_FILE_MODE)
}

/// Writes through a temporary sibling and a rename, so a reader never sees half a file. The
/// sibling is made new, never opened through what is already there, so a link planted under its
/// name cannot carry the write out of its folder.
fn write_with_mode(path: &Path, bytes: &[u8], mode: u32) -> Result<(), LaunchError> {
    use std::os::unix::fs::OpenOptionsExt;

    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(io(dir))?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp-launcher");
    let tmp = PathBuf::from(tmp);
    match std::fs::remove_file(&tmp) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(io(&tmp)(e)),
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&tmp)
        .map_err(io(&tmp))?;
    file.write_all(bytes).map_err(io(&tmp))?;
    drop(file);
    std::fs::rename(&tmp, path).map_err(io(path))
}

/// `path` as UTF-8, or the typed refusal naming it.
pub(crate) fn utf8(path: PathBuf) -> Result<Utf8PathBuf, LaunchError> {
    Utf8PathBuf::from_path_buf(path).map_err(|path| LaunchError::NotUtf8 { path })
}
