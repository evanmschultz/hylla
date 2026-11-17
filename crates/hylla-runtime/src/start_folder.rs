//! An agent's start folder: the folder an agent starts in, holding only the files chosen for it.
//!
//! [`prepare_start_folder`](crate::start_folder::prepare_start_folder) makes a new private folder
//! under a base folder, or uses a folder the user gave as it is. It then copies the chosen
//! entries in as real files. Every check runs before anything is written. A failure after a
//! write removes what the call wrote.
//!
//! A link in a source is followed only when its real target lies inside a source chosen for this
//! call; its content is then copied as a real file or folder. A link whose real target lies
//! outside refuses the whole call before anything is written, and the error names the link and
//! where it points. A link to nothing is a missing source.
//!
//! It never writes a link and never writes outside the folder. It removes nothing but what it
//! wrote in the same call. It reads no environment variable and no clock, and starts no process:
//! the caller passes every value.
//!
//! The returned value says whether Hylla made the folder. No marker file is written, and a
//! folder's name proves nothing: only a stored record may say that a folder can be removed.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};

use uuid::Uuid;

/// The start of a made folder's name. It is not a marker: nothing removes a folder by its name.
const MADE_PREFIX: &str = "hylla-agent-";

/// The mode bits a copied file keeps: all but the set-user and set-group bits.
#[cfg(unix)]
const KEPT_MODE_BITS: u32 = 0o1777;

/// Where the start folder comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderRule {
    /// Make a new folder, private to the user, under the base folder and outside every repo.
    MakeTemporary,
    /// Use this folder as it is. It must exist. It may be anywhere, inside a repo too.
    UseGiven(PathBuf),
}

/// What one entry puts in the start folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntrySource {
    /// A file, copied as a real file. If the path is a link, its real target must lie inside
    /// another chosen source that is not itself a link; its target's content is then copied.
    File(PathBuf),
    /// A folder, copied whole as real folders and files. If the path is a link, or holds one,
    /// each link's real target must lie inside a chosen source that is not itself a link; it is
    /// then followed.
    Folder(PathBuf),
    /// Bytes Hylla holds, such as a built `AGENTS.md`, written as a file.
    ///
    /// Text is written as a new file with the default mode, while a copied file keeps its
    /// source's mode. In a given folder that others can read, a written text is readable by them.
    Text(Vec<u8>),
}

/// One chosen entry: what it puts in the start folder, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartEntry {
    /// What the entry puts in the folder.
    pub source: EntrySource,
    /// Where it goes: a relative path that stays inside the start folder.
    pub place: PathBuf,
}

/// A prepared start folder, and what a later clean-up must know about it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "a folder Hylla made must be recorded, or nothing may remove it"]
pub struct PreparedStartFolder {
    /// The start folder.
    pub path: PathBuf,
    /// Whether Hylla made the folder in this call. Only such a folder may later be removed.
    pub made_by_hylla: bool,
    /// The working folder, exactly as it was given.
    pub working_folder: Option<PathBuf>,
}

/// Why a start folder was not prepared. Each refusal names the path it refused.
#[derive(Debug, thiserror::Error)]
pub enum StartFolderError {
    /// The working folder does not exist or is not a folder.
    #[error("working folder {} does not exist or is not a folder", .path.display())]
    WorkingFolderMissing {
        /// The working folder given.
        path: PathBuf,
    },
    /// A place is absolute, holds `..`, or names the start folder itself.
    #[error("place {} is not a relative path inside the start folder", .place.display())]
    PlaceOutside {
        /// The place as given.
        place: PathBuf,
    },
    /// Two entries have one place, or one entry's place lies inside another's.
    #[error("places {} and {} overlap", .first.display(), .second.display())]
    PlacesOverlap {
        /// The earlier entry's place.
        first: PathBuf,
        /// The later entry's place.
        second: PathBuf,
    },
    /// A source does not exist, or is a link to nothing.
    #[error("source {} does not exist", .path.display())]
    SourceMissing {
        /// The missing source.
        path: PathBuf,
    },
    /// A source exists but could not be read, such as a loop of links or a file the user may
    /// not read.
    #[error("source {} could not be read: {source}", .path.display())]
    SourceUnreadable {
        /// The source that could not be read.
        path: PathBuf,
        /// Why it could not be read.
        source: io::Error,
    },
    /// A source is not the kind its entry names.
    #[error("source {} is not a {expected}", .path.display())]
    SourceKind {
        /// The source.
        path: PathBuf,
        /// The kind the entry names.
        expected: &'static str,
    },
    /// A folder source holds a link back to a folder that holds it.
    #[error("folder {} links back to a folder that holds it", .path.display())]
    LinkLoop {
        /// The folder whose copy would never end.
        path: PathBuf,
    },
    /// A link points outside every source chosen for this start.
    #[error("link {} points to {}, outside every chosen source", .link.display(), .target.display())]
    LinkOutside {
        /// The link, as it was met.
        link: PathBuf,
        /// The link's real target.
        target: PathBuf,
    },
    /// A file source became a link, or a link pointing elsewhere, after it was checked.
    #[error("source {} changed into a link after it was checked", .path.display())]
    SourceChanged {
        /// The source file.
        path: PathBuf,
    },
    /// The base folder does not exist or is not a folder.
    #[error("base folder {} does not exist or is not a folder", .path.display())]
    BaseMissing {
        /// The base folder given.
        path: PathBuf,
    },
    /// The base folder lies inside a repo.
    #[error("base folder {} lies inside the repo at {}", .base.display(), .repo.display())]
    BaseInRepo {
        /// The base folder given.
        base: PathBuf,
        /// The folder that holds the `.git` entry.
        repo: PathBuf,
    },
    /// The given folder does not exist or is not a folder.
    #[error("given folder {} does not exist or is not a folder", .path.display())]
    GivenFolderMissing {
        /// The given folder.
        path: PathBuf,
    },
    /// The path for a new folder exists already.
    #[error("new folder {} exists already", .path.display())]
    FolderExists {
        /// The path that exists.
        path: PathBuf,
    },
    /// Something sits already at a place in a given folder, or a file sits where a folder must.
    #[error("{} exists already", .path.display())]
    PlaceTaken {
        /// The path that exists.
        path: PathBuf,
    },
    /// A place in a given folder runs through a link.
    #[error("{} is a link", .path.display())]
    LinkInPlace {
        /// The link.
        path: PathBuf,
    },
    /// A file system call failed.
    #[error("{}: {source}", .path.display())]
    Io {
        /// The path the call was for.
        path: PathBuf,
        /// The failure.
        source: io::Error,
    },
    /// The call failed, and what it wrote could not all be removed.
    #[error("{cause}; and {} could not be removed: {source}", path_list(.paths))]
    NotCleanedUp {
        /// Every path that is left, in the order the clean-up met them.
        paths: Vec<PathBuf>,
        /// Why the first of them could not be removed.
        source: io::Error,
        /// Why the call failed.
        cause: Box<StartFolderError>,
    },
}

/// Prepares an agent's start folder and copies the chosen entries into it as real files.
///
/// With [`FolderRule::MakeTemporary`] it makes a new folder under `base`, named `hylla-agent-`
/// and a new uuid, private to the user. `base` must be a folder outside every repo. A repo is
/// seen by a `.git` entry in `base` or a folder above it; a repo set by an environment value, or
/// a bare repo, is not seen. With [`FolderRule::UseGiven`] it uses that folder as it is and does
/// not read `base`.
///
/// `entries` are written in order. A working folder, when given, must exist. It is returned
/// unchanged, and nothing is written to it.
///
/// The chosen sources are the entries' files and folders. A link met in a source, or a source
/// that is a link, is followed only when its real target lies inside a chosen source that is
/// not itself a link. A link in a folder above a source's path is not judged.
///
/// Every check runs before anything is written. If a write then fails, the call removes what it
/// wrote: the whole folder if it made it, else only the files and folders it wrote. A file
/// source that became a link after the checks, other than the link they allowed, fails its
/// write.
///
/// # Errors
///
/// A [`StartFolderError`] that names what it refused: a missing working, given or base folder; a
/// place outside the folder; two places that overlap; a missing, unreadable or wrong source; a
/// link to nothing, which is a missing source; a link loop; a link whose real target lies
/// outside every chosen source; a file source that changed into a link after the checks; a base
/// inside a repo; a place in a given folder that is taken or runs through a link; a failed
/// write; or a clean-up that left something behind.
pub fn prepare_start_folder(
    rule: FolderRule,
    base: &Path,
    entries: &[StartEntry],
    working_folder: Option<PathBuf>,
) -> Result<PreparedStartFolder, StartFolderError> {
    check_working_folder(working_folder.as_deref())?;
    let places = entries
        .iter()
        .map(|entry| inside_place(&entry.place))
        .collect::<Result<Vec<_>, _>>()?;
    refuse_overlaps(&places)?;
    let steps = plan(entries, &places)?;
    let (root, made) = match rule {
        FolderRule::MakeTemporary => (new_folder_path(base)?, true),
        FolderRule::UseGiven(path) => {
            check_given_folder(&path, &places)?;
            (path, false)
        }
    };
    if made {
        make_private_folder(&root)?;
    }
    let mut written = Vec::new();
    if let Err(cause) = write_steps(&root, &steps, &mut written) {
        return Err(clean_up(&root, made, written, cause));
    }
    Ok(PreparedStartFolder {
        path: root,
        made_by_hylla: made,
        working_folder,
    })
}

/// One write, planned before anything is written. Each place is relative to the start folder.
enum Step<'a> {
    /// Make a folder.
    Folder(PathBuf),
    /// Copy a file's content into a new file.
    Copy {
        /// The source file. A link here was checked to lie inside a chosen source.
        from: PathBuf,
        /// The real target planning allowed, when `from` was a link. At write time `from` may be
        /// a link only to this same target.
        link_target: Option<PathBuf>,
        /// The new file's place.
        to: PathBuf,
    },
    /// Write bytes into a new file.
    Text {
        /// The new file's place.
        to: PathBuf,
        /// The file's content.
        bytes: &'a [u8],
    },
}

/// What a source is, after links are followed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Folder,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Folder => "folder",
        }
    }
}

/// What sits at a path, with a link seen as a link and not followed.
enum Found {
    Nothing,
    Folder,
    Link,
    Other,
}

/// One thing this call wrote, so that a failure can remove it.
enum Written {
    File(PathBuf),
    Folder(PathBuf),
}

fn check_working_folder(working: Option<&Path>) -> Result<(), StartFolderError> {
    match working {
        Some(path) if !is_folder(path) => Err(working_missing(path)),
        _ => Ok(()),
    }
}

/// `place` as plain names under the start folder; refused if absolute, if it holds `..`, or if
/// it names the folder itself.
///
/// The harness crate's run folder holds these same containment rules, privately.
fn inside_place(place: &Path) -> Result<PathBuf, StartFolderError> {
    let mut inside = PathBuf::new();
    for part in place.components() {
        match part {
            Component::Normal(name) => inside.push(name),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(outside(place));
            }
        }
    }
    if inside.as_os_str().is_empty() {
        return Err(outside(place));
    }
    Ok(inside)
}

/// Refuses two places that are the same, or one inside the other: the second write would fail
/// or land inside the first.
///
/// Places are compared with ASCII case folded, because a case-blind file system, such as the
/// Mac's default, holds `AGENTS.md` and `agents.md` as one place. Other case pairs are not seen
/// here; if one makes a write fail, the clean-up still runs.
fn refuse_overlaps(places: &[PathBuf]) -> Result<(), StartFolderError> {
    let folded: Vec<(&PathBuf, PathBuf)> = places
        .iter()
        .map(|place| (place, fold_case(place)))
        .collect();
    for (index, (first, first_folded)) in folded.iter().enumerate() {
        for (second, second_folded) in &folded[index + 1..] {
            if first_folded.starts_with(second_folded) || second_folded.starts_with(first_folded) {
                return Err(StartFolderError::PlacesOverlap {
                    first: first.to_path_buf(),
                    second: second.to_path_buf(),
                });
            }
        }
    }
    Ok(())
}

/// `place` with every ASCII letter in lower case.
fn fold_case(place: &Path) -> PathBuf {
    place
        .components()
        .map(|part| part.as_os_str().to_ascii_lowercase())
        .collect()
}

/// Reads every source and plans every write. Nothing is written here.
fn plan<'a>(
    entries: &'a [StartEntry],
    places: &[PathBuf],
) -> Result<Vec<Step<'a>>, StartFolderError> {
    let chosen = chosen_roots(entries);
    let mut steps = Vec::new();
    for (entry, place) in entries.iter().zip(places) {
        match &entry.source {
            EntrySource::File(from) => {
                expect_kind(from, Kind::File)?;
                let link_target = refuse_link_outside(from, &chosen)?;
                steps.push(Step::Copy {
                    from: from.clone(),
                    link_target,
                    to: place.clone(),
                });
            }
            EntrySource::Folder(from) => {
                expect_kind(from, Kind::Folder)?;
                refuse_link_outside(from, &chosen)?;
                plan_folder(from, place.clone(), &chosen, &mut Vec::new(), &mut steps)?;
            }
            EntrySource::Text(bytes) => steps.push(Step::Text {
                to: place.clone(),
                bytes: bytes.as_slice(),
            }),
        }
    }
    Ok(steps)
}

/// Plans the copy of a whole folder. `open` holds the real paths of the folders around this one,
/// so a link back to one of them is refused rather than followed for ever.
fn plan_folder(
    from: &Path,
    to: PathBuf,
    chosen: &[PathBuf],
    open: &mut Vec<PathBuf>,
    steps: &mut Vec<Step<'_>>,
) -> Result<(), StartFolderError> {
    let real = fs::canonicalize(from).map_err(unreadable_at(from))?;
    if open.contains(&real) {
        return Err(StartFolderError::LinkLoop {
            path: from.to_path_buf(),
        });
    }
    let mut names = Vec::new();
    for child in fs::read_dir(from).map_err(unreadable_at(from))? {
        names.push(child.map_err(unreadable_at(from))?.file_name());
    }
    // Sorted, so the order of writes and of refusals does not hang on the listing's order.
    names.sort();
    open.push(real);
    steps.push(Step::Folder(to.clone()));
    for name in names {
        let child = from.join(&name);
        let child_to = to.join(name);
        let kind = source_kind(&child)?;
        let link_target = refuse_link_outside(&child, chosen)?;
        match kind {
            Kind::File => steps.push(Step::Copy {
                from: child,
                link_target,
                to: child_to,
            }),
            Kind::Folder => plan_folder(&child, child_to, chosen, open, steps)?,
        }
    }
    open.pop();
    Ok(())
}

/// The real paths of the chosen file and folder sources that are not links themselves. A link
/// met in planning is followed only when its real target lies inside one of them.
///
/// A source that is itself a link is left out, so two links cannot make each other's targets
/// chosen. A source that cannot be read is left out here; its own check refuses it.
fn chosen_roots(entries: &[StartEntry]) -> Vec<PathBuf> {
    entries
        .iter()
        .filter_map(|entry| match &entry.source {
            EntrySource::File(path) | EntrySource::Folder(path) => Some(own_spelling(path)),
            EntrySource::Text(_) => None,
        })
        .filter(|path| fs::symlink_metadata(path).is_ok_and(|meta| !meta.file_type().is_symlink()))
        .filter_map(|path| fs::canonicalize(path).ok())
        .collect()
}

/// `path` without a trailing `/` or a `.` part. The system follows a link through a trailing
/// `/` or `/.`, so a link at the end of the path is seen only in this spelling.
fn own_spelling(path: &Path) -> PathBuf {
    path.components().collect()
}

/// Refuses `path` when it is a link whose real target lies outside every chosen source. Returns
/// the real target of a link it allows, and nothing for a path that is not a link.
///
/// Only the last part of `path` is judged, not the folders above it: a link in a parent folder,
/// such as the system temporary folder on a Mac, is part of how the chosen path was spelled. A
/// path that ends in `..` therefore names a folder above a part that is not judged. In a chain
/// of links only the real end is judged.
fn refuse_link_outside(
    path: &Path,
    chosen: &[PathBuf],
) -> Result<Option<PathBuf>, StartFolderError> {
    let path = &own_spelling(path);
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if is_not_found(&error) => return Err(source_missing(path)),
        Err(error) => return Err(unreadable_at(path)(error)),
    };
    if !meta.file_type().is_symlink() {
        return Ok(None);
    }
    let target = match fs::canonicalize(path) {
        Ok(target) => target,
        Err(error) if is_not_found(&error) => return Err(source_missing(path)),
        Err(error) => return Err(unreadable_at(path)(error)),
    };
    if chosen.iter().any(|root| target.starts_with(root)) {
        Ok(Some(target))
    } else {
        Err(StartFolderError::LinkOutside {
            link: path.clone(),
            target,
        })
    }
}

/// Refuses a file source that is a link now when planning did not allow that same link: one
/// made, or pointed elsewhere, after the check.
fn refuse_changed_link(from: &Path, allowed: Option<&Path>) -> Result<(), StartFolderError> {
    let meta = fs::symlink_metadata(from).map_err(unreadable_at(from))?;
    if !meta.file_type().is_symlink() {
        return Ok(());
    }
    let target = fs::canonicalize(from).map_err(unreadable_at(from))?;
    if allowed == Some(target.as_path()) {
        Ok(())
    } else {
        Err(StartFolderError::SourceChanged {
            path: from.to_path_buf(),
        })
    }
}

fn source_kind(path: &Path) -> Result<Kind, StartFolderError> {
    let meta = match fs::metadata(path) {
        Ok(meta) => meta,
        Err(error) if is_not_found(&error) => return Err(source_missing(path)),
        Err(error) => return Err(unreadable_at(path)(error)),
    };
    if meta.is_file() {
        Ok(Kind::File)
    } else if meta.is_dir() {
        Ok(Kind::Folder)
    } else {
        Err(wrong_kind(path, "file or folder"))
    }
}

fn expect_kind(path: &Path, wanted: Kind) -> Result<(), StartFolderError> {
    if source_kind(path)? == wanted {
        Ok(())
    } else {
        Err(wrong_kind(path, wanted.name()))
    }
}

/// The path for a new folder under `base`, once `base` is known to be a folder outside every
/// repo.
///
/// A repo is seen by a `.git` entry in `base` or in a folder above it. No `git` program is run,
/// so a repo set by an environment value, or a bare repo, is not seen.
fn new_folder_path(base: &Path) -> Result<PathBuf, StartFolderError> {
    let real = match fs::canonicalize(base) {
        Ok(real) if real.is_dir() => real,
        Ok(_) => return Err(base_missing(base)),
        Err(error) if is_not_found(&error) => return Err(base_missing(base)),
        Err(error) => return Err(io_at(base)(error)),
    };
    for folder in real.ancestors() {
        let marker = folder.join(".git");
        match fs::symlink_metadata(&marker) {
            Ok(_) => {
                return Err(StartFolderError::BaseInRepo {
                    base: base.to_path_buf(),
                    repo: folder.to_path_buf(),
                });
            }
            Err(error) if is_not_found(&error) => {}
            Err(error) => return Err(io_at(&marker)(error)),
        }
    }
    let path = base.join(format!("{MADE_PREFIX}{}", Uuid::new_v4()));
    match fs::symlink_metadata(&path) {
        Ok(_) => Err(StartFolderError::FolderExists { path }),
        Err(error) if is_not_found(&error) => Ok(path),
        Err(error) => Err(io_at(&path)(error)),
    }
}

/// Checks a given folder: it is a folder, and no place in it is taken or runs through a link.
fn check_given_folder(folder: &Path, places: &[PathBuf]) -> Result<(), StartFolderError> {
    if !is_folder(folder) {
        return Err(given_missing(folder));
    }
    for place in places {
        check_place_free(folder, place)?;
    }
    Ok(())
}

fn check_place_free(folder: &Path, place: &Path) -> Result<(), StartFolderError> {
    let mut at = folder.to_path_buf();
    if let Some(parent) = place.parent() {
        for part in parent.components() {
            at.push(part);
            match found_at(&at)? {
                Found::Nothing => return Ok(()),
                Found::Folder => {}
                Found::Link => return Err(StartFolderError::LinkInPlace { path: at }),
                Found::Other => return Err(StartFolderError::PlaceTaken { path: at }),
            }
        }
    }
    let leaf = folder.join(place);
    match found_at(&leaf)? {
        Found::Nothing => Ok(()),
        Found::Link => Err(StartFolderError::LinkInPlace { path: leaf }),
        Found::Folder | Found::Other => Err(StartFolderError::PlaceTaken { path: leaf }),
    }
}

fn found_at(path: &Path) -> Result<Found, StartFolderError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Ok(Found::Link),
        Ok(meta) if meta.is_dir() => Ok(Found::Folder),
        Ok(_) => Ok(Found::Other),
        Err(error) if is_not_found(&error) => Ok(Found::Nothing),
        Err(error) => Err(io_at(path)(error)),
    }
}

#[cfg(unix)]
fn private_folder_builder() -> fs::DirBuilder {
    use std::os::unix::fs::DirBuilderExt;

    let mut builder = fs::DirBuilder::new();
    builder.mode(0o700);
    builder
}

/// Folder modes are a Unix idea; elsewhere a new folder has the platform's default rights.
#[cfg(not(unix))]
fn private_folder_builder() -> fs::DirBuilder {
    fs::DirBuilder::new()
}

/// Makes the new start folder, private to the user. A path that exists is refused, not reused.
fn make_private_folder(path: &Path) -> Result<(), StartFolderError> {
    let made = private_folder_builder().create(path);
    match made {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Err(folder_exists(path)),
        other => other.map_err(io_at(path)),
    }
}

fn write_steps(
    root: &Path,
    steps: &[Step<'_>],
    written: &mut Vec<Written>,
) -> Result<(), StartFolderError> {
    for step in steps {
        match step {
            Step::Folder(place) => {
                let path = make_parents(root, place, written)?;
                make_folder(&path, written)?;
            }
            Step::Copy {
                from,
                link_target,
                to,
            } => {
                refuse_changed_link(from, link_target.as_deref())?;
                let path = make_parents(root, to, written)?;
                copy_file(from, &path, written)?;
            }
            Step::Text { to, bytes } => {
                let path = make_parents(root, to, written)?;
                let mut file = new_file(&path, written)?;
                file.write_all(bytes).map_err(io_at(&path))?;
            }
        }
    }
    Ok(())
}

/// Makes each missing folder above `place`, records it, and returns the place's full path. A
/// link or a file on the way is refused.
fn make_parents(
    root: &Path,
    place: &Path,
    written: &mut Vec<Written>,
) -> Result<PathBuf, StartFolderError> {
    let mut at = root.to_path_buf();
    if let Some(parent) = place.parent() {
        for part in parent.components() {
            at.push(part);
            match found_at(&at)? {
                Found::Folder => {}
                Found::Nothing => make_folder(&at, written)?,
                Found::Link => return Err(StartFolderError::LinkInPlace { path: at }),
                Found::Other => return Err(StartFolderError::PlaceTaken { path: at }),
            }
        }
    }
    Ok(root.join(place))
}

fn make_folder(path: &Path, written: &mut Vec<Written>) -> Result<(), StartFolderError> {
    fs::create_dir(path).map_err(io_at(path))?;
    written.push(Written::Folder(path.to_path_buf()));
    Ok(())
}

/// Creates a new file at `path`. A path that exists is refused, so no write goes through a link.
fn new_file(path: &Path, written: &mut Vec<Written>) -> Result<File, StartFolderError> {
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(io_at(path))?;
    written.push(Written::File(path.to_path_buf()));
    Ok(file)
}

fn copy_file(from: &Path, to: &Path, written: &mut Vec<Written>) -> Result<(), StartFolderError> {
    let mut source = File::open(from).map_err(unreadable_at(from))?;
    let mut copy = new_file(to, written)?;
    io::copy(&mut source, &mut copy).map_err(io_at(to))?;
    keep_mode(&source, &copy, to)
}

/// Gives the copy its source's mode, without the set-user and set-group bits.
#[cfg(unix)]
fn keep_mode(source: &File, copy: &File, path: &Path) -> Result<(), StartFolderError> {
    use std::os::unix::fs::PermissionsExt;

    let meta = source.metadata().map_err(io_at(path))?;
    let mode = meta.permissions().mode() & KEPT_MODE_BITS;
    let permissions = fs::Permissions::from_mode(mode);
    copy.set_permissions(permissions).map_err(io_at(path))
}

/// File modes are a Unix idea; elsewhere a copy has the platform's default rights.
#[cfg(not(unix))]
fn keep_mode(_source: &File, _copy: &File, _path: &Path) -> Result<(), StartFolderError> {
    Ok(())
}

/// Removes what a failed call wrote and returns the call's error. A made folder is removed whole.
/// In a given folder only what this call wrote is removed, the newest first.
fn clean_up(
    root: &Path,
    made: bool,
    written: Vec<Written>,
    cause: StartFolderError,
) -> StartFolderError {
    let removed = if made {
        fs::remove_dir_all(root).map_err(|error| (vec![root.to_path_buf()], error))
    } else {
        remove_written(written)
    };
    match removed {
        Ok(()) => cause,
        Err((paths, source)) => StartFolderError::NotCleanedUp {
            paths,
            source,
            cause: Box::new(cause),
        },
    }
}

/// Removes every written item, the newest first. A failed removal does not stop the rest: every
/// path left is returned, with the first failure's error.
fn remove_written(written: Vec<Written>) -> Result<(), (Vec<PathBuf>, io::Error)> {
    let mut left = Vec::new();
    let mut first_error = None;
    for item in written.into_iter().rev() {
        let (path, removed) = match item {
            Written::File(path) => {
                let removed = fs::remove_file(&path);
                (path, removed)
            }
            Written::Folder(path) => {
                let removed = fs::remove_dir(&path);
                (path, removed)
            }
        };
        if let Err(error) = removed {
            left.push(path);
            if first_error.is_none() {
                first_error = Some(error);
            }
        }
    }
    match first_error {
        Some(error) => Err((left, error)),
        None => Ok(()),
    }
}

/// The paths a clean-up left, for the error's message.
fn path_list(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

fn is_folder(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_dir())
}

fn is_not_found(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::NotFound
}

/// Turns an I/O failure into one that names `path`.
fn io_at(path: &Path) -> impl Fn(io::Error) -> StartFolderError + '_ {
    move |source| StartFolderError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// Turns a failure to read a source into one that names it.
fn unreadable_at(path: &Path) -> impl Fn(io::Error) -> StartFolderError + '_ {
    move |source| StartFolderError::SourceUnreadable {
        path: path.to_path_buf(),
        source,
    }
}

fn outside(place: &Path) -> StartFolderError {
    StartFolderError::PlaceOutside {
        place: place.to_path_buf(),
    }
}

fn source_missing(path: &Path) -> StartFolderError {
    StartFolderError::SourceMissing {
        path: path.to_path_buf(),
    }
}

fn wrong_kind(path: &Path, expected: &'static str) -> StartFolderError {
    StartFolderError::SourceKind {
        path: path.to_path_buf(),
        expected,
    }
}

fn working_missing(path: &Path) -> StartFolderError {
    StartFolderError::WorkingFolderMissing {
        path: path.to_path_buf(),
    }
}

fn given_missing(path: &Path) -> StartFolderError {
    StartFolderError::GivenFolderMissing {
        path: path.to_path_buf(),
    }
}

fn base_missing(path: &Path) -> StartFolderError {
    StartFolderError::BaseMissing {
        path: path.to_path_buf(),
    }
}

fn folder_exists(path: &Path) -> StartFolderError {
    StartFolderError::FolderExists {
        path: path.to_path_buf(),
    }
}
