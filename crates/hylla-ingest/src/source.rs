//! The bytes one ingest reads.
//!
//! A git root is read from the checked-out branch's committed tree, never from
//! the work tree: an ingest records one branch, and bytes that exist only on
//! disk — an edit to a tracked file, or an untracked one — are not part of it.
//!
//! Language servers read a [`SourceTree::materialize`] copy rather than the
//! checkout, because a server writes into the tree it is rooted at.
//!
//! A non-git root has no branch; its bytes are the directory itself.
//!
//! Git objects are read in-process through the same hardened open as
//! [`crate::git`]: no subprocess, no filter driver, nothing the repository
//! carries runs.

use std::collections::{BTreeMap, BTreeSet};
use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use thiserror::Error;

use crate::committed_ignore::{CommittedIgnore, IGNORE_FILE};
use crate::git::{self, GitError};

/// Failures opening a [`SourceTree`] or comparing it with the checkout.
#[derive(Debug, Error)]
pub enum SourceError {
    /// The repository could not be opened or read.
    #[error(transparent)]
    Git(#[from] GitError),
    /// The checked-out branch has no `refs/heads/<branch>` ref, or it does not
    /// peel to a commit.
    #[error("the checked-out branch `{branch}` does not resolve to a commit in {root}: {detail}")]
    BranchNotFound {
        /// The repository root.
        root: Utf8PathBuf,
        /// The checked-out branch.
        branch: String,
        /// The gix cause.
        detail: String,
    },
    /// The head commit's tree could not be listed.
    #[error("list tree of `{branch}` at {commit} in {root}: {detail}")]
    Tree {
        /// The repository root.
        root: Utf8PathBuf,
        /// The checked-out branch.
        branch: String,
        /// The head commit.
        commit: String,
        /// The gix cause.
        detail: String,
    },
    /// A tracked path is not UTF-8; every Hylla id and locator is UTF-8.
    #[error("tracked path in `{branch}` is not UTF-8: {path:?}")]
    NonUtf8Path {
        /// The checked-out branch.
        branch: String,
        /// The raw path, lossily rendered for the operator.
        path: String,
    },
    /// A file could not be written into the language-server workspace copy.
    #[error("write language-server workspace file {path}: {source}")]
    WriteWorkspace {
        /// The path inside the workspace copy.
        path: Utf8PathBuf,
        /// The I/O cause.
        #[source]
        source: io::Error,
    },
    /// A blob named by the head tree could not be read.
    #[error("read blob for `{path}` at {commit}: {detail}")]
    ReadBlob {
        /// The root-relative path.
        path: Utf8PathBuf,
        /// The head commit.
        commit: String,
        /// The gix cause.
        detail: String,
    },
    /// A committed `.ignore` file cannot be applied, so what the ingest reads
    /// would not be what the artifact declares.
    #[error("`{path}` in `{branch}` cannot be applied: {detail}")]
    IgnoreFile {
        /// The checked-out branch.
        branch: String,
        /// The root-relative path of the `.ignore` file.
        path: Utf8PathBuf,
        /// What is wrong with it.
        detail: String,
    },
    /// A copy of the checked-out head could not be written.
    #[error("copy the checked-out branch into {path}: {source}")]
    Materialize {
        /// The checkout path being written.
        path: Utf8PathBuf,
        /// The cause.
        #[source]
        source: io::Error,
    },
}

/// `into` joined with tracked `path`, parents created. Only plain relative
/// components pass: a tree entry naming `..` or an absolute path would write
/// outside the checkout.
fn checkout_path(into: &Utf8Path, path: &Utf8Path) -> Result<Utf8PathBuf, SourceError> {
    let plain = path
        .components()
        .all(|c| matches!(c, camino::Utf8Component::Normal(_)));
    let disk = into.join(path);
    if !plain {
        return Err(SourceError::Materialize {
            path: disk,
            source: io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("tracked path `{path}` is not a plain relative path"),
            ),
        });
    }
    if let Some(parent) = disk.parent() {
        std::fs::create_dir_all(parent).map_err(|source| SourceError::Materialize {
            path: parent.to_owned(),
            source,
        })?;
    }
    Ok(disk)
}

#[cfg(unix)]
fn set_executable(path: &Utf8Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = std::fs::metadata(path)?.permissions();
    permissions.set_mode(permissions.mode() | 0o111);
    std::fs::set_permissions(path, permissions)
}

#[cfg(not(unix))]
fn set_executable(_path: &Utf8Path) -> io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn write_link(target: &[u8], path: &Utf8Path) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    std::os::unix::fs::symlink(std::ffi::OsStr::from_bytes(target), path)
}

#[cfg(not(unix))]
fn write_link(_target: &[u8], path: &Utf8Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        format!("symlink {path}: checkouts write symlinks only on unix"),
    ))
}

/// Recursive copy of `from` into `dest`, git's own state excluded and symlinks
/// recreated rather than followed.
fn copy_dir(from: &Utf8Path, dest: &Utf8Path) -> Result<(), SourceError> {
    let write_failed = |path: &Utf8Path| {
        let path = path.to_owned();
        move |source| SourceError::WriteWorkspace { path, source }
    };
    std::fs::create_dir_all(dest.as_std_path()).map_err(write_failed(dest))?;
    let entries = std::fs::read_dir(from.as_std_path()).map_err(write_failed(from))?;
    for entry in entries {
        let entry = entry.map_err(write_failed(from))?;
        let source_path =
            Utf8PathBuf::from_path_buf(entry.path()).map_err(|path| SourceError::NonUtf8Path {
                branch: String::new(),
                path: path.to_string_lossy().into_owned(),
            })?;
        let Some(name) = source_path.file_name() else {
            continue;
        };
        if name == ".git" {
            continue;
        }
        let target = dest.join(name);
        let kind = entry.file_type().map_err(write_failed(&source_path))?;
        if kind.is_symlink() {
            let link = std::fs::read_link(source_path.as_std_path())
                .map_err(write_failed(&source_path))?;
            std::os::unix::fs::symlink(link, target.as_std_path())
                .map_err(write_failed(&target))?;
        } else if kind.is_dir() {
            copy_dir(&source_path, &target)?;
        } else {
            std::fs::copy(source_path.as_std_path(), target.as_std_path())
                .map_err(write_failed(&target))?;
        }
    }
    Ok(())
}

/// A checked-out branch's committed tree, its blobs read once at open.
///
/// Blobs are held rather than the repository: the gix build here keeps its
/// object store thread-local, and ingest reads every tracked file anyway —
/// the checkout comparison touches all of them before any is parsed.
pub struct GitSource {
    root: Utf8PathBuf,
    branch: String,
    commit: gix::ObjectId,
    /// Regular and executable blobs: the only entries ingest reads.
    files: BTreeMap<Utf8PathBuf, Vec<u8>>,
    /// Symlink targets: never read as content, but a server follows them on
    /// disk, so they are part of the checkout comparison.
    links: BTreeMap<Utf8PathBuf, Vec<u8>>,
    /// Blobs committed executable; a materialized checkout keeps the bit, since
    /// a build a server runs may execute them.
    executables: BTreeSet<Utf8PathBuf>,
    /// Blobs the branch's own `.ignore` files leave out of the ingest. They
    /// stay in the checkout copy, since a server's build may still need them.
    ignored: BTreeSet<Utf8PathBuf>,
}

impl std::fmt::Debug for GitSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitSource")
            .field("root", &self.root)
            .field("branch", &self.branch)
            .field("commit", &self.commit)
            .field("files", &self.files.len())
            .field("links", &self.links.len())
            .finish()
    }
}

/// Where a checked source path's bytes are.
enum Located<'a> {
    /// The blob at the checked-out head, already in memory.
    Blob(&'a [u8]),
    /// The canonical file on disk, inside the root.
    Disk(std::path::PathBuf),
}

/// Where one ingest's bytes come from.
#[derive(Debug)]
pub enum SourceTree {
    /// The checked-out branch's head tree in a git work tree.
    Git(GitSource),
    /// A directory with no git repository at its root.
    Dir(Utf8PathBuf),
}

impl SourceTree {
    /// A plain directory source.
    #[must_use]
    pub fn dir(root: impl Into<Utf8PathBuf>) -> Self {
        Self::Dir(root.into())
    }

    /// The declared `branch`'s head tree when `root` is a git work tree,
    /// otherwise the directory. Only `refs/heads/<branch>` is consulted, so a
    /// tag or remote ref of the same name can never stand in for the branch.
    ///
    /// # Errors
    /// [`SourceError::BranchNotFound`] when the branch has no commit;
    /// [`SourceError::Tree`] / [`SourceError::NonUtf8Path`] when its tree
    /// cannot be listed; [`SourceError::Git`] for any other repository failure.
    pub fn open(root: &Utf8Path, branch: &str) -> Result<Self, SourceError> {
        let repo = match git::open_worktree(root) {
            Ok(repo) => repo,
            Err(GitError::NotAGitRepo { .. }) => return Ok(Self::Dir(root.to_owned())),
            Err(e) => return Err(e.into()),
        };
        let (commit_id, entries) = Self::branch_entries(&repo, root, branch)?;

        let mut files = BTreeMap::new();
        let mut links = BTreeMap::new();
        let mut executables = BTreeSet::new();
        for entry in entries {
            let target = if entry.mode.is_blob() {
                &mut files
            } else if entry.mode.is_link() {
                &mut links
            } else {
                continue;
            };
            let path =
                Utf8PathBuf::from(String::from_utf8(entry.filepath.into()).map_err(|e| {
                    SourceError::NonUtf8Path {
                        branch: branch.to_owned(),
                        path: String::from_utf8_lossy(e.as_bytes()).into_owned(),
                    }
                })?);
            let mut blob = repo
                .find_blob(entry.oid)
                .map_err(|e| SourceError::ReadBlob {
                    path: path.clone(),
                    commit: commit_id.to_string(),
                    detail: e.to_string(),
                })?;
            if entry.mode.is_executable() {
                executables.insert(path.clone());
            }
            target.insert(path, blob.take_data());
        }
        let rules = Self::parse_ignore(&files, branch)?;
        let ignored = files
            .keys()
            .filter(|path| rules.ignores(path))
            .cloned()
            .collect();

        Ok(Self::Git(GitSource {
            root: root.to_owned(),
            branch: branch.to_owned(),
            commit: commit_id,
            files,
            links,
            executables,
            ignored,
        }))
    }

    /// The declared `branch`'s committed `.ignore` rules, read from those
    /// blobs alone, so a check that runs before [`Self::open`] reads no
    /// other blob. A directory source has none: its walk reads every ignore
    /// file from disk.
    ///
    /// # Errors
    /// As [`Self::open`].
    pub(crate) fn committed_ignore(
        root: &Utf8Path,
        branch: &str,
    ) -> Result<CommittedIgnore, SourceError> {
        let repo = match git::open_worktree(root) {
            Ok(repo) => repo,
            Err(GitError::NotAGitRepo { .. }) => return Ok(CommittedIgnore::default()),
            Err(e) => return Err(e.into()),
        };
        let (commit_id, entries) = Self::branch_entries(&repo, root, branch)?;
        let mut files = BTreeMap::new();
        for entry in entries {
            let name = entry.filepath.rsplit(|b| *b == b'/').next();
            if !entry.mode.is_blob() || name != Some(IGNORE_FILE.as_bytes()) {
                continue;
            }
            // A path that is not UTF-8 is refused by `Self::open`.
            let Ok(path) = String::from_utf8(entry.filepath.into()) else {
                continue;
            };
            let path = Utf8PathBuf::from(path);
            let mut blob = repo
                .find_blob(entry.oid)
                .map_err(|e| SourceError::ReadBlob {
                    path: path.clone(),
                    commit: commit_id.to_string(),
                    detail: e.to_string(),
                })?;
            files.insert(path, blob.take_data());
        }
        Self::parse_ignore(&files, branch)
    }

    /// The head commit of `refs/heads/<branch>` and every entry of its tree.
    fn branch_entries(
        repo: &gix::Repository,
        root: &Utf8Path,
        branch: &str,
    ) -> Result<(gix::ObjectId, Vec<gix::traverse::tree::recorder::Entry>), SourceError> {
        let branch_not_found = |detail: String| SourceError::BranchNotFound {
            root: root.to_owned(),
            branch: branch.to_owned(),
            detail,
        };
        let full_name = format!("refs/heads/{branch}");
        let mut reference = repo
            .find_reference(full_name.as_str())
            .map_err(|e| branch_not_found(e.to_string()))?;
        let commit = reference
            .peel_to_commit()
            .map_err(|e| branch_not_found(e.to_string()))?;
        let commit_id = commit.id;
        let tree_failed = |detail: String| SourceError::Tree {
            root: root.to_owned(),
            branch: branch.to_owned(),
            commit: commit_id.to_string(),
            detail,
        };
        let tree = commit.tree().map_err(|e| tree_failed(e.to_string()))?;
        let entries = tree
            .traverse()
            .breadthfirst
            .files()
            .map_err(|e| tree_failed(e.to_string()))?;
        Ok((commit_id, entries))
    }

    /// The rules of every `.ignore` blob among `files`.
    fn parse_ignore(
        files: &BTreeMap<Utf8PathBuf, Vec<u8>>,
        branch: &str,
    ) -> Result<CommittedIgnore, SourceError> {
        CommittedIgnore::from_tree(files).map_err(|e| SourceError::IgnoreFile {
            branch: branch.to_owned(),
            path: e.path,
            detail: e.detail,
        })
    }

    /// The directory ids are relative to and the checkout servers read.
    #[must_use]
    pub fn root(&self) -> &Utf8Path {
        match self {
            Self::Git(git) => &git.root,
            Self::Dir(root) => root,
        }
    }

    /// The head commit read, for a git source.
    #[must_use]
    pub fn commit(&self) -> Option<String> {
        match self {
            Self::Git(git) => Some(git.commit.to_string()),
            Self::Dir(_) => None,
        }
    }

    /// Every regular file in the head tree, in path order; `None` for a
    /// directory source, whose file set comes from walking the disk.
    #[must_use]
    pub fn tracked_files(&self) -> Option<impl Iterator<Item = &Utf8Path>> {
        match self {
            Self::Git(git) => Some(git.files.keys().map(Utf8PathBuf::as_path)),
            Self::Dir(_) => None,
        }
    }

    /// [`Self::tracked_files`] less what the tree's own committed `.ignore`
    /// files leave out, as a directory walk of the same tree leaves it out.
    /// The structural walk reads these; the build surfaces, which read past
    /// every ignore file on disk too, read [`Self::tracked_files`].
    #[must_use]
    pub fn declared_files(&self) -> Option<impl Iterator<Item = &Utf8Path>> {
        match self {
            Self::Git(git) => Some(
                git.files
                    .keys()
                    .filter(|path| !git.ignored.contains(*path))
                    .map(Utf8PathBuf::as_path),
            ),
            Self::Dir(_) => None,
        }
    }

    /// The bytes of root-relative `path`: its blob at the checked-out head for a
    /// git source, its disk bytes for a directory source.
    ///
    /// Returns [`io::Error`] so every builder's existing read variant carries
    /// it.
    ///
    /// # Errors
    /// `PermissionDenied` for an absolute or `..` path, or a directory path
    /// resolving outside the root; `NotFound` for a path absent from the head
    /// tree; any disk read failure.
    pub fn read(&self, path: &Utf8Path) -> io::Result<Vec<u8>> {
        match self.located(path)? {
            Located::Blob(bytes) => Ok(bytes.to_vec()),
            Located::Disk(path) => std::fs::read(path),
        }
    }

    /// At most the first `limit` bytes of root-relative `path`, under the
    /// same rules as [`Self::read`]: a caller that decides from a file's start
    /// never reads the rest of a large one. Fewer than `limit` bytes means
    /// the whole file.
    ///
    /// # Errors
    /// As [`Self::read`].
    pub fn read_head(&self, path: &Utf8Path, limit: usize) -> io::Result<Vec<u8>> {
        match self.located(path)? {
            Located::Blob(bytes) => Ok(bytes[..bytes.len().min(limit)].to_vec()),
            Located::Disk(path) => {
                use std::io::Read as _;
                let mut head = Vec::with_capacity(limit);
                std::fs::File::open(path)?
                    .take(u64::try_from(limit).unwrap_or(u64::MAX))
                    .read_to_end(&mut head)?;
                Ok(head)
            }
        }
    }

    /// The size in bytes of root-relative `path`, under the same rules as
    /// [`Self::read`], with no read of its bytes: its blob's length, or its
    /// disk metadata.
    ///
    /// # Errors
    /// As [`Self::read`].
    pub fn size(&self, path: &Utf8Path) -> io::Result<u64> {
        match self.located(path)? {
            Located::Blob(bytes) => Ok(u64::try_from(bytes.len()).unwrap_or(u64::MAX)),
            Located::Disk(path) => Ok(std::fs::metadata(path)?.len()),
        }
    }

    /// Where root-relative `path`'s bytes are, after the checks every read
    /// shares.
    fn located(&self, path: &Utf8Path) -> io::Result<Located<'_>> {
        if path.components().any(|c| c.as_str() == "..") {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("source path `{path}` contains parent traversal"),
            ));
        }
        if path.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("source path `{path}` is absolute; paths are root-relative"),
            ));
        }
        match self {
            Self::Git(git) => git
                .files
                .get(path)
                .map(|bytes| Located::Blob(bytes.as_slice()))
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::NotFound,
                        format!(
                            "`{path}` is not a file in `{}` at {}",
                            git.branch, git.commit
                        ),
                    )
                }),
            Self::Dir(root) => {
                let source = root.join(path);
                let canonical_root = std::fs::canonicalize(root.as_std_path())?;
                let canonical_source = std::fs::canonicalize(source.as_std_path())?;
                if !canonical_source.starts_with(&canonical_root) {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        format!("source path `{path}` resolves outside root `{root}`"),
                    ));
                }
                Ok(Located::Disk(canonical_source))
            }
        }
    }

    /// Whether root-relative `path` is a file (or a link to one) at the
    /// checked-out head for a git source, on disk for a directory source. A path
    /// that [`Self::read`] would refuse is never a file here.
    #[must_use]
    pub fn has_file(&self, path: &Utf8Path) -> bool {
        if path.is_absolute() || path.components().any(|c| c.as_str() == "..") {
            return false;
        }
        match self {
            Self::Git(git) => git.files.contains_key(path) || git.links.contains_key(path),
            Self::Dir(root) => root.join(path).is_file(),
        }
    }

    /// Whether this source is a committed tree, whose untracked and ignored
    /// files neither [`Self::has_file`] nor [`Self::materialize`] consults.
    #[must_use]
    pub fn is_committed_tree(&self) -> bool {
        matches!(self, Self::Git(_))
    }

    /// The checked-out branch, for a git source.
    #[must_use]
    pub fn branch(&self) -> Option<&str> {
        match self {
            Self::Git(git) => Some(&git.branch),
            Self::Dir(_) => None,
        }
    }

    /// Writes the whole source tree into `into`, which the caller has already
    /// created and owns.
    ///
    /// A language server is rooted at the tree it analyses AND WRITES INTO IT —
    /// rust-analyzer materialises a `Cargo.lock` and a `target/` tree — so it
    /// is rooted at a copy this produces rather than at the user's checkout,
    /// which ingest must leave exactly as it found it.
    ///
    /// A git source writes the checked-out head's blobs, executable bits and
    /// symlinks, so the server reads the branch rather than whatever is on
    /// disk and untracked files never reach it; a directory source has no
    /// committed tree and copies the directory, git's own state excluded.
    /// Symlinks are recreated as symlinks and never followed, so a link
    /// pointing out of the tree copies no bytes.
    ///
    /// # Errors
    /// [`SourceError::Materialize`] for a git source's tracked path that is
    /// not a plain relative path, or any of its write failures;
    /// [`SourceError::WriteWorkspace`] for a directory source's write failure.
    pub fn materialize(&self, into: &Utf8Path) -> Result<(), SourceError> {
        let git = match self {
            Self::Git(git) => git,
            Self::Dir(root) => return copy_dir(root, into),
        };
        let failed = |path: &Utf8Path| {
            let path = path.to_owned();
            move |source| SourceError::Materialize { path, source }
        };
        for (path, blob) in &git.files {
            let disk = checkout_path(into, path)?;
            std::fs::write(&disk, blob).map_err(failed(&disk))?;
            if git.executables.contains(path) {
                set_executable(&disk).map_err(failed(&disk))?;
            }
        }
        for (path, target) in &git.links {
            let disk = checkout_path(into, path)?;
            write_link(target, &disk).map_err(failed(&disk))?;
        }
        Ok(())
    }

    /// Brings `into`, a copy an earlier sync of this source wrote, to the
    /// checked-out head: writes only what differs from it, and removes each of
    /// `previous` — the paths the earlier sync wrote — that the head no longer
    /// holds. Anything else in `into` is left as it is.
    ///
    /// A file the head did not change keeps its bytes and its mtime, so a
    /// build a server keyed to this copy stays fresh for it. `None` for a
    /// directory source, which has no head to sync to.
    ///
    /// # Errors
    /// [`SourceError::Materialize`] for a path that is not plain relative, or
    /// any read, write or removal failure.
    pub fn sync_into(
        &self,
        into: &Utf8Path,
        previous: &BTreeSet<Utf8PathBuf>,
    ) -> Option<Result<SyncReport, SourceError>> {
        let Self::Git(git) = self else {
            return None;
        };
        Some(git.sync_into(into, previous))
    }
}

/// What one [`SourceTree::sync_into`] did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SyncReport {
    /// Every path the copy now holds from the head, in path order.
    pub paths: BTreeSet<Utf8PathBuf>,
    /// Paths written because they were absent or differed, in path order.
    pub written: Vec<Utf8PathBuf>,
    /// Paths removed because the head no longer holds them, in path order.
    pub removed: Vec<Utf8PathBuf>,
}

impl GitSource {
    fn sync_into(
        &self,
        into: &Utf8Path,
        previous: &BTreeSet<Utf8PathBuf>,
    ) -> Result<SyncReport, SourceError> {
        let failed = |path: &Utf8Path| {
            let path = path.to_owned();
            move |source| SourceError::Materialize { path, source }
        };
        let mut report = SyncReport::default();
        // Removals first: a path the head turned from a file into a directory
        // (or back) needs the old entry gone before the new one is written.
        let held: BTreeSet<&Utf8PathBuf> = self.files.keys().chain(self.links.keys()).collect();
        for path in previous.iter().filter(|p| !held.contains(p)) {
            let disk = checkout_path(into, path)?;
            remove_any(&disk).map_err(failed(&disk))?;
            report.removed.push(path.clone());
        }
        for (path, blob) in &self.files {
            let disk = checkout_path(into, path)?;
            let executable = self.executables.contains(path);
            if !file_holds(&disk, blob, executable).map_err(failed(&disk))? {
                // A link or directory in the way is replaced, never written
                // through.
                remove_any(&disk).map_err(failed(&disk))?;
                std::fs::write(&disk, blob).map_err(failed(&disk))?;
                if executable {
                    set_executable(&disk).map_err(failed(&disk))?;
                }
                report.written.push(path.clone());
            }
            report.paths.insert(path.clone());
        }
        for (path, target) in &self.links {
            let disk = checkout_path(into, path)?;
            let current = std::fs::read_link(disk.as_std_path()).ok();
            if current.as_ref().and_then(|t| t.to_str()).map(str::as_bytes) != Some(target) {
                remove_any(&disk).map_err(failed(&disk))?;
                write_link(target, &disk).map_err(failed(&disk))?;
                report.written.push(path.clone());
            }
            report.paths.insert(path.clone());
        }
        report.written.sort();
        Ok(report)
    }
}

/// Whether `disk` is a regular file holding exactly `blob`, executable when
/// `executable` says so. Absent, or any other type, is `false`.
fn file_holds(disk: &Utf8Path, blob: &[u8], executable: bool) -> io::Result<bool> {
    let meta = match std::fs::symlink_metadata(disk.as_std_path()) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    if !meta.is_file() || meta.len() != blob.len() as u64 {
        return Ok(false);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if (meta.permissions().mode() & 0o111 != 0) != executable {
            return Ok(false);
        }
    }
    Ok(std::fs::read(disk.as_std_path())? == blob)
}

/// Removes whatever sits at `disk`; absence is fine.
fn remove_any(disk: &Utf8Path) -> io::Result<()> {
    match std::fs::symlink_metadata(disk.as_std_path()) {
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(disk.as_std_path()),
        Ok(_) => std::fs::remove_file(disk.as_std_path()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use tempfile::TempDir;

    use super::*;

    fn sig() -> gix::actor::SignatureRef<'static> {
        gix::actor::SignatureRef {
            name: "T".into(),
            email: "t@t.test".into(),
            time: "1700000000 +0000",
        }
    }

    fn entry(
        repo: &gix::Repository,
        name: &str,
        body: &[u8],
        kind: gix::objs::tree::EntryKind,
    ) -> gix::objs::tree::Entry {
        gix::objs::tree::Entry {
            mode: kind.into(),
            filename: name.into(),
            oid: repo.write_blob(body).expect("blob").detach(),
        }
    }

    fn write_tree(
        repo: &gix::Repository,
        mut entries: Vec<gix::objs::tree::Entry>,
    ) -> gix::ObjectId {
        entries.sort();
        let mut tree = gix::objs::Tree::empty();
        tree.entries = entries;
        repo.write_object(&tree).expect("tree").detach()
    }

    /// A work tree whose `main` commits `files` at the root and `nested`
    /// under `src/`, every file checked out.
    pub(crate) fn repo_with(
        files: &[(&str, &str)],
        nested: &[(&str, &str)],
    ) -> (TempDir, Utf8PathBuf) {
        use gix::objs::tree::EntryKind;
        let dir = TempDir::new().expect("tempdir");
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        let repo = gix::init(root.as_std_path()).expect("gix init");
        std::fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").expect("HEAD");
        let mut top = Vec::new();
        for (name, body) in files {
            top.push(entry(&repo, name, body.as_bytes(), EntryKind::Blob));
            std::fs::write(root.join(name), body).expect("checkout");
        }
        if !nested.is_empty() {
            std::fs::create_dir_all(root.join("src")).expect("mkdir src");
            let mut inner = Vec::new();
            for (name, body) in nested {
                inner.push(entry(&repo, name, body.as_bytes(), EntryKind::Blob));
                std::fs::write(root.join("src").join(name), body).expect("checkout");
            }
            top.push(gix::objs::tree::Entry {
                mode: EntryKind::Tree.into(),
                filename: "src".into(),
                oid: write_tree(&repo, inner),
            });
        }
        let tree = write_tree(&repo, top);
        repo.commit_as(sig(), sig(), "HEAD", "c1", tree, None::<gix::ObjectId>)
            .expect("commit");
        (dir, root)
    }

    #[test]
    fn git_source_reads_committed_blobs_not_disk_bytes() {
        let (_d, root) = repo_with(&[], &[("a.py", "committed\n")]);
        std::fs::write(root.join("src/a.py"), "edited on disk\n").expect("edit");
        std::fs::write(root.join("untracked.py"), "untracked\n").expect("untracked");

        let source = SourceTree::open(&root, "main").expect("open");
        assert!(source.commit().is_some());
        let files: Vec<&Utf8Path> = source.tracked_files().expect("git").collect();
        assert_eq!(files, vec![Utf8Path::new("src/a.py")]);
        assert_eq!(
            source.read(Utf8Path::new("src/a.py")).unwrap(),
            b"committed\n"
        );
        assert_eq!(
            source.size(Utf8Path::new("src/a.py")).unwrap(),
            10,
            "the committed blob's size, not the edited disk file's"
        );
        let absent = source.read(Utf8Path::new("untracked.py")).unwrap_err();
        assert_eq!(absent.kind(), io::ErrorKind::NotFound);
        let absent = source.size(Utf8Path::new("untracked.py")).unwrap_err();
        assert_eq!(absent.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn undeclared_branch_is_refused_and_tags_never_stand_in() {
        let (_d, root) = repo_with(&[("a.py", "a\n")], &[]);
        let repo = gix::open(root.as_std_path()).expect("open");
        let head = repo.head_id().expect("head").detach();
        std::fs::create_dir_all(root.join(".git/refs/tags")).expect("tags dir");
        std::fs::write(root.join(".git/refs/tags/release"), format!("{head}\n")).expect("tag");

        let err = SourceTree::open(&root, "release").expect_err("a tag is not a branch");
        assert!(
            matches!(err, SourceError::BranchNotFound { ref branch, .. } if branch == "release")
        );
    }

    /// The checkout holds the committed bytes, not the edited disk bytes, and
    /// keeps executable bits and symlinks; untracked files never reach it.
    #[cfg(unix)]
    #[test]
    fn materialize_writes_the_committed_tree_with_modes_and_links() {
        use std::os::unix::fs::PermissionsExt;

        use gix::objs::tree::EntryKind;
        let (_d, root) = repo_with(&[], &[("a.py", "committed\n")]);
        let repo = gix::open(root.as_std_path()).expect("open");
        let head = repo.head_commit().expect("head");
        let mut top: Vec<gix::objs::tree::Entry> = head
            .tree()
            .expect("tree")
            .decode()
            .expect("decode")
            .entries
            .iter()
            .map(|e| gix::objs::tree::Entry {
                mode: e.mode,
                filename: e.filename.into(),
                oid: e.oid.to_owned(),
            })
            .collect();
        top.push(entry(
            &repo,
            "run.sh",
            b"#!/bin/sh\n",
            EntryKind::BlobExecutable,
        ));
        top.push(entry(&repo, "link", b"src/a.py", EntryKind::Link));
        let tree = write_tree(&repo, top);
        repo.commit_as(sig(), sig(), "HEAD", "c2", tree, [head.id])
            .expect("commit");
        std::fs::write(root.join("src/a.py"), "edited on disk\n").expect("edit");
        std::fs::write(root.join("untracked.py"), "untracked\n").expect("untracked");

        let into = TempDir::new().expect("checkout dir");
        let into_root = Utf8Path::from_path(into.path()).expect("utf8");
        SourceTree::open(&root, "main")
            .expect("open")
            .materialize(into_root)
            .expect("materialize");

        assert_eq!(
            std::fs::read(into_root.join("src/a.py")).unwrap(),
            b"committed\n"
        );
        let mode = std::fs::metadata(into_root.join("run.sh"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o111, 0o111, "executable bit lost: {mode:o}");
        assert_eq!(
            std::fs::read_link(into_root.join("link")).unwrap(),
            std::path::Path::new("src/a.py")
        );
        assert!(!into_root.join("untracked.py").exists());
    }

    /// A directory source has no committed tree, and serving it in place would
    /// let a server write into the user's directory, so it is copied too.
    #[test]
    fn a_directory_source_is_copied_rather_than_served_in_place() {
        let dir = TempDir::new().expect("tempdir");
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
        std::fs::create_dir_all(root.join(".git")).expect("git dir");
        std::fs::write(root.join(".git/HEAD"), "ref: x").expect("write head");
        std::fs::write(root.join("a.py"), "on disk\n").expect("write");
        let into = TempDir::new().expect("copy dir");
        let into_root = Utf8Path::from_path(into.path()).expect("utf8");

        SourceTree::dir(root.clone())
            .materialize(into_root)
            .expect("copy the directory");

        assert_eq!(std::fs::read(into_root.join("a.py")).unwrap(), b"on disk\n");
        assert!(!into_root.join(".git").exists());
        assert!(!root.join("Cargo.lock").exists());
    }

    #[test]
    fn non_git_root_reads_the_directory() {
        let dir = TempDir::new().expect("tempdir");
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
        std::fs::write(root.join("a.md"), "# a\n").expect("write");
        let source = SourceTree::open(&root, "main").expect("open");
        assert!(matches!(source, SourceTree::Dir(_)));
        assert!(source.tracked_files().is_none());
        assert_eq!(source.read(Utf8Path::new("a.md")).unwrap(), b"# a\n");
        assert_eq!(source.size(Utf8Path::new("a.md")).unwrap(), 4);
        assert!(source.read(Utf8Path::new("../a.md")).is_err());
        assert!(source.size(Utf8Path::new("../a.md")).is_err());
    }
}
