//! Start rows by the settings key that names them, `start_components/<name>` and
//! `start_profiles/<name>`: listed, deleted one at a time, and forgotten one project at a time,
//! as `hylla settings` asks for them.
//!
//! A delete keeps every launch able to find what it names. It refuses a profile an agent type
//! starts with, a component a profile names, and a row Hylla ships, whose way back to the shipped
//! row is a reset. A project's row of a name the user's rows also hold may go: the user's row then
//! stands for the project again.

use serde_json::Value as Json;
use thiserror::Error;

use super::declaration::{Row, declared, declared_profile, row_name};
use super::{
    ProjectRowsForgotten, START_COMPONENT_KEY_PREFIX, START_COMPONENT_SEED_SET,
    START_PROFILE_KEY_PREFIX, START_PROFILE_SEED_SET, StartRowsError, component_present,
    delete_component_in, profile_present, remove_profile, screen_stored, settings_key_shown,
};
use crate::agent_types::agent_types_naming_profile;
use crate::db::{Query, Transaction, TransactionBehavior, Value};
use crate::key_shape::key_like;
use crate::retry::{begin_with_lock_retry, commit_with_lock_retry};
use crate::seed::{seed_record, shipped_row_id};
use crate::{ProfileName, SealDriverError, SettingsDb, SettingsError};

/// What a refused message shows for a project key that looks like a key value.
const PROJECT_NOT_SHOWN: &str = "<the project key given>";

/// One start row by its settings key, with its declaration as `hylla settings get` prints it.
#[derive(Debug, Clone, PartialEq)]
pub struct StartRowDeclared {
    /// `start_components/<name>` or `start_profiles/<name>`, with a fixed label for the name
    /// when the stored name looks like a key value.
    pub key: String,
    /// The row's declaration, in the shape `hylla settings set` takes.
    pub declaration: Json,
}

/// Why a delete or a forget of start rows was refused. Nothing is written then.
#[derive(Debug, Error)]
pub enum StartRowDeleteError {
    /// Agent types start with the profile the delete targets.
    #[error(
        "start profile {:?} is the start profile of {}; give them another start profile first",
        .profile.as_str(),
        naming_types(.types, .project_types)
    )]
    NamedByTypes {
        /// The profile the delete targeted.
        profile: ProfileName,
        /// Every agent type whose own start profile it is, ascending.
        types: Vec<String>,
        /// Every agent type a project starts with it, by project and type name, ascending.
        project_types: Vec<(String, String)>,
    },
    /// The row is one Hylla ships.
    #[error(
        "{id} is a row Hylla ships, so it is not deleted; to undo your edits to it, run \
         `hylla settings reset {id}`"
    )]
    Shipped {
        /// `<set>/<name>`, as [`shipped_row_id`] spells it.
        id: String,
    },
    /// A forget named a project that keeps no start rows.
    #[error("the project {project} keeps no start rows; nothing was removed")]
    NoProjectRows {
        /// The project's key as given, or a fixed label when it looks like a key value.
        project: String,
    },
    /// A refusal of the start rows store: a name that is no row name, a component a profile
    /// names, or a storage failure.
    #[error(transparent)]
    Rows(#[from] StartRowsError),
}

impl From<SettingsError> for StartRowDeleteError {
    fn from(e: SettingsError) -> Self {
        Self::Rows(StartRowsError::Storage(e))
    }
}

/// The agent types a refused profile delete names: each type's own choice, then each project's.
fn naming_types(types: &[String], project_types: &[(String, String)]) -> String {
    let mut parts = Vec::new();
    if !types.is_empty() {
        let quoted: Vec<String> = types.iter().map(|t| format!("{t:?}")).collect();
        parts.push(format!("agent types {}", quoted.join(", ")));
    }
    for (project, agent_type) in project_types {
        parts.push(format!("agent type {agent_type:?} in project {project}"));
    }
    parts.join(" and ")
}

impl ProjectRowsForgotten {
    /// Every row removed, of each kind.
    #[must_use]
    pub fn rows(&self) -> u64 {
        self.components
            .saturating_add(self.profiles)
            .saturating_add(self.type_profiles)
    }
}

/// Every `(project, type name)` whose project starts the agent type with `profile` from its own
/// choice, read in the caller's transaction. With `project`, that project's alone; without, each
/// project that keeps no profile of that name, so the user's row is the one it reads.
fn project_types_naming(
    tx: &Transaction,
    project: Option<&str>,
    profile: &ProfileName,
) -> Result<Vec<(String, String)>, SettingsError> {
    let sql = "SELECT p.project, t.name FROM project_type_profiles p
               JOIN agent_types t ON t.uuid = p.agent_type
               WHERE p.profile = ?1 AND CASE WHEN ?2 IS NULL
                   THEN NOT EXISTS (SELECT 1 FROM project_start_profiles s
                                    WHERE s.project = p.project AND s.name = p.profile)
                   ELSE p.project = ?2 END
               ORDER BY p.project, t.name";
    let project = project.map_or(Value::Null, |p| Value::Text(p.to_owned()));
    tx.query(sql, [Value::Text(profile.as_str().to_owned()), project])
        .seal()?
        .map(|row| -> Result<(String, String), SettingsError> {
            Ok((row.get::<String>(0).seal()?, row.get::<String>(1).seal()?))
        })
        .collect()
}

/// Every agent type whose own start profile is `profile` and that the project `project` does
/// not give a choice of its own, read in the caller's transaction.
fn types_naming_in(
    tx: &Transaction,
    project: &str,
    profile: &ProfileName,
) -> Result<Vec<String>, SettingsError> {
    tx.query(
        "SELECT t.name FROM agent_types t
         WHERE t.profile = ?2 AND NOT EXISTS (SELECT 1 FROM project_type_profiles p
                                              WHERE p.project = ?1 AND p.agent_type = t.uuid)
         ORDER BY t.name",
        [
            Value::Text(project.to_owned()),
            Value::Text(profile.as_str().to_owned()),
        ],
    )
    .seal()?
    .map(|row| row.get::<String>(0).seal())
    .collect()
}

/// Refuses the delete of `profile` when any agent type starts with it.
fn refuse_named(
    profile: ProfileName,
    types: Vec<String>,
    project_types: Vec<(String, String)>,
) -> Result<(), StartRowDeleteError> {
    if types.is_empty() && project_types.is_empty() {
        return Ok(());
    }
    let shown = std::iter::once(profile.as_str())
        .chain(types.iter().map(String::as_str))
        .chain(project_types.iter().map(|(_, t)| t.as_str()));
    screen_stored(shown)?;
    Err(StartRowDeleteError::NamedByTypes {
        profile,
        types,
        project_types,
    })
}

/// Refuses the delete of the user's row `name` of `set` while Hylla records it as shipped.
fn refuse_shipped(
    tx: &Transaction,
    set: &str,
    name: &ProfileName,
) -> Result<(), StartRowDeleteError> {
    if seed_record(tx, set, name.as_str())?.is_some() {
        return Err(StartRowDeleteError::Shipped {
            id: shipped_row_id(set, name.as_str()),
        });
    }
    Ok(())
}

/// Whether the project `project` keeps a profile named `name`, read in the caller's transaction.
fn project_profile_present(
    tx: &Transaction,
    project: &str,
    name: &ProfileName,
) -> Result<bool, SettingsError> {
    let mut rows = tx
        .query(
            "SELECT 1 FROM project_start_profiles WHERE project = ?1 AND name = ?2",
            [
                Value::Text(project.to_owned()),
                Value::Text(name.as_str().to_owned()),
            ],
        )
        .seal()?;
    Ok(rows.next().is_some())
}

/// The settings key of a row of kind `row` named `name`, with a fixed label for a key-like name.
fn shown_key(row: Row, name: &ProfileName) -> String {
    let prefix = match row {
        Row::Component => START_COMPONENT_KEY_PREFIX,
        Row::Profile => START_PROFILE_KEY_PREFIX,
    };
    settings_key_shown(&format!("{prefix}{}", name.as_str())).to_owned()
}

impl SettingsDb {
    /// Every start component, then every start profile, of the user's rows, or with `project`
    /// of that project's own rows, each ascending by name, by its settings key and declaration.
    ///
    /// # Errors
    /// Contention past the budget, reconstruction, or driver failures.
    pub async fn start_rows_declared(
        &self,
        project: Option<&str>,
    ) -> Result<Vec<StartRowDeclared>, SettingsError> {
        let (components, profiles) = match project {
            None => (
                self.start_component_list(None).await?.items,
                self.start_profile_list(None).await?.items,
            ),
            Some(project) => (
                self.project_start_component_list(project, None)
                    .await?
                    .items,
                self.project_start_profile_list(project, None).await?.items,
            ),
        };
        let components = components.into_iter().map(|c| StartRowDeclared {
            key: shown_key(Row::Component, &c.name),
            declaration: declared(&c.words),
        });
        let profiles = profiles.iter().map(|p| StartRowDeclared {
            key: shown_key(Row::Profile, &p.name),
            declaration: declared_profile(p),
        });
        Ok(components.chain(profiles).collect())
    }

    /// Deletes the start component `name` of the user's rows, or with `project` of that
    /// project's own rows; `Ok(false)` when none was stored there. A component a profile names
    /// is refused, as [`Self::start_component_delete`] and
    /// [`Self::project_start_component_delete`] refuse it, and so is one of the user's rows that
    /// Hylla ships.
    ///
    /// # Errors
    /// [`StartRowsError::KeyLikeName`] or [`StartRowsError::Declaration`] for a name that is no
    /// component name; [`StartRowsError::NamedByProfiles`] or [`StartRowsError::BreaksProfile`]
    /// inside [`StartRowDeleteError::Rows`]; [`StartRowDeleteError::Shipped`]; storage failures.
    pub async fn start_component_remove(
        &self,
        project: Option<&str>,
        name: &str,
    ) -> Result<bool, StartRowDeleteError> {
        let name = row_name(Row::Component, name)?;
        if let Some(project) = project {
            return Ok(self.project_start_component_delete(project, &name).await?);
        }
        self.conn()
            .with_conn(move |conn| -> Result<bool, StartRowDeleteError> {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                if component_present(&tx, &name)? {
                    refuse_shipped(&tx, START_COMPONENT_SEED_SET, &name)?;
                }
                let removed = delete_component_in(&tx, name)?;
                if removed {
                    commit_with_lock_retry(tx)?;
                }
                Ok(removed)
            })
            .await
    }

    /// Deletes the start profile `name` of the user's rows, or with `project` of that project's
    /// own rows; `Ok(false)` when none was stored there. The components it named are untouched.
    ///
    /// The user's profile is refused while an agent type starts with it: as its own start
    /// profile, or as the choice of a project that keeps no profile of that name. It is refused
    /// too while Hylla records it as shipped. A project's profile is refused while an agent type
    /// starts with it in that project, by the project's choice or by its own, unless the user's
    /// rows hold a profile of that name to stand for it.
    ///
    /// # Errors
    /// [`StartRowsError::KeyLikeName`] or [`StartRowsError::Declaration`] for a name that is no
    /// profile name; [`StartRowDeleteError::NamedByTypes`]; [`StartRowDeleteError::Shipped`];
    /// [`StartRowsError::StoredKeyLikeName`] when a name the refusal would show looks like a
    /// key value; storage failures.
    pub async fn start_profile_remove(
        &self,
        project: Option<&str>,
        name: &str,
    ) -> Result<bool, StartRowDeleteError> {
        let name = row_name(Row::Profile, name)?;
        let project = project.map(str::to_owned);
        self.conn()
            .with_conn(move |conn| -> Result<bool, StartRowDeleteError> {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                match project.as_deref() {
                    None => {
                        if !profile_present(&tx, &name)? {
                            return Ok(false);
                        }
                        let types = agent_types_naming_profile(&tx, name.as_str())?;
                        let project_types = project_types_naming(&tx, None, &name)?;
                        refuse_named(name.clone(), types, project_types)?;
                        refuse_shipped(&tx, START_PROFILE_SEED_SET, &name)?;
                        remove_profile(&tx, &name)?;
                    }
                    Some(project) => {
                        if !project_profile_present(&tx, project, &name)? {
                            return Ok(false);
                        }
                        if !profile_present(&tx, &name)? {
                            let types = types_naming_in(&tx, project, &name)?;
                            let project_types = project_types_naming(&tx, Some(project), &name)?;
                            refuse_named(name.clone(), types, project_types)?;
                        }
                        tx.execute(
                            "DELETE FROM project_start_profiles WHERE project = ?1 AND name = ?2",
                            [
                                Value::Text(project.to_owned()),
                                Value::Text(name.as_str().to_owned()),
                            ],
                        )
                        .seal()?;
                    }
                }
                commit_with_lock_retry(tx)?;
                Ok(true)
            })
            .await
    }

    /// Deletes every start row the project `project` keeps, as
    /// [`Self::project_start_rows_forget`] does, and says how many of each it removed.
    ///
    /// # Errors
    /// [`StartRowDeleteError::NoProjectRows`] when the project keeps none, so a mistyped key
    /// is told apart from a project that is gone; storage failures.
    pub async fn project_start_rows_forget_kept(
        &self,
        project: &str,
    ) -> Result<ProjectRowsForgotten, StartRowDeleteError> {
        let forgotten = self.project_start_rows_forget(project).await?;
        if forgotten.rows() == 0 {
            let shown = if key_like(project).is_some() {
                PROJECT_NOT_SHOWN
            } else {
                project
            };
            return Err(StartRowDeleteError::NoProjectRows {
                project: shown.to_owned(),
            });
        }
        Ok(forgotten)
    }
}
