//! Per-worktree scratch build folders: claim one when worktrunk creates a worktree (or adopt one
//! made before its worktree was claimed), and delete it when worktrunk removes the worktree,
//! unless a file is open in it. `check_free` refuses before the removal while a file is open, so
//! worktrunk stops with the worktree still in place. `basedirs` keeps sccache's list of lane
//! folders in step with claim and release.
//!
//! Git is the authority on whether a worktree still exists. The owner marker inside a build
//! folder is only a cross-check, so a stale or copied marker can never cause a delete on its own.
//! Nothing here follows a symlink: a link could point outside the scratch root, and a delete
//! through it would destroy data this tool does not own.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;

use camino::{Utf8Path, Utf8PathBuf};
use serde::{Deserialize, Serialize};

/// File the machine puts in its scratch root to declare it one.
pub const ROOT_MARKER: &str = ".hylla-scratch-root";
/// File in each build folder naming the worktree that owns it.
pub const OWNER_MARKER: &str = ".hylla-build-owner";
/// Name prefix of every build folder this tool creates.
pub const FOLDER_PREFIX: &str = "hylla-build-";
/// Suffixes xtask adds to `CARGO_TARGET_DIR` for the two Tauri crates' own target folders
/// (`with_sibling_target` in `xtask/src/ci_job.rs`). Cargo makes them
/// on first build, so they carry no owner marker: they belong to the build folder they extend.
pub const SIBLING_SUFFIXES: [&str; 2] = ["-tauri", "-mobile"];

pub mod basedirs;
mod sweep;
pub use sweep::{
    Gone, KEEP, KEEP_PREFIXES, Kept, OpenFiles, Outcome, SweepOptions, SweepReport, Swept,
    is_build_name, is_kept_name, lsof_open_files, sweep,
};

/// Every way a command refuses or fails.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no scratch root declared: pass --root <dir> or set CASCADE_SCRATCH_ROOT")]
    NoRootDeclared,
    #[error("refusing scratch root {0:?}: {1}")]
    RootRefused(Utf8PathBuf, &'static str),
    #[error("scratch root {0} is a symlink; refusing to follow it")]
    RootIsSymlink(Utf8PathBuf),
    #[error("another build-folder ownership or cleanup operation holds scratch root {0}")]
    RootBusy(Utf8PathBuf),
    #[error("scratch root {0} is not a directory")]
    RootNotDirectory(Utf8PathBuf),
    #[error("scratch root {0} has no {ROOT_MARKER} marker file; refusing to use it")]
    RootUnmarked(Utf8PathBuf),
    #[error("path {0} is not valid UTF-8")]
    NotUtf8(PathBuf),
    #[error("path {0} contains '..'; refusing to resolve it")]
    ParentComponent(Utf8PathBuf),
    #[error("path {0} has no folder name")]
    NoFolderName(Utf8PathBuf),
    #[error(
        "worktree folder name {name:?} does not slug cleanly (allowed: letters, digits, '.', '_', '-'; must start with a letter or digit)"
    )]
    BadSlug { name: String },
    #[error("worktree {0} is not a directory")]
    WorktreeNotDirectory(Utf8PathBuf),
    #[error("build folder {folder} belongs to worktree {owner}, not {worktree}")]
    OwnedByOther {
        folder: Utf8PathBuf,
        owner: Utf8PathBuf,
        worktree: Utf8PathBuf,
    },
    #[error("build folder {0} exists but has no {OWNER_MARKER} marker; refusing to use it")]
    UnmarkedFolder(Utf8PathBuf),
    #[error("build folder {0} has files open in it ({1}); refusing to adopt or delete it")]
    InUse(Utf8PathBuf, String),
    #[error(
        "build folder {0} could not be checked for open files ({1}); refusing to adopt or delete it"
    )]
    OpenCheckFailed(Utf8PathBuf, String),
    #[error("{0} is on the keep list; refusing to delete it")]
    KeepList(Utf8PathBuf),
    #[error("{0} is a symlink; refusing to follow or delete through it")]
    Symlink(Utf8PathBuf),
    #[error("{0} exists but is not a directory")]
    NotDirectory(Utf8PathBuf),
    #[error("{0} is not directly under the scratch root; refusing to delete it")]
    OutsideRoot(Utf8PathBuf),
    #[error("{0} is not named like a build folder this tool makes; refusing to delete it")]
    NotBuildFolder(Utf8PathBuf),
    #[error("{0} exists but is not a regular file")]
    NotFile(Utf8PathBuf),
    #[error("owner marker {path} is not valid: {source}")]
    BadMarker {
        path: Utf8PathBuf,
        source: serde_json::Error,
    },
    #[error("worktree {worktree} is still listed by git in {repo}; nothing deleted")]
    StillListed {
        worktree: Utf8PathBuf,
        repo: Utf8PathBuf,
    },
    #[error("worktree {worktree} is not listed by git in {repo}; refusing to adopt its folder")]
    NotListed {
        worktree: Utf8PathBuf,
        repo: Utf8PathBuf,
    },
    #[error("worktree {0} still exists on disk; nothing deleted")]
    WorktreeStillExists(Utf8PathBuf),
    #[error("sweep needs at least one --repo to ask git which worktrees exist")]
    NoRepo,
    #[error("`git worktree list` failed in {repo}: {detail}")]
    Git { repo: Utf8PathBuf, detail: String },
    #[error("{path}: {source}")]
    Io {
        path: Utf8PathBuf,
        source: io::Error,
    },
}

pub type Result<T> = std::result::Result<T, Error>;

fn io_err(path: &Utf8Path) -> impl FnOnce(io::Error) -> Error + '_ {
    move |source| Error::Io {
        path: path.to_owned(),
        source,
    }
}

/// Contents of a build folder's owner marker.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Owner {
    pub worktree: Utf8PathBuf,
}

/// A validated scratch root: a real directory, not a symlink, holding the root marker.
#[derive(Debug, Clone)]
pub struct ScratchRoot {
    path: Utf8PathBuf,
}

impl ScratchRoot {
    /// Validates the declared root. `None` means neither the flag nor the environment named one.
    pub fn open(declared: Option<&Utf8Path>) -> Result<Self> {
        let declared = declared.ok_or(Error::NoRootDeclared)?;
        if declared.as_str().is_empty() {
            return Err(Error::RootRefused(declared.to_owned(), "it is empty"));
        }
        // A trailing '/' or '/.' makes the OS resolve the link before lstat sees it, so the
        // check runs on the path rebuilt from its components, which drops both.
        let declared: Utf8PathBuf = declared.components().collect();
        let declared = declared.as_path();
        let meta = fs::symlink_metadata(declared).map_err(io_err(declared))?;
        if meta.file_type().is_symlink() {
            return Err(Error::RootIsSymlink(declared.to_owned()));
        }
        if !meta.is_dir() {
            return Err(Error::RootNotDirectory(declared.to_owned()));
        }
        let path = canonical(declared)?;
        // A sweep deletes direct children of the root, so a root that holds the system or the
        // user's own folders is refused even when someone put a marker there.
        if path.parent().is_none() {
            return Err(Error::RootRefused(path, "it is the file system root"));
        }
        let home = std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .and_then(|h| fs::canonicalize(h).ok());
        if home.as_deref() == Some(path.as_std_path()) {
            return Err(Error::RootRefused(path, "it is the home folder"));
        }
        let marker = path.join(ROOT_MARKER);
        match fs::symlink_metadata(&marker) {
            Ok(m) if m.is_file() => Ok(Self { path }),
            Ok(_) => Err(Error::RootUnmarked(path)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Err(Error::RootUnmarked(path)),
            Err(e) => Err(Error::Io {
                path: marker,
                source: e,
            }),
        }
    }

    /// Hold the root directory itself, outside every cleanup target. No lock file is
    /// created, replaced or unlinked. Keep the handle in the process that mutates the files.
    pub fn try_hold(&self) -> Result<fs::File> {
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW);
        }
        let file = options.open(&self.path).map_err(io_err(&self.path))?;
        match file.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => return Err(Error::RootBusy(self.path.clone())),
            Err(fs::TryLockError::Error(e)) => return Err(io_err(&self.path)(e)),
        }
        Self::open(Some(&self.path))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            let held = file.metadata().map_err(io_err(&self.path))?;
            let named = fs::symlink_metadata(&self.path).map_err(io_err(&self.path))?;
            if (held.dev(), held.ino()) != (named.dev(), named.ino()) {
                return Err(Error::RootRefused(
                    self.path.clone(),
                    "the directory changed",
                ));
            }
        }
        Ok(file)
    }

    pub fn path(&self) -> &Utf8Path {
        &self.path
    }
}

fn to_utf8(path: PathBuf) -> Result<Utf8PathBuf> {
    Utf8PathBuf::from_path_buf(path).map_err(Error::NotUtf8)
}

fn canonical(path: &Utf8Path) -> Result<Utf8PathBuf> {
    to_utf8(fs::canonicalize(path).map_err(io_err(path))?)
}

/// Resolves a path that may no longer exist: the deepest existing ancestor is canonicalized
/// and the missing tail is appended. A removed worktree then compares equal to the canonical
/// path recorded when it was claimed. `..` is refused because it cannot be resolved lexically
/// without guessing what a missing symlink pointed to.
pub fn resolve(path: &Utf8Path) -> Result<Utf8PathBuf> {
    let absolute = to_utf8(std::path::absolute(path).map_err(io_err(path))?)?;
    let mut clean = Utf8PathBuf::new();
    for component in absolute.components() {
        match component {
            camino::Utf8Component::ParentDir => return Err(Error::ParentComponent(absolute)),
            camino::Utf8Component::CurDir => {}
            other => clean.push(other),
        }
    }
    let mut existing = clean.clone();
    let mut tail: Vec<String> = Vec::new();
    loop {
        match fs::canonicalize(&existing) {
            Ok(found) => {
                let mut out = to_utf8(found)?;
                for part in tail.iter().rev() {
                    out.push(part);
                }
                return Ok(out);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let Some(name) = existing.file_name() else {
                    return Err(Error::Io {
                        path: clean,
                        source: e,
                    });
                };
                tail.push(name.to_owned());
                existing.pop();
            }
            Err(e) => {
                return Err(Error::Io {
                    path: existing,
                    source: e,
                });
            }
        }
    }
}

/// The build-folder slug for a worktree folder name, or a refusal if the name would need
/// rewriting beyond lowercasing to be safe as one path component.
pub fn slug(name: &str) -> Result<String> {
    let bad = || Error::BadSlug {
        name: name.to_owned(),
    };
    let first = name.chars().next().ok_or_else(bad)?;
    if !first.is_ascii_alphanumeric() {
        return Err(bad());
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err(bad());
    }
    Ok(name.to_ascii_lowercase())
}

fn folder_for(root: &ScratchRoot, worktree: &Utf8Path) -> Result<Utf8PathBuf> {
    let name = worktree
        .file_name()
        .ok_or_else(|| Error::NoFolderName(worktree.to_owned()))?;
    Ok(root.path.join(format!("{FOLDER_PREFIX}{}", slug(name)?)))
}

/// The build-folder slug of every listed worktree, mapped to that worktree. A worktree whose
/// name does not slug has no build folder, so it names none.
fn live_names(listed: &BTreeSet<Utf8PathBuf>) -> BTreeMap<String, Utf8PathBuf> {
    listed
        .iter()
        .filter_map(|path| Some((slug(path.file_name()?).ok()?, path.clone())))
        .collect()
}

/// Reads a folder's owner marker. `Ok(None)` means the folder has none.
pub fn read_owner(folder: &Utf8Path) -> Result<Option<Owner>> {
    let marker = folder.join(OWNER_MARKER);
    let meta = match fs::symlink_metadata(&marker) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(Error::Io {
                path: marker,
                source: e,
            });
        }
    };
    if meta.file_type().is_symlink() {
        return Err(Error::Symlink(marker));
    }
    if !meta.is_file() {
        return Err(Error::NotFile(marker));
    }
    let bytes = fs::read(&marker).map_err(io_err(&marker))?;
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|source| Error::BadMarker {
            path: marker,
            source,
        })
}

/// What `claim` or `adopt` produced.
#[derive(Debug, PartialEq, Eq)]
pub struct Claim {
    pub folder: Utf8PathBuf,
    /// False when the folder already belonged to this worktree, so nothing was written.
    pub created: bool,
}

/// The canonical path of `worktree`, which must be a directory.
fn worktree_dir(worktree: &Utf8Path) -> Result<Utf8PathBuf> {
    let worktree = canonical(worktree)?;
    if !fs::metadata(&worktree).map_err(io_err(&worktree))?.is_dir() {
        return Err(Error::WorktreeNotDirectory(worktree));
    }
    Ok(worktree)
}

/// Refuses a build folder that is a symlink or not a directory.
fn real_dir(folder: &Utf8Path) -> Result<()> {
    let meta = fs::symlink_metadata(folder).map_err(io_err(folder))?;
    if meta.file_type().is_symlink() {
        return Err(Error::Symlink(folder.to_owned()));
    }
    if !meta.is_dir() {
        return Err(Error::NotDirectory(folder.to_owned()));
    }
    Ok(())
}

/// Creates, or confirms, the build folder owned by `worktree`.
pub fn claim(root: &ScratchRoot, worktree: &Utf8Path) -> Result<Claim> {
    let _hold = root.try_hold()?;
    let worktree = worktree_dir(worktree)?;
    let folder = folder_for(root, &worktree)?;
    match fs::create_dir(&folder) {
        Ok(()) => {
            if let Err(e) = write_owner(&folder, &worktree) {
                // An empty folder without a marker would make every later claim refuse, so take
                // it back; if that also fails the original error is still the one to report.
                let _ = fs::remove_dir(&folder);
                return Err(e);
            }
            Ok(Claim {
                folder,
                created: true,
            })
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            real_dir(&folder)?;
            match read_owner(&folder)? {
                Some(owner) if owner.worktree == worktree => Ok(Claim {
                    folder,
                    created: false,
                }),
                Some(owner) => Err(Error::OwnedByOther {
                    folder,
                    owner: owner.worktree,
                    worktree,
                }),
                None => Err(Error::UnmarkedFolder(folder)),
            }
        }
        Err(e) => Err(Error::Io {
            path: folder,
            source: e,
        }),
    }
}

/// Marks an existing, unmarked build folder as owned by `worktree`, for a folder made before
/// its worktree was claimed. `worktree` must be one git lists for `repo`: `release` deletes a
/// marked folder once its owner is gone, so a marker naming a plain directory would let a
/// stray path delete a live worktree's build state. The folder is the one its worktree's own
/// name gives, so no other worktree's folder can be named. A folder another worktree owns is
/// refused, as `claim` does;
/// one this worktree already owns is left as it is. A folder in use, or one whose open-file
/// check cannot be made, is refused. `open_files` is that check; the binary passes
/// `lsof_open_files`.
///
/// Only the base folder is marked, never its `-tauri` or `-mobile` sibling: `release` reads a
/// marked sibling as another worktree's folder and would never delete it.
pub fn adopt(
    root: &ScratchRoot,
    worktree: &Utf8Path,
    repo: &Utf8Path,
    open_files: &dyn Fn(&Utf8Path) -> OpenFiles,
) -> Result<Claim> {
    let _hold = root.try_hold()?;
    let worktree = worktree_dir(worktree)?;
    if !listed_worktrees(repo)?.contains(&worktree) {
        return Err(Error::NotListed {
            worktree,
            repo: repo.to_owned(),
        });
    }
    let folder = folder_for(root, &worktree)?;
    real_dir(&folder)?;
    match read_owner(&folder)? {
        Some(owner) if owner.worktree == worktree => {
            return Ok(Claim {
                folder,
                created: false,
            });
        }
        Some(owner) => {
            return Err(Error::OwnedByOther {
                folder,
                owner: owner.worktree,
                worktree,
            });
        }
        None => {}
    }
    refuse_open(&folder, open_files)?;
    // `write_owner` creates the marker only if none exists, so a racing adopt fails.
    write_owner(&folder, &worktree)?;
    Ok(Claim {
        folder,
        created: true,
    })
}

fn write_owner(folder: &Utf8Path, worktree: &Utf8Path) -> Result<()> {
    let marker = folder.join(OWNER_MARKER);
    let body = serde_json::to_vec(&Owner {
        worktree: worktree.to_owned(),
    })
    .map_err(|source| Error::BadMarker {
        path: marker.clone(),
        source,
    })?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&marker)
        .map_err(io_err(&marker))?;
    file.write_all(&body).map_err(io_err(&marker))?;
    file.sync_all().map_err(io_err(&marker))
}

/// Every worktree path git lists for `repo`, resolved like `resolve`. Any git failure is an
/// error: reading a failure as "not listed" would let `release` delete a live worktree's folder.
pub fn listed_worktrees(repo: &Utf8Path) -> Result<BTreeSet<Utf8PathBuf>> {
    let git_err = |detail: String| Error::Git {
        repo: repo.to_owned(),
        detail,
    };
    let repo_dir = canonical(repo)?;
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(&repo_dir)
        .args(["worktree", "list", "--porcelain", "-z"])
        // A hook can inherit these from the git process that spawned it; they would point git
        // at another repository than the one named.
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_INDEX_FILE");
    // Without a ceiling, a plain folder inside some other repository would make git search
    // upward and list that repository's worktrees instead of failing.
    match repo_dir.parent() {
        Some(parent) => cmd.env("GIT_CEILING_DIRECTORIES", parent),
        None => cmd.env_remove("GIT_CEILING_DIRECTORIES"),
    };
    let output = cmd
        .output()
        .map_err(|e| git_err(format!("could not run git: {e}")))?;
    if !output.status.success() {
        return Err(git_err(format!(
            "{}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let text = String::from_utf8(output.stdout)
        .map_err(|_| git_err("output is not valid UTF-8".to_owned()))?;
    let mut listed = BTreeSet::new();
    for field in text.split('\0') {
        if let Some(path) = field.strip_prefix("worktree ") {
            listed.insert(resolve(Utf8Path::new(path))?);
        }
    }
    if listed.is_empty() {
        return Err(git_err("git listed no worktrees at all".to_owned()));
    }
    Ok(listed)
}

/// Apparent size in bytes of everything under `path`, never following a symlink.
pub fn size_of(path: &Path) -> io::Result<u64> {
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(next) = stack.pop() {
        let meta = fs::symlink_metadata(&next)?;
        if meta.is_dir() {
            for entry in fs::read_dir(&next)? {
                stack.push(entry?.path());
            }
        } else if meta.is_file() {
            total = total.saturating_add(meta.len());
        }
    }
    Ok(total)
}

/// The paths sccache's basedirs list holds for one lane: its checkout, its build folder, and the
/// folder's `-tauri` and `-mobile` siblings, which need not exist yet.
pub fn lane_paths(worktree: &Utf8Path, folder: &Utf8Path) -> Vec<Utf8PathBuf> {
    let mut paths = vec![worktree.to_owned(), folder.to_owned()];
    paths.extend(SIBLING_SUFFIXES.map(|suffix| Utf8PathBuf::from(format!("{folder}{suffix}"))));
    paths
}

/// The basedirs entries a released lane gives up: `lane_paths`, less any build folder name that is a
/// worktree's own build folder git still lists in `repo`, or a `-tauri` or `-mobile` sibling of
/// one. So lane `<name>-tauri` keeps its entry when lane `<name>` goes, and the other way round.
pub fn released_lane_paths(
    root: &ScratchRoot,
    worktree: &Utf8Path,
    repo: &Utf8Path,
) -> Result<Vec<Utf8PathBuf>> {
    let worktree = resolve(worktree)?;
    let folder = folder_for(root, &worktree)?;
    let live = live_names(&listed_worktrees(repo)?);
    let mut paths = lane_paths(&worktree, &folder);
    let is_live = |rest: &str| {
        live.contains_key(rest)
            || SIBLING_SUFFIXES
                .iter()
                .any(|s| rest.strip_suffix(s).is_some_and(|n| live.contains_key(n)))
    };
    paths.retain(|p| {
        *p == worktree
            || !p
                .file_name()
                .and_then(|n| n.strip_prefix(FOLDER_PREFIX))
                .is_some_and(is_live)
    });
    Ok(paths)
}

/// Refuses, before worktrunk removes `worktree`, while a file is open in its build folder or in a
/// `-tauri` or `-mobile` sibling `release` would delete, or while that check cannot be made. A refusal
/// here stops the removal before anything is gone; `release` runs only after it.
///
/// It refuses nothing `release` would not delete. A folder another worktree owns, one with no owner
/// marker, a symlink or a plain file is not checked: it comes back as a note, and `release` still
/// refuses it later. A worktree whose folder is already gone is checked the same way, so a
/// worktree git still lists after its folder went can still be removed.
pub fn check_free(
    root: &ScratchRoot,
    worktree: &Utf8Path,
    repo: &Utf8Path,
    open_files: &dyn Fn(&Utf8Path) -> OpenFiles,
) -> Result<Vec<String>> {
    let worktree = resolve(worktree)?;
    // A name claim cannot slug has no build folder, so there is nothing to keep it from going.
    let folder = match folder_for(root, &worktree) {
        Ok(folder) => folder,
        Err(e @ (Error::BadSlug { .. } | Error::NoFolderName(_))) => {
            return Ok(vec![format!("{e}; no build folder to check")]);
        }
        Err(e) => return Err(e),
    };
    let live = live_names(&listed_worktrees(repo)?);
    let mut notes = Vec::new();
    let mut candidates = Vec::new();
    match owned_folder(&folder, &worktree) {
        Ok(true) => candidates.push(folder.clone()),
        Ok(false) => {}
        Err(e) => notes.push(format!("{e}; not checked for open files")),
    }
    for suffix in SIBLING_SUFFIXES {
        let sibling = Utf8PathBuf::from(format!("{folder}{suffix}"));
        match sibling_to_release(&sibling, &live) {
            Ok(Some(sibling)) => candidates.push(sibling),
            Ok(None) => {}
            Err(e) => notes.push(format!("{e}; not checked for open files")),
        }
    }
    for candidate in &candidates {
        refuse_open(candidate, open_files)?;
    }
    Ok(notes)
}

/// True when `folder` is a real directory whose marker names `worktree`, false when it does not
/// exist, and the reason `release` would refuse it otherwise.
fn owned_folder(folder: &Utf8Path, worktree: &Utf8Path) -> Result<bool> {
    match fs::symlink_metadata(folder) {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => {
            return Err(Error::Io {
                path: folder.to_owned(),
                source: e,
            });
        }
    }
    real_dir(folder)?;
    match read_owner(folder)? {
        Some(owner) if owner.worktree == worktree => Ok(true),
        Some(owner) => Err(Error::OwnedByOther {
            folder: folder.to_owned(),
            owner: owner.worktree,
            worktree: worktree.to_owned(),
        }),
        None => Err(Error::UnmarkedFolder(folder.to_owned())),
    }
}

/// One deleted build folder.
#[derive(Debug, PartialEq, Eq)]
pub struct Deleted {
    pub folder: Utf8PathBuf,
    pub bytes: u64,
}

/// Deletes the build folder `claim` made for a worktree that is gone from disk and that git no
/// longer lists in `repo`, and its `-tauri` and `-mobile` siblings. An empty list means none
/// of them exists.
///
/// Only the folders `claim` and xtask name for this worktree are ever candidates: a marker
/// copied into some other folder must not make that folder deletable. The on-disk check guards
/// against a wrong `repo`, which would list other worktrees and so never list this one.
///
/// Every refusal comes before any delete, so a refused release deletes nothing: a name on the
/// keep list, a folder in use, or one whose open-file check cannot be made refuses it whole. A
/// sibling whose delete fails leaves the build folder and its owner marker. `open_files` is the
/// open-file check; the binary passes `lsof_open_files`.
pub fn release(
    root: &ScratchRoot,
    worktree: &Utf8Path,
    repo: &Utf8Path,
    open_files: &dyn Fn(&Utf8Path) -> OpenFiles,
) -> Result<Vec<Deleted>> {
    let _hold = root.try_hold()?;
    let worktree = resolve(worktree)?;
    match fs::symlink_metadata(&worktree) {
        Ok(_) => return Err(Error::WorktreeStillExists(worktree)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(Error::Io {
                path: worktree,
                source: e,
            });
        }
    }
    let listed = listed_worktrees(repo)?;
    if listed.contains(&worktree) {
        return Err(Error::StillListed {
            worktree,
            repo: repo.to_owned(),
        });
    }
    let folder = folder_for(root, &worktree)?;
    let live = live_names(&listed);
    // Every check on the folder and its siblings runs before anything is deleted, so a refusal
    // leaves all in place. A sibling's name is on the keep list only when its folder's is.
    refuse_kept(&folder)?;
    let mut siblings = Vec::new();
    for suffix in SIBLING_SUFFIXES {
        let sibling = Utf8PathBuf::from(format!("{folder}{suffix}"));
        if let Some(sibling) = sibling_to_release(&sibling, &live)? {
            siblings.push(sibling);
        }
    }
    let base = match fs::symlink_metadata(&folder) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(Error::Symlink(folder));
            }
            if !meta.is_dir() {
                return Err(Error::NotDirectory(folder));
            }
            match read_owner(&folder)? {
                Some(owner) if owner.worktree == worktree => Some(&folder),
                Some(owner) => {
                    return Err(Error::OwnedByOther {
                        folder,
                        owner: owner.worktree,
                        worktree,
                    });
                }
                None => return Err(Error::UnmarkedFolder(folder)),
            }
        }
        // The folder can be gone while a sibling remains; the sibling still goes.
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => {
            return Err(Error::Io {
                path: folder,
                source: e,
            });
        }
    };
    for candidate in base.into_iter().chain(&siblings) {
        refuse_open(candidate, open_files)?;
    }
    // The folder holds the owner marker, so it goes last: a sibling that cannot be deleted then
    // leaves the marker in place, and a later release or sweep can finish.
    let mut deleted = Vec::with_capacity(siblings.len() + 1);
    for sibling in &siblings {
        deleted.push(delete_folder(root, sibling)?);
    }
    if let Some(base) = base {
        // Reported first, whatever the delete order.
        deleted.insert(0, delete_folder(root, base)?);
    }
    Ok(deleted)
}

/// Refuses a folder whose name is on the built-in keep list.
fn refuse_kept(folder: &Utf8Path) -> Result<()> {
    if folder.file_name().is_some_and(|n| is_kept_name(n, &[])) {
        return Err(Error::KeepList(folder.to_owned()));
    }
    Ok(())
}

/// Refuses a folder in use, or one whose open-file check cannot be made.
fn refuse_open(folder: &Utf8Path, open_files: &dyn Fn(&Utf8Path) -> OpenFiles) -> Result<()> {
    match open_files(folder) {
        OpenFiles::Clear => Ok(()),
        OpenFiles::Some(who) => Err(Error::InUse(folder.to_owned(), who)),
        OpenFiles::Unknown(why) => Err(Error::OpenCheckFailed(folder.to_owned(), why)),
    }
}

/// `Some` when `sibling` is a `-tauri` or `-mobile` folder that `release` deletes with its
/// build folder. A sibling that carries an owner marker, or whose name is a listed worktree's
/// own build folder, is another worktree's folder and is left alone.
fn sibling_to_release(
    sibling: &Utf8Path,
    live: &BTreeMap<String, Utf8PathBuf>,
) -> Result<Option<Utf8PathBuf>> {
    let meta = match fs::symlink_metadata(sibling) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(Error::Io {
                path: sibling.to_owned(),
                source: e,
            });
        }
    };
    if meta.file_type().is_symlink() {
        return Err(Error::Symlink(sibling.to_owned()));
    }
    if !meta.is_dir() {
        return Err(Error::NotDirectory(sibling.to_owned()));
    }
    let own_name = sibling
        .file_name()
        .and_then(|n| n.strip_prefix(FOLDER_PREFIX))
        .is_some_and(|rest| live.contains_key(rest));
    if own_name || read_owner(sibling)?.is_some() {
        return Ok(None);
    }
    Ok(Some(sibling.to_owned()))
}

fn delete_folder(root: &ScratchRoot, folder: &Utf8Path) -> Result<Deleted> {
    let meta = fs::symlink_metadata(folder).map_err(io_err(folder))?;
    if meta.file_type().is_symlink() {
        return Err(Error::Symlink(folder.to_owned()));
    }
    if !meta.is_dir() {
        return Err(Error::NotDirectory(folder.to_owned()));
    }
    if folder.parent() != Some(root.path()) {
        return Err(Error::OutsideRoot(folder.to_owned()));
    }
    let bytes = size_of(folder.as_std_path()).map_err(io_err(folder))?;
    // std's remove_dir_all removes a symlink inside the tree without following it.
    fs::remove_dir_all(folder).map_err(io_err(folder))?;
    Ok(Deleted {
        folder: folder.to_owned(),
        bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claim_and_adopt_refuse_while_a_worker_holds_the_volume_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let volume = Utf8PathBuf::from_path_buf(tmp.path().canonicalize().unwrap()).unwrap();
        fs::write(volume.join(ROOT_MARKER), []).unwrap();
        let root = ScratchRoot::open(Some(&volume)).unwrap();
        let lane = volume.join("wt-fixture");
        fs::create_dir(&lane).unwrap();
        let worker = fs::File::open(&volume).unwrap();
        worker.try_lock().unwrap();
        assert!(matches!(claim(&root, &lane), Err(Error::RootBusy(_))));
        assert!(matches!(
            adopt(&root, &lane, &lane, &|_| unreachable!()),
            Err(Error::RootBusy(_))
        ));
        drop(worker);
        assert!(claim(&root, &lane).unwrap().created);
    }

    fn cleanup_fixture() -> (tempfile::TempDir, ScratchRoot, Utf8PathBuf, Utf8PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let base = Utf8Path::from_path(tmp.path()).unwrap();
        let volume = base.join("volume");
        fs::create_dir(&volume).unwrap();
        fs::write(volume.join(ROOT_MARKER), []).unwrap();
        let root = ScratchRoot::open(Some(&volume)).unwrap();
        let repo = base.join("repo");
        fs::create_dir_all(repo.join(".git/objects")).unwrap();
        fs::create_dir_all(repo.join(".git/refs/heads")).unwrap();
        fs::write(repo.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        let lane = base.join("wt-fixture");
        fs::create_dir(&lane).unwrap();
        claim(&root, &lane).unwrap();
        fs::remove_dir(&lane).unwrap();
        (tmp, root, repo, lane)
    }

    #[test]
    fn release_refuses_contention_then_deletes_under_the_guard() {
        let (_tmp, root, repo, lane) = cleanup_fixture();
        let folder = folder_for(&root, &lane).unwrap();
        let worker = root.try_hold().unwrap();
        assert!(matches!(
            release(&root, &lane, &repo, &|_| unreachable!()),
            Err(Error::RootBusy(_))
        ));
        assert!(folder.join(OWNER_MARKER).is_file());
        drop(worker);
        let deleted = release(&root, &lane, &repo, &|_| {
            assert!(matches!(root.try_hold(), Err(Error::RootBusy(_))));
            OpenFiles::Clear
        })
        .unwrap();
        assert_eq!(deleted.len(), 1);
        assert_eq!(deleted[0].folder, folder);
        assert!(!folder.exists());
    }

    #[test]
    fn sweep_only_requires_the_guard_for_deletion() {
        let (_tmp, root, repo, lane) = cleanup_fixture();
        let folder = folder_for(&root, &lane).unwrap();
        let opts = SweepOptions {
            repos: &[repo],
            keep: &[],
            dry_run: false,
        };
        let worker = root.try_hold().unwrap();
        assert!(matches!(
            sweep(&root, &opts, &|_| unreachable!()),
            Err(Error::RootBusy(_))
        ));
        let preview = SweepOptions {
            dry_run: true,
            ..opts
        };
        let report = sweep(&root, &preview, &|_| OpenFiles::Clear).unwrap();
        assert!(matches!(report.folders[0].outcome, Outcome::WouldDelete(_)));
        assert!(folder.join(OWNER_MARKER).is_file());
        drop(worker);
        let report = sweep(&root, &opts, &|_| {
            assert!(matches!(root.try_hold(), Err(Error::RootBusy(_))));
            OpenFiles::Clear
        })
        .unwrap();
        assert!(matches!(report.folders[0].outcome, Outcome::Deleted(_)));
        assert!(!folder.exists());
    }

    #[test]
    fn slug_accepts_plain_names_and_lowercases() {
        assert_eq!(
            slug("wt-Launcher.2_x").ok(),
            Some("wt-launcher.2_x".to_owned())
        );
    }

    #[test]
    fn slug_refuses_names_needing_rewrite() {
        for name in ["", ".hidden", "-dash", "has space", "a/b", "ü", "a:b"] {
            assert!(matches!(slug(name), Err(Error::BadSlug { .. })), "{name:?}");
        }
    }

    #[test]
    fn resolve_refuses_parent_components() {
        assert!(matches!(
            resolve(Utf8Path::new("/tmp/a/../b")),
            Err(Error::ParentComponent(_))
        ));
    }

    #[test]
    fn resolve_keeps_missing_tail() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = Utf8Path::from_path(dir.path()).expect("utf8");
        let gone = base.join("gone/deeper");
        let resolved = resolve(&gone).expect("resolve");
        assert_eq!(
            resolved,
            canonical(base).expect("canon").join("gone/deeper")
        );
    }
}
