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

/// The plugins every agent gets, relative to the launcher's folder: a JSON list of folders, each
/// absolute or starting `~/` for the user home.
pub const PLUGINS_DEFAULT: &str = "plugins.json";

/// The folders `<source>/.hylla/launcher/plugins.json` lists, `~/` resolved against
/// `user_home`; none when the file is absent. Anything but a list of such strings is refused.
pub fn plugins(source: &Path, user_home: Option<&Path>) -> Result<Vec<PathBuf>, LaunchError> {
    let path = source.join(LAUNCHER_DIR).join(PLUGINS_DEFAULT);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(crate::error::io(&path)(e)),
    };
    let bad = |why: &str| LaunchError::PluginsDefault {
        path: path.clone(),
        why: why.to_owned(),
    };
    let list: Vec<String> = serde_json::from_slice(&bytes).map_err(|e| bad(&e.to_string()))?;
    list.into_iter()
        .map(|entry| home_path(&entry, user_home).map_err(|why| bad(&why)))
        .collect()
}

/// `entry` as a path: absolute as written, or `~/…` under `user_home`.
fn home_path(entry: &str, user_home: Option<&Path>) -> Result<PathBuf, String> {
    match entry.strip_prefix("~/") {
        Some(rest) => user_home
            .map(|home| home.join(rest))
            .ok_or_else(|| format!("{entry:?} names ~/ but no user home is known")),
        None if Path::new(entry).is_absolute() => Ok(PathBuf::from(entry)),
        None => Err(format!("{entry:?} is neither absolute nor under ~/")),
    }
}

/// The Claude Code profiles an agent may run with, relative to the launcher's folder: a JSON
/// object from a profile name to its config folder (the one `CLAUDE_CONFIG_DIR` names), each
/// absolute or starting `~/`.
pub const PROFILES_DEFAULT: &str = "profiles.json";

/// The profile no file declares: the agent's own config folder, holding only what the launcher
/// copies in. It is the default.
pub const OWN_PROFILE: &str = "own";

/// The profiles `<source>/.hylla/launcher/profiles.json` declares, by name, `~/` resolved; none
/// when the file is absent. A name that is no slug, or is [`OWN_PROFILE`], is refused.
pub fn profiles(
    source: &Path,
    user_home: Option<&Path>,
) -> Result<std::collections::BTreeMap<String, PathBuf>, LaunchError> {
    let path = source.join(LAUNCHER_DIR).join(PROFILES_DEFAULT);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Default::default()),
        Err(e) => return Err(crate::error::io(&path)(e)),
    };
    let bad = |why: String| LaunchError::ProfilesDefault {
        path: path.clone(),
        why,
    };
    let map: std::collections::BTreeMap<String, String> =
        serde_json::from_slice(&bytes).map_err(|e| bad(e.to_string()))?;
    let mut out = std::collections::BTreeMap::new();
    for (name, entry) in map {
        if name == OWN_PROFILE || !crate::constitution::is_slug(&name) {
            return Err(bad(format!(
                "the profile name {name:?} is reserved or not a plain slug"
            )));
        }
        out.insert(name, home_path(&entry, user_home).map_err(bad)?);
    }
    Ok(out)
}

/// `<source>/.hylla/launcher/mcp.json`.
pub fn mcp_config(source: &Path) -> PathBuf {
    source.join(LAUNCHER_DIR).join(MCP_DEFAULT)
}
