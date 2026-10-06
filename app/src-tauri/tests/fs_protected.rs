//! A home-like temp tree with an injected protected set stands in for the real
//! ~/Pictures: the real one must never be touched to prove the guard.

mod common;

use std::fs::{File, FileTimes};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::FsFixture;
use grep_regex::RegexMatcherBuilder;
use hylla_app_lib::modules::fs::grep::{glob_in, search_tree};
use hylla_app_lib::modules::fs::protected::ProtectedSet;
use hylla_app_lib::modules::fs::search::{list_files_in, search_in, MAX_SCANNED};
use hylla_app_lib::modules::fs::to_canon;
use hylla_app_lib::modules::fs::tree::{list_subdirs_in, read_dir_with, EntryKind};
use hylla_app_lib::modules::workspace::WorkspaceEnv;

const BUNDLE: &str = "code/Photos Library.photoslibrary";

fn home_like() -> (FsFixture, Arc<ProtectedSet>) {
    let fx = FsFixture::new();
    fx.write("code/app.rs", "needle\n");
    fx.write("Pictures/secret.txt", "needle\n");
    fx.write("Pictures/inner/deep.txt", "needle\n");
    fx.write(&format!("{BUNDLE}/db.txt"), "needle\n");
    let set = ProtectedSet::declared(
        &["~/Pictures".to_string()],
        &[".photoslibrary".to_string()],
        std::slice::from_ref(&fx.root),
    )
    .expect("declared");
    (fx, Arc::new(set))
}

fn inside(path: &Path, guarded: &[PathBuf]) -> bool {
    guarded.iter().any(|g| path.starts_with(g))
}

fn guarded(fx: &FsFixture) -> Vec<PathBuf> {
    vec![fx.root.join("Pictures"), fx.root.join(BUNDLE)]
}

#[test]
fn listing_home_shows_protected_child_without_statting_it() {
    let (fx, set) = home_like();
    let mut statted: Vec<PathBuf> = Vec::new();
    let entries = read_dir_with(&fx.root, false, true, &set, &mut |p| {
        statted.push(p.to_path_buf());
        std::fs::metadata(p)
    })
    .expect("read_dir");

    let pics = entries
        .iter()
        .find(|e| e.name == "Pictures")
        .expect("name shown");
    assert!(pics.protected);
    assert!(matches!(pics.kind, EntryKind::Dir));
    assert!(
        !statted.iter().any(|p| inside(p, &guarded(&fx))),
        "stat reached a protected path: {statted:?}"
    );
    assert!(
        statted.contains(&fx.root.join("code")),
        "normal child statted"
    );
}

#[test]
fn listing_parent_of_a_bundle_does_not_stat_the_bundle() {
    let (fx, set) = home_like();
    let mut statted: Vec<PathBuf> = Vec::new();
    let entries = read_dir_with(&fx.root.join("code"), false, false, &set, &mut |p| {
        statted.push(p.to_path_buf());
        std::fs::metadata(p)
    })
    .expect("read_dir");
    let bundle = entries
        .iter()
        .find(|e| e.name.ends_with(".photoslibrary"))
        .expect("bundle name shown");
    assert!(bundle.protected);
    assert!(!statted.iter().any(|p| inside(p, &guarded(&fx))));
}

#[test]
fn opening_protected_folder_explicitly_lists_it() {
    let (fx, set) = home_like();
    let entries = read_dir_with(&fx.root.join("Pictures"), false, false, &set, &mut |p| {
        std::fs::metadata(p)
    })
    .expect("explicit open");
    let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["inner", "secret.txt"]);
    assert!(entries.iter().all(|e| !e.protected));
}

#[test]
fn fuzzy_search_from_home_skips_and_reports_protected() {
    let (fx, set) = home_like();
    let ws = WorkspaceEnv::from_option(None);
    let res = search_in(
        &fx.root,
        &fx.root_str(),
        &ws,
        "txt",
        0,
        Some(100),
        false,
        MAX_SCANNED,
        set,
    );
    let rels: Vec<_> = res.hits.iter().map(|h| h.rel.as_str()).collect();
    assert!(rels.is_empty(), "no txt outside protected: {rels:?}");
    let mut want = vec![
        to_canon(fx.root.join("Pictures")),
        to_canon(fx.root.join(BUNDLE)),
    ];
    want.sort();
    assert_eq!(res.skipped_protected, want);
}

#[test]
fn list_files_from_home_skips_and_reports_protected() {
    let (fx, set) = home_like();
    let res = list_files_in(&fx.root, 1000, 16, false, set);
    assert_eq!(res.files, ["code/app.rs"]);
    assert_eq!(res.skipped_protected.len(), 2);
}

#[test]
fn grep_from_home_skips_and_reports_protected() {
    let (fx, set) = home_like();
    let ws = WorkspaceEnv::from_option(None);
    let matcher = RegexMatcherBuilder::new().build("needle").unwrap();
    let res = search_tree(
        &fx.root,
        &fx.root_str(),
        &ws,
        &matcher,
        &None,
        100,
        &|| false,
        set,
    );
    let rels: Vec<_> = res.hits.iter().map(|h| h.rel.as_str()).collect();
    assert_eq!(rels, ["code/app.rs"]);
    assert_eq!(res.skipped_protected.len(), 2);
}

#[test]
fn glob_from_home_skips_and_reports_protected() {
    let (fx, set) = home_like();
    let ws = WorkspaceEnv::from_option(None);
    let res = glob_in(&fx.root, &fx.root_str(), &ws, "**/*", 100, set).expect("glob");
    let rels: Vec<_> = res.hits.iter().map(|h| h.rel.as_str()).collect();
    assert_eq!(rels, ["code/app.rs"]);
    assert_eq!(res.skipped_protected.len(), 2);
}

#[test]
fn walk_rooted_at_protected_folder_is_explicit_consent() {
    let (fx, set) = home_like();
    let pics = fx.root.join("Pictures");
    let res = list_files_in(&pics, 1000, 16, false, set);
    assert_eq!(res.files, ["inner/deep.txt", "secret.txt"]);
    assert!(res.skipped_protected.is_empty());
}

/// An access time any later read of the file replaces.
fn long_ago() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_000_000_000)
}

fn age(path: &Path) {
    File::open(path)
        .and_then(|f| f.set_times(FileTimes::new().set_accessed(long_ago())))
        .unwrap_or_else(|e| panic!("age {}: {e}", path.display()));
}

fn read_since_aged(path: &Path) -> bool {
    std::fs::metadata(path).unwrap().accessed().unwrap() != long_ago()
}

/// Ignore files whose access time shows what a walk opened. A walker reads a
/// folder's `.gitignore` as it takes on that folder's rules, so one read
/// inside a protected folder means the walk went into it. The one at the
/// root is read by every walk: if it stays unread, this filesystem keeps no
/// read times and the tripwires below could not fire.
struct Tripwires {
    guarded: Vec<PathBuf>,
    control: PathBuf,
}

fn tripwired() -> (FsFixture, Arc<ProtectedSet>, Tripwires) {
    let (fx, set) = home_like();
    let control = fx.root.join(".gitignore");
    let guarded = vec![
        fx.root.join("Pictures/.gitignore"),
        fx.root.join(BUNDLE).join(".gitignore"),
    ];
    let wires = Tripwires { guarded, control };
    wires.arm();
    (fx, set, wires)
}

impl Tripwires {
    /// Writes every ignore file, or rewrites it, and sets it unread.
    fn arm(&self) {
        for path in self.guarded.iter().chain([&self.control]) {
            std::fs::write(path, "matches-nothing-here\n").unwrap();
            age(path);
        }
    }

    fn assert_untouched(&self, walk: &str) {
        assert!(
            read_since_aged(&self.control),
            "{walk}: the root's .gitignore shows no read, so no tripwire here can fire"
        );
        for path in &self.guarded {
            assert!(
                !read_since_aged(path),
                "{walk} opened {} inside a protected folder",
                path.display()
            );
        }
    }
}

#[test]
fn fuzzy_search_never_opens_a_protected_folder() {
    let (fx, set, wires) = tripwired();
    let ws = WorkspaceEnv::from_option(None);
    search_in(
        &fx.root,
        &fx.root_str(),
        &ws,
        "txt",
        0,
        Some(100),
        false,
        MAX_SCANNED,
        set,
    );
    wires.assert_untouched("fs_search");
}

#[test]
fn list_files_never_opens_a_protected_folder() {
    let (fx, set, wires) = tripwired();
    list_files_in(&fx.root, 1000, 16, false, set);
    wires.assert_untouched("fs_list_files");
}

#[test]
fn glob_never_opens_a_protected_folder() {
    let (fx, set, wires) = tripwired();
    let ws = WorkspaceEnv::from_option(None);
    glob_in(&fx.root, &fx.root_str(), &ws, "**/*", 100, set).expect("glob");
    wires.assert_untouched("fs_glob");
}

#[test]
fn grep_never_opens_a_protected_folder() {
    let (fx, set, wires) = tripwired();
    let ws = WorkspaceEnv::from_option(None);
    let matcher = RegexMatcherBuilder::new().build("needle").unwrap();
    search_tree(
        &fx.root,
        &fx.root_str(),
        &ws,
        &matcher,
        &None,
        100,
        &|| false,
        set,
    );
    wires.assert_untouched("fs_grep");
}

#[test]
fn git_decorations_never_open_a_protected_folder() {
    let (fx, set, wires) = tripwired();
    fx.mkdir(".git");
    let entries =
        read_dir_with(&fx.root, false, true, &set, &mut |p| std::fs::metadata(p)).unwrap();
    wires.assert_untouched("fs_read_dir with git decorations");
    let pics = entries.iter().find(|e| e.name == "Pictures").unwrap();
    assert!(pics.protected);
    assert!(!pics.gitignored, "git ignores nothing here");
}

/// Links that lead into a protected folder by every route a link can take:
/// absolute, relative with `..`, and through a second link.
#[cfg(unix)]
fn linked(fx: &FsFixture) {
    use std::os::unix::fs::symlink;
    symlink(fx.root.join("Pictures"), fx.root.join("docs")).unwrap();
    symlink("../Pictures/inner", fx.root.join("code/pics")).unwrap();
    symlink("hop2", fx.root.join("hop1")).unwrap();
    symlink("Pictures/inner", fx.root.join("hop2")).unwrap();
    symlink("code", fx.root.join("src")).unwrap();
}

#[cfg(unix)]
#[test]
fn a_link_into_a_protected_folder_is_named_never_followed() {
    let (fx, set) = home_like();
    linked(&fx);
    for dir in [fx.root.clone(), fx.root.join("code")] {
        let mut statted: Vec<PathBuf> = Vec::new();
        let entries = read_dir_with(&dir, false, false, &set, &mut |p| {
            statted.push(p.to_path_buf());
            std::fs::metadata(p)
        })
        .expect("read_dir");
        for link in ["docs", "hop1", "hop2", "pics"] {
            let path = dir.join(link);
            assert!(!statted.contains(&path), "followed {}", path.display());
            if let Some(entry) = entries.iter().find(|e| e.name == link) {
                assert!(entry.protected, "{link} is not marked protected");
                assert!(matches!(entry.kind, EntryKind::Symlink), "{link}");
            }
        }
    }
    // The control: a link to an ordinary folder is still followed.
    let mut statted: Vec<PathBuf> = Vec::new();
    read_dir_with(&fx.root, false, false, &set, &mut |p| {
        statted.push(p.to_path_buf());
        std::fs::metadata(p)
    })
    .unwrap();
    assert!(statted.contains(&fx.root.join("src")), "{statted:?}");
}

#[cfg(unix)]
#[test]
fn a_link_inside_an_opened_protected_folder_is_followed() {
    let (fx, set) = home_like();
    std::os::unix::fs::symlink("inner", fx.root.join("Pictures/alias")).unwrap();
    let mut statted: Vec<PathBuf> = Vec::new();
    let entries = read_dir_with(&fx.root.join("Pictures"), false, false, &set, &mut |p| {
        statted.push(p.to_path_buf());
        std::fs::metadata(p)
    })
    .unwrap();
    assert!(
        statted.contains(&fx.root.join("Pictures/alias")),
        "{statted:?}"
    );
    assert!(entries.iter().all(|e| !e.protected));
}

#[cfg(unix)]
#[test]
fn subfolder_list_never_follows_a_link_into_a_protected_folder() {
    let (fx, set) = home_like();
    linked(&fx);
    std::os::unix::fs::symlink(fx.root.join("code"), fx.root.join("Saved.photoslibrary")).unwrap();
    let names = list_subdirs_in(&fx.root, false, &set).expect("list");
    // A protected folder is named from its directory entry, never opened.
    assert_eq!(names, ["code", "Pictures", "src"]);
}

#[cfg(unix)]
#[test]
fn guard_matches_a_root_reached_through_a_symlink() {
    let (fx, set) = home_like();
    let link_parent = tempfile::TempDir::new().unwrap();
    let link = link_parent.path().join("home-link");
    std::os::unix::fs::symlink(&fx.root, &link).unwrap();
    let res = list_files_in(&link, 1000, 16, false, set);
    assert_eq!(res.files, ["code/app.rs"]);
    assert_eq!(res.skipped_protected.len(), 2);
}

/// HOME names the home through a link, and the declaration is expanded from
/// it: a walk or listing from the home's real path still never opens
/// Pictures, and a link to Pictures by its real path is still caught.
#[cfg(unix)]
#[test]
fn a_home_named_through_a_link_guards_its_real_path_too() {
    let fx = FsFixture::new();
    fx.write("code/app.rs", "needle\n");
    fx.write("Pictures/secret.txt", "needle\n");
    let link_parent = tempfile::TempDir::new().unwrap();
    let home_link = link_parent.path().join("home-link");
    std::os::unix::fs::symlink(&fx.root, &home_link).unwrap();
    let homes = hylla_app_lib::modules::fs::protected::home_list(Some(home_link), None);
    let set = Arc::new(
        ProtectedSet::declared(&["~/Pictures".to_string()], &[], &homes).expect("declared"),
    );
    let pictures = fx.root.join("Pictures");
    let wires = Tripwires {
        guarded: vec![pictures.join(".gitignore")],
        control: fx.root.join(".gitignore"),
    };
    let ws = WorkspaceEnv::from_option(None);
    let want = [to_canon(&pictures)];

    wires.arm();
    let res = list_files_in(&fx.root, 1000, 16, false, set.clone());
    wires.assert_untouched("fs_list_files from the real path");
    assert_eq!(res.files, ["code/app.rs"]);
    assert_eq!(res.skipped_protected, want);

    wires.arm();
    let res = glob_in(&fx.root, &fx.root_str(), &ws, "**/*", 100, set.clone()).expect("glob");
    wires.assert_untouched("fs_glob from the real path");
    assert_eq!(res.skipped_protected, want);

    let mut statted: Vec<PathBuf> = Vec::new();
    let entries = read_dir_with(&fx.root, false, false, &set, &mut |p| {
        statted.push(p.to_path_buf());
        std::fs::metadata(p)
    })
    .expect("read_dir");
    let pics = entries.iter().find(|e| e.name == "Pictures").unwrap();
    assert!(pics.protected, "Pictures is not marked protected");
    assert!(!statted.contains(&pictures), "stat reached {statted:?}");

    let link = fx.root.join("code/real-pics");
    std::os::unix::fs::symlink(&pictures, &link).unwrap();
    assert!(
        set.link_reaches_protected(&link, &fx.root.join("code")),
        "a link to Pictures by its real path is not seen to reach it"
    );
}

/// `path` with its last component in capitals, which a volume that ignores
/// case opens as the same folder. Refuses a volume that does not, where the
/// tests below would prove nothing.
#[cfg(target_os = "macos")]
fn recased(path: &Path) -> PathBuf {
    let name = path.file_name().unwrap().to_str().unwrap();
    let upper = path.with_file_name(name.to_uppercase());
    assert_ne!(upper, path, "{} has no letter to recase", path.display());
    assert!(
        upper.is_dir(),
        "{} is not found as {}: this volume tells case apart",
        path.display(),
        upper.display()
    );
    upper
}

#[cfg(target_os = "macos")]
#[test]
fn a_link_typed_in_another_case_is_named_never_followed() {
    let (fx, set) = home_like();
    let pictures = recased(&fx.root.join("Pictures"));
    std::os::unix::fs::symlink(pictures.join("inner"), fx.root.join("caselink")).unwrap();
    // Through the folder and back out: only a check that stops AT the
    // protected folder refuses this; one that steps inside resolves the
    // `..`s and lands on an ordinary folder.
    std::os::unix::fs::symlink(pictures.join("inner/../../code"), fx.root.join("through")).unwrap();
    // Straight at the folder, by an absolute and a relative route: only the
    // name the volume records for the last step shows where these land.
    std::os::unix::fs::symlink(&pictures, fx.root.join("exact")).unwrap();
    std::os::unix::fs::symlink(pictures.file_name().unwrap(), fx.root.join("rel")).unwrap();
    let links = ["caselink", "through", "exact", "rel"];

    let missed: Vec<&str> = links
        .into_iter()
        .filter(|link| !set.link_reaches_protected(&fx.root.join(link), &fx.root))
        .collect();
    assert!(
        missed.is_empty(),
        "not seen to reach the protected folder: {missed:?}"
    );
    let mut statted: Vec<PathBuf> = Vec::new();
    let entries = read_dir_with(&fx.root, false, false, &set, &mut |p| {
        statted.push(p.to_path_buf());
        std::fs::metadata(p)
    })
    .expect("read_dir");
    for link in links {
        let entry = entries.iter().find(|e| e.name == link).unwrap();
        assert!(entry.protected, "{link} is not marked protected");
        assert!(!statted.contains(&fx.root.join(link)), "followed {link}");
    }
    let names = list_subdirs_in(&fx.root, false, &set).expect("list");
    assert_eq!(names, ["code", "Pictures"]);
}

#[cfg(target_os = "macos")]
#[test]
fn listing_a_home_typed_in_another_case_does_not_stat_its_protected_child() {
    let (fx, set) = home_like();
    let home = recased(&fx.root);
    let mut statted: Vec<PathBuf> = Vec::new();
    let entries = read_dir_with(&home, false, false, &set, &mut |p| {
        statted.push(p.to_path_buf());
        std::fs::metadata(p)
    })
    .expect("read_dir");
    let pics = entries.iter().find(|e| e.name == "Pictures").unwrap();
    assert!(pics.protected, "Pictures is not marked protected");
    assert!(
        !statted.contains(&home.join("Pictures")),
        "stat reached a protected path: {statted:?}"
    );
    assert!(statted.contains(&home.join("code")), "{statted:?}");
}

/// The folder on disk is named in another case than the declaration names
/// it. A volume that ignores case opens both spellings as one folder, so the
/// declaration still covers it.
#[cfg(target_os = "macos")]
#[test]
fn a_folder_named_on_disk_in_another_case_than_declared_is_never_opened() {
    let fx = FsFixture::new();
    fx.write("code/app.rs", "needle\n");
    fx.write("pictures/secret.txt", "needle\n");
    assert!(
        fx.root.join("Pictures").is_dir(),
        "this volume tells case apart, so nothing here can be proven"
    );
    let set = pictures_declared(&fx);
    never_opened_by_any_walk(&fx, &set, &fx.root.join("pictures"));
}

/// As at app start, the set is built before the folder exists; the folder is
/// then made in another case than declared, so nothing read while building
/// the set can have named it.
#[cfg(target_os = "macos")]
#[test]
fn a_folder_made_in_another_case_after_the_set_was_built_is_never_opened() {
    let fx = FsFixture::new();
    fx.write("code/app.rs", "needle\n");
    let set = pictures_declared(&fx);
    fx.write("pictures/secret.txt", "needle\n");
    let on_disk = fx.root.join("pictures");
    never_opened_by_any_walk(&fx, &set, &on_disk);
    let link = fx.root.join("later-link");
    std::os::unix::fs::symlink(&on_disk, &link).unwrap();
    assert!(
        set.link_reaches_protected(&link, &fx.root),
        "a link to the folder made later is not seen to reach it"
    );
}

#[cfg(target_os = "macos")]
fn pictures_declared(fx: &FsFixture) -> Arc<ProtectedSet> {
    Arc::new(
        ProtectedSet::declared(
            &["~/Pictures".to_string()],
            &[],
            std::slice::from_ref(&fx.root),
        )
        .expect("declared"),
    )
}

/// Every walk from `fx.root`, and its listing, names `on_disk` as skipped
/// and never opens or stats it.
#[cfg(target_os = "macos")]
fn never_opened_by_any_walk(fx: &FsFixture, set: &Arc<ProtectedSet>, on_disk: &Path) {
    let on_disk = on_disk.to_path_buf();
    let wires = Tripwires {
        guarded: vec![on_disk.join(".gitignore")],
        control: fx.root.join(".gitignore"),
    };
    let ws = WorkspaceEnv::from_option(None);
    let matcher = RegexMatcherBuilder::new().build("needle").unwrap();
    let want = [to_canon(&on_disk)];

    wires.arm();
    let res = list_files_in(&fx.root, 1000, 16, false, set.clone());
    wires.assert_untouched("fs_list_files");
    assert_eq!(res.files, ["code/app.rs"]);
    assert_eq!(res.skipped_protected, want);

    wires.arm();
    let res = glob_in(&fx.root, &fx.root_str(), &ws, "**/*", 100, set.clone()).expect("glob");
    wires.assert_untouched("fs_glob");
    assert_eq!(res.skipped_protected, want);

    wires.arm();
    let res = search_in(
        &fx.root,
        &fx.root_str(),
        &ws,
        "txt",
        0,
        Some(100),
        false,
        MAX_SCANNED,
        set.clone(),
    );
    wires.assert_untouched("fs_search");
    assert_eq!(res.skipped_protected, want);

    wires.arm();
    let res = search_tree(
        &fx.root,
        &fx.root_str(),
        &ws,
        &matcher,
        &None,
        100,
        &|| false,
        set.clone(),
    );
    wires.assert_untouched("fs_grep");
    assert_eq!(res.skipped_protected, want);

    let mut statted: Vec<PathBuf> = Vec::new();
    let entries = read_dir_with(&fx.root, false, false, set, &mut |p| {
        statted.push(p.to_path_buf());
        std::fs::metadata(p)
    })
    .expect("read_dir");
    let pics = entries.iter().find(|e| e.name == "pictures").unwrap();
    assert!(pics.protected, "pictures is not marked protected");
    assert!(
        !statted.contains(&on_disk),
        "stat reached a protected path: {statted:?}"
    );
    assert!(statted.contains(&fx.root.join("code")), "{statted:?}");
}

/// Building the set reads nothing at the paths it names: whatever sits at
/// `~/Pictures` and `~/Library/Mobile Documents`, the set is the same.
#[cfg(unix)]
#[test]
fn the_set_is_the_same_whatever_is_at_the_folders_it_names() {
    use std::os::unix::fs::symlink;
    let fx = FsFixture::new();
    fx.mkdir("elsewhere");
    let declare = || {
        ProtectedSet::declared(
            &[
                "~/Pictures".to_string(),
                "~/Library/Mobile Documents".to_string(),
            ],
            &[".photoslibrary".to_string()],
            std::slice::from_ref(&fx.root),
        )
        .expect("declared")
    };
    let absent = declare();
    let pictures = fx.root.join("Pictures");
    let mut seen = Vec::new();

    fx.mkdir("pictures");
    fx.mkdir("library/mobile documents");
    seen.push(("present, in another case", declare()));
    std::fs::remove_dir_all(fx.root.join("pictures")).unwrap();
    std::fs::remove_dir_all(fx.root.join("library")).unwrap();

    fx.mkdir("Pictures");
    fx.mkdir("Library/Mobile Documents");
    seen.push(("present, as declared", declare()));
    std::fs::remove_dir_all(&pictures).unwrap();
    std::fs::remove_dir_all(fx.root.join("Library")).unwrap();

    symlink(fx.root.join("elsewhere"), &pictures).unwrap();
    symlink(fx.root.join("elsewhere"), fx.root.join("Library")).unwrap();
    seen.push(("a link to a folder elsewhere", declare()));
    std::fs::remove_file(&pictures).unwrap();
    std::fs::remove_file(fx.root.join("Library")).unwrap();

    symlink(fx.root.join("nothing-here"), &pictures).unwrap();
    seen.push(("a dangling link", declare()));

    let differing: Vec<&str> = seen
        .iter()
        .filter(|(_, set)| *set != absent)
        .map(|(state, _)| *state)
        .collect();
    assert!(
        differing.is_empty(),
        "the set changed with what is on disk: {differing:?}"
    );
}

/// Wide enough that a walk stopping at a small limit has met only some of
/// it, with folders enough for every walker thread to take some.
fn wide_tree() -> FsFixture {
    let fx = FsFixture::new();
    for dir in 0..64 {
        for file in 0..32 {
            fx.write(&format!("d{dir:02}/f{file:02}.txt"), "");
        }
    }
    fx
}

/// Which run of the same call, made `runs` times, first answered differently
/// from the first run, if any did.
fn first_difference<T: PartialEq>(runs: usize, call: impl Fn() -> T) -> Option<usize> {
    let first = call();
    (1..runs).find(|_| call() != first)
}

const RUNS: usize = 25;
/// Most of [`wide_tree`]: a walk this long outlasts the start of every walker
/// thread, so a walk on many threads meets its files in a different order.
const CAP: usize = 1500;

#[test]
fn a_walk_that_stops_at_its_limit_returns_the_same_set_every_time() {
    let fx = wide_tree();
    let none = Arc::new(ProtectedSet::default());
    let ws = WorkspaceEnv::from_option(None);
    let list = || list_files_in(&fx.root, CAP, 16, false, none.clone());
    let glob = || glob_in(&fx.root, &fx.root_str(), &ws, "**/*.txt", CAP, none.clone()).unwrap();
    let search = || {
        search_in(
            &fx.root,
            &fx.root_str(),
            &ws,
            "txt",
            0,
            None,
            false,
            CAP,
            none.clone(),
        )
    };
    // Each walk did stop at its limit, so the comparison below is of a part.
    let (l, g, s) = (list(), glob(), search());
    assert!(l.truncated && l.files.len() == CAP, "{}", l.files.len());
    assert!(g.truncated && g.hits.len() == CAP, "{}", g.hits.len());
    assert!(s.truncated && s.scan_limit == CAP, "{}", s.total);

    let glob_rels = || glob().hits.into_iter().map(|h| h.rel).collect::<Vec<_>>();
    let search_rels = || search().hits.into_iter().map(|h| h.rel).collect::<Vec<_>>();
    let differing: Vec<(&str, usize)> = [
        ("list files", first_difference(RUNS, || list().files)),
        ("glob", first_difference(RUNS, glob_rels)),
        ("search", first_difference(RUNS, search_rels)),
    ]
    .into_iter()
    .filter_map(|(what, run)| run.map(|r| (what, r)))
    .collect();
    assert!(
        differing.is_empty(),
        "answered differently on a later run: {differing:?}"
    );
}
