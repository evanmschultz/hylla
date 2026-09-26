//! Gitignore-aware repo walk (SPEC §6.6.5).
//!
//! Ingest scope is *all-minus-binary-skip-list*, not an allow-list, so the
//! walk itself must be permissive: it uses the `ignore` crate (ripgrep's
//! walker) purely for `.gitignore`/`.ignore`/global-git-excludes awareness
//! and deterministic ordering, then layers the declared
//! [`crate::skiplist::SkipList`] on top — `ignore` knows nothing about
//! vendored dirs or binaries, and the skip-list knows nothing about a repo's
//! own ignore rules, so neither alone is the full predicate set.
//! Every surviving file is routed via [`crate::router::route`] so callers
//! get one [`WalkedFile`] shape instead of re-deriving both decisions.

use camino::{Utf8Path, Utf8PathBuf};
use ignore::WalkBuilder;
use thiserror::Error;

use crate::router::{self, Route};
use crate::skiplist::{SkipList, SkipListed};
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

/// What one walk yielded: the files to route, and every file the declared
/// skip list kept out, so the ingest report can name each one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Walked {
    /// Surviving files, routed, in path order.
    pub files: Vec<WalkedFile>,
    /// Files the skip list dropped, in path order.
    pub skip_listed: Vec<SkipListed>,
}

impl Walked {
    fn admit(&mut self, path: Utf8PathBuf, skip: &SkipList) {
        // Tested on the root-relative path: an ancestor of the checkout named
        // `build` or `target` must not empty the artifact.
        if let Some(rule) = skip.matching_rule(&path) {
            self.skip_listed.push(SkipListed { path, rule });
            return;
        }
        // EXCLUSIVE routing (S4 seal): a Dockerfile, a root workflow or a
        // lockfile is minted by its surface walker ONLY. Skipping it here — via
        // the SAME matcher the walkers INCLUDE with — keeps the main walk from
        // minting a bage node that clobbers the surface node at the same id.
        if crate::surfaces::classify::is_surface_owned(&path) {
            return;
        }
        let route = router::route(&path);
        self.files.push(WalkedFile { path, route });
    }
}

/// [`walk_declared`] under the shipped skip list.
///
/// # Errors
/// As [`walk_declared`].
pub fn walk(root: &Utf8Path) -> Result<Vec<WalkedFile>, WalkError> {
    walk_declared(root, &SkipList::shipped()).map(|walked| walked.files)
}

/// Walks `root`, honoring `.gitignore`/`.ignore`/global git excludes plus the
/// declared `skip` list, and routes every surviving file via
/// [`router::route`].
///
/// Entries are sorted by file name so ingest order is deterministic across
/// runs on the same tree — downstream builders (a later ingest unit) rely on
/// stable source-order iteration when assigning declaration-order IDs.
/// Directories are never yielded in the result: `ignore::Walk` still
/// produces a `DirEntry` for a non-pruned directory itself (it only prunes
/// its *contents* when ignored), so this filters to `file_type().is_file()`
/// explicitly rather than trusting the walk to only hand back files.
///
/// # Errors
/// [`WalkError`] when the walk cannot read an entry or yields a path it cannot
/// key.
pub fn walk_declared(root: &Utf8Path, skip: &SkipList) -> Result<Walked, WalkError> {
    let mut builder = WalkBuilder::new(root.as_std_path());
    builder.sort_by_file_name(|a, b| a.cmp(b));
    // `ignore` only honors `.gitignore`/local excludes when the walked root
    // sits inside an actual `.git` repo by default. Ingest targets are
    // arbitrary repo checkouts (real `.git` present in practice) but also
    // fixture trees in tests — relaxing this lets `.gitignore` apply
    // uniformly instead of silently going inert outside a git repo.
    builder.require_git(false);

    let mut walked = Walked::default();
    for entry in builder.build() {
        let entry = entry?;
        if !entry
            .file_type()
            .is_some_and(|file_type| file_type.is_file())
        {
            continue;
        }
        let path = Utf8PathBuf::from_path_buf(entry.into_path()).map_err(WalkError::NonUtf8)?;
        walked.admit(root_relative(root, &path)?, skip);
    }
    Ok(walked)
}

/// The files one ingest reads from `source` under the declared `skip` list,
/// routed and in path order.
///
/// A git source lists the declared head's tree: tracked files are the branch
/// whatever `.gitignore` says, and untracked ones never appear. The same
/// hidden-path, skip-list and surface-ownership filters as [`walk_declared`]
/// apply, so one tree yields one file set whether read from git or from disk.
///
/// # Errors
/// As [`walk_declared`] for a directory source; a git source cannot fail here.
pub fn walk_source(source: &SourceTree, skip: &SkipList) -> Result<Walked, WalkError> {
    let Some(tracked) = source.tracked_files() else {
        return walk_declared(source.root(), skip);
    };
    let mut walked = Walked::default();
    for path in tracked.filter(|path| !is_hidden(path)) {
        walked.admit(path.to_owned(), skip);
    }
    Ok(walked)
}

/// A path with a dot-named component: the set [`walk`]'s `ignore` walker
/// leaves out by default, applied to tree paths so both sources agree.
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
    /// skip-list-excluded lockfile/vendored dir, a manifest that must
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

        // Build-surface files the surface walkers own EXCLUSIVELY — the main
        // walk must NOT yield these (else a colliding bage node clobbers the
        // surface node at the same id).
        std::fs::write(root.join("Dockerfile"), "FROM scratch\n").expect("write Dockerfile");
        std::fs::create_dir_all(root.join(".github/workflows")).expect("mkdir workflows");
        std::fs::write(root.join(".github/workflows/ci.yml"), "name: ci\n").expect("write ci.yml");

        dir
    }

    /// EXCLUSIVE routing (S4 seal): a Dockerfile and a root `.github/workflows`
    /// YAML are surface-owned, so the main structural walk must skip both — no
    /// bage node at the id the surface walker will mint, no silent clobber.
    #[test]
    fn walk_excludes_surface_owned_dockerfile_and_workflow() {
        let dir = fixture_repo();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf())
            .expect("temp dir path is valid UTF-8");

        let walked = walk(&root).expect("walk fixture repo");
        let names: Vec<&str> = walked
            .iter()
            .map(|f| f.path.file_name().expect("file has a name"))
            .collect();

        assert!(
            !names.contains(&"Dockerfile"),
            "Dockerfile is surface-owned; the main walk must not route it: {names:?}"
        );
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

        let walked = walk(&root).expect("walk fixture repo");
        let names: Vec<&str> = walked
            .iter()
            .map(|f| f.path.file_name().expect("file has a name"))
            .collect();

        // .gitignore-excluded content never appears.
        assert!(!names.contains(&"secret.txt"));
        // skip-list-excluded lockfile and vendored dir never appear.
        assert!(!names.contains(&"Cargo.lock"));
        assert!(!names.contains(&"index.js"));

        // Manifests are explicitly NOT skipped (§6.6.5) despite living
        // alongside a lockfile the skip-list does exclude.
        assert!(names.contains(&"Cargo.toml"));
        assert!(names.contains(&"package.json"));
        // Ordinary source survives too. (`.gitignore` itself is a hidden
        // dotfile, excluded by `ignore`'s default hidden-file filter — not
        // part of the skip-list or gitignore contract this test targets.)
        assert!(names.contains(&"lib.rs"));
    }

    /// Every file the declared list drops comes back named with the literal
    /// that dropped it; lockfiles are not among them.
    #[test]
    fn walk_declared_names_each_skip_listed_file_and_its_rule() {
        use crate::skiplist::SkipRule;

        let dir = fixture_repo();
        std::fs::write(dir.path().join("notes.tmp"), "scratch").expect("write notes.tmp");
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf())
            .expect("temp dir path is valid UTF-8");
        let skip = SkipList::from_literals(&[], &["node_modules"], &["tmp"]);

        let walked = walk_declared(&root, &skip).expect("walk fixture repo");

        assert_eq!(
            walked.skip_listed,
            vec![
                SkipListed {
                    path: "node_modules/pkg/index.js".into(),
                    rule: SkipRule::Dir("node_modules".into()),
                },
                SkipListed {
                    path: "notes.tmp".into(),
                    rule: SkipRule::Extension("tmp".into()),
                },
            ]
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
        use crate::skiplist::SkipRule;
        use crate::source::SourceTree;

        let (_dir, root) =
            crate::source::tests::repo_with(&[("keep.py", "k\n")], &[("a.py", "a\n")]);
        let source = SourceTree::open(&root, "main").expect("open");
        assert!(source.tracked_files().is_some(), "a git source");
        let skip = SkipList::from_literals(&[], &["src"], &[]);

        let walked = walk_source(&source, &skip).expect("walk");

        assert_eq!(
            walked.skip_listed,
            vec![SkipListed {
                path: "src/a.py".into(),
                rule: SkipRule::Dir("src".into()),
            }]
        );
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

    #[test]
    fn walk_routes_every_surviving_file() {
        let dir = fixture_repo();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf())
            .expect("temp dir path is valid UTF-8");

        let walked = walk(&root).expect("walk fixture repo");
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

        let walked = walk(&root).expect("walk fixture repo");
        let mut sorted = walked.clone();
        sorted.sort_by(|a, b| a.path.cmp(&b.path));
        assert_eq!(
            walked, sorted,
            "walk() must already be deterministically ordered"
        );
    }
}
