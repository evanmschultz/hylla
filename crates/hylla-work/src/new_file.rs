//! A NEW file saved into a project for attaching: which project a folder is
//! in, where in it new files go, and writing one there under a free name.
//!
//! Every surface that adds a file, the person's and an agent's, goes through
//! this one place, so the folder, the naming and the refusals cannot differ
//! between them.
//!
//! A project is the git repository a folder is in, named by its root, or the
//! folder itself outside any repository. New files go only below the
//! project's own `.hylla` folder: in a repository the declared default
//! inside it unless the project chose its own; outside one, nowhere until the
//! person chooses a folder. A project whose `.hylla` folder Hylla would refuse
//! to save in, such as the home folder's, is no project at all.

use std::io::Write;
use std::num::NonZeroU64;
use std::path::{Component, Path, PathBuf};

use hylla_settings::{SettingsDb, SettingsError};
use serde::{Deserialize, Serialize};

use crate::{AttachPolicy, AttachmentFile, WorkError, WorkGraph};

/// The folder under a project's root that holds Hylla's own files. A new
/// attachment is saved only below it, never loose in the project's tree, so
/// a file the person adds can never land at a worktree's root.
pub const PROJECT_OWN: &str = ".hylla";

/// The longest file name most file systems take, in bytes.
const MAX_NAME_BYTES: usize = 255;

/// Names tried for one file before saving refuses: `photo.png`, then
/// `photo (2).png` and on. A folder holding this many files of one name is
/// not one a person is choosing between.
pub const MAX_SAME_NAME: u32 = 1000;

/// Why a new file was not saved. None leaves a file behind unless it says so.
#[derive(Debug, thiserror::Error)]
pub enum NewFileError {
    /// The folder given is not one Hylla can name.
    #[error("{dir} is not a folder Hylla can save attachments for: {reason}")]
    NotAFolder {
        /// The folder as given.
        dir: String,
        /// Why not.
        reason: String,
    },
    /// The folder is in no project Hylla saves files in: the `.hylla` folder
    /// at its root is one Hylla would refuse, as the home folder's is.
    #[error("{dir} is not a project Hylla can save attachments in: {reason}")]
    NotAProjectFolder {
        /// The project's root as found from the folder given.
        dir: String,
        /// Why its own folder is refused.
        reason: String,
    },
    /// Hylla cannot write in the project's folder, as in `/` or a system
    /// folder, so nothing it saves for the project could land there.
    #[error("Hylla cannot write in {dir}: {reason}")]
    NotWritable {
        /// The project's root as found from the folder given.
        dir: String,
        /// What the system said.
        reason: String,
    },
    /// The project is not in a git repository and has no folder of its own.
    #[error("{project} is not in a git repository, and no attachments folder is chosen for it")]
    NoFolder {
        /// The project's root, which a choice is remembered for.
        project: String,
    },
    /// The project's folder, its own choice or the declared default, is not
    /// below its `.hylla` folder.
    #[error("{project} has no attachments folder inside its .hylla folder")]
    OutsideOwnFolder {
        /// The project's root, which a new choice is remembered for.
        project: String,
    },
    /// No default folder inside a repository is declared.
    #[error("no attachments folder is declared for projects in a git repository")]
    DefaultUndeclared,
    /// No attachment size limit is declared, so no file can be sized.
    #[error("no attachment size limit is declared")]
    LimitsUndeclared,
    /// The file is over the declared size limit.
    #[error("{name} is {size} bytes, over the {max_bytes} byte limit")]
    TooLarge {
        /// The file's name.
        name: String,
        /// Its size in bytes.
        size: u64,
        /// The declared limit.
        max_bytes: u64,
    },
    /// The file's name cannot be saved as given.
    #[error("the file name {name:?} cannot be used: {reason}")]
    BadName {
        /// The name as given.
        name: String,
        /// Why not.
        reason: &'static str,
    },
    /// The folder is one no attachment is ever saved in.
    #[error("Hylla never saves attachments in {folder}: {reason}")]
    FolderRefused {
        /// The folder.
        folder: String,
        /// Why not.
        reason: String,
    },
    /// The folder or the file could not be written.
    #[error("could not save {name} in {folder}: {source}")]
    Io {
        /// The folder.
        folder: String,
        /// The file's name.
        name: String,
        /// The failure.
        #[source]
        source: std::io::Error,
    },
    /// The saved file was refused as an attachment and could not be removed,
    /// so it is still where it was written.
    #[error(
        "{path} was saved, refused as an attachment ({refused}), and could not be removed: {source}"
    )]
    Left {
        /// The file left behind.
        path: String,
        /// Why it was refused.
        refused: String,
        /// Why it could not be removed.
        #[source]
        source: std::io::Error,
    },
    /// Reading a declaration failed.
    #[error(transparent)]
    Settings(#[from] SettingsError),
    /// A file refused as an attachment, or a work-graph failure.
    #[error(transparent)]
    Work(#[from] WorkError),
}

/// Where new attachments for one project go, as the app shows it before the
/// person adds a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentPlace {
    /// The project's root: its git repository's, or the folder itself when
    /// it is in none.
    pub project: String,
    /// Whether the project is a git repository.
    pub in_repo: bool,
    /// Where a new file is saved; absent until the person chooses one for a
    /// project outside any repository, or while the folder set for the
    /// project is not inside its `.hylla` folder.
    pub folder: Option<String>,
    /// Whether the project has a choice of its own, usable or not, rather
    /// than the default.
    pub chosen: bool,
    /// Where Hylla's file browser opens to choose a folder: the declared
    /// attachments folder inside the project's `.hylla` folder, else that
    /// `.hylla` folder itself. It may not exist yet.
    pub choose_in: String,
}

fn utf8(dir: &Path) -> Result<String, NewFileError> {
    dir.to_str()
        .map(str::to_owned)
        .ok_or_else(|| NewFileError::NotAFolder {
            dir: dir.display().to_string(),
            reason: "its path is not valid UTF-8".to_owned(),
        })
}

/// `dir`'s project's root by its real path, and its git repository's root
/// when it is in one: the nearest folder at or above it holding `.git`, which
/// a linked worktree holds as a file.
///
/// # Errors
/// [`NewFileError::NotAFolder`] for a `dir` that is not an existing folder.
pub fn project_root(dir: &Path) -> Result<(PathBuf, Option<PathBuf>), NewFileError> {
    let not_a_folder = |reason: String| NewFileError::NotAFolder {
        dir: dir.display().to_string(),
        reason,
    };
    if !dir.is_absolute() {
        return Err(not_a_folder("it is not an absolute path".to_owned()));
    }
    let real = std::fs::canonicalize(dir).map_err(|e| not_a_folder(e.to_string()))?;
    if !real.is_dir() {
        return Err(not_a_folder("it is not a folder".to_owned()));
    }
    let repo = real
        .ancestors()
        .find(|a| a.join(".git").exists())
        .map(Path::to_path_buf);
    Ok((repo.clone().unwrap_or(real), repo))
}

/// Why `folder` is not below `project`'s own `.hylla` folder, or `None` when
/// it is. `project` is a real path. `folder` is judged by its real path, as
/// far as it exists, so a link below `.hylla` that leads out of it is
/// outside; a `..` is refused outright, since below a part that does not
/// exist yet it cannot be resolved. `.hylla` itself holds Hylla's own files,
/// so only a folder below it is a place for attachments.
#[must_use]
pub fn own_folder_refusal(project: &Path, folder: &Path) -> Option<String> {
    let own = project.join(PROJECT_OWN);
    let refused = || Some(format!("it is not inside {}", own.display()));
    if !folder.is_absolute()
        || folder
            .components()
            .any(|part| matches!(part, Component::ParentDir))
    {
        return refused();
    }
    let real = folder
        .ancestors()
        .find(|a| a.exists())
        .and_then(|existing| {
            let rest = folder.strip_prefix(existing).ok()?;
            Some(std::fs::canonicalize(existing).ok()?.join(rest))
        });
    match real {
        Some(real) if real.starts_with(&own) && real != own => None,
        _ => refused(),
    }
}

/// The root of the project `dir` is in, when it is one Hylla saves files in:
/// its own `.hylla` folder passes the same check every save makes, and Hylla
/// can write there, so a project is never offered only to have its files
/// refused.
///
/// # Errors
/// [`NewFileError::NotAFolder`] for a `dir` that is not an existing folder;
/// [`NewFileError::NotAProjectFolder`] when Hylla would refuse to save in
/// the root's `.hylla` folder; [`NewFileError::NotWritable`] when it cannot
/// write there, as in `/` or a system folder.
pub fn project_for(work: &WorkGraph, dir: &Path) -> Result<String, NewFileError> {
    let (root, _) = project_root(dir)?;
    // Only where the folder is is checked here, never a size.
    let policy = work.attach_policy(AttachPolicy::new(NonZeroU64::MAX));
    if let Some(reason) = policy.folder_refusal(&root.join(PROJECT_OWN)) {
        return Err(NewFileError::NotAProjectFolder {
            dir: root.display().to_string(),
            reason,
        });
    }
    // Every file the project saves goes below its `.hylla` folder, made on
    // the first save, so that folder, or the root it would be made in, is
    // where Hylla must be able to write.
    let own = root.join(PROJECT_OWN);
    let writes_in = if own.is_dir() { own } else { root.clone() };
    if let Err(e) = writable(&writes_in) {
        return Err(NewFileError::NotWritable {
            dir: root.display().to_string(),
            reason: e.to_string(),
        });
    }
    utf8(&root)
}

/// Whether this process may make and write files in `dir`, as the system
/// judges it for this process, read-only volumes included.
#[cfg(unix)]
fn writable(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;

    let path = std::ffi::CString::new(dir.as_os_str().as_bytes())?;
    // SAFETY: `path` is a NUL-terminated string that lives across the call,
    // which only reads it.
    let rc = unsafe {
        libc::faccessat(
            libc::AT_FDCWD,
            path.as_ptr(),
            libc::W_OK | libc::X_OK,
            libc::AT_EACCESS,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// Whether `dir` is marked read-only, the one judgement this platform gives.
#[cfg(not(unix))]
fn writable(dir: &Path) -> std::io::Result<()> {
    if std::fs::metadata(dir)?.permissions().readonly() {
        Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
    } else {
        Ok(())
    }
}

/// The attachments folders declared for one project, each held as a path
/// inside the project's root: the declared default, and the folder the
/// project chose for itself. Declared, not only usable: a folder a save
/// refuses still names where the person meant attachments to go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentFolders {
    root: PathBuf,
    real_root: Option<PathBuf>,
    inside: Vec<PathBuf>,
}

impl AttachmentFolders {
    /// `folders` as declared for the project at `root`; one outside the
    /// project holds none of its files, so it is left out. Each is judged by
    /// its path as written and, where it exists, by its real path.
    #[must_use]
    pub fn new(root: &Path, folders: &[PathBuf]) -> Self {
        let real_root = std::fs::canonicalize(root).ok();
        let mut inside = Vec::new();
        for folder in folders {
            let real = std::fs::canonicalize(folder).ok();
            for written in std::iter::once(folder).chain(real.as_ref()) {
                for base in std::iter::once(root).chain(real_root.as_deref()) {
                    if let Ok(rel) = written.strip_prefix(base)
                        && !inside.iter().any(|i| i == rel)
                    {
                        inside.push(rel.to_path_buf());
                    }
                }
            }
        }
        Self {
            root: root.to_path_buf(),
            real_root,
            inside,
        }
    }

    /// Whether `relative`, a path inside the project's root, lies inside a
    /// declared folder.
    #[must_use]
    pub fn hold_relative(&self, relative: &Path) -> bool {
        self.inside.iter().any(|f| relative.starts_with(f))
    }

    /// Whether the absolute `path` lies inside a declared folder: by its path
    /// as written, else by its real path, against the root either way.
    #[must_use]
    pub fn hold(&self, path: &Path) -> bool {
        let under = |p: &Path| {
            std::iter::once(self.root.as_path())
                .chain(self.real_root.as_deref())
                .any(|base| {
                    p.strip_prefix(base)
                        .is_ok_and(|rel| self.hold_relative(rel))
                })
        };
        under(path) || std::fs::canonicalize(path).is_ok_and(|real| under(&real))
    }
}

/// The attachments folders declared for the project at `project`, its root.
///
/// # Errors
/// A malformed attachments-folder row, a project that is not an absolute
/// path, or a settings read failure.
pub async fn declared_attachment_folders(
    settings: &SettingsDb,
    project: &str,
) -> Result<AttachmentFolders, SettingsError> {
    let root = Path::new(project);
    let mut folders = Vec::new();
    if let Some(default) = settings.attachment_folder_default().await? {
        folders.push(root.join(default.in_repo));
    }
    if let Some(own) = settings.attachment_folder_for(project).await? {
        folders.push(PathBuf::from(own));
    }
    Ok(AttachmentFolders::new(root, &folders))
}

/// Where a new attachment made while working in `dir` is saved.
///
/// # Errors
/// [`NewFileError::NotAFolder`] for a `dir` that is not an existing folder;
/// [`NewFileError::NotAProjectFolder`] for a folder in no project Hylla saves
/// files in; [`NewFileError::DefaultUndeclared`] for a repository with no
/// default declared and no folder of its own; settings failures.
pub async fn attachment_place(
    work: &WorkGraph,
    settings: &SettingsDb,
    dir: &Path,
) -> Result<AttachmentPlace, NewFileError> {
    project_for(work, dir)?;
    let (root, repo) = project_root(dir)?;
    let project = utf8(&root)?;
    let default = settings.attachment_folder_default().await?;
    let usable = |folder: PathBuf| {
        own_folder_refusal(&root, &folder)
            .is_none()
            .then_some(folder)
    };
    let declared = default
        .as_ref()
        .and_then(|default| usable(root.join(&default.in_repo)));
    let choose_in = utf8(&declared.clone().unwrap_or_else(|| root.join(PROJECT_OWN)))?;
    if let Some(folder) = settings.attachment_folder_for(&project).await? {
        // A row outside `.hylla` is the person's to replace, so it is kept;
        // it is never used, and a save asks them to choose again.
        let folder = usable(PathBuf::from(folder))
            .map(|f| utf8(&f))
            .transpose()?;
        return Ok(AttachmentPlace {
            project,
            in_repo: repo.is_some(),
            folder,
            chosen: true,
            choose_in,
        });
    }
    let folder = match &repo {
        Some(_) => {
            if default.is_none() {
                return Err(NewFileError::DefaultUndeclared);
            }
            declared.as_deref().map(utf8).transpose()?
        }
        None => None,
    };
    Ok(AttachmentPlace {
        project,
        in_repo: repo.is_some(),
        folder,
        chosen: false,
        choose_in,
    })
}

/// `name` as a file name to save under, or why it cannot be one. Nothing is
/// changed silently: a name that would put the file anywhere but the folder,
/// or hide it, is refused.
///
/// # Errors
/// [`NewFileError::BadName`] naming why.
pub fn file_name_of(name: &str) -> Result<String, NewFileError> {
    let refuse = |reason| NewFileError::BadName {
        name: name.to_owned(),
        reason,
    };
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(refuse("it is empty"));
    }
    if trimmed.contains(['/', '\\', '\0']) {
        return Err(refuse("a name cannot hold a slash"));
    }
    if trimmed.starts_with('.') {
        return Err(refuse("a name starting with a dot hides the file"));
    }
    if trimmed.len() > MAX_NAME_BYTES {
        return Err(refuse("it is longer than a file name can be"));
    }
    if Path::new(trimmed).components().count() != 1
        || !matches!(
            Path::new(trimmed).components().next(),
            Some(Component::Normal(_))
        )
    {
        return Err(refuse("it is not a plain file name"));
    }
    Ok(trimmed.to_owned())
}

/// `name`, then `stem (2).ext` and on, for the `n`th try.
#[must_use]
pub fn numbered(name: &str, n: u32) -> String {
    if n == 1 {
        return name.to_owned();
    }
    match name.rfind('.') {
        Some(dot) if dot > 0 => format!("{} ({n}){}", &name[..dot], &name[dot..]),
        _ => format!("{name} ({n})"),
    }
}

/// `candidate` is `name` or a numbered form of it, as [`claim_new`] names a
/// file saved as `name`.
#[must_use]
pub fn named_as(candidate: &str, name: &str) -> bool {
    if candidate == name {
        return true;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(dot) if dot > 0 => (&name[..dot], &name[dot..]),
        _ => (name, ""),
    };
    candidate
        .strip_prefix(stem)
        .and_then(|rest| rest.strip_prefix(" ("))
        .and_then(|rest| rest.strip_suffix(ext))
        .and_then(|rest| rest.strip_suffix(')'))
        .and_then(|n| n.parse::<u32>().ok())
        .is_some_and(|n| (2..=MAX_SAME_NAME).contains(&n) && numbered(name, n) == candidate)
}

/// Creates an empty new file in `folder` under `name`, or the first free
/// numbered form of it, and answers it open for writing. An existing file is
/// never replaced.
///
/// # Errors
/// [`NewFileError::Io`] when the folder or file cannot be made;
/// [`NewFileError::BadName`] when every numbered form is taken.
pub fn claim_new(folder: &Path, name: &str) -> Result<(PathBuf, std::fs::File), NewFileError> {
    let io = |source| NewFileError::Io {
        folder: folder.display().to_string(),
        name: name.to_owned(),
        source,
    };
    std::fs::create_dir_all(folder).map_err(io)?;
    for n in 1..=MAX_SAME_NAME {
        let path = folder.join(numbered(name, n));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(io(e)),
        }
    }
    Err(NewFileError::BadName {
        name: name.to_owned(),
        reason: "the folder already holds too many files of that name",
    })
}

/// Writes `bytes` whole into `file`, claimed at `path`; a failed write
/// removes the file, and one that cannot be removed is said.
///
/// # Errors
/// [`NewFileError::Io`] for the write; [`NewFileError::Left`] when the
/// unfinished file could not be removed either.
pub fn write_claimed(
    folder: &Path,
    name: &str,
    path: &Path,
    mut file: std::fs::File,
    bytes: &[u8],
) -> Result<(), NewFileError> {
    if let Err(source) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        let failed = NewFileError::Io {
            folder: folder.display().to_string(),
            name: name.to_owned(),
            source,
        };
        return Err(match remove_written(path) {
            Ok(()) => failed,
            Err(source) => NewFileError::Left {
                path: path.display().to_string(),
                refused: failed.to_string(),
                source,
            },
        });
    }
    Ok(())
}

/// Removes a file this module wrote and could not finish; one already gone
/// is not an error.
///
/// # Errors
/// The removal's own failure.
pub fn remove_written(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The declared size limit, refused rather than defaulted when absent.
///
/// # Errors
/// [`NewFileError::LimitsUndeclared`]; settings failures.
pub async fn max_bytes(settings: &SettingsDb) -> Result<NonZeroU64, NewFileError> {
    Ok(settings
        .attachment_limits()
        .await?
        .ok_or(NewFileError::LimitsUndeclared)?
        .max_bytes)
}

/// A new file that passed every check made before its bytes: its name, the
/// folder it goes in, and the policy its saved copy is read back under.
#[derive(Debug)]
pub struct Admitted {
    /// The name it is saved under, or a numbered form of it.
    pub name: String,
    /// The folder it is saved in.
    pub folder: PathBuf,
    /// The policy it is read back under.
    pub policy: AttachPolicy,
}

/// Everything a save checks before a byte arrives: the name, the folder and
/// the size the sender declares.
///
/// # Errors
/// Any refusal of [`NewFileError`] about the name, the place or the size.
pub async fn admit(
    work: &WorkGraph,
    settings: &SettingsDb,
    dir: &str,
    name: &str,
    total: u64,
) -> Result<Admitted, NewFileError> {
    let name = file_name_of(name)?;
    let place = attachment_place(work, settings, Path::new(dir)).await?;
    let folder = match place.folder {
        Some(folder) => folder,
        // A folder is set but is not inside `.hylla`: a different question
        // from a project that never had one.
        None if place.chosen || place.in_repo => {
            return Err(NewFileError::OutsideOwnFolder {
                project: place.project,
            });
        }
        None => {
            return Err(NewFileError::NoFolder {
                project: place.project,
            });
        }
    };
    let max = max_bytes(settings).await?;
    if total > max.get() {
        return Err(NewFileError::TooLarge {
            name,
            size: total,
            max_bytes: max.get(),
        });
    }
    let policy = work.attach_policy(AttachPolicy::new(max));
    let folder = PathBuf::from(folder);
    if let Some(reason) = policy.folder_refusal(&folder) {
        return Err(NewFileError::FolderRefused {
            folder: folder.display().to_string(),
            reason,
        });
    }
    Ok(Admitted {
        name,
        folder,
        policy,
    })
}

/// Saves `bytes` as admitted and reads the saved file back as an attachment
/// would be, so what is answered is what a later attach records. A file the
/// read refuses is removed again.
///
/// # Errors
/// [`NewFileError::Io`] for the write; the read's refusal; and
/// [`NewFileError::Left`] when a refused file could not be removed.
pub fn save(admitted: &Admitted, bytes: &[u8]) -> Result<AttachmentFile, NewFileError> {
    let (path, file) = claim_new(&admitted.folder, &admitted.name)?;
    write_claimed(&admitted.folder, &admitted.name, &path, file, bytes)?;
    read_back(admitted, &path)
}

/// The file just saved at `path`, read as an attachment would be; refused,
/// it is removed again.
///
/// # Errors
/// The read's refusal; [`NewFileError::Left`] when a refused file could not
/// be removed.
pub fn read_back(admitted: &Admitted, path: &Path) -> Result<AttachmentFile, NewFileError> {
    AttachmentFile::probe(path, None, &admitted.policy).map_err(|refused| {
        match remove_written(path) {
            Ok(()) => NewFileError::Work(refused),
            Err(source) => NewFileError::Left {
                path: path.display().to_string(),
                refused: refused.to_string(),
                source,
            },
        }
    })
}

/// `source`, a file on this computer, read as an attach reads it, for a copy
/// to be saved of it: its name, and its verified bytes. A file no attachment
/// may come from is refused here.
///
/// # Errors
/// The read's refusal; no declared limit.
pub async fn read_for_copy(
    work: &WorkGraph,
    settings: &SettingsDb,
    source: &str,
) -> Result<(String, Vec<u8>), NewFileError> {
    let name = Path::new(source)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_owned();
    let policy = work.attach_policy(AttachPolicy::new(max_bytes(settings).await?));
    let source = PathBuf::from(source);
    let bytes = tokio::task::spawn_blocking(move || {
        let file = AttachmentFile::probe(&source, None, &policy)?;
        file.read_verified(&policy)
    })
    .await
    .map_err(|e| NewFileError::Io {
        folder: String::new(),
        name: name.clone(),
        source: std::io::Error::other(format!("the read stopped: {e}")),
    })??;
    Ok((name, bytes))
}

/// A copy of `source` saved into the attachments folder of `dir`'s project,
/// read back as an attach reads it.
///
/// # Errors
/// Any refusal of the source as an attachment, or of the save.
pub async fn copy_into_project(
    work: &WorkGraph,
    settings: &SettingsDb,
    dir: &str,
    source: &str,
) -> Result<AttachmentFile, NewFileError> {
    let (name, bytes) = read_for_copy(work, settings, source).await?;
    let admitted = admit(work, settings, dir, &name, bytes.len() as u64).await?;
    tokio::task::spawn_blocking(move || save(&admitted, &bytes))
        .await
        .map_err(|e| NewFileError::Io {
            folder: String::new(),
            name,
            source: std::io::Error::other(format!("the save stopped: {e}")),
        })?
}
