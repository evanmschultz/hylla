//! Cross-window authority for the selected theme and custom-theme inventory.
//!
//! THA1 deliberately exposes a read-only snapshot. Mutations are added in the
//! next dependency-ordered unit. State is stored as immutable, revision-named
//! files. A fully-synced temporary file is published without replacing an
//! existing revision. Unix also syncs the containing directory; `std` exposes
//! no equivalent portable directory flush on every desktop platform, so power
//! loss durability remains subject to the host filesystem and OS guarantees.
//! The advisory lock coordinates cooperating processes. Its identity is checked
//! after acquisition and before release to detect namespace drift, but a
//! pathname lock cannot prevent a malicious same-user process from continuously
//! replacing directory entries.

use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use fs2::FileExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Manager, State};
use tempfile::Builder as TempFileBuilder;

const SCHEMA_VERSION: u32 = 1;
const STATE_DIR: &str = "terax-theme-authority-v1";
const LOCK_FILE: &str = "terax-theme-authority-v1.lock";
const STATE_PREFIX: &str = "state-";
const STATE_SUFFIX: &str = ".json";
const LEGACY_THEMES_FILE: &str = "terax-custom-themes.json";
const LEGACY_SETTINGS_FILE: &str = "terax-settings.json";
const DEFAULT_THEME_ID: &str = "terax-default";
const MAX_STATE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_RECORDS: usize = 512;
const MAX_DIAGNOSTICS: usize = 512;
const MAX_STATE_DIR_ENTRIES: usize = 1_024;
const MAX_SAFE_INTEGER_REVISION: u64 = 9_007_199_254_740_991;

const BUILTIN_THEME_IDS: &[&str] = &[
    "terax-default",
    "claude",
    "kanagawa",
    "kanagawa-dragon",
    "tokyo-night",
    "catppuccin",
    "rose-pine",
    "everforest",
    "nord",
    "gruvbox",
    "dracula",
    "solarized",
    "tide",
    "sage",
    "caffeine",
];

#[derive(Default)]
pub struct ThemeAuthorityState {
    process_lock: Arc<Mutex<()>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ThemeAuthorityDocument {
    schema_version: u32,
    revision: u64,
    selected_theme_id: String,
    records: Vec<Value>,
    #[serde(default)]
    migration_diagnostics: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ThemeConflict {
    pub index: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ThemeAuthoritySnapshot {
    pub schema_version: u32,
    pub revision: u64,
    pub selected_theme_id: String,
    pub records: Vec<Value>,
    pub usable_records: Vec<Value>,
    pub conflicts: Vec<ThemeConflict>,
    pub migration_diagnostics: Vec<String>,
}

#[derive(Debug)]
struct AuthorityPaths {
    app_data: PathBuf,
    state_dir: PathBuf,
    lock_file: PathBuf,
}

impl AuthorityPaths {
    fn new(app_data: PathBuf) -> Self {
        Self {
            state_dir: app_data.join(STATE_DIR),
            lock_file: app_data.join(LOCK_FILE),
            app_data,
        }
    }
}

fn read_bounded_json(path: &Path) -> Result<Value, String> {
    let file = open_existing_data_file(path)?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if !metadata.file_type().is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(format!("{} is not a regular file", path.display()));
        }
    }
    if metadata.len() > MAX_STATE_BYTES {
        return Err(format!(
            "{} exceeds the {} byte authority limit",
            path.display(),
            MAX_STATE_BYTES
        ));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(MAX_STATE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_STATE_BYTES {
        return Err(format!(
            "{} exceeds the {} byte authority limit",
            path.display(),
            MAX_STATE_BYTES
        ));
    }
    serde_json::from_slice(&bytes).map_err(|error| {
        format!(
            "failed to parse theme authority {}: {error}",
            path.display()
        )
    })
}

#[cfg(unix)]
fn open_existing_data_file(path: &Path) -> Result<File, String> {
    use std::os::unix::fs::OpenOptionsExt;

    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|error| error.to_string())
}

#[cfg(windows)]
fn open_existing_data_file(path: &Path) -> Result<File, String> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;

    OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|error| error.to_string())
}

#[cfg(not(any(unix, windows)))]
fn open_existing_data_file(path: &Path) -> Result<File, String> {
    File::open(path).map_err(|error| error.to_string())
}

fn state_revision_from_name(name: &str) -> Option<u64> {
    let revision = name
        .strip_prefix(STATE_PREFIX)?
        .strip_suffix(STATE_SUFFIX)?
        .parse()
        .ok()?;
    (name == state_filename(revision)).then_some(revision)
}

fn scan_state_dir(state_dir: &Path) -> Result<(usize, Option<(u64, PathBuf)>), String> {
    let entries = match fs::read_dir(state_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok((0, None)),
        Err(error) => return Err(error.to_string()),
    };
    let mut latest: Option<(u64, PathBuf)> = None;
    let mut directory_entries = 0usize;
    for entry in entries {
        let entry = entry.map_err(|error| error.to_string())?;
        directory_entries = directory_entries.saturating_add(1);
        if directory_entries > MAX_STATE_DIR_ENTRIES {
            return Err(format!(
                "theme authority contains more than {MAX_STATE_DIR_ENTRIES} directory entries"
            ));
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let Some(revision) = state_revision_from_name(&name) else {
            continue;
        };
        if latest
            .as_ref()
            .is_none_or(|(current, _)| revision > *current)
        {
            latest = Some((revision, entry.path()));
        }
    }
    Ok((directory_entries, latest))
}

fn latest_state_path(state_dir: &Path) -> Result<Option<(u64, PathBuf)>, String> {
    scan_state_dir(state_dir).map(|(_, latest)| latest)
}

fn validate_document(
    document: &ThemeAuthorityDocument,
    filename_revision: u64,
) -> Result<(), String> {
    if document.schema_version != SCHEMA_VERSION {
        return Err(format!(
            "unsupported theme authority schema {}",
            document.schema_version
        ));
    }
    if document.revision != filename_revision || document.revision == 0 {
        return Err("theme authority revision does not match its filename".to_owned());
    }
    if document.revision > MAX_SAFE_INTEGER_REVISION {
        return Err(format!(
            "theme authority revision exceeds JavaScript's safe integer limit ({MAX_SAFE_INTEGER_REVISION})"
        ));
    }
    if document.records.len() > MAX_RECORDS {
        return Err(format!(
            "theme authority contains more than {MAX_RECORDS} records"
        ));
    }
    if document.migration_diagnostics.len() > MAX_DIAGNOSTICS {
        return Err("theme authority contains too many diagnostics".to_owned());
    }
    Ok(())
}

fn load_document(paths: &AuthorityPaths) -> Result<Option<ThemeAuthorityDocument>, String> {
    let Some((revision, path)) = latest_state_path(&paths.state_dir)? else {
        return Ok(None);
    };
    let value = read_bounded_json(&path)?;
    let document: ThemeAuthorityDocument = serde_json::from_value(value)
        .map_err(|error| format!("invalid theme authority document: {error}"))?;
    validate_document(&document, revision)?;
    Ok(Some(document))
}

fn state_filename(revision: u64) -> String {
    format!("{STATE_PREFIX}{revision:020}{STATE_SUFFIX}")
}

fn sync_parent(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        File::open(path)
            .and_then(|directory| directory.sync_all())
            .map_err(|error| error.to_string())
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

fn persist_document(
    paths: &AuthorityPaths,
    document: &ThemeAuthorityDocument,
) -> Result<(), String> {
    validate_document(document, document.revision)?;
    ensure_state_dir(&paths.state_dir)?;
    let (directory_entries, _) = scan_state_dir(&paths.state_dir)?;
    // `tempfile::persist_noclobber` may fall back to hard-linking the target
    // before unlinking the temporary name. Reserve both directory entries so
    // an interruption between those operations cannot exceed the scan cap.
    let publication_limit = MAX_STATE_DIR_ENTRIES - 1;
    if directory_entries >= publication_limit {
        return Err(format!(
            "theme authority cannot publish with {publication_limit} or more existing directory entries"
        ));
    }
    let bytes = serde_json::to_vec_pretty(document).map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_STATE_BYTES {
        return Err(format!(
            "theme authority exceeds the {MAX_STATE_BYTES} byte limit"
        ));
    }
    let target = paths.state_dir.join(state_filename(document.revision));
    let mut temporary = TempFileBuilder::new()
        .prefix(".theme-state-tmp-")
        .suffix(".tmp")
        .tempfile_in(&paths.state_dir)
        .map_err(|error| error.to_string())?;
    temporary
        .write_all(&bytes)
        .and_then(|()| temporary.as_file().sync_all())
        .map_err(|error| error.to_string())?;
    temporary
        .persist_noclobber(&target)
        .map_err(|error| error.error.to_string())?;
    sync_parent(&paths.state_dir)
}

fn ensure_state_dir(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_dir() && !metadata.file_type().is_symlink() => {
            Ok(())
        }
        Ok(_) => Err(format!(
            "{} is not a regular authority directory",
            path.display()
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(path).map_err(|error| error.to_string())?;
            let metadata = fs::symlink_metadata(path).map_err(|error| error.to_string())?;
            if metadata.file_type().is_dir() && !metadata.file_type().is_symlink() {
                Ok(())
            } else {
                Err(format!(
                    "{} is not a regular authority directory",
                    path.display()
                ))
            }
        }
        Err(error) => Err(error.to_string()),
    }
}

#[cfg(unix)]
fn open_lock_file(path: &Path) -> Result<File, String> {
    use std::os::unix::fs::OpenOptionsExt;

    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|error| error.to_string())
}

#[cfg(windows)]
fn open_lock_file(path: &Path) -> Result<File, String> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;

    // Open the reparse point itself so verification cannot be bypassed by
    // following a symlink or junction to a different lock inode.
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|error| error.to_string())
}

#[cfg(windows)]
fn open_existing_lock_file(path: &Path) -> Result<File, String> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;

    OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|error| error.to_string())
}

#[cfg(windows)]
fn windows_file_identity(file: &File) -> Result<(u32, u64), String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };

    let mut information = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `file` owns a live handle for the duration of this call, and
    // `information` is a valid writable output buffer of the required type.
    let succeeded = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut information) };
    if succeeded == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok((
        information.dwVolumeSerialNumber,
        (u64::from(information.nFileIndexHigh) << 32) | u64::from(information.nFileIndexLow),
    ))
}

#[cfg(not(any(unix, windows)))]
fn open_lock_file(path: &Path) -> Result<File, String> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(|error| error.to_string())
}

#[cfg(unix)]
fn verify_lock_file(file: &File, path: &Path) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;

    let opened = file.metadata().map_err(|error| error.to_string())?;
    let linked = fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if !opened.file_type().is_file()
        || !linked.file_type().is_file()
        || linked.file_type().is_symlink()
        || opened.dev() != linked.dev()
        || opened.ino() != linked.ino()
    {
        return Err(format!(
            "{} is not the opened regular authority lock file",
            path.display()
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn verify_lock_file(file: &File, path: &Path) -> Result<(), String> {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

    let opened = file.metadata().map_err(|error| error.to_string())?;
    let linked_file = open_existing_lock_file(path)?;
    let linked = linked_file.metadata().map_err(|error| error.to_string())?;
    let opened_identity = windows_file_identity(file)?;
    let linked_identity = windows_file_identity(&linked_file)?;
    if !opened.file_type().is_file()
        || !linked.file_type().is_file()
        || opened.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || linked.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || opened_identity != linked_identity
    {
        return Err(format!(
            "{} is not a regular non-reparse authority lock file",
            path.display()
        ));
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn verify_lock_file(file: &File, path: &Path) -> Result<(), String> {
    let opened = file.metadata().map_err(|error| error.to_string())?;
    let linked = fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if !opened.file_type().is_file()
        || !linked.file_type().is_file()
        || linked.file_type().is_symlink()
    {
        return Err(format!(
            "{} is not a regular authority lock file",
            path.display()
        ));
    }
    Ok(())
}

fn legacy_value(path: &Path, key: &str, diagnostics: &mut Vec<String>) -> Option<Value> {
    if !path.exists() {
        return None;
    }
    match read_bounded_json(path) {
        Ok(Value::Object(object)) => object.get(key).cloned(),
        Ok(_) => {
            diagnostics.push(format!(
                "Legacy theme store {} is not a JSON object; it was left untouched.",
                path.display()
            ));
            None
        }
        Err(error) => {
            diagnostics.push(format!(
                "Legacy theme store {} could not be read ({error}); it was left untouched.",
                path.display()
            ));
            None
        }
    }
}

fn builtin_ids() -> HashSet<&'static str> {
    BUILTIN_THEME_IDS.iter().copied().collect()
}

fn is_windows_device_stem(id: &str) -> bool {
    matches!(id, "con" | "prn" | "aux" | "nul")
        || (id.len() == 4
            && (id.starts_with("com") || id.starts_with("lpt"))
            && matches!(id.as_bytes()[3], b'1'..=b'9'))
}

fn valid_theme_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    (2..=64).contains(&bytes.len()) && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
}

fn safe_theme_id(id: &str) -> bool {
    if !valid_theme_id(id) {
        return false;
    }
    let bytes = id.as_bytes();
    bytes[1..]
        .iter()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
        && !is_windows_device_stem(id)
}

fn object(value: &Value) -> Option<&serde_json::Map<String, Value>> {
    value.as_object()
}

fn nonempty_string(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_str)
        .is_some_and(|value| !value.trim().is_empty())
}

fn valid_string_map(value: Option<&Value>, allowed: &[&str]) -> bool {
    let Some(value) = value else {
        return true;
    };
    let Some(map) = value.as_object() else {
        return false;
    };
    map.iter().all(|(key, value)| {
        allowed.contains(&key.as_str()) && value.as_str().is_some_and(|string| !string.is_empty())
    })
}

fn valid_terminal(value: Option<&Value>) -> bool {
    let Some(value) = value else {
        return true;
    };
    let Some(map) = value.as_object() else {
        return false;
    };
    map.iter().all(|(key, value)| match key.as_str() {
        "background" | "foreground" | "cursor" | "cursorAccent" | "selection" => value.is_string(),
        "ansi" => value
            .as_array()
            .is_some_and(|items| items.len() == 16 && items.iter().all(Value::is_string)),
        // validateTheme.ts deliberately ignores unknown terminal keys while
        // retaining only the known keys in its normalized Theme result.
        _ => true,
    })
}

const COLOR_KEYS: &[&str] = &[
    "background",
    "foreground",
    "card",
    "cardForeground",
    "popover",
    "popoverForeground",
    "primary",
    "primaryForeground",
    "secondary",
    "secondaryForeground",
    "muted",
    "mutedForeground",
    "accent",
    "accentForeground",
    "destructive",
    "border",
    "input",
    "ring",
    "sidebar",
    "sidebarForeground",
    "sidebarPrimary",
    "sidebarPrimaryForeground",
    "sidebarAccent",
    "sidebarAccentForeground",
    "sidebarBorder",
    "sidebarRing",
    "radius",
];

fn valid_variant(value: &Value) -> bool {
    let Some(map) = value.as_object() else {
        return false;
    };
    // validateTheme.ts ignores unknown variant keys.
    valid_string_map(map.get("colors"), COLOR_KEYS) && valid_terminal(map.get("terminal"))
}

fn valid_theme_record(value: &Value) -> bool {
    let Some(map) = object(value) else {
        return false;
    };
    let Some(id) = map.get("id").and_then(Value::as_str) else {
        return false;
    };
    if !safe_theme_id(id) || !nonempty_string(map.get("name")) {
        return false;
    }
    let Some(variants) = map.get("variants").and_then(Value::as_object) else {
        return false;
    };
    let valid_variants = ["light", "dark"]
        .into_iter()
        .filter_map(|key| variants.get(key))
        .all(valid_variant);
    let has_variant = variants.contains_key("light") || variants.contains_key("dark");
    if !has_variant || !valid_variants {
        return false;
    }
    // validateTheme.ts treats author/description/editorTheme as optional
    // projections: wrong-typed or unknown optional fields are ignored rather
    // than invalidating an otherwise valid theme. Raw records remain intact.
    true
}

fn inspect_records(records: &[Value]) -> (Vec<Value>, Vec<ThemeConflict>) {
    let reserved = builtin_ids();
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for record in records {
        if let Some(id) = record.get("id").and_then(Value::as_str) {
            *counts.entry(id).or_default() += 1;
        }
    }
    let mut usable = Vec::new();
    let mut conflicts = Vec::new();
    for (index, record) in records.iter().enumerate() {
        let id = record.get("id").and_then(Value::as_str);
        let mut reasons = Vec::new();
        if !valid_theme_record(record) {
            reasons.push("invalid-shape".to_owned());
        }
        if id.is_some_and(|id| reserved.contains(id)) {
            reasons.push("reserved".to_owned());
        }
        if id.is_some_and(|id| counts.get(id).copied().unwrap_or_default() > 1) {
            reasons.push("duplicate".to_owned());
        }
        if reasons.is_empty() {
            usable.push(record.clone());
        } else {
            conflicts.push(ThemeConflict {
                index,
                id: id.map(str::to_owned),
                reasons,
            });
        }
    }
    (usable, conflicts)
}

fn snapshot_from(document: ThemeAuthorityDocument) -> Result<ThemeAuthoritySnapshot, String> {
    let (usable_records, conflicts) = inspect_records(&document.records);
    let selected_custom = usable_records.iter().any(|record| {
        record.get("id").and_then(Value::as_str) == Some(&document.selected_theme_id)
    });
    if !BUILTIN_THEME_IDS.contains(&document.selected_theme_id.as_str()) && !selected_custom {
        return Err("theme authority selectedThemeId has no authorized theme".to_owned());
    }
    Ok(ThemeAuthoritySnapshot {
        schema_version: document.schema_version,
        revision: document.revision,
        selected_theme_id: document.selected_theme_id,
        records: document.records,
        usable_records,
        conflicts,
        migration_diagnostics: document.migration_diagnostics,
    })
}

fn migrate(paths: &AuthorityPaths) -> Result<ThemeAuthorityDocument, String> {
    let mut diagnostics = Vec::new();
    let records = match legacy_value(
        &paths.app_data.join(LEGACY_THEMES_FILE),
        "themes",
        &mut diagnostics,
    ) {
        Some(Value::Array(records)) if records.len() <= MAX_RECORDS => records,
        Some(Value::Array(_)) => {
            diagnostics.push(format!(
                "Legacy custom themes exceed the {MAX_RECORDS} record limit; they were left untouched."
            ));
            Vec::new()
        }
        Some(_) => {
            diagnostics.push(
                "Legacy custom themes are not an array; they were left untouched.".to_owned(),
            );
            Vec::new()
        }
        None => Vec::new(),
    };
    let requested_selection = legacy_value(
        &paths.app_data.join(LEGACY_SETTINGS_FILE),
        "themeId",
        &mut diagnostics,
    )
    .and_then(|value| value.as_str().map(str::to_owned))
    .unwrap_or_else(|| DEFAULT_THEME_ID.to_owned());
    let (usable, _) = inspect_records(&records);
    let authorized = BUILTIN_THEME_IDS.contains(&requested_selection.as_str())
        || usable
            .iter()
            .any(|record| record.get("id").and_then(Value::as_str) == Some(&requested_selection));
    let selected_theme_id = if authorized {
        requested_selection
    } else {
        diagnostics.push(format!(
            "Legacy selected theme was unavailable or quarantined; {DEFAULT_THEME_ID} was selected."
        ));
        DEFAULT_THEME_ID.to_owned()
    };
    let document = ThemeAuthorityDocument {
        schema_version: SCHEMA_VERSION,
        revision: 1,
        selected_theme_id,
        records,
        migration_diagnostics: diagnostics,
    };
    persist_document(paths, &document)?;
    Ok(document)
}

fn snapshot_locked(paths: &AuthorityPaths) -> Result<ThemeAuthoritySnapshot, String> {
    fs::create_dir_all(&paths.app_data).map_err(|error| error.to_string())?;
    ensure_state_dir(&paths.state_dir)?;
    let lock = open_lock_file(&paths.lock_file)?;
    FileExt::lock_exclusive(&lock).map_err(|error| error.to_string())?;
    verify_lock_file(&lock, &paths.lock_file)?;
    let result = (|| {
        let document = match load_document(paths)? {
            Some(document) => document,
            None => migrate(paths)?,
        };
        snapshot_from(document)
    })();
    let reverify = verify_lock_file(&lock, &paths.lock_file)
        .map_err(|error| format!("theme authority lock changed while held: {error}"));
    let unlock = FileExt::unlock(&lock).map_err(|error| error.to_string());
    match (result, reverify, unlock) {
        (Err(error), _, _) => Err(error),
        (Ok(_), Err(error), _) => Err(error),
        (Ok(snapshot), Ok(()), Ok(())) => Ok(snapshot),
        (Ok(_), Ok(()), Err(error)) => Err(format!("failed to unlock theme authority: {error}")),
    }
}

#[tauri::command]
pub async fn theme_authority_snapshot(
    app: AppHandle,
    state: State<'_, ThemeAuthorityState>,
) -> Result<ThemeAuthoritySnapshot, String> {
    let process_lock = Arc::clone(&state.process_lock);
    let app_data = app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = process_lock
            .lock()
            .map_err(|_| "theme authority mutex poisoned".to_owned())?;
        snapshot_locked(&AuthorityPaths::new(app_data))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn theme(id: &str) -> Value {
        serde_json::json!({
            "id": id,
            "name": "Test",
            "variants": {"dark": {"colors": {"background": "#000"}}}
        })
    }

    fn fill_state_dir(paths: &AuthorityPaths, entries: usize) {
        fs::create_dir_all(&paths.state_dir).unwrap();
        for index in 0..entries {
            fs::write(
                paths
                    .state_dir
                    .join(format!(".theme-state-tmp-{index}.tmp")),
                b"partial",
            )
            .unwrap();
        }
    }

    #[test]
    fn safe_ids_reject_path_and_windows_device_names() {
        assert!(safe_theme_id("safe-theme"));
        for id in ["a", "../bad", "Bad", "con", "com1", "x/y", "ümlaut"] {
            assert!(!safe_theme_id(id), "{id}");
        }
    }

    #[test]
    fn quarantine_preserves_every_raw_record() {
        let records = vec![
            theme("safe-theme"),
            theme("tokyo-night"),
            theme("duplicate"),
            theme("duplicate"),
            serde_json::json!({"id":"broken"}),
        ];
        let (usable, conflicts) = inspect_records(&records);
        assert_eq!(usable, vec![theme("safe-theme")]);
        assert_eq!(conflicts.len(), 4);
        assert_eq!(records.len(), usable.len() + conflicts.len());
        assert!(conflicts[0].reasons.contains(&"reserved".to_owned()));
        assert!(conflicts[1].reasons.contains(&"duplicate".to_owned()));
        assert!(conflicts[2].reasons.contains(&"duplicate".to_owned()));
        assert!(conflicts[3].reasons.contains(&"invalid-shape".to_owned()));
    }

    #[test]
    fn migration_is_non_destructive_and_persists_one_snapshot() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        fs::write(
            temp.path().join(LEGACY_THEMES_FILE),
            serde_json::to_vec(&serde_json::json!({"themes":[theme("custom-one")]})).unwrap(),
        )
        .unwrap();
        fs::write(
            temp.path().join(LEGACY_SETTINGS_FILE),
            br#"{"themeId":"custom-one"}"#,
        )
        .unwrap();
        let themes_before = fs::read(temp.path().join(LEGACY_THEMES_FILE)).unwrap();
        let settings_before = fs::read(temp.path().join(LEGACY_SETTINGS_FILE)).unwrap();

        let first = snapshot_locked(&paths).unwrap();
        let second = snapshot_locked(&paths).unwrap();
        assert_eq!(first, second);
        assert_eq!(first.revision, 1);
        assert_eq!(first.selected_theme_id, "custom-one");
        assert_eq!(first.usable_records, vec![theme("custom-one")]);
        assert_eq!(
            fs::read(temp.path().join(LEGACY_THEMES_FILE)).unwrap(),
            themes_before
        );
        assert_eq!(
            fs::read(temp.path().join(LEGACY_SETTINGS_FILE)).unwrap(),
            settings_before
        );
        assert_eq!(fs::read_dir(&paths.state_dir).unwrap().count(), 1);
    }

    #[test]
    fn corrupt_latest_state_fails_closed() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        fs::create_dir_all(&paths.state_dir).unwrap();
        fs::write(paths.state_dir.join(state_filename(7)), b"{bad").unwrap();
        let error = snapshot_locked(&paths).unwrap_err();
        assert!(error.contains("failed to parse theme authority"));
        assert_eq!(fs::read_dir(&paths.state_dir).unwrap().count(), 1);
    }

    #[test]
    fn only_canonical_revision_names_are_selectable() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        fs::create_dir_all(&paths.state_dir).unwrap();
        let canonical = ThemeAuthorityDocument {
            schema_version: SCHEMA_VERSION,
            revision: 1,
            selected_theme_id: DEFAULT_THEME_ID.to_owned(),
            records: vec![],
            migration_diagnostics: vec![],
        };
        fs::write(
            paths.state_dir.join(state_filename(1)),
            serde_json::to_vec(&canonical).unwrap(),
        )
        .unwrap();
        let alias = ThemeAuthorityDocument {
            revision: 2,
            ..canonical.clone()
        };
        fs::write(
            paths.state_dir.join("state-2.json"),
            serde_json::to_vec(&alias).unwrap(),
        )
        .unwrap();

        assert_eq!(
            state_revision_from_name(&state_filename(1)),
            Some(canonical.revision)
        );
        assert_eq!(state_revision_from_name("state-1.json"), None);
        assert_eq!(load_document(&paths).unwrap(), Some(canonical));
    }

    #[test]
    fn every_state_directory_entry_counts_toward_the_scan_cap() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        fill_state_dir(&paths, MAX_STATE_DIR_ENTRIES + 1);

        assert!(latest_state_path(&paths.state_dir)
            .unwrap_err()
            .contains("directory entries"));
    }

    #[test]
    fn publication_respects_the_state_directory_entry_boundary() {
        let full = TempDir::new().unwrap();
        let full_paths = AuthorityPaths::new(full.path().to_path_buf());
        fill_state_dir(&full_paths, MAX_STATE_DIR_ENTRIES - 1);
        let document = ThemeAuthorityDocument {
            schema_version: SCHEMA_VERSION,
            revision: 1,
            selected_theme_id: DEFAULT_THEME_ID.to_owned(),
            records: vec![],
            migration_diagnostics: vec![],
        };

        assert!(persist_document(&full_paths, &document)
            .unwrap_err()
            .contains("cannot publish"));
        assert_eq!(
            fs::read_dir(&full_paths.state_dir).unwrap().count(),
            MAX_STATE_DIR_ENTRIES - 1
        );
        assert!(!full_paths
            .state_dir
            .join(state_filename(document.revision))
            .exists());
        assert!(snapshot_locked(&full_paths)
            .unwrap_err()
            .contains("cannot publish"));
        assert_eq!(
            fs::read_dir(&full_paths.state_dir).unwrap().count(),
            MAX_STATE_DIR_ENTRIES - 1
        );

        let available = TempDir::new().unwrap();
        let available_paths = AuthorityPaths::new(available.path().to_path_buf());
        fill_state_dir(&available_paths, MAX_STATE_DIR_ENTRIES - 2);
        persist_document(&available_paths, &document).unwrap();
        assert_eq!(
            fs::read_dir(&available_paths.state_dir).unwrap().count(),
            MAX_STATE_DIR_ENTRIES - 1
        );
        assert!(available_paths
            .state_dir
            .join(state_filename(document.revision))
            .exists());

        let interrupted = TempDir::new().unwrap();
        let interrupted_paths = AuthorityPaths::new(interrupted.path().to_path_buf());
        fill_state_dir(&interrupted_paths, MAX_STATE_DIR_ENTRIES - 2);
        fs::write(
            interrupted_paths
                .state_dir
                .join(state_filename(document.revision)),
            serde_json::to_vec(&document).unwrap(),
        )
        .unwrap();
        fs::write(
            interrupted_paths
                .state_dir
                .join(".theme-state-tmp-hardlink-interrupted.tmp"),
            serde_json::to_vec(&document).unwrap(),
        )
        .unwrap();
        assert_eq!(
            fs::read_dir(&interrupted_paths.state_dir).unwrap().count(),
            MAX_STATE_DIR_ENTRIES
        );
        assert_eq!(load_document(&interrupted_paths).unwrap(), Some(document));
    }

    #[test]
    fn invalid_selected_authority_fails_closed() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        let document = ThemeAuthorityDocument {
            schema_version: SCHEMA_VERSION,
            revision: 1,
            selected_theme_id: "missing-theme".to_owned(),
            records: vec![],
            migration_diagnostics: vec![],
        };
        persist_document(&paths, &document).unwrap();
        assert!(snapshot_locked(&paths)
            .unwrap_err()
            .contains("selectedThemeId"));
    }

    #[test]
    fn state_caps_reject_before_publication() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        let document = ThemeAuthorityDocument {
            schema_version: SCHEMA_VERSION,
            revision: 1,
            selected_theme_id: DEFAULT_THEME_ID.to_owned(),
            records: (0..=MAX_RECORDS).map(|_| Value::Null).collect(),
            migration_diagnostics: vec![],
        };
        assert!(persist_document(&paths, &document).is_err());
        assert!(!paths.state_dir.join(state_filename(1)).exists());
    }

    #[test]
    fn revisions_above_javascript_safe_integer_are_rejected() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        let document = ThemeAuthorityDocument {
            schema_version: SCHEMA_VERSION,
            revision: MAX_SAFE_INTEGER_REVISION + 1,
            selected_theme_id: DEFAULT_THEME_ID.to_owned(),
            records: vec![],
            migration_diagnostics: vec![],
        };

        assert!(persist_document(&paths, &document)
            .unwrap_err()
            .contains("safe integer"));
        assert!(!paths
            .state_dir
            .join(state_filename(document.revision))
            .exists());
    }

    #[cfg(unix)]
    #[test]
    fn state_and_legacy_symlinks_fail_closed() {
        use std::os::unix::fs::symlink;

        let temp = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        symlink(outside.path(), &paths.state_dir).unwrap();
        assert!(snapshot_locked(&paths)
            .unwrap_err()
            .contains("not a regular authority directory"));

        fs::remove_file(&paths.state_dir).unwrap();
        fs::create_dir(&paths.state_dir).unwrap();
        let outside_state = outside.path().join("state.json");
        fs::write(
            &outside_state,
            br#"{"schemaVersion":1,"revision":1,"selectedThemeId":"terax-default","records":[],"migrationDiagnostics":[]}"#,
        )
        .unwrap();
        let state_path = paths.state_dir.join(state_filename(1));
        symlink(&outside_state, &state_path).unwrap();
        assert!(snapshot_locked(&paths).is_err());
        fs::remove_file(state_path).unwrap();

        let outside_legacy = outside.path().join("legacy.json");
        fs::write(&outside_legacy, br#"{"themes":[]}"#).unwrap();
        symlink(&outside_legacy, temp.path().join(LEGACY_THEMES_FILE)).unwrap();
        let snapshot = snapshot_locked(&paths).unwrap();
        assert!(snapshot
            .migration_diagnostics
            .iter()
            .any(|message| message.contains("could not be read")));
    }

    #[test]
    fn validator_matches_frontend_optional_and_unknown_field_acceptance() {
        let accepted = serde_json::json!({
            "id": "parity-theme",
            "name": "Parity",
            "author": 42,
            "description": null,
            "editorTheme": "ignored by validateTheme.ts",
            "variants": {
                "dark": {
                    "extraVariantField": true,
                    "terminal": {
                        "cursor": "#fff",
                        "extraTerminalField": true
                    }
                },
                "futureMode": {"anything": true}
            }
        });
        assert!(valid_theme_record(&accepted));

        let invalid_known_terminal = serde_json::json!({
            "id": "bad-terminal",
            "name": "Bad",
            "variants": {"dark": {"terminal": {"cursor": 7}}}
        });
        assert!(!valid_theme_record(&invalid_known_terminal));

        let invalid_color_key = serde_json::json!({
            "id": "bad-color",
            "name": "Bad",
            "variants": {"dark": {"colors": {"futureColor": "#fff"}}}
        });
        assert!(!valid_theme_record(&invalid_color_key));
    }

    #[test]
    fn abandoned_temporary_publication_is_never_selected() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        let document = ThemeAuthorityDocument {
            schema_version: SCHEMA_VERSION,
            revision: 1,
            selected_theme_id: DEFAULT_THEME_ID.to_owned(),
            records: vec![theme("stable-theme")],
            migration_diagnostics: vec![],
        };
        persist_document(&paths, &document).unwrap();
        fs::write(
            paths.state_dir.join(".theme-state-tmp-interrupted.tmp"),
            br#"{"schemaVersion":1,"revision":2"#,
        )
        .unwrap();

        let loaded = load_document(&paths).unwrap().unwrap();
        assert_eq!(loaded, document);
        assert_eq!(latest_state_path(&paths.state_dir).unwrap().unwrap().0, 1);
    }

    #[test]
    fn interrupted_first_migration_temp_retries_without_touching_legacy() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        fs::create_dir_all(&paths.state_dir).unwrap();
        fs::write(
            paths.state_dir.join(".theme-state-tmp-interrupted.tmp"),
            b"partial",
        )
        .unwrap();
        let legacy_path = temp.path().join(LEGACY_THEMES_FILE);
        fs::write(
            &legacy_path,
            serde_json::to_vec(&serde_json::json!({"themes":[theme("retry-theme")]})).unwrap(),
        )
        .unwrap();
        let legacy_before = fs::read(&legacy_path).unwrap();

        let snapshot = snapshot_locked(&paths).unwrap();
        assert_eq!(snapshot.usable_records, vec![theme("retry-theme")]);
        assert_eq!(snapshot.revision, 1);
        assert_eq!(fs::read(&legacy_path).unwrap(), legacy_before);
    }

    #[test]
    fn immutable_revision_publish_never_clobbers_an_existing_revision() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        let first = ThemeAuthorityDocument {
            schema_version: SCHEMA_VERSION,
            revision: 1,
            selected_theme_id: DEFAULT_THEME_ID.to_owned(),
            records: vec![theme("first-theme")],
            migration_diagnostics: vec![],
        };
        persist_document(&paths, &first).unwrap();
        let target = paths.state_dir.join(state_filename(1));
        let before = fs::read(&target).unwrap();
        let conflicting = ThemeAuthorityDocument {
            records: vec![theme("second-theme")],
            ..first
        };

        assert!(persist_document(&paths, &conflicting).is_err());
        assert_eq!(fs::read(target).unwrap(), before);
    }

    #[test]
    fn unknown_authority_document_fields_fail_closed() {
        let value = serde_json::json!({
            "schemaVersion": SCHEMA_VERSION,
            "revision": 1,
            "selectedThemeId": DEFAULT_THEME_ID,
            "records": [],
            "migrationDiagnostics": [],
            "speculativeFutureField": {}
        });
        assert!(serde_json::from_value::<ThemeAuthorityDocument>(value).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn stable_lock_open_does_not_follow_a_symlink() {
        use std::os::unix::fs::symlink;

        let temp = TempDir::new().unwrap();
        let outside = temp.path().join("outside.lock");
        fs::write(&outside, b"outside").unwrap();
        let lock = temp.path().join("authority.lock");
        symlink(&outside, &lock).unwrap();

        assert!(open_lock_file(&lock).is_err());
        assert_eq!(fs::read(outside).unwrap(), b"outside");
    }

    #[cfg(unix)]
    #[test]
    fn stable_lock_verification_detects_path_replacement() {
        let temp = TempDir::new().unwrap();
        let lock_path = temp.path().join("authority.lock");
        let lock = open_lock_file(&lock_path).unwrap();
        verify_lock_file(&lock, &lock_path).unwrap();

        fs::remove_file(&lock_path).unwrap();
        fs::write(&lock_path, b"replacement").unwrap();

        assert!(verify_lock_file(&lock, &lock_path).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn windows_lock_identity_matches_a_second_nofollow_handle() {
        let temp = TempDir::new().unwrap();
        let lock_path = temp.path().join("authority.lock");
        let lock = open_lock_file(&lock_path).unwrap();
        let linked = open_existing_lock_file(&lock_path).unwrap();

        assert_eq!(
            windows_file_identity(&lock).unwrap(),
            windows_file_identity(&linked).unwrap()
        );
        verify_lock_file(&lock, &lock_path).unwrap();
    }
}
