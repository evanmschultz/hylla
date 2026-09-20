//! The bytes one ingest reads.
//!
//! A git root is read from the DECLARED branch's committed tree, never from
//! the work tree: an ingest records one branch, and bytes that exist only on
//! disk are not part of it. [`SourceTree::checkout_divergence`] names every
//! tracked file whose disk bytes differ from the declared head, and ingest
//! refuses on any. Untracked files are outside the branch and outside that
//! check.
//!
//! Language servers read a [`SourceTree::materialize`] copy rather than the
//! checkout, because a server writes into the tree it is rooted at.
//!
//! A non-git root has no branch; its bytes are the directory itself.
//!
//! Git objects are read in-process through the same hardened open as
//! [`crate::git`]: no subprocess, no filter driver, nothing the repository
//! carries runs.

use std::collections::BTreeMap;
use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use thiserror::Error;

use crate::git::{self, GitError};

/// Failures opening a [`SourceTree`] or comparing it with the checkout.
#[derive(Debug, Error)]
pub enum SourceError {
    /// The repository could not be opened or read.
    #[error(transparent)]
    Git(#[from] GitError),
    /// The declared branch has no `refs/heads/<branch>` ref, or it does not
    /// peel to a commit.
    #[error("declared branch `{branch}` does not resolve to a commit in {root}: {detail}")]
    BranchNotFound {
        /// The repository root.
        root: Utf8PathBuf,
        /// The declared branch.
        branch: String,
        /// The gix cause.
        detail: String,
    },
    /// The head commit's tree could not be listed.
    #[error("list tree of `{branch}` at {commit} in {root}: {detail}")]
    Tree {
        /// The repository root.
        root: Utf8PathBuf,
        /// The declared branch.
        branch: String,
        /// The head commit.
        commit: String,
        /// The gix cause.
        detail: String,
    },
    /// A tracked path is not UTF-8; every Hylla id and locator is UTF-8.
    #[error("tracked path in `{branch}` is not UTF-8: {path:?}")]
    NonUtf8Path {
        /// The declared branch.
        branch: String,
        /// The raw path, lossily rendered for the operator.
        path: String,
    },
    /// A tracked file on disk could not be read for the checkout comparison.
    #[error("read checkout file {path}: {source}")]
    ReadCheckout {
        /// The disk path.
        path: Utf8PathBuf,
        /// The I/O cause.
        #[source]
        source: io::Error,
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
}

fn create_parent(path: &Utf8Path) -> Result<(), SourceError> {
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    std::fs::create_dir_all(parent.as_std_path()).map_err(|source| SourceError::WriteWorkspace {
        path: parent.to_owned(),
        source,
    })
}

fn write_file(path: &Utf8Path, bytes: &[u8]) -> Result<(), SourceError> {
    create_parent(path)?;
    std::fs::write(path.as_std_path(), bytes).map_err(|source| SourceError::WriteWorkspace {
        path: path.to_owned(),
        source,
    })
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

/// A declared branch's committed tree, its blobs read once at open.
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

/// Where one ingest's bytes come from.
#[derive(Debug)]
pub enum SourceTree {
    /// The declared branch's head tree in a git work tree.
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

        let mut files = BTreeMap::new();
        let mut links = BTreeMap::new();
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
            target.insert(path, blob.take_data());
        }

        Ok(Self::Git(GitSource {
            root: root.to_owned(),
            branch: branch.to_owned(),
            commit: commit_id,
            files,
            links,
        }))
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

    /// The bytes of root-relative `path`: its blob at the declared head for a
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
            Self::Git(git) => git.files.get(path).cloned().ok_or_else(|| {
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
                std::fs::read(canonical_source)
            }
        }
    }

    /// Writes the whole source tree into `dest`, which the caller has already
    /// created and owns.
    ///
    /// A language server is rooted at the tree it analyses AND WRITES INTO IT —
    /// rust-analyzer materialises a `Cargo.lock` and a `target/` tree — so it
    /// is rooted at a copy this produces rather than at the user's checkout,
    /// which ingest must leave exactly as it found it.
    ///
    /// A git source copies the DECLARED head's blobs and symlinks, so the
    /// server sees the branch rather than whatever is on disk; a directory
    /// source copies the directory, git's own state excluded. Symlinks are
    /// recreated as symlinks and never followed, so a link pointing out of the
    /// tree copies no bytes.
    ///
    /// # Errors
    /// [`SourceError::WriteWorkspace`] for any write failure, naming the path.
    pub fn materialize(&self, dest: &Utf8Path) -> Result<(), SourceError> {
        match self {
            Self::Git(git) => {
                for (path, bytes) in &git.files {
                    write_file(&dest.join(path), bytes)?;
                }
                for (path, target) in &git.links {
                    let link = dest.join(path);
                    create_parent(&link)?;
                    let target = Utf8Path::new(std::str::from_utf8(target).map_err(|_| {
                        SourceError::NonUtf8Path {
                            branch: git.branch.clone(),
                            path: String::from_utf8_lossy(target).into_owned(),
                        }
                    })?);
                    std::os::unix::fs::symlink(target, link.as_std_path())
                        .map_err(|source| SourceError::WriteWorkspace { path: link, source })?;
                }
                Ok(())
            }
            Self::Dir(root) => copy_dir(root, dest),
        }
    }

    /// Every tracked path whose checkout on disk differs from the declared
    /// head: changed bytes, missing, a different file type, or a different
    /// symlink target. Empty for a directory source. Untracked files are not
    /// consulted.
    ///
    /// # Errors
    /// [`SourceError::ReadCheckout`] for a disk read failure other than
    /// absence; [`SourceError::ReadBlob`] when a head blob cannot be read.
    pub fn checkout_divergence(&self) -> Result<Vec<Utf8PathBuf>, SourceError> {
        let Self::Git(git) = self else {
            return Ok(Vec::new());
        };
        let mut diverged = Vec::new();
        for (path, blob) in &git.files {
            if !git.file_matches(path, blob)? {
                diverged.push(path.clone());
            }
        }
        for (path, blob) in &git.links {
            if !git.link_matches(path, blob)? {
                diverged.push(path.clone());
            }
        }
        diverged.sort();
        Ok(diverged)
    }
}

impl GitSource {
    fn file_matches(&self, path: &Utf8Path, blob: &[u8]) -> Result<bool, SourceError> {
        let disk = self.root.join(path);
        match std::fs::symlink_metadata(disk.as_std_path()) {
            Ok(meta) if meta.file_type().is_file() => {}
            Ok(_) => return Ok(false),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(source) => return Err(SourceError::ReadCheckout { path: disk, source }),
        }
        let bytes = std::fs::read(disk.as_std_path())
            .map_err(|source| SourceError::ReadCheckout { path: disk, source })?;
        Ok(bytes == blob)
    }

    fn link_matches(&self, path: &Utf8Path, blob: &[u8]) -> Result<bool, SourceError> {
        let disk = self.root.join(path);
        let target = match std::fs::read_link(disk.as_std_path()) {
            Ok(target) => target,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::InvalidInput
                ) =>
            {
                return Ok(false);
            }
            Err(source) => return Err(SourceError::ReadCheckout { path: disk, source }),
        };
        let Ok(target) = Utf8PathBuf::try_from(target) else {
            return Ok(false);
        };
        Ok(target.as_str().as_bytes() == blob)
    }
}

#[cfg(test)]
mod tests {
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
    fn repo_with(files: &[(&str, &str)], nested: &[(&str, &str)]) -> (TempDir, Utf8PathBuf) {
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
        let absent = source.read(Utf8Path::new("untracked.py")).unwrap_err();
        assert_eq!(absent.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn divergence_names_changed_and_missing_tracked_files_only() {
        let (_d, root) = repo_with(&[("a.py", "a\n"), ("b.py", "b\n"), ("c.py", "c\n")], &[]);
        let source = SourceTree::open(&root, "main").expect("open");
        assert!(source.checkout_divergence().unwrap().is_empty());

        std::fs::write(root.join("a.py"), "changed\n").expect("edit");
        std::fs::remove_file(root.join("c.py")).expect("delete");
        std::fs::write(root.join("new.py"), "untracked\n").expect("untracked");
        assert_eq!(
            source.checkout_divergence().unwrap(),
            vec![Utf8PathBuf::from("a.py"), Utf8PathBuf::from("c.py")]
        );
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

    #[test]
    fn non_git_root_reads_the_directory() {
        let dir = TempDir::new().expect("tempdir");
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
        std::fs::write(root.join("a.md"), "# a\n").expect("write");
        let source = SourceTree::open(&root, "main").expect("open");
        assert!(matches!(source, SourceTree::Dir(_)));
        assert!(source.tracked_files().is_none());
        assert!(source.checkout_divergence().unwrap().is_empty());
        assert_eq!(source.read(Utf8Path::new("a.md")).unwrap(), b"# a\n");
        assert!(source.read(Utf8Path::new("../a.md")).is_err());
    }
}
