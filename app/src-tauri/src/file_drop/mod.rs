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
//! agent working in that project can read it.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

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
    /// Files that exist now, in the order they were dragged.
    pub paths: Vec<String>,
    /// What to tell the person about items that could not be kept.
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

/// Waits for promised files, then moves every held file into `into`.
pub async fn settle(items: Vec<Item>, into: Option<&Path>, wait: Duration) -> Kept {
    let mut kept = Kept::default();
    let mut held = Vec::new();
    for item in items {
        match item {
            Item::InPlace(path) => kept.paths.push(path.display().to_string()),
            Item::Problem(problem) => kept.problems.push(problem),
            Item::Held(path) => held.push(path),
            Item::Promised { mut files, count } => {
                for _ in 0..count {
                    match tokio::time::timeout(wait, files.recv()).await {
                        Ok(Some(Ok(path))) => held.push(path),
                        Ok(Some(Err(problem))) => kept.problems.push(problem),
                        Ok(None) => {
                            kept.problems.push(
                                "The app the file was dragged from stopped before sending it."
                                    .to_owned(),
                            );
                            break;
                        }
                        Err(_) => {
                            kept.problems.push(format!(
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
    for path in held {
        let path = match into {
            None => path,
            Some(dir) => match move_into(&path, dir) {
                Ok(moved) => moved,
                Err(e) => {
                    kept.problems.push(format!(
                        "Hylla could not put {} in {}: {e}. It was kept at the path typed.",
                        display_name(&path),
                        dir.display()
                    ));
                    path
                }
            },
        };
        kept.paths.push(path.display().to_string());
    }
    kept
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
