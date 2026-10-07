use std::collections::HashSet;

use crate::modules::fs::file::{with_rename_fence, with_resolved_paths_locked};
use crate::modules::workspace::{resolve_path, WorkspaceEnv};

/// Creates a new empty file. Fails if the file already exists.
#[tauri::command]
pub fn fs_create_file(path: String, workspace: Option<WorkspaceEnv>) -> Result<(), String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    let p = resolve_path(&path, &workspace);
    with_rename_fence(|| {
        with_resolved_paths_locked(&[&p], || {
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&p)
            {
                Ok(_) => Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    Err(format!("already exists: {}", p.display()))
                }
                Err(error) => {
                    log::debug!("fs_create_file({}) failed: {error}", p.display());
                    Err(error.to_string())
                }
            }
        })
    })
}

/// Creates a new directory. Fails if the directory already exists.
/// Parents are created as needed — matches the common "new folder" UX
/// where typing "a/b/c" creates the full chain.
#[tauri::command]
pub fn fs_create_dir(path: String, workspace: Option<WorkspaceEnv>) -> Result<(), String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    let p = resolve_path(&path, &workspace);
    with_rename_fence(|| {
        with_resolved_paths_locked(&[&p], || {
            if std::fs::symlink_metadata(&p).is_ok() {
                return Err(format!("already exists: {}", p.display()));
            }
            std::fs::create_dir_all(&p).map_err(|e| {
                log::debug!("fs_create_dir({}) failed: {e}", p.display());
                e.to_string()
            })
        })
    })
}

#[cfg(unix)]
fn c_path(path: &std::path::Path) -> std::io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;

    std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "filesystem path contains a null byte",
        )
    })
}

/// Atomically renames without replacing any destination directory entry.
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn rename_noreplace(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    let from = c_path(from)?;
    let to = c_path(to)?;
    // SAFETY: both C strings are live and null-terminated for the syscall.
    let result = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
    if result == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// Atomically renames without replacing any destination directory entry.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn rename_noreplace(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    let from = c_path(from)?;
    let to = c_path(to)?;
    // SAFETY: both C strings are live and null-terminated for the syscall.
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// Atomically renames without replacing any destination directory entry.
#[cfg(any(windows, test))]
const WINDOWS_MOVE_FLAGS: u32 = 0;

/// Atomically renames without replacing or cross-volume copy fallback.
#[cfg(windows)]
fn rename_noreplace(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }

    let from: Vec<u16> = from.as_os_str().encode_wide().chain(Some(0)).collect();
    let to: Vec<u16> = to.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: both UTF-16 buffers remain live and null-terminated for the call.
    // Zero flags omit both REPLACE_EXISTING and COPY_ALLOWED: the operation
    // refuses an existing target and fails loud instead of copying across volumes.
    let result = unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), WINDOWS_MOVE_FLAGS) };
    if result != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// Fails closed where the platform lacks an atomic no-replace rename primitive.
#[cfg(not(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "linux",
    target_os = "android",
    windows
)))]
fn rename_noreplace(_from: &std::path::Path, _to: &std::path::Path) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "atomic no-replace rename is unsupported on this platform",
    ))
}

/// Renames resolved paths after the caller acquires the exclusive rename fence.
fn rename_under_fence(from: &std::path::Path, to: &std::path::Path) -> Result<(), String> {
    with_resolved_paths_locked(&[from, to], || {
        match std::fs::symlink_metadata(from) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(format!("not found: {}", from.display()));
            }
            Err(error) => return Err(error.to_string()),
        }
        match std::fs::symlink_metadata(to) {
            Ok(_) => return Err(format!("already exists: {}", to.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }

        match rename_noreplace(from, to) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                Err(format!("already exists: {}", to.display()))
            }
            Err(error) => Err(error.to_string()),
        }
    })
}

/// Renames (or moves) a path atomically without replacing a target entry.
///
/// Every call is logged with both paths, whichever window or phone asked: a
/// folder that moves is otherwise found only by its absence, and the log is
/// where the person looks for what moved it. Paths only, never contents.
#[tauri::command]
pub fn fs_rename(from: String, to: String, workspace: Option<WorkspaceEnv>) -> Result<(), String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    let from_p = resolve_path(&from, &workspace);
    let to_p = resolve_path(&to, &workspace);
    let result = with_rename_fence(|| rename_under_fence(&from_p, &to_p));
    match &result {
        Ok(()) => log::info!(
            "fs_rename: moved {} to {}",
            from_p.display(),
            to_p.display()
        ),
        Err(error) => log::warn!(
            "fs_rename: did not move {} to {}: {error}",
            from_p.display(),
            to_p.display()
        ),
    }
    result
}

/// Deletes a file or directory (recursively for dirs). Callers are
/// responsible for confirming destructive operations with the user.
#[tauri::command]
pub fn fs_delete(path: String, workspace: Option<WorkspaceEnv>) -> Result<(), String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    let p = resolve_path(&path, &workspace);
    with_rename_fence(|| {
        with_resolved_paths_locked(&[&p], || {
            let meta = std::fs::symlink_metadata(&p).map_err(|e| {
                log::debug!("fs_delete stat({}) failed: {e}", p.display());
                e.to_string()
            })?;

            let result = if meta.is_dir() {
                std::fs::remove_dir_all(&p)
            } else {
                std::fs::remove_file(&p)
            };

            result.map_err(|e| {
                log::warn!("fs_delete({}) failed: {e}", p.display());
                e.to_string()
            })
        })
    })
}

fn copy_recursive(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    let metadata = std::fs::symlink_metadata(src)?;
    if metadata.file_type().is_symlink() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("copying symbolic links is unsupported: {}", src.display()),
        ));
    }
    if metadata.is_dir() {
        std::fs::create_dir(dst)?;
        for entry in std::fs::read_dir(src)? {
            let entry = entry?;
            copy_recursive(&entry.path(), &dst.join(entry.file_name()))?;
        }
        Ok(())
    } else if metadata.is_file() {
        std::fs::copy(src, dst).map(|_| ())
    } else {
        Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("copying special files is unsupported: {}", src.display()),
        ))
    }
}

fn stage_copy(
    src: &std::path::Path,
    target: &std::path::Path,
) -> std::io::Result<(tempfile::TempDir, std::path::PathBuf)> {
    let parent = target.parent().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "copy target has no parent",
        )
    })?;
    let staging = tempfile::Builder::new()
        .prefix(".hylla-copy-")
        .tempdir_in(parent)?;
    let payload = staging.path().join("payload");
    copy_recursive(src, &payload)?;
    Ok((staging, payload))
}

fn publish_staged_copy(staged: &std::path::Path, target: &std::path::Path) -> std::io::Result<()> {
    rename_noreplace(staged, target)
}

/// Copies external files/dirs into a destination directory, recursively for
/// dirs. Sources are absolute OS paths (from a drag-drop); only the destination
/// is workspace-resolved. Refuses to overwrite existing entries.
#[tauri::command]
pub fn fs_copy(
    sources: Vec<String>,
    dest_dir: String,
    workspace: Option<WorkspaceEnv>,
) -> Result<(), String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    let dest = resolve_path(&dest_dir, &workspace);
    with_rename_fence(|| {
        let canonical_dest = std::fs::canonicalize(&dest).map_err(|error| {
            log::debug!(
                "fs_copy canonicalize destination({}) failed: {error}",
                dest.display()
            );
            error.to_string()
        })?;
        if !std::fs::metadata(&canonical_dest)
            .map_err(|error| error.to_string())?
            .is_dir()
        {
            return Err(format!(
                "copy destination is not a directory: {}",
                canonical_dest.display()
            ));
        }

        let mut seen_targets = HashSet::new();
        let mut copies = Vec::with_capacity(sources.len());
        for source in &sources {
            let source_path = std::path::PathBuf::from(source);
            let source_metadata =
                std::fs::symlink_metadata(&source_path).map_err(|error| error.to_string())?;
            if source_metadata.file_type().is_symlink() {
                return Err(format!(
                    "copying symbolic links is unsupported: {}",
                    source_path.display()
                ));
            }
            let canonical_source =
                std::fs::canonicalize(&source_path).map_err(|error| error.to_string())?;
            let name = canonical_source
                .file_name()
                .ok_or_else(|| format!("invalid source: {source}"))?;
            let target = canonical_dest.join(name);

            if target == canonical_source
                || (source_metadata.is_dir() && target.starts_with(&canonical_source))
            {
                return Err(format!(
                    "cannot copy {} into itself or a descendant: {}",
                    canonical_source.display(),
                    target.display()
                ));
            }
            if !seen_targets.insert(target.clone()) {
                return Err(format!("duplicate destination: {}", target.display()));
            }
            copies.push((canonical_source, target));
        }

        let targets: Vec<_> = copies.iter().map(|(_, target)| target.as_path()).collect();
        with_resolved_paths_locked(&targets, || {
            for (_, target) in &copies {
                match std::fs::symlink_metadata(target) {
                    Ok(_) => return Err(format!("already exists: {}", target.display())),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error.to_string()),
                }
            }
            for (src, target) in &copies {
                // Build the complete top-level entry beside its destination,
                // then atomically publish without replacing anything an
                // external process created after the preflight.
                let (_staging, payload) = stage_copy(src, target).map_err(|error| {
                    log::warn!(
                        "fs_copy stage({} -> {}) failed: {error}",
                        src.display(),
                        target.display()
                    );
                    error.to_string()
                })?;
                publish_staged_copy(&payload, target).map_err(|error| {
                    if error.kind() == std::io::ErrorKind::AlreadyExists {
                        format!("already exists: {}", target.display())
                    } else {
                        log::warn!(
                            "fs_copy publish({} -> {}) failed: {error}",
                            src.display(),
                            target.display()
                        );
                        error.to_string()
                    }
                })?;
            }
            Ok(())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::fs::file::{
        with_write_fence, write_file_sync, write_file_sync_under_fence,
    };
    use std::io::Write;
    use std::sync::{mpsc, Arc, Barrier};
    use std::time::Duration;

    fn s(p: std::path::PathBuf) -> String {
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn create_file_makes_empty_and_refuses_to_clobber() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("new.txt");
        fs_create_file(s(f.clone()), None).expect("create");
        assert!(f.exists());
        assert_eq!(std::fs::read(&f).unwrap(), b"");

        // A second create must error, not truncate existing content.
        std::fs::write(&f, b"data").unwrap();
        let err = fs_create_file(s(f.clone()), None).unwrap_err();
        assert!(err.contains("already exists"), "got: {err}");
        assert_eq!(std::fs::read(&f).unwrap(), b"data");
    }

    #[test]
    fn concurrent_create_file_is_atomic_create_only() {
        let dir = tempfile::tempdir().unwrap();
        let file = Arc::new(dir.path().join("new.txt"));
        let start = Arc::new(Barrier::new(3));
        let handles: Vec<_> = (0..2)
            .map(|_| {
                let file = Arc::clone(&file);
                let start = Arc::clone(&start);
                std::thread::spawn(move || {
                    start.wait();
                    fs_create_file(s(file.as_ref().clone()), None)
                })
            })
            .collect();

        start.wait();
        let results: Vec<_> = handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .collect();
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert_eq!(
            results
                .iter()
                .filter(|result| result
                    .as_ref()
                    .is_err_and(|error| error.contains("already exists")))
                .count(),
            1
        );
        assert_eq!(std::fs::read(file.as_ref()).unwrap(), b"");
    }

    #[test]
    fn create_dir_builds_nested_chain_and_refuses_existing() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("a/b/c");
        fs_create_dir(s(nested.clone()), None).expect("create dir");
        assert!(nested.is_dir());
        let err = fs_create_dir(s(nested), None).unwrap_err();
        assert!(err.contains("already exists"), "got: {err}");
    }

    #[test]
    fn every_app_namespace_mutation_waits_for_an_active_read_write_fence() {
        for operation in 0..4 {
            let dir = tempfile::tempdir().unwrap();
            let target = dir.path().join("target");
            let source = dir.path().join("source");
            let copy_dest = dir.path().join("dest");
            if matches!(operation, 2) {
                std::fs::write(&target, b"delete me").unwrap();
            }
            if matches!(operation, 3) {
                std::fs::write(&source, b"copy me").unwrap();
                std::fs::create_dir(&copy_dest).unwrap();
            }

            let entered = Arc::new(Barrier::new(2));
            let release = Arc::new(Barrier::new(2));
            let holder = {
                let entered = Arc::clone(&entered);
                let release = Arc::clone(&release);
                std::thread::spawn(move || {
                    with_write_fence(|| {
                        entered.wait();
                        release.wait();
                    });
                })
            };
            entered.wait();

            let (done_tx, done_rx) = mpsc::channel();
            let mutation = {
                let target = target.clone();
                let source = source.clone();
                let dest = copy_dest.clone();
                std::thread::spawn(move || {
                    let result = match operation {
                        0 => fs_create_file(s(target), None),
                        1 => fs_create_dir(s(target), None),
                        2 => fs_delete(s(target), None),
                        3 => fs_copy(vec![s(source)], s(dest), None),
                        _ => unreachable!(),
                    };
                    done_tx.send(result).unwrap();
                })
            };
            assert!(
                done_rx.recv_timeout(Duration::from_millis(50)).is_err(),
                "namespace operation {operation} crossed an active shared fence"
            );
            release.wait();
            holder.join().unwrap();
            done_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("namespace mutation deadlocked")
                .expect("namespace mutation");
            mutation.join().unwrap();
        }
    }

    #[test]
    fn rename_moves_and_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("a.txt");
        let to = dir.path().join("b.txt");
        std::fs::write(&from, b"payload").unwrap();

        fs_rename(s(from.clone()), s(to.clone()), None).expect("rename");
        assert!(!from.exists());
        assert_eq!(std::fs::read(&to).unwrap(), b"payload");

        // Missing source is reported, not silently ignored.
        let err = fs_rename(s(from), s(dir.path().join("c.txt")), None).unwrap_err();
        assert!(err.contains("not found"), "got: {err}");

        // Refusing to overwrite an existing target is the data-loss guard.
        let occupied = dir.path().join("keep.txt");
        std::fs::write(&occupied, b"keep").unwrap();
        let err = fs_rename(s(to.clone()), s(occupied.clone()), None).unwrap_err();
        assert!(err.contains("already exists"), "got: {err}");
        assert_eq!(std::fs::read(&occupied).unwrap(), b"keep");
        assert!(to.exists());
    }

    /// A move is found in the log by both its paths, and a refused one too;
    /// the file's bytes never reach the log.
    #[test]
    fn every_rename_is_logged_with_both_paths_and_no_contents() {
        crate::modules::remote::log_capture::install();
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("lanes");
        let into = dir.path().join("info");
        std::fs::create_dir(&from).unwrap();
        std::fs::create_dir(&into).unwrap();
        std::fs::write(from.join("secret.txt"), b"never-logged-bytes").unwrap();
        let to = into.join("lanes");
        // Lines from the set-up above are not this test's to read.
        crate::modules::remote::log_capture::take();

        fs_rename(s(from.clone()), s(to.clone()), None).expect("move");
        let moved = crate::modules::remote::log_capture::take();
        assert_eq!(
            moved,
            vec![format!(
                "INFO hylla_app_lib::modules::fs::mutate: fs_rename: moved {} to {}",
                from.display(),
                to.display()
            )],
        );

        fs_rename(s(from.clone()), s(to.clone()), None).expect_err("source gone");
        let refused = crate::modules::remote::log_capture::take();
        assert_eq!(refused.len(), 1, "{refused:?}");
        assert!(
            refused[0].starts_with(&format!(
                "WARN hylla_app_lib::modules::fs::mutate: fs_rename: did not move {} to {}: ",
                from.display(),
                to.display()
            )),
            "{refused:?}"
        );
        assert!(
            !moved
                .iter()
                .chain(&refused)
                .any(|l| l.contains("never-logged-bytes")),
            "a file's bytes reached the log"
        );
    }

    #[test]
    fn windows_move_flags_forbid_replace_and_cross_volume_copy() {
        const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
        const MOVEFILE_COPY_ALLOWED: u32 = 0x2;
        assert_eq!(
            WINDOWS_MOVE_FLAGS & (MOVEFILE_REPLACE_EXISTING | MOVEFILE_COPY_ALLOWED),
            0
        );
    }

    #[test]
    fn editor_write_then_rename_moves_the_committed_content() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("before.txt");
        let to = dir.path().join("after.txt");
        std::fs::write(&from, b"old").unwrap();

        write_file_sync(&from, b"dirty buffer", true).expect("editor write");
        fs_rename(s(from.clone()), s(to.clone()), None).expect("rename");

        assert!(!from.exists());
        assert_eq!(std::fs::read(&to).unwrap(), b"dirty buffer");
    }

    #[test]
    fn rename_then_dispatched_editor_write_cannot_recreate_old_path() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("before.txt");
        let to = dir.path().join("after.txt");
        std::fs::write(&from, b"original").unwrap();

        fs_rename(s(from.clone()), s(to.clone()), None).expect("rename");
        let error = write_file_sync(&from, b"stale write", true).unwrap_err();

        assert!(error.contains("not found"), "got: {error}");
        assert!(!from.exists(), "stale editor write recreated old path");
        assert_eq!(std::fs::read(&to).unwrap(), b"original");
    }

    #[test]
    fn concurrent_lexical_alias_write_first_then_rename_moves_committed_content() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("before.txt");
        let to = dir.path().join("after.txt");
        std::fs::create_dir(dir.path().join("alias-parent")).unwrap();
        let write_alias = dir.path().join("alias-parent/../before.txt");
        std::fs::write(&from, b"old").unwrap();

        let entered = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        let writer = {
            let write_alias = write_alias.clone();
            let entered = Arc::clone(&entered);
            let release = Arc::clone(&release);
            std::thread::spawn(move || {
                with_write_fence(|| {
                    entered.wait();
                    release.wait();
                    write_file_sync_under_fence(&write_alias, b"dirty buffer", true)
                })
            })
        };
        entered.wait();

        let (rename_tx, rename_rx) = mpsc::channel();
        let renamer = {
            let from = from.clone();
            let to = to.clone();
            std::thread::spawn(move || {
                let result = fs_rename(s(from), s(to), None);
                rename_tx.send(result).unwrap();
            })
        };
        assert!(
            rename_rx.recv_timeout(Duration::from_millis(50)).is_err(),
            "rename crossed an active write fence"
        );
        release.wait();
        writer.join().unwrap().expect("writer");
        rename_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("rename deadlocked")
            .expect("rename");
        renamer.join().unwrap();

        assert!(!from.exists());
        assert_eq!(std::fs::read(&to).unwrap(), b"dirty buffer");
    }

    #[test]
    fn concurrent_rename_first_then_editor_write_cannot_recreate_old_path() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("before.txt");
        let to = dir.path().join("after.txt");
        std::fs::write(&from, b"original").unwrap();

        let entered = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        let renamer = {
            let from = from.clone();
            let to = to.clone();
            let entered = Arc::clone(&entered);
            let release = Arc::clone(&release);
            std::thread::spawn(move || {
                with_rename_fence(|| {
                    entered.wait();
                    release.wait();
                    rename_under_fence(&from, &to)
                })
            })
        };
        entered.wait();

        let (write_tx, write_rx) = mpsc::channel();
        let writer = {
            let from = from.clone();
            std::thread::spawn(move || {
                write_tx
                    .send(write_file_sync(&from, b"stale write", true))
                    .unwrap();
            })
        };
        assert!(
            write_rx.recv_timeout(Duration::from_millis(50)).is_err(),
            "write crossed an active rename fence"
        );
        release.wait();
        renamer.join().unwrap().expect("rename");
        let error = write_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("writer deadlocked")
            .unwrap_err();
        writer.join().unwrap();

        assert!(error.contains("not found"), "got: {error}");
        assert!(!from.exists());
        assert_eq!(std::fs::read(&to).unwrap(), b"original");
    }

    #[test]
    fn parent_directory_rename_waits_for_descendant_write() {
        let dir = tempfile::tempdir().unwrap();
        let from_dir = dir.path().join("before");
        let to_dir = dir.path().join("after");
        std::fs::create_dir(&from_dir).unwrap();
        let child = from_dir.join("note.txt");
        std::fs::write(&child, b"old").unwrap();

        let entered = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        let writer = {
            let child = child.clone();
            let entered = Arc::clone(&entered);
            let release = Arc::clone(&release);
            std::thread::spawn(move || {
                with_write_fence(|| {
                    entered.wait();
                    release.wait();
                    write_file_sync_under_fence(&child, b"new", true)
                })
            })
        };
        entered.wait();

        let (rename_tx, rename_rx) = mpsc::channel();
        let renamer = {
            let from_dir = from_dir.clone();
            let to_dir = to_dir.clone();
            std::thread::spawn(move || {
                rename_tx
                    .send(fs_rename(s(from_dir), s(to_dir), None))
                    .unwrap();
            })
        };
        assert!(
            rename_rx.recv_timeout(Duration::from_millis(50)).is_err(),
            "parent rename crossed descendant write fence"
        );
        release.wait();
        writer.join().unwrap().expect("writer");
        rename_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("parent rename deadlocked")
            .expect("parent rename");
        renamer.join().unwrap();

        assert_eq!(std::fs::read(to_dir.join("note.txt")).unwrap(), b"new");
        let entries: Vec<_> = std::fs::read_dir(&to_dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries, [std::ffi::OsString::from("note.txt")]);
    }

    #[test]
    fn reversed_dual_rename_locks_complete_without_deadlock() {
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
                    with_rename_fence(|| {
                        let paths = if reverse {
                            [b.as_path(), a.as_path()]
                        } else {
                            [a.as_path(), b.as_path()]
                        };
                        with_resolved_paths_locked(&paths, std::thread::yield_now);
                    });
                    done_tx.send(()).unwrap();
                })
            })
            .collect();

        start.wait();
        for _ in 0..2 {
            done_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("reversed rename lock request deadlocked");
        }
        for handle in handles {
            handle.join().unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn rename_moves_dangling_source_symlink_and_refuses_dangling_target() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let source_link = dir.path().join("source-link");
        let moved_link = dir.path().join("moved-link");
        symlink(dir.path().join("missing-source-target"), &source_link).unwrap();
        fs_rename(s(source_link.clone()), s(moved_link.clone()), None)
            .expect("rename dangling source link");
        assert!(std::fs::symlink_metadata(&source_link).is_err());
        assert!(std::fs::symlink_metadata(&moved_link)
            .unwrap()
            .file_type()
            .is_symlink());

        let source = dir.path().join("source.txt");
        let dangling_target = dir.path().join("dangling-target");
        std::fs::write(&source, b"payload").unwrap();
        symlink(dir.path().join("missing-target"), &dangling_target).unwrap();
        let error = fs_rename(s(source.clone()), s(dangling_target.clone()), None).unwrap_err();
        assert!(error.contains("already exists"), "got: {error}");
        assert_eq!(std::fs::read(&source).unwrap(), b"payload");
        assert!(std::fs::symlink_metadata(&dangling_target)
            .unwrap()
            .file_type()
            .is_symlink());
    }

    #[test]
    fn atomic_rename_never_clobbers_external_create_race() {
        for attempt in 0..32 {
            let dir = tempfile::tempdir().unwrap();
            let source = dir.path().join(format!("source-{attempt}"));
            let target = dir.path().join(format!("target-{attempt}"));
            std::fs::write(&source, b"source").unwrap();
            let start = Arc::new(Barrier::new(3));

            let renamer = {
                let source = source.clone();
                let target = target.clone();
                let start = Arc::clone(&start);
                std::thread::spawn(move || {
                    start.wait();
                    fs_rename(s(source), s(target), None)
                })
            };
            let creator = {
                let target = target.clone();
                let start = Arc::clone(&start);
                std::thread::spawn(move || {
                    start.wait();
                    std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(target)
                        .and_then(|mut file| file.write_all(b"external"))
                })
            };

            start.wait();
            let rename_result = renamer.join().unwrap();
            let create_result = creator.join().unwrap();
            match (rename_result, create_result) {
                (Ok(()), Err(error)) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    assert_eq!(std::fs::read(&target).unwrap(), b"source");
                    assert!(!source.exists());
                }
                (Err(error), Ok(())) => {
                    assert!(error.contains("already exists"), "got: {error}");
                    assert_eq!(std::fs::read(&target).unwrap(), b"external");
                    assert_eq!(std::fs::read(&source).unwrap(), b"source");
                }
                outcomes => panic!("unexpected race outcomes: {outcomes:?}"),
            }
        }
    }

    #[test]
    fn copy_brings_file_and_dir_in_and_refuses_clobber() {
        let src = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("a.txt"), b"payload").unwrap();
        std::fs::create_dir_all(src.path().join("d/inner")).unwrap();
        std::fs::write(src.path().join("d/inner/y.txt"), b"y").unwrap();

        fs_copy(
            vec![s(src.path().join("a.txt")), s(src.path().join("d"))],
            s(dest.path().to_path_buf()),
            None,
        )
        .expect("copy");

        assert_eq!(
            std::fs::read(dest.path().join("a.txt")).unwrap(),
            b"payload"
        );
        assert_eq!(
            std::fs::read(dest.path().join("d/inner/y.txt")).unwrap(),
            b"y"
        );
        // copy, not move: the source survives.
        assert!(src.path().join("a.txt").exists());

        let err = fs_copy(
            vec![s(src.path().join("a.txt"))],
            s(dest.path().to_path_buf()),
            None,
        )
        .unwrap_err();
        assert!(err.contains("already exists"), "got: {err}");
    }

    #[test]
    fn copy_rejects_a_directory_into_itself_or_its_descendant_before_staging() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("tree");
        let descendant = source.join("nested");
        std::fs::create_dir_all(&descendant).unwrap();
        std::fs::write(source.join("keep.txt"), b"keep").unwrap();

        let self_error =
            fs_copy(vec![s(source.clone())], s(root.path().to_path_buf()), None).unwrap_err();
        assert!(
            self_error.contains("itself or a descendant"),
            "got: {self_error}"
        );

        let descendant_error =
            fs_copy(vec![s(source.clone())], s(descendant.clone()), None).unwrap_err();
        assert!(
            descendant_error.contains("itself or a descendant"),
            "got: {descendant_error}"
        );
        assert_eq!(std::fs::read(source.join("keep.txt")).unwrap(), b"keep");
        assert!(
            std::fs::read_dir(&descendant).unwrap().all(|entry| !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".hylla-copy-")),
            "ancestry preflight must run before a staging directory is created"
        );
    }

    #[cfg(unix)]
    #[test]
    fn copy_rejects_symlink_entries_without_following_a_directory_cycle() {
        use std::os::unix::fs::symlink;

        let src = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let source = src.path().join("tree");
        std::fs::create_dir(&source).unwrap();
        std::fs::write(source.join("keep.txt"), b"keep").unwrap();
        symlink(&source, source.join("cycle")).unwrap();

        let error =
            fs_copy(vec![s(source.clone())], s(dest.path().to_path_buf()), None).unwrap_err();

        assert!(error.contains("symbolic links"), "got: {error}");
        assert!(!dest.path().join("tree").exists());
        assert_eq!(
            std::fs::read_dir(dest.path()).unwrap().count(),
            0,
            "failed staging copy must clean up its temporary directory"
        );

        let source_link = src.path().join("tree-link");
        symlink(&source, &source_link).unwrap();
        let top_level_error =
            fs_copy(vec![s(source_link)], s(dest.path().to_path_buf()), None).unwrap_err();
        assert!(
            top_level_error.contains("symbolic links"),
            "got: {top_level_error}"
        );
    }

    #[test]
    fn staged_directory_copy_refuses_an_external_destination_create() {
        let src = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let source = src.path().join("tree");
        let target = dest.path().join("tree");
        std::fs::create_dir(&source).unwrap();
        std::fs::write(source.join("copied.txt"), b"copied").unwrap();

        let (_staging, payload) = stage_copy(&source, &target).unwrap();
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("external.txt"), b"external").unwrap();
        let error = publish_staged_copy(&payload, &target).unwrap_err();

        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(
            std::fs::read(target.join("external.txt")).unwrap(),
            b"external"
        );
        assert!(!target.join("copied.txt").exists());
        assert_eq!(
            std::fs::read(payload.join("copied.txt")).unwrap(),
            b"copied"
        );
    }

    #[test]
    fn staged_file_copy_refuses_an_external_destination_create() {
        let src = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let source = src.path().join("note.txt");
        let target = dest.path().join("note.txt");
        std::fs::write(&source, b"copied").unwrap();

        let (_staging, payload) = stage_copy(&source, &target).unwrap();
        std::fs::write(&target, b"external").unwrap();
        let error = publish_staged_copy(&payload, &target).unwrap_err();

        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&target).unwrap(), b"external");
        assert_eq!(std::fs::read(&payload).unwrap(), b"copied");
    }

    #[cfg(unix)]
    #[test]
    fn staged_file_copy_refuses_an_external_destination_symlink() {
        use std::os::unix::fs::symlink;

        let src = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let source = src.path().join("note.txt");
        let target = dest.path().join("note.txt");
        let outside = dest.path().join("outside.txt");
        std::fs::write(&source, b"copied").unwrap();
        std::fs::write(&outside, b"external").unwrap();

        let (_staging, payload) = stage_copy(&source, &target).unwrap();
        symlink(&outside, &target).unwrap();
        let error = publish_staged_copy(&payload, &target).unwrap_err();

        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        assert!(std::fs::symlink_metadata(&target)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(std::fs::read(&outside).unwrap(), b"external");
        assert_eq!(std::fs::read(&payload).unwrap(), b"copied");
    }

    #[test]
    fn delete_removes_file_then_dir_recursively() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("x.txt");
        std::fs::write(&f, b"x").unwrap();
        fs_delete(s(f.clone()), None).expect("delete file");
        assert!(!f.exists());

        let sub = dir.path().join("sub");
        std::fs::create_dir_all(sub.join("inner")).unwrap();
        std::fs::write(sub.join("inner/y.txt"), b"y").unwrap();
        fs_delete(s(sub.clone()), None).expect("delete dir");
        assert!(!sub.exists());

        let err = fs_delete(s(dir.path().join("missing")), None).unwrap_err();
        assert!(!err.is_empty());
    }

    // Deleting a symlink that points at a directory must remove only the link,
    // never recurse through it and wipe the target's contents.
    #[cfg(unix)]
    #[test]
    fn delete_does_not_follow_symlink_into_target() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        std::fs::create_dir(&real).unwrap();
        std::fs::write(real.join("keep.txt"), b"keep").unwrap();

        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        fs_delete(s(link.clone()), None).expect("delete symlink");
        assert!(!link.exists(), "symlink itself should be gone");
        assert!(real.is_dir(), "target dir must survive");
        assert_eq!(std::fs::read(real.join("keep.txt")).unwrap(), b"keep");
    }
}
