//! The agent's settings: the owner's declared copy merged with the launcher's own layer into the
//! one file passed with `--settings`, and the checks that keep the agent inside Claude Code's
//! sandbox and out of its own records.
//!
//! The records hold what the launcher runs outside the sandbox (the record's programs, the
//! compaction hook), so no path the agent may write can reach them. Claude Code's sandbox lets
//! a Bash command write the working folder (the home), each `--add-dir` folder, the per-user
//! temp folder, and every `sandbox.filesystem.allowWrite` and `permissions.additionalDirectories`
//! entry of every settings layer it loads. The home and the worktrees are checked where they are
//! recorded; this module checks the rest.

use std::path::{Component, Path, PathBuf};

use camino::Utf8Path;
use serde_json::{Map, Value, json};

use crate::error::{LaunchError, io};
use crate::home::existing_prefix;
use crate::record::PERMISSION_MODES;

/// What the launcher adds to the owner's settings.
pub struct Layer<'a> {
    /// The PostCompact hook's command and its timeout in seconds.
    pub hook_command: String,
    pub hook_timeout: u64,
    /// Denied to the agent's file tools and to the sandbox, whatever the owner's settings allow.
    pub records_root: &'a Utf8Path,
    /// Its `.claude` folder is denied to the agent's file tools: Claude Code loads settings,
    /// skills, subagents and commands from there, and each can carry a hook that runs outside
    /// the sandbox.
    pub home: &'a Utf8Path,
    /// The user config folder, whose settings, rules, skills, subagents, commands, hooks and
    /// plugins are denied to the agent's file tools for the same reason.
    pub user_config: Option<&'a Path>,
}

/// What in the user config folder Claude Code loads into every session, as `Edit` rule tails.
const USER_CONFIG_DENIED: [&str; 8] = [
    "settings.json",
    "settings.local.json",
    "CLAUDE.md",
    "skills/**",
    "agents/**",
    "commands/**",
    "hooks/**",
    "plugins/**",
];

/// The user config folder Claude Code reads: `CLAUDE_CONFIG_DIR` when set, else `~/.claude`.
pub fn user_config_dir(config_dir: Option<&Path>, user_home: Option<&Path>) -> Option<PathBuf> {
    config_dir
        .map(Path::to_owned)
        .or_else(|| user_home.map(|h| h.join(".claude")))
}

/// The owner's settings at `path`, read and required to be a JSON object.
pub fn read(path: &Path) -> Result<(Vec<u8>, Value), LaunchError> {
    let bytes = std::fs::read(path).map_err(io(path))?;
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|source| LaunchError::SettingsNotJson {
            path: path.to_owned(),
            source,
        })?;
    if !value.is_object() {
        return Err(LaunchError::SettingsNotObject {
            path: path.to_owned(),
        });
    }
    Ok((bytes, value))
}

/// The user's own settings, which Claude Code loads beneath the flag layer and whose write
/// paths merge with it. None when the user config folder is unknown or holds none.
pub fn read_user(user_config: Option<&Path>) -> Result<Option<(PathBuf, Value)>, LaunchError> {
    let Some(user_config) = user_config else {
        return Ok(None);
    };
    let path = user_config.join("settings.json");
    match std::fs::symlink_metadata(&path) {
        Ok(_) => {}
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(None);
        }
        Err(e) => return Err(io(&path)(e)),
    }
    let (_, value) = read(&path)?;
    Ok(Some((path, value)))
}

/// `declared` with the launcher's layer added: the PostCompact hook after the owner's own; a deny
/// on the records for the file tools (an `Edit` rule) and for the sandbox (`denyWrite`), so even
/// a write the checks below miss is refused; and `Edit` denies on what Claude Code loads as
/// configuration, because the file tools run outside the sandbox and a deny rule binds in every
/// permission mode.
pub fn merge(declared: &Value, path: &Path, layer: &Layer) -> Result<Value, LaunchError> {
    let mut root = declared
        .as_object()
        .cloned()
        .ok_or_else(|| LaunchError::SettingsNotObject {
            path: path.to_owned(),
        })?;
    let hooks = object(&mut root, "hooks", "hooks", path)?;
    array(hooks, "PostCompact", "hooks.PostCompact", path)?.push(json!({"hooks": [
        {"type": "command", "command": layer.hook_command, "timeout": layer.hook_timeout}
    ]}));
    let permissions = object(&mut root, "permissions", "permissions", path)?;
    let deny = array(permissions, "deny", "permissions.deny", path)?;
    // An absolute path in a permission rule takes a second leading slash.
    deny.push(json!(format!("Edit(/{}/**)", layer.records_root)));
    deny.push(json!(format!("Edit(/{}/.claude/**)", layer.home)));
    if let Some(config) = layer.user_config {
        let mut folders = vec![config.to_owned()];
        // A rule matches the path the tool is given, which may run through a link or not.
        if let Ok(canonical) = std::fs::canonicalize(config)
            && canonical != config
        {
            folders.push(canonical);
        }
        for folder in folders {
            for tail in USER_CONFIG_DENIED {
                deny.push(json!(format!("Edit(/{}/{tail})", folder.display())));
            }
        }
    }
    let sandbox = object(&mut root, "sandbox", "sandbox", path)?;
    let filesystem = object(sandbox, "filesystem", "sandbox.filesystem", path)?;
    array(
        filesystem,
        "denyWrite",
        "sandbox.filesystem.denyWrite",
        path,
    )?
    .push(json!(layer.records_root.as_str()));
    Ok(Value::Object(root))
}

fn object<'a>(
    parent: &'a mut Map<String, Value>,
    name: &str,
    key: &'static str,
    path: &Path,
) -> Result<&'a mut Map<String, Value>, LaunchError> {
    parent
        .entry(name)
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or_else(|| LaunchError::SettingsShape {
            path: path.to_owned(),
            key,
            want: "an object",
        })
}

fn array<'a>(
    parent: &'a mut Map<String, Value>,
    name: &str,
    key: &'static str,
    path: &Path,
) -> Result<&'a mut Vec<Value>, LaunchError> {
    parent
        .entry(name)
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| LaunchError::SettingsShape {
            path: path.to_owned(),
            key,
            want: "a list",
        })
}

/// One settings file Claude Code loads for the agent: its path and its value.
pub type Loaded<'a> = (&'a Path, &'a Value);

/// The layer whose value at `pointer` Claude Code uses: the merged flag layer when it sets one,
/// else the user's, which it outranks.
fn effective<'a>(
    merged: Loaded<'a>,
    user: Option<Loaded<'a>>,
    pointer: &str,
) -> Option<Loaded<'a>> {
    [Some(merged), user]
        .into_iter()
        .flatten()
        .find_map(|(path, value)| {
            value
                .pointer(pointer)
                .filter(|v| !v.is_null())
                .map(|v| (path, v))
        })
}

/// Refuses settings that would let a command run outside the sandbox: the sandbox off, a
/// sandbox that falls back to no sandbox when it cannot start, the model's unsandboxed retry,
/// commands excluded from it, or its filesystem layer off. The three switches must be set in the
/// merged layer itself; the filesystem switch and the excluded commands are read from the user's
/// settings too, since one falls through to them and the other merges with them.
pub fn check_sandbox(merged: Loaded, user: Option<Loaded>) -> Result<(), LaunchError> {
    let (path, merged_value) = merged;
    let sandbox = &merged_value["sandbox"];
    let off = |path: &Path, key, want| {
        Err(LaunchError::SandboxOff {
            path: path.to_owned(),
            key,
            want,
        })
    };
    if sandbox["enabled"] != Value::Bool(true) {
        return off(path, "sandbox.enabled", "true");
    }
    if sandbox["failIfUnavailable"] != Value::Bool(true) {
        return off(path, "sandbox.failIfUnavailable", "true");
    }
    if sandbox["allowUnsandboxedCommands"] != Value::Bool(false) {
        return off(path, "sandbox.allowUnsandboxedCommands", "false");
    }
    for (path, value) in [Some(merged), user].into_iter().flatten() {
        match &value["sandbox"]["excludedCommands"] {
            Value::Null => {}
            Value::Array(list) if list.is_empty() => {}
            _ => return off(path, "sandbox.excludedCommands", "unset or empty"),
        }
    }
    if let Some((path, value)) = effective(merged, user, "/sandbox/filesystem/disabled")
        && *value != Value::Bool(false)
    {
        return off(path, "sandbox.filesystem.disabled", "unset or false");
    }
    Ok(())
}

/// Refuses settings under which Claude Code runs no hooks, so the compaction hook would never
/// count a compaction. Any value but false is taken as on, which only makes the check stricter.
pub fn check_hooks_on(merged: Loaded, user: Option<Loaded>) -> Result<(), LaunchError> {
    match effective(merged, user, "/disableAllHooks") {
        Some((path, value)) if *value != Value::Bool(false) => Err(LaunchError::HooksDisabled {
            path: path.to_owned(),
        }),
        _ => Ok(()),
    }
}

/// Variables a settings `env` block may not set, because Claude Code copies them into its own
/// environment and each moves what the launcher checked from the process's: the per-user temp
/// folder, the loading of worktrees' CLAUDE.md, and the user config folder.
const REFUSED_ENV: [&str; 3] = [
    "CLAUDE_CODE_TMPDIR",
    crate::isolation::ADDED_DIR_INSTRUCTIONS_VAR,
    "CLAUDE_CONFIG_DIR",
];

/// Refuses a settings `env` block, in the merged or the user's settings, that sets one of
/// [`REFUSED_ENV`].
pub fn check_settings_env(merged: Loaded, user: Option<Loaded>) -> Result<(), LaunchError> {
    for (path, value) in [Some(merged), user].into_iter().flatten() {
        let Some(env) = value.get("env").and_then(Value::as_object) else {
            continue;
        };
        if let Some(var) = REFUSED_ENV.into_iter().find(|var| env.contains_key(*var)) {
            return Err(LaunchError::SettingsEnvRefused {
                path: path.to_owned(),
                var,
            });
        }
    }
    Ok(())
}

/// The mode Claude Code takes that the launcher refuses: it skips the permission checks the
/// launcher's layer of rules relies on.
const REFUSED_PERMISSION_MODE: &str = "bypassPermissions";

/// Refuses a mode Claude Code does not take, and [`REFUSED_PERMISSION_MODE`].
pub fn check_permission_mode(mode: &str) -> Result<(), LaunchError> {
    if mode == REFUSED_PERMISSION_MODE {
        return Err(LaunchError::PermissionModeRefused {
            mode: mode.to_owned(),
        });
    }
    if PERMISSION_MODES.contains(&mode) {
        return Ok(());
    }
    Err(LaunchError::BadPermissionMode {
        mode: mode.to_owned(),
        known: PERMISSION_MODES,
    })
}

/// Where the paths the agent may write come from, beyond its home and worktrees.
pub struct Scope<'a> {
    pub home: &'a Utf8Path,
    pub user_home: Option<&'a Path>,
    /// The user config folder, from [`user_config_dir`].
    pub user_config: Option<&'a Path>,
    /// The folder holding the file passed with `--settings`, which a `/path` permission rule in
    /// it may be anchored at.
    pub settings_dir: &'a Path,
    /// `CLAUDE_CODE_TMPDIR`, or None for `/tmp`.
    pub tmp_root: Option<&'a Path>,
    pub uid: u32,
}

/// What an `Edit` allow rule lets the sandbox write, in the sandbox's own path form, or None for
/// a rule on another tool. `Edit` alone names everything. Permission rules take `//` for the
/// root, `~/` for the user home, `/` for the settings source and anything else for the working
/// folder; the second is reported as anchored, the third as relative.
fn edit_rule(rule: &str) -> Option<(Anchor, &str)> {
    let spec = match rule.strip_prefix("Edit") {
        Some("") => return Some((Anchor::Root, "/")),
        Some(rest) => rest.strip_prefix('(')?.strip_suffix(')')?,
        None => return None,
    };
    Some(match spec {
        "" => (Anchor::Root, "/"),
        s if s.starts_with("//") => (Anchor::Root, &s[1..]),
        s if s.starts_with('~') => (Anchor::Root, s),
        s if s.starts_with('/') => (Anchor::Source, &s[1..]),
        s => (Anchor::Working, s.strip_prefix("./").unwrap_or(s)),
    })
}

/// What an `Edit` rule's path counts from.
#[derive(Clone, Copy)]
enum Anchor {
    /// The path is absolute or under the user home as written.
    Root,
    /// The settings source, which Claude Code does not document for a `--settings` file.
    Source,
    /// The working folder.
    Working,
}

/// The settings keys that add paths the sandbox lets the agent write, as JSON pointers and by
/// name.
const WRITE_KEYS: [(&str, &str); 2] = [
    (
        "/sandbox/filesystem/allowWrite",
        "sandbox.filesystem.allowWrite",
    ),
    (
        "/permissions/additionalDirectories",
        "permissions.additionalDirectories",
    ),
];

/// Refuses a write path that is, holds or sits inside `records_root`: the per-user temp folder,
/// and every write-path entry and `Edit` allow rule of the merged settings and the user's own,
/// since Claude Code grants the sandbox write on each. Where Claude Code does not document the
/// base of a relative entry, it is judged against every base it might use, which only makes the
/// check stricter.
pub fn check_write_scope(
    merged: Loaded,
    user: Option<Loaded>,
    scope: &Scope,
    records_root: &Utf8Path,
) -> Result<(), LaunchError> {
    let records = resolve(records_root.as_std_path())?;
    let tmp = scope
        .tmp_root
        .unwrap_or(Path::new("/tmp"))
        .join(format!("claude-{}", scope.uid));
    check_one("Claude Code's per-user temp folder", &tmp, &records)?;

    let home = scope.home.as_std_path().to_owned();
    let config: Vec<PathBuf> = scope.user_config.map(Path::to_owned).into_iter().collect();
    // Sandbox entries: relative to the project for project settings and to the user config
    // folder for user settings; a `--settings` file's base is undocumented.
    let sandbox_bases = [
        std::iter::once(home.clone())
            .chain(config.clone())
            .collect(),
        config.clone(),
    ];
    let working = [home.clone()];
    // A `/path` rule's settings source: undocumented for a `--settings` file, so every folder
    // it might be; for the user's settings, the config folder or the user home.
    let user_source: Vec<PathBuf> = config
        .iter()
        .cloned()
        .chain(scope.user_home.map(Path::to_owned))
        .collect();
    let flag_source: Vec<PathBuf> = std::iter::once(home)
        .chain(user_source.iter().cloned())
        .chain(std::iter::once(scope.settings_dir.to_owned()))
        .collect();
    let sources = [flag_source, user_source];

    let layers = std::iter::once(merged).chain(user);
    for (((path, value), bases), source) in layers.zip(&sandbox_bases).zip(&sources) {
        for (pointer, key) in WRITE_KEYS {
            let source_name = format!("{key} in {}", path.display());
            for entry in string_list(value, pointer, key, path, &source_name)? {
                check_entry(&source_name, entry, bases, scope, &records)?;
            }
        }
        let source_name = format!("an Edit allow rule in {}", path.display());
        let rules = string_list(
            value,
            "/permissions/allow",
            "permissions.allow",
            path,
            &source_name,
        )?;
        for rule in rules {
            let Some((anchor, entry)) = edit_rule(rule) else {
                continue;
            };
            let bases = match anchor {
                Anchor::Root => &[][..],
                Anchor::Source => &source[..],
                Anchor::Working => &working[..],
            };
            let source_name = format!("the Edit allow rule {rule:?} in {}", path.display());
            check_entry(&source_name, entry, bases, scope, &records)?;
        }
    }
    Ok(())
}

/// The strings at `pointer`, which must be a list of them when set.
fn string_list<'v>(
    value: &'v Value,
    pointer: &str,
    key: &'static str,
    path: &Path,
    source_name: &str,
) -> Result<Vec<&'v str>, LaunchError> {
    let entries = match value.pointer(pointer) {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(list)) => list,
        Some(_) => {
            return Err(LaunchError::SettingsShape {
                path: path.to_owned(),
                key,
                want: "a list",
            });
        }
    };
    entries
        .iter()
        .map(|entry| {
            entry
                .as_str()
                .ok_or_else(|| LaunchError::WritePathUnresolved {
                    source_name: source_name.to_owned(),
                    entry: entry.to_string(),
                })
        })
        .collect()
}

fn check_entry(
    source_name: &str,
    entry: &str,
    bases: &[PathBuf],
    scope: &Scope,
    records: &Path,
) -> Result<(), LaunchError> {
    let found = candidates(entry, bases, scope.user_home).ok_or_else(|| {
        LaunchError::WritePathUnresolved {
            source_name: source_name.to_owned(),
            entry: entry.to_owned(),
        }
    })?;
    for candidate in found {
        check_one(source_name, &candidate, records)?;
    }
    Ok(())
}

fn check_one(source_name: &str, path: &Path, records: &Path) -> Result<(), LaunchError> {
    let resolved = resolve(path)?;
    if resolved.starts_with(records) || records.starts_with(&resolved) {
        return Err(LaunchError::WriteScopeCoversRecords {
            source_name: source_name.to_owned(),
            path: resolved,
            records: records.to_owned(),
        });
    }
    Ok(())
}

/// The folders one entry may name, by Claude Code's sandbox path prefixes: `/` and `//` from the
/// root, `~/` from the user home, anything else from each base. A pattern counts from the folder
/// before its first wildcard, which holds everything it can match. None when a `~` entry has no
/// user home to resolve against.
fn candidates(entry: &str, bases: &[PathBuf], user_home: Option<&Path>) -> Option<Vec<PathBuf>> {
    let plain = match entry.find(['*', '?', '[', '{']) {
        Some(at) => {
            let before = &entry[..at];
            &before[..before.rfind('/').map_or(0, |slash| slash + 1)]
        }
        None => entry,
    };
    if plain.starts_with('/') {
        return Some(vec![PathBuf::from(plain)]);
    }
    if plain == "~" || plain.starts_with("~/") {
        let rest = plain.trim_start_matches('~').trim_start_matches('/');
        return Some(vec![user_home?.join(rest)]);
    }
    Some(bases.iter().map(|base| base.join(plain)).collect())
}

/// `path` with `.` and `..` taken lexically, then its longest existing part resolved, so a link
/// on the way is followed as the sandbox follows it.
fn resolve(path: &Path) -> Result<PathBuf, LaunchError> {
    let mut lexical = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                lexical.pop();
            }
            other => lexical.push(other),
        }
    }
    match existing_prefix(&lexical)? {
        Some((found, canonical)) => {
            let rest = lexical.strip_prefix(found).unwrap_or(Path::new(""));
            if rest.as_os_str().is_empty() {
                Ok(canonical)
            } else {
                Ok(canonical.join(rest))
            }
        }
        None => Ok(lexical),
    }
}
