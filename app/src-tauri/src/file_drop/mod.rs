//! A drop on the window, turned into files that outlive the drag.
//!
//! What a drag offers is only good while it is being dropped. A screenshot's
//! floating thumbnail names a file in a staging folder that macOS deletes the
//! moment the drag ends; an app like Photos or Safari promises a file it writes
//! only when asked during the drop; a picture can come as bytes with no file at
//! all. The drop event the page sees arrives after the drag has ended, so by
//! then each of these is gone. This module decides, per dragged item, what to
//! keep and keeps it while the drop is still being performed, in the drops
//! folder under the data root, and hands the page paths that still exist.
//!
//! The decision ([`plan`]) and the keeping ([`keep`]) are plain Rust over facts
//! read from the drag, so every kind of item is tested without a drag. Reading
//! those facts from a real drag is the platform's half (`macos`).

use std::path::{Path, PathBuf};

use serde::Serialize;

#[cfg(target_os = "macos")]
pub mod macos;

/// The event a drop's kept files reach the page by, sent to the window the
/// drop landed on.
pub const EVENT: &str = "hylla://file-drop";

/// Whether this app catches drops itself: `true` when every drop reaches the
/// page as [`EVENT`], `false` where the platform's own drop event is used, and
/// the reason when catching was meant to start and did not.
#[tauri::command]
pub fn file_drop_capture() -> Result<bool, String> {
    #[cfg(target_os = "macos")]
    {
        macos::status()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Ok(false)
    }
}

/// What kind of picture bytes an item carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PictureKind {
    Png,
    Tiff,
}

/// What one dragged item offers, read from the drag at the moment of the drop.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemFacts {
    /// The path its file URL names, if it carries one.
    pub file: Option<PathBuf>,
    /// The item promises a file its source writes only when asked.
    pub promise: bool,
    /// The item carries picture bytes.
    pub picture: Option<PictureKind>,
}

/// Whether this build can ask a drag's source for a promised file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Promises {
    Receivable,
    NotReceivable,
}

/// Folders whose files may be deleted once a drag ends: the system's per-user
/// temporary and cache folders and `/tmp`. A file there is copied at the drop;
/// a file anywhere else is the person's own and is used where it is.
#[derive(Debug, Clone, Default)]
pub struct TemporaryRoots(Vec<PathBuf>);

impl TemporaryRoots {
    /// `roots` as they resolve on disk, so `/var` and `/private/var` match. A
    /// root that does not exist is kept as given: nothing under it can exist
    /// either.
    pub fn new(roots: impl IntoIterator<Item = PathBuf>) -> Self {
        Self(
            roots
                .into_iter()
                .map(|r| std::fs::canonicalize(&r).unwrap_or(r))
                .collect(),
        )
    }

    /// This system's. On macOS `/private/var/folders` holds every user's
    /// temporary and cache folders, where the screenshot thumbnail stages its
    /// file, so no per-user lookup is needed.
    pub fn system() -> Self {
        if cfg!(target_os = "macos") {
            Self::new([
                PathBuf::from("/private/var/folders"),
                PathBuf::from("/private/tmp"),
            ])
        } else {
            Self::new([PathBuf::from("/tmp")])
        }
    }

    /// `path` lies in a folder whose files may vanish when the drag ends.
    pub fn holds(&self, path: &Path) -> bool {
        let real = resolved(path);
        self.0.iter().any(|root| real.starts_with(root))
    }
}

/// `path` with its nearest existing folder resolved on disk, so a link such as
/// `/var` resolves even when the file itself is already gone.
fn resolved(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut at = path;
    loop {
        if let Ok(real) = std::fs::canonicalize(at) {
            return rest.iter().rev().fold(real, |p, part| p.join(part));
        }
        match (at.parent(), at.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                at = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// What to do with one dragged item, decided at the drop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// A file of the person's own that will still be there: its path is used.
    UseInPlace(PathBuf),
    /// A file that may be deleted when the drag ends: copied now.
    CopyNow(PathBuf),
    /// A promised file: asked for now, into the drops folder.
    ReceivePromise,
    /// Picture bytes with no usable file: written now as a PNG.
    WritePicture(PictureKind),
    /// Nothing in the item can be kept; the reason is said to the person.
    Unusable(Unusable),
}

/// Why an item could not be kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unusable {
    /// Its file was deleted before the drop could read it.
    Gone(PathBuf),
    /// It promises a file this build cannot yet ask for.
    PromiseNotReceivable,
    /// It carries no file, promise or picture.
    Nothing,
}

/// Decides what to keep of one item, in this order: a file that will last, a
/// file that may vanish, a promised file, picture bytes. The first that can be
/// kept wins, so an item is never kept twice.
pub fn plan(item: &ItemFacts, temporary: &TemporaryRoots, promises: Promises) -> Plan {
    if let Some(file) = &item.file {
        if file.exists() {
            // A folder is used where it is: a whole tree is not copied at a drop.
            return if file.is_dir() || !temporary.holds(file) {
                Plan::UseInPlace(file.clone())
            } else {
                Plan::CopyNow(file.clone())
            };
        }
    }
    if item.promise && promises == Promises::Receivable {
        return Plan::ReceivePromise;
    }
    if let Some(kind) = item.picture {
        return Plan::WritePicture(kind);
    }
    if item.promise {
        return Plan::Unusable(Unusable::PromiseNotReceivable);
    }
    match &item.file {
        Some(file) => Plan::Unusable(Unusable::Gone(file.clone())),
        None => Plan::Unusable(Unusable::Nothing),
    }
}

/// One item's outcome, for the page and for the log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Kept {
    /// The person's own file, used where it is.
    InPlace { path: String },
    /// A file that would have vanished, copied into the drops folder.
    Copied { path: String, from: String },
    /// A promised file, received into the drops folder.
    Received { path: String },
    /// Picture bytes, written into the drops folder as a PNG.
    Picture { path: String },
    /// Nothing kept; `problem` is said to the person, unless empty.
    NotKept { problem: String },
}

impl Kept {
    pub fn path(&self) -> Option<&str> {
        match self {
            Kept::InPlace { path }
            | Kept::Copied { path, .. }
            | Kept::Received { path }
            | Kept::Picture { path } => Some(path),
            Kept::NotKept { .. } => None,
        }
    }
}

/// What the page is told about one drop.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FileDrop {
    /// Where the drop landed, in the units the platform's own drop event uses.
    pub position: Position,
    /// The files to act on, in the order they were dragged.
    pub paths: Vec<String>,
    /// What to tell the person about items that could not be kept.
    pub problems: Vec<String>,
    /// Each item's outcome, in drag order.
    pub items: Vec<Kept>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Position {
    pub x: f64,
    pub y: f64,
}

impl FileDrop {
    pub fn new(position: Position, items: Vec<Kept>) -> Self {
        let paths = items
            .iter()
            .filter_map(|k| k.path().map(str::to_owned))
            .collect();
        let problems = items
            .iter()
            .filter_map(|k| match k {
                Kept::NotKept { problem } if !problem.is_empty() => Some(problem.clone()),
                _ => None,
            })
            .collect();
        Self {
            position,
            paths,
            problems,
            items,
        }
    }
}

/// The text a person reads for an item that could not be kept. Empty for an
/// item with nothing in it: a drop of only such items is said once by the page.
pub fn problem_text(why: &Unusable) -> String {
    match why {
        Unusable::Gone(path) => format!(
            "The dropped file was deleted before Hylla could save it: {}.",
            file_name(path)
        ),
        Unusable::PromiseNotReceivable => {
            "Hylla cannot receive files sent by this app yet. Save the file first, then drop it from Finder.".to_owned()
        }
        Unusable::Nothing => String::new(),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// One drop's own folder under the drops folder, made when the first thing is
/// kept in it, so two drops never share a name.
#[derive(Debug)]
pub struct DropFolder {
    dir: PathBuf,
}

impl DropFolder {
    /// A new folder under `drops`, named by the time of the drop then a random
    /// part, so a listing reads oldest first.
    pub fn new(drops: &Path) -> Self {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let id = uuid::Uuid::new_v4().simple().to_string();
        Self {
            dir: drops.join(format!("{stamp}-{}", &id[..8])),
        }
    }

    pub fn path(&self) -> &Path {
        &self.dir
    }

    /// A path in this folder named `name`, or `name` with " 2", " 3"… before
    /// its extension when that is taken.
    pub fn free_path(&self, name: &str) -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(&self.dir)?;
        let base = Path::new(name);
        let stem = base
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Dropped file".to_owned());
        let ext = base.extension().map(|e| e.to_string_lossy().into_owned());
        let mut n = 1u32;
        loop {
            let candidate = match (&ext, n) {
                (Some(e), 1) => format!("{stem}.{e}"),
                (None, 1) => stem.clone(),
                (Some(e), _) => format!("{stem} {n}.{e}"),
                (None, _) => format!("{stem} {n}"),
            };
            let path = self.dir.join(candidate);
            if !path.exists() {
                return Ok(path);
            }
            n += 1;
        }
    }
}

/// Keeps a file that may vanish: copies it into `folder` under its own name.
pub fn copy_now(from: &Path, folder: &DropFolder) -> Kept {
    let name = file_name(from);
    let to = match folder.free_path(&name) {
        Ok(to) => to,
        Err(e) => return not_kept_save(&name, &e),
    };
    match std::fs::copy(from, &to) {
        Ok(_) => Kept::Copied {
            path: to.display().to_string(),
            from: from.display().to_string(),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Kept::NotKept {
            problem: problem_text(&Unusable::Gone(from.to_path_buf())),
        },
        Err(e) => not_kept_save(&name, &e),
    }
}

/// Keeps picture bytes already encoded as PNG.
pub fn write_png(png: &[u8], folder: &DropFolder) -> Kept {
    let name = "Dropped picture.png";
    let to = match folder.free_path(name) {
        Ok(to) => to,
        Err(e) => return not_kept_save(name, &e),
    };
    match std::fs::write(&to, png) {
        Ok(()) => Kept::Picture {
            path: to.display().to_string(),
        },
        Err(e) => not_kept_save(name, &e),
    }
}

fn not_kept_save(name: &str, e: &std::io::Error) -> Kept {
    Kept::NotKept {
        problem: format!("Hylla could not save the dropped file {name}: {e}."),
    }
}

/// The outcome of a plan that needs no platform call: a file used in place, a
/// file copied, or an item that cannot be kept. `None` for a promise or a
/// picture, which the platform must read from the drag.
pub fn keep(plan: &Plan, folder: &DropFolder) -> Option<Kept> {
    match plan {
        Plan::UseInPlace(path) => Some(Kept::InPlace {
            path: path.display().to_string(),
        }),
        Plan::CopyNow(path) => Some(copy_now(path, folder)),
        Plan::Unusable(why) => Some(Kept::NotKept {
            problem: problem_text(why),
        }),
        Plan::ReceivePromise | Plan::WritePicture(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        _dir: tempfile::TempDir,
        /// Stands for the person's own folders.
        own: PathBuf,
        /// Stands for the system's staging folder, declared temporary.
        staging: PathBuf,
        drops: PathBuf,
        temporary: TemporaryRoots,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().expect("tempdir");
        let own = dir.path().join("own");
        let staging = dir
            .path()
            .join("TemporaryItems/NSIRD_screencaptureui_Z9ThME");
        let drops = dir.path().join("data/drops");
        std::fs::create_dir_all(&own).expect("own");
        std::fs::create_dir_all(&staging).expect("staging");
        let temporary = TemporaryRoots::new([dir.path().join("TemporaryItems")]);
        Fixture {
            _dir: dir,
            own,
            staging,
            drops,
            temporary,
        }
    }

    fn file(at: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = at.join(name);
        std::fs::write(&path, bytes).expect("write");
        path
    }

    /// A drag from Finder: the file stays, so its own path is typed and nothing
    /// is copied.
    #[test]
    fn a_saved_file_is_used_where_it_is() {
        let f = fixture();
        let path = file(&f.own, "notes.md", b"# notes");
        let item = ItemFacts {
            file: Some(path.clone()),
            // Finder also puts the file's icon on the drag.
            picture: Some(PictureKind::Tiff),
            ..Default::default()
        };
        let plan = plan(&item, &f.temporary, Promises::Receivable);
        assert_eq!(plan, Plan::UseInPlace(path.clone()));
        let folder = DropFolder::new(&f.drops);
        assert_eq!(
            keep(&plan, &folder),
            Some(Kept::InPlace {
                path: path.display().to_string()
            })
        );
        assert!(!f.drops.exists(), "nothing was written for a saved file");
    }

    /// The developer's recording: a screenshot dragged from its floating
    /// thumbnail names a file in a staging folder that is deleted right after
    /// the drop. The copy made at the drop is what survives.
    #[test]
    fn screenshot_thumbnail_file_deleted_right_after_the_drop_survives_as_a_copy() {
        let f = fixture();
        let shot = file(
            &f.staging,
            "Screenshot 2026-10-05 at 09.12.44.png",
            b"\x89PNG\r\n\x1a\nshot",
        );
        let item = ItemFacts {
            file: Some(shot.clone()),
            picture: Some(PictureKind::Png),
            ..Default::default()
        };
        let plan = plan(&item, &f.temporary, Promises::NotReceivable);
        assert_eq!(plan, Plan::CopyNow(shot.clone()));
        let folder = DropFolder::new(&f.drops);
        let kept = keep(&plan, &folder).expect("kept without the platform");
        // The drag ends: macOS deletes its staging folder.
        std::fs::remove_dir_all(&f.staging).expect("staging deleted");
        let Kept::Copied { path, from } = &kept else {
            panic!("expected a copy, got {kept:?}");
        };
        assert_eq!(from, &shot.display().to_string());
        let path = Path::new(path);
        assert!(path.starts_with(&f.drops), "{}", path.display());
        assert_eq!(
            path.file_name().and_then(|n| n.to_str()),
            Some("Screenshot 2026-10-05 at 09.12.44.png")
        );
        assert_eq!(
            std::fs::read(path).expect("the copy outlives the drag"),
            b"\x89PNG\r\n\x1a\nshot"
        );
    }

    /// A staging file already gone at the drop, with the picture also on the
    /// drag: the picture is kept instead.
    #[test]
    fn a_vanished_file_falls_back_to_the_picture_it_carried() {
        let f = fixture();
        let item = ItemFacts {
            file: Some(f.staging.join("gone.png")),
            picture: Some(PictureKind::Png),
            ..Default::default()
        };
        assert_eq!(
            plan(&item, &f.temporary, Promises::Receivable),
            Plan::WritePicture(PictureKind::Png)
        );
    }

    /// A vanished file with nothing else is said, by name, never dropped silently.
    #[test]
    fn a_vanished_file_with_nothing_else_is_said() {
        let f = fixture();
        let gone = f.staging.join("Screenshot.png");
        let plan = plan(
            &ItemFacts {
                file: Some(gone.clone()),
                ..Default::default()
            },
            &f.temporary,
            Promises::Receivable,
        );
        assert_eq!(plan, Plan::Unusable(Unusable::Gone(gone)));
        let Some(Kept::NotKept { problem }) = keep(&plan, &DropFolder::new(&f.drops)) else {
            panic!("expected a problem");
        };
        assert!(problem.contains("Screenshot.png"), "{problem}");
    }

    /// Photos, Safari and Preview promise a file: received when this build can,
    /// and otherwise said, not dropped, unless the item also carries a picture.
    #[test]
    fn a_promised_file_is_received_or_said() {
        let f = fixture();
        let promised = ItemFacts {
            promise: true,
            ..Default::default()
        };
        assert_eq!(
            plan(&promised, &f.temporary, Promises::Receivable),
            Plan::ReceivePromise
        );
        assert_eq!(
            plan(&promised, &f.temporary, Promises::NotReceivable),
            Plan::Unusable(Unusable::PromiseNotReceivable)
        );
        let with_picture = ItemFacts {
            picture: Some(PictureKind::Tiff),
            ..promised
        };
        assert_eq!(
            plan(&with_picture, &f.temporary, Promises::NotReceivable),
            Plan::WritePicture(PictureKind::Tiff)
        );
        assert_eq!(
            plan(&with_picture, &f.temporary, Promises::Receivable),
            Plan::ReceivePromise,
            "a promise outranks the picture: it is the original file"
        );
        assert!(!problem_text(&Unusable::PromiseNotReceivable).is_empty());
    }

    /// A picture with no file at all is written as a PNG under the drops folder.
    #[test]
    fn picture_bytes_are_written_as_a_png() {
        let f = fixture();
        let item = ItemFacts {
            picture: Some(PictureKind::Png),
            ..Default::default()
        };
        assert_eq!(
            plan(&item, &f.temporary, Promises::Receivable),
            Plan::WritePicture(PictureKind::Png)
        );
        let folder = DropFolder::new(&f.drops);
        let first = write_png(b"one", &folder);
        let second = write_png(b"two", &folder);
        let (Some(a), Some(b)) = (first.path(), second.path()) else {
            panic!("expected two pictures, got {first:?} {second:?}");
        };
        assert_ne!(a, b, "two pictures in one drop never share a name");
        assert!(a.ends_with("Dropped picture.png"), "{a}");
        assert!(b.ends_with("Dropped picture 2.png"), "{b}");
        assert_eq!(std::fs::read(b).expect("written"), b"two");
    }

    /// An item with nothing in it carries no problem of its own: the page says
    /// once that the drop carried no file.
    #[test]
    fn an_empty_item_says_nothing_itself() {
        let f = fixture();
        let plan = plan(&ItemFacts::default(), &f.temporary, Promises::Receivable);
        assert_eq!(plan, Plan::Unusable(Unusable::Nothing));
        let drop = FileDrop::new(
            Position { x: 1.0, y: 2.0 },
            vec![keep(&plan, &DropFolder::new(&f.drops)).expect("kept")],
        );
        assert!(drop.paths.is_empty());
        assert!(drop.problems.is_empty());
    }

    /// A folder under a temporary root is used in place: a drop never copies a
    /// whole tree.
    #[test]
    fn a_folder_is_never_copied() {
        let f = fixture();
        let item = ItemFacts {
            file: Some(f.staging.clone()),
            ..Default::default()
        };
        assert_eq!(
            plan(&item, &f.temporary, Promises::Receivable),
            Plan::UseInPlace(f.staging.clone())
        );
    }

    /// The page gets the kept paths in drag order and every problem.
    #[test]
    fn a_mixed_drop_lists_paths_in_order_and_every_problem() {
        let drop = FileDrop::new(
            Position { x: 0.0, y: 0.0 },
            vec![
                Kept::InPlace { path: "/a".into() },
                Kept::NotKept {
                    problem: "gone".into(),
                },
                Kept::Copied {
                    path: "/b".into(),
                    from: "/t/b".into(),
                },
            ],
        );
        assert_eq!(drop.paths, vec!["/a", "/b"]);
        assert_eq!(drop.problems, vec!["gone"]);
    }

    /// `/var` is a link to `/private/var` on macOS; a path given either way is
    /// held by a root given either way.
    #[cfg(unix)]
    #[test]
    fn a_root_matches_through_a_symlink() {
        let dir = tempfile::tempdir().expect("tempdir");
        let real = dir.path().join("real");
        std::fs::create_dir_all(&real).expect("real");
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).expect("link");
        let shot = file(&real, "s.png", b"x");
        let roots = TemporaryRoots::new([link.clone()]);
        assert!(roots.holds(&shot));
        assert!(roots.holds(&link.join("s.png")));
        assert!(!roots.holds(dir.path()));
    }

    /// This system's roots hold the folder the screenshot thumbnail stages in.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_system_roots_hold_the_screenshot_staging_folder() {
        let roots = TemporaryRoots::system();
        let staged =
            std::env::temp_dir().join("TemporaryItems/NSIRD_screencaptureui_Z9ThME/Screenshot.png");
        assert!(roots.holds(&staged), "{}", staged.display());
        assert!(!roots.holds(Path::new("/Users/someone/Desktop/Screenshot.png")));
    }
}
