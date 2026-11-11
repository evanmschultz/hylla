//! A NEW file attached from the app: pasted, dropped, picked or taken with the
//! phone's camera. Its bytes are saved once, into the folder the project
//! declares for attachments, and the board then points at that file by
//! reference like any other attachment; the board never holds the bytes.
//!
//! A project is the git repository the person is working in, named by its
//! root. In a repository the folder is the declared default inside it unless
//! the project chose its own; outside one there is no default, so nothing is
//! saved until the person chooses a folder, and that choice is remembered for
//! the project. Nothing is ever saved anywhere else.
//!
//! The phone sends a file over its link in parts, because one frame of the
//! link holds less than a photo can weigh. Every caller, the desktop's own
//! included, goes through [`Uploads::part`](crate::attachment_save::Uploads::part), so the phone has no path the
//! desktop lacks.

use std::collections::HashMap;
use std::io::Write;
use std::num::NonZeroU64;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use hylla_settings::{SettingsDb, SettingsError};
use hylla_work::new_file::{self, Admitted, NewFileError};
use hylla_work::{AttachPolicy, AttachmentFile, Author, WorkError, WorkGraph, WorkNodeKind};
use serde::{Deserialize, Serialize};

pub use hylla_work::new_file::AttachmentPlace;

use crate::dto::KanbanAttachment;
use crate::work_board::{KanbanBoardError, attachment_of};

/// How long a file sent in parts waits for its next part. A sender that
/// stops half way, such as a phone whose link dropped, never sends again, so
/// what it left is released by the next part anyone sends after this.
const HELD_FOR: Duration = Duration::from_secs(120);

/// Files being received in parts at once. Each is held in memory up to the
/// declared size limit until it is whole, so this bounds what a sender that
/// never finishes can hold; one more is refused in words, never dropped.
const MAX_HELD: usize = 4;

/// Why a new attachment was not saved or attached. Every refusal names what
/// it refused; none leaves a file behind.
#[derive(Debug, thiserror::Error)]
pub enum AttachmentSaveError {
    /// The folder the person is working in is not one Hylla can name.
    #[error("{dir} is not a folder Hylla can save attachments for: {reason}")]
    NotAFolder {
        /// The folder as given.
        dir: String,
        /// Why not.
        reason: String,
    },
    /// The project is not in a git repository and has no folder of its own,
    /// so there is nowhere declared to save into.
    #[error("{project} is not in a git repository, and no attachments folder is chosen for it")]
    NoFolder {
        /// The project's root, which the choice is remembered for.
        project: String,
    },
    /// The project's folder for attachments, its own choice or the declared
    /// default, is not below its `.hylla` folder, so nowhere usable is set.
    #[error("{project} has no attachments folder inside its .hylla folder")]
    OutsideOwnFolder {
        /// The project's root, which a new choice is remembered for.
        project: String,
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
    /// folder.
    #[error("Hylla cannot write in {dir}: {reason}")]
    NotWritable {
        /// The project's root as found from the folder given.
        dir: String,
        /// What the system said.
        reason: String,
    },
    /// A folder outside any git repository, reached without the person
    /// choosing it, as a terminal moving there: only a repository opens that
    /// way, so a terminal passing through never changes the project.
    #[error(
        "{dir} is not in a git repository; only a folder chosen in the project picker opens without one"
    )]
    NotInRepository {
        /// The folder as found.
        dir: String,
    },
    /// The folder named as a project is not a project's root.
    #[error("{dir} is not a project's root folder; its project is {project}")]
    NotAProject {
        /// The folder as given.
        dir: String,
        /// The project it belongs to.
        project: String,
    },
    /// No default folder inside a repository is declared.
    #[error("no attachments folder is declared for projects in a git repository")]
    DefaultUndeclared,
    /// No attachment size limit is declared, so no file can be sized.
    #[error("no attachment size limit is declared")]
    LimitsUndeclared,
    /// No keep is declared for a file saved for a send, so one the send
    /// never links could never be removed.
    #[error("no keep is declared for files saved for a send")]
    UnsentKeepUndeclared,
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
    /// A part arrived that does not continue the file it names.
    #[error("the file {name:?} was not received whole: {reason}")]
    Upload {
        /// The file's name.
        name: String,
        /// What was wrong.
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
    /// A saved file was refused and could not be removed: it is still there.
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
    /// The id names no card.
    #[error("{id:?} is not a card")]
    NotACard {
        /// The id as given.
        id: String,
    },
    /// The node named is not the card or anything on it.
    #[error("{target:?} is not on card {card:?}")]
    TargetNotOnCard {
        /// The node named.
        target: String,
        /// The card named.
        card: String,
    },
    /// Reading a declaration failed.
    #[error(transparent)]
    Settings(#[from] SettingsError),
    /// Work-graph failure, a refused file included.
    #[error(transparent)]
    Work(#[from] WorkError),
    /// The attachment written is not a well-formed board row.
    #[error(transparent)]
    Board(#[from] KanbanBoardError),
}

impl From<NewFileError> for AttachmentSaveError {
    fn from(e: NewFileError) -> Self {
        use NewFileError as N;
        match e {
            N::NotAFolder { dir, reason } => Self::NotAFolder { dir, reason },
            N::NotAProjectFolder { dir, reason } => Self::NotAProjectFolder { dir, reason },
            N::NotWritable { dir, reason } => Self::NotWritable { dir, reason },
            N::NoFolder { project } => Self::NoFolder { project },
            N::OutsideOwnFolder { project } => Self::OutsideOwnFolder { project },
            N::DefaultUndeclared => Self::DefaultUndeclared,
            N::LimitsUndeclared => Self::LimitsUndeclared,
            N::TooLarge {
                name,
                size,
                max_bytes,
            } => Self::TooLarge {
                name,
                size,
                max_bytes,
            },
            N::BadName { name, reason } => Self::BadName { name, reason },
            N::FolderRefused { folder, reason } => Self::FolderRefused { folder, reason },
            N::Io {
                folder,
                name,
                source,
            } => Self::Io {
                folder,
                name,
                source,
            },
            N::Left {
                path,
                refused,
                source,
            } => Self::Left {
                path,
                refused,
                source,
            },
            N::Settings(e) => Self::Settings(e),
            N::Work(e) => Self::Work(e),
        }
    }
}

/// One file saved for attaching: where it is and what it held.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedAttachment {
    /// Absolute path of the saved file.
    pub path: String,
    /// Its name, which can differ from the one sent when that was taken.
    pub file_name: String,
    /// Size in bytes.
    pub size: u64,
    /// Lowercase hex SHA-256.
    pub sha256: String,
    /// Media type, read off the bytes.
    pub media_type: String,
}

impl From<&AttachmentFile> for SavedAttachment {
    fn from(file: &AttachmentFile) -> Self {
        Self {
            path: file.path().to_owned(),
            file_name: file.file_name().to_owned(),
            size: file.size(),
            sha256: file.sha256().to_owned(),
            media_type: file.media_type().to_owned(),
        }
    }
}

/// Why a file was not saved or attached, for the person adding it. A client
/// branches on `choose_folder_for`, never on the words.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentSaveRefusal {
    /// What went wrong and what to do, in one or two short sentences.
    pub error: String,
    /// The full text behind "More"; absent when there is nothing more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Present when the file was not saved for want of a folder: the project
    /// the person is asked to choose one for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choose_folder_for: Option<String>,
    /// Present when the place is outside every folder open in Hylla: the
    /// path as given, which a folder opened in Hylla must hold. A caller on
    /// another device, such as the phone, names it as the thing to open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_folder: Option<String>,
    /// True when the folder given is no project Hylla saves files in, so the
    /// person is asked to choose a project.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub choose_project: bool,
    /// True when the key was used before, so the write was refused because a
    /// card or comment is already saved under it. A composer that sent the same
    /// words reads them as saved; any other words were not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub already_saved: bool,
    /// With `already_saved`: the node saved under the key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
}

/// `e` in words the person adding a file can act on.
#[must_use]
pub fn attachment_save_refusal(e: &AttachmentSaveError) -> AttachmentSaveRefusal {
    use AttachmentSaveError as E;
    let plain = |error: String| AttachmentSaveRefusal {
        error,
        detail: None,
        choose_folder_for: None,
        open_folder: None,
        choose_project: false,
        ..Default::default()
    };
    let with_detail = |error: String| AttachmentSaveRefusal {
        error,
        detail: Some(e.to_string()),
        choose_folder_for: None,
        open_folder: None,
        choose_project: false,
        ..Default::default()
    };
    match e {
        E::NoFolder { project } => AttachmentSaveRefusal {
            error: "This folder is not in a git repository. Choose a folder for its attachments."
                .to_owned(),
            detail: Some(format!("Project: {project}")),
            choose_folder_for: Some(project.clone()),
            open_folder: None,
            choose_project: false,
            ..Default::default()
        },
        E::OutsideOwnFolder { project } => AttachmentSaveRefusal {
            error: "Files go in this project's .hylla folder. Choose a folder there.".to_owned(),
            detail: Some(format!("Project: {project}")),
            choose_folder_for: Some(project.clone()),
            open_folder: None,
            choose_project: false,
            ..Default::default()
        },
        E::NotAProjectFolder { .. } => AttachmentSaveRefusal {
            error: "That folder is not a project Hylla saves files in. Choose a project."
                .to_owned(),
            detail: Some(e.to_string()),
            choose_folder_for: None,
            open_folder: None,
            choose_project: true,
            ..Default::default()
        },
        E::NotWritable { .. } => AttachmentSaveRefusal {
            error: "Hylla cannot write in that folder, so it cannot be a project. Choose a folder of your own."
                .to_owned(),
            detail: Some(e.to_string()),
            choose_folder_for: None,
            open_folder: None,
            choose_project: true,
            ..Default::default()
        },
        E::NotInRepository { .. } => AttachmentSaveRefusal {
            error: "That folder is not in a git repository. To use it as the project, choose it in the project picker."
                .to_owned(),
            detail: Some(e.to_string()),
            choose_folder_for: None,
            open_folder: None,
            choose_project: true,
            ..Default::default()
        },
        E::TooLarge {
            name,
            size,
            max_bytes,
        } => plain(format!(
            "{name} is {}, over the {} limit. To add it, raise \"{}\" in Settings.",
            hylla_work::plain_size(*size),
            hylla_work::plain_size(*max_bytes),
            hylla_settings::ATTACHMENT_LIMIT_NAME
        )),
        E::LimitsUndeclared => plain(format!(
            "No size limit is set for attachments, so Hylla cannot add this file. Set \"{}\" in Settings.",
            hylla_settings::ATTACHMENT_LIMIT_NAME
        )),
        E::UnsentKeepUndeclared => with_detail(
            "Hylla is not set up to keep a marked copy until it is sent, so it saved nothing. Restart Hylla on your computer."
                .to_owned(),
        ),
        E::DefaultUndeclared => plain(
            "No attachments folder is set for projects in a git repository, so Hylla cannot save this file. Choose a folder for this project."
                .to_owned(),
        ),
        E::BadName { name, reason } => plain(format!("Hylla cannot save a file named {name:?}: {reason}.")),
        E::FolderRefused { reason, .. } => {
            with_detail(format!("Hylla will not save attachments there: {reason}."))
        }
        E::Upload { name, .. } => {
            with_detail(format!("{name} did not arrive whole. Add it again."))
        }
        E::Io { name, .. } => with_detail(format!("Hylla could not save {name}.")),
        E::Left { .. } => with_detail(
            "Hylla could not add this file, and could not remove the copy it saved.".to_owned(),
        ),
        // The folder named has gone, or never was one: the person is asked
        // for a project, never left at a refusal with nothing to do.
        E::NotAFolder { .. } => AttachmentSaveRefusal {
            error: "That folder is gone, or is not one Hylla can use. Choose a project.".to_owned(),
            detail: Some(e.to_string()),
            choose_folder_for: None,
            open_folder: None,
            choose_project: true,
            ..Default::default()
        },
        E::NotAProject { .. } => with_detail("Hylla cannot tell which project this is.".to_owned()),
        E::NotACard { .. } | E::TargetNotOnCard { .. } => {
            with_detail("This card changed, so the file was not attached.".to_owned())
        }
        E::Work(WorkError::AttachmentPath { reason, .. }) => {
            with_detail(format!("Hylla will not attach this file: {reason}."))
        }
        E::Settings(_) | E::Work(_) | E::Board(_) => {
            with_detail("Hylla could not add this file.".to_owned())
        }
    }
}

/// What a path checked against the open folders names, for the refusal's
/// words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenFolderUse {
    /// The folder a new attachment is made in, or a folder chosen for one.
    Folder,
    /// A file a card or an answer is to link to.
    File,
}

/// `path` is inside a folder open in Hylla, by `is_open`: the same rule every
/// host's file commands follow, so an attachment never reaches a place they
/// cannot. `path`, or the nearest part of it that exists, is judged by its
/// real path, so a link inside an open folder that leads out of it is
/// outside. A `..` is refused outright: below a part that does not exist yet
/// it cannot be resolved, so the nearest part that exists says nothing about
/// where the folder would really be.
///
/// # Errors
/// The refusal the person is shown, naming the path behind "More".
pub fn inside_open_folders(
    is_open: impl Fn(&Path) -> bool,
    path: &str,
    what: OpenFolderUse,
) -> Result<(), Box<AttachmentSaveRefusal>> {
    let given = Path::new(path);
    let plain = given.is_absolute()
        && !given
            .components()
            .any(|part| matches!(part, Component::ParentDir));
    let real = given
        .ancestors()
        .find(|a| a.exists())
        .and_then(|a| std::fs::canonicalize(a).ok());
    let (word, label) = match what {
        OpenFolderUse::Folder => ("folder", "Folder"),
        OpenFolderUse::File => ("file", "File"),
    };
    match real {
        Some(real) if plain && is_open(&real) => Ok(()),
        _ => Err(Box::new(AttachmentSaveRefusal {
            error: format!("That {word} is outside the folders open in Hylla."),
            detail: Some(format!("{label}: {path}")),
            choose_folder_for: None,
            open_folder: Some(path.to_owned()),
            choose_project: false,
            ..Default::default()
        })),
    }
}

/// Every one of `paths`, files a card or an answer is to link to, is inside a
/// folder open in Hylla. The paths come from the caller, the phone included,
/// so without this a caller could link, and then read, any file on the
/// computer.
///
/// # Errors
/// The refusal of the first path outside.
pub fn files_inside_open_folders(
    is_open: impl Fn(&Path) -> bool,
    paths: &[String],
) -> Result<(), Box<AttachmentSaveRefusal>> {
    paths
        .iter()
        .try_for_each(|path| inside_open_folders(&is_open, path, OpenFolderUse::File))
}

/// The folders a host has open, by their real paths, for a host with no file
/// browser of its own, such as the development server: it is told them when
/// it starts. None open refuses every new attachment.
#[derive(Debug, Clone, Default)]
pub struct OpenFolders(Vec<PathBuf>);

impl OpenFolders {
    /// `folders`, each by its real path.
    ///
    /// # Errors
    /// A folder that does not exist, or is not a folder.
    pub fn new(folders: impl IntoIterator<Item = PathBuf>) -> std::io::Result<Self> {
        folders
            .into_iter()
            .map(|folder| {
                let real = std::fs::canonicalize(&folder)?;
                if real.is_dir() {
                    Ok(real)
                } else {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::NotADirectory,
                        format!("{} is not a folder", folder.display()),
                    ))
                }
            })
            .collect::<std::io::Result<Vec<_>>>()
            .map(Self)
    }

    /// Whether `real`, a real path, is one of these folders or inside one.
    #[must_use]
    pub fn contains(&self, real: &Path) -> bool {
        self.0.iter().any(|folder| real.starts_with(folder))
    }
}

/// The root of the project `dir` is in, when it is one Hylla saves files in
/// ([`new_file::project_for`]).
///
/// # Errors
/// [`AttachmentSaveError::NotAFolder`] for a `dir` that is not an existing
/// folder; [`AttachmentSaveError::NotAProjectFolder`] when Hylla would refuse
/// to save in the root's `.hylla` folder.
pub fn project_for(work: &WorkGraph, dir: &Path) -> Result<String, AttachmentSaveError> {
    Ok(new_file::project_for(work, dir)?)
}

/// The project the desktop has open, as every surface reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenProject {
    /// The project's root; absent when none is open, and the person is asked
    /// to choose one before a file can be added.
    pub project: Option<String>,
}

/// The project the desktop has open. One whose folder has gone, or that
/// Hylla would no longer save in, is no longer open, and its row goes.
///
/// # Errors
/// Settings failures.
pub async fn open_project(
    work: &WorkGraph,
    settings: &SettingsDb,
) -> Result<OpenProject, AttachmentSaveError> {
    Ok(open_project_checked(work, settings).await?.0)
}

/// [`open_project`], and whether this read closed a project that had gone:
/// a host tells its windows and the paired phone, which would otherwise keep
/// offering a place Hylla refuses until they next asked.
///
/// # Errors
/// Settings failures.
pub async fn open_project_checked(
    work: &WorkGraph,
    settings: &SettingsDb,
) -> Result<(OpenProject, bool), AttachmentSaveError> {
    let Some(project) = settings.open_project().await? else {
        return Ok((OpenProject { project: None }, false));
    };
    if project_for(work, Path::new(&project)).is_ok_and(|root| root == project) {
        return Ok((
            OpenProject {
                project: Some(project),
            },
            false,
        ));
    }
    tracing::warn!(%project, "the open project is gone or refused; none is open now");
    settings.open_project_set(None).await?;
    Ok((OpenProject { project: None }, true))
}

/// Opens the project `dir` is in, and answers it with whether it changed. A
/// folder in no project Hylla saves files in, such as the home folder or one
/// Hylla cannot write in, is refused and leaves the open project as it was.
///
/// `chosen` says the person picked `dir` in the project picker. Without that,
/// as when a terminal moves folders, only a folder in a git repository opens
/// a project: a terminal passing through a loose folder never changes it.
///
/// # Errors
/// As [`project_for`]; [`AttachmentSaveError::NotInRepository`] for a folder
/// outside any repository not `chosen`; settings failures.
pub async fn open_project_set(
    work: &WorkGraph,
    settings: &SettingsDb,
    dir: &Path,
    chosen: bool,
) -> Result<(OpenProject, bool), AttachmentSaveError> {
    let project = project_for(work, dir)?;
    if !chosen && new_file::project_root(dir)?.1.is_none() {
        return Err(AttachmentSaveError::NotInRepository { dir: project });
    }
    let before = open_project(work, settings).await?;
    let changed = before.project.as_deref() != Some(project.as_str());
    if changed {
        settings.open_project_set(Some(&project)).await?;
    }
    Ok((
        OpenProject {
            project: Some(project),
        },
        changed,
    ))
}

/// Where a new attachment made while working in `dir` is saved.
///
/// # Errors
/// [`AttachmentSaveError::NotAFolder`] for a `dir` that is not an existing
/// folder; [`AttachmentSaveError::NotAProjectFolder`] for a folder in no
/// project Hylla saves files in; [`AttachmentSaveError::DefaultUndeclared`]
/// for a repository with no default declared and no folder of its own;
/// settings failures.
pub async fn attachment_place(
    work: &WorkGraph,
    settings: &SettingsDb,
    dir: &Path,
) -> Result<AttachmentPlace, AttachmentSaveError> {
    Ok(new_file::attachment_place(work, settings, dir).await?)
}

/// Records `folder` as where `project` saves new attachments, or removes the
/// project's choice when `folder` is `None`, and answers the new place.
///
/// # Errors
/// [`AttachmentSaveError::NotAProject`] when `project` is not a project's
/// root; [`AttachmentSaveError::FolderRefused`] for a folder no attachment is
/// ever saved in; settings failures.
pub async fn attachment_place_choose(
    work: &WorkGraph,
    settings: &SettingsDb,
    project: &str,
    folder: Option<&str>,
) -> Result<AttachmentPlace, AttachmentSaveError> {
    let given = Path::new(project);
    let root_text = project_for(work, given)?;
    let root = PathBuf::from(&root_text);
    if std::fs::canonicalize(given).ok().as_deref() != Some(root.as_path()) {
        return Err(AttachmentSaveError::NotAProject {
            dir: project.to_owned(),
            project: root_text,
        });
    }
    if let Some(folder) = folder {
        if let Some(reason) = new_file::own_folder_refusal(&root, Path::new(folder)) {
            return Err(AttachmentSaveError::FolderRefused {
                folder: folder.to_owned(),
                reason,
            });
        }
        // The limit is not what is checked here, only where the folder is.
        let policy = work.attach_policy(AttachPolicy::new(NonZeroU64::MAX));
        if let Some(reason) = policy.folder_refusal(Path::new(folder)) {
            return Err(AttachmentSaveError::FolderRefused {
                folder: folder.to_owned(),
                reason,
            });
        }
    }
    settings
        .attachment_folder_for_set(&root_text, folder)
        .await?;
    attachment_place(work, settings, &root).await
}

/// Removes a file Hylla wrote and could not finish, or a holding copy it no
/// longer needs.
fn remove_logged(path: &Path) {
    if let Err(e) = new_file::remove_written(path) {
        // A file left here holds bytes the person sent, never anyone else's;
        // the refusal already names the folder.
        tracing::warn!(path = %path.display(), error = %e, "could not remove an unfinished attachment");
    }
}

/// The declared size limit, refused rather than defaulted when absent.
async fn max_bytes(settings: &SettingsDb) -> Result<NonZeroU64, AttachmentSaveError> {
    Ok(new_file::max_bytes(settings).await?)
}

/// Everything a save checks before a byte arrives: the name, the folder and
/// the size the sender declares.
pub(crate) async fn admit(
    work: &WorkGraph,
    settings: &SettingsDb,
    dir: &str,
    name: &str,
    total: u64,
) -> Result<Admitted, AttachmentSaveError> {
    Ok(new_file::admit(work, settings, dir, name, total).await?)
}

/// Saves `bytes` and reads the saved file back as an attachment would be, so
/// what is answered is what a later attach records. A file the probe refuses
/// is removed again.
pub(crate) async fn save(
    admitted: Admitted,
    bytes: Vec<u8>,
) -> Result<SavedAttachment, AttachmentSaveError> {
    tokio::task::spawn_blocking(move || {
        new_file::save(&admitted, &bytes).map(|file| SavedAttachment::from(&file))
    })
    .await
    .map_err(|e| AttachmentSaveError::Upload {
        name: String::new(),
        reason: format!("the save stopped: {e}"),
    })?
    .map_err(AttachmentSaveError::from)
}

/// One part of a file being sent, as the sender describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UploadPart {
    /// The sender's id for this file, the same on every part.
    pub upload: String,
    /// The folder the person is working in; it decides the project.
    pub dir: String,
    /// The file's name.
    pub name: String,
    /// Where in the file this part starts.
    pub offset: u64,
    /// The whole file's size.
    pub total: u64,
    /// The key of the send this file is saved for, when it is saved only to
    /// be linked by that send, as a marked copy is. The same file sent again
    /// for the same send is the file already saved, and a file the send never
    /// links is removed when the send settles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send: Option<String>,
}

/// What a part did: the file is still arriving, or it is whole and saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum UploadStep {
    /// More parts are expected; `received` bytes are held.
    Receiving {
        /// Bytes held so far.
        received: u64,
    },
    /// The file is saved.
    Saved {
        /// Where, and what it holds.
        saved: SavedAttachment,
    },
}

/// A file arriving in parts.
struct Held {
    at: Instant,
    part: UploadPart,
    admitted: Admitted,
    bytes: Vec<u8>,
}

/// Files being received in parts, by the sender's id.
#[derive(Default)]
pub struct Uploads(Mutex<HashMap<String, Held>>);

impl Uploads {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Held>> {
        // A panic while held left at worst one stale entry; the map is still
        // whole, so the uploads go on.
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Files held now; for tests and the log.
    #[must_use]
    pub fn held(&self) -> usize {
        self.lock().len()
    }

    /// Takes one part of a file. The first part (offset 0) is checked whole
    /// before its bytes are kept: the name, the project's folder, and the
    /// declared size against the limit. Each later part must continue the
    /// file exactly where the last ended. The part that completes it saves it.
    ///
    /// # Errors
    /// Any refusal of [`AttachmentSaveError`]; a refused part releases what
    /// was held for its file, so the sender starts again from the beginning.
    pub async fn part(
        &self,
        work: &WorkGraph,
        settings: &SettingsDb,
        part: UploadPart,
        bytes: &[u8],
    ) -> Result<UploadStep, AttachmentSaveError> {
        let refuse = |part: &UploadPart, reason: String| AttachmentSaveError::Upload {
            name: part.name.clone(),
            reason,
        };
        if part.upload.is_empty()
            || part.upload.len() > 64
            || !part
                .upload
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(refuse(
                &part,
                "its id is not 1 to 64 letters, digits or dashes".to_owned(),
            ));
        }
        if part
            .send
            .as_deref()
            .is_some_and(|key| !hylla_settings::is_send_key(key))
        {
            return Err(refuse(
                &part,
                "its send is not 1 to 64 letters, digits or dashes".to_owned(),
            ));
        }
        let len = bytes.len() as u64;
        if part.offset == 0 {
            self.lock().remove(&part.upload);
            let admitted = admit(work, settings, &part.dir, &part.name, part.total).await?;
            if len > part.total {
                return Err(refuse(
                    &part,
                    "a part is larger than the whole file".to_owned(),
                ));
            }
            if len == part.total {
                return Ok(UploadStep::Saved {
                    saved: save_whole(work, settings, admitted, bytes.to_vec(), &part).await?,
                });
            }
            let mut held = self.lock();
            held.retain(|_, h| h.at.elapsed() < HELD_FOR);
            if held.len() >= MAX_HELD {
                return Err(refuse(
                    &part,
                    format!("{MAX_HELD} other files are still arriving; wait for them first"),
                ));
            }
            let mut kept = Vec::with_capacity(usize::try_from(part.total).unwrap_or(0));
            kept.extend_from_slice(bytes);
            held.insert(
                part.upload.clone(),
                Held {
                    at: Instant::now(),
                    part,
                    admitted,
                    bytes: kept,
                },
            );
            return Ok(UploadStep::Receiving { received: len });
        }
        let whole = {
            let mut held = self.lock();
            held.retain(|_, h| h.at.elapsed() < HELD_FOR);
            let Some(mut h) = held.remove(&part.upload) else {
                return Err(refuse(
                    &part,
                    "its first part never arrived, or it waited too long".to_owned(),
                ));
            };
            let same = h.part.dir == part.dir
                && h.part.name == part.name
                && h.part.total == part.total
                && h.part.send == part.send;
            if !same {
                return Err(refuse(&part, "a part named another file".to_owned()));
            }
            if part.offset != h.bytes.len() as u64 {
                return Err(refuse(
                    &part,
                    format!(
                        "a part started at byte {} where {} had arrived",
                        part.offset,
                        h.bytes.len()
                    ),
                ));
            }
            if part.offset + len > part.total {
                return Err(refuse(
                    &part,
                    "the parts are larger than the whole file".to_owned(),
                ));
            }
            h.bytes.extend_from_slice(bytes);
            if (h.bytes.len() as u64) < part.total {
                let received = h.bytes.len() as u64;
                h.at = Instant::now();
                held.insert(part.upload.clone(), h);
                return Ok(UploadStep::Receiving { received });
            }
            h
        };
        Ok(UploadStep::Saved {
            saved: save_whole(work, settings, whole.admitted, whole.bytes, &whole.part).await?,
        })
    }
}

/// Saves a file that arrived whole: for its send when it names one, else as
/// any new attachment.
async fn save_whole(
    work: &WorkGraph,
    settings: &SettingsDb,
    admitted: Admitted,
    bytes: Vec<u8>,
    part: &UploadPart,
) -> Result<SavedAttachment, AttachmentSaveError> {
    save_new(work, settings, admitted, bytes, part.send.as_deref()).await
}

/// Saves `bytes` for the send `key`, to be linked only by it.
///
/// The send's own file comes back when it is already saved: a send whose
/// reply was lost, or which was dropped before its comment was written, tried
/// again, saves no second file and numbers none. Otherwise the new file is
/// recorded under the send before a byte is written, so every file holding
/// a byte the person sent is one the send's settling can remove. The name
/// is claimed on disk first, since only creating it proves no other file has
/// it: a kill between the two leaves one EMPTY file no settling knows, which
/// is kept rather than risk a record naming a file that is not the send's.
///
/// # Errors
/// [`AttachmentSaveError::UnsentKeepUndeclared`] when no keep is declared;
/// otherwise as [`save`].
pub(crate) async fn save_for_send(
    work: &WorkGraph,
    settings: &SettingsDb,
    admitted: Admitted,
    bytes: Vec<u8>,
    key: &str,
) -> Result<SavedAttachment, AttachmentSaveError> {
    if settings.unsent_upload_keep().await?.is_none() {
        return Err(AttachmentSaveError::UnsentKeepUndeclared);
    }
    crate::unsent_upload::sweep_logged(work, settings).await;
    // Its own task: a sender whose link drops mid-save drops this call, and a
    // save cut off between naming its file and filling it is what leaves a
    // stray. Spawned, the save finishes whoever is still waiting.
    let settings = settings.clone();
    let key = key.to_owned();
    tokio::spawn(async move { save_recorded(&settings, admitted, bytes, &key).await })
        .await
        .map_err(|e| AttachmentSaveError::Upload {
            name: String::new(),
            reason: format!("the save stopped: {e}"),
        })?
}

/// [`save_for_send`] once it is past its checks: the file already saved for
/// the send, else a new one, named, then recorded, then filled.
async fn save_recorded(
    settings: &SettingsDb,
    admitted: Admitted,
    bytes: Vec<u8>,
    key: &str,
) -> Result<SavedAttachment, AttachmentSaveError> {
    let saved_before = settings
        .unsent_upload(key)
        .await?
        .map(|unsent| unsent.paths)
        .unwrap_or_default();
    let (admitted, bytes, reused) = tokio::task::spawn_blocking(move || {
        let reused = already_saved(&admitted, &saved_before, &bytes);
        (admitted, bytes, reused)
    })
    .await
    .map_err(|e| AttachmentSaveError::Upload {
        name: String::new(),
        reason: format!("the save stopped: {e}"),
    })?;
    if let Some(saved) = reused? {
        return Ok(saved);
    }

    let (folder, name) = (admitted.folder.clone(), admitted.name.clone());
    let (path, file) = tokio::task::spawn_blocking(move || new_file::claim_new(&folder, &name))
        .await
        .map_err(|e| AttachmentSaveError::Upload {
            name: String::new(),
            reason: format!("the save stopped: {e}"),
        })??;
    let recorded = match path.to_str() {
        Some(text) => settings
            .unsent_upload_record(key, text)
            .await
            .map_err(AttachmentSaveError::from),
        None => Err(AttachmentSaveError::NotAFolder {
            dir: admitted.folder.display().to_string(),
            reason: "its path is not UTF-8".to_owned(),
        }),
    };
    if let Err(e) = recorded {
        remove_logged(&path);
        return Err(e);
    }
    tokio::task::spawn_blocking(move || {
        new_file::write_claimed(&admitted.folder, &admitted.name, &path, file, &bytes)?;
        new_file::read_back(&admitted, &path).map(|file| SavedAttachment::from(&file))
    })
    .await
    .map_err(|e| AttachmentSaveError::Upload {
        name: String::new(),
        reason: format!("the save stopped: {e}"),
    })?
    .map_err(AttachmentSaveError::from)
}

/// The file among `saved` that is this one, saved before for the same send:
/// in the same folder, under the same name or a numbered form of it, holding
/// exactly `bytes`, or the start of them where that save was cut off before
/// its last byte, which is then finished here. A file since removed, or since
/// changed, is not it.
fn already_saved(
    admitted: &Admitted,
    saved: &[String],
    bytes: &[u8],
) -> Result<Option<SavedAttachment>, AttachmentSaveError> {
    let io = |source| AttachmentSaveError::Io {
        folder: admitted.folder.display().to_string(),
        name: admitted.name.clone(),
        source,
    };
    for candidate in saved {
        let path = Path::new(candidate);
        let named = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| new_file::named_as(n, &admitted.name));
        if path.parent() != Some(admitted.folder.as_path()) || !named {
            continue;
        }
        let fits = match std::fs::symlink_metadata(path) {
            Ok(meta) => meta.is_file() && meta.len() <= bytes.len() as u64,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(source) => return Err(io(source)),
        };
        if !fits {
            continue;
        }
        let on_disk = std::fs::read(path).map_err(io)?;
        if !bytes.starts_with(&on_disk) {
            continue;
        }
        if on_disk.len() < bytes.len() {
            let mut file = std::fs::OpenOptions::new()
                .append(true)
                .open(path)
                .map_err(io)?;
            file.write_all(&bytes[on_disk.len()..])
                .and_then(|()| file.sync_all())
                .map_err(io)?;
        }
        let file = AttachmentFile::probe(path, None, &admitted.policy)?;
        return Ok(Some(SavedAttachment::from(&file)));
    }
    Ok(None)
}

/// Saves a copy of `source`, a file on this computer dropped into the app,
/// as a new attachment made while working in `dir`. The source is read as an
/// attach would read it, so a file no attachment may come from is refused.
///
/// # Errors
/// Any refusal of the source as an attachment, or of the save.
pub async fn copy_in(
    work: &WorkGraph,
    settings: &SettingsDb,
    dir: &str,
    source: &str,
) -> Result<SavedAttachment, AttachmentSaveError> {
    copy_in_for(work, settings, dir, source, None).await
}

/// Saves `bytes` as admitted: for the send `send` when one is named, so a
/// file the send never links is removed when it lands, else as any new file.
async fn save_new(
    work: &WorkGraph,
    settings: &SettingsDb,
    admitted: Admitted,
    bytes: Vec<u8>,
    send: Option<&str>,
) -> Result<SavedAttachment, AttachmentSaveError> {
    match send {
        Some(key) => save_for_send(work, settings, admitted, bytes, key).await,
        None => save(admitted, bytes).await,
    }
}

/// The key `send` names, refused unless it is one a send is written under.
fn send_key(name: &str, send: Option<&str>) -> Result<(), AttachmentSaveError> {
    match send {
        Some(key) if !hylla_settings::is_send_key(key) => Err(AttachmentSaveError::Upload {
            name: name.to_owned(),
            reason: "its send is not 1 to 64 letters, digits or dashes".to_owned(),
        }),
        _ => Ok(()),
    }
}

/// [`copy_in`], saved for the send `send` when one is named.
async fn copy_in_for(
    work: &WorkGraph,
    settings: &SettingsDb,
    dir: &str,
    source: &str,
    send: Option<&str>,
) -> Result<SavedAttachment, AttachmentSaveError> {
    let name = Path::new(source)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_owned();
    send_key(&name, send)?;
    let (name, bytes) = new_file::read_for_copy(work, settings, source).await?;
    let admitted = admit(work, settings, dir, &name, bytes.len() as u64).await?;
    save_new(work, settings, admitted, bytes, send).await
}

/// Saves a file the person dropped as a new attachment made while working in
/// `dir`. A screenshot's floating thumbnail, or a file Photos or Safari
/// promised, is gone once the drag ends, so the drop catcher copied it into
/// `held_in`, Hylla's holding folder; that folder is inside Hylla's own data
/// folder, which every attach refuses to read. Such a copy is Hylla's own and
/// holds only what the person dropped, so it is read where Hylla put it and
/// removed once saved. Only a regular file whose real path is inside
/// `held_in` counts: a link there, or any other file, goes through
/// [`copy_in`] and every refusal it makes. `send` names the send the file is
/// saved for, as [`UploadPart::send`] does.
///
/// # Errors
/// As [`copy_in`]; for a held copy, a refusal of the save, or a read that
/// fails.
pub async fn copy_in_dropped(
    work: &WorkGraph,
    settings: &SettingsDb,
    dir: &str,
    source: &str,
    held_in: &Path,
    send: Option<&str>,
) -> Result<SavedAttachment, AttachmentSaveError> {
    let path = PathBuf::from(source);
    let held = match (
        std::fs::canonicalize(held_in),
        std::fs::symlink_metadata(&path),
        std::fs::canonicalize(&path),
    ) {
        (Ok(holding), Ok(meta), Ok(real)) if meta.is_file() && real.starts_with(&holding) => {
            Some((real, meta.len()))
        }
        _ => None,
    };
    let Some((real, size)) = held else {
        return copy_in_for(work, settings, dir, source, send).await;
    };
    let name = real
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_owned();
    send_key(&name, send)?;
    let admitted = admit(work, settings, dir, &name, size).await?;
    let max = max_bytes(settings).await?.get();
    let reading = real.clone();
    let bytes = tokio::task::spawn_blocking(move || {
        let mut bytes = Vec::new();
        std::fs::File::open(&reading)
            .and_then(|file| {
                std::io::Read::read_to_end(&mut std::io::Read::take(file, max + 1), &mut bytes)
            })
            .map(|_| bytes)
    })
    .await
    .map_err(|e| AttachmentSaveError::Upload {
        name: name.clone(),
        reason: format!("the read stopped: {e}"),
    })?
    .map_err(|source| AttachmentSaveError::Io {
        folder: held_in.display().to_string(),
        name: name.clone(),
        source,
    })?;
    if bytes.len() as u64 > max {
        return Err(AttachmentSaveError::TooLarge {
            name,
            size: bytes.len() as u64,
            max_bytes: max,
        });
    }
    let saved = save_new(work, settings, admitted, bytes, send).await?;
    remove_logged(&real);
    Ok(saved)
}

/// Attaches files already on this computer to `card_id`, or to the node
/// `target_id` names on it, as `author`. Every file is read and checked
/// before anything is written.
///
/// Only the person's own surfaces call this, so each file is recorded as
/// trusted once it is attached: they chose it (DL-534 item 1).
///
/// # Errors
/// [`AttachmentSaveError::NotACard`] or
/// [`AttachmentSaveError::TargetNotOnCard`] before any write; any refusal of
/// a file; work-graph failures.
pub async fn card_attach(
    work: &WorkGraph,
    settings: &SettingsDb,
    author: &Author,
    card_id: &str,
    target_id: Option<&str>,
    paths: Vec<String>,
) -> Result<Vec<KanbanAttachment>, AttachmentSaveError> {
    let not_a_card = || AttachmentSaveError::NotACard {
        id: card_id.to_owned(),
    };
    let card_node_id = crate::parse_node_id(card_id).map_err(|_| not_a_card())?;
    let card = match work.node(&card_node_id).await {
        Ok(node) if node.kind == WorkNodeKind::Card => node,
        Ok(_) | Err(WorkError::Storage(hylla_storage::StorageError::NodeNotFound { .. })) => {
            return Err(not_a_card());
        }
        Err(e) => return Err(e.into()),
    };
    let target = match target_id {
        None => card.id.clone(),
        Some(raw) => {
            let not_on = || AttachmentSaveError::TargetNotOnCard {
                target: raw.to_owned(),
                card: card_id.to_owned(),
            };
            let id = crate::parse_node_id(raw).map_err(|_| not_on())?;
            let node = match work.node(&id).await {
                Ok(node) => node,
                Err(WorkError::Storage(hylla_storage::StorageError::NodeNotFound { .. })) => {
                    return Err(not_on());
                }
                Err(e) => return Err(e.into()),
            };
            if !work.hangs_on(&node, &card.id).await? {
                return Err(not_on());
            }
            node.id
        }
    };
    let files = probe(work, settings, paths).await?;
    let mut written = Vec::with_capacity(files.len());
    for file in files {
        let node = work.attach(&target, author.clone(), file).await?;
        crate::work_board::trust_own_file(settings, crate::work_board::file_of(&node)?).await?;
        // A file attached here is never a copy: a copy rides its comment.
        written.push(attachment_of(&node, None)?);
    }
    Ok(written)
}

/// `paths` read and checked as an attach would, every one before any write.
///
/// # Errors
/// No declared limit, or the first file refused.
pub async fn probe(
    work: &WorkGraph,
    settings: &SettingsDb,
    paths: Vec<String>,
) -> Result<Vec<AttachmentFile>, AttachmentSaveError> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let policy = work.attach_policy(AttachPolicy::new(max_bytes(settings).await?));
    Ok(hylla_work::probe_all(paths.into_iter().map(PathBuf::from).collect(), policy).await?)
}

#[cfg(test)]
mod tests {
    use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
    use hylla_storage_sqlite::SqliteStorage;

    use super::*;

    #[test]
    fn boxed_open_folder_refusal_keeps_wire_fields_and_small_error() {
        let path = "relative-file.txt";
        let refusal = inside_open_folders(|_| false, path, OpenFolderUse::File).unwrap_err();
        let expected = serde_json::json!({
            "error": "That file is outside the folders open in Hylla.",
            "detail": "File: relative-file.txt",
            "open_folder": path
        });
        assert_eq!(serde_json::to_value(&refusal).unwrap(), expected);
        let decoded: Box<AttachmentSaveRefusal> = serde_json::from_value(expected).unwrap();
        assert_eq!(decoded, refusal);
        assert_eq!(
            std::mem::size_of_val(&refusal),
            std::mem::size_of::<usize>()
        );
        assert!(inside_open_folders(|_| true, "/", OpenFolderUse::Folder).is_ok());
    }

    async fn work() -> WorkGraph {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Work)
            .await
            .expect("open");
        WorkGraph::from_storage(std::sync::Arc::new(storage))
            .await
            .expect("schema")
    }

    /// Settings as a fresh install declares them.
    async fn settings() -> SettingsDb {
        let db = SettingsDb::open_in_memory().await.expect("settings");
        db.seed_default_attachment_limits().await.expect("limits");
        db.seed_default_attachment_folder().await.expect("folder");
        db
    }

    /// A git repository with a subfolder, under a temporary folder.
    fn repo() -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().expect("root");
        let repo = std::fs::canonicalize(root.path())
            .expect("real")
            .join("project");
        std::fs::create_dir_all(repo.join(".git")).expect("git");
        std::fs::create_dir_all(repo.join("src/deep")).expect("src");
        (root, repo)
    }

    fn part(dir: &Path, name: &str, offset: u64, total: u64) -> UploadPart {
        UploadPart {
            upload: "u-1".to_owned(),
            dir: dir.display().to_string(),
            name: name.to_owned(),
            offset,
            total,
            send: None,
        }
    }

    async fn whole(
        uploads: &Uploads,
        work: &WorkGraph,
        settings: &SettingsDb,
        dir: &Path,
        name: &str,
        bytes: &[u8],
    ) -> Result<SavedAttachment, AttachmentSaveError> {
        let total = bytes.len() as u64;
        match uploads
            .part(work, settings, part(dir, name, 0, total), bytes)
            .await?
        {
            UploadStep::Saved { saved } => Ok(saved),
            UploadStep::Receiving { .. } => panic!("one part is the whole file"),
        }
    }

    /// Every file under `dir`, at any depth, `.git` aside.
    fn files_under(dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(dir).expect("dir") {
            let path = entry.expect("entry").path();
            if path.file_name().is_some_and(|n| n == ".git") {
                continue;
            }
            if path.is_dir() {
                out.extend(files_under(&path));
            } else {
                out.push(path);
            }
        }
        out.sort();
        out
    }

    /// From anywhere in a repository, a new file goes to the declared folder
    /// at the repository's root, and its hash and size are the bytes sent.
    #[tokio::test]
    async fn a_file_in_a_repository_lands_in_its_declared_folder() {
        let (_root, repo) = repo();
        let (work, settings, uploads) = (work().await, settings().await, Uploads::default());
        let place = attachment_place(&work, &settings, &repo.join("src/deep"))
            .await
            .expect("place");
        let folder = repo.join(".hylla/attachments");
        assert_eq!(
            place,
            AttachmentPlace {
                project: repo.display().to_string(),
                in_repo: true,
                folder: Some(folder.display().to_string()),
                chosen: false,
                choose_in: folder.display().to_string(),
            }
        );
        let bytes = b"\x89PNG\r\n\x1a\npasted";
        let saved = whole(
            &uploads,
            &work,
            &settings,
            &repo.join("src/deep"),
            "image.png",
            bytes,
        )
        .await
        .expect("saved");
        assert_eq!(saved.path, folder.join("image.png").display().to_string());
        assert_eq!(saved.size, bytes.len() as u64);
        assert_eq!(saved.media_type, "image/png");
        assert_eq!(std::fs::read(&saved.path).expect("read"), bytes);
        assert_eq!(files_under(&repo), vec![folder.join("image.png")]);
    }

    /// A second file of the same name never replaces the first.
    #[tokio::test]
    async fn a_second_file_of_one_name_is_numbered_never_replacing() {
        let (_root, repo) = repo();
        let (work, settings, uploads) = (work().await, settings().await, Uploads::default());
        let first = whole(&uploads, &work, &settings, &repo, "image.png", b"one")
            .await
            .expect("first");
        let second = whole(&uploads, &work, &settings, &repo, "image.png", b"two")
            .await
            .expect("second");
        assert_eq!(second.file_name, "image (2).png");
        assert_eq!(std::fs::read(&first.path).expect("first"), b"one");
        assert_eq!(std::fs::read(&second.path).expect("second"), b"two");
        let third = whole(&uploads, &work, &settings, &repo, "notes", b"three")
            .await
            .expect("no extension");
        let fourth = whole(&uploads, &work, &settings, &repo, "notes", b"four")
            .await
            .expect("no extension again");
        assert_eq!(
            (third.file_name.as_str(), fourth.file_name.as_str()),
            ("notes", "notes (2)")
        );
    }

    /// Outside any repository nothing is saved until the person chooses a
    /// folder; the refusal names the project to choose for, and the choice
    /// is remembered for that project.
    #[tokio::test]
    async fn outside_a_repository_nothing_is_saved_until_a_folder_is_chosen() {
        let root = tempfile::tempdir().expect("root");
        let plain = std::fs::canonicalize(root.path())
            .expect("real")
            .join("notes");
        std::fs::create_dir_all(&plain).expect("plain");
        let (work, settings, uploads) = (work().await, settings().await, Uploads::default());
        let place = attachment_place(&work, &settings, &plain)
            .await
            .expect("place");
        assert_eq!((place.in_repo, place.folder.as_deref()), (false, None));
        // The browser opens where the folder would be, made or not.
        assert_eq!(
            place.choose_in,
            plain.join(".hylla/attachments").display().to_string()
        );

        let refused = whole(&uploads, &work, &settings, &plain, "shot.png", b"x")
            .await
            .expect_err("no folder");
        assert!(
            matches!(&refused, AttachmentSaveError::NoFolder { project } if *project == plain.display().to_string()),
            "{refused:?}"
        );
        let words = attachment_save_refusal(&refused);
        assert_eq!(words.choose_folder_for, Some(plain.display().to_string()));
        assert!(
            words
                .error
                .starts_with("This folder is not in a git repository"),
            "{}",
            words.error
        );
        assert_eq!(files_under(root.path()), Vec::<PathBuf>::new());

        let chosen = plain.join(".hylla/attachments");
        let place = attachment_place_choose(
            &work,
            &settings,
            &plain.display().to_string(),
            Some(&chosen.display().to_string()),
        )
        .await
        .expect("choose");
        assert_eq!(
            (place.folder.as_deref(), place.chosen),
            (Some(chosen.display().to_string().as_str()), true)
        );
        let saved = whole(&uploads, &work, &settings, &plain, "shot.png", b"x")
            .await
            .expect("saved");
        assert_eq!(saved.path, chosen.join("shot.png").display().to_string());

        // Clearing the choice puts the project back to asking.
        attachment_place_choose(&work, &settings, &plain.display().to_string(), None)
            .await
            .expect("clear");
        assert!(matches!(
            whole(&uploads, &work, &settings, &plain, "again.png", b"y").await,
            Err(AttachmentSaveError::NoFolder { .. })
        ));
    }

    /// A choice is made for a project's root, never a folder inside it, or
    /// it would be stored where nothing reads it.
    #[tokio::test]
    async fn a_folder_is_chosen_for_a_project_root_only() {
        let (_root, repo) = repo();
        let (work, settings) = (work().await, settings().await);
        let err = attachment_place_choose(
            &work,
            &settings,
            &repo.join("src").display().to_string(),
            Some("/somewhere"),
        )
        .await
        .expect_err("a subfolder");
        assert!(
            matches!(err, AttachmentSaveError::NotAProject { .. }),
            "{err:?}"
        );
        let mine = repo.join(".hylla/screens");
        let place = attachment_place_choose(
            &work,
            &settings,
            &repo.display().to_string(),
            Some(&mine.display().to_string()),
        )
        .await
        .expect("the root");
        assert_eq!(place.folder, Some(mine.display().to_string()));
        assert!(place.chosen && place.in_repo);
        let from_inside = attachment_place(&work, &settings, &repo.join("src/deep"))
            .await
            .expect("place");
        assert_eq!(from_inside, place);
    }

    /// Only a folder below the project's own `.hylla` folder can be chosen:
    /// never the worktree's root, never `.hylla` itself, never elsewhere in
    /// the tree, and never through a link that leads out. Nothing is stored
    /// for a refused choice.
    #[cfg(unix)]
    #[tokio::test]
    async fn only_a_folder_below_the_projects_hylla_folder_is_chosen() {
        let (_root, repo) = repo();
        let (work, settings) = (work().await, settings().await);
        let outside = tempfile::tempdir().expect("outside");
        std::fs::create_dir_all(repo.join(".hylla")).expect("own");
        std::os::unix::fs::symlink(outside.path(), repo.join(".hylla/leads-out")).expect("link");
        let project = repo.display().to_string();
        for bad in [
            repo.clone(),
            repo.join(".hylla"),
            repo.join("docs/files"),
            repo.join(".hylla/../docs"),
            repo.join(".hylla/leads-out/files"),
            outside.path().to_path_buf(),
        ] {
            let err = attachment_place_choose(
                &work,
                &settings,
                &project,
                Some(&bad.display().to_string()),
            )
            .await
            .expect_err(&bad.display().to_string());
            assert!(
                matches!(&err, AttachmentSaveError::FolderRefused { reason, .. }
                    if reason.contains(".hylla")),
                "{}: {err:?}",
                bad.display()
            );
            assert_eq!(
                settings
                    .attachment_folder_for(&project)
                    .await
                    .expect("read"),
                None,
                "{}",
                bad.display()
            );
        }
        let good = repo.join(".hylla/attachments/screens");
        let place = attachment_place_choose(
            &work,
            &settings,
            &project,
            Some(&good.display().to_string()),
        )
        .await
        .expect("below .hylla");
        assert_eq!(place.folder, Some(good.display().to_string()));
    }

    /// A project whose stored folder is its worktree's root saves nothing
    /// there: the place shows no folder, a save is refused with a request to
    /// choose one, nothing is written, and the default brings it back.
    #[tokio::test]
    async fn a_stored_folder_at_the_worktree_root_is_never_saved_into() {
        let (_root, repo) = repo();
        let (work, settings, uploads) = (work().await, settings().await, Uploads::default());
        let project = repo.display().to_string();
        settings
            .attachment_folder_for_set(&project, Some(&project))
            .await
            .expect("a row set before the rule");
        let place = attachment_place(&work, &settings, &repo)
            .await
            .expect("place");
        assert_eq!(
            place,
            AttachmentPlace {
                project: project.clone(),
                in_repo: true,
                folder: None,
                chosen: true,
                choose_in: repo.join(".hylla/attachments").display().to_string(),
            }
        );
        let refused = whole(&uploads, &work, &settings, &repo, "photo.png", b"x")
            .await
            .expect_err("not at the root");
        assert!(
            matches!(&refused, AttachmentSaveError::OutsideOwnFolder { project: p } if *p == project),
            "{refused:?}"
        );
        let words = attachment_save_refusal(&refused);
        assert_eq!(words.choose_folder_for, Some(project.clone()));
        assert_eq!(
            words.error,
            "Files go in this project's .hylla folder. Choose a folder there."
        );
        assert_eq!(files_under(&repo), Vec::<PathBuf>::new());

        attachment_place_choose(&work, &settings, &project, None)
            .await
            .expect("back to the default");
        let saved = whole(&uploads, &work, &settings, &repo, "photo.png", b"x")
            .await
            .expect("saved");
        assert_eq!(
            saved.path,
            repo.join(".hylla/attachments/photo.png")
                .display()
                .to_string()
        );
    }

    /// A declared default outside `.hylla` is never used: the project in a
    /// repository is asked to choose, and the browser opens at `.hylla`.
    #[tokio::test]
    async fn a_declared_default_outside_hylla_is_never_saved_into() {
        let (_root, repo) = repo();
        let (work, settings, uploads) = (work().await, settings().await, Uploads::default());
        settings
            .attachment_folder_default_set(&hylla_settings::AttachmentFolderDefault {
                in_repo: "docs/files".to_owned(),
            })
            .await
            .expect("declared");
        let place = attachment_place(&work, &settings, &repo)
            .await
            .expect("place");
        assert_eq!(place.folder, None);
        assert_eq!(place.choose_in, repo.join(".hylla").display().to_string());
        let refused = whole(&uploads, &work, &settings, &repo, "photo.png", b"x")
            .await
            .expect_err("outside .hylla");
        assert!(
            matches!(refused, AttachmentSaveError::OutsideOwnFolder { .. }),
            "{refused:?}"
        );
        assert_eq!(files_under(&repo), Vec::<PathBuf>::new());
    }

    /// A file over the declared limit is refused from its declared size,
    /// before any byte is kept and before the folder is made.
    #[tokio::test]
    async fn a_file_over_the_limit_is_refused_before_anything_is_written() {
        let (_root, repo) = repo();
        let (work, settings, uploads) = (work().await, settings().await, Uploads::default());
        settings
            .attachment_limits_set(&hylla_settings::AttachmentLimits {
                max_bytes: NonZeroU64::new(8).expect("non-zero"),
            })
            .await
            .expect("limit");
        let err = uploads
            .part(&work, &settings, part(&repo, "big.bin", 0, 9), b"12")
            .await
            .expect_err("over");
        assert!(
            matches!(
                err,
                AttachmentSaveError::TooLarge {
                    size: 9,
                    max_bytes: 8,
                    ..
                }
            ),
            "{err:?}"
        );
        assert_eq!(
            attachment_save_refusal(&err).error,
            "big.bin is 9 B, over the 8 B limit. To add it, raise \"Largest attachment\" in Settings."
        );
        assert_eq!(uploads.held(), 0);
        assert!(!repo.join(".hylla").exists(), "no folder was made");

        settings
            .setting_delete(hylla_settings::ATTACHMENT_LIMITS_KEY)
            .await
            .expect("remove the limit");
        let err = whole(&uploads, &work, &settings, &repo, "a.txt", b"1")
            .await
            .expect_err("no limit");
        assert!(
            matches!(err, AttachmentSaveError::LimitsUndeclared),
            "{err:?}"
        );
        assert!(!repo.join(".hylla").exists());
    }

    /// A name that would leave the folder, or hide the file, is refused
    /// whole; nothing is renamed behind the person's back.
    #[tokio::test]
    async fn a_name_that_leaves_the_folder_or_hides_the_file_is_refused() {
        let (_root, repo) = repo();
        let (work, settings, uploads) = (work().await, settings().await, Uploads::default());
        for bad in [
            "../escape.png",
            "a/b.png",
            "a\\b.png",
            ".env",
            ".hidden",
            "",
            "  ",
            "..",
        ] {
            let err = whole(&uploads, &work, &settings, &repo, bad, b"x")
                .await
                .expect_err(bad);
            assert!(
                matches!(err, AttachmentSaveError::BadName { .. }),
                "{bad:?}: {err:?}"
            );
        }
        assert!(!repo.join(".hylla").exists());
        assert_eq!(
            files_under(repo.parent().expect("parent")),
            Vec::<PathBuf>::new()
        );
    }

    /// Hylla's own data folder is never where an attachment is saved, even
    /// when a project chooses it.
    #[tokio::test]
    async fn hyllas_data_folder_is_never_chosen() {
        let data = tempfile::tempdir().expect("data");
        let data_dir = std::fs::canonicalize(data.path()).expect("real");
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped"));
        let path = camino::Utf8PathBuf::from_path_buf(data_dir.join("work.db")).expect("utf8");
        let work = WorkGraph::open_at(&path, &cascade).await.expect("work");
        let (_root, repo) = repo();
        let settings = settings().await;
        let inside = data_dir.join("attachments");
        let err = attachment_place_choose(
            &work,
            &settings,
            &repo.display().to_string(),
            Some(&inside.display().to_string()),
        )
        .await
        .expect_err("refused");
        assert!(
            matches!(err, AttachmentSaveError::FolderRefused { .. }),
            "{err:?}"
        );
        assert_eq!(
            settings
                .attachment_folder_for(&repo.display().to_string())
                .await
                .expect("read"),
            None
        );
    }

    /// A folder whose own `.hylla` folder Hylla would refuse to save in, such
    /// as the home folder or Hylla's data folder, is no project: Hylla never
    /// offers it as where files go, so nothing is offered only to be refused.
    #[tokio::test]
    async fn a_folder_hylla_would_refuse_to_save_in_is_no_project() {
        let data = tempfile::tempdir().expect("data");
        let data_dir = std::fs::canonicalize(data.path()).expect("real");
        std::fs::create_dir_all(data_dir.join(".git")).expect("git");
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped"));
        let path = camino::Utf8PathBuf::from_path_buf(data_dir.join("work.db")).expect("utf8");
        let work = WorkGraph::open_at(&path, &cascade).await.expect("work");
        let settings = settings().await;
        let refused = attachment_place(&work, &settings, &data_dir)
            .await
            .expect_err("no project");
        assert!(
            matches!(&refused, AttachmentSaveError::NotAProjectFolder { dir, .. } if *dir == data_dir.display().to_string()),
            "{refused:?}"
        );
        let words = attachment_save_refusal(&refused);
        assert!(words.choose_project, "{words:?}");
        assert!(matches!(
            project_for(&work, &data_dir),
            Err(AttachmentSaveError::NotAProjectFolder { .. })
        ));
        let (_root, repo) = repo();
        assert_eq!(
            project_for(&work, &repo.join("src/deep")).expect("project"),
            repo.display().to_string()
        );
    }

    /// Choosing a folder in the project picker opens a loose folder, never
    /// one Hylla would refuse to save in: the home folder and Hylla's own data
    /// folder are refused even when chosen, and the open project stays.
    #[tokio::test]
    async fn the_home_folder_and_hyllas_data_folder_never_open_even_when_chosen() {
        let data = tempfile::tempdir().expect("data");
        let data_dir = std::fs::canonicalize(data.path()).expect("real");
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped"));
        let path = camino::Utf8PathBuf::from_path_buf(data_dir.join("work.db")).expect("utf8");
        let work = WorkGraph::open_at(&path, &cascade).await.expect("work");
        let settings = settings().await;
        let (_root, repo) = repo();
        open_project_set(&work, &settings, &repo, false)
            .await
            .expect("a repository opens");
        // The home folder the policy guards: `~/.hylla` is a hidden entry in it.
        let home = hylla_config::user_ssh_dir()
            .and_then(|ssh| ssh.parent().map(Path::to_path_buf))
            .expect("this account has a home folder");
        let home = std::fs::canonicalize(home).expect("real home");
        for refused in [&home, &data_dir] {
            let err = open_project_set(&work, &settings, refused, true)
                .await
                .expect_err("refused even when chosen");
            assert!(
                matches!(&err, AttachmentSaveError::NotAProjectFolder { dir, .. } if *dir == refused.display().to_string()),
                "{}: {err:?}",
                refused.display()
            );
            assert!(attachment_save_refusal(&err).choose_project, "{err:?}");
            assert_eq!(
                open_project(&work, &settings).await.expect("read").project,
                Some(repo.display().to_string()),
                "{}: a refusal leaves the open project as it was",
                refused.display()
            );
        }
    }

    /// A terminal moving folders opens a project only inside a git
    /// repository; a folder outside one opens only when the person chooses it
    /// in the project picker. A refusal leaves the open project as it was.
    #[tokio::test]
    async fn only_a_repository_opens_unless_the_person_chooses_the_folder() {
        let (_root, repo) = repo();
        let (work, settings) = (work().await, settings().await);
        let (open, _) = open_project_set(&work, &settings, &repo.join("src/deep"), false)
            .await
            .expect("a folder in a repository opens it");
        assert_eq!(open.project, Some(repo.display().to_string()));

        let loose = tempfile::tempdir().expect("loose");
        let loose = std::fs::canonicalize(loose.path()).expect("real");
        let refused = open_project_set(&work, &settings, &loose, false)
            .await
            .expect_err("a terminal in a folder outside any repository");
        assert!(
            matches!(&refused, AttachmentSaveError::NotInRepository { .. }),
            "{refused:?}"
        );
        let words = attachment_save_refusal(&refused);
        assert!(words.choose_project, "{words:?}");
        assert_eq!(
            open_project(&work, &settings).await.expect("read").project,
            Some(repo.display().to_string()),
            "a refusal leaves the open project as it was"
        );

        let (open, changed) = open_project_set(&work, &settings, &loose, true)
            .await
            .expect("chosen in the picker");
        assert_eq!(
            (open.project, changed),
            (Some(loose.display().to_string()), true)
        );
    }

    /// A folder Hylla cannot write in is never a project, whoever names it:
    /// `/`, and a folder made read-only.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_folder_hylla_cannot_write_in_is_never_a_project() {
        use std::os::unix::fs::PermissionsExt;

        let (work, settings) = (work().await, settings().await);
        for chosen in [false, true] {
            let refused = open_project_set(&work, &settings, Path::new("/"), chosen)
                .await
                .expect_err("/ is no project");
            assert!(
                matches!(&refused, AttachmentSaveError::NotWritable { dir, .. } if dir == "/"),
                "chosen {chosen}: {refused:?}"
            );
            assert!(attachment_save_refusal(&refused).choose_project);
        }

        let (_root, repo) = repo();
        std::fs::set_permissions(&repo, std::fs::Permissions::from_mode(0o555)).expect("read-only");
        let refused = open_project_set(&work, &settings, &repo.join("src"), false).await;
        let place = attachment_place(&work, &settings, &repo).await;
        std::fs::set_permissions(&repo, std::fs::Permissions::from_mode(0o755))
            .expect("writable again");
        assert!(
            matches!(&refused, Err(AttachmentSaveError::NotWritable { .. })),
            "{refused:?}"
        );
        assert!(
            matches!(&place, Err(AttachmentSaveError::NotWritable { .. })),
            "{place:?}"
        );
        assert_eq!(
            open_project(&work, &settings).await.expect("read").project,
            None
        );
        // Writable once its `.hylla` folder is, even below a read-only root:
        // that folder is where every file goes.
        std::fs::create_dir_all(repo.join(".hylla")).expect("own folder");
        std::fs::set_permissions(&repo, std::fs::Permissions::from_mode(0o555)).expect("read-only");
        let opened = open_project_set(&work, &settings, &repo, false).await;
        std::fs::set_permissions(&repo, std::fs::Permissions::from_mode(0o755))
            .expect("writable again");
        assert_eq!(
            opened.expect("its .hylla folder is writable").0.project,
            Some(repo.display().to_string())
        );
    }

    /// A project whose folder has gone, as one moved away while it was open,
    /// asks the person for a project rather than ending at a refusal.
    #[tokio::test]
    async fn a_project_folder_that_has_gone_asks_for_a_project() {
        let (root, repo) = repo();
        let (work, settings) = (work().await, settings().await);
        std::fs::remove_dir_all(&repo).expect("the project goes");
        let refused = attachment_place(&work, &settings, &repo)
            .await
            .expect_err("gone");
        assert!(
            matches!(refused, AttachmentSaveError::NotAFolder { .. }),
            "{refused:?}"
        );
        assert!(attachment_save_refusal(&refused).choose_project);
        drop(root);
    }

    /// A file larger than one part arrives whole only in order; a part out
    /// of order, or for another file, is refused and releases what was held.
    #[tokio::test]
    async fn parts_join_in_order_into_exactly_the_bytes_sent() {
        let (_root, repo) = repo();
        let (work, settings, uploads) = (work().await, settings().await, Uploads::default());
        let bytes: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        let total = bytes.len() as u64;
        let step = uploads
            .part(
                &work,
                &settings,
                part(&repo, "data.bin", 0, total),
                &bytes[..2048],
            )
            .await
            .expect("first");
        assert_eq!(step, UploadStep::Receiving { received: 2048 });
        assert!(
            !repo.join(".hylla/attachments/data.bin").exists(),
            "not saved half way"
        );
        let step = uploads
            .part(
                &work,
                &settings,
                part(&repo, "data.bin", 2048, total),
                &bytes[2048..4096],
            )
            .await
            .expect("second");
        assert_eq!(step, UploadStep::Receiving { received: 4096 });
        let UploadStep::Saved { saved } = uploads
            .part(
                &work,
                &settings,
                part(&repo, "data.bin", 4096, total),
                &bytes[4096..],
            )
            .await
            .expect("last")
        else {
            panic!("the last part saves");
        };
        assert_eq!(std::fs::read(&saved.path).expect("read"), bytes);
        assert_eq!(uploads.held(), 0);

        // Out of order: refused, and the file must start again.
        uploads
            .part(
                &work,
                &settings,
                part(&repo, "data.bin", 0, total),
                &bytes[..2048],
            )
            .await
            .expect("first");
        let err = uploads
            .part(
                &work,
                &settings,
                part(&repo, "data.bin", 4096, total),
                &bytes[4096..],
            )
            .await
            .expect_err("skipped a part");
        assert!(matches!(err, AttachmentSaveError::Upload { .. }), "{err:?}");
        assert_eq!(uploads.held(), 0);
        let err = uploads
            .part(
                &work,
                &settings,
                part(&repo, "data.bin", 2048, total),
                &bytes[2048..4096],
            )
            .await
            .expect_err("nothing held now");
        assert!(matches!(err, AttachmentSaveError::Upload { .. }), "{err:?}");

        // A part naming another file is refused.
        uploads
            .part(
                &work,
                &settings,
                part(&repo, "data.bin", 0, total),
                &bytes[..2048],
            )
            .await
            .expect("first");
        let err = uploads
            .part(
                &work,
                &settings,
                part(&repo, "other.bin", 2048, total),
                &bytes[2048..4096],
            )
            .await
            .expect_err("another file");
        assert!(matches!(err, AttachmentSaveError::Upload { .. }), "{err:?}");
        assert_eq!(uploads.held(), 0);
        assert_eq!(
            files_under(&repo),
            vec![repo.join(".hylla/attachments/data.bin")],
            "only the whole file was ever saved"
        );
    }

    /// A file dropped from elsewhere on the computer is copied in as a new
    /// attachment, the original untouched; a source no attachment may come
    /// from, such as an env file, is refused and nothing is saved.
    #[tokio::test]
    async fn a_dropped_file_is_copied_in_and_a_secret_is_refused() {
        let (_root, repo) = repo();
        let (work, settings) = (work().await, settings().await);
        let outside = tempfile::tempdir().expect("outside");
        let source = outside.path().join("diagram.png");
        std::fs::write(&source, b"\x89PNG\r\n\x1a\ndrawn").expect("source");
        let saved = copy_in(
            &work,
            &settings,
            &repo.display().to_string(),
            source.to_str().expect("utf8"),
        )
        .await
        .expect("copied");
        assert_eq!(
            saved.path,
            repo.join(".hylla/attachments/diagram.png")
                .display()
                .to_string()
        );
        assert_eq!(
            std::fs::read(&saved.path).expect("copy"),
            b"\x89PNG\r\n\x1a\ndrawn"
        );
        assert_eq!(
            std::fs::read(&source).expect("original"),
            b"\x89PNG\r\n\x1a\ndrawn"
        );

        let secret = outside.path().join(".env");
        std::fs::write(&secret, b"TOKEN=1").expect("secret");
        let err = copy_in(
            &work,
            &settings,
            &repo.display().to_string(),
            secret.to_str().expect("utf8"),
        )
        .await
        .expect_err("an env file");
        assert!(
            matches!(
                err,
                AttachmentSaveError::Work(WorkError::AttachmentPath { .. })
            ),
            "{err:?}"
        );
        assert_eq!(
            files_under(&repo),
            vec![repo.join(".hylla/attachments/diagram.png")]
        );
    }

    /// A saved file attaches to the card, or to a node on it, as a reference
    /// carrying the saved file's hash; a node on another card is refused
    /// before anything is written.
    #[tokio::test]
    async fn a_saved_file_attaches_to_the_card_or_a_node_on_it() {
        let (_root, repo) = repo();
        let (work, settings, uploads) = (work().await, settings().await, Uploads::default());
        let cols = hylla_work::DeclaredColumns::new(["todo"]).expect("cols");
        let author = Author::new("developer").expect("author");
        let card = |key: &str| hylla_work::NewCard {
            key: key.to_owned(),
            author: author.clone(),
            title: key.to_owned(),
            column: "todo".to_owned(),
            body: String::new(),
            to: Vec::new(),
        };
        let mine = work.create_card(card("mine"), &cols).await.expect("card");
        let other = work.create_card(card("other"), &cols).await.expect("card");
        let comment = work
            .create(
                hylla_work::NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: "c".to_owned(),
                    author: author.clone(),
                    body: "see".to_owned(),
                    to: Vec::new(),
                },
                &[(hylla_work::WorkEdgeKind::On, other.id.clone())],
            )
            .await
            .expect("comment");
        let saved = whole(
            &uploads,
            &work,
            &settings,
            &repo,
            "shot.png",
            b"\x89PNG\r\n\x1a\nA",
        )
        .await
        .expect("saved");

        let on_card = card_attach(
            &work,
            &settings,
            &author,
            mine.id.as_str(),
            None,
            vec![saved.path.clone()],
        )
        .await
        .expect("attach");
        assert_eq!(on_card.len(), 1);
        assert_eq!(
            (
                on_card[0].sha256.as_str(),
                on_card[0].size,
                on_card[0].file_name.as_str()
            ),
            (saved.sha256.as_str(), saved.size, "shot.png")
        );

        let err = card_attach(
            &work,
            &settings,
            &author,
            mine.id.as_str(),
            Some(comment.id.as_str()),
            vec![saved.path.clone()],
        )
        .await
        .expect_err("a node on another card");
        assert!(
            matches!(err, AttachmentSaveError::TargetNotOnCard { .. }),
            "{err:?}"
        );
        let err = card_attach(
            &work,
            &settings,
            &author,
            comment.id.as_str(),
            None,
            vec![saved.path],
        )
        .await
        .expect_err("not a card");
        assert!(
            matches!(err, AttachmentSaveError::NotACard { .. }),
            "{err:?}"
        );
        let head = work.head().await.expect("head");
        assert_eq!(head.attachments_of(&comment.id).expect("read").len(), 0);
    }

    /// DL-534 item 1: a file the person adds themselves opens with no
    /// question, and its bytes read at once; a file an agent links, straight
    /// to the work graph, is still asked about before any byte is read.
    #[tokio::test]
    async fn a_file_the_person_adds_is_trusted_and_an_agents_is_asked_about() {
        let (_root, repo) = repo();
        let (work, settings, uploads) = (work().await, settings().await, Uploads::default());
        let cols = hylla_work::DeclaredColumns::new(["todo"]).expect("cols");
        let person = Author::new("developer").expect("author");
        let card = work
            .create_card(
                hylla_work::NewCard {
                    key: "k".to_owned(),
                    author: person.clone(),
                    title: "Shots".to_owned(),
                    column: "todo".to_owned(),
                    body: String::new(),
                    to: Vec::new(),
                },
                &cols,
            )
            .await
            .expect("card");
        let save = |name: &'static str, bytes: &'static [u8]| {
            whole(&uploads, &work, &settings, &repo, name, bytes)
        };
        let mine = save("mine.png", b"\x89PNG\r\n\x1a\nmine")
            .await
            .expect("saved");
        let theirs = save("theirs.png", b"\x89PNG\r\n\x1a\ntheirs")
            .await
            .expect("saved");

        let added = card_attach(
            &work,
            &settings,
            &person,
            card.id.as_str(),
            None,
            vec![mine.path.clone()],
        )
        .await
        .expect("attach");
        let id = added[0].attachment_id.as_str();
        let facts = crate::work_board::attachment_trust(&work, &settings, id)
            .await
            .expect("facts");
        assert_eq!(facts.state, "trusted");
        let (_, bytes) = crate::work_board::attachment_read(&work, &settings, id)
            .await
            .expect("read with no question asked");
        assert_eq!(bytes, b"\x89PNG\r\n\x1a\nmine");

        let policy = work.attach_policy(AttachPolicy::new(
            settings
                .attachment_limits()
                .await
                .expect("limits")
                .expect("declared")
                .max_bytes,
        ));
        let file = AttachmentFile::probe(Path::new(&theirs.path), None, &policy).expect("probe");
        let agent = Author::new("research-agent").expect("agent");
        let linked = work.attach(&card.id, agent, file).await.expect("link");
        let facts = crate::work_board::attachment_trust(&work, &settings, linked.id.as_str())
            .await
            .expect("facts");
        assert_eq!(facts.state, "unknown");
        assert!(matches!(
            crate::work_board::attachment_read(&work, &settings, linked.id.as_str()).await,
            Err(KanbanBoardError::AttachmentUntrusted(_))
        ));
        // The person attaching their own file trusted that file only, never
        // the folder it was saved in.
        assert_eq!(
            settings.trust_check(&theirs.path).await.expect("check"),
            hylla_settings::TrustDecision::Unknown
        );

        // DL-677 item 3: once the repo is a trusted folder, the agent's file in
        // it opens with no question (DL-473: attachments live in the repo).
        settings
            .trust_set(
                repo.to_str().expect("utf8"),
                hylla_settings::TrustKind::Repo,
                hylla_settings::TrustDecision::Trusted,
            )
            .await
            .expect("trust the repo");
        let facts = crate::work_board::attachment_trust(&work, &settings, linked.id.as_str())
            .await
            .expect("facts");
        assert_eq!(facts.state, "trusted");
        let (_, bytes) = crate::work_board::attachment_read(&work, &settings, linked.id.as_str())
            .await
            .expect("an agent's file in a trusted repo opens without asking");
        assert_eq!(bytes, b"\x89PNG\r\n\x1a\ntheirs");
    }

    /// DL-680 item 2: a folder marked "don't trust" beats an older per-file
    /// "trusted" answer for a file in it, and the file is not read; the
    /// person's own attach in that folder still opens (DL-534).
    #[tokio::test]
    async fn a_denied_folder_holds_back_an_old_answer_but_not_the_persons_attach() {
        let (_root, repo) = repo();
        let (work, settings, uploads) = (work().await, settings().await, Uploads::default());
        let cols = hylla_work::DeclaredColumns::new(["todo"]).expect("cols");
        let person = Author::new("developer").expect("author");
        let card = work
            .create_card(
                hylla_work::NewCard {
                    key: "k".to_owned(),
                    author: person.clone(),
                    title: "Shots".to_owned(),
                    column: "todo".to_owned(),
                    body: String::new(),
                    to: Vec::new(),
                },
                &cols,
            )
            .await
            .expect("card");
        let save = |name: &'static str, bytes: &'static [u8]| {
            whole(&uploads, &work, &settings, &repo, name, bytes)
        };
        let mine = save("mine.png", b"\x89PNG\r\n\x1a\nmine")
            .await
            .expect("saved");
        let theirs = save("theirs.png", b"\x89PNG\r\n\x1a\ntheirs")
            .await
            .expect("saved");
        let folder = Path::new(&theirs.path)
            .parent()
            .expect("a folder")
            .to_str()
            .expect("utf8")
            .to_owned();
        assert_eq!(
            Path::new(&mine.path).parent(),
            Some(Path::new(&folder)),
            "both files in one folder, or this proves nothing"
        );

        // An agent links a file; an older build kept a per-file "trusted"
        // answer about it, which opens it while no folder says otherwise.
        let policy = work.attach_policy(AttachPolicy::new(
            settings
                .attachment_limits()
                .await
                .expect("limits")
                .expect("declared")
                .max_bytes,
        ));
        let file = AttachmentFile::probe(Path::new(&theirs.path), None, &policy).expect("probe");
        let agent = Author::new("research-agent").expect("agent");
        let linked = work
            .attach(&card.id, agent, file.clone())
            .await
            .expect("link");
        settings
            .file_trust_set(
                file.path(),
                file.sha256(),
                hylla_settings::TrustDecision::Trusted,
            )
            .await
            .expect("old answer");
        let state = |id: String| {
            let (work, settings) = (&work, &settings);
            async move {
                crate::work_board::attachment_trust(work, settings, &id)
                    .await
                    .expect("facts")
                    .state
            }
        };
        assert_eq!(state(linked.id.as_str().to_owned()).await, "trusted");

        // The person attaches their own file in the same folder.
        let added = card_attach(
            &work,
            &settings,
            &person,
            card.id.as_str(),
            None,
            vec![mine.path.clone()],
        )
        .await
        .expect("attach");
        let own = added[0].attachment_id.clone();

        // The folder is marked "don't trust".
        settings
            .trust_set(
                &folder,
                hylla_settings::TrustKind::Dir,
                hylla_settings::TrustDecision::Denied,
            )
            .await
            .expect("deny the folder");
        assert_eq!(state(linked.id.as_str().to_owned()).await, "denied");
        assert!(matches!(
            crate::work_board::attachment_read(&work, &settings, linked.id.as_str()).await,
            Err(KanbanBoardError::AttachmentUntrusted(_))
        ));
        assert_eq!(state(own.clone()).await, "trusted");
        let (_, bytes) = crate::work_board::attachment_read(&work, &settings, &own)
            .await
            .expect("the person's own file opens under a denied folder");
        assert_eq!(bytes, b"\x89PNG\r\n\x1a\nmine");
    }
}
