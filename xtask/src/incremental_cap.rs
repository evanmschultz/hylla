//! A bound on the disk cargo's saved incremental state takes in a build folder.
//!
//! `<target>/<profile>/incremental` holds one `<crate>-<hash>` folder per crate per build variant.
//! Builds rewrite the variants they use; nothing removes one no build uses any more. So a variant
//! unused for longer than the age limit is removed first, keeping the live state; then, if the
//! rest still passes the size limit, the whole `incremental` folders go. Either is safe: the next
//! build is simply not incremental. This never runs `cargo clean` or follows a symlink, and an
//! error is reported, never raised, so it cannot fail a gate run.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// The environment variable that sets the size limit, a whole number of GiB; `0` turns it off.
pub const CAP_ENV: &str = "XTASK_INCREMENTAL_CAP_GIB";

/// The size limit when [`CAP_ENV`] is unset or unparsable. The variants live builds use come to
/// about 46 GiB on the gate machine; a limit below that live set would wipe it on every run, so
/// this sits above it and only catches growth the age rule misses.
pub const DEFAULT_CAP_GIB: u64 = 60;

/// The environment variable that sets the age limit, a whole number of hours; `0` turns it off.
pub const AGE_ENV: &str = "XTASK_INCREMENTAL_MAX_AGE_HOURS";

/// The age limit when [`AGE_ENV`] is unset or unparsable: two days keeps every variant a normal
/// working week touches while dropping ones a changed flag or feature left behind.
pub const DEFAULT_MAX_AGE_HOURS: u64 = 48;

const GIB: u64 = 1 << 30;

/// The whole number `env` names: `None` when it is `0` (off). The second value is a warning for
/// an unparsable value, which falls back to `default`.
pub(crate) fn parse_whole(
    env: Option<&OsStr>,
    name: &str,
    default: u64,
    unit: &str,
) -> (Option<u64>, Option<String>) {
    let Some(raw) = env else {
        return (Some(default), None);
    };
    match raw.to_str().and_then(|s| s.trim().parse::<u64>().ok()) {
        Some(0) => (None, None),
        Some(n) => (Some(n), None),
        None => (
            Some(default),
            Some(format!(
                "warning: {name}={} is not a whole number of {unit}; using the default {default} {unit}",
                raw.to_string_lossy()
            )),
        ),
    }
}

/// The size limit in bytes that [`CAP_ENV`]'s value `env` names: `None` when the cap is off. The
/// second value is a warning for an unparsable value, which falls back to the default.
pub fn cap_bytes(env: Option<&OsStr>) -> (Option<u64>, Option<String>) {
    let (gib, warning) = parse_whole(env, CAP_ENV, DEFAULT_CAP_GIB, "GiB");
    (gib.map(|g| g.saturating_mul(GIB)), warning)
}

/// The age limit in hours that [`AGE_ENV`]'s value `env` names: `None` when the prune is off. The
/// second value is a warning for an unparsable value, which falls back to the default.
pub fn max_age_hours(env: Option<&OsStr>) -> (Option<u64>, Option<String>) {
    parse_whole(env, AGE_ENV, DEFAULT_MAX_AGE_HOURS, "hours")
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

/// What one age prune over a target dir removed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pruned {
    pub removed: usize,
    pub bytes: u64,
    /// One line per variant folder that could not be read or removed; such a folder is kept.
    pub errors: Vec<String>,
}

/// Removes each variant folder `<target>/<profile>/incremental/<child>` whose newest mtime is
/// more than `max_age` before `now`. Only real directories are removed; a symlink or file is
/// left alone.
pub fn prune(target: &Path, max_age: Duration, now: SystemTime) -> Pruned {
    let mut out = Pruned::default();
    for inc in incremental_dirs(target) {
        let children = match std::fs::read_dir(&inc) {
            Ok(it) => it,
            Err(e) => {
                out.errors.push(failed("read", &inc, e));
                continue;
            }
        };
        for path in children.flatten().map(|c| c.path()) {
            if !is_real_dir(&path) {
                continue;
            }
            match newest_mtime(&path) {
                // A time after `now` is fresh: `duration_since` fails for it.
                Ok(t) if now.duration_since(t).is_ok_and(|age| age > max_age) => {
                    remove_variant(&path, &mut out);
                }
                Ok(_) => {}
                Err(e) => out.errors.push(failed("read", &path, e)),
            }
        }
    }
    out
}

/// Whether `path` is a directory itself, not a symlink to one.
fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_dir())
}

/// The newest mtime among `dir` and its direct children, read without following a symlink.
/// Rustc touches the `s-…` session folders and `.lock` files each time it uses the state, so
/// nothing deeper is looked at.
fn newest_mtime(dir: &Path) -> std::io::Result<SystemTime> {
    let mut newest = std::fs::symlink_metadata(dir)?.modified()?;
    for child in std::fs::read_dir(dir)? {
        let m = std::fs::symlink_metadata(child?.path())?;
        newest = newest.max(m.modified()?);
    }
    Ok(newest)
}

/// Removes the variant folder `path`, counting the bytes it could read first.
fn remove_variant(path: &Path, out: &mut Pruned) {
    let bytes = dir_bytes(path, &mut None);
    match std::fs::remove_dir_all(path) {
        Ok(()) => (out.removed, out.bytes) = (out.removed + 1, out.bytes + bytes),
        Err(e) => out.errors.push(failed("remove", path, e)),
    }
}

pub(crate) fn failed(what: &str, path: &Path, e: std::io::Error) -> String {
    format!("could not {what} {}: {e}", path.display())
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
        .filter(|inc| is_real_dir(inc))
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

pub(crate) fn gib(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / GIB as f64)
}

/// The plain lines an age prune prints: one summary line, then one line per error.
pub fn prune_lines(p: &Pruned, hours: u64) -> Vec<String> {
    let (n, size) = (p.removed, gib(p.bytes));
    let mut out = vec![if n == 0 {
        format!("incremental state: nothing unused for over {hours} hours")
    } else {
        format!("incremental state: pruned {n} folders unused for over {hours} hours, {size} GiB")
    }];
    for e in &p.errors {
        out.push(format!("warning: incremental state: {e}"));
    }
    out
}

/// The plain lines a size report prints: one summary line, then one line per error.
pub fn lines(r: &Report) -> Vec<String> {
    let (total, limit) = (gib(r.total), gib(r.limit));
    let cleared: Vec<String> = r
        .entries
        .iter()
        .filter(|e| e.removed)
        .map(|e| e.path.display().to_string())
        .collect();
    let summary = match (r.over, cleared.is_empty()) {
        (false, _) => format!("incremental state: {total} GiB of {limit} GiB limit, kept"),
        (true, empty) => format!(
            "incremental state: {total} GiB over the {limit} GiB limit: cleared {}",
            if empty {
                "nothing".to_owned()
            } else {
                cleared.join(", ")
            }
        ),
    };
    let warnings = r.entries.iter().filter_map(|e| {
        let err = e.error.as_ref()?;
        Some(format!(
            "warning: incremental state {}: {err}",
            e.path.display()
        ))
    });
    std::iter::once(summary).chain(warnings).collect()
}

/// Applies the age prune from [`AGE_ENV`], then the size limit from [`CAP_ENV`], to each of
/// `targets` and prints what each did.
pub fn apply(targets: &[PathBuf]) {
    let (hours, age_warning) = max_age_hours(std::env::var_os(AGE_ENV).as_deref());
    let (limit, cap_warning) = cap_bytes(std::env::var_os(CAP_ENV).as_deref());
    for w in [age_warning, cap_warning].into_iter().flatten() {
        eprintln!("{w}");
    }
    let now = SystemTime::now();
    for t in targets {
        if let Some(hours) = hours {
            let max_age = Duration::from_secs(hours.saturating_mul(3600));
            for line in prune_lines(&prune(t, max_age, now), hours) {
                println!("{line}");
            }
        }
        if let Some(limit) = limit {
            for line in lines(&enforce(t, limit)) {
                println!("{line}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const HOUR: Duration = Duration::from_secs(3600);
    const MAX_AGE: Duration = Duration::from_secs(48 * 3600);

    fn file(path: &Path, len: usize) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![0u8; len]).unwrap();
    }

    /// Sets a regular file's mtime; folders are never re-stamped, the tests move `now` instead.
    fn touch(path: &Path, t: SystemTime) {
        let f = fs::File::options().write(true).open(path).unwrap();
        f.set_modified(t).unwrap();
    }

    /// A `now` 49 hours past the moment the test wrote its files, so they read as unused.
    fn later() -> SystemTime {
        SystemTime::now() + MAX_AGE + HOUR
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

    /// `old-1` is fresh only below its direct children, so it is unused; `fresh-2` and its
    /// `s-b` folder are old, but its direct `.lock` child is fresh, so it stays. The size limit
    /// then still measures and clears what is left.
    #[test]
    fn the_age_prune_keeps_live_variants_then_the_size_limit_applies() {
        let t = tempfile::tempdir().unwrap();
        let inc = t.path().join("debug/incremental");
        file(&inc.join("old-1/s-a/dep-graph.bin"), 700);
        file(&inc.join("fresh-2/s-b/dep-graph.bin"), 300);
        file(&inc.join("fresh-2/s-b.lock"), 0);
        let now = later();
        touch(&inc.join("old-1/s-a/dep-graph.bin"), now);
        touch(&inc.join("fresh-2/s-b.lock"), now);
        let p = prune(t.path(), MAX_AGE, now);
        assert_eq!((p.removed, p.bytes), (1, 700));
        assert!(p.errors.is_empty(), "{:?}", p.errors);
        assert!(!inc.join("old-1").exists());
        assert!(inc.join("fresh-2/s-b/dep-graph.bin").exists());
        assert!(prune_lines(&p, 48)[0].starts_with("incremental state: pruned 1 folders"));
        let again = prune(t.path(), MAX_AGE, now);
        assert_eq!(again, Pruned::default());
        let line = "incremental state: nothing unused for over 48 hours";
        assert_eq!(prune_lines(&again, 48), [line]);
        let kept = enforce(t.path(), 500);
        assert_eq!((kept.over, kept.total), (false, 300));
        assert!(lines(&kept)[0].ends_with("kept"));
        assert!(enforce(t.path(), 200).over && !inc.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_variant_is_never_followed_or_removed_through() {
        let t = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        file(&outside.path().join("precious.bin"), 5000);
        let inc = t.path().join("debug/incremental");
        fs::create_dir_all(&inc).unwrap();
        std::os::unix::fs::symlink(outside.path(), inc.join("linked-1")).unwrap();
        file(&inc.join("real-2/s-a/x.bin"), 10);
        std::os::unix::fs::symlink(outside.path(), inc.join("real-2/link")).unwrap();
        let p = prune(t.path(), MAX_AGE, later());
        assert_eq!(p.removed, 1);
        assert!(!inc.join("real-2").exists());
        assert!(fs::symlink_metadata(inc.join("linked-1")).is_ok());
        assert!(outside.path().join("precious.bin").exists());
    }

    #[test]
    fn the_prune_removes_nothing_outside_profile_incremental_children() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        let keep = [
            "debug/deps/libx.rlib",
            "debug/build/y/out",
            "debug/incremental/stray.bin",
            "debug/x/y/incremental/v-1/keep.bin",
            "release/incremental",
            "top.bin",
        ];
        for k in keep {
            file(&root.join(k), 10);
        }
        let p = prune(root, MAX_AGE, later());
        assert_eq!(p.removed, 0);
        for k in keep {
            assert!(root.join(k).exists(), "{k}");
        }
    }

    #[test]
    fn cap_and_age_env_parsing() {
        fn s(v: &str) -> Option<&OsStr> {
            Some(OsStr::new(v))
        }
        let (gib_def, hours_def) = (Some(DEFAULT_CAP_GIB * GIB), Some(DEFAULT_MAX_AGE_HOURS));
        assert_eq!(cap_bytes(None), (gib_def, None));
        assert_eq!(max_age_hours(None), (hours_def, None));
        assert_eq!(cap_bytes(s("0")), (None, None));
        assert_eq!(max_age_hours(s("0")), (None, None));
        assert_eq!(cap_bytes(s(" 7 ")), (Some(7 * GIB), None));
        assert_eq!(max_age_hours(s(" 72 ")), (Some(72), None));
        for bad in ["", "abc", "-1", "1.5", "20GiB"] {
            let ((limit, cap_w), (hours, age_w)) = (cap_bytes(s(bad)), max_age_hours(s(bad)));
            assert_eq!((limit, hours), (gib_def, hours_def), "{bad:?}");
            assert!(cap_w.unwrap().contains(CAP_ENV), "{bad:?}");
            assert!(age_w.unwrap().contains(AGE_ENV), "{bad:?}");
        }
    }
}
