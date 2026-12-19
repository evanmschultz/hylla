//! Two limits that keep a build folder's size steady while its builds stay warm.
//!
//! Cargo never removes saved compile state or a unit's old output once no build uses it, so a
//! warm build folder grows with every merge of main and every change of feature set. Two limits
//! hold it:
//!
//! - The saved-compile-state limit ([`crate::incremental_cap`]) on each
//!   `<profile>/incremental`.
//! - The build-output limit here, on each profile folder's `deps/`, `.fingerprint/` and `build/`.
//!
//! The build-output limit works on units: the entries that share one 16-hex hash in their names,
//! grouped as [`crate::object_prune`] groups them. Cargo gives a unit a new hash when its
//! dependencies' hashes change, so a merge of main that moves one dependency gives every unit above
//! it a new hash, and the old units stay. Units are therefore grouped by the records cargo keeps in
//! `.fingerprint/<package>-<hash>/<record>.json`, less the parts such a merge changes (the
//! dependencies, the local files, the compiler): one group is one package's one target, built in
//! one mode, profile and feature set from one source path. Each group keeps its newest K units by
//! the newest write of any of their files; an older unit stays too while a unit that stays was
//! built on it, as those records name, found by the fingerprint hash cargo stored for it, in the
//! same profile folder or, for a cross build's `<target>/<profile>`, in the host's `<profile>`.
//! Never by read time, never by age alone: a file's read time on the build volume moves only once
//! after a write. K applies to the current layout. A unit with only a fingerprint (a doc
//! build) is ranked in its own group like any other.
//!
//! Once a complete nested unit proves this profile has switched layouts, retire recognized
//! legacy units outside K. Keep later legacy writes, fresh units and dependencies. No evidence
//! crosses profile boundaries. Cargo 1.100 changed intermediate output (Cargo Book, Build Cache).
//!
//! A unit is removed whole or kept whole. An entry with no unit hash, a unit of a shape this does
//! not know, an example before the switch, and a unit whose records or stored hashes cannot be
//! read are kept, never ranked. Hashed example files join only a proven retiring legacy unit. Such
//! a unit whose records can be read still keeps what it was built on; the others keep nothing, and
//! what they were built on stays only by its own rank. An empty or missing stored hash is no
//! unreadable one: cargo empties it before it rebuilds the unit and reads a missing one as dirty,
//! so that unit is ranked like any other, and no unit finds it by a hash. Cargo's build-folder
//! layout is not a stable interface, so an unknown shape is always kept, never guessed at. Everything runs under cargo's own locks on every profile folder; a folder a build
//! holds is skipped with a line that says so. Only a folder that holds cargo's
//! `.rustc_info.json` is trimmed, so a parent folder never pulls in the build folders below it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Result, bail};
use serde_json::Value;

use crate::incremental_cap::{self, gib, parse_whole};
use crate::object_prune::{self, Unit, hold_cargo_locks, is_real_dir, unit_of};

/// The environment variable that sets K, how many units of one group the build-output limit
/// keeps; `0` turns the limit off.
pub const KEEP_ENV: &str = "XTASK_OBJECT_KEEP_PER_CRATE";

/// K when [`KEEP_ENV`] is unset or unparsable: the unit a build uses now, plus two others a
/// change of a dependency on another branch may need again.
pub const DEFAULT_KEEP: u64 = 3;

/// The file cargo writes at the top of every build folder it builds in.
pub const BUILD_FOLDER_MARK: &str = ".rustc_info.json";

/// How many of the largest units to remove the report names, per profile folder.
const LARGEST: usize = 5;

pub const USAGE: &str =
    "usage: cargo xtask build-trim <build folder> [--archive-units FILE] [--delete]
--archive-units keeps the hosted archive build's observed debug units instead of applying limits.
The saved-state size limit is the gate's 40 GiB when this runs in the gate's checkout, whatever
folder it trims, and 15 GiB elsewhere; XTASK_INCREMENTAL_CAP_GIB sets it.";

/// Whether one `deps/` entry is of a shape cargo makes: `is_dir` says whether it is a folder.
fn known_deps_entry(name: &str, is_dir: bool) -> bool {
    let Some((_, ext)) = name.split_once('.') else {
        // A test, bench or binary executable.
        return !is_dir;
    };
    let first = ext.split('.').next().unwrap_or(ext);
    let last = ext.rsplit('.').next().unwrap_or(ext);
    if is_dir {
        // Debug info of an executable or a dynamic library, on macOS.
        return last == "dSYM";
    }
    // Rustc's note of a long type name, `<crate>-<hash>.long-type-<n>.txt`, left by a failed
    // compile.
    let long_type = first
        .strip_prefix("long-type-")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    if long_type && last == "txt" {
        return true;
    }
    matches!(
        first,
        "rlib" | "a" | "lib" | "rmeta" | "dylib" | "so" | "dll" | "exe" | "d" | "pdb"
    ) || last == "o"
}

/// The unit's fingerprint folder, when it has one, and why its shape is unknown, when it is.
fn shape(unit: &Unit) -> (Option<PathBuf>, Option<String>) {
    let (mut fingerprint, mut unknown) = (None, None);
    for entry in &unit.entries {
        let folder = entry
            .parent()
            .and_then(Path::file_name)
            .and_then(OsStr::to_str)
            .unwrap_or_default();
        let file = entry
            .file_name()
            .and_then(OsStr::to_str)
            .unwrap_or_default();
        let is_dir = is_real_dir(entry);
        let nested = entry
            .parent()
            .and_then(Path::parent)
            .and_then(Path::file_name)
            == Some(OsStr::new("build"))
            && object_prune::unit_hash(file);
        if nested {
            let fp = entry.join("fingerprint");
            if is_dir && is_real_dir(&fp) && fingerprint.is_none() {
                fingerprint = Some(fp);
            } else {
                unknown.get_or_insert_with(|| {
                    format!("{} has an ambiguous fingerprint", entry.display())
                });
            }
            continue;
        }
        match folder {
            ".fingerprint" if is_dir && fingerprint.is_none() => fingerprint = Some(entry.clone()),
            "build" if is_dir => {}
            "deps" if known_deps_entry(file, is_dir) => {}
            _ => {
                unknown.get_or_insert_with(|| format!("{} has an unknown shape", entry.display()));
            }
        }
    }
    if fingerprint.is_none() {
        unknown.get_or_insert_with(|| format!("unit {} has no fingerprint folder", unit.hash));
    }
    (fingerprint, unknown)
}

/// Only legacy examples lack their output inside the unit. Nested units include it in `out/`.
fn names_example(stem: &str) -> bool {
    stem.strip_prefix("test-")
        .unwrap_or(stem)
        .starts_with("example-")
}

/// What cargo's fingerprint records say of one unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    /// The package, from the fingerprint folder's name.
    pub package: String,
    /// The records' names, as `lib-serde` or `test-integration-test-cli`, joined by `+`.
    pub label: String,
    /// The records less their dependencies, local files and compiler: units with the same group
    /// are builds of one target in one mode, profile and feature set, from one source path.
    pub group: String,
    /// The fingerprint hashes cargo stored for this unit, one per record.
    pub own: Vec<u64>,
    /// The fingerprint hashes of the units this one was built on.
    pub deps: Vec<u64>,
}

/// A fingerprint hash as cargo stores it in the record's plain file: the hex of its
/// little-endian bytes.
pub fn stored_hash(text: &str) -> Option<u64> {
    let text = text.trim();
    (text.len() == 16)
        .then(|| u64::from_str_radix(text, 16).ok())
        .flatten()
        .map(u64::swap_bytes)
}

/// A trim inspection is not a Cargo use. Restore only atime on the descriptor read,
/// including after a decoding error; never set timestamps by reopening the path.
fn read_fingerprint(path: &Path) -> std::io::Result<String> {
    use std::io::{self, Read as _};
    let mut options = fs::File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        options.custom_flags(0x00200000).access_mode(0x80000100); // OPEN_REPARSE_POINT; GENERIC_READ | FILE_WRITE_ATTRIBUTES
    }
    let mut file = options.open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::other("not a fingerprint file"));
    }
    let before = meta.accessed()?;
    let mut text = String::new();
    let read = file.read_to_string(&mut text);
    if file.metadata()?.accessed()? != before {
        file.set_times(fs::FileTimes::new().set_accessed(before))?;
    }
    read.map(|_| text)
}

/// Reads the records in the fingerprint folder `fingerprint`, or says why they cannot be read. A
/// stored hash that is empty or missing gives the unit no hash of its own: cargo empties it before
/// it rebuilds the unit and reads a missing one as dirty, so no unit was built on that hash. A
/// stored hash that is there but cannot be read makes the unit unreadable.
pub fn identity(fingerprint: &Path) -> Result<Identity, String> {
    let shown = fingerprint.display();
    let name = fingerprint
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or_default();
    let package = if name == "fingerprint" {
        fingerprint
            .parent()
            .filter(|p| {
                p.file_name()
                    .and_then(OsStr::to_str)
                    .is_some_and(object_prune::unit_hash)
            })
            .and_then(Path::parent)
            .and_then(Path::file_name)
            .and_then(OsStr::to_str)
    } else {
        unit_of(name).map(|(package, _)| package)
    };
    let Some(package) = package else {
        return Err(format!("{shown} has no unit hash"));
    };
    let list = fs::read_dir(fingerprint).map_err(|e| format!("could not read {shown}: {e}"))?;
    let mut records: Vec<String> = list
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().into_string().ok()?;
            let stem = n.strip_suffix(".json")?.to_owned();
            e.file_type().is_ok_and(|t| t.is_file()).then_some(stem)
        })
        .collect();
    records.sort();
    if records.is_empty() {
        return Err(format!("{shown} holds no fingerprint record"));
    }
    let mut id = Identity {
        package: package.to_owned(),
        label: records.join("+"),
        group: String::new(),
        own: Vec::new(),
        deps: Vec::new(),
    };
    for stem in &records {
        let path = fingerprint.join(format!("{stem}.json"));
        let text = read_fingerprint(&path)
            .map_err(|e| format!("could not read {}: {e}", path.display()))?;
        let mut value: Value = serde_json::from_str(&text)
            .map_err(|e| format!("{} is no record this knows: {e}", path.display()))?;
        let unknown = || format!("{} is no record this knows", path.display());
        let record = value.as_object_mut().ok_or_else(unknown)?;
        // Each dependency is [package hash, name, public, fingerprint hash].
        let deps = record.remove("deps").ok_or_else(unknown)?;
        for dep in deps.as_array().ok_or_else(unknown)? {
            let hash = dep
                .as_array()
                .and_then(|d| d.get(3))
                .and_then(Value::as_u64);
            id.deps.push(hash.ok_or_else(unknown)?);
        }
        record.remove("local");
        record.remove("rustc");
        id.group.push_str(stem);
        id.group.push_str(&value.to_string());
        id.group.push('\n');
        let stored = fingerprint.join(stem);
        let text = match read_fingerprint(&stored) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("could not read {}: {e}", stored.display())),
        };
        if text.is_empty() {
            continue;
        }
        let own = stored_hash(&text).ok_or_else(|| {
            format!(
                "{} holds no fingerprint hash this can read",
                stored.display()
            )
        })?;
        id.own.push(own);
    }
    Ok(id)
}

/// One unit the build-output limit removes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removal {
    pub hash: String,
    pub package: String,
    pub label: String,
}

/// One profile folder's units, sorted into what the build-output limit keeps and removes.
#[derive(Debug)]
pub struct OutputPlan {
    migration: Migration,
    pub keep: usize,
    pub scan: object_prune::Plan,
    /// The units to remove, oldest write first within each group. The name is read before a
    /// delete, which it outlasts.
    pub remove: Vec<Removal>,
    /// How many groups the ranked units fall in.
    pub groups: usize,
    /// Older units kept because a unit that stays was built on them.
    pub needed: usize,
    /// Older units kept because they were written at or after the run's start.
    pub fresh: usize,
    /// Why each unit of unknown shape, of a legacy example or of unreadable records is so: kept and
    /// never ranked. One whose records can be read keeps what it was built on.
    pub unknown: Vec<String>,
    /// Units an entry of which could not be read: kept, never ranked, and keeping nothing they
    /// were built on.
    pub unreadable: usize,
}

impl OutputPlan {
    /// The units the plan removes.
    pub fn removed_units(&self) -> impl Iterator<Item = &Unit> {
        let gone: HashSet<&str> = self.remove.iter().map(|r| r.hash.as_str()).collect();
        self.scan
            .units
            .iter()
            .filter(move |u| gone.contains(u.hash.as_str()))
    }
}

/// One profile folder's units, ranked in their groups, before the walk over what the kept units
/// were built on.
struct Ranked {
    migration: Migration,
    scan: object_prune::Plan,
    /// The records of each ranked unit, and of each kept unranked one whose records can be read,
    /// by unit hash.
    ids: HashMap<String, Identity>,
    /// Each stored fingerprint hash and every ranked unit that stored it: the runs of one build
    /// script for two dependents can store the same hash.
    by_hash: HashMap<u64, Vec<String>>,
    kept: HashSet<String>,
    /// The ranked units neither the rank nor the run's start keeps, oldest write first within
    /// each group.
    older: Vec<String>,
    groups: usize,
    fresh: usize,
    unknown: Vec<String>,
    unreadable: usize,
}

#[derive(Debug, Default)]
struct Migration {
    candidates: HashSet<String>,
    later: usize,
}

/// The scan groups by hash alone. A matching hash cannot authorize a different package's
/// script directory, a suffixed fingerprint, or a mixture of nested and flat entries.
fn proven_legacy(profile: &Path, unit: &Unit, id: &Identity) -> bool {
    let name = format!("{}-{}", id.package, unit.hash);
    let fingerprint = profile.join(".fingerprint").join(&name);
    let script = profile.join("build").join(name);
    let deps = profile.join("deps");
    !id.own.is_empty()
        && unit.entries.contains(&fingerprint)
        && unit.entries.iter().all(|entry| {
            entry == &fingerprint || entry == &script || entry.parent() == Some(deps.as_path())
        })
}

/// Only for an identified legacy example. Include its hashed files in the same timestamp,
/// size and removal decision. Never descend into `examples` through a link or remove a folder.
fn include_example_outputs(profile: &Path, unit: &mut Unit, id: &Identity) -> std::io::Result<()> {
    let dir = profile.join("examples");
    match dir.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Ok(m) if m.is_dir() => {}
        Ok(_) => return Err(std::io::Error::other("examples is not a real directory")),
        Err(e) => return Err(e),
    }
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let Some(file) = path.file_name().and_then(OsStr::to_str) else {
            continue;
        };
        let Some((name, hash)) = unit_of(file) else {
            continue;
        };
        if hash != unit.hash
            || !id.label.split('+').any(|record| {
                let stem = record.strip_prefix("test-").unwrap_or(record);
                stem.strip_prefix("example-").is_some_and(|target| {
                    name == target || name.strip_prefix("lib") == Some(target)
                })
            })
        {
            continue;
        }
        let meta = path.symlink_metadata()?;
        if !meta.is_file() || !known_deps_entry(file, false) {
            return Err(std::io::Error::other(format!(
                "unexpected example output {}",
                path.display()
            )));
        }
        unit.written = unit.written.max(meta.modified()?);
        unit.bytes += meta.len();
        unit.entries.push(path);
    }
    Ok(())
}

/// A skipped link can be an entry itself (absent from `unit.entries`) or inside one.
/// Only the first component below a legacy folder, or the nested hash, identifies a unit.
fn linked_hash<'a>(profile: &Path, link: &'a Path) -> Option<&'a str> {
    let mut parts = link.strip_prefix(profile).ok()?.iter();
    let folder = parts.next()?;
    let entry = parts.next()?.to_str()?;
    if folder == "build"
        && let Some(hash) = parts
            .next()
            .and_then(OsStr::to_str)
            .filter(|h| object_prune::unit_hash(h))
    {
        return Some(hash);
    }
    unit_of(entry).map(|(_, hash)| hash)
}

/// Ranks the units of `profile` in their groups: keeps the `keep` units of each written last and
/// every unit written at or after `fresh_since`. A unit of unknown shape, of a pre-switch example or of
/// unreadable records is kept, unranked; one whose records can be read is still walked from.
/// Nothing is changed.
fn rank(profile: &Path, keep: usize, fresh_since: Option<SystemTime>) -> Ranked {
    // The age is unused here; only the grouping and the times of the scan are.
    let mut scan = object_prune::plan(profile, Duration::MAX, SystemTime::now());
    let mut ids = HashMap::new();
    let mut kept = HashSet::new();
    let mut groups: BTreeMap<(String, String), Vec<&Unit>> = BTreeMap::new();
    let (mut unknown, mut unreadable) = (Vec::new(), 0);
    let linked: HashSet<_> = scan
        .skipped
        .iter()
        .filter_map(|link| linked_hash(profile, link))
        .collect();
    let mut first_nested = None;
    let mut legacy = Vec::new();
    let mut migration = Migration::default();
    let (mut fresh, mut older) = (0, Vec::new());
    for unit in &mut scan.units {
        if unit.unreadable {
            unreadable += 1;
            kept.insert(unit.hash.clone());
            continue;
        }
        let (fingerprint, odd) = shape(unit);
        let Some(fp) = fingerprint else {
            unknown.push(odd.unwrap_or_default());
            kept.insert(unit.hash.clone());
            continue;
        };
        let id = match identity(&fp) {
            Ok(id) => id,
            Err(why) => {
                unknown.push(odd.unwrap_or(why));
                kept.insert(unit.hash.clone());
                continue;
            }
        };
        let hash = unit.hash.clone();
        let nested = fp.ends_with("fingerprint");
        if let Some(why) = odd {
            unknown.push(why);
            kept.insert(unit.hash.clone());
        } else if nested && (linked.contains(unit.hash.as_str()) || unit.entries.len() != 1) {
            unknown.push(format!("{} has linked or mixed output", fp.display()));
            kept.insert(unit.hash.clone());
        } else if nested {
            if scan.errors.is_empty() && !id.own.is_empty() {
                first_nested =
                    Some(first_nested.map_or(unit.written, |t: SystemTime| t.min(unit.written)));
            }
            groups
                .entry((id.package.clone(), id.group.clone()))
                .or_default()
                .push(unit);
        } else {
            legacy.push((unit, fp));
        }
        // Even an unranked unit keeps the dependencies named by its readable records.
        ids.insert(hash, id);
    }
    for (unit, fp) in legacy {
        let id = &ids[&unit.hash];
        if let Some(first) = first_nested {
            if linked.contains(unit.hash.as_str()) || !proven_legacy(profile, unit, id) {
                unknown.push(format!("{} is not a complete legacy unit", fp.display()));
            } else if id.label.split('+').any(names_example)
                && let Err(e) = include_example_outputs(profile, unit, id)
            {
                unknown.push(format!("{}: {e}", fp.display()));
            } else if unit.written > first {
                migration.later += 1;
            } else if fresh_since.is_some_and(|t| unit.written >= t) {
                fresh += 1;
            } else {
                migration.candidates.insert(unit.hash.clone());
                older.push(unit.hash.clone());
                continue;
            }
            kept.insert(unit.hash.clone());
        } else if id.label.split('+').any(names_example) {
            unknown.push(format!(
                "{} is of an example, whose output in examples/ this does not read",
                fp.display()
            ));
            kept.insert(unit.hash.clone());
        } else {
            groups
                .entry((id.package.clone(), id.group.clone()))
                .or_default()
                .push(unit);
        }
    }
    for units in groups.values_mut() {
        // Newest write first; a tie goes by hash, so the order never depends on the folder's.
        units.sort_by(|a, b| b.written.cmp(&a.written).then_with(|| a.hash.cmp(&b.hash)));
        for (i, u) in units.iter().enumerate().rev() {
            if i < keep {
                kept.insert(u.hash.clone());
            } else if fresh_since.is_some_and(|t| u.written >= t) {
                fresh += 1;
                kept.insert(u.hash.clone());
            } else {
                older.push(u.hash.clone());
            }
        }
    }
    let groups = groups.len();
    let mut by_hash: HashMap<u64, Vec<String>> = HashMap::new();
    for (unit, id) in &ids {
        for &h in &id.own {
            by_hash.entry(h).or_default().push(unit.clone());
        }
    }
    Ranked {
        migration,
        scan,
        ids,
        by_hash,
        kept,
        older,
        groups,
        fresh,
        unknown,
        unreadable,
    }
}

/// The index in `profiles` of the host profile folder a cross build's `<target>/<profile>` is
/// built on: `<profile>` beside `<target>`, when it is one of `profiles`.
fn host_of(profile: &Path, profiles: &[PathBuf]) -> Option<usize> {
    let host = profile.parent()?.parent()?.join(profile.file_name()?);
    profiles.iter().position(|p| *p == host)
}

/// Plans the build-output limit on the profile folders `profiles` of one build folder together:
/// in each group keeps the `keep` units written last and every unit written at or after
/// `fresh_since`, then every unit a kept unit was built on, and theirs in turn, as their records
/// and stored hashes name. A unit is looked for in its own profile folder and, for a cross
/// build's `<target>/<profile>`, in the host's `<profile>`, which builds its proc-macros and
/// build scripts. Names the rest, one plan per profile folder in the order given. Nothing is
/// changed.
pub fn plan_outputs(
    profiles: &[PathBuf],
    keep: usize,
    fresh_since: Option<SystemTime>,
) -> Vec<OutputPlan> {
    let mut ranked: Vec<Ranked> = profiles
        .iter()
        .map(|p| rank(p, keep, fresh_since))
        .collect();
    let host: Vec<Option<usize>> = profiles.iter().map(|p| host_of(p, profiles)).collect();
    let mut needed = vec![0; ranked.len()];
    let mut work: Vec<(usize, String)> = ranked
        .iter()
        .enumerate()
        .flat_map(|(i, r)| r.kept.iter().map(move |u| (i, u.clone())))
        .collect();
    while let Some((i, unit)) = work.pop() {
        let Some(id) = ranked[i].ids.get(&unit) else {
            continue;
        };
        let mut found = Vec::new();
        for dep in &id.deps {
            for j in std::iter::once(i).chain(host[i]) {
                if let Some(units) = ranked[j].by_hash.get(dep) {
                    found.extend(units.iter().map(|u| (j, u.clone())));
                }
            }
        }
        for (j, u) in found {
            if ranked[j].kept.insert(u.clone()) {
                needed[j] += 1;
                work.push((j, u));
            }
        }
    }
    ranked
        .into_iter()
        .zip(needed)
        .map(|(r, needed)| {
            let remove = r
                .older
                .iter()
                .filter(|u| !r.kept.contains(*u))
                .filter_map(|u| {
                    let id = r.ids.get(u)?;
                    Some(Removal {
                        hash: u.clone(),
                        package: id.package.clone(),
                        label: id.label.clone(),
                    })
                })
                .collect();
            OutputPlan {
                migration: r.migration,
                keep,
                scan: r.scan,
                remove,
                groups: r.groups,
                needed,
                fresh: r.fresh,
                unknown: r.unknown,
                unreadable: r.unreadable,
            }
        })
        .collect()
}

/// [`plan_outputs`] on the one profile folder `profile`.
#[cfg(test)]
pub fn plan_output(profile: &Path, keep: usize, fresh_since: Option<SystemTime>) -> OutputPlan {
    plan_outputs(&[profile.to_path_buf()], keep, fresh_since).remove(0)
}

/// The plain lines a build-output plan prints, then, when `done` is given, what the delete did.
pub fn output_lines(
    plan: &OutputPlan,
    label: &str,
    done: Option<&object_prune::Pruned>,
) -> Vec<String> {
    let total: u64 = plan.scan.units.iter().map(|u| u.bytes).sum();
    let mut gone: Vec<&Unit> = plan.removed_units().collect();
    let bytes: u64 = gone.iter().map(|u| u.bytes).sum();
    let mut out = vec![format!(
        "build output: {label}: {} units in {} groups, {} GiB; keeps the newest {} of each group \
         and the units those were built on",
        plan.scan.units.len(),
        plan.groups,
        gib(total),
        plan.keep
    )];
    match done {
        None => out.push(format!(
            "build output: {label}: would remove {} older units, {} GiB",
            gone.len(),
            gib(bytes)
        )),
        Some(p) => out.push(format!(
            "build output: {label}: removed {} older units, {} GiB",
            p.removed,
            gib(p.bytes)
        )),
    }
    if !plan.migration.candidates.is_empty() {
        let mut count = 0;
        let mut size = 0;
        for unit in &gone {
            if plan.migration.candidates.contains(&unit.hash)
                && !done.is_some_and(|p| p.failed.contains(&unit.hash))
            {
                count += 1;
                size += unit.bytes;
            }
        }
        let verb = if done.is_some() {
            "removed"
        } else {
            "would remove"
        };
        if count > 0 {
            out.push(format!(
                "build output: {label}: {verb} old layout: {count} units, {} GiB",
                gib(size)
            ));
        }
    }
    gone.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.hash.cmp(&b.hash)));
    for u in gone.iter().take(LARGEST) {
        let Some(r) = plan.remove.iter().find(|r| r.hash == u.hash) else {
            continue;
        };
        out.push(format!(
            "build output: {label}: older {} {} {} {} GiB",
            r.package,
            r.label,
            u.hash,
            gib(u.bytes)
        ));
    }
    let counts = [
        (
            plan.migration.later,
            "old-layout units written after the first new unit",
        ),
        (plan.needed, "older units a unit that stays was built on"),
        (plan.fresh, "older units written during this run"),
        (plan.scan.no_hash, "entries with no unit hash"),
        (
            plan.unreadable,
            "units that could not be read; nothing they were built on is kept for them",
        ),
    ];
    for (n, what) in counts {
        if n > 0 {
            out.push(format!("build output: {label}: kept {n} {what}"));
        }
    }
    if let Some(first) = plan.unknown.first() {
        out.push(format!(
            "build output: {label}: kept {} units of unknown shape, as {first}; those whose \
             records can be read keep what they were built on",
            plan.unknown.len()
        ));
    }
    let s = &plan.scan;
    if let Some(warning) = s.unrecognized_output_warning() {
        out.push(format!("{warning} ({label})"));
    }
    for m in &s.missing {
        out.push(format!("build output: {label}: no {m} folder"));
    }
    for l in &s.skipped {
        out.push(format!(
            "warning: build output: skipped symlink {}",
            l.display()
        ));
    }
    for e in &s.errors {
        out.push(format!("warning: build output: {e}"));
    }
    if let Some(p) = done {
        for h in &p.failed {
            out.push(format!(
                "warning: build output: unit {h} removed only in part"
            ));
        }
        for e in &p.errors {
            out.push(format!("warning: build output: {e}"));
        }
    }
    out
}

/// Cargo may hold its lock before it creates the output directories. Include even a dangling
/// link here so lock acquisition can refuse it rather than skipping the profile.
pub(super) fn has_cargo_lock_path(dir: &Path) -> bool {
    object_prune::LOCK_FILES
        .iter()
        .any(|lock| dir.join(lock).symlink_metadata().is_ok())
}

/// Each profile folder in `target`: a real folder, never a symlink, one level down that holds a
/// real `incremental`, `deps` or `.fingerprint` folder (`debug`, `release`, a custom
/// profile's), or two levels down under a folder that is none, holding both `deps` and
/// `.fingerprint` (`aarch64-apple-ios/debug`, a cross build's). At either depth, a Cargo lock path alone
/// also identifies a profile. A folder that holds its own
/// [`BUILD_FOLDER_MARK`] is another build folder, and nothing in it is a profile folder of this
/// one. Sorted.
pub fn profile_dirs(target: &Path) -> Vec<PathBuf> {
    let real_dirs = |dir: &Path| -> Vec<PathBuf> {
        let Ok(it) = fs::read_dir(dir) else {
            return Vec::new();
        };
        it.flatten()
            .map(|e| e.path())
            .filter(|p| is_real_dir(p) && !p.join(BUILD_FOLDER_MARK).exists())
            .collect()
    };
    let has = |dir: &Path, sub: &str| is_real_dir(&dir.join(sub));
    let mut out = Vec::new();
    for top in real_dirs(target) {
        if ["incremental", "deps", ".fingerprint"]
            .iter()
            .any(|s| has(&top, s))
            || has_cargo_lock_path(&top)
        {
            out.push(top);
            continue;
        }
        out.extend(
            real_dirs(&top)
                .into_iter()
                .filter(|p| (has(p, "deps") && has(p, ".fingerprint")) || has_cargo_lock_path(p)),
        );
    }
    out.sort();
    out
}

/// Why `target` is no build folder to trim, or `None` when it is one: a real folder, not the
/// file system's root or a volume's, that holds cargo's [`BUILD_FOLDER_MARK`].
pub fn not_a_build_folder(target: &Path) -> Option<String> {
    let shown = target.display();
    if !is_real_dir(target) {
        return Some(format!("{shown} is no folder (a symlink is refused)"));
    }
    let real = fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
    let parent = real.parent();
    if parent.is_none() || parent == Some(Path::new("/Volumes")) {
        return Some(format!("{shown} is a root folder, never a build folder"));
    }
    let mark = target.join(BUILD_FOLDER_MARK);
    let marked = fs::symlink_metadata(&mark).is_ok_and(|m| m.file_type().is_file());
    (!marked)
        .then(|| format!("{shown} holds no {BUILD_FOLDER_MARK}, so it is no cargo build folder"))
}

/// The limits one trim applies; `None` turns one off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    pub max_age_hours: Option<u64>,
    pub cap_bytes: Option<u64>,
    pub keep: Option<usize>,
}

/// When a `ci-job` run trims.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Before the run's body.
    Start,
    /// After the body, which started at `since`: nothing written since then goes.
    End { since: SystemTime },
}

impl Limits {
    /// The limits that apply at `phase`. At the start the saved-state size limit is off: the
    /// least recently used variants it removes are often the ones the run is about to use, as
    /// when a lane switches between lint and tests. The run's end applies it.
    pub fn at(&self, phase: Phase) -> Limits {
        match phase {
            Phase::Start => Limits {
                cap_bytes: None,
                ..self.clone()
            },
            Phase::End { .. } => self.clone(),
        }
    }
}

/// K that [`KEEP_ENV`]'s value `env` names: `None` when it is `0` (off). The second value is a
/// warning for an unparsable value, which falls back to the default.
pub fn keep_per_crate(env: Option<&OsStr>) -> (Option<usize>, Option<String>) {
    let (k, warning) = parse_whole(env, KEEP_ENV, DEFAULT_KEEP, "units");
    (k.map(|k| usize::try_from(k).unwrap_or(usize::MAX)), warning)
}

/// The limits the variables `var` reads set, for the gate's checkout when `gate`, and a warning
/// for each value that could not be read.
pub fn limits_from(var: impl Fn(&str) -> Option<OsString>, gate: bool) -> (Limits, Vec<String>) {
    let (max_age_hours, age_w) =
        incremental_cap::max_age_hours(var(incremental_cap::AGE_ENV).as_deref());
    let cap_default = if gate {
        incremental_cap::GATE_CAP_GIB
    } else {
        incremental_cap::DEFAULT_CAP_GIB
    };
    let (cap_bytes, cap_w) =
        incremental_cap::cap_bytes_or(var(incremental_cap::CAP_ENV).as_deref(), cap_default);
    let (keep, keep_w) = keep_per_crate(var(KEEP_ENV).as_deref());
    let limits = Limits {
        max_age_hours,
        cap_bytes,
        keep,
    };
    (
        limits,
        [age_w, cap_w, keep_w].into_iter().flatten().collect(),
    )
}

/// [`limits_from`] the environment.
pub fn limits_from_env(gate: bool) -> (Limits, Vec<String>) {
    limits_from(|name| std::env::var_os(name), gate)
}

/// Applies `limits` to the build folder `target` under cargo's locks on every profile folder in
/// it, and returns the lines that say what it did, or would do when `delete` is false. The build
/// output of every profile folder is planned before any of it goes. A unit written at or after
/// `fresh_since` is never removed. A folder a build holds is skipped whole, with one line that
/// says so. A dry run holds only the lock files that exist and makes none. Errors are lines,
/// never raised.
pub fn trim_folder(
    target: &Path,
    limits: &Limits,
    now: SystemTime,
    delete: bool,
    fresh_since: Option<SystemTime>,
) -> Vec<String> {
    if let Some(why) = not_a_build_folder(target) {
        return vec![format!("build trim: {why}; nothing to trim")];
    }
    let profiles = profile_dirs(target);
    let mut held = Vec::new();
    for p in &profiles {
        match hold_cargo_locks(p, delete) {
            Ok(locks) => held.extend(locks),
            Err(e) => return vec![format!("build trim: skipped {}: {e}", target.display())],
        }
    }
    let mut out = vec![format!("build trim: {}", target.display())];
    let mut gone = Vec::new();
    if let Some(hours) = limits.max_age_hours {
        let max_age = Duration::from_secs(hours.saturating_mul(3600));
        let p = incremental_cap::prune_with(&profiles, max_age, now, delete);
        out.extend(incremental_cap::prune_lines(&p, hours));
        gone = p.paths;
    }
    if let Some(limit) = limits.cap_bytes {
        let r = incremental_cap::enforce_with(&profiles, limit, &gone, delete);
        out.extend(incremental_cap::lines(&r));
    }
    if let Some(keep) = limits.keep {
        let plans = plan_outputs(&profiles, keep, fresh_since);
        for (profile, plan) in profiles.iter().zip(&plans) {
            let label = profile
                .strip_prefix(target)
                .unwrap_or(profile)
                .display()
                .to_string();
            let done = delete.then(|| object_prune::delete_units(plan.removed_units()));
            out.extend(output_lines(plan, &label, done.as_ref()));
        }
    }
    drop(held);
    out
}

/// Trims each of `targets` for real with the limits the environment sets, the gate's when `gate`,
/// as they apply at `phase` ([`Limits::at`]), and prints what each trim did. `ci-job` runs this
/// at its start and its end; at its end nothing the run wrote goes.
pub fn apply(targets: &[PathBuf], gate: bool, phase: Phase) {
    let (limits, warnings) = limits_from_env(gate);
    for w in warnings {
        eprintln!("{w}");
    }
    for line in apply_with(targets, &limits, phase) {
        println!("{line}");
    }
}

/// [`apply`] with the limits given: trims each of `targets` for real with `limits` as they apply
/// at `phase`, and returns the lines that say what each trim did.
fn apply_with(targets: &[PathBuf], limits: &Limits, phase: Phase) -> Vec<String> {
    let limits = limits.at(phase);
    let fresh_since = match phase {
        Phase::Start => None,
        Phase::End { since } => Some(since),
    };
    let now = SystemTime::now();
    targets
        .iter()
        .flat_map(|t| trim_folder(t, &limits, now, true, fresh_since))
        .collect()
}

mod archive;

/// The parsed command line: the build folder, and whether to delete.
fn parse_args(args: &[String]) -> Result<(PathBuf, bool)> {
    let (mut target, mut delete) = (None, false);
    for a in args {
        match a.as_str() {
            "--delete" => delete = true,
            flag if flag.starts_with("--") => bail!("unknown flag {flag}\n{USAGE}"),
            path if target.is_none() => target = Some(PathBuf::from(path)),
            extra => bail!("one build folder only, not also {extra}\n{USAGE}"),
        }
    }
    match target {
        Some(t) => Ok((t, delete)),
        None => bail!("a build folder is needed\n{USAGE}"),
    }
}

/// `cargo xtask build-trim <build folder> [--delete]` run in the checkout `root`: prints what both
/// limits would remove from one build folder, and removes it only with `--delete`. The gate's
/// checkout uses the gate's saved-state limit, whatever folder it trims: the gate's build
/// folders are trimmed from its checkout.
pub fn run(root: &Path, args: &[String]) -> Result<()> {
    let (limits, warnings) = limits_from_env(crate::gate_checkout::is_gate(root));
    for w in warnings {
        eprintln!("{w}");
    }
    run_with(args, &limits)
}

/// Lane cleanup keeps one build of each group regardless of the caller's environment.
#[cfg(target_os = "macos")]
pub(super) fn scoped(root: &Path, target: &Path) -> Result<()> {
    let (mut limits, warnings) = limits_from_env(crate::gate_checkout::is_gate(root));
    for warning in warnings {
        eprintln!("{warning}");
    }
    limits.keep = Some(1);
    run_with(
        &[
            target
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("non-UTF-8 build folder"))?
                .to_owned(),
            "--delete".into(),
        ],
        &limits,
    )
}

/// [`run`] with the limits given.
fn run_with(args: &[String], limits: &Limits) -> Result<()> {
    if let [folder, flag, list, rest @ ..] = args
        && flag == "--archive-units"
    {
        let delete = match rest {
            [] => false,
            [arg] if arg == "--delete" => true,
            _ => bail!("{USAGE}"),
        };
        return archive::trim(Path::new(folder), Path::new(list), delete, limits);
    }
    let (target, delete) = parse_args(args)?;
    if let Some(why) = not_a_build_folder(&target) {
        bail!("{why}; nothing trimmed");
    }
    for line in trim_folder(&target, limits, SystemTime::now(), delete, None) {
        println!("{line}");
    }
    if !delete {
        println!("build trim: dry run, nothing removed; --delete removes what is named");
    }
    Ok(())
}

#[cfg(test)]
mod tests;
