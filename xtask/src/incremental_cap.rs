//! A bound on the disk cargo's saved incremental state takes in a build folder.
//!
//! Cargo keeps each profile's incremental state in `<target>/<profile>/incremental` and never
//! trims it, so a busy build folder grows without end. Deleting that folder is safe: the next
//! build of our crates is simply not incremental. This module removes only those folders, and
//! only when their sum passes the limit. It never runs `cargo clean`, never follows a symlink,
//! and a read or remove error is reported, never raised, so it cannot fail a gate run.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// The environment variable that sets the limit, a whole number of GiB; `0` turns the cap off.
pub const CAP_ENV: &str = "XTASK_INCREMENTAL_CAP_GIB";

/// The limit when [`CAP_ENV`] is unset or unparsable.
pub const DEFAULT_CAP_GIB: u64 = 20;

const GIB: u64 = 1 << 30;

/// The limit in bytes that [`CAP_ENV`]'s value `env` names: `None` when the cap is off. The
/// second value is a warning for an unparsable value, which falls back to the default.
pub fn cap_bytes(env: Option<&OsStr>) -> (Option<u64>, Option<String>) {
    let default = Some(DEFAULT_CAP_GIB * GIB);
    let Some(raw) = env else {
        return (default, None);
    };
    match raw
        .to_str()
        .map(str::trim)
        .and_then(|s| s.parse::<u64>().ok())
    {
        Some(0) => (None, None),
        Some(gib) => (Some(gib.saturating_mul(GIB)), None),
        None => (
            default,
            Some(format!(
                "warning: {CAP_ENV}={} is not a whole number of GiB; using the default {DEFAULT_CAP_GIB} GiB",
                raw.to_string_lossy()
            )),
        ),
    }
}

/// One `<target>/<profile>/incremental` folder and what happened to it.
#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub bytes: u64,
    pub removed: bool,
    /// A read or remove error on this folder; its bytes then count only what was read.
    pub error: Option<String>,
}

/// What one pass over a target dir found and did.
#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    pub entries: Vec<Entry>,
    pub total: u64,
    pub limit: u64,
    pub over: bool,
}

/// Measures every `<target>/<profile>/incremental` folder under `target`, and removes them all
/// when their sum exceeds `limit` bytes.
pub fn enforce(target: &Path, limit: u64) -> Report {
    let mut entries: Vec<Entry> = incremental_dirs(target)
        .into_iter()
        .map(|path| {
            let mut error = None;
            let bytes = dir_bytes(&path, &mut error);
            Entry {
                path,
                bytes,
                removed: false,
                error,
            }
        })
        .collect();
    let total = entries.iter().map(|e| e.bytes).sum();
    let over = total > limit;
    if over {
        for e in &mut entries {
            match std::fs::remove_dir_all(&e.path) {
                Ok(()) => e.removed = true,
                Err(err) => e.error = Some(format!("could not remove: {err}")),
            }
        }
    }
    Report {
        entries,
        total,
        limit,
        over,
    }
}

/// Each real directory `<target>/<profile>/incremental`, where both `<profile>` and
/// `incremental` are real directories, not symlinks. Nothing deeper is looked at.
fn incremental_dirs(target: &Path) -> Vec<PathBuf> {
    let Ok(profiles) = std::fs::read_dir(target) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = profiles
        .flatten()
        .filter(|p| p.file_type().is_ok_and(|t| t.is_dir()))
        .map(|p| p.path().join("incremental"))
        .filter(|inc| std::fs::symlink_metadata(inc).is_ok_and(|m| m.file_type().is_dir()))
        .collect();
    out.sort();
    out
}

/// The sum of the file sizes under `dir`, walked without following a symlink. The first read
/// error is kept in `error`.
fn dir_bytes(dir: &Path, error: &mut Option<String>) -> u64 {
    let mut note = |path: &Path, e: std::io::Error| {
        if error.is_none() {
            *error = Some(format!("could not read {}: {e}", path.display()));
        }
    };
    let mut total = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let entries = match std::fs::read_dir(&d) {
            Ok(it) => it,
            Err(e) => {
                note(&d, e);
                continue;
            }
        };
        for entry in entries {
            let path = match entry {
                Ok(entry) => entry.path(),
                Err(e) => {
                    note(&d, e);
                    continue;
                }
            };
            match std::fs::symlink_metadata(&path) {
                Ok(m) if m.file_type().is_dir() => stack.push(path),
                Ok(m) => total += m.len(),
                Err(e) => note(&path, e),
            }
        }
    }
    total
}

fn gib(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / GIB as f64)
}

/// The plain lines a report prints: one summary line, then one line per error.
pub fn lines(r: &Report) -> Vec<String> {
    let mut out = Vec::new();
    if r.over {
        let cleared: Vec<String> = r
            .entries
            .iter()
            .filter(|e| e.removed)
            .map(|e| e.path.display().to_string())
            .collect();
        let cleared = if cleared.is_empty() {
            "nothing".to_owned()
        } else {
            cleared.join(", ")
        };
        out.push(format!(
            "incremental state: {} GiB over the {} GiB limit: cleared {cleared}",
            gib(r.total),
            gib(r.limit),
        ));
    } else {
        out.push(format!(
            "incremental state: {} GiB of {} GiB limit, kept",
            gib(r.total),
            gib(r.limit)
        ));
    }
    for e in &r.entries {
        if let Some(err) = &e.error {
            out.push(format!(
                "warning: incremental state {}: {err}",
                e.path.display()
            ));
        }
    }
    out
}

/// Applies the cap from [`CAP_ENV`] to each of `targets` and prints what it did.
pub fn apply(targets: &[PathBuf]) {
    let (limit, warning) = cap_bytes(std::env::var_os(CAP_ENV).as_deref());
    if let Some(w) = warning {
        eprintln!("{w}");
    }
    let Some(limit) = limit else {
        return;
    };
    for t in targets {
        for line in lines(&enforce(t, limit)) {
            println!("{line}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn file(path: &Path, len: usize) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![0u8; len]).unwrap();
    }

    #[test]
    fn under_the_limit_nothing_is_removed() {
        let t = tempfile::tempdir().unwrap();
        file(&t.path().join("debug/incremental/a/b.bin"), 100);
        let r = enforce(t.path(), 1000);
        assert!(!r.over);
        assert_eq!(r.total, 100);
        assert!(t.path().join("debug/incremental/a/b.bin").exists());
        assert!(lines(&r)[0].ends_with("kept"));
    }

    #[test]
    fn over_the_limit_only_profile_incremental_dirs_are_removed() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        file(&root.join("debug/incremental/a/b.bin"), 600);
        file(&root.join("debug/deps/libx.rlib"), 5000);
        file(&root.join("debug/build/y/out"), 5000);
        file(&root.join("release/incremental"), 5000);
        file(&root.join("debug/x/y/incremental/keep.bin"), 5000);
        let r = enforce(root, 500);
        assert!(r.over);
        assert_eq!(r.total, 600);
        assert_eq!(r.entries.len(), 1);
        assert!(r.entries[0].removed);
        assert!(!root.join("debug/incremental").exists());
        assert!(root.join("debug/deps/libx.rlib").exists());
        assert!(root.join("debug/build/y/out").exists());
        assert!(root.join("release/incremental").is_file());
        assert!(root.join("debug/x/y/incremental/keep.bin").exists());
        assert!(lines(&r)[0].contains("cleared"));
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_named_incremental_is_never_followed_or_removed_through() {
        let t = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        file(&outside.path().join("precious.bin"), 5000);
        fs::create_dir_all(t.path().join("debug")).unwrap();
        std::os::unix::fs::symlink(outside.path(), t.path().join("debug/incremental")).unwrap();
        // A symlinked profile dir is not walked into either.
        std::os::unix::fs::symlink(outside.path(), t.path().join("linked")).unwrap();
        file(&outside.path().join("incremental/also.bin"), 5000);
        let r = enforce(t.path(), 0);
        assert!(r.entries.is_empty());
        assert_eq!(r.total, 0);
        assert!(outside.path().join("precious.bin").exists());
        assert!(outside.path().join("incremental/also.bin").exists());
        assert!(fs::symlink_metadata(t.path().join("debug/incremental")).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_inside_incremental_is_not_counted_or_followed() {
        let t = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        file(&outside.path().join("big.bin"), 5000);
        file(&t.path().join("debug/incremental/a.bin"), 10);
        std::os::unix::fs::symlink(outside.path(), t.path().join("debug/incremental/link"))
            .unwrap();
        let r = enforce(t.path(), 1);
        assert!(r.total < 5000, "the walk followed a symlink: {}", r.total);
        assert!(r.entries[0].removed);
        assert!(outside.path().join("big.bin").exists());
    }

    #[test]
    fn the_sum_over_two_profiles_triggers() {
        let t = tempfile::tempdir().unwrap();
        file(&t.path().join("debug/incremental/a.bin"), 300);
        file(&t.path().join("release/incremental/b.bin"), 300);
        let r = enforce(t.path(), 500);
        assert!(r.over);
        assert_eq!(r.total, 600);
        assert!(r.entries.iter().all(|e| e.removed));
        assert!(!t.path().join("debug/incremental").exists());
        assert!(!t.path().join("release/incremental").exists());
    }

    #[test]
    fn cap_env_parsing() {
        let def = Some(DEFAULT_CAP_GIB * GIB);
        assert_eq!(cap_bytes(None), (def, None));
        assert_eq!(cap_bytes(Some(OsStr::new("0"))), (None, None));
        assert_eq!(cap_bytes(Some(OsStr::new("5"))), (Some(5 * GIB), None));
        assert_eq!(cap_bytes(Some(OsStr::new(" 7 "))), (Some(7 * GIB), None));
        for bad in ["", "abc", "-1", "1.5", "20GiB"] {
            let (limit, warning) = cap_bytes(Some(OsStr::new(bad)));
            assert_eq!(limit, def, "{bad:?}");
            assert!(warning.unwrap().contains(CAP_ENV), "{bad:?}");
        }
    }
}
