//! A real git repository on disk, written object by object through gix, so
//! a test controls every commit, branch, index and work-tree file exactly
//! and no `git` process, hook or user config takes part.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use gix::ObjectId;

/// One repository under a folder the test owns.
#[derive(Debug, Clone)]
pub struct GitRepo {
    root: PathBuf,
}

/// The fixed author and committer, so no config is looked up.
fn sig() -> gix::actor::SignatureRef<'static> {
    gix::actor::SignatureRef {
        name: "T".into(),
        email: "t@t.test".into(),
        time: "1700000000 +0000",
    }
}

/// A folder of the tree being built: files by name, and folders by name.
#[derive(Default)]
struct Dir<'a> {
    files: BTreeMap<&'a str, ObjectId>,
    dirs: BTreeMap<&'a str, Dir<'a>>,
}

impl<'a> Dir<'a> {
    fn insert(&mut self, path: &'a str, blob: ObjectId) {
        match path.split_once('/') {
            Some((dir, rest)) => self.dirs.entry(dir).or_default().insert(rest, blob),
            None => {
                self.files.insert(path, blob);
            }
        }
    }

    fn write(&self, repo: &gix::Repository) -> ObjectId {
        let mut entries: Vec<gix::objs::tree::Entry> = self
            .files
            .iter()
            .map(|(name, oid)| gix::objs::tree::Entry {
                mode: gix::objs::tree::EntryKind::Blob.into(),
                filename: (*name).into(),
                oid: *oid,
            })
            .chain(self.dirs.iter().map(|(name, dir)| gix::objs::tree::Entry {
                mode: gix::objs::tree::EntryKind::Tree.into(),
                filename: (*name).into(),
                oid: dir.write(repo),
            }))
            .collect();
        // Git orders a folder as if its name ended in `/`.
        let key = |e: &gix::objs::tree::Entry| {
            let mut k = e.filename.to_vec();
            if e.mode.is_tree() {
                k.push(b'/');
            }
            k
        };
        entries.sort_by_key(key);
        repo.write_object(&gix::objs::Tree { entries })
            .expect("write tree")
            .detach()
    }
}

impl GitRepo {
    /// A new repository at `root`, whose `HEAD` names `refs/heads/main`.
    ///
    /// # Panics
    /// When the repository cannot be made.
    #[must_use]
    pub fn init(root: &Path) -> Self {
        gix::init(root).expect("gix init");
        std::fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").expect("point HEAD");
        Self {
            root: root.to_path_buf(),
        }
    }

    /// The repository's root folder.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn open(&self) -> gix::Repository {
        gix::open(&self.root).expect("open fixture repo")
    }

    /// The tree holding exactly `files`, written.
    fn tree(repo: &gix::Repository, files: &[(&str, &[u8])]) -> ObjectId {
        let mut dir = Dir::default();
        for (path, bytes) in files {
            let blob = repo.write_blob(bytes).expect("write blob").detach();
            dir.insert(path, blob);
        }
        dir.write(repo)
    }

    /// The commit `branch` points at, if it exists.
    #[must_use]
    pub fn tip(&self, branch: &str) -> Option<String> {
        let repo = self.open();
        let found = repo
            .try_find_reference(format!("refs/heads/{branch}").as_str())
            .expect("look up branch");
        found.map(|mut r| r.peel_to_id().expect("peel").detach().to_string())
    }

    /// Commits a tree holding exactly `files` onto `branch`, whose current
    /// tip, if any, is the parent; creates the branch when it is new, from
    /// `from`'s tip when given.
    ///
    /// # Panics
    /// When any write fails.
    pub fn commit(&self, branch: &str, from: Option<&str>, files: &[(&str, &[u8])]) -> String {
        let repo = self.open();
        let parent = self
            .tip(branch)
            .or_else(|| from.and_then(|f| self.tip(f)))
            .map(|hex| ObjectId::from_hex(hex.as_bytes()).expect("hex"));
        let tree = Self::tree(&repo, files);
        repo.commit_as(
            sig(),
            sig(),
            format!("refs/heads/{branch}").as_str(),
            "fixture commit",
            tree,
            parent,
        )
        .expect("commit")
        .detach()
        .to_string()
    }

    /// Removes `branch`.
    ///
    /// # Panics
    /// When it does not exist or cannot be removed.
    pub fn delete_branch(&self, branch: &str) {
        let repo = self.open();
        repo.find_reference(format!("refs/heads/{branch}").as_str())
            .expect("branch exists")
            .delete()
            .expect("delete branch");
    }

    /// Points `HEAD` at `branch`, writes the index from its tip, and writes
    /// its files into the work tree, as a clean checkout would.
    ///
    /// # Panics
    /// When the branch has no tip or a write fails.
    pub fn checkout(&self, branch: &str, files: &[(&str, &[u8])]) {
        std::fs::write(
            self.root.join(".git/HEAD"),
            format!("ref: refs/heads/{branch}\n"),
        )
        .expect("point HEAD");
        self.stage(files);
        for (path, bytes) in files {
            self.write_file(path, bytes);
        }
    }

    /// Commits exactly `files` of text onto `main` and checks them out with an
    /// index, so the tree is clean: an ingest needs no dirty override, and a
    /// session pool may keep its servers warm across commits.
    ///
    /// # Panics
    /// When any write fails.
    pub fn commit_checked_out(&self, files: &[(&str, &str)]) {
        let files: Vec<(&str, &[u8])> = files
            .iter()
            .map(|(path, body)| (*path, body.as_bytes()))
            .collect();
        self.commit("main", None, &files);
        self.checkout("main", &files);
    }

    /// Writes the index so it holds exactly `files`, without a commit.
    ///
    /// # Panics
    /// When a write fails.
    pub fn stage(&self, files: &[(&str, &[u8])]) {
        let repo = self.open();
        let tree = Self::tree(&repo, files);
        let mut index = repo.index_from_tree(&tree).expect("index from tree");
        index
            .write(gix::index::write::Options::default())
            .expect("write index");
    }

    /// Writes `bytes` at `path` in the work tree, making folders on the way.
    ///
    /// # Panics
    /// When the write fails.
    pub fn write_file(&self, path: &str, bytes: &[u8]) -> PathBuf {
        let at = self.root.join(path);
        std::fs::create_dir_all(at.parent().expect("parent")).expect("folders");
        std::fs::write(&at, bytes).expect("write work-tree file");
        at
    }

    /// Deletes the loose object `oid`, as a cleanup after a rebase would.
    ///
    /// # Panics
    /// When it is not a loose object here.
    pub fn drop_object(&self, oid: &str) {
        let (dir, file) = oid.split_at(2);
        std::fs::remove_file(self.root.join(".git/objects").join(dir).join(file))
            .expect("remove loose object");
    }

    /// Marks the repository a shallow clone cut at `commit`.
    ///
    /// # Panics
    /// When the marker cannot be written.
    pub fn mark_shallow(&self, commit: &str) {
        std::fs::write(self.root.join(".git/shallow"), format!("{commit}\n")).expect("shallow");
    }

    /// The id of the blob at `path` in `commit`'s tree.
    ///
    /// # Panics
    /// When there is none.
    #[must_use]
    pub fn blob_of(&self, commit: &str, path: &str) -> String {
        let repo = self.open();
        let id = ObjectId::from_hex(commit.as_bytes()).expect("hex");
        repo.find_commit(id)
            .expect("commit")
            .tree()
            .expect("tree")
            .lookup_entry(path.split('/'))
            .expect("lookup")
            .expect("present")
            .object_id()
            .to_string()
    }
}
