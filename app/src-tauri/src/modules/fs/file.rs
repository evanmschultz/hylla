use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock, Weak};
use std::time::UNIX_EPOCH;

use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::Emitter;
use tempfile::NamedTempFile;

use crate::modules::workspace::{resolve_path, WorkspaceEnv};

const MAX_READ_BYTES: u64 = 10 * 1024 * 1024; // 10 MB
/// Ceiling for explicit "open anyway"; mirrored as FORCE_READ_LIMIT in useDocument.ts.
const FORCE_MAX_READ_BYTES: u64 = 50 * 1024 * 1024;
const BINARY_SNIFF_BYTES: usize = 8 * 1024;
const HASH_READ_BUFFER_BYTES: usize = 64 * 1024;

type PathLock = Arc<Mutex<()>>;

/// Process-local path locks serialize editor writes with app-owned renames.
static PATH_LOCKS: OnceLock<Mutex<HashMap<PathBuf, Weak<Mutex<()>>>>> = OnceLock::new();

/// Shared reads/writes exclude app-owned namespace mutations without
/// serializing unrelated paths.
static RENAME_WRITE_FENCE: OnceLock<RwLock<()>> = OnceLock::new();

/// Runs a complete file snapshot/write while app-owned namespace mutations are
/// excluded.
pub(super) fn with_write_fence<T>(operation: impl FnOnce() -> T) -> T {
    let fence = RENAME_WRITE_FENCE.get_or_init(|| RwLock::new(()));
    let _guard = fence
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    operation()
}

/// Runs a namespace mutation exclusively against app-owned reads, writes, and
/// other namespace mutations.
pub(super) fn with_rename_fence<T>(operation: impl FnOnce() -> T) -> T {
    let fence = RENAME_WRITE_FENCE.get_or_init(|| RwLock::new(()));
    let _guard = fence
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    operation()
}

/// Reuses a live lock while allowing unused path entries to drain.
fn path_lock(path: &Path) -> PathLock {
    let registry = PATH_LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut locks = registry
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = locks.get(path).and_then(Weak::upgrade) {
        return lock;
    }
    let lock = Arc::new(Mutex::new(()));
    locks.insert(path.to_path_buf(), Arc::downgrade(&lock));
    lock
}

/// Runs one filesystem mutation under sorted, de-duplicated resolved-path locks.
pub(super) fn with_resolved_paths_locked<T>(paths: &[&Path], operation: impl FnOnce() -> T) -> T {
    let mut keys: Vec<PathBuf> = paths.iter().map(|path| path.to_path_buf()).collect();
    keys.sort_unstable();
    keys.dedup();
    let locks: Vec<PathLock> = keys.iter().map(|path| path_lock(path)).collect();
    let _guards: Vec<_> = locks
        .iter()
        .map(|lock| lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
        .collect();
    operation()
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ReadResult {
    Text {
        content: String,
        size: u64,
        mtime: u64,
        version: String,
    },
    Binary {
        size: u64,
    },
    /// File exceeds MAX_READ_BYTES. UI decides whether to offer "open anyway".
    TooLarge {
        size: u64,
        limit: u64,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StatKind {
    File,
    Dir,
    Symlink,
}

#[derive(Serialize)]
pub struct FileStat {
    pub size: u64,
    pub mtime: u64,
    pub kind: StatKind,
    /// Whether the path is a folder once any link is followed: the one way
    /// to learn what a link a listing named leads to.
    pub is_dir: bool,
}

fn mtime_millis(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn digest_hex(digest: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut version = String::with_capacity(64);
    for byte in digest {
        version.push(HEX[(byte >> 4) as usize] as char);
        version.push(HEX[(byte & 0x0f) as usize] as char);
    }
    version
}

fn sha256_hex(bytes: &[u8]) -> String {
    digest_hex(&Sha256::digest(bytes))
}

fn sha256_reader(reader: &mut impl Read) -> std::io::Result<String> {
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; HASH_READ_BUFFER_BYTES];
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(digest_hex(&hasher.finalize()))
}

fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = fs::File::open(path)?;
    sha256_reader(&mut file)
}

#[tauri::command]
pub async fn fs_read_file(
    path: String,
    workspace: Option<WorkspaceEnv>,
    force: Option<bool>,
) -> Result<ReadResult, String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    read_file_sync(&resolve_path(&path, &workspace), force.unwrap_or(false))
}

fn read_file_sync(p: &Path, force: bool) -> Result<ReadResult, String> {
    with_write_fence(|| {
        let canonical = fs::canonicalize(p).map_err(|error| {
            log::debug!("fs_read_file canonicalize({}) failed: {error}", p.display());
            error.to_string()
        })?;
        with_resolved_paths_locked(&[&canonical], || {
            read_file_sync_under_fence(&canonical, force)
        })
    })
}

fn read_file_sync_under_fence(p: &Path, force: bool) -> Result<ReadResult, String> {
    let meta = std::fs::metadata(p).map_err(|e| {
        log::debug!("fs_read_file stat({}) failed: {e}", p.display());
        e.to_string()
    })?;

    let size = meta.len();
    let limit = if force {
        FORCE_MAX_READ_BYTES
    } else {
        MAX_READ_BYTES
    };
    if size > limit {
        return Ok(ReadResult::TooLarge { size, limit });
    }

    let bytes = std::fs::read(p).map_err(|e| {
        log::debug!("fs_read_file read({}) failed: {e}", p.display());
        e.to_string()
    })?;

    // Null-byte sniff on the first chunk. Not perfect (misses UTF-16 BOM
    // cases) but catches the common "this is a PNG" mistake cheaply.
    let sniff_len = bytes.len().min(BINARY_SNIFF_BYTES);
    if bytes[..sniff_len].contains(&0) {
        return Ok(ReadResult::Binary { size });
    }

    match String::from_utf8(bytes) {
        Ok(content) => Ok(ReadResult::Text {
            version: sha256_hex(content.as_bytes()),
            content,
            size,
            mtime: mtime_millis(&meta),
        }),
        Err(_) => Ok(ReadResult::Binary { size }),
    }
}

#[derive(Serialize, Clone)]
struct FileWrittenEvent {
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum WriteResult {
    Saved {
        mtime: u64,
        version: String,
    },
    VersionConflict {
        #[serde(rename = "currentVersion")]
        current_version: String,
    },
}

/// Atomic write via O_EXCL tempfile in the target's parent, then rename.
/// The random suffix is what blocks pre-staged symlink attacks.
fn write_atomic(target: &Path, content: &[u8]) -> std::io::Result<()> {
    let parent = target.parent().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "path has no parent")
    })?;
    let mut tmp = NamedTempFile::new_in(parent)?;
    tmp.as_file_mut().write_all(content)?;
    tmp.as_file_mut().sync_all()?;
    tmp.persist(target).map_err(|e| e.error)?;
    Ok(())
}

/// Writes under the shared rename fence, then the target's exact-path lock.
///
/// Editor writes require an existing target so a rename that wins the lock
/// makes an already-dispatched old-path write fail instead of recreating it.
/// Other callers retain the historical create-or-overwrite behavior.
#[cfg(test)]
pub(super) fn write_file_sync(
    target: &Path,
    content: &[u8],
    require_existing: bool,
) -> Result<u64, String> {
    match write_file_conditional_sync(target, content, require_existing, None)? {
        WriteResult::Saved { mtime, .. } => Ok(mtime),
        WriteResult::VersionConflict { .. } => {
            unreachable!("unconditional writes cannot conflict")
        }
    }
}

fn valid_version(version: &str) -> bool {
    version.len() == 64
        && version
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

fn normalized_write_target(target: &Path, must_exist: bool) -> Result<PathBuf, String> {
    match fs::canonicalize(target) {
        Ok(canonical) => Ok(canonical),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && must_exist => {
            Err(format!("not found: {}", target.display()))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let parent = target
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            let name = target
                .file_name()
                .ok_or_else(|| format!("path has no file name: {}", target.display()))?;
            let canonical_parent = fs::canonicalize(parent).map_err(|parent_error| {
                log::debug!(
                    "fs_write_file canonicalize parent({}) failed: {parent_error}",
                    parent.display()
                );
                parent_error.to_string()
            })?;
            Ok(canonical_parent.join(name))
        }
        Err(error) => Err(error.to_string()),
    }
}

fn write_file_conditional_sync(
    target: &Path,
    content: &[u8],
    require_existing: bool,
    expected_version: Option<&str>,
) -> Result<WriteResult, String> {
    if expected_version.is_some_and(|version| !valid_version(version)) {
        return Err("expectedVersion must be a lowercase SHA-256 digest".to_owned());
    }
    with_write_fence(|| {
        // Existing targets always canonicalize, including generic writes, so
        // lexical and symlink aliases share the same exact lock and referent.
        // Missing generic targets use canonical-parent + basename, preserving
        // create semantics while converging lexical parent aliases. The
        // process-local fence excludes app renames; external replacement after
        // normalization remains an unavoidable filesystem race.
        let locked_target =
            normalized_write_target(target, require_existing || expected_version.is_some())?;
        write_file_conditional_sync_under_fence(
            &locked_target,
            content,
            require_existing,
            expected_version,
        )
    })
}

/// Performs one write after the caller has acquired the shared rename fence.
#[cfg(test)]
pub(super) fn write_file_sync_under_fence(
    target: &Path,
    content: &[u8],
    require_existing: bool,
) -> Result<u64, String> {
    match write_file_conditional_sync_under_fence(target, content, require_existing, None)? {
        WriteResult::Saved { mtime, .. } => Ok(mtime),
        WriteResult::VersionConflict { .. } => {
            unreachable!("unconditional writes cannot conflict")
        }
    }
}

fn write_file_conditional_sync_under_fence(
    target: &Path,
    content: &[u8],
    require_existing: bool,
    expected_version: Option<&str>,
) -> Result<WriteResult, String> {
    with_resolved_paths_locked(&[target], || {
        if require_existing {
            match fs::symlink_metadata(target) {
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Err(format!("not found: {}", target.display()));
                }
                Err(error) => return Err(error.to_string()),
            }
        }

        let next_version = sha256_hex(content);
        if let Some(expected_version) = expected_version {
            let current_version = sha256_file(target).map_err(|error| {
                log::warn!("fs_write_file hash({}) failed: {error}", target.display());
                error.to_string()
            })?;
            if current_version != expected_version {
                if current_version == next_version {
                    let mtime = fs::metadata(target)
                        .map(|metadata| mtime_millis(&metadata))
                        .unwrap_or(0);
                    return Ok(WriteResult::Saved {
                        mtime,
                        version: current_version,
                    });
                }
                return Ok(WriteResult::VersionConflict { current_version });
            }
        }

        // These locks coordinate only app-owned operations. An external process
        // can still change the path after the hash comparison and before the
        // atomic persist; portable atomic replace is not a cross-process CAS.
        let original_permissions = fs::metadata(target).ok().map(|m| m.permissions());
        write_atomic(target, content).map_err(|error| {
            log::warn!("fs_write_file({}) failed: {error}", target.display());
            error.to_string()
        })?;

        if let Some(perms) = original_permissions {
            let _ = fs::set_permissions(target, perms);
        }
        Ok(WriteResult::Saved {
            mtime: fs::metadata(target).map(|m| mtime_millis(&m)).unwrap_or(0),
            version: next_version,
        })
    })
}

/// Returns the exact content version (plus mtime metadata) so editor saves can
/// carry forward CAS authority without a follow-up read.
#[tauri::command]
pub async fn fs_write_file(
    path: String,
    content: String,
    workspace: Option<WorkspaceEnv>,
    source: Option<String>,
    require_existing: Option<bool>,
    expected_version: Option<String>,
    app: tauri::AppHandle,
) -> Result<WriteResult, String> {
    write_file_announced(
        &app,
        path,
        content,
        workspace,
        source,
        require_existing,
        expected_version,
    )
}

/// The command's body over any runtime, so a paired phone's save announces
/// `fs:file-written` exactly as a desktop save does.
pub(crate) fn write_file_announced<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    path: String,
    content: String,
    workspace: Option<WorkspaceEnv>,
    source: Option<String>,
    require_existing: Option<bool>,
    expected_version: Option<String>,
) -> Result<WriteResult, String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    let target = resolve_path(&path, &workspace);
    let result = write_file_conditional_sync(
        &target,
        content.as_bytes(),
        require_existing.unwrap_or(false),
        expected_version.as_deref(),
    )?;
    if matches!(result, WriteResult::Saved { .. }) {
        let _ = app.emit(
            "fs:file-written",
            FileWrittenEvent {
                path: path.clone(),
                source,
            },
        );
    }

    Ok(result)
}

#[tauri::command]
pub async fn fs_canonicalize(
    path: String,
    workspace: Option<WorkspaceEnv>,
) -> Result<String, String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    let p = resolve_path(&path, &workspace);
    let canon = std::fs::canonicalize(&p).map_err(|e| e.to_string())?;
    Ok(super::to_canon(&canon))
}

#[tauri::command]
pub async fn fs_stat(path: String, workspace: Option<WorkspaceEnv>) -> Result<FileStat, String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    let p = resolve_path(&path, &workspace);
    let meta = std::fs::metadata(&p).map_err(|e| e.to_string())?;
    // fs::metadata follows symlinks, so the link check needs symlink_metadata.
    let kind = if std::fs::symlink_metadata(&p)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        StatKind::Symlink
    } else if meta.is_dir() {
        StatKind::Dir
    } else {
        StatKind::File
    };
    Ok(FileStat {
        size: meta.len(),
        mtime: mtime_millis(&meta),
        kind,
        is_dir: meta.is_dir(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use std::sync::{mpsc, Arc, Barrier};
    use std::time::Duration;

    struct RepeatedByteReader {
        remaining: usize,
        byte: u8,
        max_buffer_len: usize,
        reads: usize,
    }

    impl Read for RepeatedByteReader {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.max_buffer_len = self.max_buffer_len.max(buffer.len());
            self.reads += 1;
            let read = self.remaining.min(buffer.len());
            buffer[..read].fill(self.byte);
            self.remaining -= read;
            Ok(read)
        }
    }

    struct FailingReader {
        returned_chunk: bool,
    }

    impl Read for FailingReader {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            if self.returned_chunk {
                return Err(io::Error::other("synthetic failure"));
            }
            self.returned_chunk = true;
            buffer[..4].copy_from_slice(b"data");
            Ok(4)
        }
    }

    #[test]
    fn streaming_hash_uses_a_fixed_buffer_without_allocating_the_input() {
        const LOGICAL_BYTES: usize = 16 * 1024 * 1024 + 17;
        const BYTE: u8 = b'x';

        let mut expected_hasher = Sha256::new();
        let expected_chunk = [BYTE; 8 * 1024];
        let mut expected_remaining = LOGICAL_BYTES;
        while expected_remaining > 0 {
            let chunk_len = expected_remaining.min(expected_chunk.len());
            expected_hasher.update(&expected_chunk[..chunk_len]);
            expected_remaining -= chunk_len;
        }
        let expected = digest_hex(&expected_hasher.finalize());

        let mut reader = RepeatedByteReader {
            remaining: LOGICAL_BYTES,
            byte: BYTE,
            max_buffer_len: 0,
            reads: 0,
        };
        let actual = sha256_reader(&mut reader).expect("streaming hash");

        assert_eq!(actual, expected);
        assert_eq!(reader.max_buffer_len, HASH_READ_BUFFER_BYTES);
        assert!(reader.reads > 2);
    }

    #[test]
    fn streaming_hash_propagates_reader_errors() {
        let error = sha256_reader(&mut FailingReader {
            returned_chunk: false,
        })
        .unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::Other);
        assert_eq!(error.to_string(), "synthetic failure");
    }

    #[test]
    fn read_file_classifies_utf8_as_text() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.txt");
        std::fs::write(&f, b"hello world").unwrap();
        match read_file_sync(&f, false).unwrap() {
            ReadResult::Text {
                content,
                size,
                mtime,
                version,
            } => {
                assert_eq!(content, "hello world");
                assert_eq!(size, 11);
                assert!(mtime > 0);
                assert_eq!(
                    version,
                    "b94d27b9934d3e08a52e52d7da7dabfac484efe37a5380ee9088f7ace2efcde9"
                );
            }
            _ => panic!("expected text"),
        }
    }

    #[test]
    fn read_file_detects_binary_via_null_byte() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.bin");
        std::fs::write(&f, b"PNG\0\x89image").unwrap();
        assert!(matches!(
            read_file_sync(&f, false).unwrap(),
            ReadResult::Binary { .. }
        ));
    }

    #[test]
    fn read_file_detects_binary_via_invalid_utf8() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.bin");
        // Invalid UTF-8 with no null byte: must still classify as binary.
        std::fs::write(&f, [0xff, 0xfe, 0xfd, 0xfc]).unwrap();
        assert!(matches!(
            read_file_sync(&f, false).unwrap(),
            ReadResult::Binary { .. }
        ));
    }

    #[test]
    fn force_lifts_the_default_size_limit() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("big.txt");
        std::fs::write(&f, vec![b'a'; (MAX_READ_BYTES + 1) as usize]).unwrap();
        assert!(matches!(
            read_file_sync(&f, false).unwrap(),
            ReadResult::TooLarge { .. }
        ));
        assert!(matches!(
            read_file_sync(&f, true).unwrap(),
            ReadResult::Text { .. }
        ));
    }

    #[test]
    fn overwrites_existing_target() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("note.txt");
        std::fs::write(&target, b"old").unwrap();
        write_atomic(&target, b"new").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
    }

    #[test]
    fn generic_write_can_create_but_editor_write_requires_existing_target() {
        let dir = tempfile::tempdir().unwrap();
        let generic = dir.path().join("generic.txt");
        write_file_sync(&generic, b"created", false).expect("generic create");
        assert_eq!(std::fs::read(&generic).unwrap(), b"created");

        let editor = dir.path().join("renamed-away.txt");
        let error = write_file_sync(&editor, b"must not recreate", true).unwrap_err();
        assert!(error.contains("not found"), "got: {error}");
        assert!(!editor.exists());
    }

    #[test]
    fn generic_alias_write_waits_for_the_same_lock_as_a_cas_write() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("note.txt");
        let alias_parent = dir.path().join("alias-parent");
        std::fs::create_dir(&alias_parent).unwrap();
        std::fs::write(&target, b"old").unwrap();
        let generic_alias = alias_parent.join("../note.txt");
        let canonical = std::fs::canonicalize(&target).unwrap();

        let entered = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        let cas = {
            let canonical = canonical.clone();
            let entered = Arc::clone(&entered);
            let release = Arc::clone(&release);
            std::thread::spawn(move || {
                with_write_fence(|| {
                    with_resolved_paths_locked(&[&canonical], || {
                        assert_eq!(
                            sha256_hex(&std::fs::read(&canonical).unwrap()),
                            sha256_hex(b"old")
                        );
                        entered.wait();
                        release.wait();
                        write_atomic(&canonical, b"cas").unwrap();
                    });
                });
            })
        };
        entered.wait();

        let (done_tx, done_rx) = mpsc::channel();
        let generic = std::thread::spawn(move || {
            done_tx
                .send(write_file_sync(&generic_alias, b"generic", false))
                .unwrap();
        });
        assert!(
            done_rx.recv_timeout(Duration::from_millis(50)).is_err(),
            "generic alias write crossed the canonical CAS path lock"
        );
        release.wait();
        cas.join().unwrap();
        done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("generic alias write deadlocked")
            .expect("generic alias write");
        generic.join().unwrap();

        assert_eq!(std::fs::read(&target).unwrap(), b"generic");
    }

    #[test]
    fn conditional_write_accepts_the_matching_version_and_returns_the_new_hash() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("note.txt");
        std::fs::write(&target, b"old").unwrap();
        let expected = sha256_hex(b"old");

        let result = write_file_conditional_sync(&target, b"new", true, Some(&expected)).unwrap();

        assert_eq!(
            result,
            WriteResult::Saved {
                mtime: std::fs::metadata(&target)
                    .map(|metadata| mtime_millis(&metadata))
                    .unwrap_or(0),
                version: sha256_hex(b"new"),
            }
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
    }

    #[test]
    fn conditional_write_reports_a_stale_version_without_changing_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("note.txt");
        std::fs::write(&target, b"external").unwrap();

        let result =
            write_file_conditional_sync(&target, b"editor", true, Some(&sha256_hex(b"old")))
                .unwrap();

        assert_eq!(
            result,
            WriteResult::VersionConflict {
                current_version: sha256_hex(b"external"),
            }
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"external");
    }

    #[test]
    fn conditional_write_rejects_a_malformed_version_before_touching_disk() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("note.txt");
        std::fs::write(&target, b"keep").unwrap();

        let error = write_file_conditional_sync(&target, b"replace", true, Some("NOT-A-DIGEST"))
            .unwrap_err();

        assert!(error.contains("lowercase SHA-256"), "got: {error}");
        assert_eq!(std::fs::read(&target).unwrap(), b"keep");
    }

    #[test]
    fn repeated_conditional_write_of_the_requested_bytes_is_a_saved_noop() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("note.txt");
        std::fs::write(&target, b"already persisted").unwrap();
        let current_version = sha256_hex(b"already persisted");

        let result = write_file_conditional_sync(
            &target,
            b"already persisted",
            true,
            Some(&sha256_hex(b"stale baseline")),
        )
        .unwrap();

        assert!(matches!(
            result,
            WriteResult::Saved { version, .. } if version == current_version
        ));
        assert_eq!(std::fs::read(&target).unwrap(), b"already persisted");
    }

    #[test]
    fn editor_lexical_aliases_converge_and_complete() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("note.txt");
        let alias_parent = dir.path().join("alias-parent");
        std::fs::create_dir(&alias_parent).unwrap();
        std::fs::write(&target, b"old").unwrap();
        let aliases = [
            dir.path().join("./note.txt"),
            alias_parent.join("../note.txt"),
        ];
        assert_eq!(
            std::fs::canonicalize(&aliases[0]).unwrap(),
            std::fs::canonicalize(&aliases[1]).unwrap()
        );

        let start = Arc::new(Barrier::new(3));
        let handles: Vec<_> = aliases
            .into_iter()
            .enumerate()
            .map(|(index, alias)| {
                let start = Arc::clone(&start);
                std::thread::spawn(move || {
                    start.wait();
                    let content: &[u8] = if index == 0 { b"first" } else { b"second" };
                    write_file_sync(&alias, content, true)
                })
            })
            .collect();
        start.wait();
        for handle in handles {
            handle.join().unwrap().expect("aliased editor write");
        }
        let final_content = std::fs::read(&target).unwrap();
        assert!(final_content == b"first" || final_content == b"second");
    }

    #[cfg(unix)]
    #[test]
    fn editor_write_updates_symlink_referent_and_preserves_link() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let referent = dir.path().join("referent.txt");
        let link = dir.path().join("note.txt");
        std::fs::write(&referent, b"old").unwrap();
        symlink(&referent, &link).unwrap();

        write_file_sync(&link, b"new", true).expect("editor symlink write");

        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(std::fs::read(&referent).unwrap(), b"new");
        assert_eq!(std::fs::read(&link).unwrap(), b"new");
    }

    #[test]
    fn unrelated_writes_share_the_rename_fence() {
        let entered = Arc::new(Barrier::new(3));
        let release = Arc::new(Barrier::new(3));
        let handles: Vec<_> = (0..2)
            .map(|_| {
                let entered = Arc::clone(&entered);
                let release = Arc::clone(&release);
                std::thread::spawn(move || {
                    with_write_fence(|| {
                        entered.wait();
                        release.wait();
                    });
                })
            })
            .collect();

        entered.wait();
        release.wait();
        for handle in handles {
            handle.join().unwrap();
        }
    }

    #[test]
    fn reversed_dual_path_requests_complete_without_deadlock() {
        let dir = tempfile::tempdir().unwrap();
        let a = Arc::new(dir.path().join("a"));
        let b = Arc::new(dir.path().join("b"));
        let start = Arc::new(Barrier::new(3));
        let (done_tx, done_rx) = mpsc::channel();

        let handles: Vec<_> = [false, true]
            .into_iter()
            .map(|reverse| {
                let a = Arc::clone(&a);
                let b = Arc::clone(&b);
                let start = Arc::clone(&start);
                let done_tx = done_tx.clone();
                std::thread::spawn(move || {
                    start.wait();
                    let paths = if reverse {
                        [b.as_path(), a.as_path()]
                    } else {
                        [a.as_path(), b.as_path()]
                    };
                    with_resolved_paths_locked(&paths, || {
                        std::thread::yield_now();
                    });
                    done_tx.send(()).unwrap();
                })
            })
            .collect();

        start.wait();
        done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("first reversed request deadlocked");
        done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("second reversed request deadlocked");
        for handle in handles {
            handle.join().unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn does_not_follow_legacy_staging_symlink() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("outside.txt");
        std::fs::write(&outside, b"untouched").unwrap();

        let target = dir.path().join("note.txt");
        // Pre-stage a symlink at a predictable staging path.
        let legacy = dir.path().join(".note.txt.hylla.tmp");
        symlink(&outside, &legacy).unwrap();

        write_atomic(&target, b"payload").unwrap();

        assert_eq!(std::fs::read(&target).unwrap(), b"payload");
        // The pre-staged symlink target must not have been written through.
        assert_eq!(std::fs::read(&outside).unwrap(), b"untouched");
    }
}
