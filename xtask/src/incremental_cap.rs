//! A bound on the disk cargo's saved incremental state takes in a build folder.
//!
//! `<target>/<profile>/incremental` holds one `<crate>-<hash>` folder per crate per build variant.
//! Builds rewrite the variants they use; nothing removes one no build uses any more. So a variant
//! unused for longer than the age limit is removed first; then, if the rest still passes the size
//! limit, the least recently used variants go, one by one, until the rest fits. Either is safe:
//! only the removed variants' next build is not incremental, so the warm ones stay warm. This
//! never runs `cargo clean` or follows a symlink, and an error is reported, never raised, so it
//! cannot fail a gate run. `build_trim` runs it under cargo's locks, as a dry run or for real.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// The environment variable that sets the size limit, a whole number of GiB; `0` turns it off.
pub const CAP_ENV: &str = "XTASK_INCREMENTAL_CAP_GIB";

/// The size limit when [`CAP_ENV`] is unset or unparsable. About 30 build folders share one
/// volume, so each keeps its saved state small. The size limit removes the least recently used
/// variants first, so a limit below the whole saved state costs only a cold build of the coldest
/// variants, never of the whole workspace.
pub const DEFAULT_CAP_GIB: u64 = 15;

/// The size limit in the gate's checkout when [`CAP_ENV`] is unset. One gate round leaves about
/// 25 GiB of saved state in its build folder, so the gate keeps one round's state warm.
pub const GATE_CAP_GIB: u64 = 40;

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
#[cfg(test)]
pub fn cap_bytes(env: Option<&OsStr>) -> (Option<u64>, Option<String>) {
    cap_bytes_or(env, DEFAULT_CAP_GIB)
}

/// [`cap_bytes`] with `default_gib` in place of [`DEFAULT_CAP_GIB`].
pub fn cap_bytes_or(env: Option<&OsStr>, default_gib: u64) -> (Option<u64>, Option<String>) {
    let (gib, warning) = parse_whole(env, CAP_ENV, default_gib, "GiB");
    (gib.map(|g| g.saturating_mul(GIB)), warning)
}

/// The age limit in hours that [`AGE_ENV`]'s value `env` names: `None` when the prune is off. The
/// second value is a warning for an unparsable value, which falls back to the default.
pub fn max_age_hours(env: Option<&OsStr>) -> (Option<u64>, Option<String>) {
    parse_whole(env, AGE_ENV, DEFAULT_MAX_AGE_HOURS, "hours")
}

/// One variant folder `<target>/<profile>/incremental/<crate>-<hash>` the size limit removed.
#[derive(Debug, PartialEq, Eq)]
pub struct Removed {
    pub path: PathBuf,
    pub bytes: u64,
}

/// What one size-limit pass over a target dir found and did.
#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    /// A dry run: `removed` names what a real run would remove, and nothing was removed.
    pub dry: bool,
    /// The bytes under every `<target>/<profile>/incremental` before anything was removed.
    pub total: u64,
    pub limit: u64,
    /// Whether `total` passed `limit`.
    pub over: bool,
    /// The variants removed, least recently used first.
    pub removed: Vec<Removed>,
    /// The bytes left after the removals.
    pub left: u64,
    /// One line per read or remove error; a folder that could not be removed is kept.
    pub errors: Vec<String>,
}

/// What one age prune over a target dir removed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pruned {
    /// A dry run: the counts are what a real run would remove, and nothing was removed.
    pub dry: bool,
    /// The variant folders removed, or that a real run would remove.
    pub paths: Vec<PathBuf>,
    pub removed: usize,
    pub bytes: u64,
    /// One line per variant folder that could not be read or removed; such a folder is kept.
    pub errors: Vec<String>,
}

/// Removes each variant folder `<target>/<profile>/incremental/<child>` whose newest mtime is
/// more than `max_age` before `now`. Only real directories are removed; a symlink or file is
/// left alone.
#[cfg(test)]
pub fn prune(target: &Path, max_age: Duration, now: SystemTime) -> Pruned {
    prune_with(&crate::build_trim::profile_dirs(target), max_age, now, true)
}

/// [`prune`] over the profile folders `profiles` (the ones the caller holds cargo's locks on),
/// which only counts what it would remove when `delete` is false.
pub fn prune_with(
    profiles: &[PathBuf],
    max_age: Duration,
    now: SystemTime,
    delete: bool,
) -> Pruned {
    let mut out = Pruned {
        dry: !delete,
        ..Pruned::default()
    };
    for inc in incremental_dirs(profiles) {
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
                    remove_variant(&path, delete, &mut out);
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

/// Removes the variant folder `path` when `delete`, counting the bytes it could read first.
fn remove_variant(path: &Path, delete: bool, out: &mut Pruned) {
    let bytes = dir_bytes(path, &mut None);
    let removed = if delete {
        std::fs::remove_dir_all(path)
    } else {
        Ok(())
    };
    match removed {
        Ok(()) => {
            (out.removed, out.bytes) = (out.removed + 1, out.bytes + bytes);
            out.paths.push(path.to_path_buf());
        }
        Err(e) => out.errors.push(failed("remove", path, e)),
    }
}

pub(crate) fn failed(what: &str, path: &Path, e: std::io::Error) -> String {
    format!("could not {what} {}: {e}", path.display())
}

/// A variant folder the size limit may remove: its size and when a build last used it.
struct Candidate {
    path: PathBuf,
    bytes: u64,
    used: SystemTime,
}

/// Measures every `<target>/<profile>/incremental` folder under `target`. When their sum passes
/// `limit` bytes, removes the variant folders in them, least recently used first, and stops as
/// soon as the rest is at or under `limit`. Only real directories are removed; a stray file or
/// symlink counts toward the sum but stays. A variant whose last use cannot be read is reported
/// and kept, as the age prune keeps it: a running build may be changing it.
#[cfg(test)]
pub fn enforce(target: &Path, limit: u64) -> Report {
    enforce_with(&crate::build_trim::profile_dirs(target), limit, &[], true)
}

/// [`enforce`] over the profile folders `profiles` (the ones the caller holds cargo's locks
/// on), leaving out the variant folders in `gone` (an age prune already removed them, or would),
/// and only counting what it would remove when `delete` is false.
pub fn enforce_with(profiles: &[PathBuf], limit: u64, gone: &[PathBuf], delete: bool) -> Report {
    let mut total = 0;
    let mut errors = Vec::new();
    let mut candidates = Vec::new();
    for inc in incremental_dirs(profiles) {
        let children = match std::fs::read_dir(&inc) {
            Ok(it) => it,
            Err(e) => {
                errors.push(failed("read", &inc, e));
                continue;
            }
        };
        for child in children {
            let path = match child {
                Ok(c) => c.path(),
                Err(e) => {
                    errors.push(failed("read", &inc, e));
                    continue;
                }
            };
            if gone.contains(&path) {
                continue;
            }
            match std::fs::symlink_metadata(&path) {
                Ok(m) if m.file_type().is_dir() => {
                    let mut error = None;
                    let bytes = dir_bytes(&path, &mut error);
                    errors.extend(error);
                    total += bytes;
                    match newest_mtime(&path) {
                        Ok(used) => candidates.push(Candidate { path, bytes, used }),
                        Err(e) => errors.push(failed("read", &path, e)),
                    }
                }
                Ok(m) => total += m.len(),
                Err(e) => errors.push(failed("read", &path, e)),
            }
        }
    }
    let over = total > limit;
    let mut left = total;
    let mut removed = Vec::new();
    if over {
        // Oldest use first; a tie goes by path.
        candidates.sort_by(|a, b| (a.used, &a.path).cmp(&(b.used, &b.path)));
        for c in candidates {
            if left <= limit {
                break;
            }
            let removal = if delete {
                std::fs::remove_dir_all(&c.path)
            } else {
                Ok(())
            };
            match removal {
                Ok(()) => {
                    left = left.saturating_sub(c.bytes);
                    removed.push(Removed {
                        path: c.path,
                        bytes: c.bytes,
                    });
                }
                Err(e) => {
                    // A failed removal may have freed part of the variant; count only what stays.
                    let kept = dir_bytes(&c.path, &mut None);
                    left = left.saturating_sub(c.bytes.saturating_sub(kept));
                    errors.push(failed("remove", &c.path, e));
                }
            }
        }
    }
    Report {
        dry: !delete,
        total,
        limit,
        over,
        removed,
        left,
        errors,
    }
}

/// Each real directory `<profile>/incremental` of `profiles`, not a symlink.
fn incremental_dirs(profiles: &[PathBuf]) -> Vec<PathBuf> {
    profiles
        .iter()
        .map(|p| p.join("incremental"))
        .filter(|inc| is_real_dir(inc))
        .collect()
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
    let verb = if p.dry { "would prune" } else { "pruned" };
    let mut out = vec![if n == 0 {
        format!("incremental state: nothing unused for over {hours} hours")
    } else {
        format!("incremental state: {verb} {n} folders unused for over {hours} hours, {size} GiB")
    }];
    for e in &p.errors {
        out.push(format!("warning: incremental state: {e}"));
    }
    out
}

/// The plain lines a size report prints: one summary line, then one line per error.
pub fn lines(r: &Report) -> Vec<String> {
    let (total, limit, left) = (gib(r.total), gib(r.limit), gib(r.left));
    let summary = if r.over {
        let n = r.removed.len();
        let bytes = r.removed.iter().map(|v| v.bytes).sum::<u64>();
        let verb = if r.dry { "would remove" } else { "removed" };
        format!(
            "incremental state: {total} GiB over the {limit} GiB limit: {verb} {n} least \
             recently used variants, {} GiB; {left} GiB left",
            gib(bytes)
        )
    } else {
        format!("incremental state: {total} GiB of {limit} GiB limit, kept")
    };
    let warnings = r
        .errors
        .iter()
        .map(|e| format!("warning: incremental state: {e}"));
    std::iter::once(summary).chain(warnings).collect()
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
        assert_eq!((r.total, r.left), (600, 0));
        let a = root.join("debug/incremental/a");
        assert_eq!(gone(&r), [(a.clone(), 600)]);
        assert!(!a.exists());
        assert!(root.join("debug/incremental").is_dir());
        assert!(root.join("debug/deps/libx.rlib").exists());
        assert!(root.join("debug/build/y/out").exists());
        assert!(root.join("release/incremental").is_file());
        assert!(root.join("debug/x/y/incremental/keep.bin").exists());
        assert!(lines(&r)[0].contains("removed 1 least recently used variants"));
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
        assert!(r.removed.is_empty());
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
        // A stray file and a symlink are no variant, so nothing is removable.
        assert!(r.over && r.removed.is_empty());
        assert_eq!(r.left, r.total);
        assert!(t.path().join("debug/incremental/a.bin").exists());
        assert!(outside.path().join("big.bin").exists());
    }

    /// Makes the variant `<inc>/<name>` holding `bytes` bytes, last used at `used`: its direct
    /// `.lock` child carries the time, as rustc's lock file does.
    fn variant(inc: &Path, name: &str, bytes: usize, used: SystemTime) -> PathBuf {
        let dir = inc.join(name);
        file(&dir.join("s-1/dep-graph.bin"), bytes);
        file(&dir.join("s-1.lock"), 0);
        touch(&dir.join("s-1.lock"), used);
        dir
    }

    /// What `r` removed, as path and bytes, in its order.
    fn gone(r: &Report) -> Vec<(PathBuf, u64)> {
        r.removed
            .iter()
            .map(|v| (v.path.clone(), v.bytes))
            .collect()
    }

    /// A moment after every folder the test makes, so the `.lock` times alone set the order.
    fn base() -> SystemTime {
        SystemTime::now() + 24 * HOUR
    }

    #[test]
    fn the_sum_over_two_profiles_triggers_and_the_older_profile_variant_goes() {
        let t = tempfile::tempdir().unwrap();
        let b = base();
        let older = variant(&t.path().join("release/incremental"), "v-a", 300, b + HOUR);
        let debug = t.path().join("debug/incremental");
        let newer = variant(&debug, "v-b", 300, b + 2 * HOUR);
        let r = enforce(t.path(), 500);
        assert!(r.over);
        assert_eq!((r.total, r.left), (600, 300));
        assert_eq!(gone(&r), [(older.clone(), 300)]);
        assert!(!older.exists());
        assert!(newer.join("s-1/dep-graph.bin").exists());
    }

    #[test]
    fn over_the_limit_only_the_least_recently_used_variants_go() {
        let t = tempfile::tempdir().unwrap();
        let inc = t.path().join("debug/incremental");
        let b = base();
        // Made out of age order, so the read order of the folder cannot decide.
        let v3 = variant(&inc, "c-3", 100, b + 3 * HOUR);
        let v1 = variant(&inc, "a-1", 100, b + HOUR);
        let v4 = variant(&inc, "d-4", 100, b + 4 * HOUR);
        let v2 = variant(&inc, "b-2", 100, b + 2 * HOUR);
        let r = enforce(t.path(), 250);
        assert!(r.over);
        assert_eq!((r.total, r.left), (400, 200));
        assert_eq!(gone(&r), [(v1.clone(), 100), (v2.clone(), 100)]);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert!(!v1.exists() && !v2.exists());
        assert!(v3.join("s-1/dep-graph.bin").exists());
        assert!(v4.join("s-1/dep-graph.bin").exists());
        let summary = &lines(&r)[0];
        let removed_two = "removed 2 least recently used variants";
        assert!(summary.contains(removed_two), "{summary}");
        assert!(summary.ends_with("GiB left"), "{summary}");
    }

    #[test]
    fn at_or_under_the_limit_nothing_goes() {
        let t = tempfile::tempdir().unwrap();
        let inc = t.path().join("debug/incremental");
        let b = base();
        let v = [
            variant(&inc, "a-1", 100, b + HOUR),
            variant(&inc, "b-2", 200, b + 2 * HOUR),
        ];
        for limit in [300, 1000] {
            let r = enforce(t.path(), limit);
            assert!(!r.over, "{limit}");
            assert_eq!((r.total, r.left), (300, 300), "{limit}");
            assert!(r.removed.is_empty(), "{limit}");
            assert!(lines(&r)[0].ends_with("kept"), "{limit}");
        }
        assert!(v.iter().all(|d| d.join("s-1/dep-graph.bin").exists()));
    }

    #[test]
    fn a_tie_in_last_use_goes_by_path() {
        let t = tempfile::tempdir().unwrap();
        let inc = t.path().join("debug/incremental");
        let used = base() + HOUR;
        let second = variant(&inc, "b-2", 100, used);
        let first = variant(&inc, "a-1", 100, used);
        let r = enforce(t.path(), 150);
        assert_eq!(gone(&r), [(first.clone(), 100)]);
        assert!(!first.exists() && second.exists());
    }

    /// Puts back the mode of a folder a test made read-only, so the temp dir can be removed even
    /// when an assertion fails first.
    #[cfg(unix)]
    struct Writable(PathBuf);

    #[cfg(unix)]
    impl Drop for Writable {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_variant_that_cannot_be_removed_is_reported_and_the_next_goes() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let inc = t.path().join("debug/incremental");
        let b = base();
        let stuck = variant(&inc, "a-1", 100, b + HOUR);
        let next = variant(&inc, "b-2", 100, b + 2 * HOUR);
        let warm = variant(&inc, "c-3", 100, b + 3 * HOUR);
        // No file in it can be unlinked, so removing it fails and frees nothing, in any read order.
        let session = stuck.join("s-1");
        let _restore = [Writable(stuck.clone()), Writable(session.clone())];
        for d in [&stuck, &session] {
            fs::set_permissions(d, fs::Permissions::from_mode(0o555)).unwrap();
        }
        let r = enforce(t.path(), 250);
        assert!(r.over);
        assert_eq!(gone(&r), [(next.clone(), 100)]);
        assert_eq!((r.total, r.left), (300, 200));
        assert_eq!(r.errors.len(), 1, "{:?}", r.errors);
        assert!(r.errors[0].starts_with(&format!("could not remove {}", stuck.display())));
        assert!(stuck.exists() && !next.exists());
        assert!(warm.join("s-1/dep-graph.bin").exists());
        let out = lines(&r);
        assert_eq!(out.len(), 2);
        assert!(out[1].starts_with("warning: incremental state: could not remove"));
    }

    #[cfg(unix)]
    #[test]
    fn a_variant_whose_last_use_cannot_be_read_is_reported_and_kept() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let inc = t.path().join("debug/incremental");
        let b = base();
        let unread = variant(&inc, "a-0", 100, b);
        let old = variant(&inc, "b-1", 100, b + HOUR);
        let warm = variant(&inc, "c-2", 100, b + 2 * HOUR);
        // Its children cannot be listed, so neither its time nor its size can be read.
        let _restore = Writable(unread.clone());
        fs::set_permissions(&unread, fs::Permissions::from_mode(0o000)).unwrap();
        let r = enforce(t.path(), 150);
        assert!(r.over);
        assert_eq!(gone(&r), [(old.clone(), 100)]);
        assert_eq!((r.total, r.left), (200, 100));
        let unread_shown = unread.display().to_string();
        assert!(!r.errors.is_empty(), "{:?}", r.errors);
        assert!(
            r.errors
                .iter()
                .all(|e| e.starts_with("could not read") && e.contains(&unread_shown)),
            "{:?}",
            r.errors
        );
        assert!(fs::symlink_metadata(&unread).is_ok() && !old.exists());
        assert!(warm.join("s-1/dep-graph.bin").exists());
    }

    /// `old-1` is fresh only below its direct children, so it is unused; `fresh-2` and its
    /// `s-b` folder are old, but its direct `.lock` child is fresh, so it stays. The size limit
    /// then still measures what is left and removes it when it passes.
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
        assert!(enforce(t.path(), 200).over && !inc.join("fresh-2").exists() && inc.is_dir());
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
    fn the_default_size_limit_is_15_gib() {
        assert_eq!(DEFAULT_CAP_GIB, 15);
        assert_eq!(cap_bytes(None).0, Some(15 * GIB));
        assert_eq!(cap_bytes_or(None, GATE_CAP_GIB).0, Some(40 * GIB));
        assert_eq!(
            cap_bytes_or(Some(OsStr::new("9")), GATE_CAP_GIB).0,
            Some(9 * GIB)
        );
    }

    #[test]
    fn a_dry_run_removes_nothing_and_names_what_a_real_run_would() {
        let t = tempfile::tempdir().unwrap();
        let inc = t.path().join("debug/incremental");
        let b = base();
        let old = variant(&inc, "a-1", 100, b + HOUR);
        let warm = variant(&inc, "b-2", 100, b + 2 * HOUR);
        let profiles = crate::build_trim::profile_dirs(t.path());
        let r = enforce_with(&profiles, 150, &[], false);
        assert_eq!(gone(&r), [(old.clone(), 100)]);
        assert_eq!((r.total, r.left), (200, 100));
        assert!(old.join("s-1/dep-graph.bin").exists() && warm.exists());
        assert!(lines(&r)[0].contains("would remove 1 least recently used"));
        // A folder an age prune took is left out, so the rest is under the limit.
        let r = enforce_with(&profiles, 150, std::slice::from_ref(&old), false);
        assert_eq!((r.over, r.total), (false, 100));
        let p = prune_with(&profiles, MAX_AGE, b + 60 * HOUR, false);
        // The folder listing has no fixed order, so the paths are compared sorted.
        let mut pruned = p.paths.clone();
        pruned.sort();
        assert_eq!(
            (p.removed, p.bytes, pruned),
            (2, 200, vec![old.clone(), warm.clone()])
        );
        assert!(old.exists() && warm.exists());
        assert!(prune_lines(&p, 48)[0].starts_with("incremental state: would prune 2 folders"));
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
