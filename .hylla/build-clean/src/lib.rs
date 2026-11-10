//! Per-worktree scratch build folders: claim one when worktrunk creates a worktree, and delete
//! it when worktrunk removes the worktree.
//!
//! Git is the authority on whether a worktree still exists. The owner marker inside a build
//! folder is only a cross-check, so a stale or copied marker can never cause a delete on its own.
//! Nothing here follows a symlink: a link could point outside the scratch root, and a delete
//! through it would destroy data this tool does not own.

use std::collections::BTreeSet;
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

/// Every way a command refuses or fails.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no scratch root declared: pass --root <dir> or set CASCADE_SCRATCH_ROOT")]
    NoRootDeclared,
    #[error("scratch root {0} is a symlink; refusing to follow it")]
    RootIsSymlink(Utf8PathBuf),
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
    #[error("{0} is a symlink; refusing to follow or delete through it")]
    Symlink(Utf8PathBuf),
    #[error("{0} exists but is not a directory")]
    NotDirectory(Utf8PathBuf),
    #[error("{0} is not directly under the scratch root; refusing to delete it")]
    OutsideRoot(Utf8PathBuf),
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

/// Reads a folder's owner marker. `Ok(None)` means the folder has none.
fn read_owner(folder: &Utf8Path) -> Result<Option<Owner>> {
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

/// What `claim` produced.
#[derive(Debug, PartialEq, Eq)]
pub struct Claim {
    pub folder: Utf8PathBuf,
    /// False when the folder already belonged to this worktree.
    pub created: bool,
}

/// Creates, or confirms, the build folder owned by `worktree`.
pub fn claim(root: &ScratchRoot, worktree: &Utf8Path) -> Result<Claim> {
    let worktree = canonical(worktree)?;
    if !fs::metadata(&worktree).map_err(io_err(&worktree))?.is_dir() {
        return Err(Error::WorktreeNotDirectory(worktree));
    }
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
            let meta = fs::symlink_metadata(&folder).map_err(io_err(&folder))?;
            if meta.file_type().is_symlink() {
                return Err(Error::Symlink(folder));
            }
            if !meta.is_dir() {
                return Err(Error::NotDirectory(folder));
            }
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

/// One deleted build folder.
#[derive(Debug, PartialEq, Eq)]
pub struct Deleted {
    pub folder: Utf8PathBuf,
    pub bytes: u64,
}

/// One direct child of the root, classified without following symlinks.
enum Child {
    Folder(Utf8PathBuf),
    Symlink(Utf8PathBuf),
    Other,
}

fn children(root: &ScratchRoot) -> Result<Vec<Child>> {
    let mut out = Vec::new();
    for entry in root.path.read_dir_utf8().map_err(io_err(&root.path))? {
        let entry = entry.map_err(io_err(&root.path))?;
        let path = entry.path().to_owned();
        if entry.file_name() == ROOT_MARKER {
            continue;
        }
        let kind = entry.file_type().map_err(io_err(&path))?;
        out.push(if kind.is_symlink() {
            Child::Symlink(path)
        } else if kind.is_dir() {
            Child::Folder(path)
        } else {
            Child::Other
        });
    }
    out.sort_by(|a, b| child_path(a).cmp(&child_path(b)));
    Ok(out)
}

fn child_path(child: &Child) -> Option<&Utf8Path> {
    match child {
        Child::Folder(p) | Child::Symlink(p) => Some(p),
        Child::Other => None,
    }
}

/// Deletes the build folder `claim` made for a worktree that is gone from disk and that git no
/// longer lists in `repo`. `Ok(None)` means no such folder exists.
///
/// Only the one folder `claim` names is ever a candidate: a marker copied into some other
/// folder must not make that folder deletable. The on-disk check guards against a wrong
/// `repo`, which would list other worktrees and so never list this one.
pub fn release(
    root: &ScratchRoot,
    worktree: &Utf8Path,
    repo: &Utf8Path,
) -> Result<Option<Deleted>> {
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
    let meta = match fs::symlink_metadata(&folder) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(Error::Io {
                path: folder,
                source: e,
            });
        }
    };
    if meta.file_type().is_symlink() {
        return Err(Error::Symlink(folder));
    }
    if !meta.is_dir() {
        return Err(Error::NotDirectory(folder));
    }
    match read_owner(&folder)? {
        Some(owner) if owner.worktree == worktree => delete_folder(root, &folder).map(Some),
        Some(owner) => Err(Error::OwnedByOther {
            folder,
            owner: owner.worktree,
            worktree,
        }),
        None => Err(Error::UnmarkedFolder(folder)),
    }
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

/// A folder `sweep` would delete.
#[derive(Debug, PartialEq, Eq)]
pub enum SweepEntry {
    /// Its marker names a worktree no listed repository has.
    Orphan {
        folder: Utf8PathBuf,
        worktree: Utf8PathBuf,
        bytes: u64,
    },
    /// It has no owner marker at all.
    Unmarked { folder: Utf8PathBuf, bytes: u64 },
}

/// Lists, without deleting, every folder under the root whose owner no repository in `repos`
/// still lists, and every folder with no owner marker.
pub fn sweep_dry_run(root: &ScratchRoot, repos: &[Utf8PathBuf]) -> Result<Vec<SweepEntry>> {
    if repos.is_empty() {
        return Err(Error::NoRepo);
    }
    let mut listed = BTreeSet::new();
    for repo in repos {
        listed.extend(listed_worktrees(repo)?);
    }
    let mut out = Vec::new();
    for child in children(root)? {
        let Child::Folder(folder) = child else {
            continue;
        };
        let size = |f: &Utf8Path| size_of(f.as_std_path()).map_err(io_err(f));
        match read_owner(&folder)? {
            None => {
                let bytes = size(&folder)?;
                out.push(SweepEntry::Unmarked { folder, bytes });
            }
            Some(owner) if !listed.contains(&resolve(&owner.worktree)?) => {
                let bytes = size(&folder)?;
                out.push(SweepEntry::Orphan {
                    folder,
                    worktree: owner.worktree,
                    bytes,
                });
            }
            Some(_) => {}
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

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
