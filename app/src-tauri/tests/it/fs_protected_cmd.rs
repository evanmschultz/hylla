//! The commands read a process-wide declaration, so this binary holds exactly
//! one test: its install cannot race another test's.

use hylla_app_lib::modules::fs::grep::{fs_glob, fs_grep};
use hylla_app_lib::modules::fs::protected::{install, ProtectedSet};
use hylla_app_lib::modules::fs::search::{fs_list_files, fs_search};
use hylla_app_lib::modules::fs::to_canon;
use hylla_app_lib::modules::fs::tree::fs_read_dir;

#[test]
fn commands_refuse_undeclared_then_honour_the_installed_declaration() {
    let tmp = tempfile::TempDir::new().unwrap();
    let home = std::fs::canonicalize(tmp.path()).unwrap();
    std::fs::create_dir_all(home.join("code")).unwrap();
    std::fs::create_dir_all(home.join("Music")).unwrap();
    std::fs::write(home.join("code/a.txt"), "tune\n").unwrap();
    std::fs::write(home.join("Music/b.txt"), "tune\n").unwrap();
    let root = to_canon(&home);

    let refused = fs_list_files(root.clone(), None, None, None, None)
        .err()
        .expect("no declaration installed");
    assert!(
        refused.contains("protected-folder declaration"),
        "{refused}"
    );
    assert!(fs_read_dir(root.clone(), false, None, None).is_err());

    install(
        ProtectedSet::declared(&["~/Music".to_string()], &[], std::slice::from_ref(&home))
            .expect("declared"),
    );
    let music = to_canon(home.join("Music"));

    let listed = fs_read_dir(root.clone(), false, Some(true), None).unwrap();
    let m = listed.iter().find(|e| e.name == "Music").expect("shown");
    assert!(m.protected);

    let files = fs_list_files(root.clone(), None, None, None, None).unwrap();
    assert_eq!(files.files, ["code/a.txt"]);
    assert_eq!(files.skipped_protected, [music.as_str()]);

    let found = fs_search(root.clone(), "txt".into(), None, None, None, None).unwrap();
    assert_eq!(found.hits.len(), 1);
    assert_eq!(found.skipped_protected, [music.as_str()]);

    let grep = fs_grep("tune".into(), root.clone(), None, None, None, None).unwrap();
    assert_eq!(grep.hits.len(), 1);
    assert_eq!(grep.skipped_protected, [music.as_str()]);

    let glob = fs_glob("**/*.txt".into(), root.clone(), None, None).unwrap();
    assert_eq!(glob.hits.len(), 1);
    assert_eq!(glob.skipped_protected, [music.as_str()]);

    let opened = fs_list_files(music, None, None, None, None).unwrap();
    assert_eq!(opened.files, ["b.txt"], "explicit open still works");
}
