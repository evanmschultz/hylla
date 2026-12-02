//! `cargo xtask build-empty <folder>... [--delete]`: frees a whole build folder, or one top-level
//! folder of it, on the two build volumes, behind the guards a hand-typed `rm -rf` lacks.
//!
//! Each argument is canonicalised first (symlinks and `..` resolved), and only two shapes pass:
//!
//! - A direct child of a volume root. A lane's build folder (it holds the owner marker
//!   `.hylla-build-owner`, or it is the main checkout's or the gate's, or a `-tauri`/`-mobile`
//!   sibling of one) is EMPTIED: the marker and `CACHEDIR.TAG` stay, so the lane keeps its claim.
//!   A child with no such claim is a stray and is REMOVED whole, but only when it looks like cargo
//!   build output: it holds `CACHEDIR.TAG`, or a `debug/` or `release/` with `.fingerprint` or
//!   `deps` inside.
//! - A folder directly inside such a child that cargo itself makes at a build folder's top level:
//!   `debug`, `release`, `doc`, `package`, `tmp`, `nextest` (cargo-nextest's) or a target triple.
//!   It is emptied. Cargo's other top-level entries are files (`.rustc_info.json`,
//!   `CACHEDIR.TAG`), which only the emptying of the whole build folder removes. A custom profile's
//!   folder is refused by name: empty the whole build folder instead.
//!
//! Refused by name, before anything is removed: a volume root itself; anything deeper; the run
//! service's and the tools' own entries; the stable build's folders; sccache's cache; a folder named
//! like a lock; a hidden entry of the volume; a file; the build folder this command runs from.
//! Then `lsof +D` must run and find nothing open, and cargo's locks in each profile folder are taken
//! as `build-trim` takes them; a lock a build holds refuses the folder. Cargo's lock files are never
//! removed, so a build that starts meanwhile waits on them. A refused folder never stops the others.
//!
//! With `--skip-busy`, a folder that is busy (a cargo build holds its lock, or `lsof` finds a file
//! open in it) is skipped, not refused: one `skipped` line, and it does not make the exit 77. Every
//! other refusal stays one, and an `lsof` that cannot run still refuses: the check fails closed.
//!
//! The filesystem and `lsof` sit behind [`Disk`] and [`OpenCheck`], so the logic is tested with
//! hand-written fakes. Without `--delete` nothing is removed; with it, each folder's verdict is
//! appended to [`LOG_NAME`] on the first volume root.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Result, bail};

use crate::build_trim::profile_dirs;
use crate::incremental_cap::gib;
use crate::object_prune::{LOCK_FILES, LockHeld, hold_cargo_locks, is_real_dir};

/// The two build volumes. The first one holds the log.
pub const ROOTS: [&str; 2] = ["/Volumes/HyllaBuild", "/Volumes/HyllaGate"];

/// The log every `--delete` run appends to, in the first root.
pub const LOG_NAME: &str = "build-empty.log";

/// The log's size limit: past it, the oldest half is cut.
pub const LOG_LIMIT: usize = 1 << 20;

/// The file in a lane's build folder that names the worktree owning it. Twin of `OWNER_MARKER` in
/// `.hylla/build-clean/src/lib.rs` (hylla-build-clean), which xtask does not depend on.
pub const OWNER_MARKER: &str = ".hylla-build-owner";

/// The cache-directory tag cargo writes; it stays when a build folder is emptied.
pub const CACHEDIR_TAG: &str = "CACHEDIR.TAG";

/// What an emptied build folder keeps at its top.
const KEEP_ON_EMPTY: [&str; 2] = [OWNER_MARKER, CACHEDIR_TAG];

/// The run service's and the tools' own entries on a volume root.
const TOOL_ENTRIES: [&str; 4] = ["heavy-bin", "heavy-queue", "lane-bin", "serve.sh"];

/// The stable build's folders begin so. Twin of `KEEP_PREFIXES` in
/// `.hylla/build-clean/src/sweep.rs`.
const STABLE_PREFIX: &str = "hylla-stable-";

/// sccache's cache folder is `/Volumes/HyllaBuild/sccache` (`[cache.disk] dir` in
/// `~/Library/Application Support/Mozilla.sccache/config`, the file `.config/wt.toml` names); any
/// name holding this word is refused, so a moved cache stays safe too.
const SCCACHE: &str = "sccache";

/// Build folders that belong to a checkout though they carry no owner marker: the main checkout's
/// and the gate's. Twin of `KEEP` in `.hylla/build-clean/src/sweep.rs`.
const KNOWN_LANES: [&str; 6] = [
    "hylla-build-main",
    "hylla-build-main-tauri",
    "hylla-build-main-mobile",
    "hylla-build-wt-batch3",
    "hylla-build-wt-batch3-tauri",
    "hylla-build-wt-batch3-mobile",
];

/// The siblings cargo makes beside a lane's build folder for the two Tauri crates. Twin of
/// `SIBLING_SUFFIXES` in `.hylla/build-clean/src/lib.rs`.
const SIBLING_SUFFIXES: [&str; 2] = ["-tauri", "-mobile"];

/// The folders cargo (and cargo-nextest) make at a build folder's top level, a target triple aside.
const TOP_FOLDERS: [&str; 6] = ["debug", "release", "doc", "package", "tmp", "nextest"];

/// The exit code of a run that refused a folder: a rule's refusal.
pub const EXIT_REFUSED: i32 = 77;

/// The exit code of a run that hit an I/O failure.
pub const EXIT_IO: i32 = 1;

pub const USAGE: &str = "usage: cargo xtask build-empty <folder>... [--delete] [--skip-busy]
Each folder is a build folder directly on /Volumes/HyllaBuild or /Volumes/HyllaGate, or its debug,
release, doc, package, tmp, nextest or target-triple folder. A lane's build folder is emptied and
keeps its owner marker; a stray one is removed whole. Without --delete nothing is removed. With
--skip-busy a folder a cargo build holds or with an open file is skipped, not refused.";

/// What one path is, never following a symlink.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Dir,
    File,
    Link,
    Missing,
}

/// The filesystem edge.
pub trait Disk {
    /// What `path` is, by `lstat`.
    fn kind(&self, path: &Path) -> io::Result<Kind>;
    /// `path` with every symlink and `..` resolved.
    fn canonical(&self, path: &Path) -> io::Result<PathBuf>;
    /// The names in `dir`, sorted.
    fn list(&self, dir: &Path) -> io::Result<Vec<OsString>>;
    /// The disk space `paths` take, as `du` counts it: allocated blocks, each file once.
    fn size(&self, paths: &[PathBuf]) -> io::Result<u64>;
    /// Removes `path`: a folder whole, a file or a symlink itself, never through a link.
    fn remove(&self, path: &Path) -> io::Result<()>;
    /// Takes cargo's locks in each profile folder in or at `folder`; with `create`, missing lock
    /// files are made.
    fn hold_locks(&self, folder: &Path, create: bool) -> std::result::Result<Vec<fs::File>, Locks>;
    /// Appends `text` to the log at `path`, cutting the oldest half once it passes [`LOG_LIMIT`].
    fn append_log(&self, path: &Path, text: &str) -> io::Result<()>;
}

/// Why cargo's locks in a folder were not taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Locks {
    /// A cargo build holds one; the text names it.
    Held(String),
    /// The locks could not be taken for another reason; the text says why.
    Failed(String),
}

/// What the open-file check found in a folder. Twin of `OpenFiles` in
/// `.hylla/build-clean/src/sweep.rs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Open {
    Clear,
    /// Some process has a file open in it; the text names the processes.
    Some(String),
    /// The check could not be made; the text says why.
    Unknown(String),
}

/// The open-file edge.
pub trait OpenCheck {
    fn check(&self, folder: &Path) -> Open;
}

/// Where the volumes are, where the log goes, and which build folder this command runs from.
#[derive(Debug, Clone)]
pub struct Place {
    /// The volume roots, canonical.
    pub roots: Vec<PathBuf>,
    pub log: PathBuf,
    /// The canonical build folder of the running program, when known.
    pub own_build: Option<PathBuf>,
}

/// What a judged folder gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Emptied: a lane's whole build folder keeps its marker and tag; every folder keeps cargo's
    /// lock files.
    Empty { whole: bool },
    /// Removed whole: a stray build folder.
    Remove,
}

/// One folder that passed every check by name and shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub path: PathBuf,
    pub action: Action,
}

/// Why a folder is not freed. A busy folder is one a cargo build or an open file holds now; only
/// it can be skipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub why: String,
    pub busy: bool,
}

impl From<String> for Refusal {
    fn from(why: String) -> Self {
        Self { why, busy: false }
    }
}

impl From<&str> for Refusal {
    fn from(why: &str) -> Self {
        why.to_owned().into()
    }
}

/// What a run printed and logged, and how it ends.
#[derive(Debug, Default)]
pub struct Report {
    pub lines: Vec<String>,
    /// The log lines, one per folder; written only by a `--delete` run.
    pub log: Vec<String>,
    pub refused: bool,
    /// Busy folders skipped under `--skip-busy`.
    pub skipped: usize,
    pub failed: bool,
    pub bytes: u64,
}

impl Report {
    /// 1 on an I/O failure, 77 when a folder was refused, else 0.
    pub fn exit_code(&self) -> i32 {
        if self.failed {
            EXIT_IO
        } else if self.refused {
            EXIT_REFUSED
        } else {
            0
        }
    }
}

/// Why a direct child of a volume root named `name` is never removed, or `None`.
fn refused_name(name: &str) -> Option<&'static str> {
    if TOOL_ENTRIES.contains(&name) {
        Some(
            "it is the run service's or the tools' own (heavy-bin, heavy-queue, lane-bin, serve.sh); never removed",
        )
    } else if name.starts_with(STABLE_PREFIX) {
        Some("it is the stable build's folder (hylla-stable-*); never touched")
    } else if name.contains(SCCACHE) {
        Some("it is sccache's shared compile cache; never removed")
    } else if name.ends_with(".lock") {
        Some("it is named like a lock (*.lock); never removed")
    } else if name.starts_with('.') {
        Some("it is a hidden or system entry of the volume; never removed")
    } else {
        None
    }
}

/// Whether `name` is a target triple's folder, as `aarch64-apple-darwin` or
/// `x86_64-unknown-linux-gnu`: three or more parts joined by `-`, each lowercase letters, digits,
/// `_` or `.`, the first starting with a letter.
fn is_target_triple(name: &str) -> bool {
    let parts: Vec<&str> = name.split('-').collect();
    parts.len() >= 3
        && parts
            .first()
            .is_some_and(|p| p.starts_with(|c: char| c.is_ascii_lowercase()))
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.')
        })
}

/// Whether `name` is a folder cargo makes at a build folder's top level.
fn is_top_folder(name: &str) -> bool {
    TOP_FOLDERS.contains(&name) || is_target_triple(name)
}

fn is_kind(disk: &dyn Disk, path: &Path, kind: Kind) -> bool {
    disk.kind(path).is_ok_and(|k| k == kind)
}

/// Whether the child `name` of `root` belongs to a checkout: it holds the owner marker, it is
/// the main checkout's or the gate's, or it is a `-tauri`/`-mobile` sibling of such a folder.
fn is_claimed(disk: &dyn Disk, root: &Path, name: &str) -> bool {
    let claimed = |n: &str| {
        KNOWN_LANES.contains(&n) || is_kind(disk, &root.join(n).join(OWNER_MARKER), Kind::File)
    };
    claimed(name)
        || SIBLING_SUFFIXES
            .iter()
            .filter_map(|s| name.strip_suffix(s))
            .any(|base| !base.is_empty() && claimed(base))
}

/// Whether `folder` looks like a cargo build folder: it holds `CACHEDIR.TAG`, or a `debug/` or
/// `release/` with `.fingerprint` or `deps` inside.
fn looks_like_build_output(disk: &dyn Disk, folder: &Path) -> bool {
    is_kind(disk, &folder.join(CACHEDIR_TAG), Kind::File)
        || ["debug", "release"].iter().any(|p| {
            [".fingerprint", "deps"]
                .iter()
                .any(|s| is_kind(disk, &folder.join(p).join(s), Kind::Dir))
        })
}

/// Judges one argument by its canonical path: the folder to free, or the one sentence that says
/// why it is refused. Nothing is removed here.
pub fn judge(
    disk: &dyn Disk,
    open: &dyn OpenCheck,
    place: &Place,
    arg: &Path,
) -> std::result::Result<Target, Refusal> {
    // Rebuilt from its components, so a trailing '/' cannot make lstat follow a final link.
    let arg: PathBuf = arg.components().collect();
    match disk.kind(&arg) {
        Ok(Kind::Link) => {
            return Err("it is a symlink; name the real folder, never a link to it".into());
        }
        Ok(Kind::Missing) => return Err("it does not exist".into()),
        Ok(_) => {}
        Err(e) => return Err(format!("it could not be read ({e})").into()),
    }
    let real = disk
        .canonical(&arg)
        .map_err(|e| format!("it could not be resolved ({e})"))?;
    let Some((root, parts)) = place.roots.iter().find_map(|root| {
        let rest = real.strip_prefix(root).ok()?;
        let parts: Vec<String> = rest
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        Some((root, parts))
    }) else {
        return Err(format!(
            "it resolves to {}, outside {} (a symlink or '..' that leads outside is refused)",
            real.display(),
            ROOTS.join(" and ")
        )
        .into());
    };
    let (child_name, inner) = match parts.as_slice() {
        [] => {
            return Err(
                "it is a build volume's root; only a build folder in it is ever freed".into(),
            );
        }
        [child] => (child.as_str(), None),
        [child, inner] => (child.as_str(), Some(inner.as_str())),
        _ => {
            return Err("it is deeper than a build folder's top level; name the build folder, or its debug, release, doc, package, tmp, nextest or target-triple folder".into());
        }
    };
    if let Some(why) = refused_name(child_name) {
        return Err(why.into());
    }
    let child = root.join(child_name);
    if !is_kind(disk, &child, Kind::Dir) {
        return Err("it is a file directly under a volume root, never a build folder".into());
    }
    if place.own_build.as_deref() == Some(child.as_path()) {
        return Err("it is the build folder this command runs from, which cargo holds while it runs; free it from another checkout".into());
    }
    let claimed = is_claimed(disk, root, child_name);
    if !claimed && !looks_like_build_output(disk, &child) {
        return Err("it does not look like build output (no CACHEDIR.TAG, and no debug/ or release/ with .fingerprint or deps)".into());
    }
    let action = match inner {
        None if claimed => Action::Empty { whole: true },
        None => Action::Remove,
        Some(name) => {
            if !is_kind(disk, &real, Kind::Dir) {
                return Err("it is a file, not a folder; only the emptying of its whole build folder removes it".into());
            }
            if !is_top_folder(name) {
                return Err("it is no folder cargo makes at a build folder's top level (debug, release, doc, package, tmp, nextest or a target triple)".into());
            }
            Action::Empty { whole: false }
        }
    };
    match open.check(&real) {
        Open::Clear => Ok(Target { path: real, action }),
        Open::Some(who) => Err(Refusal {
            why: format!("files are open in it ({who})"),
            busy: true,
        }),
        Open::Unknown(why) => Err(format!(
            "the open-file check could not run ({why}), so nothing in it is removed"
        )
        .into()),
    }
}

/// Whether `dir` holds one of cargo's lock files, itself or up to `depth - 1` folders down.
fn holds_lock(disk: &dyn Disk, dir: &Path, depth: u32) -> io::Result<bool> {
    for name in disk.list(dir)? {
        if LOCK_FILES.iter().any(|l| name == *l) {
            return Ok(true);
        }
        let path = dir.join(&name);
        if depth > 1 && disk.kind(&path)? == Kind::Dir && holds_lock(disk, &path, depth - 1)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// What freeing `target` removes, in order. An emptied folder keeps cargo's lock files wherever
/// they are, so a folder that holds one is entered rather than removed; a whole build folder also
/// keeps [`OWNER_MARKER`] and [`CACHEDIR_TAG`] at its top.
pub fn plan(disk: &dyn Disk, target: &Target) -> io::Result<Vec<PathBuf>> {
    fn walk(disk: &dyn Disk, dir: &Path, keep: &[&str], out: &mut Vec<PathBuf>) -> io::Result<()> {
        for name in disk.list(dir)? {
            if keep.iter().chain(LOCK_FILES.iter()).any(|k| name == *k) {
                continue;
            }
            let path = dir.join(&name);
            if disk.kind(&path)? == Kind::Dir && holds_lock(disk, &path, 2)? {
                walk(disk, &path, &[], out)?;
            } else {
                out.push(path);
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    match target.action {
        Action::Remove => out.push(target.path.clone()),
        Action::Empty { whole } => {
            let keep: &[&str] = if whole { &KEEP_ON_EMPTY } else { &[] };
            walk(disk, &target.path, keep, &mut out)?;
        }
    }
    Ok(out)
}

/// The names `paths` have below `folder`, at most ten, for a dry run's line.
fn shown(folder: &Path, paths: &[PathBuf]) -> String {
    const MAX: usize = 10;
    let mut names: Vec<String> = paths
        .iter()
        .take(MAX)
        .map(|p| p.strip_prefix(folder).unwrap_or(p).display().to_string())
        .collect();
    if paths.len() > MAX {
        names.push(format!("and {} more", paths.len() - MAX));
    }
    if paths == [folder] {
        "the whole folder".into()
    } else if names.is_empty() {
        "nothing".into()
    } else {
        names.join(", ")
    }
}

/// How a run treats its folders.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Flags {
    /// Remove; without it the run only says what it would free.
    pub delete: bool,
    /// Skip a busy folder instead of refusing it.
    pub skip_busy: bool,
}

/// Frees each of `args` (absolute paths), or without `flags.delete` only says what it would free.
/// `now` is the log's time, in seconds since the Unix epoch.
pub fn run_with(
    disk: &dyn Disk,
    open: &dyn OpenCheck,
    place: &Place,
    args: &[PathBuf],
    flags: Flags,
    now: u64,
) -> Report {
    let Flags { delete, skip_busy } = flags;
    let mut r = Report::default();
    let stamp = crate::gate_stamp::utc(now);
    for arg in args {
        let shown_arg = arg.display();
        let refuse = |r: &mut Report, refusal: Refusal| {
            let Refusal { why, busy } = refusal;
            let verdict = if busy && skip_busy {
                r.skipped += 1;
                "skipped"
            } else {
                r.refused = true;
                "refused"
            };
            r.lines.push(format!("{verdict} {shown_arg}: {why}"));
            r.log
                .push(format!("{stamp}\t{shown_arg}\t0\t{verdict}: {why}"));
        };
        let target = match judge(disk, open, place, arg) {
            Ok(t) => t,
            Err(refusal) => {
                refuse(&mut r, refusal);
                continue;
            }
        };
        let path = target.path.display().to_string();
        let _locks = match disk.hold_locks(&target.path, delete) {
            Ok(locks) => locks,
            Err(Locks::Held(e)) => {
                let why = format!("a cargo build holds it: {e}");
                refuse(&mut r, Refusal { why, busy: true });
                continue;
            }
            Err(Locks::Failed(e)) => {
                refuse(
                    &mut r,
                    format!("cargo's locks in it could not be taken: {e}").into(),
                );
                continue;
            }
        };
        let fail = |r: &mut Report, why: String, bytes: u64| {
            r.failed = true;
            r.lines.push(format!("failed {path}: {why}"));
            r.log
                .push(format!("{stamp}\t{path}\t{bytes}\tfailed: {why}"));
        };
        let paths = match plan(disk, &target) {
            Ok(p) => p,
            Err(e) => {
                fail(&mut r, format!("could not list it: {e}"), 0);
                continue;
            }
        };
        let bytes = match disk.size(&paths) {
            Ok(b) => b,
            Err(e) => {
                fail(&mut r, format!("could not measure it: {e}"), 0);
                continue;
            }
        };
        let (would, did) = match target.action {
            Action::Empty { .. } => ("would empty", "emptied"),
            Action::Remove => ("would remove", "removed"),
        };
        if !delete {
            r.bytes += bytes;
            r.lines.push(format!(
                "{would} {path}: {} GiB ({})",
                gib(bytes),
                shown(&target.path, &paths)
            ));
            continue;
        }
        let mut error = None;
        for p in &paths {
            if let Err(e) = disk.remove(p) {
                error = Some(format!("could not remove {}: {e}", p.display()));
                break;
            }
        }
        match error {
            None => {
                r.bytes += bytes;
                r.lines.push(format!("{did} {path}: {} GiB", gib(bytes)));
                r.log.push(format!("{stamp}\t{path}\t{bytes}\t{did}"));
            }
            Some(why) => {
                let left: Vec<PathBuf> = paths
                    .iter()
                    .filter(|p| !is_kind(disk, p, Kind::Missing))
                    .cloned()
                    .collect();
                let freed = bytes.saturating_sub(disk.size(&left).unwrap_or(bytes));
                r.bytes += freed;
                fail(
                    &mut r,
                    format!("{why}; {} GiB freed before it stopped", gib(freed)),
                    freed,
                );
            }
        }
    }
    let skipped = if skip_busy {
        format!("; {} skipped as busy", r.skipped)
    } else {
        String::new()
    };
    if delete {
        r.lines
            .push(format!("freed {} GiB in all{skipped}", gib(r.bytes)));
        if !r.log.is_empty() {
            let text: String = r.log.iter().map(|l| format!("{l}\n")).collect();
            if let Err(e) = disk.append_log(&place.log, &text) {
                r.failed = true;
                r.lines.push(format!(
                    "failed to write the log {}: {e}",
                    place.log.display()
                ));
            }
        }
    } else {
        r.lines.push(format!(
            "dry run, nothing removed; --delete would free {} GiB in all{skipped}",
            gib(r.bytes)
        ));
    }
    r
}

/// The log's text after the oldest half is cut, when `text` passes `limit` bytes: it starts at
/// the first whole line in its second half.
pub fn cut_log(text: &str, limit: usize) -> &str {
    if text.len() <= limit {
        return text;
    }
    let half = text.len() / 2;
    match text[half..].find('\n').map(|i| half + i + 1) {
        Some(start) => &text[start..],
        None => "",
    }
}

/// The real filesystem.
pub struct RealDisk;

impl Disk for RealDisk {
    fn kind(&self, path: &Path) -> io::Result<Kind> {
        match fs::symlink_metadata(path) {
            Ok(m) if m.file_type().is_symlink() => Ok(Kind::Link),
            Ok(m) if m.is_dir() => Ok(Kind::Dir),
            Ok(_) => Ok(Kind::File),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Kind::Missing),
            Err(e) => Err(e),
        }
    }

    fn canonical(&self, path: &Path) -> io::Result<PathBuf> {
        fs::canonicalize(path)
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<OsString>> {
        let mut names = fs::read_dir(dir)?
            .map(|e| e.map(|e| e.file_name()))
            .collect::<io::Result<Vec<_>>>()?;
        names.sort();
        Ok(names)
    }

    fn size(&self, paths: &[PathBuf]) -> io::Result<u64> {
        use std::os::unix::fs::MetadataExt as _;
        let mut seen = HashSet::new();
        let mut total = 0u64;
        let mut stack: Vec<PathBuf> = paths.to_vec();
        while let Some(next) = stack.pop() {
            let meta = match fs::symlink_metadata(&next) {
                Ok(m) => m,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            if !seen.insert((meta.dev(), meta.ino())) {
                continue;
            }
            total = total.saturating_add(meta.blocks().saturating_mul(512));
            if meta.is_dir() {
                for entry in fs::read_dir(&next)? {
                    stack.push(entry?.path());
                }
            }
        }
        Ok(total)
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        match self.kind(path)? {
            Kind::Missing => Ok(()),
            // std's remove_dir_all removes a symlink inside the tree without following it.
            Kind::Dir => fs::remove_dir_all(path),
            Kind::File | Kind::Link => fs::remove_file(path),
        }
    }

    fn hold_locks(&self, folder: &Path, create: bool) -> std::result::Result<Vec<fs::File>, Locks> {
        let is_profile = ["incremental", "deps", ".fingerprint"]
            .iter()
            .any(|s| is_real_dir(&folder.join(s)))
            || LOCK_FILES.iter().any(|l| folder.join(l).exists());
        let mut folders = profile_dirs(folder);
        if is_profile {
            folders.insert(0, folder.to_path_buf());
        }
        let mut held = Vec::new();
        for f in &folders {
            held.extend(hold_cargo_locks(f, create).map_err(|e| {
                if e.is::<LockHeld>() {
                    Locks::Held(e.to_string())
                } else {
                    Locks::Failed(e.to_string())
                }
            })?);
        }
        Ok(held)
    }

    fn append_log(&self, path: &Path, text: &str) -> io::Result<()> {
        let old = match self.kind(path)? {
            Kind::Missing => String::new(),
            Kind::File => fs::read_to_string(path)?,
            Kind::Dir | Kind::Link => {
                return Err(io::Error::other(
                    "the log is no regular file; nothing written",
                ));
            }
        };
        let all = format!("{old}{text}");
        fs::write(path, cut_log(&all, LOG_LIMIT))
    }
}

/// The macOS `lsof`, by absolute path so no PATH entry can stand in for it.
const LSOF: &str = "/usr/sbin/lsof";

/// `lsof +D`. Twin of `lsof_open_files` in `.hylla/build-clean/src/sweep.rs`.
pub struct Lsof;

impl OpenCheck for Lsof {
    fn check(&self, folder: &Path) -> Open {
        match Command::new(LSOF)
            .args(["-w", "-t", "+D"])
            .arg(folder)
            .output()
        {
            Ok(out) => read_lsof(out.status, &out.stdout, &out.stderr),
            Err(e) => Open::Unknown(format!("could not run {LSOF}: {e}")),
        }
    }
}

/// Reads `lsof -t` output. macOS lsof exits 1 for a `+D` search whether or not it found
/// anything, so stdout decides. Twin of `read_lsof` in `.hylla/build-clean/src/sweep.rs`.
fn read_lsof(status: ExitStatus, stdout: &[u8], stderr: &[u8]) -> Open {
    let pids: Vec<&str> = std::str::from_utf8(stdout)
        .unwrap_or("?")
        .split_whitespace()
        .collect();
    if !pids.is_empty() {
        return Open::Some(format!("pids {}", pids.join(",")));
    }
    let said = String::from_utf8_lossy(stderr);
    if matches!(status.code(), Some(0 | 1)) && said.trim().is_empty() {
        return Open::Clear;
    }
    Open::Unknown(format!("{LSOF} {status}: {}", said.trim()))
}

/// The parsed command line: the folders, and the flags.
fn parse_args(args: &[String]) -> Result<(Vec<PathBuf>, Flags)> {
    let (mut folders, mut flags) = (Vec::new(), Flags::default());
    for a in args {
        match a.as_str() {
            "--delete" => flags.delete = true,
            "--skip-busy" => flags.skip_busy = true,
            flag if flag.starts_with("--") => bail!("unknown flag {flag}\n{USAGE}"),
            path => folders.push(PathBuf::from(path)),
        }
    }
    if folders.is_empty() {
        bail!("a folder is needed\n{USAGE}");
    }
    Ok((folders, flags))
}

/// The build folder the running program lives in: `<build folder>/<profile>/xtask`.
fn own_build() -> Option<PathBuf> {
    let exe = fs::canonicalize(std::env::current_exe().ok()?).ok()?;
    Some(exe.parent()?.parent()?.to_path_buf())
}

/// `cargo xtask build-empty`: prints each line and returns the exit code.
pub fn run(args: &[String]) -> Result<i32> {
    let (folders, flags) = parse_args(args)?;
    let folders = folders
        .iter()
        .map(std::path::absolute)
        .collect::<io::Result<Vec<_>>>()?;
    let place = Place {
        roots: ROOTS
            .iter()
            .filter_map(|r| fs::canonicalize(r).ok())
            .collect(),
        log: Path::new(ROOTS[0]).join(LOG_NAME),
        own_build: own_build(),
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let report = run_with(&RealDisk, &Lsof, &place, &folders, flags, now);
    for line in &report.lines {
        println!("{line}");
    }
    Ok(report.exit_code())
}

#[cfg(test)]
mod tests;
