//! A prune of the build output cargo leaves behind in a profile folder.
//!
//! Cargo never removes a unit's output once no build uses it. Every merge of main and every
//! change of feature set leaves a whole set in `<target>/<profile>/deps`, so a warm build folder
//! fills with dead object files. Cargo names each unit's outputs in `deps/`, `.fingerprint/` and
//! `build/` with one shared `-<16 hex digits>` suffix, so the entries group by that hash. A group
//! no build read or wrote for longer than the age limit is stale; removing it is safe, since the
//! next build that needs the unit simply builds it again.
//!
//! The default is a dry run that only reports. This never follows a symlink, never leaves the
//! profile folder, and reports every error instead of raising it.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Result, bail};

use crate::incremental_cap::{failed, gib, parse_whole};

/// The environment variable that sets the age limit, a whole number of hours; `0` turns it off.
pub const AGE_ENV: &str = "XTASK_OBJECT_MAX_AGE_HOURS";

/// The age limit when neither `--max-age-hours` nor [`AGE_ENV`] sets one: a day keeps every unit
/// the day's builds use, while the sets a merge or feature change left behind go.
pub const DEFAULT_MAX_AGE_HOURS: u64 = 24;

/// The ages the report sizes, so one dry run shows what each limit would free.
pub const SIZING_HOURS: [u64; 3] = [12, 24, 48];

/// How many of the largest stale units the report names.
const LARGEST: usize = 10;

/// The folders that hold a unit's entries, in the order a delete removes them: the fingerprint
/// goes first, so an interrupted run never leaves a fingerprint that claims outputs that are gone.
pub const FOLDERS: [&str; 3] = [".fingerprint", "build", "deps"];

/// Cargo's lock files in a profile folder. A build holds one of them for as long as it runs.
pub(crate) const LOCK_FILES: [&str; 3] =
    [".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"];

pub const USAGE: &str = "usage: cargo xtask object-prune <target-dir> [--profile debug] [--max-age-hours N] [--delete]\n\
    The default is a dry run. --delete removes stale units from .fingerprint, build and deps.\n\
    Every eligible unit older than the age limit is removed, even if the next build needs it. That build uses the compile cache and recompiles misses.\n\
    Standalone --delete does not require an idle lane; a recent fingerprint read protects its unit.";

/// Every entry of one unit hash across the three folders.
#[derive(Debug, PartialEq, Eq)]
pub struct Unit {
    pub hash: String,
    /// The crate name in the first entry's name: the package name when a fingerprint exists.
    pub name: String,
    /// The entries in removal order: `.fingerprint`, then `build`, then `deps`.
    pub entries: Vec<PathBuf>,
    pub bytes: u64,
    /// Latest use under the selected policy; only scoped idle pruning ignores fingerprint reads.
    pub newest: SystemTime,
    /// The latest time any file of the unit was written. A file's read time on the build volume
    /// moves only once after a write, so this, not `newest`, ranks units by how recent they are.
    pub written: SystemTime,
    /// An entry could not be read; such a unit is never stale, so it is always kept.
    pub unreadable: bool,
}

impl Unit {
    /// Whether no build read or wrote this unit for longer than `max_age` before `now`. A time
    /// after `now` is fresh: `duration_since` fails for it.
    pub fn unused_for(&self, max_age: Duration, now: SystemTime) -> bool {
        !self.unreadable
            && now
                .duration_since(self.newest)
                .is_ok_and(|age| age > max_age)
    }
}

/// What a scan of one profile folder found.
#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    pub max_age: Duration,
    pub now: SystemTime,
    /// One unit per hash, ordered by hash.
    pub units: Vec<Unit>,
    /// Entries with no unit hash in their name; they are never touched.
    pub no_hash: usize,
    pub(super) nested_unknown: usize,
    recognized_nested: bool,
    recognized_legacy: bool,
    /// Symlinks met, never followed, counted or removed.
    pub skipped: Vec<PathBuf>,
    /// Which of [`FOLDERS`] the profile folder does not have.
    pub missing: Vec<&'static str>,
    /// One line per entry or folder that could not be read.
    pub errors: Vec<String>,
}

impl Plan {
    pub(super) fn unrecognized_output_warning(&self) -> Option<&'static str> {
        match (self.recognized_legacy, self.recognized_nested) {
            (false, false) if self.no_hash > 0 => {
                Some("warning: build output present but no units recognized; unknown entries kept")
            }
            (true, false) if self.nested_unknown > 0 => Some(
                "warning: nested build output present but no nested units recognized; unknown entries kept",
            ),
            _ => None,
        }
    }

    /// The units a delete removes.
    pub fn stale(&self) -> impl Iterator<Item = &Unit> {
        self.units
            .iter()
            .filter(|u| u.unused_for(self.max_age, self.now))
    }
}

/// The sizes a plan answers.
#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    pub groups: usize,
    pub stale_groups: usize,
    pub bytes_total: u64,
    pub bytes_stale: u64,
    /// For each of [`SIZING_HOURS`], the bytes that age limit would find stale.
    pub sizing: Vec<(u64, u64)>,
    /// The largest stale units, largest first: crate name, hash, bytes.
    pub largest: Vec<(String, String, u64)>,
}

/// What one delete removed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pruned {
    pub removed: usize,
    pub bytes: u64,
    /// The hashes of units whose delete stopped part-way; what is left of each is kept.
    pub failed: Vec<String>,
    /// One line per entry that could not be removed.
    pub errors: Vec<String>,
}

/// The crate name and the unit hash in a cargo output name: the part before the first `.` must
/// end in `-` and 16 lowercase hex digits, as in `libfoo-0123456789abcdef.rlib`,
/// `foo-0123456789abcdef`, `foo-0123456789abcdef.dSYM` and
/// `foo-0123456789abcdef.<cgu>.rcgu.o`. Crate names hold no `.`, so the first one ends the stem.
pub fn unit_of(name: &str) -> Option<(&str, &str)> {
    let stem = name.split_once('.').map_or(name, |(stem, _)| stem);
    let (krate, hash) = stem.rsplit_once('-')?;
    (unit_hash(hash) && !krate.is_empty()).then_some((krate, hash))
}

pub(super) fn unit_hash(hash: &str) -> bool {
    hash.len() == 16
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Scans `profile`'s `.fingerprint/`, `build/` and `deps/` and groups their entries by unit
/// hash. `max_age` and `now` decide which units [`Plan::stale`] names. Nothing is changed.
pub fn plan(profile: &Path, max_age: Duration, now: SystemTime) -> Plan {
    plan_with_fingerprint_reads(profile, max_age, now, true, || Ok(())).unwrap_or_else(|err| {
        let mut out = empty_plan(max_age, now);
        out.errors
            .push(format!("could not plan {}: {err:#}", profile.display()));
        out
    })
}

fn empty_plan(max_age: Duration, now: SystemTime) -> Plan {
    Plan {
        max_age,
        now,
        units: Vec::new(),
        no_hash: 0,
        nested_unknown: 0,
        recognized_nested: false,
        recognized_legacy: false,
        skipped: Vec::new(),
        missing: Vec::new(),
        errors: Vec::new(),
    }
}

pub(super) fn plan_with_fingerprint_reads(
    profile: &Path,
    max_age: Duration,
    now: SystemTime,
    count_reads: bool,
    checkpoint: impl Fn() -> anyhow::Result<()>,
) -> anyhow::Result<Plan> {
    let mut out = empty_plan(max_age, now);
    let mut units = BTreeMap::new();
    for folder in FOLDERS {
        let dir = profile.join(folder);
        match fs::symlink_metadata(&dir) {
            Ok(m) if m.file_type().is_dir() => {}
            Ok(m) if m.file_type().is_symlink() => {
                out.skipped.push(dir);
                continue;
            }
            Ok(_) => {
                out.errors
                    .push(format!("{} is not a folder", dir.display()));
                continue;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                out.missing.push(folder);
                continue;
            }
            Err(e) => {
                out.errors.push(failed("read", &dir, e));
                continue;
            }
        }
        let children = match fs::read_dir(&dir) {
            Ok(it) => it,
            Err(e) => {
                out.errors.push(failed("read", &dir, e));
                continue;
            }
        };
        for child in children {
            let progress = checkpoint().and_then(|()| match child {
                Ok(c) if folder == "build" && is_real_dir(&c.path()) => {
                    add_build_entry(&mut units, &mut out, c.path(), count_reads, &checkpoint)
                }
                Ok(c) => add_entry(
                    &mut units,
                    &mut out,
                    c.path(),
                    !count_reads && folder == ".fingerprint",
                    &checkpoint,
                ),
                Err(e) => {
                    out.errors.push(failed("read", &dir, e));
                    Ok(())
                }
            });
            if let Err(stop) = progress {
                // Do not turn a scan error already observed into a time-bound skip.
                if out.errors.is_empty() {
                    return Err(stop);
                }
                return Ok(out);
            }
        }
    }
    out.units = units.into_values().collect();
    Ok(out)
}

/// A hash-shaped child can be a unit even when its package name ends in a legacy hash.
/// Never hand the package directory to deletion in that case.
fn add_build_entry(
    units: &mut BTreeMap<String, Unit>,
    out: &mut Plan,
    path: PathBuf,
    count_reads: bool,
    checkpoint: &impl Fn() -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let package = path.file_name().and_then(OsStr::to_str).unwrap_or("");
    let mut nested = false;
    let mut unknown = 0;
    let unreadable_part = |units: &mut BTreeMap<String, Unit>, out: &mut Plan, error| {
        out.errors.push(failed("read", &path, error));
        if let Some((name, hash)) = unit_of(package) {
            planned_unit(units, name, hash).unreadable = true;
        }
    };
    let children = match fs::read_dir(&path) {
        Ok(it) => it,
        Err(e) => {
            unreadable_part(units, out, e);
            return Ok(());
        }
    };
    for child in children {
        checkpoint()?;
        let child = match child {
            Ok(c) => c,
            Err(e) => {
                unreadable_part(units, out, e);
                return Ok(());
            }
        };
        let basename = child.file_name();
        let Some(hash) = basename.to_str().filter(|s| unit_hash(s)) else {
            unknown += 1;
            continue;
        };
        nested = true;
        let dir = child.path();
        let meta = match fs::symlink_metadata(&dir) {
            Ok(meta) => meta,
            Err(err) => {
                out.errors.push(failed("read", &dir, err));
                planned_unit(units, package, hash).unreadable = true;
                continue;
            }
        };
        if !package.is_empty()
            && meta.is_dir()
            && is_real_dir(&dir.join("fingerprint"))
            && is_real_dir(&dir.join("out"))
        {
            out.recognized_nested = true;
            let fp = dir.join("fingerprint");
            record_entry(
                units,
                out,
                &dir,
                &meta,
                (package, hash),
                (!count_reads).then_some(fp.as_path()),
                checkpoint,
            )?;
        } else if !meta.is_dir() || !empty_output_placeholder(&dir) {
            unknown += 1;
        }
    }
    if nested {
        out.no_hash += unknown;
        out.nested_unknown += unknown;
        Ok(())
    } else {
        add_entry(units, out, path, false, checkpoint)
    }
}

// Cargo can create just an empty out/ for a unit it never prepares. Leave it
// alone. Any other entry, link or failed read keeps the folder unknown.
fn empty_output_placeholder(dir: &Path) -> bool {
    let Ok(mut entries) = fs::read_dir(dir) else {
        return false;
    };
    let Some(Ok(entry)) = entries.next() else {
        return false;
    };
    entry.file_name() == "out"
        && entries.next().is_none()
        && is_real_dir(&entry.path())
        && fs::read_dir(entry.path()).is_ok_and(|mut children| children.next().is_none())
}

/// Adds one folder entry to the unit its name's hash names. A symlink is skipped; a name with no
/// hash is only counted.
fn add_entry(
    units: &mut BTreeMap<String, Unit>,
    out: &mut Plan,
    path: PathBuf,
    fingerprint: bool,
    checkpoint: &impl Fn() -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let meta = match fs::symlink_metadata(&path) {
        Ok(m) => m,
        Err(e) => {
            out.errors.push(failed("read", &path, e));
            return Ok(());
        }
    };
    if meta.file_type().is_symlink() {
        out.skipped.push(path);
        return Ok(());
    }
    let Some((name, hash)) = path.file_name().and_then(OsStr::to_str).and_then(unit_of) else {
        out.no_hash += 1;
        return Ok(());
    };
    out.recognized_legacy = true;
    record_entry(
        units,
        out,
        &path,
        &meta,
        (name, hash),
        fingerprint.then_some(path.as_path()),
        checkpoint,
    )
}

fn planned_unit<'a>(units: &'a mut BTreeMap<String, Unit>, name: &str, hash: &str) -> &'a mut Unit {
    units.entry(hash.to_owned()).or_insert_with(|| Unit {
        hash: hash.to_owned(),
        name: name.to_owned(),
        entries: Vec::new(),
        bytes: 0,
        newest: SystemTime::UNIX_EPOCH,
        written: SystemTime::UNIX_EPOCH,
        unreadable: false,
    })
}

fn record_entry(
    units: &mut BTreeMap<String, Unit>,
    out: &mut Plan,
    path: &Path,
    meta: &fs::Metadata,
    (name, hash): (&str, &str),
    ignore_reads_under: Option<&Path>,
    checkpoint: &impl Fn() -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let unit = planned_unit(units, name, hash);
    match scan_entry(path, meta, ignore_reads_under, checkpoint) {
        Ok(scan) => {
            unit.bytes += scan.bytes;
            unit.newest = unit.newest.max(scan.newest);
            unit.written = unit.written.max(scan.written);
            out.skipped.extend(scan.links);
        }
        Err(e) => {
            let io = e.downcast::<std::io::Error>()?;
            unit.unreadable = true;
            out.errors.push(failed("read", path, io));
        }
    }
    unit.entries.push(path.to_owned());
    Ok(())
}

/// What one entry holds.
struct Scan {
    bytes: u64,
    /// The latest read or write of any file in it; the epoch when it holds no file.
    newest: SystemTime,
    /// The latest write of any file in it; the epoch when it holds no file.
    written: SystemTime,
    /// Symlinks inside it, neither followed nor counted.
    links: Vec<PathBuf>,
}

/// Sizes the entry `path` and finds its latest use, walking a folder without following a
/// symlink. Only files' times count: listing a folder, as this walk does, moves the folder's own
/// access time, so folder times would make every dry run look like a use.
fn scan_entry(
    path: &Path,
    meta: &fs::Metadata,
    ignore_reads_under: Option<&Path>,
    checkpoint: &impl Fn() -> anyhow::Result<()>,
) -> anyhow::Result<Scan> {
    let mut scan = Scan {
        bytes: 0,
        newest: SystemTime::UNIX_EPOCH,
        written: SystemTime::UNIX_EPOCH,
        links: Vec::new(),
    };
    let used = |file: &Path, metadata: &fs::Metadata| {
        if ignore_reads_under.is_some_and(|fp| file.starts_with(fp)) {
            metadata.modified()
        } else {
            last_use(metadata)
        }
    };
    if !meta.file_type().is_dir() {
        scan.bytes = meta.len();
        scan.newest = used(path, meta)?;
        scan.written = meta.modified()?;
        return Ok(scan);
    }
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        checkpoint()?;
        for child in fs::read_dir(&dir)? {
            let child = child?.path();
            checkpoint()?;
            let m = fs::symlink_metadata(&child)?;
            let kind = m.file_type();
            if kind.is_symlink() {
                scan.links.push(child);
            } else if kind.is_dir() {
                stack.push(child);
            } else {
                scan.bytes += m.len();
                scan.newest = scan.newest.max(used(&child, &m)?);
                scan.written = scan.written.max(m.modified()?);
            }
        }
    }
    Ok(scan)
}

/// The later of a file's access and modify times. Cargo reads a fingerprint and rustc reads a
/// dependency's `.rmeta` on every build that uses the unit, so the access time marks a use the
/// modify time misses.
fn last_use(m: &fs::Metadata) -> std::io::Result<SystemTime> {
    let modified = m.modified()?;
    Ok(m.accessed().map_or(modified, |a| a.max(modified)))
}

/// The sizes `plan` answers, including what each of [`SIZING_HOURS`] would find stale.
pub fn report(plan: &Plan) -> Report {
    let stale: Vec<&Unit> = plan.stale().collect();
    let sizing = SIZING_HOURS
        .iter()
        .map(|&h| {
            let age = Duration::from_secs(h * 3600);
            let bytes = plan
                .units
                .iter()
                .filter(|u| u.unused_for(age, plan.now))
                .map(|u| u.bytes)
                .sum();
            (h, bytes)
        })
        .collect();
    let mut largest: Vec<(String, String, u64)> = stale
        .iter()
        .map(|u| (u.name.clone(), u.hash.clone(), u.bytes))
        .collect();
    largest.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
    largest.truncate(LARGEST);
    Report {
        groups: plan.units.len(),
        stale_groups: stale.len(),
        bytes_total: plan.units.iter().map(|u| u.bytes).sum(),
        bytes_stale: stale.iter().map(|u| u.bytes).sum(),
        sizing,
        largest,
    }
}

/// Removes every entry of each stale unit in `plan`, in the order its entries hold.
pub fn delete(plan: &Plan) -> Pruned {
    delete_units(plan.stale())
}

/// Removes every entry of each of `units`, in the order its entries hold. A unit whose delete
/// fails stops there, so a fingerprint that could not go keeps its outputs too.
pub(crate) fn delete_units<'a>(units: impl IntoIterator<Item = &'a Unit>) -> Pruned {
    let mut out = Pruned::default();
    for unit in units {
        let mut ok = true;
        for entry in &unit.entries {
            if let Err(e) = remove_entry(entry) {
                out.errors.push(failed("remove", entry, e));
                ok = false;
                break;
            }
        }
        if ok {
            (out.removed, out.bytes) = (out.removed + 1, out.bytes + unit.bytes);
        } else {
            out.failed.push(unit.hash.clone());
        }
    }
    out
}

/// Removes one entry. A folder goes whole; a symlink is never removed through, and one that
/// replaced a planned entry since the scan is an error.
fn remove_entry(path: &Path) -> std::io::Result<()> {
    let kind = fs::symlink_metadata(path)?.file_type();
    if kind.is_symlink() {
        return Err(std::io::Error::other("became a symlink after the scan"));
    }
    if kind.is_dir() {
        fs::remove_dir_all(path)?;
        if let Some(package) = path.parent().filter(|p| {
            path.file_name()
                .and_then(OsStr::to_str)
                .is_some_and(unit_hash)
                && p.parent().and_then(Path::file_name) == Some(OsStr::new("build"))
        }) {
            // Only rmdir: a sibling, including one created since planning, keeps the parent.
            match fs::remove_dir(package) {
                Err(err)
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::DirectoryNotEmpty | std::io::ErrorKind::NotFound
                    ) => {}
                result => result?,
            }
        }
        Ok(())
    } else {
        fs::remove_file(path)
    }
}

/// The plain lines a plan prints: the counts, the sizing, the largest stale units, then one line
/// per skipped symlink, missing folder and error.
pub fn lines(plan: &Plan, hours: u64) -> Vec<String> {
    let r = report(plan);
    let mut out = vec![
        format!(
            "object files: {} units, {} unused for over {hours} hours",
            r.groups, r.stale_groups
        ),
        format!(
            "object files: {} GiB in all, {} GiB stale",
            gib(r.bytes_total),
            gib(r.bytes_stale)
        ),
    ];
    let sizing: Vec<String> = r
        .sizing
        .iter()
        .map(|(h, b)| format!("{h} hours {} GiB", gib(*b)))
        .collect();
    out.push(format!("object files: stale at {}", sizing.join(", ")));
    for (name, hash, bytes) in &r.largest {
        out.push(format!(
            "object files: stale {name}-{hash} {} GiB",
            gib(*bytes)
        ));
    }
    if let Some(warning) = plan.unrecognized_output_warning() {
        out.push(warning.to_owned());
    }
    if plan.no_hash > 0 {
        let n = plan.no_hash;
        out.push(format!("object files: kept {n} entries with no unit hash"));
    }
    for m in &plan.missing {
        out.push(format!("object files: no {m} folder"));
    }
    for s in &plan.skipped {
        out.push(format!(
            "warning: object files: skipped symlink {}",
            s.display()
        ));
    }
    for e in &plan.errors {
        out.push(format!("warning: object files: {e}"));
    }
    out
}

/// The plain lines a delete prints: one summary line, then one line per failed unit and error.
pub fn prune_lines(p: &Pruned) -> Vec<String> {
    let mut out = vec![format!(
        "object files: removed {} units, {} GiB",
        p.removed,
        gib(p.bytes)
    )];
    for h in &p.failed {
        out.push(format!(
            "warning: object files: unit {h} removed only in part"
        ));
    }
    for e in &p.errors {
        out.push(format!("warning: object files: {e}"));
    }
    out
}

/// The age limit in hours: `--max-age-hours` when given, else [`AGE_ENV`]'s value `env`, else the
/// default. `None` when it is `0` (off). The second value is a warning for an unparsable `env`.
pub fn max_age_hours(cli: Option<u64>, env: Option<&OsStr>) -> (Option<u64>, Option<String>) {
    match cli {
        Some(0) => (None, None),
        Some(n) => (Some(n), None),
        None => parse_whole(env, AGE_ENV, DEFAULT_MAX_AGE_HOURS, "hours"),
    }
}

/// The parsed command line.
#[derive(Debug, PartialEq, Eq)]
struct Args {
    target: PathBuf,
    profile: String,
    hours: Option<u64>,
    delete: bool,
}

fn parse_args(args: &[String]) -> Result<Args> {
    let mut target = None;
    let mut profile = "debug".to_owned();
    let (mut hours, mut delete) = (None, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--delete" => delete = true,
            "--profile" => match it.next() {
                Some(p) => profile = p.clone(),
                None => bail!("--profile needs a name\n{USAGE}"),
            },
            "--max-age-hours" => match it.next().and_then(|v| v.trim().parse::<u64>().ok()) {
                Some(n) => hours = Some(n),
                None => bail!("--max-age-hours needs a whole number of hours\n{USAGE}"),
            },
            flag if flag.starts_with("--") => bail!("unknown flag {flag}\n{USAGE}"),
            path if target.is_none() => target = Some(PathBuf::from(path)),
            extra => bail!("one target dir only, not also {extra}\n{USAGE}"),
        }
    }
    let Some(target) = target else {
        bail!("a target dir is needed\n{USAGE}");
    };
    let mut parts = Path::new(&profile).components();
    if !matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    ) {
        bail!("--profile must be one folder name, not {profile:?}\n{USAGE}");
    }
    Ok(Args {
        target,
        profile,
        hours,
        delete,
    })
}

/// The error of [`hold_cargo_locks`] when a cargo build holds a lock, so a caller can tell "busy"
/// from "could not take the locks".
#[derive(Debug)]
pub(crate) struct LockHeld(pub(crate) PathBuf);

impl std::fmt::Display for LockHeld {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} is locked: a cargo build is using this folder; run again when it ends",
            self.0.display()
        )
    }
}

impl std::error::Error for LockHeld {}

/// Takes every cargo lock file in `profile`. With `create`, the ones that do not exist yet are
/// made, so no build starts while units go, even one that would make its lock file first; a dry
/// run, which removes nothing, passes `false` and holds only the lock files that exist, so it
/// leaves no file behind. A lock another process holds means a build is running: that refuses
/// the whole run. A lock path that is a symlink refuses the run too: opening it would follow the
/// link, and with `create` make a file wherever it points. The locks last as long as the
/// returned files.
pub(crate) fn hold_cargo_locks(profile: &Path, create: bool) -> Result<Vec<fs::File>> {
    let mut held = Vec::new();
    for name in LOCK_FILES {
        let path = profile.join(name);
        if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
            bail!(
                "{} is a symlink, never cargo's lock file; nothing in this folder is touched",
                path.display()
            );
        }
        let opened = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(create)
            .truncate(false)
            .open(&path);
        let file = match opened {
            Ok(f) => f,
            Err(e) if !create && e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => bail!("{}", failed("open", &path, e)),
        };
        match file.try_lock() {
            Ok(()) => held.push(file),
            Err(fs::TryLockError::WouldBlock) => return Err(LockHeld(path).into()),
            Err(fs::TryLockError::Error(e)) => bail!("{}", failed("lock", &path, e)),
        }
    }
    Ok(held)
}

/// Whether `path` is a directory itself, not a symlink to one.
pub(crate) fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_dir())
}

/// `cargo xtask object-prune`: prints the plan for `<target-dir>/<profile>`, and removes its
/// stale units only with `--delete`.
pub fn run(args: &[String]) -> Result<()> {
    if matches!(args, [flag] if flag == "--help" || flag == "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    let args = parse_args(args)?;
    if !is_real_dir(&args.target) {
        bail!(
            "{} is not an existing folder (a symlink is refused)",
            args.target.display()
        );
    }
    let profile = args.target.join(&args.profile);
    if !is_real_dir(&profile) {
        bail!(
            "{} has no {} folder (a symlink is refused)",
            args.target.display(),
            args.profile
        );
    }
    let (hours, warning) = max_age_hours(args.hours, std::env::var_os(AGE_ENV).as_deref());
    if let Some(w) = warning {
        eprintln!("{w}");
    }
    let Some(hours) = hours else {
        println!("object files: prune off (age limit 0)");
        return Ok(());
    };
    let _locks = hold_cargo_locks(&profile, args.delete)?;
    let max_age = Duration::from_secs(hours.saturating_mul(3600));
    let plan = plan(&profile, max_age, SystemTime::now());
    for line in lines(&plan, hours) {
        println!("{line}");
    }
    if args.delete {
        for line in prune_lines(&delete(&plan)) {
            println!("{line}");
        }
    } else {
        println!("object files: dry run, nothing removed; --delete removes the stale units");
    }
    Ok(())
}

#[cfg(test)]
mod tests;
