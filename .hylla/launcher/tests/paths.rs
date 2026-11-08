//! How the launcher resolves an agent's home when what is on disk is not what it expects: a file
//! where the home or a folder above it should be. Each is refused by name, never read as absent.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use common::{World, clean_env, touch};
use hylla_agent_launch::{LaunchError, Mode, compacted, new_agent, prepare, show, worktree_add};

#[test]
fn a_file_where_the_home_should_be_is_no_agent() {
    let w = World::new();
    let home = w.home("f1");
    touch(&home);
    let place = w.place();
    let no_agent = |e: LaunchError| match e {
        LaunchError::NoSuchAgent { home: h } => h == home,
        other => panic!("{other:?}"),
    };
    assert!(no_agent(
        show(&place, "f1", Mode::Start, "claude").unwrap_err()
    ));
    assert!(no_agent(
        prepare(
            &place,
            &clean_env(),
            "f1",
            Mode::Start,
            &[],
            "claude",
            &w.exe
        )
        .unwrap_err()
    ));
    assert!(no_agent(
        worktree_add(&place, "f1", &w.worktree("a")).unwrap_err()
    ));
    assert!(no_agent(compacted(&place, "f1", &b""[..]).unwrap_err()));
    assert_eq!(
        std::fs::read_to_string(&home).unwrap(),
        "x\n",
        "the file is left as it is"
    );
}

#[test]
fn a_file_where_a_folder_above_the_home_should_be_is_an_error_naming_the_home() {
    let w = World::new();
    let project = w.root.join("hylla");
    touch(&project);
    let home = project.join("n1");
    match new_agent(
        &w.place(),
        &clean_env(),
        w.spec("n1", "builder", &[]),
        &w.exe,
    ) {
        Err(LaunchError::Io { path, source }) => {
            assert_eq!(path, home);
            assert_eq!(source.kind(), std::io::ErrorKind::NotADirectory);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(std::fs::read_to_string(&project).unwrap(), "x\n");
}

fn new_with_skill_dir(w: &World, dir: &Path) -> Result<camino::Utf8PathBuf, LaunchError> {
    let mut spec = w.spec("s1", "planner", &[]);
    spec.skill_dirs = vec![dir.to_owned()];
    new_agent(&w.place(), &clean_env(), spec, &w.exe)
}

#[test]
fn a_skill_folder_path_that_cannot_be_resolved_is_an_error_not_missing() {
    let w = World::new();
    let file = w.base().join("file");
    touch(&file);
    let through = file.join("drain");
    match new_with_skill_dir(&w, &through) {
        Err(LaunchError::Io { path, source }) => {
            assert_eq!(path, through);
            assert_eq!(source.kind(), std::io::ErrorKind::NotADirectory);
        }
        other => panic!("{other:?}"),
    }
    assert!(!w.home("s1").exists());
}

#[test]
fn a_skill_md_that_is_a_folder_is_refused() {
    let w = World::new();
    let dir = w.base().join("skill-src").join("drain");
    std::fs::create_dir_all(dir.join("SKILL.md")).unwrap();
    touch(&dir.join("SKILL.md").join("inner.md"));
    assert!(matches!(
        new_with_skill_dir(&w, &dir),
        Err(LaunchError::SkillDirEntryNotRegular { path }) if path == dir.join("SKILL.md")
    ));
    assert!(!w.home("s1").exists());
}

/// An agent `s1` with a skill folder `drain` holding `refs/sub/notes.md`; the source and the home.
fn agent_with_nested_skill(w: &World) -> (PathBuf, PathBuf) {
    let src = w.base().join("skill-src").join("drain");
    touch(&src.join("SKILL.md"));
    touch(&src.join("refs/sub/notes.md"));
    let home = new_with_skill_dir(w, &src).unwrap().into_std_path_buf();
    (src, home)
}

#[test]
fn a_home_path_through_a_file_is_refused_at_the_part_that_cannot_be_inspected() {
    let w = World::new();
    let (_src, home) = agent_with_nested_skill(&w);
    let refs = home.join(".claude/skills/drain/refs");
    std::fs::remove_dir_all(&refs).unwrap();
    touch(&refs);
    match prepare(
        &w.place(),
        &clean_env(),
        "s1",
        Mode::Start,
        &[],
        "claude",
        &w.exe,
    ) {
        Err(LaunchError::Io { path, source }) => {
            assert_eq!(path, refs.join("sub"));
            assert_eq!(source.kind(), std::io::ErrorKind::NotADirectory);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(std::fs::read_to_string(&refs).unwrap(), "x\n");
}

#[test]
fn an_unreadable_copy_of_a_file_gone_at_the_source_is_an_error_and_kept() {
    let w = World::new();
    let (src, home) = agent_with_nested_skill(&w);
    let copy = home.join(".claude/skills/drain/refs/sub/notes.md");
    std::fs::remove_file(src.join("refs/sub/notes.md")).unwrap();
    std::fs::set_permissions(&copy, std::fs::Permissions::from_mode(0o000)).unwrap();
    let _restore = RestoreMode(copy.clone());
    match prepare(
        &w.place(),
        &clean_env(),
        "s1",
        Mode::Start,
        &[],
        "claude",
        &w.exe,
    ) {
        Err(LaunchError::Io { path, source }) => {
            assert_eq!(path, copy);
            assert_eq!(source.kind(), std::io::ErrorKind::PermissionDenied);
        }
        other => panic!("{other:?}"),
    }
    assert!(
        copy.exists(),
        "a copy it cannot prove it wrote is never removed"
    );
}

#[test]
fn a_copy_gone_from_both_the_source_and_the_home_is_simply_dropped() {
    let w = World::new();
    let (src, home) = agent_with_nested_skill(&w);
    let rel = ".claude/skills/drain/refs/sub/notes.md";
    std::fs::remove_file(src.join("refs/sub/notes.md")).unwrap();
    std::fs::remove_file(home.join(rel)).unwrap();
    prepare(
        &w.place(),
        &clean_env(),
        "s1",
        Mode::Start,
        &[],
        "claude",
        &w.exe,
    )
    .expect("nothing is lost, so nothing is refused");
    let stamp: hylla_agent_launch::Stamp =
        serde_json::from_slice(&std::fs::read(home.join(".launcher/stamp.json")).unwrap()).unwrap();
    assert!(!stamp.files.contains_key(rel));
}

#[test]
fn a_stamp_naming_one_file_twice_removes_it_once_and_starts() {
    let w = World::new();
    let (src, home) = agent_with_nested_skill(&w);
    let copy = home.join(".claude/skills/drain/refs/sub/notes.md");
    let stamp_path = home.join(".launcher/stamp.json");
    let mut stamp: hylla_agent_launch::Stamp =
        serde_json::from_slice(&std::fs::read(&stamp_path).unwrap()).unwrap();
    let digest = stamp.files[".claude/skills/drain/refs/sub/notes.md"].clone();
    // Two spellings, one file: the second removal finds it already gone.
    stamp
        .files
        .insert(".claude/skills/drain/refs//sub/notes.md".into(), digest);
    std::fs::write(&stamp_path, serde_json::to_vec(&stamp).unwrap()).unwrap();
    std::fs::remove_file(src.join("refs/sub/notes.md")).unwrap();
    prepare(
        &w.place(),
        &clean_env(),
        "s1",
        Mode::Start,
        &[],
        "claude",
        &w.exe,
    )
    .expect("a file already removed is not an error");
    assert!(!copy.exists());
}

#[test]
fn an_unreadable_generated_file_is_an_error_and_never_overwritten() {
    let w = World::new();
    let (_src, home) = agent_with_nested_skill(&w);
    let agents = home.join("AGENTS.md");
    let before = std::fs::read(&agents).unwrap();
    std::fs::set_permissions(&agents, std::fs::Permissions::from_mode(0o000)).unwrap();
    let _restore = RestoreMode(agents.clone());
    match prepare(
        &w.place(),
        &clean_env(),
        "s1",
        Mode::Start,
        &[],
        "claude",
        &w.exe,
    ) {
        Err(LaunchError::Io { path, source }) => {
            assert_eq!(path, agents);
            assert_eq!(source.kind(), std::io::ErrorKind::PermissionDenied);
        }
        other => panic!("{other:?}"),
    }
    std::fs::set_permissions(&agents, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(std::fs::read(&agents).unwrap(), before);
    let mode = std::fs::metadata(&agents).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o644, "the same file, not a new one written over it");
}

#[test]
fn a_copy_that_cannot_be_removed_is_an_error() {
    let w = World::new();
    let (src, home) = agent_with_nested_skill(&w);
    let sub = home.join(".claude/skills/drain/refs/sub");
    std::fs::remove_file(src.join("refs/sub/notes.md")).unwrap();
    std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o555)).unwrap();
    let _restore = RestoreMode(sub.clone());
    match prepare(
        &w.place(),
        &clean_env(),
        "s1",
        Mode::Start,
        &[],
        "claude",
        &w.exe,
    ) {
        Err(LaunchError::Io { path, source }) => {
            assert_eq!(path, sub.join("notes.md"));
            assert_eq!(source.kind(), std::io::ErrorKind::PermissionDenied);
        }
        other => panic!("{other:?}"),
    }
    assert!(sub.join("notes.md").exists());
}

#[test]
fn restart_with_no_notice_starts_and_a_notice_it_cannot_remove_is_an_error() {
    let w = World::new();
    let (_src, home) = agent_with_nested_skill(&w);
    let notice = home.join(".launcher/notice.json");
    assert!(!notice.exists());
    prepare(
        &w.place(),
        &clean_env(),
        "s1",
        Mode::Restart,
        &[],
        "claude",
        &w.exe,
    )
    .expect("no notice to clear is not an error");

    std::fs::create_dir(&notice).unwrap();
    match prepare(
        &w.place(),
        &clean_env(),
        "s1",
        Mode::Restart,
        &[],
        "claude",
        &w.exe,
    ) {
        Err(LaunchError::Io { path, .. }) => assert_eq!(path, notice),
        other => panic!("{other:?}"),
    }
    assert!(notice.is_dir());
}

#[test]
fn a_git_failure_other_than_not_a_repo_is_an_error_never_outside() {
    let w = World::new();
    std::fs::write(w.base().join(".git"), "garbage\n").unwrap();
    match new_agent(
        &w.place(),
        &clean_env(),
        w.spec("g1", "builder", &[]),
        &w.exe,
    ) {
        Err(LaunchError::GitFailed { code, stderr, .. }) => {
            assert_eq!(code, Some(128));
            assert!(stderr.contains("invalid gitfile format"), "{stderr}");
        }
        other => panic!("{other:?}"),
    }
    assert!(!w.home("g1").exists());
}

#[test]
fn a_worktree_path_that_cannot_be_inspected_is_an_error_not_missing() {
    let w = World::new();
    new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .unwrap();
    let file = w.base().join("file");
    touch(&file);
    let through = file.join("wt");
    match worktree_add(&w.place(), "b1", &through) {
        Err(LaunchError::Io { path, source }) => {
            assert_eq!(path, through);
            assert_eq!(source.kind(), std::io::ErrorKind::NotADirectory);
        }
        other => panic!("{other:?}"),
    }

    // A recorded worktree whose parent became a file is checked at start, not read as gone.
    let wt = w.worktree("a");
    worktree_add(&w.place(), "b1", &wt).unwrap();
    let parent = wt.parent().unwrap().to_owned();
    std::fs::remove_dir_all(&parent).unwrap();
    touch(&parent);
    match prepare(
        &w.place(),
        &clean_env(),
        "b1",
        Mode::Start,
        &[],
        "claude",
        &w.exe,
    ) {
        Err(LaunchError::Io { path, source }) => {
            assert_eq!(path, wt);
            assert_eq!(source.kind(), std::io::ErrorKind::NotADirectory);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_recorded_worktree_gone_at_start_is_named_missing() {
    let w = World::new();
    new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .unwrap();
    let wt = w.worktree("a");
    worktree_add(&w.place(), "b1", &wt).unwrap();
    std::fs::remove_dir(&wt).unwrap();
    assert!(matches!(
        prepare(&w.place(), &clean_env(), "b1", Mode::Start, &[], "claude", &w.exe),
        Err(LaunchError::WorktreeMissing { path }) if path == wt
    ));
}

#[test]
fn a_worktree_that_cannot_be_searched_is_an_error_never_clean() {
    let w = World::new();
    new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .unwrap();
    let wt = w.worktree("a");
    std::fs::set_permissions(&wt, std::fs::Permissions::from_mode(0o600)).unwrap();
    let _restore = RestoreMode(wt.clone());
    match worktree_add(&w.place(), "b1", &wt) {
        Err(LaunchError::Io { path, source }) => {
            assert_eq!(path, wt.join(".claude/skills"));
            assert_eq!(source.kind(), std::io::ErrorKind::PermissionDenied);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_file_named_dot_claude_holds_nothing_above_the_home_or_in_a_worktree() {
    let w = World::new();
    touch(&w.base().join(".claude"));
    new_agent(
        &w.place(),
        &clean_env(),
        w.spec("b1", "builder", &[]),
        &w.exe,
    )
    .expect("a .claude file above the home holds no rules");
    let wt = w.worktree("a");
    touch(&wt.join(".claude"));
    worktree_add(&w.place(), "b1", &wt).expect("a .claude file in a worktree holds no skills");
    prepare(
        &w.place(),
        &clean_env(),
        "b1",
        Mode::Start,
        &[],
        "claude",
        &w.exe,
    )
    .expect("and both start");
}

#[test]
fn a_folder_at_the_temporary_name_fails_the_write_naming_why() {
    let w = World::new();
    let (_src, home) = agent_with_nested_skill(&w);
    let tmp = home.join(".launcher/state.json.tmp-launcher");
    std::fs::create_dir(&tmp).unwrap();
    match compacted(&w.place(), "s1", &b"{}"[..]) {
        Err(LaunchError::Io { path, source }) => {
            assert_eq!(path, tmp);
            // Removing a folder as a file is refused; "already exists" would hide why.
            assert_ne!(source.kind(), std::io::ErrorKind::AlreadyExists, "{source}");
        }
        other => panic!("{other:?}"),
    }
    assert!(tmp.is_dir());
}

/// Opens up a file's or folder's mode when the test ends, so the temporary folder can be removed.
struct RestoreMode(PathBuf);

impl Drop for RestoreMode {
    fn drop(&mut self) {
        std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn a_skill_folder_that_cannot_be_searched_is_an_error_not_a_folder_without_skill_md() {
    let w = World::new();
    let dir = w.base().join("skill-src").join("drain");
    touch(&dir.join("SKILL.md"));
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o600)).unwrap();
    let _restore = RestoreMode(dir.clone());
    match new_with_skill_dir(&w, &dir) {
        Err(LaunchError::Io { path, source }) => {
            assert_eq!(path, dir.join("SKILL.md"));
            assert_eq!(source.kind(), std::io::ErrorKind::PermissionDenied);
        }
        other => panic!("{other:?}"),
    }
    assert!(!w.home("s1").exists());
}
