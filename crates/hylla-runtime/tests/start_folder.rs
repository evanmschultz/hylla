//! An agent's start folder, prepared in temporary folders the tests make.
//!
//! Each test makes its own temporary folder and puts every source, base and given folder inside
//! it, so dropping it at the end leaves nothing behind. No test starts a process.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use hylla_runtime::start_folder::{
    EntrySource, FolderRule, PreparedStartFolder, StartEntry, StartFolderError,
    prepare_start_folder,
};

fn entry(source: EntrySource, place: &str) -> StartEntry {
    StartEntry {
        source,
        place: PathBuf::from(place),
    }
}

fn text(content: &str) -> EntrySource {
    EntrySource::Text(content.as_bytes().to_vec())
}

/// Writes `content` at `path`, making its parent folders first.
fn write(path: &Path, content: &[u8]) {
    let parent = path.parent().expect("a test path has a parent");
    fs::create_dir_all(parent).expect("the parents are made");
    fs::write(path, content).expect("the file is written");
}

fn read(path: &Path) -> Vec<u8> {
    fs::read(path).expect("the file reads")
}

/// A folder named `name` inside `parent`, made empty.
fn folder(parent: &Path, name: &str) -> PathBuf {
    let path = parent.join(name);
    fs::create_dir(&path).expect("the folder is made");
    path
}

/// Whether `path` is a real file, not a link to one.
fn is_real_file(path: &Path) -> bool {
    let meta = fs::symlink_metadata(path).expect("the path exists");
    meta.file_type().is_file()
}

fn count(folder: &Path) -> usize {
    fs::read_dir(folder).expect("the folder reads").count()
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;

    let meta = fs::metadata(path).expect("the path reads");
    meta.permissions().mode() & 0o7777
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;

    let permissions = fs::Permissions::from_mode(mode);
    fs::set_permissions(path, permissions).expect("mode set");
}

/// Makes a start folder under `base` with no working folder.
fn make(base: &Path, entries: &[StartEntry]) -> Result<PreparedStartFolder, StartFolderError> {
    prepare_start_folder(FolderRule::MakeTemporary, base, entries, None)
}

/// Every path under `root`, relative, with `/` between parts. A folder's path ends with `/`.
fn listing(root: &Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    walk(root, "", &mut out);
    out
}

fn walk(folder: &Path, prefix: &str, out: &mut BTreeSet<String>) {
    for child in fs::read_dir(folder).expect("the folder reads") {
        let child = child.expect("the folder entry reads");
        let name = format!("{prefix}{}", child.file_name().to_string_lossy());
        // The entry's own type: a link is listed as a file name, never followed.
        if child.file_type().expect("the entry type reads").is_dir() {
            let inner = format!("{name}/");
            walk(&child.path(), &inner, out);
            out.insert(inner);
        } else {
            out.insert(name);
        }
    }
}

fn names(paths: &[&str]) -> BTreeSet<String> {
    paths.iter().map(|path| (*path).to_owned()).collect()
}

#[test]
fn the_folder_holds_exactly_the_chosen_entries() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let sources = folder(tmp.path(), "sources");
    write(&sources.join("settings.json"), b"{}");
    write(&sources.join("unchosen.txt"), b"left out");
    write(&sources.join("skills/review/SKILL.md"), b"review");
    let base = folder(tmp.path(), "base");

    let prepared = make(
        &base,
        &[
            entry(
                EntrySource::File(sources.join("settings.json")),
                ".claude/settings.json",
            ),
            entry(text("rules"), "AGENTS.md"),
            entry(
                EntrySource::Folder(sources.join("skills")),
                ".claude/skills",
            ),
        ],
    )
    .expect("the start folder is prepared");

    assert_eq!(prepared.path.parent(), Some(base.as_path()));
    assert_eq!(
        listing(&prepared.path),
        names(&[
            ".claude/",
            ".claude/settings.json",
            ".claude/skills/",
            ".claude/skills/review/",
            ".claude/skills/review/SKILL.md",
            "AGENTS.md",
        ])
    );
}

#[test]
fn each_copied_file_has_the_same_bytes_as_its_source() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let sources = folder(tmp.path(), "sources");
    // Bytes that are not UTF-8, so a copy that goes through text fails here.
    let raw = [0_u8, 159, 146, 150, 255, 10, 13, 0];
    write(&sources.join("raw.bin"), &raw);
    write(&sources.join("CLAUDE.md"), b"# rules\n");
    let base = folder(tmp.path(), "base");

    let prepared = make(
        &base,
        &[
            entry(EntrySource::File(sources.join("raw.bin")), "raw.bin"),
            entry(EntrySource::File(sources.join("CLAUDE.md")), "CLAUDE.md"),
        ],
    )
    .expect("the start folder is prepared");

    assert_eq!(read(&prepared.path.join("raw.bin")), raw);
    assert_eq!(read(&prepared.path.join("CLAUDE.md")), b"# rules\n");
}

#[cfg(unix)]
#[test]
fn no_link_is_written_even_from_a_link_source() {
    use std::os::unix::fs::symlink;

    let tmp = tempfile::tempdir().expect("a temporary folder");
    let sources = folder(tmp.path(), "sources");
    let real = sources.join("real.json");
    write(&real, b"{\"real\":true}");
    symlink(&real, sources.join("link.json")).expect("the link is made");
    let linked = folder(&sources, "linked");
    symlink(&real, linked.join("inner.json")).expect("the link is made");
    let base = folder(tmp.path(), "base");

    // The links' target is chosen too, so both links may be followed.
    let prepared = make(
        &base,
        &[
            entry(EntrySource::File(real.clone()), "real.json"),
            entry(EntrySource::File(sources.join("link.json")), "link.json"),
            entry(EntrySource::Folder(linked), "linked"),
        ],
    )
    .expect("the start folder is prepared");

    for place in ["link.json", "linked/inner.json"] {
        let path = prepared.path.join(place);
        assert!(is_real_file(&path), "{place} is a real file");
        assert_eq!(read(&path), b"{\"real\":true}");
    }
}

#[cfg(unix)]
#[test]
fn a_link_inside_a_folder_source_to_a_file_in_the_same_source_is_copied_as_a_real_file() {
    use std::os::unix::fs::symlink;

    let tmp = tempfile::tempdir().expect("a temporary folder");
    let skills = folder(tmp.path(), "skills");
    write(&skills.join("review/SKILL.md"), b"review");
    symlink(skills.join("review/SKILL.md"), skills.join("alias.md")).expect("the link is made");
    let base = folder(tmp.path(), "base");

    let prepared = make(&base, &[entry(EntrySource::Folder(skills), "skills")])
        .expect("the start folder is prepared");

    let copy = prepared.path.join("skills/alias.md");
    assert!(is_real_file(&copy));
    assert_eq!(read(&copy), b"review");
}

#[cfg(unix)]
#[test]
fn a_link_to_a_file_in_another_chosen_source_is_copied_as_a_real_file() {
    use std::os::unix::fs::symlink;

    let tmp = tempfile::tempdir().expect("a temporary folder");
    let settings = tmp.path().join("settings.json");
    write(&settings, b"{}");
    let skills = folder(tmp.path(), "skills");
    symlink(&settings, skills.join("settings.json")).expect("the link is made");
    let base = folder(tmp.path(), "base");

    let prepared = make(
        &base,
        &[
            entry(EntrySource::Folder(skills), "skills"),
            entry(EntrySource::File(settings), "settings.json"),
        ],
    )
    .expect("the start folder is prepared");

    let copy = prepared.path.join("skills/settings.json");
    assert!(is_real_file(&copy));
    assert_eq!(read(&copy), b"{}");
}

#[cfg(unix)]
#[test]
fn a_link_inside_a_folder_source_to_a_folder_inside_it_is_copied_as_real_folders_and_files() {
    use std::os::unix::fs::symlink;

    let tmp = tempfile::tempdir().expect("a temporary folder");
    let skills = folder(tmp.path(), "skills");
    write(&skills.join("shared/notes.md"), b"notes");
    write(&skills.join("review/SKILL.md"), b"review");
    // A sibling folder, not one that holds the link, so no loop is made.
    symlink(skills.join("shared"), skills.join("review/shared")).expect("the link is made");
    let base = folder(tmp.path(), "base");

    let prepared = make(&base, &[entry(EntrySource::Folder(skills), "skills")])
        .expect("the start folder is prepared");

    let copy = prepared.path.join("skills/review/shared");
    let meta = fs::symlink_metadata(&copy).expect("the copy exists");
    assert!(
        meta.file_type().is_dir(),
        "the linked folder is a real folder"
    );
    assert!(is_real_file(&copy.join("notes.md")));
    assert_eq!(read(&copy.join("notes.md")), b"notes");
}

#[cfg(unix)]
#[test]
fn a_link_out_of_every_chosen_source_is_refused_and_names_both_paths() {
    use std::os::unix::fs::symlink;

    let tmp = tempfile::tempdir().expect("a temporary folder");
    let secret = tmp.path().join("secret.txt");
    write(&secret, b"not chosen");
    let skills = folder(tmp.path(), "skills");
    let link = skills.join("leak.txt");
    symlink(&secret, &link).expect("the link is made");
    let target = fs::canonicalize(&secret).expect("the target resolves");
    let base = folder(tmp.path(), "base");

    let err = make(&base, &[entry(EntrySource::Folder(skills), "skills")])
        .expect_err("a link out is refused");

    assert!(
        matches!(&err, StartFolderError::LinkOutside { link: found, target: to }
            if *found == link && *to == target),
        "{err:?}"
    );
    let message = err.to_string();
    assert!(message.contains(&link.display().to_string()), "{message}");
    assert!(message.contains(&target.display().to_string()), "{message}");
    assert_eq!(count(&base), 0);
}

#[cfg(unix)]
#[test]
fn a_link_out_in_the_second_entry_leaves_no_made_folder() {
    use std::os::unix::fs::symlink;

    let tmp = tempfile::tempdir().expect("a temporary folder");
    let secret = tmp.path().join("secret.txt");
    write(&secret, b"not chosen");
    let skills = folder(tmp.path(), "skills");
    symlink(&secret, skills.join("leak.txt")).expect("the link is made");
    let base = folder(tmp.path(), "base");

    let err = make(
        &base,
        &[
            entry(text("rules"), "AGENTS.md"),
            entry(EntrySource::Folder(skills), "skills"),
        ],
    )
    .expect_err("a link out is refused");

    assert!(
        matches!(&err, StartFolderError::LinkOutside { .. }),
        "{err:?}"
    );
    assert_eq!(count(&base), 0);
}

#[cfg(unix)]
#[test]
fn a_link_out_into_a_given_folder_call_adds_nothing_to_it() {
    use std::os::unix::fs::symlink;

    let tmp = tempfile::tempdir().expect("a temporary folder");
    let secret = tmp.path().join("secret.txt");
    write(&secret, b"not chosen");
    let skills = folder(tmp.path(), "skills");
    symlink(&secret, skills.join("leak.txt")).expect("the link is made");
    let given = folder(tmp.path(), "given");
    write(&given.join("notes.txt"), b"kept");
    let before = listing(&given);
    // A given folder no one may write to: a write before the refusal would fail with another
    // error, so only a refusal in planning gives `LinkOutside`.
    set_mode(&given, 0o555);

    let result = prepare_start_folder(
        FolderRule::UseGiven(given.clone()),
        tmp.path(),
        &[
            entry(text("rules"), "AGENTS.md"),
            entry(EntrySource::Folder(skills), "skills"),
        ],
        None,
    );
    set_mode(&given, 0o755);
    let err = result.expect_err("a link out is refused");

    assert!(
        matches!(&err, StartFolderError::LinkOutside { .. }),
        "{err:?}"
    );
    assert_eq!(listing(&given), before);
}

#[cfg(unix)]
#[test]
fn a_file_source_that_is_a_link_to_something_not_chosen_is_refused() {
    use std::os::unix::fs::symlink;

    let tmp = tempfile::tempdir().expect("a temporary folder");
    let secret = tmp.path().join("secret.json");
    write(&secret, b"{}");
    let link = tmp.path().join("settings.json");
    symlink(&secret, &link).expect("the link is made");
    let target = fs::canonicalize(&secret).expect("the target resolves");
    let base = folder(tmp.path(), "base");

    let err = make(
        &base,
        &[entry(EntrySource::File(link.clone()), "settings.json")],
    )
    .expect_err("a link source to something not chosen is refused");

    assert!(
        matches!(&err, StartFolderError::LinkOutside { link: found, target: to }
            if *found == link && *to == target),
        "{err:?}"
    );
    assert_eq!(count(&base), 0);
}

#[cfg(unix)]
#[test]
fn a_folder_source_that_is_a_link_is_judged_however_its_end_is_spelled() {
    use std::os::unix::fs::symlink;

    let tmp = tempfile::tempdir().expect("a temporary folder");
    let outside = folder(tmp.path(), "outside");
    write(&outside.join("secret.txt"), b"not chosen");
    let target = fs::canonicalize(&outside).expect("the target resolves");
    let link = tmp.path().join("skills");
    symlink(&outside, &link).expect("the link is made");
    // A second source with a link into the same place: it must not be allowed by the first.
    let other = folder(tmp.path(), "other");
    symlink(outside.join("secret.txt"), other.join("leak.txt")).expect("the link is made");
    let base = folder(tmp.path(), "base");

    // A trailing `/` or `/.` makes the system follow the link, so the spelling must not hide it.
    for spelled in [link.join(""), link.join(".")] {
        let err = make(
            &base,
            &[
                entry(EntrySource::Folder(spelled.clone()), "skills"),
                entry(EntrySource::Folder(other.clone()), "other"),
            ],
        )
        .expect_err("a link source to something not chosen is refused");

        assert!(
            matches!(&err, StartFolderError::LinkOutside { link: found, target: to }
                if *found == link && *to == target),
            "{}: {err:?}",
            spelled.display()
        );
    }
    assert_eq!(count(&base), 0);
}

#[cfg(unix)]
#[test]
fn a_source_under_a_linked_parent_folder_is_not_refused() {
    use std::os::unix::fs::symlink;

    let tmp = tempfile::tempdir().expect("a temporary folder");
    let real = folder(tmp.path(), "real");
    let alias = tmp.path().join("alias");
    symlink(&real, &alias).expect("the link is made");
    // Every source is given through the linked parent, as the system temp folder is on a Mac.
    write(&alias.join("settings.json"), b"{}");
    write(&alias.join("skills/review/SKILL.md"), b"review");
    symlink(
        alias.join("skills/review/SKILL.md"),
        alias.join("skills/alias.md"),
    )
    .expect("the link is made");
    let base = folder(&real, "base");
    let base = alias.join(base.file_name().expect("the base has a name"));

    let prepared = make(
        &base,
        &[
            entry(
                EntrySource::File(alias.join("settings.json")),
                "settings.json",
            ),
            entry(EntrySource::Folder(alias.join("skills")), "skills"),
        ],
    )
    .expect("the start folder is prepared");

    assert!(is_real_file(&prepared.path.join("settings.json")));
    let copy = prepared.path.join("skills/alias.md");
    assert!(is_real_file(&copy));
    assert_eq!(read(&copy), b"review");
}

#[test]
fn a_folder_source_is_copied_whole() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let sources = folder(tmp.path(), "sources");
    let skills = sources.join("skills");
    write(&skills.join("review/SKILL.md"), b"review");
    write(&skills.join("review/notes/checklist.md"), b"check");
    write(&skills.join("build/SKILL.md"), b"build");
    fs::create_dir(skills.join("empty")).expect("the empty folder is made");
    let base = folder(tmp.path(), "base");

    let prepared = make(
        &base,
        &[entry(EntrySource::Folder(skills.clone()), "skills")],
    )
    .expect("the start folder is prepared");

    let copy = prepared.path.join("skills");
    assert_eq!(listing(&copy), listing(&skills));
    assert!(listing(&copy).contains("empty/"));
    assert_eq!(read(&copy.join("review/notes/checklist.md")), b"check");
}

#[test]
fn a_text_source_is_written_as_a_file() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let base = folder(tmp.path(), "base");

    let prepared = make(&base, &[entry(text("# Agent rules\n"), "AGENTS.md")])
        .expect("the start folder is prepared");

    let path = prepared.path.join("AGENTS.md");
    assert!(is_real_file(&path));
    assert_eq!(read(&path), b"# Agent rules\n");
}

#[cfg(unix)]
#[test]
fn a_made_folder_is_private_and_marked_as_made_by_hylla() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let sources = folder(tmp.path(), "sources");
    let tool = sources.join("tool.sh");
    write(&tool, b"#!/bin/sh\n");
    set_mode(&tool, 0o6750);
    // A file system or user may not allow these bits; the drop of them is then not proven.
    if mode(&tool) & 0o6000 != 0o6000 {
        eprintln!("set-user/set-group bits: not proven here");
    }
    let base = folder(tmp.path(), "base");

    let prepared = make(&base, &[entry(EntrySource::File(tool), "tool.sh")])
        .expect("the start folder is prepared");

    assert!(prepared.made_by_hylla);
    assert_eq!(mode(&prepared.path), 0o700);
    assert_eq!(mode(&prepared.path.join("tool.sh")), 0o750);
}

#[test]
fn two_calls_make_two_different_folders() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let base = folder(tmp.path(), "base");
    let entries = [entry(text("rules"), "AGENTS.md")];

    let first = make(&base, &entries).expect("the first folder is prepared");
    let second = make(&base, &entries).expect("the second folder is prepared");

    assert_ne!(first.path, second.path);
    for prepared in [&first, &second] {
        assert!(prepared.made_by_hylla);
        assert_eq!(prepared.path.parent(), Some(base.as_path()));
        assert!(is_real_file(&prepared.path.join("AGENTS.md")));
    }
    assert_eq!(count(&base), 2);
}

#[test]
fn a_place_that_exists_in_a_given_folder_is_refused_and_left_untouched() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let given = folder(tmp.path(), "given");
    let taken = given.join("AGENTS.md");
    write(&taken, b"mine");
    let before = listing(&given);

    let err = prepare_start_folder(
        FolderRule::UseGiven(given.clone()),
        tmp.path(),
        &[
            entry(text("new"), "new.txt"),
            entry(text("theirs"), "AGENTS.md"),
        ],
        None,
    )
    .expect_err("an existing place is refused");

    assert!(
        matches!(&err, StartFolderError::PlaceTaken { path } if *path == taken),
        "{err:?}"
    );
    assert_eq!(listing(&given), before);
    assert_eq!(read(&taken), b"mine");
}

#[test]
fn a_missing_source_is_refused_and_leaves_nothing_behind() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let base = folder(tmp.path(), "base");
    let missing = tmp.path().join("no-such-file.json");

    let err = make(
        &base,
        &[
            entry(text("rules"), "AGENTS.md"),
            entry(EntrySource::File(missing.clone()), "settings.json"),
        ],
    )
    .expect_err("a missing source is refused");

    assert!(
        matches!(&err, StartFolderError::SourceMissing { path } if *path == missing),
        "{err:?}"
    );
    assert_eq!(count(&base), 0);
}

#[cfg(unix)]
#[test]
fn a_failure_on_the_second_entry_removes_the_made_folder() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let sources = folder(tmp.path(), "sources");
    // The source exists, so every check passes; it cannot be opened, so its copy fails after
    // the first entry is written.
    let locked = sources.join("locked.json");
    write(&locked, b"{}");
    set_mode(&locked, 0o000);
    // A user who may still open the file, such as root, cannot make the copy fail this way.
    if fs::File::open(&locked).is_ok() {
        eprintln!("a failure on the second entry: not proven here");
        return;
    }
    let base = folder(tmp.path(), "base");

    let err = make(
        &base,
        &[
            entry(text("rules"), "AGENTS.md"),
            entry(EntrySource::File(locked.clone()), "settings.json"),
        ],
    )
    .expect_err("an unreadable source fails the copy");

    assert!(
        matches!(&err, StartFolderError::SourceUnreadable { path, .. } if *path == locked),
        "{err:?}"
    );
    assert_eq!(count(&base), 0);
}

#[test]
fn a_place_with_parent_steps_or_an_absolute_place_is_refused() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let base = folder(tmp.path(), "base");
    let absolute = tmp.path().join("out.txt");
    let absolute = absolute.to_str().expect("the temporary path is UTF-8");

    for bad in ["../out.txt", "a/../../out.txt", absolute, "", "."] {
        let expected = PathBuf::from(bad);
        let err = make(&base, &[entry(text("rules"), bad)]).expect_err("the place is refused");

        assert!(
            matches!(&err, StartFolderError::PlaceOutside { place } if *place == expected),
            "{bad}: {err:?}"
        );
    }
    assert_eq!(count(&base), 0);
    assert!(!tmp.path().join("out.txt").exists());
}

#[test]
fn two_entries_with_one_place_are_refused() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let base = folder(tmp.path(), "base");

    for (first, second) in [("AGENTS.md", "./AGENTS.md"), ("skills", "skills/SKILL.md")] {
        let entries = [entry(text("one"), first), entry(text("two"), second)];
        let err = make(&base, &entries).expect_err("a doubled place is refused");

        assert!(
            matches!(&err, StartFolderError::PlacesOverlap { .. }),
            "{first} and {second}: {err:?}"
        );
    }
    assert_eq!(count(&base), 0);
}

#[test]
fn a_base_inside_a_repo_is_refused() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    folder(tmp.path(), ".git");
    let base = folder(tmp.path(), "inner");
    let repo = fs::canonicalize(tmp.path()).expect("the temporary folder resolves");

    let err = make(&base, &[entry(text("rules"), "AGENTS.md")])
        .expect_err("a base inside a repo is refused");

    assert!(
        matches!(&err, StartFolderError::BaseInRepo { repo: found, .. } if *found == repo),
        "{err:?}"
    );
    assert_eq!(count(&base), 0);
}

#[test]
fn a_given_folder_is_used_as_it_is() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    // A given folder may sit inside a repo: the user chose it.
    folder(tmp.path(), ".git");
    let given = folder(tmp.path(), "given");
    write(&given.join("notes.txt"), b"kept");

    let prepared = prepare_start_folder(
        FolderRule::UseGiven(given.clone()),
        tmp.path(),
        &[entry(text("rules"), "AGENTS.md")],
        None,
    )
    .expect("the given folder is prepared");

    assert_eq!(prepared.path, given);
    assert!(!prepared.made_by_hylla);
    assert_eq!(listing(&given), names(&["AGENTS.md", "notes.txt"]));
    assert_eq!(read(&given.join("notes.txt")), b"kept");
}

#[test]
fn a_missing_given_folder_is_refused() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let missing = tmp.path().join("no-such-folder");

    let err = prepare_start_folder(
        FolderRule::UseGiven(missing.clone()),
        tmp.path(),
        &[entry(text("rules"), "AGENTS.md")],
        None,
    )
    .expect_err("a missing given folder is refused");

    assert!(
        matches!(&err, StartFolderError::GivenFolderMissing { path } if *path == missing),
        "{err:?}"
    );
    assert!(!missing.exists());
}

#[test]
fn the_working_folder_is_passed_through_unchanged_and_must_exist() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let base = folder(tmp.path(), "base");
    let work = folder(tmp.path(), "work");
    let entries = [entry(text("rules"), "AGENTS.md")];

    let prepared = prepare_start_folder(
        FolderRule::MakeTemporary,
        &base,
        &entries,
        Some(work.clone()),
    )
    .expect("the start folder is prepared");
    assert_eq!(prepared.working_folder, Some(work.clone()));
    assert_eq!(count(&work), 0);

    let missing = tmp.path().join("no-such-work");
    let err = prepare_start_folder(
        FolderRule::MakeTemporary,
        &base,
        &entries,
        Some(missing.clone()),
    )
    .expect_err("a missing working folder is refused");
    assert!(
        matches!(&err, StartFolderError::WorkingFolderMissing { path } if *path == missing),
        "{err:?}"
    );
    assert_eq!(count(&base), 1);
}
