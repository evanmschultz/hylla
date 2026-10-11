//! Where a new attachment is saved: a declared default folder inside a
//! project's git repository ([`ATTACHMENT_FOLDER_DEFAULT_KEY`]), and the
//! folder one project chose for itself ([`attachment_folder_key`]).
//!
//! A project is named by the absolute path of its root folder. The default is
//! shipped as seeded, editable data (`seed/attachment_folders.json`), because
//! only the user knows where their files belong; a project's own choice is a
//! row of its own, so choosing for one project never rewrites another's.

use std::path::{Component, Path};

use serde::{Deserialize, Serialize};

use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{SettingsDb, SettingsError};

/// The `settings` key holding [`AttachmentFolderDefault`].
pub const ATTACHMENT_FOLDER_DEFAULT_KEY: &str = "board.attachment_folder_default";

/// The prefix of every project's own attachments-folder row; the project's
/// root path follows it.
pub const ATTACHMENT_FOLDER_PROJECT_PREFIX: &str = "board.attachment_folder:";

/// The `settings` key holding the project the desktop has open: the one a
/// new file is saved into on every surface, the phone and agents included,
/// and the one the desktop opens with again after a restart.
pub const OPEN_PROJECT_KEY: &str = "board.open_project";

const SEED_ATTACHMENT_FOLDER_DEFAULT: &str = include_str!("../seed/attachment_folders.json");

/// The folder, inside a project's git repository, that a project with no
/// folder of its own saves new attachments in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttachmentFolderDefault {
    /// Relative to the repository's root, and never above it.
    pub in_repo: String,
}

impl AttachmentFolderDefault {
    /// Refuses a folder that would put a file outside the repository: an
    /// absolute path, a `..`, or nothing at all.
    ///
    /// # Errors
    /// [`SettingsError::InvalidAttachmentFolder`] naming `in_repo`.
    pub fn validate(&self) -> Result<(), SettingsError> {
        let refuse = |reason| SettingsError::InvalidAttachmentFolder {
            field: "in_repo",
            value: self.in_repo.clone(),
            reason,
        };
        let path = Path::new(&self.in_repo);
        if path.is_absolute() || path.has_root() {
            return Err(refuse("it must be relative to the repository's root"));
        }
        let mut named = false;
        for part in path.components() {
            match part {
                Component::Normal(_) => named = true,
                Component::CurDir => {}
                _ => return Err(refuse("it must stay inside the repository")),
            }
        }
        if !named {
            return Err(refuse("it must name a folder"));
        }
        Ok(())
    }
}

/// One project's own folder, as its row stores it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectFolder {
    folder: String,
}

/// The `settings` key of `project`'s own attachments folder.
#[must_use]
pub fn attachment_folder_key(project: &str) -> String {
    format!("{ATTACHMENT_FOLDER_PROJECT_PREFIX}{project}")
}

/// An absolute path with no `..` in it, or why not.
fn absolute(field: &'static str, value: &str) -> Result<(), SettingsError> {
    let refuse = |reason| SettingsError::InvalidAttachmentFolder {
        field,
        value: value.to_owned(),
        reason,
    };
    let path = Path::new(value);
    if !path.is_absolute() {
        return Err(refuse("it must be an absolute path"));
    }
    if path.components().any(|c| c == Component::ParentDir) {
        return Err(refuse("it must not contain `..`"));
    }
    Ok(())
}

/// The shipped default, parsed; a malformed seed is a build defect surfaced as
/// a typed error.
///
/// # Errors
/// [`SettingsError::Json`] when the shipped seed does not parse, or
/// [`SettingsError::InvalidAttachmentFolder`] when it names no folder inside a
/// repository.
pub fn shipped_attachment_folder_default() -> Result<AttachmentFolderDefault, SettingsError> {
    let shipped: AttachmentFolderDefault = serde_json::from_str(SEED_ATTACHMENT_FOLDER_DEFAULT)?;
    shipped.validate()?;
    Ok(shipped)
}

impl SettingsDb {
    /// Writes the shipped default unless it was seeded before, so a user's
    /// edit or removal survives every later open. Returns the count inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_attachment_folder(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_attachment_folder_default()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: ATTACHMENT_FOLDER_DEFAULT_KEY.to_owned(),
                params: vec![
                    crate::db::Value::Text(ATTACHMENT_FOLDER_DEFAULT_KEY.to_owned()),
                    crate::db::Value::Text(value),
                    crate::db::Value::Text(now.clone()),
                ],
            }],
            &now,
        )
        .await
    }

    /// The declared default; `None` when the row is absent, which a caller
    /// that must save a file refuses rather than defaults.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that is not a valid
    /// [`AttachmentFolderDefault`]; driver failures otherwise.
    pub async fn attachment_folder_default(
        &self,
    ) -> Result<Option<AttachmentFolderDefault>, SettingsError> {
        let corrupt = |e: &dyn std::fmt::Display| {
            SettingsError::CorruptRow(format!("settings `{ATTACHMENT_FOLDER_DEFAULT_KEY}`: {e}"))
        };
        let Some(entry) = self.setting_get(ATTACHMENT_FOLDER_DEFAULT_KEY).await? else {
            return Ok(None);
        };
        let declared: AttachmentFolderDefault =
            serde_json::from_value(entry.value).map_err(|e| corrupt(&e))?;
        declared.validate().map_err(|e| corrupt(&e))?;
        Ok(Some(declared))
    }

    /// Declares the default, replacing any earlier one.
    ///
    /// # Errors
    /// [`SettingsError::InvalidAttachmentFolder`] before any write, or
    /// serialization, timestamp, or driver failures.
    pub async fn attachment_folder_default_set(
        &self,
        declared: &AttachmentFolderDefault,
    ) -> Result<(), SettingsError> {
        declared.validate()?;
        self.setting_set(
            ATTACHMENT_FOLDER_DEFAULT_KEY,
            &serde_json::to_value(declared)?,
        )
        .await
    }

    /// The folder `project` chose for itself; `None` when it chose none.
    ///
    /// # Errors
    /// [`SettingsError::InvalidAttachmentFolder`] for a project that is not an
    /// absolute path; [`SettingsError::CorruptRow`] for a row that is not an
    /// absolute folder; driver failures otherwise.
    pub async fn attachment_folder_for(
        &self,
        project: &str,
    ) -> Result<Option<String>, SettingsError> {
        absolute("project", project)?;
        let key = attachment_folder_key(project);
        let Some(entry) = self.setting_get(&key).await? else {
            return Ok(None);
        };
        let corrupt =
            |e: &dyn std::fmt::Display| SettingsError::CorruptRow(format!("settings `{key}`: {e}"));
        let row: ProjectFolder = serde_json::from_value(entry.value).map_err(|e| corrupt(&e))?;
        absolute("folder", &row.folder).map_err(|e| corrupt(&e))?;
        Ok(Some(row.folder))
    }

    /// Records `folder` as where `project` saves new attachments; `None`
    /// removes the choice, so the project follows the default again.
    ///
    /// # Errors
    /// [`SettingsError::InvalidAttachmentFolder`] before any write, or
    /// serialization, timestamp, or driver failures.
    pub async fn attachment_folder_for_set(
        &self,
        project: &str,
        folder: Option<&str>,
    ) -> Result<(), SettingsError> {
        absolute("project", project)?;
        let key = attachment_folder_key(project);
        match folder {
            Some(folder) => {
                absolute("folder", folder)?;
                let row = ProjectFolder {
                    folder: folder.to_owned(),
                };
                self.setting_set(&key, &serde_json::to_value(row)?).await
            }
            None => self.setting_delete(&key).await.map(|_| ()),
        }
    }

    /// The project the desktop has open, by its root; `None` when none is.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that is not an absolute
    /// folder; driver failures otherwise.
    pub async fn open_project(&self) -> Result<Option<String>, SettingsError> {
        let Some(entry) = self.setting_get(OPEN_PROJECT_KEY).await? else {
            return Ok(None);
        };
        let corrupt = |e: &dyn std::fmt::Display| {
            SettingsError::CorruptRow(format!("settings `{OPEN_PROJECT_KEY}`: {e}"))
        };
        let row: OpenProject = serde_json::from_value(entry.value).map_err(|e| corrupt(&e))?;
        absolute("project", &row.project).map_err(|e| corrupt(&e))?;
        Ok(Some(row.project))
    }

    /// Records `project` as the one the desktop has open; `None` records that
    /// none is.
    ///
    /// # Errors
    /// [`SettingsError::InvalidAttachmentFolder`] before any write, or
    /// serialization, timestamp, or driver failures.
    pub async fn open_project_set(&self, project: Option<&str>) -> Result<(), SettingsError> {
        match project {
            Some(project) => {
                absolute("project", project)?;
                let row = OpenProject {
                    project: project.to_owned(),
                };
                self.setting_set(OPEN_PROJECT_KEY, &serde_json::to_value(row)?)
                    .await
            }
            None => self.setting_delete(OPEN_PROJECT_KEY).await.map(|_| ()),
        }
    }
}

/// The open project, as its row stores it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenProject {
    project: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fresh_seed_declares_the_repo_folder_and_reseed_keeps_an_edit() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(db.attachment_folder_default().await.expect("read"), None);
        assert_eq!(db.seed_default_attachment_folder().await.expect("seed"), 1);
        assert_eq!(
            db.attachment_folder_default().await.expect("read"),
            Some(AttachmentFolderDefault {
                in_repo: ".hylla/attachments".to_owned()
            })
        );
        let edited = AttachmentFolderDefault {
            in_repo: "docs/files".to_owned(),
        };
        db.attachment_folder_default_set(&edited)
            .await
            .expect("edit");
        assert_eq!(
            db.seed_default_attachment_folder().await.expect("reseed"),
            0
        );
        assert_eq!(
            db.attachment_folder_default().await.expect("read"),
            Some(edited)
        );
    }

    /// A default that would put a file outside the repository is refused
    /// before it is stored, and one written behind the store's back is
    /// corrupt, never followed.
    #[tokio::test]
    async fn a_default_outside_the_repository_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for bad in ["/tmp/files", "../files", "a/../../b", "", "."] {
            let err = db
                .attachment_folder_default_set(&AttachmentFolderDefault {
                    in_repo: bad.to_owned(),
                })
                .await
                .expect_err(bad);
            assert!(
                matches!(
                    err,
                    SettingsError::InvalidAttachmentFolder {
                        field: "in_repo",
                        ..
                    }
                ),
                "{bad:?}: {err:?}"
            );
            assert!(err.is_declaration_refusal());
        }
        assert_eq!(db.attachment_folder_default().await.expect("read"), None);
        db.setting_set(
            ATTACHMENT_FOLDER_DEFAULT_KEY,
            &serde_json::json!({"in_repo": "../out"}),
        )
        .await
        .expect("write");
        let err = db.attachment_folder_default().await.expect_err("corrupt");
        assert!(matches!(err, SettingsError::CorruptRow(_)), "{err:?}");
    }

    /// Each project keeps its own choice; clearing one leaves the other.
    #[tokio::test]
    async fn each_project_keeps_its_own_folder() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(db.attachment_folder_for("/work/a").await.expect("a"), None);
        db.attachment_folder_for_set("/work/a", Some("/files/a"))
            .await
            .expect("a");
        db.attachment_folder_for_set("/work/b", Some("/files/b"))
            .await
            .expect("b");
        assert_eq!(
            db.attachment_folder_for("/work/a")
                .await
                .expect("a")
                .as_deref(),
            Some("/files/a")
        );
        db.attachment_folder_for_set("/work/a", None)
            .await
            .expect("clear");
        assert_eq!(db.attachment_folder_for("/work/a").await.expect("a"), None);
        assert_eq!(
            db.attachment_folder_for("/work/b")
                .await
                .expect("b")
                .as_deref(),
            Some("/files/b")
        );
    }

    #[tokio::test]
    async fn a_relative_project_or_folder_is_refused_before_any_write() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for (project, folder, field) in [
            ("work/a", "/files", "project"),
            ("/work/a", "files", "folder"),
            ("/work/a", "/files/../etc", "folder"),
        ] {
            let err = db
                .attachment_folder_for_set(project, Some(folder))
                .await
                .expect_err("refused");
            assert!(
                matches!(&err, SettingsError::InvalidAttachmentFolder { field: f, .. } if *f == field),
                "{project} {folder}: {err:?}"
            );
        }
        assert_eq!(
            db.attachment_folder_for("/work/a").await.expect("read"),
            None
        );
    }

    /// The open project is one row: set, replaced, cleared; a relative path
    /// is refused before any write, and one written behind the store's back
    /// is corrupt, never followed.
    #[tokio::test]
    async fn the_open_project_is_one_absolute_row() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(db.open_project().await.expect("read"), None);
        db.open_project_set(Some("/work/a")).await.expect("a");
        db.open_project_set(Some("/work/b")).await.expect("b");
        assert_eq!(
            db.open_project().await.expect("read").as_deref(),
            Some("/work/b")
        );
        for bad in ["work/a", "/work/../etc"] {
            let err = db.open_project_set(Some(bad)).await.expect_err(bad);
            assert!(
                matches!(
                    err,
                    SettingsError::InvalidAttachmentFolder {
                        field: "project",
                        ..
                    }
                ),
                "{bad:?}: {err:?}"
            );
        }
        assert_eq!(
            db.open_project().await.expect("read").as_deref(),
            Some("/work/b")
        );
        db.open_project_set(None).await.expect("clear");
        assert_eq!(db.open_project().await.expect("read"), None);
        db.setting_set(OPEN_PROJECT_KEY, &serde_json::json!({"project": "rel"}))
            .await
            .expect("write");
        assert!(matches!(
            db.open_project().await,
            Err(SettingsError::CorruptRow(_))
        ));
    }

    #[test]
    fn the_shipped_default_is_inside_the_repository() {
        assert_eq!(
            shipped_attachment_folder_default().expect("parses").in_repo,
            ".hylla/attachments"
        );
    }
}
