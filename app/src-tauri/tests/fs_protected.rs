//! A home-like temp tree with an injected protected set stands in for the real
//! ~/Pictures: the real one must never be touched to prove the guard.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::FsFixture;
use grep_regex::RegexMatcherBuilder;
use hylla_app_lib::modules::fs::grep::{glob_in, search_tree};
use hylla_app_lib::modules::fs::protected::ProtectedSet;
use hylla_app_lib::modules::fs::search::{list_files_in, search_in};
use hylla_app_lib::modules::fs::to_canon;
use hylla_app_lib::modules::fs::tree::{read_dir_with, EntryKind};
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
        Some(&fx.root),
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
