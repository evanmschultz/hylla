//! A dropped file that macOS removes once the drag ends, kept where the person
//! dropped it.
//!
//! A screenshot's floating thumbnail names a file in a staging folder macOS
//! deletes when the drag ends, and Photos or Safari promise a file they write
//! only when asked during the drop. Tauri tells the page of a drop after the
//! drag has ended, so a terminal is typed a path nothing can read and Claude
//! Code silently ignores it. The platform half (`macos`) runs inside the drop:
//! it copies each such file into a holding folder, or has the promised one
//! written there. The page then takes what the drop kept ([`file_drop_kept`]),
//! and a terminal's copy is moved into its project's `.hylla/drops/`, where an
//! agent working in that project can read it, and which git is told to ignore.
//! A copy nothing moved (an explorer drop copies it on; a drop no pane took)
//! is removed by the next start once it is a day old ([`sweep_held`]).

use std::ffi::OsStr;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use serde::Serialize;
use tokio::sync::mpsc::UnboundedReceiver;

#[cfg(target_os = "macos")]
pub mod macos;

/// Folders whose files macOS removes when a drag ends: every user's temporary
/// and cache folders, where the screenshot thumbnail stages its file, and
/// `/tmp`. A file anywhere else is the person's own and is used where it is.
pub const REMOVED_BY_MACOS: &[&str] = &["/private/var/folders", "/private/tmp"];

/// How long a promised file may take to arrive. WHY this long: Photos may
/// download the original from iCloud before it writes it.
const PROMISE_WAIT: Duration = Duration::from_secs(60);

/// How long a copy may wait in the holding folder before a start removes it.
/// WHY a day: every page takes its drop within [`PROMISE_WAIT`], so anything
/// older was left by a drop nothing took or an explorer drop already copied
/// on, and a day leaves the person time to find a path the app typed.
pub const HELD_FOR: Duration = Duration::from_secs(24 * 60 * 60);

/// The holding folder every drop's copies are kept in until a page takes
/// them, managed so a new attachment can tell a copy Hylla made from a file
/// the person named.
pub struct Holding(pub PathBuf);

/// One dragged item, as the drop left it.
#[derive(Debug)]
pub enum Item {
    /// A file that stays: its own path is used.
    InPlace(PathBuf),
    /// A copy, in the holding folder, of a file macOS removes.
    Held(PathBuf),
    /// `count` files a source promised, arriving in the holding folder.
    Promised {
        files: UnboundedReceiver<Result<PathBuf, String>>,
        count: usize,
    },
    /// Nothing usable; the reason is said to the person.
    Problem(String),
}

/// The items of the last drop on any window, until the page takes them.
static LAST: Mutex<Option<Vec<Item>>> = Mutex::new(None);

/// Records a drop's items, replacing any the page never took: each drop is
/// taken by the drop event that follows it, or by none.
pub fn caught(items: Vec<Item>) {
    *LAST.lock().unwrap_or_else(PoisonError::into_inner) = Some(items);
}

fn take() -> Option<Vec<Item>> {
    LAST.lock().unwrap_or_else(PoisonError::into_inner).take()
}

/// A new folder under `drops` for one drop's files, so two drops never share
/// a name. Made when the first file is kept in it.
pub fn holding_folder(drops: &Path) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let id = uuid::Uuid::new_v4().simple().to_string();
    drops.join(format!("{stamp}-{}", &id[..8]))
}

/// Keeps a dragged file, at the drop: a file under one of `removed` is copied
/// into `holding` now; any other file, and any folder, is used where it is.
pub fn keep_file(path: &Path, holding: &Path, removed: &[&str]) -> Item {
    let name = display_name(path);
    let Ok(meta) = std::fs::metadata(path) else {
        return Item::Problem(format!(
            "The dropped file was deleted before Hylla could save it: {name}."
        ));
    };
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if meta.is_dir() || !removed.iter().any(|root| real.starts_with(root)) {
        return Item::InPlace(path.to_path_buf());
    }
    match copy_into(path, holding) {
        Ok(to) => Item::Held(to),
        Err(why) => Item::Problem(format!(
            "Hylla could not save the dropped file {name}: {why}."
        )),
    }
}

/// Copies `from`'s bytes into `dir` under a free name. WHY opened and written
/// apart: the problem said to the person names which side failed, and a read
/// macOS refuses (EPERM on a file another app made) reads differently from a
/// full disk.
fn copy_into(from: &Path, dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("{} could not be made: {e}", dir.display()))?;
    let mut reader = std::fs::File::open(from).map_err(|e| format!("it could not be read: {e}"))?;
    let to = free_path(dir, from.file_name().unwrap_or(from.as_os_str()));
    let written = std::fs::File::create_new(&to)
        .and_then(|mut writer| std::io::copy(&mut reader, &mut writer));
    match written {
        Ok(_) => Ok(to),
        Err(e) => {
            // WHY ignored: a partial copy is removed when it can be; the
            // error said to the person is the write's.
            let _ = std::fs::remove_file(&to);
            Err(format!("{} could not be written: {e}", to.display()))
        }
    }
}

/// Where a terminal in `cwd` puts a dropped file: `.hylla/drops/` in the
/// nearest git root above `cwd`, else in `cwd`.
pub fn project_drops(cwd: &Path) -> PathBuf {
    let root = cwd
        .ancestors()
        .find(|dir| dir.join(".git").exists())
        .unwrap_or(cwd);
    root.join(".hylla").join("drops")
}

/// What one drop gives the page.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Kept {
    /// The path to use for each item that was kept, in the order the items
    /// were dragged; an item that could not be kept has none, and a promise
    /// of several files gives each in the order its source sent them.
    pub paths: Vec<String>,
    /// What to tell the person about items that could not be kept, and about
    /// a kept copy that is not where it was meant to go.
    pub problems: Vec<String>,
}

/// What the last drop kept, its held files moved into the project of a
/// terminal in `cwd` when one is given. `None` when no drop was caught here
/// (not macOS) or the drop held no file or promise (text, or an app that
/// names files only the old way): the page then uses the paths Tauri gave it.
#[tauri::command]
pub async fn file_drop_kept(cwd: Option<String>) -> Result<Option<Kept>, String> {
    #[cfg(target_os = "macos")]
    macos::status()?;
    let Some(items) = take().filter(|items| !items.is_empty()) else {
        return Ok(None);
    };
    let into = cwd
        .map(PathBuf::from)
        .filter(|cwd| cwd.is_dir())
        .map(|cwd| project_drops(&cwd));
    Ok(Some(settle(items, into.as_deref(), PROMISE_WAIT).await))
}

/// Waits for promised files, then moves every held file into `into`, telling
/// git to ignore `into` when it is inside a repository.
pub async fn settle(items: Vec<Item>, into: Option<&Path>, wait: Duration) -> Kept {
    let mut problems = Vec::new();
    // Each kept item in drag order, and whether it is a held copy to move.
    let mut got: Vec<(PathBuf, bool)> = Vec::new();
    for item in items {
        match item {
            Item::InPlace(path) => got.push((path, false)),
            Item::Held(path) => got.push((path, true)),
            Item::Problem(problem) => problems.push(problem),
            Item::Promised { mut files, count } => {
                for _ in 0..count {
                    match tokio::time::timeout(wait, files.recv()).await {
                        Ok(Some(Ok(path))) => got.push((path, true)),
                        Ok(Some(Err(problem))) => problems.push(problem),
                        Ok(None) => {
                            problems.push(
                                "The app the file was dragged from stopped before sending it."
                                    .to_owned(),
                            );
                            break;
                        }
                        Err(_) => {
                            problems.push(format!(
                                "The app the file was dragged from did not send it within {} seconds.",
                                wait.as_secs()
                            ));
                            break;
                        }
                    }
                }
            }
        }
    }
    let into = into.filter(|_| got.iter().any(|(_, held)| *held));
    if let Some(dir) = into {
        if let Err(e) = keep_out_of_git(dir) {
            problems.push(format!(
                "Hylla could not tell git to ignore {}: {e}. The dropped file may show as a change.",
                dir.display()
            ));
        }
    }
    let mut paths = Vec::with_capacity(got.len());
    for (path, held) in got {
        let path = match into.filter(|_| held) {
            None => path,
            Some(dir) => match move_into(&path, dir) {
                Ok(moved) => moved,
                Err(e) => {
                    problems.push(format!(
                        "Hylla could not put {} in {}: {e}. It was kept at the path typed.",
                        display_name(&path),
                        dir.display()
                    ));
                    path
                }
            },
        };
        paths.push(path.display().to_string());
    }
    Kept { paths, problems }
}

/// Adds `dir`, relative to the git repository it is in, to that repository's
/// own `info/exclude`. WHY there and never `.gitignore`: the person's tracked
/// ignore file is theirs, and a drop must not leave a change to commit.
/// Nothing is done outside a repository or when the line is already there.
fn keep_out_of_git(dir: &Path) -> Result<(), String> {
    let Some(root) = dir.ancestors().find(|d| d.join(".git").exists()) else {
        return Ok(());
    };
    let Ok(within) = dir.strip_prefix(root) else {
        return Ok(());
    };
    let line = format!("{}/", within.display());
    let exclude = git_common_dir(root)?.join("info").join("exclude");
    let text = match std::fs::read_to_string(&exclude) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{} could not be read: {e}", exclude.display())),
    };
    let anchored = format!("/{line}");
    if text
        .lines()
        .any(|l| l.trim() == line || l.trim() == anchored)
    {
        return Ok(());
    }
    if let Some(info) = exclude.parent() {
        std::fs::create_dir_all(info)
            .map_err(|e| format!("{} could not be made: {e}", info.display()))?;
    }
    let sep = if text.is_empty() || text.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&exclude)
        .and_then(|mut f| write!(f, "{sep}# Files dropped into Hylla's terminal.\n{line}\n"))
        .map_err(|e| format!("{} could not be written: {e}", exclude.display()))?;
    log::info!("file drop: {} now ignores {line}", exclude.display());
    Ok(())
}

/// The folder git reads `info/exclude` from for the work tree at `root`: its
/// `.git` folder, or for a linked worktree (whose `.git` is a file naming its
/// own folder) the main repository's, which every worktree shares.
fn git_common_dir(root: &Path) -> Result<PathBuf, String> {
    let dot_git = root.join(".git");
    if dot_git.is_dir() {
        return Ok(dot_git);
    }
    let read = |path: &Path| {
        std::fs::read_to_string(path)
            .map_err(|e| format!("{} could not be read: {e}", path.display()))
    };
    let text = read(&dot_git)?;
    let named = text
        .lines()
        .find_map(|l| l.strip_prefix("gitdir:"))
        .map(str::trim)
        .ok_or_else(|| format!("{} names no git folder", dot_git.display()))?;
    let own = root.join(named);
    let common = own.join("commondir");
    if !common.exists() {
        return Ok(own);
    }
    Ok(own.join(read(&common)?.trim()))
}

/// Removes what the holding folder `drops` has held for `older_than` or
/// longer, logging each removal and each failure. Returns what it removed.
pub fn sweep_held(drops: &Path, older_than: Duration) -> Vec<PathBuf> {
    let entries = match std::fs::read_dir(drops) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(e) => {
            log::warn!("file drop: {} could not be read: {e}", drops.display());
            return Vec::new();
        }
    };
    let now = SystemTime::now();
    let mut removed = Vec::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                log::warn!("file drop: {} could not be read: {e}", drops.display());
                continue;
            }
        };
        let path = entry.path();
        // WHY not following links: a link here removes the link, never its target.
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) => {
                log::warn!("file drop: {} could not be read: {e}", path.display());
                continue;
            }
        };
        // A time in the future counts as new: kept until it is old.
        let age = meta
            .modified()
            .ok()
            .and_then(|t| now.duration_since(t).ok());
        match age {
            Some(age) if age >= older_than => {}
            Some(_) => continue,
            None => {
                log::warn!("file drop: {} has no readable age; kept", path.display());
                continue;
            }
        }
        let gone = if meta.is_dir() {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
        match gone {
            Ok(()) => {
                log::info!("file drop: removed the held copy {}", path.display());
                removed.push(path);
            }
            Err(e) => log::warn!(
                "file drop: the held copy {} could not be removed: {e}",
                path.display()
            ),
        }
    }
    removed
}

/// Moves `from` into `dir` under a free name; across volumes, by copying.
fn move_into(from: &Path, dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("{} could not be made: {e}", dir.display()))?;
    let to = free_path(dir, from.file_name().unwrap_or(from.as_os_str()));
    let to = match std::fs::rename(from, &to) {
        Ok(()) => to,
        Err(_) => {
            let to = copy_into(from, dir)?;
            if let Err(e) = std::fs::remove_file(from) {
                log::warn!("file drop: the held copy {} stays: {e}", from.display());
            }
            to
        }
    };
    // WHY ignored: it succeeds only once the drop's holding folder is empty,
    // and a folder still holding another of its files must stay.
    if let Some(folder) = from.parent() {
        let _ = std::fs::remove_dir(folder);
    }
    Ok(to)
}

/// `name` in `dir`, or `name` with " 2", " 3"… before its extension when taken.
fn free_path(dir: &Path, name: &OsStr) -> PathBuf {
    let base = Path::new(name);
    let stem = base.file_stem().unwrap_or(name).to_string_lossy();
    let ext = base.extension().map(OsStr::to_string_lossy);
    (1u32..)
        .map(|n| match (n, &ext) {
            (1, _) => dir.join(name),
            (_, Some(ext)) => dir.join(format!("{stem} {n}.{ext}")),
            (_, None) => dir.join(format!("{stem} {n}")),
        })
        .find(|p| !p.exists())
        .expect("an unbounded range always has a free name")
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        _dir: tempfile::TempDir,
        root: PathBuf,
        /// Stands for the folder the screenshot thumbnail stages in.
        staging: PathBuf,
        holding: PathBuf,
    }

    /// The fixture's folders, the staging folder named as macOS names it
    /// included, are gone once a test that used them has ended.
    #[test]
    fn a_fixture_leaves_nothing_behind() {
        for test in [
            "a_staged_screenshot_removed_after_the_drop_is_still_readable_at_the_typed_path",
            "a_persons_own_file_keeps_its_path",
            "a_folder_is_never_copied",
            "a_file_gone_before_the_drop_is_said",
            "promised_files_are_waited_for_and_never_overwrite",
            "a_promise_never_kept_is_said",
            "a_copy_that_fails_is_said_and_the_doomed_path_is_never_typed",
            "the_kept_paths_keep_drag_order_and_every_problem_is_said",
        ] {
            let left = hylla_test_support::tmp_leak::left_in_tmp(
                &format!("file_drop::tests::{test}"),
                false,
            );
            assert_eq!(left, Vec::<String>::new(), "{test}: a fixture outlived it");
        }
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = std::fs::canonicalize(dir.path()).expect("real tempdir");
        let staging = root.join("TemporaryItems/NSIRD_screencaptureui_Z9ThME");
        std::fs::create_dir_all(&staging).expect("staging");
        let holding = holding_folder(&root.join("data/drops"));
        Fixture {
            _dir: dir,
            root,
            staging,
            holding,
        }
    }

    impl Fixture {
        fn removed(&self) -> String {
            self.root.join("TemporaryItems").display().to_string()
        }

        fn keep(&self, path: &Path) -> Item {
            keep_file(path, &self.holding, &[&self.removed()])
        }
    }

    fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        std::fs::create_dir_all(dir).expect("dir");
        let path = dir.join(name);
        std::fs::write(&path, bytes).expect("write");
        path
    }

    /// The developer's drag: a screenshot thumbnail's staged file is removed
    /// the moment the drop ends. The path typed into the terminal must still
    /// read the picture, from the project's `.hylla/drops/`.
    #[tokio::test]
    async fn a_staged_screenshot_removed_after_the_drop_is_still_readable_at_the_typed_path() {
        let f = fixture();
        let shot = write(
            &f.staging,
            "Screenshot 2026-10-05 at 19.21.34.png",
            b"\x89PNGshot",
        );
        let item = f.keep(&shot);
        // The drag ends: macOS removes its staging folder.
        std::fs::remove_dir_all(&f.staging).expect("staging removed");
        let project = f.root.join("project");
        std::fs::create_dir_all(project.join(".git")).expect("git root");
        let cwd = project.join("src/deep");
        std::fs::create_dir_all(&cwd).expect("cwd");
        let kept = settle(vec![item], Some(&project_drops(&cwd)), PROMISE_WAIT).await;
        assert_eq!(kept.problems, Vec::<String>::new());
        let typed = Path::new(&kept.paths[0]);
        assert_eq!(
            typed,
            project.join(".hylla/drops/Screenshot 2026-10-05 at 19.21.34.png")
        );
        assert_eq!(std::fs::read(typed).expect("readable"), b"\x89PNGshot");
        assert!(
            !f.holding.exists(),
            "the held copy was moved, not left behind"
        );
    }

    /// A file from Finder stays, so its own path is typed and nothing is copied.
    #[tokio::test]
    async fn a_persons_own_file_keeps_its_path() {
        let f = fixture();
        let own = write(&f.root.join("Documents"), "notes.md", b"# notes");
        let kept = settle(vec![f.keep(&own)], Some(&f.root.join("p")), PROMISE_WAIT).await;
        assert_eq!(kept.paths, vec![own.display().to_string()]);
        assert!(!f.holding.exists());
        assert!(
            !f.root.join("p").exists(),
            "nothing was moved for an own file"
        );
    }

    /// A folder under a removed root is used in place: a drop never copies a tree.
    #[test]
    fn a_folder_is_never_copied() {
        let f = fixture();
        assert!(matches!(f.keep(&f.staging), Item::InPlace(p) if p == f.staging));
    }

    /// A staged file already gone at the drop is said, by name.
    #[test]
    fn a_file_gone_before_the_drop_is_said() {
        let f = fixture();
        let Item::Problem(problem) = f.keep(&f.staging.join("Screenshot.png")) else {
            panic!("expected a problem");
        };
        assert!(problem.contains("Screenshot.png"), "{problem}");
    }

    /// With no git root above it, a terminal's own folder is the project.
    #[test]
    fn a_folder_outside_git_is_its_own_project() {
        let f = fixture();
        let cwd = f.root.join("loose");
        std::fs::create_dir_all(&cwd).expect("cwd");
        assert_eq!(project_drops(&cwd), cwd.join(".hylla/drops"));
    }

    /// A promised file arrives in the holding folder after the drop, then goes
    /// where a held copy goes; two of one name never overwrite each other.
    #[tokio::test]
    async fn promised_files_are_waited_for_and_never_overwrite() {
        let f = fixture();
        let into = f.root.join("project/.hylla/drops");
        write(&into, "IMG_0001.HEIC", b"earlier");
        let (tx, files) = tokio::sync::mpsc::unbounded_channel();
        let sent = write(&f.holding, "IMG_0001.HEIC", b"photo");
        tx.send(Ok(sent)).expect("send");
        let kept = settle(
            vec![Item::Promised { files, count: 1 }],
            Some(&into),
            PROMISE_WAIT,
        )
        .await;
        assert_eq!(
            kept.paths,
            vec![into.join("IMG_0001 2.HEIC").display().to_string()]
        );
        assert_eq!(
            std::fs::read(into.join("IMG_0001.HEIC")).expect("kept"),
            b"earlier"
        );
    }

    /// A promise its source never keeps is said, never waited on forever.
    #[tokio::test]
    async fn a_promise_never_kept_is_said() {
        let (_tx, files) = tokio::sync::mpsc::unbounded_channel();
        let kept = settle(
            vec![Item::Promised { files, count: 1 }],
            None,
            Duration::from_millis(20),
        )
        .await;
        assert!(kept.paths.is_empty());
        assert!(kept.problems[0].contains("did not send it"), "{kept:?}");
        let (tx, files) = tokio::sync::mpsc::unbounded_channel::<Result<PathBuf, String>>();
        drop(tx);
        let kept = settle(vec![Item::Promised { files, count: 1 }], None, PROMISE_WAIT).await;
        assert!(kept.problems[0].contains("stopped"), "{kept:?}");
    }

    /// A staged file the app cannot copy (here, its holding folder cannot be
    /// made) is said to the person by name and typed nowhere: its own path is
    /// gone once the drag ends, so typing it would hand an agent nothing.
    #[tokio::test]
    async fn a_copy_that_fails_is_said_and_the_doomed_path_is_never_typed() {
        let f = fixture();
        let shot = write(&f.staging, "Screenshot.png", b"\x89PNG");
        // A file where the holding folder's parent should be: no folder can be made.
        let blocked = write(&f.root, "data-is-a-file", b"");
        let item = keep_file(&shot, &blocked.join("drops/1-ab"), &[&f.removed()]);
        let Item::Problem(problem) = &item else {
            panic!("a failed copy must be a problem, got {item:?}");
        };
        assert!(problem.contains("Screenshot.png"), "{problem}");
        let kept = settle(vec![item], Some(&f.root.join("p")), PROMISE_WAIT).await;
        assert_eq!(kept.paths, Vec::<String>::new(), "{kept:?}");
        assert_eq!(kept.problems.len(), 1, "{kept:?}");
        assert!(kept.problems[0].contains("Screenshot.png"), "{kept:?}");
    }

    /// Every item that could not be kept reaches the person, beside the paths
    /// of those that were, and the paths keep the order they were dragged in.
    #[tokio::test]
    async fn the_kept_paths_keep_drag_order_and_every_problem_is_said() {
        let f = fixture();
        let first = write(&f.staging, "first.png", b"1");
        let own = write(&f.root.join("Documents"), "own.md", b"2");
        let last = write(&f.staging, "last.png", b"3");
        let items = vec![
            f.keep(&first),
            f.keep(&own),
            Item::Problem("The dropped file was deleted: gone.png.".to_owned()),
            f.keep(&last),
        ];
        let into = f.root.join("project/.hylla/drops");
        let kept = settle(items, Some(&into), PROMISE_WAIT).await;
        assert_eq!(
            kept.paths,
            vec![
                into.join("first.png").display().to_string(),
                own.display().to_string(),
                into.join("last.png").display().to_string(),
            ]
        );
        assert_eq!(
            kept.problems,
            vec!["The dropped file was deleted: gone.png."]
        );
    }

    /// A real git, isolated from the developer's own config.
    fn git(dir: &Path, args: &[&str]) -> std::process::Output {
        let out = std::process::Command::new("git")
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .output()
            .expect("git runs");
        out
    }

    fn git_ok(dir: &Path, args: &[&str]) {
        let out = git(dir, args);
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// A screenshot dropped on a terminal in a repository never shows in its
    /// `git status`, and the person's own ignore rules are left as they were.
    #[tokio::test]
    async fn a_drop_in_a_repository_is_ignored_by_git_without_touching_gitignore() {
        let f = fixture();
        let project = f.root.join("project");
        std::fs::create_dir_all(project.join("src")).expect("project");
        git_ok(&project, &["init", "-q"]);
        write(&project, ".gitignore", b"target/\n");
        let exclude = project.join(".git/info/exclude");
        std::fs::write(&exclude, "*.log").expect("their own exclude, no newline");
        for name in ["a.png", "b.png"] {
            let shot = write(&f.staging, name, b"\x89PNG");
            let into = project_drops(&project.join("src"));
            let kept = settle(vec![f.keep(&shot)], Some(&into), PROMISE_WAIT).await;
            assert_eq!(kept.problems, Vec::<String>::new());
        }
        let status = git(
            &project,
            &["status", "--porcelain", "--untracked-files=all"],
        );
        assert_eq!(
            String::from_utf8_lossy(&status.stdout),
            "?? .gitignore\n",
            "only the person's own file is a change"
        );
        assert_eq!(
            std::fs::read_to_string(project.join(".gitignore")).expect("theirs"),
            "target/\n"
        );
        let text = std::fs::read_to_string(&exclude).expect("exclude");
        assert!(text.starts_with("*.log\n"), "their line is kept: {text:?}");
        assert_eq!(
            text.lines().filter(|l| *l == ".hylla/drops/").count(),
            1,
            "added once: {text:?}"
        );
    }

    /// In a linked worktree, whose `.git` is a file, the line goes where git
    /// reads it for every worktree: the main repository's `info/exclude`.
    #[tokio::test]
    async fn a_drop_in_a_linked_worktree_is_ignored_by_git() {
        let f = fixture();
        let main = f.root.join("main");
        std::fs::create_dir_all(&main).expect("main");
        git_ok(&main, &["init", "-q"]);
        git_ok(
            &main,
            &["commit", "-q", "--no-verify", "--allow-empty", "-m", "x"],
        );
        git_ok(&main, &["worktree", "add", "-q", "../lane"]);
        let lane = f.root.join("lane");
        assert!(
            lane.join(".git").is_file(),
            "a linked worktree's .git is a file"
        );
        let shot = write(&f.staging, "a.png", b"\x89PNG");
        let kept = settle(
            vec![f.keep(&shot)],
            Some(&project_drops(&lane)),
            PROMISE_WAIT,
        )
        .await;
        assert_eq!(kept.problems, Vec::<String>::new());
        assert!(lane.join(".hylla/drops/a.png").exists(), "{kept:?}");
        let status = git(&lane, &["status", "--porcelain", "--untracked-files=all"]);
        assert_eq!(String::from_utf8_lossy(&status.stdout), "");
    }

    /// A start removes what a drop left in the holding folder a day or more
    /// ago, and keeps what a recent drop holds.
    #[test]
    fn a_start_sweeps_held_copies_a_day_old_and_keeps_newer_ones() {
        let f = fixture();
        let drops = f.root.join("data/drops");
        let old = write(&drops.join("1-old"), "s.png", b"old");
        let fresh = write(&drops.join("2-new"), "s.png", b"new");
        let stray = write(&drops, "stray.png", b"old");
        let two_days_ago = SystemTime::now() - 2 * HELD_FOR;
        for path in [old.parent().expect("folder"), stray.as_path()] {
            std::fs::File::open(path)
                .and_then(|f| f.set_modified(two_days_ago))
                .expect("aged");
        }
        let mut removed = sweep_held(&drops, HELD_FOR);
        removed.sort();
        assert_eq!(removed, vec![drops.join("1-old"), stray.clone()]);
        assert!(!old.exists() && !stray.exists());
        assert_eq!(std::fs::read(&fresh).expect("kept"), b"new");
        assert_eq!(
            sweep_held(&f.root.join("never-made"), HELD_FOR),
            Vec::<PathBuf>::new()
        );
    }

    /// This system's roots hold the folder the screenshot thumbnail stages in.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_macos_roots_hold_the_screenshot_staging_folder() {
        let dir = std::env::temp_dir().join(format!(
            "TemporaryItems/NSIRD_screencaptureui_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let shot = write(&dir, "Screenshot.png", b"x");
        let drops = tempfile::tempdir().expect("tempdir");
        let holding = holding_folder(drops.path());
        let item = keep_file(&shot, &holding, REMOVED_BY_MACOS);
        std::fs::remove_dir_all(&dir).expect("cleanup");
        assert!(
            matches!(&item, Item::Held(p) if p.starts_with(&holding)),
            "{item:?}"
        );
    }
}
