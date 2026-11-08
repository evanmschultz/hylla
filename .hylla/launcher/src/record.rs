//! The launcher's own files in a home: the agent record, the stamp of what it generated, the
//! compaction count, and the compaction notice.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use camino::Utf8PathBuf;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::error::{LaunchError, io};

/// The folder in a home that only the launcher writes.
pub const LAUNCHER_DIR: &str = ".launcher";
pub const RECORD_FILE: &str = ".launcher/agent.json";
pub const STAMP_FILE: &str = ".launcher/stamp.json";
pub const STATE_FILE: &str = ".launcher/state.json";
pub const NOTICE_FILE: &str = ".launcher/notice.json";
pub const HOOKS_FILE: &str = ".launcher/hooks.json";
pub const AGENTS_FILE: &str = "AGENTS.md";
pub const SETTINGS_FILE: &str = ".claude/settings.json";
pub const MCP_FILE: &str = "mcp.json";

/// The compaction count at which the owner is told to plan a drain, unless `new` declares another.
pub const DEFAULT_COMPACTION_WARN: u32 = 2;
/// The compaction count at which the owner is told to drain now, unless `new` declares another.
pub const DEFAULT_COMPACTION_ALARM: u32 = 5;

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
    pub model: Option<String>,
    /// Extra claude arguments, passed as declared.
    pub args: Vec<String>,
    /// Canonical paths, in the order they are added to the session.
    pub worktrees: Vec<Utf8PathBuf>,
    pub compaction_warn: u32,
    /// Always above `compaction_warn`.
    pub compaction_alarm: u32,
    pub restart_prompt: String,
}

/// The digest of each generated file as last written, keyed by its path in the home.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stamp {
    pub files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub compactions: u32,
}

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
}

pub(crate) fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T, LaunchError> {
    let bytes = std::fs::read(path).map_err(io(path))?;
    serde_json::from_slice(&bytes).map_err(|source| LaunchError::Json {
        path: path.to_owned(),
        source,
    })
}

pub(crate) fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), LaunchError> {
    let mut text = serde_json::to_string_pretty(value).map_err(|source| LaunchError::Json {
        path: path.to_owned(),
        source,
    })?;
    text.push('\n');
    write_file(path, text.as_bytes())
}

/// Writes through a temporary sibling and a rename, so a reader never sees half a file. The
/// sibling is made new, never opened through what is already there, so a link planted under its
/// name cannot carry the write out of the home.
pub(crate) fn write_file(path: &Path, bytes: &[u8]) -> Result<(), LaunchError> {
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
