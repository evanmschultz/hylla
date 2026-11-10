//! What `new` takes when it is told only a name and a role: the repo it is called from, the
//! role's settings file, the board MCP config, and the skills the document gives the role. Each
//! comes from a file in the repo, so changing a default is an edit there, never here.

use std::path::{Path, PathBuf};

use crate::constitution::DOCUMENT;
use crate::error::LaunchError;

/// The launcher's folder in the repo, relative to its root.
pub const LAUNCHER_DIR: &str = ".hylla/launcher";
/// Each role's Claude Code settings, relative to the launcher's folder.
pub const ROLES_DIR: &str = "roles";
/// The board MCP config every agent starts from, relative to the launcher's folder.
pub const MCP_DEFAULT: &str = "mcp.json";

/// The nearest folder at or above `dir` holding the constitution document.
pub fn find_source(dir: &Path) -> Result<PathBuf, LaunchError> {
    dir.ancestors()
        .find(|d| d.join(DOCUMENT).is_file())
        .map(Path::to_path_buf)
        .ok_or_else(|| LaunchError::NoSource {
            dir: dir.to_owned(),
        })
}

/// `<source>/.hylla/launcher/roles/<role>.settings.json`, refused by name when it is absent.
pub fn role_settings(source: &Path, role: &str) -> Result<PathBuf, LaunchError> {
    let path = source
        .join(LAUNCHER_DIR)
        .join(ROLES_DIR)
        .join(format!("{role}.settings.json"));
    if path.is_file() {
        Ok(path)
    } else {
        Err(LaunchError::NoRoleSettings {
            role: role.to_owned(),
            path,
        })
    }
}

/// `<source>/.hylla/launcher/mcp.json`.
pub fn mcp_config(source: &Path) -> PathBuf {
    source.join(LAUNCHER_DIR).join(MCP_DEFAULT)
}
