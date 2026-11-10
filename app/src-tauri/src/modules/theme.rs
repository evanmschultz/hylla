//! Cross-window authority for the selected theme and custom-theme inventory.
//!
//! State is stored as immutable, revision-named files. Mutations publish a
//! bounded replay receipt in the same durable revision before notifying
//! windows. A fully-synced temporary file is published without replacing an
//! existing revision. Publication explicitly flushes the containing directory
//! namespace on Unix and Windows; filesystems that cannot provide that primitive
//! fail the operation rather than silently weakening durability.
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
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use tempfile::Builder as TempFileBuilder;

const SCHEMA_VERSION: u32 = 1;
const STATE_DIR: &str = "hylla-theme-authority-v1";
const LOCK_FILE: &str = "hylla-theme-authority-v1.lock";
/// Where an older build kept [`STATE_DIR`]. Read only by [`carry_legacy_state_dir`].
const LEGACY_STATE_DIR: &str = "terax-theme-authority-v1";
const STATE_PREFIX: &str = "state-";
const STATE_SUFFIX: &str = ".json";
const TEMP_STATE_PREFIX: &str = ".theme-state-tmp-";
const TEMP_STATE_SUFFIX: &str = ".tmp";
const LEGACY_THEMES_FILE: &str = "terax-custom-themes.json";
const LEGACY_SETTINGS_FILE: &str = "terax-settings.json";
const DEFAULT_THEME_ID: &str = "catppuccin";
const MAX_STATE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_RECORDS: usize = 512;
const MAX_DIAGNOSTICS: usize = 512;
const MAX_MUTATION_RECEIPTS: usize = 256;
const MAX_STATE_DIR_ENTRIES: usize = 1_024;
const MAX_SAFE_INTEGER_REVISION: u64 = 9_007_199_254_740_991;
const RETAINED_STATE_REVISIONS: usize = 2;
const CHANGED_EVENT: &str = "hylla://theme-authority-changed";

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
    #[serde(default)]
    mutation_receipts: Vec<ThemeMutationReceipt>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ThemeMutationReceipt {
    request_id: String,
    fingerprint: String,
    revision: u64,
    outcome: ThemeReceiptOutcome,
    repairs: Vec<ThemeIdRepair>,
}

/// Durable classification of the original accepted mutation.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ThemeReceiptOutcome {
    Committed,
    Unchanged,
}

/// One deterministic custom-theme identity rewrite.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThemeIdRepair {
    pub index: usize,
    pub from: String,
    pub to: String,
}

/// Typed optimistic mutation request; `requestId` is the durable idempotency key.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThemeMutationRequest {
    pub request_id: String,
    pub expected_revision: u64,
    pub operation: ThemeMutationOperation,
}

/// Closed mutation vocabulary owned by the backend authority.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ThemeMutationOperation {
    Select { theme_id: String },
    Upsert { record: Value },
    Delete { theme_id: String },
    RepairIds,
}

/// Versioned cross-window refresh signal emitted only after durable publication.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThemeAuthorityChangedEvent {
    pub schema_version: u32,
    pub request_id: String,
    pub revision: u64,
    pub outcome: ThemeReceiptOutcome,
}

/// Best-effort event delivery result; persistence never rolls back on failure.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(
    tag = "status",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ThemeEventDelivery {
    Delivered,
    Failed { message: String },
}

/// Exhaustive mutation result; operational failures remain typed and retryable.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(
    tag = "status",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ThemeMutationResponse {
    Committed {
        request_id: String,
        revision: u64,
        snapshot: ThemeAuthoritySnapshot,
        repairs: Vec<ThemeIdRepair>,
        delivery: ThemeEventDelivery,
        #[serde(skip_serializing_if = "Option::is_none")]
        maintenance_message: Option<String>,
    },
    Replayed {
        request_id: String,
        revision: u64,
        original_outcome: ThemeReceiptOutcome,
        snapshot: ThemeAuthoritySnapshot,
        repairs: Vec<ThemeIdRepair>,
        delivery: ThemeEventDelivery,
    },
    Unchanged {
        request_id: String,
        revision: u64,
        snapshot: ThemeAuthoritySnapshot,
        repairs: Vec<ThemeIdRepair>,
        delivery: ThemeEventDelivery,
        #[serde(skip_serializing_if = "Option::is_none")]
        maintenance_message: Option<String>,
    },
    Conflict {
        request_id: String,
        expected_revision: u64,
        current_revision: u64,
        snapshot: ThemeAuthoritySnapshot,
    },
    Rejected {
        request_id: String,
        message: String,
    },
    Retryable {
        request_id: String,
        message: String,
    },
}

#[derive(Debug)]
enum LockedMutation {
    Published {
        response: PublishedResponse,
        event: ThemeAuthorityChangedEvent,
    },
    Immediate(ThemeMutationResponse),
}

#[derive(Debug)]
struct PublishedResponse {
    replayed: bool,
    outcome: ThemeReceiptOutcome,
    request_id: String,
    revision: u64,
    snapshot: ThemeAuthoritySnapshot,
    repairs: Vec<ThemeIdRepair>,
    maintenance_message: Option<String>,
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
    pub replay_receipt_capacity: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oldest_replay_revision: Option<u64>,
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
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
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

fn state_revision_paths(state_dir: &Path) -> Result<Vec<(u64, PathBuf)>, String> {
    let entries = match fs::read_dir(state_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.to_string()),
    };
    let mut revisions = Vec::new();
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
        if let Some(revision) = state_revision_from_name(&name) {
            revisions.push((revision, entry.path()));
        }
    }
    revisions.sort_unstable_by_key(|(revision, _)| *revision);
    Ok(revisions)
}

fn is_temporary_state_name(name: &str) -> bool {
    name.starts_with(TEMP_STATE_PREFIX) && name.ends_with(TEMP_STATE_SUFFIX)
}

fn metadata_is_reparse_point(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        let _ = metadata;
        false
    }
}

fn cleanup_abandoned_temporary_publications(state_dir: &Path) -> Result<(), String> {
    let entries = fs::read_dir(state_dir).map_err(|error| error.to_string())?;
    let mut temporary_paths = Vec::new();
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
        if is_temporary_state_name(&name) {
            temporary_paths.push(entry.path());
        }
    }

    for path in &temporary_paths {
        let metadata = fs::symlink_metadata(path).map_err(|error| {
            format!(
                "failed to inspect abandoned theme authority temporary {}: {error}",
                path.display()
            )
        })?;
        if !metadata.file_type().is_file()
            || metadata.file_type().is_symlink()
            || metadata_is_reparse_point(&metadata)
        {
            return Err(format!(
                "abandoned theme authority temporary {} is not a regular non-reparse file",
                path.display()
            ));
        }
    }
    for path in &temporary_paths {
        fs::remove_file(path).map_err(|error| {
            format!(
                "failed to remove abandoned theme authority temporary {}: {error}",
                path.display()
            )
        })?;
    }
    if !temporary_paths.is_empty() {
        sync_parent(state_dir)?;
    }
    Ok(())
}

fn compact_state_revisions(state_dir: &Path) -> Result<(), String> {
    let revisions = state_revision_paths(state_dir)?;
    let obsolete = revisions.len().saturating_sub(RETAINED_STATE_REVISIONS);
    if obsolete == 0 {
        return Ok(());
    }
    for (_, path) in revisions.into_iter().take(obsolete) {
        fs::remove_file(&path).map_err(|error| {
            format!(
                "failed to compact old theme authority revision {}: {error}",
                path.display()
            )
        })?;
    }
    sync_parent(state_dir)
}

fn valid_fingerprint(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

fn is_canonical_uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_digit() || matches!(byte, b'a'..=b'f')
            }
        })
}

fn is_uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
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
    if document.mutation_receipts.len() > MAX_MUTATION_RECEIPTS {
        return Err(format!(
            "theme authority contains more than {MAX_MUTATION_RECEIPTS} mutation receipts"
        ));
    }
    let expected_receipt_count = usize::try_from(
        document
            .revision
            .saturating_sub(1)
            .min(MAX_MUTATION_RECEIPTS as u64),
    )
    .map_err(|_| "theme authority mutation receipt count overflowed".to_owned())?;
    if document.mutation_receipts.len() != expected_receipt_count {
        return Err(
            "theme authority mutation receipts must be the complete bounded suffix ending at the document revision"
                .to_owned(),
        );
    }
    let receipt_count = u64::try_from(document.mutation_receipts.len())
        .map_err(|_| "theme authority mutation receipt count overflowed".to_owned())?;
    let first_receipt_revision = document
        .revision
        .checked_sub(receipt_count.saturating_sub(1))
        .ok_or_else(|| "theme authority mutation receipt revisions are invalid".to_owned())?;
    let mut request_ids = HashSet::new();
    for (offset, receipt) in document.mutation_receipts.iter().enumerate() {
        let expected_revision = first_receipt_revision
            .checked_add(
                u64::try_from(offset)
                    .map_err(|_| "theme authority mutation receipt offset overflowed".to_owned())?,
            )
            .ok_or_else(|| "theme authority mutation receipt revisions are invalid".to_owned())?;
        if !is_canonical_uuid(&receipt.request_id) {
            return Err("theme authority contains an invalid mutation requestId".to_owned());
        }
        if !valid_fingerprint(&receipt.fingerprint) {
            return Err("theme authority contains an invalid mutation fingerprint".to_owned());
        }
        if receipt.revision == 0 || receipt.revision != expected_revision {
            return Err("theme authority mutation receipt revisions are invalid".to_owned());
        }
        if receipt.repairs.len() > MAX_RECORDS
            || receipt
                .repairs
                .iter()
                .any(|repair| !safe_theme_id(&repair.to))
        {
            return Err("theme authority contains invalid mutation repair data".to_owned());
        }
        if !request_ids.insert(receipt.request_id.as_str()) {
            return Err("theme authority contains duplicate mutation requestIds".to_owned());
        }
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
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;

        // A directory handle opened with backup semantics addresses the
        // namespace itself. `sync_all` maps to `FlushFileBuffers`; unsupported
        // filesystems fail closed instead of being reported as durable.
        OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
            .and_then(|directory| directory.sync_all())
            .map_err(|error| error.to_string())
    }
    #[cfg(not(any(unix, windows)))]
    {
        Err(format!(
            "directory namespace durability is unsupported for {}",
            path.display()
        ))
    }
}

fn persist_document(
    paths: &AuthorityPaths,
    document: &ThemeAuthorityDocument,
) -> Result<(), String> {
    let bytes = serialize_document(document)?;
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
    let target = paths.state_dir.join(state_filename(document.revision));
    let mut temporary = TempFileBuilder::new()
        .prefix(TEMP_STATE_PREFIX)
        .suffix(TEMP_STATE_SUFFIX)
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

fn serialize_document(document: &ThemeAuthorityDocument) -> Result<Vec<u8>, String> {
    validate_document(document, document.revision)?;
    let bytes = serde_json::to_vec_pretty(document).map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_STATE_BYTES {
        return Err(format!(
            "theme authority exceeds the {MAX_STATE_BYTES} byte limit"
        ));
    }
    Ok(bytes)
}

fn ensure_state_dir(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(metadata)
            if metadata.file_type().is_dir()
                && !metadata.file_type().is_symlink()
                && !metadata_is_reparse_point(&metadata) =>
        {
            Ok(())
        }
        Ok(_) => Err(format!(
            "{} is not a regular authority directory",
            path.display()
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(path).map_err(|error| error.to_string())?;
            let metadata = fs::symlink_metadata(path).map_err(|error| error.to_string())?;
            if metadata.file_type().is_dir()
                && !metadata.file_type().is_symlink()
                && !metadata_is_reparse_point(&metadata)
            {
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
    "destructiveForeground",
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
    let valid_board_colours = map.get("boardColours").is_none_or(|palette| {
        palette.as_object().is_some_and(|colours| {
            colours.iter().all(|(name, colour)| {
                !name.trim().is_empty()
                    && colour
                        .as_str()
                        .is_some_and(|value| !value.trim().is_empty())
            })
        })
    });
    valid_string_map(map.get("colors"), COLOR_KEYS)
        && valid_terminal(map.get("terminal"))
        && valid_board_colours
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
    let oldest_replay_revision = document
        .mutation_receipts
        .first()
        .map(|receipt| receipt.revision);
    Ok(ThemeAuthoritySnapshot {
        schema_version: document.schema_version,
        revision: document.revision,
        replay_receipt_capacity: MAX_MUTATION_RECEIPTS,
        oldest_replay_revision,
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
        mutation_receipts: Vec::new(),
    };
    persist_document(paths, &document)?;
    Ok(document)
}

/// Moves an older build's authority directory to [`STATE_DIR`] when only the old
/// one exists, so a user's themes and selection survive the rename. A present
/// [`STATE_DIR`] wins and the old directory is left untouched; a concurrent
/// launch that moved it first is not an error.
fn carry_legacy_state_dir(paths: &AuthorityPaths) -> Result<(), String> {
    match fs::symlink_metadata(&paths.state_dir) {
        Ok(_) => return Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.to_string()),
    }
    let legacy = paths.app_data.join(LEGACY_STATE_DIR);
    match fs::symlink_metadata(&legacy) {
        Ok(metadata)
            if metadata.file_type().is_dir()
                && !metadata.file_type().is_symlink()
                && !metadata_is_reparse_point(&metadata) => {}
        Ok(_) => {
            return Err(format!(
                "{} is not a regular authority directory",
                legacy.display()
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.to_string()),
    }
    match fs::rename(&legacy, &paths.state_dir) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) if paths.state_dir.exists() => {
            log::warn!(
                "theme authority: {} left in place, {} already exists: {error}",
                legacy.display(),
                paths.state_dir.display()
            );
            Ok(())
        }
        Err(error) => Err(format!(
            "failed to move theme authority {} to {}: {error}",
            legacy.display(),
            paths.state_dir.display()
        )),
    }
}

fn with_stable_lock<T>(
    paths: &AuthorityPaths,
    operation: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    fs::create_dir_all(&paths.app_data).map_err(|error| error.to_string())?;
    carry_legacy_state_dir(paths)?;
    ensure_state_dir(&paths.state_dir)?;
    let lock = open_lock_file(&paths.lock_file)?;
    FileExt::lock_exclusive(&lock).map_err(|error| error.to_string())?;
    verify_lock_file(&lock, &paths.lock_file)?;
    let result =
        cleanup_abandoned_temporary_publications(&paths.state_dir).and_then(|()| operation());
    let reverify = verify_lock_file(&lock, &paths.lock_file)
        .map_err(|error| format!("theme authority lock changed while held: {error}"));
    let unlock = FileExt::unlock(&lock).map_err(|error| error.to_string());
    match (result, reverify, unlock) {
        (Err(error), _, _) => Err(error),
        (Ok(_), Err(error), _) => Err(error),
        (Ok(value), Ok(()), Ok(())) => Ok(value),
        (Ok(_), Ok(()), Err(error)) => Err(format!("failed to unlock theme authority: {error}")),
    }
}

fn canonicalize_json(value: Value) -> Value {
    match value {
        Value::Array(values) => Value::Array(values.into_iter().map(canonicalize_json).collect()),
        Value::Object(object) => {
            let mut entries: Vec<_> = object.into_iter().collect();
            entries.sort_unstable_by(|(left, _), (right, _)| left.cmp(right));
            Value::Object(
                entries
                    .into_iter()
                    .map(|(key, value)| (key, canonicalize_json(value)))
                    .collect(),
            )
        }
        scalar => scalar,
    }
}

fn request_fingerprint(request: &ThemeMutationRequest) -> Result<String, String> {
    let value = serde_json::json!({
        "expectedRevision": request.expected_revision,
        "operation": &request.operation,
    });
    let canonical = serde_json::to_vec(&canonicalize_json(value))
        .map_err(|error| format!("failed to fingerprint theme mutation: {error}"))?;
    let digest = Sha256::digest(canonical);
    let mut fingerprint = String::with_capacity(digest.len() * 2);
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for byte in digest {
        fingerprint.push(char::from(HEX[usize::from(byte >> 4)]));
        fingerprint.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    Ok(fingerprint)
}

fn validate_mutation_envelope(request: &ThemeMutationRequest) -> Result<(), String> {
    if !is_uuid(&request.request_id) {
        return Err("requestId must be a UUID".to_owned());
    }
    if request.expected_revision > MAX_SAFE_INTEGER_REVISION {
        return Err(format!(
            "expectedRevision must be between 0 and {MAX_SAFE_INTEGER_REVISION}"
        ));
    }
    match &request.operation {
        ThemeMutationOperation::Select { theme_id } if theme_id.len() > 64 => {
            return Err("selected theme id exceeds 64 bytes".to_owned());
        }
        ThemeMutationOperation::Delete { theme_id } if theme_id.len() > 64 => {
            return Err("deleted theme id exceeds 64 bytes".to_owned());
        }
        ThemeMutationOperation::Upsert { record } => {
            let bytes = serde_json::to_vec(record).map_err(|error| error.to_string())?;
            if bytes.len() as u64 > MAX_STATE_BYTES {
                return Err(format!(
                    "upsert record exceeds the {MAX_STATE_BYTES} byte authority limit"
                ));
            }
        }
        ThemeMutationOperation::Select { .. }
        | ThemeMutationOperation::Delete { .. }
        | ThemeMutationOperation::RepairIds => {}
    }
    Ok(())
}

fn validate_upsert_record(record: &Value) -> Result<&str, String> {
    let Some(id) = record.get("id").and_then(Value::as_str) else {
        return Err("upsert record must contain a string id".to_owned());
    };
    if !valid_theme_record(record) {
        return Err("upsert record is not a valid theme".to_owned());
    }
    if BUILTIN_THEME_IDS.contains(&id) {
        return Err(format!("theme id \"{id}\" is reserved by a built-in theme"));
    }
    let bytes = serde_json::to_vec(record).map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_STATE_BYTES {
        return Err(format!(
            "upsert record exceeds the {MAX_STATE_BYTES} byte authority limit"
        ));
    }
    Ok(id)
}

fn safe_id_stem(id: &str) -> String {
    let mut stem = String::new();
    let mut in_separator = false;
    for byte in id.bytes() {
        if byte.is_ascii_alphanumeric() || byte == b'-' {
            stem.push(char::from(byte.to_ascii_lowercase()));
            in_separator = false;
        } else if !stem.is_empty() && !in_separator {
            stem.push('-');
            in_separator = true;
        }
    }
    while stem.ends_with('-') {
        stem.pop();
    }
    let stem = stem.trim_start_matches('-');
    if stem.is_empty() {
        "theme".to_owned()
    } else {
        stem.to_owned()
    }
}

fn allocate_repair_id(id: &str, claimed: &mut HashSet<String>) -> Result<String, String> {
    let stem = safe_id_stem(id);
    for attempt in 1..=claimed.len().saturating_add(1) {
        let suffix = if attempt == 1 {
            "-custom".to_owned()
        } else {
            format!("-custom-{attempt}")
        };
        let maximum_stem = 64usize.saturating_sub(suffix.len());
        let trimmed = stem
            .get(..stem.len().min(maximum_stem))
            .unwrap_or("theme")
            .trim_end_matches('-');
        let trimmed = if trimmed.is_empty() { "theme" } else { trimmed };
        let candidate = format!("{trimmed}{suffix}");
        if safe_theme_id(&candidate) && claimed.insert(candidate.clone()) {
            return Ok(candidate);
        }
    }
    Err(format!(
        "could not allocate a unique repair id for theme \"{id}\""
    ))
}

fn repair_theme_ids(records: &mut [Value]) -> Result<Vec<ThemeIdRepair>, String> {
    let reserved: HashSet<String> = BUILTIN_THEME_IDS
        .iter()
        .map(|id| (*id).to_owned())
        .collect();
    let mut counts: HashMap<String, usize> = HashMap::new();
    for record in records.iter() {
        if let Some(id) = record.get("id").and_then(Value::as_str) {
            *counts.entry(id.to_owned()).or_default() += 1;
        }
    }
    let mut claimed = reserved.clone();
    claimed.extend(
        records
            .iter()
            .filter_map(|record| record.get("id").and_then(Value::as_str))
            .map(str::to_owned),
    );
    let mut kept_duplicate = HashSet::new();
    let mut repairs = Vec::new();
    for (index, record) in records.iter_mut().enumerate() {
        let Some(id) = record.get("id").and_then(Value::as_str).map(str::to_owned) else {
            continue;
        };
        let duplicate = counts.get(&id).copied().unwrap_or_default() > 1;
        let safe = safe_theme_id(&id);
        let keep =
            safe && !reserved.contains(&id) && duplicate && kept_duplicate.insert(id.clone());
        if keep || (safe && !reserved.contains(&id) && !duplicate) {
            continue;
        }
        let repaired_id = allocate_repair_id(&id, &mut claimed)?;
        let Some(object) = record.as_object_mut() else {
            continue;
        };
        object.insert("id".to_owned(), Value::String(repaired_id.clone()));
        repairs.push(ThemeIdRepair {
            index,
            from: id,
            to: repaired_id,
        });
    }
    Ok(repairs)
}

fn apply_mutation_operation(
    document: &mut ThemeAuthorityDocument,
    operation: &ThemeMutationOperation,
) -> Result<(bool, Vec<ThemeIdRepair>), String> {
    match operation {
        ThemeMutationOperation::Select { theme_id } => {
            if !safe_theme_id(theme_id) {
                return Err("selected theme id is invalid".to_owned());
            }
            let (usable, _) = inspect_records(&document.records);
            let authorized = BUILTIN_THEME_IDS.contains(&theme_id.as_str())
                || usable.iter().any(|record| {
                    record.get("id").and_then(Value::as_str) == Some(theme_id.as_str())
                });
            if !authorized {
                return Err(format!(
                    "selected theme \"{theme_id}\" is unavailable or quarantined"
                ));
            }
            let changed = document.selected_theme_id != *theme_id;
            document.selected_theme_id.clone_from(theme_id);
            Ok((changed, Vec::new()))
        }
        ThemeMutationOperation::Upsert { record } => {
            let id = validate_upsert_record(record)?.to_owned();
            let matching: Vec<_> = document
                .records
                .iter()
                .enumerate()
                .filter_map(|(index, candidate)| {
                    (candidate.get("id").and_then(Value::as_str) == Some(id.as_str()))
                        .then_some(index)
                })
                .collect();
            if matching.len() > 1 {
                return Err(format!(
                    "theme id \"{id}\" has duplicate records; repair ids first"
                ));
            }
            let changed = if let Some(index) = matching.first().copied() {
                if document.records[index] == *record {
                    false
                } else {
                    document.records[index] = record.clone();
                    true
                }
            } else {
                if document.records.len() >= MAX_RECORDS {
                    return Err(format!(
                        "theme authority cannot contain more than {MAX_RECORDS} records"
                    ));
                }
                document.records.push(record.clone());
                true
            };
            Ok((changed, Vec::new()))
        }
        ThemeMutationOperation::Delete { theme_id } => {
            if !safe_theme_id(theme_id) {
                return Err("deleted theme id is invalid".to_owned());
            }
            if BUILTIN_THEME_IDS.contains(&theme_id.as_str()) {
                return Err(format!(
                    "theme id \"{theme_id}\" is reserved by a built-in theme"
                ));
            }
            let matching: Vec<_> = document
                .records
                .iter()
                .enumerate()
                .filter_map(|(index, record)| {
                    (record.get("id").and_then(Value::as_str) == Some(theme_id.as_str()))
                        .then_some(index)
                })
                .collect();
            if matching.len() > 1 {
                return Err(format!(
                    "theme id \"{theme_id}\" has duplicate records; repair ids first"
                ));
            }
            let Some(index) = matching.first().copied() else {
                return Ok((false, Vec::new()));
            };
            document.records.remove(index);
            if document.selected_theme_id == *theme_id {
                document.selected_theme_id = DEFAULT_THEME_ID.to_owned();
            }
            Ok((true, Vec::new()))
        }
        ThemeMutationOperation::RepairIds => {
            let repairs = repair_theme_ids(&mut document.records)?;
            Ok((!repairs.is_empty(), repairs))
        }
    }
}

fn append_receipt(document: &mut ThemeAuthorityDocument, receipt: ThemeMutationReceipt) {
    if document.mutation_receipts.len() == MAX_MUTATION_RECEIPTS {
        document.mutation_receipts.remove(0);
    }
    document.mutation_receipts.push(receipt);
}

fn mutate_under_stable_lock(
    paths: &AuthorityPaths,
    request: &ThemeMutationRequest,
) -> Result<LockedMutation, String> {
    if let Err(message) = validate_mutation_envelope(request) {
        return Ok(LockedMutation::Immediate(ThemeMutationResponse::Rejected {
            request_id: request.request_id.clone(),
            message,
        }));
    }
    let mut normalized_request = request.clone();
    normalized_request.request_id.make_ascii_lowercase();
    let request = &normalized_request;
    let fingerprint = request_fingerprint(request)?;
    with_stable_lock(paths, || {
        let document = match load_document(paths)? {
            Some(document) => document,
            None => migrate(paths)?,
        };
        let current_snapshot = snapshot_from(document.clone())?;
        if let Some(receipt) = document
            .mutation_receipts
            .iter()
            .find(|receipt| receipt.request_id == request.request_id)
        {
            if receipt.fingerprint != fingerprint {
                return Ok(LockedMutation::Immediate(ThemeMutationResponse::Rejected {
                    request_id: request.request_id.clone(),
                    message: "requestId was already used for a different mutation".to_owned(),
                }));
            }
            let event = ThemeAuthorityChangedEvent {
                schema_version: SCHEMA_VERSION,
                request_id: receipt.request_id.clone(),
                revision: receipt.revision,
                outcome: receipt.outcome,
            };
            return Ok(LockedMutation::Published {
                response: PublishedResponse {
                    replayed: true,
                    outcome: receipt.outcome,
                    request_id: receipt.request_id.clone(),
                    revision: receipt.revision,
                    snapshot: current_snapshot,
                    repairs: receipt.repairs.clone(),
                    maintenance_message: None,
                },
                event,
            });
        }
        if request.expected_revision != document.revision {
            return Ok(LockedMutation::Immediate(ThemeMutationResponse::Conflict {
                request_id: request.request_id.clone(),
                expected_revision: request.expected_revision,
                current_revision: document.revision,
                snapshot: current_snapshot,
            }));
        }

        let Some(next_revision) = document.revision.checked_add(1) else {
            return Ok(LockedMutation::Immediate(ThemeMutationResponse::Rejected {
                request_id: request.request_id.clone(),
                message: "theme authority revision space is exhausted".to_owned(),
            }));
        };
        if next_revision > MAX_SAFE_INTEGER_REVISION {
            return Ok(LockedMutation::Immediate(ThemeMutationResponse::Rejected {
                request_id: request.request_id.clone(),
                message: "theme authority revision reached JavaScript's safe integer limit"
                    .to_owned(),
            }));
        }
        let mut next = document;
        let (changed, repairs) = match apply_mutation_operation(&mut next, &request.operation) {
            Ok(plan) => plan,
            Err(message) => {
                return Ok(LockedMutation::Immediate(ThemeMutationResponse::Rejected {
                    request_id: request.request_id.clone(),
                    message,
                }));
            }
        };
        let outcome = if changed {
            ThemeReceiptOutcome::Committed
        } else {
            ThemeReceiptOutcome::Unchanged
        };
        next.revision = next_revision;
        append_receipt(
            &mut next,
            ThemeMutationReceipt {
                request_id: request.request_id.clone(),
                fingerprint,
                revision: next_revision,
                outcome,
                repairs: repairs.clone(),
            },
        );
        let snapshot = snapshot_from(next.clone())?;
        if let Err(message) = serialize_document(&next) {
            return Ok(LockedMutation::Immediate(ThemeMutationResponse::Rejected {
                request_id: request.request_id.clone(),
                message,
            }));
        }

        // Before publication retain the current revision plus a recovery
        // predecessor. After publication repeat cleanup so a crash at either
        // boundary always leaves at least the newest durable revision.
        compact_state_revisions(&paths.state_dir)?;
        persist_document(paths, &next)?;
        let maintenance_message = compact_state_revisions(&paths.state_dir).err();
        let event = ThemeAuthorityChangedEvent {
            schema_version: SCHEMA_VERSION,
            request_id: request.request_id.clone(),
            revision: next_revision,
            outcome,
        };
        Ok(LockedMutation::Published {
            response: PublishedResponse {
                replayed: false,
                outcome,
                request_id: request.request_id.clone(),
                revision: next_revision,
                snapshot,
                repairs,
                maintenance_message,
            },
            event,
        })
    })
}

fn mutate_with_process_lock(
    paths: &AuthorityPaths,
    process_lock: &Arc<Mutex<()>>,
    request: &ThemeMutationRequest,
) -> Result<LockedMutation, String> {
    let _guard = process_lock
        .lock()
        .map_err(|_| "theme authority mutex poisoned".to_owned())?;
    mutate_under_stable_lock(paths, request)
}

fn deliver_mutation_event(
    mutation: LockedMutation,
    emit: impl FnOnce(&ThemeAuthorityChangedEvent) -> Result<(), String>,
) -> ThemeMutationResponse {
    let (response, event) = match mutation {
        LockedMutation::Published { response, event } => (response, event),
        LockedMutation::Immediate(response) => return response,
    };
    let delivery = match emit(&event) {
        Ok(()) => ThemeEventDelivery::Delivered,
        Err(message) => ThemeEventDelivery::Failed { message },
    };
    if response.replayed {
        ThemeMutationResponse::Replayed {
            request_id: response.request_id,
            revision: response.revision,
            original_outcome: response.outcome,
            snapshot: response.snapshot,
            repairs: response.repairs,
            delivery,
        }
    } else if response.outcome == ThemeReceiptOutcome::Committed {
        ThemeMutationResponse::Committed {
            request_id: response.request_id,
            revision: response.revision,
            snapshot: response.snapshot,
            repairs: response.repairs,
            delivery,
            maintenance_message: response.maintenance_message,
        }
    } else {
        ThemeMutationResponse::Unchanged {
            request_id: response.request_id,
            revision: response.revision,
            snapshot: response.snapshot,
            repairs: response.repairs,
            delivery,
            maintenance_message: response.maintenance_message,
        }
    }
}

fn snapshot_locked(paths: &AuthorityPaths) -> Result<ThemeAuthoritySnapshot, String> {
    with_stable_lock(paths, || {
        let document = match load_document(paths)? {
            Some(document) => document,
            None => migrate(paths)?,
        };
        snapshot_from(document)
    })
}

// Both authority commands are runtime-generic: the remote dispatcher calls them
// under whatever runtime hosts it, including the mock one in tests.
#[tauri::command]
pub async fn theme_authority_snapshot<R: Runtime>(
    app: AppHandle<R>,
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

/// Applies one durable CAS mutation and reports event delivery independently.
#[tauri::command]
pub async fn theme_authority_mutate<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, ThemeAuthorityState>,
    mut request: ThemeMutationRequest,
) -> Result<ThemeMutationResponse, String> {
    if let Err(message) = validate_mutation_envelope(&request) {
        return Ok(ThemeMutationResponse::Rejected {
            request_id: request.request_id,
            message,
        });
    }
    request.request_id.make_ascii_lowercase();
    let request_id = request.request_id.clone();
    let app_data = match app.path().app_data_dir() {
        Ok(path) => path,
        Err(error) => {
            return Ok(ThemeMutationResponse::Retryable {
                request_id,
                message: error.to_string(),
            });
        }
    };
    let process_lock = Arc::clone(&state.process_lock);
    let locked = tauri::async_runtime::spawn_blocking(move || {
        mutate_with_process_lock(&AuthorityPaths::new(app_data), &process_lock, &request)
    })
    .await;
    match locked {
        Ok(Ok(mutation)) => Ok(deliver_mutation_event(mutation, |event| {
            app.emit(CHANGED_EVENT, event)
                .map_err(|error| error.to_string())
        })),
        Ok(Err(message)) => Ok(ThemeMutationResponse::Retryable {
            request_id,
            message,
        }),
        Err(error) => Ok(ThemeMutationResponse::Retryable {
            request_id,
            message: error.to_string(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;
    use tempfile::TempDir;

    fn theme(id: &str) -> Value {
        serde_json::json!({
            "id": id,
            "name": "Test",
            "variants": {"dark": {"colors": {"background": "#000"}}}
        })
    }

    fn request(
        sequence: u64,
        expected_revision: u64,
        operation: ThemeMutationOperation,
    ) -> ThemeMutationRequest {
        ThemeMutationRequest {
            request_id: format!("00000000-0000-4000-8000-{sequence:012x}"),
            expected_revision,
            operation,
        }
    }

    fn mutate(
        paths: &AuthorityPaths,
        process_lock: &Arc<Mutex<()>>,
        request: &ThemeMutationRequest,
    ) -> ThemeMutationResponse {
        let locked = mutate_with_process_lock(paths, process_lock, request).unwrap();
        deliver_mutation_event(locked, |_| Ok(()))
    }

    fn document(revision: u64, records: Vec<Value>) -> ThemeAuthorityDocument {
        let first_receipt_revision = revision
            .saturating_add(1)
            .saturating_sub(MAX_MUTATION_RECEIPTS as u64)
            .max(2);
        ThemeAuthorityDocument {
            schema_version: SCHEMA_VERSION,
            revision,
            selected_theme_id: DEFAULT_THEME_ID.to_owned(),
            records,
            migration_diagnostics: vec![],
            mutation_receipts: (first_receipt_revision..=revision)
                .map(|receipt_revision| receipt(receipt_revision, receipt_revision))
                .collect(),
        }
    }

    fn receipt(sequence: u64, revision: u64) -> ThemeMutationReceipt {
        ThemeMutationReceipt {
            request_id: request(sequence, 1, ThemeMutationOperation::RepairIds).request_id,
            fingerprint: "0".repeat(64),
            revision,
            outcome: ThemeReceiptOutcome::Unchanged,
            repairs: vec![],
        }
    }

    #[test]
    fn an_older_builds_authority_directory_is_carried_over() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        let process_lock = Arc::new(Mutex::new(()));
        assert_eq!(snapshot_locked(&paths).unwrap().revision, 1);
        let response = mutate(
            &paths,
            &process_lock,
            &request(
                1,
                1,
                ThemeMutationOperation::Upsert {
                    record: theme("kept"),
                },
            ),
        );
        assert!(
            matches!(response, ThemeMutationResponse::Committed { .. }),
            "{response:?}"
        );
        let before = snapshot_locked(&paths).unwrap();
        assert!(!before.records.is_empty());
        fs::rename(&paths.state_dir, temp.path().join(LEGACY_STATE_DIR)).unwrap();

        let after = snapshot_locked(&paths).unwrap();
        assert_eq!(after.revision, before.revision);
        assert_eq!(after.records, before.records);
        assert!(!temp.path().join(LEGACY_STATE_DIR).exists());

        // Idempotent: a second read finds nothing left to move.
        assert_eq!(snapshot_locked(&paths).unwrap().records, before.records);
    }

    #[test]
    fn a_current_authority_directory_wins_over_an_older_one() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        let current = snapshot_locked(&paths).unwrap();
        let legacy = temp.path().join(LEGACY_STATE_DIR);
        fs::create_dir(&legacy).unwrap();
        fs::write(legacy.join("state-99.json"), b"not read").unwrap();

        assert_eq!(snapshot_locked(&paths).unwrap().revision, current.revision);
        assert_eq!(fs::read(legacy.join("state-99.json")).unwrap(), b"not read");
    }

    #[test]
    fn concurrent_writers_serialize_and_stale_cas_conflicts() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        assert_eq!(snapshot_locked(&paths).unwrap().revision, 1);
        let process_lock = Arc::new(Mutex::new(()));
        let barrier = Arc::new(Barrier::new(3));
        let mut writers = Vec::new();
        for (sequence, id) in [(1, "writer-one"), (2, "writer-two")] {
            let app_data = temp.path().to_path_buf();
            let process_lock = Arc::clone(&process_lock);
            let barrier = Arc::clone(&barrier);
            writers.push(std::thread::spawn(move || {
                let request = request(
                    sequence,
                    1,
                    ThemeMutationOperation::Upsert { record: theme(id) },
                );
                barrier.wait();
                mutate(&AuthorityPaths::new(app_data), &process_lock, &request)
            }));
        }
        barrier.wait();
        let responses: Vec<_> = writers
            .into_iter()
            .map(|writer| writer.join().unwrap())
            .collect();

        assert_eq!(
            responses
                .iter()
                .filter(|response| matches!(response, ThemeMutationResponse::Committed { .. }))
                .count(),
            1
        );
        assert_eq!(
            responses
                .iter()
                .filter(|response| matches!(response, ThemeMutationResponse::Conflict { .. }))
                .count(),
            1
        );
        let snapshot = snapshot_locked(&paths).unwrap();
        assert_eq!(snapshot.revision, 2);
        assert_eq!(snapshot.usable_records.len(), 1);
    }

    #[test]
    fn replay_precedes_cas_and_request_id_mismatch_is_rejected() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        let process_lock = Arc::new(Mutex::new(()));
        snapshot_locked(&paths).unwrap();
        let first = request(
            10,
            1,
            ThemeMutationOperation::Upsert {
                record: theme("first-theme"),
            },
        );
        assert!(matches!(
            mutate(&paths, &process_lock, &first),
            ThemeMutationResponse::Committed { revision: 2, .. }
        ));
        let second = request(
            11,
            2,
            ThemeMutationOperation::Upsert {
                record: theme("second-theme"),
            },
        );
        assert!(matches!(
            mutate(&paths, &process_lock, &second),
            ThemeMutationResponse::Committed { revision: 3, .. }
        ));

        let replay = mutate(&paths, &process_lock, &first);
        assert!(matches!(
            replay,
            ThemeMutationResponse::Replayed {
                revision: 2,
                snapshot: ThemeAuthoritySnapshot { revision: 3, .. },
                ..
            }
        ));
        let mismatch = ThemeMutationRequest {
            request_id: first.request_id.clone(),
            expected_revision: 1,
            operation: ThemeMutationOperation::RepairIds,
        };
        assert!(matches!(
            mutate(&paths, &process_lock, &mismatch),
            ThemeMutationResponse::Rejected { .. }
        ));
        assert_eq!(snapshot_locked(&paths).unwrap().revision, 3);
    }

    #[test]
    fn unchanged_mutation_still_persists_a_replay_receipt() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        let process_lock = Arc::new(Mutex::new(()));
        snapshot_locked(&paths).unwrap();
        let unchanged = request(
            20,
            1,
            ThemeMutationOperation::Select {
                theme_id: DEFAULT_THEME_ID.to_owned(),
            },
        );

        assert!(matches!(
            mutate(&paths, &process_lock, &unchanged),
            ThemeMutationResponse::Unchanged { revision: 2, .. }
        ));
        let persisted = load_document(&paths).unwrap().unwrap();
        assert_eq!(persisted.revision, 2);
        assert_eq!(persisted.mutation_receipts.len(), 1);
        assert_eq!(
            persisted.mutation_receipts[0].outcome,
            ThemeReceiptOutcome::Unchanged
        );
        assert!(matches!(
            mutate(&paths, &process_lock, &unchanged),
            ThemeMutationResponse::Replayed {
                revision: 2,
                original_outcome: ThemeReceiptOutcome::Unchanged,
                ..
            }
        ));
    }

    #[test]
    fn selection_accepts_only_builtin_or_unique_usable_authority() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        let process_lock = Arc::new(Mutex::new(()));
        snapshot_locked(&paths).unwrap();
        let upsert = request(
            30,
            1,
            ThemeMutationOperation::Upsert {
                record: theme("selected-custom"),
            },
        );
        assert!(matches!(
            mutate(&paths, &process_lock, &upsert),
            ThemeMutationResponse::Committed { revision: 2, .. }
        ));
        let select = request(
            31,
            2,
            ThemeMutationOperation::Select {
                theme_id: "selected-custom".to_owned(),
            },
        );
        assert!(matches!(
            mutate(&paths, &process_lock, &select),
            ThemeMutationResponse::Committed {
                revision: 3,
                snapshot: ThemeAuthoritySnapshot {
                    selected_theme_id,
                    ..
                },
                ..
            } if selected_theme_id == "selected-custom"
        ));
        let missing = request(
            32,
            3,
            ThemeMutationOperation::Select {
                theme_id: "missing-theme".to_owned(),
            },
        );
        assert!(matches!(
            mutate(&paths, &process_lock, &missing),
            ThemeMutationResponse::Rejected { .. }
        ));
        let snapshot = snapshot_locked(&paths).unwrap();
        assert_eq!(snapshot.revision, 3);
        assert_eq!(snapshot.selected_theme_id, "selected-custom");
    }

    #[test]
    fn delete_selected_is_atomic_replayable_and_cas_guarded() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        let process_lock = Arc::new(Mutex::new(()));
        snapshot_locked(&paths).unwrap();
        let upsert = request(
            90,
            1,
            ThemeMutationOperation::Upsert {
                record: theme("delete-selected"),
            },
        );
        assert!(matches!(
            mutate(&paths, &process_lock, &upsert),
            ThemeMutationResponse::Committed { revision: 2, .. }
        ));
        let stale_delete = request(
            91,
            1,
            ThemeMutationOperation::Delete {
                theme_id: "delete-selected".to_owned(),
            },
        );
        assert!(matches!(
            mutate(&paths, &process_lock, &stale_delete),
            ThemeMutationResponse::Conflict {
                expected_revision: 1,
                current_revision: 2,
                ..
            }
        ));
        let select = request(
            92,
            2,
            ThemeMutationOperation::Select {
                theme_id: "delete-selected".to_owned(),
            },
        );
        assert!(matches!(
            mutate(&paths, &process_lock, &select),
            ThemeMutationResponse::Committed { revision: 3, .. }
        ));
        let delete = request(
            93,
            3,
            ThemeMutationOperation::Delete {
                theme_id: "delete-selected".to_owned(),
            },
        );
        assert!(matches!(
            mutate(&paths, &process_lock, &delete),
            ThemeMutationResponse::Committed {
                revision: 4,
                snapshot:
                    ThemeAuthoritySnapshot {
                        selected_theme_id,
                        records,
                        ..
                    },
                ..
            } if selected_theme_id == DEFAULT_THEME_ID && records.is_empty()
        ));
        let persisted = load_document(&paths).unwrap().unwrap();
        assert_eq!(persisted.revision, 4);
        assert_eq!(persisted.selected_theme_id, DEFAULT_THEME_ID);
        assert!(persisted.records.is_empty());
        assert!(matches!(
            mutate(&paths, &process_lock, &delete),
            ThemeMutationResponse::Replayed {
                revision: 4,
                original_outcome: ThemeReceiptOutcome::Committed,
                snapshot: ThemeAuthoritySnapshot { revision: 4, .. },
                ..
            }
        ));
        let mismatch = ThemeMutationRequest {
            request_id: delete.request_id.clone(),
            expected_revision: delete.expected_revision,
            operation: ThemeMutationOperation::Delete {
                theme_id: "other-theme".to_owned(),
            },
        };
        assert!(matches!(
            mutate(&paths, &process_lock, &mismatch),
            ThemeMutationResponse::Rejected { .. }
        ));
        assert_eq!(load_document(&paths).unwrap().unwrap(), persisted);
    }

    #[test]
    fn delete_missing_publishes_an_unchanged_receipt() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        let process_lock = Arc::new(Mutex::new(()));
        snapshot_locked(&paths).unwrap();
        let delete = request(
            94,
            1,
            ThemeMutationOperation::Delete {
                theme_id: "missing-theme".to_owned(),
            },
        );

        assert!(matches!(
            mutate(&paths, &process_lock, &delete),
            ThemeMutationResponse::Unchanged {
                revision: 2,
                snapshot: ThemeAuthoritySnapshot { records, .. },
                ..
            } if records.is_empty()
        ));
        let persisted = load_document(&paths).unwrap().unwrap();
        assert_eq!(persisted.mutation_receipts.len(), 1);
        assert_eq!(
            persisted.mutation_receipts[0].outcome,
            ThemeReceiptOutcome::Unchanged
        );
        assert!(matches!(
            mutate(&paths, &process_lock, &delete),
            ThemeMutationResponse::Replayed {
                revision: 2,
                original_outcome: ThemeReceiptOutcome::Unchanged,
                ..
            }
        ));
    }

    #[test]
    fn delete_rejects_builtin_unsafe_overlong_and_duplicate_ids() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        let process_lock = Arc::new(Mutex::new(()));
        persist_document(
            &paths,
            &document(1, vec![theme("duplicate"), theme("duplicate")]),
        )
        .unwrap();
        for (sequence, theme_id) in [
            (95, "claude".to_owned()),
            (96, "../bad".to_owned()),
            (97, "x".repeat(65)),
        ] {
            assert!(matches!(
                mutate(
                    &paths,
                    &process_lock,
                    &request(sequence, 1, ThemeMutationOperation::Delete { theme_id })
                ),
                ThemeMutationResponse::Rejected { .. }
            ));
        }
        let duplicate = request(
            98,
            1,
            ThemeMutationOperation::Delete {
                theme_id: "duplicate".to_owned(),
            },
        );
        let ThemeMutationResponse::Rejected { message, .. } =
            mutate(&paths, &process_lock, &duplicate)
        else {
            panic!("duplicate delete must reject");
        };
        assert!(message.contains("repair ids first"));
        let persisted = load_document(&paths).unwrap().unwrap();
        assert_eq!(persisted.revision, 1);
        assert_eq!(persisted.records.len(), 2);
    }

    #[test]
    fn delete_operates_at_the_record_capacity_boundary() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        let process_lock = Arc::new(Mutex::new(()));
        let records = (0..MAX_RECORDS)
            .map(|index| theme(&format!("capacity-{index}")))
            .collect();
        persist_document(&paths, &document(1, records)).unwrap();
        let delete = request(
            99,
            1,
            ThemeMutationOperation::Delete {
                theme_id: format!("capacity-{}", MAX_RECORDS - 1),
            },
        );

        assert!(matches!(
            mutate(&paths, &process_lock, &delete),
            ThemeMutationResponse::Committed {
                revision: 2,
                snapshot: ThemeAuthoritySnapshot { records, .. },
                ..
            } if records.len() == MAX_RECORDS - 1
        ));
    }

    #[test]
    fn repair_ids_is_stable_ordered_and_collision_safe() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        persist_document(
            &paths,
            &document(
                1,
                vec![
                    theme("tokyo-night"),
                    theme("duplicate"),
                    theme("duplicate"),
                    theme("duplicate-custom"),
                    theme("tokyo-night-custom"),
                ],
            ),
        )
        .unwrap();
        let process_lock = Arc::new(Mutex::new(()));
        let repair = request(40, 1, ThemeMutationOperation::RepairIds);

        let response = mutate(&paths, &process_lock, &repair);
        let ThemeMutationResponse::Committed {
            revision,
            repairs,
            snapshot,
            ..
        } = response
        else {
            panic!("repair must commit");
        };
        assert_eq!(revision, 2);
        assert_eq!(
            repairs,
            vec![
                ThemeIdRepair {
                    index: 0,
                    from: "tokyo-night".to_owned(),
                    to: "tokyo-night-custom-2".to_owned(),
                },
                ThemeIdRepair {
                    index: 2,
                    from: "duplicate".to_owned(),
                    to: "duplicate-custom-2".to_owned(),
                },
            ]
        );
        assert!(snapshot.conflicts.is_empty());
        let second = request(41, 2, ThemeMutationOperation::RepairIds);
        assert!(matches!(
            mutate(&paths, &process_lock, &second),
            ThemeMutationResponse::Unchanged {
                revision: 3,
                repairs,
                ..
            } if repairs.is_empty()
        ));
    }

    #[test]
    fn repair_ids_repairs_unsafe_strings_but_preserves_non_string_id_shapes() {
        let mut records = vec![
            theme("../bad"),
            theme("duplicate"),
            theme("duplicate"),
            serde_json::json!({"name":"Missing","variants":{"dark":{}}}),
            serde_json::json!({"id":7,"name":"Numeric","variants":{"dark":{}}}),
        ];
        let untouched_missing = records[3].clone();
        let untouched_numeric = records[4].clone();

        let repairs = repair_theme_ids(&mut records).unwrap();

        assert_eq!(
            repairs,
            vec![
                ThemeIdRepair {
                    index: 0,
                    from: "../bad".to_owned(),
                    to: "bad-custom".to_owned(),
                },
                ThemeIdRepair {
                    index: 2,
                    from: "duplicate".to_owned(),
                    to: "duplicate-custom".to_owned(),
                },
            ]
        );
        assert_eq!(records[0], theme("bad-custom"));
        assert_eq!(records[1], theme("duplicate"));
        assert_eq!(records[2], theme("duplicate-custom"));
        assert_eq!(records[3], untouched_missing);
        assert_eq!(records[4], untouched_numeric);
    }

    #[test]
    fn receipt_eviction_is_bounded_and_future_revisions_fail_closed() {
        let mut authority = document(MAX_MUTATION_RECEIPTS as u64 + 1, vec![]);
        validate_document(&authority, authority.revision).unwrap();

        authority.revision += 1;
        let next_revision = authority.revision;
        append_receipt(&mut authority, receipt(next_revision, next_revision));
        assert_eq!(authority.mutation_receipts.len(), MAX_MUTATION_RECEIPTS);
        assert_eq!(
            authority.mutation_receipts.first().unwrap().request_id,
            request(3, 1, ThemeMutationOperation::RepairIds).request_id
        );
        validate_document(&authority, authority.revision).unwrap();

        authority.mutation_receipts.last_mut().unwrap().revision = authority.revision + 1;
        assert!(validate_document(&authority, authority.revision)
            .unwrap_err()
            .contains("receipt revisions"));
    }

    #[test]
    fn receipt_history_must_be_a_consecutive_suffix_ending_at_document_revision() {
        let migration = document(1, vec![]);
        validate_document(&migration, 1).unwrap();

        let mut empty_after_migration = document(2, vec![]);
        empty_after_migration.mutation_receipts.clear();
        assert!(validate_document(&empty_after_migration, 2)
            .unwrap_err()
            .contains("bounded suffix"));

        let mut gap = document(4, vec![]);
        gap.mutation_receipts[1].revision += 1;
        assert!(validate_document(&gap, 4)
            .unwrap_err()
            .contains("receipt revisions"));

        let mut stale_tail = document(4, vec![]);
        stale_tail.mutation_receipts.pop();
        assert!(validate_document(&stale_tail, 4)
            .unwrap_err()
            .contains("bounded suffix"));

        let mut truncated_prefix = document(4, vec![]);
        truncated_prefix.mutation_receipts.drain(..2);
        assert!(validate_document(&truncated_prefix, 4)
            .unwrap_err()
            .contains("bounded suffix"));

        let mut impossible_migration_receipt = document(2, vec![]);
        impossible_migration_receipt
            .mutation_receipts
            .insert(0, receipt(1, 1));
        assert!(validate_document(&impossible_migration_receipt, 2)
            .unwrap_err()
            .contains("bounded suffix"));
    }

    #[test]
    fn event_delivery_occurs_after_unlock_and_failure_does_not_remutate() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        let process_lock = Arc::new(Mutex::new(()));
        snapshot_locked(&paths).unwrap();
        let request = request(
            50,
            1,
            ThemeMutationOperation::Upsert {
                record: theme("event-theme"),
            },
        );
        let locked = mutate_with_process_lock(&paths, &process_lock, &request).unwrap();
        let before_delivery = load_document(&paths).unwrap().unwrap();
        assert_eq!(before_delivery.revision, 2);
        let response = deliver_mutation_event(locked, |event| {
            assert_eq!(
                event,
                &ThemeAuthorityChangedEvent {
                    schema_version: SCHEMA_VERSION,
                    request_id: request.request_id.clone(),
                    revision: 2,
                    outcome: ThemeReceiptOutcome::Committed,
                }
            );
            assert!(process_lock.try_lock().is_ok());
            let file = open_lock_file(&paths.lock_file).unwrap();
            FileExt::try_lock_exclusive(&file).unwrap();
            FileExt::unlock(&file).unwrap();
            Err("injected delivery failure".to_owned())
        });
        assert!(matches!(
            response,
            ThemeMutationResponse::Committed {
                revision: 2,
                delivery: ThemeEventDelivery::Failed { .. },
                ..
            }
        ));
        assert_eq!(load_document(&paths).unwrap().unwrap(), before_delivery);

        let replay = mutate_with_process_lock(&paths, &process_lock, &request).unwrap();
        assert!(matches!(
            deliver_mutation_event(replay, |_| Ok(())),
            ThemeMutationResponse::Replayed {
                revision: 2,
                delivery: ThemeEventDelivery::Delivered,
                ..
            }
        ));
        assert_eq!(load_document(&paths).unwrap().unwrap(), before_delivery);
    }

    #[test]
    fn cleanup_is_ordered_after_publish_and_never_deletes_theme_files() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        let legacy_theme_file = temp.path().join(LEGACY_THEMES_FILE);
        fs::write(&legacy_theme_file, b"theme bytes").unwrap();
        for revision in 1..=4 {
            persist_document(
                &paths,
                &document(revision, vec![theme(&format!("theme-{revision}"))]),
            )
            .unwrap();
        }

        compact_state_revisions(&paths.state_dir).unwrap();
        assert_eq!(
            state_revision_paths(&paths.state_dir)
                .unwrap()
                .into_iter()
                .map(|(revision, _)| revision)
                .collect::<Vec<_>>(),
            vec![3, 4]
        );
        let next = document(5, vec![theme("theme-5")]);
        persist_document(&paths, &next).unwrap();
        // Simulate process death after durable publication and before cleanup.
        assert_eq!(load_document(&paths).unwrap(), Some(next));
        assert_eq!(fs::read(&legacy_theme_file).unwrap(), b"theme bytes");

        compact_state_revisions(&paths.state_dir).unwrap();
        assert_eq!(
            state_revision_paths(&paths.state_dir)
                .unwrap()
                .into_iter()
                .map(|(revision, _)| revision)
                .collect::<Vec<_>>(),
            vec![4, 5]
        );
        assert_eq!(fs::read(&legacy_theme_file).unwrap(), b"theme bytes");
    }

    #[test]
    fn mutation_compaction_preserves_tha1_publication_reserve() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        for revision in 1..=3 {
            persist_document(&paths, &document(revision, vec![])).unwrap();
        }
        fill_state_dir(&paths, MAX_STATE_DIR_ENTRIES - 4);
        assert_eq!(
            fs::read_dir(&paths.state_dir).unwrap().count(),
            MAX_STATE_DIR_ENTRIES - 1
        );
        let process_lock = Arc::new(Mutex::new(()));
        let request = request(55, 3, ThemeMutationOperation::RepairIds);

        assert!(matches!(
            mutate(&paths, &process_lock, &request),
            ThemeMutationResponse::Unchanged { revision: 4, .. }
        ));
        assert_eq!(
            state_revision_paths(&paths.state_dir)
                .unwrap()
                .into_iter()
                .map(|(revision, _)| revision)
                .collect::<Vec<_>>(),
            vec![3, 4]
        );
        assert_eq!(
            fs::read_dir(&paths.state_dir).unwrap().count(),
            RETAINED_STATE_REVISIONS
        );
    }

    #[test]
    fn request_fingerprint_canonicalizes_nested_object_order() {
        let left_record: Value = serde_json::from_str(
            r##"{"id":"ordered-theme","name":"Ordered","variants":{"dark":{"colors":{"foreground":"#fff","background":"#000"}}}}"##,
        )
        .unwrap();
        let right_record: Value = serde_json::from_str(
            r##"{"variants":{"dark":{"colors":{"background":"#000","foreground":"#fff"}}},"name":"Ordered","id":"ordered-theme"}"##,
        )
        .unwrap();
        let left = request(
            60,
            1,
            ThemeMutationOperation::Upsert {
                record: left_record,
            },
        );
        let right = request(
            61,
            1,
            ThemeMutationOperation::Upsert {
                record: right_record,
            },
        );
        assert_eq!(
            request_fingerprint(&left).unwrap(),
            request_fingerprint(&right).unwrap()
        );
    }

    #[test]
    fn mutation_wire_is_tagged_and_camel_case() {
        let operation = ThemeMutationOperation::Select {
            theme_id: "claude".to_owned(),
        };
        assert_eq!(
            serde_json::to_value(&operation).unwrap(),
            serde_json::json!({"kind":"select","themeId":"claude"})
        );
        let delete = ThemeMutationOperation::Delete {
            theme_id: "custom-theme".to_owned(),
        };
        assert_eq!(
            serde_json::to_value(&delete).unwrap(),
            serde_json::json!({"kind":"delete","themeId":"custom-theme"})
        );
        let response = ThemeMutationResponse::Conflict {
            request_id: request(70, 1, ThemeMutationOperation::RepairIds).request_id,
            expected_revision: 1,
            current_revision: 2,
            snapshot: snapshot_from(document(2, vec![])).unwrap(),
        };
        let value = serde_json::to_value(response).unwrap();
        assert_eq!(value["status"], "conflict");
        assert_eq!(value["expectedRevision"], 1);
        assert_eq!(value["currentRevision"], 2);
        assert!(value.get("expected_revision").is_none());
    }

    #[test]
    fn uuid_case_is_canonicalized_and_zero_revision_is_a_cas_conflict() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        let process_lock = Arc::new(Mutex::new(()));
        snapshot_locked(&paths).unwrap();
        let mut uppercase = request(
            80,
            1,
            ThemeMutationOperation::Select {
                theme_id: DEFAULT_THEME_ID.to_owned(),
            },
        );
        uppercase.request_id.make_ascii_uppercase();
        assert!(validate_mutation_envelope(&uppercase).is_ok());
        let response = mutate(&paths, &process_lock, &uppercase);
        assert!(matches!(
            response,
            ThemeMutationResponse::Unchanged {
                request_id,
                revision: 2,
                ..
            } if request_id == uppercase.request_id.to_ascii_lowercase()
        ));
        assert!(is_canonical_uuid(
            &load_document(&paths).unwrap().unwrap().mutation_receipts[0].request_id
        ));

        let stale = request(81, 0, ThemeMutationOperation::RepairIds);
        assert!(matches!(
            mutate(&paths, &process_lock, &stale),
            ThemeMutationResponse::Conflict {
                expected_revision: 0,
                current_revision: 2,
                ..
            }
        ));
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
            mutation_receipts: vec![],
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
    fn abandoned_temporaries_at_the_scan_cap_are_reclaimed_under_lock() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        fill_state_dir(&paths, MAX_STATE_DIR_ENTRIES);

        let snapshot = snapshot_locked(&paths).unwrap();

        assert_eq!(snapshot.revision, 1);
        assert_eq!(fs::read_dir(&paths.state_dir).unwrap().count(), 1);
        assert!(paths.state_dir.join(state_filename(1)).is_file());
    }

    #[test]
    fn hostile_matching_temporary_directory_fails_closed() {
        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        fs::create_dir_all(
            paths
                .state_dir
                .join(".theme-state-tmp-hostile-directory.tmp"),
        )
        .unwrap();

        let error = snapshot_locked(&paths).unwrap_err();

        assert!(error.contains("not a regular non-reparse file"));
        assert!(paths
            .state_dir
            .join(".theme-state-tmp-hostile-directory.tmp")
            .is_dir());
        assert!(!paths.state_dir.join(state_filename(1)).exists());
    }

    #[cfg(unix)]
    #[test]
    fn canonical_named_fifo_is_rejected_without_waiting_for_a_writer() {
        use std::{ffi::CString, os::unix::ffi::OsStrExt, time::Duration};

        let temp = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        fs::create_dir_all(&paths.state_dir).unwrap();
        let fifo = paths.state_dir.join(state_filename(1));
        let fifo_bytes = CString::new(fifo.as_os_str().as_bytes()).unwrap();
        // SAFETY: `fifo_bytes` is a live NUL-terminated path and the mode is valid.
        assert_eq!(unsafe { libc::mkfifo(fifo_bytes.as_ptr(), 0o600) }, 0);

        let started = std::time::Instant::now();
        let error = load_document(&paths).unwrap_err();

        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(error.contains("not a regular file"));
    }

    #[cfg(unix)]
    #[test]
    fn hostile_matching_temporary_symlink_fails_closed() {
        use std::os::unix::fs::symlink;

        let temp = TempDir::new().unwrap();
        let outside = TempDir::new().unwrap();
        let paths = AuthorityPaths::new(temp.path().to_path_buf());
        fs::create_dir_all(&paths.state_dir).unwrap();
        let outside_file = outside.path().join("outside");
        fs::write(&outside_file, b"preserve").unwrap();
        let hostile = paths.state_dir.join(".theme-state-tmp-hostile-link.tmp");
        symlink(&outside_file, &hostile).unwrap();

        let error = snapshot_locked(&paths).unwrap_err();

        assert!(error.contains("not a regular non-reparse file"));
        assert_eq!(fs::read(&outside_file).unwrap(), b"preserve");
        assert!(fs::symlink_metadata(&hostile)
            .unwrap()
            .file_type()
            .is_symlink());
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
            mutation_receipts: vec![],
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
        assert_eq!(snapshot_locked(&full_paths).unwrap().revision, 1);
        assert_eq!(fs::read_dir(&full_paths.state_dir).unwrap().count(), 1);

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
            mutation_receipts: vec![],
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
            mutation_receipts: vec![],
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
            mutation_receipts: vec![],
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
    fn board_palette_rejects_malformed_entries_and_accepts_user_names() {
        for palette in [
            serde_json::json!([]),
            serde_json::json!({"blue": 7}),
            serde_json::json!({"blue": ""}),
            serde_json::json!({" ": "#123456"}),
        ] {
            let record = serde_json::json!({
                "id": "palette-test", "name": "Palette",
                "variants": {"dark": {"boardColours": palette}}
            });
            assert!(
                !valid_theme_record(&record),
                "accepted malformed palette: {record}"
            );
        }
        let record = serde_json::json!({
            "id": "palette-test", "name": "Palette",
            "variants": {"dark": {"boardColours": {"my-hue": "#123456"}}}
        });
        assert!(valid_theme_record(&record));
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

    /// A custom theme passes both validators, so a key only one side knows is
    /// refused by the other.
    #[test]
    fn color_keys_equal_the_frontend_validators_own_list() {
        let validator = std::path::Path::new(hylla_config::source_root::test_package_dir_str())
            .join("../src/modules/theme/validateTheme.ts");
        let source = std::fs::read_to_string(&validator).expect("the frontend theme validator");
        let list = source
            .split_once("const COLOR_KEYS")
            .and_then(|(_, rest)| rest.split_once("= ["))
            .and_then(|(_, rest)| rest.split_once("];"))
            .map(|(list, _)| list)
            .unwrap_or_else(|| panic!("{} must declare COLOR_KEYS", validator.display()));
        let frontend: Vec<&str> = list
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(|line| {
                line.strip_prefix('"')
                    .and_then(|line| line.strip_suffix("\","))
                    .unwrap_or_else(|| panic!("unreadable COLOR_KEYS entry: {line}"))
            })
            .collect();
        assert_eq!(frontend, COLOR_KEYS, "{}", validator.display());
    }

    #[test]
    fn a_custom_theme_may_declare_its_destructive_label() {
        let declared = serde_json::json!({
            "id": "red-label",
            "name": "Red label",
            "variants": {"dark": {"colors": {
                "destructive": "#e7000b",
                "destructiveForeground": "#ffffff"
            }}}
        });
        assert!(valid_theme_record(&declared));

        let unknown = serde_json::json!({
            "id": "red-label",
            "name": "Red label",
            "variants": {"dark": {"colors": {"destructiveBackground": "#ffffff"}}}
        });
        assert!(!valid_theme_record(&unknown));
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
            mutation_receipts: vec![],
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
            mutation_receipts: vec![],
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
