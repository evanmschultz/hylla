//! Gitignore-aware repo walk.
//!
//! The `ignore` crate (ripgrep's walker) supplies `.gitignore` and
//! global-git-excludes awareness and deterministic order; the artifact's own
//! `.hylla/ingest-ignore` is applied beside it, and `.ignore` is not read.
//! What the user's own ignore rules leave out is theirs. Every file Hylla itself leaves out — the
//! declared [`crate::skiplist::SkipList`], dot paths, build surfaces,
//! lockfiles, env files — is counted and named in [`Walk::not_read`], never
//! dropped silently. Every other file is routed via [`crate::router::route`].

use camino::{Utf8Path, Utf8PathBuf};
use ignore::WalkBuilder;
use thiserror::Error;

use crate::committed_ignore::CommittedIgnore;
use crate::ignore_list::CallIgnore;
use crate::not_read::{NotRead, NotReadReason};
use crate::router::{self, Route};
use crate::skiplist::SkipList;
use crate::source::SourceTree;

/// Errors surfaced while walking a repo root.
#[derive(Debug, Error)]
pub enum WalkError {
    /// The `ignore` crate itself failed reading a directory entry (I/O
    /// error, unreadable dir, ...) — surfaced rather than silently skipped,
    /// since a swallowed walk error can silently truncate ingest scope with
    /// no trace, which the ingest fail-loud rule forbids.
    #[error("walk error: {0}")]
    Ignore(#[from] ignore::Error),
    /// A yielded path was not valid UTF-8, which every other Hylla type
    /// (all `Utf8Path`-based, per the workspace's camino convention) cannot
    /// represent.
    #[error("non-UTF-8 path: {0}")]
    NonUtf8(std::path::PathBuf),
    /// A yielded path did not start with the root it was walked from; its
    /// root-relative id cannot be derived, so nothing is keyed on it.
    #[error("walked path {path} is not under walk root {root}")]
    OutsideRoot {
        /// The root as the caller spelled it.
        root: Utf8PathBuf,
        /// The path the walk yielded.
        path: Utf8PathBuf,
    },
    /// The walk root is a file. Its root-relative path would be empty, which
    /// no name rule can judge, so it is never yielded to be read.
    #[error("walk root {root} is a file, not a directory")]
    RootNotADirectory {
        /// The root as the caller spelled it.
        root: Utf8PathBuf,
    },
    /// The artifact's `.hylla/ingest-ignore` cannot be applied, so what the
    /// ingest reads would not be what the artifact declares.
    #[error("`{path}` under {root} cannot be applied: {detail}")]
    IgnoreFile {
        /// The root as the caller spelled it.
        root: Utf8PathBuf,
        /// The root-relative path of the file.
        path: Utf8PathBuf,
        /// What is wrong with it.
        detail: String,
    },
}

/// One file surviving the gitignore walk + skip-list, paired with its
/// ingest route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalkedFile {
    /// Path relative to the walk root, whatever spelling the root had: ids,
    /// locators and eviction key on it, so one commit yields one graph from any
    /// checkout directory. Readers join it onto the root.
    pub path: Utf8PathBuf,
    /// Where this file's content should flow next (bage vs `DocLoader`).
    pub route: Route,
}

/// Every file one walk found, split by whether Hylla can parse it.
///
/// A file with no parse route is kept apart rather than dropped: the ingest
/// refuses on it by name, and a [`WalkedFile`] can never carry one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Walk {
    /// Files with a parse route, in path order.
    pub files: Vec<WalkedFile>,
    /// Files with no parse route, in path order.
    pub unsupported: Vec<Utf8PathBuf>,
    /// Files the call's ignore list removed, which neither list holds.
    pub ignored_by_call: u64,
    /// Files Hylla left out before routing, which no list above holds.
    pub not_read: NotRead,
}

impl Walk {
    fn push(&mut self, path: Utf8PathBuf, skip: &SkipList, ignore: &CallIgnore) {
        let reason = NotReadReason::of(&path, skip);
        // The surface readers honour the call's ignore list too, so an
        // ignored surface file is not read another way.
        if let Some(reason) = reason.filter(|r| !r.is_read_another_way() || !ignore.ignores(&path))
        {
            self.not_read.push(reason, path);
            return;
        }
        if ignore.ignores(&path) {
            self.ignored_by_call += 1;
            return;
        }
        match router::route(&path) {
            Some(route) => self.files.push(WalkedFile { path, route }),
            None => self.unsupported.push(path),
        }
    }
}

/// [`walk_declared`] under the shipped skip list and no call ignore list.
///
/// # Errors
/// As [`walk_declared`].
pub fn walk(root: &Utf8Path) -> Result<Walk, WalkError> {
    walk_declared(root, &SkipList::shipped(), &CallIgnore::none())
}

/// Walks `root`, honoring `.gitignore`, global git excludes, the root's
/// `.hylla/ingest-ignore` and the call's `ignore` list, records what [`NotReadReason::of`] leaves out under
/// the declared `skip` list, and routes every other file via [`router::route`]:
/// a file with no parser takes the plain-text route, the ingest default.
///
/// Entries are sorted by file name so ingest order is deterministic across
/// runs on the same tree — downstream builders rely on stable source-order
/// iteration when assigning declaration-order IDs. Directories are never
/// yielded: `ignore::Walk` still produces a `DirEntry` for a non-pruned
/// directory itself, so this filters to `file_type().is_file()` explicitly.
///
/// # Errors
/// [`WalkError`] for an unreadable entry or a path that cannot be keyed.
pub fn walk_declared(
    root: &Utf8Path,
    skip: &SkipList,
    ignore: &CallIgnore,
) -> Result<Walk, WalkError> {
    walk_dir(root, skip, ignore)
}

fn walk_dir(root: &Utf8Path, skip: &SkipList, ignore: &CallIgnore) -> Result<Walk, WalkError> {
    refuse_file_root(root)?;
    let mut builder = WalkBuilder::new(root.as_std_path());
    builder.sort_by_file_name(|a, b| a.cmp(b));
    // `ignore` only honors `.gitignore`/local excludes when the walked root
    // sits inside an actual `.git` repo by default. Ingest targets are
    // arbitrary repo checkouts (real `.git` present in practice) but also
    // fixture trees in tests — relaxing this lets `.gitignore` apply
    // uniformly instead of silently going inert outside a git repo.
    builder.require_git(false);
    // Dot paths are walked so they can be counted, not dropped unseen. The
    // repository store itself is no file of the artifact, and a git source
    // never lists it either, so it is not descended.
    builder.hidden(false);
    // Only Hylla's own ignore file declares what an ingest leaves out, as on
    // a branch; `.ignore` is a general-purpose file other tools read.
    builder.ignore(false);
    let declared = CommittedIgnore::from_dir(root).map_err(|e| WalkError::IgnoreFile {
        root: root.to_owned(),
        path: e.path,
        detail: e.detail,
    })?;
    let top = root.as_std_path().to_owned();
    builder.filter_entry(move |entry| {
        if entry.depth() == 0 {
            return true;
        }
        let is_dir = entry.file_type().is_some_and(|t| t.is_dir());
        if is_dir && entry.file_name() == ".git" {
            return false;
        }
        // A yielded path not under the root is refused by name below.
        let Some(relative) = entry
            .path()
            .strip_prefix(&top)
            .ok()
            .and_then(Utf8Path::from_path)
        else {
            return true;
        };
        !declared.ignores_entry(relative, is_dir)
    });

    let mut found = Walk::default();
    for entry in builder.build() {
        let entry = entry?;
        if !entry
            .file_type()
            .is_some_and(|file_type| file_type.is_file())
        {
            continue;
        }
        let walked = Utf8PathBuf::from_path_buf(entry.into_path()).map_err(WalkError::NonUtf8)?;
        // Root-relative, so an ancestor of the checkout named `build` or
        // `target` cannot empty the artifact.
        found.push(root_relative(root, &walked)?, skip, ignore);
    }
    Ok(found)
}

/// [`walk_source_declared`] under the shipped skip list and no call ignore
/// list.
///
/// # Errors
/// As [`walk_source_declared`].
pub fn walk_source(source: &SourceTree) -> Result<Walk, WalkError> {
    walk_source_declared(source, &SkipList::shipped(), &CallIgnore::none())
}

/// The files one ingest reads from `source` under the declared `skip` list,
/// routed and in path order.
///
/// A git source lists the checked-out head's tree: tracked files are the branch
/// whatever `.gitignore` says, and untracked ones never appear. The branch's
/// own committed `.hylla/ingest-ignore` leaves files out as it does on a
/// directory walk, and the same not-read, skip-list and call-ignore rules as
/// [`walk_declared`] apply, and a file with no parser takes the plain-text
/// route, the ingest default.
///
/// # Errors
/// As [`walk_declared`] for a directory source; a git source cannot fail here.
pub fn walk_source_declared(
    source: &SourceTree,
    skip: &SkipList,
    ignore: &CallIgnore,
) -> Result<Walk, WalkError> {
    let Some(tracked) = source.declared_files() else {
        return walk_dir(source.root(), skip, ignore);
    };
    let mut found = Walk::default();
    for path in tracked {
        found.push(path.to_owned(), skip, ignore);
    }
    Ok(found)
}

/// The files a person could link under `root`, root-relative, in path
/// order: what `.gitignore`, `.ignore` and the git excludes leave in, with
/// dot paths and the repository store left out. A folder Hylla saves files
/// into may be left out here; [`folder_files`] lists it. Nothing is routed or
/// read: this lists names only.
///
/// # Errors
/// As [`walk_declared`].
pub fn project_files(root: &Utf8Path) -> Result<Vec<Utf8PathBuf>, WalkError> {
    refuse_file_root(root)?;
    let mut builder = WalkBuilder::new(root.as_std_path());
    builder.sort_by_file_name(|a, b| a.cmp(b));
    builder.require_git(false);
    builder.hidden(true);
    let mut files = Vec::new();
    for entry in builder.build() {
        let entry = entry?;
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let walked = Utf8PathBuf::from_path_buf(entry.into_path()).map_err(WalkError::NonUtf8)?;
        files.push(root_relative(root, &walked)?);
    }
    Ok(files)
}

/// Every file a person could link inside `folder`, a folder under `root`
/// named relative to it, root-relative and in path order. Ignore files inside
/// the folder apply; one above it does not, because a folder Hylla saves
/// files into is often one git ignores, as `.hylla/attachments` is, and its
/// files are still the person's to link. Dot paths inside it are left out, as
/// [`project_files`] leaves them out. A folder that does not exist yet, or
/// cannot, because a file stands where it or a folder above it would be,
/// holds nothing, so the rest of the project can still be listed. A folder
/// whose real path leaves the project holds none of its files: the project
/// walk follows no link, and a pick of such a file is refused as outside.
///
/// # Errors
/// As [`walk_declared`], and for a folder that exists but cannot be read.
pub fn folder_files(root: &Utf8Path, folder: &Utf8Path) -> Result<Vec<Utf8PathBuf>, WalkError> {
    let io = |e| WalkError::Ignore(ignore::Error::Io(e));
    let top = root.join(folder);
    match std::fs::metadata(&top) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Ok(Vec::new()),
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(Vec::new());
        }
        Err(e) => return Err(io(e)),
    }
    if !std::fs::canonicalize(&top)
        .map_err(io)?
        .starts_with(std::fs::canonicalize(root).map_err(io)?)
    {
        return Ok(Vec::new());
    }
    let mut builder = WalkBuilder::new(top.as_std_path());
    builder.sort_by_file_name(|a, b| a.cmp(b));
    builder.require_git(false);
    builder.parents(false);
    builder.hidden(true);
    let mut files = Vec::new();
    for entry in builder.build() {
        let entry = entry?;
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let walked = Utf8PathBuf::from_path_buf(entry.into_path()).map_err(WalkError::NonUtf8)?;
        files.push(root_relative(root, &walked)?);
    }
    Ok(files)
}

/// Refuses a walk root that is not a directory, judged through any link. The
/// `ignore` walker yields a file root as its only entry, under the empty
/// relative path, so no name rule can see it is an env file. Every disk walk
/// calls this before it builds its walker.
///
/// A root that cannot be stat'ed is left to the walk, which fails on it.
pub(crate) fn refuse_file_root(root: &Utf8Path) -> Result<(), WalkError> {
    if std::fs::metadata(root).is_ok_and(|meta| !meta.is_dir()) {
        return Err(WalkError::RootNotADirectory {
            root: root.to_owned(),
        });
    }
    Ok(())
}

/// A path with a dot-named component.
pub(crate) fn is_hidden(path: &Utf8Path) -> bool {
    path.components().any(|c| c.as_str().starts_with('.'))
}

/// `walked` with the walk root stripped. The `ignore` walker prefixes every
/// entry with the root exactly as spelled, so a component-wise strip of that
/// spelling is exact; anything else is refused rather than keyed absolute.
pub(crate) fn root_relative(root: &Utf8Path, walked: &Utf8Path) -> Result<Utf8PathBuf, WalkError> {
    walked
        .strip_prefix(root)
        .map(Utf8Path::to_path_buf)
        .map_err(|_| WalkError::OutsideRoot {
            root: root.to_owned(),
            path: walked.to_owned(),
        })
}

#[cfg(test)]
mod tests {
    use bage::parser::Lang;
    use tempfile::TempDir;

    use super::*;

    /// Builds a small fixture repo: a `.gitignore`-excluded dir, a
    /// surface-read lockfile, a skip-listed vendored dir, a manifest that must
    /// survive both, and a normal source file.
    fn fixture_repo() -> TempDir {
        let dir = TempDir::new().expect("create temp dir");
        let root = dir.path();

        std::fs::write(root.join(".gitignore"), "ignored_by_git/\n").expect("write .gitignore");

        std::fs::create_dir_all(root.join("ignored_by_git")).expect("mkdir ignored_by_git");
        std::fs::write(root.join("ignored_by_git/secret.txt"), "nope")
            .expect("write gitignored file");

        std::fs::create_dir_all(root.join("node_modules/pkg")).expect("mkdir node_modules");
        std::fs::write(
            root.join("node_modules/pkg/index.js"),
            "module.exports = {};",
        )
        .expect("write vendored file");

        std::fs::write(root.join("Cargo.lock"), "# lockfile").expect("write Cargo.lock");
        std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"fixture\"\n")
            .expect("write Cargo.toml");
        std::fs::write(root.join("package.json"), "{\"name\": \"fixture\"}")
            .expect("write package.json");

        std::fs::write(root.join("lib.rs"), "fn main() {}\n").expect("write lib.rs");

        // A Dockerfile bage parses, and a build-surface file the workflow
        // walker owns EXCLUSIVELY — the main walk must NOT yield that one
        // (else a colliding bage node clobbers the surface node at the same id).
        std::fs::write(root.join("Dockerfile"), "FROM scratch\n").expect("write Dockerfile");
        std::fs::create_dir_all(root.join(".github/workflows")).expect("mkdir workflows");
        std::fs::write(root.join(".github/workflows/ci.yml"), "name: ci\n").expect("write ci.yml");

        dir
    }

    /// The files inside one folder: listed though an ignore file above it
    /// leaves the folder out, with an ignore file inside it applied and dot
    /// paths left out; a folder that is the root itself keeps the root's
    /// ignore rules, and a folder not made yet holds nothing.
    #[test]
    fn folder_files_lists_a_folder_git_ignores_by_its_own_rules() {
        let dir = fixture_repo();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
        let saved = dir.path().join(".hylla/attachments");
        std::fs::create_dir_all(saved.join("deep")).expect("folder");
        std::fs::write(dir.path().join(".gitignore"), "ignored_by_git/\n.hylla/\n")
            .expect("ignore the folder");
        std::fs::write(saved.join("sketch.png"), "png").expect("a copy");
        std::fs::write(saved.join("deep/plan.md"), "# plan").expect("a nested copy");
        std::fs::write(saved.join(".DS_Store"), "x").expect("a dot file");
        std::fs::write(saved.join(".ignore"), "*.tmp\n").expect("its own rule");
        std::fs::write(saved.join("half.tmp"), "x").expect("left out by its own rule");

        let listed = folder_files(&root, Utf8Path::new(".hylla/attachments")).expect("listed");
        let names: Vec<&str> = listed.iter().map(|f| f.as_str()).collect();
        assert_eq!(
            names,
            [
                ".hylla/attachments/deep/plan.md",
                ".hylla/attachments/sketch.png"
            ]
        );
        assert!(
            !project_files(&root)
                .expect("listed")
                .iter()
                .any(|f| f.starts_with(".hylla")),
            "the project walk leaves the folder out"
        );

        let whole = folder_files(&root, Utf8Path::new("")).expect("listed");
        assert_eq!(
            whole,
            project_files(&root).expect("listed"),
            "the root keeps its rules"
        );

        assert!(
            folder_files(&root, Utf8Path::new("not/made"))
                .expect("nothing")
                .is_empty()
        );
    }

    /// A folder that cannot exist holds nothing, so the rest of the project
    /// can still be listed: `.hylla` is a file, or the declared folder is one.
    #[test]
    fn folder_files_holds_nothing_where_the_folder_cannot_be() {
        let dir = fixture_repo();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
        std::fs::write(dir.path().join(".hylla"), "not a folder").expect(".hylla as a file");
        assert_eq!(
            folder_files(&root, Utf8Path::new(".hylla/attachments")).expect("nothing"),
            Vec::<Utf8PathBuf>::new(),
            "a file where a folder above it should be"
        );
        assert_eq!(
            folder_files(&root, Utf8Path::new("lib.rs")).expect("nothing"),
            Vec::<Utf8PathBuf>::new(),
            "a file where the folder should be"
        );
    }

    /// A folder that cannot be read fails loud: what is in it is unknown, not
    /// empty.
    #[cfg(unix)]
    #[test]
    fn folder_files_fails_loud_on_a_folder_it_cannot_read() {
        use std::os::unix::fs::PermissionsExt;

        let dir = fixture_repo();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
        let shut = dir.path().join("shut");
        std::fs::create_dir_all(shut.join("attachments")).expect("folder");
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).expect("shut");
        let listed = folder_files(&root, Utf8Path::new("shut/attachments"));
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o755)).expect("open");
        assert!(listed.is_err(), "{listed:?}");
    }

    /// A declared folder that is a link out of the project lists none of the
    /// files it leads to: the project walk follows no link, and a pick of
    /// such a file is refused as a file outside the project.
    #[cfg(unix)]
    #[test]
    fn folder_files_lists_nothing_through_a_link_out_of_the_project() {
        let dir = fixture_repo();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
        let elsewhere = TempDir::new().expect("elsewhere");
        std::fs::write(elsewhere.path().join("outside.md"), "x").expect("outside file");
        std::fs::create_dir_all(dir.path().join(".hylla")).expect(".hylla");
        std::os::unix::fs::symlink(elsewhere.path(), dir.path().join(".hylla/attachments"))
            .expect("a link out");
        std::fs::create_dir_all(dir.path().join("kept")).expect("kept");
        std::fs::write(dir.path().join("kept/in.md"), "x").expect("inside file");
        std::os::unix::fs::symlink(dir.path().join("kept"), dir.path().join("inner"))
            .expect("a link within");
        assert_eq!(
            folder_files(&root, Utf8Path::new(".hylla/attachments")).expect("listed"),
            Vec::<Utf8PathBuf>::new()
        );
        assert_eq!(
            folder_files(&root, Utf8Path::new("inner")).expect("listed"),
            [Utf8PathBuf::from("inner/in.md")],
            "a link that stays in the project is followed"
        );
    }

    /// The files a person may link: everything git would show, lockfiles and
    /// files Hylla cannot parse included, in path order, with gitignored
    /// files and dot paths left out.
    #[test]
    fn project_files_lists_what_git_shows_in_path_order() {
        let dir = fixture_repo();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
        std::fs::write(dir.path().join(".env"), "SECRET=1\n").expect(".env");
        let files = project_files(&root).expect("listed");
        let names: Vec<&str> = files.iter().map(|f| f.as_str()).collect();
        assert_eq!(
            names,
            [
                "Cargo.lock",
                "Cargo.toml",
                "Dockerfile",
                "lib.rs",
                "node_modules/pkg/index.js",
                "package.json",
            ]
        );
    }

    /// EXCLUSIVE routing (S4 seal): a root `.github/workflows` YAML is
    /// surface-owned, so the main structural walk must skip it — no bage node
    /// at the id the surface walker will mint, no silent clobber. A Dockerfile
    /// is bage's to parse, so the main walk routes it.
    #[test]
    fn walk_excludes_the_surface_owned_workflow_and_routes_a_dockerfile() {
        let dir = fixture_repo();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf())
            .expect("temp dir path is valid UTF-8");

        let walked = walk(&root).expect("walk fixture repo").files;
        let names: Vec<&str> = walked
            .iter()
            .map(|f| f.path.file_name().expect("file has a name"))
            .collect();

        let dockerfile = walked
            .iter()
            .find(|f| f.path == "Dockerfile")
            .expect("the main walk routes a Dockerfile");
        assert_eq!(dockerfile.route, Route::Bage(Lang::Dockerfile));
        assert!(
            !names.contains(&"ci.yml"),
            "root .github/workflows/ci.yml is surface-owned: {names:?}"
        );
        // Ordinary source still survives — the exclusion is targeted.
        assert!(names.contains(&"lib.rs"));
    }

    #[test]
    fn walk_honors_gitignore_and_skip_list_but_keeps_manifests() {
        let dir = fixture_repo();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf())
            .expect("temp dir path is valid UTF-8");

        let walked = walk(&root).expect("walk fixture repo").files;
        let names: Vec<&str> = walked
            .iter()
            .map(|f| f.path.file_name().expect("file has a name"))
            .collect();

        // .gitignore-excluded content never appears.
        assert!(!names.contains(&"secret.txt"));
        // The lockfile (read by its surface) and the vendored dir never appear.
        assert!(!names.contains(&"Cargo.lock"));
        assert!(!names.contains(&"index.js"));

        // Manifests are explicitly NOT skipped despite living
        // alongside a lockfile the skip-list does exclude.
        assert!(names.contains(&"Cargo.toml"));
        assert!(names.contains(&"package.json"));
        assert!(names.contains(&"lib.rs"));
    }

    /// The files `reason` holds, in report order.
    fn named(walk: &Walk, reason: NotReadReason) -> Vec<&str> {
        walk.not_read
            .groups
            .iter()
            .filter(|g| g.reason == reason)
            .flat_map(|g| g.files.iter().map(|f| f.as_str()))
            .collect()
    }

    /// Every file the declared list drops is named under the skip list; a
    /// lockfile is not among them — it is read as dependency data.
    #[test]
    fn walk_declared_names_each_skip_listed_file() {
        let dir = fixture_repo();
        std::fs::write(dir.path().join("notes.tmp"), "scratch").expect("write notes.tmp");
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf())
            .expect("temp dir path is valid UTF-8");
        let skip = SkipList::from_literals(&[], &["node_modules"], &["tmp"]);

        let walked = walk_declared(&root, &skip, &CallIgnore::none()).expect("walk fixture repo");

        assert_eq!(
            named(&walked, NotReadReason::SkipList),
            ["node_modules/pkg/index.js", "notes.tmp"]
        );
        assert_eq!(
            named(&walked, NotReadReason::DependencyData),
            ["Cargo.lock"]
        );
        assert!(
            !walked.files.iter().any(|f| f.path == "Cargo.lock"),
            "a lockfile is the lockfile surface's, never a bage node"
        );
    }

    /// A git source applies the declared list to its tracked files and names
    /// every file it drops, exactly as a directory source does.
    #[test]
    fn walk_source_over_git_applies_the_declared_list_and_names_its_skips() {
        use crate::source::SourceTree;

        let (_dir, root) =
            crate::source::tests::repo_with(&[("keep.py", "k\n")], &[("a.py", "a\n")]);
        let source = SourceTree::open(&root, "main").expect("open");
        assert!(source.tracked_files().is_some(), "a git source");
        let skip = SkipList::from_literals(&[], &["src"], &[]);

        let walked = walk_source_declared(&source, &skip, &CallIgnore::none()).expect("walk");

        assert_eq!(named(&walked, NotReadReason::SkipList), ["src/a.py"]);
        let kept: Vec<&str> = walked.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(kept, vec!["keep.py"]);
    }

    /// Paths come back relative to the root, and a skip-list name ABOVE the
    /// root (`build/`) empties nothing: the skip list sees only the
    /// root-relative path.
    #[test]
    fn walk_yields_root_relative_paths_even_under_a_skip_listed_ancestor() {
        let dir = TempDir::new().expect("create temp dir");
        let root = Utf8PathBuf::from_path_buf(dir.path().join("build/checkout"))
            .expect("temp dir path is valid UTF-8");
        std::fs::create_dir_all(root.join("src")).expect("mkdir src");
        std::fs::write(root.join("src/lib.rs"), "fn main() {}\n").expect("write lib.rs");

        let walked: Vec<Utf8PathBuf> = walk(&root)
            .expect("walk checkout")
            .files
            .into_iter()
            .map(|f| f.path)
            .collect();
        assert_eq!(walked, vec![Utf8PathBuf::from("src/lib.rs")]);
    }

    #[test]
    fn root_relative_refuses_a_path_outside_the_root() {
        let err = root_relative(Utf8Path::new("/repo"), Utf8Path::new("/elsewhere/lib.rs"))
            .expect_err("a path outside the root has no root-relative form");
        assert!(matches!(err, WalkError::OutsideRoot { .. }), "{err:?}");
    }

    /// A file root, env or not, directly or through a link, is refused rather
    /// than yielded under an empty path no name rule can see.
    #[test]
    fn a_file_root_is_refused_not_walked() {
        let dir = TempDir::new().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
        std::fs::write(base.join(".env.local"), "KEY=secret\n").expect("env");
        std::fs::write(base.join("notes.txt"), "text\n").expect("txt");
        #[cfg(unix)]
        std::os::unix::fs::symlink(".env.local", base.join("checkout")).expect("link");
        let mut roots = vec![base.join(".env.local"), base.join("notes.txt")];
        if cfg!(unix) {
            roots.push(base.join("checkout"));
        }
        for root in roots {
            let err = walk_source_declared(
                &SourceTree::dir(root.clone()),
                &SkipList::shipped(),
                &CallIgnore::none(),
            )
            .expect_err("a file root is never walked");
            assert!(
                matches!(&err, WalkError::RootNotADirectory { root: r } if *r == root),
                "{root}: {err:?}"
            );
        }
    }

    #[test]
    fn walk_routes_every_surviving_file() {
        let dir = fixture_repo();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf())
            .expect("temp dir path is valid UTF-8");

        let walked = walk(&root).expect("walk fixture repo").files;
        let lib_rs = walked
            .iter()
            .find(|f| f.path.file_name() == Some("lib.rs"))
            .expect("lib.rs survived the walk");
        assert_eq!(lib_rs.route, Route::Bage(Lang::Rust));
    }

    #[test]
    fn walk_result_is_sorted_by_file_name_for_deterministic_ingest_order() {
        let dir = fixture_repo();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf())
            .expect("temp dir path is valid UTF-8");

        let walked = walk(&root).expect("walk fixture repo").files;
        let mut sorted = walked.clone();
        sorted.sort_by(|a, b| a.path.cmp(&b.path));
        assert_eq!(
            walked, sorted,
            "walk() must already be deterministically ordered"
        );
    }

    /// A file with no parse route, a paged document with no reader, is
    /// collected by name, never routed and never dropped. A file with no
    /// parser is plain text.
    #[test]
    fn unsupported_files_are_collected_not_routed() {
        let dir = TempDir::new().expect("tempdir");
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
        std::fs::write(root.join("lib.rs"), "fn f() {}\n").expect("rs");
        std::fs::write(root.join("solver.jl"), "f(x) = x\n").expect("jl");
        std::fs::write(root.join("book.epub"), "").expect("epub");

        let found = walk(&root).expect("walk");
        assert_eq!(
            found
                .files
                .iter()
                .map(|f| (f.path.as_str(), f.route))
                .collect::<Vec<_>>(),
            [
                ("lib.rs", Route::Bage(Lang::Rust)),
                ("solver.jl", Route::PlainText)
            ]
        );
        assert_eq!(found.unsupported, ["book.epub"]);
        assert_eq!(found.ignored_by_call, 0);
    }

    /// Every file Hylla leaves out before routing is named, on a directory
    /// source and a git source alike: none is dropped silently.
    #[test]
    fn files_left_out_before_routing_are_named_not_dropped() {
        let dir = TempDir::new().expect("tempdir");
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
        for (path, body) in [
            ("lib.rs", "fn f() {}\n"),
            ("vendor/solver.jl", "f(x) = x\n"),
            ("dist/app.jl", "g() = 1\n"),
            (".config/tool.jl", "h() = 2\n"),
            ("logo.png", ""),
            ("archive.zip", ""),
            (".env", "KEY=secret\n"),
            ("build/notes.md", "# notes\n"),
            ("Dockerfile", "FROM scratch\n"),
            ("Cargo.lock", "version = 3\n"),
            (".devcontainer/Dockerfile", "FROM scratch\n"),
            (".cargo/Cargo.lock", "version = 3\n"),
            (".github/workflows/ci.yml", "on: push\n"),
        ] {
            let full = root.join(path);
            std::fs::create_dir_all(full.parent().expect("parent")).expect("dir");
            std::fs::write(full, body).expect("write");
        }

        let on_disk = walk(&root).expect("walk");
        assert_eq!(on_disk.files.len(), 2, "{on_disk:?}");
        assert!(on_disk.unsupported.is_empty(), "{on_disk:?}");
        let named: Vec<(NotReadReason, &str)> = on_disk
            .not_read
            .groups
            .iter()
            .flat_map(|g| g.files.iter().map(move |f| (g.reason, f.as_str())))
            .collect();
        assert_eq!(
            named,
            [
                (NotReadReason::NeverIngested, ".env"),
                (NotReadReason::SkipList, "archive.zip"),
                (NotReadReason::SkipList, "build/notes.md"),
                (NotReadReason::SkipList, "dist/app.jl"),
                (NotReadReason::SkipList, "logo.png"),
                (NotReadReason::SkipList, "vendor/solver.jl"),
                (NotReadReason::Hidden, ".cargo/Cargo.lock"),
                (NotReadReason::Hidden, ".config/tool.jl"),
                (NotReadReason::Hidden, ".devcontainer/Dockerfile"),
                (NotReadReason::BuildSurface, ".github/workflows/ci.yml"),
                (NotReadReason::DependencyData, "Cargo.lock"),
            ]
        );

        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(&root)
                .output()
                .expect("git");
            assert!(out.status.success(), "{args:?}: {out:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["add", "-f", "."]);
        git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "init",
        ]);
        let source = SourceTree::open(&root, "main").expect("git source");
        assert_eq!(walk_source(&source).expect("walk"), on_disk);
        // The repository store is no file of the artifact: walking the same
        // directory now that `.git` exists names nothing new.
        assert!(root.join(".git/HEAD").is_file());
        assert_eq!(walk(&root).expect("walk"), on_disk);
    }

    /// A branch honours its committed `.hylla/ingest-ignore` exactly as a
    /// directory walk of the same tree does, negations included; `.ignore`
    /// files leave nothing out of either; and an uncommitted edit to the
    /// ingest ignore changes nothing the branch reads.
    #[test]
    fn a_branch_and_its_directory_honour_the_same_ignore_files() {
        let dir = TempDir::new().expect("tempdir");
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
        for (path, body) in [
            (
                ".hylla/ingest-ignore",
                "evidence/\n*.json\n!app/keep.json\napp/local.rs\n",
            ),
            (".ignore", "lib.rs\n"),
            ("app/.ignore", "main.rs\n"),
            ("lib.rs", "fn f() {}\n"),
            ("data.json", "{}\n"),
            ("evidence/run.rs", "fn r() {}\n"),
            ("evidence/raw/out.md", "# out\n"),
            ("app/keep.json", "{}\n"),
            ("app/drop.json", "{}\n"),
            ("app/local.rs", "fn l() {}\n"),
            ("app/main.rs", "fn m() {}\n"),
            ("local.rs", "fn top() {}\n"),
        ] {
            let full = root.join(path);
            std::fs::create_dir_all(full.parent().expect("parent")).expect("dir");
            std::fs::write(full, body).expect("write");
        }
        let on_disk = walk(&root).expect("walk");
        let kept: Vec<&str> = on_disk.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(kept, ["app/keep.json", "app/main.rs", "lib.rs", "local.rs"]);

        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(&root)
                .output()
                .expect("git");
            assert!(out.status.success(), "{args:?}: {out:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["add", "-f", "."]);
        git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "init",
        ]);
        // On disk only: the branch still holds the committed rules.
        std::fs::write(root.join(".hylla/ingest-ignore"), "").expect("edit");
        let source = SourceTree::open(&root, "main").expect("git source");
        assert_eq!(walk_source(&source).expect("walk"), on_disk);
    }

    /// A directory walk refuses an ingest ignore it cannot apply, naming the
    /// file, as a branch does: a declaration that silently stops excluding
    /// changes what the ingest reads.
    #[test]
    fn a_directory_walk_refuses_an_ingest_ignore_it_cannot_apply() {
        for (case, body) in [
            ("a pattern that does not compile", b"[z-a]\n".as_slice()),
            ("not UTF-8", b"\xff\n".as_slice()),
        ] {
            let dir = TempDir::new().expect("tempdir");
            let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
            std::fs::create_dir_all(root.join(".hylla")).expect("dir");
            std::fs::write(root.join(".hylla/ingest-ignore"), body).expect("write");
            std::fs::write(root.join("lib.rs"), "fn f() {}\n").expect("write");
            let err = walk(&root).expect_err(case);
            assert!(
                err.to_string().contains(".hylla/ingest-ignore"),
                "{case}: {err}"
            );
        }
    }

    /// A surface file the call ignores is not read another way: it counts as
    /// ignored, never as read.
    #[test]
    fn an_ignored_surface_file_is_not_reported_as_read() {
        let dir = TempDir::new().expect("tempdir");
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
        std::fs::write(root.join("lib.rs"), "fn f() {}\n").expect("rs");
        std::fs::write(root.join("Cargo.lock"), "version = 3\n").expect("lock");
        std::fs::create_dir_all(root.join(".github/workflows")).expect("workflows");
        std::fs::write(root.join(".github/workflows/ci.yml"), "on: push\n").expect("ci");
        let ignore = CallIgnore::new(&["Cargo.lock", ".github/workflows/ci.yml"]).expect("pattern");

        let found = walk_declared(&root, &SkipList::shipped(), &ignore).expect("walk");
        assert!(found.not_read.is_empty(), "{found:?}");
        assert_eq!(found.ignored_by_call, 2);
    }

    /// The call's ignore list removes a file from BOTH lists, on a directory
    /// source and a git source alike, and the count says so.
    #[test]
    fn call_ignore_applies_to_directory_and_git_tree_sources() {
        let dir = TempDir::new().expect("tempdir");
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8");
        std::fs::create_dir_all(root.join("scripts")).expect("dir");
        std::fs::write(root.join("lib.rs"), "fn f() {}\n").expect("rs");
        std::fs::write(root.join("solver.jl"), "f(x) = x\n").expect("jl");
        std::fs::write(root.join("scripts/run.jl"), "run()\n").expect("jl");
        let ignore = CallIgnore::new(&["*.jl"]).expect("pattern");

        let on_disk = walk_declared(&root, &SkipList::shipped(), &ignore).expect("walk");
        assert!(on_disk.unsupported.is_empty(), "{on_disk:?}");
        assert_eq!(on_disk.ignored_by_call, 2);
        assert_eq!(on_disk.files.len(), 1);

        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(&root)
                .output()
                .expect("git");
            assert!(out.status.success(), "{args:?}: {out:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["add", "."]);
        git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "init",
        ]);
        let source = SourceTree::open(&root, "main").expect("git source");
        assert!(source.is_committed_tree());
        let from_git = walk_source_declared(&source, &SkipList::shipped(), &ignore).expect("walk");
        assert_eq!(from_git, on_disk);
    }
}
