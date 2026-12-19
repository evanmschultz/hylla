//! `cargo xtask build-empty <folder>... [--delete] [--skip-busy] [--main-build]`: frees a whole build
//! folder, or one top-level folder of it, on the two build volumes, behind the guards a hand-typed
//! `rm -rf` lacks.
//!
//! An argument that holds a control character (a newline, a tab or another) refuses the whole
//! run before anything else, since it could forge a log line. Each other argument is canonicalised
//! (symlinks and `..` resolved), and only two shapes pass:
//!
//! - A direct child of a volume root. A lane's build folder (it holds the owner marker
//!   `.hylla-build-owner`, or it is the main checkout's or the gate's, or a `-tauri`/`-mobile`
//!   sibling of one) is EMPTIED: the marker and `CACHEDIR.TAG` stay, so the lane keeps its claim.
//!   A child with no such claim is a stray and is REMOVED whole, but only when it looks like cargo
//!   build output: it holds `CACHEDIR.TAG`, or a `debug/` or `release/` with `.fingerprint`,
//!   `deps`, or `build` alongside `.cargo-build-lock`.
//! - A folder directly inside such a child that cargo itself makes at a build folder's top level:
//!   `debug`, `release`, `doc`, `package`, `tmp`, `nextest` (cargo-nextest's) or a target triple.
//!   It is emptied. Cargo's other top-level entries are files (`.rustc_info.json`,
//!   `CACHEDIR.TAG`), which only the emptying of the whole build folder removes. A custom profile's
//!   folder is refused by name: empty the whole build folder instead.
//!
//! Refused by name, before anything is removed, in any ASCII case (the volumes ignore case): a
//! volume root itself; anything deeper; the run service's and the tools' own entries; the stable
//! build's folders; sccache's cache; a folder named like a lock; a hidden entry of the volume; a
//! file; the build folder this command runs from. The main checkout's warm build
//! (`hylla-build-main` and its `-tauri`/`-mobile` siblings) is refused unless `--main-build` is
//! given. Then `lsof +D` must run and find nothing open, and cargo's locks in each profile folder
//! are taken as `build-trim` takes them; a lock a build holds refuses the folder. Cargo's lock files
//! are never removed, so a build that starts meanwhile waits on them. A refused folder never stops
//! the others.
//!
//! The judgement records the device and inode of the build folder (the volume root's child) and
//! of the folder named before its shape checks, and confirms them after. A `--delete` run opens
//! the build folder from the volume root without following a link, checks both against what was
//! judged, takes cargo's locks and removes every entry relative to that open handle (`openat`,
//! `unlinkat`), never through a path; after the locks and before each removal both paths are read
//! again by `lstat`. A folder swapped or replaced by a link meanwhile is refused: "it changed while
//! the command ran". The handle removal exists only on macOS, where the build volumes are: on any
//! other system a `--delete` run is refused before anything is judged, and a dry run works.
//!
//! An entry on another device than the build folder, a volume mounted inside it, is never
//! entered or removed: the folder is refused ("is on another volume") and nothing more in it is
//! removed. A build folder on another device than its volume root is refused the same way.
//!
//! With `--skip-busy`, a folder that is busy (a cargo build holds its lock, or `lsof` finds a file
//! open in it) is skipped, not refused: one `skipped` line, and it does not make the exit 77. Every
//! other refusal stays one, and an `lsof` that cannot run or warns still refuses: the check fails
//! closed.
//!
//! Known limits, kept on purpose:
//! - "Looks like build output" is a guess by shape: a stray folder that holds `CACHEDIR.TAG`, or a
//!   `debug/` or `release/` with `.fingerprint`, `deps`, or `build` alongside `.cargo-build-lock`,
//!   is removed whole, with whatever else it holds.
//! - A build can start in a folder while it is emptied. Cargo's locks are held only in the profile
//!   folders that exist when the folder is judged, and cargo's lock files are opened by path, so a
//!   build that makes a new profile or target-triple folder, or a tool that takes no cargo lock,
//!   is not held off.
//!
//! The filesystem and `lsof` sit behind [`Disk`] and [`OpenCheck`], so the logic is tested with
//! hand-written fakes. Without `--delete` nothing is removed or logged; with it, each folder's
//! verdict is appended to [`LOG_NAME`] on the first volume root as soon as that folder is done.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::MetadataExt as _;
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

/// Where a log that is not UTF-8 is moved aside, beside it, before a new log starts.
pub const BAD_LOG_NAME: &str = "build-empty.log.bad";

/// The log's size limit: past it, the oldest half is cut before a run's first line.
pub const LOG_LIMIT: usize = 1 << 20;

/// The file in a lane's build folder that names the worktree owning it. Twin of `OWNER_MARKER` in
/// `tools/build-clean/src/lib.rs` (hylla-build-clean, in the local tools' own repository), which
/// xtask does not depend on.
pub const OWNER_MARKER: &str = ".hylla-build-owner";

/// The cache-directory tag cargo writes; it stays when a build folder is emptied.
pub const CACHEDIR_TAG: &str = "CACHEDIR.TAG";

/// What an emptied build folder keeps at its top.
const KEEP_ON_EMPTY: [&str; 2] = [OWNER_MARKER, CACHEDIR_TAG];

/// The run service's and the tools' own entries on a volume root.
const TOOL_ENTRIES: [&str; 4] = ["heavy-bin", "heavy-queue", "lane-bin", "serve.sh"];

/// The stable build's folders begin so. Twin of `KEEP_PREFIXES` in
/// `tools/build-clean/src/sweep.rs`.
const STABLE_PREFIX: &str = "hylla-stable-";

/// sccache's cache folder is `/Volumes/HyllaBuild/sccache` (`[cache.disk] dir` in
/// `~/Library/Application Support/Mozilla.sccache/config`, the file `.config/wt.toml` names); any
/// name holding this word is refused, so a moved cache stays safe too.
const SCCACHE: &str = "sccache";

/// Build folders that belong to a checkout though they carry no owner marker: the main checkout's
/// and the gate's. Twin of `KEEP` in `tools/build-clean/src/sweep.rs`.
const KNOWN_LANES: [&str; 6] = [
    "hylla-build-main",
    "hylla-build-main-tauri",
    "hylla-build-main-mobile",
    "hylla-build-wt-batch3",
    "hylla-build-wt-batch3-tauri",
    "hylla-build-wt-batch3-mobile",
];

/// The main checkout's warm build: refused unless `--main-build` is given.
const MAIN_BUILDS: [&str; 3] = [
    "hylla-build-main",
    "hylla-build-main-tauri",
    "hylla-build-main-mobile",
];

/// Why the main checkout's warm build is refused without `--main-build`.
const MAIN_BUILD_REFUSAL: &str = "it is the main checkout's warm build (hylla-build-main or its -tauri/-mobile sibling); freeing it loses that warm build and the next tool install rebuilds it; pass --main-build to free it";

/// The siblings cargo makes beside a lane's build folder for the two Tauri crates. Twin of
/// `SIBLING_SUFFIXES` in `tools/build-clean/src/lib.rs`.
const SIBLING_SUFFIXES: [&str; 2] = ["-tauri", "-mobile"];

/// The folders cargo (and cargo-nextest) make at a build folder's top level, a target triple aside.
const TOP_FOLDERS: [&str; 6] = ["debug", "release", "doc", "package", "tmp", "nextest"];

/// The exit code of a run that refused a folder: a rule's refusal.
pub const EXIT_REFUSED: i32 = 77;

/// The exit code of a run that hit an I/O failure.
pub const EXIT_IO: i32 = 1;

pub const USAGE: &str =
    "usage: cargo xtask build-empty <folder>... [--delete] [--skip-busy] [--main-build]
Each folder is a build folder directly on /Volumes/HyllaBuild or /Volumes/HyllaGate, or its debug,
release, doc, package, tmp, nextest or target-triple folder. A lane's build folder is emptied and
keeps its owner marker; a stray one is removed whole. A folder that holds another volume (a mount)
is refused. Without --delete nothing is removed. With
--skip-busy a folder a cargo build holds or with an open file is skipped, not refused. The main
checkout's warm build (hylla-build-main and its -tauri/-mobile siblings) is freed only with
--main-build; the next tool install then rebuilds it.";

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
    /// The device and inode of `path`, by `lstat`.
    fn id(&self, path: &Path) -> io::Result<Id>;
    /// Opens `target` for removal: refuses with [`Reopen::Changed`] when its build folder or the
    /// folder itself is no longer what was judged.
    fn open_target(&self, target: &Target) -> std::result::Result<Box<dyn Opened + '_>, Reopen>;
    /// Takes cargo's locks that exist in each profile folder in or at `folder`, making none: a dry
    /// run's. A `--delete` run takes them through [`Opened::hold_locks`].
    fn hold_locks(&self, folder: &Path) -> std::result::Result<Vec<fs::File>, Locks>;
    /// Readies the log at `path` before a run's first line: cuts its oldest half once it passes
    /// [`LOG_LIMIT`], and moves a log that is not UTF-8 aside to [`BAD_LOG_NAME`]. The text is a
    /// line to print when it moved the log aside.
    fn start_log(&self, path: &Path) -> io::Result<Option<String>>;
    /// Appends `line` and a line end to the log at `path`, in one write.
    fn append_log(&self, path: &Path, line: &str) -> io::Result<()>;
}

/// A file's identity: its device and inode.
pub type Id = (u64, u64);

/// A target opened for removal.
pub trait Opened {
    /// Removes `path`, inside the target: a folder whole, a file or a symlink itself, never
    /// through a link. The target is checked again first.
    fn remove(&self, path: &Path) -> std::result::Result<(), Reopen>;
    /// Takes cargo's locks in each profile folder of the target, making a missing lock file only
    /// inside the folder opened, then checks the target again.
    fn hold_locks(&self) -> std::result::Result<Vec<fs::File>, Locks>;
}

/// Why a target could not be opened or a path in it removed.
#[derive(Debug)]
pub enum Reopen {
    /// The build folder or the folder named is no longer what was judged; the text says how.
    #[cfg_attr(
        not(target_os = "macos"),
        allow(dead_code, reason = "only the macOS handle removal finds a change")
    )]
    Changed(String),
    /// This entry is on another volume than the build folder (a volume mounted inside it):
    /// nothing in it is removed. The path is relative to the target, or absolute.
    #[cfg_attr(
        not(target_os = "macos"),
        allow(
            dead_code,
            reason = "only the macOS handle removal finds another volume"
        )
    )]
    OtherVolume(PathBuf),
    /// Another failure.
    Failed(io::Error),
}

/// Why cargo's locks in a folder were not taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Locks {
    /// A cargo build holds one; the text names it.
    Held(String),
    /// The target is no longer what was judged; the text says how.
    Changed(String),
    /// The locks could not be taken for another reason; the text says why.
    Failed(String),
}

impl From<Reopen> for Locks {
    fn from(e: Reopen) -> Self {
        match e {
            Reopen::Changed(why) => Self::Changed(why),
            Reopen::OtherVolume(p) => Self::Failed(format!("{} is on another volume", p.display())),
            Reopen::Failed(e) => Self::Failed(e.to_string()),
        }
    }
}

/// What the open-file check found in a folder. Twin of `OpenFiles` in
/// `tools/build-clean/src/sweep.rs`.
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
    /// The canonical folder the running program sits in, when known; the build folder that holds
    /// it is refused.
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
    /// The build folder that holds it, the volume root's child; `path` itself for a whole one.
    pub build: PathBuf,
    /// The identities judged: of `build`, then of `path`.
    pub ids: (Id, Id),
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
/// The names are compared in lower case: the volumes ignore case, so `HEAVY-BIN` is `heavy-bin`.
fn refused_name(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    let name = lower.as_str();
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

/// Whether `name` is the main checkout's warm build, in any ASCII case.
fn is_main_build(name: &str) -> bool {
    MAIN_BUILDS.iter().any(|m| m.eq_ignore_ascii_case(name))
}

/// Whether `arg` holds a control character, which could forge a log line.
fn has_control(arg: &Path) -> bool {
    arg.as_os_str().as_bytes().iter().any(u8::is_ascii_control)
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
        KNOWN_LANES.iter().any(|k| k.eq_ignore_ascii_case(n))
            || is_kind(disk, &root.join(n).join(OWNER_MARKER), Kind::File)
    };
    claimed(name)
        || SIBLING_SUFFIXES
            .iter()
            .filter_map(|s| name.strip_suffix(s))
            .any(|base| !base.is_empty() && claimed(base))
}

/// Whether `folder` looks like a cargo build folder: it holds `CACHEDIR.TAG`, or a `debug/` or
/// `release/` with `.fingerprint`, `deps`, or `build` alongside `.cargo-build-lock`.
fn looks_like_build_output(disk: &dyn Disk, folder: &Path) -> bool {
    is_kind(disk, &folder.join(CACHEDIR_TAG), Kind::File)
        || ["debug", "release"].iter().any(|p| {
            let profile = folder.join(p);
            is_kind(disk, &profile, Kind::Dir)
                && (is_kind(disk, &profile.join(".fingerprint"), Kind::Dir)
                    || is_kind(disk, &profile.join("deps"), Kind::Dir)
                    || (is_kind(disk, &profile.join("build"), Kind::Dir)
                        && is_kind(disk, &profile.join(".cargo-build-lock"), Kind::File)))
        })
}

/// Judges one argument by its canonical path: the folder to free, or the one sentence that says
/// why it is refused. Nothing is removed here. `main_build` lets the main checkout's warm build
/// pass.
pub fn judge(
    disk: &dyn Disk,
    open: &dyn OpenCheck,
    place: &Place,
    arg: &Path,
    main_build: bool,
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
    if is_main_build(child_name) && !main_build {
        return Err(MAIN_BUILD_REFUSAL.into());
    }
    let child = root.join(child_name);
    // The identities are taken before the shape checks and confirmed after them, so a folder
    // renamed onto the name while it is checked is refused.
    let id = |p: &Path| {
        disk.id(p)
            .map_err(|e| Refusal::from(format!("it could not be read ({e})")))
    };
    let ids = (id(&child)?, id(&real)?);
    if !is_kind(disk, &child, Kind::Dir) {
        return Err("it is a file directly under a volume root, never a build folder".into());
    }
    if place
        .own_build
        .as_deref()
        .is_some_and(|own| own.starts_with(&child))
    {
        return Err("it is the build folder this command runs from, which cargo holds while it runs; free it from another checkout".into());
    }
    let claimed = is_claimed(disk, root, child_name);
    if !claimed && !looks_like_build_output(disk, &child) {
        return Err("it does not look like build output (no CACHEDIR.TAG, and no debug/ or release/ with .fingerprint, deps, or build alongside .cargo-build-lock)".into());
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
    if (id(&child)?, id(&real)?) != ids {
        return Err(changed("it is another entry than the one checked").into());
    }
    match open.check(&real) {
        Open::Clear => Ok(Target {
            path: real,
            action,
            build: child,
            ids,
        }),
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
    /// Let the main checkout's warm build be freed.
    pub main_build: bool,
}

/// One run's report, and the log its lines go to.
struct Run<'a> {
    disk: &'a dyn Disk,
    place: &'a Place,
    stamp: String,
    skip_busy: bool,
    /// Whether lines still go to the log: a `--delete` run whose log has not failed.
    logging: bool,
    r: Report,
}

impl Run<'_> {
    /// Records one folder's log line and, in a `--delete` run, appends it to the log at once.
    fn log(&mut self, path: &str, bytes: u64, verdict: &str) {
        let line = format!("{}\t{path}\t{bytes}\t{verdict}", self.stamp);
        if self.logging
            && let Err(e) = self.disk.append_log(&self.place.log, &line)
        {
            self.log_failed(&e);
        }
        self.r.log.push(line);
    }

    /// The log could not be written: the run fails, and writes no more lines to it.
    fn log_failed(&mut self, e: &io::Error) {
        self.logging = false;
        self.r.failed = true;
        self.r.lines.push(format!(
            "failed to write the log {}: {e}",
            self.place.log.display()
        ));
    }

    /// A refused or, under `--skip-busy`, skipped folder; `bytes` were freed before it stopped.
    fn refuse(&mut self, shown: &str, refusal: Refusal, bytes: u64) {
        let Refusal { why, busy } = refusal;
        let verdict = if busy && self.skip_busy {
            self.r.skipped += 1;
            "skipped"
        } else {
            self.r.refused = true;
            "refused"
        };
        self.r.lines.push(format!("{verdict} {shown}: {why}"));
        self.log(shown, bytes, &format!("{verdict}: {why}"));
    }

    /// A folder whose freeing failed on I/O; `bytes` were freed before it stopped.
    fn fail(&mut self, path: &str, why: String, bytes: u64) {
        self.r.failed = true;
        self.r.lines.push(format!("failed {path}: {why}"));
        self.log(path, bytes, &format!("failed: {why}"));
    }
}

/// The refusal of a folder that is no longer what was judged.
fn changed(why: &str) -> String {
    format!("it changed while the command ran ({why}); nothing more in it is removed")
}

/// The refusal a [`Reopen`] other than a plain failure makes, for a folder in `target`.
fn stop_refusal(target: &Target, e: Reopen) -> String {
    match e {
        Reopen::Changed(why) => changed(&why),
        Reopen::OtherVolume(p) => format!(
            "{} is on another volume (a volume mounted inside the build folder): nothing on it is removed, and nothing more in the folder",
            target.path.join(p).display()
        ),
        Reopen::Failed(e) => format!("it could not be read ({e})"),
    }
}

/// Fails with [`Reopen::OtherVolume`] naming `path` unless the device `dev` is the build
/// folder's `volume`: removal never crosses into a volume mounted inside a build folder.
#[cfg(any(target_os = "macos", test))]
fn on_volume(dev: u64, volume: u64, path: &Path) -> std::result::Result<(), Reopen> {
    if dev == volume {
        Ok(())
    } else {
        Err(Reopen::OtherVolume(path.to_path_buf()))
    }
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
    let Flags {
        delete,
        skip_busy,
        main_build,
    } = flags;
    let mut run = Run {
        disk,
        place,
        stamp: crate::gate_stamp::utc(now),
        skip_busy,
        logging: delete,
        r: Report::default(),
    };
    let forged: Vec<&PathBuf> = args.iter().filter(|a| has_control(a)).collect();
    if !forged.is_empty() {
        run.r.refused = true;
        for a in forged {
            run.r.lines.push(format!(
                "refused {:?}: it holds a control character (a newline, a tab or another), which could forge a log line",
                a.as_os_str()
            ));
        }
        run.r.lines.push(
            "nothing judged, removed or logged: no folder is freed in a run with such an argument"
                .into(),
        );
        return run.r;
    }
    if delete {
        match disk.start_log(&place.log) {
            Ok(Some(note)) => run.r.lines.push(note),
            Ok(None) => {}
            Err(e) => run.log_failed(&e),
        }
    }
    for arg in args {
        let shown_arg = arg.display().to_string();
        let target = match judge(disk, open, place, arg, main_build) {
            Ok(t) => t,
            Err(refusal) => {
                run.refuse(&shown_arg, refusal, 0);
                continue;
            }
        };
        let path = target.path.display().to_string();
        let opened = if delete {
            match disk.open_target(&target) {
                Ok(o) => Some(o),
                Err(Reopen::Failed(e)) => {
                    run.fail(&path, format!("could not open it: {e}"), 0);
                    continue;
                }
                Err(e) => {
                    run.refuse(&shown_arg, stop_refusal(&target, e).into(), 0);
                    continue;
                }
            }
        } else {
            None
        };
        let locks = match &opened {
            Some(o) => o.hold_locks(),
            None => disk.hold_locks(&target.path),
        };
        let _locks = match locks {
            Ok(locks) => locks,
            Err(Locks::Held(e)) => {
                let why = format!("a cargo build holds it: {e}");
                run.refuse(&shown_arg, Refusal { why, busy: true }, 0);
                continue;
            }
            Err(Locks::Changed(why)) => {
                run.refuse(&shown_arg, changed(&why).into(), 0);
                continue;
            }
            Err(Locks::Failed(e)) => {
                let why = format!("cargo's locks in it could not be taken: {e}");
                run.refuse(&shown_arg, why.into(), 0);
                continue;
            }
        };
        let paths = match plan(disk, &target) {
            Ok(p) => p,
            Err(e) => {
                run.fail(&path, format!("could not list it: {e}"), 0);
                continue;
            }
        };
        let bytes = match disk.size(&paths) {
            Ok(b) => b,
            Err(e) => {
                run.fail(&path, format!("could not measure it: {e}"), 0);
                continue;
            }
        };
        let (would, did) = match target.action {
            Action::Empty { .. } => ("would empty", "emptied"),
            Action::Remove => ("would remove", "removed"),
        };
        let Some(opened) = opened else {
            run.r.bytes += bytes;
            run.r.lines.push(format!(
                "{would} {path}: {} GiB ({})",
                gib(bytes),
                shown(&target.path, &paths)
            ));
            continue;
        };
        let mut stop = None;
        for p in &paths {
            if let Err(e) = opened.remove(p) {
                stop = Some((p, e));
                break;
            }
        }
        drop(opened);
        let Some((p, e)) = stop else {
            run.r.bytes += bytes;
            run.r
                .lines
                .push(format!("{did} {path}: {} GiB", gib(bytes)));
            run.log(&path, bytes, did);
            continue;
        };
        let left: Vec<PathBuf> = paths
            .iter()
            .filter(|p| !is_kind(disk, p, Kind::Missing))
            .cloned()
            .collect();
        let freed = bytes.saturating_sub(disk.size(&left).unwrap_or(bytes));
        run.r.bytes += freed;
        let before = format!("{} GiB freed before it stopped", gib(freed));
        match e {
            Reopen::Failed(e) => {
                let why = format!("could not remove {}: {e}; {before}", p.display());
                run.fail(&path, why, freed);
            }
            e => {
                let why = format!("{}; {before}", stop_refusal(&target, e));
                run.refuse(&shown_arg, why.into(), freed);
            }
        }
    }
    let mut r = run.r;
    let skipped = if skip_busy {
        format!("; {} skipped as busy", r.skipped)
    } else {
        String::new()
    };
    if delete {
        r.lines
            .push(format!("freed {} GiB in all{skipped}", gib(r.bytes)));
    } else {
        r.lines.push(format!(
            "dry run, nothing removed; --delete would free {} GiB in all{skipped}",
            gib(r.bytes)
        ));
    }
    r
}

/// The log's text after the oldest half is cut, when `text` passes `limit` bytes: it starts at
/// the first whole line in its second half. The cut falls just after a line end, so never inside
/// a character.
pub fn cut_log(text: &str, limit: usize) -> &str {
    if text.len() <= limit {
        return text;
    }
    let half = text.len() / 2;
    match text.as_bytes()[half..].iter().position(|b| *b == b'\n') {
        Some(i) => &text[half + i + 1..],
        None => "",
    }
}

/// What a run's first line does to the old log.
#[derive(Debug, PartialEq, Eq)]
pub enum Tidy<'a> {
    /// It stays as it is.
    Keep,
    /// It is rewritten to this text, its oldest half cut.
    Cut(&'a str),
    /// It is not UTF-8: it is moved aside and a new log starts.
    Bad,
}

/// What the old log `old` needs before a run's first line, under `limit` bytes.
pub fn tidy_log(old: &[u8], limit: usize) -> Tidy<'_> {
    match std::str::from_utf8(old) {
        Err(_) => Tidy::Bad,
        Ok(text) if text.len() <= limit => Tidy::Keep,
        Ok(text) => Tidy::Cut(cut_log(text, limit)),
    }
}

/// The options that open the log, never through a symlink on macOS.
#[cfg(target_os = "macos")]
fn log_options() -> fs::OpenOptions {
    let mut options = fs::OpenOptions::new();
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NOFOLLOW);
    options
}

/// The options that open the log, never through a symlink on macOS.
#[cfg(not(target_os = "macos"))]
fn log_options() -> fs::OpenOptions {
    fs::OpenOptions::new()
}

/// Fails with [`Reopen::Changed`] unless the target's build folder and the folder itself are, by
/// `lstat`, still the entries judged.
#[cfg(target_os = "macos")]
fn still_judged(target: &Target) -> std::result::Result<(), Reopen> {
    let checks = [
        (&target.build, target.ids.0, "the build folder"),
        (&target.path, target.ids.1, "the folder named"),
    ];
    for (path, id, what) in checks {
        match fs::symlink_metadata(path) {
            Ok(m) if m.file_type().is_symlink() => {
                return Err(Reopen::Changed(format!("{what} is a symlink now")));
            }
            Ok(m) if (m.dev(), m.ino()) != id => {
                return Err(Reopen::Changed(format!("{what} is another entry now")));
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Err(Reopen::Changed(format!("{what} is gone")));
            }
            Err(e) => return Err(Reopen::Failed(e)),
        }
    }
    Ok(())
}

/// Opens `target` for removal through a handle, after a re-read by `lstat`.
#[cfg(target_os = "macos")]
fn open_real(target: &Target) -> std::result::Result<RealOpened, Reopen> {
    still_judged(target)?;
    Ok(RealOpened {
        handle: at::Handle::open(target)?,
        target: target.clone(),
    })
}

/// A target the real filesystem opened: the removals go through `handle`.
#[cfg(target_os = "macos")]
struct RealOpened {
    target: Target,
    handle: at::Handle,
}

#[cfg(target_os = "macos")]
impl Opened for RealOpened {
    fn remove(&self, path: &Path) -> std::result::Result<(), Reopen> {
        still_judged(&self.target)?;
        let rel = path.strip_prefix(&self.target.path).map_err(|_| {
            Reopen::Failed(io::Error::other(format!(
                "{} lies outside the folder judged",
                path.display()
            )))
        })?;
        if rel.as_os_str().is_empty() {
            self.handle.remove_whole()
        } else {
            self.handle.remove(rel)
        }
    }

    fn hold_locks(&self) -> std::result::Result<Vec<fs::File>, Locks> {
        self.hold_locks_then(&|| {})
    }
}

#[cfg(target_os = "macos")]
impl RealOpened {
    /// [`Opened::hold_locks`], running `after_locks` once every lock is taken and before the
    /// target is checked again: the seam a test changes the target in.
    fn hold_locks_then(&self, after_locks: &dyn Fn()) -> std::result::Result<Vec<fs::File>, Locks> {
        still_judged(&self.target)?;
        let mut held = Vec::new();
        for folder in lock_folders(&self.target.path) {
            held.extend(self.lock_in(&folder)?);
        }
        after_locks();
        still_judged(&self.target)?;
        Ok(held)
    }

    /// Takes cargo's locks in the profile folder `folder`, opening and making each lock file
    /// relative to the open handle, so a folder swapped for a link gets no file made through it.
    fn lock_in(&self, folder: &Path) -> std::result::Result<Vec<fs::File>, Locks> {
        let rel = folder.strip_prefix(&self.target.path).map_err(|_| {
            Locks::Changed(format!(
                "{} lies outside the folder judged",
                folder.display()
            ))
        })?;
        self.handle.hold_locks(rel)
    }
}

/// The folders whose cargo locks freeing `folder` holds: `folder` itself when it is a profile
/// folder, then each profile folder in it, as `build-trim` finds them.
fn lock_folders(folder: &Path) -> Vec<PathBuf> {
    let is_profile = ["incremental", "deps", ".fingerprint"]
        .iter()
        .any(|s| is_real_dir(&folder.join(s)))
        || crate::build_trim::has_cargo_lock_path(folder);
    let mut folders = profile_dirs(folder);
    if is_profile {
        folders.insert(0, folder.to_path_buf());
    }
    folders
}

/// The [`Locks`] error of [`hold_cargo_locks`].
fn lock_error(e: anyhow::Error) -> Locks {
    if e.is::<LockHeld>() {
        Locks::Held(e.to_string())
    } else {
        Locks::Failed(e.to_string())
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

    fn id(&self, path: &Path) -> io::Result<Id> {
        let m = fs::symlink_metadata(path)?;
        Ok((m.dev(), m.ino()))
    }

    #[cfg(target_os = "macos")]
    fn open_target(&self, target: &Target) -> std::result::Result<Box<dyn Opened + '_>, Reopen> {
        Ok(Box::new(open_real(target)?))
    }

    /// Never reached: [`run`] refuses a `--delete` run off macOS before anything is judged.
    #[cfg(not(target_os = "macos"))]
    fn open_target(&self, _target: &Target) -> std::result::Result<Box<dyn Opened + '_>, Reopen> {
        Err(Reopen::Failed(io::Error::other(DELETE_OFF_MACOS)))
    }

    fn hold_locks(&self, folder: &Path) -> std::result::Result<Vec<fs::File>, Locks> {
        let mut held = Vec::new();
        for f in lock_folders(folder) {
            held.extend(hold_cargo_locks(&f, false).map_err(lock_error)?);
        }
        Ok(held)
    }

    fn start_log(&self, path: &Path) -> io::Result<Option<String>> {
        let old = match self.kind(path)? {
            Kind::Missing => return Ok(None),
            Kind::File => fs::read(path)?,
            Kind::Dir | Kind::Link => {
                return Err(io::Error::other(
                    "the log is no regular file; nothing written",
                ));
            }
        };
        match tidy_log(&old, LOG_LIMIT) {
            Tidy::Keep => Ok(None),
            Tidy::Cut(text) => {
                log_options()
                    .write(true)
                    .truncate(true)
                    .open(path)?
                    .write_all(text.as_bytes())?;
                Ok(None)
            }
            Tidy::Bad => {
                let bad = path.with_file_name(BAD_LOG_NAME);
                fs::rename(path, &bad)?;
                Ok(Some(format!(
                    "the log {} was not UTF-8: it was moved aside to {} and a new log started",
                    path.display(),
                    bad.display()
                )))
            }
        }
    }

    fn append_log(&self, path: &Path, line: &str) -> io::Result<()> {
        log_options()
            .append(true)
            .create(true)
            .open(path)?
            .write_all(format!("{line}\n").as_bytes())
    }
}

/// The macOS `lsof`, by absolute path so no PATH entry can stand in for it.
const LSOF: &str = "/usr/sbin/lsof";

/// `lsof +D`. Twin of `lsof_open_files` in `tools/build-clean/src/sweep.rs`.
pub struct Lsof;

#[cfg(target_os = "macos")]
impl Lsof {
    /// During prune the worker itself holds the Cargo locks. Keep every other PID
    /// in the directory search; warnings still mean the search was incomplete.
    pub(super) fn scoped_check(
        &self,
        folder: &Path,
        locked: bool,
        left: std::time::Duration,
    ) -> Open {
        match xtask::heavy_queue::command_runner::scoped_lsof_output(folder, locked, left) {
            Ok(out) => read_lsof(out.status, &out.stdout, &out.stderr),
            Err(why) => Open::Unknown(why),
        }
    }
}

impl OpenCheck for Lsof {
    fn check(&self, folder: &Path) -> Open {
        match Command::new(LSOF).args(["-t", "+D"]).arg(folder).output() {
            Ok(out) => read_lsof(out.status, &out.stdout, &out.stderr),
            Err(e) => Open::Unknown(format!("could not run {LSOF}: {e}")),
        }
    }
}

/// Reads `lsof -t` output, failing closed. Any warning on stderr makes it unknown, since a
/// warning can mean a part of the folder was not read. Found: pids on stdout, exit 0 or 1 (macOS
/// lsof exits 1 for a `+D` search even when it found some). Nothing found: no output, exit 1, as
/// lsof(8) documents. Anything else is unknown. Twin of `read_lsof` in
/// `tools/build-clean/src/sweep.rs`.
fn read_lsof(status: ExitStatus, stdout: &[u8], stderr: &[u8]) -> Open {
    let said = String::from_utf8_lossy(stderr);
    let unknown = || Open::Unknown(format!("{LSOF} {status}: {}", said.trim()));
    if !said.trim().is_empty() {
        return unknown();
    }
    let Ok(out) = std::str::from_utf8(stdout) else {
        return unknown();
    };
    let pids: Vec<&str> = out.split_whitespace().collect();
    match (status.code(), pids.is_empty()) {
        (Some(0 | 1), false) => Open::Some(format!("pids {}", pids.join(","))),
        (Some(1), true) => Open::Clear,
        _ => unknown(),
    }
}

/// Why a `--delete` run is refused off macOS.
const DELETE_OFF_MACOS: &str = "refused --delete: the build volumes are on a Mac, and the removal through open handles that keeps a swapped folder safe exists only on macOS; nothing judged, removed or logged (a dry run, without --delete, works here)";

/// The refusal of a run with `delete` on a system that is macOS or not, or `None`: only a
/// `--delete` run off macOS is refused.
fn delete_refusal(delete: bool, macos: bool) -> Option<&'static str> {
    (delete && !macos).then_some(DELETE_OFF_MACOS)
}

/// The parsed command line: the folders, and the flags.
fn parse_args(args: &[String]) -> Result<(Vec<PathBuf>, Flags)> {
    let (mut folders, mut flags) = (Vec::new(), Flags::default());
    for a in args {
        match a.as_str() {
            "--delete" => flags.delete = true,
            "--skip-busy" => flags.skip_busy = true,
            "--main-build" => flags.main_build = true,
            flag if flag.starts_with("--") => bail!("unknown flag {flag}\n{USAGE}"),
            path => folders.push(PathBuf::from(path)),
        }
    }
    if folders.is_empty() {
        bail!("a folder is needed\n{USAGE}");
    }
    Ok((folders, flags))
}

/// The canonical folder the running program sits in: `<build>/<profile>`, or
/// `<build>/<triple>/<profile>` for a cross build. The build folder that holds it is refused.
fn own_build() -> Option<PathBuf> {
    let exe = fs::canonicalize(std::env::current_exe().ok()?).ok()?;
    Some(exe.parent()?.to_path_buf())
}

/// `cargo xtask build-empty`: prints each line and returns the exit code.
pub fn run(args: &[String]) -> Result<i32> {
    let (folders, flags) = parse_args(args)?;
    if let Some(why) = delete_refusal(flags.delete, cfg!(target_os = "macos")) {
        println!("{why}");
        return Ok(EXIT_REFUSED);
    }
    let place = Place {
        roots: ROOTS
            .iter()
            .filter_map(|r| fs::canonicalize(r).ok())
            .collect(),
        log: Path::new(ROOTS[0]).join(LOG_NAME),
        own_build: own_build(),
    };
    run_at(&place, &folders, flags)
}

#[cfg(target_os = "macos")]
pub(super) fn scoped(root: &Path, folders: &[PathBuf]) -> Result<i32> {
    let place = Place {
        roots: vec![root.to_owned()],
        log: if ROOTS.iter().any(|path| Path::new(path) == root) {
            Path::new(ROOTS[0]).join(LOG_NAME)
        } else {
            root.join(LOG_NAME)
        },
        own_build: own_build(),
    };
    run_at(
        &place,
        folders,
        Flags {
            delete: true,
            skip_busy: true,
            main_build: false,
        },
    )
}

fn run_at(place: &Place, folders: &[PathBuf], flags: Flags) -> Result<i32> {
    let folders = folders
        .iter()
        .map(std::path::absolute)
        .collect::<io::Result<Vec<_>>>()?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let report = run_with(&RealDisk, &Lsof, place, &folders, flags, now);
    for line in &report.lines {
        println!("{line}");
    }
    Ok(report.exit_code())
}

#[cfg(target_os = "macos")]
mod at;

#[cfg(test)]
mod tests;
